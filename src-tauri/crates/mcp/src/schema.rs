//! Tool input and output types for the MCP tools
//! (`docs/mcp-server-design.md`, "Tools"). Every tool carries an
//! `outputSchema` and returns `structuredContent` at the same time, and
//! the schemas advertised by `tools/` are derived from these types with
//! `schemars` under each type's deserialize (input) or serialize (output)
//! contract, so the schema, serde wire shape, and returned data stay in
//! step by construction (the duplex tests deserialize every result back
//! into these types and check it against the advertised schema).
//!
//! Mail content appears only inside these structured fields, never mixed
//! into prose the server writes (see "Treating mail as untrusted").

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Shared input for tools that take no arguments.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
pub struct EmptyIn {}

// ---- shared projections ---------------------------------------------------

/// One thread without any message body, for search and list results.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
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
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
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
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct MessageHeader {
    pub id: String,
    pub sender: String,
    pub sent_at: String,
}

/// An attachment's name and size, without bytes.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentMeta {
    pub id: String,
    pub filename: String,
    pub mime_type: String,
    pub size: u64,
}

// ---- list_accounts --------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AccountSummary {
    pub email: String,
    pub nickname: Option<String>,
    pub provider: String,
    pub status: String,
    pub is_primary: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ListAccountsOut {
    pub accounts: Vec<AccountSummary>,
}

// ---- search_threads -------------------------------------------------------

#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase")]
pub struct SearchThreadsIn {
    pub query: String,
    pub account_id: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
    pub include_archived: Option<bool>,
    /// Ask the mail server for older matches on the visible accounts
    /// before searching locally. Defaults to local-only.
    #[serde(default)]
    pub include_server: Option<bool>,
}

/// What the optional server search did. `status` is `complete`,
/// `partial`, `skipped`, `no_server_matches`, or `unavailable` when no
/// server search could run; `fetched` counts the accounts that actually
/// searched the server (the report carries no hit count), and `error`
/// carries the failure's text when the search was unavailable.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ServerSearchSummary {
    pub status: String,
    pub fetched: usize,
    pub reasons: Vec<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SearchThreadsOut {
    pub threads: Vec<ThreadSummary>,
    pub has_more: bool,
    /// Set when the local cache has nothing to say: the search runs over
    /// the on-device cache only, and older mail may have left it.
    pub cache_note: Option<String>,
    /// Set only when `includeServer` was requested.
    pub server_search: Option<ServerSearchSummary>,
}

// ---- list_threads ---------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ListThreadsIn {
    /// One of `inbox`, `starred`, `sent`, `snoozed`, `trash`, `all_mail`,
    /// `today`, or a Split Inbox id (with `split_inbox_id` unset).
    pub view: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub split_inbox_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unread_only: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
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

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ListThreadsOut {
    pub threads: Vec<ThreadSummary>,
    pub has_more: bool,
}

// ---- get_thread -----------------------------------------------------------

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetThreadIn {
    pub thread_id: String,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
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

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetMessageIn {
    pub thread_id: String,
    pub message_id: String,
    /// Keep quoted history in the body instead of folding it away.
    pub include_quoted_history: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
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

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetMessageOut {
    pub message: FullMessage,
}

// ---- get_attachment_text --------------------------------------------------

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetAttachmentTextIn {
    pub message_id: String,
    pub attachment_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetAttachmentTextOut {
    pub filename: String,
    pub mime_type: String,
    pub text: String,
    pub truncated: bool,
}

// ---- list_labels ----------------------------------------------------------

#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase")]
pub struct ListLabelsIn {
    pub account_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct LabelSummary {
    pub account_id: String,
    pub id: String,
    pub name: String,
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ListLabelsOut {
    pub labels: Vec<LabelSummary>,
}

// ---- list_splits ----------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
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

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ListSplitsOut {
    pub splits: Vec<SplitSummary>,
}

// ---- list_drafts ----------------------------------------------------------

/// How a draft was composed. The wire strings are the stored draft
/// modes (`crate::correspondence::Draft::mode`), so conversions from
/// stored strings go through `TryFrom`/`FromStr` and refuse unknown
/// values instead of panicking.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum DraftMode {
    New,
    Reply,
    ReplyAll,
    Forward,
}

impl Default for DraftMode {
    fn default() -> Self {
        Self::New
    }
}

impl DraftMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Reply => "reply",
            Self::ReplyAll => "replyAll",
            Self::Forward => "forward",
        }
    }
}

impl std::fmt::Display for DraftMode {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl std::str::FromStr for DraftMode {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "new" => Ok(Self::New),
            "reply" => Ok(Self::Reply),
            "replyAll" => Ok(Self::ReplyAll),
            "forward" => Ok(Self::Forward),
            other => Err(format!("unknown draft mode {other:?}")),
        }
    }
}

impl TryFrom<&str> for DraftMode {
    type Error = String;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        value.parse()
    }
}

impl TryFrom<String> for DraftMode {
    type Error = String;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::try_from(value.as_str())
    }
}

#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase")]
pub struct ListDraftsIn {
    pub account_id: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct DraftSummary {
    pub id: String,
    pub revision: i64,
    pub account: String,
    pub from: Option<String>,
    pub mode: DraftMode,
    pub thread_id: Option<String>,
    pub to: String,
    pub cc: String,
    pub bcc: String,
    pub subject: String,
    pub updated_at: i64,
    pub preview: String,
    pub has_attachments: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ListDraftsOut {
    pub drafts: Vec<DraftSummary>,
    pub has_more: bool,
}

// ---- get_draft ------------------------------------------------------------

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetDraftIn {
    pub draft_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct DraftDetail {
    pub id: String,
    pub revision: i64,
    pub account: String,
    pub from: Option<String>,
    pub mode: DraftMode,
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

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetDraftOut {
    pub draft: DraftDetail,
}

// ---- update_threads -------------------------------------------------------

#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase")]
pub struct UpdateThreadsIn {
    pub thread_ids: Vec<String>,
    pub archive: Option<bool>,
    pub read: Option<bool>,
    pub starred: Option<bool>,
    pub add_label_id: Option<String>,
    pub remove_label_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateThreadsOut {
    pub updated: Vec<String>,
}

// ---- trash_threads --------------------------------------------------------

#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase")]
pub struct TrashThreadsIn {
    pub thread_ids: Vec<String>,
    /// `true` moves to Trash; `false` restores from Trash. Defaults to `true`.
    pub trashed: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TrashThreadsOut {
    pub trashed: Vec<String>,
}

// ---- snooze_threads / unsnooze_threads ------------------------------------

#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase")]
pub struct SnoozeThreadsIn {
    pub thread_ids: Vec<String>,
    /// RFC 3339 timestamp the threads return to the inbox.
    pub until: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SnoozeThreadsOut {
    pub snoozed: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase")]
pub struct UnsnoozeThreadsIn {
    pub thread_ids: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct UnsnoozeThreadsOut {
    pub returned: Vec<String>,
}

// ---- create_draft ---------------------------------------------------------

#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase")]
pub struct CreateDraftIn {
    /// `new`, `reply`, `replyAll`, or `forward`.
    pub mode: DraftMode,
    /// Thread the reply or forward belongs to, when the client knows it.
    pub thread_id: Option<String>,
    /// Source message for reply/forward. When omitted with `thread_id`, the
    /// newest message in the thread is the source.
    pub message_id: Option<String>,
    /// Sending account. Required for `new` unless one account is visible;
    /// for reply/forward it defaults to the thread's account.
    pub account_id: Option<String>,
    /// Sending identity address, when the account has more than one.
    pub from: Option<String>,
    pub to: Option<String>,
    pub cc: Option<String>,
    pub bcc: Option<String>,
    pub subject: Option<String>,
    pub body: Option<String>,
    /// `text` or `markdown`. `markdown` is rendered to HTML for the draft.
    pub body_format: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateDraftOut {
    pub draft: DraftDetail,
}

// ---- update_draft ---------------------------------------------------------

#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase")]
pub struct UpdateDraftIn {
    pub draft_id: String,
    /// The revision the assistant last saw. A stale value is refused.
    pub expected_revision: i64,
    pub to: Option<String>,
    pub cc: Option<String>,
    pub bcc: Option<String>,
    pub subject: Option<String>,
    pub body: Option<String>,
    pub body_format: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateDraftOut {
    pub draft: DraftDetail,
}

// ---- discard_draft --------------------------------------------------------

#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase")]
pub struct DiscardDraftIn {
    pub draft_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct DiscardDraftOut {
    pub discarded_id: String,
}

// ---- shared tool status vocabulary -----------------------------------------

/// The status strings the send and calendar tools report. One shared
/// vocabulary replaces the per-family `STATUS_*` constants; the wire
/// strings are unchanged, and unknown outbox states pass through
/// verbatim (see `send_status_for_outbox`) rather than through this
/// enum.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ToolStatus {
    AwaitingApproval,
    StagedForReview,
    Declined,
    EditedByUser,
    Voided,
    Failed,
    UndoPending,
    Scheduled,
    Sent,
    Uncertain,
    Canceled,
    Expired,
    Created,
    Updated,
}

impl ToolStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::AwaitingApproval => "awaiting_approval",
            Self::StagedForReview => "staged_for_review",
            Self::Declined => "declined",
            Self::EditedByUser => "edited_by_user",
            Self::Voided => "voided",
            Self::Failed => "failed",
            Self::UndoPending => "undo_pending",
            Self::Scheduled => "scheduled",
            Self::Sent => "sent",
            Self::Uncertain => "uncertain",
            Self::Canceled => "canceled",
            Self::Expired => "expired",
            Self::Created => "created",
            Self::Updated => "updated",
        }
    }
}

impl std::fmt::Display for ToolStatus {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl std::str::FromStr for ToolStatus {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "awaiting_approval" => Ok(Self::AwaitingApproval),
            "staged_for_review" => Ok(Self::StagedForReview),
            "declined" => Ok(Self::Declined),
            "edited_by_user" => Ok(Self::EditedByUser),
            "voided" => Ok(Self::Voided),
            "failed" => Ok(Self::Failed),
            "undo_pending" => Ok(Self::UndoPending),
            "scheduled" => Ok(Self::Scheduled),
            "sent" => Ok(Self::Sent),
            "uncertain" => Ok(Self::Uncertain),
            "canceled" => Ok(Self::Canceled),
            "expired" => Ok(Self::Expired),
            "created" => Ok(Self::Created),
            "updated" => Ok(Self::Updated),
            other => Err(format!("unknown tool status {other:?}")),
        }
    }
}

impl TryFrom<&str> for ToolStatus {
    type Error = String;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        value.parse()
    }
}

impl TryFrom<String> for ToolStatus {
    type Error = String;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::try_from(value.as_str())
    }
}

// ---- send_draft / get_send_status / cancel_send ----------------------------

/// The schedule the client asks for, mirroring
/// `crate::scheduled_send::Selection`, the selection a scheduled
/// send takes.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleSelection {
    /// Local wall-clock time, `YYYY-MM-DDTHH:MM`.
    pub local_time: String,
    /// IANA timezone, e.g. `Europe/London`.
    pub time_zone: String,
    /// UTC offset for ambiguous local times; omitted otherwise.
    pub offset_seconds: Option<i32>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase")]
pub struct SendDraftIn {
    pub draft_id: String,
    /// The revision the assistant last saw. A stale value is refused.
    pub expected_revision: i64,
    pub archive_on_send: Option<bool>,
    pub schedule: Option<ScheduleSelection>,
    /// Stage the send as a pending proposal for later review in Inbox
    /// Assistants instead of opening the approval sheet. Needs only the
    /// organize level; nothing is queued until a human approves it.
    #[serde(default)]
    pub stage_for_review: Option<bool>,
    /// Why this send is being staged, shown to the reviewer (bounded).
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SendDraftOut {
    /// `undo_pending`, `scheduled`, `declined`, `edited_by_user`,
    /// `awaiting_approval` (the sheet is still open; poll with
    /// `get_send_status`), or `staged_for_review` (a pending proposal
    /// waits in Inbox Assistants; its id is `proposalId`, mirrored in
    /// `approvalId` so existing polling keeps working).
    pub status: String,
    pub approval_id: Option<String>,
    pub proposal_id: Option<String>,
    pub outbox_id: Option<String>,
    pub draft_id: String,
}

#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase")]
pub struct GetSendStatusIn {
    /// The approval id `send_draft` returned when it timed out.
    pub approval_id: Option<String>,
    /// The outbox id `send_draft` returned after approval.
    pub outbox_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetSendStatusOut {
    /// `awaiting_approval`, `declined`, `edited_by_user`, `voided`,
    /// `expired`, `undo_pending`, `scheduled`, `sent`, `uncertain`,
    /// `failed`, or `canceled`.
    pub status: String,
    pub approval_id: Option<String>,
    pub outbox_id: Option<String>,
    pub draft_id: Option<String>,
    /// The outbox error, for `failed` and `uncertain`.
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase")]
pub struct CancelSendIn {
    /// Cancels a still-pending approval (no outbox row yet).
    pub approval_id: Option<String>,
    /// Cancels a queued or scheduled send during the undo window.
    pub outbox_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CancelSendOut {
    pub status: String,
    pub outbox_id: Option<String>,
    pub draft_id: Option<String>,
}

// ---- list_tasks / create_task / update_task --------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct TaskSummary {
    pub id: String,
    pub account_id: String,
    pub title: String,
    pub notes: Option<String>,
    pub kind: String,
    pub due_kind: String,
    pub due_value: Option<String>,
    pub time_zone: Option<String>,
    pub repeat_interval_days: Option<i64>,
    pub status: String,
    pub thread_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub completed_at: Option<String>,
    pub goal_id: Option<String>,
}

impl From<crate::models::ThreadTask> for TaskSummary {
    fn from(task: crate::models::ThreadTask) -> Self {
        Self {
            id: task.id,
            account_id: task.account_id,
            title: task.title,
            notes: task.notes,
            kind: task.kind,
            due_kind: task.due_kind,
            due_value: task.due_value,
            time_zone: task.time_zone,
            repeat_interval_days: task.repeat_interval_days,
            status: task.status,
            thread_id: task.thread_id,
            created_at: task.created_at,
            updated_at: task.updated_at,
            completed_at: task.completed_at,
            goal_id: task.goal_id,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase")]
pub struct ListTasksIn {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub account_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offset: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ListTasksOut {
    pub tasks: Vec<TaskSummary>,
    pub has_more: bool,
}

#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase")]
pub struct CreateTaskIn {
    /// Defaults to the single visible account when only one is visible.
    pub account_id: Option<String>,
    pub title: String,
    pub notes: Option<String>,
    /// `action`, `follow_up`, or `waiting_for`. Defaults to `action`.
    pub kind: Option<String>,
    /// `none`, `date`, or `datetime`. Defaults to `none`.
    pub due_kind: Option<String>,
    pub due_value: Option<String>,
    pub time_zone: Option<String>,
    pub repeat_interval_days: Option<i64>,
    /// Links the task to this thread (`"{account}:{provider_thread_id}"`).
    pub thread_id: Option<String>,
    pub goal_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateTaskOut {
    pub task: TaskSummary,
}

#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase")]
pub struct UpdateTaskIn {
    pub task_id: String,
    pub title: Option<String>,
    pub notes: Option<String>,
    pub kind: Option<String>,
    pub due_kind: Option<String>,
    pub due_value: Option<String>,
    pub time_zone: Option<String>,
    pub repeat_interval_days: Option<i64>,
    pub goal_id: Option<String>,
    /// `open`, `in_progress`, `completed`, or `cancelled`.
    pub status: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateTaskOut {
    pub task: TaskSummary,
}

// ---- list_open_promises / get_today ----------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PromiseSummary {
    pub thread: ThreadSummary,
    pub message_id: String,
    pub sent_at: String,
    pub recipients: Vec<String>,
    pub excerpt: String,
}

#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase")]
pub struct ListOpenPromisesIn {
    pub account_id: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ListOpenPromisesOut {
    pub promises: Vec<PromiseSummary>,
    pub has_more: bool,
}

#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase")]
pub struct GetTodayIn {
    pub account_id: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetTodayOut {
    /// The local date, `YYYY-MM-DD`.
    pub date: String,
    /// Unread mail the Today view groups as needing attention.
    pub today: Vec<ThreadSummary>,
    pub today_total: i64,
    pub open_promises: Vec<PromiseSummary>,
    /// Open or in-progress tasks due today or earlier.
    pub due_tasks: Vec<TaskSummary>,
    pub has_more: bool,
}

// ---- search_notes / get_note ------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct NoteHit {
    pub id: String,
    pub title: String,
    pub daily_date: Option<String>,
    pub match_snippet: String,
    pub starred: bool,
}

#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase")]
pub struct SearchNotesIn {
    pub query: String,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SearchNotesOut {
    pub notes: Vec<NoteHit>,
    pub has_more: bool,
}

#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase")]
pub struct GetNoteIn {
    pub note_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct NoteDetail {
    pub id: String,
    pub title: String,
    pub body: String,
    pub truncated: bool,
    pub created_at: String,
    pub updated_at: String,
    pub starred: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct GetNoteOut {
    pub note: NoteDetail,
}

// ---- search_contacts ---------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ContactSummary {
    pub id: String,
    pub display_name: Option<String>,
    pub addresses: Vec<String>,
    pub company: Option<String>,
    pub role: Option<String>,
    pub favorite: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ContactGroupSummary {
    pub id: String,
    pub name: String,
    pub member_count: usize,
}

#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase")]
pub struct SearchContactsIn {
    pub query: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SearchContactsOut {
    pub contacts: Vec<ContactSummary>,
    pub groups: Vec<ContactGroupSummary>,
}

// ---- list_snippets --------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct SnippetSummary {
    pub id: String,
    pub name: String,
    pub body: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ListSnippetsOut {
    pub snippets: Vec<SnippetSummary>,
}

// ---- calendar -----------------------------------------------------------
//
// Event titles and descriptions are sender-authored for invitations, so
// they appear only inside these structured fields, never mixed into prose
// the server writes (see "Treating mail as untrusted").

/// One calendar event as the tools return it. Source-planning ids
/// (`sourceMessageId` and friends) stay local: the client identifies the
/// event by `id` and links mail by searching.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CalendarEventView {
    pub id: String,
    pub series_id: Option<String>,
    pub uid: Option<String>,
    pub account_id: String,
    pub calendar_id: String,
    pub title: String,
    pub start: String,
    pub end: String,
    pub all_day: bool,
    pub location: Option<String>,
    pub description: Option<String>,
    pub conference_url: Option<String>,
    pub attendees: Vec<String>,
    pub attendee_responses: std::collections::BTreeMap<String, String>,
    pub response_status: Option<String>,
    pub can_respond: bool,
    pub can_edit: bool,
    pub event_type: Option<String>,
}

impl From<crate::models::ScheduleEvent> for CalendarEventView {
    fn from(event: crate::models::ScheduleEvent) -> Self {
        Self {
            id: event.id,
            series_id: event.series_id,
            uid: event.uid,
            account_id: event.account_id,
            calendar_id: event.calendar_id,
            title: event.title,
            start: event.start,
            end: event.end,
            all_day: event.all_day,
            location: event.location,
            description: event.description,
            conference_url: event.conference_url,
            attendees: event.attendees,
            attendee_responses: event.attendee_responses,
            response_status: event.response_status,
            can_respond: event.can_respond,
            can_edit: event.can_edit,
            event_type: event.event_type,
        }
    }
}

/// One free slot from `find_availability`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct AvailabilityCandidateView {
    pub start: String,
    pub end: String,
    pub status: String,
}

impl From<crate::models::AvailabilityCandidate> for AvailabilityCandidateView {
    fn from(candidate: crate::models::AvailabilityCandidate) -> Self {
        Self {
            start: candidate.start,
            end: candidate.end,
            status: candidate.status,
        }
    }
}

#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase")]
pub struct ListEventsIn {
    /// RFC 3339 range start; the span is bounded by
    /// `policy::MAX_CALENDAR_RANGE_DAYS`.
    pub time_min: String,
    pub time_max: String,
    /// IANA timezone the range is read in, e.g. `Europe/London`.
    pub time_zone: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ListEventsOut {
    pub events: Vec<CalendarEventView>,
    /// Per-account errors for calendars that could not be read; every
    /// other account's events are still returned.
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase")]
pub struct FindAvailabilityIn {
    pub range_start: String,
    pub range_end: String,
    /// IANA timezone the search runs in.
    pub time_zone: String,
    /// Guest emails whose free times count too, alongside the user's own.
    pub attendees: Option<Vec<String>>,
    /// Slot length in minutes.
    pub duration_minutes: Option<i64>,
    /// Slot spacing in minutes.
    pub slot_increment_minutes: Option<i64>,
    /// Drive-time buffer in minutes kept free beside each slot.
    pub drive_time_buffer_minutes: Option<i64>,
    /// A part the day replaces the usual hours: `{ weekday, start, end }`
    /// with `weekday` 0 (Sunday) to 6 (Saturday) and `HH:MM` times.
    pub working_windows: Option<Vec<WorkingWindowIn>>,
    /// In-person meetings keep the drive-time buffer free on both sides.
    pub in_person: Option<bool>,
}

/// One working-hours window, mirroring `models::AvailabilityWindow`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct WorkingWindowIn {
    pub weekday: i64,
    pub start: String,
    pub end: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct FindAvailabilityOut {
    pub candidates: Vec<AvailabilityCandidateView>,
    pub checked_calendar_count: usize,
    pub total_calendar_count: usize,
    pub unchecked_calendars: Vec<String>,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase")]
pub struct CreateEventIn {
    /// Defaults to the single connected calendar account when only one
    /// is connected.
    pub account_id: Option<String>,
    /// Defaults to the account's primary calendar.
    pub calendar_id: Option<String>,
    pub title: String,
    /// RFC 3339, or `YYYY-MM-DD` for an all-day event.
    pub start: String,
    pub end: String,
    pub all_day: Option<bool>,
    pub location: Option<String>,
    pub description: Option<String>,
    /// Inviting anyone opens the approval sheet; an empty list is a
    /// private event that is created at once.
    pub attendees: Option<Vec<String>>,
    /// With attendees, stage the invitation as a pending proposal for
    /// later review in Inbox Assistants instead of opening the approval
    /// sheet. Needs only the organize level; no invitation is sent
    /// until a human approves it.
    #[serde(default)]
    pub stage_for_review: Option<bool>,
    /// Why this invitation is being staged, shown to the reviewer
    /// (bounded).
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct CalendarWriteOut {
    /// `created`, `updated`, `declined`, `awaiting_approval`, or
    /// `staged_for_review` (a pending proposal waits in Inbox
    /// Assistants; its id is `proposalId`, mirrored in `approvalId`).
    /// A pending approval can still be resolved later through the app.
    pub status: String,
    pub approval_id: Option<String>,
    pub proposal_id: Option<String>,
    pub event: Option<CalendarEventView>,
}

#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase")]
pub struct UpdateEventIn {
    pub account_id: Option<String>,
    pub calendar_id: Option<String>,
    /// The event's `id` from `list_events`, e.g.
    /// `primary:abc123`. Omitting `calendarId` derives it from this id.
    pub event_id: String,
    /// Replaces the event's editable fields in full; an omitted field
    /// becomes empty. Changing the guest list (adding or removing an
    /// invitation) opens the approval sheet.
    pub title: String,
    pub start: String,
    pub end: String,
    pub all_day: Option<bool>,
    pub location: Option<String>,
    pub description: Option<String>,
    pub attendees: Option<Vec<String>>,
    /// When the change emails guests, stage it as a pending proposal
    /// for later review in Inbox Assistants instead of opening the
    /// approval sheet. Needs only the organize level; no invitation is
    /// sent until a human approves it.
    #[serde(default)]
    pub stage_for_review: Option<bool>,
    /// Why this change is being staged, shown to the reviewer (bounded).
    #[serde(default)]
    pub reason: Option<String>,
}

/// An RSVP answer to `respond_to_event`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum EventResponse {
    Accepted,
    Declined,
    Tentative,
}

impl Default for EventResponse {
    fn default() -> Self {
        Self::Accepted
    }
}

impl EventResponse {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Accepted => "accepted",
            Self::Declined => "declined",
            Self::Tentative => "tentative",
        }
    }
}

impl std::fmt::Display for EventResponse {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl std::str::FromStr for EventResponse {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "accepted" => Ok(Self::Accepted),
            "declined" => Ok(Self::Declined),
            "tentative" => Ok(Self::Tentative),
            other => Err(format!("unknown event response {other:?}")),
        }
    }
}

impl TryFrom<&str> for EventResponse {
    type Error = String;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        value.parse()
    }
}

impl TryFrom<String> for EventResponse {
    type Error = String;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::try_from(value.as_str())
    }
}

#[derive(Debug, Clone, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "camelCase")]
pub struct RespondToEventIn {
    pub account_id: Option<String>,
    pub calendar_id: Option<String>,
    pub event_id: String,
    /// `accepted`, `declined`, or `tentative`.
    pub response: EventResponse,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct RespondToEventOut {
    pub event: CalendarEventView,
}

impl serde::Serialize for ScheduleSelection {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry("localTime", &self.local_time)?;
        map.serialize_entry("timeZone", &self.time_zone)?;
        if let Some(offset) = &self.offset_seconds {
            map.serialize_entry("offsetSeconds", offset)?;
        }
        map.end()
    }
}

impl serde::Serialize for WorkingWindowIn {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry("weekday", &self.weekday)?;
        map.serialize_entry("start", &self.start)?;
        map.serialize_entry("end", &self.end)?;
        map.end()
    }
}

#[cfg(test)]
mod tests {
    use super::{DraftMode, EventResponse, ToolStatus};

    #[test]
    fn draft_mode_round_trips_wire_strings_and_rejects_unknown() {
        for mode in [
            DraftMode::New,
            DraftMode::Reply,
            DraftMode::ReplyAll,
            DraftMode::Forward,
        ] {
            assert_eq!(mode.as_str().parse::<DraftMode>().unwrap(), mode);
            assert_eq!(
                DraftMode::try_from(mode.as_str().to_string()).unwrap(),
                mode
            );
            assert_eq!(
                serde_json::from_value::<DraftMode>(serde_json::json!(mode.as_str())).unwrap(),
                mode
            );
        }
        assert_eq!(DraftMode::default(), DraftMode::New);
        assert!("bogus".parse::<DraftMode>().is_err());
        assert!(DraftMode::try_from("bogus".to_string()).is_err());
        assert!(serde_json::from_value::<DraftMode>(serde_json::json!("bogus")).is_err());
    }

    #[test]
    fn event_response_round_trips_wire_strings_and_rejects_unknown() {
        for response in [
            EventResponse::Accepted,
            EventResponse::Declined,
            EventResponse::Tentative,
        ] {
            assert_eq!(
                response.as_str().parse::<EventResponse>().unwrap(),
                response
            );
            assert_eq!(
                EventResponse::try_from(response.as_str().to_string()).unwrap(),
                response
            );
        }
        assert!("maybe".parse::<EventResponse>().is_err());
        assert!(EventResponse::try_from("maybe".to_string()).is_err());
    }

    #[test]
    fn tool_status_strings_are_the_wire_vocabulary() {
        for (status, wire) in [
            (ToolStatus::AwaitingApproval, "awaiting_approval"),
            (ToolStatus::StagedForReview, "staged_for_review"),
            (ToolStatus::Declined, "declined"),
            (ToolStatus::EditedByUser, "edited_by_user"),
            (ToolStatus::Voided, "voided"),
            (ToolStatus::Failed, "failed"),
            (ToolStatus::UndoPending, "undo_pending"),
            (ToolStatus::Scheduled, "scheduled"),
            (ToolStatus::Sent, "sent"),
            (ToolStatus::Uncertain, "uncertain"),
            (ToolStatus::Canceled, "canceled"),
            (ToolStatus::Expired, "expired"),
            (ToolStatus::Created, "created"),
            (ToolStatus::Updated, "updated"),
        ] {
            assert_eq!(status.as_str(), wire);
            assert_eq!(wire.parse::<ToolStatus>().unwrap(), status);
        }
        assert!("mystery_state".parse::<ToolStatus>().is_err());
    }
}
