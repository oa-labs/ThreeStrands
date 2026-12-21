//! Parsing of the raw message, DKIM tag lists, and the `From:` domain.
//!
//! All parsers are total functions: malformed input yields a typed
//! "malformed" signal or `None`, never a panic. Work is bounded by the
//! limits below so a hostile message cannot make verification scan or
//! allocate without limit beyond the message itself.

#![cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "first caller (Stage 2c verdict persistence) lands in threestrands-u2z.5"
    )
)]

use std::collections::HashMap;

use super::canon::normalize_line_endings;

/// Largest header block parsed for DKIM purposes (128 KiB). Real header
/// blocks with long ARC chains stay far below this.
pub const MAX_HEADER_BLOCK_BYTES: usize = 128 * 1024;
/// Largest number of header fields retained.
pub const MAX_HEADERS: usize = 1024;
/// Largest single DKIM-Signature field evaluated (16 KiB). A 4096-bit
/// RSA signature plus a long `h=` list fits comfortably.
pub const MAX_DKIM_HEADER_BYTES: usize = 16 * 1024;
/// Largest concatenated DKIM key record considered (8 KiB).
pub const MAX_KEY_RECORD_BYTES: usize = 8 * 1024;
/// Largest number of tags in one tag list.
pub const MAX_TAGS: usize = 64;

/// One header field as it appeared in the (line-ending-normalized)
/// header block.
#[derive(Clone, Debug)]
pub struct HeaderField {
    /// Field name before the first colon, trimmed and lowercased.
    pub name_lower: String,
    /// Exact field bytes (`name:value`, including folding CRLF+WSP)
    /// without the trailing CRLF. This is the simple-canonical form.
    pub raw: Vec<u8>,
    /// Bytes after the first colon (including folding), without the
    /// trailing CRLF.
    pub value: Vec<u8>,
}

/// A message split into header fields and body, after LF-to-CRLF
/// normalization for canonicalization purposes only.
#[derive(Clone, Debug)]
pub struct ParsedMessage {
    pub headers: Vec<HeaderField>,
    pub body: Vec<u8>,
    /// The header block was structurally unsound (bad field line, or a
    /// size/count limit was hit). DKIM signatures in such a message are
    /// reported `Malformed` rather than evaluated on a partial parse.
    pub malformed: bool,
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn split_crlf(block: &[u8]) -> Vec<&[u8]> {
    let mut lines = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    while i + 1 < block.len() {
        if block.get(i) == Some(&b'\r') && block.get(i + 1) == Some(&b'\n') {
            lines.push(block.get(start..i).unwrap_or(&[]));
            i += 2;
            start = i;
        } else {
            i += 1;
        }
    }
    lines.push(block.get(start..).unwrap_or(&[]));
    lines
}

/// Split `raw` into header fields and body. Never fails: structural
/// problems set `malformed` and parsing continues on a best-effort basis
/// within the limits above.
pub fn parse_message(raw: &[u8]) -> ParsedMessage {
    // Only a message stored with bare LF line endings throughout (a store
    // that dropped CR) is converted. A CRLF message keeps any stray bare LF
    // as content, exactly as the signer's canonicalization saw it.
    let normalized = if raw.windows(2).any(|pair| pair == b"\r\n") {
        raw.to_vec()
    } else {
        normalize_line_endings(raw)
    };
    let (header_block, body) = match find_subslice(&normalized, b"\r\n\r\n") {
        Some(index) => (
            normalized.get(..index).unwrap_or(&[]).to_vec(),
            normalized.get(index + 4..).unwrap_or(&[]).to_vec(),
        ),
        None => (
            normalized
                .strip_suffix(b"\r\n")
                .unwrap_or(&normalized)
                .to_vec(),
            Vec::new(),
        ),
    };

    let mut malformed = header_block.len() > MAX_HEADER_BLOCK_BYTES;
    let block = if malformed {
        header_block
            .get(..MAX_HEADER_BLOCK_BYTES)
            .unwrap_or(&[])
            .to_vec()
    } else {
        header_block
    };

    let mut headers: Vec<HeaderField> = Vec::new();
    if block.is_empty() {
        return ParsedMessage {
            headers,
            body,
            malformed,
        };
    }
    for line in split_crlf(&block) {
        if matches!(line.first(), Some(b' ') | Some(b'\t')) {
            match headers.last_mut() {
                Some(field) => {
                    field.raw.extend_from_slice(b"\r\n");
                    field.raw.extend_from_slice(line);
                    field.value.extend_from_slice(b"\r\n");
                    field.value.extend_from_slice(line);
                }
                None => malformed = true,
            }
            continue;
        }
        if headers.len() >= MAX_HEADERS {
            malformed = true;
            break;
        }
        let Some(colon) = line.iter().position(|byte| *byte == b':') else {
            malformed = true;
            continue;
        };
        let name_bytes = line.get(..colon).unwrap_or(&[]);
        let name = trim_wsp(name_bytes);
        if name.is_empty()
            || !name
                .iter()
                .all(|byte| (33..=126).contains(byte) && *byte != b':')
        {
            malformed = true;
        }
        headers.push(HeaderField {
            name_lower: String::from_utf8(
                name.iter().map(|byte| byte.to_ascii_lowercase()).collect(),
            )
            .unwrap_or_default(),
            raw: line.to_vec(),
            value: line.get(colon + 1..).unwrap_or(&[]).to_vec(),
        });
    }

    ParsedMessage {
        headers,
        body,
        malformed,
    }
}

fn trim_wsp(bytes: &[u8]) -> &[u8] {
    let start = bytes
        .iter()
        .position(|byte| *byte != b' ' && *byte != b'\t')
        .unwrap_or(bytes.len());
    let end = bytes
        .iter()
        .rposition(|byte| *byte != b' ' && *byte != b'\t')
        .map(|index| index + 1)
        .unwrap_or(start);
    bytes.get(start..end).unwrap_or(&[])
}

/// Parse a DKIM tag list (signature or key record) from unfolded text.
///
/// Returns the tags keyed by lowercased name, plus the tag order (the
/// `v=` position rules need it). `None` on malformed input: non-UTF-8,
/// a segment without `=`, an invalid or duplicate tag name, or more
/// than [`MAX_TAGS`] tags. Unknown tags are kept; callers ignore them.
pub struct TagList {
    pub tags: HashMap<String, String>,
    pub order: Vec<String>,
}

pub fn parse_tag_list(value: &[u8]) -> Option<TagList> {
    let unfolded = unfold_bytes(value);
    let text = std::str::from_utf8(&unfolded).ok()?;
    let mut tags: HashMap<String, String> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    for segment in text.split(';') {
        let segment = segment.trim_matches(|c: char| c == ' ' || c == '\t');
        if segment.is_empty() {
            continue;
        }
        let (name, raw_value) = segment.split_once('=')?;
        let name = name
            .trim_matches(|c: char| c == ' ' || c == '\t')
            .to_ascii_lowercase();
        if name.is_empty()
            || name.len() > 32
            || !name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
        {
            return None;
        }
        if tags.contains_key(&name) {
            return None;
        }
        if order.len() >= MAX_TAGS {
            return None;
        }
        tags.insert(
            name.clone(),
            raw_value
                .trim_matches(|c: char| c == ' ' || c == '\t')
                .to_string(),
        );
        order.push(name);
    }
    Some(TagList { tags, order })
}

/// Remove CRLF before folding WSP (RFC 5322 unfolding), keeping the WSP.
fn unfold_bytes(value: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(value.len());
    let mut i = 0usize;
    while i < value.len() {
        if value.get(i) == Some(&b'\r')
            && value.get(i + 1) == Some(&b'\n')
            && matches!(value.get(i + 2), Some(b' ') | Some(b'\t'))
        {
            i += 2;
        } else if let Some(&byte) = value.get(i) {
            out.push(byte);
            i += 1;
        } else {
            break;
        }
    }
    out
}

/// Remove every WSP byte (SP / HTAB / CR / LF).
pub fn remove_wsp(value: &str) -> String {
    value
        .chars()
        .filter(|c| !matches!(c, ' ' | '\t' | '\r' | '\n'))
        .collect()
}

/// Whether `domain` (already lowercased) is a syntactically valid DNS
/// domain of LDH labels: 1..=253 bytes overall, labels of 1..=63 bytes
/// that neither start nor end with a hyphen. A single trailing dot is
/// tolerated by callers stripping it first; the empty string and a
/// single label are handled by their rules (single labels pass here).
pub fn is_valid_domain(domain: &str) -> bool {
    if domain.is_empty() || domain.len() > 253 {
        return false;
    }
    domain.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    })
}

/// Whether `child` equals `parent` or is a subdomain of it on a label
/// boundary. Both inputs must already be lowercased valid domains.
/// This is the whole alignment rule (no Public Suffix List): publishing
/// a key for `parent` requires control of `parent`'s DNS, which covers
/// its subdomains, so this never yields a false pass. It lives in this
/// one small function so a PSL-based relaxed rule can replace it later.
pub fn is_domain_or_subdomain(child: &str, parent: &str) -> bool {
    if child == parent {
        return true;
    }
    let suffix = format!(".{parent}");
    child.len() > suffix.len() && child.ends_with(&suffix)
}

/// Strip comments (respecting quotes and backslash escapes) from a
/// header value, replacing each comment with one SP. `None` on an
/// unterminated quote or comment.
fn strip_comments(value: &str) -> Option<String> {
    let mut out = String::with_capacity(value.len());
    let mut in_quote = false;
    let mut escaped = false;
    let mut depth: usize = 0;
    for ch in value.chars() {
        if depth > 0 {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '(' {
                depth = depth.saturating_add(1);
            } else if ch == ')' {
                depth -= 1;
            }
            continue;
        }
        if escaped {
            out.push(ch);
            escaped = false;
            continue;
        }
        if in_quote {
            out.push(ch);
            if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_quote = false;
            }
            continue;
        }
        match ch {
            '"' => {
                in_quote = true;
                out.push(ch);
            }
            '(' => {
                depth = 1;
                out.push(' ');
            }
            ')' => return None,
            _ => out.push(ch),
        }
    }
    if in_quote || depth > 0 {
        None
    } else {
        Some(out)
    }
}

/// Extract the domain from one addr-spec (`local@domain`, where the
/// local part may be a quoted string containing `@`). `None` on any
/// shape that is not exactly one mailbox. The returned domain is
/// lowercased with a single trailing dot removed.
fn addr_spec_domain(addr: &str) -> Option<String> {
    let addr = addr.trim_matches(|c: char| c == ' ' || c == '\t');
    if addr.is_empty()
        || addr.chars().any(|c| {
            c == ' '
                || c == '\t'
                || c == '<'
                || c == '>'
                || c == ','
                || c == ';'
                || c == ':'
                || c.is_control()
        })
    {
        return None;
    }
    // Find '@' separators outside a quoted local part.
    let mut separators: Vec<usize> = Vec::new();
    let mut in_quote = false;
    let mut escaped = false;
    for (index, ch) in addr.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if in_quote {
            if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_quote = false;
            }
            continue;
        }
        match ch {
            '"' => in_quote = true,
            '@' => separators.push(index),
            _ => {}
        }
    }
    if in_quote || separators.len() != 1 {
        return None;
    }
    let at = *separators.first()?;
    let local = addr.get(..at)?;
    let domain = addr.get(at + 1..)?;
    if local.is_empty() || domain.is_empty() {
        return None;
    }
    let domain = domain
        .strip_suffix('.')
        .unwrap_or(domain)
        .to_ascii_lowercase();
    if is_valid_domain(&domain) {
        Some(domain)
    } else {
        None
    }
}

/// The domain of the message's single `From:` mailbox, or `None` when
/// there is not exactly one From field holding exactly one address
/// (multiple fields, groups, address lists, and domain literals all
/// yield `None` — no alignment is possible for them).
pub fn from_domain(headers: &[HeaderField]) -> Option<String> {
    let fields: Vec<&HeaderField> = headers
        .iter()
        .filter(|field| field.name_lower == "from")
        .collect();
    let field = fields.first()?;
    if fields.len() != 1 {
        return None;
    }
    let unfolded = unfold_bytes(&field.value);
    let text = std::str::from_utf8(&unfolded).ok()?;
    let cleaned = strip_comments(text)?.trim().to_string();
    if cleaned.contains('<') || cleaned.contains('>') {
        let open = cleaned.find('<')?;
        let close = cleaned.find('>')?;
        if cleaned.matches('<').count() != 1 || cleaned.matches('>').count() != 1 || close < open {
            return None;
        }
        let before = cleaned.get(..open)?.trim();
        let after = cleaned.get(close + 1..)?.trim();
        // A comma, semicolon, or colon outside the angle brackets means
        // a list or group, not one mailbox with a display name.
        if before.contains(',') || before.contains(';') || before.contains(':') {
            return None;
        }
        if after.contains(',') || after.contains(';') || after.contains(':') {
            return None;
        }
        let inside = cleaned.get(open + 1..close)?;
        return addr_spec_domain(inside);
    }
    if cleaned.contains(',') || cleaned.contains(';') || cleaned.contains(':') {
        return None;
    }
    addr_spec_domain(&cleaned)
}
