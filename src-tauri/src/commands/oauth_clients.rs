//! Device-local Google Desktop OAuth client import and management.
//!
//! `client_secret` and raw JSON/org-code bytes never cross IPC to the WebView:
//! picking a file or pasting a `TSORG1-` code parses natively into
//! `AppState::staged_oauth_client`, returns only non-secret display metadata
//! (`ParsedGoogleOAuthFile`), and persists the secret directly into the OS
//! keychain on save.

use serde_bytes::ByteBuf;
use tauri::State;
use threestrands_sync_envelope::limits::MAX_ORG_NAME_CHARS;
use threestrands_sync_envelope::{
    decode_org_code, encode_org_code, generate_org_id, OrgGoogleOAuth, OrgJoinCode,
    ORG_CODE_VERSION,
};
use tokio::io::AsyncReadExt;

use crate::auth::AuthConfig;
use crate::db::google_oauth_clients::GoogleOAuthClientRecord;
use crate::db::Database;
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channel_notice: Option<String>,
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

fn stage_parsed_oauth_client_with(
    database: &Database,
    staged: &StagedGoogleOAuthClient,
    parsed: ParsedDesktopOAuthClient,
    channel_notice: Option<String>,
) -> AppResult<ParsedGoogleOAuthFile> {
    let existing = database.get_google_oauth_client(&parsed.client_id)?;
    let suggested_name = existing
        .as_ref()
        .map(|record| record.display_name.clone())
        .unwrap_or_else(|| parsed.suggested_name.clone());
    let summary = ParsedGoogleOAuthFile {
        client_id: parsed.client_id.clone(),
        suggested_name,
        project_id: parsed.project_id.clone(),
        already_exists: existing.is_some(),
        channel_notice,
    };
    *staged.0.lock().unwrap() = Some(parsed);
    Ok(summary)
}

fn stage_google_oauth_org_code_with(
    database: &Database,
    staged: &StagedGoogleOAuthClient,
    code: &str,
) -> AppResult<ParsedGoogleOAuthFile> {
    let decoded = decode_org_code(code).map_err(|err| AppError::message(err.to_string()))?;
    let Some(oauth) = decoded.google_oauth else {
        return Err(AppError::message(
            "This organization join code requires live organization channel support. Update ThreeStrands and try again.",
        ));
    };
    let suggested_name = oauth.display_name.unwrap_or(decoded.org_name);
    let channel_notice = decoded.channel.map(|_| {
        "Imported Google OAuth client. Update ThreeStrands to enable automatic organization updates."
            .to_string()
    });
    let parsed = ParsedDesktopOAuthClient {
        client_id: oauth.client_id,
        client_secret: oauth.client_secret,
        project_id: oauth.project_id,
        suggested_name,
    };
    stage_parsed_oauth_client_with(database, staged, parsed, channel_notice)
}

fn export_google_oauth_org_code_with(
    database: &Database,
    auth_config: &AuthConfig,
    client_id: &str,
    org_name: Option<String>,
) -> AppResult<String> {
    let record = database
        .get_google_oauth_client(client_id)?
        .ok_or_else(|| AppError::message("Google OAuth client not found."))?;
    let client_secret = auth_config.imported_client_secret(client_id).ok_or_else(|| {
        AppError::message(
            "The OAuth client secret is missing on this device. Re-import its JSON file before exporting an organization join code.",
        )
    })?;
    let resolved_org_name = org_name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| record.display_name.trim())
        .to_string();
    if resolved_org_name.chars().count() > MAX_ORG_NAME_CHARS {
        return Err(AppError::message(
            "Organization name must be 80 characters or fewer to export a join code. Rename this OAuth client or enter a shorter organization name.",
        ));
    }
    let trimmed_client_name = record.display_name.trim();
    let display_name = if trimmed_client_name == resolved_org_name
        || trimmed_client_name.chars().count() > MAX_ORG_NAME_CHARS
    {
        None
    } else {
        Some(trimmed_client_name.to_string())
    };
    let org_code = OrgJoinCode {
        version: ORG_CODE_VERSION,
        org_id: ByteBuf::from(generate_org_id().to_vec()),
        org_name: resolved_org_name,
        google_oauth: Some(OrgGoogleOAuth {
            client_id: record.client_id,
            client_secret,
            project_id: record.project_id,
            display_name,
            domains: vec![],
        }),
        channel: None,
    };
    encode_org_code(&org_code).map_err(|err| AppError::message(err.to_string()))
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
    stage_parsed_oauth_client_with(&state.database, &state.staged_oauth_client, parsed, None)
        .map(Some)
}

#[tauri::command(async)]
pub(crate) fn stage_google_oauth_org_code(
    code: String,
    state: State<'_, AppState>,
) -> AppResult<ParsedGoogleOAuthFile> {
    stage_google_oauth_org_code_with(&state.database, &state.staged_oauth_client, &code)
}

#[tauri::command(async)]
pub(crate) fn export_google_oauth_org_code(
    client_id: String,
    org_name: Option<String>,
    state: State<'_, AppState>,
) -> AppResult<String> {
    export_google_oauth_org_code_with(&state.database, &state.auth_config, &client_id, org_name)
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
        .ok_or_else(|| "No OAuth JSON file or organization code is staged to save.".to_string())?;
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
    use threestrands_sync_envelope::{OrgChannel, OrgSource, ORG_ID_LEN, ORG_VERIFY_KEY_LEN};

    use super::*;
    use crate::auth::OAuthApp;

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

    #[test]
    fn exports_and_stages_org_join_code_round_trip_without_exposing_secret() {
        let source_db = Database::open_memory();
        source_db
            .upsert_google_oauth_client(
                "acme-client.apps.googleusercontent.com",
                "Acme Workspace",
                Some("acme-proj"),
            )
            .unwrap();
        let app = OAuthApp::google_with_credentials(
            "acme-client.apps.googleusercontent.com".to_string(),
            "GOCSPX-acme-secret".to_string(),
        )
        .unwrap();
        let source_auth = AuthConfig::with_clients_for_test(None, None, vec![app]);

        let code = export_google_oauth_org_code_with(
            &source_db,
            &source_auth,
            "acme-client.apps.googleusercontent.com",
            None,
        )
        .unwrap();
        assert!(code.starts_with("TSORG1-"));

        let target_db = Database::open_memory();
        let staged = StagedGoogleOAuthClient::default();
        let summary = stage_google_oauth_org_code_with(&target_db, &staged, &code).unwrap();
        assert_eq!(summary.client_id, "acme-client.apps.googleusercontent.com");
        assert_eq!(summary.suggested_name, "Acme Workspace");
        assert_eq!(summary.project_id.as_deref(), Some("acme-proj"));
        assert!(!summary.already_exists);
        assert_eq!(summary.channel_notice, None);

        // Verify the JSON returned to the WebView never carries client_secret.
        let serialized = serde_json::to_string(&summary).unwrap();
        assert!(!serialized.contains("GOCSPX-acme-secret"));

        let parsed = staged.0.lock().unwrap().clone().unwrap();
        assert_eq!(parsed.client_secret, "GOCSPX-acme-secret");
    }

    #[test]
    fn hybrid_code_emits_channel_notice_and_channel_only_code_prompts_update() {
        let database = Database::open_memory();
        let staged = StagedGoogleOAuthClient::default();

        let hybrid = encode_org_code(&OrgJoinCode {
            version: ORG_CODE_VERSION,
            org_id: ByteBuf::from(vec![0x12; ORG_ID_LEN]),
            org_name: "Northwind".to_string(),
            google_oauth: Some(OrgGoogleOAuth {
                client_id: "nw-client.apps.googleusercontent.com".to_string(),
                client_secret: "GOCSPX-nw".to_string(),
                project_id: None,
                display_name: Some("Northwind Mail".to_string()),
                domains: vec![],
            }),
            channel: Some(OrgChannel {
                verify_key: ByteBuf::from(vec![0x34; ORG_VERIFY_KEY_LEN]),
                read_key: None,
                sources: vec![OrgSource {
                    kind: "https".to_string(),
                    config_json: r#"{"url":"https://nw.example/org.cbor"}"#.to_string(),
                    secrets_json: None,
                }],
                poll_interval_secs: None,
            }),
        })
        .unwrap();

        let summary = stage_google_oauth_org_code_with(&database, &staged, &hybrid).unwrap();
        assert_eq!(summary.suggested_name, "Northwind Mail");
        assert!(summary
            .channel_notice
            .as_deref()
            .is_some_and(|n| n.contains("Update ThreeStrands")));

        let channel_only = encode_org_code(&OrgJoinCode {
            version: ORG_CODE_VERSION,
            org_id: ByteBuf::from(vec![0x56; ORG_ID_LEN]),
            org_name: "Channel Only".to_string(),
            google_oauth: None,
            channel: Some(OrgChannel {
                verify_key: ByteBuf::from(vec![0x34; ORG_VERIFY_KEY_LEN]),
                read_key: None,
                sources: vec![OrgSource {
                    kind: "https".to_string(),
                    config_json: r#"{"url":"https://nw.example/org.cbor"}"#.to_string(),
                    secrets_json: None,
                }],
                poll_interval_secs: None,
            }),
        })
        .unwrap();

        let err = stage_google_oauth_org_code_with(&database, &staged, &channel_only).unwrap_err();
        assert!(err.to_string().contains("Update ThreeStrands"), "{err}");
    }

    #[test]
    fn export_requires_present_secret_and_bounded_org_name() {
        let database = Database::open_memory();
        database
            .upsert_google_oauth_client(
                "missing-secret.apps.googleusercontent.com",
                "Missing Secret",
                None,
            )
            .unwrap();
        let empty_auth = AuthConfig::with_clients_for_test(None, None, vec![]);
        let err = export_google_oauth_org_code_with(
            &database,
            &empty_auth,
            "missing-secret.apps.googleusercontent.com",
            None,
        )
        .unwrap_err();
        assert!(err.to_string().contains("secret is missing"), "{err}");

        database
            .upsert_google_oauth_client(
                "long-name.apps.googleusercontent.com",
                &"X".repeat(MAX_ORG_NAME_CHARS + 5),
                None,
            )
            .unwrap();
        let app = OAuthApp::google_with_credentials(
            "long-name.apps.googleusercontent.com".to_string(),
            "GOCSPX-secret".to_string(),
        )
        .unwrap();
        let auth = AuthConfig::with_clients_for_test(None, None, vec![app]);
        let err = export_google_oauth_org_code_with(
            &database,
            &auth,
            "long-name.apps.googleusercontent.com",
            None,
        )
        .unwrap_err();
        assert!(err.to_string().contains("80 characters"), "{err}");
    }
}
