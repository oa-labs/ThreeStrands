//! Native commands for Tier-2 live organization channels:
//! - Employee subscriptions (`list_org_subscriptions`, `poll_org_subscription_now`, `unsubscribe_org_channel`)
//! - Admin signing & publishing (`list_managed_org_channels`, `create_managed_org_channel`,
//!   `publish_managed_org_channel`, `export_managed_org_join_code`, `delete_managed_org_channel`)

use std::path::PathBuf;
use std::time::Instant;

use base64::{engine::general_purpose::STANDARD, Engine};
use chrono::Utc;
use rand::Rng;
use serde::{Deserialize, Serialize};
use serde_bytes::ByteBuf;
use tauri::{Manager, State};
use threestrands_sync_envelope::limits::{
    MAX_ORG_LOGO_PNG_BYTES, MAX_ORG_NAME_CHARS, MLDSA_SEED_LEN, ORG_MLDSA_VERIFY_KEY_HASH_LEN,
};
use threestrands_sync_envelope::{
    encode_org_code, generate_mldsa_seed, generate_org_id, mldsa_verifying_key_from_seed,
    org_mldsa_verify_key_hash, os_rng, seal_org_manifest, seal_org_manifest_v2,
    HybridSigningKey, OrgChannel, OrgGoogleOAuth, OrgJoinCode, OrgManifest, OrgSource, SigningKey,
    ORG_CODE_VERSION, ORG_CODE_VERSION_V2, ORG_ID_LEN, ORG_READ_KEY_LEN,
};

use crate::auth::AuthConfig;
use crate::db::org_channels::{ManagedOrgChannelRecord, OrgSourceMeta, OrgSubscriptionRecord};
use crate::db::Database;
use crate::org_channels::{
    admin_mldsa_seed_slot, admin_read_key_slot, admin_signing_key_slot, admin_source_secret_slot,
    clamp_poll_interval, clean_organization_name, hex_decode, hex_encode, load_admin_mldsa_seed,
    load_admin_read_key, load_admin_signing_key, poll_and_apply_subscription, save_admin_keys,
    save_admin_mldsa_seed, sub_read_key_slot, sub_source_secret_slot, summarize_sources,
    validate_org_logo, FolderSourceConfig, KeychainOrgSecretStore, OrgSecretStore, S3SourceConfig,
    DEFAULT_MANIFEST_FILENAME,
};
use crate::s3_transport::{S3Config, S3Credentials, S3Transport};
use crate::{run_database_task, AppError, AppResult, AppState};

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OrgSubscriptionSummary {
    pub org_id: String,
    pub org_name: String,
    pub verify_key_hex: String,
    pub has_read_key: bool,
    pub source_summary: String,
    pub poll_interval_secs: u32,
    pub last_revision: u64,
    pub last_polled_at: Option<String>,
    pub last_applied_at: Option<String>,
    pub last_error: Option<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ManagedOrgChannelSummary {
    pub org_id: String,
    pub org_name: String,
    pub verify_key_hex: String,
    pub has_read_key: bool,
    pub source_kind: String,
    pub source_summary: String,
    pub poll_interval_secs: u32,
    pub published_revision: u64,
    pub last_published_at: Option<String>,
    pub client_ids: Vec<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CreateManagedOrgChannelRequest {
    pub org_id: Option<String>,
    pub org_name: String,
    pub logo_png_base64: Option<String>,
    pub client_ids: Vec<String>,
    pub encrypted: bool,
    pub source_kind: String,
    pub https_url: Option<String>,
    pub https_bearer_token: Option<String>,
    pub folder_path: Option<String>,
    pub s3_endpoint: Option<String>,
    pub s3_region: Option<String>,
    pub s3_bucket: Option<String>,
    pub s3_prefix: Option<String>,
    pub s3_path_style: Option<bool>,
    pub s3_object_key: Option<String>,
    pub s3_access_key_id: Option<String>,
    pub s3_secret_access_key: Option<String>,
    pub s3_session_token: Option<String>,
    pub poll_interval_secs: Option<u32>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PublishOrgManifestResult {
    pub channel: ManagedOrgChannelSummary,
    pub output_path: String,
}

fn subscription_summary(record: OrgSubscriptionRecord) -> OrgSubscriptionSummary {
    let source_summary =
        summarize_sources(&record.sources).unwrap_or_else(|| "Organization source".to_string());
    OrgSubscriptionSummary {
        org_id: record.org_id,
        org_name: record.org_name,
        verify_key_hex: record.verify_key_hex,
        has_read_key: record.has_read_key,
        source_summary,
        poll_interval_secs: record.poll_interval_secs,
        last_revision: record.last_revision,
        last_polled_at: record.last_polled_at,
        last_applied_at: record.last_applied_at,
        last_error: record.last_error,
        created_at: record.created_at,
    }
}

fn managed_summary(record: ManagedOrgChannelRecord) -> ManagedOrgChannelSummary {
    let source_kind = record
        .sources
        .first()
        .map(|s| s.kind.clone())
        .unwrap_or_else(|| "https".to_string());
    let source_summary =
        summarize_sources(&record.sources).unwrap_or_else(|| "Organization source".to_string());
    ManagedOrgChannelSummary {
        org_id: record.org_id,
        org_name: record.org_name,
        verify_key_hex: record.verify_key_hex,
        has_read_key: record.has_read_key,
        source_kind,
        source_summary,
        poll_interval_secs: record.poll_interval_secs,
        published_revision: record.published_revision,
        last_published_at: record.last_published_at,
        client_ids: record.client_ids,
        created_at: record.created_at,
    }
}

fn build_managed_source(
    request: &CreateManagedOrgChannelRequest,
) -> AppResult<(OrgSourceMeta, Option<String>)> {
    match request.source_kind.trim() {
        "https" => {
            let raw_url = request
                .https_url
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| AppError::message("Enter the HTTPS manifest URL."))?;
            let parsed = url::Url::parse(raw_url)
                .map_err(|_| AppError::message("Enter a valid HTTPS URL."))?;
            if parsed.scheme() != "https" {
                return Err(AppError::message(
                    "Organization channel URLs must start with https://.",
                ));
            }
            let bearer = request
                .https_bearer_token
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let secret_json =
                bearer.map(|token| serde_json::json!({ "bearer": token }).to_string());
            let meta = OrgSourceMeta {
                kind: "https".to_string(),
                config_json: serde_json::json!({ "url": raw_url }).to_string(),
                has_secrets: secret_json.is_some(),
            };
            Ok((meta, secret_json))
        }
        "folder" => {
            let path = request
                .folder_path
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| AppError::message("Choose a folder or manifest file path."))?;
            let meta = OrgSourceMeta {
                kind: "folder".to_string(),
                config_json: serde_json::to_string(&FolderSourceConfig {
                    path: path.to_string(),
                    label: None,
                })
                .map_err(|err| AppError::message(err.to_string()))?,
                has_secrets: false,
            };
            Ok((meta, None))
        }
        "s3" => {
            let s3 = S3Config {
                endpoint: request
                    .s3_endpoint
                    .as_deref()
                    .map(str::trim)
                    .unwrap_or("")
                    .to_string(),
                region: request
                    .s3_region
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("auto")
                    .to_string(),
                bucket: request
                    .s3_bucket
                    .as_deref()
                    .map(str::trim)
                    .unwrap_or("")
                    .to_string(),
                prefix: request
                    .s3_prefix
                    .as_deref()
                    .map(str::trim)
                    .unwrap_or("")
                    .to_string(),
                path_style: request.s3_path_style.unwrap_or(false),
                label: None,
            };
            let creds = S3Credentials {
                access_key_id: request
                    .s3_access_key_id
                    .as_deref()
                    .map(str::trim)
                    .unwrap_or("")
                    .to_string(),
                secret_access_key: request
                    .s3_secret_access_key
                    .as_deref()
                    .map(str::trim)
                    .unwrap_or("")
                    .to_string(),
                session_token: request
                    .s3_session_token
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string),
            };
            S3Transport::new("org-channel-validate", &s3, &creds)
                .map_err(|err| AppError::message(format!("Invalid S3 configuration: {err}")))?;
            let cfg = S3SourceConfig {
                s3,
                object_key: request
                    .s3_object_key
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string),
            };
            let secret_json =
                serde_json::to_string(&creds).map_err(|err| AppError::message(err.to_string()))?;
            let meta = OrgSourceMeta {
                kind: "s3".to_string(),
                config_json: serde_json::to_string(&cfg)
                    .map_err(|err| AppError::message(err.to_string()))?,
                has_secrets: true,
            };
            Ok((meta, Some(secret_json)))
        }
        other => Err(AppError::message(format!(
            "Unsupported organization source kind: {other}"
        ))),
    }
}

fn resolve_org_oauth_clients(
    database: &Database,
    auth_config: &AuthConfig,
    client_ids: &[String],
) -> AppResult<Vec<OrgGoogleOAuth>> {
    let mut clients = Vec::with_capacity(client_ids.len());
    for client_id in client_ids {
        let record = database
            .get_google_oauth_client(client_id)?
            .ok_or_else(|| AppError::message(format!("OAuth client {client_id} was not found.")))?;
        let client_secret = auth_config
            .imported_client_secret(client_id)
            .ok_or_else(|| {
                AppError::message(format!(
                    "The OAuth client secret for {} is missing on this device.",
                    record.display_name
                ))
            })?;
        let display_name = {
            let trimmed = record.display_name.trim();
            if trimmed.is_empty() || trimmed.chars().count() > MAX_ORG_NAME_CHARS {
                None
            } else {
                Some(trimmed.to_string())
            }
        };
        clients.push(OrgGoogleOAuth {
            client_id: record.client_id,
            client_secret,
            project_id: record.project_id,
            display_name,
            domains: vec![],
        });
    }
    Ok(clients)
}

fn create_managed_org_channel_with(
    database: &Database,
    auth_config: &AuthConfig,
    secrets: &dyn OrgSecretStore,
    request: CreateManagedOrgChannelRequest,
) -> AppResult<ManagedOrgChannelSummary> {
    // Creating updates for a local organization reuses its ID. Serialize
    // setup so a second request cannot replace the first request's keys.
    static CREATE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _create = CREATE_LOCK
        .lock()
        .map_err(|_| AppError::message("Organization setup is unavailable."))?;
    let (org_id_hex, org_name) = match request.org_id.as_deref() {
        Some(org_id) => (org_id.to_owned(), database.local_organization_name(org_id)?),
        None => (
            hex_encode(&generate_org_id()),
            clean_organization_name(&request.org_name)
                .map_err(AppError::message)?
                .to_owned(),
        ),
    };
    let logo = request
        .logo_png_base64
        .as_deref()
        .map(|encoded| {
            if encoded.len() > MAX_ORG_LOGO_PNG_BYTES.div_ceil(3) * 4 {
                return Err(AppError::message(
                    "The organization logo must be 128 KB or smaller.",
                ));
            }
            let bytes = STANDARD
                .decode(encoded)
                .map_err(|_| AppError::message("The organization logo is not a valid PNG."))?;
            validate_org_logo(&bytes).map_err(AppError::message)?;
            Ok(bytes)
        })
        .transpose()?;
    let _ = resolve_org_oauth_clients(database, auth_config, &request.client_ids)?;
    let (source_meta, source_secret) = build_managed_source(&request)?;

    let signing_key = SigningKey::generate(&mut os_rng());
    let mldsa_seed = generate_mldsa_seed();
    let verify_key_hex = hex_encode(&signing_key.verifying_key().to_bytes());
    let mldsa_verify_key_hash_hex = hex_encode(&org_mldsa_verify_key_hash(
        &mldsa_verifying_key_from_seed(&mldsa_seed),
    ));
    let read_key = if request.encrypted {
        let mut key = [0u8; ORG_READ_KEY_LEN];
        os_rng().fill_bytes(&mut key);
        Some(key)
    } else {
        None
    };

    let credential_started = Instant::now();
    let saved_credentials = save_admin_keys(secrets, &org_id_hex, &signing_key, read_key.as_ref())
        .and_then(|()| save_admin_mldsa_seed(secrets, &org_id_hex, &mldsa_seed))
        .and_then(|()| {
            if let Some(sec) = source_secret {
                secrets.set(&admin_source_secret_slot(&org_id_hex, 0), &sec)?;
            }
            Ok(())
        });
    log::info!(
        target: "organization_setup",
        "Team credential write finished in {} ms (success={})",
        credential_started.elapsed().as_millis(),
        saved_credentials.is_ok()
    );
    if let Err(err) = saved_credentials {
        let _ = secrets.delete(&admin_signing_key_slot(&org_id_hex));
        let _ = secrets.delete(&admin_mldsa_seed_slot(&org_id_hex));
        let _ = secrets.delete(&admin_read_key_slot(&org_id_hex));
        let _ = secrets.delete(&admin_source_secret_slot(&org_id_hex, 0));
        return Err(AppError::message(err));
    }

    let poll_interval_secs = clamp_poll_interval(request.poll_interval_secs);
    let database_started = Instant::now();
    let inserted = database.insert_managed_org_channel(
        &org_id_hex,
        &org_name,
        &verify_key_hex,
        Some(&mldsa_verify_key_hash_hex),
        read_key.is_some(),
        &[source_meta],
        poll_interval_secs,
        &request.client_ids,
        logo.as_deref(),
    );
    log::info!(
        target: "organization_setup",
        "Team database write finished in {} ms (success={})",
        database_started.elapsed().as_millis(),
        inserted.is_ok()
    );
    let record = match inserted {
        Ok(record) => record,
        Err(err) => {
            let _ = secrets.delete(&admin_signing_key_slot(&org_id_hex));
            let _ = secrets.delete(&admin_mldsa_seed_slot(&org_id_hex));
            let _ = secrets.delete(&admin_read_key_slot(&org_id_hex));
            let _ = secrets.delete(&admin_source_secret_slot(&org_id_hex, 0));
            return Err(err.into());
        }
    };
    Ok(managed_summary(record))
}

type PreparedManifest = (
    ManagedOrgChannelRecord,
    Vec<u8>,
    u64,
    Vec<String>,
    Option<SigningKey>,
    String,
    Option<[u8; MLDSA_SEED_LEN]>,
    Option<String>,
);

fn prepare_manifest_for_publish(
    database: &Database,
    auth_config: &AuthConfig,
    secrets: &dyn OrgSecretStore,
    org_id: &str,
    client_ids: Option<Vec<String>>,
    rotate_signing_key: bool,
) -> AppResult<PreparedManifest> {
    let channel = database
        .get_managed_org_channel(org_id)?
        .ok_or_else(|| AppError::message("Managed organization channel not found."))?;
    let effective_client_ids = client_ids.unwrap_or_else(|| channel.client_ids.clone());
    let google_oauth_clients =
        resolve_org_oauth_clients(database, auth_config, &effective_client_ids)?;
    let current_signing_key = load_admin_signing_key(secrets, org_id).map_err(AppError::message)?;
    let read_key = if channel.has_read_key {
        let Some(key) = load_admin_read_key(secrets, org_id).map_err(AppError::message)? else {
            return Err(AppError::message(
                "Organization read key is missing from this device's keychain.",
            ));
        };
        Some(key)
    } else {
        None
    };

    let revision = channel.published_revision + 1;
    let org_id_bytes =
        hex_decode::<ORG_ID_LEN>(org_id, "organization ID").map_err(AppError::message)?;
    let next_signing_key = rotate_signing_key.then(|| SigningKey::generate(&mut os_rng()));
    let next_verify_key_hex = next_signing_key
        .as_ref()
        .map(|k| hex_encode(&k.verifying_key().to_bytes()))
        .unwrap_or_else(|| channel.verify_key_hex.clone());

    let (envelope_bytes, next_mldsa_seed, next_mldsa_verify_key_hash_hex) =
        if channel.mldsa_verify_key_hash_hex.is_some() {
            let current_mldsa_seed = load_admin_mldsa_seed(secrets, org_id)
                .map_err(AppError::message)?
                .ok_or_else(|| {
                    AppError::message(
                        "Organization ML-DSA signing key is missing on this device.",
                    )
                })?;
            let current_hybrid = HybridSigningKey::from_parts(current_signing_key, current_mldsa_seed);
            let next_mldsa_seed = rotate_signing_key.then(generate_mldsa_seed);
            let next_mldsa_hash = next_mldsa_seed
                .as_ref()
                .map(|seed| org_mldsa_verify_key_hash(&mldsa_verifying_key_from_seed(seed)));
            let next_mldsa_hash_hex = next_mldsa_hash
                .as_ref()
                .map(hex_encode)
                .or_else(|| channel.mldsa_verify_key_hash_hex.clone());
            let manifest = OrgManifest {
                published_at_ms: Utc::now().timestamp_millis(),
                org_name: channel.org_name.clone(),
                google_oauth_clients,
                logo_png: database.organization_logo(org_id)?.map(ByteBuf::from),
                next_verify_key: next_signing_key
                    .as_ref()
                    .map(|k| ByteBuf::from(k.verifying_key().to_bytes().to_vec())),
                next_mldsa_verify_key_hash: next_mldsa_hash
                    .as_ref()
                    .map(|h| ByteBuf::from(h.to_vec())),
            };
            let bytes = seal_org_manifest_v2(
                &current_hybrid,
                org_id_bytes,
                revision,
                read_key.as_ref(),
                &manifest,
            )
            .map_err(|err| AppError::message(err.to_string()))?;
            (bytes, next_mldsa_seed, next_mldsa_hash_hex)
        } else {
            let manifest = OrgManifest {
                published_at_ms: Utc::now().timestamp_millis(),
                org_name: channel.org_name.clone(),
                google_oauth_clients,
                logo_png: database.organization_logo(org_id)?.map(ByteBuf::from),
                next_verify_key: next_signing_key
                    .as_ref()
                    .map(|k| ByteBuf::from(k.verifying_key().to_bytes().to_vec())),
                next_mldsa_verify_key_hash: None,
            };
            let bytes = seal_org_manifest(
                &current_signing_key,
                org_id_bytes,
                revision,
                read_key.as_ref(),
                &manifest,
            )
            .map_err(|err| AppError::message(err.to_string()))?;
            (bytes, None, None)
        };

    Ok((
        channel,
        envelope_bytes,
        revision,
        effective_client_ids,
        next_signing_key,
        next_verify_key_hex,
        next_mldsa_seed,
        next_mldsa_verify_key_hash_hex,
    ))
}

fn export_managed_org_join_code_with(
    database: &Database,
    auth_config: &AuthConfig,
    secrets: &dyn OrgSecretStore,
    org_id: &str,
    include_inline_oauth: bool,
) -> AppResult<String> {
    let channel = database
        .get_managed_org_channel(org_id)?
        .ok_or_else(|| AppError::message("Managed organization channel not found."))?;
    let org_id_bytes =
        hex_decode::<ORG_ID_LEN>(&channel.org_id, "organization ID").map_err(AppError::message)?;
    let verify_key_bytes = hex_decode::<32>(&channel.verify_key_hex, "organization verify key")
        .map_err(AppError::message)?;
    let read_key = if channel.has_read_key {
        let Some(key) = load_admin_read_key(secrets, &channel.org_id).map_err(AppError::message)?
        else {
            return Err(AppError::message(
                "Organization read key is missing from this device's keychain.",
            ));
        };
        Some(ByteBuf::from(key.to_vec()))
    } else {
        None
    };

    let mut wire_sources = Vec::with_capacity(channel.sources.len());
    for (idx, source) in channel.sources.iter().enumerate() {
        let secrets_json = if source.has_secrets {
            secrets
                .get(&admin_source_secret_slot(&channel.org_id, idx))
                .map_err(AppError::message)?
        } else {
            None
        };
        wire_sources.push(OrgSource {
            kind: source.kind.clone(),
            config_json: source.config_json.clone(),
            secrets_json,
        });
    }

    let google_oauth = if include_inline_oauth {
        let clients = resolve_org_oauth_clients(database, auth_config, &channel.client_ids)?;
        clients.into_iter().next()
    } else {
        None
    };

    let (version, mldsa_verify_key_hash) = match channel.mldsa_verify_key_hash_hex.as_deref() {
        Some(hash_hex) => {
            let hash_bytes = hex_decode::<ORG_MLDSA_VERIFY_KEY_HASH_LEN>(
                hash_hex,
                "organization ML-DSA verify key hash",
            )
            .map_err(AppError::message)?;
            (ORG_CODE_VERSION_V2, Some(ByteBuf::from(hash_bytes.to_vec())))
        }
        None => (ORG_CODE_VERSION, None),
    };

    let org_code = OrgJoinCode {
        version,
        org_id: ByteBuf::from(org_id_bytes.to_vec()),
        org_name: channel.org_name,
        google_oauth,
        channel: Some(OrgChannel {
            verify_key: ByteBuf::from(verify_key_bytes.to_vec()),
            mldsa_verify_key_hash,
            read_key,
            sources: wire_sources,
            poll_interval_secs: Some(channel.poll_interval_secs),
        }),
    };
    encode_org_code(&org_code).map_err(|err| AppError::message(err.to_string()))
}

#[tauri::command]
pub(crate) async fn list_org_subscriptions(
    state: State<'_, AppState>,
) -> AppResult<Vec<OrgSubscriptionSummary>> {
    let database = state.database.clone();
    let records = run_database_task(move || database.list_org_subscriptions()).await?;
    Ok(records.into_iter().map(subscription_summary).collect())
}

#[tauri::command]
pub(crate) async fn poll_org_subscription_now(
    org_id: String,
    state: State<'_, AppState>,
) -> AppResult<OrgSubscriptionSummary> {
    poll_and_apply_subscription(
        &state.database,
        &state.auth_config,
        &KeychainOrgSecretStore,
        &org_id,
        false,
        false,
    )
    .await
    .map_err(AppError::message)?;
    let database = state.database.clone();
    let record = run_database_task(move || database.get_org_subscription(&org_id))
        .await?
        .ok_or_else(|| AppError::message("Organization subscription not found."))?;
    Ok(subscription_summary(record))
}

#[tauri::command]
pub(crate) async fn unsubscribe_org_channel(
    org_id: String,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let database = state.database.clone();
    run_database_task(move || {
        let secrets = KeychainOrgSecretStore;
        unsubscribe_org_channel_with(&database, &secrets, &org_id)
    })
    .await
}

fn unsubscribe_org_channel_with(
    database: &Database,
    secrets: &dyn OrgSecretStore,
    org_id: &str,
) -> AppResult<()> {
    let existing = database.get_org_subscription(org_id)?;
    // Remove keychain secrets before the row that records their source slot
    // indices. If a keychain delete fails, the row stays so a retry can still
    // find and remove every remaining secret.
    secrets
        .delete(&sub_read_key_slot(org_id))
        .map_err(AppError::message)?;
    if let Some(sub) = &existing {
        for idx in 0..sub.sources.len() {
            secrets
                .delete(&sub_source_secret_slot(org_id, idx))
                .map_err(AppError::message)?;
        }
    }
    database.delete_org_subscription(org_id)?;
    Ok(())
}

#[tauri::command]
pub(crate) async fn list_managed_org_channels(
    state: State<'_, AppState>,
) -> AppResult<Vec<ManagedOrgChannelSummary>> {
    let database = state.database.clone();
    let records = run_database_task(move || database.list_managed_org_channels()).await?;
    Ok(records.into_iter().map(managed_summary).collect())
}

#[tauri::command]
pub(crate) async fn create_managed_org_channel(
    request: CreateManagedOrgChannelRequest,
    app: tauri::AppHandle,
) -> AppResult<ManagedOrgChannelSummary> {
    let started = Instant::now();
    log::info!(target: "organization_setup", "Team setup save requested");
    let result = tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        create_managed_org_channel_with(
            &state.database,
            &state.auth_config,
            &KeychainOrgSecretStore,
            request,
        )
    })
    .await
    .map_err(|_| AppError::message("Could not save team setup."))?;
    log::info!(
        target: "organization_setup",
        "Team setup save finished in {} ms (success={})",
        started.elapsed().as_millis(),
        result.is_ok()
    );
    result
}

#[tauri::command]
pub(crate) async fn publish_managed_org_channel(
    org_id: String,
    client_ids: Option<Vec<String>>,
    rotate_signing_key: bool,
    state: State<'_, AppState>,
) -> AppResult<PublishOrgManifestResult> {
    let (
        channel,
        envelope_bytes,
        revision,
        effective_client_ids,
        next_signing_key,
        next_verify_hex,
        next_mldsa_seed,
        next_mldsa_hash_hex,
    ) = {
        let database = state.database.clone();
        let auth_config = state.auth_config.clone();
        let org_id_for_prepare = org_id.clone();
        run_database_task(move || -> AppResult<_> {
            let secrets = KeychainOrgSecretStore;
            prepare_manifest_for_publish(
                &database,
                &auth_config,
                &secrets,
                &org_id_for_prepare,
                client_ids,
                rotate_signing_key,
            )
        })
        .await?
    };

    let target_path: PathBuf = match channel.sources.first().map(|s| s.kind.as_str()) {
        Some("folder") => {
            let cfg: FolderSourceConfig = serde_json::from_str(&channel.sources[0].config_json)
                .map_err(|_| {
                    AppError::message("Invalid folder source configuration for this channel.")
                })?;
            folder_manifest_target(cfg.path.trim()).await?
        }
        _ => {
            let Some(file) = rfd::AsyncFileDialog::new()
                .set_title("Save Signed Organization Manifest")
                .set_file_name(DEFAULT_MANIFEST_FILENAME)
                .add_filter("ThreeStrands Organization Manifest", &["cbor"])
                .save_file()
                .await
            else {
                return Err(AppError::message("Publish cancelled."));
            };
            file.path().to_path_buf()
        }
    };

    tokio::fs::write(&target_path, &envelope_bytes)
        .await
        .map_err(|err| {
            AppError::message(format!(
                "Could not write organization manifest to {}: {err}",
                target_path.display()
            ))
        })?;

    let updated = {
        let database = state.database.clone();
        let org_id_for_record = org_id.clone();
        let org_name_for_record = channel.org_name.clone();
        run_database_task(move || -> AppResult<_> {
            let secrets = KeychainOrgSecretStore;
            if let Some(new_key) = next_signing_key.as_ref() {
                secrets
                    .set(
                        &admin_signing_key_slot(&org_id_for_record),
                        &hex_encode(&new_key.to_bytes()),
                    )
                    .map_err(AppError::message)?;
            }
            if let Some(new_seed) = next_mldsa_seed.as_ref() {
                save_admin_mldsa_seed(&secrets, &org_id_for_record, new_seed)
                    .map_err(AppError::message)?;
            }
            Ok(database.record_managed_org_publish(
                &org_id_for_record,
                &org_name_for_record,
                &next_verify_hex,
                next_mldsa_hash_hex.as_deref(),
                revision,
                &effective_client_ids,
            )?)
        })
        .await?
    };

    Ok(PublishOrgManifestResult {
        channel: managed_summary(updated),
        output_path: target_path.to_string_lossy().to_string(),
    })
}

#[tauri::command]
pub(crate) async fn export_managed_org_join_code(
    org_id: String,
    include_inline_oauth: bool,
    state: State<'_, AppState>,
) -> AppResult<String> {
    let database = state.database.clone();
    let auth_config = state.auth_config.clone();
    run_database_task(move || {
        let secrets = KeychainOrgSecretStore;
        export_managed_org_join_code_with(
            &database,
            &auth_config,
            &secrets,
            &org_id,
            include_inline_oauth,
        )
    })
    .await
}

#[tauri::command]
pub(crate) async fn delete_managed_org_channel(
    org_id: String,
    state: State<'_, AppState>,
) -> AppResult<()> {
    let database = state.database.clone();
    run_database_task(move || {
        let secrets = KeychainOrgSecretStore;
        delete_managed_org_channel_with(&database, &secrets, &org_id)
    })
    .await
}

fn delete_managed_org_channel_with(
    database: &Database,
    secrets: &dyn OrgSecretStore,
    org_id: &str,
) -> AppResult<()> {
    let existing = database.get_managed_org_channel(org_id)?;
    secrets
        .delete(&admin_signing_key_slot(org_id))
        .map_err(AppError::message)?;
    secrets
        .delete(&admin_mldsa_seed_slot(org_id))
        .map_err(AppError::message)?;
    secrets
        .delete(&admin_read_key_slot(org_id))
        .map_err(AppError::message)?;
    if let Some(channel) = &existing {
        for idx in 0..channel.sources.len() {
            secrets
                .delete(&admin_source_secret_slot(org_id, idx))
                .map_err(AppError::message)?;
        }
    }
    database.delete_managed_org_channel(org_id)?;
    Ok(())
}

async fn folder_manifest_target(configured: &str) -> AppResult<PathBuf> {
    let path = PathBuf::from(configured);
    match tokio::fs::metadata(&path).await {
        Ok(metadata) if metadata.is_dir() => Ok(path.join(DEFAULT_MANIFEST_FILENAME)),
        Err(_) if !configured.ends_with(".cbor") => {
            tokio::fs::create_dir_all(&path)
                .await
                .map_err(|error| AppError::message(format!("Could not create folder: {error}")))?;
            Ok(path.join(DEFAULT_MANIFEST_FILENAME))
        }
        _ => Ok(path),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Mutex;

    use threestrands_sync_envelope::{decode_org_code, open_org_manifest_v2, VerifyingKey};

    use super::*;
    use crate::auth::OAuthApp;

    #[tokio::test]
    async fn missing_manifest_folder_is_created_and_uses_the_default_filename() {
        let temp = crate::test_util::TempDir::new();
        let folder = temp.join("new-manifest-folder");
        let target = folder_manifest_target(folder.to_str().unwrap())
            .await
            .unwrap();
        assert_eq!(target, folder.join(DEFAULT_MANIFEST_FILENAME));
        assert!(tokio::fs::metadata(folder).await.unwrap().is_dir());
    }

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

    struct FailDeleteSecrets<'a> {
        inner: &'a MemSecrets,
        fail_slot: &'a str,
    }

    impl OrgSecretStore for FailDeleteSecrets<'_> {
        fn get(&self, account: &str) -> Result<Option<String>, String> {
            self.inner.get(account)
        }
        fn set(&self, account: &str, value: &str) -> Result<(), String> {
            self.inner.set(account, value)
        }
        fn delete(&self, account: &str) -> Result<(), String> {
            if account == self.fail_slot {
                return Err("simulated keychain failure".to_string());
            }
            self.inner.delete(account)
        }
    }

    #[test]
    fn saves_a_new_team_logo_only_after_validating_it() {
        let database = Database::open_memory();
        let auth = AuthConfig::with_clients_for_test(None, None, vec![]);
        let secrets = MemSecrets::default();
        let mut request: CreateManagedOrgChannelRequest =
            serde_json::from_value(serde_json::json!({
                "orgName": "River Design",
                "logoPngBase64": STANDARD.encode(b"not a PNG"),
                "clientIds": [],
                "encrypted": true,
                "sourceKind": "https",
                "httpsUrl": "https://config.example.org/team.cbor",
            }))
            .unwrap();

        assert!(
            create_managed_org_channel_with(&database, &auth, &secrets, request.clone()).is_err()
        );
        assert!(database.list_organizations().unwrap().is_empty());
        assert!(database.list_managed_org_channels().unwrap().is_empty());
        assert!(secrets.0.lock().unwrap().is_empty());

        let logo = crate::org_channels::test_org_logo(2, 2);
        request.logo_png_base64 = Some(STANDARD.encode(&logo));
        let channel = create_managed_org_channel_with(&database, &auth, &secrets, request).unwrap();
        assert_eq!(
            database.organization_logo(&channel.org_id).unwrap(),
            Some(logo)
        );
    }

    #[test]
    fn creates_publishes_with_key_rotation_and_exports_managed_join_code() {
        let database = Database::open_memory();
        let org_id = hex_encode(&[0x51; ORG_ID_LEN]);
        let logo = crate::org_channels::test_org_logo(2, 2);
        database.insert_organization(&org_id, "Acme Corp").unwrap();
        database
            .set_organization_logo(&org_id, Some(&logo))
            .unwrap();
        database
            .upsert_google_oauth_client(
                "acme-1.apps.googleusercontent.com",
                "Acme Client",
                Some("acme-proj"),
            )
            .unwrap();
        let app = OAuthApp::google_with_credentials(
            "acme-1.apps.googleusercontent.com".to_string(),
            "GOCSPX-acme-1".to_string(),
        )
        .unwrap();
        let auth = AuthConfig::with_clients_for_test(None, None, vec![app]);
        let secrets = MemSecrets::default();

        let created = create_managed_org_channel_with(
            &database,
            &auth,
            &secrets,
            CreateManagedOrgChannelRequest {
                org_id: Some(org_id.clone()),
                org_name: String::new(),
                logo_png_base64: None,
                client_ids: vec!["acme-1.apps.googleusercontent.com".to_string()],
                encrypted: true,
                source_kind: "https".to_string(),
                https_url: Some("https://config.acme.example/org.cbor".to_string()),
                https_bearer_token: Some("ro-token".to_string()),
                folder_path: None,
                s3_endpoint: None,
                s3_region: None,
                s3_bucket: None,
                s3_prefix: None,
                s3_path_style: None,
                s3_object_key: None,
                s3_access_key_id: None,
                s3_secret_access_key: None,
                s3_session_token: None,
                poll_interval_secs: Some(30), // clamped up to MIN_POLL_INTERVAL_SECS (900)
            },
        )
        .unwrap();
        assert_eq!(created.org_id, org_id);
        assert_eq!(created.poll_interval_secs, 900);
        assert!(created.has_read_key);

        let join_code_str =
            export_managed_org_join_code_with(&database, &auth, &secrets, &created.org_id, true)
                .unwrap();
        assert!(join_code_str.starts_with(threestrands_sync_envelope::ORG_CODE_PREFIX_V2));
        let decoded = decode_org_code(&join_code_str).unwrap();
        assert_eq!(decoded.org_name, "Acme Corp");
        assert!(decoded.google_oauth.is_some());
        let ch = decoded.channel.unwrap();
        assert!(ch.read_key.is_some());
        let mldsa_hash = ch.mldsa_verify_key_hash().unwrap();
        assert_eq!(
            ch.sources[0].secrets_json.as_deref(),
            Some(r#"{"bearer":"ro-token"}"#)
        );

        let (
            _,
            bytes,
            rev,
            client_ids,
            next_key,
            next_hex,
            next_mldsa_seed,
            next_mldsa_hash_hex,
        ) = prepare_manifest_for_publish(&database, &auth, &secrets, &created.org_id, None, true)
            .unwrap();
        assert_eq!(rev, 1);
        assert!(next_key.is_some());
        assert!(next_mldsa_seed.is_some());
        assert_ne!(next_hex, created.verify_key_hex);
        assert_ne!(
            next_mldsa_hash_hex.as_deref(),
            created.mldsa_verify_key_hash_hex.as_deref()
        );

        let org_id_bytes = hex_decode::<ORG_ID_LEN>(&created.org_id, "org id").unwrap();
        let verify_key = VerifyingKey::from_bytes(&ch.verify_key()).unwrap();
        let read_key = ch.read_key().unwrap();
        let opened = open_org_manifest_v2(
            &bytes,
            &org_id_bytes,
            &verify_key,
            &mldsa_hash,
            Some(&read_key),
            0,
        )
        .unwrap();
        assert_eq!(opened.revision, 1);
        assert_eq!(opened.manifest.logo_png, Some(ByteBuf::from(logo)));
        assert_eq!(
            opened.manifest.google_oauth_clients[0].client_id,
            "acme-1.apps.googleusercontent.com"
        );
        assert_eq!(client_ids, vec!["acme-1.apps.googleusercontent.com"]);
    }

    #[test]
    fn unsubscribe_reports_keychain_failures_and_keeps_row_for_retry() {
        let database = Database::open_memory();
        let org_id = hex_encode(&[0x61; ORG_ID_LEN]);
        let sources = vec![
            OrgSourceMeta {
                kind: "https".into(),
                config_json: r#"{"url":"https://a.example/org.cbor"}"#.into(),
                has_secrets: true,
            },
            OrgSourceMeta {
                kind: "https".into(),
                config_json: r#"{"url":"https://b.example/org.cbor"}"#.into(),
                has_secrets: true,
            },
            OrgSourceMeta {
                kind: "https".into(),
                config_json: r#"{"url":"https://c.example/org.cbor"}"#.into(),
                has_secrets: true,
            },
        ];
        database
            .upsert_org_subscription(&org_id, "Team", "verify", None, true, &sources, 900)
            .unwrap();
        let secrets = MemSecrets::default();
        secrets.set(&sub_read_key_slot(&org_id), "read").unwrap();
        for idx in 0..sources.len() {
            secrets
                .set(&sub_source_secret_slot(&org_id, idx), "secret")
                .unwrap();
        }

        let fail_slot = sub_source_secret_slot(&org_id, 1);
        let failing = FailDeleteSecrets {
            inner: &secrets,
            fail_slot: &fail_slot,
        };
        assert!(unsubscribe_org_channel_with(&database, &failing, &org_id).is_err());
        assert!(database.get_org_subscription(&org_id).unwrap().is_some());
        assert!(secrets.get(&sub_read_key_slot(&org_id)).unwrap().is_none());
        assert!(secrets
            .get(&sub_source_secret_slot(&org_id, 0))
            .unwrap()
            .is_none());
        assert!(secrets
            .get(&sub_source_secret_slot(&org_id, 1))
            .unwrap()
            .is_some());
        assert!(secrets
            .get(&sub_source_secret_slot(&org_id, 2))
            .unwrap()
            .is_some());

        unsubscribe_org_channel_with(&database, &secrets, &org_id).unwrap();
        assert!(database.get_org_subscription(&org_id).unwrap().is_none());
        assert!(secrets.0.lock().unwrap().is_empty());
    }

    #[test]
    fn delete_managed_reports_keychain_failures_and_keeps_row_for_retry() {
        let database = Database::open_memory();
        let org_id = hex_encode(&[0x62; ORG_ID_LEN]);
        let sources = vec![
            OrgSourceMeta {
                kind: "https".into(),
                config_json: r#"{"url":"https://a.example/org.cbor"}"#.into(),
                has_secrets: true,
            },
            OrgSourceMeta {
                kind: "https".into(),
                config_json: r#"{"url":"https://b.example/org.cbor"}"#.into(),
                has_secrets: true,
            },
        ];
        database
            .insert_managed_org_channel(
                &org_id,
                "Managed",
                "verify",
                Some("hash"),
                true,
                &sources,
                900,
                &[],
                None,
            )
            .unwrap();
        let secrets = MemSecrets::default();
        secrets
            .set(&admin_signing_key_slot(&org_id), "sign")
            .unwrap();
        secrets
            .set(&admin_mldsa_seed_slot(&org_id), "mldsa")
            .unwrap();
        secrets.set(&admin_read_key_slot(&org_id), "read").unwrap();
        for idx in 0..sources.len() {
            secrets
                .set(&admin_source_secret_slot(&org_id, idx), "secret")
                .unwrap();
        }

        let signing_fail = FailDeleteSecrets {
            inner: &secrets,
            fail_slot: &admin_signing_key_slot(&org_id),
        };
        assert!(delete_managed_org_channel_with(&database, &signing_fail, &org_id).is_err());
        assert!(database.get_managed_org_channel(&org_id).unwrap().is_some());
        assert_eq!(secrets.0.lock().unwrap().len(), 5);

        let source_fail = FailDeleteSecrets {
            inner: &secrets,
            fail_slot: &admin_source_secret_slot(&org_id, 1),
        };
        assert!(delete_managed_org_channel_with(&database, &source_fail, &org_id).is_err());
        assert!(database.get_managed_org_channel(&org_id).unwrap().is_some());
        assert!(secrets
            .get(&admin_signing_key_slot(&org_id))
            .unwrap()
            .is_none());
        assert!(secrets
            .get(&admin_mldsa_seed_slot(&org_id))
            .unwrap()
            .is_none());
        assert!(secrets
            .get(&admin_read_key_slot(&org_id))
            .unwrap()
            .is_none());
        assert!(secrets
            .get(&admin_source_secret_slot(&org_id, 0))
            .unwrap()
            .is_none());
        assert!(secrets
            .get(&admin_source_secret_slot(&org_id, 1))
            .unwrap()
            .is_some());

        delete_managed_org_channel_with(&database, &secrets, &org_id).unwrap();
        assert!(database.get_managed_org_channel(&org_id).unwrap().is_none());
        assert!(secrets.0.lock().unwrap().is_empty());
    }
}
