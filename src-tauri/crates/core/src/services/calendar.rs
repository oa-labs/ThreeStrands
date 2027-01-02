//! Shared calendar operations for the Tauri commands and the MCP calendar
//! tools: credential and account resolution, event validation, create,
//! update, schedule fetch, availability search, and RSVP. Commands keep
//! their `State` extraction, registration, and notifications; MCP keeps
//! its approval policy. Both adapters call the functions here so account
//! resolution, writability, caching, and coverage cannot drift.

use std::collections::HashSet;
use std::sync::Arc;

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

pub fn resolve_calendar_credential(
    auth_config: &auth::AuthConfig,
    database: &Database,
    email: &str,
) -> Result<auth::OAuthCredential, String> {
    // A missing row reads as the stored Google default with no client
    // binding, as accounts recorded before providers were distinguished
    // do; the provider then picks the credential flow, never a fallback
    // to the other service.
    let account = database
        .get_calendar_account(email)
        .map_err(|error| error.to_string())?;
    let (provider, client_id) = match account {
        Some(account) => (account.provider, account.oauth_client_id),
        None => (
            models::CalendarProviderKind::Google.as_str().to_string(),
            None,
        ),
    };
    match models::CalendarProviderKind::parse(&provider) {
        Some(models::CalendarProviderKind::Google) => {
            auth_config.calendar_account_with_client(email, client_id.as_deref())
        }
        Some(models::CalendarProviderKind::Microsoft) => {
            auth_config.microsoft_calendar_account_with_client(email, client_id.as_deref())
        }
        None => Err(format!("Unknown calendar provider '{provider}'")),
    }
}

/// The calendar provider for one connected account: its stored provider
/// kind plus its credential. Accounts recorded before providers were
/// distinguished have no kind other than the stored default (`google`).
pub fn resolve_calendar_provider(
    auth_config: &auth::AuthConfig,
    database: &Database,
    email: &str,
) -> calendar::CalendarResult<Arc<dyn calendar::CalendarProvider>> {
    let provider = database
        .get_calendar_account(email)
        .map_err(|error| error.to_string())?
        .map(|account| account.provider)
        .unwrap_or_else(|| "google".to_string());
    let kind = models::CalendarProviderKind::parse(&provider).ok_or_else(|| {
        calendar::CalendarError::Other(format!("Unknown calendar provider '{provider}'"))
    })?;
    match kind {
        models::CalendarProviderKind::Google | models::CalendarProviderKind::Microsoft => {
            let credential = resolve_calendar_credential(auth_config, database, email)?;
            calendar::provider_for(kind, calendar::CalendarAuth::OAuth(credential))
        }
    }
}

/// The calendar accounts this device can query. Replicated sync materializes
/// an account another device connected, and "Disconnect" on an enrolled
/// device keeps the row, so a row can exist without a credential here.
/// Reads that span every account skip those rows rather than letting one
/// account this device never authorized fail the rest; Settings lists them
/// with Reconnect.
pub fn connected_calendar_accounts(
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

/// [`resolve_calendar_provider`] on a blocking thread, for async callers.
async fn resolve_provider_task(
    auth_config: &auth::AuthConfig,
    database: &Arc<Database>,
    email: &str,
) -> calendar::CalendarResult<Arc<dyn calendar::CalendarProvider>> {
    let auth_config = auth_config.clone();
    let database = database.clone();
    let email = email.to_string();
    // The task's own failure flattens to `AppError` inside
    // `run_database_task`, so the typed result rides inside an `Ok` to
    // keep its variant (reauthentication, unsupported) intact.
    let result = crate::run_database_task(
        move || -> Result<calendar::CalendarResult<Arc<dyn calendar::CalendarProvider>>, String> {
            Ok(resolve_calendar_provider(&auth_config, &database, &email))
        },
    )
    .await;
    match result {
        Ok(provider) => provider,
        Err(error) => Err(calendar::CalendarError::Other(error.to_string())),
    }
}

/// [`connected_calendar_accounts`] on a blocking thread, for async callers.
async fn connected_accounts_task(
    auth_config: &auth::AuthConfig,
    database: &Arc<Database>,
) -> AppResult<Vec<CalendarAccount>> {
    let auth_config = auth_config.clone();
    let database = database.clone();
    crate::run_database_task(move || connected_calendar_accounts(&auth_config, &database)).await
}

/// The connected calendar account for `email`, read on a blocking thread.
async fn connected_account_task(
    database: &Arc<Database>,
    email: &str,
) -> AppResult<Option<CalendarAccount>> {
    let database = database.clone();
    let email = email.to_string();
    crate::run_database_task(move || {
        Ok::<_, crate::db::DatabaseError>(
            database
                .list_calendar_accounts()?
                .into_iter()
                .find(|account| account.email == email && account.status == "connected"),
        )
    })
    .await
}

/// [`availability_calendar_ids`] on a blocking thread, for async callers.
async fn availability_ids_task(
    database: &Arc<Database>,
    email: &str,
) -> AppResult<Option<Vec<String>>> {
    let database = database.clone();
    let email = email.to_string();
    crate::run_database_task(move || availability_calendar_ids(&database, &email)).await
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
pub enum CalendarOptionsError {
    ReauthenticationRequired(String),
    Other(AppError),
}

impl CalendarOptionsError {
    pub fn needs_reconnect(&self) -> bool {
        matches!(self, Self::ReauthenticationRequired(_))
    }

    pub fn message(&self) -> String {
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

impl From<calendar::CalendarError> for CalendarOptionsError {
    fn from(error: calendar::CalendarError) -> Self {
        match error {
            calendar::CalendarError::ReauthenticationRequired(message) => {
                Self::ReauthenticationRequired(message)
            }
            other => Self::Other(AppError::from(other)),
        }
    }
}

pub async fn calendar_options_for_account(
    auth_config: &auth::AuthConfig,
    database: Arc<Database>,
    email: &str,
) -> AppResult<Vec<CalendarOption>> {
    detailed_calendar_options_for_account(auth_config, database, email)
        .await
        .map_err(AppError::from)
}

/// [`calendar_options_for_account`] with the failure kept typed. When Google
/// rejects the saved sign-in, the account is marked `needs_reauth` before
/// the error returns, so every caller sees the same state.
pub async fn detailed_calendar_options_for_account(
    auth_config: &auth::AuthConfig,
    database: Arc<Database>,
    email: &str,
) -> Result<Vec<CalendarOption>, CalendarOptionsError> {
    let provider = resolve_provider_task(auth_config, &database, email).await?;
    let mut options = match provider.list_calendar_options(email).await {
        Ok(options) => options,
        Err(error) if error.needs_reconnect() => {
            let database_for_mark = database.clone();
            let email_for_mark = email.to_string();
            if let Err(mark_error) = crate::run_database_task(move || {
                database_for_mark.mark_calendar_account_needs_reauth(&email_for_mark)
            })
            .await
            {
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
    let defaults: Vec<String> = options
        .iter()
        .filter(|option| option.primary)
        .map(|option| option.id.clone())
        .collect();
    let database_for_selection = database.clone();
    let email_for_selection = email.to_string();
    let (selected, availability) = crate::run_database_task(move || -> AppResult<_> {
        let selected = match database_for_selection.calendar_selection(&email_for_selection)? {
            Some(selected) => selected,
            None => {
                database_for_selection.set_calendar_selection(&email_for_selection, &defaults)?;
                defaults
            }
        };
        let availability =
            database_for_selection.availability_calendar_selection(&email_for_selection)?;
        Ok((selected, availability))
    })
    .await?;
    apply_calendar_selections(&mut options, &selected, availability.as_deref());
    Ok(options)
}

pub fn apply_calendar_selections(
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

/// The calendars availability checks for one account: `None` (no explicit
/// selection) lets the provider use the account's primary calendar, and
/// `Some(ids)` is the explicit selection without holiday feeds, which are
/// checked separately instead.
fn availability_calendar_ids(database: &Database, email: &str) -> AppResult<Option<Vec<String>>> {
    Ok(database.availability_calendar_selection(email)?.map(|ids| {
        ids.into_iter()
            .filter(|id| !calendar::is_holiday_calendar(id))
            .collect()
    }))
}

async fn optional_holiday_busy(
    auth_config: &auth::AuthConfig,
    database: &Arc<Database>,
    email: &str,
    start: &str,
    end: &str,
    zone: &str,
) -> Vec<Result<Vec<BusyInterval>, String>> {
    let provider = match resolve_provider_task(auth_config, database, email).await {
        Ok(provider) => provider,
        Err(error) => return vec![Err(error.to_string())],
    };
    let options = match provider.list_calendar_options(email).await {
        Ok(options) => options,
        Err(error) => return vec![Err(error.to_string())],
    };
    let mut results = Vec::new();
    for option in options
        .into_iter()
        .filter(|option| provider.is_holiday_calendar(&option.id))
    {
        results.push(
            provider
                .fetch_holiday_busy(&option.id, start, end, zone)
                .await
                .map_err(|error| error.to_string()),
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

pub struct FreeBusyCoverage {
    pub busy: Vec<BusyInterval>,
    pub checked: usize,
    pub total: usize,
    /// Names of selected calendars, or accounts, whose busy times are missing.
    pub unchecked: Vec<String>,
    pub errors: Vec<String>,
}

/// Display names for calendars that could not be checked, falling back to
/// the calendar ID when the account's calendar list cannot be read.
async fn calendar_names(
    auth_config: &auth::AuthConfig,
    database: &Arc<Database>,
    email: &str,
    ids: &[String],
) -> Vec<String> {
    if ids.is_empty() {
        return Vec::new();
    }
    let options = match resolve_provider_task(auth_config, database, email).await {
        Ok(provider) => provider
            .list_calendar_options(email)
            .await
            .unwrap_or_default(),
        Err(_) => Vec::new(),
    };
    calendar_labels(&options, email, ids)
}

/// The label for an account's primary calendar: its display name when the
/// calendar list names a primary, otherwise the account address. A
/// provider whose primary ID is opaque (never the address) still resolves
/// through the `primary` flag.
fn primary_calendar_label(options: &[CalendarOption], email: &str) -> String {
    match options.iter().find(|option| option.primary) {
        Some(primary) => format!("{} ({email})", primary.name),
        None => email.to_string(),
    }
}

/// [`primary_calendar_label`] for one account, reading its calendar list;
/// an unreadable list falls back to the account address.
async fn primary_calendar_name(
    auth_config: &auth::AuthConfig,
    database: &Arc<Database>,
    email: &str,
) -> String {
    let options = match resolve_provider_task(auth_config, database, email).await {
        Ok(provider) => provider
            .list_calendar_options(email)
            .await
            .unwrap_or_default(),
        Err(_) => Vec::new(),
    };
    primary_calendar_label(&options, email)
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

pub async fn freebusy_coverage(
    auth_config: &auth::AuthConfig,
    database: Arc<Database>,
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
    for account in connected_accounts_task(auth_config, &database).await? {
        let provider = match resolve_provider_task(auth_config, &database, &account.email).await {
            Ok(provider) => provider,
            Err(error) => {
                coverage.unchecked.push(account.email.clone());
                coverage.errors.push(format!("{}: {error}", account.email));
                continue;
            }
        };
        let calendar_ids = match availability_ids_task(&database, &account.email).await {
            Ok(ids) => ids,
            Err(error) => {
                coverage.unchecked.push(account.email.clone());
                coverage.errors.push(format!("{}: {error}", account.email));
                continue;
            }
        };
        coverage.total += calendar_ids.as_ref().map_or(1, Vec::len);
        let (result, holidays) = tokio::join!(
            provider.fetch_freebusy(
                &account.email,
                calendar_ids.as_deref(),
                time_min,
                time_max,
                time_zone,
                drive_time_buffer_minutes
            ),
            async {
                if provider.capabilities().auto_holiday_feeds {
                    optional_holiday_busy(
                        auth_config,
                        &database,
                        &account.email,
                        time_min,
                        time_max,
                        time_zone,
                    )
                    .await
                } else {
                    Vec::new()
                }
            },
        );
        include_optional_holidays(&mut coverage, holidays);
        match result {
            Ok(result) => {
                coverage.checked += result.checked_calendar_count;
                coverage.busy.extend(result.busy);
                let names = calendar_names(
                    auth_config,
                    &database,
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
                // With no explicit selection the provider checked the
                // primary calendar; name it through the calendar list so
                // an opaque primary ID still resolves to its display name.
                let names = match &calendar_ids {
                    Some(ids) => calendar_names(auth_config, &database, &account.email, ids).await,
                    None => {
                        vec![primary_calendar_name(auth_config, &database, &account.email).await]
                    }
                };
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
    database: &Arc<Database>,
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
    // A search starting this afternoon still counts this morning's meetings.
    let (time_min, time_max) = whole_local_days(time_min, time_max, zone)
        .unwrap_or_else(|| (time_min.to_string(), time_max.to_string()));
    let (time_min, time_max) = (time_min.as_str(), time_max.as_str());
    let accounts = match connected_accounts_task(auth_config, database).await {
        Ok(accounts) => accounts,
        Err(error) => {
            log::warn!(target: "availability", "daily meeting counts could not be read: {error}");
            return (Vec::new(), Vec::new());
        }
    };
    let mut events = Vec::new();
    let mut errors = Vec::new();
    for account in accounts {
        let provider = match resolve_provider_task(auth_config, database, &account.email).await {
            Ok(provider) => provider,
            Err(error) => {
                log::warn!(target: "availability", "daily meeting count for {} could not be read: {error}", account.email);
                continue;
            }
        };
        let calendar_ids = match availability_ids_task(database, &account.email).await {
            Ok(ids) => ids,
            Err(error) => {
                log::warn!(target: "availability", "daily meeting count for {} could not be read: {error}", account.email);
                continue;
            }
        };
        // `None` (no explicit selection) reads the primary calendar once.
        let calendar_options: Vec<Option<&String>> = match &calendar_ids {
            Some(ids) => ids.iter().map(Some).collect(),
            None => vec![None],
        };
        for calendar_id in calendar_options {
            match provider
                .fetch_meeting_count_events(
                    &account.email,
                    calendar_id.map(String::as_str),
                    time_min,
                    time_max,
                    time_zone,
                )
                .await
            {
                Ok(mut fetched) => events.append(&mut fetched),
                Err(error) => {
                    // With no explicit calendar the provider read the
                    // primary calendar; name it through the calendar list
                    // so an opaque primary ID still resolves.
                    let label = match calendar_id {
                        Some(id) => {
                            let names = calendar_names(
                                auth_config,
                                database,
                                &account.email,
                                std::slice::from_ref(id),
                            )
                            .await;
                            names.first().cloned().unwrap_or_else(|| id.clone())
                        }
                        None => primary_calendar_name(auth_config, database, &account.email).await,
                    };
                    log::warn!(target: "availability", "daily meeting count for calendar {label} could not be read: {error}");
                    errors.push(format!("{label}: {error}"));
                }
            }
        }
    }
    (calendar::count_meetings_per_day(&events, zone), errors)
}

pub fn validate_calendar_event_request(request: &CreateCalendarEventRequest) -> AppResult<()> {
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

pub fn validate_calendar_event_update(request: &UpdateCalendarEventRequest) -> AppResult<()> {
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
pub fn validate_calendar_event_fields(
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
pub async fn create_calendar_event_with(
    auth_config: &auth::AuthConfig,
    database: Arc<Database>,
    recording: Option<Arc<crate::recording::runtime::RecordingRuntime>>,
    request: CreateCalendarEventRequest,
) -> AppResult<ScheduleEvent> {
    validate_calendar_event_request(&request)?;
    let account = connected_account_task(&database, &request.account_id)
        .await?
        .ok_or_else(|| "Connect this calendar account in Settings first".to_string())?;
    let provider = resolve_provider_task(auth_config, &database, &account.email).await?;
    let options = provider.list_calendar_options(&account.email).await?;
    if !options
        .iter()
        .any(|option| option.id == request.calendar_id && option.writable)
    {
        return Err("Choose a calendar where you can create events".into());
    }
    let event = provider.create_event(&request).await?;
    let event_for_cache = event.clone();
    crate::run_database_task(move || -> AppResult<()> {
        // Booking from a conversation releases its other offers.
        if let Some(message_id) = request.source_message_id.as_deref() {
            let timed = !event_for_cache.all_day
                && chrono::DateTime::parse_from_rfc3339(&event_for_cache.start).is_ok()
                && chrono::DateTime::parse_from_rfc3339(&event_for_cache.end).is_ok();
            let booked = timed.then(|| crate::db::offered_holds::HoldConflict {
                title: event_for_cache.title.clone(),
                start: event_for_cache.start.clone(),
                end: event_for_cache.end.clone(),
            });
            if let Err(error) = database.release_offered_holds_for_message(message_id, booked.as_ref()) {
                log::warn!(target: "offered_holds", "booking did not release offered times: {error}");
            }
        }
        database.cache_note_events(&event_for_cache.account_id, &[], "", "", std::slice::from_ref(&event_for_cache))?;
        if let Some(recording) = recording {
            recording.invalidate_calendar_offers();
        }
        Ok(())
    }).await?;
    Ok(event)
}

/// Finds the connected account for an edit and confirms it can still write to
/// the event's calendar; `calendar::*_event` then confirms it organizes the event.
/// Shared by the Tauri commands and the MCP calendar tools.
pub async fn writable_calendar_account(
    auth_config: &auth::AuthConfig,
    database: Arc<Database>,
    account_id: &str,
    calendar_id: &str,
) -> AppResult<String> {
    let account = connected_account_task(&database, account_id)
        .await?
        .ok_or_else(|| "Connect this calendar account in Settings first".to_string())?;
    let provider = resolve_provider_task(auth_config, &database, &account.email).await?;
    let options = provider.list_calendar_options(&account.email).await?;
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
pub async fn update_calendar_event_with(
    auth_config: &auth::AuthConfig,
    database: Arc<Database>,
    recording: Option<Arc<crate::recording::runtime::RecordingRuntime>>,
    request: UpdateCalendarEventRequest,
) -> AppResult<ScheduleEvent> {
    validate_calendar_event_update(&request)?;
    let email = writable_calendar_account(
        auth_config,
        database.clone(),
        &request.account_id,
        &request.calendar_id,
    )
    .await?;
    let provider = resolve_provider_task(auth_config, &database, &email).await?;
    let event = provider.update_event(&request).await?;
    let database_for_cache = database.clone();
    let event_for_cache = event.clone();
    let series_scope = request.scope == EventChangeScope::Series;
    crate::run_database_task(move || -> AppResult<()> {
        if series_scope {
            // The returned master is not an occurrence another device lists, so
            // drop the series' cached occurrences and let the next fetch refill
            // them with the edited series.
            database_for_cache.forget_note_events_for_series(
                &event_for_cache.account_id,
                &event_for_cache.calendar_id,
                &event_for_cache.id,
            )?;
        } else {
            database_for_cache.cache_note_events(
                &event_for_cache.account_id,
                &[],
                "",
                "",
                std::slice::from_ref(&event_for_cache),
            )?;
        }
        if let Some(recording) = recording {
            recording.invalidate_calendar_offers();
        }
        Ok(())
    })
    .await?;
    Ok(event)
}

/// Shared schedule fetch: the Tauri command and the MCP `list_events`
/// tool call this same function, so caching and account selection cannot
/// drift. `recording` is `None` only in tests that run without an app.
pub async fn fetch_and_cache_schedule(
    auth_config: &auth::AuthConfig,
    database: Arc<Database>,
    recording: Option<&crate::recording::runtime::RecordingRuntime>,
    time_min: &str,
    time_max: &str,
    time_zone: &str,
) -> AppResult<ScheduleResult> {
    let accounts = connected_accounts_task(auth_config, &database).await?;
    if accounts.is_empty() {
        return Err("Connect a Google Calendar account in Settings first.".into());
    }
    let mut merged = Vec::new();
    let mut errors = Vec::new();
    for account in accounts {
        let provider = match resolve_provider_task(auth_config, &database, &account.email).await {
            Ok(provider) => provider,
            Err(error) => {
                errors.push(format!("{}: {error}", account.email));
                continue;
            }
        };
        let database_for_selection = database.clone();
        let email_for_selection = account.email.clone();
        let selection = crate::run_database_task(move || {
            database_for_selection.calendar_selection(&email_for_selection)
        })
        .await?;
        let calendar_ids = match selection {
            Some(selected) => selected,
            None => {
                match calendar_options_for_account(auth_config, database.clone(), &account.email)
                    .await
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
                }
            }
        };
        if calendar_ids.is_empty() {
            continue;
        }
        match provider
            .fetch_schedule(&account.email, &calendar_ids, time_min, time_max, time_zone)
            .await
        {
            Ok(mut events) => {
                let database_for_cache = database.clone();
                let email_for_cache = account.email.clone();
                let calendar_ids_for_cache = calendar_ids.clone();
                let time_min_owned = time_min.to_string();
                let time_max_owned = time_max.to_string();
                let events_for_cache = events.clone();
                crate::run_database_task(move || {
                    database_for_cache.cache_note_events(
                        &email_for_cache,
                        &calendar_ids_for_cache,
                        &time_min_owned,
                        &time_max_owned,
                        &events_for_cache,
                    )
                })
                .await?;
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
pub async fn update_calendar_response_with(
    auth_config: &auth::AuthConfig,
    database: Arc<Database>,
    account_id: &str,
    calendar_id: &str,
    event_id: &str,
    response_status: &str,
) -> AppResult<models::ScheduleEvent> {
    let database_for_check = database.clone();
    let account_id_owned = account_id.to_string();
    let connected = crate::run_database_task(move || {
        Ok::<_, crate::db::DatabaseError>(
            database_for_check
                .list_calendar_accounts()?
                .iter()
                .any(|account| account.email == account_id_owned),
        )
    })
    .await?;
    if !connected {
        return Err("Calendar account is not connected".into());
    }
    let provider = resolve_provider_task(auth_config, &database, account_id).await?;
    provider
        .update_response(account_id, calendar_id, event_id, response_status)
        .await
        .map_err(AppError::from)
}

/// Shared single-event fetch: the MCP calendar tools snapshot the event
/// they are about to change through this same function, so account and
/// provider resolution cannot drift from the update path.
pub async fn fetch_calendar_event_with(
    auth_config: &auth::AuthConfig,
    database: Arc<Database>,
    account_id: &str,
    calendar_id: &str,
    event_id: &str,
) -> AppResult<ScheduleEvent> {
    let provider = resolve_provider_task(auth_config, &database, account_id).await?;
    provider
        .fetch_event(account_id, calendar_id, event_id)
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
    database: &Arc<Database>,
    request: &FindAvailabilityRequest,
    emails: &[String],
) -> AppResult<Vec<models::AttendeeAvailability>> {
    if emails.is_empty() {
        return Ok(Vec::new());
    }
    if let Some(coworkers) = &request.coworkers {
        // Never query through a different connected account: permissions belong
        // to the sending account, independently of the user's own calendars.
        if let Some(account) = connected_accounts_task(auth_config, database)
            .await?
            .into_iter()
            .find(|account| account.email.eq_ignore_ascii_case(&coworkers.account_id))
        {
            if let Ok(provider) = resolve_provider_task(auth_config, database, &account.email).await
            {
                return Ok(provider
                    .fetch_guest_availability(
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
pub async fn find_availability_with(
    auth_config: &auth::AuthConfig,
    database: Arc<Database>,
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
        database.clone(),
        &request.range_start,
        &request.range_end,
        &request.preferences.time_zone,
        request.preferences.drive_time_buffer_minutes,
    )
    .await?;
    include_coworker_coverage(
        &mut coverage,
        coworker_coverage(auth_config, &database, &request, &emails).await?,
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
            &database,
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
    let database_for_holds = database.clone();
    let thread_id_for_holds = request.thread_id.clone();
    let holds_result = crate::run_database_task(move || {
        database_for_holds.held_slots(thread_id_for_holds.as_deref())
    })
    .await;
    let holds = match holds_result {
        Ok(holds) => holds,
        Err(error) => {
            if request.flexible_windows {
                return Err(error);
            }
            log::warn!(target: "offered_holds", "offered-time holds could not be read: {error}");
            Vec::new()
        }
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
            None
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
            Some(vec!["team".to_string()])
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
    fn primary_calendar_label_resolves_opaque_primary_id_and_falls_back_to_email() {
        // A provider whose primary calendar ID is opaque, never the
        // account address, still names its primary through the flag.
        let options = vec![CalendarOption {
            id: "AAMkPrimary".into(),
            account_id: "me@example.com".into(),
            name: "Me".into(),
            primary: true,
            selected: false,
            availability_selected: false,
            writable: true,
        }];
        assert_eq!(
            primary_calendar_label(&options, "me@example.com"),
            "Me (me@example.com)"
        );
        assert_eq!(
            primary_calendar_label(&[], "me@example.com"),
            "me@example.com"
        );
        let mut no_primary = options;
        no_primary[0].primary = false;
        assert_eq!(
            primary_calendar_label(&no_primary, "me@example.com"),
            "me@example.com"
        );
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
    fn resolve_calendar_provider_validates_provider_before_resolving_google_oauth() {
        let database = Database::open_memory();
        let no_google = auth::AuthConfig::with_clients_for_test(None, None, vec![]);
        let with_google = auth::AuthConfig::google_for_test();

        // Missing row defaults to Google.
        let resolved =
            resolve_calendar_provider(&with_google, &database, "missing@example.com").unwrap();
        assert_eq!(resolved.kind(), models::CalendarProviderKind::Google);

        // Unknown provider fails with the provider error before Google OAuth lookup.
        database
            .adopt_calendar_account("exchange@example.com")
            .unwrap();
        database
            .with_connection(|conn| {
                conn.execute(
                    "UPDATE calendar_accounts SET provider = 'exchange' WHERE email = 'exchange@example.com'",
                    [],
                )?;
                Ok(())
            })
            .unwrap();
        let err = resolve_calendar_provider(&no_google, &database, "exchange@example.com")
            .err()
            .expect("unknown provider must fail");
        assert_eq!(
            err,
            crate::calendar::CalendarError::Other("Unknown calendar provider 'exchange'".into())
        );

        // Microsoft resolves its own OAuth before any Google lookup: with
        // no Microsoft app configured it fails with the Microsoft error,
        // and with one it resolves a Microsoft provider.
        database
            .adopt_calendar_account("outlook@example.com")
            .unwrap();
        database
            .with_connection(|conn| {
                conn.execute(
                    "UPDATE calendar_accounts SET provider = 'microsoft' WHERE email = 'outlook@example.com'",
                    [],
                )?;
                Ok(())
            })
            .unwrap();
        let err = resolve_calendar_provider(&no_google, &database, "outlook@example.com")
            .err()
            .expect("microsoft provider must fail without a Microsoft OAuth app");
        assert_eq!(
            err,
            crate::calendar::CalendarError::Other(
                "Microsoft OAuth is not configured. Set THREESTRANDS_MICROSOFT_CLIENT_ID or import an Entra OAuth client."
                    .into()
            )
        );
        let resolved = resolve_calendar_provider(
            &auth::AuthConfig::microsoft_for_test(),
            &database,
            "outlook@example.com",
        )
        .unwrap();
        assert_eq!(resolved.kind(), models::CalendarProviderKind::Microsoft);
    }

    #[test]
    fn microsoft_calendar_credential_resolves_without_google_oauth() {
        let database = Database::open_memory();
        database
            .adopt_calendar_account_with_provider(
                "outlook@example.com",
                models::CalendarProviderKind::Microsoft,
                None,
            )
            .unwrap();
        database
            .adopt_calendar_account_with_provider(
                "exchange@example.com",
                models::CalendarProviderKind::Google,
                None,
            )
            .unwrap();
        database
            .with_connection(|conn| {
                conn.execute(
                    "UPDATE calendar_accounts SET provider = 'exchange' WHERE email = 'exchange@example.com'",
                    [],
                )?;
                Ok(())
            })
            .unwrap();

        // No Google OAuth anywhere: the Microsoft credential still
        // resolves (building it touches neither network nor keychain),
        // and so does its provider.
        let microsoft_only = auth::AuthConfig::microsoft_for_test();
        let credential =
            resolve_calendar_credential(&microsoft_only, &database, "outlook@example.com").unwrap();
        assert_eq!(credential.key(), "outlook@example.com");
        let provider =
            resolve_calendar_provider(&microsoft_only, &database, "outlook@example.com").unwrap();
        assert_eq!(provider.kind(), models::CalendarProviderKind::Microsoft);

        // Unknown stored providers fail instead of falling back to Google.
        let err = resolve_calendar_credential(&microsoft_only, &database, "exchange@example.com")
            .err()
            .expect("unknown provider must fail");
        assert_eq!(err, "Unknown calendar provider 'exchange'");

        // A Google row never resolves through the Microsoft config, and a
        // missing row keeps the Google default.
        database
            .adopt_calendar_account("plain@example.com")
            .unwrap();
        assert!(
            resolve_calendar_credential(&microsoft_only, &database, "plain@example.com").is_err()
        );
        let google_only = auth::AuthConfig::google_for_test();
        assert!(
            resolve_calendar_credential(&google_only, &database, "missing@example.com").is_ok()
        );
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
