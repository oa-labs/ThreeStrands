//! Tasks and goals.

use std::collections::HashSet;

use crate::models::{
    CreateGoalRequest, CreateTaskRequest, Goal, TaskAttachment, TaskMailAttachmentRef, ThreadTask,
    UpdateGoalRequest, UpdateTaskRequest,
};
use tauri::State;

use crate::{
    attachment_security, kick_replicated_sync, record_local_entity_write_with, run_database_task,
    AppError, AppResult, AppState,
};

#[tauri::command]
pub(crate) async fn list_tasks(
    account_id: Option<String>,
    status: Option<String>,
    state: State<'_, AppState>,
) -> AppResult<Vec<ThreadTask>> {
    let database = state.database.clone();
    run_database_task(move || database.list_tasks(account_id.as_deref(), status.as_deref())).await
}

#[tauri::command]
pub(crate) async fn get_task(
    id: String,
    state: State<'_, AppState>,
) -> AppResult<Option<ThreadTask>> {
    let database = state.database.clone();
    run_database_task(move || database.get_task(&id)).await
}

/// The most files copied from mail when one task is created.
const MAX_TASK_ADDITION_FILES: usize = 20;

/// Deduplicates mail refs, caps them, and requires a conversation: a file
/// copied from mail needs the task's thread to check the message against.
fn prepare_mail_refs(
    thread_id: Option<&str>,
    refs: Vec<TaskMailAttachmentRef>,
) -> AppResult<Vec<TaskMailAttachmentRef>> {
    if !refs.is_empty() && thread_id.is_none() {
        return Err(AppError::message(
            "A standalone task can't take files from mail. Choose a conversation first.",
        ));
    }
    let mut seen = HashSet::new();
    let refs: Vec<TaskMailAttachmentRef> = refs
        .into_iter()
        .filter(|reference| {
            seen.insert((
                reference.message_id.clone(),
                reference.attachment_id.clone(),
            ))
        })
        .collect();
    if refs.len() > MAX_TASK_ADDITION_FILES {
        return Err(AppError::message(format!(
            "A task can take at most {MAX_TASK_ADDITION_FILES} files from mail at once."
        )));
    }
    Ok(refs)
}

/// Refuses a copied file whose message isn't in the task's conversation.
fn ensure_messages_in_thread(refs: &[TaskMailAttachmentRef], in_thread: &[bool]) -> AppResult<()> {
    if refs.iter().zip(in_thread).any(|(_, member)| !member) {
        return Err(AppError::message(
            "That file isn't part of this conversation.",
        ));
    }
    Ok(())
}

/// An attachment and its bytes, or the reason they can't be read here: the
/// description arrived but this device doesn't hold the file yet.
fn require_task_attachment_bytes(
    found: Option<(TaskAttachment, Vec<u8>)>,
) -> AppResult<(TaskAttachment, Vec<u8>)> {
    found.ok_or_else(|| {
        AppError::message(
            "This file hasn't reached this device yet. It downloads the next time tasks sync.",
        )
    })
}

#[tauri::command]
pub(crate) async fn create_task(
    request: CreateTaskRequest,
    completed: Option<bool>,
    attachments: Option<Vec<TaskMailAttachmentRef>>,
    state: State<'_, AppState>,
) -> AppResult<ThreadTask> {
    let Some(attachments) = attachments.filter(|refs| !refs.is_empty()) else {
        let database = state.database.clone();
        let replicated = state.replicated_sync.clone();
        return run_database_task(move || {
            crate::services::create_task(&database, Some(&replicated), request, completed)
        })
        .await;
    };
    let refs = prepare_mail_refs(request.thread_id.as_deref(), attachments)?;
    let thread_id = request.thread_id.clone().ok_or_else(|| {
        AppError::message(
            "A standalone task can't take files from mail. Choose a conversation first.",
        )
    })?;
    let database = state.database.clone();
    let memberships = run_database_task({
        let database = database.clone();
        let thread_id = thread_id.clone();
        let refs = refs.clone();
        move || {
            refs.iter()
                .map(|reference| database.message_in_thread(&reference.message_id, &thread_id))
                .collect::<crate::db::DbResult<Vec<bool>>>()
        }
    })
    .await?;
    ensure_messages_in_thread(&refs, &memberships)?;
    // The bytes are loaded here, never through the page, and every file is
    // in hand before the task exists, so a failure leaves no task behind.
    let mut files = Vec::with_capacity(refs.len());
    for reference in &refs {
        let (name, declared_type, bytes) = super::attachments::load_attachment(
            &reference.message_id,
            &reference.attachment_id,
            &state,
        )
        .await?;
        crate::db::task_attachments::check_task_attachment_size(bytes.len())?;
        files.push(crate::db::task_attachments::AddedTaskFile {
            name,
            declared_type,
            bytes,
            source_message_id: Some(reference.message_id.clone()),
            source_attachment_id: Some(reference.attachment_id.clone()),
        });
    }
    let database = state.database.clone();
    let task = run_database_task(move || {
        database.create_task_with_attachments(&request, completed.unwrap_or_default(), &files)
    })
    .await?;
    kick_replicated_sync(&state);
    Ok(task)
}

#[tauri::command]
pub(crate) async fn list_task_attachments(
    task_id: Option<String>,
    state: State<'_, AppState>,
) -> AppResult<Vec<TaskAttachment>> {
    let database = state.database.clone();
    run_database_task(move || database.list_task_attachments(task_id.as_deref())).await
}

/// Copies one mail file onto an existing task. The bytes are loaded here,
/// never through the page, after the message is checked to belong to the
/// task's conversation.
#[tauri::command]
pub(crate) async fn attach_message_file_to_task(
    task_id: String,
    message_id: String,
    attachment_id: String,
    state: State<'_, AppState>,
) -> AppResult<TaskAttachment> {
    let database = state.database.clone();
    let checked_task_id = task_id.clone();
    let checked_message_id = message_id.clone();
    run_database_task(move || {
        let task = database
            .get_task(&checked_task_id)?
            .ok_or(crate::db::DatabaseError::NotFound("Task"))?;
        let thread_id = task.thread_id.ok_or_else(|| {
            crate::db::DatabaseError::invalid(
                "This task isn't linked to a conversation, so it can't take files from mail.",
            )
        })?;
        if !database.message_in_thread(&checked_message_id, &thread_id)? {
            return Err(crate::db::DatabaseError::invalid(
                "That file isn't part of this conversation.",
            ));
        }
        Ok(thread_id)
    })
    .await?;
    let (name, declared_type, bytes) =
        super::attachments::load_attachment(&message_id, &attachment_id, &state).await?;
    crate::db::task_attachments::check_task_attachment_size(bytes.len())?;
    let database = state.database.clone();
    let attachment = run_database_task(move || {
        database.add_task_attachment(
            &task_id,
            &name,
            &declared_type,
            &bytes,
            Some(&message_id),
            Some(&attachment_id),
        )
    })
    .await?;
    kick_replicated_sync(&state);
    Ok(attachment)
}

/// Stores a file dropped onto a task. The file's bytes are the request
/// body; the task, file name, and type travel in headers.
#[tauri::command]
pub(crate) async fn task_attachment_add(
    request: tauri::ipc::Request<'_>,
    state: State<'_, AppState>,
) -> AppResult<TaskAttachment> {
    let tauri::ipc::InvokeBody::Raw(bytes) = request.body() else {
        return Err(AppError::message("The file must be sent as bytes"));
    };
    // Checked before the copy, so an oversized body is never duplicated.
    crate::db::task_attachments::check_task_attachment_size(bytes.len())?;
    let bytes = bytes.clone();
    let task_id = super::notes::header_text(&request, "x-task-id")?;
    let name = super::notes::header_text(&request, "x-file-name")?;
    let file_type = super::notes::header_text(&request, "x-file-type")?;
    let database = state.database.clone();
    let attachment = run_database_task(move || {
        database.add_task_attachment(&task_id, &name, &file_type, &bytes, None, None)
    })
    .await?;
    kick_replicated_sync(&state);
    Ok(attachment)
}

#[tauri::command]
pub(crate) async fn remove_task_attachment(
    id: String,
    state: State<'_, AppState>,
) -> AppResult<bool> {
    let database = state.database.clone();
    let removed = run_database_task(move || database.delete_task_attachment(&id)).await?;
    if removed {
        kick_replicated_sync(&state);
    }
    Ok(removed)
}

/// Opens a task's file in its default app, with the same warning a risky
/// mail attachment gets. The copy opened is quarantined like one.
#[tauri::command]
pub(crate) async fn task_attachment_open(
    id: String,
    window: tauri::Window,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let database = state.database.clone();
    let (attachment, bytes) = require_task_attachment_bytes(
        run_database_task(move || database.task_attachment_bytes(&id)).await?,
    )?;
    let filename = attachment_security::normalize_filename(&attachment.name);
    if let Some(description) = attachment_security::opening_confirmation(&filename, &bytes) {
        let confirmed = rfd::AsyncMessageDialog::new()
            .set_level(rfd::MessageLevel::Warning)
            .set_title("Open potentially unsafe file?")
            .set_description(description)
            .set_buttons(rfd::MessageButtons::OkCancelCustom(
                "Cancel".into(),
                "Open anyway".into(),
            ))
            .set_parent(&window)
            .show()
            .await;
        if !attachment_security::confirmation_allows_open(&confirmed) {
            return Ok(());
        }
    }
    let reader = state.attachment_reader.clone();
    tokio::task::spawn_blocking(move || {
        let path = reader
            .write(&filename, &bytes)
            .map_err(|error| AppError::message(format!("Unable to prepare the file: {error}")))?;
        open::that(path)
            .map_err(|error| AppError::message(format!("Unable to open the file: {error}")))
    })
    .await
    .map_err(|error| AppError::message(format!("Unable to prepare the file: {error}")))?
}

/// Saves a copy of a task's file to the configured downloads folder (or
/// asks where to save it), quarantined like a saved mail attachment.
#[tauri::command]
pub(crate) async fn task_attachment_save(
    id: String,
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let database = state.database.clone();
    let (attachment, bytes) = require_task_attachment_bytes(
        run_database_task(move || database.task_attachment_bytes(&id)).await?,
    )?;
    super::attachments::save_bytes_with_download_settings(&app, &state, &attachment.name, bytes)
        .await
}

#[tauri::command]
pub(crate) async fn update_task(
    request: UpdateTaskRequest,
    state: State<'_, AppState>,
) -> AppResult<ThreadTask> {
    let database = state.database.clone();
    let replicated = state.replicated_sync.clone();
    run_database_task(move || crate::services::update_task(&database, Some(&replicated), request))
        .await
}

#[tauri::command]
pub(crate) async fn list_goals(
    account_id: Option<String>,
    state: State<'_, AppState>,
) -> AppResult<Vec<Goal>> {
    let database = state.database.clone();
    run_database_task(move || database.list_goals(account_id.as_deref())).await
}

#[tauri::command]
pub(crate) async fn create_goal(
    request: CreateGoalRequest,
    state: State<'_, AppState>,
) -> AppResult<Goal> {
    let database = state.database.clone();
    let replicated = state.replicated_sync.clone();
    run_database_task(move || -> AppResult<Goal> {
        let goal = database.create_goal(&request)?;
        record_local_entity_write_with(
            &database,
            &replicated,
            threestrands_sync_protocol::EntityType::Goal,
            &goal.id,
            &goal,
            None,
        )?;
        Ok(goal)
    })
    .await
}

#[tauri::command]
pub(crate) async fn update_goal(
    request: UpdateGoalRequest,
    state: State<'_, AppState>,
) -> AppResult<Goal> {
    let mut fields = std::collections::BTreeSet::from(["updatedAt".to_string()]);
    if request.title.is_some() {
        fields.insert("title".to_string());
    }
    if request.notes.is_some() {
        fields.insert("notes".to_string());
    }
    if request.horizon.is_some() {
        fields.insert("horizon".to_string());
    }
    if request.period.is_some() {
        fields.insert("period".to_string());
    }
    if request.status.is_some() {
        fields.extend(["status".to_string(), "closedAt".to_string()]);
    }
    if request.parent_goal_id.is_some() {
        fields.insert("parentGoalId".to_string());
    }
    let database = state.database.clone();
    let replicated = state.replicated_sync.clone();
    run_database_task(move || -> AppResult<Goal> {
        let goal = database.update_goal(&request)?;
        record_local_entity_write_with(
            &database,
            &replicated,
            threestrands_sync_protocol::EntityType::Goal,
            &goal.id,
            &goal,
            Some(fields),
        )?;
        Ok(goal)
    })
    .await
}

#[tauri::command]
pub(crate) async fn delete_goal(id: String, state: State<'_, AppState>) -> AppResult<()> {
    let database = state.database.clone();
    let replicated = state.replicated_sync.clone();
    run_database_task(move || -> AppResult<()> {
        let deletion = database.delete_goal(&id)?;
        database.record_local_entity_deletion(threestrands_sync_protocol::EntityType::Goal, &id)?;
        for task in &deletion.tasks {
            record_local_entity_write_with(
                &database,
                &replicated,
                threestrands_sync_protocol::EntityType::Task,
                &task.id,
                task,
                Some(std::collections::BTreeSet::from([
                    "goalId".to_string(),
                    "updatedAt".to_string(),
                ])),
            )?;
        }
        for goal in &deletion.children {
            record_local_entity_write_with(
                &database,
                &replicated,
                threestrands_sync_protocol::EntityType::Goal,
                &goal.id,
                goal,
                Some(std::collections::BTreeSet::from([
                    "parentGoalId".to_string(),
                    "updatedAt".to_string(),
                ])),
            )?;
        }
        Ok(())
    })
    .await?;
    kick_replicated_sync(&state);
    Ok(())
}

#[tauri::command]
pub(crate) async fn set_task_status(
    id: String,
    status: String,
    source: String,
    state: State<'_, AppState>,
) -> AppResult<ThreadTask> {
    let database = state.database.clone();
    let replicated = state.replicated_sync.clone();
    run_database_task(move || {
        crate::services::set_task_status(&database, Some(&replicated), id, status, source)
    })
    .await
}

/// Places a task in a task board column; see `Database::place_task_on_board`.
#[tauri::command]
pub(crate) async fn place_task_on_board(
    id: String,
    status: String,
    ordered_ids: Vec<String>,
    state: State<'_, AppState>,
) -> AppResult<Vec<ThreadTask>> {
    let database = state.database.clone();
    let tasks =
        run_database_task(move || database.place_task_on_board(&id, &status, &ordered_ids)).await?;
    kick_replicated_sync(&state);
    Ok(tasks)
}

#[tauri::command]
pub(crate) async fn record_follow_up(
    id: String,
    state: State<'_, AppState>,
) -> AppResult<ThreadTask> {
    let database = state.database.clone();
    let replicated = state.replicated_sync.clone();
    run_database_task(move || -> AppResult<ThreadTask> {
        let task = database.record_follow_up(&id)?;
        record_local_entity_write_with(
            &database,
            &replicated,
            threestrands_sync_protocol::EntityType::Task,
            &task.id,
            &task,
            Some(std::collections::BTreeSet::from([
                "dueValue".to_string(),
                "waitAfter".to_string(),
                "completionSource".to_string(),
                "completedAt".to_string(),
                "updatedAt".to_string(),
            ])),
        )?;
        Ok(task)
    })
    .await
}

/// The one open task the message just queued probably finishes. A suggestion
/// is a convenience: any failure is logged and reads as no suggestion, and
/// never reaches the send.
#[tauri::command]
pub(crate) async fn suggest_task_for_outbox(
    outbox_id: String,
    date: String,
    day_start: Option<String>,
    state: State<'_, AppState>,
) -> AppResult<Option<crate::db::task_suggestions::TaskSuggestion>> {
    let database = state.database.clone();
    Ok(run_database_task(move || {
        database.suggest_task_for_outbox(&outbox_id, &date, day_start.as_deref())
    })
    .await
    .unwrap_or_else(|error| {
        log::warn!(target: "tasks", "could not suggest a task for a sent message: {error}");
        None
    }))
}

/// Links a queued or sent message to a task the user chose to finish with it.
#[tauri::command]
pub(crate) async fn link_task_to_outbox(
    outbox_id: String,
    task_id: String,
    state: State<'_, AppState>,
) -> AppResult<crate::db::task_suggestions::LinkedSend> {
    let database = state.database.clone();
    let linked =
        run_database_task(move || database.link_task_to_outbox_now(&outbox_id, &task_id)).await?;
    if linked == crate::db::task_suggestions::LinkedSend::Sent {
        kick_replicated_sync(&state);
    }
    Ok(linked)
}

#[tauri::command]
pub(crate) async fn reconcile_tasks(state: State<'_, AppState>) -> AppResult<usize> {
    // Records each task it completes for sync itself.
    let database = state.database.clone();
    let count = run_database_task(move || database.reconcile_waiting_tasks()).await?;
    if count > 0 {
        kick_replicated_sync(&state);
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::task_attachments::check_task_attachment_size;
    use threestrands_sync_protocol::MAX_TASK_ATTACHMENT_BYTES;

    fn mail_ref(message: &str, attachment: &str) -> TaskMailAttachmentRef {
        TaskMailAttachmentRef {
            message_id: message.into(),
            attachment_id: attachment.into(),
        }
    }

    fn attachment() -> TaskAttachment {
        TaskAttachment {
            id: "a".into(),
            task_id: "t".into(),
            name: "file.txt".into(),
            mime_type: "text/plain".into(),
            size: 2,
            image: false,
            available: true,
            created_at: "2026-03-05T00:00:00Z".into(),
            source_message_id: None,
            source_attachment_id: None,
        }
    }

    #[test]
    fn mail_refs_dedupe_preserving_the_first_pick() {
        let refs = prepare_mail_refs(
            Some("thread"),
            vec![
                mail_ref("m1", "a"),
                mail_ref("m2", "b"),
                mail_ref("m1", "a"),
                mail_ref("m1", "b"),
            ],
        )
        .unwrap();
        assert_eq!(
            refs,
            vec![
                mail_ref("m1", "a"),
                mail_ref("m2", "b"),
                mail_ref("m1", "b")
            ]
        );
    }

    #[test]
    fn more_than_twenty_unique_mail_files_are_refused() {
        let refs: Vec<_> = (0..MAX_TASK_ADDITION_FILES + 1)
            .map(|index| mail_ref("m", &format!("a{index}")))
            .collect();
        let error = prepare_mail_refs(Some("thread"), refs).unwrap_err();
        assert!(error.to_string().contains("at most 20"), "{error}");
    }

    #[test]
    fn repeats_dedupe_before_the_cap() {
        // Twenty unique files picked, then five of them picked again.
        let mut refs: Vec<_> = (0..MAX_TASK_ADDITION_FILES)
            .map(|index| mail_ref("m", &format!("a{index}")))
            .collect();
        refs.extend((0..5).map(|index| mail_ref("m", &format!("a{index}"))));
        assert_eq!(
            prepare_mail_refs(Some("thread"), refs).unwrap().len(),
            MAX_TASK_ADDITION_FILES
        );
    }

    #[test]
    fn a_standalone_task_refuses_mail_files() {
        let error = prepare_mail_refs(None, vec![mail_ref("m", "a")]).unwrap_err();
        assert!(error.to_string().contains("standalone"), "{error}");
        assert!(prepare_mail_refs(None, Vec::new()).unwrap().is_empty());
    }

    #[test]
    fn a_file_from_another_conversation_is_refused() {
        let refs = vec![mail_ref("m1", "a"), mail_ref("m2", "b")];
        let error = ensure_messages_in_thread(&refs, &[true, false]).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("isn't part of this conversation"),
            "{error}"
        );
        assert!(ensure_messages_in_thread(&refs, &[true, true]).is_ok());
    }

    #[test]
    fn a_file_over_the_task_limit_is_refused() {
        let limit = MAX_TASK_ATTACHMENT_BYTES as usize;
        assert!(check_task_attachment_size(limit).is_ok());
        let error = check_task_attachment_size(limit + 1).unwrap_err();
        assert!(error.to_string().contains("20 MB"), "{error}");
    }

    #[test]
    fn missing_bytes_report_the_sync_wait() {
        let error = require_task_attachment_bytes(None).unwrap_err();
        assert!(
            error.to_string().contains("hasn't reached this device yet"),
            "{error}"
        );
        assert!(require_task_attachment_bytes(Some((attachment(), vec![1, 2]))).is_ok());
    }
}
