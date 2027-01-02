use chrono::TimeZone as _;

use crate::models::UpdateCalendarEventRequest;

use super::{
    checked_json, graph_all_day_date, graph_wall_datetime, merged_attendees, microsoft_event_id,
    resolve_timezone, trimmed_non_empty, CalendarError, CalendarResult, GraphDateTimeTimeZone,
    MicrosoftCalendarProvider, RequestSpec,
};

pub(super) const DOES_NOT_REPEAT: &str = "This event doesn't repeat.";
const SERIES_TIME_SWITCH: &str =
    "To switch a repeating event between all-day and timed, change one event at a time.";
const SERIES_DETAILS_MISSING: &str =
    "Microsoft returned the series without its start or end. Refresh the calendar.";
const RECURRENCE_FORM: &str = "Microsoft returned the series recurrence in an unexpected form";

/// Reads a series master's Graph `patternedRecurrence` and converts it to
/// the RFC 5545 `RRULE` line the app summarizes. No recurrence reads as no
/// lines; a malformed or out-of-range rule is refused rather than guessed.
pub(super) async fn fetch_series_recurrence_impl(
    provider: &MicrosoftCalendarProvider,
    calendar_id: &str,
    series_id: &str,
) -> CalendarResult<Vec<String>> {
    let graph_id = microsoft_event_id(calendar_id, series_id).map_err(CalendarError::from)?;
    let mut url = provider.event_url(calendar_id, graph_id)?;
    url.query_pairs_mut().append_pair("$select", "recurrence");
    let raw: serde_json::Value = checked_json(
        provider
            .execute(&RequestSpec::get(
                url,
                Some(super::prefer_header(None, true)),
            ))
            .await?,
    )
    .await?;
    graph_recurrence_lines(raw.get("recurrence")).map_err(CalendarError::from)
}

fn int_field(object: &serde_json::Map<String, serde_json::Value>, key: &str) -> Option<i64> {
    let value = object.get(key)?;
    if let Some(int) = value.as_i64() {
        return Some(int);
    }
    let float = value.as_f64()?;
    (float.fract() == 0.0).then_some(float as i64)
}

fn str_field<'a>(
    object: &'a serde_json::Map<String, serde_json::Value>,
    key: &str,
) -> Option<&'a str> {
    object.get(key).and_then(serde_json::Value::as_str)
}

/// A Graph weekday name as its RFC 5545 code.
fn weekday_code(name: &str) -> Option<&'static str> {
    match name.trim().to_ascii_lowercase().as_str() {
        "monday" => Some("MO"),
        "tuesday" => Some("TU"),
        "wednesday" => Some("WE"),
        "thursday" => Some("TH"),
        "friday" => Some("FR"),
        "saturday" => Some("SA"),
        "sunday" => Some("SU"),
        _ => None,
    }
}

fn weekday_order(code: &str) -> usize {
    match code {
        "MO" => 0,
        "TU" => 1,
        "WE" => 2,
        "TH" => 3,
        "FR" => 4,
        "SA" => 5,
        _ => 6,
    }
}

/// The `daysOfWeek` of a Graph pattern as canonical codes in week order.
/// Absent reads as none; a non-list or unknown name is refused.
fn pattern_weekdays(
    pattern: &serde_json::Map<String, serde_json::Value>,
) -> Result<Vec<&'static str>, String> {
    let Some(days) = pattern.get("daysOfWeek").filter(|value| !value.is_null()) else {
        return Ok(Vec::new());
    };
    let Some(days) = days.as_array() else {
        return Err(RECURRENCE_FORM.into());
    };
    let mut codes: Vec<&'static str> = Vec::new();
    for day in days {
        let Some(name) = day.as_str() else {
            return Err(RECURRENCE_FORM.into());
        };
        let Some(code) = weekday_code(name) else {
            return Err(RECURRENCE_FORM.into());
        };
        if !codes.contains(&code) {
            codes.push(code);
        }
    }
    codes.sort_by_key(|code| weekday_order(code));
    Ok(codes)
}

/// A Graph relative-pattern `index` as its RRULE ordinal.
fn ordinal_index(pattern: &serde_json::Map<String, serde_json::Value>) -> Result<i64, String> {
    let index = str_field(pattern, "index")
        .map(str::trim)
        .filter(|index| !index.is_empty())
        .ok_or_else(|| RECURRENCE_FORM.to_string())?;
    match index.to_ascii_lowercase().as_str() {
        "first" => Ok(1),
        "second" => Ok(2),
        "third" => Ok(3),
        "fourth" => Ok(4),
        "fifth" => Ok(5),
        "last" => Ok(-1),
        _ => Err(RECURRENCE_FORM.into()),
    }
}

fn bounded_int(
    object: &serde_json::Map<String, serde_json::Value>,
    key: &str,
    min: i64,
    max: i64,
) -> Result<i64, String> {
    let value = int_field(object, key).ok_or_else(|| RECURRENCE_FORM.to_string())?;
    (min..=max)
        .contains(&value)
        .then_some(value)
        .ok_or_else(|| RECURRENCE_FORM.to_string())
}

/// Converts a Graph `patternedRecurrence` value to one `RRULE:` line, the
/// shape `src/recurrenceSummary.ts` describes: daily, weekly with
/// `BYDAY`, absolute monthly with `BYMONTHDAY`, relative monthly with an
/// ordinal `BYDAY`, absolute yearly with `BYMONTH`/`BYMONTHDAY`, and
/// relative yearly with both. `INTERVAL` appears only above 1; the range
/// becomes `COUNT` (numbered), `UNTIL` (end date, as `YYYYMMDD`), or
/// nothing (no end).
pub(super) fn graph_recurrence_lines(
    recurrence: Option<&serde_json::Value>,
) -> Result<Vec<String>, String> {
    let Some(recurrence) = recurrence.filter(|value| !value.is_null()) else {
        return Ok(Vec::new());
    };
    let Some(recurrence) = recurrence.as_object() else {
        return Err(RECURRENCE_FORM.into());
    };
    let Some(pattern) = recurrence
        .get("pattern")
        .filter(|value| !value.is_null())
        .and_then(serde_json::Value::as_object)
    else {
        return Err(RECURRENCE_FORM.into());
    };
    let kind = str_field(pattern, "type")
        .map(str::trim)
        .filter(|kind| !kind.is_empty())
        .ok_or_else(|| RECURRENCE_FORM.to_string())?
        .to_ascii_lowercase();
    let interval = match pattern.get("interval").filter(|value| !value.is_null()) {
        Some(_) => bounded_int(pattern, "interval", 1, 999)?,
        None => 1,
    };
    let mut parts: Vec<String> = Vec::new();
    let weekdays = pattern_weekdays(pattern)?;
    match kind.as_str() {
        "daily" => parts.push("FREQ=DAILY".into()),
        "weekly" => {
            parts.push("FREQ=WEEKLY".into());
            if !weekdays.is_empty() {
                parts.push(format!("BYDAY={}", weekdays.join(",")));
            }
        }
        "absolutemonthly" => {
            parts.push("FREQ=MONTHLY".into());
            parts.push(format!(
                "BYMONTHDAY={}",
                bounded_int(pattern, "dayOfMonth", 1, 31)?
            ));
        }
        "relativemonthly" => {
            parts.push("FREQ=MONTHLY".into());
            if weekdays.len() != 1 {
                return Err(RECURRENCE_FORM.into());
            }
            let Some(weekday) = weekdays.iter().next() else {
                return Err(RECURRENCE_FORM.into());
            };
            parts.push(format!("BYDAY={}{weekday}", ordinal_index(pattern)?,));
        }
        "absoluteyearly" => {
            parts.push("FREQ=YEARLY".into());
            parts.push(format!("BYMONTH={}", bounded_int(pattern, "month", 1, 12)?));
            parts.push(format!(
                "BYMONTHDAY={}",
                bounded_int(pattern, "dayOfMonth", 1, 31)?
            ));
        }
        "relativeyearly" => {
            parts.push("FREQ=YEARLY".into());
            parts.push(format!("BYMONTH={}", bounded_int(pattern, "month", 1, 12)?));
            if weekdays.len() != 1 {
                return Err(RECURRENCE_FORM.into());
            }
            let Some(weekday) = weekdays.iter().next() else {
                return Err(RECURRENCE_FORM.into());
            };
            parts.push(format!("BYDAY={}{weekday}", ordinal_index(pattern)?,));
        }
        _ => return Err(RECURRENCE_FORM.into()),
    }
    if interval > 1 {
        parts.insert(1, format!("INTERVAL={interval}"));
    }
    let range = recurrence.get("range").filter(|value| !value.is_null());
    match range {
        None => {}
        Some(range) => {
            let Some(range) = range.as_object() else {
                return Err(RECURRENCE_FORM.into());
            };
            let range_kind = str_field(range, "type")
                .map(str::trim)
                .filter(|kind| !kind.is_empty())
                .ok_or_else(|| RECURRENCE_FORM.to_string())?
                .to_ascii_lowercase();
            match range_kind.as_str() {
                "noend" => {}
                "numbered" => {
                    parts.push(format!(
                        "COUNT={}",
                        bounded_int(range, "numberOfOccurrences", 1, 9999)?
                    ));
                }
                "enddate" => {
                    let end = str_field(range, "endDate")
                        .map(str::trim)
                        .filter(|end| !end.is_empty())
                        .ok_or_else(|| RECURRENCE_FORM.to_string())?;
                    let stem = end.split('T').next().unwrap_or_default();
                    let date = chrono::NaiveDate::parse_from_str(stem, "%Y-%m-%d")
                        .map_err(|_| RECURRENCE_FORM.to_string())?;
                    if date.format("%Y-%m-%d").to_string() != stem {
                        return Err(RECURRENCE_FORM.into());
                    }
                    parts.push(format!("UNTIL={}", date.format("%Y%m%d")));
                }
                _ => return Err(RECURRENCE_FORM.into()),
            }
        }
    }
    Ok(vec![format!("RRULE:{}", parts.join(";"))])
}

fn typed_event(value: &serde_json::Value) -> Result<super::MicrosoftEvent, String> {
    serde_json::from_value(value.clone()).map_err(|_| SERIES_DETAILS_MISSING.to_string())
}

fn graph_time(event: &serde_json::Value, key: &str) -> Result<GraphDateTimeTimeZone, String> {
    let value = event
        .get(key)
        .filter(|value| value.is_object())
        .ok_or_else(|| SERIES_DETAILS_MISSING.to_string())?;
    serde_json::from_value(value.clone()).map_err(|_| SERIES_DETAILS_MISSING.to_string())
}

/// The zone a master time is written in plus the name to preserve on the
/// patch: Graph's own `timeZone` string when it gives one, else the
/// resolved zone's IANA name.
fn master_zone(value: &GraphDateTimeTimeZone) -> Result<(chrono_tz::Tz, String), String> {
    let zone = resolve_timezone(value.time_zone.as_deref())
        .map_err(|_| SERIES_DETAILS_MISSING.to_string())?;
    let preserved =
        trimmed_non_empty(value.time_zone.as_deref()).unwrap_or_else(|| zone.to_string());
    Ok((zone, preserved))
}

/// Reads a Graph time as an instant, then as wall time in `target`.
fn instant_in_zone(
    value: &GraphDateTimeTimeZone,
    source_zone: chrono_tz::Tz,
    target: chrono_tz::Tz,
) -> Result<chrono::NaiveDateTime, String> {
    let date_time = value
        .date_time
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .ok_or_else(|| SERIES_DETAILS_MISSING.to_string())?;
    if let Ok(parsed) = chrono::DateTime::parse_from_rfc3339(date_time) {
        return Ok(parsed.with_timezone(&target).naive_local());
    }
    let wall =
        super::parse_graph_naive(date_time).map_err(|_| SERIES_DETAILS_MISSING.to_string())?;
    match source_zone.from_local_datetime(&wall) {
        chrono::LocalResult::Single(moment) | chrono::LocalResult::Ambiguous(moment, _) => {
            Ok(moment.with_timezone(&target).naive_local())
        }
        chrono::LocalResult::None => Err("Enter a valid event start time".into()),
    }
}

enum OriginalStart {
    Date(chrono::NaiveDate),
    Wall(chrono::NaiveDateTime),
}

/// When the edited occurrence was originally scheduled, in the master's
/// terms: Graph's `originalStart` string (with its
/// `originalStartTimeZone`) for an exception occurrence, else the
/// occurrence's own `start`.
fn original_start(
    instance: &serde_json::Value,
    all_day: bool,
    master_zone_tz: chrono_tz::Tz,
) -> Result<OriginalStart, String> {
    let parsed: GraphDateTimeTimeZone = if let Some(original) = instance
        .get("originalStart")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
    {
        let zone_name = instance
            .get("originalStartTimeZone")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .or_else(|| {
                instance
                    .get("start")
                    .and_then(|start| start.get("timeZone"))
                    .and_then(serde_json::Value::as_str)
                    .map(str::trim)
                    .filter(|text| !text.is_empty())
            });
        GraphDateTimeTimeZone {
            date_time: Some(original.to_string()),
            time_zone: zone_name.map(str::to_string),
        }
    } else {
        let candidate = instance
            .get("start")
            .filter(|value| value.is_object())
            .ok_or_else(|| DOES_NOT_REPEAT.to_string())?;
        serde_json::from_value(candidate.clone()).map_err(|_| DOES_NOT_REPEAT.to_string())?
    };
    if all_day {
        return graph_all_day_date(&parsed)
            .map(OriginalStart::Date)
            .map_err(|_| DOES_NOT_REPEAT.to_string());
    }
    let source_zone =
        resolve_timezone(parsed.time_zone.as_deref()).map_err(|_| DOES_NOT_REPEAT.to_string())?;
    instant_in_zone(&parsed, source_zone, master_zone_tz)
        .map(OriginalStart::Wall)
        .map_err(|_| DOES_NOT_REPEAT.to_string())
}

/// The patch that applies an instance edit to the whole series. The
/// master's start is its first occurrence, so the edit is applied as a
/// wall-clock change there: the whole-day shift from the occurrence's
/// original date to the requested date, the requested time of day, and
/// the requested duration, keeping the master's own `timeZone` names and
/// leaving its recurrence untouched.
pub(super) fn series_update_patch(
    request: &UpdateCalendarEventRequest,
    instance: &serde_json::Value,
    master: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let instance_typed = typed_event(instance)?;
    if trimmed_non_empty(instance_typed.series_master_id.as_deref()).is_none() {
        return Err(DOES_NOT_REPEAT.into());
    }
    let master_typed = typed_event(master)?;
    let master_all_day = master_typed.is_all_day == Some(true);
    if request.all_day != master_all_day {
        return Err(SERIES_TIME_SWITCH.into());
    }
    let master_start = graph_time(master, "start")?;
    let master_end = graph_time(master, "end")?;
    let (start_zone, start_zone_name) = master_zone(&master_start)?;
    let (end_zone, end_zone_name) = master_zone(&master_end)?;
    let (start_patch, end_patch) = if master_all_day {
        let OriginalStart::Date(original_date) = original_start(instance, true, start_zone)? else {
            return Err(DOES_NOT_REPEAT.into());
        };
        let request_start = chrono::NaiveDate::parse_from_str(request.start.trim(), "%Y-%m-%d")
            .map_err(|_| "Enter a valid event start date".to_string())?;
        let request_end = chrono::NaiveDate::parse_from_str(request.end.trim(), "%Y-%m-%d")
            .map_err(|_| "Enter a valid event end date".to_string())?;
        let master_start_date =
            graph_all_day_date(&master_start).map_err(|_| SERIES_DETAILS_MISSING.to_string())?;
        let shift = (request_start - original_date).num_days();
        let new_start = master_start_date
            .checked_add_signed(chrono::TimeDelta::days(shift))
            .ok_or_else(|| SERIES_DETAILS_MISSING.to_string())?;
        let span = (request_end - request_start).num_days();
        let new_end = new_start
            .checked_add_signed(chrono::TimeDelta::days(span))
            .ok_or_else(|| SERIES_DETAILS_MISSING.to_string())?;
        let day = |date: chrono::NaiveDate, zone_name: &str| {
            serde_json::json!({
                "dateTime": format!("{}T00:00:00", date.format("%Y-%m-%d")),
                "timeZone": zone_name,
            })
        };
        (
            day(new_start, &start_zone_name),
            day(new_end, &end_zone_name),
        )
    } else {
        let OriginalStart::Wall(original_wall) = original_start(instance, false, start_zone)?
        else {
            return Err(DOES_NOT_REPEAT.into());
        };
        let request_start = chrono::DateTime::parse_from_rfc3339(request.start.trim())
            .map_err(|_| "Enter a valid event start time".to_string())?;
        let request_end = chrono::DateTime::parse_from_rfc3339(request.end.trim())
            .map_err(|_| "Enter a valid event end time".to_string())?;
        let master_start_wall = graph_wall_datetime(&master_start, start_zone)
            .map_err(|_| SERIES_DETAILS_MISSING.to_string())?;
        let requested_wall = request_start.with_timezone(&start_zone).naive_local();
        let shift = (requested_wall.date() - original_wall.date()).num_days();
        let new_start_date = master_start_wall
            .date()
            .checked_add_signed(chrono::TimeDelta::days(shift))
            .ok_or_else(|| SERIES_DETAILS_MISSING.to_string())?;
        let new_start_wall = new_start_date.and_time(requested_wall.time());
        let new_start = match start_zone.from_local_datetime(&new_start_wall) {
            chrono::LocalResult::Single(moment) | chrono::LocalResult::Ambiguous(moment, _) => {
                moment
            }
            chrono::LocalResult::None => {
                return Err("Enter a valid event start time".into());
            }
        };
        let duration = request_end.timestamp() - request_start.timestamp();
        let new_end_timestamp = new_start
            .timestamp()
            .checked_add(duration)
            .ok_or_else(|| SERIES_DETAILS_MISSING.to_string())?;
        let new_end_wall = match end_zone.timestamp_opt(new_end_timestamp, 0) {
            chrono::LocalResult::Single(moment) | chrono::LocalResult::Ambiguous(moment, _) => {
                moment.naive_local()
            }
            chrono::LocalResult::None => {
                return Err("Enter a valid event end time".into());
            }
        };
        (
            serde_json::json!({
                "dateTime": new_start_wall.format("%Y-%m-%dT%H:%M:%S").to_string(),
                "timeZone": start_zone_name,
            }),
            serde_json::json!({
                "dateTime": new_end_wall.format("%Y-%m-%dT%H:%M:%S").to_string(),
                "timeZone": end_zone_name,
            }),
        )
    };
    let master_attendees = master
        .get("attendees")
        .and_then(serde_json::Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut patch = serde_json::json!({
        "subject": request.title.trim(),
        "body": { "contentType": "text", "content": request.description.trim() },
        "start": start_patch,
        "end": end_patch,
        "isAllDay": master_all_day,
        "attendees": merged_attendees(master_attendees, &request.attendees),
    });
    // Always send the location: omitting a blank one would leave the
    // old location in place instead of clearing it.
    patch["location"] = serde_json::json!({ "displayName": request.location.trim() });
    Ok(patch)
}
