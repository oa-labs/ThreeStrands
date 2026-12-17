//! IPC commands and startup bootstrap for SQLite-backed frontend preferences.

use std::collections::BTreeMap;

use serde::Serialize;
use tauri::State;

use crate::db::client_storage::{ClientStorageSnapshot, ClientStorageUpdate};
use crate::{run_database_task, AppResult, AppState};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct BootstrapPayload<'a> {
    entries: &'a BTreeMap<String, String>,
    migrated: bool,
    allow_legacy_migration: bool,
}

/// Builds the initialization script injected before any module script runs in
/// the WebView so preferences (`theme`, `fontFamily`, layout) are available
/// synchronously on first paint.
pub(crate) fn bootstrap_script(
    snapshot: &ClientStorageSnapshot,
    allow_legacy_migration: bool,
) -> Result<String, serde_json::Error> {
    let payload = BootstrapPayload {
        entries: &snapshot.entries,
        migrated: snapshot.migrated,
        allow_legacy_migration,
    };
    let json = serde_json::to_string(&payload)?;
    let escaped = json
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029");
    Ok(format!("window.__THREESTRANDS_STORAGE__ = {escaped};"))
}

#[tauri::command]
pub(crate) async fn client_storage_load(
    state: State<'_, AppState>,
) -> AppResult<ClientStorageSnapshot> {
    let database = state.database.clone();
    run_database_task(move || database.load_client_storage()).await
}

#[tauri::command]
pub(crate) async fn client_storage_update(
    updates: Vec<ClientStorageUpdate>,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let database = state.database.clone();
    run_database_task(move || database.apply_client_storage_updates(&updates)).await
}

#[tauri::command]
pub(crate) async fn client_storage_migrate_legacy(
    entries: BTreeMap<String, String>,
    state: State<'_, AppState>,
) -> AppResult<bool> {
    let database = state.database.clone();
    run_database_task(move || database.migrate_legacy_client_storage(&entries)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bootstrap_script_escapes_script_breaking_characters() {
        let mut entries = BTreeMap::new();
        entries.insert(
            "threestrands.meetingSummaryInstructions".into(),
            "</script><script>alert('xss') & \"quotes\" \\ \u{2028}\u{2029}".into(),
        );
        let snapshot = ClientStorageSnapshot {
            entries,
            migrated: true,
        };
        let script = bootstrap_script(&snapshot, false).unwrap();
        assert!(script.starts_with("window.__THREESTRANDS_STORAGE__ = {"));
        assert!(script.ends_with("};"));
        assert!(!script.contains("</script>"));
        assert!(!script.contains('\u{2028}'));
        assert!(!script.contains('\u{2029}'));
        assert!(script.contains("\\u003c/script\\u003e"));
        assert!(script.contains("\\u0026"));
        assert!(script.contains("\\u2028"));
        assert!(script.contains("\\u2029"));
        assert!(script.contains("\"allowLegacyMigration\":false"));
        assert!(script.contains("\"migrated\":true"));
    }
}
