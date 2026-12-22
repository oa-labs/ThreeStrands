//! Tests for the S/MIME module. Fixture-backed cases use the committed
//! LibreSSL artifacts in `fixtures/` (see its README); algorithm cases
//! LibreSSL cannot produce are built here with rcgen certificates and
//! manual CMS construction.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ::cms::cert::{CertificateChoices, IssuerAndSerialNumber};
use ::cms::content_info::{CmsVersion, ContentInfo};
use ::cms::der::asn1::{Any, AnyRef, ObjectIdentifier, OctetString, SetOfVec};
use ::cms::der::{Decode, Encode};
use ::cms::signed_data::{
    CertificateSet, EncapsulatedContentInfo, SignedData, SignerIdentifier, SignerInfo, SignerInfos,
};
use ::cms::spki::AlgorithmIdentifierOwned;
use base64::Engine as _;
use sha2::Digest as _;
use x509_cert::attr::Attribute;
use x509_cert::ext::pkix::SubjectKeyIdentifier;
use x509_cert::time::Time;
use x509_cert::Certificate;

use super::detect;
use super::trust::{MockTrustVerifier, TrustResult};
use super::*;

const DETACHED_RSA: &[u8] = include_bytes!("fixtures/detached-rsa.eml");
const DETACHED_EC: &[u8] = include_bytes!("fixtures/detached-ec-p256.eml");
const DETACHED_TLS: &[u8] = include_bytes!("fixtures/detached-tls-eku.eml");
const DETACHED_RSA1024: &[u8] = include_bytes!("fixtures/detached-rsa1024.eml");
const OPAQUE_RSA: &[u8] = include_bytes!("fixtures/opaque-rsa.eml");
const ENVELOPED: &[u8] = include_bytes!("fixtures/enveloped.eml");
/// Signed by a leaf whose key uses explicit EC curve parameters (generated
/// before the script switched to named-curve encoding). Not regenerated.
const DETACHED_EC_EXPLICIT: &[u8] = include_bytes!("fixtures/detached-ec-explicit-params.eml");

fn trusted() -> MockTrustVerifier {
    MockTrustVerifier::trusted()
}

fn verify_with(raw: &[u8], trust: &MockTrustVerifier, now: SystemTime) -> VerificationReport {
    verify(raw, trust, now, true)
}

/// A `now` inside the committed fixtures' validity window. Fixtures
/// are generated with 36,500-day validity from generation time, so the
/// machine clock at test time is inside it.
fn fixture_now() -> SystemTime {
    SystemTime::now()
}

fn replace_once(haystack: &[u8], from: &[u8], to: &[u8]) -> Vec<u8> {
    assert_eq!(from.len(), to.len(), "test replacements keep length");
    let pos = haystack
        .windows(from.len())
        .position(|window| window == from)
        .expect("needle present in fixture");
    let mut out = haystack.to_vec();
    out[pos..pos + to.len()].copy_from_slice(to);
    out
}

fn leaf_metadata(raw: &[u8]) -> SignerCertificateMetadata {
    let report = verify_with(raw, &trusted(), fixture_now());
    report.signers[0]
        .certificate
        .clone()
        .expect("signer certificate present")
}

#[test]
fn detached_rsa_fixture_is_trusted() {
    let report = verify_with(DETACHED_RSA, &trusted(), fixture_now());
    assert_eq!(report.kind, SmimeKind::DetachedSigned);
    assert_eq!(report.outcome, SmimeOutcome::Trusted);
    assert_eq!(report.signers.len(), 1);
    let signer = &report.signers[0];
    assert_eq!(signer.outcome, SmimeOutcome::Trusted);
    assert_eq!(signer.digest_algorithm, "SHA-256");
    assert_eq!(signer.signature_algorithm, "RSASSA-PKCS1-v1_5");
    assert!(signer.signing_time.is_some());
    let cert = signer.certificate.as_ref().expect("metadata present");
    assert_eq!(cert.san_emails, vec!["alice@example.com".to_string()]);
    assert!(cert.subject.contains("Alice Example"), "{}", cert.subject);
    assert!(cert.issuer.contains("Intermediate"), "{}", cert.issuer);
    assert_eq!(cert.sha256_fingerprint.len(), 64);
    assert!(cert
        .sha256_fingerprint
        .chars()
        .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
    // The leaf DER rides along for trusted-sender harvest, and the
    // fingerprint is its SHA-256.
    let der = signer.certificate_der.as_ref().expect("leaf DER present");
    assert!(!der.is_empty());
    assert_eq!(
        cert.sha256_fingerprint,
        hex::encode(sha2::Sha256::digest(der))
    );
}

#[test]
fn detached_ec_fixture_is_trusted() {
    let report = verify_with(DETACHED_EC, &trusted(), fixture_now());
    assert_eq!(report.kind, SmimeKind::DetachedSigned);
    assert_eq!(report.outcome, SmimeOutcome::Trusted, "{report:?}");
    assert!(
        report.signers[0].signature_algorithm.contains("ECDSA"),
        "{}",
        report.signers[0].signature_algorithm
    );
}

#[test]
fn explicit_ec_curve_parameters_are_refused() {
    // RFC 5480: certificates MUST NOT use explicit curve parameters
    // (the CurveBall spoofing vector). Refused as malformed, not trusted.
    let report = verify_with(DETACHED_EC_EXPLICIT, &trusted(), fixture_now());
    assert_eq!(report.kind, SmimeKind::DetachedSigned);
    assert_eq!(report.outcome, SmimeOutcome::Malformed, "{report:?}");
}

#[test]
fn opaque_fixture_is_trusted_and_unwraps() {
    let report = verify_with(OPAQUE_RSA, &trusted(), fixture_now());
    assert_eq!(report.kind, SmimeKind::OpaqueSigned);
    assert_eq!(report.outcome, SmimeOutcome::Trusted);

    let inner = unwrap_opaque(OPAQUE_RSA).expect("opaque unwrap");
    let inner_text = String::from_utf8_lossy(&inner);
    assert!(inner_text.contains("Opaque plain body."), "{inner_text}");
    assert!(inner_text.contains("text/html"), "{inner_text}");

    let raw = opaque_to_raw_message(OPAQUE_RSA, "fixture-opaque", vec!["INBOX".into()])
        .expect("inner converts to RawMessage");
    let normalized = crate::mime::normalize(&raw).expect("inner normalizes");
    assert_eq!(normalized.subject, "Opaque S/MIME fixture");
    assert!(normalized.body_text.contains("Opaque plain body."));
    assert!(normalized.body_html.contains("<p>Opaque"));
}

#[test]
fn ingest_helper_unwraps_opaque_and_marks_it() {
    let raw = to_raw_message_for_ingest(OPAQUE_RSA, "ingest-opaque", vec!["INBOX".into()])
        .expect("opaque fixture ingests");
    assert!(raw.smime_unwrapped);
    let normalized = crate::mime::normalize(&raw).expect("inner normalizes");
    assert_eq!(normalized.subject, "Opaque S/MIME fixture");
    assert!(normalized.body_text.contains("Opaque plain body."));
}

#[test]
fn ingest_helper_falls_back_to_the_plain_parse_when_unwrap_fails() {
    // Declared opaque-signed, but the body is not a CMS blob: the plain
    // parse shows the message exactly as before this stage.
    let broken: &[u8] = b"From: Alice Example <alice@example.com>\r\n\
To: Bob <bob@example.com>\r\nSubject: Broken opaque\r\n\
Content-Type: application/pkcs7-mime; smime-type=signed-data\r\n\
Content-Transfer-Encoding: base64\r\n\r\n!!!not-a-cms-blob!!!\r\n";
    assert_eq!(detect::detect(broken), SmimeKind::OpaqueSigned);
    let raw = to_raw_message_for_ingest(broken, "ingest-broken", vec![])
        .expect("plain parse still succeeds");
    assert!(!raw.smime_unwrapped);
    assert_eq!(raw.payload.mime_type, "application/pkcs7-mime");

    // Ordinary mail is never marked.
    let plain: &[u8] = b"From: Alice <alice@example.com>\r\nSubject: Hi\r\n\r\nbody\r\n";
    let raw = to_raw_message_for_ingest(plain, "ingest-plain", vec![]).expect("plain ingests");
    assert!(!raw.smime_unwrapped);
}

#[test]
fn enveloped_fixture_is_detected_not_verified() {
    assert_eq!(detect::detect(ENVELOPED), SmimeKind::Encrypted);
    let report = verify_with(ENVELOPED, &trusted(), fixture_now());
    assert_eq!(report.kind, SmimeKind::Encrypted);
    assert_eq!(report.outcome, SmimeOutcome::UnsupportedEncrypted);
    assert_eq!(unwrap_opaque(ENVELOPED), Err(SmimeError::Encrypted));
}

#[test]
fn tls_eku_fixture_fails_usage_policy() {
    let report = verify_with(DETACHED_TLS, &trusted(), fixture_now());
    assert_eq!(report.outcome, SmimeOutcome::WrongUsage);
    assert_eq!(report.signers[0].outcome, SmimeOutcome::WrongUsage);
}

#[test]
fn rsa1024_fixture_is_weak_not_trusted() {
    let report = verify_with(DETACHED_RSA1024, &trusted(), fixture_now());
    assert_eq!(report.outcome, SmimeOutcome::WeakAlgorithm);
}

#[test]
fn tampered_body_is_invalid_signature() {
    let tampered = replace_once(DETACHED_RSA, b"Second line.", b"Second LINE.");
    let report = verify_with(&tampered, &trusted(), fixture_now());
    assert_eq!(report.outcome, SmimeOutcome::InvalidSignature);
    assert!(report.outcome.is_strong_warning());
}

#[test]
fn tampered_signed_part_header_is_invalid_signature() {
    // The first charset occurrence sits inside the signed part 1.
    let tampered = replace_once(DETACHED_RSA, b"charset=utf-8", b"charset=utf-9");
    let report = verify_with(&tampered, &trusted(), fixture_now());
    assert_eq!(report.outcome, SmimeOutcome::InvalidSignature);
}

#[test]
fn nested_signed_part_is_not_smime() {
    let mut nested = Vec::new();
    nested.extend_from_slice(
        b"From: Alice Example <alice@example.com>\r\n\
Content-Type: multipart/mixed; boundary=\"outer\"\r\n\r\n\
--outer\r\nContent-Type: text/plain\r\n\r\nsee attached signed message\r\n\
--outer\r\nContent-Type: message/rfc822\r\n\r\n",
    );
    nested.extend_from_slice(DETACHED_RSA);
    nested.extend_from_slice(b"\r\n--outer--\r\n");
    assert_eq!(detect::detect(&nested), SmimeKind::NotSmime);
    let report = verify_with(&nested, &trusted(), fixture_now());
    assert_eq!(report.outcome, SmimeOutcome::NotSmime);
}

#[test]
fn lf_only_stored_message_retries_with_crlf() {
    let mut lf_only = Vec::with_capacity(DETACHED_RSA.len());
    let mut i = 0usize;
    while i < DETACHED_RSA.len() {
        if DETACHED_RSA[i] == b'\r' && DETACHED_RSA.get(i + 1) == Some(&b'\n') {
            i += 1;
            continue;
        }
        lf_only.push(DETACHED_RSA[i]);
        i += 1;
    }
    // Sanity: the conversion really left bare LFs everywhere.
    assert!(detect::has_bare_lf(&lf_only));
    let report = verify_with(&lf_only, &trusted(), fixture_now());
    assert_eq!(report.outcome, SmimeOutcome::Trusted);
}

#[test]
fn expired_at_now_despite_old_signing_time() {
    let cert = leaf_metadata(DETACHED_RSA);
    let report = verify_with(
        DETACHED_RSA,
        &trusted(),
        cert.not_after + Duration::from_secs(86_400),
    );
    assert_eq!(report.outcome, SmimeOutcome::Expired);
    let signing_time = report.signers[0].signing_time.expect("signingTime present");
    assert!(signing_time < cert.not_after, "signingTime predates expiry");

    let before = cert
        .not_before
        .checked_sub(Duration::from_secs(86_400))
        .expect("not_before after epoch");
    let early = verify_with(DETACHED_RSA, &trusted(), before);
    assert_eq!(early.outcome, SmimeOutcome::Expired);
}

#[test]
fn trust_store_outcomes_pass_through() {
    let untrusted = verify_with(
        DETACHED_RSA,
        &MockTrustVerifier::new(TrustResult::UntrustedIssuer),
        fixture_now(),
    );
    assert_eq!(untrusted.outcome, SmimeOutcome::UntrustedIssuer);

    let unavailable = verify_with(
        DETACHED_RSA,
        &MockTrustVerifier::new(TrustResult::Unavailable),
        fixture_now(),
    );
    assert_eq!(unavailable.outcome, SmimeOutcome::TrustUnavailable);
}

#[test]
fn opaque_without_smime_type_uses_heuristic() {
    let mut rebuilt = OPAQUE_RSA.to_vec();
    let needle = b"; smime-type=signed-data; name=\"smime.p7m\"";
    let pos = rebuilt
        .windows(needle.len())
        .position(|w| w == needle)
        .expect("smime-type param present");
    rebuilt.drain(pos..pos + needle.len());
    assert_eq!(detect::detect(&rebuilt), SmimeKind::OpaqueSigned);
    let report = verify_with(&rebuilt, &trusted(), fixture_now());
    assert_eq!(report.outcome, SmimeOutcome::Trusted);
}

#[test]
fn content_type_params_are_case_insensitive() {
    let mut raw = DETACHED_RSA.to_vec();
    let needle = b"Content-Type: multipart/signed; protocol=\"application/pkcs7-signature\"";
    let pos = raw
        .windows(needle.len())
        .position(|w| w == needle)
        .expect("content-type present");
    raw.splice(
        pos..pos + needle.len(),
        b"content-type: Multipart/Signed; PROTOCOL=\"Application/Pkcs7-Signature\""
            .iter()
            .copied(),
    );
    assert_eq!(detect::detect(&raw), SmimeKind::DetachedSigned);
    let report = verify_with(&raw, &trusted(), fixture_now());
    assert_eq!(report.outcome, SmimeOutcome::Trusted);
}

// ---------------------------------------------------------------------------
// Test-code CMS builder for algorithms LibreSSL fixtures do not cover.
// Certificates come from rcgen (test-only dependency); signatures are
// produced by the rcgen key itself, or by the `rsa` crate for
// PSS/SHA-1/MD5 signing.
// ---------------------------------------------------------------------------

const OID_ID_DATA: &str = "1.2.840.113549.1.7.1";
const OID_ID_SIGNED_DATA: &str = "1.2.840.113549.1.7.2";
const OID_SHA256: &str = "2.16.840.1.101.3.4.2.1";
const OID_SHA384: &str = "2.16.840.1.101.3.4.2.2";
const OID_SHA512: &str = "2.16.840.1.101.3.4.2.3";
const OID_SHA1: &str = "1.3.14.3.2.26";
const OID_MD5: &str = "1.2.840.113549.2.5";
const OID_SHA256_WITH_RSA: &str = "1.2.840.113549.1.1.11";
const OID_SHA1_WITH_RSA: &str = "1.2.840.113549.1.1.5";
const OID_MD5_WITH_RSA: &str = "1.2.840.113549.1.1.4";
const OID_ID_RSASSA_PSS: &str = "1.2.840.113549.1.1.10";
const OID_EC_PUBLIC_KEY: &str = "1.2.840.10045.2.1";
const OID_ED25519: &str = "1.3.101.112";

fn oid(text: &str) -> ObjectIdentifier {
    text.parse().expect("valid test OID")
}

fn any_of<T: Encode>(value: &T) -> Any {
    let der = value.to_der().expect("test DER encodes");
    Any::from(AnyRef::try_from(der.as_slice()).expect("test DER parses as AnyRef"))
}

fn alg_id(oid_text: &str, null_params: bool) -> AlgorithmIdentifierOwned {
    AlgorithmIdentifierOwned {
        oid: oid(oid_text),
        parameters: null_params.then(Any::null),
    }
}

fn test_digest(oid_text: &str, data: &[u8]) -> Vec<u8> {
    match oid_text {
        OID_SHA256 => sha2::Sha256::digest(data).to_vec(),
        OID_SHA384 => sha2::Sha384::digest(data).to_vec(),
        OID_SHA512 => sha2::Sha512::digest(data).to_vec(),
        OID_SHA1 => sha1::Sha1::digest(data).to_vec(),
        OID_MD5 => md5::Md5::digest(data).to_vec(),
        other => panic!("unexpected test digest OID {other}"),
    }
}

fn at(secs: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(secs)
}

struct CertOpts {
    san_email: Option<String>,
    subject_email: Option<String>,
    eku_email_protection: bool,
    key_usage: Vec<rcgen::KeyUsagePurpose>,
    not_before: SystemTime,
    not_after: SystemTime,
}

fn default_cert_opts(email: &str) -> CertOpts {
    CertOpts {
        san_email: Some(email.to_string()),
        subject_email: None,
        eku_email_protection: true,
        key_usage: vec![
            rcgen::KeyUsagePurpose::DigitalSignature,
            rcgen::KeyUsagePurpose::ContentCommitment,
        ],
        not_before: at(1_700_000_000),
        not_after: at(2_000_000_000),
    }
}

fn make_cert(key: &rcgen::KeyPair, opts: &CertOpts) -> Certificate {
    use rcgen::{CertificateParams, DnType, ExtendedKeyUsagePurpose, SanType};
    let mut params = CertificateParams::new(vec![]).expect("rcgen params");
    params.not_before = opts.not_before.into();
    params.not_after = opts.not_after.into();
    params.distinguished_name = rcgen::DistinguishedName::new();
    params
        .distinguished_name
        .push(DnType::CommonName, "Test Signer");
    if let Some(email) = &opts.subject_email {
        params.distinguished_name.push(
            DnType::CustomDnType(vec![1, 2, 840, 113549, 1, 9, 1]),
            email.as_str(),
        );
    }
    params.subject_alt_names = opts
        .san_email
        .iter()
        .map(|email| SanType::Rfc822Name(email.as_str().try_into().expect("IA5 SAN")))
        .collect();
    params.key_usages = opts.key_usage.clone();
    // Fixed SubjectKeyIdentifier so SMIME SKI signer identification
    // has a cert-side value to match (rcgen self-signed certs omit SKI).
    params
        .custom_extensions
        .push(rcgen::CustomExtension::from_oid_content(
            &[2, 5, 29, 14],
            OctetString::new(&[7u8; 20][..])
                .expect("SKI octet string")
                .to_der()
                .expect("SKI encodes"),
        ));
    params.extended_key_usages = if opts.eku_email_protection {
        vec![ExtendedKeyUsagePurpose::EmailProtection]
    } else {
        vec![ExtendedKeyUsagePurpose::ServerAuth]
    };
    let cert = params.self_signed(key).expect("rcgen self-signed cert");
    Certificate::from_der(cert.der()).expect("rcgen cert parses")
}

struct CmsOpts {
    digest_oid: &'static str,
    sig_oid: &'static str,
    sig_params: Option<Any>,
    with_attrs: bool,
    content_type_oid: &'static str,
    message_digest_override: Option<Vec<u8>>,
    signing_time: Option<SystemTime>,
    include_cert: bool,
    sid: SidChoice,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SidChoice {
    IssuerAndSerial,
    OwnKeyIdentifier,
    ForeignKeyIdentifier,
}

impl Default for CmsOpts {
    fn default() -> Self {
        Self {
            digest_oid: OID_SHA256,
            sig_oid: OID_SHA256_WITH_RSA,
            sig_params: None,
            with_attrs: true,
            content_type_oid: OID_ID_DATA,
            message_digest_override: None,
            signing_time: Some(at(1_800_000_000)),
            include_cert: true,
            sid: SidChoice::IssuerAndSerial,
        }
    }
}

/// Build a one-signer CMS `ContentInfo` DER. `sign` is called with the
/// DER SET OF signed attributes (or the raw content, when
/// `with_attrs` is false) and must return the signature bytes.
fn build_cms_der(
    cert: &Certificate,
    content: &[u8],
    opaque: bool,
    opts: &CmsOpts,
    sign: &dyn Fn(&[u8]) -> Vec<u8>,
) -> Vec<u8> {
    let digest_alg = alg_id(opts.digest_oid, true);
    let signed_attrs: (Option<SetOfVec<Attribute>>, Vec<u8>) = if opts.with_attrs {
        let digest = opts
            .message_digest_override
            .clone()
            .unwrap_or_else(|| test_digest(opts.digest_oid, content));
        let mut attrs = vec![
            Attribute {
                oid: oid("1.2.840.113549.1.9.3"),
                values: SetOfVec::try_from(vec![any_of(&oid(opts.content_type_oid))])
                    .expect("attribute values"),
            },
            Attribute {
                oid: oid("1.2.840.113549.1.9.4"),
                values: SetOfVec::try_from(vec![any_of(
                    &OctetString::new(digest.as_slice()).expect("digest octet string"),
                )])
                .expect("attribute values"),
            },
        ];
        if let Some(when) = opts.signing_time {
            let time = Time::try_from(when).expect("signing time converts");
            attrs.push(Attribute {
                oid: oid("1.2.840.113549.1.9.5"),
                values: SetOfVec::try_from(vec![any_of(&time)]).expect("attribute values"),
            });
        }
        let set: SetOfVec<Attribute> = SetOfVec::try_from(attrs).expect("signed attributes set");
        let signature = sign(&set.to_der().expect("attrs encode"));
        (Some(set), signature)
    } else {
        (None, sign(content))
    };
    let (signed_attrs_field, signature) = signed_attrs;

    let sid = match opts.sid {
        SidChoice::IssuerAndSerial => {
            SignerIdentifier::IssuerAndSerialNumber(IssuerAndSerialNumber {
                issuer: cert.tbs_certificate().issuer().clone(),
                serial_number: cert.tbs_certificate().serial_number().clone(),
            })
        }
        SidChoice::OwnKeyIdentifier => {
            let (_, ski) = cert
                .tbs_certificate()
                .get_extension::<SubjectKeyIdentifier>()
                .expect("SKI extension parses")
                .expect("rcgen cert carries a SubjectKeyIdentifier");
            SignerIdentifier::SubjectKeyIdentifier(ski)
        }
        SidChoice::ForeignKeyIdentifier => SignerIdentifier::SubjectKeyIdentifier(
            SubjectKeyIdentifier(OctetString::new(&[9u8; 20][..]).expect("ski octet string")),
        ),
    };
    let signer = SignerInfo {
        version: CmsVersion::V1,
        sid,
        digest_alg: digest_alg.clone(),
        signed_attrs: signed_attrs_field,
        signature_algorithm: AlgorithmIdentifierOwned {
            oid: oid(opts.sig_oid),
            parameters: opts.sig_params.clone(),
        },
        signature: OctetString::new(signature.as_slice()).expect("signature octet string"),
        unsigned_attrs: None,
    };
    let econtent = if opaque {
        Some(any_of(
            &OctetString::new(content).expect("content octet string"),
        ))
    } else {
        None
    };
    let signed_data = SignedData {
        version: CmsVersion::V1,
        digest_algorithms: SetOfVec::try_from(vec![digest_alg]).expect("digest set"),
        encap_content_info: EncapsulatedContentInfo {
            econtent_type: oid(OID_ID_DATA),
            econtent,
        },
        certificates: opts.include_cert.then(|| {
            CertificateSet::try_from(vec![CertificateChoices::Certificate(cert.clone())])
                .expect("certificate set")
        }),
        crls: None,
        signer_infos: SignerInfos::try_from(vec![signer]).expect("signer infos"),
    };
    let info = ContentInfo {
        content_type: oid(OID_ID_SIGNED_DATA),
        content: any_of(&signed_data),
    };
    info.to_der().expect("ContentInfo encodes")
}

fn base64_wrapped(data: &[u8]) -> Vec<u8> {
    let encoded = base64::engine::general_purpose::STANDARD.encode(data);
    let mut out = Vec::new();
    for chunk in encoded.as_bytes().chunks(64) {
        out.extend_from_slice(chunk);
        out.extend_from_slice(b"\r\n");
    }
    out
}

const TEST_CONTENT_ENTITY: &[u8] = b"Content-Type: text/plain; charset=utf-8\r\n\
Content-Transfer-Encoding: 7bit\r\n\r\nHello signed world.";

fn build_detached(from_email: &str, content_entity: &[u8], cms_der: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(
        format!(
            "From: Test Signer <{from_email}>\r\n\
To: Bob <bob@example.com>\r\n\
Subject: Test detached\r\n\
Date: Thu, 01 Jan 2026 12:00:00 +0000\r\n\
Message-ID: <test-detached@fixtures.invalid>\r\n\
MIME-Version: 1.0\r\n\
Content-Type: multipart/signed; protocol=\"application/pkcs7-signature\"; \
micalg=sha-256; boundary=\"test-boundary\"\r\n\r\n\
--test-boundary\r\n"
        )
        .as_bytes(),
    );
    out.extend_from_slice(content_entity);
    out.extend_from_slice(b"\r\n--test-boundary\r\n");
    out.extend_from_slice(
        b"Content-Type: application/pkcs7-signature; name=\"smime.p7s\"\r\n\
Content-Transfer-Encoding: base64\r\n\
Content-Disposition: attachment; filename=\"smime.p7s\"\r\n\r\n",
    );
    out.extend_from_slice(&base64_wrapped(cms_der));
    out.extend_from_slice(b"--test-boundary--\r\n");
    out
}

fn build_opaque(from_email: &str, inner: &[u8], cms_der: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(
        format!(
            "From: Test Signer <{from_email}>\r\n\
To: Bob <bob@example.com>\r\n\
Subject: Test opaque\r\n\
Date: Thu, 01 Jan 2026 12:00:00 +0000\r\n\
Message-ID: <test-opaque@fixtures.invalid>\r\n\
MIME-Version: 1.0\r\n\
Content-Type: application/pkcs7-mime; smime-type=signed-data; name=\"smime.p7m\"\r\n\
Content-Transfer-Encoding: base64\r\n\
Content-Disposition: attachment; filename=\"smime.p7m\"\r\n\r\n"
        )
        .as_bytes(),
    );
    out.extend_from_slice(&base64_wrapped(cms_der));
    let _ = inner;
    out
}

fn rcgen_signer<'a>(key: &'a rcgen::KeyPair) -> impl Fn(&[u8]) -> Vec<u8> + 'a {
    use rcgen::SigningKey as _;
    move |msg| key.sign(msg).expect("rcgen signing")
}

fn test_now() -> SystemTime {
    at(1_900_000_000)
}

/// One shared RSA-2048 key for the RSA test-code cases. rcgen cannot
/// generate RSA keys in this build (KeyGenerationUnavailable), so the
/// key is generated once with the `rsa` crate from a fixed seed and
/// handed to rcgen as PKCS#8. Test-only material, generated in-process.
fn shared_rsa_key() -> &'static rcgen::KeyPair {
    use rand::SeedableRng as _;
    use rsa::pkcs8::EncodePrivateKey as _;
    static KEY: std::sync::OnceLock<rcgen::KeyPair> = std::sync::OnceLock::new();
    KEY.get_or_init(|| {
        let mut rng = rand::rngs::StdRng::seed_from_u64(0x5eed_5eed);
        let private = rsa::PrivateKey::new(&mut rng, 2048).expect("test RSA 2048 key");
        let der = private.to_pkcs8_der().expect("test RSA PKCS#8");
        let pkcs8 = <_>::from(der.as_bytes());
        rcgen::KeyPair::from_pkcs8_der_and_sign_algo(&pkcs8, &rcgen::PKCS_RSA_SHA256)
            .expect("rcgen accepts the test RSA key")
    })
}

fn rsa_private_key(key: &rcgen::KeyPair) -> rsa::PrivateKey {
    use rsa::pkcs8::DecodePrivateKey as _;
    rsa::PrivateKey::from_pkcs8_der(&key.serialize_der()).expect("rcgen RSA key parses")
}

const SHA1_DIGEST_INFO_PREFIX: &[u8] = &[
    0x30, 0x21, 0x30, 0x09, 0x06, 0x05, 0x2b, 0x0e, 0x03, 0x02, 0x1a, 0x05, 0x00, 0x04, 0x14,
];
const MD5_DIGEST_INFO_PREFIX: &[u8] = &[
    0x30, 0x20, 0x30, 0x0c, 0x06, 0x08, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x02, 0x05, 0x05, 0x00,
    0x04, 0x10,
];

fn rsa_pkcs1v15_unprefixed_signer<D>(
    key: &rcgen::KeyPair,
    prefix: &'static [u8],
) -> impl Fn(&[u8]) -> Vec<u8>
where
    D: sha2::Digest,
{
    use rsa::signature::hazmat::PrehashSigner as _;
    let signing = rsa::pkcs1v15::SigningKey::<D>::new_unprefixed(rsa_private_key(key));
    move |msg| {
        let mut prehash = prefix.to_vec();
        prehash.extend_from_slice(&D::digest(msg));
        let sig = signing.sign_prehash(&prehash).expect("test RSA signing");
        Box::<[u8]>::from(sig).to_vec()
    }
}

fn pss_params_any(hash_oid: &str, mgf_hash_oid: &str, salt_len: u8) -> Any {
    use rsa::pkcs1::{RsaPssParamsOwned, TrailerField};
    let params = RsaPssParamsOwned {
        hash: alg_id(hash_oid, true),
        mask_gen: ::cms::spki::AlgorithmIdentifier {
            oid: oid("1.2.840.113549.1.1.8"),
            parameters: Some(alg_id(mgf_hash_oid, true)),
        },
        salt_len,
        trailer_field: TrailerField::BC,
    };
    any_of(&params)
}

fn detached_with_rcgen(
    key: &rcgen::KeyPair,
    cert_opts: &CertOpts,
    cms_opts: &CmsOpts,
    from_email: &str,
    sign: &dyn Fn(&[u8]) -> Vec<u8>,
) -> Vec<u8> {
    let cert = make_cert(key, cert_opts);
    let cms_der = build_cms_der(&cert, TEST_CONTENT_ENTITY, false, cms_opts, sign);
    build_detached(from_email, TEST_CONTENT_ENTITY, &cms_der)
}

#[test]
fn test_code_rsa_sha256_is_trusted() {
    let key = shared_rsa_key();
    let raw = detached_with_rcgen(
        &key,
        &default_cert_opts("alice@example.com"),
        &CmsOpts::default(),
        "alice@example.com",
        &rcgen_signer(&key),
    );
    let report = verify_with(&raw, &trusted(), test_now());
    assert_eq!(report.outcome, SmimeOutcome::Trusted, "{report:?}");
}

#[test]
fn test_code_rsa_without_signed_attrs_is_trusted() {
    let key = shared_rsa_key();
    let opts = CmsOpts {
        with_attrs: false,
        ..CmsOpts::default()
    };
    let raw = detached_with_rcgen(
        &key,
        &default_cert_opts("alice@example.com"),
        &opts,
        "alice@example.com",
        &rcgen_signer(&key),
    );
    let report = verify_with(&raw, &trusted(), test_now());
    assert_eq!(report.outcome, SmimeOutcome::Trusted, "{report:?}");
}

#[test]
fn test_code_ecdsa_p256_and_p384_are_trusted() {
    let key256 = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).expect("P-256 key");
    let opts256 = CmsOpts {
        sig_oid: OID_EC_PUBLIC_KEY,
        ..CmsOpts::default()
    };
    let raw = detached_with_rcgen(
        &key256,
        &default_cert_opts("alice@example.com"),
        &opts256,
        "alice@example.com",
        &rcgen_signer(&key256),
    );
    let report = verify_with(&raw, &trusted(), test_now());
    assert_eq!(report.outcome, SmimeOutcome::Trusted, "{report:?}");

    let key384 = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P384_SHA384).expect("P-384 key");
    let opts384 = CmsOpts {
        digest_oid: OID_SHA384,
        sig_oid: OID_EC_PUBLIC_KEY,
        ..CmsOpts::default()
    };
    let raw = detached_with_rcgen(
        &key384,
        &default_cert_opts("alice@example.com"),
        &opts384,
        "alice@example.com",
        &rcgen_signer(&key384),
    );
    let report = verify_with(&raw, &trusted(), test_now());
    assert_eq!(report.outcome, SmimeOutcome::Trusted, "{report:?}");
    assert_eq!(report.signers[0].digest_algorithm, "SHA-384");
}

#[test]
fn test_code_ed25519_is_trusted() {
    let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ED25519).expect("Ed25519 key");
    let opts = CmsOpts {
        digest_oid: OID_SHA512,
        sig_oid: OID_ED25519,
        ..CmsOpts::default()
    };
    let raw = detached_with_rcgen(
        &key,
        &default_cert_opts("alice@example.com"),
        &opts,
        "alice@example.com",
        &rcgen_signer(&key),
    );
    let report = verify_with(&raw, &trusted(), test_now());
    assert_eq!(report.outcome, SmimeOutcome::Trusted, "{report:?}");
    assert_eq!(report.signers[0].signature_algorithm, "Ed25519");
}

#[test]
fn test_code_pss_is_trusted_and_mgf_mismatch_is_malformed() {
    use rsa::signature::hazmat::RandomizedPrehashSigner as _;
    use rsa::signature::SignatureEncoding as _;
    let key = shared_rsa_key();
    let signing =
        rsa::pss::SigningKey::<sha2::Sha256>::new_with_salt_len(rsa_private_key(&key), 32);
    let sign = |msg: &[u8]| {
        use rand::SeedableRng as _;
        let mut rng = rand::rngs::StdRng::seed_from_u64(42);
        let digest = sha2::Sha256::digest(msg);
        let sig = signing
            .sign_prehash_with_rng(&mut rng, &digest)
            .expect("test PSS signing");
        sig.to_vec()
    };
    let opts = CmsOpts {
        sig_oid: OID_ID_RSASSA_PSS,
        sig_params: Some(pss_params_any(OID_SHA256, OID_SHA256, 32)),
        ..CmsOpts::default()
    };
    let raw = detached_with_rcgen(
        &key,
        &default_cert_opts("alice@example.com"),
        &opts,
        "alice@example.com",
        &sign,
    );
    let report = verify_with(&raw, &trusted(), test_now());
    assert_eq!(report.outcome, SmimeOutcome::Trusted, "{report:?}");

    let bad_opts = CmsOpts {
        sig_oid: OID_ID_RSASSA_PSS,
        sig_params: Some(pss_params_any(OID_SHA256, OID_SHA384, 32)),
        ..CmsOpts::default()
    };
    let raw = detached_with_rcgen(
        &key,
        &default_cert_opts("alice@example.com"),
        &bad_opts,
        "alice@example.com",
        &sign,
    );
    let report = verify_with(&raw, &trusted(), test_now());
    assert_eq!(report.outcome, SmimeOutcome::Malformed, "{report:?}");
}

#[test]
fn test_code_sha1_and_md5_are_weak() {
    let key = shared_rsa_key();

    let sha1_opts = CmsOpts {
        digest_oid: OID_SHA1,
        sig_oid: OID_SHA1_WITH_RSA,
        ..CmsOpts::default()
    };
    let sign_sha1 = rsa_pkcs1v15_unprefixed_signer::<sha1::Sha1>(&key, SHA1_DIGEST_INFO_PREFIX);
    let raw = detached_with_rcgen(
        &key,
        &default_cert_opts("alice@example.com"),
        &sha1_opts,
        "alice@example.com",
        &sign_sha1,
    );
    let report = verify_with(&raw, &trusted(), test_now());
    assert_eq!(report.outcome, SmimeOutcome::WeakAlgorithm, "{report:?}");

    let md5_opts = CmsOpts {
        digest_oid: OID_MD5,
        sig_oid: OID_MD5_WITH_RSA,
        ..CmsOpts::default()
    };
    let sign_md5 = rsa_pkcs1v15_unprefixed_signer::<md5::Md5>(&key, MD5_DIGEST_INFO_PREFIX);
    let raw = detached_with_rcgen(
        &key,
        &default_cert_opts("alice@example.com"),
        &md5_opts,
        "alice@example.com",
        &sign_md5,
    );
    let report = verify_with(&raw, &trusted(), test_now());
    assert_eq!(report.outcome, SmimeOutcome::WeakAlgorithm, "{report:?}");
}

#[test]
fn test_code_wrong_message_digest_attr_is_invalid() {
    let key = shared_rsa_key();
    let opts = CmsOpts {
        message_digest_override: Some(test_digest(OID_SHA256, b"some other content")),
        ..CmsOpts::default()
    };
    let raw = detached_with_rcgen(
        &key,
        &default_cert_opts("alice@example.com"),
        &opts,
        "alice@example.com",
        &rcgen_signer(&key),
    );
    let report = verify_with(&raw, &trusted(), test_now());
    assert_eq!(report.outcome, SmimeOutcome::InvalidSignature, "{report:?}");
}

#[test]
fn test_code_wrong_content_type_attr_is_invalid() {
    let key = shared_rsa_key();
    let opts = CmsOpts {
        content_type_oid: OID_ID_SIGNED_DATA,
        ..CmsOpts::default()
    };
    let raw = detached_with_rcgen(
        &key,
        &default_cert_opts("alice@example.com"),
        &opts,
        "alice@example.com",
        &rcgen_signer(&key),
    );
    let report = verify_with(&raw, &trusted(), test_now());
    assert_eq!(report.outcome, SmimeOutcome::InvalidSignature, "{report:?}");
}

#[test]
fn test_code_san_mismatch_is_email_mismatch() {
    let key = shared_rsa_key();
    let raw = detached_with_rcgen(
        &key,
        &default_cert_opts("bob@example.com"),
        &CmsOpts::default(),
        "alice@example.com",
        &rcgen_signer(&key),
    );
    let report = verify_with(&raw, &trusted(), test_now());
    assert_eq!(report.outcome, SmimeOutcome::EmailMismatch, "{report:?}");
}

#[test]
fn test_code_keyusage_without_signing_is_wrong_usage() {
    let key = shared_rsa_key();
    let mut cert_opts = default_cert_opts("alice@example.com");
    cert_opts.key_usage = vec![rcgen::KeyUsagePurpose::KeyEncipherment];
    let raw = detached_with_rcgen(
        &key,
        &cert_opts,
        &CmsOpts::default(),
        "alice@example.com",
        &rcgen_signer(&key),
    );
    let report = verify_with(&raw, &trusted(), test_now());
    assert_eq!(report.outcome, SmimeOutcome::WrongUsage, "{report:?}");
}

#[test]
fn test_code_subject_email_fallback_when_no_san() {
    let key = shared_rsa_key();
    let mut cert_opts = default_cert_opts("alice@example.com");
    cert_opts.san_email = None;
    cert_opts.subject_email = Some("alice@example.com".to_string());
    let raw = detached_with_rcgen(
        &key,
        &cert_opts,
        &CmsOpts::default(),
        "alice@example.com",
        &rcgen_signer(&key),
    );
    let report = verify_with(&raw, &trusted(), test_now());
    assert_eq!(report.outcome, SmimeOutcome::Trusted, "{report:?}");
    assert!(report.signers[0]
        .certificate
        .as_ref()
        .expect("metadata")
        .san_emails
        .is_empty());
}

#[test]
fn test_code_missing_signer_cert_is_certificate_missing() {
    let key = shared_rsa_key();
    let opts = CmsOpts {
        include_cert: false,
        ..CmsOpts::default()
    };
    let raw = detached_with_rcgen(
        &key,
        &default_cert_opts("alice@example.com"),
        &opts,
        "alice@example.com",
        &rcgen_signer(&key),
    );
    let report = verify_with(&raw, &trusted(), test_now());
    assert_eq!(
        report.outcome,
        SmimeOutcome::CertificateMissing,
        "{report:?}"
    );
    assert!(report.signers[0].certificate.is_none());
}

#[test]
fn test_code_own_ski_is_trusted() {
    let key = shared_rsa_key();
    let opts = CmsOpts {
        sid: SidChoice::OwnKeyIdentifier,
        ..CmsOpts::default()
    };
    let raw = detached_with_rcgen(
        &key,
        &default_cert_opts("alice@example.com"),
        &opts,
        "alice@example.com",
        &rcgen_signer(&key),
    );
    let report = verify_with(&raw, &trusted(), test_now());
    assert_eq!(report.outcome, SmimeOutcome::Trusted, "{report:?}");
}

#[test]
fn test_code_unknown_ski_is_certificate_missing() {
    let key = shared_rsa_key();
    let opts = CmsOpts {
        sid: SidChoice::ForeignKeyIdentifier,
        ..CmsOpts::default()
    };
    let raw = detached_with_rcgen(
        &key,
        &default_cert_opts("alice@example.com"),
        &opts,
        "alice@example.com",
        &rcgen_signer(&key),
    );
    let report = verify_with(&raw, &trusted(), test_now());
    assert_eq!(
        report.outcome,
        SmimeOutcome::CertificateMissing,
        "{report:?}"
    );
}

#[test]
fn test_code_expired_cert_is_expired_despite_old_signing_time() {
    let key = shared_rsa_key();
    let mut cert_opts = default_cert_opts("alice@example.com");
    cert_opts.not_after = at(1_750_000_000);
    let opts = CmsOpts {
        signing_time: Some(at(1_720_000_000)),
        ..CmsOpts::default()
    };
    let raw = detached_with_rcgen(
        &key,
        &cert_opts,
        &opts,
        "alice@example.com",
        &rcgen_signer(&key),
    );
    let report = verify_with(&raw, &trusted(), test_now());
    assert_eq!(report.outcome, SmimeOutcome::Expired, "{report:?}");
}

#[test]
fn test_code_opaque_inner_from_cannot_override_outer() {
    let key = shared_rsa_key();
    let cert = make_cert(&key, &default_cert_opts("alice@example.com"));
    let inner: &[u8] = b"From: Mallory <mallory@evil.example>\r\n\
To: Bob <bob@example.com>\r\n\
Subject: Inner subject\r\n\
Content-Type: multipart/alternative; boundary=\"inner-b\"\r\n\r\n\
--inner-b\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nInner plain body.\r\n\
--inner-b\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<p>Inner html.</p>\r\n\
--inner-b--\r\n";
    let cms_der = build_cms_der(&cert, inner, true, &CmsOpts::default(), &rcgen_signer(&key));
    let raw = build_opaque("alice@example.com", inner, &cms_der);

    // Identity comes from the outer From, which matches the cert SAN.
    let report = verify_with(&raw, &trusted(), test_now());
    assert_eq!(report.outcome, SmimeOutcome::Trusted, "{report:?}");

    let raw_message = opaque_to_raw_message(&raw, "test-opaque-inner", vec!["INBOX".into()])
        .expect("opaque unwraps to RawMessage");
    let from = raw_message
        .payload
        .headers
        .iter()
        .find(|h| h.name.eq_ignore_ascii_case("From"))
        .expect("carried From header")
        .value
        .clone();
    assert!(from.contains("alice@example.com"), "{from}");
    assert!(!from.contains("mallory"), "{from}");

    let normalized = crate::mime::normalize(&raw_message).expect("normalizes");
    assert_eq!(normalized.subject, "Test opaque");
    assert!(normalized.body_text.contains("Inner plain body."));
    assert!(normalized.body_html.contains("<p>Inner html.</p>"));
}

fn deep_entity(depth: usize) -> Vec<u8> {
    if depth == 0 {
        return b"Content-Type: text/plain\r\n\r\ndeep leaf".to_vec();
    }
    let boundary = format!("deep-{depth}");
    let mut out =
        format!("Content-Type: multipart/mixed; boundary=\"{boundary}\"\r\n\r\n--{boundary}\r\n")
            .into_bytes();
    out.extend_from_slice(&deep_entity(depth - 1));
    out.extend_from_slice(format!("\r\n--{boundary}--").as_bytes());
    out
}

#[test]
fn opaque_overdeep_inner_is_refused_by_limits() {
    let key = shared_rsa_key();
    let cert = make_cert(&key, &default_cert_opts("alice@example.com"));
    let inner = deep_entity(40);
    let cms_der = build_cms_der(
        &cert,
        &inner,
        true,
        &CmsOpts::default(),
        &rcgen_signer(&key),
    );
    let raw = build_opaque("alice@example.com", &inner, &cms_der);

    // Unwrapping the bytes works; converting within MIME limits refuses.
    assert!(unwrap_opaque(&raw).expect("unwrap").len() > 100);
    let err = opaque_to_raw_message(&raw, "test-deep", vec![])
        .expect_err("over-deep inner must be refused");
    assert!(matches!(err, SmimeError::Malformed(_)), "{err:?}");
}

#[test]
fn garbage_and_truncated_cms_are_malformed_not_invalid() {
    let garbage = build_detached("alice@example.com", TEST_CONTENT_ENTITY, b"not der at all");
    let report = verify_with(&garbage, &trusted(), test_now());
    assert_eq!(report.outcome, SmimeOutcome::Malformed, "{report:?}");
    assert!(!report.outcome.is_strong_warning());

    let key = shared_rsa_key();
    let cert = make_cert(&key, &default_cert_opts("alice@example.com"));
    let full = build_cms_der(
        &cert,
        TEST_CONTENT_ENTITY,
        false,
        &CmsOpts::default(),
        &rcgen_signer(&key),
    );
    let truncated = &full[..full.len() / 2];
    let raw = build_detached("alice@example.com", TEST_CONTENT_ENTITY, truncated);
    let report = verify_with(&raw, &trusted(), test_now());
    assert_eq!(report.outcome, SmimeOutcome::Malformed, "{report:?}");
}

#[test]
fn oversize_cms_is_malformed() {
    let oversize = vec![0u8; MAX_CMS_BYTES + 1];
    let raw = build_detached("alice@example.com", TEST_CONTENT_ENTITY, &oversize);
    let report = verify_with(&raw, &trusted(), test_now());
    assert_eq!(report.outcome, SmimeOutcome::Malformed, "{report:?}");
}

#[test]
fn detached_with_wrong_part_count_is_malformed() {
    let raw: &[u8] = b"From: Alice <alice@example.com>\r\n\
Content-Type: multipart/signed; protocol=\"application/pkcs7-signature\"; boundary=\"b\"\r\n\r\n\
--b\r\nContent-Type: application/pkcs7-signature\r\n\r\nAAAA\r\n--b--\r\n";
    let report = verify_with(raw, &trusted(), test_now());
    assert_eq!(report.outcome, SmimeOutcome::Malformed, "{report:?}");
}

#[test]
fn detection_variants() {
    let plain: &[u8] = b"From: a@b.example\r\nSubject: hi\r\n\r\nbody\r\n";
    assert_eq!(detect::detect(plain), SmimeKind::NotSmime);

    let no_protocol: &[u8] = b"From: a@b.example\r\n\
Content-Type: multipart/signed; boundary=\"b\"\r\n\r\n--b\r\nx\r\n--b--\r\n";
    assert_eq!(detect::detect(no_protocol), SmimeKind::NotSmime);

    let compressed: &[u8] = b"From: a@b.example\r\n\
Content-Type: application/pkcs7-mime; smime-type=compressed-data\r\n\r\nAAAA\r\n";
    assert_eq!(detect::detect(compressed), SmimeKind::NotSmime);

    let x_variant: &[u8] = b"From: a@b.example\r\n\
Content-Type: multipart/signed; protocol=\"application/x-pkcs7-signature\"; boundary=\"b\"\r\n\r\n--b\r\nx\r\n--b--\r\n";
    assert_eq!(detect::detect(x_variant), SmimeKind::DetachedSigned);

    let enveloped_x: &[u8] = b"From: a@b.example\r\n\
Content-Type: application/x-pkcs7-mime; smime-type=enveloped-data\r\n\r\nAAAA\r\n";
    assert_eq!(detect::detect(enveloped_x), SmimeKind::Encrypted);
}

#[test]
fn lf_helpers_cover_bare_and_crlf() {
    assert!(detect::has_bare_lf(b"a\nb"));
    assert!(!detect::has_bare_lf(b"a\r\nb"));
    assert!(!detect::has_bare_lf(b"no newlines"));
    assert_eq!(detect::lf_to_crlf(b"a\nb\r\nc\n"), b"a\r\nb\r\nc\r\n");
    assert_eq!(detect::lf_to_crlf(b"a\rb\n"), b"a\rb\r\n");
}

#[test]
fn single_from_extraction_rules() {
    let headers_of = |raw: &[u8]| detect::root_headers(raw);
    let one = headers_of(b"From: Alice <alice@example.com>\r\n\r\nx");
    assert_eq!(
        detect::single_from_address(&one).as_deref(),
        Some("alice@example.com")
    );
    let bare = headers_of(b"From: alice@example.com\r\n\r\nx");
    assert_eq!(
        detect::single_from_address(&bare).as_deref(),
        Some("alice@example.com")
    );
    let quoted = headers_of(b"From: \"Doe, Alice\" <alice@example.com>\r\n\r\nx");
    assert_eq!(
        detect::single_from_address(&quoted).as_deref(),
        Some("alice@example.com")
    );
    let two = headers_of(b"From: alice@example.com, bob@example.com\r\n\r\nx");
    assert_eq!(detect::single_from_address(&two), None);
    let missing = headers_of(b"Subject: hi\r\n\r\nx");
    assert_eq!(detect::single_from_address(&missing), None);
}
