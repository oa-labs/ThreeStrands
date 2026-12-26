//! Files attached to tasks.
//!
//! A task attachment's description (name, type, size, hash) is one
//! replicated entity (`EntityType::TaskAttachment`); its bytes stay in
//! `task_attachment_data` and travel to other devices as sealed objects
//! of their own, so a file never rides in, or grows, a snapshot. An
//! attachment is recorded in the replica only once its bytes are sealed
//! (see `replicated_sync::seal_task_attachments`), so another device never
//! learns of a file it has no way to fetch. This mirrors
//! `db::note_attachments`; the shared cleaning, typing, and size helpers
//! live there so the two can't drift apart.
//!
//! An attachment lives as long as its task: deleting the task (locally as
//! a synced deletion) deletes its attachments on every device.

use std::collections::BTreeSet;

use chrono::{Duration, Utc};
use rusqlite::{params, OptionalExtension, Transaction};
use serde_json::{json, Value};
use threestrands_sync_protocol::{
    EntityType, MAX_SYNCED_TASK_ATTACHMENTS, MAX_TASK_ATTACHMENT_BYTES,
};

use super::note_attachments::{
    check_attachment_size_at, clean_name, sha256_hex, stored_mime_type, AttachmentFetch,
    SealedAttachment, MAX_FETCH_BACKOFF_MINUTES,
};
use super::notes::sync_recording;
use super::sync_state::{
    record_replicated_deletion_in_transaction, record_replicated_write_in_transaction,
};
use super::tasks::create_task_in_tx;
use super::{Database, DatabaseError, DbResult};
use crate::image_format;
use crate::models::{CreateTaskRequest, TaskAttachment, ThreadTask};
use crate::replicated_sync::{encode_id, random_id};

const COLUMNS: &str = "a.id, a.task_id, a.name, a.mime_type, a.size, a.created_at, \
     a.source_message_id, a.source_attachment_id, \
     EXISTS(SELECT 1 FROM task_attachment_data d WHERE d.id=a.id)";

const TOO_LARGE: &str = "This file is larger than 20 MB, the most a task can hold.";
const TOO_MANY: &str = "Tasks already hold 2,000 files, the most they can sync. Delete tasks with files you no longer need to add more.";

fn attachment_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<TaskAttachment> {
    let mime_type: String = row.get(3)?;
    Ok(TaskAttachment {
        id: row.get(0)?,
        task_id: row.get(1)?,
        name: row.get(2)?,
        image: image_format::is_supported_raster_mime(&mime_type),
        mime_type,
        size: row.get::<_, i64>(4)? as u64,
        created_at: row.get(5)?,
        source_message_id: row.get(6)?,
        source_attachment_id: row.get(7)?,
        available: row.get(8)?,
    })
}

/// One file to attach when a task is created. `declared_type` is what the
/// picker said the type was; the stored type is sniffed from the bytes,
/// like every other attachment. The source fields name the mail
/// attachment the file was copied from, when it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddedTaskFile {
    pub name: String,
    pub declared_type: String,
    pub bytes: Vec<u8>,
    pub source_message_id: Option<String>,
    pub source_attachment_id: Option<String>,
}

/// Refuses a file larger than a task can hold, before anything copies it.
pub(crate) fn check_task_attachment_size(bytes: usize) -> DbResult<()> {
    check_attachment_size_at(bytes, MAX_TASK_ATTACHMENT_BYTES, TOO_LARGE)
}

fn check_source(value: Option<&str>, field: &str) -> DbResult<Option<String>> {
    match value {
        None | Some("") => Ok(None),
        Some(value) if value.chars().count() <= 2_048 => Ok(Some(value.to_string())),
        Some(_) => Err(DatabaseError::invalid(format!("{field} is too long"))),
    }
}

/// Stores a file as attachment `id` of `task_id`, within the caller's
/// transaction, after the size and count checks every new file gets.
#[allow(clippy::too_many_arguments)]
fn insert_task_attachment(
    tx: &Transaction<'_>,
    id: &str,
    task_id: &str,
    name: &str,
    declared_type: &str,
    bytes: &[u8],
    source_message_id: Option<&str>,
    source_attachment_id: Option<&str>,
) -> DbResult<()> {
    check_attachment_size_at(bytes.len(), MAX_TASK_ATTACHMENT_BYTES, TOO_LARGE)?;
    let source_message_id = check_source(source_message_id, "Source message")?;
    let source_attachment_id = check_source(source_attachment_id, "Source attachment")?;
    let count: i64 = tx.query_row("SELECT COUNT(*) FROM task_attachments", [], |row| {
        row.get(0)
    })?;
    if count as usize >= MAX_SYNCED_TASK_ATTACHMENTS {
        return Err(DatabaseError::invalid(TOO_MANY));
    }
    tx.execute(
        "INSERT INTO task_attachments(id, task_id, name, mime_type, size, sha256, created_at, source_message_id, source_attachment_id)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9)",
        params![
            id,
            task_id,
            clean_name(name),
            stored_mime_type(declared_type, bytes),
            bytes.len() as i64,
            sha256_hex(bytes),
            Utc::now().to_rfc3339(),
            source_message_id,
            source_attachment_id,
        ],
    )?;
    tx.execute(
        "INSERT INTO task_attachment_data(id, bytes) VALUES (?1, ?2)",
        params![id, bytes],
    )?;
    Ok(())
}

/// The synchronized fields of a sealed attachment.
fn sync_payload(tx: &Transaction<'_>, id: &str) -> DbResult<Option<Value>> {
    Ok(tx
        .query_row(
            "SELECT task_id, name, mime_type, size, sha256, created_at, sealed_by, index_cid, source_message_id, source_attachment_id
             FROM task_attachments WHERE id=?1 AND index_cid IS NOT NULL",
            [id],
            |row| {
                let mut payload = json!({
                    "id": id,
                    "taskId": row.get::<_, String>(0)?,
                    "name": row.get::<_, String>(1)?,
                    "mimeType": row.get::<_, String>(2)?,
                    "size": row.get::<_, i64>(3)?,
                    "sha256": row.get::<_, String>(4)?,
                    "createdAt": row.get::<_, String>(5)?,
                    "sealedBy": row.get::<_, String>(6)?,
                    "index": row.get::<_, String>(7)?,
                });
                if let Some(source) = row.get::<_, Option<String>>(8)? {
                    payload["sourceMessageId"] = Value::String(source);
                }
                if let Some(source) = row.get::<_, Option<String>>(9)? {
                    payload["sourceAttachmentId"] = Value::String(source);
                }
                Ok(payload)
            },
        )
        .optional()?)
}

fn in_replica(tx: &Transaction<'_>, id: &str) -> DbResult<bool> {
    Ok(tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sync_values WHERE entity_type=?1 AND entity_id=?2)",
        params![EntityType::TaskAttachment.as_str(), id],
        |row| row.get(0),
    )?)
}

/// Schedules the objects this device sealed for `id` to be deleted from
/// each connector that has them, once a snapshot without the attachment is
/// published there, and drops any delivery still waiting.
fn retire_sealed_objects(tx: &Transaction<'_>, id: &str) -> DbResult<()> {
    let sequence: i64 = tx
        .query_row(
            "SELECT state_sequence FROM sync_local_state WHERE id=1",
            [],
            |row| row.get(0),
        )
        .optional()?
        .unwrap_or(0);
    let cids: Vec<String> = {
        let mut statement =
            tx.prepare("SELECT cid FROM task_attachment_objects WHERE attachment_id=?1")?;
        let rows = statement.query_map([id], |row| row.get(0))?;
        rows.collect::<Result<_, _>>()?
    };
    for cid in cids {
        tx.execute(
            "INSERT OR IGNORE INTO sync_retired_objects(cid, transport_instance_id, state_sequence)
             SELECT cid, transport_instance_id, ?2 FROM sync_deliveries WHERE cid=?1 AND state='delivered'",
            params![cid, sequence],
        )?;
        tx.execute("DELETE FROM sync_deliveries WHERE cid=?1", [&cid])?;
        tx.execute("DELETE FROM sync_objects WHERE cid=?1", [&cid])?;
    }
    tx.execute(
        "DELETE FROM task_attachment_objects WHERE attachment_id=?1",
        [id],
    )?;
    Ok(())
}

fn remove(tx: &Transaction<'_>, id: &str) -> DbResult<()> {
    retire_sealed_objects(tx, id)?;
    tx.execute("DELETE FROM task_attachment_data WHERE id=?1", [id])?;
    tx.execute("DELETE FROM task_attachments WHERE id=?1", [id])?;
    Ok(())
}

/// Deletes every attachment of `task_id` in the caller's transaction.
/// When `record_sync` is true, also records tombstones for attachments
/// already in the replica (skipped while materializing a remote deletion
/// or wiping a local account copy).
pub(super) fn delete_task_attachments_for_task(
    tx: &Transaction<'_>,
    task_id: &str,
    record_sync: bool,
) -> DbResult<()> {
    let ids: Vec<String> = {
        let mut statement = tx.prepare("SELECT id FROM task_attachments WHERE task_id=?1")?;
        let rows = statement.query_map([task_id], |row| row.get(0))?;
        rows.collect::<Result<_, _>>()?
    };
    for id in ids {
        let recorded = record_sync && in_replica(tx, &id)?;
        remove(tx, &id)?;
        if recorded {
            record_replicated_deletion_in_transaction(tx, EntityType::TaskAttachment, &id)?;
        }
    }
    Ok(())
}

impl Database {
    /// Creates a task and attaches `files` to it, atomically: a file that
    /// is too large, or one too many, leaves no task behind. Each file is
    /// sealed for other devices on the next sync, like an attachment
    /// added later.
    pub fn create_task_with_attachments(
        &self,
        request: &CreateTaskRequest,
        completed: bool,
        files: &[AddedTaskFile],
    ) -> DbResult<ThreadTask> {
        for file in files {
            check_task_attachment_size(file.bytes.len())?;
        }
        self.with_transaction(|tx| {
            let already_completed = if completed {
                match (&request.thread_id, &request.source_message_id) {
                    (Some(thread_id), Some(message_id)) => tx
                        .query_row(
                            "SELECT EXISTS(SELECT 1 FROM tasks WHERE account_id=?1 AND thread_id=?2 AND source_message_id=?3 AND status='completed')",
                            params![request.account_id, thread_id, message_id],
                            |row| row.get(0),
                        )?,
                    _ => false,
                }
            } else {
                false
            };
            let task = create_task_in_tx(tx, request, completed)?;
            // A retry for an already-completed email task returns it unchanged
            // instead of duplicating attachments onto it.
            if !already_completed {
                for file in files {
                    let id = encode_id(&random_id());
                    insert_task_attachment(
                        tx,
                        &id,
                        &task.id,
                        &file.name,
                        &file.declared_type,
                        &file.bytes,
                        file.source_message_id.as_deref(),
                        file.source_attachment_id.as_deref(),
                    )?;
                }
            }
            Ok(task)
        })
    }

    /// Stores a file on an existing task and returns it. The file is
    /// sealed for other devices on the next sync.
    #[allow(clippy::too_many_arguments)]
    pub fn add_task_attachment(
        &self,
        task_id: &str,
        name: &str,
        declared_type: &str,
        bytes: &[u8],
        source_message_id: Option<&str>,
        source_attachment_id: Option<&str>,
    ) -> DbResult<TaskAttachment> {
        check_task_attachment_size(bytes.len())?;
        let id = encode_id(&random_id());
        self.with_transaction(|tx| {
            let exists: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM tasks WHERE id=?1)",
                [task_id],
                |row| row.get(0),
            )?;
            if !exists {
                return Err(DatabaseError::NotFound("Task"));
            }
            insert_task_attachment(
                tx,
                &id,
                task_id,
                name,
                declared_type,
                bytes,
                source_message_id,
                source_attachment_id,
            )
        })?;
        self.task_attachment(&id)?
            .ok_or(DatabaseError::NotFound("Attachment"))
    }

    pub fn task_attachment(&self, id: &str) -> DbResult<Option<TaskAttachment>> {
        self.with_connection(|connection| {
            Ok(connection
                .query_row(
                    &format!("SELECT {COLUMNS} FROM task_attachments a WHERE a.id=?1"),
                    [id],
                    attachment_from_row,
                )
                .optional()?)
        })
    }

    /// An attachment and its bytes, when this device has them.
    pub fn task_attachment_bytes(&self, id: &str) -> DbResult<Option<(TaskAttachment, Vec<u8>)>> {
        let Some(attachment) = self.task_attachment(id)? else {
            return Ok(None);
        };
        let bytes: Option<Vec<u8>> = self.with_connection(|connection| {
            Ok(connection
                .query_row(
                    "SELECT bytes FROM task_attachment_data WHERE id=?1",
                    [id],
                    |row| row.get(0),
                )
                .optional()?)
        })?;
        Ok(bytes.map(|bytes| (attachment, bytes)))
    }

    /// The attachments of one task, or of every task when `task_id` is
    /// `None`, oldest first.
    pub fn list_task_attachments(&self, task_id: Option<&str>) -> DbResult<Vec<TaskAttachment>> {
        self.with_connection(|connection| {
            match task_id {
                Some(task_id) => {
                    let mut statement = connection.prepare(&format!(
                        "SELECT {COLUMNS} FROM task_attachments a WHERE a.task_id=?1 ORDER BY a.created_at, a.id",
                    ))?;
                    let rows = statement.query_map([task_id], attachment_from_row)?;
                    Ok(rows.collect::<Result<Vec<_>, _>>()?)
                }
                None => {
                    let mut statement = connection.prepare(&format!(
                        "SELECT {COLUMNS} FROM task_attachments a ORDER BY a.created_at, a.id",
                    ))?;
                    let rows = statement.query_map([], attachment_from_row)?;
                    Ok(rows.collect::<Result<Vec<_>, _>>()?)
                }
            }
        })
    }

    /// Removes a task's file, on every device once the replica holds it.
    /// Returns whether the file was there.
    pub fn delete_task_attachment(&self, id: &str) -> DbResult<bool> {
        self.with_transaction(|tx| {
            let exists: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM task_attachments WHERE id=?1)",
                [id],
                |row| row.get(0),
            )?;
            if !exists {
                return Ok(false);
            }
            let recorded = in_replica(tx, id)?;
            remove(tx, id)?;
            if recorded {
                record_replicated_deletion_in_transaction(tx, EntityType::TaskAttachment, id)?;
            }
            Ok(true)
        })
    }
}

// ---- Sync ----

impl Database {
    /// Attachments whose bytes this device holds but hasn't sealed for the
    /// current group yet. Empty while sync isn't recording.
    pub(crate) fn task_attachments_to_seal(&self) -> DbResult<Vec<String>> {
        self.with_transaction(|tx| {
            if !sync_recording(tx)? {
                return Ok(Vec::new());
            }
            let mut statement = tx.prepare(
                "SELECT a.id FROM task_attachments a
                 WHERE a.index_cid IS NULL
                   AND EXISTS(SELECT 1 FROM task_attachment_data d WHERE d.id=a.id)
                 ORDER BY a.created_at, a.id",
            )?;
            let rows = statement.query_map([], |row| row.get(0))?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
    }

    /// Stores the sealed objects of attachment `id`, schedules their delivery
    /// to every connector, and records the attachment in the replica, in
    /// one transaction. A no-op when the attachment was deleted meanwhile.
    pub(crate) fn store_sealed_task_attachment(
        &self,
        id: &str,
        sealed: &SealedAttachment,
        transports: &[threestrands_sync_transport::TransportInstanceId],
    ) -> DbResult<()> {
        self.with_transaction(|tx| {
            let unsealed: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM task_attachments WHERE id=?1 AND index_cid IS NULL)",
                [id],
                |row| row.get(0),
            )?;
            if !unsealed {
                return Ok(());
            }
            for (index, (cid, kind, bytes)) in sealed.objects.iter().enumerate() {
                tx.execute(
                    "INSERT OR IGNORE INTO sync_objects(cid, object_kind, state_sequence, chunk_index, chunk_count, bytes)
                     VALUES (?1, ?2, NULL, ?3, ?4, ?5)",
                    params![cid, kind, index as i64, sealed.objects.len() as i64, bytes],
                )?;
                tx.execute(
                    "INSERT OR IGNORE INTO task_attachment_objects(attachment_id, cid) VALUES (?1, ?2)",
                    params![id, cid],
                )?;
                for transport in transports {
                    tx.execute(
                        "INSERT OR IGNORE INTO sync_deliveries(cid, transport_instance_id, state, attempts)
                         VALUES (?1, ?2, 'pending', 0)",
                        params![cid, transport.0],
                    )?;
                }
            }
            tx.execute(
                "UPDATE task_attachments SET sealed_by=?2, index_cid=?3 WHERE id=?1",
                params![id, sealed.sealed_by, sealed.index_cid],
            )?;
            let payload = sync_payload(tx, id)?.ok_or(DatabaseError::NotFound("Attachment"))?;
            let fields: BTreeSet<String> = payload
                .as_object()
                .map(|object| object.keys().cloned().collect())
                .unwrap_or_default();
            record_replicated_write_in_transaction(
                tx,
                EntityType::TaskAttachment,
                id,
                &fields,
                &payload,
            )
        })
    }

    /// Deletes, on every device, the files of tasks that no longer exist:
    /// neither here nor in the replica. That happens when one device adds
    /// a file to a task while another deletes the task; the deletion covers
    /// only the files that device knew of. Runs during sync, outside any
    /// remote projection, so the deletions are recorded for other devices.
    /// Returns how many went.
    pub(crate) fn delete_orphaned_task_attachments(&self) -> DbResult<usize> {
        self.with_transaction(|tx| {
            if !sync_recording(tx)? {
                return Ok(0);
            }
            let orphans: Vec<String> = {
                let mut statement = tx.prepare(
                    "SELECT a.id FROM task_attachments a
                     WHERE NOT EXISTS(SELECT 1 FROM tasks t WHERE t.id=a.task_id)
                       AND NOT EXISTS(SELECT 1 FROM sync_values v WHERE v.entity_type=?1 AND v.entity_id=a.task_id)",
                )?;
                let rows = statement.query_map([EntityType::Task.as_str()], |row| row.get(0))?;
                rows.collect::<Result<_, _>>()?
            };
            for id in &orphans {
                let recorded = in_replica(tx, id)?;
                remove(tx, id)?;
                if recorded {
                    record_replicated_deletion_in_transaction(tx, EntityType::TaskAttachment, id)?;
                }
            }
            Ok(orphans.len())
        })
    }

    /// Sealed attachments' synchronized fields, for the backlog sweep.
    pub(crate) fn task_attachment_sync_payloads(&self) -> DbResult<Vec<(String, Value)>> {
        self.with_transaction(|tx| {
            let ids: Vec<String> = {
                let mut statement = tx.prepare(
                    "SELECT id FROM task_attachments WHERE index_cid IS NOT NULL ORDER BY id",
                )?;
                let rows = statement.query_map([], |row| row.get(0))?;
                rows.collect::<Result<_, _>>()?
            };
            let mut payloads = Vec::with_capacity(ids.len());
            for id in ids {
                if let Some(payload) = sync_payload(tx, &id)? {
                    payloads.push((id, payload));
                }
            }
            Ok(payloads)
        })
    }

    /// Another device's files this device hasn't downloaded and may try now,
    /// oldest first.
    pub(crate) fn task_attachments_to_fetch(&self) -> DbResult<Vec<AttachmentFetch>> {
        self.with_connection(|connection| {
            let mut statement = connection.prepare(
                "SELECT a.id, a.sealed_by, a.index_cid, a.size, a.sha256 FROM task_attachments a
                 WHERE a.index_cid IS NOT NULL AND a.sealed_by IS NOT NULL
                   AND NOT EXISTS(SELECT 1 FROM task_attachment_data d WHERE d.id=a.id)
                   AND (a.fetch_after IS NULL OR a.fetch_after <= ?1)
                 ORDER BY a.created_at, a.id",
            )?;
            let rows = statement.query_map([Utc::now().to_rfc3339()], |row| {
                Ok(AttachmentFetch {
                    id: row.get(0)?,
                    sealed_by: row.get(1)?,
                    index_cid: row.get(2)?,
                    size: row.get::<_, i64>(3)? as u64,
                    sha256: row.get(4)?,
                })
            })?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
    }

    /// Stores a downloaded file, once it is exactly the file its record
    /// describes. A record that changed meanwhile (deleted, or sealed again
    /// with other objects) keeps waiting for its own download.
    pub(crate) fn store_fetched_task_attachment(
        &self,
        fetch: &AttachmentFetch,
        bytes: &[u8],
    ) -> DbResult<()> {
        if bytes.len() as u64 != fetch.size || sha256_hex(bytes) != fetch.sha256 {
            return Err(DatabaseError::invalid(
                "The downloaded file doesn't match its description",
            ));
        }
        self.with_transaction(|tx| {
            let current: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM task_attachments WHERE id=?1 AND index_cid=?2 AND sha256=?3)",
                params![fetch.id, fetch.index_cid, fetch.sha256],
                |row| row.get(0),
            )?;
            if current {
                tx.execute(
                    "INSERT OR REPLACE INTO task_attachment_data(id, bytes) VALUES (?1, ?2)",
                    params![fetch.id, bytes],
                )?;
                tx.execute(
                    "UPDATE task_attachments SET fetch_attempts=0, fetch_after=NULL, fetch_error=NULL WHERE id=?1",
                    [&fetch.id],
                )?;
            }
            Ok(())
        })
    }

    /// Records a failed download and when to try again: a minute after the
    /// first failure, doubling up to six hours.
    pub(crate) fn record_task_attachment_fetch_failure(
        &self,
        id: &str,
        error: &str,
    ) -> DbResult<()> {
        self.with_connection(|connection| {
            let attempts: i64 = connection
                .query_row(
                    "SELECT fetch_attempts FROM task_attachments WHERE id=?1",
                    [id],
                    |row| row.get(0),
                )
                .optional()?
                .unwrap_or(0);
            let minutes = 1i64
                .checked_shl(attempts.clamp(0, 16) as u32)
                .unwrap_or(i64::MAX)
                .min(MAX_FETCH_BACKOFF_MINUTES);
            connection.execute(
                "UPDATE task_attachments SET fetch_attempts=fetch_attempts+1, fetch_after=?2, fetch_error=?3 WHERE id=?1",
                params![id, (Utc::now() + Duration::minutes(minutes)).to_rfc3339(), error],
            )?;
            Ok(())
        })
    }

    /// Stores an attachment record another device wrote. The bytes follow
    /// separately (see `task_attachments_to_fetch`). When the record now
    /// names other sealed objects than this device's own, this device's
    /// copies are retired, and a download already held is kept only if
    /// the file is the same.
    pub(crate) fn upsert_synced_task_attachment(&self, id: &str, payload: &Value) -> DbResult<()> {
        EntityType::TaskAttachment
            .validate_payload(payload)
            .map_err(DatabaseError::invalid)?;
        let text = |key: &str| payload[key].as_str().unwrap_or_default().to_string();
        if text("id") != id {
            return Err(DatabaseError::invalid("Attachment identity mismatch"));
        }
        let (task_id, name, mime_type, sha256, sealed_by, index_cid) = (
            text("taskId"),
            clean_name(&text("name")),
            text("mimeType"),
            text("sha256"),
            text("sealedBy"),
            text("index"),
        );
        let size = payload["size"].as_u64().unwrap_or_default() as i64;
        let source_message_id = payload
            .get("sourceMessageId")
            .and_then(Value::as_str)
            .map(str::to_string);
        let source_attachment_id = payload
            .get("sourceAttachmentId")
            .and_then(Value::as_str)
            .map(str::to_string);
        self.with_transaction(|tx| {
            let existing: Option<(Option<String>, String, String)> = tx
                .query_row(
                    "SELECT index_cid, sha256, created_at FROM task_attachments WHERE id=?1",
                    [id],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .optional()?;
            // A record without a creation time keeps the one already here;
            // only a first sighting needs this device's clock.
            let created_at = payload["createdAt"]
                .as_str()
                .map(str::to_string)
                .or_else(|| existing.as_ref().map(|(_, _, created)| created.clone()))
                .unwrap_or_else(|| Utc::now().to_rfc3339());
            if let Some((old_index, old_sha256, _)) = &existing {
                if old_index.as_deref() != Some(index_cid.as_str()) {
                    retire_sealed_objects(tx, id)?;
                }
                if *old_sha256 != sha256 {
                    tx.execute("DELETE FROM task_attachment_data WHERE id=?1", [id])?;
                }
            }
            tx.execute(
                "INSERT INTO task_attachments(id, task_id, name, mime_type, size, sha256, created_at, source_message_id, source_attachment_id, sealed_by, index_cid)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)
                 ON CONFLICT(id) DO UPDATE SET task_id=excluded.task_id, name=excluded.name,
                    mime_type=excluded.mime_type, size=excluded.size, sha256=excluded.sha256,
                    created_at=excluded.created_at, source_message_id=excluded.source_message_id,
                    source_attachment_id=excluded.source_attachment_id,
                    sealed_by=excluded.sealed_by, index_cid=excluded.index_cid,
                    fetch_attempts=CASE WHEN task_attachments.index_cid IS excluded.index_cid THEN fetch_attempts ELSE 0 END,
                    fetch_after=CASE WHEN task_attachments.index_cid IS excluded.index_cid THEN fetch_after END",
                params![
                    id,
                    task_id,
                    name,
                    mime_type,
                    size,
                    sha256,
                    created_at,
                    source_message_id,
                    source_attachment_id,
                    sealed_by,
                    index_cid
                ],
            )?;
            Ok(())
        })
    }

    /// Removes an attachment another device deleted, and the objects this
    /// device sealed for it.
    pub(crate) fn delete_synced_task_attachment(&self, id: &str) -> DbResult<()> {
        self.with_transaction(|tx| remove(tx, id))
    }
}

#[cfg(test)]
#[path = "tests/task_attachments.rs"]
mod tests;
