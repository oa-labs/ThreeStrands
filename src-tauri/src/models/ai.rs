use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::proposals::{ActionAnalysis, ProposalEvidence};

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BriefEvidence {
    pub claim: String,
    pub source: ProposalEvidence,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SummaryResult {
    pub summary: String,
    pub generated_at: String,
    /// The thread's `last_message_at` the summary was written from.
    pub revision: String,
    /// See `Thread::summary_focus_from`.
    pub focus_from: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<BriefEvidence>,
}

/// One day's AI provider usage for a provider and model. Cost is known only
/// for requests whose provider reported it (`reported_cost_requests`).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiUsageDay {
    pub day: String,
    pub provider: String,
    pub model: String,
    pub requests: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_input_tokens: i64,
    pub cache_creation_input_tokens: i64,
    pub reported_cost_requests: i64,
    pub reported_cost_usd: f64,
}

/// One AI provider request, as Settings → AI lists it. Never holds email
/// text: only what the request was for and how large it was.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiActivity {
    pub at: String,
    /// What the request was for, such as `brief`; see `ai::RequestPurpose`.
    pub feature: String,
    pub provider: String,
    pub model: String,
    /// The conversation or draft subject, when the request was about one.
    pub subject: Option<String>,
    /// How many messages were sent, when the request sent messages.
    pub message_count: Option<i64>,
    pub input_tokens: i64,
    pub output_tokens: i64,
}

/// One earlier exchange in a thread chat, as the client kept it.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChatTurn {
    pub role: String,
    pub content: String,
}

/// A question about the open conversation. `search_mailbox` applies to this
/// question only; `include_proposals` reflects the Suggestions feature.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ThreadChatRequest {
    pub thread_id: String,
    pub question: String,
    #[serde(default)]
    pub history: Vec<ChatTurn>,
    pub search_mailbox: bool,
    #[serde(default)]
    pub search_current_account_only: bool,
    pub include_proposals: bool,
    pub contact_id: Option<String>,
    pub user_time_zone: String,
    /// Attachments in this conversation the user chose to share with the
    /// provider for this question.
    #[serde(default)]
    pub attachments: Vec<ChatAttachmentRef>,
}

/// An attachment in the open conversation, by message and attachment id.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChatAttachmentRef {
    pub message_id: String,
    pub attachment_id: String,
}

/// An attachment whose text was shared with the provider while answering.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatAttachmentSource {
    pub message_id: String,
    pub attachment_id: String,
    pub filename: String,
    /// Only the start of the file was shared.
    pub truncated: bool,
}

/// A range the chat asked the app to search for open times; the times shown
/// always come from the user's calendar.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[schemars(inline, description = "")]
#[serde(rename_all = "camelCase")]
pub struct ChatAvailability {
    pub range_start: String,
    pub range_end: String,
    pub duration_minutes: Option<u32>,
    /// Allowed weekdays, 0 for Sunday; empty allows every day.
    #[schemars(with = "Vec<i64>", description = "")]
    pub weekdays: Vec<u8>,
    /// Earliest local start, `HH:MM`.
    #[schemars(description = "")]
    pub day_start: Option<String>,
    /// Latest local end, `HH:MM`.
    #[schemars(description = "")]
    pub day_end: Option<String>,
}

/// A conversation shared with the provider while answering.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatSource {
    pub thread_id: String,
    pub account_id: String,
    pub subject: String,
    pub last_message_at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatEvidence {
    pub claim: String,
    pub excerpt: String,
    pub message_id: String,
    pub thread_id: Option<String>,
    pub filename: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadChatReply {
    pub answer: String,
    pub analysis: ActionAnalysis,
    pub reply_draft: Option<String>,
    /// Other conversations the answer says it relied on.
    pub sources: Vec<ChatSource>,
    pub evidence: Vec<ChatEvidence>,
    /// Every other conversation shared because the question searched all mail.
    pub searched: Vec<ChatSource>,
    /// Every attachment whose text was shared for this question.
    pub attachments: Vec<ChatAttachmentSource>,
    pub availability: Option<ChatAvailability>,
}

/// The combined result of one brief request: the persisted summary and the
/// verified proposals.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadBriefResult {
    pub summary: SummaryResult,
    pub analysis: ActionAnalysis,
    pub offered_times: Option<crate::proposed_times::OfferedTimes>,
    pub offered_times_error: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplyAssistMessage {
    pub id: String,
    pub sender: String,
    pub sent_at: String,
    pub body_text: String,
}

/// The exact bounded mailbox content displayed for review before it is sent
/// to the user's selected AI provider.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplyAssistContext {
    pub subject: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_message_id: Option<String>,
    pub messages: Vec<ReplyAssistMessage>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplyAssistResult {
    pub body: String,
}
