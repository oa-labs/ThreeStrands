//! Root-only S/MIME detection and detached-signature slicing.
//!
//! Only the root MIME entity can make a message S/MIME: detection reads
//! the first header block of the raw RFC 5322 bytes and nothing else, so
//! a `multipart/signed` part nested inside an unsigned `multipart/mixed`
//! is never promoted to a message-level verdict (anti-MIME-smuggling,
//! `docs/mail-verification-plan.md`).
//!
//! Detached slicing follows RFC 1847 over the raw bytes: the signed
//! content is exactly the bytes after the first boundary delimiter
//! line's line ending, up to (not including) the line ending that
//! precedes the next delimiter. Nothing is re-encoded or normalised.

use cms::content_info::ContentInfo;
use cms::der::{asn1::ObjectIdentifier, Decode};

use super::{SmimeError, SmimeKind, MAX_CMS_BYTES};

/// Largest root header block we scan for detection headers. Real mail
/// headers are far smaller; past this we simply stop storing headers
/// (the body offset is still found) instead of allocating for a hostile
/// header flood.
const MAX_ROOT_HEADER_BYTES: usize = 64 * 1024;
/// Most root headers retained for detection.
const MAX_STORED_HEADERS: usize = 200;

/// The parsed root header block: `(name, unfolded value)` pairs in wire
/// order, plus the offset where the body begins.
#[derive(Clone, Debug, Default)]
pub struct RootHeaders {
    pub list: Vec<(String, String)>,
    pub body_start: usize,
}

impl RootHeaders {
    /// First value for `name`, case-insensitive.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.list
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// One physical line: content bytes exclude the trailing CRLF or LF.
struct Line<'a> {
    content: &'a [u8],
    next_start: usize,
}

fn next_line(raw: &[u8], start: usize) -> Option<Line<'_>> {
    let slice = raw.get(start..)?;
    if slice.is_empty() {
        return None;
    }
    match slice.iter().position(|&b| b == b'\n') {
        Some(nl) => {
            let mut end = start + nl;
            if end > start && raw.get(end - 1) == Some(&b'\r') {
                end -= 1;
            }
            Some(Line {
                content: raw.get(start..end)?,
                next_start: start + nl + 1,
            })
        }
        None => Some(Line {
            content: slice,
            next_start: raw.len(),
        }),
    }
}

/// Parse the root header block only. Lines after the first blank line
/// are body and are never examined here.
pub fn root_headers(raw: &[u8]) -> RootHeaders {
    let mut out = RootHeaders {
        list: Vec::new(),
        body_start: raw.len(),
    };
    let mut pos = 0usize;
    let mut storing = true;
    while let Some(line) = next_line(raw, pos) {
        if line.content.is_empty() {
            out.body_start = line.next_start;
            return out;
        }
        if line
            .content
            .first()
            .is_some_and(|b| *b == b' ' || *b == b'\t')
        {
            // Folded continuation of the previous header.
            if storing {
                if let Some(last) = out.list.last_mut() {
                    last.1.push(' ');
                    last.1
                        .push_str(String::from_utf8_lossy(line.content).trim());
                }
            }
            pos = line.next_start;
            continue;
        }
        if out.body_start == raw.len()
            && (pos > MAX_ROOT_HEADER_BYTES || out.list.len() >= MAX_STORED_HEADERS)
        {
            storing = false;
        }
        match line.content.iter().position(|&b| b == b':') {
            Some(colon) => {
                if storing {
                    let name = String::from_utf8_lossy(&line.content[..colon])
                        .trim()
                        .to_string();
                    let value = String::from_utf8_lossy(&line.content[colon + 1..])
                        .trim()
                        .to_string();
                    out.list.push((name, value));
                }
            }
            None => {
                // Not a header line: the header block is over and the
                // rest is body.
                out.body_start = pos;
                return out;
            }
        }
        pos = line.next_start;
    }
    out
}

/// A parsed `Content-Type` header value.
#[derive(Clone, Debug, Default)]
pub struct ContentType {
    /// Lower-cased `type/subtype`.
    pub media: String,
    /// `(lower-cased name, unquoted value)` parameters in wire order.
    pub params: Vec<(String, String)>,
}

impl ContentType {
    pub fn param(&self, name: &str) -> Option<&str> {
        self.params
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
    }
}

/// Split a header value on `;` outside quoted strings, then parse the
/// `name=value` parameters. Quoted-pair backslash escapes are resolved;
/// unterminated quotes simply end the value at the header end.
pub fn parse_content_type(value: &str) -> ContentType {
    let mut segments: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    let mut escaped = false;
    for ch in value.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }
        if in_quotes && ch == '\\' {
            escaped = true;
            continue;
        }
        match ch {
            '"' => {
                in_quotes = !in_quotes;
                current.push(ch);
            }
            ';' if !in_quotes => {
                segments.push(std::mem::take(&mut current));
            }
            _ => current.push(ch),
        }
    }
    segments.push(current);

    let mut iter = segments.into_iter();
    let media = iter.next().unwrap_or_default().trim().to_ascii_lowercase();
    let mut params = Vec::new();
    for segment in iter {
        let Some((name, value)) = segment.split_once('=') else {
            continue;
        };
        let name = name.trim().to_ascii_lowercase();
        let value = unquote(value.trim());
        params.push((name, value));
    }
    ContentType { media, params }
}

fn unquote(value: &str) -> String {
    let Some(inner) = value
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"'))
    else {
        return value.to_string();
    };
    let mut out = String::with_capacity(inner.len());
    let mut escaped = false;
    for ch in inner.chars() {
        if escaped {
            out.push(ch);
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else {
            out.push(ch);
        }
    }
    out
}

const OID_ID_SIGNED_DATA: &str = "1.2.840.113549.1.7.2";
const OID_ID_ENVELOPED_DATA: &str = "1.2.840.113549.1.7.3";
const OID_ID_AUTH_ENVELOPED_DATA: &str = "1.2.840.113549.1.9.16.1.23";

fn oid(text: &str) -> Option<ObjectIdentifier> {
    text.parse().ok()
}

fn is_pkcs7_signature(media: &str) -> bool {
    media.eq_ignore_ascii_case("application/pkcs7-signature")
        || media.eq_ignore_ascii_case("application/x-pkcs7-signature")
}

fn is_pkcs7_mime(media: &str) -> bool {
    media.eq_ignore_ascii_case("application/pkcs7-mime")
        || media.eq_ignore_ascii_case("application/x-pkcs7-mime")
}

/// Detect the S/MIME kind of a raw message from its root entity only.
///
/// `application/(x-)pkcs7-mime` without `smime-type` falls back to
/// inspecting the CMS `ContentInfo` OID of the decoded body; if that
/// also fails the message is `NotSmime` (the heuristic is inconclusive,
/// and ordinary mail must never be misclassified).
pub fn detect(raw: &[u8]) -> SmimeKind {
    let headers = root_headers(raw);
    let Some(ct) = headers.get("Content-Type").map(parse_content_type) else {
        return SmimeKind::NotSmime;
    };
    if ct.media == "multipart/signed" {
        return match ct.param("protocol") {
            Some(protocol) if is_pkcs7_signature(protocol.trim()) => SmimeKind::DetachedSigned,
            _ => SmimeKind::NotSmime,
        };
    }
    if is_pkcs7_mime(&ct.media) {
        return match ct.param("smime-type") {
            Some(kind) if kind.trim().eq_ignore_ascii_case("signed-data") => {
                SmimeKind::OpaqueSigned
            }
            Some(kind)
                if kind.trim().eq_ignore_ascii_case("enveloped-data")
                    || kind.trim().eq_ignore_ascii_case("authenveloped-data") =>
            {
                SmimeKind::Encrypted
            }
            Some(_) => SmimeKind::NotSmime,
            None => heuristic_kind(raw, &headers),
        };
    }
    SmimeKind::NotSmime
}

fn heuristic_kind(raw: &[u8], headers: &RootHeaders) -> SmimeKind {
    let body = raw.get(headers.body_start..).unwrap_or(&[]);
    let cte = headers
        .get("Content-Transfer-Encoding")
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    let decoded = decode_transfer(body, &cte).ok();
    let candidates: [&[u8]; 2] = match &decoded {
        Some(bytes) => [bytes.as_slice(), body],
        None => [body, body],
    };
    for candidate in candidates {
        if candidate.len() > MAX_CMS_BYTES {
            continue;
        }
        let Ok(info) = ContentInfo::from_der(candidate) else {
            continue;
        };
        if oid(OID_ID_SIGNED_DATA) == Some(info.content_type) {
            return SmimeKind::OpaqueSigned;
        }
        if oid(OID_ID_ENVELOPED_DATA) == Some(info.content_type)
            || oid(OID_ID_AUTH_ENVELOPED_DATA) == Some(info.content_type)
        {
            return SmimeKind::Encrypted;
        }
        return SmimeKind::NotSmime;
    }
    SmimeKind::NotSmime
}

/// Decode a MIME body per its `Content-Transfer-Encoding`.
/// Base64 tolerates whitespace and missing padding; quoted-printable
/// follows RFC 2045 §6.7 leniently (a stray `=` stays literal). Unknown
/// encodings are treated as binary identity.
pub fn decode_transfer(body: &[u8], encoding: &str) -> Result<Vec<u8>, SmimeError> {
    match encoding.trim().to_ascii_lowercase().as_str() {
        "base64" => decode_base64(body),
        "quoted-printable" => Ok(decode_quoted_printable(body)),
        _ => Ok(body.to_vec()),
    }
}

fn decode_base64(body: &[u8]) -> Result<Vec<u8>, SmimeError> {
    use base64::Engine;
    let mut filtered: Vec<u8> = body
        .iter()
        .copied()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if filtered.len() % 4 == 1 {
        return Err(SmimeError::Malformed("invalid base64 length"));
    }
    while filtered.len() % 4 != 0 {
        filtered.push(b'=');
    }
    base64::engine::general_purpose::STANDARD
        .decode(filtered)
        .map_err(|_| SmimeError::Malformed("invalid base64 body"))
}

fn hex_val(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn decode_quoted_printable(body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len());
    let mut i = 0usize;
    while i < body.len() {
        match body.get(i) {
            Some(b'=') => {
                let b1 = body.get(i + 1).copied();
                let b2 = body.get(i + 2).copied();
                match (b1, b2) {
                    (Some(b'\r'), Some(b'\n')) => i += 3,
                    (Some(b'\n'), _) => i += 2,
                    (Some(hi), Some(lo)) => match (hex_val(hi), hex_val(lo)) {
                        (Some(h), Some(l)) => {
                            out.push((h << 4) | l);
                            i += 3;
                        }
                        _ => {
                            out.push(b'=');
                            i += 1;
                        }
                    },
                    _ => {
                        out.push(b'=');
                        i += 1;
                    }
                }
            }
            Some(&byte) => {
                out.push(byte);
                i += 1;
            }
            None => break,
        }
    }
    out
}

/// The two parts of a detached `multipart/signed`: the exact signed
/// content bytes of part 1 and the decoded CMS blob of part 2.
#[derive(Clone, Debug)]
pub struct DetachedParts {
    pub signed_content: Vec<u8>,
    pub cms_der: Vec<u8>,
}

struct Delimiter {
    /// Offset of the delimiter line within the body.
    line_start: usize,
    /// Offset just past the delimiter line's ending.
    next_start: usize,
    is_close: bool,
}

fn delimiter_kind(line: &[u8], boundary: &str) -> Option<bool> {
    let mut expected = Vec::with_capacity(boundary.len() + 4);
    expected.extend_from_slice(b"--");
    expected.extend_from_slice(boundary.as_bytes());
    let rest = line.strip_prefix(expected.as_slice())?;
    let (rest, is_close) = match rest.strip_prefix(b"--") {
        Some(after) => (after, true),
        None => (rest, false),
    };
    // Transport padding is linear-white-space only.
    if rest.iter().all(|b| *b == b' ' || *b == b'\t') {
        Some(is_close)
    } else {
        None
    }
}

/// Slice a detached `multipart/signed` message over its raw bytes.
/// Exactly two parts are required; the preamble before the first
/// delimiter and the epilogue after the closing delimiter are ignored.
pub fn slice_detached(raw: &[u8]) -> Result<DetachedParts, SmimeError> {
    let headers = root_headers(raw);
    let ct_value = headers
        .get("Content-Type")
        .ok_or(SmimeError::Malformed("missing root Content-Type"))?;
    let ct = parse_content_type(ct_value);
    let boundary = ct
        .param("boundary")
        .filter(|b| !b.is_empty())
        .ok_or(SmimeError::Malformed("multipart/signed without a boundary"))?
        .to_string();
    let body = raw
        .get(headers.body_start..)
        .ok_or(SmimeError::Malformed("truncated message"))?;

    let mut delimiters: Vec<Delimiter> = Vec::new();
    let mut pos = 0usize;
    while let Some(line) = next_line(body, pos) {
        if let Some(is_close) = delimiter_kind(line.content, &boundary) {
            delimiters.push(Delimiter {
                line_start: pos,
                next_start: line.next_start,
                is_close,
            });
            if is_close {
                break;
            }
        }
        pos = line.next_start;
    }

    let part_range = |from: &Delimiter, to: &Delimiter| -> (usize, usize) {
        let mut end = to.line_start;
        if end >= 2 && body.get(end - 2..end) == Some(b"\r\n") {
            end -= 2;
        } else if end >= 1 && body.get(end - 1..end) == Some(b"\n") {
            end -= 1;
        }
        (from.next_start, end)
    };

    let (first, second) = match delimiters.as_slice() {
        [first, second, close] if close.is_close => (first, second),
        _ => {
            return Err(SmimeError::Malformed(
                "multipart/signed must have exactly two parts and a closing delimiter",
            ));
        }
    };
    let (content_start, content_end) = part_range(first, second);
    let (sig_start, sig_end) = part_range(second, delimiters.last().unwrap_or(second));
    let signed_content = body
        .get(content_start..content_end)
        .ok_or(SmimeError::Malformed("invalid part offsets"))?
        .to_vec();
    let sig_part = body
        .get(sig_start..sig_end)
        .ok_or(SmimeError::Malformed("invalid part offsets"))?;
    let cms_der = decode_signature_part(sig_part)?;
    Ok(DetachedParts {
        signed_content,
        cms_der,
    })
}

fn decode_signature_part(part: &[u8]) -> Result<Vec<u8>, SmimeError> {
    // Part headers end at the first blank line; the rest is the body.
    let mut pos = 0usize;
    let mut content_type: Option<String> = None;
    let mut encoding = String::new();
    let body_start;
    loop {
        let Some(line) = next_line(part, pos) else {
            return Err(SmimeError::Malformed("signature part has no body"));
        };
        if line.content.is_empty() {
            body_start = line.next_start;
            break;
        }
        if line
            .content
            .first()
            .is_some_and(|b| *b == b' ' || *b == b'\t')
        {
            pos = line.next_start;
            continue;
        }
        if let Some(colon) = line.content.iter().position(|&b| b == b':') {
            let name = String::from_utf8_lossy(&line.content[..colon])
                .trim()
                .to_string();
            let value = String::from_utf8_lossy(&line.content[colon + 1..])
                .trim()
                .to_string();
            if name.eq_ignore_ascii_case("Content-Type") {
                content_type = Some(value);
            } else if name.eq_ignore_ascii_case("Content-Transfer-Encoding") {
                encoding = value;
            }
        }
        pos = line.next_start;
    }
    match content_type.as_deref().map(parse_content_type) {
        Some(ct) if is_pkcs7_signature(&ct.media) => {}
        _ => {
            return Err(SmimeError::Malformed(
                "second part is not a pkcs7-signature part",
            ));
        }
    }
    let body = part
        .get(body_start..)
        .ok_or(SmimeError::Malformed("invalid signature part offsets"))?;
    let decoded = decode_transfer(body, &encoding)?;
    if decoded.len() > MAX_CMS_BYTES {
        return Err(SmimeError::Malformed("CMS blob exceeds the size limit"));
    }
    if decoded.is_empty() {
        return Err(SmimeError::Malformed("empty CMS blob"));
    }
    Ok(decoded)
}

/// Whether `bytes` contains an LF not preceded by CR — the signature of
/// a store that dropped CRs from a CRLF message.
pub fn has_bare_lf(bytes: &[u8]) -> bool {
    let mut prev: Option<u8> = None;
    for &byte in bytes {
        if byte == b'\n' && prev != Some(b'\r') {
            return true;
        }
        prev = Some(byte);
    }
    false
}

/// Copy with every bare LF upgraded to CRLF. Existing CRLF pairs are
/// left alone; a lone CR is passed through untouched.
pub fn lf_to_crlf(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len() + 16);
    let mut prev: Option<u8> = None;
    for &byte in bytes {
        if byte == b'\n' && prev != Some(b'\r') {
            out.push(b'\r');
        }
        out.push(byte);
        prev = Some(byte);
    }
    out
}

/// Extract the single mailbox address from the root `From:` header, if
/// it holds exactly one mailbox. Display names (quoted or not) around
/// angle-addr are accepted; multiple mailboxes, groups, and unparseable
/// values yield `None`, which verification treats as an email mismatch.
pub fn single_from_address(headers: &RootHeaders) -> Option<String> {
    let value = headers.get("From")?.trim();
    if let Some(open) = value.find('<') {
        let close = value.get(open..)?.find('>')? + open;
        let addr = value.get(open + 1..close)?.trim();
        let after = value.get(close + 1..)?.trim();
        if after.contains('<') || has_second_mailbox(after) {
            return None;
        }
        return valid_mailbox(addr).then(|| addr.to_string());
    }
    if value.contains(',') || value.contains('<') || value.contains('>') {
        return None;
    }
    let addr = value.trim();
    valid_mailbox(addr).then(|| addr.to_string())
}

fn has_second_mailbox(rest: &str) -> bool {
    rest.contains('@')
}

/// Whether an entity starts with a header block: its first line is a
/// `name: value` header line (no leading whitespace, no spaces in the
/// name). Used to decide whether carried outer headers merge into the
/// inner header block or sit above a blank-line separator.
pub(crate) fn starts_with_headers(bytes: &[u8]) -> bool {
    let Some(line) = next_line(bytes, 0) else {
        return false;
    };
    if line.content.is_empty()
        || line
            .content
            .first()
            .is_some_and(|b| *b == b' ' || *b == b'\t' || *b == b'-')
    {
        return false;
    }
    match line.content.iter().position(|&b| b == b':') {
        Some(colon) => !line.content[..colon]
            .iter()
            .any(|b| *b == b' ' || *b == b'\t'),
        None => false,
    }
}

/// Copy of a MIME entity with the named headers (case-insensitive,
/// continuations included) removed from its header block. Used to
/// graft outer RFC 5322 headers onto an opaque-signed inner entity
/// without letting inner copies override them. Matching is by header
/// name only; everything from the first blank line on is verbatim.
pub(crate) fn without_headers(bytes: &[u8], names: &[String]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut pos = 0usize;
    let mut dropping = false;
    while let Some(line) = next_line(bytes, pos) {
        let raw_line = bytes.get(pos..line.next_start).unwrap_or(&[]);
        if line.content.is_empty() {
            out.extend_from_slice(raw_line);
            out.extend_from_slice(bytes.get(line.next_start..).unwrap_or(&[]));
            return out;
        }
        if line
            .content
            .first()
            .is_some_and(|b| *b == b' ' || *b == b'\t')
        {
            if !dropping {
                out.extend_from_slice(raw_line);
            }
            pos = line.next_start;
            continue;
        }
        match line.content.iter().position(|&b| b == b':') {
            Some(colon) => {
                let name = String::from_utf8_lossy(&line.content[..colon])
                    .trim()
                    .to_ascii_lowercase();
                dropping = names.iter().any(|n| *n == name);
                if !dropping {
                    out.extend_from_slice(raw_line);
                }
            }
            None => {
                // Body starts here; copy the rest verbatim.
                out.extend_from_slice(bytes.get(pos..).unwrap_or(&[]));
                return out;
            }
        }
        pos = line.next_start;
    }
    out
}

fn valid_mailbox(addr: &str) -> bool {
    if addr.is_empty()
        || addr.bytes().any(|b| b <= b' ' || b == 0x7f)
        || addr.contains(['<', '>', '(', ')', '[', ']', ':', ';', '\\', '"', ','])
    {
        return false;
    }
    let mut parts = addr.rsplitn(2, '@');
    let domain = parts.next().unwrap_or_default();
    let local = parts.next().unwrap_or_default();
    !local.is_empty() && !domain.is_empty() && !domain.contains('@')
}
