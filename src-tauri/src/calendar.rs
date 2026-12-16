use calcard::icalendar::{
    timezone::TzResolver, ICalendar, ICalendarComponent, ICalendarComponentType, ICalendarEntry,
    ICalendarParameterName, ICalendarParameterValue, ICalendarProperty, ICalendarValue,
};
use percent_encoding::{utf8_percent_encode, AsciiSet, CONTROLS};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::time::Duration;

use crate::{
    auth::OAuthCredential,
    models::{
        BusyInterval, CalendarOption, CreateCalendarEventRequest, EventChangeScope, ScheduleEvent,
        UpdateCalendarEventRequest,
    },
};

const MAX_EVENTS: usize = 20;
pub(crate) const MAX_CALENDAR_BYTES: usize = 2 * 1024 * 1024;
const CALENDAR_LIST_URL: &str = "https://www.googleapis.com/calendar/v3/users/me/calendarList";
const CALENDARS_URL: &str = "https://www.googleapis.com/calendar/v3/calendars/";
const FREEBUSY_URL: &str = "https://www.googleapis.com/calendar/v3/freeBusy";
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
/// Google's limit on an extended property value; a longer id is not stored.
const MAX_EXTENDED_PROPERTY_VALUE_BYTES: usize = 1024;
/// Bounds the attendee addresses kept per event; Google may list hundreds on
/// large meetings and the client only matches them against contacts.
const MAX_EVENT_ATTENDEES: usize = 100;
/// Bounds a series master's recurrence lines before they reach the client;
/// Google sends an RRULE plus any EXDATE/RDATE lines, far fewer than this.
const MAX_RECURRENCE_LINES: usize = 32;
const MAX_RECURRENCE_LINE_BYTES: usize = 1024;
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
    extended_properties: Option<GoogleCreateExtendedProperties<'a>>,
}

#[derive(Serialize)]
struct GoogleCreateExtendedProperties<'a> {
    private: HashMap<&'static str, &'a str>,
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

/// The private tags a new event carries; ids Google could not store are left off.
fn private_tags(
    request: &CreateCalendarEventRequest,
) -> Option<GoogleCreateExtendedProperties<'_>> {
    let private: HashMap<_, _> = [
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
            .map(|id| (key, id))
    })
    .collect();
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

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FreeBusyRequest<'a> {
    time_min: &'a str,
    time_max: &'a str,
    time_zone: &'a str,
    items: Vec<FreeBusyItem>,
}

#[derive(Serialize)]
struct FreeBusyItem {
    id: String,
}

#[derive(Deserialize)]
struct GoogleFreeBusy {
    #[serde(default)]
    calendars: HashMap<String, GoogleFreeBusyCalendar>,
}

#[derive(Deserialize)]
struct GoogleFreeBusyCalendar {
    busy: Option<Vec<GoogleBusyInterval>>,
    #[serde(default)]
    errors: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
struct GoogleBusyInterval {
    start: String,
    end: String,
}

/// Separate from the agenda model: availability only needs busy semantics,
/// locations and exact times, and must read every page of recurring instances.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DriveTimeEvents {
    #[serde(default)]
    items: Vec<DriveTimeEvent>,
    next_page_token: Option<String>,
}

#[derive(Deserialize)]
struct DriveTimeEvent {
    status: Option<String>,
    transparency: Option<String>,
    location: Option<String>,
    start: Option<GoogleEventTime>,
    end: Option<GoogleEventTime>,
    #[serde(default)]
    attendees: Vec<GoogleAttendee>,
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

fn drive_time_interval(
    event: DriveTimeEvent,
    minutes: u32,
) -> Result<Option<BusyInterval>, String> {
    if minutes == 0
        || event.status.as_deref() == Some("cancelled")
        || event.transparency.as_deref() == Some("transparent")
        || !event
            .location
            .as_deref()
            .is_some_and(|location| !location.trim().is_empty())
        || event.attendees.iter().any(|attendee| {
            attendee.is_self && attendee.response_status.as_deref() == Some("declined")
        })
    {
        return Ok(None);
    }
    let start = event
        .start
        .ok_or("Located calendar event has no start time")?;
    let end = event.end.ok_or("Located calendar event has no end time")?;
    // Date-only events have no departure or return time to buffer. FreeBusy
    // continues to determine whether their actual days block availability.
    if start.date.is_some() && end.date.is_some() {
        return Ok(None);
    }
    let start = start
        .date_time
        .ok_or("Located calendar event has no exact start time")?;
    let end = end
        .date_time
        .ok_or("Located calendar event has no exact end time")?;
    let (start, end) = crate::availability::buffered_range(&start, &end, minutes)?;
    Ok(Some(BusyInterval { start, end }))
}

/// Paginate independently of the agenda's display limit. The widened range
/// includes events just outside the requested slot whose travel overlaps it.
async fn fetch_drive_time_busy(
    client: &reqwest::Client,
    access_token: &str,
    calendar_id: &str,
    time_min: &str,
    time_max: &str,
    time_zone: &str,
    minutes: u32,
) -> Result<Vec<BusyInterval>, String> {
    let url = events_url(calendar_id)?.ok_or("Calendar has no ID")?;
    fetch_drive_time_pages(
        client,
        access_token,
        url,
        time_min,
        time_max,
        time_zone,
        minutes,
    )
    .await
}

async fn fetch_drive_time_pages(
    client: &reqwest::Client,
    access_token: &str,
    url: url::Url,
    time_min: &str,
    time_max: &str,
    time_zone: &str,
    minutes: u32,
) -> Result<Vec<BusyInterval>, String> {
    fetch_busy_pages(
        client,
        access_token,
        url,
        time_min,
        time_max,
        time_zone,
        minutes,
        false,
    )
    .await
}

pub(crate) async fn fetch_holiday_busy(
    auth: OAuthCredential,
    calendar_id: &str,
    time_min: &str,
    time_max: &str,
    time_zone: &str,
) -> Result<Vec<BusyInterval>, String> {
    let token = auth
        .access_token()
        .await
        .map_err(|error| error.to_string())?;
    let url = events_url(calendar_id)?.ok_or("Calendar has no ID")?;
    fetch_busy_pages(
        &calendar_client()?,
        &token,
        url,
        time_min,
        time_max,
        time_zone,
        0,
        true,
    )
    .await
}

/// Holiday feeds are often transparent and unavailable through FreeBusy.
/// Read their actual dates, blocking the full local day without travel buffers.
fn holiday_interval(
    event: DriveTimeEvent,
    time_zone: &str,
) -> Result<Option<BusyInterval>, String> {
    use chrono::TimeZone;
    if event.status.as_deref() == Some("cancelled") {
        return Ok(None);
    }
    let zone: chrono_tz::Tz = time_zone.parse().map_err(|_| "Invalid holiday time zone")?;
    let convert = |time: GoogleEventTime| -> Result<String, String> {
        if let Some(date) = time.date {
            let date = chrono::NaiveDate::parse_from_str(&date, "%Y-%m-%d")
                .map_err(|error| error.to_string())?;
            // Midnight can be skipped by DST. Find the first existing local
            // hour of that date rather than shifting the holiday to UTC.
            for hour in 0..24 {
                if let Some(instant) = zone
                    .from_local_datetime(&date.and_hms_opt(hour, 0, 0).unwrap())
                    .earliest()
                {
                    return Ok(instant.to_rfc3339());
                }
            }
            return Err("Holiday date does not exist in this time zone".into());
        }
        let value = time.date_time.ok_or("Holiday has no date")?;
        chrono::DateTime::parse_from_rfc3339(&value).map_err(|error| error.to_string())?;
        Ok(value)
    };
    let start = convert(event.start.ok_or("Holiday has no start")?)?;
    let end = convert(event.end.ok_or("Holiday has no end")?)?;
    if chrono::DateTime::parse_from_rfc3339(&end).map_err(|error| error.to_string())?
        <= chrono::DateTime::parse_from_rfc3339(&start).map_err(|error| error.to_string())?
    {
        return Err("Holiday end must follow its start".into());
    }
    Ok(Some(BusyInterval { start, end }))
}

async fn fetch_busy_pages(
    client: &reqwest::Client,
    access_token: &str,
    url: url::Url,
    time_min: &str,
    time_max: &str,
    time_zone: &str,
    minutes: u32,
    holidays: bool,
) -> Result<Vec<BusyInterval>, String> {
    let (time_min, time_max) = crate::availability::buffered_range(time_min, time_max, minutes)?;
    let mut page_token = None;
    let mut seen_tokens = std::collections::HashSet::new();
    let mut busy = Vec::new();
    loop {
        let mut request = client.get(url.clone()).bearer_auth(access_token).query(&[
            ("timeMin", time_min.as_str()), ("timeMax", time_max.as_str()),
            ("timeZone", time_zone), ("singleEvents", "true"),
            ("maxResults", "2500"), ("showHiddenInvitations", "true"),
            ("fields", "nextPageToken,items(status,transparency,location,start,end,attendees(self,responseStatus))"),
        ]);
        if let Some(token) = &page_token {
            request = request.query(&[("pageToken", token)]);
        }
        let page: DriveTimeEvents =
            checked_json(request.send().await.map_err(|error| error.to_string())?).await?;
        for event in page.items {
            let interval = if holidays {
                holiday_interval(event, time_zone)?
            } else {
                drive_time_interval(event, minutes)?
            };
            if let Some(interval) = interval {
                busy.push(interval);
            }
        }
        match page.next_page_token.filter(|token| !token.is_empty()) {
            None => return Ok(busy),
            Some(token) => {
                if !seen_tokens.insert(token.clone()) {
                    return Err("Calendar repeated an event page".into());
                }
                page_token = Some(token);
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct FreeBusyResult {
    pub busy: Vec<BusyInterval>,
    pub checked_calendar_count: usize,
    /// Selected calendars whose busy times could not be read.
    pub unchecked_calendar_ids: Vec<String>,
    pub errors: Vec<String>,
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

/// Google-managed holiday subscriptions identify the feed in the calendar ID,
/// independently of country or translated display name. No feed is invented
/// for an account that has not subscribed to one.
pub(crate) fn is_holiday_calendar(id: &str) -> bool {
    id.to_ascii_lowercase()
        .ends_with("#holiday@group.v.calendar.google.com")
}

pub async fn list_calendar_options(
    auth: OAuthCredential,
    account_id: &str,
) -> Result<Vec<CalendarOption>, String> {
    let access_token = auth
        .access_token()
        .await
        .map_err(|error| error.to_string())?;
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

#[derive(Deserialize)]
struct LocationSearchPage {
    #[serde(default)]
    items: Vec<LocationSearchEvent>,
}

#[derive(Deserialize)]
struct LocationSearchEvent {
    id: Option<String>,
    status: Option<String>,
    location: Option<String>,
    start: Option<GoogleEventTime>,
}

/// A location written on one event, and when that event starts (Unix seconds),
/// for ranking.
#[derive(Debug, Clone, PartialEq)]
pub struct LocationUse {
    pub location: String,
    pub starts_at: Option<i64>,
}

fn event_start_seconds(time: &GoogleEventTime) -> Option<i64> {
    if let Some(value) = &time.date_time {
        return chrono::DateTime::parse_from_rfc3339(value)
            .ok()
            .map(|instant| instant.timestamp());
    }
    let date = chrono::NaiveDate::parse_from_str(time.date.as_deref()?, "%Y-%m-%d").ok()?;
    Some(date.and_hms_opt(0, 0, 0)?.and_utc().timestamp())
}

/// Reads the locations of events on one calendar that Google's free-text
/// search matches. A recurring series counts once, as its master event, so a
/// weekly meeting does not crowd out places visited a few times. Only one page
/// is read: suggestions are a convenience, and every keystroke repeats this.
pub async fn search_event_locations(
    auth: OAuthCredential,
    calendar_id: &str,
    query: &str,
) -> Result<Vec<LocationUse>, String> {
    let Some(url) = events_url(calendar_id)? else {
        return Ok(Vec::new());
    };
    let token = auth
        .access_token()
        .await
        .map_err(|error| error.to_string())?;
    fetch_location_uses(&calendar_client()?, &token, url, query).await
}

/// What to ask Google for. Its search matches whole words only, so the word
/// still being typed ("140 K" on the way to "140 Kriess Rd") finds nothing.
/// Text of more than one word is also searched without its last word;
/// `rank_locations` then keeps only places that contain all of the text.
fn google_location_queries(query: &str) -> Vec<String> {
    let words = query.split_whitespace().collect::<Vec<_>>();
    let mut queries = vec![words.join(" ")];
    if let Some((_, head)) = words.split_last() {
        if !head.is_empty() {
            queries.push(head.join(" "));
        }
    }
    queries
}

/// Every search `google_location_queries` asks for, with an event both
/// searches find counted once. A search that fails is skipped while another
/// succeeds.
async fn fetch_location_uses(
    client: &reqwest::Client,
    token: &str,
    url: url::Url,
    query: &str,
) -> Result<Vec<LocationUse>, String> {
    let pages = futures::future::join_all(
        google_location_queries(query)
            .into_iter()
            .map(|search| fetch_location_page(client, token, url.clone(), search)),
    )
    .await;
    let mut seen = std::collections::HashSet::new();
    let mut uses = Vec::new();
    let mut error = None;
    let mut answered = false;
    for page in pages {
        match page {
            Ok(events) => {
                answered = true;
                for (id, place) in events {
                    if id.is_none_or(|id| seen.insert(id)) {
                        uses.push(place);
                    }
                }
            }
            Err(failure) => error = Some(failure),
        }
    }
    match error {
        Some(error) if !answered => Err(error),
        _ => Ok(uses),
    }
}

async fn fetch_location_page(
    client: &reqwest::Client,
    token: &str,
    url: url::Url,
    query: String,
) -> Result<Vec<(Option<String>, LocationUse)>, String> {
    let max_results = crate::limits::MAX_LOCATION_SEARCH_EVENTS.to_string();
    let response = client
        .get(url)
        .bearer_auth(token)
        .query(&[
            ("q", query.as_str()),
            ("maxResults", max_results.as_str()),
            ("fields", "items(id,status,location,start)"),
        ])
        .send()
        .await
        .map_err(|error| error.to_string())?;
    let page: LocationSearchPage = checked_json(response).await?;
    Ok(page
        .items
        .into_iter()
        .filter(|event| event.status.as_deref() != Some("cancelled"))
        .filter_map(|event| {
            let location = event
                .location?
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            (!location.is_empty()).then(|| {
                (
                    event.id,
                    LocationUse {
                        starts_at: event.start.as_ref().and_then(event_start_seconds),
                        location,
                    },
                )
            })
        })
        .collect())
}

/// Letters and digits only, lowercased, so "Alloy26" matches "Alloy 26," and
/// two spellings of one place that differ only in spacing, case, or
/// punctuation count as one.
fn location_key(text: &str) -> String {
    text.chars()
        .filter(|character| character.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// The distinct locations that contain what the user typed, most used first,
/// then most recent. Google also matches titles and descriptions, so a
/// location that does not itself contain the query is not suggested. Each
/// place is shown as it was most recently written.
pub fn rank_locations(uses: Vec<LocationUse>, query: &str, limit: usize) -> Vec<String> {
    let needle = location_key(query);
    if needle.is_empty() {
        return Vec::new();
    }
    struct Place {
        text: String,
        count: usize,
        latest: Option<i64>,
    }
    let mut places: std::collections::HashMap<String, Place> = std::collections::HashMap::new();
    for item in uses {
        let key = location_key(&item.location);
        if !key.contains(&needle) {
            continue;
        }
        let place = places.entry(key).or_insert(Place {
            text: item.location.clone(),
            count: 0,
            latest: None,
        });
        place.count += 1;
        if item.starts_at > place.latest || place.count == 1 {
            place.latest = item.starts_at;
            place.text = item.location;
        }
    }
    let mut ranked = places.into_values().collect::<Vec<_>>();
    ranked.sort_by(|left, right| {
        right
            .count
            .cmp(&left.count)
            .then(right.latest.cmp(&left.latest))
            .then_with(|| left.text.cmp(&right.text))
    });
    ranked
        .into_iter()
        .take(limit)
        .map(|place| place.text)
        .collect()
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

/// The recurrence lines of a series master event, as Google reports them.
/// The response is untrusted: a master with no recurrence reads as no
/// lines, non-string entries are dropped, and a list past the bounds is
/// refused rather than truncated so a garbled reply never reads as a rule.
fn recurrence_lines(event: &serde_json::Value) -> Result<Vec<String>, String> {
    let Some(recurrence) = event.get("recurrence") else {
        return Ok(Vec::new());
    };
    let Some(lines) = recurrence.as_array() else {
        return Err("Google returned the series recurrence in an unexpected form".into());
    };
    if lines.len() > MAX_RECURRENCE_LINES {
        return Err("Google returned more recurrence lines than expected".into());
    }
    let mut rules = Vec::new();
    for line in lines {
        let Some(line) = line.as_str() else {
            continue;
        };
        if line.len() > MAX_RECURRENCE_LINE_BYTES {
            return Err("Google returned a recurrence line that is too long".into());
        }
        rules.push(line.to_string());
    }
    Ok(rules)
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

fn validate_rescheduling_resource(event: &serde_json::Value) -> Result<(), String> {
    if event
        .get("recurrence")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|rules| !rules.is_empty())
    {
        return Err(
            "Open a specific occurrence from the calendar to reschedule a recurring meeting".into(),
        );
    }
    Ok(())
}

/// Keep guest identities separate; never require event-detail access just to
/// check availability. Query in Google's maximum batches of 50 calendars.
pub async fn fetch_guest_availability(
    auth: OAuthCredential,
    emails: &[String],
    time_min: &str,
    time_max: &str,
    time_zone: &str,
) -> Vec<crate::models::AttendeeAvailability> {
    if emails.is_empty() {
        return Vec::new();
    }
    let Ok(token) = auth.access_token().await else {
        return guest_availability_result(emails, None);
    };
    let Ok(client) = calendar_client() else {
        return guest_availability_result(emails, None);
    };
    fetch_guest_batches(
        &client,
        &token,
        FREEBUSY_URL,
        emails,
        time_min,
        time_max,
        time_zone,
    )
    .await
}

async fn fetch_guest_batches(
    client: &reqwest::Client,
    token: &str,
    url: &str,
    emails: &[String],
    time_min: &str,
    time_max: &str,
    time_zone: &str,
) -> Vec<crate::models::AttendeeAvailability> {
    let mut result = Vec::new();
    for batch in emails.chunks(50) {
        let response = async {
            let response = client
                .post(url)
                .bearer_auth(token)
                .json(&FreeBusyRequest {
                    time_min,
                    time_max,
                    time_zone,
                    items: batch
                        .iter()
                        .cloned()
                        .map(|id| FreeBusyItem { id })
                        .collect(),
                })
                .send()
                .await
                .map_err(|error| error.to_string())?;
            checked_json::<serde_json::Value>(response).await
        }
        .await;
        result.extend(guest_availability_result(batch, response.as_ref().ok()));
    }
    result
}

fn guest_availability_result(
    emails: &[String],
    response: Option<&serde_json::Value>,
) -> Vec<crate::models::AttendeeAvailability> {
    emails
        .iter()
        .map(|email| {
            let intervals = (|| {
                let calendar = response?.get("calendars")?.get(email)?;
                if calendar
                    .get("errors")
                    .is_some_and(|errors| errors.as_array().is_none_or(|errors| !errors.is_empty()))
                {
                    return None;
                }
                calendar
                    .get("busy")?
                    .as_array()?
                    .iter()
                    .map(|interval| {
                        let start = interval.get("start")?.as_str()?;
                        let end = interval.get("end")?.as_str()?;
                        if chrono::DateTime::parse_from_rfc3339(end).ok()?
                            <= chrono::DateTime::parse_from_rfc3339(start).ok()?
                        {
                            return None;
                        }
                        Some(BusyInterval {
                            start: start.into(),
                            end: end.into(),
                        })
                    })
                    .collect::<Option<Vec<_>>>()
            })();
            crate::models::AttendeeAvailability {
                email: email.clone(),
                checked: intervals.is_some(),
                busy: intervals.unwrap_or_default(),
            }
        })
        .collect()
}

/// Queries Google's FreeBusy endpoint once for all selected calendars on an
/// account. Calendar-level errors are returned as partial failures so callers
/// never mistake an incomplete response for confirmed availability.
pub async fn fetch_freebusy(
    auth: OAuthCredential,
    calendar_ids: &[String],
    time_min: &str,
    time_max: &str,
    time_zone: &str,
    drive_time_buffer_minutes: u32,
) -> Result<FreeBusyResult, String> {
    crate::availability::validate_drive_time_buffer(drive_time_buffer_minutes)?;
    if calendar_ids.is_empty() {
        return Ok(FreeBusyResult {
            busy: Vec::new(),
            checked_calendar_count: 0,
            unchecked_calendar_ids: Vec::new(),
            errors: Vec::new(),
        });
    }
    let access_token = auth
        .access_token()
        .await
        .map_err(|error| error.to_string())?;
    let client = calendar_client()?;
    let response = client
        .post(FREEBUSY_URL)
        .bearer_auth(&access_token)
        .json(&FreeBusyRequest {
            time_min,
            time_max,
            time_zone,
            items: calendar_ids
                .iter()
                .cloned()
                .map(|id| FreeBusyItem { id })
                .collect(),
        })
        .send()
        .await
        .map_err(|error| error.to_string())?;
    let freebusy: GoogleFreeBusy = checked_json(response).await?;
    let mut result = freebusy_result(calendar_ids, freebusy);
    if drive_time_buffer_minutes > 0 {
        let readable = calendar_ids
            .iter()
            .filter(|id| !result.unchecked_calendar_ids.contains(id));
        for calendar_id in readable {
            // FreeBusy already covered this calendar's events; drive time only
            // widens them, so a failure here keeps the calendar checked.
            match fetch_drive_time_busy(
                &client,
                &access_token,
                calendar_id,
                time_min,
                time_max,
                time_zone,
                drive_time_buffer_minutes,
            )
            .await
            {
                Ok(intervals) => result.busy.extend(intervals),
                Err(error) => {
                    log::warn!(target: "availability", "drive time for calendar {calendar_id} could not be read: {error}")
                }
            }
        }
        result
            .busy
            .sort_by(|left, right| left.start.cmp(&right.start));
    }
    Ok(result)
}

/// Busy times from a FreeBusy response, with each selected calendar it could
/// not answer for listed as unchecked.
fn freebusy_result(calendar_ids: &[String], freebusy: GoogleFreeBusy) -> FreeBusyResult {
    let mut busy = Vec::new();
    let mut checked = 0;
    let mut unchecked = Vec::new();
    let mut errors = Vec::new();
    for calendar_id in calendar_ids {
        match freebusy.calendars.get(calendar_id) {
            Some(calendar)
                if calendar.errors.is_empty()
                    && calendar.busy.as_ref().is_some_and(|busy| {
                        busy.iter().all(|interval| {
                            match (
                                chrono::DateTime::parse_from_rfc3339(&interval.start),
                                chrono::DateTime::parse_from_rfc3339(&interval.end),
                            ) {
                                (Ok(start), Ok(end)) => end > start,
                                _ => false,
                            }
                        })
                    }) =>
            {
                busy.extend(calendar.busy.iter().flatten().map(|interval| BusyInterval {
                    start: interval.start.clone(),
                    end: interval.end.clone(),
                }));
                checked += 1;
            }
            Some(calendar) => {
                unchecked.push(calendar_id.clone());
                let reasons = calendar.errors.iter().filter_map(|error| error.get("reason").and_then(serde_json::Value::as_str)).map(|reason| match reason {
                    "notFound" => "Google could not find this calendar or permit access to its availability (notFound)",
                    "internalError" => "Google could not check this calendar because of a temporary error (internalError)",
                    reason => reason,
                }).collect::<Vec<_>>();
                let reason = if reasons.is_empty() {
                    "invalid busy-time response".to_string()
                } else {
                    reasons.join(", ")
                };
                errors.push(format!("Calendar {calendar_id}: {reason}"));
            }
            None => {
                unchecked.push(calendar_id.clone());
                errors.push(format!(
                    "Calendar {calendar_id} was not returned by FreeBusy"
                ));
            }
        }
    }
    busy.sort_by(|left, right| left.start.cmp(&right.start));
    FreeBusyResult {
        busy,
        checked_calendar_count: checked,
        unchecked_calendar_ids: unchecked,
        errors,
    }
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

const DOES_NOT_REPEAT: &str = "This event doesn't repeat.";
const SERIES_TIME_SWITCH: &str =
    "To switch a repeating event between all-day and timed, change one event at a time.";
const SERIES_DETAILS_MISSING: &str =
    "Google returned the series without its start or end. Refresh the calendar.";

/// The Google ID of the series master an instance belongs to. Anything else
/// is outside data, refused without touching the series.
fn recurring_master_id(event: &serde_json::Value) -> Result<String, String> {
    event
        .get("recurringEventId")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .ok_or_else(|| DOES_NOT_REPEAT.to_string())
}

enum OriginalStart {
    Date(chrono::NaiveDate),
    DateTime(chrono::DateTime<chrono::FixedOffset>),
}

/// When the edited occurrence was originally scheduled to start, as Google
/// reports it on the instance.
fn original_start(event: &serde_json::Value) -> Result<OriginalStart, String> {
    let original = event
        .get("originalStartTime")
        .filter(|value| value.is_object())
        .ok_or_else(|| DOES_NOT_REPEAT.to_string())?;
    if let Some(value) = original.get("dateTime").and_then(serde_json::Value::as_str) {
        return chrono::DateTime::parse_from_rfc3339(value)
            .map(OriginalStart::DateTime)
            .map_err(|_| DOES_NOT_REPEAT.to_string());
    }
    if let Some(value) = original.get("date").and_then(serde_json::Value::as_str) {
        return chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d")
            .map(OriginalStart::Date)
            .map_err(|_| DOES_NOT_REPEAT.to_string());
    }
    Err(DOES_NOT_REPEAT.to_string())
}

/// The zone a series master's times are written in: its named time zone when
/// Google gives one that resolves, otherwise the offset in its `dateTime`.
enum GoogleZone {
    Named(chrono_tz::Tz),
    Offset(chrono::FixedOffset),
}

impl GoogleZone {
    fn from_time(value: &serde_json::Value) -> Result<Self, String> {
        let date_time = value
            .get("dateTime")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| SERIES_DETAILS_MISSING.to_string())?;
        let parsed = chrono::DateTime::parse_from_rfc3339(date_time)
            .map_err(|_| SERIES_DETAILS_MISSING.to_string())?;
        if let Some(name) = value
            .get("timeZone")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
        {
            if let Ok(zone) = name.parse::<chrono_tz::Tz>() {
                return Ok(Self::Named(zone));
            }
        }
        Ok(Self::Offset(*parsed.offset()))
    }

    /// A wall-clock time in this zone as an exact moment, at its first
    /// occurrence when the clocks fall back.
    fn datetime(
        &self,
        naive: chrono::NaiveDateTime,
    ) -> Result<chrono::DateTime<chrono::FixedOffset>, String> {
        use chrono::TimeZone as _;
        let invalid = || "Enter a valid event start time".to_string();
        match self {
            Self::Named(zone) => match zone.from_local_datetime(&naive) {
                chrono::LocalResult::Single(value) | chrono::LocalResult::Ambiguous(value, _) => {
                    Ok(value.fixed_offset())
                }
                chrono::LocalResult::None => Err(invalid()),
            },
            Self::Offset(offset) => match offset.from_local_datetime(&naive) {
                chrono::LocalResult::Single(value) | chrono::LocalResult::Ambiguous(value, _) => {
                    Ok(value)
                }
                chrono::LocalResult::None => Err(invalid()),
            },
        }
    }

    /// An exact moment as wall-clock time in this zone. The app sends times
    /// in UTC, so the date and time of day must be read here, not from the
    /// offset the time happened to be written with.
    fn local(&self, moment: chrono::DateTime<chrono::FixedOffset>) -> chrono::NaiveDateTime {
        match self {
            Self::Named(zone) => moment.with_timezone(zone).naive_local(),
            Self::Offset(offset) => moment.with_timezone(offset).naive_local(),
        }
    }

    /// An exact moment rendered in this zone.
    fn render(&self, timestamp: i64) -> Result<String, String> {
        use chrono::TimeZone as _;
        let invalid = || "Enter a valid event start time".to_string();
        let value =
            match self {
                Self::Named(zone) => match zone.timestamp_opt(timestamp, 0) {
                    chrono::LocalResult::Single(value)
                    | chrono::LocalResult::Ambiguous(value, _) => value.fixed_offset(),
                    chrono::LocalResult::None => return Err(invalid()),
                },
                Self::Offset(offset) => match offset.timestamp_opt(timestamp, 0) {
                    chrono::LocalResult::Single(value)
                    | chrono::LocalResult::Ambiguous(value, _) => value,
                    chrono::LocalResult::None => return Err(invalid()),
                },
            };
        Ok(value.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
    }
}

/// The patch that applies an instance edit to the whole series. The master's
/// start is its first occurrence, so the edit is applied as a wall-clock
/// change there: the whole-day shift from the occurrence's original date to
/// the requested date, the requested time of day, and the requested duration.
fn series_update_patch(
    request: &UpdateCalendarEventRequest,
    instance: &serde_json::Value,
    master: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let missing = || SERIES_DETAILS_MISSING.to_string();
    let master_start = master
        .get("start")
        .filter(|value| value.is_object())
        .ok_or_else(missing)?;
    let master_end = master
        .get("end")
        .filter(|value| value.is_object())
        .ok_or_else(missing)?;
    let master_timed = master_start
        .get("dateTime")
        .and_then(serde_json::Value::as_str)
        .is_some();
    let master_all_day = !master_timed
        && master_start
            .get("date")
            .and_then(serde_json::Value::as_str)
            .is_some();
    if !master_timed && !master_all_day {
        return Err(missing());
    }
    if request.all_day != master_all_day {
        return Err(SERIES_TIME_SWITCH.to_string());
    }
    let original = original_start(instance)?;
    let (start_patch, end_patch) = if master_all_day {
        let OriginalStart::Date(original_date) = original else {
            return Err(DOES_NOT_REPEAT.to_string());
        };
        let request_start = chrono::NaiveDate::parse_from_str(&request.start, "%Y-%m-%d")
            .map_err(|_| "Enter a valid event start date".to_string())?;
        let request_end = chrono::NaiveDate::parse_from_str(&request.end, "%Y-%m-%d")
            .map_err(|_| "Enter a valid event end date".to_string())?;
        let master_start_date = chrono::NaiveDate::parse_from_str(
            master_start
                .get("date")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(missing)?,
            "%Y-%m-%d",
        )
        .map_err(|_| missing())?;
        let shift = (request_start - original_date).num_days();
        let new_start = master_start_date + chrono::TimeDelta::days(shift);
        let new_end = new_start + chrono::TimeDelta::days((request_end - request_start).num_days());
        let day = |date: chrono::NaiveDate| serde_json::json!({ "date": date.format("%Y-%m-%d").to_string(), "dateTime": null });
        (day(new_start), day(new_end))
    } else {
        let OriginalStart::DateTime(original_start) = original else {
            return Err(DOES_NOT_REPEAT.to_string());
        };
        let request_start = chrono::DateTime::parse_from_rfc3339(&request.start)
            .map_err(|_| "Enter a valid event start time".to_string())?;
        let request_end = chrono::DateTime::parse_from_rfc3339(&request.end)
            .map_err(|_| "Enter a valid event end time".to_string())?;
        let start_zone = GoogleZone::from_time(master_start)?;
        let end_zone = GoogleZone::from_time(master_end)?;
        let master_start_value = chrono::DateTime::parse_from_rfc3339(
            master_start
                .get("dateTime")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(missing)?,
        )
        .map_err(|_| missing())?;
        // Read every moment as wall-clock time in the master's zone: the
        // request arrives in UTC and Google may write the original start
        // with another offset.
        let requested = start_zone.local(request_start);
        let shift = (requested.date() - start_zone.local(original_start).date()).num_days();
        let new_naive = (start_zone.local(master_start_value).date()
            + chrono::TimeDelta::days(shift))
        .and_time(requested.time());
        let new_start = start_zone.datetime(new_naive)?;
        let duration = request_end.timestamp() - request_start.timestamp();
        let mut start_patch = serde_json::json!({
            "dateTime": new_start.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            "date": null,
        });
        let mut end_patch = serde_json::json!({
            "dateTime": end_zone.render(new_start.timestamp() + duration)?,
            "date": null,
        });
        // Google requires the master's time zone on a recurring event.
        if let Some(name) = master_start
            .get("timeZone")
            .and_then(serde_json::Value::as_str)
            .filter(|name| !name.trim().is_empty())
        {
            start_patch["timeZone"] = serde_json::json!(name);
        }
        if let Some(name) = master_end
            .get("timeZone")
            .and_then(serde_json::Value::as_str)
            .filter(|name| !name.trim().is_empty())
        {
            end_patch["timeZone"] = serde_json::json!(name);
        }
        (start_patch, end_patch)
    };
    let master_attendees = master
        .get("attendees")
        .and_then(serde_json::Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    Ok(serde_json::json!({
        "summary": request.title.trim(),
        "description": request.description.trim(),
        "location": request.location.trim(),
        "start": start_patch,
        "end": end_patch,
        "attendees": merged_attendees(master_attendees, &request.attendees),
    }))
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

/// Deletes one occurrence, or the whole series when `scope` is
/// [`EventChangeScope::Series`]. A series delete returns the master's
/// schedule ID (`{calendar_id}:{master_id}`) so callers can drop every
/// cached row of the series; an instance delete returns `None`.
pub async fn delete_event(
    auth: OAuthCredential,
    calendar_id: &str,
    schedule_id: &str,
    scope: EventChangeScope,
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
    scope: EventChangeScope,
) -> Result<Option<String>, String> {
    if scope == EventChangeScope::Instance {
        owned_event(client, token, instance_url).await?;
        delete_at(client, token, instance_url).await?;
        return Ok(None);
    }
    let instance = owned_event(client, token, instance_url).await?;
    let master_id = recurring_master_id(&instance)?;
    let master_url = event_url_at(base, &master_id)?;
    owned_event(client, token, &master_url).await?;
    delete_at(client, token, &master_url).await?;
    Ok(Some(master_id))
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

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarPreview {
    pub events: Vec<CalendarEventPreview>,
    pub truncated: bool,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarEventPreview {
    pub uid: Option<String>,
    pub title: String,
    pub start: Option<String>,
    pub end: Option<String>,
    pub all_day: bool,
    /// Set only when the start's TZID could not be resolved. `start` and
    /// `end` are then wall-clock times in that zone, not exact moments, so
    /// the zone is shown beside them and they must not be scheduled as-is.
    /// A resolved zone instead gives `start` and `end` a UTC offset.
    pub time_zone: Option<String>,
    pub location: Option<String>,
    pub description: Option<String>,
    pub organizer: Option<String>,
    pub attendee_count: usize,
    pub recurring: bool,
    pub status: Option<String>,
}

pub fn parse(input: &[u8]) -> Result<CalendarPreview, String> {
    if input.len() > MAX_CALENDAR_BYTES {
        return Err("Calendar attachment is too large to preview".into());
    }
    let text = std::str::from_utf8(input).map_err(|_| "Calendar attachment is not valid UTF-8")?;
    let calendar = ICalendar::parse(text).map_err(|_| "Could not parse calendar attachment")?;
    // Resolves IANA and Windows zone names, and the file's own VTIMEZONE
    // definitions through their X-LIC-LOCATION or Exchange zone ID.
    let time_zones = calendar.build_tz_resolver();
    let mut all_events = calendar
        .components
        .iter()
        .filter(|component| component.component_type == ICalendarComponentType::VEvent);
    let events = all_events
        .by_ref()
        .take(MAX_EVENTS)
        .map(|event| event_preview(event, &time_zones))
        .collect::<Vec<_>>();
    let truncated = all_events.next().is_some();
    if events.is_empty() {
        return Err("Calendar attachment does not contain an event".into());
    }
    Ok(CalendarPreview { events, truncated })
}

fn event_preview(
    event: &ICalendarComponent,
    time_zones: &TzResolver<&str>,
) -> CalendarEventPreview {
    let start_entry = event.property(&ICalendarProperty::Dtstart);
    let start_value = start_entry.and_then(date_value);
    let (start, time_zone) = entry_time(start_entry, time_zones);
    let (end, _) = entry_time(event.property(&ICalendarProperty::Dtend), time_zones);
    CalendarEventPreview {
        uid: text_property(event, ICalendarProperty::Uid),
        title: text_property(event, ICalendarProperty::Summary)
            .filter(|value| !value.trim().is_empty())
            .unwrap_or_else(|| "Untitled event".into()),
        start,
        end,
        all_day: start_value.is_some_and(|value| value.hour.is_none()),
        time_zone,
        location: text_property(event, ICalendarProperty::Location),
        description: text_property(event, ICalendarProperty::Description),
        organizer: event
            .property(&ICalendarProperty::Organizer)
            .and_then(person_name),
        attendee_count: event.properties(&ICalendarProperty::Attendee).count(),
        recurring: event.is_recurrent(),
        status: text_property(event, ICalendarProperty::Status),
    }
}

/// A DTSTART or DTEND as display text: a date for all-day values, an exact
/// moment with a UTC offset for UTC, offset, or resolvable TZID times, and
/// otherwise local wall-clock time. The second value is a TZID that could not
/// be resolved, which leaves the time as wall-clock time in that zone.
fn entry_time(
    entry: Option<&ICalendarEntry>,
    time_zones: &TzResolver<&str>,
) -> (Option<String>, Option<String>) {
    let Some(entry) = entry else {
        return (None, None);
    };
    let Some(value) = date_value(entry) else {
        return (None, None);
    };
    let Some(tz_id) = parameter_text(entry, ICalendarParameterName::Tzid) else {
        return (display_date_time(value), None);
    };
    if value.hour.is_none() {
        return (display_date_time(value), None);
    }
    let resolved = time_zones
        .resolve(&tz_id)
        .filter(|zone| !zone.is_floating())
        .and_then(|zone| value.to_date_time_with_tz(zone));
    match resolved {
        Some(moment) => (
            Some(
                moment
                    .fixed_offset()
                    .to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            ),
            None,
        ),
        None => {
            let wall_clock = calcard::common::PartialDateTime {
                tz_hour: None,
                tz_minute: None,
                tz_minus: false,
                ..value.clone()
            };
            (display_date_time(&wall_clock), Some(tz_id))
        }
    }
}

fn display_date_time(value: &calcard::common::PartialDateTime) -> Option<String> {
    let date = format!("{:04}-{:02}-{:02}", value.year?, value.month?, value.day?);
    let Some(hour) = value.hour else {
        return Some(date);
    };
    let mut result = format!(
        "{date}T{hour:02}:{:02}:{:02}",
        value.minute.unwrap_or(0),
        value.second.unwrap_or(0)
    );
    if let Some(offset_hour) = value.tz_hour {
        if offset_hour == 0 && value.tz_minute.unwrap_or(0) == 0 && !value.tz_minus {
            result.push('Z');
        } else {
            result.push(if value.tz_minus { '-' } else { '+' });
            result.push_str(&format!(
                "{offset_hour:02}:{:02}",
                value.tz_minute.unwrap_or(0)
            ));
        }
    }
    Some(result)
}

fn text_property(event: &ICalendarComponent, property: ICalendarProperty) -> Option<String> {
    event
        .property(&property)
        .and_then(|entry| entry.values.first())
        .and_then(ICalendarValue::as_text)
        .map(str::to_string)
}

fn date_value(entry: &ICalendarEntry) -> Option<&calcard::common::PartialDateTime> {
    entry
        .values
        .first()
        .and_then(ICalendarValue::as_partial_date_time)
}

fn parameter_text(entry: &ICalendarEntry, name: ICalendarParameterName) -> Option<String> {
    match entry.parameter(&name) {
        Some(ICalendarParameterValue::Text(value)) => Some(value.clone()),
        Some(ICalendarParameterValue::Uri(value)) => value.as_str().map(str::to_string),
        _ => None,
    }
}

fn person_name(entry: &ICalendarEntry) -> Option<String> {
    parameter_text(entry, ICalendarParameterName::Cn).or_else(|| {
        entry
            .values
            .first()
            .and_then(ICalendarValue::as_text)
            .map(|value| {
                value
                    .strip_prefix("mailto:")
                    .or_else(|| value.strip_prefix("MAILTO:"))
                    .unwrap_or(value)
                    .to_string()
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(location: &str, starts_at: Option<i64>) -> LocationUse {
        LocationUse {
            location: location.into(),
            starts_at,
        }
    }

    #[test]
    fn location_suggestions_merge_spellings_and_rank_by_use_then_recency() {
        let uses = vec![
            place("Alloy 26, 100 S Commons, Pittsburgh, PA", Some(100)),
            place("alloy 26, 100 S Commons, Pittsburgh, PA", Some(300)),
            place("Alloy26 — 100 S. Commons, Pittsburgh PA", Some(50)),
            place("Alloy 26", Some(500)),
            place("Allegheny Center Alliance Church", Some(900)),
        ];
        // "Alloy26" and "Alloy 26" are one search, and spellings that differ
        // only in spacing, case, or punctuation are one place, shown as most
        // recently written. Used three times, it outranks the later "Alloy 26".
        assert_eq!(
            rank_locations(uses.clone(), "alloy26", 8),
            vec!["alloy 26, 100 S Commons, Pittsburgh, PA", "Alloy 26",]
        );
        assert_eq!(
            rank_locations(uses, "ALLOY 26", 1),
            vec!["alloy 26, 100 S Commons, Pittsburgh, PA"]
        );
    }

    #[test]
    fn location_suggestions_require_the_query_in_the_location_itself() {
        // Google's search also matches titles and descriptions.
        let uses = vec![place("100 S Commons", Some(1)), place("Room 4B", None)];
        assert!(rank_locations(uses.clone(), "alloy", 8).is_empty());
        assert!(rank_locations(uses.clone(), "  ,. ", 8).is_empty());
        assert_eq!(rank_locations(uses, "room", 8), vec!["Room 4B"]);
    }

    #[test]
    fn location_suggestions_order_undated_places_after_dated_ones_with_equal_use() {
        let uses = vec![
            place("Studio B", None),
            place("Studio A", Some(1)),
            place("Studio C", None),
        ];
        assert_eq!(
            rank_locations(uses, "studio", 8),
            vec!["Studio A", "Studio B", "Studio C"]
        );
    }

    #[test]
    fn location_suggestions_stop_at_the_limit() {
        let uses = (0..12)
            .map(|index| place(&format!("Room {index}"), Some(index)))
            .collect();
        assert_eq!(
            rank_locations(uses, "room", crate::limits::MAX_LOCATION_SUGGESTIONS).len(),
            crate::limits::MAX_LOCATION_SUGGESTIONS
        );
    }

    #[tokio::test]
    async fn location_search_reads_one_page_of_matching_series_and_skips_cancelled_and_blank_locations(
    ) {
        use axum::{extract::Query, http::HeaderMap, routing::get, Json, Router};
        async fn page(
            headers: HeaderMap,
            Query(query): Query<std::collections::HashMap<String, String>>,
        ) -> Json<serde_json::Value> {
            assert_eq!(headers["authorization"], "Bearer test-token");
            assert_eq!(query["q"], "alloy");
            assert_eq!(
                query["maxResults"],
                crate::limits::MAX_LOCATION_SEARCH_EVENTS.to_string()
            );
            // One entry per recurring series, not one per occurrence.
            assert!(!query.contains_key("singleEvents"));
            assert!(!query.contains_key("pageToken"));
            Json(serde_json::json!({"nextPageToken": "more", "items": [
                {"status": "confirmed", "location": "  Alloy 26,\n100 S Commons ", "start": {"dateTime": "2026-03-04T09:00:00-05:00"}},
                {"status": "confirmed", "location": "Alloy 26", "start": {"date": "2026-05-01"}},
                {"status": "confirmed", "location": "Alloy 26"},
                {"status": "cancelled", "location": "Cancelled Place", "start": {"date": "2026-05-01"}},
                {"status": "confirmed", "location": "   ", "start": {"date": "2026-05-01"}},
                {"status": "confirmed", "start": {"date": "2026-05-01"}},
            ]}))
        }
        let (origin, server) =
            crate::test_util::serve(Router::new().route("/events", get(page))).await;
        let url = url::Url::parse(&format!("{origin}/events")).unwrap();
        let uses = fetch_location_uses(
            &crate::http_client::builder().build().unwrap(),
            "test-token",
            url,
            "alloy",
        )
        .await
        .unwrap();
        server.abort();
        assert_eq!(
            uses,
            vec![
                place("Alloy 26, 100 S Commons", Some(1_772_632_800)),
                place("Alloy 26", Some(1_777_593_600)),
                place("Alloy 26", None),
            ]
        );
    }

    #[test]
    fn location_search_also_asks_without_the_word_being_typed() {
        assert_eq!(google_location_queries("alloy"), vec!["alloy"]);
        assert_eq!(google_location_queries(" 140  k "), vec!["140 k", "140"]);
        assert_eq!(
            google_location_queries("140 Kriess Rd"),
            vec!["140 Kriess Rd", "140 Kriess"]
        );
    }

    #[tokio::test]
    async fn location_search_finds_places_while_a_word_is_half_typed() {
        use axum::{extract::Query, http::StatusCode, routing::get, Json, Router};
        // Like Google, this calendar matches whole words: "k" finds nothing.
        async fn page(
            Query(query): Query<std::collections::HashMap<String, String>>,
        ) -> Result<Json<serde_json::Value>, StatusCode> {
            assert_eq!(query["fields"], "items(id,status,location,start)");
            match query["q"].as_str() {
                "140 k" => Ok(Json(serde_json::json!({"items": []}))),
                "140" => Ok(Json(serde_json::json!({"items": [
                    {"id": "kriess", "status": "confirmed", "location": "140 Kriess Rd, Butler, PA"},
                    {"id": "sixth", "status": "confirmed", "location": "140 6th St, Pittsburgh, PA"},
                ]}))),
                "alloy 2" => Ok(Json(serde_json::json!({"items": [
                    {"id": "alloy", "status": "confirmed", "location": "Alloy 26"},
                ]}))),
                "alloy" => Ok(Json(serde_json::json!({"items": [
                    {"id": "alloy", "status": "confirmed", "location": "Alloy 26"},
                    {"status": "confirmed", "location": "Alloy 26"},
                ]}))),
                "room 4" => Err(StatusCode::INTERNAL_SERVER_ERROR),
                "room" => Ok(Json(serde_json::json!({"items": [
                    {"id": "room", "status": "confirmed", "location": "Room 4B"},
                ]}))),
                _ => Err(StatusCode::BAD_REQUEST),
            }
        }
        let (origin, server) =
            crate::test_util::serve(Router::new().route("/events", get(page))).await;
        let url = url::Url::parse(&format!("{origin}/events")).unwrap();
        let client = crate::http_client::builder().build().unwrap();
        let search = |text: &'static str| fetch_location_uses(&client, "token", url.clone(), text);
        let half_typed = search("140 k").await.unwrap();
        assert_eq!(
            rank_locations(half_typed, "140 k", 8),
            vec!["140 Kriess Rd, Butler, PA"]
        );
        // An event both searches find counts once; one without an ID cannot be matched up.
        assert_eq!(
            search("alloy 2").await.unwrap(),
            vec![place("Alloy 26", None), place("Alloy 26", None)]
        );
        // One search failing still leaves the other's places.
        assert_eq!(
            search("room 4").await.unwrap(),
            vec![place("Room 4B", None)]
        );
        server.abort();
    }

    #[tokio::test]
    async fn location_search_reports_a_failed_calendar() {
        use axum::{http::StatusCode, routing::get, Router};
        let (origin, server) = crate::test_util::serve(
            Router::new().route("/events", get(|| async { StatusCode::FORBIDDEN })),
        )
        .await;
        let url = url::Url::parse(&format!("{origin}/events")).unwrap();
        let result = fetch_location_uses(
            &crate::http_client::builder().build().unwrap(),
            "test-token",
            url,
            "alloy",
        )
        .await;
        server.abort();
        assert!(result.is_err());
    }

    #[test]
    fn parses_event_card_fields() {
        let preview = parse(
            concat!(
                "BEGIN:VCALENDAR\r\n",
                "VERSION:2.0\r\n",
                "BEGIN:VEVENT\r\n",
                "UID:planning@example.com\r\n",
                "SUMMARY:Quarterly planning\r\n",
                "DTSTART;TZID=America/New_York:20260918T093000\r\n",
                "DTEND;TZID=America/New_York:20260918T103000\r\n",
                "LOCATION:Room 4B\r\n",
                "DESCRIPTION:Review the roadmap\r\n",
                "ORGANIZER;CN=Jane Doe:mailto:jane@example.com\r\n",
                "ATTENDEE:mailto:alex@example.com\r\n",
                "RRULE:FREQ=MONTHLY\r\n",
                "STATUS:CONFIRMED\r\n",
                "END:VEVENT\r\n",
                "END:VCALENDAR\r\n"
            )
            .as_bytes(),
        )
        .unwrap();

        assert_eq!(preview.events.len(), 1);
        let event = &preview.events[0];
        assert_eq!(event.uid.as_deref(), Some("planning@example.com"));
        assert_eq!(event.title, "Quarterly planning");
        assert_eq!(event.start.as_deref(), Some("2026-09-18T09:30:00-04:00"));
        assert_eq!(event.end.as_deref(), Some("2026-09-18T10:30:00-04:00"));
        assert_eq!(event.time_zone, None);
        assert_eq!(event.location.as_deref(), Some("Room 4B"));
        assert_eq!(event.organizer.as_deref(), Some("Jane Doe"));
        assert_eq!(event.attendee_count, 1);
        assert!(event.recurring);
        assert_eq!(event.status.as_deref(), Some("CONFIRMED"));
    }

    fn times_of(ics: &str) -> (Option<String>, Option<String>, Option<String>) {
        let event = parse(ics.as_bytes()).unwrap().events.remove(0);
        (event.start, event.end, event.time_zone)
    }

    fn event_with(lines: &str) -> String {
        format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:zone@example.com\r\nSUMMARY:Zone check\r\n{lines}END:VEVENT\r\nEND:VCALENDAR\r\n")
    }

    #[test]
    fn converts_iana_and_windows_zone_names_to_exact_moments() {
        // Google and Apple send IANA names; Outlook and Exchange send Windows names.
        for zone in ["America/New_York", "Eastern Standard Time"] {
            assert_eq!(
                times_of(&event_with(&format!(
                    "DTSTART;TZID={zone}:20260918T093000\r\nDTEND;TZID={zone}:20260918T103000\r\n"
                ))),
                (
                    Some("2026-09-18T09:30:00-04:00".into()),
                    Some("2026-09-18T10:30:00-04:00".into()),
                    None
                ),
                "{zone}"
            );
        }
    }

    #[test]
    fn applies_the_zone_offset_in_effect_on_the_event_date() {
        assert_eq!(
            times_of(&event_with(
                "DTSTART;TZID=America/New_York:20261210T093000\r\n"
            ))
            .0
            .as_deref(),
            Some("2026-12-10T09:30:00-05:00")
        );
    }

    #[test]
    fn resolves_a_zone_defined_inside_the_file() {
        let ics = concat!(
            "BEGIN:VCALENDAR\r\nVERSION:2.0\r\n",
            "BEGIN:VTIMEZONE\r\nTZID:Office Time\r\nX-LIC-LOCATION:Europe/Berlin\r\n",
            "BEGIN:STANDARD\r\nDTSTART:19701025T030000\r\nTZOFFSETFROM:+0200\r\nTZOFFSETTO:+0100\r\nEND:STANDARD\r\n",
            "BEGIN:DAYLIGHT\r\nDTSTART:19700329T020000\r\nTZOFFSETFROM:+0100\r\nTZOFFSETTO:+0200\r\nEND:DAYLIGHT\r\n",
            "END:VTIMEZONE\r\n",
            "BEGIN:VEVENT\r\nUID:berlin@example.com\r\nSUMMARY:Standup\r\n",
            "DTSTART;TZID=Office Time:20260918T093000\r\nDTEND;TZID=Office Time:20260918T094500\r\n",
            "END:VEVENT\r\nEND:VCALENDAR\r\n",
        );
        assert_eq!(
            times_of(ics),
            (
                Some("2026-09-18T09:30:00+02:00".into()),
                Some("2026-09-18T09:45:00+02:00".into()),
                None
            )
        );
    }

    #[test]
    fn resolves_start_and_end_zones_independently() {
        assert_eq!(
            times_of(&event_with("DTSTART;TZID=America/New_York:20260918T090000\r\nDTEND;TZID=Europe/London:20260918T150000\r\n")),
            (Some("2026-09-18T09:00:00-04:00".into()), Some("2026-09-18T15:00:00+01:00".into()), None)
        );
    }

    #[test]
    fn keeps_wall_clock_time_and_reports_a_zone_it_cannot_resolve() {
        assert_eq!(
            times_of(&event_with("DTSTART;TZID=Olympus Mons Time:20260918T093000\r\nDTEND;TZID=Olympus Mons Time:20260918T103000\r\n")),
            (Some("2026-09-18T09:30:00".into()), Some("2026-09-18T10:30:00".into()), Some("Olympus Mons Time".into()))
        );
    }

    #[test]
    fn keeps_utc_floating_and_all_day_values_as_written() {
        assert_eq!(
            times_of(&event_with("DTSTART:20260918T133000Z\r\n"))
                .0
                .as_deref(),
            Some("2026-09-18T13:30:00Z")
        );
        assert_eq!(
            times_of(&event_with("DTSTART:20260918T093000\r\n")),
            (Some("2026-09-18T09:30:00".into()), None, None)
        );
        assert_eq!(
            times_of(&event_with(
                "DTSTART;VALUE=DATE;TZID=America/New_York:20260918\r\n"
            )),
            (Some("2026-09-18".into()), None, None)
        );
    }

    #[test]
    fn rejects_calendars_without_events() {
        assert_eq!(
            parse(b"BEGIN:VCALENDAR\r\nVERSION:2.0\r\nEND:VCALENDAR\r\n"),
            Err("Calendar attachment does not contain an event".into())
        );
    }

    #[test]
    fn normalizes_timed_and_all_day_google_events() {
        let events = normalize_events(
            vec![
                GoogleEvent {
                    recurring_event_id: None,
                    uid: None,
                    id: "timed".into(),
                    summary: Some("Planning".into()),
                    status: Some("confirmed".into()),
                    location: Some("Room 4B".into()),
                    description: Some("Review the roadmap".into()),
                    hangout_link: Some("https://meet.google.com/abc-defg-hij".into()),
                    conference_data: None,
                    created: None,
                    start: GoogleEventTime {
                        date: None,
                        date_time: Some("2026-09-18T09:30:00-07:00".into()),
                    },
                    end: GoogleEventTime {
                        date: None,
                        date_time: Some("2026-09-18T10:00:00-07:00".into()),
                    },
                    attendees: vec![
                        GoogleAttendee {
                            email: Some("work@example.com".into()),
                            display_name: None,
                            response_status: Some("needsAction".into()),
                            is_self: true,
                            resource: false,
                        },
                        GoogleAttendee {
                            email: Some("Jane@Example.com".into()),
                            display_name: None,
                            response_status: Some("accepted".into()),
                            is_self: false,
                            resource: false,
                        },
                        GoogleAttendee {
                            email: Some("bob@example.com".into()),
                            display_name: None,
                            response_status: Some("declined".into()),
                            is_self: false,
                            resource: false,
                        },
                        GoogleAttendee {
                            email: Some("kim@example.com".into()),
                            display_name: None,
                            response_status: Some("delegated".into()),
                            is_self: false,
                            resource: false,
                        },
                        GoogleAttendee {
                            email: Some("room-4b@resource.example.com".into()),
                            display_name: None,
                            response_status: Some("accepted".into()),
                            is_self: false,
                            resource: true,
                        },
                        GoogleAttendee {
                            email: None,
                            display_name: None,
                            response_status: None,
                            is_self: false,
                            resource: false,
                        },
                    ],
                    organizer: Some(GoogleAttendee {
                        email: Some("jane@example.com".into()),
                        display_name: None,
                        response_status: None,
                        is_self: false,
                        resource: false,
                    }),
                    extended_properties: None,
                    event_type: None,
                    working_location_properties: None,
                },
                GoogleEvent {
                    recurring_event_id: None,
                    uid: None,
                    id: "all-day".into(),
                    summary: None,
                    status: None,
                    location: None,
                    description: None,
                    hangout_link: None,
                    conference_data: None,
                    created: None,
                    start: GoogleEventTime {
                        date: Some("2026-09-18".into()),
                        date_time: None,
                    },
                    end: GoogleEventTime {
                        date: Some("2026-09-19".into()),
                        date_time: None,
                    },
                    attendees: Vec::new(),
                    organizer: None,
                    extended_properties: None,
                    event_type: None,
                    working_location_properties: None,
                },
            ],
            "work@example.com",
            "team@example.com",
            true,
        );

        assert_eq!(events.len(), 2);
        assert_eq!(events[0].id, "team@example.com:timed");
        assert_eq!(events[0].title, "Planning");
        assert!(!events[0].all_day);
        assert_eq!(events[0].location.as_deref(), Some("Room 4B"));
        assert_eq!(events[0].description.as_deref(), Some("Review the roadmap"));
        assert_eq!(
            events[0].conference_url.as_deref(),
            Some("https://meet.google.com/abc-defg-hij")
        );
        assert_eq!(
            events[0].attendees,
            vec!["jane@example.com", "bob@example.com", "kim@example.com"]
        );
        // The user's own and the room's RSVPs are left out, as are unknown statuses.
        assert_eq!(
            events[0].attendee_responses,
            BTreeMap::from([
                ("bob@example.com".to_string(), "declined".to_string()),
                ("jane@example.com".to_string(), "accepted".to_string())
            ])
        );
        assert_eq!(events[0].response_status.as_deref(), Some("needsAction"));
        assert!(events[0].can_respond);
        assert_eq!(events[0].calendar_id, "team@example.com");
        assert_eq!(events[1].title, "Untitled event");
        assert!(events[1].all_day);
        assert!(events[1].attendees.is_empty());
        assert!(events[1].attendee_responses.is_empty());
        assert_eq!(events[1].response_status, None);
        assert!(!events[1].can_respond);
        // An invitation and an event without a known organizer are not editable.
        assert!(!events[0].can_edit);
        assert!(!events[1].can_edit);
    }

    #[test]
    fn normalize_events_keeps_the_kind_of_entry_that_is_not_an_ordinary_event() {
        let entry = |id: &str, event_type: Option<&str>| -> GoogleEvent {
            let mut value = serde_json::json!({
                "id": id,
                "summary": "Office",
                "start": {"date": "2027-01-05"},
                "end": {"date": "2027-01-06"},
            });
            if let Some(event_type) = event_type {
                value["eventType"] = serde_json::json!(event_type);
            }
            if event_type == Some("workingLocation") {
                value["workingLocationProperties"] = serde_json::json!({"type": "officeLocation", "officeLocation": {"label": "HQ"}});
            }
            serde_json::from_value(value).unwrap()
        };
        let events = normalize_events(
            vec![
                entry("location", Some("workingLocation")),
                entry("away", Some("outOfOffice")),
                entry("ordinary", Some("default")),
                entry("unspecified", None),
            ],
            "work@example.com",
            "primary",
            true,
        );
        let kinds: Vec<_> = events
            .iter()
            .map(|event| event.event_type.as_deref())
            .collect();
        assert_eq!(
            kinds,
            vec![Some("workingLocation"), Some("outOfOffice"), None, None]
        );
    }

    #[test]
    fn normalize_events_names_the_kind_of_place_a_working_location_is() {
        let location = |id: &str, properties: serde_json::Value| -> GoogleEvent {
            serde_json::from_value(serde_json::json!({
                "id": id,
                "summary": id,
                "eventType": "workingLocation",
                "workingLocationProperties": properties,
                "start": {"date": "2027-01-05"},
                "end": {"date": "2027-01-06"},
            }))
            .unwrap()
        };
        let events = normalize_events(
            vec![
                location(
                    "home",
                    serde_json::json!({"type": "homeOffice", "homeOffice": {}}),
                ),
                location(
                    "office",
                    serde_json::json!({"type": "officeLocation", "officeLocation": {"label": "HQ"}}),
                ),
                location(
                    "custom",
                    serde_json::json!({"type": "customLocation", "customLocation": {"label": "Cafe"}}),
                ),
                location("unknown", serde_json::json!({"type": "spaceStation"})),
                location("unspecified", serde_json::json!({})),
            ],
            "work@example.com",
            "primary",
            true,
        );
        let kinds: Vec<_> = events
            .iter()
            .map(|event| event.working_location_type.as_deref())
            .collect();
        assert_eq!(
            kinds,
            vec![Some("home"), Some("office"), Some("custom"), None, None]
        );
        assert!(events
            .iter()
            .all(|event| event.event_type.as_deref() == Some("workingLocation")));
    }

    #[test]
    fn a_schedule_event_saved_before_event_types_reads_as_ordinary() {
        let event: ScheduleEvent = serde_json::from_value(serde_json::json!({
            "id": "standup", "accountId": "you@example.com", "calendarId": "work",
            "title": "Standup", "start": "2026-11-12T15:00:00Z", "end": "2026-11-12T15:15:00Z", "allDay": false,
            "attendees": [], "attendeeResponses": {}, "canRespond": false, "canEdit": true,
        }))
        .unwrap();
        assert_eq!(event.event_type, None);
        assert_eq!(event.working_location_type, None);
        assert_eq!(event.organizer, None);
    }

    fn organized_event(organizer_self: bool) -> GoogleEvent {
        serde_json::from_value(serde_json::json!({
            "id": "owned",
            "summary": "Planning",
            "start": {"dateTime": "2026-09-18T09:30:00-07:00"},
            "end": {"dateTime": "2026-09-18T10:00:00-07:00"},
            "organizer": {"email": "work@example.com", "self": organizer_self}
        }))
        .unwrap()
    }

    const WINDOW_MIN: &str = "2026-12-02T08:00:00Z";
    const WINDOW_MAX: &str = "2026-12-03T08:00:00Z";

    fn meeting(id: &str, overrides: serde_json::Value) -> GoogleEvent {
        let mut event = serde_json::json!({
            "id": id,
            "iCalUID": format!("{id}@google.com"),
            "summary": "Kickoff",
            "created": "2026-12-02T15:00:00.000Z",
            "start": {"dateTime": "2027-01-20T09:30:00-07:00"},
            "end": {"dateTime": "2027-01-20T10:00:00-07:00"},
            "organizer": {"email": "me@example.com", "self": true},
            "attendees": [
                {"email": "me@example.com", "self": true},
                {"email": "Ana@Example.com"}
            ]
        });
        for (key, value) in overrides.as_object().unwrap() {
            event[key] = value.clone();
        }
        serde_json::from_value(event).unwrap()
    }

    fn kept_ids(events: Vec<GoogleEvent>) -> Vec<String> {
        created_meetings(
            events,
            "me@example.com",
            "primary",
            true,
            WINDOW_MIN,
            WINDOW_MAX,
        )
        .into_iter()
        .map(|meeting| meeting.event.id.trim_start_matches("primary:").to_string())
        .collect()
    }

    #[test]
    fn a_meeting_created_in_the_window_counts_whatever_day_it_is_on() {
        let found = created_meetings(
            vec![meeting("future", serde_json::json!({}))],
            "me@example.com",
            "primary",
            true,
            WINDOW_MIN,
            WINDOW_MAX,
        );
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].created, "2026-12-02T15:00:00.000Z");
        assert_eq!(found[0].event.start, "2027-01-20T09:30:00-07:00");
        assert_eq!(found[0].event.attendees, ["ana@example.com"]);
        let json = serde_json::to_value(&found[0]).unwrap();
        assert_eq!(json["created"], "2026-12-02T15:00:00.000Z");
        assert_eq!(json["title"], "Kickoff");
    }

    #[test]
    fn creation_time_is_inclusive_at_the_start_and_exclusive_at_the_end() {
        let at = |id: &str, created: &str| meeting(id, serde_json::json!({"created": created}));
        assert_eq!(
            kept_ids(vec![
                at("before", "2026-12-02T07:59:59Z"),
                at("start", "2026-12-02T08:00:00Z"),
                at("last", "2026-12-03T07:59:59.999Z"),
                at("end", "2026-12-03T08:00:00Z"),
                at("offset", "2026-12-02T00:30:00-08:00"),
            ]),
            ["start", "last", "offset"]
        );
        assert!(kept_ids(vec![meeting("none", serde_json::json!({"created": null}))]).is_empty());
        assert!(kept_ids(vec![meeting("bad", serde_json::json!({"created": "soon"}))]).is_empty());
    }

    #[test]
    fn only_meetings_the_user_organizes_with_someone_else_count() {
        let events = vec![
            meeting(
                "invited",
                serde_json::json!({"organizer": {"email": "boss@example.com"}}),
            ),
            meeting("no-organizer", serde_json::json!({"organizer": null})),
            meeting("solo", serde_json::json!({"attendees": []})),
            meeting(
                "only-me",
                serde_json::json!({"attendees": [{"email": "me@example.com", "self": true}]}),
            ),
            meeting(
                "room",
                serde_json::json!({"attendees": [
                    {"email": "me@example.com", "self": true},
                    {"email": "room@resource.calendar.google.com", "resource": true}
                ]}),
            ),
            meeting("guest", serde_json::json!({})),
        ];
        assert_eq!(kept_ids(events), ["guest"]);
    }

    #[test]
    fn time_blocks_are_left_out_but_events_booked_from_an_email_count() {
        let tagged = |key: &str| serde_json::json!({"extendedProperties": {"private": {key: "x"}}});
        let events = vec![
            meeting("task-block", tagged(SOURCE_TASK_PROPERTY)),
            meeting("plan-block", tagged(SOURCE_PLAN_PROPERTY)),
            meeting("from-email", tagged(SOURCE_MESSAGE_PROPERTY)),
        ];
        assert_eq!(kept_ids(events), ["from-email"]);
    }

    #[test]
    fn cancelled_and_non_default_event_types_are_left_out() {
        let events = vec![
            meeting("cancelled", serde_json::json!({"status": "cancelled"})),
            meeting("focus", serde_json::json!({"eventType": "focusTime"})),
            meeting("ooo", serde_json::json!({"eventType": "outOfOffice"})),
            meeting("default", serde_json::json!({"eventType": "default"})),
            meeting("plain", serde_json::json!({})),
        ];
        assert_eq!(kept_ids(events), ["default", "plain"]);
    }

    #[test]
    fn a_new_recurring_series_counts_once_as_its_master() {
        let events = vec![
            meeting(
                "weekly",
                serde_json::json!({"recurrence": ["RRULE:FREQ=WEEKLY"]}),
            ),
            meeting(
                "weekly_20270127",
                serde_json::json!({"recurringEventId": "weekly"}),
            ),
        ];
        assert_eq!(kept_ids(events), ["weekly"]);
    }

    #[tokio::test]
    async fn created_event_queries_page_by_update_time_without_expanding_series() {
        use axum::{extract::Query, routing::get, Json, Router};
        use std::sync::{Arc, Mutex};
        let seen: Arc<Mutex<Vec<HashMap<String, String>>>> = Arc::new(Mutex::new(Vec::new()));
        let recorded = seen.clone();
        let page = move |Query(query): Query<HashMap<String, String>>| {
            let recorded = recorded.clone();
            async move {
                recorded.lock().unwrap().push(query.clone());
                let body = match query.get("pageToken").map(String::as_str) {
                    None => {
                        serde_json::json!({"accessRole": "owner", "items": [{"id": "a", "start": {"date": "2026-12-05"}, "end": {"date": "2026-12-06"}}], "nextPageToken": "second"})
                    }
                    Some("second") => {
                        serde_json::json!({"accessRole": "owner", "items": [{"id": "b", "start": {"date": "2026-12-05"}, "end": {"date": "2026-12-06"}}], "nextPageToken": "third"})
                    }
                    _ => {
                        serde_json::json!({"accessRole": "owner", "items": [{"id": "c", "start": {"date": "2026-12-05"}, "end": {"date": "2026-12-06"}}]})
                    }
                };
                Json(body)
            }
        };
        let (origin, server) =
            crate::test_util::serve(Router::new().route("/events", get(page))).await;
        let url = url::Url::parse(&format!("{origin}/events")).unwrap();
        let (events, writable) = fetch_updated_pages(
            &calendar_client().unwrap(),
            "test-token",
            url,
            WINDOW_MIN,
            "America/Denver",
        )
        .await
        .unwrap();
        server.abort();
        assert_eq!(
            events
                .iter()
                .map(|event| event.id.as_str())
                .collect::<Vec<_>>(),
            ["a", "b", "c"]
        );
        assert!(writable);
        let queries = seen.lock().unwrap();
        assert_eq!(queries.len(), 3);
        for query in queries.iter() {
            assert_eq!(query["updatedMin"], WINDOW_MIN);
            assert_eq!(query["singleEvents"], "false");
            assert_eq!(query["showDeleted"], "false");
            assert_eq!(query["timeZone"], "America/Denver");
            assert_eq!(query["maxResults"], MAX_SCHEDULE_EVENTS.to_string());
            assert!(!query.contains_key("orderBy"));
            assert!(!query.contains_key("timeMin"));
        }
        assert_eq!(queries[1]["pageToken"], "second");
        assert_eq!(queries[2]["pageToken"], "third");
    }

    #[tokio::test]
    async fn deleted_and_cancelled_stubs_do_not_fail_the_page() {
        use axum::{routing::get, Json, Router};
        let page = || async {
            Json(serde_json::json!({"accessRole": "owner", "items": [
                {"kind": "calendar#event", "etag": "\"1\"", "id": "gone", "status": "cancelled"},
                {"kind": "calendar#event", "id": "weekly_20270127", "status": "cancelled",
                 "recurringEventId": "weekly", "originalStartTime": {"dateTime": "2027-01-27T09:30:00-07:00"}},
                {"id": "real", "start": {"date": "2026-12-05"}, "end": {"date": "2026-12-06"}}
            ]}))
        };
        let (origin, server) =
            crate::test_util::serve(Router::new().route("/events", get(page))).await;
        let url = url::Url::parse(&format!("{origin}/events")).unwrap();
        let (events, writable) =
            fetch_updated_pages(&calendar_client().unwrap(), "t", url, WINDOW_MIN, "UTC")
                .await
                .unwrap();
        server.abort();
        assert_eq!(
            events
                .iter()
                .map(|event| event.id.as_str())
                .collect::<Vec<_>>(),
            ["real"]
        );
        assert!(writable);
    }

    #[test]
    fn created_times_stay_paired_when_an_earlier_event_is_dropped() {
        let broken = meeting(
            "broken",
            serde_json::json!({"created": "2026-12-02T09:00:00Z", "start": {}}),
        );
        let first = meeting(
            "first",
            serde_json::json!({"created": "2026-12-02T10:00:00Z"}),
        );
        let second = meeting(
            "second",
            serde_json::json!({"created": "2026-12-02T11:00:00Z"}),
        );
        let found = created_meetings(
            vec![broken, first, second],
            "me@example.com",
            "primary",
            true,
            WINDOW_MIN,
            WINDOW_MAX,
        );
        let pairs: Vec<_> = found
            .iter()
            .map(|m| (m.event.id.as_str(), m.created.as_str()))
            .collect();
        assert_eq!(
            pairs,
            [
                ("primary:first", "2026-12-02T10:00:00Z"),
                ("primary:second", "2026-12-02T11:00:00Z")
            ]
        );
    }

    #[test]
    fn google_display_names_are_kept_for_guests_and_blank_ones_ignored() {
        let found = created_meetings(
            vec![meeting(
                "named",
                serde_json::json!({
                    "organizer": {"email": "me@example.com", "self": true, "displayName": "Me"},
                    "attendees": [
                        {"email": "me@example.com", "self": true, "displayName": "Me"},
                        {"email": "Ana@Example.com", "displayName": "  Ana Diaz "},
                        {"email": "blank@example.com", "displayName": "   "},
                        {"email": "plain@example.com"}
                    ]
                }),
            )],
            "me@example.com",
            "primary",
            true,
            WINDOW_MIN,
            WINDOW_MAX,
        );
        assert_eq!(found[0].event.attendee_names.len(), 1);
        assert_eq!(found[0].event.attendee_names["ana@example.com"], "Ana Diaz");
        let json = serde_json::to_value(&found[0]).unwrap();
        assert_eq!(json["attendeeNames"]["ana@example.com"], "Ana Diaz");
    }

    #[test]
    fn guest_names_come_from_google_then_contacts_and_unknown_guests_get_none() {
        let mut found = created_meetings(
            vec![meeting(
                "names",
                serde_json::json!({"attendees": [
                    {"email": "me@example.com", "self": true},
                    {"email": "ana@example.com", "displayName": "Ana (Google)"},
                    {"email": "ben@example.com", "displayName": " "},
                    {"email": "cy@example.com"},
                    {"email": "stranger@example.com"}
                ]}),
            )],
            "me@example.com",
            "primary",
            true,
            WINDOW_MIN,
            WINDOW_MAX,
        );
        let contacts: HashMap<String, String> = [
            ("ana@example.com", "Ana (Contacts)"),
            ("ben@example.com", "Ben Contact"),
            ("cy@example.com", "Cy Contact"),
        ]
        .into_iter()
        .map(|(email, name)| (email.to_string(), name.to_string()))
        .collect();
        fill_attendee_names(&mut found, &contacts);
        let names = &found[0].event.attendee_names;
        assert_eq!(names["ana@example.com"], "Ana (Google)");
        assert_eq!(names["ben@example.com"], "Ben Contact");
        assert_eq!(names["cy@example.com"], "Cy Contact");
        assert!(!names.contains_key("stranger@example.com"));
        assert!(!names.contains_key("me@example.com"));
    }

    #[tokio::test]
    async fn created_event_paging_stops_at_the_page_cap() {
        use axum::{extract::Query, routing::get, Json, Router};
        let counter = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let hits = counter.clone();
        let endless = move |Query(query): Query<HashMap<String, String>>| {
            let hits = hits.clone();
            async move {
                hits.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let repeated = query.get("pageToken").is_some_and(|token| token == "same");
                let next = if repeated {
                    "same".to_string()
                } else {
                    format!("t{}", hits.load(std::sync::atomic::Ordering::SeqCst))
                };
                Json(serde_json::json!({"items": [], "nextPageToken": next}))
            }
        };
        let (origin, server) =
            crate::test_util::serve(Router::new().route("/events", get(endless))).await;
        let url = url::Url::parse(&format!("{origin}/events")).unwrap();
        let result =
            fetch_updated_pages(&calendar_client().unwrap(), "t", url, WINDOW_MIN, "UTC").await;
        server.abort();
        assert!(result.is_ok());
        assert_eq!(
            counter.load(std::sync::atomic::Ordering::SeqCst),
            MAX_CREATED_EVENT_PAGES
        );
    }

    #[test]
    fn only_self_organized_events_on_writable_calendars_are_editable() {
        let editable = |organizer_self, writable| {
            normalize_events(
                vec![organized_event(organizer_self)],
                "work@example.com",
                "primary",
                writable,
            )[0]
            .can_edit
        };
        assert!(editable(true, true));
        assert!(!editable(true, false));
        assert!(!editable(false, true));
        assert!(!editable(false, false));
    }

    #[test]
    fn events_list_access_role_controls_editability() {
        let list: GoogleEvents =
            serde_json::from_value(serde_json::json!({ "accessRole": "reader", "items": [] }))
                .unwrap();
        assert!(!writable_access_role(&list.access_role));
        let list: GoogleEvents =
            serde_json::from_value(serde_json::json!({ "accessRole": "writer" })).unwrap();
        assert!(writable_access_role(&list.access_role));
        let list: GoogleEvents = serde_json::from_value(serde_json::json!({})).unwrap();
        assert!(!writable_access_role(&list.access_role));
    }

    #[test]
    fn schedule_preserves_invitation_uids_across_recurring_instances_and_calendar_copies() {
        let resource = |id: &str, uid: Option<&str>| {
            serde_json::json!({
                "id": id, "iCalUID": uid, "summary": "Monthly call",
                "start": { "dateTime": "2030-01-08T18:00:00Z" },
                "end": { "dateTime": "2030-01-08T20:00:00Z" }
            })
        };
        let uid = "monthly-call@example.com";
        let lookup: GoogleEvents = serde_json::from_value(serde_json::json!({
            "items": [resource("series", Some(uid))]
        }))
        .unwrap();
        let invitation = invitation_from(lookup, "me@example.com").unwrap();
        let schedule = normalize_events(
            vec![
                serde_json::from_value(resource("series_20300108T180000Z", Some(uid))).unwrap(),
                serde_json::from_value(resource("copy", Some(uid))).unwrap(),
                serde_json::from_value(resource("unrelated", None)).unwrap(),
            ],
            "other@example.com",
            "shared",
            false,
        );
        assert_eq!(invitation.uid.as_deref(), Some(uid));
        for event in &schedule[..2] {
            assert_ne!(event.id, invitation.id);
            assert_eq!(event.uid, invitation.uid);
            assert_eq!(serde_json::to_value(event).unwrap()["uid"], uid);
        }
        assert_eq!(schedule[2].uid, None);
    }

    #[tokio::test]
    async fn a_hidden_invitation_can_be_found_and_answered_on_the_primary_calendar() {
        use axum::{extract::Query, routing::get, Json, Router};
        async fn page(
            Query(query): Query<std::collections::HashMap<String, String>>,
        ) -> Json<serde_json::Value> {
            let items = if query.get("iCalUID").map(String::as_str) == Some("review@example.com")
                && query.get("showHiddenInvitations").map(String::as_str) == Some("true")
            {
                vec![serde_json::json!({
                    "id": "evt123",
                    "iCalUID": "review@example.com",
                    "summary": "Launch review",
                    "start": { "dateTime": "2026-10-12T15:00:00Z" },
                    "end": { "dateTime": "2026-10-12T16:00:00Z" },
                    "organizer": { "email": "lead@example.com" },
                    "attendees": [
                        { "email": "lead@example.com", "responseStatus": "accepted" },
                        { "email": "me@example.com", "self": true, "responseStatus": "needsAction" }
                    ]
                })]
            } else {
                Vec::new()
            };
            Json(serde_json::json!({ "accessRole": "owner", "items": items }))
        }
        let (origin, server) =
            crate::test_util::serve(Router::new().route("/events", get(page))).await;
        let event = fetch_invitation(
            &calendar_client().unwrap(),
            "test-token",
            url::Url::parse(&format!("{origin}/events")).unwrap(),
            "me@example.com",
            "review@example.com",
        )
        .await
        .unwrap()
        .unwrap();
        server.abort();
        assert_eq!(event.calendar_id, "me@example.com");
        assert_eq!(google_event_id(&event.calendar_id, &event.id), Ok("evt123"));
        assert_eq!(event.response_status.as_deref(), Some("needsAction"));
        assert!(event.can_respond);
        assert!(!event.can_edit);
    }

    #[test]
    fn a_cancelled_or_missing_invitation_is_not_found() {
        let missing: GoogleEvents =
            serde_json::from_value(serde_json::json!({ "accessRole": "owner", "items": [] }))
                .unwrap();
        assert!(invitation_from(missing, "me@example.com").is_none());
        let cancelled: GoogleEvents = serde_json::from_value(serde_json::json!({
            "accessRole": "owner",
            "items": [{ "id": "gone", "status": "cancelled", "start": { "date": "2026-10-12" }, "end": { "date": "2026-10-13" } }]
        })).unwrap();
        assert!(invitation_from(cancelled, "me@example.com").is_none());
    }

    #[test]
    fn recognizes_only_events_this_calendar_organizes() {
        assert!(organized_by_self(
            &serde_json::json!({ "organizer": { "email": "me@example.com", "self": true } })
        ));
        assert!(!organized_by_self(
            &serde_json::json!({ "organizer": { "email": "boss@example.com" } })
        ));
        assert!(!organized_by_self(
            &serde_json::json!({ "organizer": { "self": "true" } })
        ));
        assert!(!organized_by_self(&serde_json::json!({})));
    }

    #[test]
    fn schedule_ids_must_belong_to_the_named_calendar() {
        assert_eq!(google_event_id("primary", "primary:abc"), Ok("abc"));
        assert!(google_event_id("primary", "other:abc").is_err());
        assert!(google_event_id("primary", "primary:").is_err());
    }

    #[test]
    fn attendee_merge_keeps_rsvps_owner_and_rooms_and_invites_new_people() {
        let current = vec![
            serde_json::json!({ "email": "me@example.com", "self": true, "organizer": true, "responseStatus": "accepted" }),
            serde_json::json!({ "email": "Jane@Example.com", "responseStatus": "accepted", "comment": "See you" }),
            serde_json::json!({ "email": "removed@example.com", "responseStatus": "declined" }),
            serde_json::json!({ "email": "room@resource.example.com", "resource": true, "responseStatus": "accepted" }),
        ];
        let merged = merged_attendees(
            &current,
            &["jane@example.com".into(), " New@Example.com ".into()],
        );
        assert_eq!(
            merged,
            vec![
                current[0].clone(),
                current[1].clone(),
                current[3].clone(),
                serde_json::json!({ "email": "new@example.com" }),
            ]
        );
        assert!(merged_attendees(&[], &[]).is_empty());
    }

    fn update_request(all_day: bool) -> UpdateCalendarEventRequest {
        UpdateCalendarEventRequest {
            account_id: "work@example.com".into(),
            calendar_id: "primary".into(),
            event_id: "primary:owned".into(),
            title: " Planning ".into(),
            start: if all_day {
                "2026-09-18".into()
            } else {
                "2026-09-18T09:00:00Z".into()
            },
            end: if all_day {
                "2026-09-19".into()
            } else {
                "2026-09-18T10:00:00Z".into()
            },
            all_day,
            location: " Room 4B ".into(),
            description: " Agenda ".into(),
            attendees: vec!["jane@example.com".into()],
            scope: Default::default(),
        }
    }

    fn create_request(all_day: bool, location: &str) -> CreateCalendarEventRequest {
        CreateCalendarEventRequest {
            account_id: "work@example.com".into(),
            calendar_id: "primary".into(),
            title: " Bonfire ".into(),
            start: if all_day {
                "2026-11-07".into()
            } else {
                "2026-10-17T18:45:00-04:00".into()
            },
            end: if all_day {
                "2026-11-08".into()
            } else {
                "2026-10-17T20:45:00-04:00".into()
            },
            all_day,
            location: location.into(),
            description: " From the email ".into(),
            attendees: Vec::new(),
            source_message_id: None,
            source_task_id: None,
            source_plan_key: None,
        }
    }

    #[test]
    fn create_body_sends_one_time_kind_and_an_optional_location() {
        let timed =
            serde_json::to_value(create_body(&create_request(false, " 224 Fairoaks St "))).unwrap();
        assert_eq!(timed["summary"], "Bonfire");
        assert_eq!(timed["location"], "224 Fairoaks St");
        assert_eq!(
            timed["start"],
            serde_json::json!({ "dateTime": "2026-10-17T18:45:00-04:00" })
        );
        assert_eq!(
            timed["end"],
            serde_json::json!({ "dateTime": "2026-10-17T20:45:00-04:00" })
        );
        let all_day = serde_json::to_value(create_body(&create_request(true, " "))).unwrap();
        assert_eq!(
            all_day["start"],
            serde_json::json!({ "date": "2026-11-07" })
        );
        assert_eq!(all_day["end"], serde_json::json!({ "date": "2026-11-08" }));
        assert!(all_day.get("location").is_none());
    }

    #[test]
    fn create_body_tags_the_source_email_privately_within_googles_limit() {
        let tagged = |id: Option<&str>| {
            let request = CreateCalendarEventRequest {
                source_message_id: id.map(str::to_string),
                ..create_request(false, "")
            };
            serde_json::to_value(create_body(&request))
                .unwrap()
                .get("extendedProperties")
                .cloned()
        };
        assert_eq!(
            tagged(Some(" message-1 ")),
            Some(serde_json::json!({ "private": { "threestrandsSourceMessage": "message-1" } }))
        );
        assert_eq!(tagged(None), None);
        assert_eq!(tagged(Some("  ")), None);
        let at_limit = "m".repeat(MAX_EXTENDED_PROPERTY_VALUE_BYTES);
        assert!(tagged(Some(&at_limit)).is_some());
        assert!(tagged(Some(&format!("{at_limit}m"))).is_none());
        assert!(tagged(Some(&"m".repeat(MAX_EXTENDED_PROPERTY_VALUE_BYTES - 1))).is_some());
    }

    #[test]
    fn create_body_tags_the_booked_task_privately_beside_the_source_email() {
        let tags = |message: Option<&str>, task: Option<&str>| {
            let request = CreateCalendarEventRequest {
                source_message_id: message.map(str::to_string),
                source_task_id: task.map(str::to_string),
                ..create_request(false, "")
            };
            serde_json::to_value(create_body(&request))
                .unwrap()
                .get("extendedProperties")
                .cloned()
        };
        assert_eq!(
            tags(None, Some(" task-1 ")),
            Some(serde_json::json!({ "private": { "threestrandsSourceTask": "task-1" } }))
        );
        assert_eq!(
            tags(Some("message-1"), Some("task-1")),
            Some(
                serde_json::json!({ "private": { "threestrandsSourceMessage": "message-1", "threestrandsSourceTask": "task-1" } })
            ),
        );
        // A tag Google could not store is left off without dropping the other.
        let too_long = "t".repeat(MAX_EXTENDED_PROPERTY_VALUE_BYTES + 1);
        assert_eq!(
            tags(Some("message-1"), Some(&too_long)),
            Some(serde_json::json!({ "private": { "threestrandsSourceMessage": "message-1" } }))
        );
        assert_eq!(tags(None, Some(" ")), None);
        // A note task is booked under its Tasks id, note id and marker id.
        assert_eq!(
            tags(
                None,
                Some("note:daily:2026-11-16:2f0c6f5e-0a7b-4c1e-9d55-3a1f0e2b7c11")
            ),
            Some(
                serde_json::json!({ "private": { "threestrandsSourceTask": "note:daily:2026-11-16:2f0c6f5e-0a7b-4c1e-9d55-3a1f0e2b7c11" } })
            )
        );
    }

    #[test]
    fn reads_the_source_email_tag_and_ignores_other_properties() {
        let event = |properties: serde_json::Value| -> Option<String> {
            let event: GoogleEvent = serde_json::from_value(serde_json::json!({
                "id": "tagged", "summary": "Bonfire",
                "start": {"dateTime": "2026-10-17T18:45:00-04:00"}, "end": {"dateTime": "2026-10-17T20:45:00-04:00"},
                "extendedProperties": properties,
            })).unwrap();
            normalize_events(vec![event], "work@example.com", "primary", true)
                .remove(0)
                .source_message_id
        };
        assert_eq!(event(serde_json::json!({ "private": { "threestrandsSourceMessage": "imap:work@example.com:abc" } })).as_deref(), Some("imap:work@example.com:abc"));
        // Shared properties are visible to every guest; only the private one counts.
        assert_eq!(
            event(serde_json::json!({ "shared": { "threestrandsSourceMessage": "message-1" } })),
            None
        );
        assert_eq!(
            event(serde_json::json!({ "private": { "otherApp": "message-1" } })),
            None
        );
        assert_eq!(
            event(serde_json::json!({ "private": { "threestrandsSourceMessage": " " } })),
            None
        );
        assert!(normalize_events(
            vec![organized_event(true)],
            "work@example.com",
            "primary",
            true
        )[0]
        .source_message_id
        .is_none());
    }

    #[test]
    fn planning_source_tags_round_trip_privately_and_old_cached_events_still_load() {
        let key = "v1:contact:pat@example.org";
        let mut request = create_request(false, "");
        request.source_plan_key = Some(format!(" {key} "));
        let body = serde_json::to_value(create_body(&request)).unwrap();
        assert_eq!(
            body["extendedProperties"]["private"][SOURCE_PLAN_PROPERTY],
            key
        );
        for (scope, expected) in [("private", Some(key)), ("shared", None)] {
            let event: GoogleEvent = serde_json::from_value(serde_json::json!({
                "id": "check-in", "summary": "Check in with Pat",
                "start": {"dateTime": "2026-11-17T14:00:00Z"},
                "end": {"dateTime": "2026-11-17T14:30:00Z"},
                "extendedProperties": {scope: {SOURCE_PLAN_PROPERTY: key}}
            }))
            .unwrap();
            let normalized =
                normalize_events(vec![event], "work@example.com", "primary", true).remove(0);
            assert_eq!(normalized.source_plan_key.as_deref(), expected);
            assert!(normalized.source_task_id.is_none());
            let mut cached = serde_json::to_value(normalized).unwrap();
            cached.as_object_mut().unwrap().remove("sourcePlanKey");
            let previous: ScheduleEvent = serde_json::from_value(cached).unwrap();
            assert!(previous.source_plan_key.is_none());
        }
        for length in [
            MAX_EXTENDED_PROPERTY_VALUE_BYTES - 1,
            MAX_EXTENDED_PROPERTY_VALUE_BYTES,
            MAX_EXTENDED_PROPERTY_VALUE_BYTES + 1,
        ] {
            request.source_plan_key = Some("k".repeat(length));
            let body = serde_json::to_value(create_body(&request)).unwrap();
            assert_eq!(
                body.get("extendedProperties").is_some(),
                length <= MAX_EXTENDED_PROPERTY_VALUE_BYTES
            );
        }
    }

    #[test]
    fn reads_the_booked_task_tag_only_from_private_properties() {
        let task = |properties: serde_json::Value| -> Option<String> {
            let event: GoogleEvent = serde_json::from_value(serde_json::json!({
                "id": "booked", "summary": "Write proposal",
                "start": {"dateTime": "2026-10-27T14:00:00-04:00"}, "end": {"dateTime": "2026-10-27T14:30:00-04:00"},
                "extendedProperties": properties,
            })).unwrap();
            normalize_events(vec![event], "work@example.com", "primary", true)
                .remove(0)
                .source_task_id
        };
        assert_eq!(
            task(serde_json::json!({ "private": { "threestrandsSourceTask": "task-1" } }))
                .as_deref(),
            Some("task-1")
        );
        assert_eq!(
            task(serde_json::json!({ "shared": { "threestrandsSourceTask": "task-1" } })),
            None
        );
        assert_eq!(
            task(serde_json::json!({ "private": { "threestrandsSourceTask": "  " } })),
            None
        );
        assert_eq!(
            task(serde_json::json!({ "private": { "threestrandsSourceMessage": "message-1" } })),
            None
        );
        assert_eq!(
            task(serde_json::json!({ "private": { "threestrandsSourceTask": "note:daily:2026-11-16:m1" } }))
                .as_deref(),
            Some("note:daily:2026-11-16:m1")
        );
    }

    #[test]
    fn update_patch_sets_fields_and_clears_the_other_time_kind() {
        let current = serde_json::json!({ "attendees": [{ "email": "jane@example.com", "responseStatus": "accepted" }] });
        let timed = update_patch(&update_request(false), &current);
        assert_eq!(timed["summary"], "Planning");
        assert_eq!(timed["location"], "Room 4B");
        assert_eq!(timed["description"], "Agenda");
        assert_eq!(
            timed["start"],
            serde_json::json!({ "dateTime": "2026-09-18T09:00:00Z", "date": null })
        );
        assert_eq!(
            timed["end"],
            serde_json::json!({ "dateTime": "2026-09-18T10:00:00Z", "date": null })
        );
        assert_eq!(
            timed["attendees"],
            serde_json::json!([{ "email": "jane@example.com", "responseStatus": "accepted" }])
        );
        let all_day = update_patch(&update_request(true), &serde_json::json!({}));
        assert_eq!(
            all_day["start"],
            serde_json::json!({ "date": "2026-09-18", "dateTime": null })
        );
        assert_eq!(
            all_day["end"],
            serde_json::json!({ "date": "2026-09-19", "dateTime": null })
        );
        assert_eq!(
            all_day["attendees"],
            serde_json::json!([{ "email": "jane@example.com" }])
        );
    }

    fn series_request() -> UpdateCalendarEventRequest {
        let mut request = update_request(false);
        request.scope = EventChangeScope::Series;
        request.event_id = "primary:instance-1".into();
        request.start = "2026-07-06T10:00:00-06:00".into();
        request.end = "2026-07-06T11:00:00-06:00".into();
        request.attendees = vec!["jane@example.com".into(), "new@example.com".into()];
        request
    }

    fn denver_master() -> serde_json::Value {
        serde_json::json!({
            "id": "master-1", "summary": "Planning",
            "organizer": {"email": "work@example.com", "self": true},
            "attendees": [
                {"email": "work@example.com", "self": true, "responseStatus": "accepted"},
                {"email": "jane@example.com", "responseStatus": "accepted"}
            ],
            "start": {"dateTime": "2026-01-05T09:30:00-07:00", "timeZone": "America/Denver"},
            "end": {"dateTime": "2026-01-05T10:00:00-07:00", "timeZone": "America/Denver"}
        })
    }

    fn denver_instance() -> serde_json::Value {
        serde_json::json!({
            "id": "instance-1", "summary": "Planning",
            "organizer": {"email": "work@example.com", "self": true},
            "attendees": [{"email": "work@example.com", "self": true}],
            "recurringEventId": "master-1",
            "originalStartTime": {"dateTime": "2026-07-06T09:30:00-06:00", "timeZone": "America/Denver"},
            "start": {"dateTime": "2026-07-06T09:30:00-06:00", "timeZone": "America/Denver"},
            "end": {"dateTime": "2026-07-06T10:30:00-06:00", "timeZone": "America/Denver"}
        })
    }

    #[test]
    fn series_patch_reads_a_utc_request_as_wall_clock_time_in_the_series_zone() {
        // The edit dialog sends UTC. 10:00 in Denver in July is 16:00Z, and
        // 17:30 in Denver is 23:30Z, still the same Denver day though the
        // instance's date in UTC differs at the evening end.
        let mut request = series_request();
        request.start = "2026-07-08T16:00:00.000Z".into();
        request.end = "2026-07-08T17:00:00.000Z".into();
        let patch = series_update_patch(&request, &denver_instance(), &denver_master()).unwrap();
        assert_eq!(
            patch["start"],
            serde_json::json!({"dateTime": "2026-01-07T10:00:00-07:00", "date": null, "timeZone": "America/Denver"})
        );
        assert_eq!(
            patch["end"],
            serde_json::json!({"dateTime": "2026-01-07T11:00:00-07:00", "date": null, "timeZone": "America/Denver"})
        );

        let mut evening = series_request();
        evening.start = "2026-07-06T23:30:00Z".into();
        evening.end = "2026-07-07T00:30:00Z".into();
        let patch = series_update_patch(&evening, &denver_instance(), &denver_master()).unwrap();
        assert_eq!(
            patch["start"],
            serde_json::json!({"dateTime": "2026-01-05T17:30:00-07:00", "date": null, "timeZone": "America/Denver"})
        );
    }

    #[test]
    fn series_patch_applies_wall_clock_date_time_and_duration_to_the_master() {
        // The January master is on standard time (-07:00), the July instance
        // on daylight time (-06:00); moving it two days later and an hour
        // later must move the master two days and to 10:00 wall-clock.
        let mut request = series_request();
        request.start = "2026-07-08T10:00:00-06:00".into();
        request.end = "2026-07-08T11:00:00-06:00".into();
        let patch = series_update_patch(&request, &denver_instance(), &denver_master()).unwrap();
        assert_eq!(patch["summary"], "Planning");
        assert_eq!(
            patch["start"],
            serde_json::json!({"dateTime": "2026-01-07T10:00:00-07:00", "date": null, "timeZone": "America/Denver"})
        );
        assert_eq!(
            patch["end"],
            serde_json::json!({"dateTime": "2026-01-07T11:00:00-07:00", "date": null, "timeZone": "America/Denver"})
        );
        // Attendees merge against the master's list, keeping Jane's RSVP
        // even though the instance copy Google returned did not list her.
        assert_eq!(
            patch["attendees"],
            serde_json::json!([
                {"email": "work@example.com", "self": true, "responseStatus": "accepted"},
                {"email": "jane@example.com", "responseStatus": "accepted"},
                {"email": "new@example.com"}
            ])
        );
    }

    #[test]
    fn series_patch_uses_the_masters_offset_when_it_has_no_time_zone() {
        let master = serde_json::json!({
            "id": "master-1",
            "start": {"dateTime": "2026-01-05T09:30:00-07:00"},
            "end": {"dateTime": "2026-01-05T10:00:00-07:00"}
        });
        // With no named zone there is no daylight saving to follow: the UTC
        // request is read at the master's fixed offset (17:00Z is 10:00 at -07:00).
        let mut request = series_request();
        request.start = "2026-07-06T17:00:00Z".into();
        request.end = "2026-07-06T18:00:00Z".into();
        let patch = series_update_patch(&request, &denver_instance(), &master).unwrap();
        assert_eq!(
            patch["start"],
            serde_json::json!({"dateTime": "2026-01-05T10:00:00-07:00", "date": null})
        );
        assert_eq!(
            patch["end"],
            serde_json::json!({"dateTime": "2026-01-05T11:00:00-07:00", "date": null})
        );
        assert!(patch["start"].get("timeZone").is_none());
        assert!(patch["end"].get("timeZone").is_none());
    }

    #[test]
    fn series_patch_shifts_an_all_day_series_by_whole_days() {
        let mut request = update_request(true);
        request.scope = EventChangeScope::Series;
        request.start = "2026-07-08".into();
        request.end = "2026-07-10".into();
        let instance = serde_json::json!({
            "id": "instance-1", "recurringEventId": "master-1",
            "originalStartTime": {"date": "2026-07-06"}
        });
        let master = serde_json::json!({
            "id": "master-1",
            "start": {"date": "2026-01-05"}, "end": {"date": "2026-01-07"}
        });
        let patch = series_update_patch(&request, &instance, &master).unwrap();
        assert_eq!(
            patch["start"],
            serde_json::json!({"date": "2026-01-07", "dateTime": null})
        );
        assert_eq!(
            patch["end"],
            serde_json::json!({"date": "2026-01-09", "dateTime": null})
        );
    }

    #[test]
    fn series_patch_refuses_timed_all_day_switches_and_missing_series_data() {
        let mut all_day_request = update_request(true);
        all_day_request.scope = EventChangeScope::Series;
        assert_eq!(
            series_update_patch(&all_day_request, &denver_instance(), &denver_master())
                .unwrap_err(),
            SERIES_TIME_SWITCH
        );
        let all_day_instance = serde_json::json!({
            "id": "instance-1", "recurringEventId": "master-1",
            "originalStartTime": {"date": "2026-07-06"}
        });
        let all_day_master = serde_json::json!({
            "id": "master-1",
            "start": {"date": "2026-01-05"}, "end": {"date": "2026-01-06"}
        });
        assert_eq!(
            series_update_patch(&series_request(), &all_day_instance, &all_day_master).unwrap_err(),
            SERIES_TIME_SWITCH
        );
        let without_original = serde_json::json!({
            "id": "instance-1", "recurringEventId": "master-1"
        });
        assert_eq!(
            series_update_patch(&series_request(), &without_original, &denver_master())
                .unwrap_err(),
            DOES_NOT_REPEAT
        );
    }

    #[test]
    fn update_requests_without_a_scope_mean_the_one_instance() {
        let base = serde_json::json!({
            "accountId": "work@example.com", "calendarId": "primary",
            "eventId": "primary:owned", "title": "Planning",
            "start": "2026-09-18T09:00:00Z", "end": "2026-09-18T10:00:00Z",
            "allDay": false, "location": "", "description": "", "attendees": []
        });
        let omitted: UpdateCalendarEventRequest = serde_json::from_value(base.clone()).unwrap();
        assert_eq!(omitted.scope, EventChangeScope::Instance);
        let mut series_value = base.clone();
        series_value["scope"] = serde_json::json!("series");
        let series: UpdateCalendarEventRequest = serde_json::from_value(series_value).unwrap();
        assert_eq!(series.scope, EventChangeScope::Series);
        let mut instance_value = base;
        instance_value["scope"] = serde_json::json!("instance");
        let instance: UpdateCalendarEventRequest = serde_json::from_value(instance_value).unwrap();
        assert_eq!(instance.scope, EventChangeScope::Instance);
    }

    type SeriesRecorded = std::sync::Arc<
        std::sync::Mutex<
            Vec<(
                String,
                String,
                HashMap<String, String>,
                Option<serde_json::Value>,
            )>,
        >,
    >;

    struct SeriesMock {
        instance: serde_json::Value,
        master: serde_json::Value,
        recorded: SeriesRecorded,
    }

    async fn series_instance_get(
        axum::extract::State(mock): axum::extract::State<std::sync::Arc<SeriesMock>>,
    ) -> axum::Json<serde_json::Value> {
        mock.recorded.lock().unwrap().push((
            "GET".into(),
            "instance-1".into(),
            HashMap::new(),
            None,
        ));
        axum::Json(mock.instance.clone())
    }

    async fn series_master_get(
        axum::extract::State(mock): axum::extract::State<std::sync::Arc<SeriesMock>>,
    ) -> axum::Json<serde_json::Value> {
        mock.recorded
            .lock()
            .unwrap()
            .push(("GET".into(), "master-1".into(), HashMap::new(), None));
        axum::Json(mock.master.clone())
    }

    async fn series_master_patch(
        axum::extract::State(mock): axum::extract::State<std::sync::Arc<SeriesMock>>,
        axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>,
        axum::Json(body): axum::Json<serde_json::Value>,
    ) -> axum::Json<serde_json::Value> {
        mock.recorded.lock().unwrap().push((
            "PATCH".into(),
            "master-1".into(),
            query,
            Some(body.clone()),
        ));
        axum::Json(serde_json::json!({
            "id": "master-1",
            "summary": body.get("summary").cloned().unwrap_or(serde_json::Value::Null),
            "organizer": {"email": "work@example.com", "self": true},
            "attendees": body.get("attendees").cloned().unwrap_or(serde_json::json!([])),
            "start": body.get("start").cloned().unwrap_or(serde_json::json!({})),
            "end": body.get("end").cloned().unwrap_or(serde_json::json!({}))
        }))
    }

    async fn series_instance_delete(
        axum::extract::State(mock): axum::extract::State<std::sync::Arc<SeriesMock>>,
        axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>,
    ) -> axum::http::StatusCode {
        mock.recorded
            .lock()
            .unwrap()
            .push(("DELETE".into(), "instance-1".into(), query, None));
        axum::http::StatusCode::NO_CONTENT
    }

    async fn series_master_delete(
        axum::extract::State(mock): axum::extract::State<std::sync::Arc<SeriesMock>>,
        axum::extract::Query(query): axum::extract::Query<HashMap<String, String>>,
    ) -> axum::http::StatusCode {
        mock.recorded
            .lock()
            .unwrap()
            .push(("DELETE".into(), "master-1".into(), query, None));
        axum::http::StatusCode::NO_CONTENT
    }

    async fn serve_series_mock(
        instance: serde_json::Value,
        master: serde_json::Value,
    ) -> (String, tokio::task::JoinHandle<()>, SeriesRecorded) {
        let recorded: SeriesRecorded = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let mock = std::sync::Arc::new(SeriesMock {
            instance,
            master,
            recorded: recorded.clone(),
        });
        let router = axum::Router::new()
            .route(
                "/calendars/primary/events/instance-1",
                axum::routing::get(series_instance_get).delete(series_instance_delete),
            )
            .route(
                "/calendars/primary/events/master-1",
                axum::routing::get(series_master_get)
                    .patch(series_master_patch)
                    .delete(series_master_delete),
            )
            .with_state(mock);
        let (origin, server) = crate::test_util::serve(router).await;
        (origin, server, recorded)
    }

    fn series_urls(origin: &str) -> (url::Url, url::Url) {
        let base = url::Url::parse(&format!("{origin}/calendars/primary/events")).unwrap();
        let instance_url = event_url_at(&base, "instance-1").unwrap();
        (base, instance_url)
    }

    #[tokio::test]
    async fn series_update_patches_the_master_with_send_updates_and_its_time_zone() {
        let (origin, server, recorded) =
            serve_series_mock(denver_instance(), denver_master()).await;
        let (base, instance_url) = series_urls(&origin);
        let event = update_event_at(
            &calendar_client().unwrap(),
            "test-token",
            &base,
            &instance_url,
            &series_request(),
        )
        .await
        .unwrap();
        server.abort();
        // The series master comes back, under the master's own ID.
        assert_eq!(event.id, "primary:master-1");
        assert_eq!(event.start, "2026-01-05T10:00:00-07:00");
        assert_eq!(event.end, "2026-01-05T11:00:00-07:00");
        let recorded = recorded.lock().unwrap();
        let patches: Vec<_> = recorded.iter().filter(|entry| entry.0 == "PATCH").collect();
        assert_eq!(patches.len(), 1);
        assert_eq!(patches[0].1, "master-1");
        assert_eq!(patches[0].2["sendUpdates"], "all");
        let body = patches[0].3.as_ref().unwrap();
        assert_eq!(
            body["start"],
            serde_json::json!({"dateTime": "2026-01-05T10:00:00-07:00", "date": null, "timeZone": "America/Denver"})
        );
        assert_eq!(
            body["end"],
            serde_json::json!({"dateTime": "2026-01-05T11:00:00-07:00", "date": null, "timeZone": "America/Denver"})
        );
        assert!(body["attendees"]
            .as_array()
            .unwrap()
            .iter()
            .any(|attendee| attendee["email"] == "jane@example.com"
                && attendee["responseStatus"] == "accepted"));
    }

    #[tokio::test]
    async fn series_update_of_a_non_repeating_event_is_refused() {
        let mut instance = denver_instance();
        instance.as_object_mut().unwrap().remove("recurringEventId");
        let (origin, server, recorded) = serve_series_mock(instance, denver_master()).await;
        let (base, instance_url) = series_urls(&origin);
        let error = update_event_at(
            &calendar_client().unwrap(),
            "test-token",
            &base,
            &instance_url,
            &series_request(),
        )
        .await
        .unwrap_err();
        server.abort();
        assert_eq!(error, DOES_NOT_REPEAT);
        assert!(recorded
            .lock()
            .unwrap()
            .iter()
            .all(|entry| entry.0 != "PATCH"));
    }

    #[tokio::test]
    async fn series_update_refuses_a_master_this_account_does_not_organize() {
        let mut master = denver_master();
        master["organizer"] = serde_json::json!({"email": "other@example.com", "self": false});
        let (origin, server, recorded) = serve_series_mock(denver_instance(), master).await;
        let (base, instance_url) = series_urls(&origin);
        let error = update_event_at(
            &calendar_client().unwrap(),
            "test-token",
            &base,
            &instance_url,
            &series_request(),
        )
        .await
        .unwrap_err();
        server.abort();
        assert_eq!(error, "Only events you organize can be changed");
        assert!(recorded
            .lock()
            .unwrap()
            .iter()
            .all(|entry| entry.0 != "PATCH"));
    }

    #[tokio::test]
    async fn series_delete_targets_the_master_and_instance_delete_the_instance() {
        let (origin, server, recorded) =
            serve_series_mock(denver_instance(), denver_master()).await;
        let (base, instance_url) = series_urls(&origin);
        let client = calendar_client().unwrap();
        let series = delete_event_at(
            &client,
            "test-token",
            &base,
            &instance_url,
            EventChangeScope::Series,
        )
        .await
        .unwrap();
        assert_eq!(series.as_deref(), Some("master-1"));
        let instance = delete_event_at(
            &client,
            "test-token",
            &base,
            &instance_url,
            EventChangeScope::Instance,
        )
        .await
        .unwrap();
        assert_eq!(instance, None);
        server.abort();
        let recorded = recorded.lock().unwrap();
        let deletes: Vec<_> = recorded
            .iter()
            .filter(|entry| entry.0 == "DELETE")
            .collect();
        assert_eq!(deletes.len(), 2);
        assert_eq!(deletes[0].1, "master-1");
        assert_eq!(deletes[0].2["sendUpdates"], "all");
        assert_eq!(deletes[1].1, "instance-1");
        assert_eq!(deletes[1].2["sendUpdates"], "all");
    }

    #[test]
    fn reads_only_the_calendar_owners_response_and_builds_a_scoped_patch() {
        for status in ["accepted", "declined", "tentative", "needsAction"] {
            let attendees: Vec<GoogleAttendee> = serde_json::from_value(serde_json::json!([
                {"email": "guest@example.com", "responseStatus": "accepted"},
                {"email": "me@example.com", "self": true, "responseStatus": status}
            ]))
            .unwrap();
            assert_eq!(
                self_response(&attendees, "me@example.com"),
                (Some(status.into()), true)
            );
            assert_eq!(
                self_response(&attendees, "other@example.com"),
                (None, false)
            );
        }
        let attendees: Vec<GoogleAttendee> = serde_json::from_value(serde_json::json!([
            {"email": "guest@example.com", "responseStatus": "accepted"}
        ]))
        .unwrap();
        assert_eq!(self_response(&attendees, "me@example.com"), (None, false));
        let patch = serde_json::to_value(ResponsePatch {
            attendees_omitted: true,
            attendees: vec![ResponseAttendee {
                email: "me@example.com",
                response_status: "tentative",
            }],
        })
        .unwrap();
        assert_eq!(
            patch,
            serde_json::json!({
                "attendeesOmitted": true,
                "attendees": [{"email": "me@example.com", "responseStatus": "tentative"}]
            })
        );
        assert_eq!(event_url("team@example.com", "event/one").unwrap().as_str(),
            "https://www.googleapis.com/calendar/v3/calendars/team%40example.com/events/event%2Fone");
    }

    #[test]
    fn reads_event_people_from_google_json_and_bounds_them() {
        let event: GoogleEvent = serde_json::from_value(serde_json::json!({
            "id": "e1",
            "start": {"dateTime": "2026-09-18T09:30:00Z"},
            "end": {"dateTime": "2026-09-18T10:00:00Z"},
            "organizer": {"email": "me@example.com", "self": true},
            "attendees": [{"email": "bob@example.com", "responseStatus": "accepted"}, {"email": "not-an-address"}],
        }))
        .unwrap();
        assert_eq!(
            event_people(event.organizer.as_ref(), &event.attendees),
            vec!["bob@example.com"]
        );
        let without_people: GoogleEvent = serde_json::from_value(serde_json::json!({
            "id": "e2", "start": {"date": "2026-09-18"}, "end": {"date": "2026-09-19"},
        }))
        .unwrap();
        assert!(
            event_people(without_people.organizer.as_ref(), &without_people.attendees).is_empty()
        );

        let attendees = |count: usize| {
            (0..count)
                .map(|index| GoogleAttendee {
                    email: Some(format!("person{index}@example.com")),
                    display_name: None,
                    response_status: None,
                    is_self: false,
                    resource: false,
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            event_people(None, &attendees(MAX_EVENT_ATTENDEES - 1)).len(),
            MAX_EVENT_ATTENDEES - 1
        );
        assert_eq!(
            event_people(None, &attendees(MAX_EVENT_ATTENDEES)).len(),
            MAX_EVENT_ATTENDEES
        );
        assert_eq!(
            event_people(None, &attendees(MAX_EVENT_ATTENDEES + 1)).len(),
            MAX_EVENT_ATTENDEES
        );
    }

    #[test]
    fn organizer_is_kept_for_self_and_other_organizers() {
        let google_event = |organizer: Option<serde_json::Value>| {
            let mut value = serde_json::json!({
                "id": "e1",
                "summary": "Planning",
                "start": {"dateTime": "2026-09-18T09:30:00Z"},
                "end": {"dateTime": "2026-09-18T10:00:00Z"},
                "attendees": [{"email": "guest@example.com"}],
            });
            if let Some(organizer) = organizer {
                value["organizer"] = organizer;
            }
            serde_json::from_value::<GoogleEvent>(value).unwrap()
        };
        let normalized = |organizer: Option<serde_json::Value>| {
            normalize_events(
                vec![google_event(organizer)],
                "me@example.com",
                "primary",
                true,
            )
            .remove(0)
        };

        // Self-organized: the organizer is kept (lowercased) even though
        // attendees still leave the calendar owner out.
        let self_organized = normalized(Some(
            serde_json::json!({"email": " Me@Example.com ", "self": true}),
        ));
        assert_eq!(self_organized.organizer.as_deref(), Some("me@example.com"));
        assert_eq!(self_organized.attendees, vec!["guest@example.com"]);
        assert!(self_organized.can_edit);

        // Organized by someone else: kept too, and not editable here.
        let other_organized = normalized(Some(
            serde_json::json!({"email": "Boss@Example.com", "self": false}),
        ));
        assert_eq!(
            other_organized.organizer.as_deref(),
            Some("boss@example.com")
        );
        assert_eq!(
            other_organized.attendees,
            vec!["boss@example.com", "guest@example.com"]
        );
        assert!(!other_organized.can_edit);

        // Missing organizer, and one whose address has no `@`, read as none.
        assert_eq!(normalized(None).organizer, None);
        assert_eq!(
            normalized(Some(serde_json::json!({"email": "not-an-address"}))).organizer,
            None
        );
        assert_eq!(
            normalized(Some(serde_json::json!({"self": true}))).organizer,
            None
        );
    }

    #[test]
    fn reads_series_recurrence_lines_and_refuses_untrusted_shapes() {
        assert_eq!(
            recurrence_lines(&serde_json::json!({
                "recurrence": ["RRULE:FREQ=MONTHLY;BYDAY=3MO", "EXDATE:20261215T170000Z"]
            }))
            .unwrap(),
            vec![
                "RRULE:FREQ=MONTHLY;BYDAY=3MO".to_string(),
                "EXDATE:20261215T170000Z".to_string()
            ]
        );
        // A master with no recurrence has no lines.
        assert_eq!(
            recurrence_lines(&serde_json::json!({})).unwrap(),
            Vec::<String>::new()
        );
        assert_eq!(
            recurrence_lines(&serde_json::json!({"recurrence": []})).unwrap(),
            Vec::<String>::new()
        );
        // A recurrence that is not a list is refused, never guessed at.
        assert!(recurrence_lines(&serde_json::json!({"recurrence": "RRULE:FREQ=DAILY"})).is_err());
        assert!(recurrence_lines(&serde_json::json!({"recurrence": {"rule": "DAILY"}})).is_err());
        assert!(recurrence_lines(&serde_json::json!({"recurrence": null})).is_err());
        // Non-string entries are dropped; the strings around them survive.
        assert_eq!(
            recurrence_lines(&serde_json::json!({
                "recurrence": ["RRULE:FREQ=WEEKLY", 42, null, {"rule": "DAILY"}, "EXDATE:20261215T170000Z"]
            }))
            .unwrap(),
            vec![
                "RRULE:FREQ=WEEKLY".to_string(),
                "EXDATE:20261215T170000Z".to_string()
            ]
        );
        // Past either bound is an error, never a silent truncation.
        let too_many = serde_json::json!({
            "recurrence": (0..=MAX_RECURRENCE_LINES).map(|_| "RRULE:FREQ=DAILY").collect::<Vec<_>>()
        });
        assert!(recurrence_lines(&too_many).is_err());
        let at_the_count_bound = serde_json::json!({
            "recurrence": (0..MAX_RECURRENCE_LINES).map(|_| "RRULE:FREQ=DAILY").collect::<Vec<_>>()
        });
        assert_eq!(
            recurrence_lines(&at_the_count_bound).unwrap().len(),
            MAX_RECURRENCE_LINES
        );
        let too_long = serde_json::json!({
            "recurrence": ["x".repeat(MAX_RECURRENCE_LINE_BYTES + 1)]
        });
        assert!(recurrence_lines(&too_long).is_err());
        let at_the_length_bound = serde_json::json!({
            "recurrence": ["x".repeat(MAX_RECURRENCE_LINE_BYTES)]
        });
        assert_eq!(recurrence_lines(&at_the_length_bound).unwrap().len(), 1);
    }

    #[test]
    fn maps_calendar_list_entries_for_selection_ui() {
        let options = calendar_options(
            vec![
                GoogleCalendarListEntry {
                    id: "primary@example.com".into(),
                    summary: "My calendar".into(),
                    primary: true,
                    access_role: "owner".into(),
                },
                GoogleCalendarListEntry {
                    id: "team@example.com".into(),
                    summary: "Team".into(),
                    primary: false,
                    access_role: "reader".into(),
                },
            ],
            "work@example.com",
        );

        assert_eq!(options.len(), 2);
        assert_eq!(options[0].name, "My calendar");
        assert!(options[0].primary);
        assert!(options[0].writable);
        assert!(!options[1].writable);
        assert_eq!(options[1].account_id, "work@example.com");
    }

    #[test]
    fn google_calendar_access_role_controls_writable_options() {
        let entry: GoogleCalendarListEntry = serde_json::from_value(serde_json::json!({
            "id": "team@example.com", "summary": "Team", "accessRole": "writer"
        }))
        .unwrap();
        assert!(calendar_options(vec![entry], "work@example.com")[0].writable);
    }

    #[test]
    fn create_payload_preserves_times_description_and_attendees() {
        let payload = GoogleCreateEvent {
            summary: "Planning",
            description: "Agenda",
            location: "",
            start: GoogleCreateEventTime::new("2026-09-22T09:00:00Z", false),
            end: GoogleCreateEventTime::new("2026-09-22T10:00:00Z", false),
            attendees: vec![GoogleCreateAttendee {
                email: "guest@example.com",
            }],
            extended_properties: None,
        };
        assert_eq!(
            serde_json::to_value(payload).unwrap(),
            serde_json::json!({
                "summary": "Planning", "description": "Agenda",
                "start": { "dateTime": "2026-09-22T09:00:00Z" },
                "end": { "dateTime": "2026-09-22T10:00:00Z" },
                "attendees": [{ "email": "guest@example.com" }],
            })
        );
    }

    #[test]
    fn builds_encoded_event_urls_without_empty_segments() {
        let url = events_url("person@example.com").unwrap().unwrap();
        assert_eq!(
            url.as_str(),
            "https://www.googleapis.com/calendar/v3/calendars/person%40example.com/events"
        );

        let group_url = events_url("team#contacts@group.v.calendar.google.com")
            .unwrap()
            .unwrap();
        assert!(group_url
            .as_str()
            .ends_with("team%23contacts%40group.v.calendar.google.com/events"));
        assert!(!group_url.path().contains("calendars//"));
    }

    #[test]
    fn does_not_build_an_event_url_for_an_empty_calendar_id() {
        assert_eq!(events_url("").unwrap(), None);
        assert_eq!(events_url("   ").unwrap(), None);
    }

    fn located_event() -> serde_json::Value {
        serde_json::json!({
            "location": "123 Main Street",
            "start": {"dateTime": "2099-09-21T14:00:00-04:00"},
            "end": {"dateTime": "2099-09-21T15:00:00-04:00"}
        })
    }

    #[tokio::test]
    async fn discovers_hidden_holiday_subscriptions_on_later_calendar_list_pages() {
        use axum::{extract::Query, routing::get, Json, Router};
        let router = Router::new().route("/calendars", get(|Query(query): Query<HashMap<String, String>>| async move {
            assert_eq!(query.get("showHidden").map(String::as_str), Some("true"));
            if query.contains_key("pageToken") {
                Json(serde_json::json!({"items":[{"id":"en.usa#holiday@group.v.calendar.google.com","summary":"Holidays","hidden":true}]}))
            } else {
                Json(serde_json::json!({"nextPageToken":"page2","items":[{"id":"me@example.com","summary":"Primary","primary":true}]}))
            }
        }));
        let (origin, server) = crate::test_util::serve(router).await;
        let url = format!("{origin}/calendars");
        let entries = fetch_calendar_list_pages(&reqwest::Client::new(), "token", &url)
            .await
            .unwrap();
        server.abort();
        assert_eq!(entries.len(), 2);
        assert!(entries[0].primary);
        assert!(is_holiday_calendar(&entries[1].id));
    }

    #[test]
    fn holiday_feeds_are_identified_by_id_instead_of_country_or_display_name() {
        assert!(is_holiday_calendar(
            "en.usa#holiday@group.v.calendar.google.com"
        ));
        assert!(is_holiday_calendar(
            "es.uk.official#holiday@group.v.calendar.google.com"
        ));
        assert!(!is_holiday_calendar("Holidays in United States"));
        assert!(!is_holiday_calendar("team@group.calendar.google.com"));
        assert!(!is_holiday_calendar(
            "en.usa#holiday@group.v.calendar.google.com.evil"
        ));
    }

    #[test]
    fn holidays_block_local_dates_even_when_transparent_and_handle_dst() {
        let event: DriveTimeEvent = serde_json::from_value(serde_json::json!({
            "transparency":"transparent", "start":{"date":"2026-03-08"}, "end":{"date":"2026-03-09"},
        })).unwrap();
        let interval = holiday_interval(event, "America/New_York")
            .unwrap()
            .unwrap();
        assert_eq!(interval.start, "2026-03-08T00:00:00-05:00");
        assert_eq!(interval.end, "2026-03-09T00:00:00-04:00");
        let cancelled = serde_json::from_value(serde_json::json!({"status":"cancelled"})).unwrap();
        assert!(holiday_interval(cancelled, "UTC").unwrap().is_none());
        for event in [
            serde_json::json!({"start":{"date":"bad"},"end":{"date":"2026-03-09"}}),
            serde_json::json!({"start":{"date":"2026-03-09"},"end":{"date":"2026-03-08"}}),
        ] {
            assert!(holiday_interval(serde_json::from_value(event).unwrap(), "UTC").is_err());
        }
    }

    #[tokio::test]
    async fn holiday_reads_every_page_and_avoids_the_whole_holiday() {
        use axum::{extract::Query, routing::get, Json, Router};
        let router = Router::new().route("/events", get(|Query(query): Query<HashMap<String, String>>| async move {
            assert_eq!(query.get("singleEvents").map(String::as_str), Some("true"));
            if query.contains_key("pageToken") {
                Json(serde_json::json!({"items":[{"transparency":"transparent","start":{"date":"2099-09-22"},"end":{"date":"2099-09-23"}}]}))
            } else {
                Json(serde_json::json!({"nextPageToken":"page2","items":[{"transparency":"transparent","start":{"date":"2099-09-21"},"end":{"date":"2099-09-22"}}]}))
            }
        }));
        let (origin, server) = crate::test_util::serve(router).await;
        let url = format!("{origin}/events").parse().unwrap();
        let busy = fetch_busy_pages(
            &reqwest::Client::new(),
            "token",
            url,
            "2099-09-21T00:00:00Z",
            "2099-09-24T00:00:00Z",
            "UTC",
            0,
            true,
        )
        .await
        .unwrap();
        server.abort();
        assert_eq!(busy.len(), 2);
        let preferences = crate::models::AvailabilityPreferences {
            time_zone: "UTC".into(),
            working_windows: vec![
                crate::models::AvailabilityWindow {
                    weekday: 1,
                    start: "09:00".into(),
                    end: "17:00".into(),
                },
                crate::models::AvailabilityWindow {
                    weekday: 2,
                    start: "09:00".into(),
                    end: "17:00".into(),
                },
                crate::models::AvailabilityWindow {
                    weekday: 3,
                    start: "09:00".into(),
                    end: "17:00".into(),
                },
            ],
            default_duration_minutes: 30,
            slot_increment_minutes: 30,
            drive_time_buffer_minutes: 0,
            minimum_notice_minutes: 60,
            meeting_break_minutes: 0,
            max_meetings_per_day: 0,
        };
        let slots = crate::availability::find_candidates(
            "2099-09-21T00:00:00Z",
            "2099-09-24T00:00:00Z",
            &preferences,
            &busy,
            1,
            1,
            None,
        )
        .unwrap();
        assert!(!slots.is_empty());
        assert!(slots
            .iter()
            .all(|slot| slot.start.starts_with("2099-09-23")));
    }

    #[test]
    fn drive_time_blocks_haircut_departure_and_return_with_exact_boundaries_free() {
        let event = serde_json::from_value(located_event()).unwrap();
        let interval = drive_time_interval(event, 30).unwrap().unwrap();
        assert_eq!(interval.start, "2099-09-21T17:30:00+00:00");
        assert_eq!(interval.end, "2099-09-21T19:30:00+00:00");
        let busy = [interval];
        for (start, end, expected) in [
            ("17:00", "17:30", "free"),
            ("17:30", "18:00", "conflicting"),
            ("19:00", "19:30", "conflicting"),
            ("19:30", "20:00", "free"),
            ("17:15", "17:45", "conflicting"),
        ] {
            assert_eq!(
                crate::availability::check_time(
                    &format!("2099-09-21T{start}:00Z"),
                    &format!("2099-09-21T{end}:00Z"),
                    &busy,
                    1,
                    1
                )
                .unwrap(),
                expected
            );
        }
        let preferences = crate::models::AvailabilityPreferences {
            time_zone: "America/New_York".into(),
            working_windows: vec![crate::models::AvailabilityWindow {
                weekday: 1,
                start: "13:00".into(),
                end: "16:00".into(),
            }],
            default_duration_minutes: 30,
            slot_increment_minutes: 30,
            drive_time_buffer_minutes: 30,
            minimum_notice_minutes: 60,
            meeting_break_minutes: 0,
            max_meetings_per_day: 0,
        };
        let slots = crate::availability::find_candidates(
            "2099-09-21T17:00:00Z",
            "2099-09-21T20:00:00Z",
            &preferences,
            &busy,
            1,
            1,
            None,
        )
        .unwrap();
        assert_eq!(
            slots
                .iter()
                .map(|slot| slot.start.as_str())
                .collect::<Vec<_>>(),
            vec!["2099-09-21T17:00:00+00:00", "2099-09-21T19:30:00+00:00"]
        );
    }

    #[test]
    fn drive_time_ignores_unlocated_nonbusy_and_all_day_events() {
        let mut cases = vec![located_event(); 7];
        cases[0]["location"] = serde_json::Value::Null;
        cases[1]["location"] = serde_json::json!("  ");
        cases[2]["status"] = serde_json::json!("cancelled");
        cases[2].as_object_mut().unwrap().remove("start");
        cases[3]["transparency"] = serde_json::json!("transparent");
        cases[4]["attendees"] = serde_json::json!([{"self":true,"responseStatus":"declined"}]);
        cases[5]["start"] = serde_json::json!({"date":"2099-09-21"});
        cases[5]["end"] = serde_json::json!({"date":"2099-09-22"});
        for (index, case) in cases.into_iter().enumerate() {
            let minutes = if index == 6 { 0 } else { 30 };
            assert!(
                drive_time_interval(serde_json::from_value(case).unwrap(), minutes)
                    .unwrap()
                    .is_none()
            );
        }
        let mut malformed = located_event();
        malformed["end"]["dateTime"] = serde_json::json!("invalid");
        assert!(drive_time_interval(serde_json::from_value(malformed).unwrap(), 30).is_err());
    }

    fn counted_event() -> serde_json::Value {
        serde_json::json!({
            "id": "evt-1",
            "iCalUID": "uid-1",
            "status": "confirmed",
            "transparency": "opaque",
            "eventType": "default",
            "start": {"dateTime": "2099-09-21T14:00:00Z"},
            "end": {"dateTime": "2099-09-21T15:00:00Z"},
            "attendees": [{"self": true, "responseStatus": "accepted"}]
        })
    }

    fn counted(events: Vec<serde_json::Value>, zone: &str) -> Vec<(chrono::NaiveDate, u32)> {
        let parsed: Vec<MeetingCountEvent> = events
            .into_iter()
            .map(|event| serde_json::from_value(event).unwrap())
            .collect();
        count_meetings_per_day(&parsed, zone.parse().unwrap())
    }

    fn day(month_day: (i32, u32, u32)) -> chrono::NaiveDate {
        chrono::NaiveDate::from_ymd_opt(month_day.0, month_day.1, month_day.2).unwrap()
    }

    #[test]
    fn daily_limit_counts_only_ordinary_timed_opaque_meetings() {
        assert_eq!(
            counted(vec![counted_event()], "UTC"),
            vec![(day((2099, 9, 21)), 1)]
        );
        // Absent transparency and eventType still count, as does a tentative
        // answer and another guest declining.
        let mutations: [fn(&mut serde_json::Value); 4] = [
            |event: &mut serde_json::Value| {
                event.as_object_mut().unwrap().remove("transparency");
            },
            |event: &mut serde_json::Value| {
                event.as_object_mut().unwrap().remove("eventType");
            },
            |event: &mut serde_json::Value| {
                event["attendees"][0]["responseStatus"] = serde_json::json!("tentative");
            },
            |event: &mut serde_json::Value| {
                event["attendees"] = serde_json::json!([{"responseStatus": "declined"}]);
            },
        ];
        for mutate in mutations {
            let mut event = counted_event();
            mutate(&mut event);
            assert_eq!(counted(vec![event], "UTC"), vec![(day((2099, 9, 21)), 1)]);
        }
        // Transparent, cancelled, declined-by-me, all-day, non-default event
        // types, and malformed times never count.
        let mut skipped = vec![counted_event(); 12];
        skipped[0]["transparency"] = serde_json::json!("transparent");
        skipped[1]["status"] = serde_json::json!("cancelled");
        skipped[2]["attendees"] = serde_json::json!([{"self": true, "responseStatus": "declined"}]);
        skipped[3]["start"] = serde_json::json!({"date": "2099-09-21"});
        skipped[3]["end"] = serde_json::json!({"date": "2099-09-22"});
        for (index, event_type) in [
            "focusTime",
            "outOfOffice",
            "workingLocation",
            "birthday",
            "fromGmail",
        ]
        .iter()
        .enumerate()
        {
            skipped[4 + index]["eventType"] = serde_json::json!(event_type);
        }
        skipped[9]["start"]["dateTime"] = serde_json::json!("invalid");
        skipped[10]["end"] = serde_json::json!({"dateTime": "2099-09-21T13:00:00Z"});
        skipped[11].as_object_mut().unwrap().remove("start");
        for event in skipped {
            assert_eq!(counted(vec![event], "UTC"), vec![]);
        }
    }

    #[test]
    fn daily_limit_deduplicates_copies_but_counts_recurring_instances() {
        // The same meeting on two calendars: one iCalUID and start, two ids.
        let mut copy = counted_event();
        copy["id"] = serde_json::json!("evt-copy");
        assert_eq!(
            counted(vec![counted_event(), copy], "UTC"),
            vec![(day((2099, 9, 21)), 1)]
        );
        // Instances of one series share the iCalUID but start a day apart.
        let mut instance = counted_event();
        instance["id"] = serde_json::json!("evt-2");
        instance["start"] = serde_json::json!({"dateTime": "2099-09-22T14:00:00Z"});
        instance["end"] = serde_json::json!({"dateTime": "2099-09-22T15:00:00Z"});
        assert_eq!(
            counted(vec![counted_event(), instance], "UTC"),
            vec![(day((2099, 9, 21)), 1), (day((2099, 9, 22)), 1)]
        );
        // Without an iCalUID the event id is the identity.
        let mut bare = counted_event();
        bare.as_object_mut().unwrap().remove("iCalUID");
        assert_eq!(
            counted(vec![bare.clone(), bare], "UTC"),
            vec![(day((2099, 9, 21)), 1)]
        );
    }

    #[test]
    fn daily_limit_counts_each_local_day_a_meeting_spans() {
        let mut overnight = counted_event();
        overnight["start"] = serde_json::json!({"dateTime": "2099-09-21T23:00:00Z"});
        overnight["end"] = serde_json::json!({"dateTime": "2099-09-22T01:00:00Z"});
        assert_eq!(
            counted(vec![overnight], "UTC"),
            vec![(day((2099, 9, 21)), 1), (day((2099, 9, 22)), 1)]
        );
        // Ending at local midnight occupies only the first day.
        let mut to_midnight = counted_event();
        to_midnight["start"] = serde_json::json!({"dateTime": "2099-09-21T23:00:00Z"});
        to_midnight["end"] = serde_json::json!({"dateTime": "2099-09-22T00:00:00Z"});
        assert_eq!(
            counted(vec![to_midnight], "UTC"),
            vec![(day((2099, 9, 21)), 1)]
        );
        // Days are local to the profile zone: 01:00Z is the prior evening in
        // New York.
        let mut early = counted_event();
        early["start"] = serde_json::json!({"dateTime": "2099-09-21T01:00:00Z"});
        early["end"] = serde_json::json!({"dateTime": "2099-09-21T02:00:00Z"});
        assert_eq!(
            counted(vec![early], "America/New_York"),
            vec![(day((2099, 9, 20)), 1)]
        );
    }

    #[tokio::test]
    async fn drive_time_fetches_every_page_and_widens_the_query_for_neighboring_events() {
        use axum::{extract::Query, routing::get, Json, Router};
        async fn page(Query(query): Query<HashMap<String, String>>) -> Json<serde_json::Value> {
            assert_eq!(query["timeMin"], "2099-09-21T17:00:00+00:00");
            assert_eq!(query["timeMax"], "2099-09-21T20:00:00+00:00");
            assert_eq!(query["singleEvents"], "true");
            if query.contains_key("pageToken") {
                assert_eq!(query["pageToken"], "second");
                Json(serde_json::json!({"items":[located_event()]}))
            } else {
                // A short (even empty) page is not the end of the results.
                Json(serde_json::json!({"items":[],"nextPageToken":"second"}))
            }
        }
        let (origin, server) =
            crate::test_util::serve(Router::new().route("/events", get(page))).await;
        let url = url::Url::parse(&format!("{origin}/events")).unwrap();
        let busy = fetch_drive_time_pages(
            &reqwest::Client::new(),
            "test-token",
            url,
            "2099-09-21T17:30:00Z",
            "2099-09-21T19:30:00Z",
            "America/New_York",
            30,
        )
        .await
        .unwrap();
        server.abort();
        assert_eq!(busy.len(), 1);
        assert_eq!(busy[0].end, "2099-09-21T19:30:00+00:00");
    }

    #[tokio::test]
    async fn meeting_count_fetch_reads_every_page() {
        use axum::{extract::Query, routing::get, Json, Router};
        async fn page(Query(query): Query<HashMap<String, String>>) -> Json<serde_json::Value> {
            assert_eq!(query["timeMin"], "2099-09-21T00:00:00Z");
            assert_eq!(query["timeMax"], "2099-09-22T00:00:00Z");
            assert_eq!(query["timeZone"], "UTC");
            assert_eq!(query["singleEvents"], "true");
            assert!(query["fields"].contains("iCalUID"));
            if query.contains_key("pageToken") {
                assert_eq!(query["pageToken"], "second");
                Json(serde_json::json!({"items":[counted_event()]}))
            } else {
                Json(serde_json::json!({"items":[],"nextPageToken":"second"}))
            }
        }
        let (origin, server) =
            crate::test_util::serve(Router::new().route("/events", get(page))).await;
        let url = url::Url::parse(&format!("{origin}/events")).unwrap();
        let events = fetch_meeting_count_pages(
            &reqwest::Client::new(),
            "test-token",
            url,
            "2099-09-21T00:00:00Z",
            "2099-09-22T00:00:00Z",
            "UTC",
        )
        .await
        .unwrap();
        server.abort();
        assert_eq!(events.len(), 1);
        assert_eq!(
            count_meetings_per_day(&events, "UTC".parse().unwrap()),
            vec![(day((2099, 9, 21)), 1)]
        );
    }

    #[tokio::test]
    async fn meeting_count_fetch_reports_an_unreadable_calendar_as_an_error() {
        use axum::{http::StatusCode, routing::get, Router};
        let (origin, server) = crate::test_util::serve(Router::new().route(
            "/events",
            get(|| async { (StatusCode::INTERNAL_SERVER_ERROR, "broken") }),
        ))
        .await;
        let url = url::Url::parse(&format!("{origin}/events")).unwrap();
        let result = fetch_meeting_count_pages(
            &reqwest::Client::new(),
            "test-token",
            url,
            "2099-09-21T00:00:00Z",
            "2099-09-22T00:00:00Z",
            "UTC",
        )
        .await;
        server.abort();
        assert!(result.is_err());
    }

    #[tokio::test]
    async fn guest_queries_batch_at_fifty_and_keep_a_failed_batch_unknown() {
        use axum::{
            extract::State,
            http::{HeaderMap, StatusCode},
            routing::post,
            Json, Router,
        };
        use std::sync::{Arc, Mutex};
        async fn query(
            State(sizes): State<Arc<Mutex<Vec<usize>>>>,
            headers: HeaderMap,
            Json(body): Json<serde_json::Value>,
        ) -> (StatusCode, Json<serde_json::Value>) {
            assert_eq!(headers["authorization"], "Bearer test-token");
            assert_eq!(body["timeMin"], "2099-09-21T00:00:00Z");
            assert_eq!(body["timeZone"], "UTC");
            let items = body["items"].as_array().unwrap();
            sizes.lock().unwrap().push(items.len());
            if items.len() == 1 {
                return (
                    StatusCode::FORBIDDEN,
                    Json(serde_json::json!({"error": "denied"})),
                );
            }
            let calendars = items
                .iter()
                .map(|item| {
                    (
                        item["id"].as_str().unwrap().to_string(),
                        serde_json::json!({"busy":[]}),
                    )
                })
                .collect::<serde_json::Map<_, _>>();
            (
                StatusCode::OK,
                Json(serde_json::json!({"calendars": calendars})),
            )
        }
        let sizes = Arc::new(Mutex::new(Vec::new()));
        let router = Router::new()
            .route("/freeBusy", post(query))
            .with_state(sizes.clone());
        let (origin, server) = crate::test_util::serve(router).await;
        let url = format!("{origin}/freeBusy");
        let emails = (0..51)
            .map(|number| format!("guest{number}@example.com"))
            .collect::<Vec<_>>();
        let result = fetch_guest_batches(
            &reqwest::Client::new(),
            "test-token",
            &url,
            &emails,
            "2099-09-21T00:00:00Z",
            "2099-09-28T00:00:00Z",
            "UTC",
        )
        .await;
        server.abort();
        assert_eq!(*sizes.lock().unwrap(), [50, 1]);
        assert_eq!(result.len(), 51);
        assert!(result[..50].iter().all(|person| person.checked));
        assert_eq!(result[50].email, "guest50@example.com");
        assert!(!result[50].checked);
    }

    #[test]
    fn scheduling_refuses_recurrence_masters_but_accepts_individual_instances() {
        assert!(validate_rescheduling_resource(
            &serde_json::json!({"recurrence":["RRULE:FREQ=WEEKLY"]})
        )
        .is_err());
        assert!(validate_rescheduling_resource(&serde_json::json!({"recurringEventId":"series", "originalStartTime":{"dateTime":"2099-09-21T13:00:00Z"}})).is_ok());
        assert!(validate_rescheduling_resource(&serde_json::json!({"id":"single-event"})).is_ok());
    }

    #[test]
    fn guest_availability_keeps_identity_and_never_calls_unknown_free() {
        let emails = [
            "a@example.com",
            "b@example.com",
            "c@example.com",
            "d@example.com",
            "e@example.com",
        ]
        .map(String::from);
        let response = serde_json::json!({"calendars": {
            "a@example.com": {"busy": [{"start": "2099-09-21T13:00:00Z", "end": "2099-09-21T14:00:00Z"}]},
            "b@example.com": {"busy": []},
            "c@example.com": {"errors": [{"reason": "notFound"}]},
            "d@example.com": {}
        }});
        let result = guest_availability_result(&emails, Some(&response));
        assert_eq!(
            result
                .iter()
                .map(|person| person.checked)
                .collect::<Vec<_>>(),
            [true, true, false, false, false]
        );
        assert_eq!(result[0].email, emails[0]);
        assert_eq!(result[0].busy.len(), 1);
        assert!(result[1].busy.is_empty());
        assert!(guest_availability_result(&emails, None)
            .iter()
            .all(|person| !person.checked));
    }

    #[test]
    fn malformed_guest_intervals_are_unknown_instead_of_available() {
        let emails = ["a@example.com".to_string()];
        for busy in [
            serde_json::json!([{}]),
            serde_json::json!([{"start":"invalid", "end":"2099-09-21T14:00:00Z"}]),
            serde_json::json!([{"start":"2099-09-21T14:00:00Z", "end":"2099-09-21T13:00:00Z"}]),
            serde_json::json!([{"start":"2099-09-21T14:00:00Z", "end":"2099-09-21T14:00:00Z"}]),
            serde_json::json!(null),
        ] {
            let response = serde_json::json!({"calendars":{"a@example.com":{"busy":busy}}});
            assert!(!guest_availability_result(&emails, Some(&response))[0].checked);
            let own: GoogleFreeBusy = serde_json::from_value(response).unwrap_or(GoogleFreeBusy {
                calendars: HashMap::new(),
            });
            assert_eq!(freebusy_result(&emails, own).checked_calendar_count, 0);
        }
    }

    #[test]
    fn guest_suggestions_avoid_every_known_calendar_and_keep_partial_coverage() {
        let emails = ["a@example.com", "b@example.com"].map(String::from);
        let response = serde_json::json!({"calendars":{
            "a@example.com":{"busy":[{"start":"2099-09-21T13:00:00Z","end":"2099-09-21T14:00:00Z"}]},
            "b@example.com":{"errors":[{"reason":"notFound"}]}
        }});
        let guests = guest_availability_result(&emails, Some(&response));
        let busy = guests
            .iter()
            .flat_map(|person| person.busy.clone())
            .collect::<Vec<_>>();
        let preferences = crate::models::AvailabilityPreferences {
            time_zone: "UTC".into(),
            working_windows: vec![crate::models::AvailabilityWindow {
                weekday: 1,
                start: "13:00".into(),
                end: "16:00".into(),
            }],
            default_duration_minutes: 30,
            slot_increment_minutes: 30,
            drive_time_buffer_minutes: 0,
            minimum_notice_minutes: 60,
            meeting_break_minutes: 0,
            max_meetings_per_day: 0,
        };
        let candidates = crate::availability::find_candidates(
            "2099-09-21T00:00:00Z",
            "2099-09-22T00:00:00Z",
            &preferences,
            &busy,
            1,
            2,
            Some(3),
        )
        .unwrap();
        assert_eq!(candidates[0].start, "2099-09-21T14:00:00+00:00");
        assert!(candidates
            .iter()
            .all(|candidate| candidate.status == "partiallyChecked"));
    }

    #[test]
    fn freebusy_request_uses_google_field_names() {
        let request = FreeBusyRequest {
            time_min: "2026-09-21T00:00:00Z",
            time_max: "2026-09-22T00:00:00Z",
            time_zone: "America/New_York",
            items: vec![FreeBusyItem {
                id: "primary".to_string(),
            }],
        };
        let json = serde_json::to_value(request).unwrap();
        assert_eq!(json["timeMin"], "2026-09-21T00:00:00Z");
        assert!(json.get("time_min").is_none());
    }

    #[test]
    fn freebusy_result_lists_calendars_it_could_not_read() {
        let freebusy: GoogleFreeBusy = serde_json::from_value(serde_json::json!({
            "calendars": {
                "me@example.com": { "busy": [{ "start": "2026-09-21T14:00:00Z", "end": "2026-09-21T15:00:00Z" }] },
                "team@group.calendar.google.com": { "errors": [{ "domain": "global", "reason": "notFound" }] }
            }
        }))
        .unwrap();
        let ids = [
            "me@example.com",
            "team@group.calendar.google.com",
            "missing@group.calendar.google.com",
        ]
        .map(String::from);
        let result = freebusy_result(&ids, freebusy);
        assert_eq!(result.checked_calendar_count, 1);
        assert_eq!(
            result.unchecked_calendar_ids,
            [
                "team@group.calendar.google.com",
                "missing@group.calendar.google.com"
            ]
        );
        assert_eq!(result.busy.len(), 1);
        assert_eq!(result.errors.len(), 2);
        assert!(result.errors[0].contains("notFound"));
        assert!(result.errors[1].contains("was not returned"));
    }

    #[test]
    fn freebusy_result_checks_every_calendar_that_answered() {
        let freebusy: GoogleFreeBusy = serde_json::from_value(serde_json::json!({
            "calendars": { "me@example.com": { "busy": [] }, "family@group.calendar.google.com": { "busy": [] } }
        }))
        .unwrap();
        let ids = ["me@example.com", "family@group.calendar.google.com"].map(String::from);
        let result = freebusy_result(&ids, freebusy);
        assert_eq!(result.checked_calendar_count, 2);
        assert!(result.unchecked_calendar_ids.is_empty());
        assert!(result.errors.is_empty());
    }
}
