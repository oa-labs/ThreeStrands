use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::auth::OAuthCredential;
use crate::models::BusyInterval;

use super::{
    calendar_client, checked_json, events_url, FreeBusyResult, GoogleAttendee, GoogleEventTime,
};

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
mod tests;
