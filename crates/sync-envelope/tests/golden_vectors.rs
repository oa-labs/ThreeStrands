//! Checked-in golden vectors: a fixed snapshot, fixed keys, and fixed
//! nonces must always seal to these exact bytes, and these exact bytes must
//! always open back to the same snapshot. If a future change to this crate
//! alters the wire bytes for the same inputs, this test fails — that is
//! the point. A deliberate format change updates the frozen hex in
//! `vectors/` and explains why in the same commit.
//!
//! The `device_head_v1` and `device_head_v2` vectors are earlier protocol
//! versions' heads, which this crate no longer accepts (version 3 replaced
//! the event log with replica snapshots). They stay checked in so the
//! refusal itself is pinned.
//!
//! The key rotation vectors pin protocol 5's rotation shape: a genesis
//! rotation with its recovery anchor, a successor with its epoch link,
//! and the frozen protocol 3/4 rotations which are now refused (they lack
//! the mandatory ML-KEM fields and fail decoding). Snapshots and heads
//! did not change in protocol 5, so their v3 vectors stand.

use ed25519_dalek::SigningKey;
use serde_bytes::ByteBuf;
use serde_json::json;
use threestrands_sync_envelope::{
    decode_signed_head, decode_signed_key_rotation, encode_signed_head, encode_signed_key_rotation,
    is_valid_mlkem_public_key, mlkem_encapsulation_key_from_seed, open_snapshot,
    seal_snapshot_with_nonces, sign_device_head, sign_key_rotation, verify_device_head,
    verify_key_rotation, verify_rotation_anchor, verify_rotation_link, DeviceHead, DeviceId,
    EntityType, EnvelopeError, KeyRotation, ObjectKind, OpenParams, ReplicaSnapshot, RosterEntry,
    RotationProof, SealParams, SequenceEntry, SnapshotField, SnapshotValue, PROTOCOL_MARKER,
    PROTOCOL_VERSION,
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
const CHUNK_NONCE: [u8; 24] = [
    0x40, 0x41, 0x42, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49, 0x4a, 0x4b, 0x4c, 0x4d, 0x4e, 0x4f,
    0x50, 0x51, 0x52, 0x53, 0x54, 0x55, 0x56, 0x57,
];

const GOLDEN_SNAPSHOT_HEX: &str = include_str!("vectors/snapshot_v3.hex");
const GOLDEN_SNAPSHOT_CID: &str = include_str!("vectors/snapshot_v3.cid");
const GOLDEN_HEAD_HEX: &str = include_str!("vectors/device_head_v3.hex");
const V1_HEAD_HEX: &str = include_str!("vectors/device_head_v1.hex");
const V2_HEAD_HEX: &str = include_str!("vectors/device_head_v2.hex");
const GENESIS_ROTATION_HEX: &str = include_str!("vectors/key_rotation_genesis_v5.hex");
const SUCCESSOR_ROTATION_HEX: &str = include_str!("vectors/key_rotation_successor_v5.hex");
const V3_ROTATION_HEX: &str = include_str!("vectors/key_rotation_v3.hex");
const GENESIS_ROTATION_V4_HEX: &str = include_str!("vectors/key_rotation_genesis_v4.hex");
const SUCCESSOR_ROTATION_V4_HEX: &str = include_str!("vectors/key_rotation_successor_v4.hex");
const RECOVERY_SIGNING_SEED: [u8; 32] = [0x60; 32];

const AUTHOR: [u8; 16] = [0x22; 16];
const PEER: [u8; 16] = [0x10; 16];

/// Two fields, one of them in conflict, and a value that is a JSON object
/// with several keys. The object pins DAG-CBOR's map-key ordering: keys
/// sort by encoded length first and then bytewise, so `b` precedes `aa`
/// even though plain lexicographic order would reverse them.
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

/// A rotation with fixed contents. Its stanzas are fixed bytes standing in
/// for sealed boxes, which are randomized and so can't be frozen.
fn valid_mlkem(seed_byte: u8) -> ByteBuf {
    let seed = [seed_byte; 64];
    let key = mlkem_encapsulation_key_from_seed(&seed);
    debug_assert!(is_valid_mlkem_public_key(&key));
    ByteBuf::from(key.to_vec())
}

fn golden_rotation(key_epoch: u32) -> KeyRotation {
    let signing_key = SigningKey::from_bytes(&SIGNING_SEED);
    let recovery = SigningKey::from_bytes(&RECOVERY_SIGNING_SEED);
    KeyRotation {
        key_epoch,
        initiator_device_id: DeviceId::from_bytes(AUTHOR),
        roster: vec![RosterEntry {
            device_id: DeviceId::from_bytes(AUTHOR),
            ed25519_public: ByteBuf::from(signing_key.verifying_key().to_bytes().to_vec()),
            x25519_public: ByteBuf::from(vec![0x70; 32]),
            mlkem_public: valid_mlkem(0x70),
            status: "active".to_string(),
        }],
        sealed_stanzas: vec![ByteBuf::from(vec![0x71; 88]), ByteBuf::from(vec![0x72; 88])],
        recovery_ed25519_public: ByteBuf::from(recovery.verifying_key().to_bytes().to_vec()),
        recovery_x25519_public: ByteBuf::from(vec![0x73; 32]),
        recovery_mlkem_public: valid_mlkem(0x73),
        created_at_ms: 1_700_000_600_000 + i64::from(key_epoch),
    }
}

fn golden_rotation_bytes(key_epoch: u32) -> Vec<u8> {
    let signing_key = SigningKey::from_bytes(&SIGNING_SEED);
    let recovery = SigningKey::from_bytes(&RECOVERY_SIGNING_SEED);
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

/// A protocol-5 rotation with both proofs removed (the shape a protocol-3
/// rotation had before proofs existed, now including the mandatory ML-KEM
/// fields).
#[allow(dead_code)]
fn v3_rotation_bytes() -> Vec<u8> {
    let mut signed = decode_signed_key_rotation(&golden_rotation_bytes(0)).unwrap();
    signed.recovery_anchor = None;
    signed.epoch_link = None;
    encode_signed_key_rotation(&signed).unwrap()
}

fn seal_params(signing_key: &SigningKey) -> SealParams<'_> {
    SealParams {
        sync_space_id: SYNC_SPACE_ID,
        k_epoch: &K_EPOCH,
        key_epoch: KEY_EPOCH,
        object_kind: ObjectKind::Snapshot,
        signing_key,
    }
}

fn hex_decode(hex: &str) -> Vec<u8> {
    let hex = hex.trim();
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect()
}

fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn seals_to_the_exact_frozen_bytes() {
    let signing_key = SigningKey::from_bytes(&SIGNING_SEED);
    let sealed = seal_snapshot_with_nonces(golden_snapshot(), &seal_params(&signing_key), || {
        CHUNK_NONCE
    })
    .unwrap();
    assert_eq!(sealed.chunks.len(), 1);
    assert_eq!(hex_encode(&sealed.chunks[0]), GOLDEN_SNAPSHOT_HEX.trim());
    assert_eq!(sealed.head_cid().unwrap(), GOLDEN_SNAPSHOT_CID.trim());
}

#[test]
fn opens_the_frozen_bytes_back_to_the_golden_snapshot() {
    let signing_key = SigningKey::from_bytes(&SIGNING_SEED);
    let verifying_key = signing_key.verifying_key();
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

/// The golden signed device head: the public, unencrypted discovery
/// object every transport publishes and resolves. Its frozen bytes pin the
/// canonical DAG-CBOR encoding of the head structure itself, which is the
/// byte string a cross-implementation decoder must accept.
#[test]
fn signed_head_encodes_to_the_frozen_bytes() {
    let signing_key = SigningKey::from_bytes(&SIGNING_SEED);
    let signed = sign_device_head(&signing_key, golden_head(GOLDEN_SNAPSHOT_CID.trim())).unwrap();
    let bytes = encode_signed_head(&signed).unwrap();
    assert_eq!(hex_encode(&bytes), GOLDEN_HEAD_HEX.trim());
    let decoded = decode_signed_head(&bytes).unwrap();
    assert_eq!(decoded, signed);
    verify_device_head(&signing_key.verifying_key(), &decoded).unwrap();
}

#[test]
fn the_protocol_marker_names_protocol_5() {
    assert_eq!(PROTOCOL_MARKER, b"threestrands-sync protocol 5\n");
}

#[test]
fn key_rotations_encode_to_the_frozen_bytes_and_verify() {
    let signing_key = SigningKey::from_bytes(&SIGNING_SEED);
    let recovery = SigningKey::from_bytes(&RECOVERY_SIGNING_SEED);

    let genesis = golden_rotation_bytes(0);
    assert_eq!(hex_encode(&genesis), GENESIS_ROTATION_HEX.trim());
    let decoded = decode_signed_key_rotation(&hex_decode(GENESIS_ROTATION_HEX)).unwrap();
    assert_eq!(encode_signed_key_rotation(&decoded).unwrap(), genesis);
    verify_key_rotation(&signing_key.verifying_key(), &decoded).unwrap();
    verify_rotation_anchor(&recovery.verifying_key(), &decoded).unwrap();

    let successor = golden_rotation_bytes(1);
    assert_eq!(hex_encode(&successor), SUCCESSOR_ROTATION_HEX.trim());
    let decoded = decode_signed_key_rotation(&hex_decode(SUCCESSOR_ROTATION_HEX)).unwrap();
    assert_eq!(encode_signed_key_rotation(&decoded).unwrap(), successor);
    verify_key_rotation(&signing_key.verifying_key(), &decoded).unwrap();
    verify_rotation_link(&K_EPOCH, &decoded).unwrap();
}

#[test]
fn a_protocol_3_rotation_is_refused_under_protocol_5() {
    // Protocol-5 rotations require the ML-KEM fields, so a protocol-3
    // rotation (without them) fails decoding entirely. The frozen V3
    // bytes are kept as a refusal test.
    let bytes = hex_decode(V3_ROTATION_HEX);
    assert_eq!(
        decode_signed_key_rotation(&bytes),
        Err(EnvelopeError::DecodingFailed),
        "a protocol-3 rotation must not decode under protocol 5"
    );
    // A protocol-4 rotation also lacks the ML-KEM fields and is refused.
    let v4_genesis = hex_decode(GENESIS_ROTATION_V4_HEX);
    assert_eq!(
        decode_signed_key_rotation(&v4_genesis),
        Err(EnvelopeError::DecodingFailed),
        "a protocol-4 genesis rotation must not decode under protocol 5"
    );
    let v4_successor = hex_decode(SUCCESSOR_ROTATION_V4_HEX);
    assert_eq!(
        decode_signed_key_rotation(&v4_successor),
        Err(EnvelopeError::DecodingFailed),
        "a protocol-4 successor rotation must not decode under protocol 5"
    );
    // A protocol-5 rotation without proofs still decodes but proves nothing.
    let mut signed = decode_signed_key_rotation(&golden_rotation_bytes(0)).unwrap();
    signed.recovery_anchor = None;
    signed.epoch_link = None;
    let no_proof_bytes = encode_signed_key_rotation(&signed).unwrap();
    let decoded = decode_signed_key_rotation(&no_proof_bytes).unwrap();
    assert_eq!(
        encode_signed_key_rotation(&decoded).unwrap(),
        no_proof_bytes
    );
    let signing_key = SigningKey::from_bytes(&SIGNING_SEED);
    verify_key_rotation(&signing_key.verifying_key(), &decoded).unwrap();
    let recovery = SigningKey::from_bytes(&RECOVERY_SIGNING_SEED);
    assert_eq!(
        verify_rotation_anchor(&recovery.verifying_key(), &decoded),
        Err(EnvelopeError::RotationProofMismatch)
    );
}

#[test]
fn earlier_protocol_versions_heads_are_refused() {
    use threestrands_sync_envelope::EnvelopeError;
    assert_eq!(
        decode_signed_head(&hex_decode(V1_HEAD_HEX)).map(|_| ()),
        Err(EnvelopeError::DecodingFailed),
        "a v1 head must not decode"
    );
    assert_eq!(
        decode_signed_head(&hex_decode(V2_HEAD_HEX)).map(|_| ()),
        Err(EnvelopeError::DecodingFailed),
        "a v2 head must not decode"
    );
}

#[test]
fn a_snapshot_of_an_earlier_protocol_version_is_never_sealed() {
    let signing_key = SigningKey::from_bytes(&SIGNING_SEED);
    let mut snapshot = golden_snapshot();
    snapshot.protocol_version = 2;
    let result = seal_snapshot_with_nonces(snapshot, &seal_params(&signing_key), || CHUNK_NONCE);
    assert!(matches!(
        result,
        Err(threestrands_sync_envelope::EnvelopeError::UnsupportedProtocolVersion)
    ));
}

/// Regenerates the current format's snapshot, head, and protocol-5 rotation
/// files. Run deliberately, only for an intentional format change:
/// `cargo test -p threestrands-sync-envelope --test golden_vectors -- --ignored regenerate`.
///
/// Historical vectors (`device_head_v1`, `device_head_v2`, `key_rotation_v3`,
/// `key_rotation_genesis_v4`, `key_rotation_successor_v4`) are frozen and
/// deliberately not written here, so a format change can never silently
/// rewrite them.
#[test]
#[ignore]
fn regenerate() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/vectors");
    let signing_key = SigningKey::from_bytes(&SIGNING_SEED);
    let sealed = seal_snapshot_with_nonces(golden_snapshot(), &seal_params(&signing_key), || {
        CHUNK_NONCE
    })
    .unwrap();
    let cid = sealed.head_cid().unwrap();
    std::fs::write(
        dir.join("snapshot_v3.hex"),
        format!("{}\n", hex_encode(&sealed.chunks[0])),
    )
    .unwrap();
    std::fs::write(dir.join("snapshot_v3.cid"), format!("{cid}\n")).unwrap();
    let signed = sign_device_head(&signing_key, golden_head(&cid)).unwrap();
    std::fs::write(
        dir.join("device_head_v3.hex"),
        format!("{}\n", hex_encode(&encode_signed_head(&signed).unwrap())),
    )
    .unwrap();
    for (name, bytes) in [
        ("key_rotation_genesis_v5.hex", golden_rotation_bytes(0)),
        ("key_rotation_successor_v5.hex", golden_rotation_bytes(1)),
    ] {
        std::fs::write(dir.join(name), format!("{}\n", hex_encode(&bytes))).unwrap();
    }
}
