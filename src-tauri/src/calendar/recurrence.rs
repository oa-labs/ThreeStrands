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

#[cfg(test)]
mod tests {
    use super::super::tests::{denver_instance, denver_master, series_request, update_request};
    use super::*;
    use crate::models::EventChangeScope;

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
    fn scheduling_refuses_recurrence_masters_but_accepts_individual_instances() {
        assert!(validate_rescheduling_resource(
            &serde_json::json!({"recurrence":["RRULE:FREQ=WEEKLY"]})
        )
        .is_err());
        assert!(validate_rescheduling_resource(&serde_json::json!({"recurringEventId":"series", "originalStartTime":{"dateTime":"2099-09-21T13:00:00Z"}})).is_ok());
        assert!(validate_rescheduling_resource(&serde_json::json!({"id":"single-event"})).is_ok());
    }
}
