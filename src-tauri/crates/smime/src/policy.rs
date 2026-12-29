//! Platform-neutral signer-certificate policy checks.
//!
//! These run the same way on every platform, ahead of (and
//! independently of) the OS trust store: strict Email Protection EKU,
//! KeyUsage for signing, `From:` against the certificate's
//! `rfc822Name` SAN, and validity against the supplied instant — never
//! against a sender-chosen `signingTime` or `Date:` header. An expired
//! certificate therefore reports Expired even on historical mail whose
//! signing time was in validity.

use std::time::SystemTime;

use cms::der::asn1::ObjectIdentifier;
use sha2::{Digest, Sha256};
use x509_cert::ext::pkix::name::GeneralName;
use x509_cert::ext::pkix::{ExtendedKeyUsage, KeyUsage, SubjectAltName};
use x509_cert::{attr::AttributeTypeAndValue, Certificate};

use super::SignerCertificateMetadata;

const OID_KP_EMAIL_PROTECTION: &str = "1.3.6.1.5.5.7.3.4";
/// `emailAddress` subject attribute (PKCS#9).
const OID_EMAIL_ADDRESS: &str = "1.2.840.113549.1.9.1";

fn oid(text: &str) -> Option<ObjectIdentifier> {
    text.parse().ok()
}

/// Certificate metadata for display in the Trust UI (Stage 4).
pub fn certificate_metadata(cert: &Certificate, cert_der: &[u8]) -> SignerCertificateMetadata {
    let validity = cert.tbs_certificate().validity();
    SignerCertificateMetadata {
        subject: cert.tbs_certificate().subject().to_string(),
        issuer: cert.tbs_certificate().issuer().to_string(),
        san_emails: san_emails(cert),
        not_before: validity.not_before.to_system_time(),
        not_after: validity.not_after.to_system_time(),
        sha256_fingerprint: hex::encode(Sha256::digest(cert_der)),
    }
}

/// All `rfc822Name` SAN values of the certificate, in extension order.
/// Empty when there is no SAN extension (or it does not parse).
pub fn san_emails(cert: &Certificate) -> Vec<String> {
    match subject_alt_name(cert) {
        San::Present(san) => san
            .0
            .iter()
            .filter_map(|name| match name {
                GeneralName::Rfc822Name(email) => Some(email.as_str().to_string()),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

enum San {
    Present(SubjectAltName),
    Absent,
    Unparsable,
}

fn subject_alt_name(cert: &Certificate) -> San {
    match cert.tbs_certificate().get_extension::<SubjectAltName>() {
        Ok(Some((_, san))) => San::Present(san),
        Ok(None) => San::Absent,
        Err(_) => San::Unparsable,
    }
}

/// The leaf must carry the Email Protection extended key usage
/// (`id-kp-emailProtection`, RFC 5280 §4.2.1.12). A TLS-server-only
/// certificate fails here even if its SAN matches, as does a leaf with
/// no EKU extension at all: for signing mail, absence is not consent.
pub fn leaf_usage_ok(cert: &Certificate) -> bool {
    match cert.tbs_certificate().get_extension::<ExtendedKeyUsage>() {
        Ok(Some((_, eku))) => {
            oid(OID_KP_EMAIL_PROTECTION).is_some_and(|want| eku.0.contains(&want))
        }
        _ => false,
    }
}

/// When a KeyUsage extension is present it must allow signing:
/// `digitalSignature` or `nonRepudiation`. Absent KeyUsage imposes no
/// restriction. An unparsable extension fails closed.
pub fn key_usage_ok(cert: &Certificate) -> bool {
    match cert.tbs_certificate().get_extension::<KeyUsage>() {
        Ok(Some((_, usage))) => usage.digital_signature() || usage.non_repudiation(),
        Ok(None) => true,
        Err(_) => false,
    }
}

/// Subject `emailAddress` attribute values, oldest PKCS#9 identity
/// form. Used only as the fallback identity when a certificate carries
/// no SAN extension at all.
pub fn subject_emails(cert: &Certificate) -> Vec<String> {
    let Some(want) = oid(OID_EMAIL_ADDRESS) else {
        return Vec::new();
    };
    cert.tbs_certificate()
        .subject()
        .iter()
        .filter(|atav: &&AttributeTypeAndValue| atav.oid == want)
        .filter_map(|atav| ia5_value(&atav.value))
        .collect()
}

fn ia5_value(value: &cms::der::Any) -> Option<String> {
    let bytes = value.value();
    // IA5String/PrintableString/UTF8String all carry the address as
    // plain bytes; require printable ASCII so a binary value can never
    // masquerade as an address.
    if bytes.is_empty() || !bytes.iter().all(|b| (0x20..=0x7e).contains(b)) {
        return None;
    }
    String::from_utf8(bytes.to_vec()).ok()
}

/// Whether `from` is the certificate's email identity.
///
/// The single `From:` mailbox must match a SAN `rfc822Name`. The
/// subject `emailAddress` attribute is consulted only when the
/// certificate has no SAN extension at all. Comparison is
/// case-insensitive for both parts — the domain by specification, and
/// the local part too, matching common mail clients (local parts are
/// case-sensitive in theory; in mail practice they are not).
pub fn email_matches(cert: &Certificate, from: Option<&str>) -> bool {
    let Some(from) = from else {
        return false;
    };
    let candidates: Vec<String> = match subject_alt_name(cert) {
        San::Present(_) => san_emails(cert),
        San::Absent => subject_emails(cert),
        San::Unparsable => Vec::new(),
    };
    candidates
        .iter()
        .any(|candidate| addresses_equal(candidate, from))
}

/// Case-insensitive mailbox comparison (both parts; see
/// [`email_matches`]). Neither side may be empty or contain extra `@`
/// structure beyond the single separator.
pub fn addresses_equal(a: &str, b: &str) -> bool {
    match (split_mailbox(a), split_mailbox(b)) {
        (Some((local_a, domain_a)), Some((local_b, domain_b))) => {
            local_a.eq_ignore_ascii_case(local_b) && domain_a.eq_ignore_ascii_case(domain_b)
        }
        _ => false,
    }
}

fn split_mailbox(addr: &str) -> Option<(&str, &str)> {
    let (local, domain) = addr.rsplit_once('@')?;
    if local.is_empty() || domain.is_empty() || domain.contains('@') {
        return None;
    }
    Some((local, domain))
}

/// Whether `now` lies inside the leaf validity window (inclusive).
/// Strict current-time check: a certificate that has expired — or is
/// not yet valid — at `now` fails, whatever `signingTime` claims.
pub fn validity_ok(cert: &Certificate, now: SystemTime) -> bool {
    let validity = cert.tbs_certificate().validity();
    let not_before = validity.not_before.to_system_time();
    let not_after = validity.not_after.to_system_time();
    now >= not_before && now <= not_after
}
