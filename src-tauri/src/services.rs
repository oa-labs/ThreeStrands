//! Shared service functions for mail mutations, snooze, tasks, thread
//! recovery, and attachments. Tauri commands and future MCP tools call the
//! same functions so UI and assistant paths cannot drift.
//!
//! Each function contains the full non-database logic that previously lived
//! inline in command bodies: `apply_user_mutations_with` and
//! `record_sender_block_changes` plus `kick_replicated_sync` for thread
//! mutations, validation and replica writes for snooze and tasks, the
//! `NotFound` recovery for converted Gmail threads, and the payload-or-
//! provider fallback for attachments. Commands remain thin wrappers that
//! extract their inputs and forward to these functions.

use std::sync::Arc;

use crate::attachment_security;
use crate::correspondence::Correspondence;
use crate::db::{snoozes::ConversationSnooze, Database, DatabaseError};
use crate::mime;
use crate::models::{
    CreateTaskRequest, SenderRule, ThreadDetail, ThreadMutation, ThreadMutationsResult, ThreadTask,
    UpdateTaskRequest,
};
use crate::replicated_sync::ReplicatedSync;
use crate::sync::SyncActivity;
use crate::{AppError, AppResult};

pub(crate) mod calendar;
pub(crate) mod notes;
#[cfg(desktop)]
pub(crate) mod proposals;
pub(crate) mod recordings;
pub(crate) mod sync;

/// Starts a replicated sync pass when sync is active. The one place that
/// decides this, for commands and services alike.
pub(crate) fn kick_if_active(db: &Database, replicated: Option<&ReplicatedSync>) {
    if !db.replicated_sync_active().unwrap_or(false) {
        return;
    }
    let Some(engine) = replicated else {
        return;
    };
    let engine = engine.clone();
    // Synchronous Tauri commands and `spawn_blocking` tasks have no ambient
    // Tokio runtime; fall back to the handle captured by `ReplicatedSync::spawn`
    // so active kicks are never silently dropped.
    let Some(handle) = tokio::runtime::Handle::try_current()
        .ok()
        .or_else(|| engine.runtime_handle())
    else {
        log::warn!(
            target: "replicated_sync",
            "skipping replicated sync kick: no Tokio runtime handle available"
        );
        return;
    };
    handle.spawn(async move {
        crate::log_failure("replicated sync", engine.sync_once().await);
    });
}

/// Applies a batch of user thread mutations and confirms sender block changes.
/// Kicks replicated sync when blocks changed. Mirrors the former
/// `apply_user_mutations` helper in `commands/mail.rs`.
pub(crate) async fn mutate_threads(
    db: Arc<Database>,
    replicated: Option<ReplicatedSync>,
    mutations: Vec<ThreadMutation>,
    undo_blocks: Option<Vec<String>>,
    restore_blocks: Option<Vec<SenderRule>>,
) -> AppResult<ThreadMutationsResult> {
    let database = db.clone();
    let changes = crate::run_database_task(move || {
        let undo = match (&undo_blocks, &restore_blocks) {
            (Some(ids), _) => crate::db::sender_rules::BlockUndo::MarkSpam(ids),
            (None, Some(rules)) => crate::db::sender_rules::BlockUndo::NotSpam(rules),
            (None, None) => crate::db::sender_rules::BlockUndo::None,
        };
        let changes = database.apply_user_mutations_with(&mutations, undo)?;
        database.record_sender_block_changes(&changes)?;
        Ok::<_, DatabaseError>(changes)
    })
    .await?;
    if !changes.is_empty() || changes.snooze_cancelled {
        kick_if_active(&db, replicated.as_ref());
    }
    Ok(ThreadMutationsResult {
        blocks_changed: !changes.is_empty(),
        created_block_ids: changes.created_ids,
        removed_blocks: changes.unblocked,
    })
}

/// Snoozes threads until `until`. Thin async wrapper around the database
/// transaction so MCP and Tauri share the same validation and replica write.
pub(crate) async fn snooze_threads(
    db: Arc<Database>,
    replicated: Option<ReplicatedSync>,
    ids: Vec<String>,
    until: String,
) -> AppResult<Vec<ConversationSnooze>> {
    let database = db.clone();
    let result = crate::run_database_task(move || database.snooze_threads(&ids, &until)).await?;
    kick_if_active(&db, replicated.as_ref());
    Ok(result)
}

/// Returns snoozed threads to the inbox.
pub(crate) async fn return_snoozed_threads(
    db: Arc<Database>,
    replicated: Option<ReplicatedSync>,
    ids: Vec<String>,
) -> AppResult<()> {
    let database = db.clone();
    crate::run_database_task(move || database.return_snoozed_threads(&ids)).await?;
    kick_if_active(&db, replicated.as_ref());
    Ok(())
}

/// Restores prior snooze schedules and original archive states (for Undo).
pub(crate) async fn restore_snoozes(
    db: Arc<Database>,
    replicated: Option<ReplicatedSync>,
    records: Vec<ConversationSnooze>,
    archived_ids: Vec<String>,
) -> AppResult<()> {
    let database = db.clone();
    crate::run_database_task(move || database.restore_snoozes(&records, &archived_ids)).await?;
    kick_if_active(&db, replicated.as_ref());
    Ok(())
}

/// Creates a task, optionally already completed, and kicks replicated sync.
/// Mirrors `commands/tasks.rs::create_task`.
pub(crate) fn create_task(
    db: &Database,
    replicated: Option<&ReplicatedSync>,
    request: CreateTaskRequest,
    completed: Option<bool>,
) -> AppResult<ThreadTask> {
    let task = if completed.unwrap_or_default() {
        db.create_task_with_completion(&request, true)?
    } else {
        db.create_task(&request)?
    };
    kick_if_active(db, replicated);
    Ok(task)
}

/// Updates a task and kicks replicated sync.
pub(crate) fn update_task(
    db: &Database,
    replicated: Option<&ReplicatedSync>,
    request: UpdateTaskRequest,
) -> AppResult<ThreadTask> {
    let task = db.update_task(&request)?;
    kick_if_active(db, replicated);
    Ok(task)
}

/// Changes a task's status and kicks replicated sync.
pub(crate) fn set_task_status(
    db: &Database,
    replicated: Option<&ReplicatedSync>,
    id: String,
    status: String,
    source: String,
) -> AppResult<ThreadTask> {
    let task = db.set_task_status(&id, &status, &source)?;
    kick_if_active(db, replicated);
    Ok(task)
}

/// Loads a thread by id, recovering a converted Gmail thread when the local
/// lookup misses. `headers_only` selects the reader projection, matching the
/// previous `commands/mail.rs::get_thread` branch.
pub(crate) async fn get_thread(
    db: Arc<Database>,
    accounts: &crate::AccountRegistry,
    activity: &SyncActivity,
    id: String,
    headers_only: Option<bool>,
) -> AppResult<ThreadDetail> {
    let _user = activity.user_work();
    let read: fn(&Database, &str) -> Result<ThreadDetail, DatabaseError> =
        if headers_only.unwrap_or(false) {
            Database::get_reader_thread
        } else {
            Database::get_thread
        };
    let lookup_id = id.clone();
    let database = db.clone();
    match crate::run_database_task(move || read(&database, &lookup_id)).await {
        Err(AppError::Database(DatabaseError::NotFound("Thread"))) => {}
        result => return result,
    }
    let lookup_id = id.clone();
    let database = db.clone();
    let converted =
        crate::run_database_task(move || database.converted_gmail_thread(&lookup_id)).await?;
    let Some((email, provider_id)) = converted else {
        return Err(DatabaseError::NotFound("Thread").into());
    };
    let service = {
        let registry = accounts.lock().await;
        let account = registry
            .get(&email)
            .ok_or_else(|| format!("{email} is not connected. Reconnect it before continuing."))?;
        account.sync.clone()
    };
    service.recover_converted_gmail_thread(&provider_id).await?;
    let database = db.clone();
    crate::run_database_task(move || read(&database, &id)).await
}

/// Loads an attachment's filename, MIME type, and bytes, falling back to the
/// provider when the cached payload is absent. Mirrors the former
/// `commands/attachments.rs::load_attachment`.
pub(crate) async fn load_attachment(
    db: Arc<Database>,
    correspondence: &Correspondence,
    message_id: &str,
    attachment_id: &str,
) -> AppResult<(String, String, Vec<u8>)> {
    let stored_message_id = message_id.to_string();
    let stored_attachment_id = attachment_id.to_string();
    let (account_id, attachment, payload_bytes, cached_provider_id) =
        crate::run_database_task(move || {
            let (account_id, message) = db.attachment_message(&stored_message_id)?;
            let reference = mime::attachment_part_reference(&message, &stored_attachment_id)?;
            let attachment = mime::normalize(&message)?
                .attachments
                .into_iter()
                .find(|attachment| attachment.id == reference)
                .ok_or("Attachment not found")?;
            let bytes = mime::attachment_bytes_from_payload(&message, &reference)?;
            let provider_id = mime::provider_attachment_id_from_payload(&message, &reference)?;
            Ok::<_, String>((account_id, attachment, bytes, provider_id))
        })
        .await?;
    let bytes = match payload_bytes {
        Some(bytes) => bytes,
        None => {
            let provider = correspondence.provider_for(&account_id).await?;
            let provider_id = match cached_provider_id {
                Some(provider_id) => provider_id,
                None => {
                    let fresh = provider
                        .fetch_message(message_id)
                        .await
                        .map_err(|error| error.to_string())?;
                    mime::provider_attachment_id_from_payload(&fresh, &attachment.id)?
                        .ok_or("Attachment data is unavailable")?
                }
            };
            provider
                .attachment_bytes(message_id, &provider_id)
                .await
                .map_err(|error| error.to_string())?
        }
    };
    let filename = attachment_security::normalize_filename(&attachment.filename);
    Ok((filename, attachment.mime_type, bytes))
}

/// Extracts an attachment's text off the async runtime, failing if the
/// parser runs past `timeout` or panics on a hostile file. PDFs are parsed
/// by `pdf_command`, a killable worker process. Thread Chat and the MCP
/// `get_attachment_text` tool both read attachments through here.
pub(crate) async fn extract_attachment_text(
    kind: crate::attachment_text::DocumentKind,
    filename: &str,
    bytes: Vec<u8>,
    timeout: std::time::Duration,
    pdf_command: &crate::pdf_worker::WorkerCommand,
) -> Result<crate::attachment_text::ExtractedText, String> {
    if kind == crate::attachment_text::DocumentKind::Pdf {
        if bytes.len() > crate::limits::MAX_ATTACHMENT_BYTES {
            return Err(format!("Couldn't read {filename}: it is too large to read"));
        }
        return crate::pdf_worker::pdf_pages(pdf_command, bytes, timeout)
            .await
            .and_then(|pages| crate::attachment_text::extract_pdf_pages(&pages))
            .map_err(|reason| format!("Couldn't read {filename}: {reason}"));
    }
    run_attachment_extraction(filename, timeout, move || {
        crate::attachment_text::extract(kind, &bytes)
    })
    .await
}

/// Runs a blocking extraction with a deadline, turning a timeout or a
/// panic into a plain reason.
pub(crate) async fn run_attachment_extraction(
    filename: &str,
    timeout: std::time::Duration,
    job: impl FnOnce() -> Result<crate::attachment_text::ExtractedText, String> + Send + 'static,
) -> Result<crate::attachment_text::ExtractedText, String> {
    let task = tokio::task::spawn_blocking(job);
    let reason = match tokio::time::timeout(timeout, task).await {
        Ok(Ok(Ok(text))) => return Ok(text),
        Ok(Ok(Err(reason))) => reason,
        Ok(Err(_)) => "it isn't a readable file".to_string(),
        Err(_) => "it took too long to read".to_string(),
    };
    Err(format!("Couldn't read {filename}: {reason}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{CreateTaskRequest, ThreadMutation};

    fn db_memory() -> Arc<Database> {
        Arc::new(Database::open_memory())
    }

    fn seed_thread(db: &Database) -> String {
        // `Database::open_memory` seeds a welcome thread ("welcome"); reuse it
        // so tests avoid private connection access.
        let threads = db.list_threads(None).unwrap();
        threads
            .first()
            .map(|t| t.id.clone())
            .expect("in-memory db seeds a thread")
    }

    fn seed_account(db: &Database, email: &str) {
        db.adopt_account(email).unwrap();
    }

    fn seed_snooze_thread(db: &Database) -> (String, String) {
        // Create a thread whose id matches `local_thread_id`, as snooze
        // validation requires it, using the public ingestion API.
        let account = "you@example.com";
        db.adopt_account(account).unwrap();
        let message = crate::db::test_support::message(
            "msg1",
            "conversation",
            "2026-03-05T14:15:00Z",
            "hello",
        );
        db.upsert_thread(account, &[message]).unwrap();
        (account.to_string(), format!("{account}:conversation"))
    }

    #[tokio::test]
    async fn mutate_threads_applies_change_and_reports_blocks() {
        let db = db_memory();
        let id = seed_thread(&db);
        let mutation = ThreadMutation::Archive {
            thread_id: id.clone(),
            value: true,
        };
        let result = mutate_threads(db.clone(), None, vec![mutation], None, None)
            .await
            .unwrap();
        assert!(!result.blocks_changed);
        assert!(result.created_block_ids.is_empty());
        let thread = db.get_thread(&id).unwrap();
        assert!(thread.thread.archived);
    }

    #[tokio::test]
    async fn snooze_threads_validates_and_stores() {
        let db = db_memory();
        let (_, id) = seed_snooze_thread(&db);
        let until = (chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339();
        let records = snooze_threads(db.clone(), None, vec![id.clone()], until)
            .await
            .unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].id, id);
        // Returning restores the thread.
        return_snoozed_threads(db.clone(), None, vec![id.clone()])
            .await
            .unwrap();
        let thread = db.get_thread(&id).unwrap();
        assert!(!thread.thread.archived);
    }

    #[tokio::test]
    async fn return_snoozed_threads_is_idempotent_for_unknown() {
        let db = db_memory();
        return_snoozed_threads(db.clone(), None, vec!["missing".into()])
            .await
            .unwrap();
    }

    #[test]
    fn create_task_service_creates_and_marks_completed() {
        let db_arc = db_memory();
        let db = &*db_arc;
        seed_account(db, "a@example.com");
        // Open task without conversation context.
        let request = CreateTaskRequest {
            account_id: "a@example.com".into(),
            title: "Do thing".into(),
            kind: "action".into(),
            due_kind: "none".into(),
            due_value: None,
            time_zone: None,
            repeat_interval_days: None,
            notes: None,
            thread_id: None,
            subject_snapshot: None,
            source_message_id: None,
            evidence_text: None,
            goal_id: None,
        };
        let task = create_task(db, None, request.clone(), Some(false)).unwrap();
        assert_eq!(task.title, "Do thing");
        assert_eq!(task.status, "open");

        // Completed task requires a source thread and message; set one up.
        let (thread_account, thread_id) = seed_snooze_thread(db);
        let completed_request = CreateTaskRequest {
            account_id: thread_account.clone(),
            title: "Done thing".into(),
            kind: "action".into(),
            due_kind: "none".into(),
            due_value: None,
            time_zone: None,
            repeat_interval_days: None,
            notes: None,
            thread_id: Some(thread_id.clone()),
            subject_snapshot: Some("Hi".into()),
            source_message_id: Some("msg1".into()),
            evidence_text: None,
            goal_id: None,
        };
        let done = create_task(db, None, completed_request, Some(true)).unwrap();
        assert_eq!(done.status, "completed");
        assert_eq!(done.title, "Done thing");
    }

    #[test]
    fn update_task_service_updates_fields() {
        let db_arc = db_memory();
        let db = &*db_arc;
        seed_account(db, "a@example.com");
        let task = create_task(
            db,
            None,
            CreateTaskRequest {
                account_id: "a@example.com".into(),
                title: "First".into(),
                kind: "action".into(),
                due_kind: "none".into(),
                due_value: None,
                time_zone: None,
                repeat_interval_days: None,
                notes: None,
                thread_id: None,
                subject_snapshot: None,
                source_message_id: None,
                evidence_text: None,
                goal_id: None,
            },
            None,
        )
        .unwrap();
        // Use UpdateTaskRequest via update_task to verify partial update.
        let updated = update_task(
            db,
            None,
            crate::models::UpdateTaskRequest {
                id: task.id.clone(),
                title: Some("Second".into()),
                notes: None,
                kind: None,
                due_kind: None,
                due_value: None,
                time_zone: None,
                repeat_interval_days: None,
                goal_id: None,
            },
        )
        .unwrap();
        assert_eq!(updated.title, "Second");
    }

    #[test]
    fn set_task_status_service_changes_status() {
        let db_arc = db_memory();
        let db = &*db_arc;
        seed_account(db, "a@example.com");
        let task = create_task(
            db,
            None,
            CreateTaskRequest {
                account_id: "a@example.com".into(),
                title: "Status test".into(),
                kind: "action".into(),
                due_kind: "none".into(),
                due_value: None,
                time_zone: None,
                repeat_interval_days: None,
                notes: None,
                thread_id: None,
                subject_snapshot: None,
                source_message_id: None,
                evidence_text: None,
                goal_id: None,
            },
            None,
        )
        .unwrap();
        let changed =
            set_task_status(db, None, task.id.clone(), "completed".into(), "user".into()).unwrap();
        assert_eq!(changed.status, "completed");
    }

    #[tokio::test]
    async fn get_thread_service_returns_thread_and_not_found() {
        let db = db_memory();
        let id = seed_thread(&db);
        let accounts: crate::AccountRegistry =
            std::sync::Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new()));
        let activity = SyncActivity::default();
        let detail = get_thread(db.clone(), &accounts, &activity, id.clone(), None)
            .await
            .unwrap();
        assert_eq!(detail.thread.id, id);

        let missing = get_thread(
            db.clone(),
            &accounts,
            &activity,
            "a@example.com:nope".into(),
            None,
        )
        .await
        .unwrap_err();
        assert!(matches!(
            missing,
            AppError::Database(DatabaseError::NotFound("Thread"))
        ));
    }

    #[tokio::test]
    async fn get_thread_headers_only_selects_reader_projection() {
        let db = db_memory();
        let id = seed_thread(&db);
        let accounts: crate::AccountRegistry =
            std::sync::Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new()));
        let activity = SyncActivity::default();
        let detail = get_thread(db.clone(), &accounts, &activity, id.clone(), Some(true))
            .await
            .unwrap();
        assert_eq!(detail.thread.id, id);
    }

    #[tokio::test]
    async fn load_attachment_service_fallback_error_without_provider() {
        // We test the database-only path where attachment is missing; the
        // provider fallback path is exercised via the same error surface.
        let db = db_memory();
        let id = seed_thread(&db);
        // No messages, so attachment lookup should fail with Database error.
        let accounts: crate::AccountRegistry =
            std::sync::Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new()));
        let _ = accounts;
        // Construct a minimal Correspondence with empty state that will fail
        // provider lookup, but we expect the initial DB lookup to error first.
        let correspondence = test_correspondence(db.clone());
        let err = load_attachment(db.clone(), &correspondence, "missing-msg", "att-1")
            .await
            .unwrap_err();
        assert!(err.to_string().contains("not found") || err.to_string().contains("Attachment"));
        let _ = id;
    }

    fn test_correspondence(db: Arc<Database>) -> Correspondence {
        use std::sync::Arc as StdArc;
        use tokio::sync::{Mutex as TokioMutex, RwLock as TokioRwLock};
        // Minimal Correspondence construction for provider-missing case.
        // All provider lookups will fail because accounts map is empty.
        Correspondence {
            sending_identity: StdArc::new(|_| Ok("test@example.com".to_string())),
            database: db.clone(),
            accounts: StdArc::new(TokioMutex::new(std::collections::HashMap::new())),
            root: std::env::temp_dir(),
            gate: StdArc::new(TokioRwLock::new(())),
            edits: StdArc::new(TokioMutex::new(())),
            scheduling: StdArc::new(TokioMutex::new(())),
            draft_pushes: StdArc::new(TokioMutex::new(())),
            draft_events: StdArc::new(|_| {}),
            draft_pull_requested: StdArc::new(std::sync::atomic::AtomicBool::new(false)),
        }
    }

    #[test]
    fn kick_if_active_ignores_inactive_replication() {
        let db = db_memory();
        // In-memory db has no sync_spaces row, so replicated_sync_active is false.
        // Calling with None should not panic.
        kick_if_active(&db, None);
    }

    #[test]
    fn kick_if_active_spawns_on_stored_runtime_handle_from_non_tokio_thread() {
        let db = db_memory();
        db.set_beta_features_enabled(true).unwrap();
        assert!(db.replicated_sync_active().unwrap());

        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let engine = ReplicatedSync::new(db.clone());
        engine.set_runtime_handle_for_test(runtime.handle().clone());

        // Spawn from a plain OS thread with no ambient Tokio runtime.
        let handle = std::thread::spawn(move || {
            assert!(tokio::runtime::Handle::try_current().is_err());
            kick_if_active(&db, Some(&engine));
        });
        handle
            .join()
            .expect("kick_if_active must not panic off-runtime");
        // Keep the runtime alive long enough for the spawned sync_once task to run.
        runtime.block_on(async { tokio::task::yield_now().await });
    }
}
