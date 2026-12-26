//! Shared note service helpers for MCP note writes (bead
//! `threestrands-4xt.2`, `docs/agent-domain-tools-design.md` Domain 2).
//! The daily-append path is shared so the fence, size, and joining rules
//! live in one place; every write kicks replicated sync through
//! [`super::kick_if_active`] exactly like the Tauri commands.

use std::sync::Arc;

use crate::db::Database;
use crate::mcp::policy;
use crate::models::Note;
use crate::replicated_sync::ReplicatedSync;

/// Joins `new_text` onto a daily note's existing body.
///
/// Refuses blank text, an existing body or new text ending inside an
/// unclosed code fence (via [`crate::note_entities::parse`] on both), and
/// a joined body over [`policy::MAX_NOTE_BODY_BYTES`]. Joining is clean:
/// a non-empty body is separated from the new text by one blank line,
/// without doubling blank lines the body already ends with.
pub(crate) fn joined_daily_body(existing: &str, new_text: &str) -> Result<String, String> {
    if new_text.trim().is_empty() {
        return Err("text must not be empty".to_string());
    }
    if !existing.is_empty() {
        let parsed = crate::note_entities::parse("", existing)?;
        if parsed.unclosed_fence {
            return Err(
                "This note ends inside a code block. Close the code block before appending to it."
                    .to_string(),
            );
        }
    }
    let parsed = crate::note_entities::parse("", new_text)?;
    if parsed.unclosed_fence {
        return Err("Close the code block before appending to the note.".to_string());
    }
    let joined = if existing.is_empty() {
        new_text.to_string()
    } else if existing.ends_with("\n\n") {
        format!("{existing}{new_text}")
    } else if existing.ends_with('\n') {
        format!("{existing}\n{new_text}")
    } else {
        format!("{existing}\n\n{new_text}")
    };
    if joined.len() > policy::MAX_NOTE_BODY_BYTES {
        return Err(format!(
            "note body is over {} bytes",
            policy::MAX_NOTE_BODY_BYTES
        ));
    }
    Ok(joined)
}

/// Kicks replicated sync after a note write, when sync is active.
pub(crate) fn kick_notes_sync(db: &Database, replicated: Option<&ReplicatedSync>) {
    super::kick_if_active(db, replicated);
}

/// Why an [`append_daily_note`] call was refused. `NotFound` covers a
/// missing-but-excluded/trashed daily note indistinguishably; `Stale`
/// never carries note content.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum AppendDailyNoteError {
    NotFound,
    Stale,
    Message(String),
}

/// Appends `text` to the daily note for `date`, honoring optimistic
/// concurrency: `expected_updated_at` must match the note's current
/// `updated_at` (`None` when the day has no note). A daily note that is
/// trashed or marked Exclude from AI answers as not found and nothing is
/// written. On success replicated sync is kicked.
pub(crate) async fn append_daily_note(
    db: Arc<Database>,
    replicated: Option<ReplicatedSync>,
    date: String,
    text: String,
    expected_updated_at: Option<String>,
) -> Result<Note, AppendDailyNoteError> {
    let database = db.clone();
    let lookup_date = date.clone();
    let current = crate::run_database_task(move || database.get_daily_note(&lookup_date))
        .await
        .map_err(|error| AppendDailyNoteError::Message(error.to_string()))?;
    if let Some(note) = &current {
        if note.exclude_from_ai || note.trashed {
            return Err(AppendDailyNoteError::NotFound);
        }
    }
    let current_updated_at = current.as_ref().map(|note| note.updated_at.clone());
    if current_updated_at != expected_updated_at {
        return Err(AppendDailyNoteError::Stale);
    }
    let existing_body = current
        .as_ref()
        .map(|note| note.body.clone())
        .unwrap_or_default();
    let joined = joined_daily_body(&existing_body, &text).map_err(AppendDailyNoteError::Message)?;
    let database = db.clone();
    let save_date = date.clone();
    let expected = expected_updated_at.clone();
    let save = crate::run_database_task(move || {
        database.save_daily_note_edit(&save_date, &joined, expected.as_deref())
    })
    .await
    .map_err(|error| AppendDailyNoteError::Message(error.to_string()))?;
    if !save.saved {
        return Err(AppendDailyNoteError::Stale);
    }
    let note = save.note.ok_or(AppendDailyNoteError::Stale)?;
    kick_notes_sync(&db, replicated.as_ref());
    Ok(note)
}
