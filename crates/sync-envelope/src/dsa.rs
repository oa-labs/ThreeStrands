//! ML-DSA-65 (FIPS 204) and hybrid Ed25519 + ML-DSA-65 signing primitives.
//!
//! Like [`crate::kem`], an ML-DSA-65 private key is represented exclusively as
//! a 32-byte FIPS 204 seed (`xi`): the seed is the only persisted form (device
//! keychains, recovery phrases, invite secrets all store or derive seeds), and
//! the expanded signing key is re-derived on use and immediately dropped.
//!
//! Hybrid signatures concatenate `ed25519(64) || mldsa65(3309)` (3,373 bytes)
//! and verify strictly with AND semantics: **both** Ed25519 and ML-DSA-65 must
//! verify over the domain-separated message, using a fixed FIPS 204 context
//! string for additional domain separation.

use std::fmt;

use ed25519_dalek::{SigningKey, VerifyingKey};
use ml_dsa::{
    MlDsa65, Signature as MlDsaSignature, SigningKey as MlDsaSigningKey,
    VerifyingKey as MlDsaVerifyingKey,
};
use rand::Rng;
use serde::de::{self, Visitor};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::error::EnvelopeError;
use crate::limits::{
    HYBRID_SIGNATURE_LEN, MLDSA_PUBLIC_KEY_LEN, MLDSA_SEED_LEN, MLDSA_SIGNATURE_LEN,
};
use crate::os_rng;

/// Fixed FIPS 204 context string bound into every ML-DSA-65 signature
/// (<= 255 bytes per FIPS 204). Complements the per-object protocol domain.
const MLDSA_CONTEXT: &[u8] = b"threestrands/mldsa65/v1";

/// Generates a fresh, random 32-byte ML-DSA-65 seed from the OS CSPRNG.
pub fn generate_mldsa_seed() -> [u8; MLDSA_SEED_LEN] {
    let mut seed = [0u8; MLDSA_SEED_LEN];
    os_rng().fill_bytes(&mut seed);
    seed
}

/// Derives the 1,952-byte ML-DSA-65 verifying (public) key from a 32-byte seed.
pub fn mldsa_verifying_key_from_seed(seed: &[u8; MLDSA_SEED_LEN]) -> [u8; MLDSA_PUBLIC_KEY_LEN] {
    let sk = MlDsaSigningKey::<MlDsa65>::from_seed(&(*seed).into());
    let encoded = sk.as_ref().encode();
    encoded
        .as_slice()
        .try_into()
        .expect("ML-DSA-65 encoded verifying key is MLDSA_PUBLIC_KEY_LEN bytes")
}

/// Checks whether `bytes` is a valid ML-DSA-65 verifying key: exact length
/// [`MLDSA_PUBLIC_KEY_LEN`] bytes that decode cleanly under FIPS 204.
pub fn is_valid_mldsa_public_key(bytes: &[u8]) -> bool {
    let Ok(arr) = <[u8; MLDSA_PUBLIC_KEY_LEN]>::try_from(bytes) else {
        return false;
    };
    let encoded = ml_dsa::EncodedVerifyingKey::<MlDsa65>::from(arr);
    let _ = MlDsaVerifyingKey::<MlDsa65>::decode(&encoded);
    true
}

/// Signs `message` deterministically with ML-DSA-65 using the fixed context.
pub(crate) fn mldsa_sign_deterministic(
    seed: &[u8; MLDSA_SEED_LEN],
    message: &[u8],
) -> [u8; MLDSA_SIGNATURE_LEN] {
    let sk = MlDsaSigningKey::<MlDsa65>::from_seed(&(*seed).into());
    let sig = sk
        .expanded_key()
        .sign_deterministic(message, MLDSA_CONTEXT)
        .expect("ML-DSA-65 deterministic signing with fixed 23-byte context");
    sig.encode()
        .as_slice()
        .try_into()
        .expect("ML-DSA-65 encoded signature is MLDSA_SIGNATURE_LEN bytes")
}

/// Verifies an ML-DSA-65 signature over `message` with the fixed context.
/// Fail-closed: malformed signatures return `false` without panicking.
pub(crate) fn mldsa_verify(
    public_key: &[u8; MLDSA_PUBLIC_KEY_LEN],
    message: &[u8],
    signature: &[u8; MLDSA_SIGNATURE_LEN],
) -> bool {
    let encoded_vk = ml_dsa::EncodedVerifyingKey::<MlDsa65>::from(*public_key);
    let vk = MlDsaVerifyingKey::<MlDsa65>::decode(&encoded_vk);
    let encoded_sig = ml_dsa::EncodedSignature::<MlDsa65>::from(*signature);
    let Some(sig) = MlDsaSignature::<MlDsa65>::decode(&encoded_sig) else {
        return false;
    };
    vk.verify_with_context(message, MLDSA_CONTEXT, &sig)
}

/// A hybrid Ed25519 + ML-DSA-65 signing key pair. Only the 32-byte Ed25519 key
/// and 32-byte ML-DSA-65 seed are held; the expanded ML-DSA key is derived on
/// demand and never stored.
#[derive(Clone)]
pub struct HybridSigningKey {
    ed25519: SigningKey,
    mldsa_seed: [u8; MLDSA_SEED_LEN],
}

impl fmt::Debug for HybridSigningKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HybridSigningKey")
            .field("ed25519", &"<redacted>")
            .field("mldsa_seed", &"<redacted>")
            .finish()
    }
}

impl HybridSigningKey {
    /// Generates a fresh random hybrid signing key pair from the OS CSPRNG.
    pub fn generate() -> Self {
        Self {
            ed25519: SigningKey::generate(&mut os_rng()),
            mldsa_seed: generate_mldsa_seed(),
        }
    }

    /// Constructs a hybrid signing key from its persisted Ed25519 key and
    /// 32-byte ML-DSA-65 seed.
    pub fn from_parts(ed25519: SigningKey, mldsa_seed: [u8; MLDSA_SEED_LEN]) -> Self {
        Self {
            ed25519,
            mldsa_seed,
        }
    }

    pub fn ed25519(&self) -> &SigningKey {
        &self.ed25519
    }

    pub fn mldsa_seed(&self) -> &[u8; MLDSA_SEED_LEN] {
        &self.mldsa_seed
    }

    pub fn verifying_key(&self) -> HybridVerifyingKey {
        HybridVerifyingKey {
            ed25519: self.ed25519.verifying_key(),
            mldsa: Box::new(mldsa_verifying_key_from_seed(&self.mldsa_seed)),
        }
    }
}

/// A hybrid Ed25519 + ML-DSA-65 verifying (public) key pair.
/// The 1,952-byte ML-DSA-65 public key is heap-boxed so passing or storing
/// `HybridVerifyingKey` keeps stack frames and async futures small.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HybridVerifyingKey {
    ed25519: VerifyingKey,
    mldsa: Box<[u8; MLDSA_PUBLIC_KEY_LEN]>,
}

impl HybridVerifyingKey {
    /// Validates and constructs a hybrid verifying key from raw bytes.
    pub fn from_bytes(
        ed25519: &[u8; 32],
        mldsa: &[u8; MLDSA_PUBLIC_KEY_LEN],
    ) -> Result<Self, EnvelopeError> {
        let ed = VerifyingKey::from_bytes(ed25519).map_err(|_| EnvelopeError::Malformed)?;
        Self::from_parts(ed, *mldsa)
    }

    /// Validates the ML-DSA-65 public key and constructs a hybrid verifying key.
    pub fn from_parts(
        ed25519: VerifyingKey,
        mldsa: [u8; MLDSA_PUBLIC_KEY_LEN],
    ) -> Result<Self, EnvelopeError> {
        if !is_valid_mldsa_public_key(&mldsa) {
            return Err(EnvelopeError::Malformed);
        }
        Ok(Self {
            ed25519,
            mldsa: Box::new(mldsa),
        })
    }

    pub fn ed25519(&self) -> &VerifyingKey {
        &self.ed25519
    }

    pub fn mldsa_bytes(&self) -> &[u8; MLDSA_PUBLIC_KEY_LEN] {
        &self.mldsa
    }
}

/// A heap-boxed hybrid signature: `ed25519(64) || mldsa65(3309)` = 3,373 bytes.
/// Serializes as a canonical CBOR byte string of exact length
/// [`HYBRID_SIGNATURE_LEN`].
#[derive(Clone, PartialEq, Eq)]
pub struct HybridSignature(Box<[u8; HYBRID_SIGNATURE_LEN]>);

impl HybridSignature {
    pub const LEN: usize = HYBRID_SIGNATURE_LEN;

    pub fn from_bytes(bytes: [u8; HYBRID_SIGNATURE_LEN]) -> Self {
        Self(Box::new(bytes))
    }

    pub fn from_parts(ed25519: [u8; 64], mldsa: [u8; MLDSA_SIGNATURE_LEN]) -> Self {
        let mut combined = Box::new([0u8; HYBRID_SIGNATURE_LEN]);
        combined[..64].copy_from_slice(&ed25519);
        combined[64..].copy_from_slice(&mldsa);
        Self(combined)
    }

    pub fn as_bytes(&self) -> &[u8; HYBRID_SIGNATURE_LEN] {
        &self.0
    }

    pub fn ed25519_bytes(&self) -> &[u8; 64] {
        self.0[..64].try_into().expect("prefix is exactly 64 bytes")
    }

    pub fn mldsa_bytes(&self) -> &[u8; MLDSA_SIGNATURE_LEN] {
        self.0[64..]
            .try_into()
            .expect("suffix is exactly MLDSA_SIGNATURE_LEN bytes")
    }
}

impl fmt::Debug for HybridSignature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "HybridSignature({}..{})",
            hex::encode(&self.0[..8]),
            hex::encode(&self.0[HYBRID_SIGNATURE_LEN - 8..])
        )
    }
}

impl Serialize for HybridSignature {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_bytes(self.0.as_slice())
    }
}

impl<'de> Deserialize<'de> for HybridSignature {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct FixedBytesVisitor;

        impl<'de> Visitor<'de> for FixedBytesVisitor {
            type Value = Box<[u8; HYBRID_SIGNATURE_LEN]>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "a {HYBRID_SIGNATURE_LEN}-byte string")
            }

            fn visit_bytes<E>(self, v: &[u8]) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                if v.len() != HYBRID_SIGNATURE_LEN {
                    return Err(E::invalid_length(v.len(), &self));
                }
                let mut boxed = Box::new([0u8; HYBRID_SIGNATURE_LEN]);
                boxed.copy_from_slice(v);
                Ok(boxed)
            }

            fn visit_byte_buf<E>(self, v: Vec<u8>) -> Result<Self::Value, E>
            where
                E: de::Error,
            {
                self.visit_bytes(&v)
            }
        }

        Ok(Self(deserializer.deserialize_bytes(FixedBytesVisitor)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verifying_key_derivation_is_deterministic() {
        let seed_a = [0x11u8; MLDSA_SEED_LEN];
        let seed_b = [0x12u8; MLDSA_SEED_LEN];
        assert_eq!(
            mldsa_verifying_key_from_seed(&seed_a),
            mldsa_verifying_key_from_seed(&seed_a)
        );
        assert_ne!(
            mldsa_verifying_key_from_seed(&seed_a),
            mldsa_verifying_key_from_seed(&seed_b)
        );
    }

    #[test]
    fn mldsa_sign_and_verify_round_trips_and_rejects_tampering() {
        let seed = [0x21u8; MLDSA_SEED_LEN];
        let vk = mldsa_verifying_key_from_seed(&seed);
        let message = b"hybrid signature test message";
        let sig = mldsa_sign_deterministic(&seed, message);
        assert!(mldsa_verify(&vk, message, &sig));
        assert!(!mldsa_verify(&vk, b"different message", &sig));
        let mut tampered = sig;
        tampered[0] ^= 1;
        assert!(!mldsa_verify(&vk, message, &tampered));
        let other_vk = mldsa_verifying_key_from_seed(&[0x22u8; MLDSA_SEED_LEN]);
        assert!(!mldsa_verify(&other_vk, message, &sig));
    }

    #[test]
    fn mldsa_public_key_validity_checks_exact_length() {
        let vk = mldsa_verifying_key_from_seed(&[0x31u8; MLDSA_SEED_LEN]);
        assert!(is_valid_mldsa_public_key(&vk));
        assert!(!is_valid_mldsa_public_key(&vk[..MLDSA_PUBLIC_KEY_LEN - 1]));
        let mut long = vk.to_vec();
        long.push(0);
        assert!(!is_valid_mldsa_public_key(&long));
        assert!(!is_valid_mldsa_public_key(&[]));
    }

    #[test]
    fn hybrid_signature_round_trips_cbor_and_rejects_wrong_length() {
        let sig = HybridSignature::from_parts([0xAAu8; 64], [0xBBu8; MLDSA_SIGNATURE_LEN]);
        let bytes = crate::canonical_dag_cbor(&sig).unwrap();
        let decoded: HybridSignature = crate::decode_canonical_dag_cbor(&bytes).unwrap();
        assert_eq!(decoded, sig);
        assert_eq!(decoded.ed25519_bytes(), &[0xAAu8; 64]);
        assert_eq!(decoded.mldsa_bytes(), &[0xBBu8; MLDSA_SIGNATURE_LEN]);

        let short = crate::canonical_dag_cbor(&serde_bytes::ByteBuf::from(vec![1u8; 64])).unwrap();
        assert!(crate::decode_canonical_dag_cbor::<HybridSignature>(&short).is_err());
    }

    #[test]
    fn hybrid_signing_key_debug_redacts_secrets() {
        let key = HybridSigningKey::generate();
        let debug = format!("{key:?}");
        assert!(debug.contains("<redacted>"));
        assert!(!debug.contains(&hex::encode(key.mldsa_seed())));
    }
}
