//! DKIM key records (RFC 6376 Section 3.6.1) and signature verification
//! over the parsed public keys.
//!
//! RSA keys in DNS are DER-encoded. RFC 6376 names the PKCS#1
//! `RSAPublicKey`, but in practice publishers (following RFC 6376
//! Appendix C) publish SubjectPublicKeyInfo; both encodings are
//! accepted. A small bounded DER walker extracts the modulus and
//! exponent either way so the key size can be classified (in
//! particular, below-1024-bit keys are `Weak`, which the `rsa` crate's
//! own decoder would simply refuse without saying why).

#![cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "first caller (Stage 2c verdict persistence) lands in threestrands-u2z.5"
    )
)]

use base64::Engine;
use rsa::pkcs1v15::{Signature as RsaSignature, VerifyingKey as RsaVerifyingKey};
use rsa::sha2::Sha256;
use rsa::signature::Verifier;
use rsa::PublicKey;

use super::parse::{parse_tag_list, remove_wsp, MAX_KEY_RECORD_BYTES};
use super::{MAX_RSA_BITS, MIN_RSA_BITS};

/// Why an RSA public key was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RsaKeyError {
    /// Modulus outside the accepted 1024..=4096-bit range.
    Weak,
    /// DER structure or key components invalid.
    Malformed,
}

/// Decode base64 the way DKIM tag values appear in the wild: folding
/// whitespace has already been removed by the caller, and missing
/// padding is tolerated. Anything else invalid is `None`.
pub fn decode_base64(value: &str) -> Option<Vec<u8>> {
    let mut padded = value.to_string();
    let remainder = padded.len() % 4;
    if remainder == 1 {
        return None;
    }
    if remainder > 0 {
        padded.push_str(&"=".repeat(4 - remainder));
    }
    base64::engine::general_purpose::STANDARD
        .decode(padded.as_bytes())
        .ok()
}

/// One selected DKIM key record, with the policy tags already reduced
/// to the booleans the caller must honor.
#[derive(Clone, Debug)]
pub struct ParsedKey {
    /// `k=` value, whitespace removed and lowercased (`rsa` default).
    pub key_type: String,
    /// Decoded `p=` bytes: DER for RSA, the raw 32-byte key for Ed25519.
    pub public_key: Vec<u8>,
    /// The key record's `h=` list allows `sha256` (absent allows all).
    pub allows_sha256: bool,
    /// The key record's `s=` list allows email (absent allows all).
    pub service_allows_email: bool,
    /// The key record carries the `t=s` flag: the signer identity `i=`
    /// must be exactly `d=`, subdomains excluded.
    pub require_exact_identity: bool,
}

/// The outcome of picking one key record out of a TXT answer.
#[derive(Clone, Debug)]
pub enum KeyRecordOutcome {
    Ready(Box<ParsedKey>),
    /// `p=` present but empty: the key has been revoked.
    Revoked,
    /// More than one key record at the selector name.
    Ambiguous,
    /// No key record at the selector name.
    Missing,
    /// A record purporting to be a key record would not parse, or the
    /// single key record's `p=` was not valid base64.
    Malformed,
}

/// Select the key record from the concatenated TXT records at a
/// selector name. Records that are not key records (no `p=`, or a
/// `v=` that is not `DKIM1` first per RFC 6376 Section 3.6.1) do not
/// count toward ambiguity.
pub fn select_key_record(records: &[Vec<u8>]) -> KeyRecordOutcome {
    let mut found: Vec<super::parse::TagList> = Vec::new();
    let mut saw_unparseable = false;
    for bytes in records {
        if bytes.len() > MAX_KEY_RECORD_BYTES {
            saw_unparseable = true;
            continue;
        }
        let Some(tag_list) = parse_tag_list(bytes) else {
            saw_unparseable = true;
            continue;
        };
        if let Some(version) = tag_list.tags.get("v") {
            let is_first = tag_list.order.first().is_some_and(|name| name == "v");
            if !is_first || version.trim() != "DKIM1" {
                continue;
            }
        }
        if tag_list.tags.contains_key("p") {
            found.push(tag_list);
        }
    }
    match found.len() {
        0 if saw_unparseable => KeyRecordOutcome::Malformed,
        0 => KeyRecordOutcome::Missing,
        1 => {
            let tag_list = found.swap_remove(0);
            let p_value = tag_list.tags.get("p").cloned().unwrap_or_default();
            let p_clean = remove_wsp(&p_value);
            if p_clean.is_empty() {
                return KeyRecordOutcome::Revoked;
            }
            let Some(public_key) = decode_base64(&p_clean) else {
                return KeyRecordOutcome::Malformed;
            };
            let key_type = tag_list
                .tags
                .get("k")
                .map(|value| remove_wsp(value).to_ascii_lowercase())
                .unwrap_or_else(|| "rsa".to_string());
            let allows_sha256 = tag_list
                .tags
                .get("h")
                .map(|value| {
                    value
                        .split(':')
                        .any(|alg| remove_wsp(alg).eq_ignore_ascii_case("sha256"))
                })
                .unwrap_or(true);
            let service_allows_email = tag_list
                .tags
                .get("s")
                .map(|value| {
                    value.split(':').any(|service| {
                        let service = remove_wsp(service);
                        service == "*" || service.eq_ignore_ascii_case("email")
                    })
                })
                .unwrap_or(true);
            let require_exact_identity = tag_list.tags.get("t").is_some_and(|value| {
                value
                    .split(':')
                    .any(|flag| remove_wsp(flag).eq_ignore_ascii_case("s"))
            });
            KeyRecordOutcome::Ready(Box::new(ParsedKey {
                key_type,
                public_key,
                allows_sha256,
                service_allows_email,
                require_exact_identity,
            }))
        }
        _ => KeyRecordOutcome::Ambiguous,
    }
}

/// A bounded DER TLV reader: definite lengths of at most two bytes,
/// never reading past the end of the buffer.
struct DerReader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> DerReader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    fn peek_tag(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    /// Read one TLV with the expected tag and return its content,
    /// advancing past it.
    fn read_tlv(&mut self, expected_tag: u8) -> Option<&'a [u8]> {
        let tag = self.bytes.get(self.pos).copied()?;
        if tag != expected_tag {
            return None;
        }
        let length_byte = *self.bytes.get(self.pos + 1)?;
        let (len, header_len) = match length_byte {
            0x00..=0x7f => (usize::from(length_byte), 2usize),
            0x81 => {
                let len = *self.bytes.get(self.pos + 2)?;
                (usize::from(len), 3usize)
            }
            0x82 => {
                let hi = *self.bytes.get(self.pos + 2)?;
                let lo = *self.bytes.get(self.pos + 3)?;
                ((usize::from(hi) << 8) | usize::from(lo), 4usize)
            }
            _ => return None,
        };
        let content_start = self.pos.checked_add(header_len)?;
        let content_end = content_start.checked_add(len)?;
        let content = self.bytes.get(content_start..content_end)?;
        self.pos = content_end;
        Some(content)
    }

    fn at_end(&self) -> bool {
        self.pos == self.bytes.len()
    }
}

/// Extract (modulus content, exponent content) from a DER RSA public
/// key in either SPKI or PKCS#1 form. `None` on any structural problem.
fn rsa_components(der: &[u8]) -> Option<(Vec<u8>, Vec<u8>)> {
    let mut outer = DerReader::new(der);
    let body = outer.read_tlv(0x30)?;
    if !outer.at_end() {
        return None;
    }
    let mut reader = DerReader::new(body);
    let inner = if reader.peek_tag() == Some(0x30) {
        // SubjectPublicKeyInfo: skip the algorithm identifier, then the
        // BIT STRING wraps the PKCS#1 key with a zero unused-bits byte.
        reader.read_tlv(0x30)?;
        let bit_string = reader.read_tlv(0x03)?;
        if !reader.at_end() {
            return None;
        }
        let pkcs1 = bit_string.get(1..)?;
        let mut pkcs1_reader = DerReader::new(pkcs1);
        let sequence = pkcs1_reader.read_tlv(0x30)?;
        if !pkcs1_reader.at_end() {
            return None;
        }
        sequence.to_vec()
    } else {
        body.to_vec()
    };
    let mut key_reader = DerReader::new(&inner);
    let modulus = key_reader.read_tlv(0x02)?.to_vec();
    let exponent = key_reader.read_tlv(0x02)?.to_vec();
    if !key_reader.at_end() || modulus.is_empty() || exponent.is_empty() {
        return None;
    }
    Some((modulus, exponent))
}

/// Bit length of a positive DER INTEGER content: leading zero bytes do
/// not count. A set sign bit in the very first content byte means a
/// negative value (which a modulus never is) and is refused; a leading
/// zero byte followed by a byte >= 0x80 is the normal positive encoding
/// of a number whose top bit is set.
fn integer_bits(content: &[u8]) -> Option<usize> {
    if matches!(content.first(), Some(byte) if *byte >= 0x80) {
        return None;
    }
    let first_significant = content.iter().position(|byte| *byte != 0)?;
    let byte = *content.get(first_significant)?;
    let trailing = content.len() - first_significant - 1;
    Some(trailing * 8 + (8 - byte.leading_zeros() as usize))
}

/// Parse and validate an RSA public key, enforcing the 1024..=4096-bit
/// window this verifier accepts. Returns the key and its modulus size
/// in bits.
pub fn parse_rsa_public_key(der: &[u8]) -> Result<(PublicKey, u32), RsaKeyError> {
    let (modulus, exponent) = rsa_components(der).ok_or(RsaKeyError::Malformed)?;
    let bits = integer_bits(&modulus).ok_or(RsaKeyError::Malformed)?;
    if !(MIN_RSA_BITS..=MAX_RSA_BITS).contains(&bits) {
        return Err(RsaKeyError::Weak);
    }
    let modulus_bits = u32::try_from(modulus.len())
        .ok()
        .and_then(|len| len.checked_mul(8))
        .ok_or(RsaKeyError::Malformed)?;
    let exponent_bits = u32::try_from(exponent.len())
        .ok()
        .and_then(|len| len.checked_mul(8))
        .ok_or(RsaKeyError::Malformed)?;
    let n = rsa::BoxedUint::from_be_slice(&modulus, modulus_bits)
        .map_err(|_| RsaKeyError::Malformed)?;
    let e = rsa::BoxedUint::from_be_slice(&exponent, exponent_bits)
        .map_err(|_| RsaKeyError::Malformed)?;
    let public_key = PublicKey::new_with_size_limits(n, e, MIN_RSA_BITS..=MAX_RSA_BITS)
        .map_err(|_| RsaKeyError::Malformed)?;
    Ok((public_key, bits as u32))
}

/// Verify an RSASSA-PKCS1-v1_5 SHA-256 signature (`rsa-sha256`).
pub fn verify_rsa_sha256(public_key: &PublicKey, data: &[u8], signature: &[u8]) -> bool {
    let Ok(rsa_signature) = RsaSignature::try_from(signature) else {
        return false;
    };
    let verifying_key = RsaVerifyingKey::<Sha256>::new(public_key.clone());
    verifying_key.verify(data, &rsa_signature).is_ok()
}

/// Validate selector syntax for building the `_domainkey` query name:
/// LDH labels, with underscore also allowed (selectors in the wild use
/// it). The assembled name is additionally validated as a `DnsName` by
/// the caller.
pub fn is_valid_selector(selector: &str) -> bool {
    !selector.is_empty()
        && selector.len() <= 253
        && selector.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
        })
}
