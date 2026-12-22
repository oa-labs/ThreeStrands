//! The trust-store boundary for S/MIME verification.
//!
//! [`platform_verifier`] returns this platform's backend: macOS
//! Security.framework (`macos.rs`, Stage 3b, threestrands-u2z.7), Windows
//! CryptoAPI (`windows.rs`, Stage 3c, threestrands-u2z.8), and Rust path
//! validation against the system roots on Linux (`linux.rs` loads the
//! roots, `pathval.rs` validates; Stage 3d, threestrands-u2z.9).
//! `pathval.rs` takes its trust anchors as an argument and also compiles
//! under `cfg(test)`, so its tests run on every platform. Every other target, Android included, gets
//! [`UnavailableTrustVerifier`]. Revocation follows each OS default, per
//! the Mail Verification plan.
//!
//! [`SmimeTrustVerifier::evaluate`] may block (an OS trust evaluation can
//! fetch intermediates or revocation data over the network), so async
//! callers run it on the blocking pool.

use std::time::SystemTime;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(any(target_os = "linux", test))]
mod pathval;
#[cfg(target_os = "windows")]
mod windows;
#[cfg(any(target_os = "windows", test))]
mod windows_status;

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
/// `allow_network` separates automatic evaluation from an explicit
/// user-requested check: automatic evaluation must not fetch
/// intermediates or revocation data over the network (a fetch would
/// tell the issuer, and with it the sender, that the message was
/// opened), so backends disable network retrieval when it is false.
/// Linux path validation is already offline and ignores the flag.
/// Explicit checks pass `true` for the OS defaults.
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
        allow_network: bool,
    ) -> TrustResult;
}

/// The trust verifier for targets without a backend: every chain is
/// [`TrustResult::Unavailable`], never trusted.
#[derive(Clone, Copy, Debug, Default)]
pub struct UnavailableTrustVerifier;

impl SmimeTrustVerifier for UnavailableTrustVerifier {
    fn evaluate(
        &self,
        _leaf_der: &[u8],
        _intermediates_der: &[Vec<u8>],
        _now: SystemTime,
        _allow_network: bool,
    ) -> TrustResult {
        TrustResult::Unavailable
    }
}

/// This platform's trust verifier: Security.framework on macOS, CryptoAPI
/// on Windows, Rust path validation against the system roots on Linux, and
/// [`UnavailableTrustVerifier`] elsewhere.
#[allow(unreachable_code)]
pub fn platform_verifier() -> Box<dyn SmimeTrustVerifier> {
    #[cfg(target_os = "macos")]
    return macos::verifier();
    #[cfg(target_os = "windows")]
    return windows::verifier();
    #[cfg(target_os = "linux")]
    return linux::verifier();
    Box::new(UnavailableTrustVerifier)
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
        _allow_network: bool,
    ) -> TrustResult {
        self.result
    }
}
