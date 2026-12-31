//! The one place outbound HTTP clients start. reqwest is built with
//! `rustls-no-provider`, so TLS needs a process-wide rustls crypto provider
//! before any client is built; installing it here (rather than at app
//! startup) also covers clients built in tests and before the updater's own
//! lazy install. The ThreeStrands provider layers pure-Rust `X25519MLKEM768`
//! (from `ml-kem`) on top of `ring` with P-384 classical fallback.
//!
//! reqwest's gzip/brotli/deflate features exist for the image proxy, which
//! must advertise browser-like `Accept-Encoding` support. Feature flags are
//! crate-wide, so the shared builder switches automatic decompression back
//! off: every other client keeps sending no `Accept-Encoding` and sees the
//! response bytes and `Content-Length` exactly as the server sent them.

use std::sync::Once;

static INSTALL_PROVIDER: Once = Once::new();

/// A `reqwest::ClientBuilder` whose TLS backend is ready to use, with
/// automatic response decompression off unless a caller opts back in.
pub fn builder() -> reqwest::ClientBuilder {
    INSTALL_PROVIDER.call_once(|| {
        // Another component (such as app startup) may have installed the
        // provider first; either way a provider is in place.
        crate::tls_provider::install_default();
    });
    reqwest::Client::builder()
        .gzip(false)
        .brotli(false)
        .deflate(false)
}

/// Starts a client for URLs derived from outside content. Proxies may resolve
/// the destination themselves and bypass the guarded resolver. Each caller
/// must also validate the initial URL and every permitted redirect because
/// IP literals bypass DNS.
pub fn public_only_builder() -> reqwest::ClientBuilder {
    builder()
        .no_proxy()
        .referer(false)
        .dns_resolver(crate::net_safety::dns_resolver())
}

#[cfg(test)]
mod tests {
    #[test]
    fn builds_a_tls_capable_client_after_installing_a_provider() {
        let client = super::builder().https_only(true).build();
        assert!(client.is_ok(), "{client:?}");
        let default = rustls::crypto::CryptoProvider::get_default()
            .expect("default rustls provider should be installed");
        assert_eq!(
            default.kx_groups[0].name(),
            rustls::NamedGroup::X25519MLKEM768
        );
    }

    #[tokio::test]
    async fn shared_clients_do_not_advertise_compressed_responses() {
        use std::io::{Read, Write};

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = Vec::new();
            let mut buffer = [0; 1024];
            while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                let read = stream.read(&mut buffer).unwrap();
                if read == 0 {
                    break;
                }
                request.extend_from_slice(&buffer[..read]);
            }
            stream
                .write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")
                .unwrap();
            String::from_utf8(request).unwrap().to_ascii_lowercase()
        });

        let client = super::builder().build().unwrap();
        client
            .get(format!("http://127.0.0.1:{port}/"))
            .send()
            .await
            .unwrap();
        let request = server.join().unwrap();
        assert!(!request.contains("accept-encoding:"), "{request}");
    }
}
