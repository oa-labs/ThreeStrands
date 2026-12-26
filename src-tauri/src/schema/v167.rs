//! Schema migration v167: files attached to tasks. A file's description is
//! a replicated entity (`EntityType::TaskAttachment`); its bytes stay here
//! (`task_attachment_data`) and travel to other devices as sealed objects
//! of their own, like note attachments (v101). `sealed_by` and `index_cid`
//! stay NULL until this device or another has sealed the bytes;
//! `task_attachment_objects` lists the objects this device sealed, so it
//! can remove them from its connectors once the attachment is deleted.
//! The `fetch_*` columns pace downloading another device's file.
//! `source_message_id` / `source_attachment_id` remember the mail
//! attachment a file was copied from, when it was.

use super::error;

pub(super) fn to_v167(tx: &rusqlite::Transaction) -> Result<(), String> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS task_attachments (
            id TEXT PRIMARY KEY,
            task_id TEXT NOT NULL,
            name TEXT NOT NULL,
            mime_type TEXT NOT NULL,
            size INTEGER NOT NULL,
            sha256 TEXT NOT NULL,
            created_at TEXT NOT NULL,
            source_message_id TEXT,
            source_attachment_id TEXT,
            sealed_by TEXT,
            index_cid TEXT,
            fetch_attempts INTEGER NOT NULL DEFAULT 0,
            fetch_after TEXT,
            fetch_error TEXT
        );
        CREATE INDEX IF NOT EXISTS task_attachments_by_task ON task_attachments(task_id);
        CREATE TABLE IF NOT EXISTS task_attachment_data (
            id TEXT PRIMARY KEY,
            bytes BLOB NOT NULL
        );
        CREATE TABLE IF NOT EXISTS task_attachment_objects (
            attachment_id TEXT NOT NULL,
            cid TEXT NOT NULL,
            PRIMARY KEY(attachment_id, cid)
        );",
    )
    .map_err(error)?;
    Ok(())
}
