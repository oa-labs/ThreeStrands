//! Hybrid post-quantum TLS crypto provider (`X25519MLKEM768` over `ring`).
//!
//! Combines `rustls`'s existing `ring` provider with our already-vetted
//! pure-Rust `ml-kem` (FIPS 203, ML-KEM-768) crate to implement
//! `X25519MLKEM768` (`NamedGroup::X25519MLKEM768`, codepoint `0x11EC`) per
//! `draft-ietf-tls-ecdhe-mlkem` / RFC 10024 — zero new dependencies and no
//! C/CMake toolchain requirement across desktop or mobile targets.
//!
//! Wire format and combiner strictly place ML-KEM first and X25519 second:
//! - Client key share (`pub_key`): `mlkem_encap_key(1184) || x25519_pub(32)` = 1216 bytes
//! - Server key share (`pub_key`): `mlkem_ciphertext(1088) || x25519_pub(32)` = 1120 bytes
//! - Combined shared secret: `mlkem_shared_secret(32) || x25519_shared_secret(32)` = 64 bytes
//!
//! Key-exchange preference order:
//! 1. `X25519MLKEM768` (TLS 1.3 hybrid post-quantum)
//! 2. `SECP384R1` (P-384 classical fallback)
//! 3. `X25519` (classical fallback, also offered via `hybrid_component()`)
//! 4. `SECP256R1` (P-256 classical fallback for broad server compatibility)

use std::sync::{Arc, OnceLock};

use ml_kem::kem::{Decapsulate as _, KeyExport as _};
use ml_kem::{DecapsulationKey, EncapsulationKey, MlKem768};
use rustls::crypto::{
    ring as ring_provider, ActiveKeyExchange, CompletedKeyExchange, CryptoProvider, SharedSecret,
    SupportedKxGroup,
};
use rustls::ffdhe_groups::FfdheGroup;
use rustls::{Error, NamedGroup, PeerMisbehaved, ProtocolVersion};

const MLKEM768_SEED_LEN: usize = 64;
const MLKEM768_ENCAP_LEN: usize = 1184;
const MLKEM768_CIPHERTEXT_LEN: usize = 1088;
const MLKEM768_SHARED_SECRET_LEN: usize = 32;
const X25519_LEN: usize = 32;
const KEM_RANDOMNESS_LEN: usize = 32;

const CLIENT_SHARE_LEN: usize = MLKEM768_ENCAP_LEN + X25519_LEN;
const SERVER_SHARE_LEN: usize = MLKEM768_CIPHERTEXT_LEN + X25519_LEN;

/// Pure-Rust `X25519MLKEM768` hybrid key exchange group backed by `ring`
/// (X25519) and `ml-kem` (ML-KEM-768, FIPS 203).
#[derive(Debug)]
struct X25519MlKem768;

/// Static [`SupportedKxGroup`] handle for `X25519MLKEM768`.
pub static X25519_MLKEM768: &dyn SupportedKxGroup = &X25519MlKem768;

struct ActiveX25519MlKem768 {
    classical: Box<dyn ActiveKeyExchange>,
    decaps_key: Box<DecapsulationKey<MlKem768>>,
    combined_pub_key: Vec<u8>,
}

fn fill_random(buf: &mut [u8]) -> Result<(), Error> {
    ring_provider::default_provider().secure_random.fill(buf)?;
    Ok(())
}

impl SupportedKxGroup for X25519MlKem768 {
    fn start(&self) -> Result<Box<dyn ActiveKeyExchange>, Error> {
        let classical = ring_provider::kx_group::X25519.start()?;

        let mut seed = [0u8; MLKEM768_SEED_LEN];
        fill_random(&mut seed)?;
        let decaps_key = Box::new(DecapsulationKey::<MlKem768>::from_seed(seed.into()));
        seed.fill(0);
        std::hint::black_box(&seed);

        let encap_bytes: [u8; MLKEM768_ENCAP_LEN] =
            decaps_key.encapsulation_key().to_bytes().into();
        let classical_pub = classical.pub_key();
        let mut combined_pub_key = Vec::with_capacity(CLIENT_SHARE_LEN);
        combined_pub_key.extend_from_slice(&encap_bytes);
        combined_pub_key.extend_from_slice(classical_pub);

        Ok(Box::new(ActiveX25519MlKem768 {
            classical,
            decaps_key,
            combined_pub_key,
        }))
    }

    fn start_and_complete(&self, client_share: &[u8]) -> Result<CompletedKeyExchange, Error> {
        if client_share.len() != CLIENT_SHARE_LEN {
            return Err(PeerMisbehaved::InvalidKeyShare.into());
        }
        let (mlkem_ek_bytes, x25519_peer) = client_share.split_at(MLKEM768_ENCAP_LEN);
        let ek: [u8; MLKEM768_ENCAP_LEN] = mlkem_ek_bytes
            .try_into()
            .map_err(|_| Error::PeerMisbehaved(PeerMisbehaved::InvalidKeyShare))?;
        let encaps_key = EncapsulationKey::<MlKem768>::new(&ek.into())
            .map_err(|_| Error::PeerMisbehaved(PeerMisbehaved::InvalidKeyShare))?;

        let classical = ring_provider::kx_group::X25519.start_and_complete(x25519_peer)?;

        let mut randomness = [0u8; KEM_RANDOMNESS_LEN];
        fill_random(&mut randomness)?;
        let (ct, mlkem_ss) = encaps_key.encapsulate_deterministic(&randomness.into());
        randomness.fill(0);
        std::hint::black_box(&randomness);

        let ct_bytes: [u8; MLKEM768_CIPHERTEXT_LEN] = ct.into();
        let mlkem_ss_bytes: [u8; MLKEM768_SHARED_SECRET_LEN] = mlkem_ss.into();

        let mut pub_key = Vec::with_capacity(SERVER_SHARE_LEN);
        pub_key.extend_from_slice(&ct_bytes);
        pub_key.extend_from_slice(&classical.pub_key);

        let classical_ss = classical.secret.secret_bytes();
        let mut secret = Vec::with_capacity(MLKEM768_SHARED_SECRET_LEN + classical_ss.len());
        secret.extend_from_slice(&mlkem_ss_bytes);
        secret.extend_from_slice(classical_ss);

        Ok(CompletedKeyExchange {
            group: NamedGroup::X25519MLKEM768,
            pub_key,
            secret: SharedSecret::from(secret),
        })
    }

    fn ffdhe_group(&self) -> Option<FfdheGroup<'static>> {
        None
    }

    fn name(&self) -> NamedGroup {
        NamedGroup::X25519MLKEM768
    }

    fn fips(&self) -> bool {
        false
    }

    fn usable_for_version(&self, version: ProtocolVersion) -> bool {
        version == ProtocolVersion::TLSv1_3
    }
}

impl ActiveKeyExchange for ActiveX25519MlKem768 {
    fn complete(self: Box<Self>, peer_pub_key: &[u8]) -> Result<SharedSecret, Error> {
        if peer_pub_key.len() != SERVER_SHARE_LEN {
            return Err(PeerMisbehaved::InvalidKeyShare.into());
        }
        let (mlkem_ct_bytes, x25519_peer) = peer_pub_key.split_at(MLKEM768_CIPHERTEXT_LEN);
        // Complete classical ECDH first so invalid or low-order X25519 points fail immediately.
        let classical_ss = self.classical.complete(x25519_peer)?;

        let ct: [u8; MLKEM768_CIPHERTEXT_LEN] = mlkem_ct_bytes
            .try_into()
            .map_err(|_| Error::PeerMisbehaved(PeerMisbehaved::InvalidKeyShare))?;
        let mlkem_ss: [u8; MLKEM768_SHARED_SECRET_LEN] =
            self.decaps_key.decapsulate(&ct.into()).into();

        let classical_bytes = classical_ss.secret_bytes();
        let mut secret = Vec::with_capacity(MLKEM768_SHARED_SECRET_LEN + classical_bytes.len());
        secret.extend_from_slice(&mlkem_ss);
        secret.extend_from_slice(classical_bytes);

        Ok(SharedSecret::from(secret))
    }

    fn hybrid_component(&self) -> Option<(NamedGroup, &[u8])> {
        Some((self.classical.group(), self.classical.pub_key()))
    }

    fn complete_hybrid_component(
        self: Box<Self>,
        peer_pub_key: &[u8],
    ) -> Result<SharedSecret, Error> {
        self.classical.complete(peer_pub_key)
    }

    fn pub_key(&self) -> &[u8] {
        &self.combined_pub_key
    }

    fn ffdhe_group(&self) -> Option<FfdheGroup<'static>> {
        None
    }

    fn group(&self) -> NamedGroup {
        NamedGroup::X25519MLKEM768
    }
}

/// Builds the ThreeStrands `rustls::CryptoProvider`: `ring` cipher suites and
/// signature verification with `X25519MLKEM768` preferred, followed by P-384,
/// X25519, and P-256 classical fallbacks.
pub fn default_provider() -> CryptoProvider {
    let mut provider = ring_provider::default_provider();
    provider.kx_groups = vec![
        X25519_MLKEM768,
        ring_provider::kx_group::SECP384R1,
        ring_provider::kx_group::X25519,
        ring_provider::kx_group::SECP256R1,
    ];
    provider
}

/// Returns a process-wide shared `Arc<CryptoProvider>` for builders and verifiers.
pub fn shared_provider() -> Arc<CryptoProvider> {
    static PROVIDER: OnceLock<Arc<CryptoProvider>> = OnceLock::new();
    PROVIDER
        .get_or_init(|| Arc::new(default_provider()))
        .clone()
}

/// Installs the ThreeStrands hybrid post-quantum provider as rustls's
/// process-wide default. Safe to call repeatedly; first installer wins.
pub fn install_default() {
    let _ = default_provider().install_default();
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustls::pki_types::PrivatePkcs8KeyDer;
    use rustls::{ClientConfig, ClientConnection, RootCertStore, ServerConfig, ServerConnection};
    use std::io;

    fn test_cert() -> (
        Vec<rustls::pki_types::CertificateDer<'static>>,
        PrivatePkcs8KeyDer<'static>,
    ) {
        let params = rcgen::CertificateParams::new(vec!["localhost".to_string()]).unwrap();
        let signing_key = rcgen::KeyPair::generate().unwrap();
        let cert = params.self_signed(&signing_key).unwrap();
        (
            vec![cert.der().clone()],
            PrivatePkcs8KeyDer::from(signing_key.serialize_der()),
        )
    }

    fn drive_handshake(client: &mut ClientConnection, server: &mut ServerConnection) {
        let mut buf = Vec::new();
        for _ in 0..32 {
            let mut progressed = false;

            buf.clear();
            while client.wants_write() {
                let n = client.write_tls(&mut buf).unwrap();
                if n == 0 {
                    break;
                }
                progressed = true;
            }
            if !buf.is_empty() {
                let mut reader = io::Cursor::new(&buf);
                server.read_tls(&mut reader).unwrap();
                server.process_new_packets().unwrap();
            }

            buf.clear();
            while server.wants_write() {
                let n = server.write_tls(&mut buf).unwrap();
                if n == 0 {
                    break;
                }
                progressed = true;
            }
            if !buf.is_empty() {
                let mut reader = io::Cursor::new(&buf);
                client.read_tls(&mut reader).unwrap();
                client.process_new_packets().unwrap();
            }

            if !client.is_handshaking() && !server.is_handshaking() {
                return;
            }
            assert!(progressed, "TLS handshake stalled before completing");
        }
        panic!("TLS handshake did not finish within iteration limit");
    }

    fn make_pair(
        server_kx_groups: Vec<&'static dyn SupportedKxGroup>,
        server_versions: &[&'static rustls::SupportedProtocolVersion],
    ) -> (ClientConnection, ServerConnection) {
        let (certs, key) = test_cert();
        let mut roots = RootCertStore::empty();
        for cert in &certs {
            roots.add(cert.clone()).unwrap();
        }

        let client_config = ClientConfig::builder_with_provider(shared_provider())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth();

        let mut server_provider = ring_provider::default_provider();
        server_provider.kx_groups = server_kx_groups;
        let server_config = ServerConfig::builder_with_provider(Arc::new(server_provider))
            .with_protocol_versions(server_versions)
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(certs, key.into())
            .unwrap();

        let server_name = "localhost".try_into().unwrap();
        (
            ClientConnection::new(Arc::new(client_config), server_name).unwrap(),
            ServerConnection::new(Arc::new(server_config)).unwrap(),
        )
    }

    #[test]
    fn provider_orders_pq_then_p384_then_x25519_then_p256() {
        let provider = default_provider();
        let names: Vec<NamedGroup> = provider.kx_groups.iter().map(|g| g.name()).collect();
        assert_eq!(
            names,
            vec![
                NamedGroup::X25519MLKEM768,
                NamedGroup::secp384r1,
                NamedGroup::X25519,
                NamedGroup::secp256r1,
            ]
        );
        assert!(X25519_MLKEM768.ffdhe_group().is_none());
        assert!(!X25519_MLKEM768.fips());
        assert!(X25519_MLKEM768.usable_for_version(ProtocolVersion::TLSv1_3));
        assert!(!X25519_MLKEM768.usable_for_version(ProtocolVersion::TLSv1_2));
    }

    #[test]
    fn wire_lengths_and_round_trip_match() {
        let client_kx = X25519_MLKEM768.start().unwrap();
        assert_eq!(client_kx.group(), NamedGroup::X25519MLKEM768);
        assert!(client_kx.ffdhe_group().is_none());
        assert_eq!(client_kx.pub_key().len(), 1216);

        let (component_group, component_share) = client_kx.hybrid_component().unwrap();
        assert_eq!(component_group, NamedGroup::X25519);
        assert_eq!(component_share, &client_kx.pub_key()[MLKEM768_ENCAP_LEN..]);

        let server_kx = X25519_MLKEM768
            .start_and_complete(client_kx.pub_key())
            .unwrap();
        assert_eq!(server_kx.group, NamedGroup::X25519MLKEM768);
        assert_eq!(server_kx.pub_key.len(), 1120);
        assert_eq!(server_kx.secret.secret_bytes().len(), 64);

        let client_ss = client_kx.complete(&server_kx.pub_key).unwrap();
        assert_eq!(client_ss.secret_bytes().len(), 64);
        assert_eq!(client_ss.secret_bytes(), server_kx.secret.secret_bytes());
    }

    #[test]
    fn hybrid_classical_fallback_completes_x25519() {
        let client_kx = X25519_MLKEM768.start().unwrap();
        let (group, x25519_share) = client_kx.hybrid_component().unwrap();
        assert_eq!(group, NamedGroup::X25519);
        let server_kx = ring_provider::kx_group::X25519
            .start_and_complete(x25519_share)
            .unwrap();
        let client_ss = client_kx
            .complete_hybrid_component(&server_kx.pub_key)
            .unwrap();
        assert_eq!(client_ss.secret_bytes().len(), 32);
        assert_eq!(client_ss.secret_bytes(), server_kx.secret.secret_bytes());
    }

    #[test]
    fn malformed_and_low_order_shares_are_refused() {
        let valid_client = X25519_MLKEM768.start().unwrap();
        let valid_client_share = valid_client.pub_key().to_vec();
        let valid_server = X25519_MLKEM768
            .start_and_complete(&valid_client_share)
            .unwrap();

        let expected = Err(Error::PeerMisbehaved(PeerMisbehaved::InvalidKeyShare));

        // Server-side validation.
        assert!(matches!(
            X25519_MLKEM768.start_and_complete(&[]),
            Err(Error::PeerMisbehaved(PeerMisbehaved::InvalidKeyShare))
        ));
        assert!(matches!(
            X25519_MLKEM768.start_and_complete(&valid_client_share[..CLIENT_SHARE_LEN - 1]),
            Err(Error::PeerMisbehaved(PeerMisbehaved::InvalidKeyShare))
        ));
        let mut long_client = valid_client_share.clone();
        long_client.push(0);
        assert!(matches!(
            X25519_MLKEM768.start_and_complete(&long_client),
            Err(Error::PeerMisbehaved(PeerMisbehaved::InvalidKeyShare))
        ));
        let mut bad_mlkem = vec![0xffu8; MLKEM768_ENCAP_LEN];
        bad_mlkem.extend_from_slice(&valid_client_share[MLKEM768_ENCAP_LEN..]);
        assert!(matches!(
            X25519_MLKEM768.start_and_complete(&bad_mlkem),
            Err(Error::PeerMisbehaved(PeerMisbehaved::InvalidKeyShare))
        ));
        let mut zero_x25519 = valid_client_share[..MLKEM768_ENCAP_LEN].to_vec();
        zero_x25519.extend_from_slice(&[0u8; X25519_LEN]);
        assert!(matches!(
            X25519_MLKEM768.start_and_complete(&zero_x25519),
            Err(Error::PeerMisbehaved(PeerMisbehaved::InvalidKeyShare))
        ));

        // Client-side validation.
        assert_eq!(
            X25519_MLKEM768.start().unwrap().complete(&[]).map(|_| ()),
            expected
        );
        assert_eq!(
            X25519_MLKEM768
                .start()
                .unwrap()
                .complete(&valid_server.pub_key[..SERVER_SHARE_LEN - 1])
                .map(|_| ()),
            expected
        );
        let mut long_server = valid_server.pub_key.clone();
        long_server.push(0);
        assert_eq!(
            X25519_MLKEM768
                .start()
                .unwrap()
                .complete(&long_server)
                .map(|_| ()),
            expected
        );
        let mut zero_server_x25519 = vec![0u8; MLKEM768_CIPHERTEXT_LEN];
        zero_server_x25519.extend_from_slice(&[0u8; X25519_LEN]);
        assert_eq!(
            X25519_MLKEM768
                .start()
                .unwrap()
                .complete(&zero_server_x25519)
                .map(|_| ()),
            expected
        );

        // Tampered ML-KEM ciphertext yields a different secret via implicit rejection.
        let mut tampered_server_share = valid_server.pub_key.clone();
        tampered_server_share[0] ^= 1;
        let rejected_ss = valid_client.complete(&tampered_server_share).unwrap();
        assert_eq!(rejected_ss.secret_bytes().len(), 64);
        assert_ne!(
            rejected_ss.secret_bytes(),
            valid_server.secret.secret_bytes()
        );

        // Hybrid component refusal.
        assert_eq!(
            X25519_MLKEM768
                .start()
                .unwrap()
                .complete_hybrid_component(&[0u8; 31])
                .map(|_| ()),
            expected
        );
        assert_eq!(
            X25519_MLKEM768
                .start()
                .unwrap()
                .complete_hybrid_component(&[0u8; 32])
                .map(|_| ()),
            expected
        );
    }

    #[test]
    fn tls13_negotiates_x25519_mlkem768_with_pq_server() {
        let (mut client, mut server) =
            make_pair(default_provider().kx_groups, rustls::DEFAULT_VERSIONS);
        drive_handshake(&mut client, &mut server);
        assert_eq!(client.protocol_version(), Some(ProtocolVersion::TLSv1_3));
        assert_eq!(
            client.negotiated_key_exchange_group().unwrap().name(),
            NamedGroup::X25519MLKEM768
        );
        assert_eq!(
            server.negotiated_key_exchange_group().unwrap().name(),
            NamedGroup::X25519MLKEM768
        );
    }

    #[test]
    fn tls13_falls_back_to_p384_before_x25519_and_p256() {
        let (mut client, mut server) = make_pair(
            vec![
                ring_provider::kx_group::SECP384R1,
                ring_provider::kx_group::X25519,
                ring_provider::kx_group::SECP256R1,
            ],
            rustls::DEFAULT_VERSIONS,
        );
        drive_handshake(&mut client, &mut server);
        assert_eq!(client.protocol_version(), Some(ProtocolVersion::TLSv1_3));
        assert_eq!(
            client.negotiated_key_exchange_group().unwrap().name(),
            NamedGroup::secp384r1
        );
    }

    #[test]
    fn tls13_falls_back_to_x25519_via_hybrid_component() {
        let (mut client, mut server) = make_pair(
            vec![ring_provider::kx_group::X25519],
            rustls::DEFAULT_VERSIONS,
        );
        drive_handshake(&mut client, &mut server);
        assert_eq!(client.protocol_version(), Some(ProtocolVersion::TLSv1_3));
        assert_eq!(
            client.negotiated_key_exchange_group().unwrap().name(),
            NamedGroup::X25519
        );
    }

    #[test]
    fn tls13_falls_back_to_p256_when_server_only_supports_p256() {
        let (mut client, mut server) = make_pair(
            vec![ring_provider::kx_group::SECP256R1],
            rustls::DEFAULT_VERSIONS,
        );
        drive_handshake(&mut client, &mut server);
        assert_eq!(client.protocol_version(), Some(ProtocolVersion::TLSv1_3));
        assert_eq!(
            client.negotiated_key_exchange_group().unwrap().name(),
            NamedGroup::secp256r1
        );
    }

    #[test]
    fn tls12_only_server_completes_handshake() {
        let (mut client, mut server) = make_pair(
            vec![
                ring_provider::kx_group::SECP384R1,
                ring_provider::kx_group::X25519,
                ring_provider::kx_group::SECP256R1,
            ],
            &[&rustls::version::TLS12],
        );
        drive_handshake(&mut client, &mut server);
        assert_eq!(client.protocol_version(), Some(ProtocolVersion::TLSv1_2));
    }
}
