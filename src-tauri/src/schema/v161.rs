//! Schema migration v161: persisted client-side DKIM verdicts
//! (`message_verification`, Mail Verification Stage 2c). One row per
//! message, written once when ThreeStrands first verifies the message;
//! the row cascades with its message (and therefore with its account,
//! whose threads cascade to messages).

use super::error;

pub(super) fn to_v161(tx: &rusqlite::Transaction) -> Result<(), String> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS message_verification (
             message_id TEXT PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
             dkim_summary TEXT NOT NULL CHECK(dkim_summary IN ('aligned_pass','unaligned_pass','crypto_failure','neutral')),
             dkim_neutral_reason TEXT NULL,
             dmarc TEXT NULL CHECK(dmarc IS NULL OR dmarc IN ('pass','no_policy')),
             from_domain TEXT NULL,
             signer_domains TEXT NOT NULL,
             signatures TEXT NOT NULL,
             one_click_url TEXT NULL,
             verified_at TEXT NOT NULL
         );",
    )
    .map_err(error)?;
    Ok(())
}
