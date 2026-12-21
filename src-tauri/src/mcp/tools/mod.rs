//! MCP tool families (`docs/mcp-server-design.md`, "Tools"). One file per
//! family; the host's `list_tools`/`call_tool` go through
//! [`tool_definitions`] and [`dispatch`] so every later stage plugs in the
//! same way.

pub mod calendar;
pub mod drafts;
pub mod mail_read;
pub mod organize;
pub mod send;
pub mod workspace;

use rmcp::model::{CallToolResult, ContentBlock, JsonObject, Tool, ToolAnnotations};
use schemars::generate::SchemaSettings;
use schemars::JsonSchema;
use serde::de::DeserializeOwned;

use crate::db::mcp::McpActivityOutcome;

/// The result of running one tool: the client-visible result plus the
/// identifiers and count the audit row records. Tool code never writes the
/// audit row itself — the host does, after the size bound is enforced, so
/// every outcome lands in one place.
pub struct ToolReturn {
    pub result: CallToolResult,
    pub account_id: Option<String>,
    pub thread_id: Option<String>,
    pub draft_id: Option<String>,
    pub result_count: Option<i64>,
    pub outcome: McpActivityOutcome,
}

impl ToolReturn {
    pub fn result(self) -> CallToolResult {
        self.result
    }

    pub fn audit_outcome(&self) -> McpActivityOutcome {
        self.outcome
    }
}

/// Generates the schema advertised for a tool's input type under the
/// deserialize contract: required fields are those serde requires, while
/// `Option` fields are optional and nullable.
pub(crate) fn input_schema<T: JsonSchema>() -> JsonObject {
    schema_object::<T>(SchemaSettings::draft2020_12().for_deserialize())
}

/// Generates the schema advertised for a tool's output type under the
/// serialize contract: every field the serializer writes, including
/// nullable `Option` fields, is required and present in results.
pub(crate) fn output_schema<T: JsonSchema>() -> JsonObject {
    schema_object::<T>(SchemaSettings::draft2020_12().for_serialize())
}

fn schema_object<T: JsonSchema>(settings: SchemaSettings) -> JsonObject {
    let generator = settings
        .with(|settings| {
            settings.meta_schema = None;
            settings.inline_subschemas = true;
        })
        .into_generator();
    let schema = generator.into_root_schema_for::<T>();
    match serde_json::to_value(schema) {
        Ok(serde_json::Value::Object(object)) => object,
        _ => JsonObject::new(),
    }
}

/// A successful structured result.
pub fn ok<T: serde::Serialize>(
    value: T,
    account_id: Option<&str>,
    thread_id: Option<&str>,
    draft_id: Option<&str>,
    result_count: Option<i64>,
) -> ToolReturn {
    let account_id = account_id.map(str::to_string);
    let thread_id = thread_id.map(str::to_string);
    let draft_id = draft_id.map(str::to_string);
    match serde_json::to_value(value) {
        Ok(structured) => ToolReturn {
            result: CallToolResult::structured(structured),
            account_id,
            thread_id,
            draft_id,
            result_count,
            outcome: McpActivityOutcome::Ok,
        },
        Err(error) => ToolReturn {
            result: CallToolResult::error(vec![ContentBlock::text(format!(
                "response serialization failed: {error}"
            ))]),
            account_id: None,
            thread_id: None,
            draft_id: None,
            result_count: None,
            outcome: McpActivityOutcome::Error,
        },
    }
}

/// A tool-level refusal or failure the caller is meant to read.
pub fn fail(
    message: impl Into<String>,
    outcome: McpActivityOutcome,
    account_id: Option<&str>,
    thread_id: Option<&str>,
    draft_id: Option<&str>,
) -> ToolReturn {
    ToolReturn {
        result: CallToolResult::error(vec![ContentBlock::text(message.into())]),
        account_id: account_id.map(str::to_string),
        thread_id: thread_id.map(str::to_string),
        draft_id: draft_id.map(str::to_string),
        result_count: None,
        outcome,
    }
}

/// Replaces an over-long response with an error. Every tool passes through
/// here; `None` structured content (already an error) passes unchanged.
pub fn enforce_response_size(ret: ToolReturn) -> ToolReturn {
    let bytes = match &ret.result.structured_content {
        Some(value) => serde_json::to_vec(value)
            .map(|bytes| bytes.len())
            .unwrap_or(usize::MAX),
        None => 0,
    };
    if crate::mcp::policy::fits_tool_response(bytes) {
        ret
    } else {
        fail(
            format!(
                "response exceeded the {limit} byte tool-response limit; \
                 narrow the request (smaller limit, later offset, or one thread)",
                limit = crate::mcp::policy::TOOL_RESPONSE_MAX_BYTES,
            ),
            McpActivityOutcome::Error,
            None,
            None,
            None,
        )
    }
}

/// The result when a call waited past the concurrency budget.
pub fn queue_timeout(tool_name: &str) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(format!(
        "{tool_name}: server is busy with concurrent tool calls; try again"
    ))])
}

/// Every tool the server advertises.
pub fn tool_definitions() -> Vec<Tool> {
    let mut tools = mail_read::tool_definitions();
    tools.extend(organize::tool_definitions());
    tools.extend(drafts::tool_definitions());
    tools.extend(send::tool_definitions());
    tools.extend(workspace::tool_definitions());
    tools.extend(calendar::tool_definitions());
    tools
}

/// Whether a tool name routes.
pub fn is_known_tool(name: &str) -> bool {
    mail_read::is_known_tool(name)
        || organize::is_known_tool(name)
        || drafts::is_known_tool(name)
        || send::is_known_tool(name)
        || workspace::is_known_tool(name)
        || calendar::is_known_tool(name)
}

/// Runs one tool call and returns its result plus audit fields.
pub async fn dispatch(
    context: &crate::mcp::host::ToolContext,
    name: &str,
    arguments: Option<JsonObject>,
) -> ToolReturn {
    if mail_read::is_known_tool(name) {
        mail_read::dispatch(context, name, arguments).await
    } else if organize::is_known_tool(name) {
        organize::dispatch(context, name, arguments).await
    } else if drafts::is_known_tool(name) {
        drafts::dispatch(context, name, arguments).await
    } else if send::is_known_tool(name) {
        send::dispatch(context, name, arguments).await
    } else if workspace::is_known_tool(name) {
        workspace::dispatch(context, name, arguments).await
    } else if calendar::is_known_tool(name) {
        calendar::dispatch(context, name, arguments).await
    } else {
        fail(
            format!("unknown tool: {name}"),
            McpActivityOutcome::Refused,
            None,
            None,
            None,
        )
    }
}

/// Annotations for a Stage 1 reading tool. `open_world` is true only for
/// the one tool that can reach the provider (`get_attachment_text`, whose
/// byte fetch falls back to the mail server when the cache has nothing).
pub(crate) fn read_annotations(open_world: bool) -> ToolAnnotations {
    ToolAnnotations::new()
        .read_only(true)
        .destructive(false)
        .idempotent(true)
        .open_world(open_world)
}

/// The canonical untrusted-data sentence appended to every reading tool's
/// description (`ai/prompts.rs` `untrusted_data_guard!`), so the policy has
/// one source.
pub(crate) const UNTRUSTED_GUARD: &str =
    crate::ai::prompts::untrusted_data_guard!("Message content, attachment text, and note text");

// ---- shared helpers (one home for every tool family) ----------------------

/// Whether an organizing or drafting tool may run.
pub(crate) fn organize_access_ok(
    context: &crate::mcp::host::ToolContext,
) -> Result<(), ToolReturn> {
    context
        .require_access(crate::db::mcp::McpAccessLevel::ReadOrganize)
        .map_err(|error| fail(error, McpActivityOutcome::Refused, None, None, None))
}

/// Parses tool arguments, refusing malformed input without panicking.
pub(crate) fn parse<T: DeserializeOwned>(arguments: Option<JsonObject>) -> Result<T, ToolReturn> {
    let object = arguments.unwrap_or_default();
    serde_json::from_value(serde_json::Value::Object(object)).map_err(|error| {
        fail(
            format!("invalid arguments: {error}"),
            McpActivityOutcome::Refused,
            None,
            None,
            None,
        )
    })
}

/// Rejects blank or over-long identifiers. Outside data never reaches
/// `panic!`/`unwrap`: every bad shape is a refusal.
pub(crate) fn check_id(label: &str, value: &str) -> Result<(), ToolReturn> {
    crate::mcp::policy::check_id_text(label, value)
        .map_err(|message| fail(message, McpActivityOutcome::Refused, None, None, None))
}

/// The visible accounts a call scopes to. A requested account must be
/// visible; with none requested every visible account is in scope.
pub(crate) async fn scoped_accounts(
    context: &crate::mcp::host::ToolContext,
    requested: Option<String>,
) -> Result<Vec<String>, ToolReturn> {
    match requested {
        Some(account) => {
            check_id("account_id", &account)?;
            if context.is_account_visible(&account).await {
                Ok(vec![account])
            } else {
                Err(fail(
                    "account not visible",
                    McpActivityOutcome::Refused,
                    Some(&account),
                    None,
                    None,
                ))
            }
        }
        None => Ok(context.visible_account_ids().await),
    }
}

/// Validation-shaped database errors refuse the call; anything else is a
/// genuine failure. The caller keeps the error text.
pub(crate) fn map_db_error(error: crate::AppError) -> (String, McpActivityOutcome) {
    match &error {
        crate::AppError::Database(crate::db::DatabaseError::Validation(_))
        | crate::AppError::Database(crate::db::DatabaseError::Corrupt(_))
        | crate::AppError::Database(crate::db::DatabaseError::NotFound(_)) => {
            (error.to_string(), McpActivityOutcome::Refused)
        }
        _ => (error.to_string(), McpActivityOutcome::Error),
    }
}

/// Refuses a batch whose first hidden or malformed thread would otherwise
/// mutate visible threads while silently skipping hidden ones. On success
/// returns the distinct accounts the batch touches, in first-seen order,
/// so callers reuse this lookup instead of resolving accounts again.
pub(crate) async fn check_threads_visible(
    context: &crate::mcp::host::ToolContext,
    thread_ids: &[String],
) -> Result<Vec<String>, ToolReturn> {
    let mut affected: Vec<String> = Vec::new();
    for thread_id in thread_ids {
        check_id("threadId", thread_id)?;
        let Some((account, _)) = thread_id.split_once(':') else {
            return Err(fail(
                "threadId must be in the form account:provider_thread_id",
                McpActivityOutcome::Refused,
                None,
                Some(thread_id),
                None,
            ));
        };
        if !context.is_account_visible(account).await {
            return Err(fail(
                "thread not found",
                McpActivityOutcome::Refused,
                Some(account),
                Some(thread_id),
                None,
            ));
        }
        if !affected.iter().any(|seen| seen == account) {
            affected.push(account.to_string());
        }
    }
    Ok(affected)
}

/// Which organize tool produced a change, for the mailbox flags the
/// emitted `MailChanged` carries. `Update` covers archive, read, star,
/// and label writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OrganizeKind {
    Update,
    Trash,
    Snooze,
    Unsnooze,
}

/// Pure mapping from the threads one organize tool touched to the events
/// the app refreshes from: one `MailChanged` per distinct account, with
/// the mailbox flags for the tool kind. The account of each thread is
/// resolved by [`check_threads_visible`]; this derives no new query.
pub(crate) fn mail_changed_for(
    accounts: &[String],
    kind: OrganizeKind,
) -> Vec<crate::sync::MailChanged> {
    let (inbox, sent, trash, all_mail, snoozed) = match kind {
        OrganizeKind::Update => (true, false, false, true, false),
        OrganizeKind::Trash => (true, false, true, true, false),
        OrganizeKind::Snooze | OrganizeKind::Unsnooze => (true, false, false, false, true),
    };
    accounts
        .iter()
        .map(|account| {
            crate::sync::MailChanged::mailbox_change(
                account.clone(),
                inbox,
                sent,
                trash,
                all_mail,
                snoozed,
            )
        })
        .collect()
}

/// Emits each change as `unread-counts-changed`, the event the frontend's
/// mailbox refresh listens for. No-op without an app handle (tests).
pub(crate) fn emit_mail_changed(
    app_handle: &Option<tauri::AppHandle>,
    changes: &[crate::sync::MailChanged],
) {
    if let Some(handle) = app_handle {
        use tauri::Emitter;
        for change in changes {
            let _ = handle.emit("unread-counts-changed", change);
        }
    }
}

/// Whether a sending tool may run.
pub(crate) fn send_access_ok(context: &crate::mcp::host::ToolContext) -> Result<(), ToolReturn> {
    context
        .require_access(crate::db::mcp::McpAccessLevel::ReadOrganizeSend)
        .map_err(|error| fail(error, McpActivityOutcome::Refused, None, None, None))
}

/// Which workspace data a write tool changed, for the
/// `workspace-data-changed` event the task and note views refresh from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WorkspaceKind {
    Tasks,
}

impl WorkspaceKind {
    fn as_str(self) -> &'static str {
        match self {
            WorkspaceKind::Tasks => "tasks",
        }
    }
}

/// Pure mapping from the changed workspace to the event payload the
/// frontend listeners match on.
pub(crate) fn workspace_changed_payload(kind: WorkspaceKind) -> serde_json::Value {
    serde_json::json!({ "kind": kind.as_str() })
}

/// Emits `workspace-data-changed`. No-op without an app handle (tests).
pub(crate) fn emit_workspace_changed(app_handle: &Option<tauri::AppHandle>, kind: WorkspaceKind) {
    if let Some(handle) = app_handle {
        use tauri::Emitter;
        let _ = handle.emit("workspace-data-changed", workspace_changed_payload(kind));
    }
}

/// Tauri event carrying a calendar write to the schedule views, so an
/// event an assistant creates appears without switching windows.
pub const CALENDAR_SCHEDULE_CHANGED_EVENT: &str = "calendar-schedule-changed";

/// Emits `calendar-schedule-changed`. No-op without an app handle
/// (tests).
pub(crate) fn emit_calendar_changed(app_handle: &Option<tauri::AppHandle>) {
    if let Some(handle) = app_handle {
        use tauri::Emitter;
        let _ = handle.emit(
            CALENDAR_SCHEDULE_CHANGED_EVENT,
            serde_json::json!({ "kind": "calendar" }),
        );
    }
}

/// Annotations for an organizing tool. `destructive` is true only for
/// `trash_threads`; `idempotent` is true unless a call always creates
/// (draft creation).
pub(crate) fn organize_annotations(destructive: bool, idempotent: bool) -> ToolAnnotations {
    ToolAnnotations::new()
        .read_only(false)
        .destructive(destructive)
        .idempotent(idempotent)
        .open_world(false)
}

#[cfg(test)]
mod tests {
    use super::{
        mail_changed_for, tool_definitions, workspace_changed_payload, OrganizeKind, WorkspaceKind,
    };
    use std::collections::BTreeSet;

    fn required_names(schema: &serde_json::Value) -> BTreeSet<String> {
        schema
            .get("required")
            .and_then(serde_json::Value::as_array)
            .map(|names| {
                names
                    .iter()
                    .map(|name| name.as_str().unwrap().to_string())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn property_names(schema: &serde_json::Value) -> BTreeSet<String> {
        schema
            .get("properties")
            .and_then(serde_json::Value::as_object)
            .map(|properties| properties.keys().cloned().collect())
            .unwrap_or_default()
    }

    fn allows_null(schema: &serde_json::Value) -> bool {
        match schema.get("type") {
            Some(serde_json::Value::String(kind)) => kind == "null",
            Some(serde_json::Value::Array(kinds)) => {
                kinds.iter().any(|kind| kind.as_str() == Some("null"))
            }
            _ => false,
        }
    }

    fn schema_properties(schema: &serde_json::Value) -> Vec<(&str, &serde_json::Value)> {
        schema
            .get("properties")
            .and_then(serde_json::Value::as_object)
            .map(|properties| {
                properties
                    .iter()
                    .map(|(name, property)| (name.as_str(), property))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Under the deserialize contract every optional (nullable) field is
    /// absent from `required`, and every required field refuses null.
    fn check_deserialize_schema(schema: &serde_json::Value) {
        let required = required_names(schema);
        for (name, property) in schema_properties(schema) {
            let nullable = allows_null(property);
            assert_eq!(
                !required.contains(name),
                nullable,
                "{name} requiredness must follow its Option nullability"
            );
            check_deserialize_schema(property);
        }
        if let Some(items) = schema.get("items") {
            check_deserialize_schema(items);
        }
    }

    /// Under the serialize contract every declared field is written, so
    /// all of them are required, and nullable fields are nullable.
    fn check_serialize_schema(schema: &serde_json::Value) {
        let required = required_names(schema);
        let properties = property_names(schema);
        assert_eq!(
            required, properties,
            "serialized output must require every declared field"
        );
        for (_, property) in schema_properties(schema) {
            check_serialize_schema(property);
        }
        if let Some(items) = schema.get("items") {
            check_serialize_schema(items);
        }
    }

    #[test]
    fn registered_tool_schemas_are_derived_with_expected_requiredness() {
        let tools = tool_definitions();
        let expected_inputs: &[(&str, &[&str])] = &[
            ("list_accounts", &[]),
            ("search_threads", &["query"]),
            ("list_threads", &["view"]),
            ("get_thread", &["threadId"]),
            ("get_message", &["threadId", "messageId"]),
            ("get_attachment_text", &["messageId", "attachmentId"]),
            ("list_labels", &[]),
            ("list_splits", &[]),
            ("list_drafts", &[]),
            ("get_draft", &["draftId"]),
            ("update_threads", &["threadIds"]),
            ("trash_threads", &["threadIds"]),
            ("snooze_threads", &["threadIds", "until"]),
            ("unsnooze_threads", &["threadIds"]),
            ("create_draft", &["mode"]),
            ("update_draft", &["draftId", "expectedRevision"]),
            ("discard_draft", &["draftId"]),
            ("list_snippets", &[]),
            ("send_draft", &["draftId", "expectedRevision"]),
            ("get_send_status", &[]),
            ("cancel_send", &[]),
            ("list_tasks", &[]),
            ("create_task", &["title"]),
            ("update_task", &["taskId"]),
            ("list_open_promises", &[]),
            ("get_today", &[]),
            ("search_notes", &["query"]),
            ("get_note", &["noteId"]),
            ("search_contacts", &[]),
            ("list_events", &["timeMin", "timeMax", "timeZone"]),
            ("find_availability", &["rangeStart", "rangeEnd", "timeZone"]),
            ("create_event", &["title", "start", "end"]),
            ("update_event", &["eventId", "title", "start", "end"]),
            ("respond_to_event", &["eventId", "response"]),
        ];
        let names: Vec<&str> = tools.iter().map(|tool| tool.name.as_ref()).collect();
        let expected_names: Vec<&str> = expected_inputs.iter().map(|(name, _)| *name).collect();
        assert_eq!(names, expected_names, "registered tool closure");

        for tool in &tools {
            let input = serde_json::Value::Object((*tool.input_schema).clone());
            assert_eq!(input["type"], "object", "{} input schema", tool.name);
            let output = serde_json::Value::Object(
                (*(tool
                    .output_schema
                    .clone()
                    .unwrap_or_else(|| panic!("{} has no outputSchema", tool.name))))
                .clone(),
            );
            assert_eq!(output["type"], "object", "{} output schema", tool.name);
            let serialized = serde_json::json!([input, output]).to_string();
            assert!(
                !serialized.contains("\"$ref\"") && !serialized.contains("\"$defs\""),
                "{} must advertise self-contained schemas",
                tool.name
            );
            check_deserialize_schema(&input);
            check_serialize_schema(&output);
        }

        let tool = |name: &str| {
            tools
                .iter()
                .find(|tool| tool.name.as_ref() == name)
                .unwrap_or_else(|| panic!("missing tool {name}"))
        };
        for (name, required) in expected_inputs {
            let schema = serde_json::Value::Object((*tool(name).input_schema).clone());
            let expected: BTreeSet<String> = required.iter().map(|name| name.to_string()).collect();
            assert_eq!(required_names(&schema), expected, "{name} required inputs");
        }

        // Nullable request fields stay optional and accept null; required
        // fields stay required under serde's deserialize contract.
        let search: crate::mcp::schema::SearchThreadsIn =
            serde_json::from_value(serde_json::json!({"query": "from:me", "accountId": null}))
                .unwrap();
        assert_eq!(search.query, "from:me");
        assert!(search.account_id.is_none());
        assert!(
            serde_json::from_value::<crate::mcp::schema::SearchThreadsIn>(
                serde_json::json!({"query": "from:me"})
            )
            .is_ok()
        );
        assert!(
            serde_json::from_value::<crate::mcp::schema::SearchThreadsIn>(
                serde_json::json!({"query": null})
            )
            .is_err()
        );
        assert!(
            serde_json::from_value::<crate::mcp::schema::SendDraftIn>(serde_json::json!({
                "draftId": "d",
                "expectedRevision": 1,
                "schedule": null
            }))
            .is_ok()
        );
        assert!(
            serde_json::from_value::<crate::mcp::schema::SendDraftIn>(serde_json::json!({
                "draftId": "d",
                "expectedRevision": 1,
                "schedule": {"localTime": "2026-01-01T09:00", "timeZone": "UTC"}
            }))
            .is_ok()
        );
        assert!(
            serde_json::from_value::<crate::mcp::schema::SendDraftIn>(serde_json::json!({
                "draftId": "d",
                "expectedRevision": 1,
                "schedule": {"localTime": "2026-01-01T09:00"}
            }))
            .is_err()
        );

        // Output schemas mark nullable fields required, matching what
        // serde always serializes.
        let search_output = serde_json::Value::Object(
            (*tool("search_threads").output_schema.clone().unwrap()).clone(),
        );
        assert!(required_names(&search_output).contains("cacheNote"));
        assert!(allows_null(&search_output["properties"]["cacheNote"]));
        let search_out = crate::mcp::schema::SearchThreadsOut {
            threads: Vec::new(),
            has_more: false,
            cache_note: None,
        };
        let value = serde_json::to_value(&search_out).unwrap();
        assert!(value["cacheNote"].is_null());
        check_serialize_schema(&search_output);
    }

    #[test]
    fn mail_changed_flags_follow_the_tool_kind() {
        let accounts = vec!["a@example.com".to_string(), "b@example.com".to_string()];
        let update = mail_changed_for(&accounts, OrganizeKind::Update);
        assert_eq!(update.len(), 2, "one change per distinct account");
        assert!(update
            .iter()
            .all(|c| c.inbox && c.all_mail && !c.trash && !c.snoozed && !c.sent));

        let trash = mail_changed_for(&accounts, OrganizeKind::Trash);
        assert_eq!(trash.len(), 2);
        assert!(trash
            .iter()
            .all(|c| c.inbox && c.trash && c.all_mail && !c.snoozed));

        let snooze = mail_changed_for(&accounts, OrganizeKind::Snooze);
        assert_eq!(snooze.len(), 2);
        assert!(snooze
            .iter()
            .all(|c| c.inbox && c.snoozed && !c.trash && !c.all_mail));

        let unsnooze = mail_changed_for(&accounts, OrganizeKind::Unsnooze);
        assert_eq!(unsnooze.len(), 2);
        assert!(unsnooze.iter().all(|c| c.inbox && c.snoozed));

        assert!(mail_changed_for(&[], OrganizeKind::Update).is_empty());
        assert_eq!(update[0].account_id, "a@example.com");
        assert_eq!(update[1].account_id, "b@example.com");
    }

    #[test]
    fn workspace_payload_names_the_changed_kind() {
        assert_eq!(
            workspace_changed_payload(WorkspaceKind::Tasks),
            serde_json::json!({ "kind": "tasks" })
        );
    }
}
