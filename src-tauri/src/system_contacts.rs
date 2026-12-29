//! Tauri command wrappers around [`threestrands_core::system_contacts`].

use tauri::{Emitter, State};

pub use threestrands_core::system_contacts::*;

#[tauri::command]
pub async fn system_contacts_status(
    state: State<'_, crate::AppState>,
) -> Result<SystemContactsStatus, String> {
    run(state.database.clone(), 0, None).await
}

#[tauri::command]
pub async fn discover_system_contacts(
    state: State<'_, crate::AppState>,
) -> Result<SystemContactsStatus, String> {
    run(state.database.clone(), 1, None).await
}

#[tauri::command]
pub async fn refresh_system_contacts(
    selected_sources: Option<Vec<String>>,
    state: State<'_, crate::AppState>,
    app: tauri::AppHandle,
) -> Result<SystemContactsStatus, String> {
    let result = run(state.database.clone(), 2, selected_sources).await;
    let _ = app.emit("system-contacts-changed", ());
    result
}
