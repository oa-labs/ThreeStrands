//! Frozen organization join-code vectors. An organization join code is a
//! persistent, cross-version format: a code created by one app version must
//! keep decoding in every later one. If any assertion here changes, the format
//! changed — bump `ORG_CODE_VERSION` and keep decoding version 1 instead.

use serde_bytes::ByteBuf;
use threestrands_sync_envelope::{
    decode_org_code, encode_org_code, open_org_manifest, open_org_manifest_v2,
    org_mldsa_verify_key_hash, seal_org_manifest_v2_with_nonce, seal_org_manifest_with_nonce,
    HybridSigningKey, OrgChannel, OrgGoogleOAuth, OrgJoinCode, OrgManifest, OrgManifestError,
    OrgSource, SigningKey, ORG_CODE_VERSION, ORG_CODE_VERSION_V2, ORG_ID_LEN, ORG_READ_KEY_LEN,
    ORG_VERIFY_KEY_LEN,
};

const GOLDEN_STATIC_ORG_CODE: &str = include_str!("vectors/org_code_v1_static.txt");
const GOLDEN_HYBRID_ORG_CODE: &str = include_str!("vectors/org_code_v1_hybrid.txt");
const GOLDEN_V2_HYBRID_ORG_CODE: &str = include_str!("vectors/org_code_v2_hybrid.txt");
const GOLDEN_PLAIN_MANIFEST_HEX: &str = include_str!("vectors/org_manifest_v1_plain.hex");
const GOLDEN_ENCRYPTED_MANIFEST_HEX: &str = include_str!("vectors/org_manifest_v1_encrypted.hex");
const GOLDEN_V2_PLAIN_MANIFEST_HEX: &str = include_str!("vectors/org_manifest_v2_plain.hex");
const GOLDEN_V2_ENCRYPTED_MANIFEST_HEX: &str =
    include_str!("vectors/org_manifest_v2_encrypted.hex");

const MANIFEST_ORG_ID: [u8; ORG_ID_LEN] = [0x84; ORG_ID_LEN];
const MANIFEST_SIGNER_SEED: [u8; 32] = [0x61; 32];
const MANIFEST_SIGNER_MLDSA_SEED: [u8; 32] = [0x71; 32];
const MANIFEST_ROTATED_SEED: [u8; 32] = [0x62; 32];
const MANIFEST_ROTATED_MLDSA_SEED: [u8; 32] = [0x72; 32];
const MANIFEST_READ_KEY: [u8; ORG_READ_KEY_LEN] = [0x22; ORG_READ_KEY_LEN];
const MANIFEST_NONCE: [u8; 24] = [0x5a; 24];

fn hex_decode(hex: &str) -> Vec<u8> {
    hex::decode(hex.trim()).expect("expected a hex fixture")
}

fn golden_v2_signer() -> HybridSigningKey {
    HybridSigningKey::from_parts(
        SigningKey::from_bytes(&MANIFEST_SIGNER_SEED),
        MANIFEST_SIGNER_MLDSA_SEED,
    )
}

fn golden_v2_rotated() -> HybridSigningKey {
    HybridSigningKey::from_parts(
        SigningKey::from_bytes(&MANIFEST_ROTATED_SEED),
        MANIFEST_ROTATED_MLDSA_SEED,
    )
}

fn golden_manifest() -> OrgManifest {
    let next_key = SigningKey::from_bytes(&MANIFEST_ROTATED_SEED).verifying_key();
    OrgManifest {
        published_at_ms: 1_800_000_000_000,
        org_name: "Northwind Corp".to_string(),
        google_oauth_clients: vec![OrgGoogleOAuth {
            client_id: "987654-xyz.apps.googleusercontent.com".to_string(),
            client_secret: "GOCSPX-golden-hybrid-secret".to_string(),
            project_id: Some("northwind-mail".to_string()),
            display_name: Some("Northwind Mail".to_string()),
            domains: vec!["northwind.example".to_string()],
        }],
        next_verify_key: Some(ByteBuf::from(next_key.to_bytes().to_vec())),
        next_mldsa_verify_key_hash: None,
        logo_png: None,
    }
}

fn golden_v2_manifest() -> OrgManifest {
    let next_key = golden_v2_rotated().verifying_key();
    let next_hash = org_mldsa_verify_key_hash(next_key.mldsa_bytes());
    let mut manifest = golden_manifest();
    manifest.next_verify_key = Some(ByteBuf::from(next_key.ed25519().to_bytes().to_vec()));
    manifest.next_mldsa_verify_key_hash = Some(ByteBuf::from(next_hash.to_vec()));
    manifest
}

fn golden_static_code() -> OrgJoinCode {
    OrgJoinCode {
        version: ORG_CODE_VERSION,
        org_id: ByteBuf::from(vec![0x42; ORG_ID_LEN]),
        org_name: "Acme Workspace".to_string(),
        google_oauth: Some(OrgGoogleOAuth {
            client_id: "123456-abc.apps.googleusercontent.com".to_string(),
            client_secret: "GOCSPX-golden-static-secret".to_string(),
            project_id: Some("acme-workspace-mail".to_string()),
            display_name: None,
            domains: vec!["acme.example".to_string()],
        }),
        channel: None,
    }
}

fn golden_hybrid_code() -> OrgJoinCode {
    OrgJoinCode {
        version: ORG_CODE_VERSION,
        org_id: ByteBuf::from(vec![0x84; ORG_ID_LEN]),
        org_name: "Northwind Corp".to_string(),
        google_oauth: Some(OrgGoogleOAuth {
            client_id: "987654-xyz.apps.googleusercontent.com".to_string(),
            client_secret: "GOCSPX-golden-hybrid-secret".to_string(),
            project_id: Some("northwind-mail".to_string()),
            display_name: Some("Northwind Mail".to_string()),
            domains: vec!["northwind.example".to_string()],
        }),
        channel: Some(OrgChannel {
            verify_key: ByteBuf::from(vec![0x11; ORG_VERIFY_KEY_LEN]),
            mldsa_verify_key_hash: None,
            read_key: Some(ByteBuf::from(vec![0x22; ORG_READ_KEY_LEN])),
            sources: vec![
                OrgSource {
                    kind: "https".to_string(),
                    config_json: r#"{"url":"https://config.northwind.example/org.cbor"}"#
                        .to_string(),
                    secrets_json: None,
                },
                OrgSource {
                    kind: "s3".to_string(),
                    config_json: r#"{"bucket":"nw-org","prefix":"cfg"}"#.to_string(),
                    secrets_json: None,
                },
            ],
            poll_interval_secs: Some(3_600),
        }),
    }
}

fn golden_v2_hybrid_code() -> OrgJoinCode {
    let signer_vk = golden_v2_signer().verifying_key();
    let hash = org_mldsa_verify_key_hash(signer_vk.mldsa_bytes());
    let mut code = golden_hybrid_code();
    code.version = ORG_CODE_VERSION_V2;
    let ch = code.channel.as_mut().unwrap();
    ch.verify_key = ByteBuf::from(signer_vk.ed25519().to_bytes().to_vec());
    ch.mldsa_verify_key_hash = Some(ByteBuf::from(hash.to_vec()));
    code
}

#[test]
fn the_frozen_v1_static_org_code_decodes_and_re_encodes_identically() {
    let trimmed = GOLDEN_STATIC_ORG_CODE.trim();
    assert!(
        trimmed.len() < 400,
        "static org join code exceeded compact QR target: {}",
        trimmed.len()
    );
    let decoded = decode_org_code(GOLDEN_STATIC_ORG_CODE).unwrap();
    assert_eq!(decoded, golden_static_code());
    assert_eq!(encode_org_code(&golden_static_code()).unwrap(), trimmed);
}

#[test]
fn the_frozen_v1_hybrid_org_code_decodes_and_re_encodes_identically() {
    let trimmed = GOLDEN_HYBRID_ORG_CODE.trim();
    assert!(
        trimmed.len() < 800,
        "hybrid org join code exceeded compact QR target: {}",
        trimmed.len()
    );
    let decoded = decode_org_code(GOLDEN_HYBRID_ORG_CODE).unwrap();
    assert_eq!(decoded, golden_hybrid_code());
    assert_eq!(encode_org_code(&golden_hybrid_code()).unwrap(), trimmed);
}

#[test]
fn the_frozen_v1_plain_manifest_encodes_and_verifies_identically() {
    let signer = SigningKey::from_bytes(&MANIFEST_SIGNER_SEED);
    let manifest = golden_manifest();
    let encoded =
        seal_org_manifest_with_nonce(&signer, MANIFEST_ORG_ID, 1, None, &manifest, MANIFEST_NONCE)
            .unwrap();
    assert_eq!(hex::encode(&encoded), GOLDEN_PLAIN_MANIFEST_HEX.trim());
    let opened = open_org_manifest(
        &hex_decode(GOLDEN_PLAIN_MANIFEST_HEX),
        &MANIFEST_ORG_ID,
        &signer.verifying_key(),
        None,
        0,
    )
    .unwrap();
    assert_eq!(opened.revision, 1);
    assert!(!opened.encrypted);
    assert_eq!(opened.manifest, manifest);
}

#[test]
fn the_frozen_v1_encrypted_manifest_encodes_decrypts_and_verifies_identically() {
    let signer = SigningKey::from_bytes(&MANIFEST_SIGNER_SEED);
    let manifest = golden_manifest();
    let encoded = seal_org_manifest_with_nonce(
        &signer,
        MANIFEST_ORG_ID,
        2,
        Some(&MANIFEST_READ_KEY),
        &manifest,
        MANIFEST_NONCE,
    )
    .unwrap();
    assert_eq!(hex::encode(&encoded), GOLDEN_ENCRYPTED_MANIFEST_HEX.trim());
    let opened = open_org_manifest(
        &hex_decode(GOLDEN_ENCRYPTED_MANIFEST_HEX),
        &MANIFEST_ORG_ID,
        &signer.verifying_key(),
        Some(&MANIFEST_READ_KEY),
        1,
    )
    .unwrap();
    assert_eq!(opened.revision, 2);
    assert!(opened.encrypted);
    assert_eq!(opened.manifest, manifest);
}

#[test]
fn the_frozen_v2_hybrid_org_code_decodes_and_re_encodes_identically() {
    let trimmed = GOLDEN_V2_HYBRID_ORG_CODE.trim();
    assert!(
        trimmed.len() < 900,
        "v2 hybrid org join code exceeded compact QR target: {}",
        trimmed.len()
    );
    let decoded = decode_org_code(GOLDEN_V2_HYBRID_ORG_CODE).unwrap();
    assert_eq!(decoded, golden_v2_hybrid_code());
    assert_eq!(encode_org_code(&golden_v2_hybrid_code()).unwrap(), trimmed);
}

#[test]
fn the_frozen_v2_plain_manifest_encodes_and_verifies_identically() {
    let signer = golden_v2_signer();
    let vk = signer.verifying_key();
    let hash = org_mldsa_verify_key_hash(vk.mldsa_bytes());
    let manifest = golden_v2_manifest();
    let encoded = seal_org_manifest_v2_with_nonce(
        &signer,
        MANIFEST_ORG_ID,
        1,
        None,
        &manifest,
        MANIFEST_NONCE,
    )
    .unwrap();
    assert_eq!(hex::encode(&encoded), GOLDEN_V2_PLAIN_MANIFEST_HEX.trim());
    let opened = open_org_manifest_v2(
        &hex_decode(GOLDEN_V2_PLAIN_MANIFEST_HEX),
        &MANIFEST_ORG_ID,
        vk.ed25519(),
        &hash,
        None,
        0,
    )
    .unwrap();
    assert_eq!(opened.revision, 1);
    assert!(!opened.encrypted);
    assert_eq!(opened.manifest, manifest);

    // Legacy v1 golden manifest must be refused by v2 verifier.
    assert_eq!(
        open_org_manifest_v2(
            &hex_decode(GOLDEN_PLAIN_MANIFEST_HEX),
            &MANIFEST_ORG_ID,
            vk.ed25519(),
            &hash,
            None,
            0,
        ),
        Err(OrgManifestError::Malformed)
    );
}

#[test]
fn the_frozen_v2_encrypted_manifest_encodes_decrypts_and_verifies_identically() {
    let signer = golden_v2_signer();
    let vk = signer.verifying_key();
    let hash = org_mldsa_verify_key_hash(vk.mldsa_bytes());
    let manifest = golden_v2_manifest();
    let encoded = seal_org_manifest_v2_with_nonce(
        &signer,
        MANIFEST_ORG_ID,
        2,
        Some(&MANIFEST_READ_KEY),
        &manifest,
        MANIFEST_NONCE,
    )
    .unwrap();
    assert_eq!(
        hex::encode(&encoded),
        GOLDEN_V2_ENCRYPTED_MANIFEST_HEX.trim()
    );
    let opened = open_org_manifest_v2(
        &hex_decode(GOLDEN_V2_ENCRYPTED_MANIFEST_HEX),
        &MANIFEST_ORG_ID,
        vk.ed25519(),
        &hash,
        Some(&MANIFEST_READ_KEY),
        1,
    )
    .unwrap();
    assert_eq!(opened.revision, 2);
    assert!(opened.encrypted);
    assert_eq!(opened.manifest, manifest);
}

/// Regenerates the frozen files. Run deliberately, only for an intentional
/// format change: `cargo test -p threestrands-sync-envelope --test
/// org_code_vectors -- --ignored regenerate`.
#[test]
#[ignore]
fn regenerate() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/vectors");
    std::fs::write(
        dir.join("org_code_v1_static.txt"),
        format!("{}\n", encode_org_code(&golden_static_code()).unwrap()),
    )
    .unwrap();
    std::fs::write(
        dir.join("org_code_v1_hybrid.txt"),
        format!("{}\n", encode_org_code(&golden_hybrid_code()).unwrap()),
    )
    .unwrap();
    std::fs::write(
        dir.join("org_code_v2_hybrid.txt"),
        format!("{}\n", encode_org_code(&golden_v2_hybrid_code()).unwrap()),
    )
    .unwrap();
    let signer = SigningKey::from_bytes(&MANIFEST_SIGNER_SEED);
    let plain = seal_org_manifest_with_nonce(
        &signer,
        MANIFEST_ORG_ID,
        1,
        None,
        &golden_manifest(),
        MANIFEST_NONCE,
    )
    .unwrap();
    std::fs::write(
        dir.join("org_manifest_v1_plain.hex"),
        format!("{}\n", hex::encode(&plain)),
    )
    .unwrap();
    let encrypted = seal_org_manifest_with_nonce(
        &signer,
        MANIFEST_ORG_ID,
        2,
        Some(&MANIFEST_READ_KEY),
        &golden_manifest(),
        MANIFEST_NONCE,
    )
    .unwrap();
    std::fs::write(
        dir.join("org_manifest_v1_encrypted.hex"),
        format!("{}\n", hex::encode(&encrypted)),
    )
    .unwrap();

    let v2_signer = golden_v2_signer();
    let v2_plain = seal_org_manifest_v2_with_nonce(
        &v2_signer,
        MANIFEST_ORG_ID,
        1,
        None,
        &golden_v2_manifest(),
        MANIFEST_NONCE,
    )
    .unwrap();
    std::fs::write(
        dir.join("org_manifest_v2_plain.hex"),
        format!("{}\n", hex::encode(&v2_plain)),
    )
    .unwrap();
    let v2_encrypted = seal_org_manifest_v2_with_nonce(
        &v2_signer,
        MANIFEST_ORG_ID,
        2,
        Some(&MANIFEST_READ_KEY),
        &golden_v2_manifest(),
        MANIFEST_NONCE,
    )
    .unwrap();
    std::fs::write(
        dir.join("org_manifest_v2_encrypted.hex"),
        format!("{}\n", hex::encode(&v2_encrypted)),
    )
    .unwrap();
}
