//! The trust-store boundary for S/MIME verification.
//!
//! Stage 3a defines only this trait and a mock. The real backends —
//! macOS Security.framework, Windows CryptoAPI, and Rust path validation
//! on Linux — arrive in Stages 3b–3d (threestrands-u2z.7/.8/.9) and
//! implement [`SmimeTrustVerifier`] without changing callers. Revocation
//! follows each OS default, per the Mail Verification plan.

use std::time::SystemTime;

/// The outcome of asking an OS trust store about a signer chain.
///
/// This is deliberately smaller than the final [`super::SmimeOutcome`]:
/// the platform-neutral checks in [`super::policy`] (usage, email match,
/// validity) and the cryptographic checks run first, and only their
/// survivor consults the trust store.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrustResult {
    /// The chain validates to a trusted issuer for email protection.
    Trusted,
    /// No trusted issuer anchors the presented chain.
    UntrustedIssuer,
    /// The leaf (or a chain certificate) is revoked.
    Revoked,
    /// A certificate in the chain is outside its validity window at the
    /// supplied instant. The platform-neutral layer also checks the leaf
    /// itself, so this covers intermediates/roots the OS reports.
    Expired,
    /// The trust store could not be consulted (unavailable backend,
    /// OS error). Callers must not treat this as trusted.
    Unavailable,
}

/// Evaluates a signer leaf against a trust store.
///
/// Implementations receive the leaf certificate DER and every other
/// certificate embedded in the CMS `SignedData` (intermediates and any
/// root the sender included), plus the evaluation instant. Validity is
/// evaluated against that instant — never against a sender-chosen
/// `signingTime` or `Date:` — matching the strict current-time rule in
/// `docs/mail-verification-plan.md`.
///
/// Implementations must not panic on malformed DER: the bytes come from
/// an untrusted message, so return [`TrustResult::UntrustedIssuer`] or
/// [`TrustResult::Unavailable`] instead.
pub trait SmimeTrustVerifier: Send + Sync {
    fn evaluate(
        &self,
        leaf_der: &[u8],
        intermediates_der: &[Vec<u8>],
        now: SystemTime,
    ) -> TrustResult;
}

/// Scriptable verifier for tests: always returns the configured result.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MockTrustVerifier {
    pub result: TrustResult,
}

#[cfg(test)]
impl MockTrustVerifier {
    pub fn new(result: TrustResult) -> Self {
        Self { result }
    }

    pub fn trusted() -> Self {
        Self::new(TrustResult::Trusted)
    }
}

#[cfg(test)]
impl SmimeTrustVerifier for MockTrustVerifier {
    fn evaluate(
        &self,
        _leaf_der: &[u8],
        _intermediates_der: &[Vec<u8>],
        _now: SystemTime,
    ) -> TrustResult {
        self.result
    }
}
