//! Tier-2 live organization channel runtime:
//! - Keychain storage for read keys, signing keys, and read-only source secrets
//! - Read-only manifest fetching over HTTPS, S3, or local/shared folder
//! - Monotonic verification, key rotation, and OAuth client synchronization
//! - Periodic background polling

use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use threestrands_sync_envelope::limits::{
    MAX_ORG_LOGO_PNG_BYTES, MAX_ORG_MANIFEST_ENVELOPE_BYTES, MAX_ORG_NAME_CHARS, MLDSA_SEED_LEN,
    ORG_MLDSA_VERIFY_KEY_HASH_LEN,
};
use threestrands_sync_envelope::{
    open_org_manifest, open_org_manifest_v2, SigningKey, VerifyingKey, ORG_ID_LEN,
    ORG_READ_KEY_LEN, ORG_VERIFY_KEY_LEN,
};
use tokio::io::AsyncReadExt;

use crate::auth::AuthConfig;
use crate::db::org_channels::{OrgSourceMeta, OrgSubscriptionRecord};
use crate::db::Database;
use crate::s3_transport::{S3Config, S3Credentials, S3Transport};

pub const MIN_POLL_INTERVAL_SECS: u32 = 15 * 60;
pub const MAX_POLL_INTERVAL_SECS: u32 = 7 * 24 * 60 * 60;
pub const DEFAULT_POLL_INTERVAL_SECS: u32 = 60 * 60;
pub const DEFAULT_MANIFEST_FILENAME: &str = "org-manifest.cbor";
const POLL_LOOP_INITIAL_DELAY: Duration = Duration::from_secs(15);
const POLL_LOOP_TICK: Duration = Duration::from_secs(5 * 60);
const HTTP_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const HTTP_REQUEST_TIMEOUT: Duration = Duration::from_secs(20);

pub const ORG_CLIENTS_CHANGED_EVENT: &str = "google-oauth-clients-changed";

pub fn clean_organization_name(name: &str) -> Result<&str, String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > MAX_ORG_NAME_CHARS {
        return Err("Organization name must be between 1 and 80 characters.".into());
    }
    if name.chars().any(char::is_control) {
        return Err("Organization name cannot contain control characters.".into());
    }
    Ok(name)
}

pub fn validate_org_logo(bytes: &[u8]) -> Result<(), String> {
    const MAX_SIDE: u32 = 512;
    if bytes.len() > MAX_ORG_LOGO_PNG_BYTES {
        return Err("Choose a PNG logo up to 128 KB.".into());
    }

    let invalid = |_: png::DecodingError| "Choose a valid PNG logo.".to_string();
    let mut decoder = png::Decoder::new_with_limits(
        std::io::Cursor::new(bytes),
        png::Limits {
            bytes: 4 * 1024 * 1024,
        },
    );
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
    let header = decoder.read_header_info().map_err(invalid)?;
    if header.width > MAX_SIDE || header.height > MAX_SIDE {
        return Err("Choose a PNG logo up to 512 × 512 pixels.".into());
    }
    let mut reader = decoder.read_info().map_err(invalid)?;
    if reader.info().animation_control.is_some() {
        return Err("Choose a still PNG logo.".into());
    }
    let mut pixels = vec![0; reader.output_buffer_size()];
    reader.next_frame(&mut pixels).map_err(invalid)?;
    reader.finish().map_err(invalid)?;
    Ok(())
}

#[cfg(any(test, feature = "test-support"))]
pub fn test_org_logo(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut bytes, width, height);
    encoder.set_color(png::ColorType::Grayscale);
    encoder
        .write_header()
        .unwrap()
        .write_image_data(&vec![0; (width * height) as usize])
        .unwrap();
    bytes
}

pub fn clamp_poll_interval(secs: Option<u32>) -> u32 {
    secs.unwrap_or(DEFAULT_POLL_INTERVAL_SECS)
        .clamp(MIN_POLL_INTERVAL_SECS, MAX_POLL_INTERVAL_SECS)
}

pub use hex::encode as hex_encode;

pub fn hex_decode<const N: usize>(hex: &str, label: &str) -> Result<[u8; N], String> {
    let trimmed = hex.trim();
    if trimmed.len() != N * 2 {
        return Err(format!("Invalid {label} length"));
    }
    let mut out = [0u8; N];
    hex::decode_to_slice(trimmed, &mut out).map_err(|_| format!("Invalid {label} encoding"))?;
    Ok(out)
}

/// Abstract keychain/secret store so runtime logic can be tested without touching
/// the real OS keychain.
pub trait OrgSecretStore: Send + Sync {
    fn get(&self, account: &str) -> Result<Option<String>, String>;
    fn set(&self, account: &str, value: &str) -> Result<(), String>;
    fn delete(&self, account: &str) -> Result<(), String>;
}

pub struct KeychainOrgSecretStore;

impl OrgSecretStore for KeychainOrgSecretStore {
    fn get(&self, account: &str) -> Result<Option<String>, String> {
        crate::keychain::get(crate::keychain::KeychainDomain::OrgChannel, account)
    }

    fn set(&self, account: &str, value: &str) -> Result<(), String> {
        crate::keychain::set(crate::keychain::KeychainDomain::OrgChannel, account, value)
    }

    fn delete(&self, account: &str) -> Result<(), String> {
        crate::keychain::delete(crate::keychain::KeychainDomain::OrgChannel, account)
    }
}

pub fn sub_read_key_slot(org_id: &str) -> String {
    format!("sub:{org_id}:read_key")
}

pub fn sub_source_secret_slot(org_id: &str, index: usize) -> String {
    format!("sub:{org_id}:source:{index}")
}

pub fn admin_signing_key_slot(org_id: &str) -> String {
    format!("admin:{org_id}:signing_key")
}

pub fn admin_mldsa_seed_slot(org_id: &str) -> String {
    format!("admin:{org_id}:mldsa_seed")
}

pub fn admin_read_key_slot(org_id: &str) -> String {
    format!("admin:{org_id}:read_key")
}

pub fn admin_source_secret_slot(org_id: &str, index: usize) -> String {
    format!("admin:{org_id}:source:{index}")
}

pub fn load_sub_read_key(
    secrets: &dyn OrgSecretStore,
    org_id: &str,
) -> Result<Option<[u8; ORG_READ_KEY_LEN]>, String> {
    let Some(hex) = secrets.get(&sub_read_key_slot(org_id))? else {
        return Ok(None);
    };
    hex_decode::<ORG_READ_KEY_LEN>(&hex, "organization read key").map(Some)
}

pub fn save_sub_read_key(
    secrets: &dyn OrgSecretStore,
    org_id: &str,
    read_key: Option<&[u8; ORG_READ_KEY_LEN]>,
) -> Result<(), String> {
    let slot = sub_read_key_slot(org_id);
    match read_key {
        Some(key) => secrets.set(&slot, &hex_encode(key)),
        None => secrets.delete(&slot),
    }
}

pub fn save_admin_keys(
    secrets: &dyn OrgSecretStore,
    org_id: &str,
    signing_key: &SigningKey,
    read_key: Option<&[u8; ORG_READ_KEY_LEN]>,
) -> Result<(), String> {
    secrets.set(
        &admin_signing_key_slot(org_id),
        &hex_encode(&signing_key.to_bytes()),
    )?;
    match read_key {
        Some(key) => secrets.set(&admin_read_key_slot(org_id), &hex_encode(key)),
        None => secrets.delete(&admin_read_key_slot(org_id)),
    }
}

pub fn load_admin_signing_key(
    secrets: &dyn OrgSecretStore,
    org_id: &str,
) -> Result<SigningKey, String> {
    let hex = secrets
        .get(&admin_signing_key_slot(org_id))?
        .ok_or_else(|| "Organization signing key is missing on this device.".to_string())?;
    let seed = hex_decode::<32>(&hex, "organization signing key")?;
    Ok(SigningKey::from_bytes(&seed))
}

pub fn save_admin_mldsa_seed(
    secrets: &dyn OrgSecretStore,
    org_id: &str,
    mldsa_seed: &[u8; MLDSA_SEED_LEN],
) -> Result<(), String> {
    secrets.set(&admin_mldsa_seed_slot(org_id), &hex_encode(mldsa_seed))
}

pub fn load_admin_mldsa_seed(
    secrets: &dyn OrgSecretStore,
    org_id: &str,
) -> Result<Option<[u8; MLDSA_SEED_LEN]>, String> {
    let Some(hex) = secrets.get(&admin_mldsa_seed_slot(org_id))? else {
        return Ok(None);
    };
    hex_decode::<MLDSA_SEED_LEN>(&hex, "organization ML-DSA seed").map(Some)
}

pub fn load_admin_read_key(
    secrets: &dyn OrgSecretStore,
    org_id: &str,
) -> Result<Option<[u8; ORG_READ_KEY_LEN]>, String> {
    let Some(hex) = secrets.get(&admin_read_key_slot(org_id))? else {
        return Ok(None);
    };
    hex_decode::<ORG_READ_KEY_LEN>(&hex, "organization read key").map(Some)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HttpsSourceConfig {
    pub url: String,
    #[serde(default)]
    pub label: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct HttpsSourceSecret {
    bearer: Option<String>,
    bearer_token: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderSourceConfig {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct S3SourceConfig {
    #[serde(flatten)]
    pub s3: S3Config,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object_key: Option<String>,
}

pub fn summarize_source(source: &OrgSourceMeta) -> String {
    match source.kind.as_str() {
        "https" => serde_json::from_str::<HttpsSourceConfig>(&source.config_json)
            .map(|cfg| {
                if let Some(label) = cfg
                    .label
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    format!("HTTPS · {label}")
                } else {
                    format!("HTTPS · {}", cfg.url)
                }
            })
            .unwrap_or_else(|_| "HTTPS source".to_string()),
        "s3" => serde_json::from_str::<S3SourceConfig>(&source.config_json)
            .map(|cfg| format!("S3 · {}", cfg.s3.display_location()))
            .unwrap_or_else(|_| "S3 source".to_string()),
        "folder" => serde_json::from_str::<FolderSourceConfig>(&source.config_json)
            .map(|cfg| format!("Folder · {}", cfg.path))
            .unwrap_or_else(|_| "Folder source".to_string()),
        other => other.to_string(),
    }
}

pub fn summarize_sources(sources: &[OrgSourceMeta]) -> Option<String> {
    sources.first().map(summarize_source)
}

async fn read_capped_bytes(path: &Path) -> Result<Vec<u8>, String> {
    let mut target = path.to_path_buf();
    if tokio::fs::metadata(&target)
        .await
        .map(|meta| meta.is_dir())
        .unwrap_or(false)
    {
        target = target.join(DEFAULT_MANIFEST_FILENAME);
    }
    let file = tokio::fs::File::open(&target)
        .await
        .map_err(|err| format!("Could not open {}: {err}", target.display()))?;
    let mut bytes = Vec::with_capacity(4096);
    file.take((MAX_ORG_MANIFEST_ENVELOPE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .await
        .map_err(|err| format!("Could not read {}: {err}", target.display()))?;
    Ok(bytes)
}

async fn fetch_from_https(
    config_json: &str,
    secrets_json: Option<&str>,
    allow_http_for_test: bool,
) -> Result<Vec<u8>, String> {
    let config: HttpsSourceConfig = serde_json::from_str(config_json)
        .map_err(|_| "Invalid HTTPS source configuration.".to_string())?;
    let parsed = url::Url::parse(config.url.trim())
        .map_err(|_| "Invalid organization source URL.".to_string())?;
    let scheme = parsed.scheme();
    if scheme != "https" && !(allow_http_for_test && scheme == "http") {
        return Err("Organization manifest HTTPS sources must use https://.".to_string());
    }
    let bearer = secrets_json
        .map(serde_json::from_str::<HttpsSourceSecret>)
        .transpose()
        .map_err(|_| "Invalid HTTPS source credential JSON.".to_string())?
        .and_then(|sec| sec.bearer.or(sec.bearer_token))
        .map(|token| token.trim().to_string())
        .filter(|token| !token.is_empty());

    let client = crate::http_client::builder()
        .connect_timeout(HTTP_CONNECT_TIMEOUT)
        .timeout(HTTP_REQUEST_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|err| format!("Could not initialize HTTPS client: {err}"))?;

    let mut request = client.get(parsed);
    if let Some(token) = bearer {
        request = request.bearer_auth(token);
    }
    let mut response = request
        .send()
        .await
        .map_err(|err| format!("Could not reach organization channel: {err}"))?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("Organization channel returned HTTP {status}."));
    }
    let mut bytes = Vec::with_capacity(4096);
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|err| format!("Failed reading organization manifest: {err}"))?
    {
        bytes.extend_from_slice(&chunk);
        if bytes.len() > MAX_ORG_MANIFEST_ENVELOPE_BYTES {
            return Err("The organization manifest is larger than the 256 KB limit.".to_string());
        }
    }
    Ok(bytes)
}

async fn fetch_from_s3(config_json: &str, secrets_json: Option<&str>) -> Result<Vec<u8>, String> {
    let config: S3SourceConfig = serde_json::from_str(config_json)
        .map_err(|_| "Invalid S3 organization source configuration.".to_string())?;
    let creds_raw = secrets_json.ok_or_else(|| {
        "S3 organization source requires read-only access credentials.".to_string()
    })?;
    let creds: S3Credentials = serde_json::from_str(creds_raw)
        .map_err(|_| "Invalid S3 organization credentials JSON.".to_string())?;
    let transport = S3Transport::new("org-channel", &config.s3, &creds)
        .map_err(|err| format!("Invalid S3 organization source: {err}"))?;
    let object_name = config
        .object_key
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .unwrap_or(DEFAULT_MANIFEST_FILENAME)
        .trim_start_matches('/');
    let prefix = config.s3.prefix.trim_matches('/');
    let full_key = if prefix.is_empty() {
        object_name.to_string()
    } else {
        format!("{prefix}/{object_name}")
    };
    transport
        .get_key(&full_key)
        .await
        .map_err(|err| format!("Could not fetch organization manifest from S3: {err}"))
}

async fn fetch_from_folder(config_json: &str) -> Result<Vec<u8>, String> {
    let config: FolderSourceConfig = serde_json::from_str(config_json)
        .map_err(|_| "Invalid folder source configuration.".to_string())?;
    let trimmed = config.path.trim();
    if trimmed.is_empty() {
        return Err("Folder source path cannot be empty.".to_string());
    }
    read_capped_bytes(&PathBuf::from(trimmed)).await
}

pub async fn fetch_manifest_from_resolved_sources(
    sources: &[(OrgSourceMeta, Option<String>)],
    allow_http_for_test: bool,
) -> Result<Vec<u8>, String> {
    let mut last_error = None;
    for (source, source_secret) in sources {
        let attempt = match source.kind.as_str() {
            "https" => {
                fetch_from_https(
                    &source.config_json,
                    source_secret.as_deref(),
                    allow_http_for_test,
                )
                .await
            }
            "s3" => fetch_from_s3(&source.config_json, source_secret.as_deref()).await,
            "folder" => fetch_from_folder(&source.config_json).await,
            other => Err(format!("Unsupported organization source kind: {other}")),
        };
        match attempt {
            Ok(bytes) => return Ok(bytes),
            Err(err) => last_error = Some(err),
        }
    }
    Err(last_error.unwrap_or_else(|| "Organization channel has no usable source.".to_string()))
}

pub async fn fetch_manifest_from_sources(
    org_id: &str,
    sources: &[OrgSourceMeta],
    secrets: &dyn OrgSecretStore,
    allow_http_for_test: bool,
) -> Result<Vec<u8>, String> {
    let mut resolved = Vec::with_capacity(sources.len());
    for (idx, source) in sources.iter().enumerate() {
        let source_secret = if source.has_secrets {
            secrets.get(&sub_source_secret_slot(org_id, idx))?
        } else {
            None
        };
        resolved.push((source.clone(), source_secret));
    }
    fetch_manifest_from_resolved_sources(&resolved, allow_http_for_test).await
}

pub enum VerifiedOrgManifest {
    UpToDate,
    Applied {
        opened: threestrands_sync_envelope::OpenedOrgManifest,
        used_verify_key_hex: String,
        used_mldsa_verify_key_hash_hex: Option<String>,
    },
}

#[allow(clippy::too_many_arguments)]
pub fn verify_and_open_org_manifest(
    bytes: &[u8],
    org_id_hex: &str,
    verify_key_hex: &str,
    mldsa_verify_key_hash_hex: Option<&str>,
    pending_verify_key_hex: Option<&str>,
    pending_mldsa_verify_key_hash_hex: Option<&str>,
    read_key: Option<&[u8; ORG_READ_KEY_LEN]>,
    last_revision: u64,
) -> Result<VerifiedOrgManifest, String> {
    let org_id_bytes = hex_decode::<ORG_ID_LEN>(org_id_hex, "organization ID")?;
    let verify_key_bytes =
        hex_decode::<ORG_VERIFY_KEY_LEN>(verify_key_hex, "organization verify key")?;
    let verify_key = VerifyingKey::from_bytes(&verify_key_bytes)
        .map_err(|_| "Invalid stored organization verifying key.".to_string())?;
    let pending_verify_key = match pending_verify_key_hex {
        Some(hex) => {
            let bytes = hex_decode::<ORG_VERIFY_KEY_LEN>(hex, "pending organization verify key")?;
            Some(
                VerifyingKey::from_bytes(&bytes)
                    .map_err(|_| "Invalid pending organization verifying key.".to_string())?,
            )
        }
        None => None,
    };

    let (opened, used_verify_key_hex, used_mldsa_verify_key_hash_hex) =
        if let Some(mldsa_hash_hex) = mldsa_verify_key_hash_hex {
            let mldsa_hash = hex_decode::<ORG_MLDSA_VERIFY_KEY_HASH_LEN>(
                mldsa_hash_hex,
                "organization ML-DSA verify key hash",
            )?;
            let pending_pair = match (
                pending_verify_key.as_ref(),
                pending_verify_key_hex,
                pending_mldsa_verify_key_hash_hex,
            ) {
                (Some(vk), Some(vk_hex), Some(hash_hex)) => {
                    let pending_hash = hex_decode::<ORG_MLDSA_VERIFY_KEY_HASH_LEN>(
                        hash_hex,
                        "pending organization ML-DSA verify key hash",
                    )?;
                    Some((vk, vk_hex, pending_hash, hash_hex))
                }
                _ => None,
            };
            match open_org_manifest_v2(
                bytes,
                &org_id_bytes,
                &verify_key,
                &mldsa_hash,
                read_key,
                last_revision,
            ) {
                Ok(opened) => (
                    opened,
                    verify_key_hex.to_string(),
                    Some(mldsa_hash_hex.to_string()),
                ),
                Err(threestrands_sync_envelope::OrgManifestError::StaleRevision) => {
                    return Ok(VerifiedOrgManifest::UpToDate);
                }
                Err(threestrands_sync_envelope::OrgManifestError::SignatureInvalid)
                    if pending_pair.is_some() =>
                {
                    let (pending_vk, pending_vk_hex, pending_hash, pending_hash_hex) =
                        pending_pair.expect("checked above");
                    match open_org_manifest_v2(
                        bytes,
                        &org_id_bytes,
                        pending_vk,
                        &pending_hash,
                        read_key,
                        last_revision,
                    ) {
                        Ok(opened) => (
                            opened,
                            pending_vk_hex.to_string(),
                            Some(pending_hash_hex.to_string()),
                        ),
                        Err(threestrands_sync_envelope::OrgManifestError::StaleRevision) => {
                            return Ok(VerifiedOrgManifest::UpToDate);
                        }
                        Err(err) => return Err(err.to_string()),
                    }
                }
                Err(err) => return Err(err.to_string()),
            }
        } else {
            match open_org_manifest(bytes, &org_id_bytes, &verify_key, read_key, last_revision) {
                Ok(opened) => (opened, verify_key_hex.to_string(), None),
                Err(threestrands_sync_envelope::OrgManifestError::StaleRevision) => {
                    return Ok(VerifiedOrgManifest::UpToDate);
                }
                Err(threestrands_sync_envelope::OrgManifestError::SignatureInvalid)
                    if pending_verify_key.is_some() =>
                {
                    let pending_vk = pending_verify_key.as_ref().expect("checked above");
                    match open_org_manifest(
                        bytes,
                        &org_id_bytes,
                        pending_vk,
                        read_key,
                        last_revision,
                    ) {
                        Ok(opened) => (
                            opened,
                            pending_verify_key_hex.expect("checked above").to_string(),
                            None,
                        ),
                        Err(threestrands_sync_envelope::OrgManifestError::StaleRevision) => {
                            return Ok(VerifiedOrgManifest::UpToDate);
                        }
                        Err(err) => return Err(err.to_string()),
                    }
                }
                Err(err) => return Err(err.to_string()),
            }
        };

    if let Some(logo) = opened.manifest.logo_png.as_deref().map(|b| b.as_slice()) {
        validate_org_logo(logo)?;
    }

    Ok(VerifiedOrgManifest::Applied {
        opened,
        used_verify_key_hex,
        used_mldsa_verify_key_hash_hex,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OrgPollOutcome {
    UpToDate,
    Applied {
        revision: u64,
        key_rotated: bool,
        imported_client_ids: Vec<String>,
    },
}

fn register_client(
    auth_config: &AuthConfig,
    client_id: String,
    client_secret: String,
    #[allow(unused_variables)] in_memory_for_test: bool,
) -> Result<(), String> {
    #[cfg(any(test, feature = "test-support"))]
    if in_memory_for_test {
        return auth_config.register_imported_client_in_memory_for_test(client_id, client_secret);
    }
    auth_config.register_imported_client(client_id, client_secret)
}

fn remove_client(
    auth_config: &AuthConfig,
    client_id: &str,
    #[allow(unused_variables)] in_memory_for_test: bool,
) -> Result<(), String> {
    #[cfg(any(test, feature = "test-support"))]
    if in_memory_for_test {
        auth_config.remove_imported_client_in_memory_for_test(client_id);
        return Ok(());
    }
    auth_config.remove_imported_client(client_id)
}

pub async fn poll_and_apply_subscription(
    database: &std::sync::Arc<Database>,
    auth_config: &AuthConfig,
    secrets: &dyn OrgSecretStore,
    org_id: &str,
    allow_http_for_test: bool,
    in_memory_auth_for_test: bool,
) -> Result<OrgPollOutcome, String> {
    let sub = {
        let database = database.clone();
        let org_id = org_id.to_string();
        let fetched = crate::run_database_task(move || -> Result<_, String> {
            database
                .get_org_subscription(&org_id)
                .map_err(|err| err.to_string())
        })
        .await
        .map_err(|error| error.to_string())?;
        fetched.ok_or_else(|| "Organization subscription not found.".to_string())?
    };
    let read_key = if sub.has_read_key {
        let Some(key) = load_sub_read_key(secrets, &sub.org_id)? else {
            let msg = "Organization read key is missing from this device's keychain.".to_string();
            let database_for_error = database.clone();
            let org_id_for_error = sub.org_id.clone();
            let msg_for_error = msg.clone();
            let _ = crate::run_database_task(move || {
                database_for_error.record_org_subscription_error(&org_id_for_error, &msg_for_error)
            })
            .await;
            return Err(msg);
        };
        Some(key)
    } else {
        None
    };

    let bytes =
        match fetch_manifest_from_sources(&sub.org_id, &sub.sources, secrets, allow_http_for_test)
            .await
        {
            Ok(bytes) => bytes,
            Err(err) => {
                let database_for_error = database.clone();
                let org_id_for_error = sub.org_id.clone();
                let err_for_record = err.clone();
                let _ = crate::run_database_task(move || {
                    database_for_error
                        .record_org_subscription_error(&org_id_for_error, &err_for_record)
                })
                .await;
                return Err(err);
            }
        };

    let (opened, used_verify_key_hex, used_mldsa_verify_key_hash_hex) =
        match verify_and_open_org_manifest(
            &bytes,
            &sub.org_id,
            &sub.verify_key_hex,
            sub.mldsa_verify_key_hash_hex.as_deref(),
            sub.pending_verify_key_hex.as_deref(),
            sub.pending_mldsa_verify_key_hash_hex.as_deref(),
            read_key.as_ref(),
            sub.last_revision,
        ) {
            Ok(VerifiedOrgManifest::UpToDate) => {
                let database_for_ok = database.clone();
                let org_id_for_ok = sub.org_id.clone();
                crate::run_database_task(move || -> Result<_, String> {
                    database_for_ok
                        .record_org_subscription_poll_ok(&org_id_for_ok)
                        .map_err(|err| err.to_string())
                })
                .await?;
                return Ok(OrgPollOutcome::UpToDate);
            }
            Ok(VerifiedOrgManifest::Applied {
                opened,
                used_verify_key_hex,
                used_mldsa_verify_key_hash_hex,
            }) => (opened, used_verify_key_hex, used_mldsa_verify_key_hash_hex),
            Err(msg) => {
                let database_for_error = database.clone();
                let org_id_for_error = sub.org_id.clone();
                let msg_for_error = msg.clone();
                let _ = crate::run_database_task(move || {
                    database_for_error
                        .record_org_subscription_error(&org_id_for_error, &msg_for_error)
                })
                .await;
                return Err(msg);
            }
        };

    let logo_png = opened.manifest.logo_png.clone();

    let mut active_ids = Vec::with_capacity(opened.manifest.google_oauth_clients.len());
    for oauth in &opened.manifest.google_oauth_clients {
        let label = oauth
            .display_name
            .as_deref()
            .filter(|name| !name.trim().is_empty())
            .unwrap_or(&opened.manifest.org_name)
            .to_string();
        let database_for_upsert = database.clone();
        let auth_config_for_register = auth_config.clone();
        let client_id = oauth.client_id.clone();
        let client_secret = oauth.client_secret.clone();
        let project_id = oauth.project_id.clone();
        let org_id_for_upsert = sub.org_id.clone();
        let org_name = opened.manifest.org_name.clone();
        crate::run_database_task(move || -> Result<(), String> {
            register_client(
                &auth_config_for_register,
                client_id.clone(),
                client_secret,
                in_memory_auth_for_test,
            )?;
            database_for_upsert
                .upsert_google_oauth_client_for_org(
                    &client_id,
                    &label,
                    project_id.as_deref(),
                    Some((&org_id_for_upsert, &org_name)),
                )
                .map(|_| ())
                .map_err(|err| err.to_string())
        })
        .await?;
        active_ids.push(oauth.client_id.clone());
    }

    // Retire previously org-owned clients that were dropped from the manifest,
    // ONLY if zero mail/calendar accounts remain bound to them.
    {
        let database_for_retire = database.clone();
        let auth_config_for_retire = auth_config.clone();
        let org_id_for_retire = sub.org_id.clone();
        let active_ids_for_retire = active_ids.clone();
        crate::run_database_task(move || -> Result<(), String> {
            let existing_for_org = database_for_retire
                .list_google_oauth_clients_for_org(&org_id_for_retire)
                .map_err(|err| err.to_string())?;
            for existing in existing_for_org {
                if active_ids_for_retire.contains(&existing.client_id) {
                    continue;
                }
                let (mail, cal) = database_for_retire
                    .google_oauth_client_usage(&existing.client_id)
                    .map_err(|err| err.to_string())?;
                if mail.is_empty() && cal.is_empty() {
                    database_for_retire
                        .delete_google_oauth_client(&existing.client_id)
                        .map_err(|err| err.to_string())?;
                    let _ = remove_client(
                        &auth_config_for_retire,
                        &existing.client_id,
                        in_memory_auth_for_test,
                    );
                }
            }
            Ok(())
        })
        .await?;
    }

    let key_rotated = opened.manifest.next_verify_key.is_some();
    let pending_verify_key_hex = opened
        .manifest
        .next_verify_key
        .as_ref()
        .map(|next_key| hex_encode(next_key));
    let pending_mldsa_verify_key_hash_hex = opened
        .manifest
        .next_mldsa_verify_key_hash
        .as_ref()
        .map(|next_hash| hex_encode(next_hash));
    let manifest_org_name = {
        let trimmed = opened.manifest.org_name.trim();
        if trimmed.is_empty() || trimmed.chars().count() > MAX_ORG_NAME_CHARS {
            sub.org_name.clone()
        } else {
            trimmed.to_string()
        }
    };

    {
        let database_for_applied = database.clone();
        let org_id_for_applied = sub.org_id.clone();
        let revision = opened.revision;
        crate::run_database_task(move || -> Result<(), String> {
            database_for_applied
                .record_org_subscription_applied(
                    &org_id_for_applied,
                    &manifest_org_name,
                    &used_verify_key_hex,
                    used_mldsa_verify_key_hash_hex.as_deref(),
                    pending_verify_key_hex.as_deref(),
                    pending_mldsa_verify_key_hash_hex.as_deref(),
                    revision,
                    logo_png.as_ref().map(|bytes| bytes.as_slice()),
                )
                .map(|_| ())
                .map_err(|err| err.to_string())
        })
        .await?;
    }

    Ok(OrgPollOutcome::Applied {
        revision: opened.revision,
        key_rotated,
        imported_client_ids: active_ids,
    })
}

fn is_subscription_due(sub: &OrgSubscriptionRecord, now: DateTime<Utc>) -> bool {
    let Some(last_polled_at) = sub.last_polled_at.as_deref() else {
        return true;
    };
    let Ok(parsed) = DateTime::parse_from_rfc3339(last_polled_at) else {
        return true;
    };
    let elapsed = now.signed_duration_since(parsed.with_timezone(&Utc));
    elapsed.num_seconds() >= i64::from(clamp_poll_interval(Some(sub.poll_interval_secs)))
}

pub fn spawn_org_channel_loop(
    database: std::sync::Arc<Database>,
    auth_config: AuthConfig,
    events: std::sync::Arc<dyn crate::runtime_events::AppEventSink>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        tokio::time::sleep(POLL_LOOP_INITIAL_DELAY).await;
        let secrets = KeychainOrgSecretStore;
        loop {
            let database_for_list = database.clone();
            let subs = crate::run_database_task(move || database_for_list.list_org_subscriptions())
                .await
                .unwrap_or_default();
            {
                let now = Utc::now();
                let mut changed = false;
                for sub in subs {
                    if !is_subscription_due(&sub, now) {
                        continue;
                    }
                    match poll_and_apply_subscription(
                        &database,
                        &auth_config,
                        &secrets,
                        &sub.org_id,
                        false,
                        false,
                    )
                    .await
                    {
                        Ok(OrgPollOutcome::Applied { .. }) => changed = true,
                        Ok(OrgPollOutcome::UpToDate) => {}
                        Err(err) => log::warn!(
                            target: "threestrands",
                            "organization channel {} poll failed: {err}",
                            sub.org_id
                        ),
                    }
                }
                if changed {
                    events.emit_json(ORG_CLIENTS_CHANGED_EVENT, serde_json::Value::Null);
                }
            }
            tokio::time::sleep(POLL_LOOP_TICK).await;
        }
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    use axum::extract::State;
    use axum::http::{header, HeaderMap, StatusCode};
    use axum::routing::get;
    use axum::Router;
    use serde_bytes::ByteBuf;
    use threestrands_sync_envelope::{seal_org_manifest, OrgGoogleOAuth, OrgManifest};

    use super::*;
    use crate::models::MailProviderKind;

    #[test]
    fn decodes_fixed_length_hex_without_panicking_on_non_ascii_input() {
        assert_eq!(hex_decode::<2>(" aB01 ", "identifier"), Ok([0xab, 1]));
        assert_eq!(
            hex_decode::<2>("ab0", "identifier").unwrap_err(),
            "Invalid identifier length"
        );
        for invalid in ["aé0", "+a01"] {
            assert_eq!(
                hex_decode::<2>(invalid, "identifier").unwrap_err(),
                "Invalid identifier encoding"
            );
        }
    }

    #[derive(Default)]
    struct MemorySecretStore {
        entries: Mutex<HashMap<String, String>>,
    }

    impl OrgSecretStore for MemorySecretStore {
        fn get(&self, account: &str) -> Result<Option<String>, String> {
            Ok(self.entries.lock().unwrap().get(account).cloned())
        }

        fn set(&self, account: &str, value: &str) -> Result<(), String> {
            self.entries
                .lock()
                .unwrap()
                .insert(account.to_string(), value.to_string());
            Ok(())
        }

        fn delete(&self, account: &str) -> Result<(), String> {
            self.entries.lock().unwrap().remove(account);
            Ok(())
        }
    }

    #[tokio::test]
    async fn https_poll_applies_rotates_clients_and_keys_while_preserving_bound_client() {
        let manifest_bytes: Arc<Mutex<Vec<u8>>> = Arc::new(Mutex::new(Vec::new()));
        let app_state = manifest_bytes.clone();
        let router = Router::new()
            .route(
                "/org.cbor",
                get(
                    |headers: HeaderMap, State(state): State<Arc<Mutex<Vec<u8>>>>| async move {
                        let expected = "Bearer test-readonly-token";
                        let authorized = headers
                            .get(header::AUTHORIZATION)
                            .and_then(|v| v.to_str().ok())
                            == Some(expected);
                        if !authorized {
                            return (StatusCode::UNAUTHORIZED, Vec::new());
                        }
                        (StatusCode::OK, state.lock().unwrap().clone())
                    },
                ),
            )
            .with_state(app_state);
        let (origin, _) = crate::test_util::serve(router).await;

        let database = std::sync::Arc::new(Database::open_memory());
        let auth_config = AuthConfig::with_clients_for_test(None, None, vec![]);
        let secrets = MemorySecretStore::default();

        let org_id_bytes = [0xaa; ORG_ID_LEN];
        let org_id = hex_encode(&org_id_bytes);
        let key_1 = SigningKey::from_bytes(&[0x11; 32]);
        let key_2 = SigningKey::from_bytes(&[0x22; 32]);
        let read_key = [0x33; ORG_READ_KEY_LEN];

        save_sub_read_key(&secrets, &org_id, Some(&read_key)).unwrap();
        secrets
            .set(
                &sub_source_secret_slot(&org_id, 0),
                r#"{"bearer":"test-readonly-token"}"#,
            )
            .unwrap();
        database
            .upsert_org_subscription(
                &org_id,
                "Acme",
                &hex_encode(&key_1.verifying_key().to_bytes()),
                None,
                true,
                &[OrgSourceMeta {
                    kind: "https".to_string(),
                    config_json: format!(r#"{{"url":"{origin}/org.cbor"}}"#),
                    has_secrets: true,
                }],
                3600,
            )
            .unwrap();

        // Revision 1: two OAuth clients ("c1" and "c2"), plaintext/encrypted.
        let logo = test_org_logo(2, 2);
        let m1 = OrgManifest {
            published_at_ms: 1_800_000_000_000,
            org_name: "Acme Workspace".to_string(),
            google_oauth_clients: vec![
                OrgGoogleOAuth {
                    client_id: "c1.apps.googleusercontent.com".to_string(),
                    client_secret: "GOCSPX-c1".to_string(),
                    project_id: Some("p1".to_string()),
                    display_name: Some("Acme Client 1".to_string()),
                    domains: vec![],
                },
                OrgGoogleOAuth {
                    client_id: "c2.apps.googleusercontent.com".to_string(),
                    client_secret: "GOCSPX-c2".to_string(),
                    project_id: None,
                    display_name: None,
                    domains: vec![],
                },
            ],
            next_verify_key: Some(ByteBuf::from(key_2.verifying_key().to_bytes().to_vec())),
            next_mldsa_verify_key_hash: None,
            logo_png: Some(logo.clone().into()),
        };
        *manifest_bytes.lock().unwrap() =
            seal_org_manifest(&key_1, org_id_bytes, 1, Some(&read_key), &m1).unwrap();

        let outcome =
            poll_and_apply_subscription(&database, &auth_config, &secrets, &org_id, true, true)
                .await
                .unwrap();
        assert_eq!(
            outcome,
            OrgPollOutcome::Applied {
                revision: 1,
                key_rotated: true,
                imported_client_ids: vec![
                    "c1.apps.googleusercontent.com".to_string(),
                    "c2.apps.googleusercontent.com".to_string(),
                ],
            }
        );

        assert_eq!(
            database.list_organizations().unwrap()[0].logo_png,
            Some(logo)
        );

        // Same revision again -> UpToDate.
        let again =
            poll_and_apply_subscription(&database, &auth_config, &secrets, &org_id, true, true)
                .await
                .unwrap();
        assert_eq!(again, OrgPollOutcome::UpToDate);

        // Bind a mail account to c1; c2 stays unused.
        database
            .adopt_mail_account_with_client(
                "alice@acme.example",
                MailProviderKind::Gmail,
                Some("c1.apps.googleusercontent.com"),
            )
            .unwrap();

        // Revision 2 signed with rotated key_2 drops both c1 & c2 in favor of c3.
        let m2 = OrgManifest {
            published_at_ms: 1_800_000_100_000,
            org_name: "Acme Workspace".to_string(),
            google_oauth_clients: vec![OrgGoogleOAuth {
                client_id: "c3.apps.googleusercontent.com".to_string(),
                client_secret: "GOCSPX-c3".to_string(),
                project_id: None,
                display_name: Some("Acme Client 3".to_string()),
                domains: vec![],
            }],
            next_verify_key: None,
            next_mldsa_verify_key_hash: None,
            logo_png: None,
        };
        *manifest_bytes.lock().unwrap() =
            seal_org_manifest(&key_2, org_id_bytes, 2, Some(&read_key), &m2).unwrap();

        let rotated =
            poll_and_apply_subscription(&database, &auth_config, &secrets, &org_id, true, true)
                .await
                .unwrap();
        assert_eq!(
            rotated,
            OrgPollOutcome::Applied {
                revision: 2,
                key_rotated: false,
                imported_client_ids: vec!["c3.apps.googleusercontent.com".to_string()],
            }
        );

        // c1 was preserved (bound to alice), c2 was pruned (unused), c3 was added.
        let remaining_ids: Vec<String> = database
            .list_google_oauth_clients()
            .unwrap()
            .into_iter()
            .map(|c| c.client_id)
            .collect();
        assert!(remaining_ids.contains(&"c1.apps.googleusercontent.com".to_string()));
        assert!(!remaining_ids.contains(&"c2.apps.googleusercontent.com".to_string()));
        assert!(remaining_ids.contains(&"c3.apps.googleusercontent.com".to_string()));

        assert_eq!(database.list_organizations().unwrap()[0].logo_png, None);

        // Rollback to revision 1 (even if re-signed with key_2) is rejected.
        *manifest_bytes.lock().unwrap() =
            seal_org_manifest(&key_2, org_id_bytes, 1, Some(&read_key), &m1).unwrap();
        let err =
            poll_and_apply_subscription(&database, &auth_config, &secrets, &org_id, true, true)
                .await
                .unwrap_err();
        assert!(err.contains("rollback"), "{err}");

        // Retired key_1 can no longer sign even a higher revision once key_2 took effect.
        *manifest_bytes.lock().unwrap() =
            seal_org_manifest(&key_1, org_id_bytes, 3, Some(&read_key), &m2).unwrap();
        let retired_err =
            poll_and_apply_subscription(&database, &auth_config, &secrets, &org_id, true, true)
                .await
                .unwrap_err();
        assert!(retired_err.contains("signature"), "{retired_err}");
    }

    #[test]
    fn organization_logo_validation_rejects_other_formats_and_oversized_or_truncated_pngs() {
        let logo = test_org_logo(512, 512);
        assert!(validate_org_logo(&logo).is_ok());
        assert!(validate_org_logo(&test_org_logo(513, 1)).is_err());
        assert!(validate_org_logo(&vec![0; MAX_ORG_LOGO_PNG_BYTES + 1]).is_err());
        assert!(validate_org_logo(&logo[..logo.len() / 2]).is_err());
        assert!(validate_org_logo(b"<svg xmlns='http://www.w3.org/2000/svg'/>").is_err());
    }

    #[tokio::test]
    async fn folder_source_poll_fetches_and_verifies_encrypted_manifest() {
        let temp = crate::test_util::TempDir::named("org-folder");
        let temp_dir = temp.path().to_path_buf();
        let database = std::sync::Arc::new(Database::open_memory());
        let auth_config = AuthConfig::with_clients_for_test(None, None, vec![]);
        let secrets = MemorySecretStore::default();

        let org_id_bytes = [0x55; ORG_ID_LEN];
        let org_id = hex_encode(&org_id_bytes);
        let signing_key = SigningKey::from_bytes(&[0x44; 32]);
        let read_key = [0x66; ORG_READ_KEY_LEN];

        save_sub_read_key(&secrets, &org_id, Some(&read_key)).unwrap();
        database
            .upsert_org_subscription(
                &org_id,
                "Folder Org",
                &hex_encode(&signing_key.verifying_key().to_bytes()),
                None,
                true,
                &[OrgSourceMeta {
                    kind: "folder".to_string(),
                    config_json: serde_json::json!({ "path": &temp_dir }).to_string(),
                    has_secrets: false,
                }],
                1800,
            )
            .unwrap();

        let manifest = OrgManifest {
            published_at_ms: 1_800_000_000_000,
            org_name: "Folder Org".to_string(),
            google_oauth_clients: vec![OrgGoogleOAuth {
                client_id: "folder-c1.apps.googleusercontent.com".to_string(),
                client_secret: "GOCSPX-folder".to_string(),
                project_id: None,
                display_name: None,
                domains: vec![],
            }],
            next_verify_key: None,
            next_mldsa_verify_key_hash: None,
            logo_png: None,
        };
        let envelope =
            seal_org_manifest(&signing_key, org_id_bytes, 1, Some(&read_key), &manifest).unwrap();
        std::fs::write(temp_dir.join(DEFAULT_MANIFEST_FILENAME), envelope).unwrap();

        let outcome =
            poll_and_apply_subscription(&database, &auth_config, &secrets, &org_id, false, true)
                .await
                .unwrap();
        assert_eq!(
            outcome,
            OrgPollOutcome::Applied {
                revision: 1,
                key_rotated: false,
                imported_client_ids: vec!["folder-c1.apps.googleusercontent.com".to_string()],
            }
        );
    }

    #[tokio::test]
    async fn folder_source_poll_verifies_v2_hybrid_rotates_and_refuses_v1_downgrade() {
        use threestrands_sync_envelope::{
            org_mldsa_verify_key_hash, seal_org_manifest_v2, HybridSigningKey,
        };

        let temp = crate::test_util::TempDir::named("org-folder-v2");
        let temp_dir = temp.path().to_path_buf();
        let database = std::sync::Arc::new(Database::open_memory());
        let auth_config = AuthConfig::with_clients_for_test(None, None, vec![]);
        let secrets = MemorySecretStore::default();

        let org_id_bytes = [0x75; ORG_ID_LEN];
        let org_id = hex_encode(&org_id_bytes);
        let key_1 = HybridSigningKey::from_parts(SigningKey::from_bytes(&[0x44; 32]), [0x81; 32]);
        let key_2 = HybridSigningKey::from_parts(SigningKey::from_bytes(&[0x45; 32]), [0x82; 32]);
        let hash_1 = hex_encode(&org_mldsa_verify_key_hash(
            key_1.verifying_key().mldsa_bytes(),
        ));
        let hash_2 = hex_encode(&org_mldsa_verify_key_hash(
            key_2.verifying_key().mldsa_bytes(),
        ));
        let read_key = [0x66; ORG_READ_KEY_LEN];

        save_sub_read_key(&secrets, &org_id, Some(&read_key)).unwrap();
        database
            .upsert_org_subscription(
                &org_id,
                "Hybrid Org",
                &hex_encode(&key_1.verifying_key().ed25519().to_bytes()),
                Some(&hash_1),
                true,
                &[OrgSourceMeta {
                    kind: "folder".to_string(),
                    config_json: serde_json::json!({ "path": &temp_dir }).to_string(),
                    has_secrets: false,
                }],
                1800,
            )
            .unwrap();

        let m1 = OrgManifest {
            published_at_ms: 1_800_000_000_000,
            org_name: "Hybrid Org".to_string(),
            google_oauth_clients: vec![OrgGoogleOAuth {
                client_id: "hybrid-c1.apps.googleusercontent.com".to_string(),
                client_secret: "GOCSPX-h1".to_string(),
                project_id: None,
                display_name: None,
                domains: vec![],
            }],
            next_verify_key: Some(ByteBuf::from(
                key_2.verifying_key().ed25519().to_bytes().to_vec(),
            )),
            next_mldsa_verify_key_hash: Some(ByteBuf::from(
                org_mldsa_verify_key_hash(key_2.verifying_key().mldsa_bytes()).to_vec(),
            )),
            logo_png: None,
        };
        let env1 = seal_org_manifest_v2(&key_1, org_id_bytes, 1, Some(&read_key), &m1).unwrap();
        std::fs::write(temp_dir.join(DEFAULT_MANIFEST_FILENAME), env1).unwrap();
        let out1 =
            poll_and_apply_subscription(&database, &auth_config, &secrets, &org_id, false, true)
                .await
                .unwrap();
        assert_eq!(
            out1,
            OrgPollOutcome::Applied {
                revision: 1,
                key_rotated: true,
                imported_client_ids: vec!["hybrid-c1.apps.googleusercontent.com".to_string()],
            }
        );

        // Downgrade attempt using a v1 manifest signed by the same Ed25519 key is refused.
        let v1_downgrade = OrgManifest {
            published_at_ms: 1_800_000_100_000,
            org_name: "Hybrid Org".to_string(),
            google_oauth_clients: vec![],
            next_verify_key: None,
            next_mldsa_verify_key_hash: None,
            logo_png: None,
        };
        let bad_v1 = seal_org_manifest(
            key_1.ed25519(),
            org_id_bytes,
            2,
            Some(&read_key),
            &v1_downgrade,
        )
        .unwrap();
        std::fs::write(temp_dir.join(DEFAULT_MANIFEST_FILENAME), bad_v1).unwrap();
        assert!(poll_and_apply_subscription(
            &database,
            &auth_config,
            &secrets,
            &org_id,
            false,
            true
        )
        .await
        .is_err());

        // Rotation to key_2 succeeds and updates both stored key fields.
        let env2 =
            seal_org_manifest_v2(&key_2, org_id_bytes, 2, Some(&read_key), &v1_downgrade).unwrap();
        std::fs::write(temp_dir.join(DEFAULT_MANIFEST_FILENAME), env2).unwrap();
        poll_and_apply_subscription(&database, &auth_config, &secrets, &org_id, false, true)
            .await
            .unwrap();
        let sub = database.get_org_subscription(&org_id).unwrap().unwrap();
        assert_eq!(sub.last_revision, 2);
        assert_eq!(
            sub.verify_key_hex,
            hex_encode(&key_2.verifying_key().ed25519().to_bytes())
        );
        assert_eq!(
            sub.mldsa_verify_key_hash_hex.as_deref(),
            Some(hash_2.as_str())
        );
        assert_eq!(sub.pending_verify_key_hex, None);
        assert_eq!(sub.pending_mldsa_verify_key_hash_hex, None);
    }
}
