//! Schema migration v159: separate non-link prose from wiki links in `note_search`.

use super::{ensure_note_search_schema, error};

pub(super) fn to_v159(tx: &rusqlite::Transaction) -> Result<(), String> {
    ensure_note_search_schema(tx)?;
    crate::db::notes::rebuild_search_index(tx).map_err(error)
}
