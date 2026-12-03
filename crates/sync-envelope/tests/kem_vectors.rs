//! Checked-in golden vector and failure modes for the hybrid (X25519 +
//! ML-KEM-768) sealed box, wire version 2.
//!
//! - `sealed_box_v2.hex` is one `seal_to_recipient_with` output for
//!   [`SEALED_PLAINTEXT`] addressed to the fixed recipient below (frozen by
//!   the ignored `regenerate` helper in this crate's `crypto` tests).
//!   Sealing is randomized (fresh ephemeral key, ML-KEM randomness, and
//!   nonce per call), so the file was generated once and frozen. The test
//!   opens the frozen bytes, which pins the wire layout (`0x02 ||
//!   x25519_eph_pub(32) || mlkem_ciphertext(1088) || nonce(24) ||
//!   ciphertext_and_tag`), the combiner KDF, and the AEAD construction.
//! - `sealed_box_v1.hex` is the retired X25519-only box: the hybrid opener
//!   must refuse it (`None`) — per the protocol-5 reset there is no
//!   X25519-only fallback. The refusal is pinned here and in
//!   `recovery_vectors`, which still owns the v1 layout assertions.

use threestrands_sync_envelope::limits::{
    MLKEM_CIPHERTEXT_LEN, MLKEM_PUBLIC_KEY_LEN, MLKEM_SEED_LEN, SEALED_BOX_V2_VERSION,
};
use threestrands_sync_envelope::{
    invite_mlkem_seed, invite_x25519_secret, mlkem_encapsulation_key_from_seed,
    recovery_mlkem_seed, recovery_x25519_secret, seal_to_recipient, try_open_sealed_box,
    KemRecipient, X25519PublicKey, X25519StaticSecret, INVITE_SECRET_LEN, RECOVERY_SEED_LEN,
};

const GOLDEN_SEALED_BOX_HEX: &str = include_str!("vectors/sealed_box_v2.hex");
const GOLDEN_V1_BOX_HEX: &str = include_str!("vectors/sealed_box_v1.hex");

/// Same recipient as the golden vector's deterministic seal in `crypto`:
/// the bytes `0x10` repeated as the X25519 secret, `0x20` repeated as the
/// ML-KEM seed.
const RECIPIENT_SECRET: [u8; 32] = [0x10; 32];
const RECIPIENT_MLKEM_SEED: [u8; MLKEM_SEED_LEN] = [0x20; 64];

const SEALED_PLAINTEXT: &[u8] = b"golden v2 sealed-box plaintext";

const V2_HEADER_LEN: usize = 1 + 32 + MLKEM_CIPHERTEXT_LEN + 24;

fn hex_decode(hex: &str) -> Vec<u8> {
    let hex = hex.trim();
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect()
}

fn test_recipient() -> KemRecipient {
    KemRecipient::new(
        X25519PublicKey::from(&X25519StaticSecret::from(RECIPIENT_SECRET)).to_bytes(),
        mlkem_encapsulation_key_from_seed(&RECIPIENT_MLKEM_SEED),
    )
}

#[test]
fn the_frozen_v2_box_opens_to_the_frozen_plaintext() {
    let sealed = hex_decode(GOLDEN_SEALED_BOX_HEX);
    assert_eq!(sealed[0], SEALED_BOX_V2_VERSION);
    assert_eq!(
        sealed.len(),
        V2_HEADER_LEN + SEALED_PLAINTEXT.len() + 16,
        "layout: version || epk || mlkem_ct || nonce || ct || tag"
    );
    assert_eq!(
        try_open_sealed_box(&RECIPIENT_SECRET, &RECIPIENT_MLKEM_SEED, &sealed).as_deref(),
        Some(SEALED_PLAINTEXT)
    );
}

#[test]
fn the_frozen_v1_box_is_refused() {
    let sealed = hex_decode(GOLDEN_V1_BOX_HEX);
    assert_eq!(
        try_open_sealed_box(&RECIPIENT_SECRET, &RECIPIENT_MLKEM_SEED, &sealed),
        None,
        "a version-1 box is refused under version 2, even by its recipient"
    );
}

#[test]
fn a_fresh_seal_opens_but_never_reproduces_the_frozen_bytes() {
    let fresh = seal_to_recipient(&test_recipient(), SEALED_PLAINTEXT).unwrap();
    assert_eq!(fresh.len(), hex_decode(GOLDEN_SEALED_BOX_HEX).len());
    assert_ne!(fresh, hex_decode(GOLDEN_SEALED_BOX_HEX));
    assert_eq!(
        try_open_sealed_box(&RECIPIENT_SECRET, &RECIPIENT_MLKEM_SEED, &fresh).as_deref(),
        Some(SEALED_PLAINTEXT)
    );
}

#[test]
fn the_v2_box_round_trips_an_empty_plaintext() {
    let sealed = seal_to_recipient(&test_recipient(), b"").unwrap();
    assert_eq!(sealed.len(), V2_HEADER_LEN + 16, "header + tag only");
    assert_eq!(
        try_open_sealed_box(&RECIPIENT_SECRET, &RECIPIENT_MLKEM_SEED, &sealed),
        Some(Vec::new())
    );
}

/// `try_open_sealed_box` deliberately has no error variant — "tampered" and
/// "not addressed to me" are indistinguishable by design — so the specific
/// failure asserted throughout is `None`.
#[test]
fn the_frozen_v2_box_refuses_everything_except_its_recipient() {
    let sealed = hex_decode(GOLDEN_SEALED_BOX_HEX);

    // The wrong X25519 secret or the wrong ML-KEM seed.
    assert_eq!(
        try_open_sealed_box(&[0x11u8; 32], &RECIPIENT_MLKEM_SEED, &sealed),
        None,
        "wrong X25519 secret"
    );
    assert_eq!(
        try_open_sealed_box(&RECIPIENT_SECRET, &[0x21u8; 64], &sealed),
        None,
        "wrong ML-KEM seed"
    );

    // Truncation below and above the header, and a dropped tag byte.
    for len in [0, 1, 32, V2_HEADER_LEN - 1, V2_HEADER_LEN, sealed.len() - 1] {
        assert_eq!(
            try_open_sealed_box(&RECIPIENT_SECRET, &RECIPIENT_MLKEM_SEED, &sealed[..len]),
            None,
            "truncated to {len} bytes"
        );
    }

    // A flipped bit in each wire region: version, ephemeral key, ML-KEM
    // ciphertext, nonce, ciphertext, tag.
    for index in [
        0,
        1,
        32,
        33,
        V2_HEADER_LEN - 24,
        V2_HEADER_LEN,
        sealed.len() - 1,
    ] {
        let mut tampered = sealed.clone();
        tampered[index] ^= 0x01;
        assert_eq!(
            try_open_sealed_box(&RECIPIENT_SECRET, &RECIPIENT_MLKEM_SEED, &tampered),
            None,
            "byte {index} was tampered"
        );
    }

    // A wrong leading byte is refused before anything else happens.
    for byte in [0x00u8, 0x01, 0x03, 0xff] {
        let mut other = sealed.clone();
        other[0] = byte;
        assert_eq!(
            try_open_sealed_box(&RECIPIENT_SECRET, &RECIPIENT_MLKEM_SEED, &other),
            None,
            "first byte {byte:#04x} is not version 2"
        );
    }
}

#[test]
fn a_box_with_a_low_order_ephemeral_key_is_refused() {
    // The all-zero ephemeral public key is non-contributory: every scalar
    // yields an all-zero shared secret.
    let mut box_bytes = vec![0u8; V2_HEADER_LEN + 16];
    box_bytes[0] = SEALED_BOX_V2_VERSION;
    assert_eq!(
        try_open_sealed_box(&RECIPIENT_SECRET, &RECIPIENT_MLKEM_SEED, &box_bytes),
        None
    );
}

#[test]
fn mlkem_encapsulation_key_derivation_is_seed_bound() {
    let a = mlkem_encapsulation_key_from_seed(&[0x30u8; 64]);
    let b = mlkem_encapsulation_key_from_seed(&[0x30u8; 64]);
    let c = mlkem_encapsulation_key_from_seed(&[0x31u8; 64]);
    assert_eq!(a, b);
    assert_ne!(a, c);
    assert_eq!(a.len(), MLKEM_PUBLIC_KEY_LEN);
}

#[test]
fn recovery_mlkem_seed_is_deterministic_and_domain_separated() {
    let seed = [0x60u8; RECOVERY_SEED_LEN];
    let a = recovery_mlkem_seed(&seed);
    assert_eq!(a, recovery_mlkem_seed(&seed));
    assert_eq!(a.len(), MLKEM_SEED_LEN);
    assert_ne!(a, recovery_mlkem_seed(&[0x61u8; RECOVERY_SEED_LEN]));

    // Domain separation: never a prefix of the 32-byte X25519 derivation's
    // expansion, and never equal to the X25519 secret's clamped bytes.
    let x25519 = recovery_x25519_secret(&seed);
    assert_ne!(&a[..32], x25519.to_bytes().as_slice());
}

#[test]
fn invite_mlkem_seed_is_deterministic_and_domain_separated() {
    let secret = [0x40u8; INVITE_SECRET_LEN];
    let a = invite_mlkem_seed(&secret);
    assert_eq!(a, invite_mlkem_seed(&secret));
    assert_eq!(a.len(), MLKEM_SEED_LEN);
    assert_ne!(a, invite_mlkem_seed(&[0x41u8; INVITE_SECRET_LEN]));

    let x25519 = invite_x25519_secret(&secret);
    assert_ne!(&a[..32], x25519.to_bytes().as_slice());
}
