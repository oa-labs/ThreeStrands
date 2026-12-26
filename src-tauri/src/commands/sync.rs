//! Mail sync status and on-demand sync.

use crate::models::SyncStatus;
use tauri::State;

use crate::db;
use crate::{
    combined_sync_status, database_result, resolve_account, run_database_task, AppError, AppResult,
    AppState,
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
    // A catch-up (the user returning to the window) skips an account synced
    // moments ago or still backing off from a refused sync. Both refresh and
    // catch-up share an Inbox check that is already in progress.
    let filter_owned: Option<Vec<String>> = account_id
        .as_deref()
        .map(|account| vec![account.to_string()]);
    crate::services::sync::sync_accounts(
        state.database.clone(),
        &state.correspondence,
        filter_owned.as_deref(),
        None,
        catch_up.unwrap_or(false),
    )
    .await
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
