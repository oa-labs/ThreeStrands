//! Outbound S/MIME signing (Mail Verification Phase 2, bead
//! threestrands-9b9.1): platform-neutral CMS `SignedData` construction,
//! the `multipart/signed` wrapper, and the signer / identity-store
//! traits the OS key stores (Phase 2 beads P2.2/P2.3) implement.
//!
//! Private keys never leave the OS store: this module hashes the
//! content and builds the signed attributes, and [`SmimeSigner::sign`]
//! asks the OS to sign the DER encoding of the signed-attributes SET
//! (RFC 5652 §5.4 — the explicit `SET OF` encoding with tag `0x31`,
//! not the `[0]`-tagged field encoding inside `SignerInfo`). The
//! signer hashes that encoding with its digest algorithm (macOS
//! `SecKey` "…Message…" algorithms do this internally; Windows hashes
//! in Rust and calls `NCryptSignHash`) and returns CMS-format
//! signature bytes: the raw signature for RSA, or the DER
//! `Ecdsa-Sig-Value` for ECDSA (convert raw `r||s` where an OS
//! returns that).
//!
//! Only detached `multipart/signed` is produced
//! (`protocol="application/pkcs7-signature"`, never opaque signed
//! data), with RSA ≥ 2048-bit PKCS#1 v1.5 + SHA-256
//! (`rsaEncryption`), ECDSA P-256 + SHA-256, or ECDSA P-384 + SHA-384
//! (`ecdsa-with-SHA{256,384}`). Anything else is refused at candidate
//! selection ([`signing_candidate`]) and again in [`signed_data`].
//!
//! Nothing here logs certificate contents, addresses, fingerprints
//! (above debug), signature bytes, or digests; error messages are
//! static literals and never embed input bytes.

use std::time::SystemTime;

use cms::cert::{CertificateChoices, IssuerAndSerialNumber};
use cms::content_info::{CmsVersion, ContentInfo};
use cms::der::asn1::{Any, AnyRef, ObjectIdentifier, OctetString, SetOfVec};
use cms::der::{Decode, Encode};
use cms::signed_data::{
    CertificateSet, EncapsulatedContentInfo, SignedData, SignerIdentifier, SignerInfo, SignerInfos,
};
use cms::spki::AlgorithmIdentifierOwned;
use sha2::{Digest, Sha256, Sha384};
use x509_cert::attr::Attribute;
use x509_cert::ext::pkix::ExtendedKeyUsage;
use x509_cert::time::Time;
use x509_cert::Certificate;

use super::detect;
use super::policy;
use super::MAX_CERTIFICATES;

const OID_ID_DATA: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.7.1");
const OID_ID_SIGNED_DATA: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.7.2");
const OID_CONTENT_TYPE: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.9.3");
const OID_MESSAGE_DIGEST: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.9.4");
const OID_SIGNING_TIME: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.9.5");
// LibreSSL/OpenSSL `S/MIME Capabilities` (`OID_PKCS9_SMIME_CAPABILITIES`).
// Verified against the Phase 1 LibreSSL fixtures; `1.9.16.2.9` is a
// different attribute (equivalent labels).
const OID_SMIME_CAPABILITIES: ObjectIdentifier =
    ObjectIdentifier::new_unwrap("1.2.840.113549.1.9.15");
const OID_SHA256: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.16.840.1.101.3.4.2.1");
const OID_SHA384: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.16.840.1.101.3.4.2.2");
const OID_RSA_ENCRYPTION: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.113549.1.1.1");
const OID_ECDSA_WITH_SHA256: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.10045.4.3.2");
const OID_ECDSA_WITH_SHA384: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.10045.4.3.3");
const OID_EC_PUBLIC_KEY: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.10045.2.1");
const OID_CURVE_P256: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.2.840.10045.3.1.7");
const OID_CURVE_P384: ObjectIdentifier = ObjectIdentifier::new_unwrap("1.3.132.0.34");
const OID_AES256_CBC: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.16.840.1.101.3.4.1.42");
const OID_AES128_CBC: ObjectIdentifier = ObjectIdentifier::new_unwrap("2.16.840.1.101.3.4.1.2");
#[allow(
    dead_code,
    reason = "used by signing_candidate, which the platform stores call (threestrands-9b9.2/9b9.3)"
)]
const OID_KP_EMAIL_PROTECTION: &str = "1.3.6.1.5.5.7.3.4";

/// RSA moduli below this many bits are not offered for signing
/// (mirrors the verifier's weak-key rule in `cms.rs`).
const MIN_RSA_BITS: usize = 2048;
/// Longest line (excluding CRLF) the signed entity may contain:
/// the RFC 5322 §2.1.1 limit, so no relay has to fold or truncate
/// signed bytes in transit.
const MAX_SIGNED_LINE: usize = 998;
/// Recursion bound for MIME entities whose text leaves may need
/// re-encoding. Builder output nests about three deep
/// (mixed/alternative/leaf).
const MAX_SIGN_ENTITY_DEPTH: usize = 32;

/// The signing key algorithm of a certificate / OS identity. Only
/// these are offered for signing; everything else fails closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SigningKeyKind {
    /// RSA PKCS#1 v1.5 with SHA-256, ≥ 2048-bit.
    Rsa,
    /// ECDSA P-256 with SHA-256.
    EcP256,
    /// ECDSA P-384 with SHA-384.
    EcP384,
}

impl SigningKeyKind {
    fn digest_oid(self) -> ObjectIdentifier {
        match self {
            Self::Rsa | Self::EcP256 => OID_SHA256,
            Self::EcP384 => OID_SHA384,
        }
    }

    fn micalg(self) -> &'static str {
        match self {
            Self::Rsa | Self::EcP256 => "sha-256",
            Self::EcP384 => "sha-384",
        }
    }

    fn digest(self, data: &[u8]) -> Vec<u8> {
        match self {
            Self::Rsa | Self::EcP256 => Sha256::digest(data).to_vec(),
            Self::EcP384 => Sha384::digest(data).to_vec(),
        }
    }
}

/// A signing identity whose private key lives outside this process
/// (OS key store). Implementations are provided by the platform
/// store beads; tests use a software signer.
///
/// [`sign`](Self::sign) may block on an OS prompt (Keychain access,
/// smartcard PIN): callers run it on a blocking thread, never on the
/// async runtime or while holding the database/accounts locks.
pub trait SmimeSigner {
    /// Certificate chain DER, leaf first, then intermediates; the
    /// root is never included (recipients anchor it themselves).
    fn certificate_chain(&self) -> &[Vec<u8>];

    /// The leaf key algorithm. Must match the leaf certificate's
    /// SPKI; [`signed_data`] refuses a mismatch.
    fn key_kind(&self) -> SigningKeyKind;

    /// Sign `message`: the DER encoding of the signed-attributes
    /// SET OF (explicit SET tag), as documented at module level.
    /// The signer hashes it with the algorithm's digest and returns
    /// CMS-format signature bytes (raw RSA signature; DER
    /// `Ecdsa-Sig-Value` for ECDSA).
    fn sign(&self, message: &[u8]) -> Result<Vec<u8>, SignError>;
}

/// Failures from building a signed message. Messages are static
/// literals: they never embed certificate, address, fingerprint,
/// digest, or signature bytes.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SignError {
    #[error("signing identity has no certificate")]
    NoCertificate,
    #[error("invalid signing certificate: {0}")]
    InvalidCertificate(&'static str),
    #[error("unsupported signing key")]
    UnsupportedKey,
    #[error("signing failed: {0}")]
    Signer(&'static str),
    #[error("malformed unsigned message: {0}")]
    Malformed(&'static str),
    #[error("message cannot be signed safely: {0}")]
    UnsafeTransport(&'static str),
    #[error("failed to encode signed data")]
    Encoding,
}

/// Why a leaf certificate cannot be offered for signing an address.
/// Variants mirror the Phase 1 verifier's sender policy so a
/// candidate accepted here verifies as policy-clean on receipt.
#[allow(
    dead_code,
    reason = "constructed by signing_candidate, which the platform stores call (threestrands-9b9.2/9b9.3)"
)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum NotSignable {
    #[error("certificate is malformed")]
    MalformedCertificate,
    #[error("certificate does not match the sending address")]
    EmailMismatch,
    #[error("certificate has no Email Protection extended key usage")]
    MissingEmailProtectionEku,
    #[error("certificate extended key usage does not allow email protection")]
    WrongExtendedKeyUsage,
    #[error("certificate key usage does not allow signing")]
    KeyUsageNotForSigning,
    #[error("certificate is not yet valid")]
    NotYetValid,
    #[error("certificate has expired")]
    Expired,
    #[error("unsupported signing key")]
    UnsupportedKey,
    #[error("RSA signing key is smaller than 2048 bits")]
    WeakRsaKey,
}

/// A certificate that passed [`signing_candidate`] for one sending
/// address: the metadata the UI shows and the fingerprint a
/// per-identity preference pins. Carries no key material.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SigningCandidate {
    /// Lower-case hex SHA-256 of the leaf DER (same encoding as
    /// `SignerCertificateMetadata::sha256_fingerprint`).
    pub fingerprint: String,
    /// Subject distinguished name (RFC 4514 string form).
    pub subject: String,
    /// Issuer distinguished name (RFC 4514 string form).
    pub issuer: String,
    pub not_before: SystemTime,
    pub not_after: SystemTime,
    pub key_kind: SigningKeyKind,
}

/// Failures from an OS identity store. Messages never embed
/// certificate, address, or fingerprint values.
#[allow(
    dead_code,
    reason = "constructed by the platform identity stores (threestrands-9b9.2/9b9.3)"
)]
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum StoreError {
    #[error("signing identity store is unavailable")]
    Unavailable,
    #[error("no signing identity for that certificate")]
    NotFound,
    #[error("signing identity store failed: {0}")]
    Backend(&'static str),
}

/// Source of signing identities backed by the OS key store.
///
/// [`identities_for`](Self::identities_for) returns the candidates
/// for one sending address (implementations filter through
/// [`signing_candidate`]); when several match, the caller auto-picks
/// the one expiring last unless a preference pins a fingerprint.
/// [`signer`](Self::signer) resolves a pinned/selected fingerprint
/// (lower-case hex SHA-256, as in [`SigningCandidate::fingerprint`])
/// to a live signer; implementations should compare
/// case-insensitively. Both may block on OS prompts and belong on a
/// blocking thread.
pub trait SigningIdentityStore: Send + Sync {
    fn identities_for(
        &self,
        address: &str,
        now: SystemTime,
    ) -> Result<Vec<SigningCandidate>, StoreError>;
    fn signer(&self, fingerprint: &str) -> Result<Box<dyn SmimeSigner>, StoreError>;
    /// Whether this store holds imported identities the user can add
    /// and remove (the Linux PKCS#12 store), as opposed to a purely
    /// enumerate-only OS store (macOS Keychain, Windows `MY`). The
    /// settings UI offers import/remove controls only when true.
    fn manages_identities(&self) -> bool {
        false
    }
}

/// This platform's signing identity store, or `None` where no
/// backend exists yet. Delegates to the identity module (Windows
/// `MY` store in threestrands-9b9.3, macOS Keychain in
/// threestrands-9b9.2); signing is simply not offered where this
/// returns `None`.
pub fn platform_store() -> Option<Box<dyn SigningIdentityStore>> {
    super::identity::platform_store()
}

/// Why signing one outgoing message failed. The send path maps each
/// variant to a clear user-facing sentence (naming the sending
/// address); the variants carry no certificate, address, fingerprint,
/// digest, or signature bytes.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SigningFailure {
    #[error("no signing identity store is available on this device")]
    NoStore,
    #[error("no signing certificate is available")]
    NoCandidates,
    #[error("the pinned signing certificate is no longer available")]
    PinnedUnavailable,
    #[error(transparent)]
    Store(#[from] StoreError),
    #[error(transparent)]
    Sign(#[from] SignError),
}

/// Picks the identity to sign with: the pinned fingerprint when the
/// preference has one (which must still be among the candidates),
/// otherwise the candidate expiring last.
pub fn pick_signing_candidate<'a>(
    candidates: &'a [SigningCandidate],
    pinned_fingerprint: Option<&str>,
) -> Result<&'a SigningCandidate, SigningFailure> {
    if candidates.is_empty() {
        return Err(SigningFailure::NoCandidates);
    }
    if let Some(pinned) = pinned_fingerprint.map(str::trim).filter(|p| !p.is_empty()) {
        return candidates
            .iter()
            .find(|c| c.fingerprint.eq_ignore_ascii_case(pinned))
            .ok_or(SigningFailure::PinnedUnavailable);
    }
    candidates
        .iter()
        .max_by_key(|c| c.not_after)
        .ok_or(SigningFailure::NoCandidates)
}

pub(crate) fn fingerprint_hex(der: &[u8]) -> String {
    use std::fmt::Write as _;
    let digest = Sha256::digest(der);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Signs one unsigned message for sending: resolves the identity for
/// `address` through `store` (auto-picked or pinned by
/// `pinned_fingerprint`), then wraps it as detached
/// `multipart/signed`. [`wrap_signed`] refuses anything that cannot
/// be signed transport-safely, so callers surface the error and keep
/// the draft instead of sending unsigned.
///
/// `store` is an `Option` so the send path can pass
/// [`platform_store`] straight through: `None` (no backend on this
/// platform yet) is [`SigningFailure::NoStore`], never a silent
/// unsigned send. Store calls and signing may block on OS prompts:
/// run this on a blocking thread, never while holding the database
/// or accounts locks.
pub fn sign_for_send(
    raw: &[u8],
    store: Option<&dyn SigningIdentityStore>,
    address: &str,
    pinned_fingerprint: Option<&str>,
    now: SystemTime,
) -> Result<Vec<u8>, SigningFailure> {
    let Some(store) = store else {
        return Err(SigningFailure::NoStore);
    };
    let candidates = store.identities_for(address, now)?;
    let candidate = pick_signing_candidate(&candidates, pinned_fingerprint)?;
    let signer = store.signer(&candidate.fingerprint)?;
    // Fail closed if the store resolved a different certificate than
    // the candidate (and the user's pin) named: signing with the
    // wrong identity would silently break the preference.
    let leaf_fingerprint = signer
        .certificate_chain()
        .first()
        .map(|der| fingerprint_hex(der));
    if leaf_fingerprint
        .as_deref()
        .is_none_or(|actual| !actual.eq_ignore_ascii_case(&candidate.fingerprint))
    {
        return Err(SigningFailure::Sign(SignError::InvalidCertificate(
            "signer certificate does not match the selected identity",
        )));
    }
    Ok(wrap_signed(raw, signer.as_ref(), now)?)
}

/// What the signing UI needs for one address: whether this platform
/// has an identity store at all, and the signable candidates it
/// offers. With no store the answer is `(false, [])` — signing is
/// simply not offered, which is distinct from "store present but no
/// certificate for this address" (`(true, [])`).
pub fn signing_identities(
    store: Option<&dyn SigningIdentityStore>,
    address: &str,
    now: SystemTime,
) -> Result<(bool, Vec<SigningCandidate>), StoreError> {
    match store {
        None => Ok((false, Vec::new())),
        Some(store) => Ok((true, store.identities_for(address, now)?)),
    }
}

/// Whether `leaf_der` may sign mail sent as `address` at `now`,
/// under the same policy the Phase 1 verifier applies to a sender:
/// an `rfc822Name` SAN equal to the address (stricter than the
/// verifier, which falls back to the subject `emailAddress` when no
/// SAN exists: RFC 8550 puts new certificates' addresses in the SAN,
/// and recipients that harvest certificates, ThreeStrands included,
/// require it), explicit Email Protection EKU,
/// signing KeyUsage when present, current validity, and a supported
/// key type/size. Platform stores call this for every enumerated
/// identity so the UI only ever shows signable candidates.
#[allow(
    dead_code,
    reason = "called by the platform identity stores (threestrands-9b9.2/9b9.3); exercised by tests until they land"
)]
pub fn signing_candidate(
    leaf_der: &[u8],
    address: &str,
    now: SystemTime,
) -> Result<SigningCandidate, NotSignable> {
    let cert = Certificate::from_der(leaf_der).map_err(|_| NotSignable::MalformedCertificate)?;
    if !policy::san_emails(&cert)
        .iter()
        .any(|san| policy::addresses_equal(san, address))
    {
        return Err(NotSignable::EmailMismatch);
    }
    match cert.tbs_certificate().get_extension::<ExtendedKeyUsage>() {
        Ok(Some((_, eku))) => {
            let want: Option<ObjectIdentifier> = OID_KP_EMAIL_PROTECTION.parse().ok();
            if !want.is_some_and(|want| eku.0.contains(&want)) {
                return Err(NotSignable::WrongExtendedKeyUsage);
            }
        }
        Ok(None) => return Err(NotSignable::MissingEmailProtectionEku),
        Err(_) => return Err(NotSignable::MalformedCertificate),
    }
    if !policy::key_usage_ok(&cert) {
        return Err(NotSignable::KeyUsageNotForSigning);
    }
    let metadata = policy::certificate_metadata(&cert, leaf_der);
    if now < metadata.not_before {
        return Err(NotSignable::NotYetValid);
    }
    if now > metadata.not_after {
        return Err(NotSignable::Expired);
    }
    let key_kind = key_kind_of_cert(&cert)?;
    Ok(SigningCandidate {
        fingerprint: metadata.sha256_fingerprint,
        subject: metadata.subject,
        issuer: metadata.issuer,
        not_before: metadata.not_before,
        not_after: metadata.not_after,
        key_kind,
    })
}

/// The supported signing key kind of a leaf certificate, or why it
/// is not signable. RSA-PSS-restricted and Ed25519 keys, non-named
/// or non-P-256/P-384 EC parameters (explicit parameters are the
/// CurveBall vector the verifier also refuses), and unparseable
/// public keys all fail closed.
fn key_kind_of_cert(cert: &Certificate) -> Result<SigningKeyKind, NotSignable> {
    let spki = cert.tbs_certificate().subject_public_key_info();
    match spki.algorithm.oid {
        OID_RSA_ENCRYPTION => {
            if rsa_bit_width(cert) < MIN_RSA_BITS {
                return Err(NotSignable::WeakRsaKey);
            }
            // Same parse the verifier performs; a modulus we cannot
            // read as an RSA public key is a malformed certificate.
            let bytes = spki_key_bytes(cert).ok_or(NotSignable::MalformedCertificate)?;
            use rsa::pkcs1::DecodeRsaPublicKey;
            rsa::PublicKey::from_pkcs1_der(&bytes)
                .map_err(|_| NotSignable::MalformedCertificate)?;
            Ok(SigningKeyKind::Rsa)
        }
        OID_EC_PUBLIC_KEY => {
            let params = spki
                .algorithm
                .parameters
                .as_ref()
                .ok_or(NotSignable::MalformedCertificate)?;
            let curve_oid: ObjectIdentifier = params
                .decode_as()
                .map_err(|_| NotSignable::MalformedCertificate)?;
            let point = spki_key_bytes(cert).ok_or(NotSignable::MalformedCertificate)?;
            let (kind, point_ok) = match curve_oid {
                OID_CURVE_P256 => (
                    SigningKeyKind::EcP256,
                    p256::ecdsa::VerifyingKey::from_sec1_bytes(&point).is_ok(),
                ),
                OID_CURVE_P384 => (
                    SigningKeyKind::EcP384,
                    p384::ecdsa::VerifyingKey::from_sec1_bytes(&point).is_ok(),
                ),
                _ => return Err(NotSignable::UnsupportedKey),
            };
            if !point_ok {
                return Err(NotSignable::MalformedCertificate);
            }
            Ok(kind)
        }
        _ => Err(NotSignable::UnsupportedKey),
    }
}

fn spki_key_bytes(cert: &Certificate) -> Option<Vec<u8>> {
    cert.tbs_certificate()
        .subject_public_key_info()
        .subject_public_key
        .as_bytes()
        .map(|bytes| bytes.to_vec())
}

/// Bit width of an RSA modulus, read from the PKCS#1 public key in
/// the certificate SPKI. Mirrors `cms.rs` so candidate selection and
/// verification agree on "weak". Returns 0 when the structure does
/// not parse (callers treat that as weak/malformed, never trusted).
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
        Some(first) => (modulus.len() - first) * 8 - modulus[first].leading_zeros() as usize,
    }
}

/// Read one DER TLV at `offset`: `(tag, content)`. Definite lengths
/// only (short form and up to 4 length bytes), as in `cms.rs`.
fn read_tlv(bytes: &[u8], offset: usize) -> Option<(u8, &[u8])> {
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
    Some((tag, bytes.get(start..end)?))
}

/// Build a detached CMS `ContentInfo` (`SignedData` v1) over
/// `content`: `issuerAndSerialNumber` signer identification, the
/// signer's chain in `certificates` (leaf first, no root), detached
/// `id-data` encapsulated content, and signed attributes
/// `contentType`, `signingTime` (from `now`), `messageDigest`, and
/// `smimeCapabilities` (AES-256-CBC, AES-128-CBC, in preference
/// order). The signature covers the DER SET OF encoding of the
/// signed attributes, passed to [`SmimeSigner::sign`].
///
/// The leaf is re-checked against the signer's claimed key kind so
/// a mismatched or weak leaf fails here rather than producing mail
/// every verifier rejects.
pub fn signed_data(
    content: &[u8],
    signer: &dyn SmimeSigner,
    now: SystemTime,
) -> Result<Vec<u8>, SignError> {
    let chain = signer.certificate_chain();
    if chain.is_empty() {
        return Err(SignError::NoCertificate);
    }
    if chain.len() > MAX_CERTIFICATES {
        return Err(SignError::InvalidCertificate("certificate chain too long"));
    }
    let mut certs: Vec<Certificate> = Vec::with_capacity(chain.len());
    for der in chain {
        let cert = Certificate::from_der(der)
            .map_err(|_| SignError::InvalidCertificate("unparseable certificate"))?;
        certs.push(cert);
    }
    let leaf = certs.first().ok_or(SignError::NoCertificate)?;
    let leaf_kind = key_kind_of_cert(leaf).map_err(|err| match err {
        NotSignable::WeakRsaKey | NotSignable::UnsupportedKey => SignError::UnsupportedKey,
        _ => SignError::InvalidCertificate("unusable leaf certificate"),
    })?;
    if leaf_kind != signer.key_kind() {
        return Err(SignError::InvalidCertificate(
            "signer key does not match the leaf certificate",
        ));
    }
    let kind = signer.key_kind();
    let digest_alg = AlgorithmIdentifierOwned {
        oid: kind.digest_oid(),
        parameters: None,
    };
    let signature_algorithm = match kind {
        SigningKeyKind::Rsa => AlgorithmIdentifierOwned {
            oid: OID_RSA_ENCRYPTION,
            parameters: Some(Any::null()),
        },
        SigningKeyKind::EcP256 => AlgorithmIdentifierOwned {
            oid: OID_ECDSA_WITH_SHA256,
            parameters: None,
        },
        SigningKeyKind::EcP384 => AlgorithmIdentifierOwned {
            oid: OID_ECDSA_WITH_SHA384,
            parameters: None,
        },
    };

    let message_digest = kind.digest(content);
    let signing_time = Time::try_from(now).map_err(|_| SignError::Encoding)?;
    let attrs: SetOfVec<Attribute> = SetOfVec::try_from(vec![
        attribute(OID_CONTENT_TYPE, any_of(&OID_ID_DATA)?)?,
        attribute(
            OID_MESSAGE_DIGEST,
            any_of(&OctetString::new(message_digest.as_slice()).map_err(|_| SignError::Encoding)?)?,
        )?,
        attribute(OID_SIGNING_TIME, any_of(&signing_time)?)?,
        attribute(OID_SMIME_CAPABILITIES, smime_capabilities_any()?)?,
    ])
    .map_err(|_| SignError::Encoding)?;
    let attrs_der = attrs.to_der().map_err(|_| SignError::Encoding)?;
    let signature = signer.sign(&attrs_der)?;
    if signature.is_empty() {
        return Err(SignError::Signer("empty signature"));
    }

    let tbs = leaf.tbs_certificate();
    let signer_info = SignerInfo {
        version: CmsVersion::V1,
        sid: SignerIdentifier::IssuerAndSerialNumber(IssuerAndSerialNumber {
            issuer: tbs.issuer().clone(),
            serial_number: tbs.serial_number().clone(),
        }),
        digest_alg: digest_alg.clone(),
        signed_attrs: Some(attrs),
        signature_algorithm,
        signature: OctetString::new(signature.as_slice()).map_err(|_| SignError::Encoding)?,
        unsigned_attrs: None,
    };
    let certificates: Vec<CertificateChoices> = certs
        .into_iter()
        .map(CertificateChoices::Certificate)
        .collect();
    let signed_data = SignedData {
        version: CmsVersion::V1,
        digest_algorithms: SetOfVec::try_from(vec![digest_alg]).map_err(|_| SignError::Encoding)?,
        encap_content_info: EncapsulatedContentInfo {
            econtent_type: OID_ID_DATA,
            econtent: None,
        },
        certificates: Some(
            CertificateSet::try_from(certificates).map_err(|_| SignError::Encoding)?,
        ),
        crls: None,
        signer_infos: SignerInfos::try_from(vec![signer_info]).map_err(|_| SignError::Encoding)?,
    };
    let info = ContentInfo {
        content_type: OID_ID_SIGNED_DATA,
        content: any_of(&signed_data)?,
    };
    info.to_der().map_err(|_| SignError::Encoding)
}

fn any_of<T: Encode>(value: &T) -> Result<Any, SignError> {
    let der = value.to_der().map_err(|_| SignError::Encoding)?;
    AnyRef::try_from(der.as_slice())
        .map(Any::from)
        .map_err(|_| SignError::Encoding)
}

fn attribute(oid: ObjectIdentifier, value: Any) -> Result<Attribute, SignError> {
    Ok(Attribute {
        oid,
        values: SetOfVec::try_from(vec![value]).map_err(|_| SignError::Encoding)?,
    })
}

/// The `smimeCapabilities` value advertising AES-256-CBC then
/// AES-128-CBC: `SEQUENCE OF SEQUENCE { OID }` with no parameters,
/// matching what OpenSSL/LibreSSL emit. Hand-encoded because the
/// `cms` crate exposes no SMIME-capabilities types and the builder
/// feature stays off.
fn smime_capabilities_any() -> Result<Any, SignError> {
    let mut caps = Vec::new();
    for oid in [OID_AES256_CBC, OID_AES128_CBC] {
        let oid_der = oid.to_der().map_err(|_| SignError::Encoding)?;
        caps.extend_from_slice(&der_tlv(0x30, &oid_der));
    }
    let der = der_tlv(0x30, &caps);
    AnyRef::try_from(der.as_slice())
        .map(Any::from)
        .map_err(|_| SignError::Encoding)
}

fn der_tlv(tag: u8, content: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(content.len() + 5);
    out.push(tag);
    let len = content.len();
    if len < 0x80 {
        out.push(len as u8);
    } else {
        let mut len_bytes = [0u8; 8];
        let mut n = 0usize;
        let mut v = len;
        while v > 0 {
            n += 1;
            len_bytes[8 - n] = (v & 0xff) as u8;
            v >>= 8;
        }
        out.push(0x80 | n as u8);
        out.extend_from_slice(&len_bytes[8 - n..]);
    }
    out.extend_from_slice(content);
    out
}

/// Content headers that move from the top level into the signed
/// entity (RFC 1847): everything else stays top-level in the
/// `multipart/signed` message.
const MOVED_HEADERS: [&str; 5] = [
    "content-type",
    "content-transfer-encoding",
    "content-disposition",
    "content-id",
    "content-description",
];

/// Wrap an unsigned message (as `correspondence::mime::build_message`
/// produces it) into a detached `multipart/signed` message signed by
/// `signer` at `now`.
///
/// Top-level headers stay top-level except the content headers
/// ([`MOVED_HEADERS`]), which move into the signed entity. Bare LFs
/// are normalised to CRLF first. The signed entity must survive
/// 7-bit transport unchanged — CRLF endings, only 7-bit bytes,
/// lines ≤ 998 octets, no trailing whitespace, no line beginning
/// `From ` — so unsafe *text* leaf bodies are re-encoded as
/// quoted-printable (with their `Content-Transfer-Encoding` header
/// rewritten); anything still unsafe after that (for example a raw
/// binary leaf, or an over-long header line) is refused rather than
/// signed into bytes a relay would mangle. The bytes signed are
/// exactly the bytes placed between the boundaries, and the random
/// boundary is checked not to occur in the entity. Part 2 is
/// `application/pkcs7-signature; name="smime.p7s"`, base64, with an
/// matching attachment disposition.
///
/// An already-signed (`multipart/signed`) input, an input with no
/// header block, and malformed multipart structure are refused.
/// Signing was requested by the caller, so every failure here is an
/// error the caller surfaces — never a silent unsigned send.
pub fn wrap_signed(
    raw: &[u8],
    signer: &dyn SmimeSigner,
    now: SystemTime,
) -> Result<Vec<u8>, SignError> {
    if raw.is_empty() {
        return Err(SignError::Malformed("empty message"));
    }
    let normalized = detect::lf_to_crlf(raw);
    let (outer, moved, body) = split_top_level(&normalized)?;
    if contains_bare_cr_or_lf(&outer) {
        return Err(SignError::Malformed("bare carriage return in headers"));
    }

    let mut entity = moved;
    entity.extend_from_slice(b"\r\n");
    entity.extend_from_slice(&body);

    // Re-signing a signed message would nest one multipart/signed
    // inside another and produce mail nobody accepts.
    let entity_headers = detect::root_headers(&entity);
    if let Some(ct) = entity_headers
        .get("Content-Type")
        .map(detect::parse_content_type)
    {
        if ct.media == "multipart/signed" {
            return Err(SignError::Malformed("message is already signed"));
        }
    }

    let processed = process_entity(&entity, 0)?;
    if let Some(violation) = transport_violation(&processed) {
        return Err(SignError::UnsafeTransport(violation));
    }

    let boundary = pick_boundary(&processed)?;
    let kind = signer.key_kind();
    let cms_der = signed_data(&processed, signer, now)?;

    let mut out = Vec::with_capacity(processed.len() + cms_der.len() * 2 + 512);
    out.extend_from_slice(&outer);
    out.extend_from_slice(
        format!(
            "Content-Type: multipart/signed; \
             protocol=\"application/pkcs7-signature\"; \
             micalg={}; boundary=\"{boundary}\"\r\n\r\n",
            kind.micalg()
        )
        .as_bytes(),
    );
    out.extend_from_slice(b"--");
    out.extend_from_slice(boundary.as_bytes());
    out.extend_from_slice(b"\r\n");
    out.extend_from_slice(&processed);
    out.extend_from_slice(b"\r\n--");
    out.extend_from_slice(boundary.as_bytes());
    out.extend_from_slice(b"\r\n");
    out.extend_from_slice(
        b"Content-Type: application/pkcs7-signature; name=\"smime.p7s\"\r\n\
          Content-Transfer-Encoding: base64\r\n\
          Content-Disposition: attachment; filename=\"smime.p7s\"\r\n\r\n",
    );
    out.extend_from_slice(&base64_wrapped(&cms_der));
    out.extend_from_slice(b"--");
    out.extend_from_slice(boundary.as_bytes());
    out.extend_from_slice(b"--\r\n");
    Ok(out)
}

fn base64_wrapped(data: &[u8]) -> Vec<u8> {
    use base64::Engine;
    let encoded = base64::engine::general_purpose::STANDARD.encode(data);
    let mut out = Vec::with_capacity(encoded.len() + encoded.len() / 32);
    for chunk in encoded.as_bytes().chunks(64) {
        out.extend_from_slice(chunk);
        out.extend_from_slice(b"\r\n");
    }
    out
}

fn contains_bare_cr_or_lf(bytes: &[u8]) -> bool {
    bytes
        .iter()
        .enumerate()
        .any(|(i, b)| *b == b'\n' && (i == 0 || bytes.get(i - 1) != Some(&b'\r')))
        || bytes
            .iter()
            .enumerate()
            .any(|(i, b)| *b == b'\r' && bytes.get(i + 1) != Some(&b'\n'))
}

fn pick_boundary(entity: &[u8]) -> Result<String, SignError> {
    for _ in 0..16 {
        let boundary = format!("----=_Part_{}", uuid::Uuid::new_v4().simple());
        let needle = boundary.as_bytes();
        let collides =
            needle.len() <= entity.len() && entity.windows(needle.len()).any(|w| w == needle);
        if !collides {
            return Ok(boundary);
        }
    }
    Err(SignError::Malformed("could not generate a boundary"))
}

/// One physical line as `(start, content_end, next_start)`;
/// `content_end` excludes the CRLF/LF ending.
fn collect_lines(bytes: &[u8]) -> Vec<(usize, usize, usize)> {
    let mut lines = Vec::new();
    let mut pos = 0usize;
    while pos < bytes.len() {
        match bytes[pos..].iter().position(|b| *b == b'\n') {
            Some(nl) => {
                let line_end = pos + nl;
                let content_end = if line_end > pos && bytes.get(line_end - 1) == Some(&b'\r') {
                    line_end - 1
                } else {
                    line_end
                };
                lines.push((pos, content_end, line_end + 1));
                pos = line_end + 1;
            }
            None => {
                lines.push((pos, bytes.len(), bytes.len()));
                break;
            }
        }
    }
    lines
}

/// Parse one header line's name (before the first colon) as
/// lower-case; `None` when the line is not a header line (no
/// colon, empty name, or whitespace inside the name).
fn header_name(content: &[u8]) -> Option<String> {
    let colon = content.iter().position(|b| *b == b':')?;
    let name = &content[..colon];
    if name.is_empty() || name.iter().any(|b| *b == b' ' || *b == b'\t') {
        return None;
    }
    Some(String::from_utf8_lossy(name).to_ascii_lowercase())
}

/// Split a normalised top-level message into (outer header bytes,
/// moved content-header bytes, body). Header groups keep their raw
/// lines, continuations included, and always end with CRLF.
fn split_top_level(normalized: &[u8]) -> Result<(Vec<u8>, Vec<u8>, Vec<u8>), SignError> {
    let mut groups: Vec<(String, Vec<u8>)> = Vec::new();
    let mut body_start: Option<usize> = None;
    for (start, content_end, next) in collect_lines(normalized) {
        let content = &normalized[start..content_end];
        if content.is_empty() {
            body_start = Some(next);
            break;
        }
        if content.first().is_some_and(|b| *b == b' ' || *b == b'\t') {
            let Some((_, raw)) = groups.last_mut() else {
                return Err(SignError::Malformed("continuation before any header"));
            };
            raw.extend_from_slice(&normalized[start..next]);
            continue;
        }
        let Some(name) = header_name(content) else {
            return Err(SignError::Malformed("line in header block is not a header"));
        };
        groups.push((name, normalized[start..next].to_vec()));
    }
    if groups.is_empty() {
        return Err(SignError::Malformed("missing header block"));
    }
    let body = match body_start {
        Some(start) => normalized.get(start..).unwrap_or(&[]).to_vec(),
        None => Vec::new(),
    };
    let mut outer = Vec::new();
    let mut moved = Vec::new();
    for (name, raw) in &groups {
        let target = if MOVED_HEADERS.contains(&name.as_str()) {
            &mut moved
        } else {
            &mut outer
        };
        target.extend_from_slice(raw);
        if !raw.ends_with(b"\r\n") {
            target.extend_from_slice(b"\r\n");
        }
    }
    Ok((outer, moved, body))
}

/// The header block / body split of one MIME entity (headers end at
/// the first blank line, or at the first non-header line, mirroring
/// `detect::root_headers`).
struct EntitySplit {
    /// End of the header block, excluding the blank-line separator.
    block_end: usize,
    /// Start of the body.
    body_start: usize,
}

fn entity_split(bytes: &[u8]) -> EntitySplit {
    for (start, content_end, next) in collect_lines(bytes) {
        let content = &bytes[start..content_end];
        if content.is_empty() {
            return EntitySplit {
                block_end: start,
                body_start: next,
            };
        }
        let is_continuation =
            start != 0 && content.first().is_some_and(|b| *b == b' ' || *b == b'\t');
        if !is_continuation && header_name(content).is_none() {
            return EntitySplit {
                block_end: start,
                body_start: start,
            };
        }
    }
    EntitySplit {
        block_end: bytes.len(),
        body_start: bytes.len(),
    }
}

/// Re-encode unsafe text leaf bodies as quoted-printable,
/// recursively for multipart entities. Entities that need no change
/// are returned byte-for-byte; the caller re-validates the result
/// as a whole, so anything this cannot fix is refused there.
fn process_entity(bytes: &[u8], depth: usize) -> Result<Vec<u8>, SignError> {
    if depth > MAX_SIGN_ENTITY_DEPTH {
        return Err(SignError::Malformed("message nesting too deep to sign"));
    }
    let split = entity_split(bytes);
    let headers = detect::root_headers(bytes);
    let content_type = headers.get("Content-Type").map(detect::parse_content_type);
    let cte = headers
        .get("Content-Transfer-Encoding")
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();

    if let Some(ct) = &content_type {
        if ct.media.starts_with("multipart/")
            && !matches!(cte.as_str(), "base64" | "quoted-printable")
        {
            let boundary = ct
                .param("boundary")
                .filter(|b| !b.is_empty())
                .ok_or(SignError::Malformed("multipart entity without a boundary"))?;
            return process_multipart(bytes, split.body_start, boundary, depth);
        }
    }

    let is_text = match &content_type {
        // No Content-Type defaults to text/plain (RFC 2045 §5.1).
        None => true,
        Some(ct) => ct.media.starts_with("text/"),
    };
    if !is_text || cte == "base64" {
        return Ok(bytes.to_vec());
    }
    let body = bytes.get(split.body_start..).unwrap_or(&[]);
    if transport_violation(body).is_none() {
        return Ok(bytes.to_vec());
    }
    // Unsafe text leaf. A quoted-printable body can still be unsafe
    // on the wire (mail-builder leaves a literal `From ` line in its
    // QP output), so decode it first and re-encode our way.
    let source: Vec<u8> = if cte == "quoted-printable" {
        detect::decode_transfer(body, "quoted-printable").unwrap_or_else(|_| body.to_vec())
    } else {
        body.to_vec()
    };
    let Some(new_block) = rebuild_headers_qp(&bytes[..split.block_end]) else {
        return Ok(bytes.to_vec());
    };
    let mut out = new_block;
    out.extend_from_slice(b"\r\n");
    out.extend_from_slice(&qp_encode(&source));
    Ok(out)
}

/// Rebuild a leaf header block with `Content-Transfer-Encoding:
/// quoted-printable`, preserving every other header's raw lines.
/// `None` when the block does not parse cleanly as headers (the
/// caller then leaves the entity unchanged and validation refuses
/// it if it is still unsafe).
fn rebuild_headers_qp(block: &[u8]) -> Option<Vec<u8>> {
    if block.is_empty() {
        return Some(
            b"Content-Type: text/plain; charset=utf-8\r\n\
              Content-Transfer-Encoding: quoted-printable\r\n"
                .to_vec(),
        );
    }
    let mut out = Vec::with_capacity(block.len() + 48);
    let lines = collect_lines(block);
    let mut i = 0usize;
    let mut seen_any = false;
    while i < lines.len() {
        let (start, content_end, _) = lines[i];
        let content = &block[start..content_end];
        if content.first().is_some_and(|b| *b == b' ' || *b == b'\t') {
            return None;
        }
        let name = header_name(content)?;
        seen_any = true;
        let mut end = lines[i].2;
        let mut j = i + 1;
        while j < lines.len() {
            let (nstart, ncontent_end, nnext) = lines[j];
            let ncontent = &block[nstart..ncontent_end];
            if ncontent.first().is_some_and(|b| *b == b' ' || *b == b'\t') {
                end = nnext;
                j += 1;
            } else {
                break;
            }
        }
        if name != "content-transfer-encoding" {
            out.extend_from_slice(&block[start..end]);
            if !block[start..end].ends_with(b"\r\n") {
                out.extend_from_slice(b"\r\n");
            }
        }
        i = j;
    }
    if !seen_any {
        return None;
    }
    out.extend_from_slice(b"Content-Transfer-Encoding: quoted-printable\r\n");
    Some(out)
}

struct MultipartDelimiter {
    line_start: usize,
    next_start: usize,
    is_close: bool,
}

fn delimiter_match(content: &[u8], boundary: &str) -> Option<bool> {
    let mut expected = Vec::with_capacity(boundary.len() + 2);
    expected.extend_from_slice(b"--");
    expected.extend_from_slice(boundary.as_bytes());
    let rest = content.strip_prefix(expected.as_slice())?;
    let (rest, is_close) = match rest.strip_prefix(b"--") {
        Some(after) => (after, true),
        None => (rest, false),
    };
    if rest.iter().all(|b| *b == b' ' || *b == b'\t') {
        Some(is_close)
    } else {
        None
    }
}

fn process_multipart(
    bytes: &[u8],
    body_start: usize,
    boundary: &str,
    depth: usize,
) -> Result<Vec<u8>, SignError> {
    let body = bytes.get(body_start..).unwrap_or(&[]);
    let mut delimiters: Vec<MultipartDelimiter> = Vec::new();
    for (start, content_end, next) in collect_lines(body) {
        if let Some(is_close) = delimiter_match(&body[start..content_end], boundary) {
            delimiters.push(MultipartDelimiter {
                line_start: start,
                next_start: next,
                is_close,
            });
        }
    }
    let malformed = || SignError::Malformed("malformed multipart entity");
    if delimiters.len() < 2
        || !delimiters.last().is_some_and(|d| d.is_close)
        || delimiters[..delimiters.len() - 1]
            .iter()
            .any(|d| d.is_close)
    {
        return Err(malformed());
    }

    let part_end = |to_line_start: usize| -> usize {
        if to_line_start >= 2 && body.get(to_line_start - 2..to_line_start) == Some(b"\r\n") {
            to_line_start - 2
        } else if to_line_start >= 1 && body.get(to_line_start - 1..to_line_start) == Some(b"\n") {
            to_line_start - 1
        } else {
            to_line_start
        }
    };

    let mut new_body = Vec::with_capacity(body.len());
    let mut cursor = delimiters[0].line_start;
    for i in 0..delimiters.len() - 1 {
        let part_start = delimiters[i].next_start;
        let end = part_end(delimiters[i + 1].line_start);
        let part = body.get(part_start..end).ok_or_else(malformed)?;
        let processed = process_entity(part, depth + 1)?;
        new_body.extend_from_slice(body.get(cursor..part_start).unwrap_or(&[]));
        new_body.extend_from_slice(&processed);
        cursor = end;
    }
    new_body.extend_from_slice(body.get(cursor..).unwrap_or(&[]));

    let mut out = Vec::with_capacity(bytes.len());
    out.extend_from_slice(bytes.get(..body_start).unwrap_or(&[]));
    out.extend_from_slice(&new_body);
    Ok(out)
}

/// The first transport-safety violation in `bytes`, as a static
/// description, or `None` when the bytes are safe to sign: CRLF
/// line endings only, 7-bit bytes only (tab allowed), every line
/// ≤ 998 octets, no trailing whitespace, no line beginning `From `.
fn transport_violation(bytes: &[u8]) -> Option<&'static str> {
    for (i, b) in bytes.iter().enumerate() {
        match *b {
            b'\n' => {
                if i == 0 || bytes.get(i - 1) != Some(&b'\r') {
                    return Some("bare line feed");
                }
            }
            b'\r' => {
                if bytes.get(i + 1) != Some(&b'\n') {
                    return Some("bare carriage return");
                }
            }
            0x80..=0xff => return Some("non-7bit byte"),
            0x00..=0x08 | 0x0b | 0x0c | 0x0e..=0x1f | 0x7f => {
                return Some("control byte");
            }
            _ => {}
        }
    }
    for (start, content_end, _) in collect_lines(bytes) {
        let content = &bytes[start..content_end];
        if content.len() > MAX_SIGNED_LINE {
            return Some("line exceeds 998 octets");
        }
        if content.last().is_some_and(|b| *b == b' ' || *b == b'\t') {
            return Some("trailing whitespace");
        }
        if content.starts_with(b"From ") {
            return Some("line begins with From");
        }
    }
    None
}

/// Quoted-printable encode a CRLF-normalised body (RFC 2045 §6.7):
/// `=` and non-printable/8-bit bytes escaped, trailing whitespace
/// escaped, a leading `From ` broken up, soft breaks keeping every
/// line ≤ 76 octets, hard CRLF breaks preserved.
fn qp_encode(body: &[u8]) -> Vec<u8> {
    let ended_with_crlf = body.ends_with(b"\r\n");
    let mut out: Vec<u8> = Vec::with_capacity(body.len() + body.len() / 8 + 16);
    for (index, (start, content_end, _)) in collect_lines(body).into_iter().enumerate() {
        if index > 0 {
            out.extend_from_slice(b"\r\n");
        }
        out.extend_from_slice(&qp_encode_line(&body[start..content_end]));
    }
    if ended_with_crlf {
        out.extend_from_slice(b"\r\n");
    }
    out
}

fn qp_encode_line(line: &[u8]) -> Vec<u8> {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let trailing_ws_start = line
        .iter()
        .rposition(|b| *b != b' ' && *b != b'\t')
        .map(|i| i + 1)
        .unwrap_or(0);
    let from_line = line.starts_with(b"From ");
    let mut out = Vec::with_capacity(line.len() + 8);
    let mut col = 0usize;
    let push_token = |out: &mut Vec<u8>, col: &mut usize, token: &[u8]| {
        if *col + token.len() > 75 {
            out.extend_from_slice(b"=\r\n");
            *col = 0;
        }
        out.extend_from_slice(token);
        *col += token.len();
    };
    for (idx, b) in line.iter().enumerate() {
        let byte = *b;
        let escaped = byte == b'='
            || byte >= 0x7f
            || (byte < 0x20 && byte != b'\t')
            || (idx >= trailing_ws_start && matches!(byte, b' ' | b'\t'))
            || (idx == 0 && from_line);
        if escaped {
            let token = [b'=', HEX[(byte >> 4) as usize], HEX[(byte & 0x0f) as usize]];
            push_token(&mut out, &mut col, &token);
        } else {
            push_token(&mut out, &mut col, &[*b]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::{Duration, UNIX_EPOCH};

    use base64::Engine as _;

    use super::*;
    use crate::smime::cms;
    use crate::smime::trust::MockTrustVerifier;
    use crate::smime::{verify, SmimeKind, SmimeOutcome};

    fn at(secs: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(secs)
    }

    fn test_now() -> SystemTime {
        at(1_900_000_000)
    }

    /// Software test signer backed by an rcgen key (test-only
    /// dependency, as in `tests.rs`). `rcgen`'s sign hashes with the
    /// key's algorithm and returns CMS-format bytes, which is
    /// exactly the [`SmimeSigner::sign`] contract.
    #[derive(Clone)]
    struct SoftwareSigner {
        inner: Arc<SoftwareInner>,
    }

    struct SoftwareInner {
        chain: Vec<Vec<u8>>,
        kind: SigningKeyKind,
        key: rcgen::KeyPair,
    }

    impl SoftwareSigner {
        fn new(chain: Vec<Vec<u8>>, kind: SigningKeyKind, key: rcgen::KeyPair) -> Self {
            Self {
                inner: Arc::new(SoftwareInner { chain, kind, key }),
            }
        }
    }

    impl SmimeSigner for SoftwareSigner {
        fn certificate_chain(&self) -> &[Vec<u8>] {
            &self.inner.chain
        }
        fn key_kind(&self) -> SigningKeyKind {
            self.inner.kind
        }
        fn sign(&self, message: &[u8]) -> Result<Vec<u8>, SignError> {
            use rcgen::SigningKey as _;
            self.inner
                .key
                .sign(message)
                .map_err(|_| SignError::Signer("software test signer failed"))
        }
    }

    struct StubSigner {
        chain: Vec<Vec<u8>>,
        kind: SigningKeyKind,
        result: Result<Vec<u8>, SignError>,
    }

    impl SmimeSigner for StubSigner {
        fn certificate_chain(&self) -> &[Vec<u8>] {
            &self.chain
        }
        fn key_kind(&self) -> SigningKeyKind {
            self.kind
        }
        fn sign(&self, _message: &[u8]) -> Result<Vec<u8>, SignError> {
            self.result.clone()
        }
    }

    fn cert_params(email: &str) -> rcgen::CertificateParams {
        use rcgen::{DnType, ExtendedKeyUsagePurpose, KeyUsagePurpose, SanType};
        let mut params = rcgen::CertificateParams::new(vec![]).expect("rcgen params");
        params.not_before = at(1_700_000_000).into();
        params.not_after = at(2_000_000_000).into();
        params.distinguished_name = rcgen::DistinguishedName::new();
        params
            .distinguished_name
            .push(DnType::CommonName, "Test Signer");
        params.subject_alt_names = vec![SanType::Rfc822Name(email.try_into().expect("IA5 SAN"))];
        params.key_usages = vec![
            KeyUsagePurpose::DigitalSignature,
            KeyUsagePurpose::ContentCommitment,
        ];
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::EmailProtection];
        params
    }

    fn self_signed_der(key: &rcgen::KeyPair, email: &str) -> Vec<u8> {
        cert_params(email)
            .self_signed(key)
            .expect("rcgen self-signed cert")
            .der()
            .to_vec()
    }

    /// One shared RSA-2048 key (rcgen cannot generate RSA keys);
    /// generated once with the `rsa` crate from a fixed seed, as in
    /// `tests.rs`. Test-only material, generated in-process.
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

    fn owned_rsa_key() -> rcgen::KeyPair {
        let der = shared_rsa_key().serialize_der();
        let pkcs8 = <_>::from(der.as_slice());
        rcgen::KeyPair::from_pkcs8_der_and_sign_algo(&pkcs8, &rcgen::PKCS_RSA_SHA256)
            .expect("rcgen accepts the test RSA key")
    }

    fn rsa_signer(email: &str) -> SoftwareSigner {
        let key = owned_rsa_key();
        SoftwareSigner::new(vec![self_signed_der(&key, email)], SigningKeyKind::Rsa, key)
    }

    fn ec_signer(kind: SigningKeyKind, email: &str) -> SoftwareSigner {
        let key = match kind {
            SigningKeyKind::EcP256 => {
                rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).expect("P-256 key")
            }
            SigningKeyKind::EcP384 => {
                rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P384_SHA384).expect("P-384 key")
            }
            SigningKeyKind::Rsa => unreachable!("EC signer kinds only"),
        };
        SoftwareSigner::new(vec![self_signed_der(&key, email)], kind, key)
    }

    fn make_ca() -> (Vec<u8>, rcgen::Issuer<'static, rcgen::KeyPair>) {
        use rcgen::{BasicConstraints, DnType, IsCa, KeyUsagePurpose};
        let mut params = rcgen::CertificateParams::new(vec![]).expect("CA params");
        params.not_before = at(1_700_000_000).into();
        params.not_after = at(2_000_000_000).into();
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params.distinguished_name = rcgen::DistinguishedName::new();
        params
            .distinguished_name
            .push(DnType::CommonName, "Test CA");
        params.key_usages = vec![
            KeyUsagePurpose::DigitalSignature,
            KeyUsagePurpose::KeyCertSign,
            KeyUsagePurpose::CrlSign,
        ];
        let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).expect("CA key");
        let cert = params.self_signed(&key).expect("CA self-signed");
        let der = cert.der().to_vec();
        (der, rcgen::Issuer::new(params, key))
    }

    /// An RSA signer whose leaf expires at `not_after` (epoch
    /// seconds), for candidate-picking tests.
    fn rsa_signer_expiring(email: &str, not_after: u64) -> SoftwareSigner {
        let key = owned_rsa_key();
        let mut params = cert_params(email);
        params.not_after = at(not_after).into();
        let der = params
            .self_signed(&key)
            .expect("expiring cert")
            .der()
            .to_vec();
        SoftwareSigner::new(vec![der], SigningKeyKind::Rsa, key)
    }

    fn candidate_of(signer: &SoftwareSigner, email: &str) -> SigningCandidate {
        signing_candidate(&signer.certificate_chain()[0], email, test_now())
            .expect("test signer is a signing candidate")
    }

    /// A fake OS identity store over software signers, in the shape
    /// the platform stores implement: candidates per address, and a
    /// signer resolved by fingerprint.
    struct FakeStore {
        entries: Vec<(String, SigningCandidate, SoftwareSigner)>,
        identities_error: Option<StoreError>,
    }

    impl FakeStore {
        fn new() -> Self {
            Self {
                entries: Vec::new(),
                identities_error: None,
            }
        }
        fn with_signer(&mut self, email: &str, signer: SoftwareSigner) {
            let candidate = candidate_of(&signer, email);
            self.entries.push((email.to_string(), candidate, signer));
        }
    }

    impl SigningIdentityStore for FakeStore {
        fn identities_for(
            &self,
            address: &str,
            _now: SystemTime,
        ) -> Result<Vec<SigningCandidate>, StoreError> {
            if let Some(error) = &self.identities_error {
                return Err(error.clone());
            }
            Ok(self
                .entries
                .iter()
                .filter(|(email, _, _)| email.eq_ignore_ascii_case(address))
                .map(|(_, candidate, _)| candidate.clone())
                .collect())
        }
        fn signer(&self, fingerprint: &str) -> Result<Box<dyn SmimeSigner>, StoreError> {
            self.entries
                .iter()
                .find(|(_, candidate, _)| candidate.fingerprint.eq_ignore_ascii_case(fingerprint))
                .map(|(_, _, signer)| Box::new(signer.clone()) as Box<dyn SmimeSigner>)
                .ok_or(StoreError::NotFound)
        }
    }

    fn rsa_signer_issued() -> SoftwareSigner {
        let (ca_der, issuer) = make_ca();
        let key = owned_rsa_key();
        let leaf = cert_params("alice@example.com")
            .signed_by(&key, &issuer)
            .expect("leaf signed by CA");
        SoftwareSigner::new(vec![leaf.der().to_vec(), ca_der], SigningKeyKind::Rsa, key)
    }

    const SIMPLE: &[u8] = b"From: Alice Example <alice@example.com>\r\n\
To: Bob <bob@example.com>\r\n\
Subject: signed hi\r\n\
Message-ID: <sign-test-1@example.com>\r\n\
MIME-Version: 1.0\r\n\
Content-Type: text/plain; charset=utf-8\r\n\
Content-Transfer-Encoding: 7bit\r\n\r\n\
Hello signed world.\r\n\
Second line.\r\n";

    fn assert_trusted(wrapped: &[u8], now: SystemTime) -> crate::smime::VerificationReport {
        let report = verify(wrapped, &MockTrustVerifier::trusted(), now, true);
        assert_eq!(report.kind, SmimeKind::DetachedSigned, "{report:?}");
        assert_eq!(report.outcome, SmimeOutcome::Trusted, "{report:?}");
        report
    }

    #[test]
    fn round_trip_every_key_kind_through_the_verifier() {
        let cases: Vec<(SoftwareSigner, &str, &str)> = vec![
            (
                rsa_signer("alice@example.com"),
                "SHA-256",
                "RSASSA-PKCS1-v1_5",
            ),
            (
                ec_signer(SigningKeyKind::EcP256, "alice@example.com"),
                "SHA-256",
                "ECDSA-with-SHA256",
            ),
            (
                ec_signer(SigningKeyKind::EcP384, "alice@example.com"),
                "SHA-384",
                "ECDSA-with-SHA384",
            ),
        ];
        for (signer, digest_name, sig_name) in cases {
            let wrapped = wrap_signed(SIMPLE, &signer, test_now()).expect("wrap signs");
            let report = assert_trusted(&wrapped, test_now());
            assert_eq!(report.signers.len(), 1);
            assert_eq!(report.signers[0].digest_algorithm, digest_name);
            assert_eq!(report.signers[0].signature_algorithm, sig_name);
            assert_eq!(
                report.signers[0].signing_time,
                Some(test_now()),
                "signingTime comes from `now`"
            );
        }
    }

    fn verified_fingerprint(wrapped: &[u8]) -> String {
        let report = assert_trusted(wrapped, test_now());
        report.signers[0]
            .certificate
            .as_ref()
            .expect("verified signer certificate")
            .sha256_fingerprint
            .clone()
    }

    #[test]
    fn sign_for_send_picks_the_identity_expiring_last_and_honors_a_pin() {
        let sooner = rsa_signer_expiring("alice@example.com", 1_950_000_000);
        let later = rsa_signer_expiring("alice@example.com", 2_000_000_000);
        let sooner_fingerprint = candidate_of(&sooner, "alice@example.com").fingerprint;
        let later_fingerprint = candidate_of(&later, "alice@example.com").fingerprint;
        assert_ne!(sooner_fingerprint, later_fingerprint);
        let mut store = FakeStore::new();
        store.with_signer("alice@example.com", sooner);
        store.with_signer("alice@example.com", later);

        let auto = sign_for_send(SIMPLE, Some(&store), "alice@example.com", None, test_now())
            .expect("auto-pick signs");
        assert_eq!(verified_fingerprint(&auto), later_fingerprint);

        // A pin (in either case) selects its identity instead.
        let pinned = sign_for_send(
            SIMPLE,
            Some(&store),
            "Alice@Example.COM",
            Some(&sooner_fingerprint.to_uppercase()),
            test_now(),
        )
        .expect("pinned sign_for_send finds candidate by address and fingerprint");
        assert_eq!(verified_fingerprint(&pinned), sooner_fingerprint);
    }

    #[test]
    fn sign_for_send_fails_closed_without_store_identity_or_pin_match() {
        let signer = rsa_signer("alice@example.com");
        let mut store = FakeStore::new();
        store.with_signer("alice@example.com", signer);

        assert_eq!(
            sign_for_send(SIMPLE, None, "alice@example.com", None, test_now()),
            Err(SigningFailure::NoStore)
        );
        assert_eq!(
            sign_for_send(
                SIMPLE,
                Some(&FakeStore::new()),
                "alice@example.com",
                None,
                test_now()
            ),
            Err(SigningFailure::NoCandidates)
        );
        assert_eq!(
            sign_for_send(
                SIMPLE,
                Some(&store),
                "alice@example.com",
                Some(&"00".repeat(32)),
                test_now()
            ),
            Err(SigningFailure::PinnedUnavailable)
        );
        let failing = FakeStore {
            entries: Vec::new(),
            identities_error: Some(StoreError::Backend("test backend refusal")),
        };
        assert_eq!(
            sign_for_send(
                SIMPLE,
                Some(&failing),
                "alice@example.com",
                None,
                test_now()
            ),
            Err(SigningFailure::Store(StoreError::Backend(
                "test backend refusal"
            )))
        );
    }

    #[test]
    fn signing_identities_reports_whether_a_store_exists() {
        assert_eq!(
            signing_identities(None, "alice@example.com", test_now()).unwrap(),
            (false, Vec::new())
        );
        assert_eq!(
            signing_identities(Some(&FakeStore::new()), "alice@example.com", test_now()).unwrap(),
            (true, Vec::new())
        );
        let mut store = FakeStore::new();
        let signer = rsa_signer("alice@example.com");
        let expected = candidate_of(&signer, "alice@example.com");
        store.with_signer("alice@example.com", signer);
        assert_eq!(
            signing_identities(Some(&store), "alice@example.com", test_now()).unwrap(),
            (true, vec![expected])
        );
        assert_eq!(
            signing_identities(Some(&store), "bob@example.com", test_now()).unwrap(),
            (true, Vec::new())
        );
    }

    #[test]
    fn signed_data_structure_matches_the_design() {
        let signer = rsa_signer_issued();
        let content: &[u8] = b"Content-Type: text/plain\r\n\r\nbody bytes";
        let der = signed_data(content, &signer, test_now()).expect("signed_data builds");
        let sd = cms::parse_signed_data(&der).expect("built CMS parses");

        assert_eq!(sd.version, CmsVersion::V1);
        assert!(sd.encap_content_info.econtent.is_none(), "detached");
        assert_eq!(sd.encap_content_info.econtent_type, OID_ID_DATA);
        assert_eq!(sd.digest_algorithms.iter().count(), 1);
        let digest_alg = sd.digest_algorithms.iter().next().expect("digest alg");
        assert_eq!(digest_alg.oid, OID_SHA256);
        assert!(digest_alg.parameters.is_none());

        let cert_count = sd
            .certificates
            .as_ref()
            .map(|set| set.0.len())
            .unwrap_or_default();
        assert_eq!(cert_count, 2, "leaf + intermediate, no root");

        let info = sd.signer_infos.0.iter().next().expect("signer info");
        assert_eq!(info.version, CmsVersion::V1);
        assert_eq!(info.signature_algorithm.oid, OID_RSA_ENCRYPTION);
        assert!(
            info.signature_algorithm.parameters.is_some(),
            "RSA NULL params"
        );
        let SignerIdentifier::IssuerAndSerialNumber(isn) = &info.sid else {
            panic!("issuerAndSerialNumber signer identification");
        };
        let leaf = Certificate::from_der(&signer.certificate_chain()[0]).expect("leaf parses");
        assert_eq!(isn.issuer, *leaf.tbs_certificate().issuer());
        assert_eq!(isn.serial_number, *leaf.tbs_certificate().serial_number());

        let attrs = info.signed_attrs.as_ref().expect("signed attributes");
        let find = |oid: ObjectIdentifier| {
            attrs
                .iter()
                .find(|attr| attr.oid == oid)
                .and_then(|attr| attr.values.iter().next().cloned())
                .expect("attribute present")
        };
        let ct: ObjectIdentifier = find(OID_CONTENT_TYPE).decode_as().expect("contentType");
        assert_eq!(ct, OID_ID_DATA);
        let digest: OctetString = find(OID_MESSAGE_DIGEST).decode_as().expect("messageDigest");
        assert_eq!(digest.as_bytes(), Sha256::digest(content).as_slice());
        let when: Time = find(OID_SIGNING_TIME).decode_as().expect("signingTime");
        assert_eq!(when.to_system_time(), test_now());

        let caps = find(OID_SMIME_CAPABILITIES);
        let caps_der = caps.to_der().expect("capabilities encode");
        let aes256 = OID_AES256_CBC.to_der().expect("aes256 oid der");
        let aes128 = OID_AES128_CBC.to_der().expect("aes128 oid der");
        let pos256 = caps_der.windows(aes256.len()).position(|w| w == aes256);
        let pos128 = caps_der.windows(aes128.len()).position(|w| w == aes128);
        assert!(
            matches!((pos256, pos128), (Some(a), Some(b)) if a < b),
            "AES-256 preferred before AES-128"
        );
    }

    #[test]
    fn signed_data_ec384_uses_sha384_combined_oid() {
        let signer = ec_signer(SigningKeyKind::EcP384, "alice@example.com");
        let der = signed_data(b"content", &signer, test_now()).expect("builds");
        let sd = cms::parse_signed_data(&der).expect("parses");
        assert_eq!(
            sd.digest_algorithms.iter().next().expect("digest alg").oid,
            OID_SHA384
        );
        let info = sd.signer_infos.0.iter().next().expect("signer info");
        assert_eq!(info.signature_algorithm.oid, OID_ECDSA_WITH_SHA384);
        assert!(info.signature_algorithm.parameters.is_none());
    }

    #[test]
    fn tampering_the_entity_after_signing_is_invalid() {
        let signer = rsa_signer("alice@example.com");
        let wrapped = wrap_signed(SIMPLE, &signer, test_now()).expect("wrap signs");
        let needle = b"Hello signed world.";
        let pos = wrapped
            .windows(needle.len())
            .position(|w| w == needle)
            .expect("body present");
        let mut tampered = wrapped.clone();
        tampered[pos] = b'J';
        let report = verify(&tampered, &MockTrustVerifier::trusted(), test_now(), true);
        assert_eq!(report.outcome, SmimeOutcome::InvalidSignature, "{report:?}");
    }

    #[test]
    fn header_placement_and_signature_part_shape() {
        let input: &[u8] = b"From: Alice Example <alice@example.com>\r\n\
To: Bob <bob@example.com>\r\n\
Subject: placement\r\n\
Content-Type: text/plain; charset=utf-8\r\n\
Content-Transfer-Encoding: 7bit\r\n\
Content-Disposition: inline\r\n\
Content-ID: <part-1@example.com>\r\n\
Content-Description: the signed part\r\n\r\n\
placed body\r\n";
        let signer = rsa_signer("alice@example.com");
        let wrapped = wrap_signed(input, &signer, test_now()).expect("wrap signs");
        assert_trusted(&wrapped, test_now());

        let headers = detect::root_headers(&wrapped);
        let outer = &wrapped[..headers.body_start];
        let outer_text = String::from_utf8_lossy(outer);
        assert!(
            outer_text.contains("From: Alice Example <alice@example.com>"),
            "{outer_text}"
        );
        assert!(outer_text.contains("Subject: placement"), "{outer_text}");
        assert!(outer_text.contains("multipart/signed"), "{outer_text}");
        assert!(
            outer_text.contains("protocol=\"application/pkcs7-signature\""),
            "{outer_text}"
        );
        assert!(outer_text.contains("micalg=sha-256"), "{outer_text}");
        assert!(outer_text.contains("boundary="), "{outer_text}");
        for moved in ["Content-ID", "Content-Description", "Content-Disposition"] {
            assert!(
                !outer_text.contains(moved),
                "outer must not carry {moved}: {outer_text}"
            );
        }

        let parts = detect::slice_detached(&wrapped).expect("slices");
        let signed_text = String::from_utf8_lossy(&parts.signed_content);
        assert!(
            signed_text.starts_with("Content-Type: text/plain"),
            "{signed_text}"
        );
        for expected in [
            "Content-Transfer-Encoding: 7bit",
            "Content-Disposition: inline",
            "Content-ID: <part-1@example.com>",
            "Content-Description: the signed part",
            "placed body",
        ] {
            assert!(
                signed_text.contains(expected),
                "signed entity lacks {expected:?}: {signed_text}"
            );
        }

        let wrapped_text = String::from_utf8_lossy(&wrapped);
        assert!(
            wrapped_text
                .contains("Content-Type: application/pkcs7-signature; name=\"smime.p7s\"\r\n"),
            "part 2 content type"
        );
        assert!(
            wrapped_text.contains("Content-Disposition: attachment; filename=\"smime.p7s\""),
            "part 2 disposition"
        );
        assert!(!parts.cms_der.is_empty());
    }

    #[test]
    fn unsafe_text_is_reencoded_and_still_verifies() {
        let mut body: Vec<u8> = Vec::new();
        body.extend_from_slice(b"a".repeat(2000).as_slice());
        body.extend_from_slice(b"\r\ntrailing spaces here   \r\n");
        body.extend_from_slice("café ☕ menu\r\n".as_bytes());
        body.extend_from_slice(b"From the archives we came\r\n");
        body.extend_from_slice(b"last line\r\n");

        let mut input: Vec<u8> = Vec::new();
        input.extend_from_slice(
            b"From: Alice Example <alice@example.com>\r\n\
              To: Bob <bob@example.com>\r\n\
              Subject: nasty body\r\n\
              Content-Type: text/plain; charset=utf-8\r\n\
              Content-Transfer-Encoding: 8bit\r\n\r\n",
        );
        input.extend_from_slice(&body);

        let signer = rsa_signer("alice@example.com");
        let wrapped = wrap_signed(&input, &signer, test_now()).expect("re-encoded wrap signs");
        assert_trusted(&wrapped, test_now());

        let parts = detect::slice_detached(&wrapped).expect("slices");
        let signed = &parts.signed_content;
        assert_eq!(
            transport_violation(signed),
            None,
            "entity is transport-safe"
        );
        let signed_text = String::from_utf8_lossy(signed);
        assert!(
            signed_text.contains("Content-Transfer-Encoding: quoted-printable"),
            "{signed_text}"
        );
        assert!(
            signed_text.contains("=3D") || signed_text.contains("=C3=A9"),
            "{signed_text}"
        );

        // The decoded body is byte-identical to what the user wrote.
        let split_at = signed
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .expect("header/body split")
            + 4;
        let decoded =
            detect::decode_transfer(&signed[split_at..], "quoted-printable").expect("qp decodes");
        assert_eq!(decoded, body);
    }

    #[test]
    fn multipart_text_is_reencoded_and_attachment_kept() {
        use base64::Engine as _;
        let attachment = (0u8..=255).collect::<Vec<u8>>();
        let b64 = base64::engine::general_purpose::STANDARD.encode(&attachment);
        let mut wrapped_b64 = String::new();
        for chunk in b64.as_bytes().chunks(76) {
            wrapped_b64.push_str(std::str::from_utf8(chunk).expect("b64 ascii"));
            wrapped_b64.push_str("\r\n");
        }

        let mut input: Vec<u8> = Vec::new();
        input.extend_from_slice(
            b"From: Alice Example <alice@example.com>\r\n\
              To: Bob <bob@example.com>\r\n\
              Subject: with attachment\r\n\
              MIME-Version: 1.0\r\n\
              Content-Type: multipart/mixed; boundary=\"mix-1\"\r\n\r\n\
              --mix-1\r\n\
              Content-Type: text/plain; charset=utf-8\r\n\
              Content-Transfer-Encoding: 8bit\r\n\r\n",
        );
        input.extend_from_slice("café ".as_bytes());
        input.extend_from_slice(b"y".repeat(1500).as_slice());
        input.extend_from_slice(b"\r\n--mix-1\r\n");
        input.extend_from_slice(
            b"Content-Type: application/octet-stream; name=\"data.bin\"\r\n\
              Content-Transfer-Encoding: base64\r\n\
              Content-Disposition: attachment; filename=\"data.bin\"\r\n\r\n",
        );
        input.extend_from_slice(wrapped_b64.as_bytes());
        input.extend_from_slice(b"--mix-1--\r\n");

        let signer = ec_signer(SigningKeyKind::EcP256, "alice@example.com");
        let wrapped = wrap_signed(&input, &signer, test_now()).expect("wrap signs");
        assert_trusted(&wrapped, test_now());

        let parts = detect::slice_detached(&wrapped).expect("slices");
        let signed = &parts.signed_content;
        assert_eq!(transport_violation(signed), None);
        let signed_text = String::from_utf8_lossy(signed);
        assert!(
            signed_text.contains("quoted-printable"),
            "text part re-encoded"
        );
        assert!(
            signed_text.contains("=C3=A9"),
            "é qp-escaped: {signed_text}"
        );
        assert!(
            signed_text.contains(&wrapped_b64.trim_end_matches("\r\n")),
            "attachment base64 untouched"
        );
    }

    #[test]
    fn mail_builder_output_is_signable() {
        // Mirrors correspondence::mime::build_message's builder calls
        // with a body that stresses every transport rule at once.
        let nasty = format!(
            "{}\ncaf\u{e9} \u{2615} with trailing spaces   \nFrom the archive\nshort\n",
            "x".repeat(3000)
        );
        let raw = mail_builder::MessageBuilder::new()
            .from(("Alice Example".to_string(), "alice@example.com".to_string()))
            .to(vec![("Bob".to_string(), "bob@example.com".to_string())])
            .subject("builder output".to_string())
            .text_body(nasty)
            .html_body("<p>caf\u{e9}</p>".to_string())
            .attachment(
                "application/octet-stream".to_string(),
                "data.bin".to_string(),
                (0u8..=255).collect::<Vec<u8>>(),
            )
            .write_to_vec()
            .expect("builder emits");

        let signer = rsa_signer("alice@example.com");
        let wrapped = wrap_signed(&raw, &signer, test_now()).expect("builder output signs");
        assert_trusted(&wrapped, test_now());
        let parts = detect::slice_detached(&wrapped).expect("slices");
        assert_eq!(transport_violation(&parts.signed_content), None);
    }

    #[test]
    fn unsafe_non_text_and_long_header_lines_are_refused() {
        let signer = rsa_signer("alice@example.com");

        let binary: &[u8] = b"From: Alice Example <alice@example.com>\r\n\
Subject: binary\r\n\
Content-Type: application/octet-stream\r\n\
Content-Transfer-Encoding: 8bit\r\n\r\n\xff\xfe\x00raw\r\n";
        assert!(matches!(
            wrap_signed(binary, &signer, test_now()),
            Err(SignError::UnsafeTransport(_))
        ));

        let mut long_header: Vec<u8> = Vec::new();
        long_header.extend_from_slice(
            b"From: Alice Example <alice@example.com>\r\nSubject: x\r\nContent-Type: text/plain; ",
        );
        long_header.extend_from_slice(b"p".repeat(1200).as_slice());
        long_header.extend_from_slice(b"\r\n\r\nbody\r\n");
        assert!(matches!(
            wrap_signed(&long_header, &signer, test_now()),
            Err(SignError::UnsafeTransport(_))
        ));
    }

    #[test]
    fn malformed_inputs_are_refused_without_panicking() {
        let signer = rsa_signer("alice@example.com");

        assert!(matches!(
            wrap_signed(b"", &signer, test_now()),
            Err(SignError::Malformed(_))
        ));
        assert!(matches!(
            wrap_signed(b"not a header line\r\n\r\nbody\r\n", &signer, test_now()),
            Err(SignError::Malformed(_))
        ));
        assert!(matches!(
            wrap_signed(b"\r\n\r\nbody only\r\n", &signer, test_now()),
            Err(SignError::Malformed(_))
        ));

        // Already signed: wrapping again is malformed.
        let once = wrap_signed(SIMPLE, &signer, test_now()).expect("first wrap");
        assert!(matches!(
            wrap_signed(&once, &signer, test_now()),
            Err(SignError::Malformed(_))
        ));

        // Multipart without its closing delimiter.
        let broken: &[u8] = b"From: Alice Example <alice@example.com>\r\n\
Subject: broken\r\n\
Content-Type: multipart/mixed; boundary=\"b1\"\r\n\r\n\
--b1\r\nContent-Type: text/plain\r\n\r\nnever closed\r\n";
        assert!(matches!(
            wrap_signed(broken, &signer, test_now()),
            Err(SignError::Malformed(_))
        ));

        // Signer-side failures propagate and stay typed.
        let leaf = signer.certificate_chain()[0].clone();
        let denied = StubSigner {
            chain: vec![leaf.clone()],
            kind: SigningKeyKind::Rsa,
            result: Err(SignError::Signer("denied")),
        };
        assert_eq!(
            wrap_signed(SIMPLE, &denied, test_now()),
            Err(SignError::Signer("denied"))
        );

        let no_cert = StubSigner {
            chain: Vec::new(),
            kind: SigningKeyKind::Rsa,
            result: Ok(vec![1]),
        };
        assert_eq!(
            signed_data(b"x", &no_cert, test_now()),
            Err(SignError::NoCertificate)
        );

        let bad_leaf = StubSigner {
            chain: vec![b"not a certificate".to_vec()],
            kind: SigningKeyKind::Rsa,
            result: Ok(vec![1]),
        };
        assert!(matches!(
            signed_data(b"x", &bad_leaf, test_now()),
            Err(SignError::InvalidCertificate(_))
        ));

        let empty_sig = StubSigner {
            chain: vec![leaf],
            kind: SigningKeyKind::Rsa,
            result: Ok(Vec::new()),
        };
        assert_eq!(
            signed_data(b"x", &empty_sig, test_now()),
            Err(SignError::Signer("empty signature"))
        );
    }

    #[test]
    fn quoted_printable_from_line_is_reencoded() {
        // mail-builder's QP output can contain a literal `From `
        // line; signing must break it up rather than refuse.
        let input: &[u8] = b"From: Alice Example <alice@example.com>\r\n\
Subject: qp from\r\n\
Content-Type: text/plain; charset=utf-8\r\n\
Content-Transfer-Encoding: quoted-printable\r\n\r\n\
From the archive\r\nplain line\r\n";
        let signer = rsa_signer("alice@example.com");
        let wrapped = wrap_signed(input, &signer, test_now()).expect("wrap signs");
        assert_trusted(&wrapped, test_now());
        let parts = detect::slice_detached(&wrapped).expect("slices");
        assert_eq!(transport_violation(&parts.signed_content), None);
        let signed_text = String::from_utf8_lossy(&parts.signed_content);
        assert!(signed_text.contains("=46rom the archive"), "{signed_text}");
    }

    #[test]
    fn qp_encode_handles_from_trailing_and_long_lines() {
        let encoded = qp_encode(b"From the start\r\nwords with trailing \t \r\nshort\r\n");
        let text = String::from_utf8_lossy(&encoded);
        assert!(text.contains("=46rom the start"), "{text}");
        assert!(text.contains("trailing=20=09=20"), "{text}");
        assert_eq!(transport_violation(&encoded), None);

        let long = format!("{}\r\n", "z".repeat(5000));
        let encoded = qp_encode(long.as_bytes());
        assert_eq!(transport_violation(&encoded), None);
        let decoded = detect::decode_transfer(&encoded, "quoted-printable").expect("decodes");
        assert_eq!(decoded, long.as_bytes());
    }

    fn pem_der(pem: &[u8]) -> Vec<u8> {
        let text = String::from_utf8_lossy(pem);
        let b64: String = text
            .lines()
            .filter(|line| !line.starts_with("-----"))
            .collect::<Vec<_>>()
            .concat();
        base64::engine::general_purpose::STANDARD
            .decode(b64.as_bytes())
            .expect("fixture PEM decodes")
    }

    #[test]
    fn candidate_accepts_each_supported_key_kind() {
        let rsa_key = owned_rsa_key();
        let rsa_der = self_signed_der(&rsa_key, "alice@example.com");
        let p256 = ec_signer(SigningKeyKind::EcP256, "alice@example.com");
        let p384 = ec_signer(SigningKeyKind::EcP384, "alice@example.com");
        let cases: Vec<(&[u8], SigningKeyKind)> = vec![
            (&rsa_der, SigningKeyKind::Rsa),
            (&p256.certificate_chain()[0], SigningKeyKind::EcP256),
            (&p384.certificate_chain()[0], SigningKeyKind::EcP384),
        ];
        for (der, kind) in cases {
            let candidate =
                signing_candidate(der, "alice@example.com", test_now()).expect("signable");
            assert_eq!(candidate.key_kind, kind);
            assert_eq!(
                candidate.fingerprint,
                hex::encode(Sha256::digest(der)),
                "fingerprint is the leaf SHA-256"
            );
            assert!(
                candidate.subject.contains("Test Signer"),
                "{}",
                candidate.subject
            );
            assert!(!candidate.issuer.is_empty());
            assert_eq!(candidate.not_after, at(2_000_000_000));
            assert_eq!(candidate.not_before, at(1_700_000_000));
        }
        // Address matching is case-insensitive, like the verifier.
        assert!(signing_candidate(&rsa_der, "Alice@Example.COM", test_now()).is_ok());
    }

    #[test]
    fn candidate_policy_refusals() {
        use rcgen::{ExtendedKeyUsagePurpose, KeyUsagePurpose};
        let key = owned_rsa_key();
        let now = test_now();

        // Wrong SAN.
        let wrong_san = self_signed_der(&key, "bob@example.com");
        assert_eq!(
            signing_candidate(&wrong_san, "alice@example.com", now),
            Err(NotSignable::EmailMismatch)
        );

        // Address only in the subject emailAddress, no SAN extension:
        // the verifier would accept it, but signing requires the SAN.
        let mut params = cert_params("alice@example.com");
        params.subject_alt_names = vec![];
        params.distinguished_name.push(
            rcgen::DnType::CustomDnType(vec![1, 2, 840, 113549, 1, 9, 1]),
            "alice@example.com",
        );
        let subject_only = params.self_signed(&key).expect("cert").der().to_vec();
        assert_eq!(
            signing_candidate(&subject_only, "alice@example.com", now),
            Err(NotSignable::EmailMismatch)
        );

        // No EKU extension at all.
        let mut params = cert_params("alice@example.com");
        params.extended_key_usages = vec![];
        let no_eku = params.self_signed(&key).expect("cert").der().to_vec();
        assert_eq!(
            signing_candidate(&no_eku, "alice@example.com", now),
            Err(NotSignable::MissingEmailProtectionEku)
        );

        // TLS-server-only EKU.
        let mut params = cert_params("alice@example.com");
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        let tls_eku = params.self_signed(&key).expect("cert").der().to_vec();
        assert_eq!(
            signing_candidate(&tls_eku, "alice@example.com", now),
            Err(NotSignable::WrongExtendedKeyUsage)
        );

        // KeyUsage present but without a signing usage.
        let mut params = cert_params("alice@example.com");
        params.key_usages = vec![KeyUsagePurpose::KeyEncipherment];
        let bad_ku = params.self_signed(&key).expect("cert").der().to_vec();
        assert_eq!(
            signing_candidate(&bad_ku, "alice@example.com", now),
            Err(NotSignable::KeyUsageNotForSigning)
        );

        // Expired, and not yet valid.
        let mut params = cert_params("alice@example.com");
        params.not_after = at(1_800_000_000).into();
        let expired = params.self_signed(&key).expect("cert").der().to_vec();
        assert_eq!(
            signing_candidate(&expired, "alice@example.com", now),
            Err(NotSignable::Expired)
        );
        let mut params = cert_params("alice@example.com");
        params.not_before = at(1_950_000_000).into();
        let future = params.self_signed(&key).expect("cert").der().to_vec();
        assert_eq!(
            signing_candidate(&future, "alice@example.com", now),
            Err(NotSignable::NotYetValid)
        );

        // Weak RSA-1024 leaf from the committed fixtures (public cert only).
        let weak_der = pem_der(include_bytes!("fixtures/test-leaf-1024.pem"));
        assert_eq!(
            signing_candidate(&weak_der, "alice@example.com", SystemTime::now()),
            Err(NotSignable::WeakRsaKey)
        );

        // Ed25519 is not offered for signing.
        let ed_key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ED25519).expect("ed25519 key");
        let ed_der = self_signed_der(&ed_key, "alice@example.com");
        assert_eq!(
            signing_candidate(&ed_der, "alice@example.com", now),
            Err(NotSignable::UnsupportedKey)
        );

        // Garbage is malformed, never a panic.
        assert_eq!(
            signing_candidate(b"not a certificate", "alice@example.com", now),
            Err(NotSignable::MalformedCertificate)
        );
        assert_eq!(
            signing_candidate(&[], "alice@example.com", now),
            Err(NotSignable::MalformedCertificate)
        );
    }

    struct MemoryStore {
        candidate: SigningCandidate,
        signer: SoftwareSigner,
    }

    impl SigningIdentityStore for MemoryStore {
        fn identities_for(
            &self,
            address: &str,
            _now: SystemTime,
        ) -> Result<Vec<SigningCandidate>, StoreError> {
            let _ = address;
            Ok(vec![self.candidate.clone()])
        }
        fn signer(&self, fingerprint: &str) -> Result<Box<dyn SmimeSigner>, StoreError> {
            if fingerprint.eq_ignore_ascii_case(&self.candidate.fingerprint) {
                Ok(Box::new(self.signer.clone()))
            } else {
                Err(StoreError::NotFound)
            }
        }
    }

    #[test]
    fn identity_store_trait_round_trips_and_platform_store_matches_platform() {
        // macOS (Keychain), Windows (MY store), and Linux (imported
        // PKCS#12 identities) have backends; other platforms report
        // absence rather than an empty store.
        #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
        assert!(platform_store().is_some());
        #[cfg(not(any(target_os = "macos", target_os = "windows", target_os = "linux")))]
        assert!(platform_store().is_none());

        let signer = rsa_signer("alice@example.com");
        let leaf = signer.certificate_chain()[0].clone();
        let candidate =
            signing_candidate(&leaf, "alice@example.com", test_now()).expect("candidate");
        let store = MemoryStore {
            candidate: candidate.clone(),
            signer,
        };

        let found = store
            .identities_for("alice@example.com", test_now())
            .expect("identities");
        assert_eq!(found, vec![candidate.clone()]);

        let resolved = store
            .signer(&candidate.fingerprint.to_ascii_uppercase())
            .expect("signer resolves case-insensitively");
        let der = signed_data(b"content", resolved.as_ref(), test_now()).expect("signs");
        assert!(cms::parse_signed_data(&der).is_ok());

        assert_eq!(store.signer("00").map(|_| ()), Err(StoreError::NotFound));
    }
}
