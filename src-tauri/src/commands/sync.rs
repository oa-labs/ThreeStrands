//! Mail sync status and on-demand sync.

use std::collections::HashSet;

use crate::models::SyncStatus;
use tauri::State;

use crate::db;
use crate::{
    combined_sync_status, database_result, log_failure, resolve_account, run_database_task,
    AppError, AppResult, AppState,
};

#[tauri::command]
pub(crate) async fn sync_status(state: State<'_, AppState>) -> AppResult<SyncStatus> {
    let database = state.database.clone();
    run_database_task(move || combined_sync_status(database.as_ref())).await
}

/// Tells startup which account the user is looking at. If that account is
/// still waiting for its staggered turn, it starts syncing now; otherwise
/// nothing happens.
#[tauri::command]
pub(crate) async fn prioritize_account(
    account_id: String,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let service =
        resolve_account(&state, Some(&account_id), |account| account.sync.clone()).await?;
    service.prioritize();
    Ok(())
}

#[tauri::command]
pub(crate) async fn retry_failed_mutations(state: State<'_, AppState>) -> AppResult<SyncStatus> {
    let database = state.database.clone();
    run_database_task(move || {
        database_result(database.retry_failed_mutations())?;
        combined_sync_status(database.as_ref())
    })
    .await
}

#[tauri::command]
pub(crate) async fn dismiss_sync_problems(state: State<'_, AppState>) -> AppResult<SyncStatus> {
    let database = state.database.clone();
    run_database_task(move || {
        database_result(database.dismiss_sync_problems())?;
        combined_sync_status(database.as_ref())
    })
    .await
}

/// `Some` only when this launch had to recover the local database (restored
/// from a backup, or recreated fresh) — see `db::open_with_recovery`. The
/// frontend uses this once at startup to explain a resync/empty inbox rather
/// than leaving it unexplained.
#[tauri::command]
pub(crate) fn recovery_status(state: State<'_, AppState>) -> Option<db::RecoveryOutcome> {
    state.recovery.clone()
}

#[tauri::command]
pub(crate) async fn sync_account(
    state: State<'_, AppState>,
    catch_up: Option<bool>,
    account_id: Option<String>,
) -> AppResult<SyncStatus> {
    log_failure(
        "refreshing account identity",
        state.correspondence.refresh_identity_if_unknown().await,
    );
    // A catch-up (the user returning to the window) skips an account synced
    // moments ago or still backing off from a refused sync. Both refresh and
    // catch-up share an Inbox check that is already in progress.
    let catch_up = catch_up.unwrap_or(false);
    // Hold the accounts lock only long enough to clone the services: checking
    // whether each is connected can read the keychain, which must not happen
    // under an async mutex or on an async worker.
    let candidates = {
        let accounts = state.accounts.lock().await;
        accounts
            .values()
            .map(|connected| connected.sync.clone())
            .collect::<Vec<_>>()
    };
    let mut services = Vec::new();
    for service in candidates {
        if !service.is_connected().await {
            continue;
        }
        // Report against the account's live key rather than the map key,
        // which is still the placeholder until the first identity refresh
        // rekeys it.
        let email = service.account_id();
        if account_id
            .as_ref()
            .is_none_or(|requested| requested == &email)
        {
            services.push((email, service));
        }
    }
    if services.is_empty() {
        return Err(match account_id {
            Some(account) => format!("{account} is not connected. Reconnect it before refreshing."),
            None => "No connected mail accounts are available to sync".to_string(),
        }
        .into());
    }

    // Each account publishes its changes as its Inbox check finishes.
    // Start all requested accounts concurrently.
    let mut tasks = tokio::task::JoinSet::new();
    for (email, service) in services {
        tasks.spawn(async move {
            let result = if catch_up {
                service.sync_if_stale().await
            } else {
                service.sync().await
            };
            (email, result)
        });
    }
    let mut task_errors = Vec::new();
    while let Some(result) = tasks.join_next().await {
        match result {
            Ok((email, Err(error))) => task_errors.push(format!("{email}: {error}")),
            Err(error) => {
                task_errors.push(format!("A mail sync task stopped unexpectedly: {error}"))
            }
            Ok((_, Ok(_))) => {}
        }
    }

    let database = state.database.clone();
    let mut status = run_database_task(move || combined_sync_status(database.as_ref())).await?;
    if !task_errors.is_empty() {
        let mut errors = status.error.take().into_iter().collect::<Vec<_>>();
        errors.extend(task_errors);
        let mut seen = HashSet::new();
        errors.retain(|error| seen.insert(error.clone()));
        status.error = Some(errors.join("\n"));
        status.state = "error";
    }
    Ok(status)
}

#[tauri::command]
pub(crate) async fn flush_pending_mutations(state: State<'_, AppState>) -> AppResult<SyncStatus> {
    let database = state.database.clone();
    let primary =
        run_database_task(move || Ok::<_, AppError>(database.primary_account_id())).await?;
    match resolve_account(&state, Some(&primary), |account| account.sync.clone()).await {
        Ok(service) => service.flush_pending().await.map_err(AppError::from),
        Err(_) => {
            let database = state.database.clone();
            run_database_task(move || database.sync_status(&primary)).await
        }
    }
}
