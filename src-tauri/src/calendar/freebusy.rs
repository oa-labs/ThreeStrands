use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::auth::OAuthCredential;
use crate::models::BusyInterval;

use super::{calendar_client, checked_json, events_url, GoogleAttendee, GoogleEventTime};

const FREEBUSY_URL: &str = "https://www.googleapis.com/calendar/v3/freeBusy";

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

#[derive(Debug, Clone)]
pub struct FreeBusyResult {
    pub busy: Vec<BusyInterval>,
    pub checked_calendar_count: usize,
    /// Selected calendars whose busy times could not be read.
    pub unchecked_calendar_ids: Vec<String>,
    pub errors: Vec<String>,
}

/// Google-managed holiday subscriptions identify the feed in the calendar ID,
/// independently of country or translated display name. No feed is invented
/// for an account that has not subscribed to one.
pub(crate) fn is_holiday_calendar(id: &str) -> bool {
    id.to_ascii_lowercase()
        .ends_with("#holiday@group.v.calendar.google.com")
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

#[cfg(test)]
mod tests {
    use super::*;

    fn located_event() -> serde_json::Value {
        serde_json::json!({
            "location": "123 Main Street",
            "start": {"dateTime": "2099-09-21T14:00:00-04:00"},
            "end": {"dateTime": "2099-09-21T15:00:00-04:00"}
        })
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
        }))
        .unwrap();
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
