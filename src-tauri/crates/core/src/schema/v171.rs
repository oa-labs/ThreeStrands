//! Logical snooze identity across Gmail canonical and legacy hashed thread IDs.
//!
//! A Gmail conversation can be addressed by its native hexadecimal thread ID
//! (Gmail API / converted IMAP) or by `imap:gmail-thread:<sha256>` (plain
//! Gmail-over-IMAP). Snooze records are keyed by the local thread ID, so the
//! same conversation can carry different snooze IDs on different devices.
//! `snooze_aliases` records the equivalence; `conversation_snoozes.local_alias`
//! marks device-local mirror rows derived from a replicated record under an
//! alias so they are never published as independent entities.

use super::error;

pub(super) fn to_v171(tx: &rusqlite::Transaction) -> Result<(), String> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS snooze_aliases (
            account_id TEXT NOT NULL,
            alias_id TEXT NOT NULL,
            logical_id TEXT NOT NULL,
            PRIMARY KEY (account_id, alias_id)
        );
        CREATE INDEX IF NOT EXISTS snooze_aliases_logical ON snooze_aliases(account_id, logical_id);",
    )
    .map_err(error)?;
    let has_column: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('conversation_snoozes') WHERE name='local_alias')",
            [],
            |row| row.get(0),
        )
        .map_err(error)?;
    if !has_column {
        tx.execute_batch(
            "ALTER TABLE conversation_snoozes ADD COLUMN local_alias INTEGER NOT NULL DEFAULT 0;",
        )
        .map_err(error)?;
    }
    // The native Gmail ID and whatever local thread ID this device bound it to
    // are equivalent. The legacy `imap:gmail-thread:<hash>` form is added by the
    // startup reconciliation in `db::snoozes` (SHA-256 is computed in Rust).
    tx.execute_batch(
        "INSERT OR IGNORE INTO snooze_aliases(account_id, alias_id, logical_id)
         SELECT account_id, account_id || ':' || gmail_thread_id, account_id || ':' || gmail_thread_id
         FROM imap_gmail_threads;
         INSERT OR IGNORE INTO snooze_aliases(account_id, alias_id, logical_id)
         SELECT account_id, account_id || ':' || thread_id, account_id || ':' || gmail_thread_id
         FROM imap_gmail_threads;",
    )
    .map_err(error)?;
    Ok(())
}
