//! Sync MCP tools (`sync_status`, `sync_now`, `flush_mutations`).
//! Every tool scopes strictly to the visible accounts: a requested
//! hidden account is refused, and statuses and errors only ever name
//! visible accounts.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{
    fail, input_schema, ok, organize_access_ok, output_schema, parse, read_annotations,
    scoped_accounts, ToolReturn, UNTRUSTED_GUARD,
};
use crate::db::mcp::McpActivityOutcome;
use crate::mcp::host::ToolContext;
use crate::models::SyncStatus;
use rmcp::model::{JsonObject, Tool, ToolAnnotations};

// ---- wire types (self-contained schemas, defined here) --------------------

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SyncStatusIn {
    #[serde(default)]
    pub account_id: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SyncNowIn {
    #[serde(default)]
    pub account_id: Option<String>,
    #[serde(default)]
    pub catch_up: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct FlushMutationsIn {
    #[serde(default)]
    pub account_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct FailedMutationView {
    pub id: String,
    pub kind: String,
    pub thread_id: String,
    pub attempts: i64,
    pub error: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct QuarantinedMessageView {
    pub message_id: String,
    pub thread_id: String,
    pub error: String,
    pub created_at: String,
    pub message_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AccountSyncErrorView {
    pub account_id: String,
    pub error: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SyncStatusView {
    pub state: String,
    pub last_successful_sync: Option<String>,
    pub cursor: Option<String>,
    pub pending_mutations: i64,
    pub failed_mutations: Vec<FailedMutationView>,
    pub quarantined_messages: Vec<QuarantinedMessageView>,
    pub error: Option<String>,
    pub fetch_errors: Vec<AccountSyncErrorView>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AccountSyncStatusView {
    pub account_id: String,
    pub status: SyncStatusView,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SyncStatusOut {
    pub status: SyncStatusView,
    pub accounts: Vec<AccountSyncStatusView>,
}

fn status_view(status: SyncStatus) -> SyncStatusView {
    SyncStatusView {
        state: status.state.to_string(),
        last_successful_sync: status.last_successful_sync,
        cursor: status.cursor,
        pending_mutations: status.pending_mutations,
        failed_mutations: status
            .failed_mutations
            .into_iter()
            .map(|failed| FailedMutationView {
                id: failed.id,
                kind: failed.kind,
                thread_id: failed.thread_id,
                attempts: failed.attempts,
                error: failed.error,
                created_at: failed.created_at,
            })
            .collect(),
        quarantined_messages: status
            .quarantined_messages
            .into_iter()
            .map(|message| QuarantinedMessageView {
                message_id: message.message_id,
                thread_id: message.thread_id,
                error: message.error,
                created_at: message.created_at,
                message_count: message.message_count,
            })
            .collect(),
        error: status.error,
        fetch_errors: status
            .fetch_errors
            .into_iter()
            .map(|error| AccountSyncErrorView {
                account_id: error.account_id,
                error: error.error,
            })
            .collect(),
    }
}

fn accounts_view(accounts: Vec<(String, SyncStatus)>) -> Vec<AccountSyncStatusView> {
    accounts
        .into_iter()
        .map(|(account_id, status)| AccountSyncStatusView {
            account_id,
            status: status_view(status),
        })
        .collect()
}

// ---- definitions ----------------------------------------------------------

pub fn tool_definitions() -> Vec<Tool> {
    vec![
        Tool::new(
            "sync_status",
            format!(
                "Report combined and per-account mail sync status for the visible accounts \
                 (pending and failed mutations, quarantined messages, last sync, and errors). \
                 {UNTRUSTED_GUARD}"
            ),
            std::sync::Arc::new(input_schema::<SyncStatusIn>()),
        )
        .with_raw_output_schema(std::sync::Arc::new(output_schema::<SyncStatusOut>()))
        .with_annotations(read_annotations(false)),
        define_write(
            "sync_now",
            "Sync mail now for the visible accounts, or for one visible account with \
             `accountId`. With `catchUp: true`, accounts synced moments ago are skipped.",
            input_schema::<SyncNowIn>(),
            output_schema::<SyncStatusOut>(),
        ),
        define_write(
            "flush_mutations",
            "Send pending mail mutations (archive, trash, read, star, labels) to the mail \
             server now for every connected visible account, or for one visible account \
             with `accountId`.",
            input_schema::<FlushMutationsIn>(),
            output_schema::<SyncStatusOut>(),
        ),
    ]
}

fn define_write(
    name: &'static str,
    description: &'static str,
    input: JsonObject,
    output: JsonObject,
) -> Tool {
    Tool::new(name, description, std::sync::Arc::new(input))
        .with_raw_output_schema(std::sync::Arc::new(output))
        .with_annotations(
            ToolAnnotations::new()
                .read_only(false)
                .destructive(false)
                .idempotent(true)
                .open_world(true),
        )
}

const KNOWN_TOOLS: &[&str] = &["sync_status", "sync_now", "flush_mutations"];

pub fn is_known_tool(name: &str) -> bool {
    KNOWN_TOOLS.contains(&name)
}

// ---- dispatch -------------------------------------------------------------

pub async fn dispatch(
    context: &ToolContext,
    name: &str,
    arguments: Option<JsonObject>,
) -> ToolReturn {
    match name {
        "sync_status" => sync_status(context, arguments).await,
        "sync_now" => sync_now(context, arguments).await,
        "flush_mutations" => flush_mutations(context, arguments).await,
        other => fail(
            format!("unknown tool: {other}"),
            McpActivityOutcome::Refused,
            None,
            None,
            None,
        ),
    }
}

fn read_access_ok(context: &ToolContext) -> Result<(), ToolReturn> {
    context
        .require_access(crate::db::mcp::McpAccessLevel::ReadOnly)
        .map_err(|error| fail(error, McpActivityOutcome::Refused, None, None, None))
}

/// The scoped combined status plus per-account statuses, read off the
/// database worker like the Tauri commands read them.
async fn scoped_statuses(
    context: &ToolContext,
    scoped: &[String],
) -> Result<(SyncStatus, Vec<(String, SyncStatus)>), ToolReturn> {
    let database = context.database.clone();
    let wanted: Vec<String> = scoped.to_vec();
    crate::run_database_task(move || {
        let combined =
            crate::services::sync::combined_sync_status_for_accounts(&database, Some(&wanted))?;
        let per_account = crate::services::sync::account_sync_statuses(&database, &wanted)?;
        Ok::<_, crate::AppError>((combined, per_account))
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
    })
}

async fn sync_status(context: &ToolContext, arguments: Option<JsonObject>) -> ToolReturn {
    if let Err(ret) = read_access_ok(context) {
        return ret;
    }
    let input: SyncStatusIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    let scoped = match scoped_accounts(context, input.account_id.clone()).await {
        Ok(scoped) => scoped,
        Err(ret) => return ret,
    };
    let (status, per_account) = match scoped_statuses(context, &scoped).await {
        Ok(pair) => pair,
        Err(ret) => return ret,
    };
    let accounts = accounts_view(per_account);
    let count = accounts.len() as i64;
    ok(
        SyncStatusOut {
            status: status_view(status),
            accounts,
        },
        input.account_id.as_deref(),
        None,
        None,
        Some(count),
    )
}

async fn sync_now(context: &ToolContext, arguments: Option<JsonObject>) -> ToolReturn {
    if let Err(ret) = organize_access_ok(context) {
        return ret;
    }
    let input: SyncNowIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    let scoped = match scoped_accounts(context, input.account_id.clone()).await {
        Ok(scoped) => scoped,
        Err(ret) => return ret,
    };
    let status = match crate::services::sync::sync_accounts(
        context.database.clone(),
        &context.correspondence,
        Some(&scoped),
        Some(&scoped),
        input.catch_up.unwrap_or(false),
    )
    .await
    {
        Ok(status) => status,
        Err(error) => {
            return fail(
                error.to_string(),
                McpActivityOutcome::Error,
                input.account_id.as_deref(),
                None,
                None,
            )
        }
    };
    let (_, per_account) = match scoped_statuses(context, &scoped).await {
        Ok(pair) => pair,
        Err(ret) => return ret,
    };
    let accounts = accounts_view(per_account);
    let count = accounts.len() as i64;
    ok(
        SyncStatusOut {
            status: status_view(status),
            accounts,
        },
        input.account_id.as_deref(),
        None,
        None,
        Some(count),
    )
}

async fn flush_mutations(context: &ToolContext, arguments: Option<JsonObject>) -> ToolReturn {
    if let Err(ret) = organize_access_ok(context) {
        return ret;
    }
    let input: FlushMutationsIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    let scoped = match scoped_accounts(context, input.account_id.clone()).await {
        Ok(scoped) => scoped,
        Err(ret) => return ret,
    };
    let status = match crate::services::sync::flush_pending_for_accounts(
        context.database.clone(),
        &context.correspondence.accounts,
        &scoped,
    )
    .await
    {
        Ok(status) => status,
        Err(error) => {
            return fail(
                error.to_string(),
                McpActivityOutcome::Error,
                input.account_id.as_deref(),
                None,
                None,
            )
        }
    };
    let (_, per_account) = match scoped_statuses(context, &scoped).await {
        Ok(pair) => pair,
        Err(ret) => return ret,
    };
    let accounts = accounts_view(per_account);
    let count = accounts.len() as i64;
    ok(
        SyncStatusOut {
            status: status_view(status),
            accounts,
        },
        input.account_id.as_deref(),
        None,
        None,
        Some(count),
    )
}

#[cfg(test)]
mod tests {
    use super::dispatch;
    use crate::db::mcp::{McpAccessLevel, McpSettings};
    use crate::db::Database;
    use crate::mcp::host::{SessionAuth, ToolContext};
    use rmcp::model::JsonObject;
    use serde_json::{json, Value};
    use std::collections::BTreeSet;
    use std::sync::{Arc, RwLock};

    const VISIBLE: &str = "you@example.com";
    const HIDDEN: &str = "hidden@example.com";

    fn seeded_database() -> Arc<Database> {
        let database = Arc::new(Database::open_memory());
        database.adopt_account(VISIBLE).unwrap();
        database.adopt_account(HIDDEN).unwrap();
        database
            .fail_sync(VISIBLE, "visible sync exploded")
            .unwrap();
        database.fail_sync(HIDDEN, "hidden sync exploded").unwrap();
        database
    }

    fn context(
        database: Arc<Database>,
        visible: Option<BTreeSet<String>>,
        access: McpAccessLevel,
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
            events: None,
            replicated_sync: None,
            settings: Arc::new(RwLock::new(McpSettings {
                enabled: true,
                access_level: access,
                visible_accounts: visible,
                ..Default::default()
            })),
            client_name: Arc::new(RwLock::new("SyncToolsTest".to_string())),
            client_version: Arc::new(RwLock::new("test".to_string())),
            session_id: "sync-tools-session".to_string(),
            approvals: Arc::new(crate::mcp::approval::ApprovalRegistry::new()),
            tool_call_permits: Arc::new(tokio::sync::Semaphore::new(
                crate::mcp::policy::MAX_CONCURRENT_TOOL_CALLS,
            )),
            session_auth: Arc::new(RwLock::new(SessionAuth::Interactive)),
        }
    }

    fn visible_only() -> Option<BTreeSet<String>> {
        Some(BTreeSet::from([VISIBLE.to_string()]))
    }

    fn args(value: Value) -> Option<JsonObject> {
        match value {
            Value::Object(map) => Some(map),
            _ => None,
        }
    }

    fn structured(result: &super::ToolReturn) -> Value {
        result
            .result
            .structured_content
            .clone()
            .expect("structuredContent")
    }

    fn is_error(result: &super::ToolReturn) -> bool {
        result.result.is_error == Some(true)
    }

    fn text_of(result: &super::ToolReturn) -> String {
        result
            .result
            .content
            .iter()
            .filter_map(|block| match block {
                rmcp::model::ContentBlock::Text(text) => Some(text.text.clone()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[tokio::test]
    async fn sync_status_reports_only_visible_accounts() {
        let context = context(seeded_database(), visible_only(), McpAccessLevel::ReadOnly);
        let result = dispatch(&context, "sync_status", args(json!({}))).await;
        assert!(!is_error(&result), "{}", text_of(&result));
        let value = structured(&result);
        let serialized = value.to_string();
        assert!(serialized.contains("visible sync exploded"), "{serialized}");
        assert!(!serialized.contains("hidden sync exploded"), "{serialized}");
        assert!(!serialized.contains(HIDDEN), "{serialized}");
        let accounts = value["accounts"].as_array().expect("accounts array");
        assert_eq!(accounts.len(), 1);
        assert_eq!(accounts[0]["accountId"], json!(VISIBLE));
        assert_eq!(
            value["status"]["error"],
            json!(format!("{VISIBLE}: visible sync exploded"))
        );
    }

    #[tokio::test]
    async fn sync_status_with_no_visible_accounts_stays_idle_and_empty() {
        let context = context(
            seeded_database(),
            Some(BTreeSet::new()),
            McpAccessLevel::ReadOnly,
        );
        let result = dispatch(&context, "sync_status", args(json!({}))).await;
        assert!(!is_error(&result), "{}", text_of(&result));
        let value = structured(&result);
        assert_eq!(value["status"]["state"], json!("idle"));
        assert_eq!(value["status"]["error"], Value::Null);
        assert_eq!(value["accounts"].as_array().map(Vec::len), Some(0));
        let serialized = value.to_string();
        assert!(!serialized.contains(HIDDEN), "{serialized}");
        assert!(!serialized.contains(VISIBLE), "{serialized}");
    }

    #[tokio::test]
    async fn sync_now_refuses_read_only_access() {
        let context = context(seeded_database(), visible_only(), McpAccessLevel::ReadOnly);
        let result = dispatch(&context, "sync_now", args(json!({}))).await;
        assert!(is_error(&result));
        assert!(result.result.structured_content.is_none());
    }

    #[tokio::test]
    async fn flush_mutations_refuses_read_only_access() {
        let context = context(seeded_database(), visible_only(), McpAccessLevel::ReadOnly);
        let result = dispatch(&context, "flush_mutations", args(json!({}))).await;
        assert!(is_error(&result));
        assert!(result.result.structured_content.is_none());
    }

    #[tokio::test]
    async fn sync_now_refuses_a_hidden_account() {
        let context = context(
            seeded_database(),
            visible_only(),
            McpAccessLevel::ReadOrganize,
        );
        let result = dispatch(&context, "sync_now", args(json!({ "accountId": HIDDEN }))).await;
        assert!(is_error(&result));
        assert!(text_of(&result).contains("account not visible"));
    }

    #[tokio::test]
    async fn flush_mutations_refuses_a_hidden_account() {
        let context = context(
            seeded_database(),
            visible_only(),
            McpAccessLevel::ReadOrganize,
        );
        let result = dispatch(
            &context,
            "flush_mutations",
            args(json!({ "accountId": HIDDEN })),
        )
        .await;
        assert!(is_error(&result));
        assert!(text_of(&result).contains("account not visible"));
    }

    #[tokio::test]
    async fn flush_mutations_without_connected_accounts_returns_scoped_status() {
        let context = context(
            seeded_database(),
            visible_only(),
            McpAccessLevel::ReadOrganize,
        );
        let result = dispatch(
            &context,
            "flush_mutations",
            args(json!({ "accountId": VISIBLE })),
        )
        .await;
        assert!(!is_error(&result), "{}", text_of(&result));
        let value = structured(&result);
        let serialized = value.to_string();
        assert!(!serialized.contains(HIDDEN), "{serialized}");
        assert!(!serialized.contains("hidden sync exploded"), "{serialized}");
        let accounts = value["accounts"].as_array().expect("accounts array");
        assert_eq!(accounts.len(), 1);
        assert_eq!(accounts[0]["accountId"], json!(VISIBLE));
    }

    #[tokio::test]
    async fn sync_now_without_a_connected_service_names_only_the_visible_account() {
        let context = context(
            seeded_database(),
            visible_only(),
            McpAccessLevel::ReadOrganize,
        );
        let result = dispatch(&context, "sync_now", args(json!({ "accountId": VISIBLE }))).await;
        assert!(is_error(&result));
        let text = text_of(&result);
        assert!(text.contains(VISIBLE), "{text}");
        assert!(text.contains("is not connected"), "{text}");
        assert!(!text.contains(HIDDEN), "{text}");
    }
}
