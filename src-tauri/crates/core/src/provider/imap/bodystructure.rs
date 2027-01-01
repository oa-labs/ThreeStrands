//! Iterative `BODYSTRUCTURE` converter, eager-part selector, and partial
//! [`RawMessage`] assembler for lazy IMAP attachment downloads.
//!
//! `imap-proto`'s built-in `BodyStructParser` has a section-numbering bug
//! (`self.iter += i as u32`), so this module walks `imap_proto::BodyStructure`
//! directly and iteratively, assigning strict RFC 3501 1-based section paths
//! while enforcing [`policy::MAX_MIME_DEPTH`] and
//! [`policy::MAX_MIME_PART_COUNT`].
//!
//! Every assembled partial [`RawMessage`] passes through the exact same
//! `crates/mail-mime/src/mime.rs::normalize` pipeline, `SafeMessage`, CSP
//! iframe, and remote-image proxy as full-message fetches.

use std::collections::HashMap;

use async_imap::imap_proto::{BodyParams, BodyStructure, ContentDisposition, ContentEncoding};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use mail_parser::decoders::charsets::map::charset_decoder;
use mail_parser::{HeaderValue, MessageParser};
use serde::{Deserialize, Serialize};

use crate::mime::{MimeBody, MimeHeader, MimePart, RawMessage};
use crate::provider::imap::{policy, rfc822};
use crate::provider::ProviderError;

/// Serializable MIME skeleton captured from IMAP `BODYSTRUCTURE`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BodyPartTree {
    pub root: BodyPartNode,
}

/// One node in a [`BodyPartTree`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BodyPartNode {
    pub kind: BodyPartKind,
}

/// Transfer encoding reported in `BODYSTRUCTURE`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PartEncoding {
    SevenBit,
    EightBit,
    Binary,
    Base64,
    QuotedPrintable,
    Other(String),
}

impl PartEncoding {
    fn from_imap(enc: &ContentEncoding<'_>) -> Self {
        match enc {
            ContentEncoding::SevenBit => Self::SevenBit,
            ContentEncoding::EightBit => Self::EightBit,
            ContentEncoding::Binary => Self::Binary,
            ContentEncoding::Base64 => Self::Base64,
            ContentEncoding::QuotedPrintable => Self::QuotedPrintable,
            ContentEncoding::Other(other) => Self::Other(other.to_ascii_lowercase()),
        }
    }
}

/// Either a multipart container or a fetchable leaf section (including
/// `message/rfc822`, which is treated as a leaf so `BODY.PEEK[<section>]`
/// retrieves the complete encapsulated `.eml` bytes on demand).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum BodyPartKind {
    Multipart {
        subtype: String,
        children: Vec<BodyPartNode>,
    },
    Leaf {
        media_type: String,
        subtype: String,
        section: String,
        encoding: PartEncoding,
        octets: u32,
        params: Vec<(String, String)>,
        disposition: Option<String>,
        disposition_params: Vec<(String, String)>,
        content_id: Option<String>,
        description: Option<String>,
    },
}

/// One leaf part selected to fetch eagerly alongside message headers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EagerPartRequest {
    pub section: String,
    pub wire_limit: usize,
    pub encoding: PartEncoding,
    pub octets: usize,
}

fn owned_params(params: &BodyParams<'_>) -> Vec<(String, String)> {
    params
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .map(|(k, v)| (k.to_ascii_lowercase(), v.to_string()))
        .collect()
}

fn owned_disposition(
    disp: &Option<ContentDisposition<'_>>,
) -> (Option<String>, Vec<(String, String)>) {
    match disp {
        Some(disp) => (
            Some(disp.ty.to_ascii_lowercase()),
            owned_params(&disp.params),
        ),
        None => (None, Vec::new()),
    }
}

/// Convert an `imap_proto::BodyStructure` into a validated, owned
/// [`BodyPartTree`] iteratively.
///
/// Enforces [`policy::MAX_MIME_DEPTH`] and [`policy::MAX_MIME_PART_COUNT`] and
/// rejects empty `MULTIPART` nodes.
pub fn from_imap_bodystructure(bs: &BodyStructure<'_>) -> Result<BodyPartTree, ProviderError> {
    enum Frame<'a> {
        Enter {
            node: &'a BodyStructure<'a>,
            section: String,
            is_root: bool,
            depth: usize,
        },
        FinishMultipart {
            subtype: String,
            child_count: usize,
        },
    }

    let mut stack: Vec<Frame<'_>> = vec![Frame::Enter {
        node: bs,
        section: "1".to_string(),
        is_root: true,
        depth: 1,
    }];
    let mut built: Vec<BodyPartNode> = Vec::new();
    let mut part_count: usize = 0;

    while let Some(frame) = stack.pop() {
        match frame {
            Frame::FinishMultipart {
                subtype,
                child_count,
            } => {
                let start = built.len().checked_sub(child_count).ok_or_else(|| {
                    ProviderError::InvalidOperation("corrupt BODYSTRUCTURE multipart frame".into())
                })?;
                let children = built.split_off(start);
                built.push(BodyPartNode {
                    kind: BodyPartKind::Multipart { subtype, children },
                });
            }
            Frame::Enter {
                node,
                section,
                is_root,
                depth,
            } => {
                policy::check_mime_depth(depth)?;
                part_count = part_count.saturating_add(1);
                policy::check_mime_part_count(part_count)?;

                match node {
                    BodyStructure::Multipart { common, bodies, .. } => {
                        if bodies.is_empty() {
                            return Err(ProviderError::InvalidOperation(
                                "BODYSTRUCTURE contains an empty multipart node".into(),
                            ));
                        }
                        let subtype = common.ty.subtype.to_ascii_lowercase();
                        stack.push(Frame::FinishMultipart {
                            subtype,
                            child_count: bodies.len(),
                        });
                        // Push children in reverse so they are processed and popped in order.
                        for (index, child) in bodies.iter().enumerate().rev() {
                            let child_num = index + 1;
                            let child_section = if is_root {
                                child_num.to_string()
                            } else {
                                format!("{section}.{child_num}")
                            };
                            stack.push(Frame::Enter {
                                node: child,
                                section: child_section,
                                is_root: false,
                                depth: depth.saturating_add(1),
                            });
                        }
                    }
                    BodyStructure::Text { common, other, .. }
                    | BodyStructure::Basic { common, other, .. }
                    | BodyStructure::Message { common, other, .. } => {
                        let (disposition, disposition_params) =
                            owned_disposition(&common.disposition);
                        built.push(BodyPartNode {
                            kind: BodyPartKind::Leaf {
                                media_type: common.ty.ty.to_ascii_lowercase(),
                                subtype: common.ty.subtype.to_ascii_lowercase(),
                                section,
                                encoding: PartEncoding::from_imap(&other.transfer_encoding),
                                octets: other.octets,
                                params: owned_params(&common.ty.params),
                                disposition,
                                disposition_params,
                                content_id: other
                                    .id
                                    .as_deref()
                                    .map(str::trim)
                                    .filter(|id| !id.is_empty())
                                    .map(str::to_owned),
                                description: other.description.as_deref().map(str::to_owned),
                            },
                        });
                    }
                }
            }
        }
    }

    let root = built
        .pop()
        .ok_or_else(|| ProviderError::InvalidOperation("empty BODYSTRUCTURE tree".into()))?;
    if !built.is_empty() {
        return Err(ProviderError::InvalidOperation(
            "BODYSTRUCTURE tree had unexpected leftover nodes".into(),
        ));
    }
    Ok(BodyPartTree { root })
}

/// Whether the root entity is an S/MIME container that requires full raw
/// `BODY.PEEK[]` bytes for signature verification or opaque unwrapping.
pub fn is_smime(tree: &BodyPartTree) -> bool {
    match &tree.root.kind {
        BodyPartKind::Multipart { subtype, .. } => {
            subtype.eq_ignore_ascii_case("signed") || subtype.eq_ignore_ascii_case("encrypted")
        }
        BodyPartKind::Leaf {
            media_type,
            subtype,
            ..
        } => {
            media_type.eq_ignore_ascii_case("application")
                && (subtype.eq_ignore_ascii_case("pkcs7-mime")
                    || subtype.eq_ignore_ascii_case("x-pkcs7-mime"))
        }
    }
}

/// Extract an RFC 2231 / RFC 2047 decoded filename from a leaf part's
/// `Content-Disposition` parameters (`filename`, `filename*`, `filename*0`…)
/// falling back to `Content-Type` `name` parameters. Never panics on hostile
/// input.
pub fn extract_filename(
    params: &[(String, String)],
    disposition_params: &[(String, String)],
) -> String {
    if let Some(name) = extract_named_param(disposition_params, "filename") {
        return decode_rfc2047_safe(&name);
    }
    if let Some(name) = extract_named_param(params, "name") {
        return decode_rfc2047_safe(&name);
    }
    String::new()
}

fn extract_named_param(params: &[(String, String)], base: &str) -> Option<String> {
    let base_lower = base.to_ascii_lowercase();
    let extended_key = format!("{base_lower}*");
    if let Some((_, val)) = params
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(&extended_key))
    {
        if let Some(decoded) = decode_rfc2231_ext_value(val) {
            if !decoded.is_empty() {
                return Some(decoded);
            }
        }
    }

    // RFC 2231 continuations: base*0, base*0*, base*1, base*1*, ...
    let cont_prefix = format!("{base_lower}*");
    let mut parts: Vec<(u32, bool, &str)> = params
        .iter()
        .filter_map(|(k, v)| {
            let lower = k.to_ascii_lowercase();
            let rest = lower.strip_prefix(&cont_prefix)?;
            if rest.is_empty() {
                return None;
            }
            let (num_str, encoded) = match rest.strip_suffix('*') {
                Some(n) => (n, true),
                None => (rest, false),
            };
            let idx = num_str.parse::<u32>().ok()?;
            Some((idx, encoded, v.as_str()))
        })
        .collect();
    if !parts.is_empty() {
        parts.sort_by_key(|(idx, _, _)| *idx);
        let mut combined_bytes = Vec::new();
        let mut charset: Option<String> = None;
        let mut any_encoded = false;
        for (pos, (_, encoded, value)) in parts.into_iter().enumerate() {
            if encoded {
                any_encoded = true;
                let payload = if pos == 0 {
                    if let Some((cs, rest)) = parse_rfc2231_prefix(value) {
                        charset = cs;
                        rest
                    } else {
                        value
                    }
                } else {
                    value
                };
                combined_bytes.extend(percent_decode(payload));
            } else {
                combined_bytes.extend_from_slice(value.as_bytes());
            }
        }
        let text = if any_encoded {
            decode_with_charset(&combined_bytes, charset.as_deref())
        } else {
            String::from_utf8_lossy(&combined_bytes).into_owned()
        };
        if !text.is_empty() {
            return Some(text);
        }
    }

    params
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(&base_lower))
        .map(|(_, v)| v.clone())
        .filter(|v| !v.is_empty())
}

fn parse_rfc2231_prefix(value: &str) -> Option<(Option<String>, &str)> {
    let (charset, after_first) = value.split_once('\'')?;
    let (_lang, encoded) = after_first.split_once('\'')?;
    let charset = (!charset.trim().is_empty()).then(|| charset.trim().to_string());
    Some((charset, encoded))
}

fn decode_rfc2231_ext_value(value: &str) -> Option<String> {
    let (charset, encoded) = parse_rfc2231_prefix(value)?;
    let bytes = percent_decode(encoded);
    Some(decode_with_charset(&bytes, charset.as_deref()))
}

fn percent_decode(input: &str) -> Vec<u8> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn decode_with_charset(bytes: &[u8], charset: Option<&str>) -> String {
    match charset.and_then(|label| charset_decoder(label.trim().as_bytes())) {
        Some(decode) => decode(bytes),
        None => String::from_utf8_lossy(bytes).into_owned(),
    }
}

fn decode_rfc2047_safe(value: &str) -> String {
    if !value.contains("=?") {
        return sanitize_filename_chars(value);
    }
    let raw = format!("Subject: {value}\r\n\r\n");
    let decoded = MessageParser::default()
        .parse(raw.as_bytes())
        .and_then(|msg| {
            msg.header("Subject").and_then(|h| match h {
                HeaderValue::Text(text) => Some(text.to_string()),
                _ => None,
            })
        })
        .unwrap_or_else(|| value.to_string());
    sanitize_filename_chars(&decoded)
}

fn sanitize_filename_chars(value: &str) -> String {
    value
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

fn is_attachment_disposition(disposition: Option<&str>) -> bool {
    disposition.is_some_and(|d| d.eq_ignore_ascii_case("attachment"))
}

fn find_param<'a>(params: &'a [(String, String)], key: &str) -> Option<&'a str> {
    params
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v.as_str())
}

/// Select the text/HTML display parts and small inline `cid:` images to fetch
/// eagerly in a single text-first pass, respecting the policy size and count
/// budgets.
pub fn select_eager_parts(tree: &BodyPartTree) -> Vec<EagerPartRequest> {
    let mut leaves = Vec::new();
    collect_leaves_dfs(&tree.root, &mut leaves);

    let mut html_pick: Option<EagerPartRequest> = None;
    let mut plain_pick: Option<EagerPartRequest> = None;
    let mut inline_picks: Vec<EagerPartRequest> = Vec::new();
    let mut inline_bytes: usize = 0;

    for leaf in leaves {
        let BodyPartKind::Leaf {
            media_type,
            subtype,
            section,
            encoding,
            octets,
            params,
            disposition,
            disposition_params,
            content_id,
            ..
        } = &leaf.kind
        else {
            continue;
        };

        let filename = extract_filename(params, disposition_params);
        let is_attachment = is_attachment_disposition(disposition.as_deref());
        let octets_usize = *octets as usize;

        if filename.is_empty() && !is_attachment && media_type.eq_ignore_ascii_case("text") {
            if html_pick.is_none()
                && subtype.eq_ignore_ascii_case("html")
                && octets_usize <= policy::MAX_LAZY_TEXT_PART_WIRE_BYTES
            {
                html_pick = Some(EagerPartRequest {
                    section: section.clone(),
                    wire_limit: policy::MAX_LAZY_TEXT_PART_WIRE_BYTES,
                    encoding: encoding.clone(),
                    octets: octets_usize,
                });
                continue;
            }
            if plain_pick.is_none()
                && subtype.eq_ignore_ascii_case("plain")
                && octets_usize <= policy::MAX_LAZY_TEXT_PART_WIRE_BYTES
            {
                plain_pick = Some(EagerPartRequest {
                    section: section.clone(),
                    wire_limit: policy::MAX_LAZY_TEXT_PART_WIRE_BYTES,
                    encoding: encoding.clone(),
                    octets: octets_usize,
                });
                continue;
            }
        }

        if media_type.eq_ignore_ascii_case("image")
            && content_id
                .as_deref()
                .is_some_and(|cid| !cid.trim().is_empty())
            && !is_attachment
            && octets_usize <= policy::MAX_LAZY_INLINE_IMAGE_BYTES
        {
            if let Some(next_total) = inline_bytes.checked_add(octets_usize) {
                if next_total <= policy::MAX_LAZY_INLINE_TOTAL_BYTES {
                    inline_bytes = next_total;
                    inline_picks.push(EagerPartRequest {
                        section: section.clone(),
                        wire_limit: policy::MAX_LAZY_INLINE_IMAGE_BYTES,
                        encoding: encoding.clone(),
                        octets: octets_usize,
                    });
                }
            }
        }
    }

    let mut out = Vec::with_capacity(
        usize::from(html_pick.is_some()) + usize::from(plain_pick.is_some()) + inline_picks.len(),
    );
    if let Some(req) = html_pick {
        out.push(req);
    }
    if let Some(req) = plain_pick {
        out.push(req);
    }
    for req in inline_picks {
        if out.len() >= policy::MAX_EAGER_PART_FETCHES {
            break;
        }
        out.push(req);
    }
    out.truncate(policy::MAX_EAGER_PART_FETCHES);
    out
}

fn collect_leaves_dfs<'a>(root: &'a BodyPartNode, out: &mut Vec<&'a BodyPartNode>) {
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        match &node.kind {
            BodyPartKind::Multipart { children, .. } => {
                for child in children.iter().rev() {
                    stack.push(child);
                }
            }
            BodyPartKind::Leaf { .. } => out.push(node),
        }
    }
}

/// Transfer-decode raw part bytes fetched via `BODY.PEEK[<section>]`.
pub fn decode_part_bytes(raw: &[u8], encoding: &PartEncoding) -> Result<Vec<u8>, ProviderError> {
    match encoding {
        PartEncoding::Base64 => mail_parser::decoders::base64::base64_decode(raw)
            .ok_or_else(|| ProviderError::InvalidOperation("invalid base64 part encoding".into())),
        PartEncoding::QuotedPrintable => {
            mail_parser::decoders::quoted_printable::quoted_printable_decode(raw).ok_or_else(|| {
                ProviderError::InvalidOperation("invalid quoted-printable part encoding".into())
            })
        }
        PartEncoding::SevenBit
        | PartEncoding::EightBit
        | PartEncoding::Binary
        | PartEncoding::Other(_) => Ok(raw.to_vec()),
    }
}

/// Estimated decoded byte count from the server's transfer-encoded `octets`.
pub fn estimated_decoded_size(octets: u32, encoding: &PartEncoding) -> u64 {
    match encoding {
        PartEncoding::Base64 => (octets as u64).saturating_mul(3) / 4,
        _ => octets as u64,
    }
}

/// Find a leaf node by its exact RFC 3501 section path (e.g. `"1"`, `"1.2"`).
pub fn find_leaf_part<'a>(tree: &'a BodyPartTree, section: &str) -> Option<&'a BodyPartNode> {
    let mut stack = vec![&tree.root];
    while let Some(node) = stack.pop() {
        match &node.kind {
            BodyPartKind::Multipart { children, .. } => {
                for child in children.iter().rev() {
                    stack.push(child);
                }
            }
            BodyPartKind::Leaf {
                section: node_section,
                ..
            } if node_section == section => return Some(node),
            BodyPartKind::Leaf { .. } => {}
        }
    }
    None
}

/// Parse a 1-based dot-separated IMAP section string (e.g. `"1.2"`) into its
/// numeric path components. Rejects zero components and non-numeric tokens.
pub fn parse_section_components(section: &str) -> Result<Vec<u32>, ProviderError> {
    let mut components = Vec::new();
    for token in section.split('.') {
        let n: u32 = token.parse().map_err(|_| {
            ProviderError::InvalidOperation(format!("invalid MIME section: {section}"))
        })?;
        if n == 0 {
            return Err(ProviderError::InvalidOperation(format!(
                "MIME section is 1-based: {section}"
            )));
        }
        components.push(n);
    }
    if components.is_empty() {
        return Err(ProviderError::InvalidOperation("empty MIME section".into()));
    }
    Ok(components)
}

/// Assemble a partial [`RawMessage`] from fetched message headers, the parsed
/// [`BodyPartTree`], and any locally cached (already transfer-decoded) parts.
///
/// Unfetched leaves are represented with `data: None` and
/// `attachment_id: Some(section)` so `mime::normalize` surfaces them in the
/// attachment tray and `services::load_attachment` downloads them lazily.
pub fn partial_to_raw_message(
    headers: &[u8],
    tree: &BodyPartTree,
    cached_parts: &HashMap<String, Vec<u8>>,
    id: &str,
    label_ids: Vec<String>,
) -> Result<RawMessage, ProviderError> {
    let root_headers = rfc822::parse_header_block(headers);
    let payload = build_mime_part(&tree.root, Some(root_headers), cached_parts)?;
    Ok(RawMessage {
        id: id.to_string(),
        thread_id: id.to_string(),
        label_ids,
        snippet: String::new(),
        internal_date: String::new(),
        payload,
        smime_unwrapped: false,
        decode_body_charset: false,
    })
}

fn build_mime_part(
    node: &BodyPartNode,
    root_headers: Option<Vec<MimeHeader>>,
    cached_parts: &HashMap<String, Vec<u8>>,
) -> Result<MimePart, ProviderError> {
    match &node.kind {
        BodyPartKind::Multipart { subtype, children } => {
            let mut parts = Vec::with_capacity(children.len());
            for child in children {
                parts.push(build_mime_part(child, None, cached_parts)?);
            }
            let headers = root_headers.unwrap_or_else(|| {
                vec![MimeHeader {
                    name: "Content-Type".into(),
                    value: format!("multipart/{subtype}"),
                }]
            });
            Ok(MimePart {
                mime_type: format!("multipart/{subtype}"),
                filename: String::new(),
                headers,
                body: MimeBody::default(),
                parts,
            })
        }
        BodyPartKind::Leaf {
            media_type,
            subtype,
            section,
            encoding,
            octets,
            params,
            disposition,
            disposition_params,
            content_id,
            description,
        } => {
            let mime_type = format!("{media_type}/{subtype}");
            let filename = extract_filename(params, disposition_params);
            let is_attachment = is_attachment_disposition(disposition.as_deref());
            let is_display_text = filename.is_empty()
                && !is_attachment
                && media_type.eq_ignore_ascii_case("text")
                && (subtype.eq_ignore_ascii_case("plain") || subtype.eq_ignore_ascii_case("html"));

            let headers = match root_headers {
                Some(mut existing) => {
                    // Keep the message's real headers intact; only supply
                    // Content-Type / Content-Disposition / Content-ID if absent.
                    for synth in synthesize_leaf_headers(
                        &mime_type,
                        params,
                        disposition.as_deref(),
                        disposition_params,
                        content_id.as_deref(),
                        description.as_deref(),
                    ) {
                        if !existing
                            .iter()
                            .any(|h| h.name.eq_ignore_ascii_case(&synth.name))
                        {
                            existing.push(synth);
                        }
                    }
                    existing
                }
                None => synthesize_leaf_headers(
                    &mime_type,
                    params,
                    disposition.as_deref(),
                    disposition_params,
                    content_id.as_deref(),
                    description.as_deref(),
                ),
            };

            let body = match cached_parts.get(section) {
                Some(decoded) if is_display_text => {
                    let charset = find_param(params, "charset");
                    let utf8 = decode_with_charset(decoded, charset);
                    MimeBody {
                        data: Some(URL_SAFE_NO_PAD.encode(utf8.as_bytes())),
                        attachment_id: None,
                        size: utf8.len() as u64,
                    }
                }
                Some(decoded) => MimeBody {
                    data: Some(URL_SAFE_NO_PAD.encode(decoded)),
                    attachment_id: None,
                    size: decoded.len() as u64,
                },
                None => MimeBody {
                    data: None,
                    attachment_id: Some(section.clone()),
                    size: estimated_decoded_size(*octets, encoding),
                },
            };

            Ok(MimePart {
                mime_type,
                filename,
                headers,
                body,
                parts: Vec::new(),
            })
        }
    }
}

fn sanitize_header_value(value: &str) -> String {
    value
        .chars()
        .map(|c| {
            if matches!(c, '\r' | '\n' | '\0') {
                ' '
            } else {
                c
            }
        })
        .collect()
}

fn quote_param_value(value: &str) -> String {
    let clean = sanitize_header_value(value);
    let escaped = clean.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

fn format_header_with_params(primary: &str, params: &[(String, String)]) -> String {
    let mut out = sanitize_header_value(primary);
    for (k, v) in params {
        let key = sanitize_header_value(k);
        out.push_str(&format!("; {key}={}", quote_param_value(v)));
    }
    out
}

fn synthesize_leaf_headers(
    mime_type: &str,
    params: &[(String, String)],
    disposition: Option<&str>,
    disposition_params: &[(String, String)],
    content_id: Option<&str>,
    description: Option<&str>,
) -> Vec<MimeHeader> {
    let mut headers = Vec::new();
    headers.push(MimeHeader {
        name: "Content-Type".into(),
        value: format_header_with_params(mime_type, params),
    });
    if let Some(disp) = disposition {
        headers.push(MimeHeader {
            name: "Content-Disposition".into(),
            value: format_header_with_params(disp, disposition_params),
        });
    }
    if let Some(cid) = content_id {
        headers.push(MimeHeader {
            name: "Content-ID".into(),
            value: sanitize_header_value(cid),
        });
    }
    if let Some(desc) = description {
        headers.push(MimeHeader {
            name: "Content-Description".into(),
            value: sanitize_header_value(desc),
        });
    }
    headers
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_imap::imap_proto::{BodyContentCommon, BodyContentSinglePart, ContentType, Envelope};
    use std::borrow::Cow;

    fn leaf_text(
        subtype: &str,
        params: Vec<(&str, &str)>,
        encoding: ContentEncoding<'static>,
        octets: u32,
        disposition: Option<(&str, Vec<(&str, &str)>)>,
    ) -> BodyStructure<'static> {
        BodyStructure::Text {
            common: BodyContentCommon {
                ty: ContentType {
                    ty: Cow::Borrowed("TEXT"),
                    subtype: Cow::Owned(subtype.to_string()),
                    params: (!params.is_empty()).then(|| {
                        params
                            .into_iter()
                            .map(|(k, v)| (Cow::Owned(k.to_string()), Cow::Owned(v.to_string())))
                            .collect()
                    }),
                },
                disposition: disposition.map(|(ty, ps)| ContentDisposition {
                    ty: Cow::Owned(ty.to_string()),
                    params: (!ps.is_empty()).then(|| {
                        ps.into_iter()
                            .map(|(k, v)| (Cow::Owned(k.to_string()), Cow::Owned(v.to_string())))
                            .collect()
                    }),
                }),
                language: None,
                location: None,
            },
            other: BodyContentSinglePart {
                id: None,
                md5: None,
                description: None,
                transfer_encoding: encoding,
                octets,
            },
            lines: 1,
            extension: None,
        }
    }

    fn leaf_basic(
        ty: &str,
        subtype: &str,
        params: Vec<(&str, &str)>,
        encoding: ContentEncoding<'static>,
        octets: u32,
        id: Option<&str>,
        disposition: Option<(&str, Vec<(&str, &str)>)>,
    ) -> BodyStructure<'static> {
        BodyStructure::Basic {
            common: BodyContentCommon {
                ty: ContentType {
                    ty: Cow::Owned(ty.to_string()),
                    subtype: Cow::Owned(subtype.to_string()),
                    params: (!params.is_empty()).then(|| {
                        params
                            .into_iter()
                            .map(|(k, v)| (Cow::Owned(k.to_string()), Cow::Owned(v.to_string())))
                            .collect()
                    }),
                },
                disposition: disposition.map(|(dty, ps)| ContentDisposition {
                    ty: Cow::Owned(dty.to_string()),
                    params: (!ps.is_empty()).then(|| {
                        ps.into_iter()
                            .map(|(k, v)| (Cow::Owned(k.to_string()), Cow::Owned(v.to_string())))
                            .collect()
                    }),
                }),
                language: None,
                location: None,
            },
            other: BodyContentSinglePart {
                id: id.map(|s| Cow::Owned(s.to_string())),
                md5: None,
                description: None,
                transfer_encoding: encoding,
                octets,
            },
            extension: None,
        }
    }

    fn multipart(subtype: &str, bodies: Vec<BodyStructure<'static>>) -> BodyStructure<'static> {
        BodyStructure::Multipart {
            common: BodyContentCommon {
                ty: ContentType {
                    ty: Cow::Borrowed("MULTIPART"),
                    subtype: Cow::Owned(subtype.to_string()),
                    params: None,
                },
                disposition: None,
                language: None,
                location: None,
            },
            bodies,
            extension: None,
        }
    }

    fn empty_envelope() -> Envelope<'static> {
        Envelope {
            date: None,
            subject: None,
            from: None,
            sender: None,
            reply_to: None,
            to: None,
            cc: None,
            bcc: None,
            in_reply_to: None,
            message_id: None,
        }
    }

    #[test]
    fn converts_single_part_and_multipart_with_rfc3501_sections() {
        let single = from_imap_bodystructure(&leaf_text(
            "PLAIN",
            vec![("charset", "utf-8")],
            ContentEncoding::SevenBit,
            12,
            None,
        ))
        .unwrap();
        assert!(find_leaf_part(&single, "1").is_some());
        assert!(find_leaf_part(&single, "2").is_none());

        let mixed = multipart(
            "MIXED",
            vec![
                multipart(
                    "RELATED",
                    vec![
                        leaf_text("HTML", vec![], ContentEncoding::QuotedPrintable, 50, None),
                        leaf_basic(
                            "IMAGE",
                            "PNG",
                            vec![],
                            ContentEncoding::Base64,
                            1024,
                            Some("<logo@x>"),
                            Some(("inline", vec![])),
                        ),
                    ],
                ),
                leaf_basic(
                    "APPLICATION",
                    "PDF",
                    vec![],
                    ContentEncoding::Base64,
                    4000,
                    None,
                    Some(("attachment", vec![("filename", "report.pdf")])),
                ),
                BodyStructure::Message {
                    common: BodyContentCommon {
                        ty: ContentType {
                            ty: Cow::Borrowed("MESSAGE"),
                            subtype: Cow::Borrowed("RFC822"),
                            params: None,
                        },
                        disposition: Some(ContentDisposition {
                            ty: Cow::Borrowed("attachment"),
                            params: Some(vec![(
                                Cow::Borrowed("filename"),
                                Cow::Borrowed("fwd.eml"),
                            )]),
                        }),
                        language: None,
                        location: None,
                    },
                    other: BodyContentSinglePart {
                        id: None,
                        md5: None,
                        description: None,
                        transfer_encoding: ContentEncoding::SevenBit,
                        octets: 900,
                    },
                    envelope: empty_envelope(),
                    body: Box::new(leaf_text(
                        "PLAIN",
                        vec![],
                        ContentEncoding::SevenBit,
                        20,
                        None,
                    )),
                    lines: 5,
                    extension: None,
                },
            ],
        );
        let tree = from_imap_bodystructure(&mixed).unwrap();
        assert!(find_leaf_part(&tree, "1.1").is_some());
        assert!(find_leaf_part(&tree, "1.2").is_some());
        assert!(find_leaf_part(&tree, "2").is_some());
        assert!(find_leaf_part(&tree, "3").is_some());
        assert!(find_leaf_part(&tree, "1").is_none());
    }

    #[test]
    fn detects_smime_and_rejects_empty_deep_or_oversized_trees() {
        for bs in [
            multipart(
                "SIGNED",
                vec![leaf_text(
                    "PLAIN",
                    vec![],
                    ContentEncoding::SevenBit,
                    1,
                    None,
                )],
            ),
            multipart(
                "encrypted",
                vec![leaf_text(
                    "PLAIN",
                    vec![],
                    ContentEncoding::SevenBit,
                    1,
                    None,
                )],
            ),
            leaf_basic(
                "APPLICATION",
                "PKCS7-MIME",
                vec![],
                ContentEncoding::Base64,
                10,
                None,
                None,
            ),
            leaf_basic(
                "application",
                "x-pkcs7-mime",
                vec![],
                ContentEncoding::Base64,
                10,
                None,
                None,
            ),
        ] {
            let tree = from_imap_bodystructure(&bs).unwrap();
            assert!(is_smime(&tree));
        }

        let err = from_imap_bodystructure(&multipart("MIXED", vec![])).unwrap_err();
        assert!(matches!(err, ProviderError::InvalidOperation(_)));

        // Depth > MAX_MIME_DEPTH refused.
        let mut deep = leaf_text("PLAIN", vec![], ContentEncoding::SevenBit, 1, None);
        for _ in 0..policy::MAX_MIME_DEPTH {
            deep = multipart("MIXED", vec![deep]);
        }
        assert!(matches!(
            from_imap_bodystructure(&deep),
            Err(ProviderError::PermanentClientRejection(_))
        ));

        // Part count > MAX_MIME_PART_COUNT refused.
        let wide = multipart(
            "MIXED",
            (0..policy::MAX_MIME_PART_COUNT)
                .map(|_| leaf_text("PLAIN", vec![], ContentEncoding::SevenBit, 1, None))
                .collect(),
        );
        assert!(matches!(
            from_imap_bodystructure(&wide),
            Err(ProviderError::PermanentClientRejection(_))
        ));
    }

    #[test]
    fn decodes_rfc2047_and_rfc2231_filenames() {
        assert_eq!(
            extract_filename(&[], &[("filename*".into(), "UTF-8''caf%C3%A9.pdf".into())]),
            "café.pdf"
        );
        assert_eq!(
            extract_filename(
                &[],
                &[
                    ("filename*0*".into(), "UTF-8''na%C3%AFve-".into()),
                    ("filename*1".into(), "report.pdf".into()),
                ]
            ),
            "naïve-report.pdf"
        );
        assert_eq!(
            extract_filename(
                &[("name".into(), "=?UTF-8?B?aW52b2ljZS5wZGY=?=".into())],
                &[]
            ),
            "invoice.pdf"
        );
    }

    #[test]
    fn selects_eager_parts_and_enforces_inline_budgets() {
        let bs = multipart(
            "MIXED",
            vec![
                leaf_text("PLAIN", vec![], ContentEncoding::SevenBit, 10, None),
                leaf_text("HTML", vec![], ContentEncoding::SevenBit, 20, None),
                // Small inline image: fetched eagerly.
                leaf_basic(
                    "IMAGE",
                    "PNG",
                    vec![],
                    ContentEncoding::Base64,
                    1024,
                    Some("<small@x>"),
                    Some(("inline", vec![])),
                ),
                // Oversize inline image: left lazy.
                leaf_basic(
                    "IMAGE",
                    "PNG",
                    vec![],
                    ContentEncoding::Base64,
                    (policy::MAX_LAZY_INLINE_IMAGE_BYTES + 1) as u32,
                    Some("<big@x>"),
                    Some(("inline", vec![])),
                ),
                // Attachment: left lazy.
                leaf_basic(
                    "APPLICATION",
                    "PDF",
                    vec![],
                    ContentEncoding::Base64,
                    5000,
                    None,
                    Some(("attachment", vec![("filename", "doc.pdf")])),
                ),
            ],
        );
        let tree = from_imap_bodystructure(&bs).unwrap();
        let eager = select_eager_parts(&tree);
        let sections: Vec<&str> = eager.iter().map(|r| r.section.as_str()).collect();
        assert_eq!(sections, vec!["2", "1", "3"]);

        // Cumulative inline image budget caps eager fetches.
        let mut children = Vec::new();
        for i in 0..6 {
            children.push(leaf_basic(
                "IMAGE",
                "PNG",
                vec![],
                ContentEncoding::Base64,
                policy::MAX_LAZY_INLINE_IMAGE_BYTES as u32,
                Some(&format!("<img{i}@x>")),
                Some(("inline", vec![])),
            ));
        }
        let budget_tree = from_imap_bodystructure(&multipart("RELATED", children)).unwrap();
        let budget_eager = select_eager_parts(&budget_tree);
        assert_eq!(budget_eager.len(), 4);
    }

    #[test]
    fn partial_to_raw_message_round_trips_through_normalize_and_decodes_charset() {
        let bs = multipart(
            "MIXED",
            vec![
                multipart(
                    "ALTERNATIVE",
                    vec![
                        leaf_text(
                            "PLAIN",
                            vec![("charset", "iso-8859-1")],
                            ContentEncoding::QuotedPrintable,
                            10,
                            None,
                        ),
                        leaf_text(
                            "HTML",
                            vec![("charset", "utf-8")],
                            ContentEncoding::SevenBit,
                            24,
                            None,
                        ),
                    ],
                ),
                leaf_basic(
                    "APPLICATION",
                    "PDF",
                    vec![],
                    ContentEncoding::Base64,
                    4000,
                    None,
                    Some(("attachment", vec![("filename", "statement.pdf")])),
                ),
            ],
        );
        let tree = from_imap_bodystructure(&bs).unwrap();
        let headers = b"From: alice@example.com\r\nTo: bob@example.com\r\nSubject: Hello\r\nDate: Mon, 06 Oct 2025 09:00:00 +0000\r\n\r\n";
        let mut cached = HashMap::new();
        // "café" in ISO-8859-1.
        cached.insert("1.1".into(), b"caf\xe9 plain".to_vec());
        cached.insert("1.2".into(), b"<p>Hello world</p>".to_vec());

        let raw = partial_to_raw_message(headers, &tree, &cached, "imap:a:1", vec!["INBOX".into()])
            .unwrap();
        let normalized = crate::mime::normalize(&raw).unwrap();
        assert_eq!(normalized.subject, "Hello");
        assert!(normalized.body_text.contains("café plain"));
        assert!(normalized.body_html.contains("<p>Hello world</p>"));
        assert_eq!(normalized.attachments.len(), 1);
        assert_eq!(normalized.attachments[0].filename, "statement.pdf");
        assert_eq!(normalized.attachments[0].size, 3000);
        let att_id = &normalized.attachments[0].id;
        assert_eq!(
            crate::mime::attachment_bytes_from_payload(&raw, att_id),
            Ok(None)
        );
        assert_eq!(
            crate::mime::provider_attachment_id_from_payload(&raw, att_id),
            Ok(Some("2".to_string()))
        );
    }

    #[test]
    fn decode_part_bytes_and_section_components_handle_valid_and_invalid_input() {
        assert_eq!(
            decode_part_bytes(b"aGVsbG8=", &PartEncoding::Base64).unwrap(),
            b"hello"
        );
        assert!(matches!(
            decode_part_bytes(b"!!!", &PartEncoding::Base64),
            Err(ProviderError::InvalidOperation(_))
        ));
        assert_eq!(parse_section_components("1.2.3").unwrap(), vec![1, 2, 3]);
        assert!(parse_section_components("0").is_err());
        assert!(parse_section_components("1.foo").is_err());
        assert_eq!(estimated_decoded_size(400, &PartEncoding::Base64), 300);
        assert_eq!(estimated_decoded_size(400, &PartEncoding::SevenBit), 400);
    }
}
