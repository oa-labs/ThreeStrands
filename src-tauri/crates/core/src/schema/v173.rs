//! Add per-account attachment download mode to `imap_account_settings`.

use super::error;

pub(super) fn to_v173(tx: &rusqlite::Transaction) -> Result<(), String> {
    let exists: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('imap_account_settings') WHERE name='attachment_download_mode')",
            [],
            |row| row.get(0),
        )
        .map_err(error)?;
    if !exists {
        tx.execute_batch(
            "ALTER TABLE imap_account_settings
             ADD COLUMN attachment_download_mode TEXT NOT NULL DEFAULT 'automatic';",
        )
        .map_err(error)?;
    }
    Ok(())
}
