mod freebusy;
mod recurrence;

use std::collections::{BTreeMap, HashSet};
#[cfg(test)]
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use percent_encoding::{utf8_percent_encode, AsciiSet, CONTROLS};
use serde::Deserialize;

use crate::auth::OAuthCredential;
use crate::models::{
    CalendarOption, CalendarProviderKind, CreateCalendarEventRequest, EventChangeScope,
    EventDeleteScope, ScheduleEvent, UpdateCalendarEventRequest,
};

use super::{
    CalendarCapabilities, CalendarError, CalendarProvider, CalendarResult, FreeBusyResult,
    MeetingCountEvent, MAX_EVENT_ATTENDEES,
};

#[cfg(test)]
mod tests;

const DEFAULT_BASE_URL: &str = "https://graph.microsoft.com/v1.0/me";
const MAX_SCHEDULE_EVENTS: usize = 250;
const MAX_CALENDAR_LIST_PAGES: usize = 20;
const MAX_SCHEDULE_PAGES: usize = 4;
const MAX_FREEBUSY_PAGES: usize = 20;
const MAX_MEETING_COUNT_PAGES: usize = 20;
const MAX_RETRY_AFTER_SECS: u64 = 30;
const WRITE_DENIED_MESSAGE: &str = "Calendar write access was denied. Reconnect this calendar account in Settings to grant event access.";
const DOES_NOT_REPEAT: &str = "This event doesn't repeat.";
const NOT_ORGANIZER_MESSAGE: &str = "Only events you organize can be changed";
const RESCHEDULE_SERIES_MESSAGE: &str =
    "Open a specific occurrence from the calendar to reschedule a recurring meeting";

// Calendar and event IDs are untrusted path data. Encode every reserved URI
// character so an ID containing `/`, `+`, or `=` stays one path segment,
// exactly as the Google provider encodes its calendar IDs.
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

/// The Microsoft Graph calendar backend for one connected account: its
/// OAuth credential plus the Graph base URL (pointed at a loopback stub in
/// tests) and the wait recorder that lets retry tests skip real sleeping.
pub struct MicrosoftCalendarProvider {
    auth: OAuthCredential,
    base_url: url::Url,
    client: reqwest::Client,
    #[cfg(test)]
    wait_recorder: Option<Arc<Mutex<Vec<Duration>>>>,
}

fn calendar_client() -> reqwest::Client {
    crate::http_client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(45))
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
}

/// The default Graph base URL from a static literal, falling back to a
/// loopback URL rather than panicking if the literal somehow did not parse.
fn default_base_url() -> url::Url {
    loop {
        if let Ok(url) = url::Url::parse(DEFAULT_BASE_URL) {
            return url;
        }
        if let Ok(url) = url::Url::parse("http://127.0.0.1/") {
            return url;
        }
    }
}

impl MicrosoftCalendarProvider {
    pub fn new(auth: OAuthCredential) -> Self {
        let base_url = default_base_url();
        Self {
            auth,
            base_url,
            client: calendar_client(),
            #[cfg(test)]
            wait_recorder: Some(Arc::new(Mutex::new(Vec::new()))),
        }
    }

    #[cfg(test)]
    pub(crate) fn with_base_url(auth: OAuthCredential, base_url: &str) -> Result<Self, String> {
        let parsed = url::Url::parse(base_url.trim()).map_err(|error| error.to_string())?;
        Ok(Self {
            auth,
            base_url: parsed,
            client: calendar_client(),
            wait_recorder: Some(Arc::new(Mutex::new(Vec::new()))),
        })
    }

    #[cfg(test)]
    pub(crate) fn with_wait_recorder(mut self, recorder: Arc<Mutex<Vec<Duration>>>) -> Self {
        self.wait_recorder = Some(recorder);
        self
    }

    #[cfg(test)]
    pub(crate) fn wait_recorder(&self) -> Option<Arc<Mutex<Vec<Duration>>>> {
        self.wait_recorder.clone()
    }

    fn base_str(&self) -> String {
        self.base_url.to_string().trim_end_matches('/').to_string()
    }

    fn url(&self, path: &str) -> CalendarResult<url::Url> {
        url::Url::parse(&format!("{}{path}", self.base_str()))
            .map_err(|error| CalendarError::Other(error.to_string()))
    }
}

/// A Graph `dateTimeTimeZone`: a wall-clock `dateTime` plus the named
/// `timeZone` it is written in (an IANA name, or a Windows zone name).
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphDateTimeTimeZone {
    date_time: Option<String>,
    time_zone: Option<String>,
}

/// The timezone a `Prefer` header may name: the caller's zone when it
/// parses as a `chrono_tz` zone and carries no header-breaking characters,
/// otherwise UTC. Graph stores the header value, so an unchecked zone from
/// outside the process must never reach it.
fn validated_timezone(time_zone: &str) -> &str {
    let zone = time_zone.trim();
    if !zone.is_empty()
        && !zone.contains('"')
        && !zone.chars().any(char::is_control)
        && zone.parse::<chrono_tz::Tz>().is_ok()
    {
        zone
    } else {
        "UTC"
    }
}

/// The `Prefer` header value for an event read or write: the requested
/// timezone (validated) and always text bodies, so titles and descriptions
/// arrive as plain text rather than HTML.
fn prefer_header(time_zone: Option<&str>, body_text: bool) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(zone) = time_zone {
        parts.push(format!("outlook.timezone=\"{}\"", validated_timezone(zone)));
    }
    if body_text {
        parts.push("outlook.body-content-type=\"text\"".to_string());
    }
    parts.join(", ")
}

fn prefer_utc_text() -> String {
    prefer_header(Some("UTC"), true)
}

/// Resolves a Graph timezone name to a `chrono_tz` zone: an IANA name that
/// parses directly, else the static case-insensitive Windows-to-IANA table,
/// else an error. An absent name reads as UTC.
pub(super) fn resolve_timezone(name: Option<&str>) -> Result<chrono_tz::Tz, String> {
    let name = name.map(str::trim).filter(|name| !name.is_empty());
    let Some(name) = name else {
        return Ok(chrono_tz::Tz::UTC);
    };
    if let Ok(zone) = name.parse::<chrono_tz::Tz>() {
        return Ok(zone);
    }
    match windows_timezone_iana(name) {
        Some(iana) => iana
            .parse::<chrono_tz::Tz>()
            .map_err(|_| format!("Unknown time zone '{name}'")),
        None => Err(format!("Unknown time zone '{name}'")),
    }
}

/// The standard CLDR Windows-to-IANA mapping, matched case-insensitively.
/// Graph may name a zone by its Windows ID ("Eastern Standard Time")
/// instead of an IANA name; anything not listed here and not an IANA name
/// is refused by [`resolve_timezone`].
fn windows_timezone_iana(name: &str) -> Option<&'static str> {
    let key = name.to_ascii_lowercase();
    let iana = match key.as_str() {
        "utc" | "coordinated universal time" | "gmt" => "UTC",
        "pacific standard time" => "America/Los_Angeles",
        "pacific standard time (mexico)" => "America/Tijuana",
        "mountain standard time" => "America/Denver",
        "mountain standard time (mexico)" => "America/Chihuahua",
        "us mountain standard time" => "America/Phoenix",
        "central standard time" => "America/Chicago",
        "central standard time (mexico)" => "America/Mexico_City",
        "canada central standard time" => "America/Regina",
        "eastern standard time" => "America/New_York",
        "eastern standard time (mexico)" => "America/Cancun",
        "atlantic standard time" => "America/Halifax",
        "sa pacific standard time" => "America/Bogota",
        "sa western standard time" => "America/La_Paz",
        "sa eastern standard time" => "America/Cayenne",
        "mid-atlantic standard time" => "America/Noronha",
        "hawaiian standard time" => "Pacific/Honolulu",
        "alaskan standard time" => "America/Anchorage",
        "yukon standard time" => "America/Whitehorse",
        "newfoundland standard time" => "America/St_Johns",
        "argentina standard time" => "America/Argentina/Buenos_Aires",
        "greenland standard time" => "America/Nuuk",
        "montevideo standard time" => "America/Montevideo",
        "paraguay standard time" => "America/Asuncion",
        "venezuela standard time" => "America/Caracas",
        "bahia standard time" => "America/Bahia",
        "tocantins standard time" => "America/Araguaina",
        "e. south america standard time" => "America/Sao_Paulo",
        "gmt standard time" | "gmt daylight time" => "Europe/London",
        "greenwich standard time" => "Atlantic/Reykjavik",
        "w. europe standard time" => "Europe/Berlin",
        "romance standard time" => "Europe/Paris",
        "central european standard time" => "Europe/Warsaw",
        "central europe standard time" => "Europe/Budapest",
        "w. central africa standard time" => "Africa/Lagos",
        "morocco standard time" => "Africa/Casablanca",
        "namibia standard time" => "Africa/Windhoek",
        "sudan standard time" => "Africa/Khartoum",
        "libya standard time" => "Africa/Tripoli",
        "egypt standard time" => "Africa/Cairo",
        "south africa standard time" => "Africa/Johannesburg",
        "azores standard time" => "Atlantic/Azores",
        "cape verde standard time" => "Atlantic/Cape_Verde",
        "jordan standard time" => "Asia/Amman",
        "gtb standard time" => "Europe/Bucharest",
        "middle east standard time" => "Asia/Beirut",
        "syria standard time" => "Asia/Damascus",
        "e. europe standard time" => "Europe/Chisinau",
        "israel standard time" => "Asia/Jerusalem",
        "fle standard time" => "Europe/Kyiv",
        "turkey standard time" => "Europe/Istanbul",
        "kaliningrad standard time" => "Europe/Kaliningrad",
        "arab standard time" => "Asia/Riyadh",
        "arabic standard time" => "Asia/Baghdad",
        "russian standard time" => "Europe/Moscow",
        "e. africa standard time" => "Africa/Nairobi",
        "iran standard time" => "Asia/Tehran",
        "arabian standard time" => "Asia/Dubai",
        "astrakhan standard time" => "Europe/Astrakhan",
        "azerbaijan standard time" => "Asia/Baku",
        "russia time zone 3" => "Europe/Samara",
        "mauritius standard time" => "Indian/Mauritius",
        "georgian standard time" => "Asia/Tbilisi",
        "caucasus standard time" => "Asia/Yerevan",
        "afghanistan standard time" => "Asia/Kabul",
        "pakistan standard time" => "Asia/Karachi",
        "ekaterinburg standard time" => "Asia/Yekaterinburg",
        "india standard time" => "Asia/Kolkata",
        "sri lanka standard time" => "Asia/Colombo",
        "nepal standard time" => "Asia/Kathmandu",
        "central asia standard time" => "Asia/Almaty",
        "bangladesh standard time" => "Asia/Dhaka",
        "myanmar standard time" => "Asia/Yangon",
        "se asia standard time" => "Asia/Bangkok",
        "west asia standard time" => "Asia/Tashkent",
        "qyzylorda standard time" => "Asia/Qyzylorda",
        "china standard time" => "Asia/Shanghai",
        "north asia standard time" => "Asia/Krasnoyarsk",
        "singapore standard time" => "Asia/Singapore",
        "w. mongolia standard time" => "Asia/Hovd",
        "taipei standard time" => "Asia/Taipei",
        "ulaanbaatar standard time" => "Asia/Ulaanbaatar",
        "north asia east standard time" => "Asia/Irkutsk",
        "tokyo standard time" | "japan standard time" => "Asia/Tokyo",
        "korea standard time" => "Asia/Seoul",
        "yakutsk standard time" => "Asia/Yakutsk",
        "cen. australia standard time" => "Australia/Adelaide",
        "aus central standard time" => "Australia/Darwin",
        "e. australia standard time" => "Australia/Brisbane",
        "aus eastern standard time" => "Australia/Sydney",
        "tasmania standard time" => "Australia/Hobart",
        "west pacific standard time" => "Pacific/Port_Moresby",
        "vladivostok standard time" => "Asia/Vladivostok",
        "new zealand standard time" => "Pacific/Auckland",
        "chatham islands standard time" => "Pacific/Chatham",
        "central pacific standard time" => "Pacific/Guadalcanal",
        "fiji standard time" => "Pacific/Fiji",
        "tonga standard time" => "Pacific/Tongatapu",
        "samoa standard time" => "Pacific/Apia",
        "line islands standard time" => "Pacific/Kiritimati",
        "kamchatka standard time" => "Asia/Kamchatka",
        "magadan standard time" => "Asia/Magadan",
        "sakhalin standard time" => "Asia/Sakhalin",
        "transbaikal standard time" => "Asia/Chita",
        "tomsk standard time" => "Asia/Tomsk",
        "altai standard time" => "Asia/Barnaul",
        "n. central asia standard time" => "Asia/Novosibirsk",
        "volgograd standard time" => "Europe/Volgograd",
        "saratov standard time" => "Europe/Saratov",
        "alberta standard time" => "America/Edmonton",
        "aleutian standard time" => "America/Adak",
        "aus central w. standard time" => "Australia/Eucla",
        "belarus standard time" => "Europe/Minsk",
        "bougainville standard time" => "Pacific/Bougainville",
        "british columbia standard time" => "America/Vancouver",
        "central america standard time" => "America/Guatemala",
        "central brazil standard time" | "central brazilian standard time" => "America/Cuiaba",
        "cuba standard time" => "America/Havana",
        "dateline standard time" => "Etc/GMT+12",
        "easter island standard time" => "Pacific/Easter",
        "haiti standard time" => "America/Port-au-Prince",
        "lord howe standard time" => "Australia/Lord_Howe",
        "magallanes standard time" => "America/Punta_Arenas",
        "manitoba standard time" => "America/Winnipeg",
        "marquesas standard time" => "Pacific/Marquesas",
        "norfolk standard time" => "Pacific/Norfolk",
        "north korea standard time" => "Asia/Pyongyang",
        "omsk standard time" => "Asia/Omsk",
        "pacific sa standard time" => "America/Santiago",
        "russia time zone 10" => "Asia/Srednekolymsk",
        "russia time zone 11" => "Asia/Kamchatka",
        "saint pierre standard time" => "America/Miquelon",
        "sao tome standard time" => "Africa/Sao_Tome",
        "south sudan standard time" => "Africa/Juba",
        "turks and caicos standard time" => "America/Grand_Turk",
        "us eastern standard time" => "America/Indiana/Indianapolis",
        "w. australia standard time" => "Australia/Perth",
        "west bank standard time" => "Asia/Hebron",
        "utc-11" => "Pacific/Pago_Pago",
        "utc-12" => "Etc/GMT+12",
        "utc-08" => "Etc/GMT+8",
        "utc-09" => "Etc/GMT+9",
        "utc-02" => "Etc/GMT+2",
        "utc+12" => "Etc/GMT-12",
        "utc+13" => "Etc/GMT-13",
        "utc+14" => "Pacific/Kiritimati",
        _ => return None,
    };
    Some(iana)
}

/// Parses a Graph wall-clock datetime, with or without fractional seconds
/// (Graph writes seven fractional digits, `.0000000`).
pub(super) fn parse_graph_naive(value: &str) -> Result<chrono::NaiveDateTime, String> {
    let value = value.trim();
    chrono::NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S%.f")
        .map_err(|_| format!("Invalid date and time '{value}'"))
}

/// Converts one Graph `dateTimeTimeZone` to RFC 3339 with seconds. A value
/// that already carries an offset is rendered as written; a naive value is
/// read in its named zone, taking the first instant when the clocks fall
/// back and refusing a wall time in the spring-forward gap.
fn convert_graph_datetime(value: &GraphDateTimeTimeZone) -> Result<String, String> {
    let date_time = value
        .date_time
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .ok_or_else(|| "Microsoft event has no date and time".to_string())?;
    if let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(date_time) {
        return Ok(parsed.to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
    }
    let naive = parse_graph_naive(date_time)?;
    let zone = resolve_timezone(value.time_zone.as_deref())?;
    use chrono::TimeZone as _;
    match zone.from_local_datetime(&naive) {
        chrono::LocalResult::Single(moment) | chrono::LocalResult::Ambiguous(moment, _) => {
            Ok(moment
                .fixed_offset()
                .to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
        }
        chrono::LocalResult::None => Err(format!(
            "Time '{date_time}' does not exist in its time zone"
        )),
    }
}

/// The `YYYY-MM-DD` date a Graph all-day `dateTimeTimeZone` names, validated
/// as a real calendar date.
fn graph_all_day_date(value: &GraphDateTimeTimeZone) -> Result<chrono::NaiveDate, String> {
    let date_time = value
        .date_time
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .ok_or_else(|| "Microsoft event has no date".to_string())?;
    let stem = date_time.split('T').next().unwrap_or_default();
    let date = chrono::NaiveDate::parse_from_str(stem, "%Y-%m-%d")
        .map_err(|_| format!("Invalid date '{stem}'"))?;
    if date.format("%Y-%m-%d").to_string() != stem {
        return Err(format!("Invalid date '{stem}'"));
    }
    Ok(date)
}

/// The wall-clock date and time a Graph value names in `zone`: an offset
/// value converted into the zone, a naive value read as written.
fn graph_wall_datetime(
    value: &GraphDateTimeTimeZone,
    zone: chrono_tz::Tz,
) -> Result<chrono::NaiveDateTime, String> {
    let date_time = value
        .date_time
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .ok_or_else(|| "Microsoft event has no date and time".to_string())?;
    if let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(date_time) {
        return Ok(parsed.with_timezone(&zone).naive_local());
    }
    parse_graph_naive(date_time)
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphEmailAddress {
    #[serde(default)]
    address: Option<String>,
    #[serde(default)]
    name: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphAttendee {
    #[serde(default)]
    email_address: Option<GraphEmailAddress>,
    #[serde(rename = "type", default)]
    attendee_type: Option<String>,
    #[serde(default)]
    status: Option<GraphResponseStatus>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphResponseStatus {
    #[serde(default)]
    response: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphLocation {
    #[serde(default)]
    display_name: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphBody {
    #[serde(default)]
    content: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphOnlineMeeting {
    #[serde(default)]
    join_url: Option<String>,
}

/// One Graph event. Every field is optional and tolerated when absent: the
/// wire shape is untrusted, and normalization decides what is usable
/// instead of a decode failure rejecting the whole page.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MicrosoftEvent {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    subject: Option<String>,
    #[serde(rename = "iCalUId", default)]
    ical_uid: Option<String>,
    #[serde(default)]
    is_all_day: Option<bool>,
    #[serde(default)]
    is_cancelled: Option<bool>,
    #[serde(default)]
    is_organizer: Option<bool>,
    #[serde(default)]
    response_requested: Option<bool>,
    #[serde(default)]
    show_as: Option<String>,
    #[serde(default)]
    series_master_id: Option<String>,
    #[serde(rename = "type", default)]
    event_kind: Option<String>,
    #[serde(default)]
    start: Option<GraphDateTimeTimeZone>,
    #[serde(default)]
    end: Option<GraphDateTimeTimeZone>,
    #[serde(default)]
    location: Option<GraphLocation>,
    #[serde(default)]
    body: Option<GraphBody>,
    #[serde(default)]
    organizer: Option<GraphAttendee>,
    #[serde(default)]
    attendees: Vec<GraphAttendee>,
    #[serde(default)]
    response_status: Option<GraphResponseStatus>,
    #[serde(default)]
    online_meeting: Option<GraphOnlineMeeting>,
    #[serde(default)]
    online_meeting_url: Option<String>,
    #[serde(default)]
    recurrence: Option<serde_json::Value>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GraphCalendar {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(rename = "isDefaultCalendar", default)]
    is_default_calendar: Option<bool>,
    #[serde(default)]
    can_edit: Option<bool>,
}

/// One Graph collection page (`value` plus the `@odata.nextLink` cursor).
#[derive(Debug, Deserialize)]
struct GraphPage<T> {
    #[serde(default)]
    value: Vec<T>,
    #[serde(rename = "@odata.nextLink", default)]
    next_link: Option<String>,
}

/// One Graph request, owned so a retry can rebuild it exactly: method, URL,
/// `Prefer` header value when one applies, and an optional JSON body.
struct RequestSpec {
    method: reqwest::Method,
    url: url::Url,
    prefer: Option<String>,
    body: Option<serde_json::Value>,
    is_write: bool,
}

impl RequestSpec {
    fn get(url: url::Url, prefer: Option<String>) -> Self {
        Self {
            method: reqwest::Method::GET,
            url,
            prefer,
            body: None,
            is_write: false,
        }
    }

    fn with_body(
        method: reqwest::Method,
        url: url::Url,
        prefer: Option<String>,
        body: Option<serde_json::Value>,
        is_write: bool,
    ) -> Self {
        Self {
            method,
            url,
            prefer,
            body,
            is_write,
        }
    }
}

/// The error for a finished non-success status. A denied write asks for a
/// reconnect (the app's words for a missing write scope); throttling and
/// server faults are transient; a missing or already-deleted event is not
/// found. A persistent 401 with a fresh token lands in `Other`, never in a
/// forced reconnect — see the runner's one-refresh rule.
fn calendar_error_for_status(status: reqwest::StatusCode, is_write: bool) -> CalendarError {
    if is_write && status == reqwest::StatusCode::FORBIDDEN {
        return CalendarError::Other(WRITE_DENIED_MESSAGE.into());
    }
    if status == reqwest::StatusCode::TOO_MANY_REQUESTS || status.is_server_error() {
        CalendarError::Transient(format!("Microsoft Calendar request failed ({status})."))
    } else if status == reqwest::StatusCode::NOT_FOUND || status == reqwest::StatusCode::GONE {
        CalendarError::NotFound(format!("Microsoft Calendar request failed ({status})."))
    } else {
        CalendarError::Other(format!("Microsoft Calendar request failed ({status})."))
    }
}

/// Decodes a successful response, keeping the Google provider's split:
/// an undecodable body is `Other`, a transport failure while reading is
/// transient.
async fn checked_json<T: serde::de::DeserializeOwned>(
    response: reqwest::Response,
) -> CalendarResult<T> {
    response.json::<T>().await.map_err(|error| {
        if error.is_decode() {
            CalendarError::Other(error.to_string())
        } else {
            CalendarError::Transient(error.to_string())
        }
    })
}

impl MicrosoftCalendarProvider {
    /// Waits between retries. In tests with a recorder the delay is noted
    /// and skipped, so a `Retry-After: 2` never costs real seconds.
    async fn wait(&self, delay: Duration) {
        #[cfg(test)]
        if let Some(recorder) = &self.wait_recorder {
            if let Ok(mut waits) = recorder.lock() {
                waits.push(delay);
            }
            return;
        }
        tokio::time::sleep(delay).await;
    }

    /// Runs one Graph request with the provider's retry policy: at most
    /// one token refresh after a 401 (a second 401 is `Other`, and a
    /// rejected refresh is `ReauthenticationRequired`), and at most two
    /// retries after a 429 (any method) or a 5xx (idempotent methods
    /// only, so a POST never repeats after a possible commit), honoring
    /// a numeric `Retry-After` capped at 30s and otherwise backing off
    /// 500ms then 1500ms. A successful response is returned unread for
    /// [`checked_json`]; a 410 answering a DELETE also counts as
    /// success, as on Google.
    async fn execute(&self, request: &RequestSpec) -> CalendarResult<reqwest::Response> {
        let mut refreshed = false;
        let mut retries = 0_usize;
        loop {
            let token = self
                .auth
                .access_token()
                .await
                .map_err(CalendarError::from)?;
            let mut builder = self
                .client
                .request(request.method.clone(), request.url.clone())
                .bearer_auth(&token);
            if let Some(prefer) = &request.prefer {
                builder =
                    builder.header(reqwest::header::HeaderName::from_static("prefer"), prefer);
            }
            if let Some(body) = &request.body {
                builder = builder.json(body);
            }
            let response = builder
                .send()
                .await
                .map_err(|error| CalendarError::Transient(error.to_string()))?;
            let status = response.status();
            if status.is_success() {
                return Ok(response);
            }
            if status == reqwest::StatusCode::UNAUTHORIZED && !refreshed {
                refreshed = true;
                self.auth.expire_access_token(&token);
                continue;
            }
            // A 429 rejects before processing, so it retries for every
            // method. A 5xx may follow a server-side commit, so it
            // retries only for idempotent methods (PATCH here sends the
            // full editable fields); a POST create or RSVP must never
            // repeat on 5xx.
            let idempotent = request.method == reqwest::Method::GET
                || request.method == reqwest::Method::HEAD
                || request.method == reqwest::Method::DELETE
                || request.method == reqwest::Method::PATCH;
            let retryable = status == reqwest::StatusCode::TOO_MANY_REQUESTS
                || (status.is_server_error() && idempotent);
            if retryable && retries < 2 {
                let delay =
                    retry_after_delay(response.headers()).unwrap_or_else(|| retry_backoff(retries));
                retries += 1;
                self.wait(delay).await;
                continue;
            }
            if request.method == reqwest::Method::DELETE && status == reqwest::StatusCode::GONE {
                return Ok(response);
            }
            return Err(calendar_error_for_status(status, request.is_write));
        }
    }

    /// Validates an `@odata.nextLink` before it is followed: it must be the
    /// same origin as the configured base URL (scheme, host, and port), with
    /// no userinfo. A mismatch is refused without sending the token there.
    fn validate_next_link(&self, link: &str) -> CalendarResult<url::Url> {
        let parsed = url::Url::parse(link.trim()).map_err(|error| {
            CalendarError::Other(format!(
                "Microsoft Calendar returned an invalid next page link: {error}"
            ))
        })?;
        let same_origin = parsed.scheme() == self.base_url.scheme()
            && parsed.host_str() == self.base_url.host_str()
            && parsed.port_or_known_default() == self.base_url.port_or_known_default()
            && parsed.username().is_empty()
            && parsed.password().is_none();
        if !same_origin {
            return Err(CalendarError::Other(
                "Microsoft Calendar returned a next page link for another origin".into(),
            ));
        }
        Ok(parsed)
    }

    /// Every page of a Graph collection, following validated
    /// `@odata.nextLink`s. A repeated link is refused, and reading stops
    /// at `max_pages` pages or `max_items` entries, whichever comes first.
    async fn paginate<T: serde::de::DeserializeOwned + Default>(
        &self,
        first: url::Url,
        prefer: Option<String>,
        max_pages: usize,
        max_items: Option<usize>,
    ) -> CalendarResult<Vec<T>> {
        let mut items: Vec<T> = Vec::new();
        let mut visited: HashSet<String> = HashSet::new();
        let mut url = first;
        for _ in 0..max_pages {
            let page: GraphPage<T> =
                checked_json(self.execute(&RequestSpec::get(url, prefer.clone())).await?).await?;
            let reached_limit = match max_items {
                Some(limit) => items.len() + page.value.len() >= limit,
                None => false,
            };
            if let Some(limit) = max_items {
                let remaining = limit.saturating_sub(items.len());
                items.extend(page.value.into_iter().take(remaining));
            } else {
                items.extend(page.value);
            }
            let Some(next) = page
                .next_link
                .as_deref()
                .map(str::trim)
                .filter(|link| !link.is_empty())
            else {
                return Ok(items);
            };
            if reached_limit {
                return Ok(items);
            }
            if !visited.insert(next.to_string()) {
                return Err(CalendarError::Other(
                    "Microsoft Calendar repeated a page".into(),
                ));
            }
            url = self.validate_next_link(next)?;
        }
        Ok(items)
    }
}

/// The delay a `Retry-After` header asks for, in delta-seconds only and
/// capped at 30s; an HTTP-date or malformed value asks for nothing.
fn retry_after_delay(headers: &reqwest::header::HeaderMap) -> Option<Duration> {
    let value = headers.get(reqwest::header::RETRY_AFTER)?.to_str().ok()?;
    let seconds: u64 = value.trim().parse().ok()?;
    Some(Duration::from_secs(seconds.min(MAX_RETRY_AFTER_SECS)))
}

/// The bounded backoff before retry `retry` (0-based): 500ms, then 1500ms.
fn retry_backoff(retry: usize) -> Duration {
    match retry {
        0 => Duration::from_millis(500),
        _ => Duration::from_millis(1500),
    }
}

/// Percent-encodes one Graph ID as a single path segment, refusing an
/// empty one.
fn encode_segment(id: &str, what: &str) -> Result<String, String> {
    let id = id.trim();
    if id.is_empty() {
        return Err(format!("Choose a {what}"));
    }
    Ok(utf8_percent_encode(id, CALENDAR_ID_ENCODE_SET).to_string())
}

/// Schedule IDs are `{calendar_id}:{graph_event_id}` so events stay unique
/// across calendars; recover the Graph ID and refuse IDs from another
/// calendar or an empty one.
fn microsoft_event_id<'a>(calendar_id: &str, schedule_id: &'a str) -> Result<&'a str, String> {
    schedule_id
        .strip_prefix(&format!("{calendar_id}:"))
        .filter(|id| !id.is_empty())
        .ok_or_else(|| "Event does not belong to this calendar".to_string())
}

impl MicrosoftCalendarProvider {
    fn calendars_url(&self) -> CalendarResult<url::Url> {
        self.url("/calendars")
    }

    fn calendar_url(&self, calendar_id: &str) -> CalendarResult<url::Url> {
        let encoded = encode_segment(calendar_id, "calendar").map_err(CalendarError::from)?;
        self.url(&format!("/calendars/{encoded}"))
    }

    fn calendar_events_url(&self, calendar_id: &str) -> CalendarResult<url::Url> {
        let encoded = encode_segment(calendar_id, "calendar").map_err(CalendarError::from)?;
        self.url(&format!("/calendars/{encoded}/events"))
    }

    fn event_url(&self, calendar_id: &str, graph_event_id: &str) -> CalendarResult<url::Url> {
        let encoded = encode_segment(graph_event_id, "event").map_err(CalendarError::from)?;
        let calendar = encode_segment(calendar_id, "calendar").map_err(CalendarError::from)?;
        self.url(&format!("/calendars/{calendar}/events/{encoded}"))
    }

    /// The URL of one event by its composite schedule ID.
    fn scheduled_event_url(
        &self,
        calendar_id: &str,
        schedule_id: &str,
    ) -> CalendarResult<url::Url> {
        let graph_id = microsoft_event_id(calendar_id, schedule_id).map_err(CalendarError::from)?;
        self.event_url(calendar_id, graph_id)
    }

    /// A `calendarView` URL over `[time_min, time_max)` for one calendar,
    /// or for the primary calendar when `calendar_id` is `None`.
    fn calendar_view_url(
        &self,
        calendar_id: Option<&str>,
        time_min: &str,
        time_max: &str,
    ) -> CalendarResult<url::Url> {
        let mut url = match calendar_id {
            Some(calendar_id) => {
                let encoded =
                    encode_segment(calendar_id, "calendar").map_err(CalendarError::from)?;
                self.url(&format!("/calendars/{encoded}/calendarView"))?
            }
            None => self.url("/calendar/calendarView")?,
        };
        url.query_pairs_mut()
            .append_pair("startDateTime", time_min)
            .append_pair("endDateTime", time_max)
            .append_pair("$top", "250");
        Ok(url)
    }
}

/// A trimmed, non-empty field, or `None`.
fn trimmed_non_empty(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

/// An attendee's lowercased address when it is one; Graph carries the
/// address (and display name) under `emailAddress`.
fn attendee_email(attendee: &GraphAttendee) -> Option<String> {
    let email = attendee
        .email_address
        .as_ref()
        .and_then(|address| address.address.as_deref())
        .map(|email| email.trim().to_ascii_lowercase())?;
    email.contains('@').then_some(email)
}

/// The lowercased addresses of the other people on an event: the organizer
/// and attendees, excluding this account, rooms or other resources, and
/// duplicates. Bounded by [`MAX_EVENT_ATTENDEES`].
fn event_people(
    organizer: Option<&GraphAttendee>,
    attendees: &[GraphAttendee],
    account_id: &str,
) -> Vec<String> {
    let self_email = account_id.trim().to_ascii_lowercase();
    let mut people: Vec<String> = Vec::new();
    for person in organizer.into_iter().chain(attendees.iter()) {
        if person
            .attendee_type
            .as_deref()
            .is_some_and(|kind| kind.eq_ignore_ascii_case("resource"))
        {
            continue;
        }
        let Some(email) = attendee_email(person) else {
            continue;
        };
        if email != self_email && !people.contains(&email) {
            people.push(email);
            if people.len() == MAX_EVENT_ATTENDEES {
                break;
            }
        }
    }
    people
}

/// Graph's RSVP vocabulary in the app's own terms; an unknown response
/// reads as no response.
fn known_response(response: Option<&str>) -> Option<&'static str> {
    match response {
        Some("accepted") => Some("accepted"),
        Some("declined") => Some("declined"),
        Some("tentativelyAccepted") => Some("tentative"),
        Some("notResponded") | Some("none") => Some("needsAction"),
        _ => None,
    }
}

/// The RSVP each of `people` gave, from the attendee entries.
fn attendee_responses(attendees: &[GraphAttendee], people: &[String]) -> BTreeMap<String, String> {
    let mut responses = BTreeMap::new();
    for attendee in attendees {
        let (Some(email), Some(status)) = (
            attendee_email(attendee),
            attendee
                .status
                .as_ref()
                .and_then(|status| known_response(status.response.as_deref())),
        ) else {
            continue;
        };
        if people.contains(&email) {
            responses.entry(email).or_insert_with(|| status.to_string());
        }
    }
    responses
}

/// Display names for `people`, keyed by lowercased address, from the
/// organizer and attendee entries.
fn attendee_names(
    organizer: Option<&GraphAttendee>,
    attendees: &[GraphAttendee],
    people: &[String],
) -> BTreeMap<String, String> {
    let mut names = BTreeMap::new();
    for person in organizer.into_iter().chain(attendees.iter()) {
        let (Some(email), Some(name)) = (
            attendee_email(person),
            person
                .email_address
                .as_ref()
                .and_then(|address| trimmed_non_empty(address.name.as_deref())),
        ) else {
            continue;
        };
        if people.contains(&email) {
            names.entry(email).or_insert(name);
        }
    }
    names
}

/// The organizer's lowercased address, when Graph gives one.
fn organizer_address(organizer: Option<&GraphAttendee>) -> Option<String> {
    organizer.and_then(attendee_email)
}

/// The account holder's own RSVP on an event, from its event-level
/// `responseStatus`. An organizer's event-level response (`organizer`)
/// reads as accepted, as does organizing it when Graph omits the status.
fn event_response_status(event: &MicrosoftEvent) -> Option<String> {
    let mapped = event
        .response_status
        .as_ref()
        .and_then(|status| status.response.as_deref())
        .and_then(|response| {
            if response == "organizer" {
                Some("accepted")
            } else {
                known_response(Some(response))
            }
        })
        .map(str::to_string);
    mapped.or_else(|| (event.is_organizer == Some(true)).then(|| "accepted".to_string()))
}

/// Whether the account holder declined this event.
fn self_declined(event: &MicrosoftEvent) -> bool {
    event
        .response_status
        .as_ref()
        .and_then(|status| status.response.as_deref())
        == Some("declined")
}

/// The first usable conference link: an `http`/`https` URL with a host from
/// the online-meeting join URL or the legacy URL field. Anything else
/// (notably a `javascript:` scheme) is refused.
fn conference_url(event: &MicrosoftEvent) -> Option<String> {
    let candidates = [
        event
            .online_meeting
            .as_ref()
            .and_then(|meeting| meeting.join_url.as_deref()),
        event.online_meeting_url.as_deref(),
    ];
    for candidate in candidates.into_iter().flatten() {
        let candidate = candidate.trim();
        if let Ok(url) = url::Url::parse(candidate) {
            if matches!(url.scheme(), "http" | "https") && url.host_str().is_some() {
                return Some(candidate.to_string());
            }
        }
    }
    None
}

/// `writable` is whether this account can write to the calendar; only
/// events it also organizes become editable. Cancelled events and events
/// without a usable start and end are skipped.
fn normalize_event(
    event: MicrosoftEvent,
    account_id: &str,
    calendar_id: &str,
    writable: bool,
) -> Option<ScheduleEvent> {
    if event.is_cancelled == Some(true) {
        return None;
    }
    let graph_id = trimmed_non_empty(event.id.as_deref())?;
    let start_value = event.start.as_ref()?;
    let end_value = event.end.as_ref()?;
    let all_day = event.is_all_day == Some(true);
    let (start, end) = if all_day {
        let start_date = graph_all_day_date(start_value).ok()?;
        let end_date = graph_all_day_date(end_value).ok()?;
        if end_date <= start_date {
            return None;
        }
        (
            start_date.format("%Y-%m-%d").to_string(),
            end_date.format("%Y-%m-%d").to_string(),
        )
    } else {
        let start = convert_graph_datetime(start_value).ok()?;
        let end = convert_graph_datetime(end_value).ok()?;
        let start_at = chrono::DateTime::parse_from_rfc3339(&start).ok()?;
        let end_at = chrono::DateTime::parse_from_rfc3339(&end).ok()?;
        if end_at <= start_at {
            return None;
        }
        (start, end)
    };
    let attendees = event_people(event.organizer.as_ref(), &event.attendees, account_id);
    let response_status = event_response_status(&event);
    let is_organizer = event.is_organizer == Some(true);
    Some(ScheduleEvent {
        series_id: trimmed_non_empty(event.series_master_id.as_deref())
            .map(|master| format!("{calendar_id}:{master}")),
        id: format!("{calendar_id}:{graph_id}"),
        uid: trimmed_non_empty(event.ical_uid.as_deref()),
        account_id: account_id.to_string(),
        calendar_id: calendar_id.to_string(),
        title: trimmed_non_empty(event.subject.as_deref())
            .unwrap_or_else(|| "(No title)".to_string()),
        start,
        end,
        all_day,
        location: event
            .location
            .as_ref()
            .and_then(|location| trimmed_non_empty(location.display_name.as_deref())),
        description: event
            .body
            .as_ref()
            .and_then(|body| trimmed_non_empty(body.content.as_deref())),
        conference_url: conference_url(&event),
        attendees: attendees.clone(),
        attendee_responses: attendee_responses(&event.attendees, &attendees),
        attendee_names: attendee_names(event.organizer.as_ref(), &event.attendees, &attendees),
        organizer: organizer_address(event.organizer.as_ref()),
        response_status: response_status.clone(),
        can_respond: writable
            && !is_organizer
            && event.response_requested != Some(false)
            && response_status.is_some(),
        can_edit: writable && is_organizer,
        source_message_id: None,
        source_task_id: None,
        source_plan_key: None,
        source_sender: None,
        source_domain: None,
        event_type: (event.show_as.as_deref() == Some("oof")).then(|| "outOfOffice".to_string()),
        working_location_type: None,
    })
}

fn normalize_events(
    events: Vec<MicrosoftEvent>,
    account_id: &str,
    calendar_id: &str,
    writable: bool,
) -> Vec<ScheduleEvent> {
    events
        .into_iter()
        .filter_map(|event| normalize_event(event, account_id, calendar_id, writable))
        .collect()
}

/// One event as the daily meeting limit and meeting counts see it.
fn meeting_count_event(event: &MicrosoftEvent) -> MeetingCountEvent {
    let all_day = event.is_all_day == Some(true);
    let (start, end) = if all_day {
        (None, None)
    } else {
        (
            event
                .start
                .as_ref()
                .and_then(|value| convert_graph_datetime(value).ok()),
            event
                .end
                .as_ref()
                .and_then(|value| convert_graph_datetime(value).ok()),
        )
    };
    MeetingCountEvent {
        id: trimmed_non_empty(event.id.as_deref()),
        ical_uid: trimmed_non_empty(event.ical_uid.as_deref()),
        start_date_time: start,
        end_date_time: end,
        cancelled: event.is_cancelled == Some(true),
        transparent: event.show_as.as_deref() == Some("free"),
        non_meeting_type: matches!(event.show_as.as_deref(), Some("oof" | "workingElsewhere")),
        self_declined: self_declined(event),
    }
}

/// The Graph `start`/`end` pair for a create or instance update: all-day
/// dates at UTC midnight, or timed RFC 3339 instants rendered as UTC wall
/// time with `timeZone: "UTC"`.
fn event_times(
    start: &str,
    end: &str,
    all_day: bool,
) -> Result<(serde_json::Value, serde_json::Value), String> {
    if all_day {
        let validated = |value: &str| -> Result<String, String> {
            let date = chrono::NaiveDate::parse_from_str(value.trim(), "%Y-%m-%d")
                .map_err(|_| "Enter a valid event date".to_string())?;
            if date.format("%Y-%m-%d").to_string() != value.trim() {
                return Err("Enter a valid event date".into());
            }
            Ok(date.format("%Y-%m-%d").to_string())
        };
        let start_date = validated(start)?;
        let end_date = validated(end)?;
        let at_midnight = |date: &str| {
            serde_json::json!({
                "dateTime": format!("{date}T00:00:00"),
                "timeZone": "UTC",
            })
        };
        Ok((at_midnight(&start_date), at_midnight(&end_date)))
    } else {
        let to_utc = |value: &str| -> Result<String, String> {
            let parsed = chrono::DateTime::parse_from_rfc3339(value.trim())
                .map_err(|_| "Enter a valid event time".to_string())?;
            Ok(parsed
                .with_timezone(&chrono::Utc)
                .naive_utc()
                .format("%Y-%m-%dT%H:%M:%S")
                .to_string())
        };
        let at_utc = |wall: String| serde_json::json!({ "dateTime": wall, "timeZone": "UTC" });
        Ok((at_utc(to_utc(start)?), at_utc(to_utc(end)?)))
    }
}

/// Attendees for a create body: each requested address as a required
/// attendee, blanks dropped.
fn create_attendees(requested: &[String]) -> Vec<serde_json::Value> {
    requested
        .iter()
        .filter_map(|email| trimmed_non_empty(Some(email.as_str())))
        .map(|email| {
            serde_json::json!({
                "emailAddress": { "address": email },
                "type": "required",
            })
        })
        .collect()
}

/// The shared create/update body. `attendees` is already merged by the
/// caller; a location is sent only when the request names one (update
/// callers overwrite it so a blank location clears the old one).
fn event_body(
    title: &str,
    description: &str,
    location: &str,
    start: &str,
    end: &str,
    all_day: bool,
    attendees: Vec<serde_json::Value>,
) -> Result<serde_json::Value, String> {
    let (start_value, end_value) = event_times(start, end, all_day)?;
    let mut body = serde_json::json!({
        "subject": title.trim(),
        "body": { "contentType": "text", "content": description.trim() },
        "start": start_value,
        "end": end_value,
        "isAllDay": all_day,
        "attendees": attendees,
    });
    if let Some(location) = trimmed_non_empty(Some(location)) {
        body["location"] = serde_json::json!({ "displayName": location });
    }
    Ok(body)
}

fn create_body(request: &CreateCalendarEventRequest) -> Result<serde_json::Value, String> {
    event_body(
        &request.title,
        &request.description,
        &request.location,
        &request.start,
        &request.end,
        request.all_day,
        create_attendees(&request.attendees),
    )
}

/// Keeps the existing attendee records (with their type and RSVP) for
/// people who stay invited, always keeps rooms and the organizer record,
/// and invites new addresses as required.
fn merged_attendees(current: &[serde_json::Value], requested: &[String]) -> Vec<serde_json::Value> {
    let requested_lower: Vec<String> = requested
        .iter()
        .filter_map(|email| trimmed_non_empty(Some(email.as_str())))
        .map(|email| email.to_ascii_lowercase())
        .collect();
    let email_of = |attendee: &serde_json::Value| {
        attendee
            .pointer("/emailAddress/address")
            .and_then(serde_json::Value::as_str)
            .map(|email| email.trim().to_ascii_lowercase())
    };
    let type_of = |attendee: &serde_json::Value| {
        attendee
            .get("type")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_ascii_lowercase()
    };
    let mut merged: Vec<serde_json::Value> = current
        .iter()
        .filter(|attendee| {
            let kind = type_of(attendee);
            kind == "resource"
                || kind == "organizer"
                || email_of(attendee).is_some_and(|email| requested_lower.contains(&email))
        })
        .cloned()
        .collect();
    for email in requested {
        let Some(email) = trimmed_non_empty(Some(email.as_str())) else {
            continue;
        };
        let lower = email.to_ascii_lowercase();
        if !merged
            .iter()
            .any(|attendee| email_of(attendee).as_deref() == Some(lower.as_str()))
        {
            merged.push(serde_json::json!({
                "emailAddress": { "address": email },
                "type": "required",
            }));
        }
    }
    merged
}

/// The patch that replaces an owned occurrence's editable fields.
fn update_patch(
    request: &UpdateCalendarEventRequest,
    current: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let current_attendees = current
        .get("attendees")
        .and_then(serde_json::Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut patch = event_body(
        &request.title,
        &request.description,
        &request.location,
        &request.start,
        &request.end,
        request.all_day,
        merged_attendees(current_attendees, &request.attendees),
    )?;
    // Always send the location: omitting a blank one would leave the
    // old location in place instead of clearing it.
    patch["location"] = serde_json::json!({ "displayName": request.location.trim() });
    Ok(patch)
}

/// The Graph ID of the series master an occurrence belongs to.
fn series_master_id(event: &MicrosoftEvent) -> Result<String, String> {
    trimmed_non_empty(event.series_master_id.as_deref()).ok_or_else(|| DOES_NOT_REPEAT.to_string())
}

impl MicrosoftCalendarProvider {
    /// Loads one event as raw JSON and refuses to continue unless this
    /// calendar organizes it, so invitations are never edited or deleted
    /// for everyone else.
    async fn owned_event(
        &self,
        url: url::Url,
        prefer: String,
    ) -> CalendarResult<serde_json::Value> {
        let raw: serde_json::Value =
            checked_json(self.execute(&RequestSpec::get(url, Some(prefer))).await?).await?;
        let typed: MicrosoftEvent = serde_json::from_value(raw.clone())
            .map_err(|error| CalendarError::Other(error.to_string()))?;
        if typed.is_organizer != Some(true) {
            return Err(CalendarError::Other(NOT_ORGANIZER_MESSAGE.into()));
        }
        Ok(raw)
    }

    /// Loads one event typed, for reads that need no ownership check.
    async fn fetch_raw_event(
        &self,
        url: url::Url,
        prefer: String,
    ) -> CalendarResult<MicrosoftEvent> {
        checked_json(self.execute(&RequestSpec::get(url, Some(prefer))).await?).await
    }

    async fn fetch_calendar_options(
        &self,
        account_id: &str,
    ) -> CalendarResult<Vec<CalendarOption>> {
        let mut url = self.calendars_url()?;
        url.query_pairs_mut()
            .append_pair("$top", "100")
            .append_pair("$select", "id,name,isDefaultCalendar,canEdit");
        let entries: Vec<GraphCalendar> = self
            .paginate(url, None, MAX_CALENDAR_LIST_PAGES, None)
            .await?;
        let mut options = Vec::new();
        for entry in entries {
            let Some(id) = trimmed_non_empty(entry.id.as_deref()) else {
                continue;
            };
            let primary = entry.is_default_calendar.unwrap_or(false);
            options.push(CalendarOption {
                name: entry.name.unwrap_or_default(),
                id,
                account_id: account_id.to_string(),
                primary,
                selected: false,
                availability_selected: primary,
                writable: entry.can_edit.unwrap_or(false),
            });
        }
        Ok(options)
    }

    /// Whether each requested calendar can be written to, from one list
    /// call; a calendar missing from the list is asked about directly.
    async fn resolve_writable(
        &self,
        account_id: &str,
        calendar_ids: &[String],
    ) -> CalendarResult<std::collections::HashMap<String, bool>> {
        let options = self.fetch_calendar_options(account_id).await?;
        let mut writable: std::collections::HashMap<String, bool> = options
            .into_iter()
            .map(|option| (option.id, option.writable))
            .collect();
        for calendar_id in calendar_ids {
            let calendar_id = calendar_id.trim();
            if calendar_id.is_empty() || writable.contains_key(calendar_id) {
                continue;
            }
            let mut url = self.calendar_url(calendar_id)?;
            url.query_pairs_mut().append_pair("$select", "canEdit");
            // A transient failure says nothing about writability, so it
            // propagates like a reauthentication failure instead of
            // caching the calendar as read-only.
            let can_edit = match self.execute(&RequestSpec::get(url, None)).await {
                Ok(response) => match checked_json::<GraphCalendar>(response).await {
                    Ok(calendar) => calendar.can_edit.unwrap_or(false),
                    Err(error)
                        if matches!(
                            error,
                            CalendarError::Transient(_)
                                | CalendarError::ReauthenticationRequired(_)
                        ) =>
                    {
                        return Err(error);
                    }
                    Err(_) => false,
                },
                Err(error)
                    if matches!(
                        error,
                        CalendarError::Transient(_) | CalendarError::ReauthenticationRequired(_)
                    ) =>
                {
                    return Err(error);
                }
                Err(_) => false,
            };
            writable.insert(calendar_id.to_string(), can_edit);
        }
        Ok(writable)
    }

    async fn fetch_schedule_impl(
        &self,
        account_id: &str,
        calendar_ids: &[String],
        time_min: &str,
        time_max: &str,
        time_zone: &str,
    ) -> CalendarResult<Vec<ScheduleEvent>> {
        if !calendar_ids.iter().any(|id| !id.trim().is_empty()) {
            return Ok(Vec::new());
        }
        let writable = self.resolve_writable(account_id, calendar_ids).await?;
        let prefer = prefer_header(Some(time_zone), true);
        let mut schedule = Vec::new();
        for calendar_id in calendar_ids {
            let calendar_id = calendar_id.trim();
            if calendar_id.is_empty() {
                continue;
            }
            let url = self.calendar_view_url(Some(calendar_id), time_min, time_max)?;
            let events: Vec<MicrosoftEvent> = self
                .paginate(
                    url,
                    Some(prefer.clone()),
                    MAX_SCHEDULE_PAGES,
                    Some(MAX_SCHEDULE_EVENTS),
                )
                .await?;
            let can_write = writable.get(calendar_id).copied().unwrap_or(false);
            schedule.extend(normalize_events(events, account_id, calendar_id, can_write));
        }
        schedule.sort_by(|left, right| left.start.cmp(&right.start));
        Ok(schedule)
    }

    async fn patch_event(
        &self,
        url: url::Url,
        patch: serde_json::Value,
        account_id: &str,
        calendar_id: &str,
    ) -> CalendarResult<ScheduleEvent> {
        let response = self
            .execute(&RequestSpec::with_body(
                reqwest::Method::PATCH,
                url,
                Some(prefer_utc_text()),
                Some(patch),
                true,
            ))
            .await?;
        let event: MicrosoftEvent = checked_json(response).await?;
        normalize_event(event, account_id, calendar_id, true).ok_or_else(|| {
            CalendarError::Other(
                "Microsoft saved the event but did not return its details. Refresh the calendar."
                    .into(),
            )
        })
    }
}

#[async_trait]
impl CalendarProvider for MicrosoftCalendarProvider {
    fn kind(&self) -> CalendarProviderKind {
        CalendarProviderKind::Microsoft
    }

    fn capabilities(&self) -> CalendarCapabilities {
        CalendarCapabilities {
            writable: true,
            supports_rsvp: true,
            supports_following_delete: false,
            supports_guest_availability: false,
            supports_created_between: false,
            supports_location_search: false,
            auto_holiday_feeds: false,
        }
    }

    async fn list_calendar_options(&self, account_id: &str) -> CalendarResult<Vec<CalendarOption>> {
        self.fetch_calendar_options(account_id).await
    }

    async fn fetch_schedule(
        &self,
        account_id: &str,
        calendar_ids: &[String],
        time_min: &str,
        time_max: &str,
        time_zone: &str,
    ) -> CalendarResult<Vec<ScheduleEvent>> {
        self.fetch_schedule_impl(account_id, calendar_ids, time_min, time_max, time_zone)
            .await
    }

    async fn fetch_event(
        &self,
        account_id: &str,
        calendar_id: &str,
        schedule_id: &str,
    ) -> CalendarResult<ScheduleEvent> {
        let url = self.scheduled_event_url(calendar_id, schedule_id)?;
        let event = self.fetch_raw_event(url, prefer_utc_text()).await?;
        normalize_event(event, account_id, calendar_id, true).ok_or_else(|| {
            CalendarError::Other("Microsoft returned an event without a start or end.".into())
        })
    }

    async fn create_event(
        &self,
        request: &CreateCalendarEventRequest,
    ) -> CalendarResult<ScheduleEvent> {
        let url = self.calendar_events_url(&request.calendar_id)?;
        let body = create_body(request).map_err(CalendarError::from)?;
        let response = self
            .execute(&RequestSpec::with_body(
                reqwest::Method::POST,
                url,
                Some(prefer_utc_text()),
                Some(body),
                true,
            ))
            .await?;
        let event: MicrosoftEvent = checked_json(response).await?;
        normalize_event(event, &request.account_id, &request.calendar_id, true).ok_or_else(|| {
            CalendarError::Other(
                "Microsoft created an event but did not return its details. Refresh the calendar before trying again."
                    .into(),
            )
        })
    }

    async fn update_event(
        &self,
        request: &UpdateCalendarEventRequest,
    ) -> CalendarResult<ScheduleEvent> {
        let instance_url = self.scheduled_event_url(&request.calendar_id, &request.event_id)?;
        if request.scope == EventChangeScope::Instance {
            let current = self
                .owned_event(instance_url.clone(), prefer_utc_text())
                .await?;
            let patch = update_patch(request, &current).map_err(CalendarError::from)?;
            return self
                .patch_event(
                    instance_url,
                    patch,
                    &request.account_id,
                    &request.calendar_id,
                )
                .await;
        }
        // Series scope edits the master every occurrence expands from, so
        // the instance only supplies which series was edited. The master
        // is read without the UTC timezone preference, keeping its true
        // start and end zones for a DST-accurate shift.
        let instance_raw = self.owned_event(instance_url, prefer_utc_text()).await?;
        let instance: MicrosoftEvent = serde_json::from_value(instance_raw.clone())
            .map_err(|error| CalendarError::Other(error.to_string()))?;
        let master_id = series_master_id(&instance).map_err(CalendarError::from)?;
        let master_url = self.event_url(&request.calendar_id, &master_id)?;
        let master_raw = self
            .owned_event(master_url.clone(), prefer_header(None, true))
            .await?;
        let patch = recurrence::series_update_patch(request, &instance_raw, &master_raw)
            .map_err(CalendarError::from)?;
        self.patch_event(master_url, patch, &request.account_id, &request.calendar_id)
            .await
    }

    async fn delete_event(
        &self,
        calendar_id: &str,
        schedule_id: &str,
        scope: EventDeleteScope,
    ) -> CalendarResult<Option<String>> {
        let instance_url = self.scheduled_event_url(calendar_id, schedule_id)?;
        match scope {
            EventDeleteScope::Following => Err(CalendarError::Unsupported(
                "Deleting this and following events is not yet supported for Microsoft Calendar."
                    .into(),
            )),
            EventDeleteScope::Instance => {
                self.owned_event(instance_url.clone(), prefer_utc_text())
                    .await?;
                self.execute(&RequestSpec::with_body(
                    reqwest::Method::DELETE,
                    instance_url,
                    Some(prefer_utc_text()),
                    None,
                    true,
                ))
                .await?;
                Ok(None)
            }
            EventDeleteScope::Series => {
                let instance_raw = self.owned_event(instance_url, prefer_utc_text()).await?;
                let instance: MicrosoftEvent = serde_json::from_value(instance_raw)
                    .map_err(|error| CalendarError::Other(error.to_string()))?;
                let master_id = series_master_id(&instance).map_err(CalendarError::from)?;
                let master_url = self.event_url(calendar_id, &master_id)?;
                self.owned_event(master_url.clone(), prefer_utc_text())
                    .await?;
                self.execute(&RequestSpec::with_body(
                    reqwest::Method::DELETE,
                    master_url,
                    Some(prefer_utc_text()),
                    None,
                    true,
                ))
                .await?;
                Ok(Some(format!("{calendar_id}:{master_id}")))
            }
        }
    }

    async fn update_response(
        &self,
        account_id: &str,
        calendar_id: &str,
        schedule_id: &str,
        response_status: &str,
    ) -> CalendarResult<ScheduleEvent> {
        let action = match response_status {
            "accepted" => "accept",
            "declined" => "decline",
            "tentative" => "tentativelyAccept",
            _ => return Err(CalendarError::Other("Choose Yes, No, or Maybe".into())),
        };
        let url = self.scheduled_event_url(calendar_id, schedule_id)?;
        let snapshot = self.fetch_raw_event(url.clone(), prefer_utc_text()).await?;
        let invited = snapshot.attendees.iter().any(|attendee| {
            attendee_email(attendee).is_some_and(|email| email.eq_ignore_ascii_case(account_id))
        });
        if snapshot.is_organizer == Some(true) || !invited {
            return Err(CalendarError::Other(
                "This event has no RSVP for your calendar".into(),
            ));
        }
        // The reply is built from this snapshot, never re-read: declining
        // can remove the event from the calendar at once.
        let mut updated = normalize_event(snapshot.clone(), account_id, calendar_id, true)
            .ok_or_else(|| {
                CalendarError::Other("Microsoft returned an event without a start or end.".into())
            })?;
        let mut action_url = url;
        action_url
            .path_segments_mut()
            .map_err(|_| CalendarError::Other("Invalid calendar event URL".into()))?
            .push(action);
        self.execute(&RequestSpec::with_body(
            reqwest::Method::POST,
            action_url,
            Some(prefer_utc_text()),
            Some(serde_json::json!({ "sendResponse": true })),
            true,
        ))
        .await?;
        updated.response_status = Some(response_status.to_string());
        updated.can_respond = true;
        Ok(updated)
    }

    async fn fetch_freebusy(
        &self,
        account_id: &str,
        calendar_ids: Option<&[String]>,
        time_min: &str,
        time_max: &str,
        time_zone: &str,
        drive_time_buffer_minutes: u32,
    ) -> CalendarResult<FreeBusyResult> {
        self.fetch_freebusy_impl(
            account_id,
            calendar_ids,
            time_min,
            time_max,
            time_zone,
            drive_time_buffer_minutes,
        )
        .await
    }

    async fn fetch_meeting_count_events(
        &self,
        _account_id: &str,
        calendar_id: Option<&str>,
        time_min: &str,
        time_max: &str,
        time_zone: &str,
    ) -> CalendarResult<Vec<MeetingCountEvent>> {
        let calendar_id = calendar_id.map(str::trim).filter(|id| !id.is_empty());
        let url = self.calendar_view_url(calendar_id, time_min, time_max)?;
        let prefer = prefer_header(Some(time_zone), true);
        let events: Vec<MicrosoftEvent> = self
            .paginate(url, Some(prefer), MAX_MEETING_COUNT_PAGES, None)
            .await?;
        Ok(events.iter().map(meeting_count_event).collect())
    }

    async fn find_invitation(
        &self,
        account_id: &str,
        uid: &str,
    ) -> CalendarResult<Option<ScheduleEvent>> {
        if uid.trim().is_empty() || uid.len() > 1024 || uid.chars().any(char::is_control) {
            return Ok(None);
        }
        let mut primary_url = self.url("/calendar")?;
        primary_url
            .query_pairs_mut()
            .append_pair("$select", "id,canEdit");
        let primary: GraphCalendar =
            checked_json(self.execute(&RequestSpec::get(primary_url, None)).await?).await?;
        let Some(real_id) = trimmed_non_empty(primary.id.as_deref()) else {
            return Ok(None);
        };
        let writable = primary.can_edit.unwrap_or(false);
        let escaped = uid.replace('\'', "''");
        let mut url = self.url("/calendar/events")?;
        url.query_pairs_mut()
            .append_pair("$filter", &format!("iCalUId eq '{escaped}'"))
            .append_pair("$top", "1");
        let page: GraphPage<MicrosoftEvent> = checked_json(
            self.execute(&RequestSpec::get(url, Some(prefer_utc_text())))
                .await?,
        )
        .await?;
        let first = page.value.into_iter().next();
        Ok(match first {
            Some(event) => normalize_event(event, account_id, &real_id, writable),
            None => None,
        })
    }

    async fn validate_rescheduling_event(
        &self,
        calendar_id: &str,
        event_id: &str,
    ) -> CalendarResult<()> {
        let url = self.scheduled_event_url(calendar_id, event_id)?;
        let raw = self.owned_event(url, prefer_utc_text()).await?;
        let typed: MicrosoftEvent =
            serde_json::from_value(raw).map_err(|error| CalendarError::Other(error.to_string()))?;
        if typed.event_kind.as_deref() == Some("seriesMaster") {
            return Err(CalendarError::Other(RESCHEDULE_SERIES_MESSAGE.into()));
        }
        if typed
            .recurrence
            .as_ref()
            .is_some_and(|recurrence| !recurrence.is_null())
        {
            return Err(CalendarError::Other(RESCHEDULE_SERIES_MESSAGE.into()));
        }
        Ok(())
    }

    async fn fetch_series_recurrence(
        &self,
        calendar_id: &str,
        series_id: &str,
    ) -> CalendarResult<Vec<String>> {
        recurrence::fetch_series_recurrence_impl(self, calendar_id, series_id).await
    }
}
