//! Device-local Google Desktop OAuth client import and management.
//!
//! `client_secret` and raw JSON bytes never cross IPC to the WebView: picking
//! a file parses it natively into `AppState::staged_oauth_client`, returns
//! only non-secret display metadata (`ParsedGoogleOAuthFile`), and persists the
//! secret directly into the OS keychain on save.

use tauri::State;
use tokio::io::AsyncReadExt;

use crate::db::google_oauth_clients::GoogleOAuthClientRecord;
use crate::google_oauth_json::{
    parse_desktop_client_json, ParsedDesktopOAuthClient, MAX_OAUTH_JSON_BYTES,
};
use crate::{AppError, AppResult, AppState};

#[derive(Default)]
pub(crate) struct StagedGoogleOAuthClient(
    pub(crate) std::sync::Mutex<Option<ParsedDesktopOAuthClient>>,
);

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GoogleOAuthClientSummary {
    pub client_id: String,
    pub display_name: String,
    pub project_id: Option<String>,
    pub created_at: String,
    pub secret_available: bool,
    pub mail_accounts: Vec<String>,
    pub calendar_accounts: Vec<String>,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ParsedGoogleOAuthFile {
    pub client_id: String,
    pub suggested_name: String,
    pub project_id: Option<String>,
    pub already_exists: bool,
}

fn summarize_record(
    state: &AppState,
    record: GoogleOAuthClientRecord,
) -> AppResult<GoogleOAuthClientSummary> {
    let (mail_accounts, calendar_accounts) = state
        .database
        .google_oauth_client_usage(&record.client_id)?;
    let secret_available = state.auth_config.has_imported_secret(&record.client_id);
    Ok(GoogleOAuthClientSummary {
        client_id: record.client_id,
        display_name: record.display_name,
        project_id: record.project_id,
        created_at: record.created_at,
        secret_available,
        mail_accounts,
        calendar_accounts,
    })
}

async fn read_bounded_oauth_json(path: &std::path::Path) -> AppResult<Vec<u8>> {
    let file = tokio::fs::File::open(path)
        .await
        .map_err(|error| AppError::message(format!("Could not open OAuth file: {error}")))?;
    let mut bytes = Vec::with_capacity(4096);
    file.take((MAX_OAUTH_JSON_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .await
        .map_err(|error| AppError::message(format!("Could not read OAuth file: {error}")))?;
    Ok(bytes)
}

#[tauri::command(async)]
pub(crate) fn list_google_oauth_clients(
    state: State<'_, AppState>,
) -> AppResult<Vec<GoogleOAuthClientSummary>> {
    let records = state.database.list_google_oauth_clients()?;
    let mut summaries = Vec::with_capacity(records.len());
    for record in records {
        summaries.push(summarize_record(&state, record)?);
    }
    Ok(summaries)
}

#[tauri::command]
pub(crate) async fn pick_google_oauth_client_file(
    state: State<'_, AppState>,
) -> AppResult<Option<ParsedGoogleOAuthFile>> {
    let Some(file) = rfd::AsyncFileDialog::new()
        .set_title("Import Google OAuth Client JSON")
        .add_filter("Google OAuth JSON", &["json"])
        .pick_file()
        .await
    else {
        return Ok(None);
    };
    let bytes = read_bounded_oauth_json(file.path()).await?;
    let parsed = parse_desktop_client_json(&bytes).map_err(AppError::message)?;
    let existing = state.database.get_google_oauth_client(&parsed.client_id)?;
    let suggested_name = existing
        .as_ref()
        .map(|record| record.display_name.clone())
        .unwrap_or_else(|| parsed.suggested_name.clone());
    let summary = ParsedGoogleOAuthFile {
        client_id: parsed.client_id.clone(),
        suggested_name,
        project_id: parsed.project_id.clone(),
        already_exists: existing.is_some(),
    };
    *state.staged_oauth_client.0.lock().unwrap() = Some(parsed);
    Ok(Some(summary))
}

#[tauri::command(async)]
pub(crate) fn save_staged_google_oauth_client(
    display_name: String,
    state: State<'_, AppState>,
) -> AppResult<GoogleOAuthClientSummary> {
    let staged = state
        .staged_oauth_client
        .0
        .lock()
        .unwrap()
        .take()
        .ok_or_else(|| "No OAuth JSON file is staged to save.".to_string())?;
    let trimmed_name = display_name.trim();
    if trimmed_name.is_empty() {
        *state.staged_oauth_client.0.lock().unwrap() = Some(staged);
        return Err("Enter a name for this OAuth client.".into());
    }
    let existed_before = state
        .database
        .get_google_oauth_client(&staged.client_id)?
        .is_some();
    if let Err(error) = state
        .auth_config
        .register_imported_client(staged.client_id.clone(), staged.client_secret.clone())
    {
        *state.staged_oauth_client.0.lock().unwrap() = Some(staged);
        return Err(error.into());
    }
    match state.database.upsert_google_oauth_client(
        &staged.client_id,
        trimmed_name,
        staged.project_id.as_deref(),
    ) {
        Ok(record) => summarize_record(&state, record),
        Err(error) => {
            if !existed_before {
                let _ = state.auth_config.remove_imported_client(&staged.client_id);
            }
            *state.staged_oauth_client.0.lock().unwrap() = Some(staged);
            Err(error.into())
        }
    }
}

#[tauri::command(async)]
pub(crate) fn cancel_staged_google_oauth_client(state: State<'_, AppState>) {
    *state.staged_oauth_client.0.lock().unwrap() = None;
}

#[tauri::command(async)]
pub(crate) fn rename_google_oauth_client(
    client_id: String,
    display_name: String,
    state: State<'_, AppState>,
) -> AppResult<GoogleOAuthClientSummary> {
    let record = state
        .database
        .rename_google_oauth_client(&client_id, &display_name)?;
    summarize_record(&state, record)
}

#[tauri::command(async)]
pub(crate) fn delete_google_oauth_client(
    client_id: String,
    state: State<'_, AppState>,
) -> AppResult<()> {
    state.database.delete_google_oauth_client(&client_id)?;
    state
        .auth_config
        .remove_imported_client(&client_id)
        .map_err(AppError::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn read_bounded_oauth_json_caps_huge_files_cleanly() {
        let path = std::env::temp_dir().join(format!("oauth-huge-{}.json", uuid::Uuid::new_v4()));
        tokio::fs::write(&path, vec![b'a'; MAX_OAUTH_JSON_BYTES + 1024])
            .await
            .unwrap();
        let bytes = read_bounded_oauth_json(&path).await.unwrap();
        let _ = tokio::fs::remove_file(&path).await;
        assert_eq!(bytes.len(), MAX_OAUTH_JSON_BYTES + 1);
        let err = parse_desktop_client_json(&bytes).unwrap_err();
        assert!(err.contains("too large"), "{err}");
    }
}
