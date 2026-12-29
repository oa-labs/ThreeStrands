//! Inbound S/MIME signature verification (Mail Verification Phase 1B,
//! Stage 3a — `docs/mail-verification-plan.md`).
//!
//! Root-only detection from raw RFC 5322 bytes, exact
//! detached-part slicing, CMS `SignedData` verification,
//! platform-neutral certificate policy checks, OS trust backends
//! (`trust`), and opaque-signed unwrapping through the existing IMAP
//! `rfc822` path. Persistence and fetch policy live in
//! `mail_verification` and the sync ingest paths that call into this
//! module (Stage 4).

pub mod cms;
pub mod detect;
pub mod identity;
#[cfg(any(target_os = "linux", test, feature = "pkcs12-import"))]
pub mod pkcs12;
pub mod policy;
pub mod sign;
pub mod trust;

pub use trust::{SmimeTrustVerifier, TrustResult};

use std::time::SystemTime;

use ::cms::signed_data::SignedData;

/// Largest decoded CMS blob accepted (detached part or opaque body).
pub const MAX_CMS_BYTES: usize = 1024 * 1024;
/// Most certificates accepted from one `SignedData` certificate set.
pub const MAX_CERTIFICATES: usize = 16;
/// Most `SignerInfo`s accepted from one `SignedData`.
pub const MAX_SIGNER_INFOS: usize = 4;

/// Which S/MIME shape (if any) the root MIME entity declares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SmimeKind {
    NotSmime,
    /// Outermost `multipart/signed` with a pkcs7-signature protocol.
    DetachedSigned,
    /// Outermost `application/(x-)pkcs7-mime` carrying `SignedData`
    /// with encapsulated content.
    OpaqueSigned,
    /// Outermost enveloped/auth-enveloped data. Detected only;
    /// decryption is Phase 3.
    Encrypted,
}

/// The final S/MIME verdict for a message.
///
/// Precedence, strongest first: `InvalidSignature` (the only strong
/// warning), `Malformed`, `WeakAlgorithm`, `WrongUsage`,
/// `EmailMismatch`, `Expired`, `CertificateMissing`, trust-store
/// outcomes (`UntrustedIssuer` / `Revoked` / `TrustUnavailable`), then
/// `Trusted`. `NotSmime` and `UnsupportedEncrypted` describe the
/// message shape rather than a signer and only appear at message
/// level. `WrongUsage` covers EKU/KeyUsage policy failures, which the
/// plan's outcome list did not name separately.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SmimeOutcome {
    Trusted,
    Expired,
    UntrustedIssuer,
    Revoked,
    TrustUnavailable,
    EmailMismatch,
    WrongUsage,
    InvalidSignature,
    WeakAlgorithm,
    Malformed,
    CertificateMissing,
    UnsupportedEncrypted,
    NotSmime,
}

impl SmimeOutcome {
    /// Whether this is the strong warning the UI must surface at the
    /// top of the message. Only `InvalidSignature` qualifies.
    // The Trust UI keys its strong warning off the status string; this
    // is the canonical Rust encoding of the rule and tests pin it.
    #[allow(dead_code)]
    pub const fn is_strong_warning(self) -> bool {
        matches!(self, Self::InvalidSignature)
    }

    fn rank(self) -> u32 {
        match self {
            Self::InvalidSignature => 100,
            Self::Malformed => 90,
            Self::WeakAlgorithm => 80,
            Self::WrongUsage => 70,
            Self::EmailMismatch => 60,
            Self::Expired => 50,
            Self::CertificateMissing => 40,
            Self::UntrustedIssuer | Self::Revoked | Self::TrustUnavailable => 30,
            Self::Trusted => 10,
            Self::UnsupportedEncrypted => 5,
            Self::NotSmime => 0,
        }
    }

    /// The higher-precedence of two outcomes.
    pub fn max_precedence(self, other: Self) -> Self {
        if other.rank() > self.rank() {
            other
        } else {
            self
        }
    }
}

/// Display metadata for one signer certificate.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignerCertificateMetadata {
    /// Subject distinguished name (RFC 4514 string form).
    pub subject: String,
    /// Issuer distinguished name (RFC 4514 string form).
    pub issuer: String,
    /// `rfc822Name` subjectAltName values, in extension order.
    pub san_emails: Vec<String>,
    pub not_before: SystemTime,
    pub not_after: SystemTime,
    /// Lower-case hex SHA-256 of the leaf certificate DER.
    pub sha256_fingerprint: String,
}

/// Verification result for a single `SignerInfo`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignerReport {
    pub outcome: SmimeOutcome,
    /// Present whenever the signer certificate was located, even when
    /// verification failed, so the UI can show what was presented.
    pub certificate: Option<SignerCertificateMetadata>,
    /// DER encoding of the signer (leaf) certificate, when located and
    /// encoded within the CMS size limit. Carried for harvest of
    /// trusted senders' certificates (Phase 3 encryption); never
    /// persisted as part of a verdict.
    pub certificate_der: Option<Vec<u8>>,
    /// Digest algorithm name, e.g. `SHA-256` (`unsupported` if unknown).
    pub digest_algorithm: String,
    /// Signature algorithm name, e.g. `RSASSA-PKCS1-v1_5`.
    pub signature_algorithm: String,
    /// The `signingTime` signed attribute, if present. Informational
    /// only — never used for validity decisions.
    pub signing_time: Option<SystemTime>,
}

/// The verdict for a whole message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VerificationReport {
    pub kind: SmimeKind,
    pub outcome: SmimeOutcome,
    /// One report per `SignerInfo`, in wire order. Empty for
    /// `NotSmime`, `Encrypted`, and pre-signer `Malformed` results.
    pub signers: Vec<SignerReport>,
}

/// Errors from the fallible helpers (`unwrap_opaque`,
/// `opaque_to_raw_message`). Messages are static literals: they never
/// embed sender-controlled bytes.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SmimeError {
    #[error("not an S/MIME message")]
    NotSmime,
    #[error("encrypted S/MIME is not supported yet")]
    Encrypted,
    #[error("malformed S/MIME: {0}")]
    Malformed(&'static str),
}

/// Verify a raw RFC 5322 message's outermost S/MIME signature, if any.
///
/// `now` is the evaluation instant for certificate validity (strict
/// current-time check) and is passed on to the trust verifier.
/// `allow_network` is forwarded to the trust verifier: automatic
/// checks pass `false` so chain evaluation fetches nothing, explicit
/// checks pass `true` for the OS defaults. The `From:` mailbox used
/// for the identity check comes from the root headers of `raw`
/// itself. Malformed input yields a `Malformed` report, never a
/// panic and never an `InvalidSignature` (which is reserved for
/// well-formed messages whose signature does not match).
pub fn verify(
    raw: &[u8],
    trust: &dyn SmimeTrustVerifier,
    now: SystemTime,
    allow_network: bool,
) -> VerificationReport {
    let kind = detect::detect(raw);
    let headers = detect::root_headers(raw);
    let ctx = cms::VerifyContext {
        from: detect::single_from_address(&headers),
        now,
        trust,
        allow_network,
    };
    match kind {
        SmimeKind::NotSmime => VerificationReport {
            kind,
            outcome: SmimeOutcome::NotSmime,
            signers: Vec::new(),
        },
        SmimeKind::Encrypted => VerificationReport {
            kind,
            outcome: SmimeOutcome::UnsupportedEncrypted,
            signers: Vec::new(),
        },
        SmimeKind::DetachedSigned => verify_detached(raw, &ctx),
        SmimeKind::OpaqueSigned => match opaque_signed_data(raw) {
            Ok((sd, content)) => {
                let (outcome, signers) = cms::verify_parsed(&sd, &content, &ctx);
                VerificationReport {
                    kind,
                    outcome,
                    signers,
                }
            }
            Err(_) => VerificationReport {
                kind,
                outcome: SmimeOutcome::Malformed,
                signers: Vec::new(),
            },
        },
    }
}

fn verify_detached(raw: &[u8], ctx: &cms::VerifyContext<'_>) -> VerificationReport {
    let kind = SmimeKind::DetachedSigned;
    let malformed = || VerificationReport {
        kind,
        outcome: SmimeOutcome::Malformed,
        signers: Vec::new(),
    };
    let Ok(parts) = detect::slice_detached(raw) else {
        return malformed();
    };
    let Ok(sd) = cms::parse_signed_data(&parts.cms_der) else {
        return malformed();
    };
    let (outcome, signers) = cms::verify_parsed(&sd, &parts.signed_content, ctx);
    // Stores that dropped CRs (LF-only wire bytes) break the digest
    // even though the sender signed CRLF bytes. Retry once over an
    // LF→CRLF copy — never the reverse — and only when the content
    // actually contains bare LFs.
    if outcome == SmimeOutcome::InvalidSignature && detect::has_bare_lf(&parts.signed_content) {
        let converted = detect::lf_to_crlf(&parts.signed_content);
        let (retry_outcome, retry_signers) = cms::verify_parsed(&sd, &converted, ctx);
        if retry_outcome != SmimeOutcome::InvalidSignature {
            return VerificationReport {
                kind,
                outcome: retry_outcome,
                signers: retry_signers,
            };
        }
    }
    VerificationReport {
        kind,
        outcome,
        signers,
    }
}

fn opaque_signed_data(raw: &[u8]) -> Result<(SignedData, Vec<u8>), SmimeError> {
    let headers = detect::root_headers(raw);
    let body = raw
        .get(headers.body_start..)
        .ok_or(SmimeError::Malformed("truncated message"))?;
    let encoding = headers
        .get("Content-Transfer-Encoding")
        .unwrap_or_default()
        .to_string();
    let cms_der = detect::decode_transfer(body, &encoding)?;
    let sd = cms::parse_signed_data(&cms_der)?;
    let content = cms::encapsulated_content(&sd)?;
    Ok((sd, content))
}

/// Unwrap an opaque-signed message to its inner MIME entity bytes,
/// enforcing `max_raw_bytes` on the encapsulated content.
pub fn unwrap_opaque_with_limit(raw: &[u8], max_raw_bytes: usize) -> Result<Vec<u8>, SmimeError> {
    match detect::detect(raw) {
        SmimeKind::OpaqueSigned => {}
        SmimeKind::Encrypted => return Err(SmimeError::Encrypted),
        SmimeKind::DetachedSigned => {
            return Err(SmimeError::Malformed(
                "detached signature has no encapsulated content",
            ));
        }
        SmimeKind::NotSmime => return Err(SmimeError::NotSmime),
    }
    let (_, content) = opaque_signed_data(raw)?;
    if content.len() > max_raw_bytes {
        return Err(SmimeError::Malformed(
            "inner message exceeds the raw-size limit",
        ));
    }
    Ok(content)
}

/// Headers carried from the outer message onto an unwrapped inner
/// entity, per the Stage 3a design.
const CARRIED_HEADERS: [&str; 6] = ["From", "To", "Cc", "Date", "Subject", "Message-ID"];

/// Unwrap an opaque-signed message and merge the outer identity headers
/// (`From`/`To`/`Cc`/`Date`/`Subject`/`Message-ID`) onto the inner
/// RFC 5322 bytes, dropping same-named headers inside the signed
/// content so nothing inside can override the outer identity headers.
pub fn prepare_opaque_inner_rfc822(
    raw: &[u8],
    max_raw_bytes: usize,
) -> Result<Vec<u8>, SmimeError> {
    let inner = unwrap_opaque_with_limit(raw, max_raw_bytes)?;
    let outer = detect::root_headers(raw);
    let carried: Vec<&(String, String)> = outer
        .list
        .iter()
        .filter(|(name, _)| {
            CARRIED_HEADERS
                .iter()
                .any(|want| name.eq_ignore_ascii_case(want))
        })
        .collect();
    if carried.is_empty() {
        return Ok(inner);
    }
    let strip: Vec<String> = carried
        .iter()
        .map(|(name, _)| name.to_ascii_lowercase())
        .collect();
    let filtered = detect::without_headers(&inner, &strip);
    let mut effective = Vec::with_capacity(filtered.len() + 512);
    for (name, value) in &carried {
        effective.extend_from_slice(name.as_bytes());
        effective.extend_from_slice(b": ");
        effective.extend_from_slice(value.as_bytes());
        effective.extend_from_slice(b"\r\n");
    }
    // When the inner entity has its own header block, the carried
    // headers merge into it; otherwise they need the blank-line
    // separator that ends the header block before the body.
    if !detect::starts_with_headers(&filtered) {
        effective.extend_from_slice(b"\r\n");
    }
    effective.extend_from_slice(&filtered);
    Ok(effective)
}

/// Unwrap an opaque-signed message and hand the merged inner RFC 5322
/// bytes to `parse`, mapping any parse error to a malformed S/MIME error.
pub fn opaque_to_raw_message_with<T, E>(
    raw: &[u8],
    max_raw_bytes: usize,
    parse: impl FnOnce(&[u8]) -> Result<T, E>,
) -> Result<T, SmimeError> {
    let effective = prepare_opaque_inner_rfc822(raw, max_raw_bytes)?;
    parse(&effective).map_err(|_| {
        SmimeError::Malformed("unwrapped inner message exceeds MIME limits or cannot be parsed")
    })
}

#[cfg(test)]
pub(crate) mod test_rsa {
    use std::sync::OnceLock;

    /// Deterministic test-only RSA-2048 private key in PKCS#8 DER,
    /// generated once per test binary from a fixed seed.
    pub(crate) fn shared_rsa_pkcs8_der() -> &'static [u8] {
        use rand::SeedableRng as _;
        use rsa::pkcs8::EncodePrivateKey as _;
        static KEY_DER: OnceLock<Vec<u8>> = OnceLock::new();
        KEY_DER
            .get_or_init(|| {
                let mut rng = rand::rngs::StdRng::seed_from_u64(0x5eed_5eed);
                let private = rsa::PrivateKey::new(&mut rng, 2048).expect("test RSA 2048 key");
                private
                    .to_pkcs8_der()
                    .expect("test RSA PKCS#8")
                    .as_bytes()
                    .to_vec()
            })
            .as_slice()
    }

    /// Owned `rcgen::KeyPair` built from [`shared_rsa_pkcs8_der`].
    pub(crate) fn shared_rsa_keypair() -> rcgen::KeyPair {
        let pkcs8 = rustls_pki_types::PrivatePkcs8KeyDer::from(shared_rsa_pkcs8_der());
        rcgen::KeyPair::from_pkcs8_der_and_sign_algo(&pkcs8, &rcgen::PKCS_RSA_SHA256)
            .expect("rcgen accepts the test RSA key")
    }

    /// Shared `&'static rcgen::KeyPair` built once from [`shared_rsa_keypair`].
    pub(crate) fn shared_rsa_keypair_ref() -> &'static rcgen::KeyPair {
        static KEYPAIR: OnceLock<rcgen::KeyPair> = OnceLock::new();
        KEYPAIR.get_or_init(shared_rsa_keypair)
    }
}

#[cfg(test)]
mod tests;
