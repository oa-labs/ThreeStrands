//! Tauri command wrappers and hourly cleanup task around
//! [`threestrands_core::attachment_sharing`].

use chrono::Utc;
use tauri::{Manager, State};

pub use threestrands_core::attachment_sharing::*;

use crate::{run_database_task, AppError, AppResult, AppState};

async fn cleanup_once(state: &AppState) -> AppResult<CleanupOutcome> {
    let _guard = state.note_publishing_lock.lock().await;
    let loaded = load_destination_async(&state.database).await?;
    let transport = loaded
        .as_ref()
        .and_then(|loaded| transport_for_loaded(loaded).ok());
    Ok(cleanup_expired(&state.database, transport.as_ref(), Utc::now()).await)
}

/// Deletes expired stored copies on launch and then hourly, following
/// the other background loops in `lib.rs`. The first pass runs as soon
/// as `AppState` is available.
pub(crate) fn spawn_shared_link_cleanup(handle: tauri::AppHandle) {
    tokio::spawn(async move {
        loop {
            if let Some(state) = handle.try_state::<AppState>() {
                match cleanup_once(&state).await {
                    Ok(outcome) => {
                        if outcome.deleted > 0 || outcome.purged > 0 {
                            log::info!(
                                target: "attachment_sharing",
                                "shared link cleanup deleted {} expired cop{} and purged {} old row{}",
                                outcome.deleted,
                                if outcome.deleted == 1 { "y" } else { "ies" },
                                outcome.purged,
                                if outcome.purged == 1 { "" } else { "s" }
                            );
                        }
                        if outcome.pending > 0 {
                            log::warn!(
                                target: "attachment_sharing",
                                "shared link cleanup left {} expired cop{} for the next run",
                                outcome.pending,
                                if outcome.pending == 1 { "y" } else { "ies" }
                            );
                        }
                    }
                    Err(error) => {
                        log::warn!(
                            target: "attachment_sharing",
                            "shared link cleanup failed: {error}"
                        );
                    }
                }
            }
            tokio::time::sleep(CLEANUP_INTERVAL).await;
        }
    });
}

#[tauri::command]
pub(crate) async fn attachment_sharing_status(
    state: State<'_, AppState>,
) -> AppResult<SharingStatus> {
    let loaded = load_destination_async(&state.database).await?;
    Ok(match readiness(loaded.as_ref()) {
        Readiness::Unconfigured => SharingStatus {
            state: "unconfigured",
            message: None,
        },
        Readiness::Unsupported(message) => SharingStatus {
            state: "unsupported",
            message: Some(message),
        },
        Readiness::CredentialsFailed(message) | Readiness::Failed(message) => SharingStatus {
            state: "failed",
            message: Some(message),
        },
        Readiness::Unchecked => SharingStatus {
            state: "unchecked",
            message: None,
        },
        Readiness::Ready => SharingStatus {
            state: "ready",
            message: None,
        },
    })
}

#[tauri::command]
pub(crate) async fn share_attachment(
    message_id: String,
    attachment_id: String,
    state: State<'_, AppState>,
) -> AppResult<SharedLink> {
    let _guard = state.note_publishing_lock.lock().await;
    let (filename, _, bytes) = crate::services::load_attachment(
        state.database.clone(),
        &state.correspondence,
        &message_id,
        &attachment_id,
    )
    .await?;
    let loaded = load_destination_async(&state.database)
        .await?
        .ok_or_else(|| AppError::message(UNCONFIGURED_MESSAGE))?;
    refuse_unsupported_destination(&loaded)?;
    let transport = transport_for_loaded(&loaded)?;
    let identity =
        privacy_identity(&loaded).ok_or_else(|| AppError::message(CREDENTIALS_MESSAGE))?;
    share_bytes(
        &state.database,
        &transport,
        &identity,
        &loaded.privacy,
        &message_id,
        &attachment_id,
        &filename,
        &bytes,
        Utc::now(),
    )
    .await
}

#[tauri::command]
pub(crate) async fn reissue_share_link(
    id: String,
    days: Option<u32>,
    state: State<'_, AppState>,
) -> AppResult<SharedLink> {
    let _guard = state.note_publishing_lock.lock().await;
    let loaded = load_destination_async(&state.database)
        .await?
        .ok_or_else(|| AppError::message(UNCONFIGURED_MESSAGE))?;
    let transport = transport_for_loaded(&loaded)?;
    let download_name = recorded_download_name(&loaded);
    reissue_with_transport(
        &state.database,
        &transport,
        &id,
        days,
        download_name,
        Utc::now(),
    )
    .await
}

#[tauri::command]
pub(crate) async fn stop_sharing(id: String, state: State<'_, AppState>) -> AppResult<()> {
    let _guard = state.note_publishing_lock.lock().await;
    let database = state.database.clone();
    let stop_id = id.clone();
    let existing = run_database_task(move || database.shared_link(&stop_id)).await?;
    match existing {
        None => return Ok(()),
        Some(row) if row.deleted_at.is_some() => return Ok(()),
        Some(_) => {}
    }
    let loaded = match load_destination_async(&state.database).await? {
        Some(loaded) => loaded,
        None => {
            return Err(AppError::message(
                "The publishing destination is missing, so the stored copy can't be deleted from storage.",
            ));
        }
    };
    let transport = transport_for_loaded(&loaded)?;
    stop_with_transport(&state.database, &transport, &id, Utc::now()).await?;
    Ok(())
}

#[tauri::command]
pub(crate) async fn list_shared_links(
    state: State<'_, AppState>,
) -> AppResult<Vec<SharedLinkSummary>> {
    let database = state.database.clone();
    let retained_after = rfc3339(minus_days(Utc::now(), DELETED_ROW_RETENTION_DAYS));
    run_database_task(move || -> AppResult<Vec<SharedLinkSummary>> {
        Ok(database
            .list_shared_links(&retained_after)?
            .iter()
            .map(SharedLinkSummary::from_row)
            .collect())
    })
    .await
}
