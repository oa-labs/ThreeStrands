//! S/MIME signer trust through CryptoAPI (`CertGetCertificateChain` with the Email Protection EKU,
//! `CertVerifyCertificateChainPolicy(CERT_CHAIN_POLICY_BASE)`).
//!
//! Stage 3c (threestrands-u2z.8) replaces this placeholder, which reports every
//! chain as unavailable.

use super::{SmimeTrustVerifier, UnavailableTrustVerifier};

pub(super) fn verifier() -> Box<dyn SmimeTrustVerifier> {
    Box::new(UnavailableTrustVerifier)
}
