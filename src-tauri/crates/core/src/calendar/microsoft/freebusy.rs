use chrono::TimeZone as _;

use crate::models::BusyInterval;

use super::{
    convert_graph_datetime, graph_all_day_date, prefer_header, resolve_timezone, self_declined,
    trimmed_non_empty, validated_timezone, CalendarError, CalendarResult, FreeBusyResult,
    MicrosoftCalendarProvider, MAX_FREEBUSY_PAGES,
};

/// The bounds of one local day as RFC 3339 in `time_zone`: midnight, or
/// the first existing hour of the day when DST skips midnight.
fn local_day_bound(date: chrono::NaiveDate, time_zone: &str) -> Option<String> {
    let zone = resolve_timezone(Some(validated_timezone(time_zone))).ok()?;
    for hour in 0..24_u32 {
        let naive = date.and_hms_opt(hour, 0, 0)?;
        if let Some(moment) = zone.from_local_datetime(&naive).earliest() {
            return Some(moment.to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
        }
    }
    None
}

/// Whether the event blocks time: not cancelled, shown busy (or tentative,
/// or out of office), and not declined by the account holder.
fn blocks_time(event: &super::MicrosoftEvent) -> bool {
    if event.is_cancelled == Some(true) || self_declined(event) {
        return false;
    }
    matches!(event.show_as.as_deref(), Some("busy" | "tentative" | "oof"))
}

impl MicrosoftCalendarProvider {
    /// The account's own busy times from its calendars' views, plus a
    /// drive-time buffer around located timed events when one is asked
    /// for. A calendar that cannot be read is reported unchecked with its
    /// error; only a reauthentication failure stops the whole check.
    pub(super) async fn fetch_freebusy_impl(
        &self,
        account_id: &str,
        calendar_ids: Option<&[String]>,
        time_min: &str,
        time_max: &str,
        time_zone: &str,
        drive_time_buffer_minutes: u32,
    ) -> CalendarResult<FreeBusyResult> {
        crate::availability::validate_drive_time_buffer(drive_time_buffer_minutes)
            .map_err(CalendarError::from)?;
        if let Some(ids) = calendar_ids {
            if ids.is_empty() {
                return Ok(FreeBusyResult {
                    busy: Vec::new(),
                    checked_calendar_count: 0,
                    unchecked_calendar_ids: Vec::new(),
                    errors: Vec::new(),
                });
            }
        }
        let (query_min, query_max) = if drive_time_buffer_minutes > 0 {
            crate::availability::buffered_range(time_min, time_max, drive_time_buffer_minutes)
                .map_err(CalendarError::from)?
        } else {
            (time_min.to_string(), time_max.to_string())
        };
        // `None` checks the primary calendar; the account address names it
        // in the unchecked list, as it did for Google's primary calendar.
        let targets: Vec<Option<String>> = match calendar_ids {
            None => vec![None],
            Some(ids) => ids
                .iter()
                .filter_map(|id| trimmed_non_empty(Some(id.as_str())))
                .map(Some)
                .collect(),
        };
        if calendar_ids.is_some() && targets.is_empty() {
            return Ok(FreeBusyResult {
                busy: Vec::new(),
                checked_calendar_count: 0,
                unchecked_calendar_ids: Vec::new(),
                errors: Vec::new(),
            });
        }
        let prefer = prefer_header(Some(time_zone), true);
        let mut result = FreeBusyResult {
            busy: Vec::new(),
            checked_calendar_count: 0,
            unchecked_calendar_ids: Vec::new(),
            errors: Vec::new(),
        };
        for target in &targets {
            let label = target.clone().unwrap_or_else(|| account_id.to_string());
            let url = match self.calendar_view_url(target.as_deref(), &query_min, &query_max) {
                Ok(url) => url,
                Err(error) => {
                    result.unchecked_calendar_ids.push(label.clone());
                    result.errors.push(format!("Calendar {label}: {error}"));
                    continue;
                }
            };
            let events = match self
                .paginate(url, Some(prefer.clone()), MAX_FREEBUSY_PAGES, None)
                .await
            {
                Ok(events) => events,
                Err(error) => {
                    if matches!(error, CalendarError::ReauthenticationRequired(_)) {
                        return Err(error);
                    }
                    result.unchecked_calendar_ids.push(label.clone());
                    result.errors.push(format!("Calendar {label}: {error}"));
                    continue;
                }
            };
            result.checked_calendar_count += 1;
            for event in &events {
                if !blocks_time(event) {
                    continue;
                }
                let Some(start_value) = event.start.as_ref() else {
                    continue;
                };
                let Some(end_value) = event.end.as_ref() else {
                    continue;
                };
                let all_day = event.is_all_day == Some(true);
                let (start, end) = if all_day {
                    let (Ok(start_date), Ok(end_date)) = (
                        graph_all_day_date(start_value),
                        graph_all_day_date(end_value),
                    ) else {
                        continue;
                    };
                    let (Some(start), Some(end)) = (
                        local_day_bound(start_date, time_zone),
                        local_day_bound(end_date, time_zone),
                    ) else {
                        continue;
                    };
                    (start, end)
                } else {
                    let (Ok(start), Ok(end)) = (
                        convert_graph_datetime(start_value),
                        convert_graph_datetime(end_value),
                    ) else {
                        continue;
                    };
                    (start, end)
                };
                let (Ok(start_at), Ok(end_at)) = (
                    chrono::DateTime::parse_from_rfc3339(&start),
                    chrono::DateTime::parse_from_rfc3339(&end),
                ) else {
                    continue;
                };
                if end_at <= start_at {
                    continue;
                }
                result.busy.push(BusyInterval {
                    start: start.clone(),
                    end: end.clone(),
                });
                let located = event
                    .location
                    .as_ref()
                    .and_then(|location| trimmed_non_empty(location.display_name.as_deref()))
                    .is_some();
                if drive_time_buffer_minutes > 0 && !all_day && located {
                    if let Ok((buffered_start, buffered_end)) =
                        crate::availability::buffered_range(&start, &end, drive_time_buffer_minutes)
                    {
                        result.busy.push(BusyInterval {
                            start: buffered_start,
                            end: buffered_end,
                        });
                    }
                }
            }
        }
        Ok(result)
    }
}
