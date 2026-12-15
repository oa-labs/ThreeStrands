//! Stage 3: tasks, notes, open promises, Today, and contacts
//! (`docs/mcp-server-design.md`, Stage 3 table). Task writes go through
//! the shared [`crate::services`] functions the Tauri commands use and
//! emit `workspace-data-changed` so the task views refresh without a
//! window switch. Notes, promises, Today, and contacts are read-only
//! here; no MCP tool writes notes.
//!
//! Notes marked **Exclude from AI** are never returned, whatever the
//! Settings toggle says: `search_notes` drops them after the fetch (the
//! FTS index has no flag column) and `get_note` refuses them as if they
//! did not exist.

use super::{
    check_id, emit_workspace_changed, fail, map_db_error, ok, organize_access_ok, parse,
    read_annotations, scoped_accounts, WorkspaceKind, UNTRUSTED_GUARD,
};
use crate::db::mcp::McpActivityOutcome;
use crate::mcp::host::ToolContext;
use crate::mcp::policy;
use crate::mcp::schema::{
    ContactSummary, CreateTaskIn, CreateTaskOut, GetNoteIn, GetNoteOut, GetTodayIn, GetTodayOut,
    ListOpenPromisesIn, ListOpenPromisesOut, ListTasksIn, ListTasksOut, NoteDetail, NoteHit,
    PromiseSummary, SearchContactsIn, SearchContactsOut, SearchNotesIn, SearchNotesOut,
    TaskSummary, ThreadSummary, UpdateTaskIn, UpdateTaskOut,
};
use rmcp::model::{JsonObject, Tool};

// ---- definitions -----------------------------------------------------------

pub fn tool_definitions() -> Vec<Tool> {
    vec![
        define_read(
            "list_tasks",
            "List tasks, optionally for one account or status.",
            obj_schema(
                serde_json::json!({
                    "accountId": { "type": "string" },
                    "status": { "type": "string" },
                    "limit": { "type": "integer" },
                    "offset": { "type": "integer" },
                }),
                &[],
            ),
            obj_schema(
                serde_json::json!({
                    "tasks": { "type": "array", "items": task_schema() },
                    "hasMore": { "type": "boolean" },
                }),
                &["tasks", "hasMore"],
            ),
        ),
        define_write(
            "create_task",
            "Create a task, optionally linked to a thread or a goal. The new task appears in the app without a window switch.",
            obj_schema(
                serde_json::json!({
                    "accountId": { "type": "string" },
                    "title": { "type": "string" },
                    "notes": { "type": "string" },
                    "kind": { "type": "string" },
                    "dueKind": { "type": "string" },
                    "dueValue": { "type": "string" },
                    "timeZone": { "type": "string" },
                    "repeatIntervalDays": { "type": "integer" },
                    "threadId": { "type": "string" },
                    "goalId": { "type": "string" },
                }),
                &["title"],
            ),
            obj_schema(serde_json::json!({ "task": task_schema() }), &["task"]),
            false,
        ),
        define_write(
            "update_task",
            "Change a task's title, notes, kind, due time, goal, or status. An omitted field keeps its current value.",
            obj_schema(
                serde_json::json!({
                    "taskId": { "type": "string" },
                    "title": { "type": "string" },
                    "notes": { "type": "string" },
                    "kind": { "type": "string" },
                    "dueKind": { "type": "string" },
                    "dueValue": { "type": "string" },
                    "timeZone": { "type": "string" },
                    "repeatIntervalDays": { "type": "integer" },
                    "goalId": { "type": "string" },
                    "status": { "type": "string" },
                }),
                &["taskId"],
            ),
            obj_schema(serde_json::json!({ "task": task_schema() }), &["task"]),
            true,
        ),
        define_read(
            "list_open_promises",
            "List possible commitments found in recent sent mail that still look open.",
            obj_schema(
                serde_json::json!({
                    "accountId": { "type": "string" },
                    "limit": { "type": "integer" },
                    "offset": { "type": "integer" },
                }),
                &[],
            ),
            obj_schema(
                serde_json::json!({
                    "promises": { "type": "array", "items": promise_schema() },
                    "hasMore": { "type": "boolean" },
                }),
                &["promises", "hasMore"],
            ),
        ),
        define_read(
            "get_today",
            "Today's unread mail that needs attention, plus open promises and tasks due today or earlier.",
            obj_schema(
                serde_json::json!({
                    "accountId": { "type": "string" },
                    "limit": { "type": "integer" },
                    "offset": { "type": "integer" },
                }),
                &[],
            ),
            obj_schema(
                serde_json::json!({
                    "date": { "type": "string" },
                    "today": { "type": "array", "items": thread_summary_schema() },
                    "todayTotal": { "type": "integer" },
                    "openPromises": { "type": "array", "items": promise_schema() },
                    "dueTasks": { "type": "array", "items": task_schema() },
                    "hasMore": { "type": "boolean" },
                }),
                &["date", "today", "todayTotal", "openPromises", "dueTasks", "hasMore"],
            ),
        ),
        define_read(
            "search_notes",
            "Search note titles and bodies. Notes marked Exclude from AI are never returned.",
            obj_schema(
                serde_json::json!({
                    "query": { "type": "string" },
                    "limit": { "type": "integer" },
                    "offset": { "type": "integer" },
                }),
                &["query"],
            ),
            obj_schema(
                serde_json::json!({
                    "notes": { "type": "array", "items": note_hit_schema() },
                    "hasMore": { "type": "boolean" },
                }),
                &["notes", "hasMore"],
            ),
        ),
        define_read(
            "get_note",
            "Read one note in full. Notes marked Exclude from AI answer as not found.",
            obj_schema(serde_json::json!({ "noteId": { "type": "string" } }), &["noteId"]),
            obj_schema(serde_json::json!({ "note": note_detail_schema() }), &["note"]),
        ),
        define_read(
            "search_contacts",
            "Search contacts and contact groups by name, address, or detail.",
            obj_schema(
                serde_json::json!({
                    "query": { "type": "string" },
                    "limit": { "type": "integer" },
                    "offset": { "type": "integer" },
                }),
                &[],
            ),
            obj_schema(
                serde_json::json!({
                    "contacts": { "type": "array", "items": contact_schema() },
                    "groups": { "type": "array", "items": group_schema() },
                }),
                &["contacts", "groups"],
            ),
        ),
    ]
}

const KNOWN_TOOLS: &[&str] = &[
    "list_tasks",
    "create_task",
    "update_task",
    "list_open_promises",
    "get_today",
    "search_notes",
    "get_note",
    "search_contacts",
];

pub fn is_known_tool(name: &str) -> bool {
    KNOWN_TOOLS.contains(&name)
}

fn define_read(
    name: &'static str,
    description: &str,
    input: JsonObject,
    output: JsonObject,
) -> Tool {
    Tool::new(
        name,
        format!("{description} {UNTRUSTED_GUARD}"),
        std::sync::Arc::new(input),
    )
    .with_raw_output_schema(std::sync::Arc::new(output))
    .with_annotations(read_annotations(false))
}

fn define_write(
    name: &'static str,
    description: &'static str,
    input: JsonObject,
    output: JsonObject,
    idempotent: bool,
) -> Tool {
    Tool::new(name, description, std::sync::Arc::new(input))
        .with_raw_output_schema(std::sync::Arc::new(output))
        .with_annotations(super::organize_annotations(false, idempotent))
}

fn obj_schema(properties: serde_json::Value, required: &[&str]) -> JsonObject {
    let required: Vec<serde_json::Value> = required
        .iter()
        .map(|name| serde_json::Value::String((*name).to_string()))
        .collect();
    serde_json::Map::from_iter([
        ("type".to_string(), serde_json::json!("object")),
        ("properties".to_string(), properties),
        ("required".to_string(), serde_json::Value::Array(required)),
    ])
}

fn task_schema() -> serde_json::Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "id": { "type": "string" },
            "accountId": { "type": "string" },
            "title": { "type": "string" },
            "notes": { "type": ["string", "null"] },
            "kind": { "type": "string" },
            "dueKind": { "type": "string" },
            "dueValue": { "type": ["string", "null"] },
            "timeZone": { "type": ["string", "null"] },
            "repeatIntervalDays": { "type": ["integer", "null"] },
            "status": { "type": "string" },
            "threadId": { "type": ["string", "null"] },
            "createdAt": { "type": "string" },
            "updatedAt": { "type": "string" },
            "completedAt": { "type": ["string", "null"] },
            "goalId": { "type": ["string", "null"] },
        },
        "required": ["id", "accountId", "title", "notes", "kind", "dueKind", "dueValue",
            "timeZone", "repeatIntervalDays", "status", "threadId", "createdAt", "updatedAt",
            "completedAt", "goalId"],
    })
}

fn promise_schema() -> serde_json::Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "thread": thread_summary_schema(),
            "messageId": { "type": "string" },
            "sentAt": { "type": "string" },
            "recipients": { "type": "array", "items": { "type": "string" } },
            "excerpt": { "type": "string" },
        },
        "required": ["thread", "messageId", "sentAt", "recipients", "excerpt"],
    })
}

fn thread_summary_schema() -> serde_json::Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "id": { "type": "string" },
            "subject": { "type": "string" },
            "snippet": { "type": "string" },
            "participants": { "type": "array", "items": { "type": "string" } },
            "lastMessageAt": { "type": "string" },
            "lastReceivedAt": { "type": "string" },
            "unread": { "type": "boolean" },
            "starred": { "type": "boolean" },
            "archived": { "type": "boolean" },
            "trashed": { "type": "boolean" },
            "labels": { "type": "array", "items": { "type": "string" } },
            "accountId": { "type": "string" },
            "hasAttachments": { "type": "boolean" },
            "snoozedUntil": { "type": ["string", "null"] },
        },
        "required": ["id", "subject", "snippet", "participants", "lastMessageAt",
            "lastReceivedAt", "unread", "starred", "archived", "trashed", "labels",
            "accountId", "hasAttachments", "snoozedUntil"],
    })
}

fn note_hit_schema() -> serde_json::Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "id": { "type": "string" },
            "title": { "type": "string" },
            "dailyDate": { "type": ["string", "null"] },
            "matchSnippet": { "type": "string" },
            "starred": { "type": "boolean" },
        },
        "required": ["id", "title", "dailyDate", "matchSnippet", "starred"],
    })
}

fn note_detail_schema() -> serde_json::Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "id": { "type": "string" },
            "title": { "type": "string" },
            "body": { "type": "string" },
            "truncated": { "type": "boolean" },
            "createdAt": { "type": "string" },
            "updatedAt": { "type": "string" },
            "starred": { "type": "boolean" },
        },
        "required": ["id", "title", "body", "truncated", "createdAt", "updatedAt", "starred"],
    })
}

fn contact_schema() -> serde_json::Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "id": { "type": "string" },
            "displayName": { "type": ["string", "null"] },
            "addresses": { "type": "array", "items": { "type": "string" } },
            "company": { "type": ["string", "null"] },
            "role": { "type": ["string", "null"] },
            "favorite": { "type": "boolean" },
        },
        "required": ["id", "displayName", "addresses", "company", "role", "favorite"],
    })
}

fn group_schema() -> serde_json::Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "id": { "type": "string" },
            "name": { "type": "string" },
            "memberCount": { "type": "integer" },
        },
        "required": ["id", "name", "memberCount"],
    })
}

// ---- helpers ---------------------------------------------------------------

/// Every reading tool passes `ReadOnly` (all access levels allow it), so
/// the helper stays honest about the gate without refusing.
fn read_ok(context: &ToolContext) -> Result<(), super::ToolReturn> {
    context
        .require_access(crate::db::mcp::McpAccessLevel::ReadOnly)
        .map_err(|error| fail(error, McpActivityOutcome::Refused, None, None, None))
}

fn toggle_ok(context: &ToolContext, what: &str) -> Result<(), super::ToolReturn> {
    let enabled = match what {
        "tasks" => context.settings_snapshot().tasks_enabled,
        "notes" => context.settings_snapshot().notes_enabled,
        _ => context.settings_snapshot().contacts_enabled,
    };
    if enabled {
        Ok(())
    } else {
        Err(fail(
            format!("{what} are turned off in Settings → Connected Assistants"),
            McpActivityOutcome::Refused,
            None,
            None,
            None,
        ))
    }
}

/// One page of `items` at the policy page size, with whether more remain.
fn paginate<T: Clone>(items: Vec<T>, limit: Option<i64>, offset: Option<i64>) -> (Vec<T>, bool) {
    let limit = policy::page_size(limit);
    let offset = offset.unwrap_or(0).clamp(0, i64::MAX) as usize;
    let total = items.len();
    let start = offset.min(total);
    let end = start.saturating_add(limit).min(total);
    let has_more = end < total;
    (items[start..end].to_vec(), has_more)
}

fn db_fail(error: crate::AppError) -> super::ToolReturn {
    let (message, outcome) = map_db_error(error);
    fail(message, outcome, None, None, None)
}

fn contacts_enabled(context: &ToolContext) -> Result<(), super::ToolReturn> {
    toggle_ok(context, "contacts")
}

fn notes_enabled(context: &ToolContext) -> Result<(), super::ToolReturn> {
    toggle_ok(context, "notes")
}

fn tasks_enabled(context: &ToolContext) -> Result<(), super::ToolReturn> {
    toggle_ok(context, "tasks")
}

const TASK_STATUSES: &[&str] = &["open", "in_progress", "completed", "cancelled"];

/// Resolves the account a task write belongs to: an explicit account must
/// be a visible task owner (mail or connected calendar); with none given
/// the call is only unambiguous when one owner is visible. A written
/// owner resolves to its canonical spelling so exact-match checks such
/// as the goal link keep working.
async fn task_account(
    context: &ToolContext,
    requested: Option<String>,
) -> Result<String, super::ToolReturn> {
    match requested {
        Some(account) => {
            check_id("accountId", &account)?;
            let visible = context.visible_task_owner_ids().await;
            match crate::mcp::host::canonical_task_owner(&visible, &account) {
                Some(owner) => Ok(owner.to_string()),
                None => Err(fail(
                    "account not visible",
                    McpActivityOutcome::Refused,
                    Some(&account),
                    None,
                    None,
                )),
            }
        }
        None => {
            let visible = context.visible_task_owner_ids().await;
            match visible.len() {
                1 => Ok(visible[0].clone()),
                0 => Err(fail(
                    "no account is visible to this assistant",
                    McpActivityOutcome::Refused,
                    None,
                    None,
                    None,
                )),
                _ => Err(fail(
                    "more than one account is visible; specify accountId",
                    McpActivityOutcome::Refused,
                    None,
                    None,
                    None,
                )),
            }
        }
    }
}

async fn create_task_row(
    context: &ToolContext,
    request: crate::models::CreateTaskRequest,
) -> Result<crate::models::ThreadTask, crate::AppError> {
    let database = context.database.clone();
    let replicated = context.replicated_sync.clone();
    crate::run_database_task(move || {
        crate::services::create_task(&database, replicated.as_ref(), request, None)
    })
    .await
}

async fn update_task_row(
    context: &ToolContext,
    request: crate::models::UpdateTaskRequest,
) -> Result<crate::models::ThreadTask, crate::AppError> {
    let database = context.database.clone();
    let replicated = context.replicated_sync.clone();
    crate::run_database_task(move || {
        crate::services::update_task(&database, replicated.as_ref(), request)
    })
    .await
}

async fn set_status_row(
    context: &ToolContext,
    id: String,
    status: String,
) -> Result<crate::models::ThreadTask, crate::AppError> {
    let database = context.database.clone();
    let replicated = context.replicated_sync.clone();
    crate::run_database_task(move || {
        crate::services::set_task_status(&database, replicated.as_ref(), id, status, "user".into())
    })
    .await
}

/// The visible tasks in the pool, optionally narrowed to one account or
/// status. Owners are the visible task owners (mail plus connected
/// calendar), matched without regard to case, so the account filter is
/// applied in memory rather than by the exact-match list query. A task
/// whose account is hidden reads as not found.
async fn visible_tasks(
    context: &ToolContext,
    account: Option<String>,
    status: Option<String>,
) -> Result<Vec<crate::models::ThreadTask>, super::ToolReturn> {
    let visible = context.visible_task_owner_ids().await;
    let database = context.database.clone();
    let status = status.clone();
    let tasks = crate::run_database_task(move || database.list_tasks(None, status.as_deref()))
        .await
        .map_err(db_fail)?;
    Ok(tasks
        .into_iter()
        .filter(|task| {
            visible
                .iter()
                .any(|owner| owner.eq_ignore_ascii_case(&task.account_id))
                && account
                    .as_ref()
                    .is_none_or(|want| want.eq_ignore_ascii_case(&task.account_id))
        })
        .collect())
}

/// The local date, `YYYY-MM-DD`.
fn today_date() -> String {
    chrono::Local::now()
        .date_naive()
        .format("%Y-%m-%d")
        .to_string()
}

/// Whether a task is due today or earlier: its due date is the first ten
/// characters of the stored value, which is a date or an RFC 3339
/// datetime.
fn is_due(task: &crate::models::ThreadTask, today: &str) -> bool {
    task.due_value
        .as_deref()
        .map(|value| value.get(..10).unwrap_or(value) <= today)
        .unwrap_or(false)
}

fn promise_since() -> String {
    (chrono::Utc::now() - chrono::Duration::days(crate::db::PROMISE_LOOKBACK_DAYS)).to_rfc3339()
}

async fn open_promises_for(
    context: &ToolContext,
    scoped: &[String],
) -> Result<Vec<PromiseSummary>, super::ToolReturn> {
    let database = context.database.clone();
    let scoped = scoped.to_vec();
    let since = promise_since();
    let mut promises = crate::run_database_task(move || {
        let mut all = Vec::new();
        for account in &scoped {
            all.extend(
                database
                    .list_open_promises(Some(account), &since)
                    .map_err(|error| error.to_string())?,
            );
        }
        Ok::<_, String>(all)
    })
    .await
    .map_err(|error| {
        fail(
            error.to_string(),
            McpActivityOutcome::Error,
            None,
            None,
            None,
        )
    })?;
    promises.sort_by(|a, b| {
        b.sent_at
            .cmp(&a.sent_at)
            .then_with(|| a.message_id.cmp(&b.message_id))
    });
    Ok(promises
        .into_iter()
        .map(|promise| PromiseSummary {
            thread: ThreadSummary::from(promise.thread),
            message_id: promise.message_id,
            sent_at: promise.sent_at,
            recipients: promise.recipients,
            excerpt: promise.excerpt,
        })
        .collect())
}

// ---- dispatch --------------------------------------------------------------

pub async fn dispatch(
    context: &ToolContext,
    name: &str,
    arguments: Option<JsonObject>,
) -> super::ToolReturn {
    match name {
        "list_tasks" => list_tasks(context, arguments).await,
        "create_task" => create_task(context, arguments).await,
        "update_task" => update_task(context, arguments).await,
        "list_open_promises" => list_open_promises(context, arguments).await,
        "get_today" => get_today(context, arguments).await,
        "search_notes" => search_notes(context, arguments).await,
        "get_note" => get_note(context, arguments).await,
        "search_contacts" => search_contacts(context, arguments).await,
        other => fail(
            format!("unknown tool: {other}"),
            McpActivityOutcome::Refused,
            None,
            None,
            None,
        ),
    }
}

// ---- list_tasks --------------------------------------------------------------

async fn list_tasks(context: &ToolContext, arguments: Option<JsonObject>) -> super::ToolReturn {
    if let Err(ret) = read_ok(context) {
        return ret;
    }
    if let Err(ret) = tasks_enabled(context) {
        return ret;
    }
    let input: ListTasksIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    if let Some(status) = &input.status {
        if !TASK_STATUSES.contains(&status.as_str()) {
            return fail(
                format!("unknown task status: {status}"),
                McpActivityOutcome::Refused,
                None,
                None,
                None,
            );
        }
    }
    // An explicit hidden account is refused before any task is read.
    let account = match &input.account_id {
        Some(account) => {
            if !context.is_task_owner_visible(account).await {
                return fail(
                    "account not visible",
                    McpActivityOutcome::Refused,
                    Some(account),
                    None,
                    None,
                );
            }
            Some(account.clone())
        }
        None => None,
    };
    let tasks = match visible_tasks(context, account, input.status.clone()).await {
        Ok(tasks) => tasks,
        Err(ret) => return ret,
    };
    let (page, has_more) = paginate(tasks, input.limit, input.offset);
    let summaries: Vec<TaskSummary> = page.into_iter().map(TaskSummary::from).collect();
    let count = summaries.len() as i64;
    ok(
        ListTasksOut {
            tasks: summaries,
            has_more,
        },
        input.account_id.as_deref(),
        None,
        None,
        Some(count),
    )
}

// ---- create_task -------------------------------------------------------------

async fn create_task(context: &ToolContext, arguments: Option<JsonObject>) -> super::ToolReturn {
    if let Err(ret) = organize_access_ok(context) {
        return ret;
    }
    if let Err(ret) = tasks_enabled(context) {
        return ret;
    }
    let input: CreateTaskIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    if input.title.trim().is_empty() {
        return fail(
            "title must not be empty",
            McpActivityOutcome::Refused,
            None,
            None,
            None,
        );
    }
    let account = match task_account(context, input.account_id.clone()).await {
        Ok(account) => account,
        Err(ret) => return ret,
    };
    let subject_snapshot = match &input.thread_id {
        Some(thread_id) => {
            if let Err(ret) = check_id("threadId", thread_id) {
                return ret;
            }
            let database = context.database.clone();
            let lookup = thread_id.clone();
            match crate::run_database_task(move || database.get_thread(&lookup)).await {
                Ok(detail) => {
                    if detail.thread.account_id != account {
                        return fail(
                            "thread belongs to another account",
                            McpActivityOutcome::Refused,
                            Some(&account),
                            Some(thread_id),
                            None,
                        );
                    }
                    Some(detail.thread.subject)
                }
                Err(_) => {
                    return fail(
                        "thread not found",
                        McpActivityOutcome::Refused,
                        Some(&account),
                        Some(thread_id),
                        None,
                    );
                }
            }
        }
        None => None,
    };
    let request = crate::models::CreateTaskRequest {
        account_id: account.clone(),
        thread_id: input.thread_id.clone(),
        source_message_id: None,
        subject_snapshot,
        title: input.title.clone(),
        notes: input.notes.clone(),
        kind: input.kind.clone().unwrap_or_else(|| "action".to_string()),
        due_kind: input.due_kind.clone().unwrap_or_else(|| "none".to_string()),
        due_value: input.due_value.clone(),
        time_zone: input.time_zone.clone(),
        repeat_interval_days: input.repeat_interval_days,
        evidence_text: None,
        goal_id: input.goal_id.clone(),
    };
    let task = match create_task_row(context, request).await {
        Ok(task) => task,
        Err(error) => return db_fail(error),
    };
    emit_workspace_changed(&context.app_handle, WorkspaceKind::Tasks);
    ok(
        CreateTaskOut {
            task: TaskSummary::from(task),
        },
        Some(&account),
        None,
        None,
        Some(1),
    )
}

// ---- update_task -------------------------------------------------------------

async fn update_task(context: &ToolContext, arguments: Option<JsonObject>) -> super::ToolReturn {
    if let Err(ret) = organize_access_ok(context) {
        return ret;
    }
    if let Err(ret) = tasks_enabled(context) {
        return ret;
    }
    let input: UpdateTaskIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    if let Err(ret) = check_id("taskId", &input.task_id) {
        return ret;
    }
    if let Some(status) = &input.status {
        if !TASK_STATUSES.contains(&status.as_str()) {
            return fail(
                format!("unknown task status: {status}"),
                McpActivityOutcome::Refused,
                None,
                None,
                None,
            );
        }
    }
    let has_fields = [
        input.title.is_some(),
        input.notes.is_some(),
        input.kind.is_some(),
        input.due_kind.is_some(),
        input.due_value.is_some(),
        input.time_zone.is_some(),
        input.repeat_interval_days.is_some(),
        input.goal_id.is_some(),
    ]
    .into_iter()
    .any(|present| present);
    if !has_fields && input.status.is_none() {
        return fail(
            "no changes requested",
            McpActivityOutcome::Refused,
            None,
            None,
            None,
        );
    }
    // The task's account must be visible; hidden tasks read as not found.
    let current = match visible_tasks(context, None, None).await {
        Ok(tasks) => tasks.into_iter().find(|task| task.id == input.task_id),
        Err(ret) => return ret,
    };
    let current = match current {
        Some(task) => task,
        None => {
            return fail(
                "task not found",
                McpActivityOutcome::Refused,
                None,
                None,
                None,
            )
        }
    };
    let account = current.account_id.clone();
    let mut task = current;
    if has_fields {
        let request = crate::models::UpdateTaskRequest {
            id: input.task_id.clone(),
            title: input.title.clone(),
            notes: input.notes.clone().map(Some),
            kind: input.kind.clone(),
            due_kind: input.due_kind.clone(),
            due_value: input.due_value.clone().map(Some),
            time_zone: input.time_zone.clone().map(Some),
            repeat_interval_days: input.repeat_interval_days.map(Some),
            goal_id: input.goal_id.clone().map(Some),
        };
        task = match update_task_row(context, request).await {
            Ok(task) => task,
            Err(error) => return db_fail(error),
        };
    }
    if let Some(status) = &input.status {
        task = match set_status_row(context, input.task_id.clone(), status.clone()).await {
            Ok(task) => task,
            Err(error) => return db_fail(error),
        };
    }
    emit_workspace_changed(&context.app_handle, WorkspaceKind::Tasks);
    ok(
        UpdateTaskOut {
            task: TaskSummary::from(task),
        },
        Some(&account),
        None,
        None,
        Some(1),
    )
}

// ---- list_open_promises ------------------------------------------------------

async fn list_open_promises(
    context: &ToolContext,
    arguments: Option<JsonObject>,
) -> super::ToolReturn {
    if let Err(ret) = read_ok(context) {
        return ret;
    }
    let input: ListOpenPromisesIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    let scoped = match scoped_accounts(context, input.account_id.clone()).await {
        Ok(scoped) => scoped,
        Err(ret) => return ret,
    };
    let promises = match open_promises_for(context, &scoped).await {
        Ok(promises) => promises,
        Err(ret) => return ret,
    };
    let (page, has_more) = paginate(promises, input.limit, input.offset);
    let count = page.len() as i64;
    ok(
        ListOpenPromisesOut {
            promises: page,
            has_more,
        },
        input.account_id.as_deref(),
        None,
        None,
        Some(count),
    )
}

// ---- get_today ---------------------------------------------------------------

async fn get_today(context: &ToolContext, arguments: Option<JsonObject>) -> super::ToolReturn {
    if let Err(ret) = read_ok(context) {
        return ret;
    }
    let input: GetTodayIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    // A calendar-only task owner has no mail scope: its mail and
    // promise sections are empty, but its due tasks still answer. Any
    // other refusal (hidden or malformed account) stands.
    let scoped = match scoped_accounts(context, input.account_id.clone()).await {
        Ok(scoped) => scoped,
        Err(refusal) => {
            let calendar_only_owner = match &input.account_id {
                Some(account) => context.is_task_owner_visible(account).await,
                None => false,
            };
            if calendar_only_owner {
                Vec::new()
            } else {
                return refusal;
            }
        }
    };
    let database = context.database.clone();
    let accounts = scoped.clone();
    let threads = crate::run_database_task(move || {
        let mut threads = Vec::new();
        for account in &accounts {
            threads.extend(
                database
                    .list_today_mail(Some(account))?
                    .threads
                    .into_iter()
                    .map(|today| today.thread),
            );
        }
        Ok::<_, crate::db::DatabaseError>(threads)
    })
    .await;
    let threads = match threads {
        Ok(threads) => threads,
        Err(error) => return db_fail(error),
    };
    let mut threads: Vec<ThreadSummary> = threads.into_iter().map(ThreadSummary::from).collect();
    threads.sort_by(|a, b| {
        b.last_received_at
            .cmp(&a.last_received_at)
            .then_with(|| a.id.cmp(&b.id))
    });
    let today_total = threads.len() as i64;
    let (today, has_more) = paginate(threads, input.limit, input.offset);
    let promises = match open_promises_for(context, &scoped).await {
        Ok(promises) => promises.into_iter().take(policy::PAGE_MAX).collect(),
        Err(ret) => return ret,
    };
    let due_tasks = if context.settings_snapshot().tasks_enabled {
        let today = today_date();
        let all = match visible_tasks(context, input.account_id.clone(), None).await {
            Ok(tasks) => tasks,
            Err(ret) => return ret,
        };
        let mut due: Vec<TaskSummary> = all
            .into_iter()
            .filter(|task| task.status == "open" || task.status == "in_progress")
            .filter(|task| is_due(task, &today))
            .map(TaskSummary::from)
            .collect();
        due.sort_by(|a, b| {
            a.due_value
                .cmp(&b.due_value)
                .then_with(|| a.updated_at.cmp(&b.updated_at))
        });
        due.into_iter().take(policy::PAGE_MAX).collect()
    } else {
        Vec::new()
    };
    ok(
        GetTodayOut {
            date: today_date(),
            today,
            today_total,
            open_promises: promises,
            due_tasks,
            has_more,
        },
        input.account_id.as_deref(),
        None,
        None,
        Some(today_total),
    )
}

// ---- search_notes / get_note -------------------------------------------------

async fn get_note_or_refuse(
    context: &ToolContext,
    note_id: &str,
) -> Result<crate::models::Note, super::ToolReturn> {
    if let Err(ret) = check_id("noteId", note_id) {
        return Err(ret);
    }
    let database = context.database.clone();
    let lookup = note_id.to_string();
    match crate::run_database_task(move || database.get_note(&lookup)).await {
        Ok(Some(note)) if !note.exclude_from_ai && !note.trashed => Ok(note),
        Ok(_) => Err(fail(
            "note not found",
            McpActivityOutcome::Refused,
            None,
            None,
            None,
        )),
        Err(error) => Err(db_fail(error)),
    }
}

async fn search_notes(context: &ToolContext, arguments: Option<JsonObject>) -> super::ToolReturn {
    if let Err(ret) = read_ok(context) {
        return ret;
    }
    if let Err(ret) = notes_enabled(context) {
        return ret;
    }
    let input: SearchNotesIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    if let Err(error) = policy::check_workspace_query(&input.query) {
        return fail(error, McpActivityOutcome::Refused, None, None, None);
    }
    let limit = policy::page_size(input.limit);
    let offset = input.offset.unwrap_or(0).clamp(0, i64::MAX) as usize;
    // Fetch past the page so dropping excluded notes does not short it.
    let fetch = limit
        .saturating_add(offset)
        .saturating_add(policy::PAGE_MAX);
    let database = context.database.clone();
    let query = input.query.clone();
    let hits = crate::run_database_task(move || database.search_notes(&query, fetch)).await;
    let hits = match hits {
        Ok(hits) => hits,
        Err(error) => return db_fail(error),
    };
    let mut notes = Vec::new();
    for hit in hits {
        match get_note_or_refuse(context, &hit.id).await {
            Ok(_) => notes.push(NoteHit {
                id: hit.id,
                title: hit.title,
                daily_date: hit.daily_date,
                match_snippet: hit.match_snippet,
                starred: hit.starred,
            }),
            Err(_) => continue,
        }
    }
    let (page, has_more) = paginate(notes, input.limit, input.offset);
    let count = page.len() as i64;
    ok(
        SearchNotesOut {
            notes: page,
            has_more,
        },
        None,
        None,
        None,
        Some(count),
    )
}

async fn get_note(context: &ToolContext, arguments: Option<JsonObject>) -> super::ToolReturn {
    if let Err(ret) = read_ok(context) {
        return ret;
    }
    if let Err(ret) = notes_enabled(context) {
        return ret;
    }
    let input: GetNoteIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    let note = match get_note_or_refuse(context, &input.note_id).await {
        Ok(note) => note,
        Err(ret) => return ret,
    };
    let (body, truncated) = policy::truncate_chars(&note.body, policy::MESSAGE_BODY_CHARS);
    ok(
        GetNoteOut {
            note: NoteDetail {
                id: note.id,
                title: note.title,
                body,
                truncated,
                created_at: note.created_at,
                updated_at: note.updated_at,
                starred: note.starred,
            },
        },
        None,
        None,
        None,
        Some(1),
    )
}

// ---- search_contacts -----------------------------------------------------------

async fn search_contacts(
    context: &ToolContext,
    arguments: Option<JsonObject>,
) -> super::ToolReturn {
    if let Err(ret) = read_ok(context) {
        return ret;
    }
    if let Err(ret) = contacts_enabled(context) {
        return ret;
    }
    let input: SearchContactsIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    let query = input.query.clone().unwrap_or_default();
    let query = query.trim().to_string();
    if !query.is_empty() {
        if let Err(error) = policy::check_workspace_query(&query) {
            return fail(error, McpActivityOutcome::Refused, None, None, None);
        }
    }
    let limit = policy::page_size(input.limit);
    let offset = input.offset.unwrap_or(0).clamp(0, i64::MAX) as usize;
    let fetch = limit.saturating_add(offset).max(1);
    let database = context.database.clone();
    let search = query.clone();
    let profiles =
        crate::run_database_task(move || database.list_contact_profiles(&search, fetch)).await;
    let profiles = match profiles {
        Ok(profiles) => profiles,
        Err(error) => return db_fail(error),
    };
    let contacts: Vec<ContactSummary> = profiles
        .into_iter()
        .skip(offset)
        .take(limit)
        .map(|profile| ContactSummary {
            id: profile.id,
            display_name: profile.display_name,
            addresses: profile.addresses,
            company: profile.company,
            role: profile.role,
            favorite: profile.favorite,
        })
        .collect();
    let groups = {
        let database = context.database.clone();
        let groups = crate::run_database_task(move || database.list_contact_groups()).await;
        match groups {
            Ok(groups) => groups
                .into_iter()
                .filter(|group| {
                    query.is_empty()
                        || group
                            .name
                            .to_ascii_lowercase()
                            .contains(&query.to_ascii_lowercase())
                })
                .take(policy::PAGE_MAX)
                .map(|group| crate::mcp::schema::ContactGroupSummary {
                    id: group.id,
                    name: group.name,
                    member_count: group.member_ids.len(),
                })
                .collect(),
            Err(error) => return db_fail(error),
        }
    };
    let count = contacts.len() as i64;
    ok(
        SearchContactsOut { contacts, groups },
        None,
        None,
        None,
        Some(count),
    )
}

#[cfg(test)]
mod tests {
    use super::{is_due, paginate};
    use crate::models::ThreadTask;

    #[test]
    fn pages_follow_the_policy_size_with_more() {
        let items: Vec<i64> = (0..30).collect();
        let (page, has_more) = paginate(items.clone(), None, None);
        assert_eq!(page.len(), 25);
        assert!(has_more);
        let (page, has_more) = paginate(items.clone(), Some(10), Some(20));
        assert_eq!(page.len(), 10);
        assert!(!has_more);
        let (page, has_more) = paginate(items, Some(100), Some(100));
        assert!(page.is_empty());
        assert!(!has_more);
    }

    fn task(due_value: Option<&str>) -> ThreadTask {
        ThreadTask {
            id: "t".into(),
            account_id: "you@example.com".into(),
            thread_id: None,
            source_message_id: None,
            subject_snapshot: None,
            title: "Do".into(),
            notes: None,
            kind: "action".into(),
            due_kind: if due_value.is_some() { "date" } else { "none" }.into(),
            due_value: due_value.map(str::to_string),
            time_zone: None,
            repeat_interval_days: None,
            status: "open".into(),
            completion_source: None,
            evidence_text: None,
            wait_after: None,
            created_at: "2026-12-01T00:00:00Z".into(),
            updated_at: "2026-12-01T00:00:00Z".into(),
            completed_at: None,
            goal_id: None,
            completed_by_email: None,
            board_rank: None,
        }
    }

    #[test]
    fn due_on_or_before_today_counts_as_due() {
        let today = "2026-12-04";
        assert!(!is_due(&task(None), today));
        assert!(is_due(&task(Some("2026-12-04")), today));
        assert!(is_due(&task(Some("2026-12-01")), today));
        assert!(!is_due(&task(Some("2026-12-05")), today));
        assert!(is_due(&task(Some("2026-12-04T23:59:00Z")), today));
        assert!(!is_due(&task(Some("2026-12-05T00:00:00Z")), today));
    }
}
