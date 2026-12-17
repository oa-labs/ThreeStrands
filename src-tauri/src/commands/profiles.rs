//! IPC commands for **Settings → App Profiles**.

use std::path::Path;
use std::sync::atomic::Ordering;

use serde::Serialize;
use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;

use crate::profiles::{self, ProfileSummary, ProfilesSnapshot};
use crate::{log_failure, run_database_task, AppError, AppResult, AppState};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CreateProfileResult {
    pub created: ProfileSummary,
    pub snapshot: ProfilesSnapshot,
}

#[tauri::command]
pub(crate) async fn profiles_snapshot(state: State<'_, AppState>) -> AppResult<ProfilesSnapshot> {
    let active = state.active_profile.clone();
    run_database_task(move || profiles::snapshot(&active).map_err(AppError::message)).await
}

#[tauri::command]
pub(crate) async fn create_profile(
    name: String,
    custom_path: Option<String>,
    state: State<'_, AppState>,
) -> AppResult<CreateProfileResult> {
    let active = state.active_profile.clone();
    run_database_task(move || {
        let (created, snapshot) = profiles::create_profile(&active, &name, custom_path.as_deref())
            .map_err(AppError::message)?;
        Ok::<_, AppError>(CreateProfileResult { created, snapshot })
    })
    .await
}

#[tauri::command]
pub(crate) async fn choose_profile_directory(
    default_path: Option<String>,
) -> AppResult<Option<String>> {
    let mut dialog = rfd::AsyncFileDialog::new().set_title("Choose Profile Folder");
    if let Some(dir) = default_path
        .as_deref()
        .map(Path::new)
        .filter(|path| path.is_dir())
    {
        dialog = dialog.set_directory(dir);
    }
    Ok(dialog
        .pick_folder()
        .await
        .map(|folder| folder.path().to_string_lossy().into_owned()))
}

#[tauri::command]
pub(crate) async fn rename_profile(
    id: String,
    name: String,
    state: State<'_, AppState>,
) -> AppResult<ProfilesSnapshot> {
    let active = state.active_profile.clone();
    run_database_task(move || {
        profiles::rename_profile(&active, &id, &name).map_err(AppError::message)
    })
    .await
}

#[tauri::command]
pub(crate) async fn set_default_profile(
    id: String,
    state: State<'_, AppState>,
) -> AppResult<ProfilesSnapshot> {
    let active = state.active_profile.clone();
    run_database_task(move || {
        profiles::set_default_profile(&active, &id).map_err(AppError::message)
    })
    .await
}

#[tauri::command]
pub(crate) async fn delete_profile(
    id: String,
    delete_files: bool,
    state: State<'_, AppState>,
) -> AppResult<ProfilesSnapshot> {
    let active = state.active_profile.clone();
    run_database_task(move || {
        profiles::delete_profile(&active, &id, delete_files).map_err(AppError::message)
    })
    .await
}

#[tauri::command]
pub(crate) async fn launch_profile(
    id: String,
    switch_current: bool,
    app: AppHandle,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let active = state.active_profile.clone();
    if !active.is_custom_dir && active.id == id {
        return Err(AppError::message("This profile is already open."));
    }
    let args = run_database_task(move || {
        profiles::launch_args_for_profile(&active, &id).map_err(AppError::message)
    })
    .await?;

    profiles::spawn_profile_instance(args)
        .await
        .map_err(AppError::message)?;

    if switch_current {
        log_failure(
            "stopping delegated work before switching profile",
            state.agent_runner.shutdown().await,
        );
        state.exiting.store(true, Ordering::SeqCst);
        app.exit(0);
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn open_profile_folder(
    app: AppHandle,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let path = state.active_profile.data_dir.clone();
    run_database_task(move || {
        std::fs::create_dir_all(&path).map_err(|error| AppError::message(error.to_string()))?;
        app.opener()
            .open_path(path.to_string_lossy(), None::<&str>)
            .map_err(|error| AppError::message(error.to_string()))?;
        Ok::<_, AppError>(())
    })
    .await
}
