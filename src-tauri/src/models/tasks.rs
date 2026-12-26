use serde::{Deserialize, Deserializer, Serialize};

fn deserialize_optional_field<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadTask {
    pub id: String,
    pub account_id: String,
    pub thread_id: Option<String>,
    pub source_message_id: Option<String>,
    pub subject_snapshot: Option<String>,
    pub title: String,
    pub notes: Option<String>,
    pub kind: String,
    pub due_kind: String,
    pub due_value: Option<String>,
    pub time_zone: Option<String>,
    pub repeat_interval_days: Option<i64>,
    pub status: String,
    pub completion_source: Option<String>,
    pub evidence_text: Option<String>,
    pub wait_after: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub completed_at: Option<String>,
    /// Absent from tasks written before goals existed.
    #[serde(default)]
    pub goal_id: Option<String>,
    /// The message that finished this task, when sending a linked draft did.
    /// Absent from tasks written before it existed, and cleared when the task
    /// reopens.
    #[serde(default)]
    pub completed_by_email: Option<CompletedByEmail>,
    /// Where the user placed the task in its task board column (To Do or In
    /// Progress); ascending ranks read top to bottom. `None` is unplaced: the
    /// board shows unplaced tasks first, in their automatic order, then
    /// placed tasks by rank. The Done column ignores it. A status change
    /// that moves the task to another column clears it, so the task lands
    /// unplaced at the top of its new column. Absent from tasks written
    /// before it existed.
    #[serde(default)]
    pub board_rank: Option<f64>,
}

/// Where to find the message that finished a task. `message_id` is the
/// outbox row's `provider_id`, the same key a conversation uses to replace its
/// optimistic copy of a send with the synced one (`messages.id`); it is `None`
/// until the provider reports one. The subject is a snapshot, so the record
/// reads the same when the message isn't on this device.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletedByEmail {
    pub account_id: String,
    pub subject: String,
    /// Unix milliseconds when the send was accepted.
    pub sent_at: i64,
    #[serde(default)]
    pub message_id: Option<String>,
    /// The provider thread id of the conversation a reply joined, so a
    /// fallback match can be limited to it. Absent for a new message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<String>,
    /// Normalized To and Cc addresses (bounded), for matching the synced copy
    /// when its id differs from the send receipt's.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recipients: Vec<String>,
}

/// Where a completed task's message is on this device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageLocation {
    pub thread_id: String,
    pub message_id: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateTaskRequest {
    pub account_id: String,
    #[serde(default)]
    pub thread_id: Option<String>,
    #[serde(default)]
    pub source_message_id: Option<String>,
    #[serde(default)]
    pub subject_snapshot: Option<String>,
    pub title: String,
    #[serde(default)]
    pub notes: Option<String>,
    pub kind: String,
    #[serde(default = "default_task_due_kind")]
    pub due_kind: String,
    #[serde(default)]
    pub due_value: Option<String>,
    #[serde(default)]
    pub time_zone: Option<String>,
    #[serde(default)]
    pub repeat_interval_days: Option<i64>,
    #[serde(default)]
    pub evidence_text: Option<String>,
    #[serde(default)]
    pub goal_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateTaskRequest {
    pub id: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default, deserialize_with = "deserialize_optional_field")]
    pub notes: Option<Option<String>>,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub due_kind: Option<String>,
    #[serde(default, deserialize_with = "deserialize_optional_field")]
    pub due_value: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_optional_field")]
    pub time_zone: Option<Option<String>>,
    #[serde(default, deserialize_with = "deserialize_optional_field")]
    pub repeat_interval_days: Option<Option<i64>>,
    #[serde(default, deserialize_with = "deserialize_optional_field")]
    pub goal_id: Option<Option<String>>,
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Goal {
    pub id: String,
    pub account_id: String,
    pub title: String,
    pub notes: Option<String>,
    /// `year`, `half`, or `quarter`.
    pub horizon: String,
    /// One period of the horizon: `2026`, `2026-H2`, or `2026-Q4`.
    pub period: String,
    /// `active`, `achieved`, or `dropped`.
    pub status: String,
    /// A goal of a longer horizon, in an enclosing period, that this one supports.
    pub parent_goal_id: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub closed_at: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateGoalRequest {
    pub account_id: String,
    pub title: String,
    #[serde(default)]
    pub notes: Option<String>,
    pub horizon: String,
    pub period: String,
    #[serde(default)]
    pub parent_goal_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateGoalRequest {
    pub id: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default, deserialize_with = "deserialize_optional_field")]
    pub notes: Option<Option<String>>,
    #[serde(default)]
    pub horizon: Option<String>,
    #[serde(default)]
    pub period: Option<String>,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default, deserialize_with = "deserialize_optional_field")]
    pub parent_goal_id: Option<Option<String>>,
}

/// A file attached to a task. Its description replicates
/// (`EntityType::TaskAttachment`); its bytes travel as sealed objects and
/// stay in `task_attachment_data` until this device downloads them.
/// The source fields are absent (never null) when the file didn't come
/// from mail.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskAttachment {
    pub id: String,
    pub task_id: String,
    pub name: String,
    pub mime_type: String,
    pub size: u64,
    /// Whether the file is a raster image, identified by its bytes.
    pub image: bool,
    /// Whether this device has the file. Another device's file is
    /// unavailable until sync downloads it.
    pub available: bool,
    pub created_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_message_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_attachment_id: Option<String>,
}

/// A mail attachment to copy onto a new task. The bytes are loaded in Rust
/// (`services::load_attachment`) after the message is checked to belong to
/// the task's conversation; raw mail bytes never cross the WebView.
/// Constructed by the task-attachment commands in threestrands-b1b.2.
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskMailAttachmentRef {
    pub message_id: String,
    pub attachment_id: String,
}

fn default_task_due_kind() -> String {
    "none".to_string()
}
