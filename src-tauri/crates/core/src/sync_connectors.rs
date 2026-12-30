//! Typed configuration, secrets, and per-connector operations for every
//! replicated-sync transport kind. One place that knows how a
//! `sync_transports` row's `(kind, config_json)` maps to a live adapter, so
//! the engine, the Settings status, and connector removal never match on a
//! kind string themselves.
//!
//! Adding a connector kind means adding a variant to [`TransportConfig`],
//! [`TransportSecrets`] (if it has a secret), and [`Connector`] — nothing
//! else in `replicated_sync.rs` or the commands needs to change.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use threestrands_sync_transport::SyncTransport;

use crate::s3_transport::{S3Config, S3Credentials, S3Transport};
use crate::sync_folder::SyncFolderTransport;

pub const FOLDER_KIND: &str = "folder";
pub const S3_KIND: &str = "s3";

/// The longest connector name Settings accepts, matching the device-name
/// limit (`MAX_DEVICE_LABEL_CHARS`).
pub const MAX_CONNECTOR_LABEL_CHARS: usize = 60;

/// Whether this app version knows how to handle connectors of `kind`.
pub fn is_known_kind(kind: &str) -> bool {
    matches!(kind, FOLDER_KIND | S3_KIND)
}

// ================================ Configuration ==============================

/// Where a connector stores its data, normalized so two rows pointing at the
/// same folder or S3 bucket/prefix compare equal even when formatting,
/// labels, or credentials differ.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ConnectorTarget {
    Folder(String),
    S3 {
        origin: String,
        bucket: String,
        prefix: String,
    },
}

/// A folder connector's persisted config. `path` stays a `String` (written
/// with `to_string_lossy`) exactly as rows have always stored it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderConfig {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// The non-secret configuration of one connector, as persisted in
/// `sync_transports(kind, config_json)`. Older app versions read these
/// same JSON shapes and ignore the optional `label`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransportConfig {
    Folder(FolderConfig),
    S3(S3Config),
}

impl TransportConfig {
    /// Parses a persisted row. `None` for an unknown kind or malformed
    /// JSON — such a row is skipped, never a panic.
    pub fn from_row(kind: &str, config_json: &str) -> Option<Self> {
        match kind {
            FOLDER_KIND => serde_json::from_str(config_json).ok().map(Self::Folder),
            S3_KIND => serde_json::from_str(config_json).ok().map(Self::S3),
            _ => None,
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Self::Folder(_) => FOLDER_KIND,
            Self::S3(_) => S3_KIND,
        }
    }

    pub fn to_config_json(&self) -> Result<String, String> {
        match self {
            Self::Folder(config) => serde_json::to_string(config),
            Self::S3(config) => serde_json::to_string(config),
        }
        .map_err(|error| error.to_string())
    }

    /// The user-chosen name, if any.
    pub fn label(&self) -> Option<&str> {
        match self {
            Self::Folder(config) => config.label.as_deref(),
            Self::S3(config) => config.label.as_deref(),
        }
        .filter(|label| !label.trim().is_empty())
    }

    /// Sets (or, with `None` or a blank string, clears) the name.
    pub fn set_label(&mut self, label: Option<&str>) {
        let label = label
            .map(str::trim)
            .filter(|label| !label.is_empty())
            .map(str::to_string);
        match self {
            Self::Folder(config) => config.label = label,
            Self::S3(config) => config.label = label,
        }
    }

    /// Where this connector points, for display — never a credential.
    pub fn location(&self) -> String {
        match self {
            Self::Folder(config) => std::path::Path::new(&config.path).display().to_string(),
            Self::S3(config) => config.display_location(),
        }
    }

    /// Canonical identity of this connector's backing storage, ignoring
    /// labels, credentials, and incidental formatting differences.
    pub fn target(&self) -> ConnectorTarget {
        match self {
            Self::Folder(config) => {
                let path = std::path::Path::new(&config.path);
                let normalized = match std::fs::canonicalize(path) {
                    Ok(canonical) => canonical.to_string_lossy().into_owned(),
                    Err(_) => {
                        let fallback = path
                            .components()
                            .collect::<std::path::PathBuf>()
                            .to_string_lossy()
                            .into_owned();
                        #[cfg(windows)]
                        let fallback = fallback.to_lowercase();
                        fallback
                    }
                };
                ConnectorTarget::Folder(normalized)
            }
            Self::S3(config) => {
                let origin =
                    crate::endpoint_origin::EndpointOrigin::parse(&config.endpoint, "Endpoint URL")
                        .map(|origin| origin.base_url())
                        .unwrap_or_else(|_| {
                            config
                                .endpoint
                                .trim()
                                .trim_end_matches('/')
                                .to_ascii_lowercase()
                        });
                ConnectorTarget::S3 {
                    origin,
                    bucket: config.bucket.trim().to_ascii_lowercase(),
                    prefix: config.prefix.trim().trim_matches('/').to_string(),
                }
            }
        }
    }

    /// Whether two connector configs point at the same backing storage.
    pub fn same_target(&self, other: &Self) -> bool {
        self.target() == other.target()
    }

    /// User-facing message when adding/updating a connector would duplicate
    /// another configured connector's target.
    pub fn duplicate_target_error(&self) -> &'static str {
        match self {
            Self::Folder(_) => "This folder is already added as a connector",
            Self::S3(config) => {
                if config.prefix.trim().trim_matches('/').is_empty() {
                    "This S3 bucket is already added as a connector"
                } else {
                    "This S3 bucket and folder are already added as a connector"
                }
            }
        }
    }

    /// Whether "delete files and disconnect" can remove this connector's
    /// synchronized data.
    pub fn supports_delete_data(&self) -> bool {
        matches!(self, Self::Folder(_) | Self::S3(_))
    }

    /// Checks that `secrets` is the right kind for this connector (or
    /// absent where the connector has none, or where it's optional).
    fn check_secrets(&self, secrets: Option<&TransportSecrets>) -> Result<(), String> {
        match (self, secrets) {
            (Self::Folder(_), None) | (Self::S3(_), Some(TransportSecrets::S3(_))) => Ok(()),
            (Self::S3(_), None) => Err("S3 storage needs an access key and secret".to_string()),
            _ => Err("Those credentials don't belong to this kind of connector".to_string()),
        }
    }

    /// Validates the config (and its secrets, where the adapter checks them
    /// at construction) before anything is persisted. The folder kind is
    /// checked when the live adapter opens, as it always has been; only S3
    /// is rejected up front.
    pub fn validate(
        &self,
        instance_id: &str,
        secrets: Option<&TransportSecrets>,
    ) -> Result<(), String> {
        self.check_secrets(secrets)?;
        if self
            .label()
            .is_some_and(|label| label.chars().count() > MAX_CONNECTOR_LABEL_CHARS)
        {
            return Err(format!(
                "Connector names can be at most {MAX_CONNECTOR_LABEL_CHARS} characters"
            ));
        }
        if let (Self::S3(config), Some(TransportSecrets::S3(credentials))) = (self, secrets) {
            S3Transport::new(instance_id, config, credentials)
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    }
}

// ================================== Secrets ==================================

/// A connector's secret half. Stored only in the OS keychain, under a
/// per-kind service and the instance id; never in SQLite, never exported.
#[derive(Clone, PartialEq, Eq)]
pub enum TransportSecrets {
    S3(S3Credentials),
}

impl std::fmt::Debug for TransportSecrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::S3(credentials) => write!(f, "S3({credentials:?})"),
        }
    }
}

/// Replacement credentials as Settings sends them, tagged by kind:
/// `{ "kind": "s3", "accessKeyId": …, "secretAccessKey": …, "sessionToken"? }`.
/// Deserialize-only, and never `Debug`, so it can't be echoed back or logged.
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ConnectorCredentials {
    S3(S3Credentials),
}

impl ConnectorCredentials {
    pub fn into_secrets(self) -> Result<TransportSecrets, String> {
        match self {
            Self::S3(credentials) => Ok(TransportSecrets::S3(credentials)),
        }
    }
}

use crate::keychain::KeychainDomain;

/// The keychain domain holding secrets for `kind`, if that kind has any.
fn secret_domain(kind: &str) -> Option<KeychainDomain> {
    match kind {
        S3_KIND => Some(KeychainDomain::ReplicatedSyncS3),
        _ => None,
    }
}

impl TransportSecrets {
    fn kind(&self) -> &'static str {
        match self {
            Self::S3(_) => S3_KIND,
        }
    }

    /// The secret as carried inside a join code: the `S3Credentials` JSON.
    pub fn to_portable_json(&self) -> Result<String, String> {
        match self {
            Self::S3(credentials) => {
                serde_json::to_string(credentials).map_err(|error| error.to_string())
            }
        }
    }

    /// Reverses [`Self::to_portable_json`] for a connector of `kind`.
    /// Errors never echo the JSON.
    pub fn from_portable_json(kind: &str, json: &str) -> Result<Self, String> {
        let unreadable = || "The credentials in this join code are unreadable".to_string();
        match kind {
            S3_KIND => serde_json::from_str(json)
                .map(Self::S3)
                .map_err(|_| unreadable()),
            _ => Err(unreadable()),
        }
    }

    pub fn store(&self, instance_id: &str) -> Result<(), String> {
        let domain = secret_domain(self.kind()).expect("every secret kind has a keychain domain");
        let value = match self {
            Self::S3(credentials) => {
                serde_json::to_string(credentials).map_err(|error| error.to_string())?
            }
        };
        secret_store::set(domain, instance_id, &value)
    }

    /// Loads the stored secret for a connector of `kind`. `Ok(None)` when
    /// nothing is stored or the kind has no secret.
    pub fn load(kind: &str, instance_id: &str) -> Result<Option<Self>, String> {
        let Some(domain) = secret_domain(kind) else {
            return Ok(None);
        };
        let Some(value) = secret_store::get(domain, instance_id)? else {
            return Ok(None);
        };
        match kind {
            // A malformed keychain value is reported without echoing it.
            S3_KIND => serde_json::from_str(&value)
                .map(|credentials| Some(Self::S3(credentials)))
                .map_err(|_| {
                    "The stored S3 credentials are unreadable; replace them in Settings".to_string()
                }),
            _ => Ok(None),
        }
    }

    /// Deletes whatever secret a connector of `kind` has; a no-op when
    /// nothing is stored.
    pub fn delete(kind: &str, instance_id: &str) -> Result<(), String> {
        match secret_domain(kind) {
            Some(domain) => secret_store::delete(domain, instance_id),
            None => Ok(()),
        }
    }

    /// Deletes this instance's secret under every kind — for a row whose
    /// kind is unknown or already gone.
    pub fn delete_every_kind(instance_id: &str) -> Result<(), String> {
        for kind in [S3_KIND] {
            Self::delete(kind, instance_id)?;
        }
        Ok(())
    }
}

#[cfg(not(test))]
use crate::keychain as secret_store;

#[cfg(test)]
pub mod secret_store {
    use crate::keychain::KeychainDomain;
    use std::cell::Cell;
    use std::collections::HashMap;
    use std::future::Future;
    use std::sync::{Mutex, OnceLock};

    type AccountKey = (KeychainDomain, String);

    tokio::task_local! {
        static FAIL_NEXT_SET_DOMAIN: Cell<Option<KeychainDomain>>;
    }

    #[derive(Default)]
    struct Store {
        values: HashMap<AccountKey, String>,
        // Account-specific failures are keyed by accounts unique to each test.
        // Each value counts the successful calls before a one-shot failure.
        fail_get: HashMap<AccountKey, usize>,
        fail_set: HashMap<AccountKey, usize>,
        fail_delete: HashMap<AccountKey, usize>,
    }

    fn store() -> &'static Mutex<Store> {
        static STORE: OnceLock<Mutex<Store>> = OnceLock::new();
        STORE.get_or_init(Default::default)
    }

    fn check_failure<K: Eq + std::hash::Hash>(
        failures: &mut HashMap<K, usize>,
        key: &K,
        message: &str,
    ) -> Result<(), String> {
        match failures.get_mut(key) {
            Some(0) => {
                failures.remove(key);
                Err(message.to_string())
            }
            Some(remaining) => {
                *remaining -= 1;
                Ok(())
            }
            None => Ok(()),
        }
    }

    pub fn fail_next_get(domain: KeychainDomain, account: &str) {
        store()
            .lock()
            .unwrap()
            .fail_get
            .insert((domain, account.to_string()), 0);
    }

    pub fn fail_next_set(domain: KeychainDomain, account: &str) {
        fail_set_after(domain, account, 0);
    }

    /// Fails the `set` after `successes` successful ones for `(domain, account)`,
    /// e.g. `1` to let `add_transport` store and fail rollback's restore.
    pub fn fail_set_after(domain: KeychainDomain, account: &str, successes: usize) {
        store()
            .lock()
            .unwrap()
            .fail_set
            .insert((domain, account.to_string()), successes);
    }

    /// Fails the next write to `domain` within `work`, where the connector's
    /// generated instance ID is unknown. The failure is discarded with the scope.
    pub async fn with_next_set_failure<T>(
        domain: KeychainDomain,
        work: impl Future<Output = T>,
    ) -> T {
        FAIL_NEXT_SET_DOMAIN
            .scope(Cell::new(Some(domain)), work)
            .await
    }

    pub fn fail_next_delete(domain: KeychainDomain, account: &str) {
        store()
            .lock()
            .unwrap()
            .fail_delete
            .insert((domain, account.to_string()), 0);
    }

    pub fn get(domain: KeychainDomain, account: &str) -> Result<Option<String>, String> {
        let mut store = store().lock().unwrap();
        check_failure(
            &mut store.fail_get,
            &(domain, account.to_string()),
            "injected keychain read failure",
        )?;
        Ok(store.values.get(&(domain, account.to_string())).cloned())
    }

    pub fn set(domain: KeychainDomain, account: &str, value: &str) -> Result<(), String> {
        let mut store = store().lock().unwrap();
        check_failure(
            &mut store.fail_set,
            &(domain, account.to_string()),
            "injected keychain write failure",
        )?;
        let fail_scoped_write = FAIL_NEXT_SET_DOMAIN
            .try_with(|pending| pending.get() == Some(domain) && pending.take().is_some())
            .unwrap_or(false);
        if fail_scoped_write {
            return Err("injected keychain write failure".to_string());
        }
        store
            .values
            .insert((domain, account.to_string()), value.to_string());
        Ok(())
    }

    pub fn delete(domain: KeychainDomain, account: &str) -> Result<(), String> {
        let mut store = store().lock().unwrap();
        check_failure(
            &mut store.fail_delete,
            &(domain, account.to_string()),
            "injected keychain delete failure",
        )?;
        store.values.remove(&(domain, account.to_string()));
        Ok(())
    }

    #[tokio::test]
    async fn scoped_write_failure_is_one_shot_and_local_to_the_task() {
        let domain = KeychainDomain::ReplicatedSyncS3;
        let account = uuid::Uuid::new_v4().to_string();

        with_next_set_failure(domain, async {
            let spawned_account = account.clone();
            tokio::spawn(async move { set(domain, &spawned_account, "other task") })
                .await
                .unwrap()
                .unwrap();

            assert_eq!(
                set(domain, &account, "injected failure").unwrap_err(),
                "injected keychain write failure"
            );
            set(domain, &account, "retry").unwrap();
        })
        .await;

        delete(domain, &account).unwrap();
    }

    /// Every stored value, for tests asserting where a secret did or
    /// didn't land.
    pub fn values_for(account: &str) -> Vec<String> {
        store()
            .lock()
            .unwrap()
            .values
            .iter()
            .filter(|((_, stored_account), _)| stored_account == account)
            .map(|(_, value)| value.clone())
            .collect()
    }
}

// ================================= Connector =================================

/// One live connector, keeping its concrete adapter so the operations the
/// provider-neutral [`SyncTransport`] trait deliberately lacks (storage
/// estimate, delete-all) are available without matching on a kind
/// string.
pub enum Connector {
    Folder(SyncFolderTransport),
    S3(S3Transport),
}

impl Connector {
    /// Opens the live adapter for `config`, with `secrets` loaded by the
    /// caller. `Err` when the folder can't be opened, the endpoint is
    /// invalid, or a required secret is missing.
    pub async fn open(
        instance_id: &str,
        config: &TransportConfig,
        secrets: Option<TransportSecrets>,
    ) -> Result<Self, String> {
        match config {
            TransportConfig::Folder(folder) => {
                SyncFolderTransport::open(instance_id, std::path::Path::new(&folder.path))
                    .await
                    .map(Self::Folder)
                    .map_err(|error| error.to_string())
            }
            TransportConfig::S3(s3) => match secrets {
                Some(TransportSecrets::S3(credentials)) => {
                    S3Transport::new(instance_id, s3, &credentials)
                        .map(Self::S3)
                        .map_err(|error| error.to_string())
                }
                _ => Err("No S3 credentials are stored for this connector".to_string()),
            },
        }
    }

    /// Opens a persisted connector, loading its secrets from the keychain.
    /// Missing S3 credentials fail the open.
    pub async fn open_persisted(
        instance_id: &str,
        config: &TransportConfig,
    ) -> Result<Self, String> {
        let secrets = TransportSecrets::load(config.kind(), instance_id)?;
        Self::open(instance_id, config, secrets).await
    }

    pub fn transport(&self) -> &dyn SyncTransport {
        match self {
            Self::Folder(transport) => transport,
            Self::S3(transport) => transport,
        }
    }

    pub fn into_transport(self) -> Arc<dyn SyncTransport> {
        match self {
            Self::Folder(transport) => Arc::new(transport),
            Self::S3(transport) => Arc::new(transport),
        }
    }

    /// Bytes stored in this connector's corpus, where the storage can say.
    pub async fn corpus_size_bytes(&self) -> Option<u64> {
        match self {
            Self::Folder(folder) => folder.corpus_size_bytes().await.ok(),
            Self::S3(s3) => s3.corpus_size_bytes().await.ok(),
        }
    }

    /// Removes this connector's synchronized data from its storage. Only
    /// the kinds [`TransportConfig::supports_delete_data`] names support it.
    pub async fn delete_all_corpus_data(&self) -> Result<(), String> {
        match self {
            Self::Folder(folder) => folder
                .delete_all_corpus_data()
                .await
                .map_err(|error| error.to_string()),
            Self::S3(s3) => s3
                .delete_all_corpus_data()
                .await
                .map_err(|error| error.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s3_config() -> S3Config {
        S3Config {
            endpoint: "https://s3.us-east-1.amazonaws.com".to_string(),
            region: "us-east-1".to_string(),
            bucket: "sync-bucket".to_string(),
            prefix: String::new(),
            path_style: false,
            label: None,
        }
    }

    fn s3_credentials() -> S3Credentials {
        S3Credentials {
            access_key_id: "AKIAEXAMPLE".to_string(),
            secret_access_key: "s3-secret-value".to_string(),
            session_token: None,
        }
    }

    #[test]
    fn rows_written_before_typed_configs_still_parse() {
        // The exact JSON the pre-refactor `add_*_transport` functions wrote.
        let folder =
            TransportConfig::from_row("folder", r#"{"path":"/Users/me/Dropbox/Sync"}"#).unwrap();
        assert_eq!(
            folder,
            TransportConfig::Folder(FolderConfig {
                path: "/Users/me/Dropbox/Sync".to_string(),
                label: None
            })
        );
        let s3 = TransportConfig::from_row(
            "s3",
            r#"{"endpoint":"https://s3.example.com","region":"auto","bucket":"b-1","prefix":"p","pathStyle":true}"#,
        )
        .unwrap();
        assert_eq!(s3.kind(), "s3");
        assert_eq!(s3.location(), "https://s3.example.com · b-1/p");
    }

    #[test]
    fn unknown_kinds_and_malformed_json_yield_none() {
        assert_eq!(
            TransportConfig::from_row("carrier-pigeon", r#"{"path":"/x"}"#),
            None
        );
        assert_eq!(TransportConfig::from_row("folder", "not json"), None);
        assert_eq!(
            TransportConfig::from_row("folder", r#"{"baseUrl":"https://x"}"#),
            None
        );
        assert_eq!(
            TransportConfig::from_row("s3", r#"{"endpoint":"https://x"}"#),
            None
        );
    }

    #[test]
    fn every_kind_round_trips_through_its_row_with_a_label() {
        let mut configs = vec![
            TransportConfig::Folder(FolderConfig {
                path: "/tmp/sync".to_string(),
                label: None,
            }),
            TransportConfig::S3(s3_config()),
        ];
        for config in &mut configs {
            config.set_label(Some("  Work  "));
            assert_eq!(config.label(), Some("Work"));
            let json = config.to_config_json().unwrap();
            assert_eq!(
                TransportConfig::from_row(config.kind(), &json).as_ref(),
                Some(&*config)
            );
            config.set_label(Some("   "));
            assert_eq!(config.label(), None);
            assert!(!config.to_config_json().unwrap().contains("label"));
        }
    }

    #[test]
    fn a_labelled_folder_row_stays_readable_by_the_old_path_lookup() {
        // Older app versions read only `path`; the added `label` must not
        // move or rename it.
        let mut config = TransportConfig::Folder(FolderConfig {
            path: "/tmp/sync".to_string(),
            label: None,
        });
        config.set_label(Some("Laptop"));
        let value: serde_json::Value =
            serde_json::from_str(&config.to_config_json().unwrap()).unwrap();
        assert_eq!(value["path"], "/tmp/sync");
    }

    #[test]
    fn connector_names_are_limited_below_at_and_above_the_limit() {
        let credentials = TransportSecrets::S3(s3_credentials());
        let mut config = TransportConfig::S3(s3_config());
        for (length, ok) in [
            (MAX_CONNECTOR_LABEL_CHARS - 1, true),
            (MAX_CONNECTOR_LABEL_CHARS, true),
            (MAX_CONNECTOR_LABEL_CHARS + 1, false),
        ] {
            config.set_label(Some(&"é".repeat(length)));
            assert_eq!(
                config.validate("s3", Some(&credentials)).is_ok(),
                ok,
                "length {length}"
            );
        }
    }

    #[test]
    fn credentials_from_settings_deserialize_by_kind() {
        let s3: ConnectorCredentials = serde_json::from_str(
            r#"{"kind":"s3","accessKeyId":"AKIAEXAMPLE","secretAccessKey":"s3-secret-value","sessionToken":null}"#,
        )
        .unwrap();
        assert_eq!(
            s3.into_secrets().unwrap(),
            TransportSecrets::S3(s3_credentials())
        );

        assert!(serde_json::from_str::<ConnectorCredentials>(r#"{"kind":"folder"}"#).is_err());
        assert!(
            serde_json::from_str::<ConnectorCredentials>(r#"{"kind":"s3","accessKeyId":"a"}"#)
                .is_err()
        );
    }

    #[test]
    fn only_folder_and_s3_support_deleting_data() {
        assert!(TransportConfig::Folder(FolderConfig {
            path: "/x".to_string(),
            label: None
        })
        .supports_delete_data());
        assert!(TransportConfig::S3(s3_config()).supports_delete_data());
    }

    #[test]
    fn validation_matches_secrets_to_their_kind() {
        let s3 = TransportConfig::S3(s3_config());
        assert!(s3
            .validate("s3", Some(&TransportSecrets::S3(s3_credentials())))
            .is_ok());
        assert!(s3.validate("s3", None).is_err());

        let folder = TransportConfig::Folder(FolderConfig {
            path: "/x".to_string(),
            label: None,
        });
        assert!(folder.validate("f", None).is_ok());
        assert!(folder
            .validate("f", Some(&TransportSecrets::S3(s3_credentials())))
            .is_err());

        let mut bad = s3_config();
        bad.endpoint = "http://s3.example.com".to_string();
        assert!(TransportConfig::S3(bad)
            .validate("s3", Some(&TransportSecrets::S3(s3_credentials())))
            .is_err());
    }

    #[test]
    fn secrets_round_trip_per_kind_and_delete_cleanly() {
        let id = format!("secrets-{}", uuid::Uuid::new_v4());
        TransportSecrets::S3(s3_credentials()).store(&id).unwrap();
        assert_eq!(
            TransportSecrets::load("s3", &id).unwrap(),
            Some(TransportSecrets::S3(s3_credentials()))
        );
        assert_eq!(TransportSecrets::load("folder", &id).unwrap(), None);

        TransportSecrets::delete("s3", &id).unwrap();
        assert_eq!(TransportSecrets::load("s3", &id).unwrap(), None);

        TransportSecrets::S3(s3_credentials()).store(&id).unwrap();
        TransportSecrets::delete_every_kind(&id).unwrap();
        assert!(secret_store::values_for(&id).is_empty());
    }

    #[test]
    fn secrets_round_trip_through_their_portable_json() {
        for secrets in [TransportSecrets::S3(s3_credentials())] {
            let json = secrets.to_portable_json().unwrap();
            assert_eq!(
                TransportSecrets::from_portable_json(secrets.kind(), &json).unwrap(),
                secrets
            );
        }
        let error =
            TransportSecrets::from_portable_json("s3", "{\"secret\":\"leak-me\"}").unwrap_err();
        assert!(!error.contains("leak-me"));
        assert!(TransportSecrets::from_portable_json("folder", "{}").is_err());
    }

    #[test]
    fn unreadable_s3_credentials_are_reported_without_echoing_them() {
        let id = format!("garbled-{}", uuid::Uuid::new_v4());
        secret_store::set(
            KeychainDomain::ReplicatedSyncS3,
            &id,
            "garbled-secret-material",
        )
        .unwrap();
        let error = TransportSecrets::load("s3", &id).unwrap_err();
        assert!(!error.contains("garbled-secret-material"));
    }

    #[test]
    fn secrets_debug_output_is_redacted() {
        let debug = format!("{:?}", TransportSecrets::S3(s3_credentials()));
        assert!(!debug.contains("s3-secret-value"));
        assert!(!debug.contains("AKIAEXAMPLE"));
    }

    #[tokio::test]
    async fn an_s3_connector_without_credentials_does_not_open() {
        let config = TransportConfig::S3(s3_config());
        let id = format!("no-credentials-{}", uuid::Uuid::new_v4());
        assert!(Connector::open_persisted(&id, &config).await.is_err());
    }

    #[tokio::test]
    async fn connector_operations_dispatch_to_the_folder_adapter() {
        let dir = crate::test_util::TempDir::named("threestrands-connector-ops");
        let path = dir.path();
        let config = TransportConfig::Folder(FolderConfig {
            path: path.to_string_lossy().into_owned(),
            label: None,
        });
        let connector = Connector::open_persisted("folder", &config).await.unwrap();
        let cid = threestrands_sync_transport::Cid::for_bytes(b"ops");
        connector
            .transport()
            .put_object(&cid, b"ops")
            .await
            .unwrap();
        assert!(connector.corpus_size_bytes().await.unwrap() > 0);
        connector.delete_all_corpus_data().await.unwrap();
        assert_eq!(
            connector.transport().get_object(&cid).await,
            Err(threestrands_sync_transport::TransportError::NotFound)
        );
    }

    #[tokio::test]
    async fn connector_operations_dispatch_to_the_s3_adapter() {
        use crate::s3_transport::fake_server::FakeS3Server;
        let server = FakeS3Server::spawn().await;
        let config = TransportConfig::S3(server.config(""));
        let connector = Connector::open(
            "s3",
            &config,
            Some(TransportSecrets::S3(FakeS3Server::credentials())),
        )
        .await
        .unwrap();
        let cid = threestrands_sync_transport::Cid::for_bytes(b"ops");
        connector
            .transport()
            .put_object(&cid, b"ops")
            .await
            .unwrap();
        assert_eq!(connector.corpus_size_bytes().await, Some(3));
        connector.delete_all_corpus_data().await.unwrap();
        assert!(server.state().objects.is_empty());
    }

    #[test]
    fn folder_target_normalizes_equivalent_paths_and_distinguishes_different_dirs() {
        let dir_a = crate::test_util::TempDir::named("threestrands-target-a");
        let dir_b = crate::test_util::TempDir::named("threestrands-target-b");
        let a_path = dir_a.path().to_string_lossy().into_owned();
        let a_with_slash_and_dot = format!("{a_path}/./");

        let cfg_a = TransportConfig::Folder(FolderConfig {
            path: a_path.clone(),
            label: Some("Primary".to_string()),
        });
        let cfg_a_variant = TransportConfig::Folder(FolderConfig {
            path: a_with_slash_and_dot,
            label: Some("Copy".to_string()),
        });
        let cfg_b = TransportConfig::Folder(FolderConfig {
            path: dir_b.path().to_string_lossy().into_owned(),
            label: None,
        });

        assert!(cfg_a.same_target(&cfg_a_variant));
        assert!(!cfg_a.same_target(&cfg_b));

        #[cfg(unix)]
        {
            let link_parent = crate::test_util::TempDir::named("threestrands-target-link");
            let link_path = link_parent.path().join("alias");
            std::os::unix::fs::symlink(dir_a.path(), &link_path).unwrap();
            let cfg_link = TransportConfig::Folder(FolderConfig {
                path: link_path.to_string_lossy().into_owned(),
                label: None,
            });
            assert!(cfg_a.same_target(&cfg_link));
        }

        // Nonexistent paths fall back to lexical normalization without panicking.
        let missing_1 = TransportConfig::Folder(FolderConfig {
            path: "/nonexistent/threestrands-sync-folder/".to_string(),
            label: None,
        });
        let missing_2 = TransportConfig::Folder(FolderConfig {
            path: "/nonexistent/./threestrands-sync-folder".to_string(),
            label: Some("Offline".to_string()),
        });
        let missing_3 = TransportConfig::Folder(FolderConfig {
            path: "/nonexistent/other-sync-folder".to_string(),
            label: None,
        });
        assert!(missing_1.same_target(&missing_2));
        assert!(!missing_1.same_target(&missing_3));
    }

    #[test]
    fn s3_target_normalizes_endpoint_bucket_and_prefix_and_ignores_label_region_path_style() {
        let base = TransportConfig::S3(S3Config {
            endpoint: "https://s3.us-east-1.amazonaws.com".to_string(),
            region: "us-east-1".to_string(),
            bucket: "sync-bucket".to_string(),
            prefix: "team".to_string(),
            path_style: false,
            label: Some("Work".to_string()),
        });
        let variant = TransportConfig::S3(S3Config {
            endpoint: "https://S3.US-EAST-1.AMAZONAWS.COM:443/".to_string(),
            region: "auto".to_string(),
            bucket: "SYNC-BUCKET".to_string(),
            prefix: "/team/".to_string(),
            path_style: true,
            label: Some("Personal".to_string()),
        });
        let different_bucket = TransportConfig::S3(S3Config {
            bucket: "other-bucket".to_string(),
            ..s3_config()
        });
        let different_prefix = TransportConfig::S3(S3Config {
            prefix: "other".to_string(),
            ..s3_config()
        });
        let malformed = TransportConfig::S3(S3Config {
            endpoint: "NOT A URL/".to_string(),
            region: "us-east-1".to_string(),
            bucket: "sync-bucket".to_string(),
            prefix: "".to_string(),
            path_style: false,
            label: None,
        });
        let malformed_same = TransportConfig::S3(S3Config {
            endpoint: "  not a url  ".to_string(),
            region: "auto".to_string(),
            bucket: "SYNC-BUCKET".to_string(),
            prefix: "/".to_string(),
            path_style: true,
            label: Some("Legacy".to_string()),
        });

        assert!(base.same_target(&variant));
        assert!(!base.same_target(&different_bucket));
        assert!(!base.same_target(&different_prefix));
        assert!(malformed.same_target(&malformed_same));
    }
}
