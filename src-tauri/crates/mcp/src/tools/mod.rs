//! MCP tool families (`docs/mcp-server-design.md`, "Tools"). One file per
//! family; the host's `list_tools`/`call_tool` go through
//! [`tool_definitions`] and [`dispatch`] so every later stage plugs in the
//! same way.

pub mod calendar;
pub mod contacts;
pub mod drafts;
pub mod mail_read;
pub mod meetings;
pub mod notes;
pub mod organize;
pub mod proposals;
pub mod send;
pub mod sync;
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
fn input_schema<T: JsonSchema>() -> JsonObject {
    schema_object::<T>(SchemaSettings::draft2020_12().for_deserialize())
}

/// Generates the schema advertised for a tool's output type under the
/// serialize contract: every field the serializer writes, including
/// nullable `Option` fields, is required and present in results.
fn output_schema<T: JsonSchema>() -> JsonObject {
    schema_object::<T>(SchemaSettings::draft2020_12().for_serialize())
}

fn schema_object<T: JsonSchema>(settings: SchemaSettings) -> JsonObject {
    let generator = settings
        .with(|settings| {
            settings.meta_schema = None;
            settings.inline_subschemas = true;
        })
        .into_generator();
    let mut schema = generator.into_root_schema_for::<T>();
    std::mem::take(schema.ensure_object())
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

/// A tool's handler: runs one call. The boxed future lets a plain
/// function-pointer table hold async handlers.
pub type ToolHandler =
    for<'a> fn(
        &'a crate::mcp::host::ToolContext,
        Option<JsonObject>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ToolReturn> + Send + 'a>>;

/// One registered tool: its advertised name, schema builder, and
/// handler.
pub struct ToolSpec {
    pub name: &'static str,
    pub definition: fn() -> Tool,
    pub handler: ToolHandler,
}

/// One tool family. Families with `requires_calendar` hide entirely
/// while the calendar feature is off.
pub struct ToolFamily {
    pub tools: &'static [ToolSpec],
    pub requires_calendar: bool,
}

/// Every tool family, listed once. Tool definitions, routing, and
/// visibility all derive from this table.
pub const FAMILIES: &[ToolFamily] = &[
    ToolFamily {
        tools: mail_read::TOOLS,
        requires_calendar: false,
    },
    ToolFamily {
        tools: organize::TOOLS,
        requires_calendar: false,
    },
    ToolFamily {
        tools: drafts::TOOLS,
        requires_calendar: false,
    },
    ToolFamily {
        tools: send::TOOLS,
        requires_calendar: false,
    },
    ToolFamily {
        tools: workspace::TOOLS,
        requires_calendar: false,
    },
    ToolFamily {
        tools: calendar::TOOLS,
        requires_calendar: true,
    },
    ToolFamily {
        tools: sync::TOOLS,
        requires_calendar: false,
    },
    ToolFamily {
        tools: notes::TOOLS,
        requires_calendar: false,
    },
    ToolFamily {
        tools: contacts::TOOLS,
        requires_calendar: false,
    },
    ToolFamily {
        tools: meetings::TOOLS,
        requires_calendar: true,
    },
    ToolFamily {
        tools: proposals::TOOLS,
        requires_calendar: false,
    },
];

/// Defines one handler function boxing an async tool implementation
/// behind [`ToolHandler`]. The `no_args` form wraps an implementation
/// that takes no arguments.
#[macro_export]
macro_rules! mcp_handler {
    ($wrapper:ident, $inner:path) => {
        fn $wrapper<'a>(
            context: &'a $crate::mcp::host::ToolContext,
            arguments: Option<::rmcp::model::JsonObject>,
        ) -> ::std::pin::Pin<
            ::std::boxed::Box<
                dyn ::std::future::Future<Output = $crate::mcp::tools::ToolReturn> + Send + 'a,
            >,
        > {
            ::std::boxed::Box::pin(async move { $inner(context, arguments).await })
        }
    };
    ($wrapper:ident, $inner:path, no_args) => {
        fn $wrapper<'a>(
            context: &'a $crate::mcp::host::ToolContext,
            _arguments: Option<::rmcp::model::JsonObject>,
        ) -> ::std::pin::Pin<
            ::std::boxed::Box<
                dyn ::std::future::Future<Output = $crate::mcp::tools::ToolReturn> + Send + 'a,
            >,
        > {
            ::std::boxed::Box::pin(async move { $inner(context).await })
        }
    };
}

/// One [`ToolSpec`] entry for a family's `TOOLS` table.
#[macro_export]
macro_rules! mcp_tool_spec {
    ($name:literal, $definition:path, $handler:path) => {
        $crate::mcp::tools::ToolSpec {
            name: $name,
            definition: $definition,
            handler: $handler,
        }
    };
}

/// Every tool the server advertises.
pub fn tool_definitions() -> Vec<Tool> {
    FAMILIES
        .iter()
        .flat_map(|family| family.tools.iter().map(|spec| (spec.definition)()))
        .collect()
}

/// The registered spec for a tool name, if it routes.
pub fn find_tool(name: &str) -> Option<&'static ToolSpec> {
    FAMILIES
        .iter()
        .flat_map(|family| family.tools)
        .find(|spec| spec.name == name)
}

/// Whether a tool name routes.
pub fn is_known_tool(name: &str) -> bool {
    find_tool(name).is_some()
}

/// Runs one tool call and returns its result plus audit fields.
pub async fn dispatch(
    context: &crate::mcp::host::ToolContext,
    name: &str,
    arguments: Option<JsonObject>,
) -> ToolReturn {
    match find_tool(name) {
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

/// Annotations for a Stage 1 reading tool. `open_world` is true only for
/// the one tool that can reach the provider (`get_attachment_text`, whose
/// byte fetch falls back to the mail server when the cache has nothing).
pub fn read_annotations(open_world: bool) -> ToolAnnotations {
    ToolAnnotations::new()
        .read_only(true)
        .destructive(false)
        .idempotent(true)
        .open_world(open_world)
}

/// The canonical untrusted-data sentence appended to every reading tool's
/// description (`ai/prompts.rs` `untrusted_data_guard!`), so the policy has
/// one source.
pub const UNTRUSTED_GUARD: &str =
    crate::ai::prompts::untrusted_data_guard!("Message content, attachment text, and note text");

// ---- shared helpers (one home for every tool family) ----------------------

/// Whether a reading tool may run.
pub fn read_access_ok(context: &crate::mcp::host::ToolContext) -> Result<(), ToolReturn> {
    context
        .require_access(crate::db::mcp::McpAccessLevel::ReadOnly)
        .map_err(|error| fail(error, McpActivityOutcome::Refused, None, None, None))
}

/// Whether a calendar-dependent tool may run.
pub fn calendar_tool_enabled(context: &crate::mcp::host::ToolContext) -> Result<(), ToolReturn> {
    if context.settings_snapshot().calendar_enabled {
        Ok(())
    } else {
        Err(fail(
            "calendar is turned off in Settings → Connected Assistants",
            McpActivityOutcome::Refused,
            None,
            None,
            None,
        ))
    }
}

/// Whether an organizing or drafting tool may run.
pub fn organize_access_ok(context: &crate::mcp::host::ToolContext) -> Result<(), ToolReturn> {
    context
        .require_access(crate::db::mcp::McpAccessLevel::ReadOrganize)
        .map_err(|error| fail(error, McpActivityOutcome::Refused, None, None, None))
}

/// Parses tool arguments, refusing malformed input without panicking.
pub fn parse<T: DeserializeOwned>(arguments: Option<JsonObject>) -> Result<T, ToolReturn> {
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
pub fn check_id(label: &str, value: &str) -> Result<(), ToolReturn> {
    crate::mcp::policy::check_id_text(label, value)
        .map_err(|message| fail(message, McpActivityOutcome::Refused, None, None, None))
}

/// The visible accounts a call scopes to. A requested account must be
/// visible; with none requested every visible account is in scope.
pub async fn scoped_accounts(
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

/// Validation-shaped, conflict, corrupt, and not-found database errors refuse
/// the call; anything else is a genuine failure. The caller keeps the error text.
pub fn map_db_error(error: crate::AppError) -> (String, McpActivityOutcome) {
    match &error {
        crate::AppError::Database(crate::db::DatabaseError::Validation(_))
        | crate::AppError::Database(crate::db::DatabaseError::Conflict(_))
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
pub async fn check_threads_visible(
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
pub enum OrganizeKind {
    Update,
    Trash,
    Snooze,
    Unsnooze,
}

/// Pure mapping from the threads one organize tool touched to the events
/// the app refreshes from: one `MailChanged` per distinct account, with
/// the mailbox flags for the tool kind. The account of each thread is
/// resolved by [`check_threads_visible`]; this derives no new query.
pub fn mail_changed_for(accounts: &[String], kind: OrganizeKind) -> Vec<crate::sync::MailChanged> {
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
/// mailbox refresh listens for. No-op without an event sink (tests).
pub fn emit_mail_changed(
    events: &Option<std::sync::Arc<dyn crate::runtime_events::AppEventSink>>,
    changes: &[crate::sync::MailChanged],
) {
    for change in changes {
        crate::runtime_events::emit_event_opt(events, "unread-counts-changed", change);
    }
}

/// Whether a sending tool may run.
pub fn send_access_ok(context: &crate::mcp::host::ToolContext) -> Result<(), ToolReturn> {
    context
        .require_access(crate::db::mcp::McpAccessLevel::ReadOrganizeSend)
        .map_err(|error| fail(error, McpActivityOutcome::Refused, None, None, None))
}

/// Which workspace data a write tool changed, for the
/// `workspace-data-changed` event the task and note views refresh from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkspaceKind {
    Tasks,
    Notes,
}

impl WorkspaceKind {
    fn as_str(self) -> &'static str {
        match self {
            WorkspaceKind::Tasks => "tasks",
            WorkspaceKind::Notes => "notes",
        }
    }
}

/// Pure mapping from the changed workspace to the event payload the
/// frontend listeners match on.
pub fn workspace_changed_payload(kind: WorkspaceKind) -> serde_json::Value {
    serde_json::json!({ "kind": kind.as_str() })
}

/// Emits `workspace-data-changed`. No-op without an event sink (tests).
pub fn emit_workspace_changed(
    events: &Option<std::sync::Arc<dyn crate::runtime_events::AppEventSink>>,
    kind: WorkspaceKind,
) {
    crate::runtime_events::emit_event_opt(
        events,
        "workspace-data-changed",
        &workspace_changed_payload(kind),
    );
}

/// Tauri event carrying a calendar write to the schedule views, so an
/// event an assistant creates appears without switching windows.
pub const CALENDAR_SCHEDULE_CHANGED_EVENT: &str = "calendar-schedule-changed";

/// Emits `calendar-schedule-changed`. No-op without an event sink
/// (tests).
pub fn emit_calendar_changed(
    events: &Option<std::sync::Arc<dyn crate::runtime_events::AppEventSink>>,
) {
    crate::runtime_events::emit_event_opt(
        events,
        CALENDAR_SCHEDULE_CHANGED_EVENT,
        &serde_json::json!({ "kind": "calendar" }),
    );
}

/// Annotations for an organizing tool. `destructive` is true only for
/// `trash_threads`; `idempotent` is true unless a call always creates
/// (draft creation).
pub fn organize_annotations(destructive: bool, idempotent: bool) -> ToolAnnotations {
    ToolAnnotations::new()
        .read_only(false)
        .destructive(destructive)
        .idempotent(idempotent)
        .open_world(false)
}

#[cfg(test)]
mod tests {
    use super::{
        find_tool, is_known_tool, mail_changed_for, tool_definitions, workspace_changed_payload,
        OrganizeKind, WorkspaceKind, FAMILIES,
    };
    use serde_json::{json, Value};

    #[test]
    fn registry_names_are_unique_and_match_advertised_and_routing_names() {
        let mut seen = std::collections::HashSet::new();
        let mut advertised = Vec::new();
        for spec in FAMILIES.iter().flat_map(|family| family.tools) {
            assert!(seen.insert(spec.name), "duplicate tool name {}", spec.name);
            assert_eq!(
                (spec.definition)().name,
                spec.name,
                "definition must advertise its registered name"
            );
            assert_eq!(
                find_tool(spec.name).map(|found| found.name),
                Some(spec.name)
            );
            assert!(is_known_tool(spec.name));
            advertised.push(spec.name);
        }
        let defined_tools = tool_definitions();
        let defined: Vec<&str> = defined_tools
            .iter()
            .map(|tool| tool.name.as_ref())
            .collect();
        assert_eq!(defined, advertised);
        assert!(!is_known_tool("not_a_tool"));
        assert!(find_tool("not_a_tool").is_none());
    }

    #[test]
    fn every_registered_tool_advertises_self_contained_object_schemas() {
        for tool in tool_definitions() {
            let output = tool.output_schema.as_ref().expect("tool has output schema");
            for schema in [&tool.input_schema, output] {
                assert_eq!(schema["type"], "object", "{}", tool.name);
                let serialized = serde_json::to_string(schema).unwrap();
                assert!(
                    !serialized.contains("\"$ref\"") && !serialized.contains("\"$defs\""),
                    "{} must advertise self-contained schemas",
                    tool.name
                );
            }
        }
    }

    #[test]
    fn search_schema_distinguishes_optional_inputs_from_nullable_outputs() {
        use crate::mcp::schema::{SearchThreadsIn, SearchThreadsOut};

        let tool = tool_definitions()
            .into_iter()
            .find(|tool| tool.name == "search_threads")
            .unwrap();
        let input = tool.input_schema;
        assert_eq!(input["required"], json!(["query"]));
        assert_eq!(
            input["properties"]["accountId"]["type"],
            json!(["string", "null"])
        );
        let args: SearchThreadsIn = serde_json::from_value(json!({
            "query": "from:me",
            "accountId": null,
        }))
        .unwrap();
        assert!(args.account_id.is_none());

        let output = tool.output_schema.unwrap();
        assert!(output["required"]
            .as_array()
            .unwrap()
            .contains(&json!("cacheNote")));
        assert_eq!(
            output["properties"]["cacheNote"]["type"],
            json!(["string", "null"])
        );
        let result = serde_json::to_value(SearchThreadsOut {
            threads: Vec::new(),
            has_more: false,
            cache_note: None,
            server_search: None,
        })
        .unwrap();
        assert_eq!(result.get("cacheNote"), Some(&Value::Null));
    }

    #[test]
    fn advertised_schemas_constrain_mode_and_response_to_their_enums() {
        let tools = tool_definitions();
        let find = |name: &str| {
            tools
                .iter()
                .find(|tool| tool.name == name)
                .unwrap_or_else(|| panic!("{name} advertised"))
        };
        let modes = json!(["new", "reply", "replyAll", "forward"]);

        let create_input = find("create_draft").input_schema.clone();
        assert_eq!(
            create_input["properties"]["mode"]["enum"], modes,
            "create_draft input mode"
        );

        let list_output = find("list_drafts").output_schema.clone().unwrap();
        assert_eq!(
            list_output["properties"]["drafts"]["items"]["properties"]["mode"]["enum"], modes,
            "list_drafts output mode"
        );

        for name in ["get_draft", "create_draft"] {
            let output = find(name).output_schema.clone().unwrap();
            assert_eq!(
                output["properties"]["draft"]["properties"]["mode"]["enum"], modes,
                "{name} output mode"
            );
        }

        let respond_input = find("respond_to_event").input_schema.clone();
        assert_eq!(
            respond_input["properties"]["response"]["enum"],
            json!(["accepted", "declined", "tentative"]),
            "respond_to_event input response"
        );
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
        assert_eq!(
            workspace_changed_payload(WorkspaceKind::Notes),
            serde_json::json!({ "kind": "notes" })
        );
    }

    #[test]
    fn map_db_error_classifies_refusals_and_failures_by_variant() {
        use super::map_db_error;
        use crate::db::mcp::McpActivityOutcome;
        use crate::db::DatabaseError;
        use crate::AppError;

        for refusal in [
            AppError::Database(DatabaseError::Conflict("changed".into())),
            AppError::Database(DatabaseError::NotFound("Draft")),
            AppError::Database(DatabaseError::Validation("bad".into())),
            AppError::Database(DatabaseError::Corrupt("corrupt".into())),
        ] {
            let expected = refusal.to_string();
            assert_eq!(
                map_db_error(refusal),
                (expected, McpActivityOutcome::Refused)
            );
        }

        for failure in [
            AppError::Database(DatabaseError::Sqlite(rusqlite::Error::InvalidQuery)),
            AppError::message("network down"),
            AppError::Provider(crate::provider::ProviderError::InvalidCursor),
        ] {
            let expected = failure.to_string();
            assert_eq!(map_db_error(failure), (expected, McpActivityOutcome::Error));
        }
    }
}
