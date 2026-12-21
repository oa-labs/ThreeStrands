use percent_encoding::{utf8_percent_encode, AsciiSet, CONTROLS};

mod freebusy;
mod locations;
mod recurrence;

pub(crate) use freebusy::{
    fetch_freebusy, fetch_guest_availability, fetch_holiday_busy, is_holiday_calendar,
};
pub(crate) use locations::{rank_locations, search_event_locations};
use recurrence::{
    following_delete_plan, following_instances_time_min, original_start,
    original_start_at_or_after, recurrence_lines, recurring_master_id, series_update_patch,
    validate_rescheduling_resource, FollowingDeletePlan, OriginalStart,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::time::Duration;

use crate::{
    auth::{AccessTokenError, OAuthCredential},
    models::{
        BusyInterval, CalendarOption, CreateCalendarEventRequest, EventChangeScope,
        EventDeleteScope, ScheduleEvent, UpdateCalendarEventRequest,
    },
};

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

const CALENDAR_LIST_URL: &str = "https://www.googleapis.com/calendar/v3/users/me/calendarList";
const CALENDARS_URL: &str = "https://www.googleapis.com/calendar/v3/calendars/";
const MAX_SCHEDULE_EVENTS: usize = 250;
/// Pages read per calendar when looking for events created in a time range.
/// Google filters by last update, not creation, so a busy calendar can need
/// several pages; past this many the oldest-updated events are left out.
const MAX_CREATED_EVENT_PAGES: usize = 10;
/// The private extended property naming the email an event was added from.
/// Private properties live on this calendar's copy only: guests never see them.
const SOURCE_MESSAGE_PROPERTY: &str = "threestrandsSourceMessage";
/// The private extended property naming the task an event books time for.
const SOURCE_TASK_PROPERTY: &str = "threestrandsSourceTask";
const SOURCE_PLAN_PROPERTY: &str = "threestrandsSourcePlan";
/// The private extended property naming the email sender an event was added from.
const SOURCE_SENDER_PROPERTY: &str = "threestrandsSourceSender";
/// The private extended property naming the non-consumer sender domain.
const SOURCE_DOMAIN_PROPERTY: &str = "threestrandsSourceDomain";
/// Consumer webmail domains skipped for `threestrandsSourceDomain` so two
/// unrelated `@gmail.com` senders never match by domain.
const CONSUMER_EMAIL_DOMAINS: &[&str] = &[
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
const MAX_EXTENDED_PROPERTY_VALUE_BYTES: usize = 1024;
/// Bounds `/instances` pagination when cleaning up modified future exceptions
/// after truncating a repeating event.
const MAX_FOLLOWING_INSTANCE_PAGES: usize = 4;
/// Bounds the attendee addresses kept per event; Google may list hundreds on
/// large meetings and the client only matches them against contacts.
const MAX_EVENT_ATTENDEES: usize = 100;
// Calendar IDs are untrusted path data. Encode every reserved URI character so
// IDs containing `@`, `#`, or `/` remain exactly one path segment.
const CALENDAR_ID_ENCODE_SET: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'!')
    .add(b'"')
    .add(b'#')
    .add(b'$')
    .add(b'%')
    .add(b'&')
    .add(b'\'')
    .add(b'(')
    .add(b')')
    .add(b'*')
    .add(b'+')
    .add(b',')
    .add(b'/')
    .add(b':')
    .add(b';')
    .add(b'<')
    .add(b'=')
    .add(b'>')
    .add(b'?')
    .add(b'@')
    .add(b'[')
    .add(b'\\')
    .add(b']')
    .add(b'^')
    .add(b'`')
    .add(b'{')
    .add(b'|')
    .add(b'}');

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GoogleCalendarList {
    #[serde(default)]
    items: Vec<GoogleCalendarListEntry>,
    next_page_token: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GoogleCalendarListEntry {
    id: String,
    summary: String,
    #[serde(default)]
    primary: bool,
    #[serde(default)]
    access_role: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GoogleCreateEvent<'a> {
    summary: &'a str,
    description: &'a str,
    #[serde(skip_serializing_if = "is_empty_str")]
    location: &'a str,
    start: GoogleCreateEventTime<'a>,
    end: GoogleCreateEventTime<'a>,
    attendees: Vec<GoogleCreateAttendee<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    extended_properties: Option<GoogleCreateExtendedProperties>,
}

#[derive(Serialize)]
struct GoogleCreateExtendedProperties {
    private: HashMap<&'static str, String>,
}

fn is_empty_str(value: &&str) -> bool {
    value.is_empty()
}

/// All-day events set `date`; timed events set `dateTime`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GoogleCreateEventTime<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    date: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    date_time: Option<&'a str>,
}

impl<'a> GoogleCreateEventTime<'a> {
    fn new(value: &'a str, all_day: bool) -> Self {
        if all_day {
            Self {
                date: Some(value),
                date_time: None,
            }
        } else {
            Self {
                date: None,
                date_time: Some(value),
            }
        }
    }
}

fn create_body(request: &CreateCalendarEventRequest) -> GoogleCreateEvent<'_> {
    GoogleCreateEvent {
        summary: request.title.trim(),
        description: request.description.trim(),
        location: request.location.trim(),
        start: GoogleCreateEventTime::new(&request.start, request.all_day),
        end: GoogleCreateEventTime::new(&request.end, request.all_day),
        attendees: request
            .attendees
            .iter()
            .map(|email| GoogleCreateAttendee { email })
            .collect(),
        extended_properties: private_tags(request),
    }
}

fn is_consumer_email_domain(domain: &str) -> bool {
    CONSUMER_EMAIL_DOMAINS.contains(&domain)
}

fn is_valid_email_domain(domain: &str) -> bool {
    !domain.is_empty()
        && domain.len() <= MAX_EXTENDED_PROPERTY_VALUE_BYTES
        && !domain.chars().any(char::is_whitespace)
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !domain.contains('@')
}

fn normalize_source_sender(raw: &str) -> Option<String> {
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

fn normalize_source_domain(raw: &str) -> Option<String> {
    let normalized = raw.trim().to_ascii_lowercase();
    (is_valid_email_domain(&normalized) && !is_consumer_email_domain(&normalized))
        .then_some(normalized)
}

fn source_domain_from_sender(sender: &str) -> Option<&str> {
    let domain = sender.rsplit_once('@')?.1;
    (is_valid_email_domain(domain) && !is_consumer_email_domain(domain)).then_some(domain)
}

/// The private tags a new event carries; ids Google could not store are left off.
fn private_tags(request: &CreateCalendarEventRequest) -> Option<GoogleCreateExtendedProperties> {
    let mut private: HashMap<_, _> = [
        (
            SOURCE_MESSAGE_PROPERTY,
            request.source_message_id.as_deref(),
        ),
        (SOURCE_TASK_PROPERTY, request.source_task_id.as_deref()),
        (SOURCE_PLAN_PROPERTY, request.source_plan_key.as_deref()),
    ]
    .into_iter()
    .filter_map(|(key, id)| {
        id.map(str::trim)
            .filter(|id| !id.is_empty() && id.len() <= MAX_EXTENDED_PROPERTY_VALUE_BYTES)
            .map(|id| (key, id.to_string()))
    })
    .collect();
    if let Some(sender) = request
        .source_sender
        .as_deref()
        .and_then(normalize_source_sender)
    {
        if let Some(domain) = source_domain_from_sender(&sender) {
            private.insert(SOURCE_DOMAIN_PROPERTY, domain.to_string());
        }
        private.insert(SOURCE_SENDER_PROPERTY, sender);
    }
    (!private.is_empty()).then_some(GoogleCreateExtendedProperties { private })
}

#[derive(Serialize)]
struct GoogleCreateAttendee<'a> {
    email: &'a str,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GoogleEvents {
    #[serde(default)]
    items: Vec<GoogleEvent>,
    /// The caller's access to the listed calendar, for example `owner` or `reader`.
    #[serde(default)]
    access_role: String,
}

/// A page of an `updatedMin` listing. Items stay raw: Google always includes
/// events deleted since then, as stubs with no start or end, and one stub must
/// not fail the whole page.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GoogleUpdatedEvents {
    #[serde(default)]
    items: Vec<serde_json::Value>,
    #[serde(default)]
    access_role: String,
    #[serde(default)]
    next_page_token: Option<String>,
}

fn writable_access_role(access_role: &str) -> bool {
    matches!(access_role, "owner" | "writer")
}

/// One event as the daily meeting limit sees it. Separate from the agenda
/// model: counting needs only identity and the rules in
/// `counted_meeting_days`.
#[derive(Deserialize)]
pub(crate) struct MeetingCountEvent {
    id: Option<String>,
    #[serde(rename = "iCalUID", default)]
    ical_uid: Option<String>,
    status: Option<String>,
    transparency: Option<String>,
    #[serde(rename = "eventType", default)]
    event_type: Option<String>,
    start: Option<GoogleEventTime>,
    end: Option<GoogleEventTime>,
    #[serde(default)]
    attendees: Vec<GoogleAttendee>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MeetingCountEvents {
    #[serde(default)]
    items: Vec<MeetingCountEvent>,
    next_page_token: Option<String>,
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
    let start_text = event.start.as_ref()?.date_time.as_deref()?;
    let end_text = event.end.as_ref()?.date_time.as_deref()?;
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
pub(crate) fn count_meetings_per_day(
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
                    event
                        .start
                        .as_ref()
                        .and_then(|start| start.date_time.as_deref())
                        .unwrap_or_default()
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

/// Every page of one calendar's events in the range, for meeting counting.
/// Paging is bounded exactly as in `fetch_busy_pages`.
async fn fetch_meeting_count_pages(
    client: &reqwest::Client,
    access_token: &str,
    url: url::Url,
    time_min: &str,
    time_max: &str,
    time_zone: &str,
) -> Result<Vec<MeetingCountEvent>, String> {
    let mut page_token = None;
    let mut seen_tokens = std::collections::HashSet::new();
    let mut events = Vec::new();
    loop {
        let mut request = client.get(url.clone()).bearer_auth(access_token).query(&[
            ("timeMin", time_min), ("timeMax", time_max),
            ("timeZone", time_zone), ("singleEvents", "true"),
            ("maxResults", "2500"),
            ("fields", "nextPageToken,items(id,iCalUID,status,transparency,eventType,start,end,attendees(self,responseStatus))"),
        ]);
        if let Some(token) = &page_token {
            request = request.query(&[("pageToken", token)]);
        }
        let page: MeetingCountEvents =
            checked_json(request.send().await.map_err(|error| error.to_string())?).await?;
        events.extend(page.items);
        match page.next_page_token.filter(|token| !token.is_empty()) {
            None => return Ok(events),
            Some(token) => {
                if !seen_tokens.insert(token.clone()) {
                    return Err("Calendar repeated an event page".into());
                }
                page_token = Some(token);
            }
        }
    }
}

/// One calendar's events in the range, for the daily meeting limit.
pub(crate) async fn fetch_meeting_count_events(
    auth: OAuthCredential,
    calendar_id: &str,
    time_min: &str,
    time_max: &str,
    time_zone: &str,
) -> Result<Vec<MeetingCountEvent>, String> {
    let token = auth
        .access_token()
        .await
        .map_err(|error| error.to_string())?;
    let url = events_url(calendar_id)?.ok_or("Calendar has no ID")?;
    fetch_meeting_count_pages(
        &calendar_client()?,
        &token,
        url,
        time_min,
        time_max,
        time_zone,
    )
    .await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GoogleEvent {
    recurring_event_id: Option<String>,
    id: String,
    #[serde(rename = "iCalUID")]
    uid: Option<String>,
    summary: Option<String>,
    status: Option<String>,
    location: Option<String>,
    description: Option<String>,
    hangout_link: Option<String>,
    conference_data: Option<GoogleConferenceData>,
    start: GoogleEventTime,
    end: GoogleEventTime,
    #[serde(default)]
    attendees: Vec<GoogleAttendee>,
    organizer: Option<GoogleAttendee>,
    #[serde(default)]
    extended_properties: Option<GoogleExtendedProperties>,
    /// `default` for an ordinary event; otherwise a status such as a working location.
    #[serde(default)]
    event_type: Option<String>,
    #[serde(default)]
    working_location_properties: Option<GoogleWorkingLocation>,
    /// When the event was created (RFC 3339).
    #[serde(default)]
    created: Option<String>,
}

#[derive(Deserialize)]
struct GoogleWorkingLocation {
    /// `homeOffice`, `officeLocation`, or `customLocation`.
    #[serde(rename = "type")]
    kind: Option<String>,
}

/// The kind of place a working location is, in the app's own terms.
fn working_location_type(location: Option<GoogleWorkingLocation>) -> Option<String> {
    match location?.kind.as_deref()? {
        "homeOffice" => Some("home".into()),
        "officeLocation" => Some("office".into()),
        "customLocation" => Some("custom".into()),
        _ => None,
    }
}

#[derive(Deserialize)]
struct GoogleExtendedProperties {
    #[serde(default)]
    private: HashMap<String, String>,
}

#[derive(Deserialize)]
struct GoogleAttendee {
    email: Option<String>,
    #[serde(rename = "displayName")]
    display_name: Option<String>,
    #[serde(rename = "responseStatus")]
    response_status: Option<String>,
    #[serde(rename = "self", default)]
    is_self: bool,
    #[serde(default)]
    resource: bool,
}

fn self_response(attendees: &[GoogleAttendee], account_id: &str) -> (Option<String>, bool) {
    // `self` identifies this calendar's copy; a shared calendar's owner can
    // differ from the connected user whose RSVP the app is showing.
    let Some(attendee) = attendees.iter().find(|attendee| {
        attendee.is_self
            && attendee
                .email
                .as_deref()
                .is_some_and(|email| email.eq_ignore_ascii_case(account_id))
    }) else {
        return (None, false);
    };
    (
        known_response(attendee).map(str::to_string),
        attendee.email.is_some(),
    )
}

fn known_response(attendee: &GoogleAttendee) -> Option<&str> {
    attendee.response_status.as_deref().filter(|status| {
        matches!(
            *status,
            "accepted" | "declined" | "tentative" | "needsAction"
        )
    })
}

/// The RSVP each of `people` gave. Google's organizer object carries no
/// response, so the organizer's comes from their attendee entry when listed.
fn attendee_responses(attendees: &[GoogleAttendee], people: &[String]) -> BTreeMap<String, String> {
    attendees
        .iter()
        .filter_map(|attendee| {
            let email = attendee.email.as_deref()?.trim().to_ascii_lowercase();
            let status = known_response(attendee)?;
            people.contains(&email).then(|| (email, status.to_string()))
        })
        .collect()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ResponsePatch<'a> {
    attendees_omitted: bool,
    attendees: Vec<ResponseAttendee<'a>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ResponseAttendee<'a> {
    email: &'a str,
    response_status: &'a str,
}

/// The organizer's lowercased address, kept even when the organizer is the
/// calendar owner (unlike `event_people`, which leaves the owner out of the
/// other people on the event). None when Google omits the organizer or the
/// address has no `@`.
fn organizer_address(organizer: Option<&GoogleAttendee>) -> Option<String> {
    let email = organizer?.email.as_deref()?.trim().to_ascii_lowercase();
    email.contains('@').then_some(email)
}

/// The lowercased addresses of the other people on an event: the organizer
/// and attendees, excluding the calendar owner and rooms or other resources.
fn event_people(organizer: Option<&GoogleAttendee>, attendees: &[GoogleAttendee]) -> Vec<String> {
    let mut people: Vec<String> = Vec::new();
    for person in organizer.into_iter().chain(attendees) {
        if person.is_self || person.resource {
            continue;
        }
        let Some(email) = person
            .email
            .as_deref()
            .map(|email| email.trim().to_ascii_lowercase())
        else {
            continue;
        };
        if email.contains('@') && !people.contains(&email) {
            people.push(email);
            if people.len() == MAX_EVENT_ATTENDEES {
                break;
            }
        }
    }
    people
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GoogleConferenceData {
    #[serde(default)]
    entry_points: Vec<GoogleConferenceEntryPoint>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GoogleConferenceEntryPoint {
    entry_point_type: Option<String>,
    uri: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GoogleEventTime {
    date: Option<String>,
    date_time: Option<String>,
}

fn calendar_client() -> Result<reqwest::Client, String> {
    crate::http_client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(45))
        .build()
        .map_err(|error| error.to_string())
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
    pub(crate) fn needs_reconnect(&self) -> bool {
        matches!(self, Self::ReauthenticationRequired(_))
    }

    pub(crate) fn message(&self) -> &str {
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

pub async fn list_calendar_options(
    auth: OAuthCredential,
    account_id: &str,
) -> Result<Vec<CalendarOption>, CalendarListError> {
    let access_token = auth.access_token().await.map_err(CalendarListError::from)?;
    let entries =
        fetch_calendar_list_pages(&calendar_client()?, &access_token, CALENDAR_LIST_URL).await?;
    Ok(calendar_options(entries, account_id))
}

async fn fetch_calendar_list_pages(
    client: &reqwest::Client,
    token: &str,
    url: &str,
) -> Result<Vec<GoogleCalendarListEntry>, String> {
    let max_results = MAX_SCHEDULE_EVENTS.to_string();
    let mut entries = Vec::new();
    let mut page_token = None;
    let mut seen = std::collections::HashSet::new();
    loop {
        // App visibility is independent of Google's hidden-calendar flag.
        // In particular, a hidden holiday subscription is still available.
        let mut request = client.get(url).bearer_auth(token).query(&[
            ("showHidden", "true"),
            ("minAccessRole", "reader"),
            ("maxResults", max_results.as_str()),
        ]);
        if let Some(token) = &page_token {
            request = request.query(&[("pageToken", token)]);
        }
        let page: GoogleCalendarList =
            checked_json(request.send().await.map_err(|error| error.to_string())?).await?;
        entries.extend(page.items);
        match page.next_page_token.filter(|token| !token.is_empty()) {
            None => return Ok(entries),
            Some(token) => {
                if !seen.insert(token.clone()) {
                    return Err("Calendar list repeated a page".into());
                }
                page_token = Some(token);
            }
        }
    }
}

fn calendar_options(
    entries: Vec<GoogleCalendarListEntry>,
    account_id: &str,
) -> Vec<CalendarOption> {
    entries
        .into_iter()
        .map(|entry| CalendarOption {
            id: entry.id,
            account_id: account_id.to_string(),
            name: entry.summary,
            primary: entry.primary,
            selected: false,
            availability_selected: entry.primary,
            writable: writable_access_role(&entry.access_role),
        })
        .collect()
}

pub async fn create_event(
    auth: OAuthCredential,
    request: &CreateCalendarEventRequest,
) -> Result<ScheduleEvent, String> {
    let url = events_url(&request.calendar_id)?
        .ok_or_else(|| "Choose a calendar for the event".to_string())?;
    let token = auth
        .access_token()
        .await
        .map_err(|error| error.to_string())?;
    let response = calendar_client()?
        .post(url)
        .bearer_auth(&token)
        .query(&[("sendUpdates", "all")])
        .json(&create_body(request))
        .send()
        .await
        .map_err(|error| error.to_string())?;
    if response.status() == reqwest::StatusCode::FORBIDDEN {
        return Err("Calendar write access was denied. Reconnect this calendar account in Settings to grant event access.".into());
    }
    let event: GoogleEvent = checked_json(response).await?;
    normalize_events(vec![event], &request.account_id, &request.calendar_id, true)
        .into_iter().next()
        .ok_or_else(|| "Google created an event but did not return its details. Refresh the calendar before trying again.".to_string())
}

pub async fn fetch_schedule(
    auth: OAuthCredential,
    account_id: &str,
    calendar_ids: &[String],
    time_min: &str,
    time_max: &str,
    time_zone: &str,
) -> Result<Vec<ScheduleEvent>, String> {
    let access_token = auth
        .access_token()
        .await
        .map_err(|error| error.to_string())?;
    let max_results = MAX_SCHEDULE_EVENTS.to_string();
    let client = calendar_client()?;
    let mut schedule = Vec::new();
    for calendar_id in calendar_ids {
        let Some(events_url) = events_url(calendar_id)? else {
            continue;
        };
        let response = client
            .get(events_url)
            .bearer_auth(&access_token)
            .query(&[
                ("timeMin", time_min),
                ("timeMax", time_max),
                ("timeZone", time_zone),
                ("singleEvents", "true"),
                ("orderBy", "startTime"),
                ("maxResults", max_results.as_str()),
            ])
            .send()
            .await
            .map_err(|error| error.to_string())?;
        let events: GoogleEvents = checked_json(response).await?;
        let writable = writable_access_role(&events.access_role);
        schedule.extend(normalize_events(
            events.items,
            account_id,
            calendar_id,
            writable,
        ));
    }
    schedule.sort_by(|left, right| left.start.cmp(&right.start));
    Ok(schedule)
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

/// The names Google gives `people`, keyed by lowercased address.
fn attendee_names(
    organizer: Option<&GoogleAttendee>,
    attendees: &[GoogleAttendee],
    people: &[String],
) -> BTreeMap<String, String> {
    let mut names = BTreeMap::new();
    for person in organizer.into_iter().chain(attendees) {
        let (Some(email), Some(name)) = (person.email.as_deref(), person.display_name.as_deref())
        else {
            continue;
        };
        let (email, name) = (email.trim().to_ascii_lowercase(), name.trim());
        if !name.is_empty() && people.contains(&email) {
            names.entry(email).or_insert_with(|| name.to_string());
        }
    }
    names
}

/// Events on one calendar that the user organized with at least one other
/// person, created in `[created_min, created_max)`, wherever the event itself
/// falls. ThreeStrands' own time blocks, cancelled events, and Google's
/// non-meeting entries (working locations, out of office, focus time) are
/// left out; events booked from an email count. A recurring series counts
/// once, as its master; its modified instances are skipped.
fn created_meetings(
    events: Vec<GoogleEvent>,
    account_id: &str,
    calendar_id: &str,
    writable: bool,
    created_min: &str,
    created_max: &str,
) -> Vec<CreatedEvent> {
    let parse = |value: &str| chrono::DateTime::parse_from_rfc3339(value).ok();
    let (Some(min), Some(max)) = (parse(created_min), parse(created_max)) else {
        return Vec::new();
    };
    let kept: Vec<(GoogleEvent, String)> = events
        .into_iter()
        .filter_map(|event| {
            let created = event.created.clone()?;
            let at = parse(&created)?;
            let ours = |key: &str| private_tag(event.extended_properties.as_ref(), key).is_some();
            let organizer_is_self = event.organizer.as_ref().is_some_and(|o| o.is_self);
            let has_guest = event.attendees.iter().any(|attendee| {
                !attendee.is_self
                    && !attendee.resource
                    && attendee
                        .email
                        .as_deref()
                        .is_some_and(|email| email.contains('@'))
            });
            let ordinary = event
                .event_type
                .as_deref()
                .is_none_or(|kind| kind.is_empty() || kind == "default");
            (at >= min
                && at < max
                && organizer_is_self
                && has_guest
                && ordinary
                && event.recurring_event_id.is_none()
                && event.status.as_deref() != Some("cancelled")
                && !ours(SOURCE_TASK_PROPERTY)
                && !ours(SOURCE_PLAN_PROPERTY))
            .then_some((event, created))
        })
        .collect();
    // Normalize one event at a time: a dropped event must not shift the
    // created times of the ones after it.
    kept.into_iter()
        .filter_map(|(event, created)| {
            let event = normalize_events(vec![event], account_id, calendar_id, writable)
                .into_iter()
                .next()?;
            Some(CreatedEvent { event, created })
        })
        .collect()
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

/// Reads every page of events on a calendar updated since `created_min`.
/// Google cannot filter by creation time; `updatedMin` is the closest bound,
/// since an event is never updated before it is created.
async fn fetch_updated_pages(
    client: &reqwest::Client,
    token: &str,
    url: url::Url,
    created_min: &str,
    time_zone: &str,
) -> Result<(Vec<GoogleEvent>, bool), String> {
    let max_results = MAX_SCHEDULE_EVENTS.to_string();
    let mut page_token: Option<String> = None;
    let mut seen = std::collections::HashSet::new();
    let mut events = Vec::new();
    let mut writable = false;
    for _ in 0..MAX_CREATED_EVENT_PAGES {
        // No orderBy: Google rejects `startTime` ordering without singleEvents.
        let mut request = client.get(url.clone()).bearer_auth(token).query(&[
            ("updatedMin", created_min),
            ("timeZone", time_zone),
            ("singleEvents", "false"),
            ("showDeleted", "false"),
            ("maxResults", max_results.as_str()),
        ]);
        if let Some(token) = &page_token {
            request = request.query(&[("pageToken", token)]);
        }
        let page: GoogleUpdatedEvents =
            checked_json(request.send().await.map_err(|error| error.to_string())?).await?;
        writable = writable_access_role(&page.access_role);
        // Stubs for deleted or cancelled events have no start; skip them.
        events.extend(
            page.items
                .into_iter()
                .filter_map(|item| serde_json::from_value::<GoogleEvent>(item).ok()),
        );
        match page.next_page_token.filter(|token| !token.is_empty()) {
            None => break,
            Some(token) => {
                if !seen.insert(token.clone()) {
                    return Err("Calendar repeated an event page".into());
                }
                page_token = Some(token);
            }
        }
    }
    Ok((events, writable))
}

/// Meetings the user set up in `[created_min, created_max)` on these
/// calendars, newest first. See `created_meetings` for what counts.
pub async fn fetch_events_created_between(
    auth: OAuthCredential,
    account_id: &str,
    calendar_ids: &[String],
    created_min: &str,
    created_max: &str,
    time_zone: &str,
) -> Result<Vec<CreatedEvent>, String> {
    let access_token = auth
        .access_token()
        .await
        .map_err(|error| error.to_string())?;
    let client = calendar_client()?;
    let mut meetings = Vec::new();
    for calendar_id in calendar_ids {
        let Some(url) = events_url(calendar_id)? else {
            continue;
        };
        let (events, writable) =
            fetch_updated_pages(&client, &access_token, url, created_min, time_zone).await?;
        meetings.extend(created_meetings(
            events,
            account_id,
            calendar_id,
            writable,
            created_min,
            created_max,
        ));
    }
    meetings.sort_by(|left, right| right.created.cmp(&left.created));
    Ok(meetings)
}

/// Looks an invitation up by its iCalendar UID on an account's primary
/// calendar, where Google files the invitations it receives. Google's primary
/// calendar ID is the account address, which keeps the result's ID in the
/// same form the schedule uses.
pub async fn find_invitation(
    auth: OAuthCredential,
    account_id: &str,
    uid: &str,
) -> Result<Option<ScheduleEvent>, String> {
    let Some(url) = events_url(account_id)? else {
        return Ok(None);
    };
    let access_token = auth
        .access_token()
        .await
        .map_err(|error| error.to_string())?;
    fetch_invitation(&calendar_client()?, &access_token, url, account_id, uid).await
}

async fn fetch_invitation(
    client: &reqwest::Client,
    access_token: &str,
    url: url::Url,
    account_id: &str,
    uid: &str,
) -> Result<Option<ScheduleEvent>, String> {
    let response = client
        .get(url)
        .bearer_auth(access_token)
        // Google can hide pending invitations until the attendee responds.
        .query(&[
            ("iCalUID", uid),
            ("maxResults", "1"),
            ("showHiddenInvitations", "true"),
        ])
        .send()
        .await
        .map_err(|error| error.to_string())?;
    Ok(invitation_from(checked_json(response).await?, account_id))
}

fn invitation_from(events: GoogleEvents, account_id: &str) -> Option<ScheduleEvent> {
    let writable = writable_access_role(&events.access_role);
    normalize_events(events.items, account_id, account_id, writable)
        .into_iter()
        .next()
}

/// Scheduling changes one concrete event, never an entire recurrence master.
pub async fn validate_rescheduling_event(
    auth: OAuthCredential,
    calendar_id: &str,
    event_id: &str,
) -> Result<(), String> {
    let token = auth
        .access_token()
        .await
        .map_err(|error| error.to_string())?;
    let url = event_url(calendar_id, google_event_id(calendar_id, event_id)?)?;
    let event = owned_event(&calendar_client()?, &token, &url).await?;
    validate_rescheduling_resource(&event)
}

/// Reads a series master's recurrence lines so the editor can summarize the
/// rule. Read-only, so unlike `owned_event` this does not require the
/// calendar to organize the series; it reuses the same token, event URL,
/// and schedule-ID helpers to load the master.
pub async fn fetch_series_recurrence(
    auth: OAuthCredential,
    calendar_id: &str,
    series_id: &str,
) -> Result<Vec<String>, String> {
    let token = auth
        .access_token()
        .await
        .map_err(|error| error.to_string())?;
    let url = event_url(calendar_id, google_event_id(calendar_id, series_id)?)?;
    let event: serde_json::Value = checked_json(
        calendar_client()?
            .get(url)
            .bearer_auth(&token)
            .send()
            .await
            .map_err(|error| error.to_string())?,
    )
    .await?;
    recurrence_lines(&event)
}

fn events_url(calendar_id: &str) -> Result<Option<url::Url>, String> {
    let calendar_id = calendar_id.trim();
    if calendar_id.is_empty() {
        return Ok(None);
    }
    let encoded_id = utf8_percent_encode(calendar_id, CALENDAR_ID_ENCODE_SET);
    url::Url::parse(&format!("{CALENDARS_URL}{encoded_id}/events"))
        .map(Some)
        .map_err(|error| error.to_string())
}

fn event_url(calendar_id: &str, event_id: &str) -> Result<url::Url, String> {
    let base =
        events_url(calendar_id)?.ok_or_else(|| "Choose a calendar for the event".to_string())?;
    event_url_at(&base, event_id)
}

/// The URL of one event under a calendar's events collection URL.
fn event_url_at(base: &url::Url, event_id: &str) -> Result<url::Url, String> {
    if event_id.trim().is_empty() {
        return Err("Choose an event to respond to".into());
    }
    let mut url = base.clone();
    url.path_segments_mut()
        .map_err(|_| "Invalid calendar event URL".to_string())?
        .push(event_id);
    Ok(url)
}

pub async fn update_response(
    auth: OAuthCredential,
    account_id: &str,
    calendar_id: &str,
    schedule_id: &str,
    response_status: &str,
) -> Result<ScheduleEvent, String> {
    if !matches!(response_status, "accepted" | "declined" | "tentative") {
        return Err("Choose Yes, No, or Maybe".into());
    }
    let url = event_url(calendar_id, google_event_id(calendar_id, schedule_id)?)?;
    let token = auth
        .access_token()
        .await
        .map_err(|error| error.to_string())?;
    let client = calendar_client()?;
    let current: GoogleEvent = checked_json(
        client
            .get(url.clone())
            .bearer_auth(&token)
            .send()
            .await
            .map_err(|error| error.to_string())?,
    )
    .await?;
    let email = current
        .attendees
        .iter()
        .find(|attendee| {
            attendee.is_self
                && attendee
                    .email
                    .as_deref()
                    .is_some_and(|email| email.eq_ignore_ascii_case(account_id))
        })
        .and_then(|attendee| attendee.email.as_deref())
        .ok_or_else(|| "This event has no RSVP for your calendar".to_string())?;
    let response = client
        .patch(url)
        .bearer_auth(&token)
        .json(&ResponsePatch {
            attendees_omitted: true,
            attendees: vec![ResponseAttendee {
                email,
                response_status,
            }],
        })
        .send()
        .await
        .map_err(|error| error.to_string())?;
    if response.status() == reqwest::StatusCode::FORBIDDEN {
        return Err("Calendar write access was denied. Reconnect this calendar account in Settings to grant event access.".into());
    }
    let event: GoogleEvent = checked_json(response).await?;
    // Google only accepts the patch on a calendar this account can write to.
    let mut updated = normalize_events(vec![event], account_id, calendar_id, true)
        .into_iter()
        .next()
        .ok_or_else(|| {
            "Google changed the response but did not return event details. Refresh the calendar."
                .to_string()
        })?;
    updated.response_status = Some(response_status.to_string());
    updated.can_respond = true;
    // The patch omits attendees, so the reply may too; an RSVP leaves the
    // other guests unchanged, so keep them from the event read above.
    updated.attendees = event_people(current.organizer.as_ref(), &current.attendees);
    updated.attendee_responses = attendee_responses(&current.attendees, &updated.attendees);
    updated.attendee_names = attendee_names(
        current.organizer.as_ref(),
        &current.attendees,
        &updated.attendees,
    );
    if updated.organizer.is_none() {
        updated.organizer = organizer_address(current.organizer.as_ref());
    }
    Ok(updated)
}

/// Schedule IDs are `{calendar_id}:{google_event_id}` so events stay unique
/// across calendars; recover the Google ID and refuse IDs from another calendar.
fn google_event_id<'a>(calendar_id: &str, schedule_id: &'a str) -> Result<&'a str, String> {
    schedule_id
        .strip_prefix(&format!("{calendar_id}:"))
        .filter(|id| !id.is_empty())
        .ok_or_else(|| "Event does not belong to this calendar".to_string())
}

/// Loads an event and refuses to continue unless this calendar organizes it,
/// so invitations on a writable calendar are never edited or deleted for
/// everyone else.
async fn owned_event(
    client: &reqwest::Client,
    token: &str,
    url: &url::Url,
) -> Result<serde_json::Value, String> {
    let current: serde_json::Value = checked_json(
        client
            .get(url.clone())
            .bearer_auth(token)
            .send()
            .await
            .map_err(|error| error.to_string())?,
    )
    .await?;
    if !organized_by_self(&current) {
        return Err("Only events you organize can be changed".into());
    }
    Ok(current)
}

fn organized_by_self(event: &serde_json::Value) -> bool {
    event
        .pointer("/organizer/self")
        .and_then(serde_json::Value::as_bool)
        == Some(true)
}

/// Keeps the existing attendee records (and their RSVPs) for people who stay
/// invited, always keeps the calendar owner and booked rooms, and invites new
/// addresses.
fn merged_attendees(current: &[serde_json::Value], requested: &[String]) -> Vec<serde_json::Value> {
    let requested: Vec<String> = requested
        .iter()
        .map(|email| email.trim().to_ascii_lowercase())
        .collect();
    let email_of = |attendee: &serde_json::Value| {
        attendee
            .get("email")
            .and_then(serde_json::Value::as_str)
            .map(str::to_ascii_lowercase)
    };
    let flag = |attendee: &serde_json::Value, name: &str| {
        attendee.get(name).and_then(serde_json::Value::as_bool) == Some(true)
    };
    let mut merged: Vec<serde_json::Value> = current
        .iter()
        .filter(|attendee| {
            flag(attendee, "self")
                || flag(attendee, "resource")
                || email_of(attendee).is_some_and(|email| requested.contains(&email))
        })
        .cloned()
        .collect();
    for email in requested {
        if !merged
            .iter()
            .any(|attendee| email_of(attendee).as_deref() == Some(email.as_str()))
        {
            merged.push(serde_json::json!({ "email": email }));
        }
    }
    merged
}

/// Google keeps `date` and `dateTime` side by side, so clear the other one
/// when an event moves between all-day and timed.
fn event_time_patch(value: &str, all_day: bool) -> serde_json::Value {
    if all_day {
        serde_json::json!({ "date": value, "dateTime": null })
    } else {
        serde_json::json!({ "dateTime": value, "date": null })
    }
}

fn update_patch(
    request: &UpdateCalendarEventRequest,
    current: &serde_json::Value,
) -> serde_json::Value {
    let current_attendees = current
        .get("attendees")
        .and_then(serde_json::Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    serde_json::json!({
        "summary": request.title.trim(),
        "description": request.description.trim(),
        "location": request.location.trim(),
        "start": event_time_patch(&request.start, request.all_day),
        "end": event_time_patch(&request.end, request.all_day),
        "attendees": merged_attendees(current_attendees, &request.attendees),
    })
}

/// Reads one event, so the MCP update flow can snapshot it before an
/// approval and re-check it at decision time. `writable` is true because
/// the caller checks writability separately through the calendar list.
pub async fn fetch_event(
    auth: OAuthCredential,
    account_id: &str,
    calendar_id: &str,
    schedule_id: &str,
) -> Result<ScheduleEvent, String> {
    let url = event_url(calendar_id, google_event_id(calendar_id, schedule_id)?)?;
    let token = auth
        .access_token()
        .await
        .map_err(|error| error.to_string())?;
    let event: GoogleEvent = checked_json(
        calendar_client()?
            .get(url)
            .bearer_auth(&token)
            .send()
            .await
            .map_err(|error| error.to_string())?,
    )
    .await?;
    normalize_events(vec![event], account_id, calendar_id, true)
        .into_iter()
        .next()
        .ok_or_else(|| "Google returned an event without a start or end.".to_string())
}

pub async fn update_event(
    auth: OAuthCredential,
    request: &UpdateCalendarEventRequest,
) -> Result<ScheduleEvent, String> {
    let token = auth
        .access_token()
        .await
        .map_err(|error| error.to_string())?;
    let client = calendar_client()?;
    let base = events_url(&request.calendar_id)?
        .ok_or_else(|| "Choose a calendar for the event".to_string())?;
    let url = event_url_at(
        &base,
        google_event_id(&request.calendar_id, &request.event_id)?,
    )?;
    update_event_at(&client, &token, &base, &url, request).await
}

async fn update_event_at(
    client: &reqwest::Client,
    token: &str,
    base: &url::Url,
    instance_url: &url::Url,
    request: &UpdateCalendarEventRequest,
) -> Result<ScheduleEvent, String> {
    if request.scope == EventChangeScope::Instance {
        let current = owned_event(client, token, instance_url).await?;
        return patch_event(
            client,
            token,
            instance_url,
            update_patch(request, &current),
            &request.account_id,
            &request.calendar_id,
        )
        .await;
    }
    // Series scope edits the master every occurrence expands from, so the
    // instance only supplies which series and which occurrence was edited.
    let instance = owned_event(client, token, instance_url).await?;
    let master_id = recurring_master_id(&instance)?;
    original_start(&instance)?;
    let master_url = event_url_at(base, &master_id)?;
    let master = owned_event(client, token, &master_url).await?;
    let patch = series_update_patch(request, &instance, &master)?;
    patch_event(
        client,
        token,
        &master_url,
        patch,
        &request.account_id,
        &request.calendar_id,
    )
    .await
}

async fn patch_event(
    client: &reqwest::Client,
    token: &str,
    url: &url::Url,
    patch: serde_json::Value,
    account_id: &str,
    calendar_id: &str,
) -> Result<ScheduleEvent, String> {
    let response = client
        .patch(url.clone())
        .bearer_auth(token)
        .query(&[("sendUpdates", "all")])
        .json(&patch)
        .send()
        .await
        .map_err(|error| error.to_string())?;
    if response.status() == reqwest::StatusCode::FORBIDDEN {
        return Err("Calendar write access was denied. Reconnect this calendar account in Settings to grant event access.".into());
    }
    let event: GoogleEvent = checked_json(response).await?;
    normalize_events(vec![event], account_id, calendar_id, true)
        .into_iter()
        .next()
        .ok_or_else(|| {
            "Google saved the event but did not return its details. Refresh the calendar."
                .to_string()
        })
}

fn event_instances_url(master_url: &url::Url) -> Result<url::Url, String> {
    let mut url = master_url.clone();
    url.path_segments_mut()
        .map_err(|_| "Invalid calendar event URL".to_string())?
        .push("instances");
    Ok(url)
}

async fn patch_master_recurrence(
    client: &reqwest::Client,
    token: &str,
    url: &url::Url,
    recurrence: Vec<String>,
) -> Result<(), String> {
    let response = client
        .patch(url.clone())
        .bearer_auth(token)
        .query(&[("sendUpdates", "all")])
        .json(&serde_json::json!({ "recurrence": recurrence }))
        .send()
        .await
        .map_err(|error| error.to_string())?;
    let status = response.status();
    if status.is_success() {
        return Ok(());
    }
    if status == reqwest::StatusCode::FORBIDDEN {
        return Err("Calendar write access was denied. Reconnect this calendar account in Settings to grant event access.".into());
    }
    let body = response.text().await.unwrap_or_default();
    eprintln!("Google Calendar request failed with {status}: {body}");
    Err(format!("Google Calendar request failed ({status})."))
}

async fn delete_remaining_following_instances(
    client: &reqwest::Client,
    token: &str,
    base: &url::Url,
    master_url: &url::Url,
    time_min: &str,
    cutoff: &OriginalStart,
) -> Result<(), String> {
    let instances_url = event_instances_url(master_url)?;
    let mut page_token: Option<String> = None;
    for _ in 0..MAX_FOLLOWING_INSTANCE_PAGES {
        let mut request = client
            .get(instances_url.clone())
            .bearer_auth(token)
            .query(&[("timeMin", time_min), ("maxResults", "250")]);
        if let Some(ref token_value) = page_token {
            request = request.query(&[("pageToken", token_value.as_str())]);
        }
        let page: serde_json::Value =
            checked_json(request.send().await.map_err(|error| error.to_string())?).await?;
        let items = page
            .get("items")
            .and_then(serde_json::Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default();
        for item in items {
            if item.get("status").and_then(serde_json::Value::as_str) == Some("cancelled") {
                continue;
            }
            if !original_start_at_or_after(item, cutoff) {
                continue;
            }
            if !organized_by_self(item) {
                continue;
            }
            let Some(id) = item
                .get("id")
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|id| !id.is_empty())
            else {
                continue;
            };
            let instance_url = event_url_at(base, id)?;
            delete_at(client, token, &instance_url).await?;
        }
        page_token = page
            .get("nextPageToken")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|token| !token.is_empty())
            .map(str::to_string);
        if page_token.is_none() {
            break;
        }
    }
    Ok(())
}

/// Deletes one occurrence, this occurrence and every following one, or the
/// whole series when `scope` is [`EventDeleteScope::Series`]. A following or
/// series delete returns the master's schedule ID (`{calendar_id}:{master_id}`)
/// so callers can drop every cached row of the series; an instance delete
/// returns `None`.
pub async fn delete_event(
    auth: OAuthCredential,
    calendar_id: &str,
    schedule_id: &str,
    scope: EventDeleteScope,
) -> Result<Option<String>, String> {
    let token = auth
        .access_token()
        .await
        .map_err(|error| error.to_string())?;
    let client = calendar_client()?;
    let base =
        events_url(calendar_id)?.ok_or_else(|| "Choose a calendar for the event".to_string())?;
    let url = event_url_at(&base, google_event_id(calendar_id, schedule_id)?)?;
    let master_id = delete_event_at(&client, &token, &base, &url, scope).await?;
    Ok(master_id.map(|master_id| format!("{calendar_id}:{master_id}")))
}

async fn delete_event_at(
    client: &reqwest::Client,
    token: &str,
    base: &url::Url,
    instance_url: &url::Url,
    scope: EventDeleteScope,
) -> Result<Option<String>, String> {
    match scope {
        EventDeleteScope::Instance => {
            owned_event(client, token, instance_url).await?;
            delete_at(client, token, instance_url).await?;
            Ok(None)
        }
        EventDeleteScope::Series => {
            let instance = owned_event(client, token, instance_url).await?;
            let master_id = recurring_master_id(&instance)?;
            let master_url = event_url_at(base, &master_id)?;
            owned_event(client, token, &master_url).await?;
            delete_at(client, token, &master_url).await?;
            Ok(Some(master_id))
        }
        EventDeleteScope::Following => {
            let instance = owned_event(client, token, instance_url).await?;
            let master_id = recurring_master_id(&instance)?;
            let cutoff = original_start(&instance)?;
            let master_url = event_url_at(base, &master_id)?;
            let master = owned_event(client, token, &master_url).await?;
            match following_delete_plan(&instance, &master)? {
                FollowingDeletePlan::DeleteMaster => {
                    delete_at(client, token, &master_url).await?;
                }
                FollowingDeletePlan::TruncateMaster(recurrence) => {
                    patch_master_recurrence(client, token, &master_url, recurrence).await?;
                    let time_min = following_instances_time_min(&instance, &cutoff);
                    delete_remaining_following_instances(
                        client,
                        token,
                        base,
                        &master_url,
                        &time_min,
                        &cutoff,
                    )
                    .await?;
                }
            }
            Ok(Some(master_id))
        }
    }
}

async fn delete_at(client: &reqwest::Client, token: &str, url: &url::Url) -> Result<(), String> {
    let response = client
        .delete(url.clone())
        .bearer_auth(token)
        .query(&[("sendUpdates", "all")])
        .send()
        .await
        .map_err(|error| error.to_string())?;
    let status = response.status();
    // Gone means another device already deleted it, which is the outcome asked for.
    if status.is_success() || status == reqwest::StatusCode::GONE {
        return Ok(());
    }
    if status == reqwest::StatusCode::FORBIDDEN {
        return Err("Calendar write access was denied. Reconnect this calendar account in Settings to grant event access.".into());
    }
    let body = response.text().await.unwrap_or_default();
    eprintln!("Google Calendar request failed with {status}: {body}");
    Err(format!("Google Calendar request failed ({status})."))
}

async fn checked_json<T: serde::de::DeserializeOwned>(
    response: reqwest::Response,
) -> Result<T, String> {
    if response.status().is_success() {
        return response.json().await.map_err(|error| error.to_string());
    }
    let status = response.status();
    let body = response.text().await.unwrap_or_default();
    eprintln!("Google Calendar request failed with {status}: {body}");
    Err(format!("Google Calendar request failed ({status})."))
}

/// A non-blank private tag; shared properties are visible to every guest and never count.
fn private_tag(properties: Option<&GoogleExtendedProperties>, key: &str) -> Option<String> {
    properties
        .and_then(|properties| properties.private.get(key))
        .filter(|id| !id.trim().is_empty())
        .cloned()
}

/// `writable` is whether this account can write to the calendar; only events
/// it also organizes become editable.
fn normalize_events(
    events: Vec<GoogleEvent>,
    account_id: &str,
    calendar_id: &str,
    writable: bool,
) -> Vec<ScheduleEvent> {
    events
        .into_iter()
        .filter(|event| event.status.as_deref() != Some("cancelled"))
        .filter_map(|event| {
            let all_day = event.start.date_time.is_none();
            let start = event.start.date_time.or(event.start.date)?;
            let end = event.end.date_time.or(event.end.date)?;
            let (response_status, can_respond) = self_response(&event.attendees, account_id);
            let organized_by_self = event
                .organizer
                .as_ref()
                .is_some_and(|organizer| organizer.is_self);
            let attendees = event_people(event.organizer.as_ref(), &event.attendees);
            let attendee_responses = attendee_responses(&event.attendees, &attendees);
            let attendee_names =
                attendee_names(event.organizer.as_ref(), &event.attendees, &attendees);
            Some(ScheduleEvent {
                series_id: event
                    .recurring_event_id
                    .map(|id| format!("{calendar_id}:{id}")),
                id: format!("{calendar_id}:{}", event.id),
                uid: event.uid,
                account_id: account_id.to_string(),
                calendar_id: calendar_id.to_string(),
                title: event
                    .summary
                    .filter(|title| !title.trim().is_empty())
                    .unwrap_or_else(|| "Untitled event".to_string()),
                start,
                end,
                all_day,
                location: event.location.filter(|value| !value.trim().is_empty()),
                description: event.description.filter(|value| !value.trim().is_empty()),
                attendees,
                attendee_responses,
                attendee_names,
                organizer: organizer_address(event.organizer.as_ref()),
                response_status,
                can_respond,
                can_edit: writable && organized_by_self,
                source_message_id: private_tag(
                    event.extended_properties.as_ref(),
                    SOURCE_MESSAGE_PROPERTY,
                ),
                source_task_id: private_tag(
                    event.extended_properties.as_ref(),
                    SOURCE_TASK_PROPERTY,
                ),
                source_plan_key: private_tag(
                    event.extended_properties.as_ref(),
                    SOURCE_PLAN_PROPERTY,
                ),
                source_sender: private_tag(
                    event.extended_properties.as_ref(),
                    SOURCE_SENDER_PROPERTY,
                )
                .as_deref()
                .and_then(normalize_source_sender),
                source_domain: {
                    let stored =
                        private_tag(event.extended_properties.as_ref(), SOURCE_DOMAIN_PROPERTY)
                            .as_deref()
                            .and_then(normalize_source_domain);
                    stored.or_else(|| {
                        private_tag(event.extended_properties.as_ref(), SOURCE_SENDER_PROPERTY)
                            .as_deref()
                            .and_then(normalize_source_sender)
                            .as_deref()
                            .and_then(source_domain_from_sender)
                            .map(str::to_string)
                    })
                },
                event_type: event
                    .event_type
                    .filter(|kind| !kind.is_empty() && kind != "default"),
                working_location_type: working_location_type(event.working_location_properties),
                conference_url: event.hangout_link.or_else(|| {
                    event.conference_data.and_then(|conference| {
                        conference.entry_points.into_iter().find_map(|entry| {
                            (entry.entry_point_type.as_deref() == Some("video"))
                                .then_some(entry.uri)
                                .flatten()
                        })
                    })
                }),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests;
