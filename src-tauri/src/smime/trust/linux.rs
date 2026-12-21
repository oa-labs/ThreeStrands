//! S/MIME signer trust through Rust X.509 path validation (`rustls-webpki`) against the system roots.
//!
//! Stage 3d (threestrands-u2z.9) replaces this placeholder, which reports every
//! chain as unavailable.

use super::{SmimeTrustVerifier, UnavailableTrustVerifier};

pub(super) fn verifier() -> Box<dyn SmimeTrustVerifier> {
    Box::new(UnavailableTrustVerifier)
}
