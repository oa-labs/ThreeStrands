//! `sync-envelope`: a pure byte-format crate for ThreeStrands replicated
//! sync. It has no network or provider concepts. Given key material and an
//! object (a [`ReplicaSnapshot`], above all), it produces exact, content-addressable, chunked,
//! compressed, padded, authenticated-encrypted bytes; given those bytes and
//! key material, it reverses the process and verifies every authenticator
//! along the way.
//!
//! Wire layout of one chunk:
//!
//! ```text
//! header(20) || nonce(24) || ciphertext_and_tag
//! ```
//!
//! See [`header`] for the header layout and associated data, and [`chunk`]
//! for the compressed/padded/hashed plaintext layout inside the ciphertext.

mod attachment;
mod chunk;
mod cid;
mod crypto;
mod device_head;
mod dsa;
mod enrollment;
mod error;
pub mod header;
mod ids;
mod join_code;
mod kem;
pub mod limits;
mod org_code;
mod org_manifest;
mod recovery;
mod snapshot;
mod vector;

use std::collections::BTreeMap;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

pub use attachment::{
    message_id_for_attachment_part, open_attachment_part, seal_attachment_part, AttachmentPart,
};
pub use cid::compute_cid;
pub use crypto::{
    os_rng, seal_to_recipient, sign_hybrid_bytes, sign_hybrid_object, try_open_sealed_box,
    verify_hybrid_bytes, verify_hybrid_object,
};
pub use device_head::{
    decode_signed_head, encode_signed_head, sign_device_head, verify_device_head, DeviceHead,
    SignedDeviceHead,
};
pub use dsa::{
    generate_mldsa_seed, is_valid_mldsa_public_key, mldsa_verifying_key_from_seed, HybridSignature,
    HybridSigningKey, HybridVerifyingKey,
};
pub use ed25519_dalek::{SigningKey, VerifyingKey};
pub use enrollment::{
    decode_signed_enrollment_grant, decode_signed_enrollment_rejection,
    decode_signed_enrollment_request, decode_signed_key_rotation, encode_signed_enrollment_grant,
    encode_signed_enrollment_rejection, encode_signed_enrollment_request,
    encode_signed_key_rotation, enrollment_fingerprint, sign_enrollment_grant,
    sign_enrollment_rejection, sign_enrollment_request, sign_key_rotation, verify_enrollment_grant,
    verify_enrollment_rejection, verify_enrollment_request, verify_key_rotation,
    verify_rotation_anchor, verify_rotation_link, EnrollmentGrant, EnrollmentRejection,
    EnrollmentRequest, KeyRotation, RosterEntry, RotationProof, SealedEpochKey,
    SignedEnrollmentGrant, SignedEnrollmentRejection, SignedEnrollmentRequest, SignedKeyRotation,
};
pub use error::EnvelopeError;
pub use header::{CipherSuite, ObjectKind};
pub use ids::{DeviceId, RequestId, Signature};
pub use join_code::{
    decode_join_code, decode_signed_invitation, decode_signed_invitation_redemption,
    encode_join_code, encode_signed_invitation, encode_signed_invitation_redemption,
    generate_invite_secret, invite_ed25519_signing_key, invite_hybrid_signing_key,
    invite_mldsa_seed, invite_mlkem_seed, invite_x25519_secret, sign_invitation,
    sign_invitation_redemption, verify_invitation, verify_invitation_redemption, Invitation,
    InvitationRedemption, JoinCode, JoinCodeError, JoinConnector, SignedInvitation,
    SignedInvitationRedemption, INVITE_SECRET_LEN, JOIN_CODE_PREFIX, JOIN_CODE_VERSION,
};
pub use kem::{
    generate_mlkem_seed, is_valid_mlkem_public_key, mlkem_encapsulation_key_from_seed, KemRecipient,
};
pub use org_code::{
    decode_org_code, encode_org_code, generate_org_id, org_mldsa_verify_key_hash, OrgChannel,
    OrgCodeError, OrgGoogleOAuth, OrgJoinCode, OrgSource, ORG_CODE_PREFIX, ORG_CODE_PREFIX_V2,
    ORG_CODE_VERSION, ORG_CODE_VERSION_V2, ORG_ID_LEN, ORG_READ_KEY_LEN, ORG_VERIFY_KEY_LEN,
};
pub use org_manifest::{
    derive_manifest_aead_key, manifest_aead_aad, open_org_manifest, open_org_manifest_v2,
    seal_org_manifest, seal_org_manifest_v2, OpenedOrgManifest, OrgManifest, OrgManifestEnvelope,
    OrgManifestEnvelopeV2, OrgManifestError, ORG_MANIFEST_VERSION, ORG_MANIFEST_VERSION_V2,
};
#[cfg(any(test, feature = "test-support"))]
pub use org_manifest::{seal_org_manifest_v2_with_nonce, seal_org_manifest_with_nonce};
pub use recovery::{
    check_recovery_phrase, generate_recovery_seed, recovery_ed25519_signing_key,
    recovery_hybrid_signing_key, recovery_mldsa_seed, recovery_mlkem_seed,
    recovery_phrase_from_seed, recovery_seed_from_phrase, recovery_x25519_secret,
    RecoveryPhraseCheck, RECOVERY_PHRASE_WORDS, RECOVERY_SEED_LEN,
};
#[cfg(any(test, feature = "test-support"))]
pub use snapshot::seal_snapshot_with_nonces;
pub use snapshot::{
    message_id_for_snapshot, open_snapshot, seal_snapshot, validate_snapshot, ReplicaSnapshot,
    SnapshotField, SnapshotValue, PROTOCOL_VERSION,
};
pub use threestrands_sync_protocol::EntityType;
pub use vector::{validate_sequence_vector, SequenceEntry};
pub use x25519_dalek::{PublicKey as X25519PublicKey, StaticSecret as X25519StaticSecret};

use header::{build_aad, EnvelopeHeader, HEADER_LEN, MESSAGE_ID_LEN, NONCE_LEN, TAG_LEN};

/// The exact bytes of the protocol marker: an ordinary content-addressed
/// object every protocol-version-6 group stores on each of its connectors.
/// Its presence is how a device tells a group it can join from one created
/// by an earlier, incompatible build — the key rotation objects every
/// version publishes look alike.
///
/// Protocol 6 adds hybrid Ed25519 + ML-DSA-65 signatures across sealed
/// objects, device heads, enrollment objects, key rotations, and join codes.
/// Earlier protocol groups carry neither, so they can never be trusted or
/// joined by a Protocol 6 device.
pub const PROTOCOL_MARKER: &[u8] = b"threestrands-sync protocol 6\n";

/// The CID of [`PROTOCOL_MARKER`].
pub fn protocol_marker_cid() -> String {
    compute_cid(PROTOCOL_MARKER)
}

/// Protocol markers written by earlier, incompatible sync protocols
/// (Protocols 2–5), newest first. Space inspection probes these directly
/// so a connector populated by an older protocol is recognized in O(1)
/// requests without downloading every object in the bucket.
pub const LEGACY_PROTOCOL_MARKERS: &[&[u8]] = &[
    b"threestrands-sync protocol 5\n",
    b"threestrands-sync protocol 4\n",
    b"threestrands-sync protocol 3\n",
    b"threestrands-sync protocol 2\n",
];

/// What every sealed object's plaintext body is: the canonical body and
/// its author's signature over `domain || message_id || canonical(body)`,
/// where the domain names the object kind.
#[derive(Serialize, Deserialize)]
struct SignedObject<T> {
    body: T,
    signature: HybridSignature,
}

/// The signature domain for one kind of sealed object. Distinct per kind,
/// so a signed snapshot can never verify as a signed control object, or the reverse,
/// even though both travel in the same envelope format.
fn object_signature_domain(kind: ObjectKind) -> &'static [u8] {
    match kind {
        ObjectKind::Operations => b"threestrands/sync-envelope/object-signature/v3/operations",
        ObjectKind::Snapshot => b"threestrands/sync-envelope/object-signature/v3/snapshot",
        ObjectKind::Enrollment => b"threestrands/sync-envelope/object-signature/v3/enrollment",
        ObjectKind::KeyRotation => b"threestrands/sync-envelope/object-signature/v3/key-rotation",
        ObjectKind::AttachmentPart => {
            b"threestrands/sync-envelope/object-signature/v3/attachment-part"
        }
    }
}

/// Key material and framing needed to seal one object. Deliberately does not
/// know how `k_epoch` or `signing_key` are stored, sealed to other devices,
/// or rotated; that is the key hierarchy's responsibility.
pub struct SealParams<'a> {
    pub sync_space_id: &'a [u8],
    pub k_epoch: &'a [u8; 32],
    pub key_epoch: u32,
    pub object_kind: ObjectKind,
    pub signing_key: &'a HybridSigningKey,
}

/// Key material and framing needed to open a previously sealed message.
pub struct OpenParams<'a> {
    pub sync_space_id: &'a [u8],
    pub k_epoch: &'a [u8; 32],
    pub key_epoch: u32,
    pub verifying_key: &'a HybridVerifyingKey,
}

/// The result of sealing one object: its stable message id and the exact
/// wire bytes of every chunk, in order.
pub struct SealedMessage {
    pub message_id: [u8; MESSAGE_ID_LEN],
    pub chunks: Vec<Vec<u8>>,
}

impl SealedMessage {
    /// The CIDv1 of every chunk's exact wire bytes, in chunk order.
    pub fn chunk_cids(&self) -> Vec<String> {
        self.chunks.iter().map(|bytes| compute_cid(bytes)).collect()
    }

    /// The first chunk's CID: a stable name for the whole message,
    /// regardless of how many chunks follow.
    pub fn head_cid(&self) -> Option<String> {
        self.chunks.first().map(|bytes| compute_cid(bytes))
    }
}

/// Signs `body` and seals it as one chunked, encrypted object of
/// `params.object_kind`, drawing chunk nonces from `next_nonce` in order.
/// Returns the signature (so a caller can keep a signed in-memory copy)
/// and the wire bytes. `message_id` must be derived from the object's own
/// identity so resealing after a crash reproduces the same header.
pub(crate) fn seal_object_with_nonces<T, F>(
    body: &T,
    message_id: [u8; MESSAGE_ID_LEN],
    params: &SealParams,
    mut next_nonce: F,
) -> Result<(HybridSignature, SealedMessage), EnvelopeError>
where
    T: Serialize,
    F: FnMut() -> [u8; NONCE_LEN],
{
    let unsigned_body = canonical_dag_cbor(body)?;
    let signature = crypto::sign_hybrid_object(
        params.signing_key,
        object_signature_domain(params.object_kind),
        &message_id,
        &unsigned_body,
    );
    let canonical_body = canonical_dag_cbor(&SignedObject {
        body,
        signature: signature.clone(),
    })?;
    let full_plaintext = chunk::build_full_plaintext(&canonical_body)?;
    let chunk_plaintexts = chunk::split_into_chunks(&full_plaintext)?;
    let chunk_count = chunk_plaintexts.len();
    if chunk_count > u16::MAX as usize {
        return Err(EnvelopeError::TooManyChunks);
    }

    let aead_key =
        crypto::derive_epoch_aead_key(params.k_epoch, params.sync_space_id, params.key_epoch);

    let mut chunks = Vec::with_capacity(chunk_count);
    for (index, plaintext) in chunk_plaintexts.into_iter().enumerate() {
        let header = EnvelopeHeader {
            object_kind: params.object_kind,
            cipher_suite: CipherSuite::XChaCha20Poly1305Hkdf,
            key_epoch: params.key_epoch,
            chunk_index: index as u16,
            chunk_count: chunk_count as u16,
            message_id,
        };
        let header_bytes = header.encode();
        let aad = build_aad(&header_bytes, params.sync_space_id);
        let nonce = next_nonce();
        let ciphertext = crypto::aead_encrypt(&aead_key, &nonce, &aad, &plaintext);

        let mut wire = Vec::with_capacity(HEADER_LEN + NONCE_LEN + ciphertext.len());
        wire.extend_from_slice(&header_bytes);
        wire.extend_from_slice(&nonce);
        wire.extend_from_slice(&ciphertext);
        chunks.push(wire);
    }

    Ok((signature, SealedMessage { message_id, chunks }))
}

/// Signs `body` and seals it as one chunked, encrypted object of
/// `params.object_kind`, drawing chunk nonces from `next_nonce` in order.
/// Test-support only: callers must never supply fixed or predictable nonces
/// under shared epoch keys in production.
#[cfg(any(test, feature = "test-support"))]
pub fn seal_object<T, F>(
    body: &T,
    message_id: [u8; MESSAGE_ID_LEN],
    params: &SealParams,
    next_nonce: F,
) -> Result<(HybridSignature, SealedMessage), EnvelopeError>
where
    T: Serialize,
    F: FnMut() -> [u8; NONCE_LEN],
{
    seal_object_with_nonces(body, message_id, params, next_nonce)
}

/// The key epoch a sealed chunk claims in its header, so a caller holding
/// several epochs' keys can pick the one to pass to [`open_snapshot`]. The
/// header is authenticated only once the chunk is opened with that key; a
/// forged epoch here can only select a key that then fails to open it.
pub fn message_key_epoch(chunk: &[u8]) -> Result<u32, EnvelopeError> {
    let header_bytes: [u8; HEADER_LEN] = chunk
        .get(0..HEADER_LEN)
        .ok_or(EnvelopeError::Truncated)?
        .try_into()
        .expect("slice is exactly HEADER_LEN bytes");
    Ok(EnvelopeHeader::decode(&header_bytes)?.key_epoch)
}

/// Opens a complete set of chunks (in any order) for one object of
/// `expected_kind`, verifying every header field, the AEAD tag of every
/// chunk, the reassembled message's hash, and the author's signature under
/// that kind's domain. Returns the body, its signature, and the message id.
///
/// An incomplete, duplicated, cross-message, or wrong-kind chunk set is
/// rejected before any bytes are exposed to the caller; there is no partial
/// or "best effort" result. Callers still validate the body's own contract.
pub fn open_object<T>(
    chunks: &[Vec<u8>],
    params: &OpenParams,
    expected_kind: ObjectKind,
) -> Result<(T, HybridSignature, [u8; MESSAGE_ID_LEN]), EnvelopeError>
where
    T: Serialize + DeserializeOwned,
{
    if chunks.is_empty() {
        return Err(EnvelopeError::IncompleteMessage);
    }
    if chunks.len() > limits::MAX_CHUNKS_PER_MESSAGE {
        return Err(EnvelopeError::TooManyChunks);
    }

    let aead_key =
        crypto::derive_epoch_aead_key(params.k_epoch, params.sync_space_id, params.key_epoch);

    let mut seen_message_id: Option<[u8; MESSAGE_ID_LEN]> = None;
    let mut seen_chunk_count: Option<u16> = None;
    let mut expected_hash: Option<[u8; chunk::MESSAGE_HASH_LEN]> = None;
    let mut total_payload_bytes: usize = 0;
    let mut payloads_by_index: BTreeMap<u16, Vec<u8>> = BTreeMap::new();

    for raw in chunks {
        if raw.len() < HEADER_LEN + NONCE_LEN + TAG_LEN {
            return Err(EnvelopeError::Truncated);
        }
        if raw.len() > limits::MAX_CHUNK_WIRE_BYTES {
            return Err(EnvelopeError::ChunkTooLarge);
        }
        let header_bytes: [u8; HEADER_LEN] = raw[0..HEADER_LEN].try_into().unwrap();
        let header = EnvelopeHeader::decode(&header_bytes)?;
        if header.chunk_count as usize > limits::MAX_CHUNKS_PER_MESSAGE {
            return Err(EnvelopeError::TooManyChunks);
        }

        if header.key_epoch != params.key_epoch {
            return Err(EnvelopeError::DecryptionFailed);
        }
        if header.object_kind != expected_kind {
            return Err(EnvelopeError::UnexpectedObjectKind);
        }
        match seen_message_id {
            None => seen_message_id = Some(header.message_id),
            Some(id) if id == header.message_id => {}
            Some(_) => return Err(EnvelopeError::CrossMessageChunk),
        }
        match seen_chunk_count {
            None => seen_chunk_count = Some(header.chunk_count),
            Some(count) if count == header.chunk_count => {}
            Some(_) => return Err(EnvelopeError::IncompleteMessage),
        }
        if chunks.len() != header.chunk_count as usize {
            return Err(EnvelopeError::IncompleteMessage);
        }
        if payloads_by_index.contains_key(&header.chunk_index) {
            return Err(EnvelopeError::IncompleteMessage);
        }

        let nonce: [u8; NONCE_LEN] = raw[HEADER_LEN..HEADER_LEN + NONCE_LEN].try_into().unwrap();
        let ciphertext = &raw[HEADER_LEN + NONCE_LEN..];
        let aad = build_aad(&header_bytes, params.sync_space_id);
        let plaintext = crypto::aead_decrypt(&aead_key, &nonce, &aad, ciphertext)?;
        let (hash, payload) = chunk::parse_chunk_plaintext(&plaintext)?;
        match expected_hash {
            None => expected_hash = Some(hash),
            Some(existing) if existing == hash => {}
            Some(_) => return Err(EnvelopeError::CrossMessageChunk),
        }
        total_payload_bytes = total_payload_bytes
            .checked_add(payload.len())
            .filter(|&total| total <= limits::MAX_REASSEMBLED_BYTES)
            .ok_or(EnvelopeError::ReassembledTooLarge)?;
        payloads_by_index.insert(header.chunk_index, payload.to_vec());
    }

    let chunk_count = seen_chunk_count.ok_or(EnvelopeError::IncompleteMessage)?;
    let expected_hash = expected_hash.ok_or(EnvelopeError::IncompleteMessage)?;
    if payloads_by_index.len() != chunk_count as usize {
        return Err(EnvelopeError::IncompleteMessage);
    }
    let mut full_plaintext = Vec::with_capacity(total_payload_bytes);
    for index in 0..chunk_count {
        let payload = payloads_by_index
            .remove(&index)
            .expect("length equality checked above guarantees every index is present");
        full_plaintext.extend_from_slice(&payload);
    }
    chunk::verify_reassembled_hash(&full_plaintext, &expected_hash)?;
    let canonical_body = chunk::parse_full_plaintext(&full_plaintext)?;
    let signed: SignedObject<T> = decode_canonical_dag_cbor(&canonical_body)?;

    let message_id = seen_message_id.expect("set for every non-empty chunk list");
    let unsigned_body = canonical_dag_cbor(&signed.body)?;
    crypto::verify_hybrid_object(
        params.verifying_key,
        object_signature_domain(expected_kind),
        &message_id,
        &unsigned_body,
        &signed.signature,
    )?;

    Ok((signed.body, signed.signature, message_id))
}

fn canonical_dag_cbor<T: Serialize>(value: &T) -> Result<Vec<u8>, EnvelopeError> {
    // DAG-CBOR is IPLD's canonical CBOR profile: RFC 8949 core
    // deterministic encoding plus a specified map-key sort order, enforced
    // by both the encoder and the strict decoder. It is the basis for every
    // signature and golden vector in this crate, so canonicality is a
    // property of the codec rather than of input construction order.
    serde_ipld_dagcbor::to_vec(value).map_err(|_| EnvelopeError::EncodingFailed)
}

fn decode_canonical_dag_cbor<T: for<'de> Deserialize<'de>>(
    bytes: &[u8],
) -> Result<T, EnvelopeError> {
    serde_ipld_dagcbor::from_slice(bytes).map_err(|_| EnvelopeError::DecodingFailed)
}

/// Fails closed unless `cid` is a parseable CIDv1 string. CID-referencing
/// wire fields stay `String` in the Rust API because callers and storage
/// address objects by their textual CID, but the format itself never
/// accepts arbitrary text in a link position.
fn validate_cid_reference(cid: &str) -> Result<(), EnvelopeError> {
    // `::cid` is the external cid crate; a plain `cid::` path would resolve
    // to this crate's own `cid` module.
    let parsed = ::cid::Cid::try_from(cid).map_err(|_| EnvelopeError::InvalidCidReference)?;
    if parsed.version() != ::cid::Version::V1 {
        return Err(EnvelopeError::InvalidCidReference);
    }
    Ok(())
}

#[cfg(test)]
mod canonicality_tests {
    //! Proofs that canonicality is a property of the DAG-CBOR codec itself,
    //! not of how inputs happen to be constructed. These guard the
    //! signature-stability contract: if the codec ever stops sorting map
    //! keys, or starts accepting unsorted input bytes, one of these fails
    //! before any golden vector or signed structure can drift silently.

    use super::*;

    use serde::ser::{Serialize, SerializeMap, Serializer};

    /// Serializes as a map emitting keys deliberately out of DAG-CBOR
    /// order (and out of lexicographic order).
    struct UnsortedEmit {
        keys: Vec<(&'static str, u64)>,
    }

    impl Serialize for UnsortedEmit {
        fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
        where
            S: Serializer,
        {
            let mut map = serializer.serialize_map(Some(self.keys.len()))?;
            for (key, value) in &self.keys {
                map.serialize_entry(key, value)?;
            }
            map.end()
        }
    }

    /// A Deserialize that records the order keys actually appear in on the
    /// wire, by consuming the map entry by entry.
    struct KeyOrder(Vec<String>);

    impl<'de> serde::Deserialize<'de> for KeyOrder {
        fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
        where
            D: serde::Deserializer<'de>,
        {
            struct Visitor;
            impl<'de> serde::de::Visitor<'de> for Visitor {
                type Value = KeyOrder;

                fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                    write!(f, "a map")
                }

                fn visit_map<A>(self, mut access: A) -> Result<Self::Value, A::Error>
                where
                    A: serde::de::MapAccess<'de>,
                {
                    let mut keys = Vec::new();
                    while let Some((key, _value)) =
                        access.next_entry::<String, serde_json::Value>()?
                    {
                        keys.push(key);
                    }
                    Ok(KeyOrder(keys))
                }
            }
            deserializer.deserialize_map(Visitor)
        }
    }

    #[test]
    fn the_encoder_sorts_map_keys_regardless_of_emit_order() {
        // Emission order: zebra (5 bytes), a (1 byte), mmmm (4 bytes).
        // DAG-CBOR order is length-first then bytewise: a, mmmm, zebra.
        // Plain lexicographic order would instead be a, mmmm, zebra here,
        // so pick a pair where the two rules disagree to prove which one
        // the codec implements: b (1) sorts before aa (2) by length, but
        // after it lexicographically.
        let emitted = UnsortedEmit {
            keys: vec![("zebra", 1), ("b", 2), ("aa", 3), ("mmmm", 4)],
        };
        let bytes = canonical_dag_cbor(&emitted).unwrap();
        let order = decode_canonical_dag_cbor::<KeyOrder>(&bytes).unwrap();
        assert_eq!(order.0, vec!["b", "aa", "mmmm", "zebra"]);

        // Re-encoding the decoded value must be byte-identical: the
        // canonical form is a fixed point.
        let value: serde_json::Value = decode_canonical_dag_cbor(&bytes).unwrap();
        assert_eq!(canonical_dag_cbor(&value).unwrap(), bytes);
    }

    #[test]
    fn the_decoder_rejects_unsorted_map_bytes() {
        // Hand-built CBOR: map(2) { "zz": 1, "a": 2 }. Valid CBOR, but not
        // canonical DAG-CBOR because "a" must precede "zz". Bytes produced
        // by a non-canonical encoder (such as an older ciborium build of
        // this crate) fail closed instead of decoding.
        let unsorted = [0xa2, 0x62, b'z', b'z', 0x01, 0x61, b'a', 0x02];
        let result: Result<serde_json::Value, _> = decode_canonical_dag_cbor(&unsorted);
        assert!(matches!(result, Err(EnvelopeError::DecodingFailed)));
    }

    #[test]
    fn cid_reference_validation_rejects_non_cid_strings() {
        assert!(validate_cid_reference(
            "bafkreihyp2mdkcvn2et4tbcjqsirtmpevqgemx5ab2ac5oioyzmfkwlhlu"
        )
        .is_ok());
        assert!(matches!(
            validate_cid_reference("not-a-cid"),
            Err(EnvelopeError::InvalidCidReference)
        ));
    }

    #[test]
    fn open_object_rejects_decrypted_payloads_exceeding_max_reassembled_bytes() {
        let signing_key = HybridSigningKey::generate();
        let verifying_key = signing_key.verifying_key();
        let sync_space_id = b"space";
        let k_epoch = [0x42u8; 32];
        let key_epoch = 1;
        let aead_key = crypto::derive_epoch_aead_key(&k_epoch, sync_space_id, key_epoch);
        let payload_len = limits::MAX_CHUNK_PLAINTEXT_BYTES - chunk::MESSAGE_HASH_LEN - 4;
        let chunk_count = limits::MAX_REASSEMBLED_BYTES / payload_len + 1;
        assert!(chunk_count <= limits::MAX_CHUNKS_PER_MESSAGE);

        let message_hash = [0x99u8; chunk::MESSAGE_HASH_LEN];
        let mut plaintext = Vec::with_capacity(limits::MAX_CHUNK_PLAINTEXT_BYTES);
        plaintext.extend_from_slice(&message_hash);
        plaintext.extend_from_slice(&(payload_len as u32).to_be_bytes());
        plaintext.resize(limits::MAX_CHUNK_PLAINTEXT_BYTES, 0);

        let mut chunks = Vec::with_capacity(chunk_count);
        for index in 0..chunk_count {
            let header = EnvelopeHeader {
                object_kind: ObjectKind::Snapshot,
                cipher_suite: CipherSuite::XChaCha20Poly1305Hkdf,
                key_epoch,
                chunk_index: index as u16,
                chunk_count: chunk_count as u16,
                message_id: [0x11u8; MESSAGE_ID_LEN],
            };
            let header_bytes = header.encode();
            let aad = build_aad(&header_bytes, sync_space_id);
            let nonce = [index as u8; NONCE_LEN];
            let ciphertext = crypto::aead_encrypt(&aead_key, &nonce, &aad, &plaintext);
            let mut wire = Vec::with_capacity(HEADER_LEN + NONCE_LEN + ciphertext.len());
            wire.extend_from_slice(&header_bytes);
            wire.extend_from_slice(&nonce);
            wire.extend_from_slice(&ciphertext);
            assert!(wire.len() <= limits::MAX_CHUNK_WIRE_BYTES);
            chunks.push(wire);
        }

        let result = open_object::<ReplicaSnapshot>(
            &chunks,
            &OpenParams {
                sync_space_id,
                k_epoch: &k_epoch,
                key_epoch,
                verifying_key: &verifying_key,
            },
            ObjectKind::Snapshot,
        );
        assert_eq!(result, Err(EnvelopeError::ReassembledTooLarge));
    }
}
