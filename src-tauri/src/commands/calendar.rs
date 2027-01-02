//! Calendar accounts, events, availability, and invitations.

use std::collections::HashSet;

use crate::auth::GoogleConnection;
use crate::db::Database;
use crate::models::{
    CalendarAccount, CalendarListFailure, CalendarOption, CalendarOptionsListing,
    CheckProposedTimeRequest, CreateCalendarEventRequest, CreatedEventsResult, EventDeleteScope,
    FindAvailabilityRequest, ProposedTimeCheck, ScheduleEvent, ScheduleResult,
    UpdateCalendarEventRequest,
};
use tauri::State;

use super::accounts::NOT_SYNC_ENROLLED;
use crate::services::calendar::{
    apply_calendar_selections, calendar_options_for_account, connected_calendar_accounts,
    create_calendar_event_with, detailed_calendar_options_for_account, fetch_and_cache_schedule,
    find_availability_with, freebusy_coverage, resolve_calendar_provider,
    update_calendar_event_with, update_calendar_response_with, validate_calendar_event_fields,
    writable_calendar_account, CalendarOptionsError, FreeBusyCoverage,
};
use crate::{auth, availability, calendar, limits, models};
use crate::{
    authorize_interactively, database_result, record_local_entity_write_with, run_database_task,
    AppError, AppResult, AppState,
};

const DEFAULT_CALENDAR_CLIENT_NAME: &str = "ThreeStrands (default)";

fn validate_calendar_client_for_email(
    email: &str,
    client_id: Option<&str>,
    auth_config: &auth::AuthConfig,
) -> Result<(), String> {
    if auth::is_public_gmail_address(email)
        && client_id.is_some_and(|id| !auth_config.is_default_calendar_client_id(id))
    {
        return Err(
            "Personal @gmail.com calendar accounts use ThreeStrands’ default Google Calendar sign-in, not an organization setup."
                .to_string(),
        );
    }
    Ok(())
}

fn annotate_calendar_accounts(accounts: &mut [CalendarAccount], auth_config: &auth::AuthConfig) {
    for account in accounts {
        match models::CalendarProviderKind::parse(&account.provider) {
            Some(models::CalendarProviderKind::Google) => {
                let is_public_gmail = auth::is_public_gmail_address(&account.email);
                let has_non_default_client = account
                    .oauth_client_id
                    .as_deref()
                    .is_some_and(|id| !auth_config.is_default_calendar_client_id(id));
                let expected_client_id = if is_public_gmail && has_non_default_client {
                    None
                } else {
                    account.oauth_client_id.as_deref()
                };
                let client_missing = auth_config.calendar_app_for(expected_client_id).is_err();
                account.oauth_client_missing = client_missing;
                if expected_client_id.is_none() {
                    if auth_config.has_bundled_calendar() {
                        account.oauth_client_name = Some(DEFAULT_CALENDAR_CLIENT_NAME.to_string());
                    } else if auth_config.has_env_override() {
                        account.oauth_client_name = Some("Environment OAuth client".to_string());
                    } else {
                        account.oauth_client_name = None;
                    }
                }
                let available = !client_missing
                    && !(is_public_gmail && has_non_default_client)
                    && auth_config
                        .calendar_account_with_client(
                            &account.email,
                            account.oauth_client_id.as_deref(),
                        )
                        .is_ok_and(|credential| credential.available());
                if !available {
                    account.status = "needs_reauth".to_string();
                }
            }
            Some(models::CalendarProviderKind::Microsoft) => {
                // No @gmail.com restriction: that rule guards Google
                // Workspace clients, which a Microsoft account never uses.
                let client_missing = auth_config
                    .microsoft_app_for(account.oauth_client_id.as_deref())
                    .is_err();
                account.oauth_client_missing = client_missing;
                if account.oauth_client_id.is_none() && auth_config.has_bundled_microsoft() {
                    account.oauth_client_name = Some(DEFAULT_CALENDAR_CLIENT_NAME.to_string());
                }
                let available = !client_missing
                    && auth_config
                        .microsoft_calendar_account_with_client(
                            &account.email,
                            account.oauth_client_id.as_deref(),
                        )
                        .is_ok_and(|credential| credential.available());
                if !available {
                    account.status = "needs_reauth".to_string();
                }
            }
            None => {
                account.oauth_client_missing = true;
                account.status = "needs_reauth".to_string();
            }
        }
    }
}

/// The pending (pre-authorization) credential for a fresh calendar
/// sign-in with `provider`: Google uses the Calendar-scoped Google app,
/// Microsoft the Graph Calendar-scoped Entra app. The `@gmail.com` rule
/// is Google-only and applied by callers only for Google.
fn pending_calendar_auth_for_provider(
    auth_config: &auth::AuthConfig,
    provider: models::CalendarProviderKind,
    client_id: Option<&str>,
) -> Result<auth::OAuthCredential, String> {
    match provider {
        models::CalendarProviderKind::Google => {
            auth_config.pending_calendar_account_with_client(client_id)
        }
        models::CalendarProviderKind::Microsoft => {
            auth_config.pending_microsoft_calendar_account_with_client(client_id)
        }
    }
}

/// The stored credential a calendar account reconnects with, dispatched
/// by the account's provider.
fn calendar_auth_for_provider(
    auth_config: &auth::AuthConfig,
    provider: models::CalendarProviderKind,
    email: &str,
    target_client_id: Option<&str>,
) -> Result<auth::OAuthCredential, String> {
    match provider {
        models::CalendarProviderKind::Google => {
            auth_config.calendar_account_with_client(email, target_client_id)
        }
        models::CalendarProviderKind::Microsoft => {
            auth_config.microsoft_calendar_account_with_client(email, target_client_id)
        }
    }
}

/// Whether an empty calendar listing has no OAuth client of either
/// provider configured, so a Microsoft-only setup with zero connected
/// accounts is not refused with the Google setup error.
fn requires_calendar_oauth_setup(account_count: usize, auth_config: &auth::AuthConfig) -> bool {
    account_count == 0 && !auth_config.has_calendar_oauth()
}

fn resolve_calendar_reconnect_target(
    email: &str,
    current_client_id: Option<&str>,
    requested_client_id: Option<&str>,
    use_default_client: Option<bool>,
    auth_config: &auth::AuthConfig,
) -> Result<(Option<String>, bool), String> {
    validate_calendar_client_for_email(email, requested_client_id, auth_config)?;
    if auth::is_public_gmail_address(email) {
        return Ok((None, current_client_id.is_some()));
    }
    let replacing_to_default = use_default_client == Some(true) && current_client_id.is_some();
    let replacing_to_client =
        requested_client_id.is_some_and(|next| current_client_id != Some(next));
    let target_client_id = if use_default_client == Some(true) {
        None
    } else {
        requested_client_id.or(current_client_id).map(str::to_owned)
    };
    Ok((
        target_client_id,
        replacing_to_default || replacing_to_client,
    ))
}

/// The reconnect client target for `provider`: Google keeps its
/// `@gmail.com` rule (delegated above); Microsoft has no such rule — a
/// personal Gmail-shaped address may still be a Microsoft account — so
/// its target is the requested client, else the current binding, else
/// the default when `use_default_client` is set.
fn resolve_calendar_reconnect_target_for_provider(
    provider: models::CalendarProviderKind,
    email: &str,
    current_client_id: Option<&str>,
    requested_client_id: Option<&str>,
    use_default_client: Option<bool>,
    auth_config: &auth::AuthConfig,
) -> Result<(Option<String>, bool), String> {
    match provider {
        models::CalendarProviderKind::Google => resolve_calendar_reconnect_target(
            email,
            current_client_id,
            requested_client_id,
            use_default_client,
            auth_config,
        ),
        models::CalendarProviderKind::Microsoft => {
            let replacing_to_default =
                use_default_client == Some(true) && current_client_id.is_some();
            let replacing_to_client =
                requested_client_id.is_some_and(|next| current_client_id != Some(next));
            let target_client_id = if use_default_client == Some(true) {
                None
            } else {
                requested_client_id.or(current_client_id).map(str::to_owned)
            };
            Ok((
                target_client_id,
                replacing_to_default || replacing_to_client,
            ))
        }
    }
}

#[tauri::command]
pub(crate) async fn list_calendar_accounts(
    state: State<'_, AppState>,
) -> AppResult<Vec<CalendarAccount>> {
    let database = state.database.clone();
    let auth_config = state.auth_config.clone();
    run_database_task(move || -> AppResult<Vec<CalendarAccount>> {
        let mut accounts = database.list_calendar_accounts()?;
        annotate_calendar_accounts(&mut accounts, &auth_config);
        Ok(accounts)
    })
    .await
}

#[tauri::command]
pub(crate) async fn add_calendar_account(
    provider: Option<models::CalendarProviderKind>,
    oauth_client_id: Option<String>,
    state: State<'_, AppState>,
) -> AppResult<CalendarAccount> {
    let provider = provider.unwrap_or(models::CalendarProviderKind::Google);
    let client_id = oauth_client_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    let auth =
        pending_calendar_auth_for_provider(&state.auth_config, provider, client_id.as_deref())?;
    let email = authorize_interactively(&state, &auth).await?;
    if provider == models::CalendarProviderKind::Google {
        if let Err(message) =
            validate_calendar_client_for_email(&email, client_id.as_deref(), &state.auth_config)
        {
            let _ = auth.disconnect();
            return Err(AppError::message(message));
        }
    }
    let database = state.database.clone();
    let email_for_check = email.clone();
    let existing = run_database_task(move || -> AppResult<Option<(String, Option<String>)>> {
        Ok(database.calendar_account_provider_and_client(&email_for_check)?)
    })
    .await?;
    let (existing_provider, previous_client_id) = match existing {
        Some((existing_provider, previous_client_id)) => {
            (Some(existing_provider), previous_client_id)
        }
        None => (None, None),
    };
    if let Some(existing) = existing_provider.as_deref() {
        if models::CalendarProviderKind::parse(existing) != Some(provider) {
            let _ = auth.disconnect();
            return Err(AppError::message(format!(
                "Calendar account {email} is already connected as a {existing} calendar account and cannot be reconnected as a {} calendar account.",
                provider.as_str()
            )));
        }
    }
    let database = state.database.clone();
    let replicated = state.replicated_sync.clone();
    let record_id = email.to_ascii_lowercase();
    let email_for_adopt = email.clone();
    let email_for_keychain = email.clone();
    let client_id_for_keychain = client_id.clone();
    let adopted = run_database_task(move || -> AppResult<CalendarAccount> {
        database.adopt_calendar_account_with_provider(
            &email_for_adopt,
            provider,
            client_id.as_deref(),
        )?;
        let account = database
            .get_calendar_account_ignoring_case(&email_for_adopt)?
            .ok_or_else(|| "Calendar account was not saved".to_string())?;
        record_local_entity_write_with(
            &database,
            &replicated,
            threestrands_sync_protocol::EntityType::CalendarAccount,
            &record_id,
            &serde_json::json!({"email":account.email,"sortOrder":account.sort_order,"provider":account.provider}),
            None,
        )?;
        Ok(account)
    })
    .await;
    let replaced_entry = existing_provider.is_some()
        && auth::scoped_keychain_account(&email_for_keychain, previous_client_id.as_deref())
            != auth::scoped_keychain_account(
                &email_for_keychain,
                client_id_for_keychain.as_deref(),
            );
    if adopted.is_ok() && replaced_entry {
        if let Err(error) = auth::delete_calendar_oauth_keychain_entry(
            &email_for_keychain,
            previous_client_id.as_deref(),
        ) {
            log::warn!(target: "threestrands", "clearing replaced calendar token failed: {error}");
        }
    }
    if adopted.is_err() && (existing_provider.is_none() || replaced_entry) {
        let _ = auth.disconnect();
    }
    adopted
}

#[tauri::command]
pub(crate) async fn reorder_calendar_accounts(
    emails: Vec<String>,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let database = state.database.clone();
    let replicated = state.replicated_sync.clone();
    run_database_task(move || -> AppResult<()> {
        database.reorder_calendar_accounts(&emails)?;
        for account in database.list_calendar_accounts()? {
            record_local_entity_write_with(
                &database,
                &replicated,
                threestrands_sync_protocol::EntityType::CalendarAccount,
                &account.email.to_ascii_lowercase(),
                &serde_json::json!({"email":account.email,"sortOrder":account.sort_order,"provider":account.provider}),
                Some(std::collections::BTreeSet::from(["sortOrder".to_string()])),
            )?;
        }
        Ok(())
    })
    .await
}

#[tauri::command]
pub(crate) async fn reconnect_calendar_account(
    email: String,
    oauth_client_id: Option<String>,
    use_default_client: Option<bool>,
    state: State<'_, AppState>,
) -> AppResult<CalendarAccount> {
    let (current_provider, current_client_id) = {
        let email_for_read = email.clone();
        let database = state.database.clone();
        run_database_task(move || -> AppResult<_> {
            let entry = database.calendar_account_provider_and_client(&email_for_read)?;
            Ok((
                entry.as_ref().map(|(provider, _)| provider.clone()),
                entry.and_then(|(_, client_id)| client_id),
            ))
        })
        .await?
    };
    let provider = match current_provider.as_deref() {
        None => models::CalendarProviderKind::Google,
        Some(raw) => models::CalendarProviderKind::parse(raw).ok_or_else(|| {
            AppError::message(format!(
                "Calendar account {email} uses an unsupported calendar provider ({raw}) and cannot be reconnected."
            ))
        })?,
    };
    let requested_client_id = oauth_client_id
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    let (target_client_id, should_replace_client) = resolve_calendar_reconnect_target_for_provider(
        provider,
        &email,
        current_client_id.as_deref(),
        requested_client_id.as_deref(),
        use_default_client,
        &state.auth_config,
    )?;
    let replacing_entry = should_replace_client
        && auth::scoped_keychain_account(&email, current_client_id.as_deref())
            != auth::scoped_keychain_account(&email, target_client_id.as_deref());
    let auth = calendar_auth_for_provider(
        &state.auth_config,
        provider,
        &email,
        target_client_id.as_deref(),
    )?;
    authorize_interactively(&state, &auth).await?;
    let database = state.database.clone();
    let replicated = state.replicated_sync.clone();
    let record_id = email.to_ascii_lowercase();
    let email_for_task = email.clone();
    let current_client_id_for_task = current_client_id.clone();
    let target_client_id_for_task = target_client_id.clone();
    let result = run_database_task(move || -> AppResult<CalendarAccount> {
        if should_replace_client {
            database.adopt_calendar_account_with_provider(
                &email_for_task,
                provider,
                target_client_id_for_task.as_deref(),
            )?;
            if auth::scoped_keychain_account(
                &email_for_task,
                current_client_id_for_task.as_deref(),
            ) != auth::scoped_keychain_account(
                &email_for_task,
                target_client_id_for_task.as_deref(),
            ) {
                if let Err(error) = auth::delete_calendar_oauth_keychain_entry(
                    &email_for_task,
                    current_client_id_for_task.as_deref(),
                ) {
                    log::warn!(target: "threestrands", "clearing replaced calendar token failed: {error}");
                }
            }
        } else {
            database.adopt_calendar_account(&email_for_task)?;
        }
        let account = database
            .get_calendar_account_ignoring_case(&email_for_task)?
            .ok_or_else(|| "Calendar account was not saved".to_string())?;
        record_local_entity_write_with(
            &database,
            &replicated,
            threestrands_sync_protocol::EntityType::CalendarAccount,
            &record_id,
            &serde_json::json!({"email":account.email,"provider":account.provider}),
            None,
        )?;
        Ok(account)
    })
    .await;
    if result.is_err() && should_replace_client && replacing_entry {
        let _ = auth.disconnect();
    }
    result
}

/// Folds one result per account into the listing: loaded calendars keep
/// their account order, and each failure names its own account. Pure so the
/// aggregation is testable without a network or a database.
fn aggregate_calendar_options(
    results: Vec<(String, Result<Vec<CalendarOption>, CalendarOptionsError>)>,
) -> CalendarOptionsListing {
    let mut listing = CalendarOptionsListing::default();
    for (account_id, result) in results {
        match result {
            Ok(options) => listing.calendars.extend(options),
            Err(error) => listing.failures.push(CalendarListFailure {
                account_id,
                message: error.message(),
                needs_reconnect: error.needs_reconnect(),
            }),
        }
    }
    listing
}

#[tauri::command]
pub(crate) async fn list_calendar_options(
    state: State<'_, AppState>,
) -> AppResult<CalendarOptionsListing> {
    // A failure that is not per-account (reading the accounts themselves)
    // still fails the whole call; each account's own listing failure is
    // reported beside the calendars the other accounts loaded.
    let mut results = Vec::new();
    let connected = {
        let database = state.database.clone();
        let auth_config = state.auth_config.clone();
        run_database_task(move || connected_calendar_accounts(&auth_config, &database)).await?
    };
    for account in connected {
        let result = detailed_calendar_options_for_account(
            &state.auth_config,
            state.database.clone(),
            &account.email,
        )
        .await;
        results.push((account.email, result));
    }
    Ok(aggregate_calendar_options(results))
}

#[cfg(test)]
mod calendar_event_request_tests {
    use super::*;

    #[test]
    fn deletes_without_a_scope_target_the_one_occurrence() {
        assert_eq!(delete_change_scope(None), EventDeleteScope::Instance);
        assert_eq!(
            delete_change_scope(Some(EventDeleteScope::Instance)),
            EventDeleteScope::Instance
        );
        assert_eq!(
            delete_change_scope(Some(EventDeleteScope::Following)),
            EventDeleteScope::Following
        );
        assert_eq!(
            delete_change_scope(Some(EventDeleteScope::Series)),
            EventDeleteScope::Series
        );
    }
}

#[tauri::command]
pub(crate) async fn create_calendar_event(
    request: CreateCalendarEventRequest,
    state: State<'_, AppState>,
) -> AppResult<ScheduleEvent> {
    create_calendar_event_with(
        &state.auth_config,
        state.database.clone(),
        Some(state.recording.clone()),
        request,
    )
    .await
}

#[tauri::command]
pub(crate) async fn update_calendar_event(
    request: UpdateCalendarEventRequest,
    state: State<'_, AppState>,
) -> AppResult<ScheduleEvent> {
    update_calendar_event_with(
        &state.auth_config,
        state.database.clone(),
        Some(state.recording.clone()),
        request,
    )
    .await
}

/// The scope a delete runs with: callers that send none (older clients)
/// delete the one occurrence, as before series scope existed.
fn delete_change_scope(scope: Option<EventDeleteScope>) -> EventDeleteScope {
    scope.unwrap_or_default()
}

#[tauri::command]
pub(crate) async fn delete_calendar_event(
    account_id: String,
    calendar_id: String,
    event_id: String,
    scope: Option<EventDeleteScope>,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let email = writable_calendar_account(
        &state.auth_config,
        state.database.clone(),
        &account_id,
        &calendar_id,
    )
    .await?;
    let provider = resolve_provider_blocking(&state.auth_config, &state.database, &email).await?;
    let series_id = provider
        .delete_event(&calendar_id, &event_id, delete_change_scope(scope))
        .await?;
    let database = state.database.clone();
    run_database_task(move || -> AppResult<()> {
        database.forget_note_event(&account_id, &calendar_id, &event_id)?;
        if let Some(series_id) = series_id.as_deref() {
            database.forget_note_events_for_series(&account_id, &calendar_id, series_id)?;
        }
        Ok(())
    })
    .await?;
    Ok(())
}

#[tauri::command]
pub(crate) async fn set_calendar_selection(
    account_id: String,
    calendar_ids: Vec<String>,
    state: State<'_, AppState>,
) -> AppResult<Vec<CalendarOption>> {
    let provider =
        resolve_provider_blocking(&state.auth_config, &state.database, &account_id).await?;
    let mut available = provider.list_calendar_options(&account_id).await?;
    let available_ids = available
        .iter()
        .map(|option| option.id.as_str())
        .collect::<HashSet<_>>();
    let unique = calendar_ids.iter().collect::<HashSet<_>>();
    if unique.len() != calendar_ids.len()
        || calendar_ids
            .iter()
            .any(|calendar_id| !available_ids.contains(calendar_id.as_str()))
    {
        return Err("Calendar selection contained an unknown or duplicate calendar".into());
    }
    let availability = {
        let database = state.database.clone();
        let replicated = state.replicated_sync.clone();
        let record_id = account_id.to_ascii_lowercase();
        let calendar_ids_for_selection = calendar_ids.clone();
        run_database_task(move || -> AppResult<Option<Vec<String>>> {
            database.set_calendar_selection(&account_id, &calendar_ids_for_selection)?;
            let payload = database.calendar_selection_payload(&account_id)?;
            record_local_entity_write_with(
                &database,
                &replicated,
                threestrands_sync_protocol::EntityType::CalendarSelection,
                &record_id,
                &payload,
                Some(std::collections::BTreeSet::from(
                    ["calendarIds".to_string()],
                )),
            )?;
            Ok(database.availability_calendar_selection(&account_id)?)
        })
        .await?
    };
    apply_calendar_selections(&mut available, &calendar_ids, availability.as_deref());
    Ok(available)
}

#[tauri::command]
pub(crate) async fn set_availability_calendar_selection(
    account_id: String,
    calendar_ids: Vec<String>,
    state: State<'_, AppState>,
) -> AppResult<Vec<CalendarOption>> {
    let mut available =
        calendar_options_for_account(&state.auth_config, state.database.clone(), &account_id)
            .await?;
    let unique: HashSet<_> = calendar_ids.iter().collect();
    if unique.len() != calendar_ids.len()
        || calendar_ids
            .iter()
            .any(|id| !available.iter().any(|option| &option.id == id))
    {
        return Err("Availability selection contained an unknown or duplicate calendar".into());
    }
    {
        let database = state.database.clone();
        let replicated = state.replicated_sync.clone();
        let record_id = account_id.to_ascii_lowercase();
        let calendar_ids_for_selection = calendar_ids.clone();
        run_database_task(move || -> AppResult<()> {
            database
                .set_availability_calendar_selection(&account_id, &calendar_ids_for_selection)?;
            let payload = database.calendar_selection_payload(&account_id)?;
            record_local_entity_write_with(
                &database,
                &replicated,
                threestrands_sync_protocol::EntityType::CalendarSelection,
                &record_id,
                &payload,
                Some(std::collections::BTreeSet::from([
                    "availabilityCalendarIds".to_string(),
                ])),
            )
        })
        .await?;
    }
    for option in &mut available {
        option.availability_selected =
            calendar::is_holiday_calendar(&option.id) || calendar_ids.contains(&option.id);
    }
    Ok(available)
}

/// [`resolve_calendar_provider`] on a blocking thread.
async fn resolve_provider_blocking(
    auth_config: &auth::AuthConfig,
    database: &std::sync::Arc<Database>,
    email: &str,
) -> calendar::CalendarResult<std::sync::Arc<dyn calendar::CalendarProvider>> {
    let auth_config = auth_config.clone();
    let database = database.clone();
    let email = email.to_string();
    // The task's own failure flattens to `AppError` inside
    // `run_database_task`, so the typed result rides inside an `Ok` to
    // keep its variant (reauthentication, unsupported) intact.
    let result = run_database_task(
        move || -> Result<calendar::CalendarResult<std::sync::Arc<dyn calendar::CalendarProvider>>, String> {
            Ok(resolve_calendar_provider(&auth_config, &database, &email))
        },
    )
    .await;
    match result {
        Ok(provider) => provider,
        Err(error) => Err(calendar::CalendarError::Other(error.to_string())),
    }
}

/// [`connected_calendar_accounts`] on a blocking thread.
async fn connected_accounts_blocking(
    auth_config: &auth::AuthConfig,
    database: &std::sync::Arc<Database>,
) -> AppResult<Vec<CalendarAccount>> {
    let auth_config = auth_config.clone();
    let database = database.clone();
    run_database_task(move || connected_calendar_accounts(&auth_config, &database)).await
}

/// Whether removing a calendar account should revoke its Google grant.
/// Only a Google calendar account holds one: a Microsoft account's
/// Entra grant is never revoked through Google's endpoint, and a missing
/// or unknown provider row has no Google grant to revoke either.
fn should_revoke_google_calendar_grant(provider: Option<models::CalendarProviderKind>) -> bool {
    provider == Some(models::CalendarProviderKind::Google)
}

/// Selects the credential to disconnect for `provider`, keeping the Google
/// path for anything other than Microsoft (including a missing row).
fn calendar_credential_for_disconnect(
    auth_config: &auth::AuthConfig,
    email: &str,
    provider: Option<models::CalendarProviderKind>,
    calendar_client_id: Option<&str>,
) -> Result<auth::OAuthCredential, String> {
    match provider {
        Some(models::CalendarProviderKind::Microsoft) => {
            auth_config.microsoft_calendar_account_with_client(email, calendar_client_id)
        }
        _ => auth_config.calendar_account_with_client(email, calendar_client_id),
    }
}

/// Disconnects the calendar credential (or clears its keychain entry when
/// no credential can be built) on a blocking thread. The provider picks
/// the credential flow; anything but Microsoft keeps the Google path,
/// including a missing row.
fn disconnect_calendar_credential(
    auth_config: &auth::AuthConfig,
    email: &str,
    provider: Option<models::CalendarProviderKind>,
    calendar_client_id: Option<&str>,
) -> AppResult<()> {
    match calendar_credential_for_disconnect(auth_config, email, provider, calendar_client_id) {
        Ok(credential) => credential.disconnect()?,
        Err(_) => auth::delete_calendar_oauth_keychain_entry(email, calendar_client_id)?,
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn remove_calendar_account(
    email: String,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let (enrolled, mail_client_id, calendar_client_id, calendar_provider) = {
        let database = state.database.clone();
        let email_for_reads = email.clone();
        run_database_task(move || -> AppResult<_> {
            Ok((
                database.cross_device_sync_enrolled()?,
                database.account_oauth_client_id(&email_for_reads)?,
                database.calendar_account_oauth_client_id(&email_for_reads)?,
                database
                    .get_calendar_account(&email_for_reads)?
                    .map(|account| account.provider),
            ))
        })
        .await?
    };
    let calendar_provider_kind = calendar_provider
        .as_deref()
        .and_then(models::CalendarProviderKind::parse);
    // Removing it from this device only keeps the grant other devices rely
    // on; see remove_account_internal. A Microsoft account holds no
    // Google grant to revoke.
    if !enrolled && should_revoke_google_calendar_grant(calendar_provider_kind) {
        state
            .auth_config
            .revoke_google_grant(
                &email,
                mail_client_id.as_deref(),
                calendar_client_id.as_deref(),
                GoogleConnection::Calendar,
            )
            .await?;
    }
    let auth_config = state.auth_config.clone();
    let database = state.database.clone();
    run_database_task(move || -> AppResult<()> {
        disconnect_calendar_credential(
            &auth_config,
            &email,
            calendar_provider_kind,
            calendar_client_id.as_deref(),
        )?;
        if enrolled {
            database_result(database.disconnect_calendar_account_locally(&email))
        } else {
            database_result(database.remove_calendar_account(&email))
        }
    })
    .await
}

#[tauri::command]
pub(crate) async fn remove_synced_calendar_account(
    email: String,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let enrolled = {
        let database = state.database.clone();
        run_database_task(move || database.cross_device_sync_enrolled()).await?
    };
    if !enrolled {
        return Err(NOT_SYNC_ENROLLED.into());
    }
    let (mail_client_id, calendar_client_id, calendar_provider) = {
        let database = state.database.clone();
        let email_for_reads = email.clone();
        run_database_task(move || -> AppResult<_> {
            Ok((
                database.account_oauth_client_id(&email_for_reads)?,
                database.calendar_account_oauth_client_id(&email_for_reads)?,
                database
                    .get_calendar_account(&email_for_reads)?
                    .map(|account| account.provider),
            ))
        })
        .await?
    };
    let calendar_provider_kind = calendar_provider
        .as_deref()
        .and_then(models::CalendarProviderKind::parse);
    if should_revoke_google_calendar_grant(calendar_provider_kind) {
        state
            .auth_config
            .revoke_google_grant(
                &email,
                mail_client_id.as_deref(),
                calendar_client_id.as_deref(),
                GoogleConnection::Calendar,
            )
            .await?;
    }
    {
        let database = state.database.clone();
        let record_id = email.to_ascii_lowercase();
        let email_for_deletion = email.clone();
        run_database_task(move || -> AppResult<()> {
            database.record_local_entity_deletion(
                threestrands_sync_protocol::EntityType::CalendarAccount,
                &record_id,
            )?;
            // Tasks and goals at this address are deleted with the calendar account
            // unless a mail account shares the address, recorded the same way a
            // mail-account removal records its tasks and goals.
            database.record_calendar_account_task_goal_deletions(&email_for_deletion)?;
            Ok(())
        })
        .await?;
    }
    state.replicated_sync.sync_once().await?;
    let auth_config = state.auth_config.clone();
    let database = state.database.clone();
    run_database_task(move || -> AppResult<()> {
        disconnect_calendar_credential(
            &auth_config,
            &email,
            calendar_provider_kind,
            calendar_client_id.as_deref(),
        )?;
        database_result(database.remove_calendar_account(&email))
    })
    .await
}

pub(crate) async fn refresh_tray_schedule_cache(
    auth_config: &auth::AuthConfig,
    database: std::sync::Arc<Database>,
    recording: &crate::recording::runtime::RecordingRuntime,
) {
    match connected_accounts_blocking(auth_config, &database).await {
        Ok(accounts) if accounts.is_empty() => return,
        Ok(_) => {}
        Err(error) => {
            log::debug!(target: "recording", "tray calendar refresh skipped: {error}");
            return;
        }
    }
    let local_now = chrono::Local::now();
    let Some(today_start) = local_now
        .date_naive()
        .and_hms_opt(0, 0, 0)
        .and_then(|naive| naive.and_local_timezone(chrono::Local).earliest())
    else {
        return;
    };
    let tomorrow_end_date = local_now.date_naive() + chrono::Days::new(2);
    let Some(tomorrow_end) = tomorrow_end_date
        .and_hms_opt(0, 0, 0)
        .and_then(|naive| naive.and_local_timezone(chrono::Local).earliest())
    else {
        return;
    };
    let time_min = today_start.to_rfc3339();
    let time_max = tomorrow_end.to_rfc3339();
    if let Err(error) = fetch_and_cache_schedule(
        auth_config,
        database,
        Some(recording),
        &time_min,
        &time_max,
        "UTC",
    )
    .await
    {
        log::debug!(target: "recording", "tray calendar refresh skipped: {error}");
    }
}

#[tauri::command]
pub(crate) async fn list_schedule_events(
    time_min: String,
    time_max: String,
    time_zone: String,
    state: State<'_, AppState>,
) -> AppResult<ScheduleResult> {
    let accounts = connected_accounts_blocking(&state.auth_config, &state.database).await?;
    if requires_calendar_oauth_setup(accounts.len(), &state.auth_config) {
        return Err(state
            .auth_config
            .calendar_app_for(None)
            .err()
            .unwrap_or_else(|| "Google Calendar OAuth is not configured.".to_string())
            .into());
    }
    fetch_and_cache_schedule(
        &state.auth_config,
        state.database.clone(),
        Some(&*state.recording),
        &time_min,
        &time_max,
        &time_zone,
    )
    .await
}

/// Meetings the user set up in `[created_min, created_max)`: events they
/// organize with at least one other person, created in that range, wherever
/// the meeting itself falls. Without a connected calendar the answer is empty,
/// not an error, so callers can ask unconditionally.
#[tauri::command]
pub(crate) async fn list_events_created_between(
    created_min: String,
    created_max: String,
    time_zone: String,
    state: State<'_, AppState>,
) -> AppResult<CreatedEventsResult> {
    let accounts = connected_accounts_blocking(&state.auth_config, &state.database).await?;
    if requires_calendar_oauth_setup(accounts.len(), &state.auth_config) {
        return Err(state
            .auth_config
            .calendar_app_for(None)
            .err()
            .unwrap_or_else(|| "Google Calendar OAuth is not configured.".to_string())
            .into());
    }
    let mut merged: Vec<calendar::CreatedEvent> = Vec::new();
    let mut errors = Vec::new();
    for account in accounts {
        let provider =
            match resolve_provider_blocking(&state.auth_config, &state.database, &account.email)
                .await
            {
                Ok(provider) => provider,
                Err(error) if error.is_unsupported() => continue,
                Err(error) => {
                    errors.push(format!("{}: {error}", account.email));
                    continue;
                }
            };
        let selection = {
            let database = state.database.clone();
            let email_for_selection = account.email.clone();
            run_database_task(move || database.calendar_selection(&email_for_selection)).await?
        };
        let calendar_ids = match selection {
            Some(selected) => selected,
            None => match calendar_options_for_account(
                &state.auth_config,
                state.database.clone(),
                &account.email,
            )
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
            },
        };
        if calendar_ids.is_empty() {
            continue;
        }
        match provider
            .fetch_events_created_between(
                &account.email,
                &calendar_ids,
                &created_min,
                &created_max,
                &time_zone,
            )
            .await
        {
            Ok(mut events) => merged.append(&mut events),
            Err(error) if error.is_unsupported() => {}
            Err(error) => errors.push(format!("{}: {error}", account.email)),
        }
    }
    merged.sort_by(|left, right| right.created.cmp(&left.created));
    let mut seen = std::collections::HashSet::new();
    merged.retain(|meeting| {
        seen.insert(
            meeting
                .event
                .uid
                .clone()
                .unwrap_or_else(|| meeting.event.id.clone()),
        )
    });
    // Guests Google does not name take their name from the user's contacts.
    let addresses: Vec<String> = merged
        .iter()
        .flat_map(|meeting| meeting.event.attendees.iter().cloned())
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    if !addresses.is_empty() {
        let database = state.database.clone();
        let names =
            crate::run_database_task(move || database.contact_names_for_addresses(&addresses))
                .await?;
        calendar::fill_attendee_names(&mut merged, &names);
    }
    Ok(CreatedEventsResult {
        events: merged,
        errors,
    })
}

/// Places the user has written on past or upcoming events that contain
/// `query`, for the Location field. Searches the calendars shown on the
/// Calendar (an account's primary calendar until it has a selection), never
/// holiday feeds. Suggestions are a convenience: a calendar that cannot be
/// searched is skipped rather than failing the rest.
#[tauri::command]
pub(crate) async fn search_event_locations(
    query: String,
    state: State<'_, AppState>,
) -> AppResult<Vec<String>> {
    let query = query.split_whitespace().collect::<Vec<_>>().join(" ");
    if !location_query_searchable(&query) {
        return Ok(Vec::new());
    }
    let mut searches = Vec::new();
    let connected = connected_accounts_blocking(&state.auth_config, &state.database).await?;
    for account in connected {
        let Ok(provider) =
            resolve_provider_blocking(&state.auth_config, &state.database, &account.email).await
        else {
            continue;
        };
        let selection = {
            let database = state.database.clone();
            let email_for_selection = account.email.clone();
            run_database_task(move || database.calendar_selection(&email_for_selection)).await?
        };
        for calendar_id in location_search_calendar_ids(selection, &account.email) {
            let provider = provider.clone();
            let email = account.email.clone();
            let query = query.clone();
            searches.push(async move {
                match provider
                    .search_event_locations(&email, calendar_id.as_deref(), &query)
                    .await
                {
                    Ok(uses) => uses,
                    Err(error) if error.is_unsupported() => Vec::new(),
                    Err(error) => {
                        eprintln!("Location search on a calendar failed: {error}");
                        Vec::new()
                    }
                }
            });
        }
    }
    let uses = futures::future::join_all(searches)
        .await
        .into_iter()
        .flatten()
        .collect();
    Ok(calendar::rank_locations(
        uses,
        &query,
        limits::MAX_LOCATION_SUGGESTIONS,
    ))
}

fn location_query_searchable(query: &str) -> bool {
    query.chars().count() >= limits::MIN_LOCATION_QUERY_CHARS
        && query.len() <= limits::MAX_LOCATION_QUERY_BYTES
}

/// Calendars to search, as provider selections: no explicit selection
/// searches the account's primary calendar (`None`), and an explicit one
/// searches each shown calendar except holiday feeds.
fn location_search_calendar_ids(
    selection: Option<Vec<String>>,
    _email: &str,
) -> Vec<Option<String>> {
    match selection {
        None => vec![None],
        Some(ids) => ids
            .into_iter()
            .filter(|id| !calendar::is_holiday_calendar(id))
            .map(Some)
            .collect(),
    }
}

#[tauri::command]
pub(crate) async fn update_calendar_response(
    account_id: String,
    calendar_id: String,
    event_id: String,
    response_status: String,
    state: State<'_, AppState>,
) -> AppResult<models::ScheduleEvent> {
    update_calendar_response_with(
        &state.auth_config,
        state.database.clone(),
        &account_id,
        &calendar_id,
        &event_id,
        &response_status,
    )
    .await
}

/// The recurrence lines of a series master, for the read-only summary in
/// the event editor. Empty when the series has no recurrence.
#[tauri::command]
pub(crate) async fn calendar_series_recurrence(
    account_id: String,
    calendar_id: String,
    series_id: String,
    state: State<'_, AppState>,
) -> AppResult<Vec<String>> {
    let provider = {
        let database = state.database.clone();
        let auth_config = state.auth_config.clone();
        let account_for_resolve = account_id.clone();
        run_database_task(
            move || -> AppResult<std::sync::Arc<dyn calendar::CalendarProvider>> {
                if !database
                    .list_calendar_accounts()?
                    .iter()
                    .any(|account| account.email == account_for_resolve)
                {
                    return Err("Calendar account is not connected".into());
                }
                Ok(resolve_calendar_provider(
                    &auth_config,
                    &database,
                    &account_for_resolve,
                )?)
            },
        )
        .await?
    };
    provider
        .fetch_series_recurrence(&calendar_id, &series_id)
        .await
        .map_err(AppError::from)
}

/// Finds an opened invitation on the connected calendars by its iCalendar
/// UID, so the user can RSVP to the copy their calendar already holds. Ok(None)
/// means every connected calendar was checked and none has it.
#[tauri::command]
pub(crate) async fn find_calendar_invitation(
    uid: String,
    state: State<'_, AppState>,
) -> AppResult<Option<models::ScheduleEvent>> {
    let uid = uid.trim();
    if uid.is_empty() || uid.len() > limits::MAX_CALENDAR_UID_BYTES {
        return Err("This invitation has no usable event ID".into());
    }
    let mut errors = Vec::new();
    let connected = connected_accounts_blocking(&state.auth_config, &state.database).await?;
    for account in connected {
        let provider =
            match resolve_provider_blocking(&state.auth_config, &state.database, &account.email)
                .await
            {
                Ok(provider) => provider,
                Err(error) if error.is_unsupported() => continue,
                Err(error) => {
                    errors.push(format!("{}: {error}", account.email));
                    continue;
                }
            };
        match provider.find_invitation(&account.email, uid).await {
            Ok(Some(event)) => return Ok(Some(event)),
            Ok(None) => {}
            Err(error) if error.is_unsupported() => {}
            Err(error) => errors.push(format!("{}: {error}", account.email)),
        }
    }
    if errors.is_empty() {
        Ok(None)
    } else {
        Err(errors.join("; ").into())
    }
}

#[cfg(test)]
mod meeting_availability_tests {
    use super::*;

    fn request() -> models::MeetingAvailabilityRequest {
        models::MeetingAvailabilityRequest {
            event_id: "event".into(),
            account_id: "me@example.com".into(),
            calendar_id: "primary".into(),
            attendees: vec!["guest@example.com".into()],
            range_start: "2099-09-21T00:00:00Z".into(),
            range_end: "2099-09-28T00:00:00Z".into(),
            preferences: models::AvailabilityPreferences {
                time_zone: "UTC".into(),
                working_windows: vec![],
                default_duration_minutes: 30,
                slot_increment_minutes: 15,
                drive_time_buffer_minutes: 0,
                minimum_notice_minutes: 60,
                meeting_break_minutes: 0,
                max_meetings_per_day: 0,
            },
        }
    }

    #[test]
    fn bounds_meeting_searches_and_rejects_invalid_input() {
        for hours in [167, 168, 169] {
            let mut value = request();
            value.range_end = (chrono::DateTime::parse_from_rfc3339(&value.range_start).unwrap()
                + chrono::Duration::hours(hours))
            .to_rfc3339();
            assert!(validate_meeting_availability(&value).is_ok());
        }
        let mut value = request();
        value.range_end = "2099-09-28T01:00:01Z".into();
        assert!(validate_meeting_availability(&value).is_err());
        for count in [99, 100, 101] {
            let mut value = request();
            value.attendees = vec!["guest@example.com".into(); count];
            assert_eq!(validate_meeting_availability(&value).is_ok(), count <= 100);
        }
        for (start, end) in [
            ("invalid", "2099-09-28T00:00:00Z"),
            ("2099-09-28T00:00:00Z", "2099-09-21T00:00:00Z"),
        ] {
            let mut value = request();
            value.range_start = start.into();
            value.range_end = end.into();
            assert!(validate_meeting_availability(&value).is_err());
        }
        let mut value = request();
        value.attendees = vec!["not-an-email".into()];
        assert!(validate_meeting_availability(&value).is_err());
        value = request();
        value.preferences.time_zone = "invalid".into();
        assert!(validate_meeting_availability(&value).is_err());
    }
}

fn validate_meeting_availability(request: &models::MeetingAvailabilityRequest) -> AppResult<()> {
    availability::validate_preferences(&request.preferences)?;
    validate_calendar_event_fields(
        "Meeting",
        "",
        &request.range_start,
        &request.range_end,
        false,
        &request.attendees,
    )?;
    let start = chrono::DateTime::parse_from_rfc3339(&request.range_start)
        .map_err(|error| error.to_string())?;
    let end = chrono::DateTime::parse_from_rfc3339(&request.range_end)
        .map_err(|error| error.to_string())?;
    // A displayed week may include an extra hour when daylight saving ends.
    if end - start > chrono::Duration::hours(7 * 24 + 1) {
        return Err("Check at most one week at a time".into());
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn meeting_availability(
    request: models::MeetingAvailabilityRequest,
    state: State<'_, AppState>,
) -> AppResult<models::MeetingAvailabilityResult> {
    validate_meeting_availability(&request)?;
    let email = writable_calendar_account(
        &state.auth_config,
        state.database.clone(),
        &request.account_id,
        &request.calendar_id,
    )
    .await?;
    let provider = resolve_provider_blocking(&state.auth_config, &state.database, &email).await?;
    provider
        .validate_rescheduling_event(&request.calendar_id, &request.event_id)
        .await?;
    let mut coverage = freebusy_coverage(
        &state.auth_config,
        state.database.clone(),
        &request.range_start,
        &request.range_end,
        &request.preferences.time_zone,
        request.preferences.drive_time_buffer_minutes,
    )
    .await?;
    // Always include the event's calendar, even when hidden in the main view.
    coverage.total += 1;
    if let Ok(result) = provider
        .fetch_freebusy(
            &email,
            Some(std::slice::from_ref(&request.calendar_id)),
            &request.range_start,
            &request.range_end,
            &request.preferences.time_zone,
            request.preferences.drive_time_buffer_minutes,
        )
        .await
    {
        coverage.checked += result.checked_calendar_count;
        coverage.busy.extend(result.busy);
    }
    let mut seen = HashSet::new();
    let emails: Vec<String> = request
        .attendees
        .iter()
        .map(|address| address.to_ascii_lowercase())
        .filter(|address| !address.eq_ignore_ascii_case(&email) && seen.insert(address.clone()))
        .collect();
    let guests = provider
        .fetch_guest_availability(
            &emails,
            &request.range_start,
            &request.range_end,
            &request.preferences.time_zone,
        )
        .await;
    let mut busy = coverage.busy.clone();
    for guest in &guests {
        busy.extend(guest.busy.clone());
    }
    let candidates = availability::find_candidates(
        &request.range_start,
        &request.range_end,
        &request.preferences,
        &busy,
        coverage.checked + guests.iter().filter(|guest| guest.checked).count(),
        coverage.total + guests.len(),
        Some(3),
    )?;
    Ok(models::MeetingAvailabilityResult {
        own: models::AttendeeAvailability {
            email,
            busy: coverage.busy,
            checked: coverage.checked == coverage.total,
        },
        guests,
        candidates,
    })
}

#[tauri::command]
pub(crate) async fn find_availability(
    request: FindAvailabilityRequest,
    state: State<'_, AppState>,
) -> AppResult<models::AvailabilityResult> {
    find_availability_with(&state.auth_config, state.database.clone(), request).await
}

/// Asks to release a conversation's offered-time holds.
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ReleaseOfferedHoldsRequest {
    /// The local conversation the holds belong to.
    pub thread_id: String,
    /// Only these holds; all of the conversation's when absent.
    #[serde(default)]
    pub hold_ids: Option<Vec<String>>,
    /// `booked` or `manual`.
    pub reason: String,
    /// For a booking: the event now on the calendar.
    #[serde(default)]
    pub event: Option<crate::db::offered_holds::HoldConflict>,
}

/// The conversation's active offered-time holds, earliest first. Lapsed holds
/// are pruned first, so they never show.
#[tauri::command]
pub(crate) async fn list_offered_holds(
    thread_id: String,
    state: State<'_, AppState>,
) -> AppResult<Vec<crate::db::offered_holds::OfferedTimeHold>> {
    let database = state.database.clone();
    crate::run_database_task(move || {
        database.prune_offered_holds(chrono::Utc::now())?;
        database.conversation_offered_holds(&thread_id)
    })
    .await
}

/// Releases a conversation's holds and returns the ones released.
#[tauri::command]
pub(crate) async fn release_offered_holds(
    request: ReleaseOfferedHoldsRequest,
    state: State<'_, AppState>,
) -> AppResult<Vec<crate::db::offered_holds::OfferedTimeHold>> {
    let database = state.database.clone();
    crate::run_database_task(move || {
        database.release_offered_holds(
            &request.thread_id,
            request.hold_ids.as_deref(),
            &request.reason,
            request.event.as_ref(),
        )
    })
    .await
}

#[tauri::command]
pub(crate) async fn check_proposed_times(
    request: crate::proposed_times::CheckProposedTimesRequest,
    state: State<'_, AppState>,
) -> AppResult<Vec<crate::proposed_times::CheckedProposedTime>> {
    use crate::proposed_times::*;
    validate_times(&request.times)?;
    availability::validate_preferences(&request.preferences)?;
    request
        .assumed_time_zone
        .parse::<chrono_tz::Tz>()
        .map_err(|_| "Unknown assumed timezone")?;
    let now = chrono::Utc::now();
    let mut rows: Vec<_> = request
        .times
        .iter()
        .map(|time| {
            // An exact time wins; a date with no time is checked as a whole
            // day against the profile's hours in its own zone.
            if time.local_start.is_some() {
                match resolve(time, &request.assumed_time_zone, now) {
                    Ok((start, end)) => CheckedProposedTime {
                        outside_working_hours: outside_hours(&start, &end, &request.preferences),
                        start: Some(start),
                        end: Some(end),
                        issue: None,
                        check: None,
                        day: None,
                    },
                    Err(issue) => CheckedProposedTime {
                        start: None,
                        end: None,
                        issue: Some(issue),
                        outside_working_hours: false,
                        check: None,
                        day: None,
                    },
                }
            } else if time.local_date.is_some() {
                resolve_day(time, &request.preferences, now)
            } else {
                CheckedProposedTime {
                    start: None,
                    end: None,
                    issue: Some(unresolved_issue(time)),
                    outside_working_hours: false,
                    check: None,
                    day: None,
                }
            }
        })
        .collect();
    if let Some((start, end)) = read_range(
        &rows,
        request.in_person,
        request.preferences.drive_time_buffer_minutes,
    )? {
        let coverage = freebusy_coverage(
            &state.auth_config,
            state.database.clone(),
            &start,
            &end,
            &request.preferences.time_zone,
            request.preferences.drive_time_buffer_minutes,
        )
        .await?;
        check_resolved(
            &mut rows,
            &coverage.busy,
            coverage.checked,
            coverage.total,
            &coverage.unchecked,
            &coverage.errors,
        )?;
        check_days(
            &mut rows,
            &request.times,
            &request.preferences,
            &coverage.busy,
            coverage.checked,
            coverage.total,
            &coverage.unchecked,
            &coverage.errors,
            request.in_person,
            now,
        )?;
    }
    Ok(rows)
}

#[tauri::command]
pub(crate) async fn check_proposed_time(
    request: CheckProposedTimeRequest,
    state: State<'_, AppState>,
) -> AppResult<ProposedTimeCheck> {
    if request.time_zone.parse::<chrono_tz::Tz>().is_err() {
        return Err(format!("Unknown IANA timezone: {}", request.time_zone).into());
    }
    availability::buffered_range(
        &request.start,
        &request.end,
        request.drive_time_buffer_minutes,
    )?;
    let FreeBusyCoverage {
        busy,
        checked,
        total,
        unchecked,
        errors,
    } = freebusy_coverage(
        &state.auth_config,
        state.database.clone(),
        &request.start,
        &request.end,
        &request.time_zone,
        request.drive_time_buffer_minutes,
    )
    .await?;
    let padding =
        availability::meeting_padding(request.in_person, request.drive_time_buffer_minutes);
    let status = availability::check_time_padded(
        &request.start,
        &request.end,
        &busy,
        checked,
        total,
        padding,
    )?;
    let start = chrono::DateTime::parse_from_rfc3339(&request.start)
        .map_err(|_| "Proposed time must be RFC3339 timestamps".to_string())?
        .with_timezone(&chrono::Utc);
    let end = chrono::DateTime::parse_from_rfc3339(&request.end)
        .map_err(|_| "Proposed time must be RFC3339 timestamps".to_string())?
        .with_timezone(&chrono::Utc);
    let conflicts = busy
        .into_iter()
        .filter(|interval| {
            let Ok(interval_start) = chrono::DateTime::parse_from_rfc3339(&interval.start) else {
                return false;
            };
            let Ok(interval_end) = chrono::DateTime::parse_from_rfc3339(&interval.end) else {
                return false;
            };
            interval_start.with_timezone(&chrono::Utc) < end + padding
                && interval_end.with_timezone(&chrono::Utc) > start - padding
        })
        .collect();
    Ok(ProposedTimeCheck {
        status,
        conflicts,
        checked_calendar_count: checked,
        total_calendar_count: total,
        unchecked_calendars: unchecked,
        errors,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn aggregation_keeps_good_calendars_and_names_each_failure_its_account() {
        use super::aggregate_calendar_options;
        use crate::models::{CalendarListFailure, CalendarOption};
        use crate::services::calendar::CalendarOptionsError;
        use crate::AppError;

        let good = CalendarOption {
            id: "primary".into(),
            account_id: "good@example.com".into(),
            name: "Good".into(),
            primary: true,
            selected: true,
            availability_selected: true,
            writable: true,
        };
        let listing = aggregate_calendar_options(vec![
            (
                "revoked@example.com".into(),
                Err(CalendarOptionsError::ReauthenticationRequired(
                    "invalid_grant".into(),
                )),
            ),
            ("good@example.com".into(), Ok(vec![good.clone()])),
            (
                "offline@example.com".into(),
                Err(CalendarOptionsError::Other(AppError::Message(
                    "calendar offline".into(),
                ))),
            ),
        ]);

        assert_eq!(listing.calendars, vec![good]);
        assert_eq!(
            listing.failures,
            vec![
                CalendarListFailure {
                    account_id: "revoked@example.com".into(),
                    message: "invalid_grant".into(),
                    needs_reconnect: true,
                },
                CalendarListFailure {
                    account_id: "offline@example.com".into(),
                    message: "calendar offline".into(),
                    needs_reconnect: false,
                },
            ]
        );
        // The wire shape the frontend reads.
        assert_eq!(
            serde_json::to_value(&listing.failures[0]).unwrap(),
            serde_json::json!({
                "accountId": "revoked@example.com",
                "message": "invalid_grant",
                "needsReconnect": true,
            })
        );
    }

    #[test]
    fn location_search_needs_three_characters_and_bounds_long_text() {
        use super::location_query_searchable;
        assert!(!location_query_searchable("al"));
        assert!(location_query_searchable("all"));
        // Characters, not bytes, decide the minimum.
        assert!(location_query_searchable("日本語"));
        let limit = crate::limits::MAX_LOCATION_QUERY_BYTES;
        assert!(location_query_searchable(&"a".repeat(limit)));
        assert!(!location_query_searchable(&"a".repeat(limit + 1)));
    }

    #[test]
    fn location_search_uses_shown_calendars_or_the_primary_and_never_holiday_feeds() {
        use super::location_search_calendar_ids;
        assert_eq!(
            location_search_calendar_ids(None, "you@example.com"),
            vec![None]
        );
        assert_eq!(
            location_search_calendar_ids(
                Some(vec![
                    "you@example.com".into(),
                    "team@group.calendar.google.com".into(),
                    "en.usa#holiday@group.v.calendar.google.com".into(),
                ]),
                "you@example.com"
            ),
            vec![
                Some("you@example.com".into()),
                Some("team@group.calendar.google.com".into())
            ]
        );
        assert!(location_search_calendar_ids(Some(Vec::new()), "you@example.com").is_empty());
    }

    fn calendar_account(
        email: &str,
        oauth_client_id: Option<&str>,
    ) -> crate::models::CalendarAccount {
        calendar_account_with_provider(email, "google", oauth_client_id)
    }

    fn calendar_account_with_provider(
        email: &str,
        provider: &str,
        oauth_client_id: Option<&str>,
    ) -> crate::models::CalendarAccount {
        crate::models::CalendarAccount {
            email: email.into(),
            connected_at: "2026-12-20T00:00:00Z".into(),
            status: "connected".into(),
            sort_order: 0,
            provider: provider.into(),
            oauth_client_id: oauth_client_id.map(str::to_owned),
            oauth_client_name: oauth_client_id.map(|_| "OpenArc - ThreeStrands".to_string()),
            oauth_client_missing: false,
        }
    }

    fn bundled_and_org_auth_config() -> crate::auth::AuthConfig {
        let bundled = crate::auth::OAuthApp::google_with_credentials(
            "bundled-cal.apps.googleusercontent.com".into(),
            "bundled-secret".into(),
        )
        .unwrap();
        let org = crate::auth::OAuthApp::google_with_credentials(
            "org-cal.apps.googleusercontent.com".into(),
            "org-secret".into(),
        )
        .unwrap();
        crate::auth::AuthConfig::with_clients_for_test(Some(bundled), None, vec![org])
    }

    #[test]
    fn validates_calendar_oauth_client_by_email_domain() {
        let config = bundled_and_org_auth_config();
        assert!(super::validate_calendar_client_for_email("user@gmail.com", None, &config).is_ok());
        assert!(super::validate_calendar_client_for_email(
            "user@gmail.com",
            Some("bundled-cal.apps.googleusercontent.com"),
            &config
        )
        .is_ok());
        assert!(super::validate_calendar_client_for_email(
            "user@gmail.com",
            Some("org-cal.apps.googleusercontent.com"),
            &config
        )
        .is_err());
        assert!(super::validate_calendar_client_for_email(
            "user@googlemail.com",
            Some("org-cal.apps.googleusercontent.com"),
            &config
        )
        .is_err());
        assert!(
            super::validate_calendar_client_for_email("joelreed@openarc.net", None, &config)
                .is_ok()
        );
        assert!(super::validate_calendar_client_for_email(
            "joelreed@openarc.net",
            Some("org-cal.apps.googleusercontent.com"),
            &config
        )
        .is_ok());
    }

    #[test]
    fn resolves_calendar_reconnect_target_for_gmail_and_workspace() {
        let config = bundled_and_org_auth_config();

        // Public Gmail cannot reconnect with an org client.
        assert!(super::resolve_calendar_reconnect_target(
            "user@gmail.com",
            None,
            Some("org-cal.apps.googleusercontent.com"),
            None,
            &config
        )
        .is_err());

        // Legacy public Gmail row bound to an org client migrates back to default.
        assert_eq!(
            super::resolve_calendar_reconnect_target(
                "user@gmail.com",
                Some("org-cal.apps.googleusercontent.com"),
                None,
                None,
                &config
            )
            .unwrap(),
            (None, true)
        );
        assert_eq!(
            super::resolve_calendar_reconnect_target("user@gmail.com", None, None, None, &config)
                .unwrap(),
            (None, false)
        );

        // Workspace accounts can keep current client, switch to default, or switch to an org client.
        assert_eq!(
            super::resolve_calendar_reconnect_target(
                "joelreed@openarc.net",
                Some("org-cal.apps.googleusercontent.com"),
                None,
                None,
                &config
            )
            .unwrap(),
            (Some("org-cal.apps.googleusercontent.com".into()), false)
        );
        assert_eq!(
            super::resolve_calendar_reconnect_target(
                "joelreed@openarc.net",
                Some("org-cal.apps.googleusercontent.com"),
                None,
                Some(true),
                &config
            )
            .unwrap(),
            (None, true)
        );
        assert_eq!(
            super::resolve_calendar_reconnect_target(
                "joelreed@openarc.net",
                None,
                Some("org-cal.apps.googleusercontent.com"),
                None,
                &config
            )
            .unwrap(),
            (Some("org-cal.apps.googleusercontent.com".into()), true)
        );
    }

    #[test]
    fn annotates_calendar_accounts_for_default_and_missing_clients() {
        let with_bundled = bundled_and_org_auth_config();
        let mut accounts = vec![
            calendar_account("user@gmail.com", None),
            calendar_account(
                "legacy@gmail.com",
                Some("org-cal.apps.googleusercontent.com"),
            ),
            calendar_account("joelreed@openarc.net", None),
            calendar_account(
                "missing@openarc.net",
                Some("gone-org.apps.googleusercontent.com"),
            ),
        ];
        super::annotate_calendar_accounts(&mut accounts, &with_bundled);

        assert!(!accounts[0].oauth_client_missing);
        assert_eq!(
            accounts[0].oauth_client_name.as_deref(),
            Some(super::DEFAULT_CALENDAR_CLIENT_NAME)
        );

        assert!(!accounts[1].oauth_client_missing);
        assert_eq!(accounts[1].status, "needs_reauth");
        assert_eq!(
            accounts[1].oauth_client_name.as_deref(),
            Some(super::DEFAULT_CALENDAR_CLIENT_NAME)
        );

        assert!(!accounts[2].oauth_client_missing);
        assert_eq!(
            accounts[2].oauth_client_name.as_deref(),
            Some(super::DEFAULT_CALENDAR_CLIENT_NAME)
        );

        assert!(accounts[3].oauth_client_missing);
        assert_eq!(accounts[3].status, "needs_reauth");

        let no_default = crate::auth::AuthConfig::default();
        let mut gmail_only = vec![calendar_account("user@gmail.com", None)];
        super::annotate_calendar_accounts(&mut gmail_only, &no_default);
        assert!(gmail_only[0].oauth_client_missing);
        assert_eq!(gmail_only[0].status, "needs_reauth");
        assert_eq!(gmail_only[0].oauth_client_name, None);
    }

    #[test]
    fn annotates_microsoft_calendar_accounts_by_client() {
        let bundled = crate::auth::AuthConfig::microsoft_for_test();
        let org = crate::auth::AuthConfig::with_microsoft_clients_for_test(
            None,
            vec![crate::auth::OAuthApp::microsoft_for_test(
                "org-microsoft-client",
            )],
        );

        // Bundled default: no client binding resolves to the default app
        // and takes the built-in name.
        let mut bundled_account = vec![calendar_account_with_provider(
            "user@outlook.com",
            "microsoft",
            None,
        )];
        super::annotate_calendar_accounts(&mut bundled_account, &bundled);
        assert!(!bundled_account[0].oauth_client_missing);
        assert_eq!(
            bundled_account[0].oauth_client_name.as_deref(),
            Some(super::DEFAULT_CALENDAR_CLIENT_NAME)
        );

        // Org client: recognized, and the catalog-resolved name stands.
        let mut org_account = vec![calendar_account_with_provider(
            "user@contoso.com",
            "microsoft",
            Some("org-microsoft-client"),
        )];
        super::annotate_calendar_accounts(&mut org_account, &org);
        assert!(!org_account[0].oauth_client_missing);
        assert_eq!(
            org_account[0].oauth_client_name.as_deref(),
            Some("OpenArc - ThreeStrands")
        );

        // Unknown client: missing, whatever the address.
        let mut missing = vec![calendar_account_with_provider(
            "user@contoso.com",
            "microsoft",
            Some("gone-client"),
        )];
        super::annotate_calendar_accounts(&mut missing, &bundled);
        assert!(missing[0].oauth_client_missing);
        assert_eq!(missing[0].status, "needs_reauth");

        // @gmail.com carries no restriction for Microsoft accounts: an
        // org client on a Gmail-shaped address is neither missing nor
        // renamed to the default.
        let mut gmail_microsoft = vec![calendar_account_with_provider(
            "user@gmail.com",
            "microsoft",
            Some("org-microsoft-client"),
        )];
        super::annotate_calendar_accounts(&mut gmail_microsoft, &org);
        assert!(!gmail_microsoft[0].oauth_client_missing);
        assert_eq!(
            gmail_microsoft[0].oauth_client_name.as_deref(),
            Some("OpenArc - ThreeStrands")
        );

        // An unknown provider always needs re-authentication.
        let mut unknown = vec![calendar_account_with_provider(
            "user@example.com",
            "exchange",
            None,
        )];
        super::annotate_calendar_accounts(&mut unknown, &bundled);
        assert!(unknown[0].oauth_client_missing);
        assert_eq!(unknown[0].status, "needs_reauth");
    }

    #[test]
    fn only_google_calendar_accounts_revoke_a_google_grant_on_removal() {
        // Both removal commands gate their revoke_google_grant call on
        // this predicate, so a Microsoft (or provider-less) account can
        // never trigger Google revocation.
        assert!(super::should_revoke_google_calendar_grant(Some(
            crate::models::CalendarProviderKind::Google
        )));
        assert!(!super::should_revoke_google_calendar_grant(Some(
            crate::models::CalendarProviderKind::Microsoft
        )));
        assert!(!super::should_revoke_google_calendar_grant(None));
    }

    #[test]
    fn disconnect_credential_dispatches_by_provider_and_falls_back_for_missing_provider() {
        let microsoft_only = crate::auth::AuthConfig::microsoft_for_test();
        let google_only = crate::auth::AuthConfig::google_for_test();

        // Microsoft resolves against the Microsoft app even with no Google config.
        let ms = super::calendar_credential_for_disconnect(
            &microsoft_only,
            "user@outlook.com",
            Some(crate::models::CalendarProviderKind::Microsoft),
            None,
        )
        .expect("microsoft calendar credential should resolve");
        assert!(ms.key().contains("user@outlook.com"));

        // Google fails cleanly on a Microsoft-only config (falling back to
        // direct Calendar keychain deletion in disconnect_calendar_credential).
        assert!(super::calendar_credential_for_disconnect(
            &microsoft_only,
            "user@gmail.com",
            Some(crate::models::CalendarProviderKind::Google),
            None,
        )
        .is_err());
        assert!(super::calendar_credential_for_disconnect(
            &microsoft_only,
            "user@example.com",
            None,
            None,
        )
        .is_err());

        // Missing provider keeps the Google path when Google is configured.
        assert!(super::calendar_credential_for_disconnect(
            &google_only,
            "user@gmail.com",
            None,
            None,
        )
        .is_ok());
    }

    #[test]
    fn pending_calendar_auth_dispatches_by_provider() {
        use crate::models::CalendarProviderKind;

        // Google: bundled default and the imported org client both resolve;
        // an unknown client is refused.
        let google_cfg = bundled_and_org_auth_config();
        assert!(super::pending_calendar_auth_for_provider(
            &google_cfg,
            CalendarProviderKind::Google,
            None,
        )
        .is_ok());
        assert!(super::pending_calendar_auth_for_provider(
            &google_cfg,
            CalendarProviderKind::Google,
            Some("org-cal.apps.googleusercontent.com"),
        )
        .is_ok());
        assert!(super::pending_calendar_auth_for_provider(
            &google_cfg,
            CalendarProviderKind::Google,
            Some("gone.apps.googleusercontent.com"),
        )
        .is_err());

        // Microsoft: the bundled Entra client resolves with no binding or
        // its own ID; an unknown ID is refused, and with no bundled client
        // only a saved org client resolves.
        let microsoft_cfg = crate::auth::AuthConfig::microsoft_for_test();
        assert!(super::pending_calendar_auth_for_provider(
            &microsoft_cfg,
            CalendarProviderKind::Microsoft,
            None,
        )
        .is_ok());
        assert!(super::pending_calendar_auth_for_provider(
            &microsoft_cfg,
            CalendarProviderKind::Microsoft,
            Some("test-microsoft-client-id"),
        )
        .is_ok());
        assert!(super::pending_calendar_auth_for_provider(
            &microsoft_cfg,
            CalendarProviderKind::Microsoft,
            Some("gone-client"),
        )
        .is_err());
        let microsoft_org_cfg = crate::auth::AuthConfig::with_microsoft_clients_for_test(
            None,
            vec![crate::auth::OAuthApp::microsoft_for_test(
                "org-microsoft-client",
            )],
        );
        assert!(super::pending_calendar_auth_for_provider(
            &microsoft_org_cfg,
            CalendarProviderKind::Microsoft,
            Some("org-microsoft-client"),
        )
        .is_ok());
        assert!(super::pending_calendar_auth_for_provider(
            &microsoft_org_cfg,
            CalendarProviderKind::Microsoft,
            None,
        )
        .is_err());
    }

    #[test]
    fn calendar_auth_dispatches_by_provider() {
        use crate::models::CalendarProviderKind;

        let google_cfg = bundled_and_org_auth_config();
        let google = super::calendar_auth_for_provider(
            &google_cfg,
            CalendarProviderKind::Google,
            "joelreed@openarc.net",
            None,
        )
        .expect("bundled Google calendar credential should resolve");
        assert!(google.key().contains("joelreed@openarc.net"));
        assert!(super::calendar_auth_for_provider(
            &google_cfg,
            CalendarProviderKind::Google,
            "joelreed@openarc.net",
            Some("org-cal.apps.googleusercontent.com"),
        )
        .is_ok());
        assert!(super::calendar_auth_for_provider(
            &google_cfg,
            CalendarProviderKind::Google,
            "joelreed@openarc.net",
            Some("gone.apps.googleusercontent.com"),
        )
        .is_err());

        let microsoft_cfg = crate::auth::AuthConfig::microsoft_for_test();
        let microsoft = super::calendar_auth_for_provider(
            &microsoft_cfg,
            CalendarProviderKind::Microsoft,
            "user@outlook.com",
            None,
        )
        .expect("bundled Microsoft calendar credential should resolve");
        assert!(microsoft.key().contains("user@outlook.com"));
        let microsoft_org_cfg = crate::auth::AuthConfig::with_microsoft_clients_for_test(
            None,
            vec![crate::auth::OAuthApp::microsoft_for_test(
                "org-microsoft-client",
            )],
        );
        assert!(super::calendar_auth_for_provider(
            &microsoft_org_cfg,
            CalendarProviderKind::Microsoft,
            "user@contoso.com",
            Some("org-microsoft-client"),
        )
        .is_ok());
        assert!(super::calendar_auth_for_provider(
            &microsoft_cfg,
            CalendarProviderKind::Microsoft,
            "user@outlook.com",
            Some("gone-client"),
        )
        .is_err());
    }

    #[test]
    fn resolves_microsoft_reconnect_target_without_the_gmail_rule() {
        use crate::models::CalendarProviderKind;

        let config = bundled_and_org_auth_config();
        let microsoft = CalendarProviderKind::Microsoft;

        // Keep the current client when nothing is requested.
        assert_eq!(
            super::resolve_calendar_reconnect_target_for_provider(
                microsoft,
                "user@contoso.com",
                Some("org-microsoft-client"),
                None,
                None,
                &config,
            )
            .unwrap(),
            (Some("org-microsoft-client".into()), false)
        );
        // Switch to an organization client.
        assert_eq!(
            super::resolve_calendar_reconnect_target_for_provider(
                microsoft,
                "user@contoso.com",
                None,
                Some("org-microsoft-client"),
                None,
                &config,
            )
            .unwrap(),
            (Some("org-microsoft-client".into()), true)
        );
        // Switch back to the built-in default.
        assert_eq!(
            super::resolve_calendar_reconnect_target_for_provider(
                microsoft,
                "user@contoso.com",
                Some("org-microsoft-client"),
                None,
                Some(true),
                &config,
            )
            .unwrap(),
            (None, true)
        );
        // A @gmail.com address is allowed for Microsoft...
        assert_eq!(
            super::resolve_calendar_reconnect_target_for_provider(
                microsoft,
                "user@gmail.com",
                None,
                Some("org-microsoft-client"),
                None,
                &config,
            )
            .unwrap(),
            (Some("org-microsoft-client".into()), true)
        );
        // ...but still rejected for Google.
        assert!(super::resolve_calendar_reconnect_target_for_provider(
            CalendarProviderKind::Google,
            "user@gmail.com",
            None,
            Some("org-cal.apps.googleusercontent.com"),
            None,
            &config,
        )
        .is_err());
    }

    #[test]
    fn empty_calendar_listing_allows_a_microsoft_only_oauth_setup() {
        let microsoft_only = crate::auth::AuthConfig::microsoft_for_test();
        assert!(!super::requires_calendar_oauth_setup(0, &microsoft_only));
        let google_only = crate::auth::AuthConfig::google_for_test();
        assert!(!super::requires_calendar_oauth_setup(0, &google_only));
        let unconfigured = crate::auth::AuthConfig::default();
        assert!(super::requires_calendar_oauth_setup(0, &unconfigured));
        // A connected account needs no setup check either way.
        assert!(!super::requires_calendar_oauth_setup(1, &unconfigured));
    }
}
