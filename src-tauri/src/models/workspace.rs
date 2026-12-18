use serde::{Deserialize, Serialize};

use super::mail::MessageAttachment;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct FileQuery {
    pub account_ids: Vec<String>,
    pub thread_id: Option<String>,
    pub thread_ids: Option<Vec<String>>,
    pub priority_message_id: Option<String>,
    pub prioritize_starred: Option<bool>,
    pub search: Option<String>,
    pub sender: Option<String>,
    pub after: Option<String>,
    pub before: Option<String>,
    pub r#type: Option<String>,
    pub direction: Option<String>,
    pub starred: Option<bool>,
    /// Leave calendar invitations out and report how many matched in `FilePage::hidden_calendar`.
    pub exclude_calendar: Option<bool>,
    /// List files attached to notes beside mail attachments. They are left
    /// out anyway when the query names a conversation, sender, direction,
    /// or the calendar type, which only mail has.
    pub include_notes: Option<bool>,
    pub offset: Option<usize>,
    pub limit: Option<usize>,
}

/// The note a file in Files is attached to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteFileSource {
    pub id: String,
    pub title: String,
    pub daily_date: Option<String>,
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceFile {
    pub account_id: String,
    pub message_id: String,
    pub thread_id: String,
    pub subject: String,
    pub sent_at: String,
    pub sender: String,
    pub direction: String,
    pub attachment: MessageAttachment,
    pub starred: bool,
    /// `offline` or `download` for mail; `offline` or `syncing` (another
    /// device's file not downloaded yet) for a note's file; else `unknown`.
    pub availability: String,
    /// Set for a file attached to a note, whose `attachment.id` is the
    /// attachment's id. The mail fields are then empty, and `sent_at` is
    /// when the file was added.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<NoteFileSource>,
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FilePage {
    pub files: Vec<WorkspaceFile>,
    pub total: usize,
    /// Calendar invitations that matched but were left out by `FileQuery::exclude_calendar`.
    pub hidden_calendar: usize,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextQuery {
    pub account_ids: Vec<String>,
    pub thread_id: Option<String>,
    /// The email a meeting was created from; its conversation is always a candidate.
    pub source_message_id: Option<String>,
    pub terms: Vec<String>,
    pub attendees: Vec<String>,
    pub after: Option<String>,
    pub before: Option<String>,
}
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceConversation {
    pub thread_id: String,
    pub account_id: String,
    pub subject: String,
    pub sent_at: String,
    pub participants: Vec<String>,
    /// True for the conversation the query's `source_message_id` resolved to.
    pub source: bool,
}

/// A bounded attachment-chip picture, or a validated raster for browser resizing.
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AttachmentThumbnail {
    pub data_uri: Option<String>,
    pub needs_resize: bool,
}
