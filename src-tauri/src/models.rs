use serde::{Deserialize, Deserializer, Serialize};
use std::collections::BTreeMap;

fn deserialize_optional_field<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarAccount {
    pub email: String,
    pub connected_at: String,
    pub status: String,
    #[serde(default)]
    pub sort_order: i64,
    #[serde(default = "default_google_provider")]
    pub provider: String,
    #[serde(default)]
    pub oauth_client_id: Option<String>,
    #[serde(default)]
    pub oauth_client_name: Option<String>,
    #[serde(default)]
    pub oauth_client_missing: bool,
}

fn default_google_provider() -> String {
    "google".to_string()
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarOption {
    pub id: String,
    pub account_id: String,
    pub name: String,
    pub primary: bool,
    pub selected: bool,
    pub availability_selected: bool,
    pub writable: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateCalendarEventRequest {
    pub account_id: String,
    pub calendar_id: String,
    pub title: String,
    pub start: String,
    pub end: String,
    /// All-day events carry `YYYY-MM-DD` dates with an exclusive end.
    #[serde(default)]
    pub all_day: bool,
    #[serde(default)]
    pub location: String,
    pub description: String,
    pub attendees: Vec<String>,
    /// The local id of the email the event was added from, kept privately on
    /// the event so the app can recognize it there later. Absent from requests
    /// that do not come from an email.
    #[serde(default)]
    pub source_message_id: Option<String>,
    /// The task the event books time for, kept privately on the event the same way.
    #[serde(default)]
    pub source_task_id: Option<String>,
    /// Stable planning source identity, including contact check-ins without a task.
    #[serde(default)]
    pub source_plan_key: Option<String>,
}

/// Whether an edit or delete applies to one occurrence of a repeating event
/// or to the whole series. Omitted (older callers) means the one occurrence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EventChangeScope {
    #[default]
    Instance,
    Series,
}

/// Replaces an owned event's editable fields. All-day events carry `YYYY-MM-DD`
/// dates with an exclusive end, matching Google; timed events carry RFC 3339.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCalendarEventRequest {
    pub account_id: String,
    pub calendar_id: String,
    pub event_id: String,
    pub title: String,
    pub start: String,
    pub end: String,
    pub all_day: bool,
    pub location: String,
    pub description: String,
    pub attendees: Vec<String>,
    #[serde(default)]
    pub scope: EventChangeScope,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleEvent {
    /// Provider recurrence master identity, independent of an instance start.
    #[serde(default)]
    pub series_id: Option<String>,
    pub id: String,
    /// iCalendar identity shared by calendar copies and recurring instances.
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
    /// Lowercased addresses of the other people on the event.
    pub attendees: Vec<String>,
    /// Each of `attendees`' RSVP (`accepted`, `declined`, `tentative`, or
    /// `needsAction`), keyed by address, when their calendar reports one.
    pub attendee_responses: BTreeMap<String, String>,
    /// Display names for `attendees`, keyed by lowercased address, when
    /// their calendar reports one. Events cached before this field read
    /// with no names.
    #[serde(default)]
    pub attendee_names: BTreeMap<String, String>,
    /// Lowercased organizer address, kept even when the organizer is the
    /// calendar owner. None when the provider omits it or it is no address.
    /// Saved events from before this field read with no organizer.
    #[serde(default)]
    pub organizer: Option<String>,
    pub response_status: Option<String>,
    pub can_respond: bool,
    /// The connected calendar organizes this event and can write to it, so it
    /// may be edited or deleted from the app.
    pub can_edit: bool,
    /// The local id of the email ThreeStrands added this event from, if it did.
    pub source_message_id: Option<String>,
    /// The task ThreeStrands booked this event for, if it did.
    pub source_task_id: Option<String>,
    /// Stable planning source identity, including contact check-ins without a task.
    #[serde(default)]
    pub source_plan_key: Option<String>,
    /// The provider's kind of entry when it is not an ordinary event, such as
    /// Google's `workingLocation`, `outOfOffice`, or `focusTime`. Saved
    /// events from before this field read as ordinary ones.
    #[serde(default)]
    pub event_type: Option<String>,
    /// For a working location, the kind of place: `home`, `office`, or
    /// `custom`. None for other events or when the provider does not say.
    #[serde(default)]
    pub working_location_type: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleResult {
    pub events: Vec<ScheduleEvent>,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatedEventsResult {
    pub events: Vec<crate::calendar::CreatedEvent>,
    pub errors: Vec<String>,
}

/// A transient scheduling query; never part of settings transfer.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeetingAvailabilityRequest {
    pub event_id: String,
    pub account_id: String,
    pub calendar_id: String,
    pub attendees: Vec<String>,
    pub range_start: String,
    pub range_end: String,
    pub preferences: AvailabilityPreferences,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AttendeeAvailability {
    pub email: String,
    pub busy: Vec<BusyInterval>,
    /// False includes permission failures, missing calendars and malformed data.
    pub checked: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeetingAvailabilityResult {
    pub own: AttendeeAvailability,
    pub guests: Vec<AttendeeAvailability>,
    pub candidates: Vec<AvailabilityCandidate>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AvailabilityCandidate {
    pub start: String,
    pub end: String,
    pub status: String,
    /// Other conversations this time was already offered in, while held.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub held_by: Vec<crate::db::offered_holds::HeldBy>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AvailabilityResult {
    pub candidates: Vec<AvailabilityCandidate>,
    pub checked_calendar_count: usize,
    pub total_calendar_count: usize,
    /// Names of the selected calendars, or whole accounts, that could not be checked.
    pub unchecked_calendars: Vec<String>,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct BusyInterval {
    pub start: String,
    pub end: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposedTimeCheck {
    pub status: String,
    pub conflicts: Vec<BusyInterval>,
    pub checked_calendar_count: usize,
    pub total_calendar_count: usize,
    /// Names of the selected calendars, or whole accounts, that could not be checked.
    pub unchecked_calendars: Vec<String>,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProposalEvidence {
    pub source_message_id: String,
    pub excerpt: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MeetingProposal {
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
    pub event_date: Option<String>,
    #[serde(default)]
    pub search_range_start: Option<String>,
    #[serde(default)]
    pub search_range_end: Option<String>,
    /// Weekdays (0 for Sunday) the email named within the search range;
    /// empty allows every day, and is absent from earlier suggestions.
    #[serde(default)]
    pub weekdays: Vec<u8>,
    #[serde(default)]
    pub duration_minutes: Option<u32>,
    #[serde(default)]
    pub time_zone: Option<String>,
    pub confidence: f32,
    /// The detail most likely wrong, such as "Duration not stated"; absent
    /// from suggestions saved before it was asked for.
    #[serde(default)]
    pub uncertain: Option<String>,
    pub evidence: ProposalEvidence,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TaskProposal {
    pub kind: String,
    pub title: String,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default = "default_proposal_due_kind")]
    pub due_kind: String,
    #[serde(default)]
    pub due_value: Option<String>,
    #[serde(default)]
    pub time_zone: Option<String>,
    #[serde(default)]
    pub repeat_interval_days: Option<u32>,
    /// A goal the task would support; absent from suggestions saved before goals.
    #[serde(default)]
    pub goal_id: Option<String>,
    pub confidence: f32,
    /// The detail most likely wrong; see `MeetingProposal::uncertain`.
    #[serde(default)]
    pub uncertain: Option<String>,
    pub evidence: ProposalEvidence,
}

fn default_proposal_due_kind() -> String {
    "none".to_string()
}

/// Newly generated availability must start at least this far ahead of now.
/// Exports before this setting import at the default.
pub(crate) const DEFAULT_MINIMUM_NOTICE_MINUTES: u32 = 60;

fn default_minimum_notice_minutes() -> u32 {
    DEFAULT_MINIMUM_NOTICE_MINUTES
}

#[derive(Debug, Clone, Deserialize, Serialize)]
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

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AvailabilityWindow {
    pub weekday: u8,
    pub start: String,
    pub end: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AvailabilityPreferences {
    pub time_zone: String,
    pub working_windows: Vec<AvailabilityWindow>,
    pub default_duration_minutes: u32,
    pub slot_increment_minutes: u32,
    /// Older settings exports and replicas have no drive-time buffer.
    #[serde(default)]
    pub drive_time_buffer_minutes: u32,
    /// Earliest a newly generated slot or flexible window may start, in
    /// minutes ahead of now. Exports before this setting omit it and import
    /// at the default; new exports always write it. The nested struct does
    /// not deny unknown fields, so earlier builds still import the export.
    #[serde(default = "default_minimum_notice_minutes")]
    pub minimum_notice_minutes: u32,
    /// Free time kept beside every busy interval when generating suggestions.
    /// Exports before this setting omit it and import at zero (no break).
    #[serde(default)]
    pub meeting_break_minutes: u32,
    /// Most meetings already on the user's calendars for a day to still offer
    /// times; zero means no limit. Earlier exports import at zero.
    #[serde(default)]
    pub max_meetings_per_day: u32,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoworkerCalendars {
    pub account_id: String,
    pub emails: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FindAvailabilityRequest {
    #[serde(default)]
    pub coworkers: Option<CoworkerCalendars>,
    pub range_start: String,
    pub range_end: String,
    pub preferences: AvailabilityPreferences,
    /// Spreads candidates across days; `None` keeps the earliest slots.
    #[serde(default)]
    pub max_per_day: Option<usize>,
    /// An in-person meeting: the slot itself needs the drive time buffer free
    /// beside every busy interval, not only beside events with a location.
    #[serde(default)]
    pub in_person: bool,
    /// Returns continuous free windows long enough for the requested duration.
    #[serde(default)]
    pub flexible_windows: bool,
    /// The end of the range shown, when `range_end` runs past it for Show
    /// More: the result cap keeps times before it ahead of later ones.
    #[serde(default)]
    pub shown_range_end: Option<String>,
    /// The conversation the search is for. Its own offered times are not
    /// marked as held.
    #[serde(default)]
    pub thread_id: Option<String>,
    /// Local `YYYY-MM-DD` days to search; empty allows every day.
    #[serde(default)]
    pub dates: Vec<String>,
    /// Times that do not work, avoided without drive time padding.
    #[serde(default)]
    pub excluded_times: Vec<BusyInterval>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckProposedTimeRequest {
    #[serde(default)]
    pub drive_time_buffer_minutes: u32,
    pub start: String,
    pub end: String,
    pub time_zone: String,
    /// See `FindAvailabilityRequest::in_person`.
    #[serde(default)]
    pub in_person: bool,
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

fn default_task_due_kind() -> String {
    "none".to_string()
}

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

/// A locally ranked address from correspondence, saved profiles, or selected
/// system contacts. Relationship reasons use visible sent-mail headers only;
/// the derived ranking is never replicated or exported.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactSuggestion {
    pub email: String,
    pub display_name: Option<String>,
    pub sent_count: i64,
    pub received_count: i64,
    pub last_interacted_at: String,
    pub pinned: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub related_to: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactGroupSuggestion {
    pub id: String,
    pub related_to: Vec<String>,
}

/// One group member as a compose recipient: the primary (first) address to
/// send to, and every address so checks can recognize the person.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct GroupRecipient {
    pub contact_id: String,
    pub display_name: Option<String>,
    pub email: String,
    pub addresses: Vec<String>,
}

/// A group with its members resolved for compose.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ContactGroupRecipients {
    pub id: String,
    pub name: String,
    /// Palette id from `src/contactGroupStyles.json`; `None` is the default tint.
    pub color: Option<String>,
    /// Icon id from `src/contactGroupStyles.json`; `None` is the default icon.
    pub icon: Option<String>,
    pub members: Vec<GroupRecipient>,
}

/// A named set of saved contacts, shared by every account. `member_ids`
/// lists only members whose contact is present on this device. `color` and
/// `icon` are ids from `src/contactGroupStyles.json`; `None` (serialized as
/// null) is the default look.
#[derive(Debug, Clone, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ContactGroup {
    pub id: String,
    pub name: String,
    pub member_ids: Vec<String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactProfile {
    pub id: String,
    pub display_name: Option<String>,
    pub role: Option<String>,
    pub company: Option<String>,
    #[serde(default)]
    pub phone: Option<String>,
    pub location: Option<String>,
    pub bio: Option<String>,
    pub notes: Option<String>,
    pub links: Vec<String>,
    pub photo_data: Option<String>,
    pub favorite: bool,
    pub addresses: Vec<String>,
    pub sent_count: i64,
    pub received_count: i64,
    pub last_interacted_at: Option<String>,
    /// `MM-DD`, or `YYYY-MM-DD` when the year is known.
    #[serde(default)]
    pub birthday: Option<String>,
    #[serde(default)]
    pub keep_in_touch: KeepInTouch,
    /// When the next keep-in-touch reminder falls due. Derived from
    /// `keep_in_touch` and mail history on every read; never stored.
    #[serde(default)]
    pub keep_in_touch_due_at: Option<String>,
    /// IANA zone this person's proposed times are assumed to be in. `None`
    /// means the same zone as the user.
    #[serde(default)]
    pub time_zone: Option<String>,
}

/// Keep-in-touch reminder settings stored on a saved contact. Every field is
/// optional so profiles, sync records, and exports from older builds read as
/// "reminders off".
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct KeepInTouch {
    /// Days between touches; `None` turns reminders off.
    pub interval_days: Option<i64>,
    /// When reminders were turned on; the due date counts from here until
    /// there is any interaction.
    pub started_at: Option<String>,
    /// The next reminder is pushed to this instant until a newer touch.
    pub snoozed_until: Option<String>,
    pub snoozed_at: Option<String>,
    /// Latest touch logged by hand (a call, a coffee). It also outlives
    /// mail retention pruning.
    pub last_touch_at: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactRecord {
    pub id: String,
    pub display_name: Option<String>,
    pub role: Option<String>,
    pub company: Option<String>,
    #[serde(default)]
    pub phone: Option<String>,
    pub location: Option<String>,
    pub bio: Option<String>,
    pub notes: Option<String>,
    pub links: Vec<String>,
    pub photo_data: Option<String>,
    pub favorite: bool,
    pub addresses: Vec<String>,
    #[serde(default)]
    pub birthday: Option<String>,
    #[serde(default)]
    pub keep_in_touch: KeepInTouch,
    /// Added after 0.67.0; records from older builds omit it.
    #[serde(default)]
    pub time_zone: Option<String>,
}
impl From<&ContactProfile> for ContactRecord {
    fn from(c: &ContactProfile) -> Self {
        Self {
            time_zone: c.time_zone.clone(),
            birthday: c.birthday.clone(),
            keep_in_touch: c.keep_in_touch.clone(),
            id: c.id.clone(),
            display_name: c.display_name.clone(),
            role: c.role.clone(),
            company: c.company.clone(),
            phone: c.phone.clone(),
            location: c.location.clone(),
            bio: c.bio.clone(),
            notes: c.notes.clone(),
            links: c.links.clone(),
            photo_data: c.photo_data.clone(),
            favorite: c.favorite,
            addresses: c.addresses.clone(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactTimelineItem {
    pub thread_id: String,
    pub account_id: String,
    pub contact_email: String,
    pub subject: String,
    pub snippet: String,
    pub sent_at: String,
    pub labels: Vec<String>,
}

/// A muted or blocked sender in one account. For `action` `mute`, sync marks
/// their new mail read and archives it; for `block` (made by Mark Spam), sync
/// moves it to Spam. `match_kind` is `address` (the exact address) or
/// `domain` (anyone at it); a block is always an address.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SenderRule {
    pub id: String,
    pub account_id: String,
    pub match_kind: String,
    pub match_value: String,
    pub action: String,
    pub created_at: String,
    /// When this device last saw new mail the rule matched (the message's
    /// date, in UTC). Device-local bookkeeping: it is left out of the
    /// synchronized record (see [`SenderRule::sync_payload`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_matched_at: Option<String>,
}

impl SenderRule {
    /// The record other devices receive. `lastMatchedAt` stays on this
    /// device: it would change with every message a blocked sender sends,
    /// and each device sees the same mail for itself.
    pub fn sync_payload(&self) -> serde_json::Value {
        let mut value = serde_json::to_value(self).unwrap_or_default();
        if let Some(object) = value.as_object_mut() {
            object.remove("lastMatchedAt");
        }
        value
    }
}

/// What a batch of conversation changes did to blocked senders.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadMutationsResult {
    /// Blocks Mark Spam added (not ones it refreshed), for Undo to remove.
    pub created_block_ids: Vec<String>,
    /// Whether any block was added, refreshed, or removed.
    pub blocks_changed: bool,
    /// The blocks Not spam removed, in full: the app names their addresses
    /// and hands them back to Undo to restore them exactly.
    pub removed_blocks: Vec<SenderRule>,
}

/// A new mute, and what it did to conversations already in the Inbox, so the
/// app can offer Undo.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MuteResult {
    pub rule: SenderRule,
    /// Conversations archived (and marked read) along with the mute.
    pub archived_thread_ids: Vec<String>,
    /// Those of them that were unread before.
    pub unread_thread_ids: Vec<String>,
}

/// Everything stored from one sender address in one account, including the
/// automated mail the contact index leaves out.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SenderHistory {
    pub received_count: i64,
    /// Received messages no longer marked unread.
    pub read_count: i64,
    pub first_at: Option<String>,
    /// The user's latest message to the address, from this account.
    pub last_sent_at: Option<String>,
    /// Newest first, one entry per received message.
    pub recent_received_at: Vec<String>,
    /// Conversations from the sender still in the Inbox, newest first.
    pub inbox_thread_ids: Vec<String>,
    /// Conversations from the sender outside Trash, newest first.
    pub threads: Vec<SenderThread>,
}

/// How well the user knows a message's sender, for the Trust section. Read
/// only from the local mail cache and contacts; nothing leaves the device.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SenderFamiliarity {
    /// Messages the user sent to the address, from any account.
    pub sent_count: i64,
    pub first_sent_at: Option<String>,
    /// Whether mail from the address arrived before this message.
    pub received_before: bool,
    /// When the earliest earlier message from the address was sent.
    pub first_received_at: Option<String>,
    /// The saved contact's name, when the address belongs to a saved contact.
    pub contact_name: Option<String>,
    /// Other addresses the user knows under the same display name: saved
    /// contacts' addresses and addresses the user has written to.
    pub name_matches: Vec<String>,
    /// Domains of saved contacts' addresses and of addresses the user has
    /// written to, lowercased.
    pub known_domains: Vec<String>,
    pub delivery_patterns: Vec<SenderDeliveryPattern>,
}

/// User-confirmed delivery relationships, scoped to one account and replicated;
/// these are evidence about a pattern, never an exemption from security checks.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SenderDeliveryPattern {
    pub id: String,
    pub sender_email: String,
    pub reply_to: Option<String>,
    pub link_origins: Vec<String>,
    pub authenticated: bool,
    pub source_message_id: String,
    pub confirmed_at: String,
}

/// One conversation in a sender's history, dated by the sender's newest message in it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SenderThread {
    pub thread_id: String,
    pub subject: String,
    pub snippet: String,
    pub sent_at: String,
}

/// Local correspondence history with one person, across every address they
/// use. Automated mail is excluded, matching the rest of the contact index.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactActivity {
    pub sent_count: i64,
    pub received_count: i64,
    pub thread_count: i64,
    pub first_at: Option<String>,
    pub last_sent_at: Option<String>,
    /// Newest first, one entry per received message.
    pub recent_received_at: Vec<String>,
}

/// One attachment a person sent, with the message it arrived on.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactFile {
    pub message_id: String,
    pub thread_id: String,
    pub subject: String,
    pub sent_at: String,
    pub attachment: MessageAttachment,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactFiles {
    /// Newest first.
    pub files: Vec<ContactFile>,
    pub total: i64,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveContactRequest {
    pub id: Option<String>,
    pub display_name: Option<String>,
    pub role: Option<String>,
    pub company: Option<String>,
    #[serde(default)]
    pub phone: Option<String>,
    pub location: Option<String>,
    pub bio: Option<String>,
    pub notes: Option<String>,
    pub links: Vec<String>,
    pub photo_data: Option<String>,
    pub favorite: bool,
    pub addresses: Vec<String>,
    #[serde(default)]
    pub birthday: Option<String>,
    /// `None` keeps the stored settings. The webview changes reminders only
    /// through the dedicated keep-in-touch commands, so a profile form
    /// holding an older copy can never overwrite a newer snooze or touch.
    #[serde(skip)]
    pub keep_in_touch: Option<KeepInTouch>,
    /// `None` keeps the stored zone; `Some(None)` clears it. Never read from
    /// the webview, so a profile form holding an older copy cannot overwrite it.
    #[serde(skip)]
    pub time_zone: Option<Option<String>>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContactFieldSuggestion {
    pub field: String,
    pub value: String,
    pub source_message_id: String,
    pub source_thread_id: String,
    pub excerpt: String,
}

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
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatAvailability {
    pub range_start: String,
    pub range_end: String,
    pub duration_minutes: Option<u32>,
    /// Allowed weekdays, 0 for Sunday; empty allows every day.
    pub weekdays: Vec<u8>,
    /// Earliest local start, `HH:MM`.
    pub day_start: Option<String>,
    /// Latest local end, `HH:MM`.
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
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ThreadMutation {
    Archive {
        thread_id: String,
        value: bool,
    },
    Trash {
        thread_id: String,
        value: bool,
    },
    Spam {
        thread_id: String,
        value: bool,
    },
    Read {
        thread_id: String,
        value: bool,
    },
    Star {
        thread_id: String,
        value: bool,
    },
    Label {
        thread_id: String,
        label_id: String,
        value: bool,
    },
}

impl ThreadMutation {
    pub fn thread_id(&self) -> &str {
        match self {
            Self::Archive { thread_id, .. }
            | Self::Trash { thread_id, .. }
            | Self::Spam { thread_id, .. }
            | Self::Read { thread_id, .. }
            | Self::Star { thread_id, .. }
            | Self::Label { thread_id, .. } => thread_id,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FailedMutation {
    pub id: String,
    pub kind: String,
    pub thread_id: String,
    pub attempts: i64,
    pub error: String,
    pub created_at: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
/// Messages of one conversation set aside for the same reason.
pub struct QuarantinedMessage {
    /// One of the messages, named when it is the only one.
    pub message_id: String,
    pub thread_id: String,
    pub error: String,
    /// When the most recent of these messages was first set aside.
    pub created_at: String,
    pub message_count: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncStatus {
    pub state: &'static str,
    pub last_successful_sync: Option<String>,
    pub cursor: Option<String>,
    pub pending_mutations: i64,
    pub failed_mutations: Vec<FailedMutation>,
    pub quarantined_messages: Vec<QuarantinedMessage>,
    pub error: Option<String>,
    /// The last sync failure of each account whose latest check for new mail
    /// failed. Unlike `error`, failed queued actions never appear here.
    pub fetch_errors: Vec<AccountSyncError>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountSyncError {
    pub account_id: String,
    pub error: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Label {
    pub id: String,
    pub name: String,
    pub kind: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateLabelRequest {
    pub name: String,
    #[serde(default)]
    pub folder: bool,
    #[serde(default)]
    pub account_id: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateLabelRequest {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub account_id: Option<String>,
}

/// A user-defined, persistent inbox view that narrows one account's inbox to
/// threads matching one rule (sending domain, Gmail label, or a substring
/// pattern against the sender address). Purely local — unlike `Label`,
/// there's no provider-side equivalent to sync against. Scoped to a single
/// account: it never applies to another account's mail, even when viewing
/// every account merged together.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SplitInbox {
    pub id: String,
    pub name: String,
    pub match_kind: String,
    pub match_value: String,
    pub sort_order: i64,
    pub created_at: String,
    pub account_id: String,
}

/// Account-scoped unread and total conversation counts for Mail views.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MailboxUnreadCounts {
    /// Total follow-ups, including read and archived conversations.
    pub starred: i64,
    pub inbox: i64,
    pub splits: std::collections::HashMap<String, i64>,
    pub inbox_total: i64,
    pub split_totals: std::collections::HashMap<String, i64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateSplitInboxRequest {
    pub name: String,
    pub match_kind: String,
    pub match_value: String,
    pub account_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSplitInboxRequest {
    pub id: String,
    pub name: String,
}

/// A user-authored canned-text template inserted into a compose body via the
/// snippet picker. Purely local, and global across accounts — unlike
/// `SplitInbox`, there's no per-account ownership.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snippet {
    pub id: String,
    pub name: String,
    pub body: String,
    pub created_at: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateSnippetRequest {
    pub name: String,
    pub body: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSnippetRequest {
    pub id: String,
    pub name: String,
    pub body: String,
}

/// A Markdown note. Daily notes have a `daily_date`, which is also their
/// title. `updated_at` and `trashed_at` are when this device saw the
/// change; they aren't synchronized. Deserialized only from local receipts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Note {
    pub id: String,
    pub title: String,
    /// Authored title when the displayed name is disambiguated locally.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authored_title: Option<String>,
    pub body: String,
    pub daily_date: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub trashed: bool,
    #[serde(default)]
    pub starred: bool,
    #[serde(default)]
    pub exclude_from_ai: bool,
    pub trashed_at: Option<String>,
}

/// The outcome of saving an edit. `saved` is false when the note changed
/// (or was deleted) after the edit started; `note` is then the note as it
/// is now, and nothing was written. For a day without a note, saving an
/// empty body saves nothing and `note` is `None`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteSave {
    pub saved: bool,
    pub note: Option<Note>,
    /// After a rename, how links in other notes followed it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub relink: Option<NoteRelink>,
}

/// What renaming a note did to links in other notes: how many notes now
/// link to the new title, and the titles of notes that keep the old link
/// because changing them would pass the sync size limit or settle a
/// conflict nobody chose.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteRelink {
    pub updated: usize,
    pub kept_old_link: Vec<String>,
}

/// A note named in a link or a title picker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteTitle {
    pub id: String,
    pub title: String,
    pub daily_date: Option<String>,
}

/// A note as the note list shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteSummary {
    pub id: String,
    pub title: String,
    pub daily_date: Option<String>,
    pub preview: String,
    pub updated_at: String,
    /// When this device last opened the note.
    pub visited_at: Option<String>,
    pub starred: bool,
    pub trashed_at: Option<String>,
}

/// Which note lifecycle states a search includes. Omitted scopes keep active-only search.
#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NoteSearchScope {
    #[default]
    Active,
    All,
    Trash,
    Starred,
    Published,
}

/// A note matching a search, with the matching text marked by U+0001 and
/// U+0002 as in mail search.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteSearchHit {
    pub trashed: bool,
    pub starred: bool,
    pub id: String,
    pub title: String,
    pub daily_date: Option<String>,
    pub match_snippet: String,
}

/// Another note's link to this one, with the line it sits on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteBacklink {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reference: Option<crate::note_entities::NoteReference>,
    pub note_id: String,
    pub title: String,
    pub daily_date: Option<String>,
    pub context: String,
}

/// A note's links in both directions: notes that link here, the titles
/// this note links to that no note has yet, and all the titles it links to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteLinks {
    pub backlinks: Vec<NoteBacklink>,
    pub unlinked: Vec<String>,
    /// Every title this note links to, once each, in order.
    pub links: Vec<String>,
}

/// How much of the space set aside for notes in a sync snapshot they use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NotesStorage {
    pub used_bytes: u64,
    pub limit_bytes: u64,
    /// Files attached to notes. They sync apart from the snapshot, so they
    /// don't count toward `limit_bytes`.
    pub attachment_count: u64,
    pub attachment_bytes: u64,
}

/// A file attached to a note.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteAttachment {
    pub id: String,
    pub note_id: String,
    pub name: String,
    pub mime_type: String,
    pub size: u64,
    /// Whether the file is a raster image a note shows in place.
    pub image: bool,
    /// Whether this device has the file. Another device's file is
    /// unavailable until sync downloads it.
    pub available: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateNoteRequest {
    pub title: String,
    pub body: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateNoteRequest {
    pub id: String,
    pub title: String,
    pub body: String,
    /// The `updatedAt` of the version the edit started from.
    pub expected_updated_at: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthStatus {
    pub configured: bool,
    /// The primary mail account's Google credentials are usable. Calendar
    /// accounts don't count; see `calendar_connected`.
    pub connected: bool,
    /// At least one calendar account is signed in.
    pub calendar_connected: bool,
    pub gmail_configured: bool,
    pub calendar_configured: bool,
    pub bundled_calendar: bool,
    pub env_override: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub email: String,
    pub display_name: Option<String>,
    /// App-only account label; never used as the outgoing sender name.
    #[serde(default)]
    pub nickname: Option<String>,
    pub color: String,
    pub status: String,
    /// Which backend this account authenticates and syncs through, e.g.
    /// `"gmail"`. A plain string, like `status`, rather than a Rust enum: the
    /// set of valid values is enforced in `db::accounts` and mirrored by the
    /// frontend's `MailProvider` type, and a string round-trips through the
    /// database and the settings-transfer format without a mapping layer.
    pub provider: String,
    /// How this account models user-visible labels, so the UI can hide label
    /// actions a provider can never perform (rename on IMAP; create/delete/
    /// toggle on an IMAP account with no label storage) rather than offering
    /// an action that can only fail and roll back. Derived on read from the
    /// account's provider and, for IMAP, its saved `label_storage` — it is
    /// NOT a stored column. `#[serde(default)]` so an account deserialized
    /// without it (the sync projection, a settings import, an older cache
    /// row) is treated as the Gmail many-to-many model, the pre-IMAP
    /// behaviour. The settings-transfer format uses `TransferAccount`, not
    /// this struct, so this field does not reach the export.
    #[serde(default)]
    pub label_model: crate::provider::LabelModel,
    pub sort_order: i64,
    pub connected_at: String,
    pub last_synced_at: Option<String>,
    /// Whether the user set this account up on THIS device. Device-local: it
    /// is never in a replicated-sync payload or the settings export. An
    /// account another device synchronized in arrives `false` ("available,
    /// not set up here") and becomes `true` only when it connects here.
    #[serde(default = "default_on_this_device")]
    pub on_this_device: bool,
    /// Device-local OAuth client binding (`google_oauth_clients.client_id`),
    /// never exported or replicated.
    #[serde(default)]
    pub oauth_client_id: Option<String>,
    /// Derived display name for `oauth_client_id`, populated on read.
    #[serde(default)]
    pub oauth_client_name: Option<String>,
    /// True when the account's Gmail OAuth client is unavailable on this device.
    #[serde(default)]
    pub oauth_client_missing: bool,
}

fn default_on_this_device() -> bool {
    true
}

/// The mail providers this build can connect, i.e. the `accounts.provider`
/// values it understands. [`Account::provider`] stays a plain string at the
/// storage and transfer boundary; code that has to act on the provider —
/// choosing a credential flow or a sync backend — parses it into this.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MailProviderKind {
    Gmail,
    /// An IMAP/SMTP account (password auth in v1). Added in Phase 1 slice 2;
    /// the IMAP sync/send implementation lands in later phases. Having the
    /// kind now lets a non-OAuth account be recorded, parsed and transferred.
    Imap,
}

impl MailProviderKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Gmail => "gmail",
            Self::Imap => "imap",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "gmail" => Some(Self::Gmail),
            "imap" => Some(Self::Imap),
            _ => None,
        }
    }
}

/// The `accounts.provider` values this build understands. Checked wherever a
/// provider string reaches storage from outside the process — today that is
/// only the settings-transfer import path, since every other writer sets it
/// from a [`MailProviderKind`] itself.
pub fn is_known_account_provider(value: &str) -> bool {
    MailProviderKind::parse(value).is_some()
}

#[cfg(test)]
mod mail_provider_kind_tests {
    use super::{is_known_account_provider, MailProviderKind};

    #[test]
    // One entry per provider; the list grows as providers are added.
    fn stored_provider_strings_round_trip() {
        for kind in [MailProviderKind::Gmail, MailProviderKind::Imap] {
            assert_eq!(MailProviderKind::parse(kind.as_str()), Some(kind));
            assert!(is_known_account_provider(kind.as_str()));
            assert_eq!(
                serde_json::to_value(kind).unwrap(),
                serde_json::json!(kind.as_str()),
                "the IPC spelling must match the stored one"
            );
        }
        assert_eq!(
            MailProviderKind::parse("gmail"),
            Some(MailProviderKind::Gmail)
        );
        assert_eq!(
            MailProviderKind::parse("imap"),
            Some(MailProviderKind::Imap)
        );
        assert_eq!(MailProviderKind::parse("Gmail"), None);
        assert_eq!(MailProviderKind::parse("exchange"), None);
    }
}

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
