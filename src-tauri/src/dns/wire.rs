//! Bounds-checked DNS wire parsing for TXT answers.
//!
//! Everything here treats the message as hostile: every offset, length, and
//! slice access is checked, compression pointers must point backwards (so
//! loops are impossible) and are jump-capped, and any inconsistency is a
//! [`DnsError::Malformed`] refusal rather than a panic.
//!
//! The Linux resolver uses the whole module (`parse_message`, which calls
//! `parse_txt_rdata`); macOS uses only `parse_txt_rdata`, and Windows and
//! the unsupported targets use neither. Tests exercise all of it on every
//! platform, so dead code is allowed only off Linux, where the full
//! module is live.

#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use super::{DnsError, TxtAnswer, TxtRecord};

pub(crate) const MAX_MESSAGE_LEN: usize = 64 * 1024;
const MAX_TXT_RECORDS: usize = 32;
const MAX_TXT_RECORD_LEN: usize = 8 * 1024;
const MAX_CNAME_CHAIN: usize = 32;
const MAX_NAME_JUMPS: usize = 32;
const MAX_NAME_WIRE_LEN: usize = 255;

const TYPE_TXT: u16 = 16;
const TYPE_CNAME: u16 = 5;
const CLASS_IN: u16 = 1;

const FLAG_QR: u16 = 0x8000;
const FLAG_TC: u16 = 0x0200;
const RCODE_MASK: u16 = 0x000F;
const RCODE_NOERROR: u16 = 0;
const RCODE_NXDOMAIN: u16 = 3;

fn malformed<T>() -> Result<T, DnsError> {
    Err(DnsError::Malformed)
}

fn u16_at(msg: &[u8], pos: usize) -> Result<u16, DnsError> {
    let hi = msg.get(pos).copied().ok_or(DnsError::Malformed)?;
    let lo = msg.get(pos + 1).copied().ok_or(DnsError::Malformed)?;
    Ok(u16::from_be_bytes([hi, lo]))
}

fn u32_at(msg: &[u8], pos: usize) -> Result<u32, DnsError> {
    let mut bytes = [0u8; 4];
    for (i, byte) in bytes.iter_mut().enumerate() {
        *byte = msg.get(pos + i).copied().ok_or(DnsError::Malformed)?;
    }
    Ok(u32::from_be_bytes(bytes))
}

/// Read a (possibly compressed) domain name at `start`.
///
/// Returns the lowercased labels and the offset just past the name in the
/// original stream (past the pointer, not past its target). Pointers must
/// target an earlier offset, which makes pointer loops impossible; a jump
/// cap bounds even pathological chains.
fn read_name(msg: &[u8], start: usize) -> Result<(Vec<Vec<u8>>, usize), DnsError> {
    let mut labels: Vec<Vec<u8>> = Vec::new();
    let mut pos = start;
    let mut next: Option<usize> = None;
    let mut jumps = 0usize;
    let mut wire_len = 0usize;
    loop {
        let byte = msg.get(pos).copied().ok_or(DnsError::Malformed)?;
        match byte & 0xC0 {
            0x00 => {
                let label_len = byte as usize;
                pos += 1;
                if label_len == 0 {
                    match next {
                        Some(end) => return Ok((labels, end)),
                        None => return Ok((labels, pos)),
                    }
                }
                wire_len += label_len + 1;
                if wire_len > MAX_NAME_WIRE_LEN {
                    return malformed();
                }
                let end = pos.checked_add(label_len).ok_or(DnsError::Malformed)?;
                let slice = msg.get(pos..end).ok_or(DnsError::Malformed)?;
                labels.push(slice.iter().map(|b| b.to_ascii_lowercase()).collect());
                pos = end;
            }
            0xC0 => {
                let second = msg.get(pos + 1).copied().ok_or(DnsError::Malformed)?;
                let target = (((byte & 0x3F) as usize) << 8) | second as usize;
                jumps += 1;
                if jumps > MAX_NAME_JUMPS || target >= pos {
                    return malformed();
                }
                if next.is_none() {
                    next = Some(pos + 2);
                }
                pos = target;
            }
            _ => return malformed(),
        }
    }
}

/// Parse one TXT record's RDATA: length-prefixed character-strings that
/// must exactly fill `rdata`.
pub(crate) fn parse_txt_rdata(rdata: &[u8]) -> Result<TxtRecord, DnsError> {
    if rdata.is_empty() || rdata.len() > MAX_TXT_RECORD_LEN {
        return malformed();
    }
    let mut strings = Vec::new();
    let mut pos = 0usize;
    while pos < rdata.len() {
        let len = rdata.get(pos).copied().ok_or(DnsError::Malformed)? as usize;
        pos += 1;
        let end = pos.checked_add(len).ok_or(DnsError::Malformed)?;
        let slice = rdata.get(pos..end).ok_or(DnsError::Malformed)?;
        strings.push(slice.to_vec());
        pos = end;
    }
    if strings.is_empty() {
        return malformed();
    }
    Ok(TxtRecord { strings })
}

struct TxtCandidate {
    owner: Vec<Vec<u8>>,
    ttl: Duration,
    record: TxtRecord,
}

/// Parse a complete DNS response message into a [`TxtAnswer`].
///
/// Only `TYPE=TXT`/`CLASS=IN` answers are kept. When the message names a
/// question, TXT records are accepted only for the queried name or for a
/// name reachable from it through `CNAME` records in the same message, so
/// an unrelated TXT record elsewhere in the answer cannot be mistaken for
/// the queried one. The reported TTL is the minimum over kept records.
pub(crate) fn parse_message(msg: &[u8]) -> Result<TxtAnswer, DnsError> {
    if msg.len() < 12 || msg.len() > MAX_MESSAGE_LEN {
        return malformed();
    }
    let flags = u16_at(msg, 2)?;
    // QR must be set (this is a response) and TC must be clear (the message
    // claims to be complete).
    if flags & FLAG_QR == 0 || flags & FLAG_TC != 0 {
        return malformed();
    }
    let rcode = flags & RCODE_MASK;
    let question_count = u16_at(msg, 4)? as usize;
    let answer_count = u16_at(msg, 6)? as usize;

    let mut pos = 12usize;
    let mut question_name: Option<Vec<Vec<u8>>> = None;
    for _ in 0..question_count {
        let (name, next) = read_name(msg, pos)?;
        if question_name.is_none() {
            question_name = Some(name);
        }
        let qend = next.checked_add(4).ok_or(DnsError::Malformed)?;
        if qend > msg.len() {
            return malformed();
        }
        pos = qend;
    }

    let mut cnames: HashMap<Vec<Vec<u8>>, Vec<Vec<u8>>> = HashMap::new();
    let mut candidates: Vec<TxtCandidate> = Vec::new();
    for _ in 0..answer_count {
        let (owner, next) = read_name(msg, pos)?;
        let rrtype = u16_at(msg, next)?;
        let rrclass = u16_at(msg, next + 2)?;
        let ttl = Duration::from_secs(u32_at(msg, next + 4)? as u64);
        let rdlen = u16_at(msg, next + 8)? as usize;
        let rdata_start = next + 10;
        let rdata_end = rdata_start.checked_add(rdlen).ok_or(DnsError::Malformed)?;
        let rdata = msg.get(rdata_start..rdata_end).ok_or(DnsError::Malformed)?;
        if rrclass == CLASS_IN && rrtype == TYPE_CNAME {
            if cnames.len() >= MAX_CNAME_CHAIN {
                return malformed();
            }
            let (target, name_end) = read_name(msg, rdata_start)?;
            if name_end != rdata_end {
                return malformed();
            }
            cnames.insert(owner, target);
        } else if rrclass == CLASS_IN && rrtype == TYPE_TXT {
            if candidates.len() >= MAX_TXT_RECORDS {
                return malformed();
            }
            let record = parse_txt_rdata(rdata)?;
            candidates.push(TxtCandidate { owner, ttl, record });
        }
        pos = rdata_end;
    }

    match rcode {
        RCODE_NOERROR => {}
        RCODE_NXDOMAIN => {
            return Ok(TxtAnswer::NoRecords {
                ttl: Duration::ZERO,
            })
        }
        _ => return Err(DnsError::Unavailable),
    }

    // Names whose TXT records answer the question: the question name plus
    // everything reachable from it through in-message CNAMEs.
    let mut wanted: HashSet<Vec<Vec<u8>>> = HashSet::new();
    if let Some(question) = &question_name {
        wanted.insert(question.clone());
        let mut frontier: Vec<Vec<Vec<u8>>> = vec![question.clone()];
        while let Some(source) = frontier.pop() {
            if let Some(target) = cnames.get(&source) {
                if wanted.insert(target.clone()) {
                    frontier.push(target.clone());
                }
            }
        }
    }

    let mut records: Vec<TxtRecord> = Vec::new();
    let mut min_ttl: Option<Duration> = None;
    for candidate in candidates {
        if question_name.is_some() && !wanted.contains(&candidate.owner) {
            continue;
        }
        min_ttl = Some(match min_ttl {
            Some(current) => current.min(candidate.ttl),
            None => candidate.ttl,
        });
        records.push(candidate.record);
    }

    match min_ttl {
        Some(ttl) => Ok(TxtAnswer::Found { records, ttl }),
        None => Ok(TxtAnswer::NoRecords {
            ttl: Duration::ZERO,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(flags: u16, qd: u16, an: u16) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&0x1234u16.to_be_bytes());
        out.extend_from_slice(&flags.to_be_bytes());
        out.extend_from_slice(&qd.to_be_bytes());
        out.extend_from_slice(&an.to_be_bytes());
        out.extend_from_slice(&0u16.to_be_bytes());
        out.extend_from_slice(&0u16.to_be_bytes());
        out
    }

    fn name_wire(name: &str) -> Vec<u8> {
        let mut out = Vec::new();
        for label in name.split('.') {
            out.push(label.len() as u8);
            out.extend_from_slice(label.as_bytes());
        }
        out.push(0);
        out
    }

    fn question(name: &str) -> Vec<u8> {
        let mut out = name_wire(name);
        out.extend_from_slice(&TYPE_TXT.to_be_bytes());
        out.extend_from_slice(&CLASS_IN.to_be_bytes());
        out
    }

    fn answer(owner: &[u8], rrtype: u16, rrclass: u16, ttl: u32, rdata: &[u8]) -> Vec<u8> {
        let mut out = owner.to_vec();
        out.extend_from_slice(&rrtype.to_be_bytes());
        out.extend_from_slice(&rrclass.to_be_bytes());
        out.extend_from_slice(&ttl.to_be_bytes());
        out.extend_from_slice(&(rdata.len() as u16).to_be_bytes());
        out.extend_from_slice(rdata);
        out
    }

    fn txt_rdata(strings: &[&[u8]]) -> Vec<u8> {
        let mut out = Vec::new();
        for string in strings {
            out.push(string.len() as u8);
            out.extend_from_slice(string);
        }
        out
    }

    fn message(flags: u16, questions: &[Vec<u8>], answers: &[Vec<u8>]) -> Vec<u8> {
        let mut out = header(flags, questions.len() as u16, answers.len() as u16);
        for part in questions.iter().chain(answers.iter()) {
            out.extend_from_slice(part);
        }
        out
    }

    const NOERROR: u16 = 0x8000;

    #[test]
    fn parses_txt_answers_and_reports_min_ttl() {
        let msg = message(
            NOERROR,
            &[question("sel._domainkey.example.com")],
            &[
                answer(
                    &[0xC0, 12],
                    TYPE_TXT,
                    CLASS_IN,
                    600,
                    &txt_rdata(&[b"v=DKIM1; ", b"p=KEY"]),
                ),
                answer(
                    &name_wire("sel._domainkey.example.com"),
                    TYPE_TXT,
                    CLASS_IN,
                    300,
                    &txt_rdata(&[b"second"]),
                ),
            ],
        );
        match parse_message(&msg).expect("valid message") {
            TxtAnswer::Found { records, ttl } => {
                assert_eq!(ttl, Duration::from_secs(300));
                assert_eq!(records.len(), 2);
                assert_eq!(
                    records[0].strings,
                    vec![b"v=DKIM1; ".to_vec(), b"p=KEY".to_vec()]
                );
                assert_eq!(records[0].concatenated(), b"v=DKIM1; p=KEY");
                assert_eq!(records[1].strings, vec![b"second".to_vec()]);
            }
            other => panic!("expected Found, got {other:?}"),
        }
    }

    #[test]
    fn nxdomain_and_nodata_are_no_records() {
        let nx = message(0x8003, &[question("gone.example.com")], &[]);
        assert_eq!(
            parse_message(&nx),
            Ok(TxtAnswer::NoRecords {
                ttl: Duration::ZERO
            })
        );
        let nodata = message(NOERROR, &[question("example.com")], &[]);
        assert_eq!(
            parse_message(&nodata),
            Ok(TxtAnswer::NoRecords {
                ttl: Duration::ZERO
            })
        );
    }

    #[test]
    fn servfail_is_unavailable_not_malformed() {
        let msg = message(0x8002, &[question("example.com")], &[]);
        assert_eq!(parse_message(&msg), Err(DnsError::Unavailable));
    }

    #[test]
    fn cname_chain_within_message_is_followed() {
        let msg = message(
            NOERROR,
            &[question("alias.example.com")],
            &[
                answer(
                    &name_wire("alias.example.com"),
                    TYPE_CNAME,
                    CLASS_IN,
                    600,
                    &name_wire("real.example.com"),
                ),
                answer(
                    &name_wire("real.example.com"),
                    TYPE_TXT,
                    CLASS_IN,
                    600,
                    &txt_rdata(&[b"k=v"]),
                ),
            ],
        );
        assert!(matches!(parse_message(&msg), Ok(TxtAnswer::Found { .. })));
    }

    #[test]
    fn unrelated_txt_owner_is_not_accepted() {
        let msg = message(
            NOERROR,
            &[question("alias.example.com")],
            &[answer(
                &name_wire("other.example.com"),
                TYPE_TXT,
                CLASS_IN,
                600,
                &txt_rdata(&[b"k=v"]),
            )],
        );
        assert_eq!(
            parse_message(&msg),
            Ok(TxtAnswer::NoRecords {
                ttl: Duration::ZERO
            })
        );
    }

    #[test]
    fn non_txt_and_non_in_answers_are_ignored() {
        let a_only = message(
            NOERROR,
            &[question("example.com")],
            &[answer(
                &name_wire("example.com"),
                1,
                CLASS_IN,
                600,
                &[192, 0, 2, 1],
            )],
        );
        assert!(matches!(
            parse_message(&a_only),
            Ok(TxtAnswer::NoRecords { .. })
        ));
        let txt_chaos = message(
            NOERROR,
            &[question("example.com")],
            &[answer(
                &name_wire("example.com"),
                TYPE_TXT,
                3,
                600,
                &txt_rdata(&[b"k=v"]),
            )],
        );
        assert!(matches!(
            parse_message(&txt_chaos),
            Ok(TxtAnswer::NoRecords { .. })
        ));
    }

    #[test]
    fn rejects_truncated_and_oversized_messages() {
        assert_eq!(parse_message(&[]), Err(DnsError::Malformed));
        assert_eq!(parse_message(&[0u8; 5]), Err(DnsError::Malformed));
        assert_eq!(
            parse_message(&vec![0u8; MAX_MESSAGE_LEN + 1]),
            Err(DnsError::Malformed)
        );

        // Question name with no qtype/qclass after it.
        let mut short_question = header(NOERROR, 1, 0);
        short_question.extend_from_slice(&name_wire("example.com"));
        assert_eq!(parse_message(&short_question), Err(DnsError::Malformed));

        // Answer claims 10 bytes of RDATA but carries 3.
        let mut inflated = header(NOERROR, 1, 1);
        inflated.extend_from_slice(&question("example.com"));
        inflated.extend_from_slice(&name_wire("example.com"));
        inflated.extend_from_slice(&TYPE_TXT.to_be_bytes());
        inflated.extend_from_slice(&CLASS_IN.to_be_bytes());
        inflated.extend_from_slice(&600u32.to_be_bytes());
        inflated.extend_from_slice(&10u16.to_be_bytes());
        inflated.extend_from_slice(&[3, b'a', b'b']);
        assert_eq!(parse_message(&inflated), Err(DnsError::Malformed));

        // Header promises an answer that is not there.
        let mut missing = header(NOERROR, 1, 1);
        missing.extend_from_slice(&question("example.com"));
        assert_eq!(parse_message(&missing), Err(DnsError::Malformed));
    }

    #[test]
    fn rejects_non_response_and_truncated_flag() {
        let query = message(0x0000, &[question("example.com")], &[]);
        assert_eq!(parse_message(&query), Err(DnsError::Malformed));
        let truncated = message(0x8200, &[question("example.com")], &[]);
        assert_eq!(parse_message(&truncated), Err(DnsError::Malformed));
    }

    #[test]
    fn rejects_compression_loops_and_forward_pointers() {
        // Answer owner points at itself.
        let q = question("a.example.com");
        let answer_offset = 12 + q.len();
        let loop_msg = message(
            NOERROR,
            &[q.clone()],
            &[answer(
                &[0xC0, answer_offset as u8],
                TYPE_TXT,
                CLASS_IN,
                600,
                &txt_rdata(&[b"k=v"]),
            )],
        );
        assert_eq!(parse_message(&loop_msg), Err(DnsError::Malformed));

        // Answer owner points far ahead of itself.
        let forward_msg = message(
            NOERROR,
            &[q.clone()],
            &[answer(
                &[0xC0, 200],
                TYPE_TXT,
                CLASS_IN,
                600,
                &txt_rdata(&[b"k=v"]),
            )],
        );
        assert_eq!(parse_message(&forward_msg), Err(DnsError::Malformed));

        // Pointer into a label length that runs off the end of the message.
        let mut dangling = message(
            NOERROR,
            &[q],
            &[answer(
                &[0xC0, 0],
                TYPE_TXT,
                CLASS_IN,
                600,
                &txt_rdata(&[b"k=v"]),
            )],
        );
        let tail = dangling.len();
        dangling[12 + 15] = 0xC0;
        dangling[12 + 16] = tail as u8;
        dangling.push(63);
        assert_eq!(parse_message(&dangling), Err(DnsError::Malformed));
    }

    #[test]
    fn rejects_reserved_label_types() {
        let msg = message(
            NOERROR,
            &[question("example.com")],
            &[answer(
                &[0x40, 1, b'a', 0],
                TYPE_TXT,
                CLASS_IN,
                600,
                &txt_rdata(&[b"k=v"]),
            )],
        );
        assert_eq!(parse_message(&msg), Err(DnsError::Malformed));
    }

    #[test]
    fn rejects_too_many_txt_records() {
        let one = answer(
            &name_wire("example.com"),
            TYPE_TXT,
            CLASS_IN,
            600,
            &txt_rdata(&[b"k=v"]),
        );
        let answers: Vec<Vec<u8>> = (0..33).map(|_| one.clone()).collect();
        let msg = message(NOERROR, &[question("example.com")], &answers);
        assert_eq!(parse_message(&msg), Err(DnsError::Malformed));
    }

    #[test]
    fn rejects_txt_record_over_size_limit() {
        let mut rdata = Vec::new();
        while rdata.len() <= MAX_TXT_RECORD_LEN {
            rdata.push(255);
            rdata.extend_from_slice(&[b'a'; 255]);
        }
        let msg = message(
            NOERROR,
            &[question("example.com")],
            &[answer(
                &name_wire("example.com"),
                TYPE_TXT,
                CLASS_IN,
                600,
                &rdata,
            )],
        );
        assert_eq!(parse_message(&msg), Err(DnsError::Malformed));
    }

    #[test]
    fn txt_rdata_parser_requires_exact_fill() {
        assert_eq!(parse_txt_rdata(&[]), Err(DnsError::Malformed));
        assert_eq!(parse_txt_rdata(&[3, b'a', b'b']), Err(DnsError::Malformed));
        assert_eq!(
            parse_txt_rdata(&[1, b'a', 5, b'b']),
            Err(DnsError::Malformed)
        );
        let ok = parse_txt_rdata(&[3, b'a', b'b', b'c', 2, b'd', b'e']).expect("exact fill");
        assert_eq!(ok.strings, vec![b"abc".to_vec(), b"de".to_vec()]);
        let empty_string = parse_txt_rdata(&[0]).expect("one empty string");
        assert_eq!(empty_string.strings, vec![Vec::<u8>::new()]);
    }
}
