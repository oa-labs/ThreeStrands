//! Schema migration v164: per-sending-identity S/MIME signing
//! preferences (`signing_preferences`). One row per (account, sending
//! address): whether to sign by default, and an optional pinned
//! signing-certificate fingerprint (lower-case hex SHA-256). Only the
//! non-secret preference lives here — keys and certificates stay in
//! the OS store. Rows are purged with their account in
//! `db::accounts`.

use super::error;

pub(super) fn to_v164(tx: &rusqlite::Transaction) -> Result<(), String> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS signing_preferences (
             account_id TEXT NOT NULL,
             address TEXT NOT NULL,
             sign_by_default INTEGER NOT NULL DEFAULT 0,
             certificate_fingerprint TEXT NULL,
             PRIMARY KEY (account_id, address)
         );",
    )
    .map_err(error)?;
    Ok(())
}
