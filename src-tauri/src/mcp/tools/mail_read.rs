//! Stage 1: reading mail (`docs/mcp-server-design.md`, Stage 1 table).
//! Every tool here is read-only and allowed at every access level (it
//! calls `require_access(ReadOnly)` so the helper stays honest); later
//! stages refuse below their level. Tool code calls the same
//! `Database`/`Correspondence` methods the Tauri commands use, and the
//! visible-account filter runs before any mail is read.

use super::{fail, ok, read_annotations, ToolReturn, UNTRUSTED_GUARD};
use crate::db::mcp::McpActivityOutcome;
use crate::mcp::host::ToolContext;
use crate::mcp::policy;
use crate::mcp::schema::{
    AccountSummary, DraftDetail, DraftSummary, FullMessage, GetAttachmentTextIn,
    GetAttachmentTextOut, GetDraftIn, GetDraftOut, GetMessageIn, GetMessageOut, GetThreadIn,
    GetThreadOut, LabelSummary, ListAccountsOut, ListDraftsIn, ListDraftsOut, ListLabelsIn,
    ListLabelsOut, ListSplitsOut, ListThreadsIn, ListThreadsOut, MessageHeader, SearchThreadsIn,
    SearchThreadsOut, SplitSummary, ThreadMessage, ThreadSummary,
};
use rmcp::model::{JsonObject, Tool};
use serde::de::DeserializeOwned;

// ---- definitions ----------------------------------------------------------
//
// The bead forbids adding the `schemars` crate (it is only a transitive
// dependency of `rmcp`), so input and output schemas are written out by
// hand here. They name the exact camelCase fields the output structs
// serialize; the duplex tests deserialize every result back into those
// structs, so a drift fails loudly.

pub fn tool_definitions() -> Vec<Tool> {
    vec![
        define(
            "list_accounts",
            "List the mail accounts visible to this assistant.",
            empty_schema(),
            accounts_out_schema(),
            false,
        ),
        define(
            "search_threads",
            "Search thread subjects, senders, recipients, and bodies with the app's search language (from:, to:, subject:, label:, in:, before:, after:, is:unread, is:starred, has:attachment, quoted phrases). The search runs over mail already on this device only.",
            obj_schema(
                serde_json::json!({
                    "query": { "type": "string" },
                    "accountId": { "type": "string" },
                    "limit": { "type": "integer" },
                    "offset": { "type": "integer" },
                    "includeArchived": { "type": "boolean" },
                }),
                &["query"],
            ),
            obj_schema(
                serde_json::json!({
                    "threads": { "type": "array", "items": thread_summary_schema() },
                    "hasMore": { "type": "boolean" },
                    "cacheNote": { "type": ["string", "null"] },
                }),
                &["threads", "hasMore"],
            ),
            false,
        ),
        define(
            "list_threads",
            "List threads in one mailbox view (inbox, starred, sent, snoozed, trash, all_mail, today) or one Split Inbox.",
            obj_schema(
                serde_json::json!({
                    "view": { "type": "string" },
                    "splitInboxId": { "type": "string" },
                    "accountId": { "type": "string" },
                    "unreadOnly": { "type": "boolean" },
                    "limit": { "type": "integer" },
                    "offset": { "type": "integer" },
                }),
                &["view"],
            ),
            obj_schema(
                serde_json::json!({
                    "threads": { "type": "array", "items": thread_summary_schema() },
                    "hasMore": { "type": "boolean" },
                }),
                &["threads", "hasMore"],
            ),
            false,
        ),
        define(
            "get_thread",
            "Read one thread's newest messages in full, with quoted history folded, plus headers for older messages.",
            obj_schema(
                serde_json::json!({
                    "threadId": { "type": "string" },
                    "limit": { "type": "integer" },
                    "offset": { "type": "integer" },
                }),
                &["threadId"],
            ),
            obj_schema(
                serde_json::json!({
                    "thread": thread_summary_schema(),
                    "messages": { "type": "array", "items": thread_message_schema() },
                    "olderHeaders": { "type": "array", "items": message_header_schema() },
                    "totalMessages": { "type": "integer" },
                    "hasMore": { "type": "boolean" },
                }),
                &["thread", "messages", "olderHeaders", "totalMessages", "hasMore"],
            ),
            false,
        ),
        define(
            "get_message",
            "Read one message in full, with quoted history folded unless asked for.",
            obj_schema(
                serde_json::json!({
                    "threadId": { "type": "string" },
                    "messageId": { "type": "string" },
                    "includeQuotedHistory": { "type": "boolean" },
                }),
                &["threadId", "messageId"],
            ),
            obj_schema(
                serde_json::json!({ "message": full_message_schema() }),
                &["message"],
            ),
            false,
        ),
        define(
            "get_attachment_text",
            "Extract the readable text of one attachment (text, PDF, Word, Excel, PowerPoint). It may reach the mail server when the attachment is not already on this device.",
            obj_schema(
                serde_json::json!({
                    "messageId": { "type": "string" },
                    "attachmentId": { "type": "string" },
                }),
                &["messageId", "attachmentId"],
            ),
            obj_schema(
                serde_json::json!({
                    "filename": { "type": "string" },
                    "mimeType": { "type": "string" },
                    "text": { "type": "string" },
                    "truncated": { "type": "boolean" },
                }),
                &["filename", "mimeType", "text", "truncated"],
            ),
            true,
        ),
        define(
            "list_labels",
            "List the cached labels for one account, or for every visible account.",
            obj_schema(
                serde_json::json!({ "accountId": { "type": "string" } }),
                &[],
            ),
            obj_schema(
                serde_json::json!({
                    "labels": { "type": "array", "items": label_schema() },
                }),
                &["labels"],
            ),
            false,
        ),
        define(
            "list_splits",
            "List the Split Inboxes with their unread and total counts.",
            empty_schema(),
            obj_schema(
                serde_json::json!({
                    "splits": { "type": "array", "items": split_schema() },
                }),
                &["splits"],
            ),
            false,
        ),
        define(
            "list_drafts",
            "List drafts with recipients, subject, and preview.",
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
                    "drafts": { "type": "array", "items": draft_summary_schema() },
                    "hasMore": { "type": "boolean" },
                }),
                &["drafts", "hasMore"],
            ),
            false,
        ),
        define(
            "get_draft",
            "Read one draft in full.",
            obj_schema(
                serde_json::json!({ "draftId": { "type": "string" } }),
                &["draftId"],
            ),
            obj_schema(
                serde_json::json!({ "draft": draft_detail_schema() }),
                &["draft"],
            ),
            false,
        ),
    ]
}

const KNOWN_TOOLS: &[&str] = &[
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
];

pub fn is_known_tool(name: &str) -> bool {
    KNOWN_TOOLS.contains(&name)
}

/// One tool. Every reading tool's description carries the untrusted-data
/// sentence from `ai/prompts.rs`.
fn define(
    name: &'static str,
    description: &'static str,
    input: JsonObject,
    output: JsonObject,
    open_world: bool,
) -> Tool {
    Tool::new(
        name,
        format!("{description} {UNTRUSTED_GUARD}"),
        std::sync::Arc::new(input),
    )
    .with_raw_output_schema(std::sync::Arc::new(output))
    .with_annotations(read_annotations(open_world))
}

fn empty_schema() -> JsonObject {
    obj_schema(serde_json::json!({}), &[])
}

fn obj_schema(properties: serde_json::Value, required: &[&str]) -> JsonObject {
    let required: Vec<serde_json::Value> = required
        .iter()
        .map(|name| serde_json::Value::String((*name).to_string()))
        .collect();
    let map = serde_json::Map::from_iter([
        ("type".to_string(), serde_json::json!("object")),
        ("properties".to_string(), properties),
        ("required".to_string(), serde_json::Value::Array(required)),
    ]);
    map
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

fn thread_message_schema() -> serde_json::Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "id": { "type": "string" },
            "sender": { "type": "string" },
            "recipients": { "type": "array", "items": { "type": "string" } },
            "cc": { "type": "array", "items": { "type": "string" } },
            "sentAt": { "type": "string" },
            "bodyText": { "type": "string" },
            "truncated": { "type": "boolean" },
            "quotedFolded": { "type": "boolean" },
        },
        "required": ["id", "sender", "recipients", "cc", "sentAt", "bodyText",
            "truncated", "quotedFolded"],
    })
}

fn message_header_schema() -> serde_json::Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "id": { "type": "string" },
            "sender": { "type": "string" },
            "sentAt": { "type": "string" },
        },
        "required": ["id", "sender", "sentAt"],
    })
}

fn attachment_meta_schema() -> serde_json::Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "id": { "type": "string" },
            "filename": { "type": "string" },
            "mimeType": { "type": "string" },
            "size": { "type": "integer" },
        },
        "required": ["id", "filename", "mimeType", "size"],
    })
}

fn full_message_schema() -> serde_json::Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "id": { "type": "string" },
            "threadId": { "type": "string" },
            "sender": { "type": "string" },
            "recipients": { "type": "array", "items": { "type": "string" } },
            "cc": { "type": "array", "items": { "type": "string" } },
            "sentAt": { "type": "string" },
            "bodyText": { "type": "string" },
            "truncated": { "type": "boolean" },
            "quotedFolded": { "type": "boolean" },
            "attachments": { "type": "array", "items": attachment_meta_schema() },
        },
        "required": ["id", "threadId", "sender", "recipients", "cc", "sentAt",
            "bodyText", "truncated", "quotedFolded", "attachments"],
    })
}

fn accounts_out_schema() -> JsonObject {
    obj_schema(
        serde_json::json!({
            "accounts": { "type": "array", "items": {
                "type": "object",
                "properties": {
                    "email": { "type": "string" },
                    "nickname": { "type": ["string", "null"] },
                    "provider": { "type": "string" },
                    "status": { "type": "string" },
                    "isPrimary": { "type": "boolean" },
                },
                "required": ["email", "nickname", "provider", "status", "isPrimary"],
            } },
        }),
        &["accounts"],
    )
}

fn label_schema() -> serde_json::Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "accountId": { "type": "string" },
            "id": { "type": "string" },
            "name": { "type": "string" },
            "kind": { "type": "string" },
        },
        "required": ["accountId", "id", "name", "kind"],
    })
}

fn split_schema() -> serde_json::Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "id": { "type": "string" },
            "name": { "type": "string" },
            "matchKind": { "type": "string" },
            "matchValue": { "type": "string" },
            "accountId": { "type": "string" },
            "unreadCount": { "type": "integer" },
            "totalCount": { "type": "integer" },
        },
        "required": ["id", "name", "matchKind", "matchValue", "accountId", "unreadCount", "totalCount"],
    })
}

fn draft_summary_schema() -> serde_json::Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "id": { "type": "string" },
            "revision": { "type": "integer" },
            "account": { "type": "string" },
            "from": { "type": ["string", "null"] },
            "mode": { "type": "string" },
            "threadId": { "type": ["string", "null"] },
            "to": { "type": "string" },
            "cc": { "type": "string" },
            "bcc": { "type": "string" },
            "subject": { "type": "string" },
            "updatedAt": { "type": "integer" },
            "preview": { "type": "string" },
            "hasAttachments": { "type": "boolean" },
        },
        "required": ["id", "revision", "account", "from", "mode", "threadId", "to", "cc",
            "bcc", "subject", "updatedAt", "preview", "hasAttachments"],
    })
}

fn draft_detail_schema() -> serde_json::Value {
    serde_json::json!({
        "type": "object",
        "properties": {
            "id": { "type": "string" },
            "revision": { "type": "integer" },
            "account": { "type": "string" },
            "from": { "type": ["string", "null"] },
            "mode": { "type": "string" },
            "threadId": { "type": ["string", "null"] },
            "to": { "type": "string" },
            "cc": { "type": "string" },
            "bcc": { "type": "string" },
            "subject": { "type": "string" },
            "bodyText": { "type": "string" },
            "truncated": { "type": "boolean" },
            "attachments": { "type": "array", "items": attachment_meta_schema() },
            "updatedAt": { "type": "integer" },
        },
        "required": ["id", "revision", "account", "from", "mode", "threadId", "to", "cc",
            "bcc", "subject", "bodyText", "truncated", "attachments", "updatedAt"],
    })
}

// ---- dispatch -------------------------------------------------------------

pub async fn dispatch(
    context: &ToolContext,
    name: &str,
    arguments: Option<JsonObject>,
) -> ToolReturn {
    match name {
        "list_accounts" => list_accounts(context).await,
        "search_threads" => search_threads(context, arguments).await,
        "list_threads" => list_threads(context, arguments).await,
        "get_thread" => get_thread(context, arguments).await,
        "get_message" => get_message(context, arguments).await,
        "get_attachment_text" => get_attachment_text(context, arguments).await,
        "list_labels" => list_labels(context, arguments).await,
        "list_splits" => list_splits(context).await,
        "list_drafts" => list_drafts(context, arguments).await,
        "get_draft" => get_draft(context, arguments).await,
        other => fail(
            format!("unknown tool: {other}"),
            McpActivityOutcome::Refused,
            None,
            None,
            None,
        ),
    }
}

// ---- shared helpers -------------------------------------------------------

fn access_ok(context: &ToolContext) -> Result<(), ToolReturn> {
    context
        .require_access(crate::db::mcp::McpAccessLevel::ReadOnly)
        .map_err(|error| fail(error, McpActivityOutcome::Refused, None, None, None))
}

fn parse<T: DeserializeOwned>(arguments: Option<JsonObject>) -> Result<T, ToolReturn> {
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

fn check_id(label: &str, value: &str) -> Result<(), ToolReturn> {
    if value.trim().is_empty() {
        return Err(fail(
            format!("{label} must not be empty"),
            McpActivityOutcome::Refused,
            None,
            None,
            None,
        ));
    }
    if value.chars().count() > 1024 {
        return Err(fail(
            format!("{label} is too long"),
            McpActivityOutcome::Refused,
            None,
            None,
            None,
        ));
    }
    Ok(())
}

/// The visible accounts a call scopes to. A requested account must be
/// visible; with none requested every visible account is in scope.
async fn scoped_accounts(
    context: &ToolContext,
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

/// The single-account filter for a database call, or `None` to scan every
/// account and filter afterwards (visible ones only).
fn account_filter(scoped: &[String]) -> Option<String> {
    if scoped.len() == 1 {
        scoped.first().cloned()
    } else {
        None
    }
}

fn page_params(limit: Option<i64>, offset: Option<i64>) -> (usize, usize) {
    let offset = offset.unwrap_or(0).clamp(0, 1_000_000) as usize;
    (policy::page_size(limit), offset)
}

fn thread_window(limit: Option<i64>) -> usize {
    limit
        .unwrap_or(policy::THREAD_MESSAGES_LIMIT as i64)
        .clamp(1, policy::THREAD_MESSAGES_LIMIT as i64) as usize
}

fn window_offset(offset: Option<i64>) -> usize {
    offset.unwrap_or(0).clamp(0, 1_000_000) as usize
}

fn db_fail(message: impl Into<String>) -> ToolReturn {
    fail(message, McpActivityOutcome::Error, None, None, None)
}

/// Validation-shaped database errors refuse the call; anything else is a
/// genuine failure. The caller keeps the error text.
fn map_db_error(error: crate::AppError) -> (String, McpActivityOutcome) {
    match &error {
        crate::AppError::Database(crate::db::DatabaseError::Validation(_))
        | crate::AppError::Database(crate::db::DatabaseError::Corrupt(_))
        | crate::AppError::Database(crate::db::DatabaseError::NotFound(_)) => {
            (error.to_string(), McpActivityOutcome::Refused)
        }
        _ => (error.to_string(), McpActivityOutcome::Error),
    }
}

/// Folds quoted history and truncates one message body, feeding the
/// thread history for the next message.
fn fold_body(
    history: &mut crate::quoted_history::ThreadHistory,
    body: &str,
) -> (String, bool, bool) {
    let new_len = history.new_text_len(body);
    let folded = new_len < body.len();
    let new_text = if folded {
        body[..new_len].trim_end()
    } else {
        body
    };
    let (kept, truncated) = policy::truncate_chars(new_text, policy::MESSAGE_BODY_CHARS);
    history.remember(&kept);
    (kept, truncated, folded)
}

fn attachment_metas(
    attachments: &[crate::models::MessageAttachment],
) -> Vec<crate::mcp::schema::AttachmentMeta> {
    attachments
        .iter()
        .map(|attachment| crate::mcp::schema::AttachmentMeta {
            id: attachment.id.clone(),
            filename: attachment.filename.clone(),
            mime_type: attachment.mime_type.clone(),
            size: attachment.size,
        })
        .collect()
}

// ---- list_accounts --------------------------------------------------------

async fn list_accounts(context: &ToolContext) -> ToolReturn {
    if let Err(ret) = access_ok(context) {
        return ret;
    }
    let database = context.database.clone();
    let accounts = crate::run_database_task(move || database.list_accounts()).await;
    let accounts = match accounts {
        Ok(accounts) => accounts,
        Err(error) => return db_fail(error.to_string()),
    };
    let database = context.database.clone();
    let primary =
        crate::run_database_task(move || Ok::<_, crate::AppError>(database.primary_account_id()))
            .await
            .unwrap_or_default();
    let visible: std::collections::HashSet<String> =
        std::collections::HashSet::from_iter(context.visible_account_ids().await);
    let summaries: Vec<AccountSummary> = accounts
        .into_iter()
        .filter(|account| visible.contains(&account.email))
        .map(|account| AccountSummary {
            is_primary: account.email == primary,
            email: account.email,
            nickname: account.nickname,
            provider: account.provider,
            status: account.status,
        })
        .collect();
    let count = summaries.len() as i64;
    ok(
        ListAccountsOut {
            accounts: summaries,
        },
        None,
        None,
        None,
        Some(count),
    )
}

// ---- search_threads -------------------------------------------------------

async fn search_threads(context: &ToolContext, arguments: Option<JsonObject>) -> ToolReturn {
    if let Err(ret) = access_ok(context) {
        return ret;
    }
    let input: SearchThreadsIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    if input.query.trim().is_empty() {
        return fail(
            "query must not be empty",
            McpActivityOutcome::Refused,
            None,
            None,
            None,
        );
    }
    if input.query.chars().count() > 2000 {
        return fail(
            "query is too long",
            McpActivityOutcome::Refused,
            None,
            None,
            None,
        );
    }
    let scoped = match scoped_accounts(context, input.account_id.clone()).await {
        Ok(scoped) => scoped,
        Err(ret) => return ret,
    };
    let (limit, offset) = page_params(input.limit, input.offset);
    // Fetch one past the page so `has_more` is real, not guessed.
    let request = crate::models::SearchThreadsRequest {
        query: input.query.clone(),
        limit: Some(limit + 1),
        offset: Some(offset),
        include_archived: input.include_archived,
    };
    let filter = account_filter(&scoped);
    let database = context.database.clone();
    let threads =
        crate::run_database_task(move || database.search_threads(&request, filter.as_deref()))
            .await;
    let threads = match threads {
        Ok(threads) => threads,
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
    let visible: std::collections::HashSet<String> =
        std::collections::HashSet::from_iter(scoped.clone());
    let mut summaries: Vec<ThreadSummary> = threads
        .into_iter()
        .filter(|thread| visible.contains(&thread.account_id))
        .map(ThreadSummary::from)
        .collect();
    let has_more = summaries.len() > limit;
    summaries.truncate(limit);
    let count = summaries.len() as i64;
    let cache_note = (count == 0).then_some(
        "No matches in the local cache. Search covers mail already on this device only; \
         older mail may no longer be on this device."
            .to_string(),
    );
    ok(
        SearchThreadsOut {
            threads: summaries,
            has_more,
            cache_note,
        },
        input.account_id.as_deref(),
        None,
        None,
        Some(count),
    )
}

// ---- list_threads ---------------------------------------------------------

async fn list_threads(context: &ToolContext, arguments: Option<JsonObject>) -> ToolReturn {
    if let Err(ret) = access_ok(context) {
        return ret;
    }
    let input: ListThreadsIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    if let Some(split) = &input.split_inbox_id {
        if let Err(ret) = check_id("split_inbox_id", split) {
            return ret;
        }
        return list_split_threads(context, &input, split).await;
    }
    let scoped = match scoped_accounts(context, input.account_id.clone()).await {
        Ok(scoped) => scoped,
        Err(ret) => return ret,
    };
    if input.view == "today" {
        return list_today(context, &input, &scoped).await;
    }
    let (limit, offset) = page_params(input.limit, input.offset);
    let filter = account_filter(&scoped);
    let database = context.database.clone();
    let view = input.view.clone();
    let page = crate::run_database_task(move || {
        let db = &database;
        let account = filter.as_deref();
        match view.as_str() {
            "inbox" => db.list_threads_page(account, offset, limit),
            "starred" => db.list_starred_page(account, offset, limit),
            "sent" => db.list_sent_page(account, offset, limit),
            "snoozed" => db.list_snoozed_page(account, offset, limit),
            "trash" => db.list_trash_page(account, offset, limit),
            "all_mail" => db.list_all_mail_page(account, offset, limit),
            _ => Err(crate::db::DatabaseError::invalid(format!(
                "unknown view: {view}"
            ))),
        }
    })
    .await;
    let page = match page {
        Ok(page) => page,
        Err(crate::AppError::Database(crate::db::DatabaseError::Validation(message)))
        | Err(crate::AppError::Database(crate::db::DatabaseError::Corrupt(message))) => {
            return fail(
                message,
                McpActivityOutcome::Refused,
                input.account_id.as_deref(),
                None,
                None,
            )
        }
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
    let visible: std::collections::HashSet<String> =
        std::collections::HashSet::from_iter(scoped.clone());
    let mut summaries: Vec<ThreadSummary> = page
        .threads
        .into_iter()
        .filter(|thread| visible.contains(&thread.account_id))
        .filter(|thread| !input.unread_only.unwrap_or(false) || thread.unread)
        .map(ThreadSummary::from)
        .collect();
    let has_more = summaries.len() > limit;
    summaries.truncate(limit);
    let count = summaries.len() as i64;
    ok(
        ListThreadsOut {
            threads: summaries,
            has_more: has_more || page.has_more,
        },
        input.account_id.as_deref(),
        None,
        None,
        Some(count),
    )
}

async fn list_today(context: &ToolContext, input: &ListThreadsIn, scoped: &[String]) -> ToolReturn {
    let (limit, offset) = page_params(input.limit, input.offset);
    let database = context.database.clone();
    let accounts = scoped.to_vec();
    let collected = crate::run_database_task(move || {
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
    let mut threads = match collected {
        Ok(threads) => threads,
        Err(error) => return db_fail(error.to_string()),
    };
    threads.sort_by(|a, b| {
        b.last_received_at
            .cmp(&a.last_received_at)
            .then_with(|| a.id.cmp(&b.id))
    });
    let mut summaries: Vec<ThreadSummary> = threads
        .into_iter()
        .filter(|thread| !input.unread_only.unwrap_or(false) || thread.unread)
        .map(ThreadSummary::from)
        .collect();
    let total = summaries.len();
    let end = offset.saturating_add(limit).min(total);
    let start = offset.min(total);
    let has_more = end < total;
    summaries = summaries[start..end].to_vec();
    let count = summaries.len() as i64;
    ok(
        ListThreadsOut {
            threads: summaries,
            has_more,
        },
        input.account_id.as_deref(),
        None,
        None,
        Some(count),
    )
}

async fn list_split_threads(
    context: &ToolContext,
    input: &ListThreadsIn,
    split_id: &str,
) -> ToolReturn {
    let database = context.database.clone();
    let split_id = split_id.to_string();
    let split = crate::run_database_task(move || {
        database
            .list_split_inboxes()
            .map(|splits| splits.into_iter().find(|split| split.id == split_id))
    })
    .await;
    let split = match split {
        Ok(Some(split)) => split,
        Ok(None) => {
            return fail(
                "split inbox not found or not visible",
                McpActivityOutcome::Refused,
                None,
                None,
                None,
            )
        }
        Err(error) => return db_fail(error.to_string()),
    };
    if !context.is_account_visible(&split.account_id).await {
        return fail(
            "split inbox not found or not visible",
            McpActivityOutcome::Refused,
            Some(&split.account_id),
            None,
            None,
        );
    }
    let (limit, offset) = page_params(input.limit, input.offset);
    let database = context.database.clone();
    let split_id = split.id.clone();
    let page =
        crate::run_database_task(move || database.list_split_inbox_page(&split_id, offset, limit))
            .await;
    let page = match page {
        Ok(page) => page,
        Err(error) => return db_fail(error.to_string()),
    };
    let mut summaries: Vec<ThreadSummary> = page
        .threads
        .into_iter()
        .filter(|thread| !input.unread_only.unwrap_or(false) || thread.unread)
        .map(ThreadSummary::from)
        .collect();
    let has_more = summaries.len() > limit;
    summaries.truncate(limit);
    let count = summaries.len() as i64;
    ok(
        ListThreadsOut {
            threads: summaries,
            has_more: has_more || page.has_more,
        },
        Some(&split.account_id),
        None,
        None,
        Some(count),
    )
}

// ---- get_thread -----------------------------------------------------------

async fn get_thread(context: &ToolContext, arguments: Option<JsonObject>) -> ToolReturn {
    if let Err(ret) = access_ok(context) {
        return ret;
    }
    let input: GetThreadIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    if let Err(ret) = check_id("thread_id", &input.thread_id) {
        return ret;
    }
    let Some((account_prefix, _)) = input.thread_id.split_once(':') else {
        return fail(
            "thread_id must be in the form account:provider_thread_id",
            McpActivityOutcome::Refused,
            None,
            Some(&input.thread_id),
            None,
        );
    };
    let account_prefix = account_prefix.to_string();
    if !context.is_account_visible(&account_prefix).await {
        return fail(
            "thread not found",
            McpActivityOutcome::Refused,
            Some(&account_prefix),
            Some(&input.thread_id),
            None,
        );
    }
    let database = context.database.clone();
    let thread_id = input.thread_id.clone();
    let detail = crate::run_database_task(move || database.get_thread(&thread_id)).await;
    let detail = match detail {
        Ok(detail) => detail,
        Err(error) => {
            let (message, outcome) = map_db_error(error);
            return fail(
                message,
                outcome,
                Some(&account_prefix),
                Some(&input.thread_id),
                None,
            );
        }
    };
    let (limit, offset) = (thread_window(input.limit), window_offset(input.offset));
    let total = detail.messages.len();
    // Fold quoted history oldest-first, remembering each kept body.
    let mut history = crate::quoted_history::ThreadHistory::default();
    let folded: Vec<(String, bool, bool)> = detail
        .messages
        .iter()
        .map(|message| fold_body(&mut history, &message.body_text))
        .collect();
    // Newest first.
    let order: Vec<usize> = (0..total).rev().collect();
    let window: Vec<usize> = order.iter().skip(offset).take(limit).copied().collect();
    let messages: Vec<ThreadMessage> = window
        .iter()
        .map(|index| {
            let message = &detail.messages[*index];
            let (body_text, truncated, quoted_folded) = folded[*index].clone();
            ThreadMessage {
                id: message.id.clone(),
                sender: message.sender.clone(),
                recipients: message.recipients.clone(),
                cc: message.cc.clone(),
                sent_at: message.sent_at.clone(),
                body_text,
                truncated,
                quoted_folded,
            }
        })
        .collect();
    // Older than the window, as headers, oldest first.
    let older_start = offset + window.len();
    let older: Vec<usize> = (0..total.saturating_sub(older_start))
        .map(|i| total - 1 - (older_start + i))
        .take(crate::mcp::policy::PAGE_MAX)
        .collect();
    let older_headers: Vec<MessageHeader> = older
        .iter()
        .map(|index| {
            let message = &detail.messages[*index];
            MessageHeader {
                id: message.id.clone(),
                sender: message.sender.clone(),
                sent_at: message.sent_at.clone(),
            }
        })
        .collect();
    let has_more = older_start < total;
    let summary = ThreadSummary::from(detail.thread.clone());
    let count = messages.len() as i64;
    ok(
        GetThreadOut {
            thread: summary,
            messages,
            older_headers,
            total_messages: total,
            has_more,
        },
        Some(&detail.thread.account_id),
        Some(&input.thread_id),
        None,
        Some(count),
    )
}

// ---- get_message ----------------------------------------------------------

async fn get_message(context: &ToolContext, arguments: Option<JsonObject>) -> ToolReturn {
    if let Err(ret) = access_ok(context) {
        return ret;
    }
    let input: GetMessageIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    if let Err(ret) = check_id("thread_id", &input.thread_id) {
        return ret;
    }
    if let Err(ret) = check_id("message_id", &input.message_id) {
        return ret;
    }
    let Some((account_prefix, _)) = input.thread_id.split_once(':') else {
        return fail(
            "thread_id must be in the form account:provider_thread_id",
            McpActivityOutcome::Refused,
            None,
            Some(&input.thread_id),
            None,
        );
    };
    let account_prefix = account_prefix.to_string();
    if !context.is_account_visible(&account_prefix).await {
        return fail(
            "message not found",
            McpActivityOutcome::Refused,
            Some(&account_prefix),
            Some(&input.thread_id),
            None,
        );
    }
    let database = context.database.clone();
    let thread_id = input.thread_id.clone();
    let message_id = input.message_id.clone();
    let body =
        crate::run_database_task(move || database.get_reader_message_body(&thread_id, &message_id))
            .await;
    let body = match body {
        Ok(body) => body,
        Err(error) => {
            let (message, outcome) = map_db_error(error);
            return fail(
                message,
                outcome,
                Some(&account_prefix),
                Some(&input.thread_id),
                None,
            );
        }
    };
    let include_quoted = input.include_quoted_history.unwrap_or(false);
    // Full bodies (ascending) so the history can fold the quoted part.
    let database = context.database.clone();
    let thread_id = input.thread_id.clone();
    let detail = crate::run_database_task(move || database.get_thread(&thread_id)).await;
    let detail = match detail {
        Ok(detail) => detail,
        Err(error) => {
            let (message, outcome) = map_db_error(error);
            return fail(
                message,
                outcome,
                Some(&account_prefix),
                Some(&input.thread_id),
                None,
            );
        }
    };
    let Some(meta) = detail.messages.iter().find(|m| m.id == input.message_id) else {
        return fail(
            "message not found",
            McpActivityOutcome::Refused,
            Some(&account_prefix),
            Some(&input.thread_id),
            None,
        );
    };
    let message = FullMessage {
        body_text: body.body_text,
        truncated: false,
        quoted_folded: false,
        id: meta.id.clone(),
        thread_id: detail.thread.id.clone(),
        sender: meta.sender.clone(),
        recipients: meta.recipients.clone(),
        cc: meta.cc.clone(),
        sent_at: meta.sent_at.clone(),
        attachments: attachment_metas(&meta.attachments),
    };
    let mut message = message;
    if include_quoted {
        let (kept, truncated) =
            policy::truncate_chars(&message.body_text.clone(), policy::MESSAGE_BODY_CHARS);
        message.body_text = kept;
        message.truncated = truncated;
    } else {
        let mut history = crate::quoted_history::ThreadHistory::default();
        for earlier in &detail.messages {
            if earlier.id == message.id {
                break;
            }
            history.remember(&earlier.body_text);
        }
        let body_text = message.body_text.clone();
        let new_len = history.new_text_len(&body_text);
        let folded = new_len < body_text.len();
        let new_text = if folded {
            body_text[..new_len].trim_end()
        } else {
            body_text.as_str()
        };
        let (kept, truncated) = policy::truncate_chars(new_text, policy::MESSAGE_BODY_CHARS);
        message.body_text = kept;
        message.truncated = truncated;
        message.quoted_folded = folded;
    }
    ok(
        GetMessageOut { message },
        Some(&account_prefix),
        Some(&input.thread_id),
        None,
        Some(1),
    )
}

// ---- get_attachment_text --------------------------------------------------

async fn get_attachment_text(context: &ToolContext, arguments: Option<JsonObject>) -> ToolReturn {
    if let Err(ret) = access_ok(context) {
        return ret;
    }
    let input: GetAttachmentTextIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    if let Err(ret) = check_id("message_id", &input.message_id) {
        return ret;
    }
    if let Err(ret) = check_id("attachment_id", &input.attachment_id) {
        return ret;
    }
    let database = context.database.clone();
    let message_id = input.message_id.clone();
    let account = crate::run_database_task(move || database.attachment_message(&message_id)).await;
    let (account_id, _) = match account {
        Ok(known) => known,
        Err(error) => {
            let (message, outcome) = map_db_error(error);
            return fail(message, outcome, None, None, None);
        }
    };
    if !context.is_account_visible(&account_id).await {
        return fail(
            "attachment not found",
            McpActivityOutcome::Refused,
            Some(&account_id),
            None,
            None,
        );
    }
    let loaded = crate::services::load_attachment(
        context.database.clone(),
        &context.correspondence,
        &input.message_id,
        &input.attachment_id,
    )
    .await;
    let (filename, mime_type, bytes) = match loaded {
        Ok(loaded) => loaded,
        Err(error) => {
            return fail(
                error.to_string(),
                McpActivityOutcome::Error,
                Some(&account_id),
                None,
                None,
            )
        }
    };
    let kind = match crate::attachment_text::kind_for(&filename, &mime_type) {
        Some(kind) => kind,
        None => {
            return fail(
                format!("no readable text for {filename}"),
                McpActivityOutcome::Refused,
                Some(&account_id),
                None,
                None,
            )
        }
    };
    let pdf_command = match crate::pdf_worker::WorkerCommand::current_exe() {
        Ok(command) => command,
        Err(_) => {
            return fail(
                "couldn't start the document reader",
                McpActivityOutcome::Error,
                Some(&account_id),
                None,
                None,
            )
        }
    };
    // PDFs go through the killable worker and everything has a deadline,
    // exactly as Thread Chat reads attachments.
    let extracted = match crate::services::extract_attachment_text(
        kind,
        &filename,
        bytes,
        crate::attachment_text::ATTACHMENT_EXTRACT_TIMEOUT,
        &pdf_command,
    )
    .await
    {
        Ok(extracted) => extracted,
        Err(reason) => {
            return fail(
                reason,
                McpActivityOutcome::Error,
                Some(&account_id),
                None,
                None,
            )
        }
    };
    ok(
        GetAttachmentTextOut {
            filename,
            mime_type,
            text: extracted.text,
            truncated: extracted.truncated,
        },
        Some(&account_id),
        None,
        None,
        Some(1),
    )
}

// ---- list_labels ----------------------------------------------------------

async fn list_labels(context: &ToolContext, arguments: Option<JsonObject>) -> ToolReturn {
    if let Err(ret) = access_ok(context) {
        return ret;
    }
    let input: ListLabelsIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    let scoped = match scoped_accounts(context, input.account_id.clone()).await {
        Ok(scoped) => scoped,
        Err(ret) => return ret,
    };
    let database = context.database.clone();
    let accounts = scoped.clone();
    let labels = crate::run_database_task(move || {
        let mut labels = Vec::new();
        for account in &accounts {
            for label in database.cached_account_labels(account)? {
                labels.push(LabelSummary {
                    account_id: account.clone(),
                    id: label.id,
                    name: label.name,
                    kind: label.kind,
                });
            }
        }
        Ok::<_, crate::db::DatabaseError>(labels)
    })
    .await;
    let labels = match labels {
        Ok(labels) => labels,
        Err(error) => return db_fail(error.to_string()),
    };
    let count = labels.len() as i64;
    ok(
        ListLabelsOut { labels },
        input.account_id.as_deref(),
        None,
        None,
        Some(count),
    )
}

// ---- list_splits ----------------------------------------------------------

async fn list_splits(context: &ToolContext) -> ToolReturn {
    if let Err(ret) = access_ok(context) {
        return ret;
    }
    let database = context.database.clone();
    let data = crate::run_database_task(move || {
        let splits = database.list_split_inboxes()?;
        let counts = database.mailbox_unread_counts(None)?;
        Ok::<_, crate::db::DatabaseError>((splits, counts))
    })
    .await;
    let (splits, counts) = match data {
        Ok(data) => data,
        Err(error) => return db_fail(error.to_string()),
    };
    let visible: std::collections::HashSet<String> =
        std::collections::HashSet::from_iter(context.visible_account_ids().await);
    let summaries: Vec<SplitSummary> = splits
        .into_iter()
        .filter(|split| visible.contains(&split.account_id))
        .map(|split| {
            let unread = counts.splits.get(&split.id).copied().unwrap_or(0);
            let total = counts.split_totals.get(&split.id).copied().unwrap_or(0);
            SplitSummary {
                id: split.id,
                name: split.name,
                match_kind: split.match_kind,
                match_value: split.match_value,
                account_id: split.account_id,
                unread_count: unread,
                total_count: total,
            }
        })
        .collect();
    let count = summaries.len() as i64;
    ok(
        ListSplitsOut { splits: summaries },
        None,
        None,
        None,
        Some(count),
    )
}

// ---- list_drafts ----------------------------------------------------------

async fn list_drafts(context: &ToolContext, arguments: Option<JsonObject>) -> ToolReturn {
    if let Err(ret) = access_ok(context) {
        return ret;
    }
    let input: ListDraftsIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    let scoped = match scoped_accounts(context, input.account_id.clone()).await {
        Ok(scoped) => scoped,
        Err(ret) => return ret,
    };
    let (limit, offset) = page_params(input.limit, input.offset);
    let database = context.database.clone();
    let summaries = crate::run_database_task(move || database.draft_summaries()).await;
    let summaries = match summaries {
        Ok(summaries) => summaries,
        Err(error) => return db_fail(error.to_string()),
    };
    let visible: std::collections::HashSet<String> =
        std::collections::HashSet::from_iter(scoped.clone());
    let mut drafts: Vec<DraftSummary> = summaries
        .into_iter()
        .filter(|draft| visible.contains(&draft.account))
        .map(|draft| DraftSummary {
            id: draft.id,
            revision: draft.revision,
            account: draft.account,
            from: draft.from,
            mode: draft.mode,
            thread_id: draft.thread_id,
            to: draft.to,
            cc: draft.cc,
            bcc: draft.bcc,
            subject: draft.subject,
            updated_at: draft.updated_at,
            preview: draft.preview,
            has_attachments: draft.has_attachments,
        })
        .collect();
    let total = drafts.len();
    let start = offset.min(total);
    let end = offset.saturating_add(limit).min(total);
    let has_more = end < total;
    drafts = drafts[start..end].to_vec();
    let count = drafts.len() as i64;
    ok(
        ListDraftsOut { drafts, has_more },
        input.account_id.as_deref(),
        None,
        None,
        Some(count),
    )
}

// ---- get_draft ------------------------------------------------------------

async fn get_draft(context: &ToolContext, arguments: Option<JsonObject>) -> ToolReturn {
    if let Err(ret) = access_ok(context) {
        return ret;
    }
    let input: GetDraftIn = match parse(arguments) {
        Ok(input) => input,
        Err(ret) => return ret,
    };
    if let Err(ret) = check_id("draft_id", &input.draft_id) {
        return ret;
    }
    let database = context.database.clone();
    let draft_id = input.draft_id.clone();
    let draft = crate::run_database_task(move || database.draft(&draft_id)).await;
    let draft = match draft {
        Ok(draft) => draft,
        Err(error) => {
            let (message, outcome) = map_db_error(error);
            return fail(message, outcome, None, None, Some(&input.draft_id));
        }
    };
    if !context.is_account_visible(&draft.account).await {
        return fail(
            "draft not found",
            McpActivityOutcome::Refused,
            Some(&draft.account),
            draft.thread_id.as_deref(),
            Some(&input.draft_id),
        );
    }
    let (body_text, truncated) = policy::truncate_chars(&draft.body, policy::MESSAGE_BODY_CHARS);
    let detail = DraftDetail {
        attachments: draft
            .attachments
            .iter()
            .map(|attachment| crate::mcp::schema::AttachmentMeta {
                id: attachment.id.clone(),
                filename: attachment.name.clone(),
                mime_type: attachment.mime.clone(),
                size: attachment.size,
            })
            .collect(),
        id: draft.id.clone(),
        revision: draft.revision,
        account: draft.account.clone(),
        from: draft.from.clone(),
        mode: draft.mode.clone(),
        thread_id: draft.thread_id.clone(),
        to: draft.to.clone(),
        cc: draft.cc.clone(),
        bcc: draft.bcc.clone(),
        subject: draft.subject.clone(),
        body_text,
        truncated,
        updated_at: draft.updated_at,
    };
    ok(
        GetDraftOut { draft: detail },
        Some(&draft.account),
        draft.thread_id.as_deref(),
        Some(&input.draft_id),
        Some(1),
    )
}
