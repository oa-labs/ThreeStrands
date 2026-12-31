//! Signed (and optionally encrypted) Tier-2 organization channel manifests
//! (`OrgManifestEnvelope` / `OrgManifest`).
//!
//! Security properties:
//! - Encrypt-then-Sign: the Ed25519 signature covers `version`, `org_id`,
//!   `revision`, `encrypted`, and the exact `payload` bytes, and is always
//!   verified *before* rollback checks, AEAD decryption, or `OrgManifest` CBOR
//!   decoding.
//! - Forward compatibility: neither `OrgManifestEnvelope` nor `OrgManifest`
//!   uses `#[serde(deny_unknown_fields)]`, so future builds can add
//!   org-wide settings inside `OrgManifest` without breaking older v1
//!   clients.

use std::collections::HashSet;

use hkdf::Hkdf;
use serde::{Deserialize, Serialize};
use serde_bytes::ByteBuf;
use sha2::Sha256;

use crate::crypto;
use crate::dsa::{
    is_valid_mldsa_public_key, HybridSignature, HybridSigningKey, HybridVerifyingKey,
};
use crate::header::NONCE_LEN;
use crate::ids::Signature;
use crate::limits::{
    MAX_ORG_LOGO_PNG_BYTES, MAX_ORG_MANIFEST_ENVELOPE_BYTES, MAX_ORG_MANIFEST_OAUTH_CLIENTS,
    MAX_ORG_NAME_CHARS, MLDSA_PUBLIC_KEY_LEN, ORG_MLDSA_VERIFY_KEY_HASH_LEN,
};
use crate::org_code::{
    org_mldsa_verify_key_hash, validate_google_oauth, validate_trimmed_text, OrgGoogleOAuth,
    ORG_ID_LEN, ORG_READ_KEY_LEN, ORG_VERIFY_KEY_LEN,
};
use crate::{canonical_dag_cbor, decode_canonical_dag_cbor, SigningKey, VerifyingKey};

pub const ORG_MANIFEST_VERSION: u16 = 1;
pub const ORG_MANIFEST_VERSION_V2: u16 = 2;

const MANIFEST_SIGNATURE_DOMAIN: &[u8] = b"threestrands/org-channel/manifest-signature/v1";
const MANIFEST_SIGNATURE_DOMAIN_V2: &[u8] = b"threestrands/org-channel/manifest-signature/v2";
const MANIFEST_AEAD_KEY_DOMAIN: &[u8] = b"threestrands/org-channel/aead-key/v1";
const MANIFEST_AEAD_AAD_DOMAIN: &[u8] = b"threestrands/org-channel/aead-aad/v1";

/// Inner organization manifest payload published by an admin.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrgManifest {
    pub published_at_ms: i64,
    pub org_name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub google_oauth_clients: Vec<OrgGoogleOAuth>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_verify_key: Option<ByteBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_mldsa_verify_key_hash: Option<ByteBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logo_png: Option<ByteBuf>,
}

/// Signed envelope published at a Tier-2 organization channel's read-only source.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrgManifestEnvelope {
    pub version: u16,
    pub org_id: ByteBuf,
    pub revision: u64,
    pub encrypted: bool,
    pub payload: ByteBuf,
    pub signature: Signature,
}

/// Hybrid Ed25519 + ML-DSA-65 signed envelope (v2) published at a Tier-2
/// organization channel's read-only source.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrgManifestEnvelopeV2 {
    pub version: u16,
    pub org_id: ByteBuf,
    pub revision: u64,
    pub encrypted: bool,
    pub mldsa_verify_key: ByteBuf,
    pub payload: ByteBuf,
    pub signature: HybridSignature,
}

/// Verified, decrypted, and validated organization manifest returned by
/// [`open_org_manifest`] or [`open_org_manifest_v2`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenedOrgManifest {
    pub revision: u64,
    pub encrypted: bool,
    pub manifest: OrgManifest,
}

#[derive(Serialize)]
struct OrgManifestSignedBody<'a> {
    version: u16,
    org_id: &'a ByteBuf,
    revision: u64,
    encrypted: bool,
    payload: &'a ByteBuf,
}

#[derive(Serialize)]
struct OrgManifestSignedBodyV2<'a> {
    version: u16,
    org_id: &'a ByteBuf,
    revision: u64,
    encrypted: bool,
    mldsa_verify_key: &'a ByteBuf,
    payload: &'a ByteBuf,
}

#[derive(Deserialize)]
struct VersionProbe {
    version: u16,
}

#[derive(thiserror::Error, Debug, Clone, PartialEq, Eq)]
pub enum OrgManifestError {
    #[error("The organization manifest is larger than the 256 KB limit.")]
    TooLarge,
    #[error("This organization manifest was published for a newer version of ThreeStrands. Update this app to apply it.")]
    NewerVersion,
    #[error("The organization manifest is malformed.")]
    Malformed,
    #[error("The organization manifest exceeds a limit: {0}")]
    LimitExceeded(&'static str),
    #[error("The organization manifest belongs to a different organization.")]
    OrgIdMismatch,
    #[error("The organization manifest is already up to date.")]
    StaleRevision,
    #[error("The organization manifest revision is older than the last applied revision (possible rollback).")]
    RollbackDetected,
    #[error("The organization manifest signature could not be verified.")]
    SignatureInvalid,
    #[error("This encrypted organization manifest requires the organization read key.")]
    ReadKeyRequired,
    #[error("Could not decrypt the organization manifest.")]
    DecryptionFailed,
}

/// Derives the per-revision AEAD key for encrypted Tier-2 manifests.
pub fn derive_manifest_aead_key(
    read_key: &[u8; ORG_READ_KEY_LEN],
    org_id: &[u8; ORG_ID_LEN],
    revision: u64,
) -> [u8; 32] {
    let hkdf = Hkdf::<Sha256>::new(None, read_key);
    let mut info = Vec::with_capacity(
        MANIFEST_AEAD_KEY_DOMAIN.len() + ORG_ID_LEN + std::mem::size_of::<u64>(),
    );
    info.extend_from_slice(MANIFEST_AEAD_KEY_DOMAIN);
    info.extend_from_slice(org_id);
    info.extend_from_slice(&revision.to_be_bytes());
    let mut out = [0u8; 32];
    hkdf.expand(&info, &mut out)
        .expect("32-byte output is within HKDF-SHA256 expand limit");
    out
}

/// Builds the AEAD associated data binding ciphertext to `org_id` and `revision`.
pub fn manifest_aead_aad(org_id: &[u8; ORG_ID_LEN], revision: u64) -> Vec<u8> {
    let mut aad = Vec::with_capacity(
        MANIFEST_AEAD_AAD_DOMAIN.len() + ORG_ID_LEN + std::mem::size_of::<u64>(),
    );
    aad.extend_from_slice(MANIFEST_AEAD_AAD_DOMAIN);
    aad.extend_from_slice(org_id);
    aad.extend_from_slice(&revision.to_be_bytes());
    aad
}

fn validate_manifest(manifest: &OrgManifest) -> Result<(), OrgManifestError> {
    if manifest.published_at_ms <= 0 {
        return Err(OrgManifestError::Malformed);
    }
    validate_trimmed_text(&manifest.org_name, MAX_ORG_NAME_CHARS, "organization name").map_err(
        |err| match err {
            crate::org_code::OrgCodeError::LimitExceeded(label) => {
                OrgManifestError::LimitExceeded(label)
            }
            _ => OrgManifestError::Malformed,
        },
    )?;
    if manifest.google_oauth_clients.len() > MAX_ORG_MANIFEST_OAUTH_CLIENTS {
        return Err(OrgManifestError::LimitExceeded("Google OAuth client count"));
    }
    let mut seen_ids = HashSet::with_capacity(manifest.google_oauth_clients.len());
    for client in &manifest.google_oauth_clients {
        validate_google_oauth(client).map_err(|err| match err {
            crate::org_code::OrgCodeError::LimitExceeded(label) => {
                OrgManifestError::LimitExceeded(label)
            }
            _ => OrgManifestError::Malformed,
        })?;
        if !seen_ids.insert(&client.client_id) {
            return Err(OrgManifestError::Malformed);
        }
    }
    if manifest
        .logo_png
        .as_ref()
        .is_some_and(|logo| logo.len() > MAX_ORG_LOGO_PNG_BYTES)
    {
        return Err(OrgManifestError::LimitExceeded("organization logo size"));
    }
    if let Some(next_key) = manifest.next_verify_key.as_ref() {
        let bytes: [u8; ORG_VERIFY_KEY_LEN] = next_key
            .as_slice()
            .try_into()
            .map_err(|_| OrgManifestError::Malformed)?;
        VerifyingKey::from_bytes(&bytes).map_err(|_| OrgManifestError::Malformed)?;
    }
    if manifest
        .next_mldsa_verify_key_hash
        .as_ref()
        .is_some_and(|hash| hash.len() != ORG_MLDSA_VERIFY_KEY_HASH_LEN)
    {
        return Err(OrgManifestError::Malformed);
    }
    Ok(())
}

fn validate_manifest_v2(manifest: &OrgManifest) -> Result<(), OrgManifestError> {
    validate_manifest(manifest)?;
    if manifest.next_verify_key.is_some() != manifest.next_mldsa_verify_key_hash.is_some() {
        return Err(OrgManifestError::Malformed);
    }
    Ok(())
}

/// Validates, optionally encrypts, signs, and encodes an [`OrgManifest`] into an
/// [`OrgManifestEnvelope`] using a fresh OS CSPRNG nonce.
pub fn seal_org_manifest(
    signing_key: &SigningKey,
    org_id: [u8; ORG_ID_LEN],
    revision: u64,
    read_key: Option<&[u8; ORG_READ_KEY_LEN]>,
    manifest: &OrgManifest,
) -> Result<Vec<u8>, OrgManifestError> {
    seal_org_manifest_inner(
        signing_key,
        org_id,
        revision,
        read_key,
        manifest,
        crypto::random_nonce(),
    )
}

/// Deterministic [`seal_org_manifest`] variant accepting an explicit 24-byte XChaCha20 nonce
/// (used by frozen golden-vector tests).
#[cfg(any(test, feature = "test-support"))]
pub fn seal_org_manifest_with_nonce(
    signing_key: &SigningKey,
    org_id: [u8; ORG_ID_LEN],
    revision: u64,
    read_key: Option<&[u8; ORG_READ_KEY_LEN]>,
    manifest: &OrgManifest,
    nonce: [u8; NONCE_LEN],
) -> Result<Vec<u8>, OrgManifestError> {
    seal_org_manifest_inner(signing_key, org_id, revision, read_key, manifest, nonce)
}

fn seal_org_manifest_inner(
    signing_key: &SigningKey,
    org_id: [u8; ORG_ID_LEN],
    revision: u64,
    read_key: Option<&[u8; ORG_READ_KEY_LEN]>,
    manifest: &OrgManifest,
    nonce: [u8; NONCE_LEN],
) -> Result<Vec<u8>, OrgManifestError> {
    if revision == 0 {
        return Err(OrgManifestError::Malformed);
    }
    validate_manifest(manifest)?;

    let plaintext = canonical_dag_cbor(manifest).map_err(|_| OrgManifestError::Malformed)?;
    let (encrypted, payload_bytes) = match read_key {
        Some(key) => {
            let aead_key = derive_manifest_aead_key(key, &org_id, revision);
            let aad = manifest_aead_aad(&org_id, revision);
            let ciphertext = crypto::aead_encrypt(&aead_key, &nonce, &aad, &plaintext);
            let mut framed = Vec::with_capacity(NONCE_LEN + ciphertext.len());
            framed.extend_from_slice(&nonce);
            framed.extend_from_slice(&ciphertext);
            (true, framed)
        }
        None => (false, plaintext),
    };

    let org_id_buf = ByteBuf::from(org_id.to_vec());
    let payload_buf = ByteBuf::from(payload_bytes);
    let signed_body = OrgManifestSignedBody {
        version: ORG_MANIFEST_VERSION,
        org_id: &org_id_buf,
        revision,
        encrypted,
        payload: &payload_buf,
    };
    let canonical_signed =
        canonical_dag_cbor(&signed_body).map_err(|_| OrgManifestError::Malformed)?;
    let signature = Signature(crypto::sign_bytes(
        signing_key,
        MANIFEST_SIGNATURE_DOMAIN,
        &canonical_signed,
    ));

    let envelope = OrgManifestEnvelope {
        version: ORG_MANIFEST_VERSION,
        org_id: org_id_buf,
        revision,
        encrypted,
        payload: payload_buf,
        signature,
    };
    let bytes = canonical_dag_cbor(&envelope).map_err(|_| OrgManifestError::Malformed)?;
    if bytes.len() > MAX_ORG_MANIFEST_ENVELOPE_BYTES {
        return Err(OrgManifestError::TooLarge);
    }
    Ok(bytes)
}

/// Verifies, checks monotonic revision, optionally decrypts, and validates a sealed
/// organization manifest envelope.
pub fn open_org_manifest(
    bytes: &[u8],
    expected_org_id: &[u8; ORG_ID_LEN],
    verify_key: &VerifyingKey,
    read_key: Option<&[u8; ORG_READ_KEY_LEN]>,
    last_applied_revision: u64,
) -> Result<OpenedOrgManifest, OrgManifestError> {
    if bytes.len() > MAX_ORG_MANIFEST_ENVELOPE_BYTES {
        return Err(OrgManifestError::TooLarge);
    }
    let probe: VersionProbe =
        decode_canonical_dag_cbor(bytes).map_err(|_| OrgManifestError::Malformed)?;
    if probe.version > ORG_MANIFEST_VERSION {
        return Err(OrgManifestError::NewerVersion);
    }
    if probe.version != ORG_MANIFEST_VERSION {
        return Err(OrgManifestError::Malformed);
    }

    let envelope: OrgManifestEnvelope =
        decode_canonical_dag_cbor(bytes).map_err(|_| OrgManifestError::Malformed)?;
    if envelope.version != ORG_MANIFEST_VERSION || envelope.revision == 0 {
        return Err(OrgManifestError::Malformed);
    }
    if envelope.org_id.len() != ORG_ID_LEN {
        return Err(OrgManifestError::Malformed);
    }
    if envelope.org_id.as_slice() != expected_org_id {
        return Err(OrgManifestError::OrgIdMismatch);
    }

    // Verify signature over the exact raw envelope fields BEFORE rollback checks or decryption.
    let signed_body = OrgManifestSignedBody {
        version: envelope.version,
        org_id: &envelope.org_id,
        revision: envelope.revision,
        encrypted: envelope.encrypted,
        payload: &envelope.payload,
    };
    let canonical_signed =
        canonical_dag_cbor(&signed_body).map_err(|_| OrgManifestError::Malformed)?;
    crypto::verify_bytes(
        verify_key,
        MANIFEST_SIGNATURE_DOMAIN,
        &canonical_signed,
        envelope.signature.as_bytes(),
    )
    .map_err(|_| OrgManifestError::SignatureInvalid)?;

    if envelope.revision == last_applied_revision {
        return Err(OrgManifestError::StaleRevision);
    }
    if envelope.revision < last_applied_revision {
        return Err(OrgManifestError::RollbackDetected);
    }

    let plaintext = if envelope.encrypted {
        let key = read_key.ok_or(OrgManifestError::ReadKeyRequired)?;
        if envelope.payload.len() <= NONCE_LEN {
            return Err(OrgManifestError::Malformed);
        }
        let nonce: [u8; NONCE_LEN] = envelope.payload[..NONCE_LEN]
            .try_into()
            .map_err(|_| OrgManifestError::Malformed)?;
        let aead_key = derive_manifest_aead_key(key, expected_org_id, envelope.revision);
        let aad = manifest_aead_aad(expected_org_id, envelope.revision);
        crypto::aead_decrypt(&aead_key, &nonce, &aad, &envelope.payload[NONCE_LEN..])
            .map_err(|_| OrgManifestError::DecryptionFailed)?
    } else {
        envelope.payload.to_vec()
    };

    let manifest: OrgManifest =
        decode_canonical_dag_cbor(&plaintext).map_err(|_| OrgManifestError::Malformed)?;
    validate_manifest(&manifest)?;

    Ok(OpenedOrgManifest {
        revision: envelope.revision,
        encrypted: envelope.encrypted,
        manifest,
    })
}

/// Validates, optionally encrypts, signs with both Ed25519 and ML-DSA-65, and
/// encodes an [`OrgManifest`] into an [`OrgManifestEnvelopeV2`] using a fresh
/// OS CSPRNG nonce.
pub fn seal_org_manifest_v2(
    signing_key: &HybridSigningKey,
    org_id: [u8; ORG_ID_LEN],
    revision: u64,
    read_key: Option<&[u8; ORG_READ_KEY_LEN]>,
    manifest: &OrgManifest,
) -> Result<Vec<u8>, OrgManifestError> {
    seal_org_manifest_v2_inner(
        signing_key,
        org_id,
        revision,
        read_key,
        manifest,
        crypto::random_nonce(),
    )
}

/// Deterministic [`seal_org_manifest_v2`] variant accepting an explicit
/// 24-byte XChaCha20 nonce (used by frozen golden-vector tests).
#[cfg(any(test, feature = "test-support"))]
pub fn seal_org_manifest_v2_with_nonce(
    signing_key: &HybridSigningKey,
    org_id: [u8; ORG_ID_LEN],
    revision: u64,
    read_key: Option<&[u8; ORG_READ_KEY_LEN]>,
    manifest: &OrgManifest,
    nonce: [u8; NONCE_LEN],
) -> Result<Vec<u8>, OrgManifestError> {
    seal_org_manifest_v2_inner(signing_key, org_id, revision, read_key, manifest, nonce)
}

fn seal_org_manifest_v2_inner(
    signing_key: &HybridSigningKey,
    org_id: [u8; ORG_ID_LEN],
    revision: u64,
    read_key: Option<&[u8; ORG_READ_KEY_LEN]>,
    manifest: &OrgManifest,
    nonce: [u8; NONCE_LEN],
) -> Result<Vec<u8>, OrgManifestError> {
    if revision == 0 {
        return Err(OrgManifestError::Malformed);
    }
    validate_manifest_v2(manifest)?;

    let plaintext = canonical_dag_cbor(manifest).map_err(|_| OrgManifestError::Malformed)?;
    let (encrypted, payload_bytes) = match read_key {
        Some(key) => {
            let aead_key = derive_manifest_aead_key(key, &org_id, revision);
            let aad = manifest_aead_aad(&org_id, revision);
            let ciphertext = crypto::aead_encrypt(&aead_key, &nonce, &aad, &plaintext);
            let mut framed = Vec::with_capacity(NONCE_LEN + ciphertext.len());
            framed.extend_from_slice(&nonce);
            framed.extend_from_slice(&ciphertext);
            (true, framed)
        }
        None => (false, plaintext),
    };

    let org_id_buf = ByteBuf::from(org_id.to_vec());
    let mldsa_verify_key = ByteBuf::from(signing_key.verifying_key().mldsa_bytes().to_vec());
    let payload_buf = ByteBuf::from(payload_bytes);
    let signed_body = OrgManifestSignedBodyV2 {
        version: ORG_MANIFEST_VERSION_V2,
        org_id: &org_id_buf,
        revision,
        encrypted,
        mldsa_verify_key: &mldsa_verify_key,
        payload: &payload_buf,
    };
    let canonical_signed =
        canonical_dag_cbor(&signed_body).map_err(|_| OrgManifestError::Malformed)?;
    let signature =
        crypto::sign_hybrid_bytes(signing_key, MANIFEST_SIGNATURE_DOMAIN_V2, &canonical_signed);

    let envelope = OrgManifestEnvelopeV2 {
        version: ORG_MANIFEST_VERSION_V2,
        org_id: org_id_buf,
        revision,
        encrypted,
        mldsa_verify_key,
        payload: payload_buf,
        signature,
    };
    let bytes = canonical_dag_cbor(&envelope).map_err(|_| OrgManifestError::Malformed)?;
    if bytes.len() > MAX_ORG_MANIFEST_ENVELOPE_BYTES {
        return Err(OrgManifestError::TooLarge);
    }
    Ok(bytes)
}

/// Verifies a hybrid Ed25519 + ML-DSA-65 signed v2 organization manifest
/// envelope, refusing v1 downgrade envelopes. Both signature halves and the
/// pinned ML-DSA verifying-key hash are verified before rollback checks or
/// AEAD decryption.
pub fn open_org_manifest_v2(
    bytes: &[u8],
    expected_org_id: &[u8; ORG_ID_LEN],
    verify_key: &VerifyingKey,
    expected_mldsa_verify_key_hash: &[u8; ORG_MLDSA_VERIFY_KEY_HASH_LEN],
    read_key: Option<&[u8; ORG_READ_KEY_LEN]>,
    last_applied_revision: u64,
) -> Result<OpenedOrgManifest, OrgManifestError> {
    if bytes.len() > MAX_ORG_MANIFEST_ENVELOPE_BYTES {
        return Err(OrgManifestError::TooLarge);
    }
    let probe: VersionProbe =
        decode_canonical_dag_cbor(bytes).map_err(|_| OrgManifestError::Malformed)?;
    if probe.version > ORG_MANIFEST_VERSION_V2 {
        return Err(OrgManifestError::NewerVersion);
    }
    if probe.version != ORG_MANIFEST_VERSION_V2 {
        return Err(OrgManifestError::Malformed);
    }

    let envelope: OrgManifestEnvelopeV2 =
        decode_canonical_dag_cbor(bytes).map_err(|_| OrgManifestError::Malformed)?;
    if envelope.version != ORG_MANIFEST_VERSION_V2 || envelope.revision == 0 {
        return Err(OrgManifestError::Malformed);
    }
    if envelope.org_id.len() != ORG_ID_LEN {
        return Err(OrgManifestError::Malformed);
    }
    if envelope.org_id.as_slice() != expected_org_id {
        return Err(OrgManifestError::OrgIdMismatch);
    }

    let mldsa_key: [u8; MLDSA_PUBLIC_KEY_LEN] = envelope
        .mldsa_verify_key
        .as_slice()
        .try_into()
        .map_err(|_| OrgManifestError::Malformed)?;
    if !is_valid_mldsa_public_key(&mldsa_key) {
        return Err(OrgManifestError::Malformed);
    }
    if org_mldsa_verify_key_hash(&mldsa_key) != *expected_mldsa_verify_key_hash {
        return Err(OrgManifestError::SignatureInvalid);
    }
    let hybrid_vk = HybridVerifyingKey::from_parts(*verify_key, mldsa_key)
        .map_err(|_| OrgManifestError::Malformed)?;

    // Verify BOTH signature halves over the exact raw envelope fields BEFORE
    // rollback checks or decryption.
    let signed_body = OrgManifestSignedBodyV2 {
        version: envelope.version,
        org_id: &envelope.org_id,
        revision: envelope.revision,
        encrypted: envelope.encrypted,
        mldsa_verify_key: &envelope.mldsa_verify_key,
        payload: &envelope.payload,
    };
    let canonical_signed =
        canonical_dag_cbor(&signed_body).map_err(|_| OrgManifestError::Malformed)?;
    crypto::verify_hybrid_bytes(
        &hybrid_vk,
        MANIFEST_SIGNATURE_DOMAIN_V2,
        &canonical_signed,
        &envelope.signature,
    )
    .map_err(|_| OrgManifestError::SignatureInvalid)?;

    if envelope.revision == last_applied_revision {
        return Err(OrgManifestError::StaleRevision);
    }
    if envelope.revision < last_applied_revision {
        return Err(OrgManifestError::RollbackDetected);
    }

    let plaintext = if envelope.encrypted {
        let key = read_key.ok_or(OrgManifestError::ReadKeyRequired)?;
        if envelope.payload.len() <= NONCE_LEN {
            return Err(OrgManifestError::Malformed);
        }
        let nonce: [u8; NONCE_LEN] = envelope.payload[..NONCE_LEN]
            .try_into()
            .map_err(|_| OrgManifestError::Malformed)?;
        let aead_key = derive_manifest_aead_key(key, expected_org_id, envelope.revision);
        let aad = manifest_aead_aad(expected_org_id, envelope.revision);
        crypto::aead_decrypt(&aead_key, &nonce, &aad, &envelope.payload[NONCE_LEN..])
            .map_err(|_| OrgManifestError::DecryptionFailed)?
    } else {
        envelope.payload.to_vec()
    };

    let manifest: OrgManifest =
        decode_canonical_dag_cbor(&plaintext).map_err(|_| OrgManifestError::Malformed)?;
    validate_manifest_v2(&manifest)?;

    Ok(OpenedOrgManifest {
        revision: envelope.revision,
        encrypted: envelope.encrypted,
        manifest,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_oauth(suffix: &str) -> OrgGoogleOAuth {
        OrgGoogleOAuth {
            client_id: format!("client-{suffix}.apps.googleusercontent.com"),
            client_secret: format!("GOCSPX-secret-{suffix}"),
            project_id: Some(format!("proj-{suffix}")),
            display_name: Some(format!("Acme {suffix}")),
            domains: vec!["acme.example".to_string()],
        }
    }

    fn sample_manifest(next_verify_key: Option<&VerifyingKey>) -> OrgManifest {
        OrgManifest {
            published_at_ms: 1_800_000_000_000,
            org_name: "Acme Corp".to_string(),
            google_oauth_clients: vec![sample_oauth("1")],
            next_verify_key: next_verify_key.map(|k| ByteBuf::from(k.to_bytes().to_vec())),
            next_mldsa_verify_key_hash: None,
            logo_png: None,
        }
    }

    #[test]
    fn signs_optional_logo_bytes_and_enforces_the_wire_limit() {
        let org_id = [0x24; ORG_ID_LEN];
        let key = SigningKey::from_bytes(&[0x11; 32]);
        let mut manifest = sample_manifest(None);
        manifest.logo_png = Some(ByteBuf::from(vec![1; MAX_ORG_LOGO_PNG_BYTES]));
        let bytes = seal_org_manifest(&key, org_id, 1, None, &manifest).unwrap();
        let opened = open_org_manifest(&bytes, &org_id, &key.verifying_key(), None, 0).unwrap();
        assert_eq!(opened.manifest.logo_png, manifest.logo_png);

        manifest.logo_png = Some(ByteBuf::from(vec![1; MAX_ORG_LOGO_PNG_BYTES + 1]));
        assert_eq!(
            seal_org_manifest(&key, org_id, 2, None, &manifest).unwrap_err(),
            OrgManifestError::LimitExceeded("organization logo size"),
        );
    }

    #[test]
    fn round_trips_plaintext_and_encrypted_and_supports_key_rotation() {
        let org_id = [0x24; ORG_ID_LEN];
        let key_1 = SigningKey::from_bytes(&[0x11; 32]);
        let key_2 = SigningKey::from_bytes(&[0x22; 32]);
        let read_key = [0x33; ORG_READ_KEY_LEN];

        // Revision 1 (plaintext, announces rotation to key_2).
        let manifest_1 = sample_manifest(Some(&key_2.verifying_key()));
        let bytes_1 = seal_org_manifest(&key_1, org_id, 1, None, &manifest_1).unwrap();
        let opened_1 =
            open_org_manifest(&bytes_1, &org_id, &key_1.verifying_key(), None, 0).unwrap();
        assert_eq!(opened_1.revision, 1);
        assert!(!opened_1.encrypted);
        assert_eq!(opened_1.manifest, manifest_1);

        // Revision 2 (encrypted, signed with rotated key_2).
        let manifest_2 = OrgManifest {
            published_at_ms: 1_800_000_100_000,
            org_name: "Acme Corp".to_string(),
            google_oauth_clients: vec![sample_oauth("2")],
            next_verify_key: None,
            next_mldsa_verify_key_hash: None,
            logo_png: None,
        };
        let bytes_2 = seal_org_manifest(&key_2, org_id, 2, Some(&read_key), &manifest_2).unwrap();
        let opened_2 = open_org_manifest(
            &bytes_2,
            &org_id,
            &key_2.verifying_key(),
            Some(&read_key),
            opened_1.revision,
        )
        .unwrap();
        assert_eq!(opened_2.revision, 2);
        assert!(opened_2.encrypted);
        assert_eq!(opened_2.manifest, manifest_2);
    }

    #[test]
    fn forward_compatible_additive_manifest_fields_verify_and_decode_cleanly() {
        #[derive(Serialize)]
        struct FutureOrgManifest {
            published_at_ms: i64,
            org_name: String,
            google_oauth_clients: Vec<OrgGoogleOAuth>,
            future_caldav_default: String,
        }

        let org_id = [0x55; ORG_ID_LEN];
        let signing_key = SigningKey::from_bytes(&[0x44; 32]);
        let future_manifest = FutureOrgManifest {
            published_at_ms: 1_800_000_000_000,
            org_name: "Future Org".to_string(),
            google_oauth_clients: vec![sample_oauth("future")],
            future_caldav_default: "https://caldav.future.example".to_string(),
        };
        let payload = ByteBuf::from(canonical_dag_cbor(&future_manifest).unwrap());
        let org_id_buf = ByteBuf::from(org_id.to_vec());
        let signed = OrgManifestSignedBody {
            version: ORG_MANIFEST_VERSION,
            org_id: &org_id_buf,
            revision: 1,
            encrypted: false,
            payload: &payload,
        };
        let signature = Signature(crypto::sign_bytes(
            &signing_key,
            MANIFEST_SIGNATURE_DOMAIN,
            &canonical_dag_cbor(&signed).unwrap(),
        ));
        let envelope = OrgManifestEnvelope {
            version: ORG_MANIFEST_VERSION,
            org_id: org_id_buf,
            revision: 1,
            encrypted: false,
            payload,
            signature,
        };
        let bytes = canonical_dag_cbor(&envelope).unwrap();

        let opened =
            open_org_manifest(&bytes, &org_id, &signing_key.verifying_key(), None, 0).unwrap();
        assert_eq!(opened.manifest.org_name, "Future Org");
        assert_eq!(
            opened.manifest.google_oauth_clients[0].client_id,
            "client-future.apps.googleusercontent.com"
        );
    }

    #[test]
    fn rejects_tampering_rollback_stale_wrong_keys_and_invalid_contents() {
        let org_id = [0x77; ORG_ID_LEN];
        let other_org_id = [0x88; ORG_ID_LEN];
        let key = SigningKey::from_bytes(&[0x12; 32]);
        let wrong_key = SigningKey::from_bytes(&[0x13; 32]);
        let read_key = [0x34; ORG_READ_KEY_LEN];
        let wrong_read_key = [0x35; ORG_READ_KEY_LEN];

        let manifest = sample_manifest(None);
        let bytes = seal_org_manifest(&key, org_id, 5, Some(&read_key), &manifest).unwrap();

        // Wrong org ID, wrong verify key, missing read key, wrong read key.
        assert_eq!(
            open_org_manifest(
                &bytes,
                &other_org_id,
                &key.verifying_key(),
                Some(&read_key),
                0
            ),
            Err(OrgManifestError::OrgIdMismatch)
        );
        assert_eq!(
            open_org_manifest(
                &bytes,
                &org_id,
                &wrong_key.verifying_key(),
                Some(&read_key),
                0
            ),
            Err(OrgManifestError::SignatureInvalid)
        );
        assert_eq!(
            open_org_manifest(&bytes, &org_id, &key.verifying_key(), None, 0),
            Err(OrgManifestError::ReadKeyRequired)
        );
        assert_eq!(
            open_org_manifest(
                &bytes,
                &org_id,
                &key.verifying_key(),
                Some(&wrong_read_key),
                0
            ),
            Err(OrgManifestError::DecryptionFailed)
        );

        // Stale & rollback checks.
        assert_eq!(
            open_org_manifest(&bytes, &org_id, &key.verifying_key(), Some(&read_key), 5),
            Err(OrgManifestError::StaleRevision)
        );
        assert_eq!(
            open_org_manifest(&bytes, &org_id, &key.verifying_key(), Some(&read_key), 6),
            Err(OrgManifestError::RollbackDetected)
        );

        // Forged payload fails SignatureInvalid even if revision would look stale!
        let mut forged: OrgManifestEnvelope = decode_canonical_dag_cbor(&bytes).unwrap();
        forged.payload.push(0xff);
        let forged_bytes = canonical_dag_cbor(&forged).unwrap();
        assert_eq!(
            open_org_manifest(
                &forged_bytes,
                &org_id,
                &key.verifying_key(),
                Some(&read_key),
                5
            ),
            Err(OrgManifestError::SignatureInvalid)
        );

        // Newer version check.
        #[derive(Serialize)]
        struct V3 {
            version: u16,
        }
        let v3_bytes = canonical_dag_cbor(&V3 { version: 3 }).unwrap();
        assert_eq!(
            open_org_manifest(&v3_bytes, &org_id, &key.verifying_key(), None, 0),
            Err(OrgManifestError::NewerVersion)
        );
        assert_eq!(
            open_org_manifest_v2(
                &v3_bytes,
                &org_id,
                &key.verifying_key(),
                &[0u8; ORG_MLDSA_VERIFY_KEY_HASH_LEN],
                None,
                0
            ),
            Err(OrgManifestError::NewerVersion)
        );

        // Oversized check.
        let huge = vec![0u8; MAX_ORG_MANIFEST_ENVELOPE_BYTES + 1];
        assert_eq!(
            open_org_manifest(&huge, &org_id, &key.verifying_key(), None, 0),
            Err(OrgManifestError::TooLarge)
        );

        // Duplicate client_ids rejected on seal.
        let mut dup = manifest.clone();
        dup.google_oauth_clients.push(sample_oauth("1"));
        assert_eq!(
            seal_org_manifest(&key, org_id, 6, None, &dup),
            Err(OrgManifestError::Malformed)
        );
    }

    #[test]
    fn v2_hybrid_manifest_round_trips_rotates_and_refuses_downgrade_or_half_tamper() {
        let org_id = [0x91; ORG_ID_LEN];
        let key_1 = HybridSigningKey::from_parts(SigningKey::from_bytes(&[0x11; 32]), [0x41; 32]);
        let key_2 = HybridSigningKey::from_parts(SigningKey::from_bytes(&[0x22; 32]), [0x42; 32]);
        let hash_1 = org_mldsa_verify_key_hash(key_1.verifying_key().mldsa_bytes());
        let hash_2 = org_mldsa_verify_key_hash(key_2.verifying_key().mldsa_bytes());
        let read_key = [0x33; ORG_READ_KEY_LEN];

        // Paired rotation works.
        let manifest_1 = OrgManifest {
            published_at_ms: 1_800_000_000_000,
            org_name: "Hybrid Corp".to_string(),
            google_oauth_clients: vec![sample_oauth("h1")],
            next_verify_key: Some(ByteBuf::from(
                key_2.verifying_key().ed25519().to_bytes().to_vec(),
            )),
            next_mldsa_verify_key_hash: Some(ByteBuf::from(hash_2.to_vec())),
            logo_png: None,
        };
        let bytes_1 =
            seal_org_manifest_v2(&key_1, org_id, 1, Some(&read_key), &manifest_1).unwrap();
        let opened_1 = open_org_manifest_v2(
            &bytes_1,
            &org_id,
            key_1.verifying_key().ed25519(),
            &hash_1,
            Some(&read_key),
            0,
        )
        .unwrap();
        assert_eq!(opened_1.revision, 1);
        assert!(opened_1.encrypted);
        assert_eq!(opened_1.manifest, manifest_1);

        // Wrong ML-DSA hash fails SignatureInvalid.
        assert_eq!(
            open_org_manifest_v2(
                &bytes_1,
                &org_id,
                key_1.verifying_key().ed25519(),
                &hash_2,
                Some(&read_key),
                0,
            ),
            Err(OrgManifestError::SignatureInvalid)
        );

        // Flipping Ed25519 half fails SignatureInvalid.
        let mut ed_tampered: OrgManifestEnvelopeV2 = decode_canonical_dag_cbor(&bytes_1).unwrap();
        let mut sig = *ed_tampered.signature.as_bytes();
        sig[0] ^= 1;
        ed_tampered.signature = HybridSignature::from_bytes(sig);
        let ed_tampered_bytes = canonical_dag_cbor(&ed_tampered).unwrap();
        assert_eq!(
            open_org_manifest_v2(
                &ed_tampered_bytes,
                &org_id,
                key_1.verifying_key().ed25519(),
                &hash_1,
                Some(&read_key),
                0,
            ),
            Err(OrgManifestError::SignatureInvalid)
        );

        // Flipping ML-DSA half fails SignatureInvalid.
        let mut ml_tampered: OrgManifestEnvelopeV2 = decode_canonical_dag_cbor(&bytes_1).unwrap();
        let mut sig = *ml_tampered.signature.as_bytes();
        sig[64] ^= 1;
        ml_tampered.signature = HybridSignature::from_bytes(sig);
        let ml_tampered_bytes = canonical_dag_cbor(&ml_tampered).unwrap();
        assert_eq!(
            open_org_manifest_v2(
                &ml_tampered_bytes,
                &org_id,
                key_1.verifying_key().ed25519(),
                &hash_1,
                Some(&read_key),
                0,
            ),
            Err(OrgManifestError::SignatureInvalid)
        );

        // v1 envelope is refused by open_org_manifest_v2 (no downgrade).
        let v1_bytes = seal_org_manifest(
            key_1.ed25519(),
            org_id,
            2,
            Some(&read_key),
            &sample_manifest(None),
        )
        .unwrap();
        assert_eq!(
            open_org_manifest_v2(
                &v1_bytes,
                &org_id,
                key_1.verifying_key().ed25519(),
                &hash_1,
                Some(&read_key),
                0,
            ),
            Err(OrgManifestError::Malformed)
        );

        // Unpaired rotation keys are refused on v2 seal.
        let mut only_ed = manifest_1.clone();
        only_ed.next_mldsa_verify_key_hash = None;
        assert_eq!(
            seal_org_manifest_v2(&key_1, org_id, 3, None, &only_ed),
            Err(OrgManifestError::Malformed)
        );
        let mut only_ml = manifest_1;
        only_ml.next_verify_key = None;
        assert_eq!(
            seal_org_manifest_v2(&key_1, org_id, 3, None, &only_ml),
            Err(OrgManifestError::Malformed)
        );
    }
}
