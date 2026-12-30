//! Stage 1: reading mail (`docs/mcp-server-design.md`, Stage 1 table).
//! Every tool here is read-only and allowed at every access level (it
//! calls `require_access(ReadOnly)` so the helper stays honest); later
//! stages refuse below their level. Tool code calls the same
//! `Database`/`Correspondence` methods the Tauri commands use, and the
//! visible-account filter runs before any mail is read.

use super::{
    check_id, fail, input_schema, map_db_error, ok, output_schema, parse, read_access_ok,
    read_annotations, scoped_accounts, ToolReturn, UNTRUSTED_GUARD,
};
use crate::db::mcp::McpActivityOutcome;
use crate::mcp::host::ToolContext;
use crate::mcp::policy;
use crate::mcp::schema::{
    AccountSummary, DraftDetail, DraftMode, DraftSummary, EmptyIn, FullMessage,
    GetAttachmentTextIn, GetAttachmentTextOut, GetDraftIn, GetDraftOut, GetMessageIn,
    GetMessageOut, GetThreadIn, GetThreadOut, LabelSummary, ListAccountsOut, ListDraftsIn,
    ListDraftsOut, ListLabelsIn, ListLabelsOut, ListSplitsOut, ListThreadsIn, ListThreadsOut,
    MessageHeader, SearchThreadsIn, SearchThreadsOut, ServerSearchSummary, SplitSummary,
    ThreadMessage, ThreadSummary,
};
use rmcp::model::{JsonObject, Tool};

// ---- definitions ----------------------------------------------------------

fn define_list_accounts() -> Tool {
    define(
        "list_accounts",
        "List the mail accounts visible to this assistant.",
        input_schema::<EmptyIn>(),
        output_schema::<ListAccountsOut>(),
        false,
    )
}

fn define_search_threads() -> Tool {
    define(
        "search_threads",
        "Search thread subjects, senders, recipients, and bodies with the app's search language (from:, to:, subject:, label:, in:, before:, after:, is:unread, is:starred, has:attachment, quoted phrases). By default the search runs over mail already on this device only; `includeServer: true` asks the mail server for older matches on visible accounts before searching locally.",
        input_schema::<SearchThreadsIn>(),
        output_schema::<SearchThreadsOut>(),
        true,
    )
}

fn define_list_threads() -> Tool {
    define(
        "list_threads",
        "List threads in one mailbox view (inbox, starred, sent, snoozed, trash, all_mail, today) or one Split Inbox.",
        input_schema::<ListThreadsIn>(),
        output_schema::<ListThreadsOut>(),
        false,
    )
}

fn define_get_thread() -> Tool {
    define(
        "get_thread",
        "Read one thread's newest messages in full, with quoted history folded, plus headers for older messages.",
        input_schema::<GetThreadIn>(),
        output_schema::<GetThreadOut>(),
        false,
    )
}

fn define_get_message() -> Tool {
    define(
        "get_message",
        "Read one message in full, with quoted history folded unless asked for.",
        input_schema::<GetMessageIn>(),
        output_schema::<GetMessageOut>(),
        false,
    )
}

fn define_get_attachment_text() -> Tool {
    define(
        "get_attachment_text",
        "Extract the readable text of one attachment (text, PDF, Word, Excel, PowerPoint). It may reach the mail server when the attachment is not already on this device.",
        input_schema::<GetAttachmentTextIn>(),
        output_schema::<GetAttachmentTextOut>(),
        true,
    )
}

fn define_list_labels() -> Tool {
    define(
        "list_labels",
        "List the cached labels for one account, or for every visible account.",
        input_schema::<ListLabelsIn>(),
        output_schema::<ListLabelsOut>(),
        false,
    )
}

fn define_list_splits() -> Tool {
    define(
        "list_splits",
        "List the Split Inboxes with their unread and total counts.",
        input_schema::<EmptyIn>(),
        output_schema::<ListSplitsOut>(),
        false,
    )
}

fn define_list_drafts() -> Tool {
    define(
        "list_drafts",
        "List drafts with recipients, subject, and preview.",
        input_schema::<ListDraftsIn>(),
        output_schema::<ListDraftsOut>(),
        false,
    )
}

fn define_get_draft() -> Tool {
    define(
        "get_draft",
        "Read one draft in full.",
        input_schema::<GetDraftIn>(),
        output_schema::<GetDraftOut>(),
        false,
    )
}

crate::mcp_handler!(handle_list_accounts, list_accounts, no_args);
crate::mcp_handler!(handle_search_threads, search_threads);
crate::mcp_handler!(handle_list_threads, list_threads);
crate::mcp_handler!(handle_get_thread, get_thread);
crate::mcp_handler!(handle_get_message, get_message);
crate::mcp_handler!(handle_get_attachment_text, get_attachment_text);
crate::mcp_handler!(handle_list_labels, list_labels);
crate::mcp_handler!(handle_list_splits, list_splits, no_args);
crate::mcp_handler!(handle_list_drafts, list_drafts);
crate::mcp_handler!(handle_get_draft, get_draft);

pub(super) const TOOLS: &[super::ToolSpec] = &[
    crate::mcp_tool_spec!("list_accounts", define_list_accounts, handle_list_accounts),
    crate::mcp_tool_spec!(
        "search_threads",
        define_search_threads,
        handle_search_threads
    ),
    crate::mcp_tool_spec!("list_threads", define_list_threads, handle_list_threads),
    crate::mcp_tool_spec!("get_thread", define_get_thread, handle_get_thread),
    crate::mcp_tool_spec!("get_message", define_get_message, handle_get_message),
    crate::mcp_tool_spec!(
        "get_attachment_text",
        define_get_attachment_text,
        handle_get_attachment_text
    ),
    crate::mcp_tool_spec!("list_labels", define_list_labels, handle_list_labels),
    crate::mcp_tool_spec!("list_splits", define_list_splits, handle_list_splits),
    crate::mcp_tool_spec!("list_drafts", define_list_drafts, handle_list_drafts),
    crate::mcp_tool_spec!("get_draft", define_get_draft, handle_get_draft),
];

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

// ---- dispatch -------------------------------------------------------------

// ---- helpers --------------------------------------------------------------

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

fn window_offset(offset: Option<i64>) -> usize {
    offset.unwrap_or(0).clamp(0, 1_000_000) as usize
}

fn db_fail(message: impl Into<String>) -> ToolReturn {
    fail(message, McpActivityOutcome::Error, None, None, None)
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
    if let Err(ret) = read_access_ok(context) {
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
    if let Err(ret) = read_access_ok(context) {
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
    // Opt-in server backfill runs before the local search so older hits
    // it ingests are in the cache it reads. A failure here never fails
    // the search: the local matches still return, with any successful
    // account counts preserved alongside the error. Without
    // `includeServer: true` this makes no network calls at all.
    let server_search = if input.include_server == Some(true) {
        let (report, errors) = crate::services::sync::backfill_search_with_partial(
            &context.correspondence.accounts,
            &input.query,
            Some(&scoped),
        )
        .await;
        Some(server_search_summary(&report, &errors))
    } else {
        None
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
            server_search,
        },
        input.account_id.as_deref(),
        None,
        None,
        Some(count),
    )
}

/// Words one backfill report into the wire summary. A report where no
/// account searched the server (offline, not connected, or no
/// server-search capability) reads as `unavailable`, not `complete`:
/// the assistant must not be told older mail was checked when it was
/// not reachable.
fn server_search_summary(
    report: &crate::provider::SearchReport,
    errors: &[String],
) -> ServerSearchSummary {
    use crate::provider::{PartialSearchReason, SearchReportStatus, SkipSearchReason};
    let error = (!errors.is_empty()).then(|| errors.join("\n"));
    let (mut status, reasons) = match &report.status {
        SearchReportStatus::Complete => {
            if report.server_searched_accounts == 0 {
                ("unavailable".to_string(), Vec::new())
            } else {
                ("complete".to_string(), Vec::new())
            }
        }
        SearchReportStatus::Partial { reasons } => (
            "partial".to_string(),
            reasons
                .iter()
                .map(|reason| match reason {
                    PartialSearchReason::Deadline => "deadline",
                    PartialSearchReason::Budget => "budget",
                    PartialSearchReason::FolderError => "folder_error",
                })
                .map(str::to_string)
                .collect(),
        ),
        SearchReportStatus::Skipped { reasons } => (
            "skipped".to_string(),
            reasons
                .iter()
                .map(|reason| match reason {
                    SkipSearchReason::Unsupported => "unsupported",
                })
                .map(str::to_string)
                .collect(),
        ),
        SearchReportStatus::NoServerMatches { .. } => ("no_server_matches".to_string(), Vec::new()),
    };
    if error.is_some() {
        status = if report.server_searched_accounts > 0 {
            "partial".to_string()
        } else {
            "unavailable".to_string()
        };
    }
    ServerSearchSummary {
        status,
        fetched: report.server_searched_accounts,
        reasons,
        error,
    }
}

// ---- list_threads ---------------------------------------------------------

async fn list_threads(context: &ToolContext, arguments: Option<JsonObject>) -> ToolReturn {
    if let Err(ret) = read_access_ok(context) {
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
    if let Err(ret) = read_access_ok(context) {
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
    let (limit, offset) = (
        policy::thread_window(input.limit),
        window_offset(input.offset),
    );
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
    if let Err(ret) = read_access_ok(context) {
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
    if let Err(ret) = read_access_ok(context) {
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
    // The extractor already stops at this cap; applying the policy limit
    // here keeps the tool's bound in one place even if the extractor's
    // changes.
    let (text, capped) = policy::truncate_chars(&extracted.text, policy::ATTACHMENT_TEXT_CHARS);
    ok(
        GetAttachmentTextOut {
            filename,
            mime_type,
            text,
            truncated: extracted.truncated || capped,
        },
        Some(&account_id),
        None,
        None,
        Some(1),
    )
}

// ---- list_labels ----------------------------------------------------------

async fn list_labels(context: &ToolContext, arguments: Option<JsonObject>) -> ToolReturn {
    if let Err(ret) = read_access_ok(context) {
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
    if let Err(ret) = read_access_ok(context) {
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
    if let Err(ret) = read_access_ok(context) {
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
    let mut drafts: Vec<DraftSummary> = Vec::new();
    for draft in summaries
        .into_iter()
        .filter(|draft| visible.contains(&draft.account))
    {
        let mode = match DraftMode::try_from(draft.mode.as_str()) {
            Ok(mode) => mode,
            Err(error) => {
                return fail(
                    format!("invalid draft mode {:?}: {error}", draft.mode),
                    McpActivityOutcome::Refused,
                    Some(&draft.account),
                    draft.thread_id.as_deref(),
                    Some(&draft.id),
                )
            }
        };
        drafts.push(DraftSummary {
            id: draft.id,
            revision: draft.revision,
            account: draft.account,
            from: draft.from,
            mode,
            thread_id: draft.thread_id,
            to: draft.to,
            cc: draft.cc,
            bcc: draft.bcc,
            subject: draft.subject,
            updated_at: draft.updated_at,
            preview: draft.preview,
            has_attachments: draft.has_attachments,
        });
    }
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
    if let Err(ret) = read_access_ok(context) {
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
    let mode = match DraftMode::try_from(draft.mode.as_str()) {
        Ok(mode) => mode,
        Err(error) => {
            return fail(
                format!("invalid draft mode {:?}: {error}", draft.mode),
                McpActivityOutcome::Refused,
                Some(&draft.account),
                draft.thread_id.as_deref(),
                Some(&input.draft_id),
            )
        }
    };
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
        mode,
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

#[cfg(test)]
mod tests {
    use crate::db::mcp::{McpAccessLevel, McpSettings};
    use crate::db::Database;
    use crate::mcp::host::{SessionAuth, ToolContext};
    use rmcp::model::JsonObject;
    use serde_json::{json, Value};
    use std::collections::BTreeSet;
    use std::sync::{Arc, RwLock};

    const VISIBLE: &str = "you@example.com";
    const HIDDEN: &str = "hidden@example.com";

    fn context(database: Arc<Database>) -> ToolContext {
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
                access_level: McpAccessLevel::ReadOnly,
                visible_accounts: Some(BTreeSet::from([VISIBLE.to_string()])),
                ..Default::default()
            })),
            client_name: Arc::new(RwLock::new("MailReadTest".to_string())),
            client_version: Arc::new(RwLock::new("test".to_string())),
            session_id: "mail-read-session".to_string(),
            approvals: Arc::new(crate::mcp::approval::ApprovalRegistry::new()),
            tool_call_permits: Arc::new(tokio::sync::Semaphore::new(
                crate::mcp::policy::MAX_CONCURRENT_TOOL_CALLS,
            )),
            session_auth: Arc::new(RwLock::new(SessionAuth::Interactive)),
        }
    }

    fn seeded_context() -> ToolContext {
        let database = Arc::new(Database::open_memory());
        database.adopt_account(VISIBLE).unwrap();
        database.adopt_account(HIDDEN).unwrap();
        let visible_message = crate::db::test_support::message(
            "msg-visible",
            "conv-visible",
            "2026-03-05T14:15:00Z",
            "roadmap visible body",
        );
        database.upsert_thread(VISIBLE, &[visible_message]).unwrap();
        let hidden_message = crate::db::test_support::message(
            "msg-hidden",
            "conv-hidden",
            "2026-03-05T14:15:00Z",
            "roadmap hidden body",
        );
        database.upsert_thread(HIDDEN, &[hidden_message]).unwrap();
        context(database)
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

    fn assert_visible_only(value: &Value) {
        let serialized = value.to_string();
        assert!(!serialized.contains(HIDDEN), "{serialized}");
        if let Some(threads) = value["threads"].as_array() {
            for thread in threads {
                assert_eq!(thread["accountId"], json!(VISIBLE), "{serialized}");
            }
        }
    }

    #[tokio::test]
    async fn search_without_include_server_makes_no_server_search() {
        let context = seeded_context();
        for request in [
            json!({ "query": "roadmap" }),
            json!({ "query": "roadmap", "includeServer": false }),
            json!({ "query": "roadmap", "includeServer": null }),
        ] {
            let result =
                crate::mcp::tools::dispatch(&context, "search_threads", args(request)).await;
            assert_eq!(result.result.is_error, Some(false));
            let value = structured(&result);
            assert_eq!(value["serverSearch"], Value::Null, "{value}");
            assert_visible_only(&value);
            let threads = value["threads"].as_array().expect("threads array");
            assert_eq!(threads.len(), 1, "{value}");
        }
    }

    #[tokio::test]
    async fn search_with_include_server_degrades_to_unavailable_offline() {
        let context = seeded_context();
        let result = crate::mcp::tools::dispatch(
            &context,
            "search_threads",
            args(json!({ "query": "roadmap", "includeServer": true })),
        )
        .await;
        assert_eq!(result.result.is_error, Some(false));
        let value = structured(&result);
        assert_visible_only(&value);
        let threads = value["threads"].as_array().expect("threads array");
        assert_eq!(threads.len(), 1, "{value}");
        assert_eq!(
            value["serverSearch"]["status"],
            json!("unavailable"),
            "{value}"
        );
        assert_eq!(value["serverSearch"]["fetched"], json!(0), "{value}");
    }

    #[tokio::test]
    async fn search_include_server_refuses_a_hidden_account() {
        let context = seeded_context();
        let result = crate::mcp::tools::dispatch(
            &context,
            "search_threads",
            args(json!({
                "query": "roadmap",
                "accountId": HIDDEN,
                "includeServer": true,
            })),
        )
        .await;
        assert_eq!(result.result.is_error, Some(true));
        assert!(result.result.structured_content.is_none());
    }

    #[test]
    fn server_search_summary_maps_every_report_variant_and_partial_errors() {
        use super::server_search_summary;
        use crate::provider::{
            NoMatchSearchReason, PartialSearchReason, SearchReport, SearchReportStatus,
            SkipSearchReason,
        };

        let none_searched = SearchReport {
            server_searched_accounts: 0,
            status: SearchReportStatus::Complete,
            ..SearchReport::not_searched()
        };
        let summary = server_search_summary(&none_searched, &[]);
        assert_eq!(summary.status, "unavailable");
        assert_eq!(summary.fetched, 0);
        assert!(summary.reasons.is_empty());
        assert!(summary.error.is_none());

        let complete = SearchReport {
            server_searched_accounts: 2,
            status: SearchReportStatus::Complete,
            ..SearchReport::not_searched()
        };
        let summary = server_search_summary(&complete, &[]);
        assert_eq!(summary.status, "complete");
        assert_eq!(summary.fetched, 2);
        assert!(summary.reasons.is_empty());
        assert!(summary.error.is_none());

        let partial = SearchReport {
            server_searched_accounts: 1,
            status: SearchReportStatus::Partial {
                reasons: vec![
                    PartialSearchReason::Deadline,
                    PartialSearchReason::Budget,
                    PartialSearchReason::FolderError,
                ],
            },
            ..SearchReport::not_searched()
        };
        let summary = server_search_summary(&partial, &[]);
        assert_eq!(summary.status, "partial");
        assert_eq!(summary.fetched, 1);
        assert_eq!(summary.reasons, vec!["deadline", "budget", "folder_error"]);
        assert!(summary.error.is_none());

        let skipped = SearchReport {
            server_searched_accounts: 0,
            status: SearchReportStatus::Skipped {
                reasons: vec![SkipSearchReason::Unsupported],
            },
            ..SearchReport::not_searched()
        };
        let summary = server_search_summary(&skipped, &[]);
        assert_eq!(summary.status, "skipped");
        assert_eq!(summary.fetched, 0);
        assert_eq!(summary.reasons, vec!["unsupported"]);
        assert!(summary.error.is_none());

        let no_matches = SearchReport {
            server_searched_accounts: 1,
            status: SearchReportStatus::NoServerMatches {
                reason: NoMatchSearchReason::UnknownName,
            },
            ..SearchReport::not_searched()
        };
        let summary = server_search_summary(&no_matches, &[]);
        assert_eq!(summary.status, "no_server_matches");
        assert_eq!(summary.fetched, 1);
        assert!(summary.reasons.is_empty());
        assert!(summary.error.is_none());

        // Partial multi-account error: preserves fetched > 0 with status = "partial"
        let partial_err = server_search_summary(&complete, &["acct2: offline".to_string()]);
        assert_eq!(partial_err.status, "partial");
        assert_eq!(partial_err.fetched, 2);
        assert_eq!(partial_err.error.as_deref(), Some("acct2: offline"));

        // All-error case: fetched == 0 gives status = "unavailable"
        let all_err = server_search_summary(&none_searched, &["acct1: offline".to_string()]);
        assert_eq!(all_err.status, "unavailable");
        assert_eq!(all_err.fetched, 0);
        assert_eq!(all_err.error.as_deref(), Some("acct1: offline"));
    }

    #[tokio::test]
    async fn stored_invalid_draft_mode_is_refused_not_panicked() {
        use rmcp::model::ContentBlock;

        let context = seeded_context();
        context.settings.write().unwrap().access_level =
            crate::db::mcp::McpAccessLevel::ReadOrganize;
        let mut draft = crate::correspondence::Draft {
            id: "d-bogus".into(),
            revision: 1,
            account: VISIBLE.into(),
            from: None,
            sign: None,
            mode: "bogus".into(),
            source_id: None,
            thread_id: None,
            reply_id: None,
            references: vec![],
            to: "friend@example.com".into(),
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
        context.database.insert_draft(&mut draft).unwrap();

        for (tool, request) in [
            ("list_drafts", json!({})),
            ("get_draft", json!({ "draftId": "d-bogus" })),
            (
                "update_draft",
                json!({ "draftId": "d-bogus", "expectedRevision": 1, "subject": "Changed" }),
            ),
        ] {
            let result = crate::mcp::tools::dispatch(&context, tool, args(request)).await;
            assert_eq!(result.result.is_error, Some(true), "{tool}");
            let text = match result.result.content.first() {
                Some(ContentBlock::Text(text)) => text.text.clone(),
                other => panic!("{tool}: expected refusal text, got {other:?}"),
            };
            assert!(text.contains("invalid draft mode"), "{tool}: {text}");
        }
        let stored = context.database.draft("d-bogus").unwrap();
        assert_eq!(
            stored.revision, 1,
            "refusal must not write or bump revision"
        );
        assert_eq!(stored.subject, "Hi", "refusal must not change the draft");
    }
}
