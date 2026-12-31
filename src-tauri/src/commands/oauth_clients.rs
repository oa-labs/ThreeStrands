//! Device-local Google Desktop OAuth client import and management.
//!
//! `client_secret` and raw JSON/org-code bytes never cross IPC to the WebView:
//! picking a file or pasting a `TSORG1-` code parses natively into
//! `AppState::staged_oauth_client`, returns only non-secret display metadata
//! (`ParsedGoogleOAuthFile`), and persists secrets directly into the OS
//! keychain on save.

use std::sync::Arc;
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
use crate::db::org_channels::{OrgOAuthClientUpsert, OrgSourceMeta, OrgSubscriptionImportOutcome};
use crate::db::Database;
use crate::google_oauth_json::{
    parse_desktop_client_json, ParsedDesktopOAuthClient, MAX_OAUTH_JSON_BYTES,
};
use crate::org_channels::{
    clamp_poll_interval, fetch_manifest_from_resolved_sources, hex_encode, sub_read_key_slot,
    sub_source_secret_slot, summarize_sources, verify_and_open_org_manifest,
    KeychainOrgSecretStore, OrgSecretStore, VerifiedOrgManifest,
};
use crate::{run_database_task, AppError, AppResult, AppState};

#[derive(Clone)]
pub(crate) enum StagedOAuthImport {
    JsonFile(ParsedDesktopOAuthClient),
    OrgCode(OrgJoinCode),
}

#[derive(Clone, Default)]
pub(crate) struct StagedGoogleOAuthClient(
    pub(crate) std::sync::Arc<std::sync::Mutex<Option<StagedOAuthImport>>>,
);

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

struct OrgSecretGuard<'a> {
    secrets: &'a dyn OrgSecretStore,
    prior: Vec<(String, Option<String>)>,
    committed: bool,
}

impl<'a> OrgSecretGuard<'a> {
    fn new(secrets: &'a dyn OrgSecretStore) -> Self {
        Self {
            secrets,
            prior: Vec::new(),
            committed: false,
        }
    }

    fn apply(&mut self, slot: String, value: Option<&str>) -> AppResult<()> {
        let previous = self.secrets.get(&slot).map_err(AppError::message)?;
        match value {
            Some(new_value) => self
                .secrets
                .set(&slot, new_value)
                .map_err(AppError::message)?,
            None => self.secrets.delete(&slot).map_err(AppError::message)?,
        }
        self.prior.push((slot, previous));
        Ok(())
    }

    fn commit(mut self) {
        self.committed = true;
    }
}

impl Drop for OrgSecretGuard<'_> {
    fn drop(&mut self) {
        if self.committed {
            return;
        }
        for (slot, previous) in self.prior.drain(..).rev() {
            let result = match previous {
                Some(old_value) => self.secrets.set(&slot, &old_value),
                None => self.secrets.delete(&slot),
            };
            if let Err(err) = result {
                log::warn!(
                    target: "organization_setup",
                    "failed to roll back organization secret slot `{slot}`: {err}"
                );
            }
        }
    }
}

fn register_imported_client_with(
    auth_config: &AuthConfig,
    client_id: &str,
    client_secret: &str,
    #[allow(unused_variables)] in_memory_auth_for_test: bool,
) -> Result<(), String> {
    #[cfg(test)]
    if in_memory_auth_for_test {
        return auth_config.register_imported_client_in_memory_for_test(
            client_id.to_string(),
            client_secret.to_string(),
        );
    }
    auth_config.register_imported_client(client_id.to_string(), client_secret.to_string())
}

fn remove_imported_client_with(
    auth_config: &AuthConfig,
    client_id: &str,
    #[allow(unused_variables)] in_memory_auth_for_test: bool,
) -> Result<(), String> {
    #[cfg(test)]
    if in_memory_auth_for_test {
        auth_config.remove_imported_client_in_memory_for_test(client_id);
        return Ok(());
    }
    auth_config.remove_imported_client(client_id)
}

struct AuthClientGuard<'a> {
    auth_config: &'a AuthConfig,
    in_memory_auth_for_test: bool,
    prior: Vec<(String, Option<String>)>,
    committed: bool,
}

impl<'a> AuthClientGuard<'a> {
    fn new(auth_config: &'a AuthConfig, in_memory_auth_for_test: bool) -> Self {
        Self {
            auth_config,
            in_memory_auth_for_test,
            prior: Vec::new(),
            committed: false,
        }
    }

    fn register(&mut self, client_id: &str, client_secret: &str) -> AppResult<()> {
        let previous = {
            #[cfg(test)]
            if self.in_memory_auth_for_test {
                self.auth_config.imported_client_secret(client_id)
            } else {
                self.auth_config
                    .imported_client_secret_from_keychain(client_id)
                    .map_err(AppError::message)?
            }
            #[cfg(not(test))]
            self.auth_config
                .imported_client_secret_from_keychain(client_id)
                .map_err(AppError::message)?
        };
        register_imported_client_with(
            self.auth_config,
            client_id,
            client_secret,
            self.in_memory_auth_for_test,
        )
        .map_err(AppError::message)?;
        self.prior.push((client_id.to_string(), previous));
        Ok(())
    }

    fn commit(mut self) {
        self.committed = true;
    }
}

impl Drop for AuthClientGuard<'_> {
    fn drop(&mut self) {
        if self.committed {
            return;
        }
        for (client_id, previous) in self.prior.drain(..).rev() {
            let result = match previous {
                Some(old_secret) => register_imported_client_with(
                    self.auth_config,
                    &client_id,
                    &old_secret,
                    self.in_memory_auth_for_test,
                ),
                None => remove_imported_client_with(
                    self.auth_config,
                    &client_id,
                    self.in_memory_auth_for_test,
                ),
            };
            if let Err(err) = result {
                log::warn!(
                    target: "organization_setup",
                    "failed to roll back Google OAuth client `{client_id}`: {err}"
                );
            }
        }
    }
}

async fn save_staged_import_with(
    database: Arc<Database>,
    auth_config: AuthConfig,
    staged_slot: &StagedGoogleOAuthClient,
    secrets: Arc<dyn OrgSecretStore>,
    display_name: &str,
    allow_http_for_test: bool,
    in_memory_auth_for_test: bool,
) -> AppResult<Option<GoogleOAuthClientSummary>> {
    let staged =
        staged_slot.0.lock().unwrap().take().ok_or_else(|| {
            "No OAuth JSON file or organization code is staged to save.".to_string()
        })?;
    let result = save_taken_import_with(
        database,
        auth_config,
        secrets,
        staged.clone(),
        display_name.to_string(),
        allow_http_for_test,
        in_memory_auth_for_test,
    )
    .await;
    if result.is_err() {
        let mut slot = staged_slot.0.lock().unwrap();
        if slot.is_none() {
            *slot = Some(staged);
        }
    }
    result
}

async fn save_taken_import_with(
    database: Arc<Database>,
    auth_config: AuthConfig,
    secrets: Arc<dyn OrgSecretStore>,
    staged: StagedOAuthImport,
    display_name: String,
    allow_http_for_test: bool,
    in_memory_auth_for_test: bool,
) -> AppResult<Option<GoogleOAuthClientSummary>> {
    let trimmed_name = display_name.trim().to_string();
    if trimmed_name.is_empty() {
        return Err("Enter a name for this OAuth client.".into());
    }

    match staged {
        StagedOAuthImport::JsonFile(parsed) => {
            run_database_task(move || -> AppResult<Option<GoogleOAuthClientSummary>> {
                save_single_oauth_client_with(
                    &database,
                    &auth_config,
                    &parsed.client_id,
                    &parsed.client_secret,
                    parsed.project_id.as_deref(),
                    &trimmed_name,
                    None,
                    in_memory_auth_for_test,
                )
                .map(Some)
            })
            .await
        }
        StagedOAuthImport::OrgCode(code) => {
            if let Some(channel) = code.channel.clone() {
                let org_id_hex = hex_encode(code.org_id.as_slice());
                let verify_key_hex = hex_encode(channel.verify_key.as_slice());
                let mldsa_verify_key_hash_hex =
                    channel.mldsa_verify_key_hash().map(|h| hex_encode(&h));
                let read_key: Option<[u8; ORG_READ_KEY_LEN]> = channel.read_key();

                // Phase 1: Check existing subscription and signing key off the async worker.
                let previous = {
                    let db = database.clone();
                    let org_id = org_id_hex.clone();
                    let verify_hex = verify_key_hex.clone();
                    let mldsa_hash_hex = mldsa_verify_key_hash_hex.clone();
                    run_database_task(move || -> AppResult<_> {
                        let previous = db.get_org_subscription(&org_id)?;
                        if previous.as_ref().is_some_and(|sub| {
                            let matches_current = verify_hex == sub.verify_key_hex
                                && mldsa_hash_hex.as_deref()
                                    == sub.mldsa_verify_key_hash_hex.as_deref();
                            let matches_pending =
                                sub.pending_verify_key_hex.as_deref() == Some(verify_hex.as_str())
                                    && sub.pending_mldsa_verify_key_hash_hex.as_deref()
                                        == mldsa_hash_hex.as_deref();
                            !matches_current && !matches_pending
                        }) {
                            return Err(AppError::message(
                                "This join code has a different signing key from your saved organization.",
                            ));
                        }
                        Ok(previous)
                    })
                    .await?
                };
                let (effective_pending_verify_key_hex, effective_pending_mldsa_hash_hex) =
                    match previous.as_ref() {
                        Some(sub)
                            if verify_key_hex == sub.verify_key_hex
                                && mldsa_verify_key_hash_hex.as_deref()
                                    == sub.mldsa_verify_key_hash_hex.as_deref() =>
                        {
                            (
                                sub.pending_verify_key_hex.clone(),
                                sub.pending_mldsa_verify_key_hash_hex.clone(),
                            )
                        }
                        _ => (None, None),
                    };
                let last_revision = previous.as_ref().map_or(0, |sub| sub.last_revision);

                // Phase 2: Fetch and verify manifest before mutating DB or keychain.
                let resolved_sources: Vec<(OrgSourceMeta, Option<String>)> = channel
                    .sources
                    .iter()
                    .map(|source| {
                        (
                            OrgSourceMeta {
                                kind: source.kind.clone(),
                                config_json: source.config_json.clone(),
                                has_secrets: source.secrets_json.is_some(),
                            },
                            source.secrets_json.clone(),
                        )
                    })
                    .collect();
                let bytes =
                    fetch_manifest_from_resolved_sources(&resolved_sources, allow_http_for_test)
                        .await
                        .map_err(AppError::message)?;
                let verified = verify_and_open_org_manifest(
                    &bytes,
                    &org_id_hex,
                    &verify_key_hex,
                    mldsa_verify_key_hash_hex.as_deref(),
                    effective_pending_verify_key_hex.as_deref(),
                    effective_pending_mldsa_hash_hex.as_deref(),
                    read_key.as_ref(),
                    last_revision,
                )
                .map_err(AppError::message)?;

                let sources_meta = sources_meta_from_channel(&channel.sources);
                let poll_interval_secs = clamp_poll_interval(channel.poll_interval_secs);

                // Phase 3: Apply keychain/auth writes with rollback guards and commit DB atomically.
                run_database_task(move || -> AppResult<Option<GoogleOAuthClientSummary>> {
                    let mut secret_guard = OrgSecretGuard::new(secrets.as_ref());
                    let read_key_hex = read_key.as_ref().map(hex_encode);
                    secret_guard.apply(sub_read_key_slot(&org_id_hex), read_key_hex.as_deref())?;
                    for (idx, source) in channel.sources.iter().enumerate() {
                        if let Some(sec) = source.secrets_json.as_deref() {
                            secret_guard
                                .apply(sub_source_secret_slot(&org_id_hex, idx), Some(sec))?;
                        } else if previous
                            .as_ref()
                            .and_then(|sub| sub.sources.get(idx))
                            .is_some_and(|src| src.has_secrets)
                        {
                            secret_guard.apply(sub_source_secret_slot(&org_id_hex, idx), None)?;
                        }
                    }
                    if let Some(prev) = previous.as_ref() {
                        for idx in channel.sources.len()..prev.sources.len() {
                            if prev.sources[idx].has_secrets {
                                secret_guard
                                    .apply(sub_source_secret_slot(&org_id_hex, idx), None)?;
                            }
                        }
                    }

                    let mut auth_guard =
                        AuthClientGuard::new(&auth_config, in_memory_auth_for_test);
                    let commit_result = match verified {
                        VerifiedOrgManifest::Applied {
                            opened,
                            used_verify_key_hex,
                            used_mldsa_verify_key_hash_hex,
                        } => {
                            let manifest_org_name = {
                                let trimmed = opened.manifest.org_name.trim();
                                if trimmed.is_empty()
                                    || trimmed.chars().count() > MAX_ORG_NAME_CHARS
                                {
                                    trimmed_name.clone()
                                } else {
                                    trimmed.to_string()
                                }
                            };
                            let mut manifest_clients =
                                Vec::with_capacity(opened.manifest.google_oauth_clients.len());
                            for oauth in &opened.manifest.google_oauth_clients {
                                let label = oauth
                                    .display_name
                                    .as_deref()
                                    .filter(|name| !name.trim().is_empty())
                                    .unwrap_or(&manifest_org_name);
                                auth_guard.register(&oauth.client_id, &oauth.client_secret)?;
                                manifest_clients.push(OrgOAuthClientUpsert {
                                    client_id: &oauth.client_id,
                                    display_name: label,
                                    project_id: oauth.project_id.as_deref(),
                                });
                            }
                            let pending_verify_key_hex =
                                opened.manifest.next_verify_key.as_ref().map(hex_encode);
                            let pending_mldsa_verify_key_hash_hex = opened
                                .manifest
                                .next_mldsa_verify_key_hash
                                .as_ref()
                                .map(hex_encode);
                            let logo_png = opened.manifest.logo_png.as_deref().map(Vec::as_slice);
                            database.commit_org_subscription_import(
                                &org_id_hex,
                                &trimmed_name,
                                &verify_key_hex,
                                mldsa_verify_key_hash_hex.as_deref(),
                                read_key.is_some(),
                                &sources_meta,
                                poll_interval_secs,
                                OrgSubscriptionImportOutcome::Applied {
                                    manifest_org_name: &manifest_org_name,
                                    used_verify_key_hex: &used_verify_key_hex,
                                    used_mldsa_verify_key_hash_hex: used_mldsa_verify_key_hash_hex
                                        .as_deref(),
                                    pending_verify_key_hex: pending_verify_key_hex.as_deref(),
                                    pending_mldsa_verify_key_hash_hex:
                                        pending_mldsa_verify_key_hash_hex.as_deref(),
                                    revision: opened.revision,
                                    logo_png,
                                    manifest_clients: &manifest_clients,
                                },
                            )?
                        }
                        VerifiedOrgManifest::UpToDate => {
                            let inline_client = if let Some(oauth) = code.google_oauth.as_ref() {
                                auth_guard.register(&oauth.client_id, &oauth.client_secret)?;
                                Some(OrgOAuthClientUpsert {
                                    client_id: &oauth.client_id,
                                    display_name: &trimmed_name,
                                    project_id: oauth.project_id.as_deref(),
                                })
                            } else {
                                None
                            };
                            database.commit_org_subscription_import(
                                &org_id_hex,
                                &trimmed_name,
                                &verify_key_hex,
                                mldsa_verify_key_hash_hex.as_deref(),
                                read_key.is_some(),
                                &sources_meta,
                                poll_interval_secs,
                                OrgSubscriptionImportOutcome::UpToDate {
                                    inline_org_name: &code.org_name,
                                    inline_client,
                                },
                            )?
                        }
                    };

                    auth_guard.commit();
                    secret_guard.commit();

                    for retired_id in &commit_result.retired_client_ids {
                        if let Err(err) = remove_imported_client_with(
                            &auth_config,
                            retired_id,
                            in_memory_auth_for_test,
                        ) {
                            log::warn!(
                                target: "organization_setup",
                                "could not remove retired OAuth client `{retired_id}`: {err}"
                            );
                        }
                    }

                    commit_result
                        .primary_client_id
                        .map(|id| {
                            let record =
                                database.get_google_oauth_client(&id)?.ok_or_else(|| {
                                    AppError::message("Imported Google OAuth client not found.")
                                })?;
                            summarize_record_with(&database, &auth_config, record)
                        })
                        .transpose()
                })
                .await
            } else if let Some(oauth) = code.google_oauth.clone() {
                let org_id_hex = hex_encode(code.org_id.as_slice());
                let org_name = code.org_name;
                run_database_task(move || -> AppResult<Option<GoogleOAuthClientSummary>> {
                    save_single_oauth_client_with(
                        &database,
                        &auth_config,
                        &oauth.client_id,
                        &oauth.client_secret,
                        oauth.project_id.as_deref(),
                        &trimmed_name,
                        Some((&org_id_hex, &org_name)),
                        in_memory_auth_for_test,
                    )
                    .map(Some)
                })
                .await
            } else {
                Err(AppError::message(
                    "Organization join code contains neither an OAuth client nor a channel.",
                ))
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn save_single_oauth_client_with(
    database: &Database,
    auth_config: &AuthConfig,
    client_id: &str,
    client_secret: &str,
    project_id: Option<&str>,
    display_name: &str,
    organization: Option<(&str, &str)>,
    in_memory_auth_for_test: bool,
) -> AppResult<GoogleOAuthClientSummary> {
    let mut auth_guard = AuthClientGuard::new(auth_config, in_memory_auth_for_test);
    auth_guard.register(client_id, client_secret)?;
    let record = database.upsert_google_oauth_client_for_org(
        client_id,
        display_name,
        project_id,
        organization,
    )?;
    auth_guard.commit();
    summarize_record_with(database, auth_config, record)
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

#[tauri::command]
pub(crate) async fn list_google_oauth_clients(
    state: State<'_, AppState>,
) -> AppResult<Vec<GoogleOAuthClientSummary>> {
    let database = state.database.clone();
    let auth_config = state.auth_config.clone();
    run_database_task(move || -> AppResult<Vec<GoogleOAuthClientSummary>> {
        let records = database.list_google_oauth_clients()?;
        let mut summaries = Vec::with_capacity(records.len());
        for record in records {
            summaries.push(summarize_record_with(&database, &auth_config, record)?);
        }
        Ok(summaries)
    })
    .await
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
    let database = state.database.clone();
    let staged = state.staged_oauth_client.clone();
    run_database_task(move || stage_json_client_with(&database, &staged, parsed))
        .await
        .map(Some)
}

#[tauri::command]
pub(crate) async fn stage_google_oauth_org_code(
    code: String,
    state: State<'_, AppState>,
) -> AppResult<ParsedGoogleOAuthFile> {
    let database = state.database.clone();
    let staged = state.staged_oauth_client.clone();
    run_database_task(move || stage_google_oauth_org_code_with(&database, &staged, &code)).await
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
        state.database.clone(),
        state.auth_config.clone(),
        &state.staged_oauth_client,
        Arc::new(KeychainOrgSecretStore),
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

#[tauri::command]
pub(crate) async fn rename_google_oauth_client(
    client_id: String,
    display_name: String,
    state: State<'_, AppState>,
) -> AppResult<GoogleOAuthClientSummary> {
    let database = state.database.clone();
    let auth_config = state.auth_config.clone();
    run_database_task(move || -> AppResult<GoogleOAuthClientSummary> {
        let record = database.rename_google_oauth_client(&client_id, &display_name)?;
        summarize_record_with(&database, &auth_config, record)
    })
    .await
}

#[tauri::command]
pub(crate) async fn delete_google_oauth_client(
    client_id: String,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let database = state.database.clone();
    let auth_config = state.auth_config.clone();
    run_database_task(move || -> AppResult<()> {
        database.delete_google_oauth_client(&client_id)?;
        auth_config
            .remove_imported_client(&client_id)
            .map_err(AppError::from)
    })
    .await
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
            next_mldsa_verify_key_hash: None,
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
                mldsa_verify_key_hash: None,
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

        let database = Arc::new(Database::open_memory());
        let auth_config = AuthConfig::with_clients_for_test(None, None, vec![]);
        let staged = StagedGoogleOAuthClient::default();
        let secrets = Arc::new(MemSecrets::default());

        let staged_summary =
            stage_google_oauth_org_code_with(&database, &staged, &channel_only).unwrap();
        assert!(staged_summary.is_live_channel);
        assert!(!staged_summary.has_inline_oauth);
        assert!(staged_summary
            .source_summary
            .as_deref()
            .is_some_and(|s| s.starts_with("Folder")));

        let saved = save_staged_import_with(
            database.clone(),
            auth_config.clone(),
            &staged,
            secrets.clone(),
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
        assert!(staged.0.lock().unwrap().is_none());

        let logo = crate::org_channels::test_org_logo(3, 3);
        let logo_only = OrgManifest {
            google_oauth_clients: vec![],
            logo_png: Some(ByteBuf::from(logo.clone())),
            ..manifest
        };
        let bytes = seal_org_manifest(&signer, org_id_bytes, 2, None, &logo_only).unwrap();
        std::fs::write(dir.join(DEFAULT_MANIFEST_FILENAME), bytes).unwrap();
        let subscriber = Arc::new(Database::open_memory());
        let staged_summary =
            stage_google_oauth_org_code_with(&subscriber, &staged, &channel_only).unwrap();
        let saved = save_staged_import_with(
            subscriber.clone(),
            auth_config,
            &staged,
            secrets,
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

    struct FailOnSetSecrets {
        inner: Arc<MemSecrets>,
        fail_slot: String,
    }

    impl OrgSecretStore for FailOnSetSecrets {
        fn get(&self, account: &str) -> Result<Option<String>, String> {
            self.inner.get(account)
        }
        fn set(&self, account: &str, value: &str) -> Result<(), String> {
            if account == self.fail_slot {
                return Err("simulated keychain write failure".to_string());
            }
            self.inner.set(account, value)
        }
        fn delete(&self, account: &str) -> Result<(), String> {
            self.inner.delete(account)
        }
    }

    struct ThreadRecordingSecrets {
        inner: Arc<MemSecrets>,
        threads: Mutex<Vec<std::thread::ThreadId>>,
    }

    impl OrgSecretStore for ThreadRecordingSecrets {
        fn get(&self, account: &str) -> Result<Option<String>, String> {
            self.threads
                .lock()
                .unwrap()
                .push(std::thread::current().id());
            self.inner.get(account)
        }
        fn set(&self, account: &str, value: &str) -> Result<(), String> {
            self.threads
                .lock()
                .unwrap()
                .push(std::thread::current().id());
            self.inner.set(account, value)
        }
        fn delete(&self, account: &str) -> Result<(), String> {
            self.threads
                .lock()
                .unwrap()
                .push(std::thread::current().id());
            self.inner.delete(account)
        }
    }

    fn make_hybrid_org_code(
        org_id_bytes: [u8; ORG_ID_LEN],
        signer: &SigningKey,
        read_key: Option<[u8; ORG_READ_KEY_LEN]>,
        sources: Vec<OrgSource>,
        inline_client_id: &str,
        inline_client_secret: &str,
    ) -> String {
        encode_org_code(&OrgJoinCode {
            version: ORG_CODE_VERSION,
            org_id: ByteBuf::from(org_id_bytes.to_vec()),
            org_name: "Hybrid Org".to_string(),
            google_oauth: Some(OrgGoogleOAuth {
                client_id: inline_client_id.to_string(),
                client_secret: inline_client_secret.to_string(),
                project_id: Some("hybrid-proj".to_string()),
                display_name: Some("Hybrid Org".to_string()),
                domains: vec![],
            }),
            channel: Some(OrgChannel {
                verify_key: ByteBuf::from(signer.verifying_key().to_bytes().to_vec()),
                mldsa_verify_key_hash: None,
                read_key: read_key.map(|key| ByteBuf::from(key.to_vec())),
                sources,
                poll_interval_secs: None,
            }),
        })
        .unwrap()
    }

    fn write_signed_manifest(
        dir: &std::path::Path,
        signer: &SigningKey,
        org_id_bytes: [u8; ORG_ID_LEN],
        revision: u64,
        read_key: Option<&[u8; ORG_READ_KEY_LEN]>,
        client_id: &str,
        client_secret: &str,
    ) {
        let manifest = OrgManifest {
            published_at_ms: 1_800_000_000_000 + revision as i64,
            org_name: "Hybrid Org".to_string(),
            google_oauth_clients: vec![OrgGoogleOAuth {
                client_id: client_id.to_string(),
                client_secret: client_secret.to_string(),
                project_id: Some("hybrid-proj".to_string()),
                display_name: Some("Hybrid Org".to_string()),
                domains: vec![],
            }],
            next_verify_key: None,
            next_mldsa_verify_key_hash: None,
            logo_png: None,
        };
        let bytes = seal_org_manifest(signer, org_id_bytes, revision, read_key, &manifest).unwrap();
        std::fs::write(dir.join(DEFAULT_MANIFEST_FILENAME), bytes).unwrap();
    }

    #[tokio::test]
    async fn transient_db_error_preserves_staged_import_for_retry() {
        let temp = crate::test_util::TempDir::named("org-transient-db");
        let dir = temp.path().to_path_buf();
        let org_id_bytes = [0x71; ORG_ID_LEN];
        let signer = SigningKey::from_bytes(&[0x31; 32]);
        write_signed_manifest(
            &dir,
            &signer,
            org_id_bytes,
            1,
            None,
            "retry-1.apps.googleusercontent.com",
            "GOCSPX-retry-1",
        );
        let code = make_hybrid_org_code(
            org_id_bytes,
            &signer,
            None,
            vec![OrgSource {
                kind: "folder".to_string(),
                config_json: serde_json::json!({ "path": &dir }).to_string(),
                secrets_json: None,
            }],
            "retry-1.apps.googleusercontent.com",
            "GOCSPX-retry-1",
        );

        let database = Arc::new(Database::open_memory());
        let auth_config = AuthConfig::with_clients_for_test(None, None, vec![]);
        let staged = StagedGoogleOAuthClient::default();
        let secrets = Arc::new(MemSecrets::default());
        stage_google_oauth_org_code_with(&database, &staged, &code).unwrap();

        database
            .test_with_connection(|conn| {
                conn.execute_batch(
                    "ALTER TABLE org_subscriptions RENAME TO org_subscriptions_off;",
                )?;
                Ok(())
            })
            .unwrap();

        let err = save_staged_import_with(
            database.clone(),
            auth_config.clone(),
            &staged,
            secrets.clone(),
            "Hybrid Org",
            false,
            true,
        )
        .await
        .unwrap_err();
        assert!(!err.to_string().is_empty());
        assert!(staged.0.lock().unwrap().is_some());

        database
            .test_with_connection(|conn| {
                conn.execute_batch(
                    "ALTER TABLE org_subscriptions_off RENAME TO org_subscriptions;",
                )?;
                Ok(())
            })
            .unwrap();

        let saved = save_staged_import_with(
            database.clone(),
            auth_config,
            &staged,
            secrets,
            "Hybrid Org",
            false,
            true,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(saved.client_id, "retry-1.apps.googleusercontent.com");
        assert!(staged.0.lock().unwrap().is_none());
    }

    #[tokio::test]
    async fn db_write_failure_rolls_back_db_keychain_auth_and_restores_staged_import() {
        let temp = crate::test_util::TempDir::named("org-db-rollback");
        let dir = temp.path().to_path_buf();
        let org_id_bytes = [0x72; ORG_ID_LEN];
        let org_id_hex = hex_encode(org_id_bytes.as_slice());
        let signer = SigningKey::from_bytes(&[0x32; 32]);
        let read_key = [0x99; ORG_READ_KEY_LEN];
        write_signed_manifest(
            &dir,
            &signer,
            org_id_bytes,
            1,
            Some(&read_key),
            "db-rb.apps.googleusercontent.com",
            "GOCSPX-db-rb",
        );
        let code = make_hybrid_org_code(
            org_id_bytes,
            &signer,
            Some(read_key),
            vec![OrgSource {
                kind: "folder".to_string(),
                config_json: serde_json::json!({ "path": &dir }).to_string(),
                secrets_json: Some(r#"{"token":"s0"}"#.to_string()),
            }],
            "db-rb.apps.googleusercontent.com",
            "GOCSPX-db-rb",
        );

        let database = Arc::new(Database::open_memory());
        let auth_config = AuthConfig::with_clients_for_test(None, None, vec![]);
        let staged = StagedGoogleOAuthClient::default();
        let secrets = Arc::new(MemSecrets::default());
        stage_google_oauth_org_code_with(&database, &staged, &code).unwrap();

        database
            .test_with_connection(|conn| {
                conn.execute_batch(
                    "CREATE TRIGGER fail_oauth_insert
                     BEFORE INSERT ON google_oauth_clients
                     BEGIN
                         SELECT RAISE(ABORT, 'injected oauth insert failure');
                     END;",
                )?;
                Ok(())
            })
            .unwrap();

        let err = save_staged_import_with(
            database.clone(),
            auth_config.clone(),
            &staged,
            secrets.clone(),
            "Hybrid Org",
            false,
            true,
        )
        .await
        .unwrap_err();
        assert!(
            err.to_string().contains("injected oauth insert failure"),
            "{err}"
        );
        assert!(staged.0.lock().unwrap().is_some());
        assert!(database.list_org_subscriptions().unwrap().is_empty());
        assert!(database.list_google_oauth_clients().unwrap().is_empty());
        assert!(database.list_organizations().unwrap().is_empty());
        assert!(secrets.0.lock().unwrap().is_empty());
        assert!(auth_config
            .imported_client_secret("db-rb.apps.googleusercontent.com")
            .is_none());

        database
            .test_with_connection(|conn| {
                conn.execute_batch("DROP TRIGGER fail_oauth_insert;")?;
                Ok(())
            })
            .unwrap();

        let saved = save_staged_import_with(
            database.clone(),
            auth_config.clone(),
            &staged,
            secrets.clone(),
            "Hybrid Org",
            false,
            true,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(saved.client_id, "db-rb.apps.googleusercontent.com");
        assert!(staged.0.lock().unwrap().is_none());
        assert_eq!(database.list_org_subscriptions().unwrap().len(), 1);
        assert!(secrets
            .get(&sub_source_secret_slot(&org_id_hex, 0))
            .unwrap()
            .is_some());
    }

    #[tokio::test]
    async fn json_file_db_update_failure_restores_previous_secret_and_staged_slot() {
        let database = Arc::new(Database::open_memory());
        let client_id = "existing.apps.googleusercontent.com";
        database
            .upsert_google_oauth_client(client_id, "Original", Some("proj"))
            .unwrap();
        let existing_app =
            OAuthApp::google_with_credentials(client_id.to_string(), "GOCSPX-old".to_string())
                .unwrap();
        let auth_config = AuthConfig::with_clients_for_test(None, None, vec![existing_app]);
        let staged = StagedGoogleOAuthClient::default();
        let secrets = Arc::new(MemSecrets::default());

        let parsed = ParsedDesktopOAuthClient {
            client_id: client_id.to_string(),
            client_secret: "GOCSPX-new".to_string(),
            project_id: Some("proj".to_string()),
            suggested_name: "Updated".to_string(),
        };
        stage_json_client_with(&database, &staged, parsed).unwrap();

        database
            .test_with_connection(|conn| {
                conn.execute_batch(
                    "CREATE TRIGGER fail_oauth_update
                     BEFORE UPDATE ON google_oauth_clients
                     BEGIN
                         SELECT RAISE(ABORT, 'injected oauth update failure');
                     END;",
                )?;
                Ok(())
            })
            .unwrap();

        let err = save_staged_import_with(
            database.clone(),
            auth_config.clone(),
            &staged,
            secrets,
            "Updated",
            false,
            true,
        )
        .await
        .unwrap_err();
        assert!(
            err.to_string().contains("injected oauth update failure"),
            "{err}"
        );
        assert!(staged.0.lock().unwrap().is_some());
        assert_eq!(
            auth_config.imported_client_secret(client_id).as_deref(),
            Some("GOCSPX-old")
        );
    }

    #[tokio::test]
    async fn keychain_write_failure_rolls_back_new_and_overwritten_slots() {
        let temp = crate::test_util::TempDir::named("org-keychain-rb");
        let dir = temp.path().to_path_buf();
        let org_id_bytes = [0x73; ORG_ID_LEN];
        let org_id_hex = hex_encode(org_id_bytes.as_slice());
        let signer = SigningKey::from_bytes(&[0x33; 32]);
        let new_read_key = [0x44; ORG_READ_KEY_LEN];
        let old_read_key = [0x11; ORG_READ_KEY_LEN];
        write_signed_manifest(
            &dir,
            &signer,
            org_id_bytes,
            1,
            Some(&new_read_key),
            "kc-rb.apps.googleusercontent.com",
            "GOCSPX-kc-rb",
        );

        let code = make_hybrid_org_code(
            org_id_bytes,
            &signer,
            Some(new_read_key),
            vec![
                OrgSource {
                    kind: "folder".to_string(),
                    config_json: serde_json::json!({ "path": &dir }).to_string(),
                    secrets_json: Some(r#"{"token":"new-0"}"#.to_string()),
                },
                OrgSource {
                    kind: "https".to_string(),
                    config_json: r#"{"url":"https://org.example/org.cbor"}"#.to_string(),
                    secrets_json: Some(r#"{"bearer":"new-1"}"#.to_string()),
                },
            ],
            "kc-rb.apps.googleusercontent.com",
            "GOCSPX-kc-rb",
        );

        // Case 1: New subscription — rollback deletes read_key and source:0.
        let database = Arc::new(Database::open_memory());
        let auth_config = AuthConfig::with_clients_for_test(None, None, vec![]);
        let staged = StagedGoogleOAuthClient::default();
        let mem = Arc::new(MemSecrets::default());
        let fail_slot = sub_source_secret_slot(&org_id_hex, 1);
        let failing = Arc::new(FailOnSetSecrets {
            inner: mem.clone(),
            fail_slot: fail_slot.clone(),
        });
        stage_google_oauth_org_code_with(&database, &staged, &code).unwrap();

        let err = save_staged_import_with(
            database.clone(),
            auth_config.clone(),
            &staged,
            failing.clone(),
            "Hybrid Org",
            false,
            true,
        )
        .await
        .unwrap_err();
        assert!(
            err.to_string().contains("simulated keychain write failure"),
            "{err}"
        );
        assert!(staged.0.lock().unwrap().is_some());
        assert!(mem.0.lock().unwrap().is_empty());
        assert!(database.list_org_subscriptions().unwrap().is_empty());

        // Case 2: Existing subscription — rollback restores exact prior values.
        let read_slot = sub_read_key_slot(&org_id_hex);
        let src0_slot = sub_source_secret_slot(&org_id_hex, 0);
        mem.set(&read_slot, &hex_encode(old_read_key.as_slice()))
            .unwrap();
        mem.set(&src0_slot, r#"{"token":"old-0"}"#).unwrap();
        database
            .upsert_org_subscription(
                &org_id_hex,
                "Existing Org",
                &hex_encode(signer.verifying_key().to_bytes().as_slice()),
                None,
                true,
                &[OrgSourceMeta {
                    kind: "folder".to_string(),
                    config_json: serde_json::json!({ "path": &dir }).to_string(),
                    has_secrets: true,
                }],
                900,
            )
            .unwrap();

        let err = save_staged_import_with(
            database.clone(),
            auth_config,
            &staged,
            failing,
            "Hybrid Org",
            false,
            true,
        )
        .await
        .unwrap_err();
        assert!(
            err.to_string().contains("simulated keychain write failure"),
            "{err}"
        );
        assert!(staged.0.lock().unwrap().is_some());
        assert_eq!(
            mem.get(&read_slot).unwrap().as_deref(),
            Some(hex_encode(old_read_key.as_slice()).as_str())
        );
        assert_eq!(
            mem.get(&src0_slot).unwrap().as_deref(),
            Some(r#"{"token":"old-0"}"#)
        );
        assert!(mem.get(&fail_slot).unwrap().is_none());
        let preserved = database.get_org_subscription(&org_id_hex).unwrap().unwrap();
        assert_eq!(preserved.org_name, "Existing Org");
        assert_eq!(preserved.sources.len(), 1);
    }

    #[tokio::test]
    async fn hybrid_org_code_fails_closed_on_poll_or_signature_failure() {
        let temp = crate::test_util::TempDir::named("org-hybrid-fail");
        let missing_dir = temp.path().join("missing");
        let dir = temp.path().join("present");
        std::fs::create_dir_all(&dir).unwrap();
        let org_id_bytes = [0x74; ORG_ID_LEN];
        let signer = SigningKey::from_bytes(&[0x34; 32]);
        let wrong_signer = SigningKey::from_bytes(&[0x99; 32]);

        let database = Arc::new(Database::open_memory());
        let auth_config = AuthConfig::with_clients_for_test(None, None, vec![]);
        let staged = StagedGoogleOAuthClient::default();
        let secrets = Arc::new(MemSecrets::default());

        // Unreachable folder source with inline OAuth client must return Err and write nothing.
        let unreachable_code = make_hybrid_org_code(
            org_id_bytes,
            &signer,
            None,
            vec![OrgSource {
                kind: "folder".to_string(),
                config_json: serde_json::json!({ "path": &missing_dir }).to_string(),
                secrets_json: None,
            }],
            "inline-fail.apps.googleusercontent.com",
            "GOCSPX-inline-fail",
        );
        stage_google_oauth_org_code_with(&database, &staged, &unreachable_code).unwrap();
        assert!(save_staged_import_with(
            database.clone(),
            auth_config.clone(),
            &staged,
            secrets.clone(),
            "Hybrid Org",
            false,
            true,
        )
        .await
        .is_err());
        assert!(staged.0.lock().unwrap().is_some());
        assert!(database.list_org_subscriptions().unwrap().is_empty());
        assert!(database.list_google_oauth_clients().unwrap().is_empty());
        assert!(secrets.0.lock().unwrap().is_empty());

        // Tampered/wrong-signature manifest with inline OAuth client must return Err and write nothing.
        write_signed_manifest(
            &dir,
            &wrong_signer,
            org_id_bytes,
            1,
            None,
            "inline-sig.apps.googleusercontent.com",
            "GOCSPX-inline-sig",
        );
        let bad_sig_code = make_hybrid_org_code(
            org_id_bytes,
            &signer,
            None,
            vec![OrgSource {
                kind: "folder".to_string(),
                config_json: serde_json::json!({ "path": &dir }).to_string(),
                secrets_json: None,
            }],
            "inline-sig.apps.googleusercontent.com",
            "GOCSPX-inline-sig",
        );
        stage_google_oauth_org_code_with(&database, &staged, &bad_sig_code).unwrap();
        let err = save_staged_import_with(
            database.clone(),
            auth_config.clone(),
            &staged,
            secrets.clone(),
            "Hybrid Org",
            false,
            true,
        )
        .await
        .unwrap_err();
        assert!(
            err.to_string().to_lowercase().contains("signature"),
            "{err}"
        );
        assert!(staged.0.lock().unwrap().is_some());
        assert!(database.list_org_subscriptions().unwrap().is_empty());
        assert!(database.list_google_oauth_clients().unwrap().is_empty());
        assert!(secrets.0.lock().unwrap().is_empty());

        // Valid reachable manifest succeeds and clears the staged slot.
        write_signed_manifest(
            &dir,
            &signer,
            org_id_bytes,
            1,
            None,
            "inline-ok.apps.googleusercontent.com",
            "GOCSPX-inline-ok",
        );
        let valid_code = make_hybrid_org_code(
            org_id_bytes,
            &signer,
            None,
            vec![OrgSource {
                kind: "folder".to_string(),
                config_json: serde_json::json!({ "path": &dir }).to_string(),
                secrets_json: None,
            }],
            "inline-ok.apps.googleusercontent.com",
            "GOCSPX-inline-ok",
        );
        stage_google_oauth_org_code_with(&database, &staged, &valid_code).unwrap();
        let saved = save_staged_import_with(
            database.clone(),
            auth_config,
            &staged,
            secrets,
            "Hybrid Org",
            false,
            true,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(saved.client_id, "inline-ok.apps.googleusercontent.com");
        assert!(staged.0.lock().unwrap().is_none());
        assert_eq!(database.list_org_subscriptions().unwrap().len(), 1);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn save_staged_import_runs_secret_store_off_async_worker_thread() {
        let temp = crate::test_util::TempDir::named("org-off-worker");
        let dir = temp.path().to_path_buf();
        let org_id_bytes = [0x75; ORG_ID_LEN];
        let signer = SigningKey::from_bytes(&[0x35; 32]);
        let read_key = [0x55; ORG_READ_KEY_LEN];
        write_signed_manifest(
            &dir,
            &signer,
            org_id_bytes,
            1,
            Some(&read_key),
            "worker-test.apps.googleusercontent.com",
            "GOCSPX-worker",
        );
        let code = make_hybrid_org_code(
            org_id_bytes,
            &signer,
            Some(read_key),
            vec![OrgSource {
                kind: "folder".to_string(),
                config_json: serde_json::json!({ "path": &dir }).to_string(),
                secrets_json: Some(r#"{"token":"sec"}"#.to_string()),
            }],
            "worker-test.apps.googleusercontent.com",
            "GOCSPX-worker",
        );

        let async_thread = std::thread::current().id();
        let database = Arc::new(Database::open_memory());
        let auth_config = AuthConfig::with_clients_for_test(None, None, vec![]);
        let staged = StagedGoogleOAuthClient::default();
        let recorder = Arc::new(ThreadRecordingSecrets {
            inner: Arc::new(MemSecrets::default()),
            threads: Mutex::new(Vec::new()),
        });
        stage_google_oauth_org_code_with(&database, &staged, &code).unwrap();

        save_staged_import_with(
            database,
            auth_config,
            &staged,
            recorder.clone(),
            "Hybrid Org",
            false,
            true,
        )
        .await
        .unwrap()
        .unwrap();

        let observed = recorder.threads.lock().unwrap();
        assert!(!observed.is_empty());
        assert!(observed.iter().all(|thread_id| *thread_id != async_thread));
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
