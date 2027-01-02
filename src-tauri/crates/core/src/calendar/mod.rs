pub mod google;

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use async_trait::async_trait;

use crate::auth::{AccessTokenError, OAuthCredential};
use crate::models::{
    AttendeeAvailability, BusyInterval, CalendarOption, CalendarProviderKind,
    CreateCalendarEventRequest, EventDeleteScope, ScheduleEvent, UpdateCalendarEventRequest,
};

pub use google::{is_holiday_calendar, rank_locations};

#[derive(Debug, Clone)]
pub struct FreeBusyResult {
    pub busy: Vec<BusyInterval>,
    pub checked_calendar_count: usize,
    /// Selected calendars whose busy times could not be read.
    pub unchecked_calendar_ids: Vec<String>,
    pub errors: Vec<String>,
}

/// A location written on one event, and when that event starts (Unix seconds),
/// for ranking.
#[derive(Debug, Clone, PartialEq)]
pub struct LocationUse {
    pub location: String,
    pub starts_at: Option<i64>,
}

/// The private extended property naming the email an event was added from.
/// Private properties live on this calendar's copy only: guests never see them.
pub(crate) const SOURCE_MESSAGE_PROPERTY: &str = "threestrandsSourceMessage";
/// The private extended property naming the task an event books time for.
pub(crate) const SOURCE_TASK_PROPERTY: &str = "threestrandsSourceTask";
pub(crate) const SOURCE_PLAN_PROPERTY: &str = "threestrandsSourcePlan";
/// The private extended property naming the email sender an event was added from.
pub(crate) const SOURCE_SENDER_PROPERTY: &str = "threestrandsSourceSender";
/// The private extended property naming the non-consumer sender domain.
pub(crate) const SOURCE_DOMAIN_PROPERTY: &str = "threestrandsSourceDomain";
/// Consumer webmail domains skipped for `threestrandsSourceDomain` so two
/// unrelated `@gmail.com` senders never match by domain.
pub(crate) const CONSUMER_EMAIL_DOMAINS: &[&str] = &[
    "gmail.com",
    "googlemail.com",
    "icloud.com",
    "me.com",
    "mac.com",
    "outlook.com",
    "hotmail.com",
    "live.com",
    "msn.com",
    "yahoo.com",
    "ymail.com",
    "rocketmail.com",
    "aol.com",
    "proton.me",
    "protonmail.com",
    "pm.me",
    "fastmail.com",
    "fastmail.fm",
    "hey.com",
    "tutanota.com",
    "tuta.io",
    "tuta.com",
    "zoho.com",
    "gmx.com",
    "gmx.net",
    "mail.com",
    "yandex.com",
    "comcast.net",
    "verizon.net",
    "att.net",
    "sbcglobal.net",
    "cox.net",
    "charter.net",
    "bellsouth.net",
    "earthlink.net",
];
/// Google's limit on an extended property value; a longer id is not stored.
pub(crate) const MAX_EXTENDED_PROPERTY_VALUE_BYTES: usize = 1024;

/// Bounds the attendee addresses kept per event; Google may list hundreds on
/// large meetings and the client only matches them against contacts.
pub(crate) const MAX_EVENT_ATTENDEES: usize = 100;

pub(crate) fn is_consumer_email_domain(domain: &str) -> bool {
    CONSUMER_EMAIL_DOMAINS.contains(&domain)
}

pub(crate) fn is_valid_email_domain(domain: &str) -> bool {
    !domain.is_empty()
        && domain.len() <= MAX_EXTENDED_PROPERTY_VALUE_BYTES
        && !domain.chars().any(char::is_whitespace)
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !domain.contains('@')
}

pub(crate) fn normalize_source_sender(raw: &str) -> Option<String> {
    let normalized = raw.trim().to_ascii_lowercase();
    if normalized.is_empty()
        || normalized.len() > MAX_EXTENDED_PROPERTY_VALUE_BYTES
        || normalized.chars().any(char::is_whitespace)
    {
        return None;
    }
    let mut parts = normalized.split('@');
    let local = parts.next()?;
    let domain = parts.next()?;
    if parts.next().is_some() || local.is_empty() || !is_valid_email_domain(domain) {
        return None;
    }
    Some(normalized)
}

pub(crate) fn normalize_source_domain(raw: &str) -> Option<String> {
    let normalized = raw.trim().to_ascii_lowercase();
    (is_valid_email_domain(&normalized) && !is_consumer_email_domain(&normalized))
        .then_some(normalized)
}

pub(crate) fn source_domain_from_sender(sender: &str) -> Option<&str> {
    let domain = sender.rsplit_once('@')?.1;
    (is_valid_email_domain(domain) && !is_consumer_email_domain(domain)).then_some(domain)
}

/// One event as the daily meeting limit sees it, in provider-neutral
/// terms: identity plus the fields `counted_meeting_days` rules on.
/// Providers map their wire shapes onto this (Google deserializes its own
/// `GoogleMeetingCountEvent` and converts).
#[derive(Debug, Clone, PartialEq)]
pub struct MeetingCountEvent {
    pub id: Option<String>,
    pub ical_uid: Option<String>,
    pub status: Option<String>,
    pub transparency: Option<String>,
    pub event_type: Option<String>,
    /// Timed start/end as RFC 3339; `None` for all-day events.
    pub start_date_time: Option<String>,
    pub end_date_time: Option<String>,
    pub attendees: Vec<MeetingCountAttendee>,
}

/// One attendee as meeting counting sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct MeetingCountAttendee {
    pub is_self: bool,
    pub response_status: Option<String>,
}

/// The local days a counted meeting occupies, or `None` when the event does
/// not count toward the daily limit. Counted meetings are timed (not
/// all-day), opaque, not cancelled, not declined by the user, and ordinary
/// events (`eventType` absent or `default`). Malformed wire times skip the
/// event instead of failing the calendar.
fn counted_meeting_days(
    event: &MeetingCountEvent,
    zone: chrono_tz::Tz,
) -> Option<Vec<chrono::NaiveDate>> {
    if event.status.as_deref() == Some("cancelled")
        || event.transparency.as_deref() == Some("transparent")
        || !matches!(event.event_type.as_deref(), None | Some("default"))
        || event.attendees.iter().any(|attendee| {
            attendee.is_self && attendee.response_status.as_deref() == Some("declined")
        })
    {
        return None;
    }
    let start_text = event.start_date_time.as_deref()?;
    let end_text = event.end_date_time.as_deref()?;
    let start = chrono::DateTime::parse_from_rfc3339(start_text).ok()?;
    let end = chrono::DateTime::parse_from_rfc3339(end_text).ok()?;
    if end <= start {
        return None;
    }
    let first = start.with_timezone(&zone).date_naive();
    let end_local = end.with_timezone(&zone);
    // An event ending exactly at local midnight occupies no part of the
    // next day.
    let last = if end_local.time() == chrono::NaiveTime::MIN {
        end_local
            .date_naive()
            .checked_sub_signed(chrono::Duration::days(1))?
    } else {
        end_local.date_naive()
    };
    // Defensive bound: a counted span beyond a year is wire nonsense here,
    // and the search range never runs that long.
    if last.signed_duration_since(first).num_days() > 366 {
        return None;
    }
    let mut days = Vec::new();
    let mut day = first;
    while day <= last {
        days.push(day);
        if day == last {
            break;
        }
        day += chrono::Duration::days(1);
    }
    Some(days)
}

/// Counted meetings per local day across every given calendar's events.
/// Copies of one meeting on several calendars (same iCalUID and start, or
/// the same id) count once; instances of a recurring series share an
/// iCalUID but start at different times and each counts.
pub fn count_meetings_per_day(
    events: &[MeetingCountEvent],
    zone: chrono_tz::Tz,
) -> Vec<(chrono::NaiveDate, u32)> {
    let mut seen = std::collections::HashSet::new();
    let mut counts: BTreeMap<chrono::NaiveDate, u32> = BTreeMap::new();
    for event in events {
        let Some(days) = counted_meeting_days(event, zone) else {
            continue;
        };
        let identity = event
            .ical_uid
            .as_deref()
            .filter(|uid| !uid.is_empty())
            .map(|uid| {
                format!(
                    "{uid}|{}",
                    event.start_date_time.as_deref().unwrap_or_default()
                )
            })
            .or_else(|| event.id.clone());
        if let Some(identity) = identity {
            if !seen.insert(identity) {
                continue;
            }
        }
        for day in days {
            *counts.entry(day).or_insert(0) += 1;
        }
    }
    counts.into_iter().collect()
}

/// Why a calendar list could not be read. Only a rejected OAuth refresh
/// (`invalid_grant` and kin) counts as needing a reconnect; a Google API
/// failure such as an HTTP 401 from the calendarList fetch stays `Other`,
/// so a transient rejection never forces one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CalendarListError {
    ReauthenticationRequired(String),
    Other(String),
}

impl CalendarListError {
    pub fn needs_reconnect(&self) -> bool {
        matches!(self, Self::ReauthenticationRequired(_))
    }

    pub fn message(&self) -> &str {
        match self {
            Self::ReauthenticationRequired(message) | Self::Other(message) => message,
        }
    }
}

impl std::fmt::Display for CalendarListError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.message())
    }
}

impl std::error::Error for CalendarListError {}

impl From<AccessTokenError> for CalendarListError {
    fn from(error: AccessTokenError) -> Self {
        match error {
            AccessTokenError::ReauthenticationRequired(message) => {
                Self::ReauthenticationRequired(message)
            }
            AccessTokenError::Transient(message) => Self::Other(message),
        }
    }
}

impl From<String> for CalendarListError {
    fn from(message: String) -> Self {
        Self::Other(message)
    }
}

impl From<&str> for CalendarListError {
    fn from(message: &str) -> Self {
        Self::Other(message.to_string())
    }
}

impl From<CalendarListError> for String {
    fn from(error: CalendarListError) -> Self {
        error.to_string()
    }
}

impl From<CalendarListError> for crate::AppError {
    fn from(error: CalendarListError) -> Self {
        Self::Message(error.to_string())
    }
}

/// A meeting the user set up, with when they created it.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatedEvent {
    #[serde(flatten)]
    pub event: ScheduleEvent,
    /// When the user created the event (RFC 3339), as Google reports it.
    pub created: String,
}

/// Adds contact names for guests Google did not name. Google's own display
/// name wins, and an address with no name anywhere gets no entry.
pub fn fill_attendee_names(events: &mut [CreatedEvent], contact_names: &HashMap<String, String>) {
    for meeting in events {
        for email in &meeting.event.attendees {
            if let Some(name) = contact_names.get(email) {
                meeting
                    .event
                    .attendee_names
                    .entry(email.clone())
                    .or_insert_with(|| name.clone());
            }
        }
    }
}

/// A calendar backend: one connected account's calendars behind a single
/// seam, so Tauri commands, services, and MCP tools call the same
/// operations whoever owns the calendars. Implementations hold the
/// account's credential; `account_id` is the connected account's email,
/// which for Google is also its primary calendar ID.
#[async_trait]
pub trait CalendarProvider: Send + Sync {
    fn kind(&self) -> CalendarProviderKind;

    async fn list_calendar_options(
        &self,
        account_id: &str,
    ) -> Result<Vec<CalendarOption>, CalendarListError>;

    async fn fetch_schedule(
        &self,
        account_id: &str,
        calendar_ids: &[String],
        time_min: &str,
        time_max: &str,
        time_zone: &str,
    ) -> Result<Vec<ScheduleEvent>, String>;

    async fn fetch_event(
        &self,
        account_id: &str,
        calendar_id: &str,
        schedule_id: &str,
    ) -> Result<ScheduleEvent, String>;

    async fn create_event(
        &self,
        request: &CreateCalendarEventRequest,
    ) -> Result<ScheduleEvent, String>;

    async fn update_event(
        &self,
        request: &UpdateCalendarEventRequest,
    ) -> Result<ScheduleEvent, String>;

    async fn delete_event(
        &self,
        calendar_id: &str,
        schedule_id: &str,
        scope: EventDeleteScope,
    ) -> Result<Option<String>, String>;

    async fn update_response(
        &self,
        account_id: &str,
        calendar_id: &str,
        schedule_id: &str,
        response_status: &str,
    ) -> Result<ScheduleEvent, String>;

    /// `calendar_ids: None` checks the account's primary calendar.
    async fn fetch_freebusy(
        &self,
        account_id: &str,
        calendar_ids: Option<&[String]>,
        time_min: &str,
        time_max: &str,
        time_zone: &str,
        drive_time_buffer_minutes: u32,
    ) -> Result<FreeBusyResult, String>;

    async fn fetch_holiday_busy(
        &self,
        calendar_id: &str,
        time_min: &str,
        time_max: &str,
        time_zone: &str,
    ) -> Result<Vec<BusyInterval>, String>;

    async fn fetch_guest_availability(
        &self,
        emails: &[String],
        time_min: &str,
        time_max: &str,
        time_zone: &str,
    ) -> Vec<AttendeeAvailability>;

    /// `calendar_id: None` reads the account's primary calendar.
    async fn fetch_meeting_count_events(
        &self,
        account_id: &str,
        calendar_id: Option<&str>,
        time_min: &str,
        time_max: &str,
        time_zone: &str,
    ) -> Result<Vec<MeetingCountEvent>, String>;

    async fn fetch_events_created_between(
        &self,
        account_id: &str,
        calendar_ids: &[String],
        created_min: &str,
        created_max: &str,
        time_zone: &str,
    ) -> Result<Vec<CreatedEvent>, String>;

    async fn find_invitation(
        &self,
        account_id: &str,
        uid: &str,
    ) -> Result<Option<ScheduleEvent>, String>;

    async fn validate_rescheduling_event(
        &self,
        calendar_id: &str,
        event_id: &str,
    ) -> Result<(), String>;

    async fn fetch_series_recurrence(
        &self,
        calendar_id: &str,
        series_id: &str,
    ) -> Result<Vec<String>, String>;

    /// `calendar_id: None` searches the account's primary calendar.
    async fn search_event_locations(
        &self,
        account_id: &str,
        calendar_id: Option<&str>,
        query: &str,
    ) -> Result<Vec<LocationUse>, String>;
}

/// The provider for a connected account of `kind`, holding `auth`.
pub fn provider_for(
    kind: CalendarProviderKind,
    auth: OAuthCredential,
) -> Result<Arc<dyn CalendarProvider>, String> {
    match kind {
        CalendarProviderKind::Google => Ok(Arc::new(google::GoogleCalendarProvider::new(auth))),
        CalendarProviderKind::Microsoft => Err("Microsoft Calendar is not yet supported.".into()),
    }
}
