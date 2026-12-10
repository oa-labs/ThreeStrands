//! Tasks and goals.

use crate::models::{
    CreateGoalRequest, CreateTaskRequest, Goal, ThreadTask, UpdateGoalRequest, UpdateTaskRequest,
};
use tauri::State;

use crate::{kick_replicated_sync, record_synced_value, run_database_task, AppResult, AppState};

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

#[tauri::command(async)]
pub(crate) fn create_task(
    request: CreateTaskRequest,
    completed: Option<bool>,
    state: State<'_, AppState>,
) -> AppResult<ThreadTask> {
    crate::services::create_task(
        &state.database,
        Some(&state.replicated_sync),
        request,
        completed,
    )
}

#[tauri::command(async)]
pub(crate) fn update_task(
    request: UpdateTaskRequest,
    state: State<'_, AppState>,
) -> AppResult<ThreadTask> {
    crate::services::update_task(&state.database, Some(&state.replicated_sync), request)
}

#[tauri::command]
pub(crate) async fn list_goals(
    account_id: Option<String>,
    state: State<'_, AppState>,
) -> AppResult<Vec<Goal>> {
    let database = state.database.clone();
    run_database_task(move || database.list_goals(account_id.as_deref())).await
}

#[tauri::command(async)]
pub(crate) fn create_goal(
    request: CreateGoalRequest,
    state: State<'_, AppState>,
) -> AppResult<Goal> {
    let goal = state.database.create_goal(&request)?;
    record_synced_value(
        &state,
        threestrands_sync_protocol::EntityType::Goal,
        &goal.id,
        &goal,
        None,
    )?;
    Ok(goal)
}

#[tauri::command(async)]
pub(crate) fn update_goal(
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
    let goal = state.database.update_goal(&request)?;
    record_synced_value(
        &state,
        threestrands_sync_protocol::EntityType::Goal,
        &goal.id,
        &goal,
        Some(fields),
    )?;
    Ok(goal)
}

#[tauri::command(async)]
pub(crate) fn delete_goal(id: String, state: State<'_, AppState>) -> AppResult<()> {
    let deletion = state.database.delete_goal(&id)?;
    state
        .database
        .record_local_entity_deletion(threestrands_sync_protocol::EntityType::Goal, &id)?;
    for task in &deletion.tasks {
        record_synced_value(
            &state,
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
        record_synced_value(
            &state,
            threestrands_sync_protocol::EntityType::Goal,
            &goal.id,
            goal,
            Some(std::collections::BTreeSet::from([
                "parentGoalId".to_string(),
                "updatedAt".to_string(),
            ])),
        )?;
    }
    kick_replicated_sync(&state);
    Ok(())
}

#[tauri::command(async)]
pub(crate) fn set_task_status(
    id: String,
    status: String,
    source: String,
    state: State<'_, AppState>,
) -> AppResult<ThreadTask> {
    crate::services::set_task_status(
        &state.database,
        Some(&state.replicated_sync),
        id,
        status,
        source,
    )
}

/// Places a task in a task board column; see `Database::place_task_on_board`.
#[tauri::command(async)]
pub(crate) fn place_task_on_board(
    id: String,
    status: String,
    ordered_ids: Vec<String>,
    state: State<'_, AppState>,
) -> AppResult<Vec<ThreadTask>> {
    let tasks = state
        .database
        .place_task_on_board(&id, &status, &ordered_ids)?;
    kick_replicated_sync(&state);
    Ok(tasks)
}

#[tauri::command(async)]
pub(crate) fn record_follow_up(id: String, state: State<'_, AppState>) -> AppResult<ThreadTask> {
    let task = state.database.record_follow_up(&id)?;
    record_synced_value(
        &state,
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
#[tauri::command(async)]
pub(crate) fn link_task_to_outbox(
    outbox_id: String,
    task_id: String,
    state: State<'_, AppState>,
) -> AppResult<crate::db::task_suggestions::LinkedSend> {
    let linked = state
        .database
        .link_task_to_outbox_now(&outbox_id, &task_id)?;
    if linked == crate::db::task_suggestions::LinkedSend::Sent {
        kick_replicated_sync(&state);
    }
    Ok(linked)
}

#[tauri::command(async)]
pub(crate) fn reconcile_tasks(state: State<'_, AppState>) -> AppResult<usize> {
    // Records each task it completes for sync itself.
    let count = state.database.reconcile_waiting_tasks()?;
    if count > 0 {
        kick_replicated_sync(&state);
    }
    Ok(count)
}
