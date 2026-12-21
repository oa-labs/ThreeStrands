//! Schema migration v163: harvested verified S/MIME sender certificates
//! (`smime_certificates`). One row per (account, address, certificate):
//! a trusted signer's leaf certificate saved at verification time so
//! Phase 3 outbound encryption has recipient certificates ready.
//! Certificates outlive their source message (`ON DELETE SET NULL`) but
//! not their account (purged with it in `db::accounts`).

use super::error;

pub(super) fn to_v163(tx: &rusqlite::Transaction) -> Result<(), String> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS smime_certificates (
             account_id TEXT NOT NULL,
             email TEXT NOT NULL,
             sha256_fingerprint TEXT NOT NULL,
             certificate_der BLOB NOT NULL,
             subject TEXT NOT NULL,
             issuer TEXT NOT NULL,
             not_before TEXT NOT NULL,
             not_after TEXT NOT NULL,
             first_seen_at TEXT NOT NULL,
             last_seen_at TEXT NOT NULL,
             source_message_id TEXT NULL REFERENCES messages(id) ON DELETE SET NULL,
             PRIMARY KEY (account_id, email, sha256_fingerprint)
         );",
    )
    .map_err(error)?;
    Ok(())
}
