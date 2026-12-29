//! Unit tests driven by a mock DNS resolver and a small in-test
//! signer. The signer shares the production canonicalization code, so
//! the RFC 6376 Section 3.4.5 canonicalization vectors and the
//! Appendix A end-to-end vector below carry the independent
//! correctness weight.

use super::*;
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use ed25519_dalek::{Signer, SigningKey};
use rsa::pkcs1::EncodeRsaPublicKey;
use rsa::pkcs1v15::SigningKey as RsaSigningKey;
use rsa::pkcs8::spki::EncodePublicKey;
use rsa::sha2::Sha256 as RsaSha256;
use std::sync::OnceLock;
use std::time::Duration;
use threestrands_dns::{DnsError, DnsName, MockResolver, TxtAnswer, TxtRecord};

const NOW_SECS: u64 = 1_800_000_000;

fn now() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(NOW_SECS)
}

fn dns_name(s: &str) -> DnsName {
    DnsName::parse(s).expect("valid test DNS name")
}

fn txt_answer(records: Vec<Vec<u8>>) -> TxtAnswer {
    TxtAnswer::Found {
        records: records
            .into_iter()
            .map(|bytes| TxtRecord {
                strings: vec![bytes],
            })
            .collect(),
        ttl: Duration::from_secs(300),
    }
}

fn no_records() -> TxtAnswer {
    TxtAnswer::NoRecords {
        ttl: Duration::from_secs(300),
    }
}

fn script_key(resolver: &MockResolver, selector: &str, domain: &str, record: &str) {
    let name = dns_name(&format!("{selector}._domainkey.{domain}"));
    resolver.answer(&name, txt_answer(vec![record.as_bytes().to_vec()]));
}

fn script_dmarc(resolver: &MockResolver, domain: &str, record: &str) {
    let name = dns_name(&format!("_dmarc.{domain}"));
    resolver.answer(&name, txt_answer(vec![record.as_bytes().to_vec()]));
}

fn script_no_dmarc(resolver: &MockResolver, domain: &str) {
    let name = dns_name(&format!("_dmarc.{domain}"));
    resolver.answer(&name, no_records());
}

fn ed_key(seed: u8) -> SigningKey {
    SigningKey::from_bytes(&[seed; 32])
}

fn ed_key_record(key: &SigningKey) -> String {
    format!(
        "v=DKIM1; k=ed25519; p={}",
        B64.encode(key.verifying_key().to_bytes())
    )
}

fn rsa2048_key() -> &'static RsaSigningKey<RsaSha256> {
    use rand::SeedableRng;
    static KEY: OnceLock<RsaSigningKey<RsaSha256>> = OnceLock::new();
    KEY.get_or_init(|| {
        let mut rng = rand::rngs::StdRng::seed_from_u64(0xd5_2048_2048_2048);
        RsaSigningKey::random(&mut rng, 2048).expect("generate RSA-2048 test key")
    })
}

fn rsa1024_key() -> &'static RsaSigningKey<RsaSha256> {
    use rand::SeedableRng;
    static KEY: OnceLock<RsaSigningKey<RsaSha256>> = OnceLock::new();
    KEY.get_or_init(|| {
        let mut rng = rand::rngs::StdRng::seed_from_u64(0xd5_1024_1024_1024);
        RsaSigningKey::random(&mut rng, 1024).expect("generate RSA-1024 test key")
    })
}

fn rsa_public_key(key: &RsaSigningKey<RsaSha256>) -> rsa::PublicKey {
    rsa::PublicKey::from(key.as_ref())
}

fn rsa_spki_record(key: &RsaSigningKey<RsaSha256>) -> String {
    let der = rsa_public_key(key)
        .to_public_key_der()
        .expect("encode SPKI test key");
    format!("v=DKIM1; k=rsa; p={}", B64.encode(der.as_bytes()))
}

fn rsa_pkcs1_record(key: &RsaSigningKey<RsaSha256>) -> String {
    let der = rsa_public_key(key)
        .to_pkcs1_der()
        .expect("encode PKCS#1 test key");
    format!("v=DKIM1; p={}", B64.encode(der.as_bytes()))
}

enum TestKey<'a> {
    Ed(&'a SigningKey),
    Rsa(&'a RsaSigningKey<RsaSha256>),
}

impl TestKey<'_> {
    fn a_value(&self) -> &'static str {
        match self {
            TestKey::Ed(_) => "ed25519-sha256",
            TestKey::Rsa(_) => "rsa-sha256",
        }
    }

    fn sign(&self, data: &[u8]) -> Vec<u8> {
        match self {
            // RFC 8463: Ed25519 signs the SHA-256 hash of the header data.
            TestKey::Ed(key) => key
                .sign(<sha2::Sha256 as sha2::Digest>::digest(data).as_slice())
                .to_bytes()
                .to_vec(),
            TestKey::Rsa(key) => Box::<[u8]>::from(key.sign(data)).to_vec(),
        }
    }
}

#[derive(Clone)]
struct SignOptions {
    domain: String,
    selector: String,
    header_canon: CanonKind,
    body_canon: CanonKind,
    signed_headers: Vec<String>,
    identity: Option<String>,
    body_length: Option<u64>,
    created: Option<u64>,
    expires: Option<u64>,
    algorithm_override: Option<String>,
    corrupt_signature: bool,
}

impl SignOptions {
    fn new(domain: &str) -> Self {
        Self {
            domain: domain.to_string(),
            selector: "test".to_string(),
            header_canon: CanonKind::Simple,
            body_canon: CanonKind::Simple,
            signed_headers: vec![
                "from".to_string(),
                "to".to_string(),
                "subject".to_string(),
                "date".to_string(),
            ],
            identity: None,
            body_length: None,
            created: None,
            expires: None,
            algorithm_override: None,
            corrupt_signature: false,
        }
    }

    fn canon_name(kind: CanonKind) -> &'static str {
        match kind {
            CanonKind::Simple => "simple",
            CanonKind::Relaxed => "relaxed",
        }
    }
}

fn hdrs(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs
        .iter()
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .collect()
}

fn base_headers(from: &str) -> Vec<(String, String)> {
    hdrs(&[
        ("From", from),
        ("To", "Bob <bob@example.net>"),
        ("Subject", "Hello"),
        ("Date", "Fri, 11 Jul 2003 21:00:37 -0700"),
    ])
}

fn make_field(name: &str, value: &str) -> HeaderField {
    let raw = format!("{name}: {value}");
    HeaderField {
        name_lower: name.to_ascii_lowercase(),
        value: format!(" {value}").into_bytes(),
        raw: raw.into_bytes(),
    }
}

/// Sign `headers`/`body` and assemble the full message with the
/// DKIM-Signature header first. `body` is the transmitted body; when
/// `l=` is set the body hash is computed over the truncated
/// canonicalized body, as a signer truncating at signing time would.
fn sign_message(
    headers: &[(String, String)],
    body: &str,
    key: &TestKey<'_>,
    opts: &SignOptions,
) -> Vec<u8> {
    // Mirror parse_message: only an all-LF body is converted.
    let normalized_body = if body.contains("\r\n") {
        body.as_bytes().to_vec()
    } else {
        canon::normalize_line_endings(body.as_bytes())
    };
    let canon_body = canon::canonicalize_body(&normalized_body, opts.body_canon);
    let effective_len = match opts.body_length {
        Some(length) if (length as usize) < canon_body.len() => length as usize,
        _ => canon_body.len(),
    };
    let body_hash = B64.encode(Sha256::digest(
        canon_body.get(..effective_len).unwrap_or(&[]),
    ));
    let algorithm = opts
        .algorithm_override
        .clone()
        .unwrap_or_else(|| key.a_value().to_string());
    let mut tags = format!(
        "v=1; a={algorithm}; c={}/{}; d={}; s={};",
        SignOptions::canon_name(opts.header_canon),
        SignOptions::canon_name(opts.body_canon),
        opts.domain,
        opts.selector
    );
    if let Some(identity) = &opts.identity {
        tags.push_str(&format!(" i={identity};"));
    }
    if let Some(created) = opts.created {
        tags.push_str(&format!(" t={created};"));
    }
    if let Some(expires) = opts.expires {
        tags.push_str(&format!(" x={expires};"));
    }
    if let Some(length) = opts.body_length {
        tags.push_str(&format!(" l={length};"));
    }
    tags.push_str(&format!(
        " h={}; bh={body_hash}; b=",
        opts.signed_headers.join(":")
    ));
    let dkim_field = HeaderField {
        name_lower: "dkim-signature".to_string(),
        value: format!(" {tags}").into_bytes(),
        raw: format!("DKIM-Signature: {tags}").into_bytes(),
    };
    let mut all_fields = vec![dkim_field];
    for (name, value) in headers {
        all_fields.push(make_field(name, value));
    }
    let data = canon::signed_headers_data(&all_fields, 0, &opts.signed_headers, opts.header_canon);
    let mut signature = key.sign(&data);
    if opts.corrupt_signature {
        if let Some(first) = signature.first_mut() {
            *first ^= 0xff;
        }
    }
    let dkim_value = format!("{tags}{}", B64.encode(&signature));
    let mut message = format!("DKIM-Signature: {dkim_value}\r\n");
    for (name, value) in headers {
        message.push_str(&format!("{name}: {value}\r\n"));
    }
    message.push_str("\r\n");
    message.push_str(body);
    message.into_bytes()
}

async fn verify(raw: &[u8], resolver: &MockResolver) -> VerificationOutcome {
    verify_dkim(raw, now(), resolver).await
}

fn signed_ed_message(from: &str, opts: &SignOptions) -> (Vec<u8>, SigningKey) {
    let key = ed_key(7);
    let headers = base_headers(from);
    let message = sign_message(
        &headers,
        "Hello body.\r\nSecond line.\r\n",
        &TestKey::Ed(&key),
        opts,
    );
    (message, key)
}

#[test]
fn rfc6376_canonicalization_examples() {
    // RFC 6376 Section 3.4.5, Examples 1-3.
    let raw = "A:  X\r\nB : Y\t\r\n\tZ  \r\n\r\n C \r\nD \t E \r\n\r\n";
    let parsed = parse_message(raw.as_bytes());
    assert!(!parsed.malformed);
    let expected_relaxed_headers = ["a:X", "b:Y Z"];
    for (field, expected) in parsed.headers.iter().zip(expected_relaxed_headers) {
        assert_eq!(
            canon::canonicalize_header(field, CanonKind::Relaxed),
            expected.as_bytes()
        );
    }
    assert_eq!(
        canon::canonicalize_body(parsed.body.as_slice(), CanonKind::Relaxed),
        b" C\r\nD E\r\n"
    );
    assert_eq!(
        canon::canonicalize_header(&parsed.headers[0], CanonKind::Simple),
        b"A:  X"
    );
    assert_eq!(
        canon::canonicalize_header(&parsed.headers[1], CanonKind::Simple),
        b"B : Y\t\r\n\tZ  "
    );
    assert_eq!(
        canon::canonicalize_body(parsed.body.as_slice(), CanonKind::Simple),
        b" C \r\nD \t E \r\n"
    );
}

#[test]
fn empty_body_canonicalization_hashes() {
    // RFC 6376 Sections 3.4.3/3.4.4 known SHA-256 values.
    let simple = canon::canonicalize_body_simple(b"");
    assert_eq!(simple, b"\r\n");
    assert_eq!(
        B64.encode(Sha256::digest(&simple)),
        "frcCV1k9oG9oKj3dpUqdJg1PxRT2RSN/XKdLCPjaYaY="
    );
    let relaxed = canon::canonicalize_body_relaxed(b"");
    assert!(relaxed.is_empty());
    assert_eq!(
        B64.encode(Sha256::digest(&relaxed)),
        "47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU="
    );
    // Trailing empty lines collapse the same way in both; a body of
    // only empty lines is the empty body.
    assert_eq!(canon::canonicalize_body_simple(b"\r\n\r\n"), b"\r\n");
    assert!(canon::canonicalize_body_relaxed(b"\r\n\r\n").is_empty());
    assert_eq!(
        canon::canonicalize_body_relaxed(b"hi   \r\nthere\t \r\n\r\n"),
        b"hi\r\nthere\r\n"
    );
}

#[tokio::test]
async fn ed25519_aligned_pass_exact_domain_no_dmarc_policy() {
    let opts = SignOptions::new("example.com");
    let (message, key) = signed_ed_message("Alice <alice@example.com>", &opts);
    let resolver = MockResolver::new();
    // Split the key record across two character-strings: TXT strings
    // concatenate before use.
    let record = ed_key_record(&key);
    let (head, tail) = record.split_at(20);
    resolver.answer(
        &dns_name("test._domainkey.example.com"),
        TxtAnswer::Found {
            records: vec![TxtRecord {
                strings: vec![head.as_bytes().to_vec(), tail.as_bytes().to_vec()],
            }],
            ttl: Duration::from_secs(300),
        },
    );
    script_no_dmarc(&resolver, "example.com");

    let outcome = verify(&message, &resolver).await;
    assert_eq!(outcome.from_domain.as_deref(), Some("example.com"));
    assert_eq!(
        outcome.summary,
        VerificationSummary::AlignedPass {
            dmarc: DmarcOutcome::NoPolicy,
            signer_domains: vec!["example.com".to_string()],
        }
    );
    assert_eq!(outcome.signatures.len(), 1);
    match &outcome.signatures[0] {
        SignatureOutcome::Pass(details) => {
            assert_eq!(details.domain, "example.com");
            assert_eq!(details.selector, "test");
            assert_eq!(details.algorithm, SigningAlgorithm::Ed25519Sha256);
            assert_eq!(details.key_bits, None);
            assert!(!details.covers_list_unsubscribe);
            assert!(!details.covers_list_unsubscribe_post);
            assert!(!details.covers_unsubscribe_one_click());
        }
        other => panic!("expected Pass, got {other:?}"),
    }
    assert!(!outcome.unsubscribe_one_click_covered);
    assert_eq!(outcome.unsubscribe_signing_domain, None);
    assert_eq!(outcome.dmarc_policy, None);
    assert_eq!(
        resolver.calls_for(&dns_name("test._domainkey.example.com")),
        1
    );
    assert_eq!(resolver.calls_for(&dns_name("_dmarc.example.com")), 1);
}

#[test]
fn aligned_signature_gate_reads_the_signing_domain() {
    let headers = base_headers("Alice <alice@example.com>");
    let body = "Hello body.\r\n";
    let key = ed_key(7);
    let aligned = sign_message(
        &headers,
        body,
        &TestKey::Ed(&key),
        &SignOptions::new("example.com"),
    );
    assert!(
        has_aligned_signature(&aligned),
        "exact-domain signer aligns"
    );

    let unaligned = sign_message(
        &headers,
        body,
        &TestKey::Ed(&key),
        &SignOptions::new("other.example"),
    );
    assert!(
        !has_aligned_signature(&unaligned),
        "a third-party signer does not align"
    );

    // A parent-domain signer aligns for a subdomain From.
    let subdomain_headers = base_headers("alice@mail.example.com");
    let parent = sign_message(
        &subdomain_headers,
        body,
        &TestKey::Ed(&key),
        &SignOptions::new("example.com"),
    );
    assert!(has_aligned_signature(&parent));

    let unsigned: Vec<u8> = headers
        .iter()
        .map(|(name, value)| format!("{name}: {value}\r\n"))
        .collect::<String>()
        .into_bytes();
    assert!(!has_aligned_signature(&unsigned));
}

#[tokio::test]
async fn aligned_only_queries_aligned_signatures_and_skips_the_rest() {
    let key = ed_key(7);
    let headers = base_headers("Alice <alice@example.com>");
    let body = "Hello body.\r\n";
    // An unaligned signature over the base headers, then an aligned
    // one over the same headers (neither signs DKIM-Signature).
    let inner = sign_message(
        &headers,
        body,
        &TestKey::Ed(&key),
        &SignOptions::new("other.example"),
    );
    let inner_text = std::str::from_utf8(&inner).expect("fixture is UTF-8");
    let inner_value = inner_text
        .lines()
        .next()
        .and_then(|line| line.strip_prefix("DKIM-Signature: "))
        .expect("inner signature header")
        .to_string();
    let mut outer_headers = headers.clone();
    outer_headers.push(("DKIM-Signature".into(), inner_value));
    let message = sign_message(
        &outer_headers,
        body,
        &TestKey::Ed(&key),
        &SignOptions::new("example.com"),
    );

    let resolver = MockResolver::new();
    script_key(&resolver, "test", "example.com", &ed_key_record(&key));
    script_key(&resolver, "test", "other.example", &ed_key_record(&key));
    script_no_dmarc(&resolver, "example.com");

    let outcome = verify_dkim_aligned_only(&message, now(), &resolver).await;
    assert_eq!(
        outcome.summary,
        VerificationSummary::AlignedPass {
            dmarc: DmarcOutcome::NoPolicy,
            signer_domains: vec!["example.com".to_string()],
        }
    );
    assert_eq!(
        outcome.signatures.len(),
        1,
        "only the aligned signature ran"
    );
    assert_eq!(
        resolver.calls_for(&dns_name("test._domainkey.example.com")),
        1
    );
    assert_eq!(
        resolver.calls_for(&dns_name("test._domainkey.other.example")),
        0,
        "the unaligned signature never reaches DNS"
    );
    assert_eq!(resolver.calls_for(&dns_name("_dmarc.example.com")), 1);

    // The full check runs both, for contrast.
    let outcome = verify(&message, &resolver).await;
    assert_eq!(
        outcome.summary,
        VerificationSummary::AlignedPass {
            dmarc: DmarcOutcome::NoPolicy,
            signer_domains: vec!["example.com".to_string(), "other.example".to_string()],
        }
    );
    assert_eq!(outcome.signatures.len(), 2);
    assert_eq!(
        resolver.calls_for(&dns_name("test._domainkey.other.example")),
        1
    );
}

#[tokio::test]
async fn aligned_pass_parent_domain_dmarc_pass_and_walk_order() {
    let opts = SignOptions::new("example.com");
    let (message, key) = signed_ed_message("alice@mail.example.com", &opts);
    let resolver = MockResolver::new();
    script_key(&resolver, "test", "example.com", &ed_key_record(&key));
    script_no_dmarc(&resolver, "mail.example.com");
    script_dmarc(&resolver, "example.com", "v=DMARC1; p=reject; adkim=r");

    let outcome = verify(&message, &resolver).await;
    assert_eq!(
        outcome.summary,
        VerificationSummary::AlignedPass {
            dmarc: DmarcOutcome::Pass,
            signer_domains: vec!["example.com".to_string()],
        }
    );
    assert_eq!(
        outcome.dmarc_policy,
        Some(DmarcPolicy {
            domain: "example.com".to_string(),
            policy: DmarcPolicyKind::Reject,
            sp: None,
            adkim_strict: false,
        })
    );
    assert_eq!(resolver.calls_for(&dns_name("_dmarc.mail.example.com")), 1);
    assert_eq!(resolver.calls_for(&dns_name("_dmarc.example.com")), 1);
}

#[tokio::test]
async fn unaligned_third_party_and_child_signer_passes_are_neutral() {
    // Third-party signer domain.
    let opts = SignOptions::new("other.example.org");
    let (message, key) = signed_ed_message("alice@example.com", &opts);
    let resolver = MockResolver::new();
    script_key(&resolver, "test", "other.example.org", &ed_key_record(&key));
    let outcome = verify(&message, &resolver).await;
    assert_eq!(
        outcome.summary,
        VerificationSummary::UnalignedPass {
            signer_domains: vec!["other.example.org".to_string()],
        }
    );
    assert!(matches!(outcome.signatures[0], SignatureOutcome::Pass(_)));
    // No DMARC walk: the pass cannot align, so no _dmarc query is made.
    assert_eq!(resolver.call_count(), 1);
    assert_eq!(outcome.dmarc_policy, None);

    // Child signer for a parent From domain is also unaligned.
    let opts = SignOptions::new("mail.example.com");
    let (message, key) = signed_ed_message("alice@example.com", &opts);
    let resolver = MockResolver::new();
    script_key(&resolver, "test", "mail.example.com", &ed_key_record(&key));
    let outcome = verify(&message, &resolver).await;
    assert_eq!(
        outcome.summary,
        VerificationSummary::UnalignedPass {
            signer_domains: vec!["mail.example.com".to_string()],
        }
    );
}

#[tokio::test]
async fn body_hash_mismatch_makes_zero_dns_calls() {
    let opts = SignOptions::new("example.com");
    let (message, key) = signed_ed_message("alice@example.com", &opts);
    let resolver = MockResolver::new();
    script_key(&resolver, "test", "example.com", &ed_key_record(&key));
    let text = String::from_utf8_lossy(&message).replace("Hello body.", "Tampered body.");
    let outcome = verify(text.as_bytes(), &resolver).await;
    assert_eq!(outcome.signatures, vec![SignatureOutcome::BodyHashMismatch]);
    assert_eq!(outcome.summary, VerificationSummary::CryptoFailure);
    assert_eq!(resolver.call_count(), 0);
}

#[tokio::test]
async fn bad_signature_is_crypto_failure() {
    let mut opts = SignOptions::new("example.com");
    opts.corrupt_signature = true;
    let (message, key) = signed_ed_message("alice@example.com", &opts);
    let resolver = MockResolver::new();
    script_key(&resolver, "test", "example.com", &ed_key_record(&key));
    let outcome = verify(&message, &resolver).await;
    assert_eq!(outcome.signatures, vec![SignatureOutcome::BadSignature]);
    assert_eq!(outcome.summary, VerificationSummary::CryptoFailure);
    assert_eq!(resolver.call_count(), 1);
}

#[tokio::test]
async fn rsa2048_aligned_pass_with_spki_key() {
    let key = rsa2048_key();
    let opts = SignOptions::new("example.com");
    let headers = base_headers("alice@example.com");
    let message = sign_message(
        &headers,
        "Hello body.\r\nSecond line.\r\n",
        &TestKey::Rsa(key),
        &opts,
    );
    let resolver = MockResolver::new();
    script_key(&resolver, "test", "example.com", &rsa_spki_record(key));
    script_no_dmarc(&resolver, "example.com");
    let outcome = verify(&message, &resolver).await;
    assert_eq!(
        outcome.summary,
        VerificationSummary::AlignedPass {
            dmarc: DmarcOutcome::NoPolicy,
            signer_domains: vec!["example.com".to_string()],
        }
    );
    match &outcome.signatures[0] {
        SignatureOutcome::Pass(details) => {
            assert_eq!(details.algorithm, SigningAlgorithm::RsaSha256);
            assert_eq!(details.key_bits, Some(2048));
        }
        other => panic!("expected Pass, got {other:?}"),
    }
}

#[tokio::test]
async fn rsa1024_aligned_pass_with_pkcs1_key() {
    let key = rsa1024_key();
    let opts = SignOptions::new("example.com");
    let headers = base_headers("alice@example.com");
    let message = sign_message(
        &headers,
        "Hello body.\r\nSecond line.\r\n",
        &TestKey::Rsa(key),
        &opts,
    );
    let resolver = MockResolver::new();
    script_key(&resolver, "test", "example.com", &rsa_pkcs1_record(key));
    script_no_dmarc(&resolver, "example.com");
    let outcome = verify(&message, &resolver).await;
    assert!(matches!(outcome.signatures[0], SignatureOutcome::Pass(_)));
    match &outcome.signatures[0] {
        SignatureOutcome::Pass(details) => assert_eq!(details.key_bits, Some(1024)),
        other => panic!("expected Pass, got {other:?}"),
    }
}

fn der_len(len: usize) -> Vec<u8> {
    if len < 128 {
        vec![len as u8]
    } else if len < 256 {
        vec![0x81, len as u8]
    } else {
        vec![0x82, (len >> 8) as u8, (len & 0xff) as u8]
    }
}

fn der_tlv(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut out = vec![tag];
    out.extend_from_slice(&der_len(content.len()));
    out.extend_from_slice(content);
    out
}

fn fake_rsa_der(modulus: &[u8]) -> Vec<u8> {
    let mut inner = der_tlv(0x02, modulus);
    inner.extend_from_slice(&der_tlv(0x02, &[1, 0, 1]));
    der_tlv(0x30, &inner)
}

#[tokio::test]
async fn rsa_sha1_and_out_of_window_keys_are_weak() {
    // rsa-sha1 never passes and needs no DNS.
    let mut opts = SignOptions::new("example.com");
    opts.algorithm_override = Some("rsa-sha1".to_string());
    let (message, key) = signed_ed_message("alice@example.com", &opts);
    let resolver = MockResolver::new();
    script_key(&resolver, "test", "example.com", &ed_key_record(&key));
    let outcome = verify(&message, &resolver).await;
    assert_eq!(outcome.signatures, vec![SignatureOutcome::Weak]);
    assert_eq!(
        outcome.summary,
        VerificationSummary::Neutral {
            reason: NeutralReason::Weak
        }
    );
    assert_eq!(resolver.call_count(), 0);

    // A published RSA key below 1024 bits is Weak (509-bit modulus
    // here), classified from the DER before any verification attempt.
    // The signature itself is made with the Ed25519 key; only the a=
    // tag is relabeled, which is enough to drive the RSA key path.
    let mut opts = SignOptions::new("example.com");
    opts.algorithm_override = Some("rsa-sha256".to_string());
    let (message, _key) = signed_ed_message("alice@example.com", &opts);
    let mut modulus = vec![0x11u8];
    modulus.extend_from_slice(&[0xabu8; 63]);
    let record = format!("v=DKIM1; k=rsa; p={}", B64.encode(fake_rsa_der(&modulus)));
    let resolver = MockResolver::new();
    script_key(&resolver, "test", "example.com", &record);
    let outcome = verify(&message, &resolver).await;
    assert_eq!(outcome.signatures, vec![SignatureOutcome::Weak]);
    assert_eq!(
        outcome.summary,
        VerificationSummary::Neutral {
            reason: NeutralReason::Weak
        }
    );

    // And above the 4096-bit ceiling: a 4101-bit modulus is Weak too.
    let mut big_modulus = vec![0x11u8];
    big_modulus.extend_from_slice(&vec![0xcdu8; 512]);
    let record = format!(
        "v=DKIM1; k=rsa; p={}",
        B64.encode(fake_rsa_der(&big_modulus))
    );
    let resolver = MockResolver::new();
    script_key(&resolver, "test", "example.com", &record);
    let outcome = verify(&message, &resolver).await;
    assert_eq!(outcome.signatures, vec![SignatureOutcome::Weak]);
}

#[tokio::test]
async fn l_partial_body_is_neutral_without_dns() {
    let key = ed_key(9);
    let opts = SignOptions {
        body_length: Some(7),
        ..SignOptions::new("example.com")
    };
    let headers = base_headers("alice@example.com");
    // The signer computes bh= over the first 7 canonicalized octets
    // ("Hello\r\n"); the transmitted body has more appended after it.
    let message = sign_message(
        &headers,
        "Hello\r\nAppended content.\r\n",
        &TestKey::Ed(&key),
        &opts,
    );
    let resolver = MockResolver::new();
    script_key(&resolver, "test", "example.com", &ed_key_record(&key));
    let outcome = verify(&message, &resolver).await;
    assert_eq!(outcome.signatures, vec![SignatureOutcome::Partial(7)]);
    assert_eq!(
        outcome.summary,
        VerificationSummary::Neutral {
            reason: NeutralReason::Partial
        }
    );
    assert_eq!(resolver.call_count(), 0);
}

#[tokio::test]
async fn expired_signature_is_neutral_without_dns() {
    let opts = SignOptions {
        created: Some(NOW_SECS - 7200),
        expires: Some(NOW_SECS - 3600),
        ..SignOptions::new("example.com")
    };
    let (message, key) = signed_ed_message("alice@example.com", &opts);
    let resolver = MockResolver::new();
    script_key(&resolver, "test", "example.com", &ed_key_record(&key));
    let outcome = verify(&message, &resolver).await;
    assert_eq!(outcome.signatures, vec![SignatureOutcome::Expired]);
    assert_eq!(
        outcome.summary,
        VerificationSummary::Neutral {
            reason: NeutralReason::Expired
        }
    );
    assert_eq!(resolver.call_count(), 0);
}

#[tokio::test]
async fn key_missing_revoked_ambiguous_and_unavailable() {
    let opts = SignOptions::new("example.com");
    let (message, key) = signed_ed_message("alice@example.com", &opts);
    let key_name = dns_name("test._domainkey.example.com");

    // Missing: authoritative NoRecords.
    let resolver = MockResolver::new();
    resolver.answer(&key_name, no_records());
    let outcome = verify(&message, &resolver).await;
    assert_eq!(outcome.signatures, vec![SignatureOutcome::KeyMissing]);
    assert_eq!(
        outcome.summary,
        VerificationSummary::Neutral {
            reason: NeutralReason::KeyMissing
        }
    );

    // Revoked: empty p=.
    let resolver = MockResolver::new();
    script_key(&resolver, "test", "example.com", "v=DKIM1; k=ed25519; p=");
    let outcome = verify(&message, &resolver).await;
    assert_eq!(outcome.signatures, vec![SignatureOutcome::KeyRevoked]);
    assert_eq!(
        outcome.summary,
        VerificationSummary::Neutral {
            reason: NeutralReason::KeyRevoked
        }
    );

    // Ambiguous: two key records at the selector name.
    let resolver = MockResolver::new();
    resolver.answer(
        &key_name,
        txt_answer(vec![
            ed_key_record(&key).into_bytes(),
            ed_key_record(&ed_key(8)).into_bytes(),
        ]),
    );
    let outcome = verify(&message, &resolver).await;
    assert_eq!(outcome.signatures, vec![SignatureOutcome::KeyAmbiguous]);
    assert_eq!(
        outcome.summary,
        VerificationSummary::Neutral {
            reason: NeutralReason::KeyAmbiguous
        }
    );

    // Unavailable: DNS timeout is neutral and retryable.
    let resolver = MockResolver::new();
    resolver.error(&key_name, DnsError::Timeout);
    let outcome = verify(&message, &resolver).await;
    assert_eq!(outcome.signatures, vec![SignatureOutcome::Unavailable]);
    assert_eq!(
        outcome.summary,
        VerificationSummary::Neutral {
            reason: NeutralReason::Unavailable
        }
    );
}

#[tokio::test]
async fn adkim_strict_requires_exact_domain() {
    // Exact-domain pass satisfies adkim=s.
    let opts = SignOptions::new("example.com");
    let (message, key) = signed_ed_message("alice@example.com", &opts);
    let resolver = MockResolver::new();
    script_key(&resolver, "test", "example.com", &ed_key_record(&key));
    script_dmarc(&resolver, "example.com", "v=DMARC1; p=reject; adkim=s");
    let outcome = verify(&message, &resolver).await;
    assert_eq!(
        outcome.summary,
        VerificationSummary::AlignedPass {
            dmarc: DmarcOutcome::Pass,
            signer_domains: vec!["example.com".to_string()],
        }
    );

    // A subdomain From with a parent d= does not satisfy adkim=s: the
    // pass is reported unaligned (neutral), with the strict policy
    // still recorded.
    let (message, key) = signed_ed_message("alice@mail.example.com", &opts);
    let resolver = MockResolver::new();
    script_key(&resolver, "test", "example.com", &ed_key_record(&key));
    script_dmarc(&resolver, "mail.example.com", "v=DMARC1; p=reject; adkim=s");
    let outcome = verify(&message, &resolver).await;
    assert_eq!(
        outcome.summary,
        VerificationSummary::UnalignedPass {
            signer_domains: vec!["example.com".to_string()],
        }
    );
    assert_eq!(
        outcome
            .dmarc_policy
            .as_ref()
            .map(|policy| policy.adkim_strict),
        Some(true)
    );
}

#[tokio::test]
async fn dmarc_tree_walk_stops_before_single_label_and_at_eight_queries() {
    // From a.b.c.d.example.com: walk visits each ancestor down to
    // example.com, then stops (com alone is a single label).
    let opts = SignOptions::new("example.com");
    let (message, key) = signed_ed_message("alice@a.b.c.d.example.com", &opts);
    let resolver = MockResolver::new();
    script_key(&resolver, "test", "example.com", &ed_key_record(&key));
    for domain in [
        "a.b.c.d.example.com",
        "b.c.d.example.com",
        "c.d.example.com",
        "d.example.com",
        "example.com",
    ] {
        script_no_dmarc(&resolver, domain);
    }
    let outcome = verify(&message, &resolver).await;
    assert_eq!(
        outcome.summary,
        VerificationSummary::AlignedPass {
            dmarc: DmarcOutcome::NoPolicy,
            signer_domains: vec!["example.com".to_string()],
        }
    );
    for domain in [
        "a.b.c.d.example.com",
        "b.c.d.example.com",
        "c.d.example.com",
        "d.example.com",
        "example.com",
    ] {
        assert_eq!(
            resolver.calls_for(&dns_name(&format!("_dmarc.{domain}"))),
            1,
            "_dmarc.{domain}"
        );
    }
    assert_eq!(resolver.calls_for(&dns_name("_dmarc.com")), 0);
    assert_eq!(resolver.call_count(), 1 + 5);

    // Cap: an 11-label From domain would walk 10 ancestors, but the
    // walk stops after 8 queries.
    let deep_from = "x1.x2.x3.x4.x5.x6.x7.x8.x9.example.com";
    let (message, key) = signed_ed_message(&format!("alice@{deep_from}"), &opts);
    let resolver = MockResolver::new();
    script_key(&resolver, "test", "example.com", &ed_key_record(&key));
    // Script NoRecords at every ancestor (the mock answers
    // Unavailable to unscripted names, which would stop the walk
    // early and hide the cap).
    let labels: Vec<&str> = deep_from.split('.').collect();
    for start in 0..labels.len() {
        let domain = labels.get(start..).unwrap_or(&[]).join(".");
        script_no_dmarc(&resolver, &domain);
    }
    let outcome = verify(&message, &resolver).await;
    assert!(matches!(outcome.signatures[0], SignatureOutcome::Pass(_)));
    // 1 key query + exactly 8 DMARC queries.
    assert_eq!(resolver.call_count(), 9);
    assert_eq!(resolver.calls_for(&dns_name("_dmarc.example.com")), 0);
    assert_eq!(resolver.calls_for(&dns_name("_dmarc.x8.x9.example.com")), 1);
}

#[tokio::test]
async fn dmarc_malformed_record_is_no_policy() {
    let opts = SignOptions::new("example.com");
    let (message, key) = signed_ed_message("alice@example.com", &opts);
    let resolver = MockResolver::new();
    script_key(&resolver, "test", "example.com", &ed_key_record(&key));
    script_dmarc(&resolver, "example.com", "v=DMARC1; p=bogus");
    let outcome = verify(&message, &resolver).await;
    assert_eq!(
        outcome.summary,
        VerificationSummary::AlignedPass {
            dmarc: DmarcOutcome::NoPolicy,
            signer_domains: vec!["example.com".to_string()],
        }
    );
    assert_eq!(outcome.dmarc_policy, None);
}

#[tokio::test]
async fn multiple_from_headers_prevent_alignment() {
    let key = ed_key(7);
    let opts = SignOptions::new("example.com");
    let headers = hdrs(&[
        ("From", "alice@example.com"),
        ("From", "alice@example.com"),
        ("To", "Bob <bob@example.net>"),
        ("Subject", "Hello"),
        ("Date", "Fri, 11 Jul 2003 21:00:37 -0700"),
    ]);
    let message = sign_message(&headers, "Hello body.\r\n", &TestKey::Ed(&key), &opts);
    let resolver = MockResolver::new();
    script_key(&resolver, "test", "example.com", &ed_key_record(&key));
    let outcome = verify(&message, &resolver).await;
    assert_eq!(outcome.from_domain, None);
    assert!(matches!(outcome.signatures[0], SignatureOutcome::Pass(_)));
    assert_eq!(
        outcome.summary,
        VerificationSummary::UnalignedPass {
            signer_domains: vec!["example.com".to_string()],
        }
    );
    // No From domain: no DMARC walk.
    assert_eq!(resolver.call_count(), 1);

    // One From field with two addresses is also not alignable.
    let headers = hdrs(&[
        ("From", "alice@example.com, bob@example.com"),
        ("To", "Bob <bob@example.net>"),
        ("Subject", "Hello"),
        ("Date", "Fri, 11 Jul 2003 21:00:37 -0700"),
    ]);
    let message = sign_message(&headers, "Hello body.\r\n", &TestKey::Ed(&key), &opts);
    let resolver = MockResolver::new();
    script_key(&resolver, "test", "example.com", &ed_key_record(&key));
    let outcome = verify(&message, &resolver).await;
    assert_eq!(outcome.from_domain, None);
    assert!(matches!(
        outcome.summary,
        VerificationSummary::UnalignedPass { .. }
    ));
}

#[tokio::test]
async fn oversigning_an_absent_header_pins_its_absence() {
    let key = ed_key(7);
    let opts = SignOptions {
        signed_headers: vec![
            "from".to_string(),
            "to".to_string(),
            "subject".to_string(),
            "date".to_string(),
            "x-absent".to_string(),
            "x-absent".to_string(),
        ],
        ..SignOptions::new("example.com")
    };
    let headers = base_headers("alice@example.com");
    let message = sign_message(&headers, "Hello body.\r\n", &TestKey::Ed(&key), &opts);
    let resolver = MockResolver::new();
    script_key(&resolver, "test", "example.com", &ed_key_record(&key));
    script_no_dmarc(&resolver, "example.com");
    let outcome = verify(&message, &resolver).await;
    assert!(matches!(outcome.signatures[0], SignatureOutcome::Pass(_)));

    // Adding the oversigned header after signing breaks the signature:
    // the verifier now has an instance to feed into the hash.
    let text = String::from_utf8_lossy(&message);
    let tampered = text.replacen("\r\n\r\n", "\r\nX-Absent: injected\r\n\r\n", 1);
    let resolver = MockResolver::new();
    script_key(&resolver, "test", "example.com", &ed_key_record(&key));
    let outcome = verify(tampered.as_bytes(), &resolver).await;
    assert_eq!(outcome.signatures, vec![SignatureOutcome::BadSignature]);
    assert_eq!(outcome.summary, VerificationSummary::CryptoFailure);
}

#[tokio::test]
async fn lf_only_message_verifies() {
    let opts = SignOptions::new("example.com");
    let (message, key) = signed_ed_message("alice@example.com", &opts);
    let resolver = MockResolver::new();
    script_key(&resolver, "test", "example.com", &ed_key_record(&key));
    script_no_dmarc(&resolver, "example.com");
    let lf_text = String::from_utf8_lossy(&message).replace("\r\n", "\n");
    let outcome = verify(lf_text.as_bytes(), &resolver).await;
    assert!(matches!(outcome.signatures[0], SignatureOutcome::Pass(_)));
    assert_eq!(
        outcome.summary,
        VerificationSummary::AlignedPass {
            dmarc: DmarcOutcome::NoPolicy,
            signer_domains: vec!["example.com".to_string()],
        }
    );
}

#[tokio::test]
async fn relaxed_canonicalization_survives_transit_whitespace_changes() {
    let key = ed_key(7);
    let opts = SignOptions {
        header_canon: CanonKind::Relaxed,
        body_canon: CanonKind::Relaxed,
        ..SignOptions::new("example.com")
    };
    let mut headers = base_headers("alice@example.com");
    headers[2].1 = "Hello   world".to_string();
    let message = sign_message(
        &headers,
        "Hello   body.  \r\nSecond line.\t\r\n",
        &TestKey::Ed(&key),
        &opts,
    );
    let resolver = MockResolver::new();
    script_key(&resolver, "test", "example.com", &ed_key_record(&key));
    script_no_dmarc(&resolver, "example.com");
    let outcome = verify(&message, &resolver).await;
    assert!(matches!(outcome.signatures[0], SignatureOutcome::Pass(_)));

    // Transit noise that relaxed canonicalization ignores: header
    // name case, extra spaces in a value, trailing body whitespace.
    let text = String::from_utf8_lossy(&message)
        .replace("Subject:", "SUBJECT:")
        .replace("Hello   world", "Hello world")
        .replace("Second line.\t\r\n", "Second line.   \r\n");
    let resolver = MockResolver::new();
    script_key(&resolver, "test", "example.com", &ed_key_record(&key));
    script_no_dmarc(&resolver, "example.com");
    let outcome = verify(text.as_bytes(), &resolver).await;
    assert!(matches!(outcome.signatures[0], SignatureOutcome::Pass(_)));
}

#[tokio::test]
async fn unsubscribe_coverage_requires_both_headers_signed() {
    let key = ed_key(7);
    let mut headers = base_headers("alice@example.com");
    headers.push((
        "List-Unsubscribe".to_string(),
        "<https://example.com/unsub>".to_string(),
    ));
    headers.push((
        "List-Unsubscribe-Post".to_string(),
        "List-Unsubscribe=One-Click".to_string(),
    ));
    let mut opts = SignOptions::new("example.com");
    opts.signed_headers = vec![
        "from".to_string(),
        "to".to_string(),
        "subject".to_string(),
        "date".to_string(),
        "list-unsubscribe".to_string(),
        "list-unsubscribe-post".to_string(),
    ];
    let message = sign_message(&headers, "Hello body.\r\n", &TestKey::Ed(&key), &opts);
    let resolver = MockResolver::new();
    script_key(&resolver, "test", "example.com", &ed_key_record(&key));
    script_no_dmarc(&resolver, "example.com");
    let outcome = verify(&message, &resolver).await;
    assert!(outcome.unsubscribe_one_click_covered);
    assert_eq!(
        outcome.unsubscribe_signing_domain.as_deref(),
        Some("example.com")
    );
    match &outcome.signatures[0] {
        SignatureOutcome::Pass(details) => {
            assert!(details.covers_list_unsubscribe);
            assert!(details.covers_list_unsubscribe_post);
        }
        other => panic!("expected Pass, got {other:?}"),
    }

    // Signing only List-Unsubscribe does not cover one-click.
    let mut opts = SignOptions::new("example.com");
    opts.signed_headers = vec!["from".to_string(), "list-unsubscribe".to_string()];
    let message = sign_message(&headers, "Hello body.\r\n", &TestKey::Ed(&key), &opts);
    let resolver = MockResolver::new();
    script_key(&resolver, "test", "example.com", &ed_key_record(&key));
    script_no_dmarc(&resolver, "example.com");
    let outcome = verify(&message, &resolver).await;
    assert!(!outcome.unsubscribe_one_click_covered);
    assert_eq!(outcome.unsubscribe_signing_domain, None);
    match &outcome.signatures[0] {
        SignatureOutcome::Pass(details) => {
            assert!(details.covers_list_unsubscribe);
            assert!(!details.covers_list_unsubscribe_post);
        }
        other => panic!("expected Pass, got {other:?}"),
    }
}

#[tokio::test]
async fn no_signature_is_neutral() {
    let raw = "From: alice@example.com\r\nSubject: Hi\r\n\r\nBody.\r\n";
    let resolver = MockResolver::new();
    let outcome = verify(raw.as_bytes(), &resolver).await;
    assert!(outcome.signatures.is_empty());
    assert_eq!(
        outcome.summary,
        VerificationSummary::Neutral {
            reason: NeutralReason::NoSignature
        }
    );
    assert_eq!(resolver.call_count(), 0);
}

#[tokio::test]
async fn at_most_five_signatures_are_evaluated() {
    let opts = SignOptions::new("example.com");
    let (message, key) = signed_ed_message("alice@example.com", &opts);
    let text = String::from_utf8_lossy(&message);
    let Some((dkim_line, rest)) = text.split_once("\r\n") else {
        panic!("signed message missing first line");
    };
    let mut repeated = String::new();
    for _ in 0..6 {
        repeated.push_str(dkim_line);
        repeated.push_str("\r\n");
    }
    repeated.push_str(rest);
    let resolver = MockResolver::new();
    script_key(&resolver, "test", "example.com", &ed_key_record(&key));
    script_no_dmarc(&resolver, "example.com");
    let outcome = verify(repeated.as_bytes(), &resolver).await;
    assert_eq!(outcome.signatures.len(), 5);
    assert!(outcome
        .signatures
        .iter()
        .all(|outcome| matches!(outcome, SignatureOutcome::Pass(_))));
    assert_eq!(
        outcome.summary,
        VerificationSummary::AlignedPass {
            dmarc: DmarcOutcome::NoPolicy,
            signer_domains: vec!["example.com".to_string()],
        }
    );
}

#[tokio::test]
async fn malformed_inputs_are_refused_without_panic() {
    let cases: Vec<String> = vec![
        // Missing required tags.
        "DKIM-Signature: v=1; a=rsa-sha256; d=example.com\r\nFrom: alice@example.com\r\n\r\nBody.\r\n".to_string(),
        // Duplicate tag.
        "DKIM-Signature: v=1; v=1; a=ed25519-sha256; d=example.com; s=test; h=from; bh=AAAA; b=AAAA\r\nFrom: alice@example.com\r\n\r\nBody.\r\n".to_string(),
        // h= does not cover From.
        "DKIM-Signature: v=1; a=ed25519-sha256; d=example.com; s=test; h=to:subject; bh=AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=; b=AAAA\r\nFrom: alice@example.com\r\nTo: bob@example.net\r\n\r\nBody.\r\n".to_string(),
        // v= is not 1 / not first.
        "DKIM-Signature: a=ed25519-sha256; v=1; d=example.com; s=test; h=from; bh=AAAA; b=AAAA\r\nFrom: alice@example.com\r\n\r\nBody.\r\n".to_string(),
        // Oversized DKIM-Signature field (>16 KiB).
        format!(
            "DKIM-Signature: v=1; a=ed25519-sha256; d=example.com; s=test; h=from; bh=AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=; b=AAAA; z={}\r\nFrom: alice@example.com\r\n\r\nBody.\r\n",
            "A".repeat(20_000)
        ),
        // Garbage tag list bytes.
        "DKIM-Signature: \u{1}not a tag list\r\nFrom: alice@example.com\r\n\r\nBody.\r\n".to_string(),
    ];
    for case in &cases {
        let resolver = MockResolver::new();
        let outcome = verify(case.as_bytes(), &resolver).await;
        assert_eq!(
            outcome.signatures,
            vec![SignatureOutcome::Malformed],
            "case: {}",
            &case[..case.len().min(60)]
        );
        assert_eq!(
            outcome.summary,
            VerificationSummary::Neutral {
                reason: NeutralReason::Malformed
            }
        );
        assert_eq!(resolver.call_count(), 0);
    }

    // Arbitrary binary garbage and empty input: no panic, neutral.
    let resolver = MockResolver::new();
    let outcome = verify(&[0u8, 0xff, 0xfe, b'\n', 0x80, 0x00], &resolver).await;
    assert!(matches!(
        outcome.summary,
        VerificationSummary::Neutral { .. }
    ));
    let outcome = verify(b"", &resolver).await;
    assert_eq!(
        outcome.summary,
        VerificationSummary::Neutral {
            reason: NeutralReason::NoSignature
        }
    );
}

#[tokio::test]
async fn rfc6376_appendix_a_vector_passes() {
    // RFC 6376 Appendix A.2 message and Appendix C key (SPKI, 1024-bit,
    // simple/simple). Continuation lines fold with six
    // spaces, matching the RFC text once the figure indent is
    // removed (the signature itself confirms these bytes).
    let message = concat!(
        "DKIM-Signature: v=1; a=rsa-sha256; s=brisbane; d=example.com;\r\n",
        "      c=simple/simple; q=dns/txt; i=joe@football.example.com;\r\n",
        "      h=Received : From : To : Subject : Date : Message-ID;\r\n",
        "      bh=2jUSOH9NhtVGCQWNr9BrIAPreKQjO6Sn7XIkfJVOzv8=;\r\n",
        "      b=AuUoFEfDxTDkHlLXSZEpZj79LICEps6eda7W3deTVFOk4yAUoqOB\r\n",
        "      4nujc7YopdG5dWLSdNg6xNAZpOPr+kHxt1IrE+NahM6L/LbvaHut\r\n",
        "      KVdkLLkpVaVVQPzeRDI009SO2Il5Lu7rDNH6mZckBdrIx0orEtZV\r\n",
        "      4bmp/YzhwvcubU4=;\r\n",
        "Received: from client1.football.example.com  [192.0.2.1]\r\n",
        "      by submitserver.example.com with SUBMISSION;\r\n",
        "      Fri, 11 Jul 2003 21:01:54 -0700 (PDT)\r\n",
        "From: Joe SixPack <joe@football.example.com>\r\n",
        "To: Suzie Q <suzie@shopping.example.net>\r\n",
        "Subject: Is dinner ready?\r\n",
        "Date: Fri, 11 Jul 2003 21:00:37 -0700 (PDT)\r\n",
        "Message-ID: <20030712040037.46341.5F8J@football.example.com>\r\n",
        "\r\n",
        "Hi.\r\n",
        "\r\n",
        "We lost the game. Are you hungry yet?\r\n",
        "\r\n",
        "Joe.\r\n",
    );
    let resolver = MockResolver::new();
    script_key(
        &resolver,
        "brisbane",
        "example.com",
        "v=DKIM1; p=MIGfMA0GCSqGSIb3DQEBAQUAA4GNADCBiQKBgQDwIRP/UC3SBsEmGqZ9ZJW3/DkM\
         oGeLnQg1fWn7/zYtIxN2SnFCjxOCKG9v3b4jYfcTNh5ijSsq631uBItLa7od+v/RtdC2UzJ1lWT947qR+Rcac2gb\
         to/NMqJ0fzfVjH4OuKhitdY9tf6mcwGjaNBcWToIMmPSPDdQPNUYckcQ2QIDAQAB",
    );
    script_no_dmarc(&resolver, "football.example.com");
    script_no_dmarc(&resolver, "example.com");
    let outcome = verify(message.as_bytes(), &resolver).await;
    assert_eq!(outcome.signatures.len(), 1, "outcome: {outcome:?}");
    match &outcome.signatures[0] {
        SignatureOutcome::Pass(details) => {
            assert_eq!(details.domain, "example.com");
            assert_eq!(details.selector, "brisbane");
            assert_eq!(details.key_bits, Some(1024));
        }
        other => panic!("expected Pass, got {other:?}"),
    }
    // From domain football.example.com is a subdomain of d=example.com.
    assert_eq!(
        outcome.summary,
        VerificationSummary::AlignedPass {
            dmarc: DmarcOutcome::NoPolicy,
            signer_domains: vec!["example.com".to_string()],
        }
    );
}

#[tokio::test]
async fn crlf_message_keeps_a_stray_bare_lf_in_the_body() {
    // The signer hashed the bare LF as content; converting it to CRLF
    // would turn a valid signature into a body-hash mismatch warning.
    let key = ed_key(7);
    let opts = SignOptions::new("example.com");
    let message = sign_message(
        &base_headers("joe@example.com"),
        "line one\r\nhas a bare\nLF inside\r\n",
        &TestKey::Ed(&key),
        &opts,
    );
    let resolver = MockResolver::new();
    script_key(
        &resolver,
        &opts.selector,
        "example.com",
        &ed_key_record(&key),
    );
    script_no_dmarc(&resolver, "example.com");
    let outcome = verify(&message, &resolver).await;
    assert!(
        matches!(outcome.signatures.first(), Some(SignatureOutcome::Pass(_))),
        "outcome: {outcome:?}"
    );
}

#[tokio::test]
async fn rfc8463_appendix_a_vector_passes_both_signatures() {
    // RFC 8463 Appendix A.3: one ed25519-sha256 and one rsa-sha256
    // (1024-bit) signature, relaxed/relaxed, with over-signed From, Subject
    // and Date and spaces around the h= separators. The Ed25519 signature
    // only verifies over the SHA-256 hash of the header data (RFC 8463
    // section 3). Only the RFC's public keys are used here.
    let message = concat!(
        "DKIM-Signature: v=1; a=ed25519-sha256; c=relaxed/relaxed;\r\n",
        " d=football.example.com; i=@football.example.com;\r\n",
        " q=dns/txt; s=brisbane; t=1528637909; h=from : to :\r\n",
        " subject : date : message-id : from : subject : date;\r\n",
        " bh=2jUSOH9NhtVGCQWNr9BrIAPreKQjO6Sn7XIkfJVOzv8=;\r\n",
        " b=/gCrinpcQOoIfuHNQIbq4pgh9kyIK3AQUdt9OdqQehSwhEIug4D11Bus\r\n",
        " Fa3bT3FY5OsU7ZbnKELq+eXdp1Q1Dw==\r\n",
        "DKIM-Signature: v=1; a=rsa-sha256; c=relaxed/relaxed;\r\n",
        " d=football.example.com; i=@football.example.com;\r\n",
        " q=dns/txt; s=test; t=1528637909; h=from : to : subject :\r\n",
        " date : message-id : from : subject : date;\r\n",
        " bh=2jUSOH9NhtVGCQWNr9BrIAPreKQjO6Sn7XIkfJVOzv8=;\r\n",
        " b=F45dVWDfMbQDGHJFlXUNB2HKfbCeLRyhDXgFpEL8GwpsRe0IeIixNTe3\r\n",
        " DhCVlUrSjV4BwcVcOF6+FF3Zo9Rpo1tFOeS9mPYQTnGdaSGsgeefOsk2Jz\r\n",
        " dA+L10TeYt9BgDfQNZtKdN1WO//KgIqXP7OdEFE4LjFYNcUxZQ4FADY+8=\r\n",
        "From: Joe SixPack <joe@football.example.com>\r\n",
        "To: Suzie Q <suzie@shopping.example.net>\r\n",
        "Subject: Is dinner ready?\r\n",
        "Date: Fri, 11 Jul 2003 21:00:37 -0700 (PDT)\r\n",
        "Message-ID: <20030712040037.46341.5F8J@football.example.com>\r\n",
        "\r\n",
        "Hi.\r\n",
        "\r\n",
        "We lost the game.  Are you hungry yet?\r\n",
        "\r\n",
        "Joe.\r\n",
        "\r\n",
    );
    let resolver = MockResolver::new();
    script_key(
        &resolver,
        "brisbane",
        "football.example.com",
        "v=DKIM1; k=ed25519; p=11qYAYKxCrfVS/7TyWQHOg7hcvPapiMlrwIaaPcHURo=",
    );
    script_key(
        &resolver,
        "test",
        "football.example.com",
        concat!(
            "v=DKIM1; k=rsa; p=MIGfMA0GCSqGSIb3DQEBAQUAA4GNADCBiQKBgQDkHlOQoBTzWR",
            "iGs5V6NpP3idY6Wk08a5qhdR6wy5bdOKb2jLQiY/J16JYi0Qvx/byYzCNb3W91y3FutAC",
            "DfzwQ/BC/e/8uBsCR+yz1Lxj+PL6lHvqMKrM3rG4hstT5QjvHO9PzoxZyVYLzBfO2EeC3",
            "Ip3G+2kryOTIKT+l/K4w3QIDAQAB",
        ),
    );
    script_no_dmarc(&resolver, "football.example.com");
    script_no_dmarc(&resolver, "example.com");
    let outcome = verify(message.as_bytes(), &resolver).await;
    assert_eq!(outcome.signatures.len(), 2, "outcome: {outcome:?}");
    for (signature, selector) in outcome.signatures.iter().zip(["brisbane", "test"]) {
        match signature {
            SignatureOutcome::Pass(details) => assert_eq!(details.selector, selector),
            other => panic!("expected Pass for {selector}, got {other:?}"),
        }
    }
    assert!(
        matches!(outcome.summary, VerificationSummary::AlignedPass { .. }),
        "outcome: {outcome:?}"
    );
}

#[tokio::test]
async fn dmarc_dns_error_is_unavailable_not_no_policy() {
    // A failed _dmarc lookup leaves adkim unknown: report it as retryable
    // rather than as "no policy", which a caller would persist as final.
    let opts = SignOptions::new("example.com");
    let (message, key) = signed_ed_message("joe@example.com", &opts);
    let resolver = MockResolver::new();
    script_key(
        &resolver,
        &opts.selector,
        "example.com",
        &ed_key_record(&key),
    );
    resolver.error(&dns_name("_dmarc.example.com"), DnsError::Timeout);
    let outcome = verify(&message, &resolver).await;
    assert!(
        matches!(
            outcome.summary,
            VerificationSummary::AlignedPass {
                dmarc: DmarcOutcome::Unavailable,
                ..
            }
        ),
        "outcome: {outcome:?}"
    );
    assert_eq!(outcome.dmarc_policy, None);
}
