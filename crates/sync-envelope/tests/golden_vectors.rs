//! Checked-in golden vectors: a fixed snapshot, fixed keys, and fixed
//! nonces must always seal to these exact bytes, and these exact bytes must
//! always open back to the same snapshot. If a future change to this crate
//! alters the wire bytes for the same inputs, this test fails — that is
//! the point. A deliberate format change updates the frozen hex in
//! `vectors/` and explains why in the same commit.
//!
//! Protocol 6 moves every signature to hybrid Ed25519 + ML-DSA-65 and adds
//! mandatory `mldsa_public` / `recovery_mldsa_public` fields. Earlier
//! vectors (`device_head_v1/v2/v3`, `snapshot_v3`, `key_rotation_v3`,
//! `key_rotation_*_v4`, `key_rotation_*_v5`) remain checked in as refusal
//! tests so downgrade rejection stays pinned.

use serde_bytes::ByteBuf;
use serde_json::json;
use threestrands_sync_envelope::{
    decode_signed_head, decode_signed_key_rotation, encode_signed_head, encode_signed_key_rotation,
    is_valid_mldsa_public_key, is_valid_mlkem_public_key, mldsa_verifying_key_from_seed,
    mlkem_encapsulation_key_from_seed, open_snapshot, seal_snapshot_with_nonces, sign_device_head,
    sign_key_rotation, verify_device_head, verify_key_rotation, verify_rotation_anchor,
    verify_rotation_link, DeviceHead, DeviceId, EntityType, EnvelopeError, HybridSigningKey,
    KeyRotation, ObjectKind, OpenParams, ReplicaSnapshot, RosterEntry, RotationProof, SealParams,
    SequenceEntry, SigningKey, SnapshotField, SnapshotValue, LEGACY_PROTOCOL_MARKERS,
    PROTOCOL_MARKER, PROTOCOL_VERSION,
};

const SYNC_SPACE_ID: &[u8] = b"golden-vector-sync-space";
const KEY_EPOCH: u32 = 1;
const K_EPOCH: [u8; 32] = [
    0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0a, 0x0b, 0x0c, 0x0d, 0x0e, 0x0f,
    0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x1b, 0x1c, 0x1d, 0x1e, 0x1f,
];
const SIGNING_SEED: [u8; 32] = [
    0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x28, 0x29, 0x2a, 0x2b, 0x2c, 0x2d, 0x2e, 0x2f,
    0x30, 0x31, 0x32, 0x33, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x3b, 0x3c, 0x3d, 0x3e, 0x3f,
];
const SIGNING_MLDSA_SEED: [u8; 32] = [0x80; 32];
const CHUNK_NONCE: [u8; 24] = [
    0x40, 0x41, 0x42, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4a, 0x4b, 0x4c, 0x4d, 0x4e, 0x4f,
    0x50, 0x51, 0x52, 0x53, 0x54, 0x55, 0x56, 0x57,
];

const GOLDEN_SNAPSHOT_HEX: &str = include_str!("vectors/snapshot_v6.hex");
const GOLDEN_SNAPSHOT_CID: &str = include_str!("vectors/snapshot_v6.cid");
const GOLDEN_HEAD_HEX: &str = include_str!("vectors/device_head_v6.hex");
const V1_HEAD_HEX: &str = include_str!("vectors/device_head_v1.hex");
const V2_HEAD_HEX: &str = include_str!("vectors/device_head_v2.hex");
const V3_HEAD_HEX: &str = include_str!("vectors/device_head_v3.hex");
const GENESIS_ROTATION_HEX: &str = include_str!("vectors/key_rotation_genesis_v6.hex");
const SUCCESSOR_ROTATION_HEX: &str = include_str!("vectors/key_rotation_successor_v6.hex");
const V3_ROTATION_HEX: &str = include_str!("vectors/key_rotation_v3.hex");
const GENESIS_ROTATION_V4_HEX: &str = include_str!("vectors/key_rotation_genesis_v4.hex");
const SUCCESSOR_ROTATION_V4_HEX: &str = include_str!("vectors/key_rotation_successor_v4.hex");
const GENESIS_ROTATION_V5_HEX: &str = include_str!("vectors/key_rotation_genesis_v5.hex");
const SUCCESSOR_ROTATION_V5_HEX: &str = include_str!("vectors/key_rotation_successor_v5.hex");
const RECOVERY_SIGNING_SEED: [u8; 32] = [0x60; 32];
const RECOVERY_MLDSA_SEED: [u8; 32] = [0x61; 32];

const AUTHOR: [u8; 16] = [0x22; 16];
const PEER: [u8; 16] = [0x10; 16];

fn author_key() -> HybridSigningKey {
    HybridSigningKey::from_parts(SigningKey::from_bytes(&SIGNING_SEED), SIGNING_MLDSA_SEED)
}

fn recovery_key() -> HybridSigningKey {
    HybridSigningKey::from_parts(
        SigningKey::from_bytes(&RECOVERY_SIGNING_SEED),
        RECOVERY_MLDSA_SEED,
    )
}

fn golden_snapshot() -> ReplicaSnapshot {
    let value = |device: [u8; 16], counter: u64, json: serde_json::Value| SnapshotValue {
        device_id: DeviceId::from_bytes(device),
        counter,
        lamport: counter + 6,
        value: Some(json),
    };
    ReplicaSnapshot {
        protocol_version: PROTOCOL_VERSION,
        device_id: DeviceId::from_bytes(AUTHOR),
        state_sequence: 5,
        created_at_ms: 1_700_000_000_000,
        context: vec![
            SequenceEntry {
                device_id: DeviceId::from_bytes(PEER),
                sequence: 3,
            },
            SequenceEntry {
                device_id: DeviceId::from_bytes(AUTHOR),
                sequence: 12,
            },
        ],
        fields: vec![
            SnapshotField {
                entity_type: EntityType::Task,
                entity_id: "task-golden".to_string(),
                field: "settings".to_string(),
                values: vec![value(AUTHOR, 11, json!({"zebra": 3, "b": 2, "aa": 1}))],
            },
            SnapshotField {
                entity_type: EntityType::Task,
                entity_id: "task-golden".to_string(),
                field: "title".to_string(),
                values: vec![
                    value(PEER, 3, json!("Golden from peer")),
                    value(AUTHOR, 12, json!("Golden vector fixture")),
                ],
            },
        ],
    }
}

fn golden_head(state_cid: &str) -> DeviceHead {
    DeviceHead {
        sync_space_id: SYNC_SPACE_ID.to_vec(),
        device_id: DeviceId::from_bytes(AUTHOR),
        epoch: KEY_EPOCH,
        state_sequence: 5,
        state_cid: Some(state_cid.to_string()),
        published_at_ms: 1_700_000_500_000,
    }
}

fn valid_mlkem(seed_byte: u8) -> ByteBuf {
    let seed = [seed_byte; 64];
    let key = mlkem_encapsulation_key_from_seed(&seed);
    debug_assert!(is_valid_mlkem_public_key(&key));
    ByteBuf::from(key.to_vec())
}

fn valid_mldsa(seed_byte: u8) -> ByteBuf {
    let key = mldsa_verifying_key_from_seed(&[seed_byte; 32]);
    debug_assert!(is_valid_mldsa_public_key(&key));
    ByteBuf::from(key.to_vec())
}

fn golden_rotation(key_epoch: u32) -> KeyRotation {
    let signing_key = author_key();
    let recovery = recovery_key();
    let author_vk = signing_key.verifying_key();
    let recovery_vk = recovery.verifying_key();
    KeyRotation {
        key_epoch,
        initiator_device_id: DeviceId::from_bytes(AUTHOR),
        roster: vec![RosterEntry {
            device_id: DeviceId::from_bytes(AUTHOR),
            ed25519_public: ByteBuf::from(author_vk.ed25519().to_bytes().to_vec()),
            x25519_public: ByteBuf::from(vec![0x70; 32]),
            mlkem_public: valid_mlkem(0x70),
            mldsa_public: ByteBuf::from(author_vk.mldsa_bytes().to_vec()),
            status: "active".to_string(),
        }],
        sealed_stanzas: vec![ByteBuf::from(vec![0x71; 88]), ByteBuf::from(vec![0x72; 88])],
        recovery_ed25519_public: ByteBuf::from(recovery_vk.ed25519().to_bytes().to_vec()),
        recovery_x25519_public: ByteBuf::from(vec![0x73; 32]),
        recovery_mlkem_public: valid_mlkem(0x73),
        recovery_mldsa_public: valid_mldsa(0x73),
        created_at_ms: 1_700_000_600_000 + i64::from(key_epoch),
    }
}

fn golden_rotation_bytes(key_epoch: u32) -> Vec<u8> {
    let signing_key = author_key();
    let recovery = recovery_key();
    let proof = if key_epoch == 0 {
        RotationProof::Genesis {
            recovery_signing_key: &recovery,
        }
    } else {
        RotationProof::Successor {
            previous_k_epoch: &K_EPOCH,
        }
    };
    let signed = sign_key_rotation(&signing_key, golden_rotation(key_epoch), proof).unwrap();
    encode_signed_key_rotation(&signed).unwrap()
}

fn seal_params(signing_key: &HybridSigningKey) -> SealParams<'_> {
    SealParams {
        sync_space_id: SYNC_SPACE_ID,
        k_epoch: &K_EPOCH,
        key_epoch: KEY_EPOCH,
        object_kind: ObjectKind::Snapshot,
        signing_key,
    }
}

fn hex_decode(hex: &str) -> Vec<u8> {
    hex::decode(hex.trim()).expect("expected a hex fixture")
}

#[test]
fn seals_to_the_exact_frozen_bytes() {
    let signing_key = author_key();
    let sealed = seal_snapshot_with_nonces(golden_snapshot(), &seal_params(&signing_key), || {
        CHUNK_NONCE
    })
    .unwrap();
    assert_eq!(sealed.chunks.len(), 1);
    assert_eq!(hex::encode(&sealed.chunks[0]), GOLDEN_SNAPSHOT_HEX.trim());
    assert_eq!(sealed.head_cid().unwrap(), GOLDEN_SNAPSHOT_CID.trim());
}

#[test]
fn opens_the_frozen_bytes_back_to_the_golden_snapshot() {
    let verifying_key = author_key().verifying_key();
    let snapshot = open_snapshot(
        &[hex_decode(GOLDEN_SNAPSHOT_HEX)],
        &OpenParams {
            sync_space_id: SYNC_SPACE_ID,
            k_epoch: &K_EPOCH,
            key_epoch: KEY_EPOCH,
            verifying_key: &verifying_key,
        },
    )
    .unwrap();
    assert_eq!(snapshot, golden_snapshot());
    assert_eq!(
        snapshot.fields[0].values[0].value,
        Some(json!({"aa": 1, "b": 2, "zebra": 3}))
    );
}

#[test]
fn signed_head_encodes_to_the_frozen_bytes() {
    let signing_key = author_key();
    let signed = sign_device_head(&signing_key, golden_head(GOLDEN_SNAPSHOT_CID.trim())).unwrap();
    let bytes = encode_signed_head(&signed).unwrap();
    assert_eq!(hex::encode(&bytes), GOLDEN_HEAD_HEX.trim());
    let decoded = decode_signed_head(&bytes).unwrap();
    assert_eq!(decoded, signed);
    verify_device_head(&signing_key.verifying_key(), &decoded).unwrap();
}

#[test]
fn the_protocol_marker_names_protocol_6() {
    assert_eq!(PROTOCOL_MARKER, b"threestrands-sync protocol 6\n");
    assert_eq!(
        LEGACY_PROTOCOL_MARKERS,
        &[
            b"threestrands-sync protocol 5\n".as_slice(),
            b"threestrands-sync protocol 4\n".as_slice(),
            b"threestrands-sync protocol 3\n".as_slice(),
            b"threestrands-sync protocol 2\n".as_slice(),
        ]
    );
    assert!(!LEGACY_PROTOCOL_MARKERS.contains(&PROTOCOL_MARKER));
}

#[test]
fn key_rotations_encode_to_the_frozen_bytes_and_verify() {
    let signing_key = author_key();
    let recovery = recovery_key();

    let genesis = golden_rotation_bytes(0);
    assert_eq!(hex::encode(&genesis), GENESIS_ROTATION_HEX.trim());
    let decoded = decode_signed_key_rotation(&hex_decode(GENESIS_ROTATION_HEX)).unwrap();
    assert_eq!(encode_signed_key_rotation(&decoded).unwrap(), genesis);
    verify_key_rotation(&signing_key.verifying_key(), &decoded).unwrap();
    verify_rotation_anchor(&recovery.verifying_key(), &decoded).unwrap();

    let successor = golden_rotation_bytes(1);
    assert_eq!(hex::encode(&successor), SUCCESSOR_ROTATION_HEX.trim());
    let decoded = decode_signed_key_rotation(&hex_decode(SUCCESSOR_ROTATION_HEX)).unwrap();
    assert_eq!(encode_signed_key_rotation(&decoded).unwrap(), successor);
    verify_key_rotation(&signing_key.verifying_key(), &decoded).unwrap();
    verify_rotation_link(&K_EPOCH, &decoded).unwrap();
}

#[test]
fn earlier_protocol_rotations_are_refused_under_protocol_6() {
    for (label, hex) in [
        ("v3", V3_ROTATION_HEX),
        ("v4 genesis", GENESIS_ROTATION_V4_HEX),
        ("v4 successor", SUCCESSOR_ROTATION_V4_HEX),
        ("v5 genesis", GENESIS_ROTATION_V5_HEX),
        ("v5 successor", SUCCESSOR_ROTATION_V5_HEX),
    ] {
        assert_eq!(
            decode_signed_key_rotation(&hex_decode(hex)),
            Err(EnvelopeError::DecodingFailed),
            "protocol {label} rotation must not decode under protocol 6"
        );
    }

    // A protocol-6 rotation without proofs still decodes but proves nothing.
    let mut signed = decode_signed_key_rotation(&golden_rotation_bytes(0)).unwrap();
    signed.recovery_anchor = None;
    signed.epoch_link = None;
    let no_proof_bytes = encode_signed_key_rotation(&signed).unwrap();
    let decoded = decode_signed_key_rotation(&no_proof_bytes).unwrap();
    assert_eq!(
        encode_signed_key_rotation(&decoded).unwrap(),
        no_proof_bytes
    );
    verify_key_rotation(&author_key().verifying_key(), &decoded).unwrap();
    assert_eq!(
        verify_rotation_anchor(&recovery_key().verifying_key(), &decoded),
        Err(EnvelopeError::RotationProofMismatch)
    );
}

#[test]
fn earlier_protocol_versions_heads_are_refused() {
    for (label, hex) in [
        ("v1", V1_HEAD_HEX),
        ("v2", V2_HEAD_HEX),
        ("v3", V3_HEAD_HEX),
    ] {
        assert_eq!(
            decode_signed_head(&hex_decode(hex)).map(|_| ()),
            Err(EnvelopeError::DecodingFailed),
            "a {label} head must not decode under protocol 6"
        );
    }
}

#[test]
fn a_snapshot_of_an_earlier_protocol_version_is_never_sealed() {
    let signing_key = author_key();
    let mut snapshot = golden_snapshot();
    snapshot.protocol_version = 2;
    let result = seal_snapshot_with_nonces(snapshot, &seal_params(&signing_key), || CHUNK_NONCE);
    assert!(matches!(
        result,
        Err(EnvelopeError::UnsupportedProtocolVersion)
    ));
}

/// Regenerates the Protocol 6 golden vector files. Run deliberately, only for
/// an intentional format change:
/// `cargo test -p threestrands-sync-envelope --test golden_vectors -- --ignored regenerate`.
#[test]
#[ignore]
fn regenerate() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/vectors");
    let signing_key = author_key();
    let sealed = seal_snapshot_with_nonces(golden_snapshot(), &seal_params(&signing_key), || {
        CHUNK_NONCE
    })
    .unwrap();
    let cid = sealed.head_cid().unwrap();
    std::fs::write(
        dir.join("snapshot_v6.hex"),
        format!("{}\n", hex::encode(&sealed.chunks[0])),
    )
    .unwrap();
    std::fs::write(dir.join("snapshot_v6.cid"), format!("{cid}\n")).unwrap();
    let signed = sign_device_head(&signing_key, golden_head(&cid)).unwrap();
    std::fs::write(
        dir.join("device_head_v6.hex"),
        format!("{}\n", hex::encode(&encode_signed_head(&signed).unwrap())),
    )
    .unwrap();
    for (name, bytes) in [
        ("key_rotation_genesis_v6.hex", golden_rotation_bytes(0)),
        ("key_rotation_successor_v6.hex", golden_rotation_bytes(1)),
    ] {
        std::fs::write(dir.join(name), format!("{}\n", hex::encode(&bytes))).unwrap();
    }
}
