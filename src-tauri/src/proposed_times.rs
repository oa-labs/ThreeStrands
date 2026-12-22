//! Sender-offered alternatives. AI extracts wall clocks; native code resolves
//! IANA zones and checks exact intervals without applying working-hour filters.
use crate::{
    availability,
    models::{AvailabilityPreferences, BusyInterval, ProposedTimeCheck},
};
use chrono::{DateTime, Datelike, Duration, LocalResult, NaiveDate, NaiveDateTime, TimeZone, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const MAX_PROPOSED_TIMES: usize = 32;
pub const MAX_PROPOSED_TEXT_CHARS: usize = 500;
pub const MAX_PROPOSED_SPAN_DAYS: i64 = 60;

#[allow(dead_code)]
#[derive(JsonSchema)]
#[serde(rename_all = "lowercase")]
enum UnclearKind {
    Date,
    Time,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProposedTime {
    pub source_text: String,
    pub local_start: Option<String>,
    /// A day offered with no time (`YYYY-MM-DD`); earlier shapes omit it.
    #[serde(default)]
    pub local_date: Option<String>,
    /// Why neither an exact time nor a day could be read: `date` or `time`.
    #[serde(default)]
    #[schemars(with = "Option<UnclearKind>")]
    pub unclear: Option<String>,
    #[schemars(with = "Option<i64>")]
    pub duration_minutes: Option<u32>,
    pub time_zone: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OfferedTimes {
    pub source_message_id: String,
    /// The meal or coffee the offered times are for, when the email states
    /// it as the meeting's purpose; earlier shapes omit it.
    #[serde(default)]
    #[schemars(with = "Option<crate::ai::find_times::MeetingType>")]
    pub meeting_type: Option<String>,
    pub times: Vec<ProposedTime>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckProposedTimesRequest {
    pub times: Vec<ProposedTime>,
    pub assumed_time_zone: String,
    pub preferences: AvailabilityPreferences,
    /// Keeps the drive time buffer free beside busy time when computing a
    /// day's openings; exact-time checks are unchanged.
    #[serde(default)]
    pub in_person: bool,
}

/// One offered day checked against the profile's hours: the span those hours
/// cover and the free openings inside them lasting at least the meeting.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposedDay {
    pub date: String,
    pub hours_start: String,
    pub hours_end: String,
    pub openings: Vec<BusyInterval>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckedProposedTime {
    pub start: Option<String>,
    pub end: Option<String>,
    pub issue: Option<String>,
    pub outside_working_hours: bool,
    pub check: Option<ProposedTimeCheck>,
    pub day: Option<ProposedDay>,
}

pub fn validate_times(times: &[ProposedTime]) -> Result<(), String> {
    if times.len() > MAX_PROPOSED_TIMES {
        return Err(format!(
            "At most {MAX_PROPOSED_TIMES} proposed times can be checked together"
        ));
    }
    for time in times {
        if time.source_text.trim().is_empty()
            || time.source_text.chars().count() > MAX_PROPOSED_TEXT_CHARS
        {
            return Err("Invalid proposed-time source text".into());
        }
        if time
            .local_start
            .as_ref()
            .is_some_and(|start| NaiveDateTime::parse_from_str(start, "%Y-%m-%dT%H:%M").is_err())
        {
            return Err("Invalid proposed local time".into());
        }
        if time
            .local_date
            .as_ref()
            .is_some_and(|date| availability::parse_search_date(date).is_err())
        {
            return Err("Invalid proposed local date".into());
        }
        if time
            .unclear
            .as_ref()
            .is_some_and(|kind| !matches!(kind.as_str(), "date" | "time"))
        {
            return Err("Invalid proposed unclear kind".into());
        }
        if time.duration_minutes.is_some_and(|minutes| {
            !(crate::ai::find_times::MIN_FIND_TIMES_DURATION_MINUTES
                ..=crate::ai::find_times::MAX_FIND_TIMES_DURATION_MINUTES)
                .contains(&minutes)
        }) {
            return Err("Proposed duration must be between 5 and 720 minutes".into());
        }
        if time
            .time_zone
            .as_ref()
            .is_some_and(|zone| zone.parse::<chrono_tz::Tz>().is_err())
        {
            return Err("Unknown proposed timezone".into());
        }
    }
    Ok(())
}

/// The times email offered, with the meal or coffee they are for bounded to
/// the same values a Find Times search allows.
pub fn validate_offer(offer: &OfferedTimes) -> Result<(), String> {
    validate_times(&offer.times)?;
    if offer
        .meeting_type
        .as_ref()
        .is_some_and(|kind| !crate::ai::find_times::MEETING_TYPES.contains(&kind.as_str()))
    {
        return Err("Unknown offered meeting type".into());
    }
    Ok(())
}

/// Why an option has neither an exact time nor a readable day.
pub fn unresolved_issue(time: &ProposedTime) -> String {
    match time.unclear.as_deref() {
        Some("date") => "Date unclear; ask which day they mean".into(),
        Some("time") => "Time unclear; ask what time they mean".into(),
        _ => "Couldn’t tell the date or time; ask the sender in your reply".into(),
    }
}

pub fn resolve(
    time: &ProposedTime,
    assumed_zone: &str,
    now: DateTime<Utc>,
) -> Result<(String, String), String> {
    let start = time
        .local_start
        .as_deref()
        .ok_or_else(|| unresolved_issue(time))?;
    let duration = time
        .duration_minutes
        .ok_or("Meeting length needs clarification")?;
    let zone = time
        .time_zone
        .as_deref()
        .unwrap_or(assumed_zone)
        .parse::<chrono_tz::Tz>()
        .map_err(|_| "Unknown timezone")?;
    let local =
        NaiveDateTime::parse_from_str(start, "%Y-%m-%dT%H:%M").map_err(|_| "Invalid local time")?;
    let start = match zone.from_local_datetime(&local) {
        LocalResult::Single(start) => start.with_timezone(&Utc),
        LocalResult::Ambiguous(_, _) => {
            return Err("This clock time occurs twice; clarify the timezone offset".into())
        }
        LocalResult::None => {
            return Err("This clock time does not exist because the clocks change".into())
        }
    };
    if start <= now {
        return Err("This proposed time has passed".into());
    }
    let end = start
        .checked_add_signed(Duration::minutes(i64::from(duration)))
        .ok_or("Time is out of bounds")?;
    Ok((start.to_rfc3339(), end.to_rfc3339()))
}

/// The weekday whose hours an offered day is checked against: its own when
/// configured, else the nearest configured weekday by circular distance,
/// the earlier weekday winning a tie. `None` when no day has hours at all.
fn day_hours_weekday(preferences: &AvailabilityPreferences, date: NaiveDate) -> Option<(u8, bool)> {
    let weekday = date.weekday().num_days_from_sunday() as u8;
    let mut configured: Vec<u8> = Vec::new();
    for window in &preferences.working_windows {
        if !configured.contains(&window.weekday) {
            configured.push(window.weekday);
        }
    }
    if configured.contains(&weekday) {
        return Some((weekday, false));
    }
    // The second tuple element breaks a circular tie toward the earlier weekday.
    configured
        .into_iter()
        .map(|candidate| {
            let straight = weekday.abs_diff(candidate);
            (straight.min(7 - straight), candidate)
        })
        .min()
        .map(|(_, candidate)| (candidate, true))
}

/// One offered day's working windows as instants in the profile's zone,
/// with whether they were borrowed from another weekday. Windows that fall
/// in a clocks-change gap have no instant and are skipped.
fn day_window_instants(
    preferences: &AvailabilityPreferences,
    zone: chrono_tz::Tz,
    date: NaiveDate,
) -> Result<(Vec<(DateTime<Utc>, DateTime<Utc>)>, bool), String> {
    let Some((weekday, outside)) = day_hours_weekday(preferences, date) else {
        return Ok((Vec::new(), false));
    };
    let mut instants = Vec::new();
    for (start, end) in availability::merged_windows(preferences, weekday)? {
        if let (Some(start), Some(end)) = (
            availability::local_datetime(zone, date, start),
            availability::local_datetime(zone, date, end),
        ) {
            if end > start {
                instants.push((start, end));
            }
        }
    }
    Ok((instants, outside))
}

fn issue_row(issue: String) -> CheckedProposedTime {
    CheckedProposedTime {
        start: None,
        end: None,
        issue: Some(issue),
        outside_working_hours: false,
        check: None,
        day: None,
    }
}

/// The first pass over a date-only offer: its hours span in the profile's
/// zone, or the reason the day cannot be checked. Openings and the check
/// itself follow once calendars are read (`check_days`).
pub fn resolve_day(
    time: &ProposedTime,
    preferences: &AvailabilityPreferences,
    now: DateTime<Utc>,
) -> CheckedProposedTime {
    let Some(date_text) = time.local_date.as_deref() else {
        return issue_row(unresolved_issue(time));
    };
    let Ok(date) = availability::parse_search_date(date_text) else {
        return issue_row(unresolved_issue(time));
    };
    let Ok(zone) = preferences.time_zone.parse::<chrono_tz::Tz>() else {
        return issue_row("Unknown timezone".into());
    };
    let (windows, outside) = match day_window_instants(preferences, zone, date) {
        Ok(plan) => plan,
        Err(issue) => return issue_row(issue),
    };
    let (Some(first), Some(last)) = (windows.first(), windows.last()) else {
        return issue_row("Choose hours to check this date".into());
    };
    if last.1 <= now {
        return issue_row("This date has passed".into());
    }
    CheckedProposedTime {
        start: None,
        end: None,
        issue: None,
        outside_working_hours: outside,
        check: None,
        day: Some(ProposedDay {
            date: date_text.to_string(),
            hours_start: first.0.to_rfc3339(),
            hours_end: last.1.to_rfc3339(),
            openings: Vec::new(),
        }),
    }
}

/// Fills each day row's openings and check from the busy times one calendar
/// read returned. Openings stay inside each working window, start on the
/// quarter hour like generated suggestions, and last at least the meeting:
/// the stated length, else the profile's default. In-person meetings also
/// keep the drive time buffer free beside every busy interval, once; exact
/// rows keep their existing check. No minimum notice, meeting break, or
/// daily limit applies, matching exact offered times.
#[allow(clippy::too_many_arguments)]
pub fn check_days(
    rows: &mut [CheckedProposedTime],
    times: &[ProposedTime],
    preferences: &AvailabilityPreferences,
    busy: &[BusyInterval],
    checked: usize,
    total: usize,
    unchecked: &[String],
    errors: &[String],
    in_person: bool,
    now: DateTime<Utc>,
) -> Result<(), String> {
    let Ok(zone) = preferences.time_zone.parse::<chrono_tz::Tz>() else {
        return Err("Unknown timezone".into());
    };
    let padding = availability::meeting_padding(in_person, preferences.drive_time_buffer_minutes);
    let mut blocked: Vec<(DateTime<Utc>, DateTime<Utc>)> = busy
        .iter()
        .filter_map(|interval| {
            let start = DateTime::parse_from_rfc3339(&interval.start).ok()?;
            let end = DateTime::parse_from_rfc3339(&interval.end).ok()?;
            if end <= start {
                return None;
            }
            Some((
                start.checked_sub_signed(padding)?.with_timezone(&Utc),
                end.checked_add_signed(padding)?.with_timezone(&Utc),
            ))
        })
        .collect();
    blocked.sort_unstable();
    for (row, time) in rows.iter_mut().zip(times.iter()) {
        let Some(day) = &row.day else {
            continue;
        };
        let date = availability::parse_search_date(&day.date)?;
        let (windows, _) = day_window_instants(preferences, zone, date)?;
        let duration = Duration::minutes(i64::from(
            time.duration_minutes
                .unwrap_or(preferences.default_duration_minutes),
        ));
        let mut openings = Vec::new();
        for (window_start, window_end) in windows {
            let mut cursor = window_start.max(now);
            for &(blocked_start, blocked_end) in &blocked {
                if blocked_end <= cursor {
                    continue;
                }
                if blocked_start >= window_end {
                    break;
                }
                if let Some((start, end)) =
                    availability::shareable_window(cursor, blocked_start, duration)
                {
                    openings.push(BusyInterval {
                        start: start.to_rfc3339(),
                        end: end.to_rfc3339(),
                    });
                }
                cursor = blocked_end;
            }
            if let Some((start, end)) = availability::shareable_window(cursor, window_end, duration)
            {
                openings.push(BusyInterval {
                    start: start.to_rfc3339(),
                    end: end.to_rfc3339(),
                });
            }
        }
        let hours_start = DateTime::parse_from_rfc3339(&day.hours_start)
            .map_err(|_| "Invalid proposed hours start")?
            .with_timezone(&Utc);
        let hours_end = DateTime::parse_from_rfc3339(&day.hours_end)
            .map_err(|_| "Invalid proposed hours end")?
            .with_timezone(&Utc);
        let conflicts = busy
            .iter()
            .filter(|interval| {
                DateTime::parse_from_rfc3339(&interval.start)
                    .ok()
                    .zip(DateTime::parse_from_rfc3339(&interval.end).ok())
                    .is_some_and(|(a, b)| a < hours_end && b > hours_start)
            })
            .cloned()
            .collect::<Vec<_>>();
        let status = if openings.is_empty() {
            "conflicting"
        } else if total == 0 {
            "unverified"
        } else if checked < total {
            "partiallyChecked"
        } else {
            "free"
        };
        if let Some(day) = &mut row.day {
            day.openings = openings;
        }
        row.check = Some(ProposedTimeCheck {
            status: status.to_string(),
            conflicts,
            checked_calendar_count: checked,
            total_calendar_count: total,
            unchecked_calendars: unchecked.to_vec(),
            errors: errors.to_vec(),
        });
    }
    Ok(())
}

pub fn outside_hours(start: &str, end: &str, preferences: &AvailabilityPreferences) -> bool {
    use chrono::{Datelike, Timelike};
    let Ok(zone) = preferences.time_zone.parse::<chrono_tz::Tz>() else {
        return true;
    };
    let Ok(start) = DateTime::parse_from_rfc3339(start) else {
        return true;
    };
    let Ok(end) = DateTime::parse_from_rfc3339(end) else {
        return true;
    };
    // Check the complete interval, including adjacent working windows and midnight.
    let mut instant = start.with_timezone(&Utc);
    while instant < end.with_timezone(&Utc) {
        let local = instant.with_timezone(&zone);
        let minute = format!("{:02}:{:02}", local.hour(), local.minute());
        if !preferences.working_windows.iter().any(|window| {
            window.weekday == local.weekday().num_days_from_sunday() as u8
                && window.start <= minute
                && minute < window.end
        }) {
            return true;
        }
        instant += Duration::minutes(1);
    }
    false
}

/// Bound the one calendar read independently of the ordering of sender options.
/// A day row contributes its whole hours span, so its openings are read too.
pub fn coverage_range(rows: &[CheckedProposedTime]) -> Result<Option<(String, String)>, String> {
    let mut from = Vec::new();
    let mut to = Vec::new();
    for row in rows {
        if let Some(start) = &row.start {
            from.push(DateTime::parse_from_rfc3339(start).map_err(|_| "Invalid proposed start")?);
        }
        if let Some(end) = &row.end {
            to.push(DateTime::parse_from_rfc3339(end).map_err(|_| "Invalid proposed end")?);
        }
        if let Some(day) = &row.day {
            from.push(
                DateTime::parse_from_rfc3339(&day.hours_start)
                    .map_err(|_| "Invalid proposed start")?,
            );
            to.push(
                DateTime::parse_from_rfc3339(&day.hours_end).map_err(|_| "Invalid proposed end")?,
            );
        }
    }
    let (Some(start), Some(end)) = (from.iter().min(), to.iter().max()) else {
        return Ok(None);
    };
    if *end - *start > Duration::days(MAX_PROPOSED_SPAN_DAYS) {
        return Err(format!(
            "Proposed times span more than {MAX_PROPOSED_SPAN_DAYS} days; check a smaller group"
        ));
    }
    Ok(Some((start.to_rfc3339(), end.to_rfc3339())))
}

/// The range to read calendars over: `coverage_range`, widened for an
/// in-person meeting so an event ending just before the first day's hours, or
/// starting just after the last day's, still keeps its drive time free.
pub fn read_range(
    rows: &[CheckedProposedTime],
    in_person: bool,
    drive_time_buffer_minutes: u32,
) -> Result<Option<(String, String)>, String> {
    match coverage_range(rows)? {
        Some((start, end)) if in_person && rows.iter().any(|row| row.day.is_some()) => {
            availability::buffered_range(&start, &end, drive_time_buffer_minutes).map(Some)
        }
        range => Ok(range),
    }
}

pub fn check_resolved(
    rows: &mut [CheckedProposedTime],
    busy: &[crate::models::BusyInterval],
    checked: usize,
    total: usize,
    unchecked: &[String],
    errors: &[String],
) -> Result<(), String> {
    for row in rows {
        if let (Some(start), Some(end)) = (&row.start, &row.end) {
            let from = DateTime::parse_from_rfc3339(start).map_err(|_| "Invalid proposed start")?;
            let to = DateTime::parse_from_rfc3339(end).map_err(|_| "Invalid proposed end")?;
            row.check = Some(ProposedTimeCheck {
                status: availability::check_time(start, end, busy, checked, total)?,
                conflicts: busy
                    .iter()
                    .filter(|interval| {
                        DateTime::parse_from_rfc3339(&interval.start)
                            .ok()
                            .zip(DateTime::parse_from_rfc3339(&interval.end).ok())
                            .is_some_and(|(a, b)| a < to && b > from)
                    })
                    .cloned()
                    .collect(),
                checked_calendar_count: checked,
                total_calendar_count: total,
                unchecked_calendars: unchecked.to_vec(),
                errors: errors.to_vec(),
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{AvailabilityWindow, BusyInterval};
    fn preferences() -> AvailabilityPreferences {
        AvailabilityPreferences {
            time_zone: "America/New_York".into(),
            working_windows: (1..=5)
                .map(|weekday| AvailabilityWindow {
                    weekday,
                    start: "09:00".into(),
                    end: "17:00".into(),
                })
                .collect(),
            default_duration_minutes: 30,
            slot_increment_minutes: 30,
            drive_time_buffer_minutes: 0,
            minimum_notice_minutes: 60,
            meeting_break_minutes: 0,
            max_meetings_per_day: 0,
        }
    }
    fn option(local: &str) -> ProposedTime {
        ProposedTime {
            source_text: local.into(),
            local_start: Some(local.into()),
            local_date: None,
            unclear: None,
            duration_minutes: Some(60),
            time_zone: None,
        }
    }
    fn day_option(date: &str) -> ProposedTime {
        ProposedTime {
            source_text: date.into(),
            local_start: None,
            local_date: Some(date.into()),
            unclear: None,
            duration_minutes: Some(60),
            time_zone: None,
        }
    }
    fn busy(start: &str, end: &str) -> BusyInterval {
        BusyInterval {
            start: start.into(),
            end: end.into(),
        }
    }
    /// One date-only offer checked the way the command checks it: skeleton
    /// first, then its openings from the busy times and coverage given.
    fn checked_day(
        time: &ProposedTime,
        preferences: &AvailabilityPreferences,
        busy: &[BusyInterval],
        checked: usize,
        total: usize,
        in_person: bool,
    ) -> CheckedProposedTime {
        let mut rows = vec![resolve_day(time, preferences, now())];
        check_days(
            &mut rows,
            std::slice::from_ref(time),
            preferences,
            busy,
            checked,
            total,
            &[],
            &[],
            in_person,
            now(),
        )
        .unwrap();
        rows.into_iter().next().unwrap()
    }
    fn now() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-10-28T12:00:00Z")
            .unwrap()
            .with_timezone(&Utc)
    }
    #[test]
    fn in_person_days_read_far_enough_to_see_events_beside_their_hours() {
        let day = CheckedProposedTime {
            start: None,
            end: None,
            issue: None,
            outside_working_hours: false,
            check: None,
            day: Some(ProposedDay {
                date: "2027-01-09".into(),
                hours_start: "2027-01-09T22:00:00+00:00".into(),
                hours_end: "2027-01-10T02:00:00+00:00".into(),
                openings: Vec::new(),
            }),
        };
        let rows = [day];
        assert_eq!(
            read_range(&rows, true, 30).unwrap(),
            Some((
                "2027-01-09T21:30:00+00:00".into(),
                "2027-01-10T02:30:00+00:00".into()
            ))
        );
        assert_eq!(
            read_range(&rows, false, 30).unwrap(),
            coverage_range(&rows).unwrap()
        );
        assert_eq!(read_range(&[], true, 30).unwrap(), None);
    }

    #[test]
    fn coverage_is_bounded_without_silently_clamping_the_offer() {
        let start = now();
        for (minutes, valid) in [
            (MAX_PROPOSED_SPAN_DAYS * 1440 - 1, true),
            (MAX_PROPOSED_SPAN_DAYS * 1440, true),
            (MAX_PROPOSED_SPAN_DAYS * 1440 + 1, false),
        ] {
            let end = start + Duration::minutes(minutes);
            let rows = vec![CheckedProposedTime {
                start: Some(start.to_rfc3339()),
                end: Some(end.to_rfc3339()),
                issue: None,
                outside_working_hours: false,
                check: None,
                day: None,
            }];
            assert_eq!(coverage_range(&rows).is_ok(), valid);
        }
        assert!(coverage_range(&[]).unwrap().is_none());
    }

    #[test]
    fn crt_alternatives_keep_exact_hours_across_dst_and_ignore_working_hour_filters() {
        let options = [
            "2026-10-31T14:00",
            "2026-10-31T19:00",
            "2026-11-01T16:00",
            "2026-11-01T19:00",
            "2026-11-02T19:00",
            "2026-11-03T19:00",
            "2026-11-04T19:00",
        ];
        let mut rows: Vec<_> = options
            .iter()
            .map(|local| {
                let (start, end) = resolve(&option(local), "America/New_York", now()).unwrap();
                assert_eq!(
                    DateTime::parse_from_rfc3339(&end).unwrap()
                        - DateTime::parse_from_rfc3339(&start).unwrap(),
                    Duration::hours(1)
                );
                assert!(outside_hours(&start, &end, &preferences()));
                CheckedProposedTime {
                    start: Some(start),
                    end: Some(end),
                    issue: None,
                    outside_working_hours: true,
                    check: None,
                    day: None,
                }
            })
            .collect();
        assert_eq!(rows[0].start.as_deref(), Some("2026-10-31T18:00:00+00:00"));
        assert_eq!(rows[2].start.as_deref(), Some("2026-11-01T21:00:00+00:00"));
        // A conflict only in the second half of the hour must still block it.
        let busy = vec![BusyInterval {
            start: "2026-10-31T14:45:00-04:00".into(),
            end: "2026-10-31T15:00:00-04:00".into(),
        }];
        check_resolved(&mut rows, &busy, 2, 2, &[], &[]).unwrap();
        assert_eq!(rows.len(), 7);
        assert_eq!(rows[0].check.as_ref().unwrap().status, "conflicting");
        assert_eq!(rows[0].check.as_ref().unwrap().conflicts.len(), 1);
        assert!(rows[1..]
            .iter()
            .all(|row| row.check.as_ref().unwrap().status == "free"));
        check_resolved(
            &mut rows,
            &[],
            1,
            2,
            &["Personal".into()],
            &["offline".into()],
        )
        .unwrap();
        assert!(rows
            .iter()
            .all(|row| row.check.as_ref().unwrap().status == "partiallyChecked"));
        check_resolved(&mut rows, &[], 0, 0, &[], &[]).unwrap();
        assert!(rows
            .iter()
            .all(|row| row.check.as_ref().unwrap().status == "unverified"));
    }
    #[test]
    fn keeps_uncertainty_and_resolves_explicit_zones_without_guessing_clock_transitions() {
        assert!(
            resolve(&option("2026-11-01T01:30"), "America/New_York", now())
                .unwrap_err()
                .contains("twice")
        );
        let spring_now = DateTime::parse_from_rfc3339("2026-03-01T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        assert!(
            resolve(&option("2026-03-08T02:30"), "America/New_York", spring_now)
                .unwrap_err()
                .contains("does not exist")
        );
        let mut missing = option("2026-11-04T19:00");
        missing.duration_minutes = None;
        assert!(resolve(&missing, "America/New_York", now())
            .unwrap_err()
            .contains("length"));
        missing.local_start = None;
        assert!(resolve(&missing, "America/New_York", now())
            .unwrap_err()
            .contains("ask the sender"));
        let mut explicit = option("2026-11-04T19:00");
        explicit.time_zone = Some("Europe/London".into());
        assert_eq!(
            resolve(&explicit, "America/New_York", now()).unwrap().0,
            "2026-11-04T19:00:00+00:00"
        );
        assert!(
            resolve(&option("2026-10-27T19:00"), "America/New_York", now())
                .unwrap_err()
                .contains("passed")
        );
    }
    #[test]
    fn validates_limits_and_never_drops_or_clamps_options() {
        for (count, valid) in [
            (MAX_PROPOSED_TIMES - 1, true),
            (MAX_PROPOSED_TIMES, true),
            (MAX_PROPOSED_TIMES + 1, false),
        ] {
            assert_eq!(
                validate_times(&vec![option("2026-11-04T19:00"); count]).is_ok(),
                valid
            );
        }
        for (count, valid) in [
            (MAX_PROPOSED_TEXT_CHARS - 1, true),
            (MAX_PROPOSED_TEXT_CHARS, true),
            (MAX_PROPOSED_TEXT_CHARS + 1, false),
        ] {
            let mut time = option("2026-11-04T19:00");
            time.source_text = "x".repeat(count);
            assert_eq!(validate_times(&[time]).is_ok(), valid);
        }
        for (duration, valid) in [(4, false), (5, true), (720, true), (721, false)] {
            let mut time = option("2026-11-04T19:00");
            time.duration_minutes = Some(duration);
            assert_eq!(validate_times(&[time]).is_ok(), valid);
        }
        let mut time = option("2026-02-30T19:00");
        assert!(validate_times(&[time.clone()]).is_err());
        time.local_start = None;
        time.time_zone = Some("EST<script>".into());
        assert!(validate_times(&[time]).is_err());
    }
    #[test]
    fn working_hours_cover_the_whole_interval_and_busy_endpoints_do_not_overlap() {
        assert!(!outside_hours(
            "2026-11-02T14:00:00Z",
            "2026-11-02T15:00:00Z",
            &preferences()
        ));
        assert!(outside_hours(
            "2026-11-02T21:30:00Z",
            "2026-11-02T22:30:00Z",
            &preferences()
        ));
        assert_eq!(
            availability::check_time(
                "2026-11-02T14:00:00Z",
                "2026-11-02T15:00:00Z",
                &[BusyInterval {
                    start: "2026-11-02T15:00:00Z".into(),
                    end: "2026-11-02T16:00:00Z".into()
                }],
                1,
                1
            )
            .unwrap(),
            "free"
        );
    }

    fn openings(row: &CheckedProposedTime) -> Vec<(&str, &str)> {
        row.day
            .as_ref()
            .unwrap()
            .openings
            .iter()
            .map(|opening| (opening.start.as_str(), opening.end.as_str()))
            .collect()
    }

    #[test]
    fn a_wholly_free_day_is_one_opening_spanning_the_profile_hours() {
        let row = checked_day(&day_option("2026-11-02"), &preferences(), &[], 1, 1, false);
        assert_eq!(row.start, None);
        assert_eq!(row.end, None);
        assert_eq!(row.issue, None);
        assert!(!row.outside_working_hours);
        let day = row.day.as_ref().unwrap();
        assert_eq!(day.date, "2026-11-02");
        // Monday in New York is EST (UTC-5) after the clocks change.
        assert_eq!(day.hours_start, "2026-11-02T14:00:00+00:00");
        assert_eq!(day.hours_end, "2026-11-02T22:00:00+00:00");
        assert_eq!(
            openings(&row),
            [("2026-11-02T14:00:00+00:00", "2026-11-02T22:00:00+00:00")]
        );
        assert_eq!(row.check.as_ref().unwrap().status, "free");
        assert!(row.check.as_ref().unwrap().conflicts.is_empty());
    }

    #[test]
    fn busy_at_the_start_and_middle_split_a_day_into_openings() {
        let at_start = checked_day(
            &day_option("2026-11-02"),
            &preferences(),
            &[busy("2026-11-02T14:00:00Z", "2026-11-02T15:00:00Z")],
            1,
            1,
            false,
        );
        assert_eq!(
            openings(&at_start),
            [("2026-11-02T15:00:00+00:00", "2026-11-02T22:00:00+00:00")]
        );
        assert_eq!(at_start.check.as_ref().unwrap().conflicts.len(), 1);
        let middle = checked_day(
            &day_option("2026-11-02"),
            &preferences(),
            &[busy("2026-11-02T16:00:00Z", "2026-11-02T18:00:00Z")],
            1,
            1,
            false,
        );
        assert_eq!(
            openings(&middle),
            [
                ("2026-11-02T14:00:00+00:00", "2026-11-02T16:00:00+00:00"),
                ("2026-11-02T18:00:00+00:00", "2026-11-02T22:00:00+00:00"),
            ]
        );
        // An event ending at 11:55 starts the next opening at noon, not 11:55.
        let odd_end = checked_day(
            &day_option("2026-11-02"),
            &preferences(),
            &[busy("2026-11-02T14:00:00Z", "2026-11-02T16:55:00Z")],
            1,
            1,
            false,
        );
        assert_eq!(
            openings(&odd_end),
            [("2026-11-02T17:00:00+00:00", "2026-11-02T22:00:00+00:00")]
        );
    }

    #[test]
    fn an_opening_must_last_the_whole_meeting_and_a_full_day_of_busy_conflicts() {
        // The 9-to-5 day is exactly 480 minutes.
        let mut exact = day_option("2026-11-02");
        exact.duration_minutes = Some(480);
        let row = checked_day(&exact, &preferences(), &[], 1, 1, false);
        assert_eq!(openings(&row).len(), 1);
        let mut one_longer = day_option("2026-11-02");
        one_longer.duration_minutes = Some(481);
        let row = checked_day(&one_longer, &preferences(), &[], 1, 1, false);
        assert!(openings(&row).is_empty());
        assert_eq!(row.check.as_ref().unwrap().status, "conflicting");
        let full = checked_day(
            &day_option("2026-11-02"),
            &preferences(),
            &[busy("2026-11-02T14:00:00Z", "2026-11-02T22:00:00Z")],
            1,
            1,
            false,
        );
        assert!(openings(&full).is_empty());
        assert_eq!(full.check.as_ref().unwrap().status, "conflicting");
        assert_eq!(full.check.as_ref().unwrap().conflicts.len(), 1);
        // No stated length falls back to the profile's default (30 minutes):
        // a 45-minute gap is an opening, where an hour would not fit.
        let mut unstated = day_option("2026-11-02");
        unstated.duration_minutes = None;
        let row = checked_day(
            &unstated,
            &preferences(),
            &[
                busy("2026-11-02T14:00:00Z", "2026-11-02T15:00:00Z"),
                busy("2026-11-02T15:45:00Z", "2026-11-02T22:00:00Z"),
            ],
            1,
            1,
            false,
        );
        assert_eq!(
            openings(&row),
            [("2026-11-02T15:00:00+00:00", "2026-11-02T15:45:00+00:00")]
        );
    }

    #[test]
    fn an_unconfigured_weekday_borrows_the_nearest_configured_hours() {
        // Saturday 2026-11-07: Friday is one circular step away, Monday two.
        let saturday = checked_day(&day_option("2026-11-07"), &preferences(), &[], 1, 1, false);
        assert!(saturday.outside_working_hours);
        let day = saturday.day.as_ref().unwrap();
        assert_eq!(day.hours_start, "2026-11-07T14:00:00+00:00");
        assert_eq!(day.hours_end, "2026-11-07T22:00:00+00:00");
        assert_eq!(saturday.check.as_ref().unwrap().status, "free");
        // Wednesday with only Tuesday morning and Thursday afternoon
        // configured is one step from each; the earlier weekday wins.
        let tied = AvailabilityPreferences {
            working_windows: vec![
                AvailabilityWindow {
                    weekday: 2,
                    start: "09:00".into(),
                    end: "12:00".into(),
                },
                AvailabilityWindow {
                    weekday: 4,
                    start: "13:00".into(),
                    end: "17:00".into(),
                },
            ],
            ..preferences()
        };
        let wednesday = checked_day(&day_option("2026-11-04"), &tied, &[], 1, 1, false);
        assert!(wednesday.outside_working_hours);
        let day = wednesday.day.as_ref().unwrap();
        assert_eq!(day.hours_start, "2026-11-04T14:00:00+00:00");
        assert_eq!(day.hours_end, "2026-11-04T17:00:00+00:00");
    }

    #[test]
    fn several_windows_span_the_hours_but_openings_stay_inside_each() {
        let split = AvailabilityPreferences {
            working_windows: vec![
                AvailabilityWindow {
                    weekday: 1,
                    start: "09:00".into(),
                    end: "12:00".into(),
                },
                AvailabilityWindow {
                    weekday: 1,
                    start: "13:00".into(),
                    end: "17:00".into(),
                },
            ],
            ..preferences()
        };
        let row = checked_day(&day_option("2026-11-02"), &split, &[], 1, 1, false);
        let day = row.day.as_ref().unwrap();
        assert_eq!(day.hours_start, "2026-11-02T14:00:00+00:00");
        assert_eq!(day.hours_end, "2026-11-02T22:00:00+00:00");
        assert_eq!(
            openings(&row),
            [
                ("2026-11-02T14:00:00+00:00", "2026-11-02T17:00:00+00:00"),
                ("2026-11-02T18:00:00+00:00", "2026-11-02T22:00:00+00:00"),
            ]
        );
    }

    #[test]
    fn a_day_without_any_hours_or_in_the_past_names_its_issue() {
        let hourless = AvailabilityPreferences {
            working_windows: Vec::new(),
            ..preferences()
        };
        let row = checked_day(&day_option("2026-11-02"), &hourless, &[], 1, 1, false);
        assert_eq!(
            row.issue.as_deref(),
            Some("Choose hours to check this date")
        );
        assert!(row.day.is_none());
        assert!(row.check.is_none());
        // Tuesday 2026-10-27 is already over at the tests' now.
        let row = checked_day(&day_option("2026-10-27"), &preferences(), &[], 1, 1, false);
        assert_eq!(row.issue.as_deref(), Some("This date has passed"));
        assert!(row.day.is_none());
        assert!(row.check.is_none());
    }

    #[test]
    fn a_partly_passed_day_clamps_openings_to_now_but_keeps_its_hours() {
        // Monday 2026-11-02, 3:00 PM in New York.
        let afternoon = DateTime::parse_from_rfc3339("2026-11-02T20:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let mut rows = vec![resolve_day(
            &day_option("2026-11-02"),
            &preferences(),
            afternoon,
        )];
        check_days(
            &mut rows,
            &[day_option("2026-11-02")],
            &preferences(),
            &[],
            1,
            1,
            &[],
            &[],
            false,
            afternoon,
        )
        .unwrap();
        let row = &rows[0];
        assert_eq!(
            row.day.as_ref().unwrap().hours_start,
            "2026-11-02T14:00:00+00:00"
        );
        assert_eq!(
            openings(row),
            [("2026-11-02T20:00:00+00:00", "2026-11-02T22:00:00+00:00")]
        );
        assert_eq!(row.check.as_ref().unwrap().status, "free");
        // Once the hours are over the whole date has passed.
        let evening = DateTime::parse_from_rfc3339("2026-11-02T22:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let row = resolve_day(&day_option("2026-11-02"), &preferences(), evening);
        assert_eq!(row.issue.as_deref(), Some("This date has passed"));
    }

    #[test]
    fn day_status_follows_calendar_coverage_like_exact_times() {
        let partial = checked_day(&day_option("2026-11-02"), &preferences(), &[], 1, 2, false);
        assert_eq!(partial.check.as_ref().unwrap().status, "partiallyChecked");
        assert_eq!(openings(&partial).len(), 1);
        let unverified = checked_day(&day_option("2026-11-02"), &preferences(), &[], 0, 0, false);
        assert_eq!(unverified.check.as_ref().unwrap().status, "unverified");
        assert_eq!(openings(&unverified).len(), 1);
        // No opening conflicts whatever the coverage.
        let busy_all = [busy("2026-11-02T14:00:00Z", "2026-11-02T22:00:00Z")];
        let row = checked_day(
            &day_option("2026-11-02"),
            &preferences(),
            &busy_all,
            0,
            0,
            false,
        );
        assert_eq!(row.check.as_ref().unwrap().status, "conflicting");
    }

    #[test]
    fn in_person_padding_shrinks_openings_on_both_sides_exact_rows_unchanged() {
        let padded = AvailabilityPreferences {
            drive_time_buffer_minutes: 30,
            ..preferences()
        };
        let early = [busy("2026-11-02T14:00:00Z", "2026-11-02T15:00:00Z")];
        let off = checked_day(&day_option("2026-11-02"), &padded, &early, 1, 1, false);
        assert_eq!(openings(&off)[0].0, "2026-11-02T15:00:00+00:00");
        let on = checked_day(&day_option("2026-11-02"), &padded, &early, 1, 1, true);
        assert_eq!(openings(&on)[0].0, "2026-11-02T15:30:00+00:00");
        // Conflicts still name the busy interval itself, inside the hours.
        assert_eq!(on.check.as_ref().unwrap().conflicts.len(), 1);
        let later = [busy("2026-11-02T17:00:00Z", "2026-11-02T18:00:00Z")];
        let on = checked_day(&day_option("2026-11-02"), &padded, &later, 1, 1, true);
        assert_eq!(
            openings(&on),
            [
                ("2026-11-02T14:00:00+00:00", "2026-11-02T16:30:00+00:00"),
                ("2026-11-02T18:30:00+00:00", "2026-11-02T22:00:00+00:00"),
            ]
        );
    }

    #[test]
    fn openings_span_clocks_changes_without_losing_or_gaining_an_hour() {
        let night = |weekday: u8| AvailabilityPreferences {
            working_windows: vec![AvailabilityWindow {
                weekday,
                start: "00:00".into(),
                end: "06:00".into(),
            }],
            ..preferences()
        };
        // Spring forward, Sunday 2026-03-08: midnight EST to 6 AM EDT is
        // five elapsed hours. Fall back, Sunday 2026-11-01: seven.
        for (date, before, hours) in [
            (
                "2026-03-08",
                "2026-03-01T00:00:00Z",
                ("2026-03-08T05:00:00+00:00", "2026-03-08T10:00:00+00:00"),
            ),
            (
                "2026-11-01",
                "2026-10-28T12:00:00Z",
                ("2026-11-01T04:00:00+00:00", "2026-11-01T11:00:00+00:00"),
            ),
        ] {
            let at = DateTime::parse_from_rfc3339(before)
                .unwrap()
                .with_timezone(&Utc);
            let prefs = night(0);
            let time = day_option(date);
            let mut rows = vec![resolve_day(&time, &prefs, at)];
            check_days(
                &mut rows,
                std::slice::from_ref(&time),
                &prefs,
                &[],
                1,
                1,
                &[],
                &[],
                false,
                at,
            )
            .unwrap();
            let row = &rows[0];
            assert!(!row.outside_working_hours, "{date}");
            assert_eq!(row.day.as_ref().unwrap().hours_start, hours.0, "{date}");
            assert_eq!(row.day.as_ref().unwrap().hours_end, hours.1, "{date}");
            assert_eq!(openings(row), [(hours.0, hours.1)], "{date}");
        }
    }

    #[test]
    fn mixed_exact_and_day_rows_are_checked_together() {
        let prefs = preferences();
        let times = vec![option("2026-11-02T15:00"), day_option("2026-11-02")];
        let mut rows: Vec<_> = times
            .iter()
            .map(|time| {
                if time.local_date.is_some() {
                    resolve_day(time, &prefs, now())
                } else {
                    let (start, end) = resolve(time, "America/New_York", now()).unwrap();
                    CheckedProposedTime {
                        start: Some(start),
                        end: Some(end),
                        issue: None,
                        outside_working_hours: false,
                        check: None,
                        day: None,
                    }
                }
            })
            .collect();
        let range = coverage_range(&rows).unwrap().unwrap();
        assert_eq!(range.0, "2026-11-02T14:00:00+00:00");
        assert_eq!(range.1, "2026-11-02T22:00:00+00:00");
        let busy = [busy("2026-11-02T19:00:00Z", "2026-11-02T20:00:00Z")];
        check_resolved(&mut rows, &busy, 1, 1, &[], &[]).unwrap();
        check_days(
            &mut rows,
            &times,
            &prefs,
            &busy,
            1,
            1,
            &[],
            &[],
            false,
            now(),
        )
        .unwrap();
        // 10:00-11:00 EST is free; the day splits around the 2 PM busy hour.
        assert_eq!(rows[0].check.as_ref().unwrap().status, "free");
        assert!(rows[0].day.is_none());
        assert!(rows[1].start.is_none());
        assert_eq!(
            openings(&rows[1]),
            [
                ("2026-11-02T14:00:00+00:00", "2026-11-02T19:00:00+00:00"),
                ("2026-11-02T20:00:00+00:00", "2026-11-02T22:00:00+00:00"),
            ]
        );
        assert_eq!(rows[1].check.as_ref().unwrap().status, "free");
    }

    #[test]
    fn day_hours_count_toward_the_coverage_cap() {
        let prefs = preferences();
        let near = vec![
            resolve_day(&day_option("2026-11-02"), &prefs, now()),
            resolve_day(&day_option("2026-11-04"), &prefs, now()),
        ];
        assert_eq!(
            coverage_range(&near).unwrap(),
            Some((
                "2026-11-02T14:00:00+00:00".into(),
                "2026-11-04T22:00:00+00:00".into()
            ))
        );
        let far = vec![
            resolve_day(&day_option("2026-11-02"), &prefs, now()),
            resolve_day(&day_option("2027-01-15"), &prefs, now()),
        ];
        assert!(coverage_range(&far).is_err());
    }

    #[test]
    fn unresolved_options_name_what_is_unclear_and_exact_times_win() {
        for (unclear, issue) in [
            (Some("date"), "Date unclear; ask which day they mean"),
            (Some("time"), "Time unclear; ask what time they mean"),
            (
                None,
                "Couldn’t tell the date or time; ask the sender in your reply",
            ),
        ] {
            let mut time = day_option("2026-11-02");
            time.local_date = None;
            time.unclear = unclear.map(str::to_string);
            assert_eq!(unresolved_issue(&time), issue);
            assert_eq!(
                resolve(&time, "America/New_York", now()).unwrap_err(),
                issue
            );
            assert_eq!(
                resolve_day(&time, &preferences(), now()).issue.as_deref(),
                Some(issue)
            );
        }
        // An exact time beside a day and an unclear kind resolves as the time.
        let mut time = option("2026-11-04T19:00");
        time.local_date = Some("2026-11-02".into());
        time.unclear = Some("date".into());
        assert_eq!(
            resolve(&time, "America/New_York", now()).unwrap().0,
            "2026-11-05T00:00:00+00:00"
        );
    }

    #[test]
    fn validates_dates_unclear_kinds_and_meeting_types_and_reads_older_shapes() {
        for date in ["2027-02-30", "2027-1-09", "01/09/2027", "20270109", ""] {
            let mut time = day_option("2026-11-02");
            time.local_date = Some(date.into());
            assert!(validate_times(&[time]).is_err(), "{date}");
        }
        for kind in ["week", "Date", ""] {
            let mut time = day_option("2026-11-02");
            time.unclear = Some(kind.into());
            assert!(validate_times(&[time]).is_err(), "{kind}");
        }
        // Earlier shapes without the new keys still parse, reading as nulls.
        let time: ProposedTime = serde_json::from_str(
            r#"{"sourceText":"Jan. 9","localStart":null,"durationMinutes":60,"timeZone":null}"#,
        )
        .unwrap();
        assert_eq!(time.local_date, None);
        assert_eq!(time.unclear, None);
        let offer: OfferedTimes = serde_json::from_str(
            r#"{"sourceMessageId":"m1","times":[{"sourceText":"Jan. 9","localStart":null,"localDate":"2027-01-09","unclear":null,"durationMinutes":null,"timeZone":null}]}"#,
        )
        .unwrap();
        assert_eq!(offer.meeting_type, None);
        assert_eq!(offer.times[0].local_date.as_deref(), Some("2027-01-09"));
        validate_offer(&offer).unwrap();
        for kind in ["dinner", "breakfast", "lunch", "coffee"] {
            let mut offer = offer.clone();
            offer.meeting_type = Some(kind.into());
            validate_offer(&offer).unwrap();
        }
        for kind in ["brunch", "Dinner", ""] {
            let mut offer = offer.clone();
            offer.meeting_type = Some(kind.into());
            assert!(validate_offer(&offer).is_err(), "{kind}");
        }
        // The check request's in-person flag defaults off for older callers.
        let request: CheckProposedTimesRequest = serde_json::from_str(
            r#"{"times":[],"assumedTimeZone":"UTC","preferences":{"timeZone":"UTC","workingWindows":[],"defaultDurationMinutes":30,"slotIncrementMinutes":30}}"#,
        )
        .unwrap();
        assert!(!request.in_person);
    }
}
