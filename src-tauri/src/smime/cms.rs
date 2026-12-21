//! CMS `SignedData` parsing and cryptographic signature verification.
//!
//! Every byte here is sender-controlled: nothing panics, unwraps, or
//! indexes unchecked on CMS/DER input. Failures are classified into the
//! typed [`super::SmimeOutcome`] space with the plan's precedence
//! (invalid signature strongest, then malformed, then weak algorithm,
//! then certificate policy, then the OS trust result).
//!
//! Signed attributes are re-encoded to their DER SET OF form for
//! signature verification because the `cms` crate does not expose the
//! received encoding's bytes. DER senders (everyone conforming to
//! RFC 5652) encode attributes canonically, so the re-encoding matches;
//! a BER sender using indefinite lengths or unsorted sets would fail
//! verification rather than pass — the safe direction.

use std::time::SystemTime;

use cms::cert::{CertificateChoices, IssuerAndSerialNumber};
use cms::content_info::ContentInfo;
use cms::der::asn1::{ObjectIdentifier, OctetString};
use cms::der::{Decode, Encode};
use cms::signed_data::{SignedData, SignerIdentifier, SignerInfo};
use x509_cert::ext::pkix::SubjectKeyIdentifier;
use x509_cert::time::Time;
use x509_cert::Certificate;

use super::policy;
use super::{
    SignerReport, SmimeError, SmimeOutcome, SmimeTrustVerifier, TrustResult, MAX_CERTIFICATES,
    MAX_CMS_BYTES, MAX_SIGNER_INFOS,
};

const OID_ID_DATA: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.7.1");
const OID_ID_SIGNED_DATA: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.7.2");
const OID_ID_CONTENT_TYPE: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.9.3");
const OID_ID_MESSAGE_DIGEST: ObjectIdentifier =
    ObjectIdentifier::new_unwrap("1.2.840.113549.1.9.4");
const OID_ID_SIGNING_TIME: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.9.5");

const OID_SHA1: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.3.14.3.2.26");
const OID_MD5: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.2.5");
const OID_SHA256: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.16.840.1.101.3.4.2.1");
const OID_SHA384: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.16.840.1.101.3.4.2.2");
const OID_SHA512: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.16.840.1.101.3.4.2.3");

const OID_RSA_ENCRYPTION: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.1");
const OID_MD5_WITH_RSA: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.4");
const OID_SHA1_WITH_RSA: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.5");
const OID_SHA256_WITH_RSA: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.11");
const OID_SHA384_WITH_RSA: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.12");
const OID_SHA512_WITH_RSA: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.13");
const OID_ID_RSASSA_PSS: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.10");
const OID_ID_MGF1: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.8");

const OID_EC_PUBLIC_KEY: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.10045.2.1");
const OID_ECDSA_WITH_SHA1: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.10045.4.1");
const OID_ECDSA_WITH_SHA256: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.10045.4.3.2");
const OID_ECDSA_WITH_SHA384: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.10045.4.3.3");
const OID_ECDSA_WITH_SHA512: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.10045.4.3.4");
const OID_CURVE_P256: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.10045.3.1.7");
const OID_CURVE_P384: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.3.132.0.34");
const OID_ED25519: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.3.101.112");

/// RSA moduli below this many bits are weak (plan invariant).
const MIN_RSA_BITS: usize = 2048;

/// Parse a CMS blob into `SignedData`, enforcing the size limit and
/// the `id-signedData` content type. Anything unparseable — including
/// BER the `der` crate rejects, trailing garbage, or another CMS type
/// — is `Malformed`.
pub fn parse_signed_data(der_bytes: &[u8]) -> Result<SignedData, SmimeError> {
    if der_bytes.len() > MAX_CMS_BYTES {
        return Err(SmimeError::Malformed("CMS blob exceeds the size limit"));
    }
    let info = ContentInfo::from_der(der_bytes)
        .map_err(|_| SmimeError::Malformed("unparseable CMS ContentInfo"))?;
    if info.content_type != OID_ID_SIGNED_DATA {
        return Err(SmimeError::Malformed("CMS content is not SignedData"));
    }
    info.content
        .decode_as::<SignedData>()
        .map_err(|_| SmimeError::Malformed("unparseable CMS SignedData"))
}

/// Extract the encapsulated content bytes of an opaque `SignedData`.
/// The content type must be `id-data` and the content present.
pub fn encapsulated_content(sd: &SignedData) -> Result<Vec<u8>, SmimeError> {
    if sd.encap_content_info.econtent_type != OID_ID_DATA {
        return Err(SmimeError::Malformed(
            "encapsulated content type is not id-data",
        ));
    }
    let Some(any) = sd.encap_content_info.econtent.as_ref() else {
        return Err(SmimeError::Malformed(
            "SignedData has no encapsulated content",
        ));
    };
    let octet: OctetString = any
        .decode_as()
        .map_err(|_| SmimeError::Malformed("encapsulated content is not an octet string"))?;
    Ok(octet.as_bytes().to_vec())
}

/// A message-digest algorithm we can act on. SHA-256/384/512 are
/// accepted, SHA-1 is verified but flagged weak, MD5 is verified if
/// presented and always flagged weak, and anything else is unsupported.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DigestKind {
    Sha256,
    Sha384,
    Sha512,
    Sha1,
    Md5,
    Unsupported,
}

impl DigestKind {
    fn from_oid(oid: ObjectIdentifier) -> Self {
        match oid {
            OID_SHA256 => Self::Sha256,
            OID_SHA384 => Self::Sha384,
            OID_SHA512 => Self::Sha512,
            OID_SHA1 => Self::Sha1,
            OID_MD5 => Self::Md5,
            _ => Self::Unsupported,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Sha256 => "SHA-256",
            Self::Sha384 => "SHA-384",
            Self::Sha512 => "SHA-512",
            Self::Sha1 => "SHA-1",
            Self::Md5 => "MD5",
            Self::Unsupported => "unsupported",
        }
    }

    fn is_weak(self) -> bool {
        matches!(self, Self::Sha1 | Self::Md5 | Self::Unsupported)
    }

    fn digest(self, data: &[u8]) -> Option<Vec<u8>> {
        use sha2::Digest as _;
        match self {
            Self::Sha256 => Some(sha2::Sha256::digest(data).to_vec()),
            Self::Sha384 => Some(sha2::Sha384::digest(data).to_vec()),
            Self::Sha512 => Some(sha2::Sha512::digest(data).to_vec()),
            Self::Sha1 => Some(sha1::Sha1::digest(data).to_vec()),
            Self::Md5 => Some(md5::Md5::digest(data).to_vec()),
            Self::Unsupported => None,
        }
    }

    /// DER `DigestInfo` prefix for RSASSA-PKCS1-v1_5 (RFC 8017 §9.2):
    /// the algorithm identifier wrapped around the raw hash.
    fn digest_info_prefix(self) -> Option<&'static [u8]> {
        match self {
            Self::Sha256 => Some(&[
                0x30, 0x31, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02,
                0x01, 0x05, 0x00, 0x04, 0x20,
            ]),
            Self::Sha384 => Some(&[
                0x30, 0x41, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02,
                0x02, 0x05, 0x00, 0x04, 0x30,
            ]),
            Self::Sha512 => Some(&[
                0x30, 0x51, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02,
                0x03, 0x05, 0x00, 0x04, 0x40,
            ]),
            Self::Sha1 => Some(&[
                0x30, 0x21, 0x30, 0x09, 0x06, 0x05, 0x2b, 0x0e, 0x03, 0x02, 0x1a, 0x05, 0x00, 0x04,
                0x14,
            ]),
            Self::Md5 => Some(&[
                0x30, 0x20, 0x30, 0x0c, 0x06, 0x08, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x02, 0x05,
                0x05, 0x00, 0x04, 0x10,
            ]),
            Self::Unsupported => None,
        }
    }
}

/// Per-message inputs the cryptographic layer must not guess: the
/// single `From:` mailbox (root header, extracted by the caller), the
/// evaluation instant, and the trust verifier.
pub struct VerifyContext<'a> {
    pub from: Option<String>,
    pub now: SystemTime,
    pub trust: &'a dyn SmimeTrustVerifier,
}

/// Verify every `SignerInfo` of a parsed `SignedData` against
/// `content` (the sliced detached part, or the encapsulated bytes).
/// Returns the combined outcome (plan precedence) and one report per
/// signer, in wire order.
pub fn verify_parsed(
    sd: &SignedData,
    content: &[u8],
    ctx: &VerifyContext<'_>,
) -> (SmimeOutcome, Vec<SignerReport>) {
    if sd.encap_content_info.econtent_type != OID_ID_DATA {
        return (SmimeOutcome::Malformed, Vec::new());
    }
    let certs: Vec<&Certificate> = sd
        .certificates
        .as_ref()
        .map(|set| {
            set.0
                .iter()
                .filter_map(|choice| match choice {
                    CertificateChoices::Certificate(cert) => Some(cert),
                    CertificateChoices::Other(_) => None,
                })
                .collect()
        })
        .unwrap_or_default();
    if certs.len() > MAX_CERTIFICATES {
        return (SmimeOutcome::Malformed, Vec::new());
    }
    let signer_count = sd.signer_infos.0.len();
    if signer_count == 0 || signer_count > MAX_SIGNER_INFOS {
        return (SmimeOutcome::Malformed, Vec::new());
    }
    let cert_ders: Vec<Vec<u8>> = certs
        .iter()
        .map(|cert| cert.to_der().unwrap_or_default())
        .collect();

    let mut reports = Vec::with_capacity(signer_count);
    let mut overall: Option<SmimeOutcome> = None;
    for signer in sd.signer_infos.0.iter() {
        let report = verify_signer(signer, &certs, &cert_ders, content, ctx);
        overall = Some(match overall {
            None => report.outcome,
            Some(current) => current.max_precedence(report.outcome),
        });
        reports.push(report);
    }
    (overall.unwrap_or(SmimeOutcome::Malformed), reports)
}

/// Classification flags for one signer. The outcome is the
/// highest-precedence flag, or the trust result when no flag is set.
#[derive(Default)]
struct SignerFlags {
    invalid: bool,
    malformed: bool,
    weak: bool,
    wrong_usage: bool,
    email_mismatch: bool,
    expired: bool,
}

impl SignerFlags {
    fn outcome(self, trust: TrustResult) -> SmimeOutcome {
        match self {
            f if f.invalid => SmimeOutcome::InvalidSignature,
            f if f.malformed => SmimeOutcome::Malformed,
            f if f.weak => SmimeOutcome::WeakAlgorithm,
            f if f.wrong_usage => SmimeOutcome::WrongUsage,
            f if f.email_mismatch => SmimeOutcome::EmailMismatch,
            f if f.expired => SmimeOutcome::Expired,
            _ => match trust {
                TrustResult::Trusted => SmimeOutcome::Trusted,
                TrustResult::UntrustedIssuer => SmimeOutcome::UntrustedIssuer,
                TrustResult::Revoked => SmimeOutcome::Revoked,
                TrustResult::Expired => SmimeOutcome::Expired,
                TrustResult::Unavailable => SmimeOutcome::TrustUnavailable,
            },
        }
    }

    fn has_failure(&self) -> bool {
        self.invalid
            || self.malformed
            || self.weak
            || self.wrong_usage
            || self.email_mismatch
            || self.expired
    }
}

fn verify_signer(
    signer: &SignerInfo,
    certs: &[&Certificate],
    cert_ders: &[Vec<u8>],
    content: &[u8],
    ctx: &VerifyContext<'_>,
) -> SignerReport {
    let digest_kind = DigestKind::from_oid(signer.digest_alg.oid);
    let mut flags = SignerFlags::default();
    if digest_kind.is_weak() {
        flags.weak = true;
    }
    let mut report = SignerReport {
        outcome: SmimeOutcome::Trusted,
        certificate: None,
        digest_algorithm: digest_kind.name().to_string(),
        signature_algorithm: signature_algorithm_name(signer.signature_algorithm.oid),
        signing_time: None,
    };

    let content_hash = digest_kind.digest(content);
    let (sig_hash, ed_bytes): (Option<Vec<u8>>, Vec<u8>) = match signer.signed_attrs.as_ref() {
        Some(attrs) => {
            report.signing_time = signing_time(attrs);
            check_signed_attrs(attrs, content_hash.as_deref(), &mut flags);
            match attrs.to_der() {
                Ok(attrs_der) => {
                    let hash = digest_kind.digest(&attrs_der);
                    (hash, attrs_der)
                }
                Err(_) => {
                    flags.malformed = true;
                    (None, Vec::new())
                }
            }
        }
        None => (content_hash.clone(), content.to_vec()),
    };

    let Some((leaf_index, cert)) = find_signer_cert(signer, certs) else {
        report.outcome = if flags.invalid {
            SmimeOutcome::InvalidSignature
        } else if flags.malformed {
            SmimeOutcome::Malformed
        } else {
            SmimeOutcome::CertificateMissing
        };
        return report;
    };
    let leaf_der = cert_ders.get(leaf_index).cloned().unwrap_or_default();
    report.certificate = Some(policy::certificate_metadata(cert, &leaf_der));

    match verify_signature(cert, signer, digest_kind, sig_hash.as_deref(), &ed_bytes) {
        SigCheck::Valid { weak_key } => {
            if weak_key {
                flags.weak = true;
            }
        }
        SigCheck::Invalid => flags.invalid = true,
        SigCheck::Malformed => flags.malformed = true,
        SigCheck::Unsupported => flags.weak = true,
    }

    if !policy::leaf_usage_ok(cert) || !policy::key_usage_ok(cert) {
        flags.wrong_usage = true;
    }
    if !policy::email_matches(cert, ctx.from.as_deref()) {
        flags.email_mismatch = true;
    }
    if !policy::validity_ok(cert, ctx.now) {
        flags.expired = true;
    }

    report.outcome = if flags.has_failure() {
        // TrustResult is unreachable in this branch; Trusted is a
        // placeholder that outcome() ignores when a failure flag is set.
        flags.outcome(TrustResult::Trusted)
    } else {
        let intermediates: Vec<Vec<u8>> = cert_ders
            .iter()
            .enumerate()
            .filter(|(index, _)| *index != leaf_index)
            .map(|(_, der)| der.clone())
            .collect();
        let trust = ctx.trust.evaluate(&leaf_der, &intermediates, ctx.now);
        flags.outcome(trust)
    };
    report
}

fn check_signed_attrs(
    attrs: &cms::signed_data::SignedAttributes,
    content_hash: Option<&[u8]>,
    flags: &mut SignerFlags,
) {
    let find = |want: ObjectIdentifier| {
        attrs
            .iter()
            .find(|attr| attr.oid == want)
            .and_then(|attr| attr.values.iter().next().cloned())
    };
    match find(OID_ID_CONTENT_TYPE) {
        None => flags.malformed = true,
        Some(value) => match value.decode_as::<ObjectIdentifier>() {
            Ok(oid) if oid == OID_ID_DATA => {}
            Ok(_) => flags.invalid = true,
            Err(_) => flags.malformed = true,
        },
    }
    match find(OID_ID_MESSAGE_DIGEST) {
        None => flags.malformed = true,
        Some(value) => match value.decode_as::<OctetString>() {
            Ok(digest) => {
                if let Some(expected) = content_hash {
                    if digest.as_bytes() != expected {
                        flags.invalid = true;
                    }
                }
            }
            Err(_) => flags.malformed = true,
        },
    }
}

fn signing_time(attrs: &cms::signed_data::SignedAttributes) -> Option<SystemTime> {
    let attr = attrs.iter().find(|attr| attr.oid == OID_ID_SIGNING_TIME)?;
    let value = attr.values.iter().next()?;
    let time: Time = value.decode_as().ok()?;
    Some(time.to_system_time())
}

fn find_signer_cert<'a>(
    signer: &SignerInfo,
    certs: &[&'a Certificate],
) -> Option<(usize, &'a Certificate)> {
    certs
        .iter()
        .enumerate()
        .find_map(|(index, cert)| cert_matches_signer(cert, &signer.sid).then_some((index, *cert)))
}

fn cert_matches_signer(cert: &Certificate, sid: &SignerIdentifier) -> bool {
    match sid {
        SignerIdentifier::IssuerAndSerialNumber(isn) => cert_matches_isn(cert, isn),
        SignerIdentifier::SubjectKeyIdentifier(ski) => {
            match cert
                .tbs_certificate()
                .get_extension::<SubjectKeyIdentifier>()
            {
                Ok(Some((_, cert_ski))) => cert_ski.0.as_bytes() == ski.0.as_bytes(),
                _ => false,
            }
        }
    }
}

fn cert_matches_isn(cert: &Certificate, isn: &IssuerAndSerialNumber) -> bool {
    let tbs = cert.tbs_certificate();
    tbs.issuer() == &isn.issuer && tbs.serial_number() == &isn.serial_number
}

fn signature_algorithm_name(oid: ObjectIdentifier) -> String {
    match oid {
        OID_RSA_ENCRYPTION | OID_MD5_WITH_RSA | OID_SHA1_WITH_RSA | OID_SHA256_WITH_RSA
        | OID_SHA384_WITH_RSA | OID_SHA512_WITH_RSA => "RSASSA-PKCS1-v1_5".to_string(),
        OID_ID_RSASSA_PSS => "RSASSA-PSS".to_string(),
        OID_EC_PUBLIC_KEY => "ECDSA".to_string(),
        OID_ECDSA_WITH_SHA1 => "ECDSA-with-SHA1".to_string(),
        OID_ECDSA_WITH_SHA256 => "ECDSA-with-SHA256".to_string(),
        OID_ECDSA_WITH_SHA384 => "ECDSA-with-SHA384".to_string(),
        OID_ECDSA_WITH_SHA512 => "ECDSA-with-SHA512".to_string(),
        OID_ED25519 => "Ed25519".to_string(),
        other => other.to_string(),
    }
}

enum SigCheck {
    Valid { weak_key: bool },
    Invalid,
    Malformed,
    Unsupported,
}

fn verify_signature(
    cert: &Certificate,
    signer: &SignerInfo,
    digest_kind: DigestKind,
    sig_hash: Option<&[u8]>,
    ed_bytes: &[u8],
) -> SigCheck {
    let sig_oid = signer.signature_algorithm.oid;
    let signature = signer.signature.as_bytes();
    let implied = implied_digest(sig_oid);
    if let Some(implied_kind) = implied {
        if implied_kind != digest_kind {
            return SigCheck::Malformed;
        }
    } else if !matches!(
        sig_oid,
        OID_RSA_ENCRYPTION | OID_ID_RSASSA_PSS | OID_EC_PUBLIC_KEY | OID_ED25519
    ) {
        return SigCheck::Unsupported;
    }

    if sig_oid == OID_ID_RSASSA_PSS {
        return verify_pss(cert, signer, digest_kind, sig_hash, signature);
    }
    if sig_oid == OID_EC_PUBLIC_KEY
        || matches!(
            sig_oid,
            OID_ECDSA_WITH_SHA256
                | OID_ECDSA_WITH_SHA384
                | OID_ECDSA_WITH_SHA512
                | OID_ECDSA_WITH_SHA1
        )
    {
        return verify_ecdsa(cert, sig_hash, signature);
    }
    if sig_oid == OID_ED25519 {
        return verify_ed25519(cert, ed_bytes, signature);
    }
    // RSA PKCS#1 v1.5 (rsaEncryption or sha*WithRSAEncryption).
    verify_rsa_pkcs1v15(cert, digest_kind, sig_hash, signature)
}

/// The digest a combined signature-algorithm OID implies, if any.
/// Plain `rsaEncryption` / `id-ecPublicKey` imply nothing (the
/// SignerInfo digest algorithm governs).
fn implied_digest(oid: ObjectIdentifier) -> Option<DigestKind> {
    match oid {
        OID_MD5_WITH_RSA => Some(DigestKind::Md5),
        OID_SHA1_WITH_RSA | OID_ECDSA_WITH_SHA1 => Some(DigestKind::Sha1),
        OID_SHA256_WITH_RSA | OID_ECDSA_WITH_SHA256 => Some(DigestKind::Sha256),
        OID_SHA384_WITH_RSA | OID_ECDSA_WITH_SHA384 => Some(DigestKind::Sha384),
        OID_SHA512_WITH_RSA | OID_ECDSA_WITH_SHA512 => Some(DigestKind::Sha512),
        _ => None,
    }
}

fn spki_oid(cert: &Certificate) -> ObjectIdentifier {
    cert.tbs_certificate()
        .subject_public_key_info()
        .algorithm
        .oid
}

fn spki_key_bytes(cert: &Certificate) -> Option<Vec<u8>> {
    cert.tbs_certificate()
        .subject_public_key_info()
        .subject_public_key
        .as_bytes()
        .map(|bytes| bytes.to_vec())
}

fn rsa_public_key(cert: &Certificate) -> Result<rsa::PublicKey, SigCheck> {
    use rsa::pkcs1::DecodeRsaPublicKey;
    if !matches!(spki_oid(cert), OID_RSA_ENCRYPTION | OID_ID_RSASSA_PSS) {
        return Err(SigCheck::Malformed);
    }
    let Some(bytes) = spki_key_bytes(cert) else {
        return Err(SigCheck::Malformed);
    };
    rsa::PublicKey::from_pkcs1_der(&bytes).map_err(|_| SigCheck::Malformed)
}

/// Bit width of an RSA modulus, read from the PKCS#1 public key in
/// the certificate SPKI: `RSAPublicKey ::= SEQUENCE { INTEGER n, ... }`.
/// Returns 0 (weak) when the structure does not parse — callers have
/// already validated the key parses as RSA, so this is defence in depth.
fn rsa_bit_width(cert: &Certificate) -> usize {
    let Some(der) = spki_key_bytes(cert) else {
        return 0;
    };
    let Some((_, seq_body)) = read_tlv(&der, 0) else {
        return 0;
    };
    let Some((_, modulus)) = read_tlv(seq_body, 0) else {
        return 0;
    };
    match modulus.iter().position(|b| *b != 0) {
        None => 0,
        Some(first) => {
            let leading = modulus[first].leading_zeros() as usize;
            (modulus.len() - first) * 8 - leading
        }
    }
}

/// Read one DER TLV at `offset`: `(tag, content)`. Definite lengths
/// only (short form and up to 4 length bytes); anything else is None.
fn read_tlv(bytes: &[u8], offset: usize) -> Option<(u8, &[u8])> {
    read_tlv_full(bytes, offset).map(|(tag, content, _)| (tag, content))
}

fn read_tlv_full(bytes: &[u8], offset: usize) -> Option<(u8, &[u8], usize)> {
    let tag = *bytes.get(offset)?;
    let first_len = *bytes.get(offset + 1)?;
    let (len, header_len) = if first_len < 0x80 {
        (usize::from(first_len), 2usize)
    } else {
        let nbytes = usize::from(first_len & 0x7f);
        if nbytes == 0 || nbytes > 4 {
            return None;
        }
        let mut len = 0usize;
        for i in 0..nbytes {
            len = (len << 8) | usize::from(*bytes.get(offset + 2 + i)?);
        }
        (len, 2 + nbytes)
    };
    let start = offset.checked_add(header_len)?;
    let end = start.checked_add(len)?;
    Some((tag, bytes.get(start..end)?, header_len + len))
}

/// The elements of a SEQUENCE content, in order. None if the content
/// does not tile exactly with definite-length TLVs.
fn tlv_elements(content: &[u8]) -> Option<Vec<(u8, &[u8])>> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos < content.len() {
        let (tag, element, total) = read_tlv_full(content, pos)?;
        out.push((tag, element));
        pos = pos.checked_add(total)?;
    }
    Some(out)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EcCurve {
    P256,
    P384,
}

const P256_PRIME: &[u8] = &[
    0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
];
const P256_ORDER: &[u8] = &[
    0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
    0xbc, 0xe6, 0xfa, 0xad, 0xa7, 0x17, 0x9e, 0x84, 0xf3, 0xb9, 0xca, 0xc2, 0xfc, 0x63, 0x25, 0x51,
];
const P384_PRIME: &[u8] = &[
    0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
    0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xfe,
    0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff,
];
const P384_ORDER: &[u8] = &[
    0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
    0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xc7, 0x63, 0x4d, 0x81, 0xf4, 0x37, 0x2d, 0xdf,
    0x58, 0x1a, 0x0d, 0xb2, 0x48, 0xb0, 0xa7, 0x7a, 0xec, 0xec, 0x19, 0x6a, 0xcc, 0xc5, 0x29, 0x73,
];

fn integer_eq(bytes: &[u8], expected: &[u8]) -> bool {
    // DER INTEGER content may carry a leading zero byte for sign.
    let content = match bytes.iter().position(|b| *b != 0) {
        Some(first) => &bytes[first..],
        None => return expected.iter().all(|b| *b == 0),
    };
    content == expected
}

/// Identify the EC curve from SPKI parameters: either the named-curve
/// OID, or explicit parameters whose field prime and order match a
/// named curve exactly (RFC 5480 allows both; LibreSSL emits explicit
/// parameters). Anything else is unsupported.
fn ec_curve(params: &cms::der::Any) -> Result<EcCurve, SigCheck> {
    if let Ok(curve_oid) = params.decode_as::<ObjectIdentifier>() {
        return match curve_oid {
            OID_CURVE_P256 => Ok(EcCurve::P256),
            OID_CURVE_P384 => Ok(EcCurve::P384),
            _ => Err(SigCheck::Unsupported),
        };
    }
    let elements = tlv_elements(params.value()).ok_or(SigCheck::Malformed)?;
    // ECParameters ::= SEQUENCE { version, fieldID, curve, base, order, ... }
    let field = elements.get(1).ok_or(SigCheck::Malformed)?;
    let order = elements.get(4).ok_or(SigCheck::Malformed)?;
    if field.0 != 0x30 || order.0 != 0x02 {
        return Err(SigCheck::Malformed);
    }
    let field_parts = tlv_elements(field.1).ok_or(SigCheck::Malformed)?;
    let prime = field_parts
        .iter()
        .find(|(tag, _)| *tag == 0x02)
        .map(|(_, content)| *content)
        .ok_or(SigCheck::Malformed)?;
    if integer_eq(prime, P256_PRIME) && integer_eq(order.1, P256_ORDER) {
        Ok(EcCurve::P256)
    } else if integer_eq(prime, P384_PRIME) && integer_eq(order.1, P384_ORDER) {
        Ok(EcCurve::P384)
    } else {
        Err(SigCheck::Unsupported)
    }
}

fn verify_rsa_pkcs1v15(
    cert: &Certificate,
    digest_kind: DigestKind,
    sig_hash: Option<&[u8]>,
    signature: &[u8],
) -> SigCheck {
    use rsa::signature::hazmat::PrehashVerifier;
    let (Some(hash), Some(prefix)) = (sig_hash, digest_kind.digest_info_prefix()) else {
        return SigCheck::Unsupported;
    };
    let key = match rsa_public_key(cert) {
        Ok(key) => key,
        Err(check) => return check,
    };
    let weak_key = rsa_bit_width(cert) < MIN_RSA_BITS;
    let mut input = Vec::with_capacity(prefix.len() + hash.len());
    input.extend_from_slice(prefix);
    input.extend_from_slice(hash);
    let digest_ok = |result: Result<(), rsa::signature::Error>| match result {
        Ok(()) => SigCheck::Valid { weak_key },
        Err(_) => SigCheck::Invalid,
    };
    let sig = match rsa::pkcs1v15::Signature::try_from(signature) {
        Ok(sig) => sig,
        Err(_) => return SigCheck::Invalid,
    };
    match digest_kind {
        DigestKind::Sha256 => digest_ok(
            rsa::pkcs1v15::VerifyingKey::<sha2::Sha256>::new_unprefixed(key)
                .verify_prehash(&input, &sig),
        ),
        DigestKind::Sha384 => digest_ok(
            rsa::pkcs1v15::VerifyingKey::<sha2::Sha384>::new_unprefixed(key)
                .verify_prehash(&input, &sig),
        ),
        DigestKind::Sha512 => digest_ok(
            rsa::pkcs1v15::VerifyingKey::<sha2::Sha512>::new_unprefixed(key)
                .verify_prehash(&input, &sig),
        ),
        DigestKind::Sha1 => digest_ok(
            rsa::pkcs1v15::VerifyingKey::<sha1::Sha1>::new_unprefixed(key)
                .verify_prehash(&input, &sig),
        ),
        DigestKind::Md5 => digest_ok(
            rsa::pkcs1v15::VerifyingKey::<md5::Md5>::new_unprefixed(key)
                .verify_prehash(&input, &sig),
        ),
        DigestKind::Unsupported => SigCheck::Unsupported,
    }
}

fn verify_pss(
    cert: &Certificate,
    signer: &SignerInfo,
    digest_kind: DigestKind,
    sig_hash: Option<&[u8]>,
    signature: &[u8],
) -> SigCheck {
    use rsa::pkcs1::{RsaPssParamsOwned, TrailerField};
    use rsa::signature::hazmat::PrehashVerifier;

    let (hash_kind, salt_len) = match signer.signature_algorithm.parameters.as_ref() {
        // RFC 8017 defaults: SHA-1, MGF1-SHA-1, 20-byte salt.
        None => (DigestKind::Sha1, 20usize),
        Some(any) => {
            let params: RsaPssParamsOwned = match any.decode_as() {
                Ok(params) => params,
                Err(_) => return SigCheck::Malformed,
            };
            if params.trailer_field != TrailerField::BC {
                return SigCheck::Malformed;
            }
            let hash_kind = DigestKind::from_oid(params.hash.oid);
            let mgf_hash = match params.mask_gen.parameters.as_ref() {
                Some(inner) => DigestKind::from_oid(inner.oid),
                None => DigestKind::Sha1,
            };
            if params.mask_gen.oid != OID_ID_MGF1 || mgf_hash != hash_kind {
                return SigCheck::Malformed;
            }
            (hash_kind, usize::from(params.salt_len))
        }
    };
    if hash_kind != digest_kind {
        return SigCheck::Malformed;
    }
    let Some(hash) = sig_hash else {
        return SigCheck::Unsupported;
    };
    let key = match rsa_public_key(cert) {
        Ok(key) => key,
        Err(check) => return check,
    };
    let weak_key = rsa_bit_width(cert) < MIN_RSA_BITS;
    let sig = match rsa::pss::Signature::try_from(signature) {
        Ok(sig) => sig,
        Err(_) => return SigCheck::Invalid,
    };
    let digest_ok = |result: Result<(), rsa::signature::Error>| match result {
        Ok(()) => SigCheck::Valid { weak_key },
        Err(_) => SigCheck::Invalid,
    };
    match hash_kind {
        DigestKind::Sha256 => digest_ok(
            rsa::pss::VerifyingKey::<sha2::Sha256>::new_with_salt_len(key, salt_len)
                .verify_prehash(hash, &sig),
        ),
        DigestKind::Sha384 => digest_ok(
            rsa::pss::VerifyingKey::<sha2::Sha384>::new_with_salt_len(key, salt_len)
                .verify_prehash(hash, &sig),
        ),
        DigestKind::Sha512 => digest_ok(
            rsa::pss::VerifyingKey::<sha2::Sha512>::new_with_salt_len(key, salt_len)
                .verify_prehash(hash, &sig),
        ),
        DigestKind::Sha1 => digest_ok(
            rsa::pss::VerifyingKey::<sha1::Sha1>::new_with_salt_len(key, salt_len)
                .verify_prehash(hash, &sig),
        ),
        DigestKind::Md5 => digest_ok(
            rsa::pss::VerifyingKey::<md5::Md5>::new_with_salt_len(key, salt_len)
                .verify_prehash(hash, &sig),
        ),
        DigestKind::Unsupported => SigCheck::Unsupported,
    }
}

fn verify_ecdsa(cert: &Certificate, sig_hash: Option<&[u8]>, signature: &[u8]) -> SigCheck {
    use p256::ecdsa::signature::hazmat::PrehashVerifier as _;
    let Some(hash) = sig_hash else {
        return SigCheck::Unsupported;
    };
    if spki_oid(cert) != OID_EC_PUBLIC_KEY {
        return SigCheck::Malformed;
    }
    let params = cert
        .tbs_certificate()
        .subject_public_key_info()
        .algorithm
        .parameters
        .as_ref();
    let curve = match params {
        Some(any) => match ec_curve(any) {
            Ok(curve) => curve,
            Err(check) => return check,
        },
        None => return SigCheck::Malformed,
    };
    let Some(point) = spki_key_bytes(cert) else {
        return SigCheck::Malformed;
    };
    match curve {
        EcCurve::P256 => {
            let vk = match p256::ecdsa::VerifyingKey::from_sec1_bytes(&point) {
                Ok(vk) => vk,
                Err(_) => return SigCheck::Malformed,
            };
            let sig = match p256::ecdsa::Signature::from_der(signature) {
                Ok(sig) => sig,
                Err(_) => return SigCheck::Invalid,
            };
            match vk.verify_prehash(hash, &sig) {
                Ok(()) => SigCheck::Valid { weak_key: false },
                Err(_) => SigCheck::Invalid,
            }
        }
        EcCurve::P384 => {
            use p384::ecdsa::signature::hazmat::PrehashVerifier as _;
            let vk = match p384::ecdsa::VerifyingKey::from_sec1_bytes(&point) {
                Ok(vk) => vk,
                Err(_) => return SigCheck::Malformed,
            };
            let sig = match p384::ecdsa::Signature::from_der(signature) {
                Ok(sig) => sig,
                Err(_) => return SigCheck::Invalid,
            };
            match vk.verify_prehash(hash, &sig) {
                Ok(()) => SigCheck::Valid { weak_key: false },
                Err(_) => SigCheck::Invalid,
            }
        }
    }
}

fn verify_ed25519(cert: &Certificate, message: &[u8], signature: &[u8]) -> SigCheck {
    use ed25519_dalek::Verifier as _;
    if spki_oid(cert) != OID_ED25519 {
        return SigCheck::Malformed;
    }
    let Some(point) = spki_key_bytes(cert) else {
        return SigCheck::Malformed;
    };
    let Ok(key_bytes) = <[u8; 32]>::try_from(point.as_slice()) else {
        return SigCheck::Malformed;
    };
    let vk = match ed25519_dalek::VerifyingKey::from_bytes(&key_bytes) {
        Ok(vk) => vk,
        Err(_) => return SigCheck::Malformed,
    };
    let Ok(sig_bytes) = <[u8; 64]>::try_from(signature) else {
        return SigCheck::Invalid;
    };
    let sig = ed25519_dalek::Signature::from_bytes(&sig_bytes);
    match vk.verify(message, &sig) {
        Ok(()) => SigCheck::Valid { weak_key: false },
        Err(_) => SigCheck::Invalid,
    }
}
