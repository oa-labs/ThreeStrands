//! S/MIME signer trust on Linux: Rust X.509 path validation
//! (`rustls-webpki`, in [`super::pathval`]) against the system roots.
//!
//! Root source, first that yields at least one usable anchor:
//!
//! 1. An email-specific p11-kit extract, when present:
//!    `/etc/pki/ca-trust/extracted/pem/email-ca-bundle.pem`
//!    (Fedora/RHEL) or
//!    `/etc/ca-certificates/extracted/email-ca-bundle.pem` (Arch).
//!    These bundles carry the email-protection trust policy, unlike
//!    the TLS bundles below.
//! 2. [`rustls_native_certs::load_native_certs`], which honours
//!    `SSL_CERT_FILE`/`SSL_CERT_DIR` and otherwise reads the system
//!    TLS bundle. Accepted fallback where no email bundle exists:
//!    Debian/Ubuntu ship TLS-trusted roots only, so roots trusted
//!    for TLS are used for email as well. Anchors carry no EKU in
//!    webpki, so the chain EKU checks in `pathval` are what gate
//!    the leaf and intermediates.
//!
//! The roots load lazily on the first evaluation and are cached for
//! the process lifetime. With no usable root from any source,
//! [`super::pathval::validate`] reports
//! [`super::TrustResult::Unavailable`]. Certificate contents are
//! never logged.
//!
//! Revocation is not checked: webpki is called with no CRLs and
//! Linux has no OS revocation service for S/MIME comparable to the
//! macOS/Windows defaults (see `pathval.rs` module docs).

use std::sync::OnceLock;
use std::time::SystemTime;

use rustls_pki_types::{pem::PemObject as _, CertificateDer};

use super::pathval::{self, Anchors};
use super::{SmimeTrustVerifier, TrustResult};

/// Email-specific p11-kit bundles, in preference order.
const EMAIL_CA_BUNDLES: [&str; 2] = [
    "/etc/pki/ca-trust/extracted/pem/email-ca-bundle.pem",
    "/etc/ca-certificates/extracted/email-ca-bundle.pem",
];

/// Largest email bundle read. A system CA bundle is a few hundred
/// KiB; the bound refuses a runaway or replaced file instead of
/// reading it whole. (The stat is checked before the parse; the
/// PEM reader additionally caps each section.)
const MAX_BUNDLE_BYTES: u64 = 4 * 1024 * 1024;

/// System roots, loaded once on first use. Empty when no source
/// yielded a usable root, which evaluates as unavailable.
static SYSTEM_ANCHORS: OnceLock<Anchors> = OnceLock::new();

/// The Linux trust verifier. Stateless: evaluates go through the
/// process-wide [`SYSTEM_ANCHORS`] cache.
struct LinuxTrustVerifier;

impl SmimeTrustVerifier for LinuxTrustVerifier {
    fn evaluate(
        &self,
        leaf_der: &[u8],
        intermediates_der: &[Vec<u8>],
        now: SystemTime,
        _allow_network: bool,
    ) -> TrustResult {
        // Path validation against local roots never touches the
        // network, in either mode.
        let anchors = SYSTEM_ANCHORS.get_or_init(load_anchors);
        pathval::validate(anchors, leaf_der, intermediates_der, now)
    }
}

pub(super) fn verifier() -> Box<dyn SmimeTrustVerifier> {
    Box::new(LinuxTrustVerifier)
}

/// Load the first root source that yields at least one usable
/// anchor, falling back to the native TLS roots. Returns an empty
/// anchor set when no source yields one.
fn load_anchors() -> Anchors {
    for bundle in EMAIL_CA_BUNDLES {
        let roots = load_pem_bundle(bundle);
        let anchors = Anchors::from_roots(
            roots
                .iter()
                .map(|cert: &CertificateDer<'static>| -> &[u8] { cert.as_ref() }),
        );
        if !anchors.is_empty() {
            return anchors;
        }
    }

    let native = rustls_native_certs::load_native_certs();
    Anchors::from_roots(
        native
            .certs
            .iter()
            .map(|cert: &CertificateDer<'static>| -> &[u8] { cert.as_ref() }),
    )
}

/// Parse the certificates in the PEM bundle at `path`.
///
/// A missing, oversize, unopenable or unparsable bundle yields the
/// certificates collected before the failure (usually none), never a
/// panic: the caller falls through to the next root source.
fn load_pem_bundle(path: &str) -> Vec<CertificateDer<'static>> {
    let Ok(metadata) = std::fs::metadata(path) else {
        return Vec::new();
    };
    if metadata.len() > MAX_BUNDLE_BYTES {
        return Vec::new();
    }
    let Ok(iter) = <CertificateDer<'static>>::pem_file_iter(path) else {
        return Vec::new();
    };
    let mut roots = Vec::new();
    for item in iter {
        if let Ok(cert) = item {
            roots.push(cert);
        }
    }
    roots
}
