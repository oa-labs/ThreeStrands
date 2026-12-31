//! Epoch-key storage and the sealing and signature checks enrollment relies
//! on: no transport access and no protocol decisions.

use serde_bytes::ByteBuf;
use threestrands_sync_envelope::limits::{
    MAX_EARLIER_EPOCH_KEYS, MLDSA_PUBLIC_KEY_LEN, MLKEM_PUBLIC_KEY_LEN, MLKEM_SEED_LEN,
};
use threestrands_sync_envelope::{
    decode_signed_key_rotation, is_valid_mldsa_public_key, is_valid_mlkem_public_key,
    seal_to_recipient, try_open_sealed_box, verify_key_rotation, HybridVerifyingKey, KemRecipient,
    RosterEntry, SealedEpochKey, SignedKeyRotation, VerifyingKey,
};

use super::{EnrollmentError, EnrollmentResult};
use crate::db::Database;
use crate::replicated_sync::LocalKeys;

/// Where an adopted epoch key's secret bytes are persisted. Production uses
/// the OS keychain ([`KeychainEpochKeyStore`]); tests inject an in-memory
/// fake so the enrollment protocol's crypto and SQL logic can be exercised
/// without ever touching the real keychain — the same discipline
/// `Database::local_replicated_keys` already follows by never being called
/// from a test.
pub trait EpochKeyStore: Send + Sync {
    fn store(&self, key_epoch: u32, key: &[u8; 32]) -> EnrollmentResult<()>;
    fn load(&self, key_epoch: u32) -> EnrollmentResult<Option<[u8; 32]>>;
}

pub struct KeychainEpochKeyStore;

impl EpochKeyStore for KeychainEpochKeyStore {
    fn store(&self, key_epoch: u32, key: &[u8; 32]) -> EnrollmentResult<()> {
        crate::replicated_sync::store_epoch_key(key_epoch, key).map_err(EnrollmentError::Keychain)
    }

    fn load(&self, key_epoch: u32) -> EnrollmentResult<Option<[u8; 32]>> {
        crate::replicated_sync::load_epoch_key(key_epoch).map_err(EnrollmentError::Keychain)
    }
}

/// Stores a key for an epoch received from a peer, unless this device
/// already holds a *different* key for that epoch. Returns whether the key
/// is now the one held. Two devices that rotate at the same moment can both
/// create epoch N with different keys; replacing ours would strand
/// everything already sealed under it, and the two devices would simply
/// swap keys. The first key held stays, and the collision is resolved by a
/// fresh rotation instead (see [`RotationOutcome::Collision`](super::service::RotationOutcome::Collision)).
pub(super) fn adopt_epoch_key(
    epoch_keys: &dyn EpochKeyStore,
    key_epoch: u32,
    key: &[u8; 32],
) -> EnrollmentResult<bool> {
    match epoch_keys.load(key_epoch)? {
        Some(existing) if existing != *key => Ok(false),
        Some(_) => Ok(true),
        None => {
            epoch_keys.store(key_epoch, key)?;
            Ok(true)
        }
    }
}

pub fn roster_entry_mldsa(entry: &RosterEntry) -> EnrollmentResult<[u8; MLDSA_PUBLIC_KEY_LEN]> {
    let bytes: [u8; MLDSA_PUBLIC_KEY_LEN] = entry
        .mldsa_public
        .as_slice()
        .try_into()
        .map_err(|_| EnrollmentError::MalformedKey("Invalid roster ML-DSA key"))?;
    if !is_valid_mldsa_public_key(&bytes) {
        return Err(EnrollmentError::MalformedKey("Invalid roster ML-DSA key"));
    }
    Ok(bytes)
}

/// The hybrid Ed25519 + ML-DSA-65 verifying key from raw public halves.
/// Fails closed on an absent or invalid ML-DSA key.
pub fn hybrid_verifying_key_from_bytes(
    ed25519_public: &[u8],
    mldsa_public: &[u8],
) -> EnrollmentResult<HybridVerifyingKey> {
    let ed_bytes: [u8; 32] = ed25519_public
        .try_into()
        .map_err(|_| EnrollmentError::MalformedKey("Invalid Ed25519 public key"))?;
    let ed = VerifyingKey::from_bytes(&ed_bytes)
        .map_err(|_| EnrollmentError::MalformedKey("Invalid Ed25519 public key"))?;
    let mldsa: [u8; MLDSA_PUBLIC_KEY_LEN] = mldsa_public
        .try_into()
        .map_err(|_| EnrollmentError::MalformedKey("Invalid ML-DSA public key"))?;
    HybridVerifyingKey::from_parts(ed, mldsa)
        .map_err(|_| EnrollmentError::MalformedKey("Invalid ML-DSA public key"))
}

pub(super) fn roster_entry_verifying_key(
    entry: &RosterEntry,
) -> EnrollmentResult<HybridVerifyingKey> {
    hybrid_verifying_key_from_bytes(&entry.ed25519_public, &entry.mldsa_public)
}

pub fn roster_entry_x25519(entry: &RosterEntry) -> EnrollmentResult<[u8; 32]> {
    entry
        .x25519_public
        .as_slice()
        .try_into()
        .map_err(|_| EnrollmentError::MalformedKey("Invalid roster X25519 key"))
}

pub fn roster_entry_mlkem(entry: &RosterEntry) -> EnrollmentResult<[u8; MLKEM_PUBLIC_KEY_LEN]> {
    let bytes: [u8; MLKEM_PUBLIC_KEY_LEN] = entry
        .mlkem_public
        .as_slice()
        .try_into()
        .map_err(|_| EnrollmentError::MalformedKey("Invalid roster ML-KEM key"))?;
    if !is_valid_mlkem_public_key(&bytes) {
        return Err(EnrollmentError::MalformedKey("Invalid roster ML-KEM key"));
    }
    Ok(bytes)
}

/// The hybrid recipient for one roster entry. Fails closed: a roster entry
/// without a valid ML-KEM key is refused here, never sealed to X25519
/// alone.
pub fn roster_entry_recipient(entry: &RosterEntry) -> EnrollmentResult<KemRecipient> {
    Ok(KemRecipient::new(
        roster_entry_x25519(entry)?,
        roster_entry_mlkem(entry)?,
    ))
}

/// The hybrid recipient from raw public halves, as stored in the database.
/// Fails closed on an absent or invalid ML-KEM key.
pub fn kem_recipient_from_bytes(
    x25519_public: &[u8],
    mlkem_public: &[u8],
) -> EnrollmentResult<KemRecipient> {
    let x25519: [u8; 32] = x25519_public
        .try_into()
        .map_err(|_| EnrollmentError::MalformedKey("Invalid X25519 key"))?;
    let mlkem: [u8; MLKEM_PUBLIC_KEY_LEN] = mlkem_public
        .try_into()
        .map_err(|_| EnrollmentError::MalformedKey("Invalid ML-KEM key"))?;
    if !is_valid_mlkem_public_key(&mlkem) {
        return Err(EnrollmentError::MalformedKey("Invalid ML-KEM key"));
    }
    Ok(KemRecipient::new(x25519, mlkem))
}

/// Seals `plaintext` to `recipient`, or fails: an invalid recipient is
/// refused, never downgraded to an X25519-only box.
pub fn seal_to(recipient: &KemRecipient, plaintext: &[u8]) -> EnrollmentResult<Vec<u8>> {
    seal_to_recipient(recipient, plaintext)
        .ok_or(EnrollmentError::MalformedKey("Invalid hybrid recipient"))
}

/// Seals every earlier epoch key this device holds to `recipient`, for a
/// grant or invitation, so the new device can open history sealed before
/// the current epoch.
pub fn seal_earlier_epoch_keys(
    keys: &LocalKeys,
    recipient: &KemRecipient,
) -> EnrollmentResult<Vec<SealedEpochKey>> {
    if keys.earlier_epoch_keys.len() > MAX_EARLIER_EPOCH_KEYS {
        return Err(EnrollmentError::HistoryLimitReached);
    }
    keys.earlier_epoch_keys
        .iter()
        .map(|(key_epoch, key)| {
            Ok(SealedEpochKey {
                key_epoch: *key_epoch,
                sealed_key: ByteBuf::from(seal_to(recipient, key)?),
            })
        })
        .collect()
}

/// Opens every earlier epoch key in a grant or invitation with the
/// recipient's X25519 secret and ML-KEM seed. `None` if any entry fails to
/// open: a partial history is never adopted silently.
pub fn open_earlier_epoch_keys(
    recipient_secret: &[u8; 32],
    mlkem_seed: &[u8; MLKEM_SEED_LEN],
    entries: &[SealedEpochKey],
) -> Option<Vec<(u32, [u8; 32])>> {
    entries
        .iter()
        .map(|entry| {
            let key: [u8; 32] =
                try_open_sealed_box(recipient_secret, mlkem_seed, &entry.sealed_key)?
                    .try_into()
                    .ok()?;
            Some((entry.key_epoch, key))
        })
        .collect()
}

/// Stores opened earlier epoch keys and records each epoch as known, so
/// `Database::local_replicated_keys` loads them for opening old history.
pub fn store_earlier_epoch_keys(
    database: &Database,
    epoch_keys: &dyn EpochKeyStore,
    earlier: &[(u32, [u8; 32])],
    source_cid: &str,
) -> EnrollmentResult<()> {
    for (key_epoch, key) in earlier {
        if adopt_epoch_key(epoch_keys, *key_epoch, key)? {
            database.record_epoch_activation(*key_epoch, source_cid)?;
        }
    }
    Ok(())
}

/// Decodes and verifies a rotation against its own initiator's roster entry —
/// the same self-consistency check a grant gets. This never establishes trust
/// in the space; it only keeps arbitrary bytes that happen to decode from
/// steering the setup choice.
pub(super) fn decode_self_consistent_rotation(bytes: &[u8]) -> Option<SignedKeyRotation> {
    let signed = decode_signed_key_rotation(bytes).ok()?;
    let initiator = signed
        .rotation
        .roster
        .iter()
        .find(|entry| entry.device_id == signed.rotation.initiator_device_id)?;
    let verifying_key = roster_entry_verifying_key(initiator).ok()?;
    verify_key_rotation(&verifying_key, &signed).ok()?;
    Some(signed)
}

/// A rotation counts as evidence of a space only when it verifies against
/// its own initiator's roster entry — the same self-consistency check a
/// grant gets. This never establishes trust in the space; it only keeps
/// arbitrary bytes that happen to decode from steering the setup choice.
pub(super) fn is_self_consistent_rotation(bytes: &[u8]) -> bool {
    decode_self_consistent_rotation(bytes).is_some()
}
