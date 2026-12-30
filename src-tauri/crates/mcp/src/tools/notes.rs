//! Notes MCP tools (bead `threestrands-4xt.2`,
//! `docs/agent-domain-tools-design.md` Domain 2): `list_notes`,
//! `get_daily_note`, `create_note`, `update_note`, `append_daily_note`,
//! and `add_to_note`. Every tool is gated by `notes_enabled`; notes
//! marked Exclude from AI (`exclude_from_ai`) are never listed, returned,
//! or modified — they answer as not found without leaking existence or
//! content. Writes kick replicated sync and emit
//! `workspace-data-changed` with `kind: "notes"`.

use super::{
    check_id, check_threads_visible, emit_workspace_changed, fail, input_schema, map_db_error, ok,
    organize_access_ok, organize_annotations, output_schema, parse, read_access_ok,
    read_annotations, WorkspaceKind, UNTRUSTED_GUARD,
};
use crate::db::mcp::McpActivityOutcome;
use crate::mcp::host::ToolContext;
use crate::mcp::policy;
use crate::models::Note;
use rmcp::model::{JsonObject, Tool};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

// ---- schemas (self-contained in this module) ------------------------------

#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase")]
pub struct ListNotesIn {
    pub filter: Option<String>,
    pub from: Option<String>,
    pub to: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct NoteListItem {
    pub id: String,
    pub title: String,
    pub daily_date: Option<String>,
    pub preview: String,
    pub updated_at: String,
    pub starred: bool,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ListNotesOut {
    pub notes: Vec<NoteListItem>,
    pub daily_dates: Vec<String>,
    pub has_more: bool,
}

#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase")]
pub struct GetDailyNoteIn {
    pub date: String,
}

/// One note as write tools return it. The body is truncated at
/// `MESSAGE_BODY_CHARS` (see [`note_write_out`]), so a response stays
/// bounded within `TOOL_RESPONSE_MAX_BYTES` however long the note is;
/// `truncated` says whether anything was dropped.
#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct NoteWriteOut {
    pub id: String,
    pub title: String,
    pub body: String,
    pub truncated: bool,
    pub daily_date: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub starred: bool,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetDailyNoteOut {
    pub exists: bool,
    pub note: Option<NoteWriteOut>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase")]
pub struct CreateNoteIn {
    /// Note title, displayed separately above the note body.
    pub title: String,
    /// Markdown note body. Do not repeat the title as a leading `# ` heading; ThreeStrands displays `title` separately.
    pub body: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateNoteOut {
    pub note: NoteWriteOut,
}

#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase")]
pub struct UpdateNoteIn {
    pub note_id: String,
    pub expected_updated_at: String,
    /// Replacement note title, displayed separately above the note body.
    pub title: Option<String>,
    /// Replacement Markdown note body. Do not repeat the title as a leading `# ` heading; ThreeStrands displays `title` separately.
    pub body: Option<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateNoteOut {
    pub note: NoteWriteOut,
}

#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase")]
pub struct AppendDailyNoteIn {
    pub date: String,
    pub text: String,
    pub expected_updated_at: Option<String>,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AppendDailyNoteOut {
    pub note: NoteWriteOut,
}

#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase")]
pub struct AddToNoteIn {
    pub target_note_id: Option<String>,
    pub new_note_title: Option<String>,
    pub expected_updated_at: Option<String>,
    pub thread_id: String,
    pub message_id: String,
    pub quote: Option<String>,
    pub draft_body: Option<String>,
    pub include_source: Option<bool>,
    pub date_label: String,
}

#[derive(Debug, Clone, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AddToNoteOut {
    pub note: NoteWriteOut,
    pub added: bool,
    pub created_note: bool,
}

// ---- definitions -----------------------------------------------------------

fn define_list_notes() -> Tool {
    define_read(
        "list_notes",
        "List notes (recent, starred, or daily-note dates in a range). Notes marked Exclude from AI are never listed.",
        input_schema::<ListNotesIn>(),
        output_schema::<ListNotesOut>(),
    )
}

fn define_get_daily_note() -> Tool {
    define_read(
        "get_daily_note",
        "Read one day's daily note. A missing, trashed, or Exclude-from-AI day answers as not existing.",
        input_schema::<GetDailyNoteIn>(),
        output_schema::<GetDailyNoteOut>(),
    )
}

fn define_create_note() -> Tool {
    define_write(
        "create_note",
        "Create a note. The title is displayed separately above the body, so do not repeat it as a leading H1 (# ...) heading in body. It appears in the app without a window switch.",
        input_schema::<CreateNoteIn>(),
        output_schema::<CreateNoteOut>(),
        false,
    )
}

fn define_update_note() -> Tool {
    define_write(
        "update_note",
        "Change a note's title and/or body. expectedUpdatedAt must match the version last read; daily notes are changed with append_daily_note. The title is displayed separately, so do not repeat it as a leading H1 (# ...) heading in body.",
        input_schema::<UpdateNoteIn>(),
        output_schema::<UpdateNoteOut>(),
        true,
    )
}

fn define_append_daily_note() -> Tool {
    define_write(
        "append_daily_note",
        "Append text to one day's daily note, creating it when the day has none yet.",
        input_schema::<AppendDailyNoteIn>(),
        output_schema::<AppendDailyNoteOut>(),
        false,
    )
}

fn define_add_to_note() -> Tool {
    define_write(
        "add_to_note",
        "Add a passage of a message (or a draft) to an existing or new note, with a link to its conversation. No files are attached.",
        input_schema::<AddToNoteIn>(),
        output_schema::<AddToNoteOut>(),
        false,
    )
}

crate::mcp_handler!(handle_list_notes, list_notes);
crate::mcp_handler!(handle_get_daily_note, get_daily_note);
crate::mcp_handler!(handle_create_note, create_note);
crate::mcp_handler!(handle_update_note, update_note);
crate::mcp_handler!(handle_append_daily_note, append_daily_note);
crate::mcp_handler!(handle_add_to_note, add_to_note);

pub(super) const TOOLS: &[super::ToolSpec] = &[
    crate::mcp_tool_spec!("list_notes", define_list_notes, handle_list_notes),
    crate::mcp_tool_spec!(
        "get_daily_note",
        define_get_daily_note,
        handle_get_daily_note
    ),
    crate::mcp_tool_spec!("create_note", define_create_note, handle_create_note),
    crate::mcp_tool_spec!("update_note", define_update_note, handle_update_note),
    crate::mcp_tool_spec!(
        "append_daily_note",
        define_append_daily_note,
        handle_append_daily_note
    ),
    crate::mcp_tool_spec!("add_to_note", define_add_to_note, handle_add_to_note),
];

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
        .with_annotations(organize_annotations(false, idempotent))
}

// ---- helpers ---------------------------------------------------------------

/// Every notes tool honors the Settings → Connected Assistants toggle.
fn notes_enabled(context: &ToolContext) -> Result<(), super::ToolReturn> {
    if context.settings_snapshot().notes_enabled {
        Ok(())
    } else {
        Err(fail(
            "notes are turned off in Settings → Connected Assistants",
            McpActivityOutcome::Refused,
            None,
            None,
            None,
        ))
    }
}

fn db_fail(error: crate::AppError) -> super::ToolReturn {
    let (message, outcome) = map_db_error(error);
    fail(message, outcome, None, None, None)
}

fn refused(message: impl Into<String>) -> super::ToolReturn {
    fail(message, McpActivityOutcome::Refused, None, None, None)
}

/// The bounded note projection write/read tools return: the body is
/// truncated at `MESSAGE_BODY_CHARS`, like `workspace::get_note`, so one
/// note can never push a response past `TOOL_RESPONSE_MAX_BYTES`.
fn note_write_out(note: &Note) -> NoteWriteOut {
    let (body, truncated) = policy::truncate_chars(&note.body, policy::MESSAGE_BODY_CHARS);
    NoteWriteOut {
        id: note.id.clone(),
        title: note.title.clone(),
        body,
        truncated,
        daily_date: note.daily_date.clone(),
        created_at: note.created_at.clone(),
        updated_at: note.updated_at.clone(),
        starred: note.starred,
    }
}

fn kick_and_emit(context: &ToolContext) {
    crate::services::notes::kick_notes_sync(&context.database, context.replicated_sync.as_ref());
    emit_workspace_changed(&context.events, WorkspaceKind::Notes);
}

// ---- dispatch --------------------------------------------------------------

pub async fn dispatch(
    context: &ToolContext,
    name: &str,
    arguments: Option<JsonObject>,
) -> super::ToolReturn {
    match TOOLS.iter().find(|spec| spec.name == name) {
        Some(spec) => (spec.handler)(context, arguments).await,
        None => fail(
            format!("unknown tool: {name}"),
            McpActivityOutcome::Refused,
            None,
            None,
            None,
        ),
    }
}

// ---- list_notes ------------------------------------------------------------

async fn list_notes(context: &ToolContext, arguments: Option<JsonObject>) -> super::ToolReturn {
    if let Err(ret) = read_access_ok(context) {
        return ret;
    }
    if let Err(ret) = notes_enabled(context) {
        return ret;
    }
    let input: ListNotesIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    let filter = input.filter.as_deref().unwrap_or("recent");
    if !matches!(filter, "recent" | "starred" | "daily_dates") {
        return refused(format!("unknown notes filter: {filter}"));
    }
    let limit = policy::page_size(input.limit);
    let offset = input.offset.unwrap_or(0).clamp(0, i64::MAX) as usize;
    if filter == "daily_dates" {
        let (Some(from), Some(to)) = (&input.from, &input.to) else {
            return refused("from and to are required for the daily_dates filter");
        };
        if let Err(error) = policy::check_iso_date_range(from, to) {
            return refused(error);
        }
        let database = context.database.clone();
        let from = from.clone();
        let to = to.clone();
        let dates = match crate::run_database_task(move || {
            database.list_daily_note_dates_for_ai(&from, &to)
        })
        .await
        {
            Ok(dates) => dates,
            Err(error) => return db_fail(error),
        };
        let has_more = offset.saturating_add(limit) < dates.len();
        let page: Vec<String> = dates.into_iter().skip(offset).take(limit).collect();
        let count = page.len() as i64;
        return ok(
            ListNotesOut {
                notes: Vec::new(),
                daily_dates: page,
                has_more,
            },
            None,
            None,
            None,
            Some(count),
        );
    }
    // Fetch one past the page directly in SQL so `hasMore` is exact even
    // past the 500-row cap; exclusion happens in SQL, never in memory.
    let fetch = limit.saturating_add(1);
    let database = context.database.clone();
    let summaries = if filter == "starred" {
        crate::run_database_task(move || database.list_starred_notes_for_ai(fetch, offset)).await
    } else {
        crate::run_database_task(move || database.list_recent_notes_for_ai(fetch, offset)).await
    };
    let summaries = match summaries {
        Ok(summaries) => summaries,
        Err(error) => return db_fail(error),
    };
    let has_more = summaries.len() > limit;
    let notes: Vec<NoteListItem> = summaries
        .into_iter()
        .take(limit)
        .map(|summary| NoteListItem {
            id: summary.id,
            title: summary.title,
            daily_date: summary.daily_date,
            preview: summary.preview,
            updated_at: summary.updated_at,
            starred: summary.starred,
        })
        .collect();
    let count = notes.len() as i64;
    ok(
        ListNotesOut {
            notes,
            daily_dates: Vec::new(),
            has_more,
        },
        None,
        None,
        None,
        Some(count),
    )
}

// ---- get_daily_note --------------------------------------------------------

async fn get_daily_note(context: &ToolContext, arguments: Option<JsonObject>) -> super::ToolReturn {
    if let Err(ret) = read_access_ok(context) {
        return ret;
    }
    if let Err(ret) = notes_enabled(context) {
        return ret;
    }
    let input: GetDailyNoteIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    if let Err(error) = policy::check_iso_date("date", &input.date) {
        return refused(error);
    }
    let database = context.database.clone();
    let date = input.date.clone();
    let note = match crate::run_database_task(move || database.get_daily_note(&date)).await {
        Ok(note) => note,
        Err(error) => return db_fail(error),
    };
    // Absent, trashed, and Exclude-from-AI days are indistinguishable.
    match note {
        Some(note) if !note.trashed && !note.exclude_from_ai => ok(
            GetDailyNoteOut {
                exists: true,
                note: Some(note_write_out(&note)),
            },
            None,
            None,
            None,
            Some(1),
        ),
        _ => ok(
            GetDailyNoteOut {
                exists: false,
                note: None,
            },
            None,
            None,
            None,
            Some(0),
        ),
    }
}

// ---- create_note -----------------------------------------------------------

async fn create_note(context: &ToolContext, arguments: Option<JsonObject>) -> super::ToolReturn {
    if let Err(ret) = organize_access_ok(context) {
        return ret;
    }
    if let Err(ret) = notes_enabled(context) {
        return ret;
    }
    let input: CreateNoteIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    if let Err(error) = policy::check_note_title(&input.title) {
        return refused(error);
    }
    if let Err(error) = policy::check_note_body(&input.body) {
        return refused(error);
    }
    let database = context.database.clone();
    let title = input.title.clone();
    let body = input.body.clone();
    let note = match crate::run_database_task(move || database.create_note(&title, &body)).await {
        Ok(note) => note,
        Err(error) => return db_fail(error),
    };
    kick_and_emit(context);
    ok(
        CreateNoteOut {
            note: note_write_out(&note),
        },
        None,
        None,
        None,
        Some(1),
    )
}

// ---- update_note -----------------------------------------------------------

async fn update_note(context: &ToolContext, arguments: Option<JsonObject>) -> super::ToolReturn {
    if let Err(ret) = organize_access_ok(context) {
        return ret;
    }
    if let Err(ret) = notes_enabled(context) {
        return ret;
    }
    let input: UpdateNoteIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    if input.title.is_none() && input.body.is_none() {
        return refused("provide a title or a body to update");
    }
    if let Err(ret) = check_id("noteId", &input.note_id) {
        return ret;
    }
    if let Err(ret) = check_id("expectedUpdatedAt", &input.expected_updated_at) {
        return ret;
    }
    if let Some(title) = &input.title {
        if let Err(error) = policy::check_note_title(title) {
            return refused(error);
        }
    }
    if let Some(body) = &input.body {
        if let Err(error) = policy::check_note_body(body) {
            return refused(error);
        }
    }
    let database = context.database.clone();
    let note_id = input.note_id.clone();
    let next_title = input.title.clone();
    let next_body = input.body.clone();
    let expected = input.expected_updated_at.clone();
    let save = match crate::run_database_task(move || {
        database.save_note_for_ai(
            &note_id,
            next_title.as_deref(),
            next_body.as_deref(),
            &expected,
        )
    })
    .await
    {
        Ok(save) => save,
        Err(crate::AppError::Database(crate::db::DatabaseError::NotFound(_))) => {
            return refused("note not found");
        }
        Err(error) => return db_fail(error),
    };
    if !save.saved {
        // Never leak the current version's content in a conflict refusal.
        return refused("note was changed since expectedUpdatedAt; reload it before updating");
    }
    let Some(note) = save.note else {
        return refused("note was changed since expectedUpdatedAt; reload it before updating");
    };
    kick_and_emit(context);
    ok(
        UpdateNoteOut {
            note: note_write_out(&note),
        },
        None,
        None,
        None,
        Some(1),
    )
}

// ---- append_daily_note -----------------------------------------------------

async fn append_daily_note(
    context: &ToolContext,
    arguments: Option<JsonObject>,
) -> super::ToolReturn {
    if let Err(ret) = organize_access_ok(context) {
        return ret;
    }
    if let Err(ret) = notes_enabled(context) {
        return ret;
    }
    let input: AppendDailyNoteIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    if let Err(error) = policy::check_iso_date("date", &input.date) {
        return refused(error);
    }
    if input.text.trim().is_empty() {
        return refused("text must not be empty");
    }
    if let Err(error) = policy::check_note_body(&input.text) {
        return refused(error);
    }
    // The service loads the day, refuses trashed/Exclude-from-AI days as
    // not found (writing nothing), checks `expectedUpdatedAt` against the
    // current state, guards code fences and size, saves, and kicks sync.
    let note = match crate::services::notes::append_daily_note(
        context.database.clone(),
        context.replicated_sync.clone(),
        input.date.clone(),
        input.text.clone(),
        input.expected_updated_at.clone(),
    )
    .await
    {
        Ok(note) => note,
        Err(crate::services::notes::AppendDailyNoteError::NotFound) => {
            return refused("note not found");
        }
        Err(crate::services::notes::AppendDailyNoteError::Stale) => {
            return refused(
                "daily note was changed since expectedUpdatedAt; reload it before appending",
            );
        }
        Err(crate::services::notes::AppendDailyNoteError::Message(message)) => {
            return refused(message);
        }
    };
    emit_workspace_changed(&context.events, WorkspaceKind::Notes);
    ok(
        AppendDailyNoteOut {
            note: note_write_out(&note),
        },
        None,
        None,
        None,
        Some(1),
    )
}

// ---- add_to_note -----------------------------------------------------------

async fn add_to_note(context: &ToolContext, arguments: Option<JsonObject>) -> super::ToolReturn {
    if let Err(ret) = organize_access_ok(context) {
        return ret;
    }
    if let Err(ret) = notes_enabled(context) {
        return ret;
    }
    let input: AddToNoteIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    let has_target = input.target_note_id.is_some();
    let has_new_title = input.new_note_title.is_some();
    if has_target == has_new_title {
        return refused("provide exactly one of targetNoteId or newNoteTitle");
    }
    if let Some(title) = &input.new_note_title {
        if let Err(error) = policy::check_note_title(title) {
            return refused(error);
        }
        if input.expected_updated_at.is_some() {
            return refused("expectedUpdatedAt must be omitted when creating a new note");
        }
    }
    if let Some(target) = &input.target_note_id {
        if let Err(ret) = check_id("targetNoteId", target) {
            return ret;
        }
    }
    if let Err(ret) = check_id("messageId", &input.message_id) {
        return ret;
    }
    if let Err(ret) = check_threads_visible(context, std::slice::from_ref(&input.thread_id)).await {
        return ret;
    }
    let database = context.database.clone();
    let message_id = input.message_id.clone();
    let thread_id = input.thread_id.clone();
    let belongs =
        match crate::run_database_task(move || database.message_in_thread(&message_id, &thread_id))
            .await
        {
            Ok(belongs) => belongs,
            Err(error) => return db_fail(error),
        };
    if !belongs {
        return refused("message not found in this thread");
    }
    let draft = input
        .draft_body
        .as_ref()
        .map(|body| crate::db::note_additions::NoteCaptureDraft {
            body: body.clone(),
            include_source: input.include_source.unwrap_or(false),
        });
    let request = crate::db::note_additions::AddToNoteRequest {
        target: match (&input.target_note_id, &input.new_note_title) {
            (Some(id), None) => crate::db::note_additions::AddTarget::Note { id: id.clone() },
            (None, Some(title)) => crate::db::note_additions::AddTarget::New {
                title: title.clone(),
            },
            _ => return refused("provide exactly one of targetNoteId or newNoteTitle"),
        },
        expected: input.expected_updated_at.clone(),
        thread: input.thread_id.clone(),
        message: input.message_id.clone(),
        quote: input.quote.clone(),
        draft,
        date_label: input.date_label.clone(),
        files: Vec::new(),
    };
    let database = context.database.clone();
    let addition =
        match crate::run_database_task(move || database.add_to_note_for_ai(&request, Vec::new()))
            .await
        {
            Ok(addition) => addition,
            Err(crate::AppError::Database(crate::db::DatabaseError::NotFound(_))) => {
                return refused("note not found");
            }
            Err(error) => return db_fail(error),
        };
    if addition.added {
        kick_and_emit(context);
    }
    ok(
        AddToNoteOut {
            note: note_write_out(&addition.note),
            added: addition.added,
            created_note: addition.created_note,
        },
        None,
        None,
        None,
        Some(1),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::mcp::{McpAccessLevel, McpSettings};
    use crate::runtime_events::{AppEventSink, BroadcastEventSink, RuntimeEvent};
    use rmcp::model::ContentBlock;
    use std::collections::BTreeSet;
    use std::sync::{Arc, RwLock};

    const VISIBLE: &str = "you@example.com";
    const HIDDEN: &str = "hidden@example.com";

    fn new_db() -> Arc<crate::db::Database> {
        Arc::new(crate::db::Database::open_memory())
    }

    fn test_settings(access: McpAccessLevel, notes_enabled: bool) -> McpSettings {
        McpSettings {
            enabled: true,
            access_level: access,
            notes_enabled,
            ..Default::default()
        }
    }

    fn test_context(
        database: Arc<crate::db::Database>,
        settings: McpSettings,
        events: Option<Arc<dyn AppEventSink>>,
    ) -> ToolContext {
        let correspondence = crate::correspondence::Correspondence {
            sending_identity: Arc::new(crate::scheduled_send::keychain_identity),
            accounts: Arc::new(tokio::sync::Mutex::new(std::collections::HashMap::new())),
            database: database.clone(),
            root: std::env::temp_dir(),
            gate: Arc::new(tokio::sync::RwLock::new(())),
            edits: Arc::new(tokio::sync::Mutex::new(())),
            scheduling: Arc::new(tokio::sync::Mutex::new(())),
            draft_pushes: Arc::new(tokio::sync::Mutex::new(())),
            draft_events: Arc::new(|_| {}),
            draft_pull_requested: Arc::default(),
        };
        ToolContext {
            database,
            correspondence,
            auth_config: crate::auth::AuthConfig::default(),
            recording: None,
            events,
            replicated_sync: None,
            settings: Arc::new(RwLock::new(settings)),
            client_name: Arc::new(RwLock::new("NotesTest".to_string())),
            client_version: Arc::new(RwLock::new("test".to_string())),
            session_id: "notes-session".to_string(),
            approvals: Arc::new(crate::mcp::approval::ApprovalRegistry::new()),
            tool_call_permits: Arc::new(tokio::sync::Semaphore::new(
                crate::mcp::policy::MAX_CONCURRENT_TOOL_CALLS,
            )),
            session_auth: Arc::new(RwLock::new(crate::mcp::host::SessionAuth::Interactive)),
        }
    }

    fn organized(database: Arc<crate::db::Database>) -> ToolContext {
        test_context(
            database,
            test_settings(McpAccessLevel::ReadOrganize, true),
            None,
        )
    }

    async fn call(
        context: &ToolContext,
        name: &str,
        args: serde_json::Value,
    ) -> super::super::ToolReturn {
        let object = args.as_object().cloned().unwrap_or_default();
        dispatch(context, name, Some(object)).await
    }

    fn structured(ret: &super::super::ToolReturn) -> serde_json::Value {
        ret.result
            .structured_content
            .clone()
            .unwrap_or_else(|| panic!("expected structured content, got {:?}", ret.result))
    }

    fn error_text(ret: &super::super::ToolReturn) -> String {
        ret.result
            .content
            .iter()
            .map(|block| match block {
                ContentBlock::Text(text) => text.text.clone(),
                other => format!("{other:?}"),
            })
            .collect::<Vec<String>>()
            .join("\n")
    }

    fn assert_refused(ret: &super::super::ToolReturn) {
        assert_eq!(ret.result.is_error, Some(true), "{}", error_text(ret));
    }

    fn assert_ok(ret: &super::super::ToolReturn) {
        assert_ne!(ret.result.is_error, Some(true), "{}", error_text(ret));
    }

    fn seed_thread(
        db: &crate::db::Database,
        account: &str,
        provider: &str,
        message_id: &str,
    ) -> String {
        db.adopt_account(account).unwrap();
        let message =
            crate::db::test_support::message(message_id, provider, "2026-03-05T14:15:00Z", "body");
        db.upsert_thread(account, &[message]).unwrap();
        format!("{account}:{provider}")
    }

    #[tokio::test]
    async fn list_notes_never_lists_excluded_notes_in_any_filter() {
        let db = new_db();
        let visible = db.create_note("Visible", "visible body").unwrap();
        db.set_note_starred(&visible.id, true).unwrap();
        let excluded = db.create_note("Secret", "secret body").unwrap();
        db.set_note_starred(&excluded.id, true).unwrap();
        db.set_note_exclude_from_ai(&excluded.id, true).unwrap();
        db.save_daily_note_edit("2026-03-04", "visible day", None)
            .unwrap();
        let excluded_day = db
            .save_daily_note_edit("2026-03-05", "secret day", None)
            .unwrap()
            .note
            .unwrap();
        db.set_note_exclude_from_ai(&excluded_day.id, true).unwrap();
        let context = organized(db.clone());

        let recent = call(&context, "list_notes", serde_json::json!({})).await;
        assert_ok(&recent);
        let recent = structured(&recent);
        let recent_ids: Vec<&str> = recent["notes"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|note| note["id"].as_str())
            .collect();
        assert!(recent_ids.contains(&visible.id.as_str()), "{recent}");
        assert!(!recent_ids.contains(&excluded.id.as_str()), "{recent}");

        let starred = call(
            &context,
            "list_notes",
            serde_json::json!({ "filter": "starred" }),
        )
        .await;
        assert_ok(&starred);
        let starred = structured(&starred);
        let starred_ids: Vec<&str> = starred["notes"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|note| note["id"].as_str())
            .collect();
        assert_eq!(starred_ids, vec![visible.id.as_str()], "{starred}");

        let dates = call(
            &context,
            "list_notes",
            serde_json::json!({
                "filter": "daily_dates", "from": "2026-03-01", "to": "2026-03-31"
            }),
        )
        .await;
        assert_ok(&dates);
        let dates = structured(&dates);
        assert_eq!(
            dates["dailyDates"],
            serde_json::json!(["2026-03-04"]),
            "{dates}"
        );
        assert!(dates["notes"].as_array().unwrap().is_empty());

        let page = call(
            &context,
            "list_notes",
            serde_json::json!({ "limit": 1, "offset": 0 }),
        )
        .await;
        assert_ok(&page);
        let page = structured(&page);
        assert_eq!(page["notes"].as_array().unwrap().len(), 1, "{page}");
        assert_eq!(page["hasMore"], true, "{page}");
    }

    #[tokio::test]
    async fn get_daily_note_answers_excluded_trashed_and_missing_as_absent() {
        let db = new_db();
        db.save_daily_note_edit("2026-03-04", "visible day", None)
            .unwrap();
        let excluded_day = db
            .save_daily_note_edit("2026-03-05", "secret day", None)
            .unwrap()
            .note
            .unwrap();
        db.set_note_exclude_from_ai(&excluded_day.id, true).unwrap();
        let trashed_day = db
            .save_daily_note_edit("2026-03-06", "trashed day", None)
            .unwrap()
            .note
            .unwrap();
        db.trash_note(&trashed_day.id).unwrap();
        let context = organized(db);

        let visible = call(
            &context,
            "get_daily_note",
            serde_json::json!({ "date": "2026-03-04" }),
        )
        .await;
        assert_ok(&visible);
        let visible = structured(&visible);
        assert_eq!(visible["exists"], true, "{visible}");
        assert_eq!(visible["note"]["body"], "visible day", "{visible}");

        for date in ["2026-03-05", "2026-03-06", "2026-03-07"] {
            let absent = call(
                &context,
                "get_daily_note",
                serde_json::json!({ "date": date }),
            )
            .await;
            assert_ok(&absent);
            let absent = structured(&absent);
            assert_eq!(absent["exists"], false, "{date}: {absent}");
            assert_eq!(absent["note"], serde_json::Value::Null, "{date}: {absent}");
        }
    }

    #[tokio::test]
    async fn notes_disabled_refuses_all_six_tools() {
        let db = new_db();
        let context = test_context(db, test_settings(McpAccessLevel::ReadOrganize, false), None);
        let calls: [(&str, serde_json::Value); 6] = [
            ("list_notes", serde_json::json!({})),
            (
                "get_daily_note",
                serde_json::json!({ "date": "2026-03-04" }),
            ),
            (
                "create_note",
                serde_json::json!({ "title": "T", "body": "B" }),
            ),
            (
                "update_note",
                serde_json::json!({
                    "noteId": "n1", "expectedUpdatedAt": "v1", "body": "B"
                }),
            ),
            (
                "append_daily_note",
                serde_json::json!({ "date": "2026-03-04", "text": "hi" }),
            ),
            (
                "add_to_note",
                serde_json::json!({
                    "targetNoteId": "n1", "threadId": "you@example.com:t1",
                    "messageId": "m1", "dateLabel": "Mar 4"
                }),
            ),
        ];
        for (name, args) in calls {
            let ret = call(&context, name, args).await;
            assert_refused(&ret);
            assert!(
                error_text(&ret).contains("notes are turned off"),
                "{name}: {}",
                error_text(&ret)
            );
        }
    }

    #[tokio::test]
    async fn read_only_refuses_all_write_tools() {
        let db = new_db();
        let note = db.create_note("Visible", "body").unwrap();
        let context = test_context(db, test_settings(McpAccessLevel::ReadOnly, true), None);
        let calls: [(&str, serde_json::Value); 4] = [
            (
                "create_note",
                serde_json::json!({ "title": "T", "body": "B" }),
            ),
            (
                "update_note",
                serde_json::json!({
                    "noteId": note.id, "expectedUpdatedAt": note.updated_at, "body": "B2"
                }),
            ),
            (
                "append_daily_note",
                serde_json::json!({ "date": "2026-03-04", "text": "hi" }),
            ),
            (
                "add_to_note",
                serde_json::json!({
                    "targetNoteId": note.id, "threadId": "you@example.com:t1",
                    "messageId": "m1", "dateLabel": "Mar 4"
                }),
            ),
        ];
        for (name, args) in calls {
            let ret = call(&context, name, args).await;
            assert_refused(&ret);
        }
        // The read tools still work at ReadOnly.
        let listed = call(&context, "list_notes", serde_json::json!({})).await;
        assert_ok(&listed);
    }

    #[tokio::test]
    async fn update_note_refuses_excluded_daily_and_stale_without_leaking() {
        let db = new_db();
        let visible = db.create_note("Visible", "current secret body").unwrap();
        let excluded = db.create_note("Secret", "excluded body").unwrap();
        db.set_note_exclude_from_ai(&excluded.id, true).unwrap();
        let excluded_after = db.get_note(&excluded.id).unwrap().unwrap();
        let daily = db
            .save_daily_note_edit("2026-03-04", "day body", None)
            .unwrap()
            .note
            .unwrap();
        let context = organized(db.clone());

        // Excluded: indistinguishable from missing, nothing written.
        let ret = call(
            &context,
            "update_note",
            serde_json::json!({
                "noteId": excluded.id,
                "expectedUpdatedAt": excluded_after.updated_at,
                "body": "replaced"
            }),
        )
        .await;
        assert_refused(&ret);
        assert!(
            error_text(&ret).contains("note not found"),
            "{}",
            error_text(&ret)
        );
        assert_eq!(
            db.get_note(&excluded.id).unwrap().unwrap().body,
            "excluded body"
        );

        // Stale: refused without leaking the current content.
        let ret = call(
            &context,
            "update_note",
            serde_json::json!({
                "noteId": visible.id,
                "expectedUpdatedAt": "2020-01-01T00:00:00+00:00",
                "body": "replaced"
            }),
        )
        .await;
        assert_refused(&ret);
        assert!(
            !error_text(&ret).contains("current secret body"),
            "{}",
            error_text(&ret)
        );
        assert_eq!(
            db.get_note(&visible.id).unwrap().unwrap().body,
            "current secret body"
        );

        // Daily notes must go through append_daily_note.
        let ret = call(
            &context,
            "update_note",
            serde_json::json!({
                "noteId": daily.id,
                "expectedUpdatedAt": daily.updated_at,
                "body": "replaced"
            }),
        )
        .await;
        assert_refused(&ret);
        assert!(
            error_text(&ret).contains("append_daily_note"),
            "{}",
            error_text(&ret)
        );

        // Happy path: body-only update keeps the title.
        let ret = call(
            &context,
            "update_note",
            serde_json::json!({
                "noteId": visible.id,
                "expectedUpdatedAt": visible.updated_at,
                "body": "new body"
            }),
        )
        .await;
        assert_ok(&ret);
        let out = structured(&ret);
        assert_eq!(out["note"]["title"], "Visible", "{out}");
        assert_eq!(out["note"]["body"], "new body", "{out}");
        assert_eq!(db.get_note(&visible.id).unwrap().unwrap().body, "new body");
    }

    #[tokio::test]
    async fn append_daily_note_refuses_excluded_stale_and_unclosed_fences() {
        let db = new_db();
        let visible = db
            .save_daily_note_edit("2026-03-04", "first", None)
            .unwrap()
            .note
            .unwrap();
        let excluded_day = db
            .save_daily_note_edit("2026-03-05", "secret day", None)
            .unwrap()
            .note
            .unwrap();
        db.set_note_exclude_from_ai(&excluded_day.id, true).unwrap();
        let fenced_day = db
            .save_daily_note_edit("2026-03-06", "```\ncode\n", None)
            .unwrap()
            .note
            .unwrap();
        let context = organized(db.clone());

        // Excluded day: not found, nothing written.
        let ret = call(
            &context,
            "append_daily_note",
            serde_json::json!({
                "date": "2026-03-05", "text": "more",
                "expectedUpdatedAt": excluded_day.updated_at
            }),
        )
        .await;
        assert_refused(&ret);
        assert!(
            error_text(&ret).contains("note not found"),
            "{}",
            error_text(&ret)
        );
        assert_eq!(
            db.get_daily_note("2026-03-05").unwrap().unwrap().body,
            "secret day"
        );

        // Stale on an existing day (expected omitted) and on a missing day.
        for args in [
            serde_json::json!({ "date": "2026-03-04", "text": "more" }),
            serde_json::json!({
                "date": "2026-03-08", "text": "more",
                "expectedUpdatedAt": "2020-01-01T00:00:00+00:00"
            }),
        ] {
            let ret = call(&context, "append_daily_note", args).await;
            assert_refused(&ret);
            assert!(
                error_text(&ret).contains("expectedUpdatedAt"),
                "{}",
                error_text(&ret)
            );
        }
        assert!(db.get_daily_note("2026-03-08").unwrap().is_none());
        assert_eq!(
            db.get_daily_note("2026-03-04").unwrap().unwrap().body,
            "first"
        );

        // Unclosed fence in the new text, and in the existing body.
        let ret = call(
            &context,
            "append_daily_note",
            serde_json::json!({
                "date": "2026-03-04", "text": "```\ncode",
                "expectedUpdatedAt": db.get_daily_note("2026-03-04").unwrap().unwrap().updated_at
            }),
        )
        .await;
        assert_refused(&ret);
        assert!(
            error_text(&ret).contains("code block"),
            "{}",
            error_text(&ret)
        );
        let ret = call(
            &context,
            "append_daily_note",
            serde_json::json!({
                "date": "2026-03-06", "text": "clean text",
                "expectedUpdatedAt": fenced_day.updated_at
            }),
        )
        .await;
        assert_refused(&ret);
        assert!(
            error_text(&ret).contains("code block"),
            "{}",
            error_text(&ret)
        );
        assert_eq!(
            db.get_daily_note("2026-03-04").unwrap().unwrap().body,
            "first"
        );

        // Happy paths: append joins with a blank line; a missing day is created.
        let current = db.get_daily_note("2026-03-04").unwrap().unwrap();
        let ret = call(
            &context,
            "append_daily_note",
            serde_json::json!({
                "date": "2026-03-04", "text": "second",
                "expectedUpdatedAt": current.updated_at
            }),
        )
        .await;
        assert_ok(&ret);
        assert_eq!(structured(&ret)["note"]["body"], "first\n\nsecond");
        let _ = visible;
        let ret = call(
            &context,
            "append_daily_note",
            serde_json::json!({ "date": "2026-03-09", "text": "brand new day" }),
        )
        .await;
        assert_ok(&ret);
        assert_eq!(
            db.get_daily_note("2026-03-09").unwrap().unwrap().body,
            "brand new day"
        );
    }

    #[tokio::test]
    async fn add_to_note_refuses_excluded_hidden_and_mismatched_and_writes() {
        let db = new_db();
        let visible_thread = seed_thread(&db, VISIBLE, "t1", "m1");
        let hidden_thread = seed_thread(&db, HIDDEN, "t2", "m2");
        let visible = db.create_note("Visible", "before").unwrap();
        let excluded = db.create_note("Secret", "excluded before").unwrap();
        db.set_note_exclude_from_ai(&excluded.id, true).unwrap();
        let excluded_after = db.get_note(&excluded.id).unwrap().unwrap();
        let mut settings = test_settings(McpAccessLevel::ReadOrganize, true);
        settings.visible_accounts = Some(BTreeSet::from([VISIBLE.to_string()]));
        let context = test_context(db.clone(), settings, None);

        let base = serde_json::json!({
            "threadId": visible_thread, "messageId": "m1",
            "quote": "quoted", "dateLabel": "Mar 4"
        });
        let mut excluded_args = base.clone();
        excluded_args["targetNoteId"] = serde_json::json!(excluded.id);
        excluded_args["expectedUpdatedAt"] = serde_json::json!(excluded_after.updated_at);
        let ret = call(&context, "add_to_note", excluded_args).await;
        assert_refused(&ret);
        assert!(
            error_text(&ret).contains("note not found"),
            "{}",
            error_text(&ret)
        );
        assert_eq!(
            db.get_note(&excluded.id).unwrap().unwrap().body,
            "excluded before"
        );

        let mut hidden_args = base.clone();
        hidden_args["targetNoteId"] = serde_json::json!(visible.id);
        hidden_args["expectedUpdatedAt"] = serde_json::json!(visible.updated_at);
        hidden_args["threadId"] = serde_json::json!(hidden_thread);
        hidden_args["messageId"] = serde_json::json!("m2");
        let ret = call(&context, "add_to_note", hidden_args).await;
        assert_refused(&ret);
        assert_eq!(db.get_note(&visible.id).unwrap().unwrap().body, "before");

        let mut mismatch_args = base.clone();
        mismatch_args["targetNoteId"] = serde_json::json!(visible.id);
        mismatch_args["expectedUpdatedAt"] = serde_json::json!(visible.updated_at);
        mismatch_args["messageId"] = serde_json::json!("nope");
        let ret = call(&context, "add_to_note", mismatch_args).await;
        assert_refused(&ret);
        assert_eq!(db.get_note(&visible.id).unwrap().unwrap().body, "before");

        // Happy quote append to the visible note.
        let mut happy = base.clone();
        happy["targetNoteId"] = serde_json::json!(visible.id);
        happy["expectedUpdatedAt"] = serde_json::json!(visible.updated_at);
        let ret = call(&context, "add_to_note", happy).await;
        assert_ok(&ret);
        let out = structured(&ret);
        assert_eq!(out["added"], true, "{out}");
        assert_eq!(out["createdNote"], false, "{out}");
        assert!(db
            .get_note(&visible.id)
            .unwrap()
            .unwrap()
            .body
            .contains("> quoted"));

        // Happy new-note creation by title.
        let mut created = base;
        created["newNoteTitle"] = serde_json::json!("Board prep");
        let ret = call(&context, "add_to_note", created).await;
        assert_ok(&ret);
        let out = structured(&ret);
        assert_eq!(out["added"], true, "{out}");
        assert_eq!(out["createdNote"], true, "{out}");
        assert_eq!(out["note"]["title"], "Board prep", "{out}");
    }

    #[tokio::test]
    async fn writes_emit_workspace_changed_notes() {
        let db = new_db();
        let thread = seed_thread(&db, VISIBLE, "t1", "m1");
        let sink = BroadcastEventSink::new();
        let mut receiver = sink.subscribe();
        let events: Option<Arc<dyn AppEventSink>> = Some(Arc::new(sink));
        let context = test_context(
            db.clone(),
            test_settings(McpAccessLevel::ReadOrganize, true),
            events,
        );
        let drain = |receiver: &mut tokio::sync::broadcast::Receiver<RuntimeEvent>| {
            let event = receiver.try_recv().unwrap();
            assert_eq!(event.event, "workspace-data-changed");
            assert_eq!(event.payload, serde_json::json!({ "kind": "notes" }));
        };

        let created = call(
            &context,
            "create_note",
            serde_json::json!({ "title": "Evented", "body": "body" }),
        )
        .await;
        assert_ok(&created);
        drain(&mut receiver);
        let created_note = structured(&created)["note"].clone();
        let note_id = created_note["id"].as_str().unwrap().to_string();
        let updated_at = created_note["updatedAt"].as_str().unwrap().to_string();

        let updated = call(
            &context,
            "update_note",
            serde_json::json!({
                "noteId": note_id, "expectedUpdatedAt": updated_at, "body": "body 2"
            }),
        )
        .await;
        assert_ok(&updated);
        drain(&mut receiver);

        let appended = call(
            &context,
            "append_daily_note",
            serde_json::json!({ "date": "2026-03-04", "text": "day text" }),
        )
        .await;
        assert_ok(&appended);
        drain(&mut receiver);

        let current = db.get_note(&note_id).unwrap().unwrap();
        let added = call(
            &context,
            "add_to_note",
            serde_json::json!({
                "targetNoteId": note_id,
                "expectedUpdatedAt": current.updated_at,
                "threadId": thread, "messageId": "m1",
                "quote": "q", "dateLabel": "Mar 4"
            }),
        )
        .await;
        assert_ok(&added);
        assert_eq!(structured(&added)["added"], true);
        drain(&mut receiver);
    }

    #[tokio::test]
    async fn add_to_note_refusals_do_not_distinguish_missing_trashed_or_excluded() {
        let db = new_db();
        let thread = seed_thread(&db, VISIBLE, "t1", "m1");
        let excluded = db.create_note("Excluded", "secret").unwrap();
        db.set_note_exclude_from_ai(&excluded.id, true).unwrap();
        let trashed = db.create_note("Trashed", "gone").unwrap();
        db.trash_note(&trashed.id).unwrap();
        let context = test_context(db, test_settings(McpAccessLevel::ReadOrganize, true), None);

        let missing = call(
            &context,
            "add_to_note",
            serde_json::json!({
                "targetNoteId": "does-not-exist",
                "threadId": thread, "messageId": "m1",
                "quote": "q", "dateLabel": "Mar 4"
            }),
        )
        .await;
        let missing_with_expected = call(
            &context,
            "add_to_note",
            serde_json::json!({
                "targetNoteId": "does-not-exist",
                "expectedUpdatedAt": "2026-01-01T00:00:00Z",
                "threadId": thread, "messageId": "m1",
                "quote": "q", "dateLabel": "Mar 4"
            }),
        )
        .await;
        let exc = call(
            &context,
            "add_to_note",
            serde_json::json!({
                "targetNoteId": excluded.id,
                "expectedUpdatedAt": excluded.updated_at,
                "threadId": thread, "messageId": "m1",
                "quote": "q", "dateLabel": "Mar 4"
            }),
        )
        .await;
        let tr = call(
            &context,
            "add_to_note",
            serde_json::json!({
                "targetNoteId": trashed.id,
                "expectedUpdatedAt": trashed.updated_at,
                "threadId": thread, "messageId": "m1",
                "quote": "q", "dateLabel": "Mar 4"
            }),
        )
        .await;
        assert_refused(&missing);
        assert_refused(&missing_with_expected);
        assert_refused(&exc);
        assert_refused(&tr);
        assert_eq!(error_text(&missing), "note not found");
        assert_eq!(error_text(&missing_with_expected), "note not found");
        assert_eq!(error_text(&exc), "note not found");
        assert_eq!(error_text(&tr), "note not found");
    }

    #[tokio::test]
    async fn list_notes_paginates_past_five_hundred_rows() {
        let db = new_db();
        for i in 0..505 {
            db.create_note(&format!("Note {i:03}"), "body").unwrap();
        }
        let context = test_context(db, test_settings(McpAccessLevel::ReadOnly, true), None);

        let page = call(
            &context,
            "list_notes",
            serde_json::json!({ "filter": "recent", "limit": 100, "offset": 450 }),
        )
        .await;
        assert_ok(&page);
        let out = structured(&page);
        assert_eq!(out["notes"].as_array().unwrap().len(), 55, "{out}");
        assert_eq!(out["hasMore"], false, "{out}");

        let boundary = call(
            &context,
            "list_notes",
            serde_json::json!({ "filter": "recent", "limit": 100, "offset": 400 }),
        )
        .await;
        assert_ok(&boundary);
        let out = structured(&boundary);
        assert_eq!(out["notes"].as_array().unwrap().len(), 100, "{out}");
        assert_eq!(out["hasMore"], true, "{out}");
    }

    #[tokio::test]
    async fn daily_dates_bounds_whitespace_and_truncation_edge_cases() {
        let db = new_db();
        let big = "x".repeat(policy::MESSAGE_BODY_CHARS + 50);
        db.save_daily_note("2026-04-01", &big).unwrap();
        let context = test_context(
            db.clone(),
            test_settings(McpAccessLevel::ReadOrganize, true),
            None,
        );

        // daily_dates range refusals
        for args in [
            serde_json::json!({ "filter": "daily_dates" }),
            serde_json::json!({ "filter": "daily_dates", "from": "bad", "to": "2026-04-02" }),
            serde_json::json!({ "filter": "daily_dates", "from": "2026-04-05", "to": "2026-04-01" }),
            serde_json::json!({ "filter": "daily_dates", "from": "2025-01-01", "to": "2026-01-03" }),
        ] {
            assert_refused(&call(&context, "list_notes", args).await);
        }

        // get_daily_note truncates at MESSAGE_BODY_CHARS
        let daily = call(
            &context,
            "get_daily_note",
            serde_json::json!({ "date": "2026-04-01" }),
        )
        .await;
        assert_ok(&daily);
        let out = structured(&daily);
        assert_eq!(out["exists"], true);
        assert_eq!(out["note"]["truncated"], true);
        assert_eq!(
            out["note"]["body"].as_str().unwrap().chars().count(),
            policy::MESSAGE_BODY_CHARS
        );

        // whitespace-only append refused
        assert_refused(
            &call(
                &context,
                "append_daily_note",
                serde_json::json!({ "date": "2026-04-02", "text": "   \n\t  " }),
            )
            .await,
        );

        // joined body exceeding MAX_NOTE_BODY_BYTES refused even when text alone fits
        let near_max = "a".repeat(policy::MAX_NOTE_BODY_BYTES - 1);
        assert!(crate::services::notes::joined_daily_body(&near_max, "bb").is_err());
        let fits_exact = "a".repeat(policy::MAX_NOTE_BODY_BYTES - 3);
        assert!(crate::services::notes::joined_daily_body(&fits_exact, "b").is_ok());

        // create_note/update_note title and body bounds
        let over_title = "t".repeat(policy::MAX_NOTE_TITLE_CHARS + 1);
        let over_body = "b".repeat(policy::MAX_NOTE_BODY_BYTES + 1);
        assert_refused(
            &call(
                &context,
                "create_note",
                serde_json::json!({ "title": over_title, "body": "" }),
            )
            .await,
        );
        assert_refused(
            &call(
                &context,
                "create_note",
                serde_json::json!({ "title": "ok", "body": over_body }),
            )
            .await,
        );
    }

    #[test]
    fn db_for_ai_writes_refuse_excluded_notes_atomically() {
        let db = new_db();
        let note = db.create_note("Private", "keep me").unwrap();
        let rev = note.updated_at.clone();
        db.set_note_exclude_from_ai(&note.id, true).unwrap();
        assert!(matches!(
            db.save_note_for_ai(&note.id, Some("Hacked"), None, &rev),
            Err(crate::db::DatabaseError::NotFound("Note"))
        ));
        assert_eq!(db.get_note(&note.id).unwrap().unwrap().title, "Private");

        let daily = db
            .save_daily_note("2026-04-04", "secret day")
            .unwrap()
            .unwrap();
        let daily_rev = daily.updated_at.clone();
        db.set_note_exclude_from_ai(&daily.id, true).unwrap();
        assert!(matches!(
            db.append_daily_note_for_ai("2026-04-04", "append", Some(&daily_rev)),
            Err(crate::db::DatabaseError::NotFound("Note"))
        ));
        assert_eq!(
            db.get_daily_note("2026-04-04").unwrap().unwrap().body,
            "secret day"
        );
    }

    #[test]
    fn create_and_update_note_schemas_warn_against_repeating_title_in_body() {
        let defs: Vec<Tool> = TOOLS.iter().map(|spec| (spec.definition)()).collect();
        for name in ["create_note", "update_note"] {
            let tool = defs
                .iter()
                .find(|t| t.name.as_ref() == name)
                .unwrap_or_else(|| panic!("missing tool definition for {name}"));
            let description = tool.description.as_deref().unwrap_or_default();
            assert!(
                description.contains("separately") && description.contains("body"),
                "{name} description should explain title is shown separately from body: {description}"
            );
            let props = tool
                .input_schema
                .get("properties")
                .and_then(|v| v.as_object())
                .unwrap_or_else(|| panic!("{name} input schema missing properties"));
            let title_desc = props
                .get("title")
                .and_then(|v| v.get("description"))
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            assert!(
                title_desc.contains("separately"),
                "{name} title schema description should mention displayed separately: {title_desc}"
            );
            let body_desc = props
                .get("body")
                .and_then(|v| v.get("description"))
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            assert!(
                body_desc.contains("Do not repeat the title") && body_desc.contains("# "),
                "{name} body schema description should warn against leading # heading: {body_desc}"
            );
        }
    }
}
