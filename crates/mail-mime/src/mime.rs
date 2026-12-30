use crate::html_plain_text::{after_leading_stylesheet, html_to_text};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use mail_parser::{decoders::charsets::map::charset_decoder, parsers::MessageStream};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use url::Url;

use crate::MAX_ATTACHMENT_BYTES;

pub const MAX_THREAD_MESSAGES: usize = 100;
pub const MAX_MIME_DEPTH: usize = 32;
pub const MAX_MIME_PARTS: usize = 1_000;
pub const MAX_MESSAGE_HEADERS: usize = 2_000;
pub const MAX_MESSAGE_HEADER_BYTES: usize = 256 * 1024;
pub const MAX_DECODED_BODY_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_NORMALIZED_THREAD_BYTES: usize = 16 * 1024 * 1024;

/// A raw message as the provider handed it over: the MIME tree plus the
/// provider-assigned ids and labels that came with it.
///
/// The shape is Gmail's REST payload because that is where it came from, but
/// it is the ingest envelope for every provider — a MIME-native provider
/// parses its bytes into this tree rather than bypassing it. Keeping one
/// envelope keeps `normalize`, attachment extraction, inline-CID handling,
/// unsubscribe parsing, and the email rendering trust boundary shared instead
/// of reimplemented per provider.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RawMessage {
    pub id: String,
    pub thread_id: String,
    #[serde(default)]
    pub label_ids: Vec<String>,
    #[serde(default)]
    pub snippet: String,
    #[serde(default)]
    pub internal_date: String,
    /// Set only by ThreeStrands' own opaque S/MIME unwrapping at ingest:
    /// this payload is the signed inner message, carried under the outer
    /// message's identity headers. It never comes from message headers,
    /// so a sender cannot claim it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub smime_unwrapped: bool,
    /// Gmail full responses carry transfer-decoded bytes in the sender's
    /// charset. RFC822-derived display bodies and older saved metadata use
    /// the historical UTF-8 path.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub decode_body_charset: bool,
    pub payload: MimePart,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MimePart {
    #[serde(default)]
    pub mime_type: String,
    #[serde(default)]
    pub filename: String,
    #[serde(default)]
    pub headers: Vec<MimeHeader>,
    #[serde(default)]
    pub body: MimeBody,
    #[serde(default)]
    pub parts: Vec<MimePart>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct MimeHeader {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MimeBody {
    pub data: Option<String>,
    #[serde(default, alias = "attachment_id")]
    pub attachment_id: Option<String>,
    #[serde(default)]
    pub size: u64,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnsubscribeMetadata {
    pub mailto_url: Option<String>,
    pub web_url: Option<String>,
    /// Unsubscribe link found in the HTML body. Set only when the headers
    /// gave no option, so ingestion-time body links count as list mail.
    #[serde(default)]
    pub body_url: Option<String>,
    pub list_id: Option<String>,
}

impl UnsubscribeMetadata {
    pub fn manual_web_url(&self) -> Option<&str> {
        [self.web_url.as_deref(), self.body_url.as_deref()]
            .into_iter()
            .flatten()
            .find(|value| Url::parse(value).is_ok_and(|url| is_https(&url)))
    }

    pub fn info(&self) -> crate::types::UnsubscribeInfo {
        let mut methods = Vec::new();
        if self.mailto_url.is_some() {
            methods.push(crate::types::UnsubscribeMethod::Mailto);
        }
        if self.manual_web_url().is_some() {
            methods.push(crate::types::UnsubscribeMethod::Web);
        }
        // The body link is what would be opened only when nothing ahead of
        // it in the mailto > header web > body order is usable.
        let header_web = self
            .web_url
            .as_deref()
            .is_some_and(|value| Url::parse(value).is_ok_and(|url| is_https(&url)));
        let body_link_host = if self.mailto_url.is_none() && !header_web {
            self.body_url
                .as_deref()
                .and_then(|value| Url::parse(value).ok())
                .filter(|url| is_https(url))
                .and_then(|url| url.host_str().map(str::to_owned))
        } else {
            None
        };
        crate::types::UnsubscribeInfo {
            methods,
            list_id: self.list_id.clone(),
            body_link_host,
        }
    }
}

#[derive(Debug, Clone)]
pub struct NormalizedMessage {
    pub id: String,
    pub thread_id: String,
    pub subject: String,
    pub from: String,
    pub to: Vec<String>,
    /// Cc addresses alone, which the reader shows beside `to`.
    pub cc: Vec<String>,
    /// Cc and Bcc addresses together (Bcc is only present on mail you sent).
    /// Search's `to:` matches these as well as `to`, as Gmail's does.
    pub cc_bcc: Vec<String>,
    pub date: String,
    pub body_html: String,
    pub body_text: String,
    pub snippet: String,
    pub labels: Vec<String>,
    pub metadata_json: String,
    pub unsubscribe: Option<UnsubscribeMetadata>,
    pub attachments: Vec<crate::types::MessageAttachment>,
}

pub fn normalize(message: &RawMessage) -> Result<NormalizedMessage, String> {
    validate_mime_structure(&message.payload)?;
    let mut html = None;
    let mut text = None;
    let mut decoded_body_bytes = 0;
    select_bodies(
        &message.payload,
        &mut html,
        &mut text,
        &mut decoded_body_bytes,
        message.decode_body_charset,
    )?;
    let mut referenced_cids = if has_content_id(&message.payload) {
        html.as_deref()
            .map(crate::html::referenced_content_ids)
            .unwrap_or_default()
    } else {
        HashSet::new()
    };
    let mut attachments = Vec::new();
    collect_attachments(&message.payload, "0", &referenced_cids, &mut attachments);
    let mut body_html = html.unwrap_or_default();
    // An explicitly inline MIME image is itself sender-authored structure. If
    // it has no placement in the HTML, display it after the authored body so
    // classifying it as inline never makes it disappear entirely.
    for attachment in attachments.iter().filter(|attachment| attachment.inline) {
        let Some(content_id) = attachment.content_id.as_deref() else {
            continue;
        };
        if !referenced_cids.insert(content_id.to_ascii_lowercase()) {
            continue;
        }
        body_html.push_str(&format!(
            "<img src=\"cid:{}\" alt=\"{}\">",
            escape_html_attribute(content_id),
            escape_html_attribute(&attachment.filename),
        ));
    }
    // No usable List-Unsubscribe option: fall back to an unsubscribe link in
    // the HTML body, so the message counts as list mail from ingestion. A
    // header with no usable option (a one-click endpoint only) keeps its
    // metadata, so the message stays list mail even without a body link.
    let header_unsubscribe = unsubscribe_metadata(&message.payload);
    let unsubscribe = match header_unsubscribe {
        Some(metadata) if metadata.mailto_url.is_some() || metadata.web_url.is_some() => {
            Some(metadata)
        }
        header_unsubscribe => {
            let body_url = crate::body_unsubscribe::body_unsubscribe_url(&body_html);
            match header_unsubscribe {
                Some(metadata) => Some(UnsubscribeMetadata {
                    body_url,
                    ..metadata
                }),
                None => body_url.map(|body_url| UnsubscribeMetadata {
                    mailto_url: None,
                    web_url: None,
                    body_url: Some(body_url),
                    list_id: header(&message.payload, "List-ID")
                        .map(str::trim)
                        .filter(|value| !value.is_empty())
                        .map(str::to_owned),
                }),
            }
        }
    };
    // Some messages (newsletters, marketing mail) omit the text/plain alternative
    // entirely, so fall back to deriving plain text from the HTML body.
    // The text/plain alternative is only trusted while it says what the HTML
    // the reader shows says. One that opens with a stylesheet was produced by
    // a converter that leaked the HTML's <style> contents (often with other
    // residue mixed in), one carrying <br> tags was pasted from markup rather
    // than converted, one missing most of the HTML's words is a stub, an
    // unfilled template, or a stale copy, and one holding merge fields the
    // HTML filled in was never rendered, so in those cases the HTML
    // alternative is the better text source.
    let has_html = !body_html.trim().is_empty();
    let body_text = match text {
        Some(text) if has_html => {
            let derived = html_to_text(&body_html);
            let unfaithful = after_leading_stylesheet(&text).is_some()
                || (!is_html_markup(&text) && replace_line_break_tags(&text).is_some())
                || plain_coverage(&text, &derived) < MIN_PLAIN_COVERAGE
                || !template_fields(&text).is_subset(&template_fields(&derived));
            if unfaithful && !derived.is_empty() {
                derived
            } else {
                readable_body_text(text)
            }
        }
        Some(text) => readable_body_text(text),
        None => html_to_text(&body_html),
    };
    Ok(NormalizedMessage {
        id: message.id.clone(),
        thread_id: message.thread_id.clone(),
        subject: header(&message.payload, "Subject")
            .unwrap_or("(no subject)")
            .to_string(),
        from: header(&message.payload, "From")
            .unwrap_or_default()
            .to_string(),
        to: split_addresses(header(&message.payload, "To").unwrap_or_default()),
        cc: split_addresses(header(&message.payload, "Cc").unwrap_or_default()),
        cc_bcc: ["Cc", "Bcc"]
            .into_iter()
            .flat_map(|name| split_addresses(header(&message.payload, name).unwrap_or_default()))
            .collect(),
        date: millis_to_rfc3339(&message.internal_date)
            .or_else(|| header(&message.payload, "Date").and_then(normalize_date))
            .unwrap_or_default(),
        body_html,
        body_text,
        snippet: message.snippet.clone(),
        labels: message.label_ids.clone(),
        metadata_json: serde_json::to_string(message).map_err(|e| e.to_string())?,
        unsubscribe,
        attachments,
    })
}

pub fn normalized_size(message: &NormalizedMessage) -> Option<usize> {
    let fixed_lengths = [
        message.id.len(),
        message.thread_id.len(),
        message.subject.len(),
        message.from.len(),
        message.date.len(),
        message.body_html.len(),
        message.body_text.len(),
        message.snippet.len(),
        message.metadata_json.len(),
    ];
    fixed_lengths
        .into_iter()
        .chain(message.to.iter().map(String::len))
        .chain(message.cc.iter().map(String::len))
        .chain(message.cc_bcc.iter().map(String::len))
        .chain(message.labels.iter().map(String::len))
        .chain(message.attachments.iter().flat_map(|attachment| {
            [
                attachment.id.len(),
                attachment.filename.len(),
                attachment.mime_type.len(),
                attachment.content_id.as_ref().map_or(0, String::len),
            ]
        }))
        .try_fold(0_usize, usize::checked_add)
}

fn validate_mime_structure(root: &MimePart) -> Result<(), String> {
    let mut stack = vec![(root, 1_usize)];
    let mut part_count = 0_usize;
    let mut header_count = 0_usize;
    let mut header_bytes = 0_usize;
    while let Some((part, depth)) = stack.pop() {
        if depth > MAX_MIME_DEPTH {
            return Err(format!(
                "MIME depth exceeds the {MAX_MIME_DEPTH} part limit"
            ));
        }
        part_count = part_count
            .checked_add(1)
            .ok_or_else(|| "MIME part count overflow".to_string())?;
        if part_count > MAX_MIME_PARTS {
            return Err(format!(
                "MIME message exceeds the {MAX_MIME_PARTS} part limit"
            ));
        }
        header_count = header_count
            .checked_add(part.headers.len())
            .ok_or_else(|| "MIME header count overflow".to_string())?;
        if header_count > MAX_MESSAGE_HEADERS {
            return Err(format!(
                "MIME message exceeds the {MAX_MESSAGE_HEADERS} header limit"
            ));
        }
        for header in &part.headers {
            header_bytes = header_bytes
                .checked_add(header.name.len())
                .and_then(|size| size.checked_add(header.value.len()))
                .ok_or_else(|| "MIME header size overflow".to_string())?;
        }
        if header_bytes > MAX_MESSAGE_HEADER_BYTES {
            return Err(format!(
                "MIME headers exceed the {} KB limit",
                MAX_MESSAGE_HEADER_BYTES / 1024
            ));
        }
        stack.extend(part.parts.iter().map(|child| (child, depth + 1)));
    }
    Ok(())
}

fn has_content_id(root: &MimePart) -> bool {
    let mut stack = vec![root];
    while let Some(part) = stack.pop() {
        if header(part, "Content-ID").is_some() {
            return true;
        }
        stack.extend(part.parts.iter());
    }
    false
}

fn collect_attachments(
    part: &MimePart,
    path: &str,
    referenced_cids: &HashSet<String>,
    attachments: &mut Vec<crate::types::MessageAttachment>,
) {
    let content_id = header(part, "Content-ID").and_then(parse_content_id);
    let referenced_by_html = content_id
        .as_deref()
        .is_some_and(|cid| referenced_cids.contains(&cid.to_ascii_lowercase()));
    // Gmail preserves the sender's MIME disposition in the part headers. An
    // inline image can use an encoded cid: URL (or HTML that our deliberately
    // small matcher does not reinterpret), so the disposition is independent
    // semantic evidence that it belongs in the body instead of the download
    // tray. Requiring both an image media type and Content-ID keeps ordinary
    // files, including explicitly attached images, downloadable.
    let declared_inline_image = content_id.is_some()
        && with_content_type(&part.mime_type, |ct| {
            ct.ctype().eq_ignore_ascii_case("image") && ct.subtype().is_some()
        })
        .unwrap_or(false)
        && header(part, "Content-Disposition")
            .and_then(|value| with_content_type(value, |cd| cd.is_inline()))
            .unwrap_or(false);
    let inline = referenced_by_html || declared_inline_image;
    if !part.filename.is_empty() || inline {
        attachments.push(crate::types::MessageAttachment {
            id: part_reference(path),
            filename: if part.filename.is_empty() {
                "inline-image".into()
            } else {
                crate::filename::normalize_filename(&part.filename)
            },
            mime_type: if part.mime_type.is_empty() {
                "application/octet-stream".into()
            } else {
                part.mime_type.clone()
            },
            size: part.body.size,
            content_id,
            inline,
        });
    }
    // The root detached S/MIME signature (`smime.p7s`, the direct second
    // child) is processed evidence, not a downloadable attachment. Root
    // only: the same part nested anywhere else stays visible, so an
    // unsigned outer message cannot hide an attachment behind a nested
    // signed part (anti-MIME-smuggling).
    let hide_root_signature = path == "0" && root_is_detached_smime(part);
    for (index, child) in part.parts.iter().enumerate() {
        if hide_root_signature && index == 1 && is_pkcs7_signature_part(child) {
            continue;
        }
        collect_attachments(
            child,
            &format!("{path}.{index}"),
            referenced_cids,
            attachments,
        );
    }
}

/// Truncates before any bare `\r` (not followed by `\n`) and ensures a
/// trailing `\n` so `mail_parser::parsers::MessageStream::parse_*` parses
/// exactly one header field (preserving valid `\r\n` + WSP folding and
/// stopping at bare line breaks).
fn single_header_bytes(value: &str) -> String {
    let bytes = value.as_bytes();
    let end = bytes
        .iter()
        .enumerate()
        .find(|&(i, &b)| b == b'\r' && bytes.get(i + 1) != Some(&b'\n'))
        .map_or(value.len(), |(i, _)| i);
    let mut raw = String::with_capacity(end + 1);
    raw.push_str(&value[..end]);
    raw.push('\n');
    raw
}

fn with_content_type<T>(
    value: &str,
    f: impl FnOnce(&mail_parser::ContentType<'_>) -> T,
) -> Option<T> {
    let raw = single_header_bytes(value);
    let ct = MessageStream::new(raw.as_bytes())
        .parse_content_type()
        .into_content_type()?;
    Some(f(&ct))
}

pub(crate) fn with_parsed_addresses<T>(
    value: &str,
    f: impl FnOnce(&mail_parser::Address<'_>) -> T,
) -> Option<T> {
    let raw = single_header_bytes(value);
    let addresses = MessageStream::new(raw.as_bytes())
        .parse_address()
        .into_address()?;
    Some(f(&addresses))
}

fn parse_content_id(value: &str) -> Option<String> {
    let raw = single_header_bytes(value);
    MessageStream::new(raw.as_bytes())
        .parse_id()
        .into_text_list()?
        .into_iter()
        .map(|id| id.trim().to_string())
        .find(|id| !id.is_empty())
}

fn has_media_type(value: &str, media_type: &str, subtype: &str) -> bool {
    with_content_type(value, |ct| {
        ct.ctype().eq_ignore_ascii_case(media_type)
            && ct
                .subtype()
                .is_some_and(|s| s.eq_ignore_ascii_case(subtype))
    })
    .unwrap_or(false)
}

/// Whether `part`'s media type (from its `mime_type`, falling back to its
/// `Content-Type` header) is `media`.
fn part_media_type(part: &MimePart, media: &str) -> bool {
    let Some((media_type, subtype)) = media.split_once('/') else {
        return false;
    };
    has_media_type(&part.mime_type, media_type, subtype)
        || header(part, "Content-Type").is_some_and(|v| has_media_type(v, media_type, subtype))
}

/// The `name` parameter of `part`'s `Content-Type` header, if present.
/// Delegates RFC 2045/2231 parsing (comments, quoted `;`, escapes,
/// continuations) to `mail-parser`.
fn content_type_param(part: &MimePart, name: &str) -> Option<String> {
    let lowered = name.to_ascii_lowercase();
    with_content_type(header(part, "Content-Type")?, |ct| {
        ct.attribute(&lowered).map(str::to_owned)
    })?
}

/// Whether the root part is a detached S/MIME message: `multipart/signed`
/// whose `protocol` names an S/MIME signature.
fn root_is_detached_smime(part: &MimePart) -> bool {
    part_media_type(part, "multipart/signed")
        && content_type_param(part, "protocol")
            .is_some_and(|protocol| is_pkcs7_signature_media(protocol.trim()))
}

fn is_pkcs7_signature_media(media: &str) -> bool {
    media.eq_ignore_ascii_case("application/pkcs7-signature")
        || media.eq_ignore_ascii_case("application/x-pkcs7-signature")
}

fn is_pkcs7_signature_part(part: &MimePart) -> bool {
    part_media_type(part, "application/pkcs7-signature")
        || part_media_type(part, "application/x-pkcs7-signature")
}

fn escape_html_attribute(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn decoded_base64_len(encoded_len: usize) -> Option<usize> {
    let trailing_bytes = match encoded_len % 4 {
        0 => 0,
        2 => 1,
        3 => 2,
        _ => return None,
    };
    (encoded_len / 4)
        .checked_mul(3)
        .and_then(|length| length.checked_add(trailing_bytes))
}

pub fn decode_attachment_data(data: &str) -> Result<Vec<u8>, String> {
    let encoded = data.trim_end_matches('=');
    let decoded_len = decoded_base64_len(encoded.len())
        .ok_or_else(|| "Gmail returned invalid attachment data".to_string())?;
    if decoded_len > MAX_ATTACHMENT_BYTES {
        return Err("Gmail attachment exceeds the 18 MB local limit".into());
    }

    let bytes = URL_SAFE_NO_PAD
        .decode(encoded)
        .map_err(|error| format!("Invalid Gmail base64url attachment: {error}"))?;
    if bytes.len() > MAX_ATTACHMENT_BYTES {
        return Err("Gmail attachment exceeds the 18 MB local limit".into());
    }
    Ok(bytes)
}

/// The stable local reference for the attachment at MIME `path`.
///
/// Gmail mints a new `attachmentId` every time a message is fetched, and sync
/// refetches a whole thread on any label change (including marking it read),
/// so a provider ID shown to the reader can be gone from the cache by the time
/// they click it. The part path is fixed for the life of the message.
fn part_reference(path: &str) -> String {
    format!("part:{path}")
}

/// Finds the attachment part named by `reference`: its stable part reference,
/// or a Gmail attachment ID handed out by builds that exposed provider IDs.
fn find_attachment_part<'a>(
    message: &'a RawMessage,
    reference: &str,
) -> Result<(String, &'a MimePart), String> {
    fn find<'a>(part: &'a MimePart, path: &str, reference: &str) -> Option<(String, &'a MimePart)> {
        if (!part.filename.is_empty() || header(part, "Content-ID").is_some())
            && (part.body.attachment_id.as_deref() == Some(reference)
                || part_reference(path) == reference)
        {
            return Some((part_reference(path), part));
        }
        part.parts
            .iter()
            .enumerate()
            .find_map(|(index, child)| find(child, &format!("{path}.{index}"), reference))
    }

    find(&message.payload, "0", reference).ok_or_else(|| "Attachment not found".to_string())
}

/// Resolves any accepted attachment reference to its stable part reference,
/// the ID `normalize` reports for it.
pub fn attachment_part_reference(message: &RawMessage, reference: &str) -> Result<String, String> {
    find_attachment_part(message, reference).map(|(reference, _)| reference)
}

pub fn attachment_bytes_from_payload(
    message: &RawMessage,
    attachment_reference: &str,
) -> Result<Option<Vec<u8>>, String> {
    let (_, part) = find_attachment_part(message, attachment_reference)?;
    part.body
        .data
        .as_deref()
        .map(decode_attachment_data)
        .transpose()
}

/// Metadata-only availability check; does not decode or fetch attachment bytes.
pub fn attachment_payload_available(message: &RawMessage, reference: &str) -> Result<bool, String> {
    find_attachment_part(message, reference).map(|(_, part)| part.body.data.is_some())
}

/// Resolves an attachment reference to the provider attachment ID in this
/// copy of the message, or `None` when the payload carries no provider ID.
pub fn provider_attachment_id_from_payload(
    message: &RawMessage,
    attachment_reference: &str,
) -> Result<Option<String>, String> {
    find_attachment_part(message, attachment_reference)
        .map(|(_, part)| part.body.attachment_id.clone())
}

/// Tags that open an HTML document or fragment. A plain-text body that
/// begins with one of them is markup, not text the sender wrote.
const HTML_OPENING_TAGS: &[&str] = &[
    "!doctype", "html", "head", "body", "meta", "style", "div", "p", "table", "span", "font",
    "center", "br",
];

/// Whether a plain-text body is really HTML: it opens with an HTML tag and
/// the tag closes. Text that merely starts with `<` (an address such as
/// `<ann@example.com>`) is not.
fn is_html_markup(text: &str) -> bool {
    let Some(rest) = text.trim_start().strip_prefix('<') else {
        return false;
    };
    let name_end = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '!'))
        .unwrap_or(rest.len());
    let (name, after) = rest.split_at(name_end);
    HTML_OPENING_TAGS
        .iter()
        .any(|tag| tag.eq_ignore_ascii_case(name))
        && after.starts_with(|c: char| c == '>' || c == '/' || c.is_ascii_whitespace())
        && after.contains('>')
}

/// Byte length of the HTML line break (`<br>`, `<BR/>`, `<br />`) at the
/// start of `text`, including one newline that directly follows it.
fn line_break_tag_len(text: &str) -> Option<usize> {
    if !text.get(..3)?.eq_ignore_ascii_case("<br") {
        return None;
    }
    let rest = text[3..].trim_start_matches([' ', '\t']);
    let rest = rest.strip_prefix('/').unwrap_or(rest).strip_prefix('>')?;
    let rest = rest
        .strip_prefix("\r\n")
        .or_else(|| rest.strip_prefix('\n'))
        .unwrap_or(rest);
    Some(text.len() - rest.len())
}

/// `text` with each HTML line break replaced by a newline, or `None` when it
/// has none. Some mailers paste `<br>` tags into an otherwise plain body.
fn replace_line_break_tags(text: &str) -> Option<String> {
    let mut replaced = String::with_capacity(text.len());
    let mut rest = text;
    let mut found = false;
    while let Some(start) = rest.find('<') {
        replaced.push_str(&rest[..start]);
        rest = &rest[start..];
        if let Some(len) = line_break_tag_len(rest) {
            replaced.push('\n');
            rest = &rest[len..];
            found = true;
        } else {
            replaced.push('<');
            rest = &rest[1..];
        }
    }
    replaced.push_str(rest);
    found.then_some(replaced)
}

/// A message's plain-text body as text. Some senders put an HTML document in
/// the text/plain part; that body is flattened like an HTML-only message so
/// previews, search, quoting, and AI context never show raw markup. Stray
/// `<br>` tags become line breaks. A stylesheet leaked ahead of the message
/// text is dropped; text that is nothing but CSS stays as written.
pub fn readable_body_text(text: String) -> String {
    if is_html_markup(&text) {
        return html_to_text(&text);
    }
    let text = replace_line_break_tags(&text).unwrap_or(text);
    match after_leading_stylesheet(&text) {
        Some(rest) if !rest.is_empty() => rest.to_string(),
        _ => text,
    }
}

/// The share of the HTML's distinct words a text/plain alternative must also
/// contain to stand in for it. Converter-made alternatives and quoted replies
/// carry nearly all of them; stubs ("your email software can't display
/// this"), unfilled templates, and stale copies fall well below half, while
/// short notification summaries sit just above it.
const MIN_PLAIN_COVERAGE: f64 = 0.5;

/// The fewest distinct HTML words worth comparing. A short message gives too
/// little evidence to judge, so its plain alternative stays trusted.
const MIN_COMPARED_WORDS: usize = 20;

/// The share of `html_text`'s distinct words that `plain` also contains; 1
/// when the HTML has fewer than `MIN_COMPARED_WORDS` to compare.
fn plain_coverage(plain: &str, html_text: &str) -> f64 {
    let html_words = content_words(html_text);
    if html_words.len() < MIN_COMPARED_WORDS {
        return 1.0;
    }
    let plain_words = content_words(plain);
    html_words.intersection(&plain_words).count() as f64 / html_words.len() as f64
}

/// Lowercased words of two or more letters or digits. URLs are skipped,
/// since plain alternatives spell out links the HTML keeps in attributes.
fn content_words(text: &str) -> HashSet<String> {
    text.split_whitespace()
        .map(str::to_lowercase)
        .filter(|piece| {
            !(piece.contains("://") || piece.starts_with("www.") || piece.contains("mailto:"))
        })
        .flat_map(|piece| {
            piece
                .split(|c: char| !c.is_alphanumeric())
                .filter(|word| word.chars().count() >= 2)
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .collect()
}

/// Delimiters of common template merge fields (`${name}`, `{{name}}`,
/// `%%name%%`, `*|NAME|*`) that a mailing system replaces before sending.
/// `%name%` is matched separately by [`template_fields`].
const TEMPLATE_FIELD_DELIMITERS: [(&str, &str); 4] =
    [("${", "}"), ("{{", "}}"), ("%%", "%%"), ("*|", "|*")];

/// The merge fields left in `text`, each as its opening delimiter and name.
/// A name is one word of letters, digits, `_`, `-`, or `.` that starts with
/// a letter, so prose, prices, and code blocks rarely match.
fn template_fields(text: &str) -> HashSet<(&'static str, &str)> {
    let mut fields = HashSet::new();
    for (open, close) in TEMPLATE_FIELD_DELIMITERS {
        let mut rest = text;
        while let Some(start) = rest.find(open) {
            rest = &rest[start + open.len()..];
            let Some(end) = rest.find(close) else { break };
            let name = rest[..end].trim_matches(' ');
            if (1..=64).contains(&name.len())
                && name.starts_with(|c: char| c.is_ascii_alphabetic())
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
            {
                fields.insert((open, name));
                rest = &rest[end + close.len()..];
            }
        }
    }
    // `%name%`, held to a stricter name: three or more letters or `_`, in a
    // word that is not a link, so percent-encoding (`%C2%A0text%20`) and
    // percentages never match.
    for word in text
        .split_whitespace()
        .filter(|word| !(word.contains("://") || word.starts_with("www.")))
    {
        let mut rest = word;
        while let Some(start) = rest.find('%') {
            rest = &rest[start + 1..];
            let Some(end) = rest.find('%') else { break };
            let name = &rest[..end];
            if (3..=64).contains(&name.len())
                && name.chars().all(|c| c.is_ascii_alphabetic() || c == '_')
            {
                fields.insert(("%", name));
                rest = &rest[end + 1..];
            }
        }
    }
    fields
}

fn select_bodies(
    part: &MimePart,
    html: &mut Option<String>,
    text: &mut Option<String>,
    decoded_body_bytes: &mut usize,
    decode_charset: bool,
) -> Result<(), String> {
    // A named part is an attachment even when its content type is text.
    if part.filename.is_empty() {
        let body = match part.mime_type.as_str() {
            "text/html" if html.is_none() => Some(&mut *html),
            "text/plain" if text.is_none() => Some(&mut *text),
            _ => None,
        };
        if let (Some(body), Some(data)) = (body, part.body.data.as_deref()) {
            let charset = decode_charset
                .then(|| content_type_param(part, "charset"))
                .flatten();
            *body = Some(decode_body(data, charset.as_deref(), decoded_body_bytes)?);
        }
    }
    for child in &part.parts {
        if html.is_some() && text.is_some() {
            break;
        }
        select_bodies(child, html, text, decoded_body_bytes, decode_charset)?;
    }
    Ok(())
}

fn decode_body(
    value: &str,
    charset: Option<&str>,
    decoded_body_bytes: &mut usize,
) -> Result<String, String> {
    let encoded = value.trim_end_matches('=');
    let decoded_len = decoded_base64_len(encoded.len())
        .ok_or_else(|| "Gmail returned invalid body data".to_string())?;
    let next_size = decoded_body_bytes
        .checked_add(decoded_len)
        .ok_or_else(|| "Decoded MIME body size overflow".to_string())?;
    if next_size > MAX_DECODED_BODY_BYTES {
        return Err(format!(
            "Decoded MIME bodies exceed the {} MB limit",
            MAX_DECODED_BODY_BYTES / 1024 / 1024
        ));
    }
    let bytes = URL_SAFE_NO_PAD
        .decode(encoded)
        .map_err(|error| format!("Invalid Gmail base64url body: {error}"))?;
    *decoded_body_bytes = decoded_body_bytes
        .checked_add(bytes.len())
        .ok_or_else(|| "Decoded MIME body size overflow".to_string())?;
    if *decoded_body_bytes > MAX_DECODED_BODY_BYTES {
        return Err(format!(
            "Decoded MIME bodies exceed the {} MB limit",
            MAX_DECODED_BODY_BYTES / 1024 / 1024
        ));
    }
    Ok(
        match charset.and_then(|label| charset_decoder(label.trim().as_bytes())) {
            Some(decode) => decode(&bytes),
            None => String::from_utf8_lossy(&bytes).into_owned(),
        },
    )
}

pub(crate) fn header<'a>(part: &'a MimePart, name: &str) -> Option<&'a str> {
    part.headers
        .iter()
        .find(|header| header.name.eq_ignore_ascii_case(name))
        .map(|header| header.value.as_str())
}

/// The unsubscribe options a message's headers advertise, without the HTML
/// body fallback. A header that only names a one-click POST endpoint yields
/// metadata with no option, which still marks the message as list mail.
pub fn unsubscribe_metadata(part: &MimePart) -> Option<UnsubscribeMetadata> {
    let urls = parse_list_urls(header(part, "List-Unsubscribe")?);
    // RFC 8058 requires a verified DKIM signature covering both unsubscribe
    // headers. This function never sees that evidence and so only derives
    // manual alternatives; the verified path is
    // [`one_click_unsubscribe_url`], gated on client-side DKIM results.
    let mailto_url = urls
        .iter()
        .filter(|url| !has_userinfo(url))
        .find(|url| url.scheme().eq_ignore_ascii_case("mailto"))
        .map(Url::to_string);
    let mut web_urls = urls
        .iter()
        .filter(|url| url.scheme().eq_ignore_ascii_case("https"));
    // When a sender advertises a dedicated POST endpoint, the first HTTPS
    // URI is that endpoint and must not be opened with GET. It is picked
    // before unsafe URIs (userinfo, a non-default port) are set aside, so a
    // later preferences page is still offered when the endpoint itself is
    // unsafe. Without such a page, the body link supplies the manual option.
    let advertises_post = header(part, "List-Unsubscribe-Post").is_some_and(|value| {
        value
            .trim()
            .eq_ignore_ascii_case("List-Unsubscribe=One-Click")
    });
    let one_click_endpoint = if advertises_post {
        web_urls.next().filter(|url| is_https(url))
    } else {
        None
    };
    let web_url = web_urls.find(|url| is_https(url)).map(Url::to_string);
    if mailto_url.is_none() && web_url.is_none() && one_click_endpoint.is_none() {
        return None;
    }
    Some(UnsubscribeMetadata {
        mailto_url,
        web_url,
        body_url: None,
        list_id: header(part, "List-ID")
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned),
    })
}

/// The RFC 8058 one-click POST endpoint a message advertises, when its
/// headers offer one: `List-Unsubscribe-Post` must be exactly
/// `List-Unsubscribe=One-Click`, and the endpoint is the first HTTPS URI in
/// `List-Unsubscribe`, refused when it carries userinfo or a non-default
/// port (mirroring [`unsubscribe_metadata`]'s endpoint pick). Callers must
/// only act on the result after verifying that a DKIM signature covers
/// both unsubscribe headers — this function checks the headers' shape, not
/// their authenticity.
pub fn one_click_unsubscribe_url(part: &MimePart) -> Option<String> {
    let advertises_post = header(part, "List-Unsubscribe-Post").is_some_and(|value| {
        value
            .trim()
            .eq_ignore_ascii_case("List-Unsubscribe=One-Click")
    });
    if !advertises_post {
        return None;
    }
    let urls = parse_list_urls(header(part, "List-Unsubscribe")?);
    let endpoint = urls
        .iter()
        .find(|url| url.scheme().eq_ignore_ascii_case("https"))
        .filter(|url| is_https(url))?;
    Some(endpoint.to_string())
}

fn has_userinfo(url: &Url) -> bool {
    !url.username().is_empty() || url.password().is_some()
}

fn parse_list_urls(value: &str) -> Vec<Url> {
    with_parsed_addresses(value, |addresses| {
        addresses
            .iter()
            .filter_map(|address| {
                let candidate: String = address
                    .address()?
                    .chars()
                    .filter(|character| !character.is_ascii_whitespace())
                    .collect();
                let url = Url::parse(&candidate).ok()?;
                matches!(
                    url.scheme().to_ascii_lowercase().as_str(),
                    "https" | "mailto"
                )
                .then_some(url)
            })
            .collect()
    })
    .unwrap_or_default()
}

fn is_https(url: &Url) -> bool {
    url.scheme().eq_ignore_ascii_case("https")
        && url.host_str().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none_or(|port| port == 443)
}

fn split_addresses(value: &str) -> Vec<String> {
    with_parsed_addresses(value, |list| {
        list.iter()
            .filter_map(|address| {
                let email = address.address()?.trim();
                if email.is_empty() {
                    return None;
                }
                let name = address.name().unwrap_or_default().trim();
                Some(if name.is_empty() {
                    email.to_owned()
                } else {
                    format!("{name} <{email}>")
                })
            })
            .collect()
    })
    .unwrap_or_default()
}

fn millis_to_rfc3339(value: &str) -> Option<String> {
    value
        .parse::<i64>()
        .ok()
        .and_then(chrono::DateTime::<chrono::Utc>::from_timestamp_millis)
        .map(|date| date.to_rfc3339())
}

fn normalize_date(value: &str) -> Option<String> {
    chrono::DateTime::parse_from_rfc2822(value)
        .or_else(|_| chrono::DateTime::parse_from_rfc3339(value))
        .ok()
        .map(|date| date.to_rfc3339())
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;

    fn body_references_content_id(body_html: &str, content_id: &str) -> bool {
        crate::html::referenced_content_ids(body_html).contains(&content_id.to_ascii_lowercase())
    }

    #[test]
    fn attachment_decoded_size_policy_includes_the_limit() {
        let exact_encoded_len = MAX_ATTACHMENT_BYTES / 3 * 4;
        assert_eq!(
            decoded_base64_len(exact_encoded_len),
            Some(MAX_ATTACHMENT_BYTES)
        );
        assert_eq!(
            decoded_base64_len(exact_encoded_len + 2),
            Some(MAX_ATTACHMENT_BYTES + 1)
        );
        assert_eq!(decoded_base64_len(exact_encoded_len + 1), None);
    }

    #[test]
    fn decodes_padded_and_unpadded_attachment_data() {
        assert_eq!(decode_attachment_data("SGVsbG8").unwrap(), b"Hello");
        assert_eq!(decode_attachment_data("SGVsbG8=").unwrap(), b"Hello");
    }

    #[test]
    fn decoded_body_limit_accepts_exactly_the_limit_and_rejects_above_it() {
        let exact = URL_SAFE_NO_PAD.encode(vec![b'a'; MAX_DECODED_BODY_BYTES]);
        let mut decoded = 0;
        assert_eq!(
            decode_body(&exact, None, &mut decoded).unwrap().len(),
            MAX_DECODED_BODY_BYTES
        );

        let above = URL_SAFE_NO_PAD.encode(vec![b'a'; MAX_DECODED_BODY_BYTES + 1]);
        assert!(decode_body(&above, None, &mut 0).is_err());
    }

    #[test]
    fn mime_structure_limits_include_the_boundary() {
        let mut exact_depth = MimePart::default();
        for _ in 1..MAX_MIME_DEPTH {
            exact_depth = MimePart {
                parts: vec![exact_depth],
                ..Default::default()
            };
        }
        assert!(validate_mime_structure(&exact_depth).is_ok());
        let above_depth = MimePart {
            parts: vec![exact_depth],
            ..Default::default()
        };
        assert!(validate_mime_structure(&above_depth)
            .unwrap_err()
            .contains("depth"));

        let exact_parts = MimePart {
            parts: vec![MimePart::default(); MAX_MIME_PARTS - 1],
            ..Default::default()
        };
        assert!(validate_mime_structure(&exact_parts).is_ok());
        let above_parts = MimePart {
            parts: vec![MimePart::default(); MAX_MIME_PARTS],
            ..Default::default()
        };
        assert!(validate_mime_structure(&above_parts)
            .unwrap_err()
            .contains("part limit"));
    }

    #[test]
    fn header_limits_include_the_boundary() {
        let header = MimeHeader {
            name: String::new(),
            value: String::new(),
        };
        let exact_count = MimePart {
            headers: vec![header.clone(); MAX_MESSAGE_HEADERS],
            ..Default::default()
        };
        assert!(validate_mime_structure(&exact_count).is_ok());
        let above_count = MimePart {
            headers: vec![header; MAX_MESSAGE_HEADERS + 1],
            ..Default::default()
        };
        assert!(validate_mime_structure(&above_count)
            .unwrap_err()
            .contains("header limit"));

        let exact_bytes = MimePart {
            headers: vec![MimeHeader {
                name: String::new(),
                value: "x".repeat(MAX_MESSAGE_HEADER_BYTES),
            }],
            ..Default::default()
        };
        assert!(validate_mime_structure(&exact_bytes).is_ok());
        let above_bytes = MimePart {
            headers: vec![MimeHeader {
                name: String::new(),
                value: "x".repeat(MAX_MESSAGE_HEADER_BYTES + 1),
            }],
            ..Default::default()
        };
        assert!(validate_mime_structure(&above_bytes)
            .unwrap_err()
            .contains("headers"));
    }

    fn part(kind: &str, body: impl AsRef<[u8]>) -> MimePart {
        MimePart {
            mime_type: kind.into(),
            body: MimeBody {
                data: Some(URL_SAFE_NO_PAD.encode(body)),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[test]
    fn uses_declared_charsets_for_provider_bytes_and_preserves_the_legacy_utf8_path() {
        for (media, charset, bytes, expected_html, expected_text) in [
            ("text/plain", "ISO-8859-1", &b"caf\xe9"[..], "", "café"),
            (
                "text/html",
                "Windows-1252",
                &b"<p>\x80 and \x93quotes\x94</p>"[..],
                "<p>€ and “quotes”</p>",
                "€ and “quotes”",
            ),
            (
                "text/plain",
                "Shift_JIS",
                &b"\x93\xfa\x96\x7b"[..],
                "",
                "日本",
            ),
            ("text/plain", "x-unknown", "café".as_bytes(), "", "café"),
        ] {
            let mut message: RawMessage =
                serde_json::from_value(serde_json::json!({"id":"m", "threadId":"t", "payload":{}}))
                    .unwrap();
            message.payload = part(media, bytes);
            message.payload.headers.push(MimeHeader {
                name: "cOnTeNt-TyPe".into(),
                value: format!("{media}; other=\"x;y\";\r\n ChArSeT = \"{charset}\""),
            });
            message.decode_body_charset = true;

            let normalized = normalize(&message).unwrap();
            assert_eq!(normalized.body_html, expected_html);
            assert_eq!(normalized.body_text.trim(), expected_text);

            // Metadata saved before the flag existed can contain UTF-8 bytes
            // under the original legacy charset header.
            message.decode_body_charset = false;
            message.payload.body.data = Some(URL_SAFE_NO_PAD.encode("café"));
            let stored = serde_json::to_value(&message).unwrap();
            assert!(stored.get("decodeBodyCharset").is_none());
            let restored = serde_json::from_value(stored).unwrap();
            assert_eq!(normalize(&restored).unwrap().body_text.trim(), "café");
        }
    }

    #[test]
    fn body_budget_counts_only_the_first_available_part_of_each_body_type() {
        let oversized = vec![b'x'; MAX_DECODED_BODY_BYTES + 1];
        let mut duplicate = part("text/plain", "");
        duplicate.body.data = Some("invalid!".into());
        let mut tree = MimePart {
            parts: vec![
                part("application/octet-stream", &oversized),
                part("text/plain", "plain"),
                duplicate,
                part("text/html", "<b>html</b>"),
                part("text/html", &oversized),
            ],
            ..Default::default()
        };

        let (mut html, mut text, mut decoded) = (None, None, 0);
        select_bodies(&tree, &mut html, &mut text, &mut decoded, true).unwrap();
        assert_eq!(html.as_deref(), Some("<b>html</b>"));
        assert_eq!(text.as_deref(), Some("plain"));
        assert_eq!(decoded, "plain<b>html</b>".len());

        tree.parts[3] = part("text/html", &oversized[..MAX_DECODED_BODY_BYTES]);
        let error = select_bodies(&tree, &mut None, &mut None, &mut 0, true).unwrap_err();
        assert!(error.contains("exceed the 8 MB limit"));
    }

    #[test]
    fn selects_plain_and_html_from_nested_multipart_and_ignores_attachments() {
        let message = RawMessage {
            id: "m".into(),
            thread_id: "t".into(),
            label_ids: vec!["INBOX".into()],
            snippet: "hello".into(),
            internal_date: "0".into(),
            payload: MimePart {
                headers: vec![
                    MimeHeader {
                        name: "subject".into(),
                        value: "A subject".into(),
                    },
                    MimeHeader {
                        name: "From".into(),
                        value: "a@example.com".into(),
                    },
                ],
                parts: vec![
                    part("text/plain", "plain"),
                    MimePart {
                        parts: vec![part("text/html", "<b>html</b>")],
                        ..Default::default()
                    },
                    MimePart {
                        filename: "notes.txt".into(),
                        ..part("text/plain", "attachment")
                    },
                ],
                ..Default::default()
            },
            smime_unwrapped: false,
            decode_body_charset: false,
        };
        let normalized = normalize(&message).unwrap();
        assert_eq!(normalized.subject, "A subject");
        assert_eq!(normalized.body_text, "plain");
        assert_eq!(normalized.body_html, "<b>html</b>");
        assert_eq!(normalized.attachments.len(), 1);
        assert_eq!(normalized.attachments[0].filename, "notes.txt");
        assert_eq!(normalized.attachments[0].id, "part:0.2");
        assert_eq!(
            attachment_bytes_from_payload(&message, "part:0.2").unwrap(),
            Some(b"attachment".to_vec())
        );
    }

    #[test]
    fn derives_body_text_from_html_when_no_plain_part_exists() {
        let message = RawMessage {
            id: "m".into(),
            thread_id: "t".into(),
            label_ids: vec![],
            snippet: String::new(),
            internal_date: "0".into(),
            payload: part("text/html", "<p>Jody, this is the math.</p>"),
            smime_unwrapped: false,
            decode_body_charset: false,
        };
        let normalized = normalize(&message).unwrap();
        assert_eq!(normalized.body_text.trim(), "Jody, this is the math.");
    }

    #[test]
    fn html_body_text_omits_styles_with_attributes_in_documents_and_fragments() {
        let fixtures = [
            "<!doctype html><html><head data-layout=\"email\"><style type=\"text/css\">@media screen and (max-width: 767px) { table tbody { display: block; } }</style></head><body><table><tr><td>Your appointment is reserved.</td></tr></table></body></html>",
            "<div><STYLE media=\"screen\" data-note=\"a > b\">.card > p { color: red; }</STYLE><p>Your appointment is reserved.</p><script type=\"text/javascript\">alert('hidden')</script></div>",
        ];
        for html in fixtures {
            for mime_type in ["text/html", "text/plain"] {
                let message = RawMessage {
                    id: "m".into(),
                    thread_id: "t".into(),
                    label_ids: vec![],
                    snippet: String::new(),
                    internal_date: "0".into(),
                    payload: part(mime_type, html),
                    smime_unwrapped: false,
                    decode_body_charset: false,
                };
                let normalized = normalize(&message).unwrap();
                assert_eq!(
                    normalized.body_text.trim(),
                    "Your appointment is reserved.",
                    "{mime_type}: {html}"
                );
                if mime_type == "text/html" {
                    assert_eq!(normalized.body_html, html, "sender HTML stays intact");
                }
            }
        }
    }

    #[test]
    fn extracted_html_text_never_contains_active_attributes_or_non_content_blocks() {
        let html = concat!(
            "<head data-note=\"a > b\"><title>Hidden title</title></head>",
            "<style media=screen>.x:after { content: '</head><p>hidden css</p>'; }</style>",
            "<script type=text/javascript>const x = '</head><p>hidden script</p>';</script>",
            "<template data-id=x><template>Hidden nested template</template>Still hidden</template>",
            "<!-- Hidden comment --><noscript class=fallback>Hidden fallback</noscript>",
            "<img src=\"https://example.com/tracking.png\" onerror=\"alert('hidden handler')\">",
            "<p onclick=\"alert('hidden click')\">Visible &amp; safe <b>text</b>.</p>",
            "<pre>&lt;style&gt;p { color: red; }&lt;/style&gt;</pre>",
        );
        assert_eq!(
            html_to_text(html),
            "Visible & safe text.\n<style>p { color: red; }</style>",
        );
    }

    #[test]
    fn reads_an_html_document_in_the_plain_part_as_html() {
        let document = "<html><head><meta http-equiv=\"Content-Type\" content=\"text/html\"><style>p { color: red; }</style></head><body><p>Hi Parents, we need help.</p></body></html>";
        let fragment = "\n<div dir=\"ltr\">Lunch at <b>noon</b>?<br>Thanks</div>";
        for (plain, expected) in [
            (document, "Hi Parents, we need help."),
            (fragment, "Lunch at noon?"),
        ] {
            let mut payload = part("multipart/alternative", "");
            payload.parts = vec![
                part("text/plain", plain),
                part("text/html", "<p>html part</p>"),
            ];
            let message = RawMessage {
                id: "m".into(),
                thread_id: "t".into(),
                label_ids: vec![],
                snippet: String::new(),
                internal_date: "0".into(),
                payload,
                smime_unwrapped: false,
                decode_body_charset: false,
            };
            let text = normalize(&message).unwrap().body_text;
            assert!(text.contains(expected), "{text}");
            assert!(
                !text.contains('<') && !text.contains("color: red"),
                "{text}"
            );
        }
    }

    fn alternative(plain: &str, html: &str) -> MimePart {
        let mut payload = part("multipart/alternative", "");
        payload.parts = vec![part("text/plain", plain), part("text/html", html)];
        payload
    }

    fn body_text_of(payload: MimePart) -> String {
        let message = RawMessage {
            id: "m".into(),
            thread_id: "t".into(),
            label_ids: vec![],
            snippet: String::new(),
            internal_date: "0".into(),
            payload,
            smime_unwrapped: false,
            decode_body_charset: false,
        };
        normalize(&message).unwrap().body_text
    }

    #[test]
    fn reads_the_html_when_the_plain_part_misses_most_of_what_it_says() {
        // An alternative nested in multipart/related with an inline image.
        let mut related = part("multipart/related", "");
        related.parts = vec![
            alternative(
                "Your email software can't display this newsletter. View it online: https://example.com/view",
                "<table><tr><td><img src=\"cid:logo\">Spring sale starts today.</td></tr><tr><td>Every jacket, boot, and winter hat is thirty percent off through Sunday at all our downtown and suburban locations.</td></tr></table>",
            ),
            part("image/png", "png"),
        ];
        for (payload, expected) in [
            // A flat alternative whose template fields were never filled in.
            (
                alternative(
                    "${H1-Headline-Text}\n${Para-Copy-Text}\n${CTA-TEXT} <https://example.com/a>\n\u{2022} Planning for growth",
                    "<div><h1>Preparing for what\u{2019}s ahead</h1><p>Leaders share an exclusive conversation on the questions business owners ask most, whether focused on growth or a transition.</p><ul><li>Planning for growth</li></ul></div>",
                ),
                "Preparing for what\u{2019}s ahead",
            ),
            (related, "Spring sale starts today."),
        ] {
            let text = body_text_of(payload);
            assert!(text.starts_with(expected), "{text}");
        }
    }

    #[test]
    fn reads_the_html_when_the_plain_part_holds_merge_fields_the_html_filled_in() {
        // Plain parts that carry nearly all of the HTML's words, so only the
        // unfilled fields give them away: a flat alternative, and one nested
        // in multipart/related with an inline image, in different syntaxes.
        let story = "kicks off today with five days of technical deep dives into identity and data security you will not want to miss";
        let mut related = part("multipart/related", "");
        related.parts = vec![
            alternative(
                &format!("Hi {{{{ first_name }}}},\n*|EVENT_NAME|* {story}."),
                &format!("<table><tr><td>Hi Sam,</td></tr><tr><td><img src=\"cid:logo\">Innovation Week {story}.</td></tr></table>"),
            ),
            part("image/png", "png"),
        ];
        for (payload, expected) in [
            (
                alternative(
                    &format!("${{mkto-article-pl-text-1}} <https://example.com/a> {story}."),
                    &format!("<p>Innovation Week {story}.</p>"),
                ),
                "Innovation Week kicks off today",
            ),
            (related, "Hi Sam,\nInnovation Week kicks off today"),
            // A single-percent field the HTML left only in its <title>.
            (
                alternative(
                    &format!("%title%\nApplied AI {story}."),
                    &format!("<html><head><title>%title%</title></head><body><p>Applied AI {story}.</p></body></html>"),
                ),
                "Applied AI kicks off today",
            ),
        ] {
            let text = body_text_of(payload);
            assert!(text.starts_with(expected), "{text}");
            assert!(template_fields(&text).is_empty(), "{text}");
        }
    }

    #[test]
    fn keeps_a_plain_part_that_says_what_the_html_says() {
        for (plain, html) in [
            // A quoted reply keeps the markers quote folding reads.
            (
                "Thursday works.\n\nOn Mon, Ann wrote:\n> Can we meet this week?\n> Lunch is on me.",
                "<div>Thursday works.</div><blockquote>On Mon, Ann wrote:<br>Can we meet this week?<br>Lunch is on me.</blockquote>",
            ),
            // Template syntax the sender meant to show, in both alternatives.
            ("Set ${HOME} and run {{ build }}.", "<p>Set <code>${HOME}</code> and run <code>{{ build }}</code>.</p>"),
            // An unrendered template in both alternatives; the plain part is no worse.
            ("${Headline}\nSee you there", "<h1>${Headline}</h1><p>See you there</p>"),
            // Braces and percents that are not merge fields.
            ("Prices up 5%% to 10%% {{ }} ${1}", "<p>Prices up 5%% to 10%% {{ }} ${1}</p>"),
            // Percentages, short names, and percent-encoded links in the plain part only.
            (
                "Save 20% today, 15% later, %ab% codes. Shop <https://example.com/a%C2%A0text%20b>",
                "<p>Save 20% today, 15% later, %ab% codes. <a href=\"https://example.com/a%C2%A0text%20b\">Shop</a></p>",
            ),
            // Links spelled out in the plain part only.
            ("Read the report <https://example.com/r> today", "<p>Read the <a href=\"https://example.com/r\">report</a> today</p>"),
        ] {
            assert_eq!(body_text_of(alternative(plain, html)), plain);
        }
    }

    #[test]
    fn reads_the_html_when_the_plain_part_carries_line_break_tags() {
        for (plain, html, expected) in [
            // A short confirmation whose plain part repeats the HTML's markup.
            (
                "Hi Sam,<br><br>Your table for four is confirmed.<br><br>The Grill",
                "<div> Hi Sam,<br><br>Your table for four is confirmed.<br><br>The Grill</div><img src=\"https://example.com/o.gif\" alt=\"\">",
                "Hi Sam,",
            ),
            // Self-closing tags on their own lines beside a paragraph layout.
            (
                "Order shipped<BR />\r\nTracking: 1Z999<br/>\nThanks",
                "<p>Order shipped</p><p>Tracking: 1Z999</p><p>Thanks</p>",
                "Order shipped",
            ),
        ] {
            let text = body_text_of(alternative(plain, html));
            assert!(text.starts_with(expected), "{text}");
            assert!(!text.to_lowercase().contains("<br"), "{text}");
        }
    }

    #[test]
    fn turns_line_break_tags_in_a_plain_only_body_into_newlines() {
        for (plain, expected) in [
            ("Hi Sam,<br><br>See you at 6.", "Hi Sam,\n\nSee you at 6."),
            (
                "One<BR/>\nTwo<br />\r\nThree<br\t>Four",
                "One\nTwo\nThree\nFour",
            ),
        ] {
            assert_eq!(body_text_of(part("text/plain", plain)), expected);
            assert_eq!(readable_body_text(plain.to_string()), expected);
        }
    }

    #[test]
    fn plain_coverage_switches_below_half_of_the_html_words() {
        let words: Vec<String> = (0..MIN_COMPARED_WORDS).map(|n| format!("w{n}")).collect();
        let html = format!("<p>{}</p>", words.join(" "));
        let half = MIN_COMPARED_WORDS / 2;
        for (count, keeps_plain) in [(half - 1, false), (half, true), (half + 1, true)] {
            let plain = words[..count].join(" ");
            let text = body_text_of(alternative(&plain, &html));
            assert_eq!(
                text == plain,
                keeps_plain,
                "{count} of {MIN_COMPARED_WORDS}"
            );
        }
        assert_eq!(
            plain_coverage("w0 W1! https://w2.example", &words.join(" ")),
            0.1
        );
    }

    #[test]
    fn plain_coverage_trusts_the_plain_part_below_the_compared_word_floor() {
        let words: Vec<String> = (0..MIN_COMPARED_WORDS).map(|n| format!("w{n}")).collect();
        let below = words[..MIN_COMPARED_WORDS - 1].join(" ");
        let exact = words.join(" ");
        let above = format!("{exact} extra");
        assert_eq!(plain_coverage("unrelated", &below), 1.0);
        assert_eq!(plain_coverage("unrelated", &exact), 0.0);
        assert_eq!(plain_coverage("unrelated", &above), 0.0);
        assert_eq!(plain_coverage("anything", ""), 1.0);
    }

    #[test]
    fn keeps_plain_text_that_only_looks_like_markup() {
        for text in [
            "<ann@example.com> wrote:\n> hi",
            "<p is a paragraph tag",
            "Use <div> for blocks.",
            "@media screen and (max-width: 767px) { table { display: block; } }",
            "<pre-approved> list attached",
            "<brand> and <br-tag> and <br x> are not breaks",
            "",
        ] {
            assert_eq!(readable_body_text(text.to_string()), text);
        }
        assert_eq!(
            readable_body_text(".title { margin: 0; }\n\nSee you Thursday.".to_string()),
            "See you Thursday."
        );
        assert!(is_html_markup(
            "  <!DOCTYPE html><html><body>x</body></html>"
        ));
        assert!(is_html_markup("<BR/>x"));
    }

    #[test]
    fn keeps_quoted_display_name_commas_inside_one_address() {
        assert_eq!(
            split_addresses("\"Moss, Dana R\" <daniel@example.com>, beth.gold@example.net"),
            vec!["Moss, Dana R <daniel@example.com>", "beth.gold@example.net",]
        );
    }

    #[test]
    fn exposes_stable_part_references_and_resolves_gmail_attachment_ids() {
        let message: RawMessage = serde_json::from_value(serde_json::json!({
            "id": "m",
            "threadId": "t",
            "payload": {
                "mimeType": "multipart/mixed",
                "parts": [{
                    "mimeType": "application/pdf",
                    "filename": "invoice.pdf",
                    "body": {
                        "attachmentId": "gmail-token",
                        "size": 42
                    }
                }]
            }
        }))
        .unwrap();

        let normalized = normalize(&message).unwrap();
        assert_eq!(normalized.attachments[0].id, "part:0.0");
        assert_eq!(
            provider_attachment_id_from_payload(&message, "part:0.0").unwrap(),
            Some("gmail-token".into())
        );
        // A Gmail ID handed out by earlier builds still names the same part.
        assert_eq!(
            attachment_part_reference(&message, "gmail-token").unwrap(),
            "part:0.0"
        );
        assert_eq!(
            attachment_part_reference(&message, "unknown").unwrap_err(),
            "Attachment not found"
        );
    }

    #[test]
    fn attachment_references_survive_a_refetch_that_rotates_gmail_ids() {
        // Gmail mints new attachment IDs on every fetch. A reference the
        // reader saw before sync refetched the thread must still resolve,
        // to the provider ID in the refreshed copy.
        let fetch = |token: &str| -> RawMessage {
            serde_json::from_value(serde_json::json!({
                "id": "m",
                "threadId": "t",
                "payload": {
                    "mimeType": "multipart/mixed",
                    "parts": [{
                        "mimeType": "multipart/alternative",
                        "parts": [
                            { "mimeType": "text/plain", "body": { "data": URL_SAFE_NO_PAD.encode("Memo attached") } },
                            { "mimeType": "text/html", "body": { "data": URL_SAFE_NO_PAD.encode("<p>Memo attached</p>") } }
                        ]
                    }, {
                        "mimeType": "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
                        "filename": "Memo Oct 6.docx",
                        "body": { "attachmentId": token, "size": 23397 }
                    }]
                }
            }))
            .unwrap()
        };
        let first = fetch("gmail-token-first");
        let refreshed = fetch("gmail-token-second");

        let shown = normalize(&first).unwrap().attachments[0].id.clone();
        assert_eq!(normalize(&refreshed).unwrap().attachments[0].id, shown);
        assert_eq!(
            provider_attachment_id_from_payload(&refreshed, &shown).unwrap(),
            Some("gmail-token-second".into())
        );
        assert_eq!(
            attachment_bytes_from_payload(&refreshed, &shown).unwrap(),
            None
        );
    }

    #[test]
    fn content_id_percent_decoding_keeps_invalid_escapes_and_literal_plus() {
        assert!(body_references_content_id(
            r#"<img src="cid:logo+%2E%zz%">"#,
            "logo+.%zz%"
        ));
        assert!(body_references_content_id(
            r#"<img src="cid:logo%FF">"#,
            "logo�"
        ));
    }

    #[test]
    fn marks_encoded_html_content_id_images_as_inline() {
        let message: RawMessage = serde_json::from_value(serde_json::json!({
            "id": "m",
            "threadId": "t",
            "payload": {
                "mimeType": "multipart/related",
                "parts": [{
                    "mimeType": "text/html",
                    "body": { "data": URL_SAFE_NO_PAD.encode("<p>Regards</p><img src=\"cid:Signature%2ELogo\">") }
                }, {
                    "mimeType": "image/png",
                    "headers": [{ "name": "Content-ID", "value": "<signature.logo>" }],
                    "body": { "attachmentId": "gmail-inline-token", "size": 42 }
                }, {
                    "mimeType": "application/pdf",
                    "filename": "invoice.pdf",
                    "body": { "attachmentId": "gmail-file-token", "size": 99 }
                }]
            }
        }))
        .unwrap();

        let normalized = normalize(&message).unwrap();
        assert!(normalized.attachments[0].inline);
        assert_eq!(
            normalized.attachments[0].content_id.as_deref(),
            Some("signature.logo")
        );
        assert_eq!(normalized.body_html.matches("cid:").count(), 1);
        assert!(!normalized.attachments[1].inline);
        assert_eq!(normalized.attachments[1].content_id, None);
    }

    #[test]
    fn displays_a_declared_inline_image_without_an_html_placement() {
        let message: RawMessage = serde_json::from_value(serde_json::json!({
            "id": "m",
            "threadId": "t",
            "payload": {
                "mimeType": "multipart/mixed",
                "parts": [{
                    "mimeType": "multipart/alternative",
                    "parts": [{
                        "mimeType": "text/plain",
                        "body": { "data": URL_SAFE_NO_PAD.encode("See chart") }
                    }, {
                        "mimeType": "text/html",
                        "body": { "data": URL_SAFE_NO_PAD.encode("<p>See chart</p>") }
                    }]
                }, {
                    "mimeType": "image/png; name=\"chart.png\"",
                    "filename": "chart.png",
                    "headers": [
                        { "name": "Content-ID", "value": "<chart.one>" },
                        { "name": "Content-Disposition", "value": " Inline ; filename=\"chart.png\"" }
                    ],
                    "body": { "attachmentId": "inline-chart", "size": 42 }
                }]
            }
        }))
        .unwrap();

        let normalized = normalize(&message).unwrap();
        assert_eq!(normalized.attachments.len(), 1);
        assert!(normalized.attachments[0].inline);
        assert_eq!(normalized.attachments[0].id, "part:0.1");
        assert_eq!(
            normalized.body_html,
            "<p>See chart</p><img src=\"cid:chart.one\" alt=\"chart.png\">"
        );
    }

    #[test]
    fn keeps_explicit_image_attachments_downloadable_even_with_a_content_id() {
        let message: RawMessage = serde_json::from_value(serde_json::json!({
            "id": "m",
            "threadId": "t",
            "payload": {
                "mimeType": "multipart/mixed",
                "parts": [{
                    "mimeType": "text/html",
                    "body": { "data": URL_SAFE_NO_PAD.encode("<p>Photos attached.</p>") }
                }, {
                    "mimeType": "image/jpeg",
                    "filename": "photo.jpg",
                    "headers": [
                        { "name": "Content-ID", "value": "<photo.attachment>" },
                        { "name": "Content-Disposition", "value": "attachment; filename=\"photo.jpg\"" }
                    ],
                    "body": { "attachmentId": "photo-file", "size": 99 }
                }]
            }
        }))
        .unwrap();

        let normalized = normalize(&message).unwrap();
        assert_eq!(normalized.attachments.len(), 1);
        assert!(!normalized.attachments[0].inline);
        assert_eq!(
            normalized.attachments[0].content_id.as_deref(),
            Some("photo.attachment")
        );
    }

    #[test]
    fn root_smime_signature_is_hidden_but_a_nested_one_stays_visible() {
        // The processed root `smime.p7s` (direct second child of a root
        // `multipart/signed` with a pkcs7-signature protocol) is not a
        // downloadable attachment.
        let detached: RawMessage = serde_json::from_value(serde_json::json!({
            "id": "detached",
            "threadId": "t",
            "payload": {
                "mimeType": "multipart/signed",
                "headers": [
                    { "name": "Content-Type", "value": "multipart/signed; protocol=\"application/pkcs7-signature\"; micalg=sha-256; boundary=\"b\"" },
                    { "name": "From", "value": "alice@example.com" }
                ],
                "parts": [{
                    "mimeType": "text/plain",
                    "body": { "data": URL_SAFE_NO_PAD.encode("signed body") }
                }, {
                    "mimeType": "application/pkcs7-signature",
                    "filename": "smime.p7s",
                    "headers": [
                        { "name": "Content-Disposition", "value": "attachment; filename=\"smime.p7s\"" }
                    ],
                    "body": { "data": URL_SAFE_NO_PAD.encode("DERBYTES") }
                }]
            }
        }))
        .unwrap();
        let normalized = normalize(&detached).unwrap();
        assert!(
            normalized.attachments.is_empty(),
            "root signature hidden: {:?}",
            normalized.attachments
        );
        assert_eq!(normalized.body_text.trim(), "signed body");

        // The same signature nested inside an unsigned outer message is
        // an ordinary visible attachment: hiding it would let the outer
        // message smuggle an attachment past the tray.
        let nested: RawMessage = serde_json::from_value(serde_json::json!({
            "id": "nested",
            "threadId": "t",
            "payload": {
                "mimeType": "multipart/mixed",
                "headers": [
                    { "name": "From", "value": "alice@example.com" }
                ],
                "parts": [{
                    "mimeType": "text/plain",
                    "body": { "data": URL_SAFE_NO_PAD.encode("see attached") }
                }, {
                    "mimeType": "multipart/signed",
                    "headers": [
                        { "name": "Content-Type", "value": "multipart/signed; protocol=\"application/pkcs7-signature\"; boundary=\"b\"" }
                    ],
                    "parts": [{
                        "mimeType": "text/plain",
                        "body": { "data": URL_SAFE_NO_PAD.encode("inner") }
                    }, {
                        "mimeType": "application/x-pkcs7-signature",
                        "filename": "smime.p7s",
                        "body": { "data": URL_SAFE_NO_PAD.encode("DERBYTES") }
                    }]
                }]
            }
        }))
        .unwrap();
        let normalized = normalize(&nested).unwrap();
        assert_eq!(normalized.attachments.len(), 1);
        assert_eq!(normalized.attachments[0].filename, "smime.p7s");

        // A root `multipart/signed` whose protocol is not an S/MIME
        // signature keeps its second part visible.
        let other_protocol: RawMessage = serde_json::from_value(serde_json::json!({
            "id": "other",
            "threadId": "t",
            "payload": {
                "mimeType": "multipart/signed",
                "headers": [
                    { "name": "Content-Type", "value": "multipart/signed; protocol=\"application/pgp-signature\"; boundary=\"b\"" },
                    { "name": "From", "value": "alice@example.com" }
                ],
                "parts": [{
                    "mimeType": "text/plain",
                    "body": { "data": URL_SAFE_NO_PAD.encode("signed body") }
                }, {
                    "mimeType": "application/pkcs7-signature",
                    "filename": "smime.p7s",
                    "body": { "data": URL_SAFE_NO_PAD.encode("DERBYTES") }
                }]
            }
        }))
        .unwrap();
        let normalized = normalize(&other_protocol).unwrap();
        assert_eq!(normalized.attachments.len(), 1);
        assert_eq!(normalized.attachments[0].filename, "smime.p7s");
    }

    #[test]
    fn rejects_invalid_base64_at_provider_boundary() {
        let mut message = RawMessage {
            id: "m".into(),
            thread_id: "t".into(),
            label_ids: vec![],
            snippet: String::new(),
            internal_date: String::new(),
            payload: part("text/plain", "ok"),
            smime_unwrapped: false,
            decode_body_charset: false,
        };
        message.payload.body.data = Some("%%%".into());
        assert!(normalize(&message).is_err());
    }

    #[test]
    fn raw_dkim_headers_only_offer_manual_unsubscribe() {
        let mut message = RawMessage {
            id: "m".into(),
            thread_id: "t".into(),
            label_ids: vec![],
            snippet: String::new(),
            internal_date: String::new(),
            payload: part("text/plain", "ok"),
            smime_unwrapped: false,
            decode_body_charset: false,
        };
        message.payload.headers = vec![
            MimeHeader { name: "List-Unsubscribe".into(), value: "<https://list.example/one>, <mailto:list@example.com?subject=unsubscribe>, <https://list.example/preferences>".into() },
            MimeHeader { name: "List-Unsubscribe-Post".into(), value: "List-Unsubscribe=One-Click".into() },
            MimeHeader { name: "Authentication-Results".into(), value: "mx.google.com; dkim=pass header.i=@example".into() },
            MimeHeader { name: "DKIM-Signature".into(), value: "v=1; d=example.com; s=mail; h=from:list-unsubscribe:list-unsubscribe-post; b=abcd".into() },
            MimeHeader { name: "List-ID".into(), value: "news.example".into() },
        ];
        let normalized = normalize(&message).unwrap();
        let metadata = normalized.unsubscribe.unwrap();
        assert_eq!(
            metadata.mailto_url.as_deref(),
            Some("mailto:list@example.com?subject=unsubscribe")
        );
        assert_eq!(
            metadata.web_url.as_deref(),
            Some("https://list.example/preferences")
        );
        assert_eq!(metadata.list_id.as_deref(), Some("news.example"));
    }

    #[test]
    fn legacy_cached_one_click_urls_are_never_offered() {
        let legacy: UnsubscribeMetadata = serde_json::from_str(
            r#"{"oneClickUrl":"https://list.example/post-only","mailtoUrl":null,"webUrl":null,"bodyUrl":null,"listId":null}"#,
        )
        .unwrap();
        assert!(legacy.manual_web_url().is_none());
        assert!(legacy.info().methods.is_empty());

        let with_web: UnsubscribeMetadata = serde_json::from_str(
            r#"{"oneClickUrl":"https://list.example/post-only","mailtoUrl":null,"webUrl":"https://list.example/preferences","listId":null}"#,
        )
        .unwrap();
        assert_eq!(
            with_web.manual_web_url(),
            Some("https://list.example/preferences")
        );
    }

    #[test]
    fn a_one_click_only_header_is_not_offered_as_a_web_link_but_still_marks_list_mail() {
        let mut message = RawMessage {
            id: "m".into(),
            thread_id: "t".into(),
            label_ids: vec![],
            snippet: String::new(),
            internal_date: String::new(),
            payload: part("text/plain", "ok"),
            smime_unwrapped: false,
            decode_body_charset: false,
        };
        message.payload.headers = vec![
            MimeHeader {
                name: "List-Unsubscribe".into(),
                value: "<https://list.example/one>".into(),
            },
            MimeHeader {
                name: "List-Unsubscribe-Post".into(),
                value: "List-Unsubscribe=One-Click".into(),
            },
        ];
        // The header still marks the message as list mail (contact
        // suggestions, Today and agents rely on it), with no option to offer.
        let metadata = normalize(&message).unwrap().unsubscribe.unwrap();
        assert!(metadata.web_url.is_none());
        assert!(metadata.mailto_url.is_none());
        assert!(metadata.body_url.is_none());
        assert!(metadata.manual_web_url().is_none());
        assert!(metadata.info().methods.is_empty());
    }

    fn one_click_of(headers: &[(&str, &str)]) -> Option<String> {
        let mut message_part = part("text/plain", "ok");
        message_part.headers = headers
            .iter()
            .map(|(name, value)| MimeHeader {
                name: (*name).into(),
                value: (*value).into(),
            })
            .collect();
        one_click_unsubscribe_url(&message_part)
    }

    #[test]
    fn one_click_url_is_the_first_https_endpoint_when_post_is_advertised() {
        assert_eq!(
            one_click_of(&[
                (
                    "List-Unsubscribe",
                    "<https://list.example/one>, <mailto:list@example.com>, <https://list.example/preferences>"
                ),
                ("List-Unsubscribe-Post", "List-Unsubscribe=One-Click"),
            ])
            .as_deref(),
            Some("https://list.example/one")
        );
        // Case and surrounding whitespace in the Post value do not matter.
        assert_eq!(
            one_click_of(&[
                ("List-Unsubscribe", "<https://list.example/one>"),
                ("List-Unsubscribe-Post", " list-unsubscribe=one-click "),
            ])
            .as_deref(),
            Some("https://list.example/one")
        );
    }

    #[test]
    fn one_click_url_requires_the_post_advertisement_and_a_safe_endpoint() {
        // No Post header, or a different Post value: not a one-click offer.
        assert_eq!(
            one_click_of(&[("List-Unsubscribe", "<https://list.example/one>")]),
            None
        );
        assert_eq!(
            one_click_of(&[
                ("List-Unsubscribe", "<https://list.example/one>"),
                ("List-Unsubscribe-Post", "List-Unsubscribe=Confirm"),
            ]),
            None
        );
        // The first HTTPS URI is the endpoint; an unsafe one is refused
        // rather than skipped for a later safe URI.
        assert_eq!(
            one_click_of(&[
                (
                    "List-Unsubscribe",
                    "<https://user@list.example/one>, <https://list.example/preferences>"
                ),
                ("List-Unsubscribe-Post", "List-Unsubscribe=One-Click"),
            ]),
            None
        );
        assert_eq!(
            one_click_of(&[
                ("List-Unsubscribe", "<https://list.example:8443/one>"),
                ("List-Unsubscribe-Post", "List-Unsubscribe=One-Click"),
            ]),
            None
        );
        assert_eq!(
            one_click_of(&[
                ("List-Unsubscribe", "<mailto:list@example.com>"),
                ("List-Unsubscribe-Post", "List-Unsubscribe=One-Click"),
            ]),
            None
        );
    }

    /// An unverified message whose `List-Unsubscribe` is
    /// `list_unsubscribe` and whose DKIM verdict is `dkim`.
    fn unsubscribe_of(list_unsubscribe: &str, dkim: &str) -> Option<UnsubscribeMetadata> {
        let mut message = RawMessage {
            id: "m".into(),
            thread_id: "t".into(),
            label_ids: vec![],
            snippet: String::new(),
            internal_date: String::new(),
            payload: part("text/plain", "ok"),
            smime_unwrapped: false,
            decode_body_charset: false,
        };
        message.payload.headers = vec![
            MimeHeader {
                name: "List-Unsubscribe".into(),
                value: list_unsubscribe.into(),
            },
            MimeHeader {
                name: "List-Unsubscribe-Post".into(),
                value: "List-Unsubscribe=One-Click".into(),
            },
            MimeHeader {
                name: "Authentication-Results".into(),
                value: format!("mx.example; {dkim} header.i=@example"),
            },
        ];
        normalize(&message).unwrap().unsubscribe
    }

    #[test]
    fn never_offers_a_plain_http_unsubscribe_url() {
        assert!(unsubscribe_of("<http://list.example/one>", "dkim=pass").is_none());
        // The plain http entry is skipped and never offered, and it does
        // not hide later https entries.
        let metadata = unsubscribe_of(
            "<http://list.example/one>, <https://list.example/two>, <https://list.example/three>",
            "dkim=pass",
        )
        .unwrap();
        assert_eq!(
            metadata.web_url.as_deref(),
            Some("https://list.example/three")
        );
        assert_eq!(metadata.mailto_url, None);
    }

    #[test]
    fn list_urls_skip_malformed_and_unsupported_entries() {
        let urls = parse_list_urls(
            "<not a uri>, <>, <  >, <http://list.example/one>, <ftp://list.example/two>, \
             <mailto:first@example.com>, <https://list.example/three>, <unclosed",
        );
        assert_eq!(
            urls.iter().map(Url::as_str).collect::<Vec<_>>(),
            vec!["mailto:first@example.com", "https://list.example/three"]
        );
    }

    #[test]
    fn malformed_or_unsupported_first_uri_keeps_later_mailto_and_https_options() {
        let value = "<http://list.example/plain>, <not-a-uri>, <ftp://list.example/ftp>, \
                     <mailto:list@example.com?subject=unsubscribe>, <https://list.example/one>, \
                     <https://list.example/preferences>";

        let mut manual_part = part("text/plain", "ok");
        manual_part.headers = vec![MimeHeader {
            name: "List-Unsubscribe".into(),
            value: value.into(),
        }];
        let manual = unsubscribe_metadata(&manual_part).unwrap();
        assert_eq!(
            manual.mailto_url.as_deref(),
            Some("mailto:list@example.com?subject=unsubscribe")
        );
        assert_eq!(manual.web_url.as_deref(), Some("https://list.example/one"));

        assert_eq!(
            one_click_of(&[
                ("List-Unsubscribe", value),
                ("List-Unsubscribe-Post", "List-Unsubscribe=One-Click"),
            ])
            .as_deref(),
            Some("https://list.example/one")
        );
        let metadata = unsubscribe_of(value, "dkim=pass").unwrap();
        assert_eq!(
            metadata.mailto_url.as_deref(),
            Some("mailto:list@example.com?subject=unsubscribe")
        );
        assert_eq!(
            metadata.web_url.as_deref(),
            Some("https://list.example/preferences")
        );
    }

    #[test]
    fn invalid_first_list_unsubscribe_uri_does_not_fall_back_to_a_body_link() {
        let message = html_message(
            r#"<a href="https://lists.example.com/body">Unsubscribe</a>"#,
            vec![MimeHeader {
                name: "List-Unsubscribe".into(),
                value: "<http://list.example/plain>, <mailto:list@example.com>".into(),
            }],
        );
        let metadata = normalize(&message).unwrap().unsubscribe.unwrap();
        assert_eq!(
            metadata.mailto_url.as_deref(),
            Some("mailto:list@example.com")
        );
        assert_eq!(metadata.body_url, None);
    }

    #[test]
    fn never_offers_an_unsubscribe_url_carrying_userinfo() {
        assert!(unsubscribe_of("<https://user@list.example/one>", "dkim=pass").is_none());
        assert!(unsubscribe_of("<https://user:secret@list.example/one>", "dkim=pass").is_none());
        // The unsafe first URI is the one-click endpoint; dropping it must
        // not cost the user the safe preferences page listed after it.
        let metadata = unsubscribe_of(
            "<https://user:secret@list.example/one>, <https://list.example/safe>",
            "dkim=pass",
        )
        .unwrap();
        assert_eq!(
            metadata.web_url.as_deref(),
            Some("https://list.example/safe")
        );
        assert!(unsubscribe_of("<mailto:user@list.example>", "dkim=pass").is_some());
        assert!(unsubscribe_of(
            "<https://list.example/one>, <https://user@list.example/page>",
            "dkim=pass"
        )
        .unwrap()
        .web_url
        .is_none());
    }

    #[test]
    fn never_offers_an_https_unsubscribe_url_on_a_non_default_port() {
        assert!(unsubscribe_of("<https://list.example:8443/one>", "dkim=pass").is_none());
        let metadata = unsubscribe_of(
            "<https://list.example:8443/one>, <mailto:list@example.com>",
            "dkim=pass",
        )
        .unwrap();
        assert!(metadata.web_url.is_none());
        assert_eq!(
            metadata.mailto_url.as_deref(),
            Some("mailto:list@example.com")
        );
        let metadata = unsubscribe_of(
            "<https://list.example:8443/one>, <https://list.example/safe>",
            "dkim=pass",
        )
        .unwrap();
        assert_eq!(
            metadata.web_url.as_deref(),
            Some("https://list.example/safe")
        );
    }

    fn html_message(html: &str, headers: Vec<MimeHeader>) -> RawMessage {
        let mut payload = part("text/html", html);
        payload.headers = headers;
        RawMessage {
            id: "m".into(),
            thread_id: "t".into(),
            label_ids: vec![],
            snippet: String::new(),
            internal_date: String::new(),
            payload,
            smime_unwrapped: false,
            decode_body_charset: false,
        }
    }

    #[test]
    fn body_link_is_the_unsubscribe_option_when_no_header_gives_one() {
        let html = r#"<p>News</p><a href="https://lists.example.com/preferences">Unsubscribe</a>"#;
        let message = html_message(
            html,
            vec![MimeHeader {
                name: "List-ID".into(),
                value: "news.example".into(),
            }],
        );
        let metadata = normalize(&message).unwrap().unsubscribe.unwrap();
        assert_eq!(
            metadata.body_url.as_deref(),
            Some("https://lists.example.com/preferences")
        );
        assert!(metadata.mailto_url.is_none() && metadata.web_url.is_none());
        assert_eq!(metadata.list_id.as_deref(), Some("news.example"));
        let info = metadata.info();
        assert!(matches!(
            info.methods.as_slice(),
            [crate::types::UnsubscribeMethod::Web]
        ));
        assert_eq!(info.body_link_host.as_deref(), Some("lists.example.com"));
        assert_eq!(
            metadata.manual_web_url(),
            Some("https://lists.example.com/preferences")
        );
    }

    #[test]
    fn header_option_wins_over_a_body_link() {
        let html = r#"<a href="https://lists.example.com/body">Unsubscribe</a>"#;
        let message = html_message(
            html,
            vec![MimeHeader {
                name: "List-Unsubscribe".into(),
                value: "<https://list.example/one>, <mailto:list@example.com>".into(),
            }],
        );
        let metadata = normalize(&message).unwrap().unsubscribe.unwrap();
        assert!(metadata.body_url.is_none());
        assert_eq!(
            metadata.web_url.as_deref(),
            Some("https://list.example/one")
        );
        assert_eq!(metadata.info().body_link_host, None);
    }

    #[test]
    fn one_click_only_header_falls_back_to_the_body_unsubscribe_link() {
        let html = r#"<p>News</p><a href="https://lists.example.com/preferences">Unsubscribe or Change Email Preferences</a>"#;
        let message = html_message(
            html,
            vec![
                MimeHeader {
                    name: "List-Unsubscribe".into(),
                    value: "<https://lists.example.com/one-click>".into(),
                },
                MimeHeader {
                    name: "List-Unsubscribe-Post".into(),
                    value: "List-Unsubscribe=One-Click".into(),
                },
            ],
        );
        let normalized = normalize(&message).unwrap();
        let metadata = normalized.unsubscribe.unwrap();
        assert!(metadata.web_url.is_none());
        assert_eq!(
            metadata.body_url.as_deref(),
            Some("https://lists.example.com/preferences")
        );
        let info = metadata.info();
        assert!(matches!(
            info.methods.as_slice(),
            [crate::types::UnsubscribeMethod::Web]
        ));
        assert_eq!(info.body_link_host.as_deref(), Some("lists.example.com"));
        assert_eq!(
            metadata.manual_web_url(),
            Some("https://lists.example.com/preferences")
        );
    }

    #[test]
    fn metadata_stored_before_body_url_still_deserializes() {
        let metadata: UnsubscribeMetadata = serde_json::from_str(
            r#"{"oneClickUrl":null,"mailtoUrl":null,"webUrl":"https://list.example/one","listId":"news.example"}"#,
        )
        .unwrap();
        assert_eq!(metadata.body_url, None);
    }

    #[test]
    fn a_failed_dkim_verdict_still_never_offers_the_one_click_endpoint_as_a_web_link() {
        let endpoint_only = unsubscribe_of("<https://list.example/one>", "dkim=fail").unwrap();
        assert!(endpoint_only.web_url.is_none());
        assert!(endpoint_only.info().methods.is_empty());
        let metadata = unsubscribe_of(
            "<https://list.example/one>, <https://list.example/preferences>",
            "dkim=fail",
        )
        .unwrap();
        assert_eq!(
            metadata.web_url.as_deref(),
            Some("https://list.example/preferences")
        );
    }

    #[test]
    fn cid_in_comment_or_text_keeps_attachment_downloadable() {
        let html = concat!(
            "<p>Reference cid:logo.png in prose</p>",
            "<!-- <img src=\"cid:logo.png\"> -->",
            "<a href=\"cid:logo.png\">download</a>",
            "<img alt=\"cid:logo.png\" src=\"https://example.com/other.png\">",
        );
        let message: RawMessage = serde_json::from_value(serde_json::json!({
            "id": "m",
            "threadId": "t",
            "payload": {
                "mimeType": "multipart/mixed",
                "parts": [{
                    "mimeType": "text/html",
                    "body": { "data": URL_SAFE_NO_PAD.encode(html) }
                }, {
                    "mimeType": "image/png",
                    "filename": "logo.png",
                    "headers": [{ "name": "Content-ID", "value": "<logo.png>" }],
                    "body": { "attachmentId": "logo-file", "size": 42 }
                }]
            }
        }))
        .unwrap();

        let normalized = normalize(&message).unwrap();
        assert_eq!(normalized.attachments.len(), 1);
        assert!(!normalized.attachments[0].inline);
        assert_eq!(normalized.body_html, html);
    }

    #[test]
    fn duplicate_declared_inline_attachments_with_same_content_id_append_one_image() {
        let inline_part = |id: &str| {
            serde_json::json!({
                "mimeType": "image/png",
                "filename": "dup.png",
                "headers": [
                    { "name": "Content-ID", "value": "<shared.id>" },
                    { "name": "Content-Disposition", "value": "inline" }
                ],
                "body": { "attachmentId": id, "size": 10 }
            })
        };
        let message: RawMessage = serde_json::from_value(serde_json::json!({
            "id": "m",
            "threadId": "t",
            "payload": {
                "mimeType": "multipart/mixed",
                "parts": [
                    {
                        "mimeType": "text/html",
                        "body": { "data": URL_SAFE_NO_PAD.encode("<p>Body</p>") }
                    },
                    inline_part("p1"),
                    inline_part("p2")
                ]
            }
        }))
        .unwrap();

        let normalized = normalize(&message).unwrap();
        assert_eq!(normalized.attachments.len(), 2);
        assert_eq!(normalized.body_html.matches("cid:shared.id").count(), 1);
    }

    #[test]
    fn normalizes_many_content_id_parts_against_large_html_body() {
        let large_html = format!(
            "<p>{}</p><img src=\"cid:part-0\">",
            "hello world ".repeat(20_000)
        );
        let mut parts = vec![serde_json::json!({
            "mimeType": "text/html",
            "body": { "data": URL_SAFE_NO_PAD.encode(&large_html) }
        })];
        for i in 0..200 {
            parts.push(serde_json::json!({
                "mimeType": "image/png",
                "filename": format!("img-{i}.png"),
                "headers": [{ "name": "Content-ID", "value": format!("<part-{i}>") }],
                "body": { "attachmentId": format!("att-{i}"), "size": 1 }
            }));
        }
        let message: RawMessage = serde_json::from_value(serde_json::json!({
            "id": "m",
            "threadId": "t",
            "payload": {
                "mimeType": "multipart/mixed",
                "parts": parts
            }
        }))
        .unwrap();

        let normalized = normalize(&message).unwrap();
        assert_eq!(normalized.attachments.len(), 200);
        assert!(normalized.attachments[0].inline);
        assert!(normalized.attachments[1..].iter().all(|a| !a.inline));
    }

    #[test]
    fn parse_list_urls_ignores_comments_handles_folding_and_stops_at_header_injection() {
        let urls = parse_list_urls(
            "(<https://comment.example/evil>) <https://list.example/\r\n folded>, \
             <mailto:list@example.com>\r\nList-Unsubscribe: <https://injected.example/bad>",
        );
        assert_eq!(
            urls.iter().map(Url::as_str).collect::<Vec<_>>(),
            vec!["https://list.example/folded", "mailto:list@example.com",]
        );

        let cr_injected = parse_list_urls(
            "<https://list.example/ok>\rList-Unsubscribe: <https://injected.example/bad>",
        );
        assert_eq!(
            cr_injected.iter().map(Url::as_str).collect::<Vec<_>>(),
            vec!["https://list.example/ok"]
        );
    }

    #[test]
    fn content_type_param_and_media_type_handle_comments_escapes_and_injection() {
        let mut p = part("multipart/signed", "");
        p.headers.push(MimeHeader {
            name: "Content-Type".into(),
            value: "multipart/signed (comment); note=\"a;\\\"b\"; \
                    protocol=\"application/pkcs7-signature\"\r\nX-Injected: bad=yes; \
                    protocol=\"application/other\""
                .into(),
        });
        assert!(part_media_type(&p, "multipart/signed"));
        assert_eq!(
            content_type_param(&p, "protocol").as_deref(),
            Some("application/pkcs7-signature")
        );
        assert_eq!(content_type_param(&p, "note").as_deref(), Some("a;\"b"));
        assert_eq!(content_type_param(&p, "bad"), None);

        let mut cr_part = MimePart::default();
        cr_part.headers.push(MimeHeader {
            name: "Content-Type".into(),
            value: "text/plain; charset=utf-8\rcharset=latin1; injected=1".into(),
        });
        assert_eq!(
            content_type_param(&cr_part, "charset").as_deref(),
            Some("utf-8")
        );
        assert_eq!(content_type_param(&cr_part, "injected"), None);

        let mut rfc2231_part = MimePart::default();
        rfc2231_part.headers.push(MimeHeader {
            name: "Content-Type".into(),
            value: "text/plain; charset*0=\"utf\"; charset*1=\"-8\"".into(),
        });
        assert_eq!(
            content_type_param(&rfc2231_part, "charset").as_deref(),
            Some("utf-8")
        );
    }

    #[test]
    fn split_addresses_stops_at_header_injection() {
        assert_eq!(
            split_addresses("alice@example.com\r\nTo: spoof@evil.example"),
            vec!["alice@example.com"]
        );
        assert_eq!(
            split_addresses("alice@example.com\rTo: spoof@evil.example"),
            vec!["alice@example.com"]
        );
    }
}
