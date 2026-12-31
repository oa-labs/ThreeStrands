//! AEAD encryption and device signatures. This module is pure key
//! material in, bytes out: it does not store, generate, seal, or rotate
//! epoch or device keys. That is the key hierarchy's job (a later phase).

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use ed25519_dalek::{Signature as EdSignature, Signer, SigningKey, Verifier, VerifyingKey};
use hkdf::Hkdf;
use rand::rand_core::UnwrapErr;
use rand::rngs::SysRng;
use rand::Rng;
use sha2::{Digest, Sha256};
use x25519_dalek::{PublicKey as X25519PublicKey, StaticSecret as X25519StaticSecret};

use crate::dsa::{
    mldsa_sign_deterministic, mldsa_verify, HybridSignature, HybridSigningKey, HybridVerifyingKey,
};
use crate::error::EnvelopeError;
use crate::header::NONCE_LEN;
use crate::kem::{
    mlkem_decapsulate, mlkem_encapsulate, mlkem_encapsulation_key_from_seed, KemRecipient,
};
use crate::limits::{
    MLDSA_SEED_LEN, MLKEM_CIPHERTEXT_LEN, MLKEM_PUBLIC_KEY_LEN, MLKEM_SEED_LEN,
    MLKEM_SHARED_SECRET_LEN, SEALED_BOX_V2_VERSION,
};

const EPOCH_KEY_HKDF_DOMAIN: &[u8] = b"threestrands/sync-envelope/epoch-key/v1";
const EPOCH_LINK_KEY_HKDF_DOMAIN: &[u8] = b"threestrands/sync-envelope/epoch-link-key/v1";
const EPOCH_LINK_MLDSA_HKDF_DOMAIN: &[u8] = b"threestrands/sync-envelope/epoch-link-mldsa65/v1";
/// HKDF info prefix and AEAD associated data for the hybrid sealed box.
/// Both are the same fixed domain string; the HKDF info continues with the
/// ephemeral key, the recipient's X25519 key, the ML-KEM ciphertext, and a
/// hash of the recipient's ML-KEM encapsulation key.
const SEALED_BOX_V2_DOMAIN: &[u8] = b"threestrands/sync-envelope/sealed-box/v2";

/// Fixed header length of a hybrid sealed box: version byte, ephemeral
/// X25519 public key, ML-KEM ciphertext, and nonce. The ciphertext and its
/// 16-byte tag follow.
const SEALED_BOX_V2_HEADER_LEN: usize = 1 + 32 + MLKEM_CIPHERTEXT_LEN + NONCE_LEN;

/// Derives the concrete per-epoch AEAD key from the raw `K_epoch` secret,
/// domain-separated by the fixed HKDF info string, the key epoch number, and
/// the stable sync-space id. The raw `K_epoch` value is never used directly
/// as an AEAD key.
pub fn derive_epoch_aead_key(k_epoch: &[u8; 32], sync_space_id: &[u8], key_epoch: u32) -> [u8; 32] {
    let hkdf = Hkdf::<Sha256>::new(None, k_epoch);
    let mut info = Vec::with_capacity(EPOCH_KEY_HKDF_DOMAIN.len() + 4 + sync_space_id.len());
    info.extend_from_slice(EPOCH_KEY_HKDF_DOMAIN);
    info.extend_from_slice(&key_epoch.to_be_bytes());
    info.extend_from_slice(sync_space_id);
    let mut out = [0u8; 32];
    hkdf.expand(&info, &mut out)
        .expect("32-byte output is within HKDF-SHA256's expand limit");
    out
}

/// Derives the Ed25519 key that proves possession of the raw `K_epoch` of
/// `key_epoch`: HKDF-SHA256 over `k_epoch` with `info` = a fixed domain
/// string followed by `key_epoch` as a big-endian `u32`. A rotation to
/// `key_epoch + 1` is signed with it (see
/// [`crate::enrollment::sign_key_rotation`]), and anyone who holds the same
/// `K_epoch` derives the same public key to check it. The domain differs
/// from [`derive_epoch_aead_key`]'s, so the two never share key material.
pub(crate) fn derive_epoch_link_signing_key(k_epoch: &[u8; 32], key_epoch: u32) -> SigningKey {
    let hkdf = Hkdf::<Sha256>::new(None, k_epoch);
    let mut info = Vec::with_capacity(EPOCH_LINK_KEY_HKDF_DOMAIN.len() + 4);
    info.extend_from_slice(EPOCH_LINK_KEY_HKDF_DOMAIN);
    info.extend_from_slice(&key_epoch.to_be_bytes());
    let mut out = [0u8; 32];
    hkdf.expand(&info, &mut out)
        .expect("32-byte output is within HKDF-SHA256's expand limit");
    SigningKey::from_bytes(&out)
}

/// Derives the hybrid Ed25519 + ML-DSA-65 key that proves possession of the
/// raw `K_epoch` of `key_epoch` for Protocol 6 rotation links.
pub(crate) fn derive_epoch_link_hybrid_signing_key(
    k_epoch: &[u8; 32],
    key_epoch: u32,
) -> HybridSigningKey {
    let ed25519 = derive_epoch_link_signing_key(k_epoch, key_epoch);
    let hkdf = Hkdf::<Sha256>::new(None, k_epoch);
    let mut info = Vec::with_capacity(EPOCH_LINK_MLDSA_HKDF_DOMAIN.len() + 4);
    info.extend_from_slice(EPOCH_LINK_MLDSA_HKDF_DOMAIN);
    info.extend_from_slice(&key_epoch.to_be_bytes());
    let mut mldsa_seed = [0u8; MLDSA_SEED_LEN];
    hkdf.expand(&info, &mut mldsa_seed)
        .expect("32-byte output is within HKDF-SHA256's expand limit");
    HybridSigningKey::from_parts(ed25519, mldsa_seed)
}

/// The operating system's CSPRNG, for key material, nonces, and salts.
/// Like rand 0.8's `OsRng`, it panics if the OS cannot supply randomness
/// rather than handing back weaker bytes.
pub fn os_rng() -> UnwrapErr<SysRng> {
    UnwrapErr(SysRng)
}

/// Draws a fresh random nonce from the OS CSPRNG. Callers that need a
/// crash-safe, reproducible re-encryption (see the local-persistence
/// contract) must persist the nonce they used and supply it back on retry
/// rather than calling this again.
pub fn random_nonce() -> [u8; NONCE_LEN] {
    let mut nonce = [0u8; NONCE_LEN];
    os_rng().fill_bytes(&mut nonce);
    nonce
}

pub fn aead_encrypt(
    key: &[u8; 32],
    nonce: &[u8; NONCE_LEN],
    aad: &[u8],
    plaintext: &[u8],
) -> Vec<u8> {
    let cipher = XChaCha20Poly1305::new(&Key::from(*key));
    cipher
        .encrypt(
            &XNonce::from(*nonce),
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .expect("XChaCha20-Poly1305 encryption over an in-memory buffer cannot fail")
}

pub fn aead_decrypt(
    key: &[u8; 32],
    nonce: &[u8; NONCE_LEN],
    aad: &[u8],
    ciphertext_and_tag: &[u8],
) -> Result<Vec<u8>, EnvelopeError> {
    let cipher = XChaCha20Poly1305::new(&Key::from(*key));
    cipher
        .decrypt(
            &XNonce::from(*nonce),
            Payload {
                msg: ciphertext_and_tag,
                aad,
            },
        )
        .map_err(|_| EnvelopeError::DecryptionFailed)
}

/// Signs `domain || message_id || canonical_unsigned_body`. The domain names
/// the object kind (see `crate::object_signature_domain`), so a signature
/// over one kind of sealed object can never verify as another.
/// `canonical_unsigned_body` is the canonical DAG-CBOR encoding of the
/// object's body without its signature.
#[cfg(test)]
pub fn sign_object(
    signing_key: &SigningKey,
    domain: &[u8],
    message_id: &[u8; 8],
    canonical_unsigned_body: &[u8],
) -> [u8; 64] {
    let preimage = signing_preimage(domain, message_id, canonical_unsigned_body);
    signing_key.sign(&preimage).to_bytes()
}

#[cfg(test)]
pub fn verify_object(
    verifying_key: &VerifyingKey,
    domain: &[u8],
    message_id: &[u8; 8],
    canonical_unsigned_body: &[u8],
    signature: &[u8; 64],
) -> Result<(), EnvelopeError> {
    let preimage = signing_preimage(domain, message_id, canonical_unsigned_body);
    let signature = EdSignature::from_bytes(signature);
    verifying_key
        .verify(&preimage, &signature)
        .map_err(|_| EnvelopeError::SignatureInvalid)
}

/// Signs arbitrary canonical bytes under a caller-chosen fixed domain,
/// separate from the sealed-object signature domains. Used for protocol objects that
/// are not [`crate::SyncEvent`]s but still need a device signature over
/// their canonical DAG-CBOR encoding, such as a signed device head.
pub fn sign_bytes(signing_key: &SigningKey, domain: &[u8], canonical_body: &[u8]) -> [u8; 64] {
    let mut preimage = Vec::with_capacity(domain.len() + canonical_body.len());
    preimage.extend_from_slice(domain);
    preimage.extend_from_slice(canonical_body);
    signing_key.sign(&preimage).to_bytes()
}

pub fn verify_bytes(
    verifying_key: &VerifyingKey,
    domain: &[u8],
    canonical_body: &[u8],
    signature: &[u8; 64],
) -> Result<(), EnvelopeError> {
    let mut preimage = Vec::with_capacity(domain.len() + canonical_body.len());
    preimage.extend_from_slice(domain);
    preimage.extend_from_slice(canonical_body);
    let signature = EdSignature::from_bytes(signature);
    verifying_key
        .verify(&preimage, &signature)
        .map_err(|_| EnvelopeError::SignatureInvalid)
}

/// Signs `domain || message_id || canonical_unsigned_body` with both Ed25519
/// and ML-DSA-65.
pub fn sign_hybrid_object(
    signing_key: &HybridSigningKey,
    domain: &[u8],
    message_id: &[u8; 8],
    canonical_unsigned_body: &[u8],
) -> HybridSignature {
    let preimage = signing_preimage(domain, message_id, canonical_unsigned_body);
    let ed = signing_key.ed25519().sign(&preimage).to_bytes();
    let ml = mldsa_sign_deterministic(signing_key.mldsa_seed(), &preimage);
    HybridSignature::from_parts(ed, ml)
}

/// Verifies both the Ed25519 and ML-DSA-65 halves of a hybrid object
/// signature. Fails closed if either half is invalid.
pub fn verify_hybrid_object(
    verifying_key: &HybridVerifyingKey,
    domain: &[u8],
    message_id: &[u8; 8],
    canonical_unsigned_body: &[u8],
    signature: &HybridSignature,
) -> Result<(), EnvelopeError> {
    let preimage = signing_preimage(domain, message_id, canonical_unsigned_body);
    let ed = EdSignature::from_bytes(signature.ed25519_bytes());
    verifying_key
        .ed25519()
        .verify(&preimage, &ed)
        .map_err(|_| EnvelopeError::SignatureInvalid)?;
    if !mldsa_verify(
        verifying_key.mldsa_bytes(),
        &preimage,
        signature.mldsa_bytes(),
    ) {
        return Err(EnvelopeError::SignatureInvalid);
    }
    Ok(())
}

/// Signs `domain || canonical_body` with both Ed25519 and ML-DSA-65.
pub fn sign_hybrid_bytes(
    signing_key: &HybridSigningKey,
    domain: &[u8],
    canonical_body: &[u8],
) -> HybridSignature {
    let mut preimage = Vec::with_capacity(domain.len() + canonical_body.len());
    preimage.extend_from_slice(domain);
    preimage.extend_from_slice(canonical_body);
    let ed = signing_key.ed25519().sign(&preimage).to_bytes();
    let ml = mldsa_sign_deterministic(signing_key.mldsa_seed(), &preimage);
    HybridSignature::from_parts(ed, ml)
}

/// Verifies both the Ed25519 and ML-DSA-65 halves of a hybrid signature over
/// `domain || canonical_body`. Fails closed if either half is invalid.
pub fn verify_hybrid_bytes(
    verifying_key: &HybridVerifyingKey,
    domain: &[u8],
    canonical_body: &[u8],
    signature: &HybridSignature,
) -> Result<(), EnvelopeError> {
    let mut preimage = Vec::with_capacity(domain.len() + canonical_body.len());
    preimage.extend_from_slice(domain);
    preimage.extend_from_slice(canonical_body);
    let ed = EdSignature::from_bytes(signature.ed25519_bytes());
    verifying_key
        .ed25519()
        .verify(&preimage, &ed)
        .map_err(|_| EnvelopeError::SignatureInvalid)?;
    if !mldsa_verify(
        verifying_key.mldsa_bytes(),
        &preimage,
        signature.mldsa_bytes(),
    ) {
        return Err(EnvelopeError::SignatureInvalid);
    }
    Ok(())
}

/// Seals `plaintext` to `recipient` using an anonymous, hybrid (X25519 +
/// ML-KEM-768) sealed box: a fresh ephemeral X25519 key, ML-KEM-768
/// encapsulation to the recipient's seed-derived key, a combiner KDF over
/// both shared secrets bound to the ephemeral key, the recipient's X25519
/// key, the ML-KEM ciphertext, and a hash of the recipient's ML-KEM
/// encapsulation key, and XChaCha20-Poly1305. The wire format is
/// `0x02 || ephemeral_public(32) || mlkem_ciphertext(1088) || nonce(24) ||
/// ciphertext_and_tag`. There is no recipient identifier in the output — per
/// the key hierarchy's "recipient stanzas are anonymous" rule, a holder of
/// a candidate secret must call [`try_open_sealed_box`] and see whether it
/// opens.
///
/// Returns `None` if the recipient's public halves cannot establish a box:
/// a non-contributory X25519 shared secret (a low-order recipient key) or
/// an invalid ML-KEM encapsulation key. Those keys can arrive from a device
/// that is not yet trusted (an enrollment request), so refusing must never
/// panic, and sealing must never emit a box nobody can open.
pub fn seal_to_recipient(recipient: &KemRecipient, plaintext: &[u8]) -> Option<Vec<u8>> {
    let mut ephemeral_seed = [0u8; 32];
    os_rng().fill_bytes(&mut ephemeral_seed);
    let mut kem_randomness = [0u8; 32];
    os_rng().fill_bytes(&mut kem_randomness);
    let nonce = random_nonce();
    seal_to_recipient_with(recipient, plaintext, ephemeral_seed, kem_randomness, nonce)
}

/// [`seal_to_recipient`] with caller-supplied randomness, so tests can seal
/// deterministically (for example to freeze a golden vector).
/// `ephemeral_seed` and `kem_randomness` must be uniform random bytes
/// whenever the output matters; reusing them reuses the ephemeral key and
/// the box nonce with catastrophic consequences for confidentiality.
pub(crate) fn seal_to_recipient_with(
    recipient: &KemRecipient,
    plaintext: &[u8],
    ephemeral_seed: [u8; 32],
    kem_randomness: [u8; 32],
    nonce: [u8; NONCE_LEN],
) -> Option<Vec<u8>> {
    // A StaticSecret is the same clamped scalar an EphemeralSecret would
    // hold, so this is wire-identical while allowing fixed seeds.
    let ephemeral_secret = X25519StaticSecret::from(ephemeral_seed);
    let ephemeral_public = X25519PublicKey::from(&ephemeral_secret);
    let recipient_key = X25519PublicKey::from(recipient.x25519_public);
    let shared = ephemeral_secret.diffie_hellman(&recipient_key);
    let x25519_shared_secret = *shared.as_bytes();
    if x25519_shared_secret == [0u8; 32] {
        return None;
    }

    let (mlkem_ciphertext, mlkem_shared_secret) =
        mlkem_encapsulate(&recipient.mlkem_public, &kem_randomness)?;
    let key = derive_hybrid_sealed_box_key(
        &mlkem_shared_secret,
        &x25519_shared_secret,
        ephemeral_public.as_bytes(),
        &recipient.x25519_public,
        &mlkem_ciphertext,
        &recipient.mlkem_public,
    );
    let ciphertext = aead_encrypt(&key, &nonce, SEALED_BOX_V2_DOMAIN, plaintext);

    let mut out = Vec::with_capacity(SEALED_BOX_V2_HEADER_LEN + ciphertext.len());
    out.push(SEALED_BOX_V2_VERSION);
    out.extend_from_slice(ephemeral_public.as_bytes());
    out.extend_from_slice(&mlkem_ciphertext);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ciphertext);
    Some(out)
}

/// Tries to open a hybrid sealed box with the recipient's X25519 static
/// secret and ML-KEM seed, returning `None` (never an error) on any
/// failure — malformed input and "this box was not addressed to me" are
/// indistinguishable by design, since stanzas carry no recipient
/// identifier. Anything that is not a version-2 box (including every
/// version-1 box) returns `None`.
pub fn try_open_sealed_box(
    recipient_secret: &[u8; 32],
    mlkem_seed: &[u8; MLKEM_SEED_LEN],
    sealed: &[u8],
) -> Option<Vec<u8>> {
    if sealed.len() < SEALED_BOX_V2_HEADER_LEN {
        return None;
    }
    if sealed[0] != SEALED_BOX_V2_VERSION {
        return None;
    }
    let ephemeral_public_bytes: [u8; 32] = sealed[1..33].try_into().ok()?;
    let mlkem_ciphertext: [u8; MLKEM_CIPHERTEXT_LEN] =
        sealed[33..33 + MLKEM_CIPHERTEXT_LEN].try_into().ok()?;
    let nonce: [u8; NONCE_LEN] = sealed
        [SEALED_BOX_V2_HEADER_LEN - NONCE_LEN..SEALED_BOX_V2_HEADER_LEN]
        .try_into()
        .ok()?;
    let ciphertext = &sealed[SEALED_BOX_V2_HEADER_LEN..];

    let secret = X25519StaticSecret::from(*recipient_secret);
    let recipient_public_bytes = X25519PublicKey::from(&secret).to_bytes();
    let ephemeral_public = X25519PublicKey::from(ephemeral_public_bytes);
    let shared = secret.diffie_hellman(&ephemeral_public);
    let x25519_shared_secret = *shared.as_bytes();
    // RFC 7748 contributory check: a low-order point yields an all-zero
    // shared secret that any holder could reproduce.
    if x25519_shared_secret == [0u8; 32] {
        return None;
    }
    let mlkem_shared_secret = mlkem_decapsulate(mlkem_seed, &mlkem_ciphertext);
    // The combiner binds the recipient's ML-KEM encapsulation key, which
    // the opener re-derives from its own seed.
    let recipient_mlkem_public = mlkem_encapsulation_key_from_seed(mlkem_seed);
    let key = derive_hybrid_sealed_box_key(
        &mlkem_shared_secret,
        &x25519_shared_secret,
        &ephemeral_public_bytes,
        &recipient_public_bytes,
        &mlkem_ciphertext,
        &recipient_mlkem_public,
    );
    aead_decrypt(&key, &nonce, SEALED_BOX_V2_DOMAIN, ciphertext).ok()
}

/// The hybrid sealed-box key: HKDF-SHA256 over
/// `mlkem_shared_secret || x25519_shared_secret` (no salt), with info = the
/// fixed domain string, the ephemeral X25519 public key, the recipient's
/// X25519 public key, the ML-KEM ciphertext, and SHA-256 of the recipient's
/// ML-KEM encapsulation key.
fn derive_hybrid_sealed_box_key(
    mlkem_shared_secret: &[u8; MLKEM_SHARED_SECRET_LEN],
    x25519_shared_secret: &[u8; 32],
    ephemeral_public: &[u8; 32],
    recipient_x25519_public: &[u8; 32],
    mlkem_ciphertext: &[u8; MLKEM_CIPHERTEXT_LEN],
    recipient_mlkem_public: &[u8; MLKEM_PUBLIC_KEY_LEN],
) -> [u8; 32] {
    let mut ikm = Vec::with_capacity(MLKEM_SHARED_SECRET_LEN + 32);
    ikm.extend_from_slice(mlkem_shared_secret);
    ikm.extend_from_slice(x25519_shared_secret);
    let recipient_mlkem_hash = Sha256::digest(recipient_mlkem_public);
    let mut info = Vec::with_capacity(SEALED_BOX_V2_DOMAIN.len() + 64 + MLKEM_CIPHERTEXT_LEN + 32);
    info.extend_from_slice(SEALED_BOX_V2_DOMAIN);
    info.extend_from_slice(ephemeral_public);
    info.extend_from_slice(recipient_x25519_public);
    info.extend_from_slice(mlkem_ciphertext);
    info.extend_from_slice(&recipient_mlkem_hash);
    let hkdf = Hkdf::<Sha256>::new(None, &ikm);
    let mut out = [0u8; 32];
    hkdf.expand(&info, &mut out)
        .expect("32-byte output is within HKDF-SHA256's expand limit");
    out
}

fn signing_preimage(
    domain: &[u8],
    message_id: &[u8; 8],
    canonical_unsigned_body: &[u8],
) -> Vec<u8> {
    let mut preimage = Vec::with_capacity(domain.len() + 8 + canonical_unsigned_body.len());
    preimage.extend_from_slice(domain);
    preimage.extend_from_slice(message_id);
    preimage.extend_from_slice(canonical_unsigned_body);
    preimage
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::os_rng;

    #[test]
    fn epoch_key_derivation_is_deterministic_and_domain_separated() {
        let k_epoch = [1u8; 32];
        let a = derive_epoch_aead_key(&k_epoch, b"space-a", 1);
        let b = derive_epoch_aead_key(&k_epoch, b"space-a", 1);
        assert_eq!(a, b);

        let different_space = derive_epoch_aead_key(&k_epoch, b"space-b", 1);
        assert_ne!(a, different_space);

        let different_epoch = derive_epoch_aead_key(&k_epoch, b"space-a", 2);
        assert_ne!(a, different_epoch);
    }

    #[test]
    fn epoch_link_keys_are_deterministic_and_bound_to_key_and_epoch() {
        let k_epoch = [1u8; 32];
        let a = derive_epoch_link_signing_key(&k_epoch, 4);
        assert_eq!(
            a.verifying_key(),
            derive_epoch_link_signing_key(&k_epoch, 4).verifying_key()
        );
        assert_ne!(
            a.verifying_key(),
            derive_epoch_link_signing_key(&k_epoch, 5).verifying_key()
        );
        assert_ne!(
            a.verifying_key(),
            derive_epoch_link_signing_key(&[2u8; 32], 4).verifying_key()
        );
        // Never the same bytes as the AEAD key derived from the same secret.
        assert_ne!(a.to_bytes(), derive_epoch_aead_key(&k_epoch, b"", 4));
    }

    #[test]
    fn aead_round_trips_and_rejects_tampering() {
        let key = [2u8; 32];
        let nonce = [3u8; NONCE_LEN];
        let aad = b"header-and-domain";
        let ciphertext = aead_encrypt(&key, &nonce, aad, b"payload");
        let plaintext = aead_decrypt(&key, &nonce, aad, &ciphertext).unwrap();
        assert_eq!(plaintext, b"payload");

        assert!(aead_decrypt(&key, &nonce, b"different-aad", &ciphertext).is_err());
        let mut wrong_key = key;
        wrong_key[0] ^= 1;
        assert!(aead_decrypt(&wrong_key, &nonce, aad, &ciphertext).is_err());
        let mut tampered = ciphertext.clone();
        *tampered.last_mut().unwrap() ^= 1;
        assert!(aead_decrypt(&key, &nonce, aad, &tampered).is_err());
    }

    fn test_recipient(secret_byte: u8, seed_byte: u8) -> (KemRecipient, [u8; 32], [u8; 64]) {
        let secret = [secret_byte; 32];
        let seed = [seed_byte; 64];
        let recipient = KemRecipient::new(
            X25519PublicKey::from(&X25519StaticSecret::from(secret)).to_bytes(),
            mlkem_encapsulation_key_from_seed(&seed),
        );
        (recipient, secret, seed)
    }

    #[test]
    fn sealed_box_round_trips_and_is_anonymous_to_the_wrong_key() {
        let (recipient, recipient_secret, mlkem_seed) = test_recipient(4, 40);
        let sealed = seal_to_recipient(&recipient, b"epoch key bytes").unwrap();
        assert_eq!(sealed[0], SEALED_BOX_V2_VERSION);
        assert_eq!(
            try_open_sealed_box(&recipient_secret, &mlkem_seed, &sealed),
            Some(b"epoch key bytes".to_vec())
        );

        assert_eq!(
            try_open_sealed_box(&[5u8; 32], &mlkem_seed, &sealed),
            None,
            "a wrong X25519 secret must not open the box"
        );
        assert_eq!(
            try_open_sealed_box(&recipient_secret, &[51u8; 64], &sealed),
            None,
            "a wrong ML-KEM seed must not open the box"
        );
    }

    #[test]
    fn sealed_box_is_freshly_randomized_per_call() {
        let (recipient, recipient_secret, mlkem_seed) = test_recipient(6, 60);
        let a = seal_to_recipient(&recipient, b"same plaintext").unwrap();
        let b = seal_to_recipient(&recipient, b"same plaintext").unwrap();
        assert_ne!(a, b);
        assert_eq!(
            try_open_sealed_box(&recipient_secret, &mlkem_seed, &a),
            Some(b"same plaintext".to_vec())
        );
        assert_eq!(
            try_open_sealed_box(&recipient_secret, &mlkem_seed, &b),
            Some(b"same plaintext".to_vec())
        );
    }

    #[test]
    fn sealed_box_rejects_truncated_and_tampered_input() {
        let (recipient, recipient_secret, mlkem_seed) = test_recipient(7, 70);
        let sealed = seal_to_recipient(&recipient, b"payload").unwrap();
        let header_len = SEALED_BOX_V2_HEADER_LEN;

        assert_eq!(
            try_open_sealed_box(&recipient_secret, &mlkem_seed, &sealed[..10]),
            None,
            "truncated below the header"
        );
        assert_eq!(
            try_open_sealed_box(&recipient_secret, &mlkem_seed, &sealed[..header_len - 1]),
            None,
            "truncated inside the header"
        );
        assert_eq!(
            try_open_sealed_box(&recipient_secret, &mlkem_seed, &sealed[..sealed.len() - 1]),
            None,
            "truncated inside the tag"
        );
        assert_eq!(
            try_open_sealed_box(&recipient_secret, &mlkem_seed, &[]),
            None,
            "empty input"
        );

        // One flipped bit in each wire region: version, ephemeral key,
        // ML-KEM ciphertext, nonce, ciphertext, tag.
        for index in [
            0,
            1,
            33,
            header_len - NONCE_LEN,
            header_len,
            sealed.len() - 1,
        ] {
            let mut tampered = sealed.clone();
            tampered[index] ^= 1;
            assert_eq!(
                try_open_sealed_box(&recipient_secret, &mlkem_seed, &tampered),
                None,
                "byte {index} was tampered"
            );
        }
    }

    #[test]
    fn sealed_box_refuses_a_non_v2_first_byte() {
        let (recipient, recipient_secret, mlkem_seed) = test_recipient(8, 80);
        let sealed = seal_to_recipient(&recipient, b"payload").unwrap();
        for byte in [0x01u8, 0x03, 0xff, 0x00] {
            let mut other = sealed.clone();
            other[0] = byte;
            assert_eq!(
                try_open_sealed_box(&recipient_secret, &mlkem_seed, &other),
                None,
                "first byte {byte:#04x} is not version 2"
            );
        }
    }

    #[test]
    fn sealing_to_a_low_order_x25519_key_refuses() {
        // The all-zero public key is a low-order point: any ephemeral
        // scalar yields an all-zero shared secret.
        let recipient =
            KemRecipient::new([0u8; 32], mlkem_encapsulation_key_from_seed(&[90u8; 64]));
        assert_eq!(
            seal_to_recipient(&recipient, b"payload"),
            None,
            "sealing must refuse a low-order key"
        );
    }

    #[test]
    fn sealing_to_an_invalid_mlkem_key_refuses_without_panicking() {
        let recipient = KemRecipient::new(
            X25519PublicKey::from(&X25519StaticSecret::from([3u8; 32])).to_bytes(),
            [0xffu8; MLKEM_PUBLIC_KEY_LEN],
        );
        assert_eq!(seal_to_recipient(&recipient, b"payload"), None);
    }

    #[test]
    fn opening_with_a_low_order_ephemeral_key_refuses() {
        // A box whose ephemeral public key is the all-zero point can never
        // yield a contributory shared secret.
        let (_, recipient_secret, mlkem_seed) = test_recipient(9, 91);
        let mut box_bytes = vec![0u8; SEALED_BOX_V2_HEADER_LEN + 16];
        box_bytes[0] = SEALED_BOX_V2_VERSION;
        // Ephemeral public key (bytes 1..33) stays all-zero.
        assert_eq!(
            try_open_sealed_box(&recipient_secret, &mlkem_seed, &box_bytes),
            None
        );
    }

    /// Fixed inputs for the checked-in golden vector: sealing with exactly
    /// these randoms must reproduce `vectors/sealed_box_v2.hex`, and those
    /// frozen bytes must open for exactly this recipient.
    const GOLDEN_EPHEMERAL_SEED: [u8; 32] = [0xa0; 32];
    const GOLDEN_KEM_RANDOMNESS: [u8; 32] = [0xb0; 32];
    const GOLDEN_NONCE: [u8; NONCE_LEN] = [0xc0; 24];
    const GOLDEN_PLAINTEXT: &[u8] = b"golden v2 sealed-box plaintext";

    fn golden_recipient() -> (KemRecipient, [u8; 32], [u8; 64]) {
        test_recipient(0x10, 0x20)
    }

    #[test]
    fn sealed_box_v2_golden_vector() {
        const GOLDEN_HEX: &str = include_str!("../tests/vectors/sealed_box_v2.hex");
        let (recipient, recipient_secret, mlkem_seed) = golden_recipient();
        let sealed = seal_to_recipient_with(
            &recipient,
            GOLDEN_PLAINTEXT,
            GOLDEN_EPHEMERAL_SEED,
            GOLDEN_KEM_RANDOMNESS,
            GOLDEN_NONCE,
        )
        .unwrap();
        assert_eq!(
            hex::encode(&sealed),
            GOLDEN_HEX.trim(),
            "the v2 wire format changed for the same inputs"
        );

        let frozen: Vec<u8> = (0..GOLDEN_HEX.trim().len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&GOLDEN_HEX.trim()[i..i + 2], 16).unwrap())
            .collect();
        assert_eq!(
            try_open_sealed_box(&recipient_secret, &mlkem_seed, &frozen).as_deref(),
            Some(GOLDEN_PLAINTEXT)
        );
    }

    /// Regenerates `tests/vectors/sealed_box_v2.hex` only. Run deliberately,
    /// only for an intentional wire-format change (explained in the same
    /// commit): `cargo test -p threestrands-sync-envelope --lib --
    /// --ignored regenerate_sealed_box_v2`.
    #[test]
    #[ignore]
    fn regenerate_sealed_box_v2() {
        let (recipient, _, _) = golden_recipient();
        let sealed = seal_to_recipient_with(
            &recipient,
            GOLDEN_PLAINTEXT,
            GOLDEN_EPHEMERAL_SEED,
            GOLDEN_KEM_RANDOMNESS,
            GOLDEN_NONCE,
        )
        .unwrap();
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/vectors");
        std::fs::write(
            dir.join("sealed_box_v2.hex"),
            format!("{}\n", hex::encode(&sealed)),
        )
        .unwrap();
    }

    #[test]
    fn signature_round_trips_and_rejects_tampering() {
        let signing_key = SigningKey::generate(&mut os_rng());
        let verifying_key = signing_key.verifying_key();
        let domain = b"test-domain";
        let message_id = [9u8; 8];
        let body = b"canonical-unsigned-body";
        let signature = sign_object(&signing_key, domain, &message_id, body);
        verify_object(&verifying_key, domain, &message_id, body, &signature).unwrap();

        let other_key = SigningKey::generate(&mut os_rng()).verifying_key();
        assert!(verify_object(&other_key, domain, &message_id, body, &signature).is_err());
        assert!(verify_object(
            &verifying_key,
            domain,
            &message_id,
            b"different-body",
            &signature
        )
        .is_err());
        assert!(verify_object(&verifying_key, domain, &[0u8; 8], body, &signature).is_err());
        assert!(verify_object(
            &verifying_key,
            b"other-domain",
            &message_id,
            body,
            &signature
        )
        .is_err());
    }
}
