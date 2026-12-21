//! RFC 6376 canonicalization (Section 3.4) over exact raw bytes.
//!
//! Everything here is byte-oriented: header and body bytes are never
//! decoded as text, so non-ASCII content canonicalizes by the same rules.

#![cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "first caller (Stage 2c verdict persistence) lands in threestrands-u2z.5"
    )
)]

use super::parse::HeaderField;

/// Which canonicalization algorithm a `c=` tag (or one half of it) names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CanonKind {
    Simple,
    Relaxed,
}

/// Insert a CR before every LF that is not already preceded by one.
///
/// DKIM canonicalization is defined over CRLF line endings. Mail stores
/// often drop the CR, so a bare-LF message is upgraded for
/// canonicalization only; the stored bytes are untouched. A lone CR that
/// is not part of a CRLF pair is left alone.
pub fn normalize_line_endings(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len());
    for &byte in raw {
        if byte == b'\n' && out.last() != Some(&b'\r') {
            out.push(b'\r');
        }
        out.push(byte);
    }
    out
}

/// Split a canonicalized (CRLF) body into lines without their terminators.
///
/// A body ending in CRLF yields a final empty segment, mirroring a plain
/// split; callers drop trailing empty lines anyway.
fn body_lines(body: &[u8]) -> Vec<&[u8]> {
    let mut lines = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    while i + 1 < body.len() {
        if body.get(i) == Some(&b'\r') && body.get(i + 1) == Some(&b'\n') {
            lines.push(body.get(start..i).unwrap_or(&[]));
            i += 2;
            start = i;
        } else {
            i += 1;
        }
    }
    lines.push(body.get(start..).unwrap_or(&[]));
    lines
}

/// RFC 6376 Section 3.4.3: ignore empty lines at the end of the body,
/// convert the trailing `*CRLF` to a single CRLF. A completely empty body
/// canonicalizes to one CRLF.
pub fn canonicalize_body_simple(body: &[u8]) -> Vec<u8> {
    let mut lines = body_lines(body);
    while matches!(lines.last(), Some(line) if line.is_empty()) {
        lines.pop();
    }
    let mut out = Vec::new();
    for line in lines {
        out.extend_from_slice(line);
        out.extend_from_slice(b"\r\n");
    }
    if out.is_empty() {
        out.extend_from_slice(b"\r\n");
    }
    out
}

/// RFC 6376 Section 3.4.4: reduce WSP runs in each line to one SP, ignore
/// WSP at the end of lines, ignore empty lines at the end of the body.
/// A completely empty body canonicalizes to the empty string (unlike the
/// simple algorithm).
pub fn canonicalize_body_relaxed(body: &[u8]) -> Vec<u8> {
    let mut lines: Vec<Vec<u8>> = body_lines(body)
        .iter()
        .map(|line| reduce_wsp_line(line))
        .collect();
    while matches!(lines.last(), Some(line) if line.is_empty()) {
        lines.pop();
    }
    let mut out = Vec::new();
    for line in &lines {
        out.extend_from_slice(line);
        out.extend_from_slice(b"\r\n");
    }
    out
}

/// Reduce every WSP run to a single SP and strip trailing WSP.
fn reduce_wsp_line(line: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(line.len());
    let mut in_wsp = false;
    for &byte in line {
        if byte == b' ' || byte == b'\t' {
            if !in_wsp {
                out.push(b' ');
                in_wsp = true;
            }
        } else {
            out.push(byte);
            in_wsp = false;
        }
    }
    while matches!(out.last(), Some(b' ')) {
        out.pop();
    }
    out
}

pub fn canonicalize_body(body: &[u8], kind: CanonKind) -> Vec<u8> {
    match kind {
        CanonKind::Simple => canonicalize_body_simple(body),
        CanonKind::Relaxed => canonicalize_body_relaxed(body),
    }
}

/// Unfold a header value: remove CRLF pairs that precede folding WSP,
/// keeping the WSP itself (RFC 5322 unfolding).
fn unfold(value: &[u8]) -> Vec<u8> {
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

/// The relaxed header value form: unfolded, WSP runs reduced to one SP,
/// and no WSP at either end (which also removes WSP around the colon,
/// since the reduced value is joined straight onto `name:`).
fn relaxed_value(value: &[u8]) -> Vec<u8> {
    let unfolded = unfold(value);
    let reduced = reduce_wsp_line(&unfolded);
    let start = reduced
        .iter()
        .position(|byte| *byte != b' ')
        .unwrap_or(reduced.len());
    reduced.get(start..).unwrap_or(&[]).to_vec()
}

/// Canonicalize one header field, without a trailing CRLF. Callers add
/// the CRLF that RFC 6376 Section 3.7 requires between signed fields.
pub fn canonicalize_header(field: &HeaderField, kind: CanonKind) -> Vec<u8> {
    match kind {
        CanonKind::Simple => field.raw.clone(),
        CanonKind::Relaxed => {
            let mut out = field.name_lower.as_bytes().to_vec();
            out.push(b':');
            out.extend_from_slice(&relaxed_value(&field.value));
            out
        }
    }
}

/// Delete the value of the `b=` tag (including all surrounding
/// whitespace, RFC 6376 Section 3.7 step 2) from a DKIM-Signature
/// field's raw `name:value` bytes. Tag values cannot contain a bare
/// `;`, so scanning for segment boundaries on the raw folded bytes is
/// sound here.
fn strip_signature_value(raw: &[u8]) -> Vec<u8> {
    let Some(colon) = raw.iter().position(|byte| *byte == b':') else {
        return raw.to_vec();
    };
    let value_start = colon + 1;
    let mut segment_start = value_start;
    let mut i = value_start;
    loop {
        let at_end = i >= raw.len();
        if at_end || raw.get(i) == Some(&b';') {
            let segment = raw.get(segment_start..i).unwrap_or(&[]);
            if let Some(eq) = segment.iter().position(|byte| *byte == b'=') {
                let tag_bytes = unfold(segment.get(..eq).unwrap_or(&[]));
                let tag = String::from_utf8_lossy(&tag_bytes);
                let tag = tag.trim_matches(|c: char| c == ' ' || c == '\t');
                if tag.eq_ignore_ascii_case("b") {
                    let mut out = Vec::with_capacity(raw.len());
                    out.extend_from_slice(raw.get(..segment_start + eq + 1).unwrap_or(&[]));
                    if !at_end {
                        out.extend_from_slice(raw.get(i..).unwrap_or(&[]));
                    }
                    return out;
                }
            }
            if at_end {
                return raw.to_vec();
            }
            segment_start = i + 1;
        }
        if at_end {
            return raw.to_vec();
        }
        i += 1;
    }
}

/// Canonicalize the DKIM-Signature field being verified: its `b=` value
/// is treated as empty, and (unlike the signed fields) no trailing CRLF
/// follows it.
pub fn canonicalize_signature_header(field: &HeaderField, kind: CanonKind) -> Vec<u8> {
    let stripped = strip_signature_value(&field.raw);
    let stripped_field = HeaderField {
        name_lower: field.name_lower.clone(),
        raw: stripped,
        value: Vec::new(),
    };
    // For relaxed canonicalization the value must be the (stripped)
    // value portion, so rebuild it from the stripped raw bytes.
    if kind == CanonKind::Relaxed {
        let value = match stripped_field.raw.iter().position(|byte| *byte == b':') {
            Some(colon) => stripped_field.raw.get(colon + 1..).unwrap_or(&[]).to_vec(),
            None => Vec::new(),
        };
        let mut out = field.name_lower.as_bytes().to_vec();
        out.push(b':');
        out.extend_from_slice(&relaxed_value(&value));
        out
    } else {
        stripped_field.raw
    }
}

/// Build the header hash input (RFC 6376 Sections 3.7 and 5.4.2):
/// each name in `signed_names`, in order, picks the bottommost not yet
/// used instance in the header block (the field at `signature_index`
/// itself is never in the pool); a name with no remaining instance
/// contributes the null string. The DKIM-Signature field comes last,
/// with its `b=` value emptied and no trailing CRLF.
pub fn signed_headers_data(
    headers: &[HeaderField],
    signature_index: usize,
    signed_names: &[String],
    kind: CanonKind,
) -> Vec<u8> {
    let mut used = vec![false; headers.len()];
    if let Some(slot) = used.get_mut(signature_index) {
        *slot = true;
    }
    let mut out = Vec::new();
    for name in signed_names {
        let mut picked: Option<usize> = None;
        for (index, field) in headers.iter().enumerate() {
            if field.name_lower == *name && !used.get(index).copied().unwrap_or(true) {
                picked = Some(index);
            }
        }
        if let Some(index) = picked {
            if let Some(slot) = used.get_mut(index) {
                *slot = true;
            }
            if let Some(field) = headers.get(index) {
                out.extend_from_slice(&canonicalize_header(field, kind));
                out.extend_from_slice(b"\r\n");
            }
        }
    }
    if let Some(field) = headers.get(signature_index) {
        out.extend_from_slice(&canonicalize_signature_header(field, kind));
    }
    out
}
