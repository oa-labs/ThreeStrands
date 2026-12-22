//! In-house RFC 6376 DKIM verification with DKIM-aligned DMARC
//! (Stage 2b of Mail Verification Phase 1A).
//!
//! The verifier works on the exact raw RFC 5322 bytes: the body hash is
//! checked before any DNS query is issued, so a tampered message causes
//! no network traffic. Only `rsa-sha256` (1024..=4096-bit keys) and
//! `ed25519-sha256` can pass; SHA-1 and undersized RSA keys are `Weak`,
//! `l=`-truncated bodies are `Partial`, and `x=`-expired signatures are
//! `Expired` — the last three are neutral, never warnings. There is no
//! persistence or UI here; Stage 2c persists these verdicts.
//!
//! Alignment deliberately uses no Public Suffix List: a passing
//! signature aligns when the single `From:` domain equals `d=` or is a
//! subdomain of it (see [`parse::is_domain_or_subdomain`]). DMARC
//! policy discovery walks up the domain tree (at most 8 `_dmarc`
//! queries, honoring `adkim=s` strict mode).
//!
//! Privacy: nothing here logs addresses, domains, selectors, or header
//! contents.

mod canon;
mod key;
mod parse;

use std::time::SystemTime;

use ed25519_dalek::{Signature as EdSignature, Verifier, VerifyingKey};
use sha2::{Digest, Sha256};

use crate::dns::{DnsName, TxtAnswer, TxtResolver};

use canon::{canonicalize_body, signed_headers_data, CanonKind};
use key::{
    decode_base64, is_valid_selector, parse_rsa_public_key, select_key_record, verify_rsa_sha256,
    KeyRecordOutcome, RsaKeyError,
};
use parse::{
    is_domain_or_subdomain, is_valid_domain, parse_message, parse_tag_list, remove_wsp, HeaderField,
};

#[cfg(test)]
mod tests;

/// At most this many DKIM-Signature headers are evaluated per message
/// (the topmost ones); any beyond the cap are ignored.
pub const MAX_DKIM_SIGNATURES: usize = 5;
/// At most this many `_dmarc` queries the DMARC tree walk issues.
pub const MAX_DMARC_QUERIES: usize = 8;

/// Accepted RSA modulus window in bits (RFC 8301 still ships 1024-bit
/// keys; this differs from S/MIME's 2048 floor on purpose).
pub const MIN_RSA_BITS: usize = 1024;
pub const MAX_RSA_BITS: usize = 4096;

/// The two signature algorithms that can pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SigningAlgorithm {
    RsaSha256,
    Ed25519Sha256,
}

/// Details recorded for a signature that passed cryptographic
/// verification.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PassDetails {
    /// The `d=` signing domain, lowercased.
    pub domain: String,
    /// The `s=` selector as it appeared in the signature.
    pub selector: String,
    pub algorithm: SigningAlgorithm,
    /// RSA modulus bits; `None` for Ed25519.
    pub key_bits: Option<u32>,
    /// `h=` covers `List-Unsubscribe`.
    pub covers_list_unsubscribe: bool,
    /// `h=` covers `List-Unsubscribe-Post`.
    pub covers_list_unsubscribe_post: bool,
}

impl PassDetails {
    /// Whether this signature covers both unsubscribe headers, the
    /// RFC 8058 one-click precondition.
    pub fn covers_unsubscribe_one_click(&self) -> bool {
        self.covers_list_unsubscribe && self.covers_list_unsubscribe_post
    }
}

/// Per-signature verification result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SignatureOutcome {
    /// Cryptographic pass (body hash and signature verified).
    Pass(PassDetails),
    /// The `bh=` hash did not match the canonicalized body.
    BodyHashMismatch,
    /// The `b=` signature did not verify against the published key.
    BadSignature,
    /// `rsa-sha1`, or an RSA key outside 1024..=4096 bits. Never a pass.
    Weak,
    /// `l=` truncated the signed body: more body exists than was signed.
    /// The payload is the `l=` value. Neutral, not a pass.
    Partial(u64),
    /// `x=` is in the past relative to verification time. Neutral.
    Expired,
    /// No key record at `<s>._domainkey.<d>`. Neutral.
    KeyMissing,
    /// The key record's `p=` is empty. Neutral.
    KeyRevoked,
    /// More than one key record at the selector name. Neutral.
    KeyAmbiguous,
    /// DNS failed (timeout/unavailable/unsupported). Neutral and
    /// retryable: callers must not persist this as a final verdict.
    Unavailable,
    /// The signature or key record was malformed.
    Malformed,
}

/// Whether the DMARC lookup produced a policy that this message's
/// aligned DKIM pass satisfies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DmarcOutcome {
    Pass,
    NoPolicy,
    /// A DNS error stopped the `_dmarc` tree walk, so whether the domain
    /// publishes a policy (and its `adkim` mode) is unknown. Transient:
    /// callers must not persist this as a final verdict.
    Unavailable,
}

/// A DMARC `p=`/`sp=` value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DmarcPolicyKind {
    None,
    Quarantine,
    Reject,
}

/// The DMARC policy record found by the tree walk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DmarcPolicy {
    /// Domain whose `_dmarc` name held the record (the From domain or
    /// an ancestor of it).
    pub domain: String,
    pub policy: DmarcPolicyKind,
    pub sp: Option<DmarcPolicyKind>,
    /// `adkim=s`: alignment requires the From domain to equal `d=`.
    pub adkim_strict: bool,
}

/// Why a message with no passing signature and no cryptographic
/// failure is neutral. `Unavailable` dominates when several apply, so
/// a retryable verdict is never masked by a final-looking reason.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NeutralReason {
    NoSignature,
    Unavailable,
    KeyMissing,
    KeyRevoked,
    KeyAmbiguous,
    Weak,
    Partial,
    Expired,
    Malformed,
}

/// The overall verdict for a message, in priority order: aligned pass,
/// unaligned pass, cryptographic failure, neutral.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VerificationSummary {
    /// A passing signature aligns with the From domain. `dmarc` is
    /// `Pass` only when a DMARC policy was found and the alignment
    /// satisfies its `adkim` mode; otherwise `NoPolicy`. Note the
    /// `adkim=s` case with only a subdomain pass lands in
    /// `UnalignedPass`, not here.
    AlignedPass {
        dmarc: DmarcOutcome,
        signer_domains: Vec<String>,
    },
    /// A signature passed but no alignment with the From domain holds
    /// (third-party signer, child/sibling domain, strict-DMARC
    /// subdomain pass, or no usable From domain). Neutral "partly
    /// verified" — not a DMARC failure, since SPF is unknowable
    /// client-side.
    UnalignedPass { signer_domains: Vec<String> },
    /// A body hash mismatch or bad signature with no pass. Warning.
    CryptoFailure,
    /// Nothing conclusive. See [`NeutralReason`].
    Neutral { reason: NeutralReason },
}

/// The full verification result for one message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerificationOutcome {
    /// One outcome per evaluated DKIM-Signature header, in message
    /// order (topmost first), capped at [`MAX_DKIM_SIGNATURES`].
    pub signatures: Vec<SignatureOutcome>,
    pub summary: VerificationSummary,
    /// Domain of the single From mailbox, when exactly one exists.
    pub from_domain: Option<String>,
    /// The DMARC policy found by the tree walk, when a lookup was made
    /// (a passing signature with a loose alignment) and a record
    /// parsed. A malformed record or DNS error yields `None`.
    pub dmarc_policy: Option<DmarcPolicy>,
    /// Some passing signature covers both `List-Unsubscribe` and
    /// `List-Unsubscribe-Post` (RFC 8058).
    pub unsubscribe_one_click_covered: bool,
    /// The `d=` of the (first) passing signature proving
    /// [`Self::unsubscribe_one_click_covered`], so the caller can
    /// decide whether to also require alignment. `None` when not
    /// covered.
    pub unsubscribe_signing_domain: Option<String>,
}

/// A DKIM-Signature header that survived tag-list parsing. The
/// `Err(SignatureOutcome)` from [`parse_signature`] is always `Weak`
/// or `Malformed` — everything later needs the body hash or DNS.
#[derive(Clone, Debug)]
struct ParsedSignature {
    algorithm: SigningAlgorithm,
    header_canon: CanonKind,
    body_canon: CanonKind,
    domain: String,
    selector: String,
    identity_domain: String,
    signed_headers: Vec<String>,
    body_hash: Vec<u8>,
    signature: Vec<u8>,
    body_length: Option<u64>,
    expires: Option<u64>,
}

fn clean_token(value: &str) -> String {
    remove_wsp(value).to_ascii_lowercase()
}

fn clean_domain(value: &str) -> Option<String> {
    let mut domain = clean_token(value);
    if let Some(stripped) = domain.strip_suffix('.') {
        domain = stripped.to_string();
    }
    if is_valid_domain(&domain) {
        Some(domain)
    } else {
        None
    }
}

fn parse_u64_tag(value: &str) -> Option<u64> {
    let cleaned = remove_wsp(value);
    if cleaned.is_empty() || !cleaned.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    cleaned.parse::<u64>().ok()
}

fn parse_signature(field: &HeaderField) -> Result<ParsedSignature, SignatureOutcome> {
    let malformed = SignatureOutcome::Malformed;
    let Some(tag_list) = parse_tag_list(&field.value) else {
        return Err(malformed);
    };
    let tags = &tag_list.tags;
    // v=1 is required and must be the first tag.
    if tag_list.order.first().map(String::as_str) != Some("v")
        || tags.get("v").map(|value| remove_wsp(value)) != Some("1".to_string())
    {
        return Err(malformed);
    }
    let algorithm = match tags.get("a").map(|value| clean_token(value)) {
        Some(value) if value == "rsa-sha256" => SigningAlgorithm::RsaSha256,
        Some(value) if value == "ed25519-sha256" => SigningAlgorithm::Ed25519Sha256,
        // RFC 8301 obsoletes SHA-1 DKIM signatures: never a pass.
        Some(value) if value == "rsa-sha1" => return Err(SignatureOutcome::Weak),
        _ => return Err(malformed),
    };
    let (header_canon, body_canon) = match tags.get("c") {
        None => (CanonKind::Simple, CanonKind::Simple),
        Some(value) => {
            let cleaned = clean_token(value);
            let mut parts = cleaned.split('/');
            let header_part = parts.next().unwrap_or_default();
            let body_part = parts.next();
            let extra = parts.next();
            let parse_kind = |part: &str| match part {
                "simple" => Some(CanonKind::Simple),
                "relaxed" => Some(CanonKind::Relaxed),
                _ => None,
            };
            let Some(header_kind) = parse_kind(header_part) else {
                return Err(malformed);
            };
            let body_kind = match body_part {
                None => CanonKind::Simple,
                Some(part) => {
                    let Some(kind) = parse_kind(part) else {
                        return Err(malformed);
                    };
                    kind
                }
            };
            if extra.is_some() {
                return Err(malformed);
            }
            (header_kind, body_kind)
        }
    };
    if let Some(query) = tags.get("q") {
        if clean_token(query) != "dns/txt" {
            return Err(malformed);
        }
    }
    let Some(domain) = tags.get("d").and_then(|value| clean_domain(value)) else {
        return Err(malformed);
    };
    let Some(selector_raw) = tags.get("s") else {
        return Err(malformed);
    };
    let selector = remove_wsp(selector_raw);
    if !is_valid_selector(&selector) {
        return Err(malformed);
    }
    let identity_domain = match tags.get("i") {
        None => domain.clone(),
        Some(value) => {
            let cleaned = clean_token(value);
            let domain_part = match cleaned.rsplit_once('@') {
                // RFC 6376 3.5: i= is `[ Local-part ] "@" domain-name`; an
                // empty local part (i=@example.com) is common and valid.
                Some((_local, dom)) => dom.to_string(),
                None => cleaned.clone(),
            };
            let Some(identity) = clean_domain(&domain_part) else {
                return Err(malformed);
            };
            if !is_domain_or_subdomain(&identity, &domain) {
                return Err(malformed);
            }
            identity
        }
    };
    let Some(headers_value) = tags.get("h") else {
        return Err(malformed);
    };
    let mut signed_headers: Vec<String> = Vec::new();
    for entry in headers_value.split(':') {
        // h= may be folded across lines (FWS around the colons).
        let name = entry
            .trim_matches(|c: char| matches!(c, ' ' | '\t' | '\r' | '\n'))
            .to_ascii_lowercase();
        if name.is_empty() {
            continue;
        }
        if !name.bytes().all(|byte| (33..=126).contains(&byte)) {
            return Err(malformed);
        }
        signed_headers.push(name);
    }
    if !signed_headers.iter().any(|name| name == "from") {
        return Err(malformed);
    }
    let Some(body_hash) = tags
        .get("bh")
        .and_then(|value| decode_base64(&remove_wsp(value)))
    else {
        return Err(malformed);
    };
    if body_hash.len() != 32 {
        return Err(malformed);
    }
    let Some(signature) = tags
        .get("b")
        .and_then(|value| decode_base64(&remove_wsp(value)))
    else {
        return Err(malformed);
    };
    if signature.is_empty() || signature.len() > 1024 {
        return Err(malformed);
    }
    let body_length = match tags.get("l") {
        None => None,
        Some(value) => match parse_u64_tag(value) {
            Some(length) => Some(length),
            None => return Err(malformed),
        },
    };
    let created = match tags.get("t") {
        None => None,
        Some(value) => match parse_u64_tag(value) {
            Some(time) => Some(time),
            None => return Err(malformed),
        },
    };
    let expires = match tags.get("x") {
        None => None,
        Some(value) => match parse_u64_tag(value) {
            Some(time) => Some(time),
            None => return Err(malformed),
        },
    };
    if let (Some(created_at), Some(expires_at)) = (created, expires) {
        if expires_at < created_at {
            return Err(malformed);
        }
    }
    Ok(ParsedSignature {
        algorithm,
        header_canon,
        body_canon,
        domain,
        selector,
        identity_domain,
        signed_headers,
        body_hash,
        signature,
        body_length,
        expires,
    })
}

/// Evaluate one DKIM-Signature header. Order matters and is
/// deliberate: tag parsing, then the body hash (local, no DNS), then
/// the neutral `l=`/`x=` classifications (still no DNS), then exactly
/// one key DNS query, then header signature verification.
async fn evaluate_signature(
    headers: &[HeaderField],
    body: &[u8],
    signature_index: usize,
    now_secs: u64,
    resolver: &dyn TxtResolver,
) -> SignatureOutcome {
    let Some(field) = headers.get(signature_index) else {
        return SignatureOutcome::Malformed;
    };
    if field.raw.len() > parse::MAX_DKIM_HEADER_BYTES {
        return SignatureOutcome::Malformed;
    }
    let signature = match parse_signature(field) {
        Ok(parsed) => parsed,
        Err(outcome) => return outcome,
    };

    let canon_body = canonicalize_body(body, signature.body_canon);
    let effective_len = match signature.body_length {
        Some(length) if length < canon_body.len() as u64 => length as usize,
        _ => canon_body.len(),
    };
    let effective_body = canon_body
        .get(..effective_len)
        .unwrap_or(canon_body.as_slice());
    let computed_hash = Sha256::digest(effective_body);
    if computed_hash.as_slice() != signature.body_hash.as_slice() {
        return SignatureOutcome::BodyHashMismatch;
    }
    if let Some(length) = signature.body_length {
        if length < canon_body.len() as u64 {
            return SignatureOutcome::Partial(length);
        }
    }
    if let Some(expires) = signature.expires {
        if expires < now_secs {
            return SignatureOutcome::Expired;
        }
    }

    let query_name = format!("{}._domainkey.{}", signature.selector, signature.domain);
    let Ok(dns_name) = DnsName::parse(&query_name) else {
        return SignatureOutcome::Malformed;
    };
    let answer = match resolver.lookup_txt(&dns_name).await {
        Ok(answer) => answer,
        Err(_) => return SignatureOutcome::Unavailable,
    };
    let record_bytes: Vec<Vec<u8>> = match answer {
        TxtAnswer::Found { records, .. } => {
            records.iter().map(|record| record.concatenated()).collect()
        }
        TxtAnswer::NoRecords { .. } => return SignatureOutcome::KeyMissing,
    };
    let parsed_key = match select_key_record(&record_bytes) {
        KeyRecordOutcome::Ready(key) => key,
        KeyRecordOutcome::Revoked => return SignatureOutcome::KeyRevoked,
        KeyRecordOutcome::Ambiguous => return SignatureOutcome::KeyAmbiguous,
        KeyRecordOutcome::Missing => return SignatureOutcome::KeyMissing,
        KeyRecordOutcome::Malformed => return SignatureOutcome::Malformed,
    };
    if !parsed_key.allows_sha256 || !parsed_key.service_allows_email {
        return SignatureOutcome::Malformed;
    }
    if parsed_key.require_exact_identity && signature.identity_domain != signature.domain {
        return SignatureOutcome::Malformed;
    }

    let data = signed_headers_data(
        headers,
        signature_index,
        &signature.signed_headers,
        signature.header_canon,
    );
    let covers_unsubscribe = signature
        .signed_headers
        .iter()
        .any(|name| name == "list-unsubscribe");
    let covers_unsubscribe_post = signature
        .signed_headers
        .iter()
        .any(|name| name == "list-unsubscribe-post");

    match signature.algorithm {
        SigningAlgorithm::RsaSha256 => {
            if parsed_key.key_type != "rsa" {
                return SignatureOutcome::Malformed;
            }
            let (public_key, key_bits) = match parse_rsa_public_key(&parsed_key.public_key) {
                Ok(parsed) => parsed,
                Err(RsaKeyError::Weak) => return SignatureOutcome::Weak,
                Err(RsaKeyError::Malformed) => return SignatureOutcome::Malformed,
            };
            if !verify_rsa_sha256(&public_key, &data, &signature.signature) {
                return SignatureOutcome::BadSignature;
            }
            SignatureOutcome::Pass(PassDetails {
                domain: signature.domain,
                selector: signature.selector,
                algorithm: signature.algorithm,
                key_bits: Some(key_bits),
                covers_list_unsubscribe: covers_unsubscribe,
                covers_list_unsubscribe_post: covers_unsubscribe_post,
            })
        }
        SigningAlgorithm::Ed25519Sha256 => {
            if parsed_key.key_type != "ed25519" {
                return SignatureOutcome::Malformed;
            }
            let Ok(key_bytes) = <[u8; 32]>::try_from(parsed_key.public_key.as_slice()) else {
                return SignatureOutcome::Malformed;
            };
            let Ok(verifying_key) = VerifyingKey::from_bytes(&key_bytes) else {
                return SignatureOutcome::Malformed;
            };
            let Ok(sig_bytes) = <[u8; 64]>::try_from(signature.signature.as_slice()) else {
                return SignatureOutcome::BadSignature;
            };
            let ed_signature = EdSignature::from_bytes(&sig_bytes);
            // RFC 8463 section 3: ed25519-sha256 signs the SHA-256 hash of
            // the canonicalized header data with PureEdDSA, not the data.
            let header_hash = Sha256::digest(&data);
            if verifying_key
                .verify(header_hash.as_slice(), &ed_signature)
                .is_err()
            {
                return SignatureOutcome::BadSignature;
            }
            SignatureOutcome::Pass(PassDetails {
                domain: signature.domain,
                selector: signature.selector,
                algorithm: signature.algorithm,
                key_bits: None,
                covers_list_unsubscribe: covers_unsubscribe,
                covers_list_unsubscribe_post: covers_unsubscribe_post,
            })
        }
    }
}

fn dmarc_kind(value: &str) -> Option<DmarcPolicyKind> {
    match value {
        "none" => Some(DmarcPolicyKind::None),
        "quarantine" => Some(DmarcPolicyKind::Quarantine),
        "reject" => Some(DmarcPolicyKind::Reject),
        _ => None,
    }
}

fn starts_with_dmarc1(bytes: &[u8]) -> bool {
    let start = bytes
        .iter()
        .position(|byte| *byte != b' ' && *byte != b'\t')
        .unwrap_or(bytes.len());
    let trimmed = bytes.get(start..).unwrap_or(&[]);
    trimmed.starts_with(b"v=DMARC1")
        && matches!(trimmed.get(8), None | Some(b';') | Some(b' ') | Some(b'\t'))
}

fn parse_dmarc_record(bytes: &[u8], domain: &str) -> Option<DmarcPolicy> {
    let text = std::str::from_utf8(bytes).ok()?;
    let mut policy: Option<DmarcPolicyKind> = None;
    let mut sp: Option<DmarcPolicyKind> = None;
    let mut adkim_strict = false;
    let mut seen_policy = false;
    let mut seen_sp = false;
    let mut seen_adkim = false;
    for segment in text.split(';') {
        let segment = segment.trim_matches(|c: char| c == ' ' || c == '\t');
        if segment.is_empty() {
            continue;
        }
        let (name, value) = segment.split_once('=')?;
        let name = name
            .trim_matches(|c: char| c == ' ' || c == '\t')
            .to_ascii_lowercase();
        let value = value
            .trim_matches(|c: char| c == ' ' || c == '\t')
            .to_ascii_lowercase();
        match name.as_str() {
            "p" => {
                if seen_policy {
                    return None;
                }
                seen_policy = true;
                policy = Some(dmarc_kind(&value)?);
            }
            "sp" => {
                if seen_sp {
                    return None;
                }
                seen_sp = true;
                sp = Some(dmarc_kind(&value)?);
            }
            "adkim" => {
                if seen_adkim {
                    return None;
                }
                seen_adkim = true;
                match value.as_str() {
                    "r" => adkim_strict = false,
                    "s" => adkim_strict = true,
                    _ => return None,
                }
            }
            _ => {}
        }
    }
    Some(DmarcPolicy {
        domain: domain.to_string(),
        policy: policy?,
        sp,
        adkim_strict,
    })
}

/// DMARC policy discovery by DNS tree walk: query `_dmarc.<From
/// domain>`, then strip the leftmost label and retry, stopping before
/// a single-label name and after [`MAX_DMARC_QUERIES`] queries. The
/// first record beginning `v=DMARC1` wins; a malformed such record
/// means no policy (the walk stops), as does any DNS error.
/// `Err(())` when a DNS error interrupted the walk (unknown, retryable),
/// `Ok(None)` when no name on the walk publishes a DMARC record.
async fn lookup_dmarc_policy(
    from_domain: &str,
    resolver: &dyn TxtResolver,
) -> Result<Option<DmarcPolicy>, ()> {
    let labels: Vec<&str> = from_domain.split('.').collect();
    let mut queries = 0usize;
    for start in 0..labels.len() {
        if queries >= MAX_DMARC_QUERIES {
            break;
        }
        if start > 0 && labels.len() - start < 2 {
            break;
        }
        let Some(rest) = labels.get(start..) else {
            return Ok(None);
        };
        let domain = rest.join(".");
        let query_name = format!("_dmarc.{domain}");
        let Ok(dns_name) = DnsName::parse(&query_name) else {
            continue;
        };
        queries += 1;
        let answer = match resolver.lookup_txt(&dns_name).await {
            Ok(answer) => answer,
            Err(_) => return Err(()),
        };
        let records = match answer {
            TxtAnswer::Found { records, .. } => records,
            TxtAnswer::NoRecords { .. } => continue,
        };
        for record in &records {
            let bytes = record.concatenated();
            if starts_with_dmarc1(&bytes) {
                return Ok(parse_dmarc_record(&bytes, &domain));
            }
        }
    }
    Ok(None)
}

fn neutral_reason(signatures: &[SignatureOutcome], malformed_headers: bool) -> NeutralReason {
    if signatures.is_empty() {
        return if malformed_headers {
            NeutralReason::Malformed
        } else {
            NeutralReason::NoSignature
        };
    }
    // Unavailable dominates: it is the only retryable reason, and a
    // caller deciding whether to persist a verdict must see it.
    let has = |probe: &dyn Fn(&SignatureOutcome) -> bool| signatures.iter().any(probe);
    if has(&|outcome| matches!(outcome, SignatureOutcome::Unavailable)) {
        return NeutralReason::Unavailable;
    }
    if has(&|outcome| matches!(outcome, SignatureOutcome::KeyMissing)) {
        return NeutralReason::KeyMissing;
    }
    if has(&|outcome| matches!(outcome, SignatureOutcome::KeyRevoked)) {
        return NeutralReason::KeyRevoked;
    }
    if has(&|outcome| matches!(outcome, SignatureOutcome::KeyAmbiguous)) {
        return NeutralReason::KeyAmbiguous;
    }
    if has(&|outcome| matches!(outcome, SignatureOutcome::Weak)) {
        return NeutralReason::Weak;
    }
    if has(&|outcome| matches!(outcome, SignatureOutcome::Partial(_))) {
        return NeutralReason::Partial;
    }
    if has(&|outcome| matches!(outcome, SignatureOutcome::Expired)) {
        return NeutralReason::Expired;
    }
    NeutralReason::Malformed
}

/// Whether `from_domain` aligns with a signer domain under the loose
/// rule: equal to it, or a subdomain of it.
fn aligns_loosely(from_domain: &str, signer_domain: &str) -> bool {
    is_domain_or_subdomain(from_domain, signer_domain)
}

/// The `d=` signing domain of one DKIM-Signature header, read
/// leniently (tag list plus domain cleaning only): the privacy gate
/// asks which domains verification *would* query before paying for
/// strict parsing, and strict parsing still happens inside
/// [`evaluate_signature`] before any DNS query. `None` when the
/// header carries no usable `d=`.
fn signature_domain(field: &HeaderField) -> Option<String> {
    let tag_list = parse_tag_list(&field.value)?;
    let raw = tag_list.tags.get("d")?;
    clean_domain(raw)
}

fn header_signature_domain(headers: &[HeaderField], index: usize) -> Option<String> {
    signature_domain(headers.get(index)?)
}

/// Whether `raw` carries at least one DKIM signature whose `d=`
/// aligns loosely with the single From domain. Automatic
/// verification in the "people you know" mode runs only then, so a
/// spoofed known address cannot direct a DNS lookup at an unrelated
/// domain.
pub(crate) fn has_aligned_signature(raw: &[u8]) -> bool {
    let parsed = parse_message(raw);
    let Some(from_domain) = parse::from_domain(&parsed.headers) else {
        return false;
    };
    parsed
        .headers
        .iter()
        .enumerate()
        .filter(|(_, field)| field.name_lower == "dkim-signature")
        .take(MAX_DKIM_SIGNATURES)
        .any(|(index, _)| {
            header_signature_domain(&parsed.headers, index)
                .is_some_and(|domain| aligns_loosely(&from_domain, &domain))
        })
}

/// Verify all DKIM signatures on a message and summarize the outcome.
///
/// `raw` is the exact RFC 5322 byte string; bare-LF line endings are
/// upgraded to CRLF for canonicalization only. `now` is the
/// verification time used for `x=` expiry. `resolver` answers the
/// `<selector>._domainkey.<d>` and `_dmarc` TXT lookups; it is never
/// queried for a signature whose body hash fails, whose `l=` truncates
/// the body, which is expired, or which is weak/malformed, and the
/// DMARC walk runs only when a passing signature loosely aligns with
/// the From domain.
pub async fn verify_dkim(
    raw: &[u8],
    now: SystemTime,
    resolver: &dyn TxtResolver,
) -> VerificationOutcome {
    verify_dkim_inner(raw, now, resolver, false).await
}

/// Like [`verify_dkim`], but signatures whose `d=` does not align
/// loosely with the From domain are not evaluated at all: no DNS
/// query is issued for them and they contribute no outcome. This is
/// the automatic check for the "people you know" privacy mode, where
/// an aligned signature from a known sender is the only one worth
/// querying. Callers gate on [`has_aligned_signature`] first, so an
/// all-unaligned message never reaches here; if it does, the result
/// reads as no signature rather than a pass or failure.
pub(crate) async fn verify_dkim_aligned_only(
    raw: &[u8],
    now: SystemTime,
    resolver: &dyn TxtResolver,
) -> VerificationOutcome {
    verify_dkim_inner(raw, now, resolver, true).await
}

async fn verify_dkim_inner(
    raw: &[u8],
    now: SystemTime,
    resolver: &dyn TxtResolver,
    aligned_only: bool,
) -> VerificationOutcome {
    let parsed = parse_message(raw);
    let from_domain = parse::from_domain(&parsed.headers);
    let now_secs = now
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);

    let signature_indices: Vec<usize> = parsed
        .headers
        .iter()
        .enumerate()
        .filter(|(_, field)| field.name_lower == "dkim-signature")
        .map(|(index, _)| index)
        .take(MAX_DKIM_SIGNATURES)
        .collect();

    if signature_indices.is_empty() {
        let reason = neutral_reason(&[], parsed.malformed);
        return VerificationOutcome {
            signatures: Vec::new(),
            summary: VerificationSummary::Neutral { reason },
            from_domain,
            dmarc_policy: None,
            unsubscribe_one_click_covered: false,
            unsubscribe_signing_domain: None,
        };
    }

    let mut signatures: Vec<SignatureOutcome> = Vec::with_capacity(signature_indices.len());
    if parsed.malformed {
        signatures.extend(
            signature_indices
                .iter()
                .map(|_| SignatureOutcome::Malformed),
        );
    } else {
        for &index in &signature_indices {
            if aligned_only {
                // Skip before evaluation (and therefore before any
                // DNS query) unless this signature's domain aligns
                // with the From domain.
                let aligned = from_domain.as_ref().is_some_and(|from| {
                    header_signature_domain(&parsed.headers, index)
                        .is_some_and(|domain| aligns_loosely(from, &domain))
                });
                if !aligned {
                    continue;
                }
            }
            let outcome =
                evaluate_signature(&parsed.headers, &parsed.body, index, now_secs, resolver).await;
            signatures.push(outcome);
        }
    }

    let passes: Vec<&PassDetails> = signatures
        .iter()
        .filter_map(|outcome| match outcome {
            SignatureOutcome::Pass(details) => Some(details),
            _ => None,
        })
        .collect();
    let mut signer_domains: Vec<String> = Vec::new();
    for pass in &passes {
        if !signer_domains.contains(&pass.domain) {
            signer_domains.push(pass.domain.clone());
        }
    }
    let covering = passes
        .iter()
        .find(|pass| pass.covers_unsubscribe_one_click());
    let unsubscribe_one_click_covered = covering.is_some();
    let unsubscribe_signing_domain = covering.map(|pass| pass.domain.clone());

    let (summary, dmarc_policy) = if passes.is_empty() {
        let crypto_failure = signatures.iter().any(|outcome| {
            matches!(
                outcome,
                SignatureOutcome::BodyHashMismatch | SignatureOutcome::BadSignature
            )
        });
        let summary = if crypto_failure {
            VerificationSummary::CryptoFailure
        } else {
            VerificationSummary::Neutral {
                reason: neutral_reason(&signatures, parsed.malformed),
            }
        };
        (summary, None)
    } else {
        let exact_align = from_domain
            .as_ref()
            .is_some_and(|from| passes.iter().any(|pass| from == &pass.domain));
        let loose_align = from_domain
            .as_ref()
            .is_some_and(|from| passes.iter().any(|pass| aligns_loosely(from, &pass.domain)));
        let mut policy: Option<DmarcPolicy> = None;
        let mut dmarc_unavailable = false;
        if loose_align {
            if let Some(from) = from_domain.as_ref() {
                match lookup_dmarc_policy(from, resolver).await {
                    Ok(found) => policy = found,
                    Err(()) => dmarc_unavailable = true,
                }
            }
        }
        let dmarc_pass = policy.as_ref().is_some_and(|found| {
            if found.adkim_strict {
                exact_align
            } else {
                loose_align
            }
        });
        let summary = if dmarc_pass {
            VerificationSummary::AlignedPass {
                dmarc: DmarcOutcome::Pass,
                signer_domains: signer_domains.clone(),
            }
        } else if loose_align && dmarc_unavailable {
            VerificationSummary::AlignedPass {
                dmarc: DmarcOutcome::Unavailable,
                signer_domains: signer_domains.clone(),
            }
        } else if loose_align && policy.is_none() {
            VerificationSummary::AlignedPass {
                dmarc: DmarcOutcome::NoPolicy,
                signer_domains: signer_domains.clone(),
            }
        } else {
            VerificationSummary::UnalignedPass { signer_domains }
        };
        (summary, policy)
    };

    VerificationOutcome {
        signatures,
        summary,
        from_domain,
        dmarc_policy,
        unsubscribe_one_click_covered,
        unsubscribe_signing_domain,
    }
}
