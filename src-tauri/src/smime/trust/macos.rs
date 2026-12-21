//! S/MIME signer trust through Security.framework (`SecPolicyCreateWithProperties(kSecPolicyAppleSMIME)`,
//! `SecTrustCreateWithCertificates`, `SecTrustEvaluateWithError`).
//!
//! Stage 3b (threestrands-u2z.7) replaces this placeholder, which reports every
//! chain as unavailable.

use super::{SmimeTrustVerifier, UnavailableTrustVerifier};

pub(super) fn verifier() -> Box<dyn SmimeTrustVerifier> {
    Box::new(UnavailableTrustVerifier)
}
