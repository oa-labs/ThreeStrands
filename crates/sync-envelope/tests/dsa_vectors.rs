//! Golden-vector and negative-security tests for hybrid Ed25519 + ML-DSA-65
//! signatures in `threestrands-sync-envelope`.

use threestrands_sync_envelope::limits::{
    HYBRID_SIGNATURE_LEN, MLDSA_PUBLIC_KEY_LEN, MLDSA_SEED_LEN,
};
use threestrands_sync_envelope::{
    is_valid_mldsa_public_key, mldsa_verifying_key_from_seed, recovery_hybrid_signing_key,
    recovery_mldsa_seed, sign_hybrid_bytes, sign_hybrid_object, verify_hybrid_bytes,
    verify_hybrid_object, EnvelopeError, HybridSignature, HybridSigningKey, HybridVerifyingKey,
    SigningKey,
};

const GOLDEN_ED_SEED: [u8; 32] = [0x10; 32];
const GOLDEN_ML_SEED: [u8; MLDSA_SEED_LEN] = [0x20; MLDSA_SEED_LEN];
const GOLDEN_DOMAIN: &[u8] = b"threestrands/test/hybrid-dsa-golden/v1";
const GOLDEN_BODY: &[u8] = b"golden hybrid signature body";

#[test]
fn hybrid_key_and_recovery_derivations_are_domain_separated() {
    let seed = [0x42u8; 32];
    let recovery = recovery_hybrid_signing_key(&seed);
    let mldsa_seed = recovery_mldsa_seed(&seed);
    assert_eq!(recovery.mldsa_seed(), &mldsa_seed);
    assert_ne!(recovery.ed25519().to_bytes(), mldsa_seed);
    assert_eq!(
        recovery.verifying_key().mldsa_bytes(),
        &mldsa_verifying_key_from_seed(&mldsa_seed)
    );
}

#[test]
fn hybrid_bytes_and_object_signatures_require_both_halves() {
    let sk = HybridSigningKey::from_parts(SigningKey::from_bytes(&GOLDEN_ED_SEED), GOLDEN_ML_SEED);
    let vk = sk.verifying_key();
    let other_ed = HybridVerifyingKey::from_parts(
        SigningKey::from_bytes(&[0x11; 32]).verifying_key(),
        *vk.mldsa_bytes(),
    )
    .unwrap();
    let other_ml = HybridVerifyingKey::from_parts(
        *vk.ed25519(),
        mldsa_verifying_key_from_seed(&[0x21; MLDSA_SEED_LEN]),
    )
    .unwrap();

    // Public key validity refuses bad lengths without panicking.
    assert_eq!(vk.mldsa_bytes().len(), MLDSA_PUBLIC_KEY_LEN);
    assert!(is_valid_mldsa_public_key(vk.mldsa_bytes()));
    assert!(!is_valid_mldsa_public_key(&[0u8; 10]));
    assert!(!is_valid_mldsa_public_key(&[0u8; MLDSA_PUBLIC_KEY_LEN + 1]));

    // Deterministic bytes signature.
    let sig_a = sign_hybrid_bytes(&sk, GOLDEN_DOMAIN, GOLDEN_BODY);
    let sig_b = sign_hybrid_bytes(&sk, GOLDEN_DOMAIN, GOLDEN_BODY);
    assert_eq!(sig_a, sig_b);
    assert_eq!(sig_a.as_bytes().len(), HYBRID_SIGNATURE_LEN);
    verify_hybrid_bytes(&vk, GOLDEN_DOMAIN, GOLDEN_BODY, &sig_a).unwrap();

    // Wrong Ed25519 key or wrong ML-DSA key both fail.
    assert_eq!(
        verify_hybrid_bytes(&other_ed, GOLDEN_DOMAIN, GOLDEN_BODY, &sig_a),
        Err(EnvelopeError::SignatureInvalid)
    );
    assert_eq!(
        verify_hybrid_bytes(&other_ml, GOLDEN_DOMAIN, GOLDEN_BODY, &sig_a),
        Err(EnvelopeError::SignatureInvalid)
    );
    // Domain and body separation.
    assert_eq!(
        verify_hybrid_bytes(&vk, b"other-domain", GOLDEN_BODY, &sig_a),
        Err(EnvelopeError::SignatureInvalid)
    );
    assert_eq!(
        verify_hybrid_bytes(&vk, GOLDEN_DOMAIN, b"tampered", &sig_a),
        Err(EnvelopeError::SignatureInvalid)
    );

    // Flipping 1 bit in Ed25519 half fails.
    let mut bad_ed = *sig_a.as_bytes();
    bad_ed[0] ^= 1;
    assert_eq!(
        verify_hybrid_bytes(
            &vk,
            GOLDEN_DOMAIN,
            GOLDEN_BODY,
            &HybridSignature::from_bytes(bad_ed)
        ),
        Err(EnvelopeError::SignatureInvalid)
    );
    // Flipping 1 bit in ML-DSA half fails.
    let mut bad_ml = *sig_a.as_bytes();
    bad_ml[64] ^= 1;
    assert_eq!(
        verify_hybrid_bytes(
            &vk,
            GOLDEN_DOMAIN,
            GOLDEN_BODY,
            &HybridSignature::from_bytes(bad_ml)
        ),
        Err(EnvelopeError::SignatureInvalid)
    );

    // Object signature also binds message_id.
    let msg_id = [0x99u8; 8];
    let obj_sig = sign_hybrid_object(&sk, GOLDEN_DOMAIN, &msg_id, GOLDEN_BODY);
    verify_hybrid_object(&vk, GOLDEN_DOMAIN, &msg_id, GOLDEN_BODY, &obj_sig).unwrap();
    assert_eq!(
        verify_hybrid_object(&vk, GOLDEN_DOMAIN, &[0x98u8; 8], GOLDEN_BODY, &obj_sig),
        Err(EnvelopeError::SignatureInvalid)
    );
    assert_eq!(
        verify_hybrid_object(&other_ml, GOLDEN_DOMAIN, &msg_id, GOLDEN_BODY, &obj_sig),
        Err(EnvelopeError::SignatureInvalid)
    );
}
