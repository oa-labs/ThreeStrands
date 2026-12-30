//! ML-KEM-768 (FIPS 203) key operations for the hybrid sync key-wrap.
//!
//! An ML-KEM keypair is represented by a 64-byte FIPS 203 seed (`d || z`)
//! everywhere in this crate: the seed is the only persisted form (device
//! keychains, recovery phrases, invite secrets all derive or store seeds),
//! and the expanded decapsulation key is re-derived from the seed on every
//! use and immediately dropped. Nothing here ever stores, returns, or
//! logs an expanded key.
//!
//! This module owns the KEM half of the hybrid sealed box; the box framing,
//! combiner, and AEAD live in [`crate::crypto`].

use ml_kem::kem::{Decapsulate, KeyExport};
use ml_kem::{DecapsulationKey, EncapsulationKey, MlKem768};
use rand::Rng;

use crate::limits::{
    MLKEM_CIPHERTEXT_LEN, MLKEM_PUBLIC_KEY_LEN, MLKEM_SEED_LEN, MLKEM_SHARED_SECRET_LEN,
};
use crate::os_rng;

/// One hybrid sealed-box recipient: the two public halves a sealer needs to
/// address a box to a device. Both are wire-sized byte arrays; the ML-KEM
/// half may be malformed on its face (wrong key material), in which case
/// sealing refuses (returns `None`) rather than emitting an undecryptable
/// box. Use [`is_valid_mlkem_public_key`] to reject such a key up front.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KemRecipient {
    pub x25519_public: [u8; 32],
    pub mlkem_public: [u8; MLKEM_PUBLIC_KEY_LEN],
}

impl KemRecipient {
    pub fn new(x25519_public: [u8; 32], mlkem_public: [u8; MLKEM_PUBLIC_KEY_LEN]) -> Self {
        Self {
            x25519_public,
            mlkem_public,
        }
    }
}

/// Whether `bytes` is a valid ML-KEM-768 encapsulation key: exactly
/// [`MLKEM_PUBLIC_KEY_LEN`] bytes whose coefficients pass FIPS 203's key
/// check. Wire decoding uses this so a malformed key is refused where it
/// enters, not discovered when something is sealed to it.
pub fn is_valid_mlkem_public_key(bytes: &[u8]) -> bool {
    <[u8; MLKEM_PUBLIC_KEY_LEN]>::try_from(bytes)
        .is_ok_and(|key| EncapsulationKey::<MlKem768>::new(&key.into()).is_ok())
}

/// A fresh, random 64-byte ML-KEM seed for a device. Stored beside the
/// device's X25519 secret and expanded to the encapsulation key on use.
pub fn generate_mlkem_seed() -> [u8; MLKEM_SEED_LEN] {
    let mut seed = [0u8; MLKEM_SEED_LEN];
    os_rng().fill_bytes(&mut seed);
    seed
}

/// The ML-KEM-768 encapsulation (public) key bytes for a seed.
///
/// The seed is expanded to the decapsulation key only to derive the public
/// half; the expansion is dropped when this returns.
pub fn mlkem_encapsulation_key_from_seed(
    seed: &[u8; MLKEM_SEED_LEN],
) -> [u8; MLKEM_PUBLIC_KEY_LEN] {
    let decapsulation = DecapsulationKey::<MlKem768>::from_seed((*seed).into());
    decapsulation.encapsulation_key().to_bytes().into()
}

/// Encapsulates a shared secret to `encapsulation_key_bytes` using
/// `randomness` (32 uniform bytes) as the deterministic encapsulation
/// input. Returns the ciphertext and the shared secret, or `None` if the
/// bytes are not a valid ML-KEM-768 encapsulation key.
///
/// Deterministic encapsulation is used (rather than the crate's RNG-based
/// path) because that path wants a `rand_core` version this crate does not
/// use; the caller draws the 32 bytes from the OS CSPRNG.
pub(crate) fn mlkem_encapsulate(
    encapsulation_key_bytes: &[u8; MLKEM_PUBLIC_KEY_LEN],
    randomness: &[u8; 32],
) -> Option<([u8; MLKEM_CIPHERTEXT_LEN], [u8; MLKEM_SHARED_SECRET_LEN])> {
    let key: _ = (*encapsulation_key_bytes).into();
    let encapsulation_key = EncapsulationKey::<MlKem768>::new(&key).ok()?;
    let (ciphertext, shared_secret) =
        encapsulation_key.encapsulate_deterministic(&(*randomness).into());
    Some((ciphertext.into(), shared_secret.into()))
}

/// Decapsulates `ciphertext` under the key expanded from `seed`. ML-KEM's
/// implicit rejection means no input fails here: a bad ciphertext yields an
/// arbitrary shared secret that the box AEAD then rejects.
pub(crate) fn mlkem_decapsulate(
    seed: &[u8; MLKEM_SEED_LEN],
    ciphertext: &[u8; MLKEM_CIPHERTEXT_LEN],
) -> [u8; MLKEM_SHARED_SECRET_LEN] {
    let decapsulation = DecapsulationKey::<MlKem768>::from_seed((*seed).into());
    decapsulation.decapsulate(&(*ciphertext).into()).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_seed(byte: u8) -> [u8; MLKEM_SEED_LEN] {
        [byte; MLKEM_SEED_LEN]
    }

    #[test]
    fn encapsulation_key_derivation_is_deterministic() {
        let seed = test_seed(0x11);
        assert_eq!(
            mlkem_encapsulation_key_from_seed(&seed),
            mlkem_encapsulation_key_from_seed(&seed)
        );
        assert_ne!(
            mlkem_encapsulation_key_from_seed(&seed),
            mlkem_encapsulation_key_from_seed(&test_seed(0x12))
        );
    }

    #[test]
    fn encapsulate_decapsulate_round_trips_through_the_seed() {
        let seed = test_seed(0x21);
        let encapsulation_key_bytes = mlkem_encapsulation_key_from_seed(&seed);
        let randomness = [0x22u8; 32];
        let (ciphertext, shared_secret) = mlkem_encapsulate(&encapsulation_key_bytes, &randomness)
            .expect("a derived encapsulation key is valid");
        assert_eq!(
            mlkem_decapsulate(&seed, &ciphertext),
            shared_secret,
            "decapsulating under the seed that derived this key must match"
        );

        assert_ne!(
            mlkem_decapsulate(&test_seed(0x23), &ciphertext),
            shared_secret,
            "a different seed must not decapsulate to the same secret"
        );
    }

    #[test]
    fn public_key_validity_checks_length_and_coefficients() {
        let valid = mlkem_encapsulation_key_from_seed(&test_seed(0x31));
        assert!(is_valid_mlkem_public_key(&valid));
        assert!(!is_valid_mlkem_public_key(
            &valid[..MLKEM_PUBLIC_KEY_LEN - 1]
        ));
        let mut long = valid.to_vec();
        long.push(0);
        assert!(!is_valid_mlkem_public_key(&long));
        assert!(!is_valid_mlkem_public_key(&[0xffu8; MLKEM_PUBLIC_KEY_LEN]));
        assert!(!is_valid_mlkem_public_key(&[]));
    }

    #[test]
    fn encapsulate_refuses_a_malformed_encapsulation_key() {
        // 0xff bytes encode out-of-range coefficients: FIPS 203's ek
        // validity check (see EncapsulationKey::new) refuses them.
        assert_eq!(
            mlkem_encapsulate(&[0xffu8; MLKEM_PUBLIC_KEY_LEN], &[1u8; 32]),
            None
        );
    }
}
