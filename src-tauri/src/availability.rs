use chrono::{
    DateTime, Datelike, Duration, DurationRound, LocalResult, NaiveDate, NaiveDateTime, NaiveTime,
    TimeZone, Utc,
};
use chrono_tz::Tz;

use crate::db::offered_holds::{HeldBy, HeldSlot};
use crate::models::{AvailabilityCandidate, AvailabilityPreferences, BusyInterval};

fn parse_range(value: &str) -> Result<DateTime<Utc>, String> {
    DateTime::parse_from_rfc3339(value)
        .map(|value| value.with_timezone(&Utc))
        .map_err(|_| "Availability times must be RFC3339 timestamps".to_string())
}

fn parse_clock(value: &str) -> Result<NaiveTime, String> {
    NaiveTime::parse_from_str(value, "%H:%M")
        .map_err(|_| format!("Invalid working-hours time: {value}"))
}

/// Most working-hour windows across the week: four per day.
pub(crate) const MAX_WORKING_WINDOWS: usize = 28;
pub(crate) const MAX_DRIVE_TIME_BUFFER_MINUTES: u32 = 120;
/// One week, matching `MAX_MINIMUM_NOTICE_MINUTES` in src/settings.ts.
pub(crate) const MAX_MINIMUM_NOTICE_MINUTES: u32 = 7 * 24 * 60;
/// Matches `MAX_MEETING_BREAK_MINUTES` in src/settings.ts.
pub(crate) const MAX_MEETING_BREAK_MINUTES: u32 = 120;
/// Matches `MAX_MEETINGS_PER_DAY` in src/settings.ts; zero means no limit.
pub(crate) const MAX_MEETINGS_PER_DAY: u32 = 20;
/// Matches `MAX_AVAILABILITY_PROFILES` in src/settings.ts; counts the default profile.
pub(crate) const MAX_AVAILABILITY_PROFILES: usize = 8;
/// Matches `MAX_AVAILABILITY_PROFILE_NAME_CHARS` in src/settings.ts.
pub(crate) const MAX_AVAILABILITY_PROFILE_NAME_CHARS: usize = 40;
/// Matches `MAX_AVAILABILITY_PROFILE_ID_CHARS` in src/settings.ts.
pub(crate) const MAX_AVAILABILITY_PROFILE_ID_CHARS: usize = 64;
/// Matches `MAX_AVAILABILITY_ACCOUNT_DEFAULTS` in src/settings.ts.
pub(crate) const MAX_AVAILABILITY_ACCOUNT_DEFAULTS: usize = 200;
/// Most named days one availability search may limit itself to.
pub(crate) const MAX_AVAILABILITY_SEARCH_DATES: usize = 31;
/// Most excluded times one availability search may avoid.
pub(crate) const MAX_AVAILABILITY_EXCLUDED_TIMES: usize = 50;

/// A local `YYYY-MM-DD` day, exactly as written; anything else is refused.
pub(crate) fn parse_search_date(value: &str) -> Result<NaiveDate, String> {
    let date = NaiveDate::parse_from_str(value, "%Y-%m-%d")
        .map_err(|_| format!("Availability dates must be YYYY-MM-DD days: {value}"))?;
    if date.format("%Y-%m-%d").to_string() != value {
        return Err(format!(
            "Availability dates must be YYYY-MM-DD days: {value}"
        ));
    }
    Ok(date)
}

/// The named days and excluded times a search request carries, checked where
/// the request enters: counts, day formats, and excluded intervals that end
/// after they start.
pub(crate) fn validate_search_limits(
    dates: &[String],
    excluded_times: &[BusyInterval],
) -> Result<(), String> {
    if dates.len() > MAX_AVAILABILITY_SEARCH_DATES {
        return Err(format!(
            "Availability dates must name at most {MAX_AVAILABILITY_SEARCH_DATES} days"
        ));
    }
    for date in dates {
        parse_search_date(date)?;
    }
    if excluded_times.len() > MAX_AVAILABILITY_EXCLUDED_TIMES {
        return Err(format!(
            "Excluded times must number at most {MAX_AVAILABILITY_EXCLUDED_TIMES}"
        ));
    }
    for interval in excluded_times {
        let start = parse_range(&interval.start)?;
        let end = parse_range(&interval.end)?;
        if end <= start {
            return Err("Excluded times must end after they start".to_string());
        }
    }
    Ok(())
}

pub(crate) fn validate_drive_time_buffer(minutes: u32) -> Result<(), String> {
    if minutes > MAX_DRIVE_TIME_BUFFER_MINUTES {
        return Err(format!(
            "Drive time buffer must be between 0 and {MAX_DRIVE_TIME_BUFFER_MINUTES} minutes"
        ));
    }
    Ok(())
}

/// Include events outside the requested range whose drive time reaches it.
pub(crate) fn buffered_range(
    start: &str,
    end: &str,
    minutes: u32,
) -> Result<(String, String), String> {
    validate_drive_time_buffer(minutes)?;
    let start = parse_range(start)?;
    let end = parse_range(end)?;
    if end <= start {
        return Err("Availability range must end after it starts".into());
    }
    let buffer = Duration::minutes(i64::from(minutes));
    let start = start
        .checked_sub_signed(buffer)
        .ok_or("Availability range is out of bounds")?;
    let end = end
        .checked_add_signed(buffer)
        .ok_or("Availability range is out of bounds")?;
    Ok((start.to_rfc3339(), end.to_rfc3339()))
}

pub(crate) fn validate_preferences(preferences: &AvailabilityPreferences) -> Result<Tz, String> {
    validate_drive_time_buffer(preferences.drive_time_buffer_minutes)?;
    if preferences.minimum_notice_minutes > MAX_MINIMUM_NOTICE_MINUTES {
        return Err(format!(
            "Minimum notice must be between 0 and {MAX_MINIMUM_NOTICE_MINUTES} minutes"
        ));
    }
    if preferences.meeting_break_minutes > MAX_MEETING_BREAK_MINUTES {
        return Err(format!(
            "Break between meetings must be between 0 and {MAX_MEETING_BREAK_MINUTES} minutes"
        ));
    }
    if preferences.max_meetings_per_day > MAX_MEETINGS_PER_DAY {
        return Err(format!(
            "Daily meeting limit must be between 0 and {MAX_MEETINGS_PER_DAY}"
        ));
    }
    let zone = preferences
        .time_zone
        .parse::<Tz>()
        .map_err(|_| format!("Unknown IANA timezone: {}", preferences.time_zone))?;
    if !(5..=12 * 60).contains(&preferences.default_duration_minutes) {
        return Err("Duration must be between 5 and 720 minutes".to_string());
    }
    if !(5..=120).contains(&preferences.slot_increment_minutes) {
        return Err("Slot increment must be between 5 and 120 minutes".to_string());
    }
    if preferences.working_windows.len() > MAX_WORKING_WINDOWS {
        return Err("Too many working-hour windows".to_string());
    }
    for window in &preferences.working_windows {
        if window.weekday > 6 {
            return Err("Working-hour weekday must be between 0 and 6".to_string());
        }
        let start = parse_clock(&window.start)?;
        let end = parse_clock(&window.end)?;
        if start >= end {
            return Err("Working-hour windows must end after they start".to_string());
        }
    }
    Ok(zone)
}

/// One weekday's windows sorted by start, with overlapping or touching
/// windows merged so a slot is never offered twice.
pub(crate) fn merged_windows(
    preferences: &AvailabilityPreferences,
    weekday: u8,
) -> Result<Vec<(NaiveTime, NaiveTime)>, String> {
    let mut windows = preferences
        .working_windows
        .iter()
        .filter(|window| window.weekday == weekday)
        .map(|window| Ok((parse_clock(&window.start)?, parse_clock(&window.end)?)))
        .collect::<Result<Vec<_>, String>>()?;
    windows.sort();
    let mut merged: Vec<(NaiveTime, NaiveTime)> = Vec::with_capacity(windows.len());
    for (start, end) in windows {
        match merged.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => merged.push((start, end)),
        }
    }
    Ok(merged)
}

fn busy_overlaps(start: DateTime<Utc>, end: DateTime<Utc>, busy: &[BusyInterval]) -> bool {
    busy.iter().any(|interval| {
        let Ok(interval_start) = parse_range(&interval.start) else {
            return false;
        };
        let Ok(interval_end) = parse_range(&interval.end) else {
            return false;
        };
        interval_start < end && interval_end > start
    })
}

/// The buffer an in-person meeting keeps free on each side; zero otherwise.
pub(crate) fn meeting_padding(in_person: bool, drive_time_buffer_minutes: u32) -> Duration {
    if in_person {
        Duration::minutes(i64::from(drive_time_buffer_minutes))
    } else {
        Duration::zero()
    }
}

/// The free time generated suggestions keep on each side of the slot: the
/// break between meetings, widened to the drive time buffer for an in-person
/// meeting when that is longer. Checking a proposed time never uses the
/// break; it keeps `meeting_padding` and its current meaning.
pub(crate) fn generated_meeting_padding(
    preferences: &AvailabilityPreferences,
    in_person: bool,
) -> Duration {
    let drive = meeting_padding(in_person, preferences.drive_time_buffer_minutes);
    let meeting_break = Duration::minutes(i64::from(preferences.meeting_break_minutes));
    drive.max(meeting_break)
}

pub(crate) fn local_datetime(zone: Tz, date: NaiveDate, time: NaiveTime) -> Option<DateTime<Utc>> {
    let local = NaiveDateTime::new(date, time);
    match zone.from_local_datetime(&local) {
        LocalResult::Single(value) => Some(value.with_timezone(&Utc)),
        // During a fall-back transition, use the earlier occurrence. During
        // spring-forward, nonexistent local times are skipped.
        LocalResult::Ambiguous(earlier, _) => Some(earlier.with_timezone(&Utc)),
        LocalResult::None => None,
    }
}

/// Most candidates returned by one search.
pub(crate) const MAX_CANDIDATES: usize = 20;

/// Free working-hour slots in the range, earliest first. `max_per_day`
/// spreads the result across days instead of filling it from the first one.
/// When the days hold more slots than `MAX_CANDIDATES`, the later-ranked slots
/// are dropped (every day's first slot before any day's second), never the
/// later days.
pub fn find_candidates(
    range_start: &str,
    range_end: &str,
    preferences: &AvailabilityPreferences,
    busy: &[BusyInterval],
    checked_calendar_count: usize,
    total_calendar_count: usize,
    max_per_day: Option<usize>,
) -> Result<Vec<AvailabilityCandidate>, String> {
    find_candidates_for(
        range_start,
        range_end,
        preferences,
        busy,
        checked_calendar_count,
        total_calendar_count,
        &CandidateSearch {
            max_per_day,
            ..CandidateSearch::default()
        },
    )
}

/// How `find_candidates_for` searches, beyond the range, preferences, and
/// busy times. The default is a plain earliest-first search.
#[derive(Debug, Default, Clone, Copy)]
pub struct CandidateSearch<'a> {
    /// Spreads candidates across days; `None` keeps the earliest slots.
    pub max_per_day: Option<usize>,
    /// Keeps the drive time buffer free beside every busy interval.
    pub in_person: bool,
    /// Returns continuous free windows rather than exact slots.
    pub flexible_windows: bool,
    /// Times already offered in other conversations.
    pub holds: &'a [HeldSlot],
    /// The end of the range shown to the user when the search runs past it
    /// for Show More: under `MAX_CANDIDATES`, every candidate starting before
    /// it is kept ahead of any later one.
    pub shown_end: Option<&'a str>,
    /// Local `YYYY-MM-DD` days to search; a day not listed offers nothing.
    /// Empty allows every day.
    pub dates: &'a [String],
    /// Times that do not work, avoided without drive time padding and
    /// without counting as checked calendars.
    pub excluded_times: &'a [BusyInterval],
    /// Counted meetings per local day on the user's own availability
    /// calendars, for the daily meeting limit. A day whose count reaches
    /// `AvailabilityPreferences::max_meetings_per_day` offers no times.
    pub meeting_day_counts: &'a [(NaiveDate, u32)],
}

/// Who has been offered a time that overlaps the slot, one entry per hold
/// owner, in the order the holds were given.
fn held_by(start: DateTime<Utc>, end: DateTime<Utc>, holds: &[HeldSlot]) -> Vec<HeldBy> {
    let mut result: Vec<HeldBy> = Vec::new();
    for hold in holds {
        if hold.start < end && hold.end > start && !result.contains(&hold.held_by) {
            result.push(hold.held_by.clone());
        }
    }
    result
}

/// `find_candidates`, where an in-person meeting also keeps the drive time
/// buffer free on both sides of the slot against every busy interval.
///
/// `holds` are times already offered in other conversations. A held slot
/// stays a candidate and says who it was offered to. When a day has more
/// slots than `max_per_day`, its unheld slots are kept ahead of its held
/// ones; the kept slots still come back in time order.
///
/// With `flexible_windows`, each free stretch of working hours is one
/// candidate, and a day keeps its longest windows under `max_per_day`.
#[allow(clippy::too_many_arguments)]
pub fn find_candidates_for(
    range_start: &str,
    range_end: &str,
    preferences: &AvailabilityPreferences,
    busy: &[BusyInterval],
    checked_calendar_count: usize,
    total_calendar_count: usize,
    search: &CandidateSearch,
) -> Result<Vec<AvailabilityCandidate>, String> {
    find_candidates_at(
        range_start,
        range_end,
        preferences,
        busy,
        checked_calendar_count,
        total_calendar_count,
        search,
        Utc::now(),
    )
}

/// `find_candidates_for` with the current time injected so the notice cutoff
/// can be checked against a fixed clock.
#[allow(clippy::too_many_arguments)]
fn find_candidates_at(
    range_start: &str,
    range_end: &str,
    preferences: &AvailabilityPreferences,
    busy: &[BusyInterval],
    checked_calendar_count: usize,
    total_calendar_count: usize,
    search: &CandidateSearch,
    now: DateTime<Utc>,
) -> Result<Vec<AvailabilityCandidate>, String> {
    let CandidateSearch {
        max_per_day,
        in_person,
        flexible_windows,
        holds,
        shown_end,
        dates,
        excluded_times,
        meeting_day_counts,
    } = *search;
    let shown_end = shown_end.map(parse_range).transpose()?;
    let padding = generated_meeting_padding(preferences, in_person);
    if max_per_day.is_some_and(|limit| !(1..=MAX_CANDIDATES).contains(&limit)) {
        return Err(format!(
            "Slots per day must be between 1 and {MAX_CANDIDATES}"
        ));
    }
    let per_day = max_per_day.unwrap_or(MAX_CANDIDATES);
    let range_start = parse_range(range_start)?;
    let range_end = parse_range(range_end)?;
    if range_end <= range_start {
        return Err("Availability range must end after it starts".to_string());
    }
    let zone = validate_preferences(preferences)?;
    let allowed_dates: Vec<NaiveDate> = dates
        .iter()
        .map(|date| parse_search_date(date))
        .collect::<Result<_, _>>()?;
    let cutoff = now + Duration::minutes(i64::from(preferences.minimum_notice_minutes));
    let range_start = range_start.max(cutoff);
    if range_start >= range_end {
        return Ok(Vec::new());
    }
    let first_date = range_start.with_timezone(&zone).date_naive();
    let last_date = range_end.with_timezone(&zone).date_naive();
    let mut date = first_date;
    let mut by_day: Vec<Vec<AvailabilityCandidate>> = Vec::new();
    let mut total = 0;
    let duration = Duration::minutes(preferences.default_duration_minutes as i64);
    let increment = Duration::minutes(preferences.slot_increment_minutes as i64);
    let blocked = if flexible_windows {
        let mut blocked: Vec<_> = busy
            .iter()
            .filter_map(|interval| {
                let start = parse_range(&interval.start).ok()?;
                let end = parse_range(&interval.end).ok()?;
                if end <= start {
                    return None;
                }
                Some((
                    start.checked_sub_signed(padding)?,
                    end.checked_add_signed(padding)?,
                ))
            })
            .chain(holds.iter().map(|hold| (hold.start, hold.end)))
            // Excluded times block a window without drive time padding.
            .chain(excluded_times.iter().filter_map(|interval| {
                let start = parse_range(&interval.start).ok()?;
                let end = parse_range(&interval.end).ok()?;
                (end > start).then_some((start, end))
            }))
            .collect();
        blocked.sort_unstable();
        blocked
    } else {
        Vec::new()
    };
    let status = if total_calendar_count == 0 {
        "unverified"
    } else if checked_calendar_count == total_calendar_count {
        "verified"
    } else {
        "partiallyChecked"
    };
    let candidate = |start: DateTime<Utc>, end: DateTime<Utc>| AvailabilityCandidate {
        start: start.to_rfc3339(),
        end: end.to_rfc3339(),
        status: status.to_string(),
        held_by: held_by(start, end, holds),
    };

    // Without a per-day limit the earliest slots fill the cap, so stop early.
    while date <= last_date && (max_per_day.is_some() || total < MAX_CANDIDATES) {
        // Named dates limit the searched days.
        if !allowed_dates.is_empty() && !allowed_dates.contains(&date) {
            by_day.push(Vec::new());
            date += Duration::days(1);
            continue;
        }
        let weekday = date.weekday().num_days_from_sunday() as u8;
        // A day already holding the daily meeting limit offers no times.
        let daily_limit = preferences.max_meetings_per_day;
        if daily_limit > 0
            && meeting_day_counts
                .iter()
                .find(|(day, _)| *day == date)
                .is_some_and(|(_, count)| *count >= daily_limit)
        {
            by_day.push(Vec::new());
            date += Duration::days(1);
            continue;
        }
        let mut candidates = Vec::new();
        for (start, end) in merged_windows(preferences, weekday)? {
            if flexible_windows {
                let Some(window_start) = local_datetime(zone, date, start) else {
                    continue;
                };
                let Some(window_end) = local_datetime(zone, date, end) else {
                    continue;
                };
                let mut cursor = window_start.max(range_start);
                let end = window_end.min(range_end);
                for &(blocked_start, blocked_end) in &blocked {
                    if blocked_end <= cursor {
                        continue;
                    }
                    if blocked_start >= end {
                        break;
                    }
                    if let Some((start, end)) = shareable_window(cursor, blocked_start, duration) {
                        candidates.push(candidate(start, end));
                    }
                    cursor = blocked_end;
                }
                if let Some((start, end)) = shareable_window(cursor, end, duration) {
                    candidates.push(candidate(start, end));
                }
                continue;
            }
            let mut cursor = start;
            while cursor + duration <= end {
                let Some(slot_start) = local_datetime(zone, date, cursor) else {
                    cursor += increment;
                    continue;
                };
                let Some(slot_end) = local_datetime(zone, date, cursor + duration) else {
                    cursor += increment;
                    continue;
                };
                if slot_start >= range_start
                    && slot_end <= range_end
                    && slot_start > now
                    && !busy_overlaps(slot_start - padding, slot_end + padding, busy)
                    // Excluded times block the slot itself, without padding.
                    && !busy_overlaps(slot_start, slot_end, excluded_times)
                {
                    candidates.push(candidate(slot_start, slot_end));
                }
                cursor += increment;
            }
        }
        // Unheld slots rank first within the day, so the per-day cap and the
        // overall cap drop held slots before unheld ones. Flexible windows
        // rank longest first, earliest among equal lengths, so a short gap
        // between meetings never crowds out an open afternoon.
        if flexible_windows {
            candidates.sort_by_key(|candidate| std::cmp::Reverse(candidate_minutes(candidate)));
        }
        let (unheld, held): (Vec<_>, Vec<_>) = candidates
            .into_iter()
            .partition(|candidate| candidate.held_by.is_empty());
        let candidates: Vec<_> = if flexible_windows || max_per_day.is_none() {
            unheld.into_iter().chain(held).take(per_day).collect()
        } else {
            let afternoon =
                NaiveTime::from_hms_opt(12, 0, 0).and_then(|noon| local_datetime(zone, date, noon));
            let mut kept = Vec::new();
            keep_spread(&mut kept, &unheld, afternoon, per_day);
            keep_spread(&mut kept, &held, afternoon, per_day);
            kept
        };
        total += candidates.len();
        by_day.push(candidates);
        date += Duration::days(1);
    }
    // Candidates in the shown range come first; without one, all are shown.
    let shown = |candidate: &AvailabilityCandidate| {
        shown_end.is_none_or(|end| parse_range(&candidate.start).is_ok_and(|start| start < end))
    };
    let mut kept = Vec::new();
    let deepest = by_day.iter().map(Vec::len).max().unwrap_or(0);
    for in_shown_range in [true, false] {
        for rank in 0..deepest {
            kept.extend(
                by_day
                    .iter()
                    .filter_map(|day| day.get(rank))
                    .filter(|candidate| shown(candidate) == in_shown_range)
                    .cloned(),
            );
        }
    }
    if max_per_day.is_none() {
        // One rank per day would otherwise reorder a plain earliest-first search.
        kept = by_day.into_iter().flatten().collect();
    }
    kept.truncate(MAX_CANDIDATES);
    kept.sort_by_key(|candidate| {
        chrono::DateTime::parse_from_rfc3339(&candidate.start)
            .map(|time| time.timestamp())
            .unwrap_or_default()
    });
    Ok(kept)
}

/// Adds a day's exact slots to `kept` until it holds `limit`: the earliest
/// slot, the earliest one from `afternoon` on, then the earliest others,
/// skipping any that overlap a slot already kept. Without this, a free
/// morning offers 9:00, 9:15, and 9:30, three versions of one time.
fn keep_spread(
    kept: &mut Vec<AvailabilityCandidate>,
    slots: &[AvailabilityCandidate],
    afternoon: Option<DateTime<Utc>>,
    limit: usize,
) {
    let span = |slot: &AvailabilityCandidate| {
        parse_range(&slot.start)
            .ok()
            .zip(parse_range(&slot.end).ok())
    };
    let first_afternoon = afternoon.and_then(|noon| {
        slots
            .iter()
            .position(|slot| span(slot).is_some_and(|(start, _)| start >= noon))
    });
    let order = std::iter::once(0)
        .chain(first_afternoon)
        .chain(0..slots.len());
    for index in order {
        if kept.len() >= limit {
            break;
        }
        let Some((slot, (start, end))) =
            slots.get(index).and_then(|slot| Some((slot, span(slot)?)))
        else {
            continue;
        };
        // A slot already kept overlaps itself, so it is never added twice.
        let overlaps = kept
            .iter()
            .filter_map(span)
            .any(|(kept_start, kept_end)| kept_start < end && start < kept_end);
        if !overlaps {
            kept.push(slot.clone());
        }
    }
}

/// A candidate's length in minutes; its times were written by this module.
fn candidate_minutes(candidate: &AvailabilityCandidate) -> i64 {
    let start = DateTime::parse_from_rfc3339(&candidate.start);
    let end = DateTime::parse_from_rfc3339(&candidate.end);
    match (start, end) {
        (Ok(start), Ok(end)) => (end - start).num_minutes(),
        _ => 0,
    }
}

/// Where a flexible window may start: offered windows begin on the quarter
/// hour, not the minute an earlier event ends (11:55 becomes 12:00).
const WINDOW_START_ALIGNMENT_MINUTES: i64 = 15;

// Round inward so the times shown in the reply are within verified
// availability. Every time zone in use is offset from UTC by a whole number of
// quarter hours, so a quarter hour in UTC is one in local time too.
pub(crate) fn shareable_window(
    start: DateTime<Utc>,
    end: DateTime<Utc>,
    duration: Duration,
) -> Option<(DateTime<Utc>, DateTime<Utc>)> {
    let step = Duration::minutes(WINDOW_START_ALIGNMENT_MINUTES);
    let floor = start.duration_trunc(step).ok()?;
    let start = if floor < start { floor + step } else { floor };
    let end = end.duration_trunc(Duration::minutes(1)).ok()?;
    (end - start >= duration).then_some((start, end))
}

pub fn check_time(
    start: &str,
    end: &str,
    busy: &[BusyInterval],
    checked_calendar_count: usize,
    total_calendar_count: usize,
) -> Result<String, String> {
    check_time_padded(
        start,
        end,
        busy,
        checked_calendar_count,
        total_calendar_count,
        Duration::zero(),
    )
}

/// `check_time`, with `padding` kept free on each side of the time.
pub fn check_time_padded(
    start: &str,
    end: &str,
    busy: &[BusyInterval],
    checked_calendar_count: usize,
    total_calendar_count: usize,
    padding: Duration,
) -> Result<String, String> {
    let start = parse_range(start)?;
    let end = parse_range(end)?;
    if end <= start {
        return Err("Proposed time must end after it starts".to_string());
    }
    if busy_overlaps(start - padding, end + padding, busy) {
        return Ok("conflicting".to_string());
    }
    if total_calendar_count == 0 {
        Ok("unverified".to_string())
    } else if checked_calendar_count < total_calendar_count {
        Ok("partiallyChecked".to_string())
    } else {
        Ok("free".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{AvailabilityWindow, BusyInterval};

    fn preferences() -> AvailabilityPreferences {
        AvailabilityPreferences {
            time_zone: "America/New_York".to_string(),
            working_windows: vec![AvailabilityWindow {
                weekday: 1,
                start: "09:00".to_string(),
                end: "12:00".to_string(),
            }],
            default_duration_minutes: 30,
            slot_increment_minutes: 30,
            drive_time_buffer_minutes: 0,
            minimum_notice_minutes: 60,
            meeting_break_minutes: 0,
            max_meetings_per_day: 0,
        }
    }

    #[test]
    fn drive_time_limits_and_cross_day_search_ranges() {
        for minutes in [
            0,
            MAX_DRIVE_TIME_BUFFER_MINUTES - 1,
            MAX_DRIVE_TIME_BUFFER_MINUTES,
        ] {
            let mut prefs = preferences();
            prefs.drive_time_buffer_minutes = minutes;
            assert!(validate_preferences(&prefs).is_ok());
        }
        let mut prefs = preferences();
        prefs.drive_time_buffer_minutes = MAX_DRIVE_TIME_BUFFER_MINUTES + 1;
        assert!(validate_preferences(&prefs).is_err());
        assert!(buffered_range("invalid", "2099-09-21T00:00:00Z", 30).is_err());
        assert!(buffered_range("2099-09-21T01:00:00Z", "2099-09-21T00:00:00Z", 30).is_err());
        assert_eq!(
            buffered_range("2099-09-21T00:00:00Z", "2099-09-21T23:45:00Z", 30).unwrap(),
            (
                "2099-09-20T23:30:00+00:00".into(),
                "2099-09-22T00:15:00+00:00".into()
            )
        );
    }

    fn instant(value: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(value)
            .unwrap()
            .with_timezone(&Utc)
    }

    #[test]
    fn minimum_notice_limits_are_validated() {
        for minutes in [0, 15, MAX_MINIMUM_NOTICE_MINUTES] {
            let mut prefs = preferences();
            prefs.minimum_notice_minutes = minutes;
            assert!(validate_preferences(&prefs).is_ok(), "{minutes}");
        }
        let mut prefs = preferences();
        prefs.minimum_notice_minutes = MAX_MINIMUM_NOTICE_MINUTES + 1;
        assert!(validate_preferences(&prefs).is_err());
        assert!(find_candidates(
            "2099-09-21T04:00:00Z",
            "2099-09-22T04:00:00Z",
            &prefs,
            &[],
            1,
            1,
            None,
        )
        .is_err());
    }

    #[test]
    fn break_and_daily_limit_limits_are_validated() {
        for minutes in [0, 15, MAX_MEETING_BREAK_MINUTES] {
            let mut prefs = preferences();
            prefs.meeting_break_minutes = minutes;
            assert!(validate_preferences(&prefs).is_ok(), "{minutes}");
        }
        let mut prefs = preferences();
        prefs.meeting_break_minutes = MAX_MEETING_BREAK_MINUTES + 1;
        assert!(validate_preferences(&prefs).is_err());
        for limit in [0, 1, MAX_MEETINGS_PER_DAY] {
            let mut prefs = preferences();
            prefs.max_meetings_per_day = limit;
            assert!(validate_preferences(&prefs).is_ok(), "{limit}");
        }
        let mut prefs = preferences();
        prefs.max_meetings_per_day = MAX_MEETINGS_PER_DAY + 1;
        assert!(validate_preferences(&prefs).is_err());
        assert!(find_candidates(
            "2099-09-21T04:00:00Z",
            "2099-09-22T04:00:00Z",
            &prefs,
            &[],
            1,
            1,
            None,
        )
        .is_err());
    }

    #[test]
    fn generated_slots_keep_the_meeting_break_free_beside_busy_times() {
        let mut prefs = preferences();
        prefs.time_zone = "UTC".into();
        prefs.working_windows = vec![window(1, "09:00", "12:00")];
        prefs.minimum_notice_minutes = 0;
        let busy = vec![BusyInterval {
            start: "2099-09-21T10:00:00+00:00".into(),
            end: "2099-09-21T10:30:00+00:00".into(),
        }];
        let starts = |prefs: &AvailabilityPreferences, search: &CandidateSearch| {
            find_candidates_at(
                "2099-09-21T00:00:00Z",
                "2099-09-21T13:00:00Z",
                prefs,
                &busy,
                1,
                1,
                search,
                instant("2099-09-21T00:00:00Z"),
            )
            .unwrap()
            .into_iter()
            .map(|candidate| candidate.start)
            .collect::<Vec<_>>()
        };
        // No break: only the busy half hour itself is skipped.
        assert_eq!(
            starts(&prefs, &CandidateSearch::default()),
            vec![
                "2099-09-21T09:00:00+00:00",
                "2099-09-21T09:30:00+00:00",
                "2099-09-21T10:30:00+00:00",
                "2099-09-21T11:00:00+00:00",
                "2099-09-21T11:30:00+00:00",
            ]
        );
        // A quarter-hour break also drops the slots touching the busy time.
        prefs.meeting_break_minutes = 15;
        assert_eq!(
            starts(&prefs, &CandidateSearch::default()),
            vec![
                "2099-09-21T09:00:00+00:00",
                "2099-09-21T11:00:00+00:00",
                "2099-09-21T11:30:00+00:00",
            ]
        );
        // Checking a proposed time keeps its old meaning: no break applies.
        assert_eq!(
            check_time_padded(
                "2099-09-21T09:30:00Z",
                "2099-09-21T10:00:00Z",
                &busy,
                1,
                1,
                meeting_padding(false, 30),
            )
            .unwrap(),
            "free"
        );
        // In person, the longer of break and drive buffer is kept free.
        prefs.meeting_break_minutes = 15;
        prefs.drive_time_buffer_minutes = 45;
        let in_person = CandidateSearch {
            in_person: true,
            ..CandidateSearch::default()
        };
        assert_eq!(
            starts(&prefs, &in_person),
            vec!["2099-09-21T11:30:00+00:00"]
        );
        prefs.meeting_break_minutes = 45;
        prefs.drive_time_buffer_minutes = 15;
        assert_eq!(
            starts(&prefs, &in_person),
            vec!["2099-09-21T11:30:00+00:00"]
        );
    }

    #[test]
    fn flexible_windows_keep_the_meeting_break_free_beside_busy_times() {
        let mut prefs = preferences();
        prefs.time_zone = "UTC".into();
        prefs.working_windows = vec![window(1, "09:00", "12:00")];
        prefs.minimum_notice_minutes = 0;
        let busy = vec![BusyInterval {
            start: "2099-09-21T10:00:00+00:00".into(),
            end: "2099-09-21T10:30:00+00:00".into(),
        }];
        let mut starts = |break_minutes: u32| {
            prefs.meeting_break_minutes = break_minutes;
            find_candidates_at(
                "2099-09-21T00:00:00Z",
                "2099-09-21T13:00:00Z",
                &prefs,
                &busy,
                1,
                1,
                &CandidateSearch {
                    flexible_windows: true,
                    ..CandidateSearch::default()
                },
                instant("2099-09-21T00:00:00Z"),
            )
            .unwrap()
            .into_iter()
            .map(|candidate| candidate.start)
            .collect::<Vec<_>>()
        };
        assert_eq!(
            starts(0),
            vec!["2099-09-21T09:00:00+00:00", "2099-09-21T10:30:00+00:00",]
        );
        assert_eq!(
            starts(15),
            vec!["2099-09-21T09:00:00+00:00", "2099-09-21T10:45:00+00:00",]
        );
    }

    #[test]
    fn a_day_at_the_daily_meeting_limit_offers_no_times() {
        let mut prefs = preferences();
        prefs.time_zone = "UTC".into();
        prefs.working_windows = vec![window(1, "09:00", "12:00"), window(2, "09:00", "12:00")];
        prefs.minimum_notice_minutes = 0;
        let monday = NaiveDate::from_ymd_opt(2099, 9, 21).unwrap();
        let counts = [(monday, 2)];
        let days = |prefs: &AvailabilityPreferences, flexible_windows: bool| {
            find_candidates_at(
                "2099-09-21T00:00:00Z",
                "2099-09-23T00:00:00Z",
                prefs,
                &[],
                1,
                1,
                &CandidateSearch {
                    flexible_windows,
                    meeting_day_counts: &counts,
                    ..CandidateSearch::default()
                },
                instant("2099-09-21T00:00:00Z"),
            )
            .unwrap()
            .into_iter()
            .map(|candidate| candidate.start[..10].to_string())
            .collect::<std::collections::HashSet<_>>()
        };
        prefs.max_meetings_per_day = 2;
        assert_eq!(
            days(&prefs, false),
            std::collections::HashSet::from(["2099-09-22".to_string()])
        );
        assert_eq!(
            days(&prefs, true),
            std::collections::HashSet::from(["2099-09-22".to_string()])
        );
        // One below the limit still offers the day, and zero disables the cap.
        prefs.max_meetings_per_day = 3;
        assert_eq!(days(&prefs, false).len(), 2);
        prefs.max_meetings_per_day = 0;
        assert_eq!(days(&prefs, false).len(), 2);
    }

    #[test]
    fn generated_slots_start_after_the_minimum_notice_before_ranking() {
        let mut prefs = preferences();
        prefs.time_zone = "UTC".into();
        prefs.working_windows = vec![window(1, "09:00", "12:00")];
        let mut starts = |notice: u32| {
            prefs.minimum_notice_minutes = notice;
            find_candidates_at(
                "2099-09-21T09:55:00Z",
                "2099-09-21T12:00:00Z",
                &prefs,
                &[],
                1,
                1,
                &CandidateSearch::default(),
                instant("2099-09-21T09:55:00Z"),
            )
            .unwrap()
            .into_iter()
            .map(|candidate| candidate.start)
            .collect::<Vec<_>>()
        };
        // At 9:55 the default hour of notice must not offer 10:00.
        assert_eq!(
            starts(crate::models::DEFAULT_MINIMUM_NOTICE_MINUTES),
            vec!["2099-09-21T11:00:00+00:00", "2099-09-21T11:30:00+00:00"]
        );
        // A configured shorter notice brings 10:30 back, still not 10:00.
        assert_eq!(
            starts(30),
            vec![
                "2099-09-21T10:30:00+00:00",
                "2099-09-21T11:00:00+00:00",
                "2099-09-21T11:30:00+00:00"
            ]
        );
        // Zero notice restores offering any time after now.
        assert_eq!(starts(0)[0], "2099-09-21T10:00:00+00:00");
    }

    #[test]
    fn a_slot_exactly_on_the_notice_cutoff_is_offered() {
        let mut prefs = preferences();
        prefs.time_zone = "UTC".into();
        prefs.working_windows = vec![window(1, "09:00", "12:00")];
        prefs.default_duration_minutes = 5;
        prefs.slot_increment_minutes = 5;
        prefs.minimum_notice_minutes = 60;
        let starts = find_candidates_at(
            "2099-09-21T09:55:00Z",
            "2099-09-21T12:00:00Z",
            &prefs,
            &[],
            1,
            1,
            &CandidateSearch::default(),
            instant("2099-09-21T09:55:00Z"),
        )
        .unwrap()
        .into_iter()
        .map(|candidate| candidate.start)
        .collect::<Vec<_>>();
        // 10:55 is exactly 60 minutes after 9:55, so it is allowed; 10:50 is not.
        assert_eq!(starts[0], "2099-09-21T10:55:00+00:00");
        assert!(!starts
            .iter()
            .any(|start| start == "2099-09-21T10:50:00+00:00"));
    }

    #[test]
    fn flexible_windows_start_after_the_minimum_notice() {
        let mut prefs = preferences();
        prefs.time_zone = "UTC".into();
        prefs.working_windows = vec![window(1, "09:00", "12:00")];
        let mut starts = |notice: u32| {
            prefs.minimum_notice_minutes = notice;
            find_candidates_at(
                "2099-09-21T09:55:00Z",
                "2099-09-21T12:00:00Z",
                &prefs,
                &[],
                1,
                1,
                &CandidateSearch {
                    flexible_windows: true,
                    ..CandidateSearch::default()
                },
                instant("2099-09-21T09:55:00Z"),
            )
            .unwrap()
            .into_iter()
            .map(|candidate| candidate.start)
            .collect::<Vec<_>>()
        };
        // The window would align to 10:00, but an hour of notice pushes its
        // first shared window past the cutoff.
        assert_eq!(starts(60), vec!["2099-09-21T11:00:00+00:00"]);
        assert_eq!(starts(0)[0], "2099-09-21T10:00:00+00:00");
    }

    #[test]
    fn skips_busy_slots_and_marks_coverage() {
        let candidates = find_candidates(
            "2099-09-21T00:00:00Z",
            "2099-09-22T00:00:00Z",
            &preferences(),
            &[BusyInterval {
                start: "2099-09-21T13:30:00Z".to_string(),
                end: "2099-09-21T14:30:00Z".to_string(),
            }],
            1,
            1,
            None,
        )
        .unwrap();
        assert_eq!(candidates[0].start, "2099-09-21T13:00:00+00:00");
        assert!(candidates
            .iter()
            .all(|candidate| candidate.status == "verified"));
        assert!(!candidates
            .iter()
            .any(|candidate| candidate.start == "2099-09-21T13:30:00+00:00"));
    }

    fn utc_morning_preferences() -> AvailabilityPreferences {
        let mut preferences = preferences();
        preferences.time_zone = "UTC".into();
        preferences.working_windows =
            vec![window(1, "09:00", "12:00"), window(2, "09:00", "12:00")];
        preferences.minimum_notice_minutes = 0;
        preferences
    }

    #[test]
    fn named_dates_offer_nothing_on_other_days() {
        let prefs = utc_morning_preferences();
        let tuesday_only = ["2099-09-22".to_string()];
        let found = find_candidates_at(
            "2099-09-21T00:00:00Z",
            "2099-09-23T00:00:00Z",
            &prefs,
            &[],
            1,
            1,
            &CandidateSearch {
                dates: &tuesday_only,
                ..CandidateSearch::default()
            },
            instant("2099-09-20T00:00:00Z"),
        )
        .unwrap();
        assert!(!found.is_empty());
        assert!(found
            .iter()
            .all(|candidate| candidate.start.starts_with("2099-09-22")));
        let malformed = ["09/22/2099".to_string()];
        assert!(find_candidates_at(
            "2099-09-21T00:00:00Z",
            "2099-09-23T00:00:00Z",
            &prefs,
            &[],
            1,
            1,
            &CandidateSearch {
                dates: &malformed,
                ..CandidateSearch::default()
            },
            instant("2099-09-20T00:00:00Z"),
        )
        .is_err());
    }

    #[test]
    fn search_limits_are_validated_at_the_request_boundary() {
        let interval = |start: &str, end: &str| BusyInterval {
            start: start.to_string(),
            end: end.to_string(),
        };
        assert!(validate_search_limits(&[], &[]).is_ok());
        assert!(validate_search_limits(
            &["2099-09-22".to_string()],
            &[interval("2099-09-22T10:00:00Z", "2099-09-22T11:00:00Z")]
        )
        .is_ok());
        assert!(validate_search_limits(&["2099-9-22".to_string()], &[]).is_err());
        assert!(validate_search_limits(
            &vec!["2099-09-22".to_string(); MAX_AVAILABILITY_SEARCH_DATES + 1],
            &[]
        )
        .is_err());
        assert!(validate_search_limits(
            &[],
            &[interval("2099-09-22T11:00:00Z", "2099-09-22T11:00:00Z")]
        )
        .is_err());
        assert!(validate_search_limits(&[], &[interval("soon", "2099-09-22T11:00:00Z")]).is_err());
        assert!(validate_search_limits(
            &[],
            &vec![
                interval("2099-09-22T10:00:00Z", "2099-09-22T11:00:00Z");
                MAX_AVAILABILITY_EXCLUDED_TIMES + 1
            ]
        )
        .is_err());
    }

    #[test]
    fn excluded_times_block_slots_without_drive_time_padding() {
        let mut prefs = utc_morning_preferences();
        prefs.drive_time_buffer_minutes = 60;
        let excluded = [BusyInterval {
            start: "2099-09-21T10:00:00Z".into(),
            end: "2099-09-21T11:00:00Z".into(),
        }];
        let search = |flexible_windows: bool| CandidateSearch {
            in_person: true,
            flexible_windows,
            excluded_times: &excluded,
            ..CandidateSearch::default()
        };
        let slots = find_candidates_at(
            "2099-09-21T00:00:00Z",
            "2099-09-22T00:00:00Z",
            &prefs,
            &[],
            1,
            1,
            &search(false),
            instant("2099-09-20T00:00:00Z"),
        )
        .unwrap()
        .into_iter()
        .map(|candidate| candidate.start)
        .collect::<Vec<_>>();
        // 09:30–10:00 touches the exclusion but is kept: no padding is applied
        // against excluded times, unlike busy intervals.
        assert_eq!(
            slots,
            [
                "2099-09-21T09:00:00+00:00",
                "2099-09-21T09:30:00+00:00",
                "2099-09-21T11:00:00+00:00",
                "2099-09-21T11:30:00+00:00"
            ]
        );
        let windows = find_candidates_at(
            "2099-09-21T00:00:00Z",
            "2099-09-22T00:00:00Z",
            &prefs,
            &[],
            1,
            1,
            &search(true),
            instant("2099-09-20T00:00:00Z"),
        )
        .unwrap()
        .into_iter()
        .map(|candidate| (candidate.start, candidate.end))
        .collect::<Vec<_>>();
        assert_eq!(
            windows,
            [
                (
                    "2099-09-21T09:00:00+00:00".to_string(),
                    "2099-09-21T10:00:00+00:00".to_string()
                ),
                (
                    "2099-09-21T11:00:00+00:00".to_string(),
                    "2099-09-21T12:00:00+00:00".to_string()
                )
            ]
        );
    }

    #[test]
    fn handles_dst_transition_without_creating_invalid_local_times() {
        let mut preferences = preferences();
        preferences.working_windows = vec![AvailabilityWindow {
            weekday: 0,
            start: "01:00".to_string(),
            end: "04:00".to_string(),
        }];
        // Sunday 2099-03-08 is the US spring-forward day: New York local
        // time jumps from 02:00 EST straight to 03:00 EDT.
        let candidates = find_candidates(
            "2099-03-08T05:00:00Z",
            "2099-03-09T04:00:00Z",
            &preferences,
            &[],
            0,
            0,
            None,
        )
        .unwrap();
        assert!(!candidates.is_empty());
        assert!(candidates
            .iter()
            .all(|candidate| candidate.status == "unverified"));
        let slots = candidates
            .iter()
            .map(|candidate| (candidate.start.as_str(), candidate.end.as_str()))
            .collect::<Vec<_>>();
        // 01:00 EST is 06:00Z and 03:00 EDT is 07:00Z. Slots that start or
        // end inside the nonexistent 02:00 local hour are skipped.
        assert_eq!(
            slots,
            vec![
                ("2099-03-08T06:00:00+00:00", "2099-03-08T06:30:00+00:00"),
                ("2099-03-08T07:00:00+00:00", "2099-03-08T07:30:00+00:00"),
                ("2099-03-08T07:30:00+00:00", "2099-03-08T08:00:00+00:00"),
            ]
        );
    }

    #[test]
    fn flexible_lunch_windows_keep_full_days_and_split_around_conflicts_and_holds() {
        let mut preferences = preferences();
        preferences.working_windows = (1..=4)
            .map(|weekday| AvailabilityWindow {
                weekday,
                start: "11:30".into(),
                end: "14:00".into(),
            })
            .collect();
        preferences.default_duration_minutes = 60;
        preferences.drive_time_buffer_minutes = 5;
        let busy = [BusyInterval {
            start: "2099-09-22T16:40:00Z".into(),
            end: "2099-09-22T16:49:30Z".into(),
        }];
        let holds = [held("2099-09-23T17:00:00Z", "2099-09-23T18:00:00Z", "ana")];
        let found = find_candidates_for(
            "2099-09-21T04:00:00Z",
            "2099-09-24T16:29:30Z",
            &preferences,
            &busy,
            1,
            1,
            &CandidateSearch {
                max_per_day: Some(3),
                in_person: true,
                flexible_windows: true,
                holds: &holds,
                ..CandidateSearch::default()
            },
        )
        .unwrap();
        let windows: Vec<_> = found
            .iter()
            .map(|candidate| (candidate.start.as_str(), candidate.end.as_str()))
            .collect();
        assert_eq!(
            windows,
            [
                ("2099-09-21T15:30:00+00:00", "2099-09-21T18:00:00+00:00"),
                ("2099-09-22T15:30:00+00:00", "2099-09-22T16:35:00+00:00"),
                // Free from 12:54:30 after the buffer; the window starts at 1:00.
                ("2099-09-22T17:00:00+00:00", "2099-09-22T18:00:00+00:00"),
                ("2099-09-23T15:30:00+00:00", "2099-09-23T17:00:00+00:00"),
            ]
        );
        assert!(found
            .iter()
            .all(|candidate| candidate.status == "verified" && candidate.held_by.is_empty()));
    }

    #[test]
    fn flexible_windows_start_on_the_quarter_hour_after_an_event() {
        let mut preferences = preferences();
        preferences.working_windows = (1..=2)
            .map(|weekday| AvailabilityWindow {
                weekday,
                start: "11:00".into(),
                end: "14:00".into(),
            })
            .collect();
        preferences.default_duration_minutes = 60;
        // New York (UTC-4). Monday's event ends at 11:55, Tuesday's at 12:05
        // with the next at 1:10.
        let busy = [
            BusyInterval {
                start: "2099-09-21T15:00:00Z".into(),
                end: "2099-09-21T15:55:00Z".into(),
            },
            BusyInterval {
                start: "2099-09-22T15:00:00Z".into(),
                end: "2099-09-22T16:05:00Z".into(),
            },
            BusyInterval {
                start: "2099-09-22T17:10:00Z".into(),
                end: "2099-09-22T18:00:00Z".into(),
            },
        ];
        let found = find_candidates_for(
            "2099-09-21T04:00:00Z",
            "2099-09-23T04:00:00Z",
            &preferences,
            &busy,
            1,
            1,
            &CandidateSearch {
                max_per_day: Some(3),
                flexible_windows: true,
                ..CandidateSearch::default()
            },
        )
        .unwrap();
        let windows: Vec<_> = found
            .iter()
            .map(|candidate| (candidate.start.as_str(), candidate.end.as_str()))
            .collect();
        assert_eq!(
            windows,
            [
                // 12:00 to 2:00, not 11:55.
                ("2099-09-21T16:00:00+00:00", "2099-09-21T18:00:00+00:00"),
                // Tuesday's 12:05 to 1:10 gap starts at 12:15, leaving less
                // than the hour, and the rest of the day is busy.
            ]
        );
    }

    #[test]
    fn a_day_keeps_its_longest_flexible_windows_under_the_per_day_cap() {
        let mut preferences = preferences();
        preferences.working_windows = vec![AvailabilityWindow {
            weekday: 1,
            start: "09:00".into(),
            end: "17:00".into(),
        }];
        // Monday in New York (UTC-4): meetings at 9:30, 11:00, 12:00 and 1:00
        // leave 30, 60, 30 and 30 minute gaps in the morning, then 1:30 to 5:00.
        let busy = [
            ("2099-09-21T13:30:00Z", "2099-09-21T14:00:00Z"),
            ("2099-09-21T15:00:00Z", "2099-09-21T15:30:00Z"),
            ("2099-09-21T16:00:00Z", "2099-09-21T16:30:00Z"),
            ("2099-09-21T17:00:00Z", "2099-09-21T17:30:00Z"),
        ]
        .map(|(start, end)| BusyInterval {
            start: start.into(),
            end: end.into(),
        });
        let search = |per_day| {
            find_candidates_for(
                "2099-09-21T04:00:00Z",
                "2099-09-22T04:00:00Z",
                &preferences,
                &busy,
                1,
                1,
                &CandidateSearch {
                    max_per_day: Some(per_day),
                    flexible_windows: true,
                    ..CandidateSearch::default()
                },
            )
            .unwrap()
            .into_iter()
            .map(|candidate| (candidate.start, candidate.end))
            .collect::<Vec<_>>()
        };
        let window = |start: &str, end: &str| (start.to_string(), end.to_string());
        // The afternoon and the hour are kept, then the earliest half hour;
        // the kept windows still come back in time order.
        assert_eq!(
            search(3),
            [
                window("2099-09-21T13:00:00+00:00", "2099-09-21T13:30:00+00:00"),
                window("2099-09-21T14:00:00+00:00", "2099-09-21T15:00:00+00:00"),
                window("2099-09-21T17:30:00+00:00", "2099-09-21T21:00:00+00:00"),
            ]
        );
        assert_eq!(
            search(1),
            [window(
                "2099-09-21T17:30:00+00:00",
                "2099-09-21T21:00:00+00:00"
            )]
        );
    }

    #[test]
    fn an_in_person_slot_keeps_the_drive_time_buffer_beside_any_busy_interval() {
        let mut preferences = preferences();
        preferences.drive_time_buffer_minutes = 30;
        // Monday 2099-09-21, 9:00 to 9:30 in New York: a meeting with no location.
        let busy = [BusyInterval {
            start: "2099-09-21T13:00:00Z".to_string(),
            end: "2099-09-21T13:30:00Z".to_string(),
        }];
        let range = ("2099-09-21T04:00:00Z", "2099-09-22T04:00:00Z");
        let starts = |preferences: &AvailabilityPreferences, in_person| {
            find_candidates_for(
                range.0,
                range.1,
                preferences,
                &busy,
                1,
                1,
                &CandidateSearch {
                    in_person,
                    ..CandidateSearch::default()
                },
            )
            .unwrap()
            .into_iter()
            .map(|candidate| candidate.start)
            .collect::<Vec<_>>()
        };
        // Not in person, 9:30 is offered right after it.
        assert_eq!(starts(&preferences, false)[0], "2099-09-21T13:30:00+00:00");
        // In person, the first time a full buffer later is 10:00.
        assert_eq!(
            starts(&preferences, true),
            vec![
                "2099-09-21T14:00:00+00:00",
                "2099-09-21T14:30:00+00:00",
                "2099-09-21T15:00:00+00:00",
                "2099-09-21T15:30:00+00:00"
            ]
        );
        // The buffer also applies before the busy interval.
        let early = [BusyInterval {
            start: "2099-09-21T14:00:00Z".to_string(),
            end: "2099-09-21T14:30:00Z".to_string(),
        }];
        let before = find_candidates_for(
            range.0,
            range.1,
            &preferences,
            &early,
            1,
            1,
            &CandidateSearch {
                in_person: true,
                ..CandidateSearch::default()
            },
        )
        .unwrap();
        assert!(before
            .iter()
            .all(|c| c.start != "2099-09-21T13:30:00+00:00"));
        assert!(before
            .iter()
            .any(|c| c.start == "2099-09-21T13:00:00+00:00"));
        // With no buffer, in person changes nothing.
        preferences.drive_time_buffer_minutes = 0;
        assert_eq!(starts(&preferences, true), starts(&preferences, false));
    }

    #[test]
    fn checking_an_in_person_time_counts_the_buffer_as_a_conflict() {
        let busy = [BusyInterval {
            start: "2099-09-21T13:00:00Z".to_string(),
            end: "2099-09-21T13:30:00Z".to_string(),
        }];
        let (start, end) = ("2099-09-21T13:40:00Z", "2099-09-21T14:10:00Z");
        assert_eq!(check_time(start, end, &busy, 1, 1).unwrap(), "free");
        let padding = meeting_padding(true, 30);
        assert_eq!(
            check_time_padded(start, end, &busy, 1, 1, padding).unwrap(),
            "conflicting"
        );
        // Not in person, the buffer is not applied.
        assert_eq!(
            check_time_padded(start, end, &busy, 1, 1, meeting_padding(false, 30)).unwrap(),
            "free"
        );
        // Exactly the buffer away is free.
        assert_eq!(
            check_time_padded("2099-09-21T14:00:00Z", end, &busy, 1, 1, padding).unwrap(),
            "free"
        );
    }

    #[test]
    fn a_full_cap_drops_later_slots_not_later_days() {
        let mut preferences = preferences();
        preferences.working_windows = (0..=6)
            .map(|weekday| AvailabilityWindow {
                weekday,
                start: "09:00".to_string(),
                end: "17:00".to_string(),
            })
            .collect();
        // Fourteen days of three slots each is far over the cap.
        let found = find_candidates(
            "2099-09-21T04:00:00Z",
            "2099-10-05T04:00:00Z",
            &preferences,
            &[],
            1,
            1,
            Some(3),
        )
        .unwrap();
        assert_eq!(found.len(), MAX_CANDIDATES);
        for day in 21..=30 {
            let prefix = format!("2099-09-{day}");
            assert!(
                found.iter().any(|c| c.start.starts_with(&prefix)),
                "{prefix}"
            );
        }
        for day in 1..=4 {
            let prefix = format!("2099-10-0{day}");
            assert!(
                found.iter().any(|c| c.start.starts_with(&prefix)),
                "{prefix}"
            );
        }
        // Fourteen first slots, then six second slots on the earliest days.
        assert_eq!(
            found
                .iter()
                .filter(|c| c.start.starts_with("2099-09-21"))
                .count(),
            2
        );
        assert_eq!(
            found
                .iter()
                .filter(|c| c.start.starts_with("2099-10-04"))
                .count(),
            1
        );
        let mut sorted = found.iter().map(|c| c.start.clone()).collect::<Vec<_>>();
        sorted.sort();
        assert_eq!(
            sorted,
            found.iter().map(|c| c.start.clone()).collect::<Vec<_>>()
        );
    }

    #[test]
    fn exact_slots_on_one_day_never_overlap_and_reach_the_afternoon() {
        let mut preferences = preferences();
        preferences.working_windows = vec![window(1, "09:00", "17:00")];
        preferences.slot_increment_minutes = 15;
        // Monday in New York (UTC-4), free all day; 9:00 is taken.
        let busy = [BusyInterval {
            start: "2099-09-21T13:00:00Z".into(),
            end: "2099-09-21T13:30:00Z".into(),
        }];
        let search = |max_per_day| {
            find_candidates_for(
                "2099-09-21T04:00:00Z",
                "2099-09-22T04:00:00Z",
                &preferences,
                &busy,
                1,
                1,
                &CandidateSearch {
                    max_per_day,
                    ..CandidateSearch::default()
                },
            )
            .unwrap()
            .into_iter()
            .map(|candidate| candidate.start)
            .collect::<Vec<_>>()
        };
        // The first morning time, the first afternoon time, then the next
        // morning time that doesn't overlap: not 9:30, 9:45, and 10:00.
        assert_eq!(
            search(Some(3)),
            [
                "2099-09-21T13:30:00+00:00",
                "2099-09-21T14:00:00+00:00",
                "2099-09-21T16:00:00+00:00",
            ]
        );
        assert_eq!(search(Some(1)), ["2099-09-21T13:30:00+00:00"]);
        // A plain earliest-first search still lists every start.
        assert_eq!(
            search(None)[..3],
            [
                "2099-09-21T13:30:00+00:00",
                "2099-09-21T13:45:00+00:00",
                "2099-09-21T14:00:00+00:00",
            ]
        );
    }

    #[test]
    fn the_cap_fills_from_the_shown_range_before_days_searched_past_it() {
        let mut preferences = preferences();
        preferences.working_windows = (1..=5).map(|day| window(day, "09:00", "12:00")).collect();
        // Four weeks searched, two shown: ten weekdays each, three slots a day.
        let shown_end = "2099-10-05T04:00:00Z";
        let search = |shown_end| {
            find_candidates_for(
                "2099-09-21T04:00:00Z",
                "2099-10-19T04:00:00Z",
                &preferences,
                &[],
                1,
                1,
                &CandidateSearch {
                    max_per_day: Some(3),
                    shown_end,
                    ..CandidateSearch::default()
                },
            )
            .unwrap()
        };
        let days = |found: &[AvailabilityCandidate]| {
            found
                .iter()
                .map(|candidate| candidate.start[..10].to_string())
                .collect::<std::collections::BTreeSet<_>>()
                .len()
        };
        // Without a shown range, each of the twenty days' first slot fills the cap.
        let all = search(None);
        assert_eq!((all.len(), days(&all)), (MAX_CANDIDATES, 20));
        // With one, the shown days keep two slots each and later days wait.
        let shown = search(Some(shown_end));
        assert_eq!((shown.len(), days(&shown)), (MAX_CANDIDATES, 10));
        assert!(shown
            .iter()
            .all(|candidate| candidate.start.as_str() < shown_end));
        // A shown end that isn't a time is refused rather than ignored.
        assert!(find_candidates_for(
            "2099-09-21T04:00:00Z",
            "2099-10-19T04:00:00Z",
            &preferences,
            &[],
            1,
            1,
            &CandidateSearch {
                shown_end: Some("next week"),
                ..CandidateSearch::default()
            },
        )
        .is_err());
    }

    #[test]
    fn a_per_day_limit_spreads_candidates_across_days() {
        let mut preferences = preferences();
        preferences.working_windows = (1..=5)
            .map(|weekday| AvailabilityWindow {
                weekday,
                start: "09:00".to_string(),
                end: "17:00".to_string(),
            })
            .collect();
        // Monday 2099-09-21 through Friday 2099-09-25, New York time.
        let range = ("2099-09-21T04:00:00Z", "2099-09-26T04:00:00Z");
        let busy = [BusyInterval {
            start: "2099-09-22T13:00:00Z".to_string(),
            end: "2099-09-22T15:00:00Z".to_string(),
        }];
        let unlimited = find_candidates(range.0, range.1, &preferences, &busy, 1, 1, None).unwrap();
        assert_eq!(unlimited.len(), MAX_CANDIDATES);
        // Without a limit, Monday's sixteen half-hour slots come first.
        assert_eq!(
            unlimited
                .iter()
                .filter(|candidate| candidate.start.starts_with("2099-09-21"))
                .count(),
            16
        );
        assert_eq!(unlimited[1].start, "2099-09-21T13:30:00+00:00");

        let spread = find_candidates(range.0, range.1, &preferences, &busy, 1, 1, Some(1)).unwrap();
        let starts = spread
            .iter()
            .map(|candidate| candidate.start.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            starts,
            vec![
                "2099-09-21T13:00:00+00:00",
                "2099-09-22T15:00:00+00:00",
                "2099-09-23T13:00:00+00:00",
                "2099-09-24T13:00:00+00:00",
                "2099-09-25T13:00:00+00:00",
            ]
        );
        assert_eq!(
            find_candidates(range.0, range.1, &preferences, &busy, 1, 1, Some(2))
                .unwrap()
                .len(),
            10
        );
        assert_eq!(
            find_candidates(
                range.0,
                range.1,
                &preferences,
                &busy,
                1,
                1,
                Some(MAX_CANDIDATES)
            )
            .unwrap()
            .len(),
            MAX_CANDIDATES
        );
        assert!(find_candidates(range.0, range.1, &preferences, &busy, 1, 1, Some(0)).is_err());
        assert!(find_candidates(
            range.0,
            range.1,
            &preferences,
            &busy,
            1,
            1,
            Some(MAX_CANDIDATES + 1)
        )
        .is_err());
    }

    fn held(start: &str, end: &str, name: &str) -> HeldSlot {
        let time = |value: &str| {
            DateTime::parse_from_rfc3339(value)
                .unwrap()
                .with_timezone(&Utc)
        };
        HeldSlot {
            start: time(start),
            end: time(end),
            held_by: HeldBy {
                thread_id: Some(format!("me@example.com:{name}")),
                recipients: vec![crate::db::offered_holds::HoldRecipientView {
                    email: format!("{name}@example.com"),
                    name: Some(name.to_string()),
                }],
            },
        }
    }

    #[test]
    fn held_slots_stay_candidates_but_yield_to_unheld_ones_under_the_per_day_cap() {
        let mut preferences = preferences();
        preferences.working_windows = (1..=2)
            .map(|weekday| AvailabilityWindow {
                weekday,
                start: "09:00".to_string(),
                end: "11:00".to_string(),
            })
            .collect();
        // Monday 2099-09-21 and Tuesday 2099-09-22, New York time (UTC-4).
        let range = ("2099-09-21T04:00:00Z", "2099-09-23T04:00:00Z");
        let holds = [
            // Stan holds Monday 9:00 and 9:30; Ana holds 9:15–9:45 too.
            held("2099-09-21T13:00:00Z", "2099-09-21T14:00:00Z", "stan"),
            held("2099-09-21T13:15:00Z", "2099-09-21T13:45:00Z", "ana"),
            // Tuesday is held all morning.
            held("2099-09-22T13:00:00Z", "2099-09-22T15:00:00Z", "bo"),
        ];
        let search = |per_day| {
            find_candidates_for(
                range.0,
                range.1,
                &preferences,
                &[],
                1,
                1,
                &CandidateSearch {
                    max_per_day: per_day,
                    holds: &holds,
                    ..CandidateSearch::default()
                },
            )
            .unwrap()
        };
        let starts = |found: &[AvailabilityCandidate]| {
            found
                .iter()
                .map(|candidate| candidate.start.clone())
                .collect::<Vec<_>>()
        };

        // One a day: Monday's first unheld slot; Tuesday has only held ones.
        let one = search(Some(1));
        assert_eq!(
            starts(&one),
            vec!["2099-09-21T14:00:00+00:00", "2099-09-22T13:00:00+00:00"]
        );
        assert!(one[0].held_by.is_empty());
        assert_eq!(one[1].held_by[0].recipients[0].name.as_deref(), Some("bo"));

        // Three a day: Monday's two unheld slots come before a held one, and
        // the kept slots return in time order.
        let three = search(Some(3));
        assert_eq!(
            starts(&three),
            vec![
                "2099-09-21T13:00:00+00:00",
                "2099-09-21T14:00:00+00:00",
                "2099-09-21T14:30:00+00:00",
                "2099-09-22T13:00:00+00:00",
                "2099-09-22T13:30:00+00:00",
                "2099-09-22T14:00:00+00:00",
            ]
        );
        assert_eq!(
            three[0]
                .held_by
                .iter()
                .map(|by| by.thread_id.clone().unwrap())
                .collect::<Vec<_>>(),
            vec!["me@example.com:stan", "me@example.com:ana"],
            "each conversation the time was offered in"
        );
        assert!(three[1].held_by.is_empty() && three[2].held_by.is_empty());

        // Without holds, nothing changes.
        let plain = find_candidates(range.0, range.1, &preferences, &[], 1, 1, Some(1)).unwrap();
        assert_eq!(
            starts(&plain),
            vec!["2099-09-21T13:00:00+00:00", "2099-09-22T13:00:00+00:00"]
        );
        assert!(plain.iter().all(|candidate| candidate.held_by.is_empty()));
    }

    fn window(weekday: u8, start: &str, end: &str) -> AvailabilityWindow {
        AvailabilityWindow {
            weekday,
            start: start.to_string(),
            end: end.to_string(),
        }
    }

    fn slot_starts(preferences: &AvailabilityPreferences) -> Vec<String> {
        // Monday 2099-09-21, New York time (UTC-4).
        find_candidates(
            "2099-09-21T04:00:00Z",
            "2099-09-22T04:00:00Z",
            preferences,
            &[],
            1,
            1,
            None,
        )
        .unwrap()
        .into_iter()
        .map(|candidate| candidate.start)
        .collect()
    }

    #[test]
    fn several_windows_on_one_day_leave_the_gaps_unavailable() {
        let mut preferences = preferences();
        preferences.slot_increment_minutes = 60;
        preferences.working_windows =
            vec![window(1, "13:00", "15:00"), window(1, "09:00", "12:00")];
        assert_eq!(
            slot_starts(&preferences),
            vec![
                "2099-09-21T13:00:00+00:00",
                "2099-09-21T14:00:00+00:00",
                "2099-09-21T15:00:00+00:00",
                "2099-09-21T17:00:00+00:00",
                "2099-09-21T18:00:00+00:00",
            ]
        );
    }

    #[test]
    fn overlapping_or_touching_windows_merge_without_duplicate_slots() {
        let mut preferences = preferences();
        preferences.slot_increment_minutes = 60;
        preferences.working_windows = vec![
            window(1, "09:00", "11:00"),
            window(1, "10:00", "12:00"),
            window(1, "12:00", "13:00"),
        ];
        let starts = slot_starts(&preferences);
        assert_eq!(starts.len(), 4);
        assert_eq!(starts.first().unwrap(), "2099-09-21T13:00:00+00:00");
        assert_eq!(starts.last().unwrap(), "2099-09-21T16:00:00+00:00");
    }

    #[test]
    fn working_window_count_is_limited() {
        let mut preferences = preferences();
        preferences.working_windows = (0..MAX_WORKING_WINDOWS)
            .map(|index| {
                window(
                    (index % 7) as u8,
                    &format!("{:02}:00", index / 7 * 2 + 8),
                    &format!("{:02}:00", index / 7 * 2 + 9),
                )
            })
            .collect();
        assert!(validate_preferences(&preferences).is_ok());
        preferences
            .working_windows
            .push(window(0, "20:00", "21:00"));
        assert!(validate_preferences(&preferences).is_err());
    }

    #[test]
    fn proposed_time_reports_coverage_state() {
        assert_eq!(
            check_time("2026-09-21T13:00:00Z", "2026-09-21T13:30:00Z", &[], 0, 0).unwrap(),
            "unverified"
        );
        assert_eq!(
            check_time("2026-09-21T13:00:00Z", "2026-09-21T13:30:00Z", &[], 1, 2).unwrap(),
            "partiallyChecked"
        );
    }
}
