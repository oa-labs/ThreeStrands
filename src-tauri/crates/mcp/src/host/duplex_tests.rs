use super::*;
use crate::db::mcp::{McpAccessLevel, McpActivityOutcome, McpClientDecision, McpSettings};
use crate::mcp::approval::{ApprovalDecision, ApprovalKind, ApprovalRegistry};
use crate::mime::NormalizedMessage;
use crate::models::MessageAttachment;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use rmcp::{
    model::{CallToolRequestParams, CallToolResult, ContentBlock, ListToolsResult},
    service::{RoleClient, RoleServer, RunningService},
    ServiceExt,
};
use std::collections::BTreeSet;
use std::sync::Arc;

const VISIBLE: &str = "you@example.com";
const HIDDEN: &str = "hidden@example.com";
const CALENDAR_OWNER: &str = "cal@example.com";

fn mail_message(id: &str, thread_id: &str, date: &str, body: &str) -> NormalizedMessage {
    crate::db::test_support::message(id, thread_id, date, body)
}

fn seed_thread(
    database: &crate::db::Database,
    account: &str,
    provider: &str,
    messages: Vec<NormalizedMessage>,
) -> String {
    database.adopt_account(account).unwrap();
    database.upsert_thread(account, &messages).unwrap();
    format!("{account}:{provider}")
}

struct Fixture {
    database: Arc<crate::db::Database>,
    context: ToolContext,
}

/// The reading-tools fixture: a session the user already approved,
/// as in production after Allow for this live connection. Approval
/// is per session now, so no stored name decision is involved.
fn fixture(visible: Option<BTreeSet<String>>, access: McpAccessLevel) -> Fixture {
    let fixture = fixture_with_approvals(
        visible,
        access,
        Arc::new(crate::mcp::approval::ApprovalRegistry::new()),
    );
    fixture
        .context
        .approvals
        .mark_session_approved(&fixture.context.session_id);
    fixture
}

fn fixture_with_approvals(
    visible: Option<BTreeSet<String>>,
    access: McpAccessLevel,
    approvals: Arc<crate::mcp::approval::ApprovalRegistry>,
) -> Fixture {
    let database = Arc::new(crate::db::Database::open_memory());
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
    let settings = McpSettings {
        enabled: true,
        access_level: access,
        visible_accounts: visible,
        ..Default::default()
    };
    let context = ToolContext {
        database: database.clone(),
        correspondence,
        auth_config: crate::auth::AuthConfig::default(),
        recording: None,
        events: None,
        replicated_sync: None,
        settings: Arc::new(RwLock::new(settings)),
        client_name: Arc::new(RwLock::new("DuplexTest".to_string())),
        client_version: Arc::new(RwLock::new("test".to_string())),
        session_id: "duplex-session".to_string(),
        approvals,
        tool_call_permits: Arc::new(tokio::sync::Semaphore::new(
            crate::mcp::policy::MAX_CONCURRENT_TOOL_CALLS,
        )),
        session_auth: Arc::new(RwLock::new(SessionAuth::Interactive)),
    };
    Fixture { database, context }
}

/// Starts a `list_accounts` call that stays in flight so the test can
/// decide the pending approval while it waits.
fn spawn_list_accounts(
    client: &RunningService<RoleClient, ()>,
) -> tokio::task::JoinHandle<CallToolResult> {
    let peer = client.peer().clone();
    tokio::spawn(async move {
        peer.call_tool(
            CallToolRequestParams::new("list_accounts").with_arguments(serde_json::Map::new()),
        )
        .await
        .unwrap()
    })
}

async fn wait_for_pending(
    registry: &ApprovalRegistry,
    count: usize,
) -> Vec<crate::mcp::approval::ApprovalRequest> {
    for _ in 0..200 {
        let pending = registry.pending();
        if pending.len() >= count {
            return pending;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("approval was not requested within the wait");
}

async fn duplex(
    context: ToolContext,
) -> (
    tokio::task::JoinHandle<
        Result<RunningService<RoleServer, McpPingServer>, rmcp::service::ServerInitializeError>,
    >,
    RunningService<RoleClient, ()>,
) {
    let (server_io, client_io) = tokio::io::duplex(64 * 1024);
    let server_handle =
        tokio::spawn(async move { McpPingServer { context }.serve(server_io).await });
    let client = ().serve(client_io).await.unwrap();
    (server_handle, client)
}

async fn call_json(
    client: &RunningService<RoleClient, ()>,
    name: &'static str,
    args: serde_json::Value,
) -> CallToolResult {
    let object = match args {
        serde_json::Value::Object(map) => map,
        serde_json::Value::Null => serde_json::Map::new(),
        other => panic!("args must be an object, got {other}"),
    };
    let result = client
        .peer()
        .call_tool(CallToolRequestParams::new(name).with_arguments(object))
        .await
        .unwrap();
    // Every successful structured result in these tests is checked
    // against the tool's advertised outputSchema, so the hand-written
    // schemas cannot drift from what the tools return.
    if result.is_error != Some(true) {
        if let Some(value) = result.structured_content.as_ref() {
            let schema = output_schema_for(client, name).await;
            validate_against_schema(&schema, value);
        }
    }
    result
}

fn structured<T: serde::de::DeserializeOwned>(result: &CallToolResult) -> T {
    let value = result
        .structured_content
        .clone()
        .unwrap_or_else(|| panic!("expected structuredContent, got {result:?}"));
    serde_json::from_value(value).unwrap()
}

fn text_of(result: &CallToolResult) -> String {
    result
        .content
        .iter()
        .next()
        .map(|block| match block {
            ContentBlock::Text(text) => text.text.clone(),
            other => format!("{other:?}"),
        })
        .unwrap_or_default()
}

fn assert_ok(result: &CallToolResult) {
    assert_ne!(
        result.is_error,
        Some(true),
        "expected ok, got: {}",
        text_of(result)
    );
}

async fn shutdown(
    client: RunningService<RoleClient, ()>,
    handle: tokio::task::JoinHandle<
        Result<RunningService<RoleServer, McpPingServer>, rmcp::service::ServerInitializeError>,
    >,
) {
    let _ = client.cancel().await;
    let _ = tokio::time::timeout(std::time::Duration::from_secs(5), handle).await;
}

/// Validates a result's `structuredContent` against the tool's
/// advertised `outputSchema`. MCP output uses inline object, array,
/// scalar, and nullable schemas.
fn validate_against_schema(schema: &serde_json::Value, value: &serde_json::Value) {
    let object = schema
        .as_object()
        .unwrap_or_else(|| panic!("schema is not an object: {schema}"));
    let kind = match object.get("type") {
        Some(serde_json::Value::Array(types)) => {
            if value.is_null() {
                assert!(
                    types.iter().any(|kind| kind.as_str() == Some("null")),
                    "null not allowed by {types:?}"
                );
                return;
            }
            types
                .iter()
                .map(|kind| kind.as_str().unwrap_or(""))
                .find(|kind| *kind != "null")
                .expect("nullable union with no non-null branch")
        }
        Some(serde_json::Value::String(kind)) => kind.as_str(),
        _ => "object",
    };
    match kind {
        "object" => {
            let record = value
                .as_object()
                .unwrap_or_else(|| panic!("expected object, got: {value}"));
            if let Some(required) = object
                .get("required")
                .and_then(|required| required.as_array())
            {
                for name in required {
                    let name = name.as_str().unwrap();
                    assert!(
                        record.contains_key(name),
                        "missing required {name} in {value}"
                    );
                }
            }
            if let Some(properties) = object
                .get("properties")
                .and_then(|properties| properties.as_object())
            {
                for (name, property) in properties {
                    if let Some(field) = record.get(name) {
                        validate_against_schema(property, field);
                    }
                }
                // A field the schema doesn't declare means the schema
                // fell behind the output type.
                for name in record.keys() {
                    assert!(
                        properties.contains_key(name),
                        "{name} is returned but missing from the schema"
                    );
                }
            } else if let Some(entry) = object
                .get("additionalProperties")
                .filter(|entry| entry.is_object())
            {
                for field in record.values() {
                    validate_against_schema(entry, field);
                }
            }
        }
        "array" => {
            let items = value
                .as_array()
                .unwrap_or_else(|| panic!("expected array, got: {value}"));
            if let Some(item_schema) = object.get("items") {
                for item in items {
                    validate_against_schema(item_schema, item);
                }
            }
        }
        "string" => assert!(value.is_string(), "expected string, got: {value}"),
        "integer" => assert!(
            value.is_i64() || value.is_u64(),
            "expected integer, got: {value}"
        ),
        "boolean" => assert!(value.is_boolean(), "expected boolean, got: {value}"),
        "null" => assert!(value.is_null(), "expected null, got: {value}"),
        other => panic!("unsupported schema type {other}"),
    }
}

async fn output_schema_for(
    client: &RunningService<RoleClient, ()>,
    tool: &str,
) -> serde_json::Value {
    let listed: ListToolsResult = client.peer().list_tools(None).await.unwrap();
    let found = listed
        .tools
        .into_iter()
        .find(|entry| entry.name.as_ref() == tool)
        .unwrap_or_else(|| panic!("tool {tool} not listed"));
    let schema = found
        .output_schema
        .unwrap_or_else(|| panic!("tool {tool} has no outputSchema"));
    serde_json::to_value(&*schema).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn tools_list_advertises_reading_stage_two_and_stage_three_tools() {
    let fixture = fixture(None, McpAccessLevel::ReadOrganize);
    let (handle, client) = duplex(fixture.context.clone()).await;
    let listed: ListToolsResult = client.peer().list_tools(None).await.unwrap();
    let tools = listed.tools;
    let names: Vec<&str> = tools.iter().map(|tool| tool.name.as_ref()).collect();
    assert_eq!(
        names,
        [
            "list_accounts",
            "search_threads",
            "list_threads",
            "get_thread",
            "get_message",
            "get_attachment_text",
            "list_labels",
            "list_splits",
            "list_drafts",
            "get_draft",
            "update_threads",
            "trash_threads",
            "snooze_threads",
            "unsnooze_threads",
            "create_draft",
            "update_draft",
            "discard_draft",
            "list_snippets",
            "send_draft",
            "get_send_status",
            "cancel_send",
            "list_tasks",
            "create_task",
            "update_task",
            "list_open_promises",
            "get_today",
            "search_notes",
            "get_note",
            "search_contacts",
            "list_events",
            "find_availability",
            "create_event",
            "update_event",
            "respond_to_event",
            "sync_status",
            "sync_now",
            "flush_mutations",
            "list_notes",
            "get_daily_note",
            "create_note",
            "update_note",
            "append_daily_note",
            "add_to_note",
            "get_contact_timeline",
            "list_keep_in_touch",
            "get_sender_history",
            "get_message_trust",
            "list_recordings",
            "get_recording_transcript",
            "get_meeting_context",
            "save_meeting_follow_through",
            "list_proposals",
            "get_proposal",
            "cancel_proposal",
            "list_inbox_assistants",
        ]
    );
    let read_only_names = [
        "list_accounts",
        "search_threads",
        "list_threads",
        "get_thread",
        "get_message",
        "get_attachment_text",
        "list_labels",
        "list_splits",
        "list_drafts",
        "get_draft",
        "list_snippets",
        "get_send_status",
        "list_tasks",
        "list_open_promises",
        "get_today",
        "search_notes",
        "get_note",
        "search_contacts",
        "list_events",
        "find_availability",
        "sync_status",
        "list_notes",
        "get_daily_note",
        "get_contact_timeline",
        "list_keep_in_touch",
        "get_sender_history",
        "get_message_trust",
        "list_recordings",
        "get_recording_transcript",
        "get_meeting_context",
        "list_proposals",
        "get_proposal",
        "list_inbox_assistants",
    ];
    for tool in &tools {
        assert!(
            tool.output_schema.is_some(),
            "{} needs outputSchema",
            tool.name
        );
        assert!(
            tool.input_schema.get("type").is_some(),
            "{} needs inputSchema",
            tool.name
        );
        assert_eq!(
            tool.annotations
                .as_ref()
                .and_then(|annotations| annotations.read_only_hint),
            Some(read_only_names.contains(&tool.name.as_ref())),
            "{} read-only hint",
            tool.name
        );
    }
    // send_draft joins trash_threads as destructive.
    let trash = tools
        .iter()
        .find(|tool| tool.name.as_ref() == "trash_threads")
        .unwrap();
    assert_eq!(
        trash.annotations.as_ref().and_then(|a| a.destructive_hint),
        Some(true),
        "trash_threads must be destructive"
    );
    let update = tools
        .iter()
        .find(|tool| tool.name.as_ref() == "update_threads")
        .unwrap();
    assert_eq!(
        update.annotations.as_ref().and_then(|a| a.destructive_hint),
        Some(false),
        "update_threads must not be destructive"
    );
    // Event tools are destructive; find_availability is the
    // open-world reader (it reaches Google freebusy).
    for event_tool in ["create_event", "update_event", "respond_to_event"] {
        let tool = tools
            .iter()
            .find(|tool| tool.name.as_ref() == event_tool)
            .unwrap();
        assert_eq!(
            tool.annotations.as_ref().and_then(|a| a.destructive_hint),
            Some(true),
            "{event_tool} must be destructive"
        );
    }
    let availability = tools
        .iter()
        .find(|tool| tool.name.as_ref() == "find_availability")
        .unwrap();
    assert_eq!(
        availability
            .annotations
            .as_ref()
            .and_then(|a| a.open_world_hint),
        Some(true),
        "find_availability reaches the provider"
    );
    shutdown(client, handle).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn list_accounts_and_lists_respect_hidden_accounts() {
    let mut visible = BTreeSet::new();
    visible.insert(VISIBLE.to_string());
    let fixture = fixture(Some(visible), McpAccessLevel::ReadOrganize);
    let visible_thread = seed_thread(
        &fixture.database,
        VISIBLE,
        "visible-1",
        vec![mail_message(
            "vm1",
            "visible-1",
            "2026-03-05T14:15:00Z",
            "visible unique body alpha",
        )],
    );
    let hidden_thread = seed_thread(
        &fixture.database,
        HIDDEN,
        "hidden-1",
        vec![mail_message(
            "hm1",
            "hidden-1",
            "2026-03-05T14:15:00Z",
            "hidden unique body beta",
        )],
    );
    let (handle, client) = duplex(fixture.context.clone()).await;

    let accounts: crate::mcp::schema::ListAccountsOut =
        structured(&call_json(&client, "list_accounts", serde_json::json!({})).await);
    let emails: Vec<&str> = accounts
        .accounts
        .iter()
        .map(|account| account.email.as_str())
        .collect();
    assert!(
        emails.contains(&VISIBLE),
        "visible account listed: {emails:?}"
    );
    assert!(
        !emails.contains(&HIDDEN),
        "hidden account must not be listed: {emails:?}"
    );

    let searched: crate::mcp::schema::SearchThreadsOut = structured(
        &call_json(
            &client,
            "search_threads",
            serde_json::json!({"query": "unique"}),
        )
        .await,
    );
    assert!(searched
        .threads
        .iter()
        .any(|thread| thread.id == visible_thread));
    assert!(searched
        .threads
        .iter()
        .all(|thread| thread.account_id == VISIBLE));

    let listed: crate::mcp::schema::ListThreadsOut = structured(
        &call_json(
            &client,
            "list_threads",
            serde_json::json!({"view": "inbox"}),
        )
        .await,
    );
    assert!(listed
        .threads
        .iter()
        .all(|thread| thread.account_id == VISIBLE));

    // Direct id on the hidden account is refused.
    let denied = call_json(
        &client,
        "get_thread",
        serde_json::json!({"threadId": hidden_thread}),
    )
    .await;
    assert_eq!(
        denied.is_error,
        Some(true),
        "hidden thread must be refused: {:?}",
        text_of(&denied)
    );

    shutdown(client, handle).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn audit_rows_have_no_subject_or_body_text() {
    let fixture = fixture(None, McpAccessLevel::ReadOrganize);
    let distinctive = "ZXQ-DISTINCTIVE-SECRET-99";
    let thread = seed_thread(
        &fixture.database,
        VISIBLE,
        "audit-1",
        vec![mail_message(
            "am1",
            "audit-1",
            "2026-03-05T14:15:00Z",
            &format!("body text with {distinctive} inside"),
        )],
    );
    let (handle, client) = duplex(fixture.context.clone()).await;
    let result = call_json(
        &client,
        "get_thread",
        serde_json::json!({"threadId": thread}),
    )
    .await;
    assert_ok(&result);
    shutdown(client, handle).await;
    let rows = fixture.database.mcp_activity(20).unwrap();
    assert!(!rows.is_empty(), "a tool call must write an audit row");
    assert!(rows
        .iter()
        .any(|row| row.tool_name == "get_thread" && row.outcome == McpActivityOutcome::Ok));
    for row in &rows {
        let serialized = serde_json::to_string(row).unwrap();
        assert!(
            !serialized.contains(distinctive),
            "audit must carry no body text: {serialized}"
        );
        assert!(
            !serialized.contains("body text with"),
            "audit must carry no body text: {serialized}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn get_thread_window_truncation_and_folding() {
    let fixture = fixture(None, McpAccessLevel::ReadOrganize);
    // 25 messages: the newest-20 window + 5 older headers.
    let mut messages = Vec::new();
    for index in 0..25 {
        messages.push(mail_message(
            &format!("m{index}"),
            "long",
            &format!("2026-03-{:02}T14:15:00Z", 1 + index),
            &format!("body number {index}"),
        ));
    }
    let thread = seed_thread(&fixture.database, VISIBLE, "long", messages);
    // A thread whose second message quotes the first.
    let quoted_body = [
        "line one of the shared passage",
        "line two of the shared passage",
        "line three of the shared passage",
        "line four of the shared passage",
        "line five of the shared passage",
        "line six of the shared passage",
    ]
    .join("\n");
    let reply_body = format!(
            "Thanks for the detailed note, this answers it.\n\nOn Mon, Mar 9, 2026, Sender wrote:\n{quoted_body}"
        );
    let quoted_thread = seed_thread(
        &fixture.database,
        VISIBLE,
        "quoted",
        vec![
            mail_message("q1", "quoted", "2026-03-09T14:15:00Z", &quoted_body),
            mail_message("q2", "quoted", "2026-03-10T14:15:00Z", &reply_body),
        ],
    );
    // A thread with an over-long body.
    let long_body = "x".repeat(20_001);
    let long_thread = seed_thread(
        &fixture.database,
        VISIBLE,
        "long-body",
        vec![mail_message(
            "lb1",
            "long-body",
            "2026-03-09T14:15:00Z",
            &long_body,
        )],
    );

    let (handle, client) = duplex(fixture.context.clone()).await;

    let window: crate::mcp::schema::GetThreadOut = structured(
        &call_json(
            &client,
            "get_thread",
            serde_json::json!({"threadId": thread}),
        )
        .await,
    );
    assert_eq!(window.total_messages, 25);
    assert_eq!(window.messages.len(), 20, "newest 20 come back in full");
    assert_eq!(
        window.older_headers.len(),
        5,
        "older messages come back as headers"
    );
    assert!(window.has_more);
    assert_eq!(
        window.messages[0].id,
        "m24",
        "newest first: {:?}",
        window.messages.iter().map(|m| &m.id).collect::<Vec<_>>()
    );

    let small: crate::mcp::schema::GetThreadOut = structured(
        &call_json(
            &client,
            "get_thread",
            serde_json::json!({"threadId": thread, "limit": 5}),
        )
        .await,
    );
    assert_eq!(small.messages.len(), 5);
    assert_eq!(small.older_headers.len(), 20);

    // Above the window bound, the limit clamps to 20.
    let clamped: crate::mcp::schema::GetThreadOut = structured(
        &call_json(
            &client,
            "get_thread",
            serde_json::json!({"threadId": thread, "limit": 25}),
        )
        .await,
    );
    assert_eq!(
        clamped.messages.len(),
        20,
        "limit clamps to THREAD_MESSAGES_LIMIT"
    );

    let quoted: crate::mcp::schema::GetThreadOut = structured(
        &call_json(
            &client,
            "get_thread",
            serde_json::json!({"threadId": quoted_thread}),
        )
        .await,
    );
    let reply = quoted
        .messages
        .iter()
        .find(|message| message.id == "q2")
        .unwrap();
    assert!(
        reply.quoted_folded,
        "quoted history must fold: {:?}",
        reply.body_text
    );
    assert!(
        !reply.body_text.contains("line six"),
        "folded quote is gone: {}",
        reply.body_text
    );

    let long: crate::mcp::schema::GetThreadOut = structured(
        &call_json(
            &client,
            "get_thread",
            serde_json::json!({"threadId": long_thread}),
        )
        .await,
    );
    assert_eq!(long.messages.len(), 1);
    assert!(long.messages[0].truncated);
    assert_eq!(long.messages[0].body_text.chars().count(), 20_000);

    // The result validates against its outputSchema.
    let schema = output_schema_for(&client, "get_thread").await;
    let result = call_json(
        &client,
        "get_thread",
        serde_json::json!({"threadId": thread}),
    )
    .await;
    validate_against_schema(&schema, result.structured_content.as_ref().unwrap());

    shutdown(client, handle).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn get_message_fullity_and_quoted_toggle() {
    let fixture = fixture(None, McpAccessLevel::ReadOrganize);
    let quoted_body = "shared line one\nshared line two\nshared line three\nshared line four\nshared line five\nshared line six";
    let reply_body =
        format!("Short answer here.\n\nOn Mon, Mar 9, 2026, Sender wrote:\n{quoted_body}");
    let thread = seed_thread(
        &fixture.database,
        VISIBLE,
        "msg",
        vec![
            mail_message("g1", "msg", "2026-03-09T14:15:00Z", quoted_body),
            mail_message("g2", "msg", "2026-03-10T14:15:00Z", &reply_body),
        ],
    );
    let (handle, client) = duplex(fixture.context.clone()).await;
    let folded: crate::mcp::schema::GetMessageOut = structured(
        &call_json(
            &client,
            "get_message",
            serde_json::json!({"threadId": thread, "messageId": "g2"}),
        )
        .await,
    );
    assert!(folded.message.quoted_folded, "default folds the quote");
    assert!(!folded.message.body_text.contains("shared line six"));
    let full: crate::mcp::schema::GetMessageOut =
            structured(&call_json(&client, "get_message", serde_json::json!({"threadId": thread, "messageId": "g2", "includeQuotedHistory": true})).await);
    assert!(!full.message.quoted_folded);
    assert!(
        full.message.body_text.contains("shared line six"),
        "quoted history kept on request"
    );
    shutdown(client, handle).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn attachment_text_round_trip_and_truncation() {
    fixture_with_attachment(
        None,
        McpAccessLevel::ReadOrganize,
        "small file contents here",
        "notes.txt",
        "text/plain",
        "small",
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn attachment_text_truncates_above_the_limit() {
    fixture_with_attachment(
        None,
        McpAccessLevel::ReadOrganize,
        &"y".repeat(24_001),
        "notes.txt",
        "text/plain",
        "truncated",
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn attachment_text_refuses_unsupported_types() {
    fixture_with_attachment(
        None,
        McpAccessLevel::ReadOrganize,
        "not readable",
        "notes.exe",
        "application/octet-stream",
        "unsupported",
    )
    .await;
}

/// Seeds one message with one attachment whose bytes are `contents`
/// (named `filename` with MIME `mime_type`), calls
/// `get_attachment_text` over the duplex, and asserts the shape.
async fn fixture_with_attachment(
    visible: Option<BTreeSet<String>>,
    access: McpAccessLevel,
    contents: &str,
    filename: &str,
    mime_type: &str,
    mode: &str,
) {
    let fixture = fixture(visible, access);
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
    let raw = crate::mime::RawMessage {
        id: "att-msg".into(),
        thread_id: "att-thread".into(),
        label_ids: vec!["INBOX".into()],
        snippet: String::new(),
        internal_date: "0".into(),
        payload: crate::mime::MimePart {
            mime_type: "multipart/mixed".into(),
            parts: vec![
                crate::mime::MimePart {
                    mime_type: "text/plain".into(),
                    body: crate::mime::MimeBody {
                        data: Some(URL_SAFE_NO_PAD.encode("see attached")),
                        ..Default::default()
                    },
                    ..Default::default()
                },
                crate::mime::MimePart {
                    mime_type: mime_type.into(),
                    filename: filename.into(),
                    body: crate::mime::MimeBody {
                        data: Some(URL_SAFE_NO_PAD.encode(contents)),
                        size: contents.len() as u64,
                        ..Default::default()
                    },
                    ..Default::default()
                },
            ],
            ..Default::default()
        },
        smime_unwrapped: false,
        decode_body_charset: false,
    };
    let mut message = mail_message(
        "att-msg",
        "att-thread",
        "2026-03-09T14:15:00Z",
        "see attached",
    );
    message.metadata_json = serde_json::to_string(&raw).unwrap();
    message.attachments = vec![MessageAttachment {
        id: "part:0.1".into(),
        filename: filename.into(),
        mime_type: mime_type.into(),
        size: contents.len() as u64,
        content_id: None,
        inline: false,
    }];
    fixture.database.adopt_account(VISIBLE).unwrap();
    fixture.database.upsert_thread(VISIBLE, &[message]).unwrap();
    let (handle, client) = duplex(fixture.context.clone()).await;
    let result = call_json(
        &client,
        "get_attachment_text",
        serde_json::json!({"messageId": "att-msg", "attachmentId": "part:0.1"}),
    )
    .await;
    match mode {
        "small" => {
            assert_ok(&result);
            let out: crate::mcp::schema::GetAttachmentTextOut = structured(&result);
            assert!(
                out.text.contains("small file contents"),
                "got: {}",
                out.text
            );
            assert!(!out.truncated);
        }
        "truncated" => {
            assert_ok(&result);
            let out: crate::mcp::schema::GetAttachmentTextOut = structured(&result);
            assert!(out.truncated);
            assert_eq!(out.text.chars().count(), 24_000);
        }
        _ => {
            assert_eq!(
                result.is_error,
                Some(true),
                "unsupported type must be refused: {}",
                text_of(&result)
            );
        }
    }
    shutdown(client, handle).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn labels_splits_and_drafts_round_trip() {
    let fixture = fixture(None, McpAccessLevel::ReadOrganize);
    fixture.database.adopt_account(VISIBLE).unwrap();
    fixture
        .database
        .replace_account_labels(
            VISIBLE,
            &[crate::models::Label {
                id: "Label_1".into(),
                name: "Work".into(),
                kind: "user".into(),
            }],
        )
        .unwrap();
    let split = fixture
        .database
        .create_split_inbox("Newsletters", "domain", "example.com", VISIBLE)
        .unwrap();
    // A draft carrying an over-long body.
    let mut draft = crate::correspondence::Draft {
        id: "draft-1".into(),
        revision: 1,
        account: VISIBLE.into(),
        from: None,
        sign: None,
        mode: "new".into(),
        source_id: None,
        thread_id: None,
        reply_id: None,
        references: vec![],
        to: "someone@example.com".into(),
        cc: String::new(),
        bcc: String::new(),
        subject: "Draft subject".into(),
        body: "z".repeat(20_001),
        body_html: String::new(),
        signature: None,
        forwarded_content: None,
        forwarded_edit: None,
        follow_up_task_id: None,
        completes_task_id: None,
        offered_times: vec![],
        attachments: vec![],
        updated_at: 1,
        server_draft: None,
    };
    fixture.database.insert_draft(&mut draft).unwrap();

    let (handle, client) = duplex(fixture.context.clone()).await;

    let labels: crate::mcp::schema::ListLabelsOut = structured(
        &call_json(
            &client,
            "list_labels",
            serde_json::json!({"accountId": VISIBLE}),
        )
        .await,
    );
    assert_eq!(labels.labels.len(), 1);
    assert_eq!(labels.labels[0].name, "Work");

    let splits: crate::mcp::schema::ListSplitsOut =
        structured(&call_json(&client, "list_splits", serde_json::json!({})).await);
    assert!(
        splits.splits.iter().any(|entry| entry.id == split.id),
        "created split listed"
    );

    let drafts: crate::mcp::schema::ListDraftsOut =
        structured(&call_json(&client, "list_drafts", serde_json::json!({})).await);
    assert!(drafts.drafts.iter().any(|entry| entry.id == "draft-1"));

    let detail: crate::mcp::schema::GetDraftOut = structured(
        &call_json(
            &client,
            "get_draft",
            serde_json::json!({"draftId": "draft-1"}),
        )
        .await,
    );
    assert!(detail.draft.truncated);
    assert_eq!(detail.draft.body_text.chars().count(), 20_000);
    assert_eq!(detail.draft.subject, "Draft subject");

    // The draft result also validates against its outputSchema.
    let schema = output_schema_for(&client, "get_draft").await;
    let result = call_json(
        &client,
        "get_draft",
        serde_json::json!({"draftId": "draft-1"}),
    )
    .await;
    validate_against_schema(&schema, result.structured_content.as_ref().unwrap());

    // Labels, splits, and drafts results validate against theirs too.
    for (tool, args) in [
        ("list_labels", serde_json::json!({"accountId": VISIBLE})),
        ("list_splits", serde_json::json!({})),
        ("list_drafts", serde_json::json!({})),
        ("list_accounts", serde_json::json!({})),
    ] {
        let schema = output_schema_for(&client, tool).await;
        let result = call_json(&client, tool, args).await;
        assert_ok(&result);
        validate_against_schema(&schema, result.structured_content.as_ref().unwrap());
    }

    shutdown(client, handle).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn pagination_clamps_and_reports_more() {
    let fixture = fixture(None, McpAccessLevel::ReadOrganize);
    for (provider, body) in [("p1", "page one zebra"), ("p2", "page two zebra")] {
        seed_thread(
            &fixture.database,
            VISIBLE,
            provider,
            vec![mail_message(
                &format!("{provider}-m"),
                provider,
                "2026-03-05T14:15:00Z",
                body,
            )],
        );
    }
    let (handle, client) = duplex(fixture.context.clone()).await;
    // limit 0 clamps to 1; there is another matching thread.
    let first: crate::mcp::schema::SearchThreadsOut = structured(
        &call_json(
            &client,
            "search_threads",
            serde_json::json!({"query": "zebra", "limit": 0}),
        )
        .await,
    );
    assert_eq!(first.threads.len(), 1, "limit 0 clamps to one");
    assert!(first.has_more, "another match remains");
    // limit 101 clamps to the page maximum, returning both.
    let many: crate::mcp::schema::SearchThreadsOut = structured(
        &call_json(
            &client,
            "search_threads",
            serde_json::json!({"query": "zebra", "limit": 101}),
        )
        .await,
    );
    assert_eq!(many.threads.len(), 2);
    assert!(!many.has_more);
    // A query with no matches reports the local-cache note.
    let none: crate::mcp::schema::SearchThreadsOut = structured(
        &call_json(
            &client,
            "search_threads",
            serde_json::json!({"query": "no-such-thing-qzx"}),
        )
        .await,
    );
    assert!(none.threads.is_empty());
    assert!(
        none.cache_note.is_some(),
        "empty results name the local cache"
    );
    shutdown(client, handle).await;
}

#[test]
fn response_size_enforcement_and_access_gate() {
    use crate::mcp::policy;
    // Exactly at the byte bound passes; one byte above refuses.
    // The `{"pad":""}` wrapper adds 10 bytes around the padding.
    let raw_at = serde_json::json!({"pad": "a".repeat(policy::TOOL_RESPONSE_MAX_BYTES - 10)});
    assert_eq!(
        serde_json::to_vec(&raw_at).unwrap().len(),
        policy::TOOL_RESPONSE_MAX_BYTES,
    );
    let at = crate::mcp::tools::ok(raw_at, None, None, None, Some(1));
    let over = crate::mcp::tools::ok(
        serde_json::json!({"pad": "a".repeat(policy::TOOL_RESPONSE_MAX_BYTES - 9)}),
        None,
        None,
        None,
        Some(1),
    );
    let enforced = crate::mcp::tools::enforce_response_size(over);
    assert_eq!(enforced.audit_outcome(), McpActivityOutcome::Error);
    assert_eq!(enforced.result().is_error, Some(true));
    let kept = crate::mcp::tools::enforce_response_size(at);
    assert_ne!(kept.result().is_error, Some(true));

    // Access-level gate helper: read tools pass at every level.
    let fixture = fixture(None, McpAccessLevel::ReadOnly);
    assert!(fixture
        .context
        .require_access(McpAccessLevel::ReadOnly)
        .is_ok());
    assert!(fixture
        .context
        .require_access(McpAccessLevel::ReadOrganize)
        .is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_client_tool_call_runs_nothing_until_allow() {
    let registry = Arc::new(ApprovalRegistry::new());
    let fixture = fixture_with_approvals(None, McpAccessLevel::ReadOrganize, registry.clone());
    // Production records "seen" on connect with no decision yet.
    fixture
        .database
        .record_mcp_client_seen("DuplexTest")
        .unwrap();
    let (handle, client) = duplex(fixture.context.clone()).await;
    let call = spawn_list_accounts(&client);
    let pending = wait_for_pending(&registry, 1).await;
    assert_eq!(pending[0].kind, ApprovalKind::NewClient);
    assert_eq!(pending[0].client_name, "DuplexTest");
    assert_eq!(pending[0].tool_name.as_deref(), Some("list_accounts"));
    assert_eq!(pending[0].metadata["accessLevel"], "read_organize");
    assert!(!call.is_finished(), "the tool call must wait for Allow");
    assert!(
        fixture.database.mcp_activity(10).unwrap().is_empty(),
        "the tool body must not run before Allow"
    );
    registry.resolve(&pending[0].id, ApprovalDecision::Approved);
    let result = tokio::time::timeout(Duration::from_secs(5), call)
        .await
        .expect("the tool call hung past Allow")
        .unwrap();
    assert_ok(&result);
    // Allow approved this live session only: no stored answer by
    // name is written, so a claimed name can grant nothing later.
    assert_eq!(
        fixture
            .database
            .mcp_client("DuplexTest")
            .unwrap()
            .unwrap()
            .decision,
        None,
        "approval must not be stored by client name"
    );
    assert!(registry.session_approved(&fixture.context.session_id));
    let rows = fixture.database.mcp_activity(10).unwrap();
    assert!(rows
        .iter()
        .any(|row| row.tool_name == "list_accounts" && row.outcome == McpActivityOutcome::Ok));
    assert!(registry.pending().is_empty());
    // Approved for this session: the next call runs straight
    // away, no new prompt.
    let next = call_json(&client, "list_accounts", serde_json::json!({})).await;
    assert_ok(&next);
    assert!(
        registry.pending().is_empty(),
        "an approved session must not be prompted again"
    );
    shutdown(client, handle).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_remembered_allow_grants_no_access_to_a_new_session() {
    // Synthetic regression: a name stored as "allowed" by an older
    // build (or any other writer) must not let a fresh session run
    // tools. The gate asks again.
    let registry = Arc::new(ApprovalRegistry::new());
    let fixture = fixture_with_approvals(None, McpAccessLevel::ReadOrganize, registry.clone());
    fixture
        .database
        .set_mcp_client_decision("DuplexTest", McpClientDecision::Allowed)
        .unwrap();
    let (handle, client) = duplex(fixture.context.clone()).await;
    let call = spawn_list_accounts(&client);
    let pending = wait_for_pending(&registry, 1).await;
    assert_eq!(pending[0].kind, ApprovalKind::NewClient);
    assert!(
        !call.is_finished(),
        "a remembered allow must not run the tool without asking"
    );
    registry.resolve(&pending[0].id, ApprovalDecision::Approved);
    let allowed = tokio::time::timeout(Duration::from_secs(5), call)
        .await
        .expect("the tool call hung past Allow")
        .unwrap();
    assert_ok(&allowed);
    shutdown(client, handle).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_second_session_with_the_same_name_asks_again() {
    // Disconnect/reconnect and distinct same-name sessions: the
    // first session is approved, then ends. A new session claiming
    // the same name is asked again rather than inheriting access.
    let registry = Arc::new(ApprovalRegistry::new());
    let fixture = fixture_with_approvals(None, McpAccessLevel::ReadOrganize, registry.clone());
    fixture
        .database
        .record_mcp_client_seen("DuplexTest")
        .unwrap();
    let (handle, client) = duplex(fixture.context.clone()).await;
    let first = spawn_list_accounts(&client);
    let pending = wait_for_pending(&registry, 1).await;
    registry.resolve(&pending[0].id, ApprovalDecision::Approved);
    let first_result = tokio::time::timeout(Duration::from_secs(5), first)
        .await
        .expect("the first call hung past Allow")
        .unwrap();
    assert_ok(&first_result);
    assert!(registry.session_approved("duplex-session"));
    shutdown(client, handle).await;
    registry.forget_session("duplex-session");

    // Reconnect: a new live session (new server-generated id in
    // production) with the same claimed name.
    let mut reconnected = fixture.context.clone();
    reconnected.session_id = "reconnected-session".to_string();
    let (handle, client) = duplex(reconnected).await;
    let second = spawn_list_accounts(&client);
    let pending = wait_for_pending(&registry, 1).await;
    assert_eq!(pending[0].kind, ApprovalKind::NewClient);
    assert_eq!(pending[0].session_id, "reconnected-session");
    assert!(
        !second.is_finished(),
        "the reconnected session must wait for its own approval"
    );
    registry.resolve(&pending[0].id, ApprovalDecision::Approved);
    let second_result = tokio::time::timeout(Duration::from_secs(5), second)
        .await
        .expect("the second call hung past Allow")
        .unwrap();
    assert_ok(&second_result);
    shutdown(client, handle).await;

    // Distinct sessions never share an approval: they enroll
    // distinct pending approvals (covered at the registry level),
    // and only the session that was approved is marked.
    assert!(registry.session_approved("reconnected-session"));
    assert!(!registry.session_approved("duplex-session"));
}

#[tokio::test(flavor = "multi_thread")]
async fn dont_allow_refuses_stays_denied_until_forget() {
    let registry = Arc::new(ApprovalRegistry::new());
    let fixture = fixture_with_approvals(None, McpAccessLevel::ReadOrganize, registry.clone());
    fixture
        .database
        .record_mcp_client_seen("DuplexTest")
        .unwrap();
    let (handle, client) = duplex(fixture.context.clone()).await;
    let call = spawn_list_accounts(&client);
    let pending = wait_for_pending(&registry, 1).await;
    registry.resolve(&pending[0].id, ApprovalDecision::Declined);
    let refused = tokio::time::timeout(Duration::from_secs(5), call)
        .await
        .expect("the tool call hung past Don't Allow")
        .unwrap();
    assert_eq!(refused.is_error, Some(true));
    assert!(text_of(&refused).contains("not allowed"));
    assert_eq!(
        fixture
            .database
            .mcp_client("DuplexTest")
            .unwrap()
            .unwrap()
            .decision,
        Some(McpClientDecision::Denied)
    );
    let rows = fixture.database.mcp_activity(10).unwrap();
    assert!(rows
        .iter()
        .any(|row| row.tool_name == "list_accounts" && row.outcome == McpActivityOutcome::Refused));
    shutdown(client, handle).await;

    // A new session from the same name is refused without a new
    // prompt: the denial is stored, not per-session.
    let mut second = fixture.context.clone();
    second.session_id = "second-session".to_string();
    let (handle, client) = duplex(second).await;
    let refused = call_json(&client, "list_accounts", serde_json::json!({})).await;
    assert_eq!(refused.is_error, Some(true));
    assert!(text_of(&refused).contains("not allowed"));
    assert!(
        registry.pending().is_empty(),
        "a denied client must not be prompted again"
    );
    let rows = fixture.database.mcp_activity(10).unwrap();
    assert_eq!(
        rows.iter()
            .filter(|row| row.tool_name == "list_accounts"
                && row.outcome == McpActivityOutcome::Refused)
            .count(),
        2,
        "both refusals are audited: {rows:?}"
    );
    shutdown(client, handle).await;

    // Forget removes the denial, so the next connection asks again.
    fixture.database.forget_mcp_client("DuplexTest").unwrap();
    fixture
        .database
        .record_mcp_client_seen("DuplexTest")
        .unwrap();
    let mut third = fixture.context.clone();
    third.session_id = "third-session".to_string();
    let (handle, client) = duplex(third).await;
    let call = spawn_list_accounts(&client);
    let pending = wait_for_pending(&registry, 1).await;
    registry.resolve(&pending[0].id, ApprovalDecision::Approved);
    let allowed = tokio::time::timeout(Duration::from_secs(5), call)
        .await
        .expect("the tool call hung past Allow after Forget")
        .unwrap();
    assert_ok(&allowed);
    shutdown(client, handle).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn approval_timeout_refuses_and_keeps_the_sheet_open() {
    let registry = Arc::new(ApprovalRegistry::with_timeout(Duration::from_millis(200)));
    let fixture = fixture_with_approvals(None, McpAccessLevel::ReadOrganize, registry.clone());
    fixture
        .database
        .record_mcp_client_seen("DuplexTest")
        .unwrap();
    let (handle, client) = duplex(fixture.context.clone()).await;
    let refused = tokio::time::timeout(
        Duration::from_secs(5),
        call_json(&client, "list_accounts", serde_json::json!({})),
    )
    .await
    .expect("the tool call hung past the approval wait");
    assert_eq!(refused.is_error, Some(true));
    assert!(
        text_of(&refused).contains("waiting for approval"),
        "a timeout asks the user to approve: {}",
        text_of(&refused)
    );
    assert_eq!(
        fixture
            .database
            .mcp_client("DuplexTest")
            .unwrap()
            .unwrap()
            .decision,
        None,
        "a timeout decides nothing"
    );
    let rows = fixture.database.mcp_activity(10).unwrap();
    assert!(rows
        .iter()
        .any(|row| row.tool_name == "list_accounts" && row.outcome == McpActivityOutcome::Refused));
    assert_eq!(
        registry.pending().len(),
        1,
        "the sheet stays open for a later decision"
    );
    // Clean up the still-open entry; no waiter is left to answer.
    registry.resolve(&registry.pending()[0].id, ApprovalDecision::Declined);
    assert!(registry.pending().is_empty());
    shutdown(client, handle).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn tools_list_answers_while_a_tool_call_waits_for_approval() {
    // `initialize` already completed for this session (the duplex
    // handshake), and `tools/list` must answer without waiting.
    let registry = Arc::new(ApprovalRegistry::new());
    let fixture = fixture_with_approvals(None, McpAccessLevel::ReadOrganize, registry.clone());
    fixture
        .database
        .record_mcp_client_seen("DuplexTest")
        .unwrap();
    let (handle, client) = duplex(fixture.context.clone()).await;
    let call = spawn_list_accounts(&client);
    wait_for_pending(&registry, 1).await;
    let listed = tokio::time::timeout(Duration::from_secs(2), client.peer().list_tools(None))
        .await
        .expect("tools/list must not wait for approval")
        .unwrap();
    assert_eq!(listed.tools.len(), 55);
    assert!(!call.is_finished(), "the tool call is still waiting");
    registry.resolve(&registry.pending()[0].id, ApprovalDecision::Declined);
    let refused = tokio::time::timeout(Duration::from_secs(5), call)
        .await
        .expect("the tool call hung past Don't Allow")
        .unwrap();
    assert_eq!(refused.is_error, Some(true));
    shutdown(client, handle).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn concurrent_calls_from_one_session_share_one_approval() {
    let registry = Arc::new(ApprovalRegistry::new());
    let fixture = fixture_with_approvals(None, McpAccessLevel::ReadOrganize, registry.clone());
    fixture
        .database
        .record_mcp_client_seen("DuplexTest")
        .unwrap();
    let (handle, client) = duplex(fixture.context.clone()).await;
    let first = spawn_list_accounts(&client);
    let second = spawn_list_accounts(&client);
    wait_for_pending(&registry, 1).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(
        registry.pending().len(),
        1,
        "one session shares one pending sheet"
    );
    assert!(!first.is_finished() && !second.is_finished());
    registry.resolve(&registry.pending()[0].id, ApprovalDecision::Approved);
    let one = tokio::time::timeout(Duration::from_secs(5), first)
        .await
        .expect("first call hung past Allow")
        .unwrap();
    let two = tokio::time::timeout(Duration::from_secs(5), second)
        .await
        .expect("second call hung past Allow")
        .unwrap();
    assert_ok(&one);
    assert_ok(&two);
    let rows = fixture.database.mcp_activity(10).unwrap();
    assert_eq!(
        rows.iter()
            .filter(|row| row.tool_name == "list_accounts" && row.outcome == McpActivityOutcome::Ok)
            .count(),
        2,
        "both calls ran once: {rows:?}"
    );
    shutdown(client, handle).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn organize_update_and_trash_reach_the_mutations_queue() {
    let fixture = fixture(None, McpAccessLevel::ReadOrganize);
    let thread = seed_thread(
        &fixture.database,
        VISIBLE,
        "organize-1",
        vec![mail_message(
            "om1",
            "organize-1",
            "2026-03-05T14:15:00Z",
            "organize body",
        )],
    );
    let (handle, client) = duplex(fixture.context.clone()).await;

    let updated: crate::mcp::schema::UpdateThreadsOut = structured(
            &call_json(
                &client,
                "update_threads",
                serde_json::json!({"threadIds": [thread], "archive": true, "read": true, "starred": true}),
            )
            .await,
        );
    assert_eq!(updated.updated, vec![thread.clone()]);
    let detail = fixture.database.get_thread(&thread).unwrap();
    assert!(detail.thread.archived, "archive reached the store");
    assert!(!detail.thread.unread, "mark-read reached the store");
    assert!(detail.thread.starred, "star reached the store");
    assert!(
        !fixture
            .database
            .claim_mutations(VISIBLE, 10)
            .unwrap()
            .is_empty(),
        "the mutations queue holds the batch"
    );

    let trashed: crate::mcp::schema::TrashThreadsOut = structured(
        &call_json(
            &client,
            "trash_threads",
            serde_json::json!({"threadIds": [thread]}),
        )
        .await,
    );
    assert_eq!(trashed.trashed, vec![thread.clone()]);
    let detail = fixture.database.get_thread(&thread).unwrap();
    assert!(detail.thread.trashed, "trash reached the store");
    assert!(
        !fixture
            .database
            .claim_mutations(VISIBLE, 10)
            .unwrap()
            .is_empty(),
        "trash queued a mutation"
    );

    let restored: crate::mcp::schema::TrashThreadsOut = structured(
        &call_json(
            &client,
            "trash_threads",
            serde_json::json!({"threadIds": [thread], "trashed": false}),
        )
        .await,
    );
    assert_eq!(restored.trashed, vec![thread]);
    let detail = fixture
        .database
        .get_thread(restored.trashed.first().unwrap())
        .unwrap();
    assert!(!detail.thread.trashed, "restore reached the store");

    shutdown(client, handle).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn organize_label_snooze_and_batch_bounds() {
    let fixture = fixture(None, McpAccessLevel::ReadOrganize);
    fixture.database.adopt_account(VISIBLE).unwrap();
    fixture
        .database
        .replace_account_labels(
            VISIBLE,
            &[crate::models::Label {
                id: "Label_1".into(),
                name: "Work".into(),
                kind: "user".into(),
            }],
        )
        .unwrap();
    let thread = seed_thread(
        &fixture.database,
        VISIBLE,
        "organize-2",
        vec![mail_message(
            "om2",
            "organize-2",
            "2026-03-05T14:15:00Z",
            "snooze me",
        )],
    );
    let (handle, client) = duplex(fixture.context.clone()).await;

    let labeled: crate::mcp::schema::UpdateThreadsOut = structured(
        &call_json(
            &client,
            "update_threads",
            serde_json::json!({"threadIds": [thread], "addLabelId": "Label_1"}),
        )
        .await,
    );
    assert_eq!(labeled.updated.len(), 1);
    let detail = fixture.database.get_thread(&thread).unwrap();
    assert!(detail.thread.labels.contains(&"Label_1".to_string()));

    let until = (chrono::Utc::now() + chrono::Duration::hours(2)).to_rfc3339();
    let snoozed: crate::mcp::schema::SnoozeThreadsOut = structured(
        &call_json(
            &client,
            "snooze_threads",
            serde_json::json!({"threadIds": [thread], "until": until}),
        )
        .await,
    );
    assert_eq!(snoozed.snoozed, vec![thread.clone()]);
    let detail = fixture.database.get_thread(&thread).unwrap();
    assert!(detail.thread.snoozed_until.is_some(), "snooze stored");

    let past = (chrono::Utc::now() - chrono::Duration::hours(1)).to_rfc3339();
    let refused = call_json(
        &client,
        "snooze_threads",
        serde_json::json!({"threadIds": [thread], "until": past}),
    )
    .await;
    assert_eq!(refused.is_error, Some(true));
    assert!(text_of(&refused).contains("return time"));

    let returned: crate::mcp::schema::UnsnoozeThreadsOut = structured(
        &call_json(
            &client,
            "unsnooze_threads",
            serde_json::json!({"threadIds": [thread]}),
        )
        .await,
    );
    assert_eq!(returned.returned, vec![thread.clone()]);
    let detail = fixture.database.get_thread(&thread).unwrap();
    assert!(
        detail.thread.snoozed_until.is_none(),
        "unsnooze cleared the snooze"
    );

    // Below the bound an empty batch is refused; above it (51) is refused
    // before any visibility check; at the bound (50 copies of a visible
    // thread) passes the batch check.
    let empty = call_json(
        &client,
        "update_threads",
        serde_json::json!({"threadIds": [], "archive": true}),
    )
    .await;
    assert_eq!(empty.is_error, Some(true));
    let many: Vec<String> = (0..51).map(|i| format!("{VISIBLE}:nope-{i}")).collect();
    let over = call_json(
        &client,
        "update_threads",
        serde_json::json!({"threadIds": many, "archive": true}),
    )
    .await;
    assert_eq!(over.is_error, Some(true));
    assert!(text_of(&over).contains("at most 50"), "{}", text_of(&over));
    let at: Vec<String> = (0..50).map(|_| thread.clone()).collect();
    let ok_result = call_json(
        &client,
        "update_threads",
        serde_json::json!({"threadIds": at, "archive": true}),
    )
    .await;
    assert_ok(&ok_result);
    let none = call_json(
        &client,
        "update_threads",
        serde_json::json!({"threadIds": [thread.clone()]}),
    )
    .await;
    assert_eq!(none.is_error, Some(true));
    assert!(text_of(&none).contains("no changes requested"));

    shutdown(client, handle).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn organize_refuses_hidden_threads() {
    let mut visible = BTreeSet::new();
    visible.insert(VISIBLE.to_string());
    let fixture = fixture(Some(visible), McpAccessLevel::ReadOrganize);
    let hidden_thread = seed_thread(
        &fixture.database,
        HIDDEN,
        "hidden-organize",
        vec![mail_message(
            "hm1",
            "hidden-organize",
            "2026-03-05T14:15:00Z",
            "secret",
        )],
    );
    let (handle, client) = duplex(fixture.context.clone()).await;
    let refused = call_json(
        &client,
        "update_threads",
        serde_json::json!({"threadIds": [hidden_thread], "archive": true}),
    )
    .await;
    assert_eq!(refused.is_error, Some(true));
    assert!(text_of(&refused).contains("thread not found"));
    let snoozed = call_json(
            &client,
            "snooze_threads",
            serde_json::json!({"threadIds": [hidden_thread], "until": (chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339()}),
        )
        .await;
    assert_eq!(snoozed.is_error, Some(true));
    shutdown(client, handle).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn drafts_create_update_stale_discard_and_snippets() {
    let fixture = fixture(None, McpAccessLevel::ReadOrganize);
    fixture.database.adopt_account(VISIBLE).unwrap();
    fixture
        .database
        .create_snippet("Greeting", "Hello there")
        .unwrap();
    let (handle, client) = duplex(fixture.context.clone()).await;

    let created: crate::mcp::schema::CreateDraftOut = structured(
        &call_json(
            &client,
            "create_draft",
            serde_json::json!({
                "mode": "new",
                "accountId": VISIBLE,
                "to": "friend@example.com",
                "subject": "Hello",
                "body": "Hi there",
            }),
        )
        .await,
    );
    assert_eq!(created.draft.to, "friend@example.com");
    assert_eq!(created.draft.subject, "Hello");
    assert_eq!(created.draft.body_text, "Hi there");
    let draft_id = created.draft.id.clone();
    let stored = fixture.database.draft(&draft_id).unwrap();
    assert_eq!(stored.subject, "Hello");
    assert_eq!(stored.body, "Hi there");
    let revision = stored.revision;

    let updated: crate::mcp::schema::UpdateDraftOut = structured(
            &call_json(
                &client,
                "update_draft",
                serde_json::json!({"draftId": draft_id, "expectedRevision": revision, "subject": "Hello again", "body": "Updated body"}),
            )
            .await,
        );
    assert_eq!(updated.draft.subject, "Hello again");
    assert_eq!(updated.draft.body_text, "Updated body");
    assert!(updated.draft.revision > revision);

    // A stale revision is refused without writing.
    let stale = call_json(
            &client,
            "update_draft",
            serde_json::json!({"draftId": draft_id, "expectedRevision": revision, "body": "Stale write"}),
        )
        .await;
    assert_eq!(stale.is_error, Some(true));
    assert!(text_of(&stale).contains("changed elsewhere"));
    assert_eq!(
        fixture.database.draft(&draft_id).unwrap().body,
        "Updated body"
    );

    let snippets: crate::mcp::schema::ListSnippetsOut =
        structured(&call_json(&client, "list_snippets", serde_json::json!({})).await);
    assert!(snippets.snippets.iter().any(|s| s.name == "Greeting"));

    let discarded: crate::mcp::schema::DiscardDraftOut = structured(
        &call_json(
            &client,
            "discard_draft",
            serde_json::json!({"draftId": draft_id}),
        )
        .await,
    );
    assert_eq!(discarded.discarded_id, draft_id);
    assert!(
        fixture.database.draft(&draft_id).is_err(),
        "discarded draft left the table"
    );

    shutdown(client, handle).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn drafts_markdown_reply_via_cached_message_and_hidden_refused() {
    let mut visible = BTreeSet::new();
    visible.insert(VISIBLE.to_string());
    let fixture = fixture(Some(visible), McpAccessLevel::ReadOrganize);
    let thread = seed_thread(
        &fixture.database,
        VISIBLE,
        "reply-thread",
        vec![mail_message(
            "rm1",
            "reply-thread",
            "2026-03-05T14:15:00Z",
            "please reply",
        )],
    );
    let source = serde_json::json!({"id":"rm1","threadId":"reply-thread","payload":{"mimeType":"text/plain","headers":[{"name":"From","value":"Other <other@example.com>"},{"name":"To","value":"you@example.com"},{"name":"Subject","value":"Please"},{"name":"Message-ID","value":"<rm1@example.com>"}],"body":{"data":URL_SAFE_NO_PAD.encode("please reply")}}});
    fixture
        .database
        .put_message_metadata("rm1", &source.to_string())
        .unwrap();
    let (handle, client) = duplex(fixture.context.clone()).await;

    // Markdown bodies render to safe HTML in the stored draft.
    let created: crate::mcp::schema::CreateDraftOut = structured(
            &call_json(
                &client,
                "create_draft",
                serde_json::json!({"mode": "new", "accountId": VISIBLE, "to": "a@example.com", "subject": "M", "body": "Hello **world**", "bodyFormat": "markdown"}),
            )
            .await,
        );
    let stored = fixture.database.draft(&created.draft.id).unwrap();
    assert!(
        stored.body_html.contains("<strong>world</strong>"),
        "{}",
        stored.body_html
    );

    // A reply names the thread; the source falls back to its newest message.
    // The supplied body is what is written above the quoted message, so
    // the quoted history stays.
    let reply: crate::mcp::schema::CreateDraftOut = structured(
        &call_json(
            &client,
            "create_draft",
            serde_json::json!({"mode": "reply", "threadId": thread, "body": "Thanks"}),
        )
        .await,
    );
    assert_eq!(reply.draft.mode, crate::mcp::schema::DraftMode::Reply);
    assert!(
        reply.draft.body_text.starts_with("Thanks"),
        "{}",
        reply.draft.body_text
    );
    assert!(
        reply.draft.body_text.contains("wrote:"),
        "{}",
        reply.draft.body_text
    );

    let hidden = call_json(
        &client,
        "create_draft",
        serde_json::json!({"mode": "new", "accountId": HIDDEN, "to": "a@example.com"}),
    )
    .await;
    assert_eq!(hidden.is_error, Some(true));
    assert!(text_of(&hidden).contains("not visible"));

    shutdown(client, handle).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn mcp_edit_conflicts_with_composer_save() {
    let fixture = fixture(None, McpAccessLevel::ReadOrganize);
    fixture.database.adopt_account(VISIBLE).unwrap();
    let (handle, client) = duplex(fixture.context.clone()).await;

    let created: crate::mcp::schema::CreateDraftOut = structured(
        &call_json(
            &client,
            "create_draft",
            serde_json::json!({
                "mode": "new",
                "accountId": VISIBLE,
                "to": "friend@example.com",
                "subject": "Hello",
                "body": "Hi there",
            }),
        )
        .await,
    );
    let draft_id = created.draft.id.clone();
    // The composer opens the draft at revision r.
    let composer = fixture.database.draft(&draft_id).unwrap();
    let revision = composer.revision;

    // The assistant edits it through MCP at that same revision.
    let updated: crate::mcp::schema::UpdateDraftOut = structured(
            &call_json(
                &client,
                "update_draft",
                serde_json::json!({"draftId": draft_id, "expectedRevision": revision, "body": "MCP edit"}),
            )
            .await,
        );
    assert_eq!(updated.draft.body_text, "MCP edit");
    assert_eq!(updated.draft.revision, revision + 1);
    shutdown(client, handle).await;

    // The composer then saves with its stale revision r: Save refuses
    // with the existing "changed elsewhere" conflict error, and the
    // MCP edit stays.
    let refused = fixture.context.correspondence.save_draft(composer).await;
    let error = refused.unwrap_err();
    assert!(
        matches!(
            error,
            crate::AppError::Database(crate::db::DatabaseError::Conflict(_))
        ),
        "stale composer save must return Conflict, got: {error:?}"
    );
    let stored = fixture.database.draft(&draft_id).unwrap();
    assert_eq!(stored.revision, revision + 1);
    assert_eq!(stored.body, "MCP edit");
}

#[tokio::test(flavor = "multi_thread")]
async fn mcp_created_draft_reaches_the_provider_fake() {
    let fixture = fixture(None, McpAccessLevel::ReadOrganize);
    fixture.database.adopt_account(VISIBLE).unwrap();
    let (handle, client) = duplex(fixture.context.clone()).await;
    let created: crate::mcp::schema::CreateDraftOut = structured(
        &call_json(
            &client,
            "create_draft",
            serde_json::json!({
                "mode": "new",
                "accountId": VISIBLE,
                "to": "friend@example.com",
                "subject": "Hello",
                "body": "Push me",
            }),
        )
        .await,
    );
    shutdown(client, handle).await;
    let draft_id = created.draft.id.clone();

    let server = crate::draft_push::test_support::FakeDrafts::new();
    let providers: std::collections::HashMap<String, Arc<dyn crate::provider::MailProvider>> =
        std::collections::HashMap::from([(
            VISIBLE.to_string(),
            server.clone() as Arc<dyn crate::provider::MailProvider>,
        )]);
    let at = crate::clock::unix_millis() + crate::draft_push::DRAFT_PUSH_DELAY_MS + 1_000;
    fixture
        .context
        .correspondence
        .push_due_drafts_with(at, &providers)
        .await
        .unwrap();
    assert_eq!(
        server.drafts().len(),
        1,
        "the MCP draft reached the fake's server drafts"
    );
    assert!(
        server
            .drafts()
            .values()
            .next()
            .unwrap()
            .0
            .contains("Push me"),
        "the pushed copy carries the MCP body"
    );
    let stored = fixture.database.draft(&draft_id).unwrap();
    let status = fixture
        .database
        .server_draft_status(&stored)
        .unwrap()
        .unwrap();
    assert_eq!(status.state, "saved");
}

#[tokio::test(flavor = "multi_thread")]
async fn read_only_refuses_every_stage_two_write() {
    let fixture = fixture(None, McpAccessLevel::ReadOnly);
    let thread = seed_thread(
        &fixture.database,
        VISIBLE,
        "readonly-write",
        vec![mail_message(
            "ro1",
            "readonly-write",
            "2026-03-05T14:15:00Z",
            "read only",
        )],
    );
    let (handle, client) = duplex(fixture.context.clone()).await;
    let until = (chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339();
    for (tool, args) in [
        (
            "update_threads",
            serde_json::json!({"threadIds": [thread.clone()], "archive": true}),
        ),
        (
            "trash_threads",
            serde_json::json!({"threadIds": [thread.clone()]}),
        ),
        (
            "snooze_threads",
            serde_json::json!({"threadIds": [thread.clone()], "until": until.clone()}),
        ),
        (
            "unsnooze_threads",
            serde_json::json!({"threadIds": [thread.clone()]}),
        ),
        (
            "create_draft",
            serde_json::json!({"mode": "new", "accountId": VISIBLE, "to": "a@example.com"}),
        ),
        (
            "update_draft",
            serde_json::json!({"draftId": "d1", "expectedRevision": 0, "subject": "x"}),
        ),
        ("discard_draft", serde_json::json!({"draftId": "d1"})),
        ("list_snippets", serde_json::json!({})),
    ] {
        let refused = call_json(&client, tool, args).await;
        assert_eq!(
            refused.is_error,
            Some(true),
            "{tool} must refuse at read_only"
        );
        assert!(
            text_of(&refused).contains("read_only"),
            "{tool}: {}",
            text_of(&refused)
        );
    }
    shutdown(client, handle).await;
    let rows = fixture.database.mcp_activity(20).unwrap();
    for tool in [
        "update_threads",
        "trash_threads",
        "snooze_threads",
        "unsnooze_threads",
        "create_draft",
        "update_draft",
        "discard_draft",
        "list_snippets",
    ] {
        assert!(
            rows.iter()
                .any(|row| row.tool_name == tool && row.outcome == McpActivityOutcome::Refused),
            "{tool} refusal recorded: {rows:?}"
        );
    }
}

fn seed_draft(database: &crate::db::Database, id: &str, account: &str, to: &str) -> i64 {
    let mut draft = crate::correspondence::Draft {
        id: id.into(),
        revision: 1,
        account: account.into(),
        from: None,
        sign: None,
        mode: "new".into(),
        source_id: None,
        thread_id: None,
        reply_id: None,
        references: vec![],
        to: to.into(),
        cc: String::new(),
        bcc: String::new(),
        subject: "Hi".into(),
        body: "hello".into(),
        body_html: String::new(),
        signature: None,
        forwarded_content: None,
        forwarded_edit: None,
        follow_up_task_id: None,
        completes_task_id: None,
        offered_times: vec![],
        attachments: vec![],
        updated_at: 1,
        server_draft: None,
    };
    database.insert_draft(&mut draft).unwrap();
    draft.revision
}

#[tokio::test(flavor = "multi_thread")]
async fn send_draft_declined_and_stale_leave_outbox_empty() {
    let fixture = fixture(None, McpAccessLevel::ReadOrganizeSend);
    fixture.database.adopt_account(VISIBLE).unwrap();
    let revision = seed_draft(&fixture.database, "send-d1", VISIBLE, "friend@example.com");
    let (handle, client) = duplex(fixture.context.clone()).await;

    // A stale revision is refused without opening a sheet.
    let stale = call_json(
        &client,
        "send_draft",
        serde_json::json!({"draftId": "send-d1", "expectedRevision": revision + 1}),
    )
    .await;
    assert_eq!(stale.is_error, Some(true));
    assert!(
        text_of(&stale).contains("since it was read"),
        "{}",
        text_of(&stale)
    );
    assert!(fixture.database.outbox().unwrap().is_empty());

    // The waiting call answers Declined and queues nothing.
    let peer = client.peer().clone();
    let waiting = tokio::spawn(async move {
        peer.call_tool(CallToolRequestParams::new("send_draft").with_arguments(
            serde_json::Map::from_iter([
                ("draftId".to_string(), serde_json::json!("send-d1")),
                ("expectedRevision".to_string(), serde_json::json!(revision)),
            ]),
        ))
        .await
        .unwrap()
    });
    let pending = wait_for_pending(&fixture.context.approvals, 1).await;
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].kind, ApprovalKind::Send);
    assert_eq!(pending[0].metadata["draftId"], "send-d1");
    fixture
        .context
        .approvals
        .resolve(&pending[0].id, ApprovalDecision::Declined);
    let result = waiting.await.unwrap();
    assert_ne!(
        result.is_error,
        Some(true),
        "decline is a clean answer: {result:?}"
    );
    let out: crate::mcp::schema::SendDraftOut =
        serde_json::from_value(result.structured_content.unwrap()).unwrap();
    assert_eq!(out.status, "declined");
    assert_eq!(out.draft_id, "send-d1");
    assert!(out.outbox_id.is_none());
    assert!(fixture.database.outbox().unwrap().is_empty());
    shutdown(client, handle).await;
    let rows = fixture.database.mcp_activity(20).unwrap();
    assert!(
            rows.iter()
                .any(|row| row.tool_name == "send_draft"
                    && row.outcome == McpActivityOutcome::Declined),
            "declined send audited: {rows:?}"
        );
}

#[tokio::test(flavor = "multi_thread")]
async fn send_draft_edit_and_timeout_stay_out_of_the_outbox() {
    let fixture = fixture(None, McpAccessLevel::ReadOrganizeSend);
    fixture.database.adopt_account(VISIBLE).unwrap();
    seed_draft(&fixture.database, "send-d2", VISIBLE, "friend@example.com");
    let revision = fixture.database.draft("send-d2").unwrap().revision;
    let (handle, client) = duplex(fixture.context.clone()).await;

    // Edit in Composer answers edited_by_user and queues nothing.
    let peer = client.peer().clone();
    let waiting = tokio::spawn(async move {
        peer.call_tool(CallToolRequestParams::new("send_draft").with_arguments(
            serde_json::Map::from_iter([
                ("draftId".to_string(), serde_json::json!("send-d2")),
                ("expectedRevision".to_string(), serde_json::json!(revision)),
            ]),
        ))
        .await
        .unwrap()
    });
    let pending = wait_for_pending(&fixture.context.approvals, 1).await;
    assert_eq!(pending.len(), 1);
    fixture
        .context
        .approvals
        .resolve(&pending[0].id, ApprovalDecision::EditInComposer);
    let result = waiting.await.unwrap();
    let out: crate::mcp::schema::SendDraftOut =
        serde_json::from_value(result.structured_content.unwrap()).unwrap();
    assert_eq!(out.status, "edited_by_user");
    assert!(fixture.database.outbox().unwrap().is_empty());

    // The sheet is gone (decided), so get_send_status reports the edit.
    let status: crate::mcp::schema::GetSendStatusOut = structured(
        &call_json(
            &client,
            "get_send_status",
            serde_json::json!({"approvalId": pending[0].id}),
        )
        .await,
    );
    assert_eq!(status.status, "edited_by_user");
    shutdown(client, handle).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn approved_send_is_carried_out_once_by_the_decision_not_the_waiter() {
    let fixture = fixture(None, McpAccessLevel::ReadOrganizeSend);
    fixture.database.adopt_account(VISIBLE).unwrap();
    let revision = seed_draft(&fixture.database, "send-d4", VISIBLE, "friend@example.com");
    let (handle, client) = duplex(fixture.context.clone()).await;
    let peer = client.peer().clone();
    let waiting = tokio::spawn(async move {
        peer.call_tool(CallToolRequestParams::new("send_draft").with_arguments(
            serde_json::Map::from_iter([
                ("draftId".to_string(), serde_json::json!("send-d4")),
                ("expectedRevision".to_string(), serde_json::json!(revision)),
            ]),
        ))
        .await
        .unwrap()
    });
    let pending = wait_for_pending(&fixture.context.approvals, 1).await;
    // Stand in for the decision path having queued the message: the
    // waiter must report this record and queue nothing itself.
    let taken = fixture.context.approvals.take(&pending[0].id).unwrap();
    fixture.context.approvals.record_send_completion(
        &pending[0].id,
        crate::mcp::approval::SendCompletion {
            draft_id: "send-d4".into(),
            revision,
            outbox_id: Some("outbox-recorded".into()),
            status: "undo_pending".into(),
        },
    );
    taken.answer(ApprovalDecision::Approved);
    let result = waiting.await.unwrap();
    let out: crate::mcp::schema::SendDraftOut =
        serde_json::from_value(result.structured_content.unwrap()).unwrap();
    assert_eq!(out.status, "undo_pending");
    assert_eq!(out.outbox_id.as_deref(), Some("outbox-recorded"));
    assert!(
        fixture.database.outbox().unwrap().is_empty(),
        "the waiting call never queues a second copy"
    );
    shutdown(client, handle).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn send_approved_after_the_draft_changed_is_voided_and_queues_nothing() {
    let fixture = fixture(None, McpAccessLevel::ReadOrganizeSend);
    fixture.database.adopt_account(VISIBLE).unwrap();
    let revision = seed_draft(&fixture.database, "send-d5", VISIBLE, "friend@example.com");
    let (handle, client) = duplex(fixture.context.clone()).await;
    let peer = client.peer().clone();
    let waiting = tokio::spawn(async move {
        peer.call_tool(CallToolRequestParams::new("send_draft").with_arguments(
            serde_json::Map::from_iter([
                ("draftId".to_string(), serde_json::json!("send-d5")),
                ("expectedRevision".to_string(), serde_json::json!(revision)),
            ]),
        ))
        .await
        .unwrap()
    });
    let pending = wait_for_pending(&fixture.context.approvals, 1).await;
    // The user edits the draft while the sheet is open.
    let mut edited = fixture.database.draft("send-d5").unwrap();
    edited.to = "someone-else@example.com".into();
    edited.revision = revision + 1;
    assert_eq!(
        fixture
            .database
            .update_draft(&mut edited, revision)
            .unwrap(),
        1
    );
    // Send, through the same path the sheet's command takes.
    let taken = fixture.context.approvals.take(&pending[0].id).unwrap();
    let refused = crate::mcp::tools::send::resolve_send_decision(
        &fixture.context.correspondence,
        &fixture.context.approvals,
        taken,
        ApprovalDecision::Approved,
    )
    .await;
    let message = refused.unwrap_err();
    assert!(message.contains("changed"), "{message}");
    let result = waiting.await.unwrap();
    assert_eq!(result.is_error, Some(true));
    assert!(fixture.database.outbox().unwrap().is_empty());
    let status: crate::mcp::schema::GetSendStatusOut = structured(
        &call_json(
            &client,
            "get_send_status",
            serde_json::json!({"approvalId": pending[0].id}),
        )
        .await,
    );
    assert_eq!(status.status, "voided");
    shutdown(client, handle).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn send_draft_times_out_and_get_send_status_reports_awaiting() {
    let approvals = Arc::new(crate::mcp::approval::ApprovalRegistry::with_timeout(
        std::time::Duration::from_millis(50),
    ));
    let fixture = fixture_with_approvals(None, McpAccessLevel::ReadOrganizeSend, approvals);
    fixture
        .context
        .approvals
        .mark_session_approved(&fixture.context.session_id);
    fixture.database.adopt_account(VISIBLE).unwrap();
    seed_draft(&fixture.database, "send-d3", VISIBLE, "friend@example.com");
    let revision = fixture.database.draft("send-d3").unwrap().revision;
    let (handle, client) = duplex(fixture.context.clone()).await;

    let timed_out: crate::mcp::schema::SendDraftOut = structured(
        &call_json(
            &client,
            "send_draft",
            serde_json::json!({"draftId": "send-d3", "expectedRevision": revision}),
        )
        .await,
    );
    assert_eq!(timed_out.status, "awaiting_approval");
    let approval_id = timed_out.approval_id.clone().unwrap();
    // The sheet stays open past the wait; the outbox is still empty.
    assert_eq!(fixture.context.approvals.pending().len(), 1);
    assert!(fixture.database.outbox().unwrap().is_empty());

    let awaiting: crate::mcp::schema::GetSendStatusOut = structured(
        &call_json(
            &client,
            "get_send_status",
            serde_json::json!({"approvalId": approval_id}),
        )
        .await,
    );
    assert_eq!(awaiting.status, "awaiting_approval");
    shutdown(client, handle).await;
    let rows = fixture.database.mcp_activity(20).unwrap();
    assert!(
            rows.iter()
                .any(|row| row.tool_name == "send_draft"
                    && row.outcome == McpActivityOutcome::TimedOut),
            "timeout audited: {rows:?}"
        );
}

const CALENDAR: &str = "calendar@example.com";

fn adopt_calendar(fixture: &Fixture, email: &str) {
    fixture.database.adopt_calendar_account(email).unwrap();
}

fn calendar_deps(fixture: &Fixture) -> crate::mcp::tools::calendar::CalendarDeps {
    crate::mcp::tools::calendar::CalendarDeps {
        auth_config: fixture.context.auth_config.clone(),
        database: fixture.database.clone(),
        recording: None,
        events: None,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn create_with_attendees_waits_and_decline_creates_nothing() {
    let fixture = fixture(None, McpAccessLevel::ReadOrganizeSend);
    adopt_calendar(&fixture, CALENDAR);
    let (handle, client) = duplex(fixture.context.clone()).await;
    let peer = client.peer().clone();
    let waiting = tokio::spawn(async move {
        peer.call_tool(CallToolRequestParams::new("create_event").with_arguments(
            serde_json::Map::from_iter([
                ("title".to_string(), serde_json::json!("Roadmap review")),
                (
                    "start".to_string(),
                    serde_json::json!("2026-09-21T14:00:00Z"),
                ),
                ("end".to_string(), serde_json::json!("2026-09-21T15:00:00Z")),
                (
                    "attendees".to_string(),
                    serde_json::json!(["jane@example.com"]),
                ),
            ]),
        ))
        .await
        .unwrap()
    });
    let pending = wait_for_pending(&fixture.context.approvals, 1).await;
    assert_eq!(pending[0].kind, ApprovalKind::CalendarInvitation);
    assert_eq!(pending[0].tool_name.as_deref(), Some("create_event"));
    // The sheet declines, through the same path the command takes.
    let taken = fixture.context.approvals.take(&pending[0].id).unwrap();
    let deps = calendar_deps(&fixture);
    crate::mcp::tools::calendar::resolve_calendar_decision(
        &deps,
        &fixture.context.approvals,
        taken,
        ApprovalDecision::Declined,
    )
    .await
    .unwrap();
    let result = waiting.await.unwrap();
    let out: crate::mcp::schema::CalendarWriteOut =
        serde_json::from_value(result.structured_content.unwrap()).unwrap();
    assert_eq!(out.status, "declined");
    assert!(out.event.is_none());
    // Nothing was written: no completion carries an event.
    let completion = fixture
        .context
        .approvals
        .calendar_completion(&pending[0].id)
        .unwrap();
    assert_eq!(completion.status, "declined");
    assert!(completion.event.is_none());
    shutdown(client, handle).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn approved_invitation_without_a_credential_writes_nothing() {
    let fixture = fixture(None, McpAccessLevel::ReadOrganizeSend);
    adopt_calendar(&fixture, CALENDAR);
    let (handle, client) = duplex(fixture.context.clone()).await;
    let peer = client.peer().clone();
    let waiting = tokio::spawn(async move {
        peer.call_tool(CallToolRequestParams::new("create_event").with_arguments(
            serde_json::Map::from_iter([
                ("title".to_string(), serde_json::json!("Roadmap review")),
                (
                    "start".to_string(),
                    serde_json::json!("2026-09-21T14:00:00Z"),
                ),
                ("end".to_string(), serde_json::json!("2026-09-21T15:00:00Z")),
                (
                    "attendees".to_string(),
                    serde_json::json!(["jane@example.com"]),
                ),
            ]),
        ))
        .await
        .unwrap()
    });
    let pending = wait_for_pending(&fixture.context.approvals, 1).await;
    // Approve without a Google credential: the decision path
    // cannot write and reports the failure; the waiter gets an
    // error, not a created event.
    let taken = fixture.context.approvals.take(&pending[0].id).unwrap();
    let deps = calendar_deps(&fixture);
    let refused = crate::mcp::tools::calendar::resolve_calendar_decision(
        &deps,
        &fixture.context.approvals,
        taken,
        ApprovalDecision::Approved,
    )
    .await
    .unwrap_err();
    assert!(!refused.is_empty(), "{refused}");
    let result = waiting.await.unwrap();
    assert_eq!(result.is_error, Some(true), "{}", text_of(&result));
    let completion = fixture
        .context
        .approvals
        .calendar_completion(&pending[0].id)
        .unwrap();
    assert_eq!(completion.status, "failed");
    assert!(completion.event.is_none());
    shutdown(client, handle).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn calendar_tools_give_a_clear_error_without_an_account() {
    let fixture = fixture(None, McpAccessLevel::ReadOrganizeSend);
    let (handle, client) = duplex(fixture.context.clone()).await;
    let listed = call_json(
        &client,
        "list_events",
        serde_json::json!({
            "timeMin": "2026-09-21T00:00:00Z",
            "timeMax": "2026-09-22T00:00:00Z",
            "timeZone": "UTC",
        }),
    )
    .await;
    assert_eq!(listed.is_error, Some(true));
    assert!(
        text_of(&listed).contains("Connect a Google Calendar account"),
        "{}",
        text_of(&listed)
    );
    let created = call_json(
        &client,
        "create_event",
        serde_json::json!({
            "title": "Roadmap review",
            "start": "2026-09-21T14:00:00Z",
            "end": "2026-09-21T15:00:00Z",
        }),
    )
    .await;
    assert_eq!(created.is_error, Some(true));
    assert!(
        text_of(&created).contains("Connect a Google Calendar account"),
        "{}",
        text_of(&created)
    );
    shutdown(client, handle).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn calendar_off_hides_tools_and_refuses_calls() {
    let fixture = fixture(None, McpAccessLevel::ReadOrganizeSend);
    fixture.context.settings.write().unwrap().calendar_enabled = false;
    let (handle, client) = duplex(fixture.context.clone()).await;
    let listed: ListToolsResult = client.peer().list_tools(None).await.unwrap();
    let names: Vec<&str> = listed.tools.iter().map(|tool| tool.name.as_ref()).collect();
    for hidden in [
        "list_events",
        "find_availability",
        "create_event",
        "update_event",
        "respond_to_event",
        "list_recordings",
        "get_recording_transcript",
        "get_meeting_context",
        "save_meeting_follow_through",
    ] {
        assert!(!names.contains(&hidden), "{hidden} must be hidden");
    }
    assert!(names.contains(&"list_accounts"));
    let refused = call_json(
        &client,
        "list_events",
        serde_json::json!({
            "timeMin": "2026-09-21T00:00:00Z",
            "timeMax": "2026-09-22T00:00:00Z",
            "timeZone": "UTC",
        }),
    )
    .await;
    assert_eq!(refused.is_error, Some(true));
    assert!(
        text_of(&refused).contains("turned off in Settings"),
        "{}",
        text_of(&refused)
    );
    for tool in [
        "list_recordings",
        "get_recording_transcript",
        "get_meeting_context",
        "save_meeting_follow_through",
    ] {
        let refused = call_json(&client, tool, serde_json::json!({})).await;
        assert_eq!(
            refused.is_error,
            Some(true),
            "{tool} must refuse while the calendar feature is off"
        );
        assert!(
            text_of(&refused).contains("turned off in Settings"),
            "{}: {}",
            tool,
            text_of(&refused)
        );
    }
    shutdown(client, handle).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn calendar_tools_refuse_below_their_access_level() {
    let organize = fixture(None, McpAccessLevel::ReadOrganize);
    adopt_calendar(&organize, CALENDAR);
    let (handle, client) = duplex(organize.context.clone()).await;
    // Inviting needs the send level.
    let refused = call_json(
        &client,
        "create_event",
        serde_json::json!({
            "title": "Roadmap review",
            "start": "2026-09-21T14:00:00Z",
            "end": "2026-09-21T15:00:00Z",
            "attendees": ["jane@example.com"],
        }),
    )
    .await;
    assert_eq!(refused.is_error, Some(true));
    assert!(
        text_of(&refused).contains("read_organize_send"),
        "{}",
        text_of(&refused)
    );
    // An RSVP needs the organize level.
    let refused = call_json(
        &client,
        "respond_to_event",
        serde_json::json!({"eventId": "primary:abc", "response": "accepted"}),
    )
    .await;
    assert_eq!(refused.is_error, Some(true));
    shutdown(client, handle).await;

    let read_only = fixture(None, McpAccessLevel::ReadOnly);
    adopt_calendar(&read_only, CALENDAR);
    let (handle, client) = duplex(read_only.context.clone()).await;
    // A private create still needs the organize level.
    let refused = call_json(
        &client,
        "create_event",
        serde_json::json!({
            "title": "Roadmap review",
            "start": "2026-09-21T14:00:00Z",
            "end": "2026-09-21T15:00:00Z",
        }),
    )
    .await;
    assert_eq!(refused.is_error, Some(true));
    // Reading passes the gate and then fails for the missing
    // credential, proving the level was not the blocker.
    let read = call_json(
        &client,
        "list_events",
        serde_json::json!({
            "timeMin": "2026-09-21T00:00:00Z",
            "timeMax": "2026-09-22T00:00:00Z",
            "timeZone": "UTC",
        }),
    )
    .await;
    assert_eq!(read.is_error, Some(true));
    assert!(!text_of(&read).contains("set to"), "{}", text_of(&read));
    shutdown(client, handle).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn calendar_update_without_a_credential_fails_before_any_sheet() {
    let fixture = fixture(None, McpAccessLevel::ReadOrganizeSend);
    adopt_calendar(&fixture, CALENDAR);
    let (handle, client) = duplex(fixture.context.clone()).await;
    let result = call_json(
        &client,
        "update_event",
        serde_json::json!({
            "eventId": "primary:abc",
            "title": "Roadmap review v2",
            "start": "2026-09-21T14:00:00Z",
            "end": "2026-09-21T15:00:00Z",
        }),
    )
    .await;
    assert_eq!(result.is_error, Some(true), "{}", text_of(&result));
    assert!(
        fixture.context.approvals.pending().is_empty(),
        "no sheet opens without a credential"
    );
    shutdown(client, handle).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn prompts_answer_without_a_client_approval() {
    // No stored decision: an undecided client can still list and
    // get prompts (the tools they name stay gated).
    let fixture = fixture_with_approvals(
        None,
        McpAccessLevel::ReadOrganize,
        Arc::new(ApprovalRegistry::new()),
    );
    let (handle, client) = duplex(fixture.context.clone()).await;
    let listed: ListPromptsResult = client.peer().list_prompts(None).await.unwrap();
    let names: Vec<&str> = listed
        .prompts
        .iter()
        .map(|prompt| prompt.name.as_str())
        .collect();
    assert_eq!(names, ["morning_briefing", "end_of_day", "prepare_meeting"]);
    let brief: GetPromptResponse = client
        .peer()
        .get_prompt_once(GetPromptRequestParams::new("morning_briefing"))
        .await
        .unwrap();
    match brief {
        GetPromptResponse::Complete(result) => {
            assert_eq!(result.messages.len(), 1);
            match &result.messages[0].content {
                ContentBlock::Text(text) => {
                    assert!(text.text.contains("get_today"));
                }
                other => panic!("expected text content, got {other:?}"),
            }
        }
        other => panic!("expected a complete prompt response, got {other:?}"),
    }
    let assembled = client
        .peer()
        .get_prompt_once(
            GetPromptRequestParams::new("prepare_meeting").with_arguments(
                serde_json::Map::from_iter([(
                    "eventId".to_string(),
                    serde_json::json!("primary:abc"),
                )]),
            ),
        )
        .await
        .unwrap();
    match assembled {
        GetPromptResponse::Complete(result) => {
            assert_eq!(result.messages.len(), 1);
            match &result.messages[0].content {
                ContentBlock::Text(text) => {
                    assert!(text.text.contains("primary:abc"));
                }
                other => panic!("expected text content, got {other:?}"),
            }
        }
        other => panic!("expected prompt content, got {other:?}"),
    }
    let missing = client
        .peer()
        .get_prompt_once(GetPromptRequestParams::new("prepare_meeting"))
        .await;
    assert!(missing.is_err(), "prepare_meeting needs an eventId");
    let unknown = client
        .peer()
        .get_prompt_once(GetPromptRequestParams::new("nope"))
        .await;
    assert!(unknown.is_err(), "unknown prompts are refused");
    shutdown(client, handle).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn send_tools_refuse_below_send_level_and_for_hidden_accounts() {
    let mut visible = BTreeSet::new();
    visible.insert(VISIBLE.to_string());
    let fixture = fixture(Some(visible), McpAccessLevel::ReadOrganize);
    fixture.database.adopt_account(VISIBLE).unwrap();
    fixture.database.adopt_account(HIDDEN).unwrap();
    seed_draft(
        &fixture.database,
        "send-hidden",
        HIDDEN,
        "friend@example.com",
    );
    let hidden_revision = fixture.database.draft("send-hidden").unwrap().revision;
    let (handle, client) = duplex(fixture.context.clone()).await;
    for args in [
        serde_json::json!({"draftId": "send-hidden", "expectedRevision": hidden_revision}),
        serde_json::json!({}),
    ] {
        let refused = call_json(&client, "send_draft", args).await;
        assert_eq!(refused.is_error, Some(true));
        assert!(
            text_of(&refused).contains("read_organize"),
            "{}",
            text_of(&refused)
        );
    }
    let refused = call_json(&client, "get_send_status", serde_json::json!({})).await;
    assert_eq!(refused.is_error, Some(true));
    let refused = call_json(&client, "cancel_send", serde_json::json!({})).await;
    assert_eq!(refused.is_error, Some(true));
    assert!(fixture.database.outbox().unwrap().is_empty());
    shutdown(client, handle).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn tasks_create_list_update_and_stay_on_visible_accounts() {
    let mut visible = BTreeSet::new();
    visible.insert(VISIBLE.to_string());
    let fixture = fixture(Some(visible), McpAccessLevel::ReadOrganize);
    fixture.database.adopt_account(VISIBLE).unwrap();
    fixture.database.adopt_account(HIDDEN).unwrap();
    let (handle, client) = duplex(fixture.context.clone()).await;

    let created: crate::mcp::schema::CreateTaskOut = structured(
        &call_json(
            &client,
            "create_task",
            serde_json::json!({"accountId": VISIBLE, "title": "MCP task"}),
        )
        .await,
    );
    assert_eq!(created.task.title, "MCP task");
    assert_eq!(created.task.status, "open");

    let listed: crate::mcp::schema::ListTasksOut =
        structured(&call_json(&client, "list_tasks", serde_json::json!({})).await);
    assert_eq!(listed.tasks.len(), 1);
    assert_eq!(listed.tasks[0].id, created.task.id);

    let updated: crate::mcp::schema::UpdateTaskOut = structured(
            &call_json(
                &client,
                "update_task",
                serde_json::json!({"taskId": created.task.id, "title": "Renamed", "status": "completed"}),
            )
            .await,
        );
    assert_eq!(updated.task.title, "Renamed");
    assert_eq!(updated.task.status, "completed");

    let done: crate::mcp::schema::ListTasksOut = structured(
        &call_json(
            &client,
            "list_tasks",
            serde_json::json!({"status": "completed"}),
        )
        .await,
    );
    assert_eq!(done.tasks.len(), 1);
    assert_eq!(done.tasks[0].id, created.task.id);

    // Hidden accounts are refused, and their tasks never list.
    let refused = call_json(
        &client,
        "create_task",
        serde_json::json!({"accountId": HIDDEN, "title": "Secret"}),
    )
    .await;
    assert_eq!(refused.is_error, Some(true));
    assert!(
        text_of(&refused).contains("not visible"),
        "{}",
        text_of(&refused)
    );
    let refused = call_json(
        &client,
        "list_tasks",
        serde_json::json!({"accountId": HIDDEN}),
    )
    .await;
    assert_eq!(refused.is_error, Some(true));
    shutdown(client, handle).await;
}

fn seed_task_row(
    database: &crate::db::Database,
    account: &str,
    title: &str,
) -> crate::models::ThreadTask {
    database
        .create_task(&crate::models::CreateTaskRequest {
            account_id: account.into(),
            thread_id: None,
            source_message_id: None,
            subject_snapshot: None,
            title: title.into(),
            notes: None,
            kind: "action".into(),
            due_kind: "date".into(),
            due_value: Some("2020-01-01".into()),
            time_zone: None,
            repeat_interval_days: None,
            evidence_text: None,
            goal_id: None,
        })
        .unwrap()
}

#[test]
fn task_owner_ids_keep_the_mail_spelling_and_filter_without_case() {
    let mail = vec!["You@Example.com".to_string()];
    let calendar = vec!["you@example.com".to_string(), "cal@example.com".to_string()];
    let owners = task_owner_ids(&mail, &calendar);
    assert_eq!(owners, ["You@Example.com", "cal@example.com"]);
    // No stored selection: every owner is visible.
    let settings = McpSettings::default();
    assert_eq!(filter_visible_task_owners(&settings, &owners), owners);
    // A stored selection matches without regard to case.
    let mut visible = BTreeSet::new();
    visible.insert("CAL@EXAMPLE.COM".to_string());
    let settings = McpSettings {
        visible_accounts: Some(visible),
        ..Default::default()
    };
    assert_eq!(
        filter_visible_task_owners(&settings, &owners),
        ["cal@example.com"]
    );
    assert_eq!(
        canonical_task_owner(&owners, "CAL@example.com"),
        Some("cal@example.com")
    );
    assert_eq!(canonical_task_owner(&owners, "other@example.com"), None);
}

#[tokio::test(flavor = "multi_thread")]
async fn calendar_owner_tasks_work_when_everything_is_visible() {
    let fixture = fixture(None, McpAccessLevel::ReadOrganize);
    fixture.database.adopt_account(VISIBLE).unwrap();
    fixture
        .database
        .adopt_calendar_account(CALENDAR_OWNER)
        .unwrap();
    let (handle, client) = duplex(fixture.context.clone()).await;

    let created: crate::mcp::schema::CreateTaskOut = structured(
            &call_json(
                &client,
                "create_task",
                serde_json::json!({"accountId": CALENDAR_OWNER, "title": "Calendar task", "dueKind": "date", "dueValue": "2020-01-01"}),
            )
            .await,
        );
    assert_eq!(created.task.account_id, CALENDAR_OWNER);

    let listed: crate::mcp::schema::ListTasksOut = structured(
        &call_json(
            &client,
            "list_tasks",
            serde_json::json!({"accountId": CALENDAR_OWNER}),
        )
        .await,
    );
    assert_eq!(listed.tasks.len(), 1);
    assert_eq!(listed.tasks[0].id, created.task.id);

    let updated: crate::mcp::schema::UpdateTaskOut = structured(
        &call_json(
            &client,
            "update_task",
            serde_json::json!({"taskId": created.task.id, "title": "Renamed calendar task"}),
        )
        .await,
    );
    assert_eq!(updated.task.title, "Renamed calendar task");
    assert_eq!(updated.task.account_id, CALENDAR_OWNER);

    // An explicit calendar-only address answers its due tasks with
    // empty mail and promise sections instead of refusing.
    let today: crate::mcp::schema::GetTodayOut = structured(
        &call_json(
            &client,
            "get_today",
            serde_json::json!({"accountId": CALENDAR_OWNER}),
        )
        .await,
    );
    assert!(today.today.is_empty());
    assert!(today.open_promises.is_empty());
    assert_eq!(today.due_tasks.len(), 1);
    assert_eq!(today.due_tasks[0].id, created.task.id);

    // Unscoped, the calendar owner's due tasks are included too.
    let today: crate::mcp::schema::GetTodayOut =
        structured(&call_json(&client, "get_today", serde_json::json!({})).await);
    assert!(today
        .due_tasks
        .iter()
        .any(|task| task.id == created.task.id));
    shutdown(client, handle).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn calendar_owner_tasks_refuse_when_only_the_mail_account_is_visible() {
    let mut visible = BTreeSet::new();
    visible.insert(VISIBLE.to_string());
    let fixture = fixture(Some(visible), McpAccessLevel::ReadOrganize);
    fixture.database.adopt_account(VISIBLE).unwrap();
    fixture
        .database
        .adopt_calendar_account(CALENDAR_OWNER)
        .unwrap();
    let seeded = seed_task_row(&fixture.database, CALENDAR_OWNER, "Seeded calendar task");
    let (handle, client) = duplex(fixture.context.clone()).await;

    for (tool, args) in [
        (
            "create_task",
            serde_json::json!({"accountId": CALENDAR_OWNER, "title": "Nope"}),
        ),
        (
            "list_tasks",
            serde_json::json!({"accountId": CALENDAR_OWNER}),
        ),
        (
            "update_task",
            serde_json::json!({"taskId": seeded.id, "title": "Nope"}),
        ),
        (
            "get_today",
            serde_json::json!({"accountId": CALENDAR_OWNER}),
        ),
    ] {
        let refused = call_json(&client, tool, args).await;
        assert_eq!(
            refused.is_error,
            Some(true),
            "{tool} must refuse a hidden calendar owner: {:?}",
            text_of(&refused)
        );
    }
    let listed: crate::mcp::schema::ListTasksOut =
        structured(&call_json(&client, "list_tasks", serde_json::json!({})).await);
    assert!(
        listed.tasks.iter().all(|task| task.id != seeded.id),
        "hidden calendar task must not list"
    );
    shutdown(client, handle).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn calendar_owner_tasks_allowed_when_mail_and_calendar_are_visible() {
    let mut visible = BTreeSet::new();
    visible.insert(VISIBLE.to_string());
    visible.insert(CALENDAR_OWNER.to_string());
    let fixture = fixture(Some(visible), McpAccessLevel::ReadOrganize);
    fixture.database.adopt_account(VISIBLE).unwrap();
    fixture
        .database
        .adopt_calendar_account(CALENDAR_OWNER)
        .unwrap();
    let (handle, client) = duplex(fixture.context.clone()).await;

    let created: crate::mcp::schema::CreateTaskOut = structured(
        &call_json(
            &client,
            "create_task",
            serde_json::json!({"accountId": CALENDAR_OWNER, "title": "Allowed calendar task"}),
        )
        .await,
    );
    assert_eq!(created.task.account_id, CALENDAR_OWNER);
    let listed: crate::mcp::schema::ListTasksOut = structured(
        &call_json(
            &client,
            "list_tasks",
            serde_json::json!({"accountId": CALENDAR_OWNER}),
        )
        .await,
    );
    assert_eq!(listed.tasks.len(), 1);
    shutdown(client, handle).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn task_owner_matching_is_case_insensitive_and_stores_the_canonical_spelling() {
    let fixture = fixture(None, McpAccessLevel::ReadOrganize);
    fixture.database.adopt_account(VISIBLE).unwrap();
    fixture
        .database
        .adopt_calendar_account(CALENDAR_OWNER)
        .unwrap();
    let goal = fixture
        .database
        .create_goal(&crate::models::CreateGoalRequest {
            account_id: CALENDAR_OWNER.into(),
            title: "Calendar goal".into(),
            notes: None,
            horizon: "quarter".into(),
            period: "2026-Q4".into(),
            parent_goal_id: None,
        })
        .unwrap();
    let (handle, client) = duplex(fixture.context.clone()).await;

    // A differently-cased owner resolves to the canonical spelling,
    // so the exact-match goal link accepts the write.
    let created: crate::mcp::schema::CreateTaskOut = structured(
            &call_json(
                &client,
                "create_task",
                serde_json::json!({"accountId": "CAL@EXAMPLE.COM", "title": "Cased calendar task", "goalId": goal.id, "dueKind": "date", "dueValue": "2020-01-01"}),
            )
            .await,
        );
    assert_eq!(created.task.account_id, CALENDAR_OWNER);
    assert_eq!(created.task.goal_id.as_deref(), Some(goal.id.as_str()));

    let mail_created: crate::mcp::schema::CreateTaskOut = structured(
        &call_json(
            &client,
            "create_task",
            serde_json::json!({"accountId": "YOU@EXAMPLE.COM", "title": "Cased mail task"}),
        )
        .await,
    );
    assert_eq!(mail_created.task.account_id, VISIBLE);

    let listed: crate::mcp::schema::ListTasksOut = structured(
        &call_json(
            &client,
            "list_tasks",
            serde_json::json!({"accountId": "Cal@Example.Com"}),
        )
        .await,
    );
    assert_eq!(listed.tasks.len(), 1);
    assert_eq!(listed.tasks[0].id, created.task.id);

    let today: crate::mcp::schema::GetTodayOut = structured(
        &call_json(
            &client,
            "get_today",
            serde_json::json!({"accountId": "CAL@EXAMPLE.COM"}),
        )
        .await,
    );
    assert!(today
        .due_tasks
        .iter()
        .any(|task| task.id == created.task.id));
    shutdown(client, handle).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn calendar_owner_is_not_a_mail_account_for_mail_tools() {
    let fixture = fixture(None, McpAccessLevel::ReadOrganizeSend);
    fixture.database.adopt_account(VISIBLE).unwrap();
    fixture
        .database
        .adopt_calendar_account(CALENDAR_OWNER)
        .unwrap();
    let revision = seed_draft(
        &fixture.database,
        "send-cal",
        CALENDAR_OWNER,
        "friend@example.com",
    );
    let (handle, client) = duplex(fixture.context.clone()).await;

    let accounts: crate::mcp::schema::ListAccountsOut =
        structured(&call_json(&client, "list_accounts", serde_json::json!({})).await);
    let emails: Vec<&str> = accounts
        .accounts
        .iter()
        .map(|account| account.email.as_str())
        .collect();
    assert!(emails.contains(&VISIBLE), "mail account listed: {emails:?}");
    assert!(
        !emails.contains(&CALENDAR_OWNER),
        "calendar owner must not list as a mail account: {emails:?}"
    );

    let searched = call_json(
        &client,
        "search_threads",
        serde_json::json!({"query": "x", "accountId": CALENDAR_OWNER}),
    )
    .await;
    assert_eq!(
        searched.is_error,
        Some(true),
        "mail search must refuse a calendar address: {:?}",
        text_of(&searched)
    );

    let drafted = call_json(
        &client,
        "create_draft",
        serde_json::json!({"mode": "new", "accountId": CALENDAR_OWNER, "to": "friend@example.com"}),
    )
    .await;
    assert_eq!(drafted.is_error, Some(true));
    assert!(
        text_of(&drafted).contains("not visible"),
        "{}",
        text_of(&drafted)
    );

    let sent = call_json(
        &client,
        "send_draft",
        serde_json::json!({"draftId": "send-cal", "expectedRevision": revision}),
    )
    .await;
    assert_eq!(sent.is_error, Some(true));
    assert!(text_of(&sent).contains("not visible"), "{}", text_of(&sent));
    assert!(fixture.database.outbox().unwrap().is_empty());
    shutdown(client, handle).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn needs_reauth_calendar_account_is_not_a_task_owner() {
    let fixture = fixture(None, McpAccessLevel::ReadOrganize);
    fixture
        .database
        .adopt_calendar_account(CALENDAR_OWNER)
        .unwrap();
    fixture
        .database
        .disconnect_calendar_account_locally(CALENDAR_OWNER)
        .unwrap();
    let (handle, client) = duplex(fixture.context.clone()).await;
    let refused = call_json(
        &client,
        "create_task",
        serde_json::json!({"accountId": CALENDAR_OWNER, "title": "Nope"}),
    )
    .await;
    assert_eq!(refused.is_error, Some(true));
    assert!(
        text_of(&refused).contains("not visible"),
        "{}",
        text_of(&refused)
    );
    shutdown(client, handle).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn notes_exclude_from_ai_never_appear() {
    let fixture = fixture(None, McpAccessLevel::ReadOrganize);
    let kept = fixture
        .database
        .create_note("Plan", "zebra quorum packing")
        .unwrap();
    let secret = fixture
        .database
        .create_note("Secret", "zebra quorum")
        .unwrap();
    fixture
        .database
        .set_note_exclude_from_ai(&secret.id, true)
        .unwrap();
    let same_word = fixture
        .database
        .create_note("Warehouse", "zebra quorum again")
        .unwrap();
    let (handle, client) = duplex(fixture.context.clone()).await;

    let found: crate::mcp::schema::SearchNotesOut = structured(
        &call_json(
            &client,
            "search_notes",
            serde_json::json!({"query": "zebra"}),
        )
        .await,
    );
    let ids: Vec<&str> = found.notes.iter().map(|hit| hit.id.as_str()).collect();
    assert!(ids.contains(&kept.id.as_str()));
    assert!(ids.contains(&same_word.id.as_str()));
    assert!(
        !ids.contains(&secret.id.as_str()),
        "excluded note leaked: {ids:?}"
    );

    let refused = call_json(
        &client,
        "get_note",
        serde_json::json!({"noteId": secret.id}),
    )
    .await;
    assert_eq!(refused.is_error, Some(true));
    assert!(
        text_of(&refused).contains("not found"),
        "{}",
        text_of(&refused)
    );

    let detail: crate::mcp::schema::GetNoteOut =
        structured(&call_json(&client, "get_note", serde_json::json!({"noteId": kept.id})).await);
    assert_eq!(detail.note.title, "Plan");
    shutdown(client, handle).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn contacts_search_and_today_shape() {
    let fixture = fixture(None, McpAccessLevel::ReadOrganize);
    fixture.database.adopt_account(VISIBLE).unwrap();
    fixture
        .database
        .save_contact_profile(&crate::models::SaveContactRequest {
            id: None,
            display_name: Some("Ada Lovelace".into()),
            role: None,
            company: None,
            phone: None,
            location: None,
            bio: None,
            notes: None,
            links: vec![],
            photo_data: None,
            favorite: false,
            addresses: vec!["ada@example.com".into()],
            birthday: None,
            keep_in_touch: None,
            time_zone: None,
        })
        .unwrap();
    let mut today_message = mail_message("tm1", "today-1", "2026-03-05T14:15:00Z", "today body");
    today_message.labels = vec!["INBOX".into(), "UNREAD".into()];
    let thread = seed_thread(&fixture.database, VISIBLE, "today-1", vec![today_message]);
    let (handle, client) = duplex(fixture.context.clone()).await;

    let found: crate::mcp::schema::SearchContactsOut = structured(
        &call_json(
            &client,
            "search_contacts",
            serde_json::json!({"query": "ada"}),
        )
        .await,
    );
    assert_eq!(found.contacts.len(), 1);
    assert_eq!(
        found.contacts[0].display_name.as_deref(),
        Some("Ada Lovelace")
    );

    let today: crate::mcp::schema::GetTodayOut =
        structured(&call_json(&client, "get_today", serde_json::json!({})).await);
    let ids: Vec<&str> = today.today.iter().map(|t| t.id.as_str()).collect();
    assert!(
        ids.contains(&thread.as_str()),
        "seeded thread in Today: {ids:?}"
    );
    assert!(today.open_promises.is_empty());
    assert!(today.due_tasks.is_empty());

    let promises: crate::mcp::schema::ListOpenPromisesOut =
        structured(&call_json(&client, "list_open_promises", serde_json::json!({})).await);
    assert!(promises.promises.is_empty());
    shutdown(client, handle).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn workspace_toggles_refuse_their_tools() {
    let fixture = fixture(None, McpAccessLevel::ReadOrganize);
    fixture.database.adopt_account(VISIBLE).unwrap();
    fixture.context.settings.write().unwrap().tasks_enabled = false;
    fixture.context.settings.write().unwrap().notes_enabled = false;
    fixture.context.settings.write().unwrap().contacts_enabled = false;
    let (handle, client) = duplex(fixture.context.clone()).await;
    for (tool, args) in [
        ("list_tasks", serde_json::json!({})),
        ("create_task", serde_json::json!({"title": "x"})),
        ("update_task", serde_json::json!({"taskId": "t"})),
        ("search_notes", serde_json::json!({"query": "x"})),
        ("get_note", serde_json::json!({"noteId": "n"})),
        ("search_contacts", serde_json::json!({"query": "x"})),
    ] {
        let refused = call_json(&client, tool, args).await;
        assert_eq!(
            refused.is_error,
            Some(true),
            "{tool} must refuse when toggled off"
        );
    }
    // Promises and Today still answer (mail-derived).
    let today = call_json(&client, "get_today", serde_json::json!({})).await;
    assert_ne!(today.is_error, Some(true));
    shutdown(client, handle).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn read_only_refuses_task_writes_but_reads() {
    let fixture = fixture(None, McpAccessLevel::ReadOnly);
    fixture.database.adopt_account(VISIBLE).unwrap();
    let (handle, client) = duplex(fixture.context.clone()).await;
    for (tool, args) in [
        ("create_task", serde_json::json!({"title": "x"})),
        (
            "update_task",
            serde_json::json!({"taskId": "t", "status": "completed"}),
        ),
    ] {
        let refused = call_json(&client, tool, args).await;
        assert_eq!(
            refused.is_error,
            Some(true),
            "{tool} must refuse at read_only"
        );
        assert!(
            text_of(&refused).contains("read_only"),
            "{}",
            text_of(&refused)
        );
    }
    let listed: crate::mcp::schema::ListTasksOut =
        structured(&call_json(&client, "list_tasks", serde_json::json!({})).await);
    assert!(listed.tasks.is_empty());
    shutdown(client, handle).await;
}

/// Mints a token in `database` and returns the raw secret plus the
/// grant the host would verify it to.
fn mint_token(
    database: &crate::db::Database,
    label: &str,
    access: McpAccessLevel,
    visible: Option<&BTreeSet<String>>,
) -> (String, crate::db::mcp::VerifiedMcpToken) {
    let created = database.create_mcp_token(label, access, visible).unwrap();
    let verified = database
        .verify_mcp_token(&created.raw_token)
        .unwrap()
        .expect("a fresh token verifies");
    (created.raw_token, verified)
}

fn set_session_auth(context: &ToolContext, auth: SessionAuth) {
    *context.session_auth.write().unwrap() = auth;
}

fn set_headless(context: &mut ToolContext) {
    context.events = Some(Arc::new(crate::runtime_events::BroadcastEventSink::new())
        as Arc<dyn crate::runtime_events::AppEventSink>);
}

fn token_digest_hex(raw: &str) -> String {
    use sha2::Digest as _;
    hex::encode(sha2::Sha256::digest(raw.as_bytes()))
}

/// A tool call that must answer at once (never wait out an approval
/// timeout), failing the test if it does not.
async fn call_fast(
    client: &RunningService<RoleClient, ()>,
    name: &'static str,
    args: serde_json::Value,
) -> CallToolResult {
    tokio::time::timeout(Duration::from_secs(5), call_json(client, name, args))
        .await
        .expect("the call must fail or answer fast, not wait for approval")
}

#[tokio::test(flavor = "multi_thread")]
async fn read_only_token_reads_without_approval_and_refuses_writes() {
    // The global level is the highest so the token cap alone binds.
    let fixture = fixture_with_approvals(
        None,
        McpAccessLevel::ReadOrganizeSend,
        Arc::new(ApprovalRegistry::new()),
    );
    let (raw, grant) = mint_token(&fixture.database, "laptop", McpAccessLevel::ReadOnly, None);
    set_session_auth(&fixture.context, SessionAuth::Token(grant));
    let thread = seed_thread(
        &fixture.database,
        VISIBLE,
        "token-ro-1",
        vec![mail_message(
            "tro1",
            "token-ro-1",
            "2026-03-05T14:15:00Z",
            "token read body",
        )],
    );
    let (handle, client) = duplex(fixture.context.clone()).await;

    let accounts: crate::mcp::schema::ListAccountsOut =
        structured(&call_fast(&client, "list_accounts", serde_json::json!({})).await);
    assert!(
        accounts
            .accounts
            .iter()
            .any(|account| account.email == VISIBLE),
        "read_only token lists accounts without approval: {accounts:?}"
    );
    assert!(
        fixture.context.approvals.pending().is_empty(),
        "a token session must never enroll a GUI approval"
    );

    let refused = call_fast(
        &client,
        "update_threads",
        serde_json::json!({"threadIds": [thread.clone()], "archive": true}),
    )
    .await;
    assert_eq!(refused.is_error, Some(true), "{}", text_of(&refused));
    assert!(
        text_of(&refused).contains("read_only"),
        "the token cap binds: {}",
        text_of(&refused)
    );
    assert!(
        fixture.context.approvals.pending().is_empty(),
        "a refused token write enrolls nothing"
    );
    assert!(
        !fixture
            .database
            .get_thread(&thread)
            .unwrap()
            .thread
            .archived,
        "the refused write changed nothing"
    );
    shutdown(client, handle).await;

    // Audit rows record the token label only — never the raw secret
    // or its SHA-256 hash.
    let digest = token_digest_hex(&raw);
    let rows = fixture.database.mcp_activity(20).unwrap();
    assert!(
        rows.iter().any(|row| row.tool_name == "list_accounts"
            && row.outcome == McpActivityOutcome::Ok
            && row.client_name == "token:laptop"),
        "token read audited by label: {rows:?}"
    );
    for row in &rows {
        assert_eq!(row.client_name, "token:laptop", "{row:?}");
        let serialized = serde_json::to_string(row).unwrap();
        assert!(!serialized.contains(&raw), "audit leaked the raw token");
        assert!(!serialized.contains(&digest), "audit leaked the token hash");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn read_organize_token_organizes_and_drafts_but_send_and_invite_fail_fast() {
    let fixture = fixture_with_approvals(
        None,
        McpAccessLevel::ReadOrganizeSend,
        Arc::new(ApprovalRegistry::new()),
    );
    let (raw, grant) = mint_token(
        &fixture.database,
        "worker",
        McpAccessLevel::ReadOrganize,
        None,
    );
    let token_id = grant.id.clone();
    set_session_auth(&fixture.context, SessionAuth::Token(grant));
    let thread = seed_thread(
        &fixture.database,
        VISIBLE,
        "token-org-1",
        vec![mail_message(
            "torg1",
            "token-org-1",
            "2026-03-05T14:15:00Z",
            "token organize body",
        )],
    );
    let revision = seed_draft(
        &fixture.database,
        "token-send-1",
        VISIBLE,
        "friend@example.com",
    );
    adopt_calendar(&fixture, CALENDAR);
    let (handle, client) = duplex(fixture.context.clone()).await;

    // Organize and draft creation run without any approval.
    let updated: crate::mcp::schema::UpdateThreadsOut = structured(
        &call_fast(
            &client,
            "update_threads",
            serde_json::json!({"threadIds": [thread.clone()], "archive": true}),
        )
        .await,
    );
    assert_eq!(updated.updated, vec![thread.clone()]);
    assert!(
        fixture
            .database
            .get_thread(&thread)
            .unwrap()
            .thread
            .archived
    );
    let drafted = call_fast(
        &client,
        "create_draft",
        serde_json::json!({
            "mode": "new",
            "accountId": VISIBLE,
            "to": "friend@example.com",
            "subject": "Token draft",
            "body": "Drafted by token",
        }),
    )
    .await;
    assert_ok(&drafted);

    // Sends stay approval-only: a token can never send, and the
    // refusal is immediate with nothing enrolled or queued.
    let send = call_fast(
        &client,
        "send_draft",
        serde_json::json!({"draftId": "token-send-1", "expectedRevision": revision}),
    )
    .await;
    assert_eq!(send.is_error, Some(true), "{}", text_of(&send));
    assert!(fixture.context.approvals.pending().is_empty());
    assert!(
        fixture.database.outbox().unwrap().is_empty(),
        "a token send queues nothing"
    );

    // Attendee-emailing event creation likewise fails fast.
    let invite = call_fast(
        &client,
        "create_event",
        serde_json::json!({
            "title": "Roadmap review",
            "start": "2026-09-21T14:00:00Z",
            "end": "2026-09-21T15:00:00Z",
            "attendees": ["jane@example.com"],
        }),
    )
    .await;
    assert_eq!(invite.is_error, Some(true), "{}", text_of(&invite));
    assert!(
        fixture.context.approvals.pending().is_empty(),
        "a token invitation enrolls nothing"
    );
    shutdown(client, handle).await;

    let digest = token_digest_hex(&raw);
    let rows = fixture.database.mcp_activity(20).unwrap();
    assert!(
        rows.iter()
            .any(|row| row.client_name == "token:worker" && row.tool_name == "update_threads"),
        "token organize audited by label: {rows:?}"
    );
    assert!(
        rows.iter().any(|row| row.client_name == "token:worker"
            && row.tool_name == "send_draft"
            && row.outcome == McpActivityOutcome::Refused),
        "the refused token send is audited: {rows:?}"
    );
    for row in &rows {
        let serialized = serde_json::to_string(row).unwrap();
        assert!(!serialized.contains(&raw), "audit leaked the raw token");
        assert!(!serialized.contains(&digest), "audit leaked the token hash");
        assert!(!serialized.contains(&token_id), "audit leaked the token id");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn token_scoping_intersects_global_visibility() {
    let fixture = fixture_with_approvals(
        None,
        McpAccessLevel::ReadOrganizeSend,
        Arc::new(ApprovalRegistry::new()),
    );
    seed_thread(
        &fixture.database,
        VISIBLE,
        "scope-visible",
        vec![mail_message(
            "sv1",
            "scope-visible",
            "2026-03-05T14:15:00Z",
            "visible body",
        )],
    );
    let hidden_thread = seed_thread(
        &fixture.database,
        HIDDEN,
        "scope-hidden",
        vec![mail_message(
            "sh1",
            "scope-hidden",
            "2026-03-05T14:15:00Z",
            "hidden body",
        )],
    );
    adopt_calendar(&fixture, CALENDAR_OWNER);
    let mut token_visible = BTreeSet::new();
    token_visible.insert(VISIBLE.to_string());
    let (_raw, grant) = mint_token(
        &fixture.database,
        "scoped",
        McpAccessLevel::ReadOrganize,
        Some(&token_visible),
    );
    set_session_auth(&fixture.context, SessionAuth::Token(grant.clone()));
    let (handle, client) = duplex(fixture.context.clone()).await;

    // The token grant hides HIDDEN (and the calendar owner) even
    // though the global selection shows everything.
    let accounts: crate::mcp::schema::ListAccountsOut =
        structured(&call_json(&client, "list_accounts", serde_json::json!({})).await);
    let emails: Vec<&str> = accounts
        .accounts
        .iter()
        .map(|account| account.email.as_str())
        .collect();
    assert_eq!(emails, vec![VISIBLE], "token scope lists only its account");
    let denied = call_json(
        &client,
        "get_thread",
        serde_json::json!({"threadId": hidden_thread}),
    )
    .await;
    assert_eq!(denied.is_error, Some(true), "outside the token scope");
    assert_eq!(
        fixture.context.visible_task_owner_ids().await,
        vec![VISIBLE.to_string()],
        "task owners intersect the token scope too"
    );

    // The intersection binds both ways: a global selection that
    // excludes the token's account empties the visible list.
    fixture.context.settings.write().unwrap().visible_accounts =
        Some([HIDDEN.to_string()].into_iter().collect());
    let accounts: crate::mcp::schema::ListAccountsOut =
        structured(&call_json(&client, "list_accounts", serde_json::json!({})).await);
    assert!(
        accounts.accounts.is_empty(),
        "global and token selections intersect to nothing: {accounts:?}"
    );
    fixture.context.settings.write().unwrap().visible_accounts = None;

    // Task-owner matching ignores case while keeping the stored
    // (calendar) spelling.
    let mut upper = grant.clone();
    upper.visible_accounts = Some(["CAL@EXAMPLE.COM".to_string()].into_iter().collect());
    set_session_auth(&fixture.context, SessionAuth::Token(upper));
    assert_eq!(
        fixture.context.visible_task_owner_ids().await,
        vec![CALENDAR_OWNER.to_string()]
    );
    shutdown(client, handle).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn lowering_global_access_restricts_a_live_token_immediately() {
    let fixture = fixture_with_approvals(
        None,
        McpAccessLevel::ReadOrganizeSend,
        Arc::new(ApprovalRegistry::new()),
    );
    let (_raw, grant) = mint_token(
        &fixture.database,
        "live",
        McpAccessLevel::ReadOrganize,
        None,
    );
    set_session_auth(&fixture.context, SessionAuth::Token(grant));
    let first = seed_thread(
        &fixture.database,
        VISIBLE,
        "live-1",
        vec![mail_message(
            "l1",
            "live-1",
            "2026-03-05T14:15:00Z",
            "live lowering one",
        )],
    );
    let second = seed_thread(
        &fixture.database,
        VISIBLE,
        "live-2",
        vec![mail_message(
            "l2",
            "live-2",
            "2026-03-05T14:15:00Z",
            "live lowering two",
        )],
    );
    let (handle, client) = duplex(fixture.context.clone()).await;

    let updated: crate::mcp::schema::UpdateThreadsOut = structured(
        &call_fast(
            &client,
            "update_threads",
            serde_json::json!({"threadIds": [first.clone()], "archive": true}),
        )
        .await,
    );
    assert_eq!(updated.updated, vec![first]);

    // Lowering the global level reaches the live token session at
    // once: no reconnect, no stale grant.
    fixture.context.settings.write().unwrap().access_level = McpAccessLevel::ReadOnly;
    let refused = call_fast(
        &client,
        "update_threads",
        serde_json::json!({"threadIds": [second.clone()], "archive": true}),
    )
    .await;
    assert_eq!(refused.is_error, Some(true), "{}", text_of(&refused));
    assert!(
        text_of(&refused).contains("read_only"),
        "{}",
        text_of(&refused)
    );
    assert!(
        !fixture
            .database
            .get_thread(&second)
            .unwrap()
            .thread
            .archived,
        "the lowered session changed nothing"
    );
    // Reads still work at the lowered level.
    let accounts = call_fast(&client, "list_accounts", serde_json::json!({})).await;
    assert_ok(&accounts);
    shutdown(client, handle).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn invalid_and_revoked_tokens_fail_closed_without_approvals() {
    let fixture = fixture_with_approvals(
        None,
        McpAccessLevel::ReadOrganizeSend,
        Arc::new(ApprovalRegistry::new()),
    );
    let thread = seed_thread(
        &fixture.database,
        VISIBLE,
        "invalid-1",
        vec![mail_message(
            "inv1",
            "invalid-1",
            "2026-03-05T14:15:00Z",
            "invalid token body",
        )],
    );
    // A revoked token verifies to nothing, so the host marks the
    // session InvalidToken — exactly the state set here. A garbage
    // raw token verifies to nothing the same way.
    let (raw, grant) = mint_token(
        &fixture.database,
        "revoked",
        McpAccessLevel::ReadOrganize,
        None,
    );
    assert!(fixture.database.revoke_mcp_token(&grant.id).unwrap());
    assert_eq!(fixture.database.verify_mcp_token(&raw).unwrap(), None);
    assert_eq!(
        fixture.database.verify_mcp_token("ts_tok_garbage").unwrap(),
        None
    );
    set_session_auth(&fixture.context, SessionAuth::InvalidToken);
    let (handle, client) = duplex(fixture.context.clone()).await;

    for (tool, args) in [
        ("list_accounts", serde_json::json!({})),
        (
            "update_threads",
            serde_json::json!({"threadIds": [thread.clone()], "archive": true}),
        ),
    ] {
        let refused = call_fast(&client, tool, args).await;
        assert_eq!(refused.is_error, Some(true), "{tool}");
        assert_eq!(
            text_of(&refused),
            "invalid or revoked MCP token",
            "{tool} fails closed with the token error"
        );
        assert!(
            fixture.context.approvals.pending().is_empty(),
            "{tool} must never enroll a GUI approval"
        );
    }
    assert!(
        !fixture
            .database
            .get_thread(&thread)
            .unwrap()
            .thread
            .archived,
        "a fail-closed session changed nothing"
    );
    shutdown(client, handle).await;

    let digest = token_digest_hex(&raw);
    let rows = fixture.database.mcp_activity(20).unwrap();
    assert!(!rows.is_empty(), "fail-closed refusals are audited");
    for row in &rows {
        assert_eq!(row.client_name, "token:invalid", "{row:?}");
        assert_eq!(row.outcome, McpActivityOutcome::Refused, "{row:?}");
        let serialized = serde_json::to_string(row).unwrap();
        assert!(!serialized.contains(&raw), "audit leaked the raw token");
        assert!(!serialized.contains(&digest), "audit leaked the token hash");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn unauthenticated_headless_session_fails_fast_without_enrolling() {
    let mut fixture = fixture_with_approvals(
        None,
        McpAccessLevel::ReadOrganizeSend,
        Arc::new(ApprovalRegistry::new()),
    );
    set_headless(&mut fixture.context);
    // Not session-approved: without a token the headless gate must
    // refuse at once rather than enroll a sheet nobody can answer.
    let (handle, client) = duplex(fixture.context.clone()).await;
    let refused = call_fast(&client, "list_accounts", serde_json::json!({})).await;
    assert_eq!(refused.is_error, Some(true));
    let text = text_of(&refused);
    assert!(text.contains("running headless"), "{text}");
    assert!(text.contains("THREESTRANDS_MCP_TOKEN"), "{text}");
    assert!(
        fixture.context.approvals.pending().is_empty(),
        "headless must not enroll an approval"
    );
    shutdown(client, handle).await;
    let rows = fixture.database.mcp_activity(10).unwrap();
    assert!(
        rows.iter().any(|row| row.tool_name == "list_accounts"
            && row.outcome == McpActivityOutcome::Refused
            && row.client_name == "DuplexTest"),
        "the headless refusal is audited under the client name: {rows:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn headless_send_and_invitation_dispatch_refuse_without_enrolling() {
    // Direct dispatch (past the client gate): the tool-level
    // headless refusals fire before any approval is enrolled.
    let mut fixture = fixture_with_approvals(
        None,
        McpAccessLevel::ReadOrganizeSend,
        Arc::new(ApprovalRegistry::new()),
    );
    set_headless(&mut fixture.context);
    fixture.database.adopt_account(VISIBLE).unwrap();
    let revision = seed_draft(
        &fixture.database,
        "headless-send",
        VISIBLE,
        "friend@example.com",
    );
    adopt_calendar(&fixture, CALENDAR);

    let send_args = serde_json::json!({"draftId": "headless-send", "expectedRevision": revision})
        .as_object()
        .cloned();
    let sent = tokio::time::timeout(
        Duration::from_secs(5),
        crate::mcp::tools::dispatch(&fixture.context, "send_draft", send_args),
    )
    .await
    .expect("headless send must refuse fast, not wait 120s");
    assert_eq!(sent.result.is_error, Some(true));
    assert!(
        text_of(&sent.result)
            .contains("requires interactive approval in the ThreeStrands desktop app"),
        "{}",
        text_of(&sent.result)
    );
    assert_eq!(sent.outcome, McpActivityOutcome::Refused);
    assert!(fixture.context.approvals.pending().is_empty());
    assert!(fixture.database.outbox().unwrap().is_empty());

    let invite_args = serde_json::json!({
        "title": "Roadmap review",
        "start": "2026-09-21T14:00:00Z",
        "end": "2026-09-21T15:00:00Z",
        "attendees": ["jane@example.com"],
    })
    .as_object()
    .cloned();
    let invited = tokio::time::timeout(
        Duration::from_secs(5),
        crate::mcp::tools::dispatch(&fixture.context, "create_event", invite_args),
    )
    .await
    .expect("headless invitation must refuse fast, not wait 120s");
    assert_eq!(invited.result.is_error, Some(true));
    assert!(
        text_of(&invited.result)
            .contains("requires interactive approval in the ThreeStrands desktop app"),
        "{}",
        text_of(&invited.result)
    );
    assert_eq!(invited.outcome, McpActivityOutcome::Refused);
    assert!(fixture.context.approvals.pending().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn headless_read_organize_token_stages_lists_gets_and_cancels_proposal() {
    let mut fixture = fixture_with_approvals(
        None,
        McpAccessLevel::ReadOrganize,
        Arc::new(ApprovalRegistry::new()),
    );
    set_headless(&mut fixture.context);
    fixture.database.adopt_account(VISIBLE).unwrap();
    let revision = seed_draft(
        &fixture.database,
        "headless-staged",
        VISIBLE,
        "friend@example.com",
    );
    let (_raw, grant) = mint_token(
        &fixture.database,
        "headless-worker",
        McpAccessLevel::ReadOrganize,
        None,
    );
    set_session_auth(&fixture.context, SessionAuth::Token(grant));
    let (handle, client) = duplex(fixture.context.clone()).await;

    let staged: crate::mcp::schema::SendDraftOut = structured(
        &call_json(
            &client,
            "send_draft",
            serde_json::json!({
                "draftId": "headless-staged",
                "expectedRevision": revision,
                "stageForReview": true,
                "reason": "Ready for review after standup",
            }),
        )
        .await,
    );
    assert_eq!(staged.status, "staged_for_review");
    let proposal_id = staged.proposal_id.expect("proposalId");
    assert!(!proposal_id.is_empty());
    assert_eq!(staged.approval_id.as_deref(), Some(proposal_id.as_str()));
    assert!(fixture.context.approvals.pending().is_empty());
    assert!(fixture.database.outbox().unwrap().is_empty());

    let status: crate::mcp::schema::GetSendStatusOut = structured(
        &call_json(
            &client,
            "get_send_status",
            serde_json::json!({ "approvalId": proposal_id }),
        )
        .await,
    );
    assert_eq!(status.status, "awaiting_approval");

    let listed: serde_json::Value = structured(
        &call_json(
            &client,
            "list_proposals",
            serde_json::json!({ "source": "mcp", "state": "pending" }),
        )
        .await,
    );
    let rows = listed["proposals"].as_array().expect("proposals array");
    assert!(
        rows.iter()
            .any(|row| row["id"].as_str() == Some(proposal_id.as_str())),
        "staged proposal missing from list_proposals: {listed}"
    );

    let detail: serde_json::Value = structured(
        &call_json(
            &client,
            "get_proposal",
            serde_json::json!({ "proposalId": proposal_id }),
        )
        .await,
    );
    assert_eq!(detail["source"].as_str(), Some("mcp"));
    assert_eq!(detail["state"].as_str(), Some("pending"));
    assert_eq!(
        detail["reason"].as_str(),
        Some("Ready for review after standup")
    );
    assert_eq!(detail["tokenLabel"].as_str(), Some("headless-worker"));

    let canceled: serde_json::Value = structured(
        &call_json(
            &client,
            "cancel_proposal",
            serde_json::json!({ "proposalId": proposal_id }),
        )
        .await,
    );
    assert_eq!(canceled["id"].as_str(), Some(proposal_id.as_str()));
    assert_eq!(canceled["state"].as_str(), Some("canceled"));

    let after: crate::mcp::schema::GetSendStatusOut = structured(
        &call_json(
            &client,
            "get_send_status",
            serde_json::json!({ "approvalId": proposal_id }),
        )
        .await,
    );
    assert_eq!(after.status, "canceled");

    shutdown(client, handle).await;
}
