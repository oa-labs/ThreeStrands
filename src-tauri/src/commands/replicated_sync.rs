//! Cross-device (replicated) sync, enrollment, and synced preferences.

use tauri::State;

use crate::{enrollment, replicated_sync, s3_transport, sync_connectors};
use crate::{kick_replicated_sync, run_database_task, AppError, AppResult, AppState};

#[tauri::command]
pub(crate) async fn synced_preferences(
    state: State<'_, AppState>,
) -> AppResult<Option<serde_json::Value>> {
    let database = state.database.clone();
    run_database_task(move || database.synced_preferences()).await
}

/// The enabled-build gate several commands check before delegating to the
/// replicated-sync engine.
async fn require_replicated_sync_active(
    database: std::sync::Arc<crate::db::Database>,
) -> AppResult<()> {
    if !run_database_task(move || database.replicated_sync_active()).await? {
        return Err("Replicated sync is not enabled in this build".into());
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn update_synced_preferences(
    preferences: serde_json::Value,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let database = state.database.clone();
    if run_database_task(move || database.update_synced_preferences(preferences)).await? {
        kick_replicated_sync(&state);
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn replicated_sync_enabled(state: State<'_, AppState>) -> AppResult<bool> {
    let database = state.database.clone();
    run_database_task(move || database.replicated_sync_active()).await
}

#[tauri::command]
pub(crate) async fn replicated_sync_beta_enabled(state: State<'_, AppState>) -> AppResult<bool> {
    let database = state.database.clone();
    run_database_task(move || database.beta_features_enabled()).await
}

#[tauri::command]
pub(crate) async fn replicated_sync_set_beta_enabled(
    on: bool,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let database = state.database.clone();
    run_database_task(move || database.set_beta_features_enabled(on)).await?;
    kick_replicated_sync(&state);
    Ok(())
}

#[tauri::command]
pub(crate) async fn replicated_sync_status(
    state: State<'_, AppState>,
) -> AppResult<Vec<replicated_sync::ReplicatedSyncTransportStatus>> {
    state.replicated_sync.status().await.map_err(AppError::from)
}

#[tauri::command]
pub(crate) async fn replicated_sync_add_folder(
    state: State<'_, AppState>,
) -> AppResult<Option<replicated_sync::ReplicatedSyncTransportStatus>> {
    require_replicated_sync_active(state.database.clone()).await?;
    let Some(folder) = rfd::AsyncFileDialog::new()
        .set_title("Select a folder to sync through")
        .pick_folder()
        .await
    else {
        return Ok(None);
    };
    let instance_id = format!("folder-{}", uuid::Uuid::new_v4());
    let database = state.database.clone();
    let folder_path = folder.path().to_path_buf();
    let instance_id_for_insert = instance_id.clone();
    run_database_task(move || database.add_folder_transport(&instance_id_for_insert, &folder_path))
        .await?;
    kick_replicated_sync(&state);
    let statuses = state.replicated_sync.status().await?;
    Ok(statuses
        .into_iter()
        .find(|status| status.instance_id == instance_id))
}

#[tauri::command]
pub(crate) async fn replicated_sync_probe_s3(
    config: s3_transport::S3Config,
    credentials: s3_transport::S3Credentials,
    state: State<'_, AppState>,
) -> AppResult<replicated_sync::S3ConnectionTest> {
    require_replicated_sync_active(state.database.clone()).await?;
    state.replicated_sync.probe_s3(&config, &credentials).await
}

#[tauri::command]
pub(crate) async fn replicated_sync_add_s3(
    config: s3_transport::S3Config,
    credentials: s3_transport::S3Credentials,
    state: State<'_, AppState>,
) -> AppResult<Option<replicated_sync::ReplicatedSyncTransportStatus>> {
    require_replicated_sync_active(state.database.clone()).await?;
    let instance_id = format!("s3-{}", uuid::Uuid::new_v4());
    let database = state.database.clone();
    let instance_id_for_insert = instance_id.clone();
    run_database_task(move || {
        database.add_s3_transport(&instance_id_for_insert, &config, &credentials)
    })
    .await?;
    kick_replicated_sync(&state);
    let statuses = state.replicated_sync.status().await?;
    Ok(statuses
        .into_iter()
        .find(|status| status.instance_id == instance_id))
}

#[tauri::command]
pub(crate) async fn replicated_sync_update_connector(
    instance_id: String,
    label: Option<String>,
    credentials: Option<sync_connectors::ConnectorCredentials>,
    state: State<'_, AppState>,
) -> AppResult<Option<replicated_sync::ReplicatedSyncTransportStatus>> {
    require_replicated_sync_active(state.database.clone()).await?;
    let engine = state.replicated_sync.clone();
    let instance_id_for_update = instance_id.clone();
    run_database_task(move || {
        engine.update_connector(&instance_id_for_update, label.as_deref(), credentials)
    })
    .await?;
    kick_replicated_sync(&state);
    let statuses = state.replicated_sync.status().await?;
    Ok(statuses
        .into_iter()
        .find(|status| status.instance_id == instance_id))
}

#[tauri::command]
pub(crate) async fn replicated_sync_create_join_code(
    expires_in_hours: u32,
    connectors: Vec<enrollment::JoinCodeConnectorChoice>,
    state: State<'_, AppState>,
) -> AppResult<String> {
    require_replicated_sync_active(state.database.clone()).await?;
    state
        .replicated_sync
        .create_join_code(&connectors, expires_in_hours)
        .await
}

#[tauri::command]
pub(crate) async fn replicated_sync_list_join_codes(
    state: State<'_, AppState>,
) -> AppResult<Vec<enrollment::OutstandingJoinCode>> {
    let database = state.database.clone();
    run_database_task(move || database.outstanding_join_codes()).await
}

#[tauri::command]
pub(crate) async fn replicated_sync_cancel_join_code(
    invitation_cid: String,
    state: State<'_, AppState>,
) -> AppResult<()> {
    require_replicated_sync_active(state.database.clone()).await?;
    state
        .replicated_sync
        .cancel_join_code(&invitation_cid)
        .await
}

/// Parses pasted join code text without saving or contacting anything.
#[tauri::command]
pub(crate) fn replicated_sync_preview_join_code(
    code: String,
) -> AppResult<enrollment::JoinCodePreview> {
    Ok(enrollment::preview_join_code(
        &code,
        chrono::Utc::now().timestamp_millis(),
    )?)
}

/// Opens the native folder picker for a join code's shared-folder
/// connector. `None` if the user cancels.
#[tauri::command]
pub(crate) async fn replicated_sync_pick_join_folder() -> AppResult<Option<String>> {
    Ok(rfd::AsyncFileDialog::new()
        .set_title("Choose this device's copy of the shared sync folder")
        .pick_folder()
        .await
        .map(|folder| folder.path().to_string_lossy().into_owned()))
}

#[tauri::command]
pub(crate) async fn replicated_sync_join_with_code(
    code: String,
    folders: Vec<enrollment::JoinFolderChoice>,
    credentials: Vec<enrollment::JoinCredentialsChoice>,
    state: State<'_, AppState>,
) -> AppResult<()> {
    state
        .replicated_sync
        .join_with_code(&code, &folders, credentials)
        .await?;
    kick_replicated_sync(&state);
    Ok(())
}

#[tauri::command]
pub(crate) async fn replicated_sync_join_code_notices(
    state: State<'_, AppState>,
) -> AppResult<Vec<enrollment::JoinCodeNotice>> {
    let database = state.database.clone();
    run_database_task(move || database.join_code_notices()).await
}

#[tauri::command]
pub(crate) async fn replicated_sync_dismiss_join_code_notice(
    redemption_cid: String,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let database = state.database.clone();
    run_database_task(move || database.dismiss_join_code_notice(&redemption_cid)).await
}

#[tauri::command]
pub(crate) async fn replicated_sync_enrollment_status(
    state: State<'_, AppState>,
) -> AppResult<enrollment::EnrollmentStatus> {
    let database = state.database.clone();
    run_database_task(move || database.enrollment_status()).await
}

#[tauri::command]
pub(crate) async fn replicated_sync_pending_requests(
    state: State<'_, AppState>,
) -> AppResult<Vec<enrollment::IncomingEnrollmentRequest>> {
    let database = state.database.clone();
    run_database_task(move || database.pending_incoming_enrollment_requests()).await
}

#[tauri::command]
pub(crate) async fn replicated_sync_device_roster(
    state: State<'_, AppState>,
) -> AppResult<Vec<enrollment::DeviceRosterEntry>> {
    let database = state.database.clone();
    run_database_task(move || database.device_roster()).await
}

#[tauri::command]
pub(crate) async fn replicated_sync_begin_genesis(
    allow_existing_space: bool,
    state: State<'_, AppState>,
) -> AppResult<String> {
    let phrase = state
        .replicated_sync
        .begin_genesis(allow_existing_space)
        .await?;
    kick_replicated_sync(&state);
    Ok(phrase)
}

#[tauri::command]
pub(crate) async fn replicated_sync_inspect_space(
    state: State<'_, AppState>,
) -> AppResult<enrollment::SyncSpacePresence> {
    Ok(state.replicated_sync.inspect_sync_space().await)
}

#[tauri::command]
pub(crate) async fn replicated_sync_protocol_reset_notice(
    state: State<'_, AppState>,
) -> AppResult<bool> {
    let database = state.database.clone();
    run_database_task(move || database.protocol_reset_notice()).await
}

#[tauri::command]
pub(crate) async fn replicated_sync_dismiss_protocol_reset_notice(
    state: State<'_, AppState>,
) -> AppResult<()> {
    let database = state.database.clone();
    run_database_task(move || database.dismiss_protocol_reset_notice()).await
}

#[tauri::command]
pub(crate) async fn replicated_sync_request_enrollment(
    state: State<'_, AppState>,
) -> AppResult<String> {
    let fingerprint = state.replicated_sync.request_enrollment().await?;
    kick_replicated_sync(&state);
    Ok(fingerprint)
}

#[tauri::command]
pub(crate) async fn replicated_sync_approve_request(
    request_id: String,
    state: State<'_, AppState>,
) -> AppResult<()> {
    state
        .replicated_sync
        .approve_enrollment_request(&request_id)
        .await?;
    kick_replicated_sync(&state);
    Ok(())
}

#[tauri::command]
pub(crate) async fn replicated_sync_reject_request(
    request_id: String,
    state: State<'_, AppState>,
) -> AppResult<()> {
    state
        .replicated_sync
        .reject_enrollment_request(&request_id)
        .await?;
    kick_replicated_sync(&state);
    Ok(())
}

#[tauri::command]
pub(crate) async fn replicated_sync_confirm_enrollment(
    request_id: String,
    state: State<'_, AppState>,
) -> AppResult<()> {
    state
        .replicated_sync
        .confirm_enrollment(&request_id)
        .await?;
    kick_replicated_sync(&state);
    Ok(())
}

#[tauri::command]
pub(crate) async fn replicated_sync_rotate_epoch(
    revoke_device_id: Option<String>,
    state: State<'_, AppState>,
) -> AppResult<()> {
    state
        .replicated_sync
        .rotate_epoch(revoke_device_id.as_deref())
        .await
}

#[tauri::command]
pub(crate) async fn replicated_sync_set_device_label(
    device_id: String,
    label: String,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let database = state.database.clone();
    run_database_task(move || database.set_device_label(&device_id, &label)).await?;
    kick_replicated_sync(&state);
    Ok(())
}

#[tauri::command]
pub(crate) async fn replicated_sync_leave(state: State<'_, AppState>) -> AppResult<()> {
    state.replicated_sync.leave_sync_space().await
}

#[tauri::command]
pub(crate) fn replicated_sync_check_recovery_phrase(
    phrase: String,
) -> threestrands_sync_envelope::RecoveryPhraseCheck {
    threestrands_sync_envelope::check_recovery_phrase(&phrase)
}

#[tauri::command]
pub(crate) async fn replicated_sync_join_with_recovery_phrase(
    phrase: String,
    state: State<'_, AppState>,
) -> AppResult<()> {
    state
        .replicated_sync
        .join_with_recovery_phrase(&phrase)
        .await
}

#[tauri::command]
pub(crate) async fn replicated_sync_remove_transport(
    instance_id: String,
    delete_data: bool,
    state: State<'_, AppState>,
) -> AppResult<()> {
    if delete_data {
        let database = state.database.clone();
        let instance_id_for_lookup = instance_id.clone();
        let row = run_database_task(move || {
            Ok::<_, crate::db::DatabaseError>(
                database
                    .configured_transports()?
                    .into_iter()
                    .find(|row| row.instance_id == instance_id_for_lookup),
            )
        })
        .await?;
        if let Some(row) = row {
            if row
                .config()
                .is_some_and(|config| config.supports_delete_data())
            {
                if let Some(connector) = row.open_connector().await {
                    connector.delete_all_corpus_data().await?;
                }
            }
        }
    }
    let database = state.database.clone();
    run_database_task(move || database.remove_transport(&instance_id)).await
}

#[tauri::command]
pub(crate) async fn replicated_sync_now(state: State<'_, AppState>) -> AppResult<()> {
    state
        .replicated_sync
        .sync_once()
        .await
        .map_err(AppError::from)
}

#[tauri::command]
pub(crate) async fn replicated_sync_conflicts(
    state: State<'_, AppState>,
) -> AppResult<Vec<replicated_sync::FrontierConflict>> {
    let database = state.database.clone();
    run_database_task(move || database.list_frontier_conflicts()).await
}

#[tauri::command]
pub(crate) async fn replicated_sync_resolve_conflict(
    entity_type: String,
    entity_id: String,
    field: String,
    operation_id: String,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let entity_type: threestrands_sync_protocol::EntityType =
        entity_type.parse().map_err(|error: String| error)?;
    let database = state.database.clone();
    run_database_task(move || {
        database.resolve_frontier_conflict(entity_type, &entity_id, &field, &operation_id)
    })
    .await?;
    kick_replicated_sync(&state);
    Ok(())
}
