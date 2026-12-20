use crate::models::UpdateCalendarEventRequest;

use super::merged_attendees;

/// Bounds a series master's recurrence lines before they reach the client;
/// Google sends an RRULE plus any EXDATE/RDATE lines, far fewer than this.
const MAX_RECURRENCE_LINES: usize = 32;
const MAX_RECURRENCE_LINE_BYTES: usize = 1024;

/// The recurrence lines of a series master event, as Google reports them.
/// The response is untrusted: a master with no recurrence reads as no
/// lines, non-string entries are dropped, and a list past the bounds is
/// refused rather than truncated so a garbled reply never reads as a rule.
pub(super) fn recurrence_lines(event: &serde_json::Value) -> Result<Vec<String>, String> {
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

pub(super) fn validate_rescheduling_resource(event: &serde_json::Value) -> Result<(), String> {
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

pub(super) const DOES_NOT_REPEAT: &str = "This event doesn't repeat.";
pub(super) const SERIES_TIME_SWITCH: &str =
    "To switch a repeating event between all-day and timed, change one event at a time.";
pub(super) const SERIES_DETAILS_MISSING: &str =
    "Google returned the series without its start or end. Refresh the calendar.";
pub(super) const SERIES_RECURRENCE_MISSING: &str =
    "Google returned the series without a recurrence rule. Refresh the calendar.";
pub(super) const SERIES_RECURRENCE_UNSUPPORTED: &str =
    "This series uses a recurrence rule ThreeStrands cannot split safely.";

/// The Google ID of the series master an instance belongs to. Anything else
/// is outside data, refused without touching the series.
pub(super) fn recurring_master_id(event: &serde_json::Value) -> Result<String, String> {
    event
        .get("recurringEventId")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .ok_or_else(|| DOES_NOT_REPEAT.to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum OriginalStart {
    Date(chrono::NaiveDate),
    DateTime(chrono::DateTime<chrono::FixedOffset>),
}

/// When the edited occurrence was originally scheduled to start, as Google
/// reports it on the instance.
pub(super) fn original_start(event: &serde_json::Value) -> Result<OriginalStart, String> {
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
pub(super) fn series_update_patch(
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum FollowingDeletePlan {
    /// The chosen occurrence is at or before the series master's start,
    /// so deleting this and following deletes the entire series.
    DeleteMaster,
    /// Truncate the master's recurrence lines so no occurrence starts at
    /// or after the chosen occurrence's original start.
    TruncateMaster(Vec<String>),
}

fn parse_rrule_until_datetime(
    raw: &str,
    master_zone: Option<&GoogleZone>,
) -> Option<chrono::DateTime<chrono::Utc>> {
    if let Some(stem) = raw.strip_suffix('Z').or_else(|| raw.strip_suffix('z')) {
        let naive = chrono::NaiveDateTime::parse_from_str(stem, "%Y%m%dT%H%M%S").ok()?;
        return Some(naive.and_utc());
    }
    let naive = chrono::NaiveDateTime::parse_from_str(raw, "%Y%m%dT%H%M%S").ok()?;
    let zone = master_zone?;
    zone.datetime(naive)
        .ok()
        .map(|dt| dt.with_timezone(&chrono::Utc))
}

fn parse_rdate_datetime(
    raw: &str,
    tzid: Option<chrono_tz::Tz>,
    master_zone: Option<&GoogleZone>,
) -> Result<chrono::DateTime<chrono::Utc>, String> {
    if let Some(stem) = raw.strip_suffix('Z').or_else(|| raw.strip_suffix('z')) {
        let naive = chrono::NaiveDateTime::parse_from_str(stem, "%Y%m%dT%H%M%S")
            .map_err(|_| SERIES_RECURRENCE_UNSUPPORTED.to_string())?;
        return Ok(naive.and_utc());
    }
    let naive = chrono::NaiveDateTime::parse_from_str(raw, "%Y%m%dT%H%M%S")
        .map_err(|_| SERIES_RECURRENCE_UNSUPPORTED.to_string())?;
    if let Some(tz) = tzid {
        return GoogleZone::Named(tz)
            .datetime(naive)
            .map(|dt| dt.with_timezone(&chrono::Utc))
            .map_err(|_| SERIES_RECURRENCE_UNSUPPORTED.to_string());
    }
    let zone = master_zone.ok_or_else(|| SERIES_RECURRENCE_UNSUPPORTED.to_string())?;
    zone.datetime(naive)
        .map(|dt| dt.with_timezone(&chrono::Utc))
        .map_err(|_| SERIES_RECURRENCE_UNSUPPORTED.to_string())
}

fn rdate_tzid(header: &str) -> Result<Option<chrono_tz::Tz>, String> {
    for param in header.split(';').skip(1) {
        if let Some((key, value)) = param.split_once('=') {
            if key.trim().eq_ignore_ascii_case("TZID") {
                let tz = value
                    .trim()
                    .parse::<chrono_tz::Tz>()
                    .map_err(|_| SERIES_RECURRENCE_UNSUPPORTED.to_string())?;
                return Ok(Some(tz));
            }
        }
    }
    Ok(None)
}

/// Computes how to delete an occurrence and every following occurrence of a
/// recurring series: either deleting the master directly (when targeting the
/// first occurrence or earlier), or truncating `RRULE` with `UNTIL` (stripping
/// `COUNT` and never extending an already-earlier `UNTIL`) and pruning future
/// `RDATE` entries.
pub(super) fn following_delete_plan(
    instance: &serde_json::Value,
    master: &serde_json::Value,
) -> Result<FollowingDeletePlan, String> {
    let missing = || SERIES_DETAILS_MISSING.to_string();
    let orig = original_start(instance)?;
    let master_start = master
        .get("start")
        .filter(|value| value.is_object())
        .ok_or_else(missing)?;
    enum Cutoff {
        DateTime {
            orig_utc: chrono::DateTime<chrono::Utc>,
            until_utc: chrono::DateTime<chrono::Utc>,
            until: String,
            master_zone: Option<GoogleZone>,
        },
        Date {
            orig_date: chrono::NaiveDate,
            until_date: chrono::NaiveDate,
            until: String,
        },
    }
    let cutoff = if let Some(date_time) = master_start
        .get("dateTime")
        .and_then(serde_json::Value::as_str)
    {
        let master_dt = chrono::DateTime::parse_from_rfc3339(date_time).map_err(|_| missing())?;
        let OriginalStart::DateTime(orig_dt) = orig else {
            return Err(missing());
        };
        if orig_dt <= master_dt {
            return Ok(FollowingDeletePlan::DeleteMaster);
        }
        let orig_utc = orig_dt.with_timezone(&chrono::Utc);
        let until_utc = orig_utc - chrono::TimeDelta::seconds(1);
        Cutoff::DateTime {
            orig_utc,
            until_utc,
            until: until_utc.format("%Y%m%dT%H%M%SZ").to_string(),
            master_zone: GoogleZone::from_time(master_start).ok(),
        }
    } else if let Some(date) = master_start.get("date").and_then(serde_json::Value::as_str) {
        let master_date =
            chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").map_err(|_| missing())?;
        let OriginalStart::Date(orig_date) = orig else {
            return Err(missing());
        };
        if orig_date <= master_date {
            return Ok(FollowingDeletePlan::DeleteMaster);
        }
        let until_date = orig_date.pred_opt().ok_or_else(missing)?;
        Cutoff::Date {
            orig_date,
            until_date,
            until: until_date.format("%Y%m%d").to_string(),
        }
    } else {
        return Err(missing());
    };

    let lines = recurrence_lines(master)?;
    let mut updated = Vec::with_capacity(lines.len());
    let mut saw_rrule = false;

    for line in lines {
        let trimmed = line.trim();
        let upper = trimmed.to_ascii_uppercase();
        if let Some(body) = upper
            .starts_with("RRULE:")
            .then(|| &trimmed["RRULE:".len()..])
        {
            saw_rrule = true;
            let mut kept = Vec::new();
            let mut existing_until: Option<&str> = None;
            for part in body.split(';').filter(|part| !part.trim().is_empty()) {
                let key = part
                    .split_once('=')
                    .map_or(part, |(k, _)| k)
                    .trim()
                    .to_ascii_uppercase();
                if key == "COUNT" {
                    continue;
                }
                if key == "UNTIL" {
                    existing_until = part.split_once('=').map(|(_, v)| v.trim());
                    continue;
                }
                kept.push(part.trim().to_string());
            }
            let chosen_until = match &cutoff {
                Cutoff::DateTime {
                    until_utc,
                    until,
                    master_zone,
                    ..
                } => match existing_until
                    .and_then(|raw| parse_rrule_until_datetime(raw, master_zone.as_ref()))
                {
                    Some(parsed) if parsed < *until_utc => existing_until.unwrap_or(until),
                    _ => until.as_str(),
                },
                Cutoff::Date {
                    until_date, until, ..
                } => match existing_until
                    .and_then(|raw| chrono::NaiveDate::parse_from_str(raw, "%Y%m%d").ok())
                {
                    Some(parsed) if parsed < *until_date => existing_until.unwrap_or(until),
                    _ => until.as_str(),
                },
            };
            kept.push(format!("UNTIL={chosen_until}"));
            updated.push(format!("RRULE:{}", kept.join(";")));
        } else if upper.starts_with("RDATE:") || upper.starts_with("RDATE;") {
            let Some((header, values)) = trimmed.split_once(':') else {
                return Err(SERIES_RECURRENCE_UNSUPPORTED.to_string());
            };
            let tzid = rdate_tzid(header)?;
            let mut kept = Vec::new();
            for raw in values.split(',') {
                let value = raw.trim();
                if value.is_empty() {
                    return Err(SERIES_RECURRENCE_UNSUPPORTED.to_string());
                }
                let keep = match &cutoff {
                    Cutoff::DateTime {
                        orig_utc,
                        master_zone,
                        ..
                    } => parse_rdate_datetime(value, tzid, master_zone.as_ref())? < *orig_utc,
                    Cutoff::Date { orig_date, .. } => {
                        let date = chrono::NaiveDate::parse_from_str(value, "%Y%m%d")
                            .map_err(|_| SERIES_RECURRENCE_UNSUPPORTED.to_string())?;
                        date < *orig_date
                    }
                };
                if keep {
                    kept.push(value.to_string());
                }
            }
            if !kept.is_empty() {
                updated.push(format!("{header}:{}", kept.join(",")));
            }
        } else {
            updated.push(line);
        }
    }

    if !saw_rrule {
        return Err(SERIES_RECURRENCE_MISSING.to_string());
    }
    Ok(FollowingDeletePlan::TruncateMaster(updated))
}

/// True when `candidate`'s `originalStartTime` matches `cutoff`'s kind and is
/// at or after `cutoff`.
pub(super) fn original_start_at_or_after(
    candidate: &serde_json::Value,
    cutoff: &OriginalStart,
) -> bool {
    let Ok(orig) = original_start(candidate) else {
        return false;
    };
    match (orig, cutoff) {
        (OriginalStart::DateTime(value), OriginalStart::DateTime(cut)) => value >= *cut,
        (OriginalStart::Date(value), OriginalStart::Date(cut)) => value >= *cut,
        _ => false,
    }
}

/// Lower bound for querying remaining `/instances` after truncating the master.
/// Covers a moved instance whose current `start` was shifted earlier than its
/// `originalStartTime`, and pads all-day dates back one day for time zone offsets.
pub(super) fn following_instances_time_min(
    instance: &serde_json::Value,
    cutoff: &OriginalStart,
) -> String {
    match cutoff {
        OriginalStart::DateTime(orig_dt) => {
            let instance_start = instance
                .get("start")
                .and_then(|start| start.get("dateTime"))
                .and_then(serde_json::Value::as_str)
                .and_then(|raw| chrono::DateTime::parse_from_rfc3339(raw).ok());
            let earliest = match instance_start {
                Some(start) if start < *orig_dt => start,
                _ => *orig_dt,
            };
            earliest
                .with_timezone(&chrono::Utc)
                .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
        }
        OriginalStart::Date(orig_date) => {
            let instance_date = instance
                .get("start")
                .and_then(|start| start.get("date"))
                .and_then(serde_json::Value::as_str)
                .and_then(|raw| chrono::NaiveDate::parse_from_str(raw, "%Y-%m-%d").ok());
            let earliest = match instance_date {
                Some(date) if date < *orig_date => date,
                _ => *orig_date,
            };
            let padded = earliest.pred_opt().unwrap_or(earliest);
            format!("{}T00:00:00Z", padded.format("%Y-%m-%d"))
        }
    }
}

#[cfg(test)]
mod tests;
