use serde::{Deserialize, Serialize};

use super::ai::BriefEvidence;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Thread {
    pub id: String,
    pub provider_thread_id: String,
    pub subject: String,
    pub snippet: String,
    pub participants: Vec<String>,
    pub last_message_at: String,
    /// Newest *inbound* message's timestamp — unlike `last_message_at`, sending
    /// a reply doesn't bump this, so the inbox order doesn't jump on send.
    pub last_received_at: String,
    pub unread: bool,
    pub starred: bool,
    pub archived: bool,
    pub trashed: bool,
    pub labels: Vec<String>,
    pub account_id: String,
    /// Match excerpt from the FTS5 index, wrapping hits in `\u{1}`/`\u{2}`
    /// markers. Only populated by `search_threads`; `None` elsewhere.
    pub match_snippet: Option<String>,
    pub summary: Option<String>,
    pub summary_generated_at: Option<String>,
    /// The `last_message_at` the summary was written from. A summary is
    /// stale once the thread has a newer message than this.
    pub summary_revision: Option<String>,
    /// The send time of the first message the summary focused on; earlier
    /// messages were background. `None` for a summary of the whole thread.
    pub summary_focus_from: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub summary_evidence: Vec<BriefEvidence>,
    pub has_attachments: bool,
    pub snoozed_until: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadPage {
    pub threads: Vec<Thread>,
    pub has_more: bool,
}

/// An unread conversation for the Today view, with what its grouping reads
/// from the newest message someone else sent.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TodayMail {
    pub thread: Thread,
    /// That message's From header, or None when only the user wrote.
    pub sender: Option<String>,
    /// It carries a List-Unsubscribe option.
    pub list_unsubscribe: bool,
    /// One of the account's own addresses is on its To line.
    pub addressed_to_me: bool,
    /// How many addresses its To line has.
    pub to_count: usize,
    /// It carries a calendar invitation (a text/calendar part or .ics file).
    pub has_invitation: bool,
    /// The user has written in this conversation or to that sender before.
    pub corresponded: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TodayMailPage {
    pub threads: Vec<TodayMail>,
    /// Every unread conversation in scope, including any past the listed ones.
    pub total: i64,
}

/// A promise the user made in their own sent mail that nothing they have
/// sent since appears to keep; see `Database::list_open_promises`.
/// A possible reply to the latest message in a starred conversation.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitmentReply {
    pub thread_id: String,
    pub account_id: String,
    pub message_id: String,
    pub sender: String,
    pub sent_at: String,
    pub subject: String,
    pub excerpt: String,
    pub suggested_title: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenPromise {
    pub thread: Thread,
    /// The sent message that makes the promise.
    pub message_id: String,
    pub sent_at: String,
    /// The To line of that message, minus the user's own addresses.
    pub recipients: Vec<String>,
    /// The sentence that makes the promise, as the user wrote it.
    pub excerpt: String,
}

/// A conversation the user sent mail in during a range; see
/// `Database::list_sent_between`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SentInRange {
    pub thread: Thread,
    /// When the user's newest own message in the range was sent.
    pub last_sent_at: String,
    /// How many messages the user sent in the conversation within the range.
    pub sent_count: i64,
    /// The To line of that newest message, minus the user's own addresses.
    pub recipients: Vec<String>,
}

/// A creation or latest saved edit within a range, for the Today view's Done card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DoneNote {
    pub id: String,
    pub title: String,
    pub preview: String,
    pub at: String,
    pub edited: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    /// Owner account when its sending identities include this From address.
    pub sent_by_account: Option<String>,
    pub id: String,
    pub thread_id: String,
    pub sender: String,
    pub recipients: Vec<String>,
    pub cc: Vec<String>,
    pub sent_at: String,
    pub body_html: String,
    pub body_text: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub body_pending: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reader_preview: Option<String>,
    pub unread: bool,
    pub unsubscribe: Option<UnsubscribeInfo>,
    pub attachments: Vec<MessageAttachment>,
}

// Produced by the mail parser and stored and served unchanged.
pub use threestrands_mail_mime::types::{MessageAttachment, UnsubscribeInfo, UnsubscribeMethod};

#[derive(Debug, Clone)]
pub struct UnsubscribeTarget {
    pub request_id: String,
    pub method: UnsubscribeMethod,
    pub url: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UnsubscribeResult {
    pub method: UnsubscribeMethod,
    pub outcome: String,
    pub http_status: Option<u16>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadDetail {
    pub thread: Thread,
    pub messages: Vec<Message>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ReaderMessageBody {
    pub body_html: String,
    pub body_text: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TriageEventKind {
    Open,
    Close,
    Disposition,
    Restore,
    Response,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TriageContext {
    Inbox,
    Other,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum TriageAction {
    Archive,
    Trash,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TriageEvent {
    pub thread_id: String,
    pub kind: TriageEventKind,
    pub context: TriageContext,
    #[serde(default)]
    pub action: Option<TriageAction>,
    #[serde(default)]
    pub opened: bool,
    #[serde(default)]
    pub dwell_ms: Option<i64>,
    #[serde(default)]
    pub scrolled: bool,
    #[serde(default)]
    pub batch: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TriageSenderStats {
    pub account_id: String,
    pub sender_email: String,
    pub sender_domain: String,
    pub exposure_count: i64,
    pub engaged_view_count: i64,
    pub disposition_count: i64,
    pub archive_count: i64,
    pub trash_count: i64,
    pub quick_disposition_count: i64,
    pub batch_disposition_count: i64,
    pub restore_count: i64,
    pub response_count: i64,
    pub quick_disposition_rate: f64,
    pub last_seen_at: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchThreadsRequest {
    pub query: String,
    pub limit: Option<usize>,
    pub offset: Option<usize>,
    pub include_archived: Option<bool>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MailMessageFilter {
    Unread,
    Starred,
    Important,
    NoReply,
    HasAttachments,
}
