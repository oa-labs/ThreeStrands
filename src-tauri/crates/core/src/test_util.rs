//! Helpers shared by tests across the crate: temporary directories, local
//! test servers, a fake SMTP server, and self-signed certificates.

#[cfg(test)]
pub mod fixtures;
#[cfg(test)]
pub mod smtp_server;

use std::ops::Deref;

use std::path::{Path, PathBuf};
#[cfg(any(test, feature = "test-support"))]
pub use tokio_rustls::TlsAcceptor;

/// A fresh directory under the system temp directory, removed on drop. Drop
/// runs while a failing test unwinds, so a failure does not leave it behind.
pub struct TempDir(tempfile::TempDir);

impl TempDir {
    pub fn new() -> Self {
        Self::named("threestrands-test")
    }

    /// Like [`TempDir::new`], with `prefix` in the directory name so a leaked
    /// directory is traceable to its test.
    pub fn named(prefix: &str) -> Self {
        Self(
            tempfile::Builder::new()
                .prefix(prefix)
                .tempdir()
                .expect("create test temporary directory"),
        )
    }

    pub fn path(&self) -> &Path {
        self.0.path()
    }

    /// Writes `contents` at `relative`, creating parent directories.
    pub fn write(&self, relative: impl AsRef<Path>, contents: impl AsRef<[u8]>) {
        let path = self.path().join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, contents).unwrap();
    }

    pub fn join(&self, name: impl AsRef<Path>) -> PathBuf {
        self.path().join(name)
    }
}

impl Deref for TempDir {
    type Target = Path;

    fn deref(&self) -> &Path {
        self.0.path()
    }
}

impl AsRef<Path> for TempDir {
    fn as_ref(&self) -> &Path {
        self.0.path()
    }
}

/// Binds `router` to an ephemeral loopback port and serves it on a background
/// task. Returns the base URL (`http://127.0.0.1:port`) and the task handle;
/// abort the handle to stop the server.
#[cfg(test)]
pub async fn serve(router: axum::Router) -> (String, tokio::task::JoinHandle<()>) {
    let (address, handle) = serve_at(router).await;
    (format!("http://{address}"), handle)
}

/// Like [`serve`], returning the bound socket address instead of a URL.
#[cfg(test)]
pub async fn serve_at(router: axum::Router) -> (std::net::SocketAddr, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let handle = tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    (address, handle)
}

/// A fresh self-signed certificate for `host`, ready to serve.
#[cfg(test)]
pub struct SelfSigned {
    pub acceptor: tokio_rustls::TlsAcceptor,
    /// The certificate's SHA-256 fingerprint, for a client to pin.
    pub fingerprint: crate::provider::imap::tls::Sha256Fingerprint,
    /// The certificate in DER, for a client to trust as a root.
    pub der: Vec<u8>,
}

#[cfg(test)]
pub fn self_signed(host: &str) -> SelfSigned {
    self_signed_with_org(host, None)
}

#[cfg(test)]
pub fn self_signed_with_org(host: &str, org: Option<&str>) -> SelfSigned {
    use rustls::pki_types::PrivatePkcs8KeyDer;
    crate::tls_provider::install_default();
    let mut params = rcgen::CertificateParams::new(vec![host.to_string()]).unwrap();
    if let Some(org) = org {
        params
            .distinguished_name
            .push(rcgen::DnType::OrganizationName, org);
    }
    let signing_key = rcgen::KeyPair::generate().unwrap();
    let cert = rcgen::CertifiedKey {
        cert: params.self_signed(&signing_key).unwrap(),
        signing_key,
    };
    let config =
        rustls::ServerConfig::builder_with_provider(crate::tls_provider::shared_provider())
            .with_safe_default_protocol_versions()
            .expect("default TLS protocol versions are supported")
            .with_no_client_auth()
            .with_single_cert(
                vec![cert.cert.der().clone()],
                PrivatePkcs8KeyDer::from(cert.signing_key.serialize_der()).into(),
            )
            .unwrap();
    SelfSigned {
        acceptor: tokio_rustls::TlsAcceptor::from(std::sync::Arc::new(config)),
        fingerprint: crate::provider::imap::tls::Sha256Fingerprint::of_certificate(cert.cert.der()),
        der: cert.cert.der().to_vec(),
    }
}

/// A TLS acceptor for a caller-supplied DER certificate + PKCS#8 key, with
/// the certificate's pin fingerprint. For test crates that cannot use
/// `rcgen` (a core dev-dependency): they embed a generated test certificate
/// and build scripted TLS servers from it. Gated on `test-support` (not
/// `cfg(test)`) so dependent crates' tests can use it; the app enables
/// `test-support` only for its own test builds.
#[cfg(any(test, feature = "test-support"))]
pub fn tls_acceptor_from_der(
    cert_der: &[u8],
    key_pkcs8_der: &[u8],
) -> (
    tokio_rustls::TlsAcceptor,
    crate::provider::imap::tls::Sha256Fingerprint,
) {
    use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};
    crate::tls_provider::install_default();
    let config =
        rustls::ServerConfig::builder_with_provider(crate::tls_provider::shared_provider())
            .with_safe_default_protocol_versions()
            .expect("default TLS protocol versions are supported")
            .with_no_client_auth()
            .with_single_cert(
                vec![CertificateDer::from(cert_der.to_vec())],
                PrivatePkcs8KeyDer::from(key_pkcs8_der.to_vec()).into(),
            )
            .unwrap();
    (
        tokio_rustls::TlsAcceptor::from(std::sync::Arc::new(config)),
        crate::provider::imap::tls::Sha256Fingerprint::of_certificate(&CertificateDer::from(
            cert_der.to_vec(),
        )),
    )
}

/// [`self_signed`]'s acceptor and fingerprint, for servers whose client pins
/// the certificate.
#[cfg(test)]
pub fn self_signed_acceptor(
    host: &str,
) -> (
    tokio_rustls::TlsAcceptor,
    crate::provider::imap::tls::Sha256Fingerprint,
) {
    let cert = self_signed(host);
    (cert.acceptor, cert.fingerprint)
}

/// Deterministic test-only RSA-2048 private key in PKCS#8 DER, generated once
/// per test binary from a fixed seed.
#[cfg(test)]
pub fn shared_rsa_pkcs8_der() -> &'static [u8] {
    use rand::SeedableRng as _;
    use rsa::pkcs8::EncodePrivateKey as _;
    static KEY_DER: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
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
#[cfg(test)]
pub fn shared_rsa_keypair() -> rcgen::KeyPair {
    let pkcs8 = rustls::pki_types::PrivatePkcs8KeyDer::from(shared_rsa_pkcs8_der());
    rcgen::KeyPair::from_pkcs8_der_and_sign_algo(&pkcs8, &rcgen::PKCS_RSA_SHA256)
        .expect("rcgen accepts the test RSA key")
}

/// Shared `&'static rcgen::KeyPair` built once from [`shared_rsa_keypair`].
#[cfg(test)]
pub fn shared_rsa_keypair_ref() -> &'static rcgen::KeyPair {
    static KEYPAIR: std::sync::OnceLock<rcgen::KeyPair> = std::sync::OnceLock::new();
    KEYPAIR.get_or_init(shared_rsa_keypair)
}
