//! Device-local Google Desktop OAuth client import and management.
//!
//! `client_secret` and raw JSON/org-code bytes never cross IPC to the WebView:
//! picking a file or pasting a `TSORG1-` code parses natively into
//! `AppState::staged_oauth_client`, returns only non-secret display metadata
//! (`ParsedGoogleOAuthFile`), and persists secrets directly into the OS
//! keychain on save.

use std::time::Instant;

use serde_bytes::ByteBuf;
use tauri::{Manager, State};
use threestrands_sync_envelope::limits::MAX_ORG_NAME_CHARS;
use threestrands_sync_envelope::{
    decode_org_code, encode_org_code, generate_org_id, OrgGoogleOAuth, OrgJoinCode,
    ORG_CODE_VERSION, ORG_READ_KEY_LEN,
};
use tokio::io::AsyncReadExt;

use crate::auth::AuthConfig;
use crate::db::google_oauth_clients::GoogleOAuthClientRecord;
use crate::db::org_channels::OrgSourceMeta;
use crate::db::Database;
use crate::google_oauth_json::{
    parse_desktop_client_json, ParsedDesktopOAuthClient, MAX_OAUTH_JSON_BYTES,
};
use crate::org_channels::{
    clamp_poll_interval, hex_encode, poll_and_apply_subscription, save_sub_read_key,
    sub_source_secret_slot, summarize_sources, KeychainOrgSecretStore, OrgPollOutcome,
    OrgSecretStore,
};
use crate::{AppError, AppResult, AppState};

#[derive(Clone)]
pub(crate) enum StagedOAuthImport {
    JsonFile(ParsedDesktopOAuthClient),
    OrgCode(OrgJoinCode),
}

#[derive(Default)]
pub(crate) struct StagedGoogleOAuthClient(pub(crate) std::sync::Mutex<Option<StagedOAuthImport>>);

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GoogleOAuthClientSummary {
    pub client_id: String,
    pub display_name: String,
    pub project_id: Option<String>,
    pub created_at: String,
    pub secret_available: bool,
    pub org_id: Option<String>,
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
    pub is_live_channel: bool,
    pub has_inline_oauth: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_summary: Option<String>,
}

pub(crate) fn summarize_record_with(
    database: &Database,
    auth_config: &AuthConfig,
    record: GoogleOAuthClientRecord,
) -> AppResult<GoogleOAuthClientSummary> {
    let (mail_accounts, calendar_accounts) =
        database.google_oauth_client_usage(&record.client_id)?;
    let secret_available = auth_config.has_imported_secret(&record.client_id);
    Ok(GoogleOAuthClientSummary {
        client_id: record.client_id,
        display_name: record.display_name,
        project_id: record.project_id,
        created_at: record.created_at,
        secret_available,
        org_id: record.org_id,
        mail_accounts,
        calendar_accounts,
    })
}

fn summarize_record(
    state: &AppState,
    record: GoogleOAuthClientRecord,
) -> AppResult<GoogleOAuthClientSummary> {
    summarize_record_with(&state.database, &state.auth_config, record)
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

fn stage_json_client_with(
    database: &Database,
    staged: &StagedGoogleOAuthClient,
    parsed: ParsedDesktopOAuthClient,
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
        channel_notice: None,
        is_live_channel: false,
        has_inline_oauth: true,
        source_summary: None,
    };
    *staged.0.lock().unwrap() = Some(StagedOAuthImport::JsonFile(parsed));
    Ok(summary)
}

fn sources_meta_from_channel(
    sources: &[threestrands_sync_envelope::OrgSource],
) -> Vec<OrgSourceMeta> {
    sources
        .iter()
        .map(|source| OrgSourceMeta {
            kind: source.kind.clone(),
            config_json: source.config_json.clone(),
            has_secrets: source.secrets_json.is_some(),
        })
        .collect()
}

fn stage_google_oauth_org_code_with(
    database: &Database,
    staged: &StagedGoogleOAuthClient,
    code: &str,
) -> AppResult<ParsedGoogleOAuthFile> {
    let decoded = decode_org_code(code).map_err(|err| AppError::message(err.to_string()))?;
    let is_live_channel = decoded.channel.is_some();
    let has_inline_oauth = decoded.google_oauth.is_some();
    let source_summary = decoded
        .channel
        .as_ref()
        .map(|ch| sources_meta_from_channel(&ch.sources))
        .and_then(|meta| summarize_sources(&meta));

    let (client_id, project_id, default_name) = match decoded.google_oauth.as_ref() {
        Some(oauth) => (
            oauth.client_id.clone(),
            oauth.project_id.clone(),
            oauth
                .display_name
                .clone()
                .unwrap_or_else(|| decoded.org_name.clone()),
        ),
        None => (String::new(), None, decoded.org_name.clone()),
    };
    let existing = if has_inline_oauth {
        database.get_google_oauth_client(&client_id)?
    } else {
        None
    };
    let suggested_name = if is_live_channel {
        decoded.org_name.clone()
    } else {
        existing
            .as_ref()
            .map(|record| record.display_name.clone())
            .unwrap_or(default_name)
    };

    let summary = ParsedGoogleOAuthFile {
        client_id,
        suggested_name,
        project_id,
        already_exists: existing.is_some(),
        channel_notice: None,
        is_live_channel,
        has_inline_oauth,
        source_summary,
    };
    *staged.0.lock().unwrap() = Some(StagedOAuthImport::OrgCode(decoded));
    Ok(summary)
}

async fn save_staged_import_with(
    database: &Database,
    auth_config: &AuthConfig,
    staged_slot: &StagedGoogleOAuthClient,
    secrets: &dyn OrgSecretStore,
    display_name: &str,
    allow_http_for_test: bool,
    in_memory_auth_for_test: bool,
) -> AppResult<Option<GoogleOAuthClientSummary>> {
    let staged =
        staged_slot.0.lock().unwrap().take().ok_or_else(|| {
            "No OAuth JSON file or organization code is staged to save.".to_string()
        })?;
    let trimmed_name = display_name.trim();
    if trimmed_name.is_empty() {
        *staged_slot.0.lock().unwrap() = Some(staged);
        return Err("Enter a name for this OAuth client.".into());
    }

    match staged {
        StagedOAuthImport::JsonFile(parsed) => save_single_oauth_client_with(
            database,
            auth_config,
            staged_slot,
            StagedOAuthImport::JsonFile(parsed.clone()),
            &parsed.client_id,
            &parsed.client_secret,
            parsed.project_id.as_deref(),
            trimmed_name,
            None,
            in_memory_auth_for_test,
        )
        .map(Some),
        StagedOAuthImport::OrgCode(code) => {
            if let Some(channel) = code.channel.clone() {
                let org_id_hex = hex_encode(code.org_id.as_slice());
                let verify_key_hex = hex_encode(channel.verify_key.as_slice());
                let previous = database.get_org_subscription(&org_id_hex)?;
                if previous.as_ref().is_some_and(|sub| {
                    verify_key_hex != sub.verify_key_hex
                        && sub.pending_verify_key_hex.as_deref() != Some(verify_key_hex.as_str())
                }) {
                    *staged_slot.0.lock().unwrap() = Some(StagedOAuthImport::OrgCode(code));
                    return Err(AppError::message(
                        "This join code has a different signing key from your saved organization.",
                    ));
                }
                let sources_meta = sources_meta_from_channel(&channel.sources);
                let poll_interval_secs = clamp_poll_interval(channel.poll_interval_secs);

                let read_key: Option<[u8; ORG_READ_KEY_LEN]> = channel.read_key();
                if let Err(err) = save_sub_read_key(secrets, &org_id_hex, read_key.as_ref()) {
                    *staged_slot.0.lock().unwrap() = Some(StagedOAuthImport::OrgCode(code));
                    return Err(AppError::message(err));
                }
                for (idx, source) in channel.sources.iter().enumerate() {
                    if let Some(sec) = source.secrets_json.as_deref() {
                        if let Err(err) =
                            secrets.set(&sub_source_secret_slot(&org_id_hex, idx), sec)
                        {
                            *staged_slot.0.lock().unwrap() = Some(StagedOAuthImport::OrgCode(code));
                            return Err(AppError::message(err));
                        }
                    }
                }
                if let Err(err) = database.upsert_org_subscription(
                    &org_id_hex,
                    trimmed_name,
                    &verify_key_hex,
                    read_key.is_some(),
                    &sources_meta,
                    poll_interval_secs,
                ) {
                    *staged_slot.0.lock().unwrap() = Some(StagedOAuthImport::OrgCode(code));
                    return Err(err.into());
                }

                // Register inline OAuth client immediately if present.
                let mut primary_client_id = None;
                if let Some(oauth) = code.google_oauth.as_ref() {
                    let record = save_single_oauth_client_with(
                        database,
                        auth_config,
                        staged_slot,
                        StagedOAuthImport::OrgCode(code.clone()),
                        &oauth.client_id,
                        &oauth.client_secret,
                        oauth.project_id.as_deref(),
                        trimmed_name,
                        Some((&org_id_hex, &code.org_name)),
                        in_memory_auth_for_test,
                    )?;
                    primary_client_id = Some(record.client_id);
                }

                // A published update can contain organization branding alone.
                let client_id = match poll_and_apply_subscription(
                    database,
                    auth_config,
                    secrets,
                    &org_id_hex,
                    allow_http_for_test,
                    in_memory_auth_for_test,
                )
                .await
                {
                    Ok(OrgPollOutcome::Applied {
                        imported_client_ids,
                        ..
                    }) => imported_client_ids.into_iter().next().or(primary_client_id),
                    Ok(OrgPollOutcome::UpToDate) => match primary_client_id {
                        Some(id) => Some(id),
                        None => database
                            .list_google_oauth_clients_for_org(&org_id_hex)?
                            .into_iter()
                            .next()
                            .map(|client| client.client_id),
                    },
                    Err(_) if primary_client_id.is_some() => primary_client_id,
                    Err(err) => {
                        if previous.is_none() {
                            cleanup_subscription(
                                database,
                                secrets,
                                &org_id_hex,
                                channel.sources.len(),
                            );
                        }
                        *staged_slot.0.lock().unwrap() = Some(StagedOAuthImport::OrgCode(code));
                        return Err(AppError::message(err));
                    }
                };

                client_id
                    .map(|id| {
                        let record = database.get_google_oauth_client(&id)?.ok_or_else(|| {
                            AppError::message("Imported Google OAuth client not found.")
                        })?;
                        summarize_record_with(database, auth_config, record)
                    })
                    .transpose()
            } else if let Some(oauth) = code.google_oauth.as_ref() {
                let org_id_hex = hex_encode(code.org_id.as_slice());
                save_single_oauth_client_with(
                    database,
                    auth_config,
                    staged_slot,
                    StagedOAuthImport::OrgCode(code.clone()),
                    &oauth.client_id,
                    &oauth.client_secret,
                    oauth.project_id.as_deref(),
                    trimmed_name,
                    Some((&org_id_hex, &code.org_name)),
                    in_memory_auth_for_test,
                )
                .map(Some)
            } else {
                Err(AppError::message(
                    "Organization join code contains neither an OAuth client nor a channel.",
                ))
            }
        }
    }
}

fn cleanup_subscription(
    database: &Database,
    secrets: &dyn OrgSecretStore,
    org_id_hex: &str,
    source_count: usize,
) {
    let _ = database.delete_org_subscription(org_id_hex);
    let _ = save_sub_read_key(secrets, org_id_hex, None);
    for idx in 0..source_count {
        let _ = secrets.delete(&sub_source_secret_slot(org_id_hex, idx));
    }
}

#[allow(clippy::too_many_arguments)]
fn save_single_oauth_client_with(
    database: &Database,
    auth_config: &AuthConfig,
    staged_slot: &StagedGoogleOAuthClient,
    restore_value: StagedOAuthImport,
    client_id: &str,
    client_secret: &str,
    project_id: Option<&str>,
    display_name: &str,
    organization: Option<(&str, &str)>,
    #[allow(unused_variables)] in_memory_auth_for_test: bool,
) -> AppResult<GoogleOAuthClientSummary> {
    let existed_before = database.get_google_oauth_client(client_id)?.is_some();
    let reg_result = {
        #[cfg(test)]
        if in_memory_auth_for_test {
            auth_config.register_imported_client_in_memory_for_test(
                client_id.to_string(),
                client_secret.to_string(),
            )
        } else {
            auth_config.register_imported_client(client_id.to_string(), client_secret.to_string())
        }
        #[cfg(not(test))]
        auth_config.register_imported_client(client_id.to_string(), client_secret.to_string())
    };
    if let Err(error) = reg_result {
        *staged_slot.0.lock().unwrap() = Some(restore_value);
        return Err(error.into());
    }
    match database.upsert_google_oauth_client_for_org(
        client_id,
        display_name,
        project_id,
        organization,
    ) {
        Ok(record) => summarize_record_with(database, auth_config, record),
        Err(error) => {
            #[cfg(not(test))]
            if !existed_before {
                let _ = auth_config.remove_imported_client(client_id);
            }
            #[cfg(test)]
            if !existed_before && !in_memory_auth_for_test {
                let _ = auth_config.remove_imported_client(client_id);
            }
            *staged_slot.0.lock().unwrap() = Some(restore_value);
            Err(error.into())
        }
    }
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
    window: tauri::Window,
    state: State<'_, AppState>,
) -> AppResult<Option<ParsedGoogleOAuthFile>> {
    let started = Instant::now();
    log::info!(target: "organization_setup", "Google setup file chooser requested");
    let dialog = rfd::AsyncFileDialog::new()
        .set_parent(&window)
        .set_title("Import Google Sign-in Setup")
        .add_filter("Google OAuth JSON", &["json"]);
    #[cfg(target_os = "macos")]
    let dialog = {
        use std::sync::atomic::{AtomicBool, Ordering};

        static OPENED: AtomicBool = AtomicBool::new(false);
        // A cold open can restore an unavailable location (for example a
        // mounted drive from a previous launch). Start in Downloads first.
        if !OPENED.swap(true, Ordering::Relaxed) {
            if let Ok(downloads) = window.path().download_dir() {
                dialog.set_directory(downloads)
            } else {
                dialog
            }
        } else {
            dialog
        }
    };
    let selection = dialog.pick_file();
    log::info!(
        target: "organization_setup",
        "Google setup file chooser initialized in {} ms",
        started.elapsed().as_millis()
    );
    let Some(file) = selection.await else {
        return Ok(None);
    };
    let bytes = read_bounded_oauth_json(file.path()).await?;
    let parsed = parse_desktop_client_json(&bytes).map_err(AppError::message)?;
    stage_json_client_with(&state.database, &state.staged_oauth_client, parsed).map(Some)
}

#[tauri::command(async)]
pub(crate) fn stage_google_oauth_org_code(
    code: String,
    state: State<'_, AppState>,
) -> AppResult<ParsedGoogleOAuthFile> {
    stage_google_oauth_org_code_with(&state.database, &state.staged_oauth_client, &code)
}

#[tauri::command]
pub(crate) async fn export_google_oauth_org_code(
    client_id: String,
    org_name: Option<String>,
    app: tauri::AppHandle,
) -> AppResult<String> {
    let started = Instant::now();
    let result = tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        export_google_oauth_org_code_with(&state.database, &state.auth_config, &client_id, org_name)
    })
    .await
    .map_err(|_| AppError::message("Could not prepare the Google setup join code."))?;
    log::info!(
        target: "organization_setup",
        "Google setup join code finished in {} ms (success={})",
        started.elapsed().as_millis(),
        result.is_ok()
    );
    result
}

#[tauri::command]
pub(crate) async fn save_staged_google_oauth_client(
    display_name: String,
    state: State<'_, AppState>,
) -> AppResult<Option<GoogleOAuthClientSummary>> {
    save_staged_import_with(
        &state.database,
        &state.auth_config,
        &state.staged_oauth_client,
        &KeychainOrgSecretStore,
        &display_name,
        false,
        false,
    )
    .await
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
    use std::collections::HashMap;
    use std::sync::Mutex;

    use threestrands_sync_envelope::{
        seal_org_manifest, OrgChannel, OrgManifest, OrgSource, SigningKey, ORG_ID_LEN,
    };

    use super::*;
    use crate::auth::OAuthApp;
    use crate::org_channels::DEFAULT_MANIFEST_FILENAME;

    #[derive(Default)]
    struct MemSecrets(Mutex<HashMap<String, String>>);

    impl OrgSecretStore for MemSecrets {
        fn get(&self, account: &str) -> Result<Option<String>, String> {
            Ok(self.0.lock().unwrap().get(account).cloned())
        }
        fn set(&self, account: &str, value: &str) -> Result<(), String> {
            self.0
                .lock()
                .unwrap()
                .insert(account.to_string(), value.to_string());
            Ok(())
        }
        fn delete(&self, account: &str) -> Result<(), String> {
            self.0.lock().unwrap().remove(account);
            Ok(())
        }
    }

    #[tokio::test]
    async fn read_bounded_oauth_json_caps_huge_files_cleanly() {
        let dir = crate::test_util::TempDir::named("oauth-huge");
        let path = dir.join("client.json");
        tokio::fs::write(&path, vec![b'a'; MAX_OAUTH_JSON_BYTES + 1024])
            .await
            .unwrap();
        let bytes = read_bounded_oauth_json(&path).await.unwrap();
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
        assert!(!summary.is_live_channel);
        assert!(summary.has_inline_oauth);

        let serialized = serde_json::to_string(&summary).unwrap();
        assert!(!serialized.contains("GOCSPX-acme-secret"));
    }

    #[tokio::test]
    async fn stages_and_subscribes_live_channel_only_and_hybrid_org_codes() {
        let temp = crate::test_util::TempDir::named("org-ch-cmd");
        let dir = temp.path().to_path_buf();
        let org_id_bytes = [0x56; ORG_ID_LEN];
        let signer = SigningKey::from_bytes(&[0x34; 32]);
        let manifest = OrgManifest {
            published_at_ms: 1_800_000_000_000,
            org_name: "Channel Org".to_string(),
            google_oauth_clients: vec![OrgGoogleOAuth {
                client_id: "ch-1.apps.googleusercontent.com".to_string(),
                client_secret: "GOCSPX-channel-1".to_string(),
                project_id: Some("ch-proj".to_string()),
                display_name: Some("Channel Client".to_string()),
                domains: vec![],
            }],
            next_verify_key: None,
            logo_png: None,
        };
        let bytes = seal_org_manifest(&signer, org_id_bytes, 1, None, &manifest).unwrap();
        std::fs::write(dir.join(DEFAULT_MANIFEST_FILENAME), bytes).unwrap();

        let channel_only = encode_org_code(&OrgJoinCode {
            version: ORG_CODE_VERSION,
            org_id: ByteBuf::from(org_id_bytes.to_vec()),
            org_name: "Channel Org".to_string(),
            google_oauth: None,
            channel: Some(OrgChannel {
                verify_key: ByteBuf::from(signer.verifying_key().to_bytes().to_vec()),
                read_key: None,
                sources: vec![OrgSource {
                    kind: "folder".to_string(),
                    config_json: serde_json::json!({ "path": &dir }).to_string(),
                    secrets_json: None,
                }],
                poll_interval_secs: None,
            }),
        })
        .unwrap();

        let database = Database::open_memory();
        let auth_config = AuthConfig::with_clients_for_test(None, None, vec![]);
        let staged = StagedGoogleOAuthClient::default();
        let secrets = MemSecrets::default();

        let staged_summary =
            stage_google_oauth_org_code_with(&database, &staged, &channel_only).unwrap();
        assert!(staged_summary.is_live_channel);
        assert!(!staged_summary.has_inline_oauth);
        assert!(staged_summary
            .source_summary
            .as_deref()
            .is_some_and(|s| s.starts_with("Folder")));

        let saved = save_staged_import_with(
            &database,
            &auth_config,
            &staged,
            &secrets,
            &staged_summary.suggested_name,
            false,
            true,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(saved.client_id, "ch-1.apps.googleusercontent.com");
        assert!(saved.secret_available);
        assert_eq!(database.list_org_subscriptions().unwrap().len(), 1);

        let logo = crate::org_channels::test_org_logo(3, 3);
        let logo_only = OrgManifest {
            google_oauth_clients: vec![],
            logo_png: Some(ByteBuf::from(logo.clone())),
            ..manifest
        };
        let bytes = seal_org_manifest(&signer, org_id_bytes, 2, None, &logo_only).unwrap();
        std::fs::write(dir.join(DEFAULT_MANIFEST_FILENAME), bytes).unwrap();
        let subscriber = Database::open_memory();
        let staged_summary =
            stage_google_oauth_org_code_with(&subscriber, &staged, &channel_only).unwrap();
        let saved = save_staged_import_with(
            &subscriber,
            &auth_config,
            &staged,
            &secrets,
            &staged_summary.suggested_name,
            false,
            true,
        )
        .await
        .unwrap();
        assert!(saved.is_none());
        assert_eq!(
            subscriber.list_organizations().unwrap()[0].logo_png,
            Some(logo)
        );
        let _ = std::fs::remove_dir_all(&dir);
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
