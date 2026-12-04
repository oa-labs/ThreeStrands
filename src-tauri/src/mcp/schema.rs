//! Tool input and output types for the MCP reading tools
//! (`docs/mcp-server-design.md`, "Tools"). Every tool carries an
//! `outputSchema` and returns `structuredContent` at the same time, and
//! the field names here are what the hand-written schemas in
//! `tools::mail_read` advertise, so the two stay in step by construction
//! (the duplex tests deserialize every result back into these types).
//!
//! Mail content appears only inside these structured fields, never mixed
//! into prose the server writes (see "Treating mail as untrusted").

use serde::{Deserialize, Serialize};

// ---- shared projections ---------------------------------------------------

/// One thread without any message body, for search and list results.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadSummary {
    pub id: String,
    pub subject: String,
    pub snippet: String,
    pub participants: Vec<String>,
    pub last_message_at: String,
    pub last_received_at: String,
    pub unread: bool,
    pub starred: bool,
    pub archived: bool,
    pub trashed: bool,
    pub labels: Vec<String>,
    pub account_id: String,
    pub has_attachments: bool,
    pub snoozed_until: Option<String>,
}

impl From<crate::models::Thread> for ThreadSummary {
    fn from(thread: crate::models::Thread) -> Self {
        Self {
            id: thread.id,
            subject: thread.subject,
            snippet: thread.snippet,
            participants: thread.participants,
            last_message_at: thread.last_message_at,
            last_received_at: thread.last_received_at,
            unread: thread.unread,
            starred: thread.starred,
            archived: thread.archived,
            trashed: thread.trashed,
            labels: thread.labels,
            account_id: thread.account_id,
            has_attachments: thread.has_attachments,
            snoozed_until: thread.snoozed_until,
        }
    }
}

/// One message in full plain text, quoted history folded unless asked for.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadMessage {
    pub id: String,
    pub sender: String,
    pub recipients: Vec<String>,
    pub cc: Vec<String>,
    pub sent_at: String,
    pub body_text: String,
    /// True when the body ran past `MESSAGE_BODY_CHARS` and was kept short.
    pub truncated: bool,
    /// True when quoted history that repeats earlier messages was folded away.
    pub quoted_folded: bool,
}

/// A message header without its body, for messages too old to include in
/// full. The client fetches the body with `get_message`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageHeader {
    pub id: String,
    pub sender: String,
    pub sent_at: String,
}

/// An attachment's name and size, without bytes.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentMeta {
    pub id: String,
    pub filename: String,
    pub mime_type: String,
    pub size: u64,
}

// ---- list_accounts --------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountSummary {
    pub email: String,
    pub nickname: Option<String>,
    pub provider: String,
    pub status: String,
    pub is_primary: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListAccountsOut {
    pub accounts: Vec<AccountSummary>,
}

// ---- search_threads -------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchThreadsIn {
    pub query: String,
    pub account_id: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
    pub include_archived: Option<bool>,
}

impl Default for SearchThreadsIn {
    fn default() -> Self {
        Self {
            query: String::new(),
            account_id: None,
            limit: None,
            offset: None,
            include_archived: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchThreadsOut {
    pub threads: Vec<ThreadSummary>,
    pub has_more: bool,
    /// Set when the local cache has nothing to say: the search runs over
    /// the on-device cache only, and older mail may have left it.
    pub cache_note: Option<String>,
}

// ---- list_threads ---------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListThreadsIn {
    /// One of `inbox`, `starred`, `sent`, `snoozed`, `trash`, `all_mail`,
    /// `today`, or a Split Inbox id (with `split_inbox_id` unset).
    pub view: String,
    pub split_inbox_id: Option<String>,
    pub account_id: Option<String>,
    pub unread_only: Option<bool>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

impl Default for ListThreadsIn {
    fn default() -> Self {
        Self {
            view: "inbox".to_string(),
            split_inbox_id: None,
            account_id: None,
            unread_only: None,
            limit: None,
            offset: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListThreadsOut {
    pub threads: Vec<ThreadSummary>,
    pub has_more: bool,
}

// ---- get_thread -----------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetThreadIn {
    pub thread_id: String,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetThreadOut {
    pub thread: ThreadSummary,
    /// Full messages, newest first, for the requested window. The window
    /// defaults to the newest `THREAD_MESSAGES_LIMIT` messages.
    pub messages: Vec<ThreadMessage>,
    /// Headers of messages older than the window, oldest first.
    pub older_headers: Vec<MessageHeader>,
    pub total_messages: usize,
    /// True when more full messages remain past the window either way.
    pub has_more: bool,
}

// ---- get_message ----------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetMessageIn {
    pub thread_id: String,
    pub message_id: String,
    /// Keep quoted history in the body instead of folding it away.
    pub include_quoted_history: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FullMessage {
    pub id: String,
    pub thread_id: String,
    pub sender: String,
    pub recipients: Vec<String>,
    pub cc: Vec<String>,
    pub sent_at: String,
    pub body_text: String,
    pub truncated: bool,
    pub quoted_folded: bool,
    pub attachments: Vec<AttachmentMeta>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetMessageOut {
    pub message: FullMessage,
}

// ---- get_attachment_text --------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetAttachmentTextIn {
    pub message_id: String,
    pub attachment_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetAttachmentTextOut {
    pub filename: String,
    pub mime_type: String,
    pub text: String,
    pub truncated: bool,
}

// ---- list_labels ----------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListLabelsIn {
    pub account_id: Option<String>,
}

impl Default for ListLabelsIn {
    fn default() -> Self {
        Self { account_id: None }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LabelSummary {
    pub account_id: String,
    pub id: String,
    pub name: String,
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListLabelsOut {
    pub labels: Vec<LabelSummary>,
}

// ---- list_splits ----------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SplitSummary {
    pub id: String,
    pub name: String,
    pub match_kind: String,
    pub match_value: String,
    pub account_id: String,
    pub unread_count: i64,
    pub total_count: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListSplitsOut {
    pub splits: Vec<SplitSummary>,
}

// ---- list_drafts ----------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListDraftsIn {
    pub account_id: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

impl Default for ListDraftsIn {
    fn default() -> Self {
        Self {
            account_id: None,
            limit: None,
            offset: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftSummary {
    pub id: String,
    pub revision: i64,
    pub account: String,
    pub from: Option<String>,
    pub mode: String,
    pub thread_id: Option<String>,
    pub to: String,
    pub cc: String,
    pub bcc: String,
    pub subject: String,
    pub updated_at: i64,
    pub preview: String,
    pub has_attachments: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListDraftsOut {
    pub drafts: Vec<DraftSummary>,
    pub has_more: bool,
}

// ---- get_draft ------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetDraftIn {
    pub draft_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftDetail {
    pub id: String,
    pub revision: i64,
    pub account: String,
    pub from: Option<String>,
    pub mode: String,
    pub thread_id: Option<String>,
    pub to: String,
    pub cc: String,
    pub bcc: String,
    pub subject: String,
    pub body_text: String,
    pub truncated: bool,
    pub attachments: Vec<AttachmentMeta>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetDraftOut {
    pub draft: DraftDetail,
}
