//! Shared calendar operations for the Tauri commands and the MCP calendar
//! tools: credential and account resolution, event validation, create,
//! update, schedule fetch, availability search, and RSVP. Commands keep
//! their `State` extraction, registration, and notifications; MCP keeps
//! its approval policy. Both adapters call the functions here so account
//! resolution, writability, caching, and coverage cannot drift.

use std::collections::HashSet;

use crate::auth;
use crate::availability;
use crate::calendar;
use crate::db::Database;
use crate::models;
use crate::models::{
    BusyInterval, CalendarAccount, CalendarOption, CreateCalendarEventRequest, EventChangeScope,
    FindAvailabilityRequest, ScheduleEvent, ScheduleResult, UpdateCalendarEventRequest,
};
use crate::{AppError, AppResult};

pub(crate) fn resolve_calendar_credential(
    auth_config: &auth::AuthConfig,
    database: &Database,
    email: &str,
) -> Result<auth::OAuthCredential, String> {
    let client_id = database
        .calendar_account_oauth_client_id(email)
        .map_err(|error| error.to_string())?;
    auth_config.calendar_account_with_client(email, client_id.as_deref())
}

/// The calendar accounts this device can query. Replicated sync materializes
/// an account another device connected, and "Disconnect" on an enrolled
/// device keeps the row, so a row can exist without a credential here.
/// Reads that span every account skip those rows rather than letting one
/// account this device never authorized fail the rest; Settings lists them
/// with Reconnect.
pub(crate) fn connected_calendar_accounts(
    auth_config: &auth::AuthConfig,
    database: &Database,
) -> AppResult<Vec<CalendarAccount>> {
    Ok(usable_calendar_accounts(
        database.list_calendar_accounts()?,
        |email| {
            resolve_calendar_credential(auth_config, database, email)
                .is_ok_and(|credential| credential.available())
        },
    ))
}

fn usable_calendar_accounts(
    accounts: Vec<CalendarAccount>,
    has_credential: impl Fn(&str) -> bool,
) -> Vec<CalendarAccount> {
    accounts
        .into_iter()
        .filter(|account| account.status == "connected" && has_credential(&account.email))
        .collect()
}

/// Why one account's calendars could not be listed. The reauthentication
/// variant is kept apart so Settings can mark that one account for
/// reconnect without failing every other account.
#[derive(Debug)]
pub(crate) enum CalendarOptionsError {
    ReauthenticationRequired(String),
    Other(AppError),
}

impl CalendarOptionsError {
    pub(crate) fn needs_reconnect(&self) -> bool {
        matches!(self, Self::ReauthenticationRequired(_))
    }

    pub(crate) fn message(&self) -> String {
        match self {
            Self::ReauthenticationRequired(message) => message.clone(),
            Self::Other(error) => error.to_string(),
        }
    }
}

impl From<CalendarOptionsError> for AppError {
    fn from(error: CalendarOptionsError) -> Self {
        match error {
            CalendarOptionsError::ReauthenticationRequired(message) => Self::Message(message),
            CalendarOptionsError::Other(error) => error,
        }
    }
}

impl From<AppError> for CalendarOptionsError {
    fn from(error: AppError) -> Self {
        Self::Other(error)
    }
}

impl From<crate::db::DatabaseError> for CalendarOptionsError {
    fn from(error: crate::db::DatabaseError) -> Self {
        Self::Other(AppError::from(error))
    }
}

impl From<String> for CalendarOptionsError {
    fn from(message: String) -> Self {
        Self::Other(AppError::from(message))
    }
}

impl From<calendar::CalendarListError> for CalendarOptionsError {
    fn from(error: calendar::CalendarListError) -> Self {
        match error {
            calendar::CalendarListError::ReauthenticationRequired(message) => {
                Self::ReauthenticationRequired(message)
            }
            calendar::CalendarListError::Other(message) => Self::Other(AppError::from(message)),
        }
    }
}

pub(crate) async fn calendar_options_for_account(
    auth_config: &auth::AuthConfig,
    database: &Database,
    email: &str,
) -> AppResult<Vec<CalendarOption>> {
    detailed_calendar_options_for_account(auth_config, database, email)
        .await
        .map_err(AppError::from)
}

/// [`calendar_options_for_account`] with the failure kept typed. When Google
/// rejects the saved sign-in, the account is marked `needs_reauth` before
/// the error returns, so every caller sees the same state.
pub(crate) async fn detailed_calendar_options_for_account(
    auth_config: &auth::AuthConfig,
    database: &Database,
    email: &str,
) -> Result<Vec<CalendarOption>, CalendarOptionsError> {
    let credential = resolve_calendar_credential(auth_config, database, email)?;
    let mut options = match calendar::list_calendar_options(credential, email).await {
        Ok(options) => options,
        Err(error) if error.needs_reconnect() => {
            if let Err(mark_error) = database.mark_calendar_account_needs_reauth(email) {
                log::warn!(
                    target: "calendar_accounts",
                    "marking {email} needs_reauth failed: {mark_error}"
                );
            }
            return Err(CalendarOptionsError::ReauthenticationRequired(
                error.message().to_string(),
            ));
        }
        Err(error) => return Err(CalendarOptionsError::from(error)),
    };
    let selected = match database.calendar_selection(email)? {
        Some(selected) => selected,
        None => {
            let defaults = options
                .iter()
                .filter(|option| option.primary)
                .map(|option| option.id.clone())
                .collect::<Vec<_>>();
            database.set_calendar_selection(email, &defaults)?;
            defaults
        }
    };
    let availability = database.availability_calendar_selection(email)?;
    apply_calendar_selections(&mut options, &selected, availability.as_deref());
    Ok(options)
}

pub(crate) fn apply_calendar_selections(
    options: &mut [CalendarOption],
    visible: &[String],
    availability: Option<&[String]>,
) {
    for option in options {
        option.selected = visible.contains(&option.id);
        option.availability_selected = calendar::is_holiday_calendar(&option.id)
            || availability.map_or(option.primary, |ids| ids.contains(&option.id));
    }
}

fn availability_calendar_ids(database: &Database, email: &str) -> AppResult<Vec<String>> {
    // The account address identifies Google's primary calendar. Calendar-list
    // failure must not prevent its busy times from being checked.
    Ok(database
        .availability_calendar_selection(email)?
        .unwrap_or_else(|| vec![email.to_string()])
        .into_iter()
        .filter(|id| !calendar::is_holiday_calendar(id))
        .collect())
}

async fn optional_holiday_busy(
    auth_config: &auth::AuthConfig,
    database: &Database,
    email: &str,
    start: &str,
    end: &str,
    zone: &str,
) -> Vec<Result<Vec<BusyInterval>, String>> {
    let credential = match resolve_calendar_credential(auth_config, database, email) {
        Ok(credential) => credential,
        Err(error) => return vec![Err(error)],
    };
    let options = match calendar::list_calendar_options(credential.clone(), email).await {
        Ok(options) => options,
        Err(error) => return vec![Err(error.to_string())],
    };
    let mut results = Vec::new();
    for option in options
        .into_iter()
        .filter(|option| calendar::is_holiday_calendar(&option.id))
    {
        results.push(
            calendar::fetch_holiday_busy(credential.clone(), &option.id, start, end, zone).await,
        );
    }
    results
}

fn include_optional_holidays(
    coverage: &mut FreeBusyCoverage,
    results: Vec<Result<Vec<BusyInterval>, String>>,
) {
    // Optional holiday failures neither reduce primary-calendar verification
    // nor create user-facing errors; successful feeds still block their dates.
    coverage
        .busy
        .extend(results.into_iter().filter_map(Result::ok).flatten());
}

pub(crate) struct FreeBusyCoverage {
    pub(crate) busy: Vec<BusyInterval>,
    pub(crate) checked: usize,
    pub(crate) total: usize,
    /// Names of selected calendars, or accounts, whose busy times are missing.
    pub(crate) unchecked: Vec<String>,
    pub(crate) errors: Vec<String>,
}

/// Display names for calendars that could not be checked, falling back to
/// the calendar ID when the account's calendar list cannot be read.
async fn calendar_names(
    auth_config: &auth::AuthConfig,
    database: &Database,
    email: &str,
    ids: &[String],
) -> Vec<String> {
    if ids.is_empty() {
        return Vec::new();
    }
    let options = match resolve_calendar_credential(auth_config, database, email) {
        Ok(credential) => calendar::list_calendar_options(credential, email)
            .await
            .unwrap_or_default(),
        Err(_) => Vec::new(),
    };
    calendar_labels(&options, email, ids)
}

fn calendar_labels(options: &[CalendarOption], email: &str, ids: &[String]) -> Vec<String> {
    ids.iter()
        .map(|id| {
            format!(
                "{} ({email})",
                options
                    .iter()
                    .find(|option| &option.id == id)
                    .map_or(id.as_str(), |option| option.name.as_str())
            )
        })
        .collect()
}

pub(crate) async fn freebusy_coverage(
    auth_config: &auth::AuthConfig,
    database: &Database,
    time_min: &str,
    time_max: &str,
    time_zone: &str,
    drive_time_buffer_minutes: u32,
) -> AppResult<FreeBusyCoverage> {
    let mut coverage = FreeBusyCoverage {
        busy: Vec::new(),
        checked: 0,
        total: 0,
        unchecked: Vec::new(),
        errors: Vec::new(),
    };
    if !auth_config.has_calendar_oauth() {
        return Ok(coverage);
    }
    for account in connected_calendar_accounts(auth_config, database)? {
        let credential = match resolve_calendar_credential(auth_config, database, &account.email) {
            Ok(credential) => credential,
            Err(error) => {
                coverage.unchecked.push(account.email.clone());
                coverage.errors.push(format!("{}: {error}", account.email));
                continue;
            }
        };
        let calendar_ids = match availability_calendar_ids(database, &account.email) {
            Ok(ids) => ids,
            Err(error) => {
                coverage.unchecked.push(account.email.clone());
                coverage.errors.push(format!("{}: {error}", account.email));
                continue;
            }
        };
        coverage.total += calendar_ids.len();
        let (result, holidays) = tokio::join!(
            calendar::fetch_freebusy(
                credential,
                &calendar_ids,
                time_min,
                time_max,
                time_zone,
                drive_time_buffer_minutes
            ),
            optional_holiday_busy(
                auth_config,
                database,
                &account.email,
                time_min,
                time_max,
                time_zone
            ),
        );
        include_optional_holidays(&mut coverage, holidays);
        match result {
            Ok(result) => {
                coverage.checked += result.checked_calendar_count;
                coverage.busy.extend(result.busy);
                let names = calendar_names(
                    auth_config,
                    database,
                    &account.email,
                    &result.unchecked_calendar_ids,
                )
                .await;
                coverage
                    .errors
                    .extend(result.errors.into_iter().map(|mut error| {
                        for (id, name) in result.unchecked_calendar_ids.iter().zip(&names) {
                            if error.starts_with(&format!("Calendar {id}:"))
                                || error.starts_with(&format!("Calendar {id} was "))
                            {
                                error = error.replacen(id, name, 1);
                                break;
                            }
                        }
                        error
                    }));
                coverage.unchecked.extend(names);
            }
            Err(error) => {
                let names =
                    calendar_names(auth_config, database, &account.email, &calendar_ids).await;
                coverage
                    .errors
                    .extend(names.iter().map(|name| format!("{name}: {error}")));
                coverage.unchecked.extend(names);
            }
        }
    }
    // Preserve an explicit partial state when an account/calendar discovery
    // call failed before it could tell us how many calendars were selected.
    if !coverage.errors.is_empty() && coverage.checked >= coverage.total {
        coverage.total = coverage.checked + 1;
    }
    Ok(coverage)
}

/// Counted meetings per local day for the daily meeting limit, read only
/// when the limit is set. A calendar whose events cannot be read stays
/// checked: its events simply do not count, and an error line names it.
/// Account-level failures were already reported by `freebusy_coverage`, so
/// they only log here.
/// The range widened to the local midnights around it, so every day it
/// touches is counted whole. `None` when a time doesn't parse or a midnight
/// falls in a clock change, and the caller keeps the range as given.
fn whole_local_days(
    time_min: &str,
    time_max: &str,
    zone: chrono_tz::Tz,
) -> Option<(String, String)> {
    use chrono::TimeZone;
    let start = chrono::DateTime::parse_from_rfc3339(time_min)
        .ok()?
        .with_timezone(&zone);
    let end = chrono::DateTime::parse_from_rfc3339(time_max)
        .ok()?
        .with_timezone(&zone);
    let midnight = |date: chrono::NaiveDate| {
        zone.from_local_datetime(&date.and_time(chrono::NaiveTime::MIN))
            .earliest()
    };
    let last_day = if end.time() == chrono::NaiveTime::MIN {
        end.date_naive()
    } else {
        end.date_naive().succ_opt()?
    };
    Some((
        midnight(start.date_naive())?.to_rfc3339(),
        midnight(last_day)?.to_rfc3339(),
    ))
}

async fn daily_meeting_counts(
    auth_config: &auth::AuthConfig,
    database: &Database,
    time_min: &str,
    time_max: &str,
    time_zone: &str,
) -> (Vec<(chrono::NaiveDate, u32)>, Vec<String>) {
    let zone: chrono_tz::Tz = match time_zone.parse() {
        Ok(zone) => zone,
        Err(_) => {
            return (
                Vec::new(),
                vec![format!("Unknown IANA timezone: {time_zone}")],
            );
        }
    };
    if !auth_config.has_calendar_oauth() {
        return (Vec::new(), Vec::new());
    }
    // A search starting this afternoon still counts this morning's meetings.
    let (time_min, time_max) = whole_local_days(time_min, time_max, zone)
        .unwrap_or_else(|| (time_min.to_string(), time_max.to_string()));
    let (time_min, time_max) = (time_min.as_str(), time_max.as_str());
    let accounts = match connected_calendar_accounts(auth_config, database) {
        Ok(accounts) => accounts,
        Err(error) => {
            log::warn!(target: "availability", "daily meeting counts could not be read: {error}");
            return (Vec::new(), Vec::new());
        }
    };
    let mut events = Vec::new();
    let mut errors = Vec::new();
    for account in accounts {
        let credential = match resolve_calendar_credential(auth_config, database, &account.email) {
            Ok(credential) => credential,
            Err(error) => {
                log::warn!(target: "availability", "daily meeting count for {} could not be read: {error}", account.email);
                continue;
            }
        };
        let calendar_ids = match availability_calendar_ids(database, &account.email) {
            Ok(ids) => ids,
            Err(error) => {
                log::warn!(target: "availability", "daily meeting count for {} could not be read: {error}", account.email);
                continue;
            }
        };
        for calendar_id in &calendar_ids {
            match calendar::fetch_meeting_count_events(
                credential.clone(),
                calendar_id,
                time_min,
                time_max,
                time_zone,
            )
            .await
            {
                Ok(mut fetched) => events.append(&mut fetched),
                Err(error) => {
                    log::warn!(target: "availability", "daily meeting count for calendar {calendar_id} could not be read: {error}");
                    let names = calendar_names(
                        auth_config,
                        database,
                        &account.email,
                        std::slice::from_ref(calendar_id),
                    )
                    .await;
                    errors.push(format!(
                        "{}: {error}",
                        names.first().map_or(calendar_id.as_str(), String::as_str)
                    ));
                }
            }
        }
    }
    (calendar::count_meetings_per_day(&events, zone), errors)
}

pub(crate) fn validate_calendar_event_request(
    request: &CreateCalendarEventRequest,
) -> AppResult<()> {
    if request.location.len() > 4096 {
        return Err("Event location is too long".into());
    }
    validate_calendar_event_fields(
        &request.title,
        &request.description,
        &request.start,
        &request.end,
        request.all_day,
        &request.attendees,
    )
}

pub(crate) fn validate_calendar_event_update(
    request: &UpdateCalendarEventRequest,
) -> AppResult<()> {
    if request.location.len() > 4096 {
        return Err("Event location is too long".into());
    }
    validate_calendar_event_fields(
        &request.title,
        &request.description,
        &request.start,
        &request.end,
        request.all_day,
        &request.attendees,
    )
}

/// All-day events use `YYYY-MM-DD` dates with an exclusive end; timed events use RFC 3339.
pub(crate) fn validate_calendar_event_fields(
    title: &str,
    description: &str,
    start: &str,
    end: &str,
    all_day: bool,
    attendees: &[String],
) -> AppResult<()> {
    if title.trim().is_empty() || title.len() > 1024 {
        return Err("Enter an event title of at most 1024 characters".into());
    }
    if description.len() > 32_768 {
        return Err("Event description is too long".into());
    }
    let ordered = if all_day {
        let start = chrono::NaiveDate::parse_from_str(start, "%Y-%m-%d")
            .map_err(|_| "Enter a valid event start date".to_string())?;
        let end = chrono::NaiveDate::parse_from_str(end, "%Y-%m-%d")
            .map_err(|_| "Enter a valid event end date".to_string())?;
        end > start
    } else {
        let start = chrono::DateTime::parse_from_rfc3339(start)
            .map_err(|_| "Enter a valid event start time".to_string())?;
        let end = chrono::DateTime::parse_from_rfc3339(end)
            .map_err(|_| "Enter a valid event end time".to_string())?;
        end > start
    };
    if !ordered {
        return Err("Event end must be after its start".into());
    }
    if attendees.len() > 100
        || attendees.iter().any(|email| {
            email.len() > 254
                || email.contains(char::is_whitespace)
                || !email
                    .split_once('@')
                    .is_some_and(|(local, domain)| !local.is_empty() && domain.contains('.'))
        })
    {
        return Err("Enter up to 100 valid attendee email addresses".into());
    }
    Ok(())
}

/// Shared create: the Tauri command and the MCP calendar tools call this
/// same function, so account resolution, writability, and caching cannot
/// drift between the UI and the assistant paths.
pub(crate) async fn create_calendar_event_with(
    auth_config: &auth::AuthConfig,
    database: &Database,
    recording: Option<&crate::recording::runtime::RecordingRuntime>,
    request: CreateCalendarEventRequest,
) -> AppResult<ScheduleEvent> {
    validate_calendar_event_request(&request)?;
    let account = database
        .list_calendar_accounts()?
        .into_iter()
        .find(|account| account.email == request.account_id && account.status == "connected")
        .ok_or_else(|| "Connect this calendar account in Settings first".to_string())?;
    let credential = resolve_calendar_credential(auth_config, database, &account.email)?;
    let options = calendar::list_calendar_options(credential.clone(), &account.email).await?;
    if !options
        .iter()
        .any(|option| option.id == request.calendar_id && option.writable)
    {
        return Err("Choose a calendar where you can create events".into());
    }
    let event = calendar::create_event(credential, &request).await?;
    // An event from a conversation books it: its other offered times are
    // released. The event already exists, so a hold problem never fails it.
    if let Some(message_id) = request.source_message_id.as_deref() {
        // Only a timed event can overlap another conversation's held time.
        let timed = !event.all_day
            && chrono::DateTime::parse_from_rfc3339(&event.start).is_ok()
            && chrono::DateTime::parse_from_rfc3339(&event.end).is_ok();
        let booked = timed.then(|| crate::db::offered_holds::HoldConflict {
            title: event.title.clone(),
            start: event.start.clone(),
            end: event.end.clone(),
        });
        if let Err(error) = database.release_offered_holds_for_message(message_id, booked.as_ref())
        {
            log::warn!(target: "offered_holds", "booking did not release offered times: {error}");
        }
    }
    database.cache_note_events(&event.account_id, &[], "", "", std::slice::from_ref(&event))?;
    if let Some(recording) = recording {
        recording.invalidate_calendar_offers();
    }
    Ok(event)
}

/// Finds the connected account for an edit and confirms it can still write to
/// the event's calendar; `calendar::*_event` then confirms it organizes the event.
/// Shared by the Tauri commands and the MCP calendar tools.
pub(crate) async fn writable_calendar_account(
    auth_config: &auth::AuthConfig,
    database: &Database,
    account_id: &str,
    calendar_id: &str,
) -> AppResult<String> {
    let account = database
        .list_calendar_accounts()?
        .into_iter()
        .find(|account| account.email == account_id && account.status == "connected")
        .ok_or_else(|| "Connect this calendar account in Settings first".to_string())?;
    let credential = resolve_calendar_credential(auth_config, database, &account.email)?;
    let options = calendar::list_calendar_options(credential, &account.email).await?;
    if !options
        .iter()
        .any(|option| option.id == calendar_id && option.writable)
    {
        return Err("You can only change events on calendars you can edit".into());
    }
    Ok(account.email)
}

/// Shared update: the Tauri command and the MCP calendar tools call this
/// same function, so the writable check and caching cannot drift.
pub(crate) async fn update_calendar_event_with(
    auth_config: &auth::AuthConfig,
    database: &Database,
    recording: Option<&crate::recording::runtime::RecordingRuntime>,
    request: UpdateCalendarEventRequest,
) -> AppResult<ScheduleEvent> {
    validate_calendar_event_update(&request)?;
    let email = writable_calendar_account(
        auth_config,
        database,
        &request.account_id,
        &request.calendar_id,
    )
    .await?;
    let credential = resolve_calendar_credential(auth_config, database, &email)?;
    let event = calendar::update_event(credential, &request).await?;
    if request.scope == EventChangeScope::Series {
        // The returned master is not an occurrence another device lists, so
        // drop the series' cached occurrences and let the next fetch refill
        // them with the edited series.
        database.forget_note_events_for_series(&event.account_id, &event.calendar_id, &event.id)?;
    } else {
        database.cache_note_events(&event.account_id, &[], "", "", std::slice::from_ref(&event))?;
    }
    if let Some(recording) = recording {
        recording.invalidate_calendar_offers();
    }
    Ok(event)
}

/// Shared schedule fetch: the Tauri command and the MCP `list_events`
/// tool call this same function, so caching and account selection cannot
/// drift. `recording` is `None` only in tests that run without an app.
pub(crate) async fn fetch_and_cache_schedule(
    auth_config: &auth::AuthConfig,
    database: &Database,
    recording: Option<&crate::recording::runtime::RecordingRuntime>,
    time_min: &str,
    time_max: &str,
    time_zone: &str,
) -> AppResult<ScheduleResult> {
    let accounts = connected_calendar_accounts(auth_config, database)?;
    if accounts.is_empty() {
        return Err("Connect a Google Calendar account in Settings first.".into());
    }
    let mut merged = Vec::new();
    let mut errors = Vec::new();
    for account in accounts {
        let credential = match resolve_calendar_credential(auth_config, database, &account.email) {
            Ok(credential) => credential,
            Err(error) => {
                errors.push(format!("{}: {error}", account.email));
                continue;
            }
        };
        let calendar_ids = match database.calendar_selection(&account.email)? {
            Some(selected) => selected,
            None => match calendar_options_for_account(auth_config, database, &account.email).await
            {
                Ok(options) => options
                    .into_iter()
                    .filter(|option| option.selected)
                    .map(|option| option.id)
                    .collect(),
                Err(error) => {
                    errors.push(format!("{}: {error}", account.email));
                    continue;
                }
            },
        };
        if calendar_ids.is_empty() {
            continue;
        }
        match calendar::fetch_schedule(
            credential,
            &account.email,
            &calendar_ids,
            time_min,
            time_max,
            time_zone,
        )
        .await
        {
            Ok(mut events) => {
                database.cache_note_events(
                    &account.email,
                    &calendar_ids,
                    time_min,
                    time_max,
                    &events,
                )?;
                if let Some(recording) = recording {
                    recording.invalidate_calendar_offers();
                }
                merged.append(&mut events);
            }
            Err(error) => errors.push(format!("{}: {error}", account.email)),
        }
    }
    merged.sort_by(|left, right| left.start.cmp(&right.start));
    Ok(ScheduleResult {
        events: merged,
        errors,
    })
}

/// Shared RSVP: the Tauri command and the MCP `respond_to_event` tool call
/// this same function.
pub(crate) async fn update_calendar_response_with(
    auth_config: &auth::AuthConfig,
    database: &Database,
    account_id: &str,
    calendar_id: &str,
    event_id: &str,
    response_status: &str,
) -> AppResult<models::ScheduleEvent> {
    if !database
        .list_calendar_accounts()?
        .iter()
        .any(|account| account.email == account_id)
    {
        return Err("Calendar account is not connected".into());
    }
    let credential = resolve_calendar_credential(auth_config, database, account_id)?;
    calendar::update_response(
        credential,
        account_id,
        calendar_id,
        event_id,
        response_status,
    )
    .await
    .map_err(AppError::from)
}

/// Reuse the attendee validation and bounds before any network request.
fn coworker_emails(request: &FindAvailabilityRequest) -> AppResult<Vec<String>> {
    let Some(coworkers) = &request.coworkers else {
        return Ok(Vec::new());
    };
    validate_calendar_event_fields(
        "Availability",
        "",
        &request.range_start,
        &request.range_end,
        false,
        &coworkers.emails,
    )?;
    validate_calendar_event_fields(
        "Availability",
        "",
        &request.range_start,
        &request.range_end,
        false,
        &[coworkers.account_id.clone()],
    )?;
    let mut seen = HashSet::new();
    Ok(coworkers
        .emails
        .iter()
        .map(|email| email.to_ascii_lowercase())
        .filter(|email| {
            !email.eq_ignore_ascii_case(&coworkers.account_id) && seen.insert(email.clone())
        })
        .collect())
}

fn include_coworker_coverage(
    coverage: &mut FreeBusyCoverage,
    guests: Vec<models::AttendeeAvailability>,
) {
    if !guests.is_empty() && coverage.total == 0 {
        coverage.total = 1;
        coverage.unchecked.push("Your calendars".into());
    }
    for guest in guests {
        coverage.total += 1;
        if guest.checked {
            coverage.checked += 1;
            coverage.busy.extend(guest.busy);
        } else {
            coverage.unchecked.push(guest.email);
        }
    }
}

async fn coworker_coverage(
    auth_config: &auth::AuthConfig,
    database: &Database,
    request: &FindAvailabilityRequest,
    emails: &[String],
) -> AppResult<Vec<models::AttendeeAvailability>> {
    if emails.is_empty() {
        return Ok(Vec::new());
    }
    if let Some(coworkers) = &request.coworkers {
        // Never query through a different connected account: permissions belong
        // to the sending account, independently of the user's own calendars.
        if let Some(account) = connected_calendar_accounts(auth_config, database)?
            .into_iter()
            .find(|account| account.email.eq_ignore_ascii_case(&coworkers.account_id))
        {
            if let Ok(credential) =
                resolve_calendar_credential(auth_config, database, &account.email)
            {
                return Ok(calendar::fetch_guest_availability(
                    credential,
                    emails,
                    &request.range_start,
                    &request.range_end,
                    &request.preferences.time_zone,
                )
                .await);
            }
        }
    }
    Ok(emails
        .iter()
        .map(|email| models::AttendeeAvailability {
            email: email.clone(),
            busy: Vec::new(),
            checked: false,
        })
        .collect())
}

/// Shared availability search: the Tauri command and the MCP
/// `find_availability` tool call this same function, so preference
/// validation, coverage, and candidate ranking cannot drift.
pub(crate) async fn find_availability_with(
    auth_config: &auth::AuthConfig,
    database: &Database,
    request: FindAvailabilityRequest,
) -> AppResult<models::AvailabilityResult> {
    availability::validate_preferences(&request.preferences)?;
    availability::validate_search_limits(&request.dates, &request.excluded_times)?;
    availability::buffered_range(
        &request.range_start,
        &request.range_end,
        request.preferences.drive_time_buffer_minutes,
    )?;
    let emails = coworker_emails(&request)?;
    let mut coverage = freebusy_coverage(
        auth_config,
        database,
        &request.range_start,
        &request.range_end,
        &request.preferences.time_zone,
        request.preferences.drive_time_buffer_minutes,
    )
    .await?;
    include_coworker_coverage(
        &mut coverage,
        coworker_coverage(auth_config, database, &request, &emails).await?,
    );
    let FreeBusyCoverage {
        busy,
        checked,
        total,
        unchecked,
        mut errors,
    } = coverage;
    // The daily meeting limit reads events only when it is set; a calendar
    // that cannot be read stays checked without counting toward the limit.
    let meeting_counts = if request.preferences.max_meetings_per_day > 0 {
        let (counts, count_errors) = daily_meeting_counts(
            auth_config,
            database,
            &request.range_start,
            &request.range_end,
            &request.preferences.time_zone,
        )
        .await;
        errors.extend(count_errors);
        counts
    } else {
        Vec::new()
    };
    // A flexible offer commits the whole interval, so its search needs to
    // know which parts have already been offered. Exact slots can still be
    // shown with their existing best-effort hold labels.
    let holds = database.held_slots(request.thread_id.as_deref());
    let holds = if request.flexible_windows {
        holds?
    } else {
        holds.unwrap_or_else(|error| {
            log::warn!(target: "offered_holds", "offered-time holds could not be read: {error}");
            Vec::new()
        })
    };
    let candidates = availability::find_candidates_for(
        &request.range_start,
        &request.range_end,
        &request.preferences,
        &busy,
        checked,
        total,
        &availability::CandidateSearch {
            max_per_day: request.max_per_day,
            in_person: request.in_person,
            flexible_windows: request.flexible_windows,
            holds: &holds,
            shown_end: request.shown_range_end.as_deref(),
            dates: &request.dates,
            excluded_times: &request.excluded_times,
            meeting_day_counts: &meeting_counts,
        },
    )?;
    Ok(models::AvailabilityResult {
        candidates,
        checked_calendar_count: checked,
        total_calendar_count: total,
        unchecked_calendars: unchecked,
        errors,
    })
}

#[cfg(test)]
mod calendar_tests {
    use super::*;
    use crate::models::CheckProposedTimeRequest;

    fn request() -> CreateCalendarEventRequest {
        CreateCalendarEventRequest {
            account_id: "work@example.com".into(),
            calendar_id: "primary".into(),
            title: "Planning".into(),
            start: "2026-09-22T09:00:00Z".into(),
            end: "2026-09-22T10:00:00Z".into(),
            all_day: false,
            location: String::new(),
            description: "Agenda".into(),
            attendees: vec!["guest@example.com".into()],
            source_message_id: None,
            source_task_id: None,
            source_plan_key: None,
            source_sender: None,
        }
    }

    #[test]
    fn validates_event_times_and_invitees_before_the_network_request() {
        assert!(validate_calendar_event_request(&request()).is_ok());
        let mut invalid = request();
        invalid.end = invalid.start.clone();
        assert!(validate_calendar_event_request(&invalid).is_err());
        invalid = request();
        invalid.attendees = vec!["not-an-email".into()];
        assert!(validate_calendar_event_request(&invalid).is_err());
        invalid = request();
        invalid.title = " ".into();
        assert!(validate_calendar_event_request(&invalid).is_err());
    }

    #[test]
    fn validates_all_day_events_and_locations_on_create() {
        let mut all_day = request();
        all_day.all_day = true;
        all_day.start = "2026-11-07".into();
        all_day.end = "2026-11-08".into();
        assert!(validate_calendar_event_request(&all_day).is_ok());
        // An all-day event must not carry timed values, and needs an exclusive end.
        let mut invalid = all_day.clone();
        invalid.start = "2026-11-07T09:00:00Z".into();
        assert!(validate_calendar_event_request(&invalid).is_err());
        invalid = all_day.clone();
        invalid.end = invalid.start.clone();
        assert!(validate_calendar_event_request(&invalid).is_err());
        let mut located = request();
        located.location = "x".repeat(4096);
        assert!(validate_calendar_event_request(&located).is_ok());
        located.location = "x".repeat(4097);
        assert!(validate_calendar_event_request(&located).is_err());
    }

    #[test]
    fn create_requests_from_earlier_clients_default_to_timed_without_location() {
        let request: CreateCalendarEventRequest = serde_json::from_value(serde_json::json!({
            "accountId": "work@example.com", "calendarId": "primary", "title": "Planning",
            "start": "2026-09-22T09:00:00Z", "end": "2026-09-22T10:00:00Z",
            "description": "", "attendees": [],
        }))
        .unwrap();
        assert!(!request.all_day);
        assert!(request.location.is_empty());
        assert!(request.source_message_id.is_none());
        assert!(validate_calendar_event_request(&request).is_ok());
    }

    #[test]
    fn create_requests_carry_the_email_they_came_from() {
        let request: CreateCalendarEventRequest = serde_json::from_value(serde_json::json!({
            "accountId": "work@example.com", "calendarId": "primary", "title": "Planning",
            "start": "2026-09-22T09:00:00Z", "end": "2026-09-22T10:00:00Z",
            "description": "", "attendees": [], "sourceMessageId": "message-1",
        }))
        .unwrap();
        assert_eq!(request.source_message_id.as_deref(), Some("message-1"));
        assert!(validate_calendar_event_request(&request).is_ok());
    }

    fn update(all_day: bool) -> UpdateCalendarEventRequest {
        UpdateCalendarEventRequest {
            account_id: "work@example.com".into(),
            calendar_id: "primary".into(),
            event_id: "primary:owned".into(),
            title: "Planning".into(),
            start: if all_day {
                "2026-09-22".into()
            } else {
                "2026-09-22T09:00:00Z".into()
            },
            end: if all_day {
                "2026-09-23".into()
            } else {
                "2026-09-22T10:00:00Z".into()
            },
            all_day,
            location: "Room 4B".into(),
            description: "Agenda".into(),
            attendees: vec!["guest@example.com".into()],
            scope: Default::default(),
        }
    }

    #[test]
    fn validates_event_updates_for_timed_and_all_day_events() {
        assert!(validate_calendar_event_update(&update(false)).is_ok());
        assert!(validate_calendar_event_update(&update(true)).is_ok());
        let mut invalid = update(true);
        invalid.end = invalid.start.clone();
        assert!(validate_calendar_event_update(&invalid).is_err());
        // An all-day update must not carry timed values, and the reverse.
        invalid = update(true);
        invalid.start = "2026-09-22T09:00:00Z".into();
        assert!(validate_calendar_event_update(&invalid).is_err());
        invalid = update(false);
        invalid.start = "2026-09-22".into();
        assert!(validate_calendar_event_update(&invalid).is_err());
        invalid = update(false);
        invalid.location = "x".repeat(4097);
        assert!(validate_calendar_event_update(&invalid).is_err());
        invalid = update(false);
        invalid.location = "x".repeat(4096);
        assert!(validate_calendar_event_update(&invalid).is_ok());
        invalid = update(false);
        invalid.attendees = vec!["not-an-email".into()];
        assert!(validate_calendar_event_update(&invalid).is_err());
    }

    #[test]
    fn daily_meeting_counts_read_whole_local_days() {
        let zone: chrono_tz::Tz = "America/New_York".parse().unwrap();
        // 2:30 PM Monday to 9:00 AM Wednesday, New York (UTC-4).
        assert_eq!(
            super::whole_local_days("2099-09-21T18:30:00Z", "2099-09-23T13:00:00Z", zone),
            Some((
                "2099-09-21T00:00:00-04:00".to_string(),
                "2099-09-24T00:00:00-04:00".to_string()
            ))
        );
        // A range already ending at local midnight isn't stretched a day.
        assert_eq!(
            super::whole_local_days("2099-09-21T04:00:00Z", "2099-09-22T04:00:00Z", zone)
                .map(|(_, end)| end),
            Some("2099-09-22T00:00:00-04:00".to_string())
        );
        assert_eq!(
            super::whole_local_days("soon", "2099-09-22T04:00:00Z", zone),
            None
        );
    }

    fn options() -> Vec<CalendarOption> {
        [
            ("me@example.com", "Personal", true),
            ("public-feed", "Holidays in United States", false),
            ("team", "Team", false),
        ]
        .into_iter()
        .map(|(id, name, primary)| CalendarOption {
            id: id.into(),
            name: name.into(),
            account_id: "me@example.com".into(),
            primary,
            selected: false,
            availability_selected: false,
            writable: primary,
        })
        .collect()
    }

    #[test]
    fn availability_defaults_to_primary_independently_of_visible_calendars() {
        let mut options = options();
        apply_calendar_selections(&mut options, &["public-feed".into(), "team".into()], None);
        assert!(!options[0].selected);
        assert!(options[0].availability_selected);
        assert!(options[1].selected && !options[1].availability_selected);
        assert!(options[2].selected && !options[2].availability_selected);
        apply_calendar_selections(
            &mut options,
            &["me@example.com".into()],
            Some(&["team".into()]),
        );
        assert!(options[0].selected && !options[0].availability_selected);
        assert!(!options[2].selected && options[2].availability_selected);
        apply_calendar_selections(&mut options, &[], Some(&[]));
        assert!(options.iter().all(|option| !option.availability_selected));
    }

    #[test]
    fn holiday_subscriptions_are_automatic_and_never_sent_to_freebusy() {
        let database = Database::open_memory();
        database.adopt_calendar_account("me@example.com").unwrap();
        assert_eq!(
            availability_calendar_ids(&database, "me@example.com").unwrap(),
            vec!["me@example.com"]
        );
        let holiday = "en.usa#holiday@group.v.calendar.google.com".to_string();
        database
            .set_availability_calendar_selection(
                "me@example.com",
                &[holiday.clone(), "team".into()],
            )
            .unwrap();
        assert_eq!(
            availability_calendar_ids(&database, "me@example.com").unwrap(),
            vec!["team"]
        );
        let mut options = options();
        options[1].id = holiday;
        apply_calendar_selections(&mut options, &[], Some(&[]));
        assert!(options[1].availability_selected && !options[1].selected);
    }

    #[test]
    fn missing_or_failed_holiday_calendars_do_not_create_warnings_or_hide_other_failures() {
        let mut coverage = FreeBusyCoverage {
            busy: Vec::new(),
            checked: 1,
            total: 2,
            unchecked: vec!["Team (me@example.com)".into()],
            errors: vec!["Team: notFound".into()],
        };
        include_optional_holidays(
            &mut coverage,
            vec![
                Err("notFound".into()),
                Err("network unavailable".into()),
                Ok(vec![BusyInterval {
                    start: "2099-09-21T00:00:00Z".into(),
                    end: "2099-09-22T00:00:00Z".into(),
                }]),
            ],
        );
        assert_eq!((coverage.checked, coverage.total), (1, 2));
        assert_eq!(coverage.unchecked, vec!["Team (me@example.com)"]);
        assert_eq!(coverage.errors, vec!["Team: notFound"]);
        assert_eq!(coverage.busy.len(), 1);
        include_optional_holidays(&mut coverage, vec![]);
        assert_eq!(coverage.busy.len(), 1);
    }

    #[test]
    fn failed_calendar_labels_distinguish_accounts_and_fall_back_to_ids() {
        let options = options();
        assert_eq!(
            calendar_labels(&options, "me@example.com", &["public-feed".into()]),
            vec!["Holidays in United States (me@example.com)"]
        );
        assert_eq!(
            calendar_labels(&options, "other@example.com", &["public-feed".into()]),
            vec!["Holidays in United States (other@example.com)"]
        );
        assert_eq!(
            calendar_labels(&[], "me@example.com", &["unknown".into()]),
            vec!["unknown (me@example.com)"]
        );
    }

    fn find_request() -> FindAvailabilityRequest {
        serde_json::from_value(serde_json::json!({
            "rangeStart": "2099-09-21T09:00:00Z", "rangeEnd": "2099-09-21T12:00:00Z",
            "preferences": { "timeZone": "UTC", "workingWindows": [{"weekday":1,"start":"09:00","end":"12:00"}],
                "defaultDurationMinutes":30,"slotIncrementMinutes":30 },
        })).unwrap()
    }

    #[test]
    fn in_person_defaults_to_false_in_availability_requests() {
        assert!(!find_request().in_person);
        let check: CheckProposedTimeRequest = serde_json::from_value(serde_json::json!({
            "start": "2099-09-21T09:00:00Z", "end": "2099-09-21T09:30:00Z", "timeZone": "UTC",
        }))
        .unwrap();
        assert!(!check.in_person);
        let check: CheckProposedTimeRequest = serde_json::from_value(serde_json::json!({
            "start": "2099-09-21T09:00:00Z", "end": "2099-09-21T09:30:00Z", "timeZone": "UTC", "inPerson": true,
        }))
        .unwrap();
        assert!(check.in_person);
    }

    #[test]
    fn availability_requests_default_to_no_dates_or_excluded_times() {
        let request = find_request();
        assert!(request.dates.is_empty());
        assert!(request.excluded_times.is_empty());
        let request: FindAvailabilityRequest = serde_json::from_value(serde_json::json!({
            "rangeStart": "2099-09-21T09:00:00Z", "rangeEnd": "2099-09-21T12:00:00Z",
            "preferences": { "timeZone": "UTC", "workingWindows": [{"weekday":1,"start":"09:00","end":"12:00"}],
                "defaultDurationMinutes":30,"slotIncrementMinutes":30 },
            "dates": ["2099-09-21"],
            "excludedTimes": [{"start": "2099-09-21T10:00:00Z", "end": "2099-09-21T11:00:00Z"}],
        }))
        .unwrap();
        assert_eq!(request.dates, ["2099-09-21"]);
        assert_eq!(request.excluded_times.len(), 1);
        assert!(
            availability::validate_search_limits(&request.dates, &request.excluded_times).is_ok()
        );
    }

    #[test]
    fn coworker_requests_default_to_none_and_validate_before_querying() {
        let mut value = find_request();
        assert!(coworker_emails(&value).unwrap().is_empty());
        value.coworkers = Some(models::CoworkerCalendars {
            account_id: "me@example.com".into(),
            emails: vec![
                "ME@example.com".into(),
                "A@example.com".into(),
                "a@example.com".into(),
            ],
        });
        assert_eq!(coworker_emails(&value).unwrap(), vec!["a@example.com"]);
        for count in [99, 100, 101] {
            value.coworkers.as_mut().unwrap().emails = vec!["guest@example.com".into(); count];
            assert_eq!(coworker_emails(&value).is_ok(), count <= 100);
        }
        value.coworkers.as_mut().unwrap().emails = vec!["invalid".into()];
        assert!(coworker_emails(&value).is_err());
        value.coworkers.as_mut().unwrap().emails = vec!["guest@example.com".into()];
        value.coworkers.as_mut().unwrap().account_id = "invalid".into();
        assert!(coworker_emails(&value).is_err());
    }

    #[test]
    fn checking_a_coworker_does_not_verify_unchecked_own_calendars() {
        let mut coverage = FreeBusyCoverage {
            busy: Vec::new(),
            checked: 0,
            total: 0,
            unchecked: Vec::new(),
            errors: Vec::new(),
        };
        include_coworker_coverage(
            &mut coverage,
            vec![models::AttendeeAvailability {
                email: "alex@example.com".into(),
                checked: true,
                busy: Vec::new(),
            }],
        );
        assert_eq!((coverage.checked, coverage.total), (1, 2));
        assert_eq!(coverage.unchecked, vec!["Your calendars"]);
    }

    #[test]
    fn coworker_busy_times_block_suggestions_and_unknown_calendars_stay_partial() {
        let request = find_request();
        let mut coverage = FreeBusyCoverage {
            busy: vec![BusyInterval {
                start: "2099-09-21T09:00:00Z".into(),
                end: "2099-09-21T09:30:00Z".into(),
            }],
            checked: 1,
            total: 1,
            unchecked: Vec::new(),
            errors: Vec::new(),
        };
        include_coworker_coverage(
            &mut coverage,
            vec![
                models::AttendeeAvailability {
                    email: "alex@example.com".into(),
                    checked: true,
                    busy: vec![BusyInterval {
                        start: "2099-09-21T09:30:00Z".into(),
                        end: "2099-09-21T11:00:00Z".into(),
                    }],
                },
                models::AttendeeAvailability {
                    email: "sam@example.com".into(),
                    checked: false,
                    busy: Vec::new(),
                },
            ],
        );
        assert_eq!((coverage.checked, coverage.total), (2, 3));
        assert_eq!(coverage.unchecked, vec!["sam@example.com"]);
        let candidates = availability::find_candidates(
            &request.range_start,
            &request.range_end,
            &request.preferences,
            &coverage.busy,
            coverage.checked,
            coverage.total,
            None,
        )
        .unwrap();
        assert_eq!(candidates.len(), 2);
        assert!(candidates
            .iter()
            .all(|slot| slot.status == "partiallyChecked"
                && slot.start.as_str() >= "2099-09-21T11:00:00"));
        include_coworker_coverage(
            &mut coverage,
            vec![models::AttendeeAvailability {
                email: "empty@example.com".into(),
                checked: true,
                busy: Vec::new(),
            }],
        );
        assert_eq!((coverage.checked, coverage.total), (3, 4));
    }

    fn account(email: &str, status: &str) -> CalendarAccount {
        CalendarAccount {
            email: email.into(),
            connected_at: "2026-10-19T00:00:00Z".into(),
            status: status.into(),
            sort_order: 0,
            provider: "google".into(),
            oauth_client_id: None,
            oauth_client_name: None,
            oauth_client_missing: false,
        }
    }

    #[test]
    fn multi_account_reads_skip_accounts_without_a_credential_on_this_device() {
        let accounts = vec![
            account("work@example.com", "connected"),
            // Materialized from another device; never authorized here.
            account("synced@example.com", "needs_reauth"),
            // Marked connected, but its keychain entry is missing.
            account("lost@example.com", "connected"),
            account("home@example.com", "connected"),
        ];
        let usable = usable_calendar_accounts(accounts, |email| {
            email != "lost@example.com" && email != "synced@example.com"
        });
        let emails = usable
            .iter()
            .map(|account| account.email.as_str())
            .collect::<Vec<_>>();
        assert_eq!(emails, ["work@example.com", "home@example.com"]);
    }

    #[test]
    fn locally_disconnected_account_is_skipped_even_if_a_credential_lingers() {
        let usable =
            usable_calendar_accounts(vec![account("left@example.com", "needs_reauth")], |_| true);
        assert!(usable.is_empty());
    }
}
