//! Hard protocol limits for the sync envelope format.
//!
//! Every numeric limit that guards the wire format lives here (or in
//! `threestrands_sync_protocol` when shared with payload validation, and
//! re-exported here) so a single module answers "what is the largest X we
//! accept" for the whole crate. Do not duplicate or silently re-derive
//! these bounds elsewhere.

/// Largest zstd-compressed body accepted for one logical message, before
/// chunking. Bounds both the encoder's output and the decoder's expectation.
pub const MAX_COMPRESSED_BYTES: usize = 4 * 1024 * 1024;

/// Largest decompressed canonical body accepted for one logical message.
/// Enforced against both the declared length and the actual decompressed
/// byte count, so a lying header cannot be used to skip the check.
pub const MAX_DECOMPRESSED_BYTES: usize = 32 * 1024 * 1024;

/// Largest total byte count accepted after concatenating every chunk's
/// payload back together, independent of the compressed/decompressed
/// limits above. This is the guard against a message that stays under the
/// per-field limits but chunks itself into an unreasonable total.
pub const MAX_REASSEMBLED_BYTES: usize = MAX_COMPRESSED_BYTES + 4_096;

/// Most file bytes one sealed attachment part may carry. A file larger than
/// this is split into several parts, each its own message. Files rarely
/// compress (photos, PDFs), so a part must fit under
/// [`MAX_COMPRESSED_BYTES`] uncompressed, with room for its framing.
pub const MAX_ATTACHMENT_PART_BYTES: usize = 3 * 1024 * 1024;

/// Most parts one attachment may be split into.
pub const MAX_ATTACHMENT_PARTS: u32 = 64;

/// Most fields one replica snapshot may hold. A snapshot is a device's
/// whole synchronized state (tasks, snippets, preferences, and so on), so
/// this bounds how large that state can grow; the message size limits
/// above bound it in bytes too.
pub const MAX_SNAPSHOT_FIELDS: usize = 250_000;

/// Most values one field may hold at once: one, plus every concurrent value
/// still in conflict with it.
pub const MAX_VALUES_PER_FIELD: usize = 64;

/// Maximum byte length of an entity id, field name, and serialized single
/// field value. Defined once in `threestrands_sync_protocol` (the base crate
/// shared by protocol validation and this envelope format) and re-exported
/// here so both crates share one definition without duplicating literals.
pub use threestrands_sync_protocol::{MAX_ENTITY_ID_BYTES, MAX_FIELD_NAME_BYTES, MAX_VALUE_BYTES};

/// Maximum number of chunks a single logical message may be split into.
pub const MAX_CHUNKS_PER_MESSAGE: usize = 4_096;

/// Ceiling for a single chunk's padded plaintext size. Also the largest
/// entry in [`PADDING_BUCKETS`].
pub const MAX_CHUNK_PLAINTEXT_BYTES: usize = 256 * 1024;

/// Largest wire byte length of a single encrypted envelope chunk:
/// header, nonce, largest padded plaintext bucket, and AEAD tag.
pub const MAX_CHUNK_WIRE_BYTES: usize = crate::header::HEADER_LEN
    + crate::header::NONCE_LEN
    + MAX_CHUNK_PLAINTEXT_BYTES
    + crate::header::TAG_LEN;

/// Padding buckets a chunk's plaintext is rounded up into, ascending and
/// terminating at [`MAX_CHUNK_PLAINTEXT_BYTES`]. Padding hides the exact
/// content length from anyone observing object sizes in a transport.
pub const PADDING_BUCKETS: &[usize] = &[4_096, 16_384, 65_536, MAX_CHUNK_PLAINTEXT_BYTES];

/// Largest logical clock value (sequence-vector counter, snapshot value
/// counter, Lamport clock, or snapshot state sequence) accepted on the wire.
/// Bounded to `i64::MAX` so signed 64-bit SQLite storage never wraps negative
/// or disagrees with unsigned in-memory ordering.
pub const MAX_LOGICAL_CLOCK: u64 = i64::MAX as u64;

/// Most devices one snapshot's causal context may name. Far above any real
/// sync group; bounds the work a hostile snapshot can cause.
pub const MAX_SEQUENCE_VECTOR_ENTRIES: usize = 1_024;

/// Most devices one enrollment grant, invitation, or key rotation's roster
/// may carry. Bounds unauthenticated decode work and key-wrapping fan-out.
pub const MAX_ROSTER_ENTRIES: usize = 256;

/// Most sealed epoch-key stanzas one key rotation may carry: one per active
/// device in the roster plus one for the recovery key.
pub const MAX_SEALED_STANZAS: usize = MAX_ROSTER_ENTRIES + 1;

/// Most earlier-epoch keys one enrollment grant or invitation may carry.
/// Every join code rotates the epoch, so this bounds how many rotations a
/// group can accumulate before a new device can no longer be handed its
/// whole history; about 100 bytes per entry.
pub const MAX_EARLIER_EPOCH_KEYS: usize = 1_024;

/// Longest join code text accepted, after whitespace is removed. Far above
/// a real code (a few connectors with credentials is well under 4 KiB);
/// bounds the work a pasted blob can cause.
pub const MAX_JOIN_CODE_CHARS: usize = 64 * 1024;

/// Most connectors one join code may carry.
pub const MAX_JOIN_CONNECTORS: usize = 8;

/// Longest inviter or joining-device name carried by a join code or
/// redemption, in characters. Matches the app's device-name limit.
pub const MAX_JOIN_NAME_CHARS: usize = 60;

/// Longest connector kind tag in a join code, in bytes.
pub const MAX_JOIN_CONNECTOR_KIND_BYTES: usize = 32;

/// Longest non-secret connector config (JSON) in a join code, in bytes.
pub const MAX_JOIN_CONNECTOR_CONFIG_BYTES: usize = 4 * 1024;

/// Longest connector secret (JSON) in a join code, in bytes. Room for an
/// S3 session token.
pub const MAX_JOIN_CONNECTOR_SECRETS_BYTES: usize = 12 * 1024;

/// Longest organization join code text accepted, after whitespace is removed.
pub const MAX_ORG_CODE_CHARS: usize = 32 * 1024;

/// Longest organization name or OAuth display name in an organization join code.
pub const MAX_ORG_NAME_CHARS: usize = 80;

/// Longest OAuth client_id or client_secret carried in an organization join code.
pub const MAX_ORG_CREDENTIAL_FIELD_CHARS: usize = 512;

/// Longest Google Cloud project_id hint carried in an organization join code.
pub const MAX_ORG_PROJECT_ID_CHARS: usize = 128;

/// Most Workspace domain hints carried in an organization join code.
pub const MAX_ORG_DOMAINS: usize = 16;

/// Longest DNS hostname domain hint carried in an organization join code.
pub const MAX_ORG_DOMAIN_CHARS: usize = 253;

/// Most read-only manifest sources one organization channel may list.
pub const MAX_ORG_SOURCES: usize = 4;

/// Longest source kind tag in an organization channel, in bytes.
pub const MAX_ORG_SOURCE_KIND_BYTES: usize = 32;

/// Longest non-secret source config JSON in an organization channel, in bytes.
pub const MAX_ORG_SOURCE_CONFIG_BYTES: usize = 4 * 1024;

/// Longest read-only source secrets JSON in an organization channel, in bytes.
pub const MAX_ORG_SOURCE_SECRETS_BYTES: usize = 8 * 1024;

/// Largest signed organization manifest envelope accepted when polling a channel.
pub const MAX_ORG_MANIFEST_ENVELOPE_BYTES: usize = 256 * 1024;

/// Most Google Desktop OAuth clients carried in a single organization manifest.
pub const MAX_ORG_MANIFEST_OAUTH_CLIENTS: usize = 8;
/// Maximum size of an optional PNG logo in an organization update.
pub const MAX_ORG_LOGO_PNG_BYTES: usize = 128 * 1024;

/// ML-KEM-768 seed length in bytes (FIPS 203 `d || z`): the only persisted
/// form of an ML-KEM private key in this crate. The expanded decapsulation
/// key is always re-derived from the seed on use and never stored.
pub const MLKEM_SEED_LEN: usize = 64;

/// ML-KEM-768 encapsulation key length in bytes.
pub const MLKEM_PUBLIC_KEY_LEN: usize = 1_184;

/// ML-KEM-768 ciphertext length in bytes.
pub const MLKEM_CIPHERTEXT_LEN: usize = 1_088;

/// ML-KEM-768 shared secret length in bytes.
pub const MLKEM_SHARED_SECRET_LEN: usize = 32;

/// Leading format byte of a hybrid sealed box (wire version 2).
/// A box whose first byte is not this is refused.
pub const SEALED_BOX_V2_VERSION: u8 = 0x02;

/// ML-DSA-65 seed length in bytes (FIPS 204): the only persisted form of an
/// ML-DSA private key in this crate. The expanded signing key is always
/// re-derived from the seed on use and never stored.
pub const MLDSA_SEED_LEN: usize = 32;

/// ML-DSA-65 verifying (public) key length in bytes.
pub const MLDSA_PUBLIC_KEY_LEN: usize = 1_952;

/// ML-DSA-65 signature length in bytes.
pub const MLDSA_SIGNATURE_LEN: usize = 3_309;

/// Combined hybrid signature length in bytes: `ed25519(64) || mldsa65(3309)`.
pub const HYBRID_SIGNATURE_LEN: usize = 64 + MLDSA_SIGNATURE_LEN;

/// SHA-256 hash length of an organization channel's ML-DSA-65 verifying key,
/// pinned in `TSORG2-` codes and `OrgManifest::next_mldsa_verify_key_hash`.
pub const ORG_MLDSA_VERIFY_KEY_HASH_LEN: usize = 32;
