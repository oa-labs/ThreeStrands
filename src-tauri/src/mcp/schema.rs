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

// ---- update_threads -------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateThreadsIn {
    pub thread_ids: Vec<String>,
    pub archive: Option<bool>,
    pub read: Option<bool>,
    pub starred: Option<bool>,
    pub add_label_id: Option<String>,
    pub remove_label_id: Option<String>,
}

impl Default for UpdateThreadsIn {
    fn default() -> Self {
        Self {
            thread_ids: Vec::new(),
            archive: None,
            read: None,
            starred: None,
            add_label_id: None,
            remove_label_id: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateThreadsOut {
    pub updated: Vec<String>,
}

// ---- trash_threads --------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrashThreadsIn {
    pub thread_ids: Vec<String>,
    /// `true` moves to Trash; `false` restores from Trash. Defaults to `true`.
    pub trashed: Option<bool>,
}

impl Default for TrashThreadsIn {
    fn default() -> Self {
        Self {
            thread_ids: Vec::new(),
            trashed: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrashThreadsOut {
    pub trashed: Vec<String>,
}

// ---- snooze_threads / unsnooze_threads ------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnoozeThreadsIn {
    pub thread_ids: Vec<String>,
    /// RFC 3339 timestamp the threads return to the inbox.
    pub until: String,
}

impl Default for SnoozeThreadsIn {
    fn default() -> Self {
        Self {
            thread_ids: Vec::new(),
            until: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnoozeThreadsOut {
    pub snoozed: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnsnoozeThreadsIn {
    pub thread_ids: Vec<String>,
}

impl Default for UnsnoozeThreadsIn {
    fn default() -> Self {
        Self {
            thread_ids: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnsnoozeThreadsOut {
    pub returned: Vec<String>,
}

// ---- create_draft ---------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateDraftIn {
    /// `new`, `reply`, `replyAll`, or `forward`.
    pub mode: String,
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

impl Default for CreateDraftIn {
    fn default() -> Self {
        Self {
            mode: String::new(),
            thread_id: None,
            message_id: None,
            account_id: None,
            from: None,
            to: None,
            cc: None,
            bcc: None,
            subject: None,
            body: None,
            body_format: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateDraftOut {
    pub draft: DraftDetail,
}

// ---- update_draft ---------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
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

impl Default for UpdateDraftIn {
    fn default() -> Self {
        Self {
            draft_id: String::new(),
            expected_revision: 0,
            to: None,
            cc: None,
            bcc: None,
            subject: None,
            body: None,
            body_format: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateDraftOut {
    pub draft: DraftDetail,
}

// ---- discard_draft --------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscardDraftIn {
    pub draft_id: String,
}

impl Default for DiscardDraftIn {
    fn default() -> Self {
        Self {
            draft_id: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscardDraftOut {
    pub discarded_id: String,
}

// ---- send_draft / get_send_status / cancel_send ----------------------------

/// The schedule the client asks for, mirroring
/// `correspondence::Request::Schedule`'s `Selection`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleSelection {
    /// Local wall-clock time, `YYYY-MM-DDTHH:MM`.
    pub local_time: String,
    /// IANA timezone, e.g. `Europe/London`.
    pub time_zone: String,
    /// UTC offset for ambiguous local times; omitted otherwise.
    pub offset_seconds: Option<i32>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendDraftIn {
    pub draft_id: String,
    /// The revision the assistant last saw. A stale value is refused.
    pub expected_revision: i64,
    pub archive_on_send: Option<bool>,
    pub schedule: Option<ScheduleSelection>,
}

impl Default for SendDraftIn {
    fn default() -> Self {
        Self {
            draft_id: String::new(),
            expected_revision: 0,
            archive_on_send: None,
            schedule: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendDraftOut {
    /// `undo_pending`, `scheduled`, `declined`, `edited_by_user`, or
    /// `awaiting_approval` (the sheet is still open; poll with
    /// `get_send_status`).
    pub status: String,
    pub approval_id: Option<String>,
    pub outbox_id: Option<String>,
    pub draft_id: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetSendStatusIn {
    /// The approval id `send_draft` returned when it timed out.
    pub approval_id: Option<String>,
    /// The outbox id `send_draft` returned after approval.
    pub outbox_id: Option<String>,
}

impl Default for GetSendStatusIn {
    fn default() -> Self {
        Self {
            approval_id: None,
            outbox_id: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetSendStatusOut {
    /// `awaiting_approval`, `declined`, `edited_by_user`, `voided`,
    /// `undo_pending`, `scheduled`, `sent`, `uncertain`, `failed`, or
    /// `canceled`.
    pub status: String,
    pub approval_id: Option<String>,
    pub outbox_id: Option<String>,
    pub draft_id: Option<String>,
    /// The outbox error, for `failed` and `uncertain`.
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CancelSendIn {
    /// Cancels a still-pending approval (no outbox row yet).
    pub approval_id: Option<String>,
    /// Cancels a queued or scheduled send during the undo window.
    pub outbox_id: Option<String>,
}

impl Default for CancelSendIn {
    fn default() -> Self {
        Self {
            approval_id: None,
            outbox_id: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CancelSendOut {
    pub status: String,
    pub outbox_id: Option<String>,
    pub draft_id: Option<String>,
}

// ---- list_tasks / create_task / update_task --------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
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

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListTasksIn {
    pub account_id: Option<String>,
    pub status: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

impl Default for ListTasksIn {
    fn default() -> Self {
        Self {
            account_id: None,
            status: None,
            limit: None,
            offset: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListTasksOut {
    pub tasks: Vec<TaskSummary>,
    pub has_more: bool,
}

#[derive(Debug, Clone, Deserialize)]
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

impl Default for CreateTaskIn {
    fn default() -> Self {
        Self {
            account_id: None,
            title: String::new(),
            notes: None,
            kind: None,
            due_kind: None,
            due_value: None,
            time_zone: None,
            repeat_interval_days: None,
            thread_id: None,
            goal_id: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateTaskOut {
    pub task: TaskSummary,
}

#[derive(Debug, Clone, Deserialize)]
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

impl Default for UpdateTaskIn {
    fn default() -> Self {
        Self {
            task_id: String::new(),
            title: None,
            notes: None,
            kind: None,
            due_kind: None,
            due_value: None,
            time_zone: None,
            repeat_interval_days: None,
            goal_id: None,
            status: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateTaskOut {
    pub task: TaskSummary,
}

// ---- list_open_promises / get_today ----------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromiseSummary {
    pub thread: ThreadSummary,
    pub message_id: String,
    pub sent_at: String,
    pub recipients: Vec<String>,
    pub excerpt: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListOpenPromisesIn {
    pub account_id: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

impl Default for ListOpenPromisesIn {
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
pub struct ListOpenPromisesOut {
    pub promises: Vec<PromiseSummary>,
    pub has_more: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetTodayIn {
    pub account_id: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

impl Default for GetTodayIn {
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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteHit {
    pub id: String,
    pub title: String,
    pub daily_date: Option<String>,
    pub match_snippet: String,
    pub starred: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchNotesIn {
    pub query: String,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

impl Default for SearchNotesIn {
    fn default() -> Self {
        Self {
            query: String::new(),
            limit: None,
            offset: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchNotesOut {
    pub notes: Vec<NoteHit>,
    pub has_more: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetNoteIn {
    pub note_id: String,
}

impl Default for GetNoteIn {
    fn default() -> Self {
        Self {
            note_id: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetNoteOut {
    pub note: NoteDetail,
}

// ---- search_contacts ---------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactSummary {
    pub id: String,
    pub display_name: Option<String>,
    pub addresses: Vec<String>,
    pub company: Option<String>,
    pub role: Option<String>,
    pub favorite: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactGroupSummary {
    pub id: String,
    pub name: String,
    pub member_count: usize,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchContactsIn {
    pub query: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

impl Default for SearchContactsIn {
    fn default() -> Self {
        Self {
            query: None,
            limit: None,
            offset: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchContactsOut {
    pub contacts: Vec<ContactSummary>,
    pub groups: Vec<ContactGroupSummary>,
}

// ---- list_snippets --------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnippetSummary {
    pub id: String,
    pub name: String,
    pub body: String,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListSnippetsOut {
    pub snippets: Vec<SnippetSummary>,
}
