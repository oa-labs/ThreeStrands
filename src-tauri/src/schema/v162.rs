//! Schema migration v162: persisted client-side S/MIME verdicts
//! (`message_smime_verification`, Mail Verification Stage 4a). One row
//! per message, written once when ThreeStrands first verifies the
//! message; the row cascades with its message (and therefore with its
//! account, whose threads cascade to messages).

use super::error;

pub(super) fn to_v162(tx: &rusqlite::Transaction) -> Result<(), String> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS message_smime_verification (
             message_id TEXT PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
             kind TEXT NOT NULL CHECK(kind IN ('detachedSigned','opaqueSigned','encrypted')),
             status TEXT NOT NULL CHECK(status IN ('trusted','expired','untrustedIssuer','revoked','trustUnavailable','emailMismatch','wrongUsage','invalidSignature','weakAlgorithm','malformed','certificateMissing','unsupportedEncrypted')),
             signers TEXT NOT NULL,
             verified_at TEXT NOT NULL
         );",
    )
    .map_err(error)?;
    Ok(())
}
