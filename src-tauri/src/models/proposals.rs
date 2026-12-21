use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProposalEvidence {
    pub source_message_id: String,
    pub excerpt: String,
}

#[allow(dead_code)]
#[derive(JsonSchema)]
#[serde(rename_all = "lowercase")]
enum MeetingIntent {
    Attend,
    Schedule,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MeetingProposal {
    #[schemars(with = "MeetingIntent")]
    pub intent: String,
    pub title: String,
    pub participants: Vec<String>,
    #[serde(default)]
    pub location: Option<String>,
    pub raw_time_language: String,
    #[serde(default)]
    pub normalized_start: Option<String>,
    #[serde(default)]
    pub normalized_end: Option<String>,
    /// A `YYYY-MM-DD` day for an event with a date but no time; absent from
    /// suggestions saved before date-only events.
    #[serde(default)]
    #[schemars(description = "")]
    pub event_date: Option<String>,
    #[serde(default)]
    pub search_range_start: Option<String>,
    #[serde(default)]
    pub search_range_end: Option<String>,
    /// Weekdays (0 for Sunday) the email named within the search range;
    /// empty allows every day, and is absent from earlier suggestions.
    #[serde(default)]
    #[schemars(inner(range(max = 6)), description = "")]
    pub weekdays: Vec<u8>,
    #[serde(default)]
    pub duration_minutes: Option<u32>,
    #[serde(default)]
    pub time_zone: Option<String>,
    pub confidence: f32,
    /// The detail most likely wrong, such as "Duration not stated"; absent
    /// from suggestions saved before it was asked for.
    #[serde(default)]
    #[schemars(description = "")]
    pub uncertain: Option<String>,
    pub evidence: ProposalEvidence,
}

#[allow(dead_code)]
#[derive(JsonSchema)]
#[serde(rename_all = "snake_case")]
enum TaskKind {
    Action,
    FollowUp,
    WaitingFor,
}

#[allow(dead_code)]
#[derive(JsonSchema)]
#[serde(rename_all = "lowercase")]
enum DueKind {
    None,
    Date,
    Datetime,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TaskProposal {
    #[schemars(with = "TaskKind")]
    pub kind: String,
    pub title: String,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default = "default_proposal_due_kind")]
    #[schemars(with = "DueKind")]
    pub due_kind: String,
    #[serde(default)]
    pub due_value: Option<String>,
    #[serde(default)]
    pub time_zone: Option<String>,
    #[serde(default)]
    pub repeat_interval_days: Option<u32>,
    /// A goal the task would support; absent from suggestions saved before goals.
    #[serde(default)]
    #[schemars(description = "")]
    pub goal_id: Option<String>,
    pub confidence: f32,
    /// The detail most likely wrong; see `MeetingProposal::uncertain`.
    #[serde(default)]
    #[schemars(description = "")]
    pub uncertain: Option<String>,
    pub evidence: ProposalEvidence,
}

fn default_proposal_due_kind() -> String {
    "none".to_string()
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub enum ActionProposal {
    Meeting(MeetingProposal),
    Task(TaskProposal),
}

/// The verified proposals from one thread analysis. `hidden_count` counts
/// provider proposals that were withheld because they failed schema or
/// evidence validation; they are never shown to the user. `extra_count`
/// counts valid proposals past the per-analysis limit.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ActionAnalysis {
    pub proposals: Vec<ActionProposal>,
    pub hidden_count: usize,
    #[serde(default)]
    pub extra_count: usize,
}
