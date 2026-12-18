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
mod tests;
