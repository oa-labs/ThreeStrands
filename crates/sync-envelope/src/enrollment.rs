//! Device-to-device enrollment and key rotation objects. Like a
//! [`crate::device_head::SignedDeviceHead`], these are signed but otherwise
//! public — canonical DAG-CBOR, content-addressed, published and fetched
//! through the same [`crate`]-external object store as everything else. No
//! sync secret rides in cleartext: an epoch key only ever crosses this
//! layer as an anonymous [`crate::crypto::seal_to_recipient`] stanza that only
//! the intended recipient's static X25519 secret and ML-KEM seed can open.

use serde::{Deserialize, Serialize};
use serde_bytes::ByteBuf;

use crate::crypto;
use crate::dsa::{
    is_valid_mldsa_public_key, HybridSignature, HybridSigningKey, HybridVerifyingKey,
};
use crate::error::EnvelopeError;
use crate::ids::{DeviceId, RequestId};
use crate::kem::is_valid_mlkem_public_key;
use crate::limits::{
    MAX_EARLIER_EPOCH_KEYS, MAX_ROSTER_ENTRIES, MAX_SEALED_STANZAS, MLDSA_PUBLIC_KEY_LEN,
    MLKEM_PUBLIC_KEY_LEN,
};
use crate::{canonical_dag_cbor, decode_canonical_dag_cbor};

const REQUEST_SIGNATURE_DOMAIN: &[u8] =
    b"threestrands/sync-envelope/enrollment-request-signature/v3";
const GRANT_SIGNATURE_DOMAIN: &[u8] = b"threestrands/sync-envelope/enrollment-grant-signature/v3";
const REJECTION_SIGNATURE_DOMAIN: &[u8] =
    b"threestrands/sync-envelope/enrollment-rejection-signature/v2";
const ROTATION_SIGNATURE_DOMAIN: &[u8] = b"threestrands/sync-envelope/key-rotation-signature/v3";
const ROTATION_ANCHOR_SIGNATURE_DOMAIN: &[u8] =
    b"threestrands/sync-envelope/key-rotation-recovery-anchor/v3";
const ROTATION_LINK_SIGNATURE_DOMAIN: &[u8] =
    b"threestrands/sync-envelope/key-rotation-epoch-link/v3";
const FINGERPRINT_DOMAIN: &[u8] = b"threestrands/sync-envelope/enrollment-fingerprint/v3";

/// Fails closed unless `bytes` is exactly [`MLKEM_PUBLIC_KEY_LEN`] bytes and
/// passes FIPS 203's key check. Every new ML-KEM field is validated through
/// this on both sign and decode, so a malformed key is refused where it
/// enters rather than discovered when something is sealed to it.
pub(crate) fn validate_mlkem_public_key(bytes: &ByteBuf) -> Result<(), EnvelopeError> {
    if bytes.len() != MLKEM_PUBLIC_KEY_LEN || !is_valid_mlkem_public_key(bytes) {
        return Err(EnvelopeError::Malformed);
    }
    Ok(())
}

/// Fails closed unless `bytes` is exactly [`MLDSA_PUBLIC_KEY_LEN`] bytes and
/// decodes cleanly under FIPS 204.
pub(crate) fn validate_mldsa_public_key(bytes: &ByteBuf) -> Result<(), EnvelopeError> {
    if bytes.len() != MLDSA_PUBLIC_KEY_LEN || !is_valid_mldsa_public_key(bytes) {
        return Err(EnvelopeError::Malformed);
    }
    Ok(())
}

/// A snapshot of one device's roster entry, carried inside a grant or
/// rotation object so a newly enrolling or recovering device can bootstrap
/// trust in every other active device at once, not only the one it directly
/// exchanged messages with.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RosterEntry {
    pub device_id: DeviceId,
    pub ed25519_public: ByteBuf,
    pub x25519_public: ByteBuf,
    pub mlkem_public: ByteBuf,
    pub mldsa_public: ByteBuf,
    pub status: String,
}

pub(crate) fn validate_roster_entry(entry: &RosterEntry) -> Result<(), EnvelopeError> {
    validate_mlkem_public_key(&entry.mlkem_public)?;
    validate_mldsa_public_key(&entry.mldsa_public)
}

pub(crate) fn validate_roster(roster: &[RosterEntry]) -> Result<(), EnvelopeError> {
    if roster.len() > MAX_ROSTER_ENTRIES {
        return Err(EnvelopeError::LimitExceeded("roster size"));
    }
    for entry in roster {
        validate_roster_entry(entry)?;
    }
    Ok(())
}

/// One earlier epoch's `K_epoch`, sealed to the same recipient as the
/// object's current-epoch key. A device joining after a rotation needs
/// these to open history sealed before it arrived.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SealedEpochKey {
    pub key_epoch: u32,
    pub sealed_key: ByteBuf,
}

/// Earlier-epoch keys must name distinct epochs in ascending order, all
/// before `key_epoch`, and fit [`MAX_EARLIER_EPOCH_KEYS`]. Checked when
/// signing and again when decoding, so an out-of-contract list can neither
/// be produced nor accepted.
pub(crate) fn validate_earlier_epoch_keys(
    entries: &[SealedEpochKey],
    key_epoch: u32,
) -> Result<(), EnvelopeError> {
    if entries.len() > MAX_EARLIER_EPOCH_KEYS {
        return Err(EnvelopeError::LimitExceeded("earlier epoch key count"));
    }
    let mut previous: Option<u32> = None;
    for entry in entries {
        if entry.key_epoch >= key_epoch
            || previous.is_some_and(|previous| entry.key_epoch <= previous)
        {
            return Err(EnvelopeError::LimitExceeded("earlier epoch key order"));
        }
        previous = Some(entry.key_epoch);
    }
    Ok(())
}

/// A new device's request to join, containing its full public keys and no
/// sync secret. Self-signed: the signature proves possession of the
/// embedded private key, not trust — trust comes from a human comparing
/// [`enrollment_fingerprint`] out of band.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EnrollmentRequest {
    pub request_id: RequestId,
    pub device_id: DeviceId,
    pub ed25519_public: ByteBuf,
    pub x25519_public: ByteBuf,
    pub mlkem_public: ByteBuf,
    pub mldsa_public: ByteBuf,
    pub created_at_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SignedEnrollmentRequest {
    pub request: EnrollmentRequest,
    pub signature: HybridSignature,
}

pub(crate) fn validate_enrollment_request_body(
    request: &EnrollmentRequest,
) -> Result<(), EnvelopeError> {
    validate_mlkem_public_key(&request.mlkem_public)?;
    validate_mldsa_public_key(&request.mldsa_public)
}

pub fn sign_enrollment_request(
    signing_key: &HybridSigningKey,
    request: EnrollmentRequest,
) -> Result<SignedEnrollmentRequest, EnvelopeError> {
    validate_enrollment_request_body(&request)?;
    let canonical = canonical_dag_cbor(&request)?;
    let signature = crypto::sign_hybrid_bytes(signing_key, REQUEST_SIGNATURE_DOMAIN, &canonical);
    Ok(SignedEnrollmentRequest { request, signature })
}

/// Verifies self-consistency only: that whoever holds the private keys
/// matching `signed.request.ed25519_public` and `mldsa_public` produced this
/// request. Callers must pass `verifying_key` derived from those embedded
/// fields — this function does not and cannot establish trust.
pub fn verify_enrollment_request(
    verifying_key: &HybridVerifyingKey,
    signed: &SignedEnrollmentRequest,
) -> Result<(), EnvelopeError> {
    let canonical = canonical_dag_cbor(&signed.request)?;
    crypto::verify_hybrid_bytes(
        verifying_key,
        REQUEST_SIGNATURE_DOMAIN,
        &canonical,
        &signed.signature,
    )
}

pub fn encode_signed_enrollment_request(
    signed: &SignedEnrollmentRequest,
) -> Result<Vec<u8>, EnvelopeError> {
    canonical_dag_cbor(signed)
}

pub fn decode_signed_enrollment_request(
    bytes: &[u8],
) -> Result<SignedEnrollmentRequest, EnvelopeError> {
    let signed: SignedEnrollmentRequest = decode_canonical_dag_cbor(bytes)?;
    validate_enrollment_request_body(&signed.request)?;
    Ok(signed)
}

/// An existing device's (or the recovery authority's) response to a
/// specific request: membership for the whole current roster, plus the
/// active epoch key sealed to the requester's hybrid public keys.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EnrollmentGrant {
    pub request_id: RequestId,
    pub approver_device_id: DeviceId,
    /// Signed by the recovery Ed25519 key instead of an active device's —
    /// recovery-phrase self-import, with no peer device online.
    pub signed_by_recovery: bool,
    pub key_epoch: u32,
    pub sealed_epoch_key: ByteBuf,
    pub roster: Vec<RosterEntry>,
    /// The sync space's recovery public keys, so the newly enrolled device
    /// can keep sealing its own future rotations to them without needing a
    /// separate distribution step.
    pub recovery_ed25519_public: ByteBuf,
    pub recovery_x25519_public: ByteBuf,
    pub recovery_mlkem_public: ByteBuf,
    pub recovery_mldsa_public: ByteBuf,
    pub created_at_ms: i64,
    /// Every earlier epoch the approver holds, sealed to the requester like
    /// `sealed_epoch_key`. Omitted from the encoding when empty, so a grant
    /// with none is byte-identical to one made before this field existed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub earlier_epoch_keys: Vec<SealedEpochKey>,
}

pub(crate) fn validate_enrollment_grant_body(grant: &EnrollmentGrant) -> Result<(), EnvelopeError> {
    validate_roster(&grant.roster)?;
    validate_mlkem_public_key(&grant.recovery_mlkem_public)?;
    validate_mldsa_public_key(&grant.recovery_mldsa_public)
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SignedEnrollmentGrant {
    pub grant: EnrollmentGrant,
    pub signature: HybridSignature,
}

pub fn sign_enrollment_grant(
    signing_key: &HybridSigningKey,
    grant: EnrollmentGrant,
) -> Result<SignedEnrollmentGrant, EnvelopeError> {
    validate_earlier_epoch_keys(&grant.earlier_epoch_keys, grant.key_epoch)?;
    validate_enrollment_grant_body(&grant)?;
    let canonical = canonical_dag_cbor(&grant)?;
    let signature = crypto::sign_hybrid_bytes(signing_key, GRANT_SIGNATURE_DOMAIN, &canonical);
    Ok(SignedEnrollmentGrant { grant, signature })
}

/// Verifies the grant was signed by whoever holds `verifying_key`. Callers
/// resolve `verifying_key` themselves: the recovery hybrid public key when
/// `signed.grant.signed_by_recovery` is set, or the embedded roster entry
/// for `signed.grant.approver_device_id` otherwise — plus, for a brand new
/// device with no roster of its own yet, a human fingerprint confirmation
/// before trusting that embedded entry at all.
pub fn verify_enrollment_grant(
    verifying_key: &HybridVerifyingKey,
    signed: &SignedEnrollmentGrant,
) -> Result<(), EnvelopeError> {
    let canonical = canonical_dag_cbor(&signed.grant)?;
    crypto::verify_hybrid_bytes(
        verifying_key,
        GRANT_SIGNATURE_DOMAIN,
        &canonical,
        &signed.signature,
    )
}

pub fn encode_signed_enrollment_grant(
    signed: &SignedEnrollmentGrant,
) -> Result<Vec<u8>, EnvelopeError> {
    canonical_dag_cbor(signed)
}

pub fn decode_signed_enrollment_grant(
    bytes: &[u8],
) -> Result<SignedEnrollmentGrant, EnvelopeError> {
    let signed: SignedEnrollmentGrant = decode_canonical_dag_cbor(bytes)?;
    validate_earlier_epoch_keys(&signed.grant.earlier_epoch_keys, signed.grant.key_epoch)?;
    validate_enrollment_grant_body(&signed.grant)?;
    Ok(signed)
}

/// A trusted member's decision to reject a specific enrollment request.
/// Rejections are signed control objects so every existing device, and the
/// requesting device, can resolve the same request after syncing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EnrollmentRejection {
    pub request_id: RequestId,
    pub rejector_device_id: DeviceId,
    pub rejector_ed25519_public: ByteBuf,
    pub rejector_mldsa_public: ByteBuf,
    pub rejected_at_ms: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SignedEnrollmentRejection {
    pub rejection: EnrollmentRejection,
    pub signature: HybridSignature,
}

pub fn sign_enrollment_rejection(
    signing_key: &HybridSigningKey,
    rejection: EnrollmentRejection,
) -> Result<SignedEnrollmentRejection, EnvelopeError> {
    validate_mldsa_public_key(&rejection.rejector_mldsa_public)?;
    let canonical = canonical_dag_cbor(&rejection)?;
    let signature = crypto::sign_hybrid_bytes(signing_key, REJECTION_SIGNATURE_DOMAIN, &canonical);
    Ok(SignedEnrollmentRejection {
        rejection,
        signature,
    })
}

pub fn verify_enrollment_rejection(
    verifying_key: &HybridVerifyingKey,
    signed: &SignedEnrollmentRejection,
) -> Result<(), EnvelopeError> {
    let canonical = canonical_dag_cbor(&signed.rejection)?;
    crypto::verify_hybrid_bytes(
        verifying_key,
        REJECTION_SIGNATURE_DOMAIN,
        &canonical,
        &signed.signature,
    )
}

pub fn encode_signed_enrollment_rejection(
    signed: &SignedEnrollmentRejection,
) -> Result<Vec<u8>, EnvelopeError> {
    canonical_dag_cbor(signed)
}

pub fn decode_signed_enrollment_rejection(
    bytes: &[u8],
) -> Result<SignedEnrollmentRejection, EnvelopeError> {
    let signed: SignedEnrollmentRejection = decode_canonical_dag_cbor(bytes)?;
    validate_mldsa_public_key(&signed.rejection.rejector_mldsa_public)?;
    Ok(signed)
}

/// A new epoch: the fresh `K_epoch` sealed independently to every active
/// device's hybrid public keys and the recovery hybrid public keys (never as a cleartext
/// value), plus the roster snapshot that becomes active once this object is
/// accepted. Omitting a device from both `roster` and the sealed
/// recipients is how revocation happens — see the key hierarchy's
/// "revocation rotates the epoch and omits the revoked device."
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KeyRotation {
    pub key_epoch: u32,
    pub initiator_device_id: DeviceId,
    pub roster: Vec<RosterEntry>,
    pub sealed_stanzas: Vec<ByteBuf>,
    pub recovery_ed25519_public: ByteBuf,
    pub recovery_x25519_public: ByteBuf,
    pub recovery_mlkem_public: ByteBuf,
    pub recovery_mldsa_public: ByteBuf,
    pub created_at_ms: i64,
}

pub(crate) fn validate_key_rotation_body(rotation: &KeyRotation) -> Result<(), EnvelopeError> {
    if rotation.sealed_stanzas.len() > MAX_SEALED_STANZAS {
        return Err(EnvelopeError::LimitExceeded("sealed stanza count"));
    }
    validate_roster(&rotation.roster)?;
    validate_mlkem_public_key(&rotation.recovery_mlkem_public)?;
    validate_mldsa_public_key(&rotation.recovery_mldsa_public)
}

/// A signed [`KeyRotation`] and the proofs that place it in its group's
/// chain of epochs.
///
/// `signature` is the initiator's hybrid device signature, which a member
/// checks against its own roster. The two proofs let a device that holds only
/// the recovery phrase, and no roster yet, tell the group's real rotations
/// from ones planted by anyone who can merely write to the connector:
///
/// - `recovery_anchor`, on the genesis rotation (epoch 0) only: a hybrid
///   signature by the recovery key, which only a holder of the recovery
///   phrase can make.
/// - `epoch_link`, on every later rotation (epoch `n + 1`) only: a hybrid
///   signature by a key derived from the raw `K_n` of the epoch it replaces
///   (see [`crate::crypto::derive_epoch_link_hybrid_signing_key`]), which only
///   a member holding that key can make.
///
/// Both sign the rotation's canonical encoding, each under its own domain.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SignedKeyRotation {
    pub rotation: KeyRotation,
    pub signature: HybridSignature,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery_anchor: Option<HybridSignature>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub epoch_link: Option<HybridSignature>,
}

/// The proof a new rotation carries besides its initiator's signature.
pub enum RotationProof<'a> {
    /// The genesis rotation (epoch 0): signed by the recovery hybrid key.
    Genesis {
        recovery_signing_key: &'a HybridSigningKey,
    },
    /// A rotation to epoch `n + 1`: `previous_k_epoch` is the raw `K_n`
    /// of the epoch it replaces.
    Successor { previous_k_epoch: &'a [u8; 32] },
}

/// Epoch 0 carries an anchor and no link; every later epoch carries a link
/// and no anchor.
fn check_rotation_proof_shape(signed: &SignedKeyRotation) -> Result<(), EnvelopeError> {
    let genesis = signed.rotation.key_epoch == 0;
    match (
        genesis,
        signed.recovery_anchor.is_some(),
        signed.epoch_link.is_some(),
    ) {
        (true, true, false) | (false, false, true) => Ok(()),
        _ => Err(EnvelopeError::RotationProofMismatch),
    }
}

pub fn sign_key_rotation(
    signing_key: &HybridSigningKey,
    rotation: KeyRotation,
    proof: RotationProof<'_>,
) -> Result<SignedKeyRotation, EnvelopeError> {
    validate_key_rotation_body(&rotation)?;
    let canonical = canonical_dag_cbor(&rotation)?;
    let signature = crypto::sign_hybrid_bytes(signing_key, ROTATION_SIGNATURE_DOMAIN, &canonical);
    let (recovery_anchor, epoch_link) = match proof {
        RotationProof::Genesis {
            recovery_signing_key,
        } => (
            Some(crypto::sign_hybrid_bytes(
                recovery_signing_key,
                ROTATION_ANCHOR_SIGNATURE_DOMAIN,
                &canonical,
            )),
            None,
        ),
        RotationProof::Successor { previous_k_epoch } => {
            let previous_epoch = rotation
                .key_epoch
                .checked_sub(1)
                .ok_or(EnvelopeError::RotationProofMismatch)?;
            let link_key =
                crypto::derive_epoch_link_hybrid_signing_key(previous_k_epoch, previous_epoch);
            (
                None,
                Some(crypto::sign_hybrid_bytes(
                    &link_key,
                    ROTATION_LINK_SIGNATURE_DOMAIN,
                    &canonical,
                )),
            )
        }
    };
    let signed = SignedKeyRotation {
        rotation,
        signature,
        recovery_anchor,
        epoch_link,
    };
    check_rotation_proof_shape(&signed)?;
    Ok(signed)
}

/// Verifies the rotation was signed by whoever holds `verifying_key`.
/// Callers resolve it from their own current (pre-rotation) roster by
/// `signed.rotation.initiator_device_id` before calling this. Checks the
/// initiator's signature only, never the anchor or link.
pub fn verify_key_rotation(
    verifying_key: &HybridVerifyingKey,
    signed: &SignedKeyRotation,
) -> Result<(), EnvelopeError> {
    let canonical = canonical_dag_cbor(&signed.rotation)?;
    crypto::verify_hybrid_bytes(
        verifying_key,
        ROTATION_SIGNATURE_DOMAIN,
        &canonical,
        &signed.signature,
    )
}

/// Verifies a genesis rotation's recovery anchor against the recovery hybrid
/// public key. Callers derive `recovery_verifying_key` from the recovery
/// phrase themselves, never from the rotation's own fields. Fails unless the
/// rotation is at epoch 0 and carries an anchor and no link.
pub fn verify_rotation_anchor(
    recovery_verifying_key: &HybridVerifyingKey,
    signed: &SignedKeyRotation,
) -> Result<(), EnvelopeError> {
    check_rotation_proof_shape(signed)?;
    let anchor = signed
        .recovery_anchor
        .as_ref()
        .ok_or(EnvelopeError::RotationProofMismatch)?;
    let canonical = canonical_dag_cbor(&signed.rotation)?;
    crypto::verify_hybrid_bytes(
        recovery_verifying_key,
        ROTATION_ANCHOR_SIGNATURE_DOMAIN,
        &canonical,
        anchor,
    )
}

/// Verifies that a rotation to epoch `n + 1` was made by a holder of
/// `previous_k_epoch`, the raw `K_n` the verifier already trusts. Fails
/// unless the rotation is past epoch 0 and carries a link and no anchor.
pub fn verify_rotation_link(
    previous_k_epoch: &[u8; 32],
    signed: &SignedKeyRotation,
) -> Result<(), EnvelopeError> {
    check_rotation_proof_shape(signed)?;
    let link = signed
        .epoch_link
        .as_ref()
        .ok_or(EnvelopeError::RotationProofMismatch)?;
    let previous_epoch = signed
        .rotation
        .key_epoch
        .checked_sub(1)
        .ok_or(EnvelopeError::RotationProofMismatch)?;
    let link_key = crypto::derive_epoch_link_hybrid_signing_key(previous_k_epoch, previous_epoch);
    let canonical = canonical_dag_cbor(&signed.rotation)?;
    crypto::verify_hybrid_bytes(
        &link_key.verifying_key(),
        ROTATION_LINK_SIGNATURE_DOMAIN,
        &canonical,
        link,
    )
}

pub fn encode_signed_key_rotation(signed: &SignedKeyRotation) -> Result<Vec<u8>, EnvelopeError> {
    canonical_dag_cbor(signed)
}

/// Decodes a Protocol 6 rotation and validates its ML-KEM and ML-DSA keys.
/// Whether it carries the proof its epoch requires is checked by
/// [`verify_rotation_anchor`] and [`verify_rotation_link`].
pub fn decode_signed_key_rotation(bytes: &[u8]) -> Result<SignedKeyRotation, EnvelopeError> {
    let signed: SignedKeyRotation = decode_canonical_dag_cbor(bytes)?;
    validate_key_rotation_body(&signed.rotation)?;
    Ok(signed)
}

/// A short, human-comparable fingerprint of a device's public keys —
/// rendered as four hex groups. Never a substitute for the underlying
/// signature check; it is what a human compares between two screens before
/// either side trusts the other's embedded public keys, covering Ed25519,
/// X25519, ML-KEM-768, and ML-DSA-65.
pub fn enrollment_fingerprint(
    ed25519_public: &[u8],
    x25519_public: &[u8],
    mlkem_public: &[u8],
    mldsa_public: &[u8],
) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(FINGERPRINT_DOMAIN);
    hasher.update(ed25519_public);
    hasher.update(x25519_public);
    hasher.update(mlkem_public);
    hasher.update(mldsa_public);
    let digest = hasher.finalize();
    digest[..8]
        .chunks(2)
        .map(|pair| format!("{:02X}{:02X}", pair[0], pair[1]))
        .collect::<Vec<_>>()
        .join("-")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsa::mldsa_verifying_key_from_seed;
    use crate::kem::mlkem_encapsulation_key_from_seed;
    use crate::limits::{HYBRID_SIGNATURE_LEN, MLDSA_PUBLIC_KEY_LEN, MLKEM_PUBLIC_KEY_LEN};

    fn valid_mlkem(byte: u8) -> ByteBuf {
        ByteBuf::from(mlkem_encapsulation_key_from_seed(&[byte; 64]).to_vec())
    }

    fn valid_mldsa(byte: u8) -> ByteBuf {
        ByteBuf::from(mldsa_verifying_key_from_seed(&[byte; 32]).to_vec())
    }

    fn dummy_sig() -> HybridSignature {
        HybridSignature::from_bytes([0u8; HYBRID_SIGNATURE_LEN])
    }

    fn sample_key(byte: u8) -> HybridSigningKey {
        HybridSigningKey::from_parts(
            crate::SigningKey::from_bytes(&[byte; 32]),
            [byte.wrapping_add(0x40); 32],
        )
    }

    fn sample_request(
        signing_key: &HybridSigningKey,
        x25519_public: [u8; 32],
    ) -> EnrollmentRequest {
        let vk = signing_key.verifying_key();
        EnrollmentRequest {
            request_id: RequestId::from_bytes([1u8; 16]),
            device_id: DeviceId::from_bytes([2u8; 16]),
            ed25519_public: ByteBuf::from(vk.ed25519().to_bytes().to_vec()),
            x25519_public: ByteBuf::from(x25519_public.to_vec()),
            mlkem_public: valid_mlkem(0x11),
            mldsa_public: ByteBuf::from(vk.mldsa_bytes().to_vec()),
            created_at_ms: 1000,
        }
    }

    #[test]
    fn request_round_trips_and_verifies_self_consistently() {
        let signing_key = sample_key(1);
        let signed =
            sign_enrollment_request(&signing_key, sample_request(&signing_key, [9u8; 32])).unwrap();
        verify_enrollment_request(&signing_key.verifying_key(), &signed).unwrap();

        let bytes = encode_signed_enrollment_request(&signed).unwrap();
        let decoded = decode_signed_enrollment_request(&bytes).unwrap();
        assert_eq!(decoded, signed);
    }

    #[test]
    fn request_rejects_a_tampered_field() {
        let signing_key = sample_key(1);
        let mut signed =
            sign_enrollment_request(&signing_key, sample_request(&signing_key, [9u8; 32])).unwrap();
        signed.request.created_at_ms += 1;
        assert!(verify_enrollment_request(&signing_key.verifying_key(), &signed).is_err());
    }

    #[test]
    fn rejection_round_trips_and_verifies() {
        let signing_key = sample_key(2);
        let vk = signing_key.verifying_key();
        let signed = sign_enrollment_rejection(
            &signing_key,
            EnrollmentRejection {
                request_id: RequestId::from_bytes([1u8; 16]),
                rejector_device_id: DeviceId::from_bytes([3u8; 16]),
                rejector_ed25519_public: ByteBuf::from(vk.ed25519().to_bytes().to_vec()),
                rejector_mldsa_public: ByteBuf::from(vk.mldsa_bytes().to_vec()),
                rejected_at_ms: 1000,
            },
        )
        .unwrap();
        verify_enrollment_rejection(&vk, &signed).unwrap();
        let bytes = encode_signed_enrollment_rejection(&signed).unwrap();
        assert_eq!(decode_signed_enrollment_rejection(&bytes).unwrap(), signed);

        let mut tampered = signed;
        tampered.rejection.rejected_at_ms += 1;
        assert!(verify_enrollment_rejection(&vk, &tampered).is_err());
    }

    #[test]
    fn grant_round_trips_and_verifies() {
        let approver = sample_key(3);
        let vk = approver.verifying_key();
        let grant = EnrollmentGrant {
            request_id: RequestId::from_bytes([1u8; 16]),
            approver_device_id: DeviceId::from_bytes([3u8; 16]),
            signed_by_recovery: false,
            key_epoch: 4,
            sealed_epoch_key: ByteBuf::from(vec![7u8; 40]),
            roster: vec![RosterEntry {
                device_id: DeviceId::from_bytes([3u8; 16]),
                ed25519_public: ByteBuf::from(vk.ed25519().to_bytes().to_vec()),
                x25519_public: ByteBuf::from(vec![1u8; 32]),
                mlkem_public: valid_mlkem(0x22),
                mldsa_public: ByteBuf::from(vk.mldsa_bytes().to_vec()),
                status: "active".to_string(),
            }],
            recovery_ed25519_public: ByteBuf::from(vec![5u8; 32]),
            recovery_x25519_public: ByteBuf::from(vec![6u8; 32]),
            recovery_mlkem_public: valid_mlkem(0x23),
            recovery_mldsa_public: valid_mldsa(0x23),
            created_at_ms: 2000,
            earlier_epoch_keys: vec![],
        };
        let signed = sign_enrollment_grant(&approver, grant).unwrap();
        verify_enrollment_grant(&vk, &signed).unwrap();

        let other = sample_key(4).verifying_key();
        assert!(verify_enrollment_grant(&other, &signed).is_err());

        let bytes = encode_signed_enrollment_grant(&signed).unwrap();
        assert_eq!(decode_signed_enrollment_grant(&bytes).unwrap(), signed);
    }

    fn sample_grant(
        approver: &HybridSigningKey,
        key_epoch: u32,
        earlier_epoch_keys: Vec<SealedEpochKey>,
    ) -> EnrollmentGrant {
        let vk = approver.verifying_key();
        EnrollmentGrant {
            request_id: RequestId::from_bytes([1u8; 16]),
            approver_device_id: DeviceId::from_bytes([3u8; 16]),
            signed_by_recovery: false,
            key_epoch,
            sealed_epoch_key: ByteBuf::from(vec![7u8; 40]),
            roster: vec![RosterEntry {
                device_id: DeviceId::from_bytes([3u8; 16]),
                ed25519_public: ByteBuf::from(vk.ed25519().to_bytes().to_vec()),
                x25519_public: ByteBuf::from(vec![1u8; 32]),
                mlkem_public: valid_mlkem(0x24),
                mldsa_public: ByteBuf::from(vk.mldsa_bytes().to_vec()),
                status: "active".to_string(),
            }],
            recovery_ed25519_public: ByteBuf::from(vec![5u8; 32]),
            recovery_x25519_public: ByteBuf::from(vec![6u8; 32]),
            recovery_mlkem_public: valid_mlkem(0x25),
            recovery_mldsa_public: valid_mldsa(0x25),
            created_at_ms: 2000,
            earlier_epoch_keys,
        }
    }

    fn earlier(epochs: impl IntoIterator<Item = u32>) -> Vec<SealedEpochKey> {
        epochs
            .into_iter()
            .map(|key_epoch| SealedEpochKey {
                key_epoch,
                sealed_key: ByteBuf::from(vec![key_epoch as u8; 72]),
            })
            .collect()
    }

    #[test]
    fn a_grant_carries_earlier_epoch_keys_under_its_signature() {
        let approver = sample_key(5);
        let signed =
            sign_enrollment_grant(&approver, sample_grant(&approver, 4, earlier([0, 1, 3])))
                .unwrap();
        let bytes = encode_signed_enrollment_grant(&signed).unwrap();
        let decoded = decode_signed_enrollment_grant(&bytes).unwrap();
        assert_eq!(decoded, signed);
        verify_enrollment_grant(&approver.verifying_key(), &decoded).unwrap();

        let mut tampered = decoded.clone();
        tampered.grant.earlier_epoch_keys[1].sealed_key = ByteBuf::from(vec![0u8; 72]);
        assert!(verify_enrollment_grant(&approver.verifying_key(), &tampered).is_err());
        let mut dropped = decoded;
        dropped.grant.earlier_epoch_keys.pop();
        assert!(verify_enrollment_grant(&approver.verifying_key(), &dropped).is_err());
    }

    #[derive(Serialize)]
    struct PreKeyringGrant {
        request_id: RequestId,
        approver_device_id: DeviceId,
        signed_by_recovery: bool,
        key_epoch: u32,
        sealed_epoch_key: ByteBuf,
        roster: Vec<RosterEntry>,
        recovery_ed25519_public: ByteBuf,
        recovery_x25519_public: ByteBuf,
        recovery_mlkem_public: ByteBuf,
        recovery_mldsa_public: ByteBuf,
        created_at_ms: i64,
    }

    #[derive(Serialize)]
    struct PreKeyringSignedGrant {
        grant: PreKeyringGrant,
        signature: HybridSignature,
    }

    #[test]
    fn a_grant_from_before_earlier_epoch_keys_still_decodes_and_verifies() {
        let approver = sample_key(6);
        let current = sample_grant(&approver, 4, vec![]);
        let legacy = PreKeyringGrant {
            request_id: current.request_id,
            approver_device_id: current.approver_device_id,
            signed_by_recovery: current.signed_by_recovery,
            key_epoch: current.key_epoch,
            sealed_epoch_key: current.sealed_epoch_key.clone(),
            roster: current.roster.clone(),
            recovery_ed25519_public: current.recovery_ed25519_public.clone(),
            recovery_x25519_public: current.recovery_x25519_public.clone(),
            recovery_mlkem_public: current.recovery_mlkem_public.clone(),
            recovery_mldsa_public: current.recovery_mldsa_public.clone(),
            created_at_ms: current.created_at_ms,
        };
        let legacy_canonical = canonical_dag_cbor(&legacy).unwrap();
        let signature =
            crypto::sign_hybrid_bytes(&approver, GRANT_SIGNATURE_DOMAIN, &legacy_canonical);
        let legacy_bytes = canonical_dag_cbor(&PreKeyringSignedGrant {
            grant: legacy,
            signature,
        })
        .unwrap();

        let decoded = decode_signed_enrollment_grant(&legacy_bytes).unwrap();
        assert!(decoded.grant.earlier_epoch_keys.is_empty());
        verify_enrollment_grant(&approver.verifying_key(), &decoded).unwrap();
        assert_eq!(
            encode_signed_enrollment_grant(&decoded).unwrap(),
            legacy_bytes
        );
    }

    #[test]
    fn earlier_epoch_keys_are_limited_in_count() {
        let approver = sample_key(7);
        let at_limit = MAX_EARLIER_EPOCH_KEYS as u32;
        let below = sign_enrollment_grant(
            &approver,
            sample_grant(&approver, at_limit, earlier(0..at_limit - 1)),
        )
        .unwrap();
        assert!(
            decode_signed_enrollment_grant(&encode_signed_enrollment_grant(&below).unwrap())
                .is_ok()
        );
        let exact = sign_enrollment_grant(
            &approver,
            sample_grant(&approver, at_limit, earlier(0..at_limit)),
        )
        .unwrap();
        assert!(
            decode_signed_enrollment_grant(&encode_signed_enrollment_grant(&exact).unwrap())
                .is_ok()
        );

        let above = sample_grant(&approver, at_limit + 1, earlier(0..at_limit + 1));
        assert!(matches!(
            sign_enrollment_grant(&approver, above.clone()),
            Err(EnvelopeError::LimitExceeded("earlier epoch key count"))
        ));
        let unchecked = SignedEnrollmentGrant {
            grant: above,
            signature: dummy_sig(),
        };
        let bytes = canonical_dag_cbor(&unchecked).unwrap();
        assert!(matches!(
            decode_signed_enrollment_grant(&bytes),
            Err(EnvelopeError::LimitExceeded("earlier epoch key count"))
        ));
    }

    #[test]
    fn earlier_epoch_keys_must_be_distinct_ascending_and_before_the_current_epoch() {
        let approver = sample_key(8);
        for bad in [
            earlier([2, 1]),
            earlier([1, 1]),
            earlier([1, 4]),
            earlier([5]),
        ] {
            let grant = sample_grant(&approver, 4, bad);
            assert!(matches!(
                sign_enrollment_grant(&approver, grant.clone()),
                Err(EnvelopeError::LimitExceeded("earlier epoch key order"))
            ));
            let bytes = canonical_dag_cbor(&SignedEnrollmentGrant {
                grant,
                signature: dummy_sig(),
            })
            .unwrap();
            assert!(decode_signed_enrollment_grant(&bytes).is_err());
        }
    }

    fn sample_rotation(key_epoch: u32) -> KeyRotation {
        KeyRotation {
            key_epoch,
            initiator_device_id: DeviceId::from_bytes([4u8; 16]),
            roster: vec![],
            sealed_stanzas: vec![ByteBuf::from(vec![1u8; 40]), ByteBuf::from(vec![2u8; 40])],
            recovery_ed25519_public: ByteBuf::from(vec![5u8; 32]),
            recovery_x25519_public: ByteBuf::from(vec![6u8; 32]),
            recovery_mlkem_public: valid_mlkem(0x31),
            recovery_mldsa_public: valid_mldsa(0x31),
            created_at_ms: 3000,
        }
    }

    #[test]
    fn rotation_round_trips_and_verifies() {
        let initiator = sample_key(9);
        let signed = sign_key_rotation(
            &initiator,
            sample_rotation(5),
            RotationProof::Successor {
                previous_k_epoch: &[7u8; 32],
            },
        )
        .unwrap();
        verify_key_rotation(&initiator.verifying_key(), &signed).unwrap();
        verify_rotation_link(&[7u8; 32], &signed).unwrap();

        let bytes = encode_signed_key_rotation(&signed).unwrap();
        let decoded = decode_signed_key_rotation(&bytes).unwrap();
        assert_eq!(decoded, signed);
        assert_eq!(encode_signed_key_rotation(&decoded).unwrap(), bytes);
    }

    #[test]
    fn a_genesis_anchor_verifies_only_under_the_recovery_key() {
        let initiator = sample_key(10);
        let recovery = sample_key(11);
        let signed = sign_key_rotation(
            &initiator,
            sample_rotation(0),
            RotationProof::Genesis {
                recovery_signing_key: &recovery,
            },
        )
        .unwrap();
        assert!(signed.epoch_link.is_none());
        verify_rotation_anchor(&recovery.verifying_key(), &signed).unwrap();
        verify_key_rotation(&initiator.verifying_key(), &signed).unwrap();
        assert_eq!(
            verify_rotation_anchor(&initiator.verifying_key(), &signed),
            Err(EnvelopeError::SignatureInvalid)
        );

        let mut tampered = signed.clone();
        tampered.rotation.created_at_ms += 1;
        assert!(verify_rotation_anchor(&recovery.verifying_key(), &tampered).is_err());

        let bytes = encode_signed_key_rotation(&signed).unwrap();
        let decoded = decode_signed_key_rotation(&bytes).unwrap();
        assert_eq!(decoded, signed);
        assert_eq!(encode_signed_key_rotation(&decoded).unwrap(), bytes);
    }

    #[test]
    fn an_epoch_link_verifies_only_under_the_previous_epochs_key() {
        let initiator = sample_key(12);
        let k_previous = [7u8; 32];
        let signed = sign_key_rotation(
            &initiator,
            sample_rotation(5),
            RotationProof::Successor {
                previous_k_epoch: &k_previous,
            },
        )
        .unwrap();
        assert!(signed.recovery_anchor.is_none());
        verify_rotation_link(&k_previous, &signed).unwrap();
        assert_eq!(
            verify_rotation_link(&[8u8; 32], &signed),
            Err(EnvelopeError::SignatureInvalid)
        );

        let mut tampered = signed.clone();
        tampered.rotation.roster.push(RosterEntry {
            device_id: DeviceId::from_bytes([9u8; 16]),
            ed25519_public: ByteBuf::from(vec![9u8; 32]),
            x25519_public: ByteBuf::from(vec![9u8; 32]),
            mlkem_public: valid_mlkem(0x32),
            mldsa_public: valid_mldsa(0x32),
            status: "active".to_string(),
        });
        assert_eq!(
            verify_rotation_link(&k_previous, &tampered),
            Err(EnvelopeError::SignatureInvalid)
        );
        let mut flipped = signed;
        let mut raw = *flipped.epoch_link.as_ref().unwrap().as_bytes();
        raw[64] ^= 1;
        flipped.epoch_link = Some(HybridSignature::from_bytes(raw));
        assert_eq!(
            verify_rotation_link(&k_previous, &flipped),
            Err(EnvelopeError::SignatureInvalid)
        );
    }

    #[test]
    fn an_epoch_link_is_bound_to_the_epoch_it_follows() {
        let initiator = sample_key(13);
        let k_previous = [7u8; 32];
        let for_epoch_5 = sign_key_rotation(
            &initiator,
            sample_rotation(5),
            RotationProof::Successor {
                previous_k_epoch: &k_previous,
            },
        )
        .unwrap();
        let mut moved = for_epoch_5.clone();
        moved.rotation.key_epoch = 6;
        moved.signature = sign_key_rotation(
            &initiator,
            moved.rotation.clone(),
            RotationProof::Successor {
                previous_k_epoch: &k_previous,
            },
        )
        .unwrap()
        .signature;
        verify_key_rotation(&initiator.verifying_key(), &moved).unwrap();
        assert_eq!(
            verify_rotation_link(&k_previous, &moved),
            Err(EnvelopeError::SignatureInvalid)
        );

        let link_key_4 = crypto::derive_epoch_link_hybrid_signing_key(&k_previous, 4);
        let link_key_5 = crypto::derive_epoch_link_hybrid_signing_key(&k_previous, 5);
        assert_ne!(link_key_4.verifying_key(), link_key_5.verifying_key());
    }

    #[test]
    fn rotation_signatures_are_domain_separated() {
        let key = sample_key(14);
        let genesis = sign_key_rotation(
            &key,
            sample_rotation(0),
            RotationProof::Genesis {
                recovery_signing_key: &key,
            },
        )
        .unwrap();
        assert_ne!(Some(genesis.signature.clone()), genesis.recovery_anchor);

        let mut anchor_as_device = genesis.clone();
        anchor_as_device.signature = genesis.recovery_anchor.clone().unwrap();
        assert_eq!(
            verify_key_rotation(&key.verifying_key(), &anchor_as_device),
            Err(EnvelopeError::SignatureInvalid)
        );
        let mut device_as_anchor = genesis.clone();
        device_as_anchor.recovery_anchor = Some(genesis.signature);
        assert_eq!(
            verify_rotation_anchor(&key.verifying_key(), &device_as_anchor),
            Err(EnvelopeError::SignatureInvalid)
        );

        let k_previous = [3u8; 32];
        let link_key = crypto::derive_epoch_link_hybrid_signing_key(&k_previous, 4);
        let successor = sign_key_rotation(
            &link_key,
            sample_rotation(5),
            RotationProof::Successor {
                previous_k_epoch: &k_previous,
            },
        )
        .unwrap();
        let mut link_as_device = successor.clone();
        link_as_device.signature = successor.epoch_link.clone().unwrap();
        assert_eq!(
            verify_key_rotation(&link_key.verifying_key(), &link_as_device),
            Err(EnvelopeError::SignatureInvalid)
        );
        let mut device_as_link = successor.clone();
        device_as_link.epoch_link = Some(successor.signature);
        assert_eq!(
            verify_rotation_link(&k_previous, &device_as_link),
            Err(EnvelopeError::SignatureInvalid)
        );
    }

    #[test]
    fn each_epoch_requires_exactly_its_own_proof() {
        let initiator = sample_key(15);
        let recovery = sample_key(16);
        let k_previous = [7u8; 32];

        assert_eq!(
            sign_key_rotation(
                &initiator,
                sample_rotation(3),
                RotationProof::Genesis {
                    recovery_signing_key: &recovery
                }
            )
            .map(|_| ()),
            Err(EnvelopeError::RotationProofMismatch)
        );
        assert_eq!(
            sign_key_rotation(
                &initiator,
                sample_rotation(0),
                RotationProof::Successor {
                    previous_k_epoch: &k_previous
                }
            )
            .map(|_| ()),
            Err(EnvelopeError::RotationProofMismatch)
        );

        let genesis = sign_key_rotation(
            &initiator,
            sample_rotation(0),
            RotationProof::Genesis {
                recovery_signing_key: &recovery,
            },
        )
        .unwrap();
        let successor = sign_key_rotation(
            &initiator,
            sample_rotation(1),
            RotationProof::Successor {
                previous_k_epoch: &k_previous,
            },
        )
        .unwrap();

        let mut no_anchor = genesis.clone();
        no_anchor.recovery_anchor = None;
        let mut no_link = successor.clone();
        no_link.epoch_link = None;
        let mut genesis_with_link = genesis.clone();
        genesis_with_link.epoch_link = successor.epoch_link.clone();
        let mut successor_with_anchor = successor.clone();
        successor_with_anchor.recovery_anchor = genesis.recovery_anchor.clone();
        let mut genesis_with_only_a_link = no_anchor.clone();
        genesis_with_only_a_link.epoch_link = successor.epoch_link;
        let mut successor_with_only_an_anchor = no_link.clone();
        successor_with_only_an_anchor.recovery_anchor = genesis.recovery_anchor;

        for bad in [&no_anchor, &genesis_with_link, &genesis_with_only_a_link] {
            assert_eq!(
                verify_rotation_anchor(&recovery.verifying_key(), bad),
                Err(EnvelopeError::RotationProofMismatch)
            );
            assert_eq!(
                verify_rotation_link(&k_previous, bad),
                Err(EnvelopeError::RotationProofMismatch)
            );
        }
        for bad in [
            &no_link,
            &successor_with_anchor,
            &successor_with_only_an_anchor,
        ] {
            assert_eq!(
                verify_rotation_link(&k_previous, bad),
                Err(EnvelopeError::RotationProofMismatch)
            );
            assert_eq!(
                verify_rotation_anchor(&recovery.verifying_key(), bad),
                Err(EnvelopeError::RotationProofMismatch)
            );
        }
        for shape in [
            &no_anchor,
            &genesis_with_link,
            &no_link,
            &successor_with_anchor,
        ] {
            let bytes = encode_signed_key_rotation(shape).unwrap();
            let decoded = decode_signed_key_rotation(&bytes).unwrap();
            assert_eq!(&decoded, shape);
            assert_eq!(encode_signed_key_rotation(&decoded).unwrap(), bytes);
        }
    }

    #[test]
    fn fingerprint_is_deterministic_and_sensitive_to_every_key() {
        let mlkem = valid_mlkem(0x41).into_vec();
        let mldsa = valid_mldsa(0x41).into_vec();
        let a = enrollment_fingerprint(&[1u8; 32], &[2u8; 32], &mlkem, &mldsa);
        let again = enrollment_fingerprint(&[1u8; 32], &[2u8; 32], &mlkem, &mldsa);
        assert_eq!(a, again);

        assert_ne!(
            a,
            enrollment_fingerprint(&[9u8; 32], &[2u8; 32], &mlkem, &mldsa)
        );
        assert_ne!(
            a,
            enrollment_fingerprint(&[1u8; 32], &[9u8; 32], &mlkem, &mldsa)
        );
        assert_ne!(
            a,
            enrollment_fingerprint(&[1u8; 32], &[2u8; 32], &valid_mlkem(0x42), &mldsa)
        );
        assert_ne!(
            a,
            enrollment_fingerprint(&[1u8; 32], &[2u8; 32], &mlkem, &valid_mldsa(0x42))
        );
    }

    #[test]
    fn mldsa_and_mlkem_public_keys_are_validated_on_sign_and_decode() {
        let signing_key = sample_key(17);
        let mut bad_req = sample_request(&signing_key, [9u8; 32]);
        bad_req.mldsa_public = ByteBuf::from(vec![0u8; MLDSA_PUBLIC_KEY_LEN - 1]);
        assert_eq!(
            sign_enrollment_request(&signing_key, bad_req.clone()).err(),
            Some(EnvelopeError::Malformed)
        );
        let bytes = canonical_dag_cbor(&SignedEnrollmentRequest {
            request: bad_req,
            signature: dummy_sig(),
        })
        .unwrap();
        assert_eq!(
            decode_signed_enrollment_request(&bytes),
            Err(EnvelopeError::Malformed)
        );

        let mut bad_mlkem_req = sample_request(&signing_key, [9u8; 32]);
        bad_mlkem_req.mlkem_public = ByteBuf::from(vec![0xffu8; MLKEM_PUBLIC_KEY_LEN]);
        assert_eq!(
            sign_enrollment_request(&signing_key, bad_mlkem_req).err(),
            Some(EnvelopeError::Malformed)
        );

        let mut bad_rot = sample_rotation(0);
        bad_rot.recovery_mldsa_public = ByteBuf::from(vec![0u8; 10]);
        assert_eq!(
            sign_key_rotation(
                &signing_key,
                bad_rot.clone(),
                RotationProof::Genesis {
                    recovery_signing_key: &signing_key
                }
            )
            .err(),
            Some(EnvelopeError::Malformed)
        );
        let bytes = canonical_dag_cbor(&SignedKeyRotation {
            rotation: bad_rot,
            signature: dummy_sig(),
            recovery_anchor: Some(dummy_sig()),
            epoch_link: None,
        })
        .unwrap();
        assert_eq!(
            decode_signed_key_rotation(&bytes),
            Err(EnvelopeError::Malformed)
        );

        let mut bad_grant = sample_grant(&signing_key, 4, vec![]);
        bad_grant.recovery_mldsa_public = ByteBuf::from(vec![0u8; MLDSA_PUBLIC_KEY_LEN + 1]);
        assert_eq!(
            sign_enrollment_grant(&signing_key, bad_grant).err(),
            Some(EnvelopeError::Malformed)
        );
    }

    #[test]
    fn v3_signatures_fail_under_the_v2_domain() {
        let signing_key = sample_key(18);
        let req = sample_request(&signing_key, [9u8; 32]);
        let signed_req = sign_enrollment_request(&signing_key, req.clone()).unwrap();
        let canon = canonical_dag_cbor(&req).unwrap();
        assert_eq!(
            crypto::verify_hybrid_bytes(
                &signing_key.verifying_key(),
                b"threestrands/sync-envelope/enrollment-request-signature/v2",
                &canon,
                &signed_req.signature
            ),
            Err(EnvelopeError::SignatureInvalid)
        );
    }

    fn roster_of(count: usize, mlkem: ByteBuf, mldsa: ByteBuf) -> Vec<RosterEntry> {
        (0..count)
            .map(|index| {
                let mut id = [0u8; 16];
                id[..8].copy_from_slice(&(index as u64).to_be_bytes());
                RosterEntry {
                    device_id: DeviceId::from_bytes(id),
                    ed25519_public: ByteBuf::from(vec![1u8; 32]),
                    x25519_public: ByteBuf::from(vec![2u8; 32]),
                    mlkem_public: mlkem.clone(),
                    mldsa_public: mldsa.clone(),
                    status: "active".to_string(),
                }
            })
            .collect()
    }

    #[test]
    fn roster_size_and_sealed_stanzas_are_bounded_on_sign_and_decode() {
        let signer = sample_key(19);
        let good_mlkem = valid_mlkem(0x61);
        let good_mldsa = valid_mldsa(0x61);

        let mut oversized_grant = sample_grant(&signer, 4, vec![]);
        oversized_grant.roster = roster_of(
            MAX_ROSTER_ENTRIES + 1,
            good_mlkem.clone(),
            good_mldsa.clone(),
        );
        assert_eq!(
            sign_enrollment_grant(&signer, oversized_grant.clone()).unwrap_err(),
            EnvelopeError::LimitExceeded("roster size")
        );
        let grant_bytes = canonical_dag_cbor(&SignedEnrollmentGrant {
            grant: oversized_grant,
            signature: dummy_sig(),
        })
        .unwrap();
        assert_eq!(
            decode_signed_enrollment_grant(&grant_bytes),
            Err(EnvelopeError::LimitExceeded("roster size"))
        );

        let mut oversized_stanzas = sample_rotation(1);
        oversized_stanzas.sealed_stanzas =
            vec![ByteBuf::from(vec![7u8; 8]); MAX_SEALED_STANZAS + 1];
        assert_eq!(
            sign_key_rotation(
                &signer,
                oversized_stanzas.clone(),
                RotationProof::Successor {
                    previous_k_epoch: &[9u8; 32]
                }
            )
            .unwrap_err(),
            EnvelopeError::LimitExceeded("sealed stanza count")
        );
        let rot_bytes = canonical_dag_cbor(&SignedKeyRotation {
            rotation: oversized_stanzas,
            signature: dummy_sig(),
            recovery_anchor: None,
            epoch_link: Some(dummy_sig()),
        })
        .unwrap();
        assert_eq!(
            decode_signed_key_rotation(&rot_bytes),
            Err(EnvelopeError::LimitExceeded("sealed stanza count"))
        );
    }
}
