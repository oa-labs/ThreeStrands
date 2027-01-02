use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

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

/// The calendar providers this build can connect, i.e. the
/// `calendar_accounts.provider` values it understands.
/// [`CalendarAccount::provider`] stays a plain string at the storage and
/// transfer boundary; code that has to act on the provider — choosing a
/// credential flow or a calendar backend — parses it into this.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CalendarProviderKind {
    Google,
    /// Microsoft Graph Calendar. The provider seam lands before the
    /// implementation; `calendar::provider_for` still refuses it.
    Microsoft,
}

impl CalendarProviderKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Google => "google",
            Self::Microsoft => "microsoft",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "google" => Some(Self::Google),
            "microsoft" => Some(Self::Microsoft),
            _ => None,
        }
    }
}

/// The `calendar_accounts.provider` values this build understands. Checked
/// wherever a provider string reaches storage from outside the process,
/// mirroring [`super::is_known_account_provider`] for mail accounts.
pub fn is_known_calendar_provider(value: &str) -> bool {
    CalendarProviderKind::parse(value).is_some()
}

#[cfg(test)]
mod calendar_provider_kind_tests {
    use super::{is_known_calendar_provider, CalendarProviderKind};

    #[test]
    // One entry per provider; the list grows as providers are added.
    fn stored_provider_strings_round_trip() {
        for kind in [
            CalendarProviderKind::Google,
            CalendarProviderKind::Microsoft,
        ] {
            assert_eq!(CalendarProviderKind::parse(kind.as_str()), Some(kind));
            assert!(is_known_calendar_provider(kind.as_str()));
            assert_eq!(
                serde_json::to_value(kind).unwrap(),
                serde_json::json!(kind.as_str()),
                "the IPC spelling must match the stored one"
            );
        }
        assert_eq!(
            CalendarProviderKind::parse("google"),
            Some(CalendarProviderKind::Google)
        );
        assert_eq!(
            CalendarProviderKind::parse("microsoft"),
            Some(CalendarProviderKind::Microsoft)
        );
        assert_eq!(CalendarProviderKind::parse("Google"), None);
        assert_eq!(CalendarProviderKind::parse("exchange"), None);
        assert!(!is_known_calendar_provider("exchange"));
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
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

/// One calendar account whose calendars could not be listed, when the other
/// accounts loaded fine.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarListFailure {
    pub account_id: String,
    pub message: String,
    pub needs_reconnect: bool,
}

/// The result of listing calendars across accounts: every account that
/// loaded, plus one failure entry per account that did not.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarOptionsListing {
    pub calendars: Vec<CalendarOption>,
    pub failures: Vec<CalendarListFailure>,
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
    /// The lowercased sender email of the message the event was added from,
    /// stored privately so future suggestions from that sender/org can match it.
    #[serde(default)]
    pub source_sender: Option<String>,
}

/// Whether an edit applies to one occurrence of a repeating event
/// or to the whole series. Omitted (older callers) means the one occurrence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EventChangeScope {
    #[default]
    Instance,
    Series,
}

/// Whether a delete applies to one occurrence of a repeating event,
/// this occurrence and every following one, or the whole series.
/// Omitted (older callers) means the one occurrence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum EventDeleteScope {
    #[default]
    Instance,
    Following,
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
    /// Sender address of the email ThreeStrands added this event from, if known.
    #[serde(default)]
    pub source_sender: Option<String>,
    /// Non-consumer sender domain of that email (e.g. `northway.org`), if any.
    #[serde(default)]
    pub source_domain: Option<String>,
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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, JsonSchema)]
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

/// Newly generated availability must start at least this far ahead of now.
/// Exports before this setting import at the default.
pub const DEFAULT_MINIMUM_NOTICE_MINUTES: u32 = 60;

fn default_minimum_notice_minutes() -> u32 {
    DEFAULT_MINIMUM_NOTICE_MINUTES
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
