//! Schema migration v165: when a recording's review was dismissed
//! (`review_dismissed_at` on `meeting_recordings`). NULL until the user
//! chooses Don't Review in Review Follow-through; a dismissed recording
//! leaves the tray's Review list and is no longer auto-summarized. The
//! recording, its audio, and its transcript stay. Device-local, like
//! everything about recordings: never replicated or exported.

use super::error;

pub(super) fn to_v165(tx: &rusqlite::Transaction) -> Result<(), String> {
    let exists: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('meeting_recordings') \
             WHERE name='review_dismissed_at')",
            [],
            |row| row.get(0),
        )
        .map_err(error)?;
    if !exists {
        tx.execute_batch("ALTER TABLE meeting_recordings ADD COLUMN review_dismissed_at TEXT;")
            .map_err(error)?;
    }
    Ok(())
}
