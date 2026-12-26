//! Schema migration v166: prompt-cache token counts on `ai_usage`.
//! `cache_read_input_tokens` and `cache_creation_input_tokens` sit beside
//! `input_tokens` (which now excludes cache tokens) so each part settles
//! at its own rate. Existing rows start at zero of each.

use super::error;

pub(super) fn to_v166(tx: &rusqlite::Transaction) -> Result<(), String> {
    for column in ["cache_read_input_tokens", "cache_creation_input_tokens"] {
        let exists: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('ai_usage') \
                 WHERE name=?1)",
                [column],
                |row| row.get(0),
            )
            .map_err(error)?;
        if !exists {
            tx.execute_batch(&format!(
                "ALTER TABLE ai_usage ADD COLUMN {column} INTEGER NOT NULL DEFAULT 0;"
            ))
            .map_err(error)?;
        }
    }
    Ok(())
}
