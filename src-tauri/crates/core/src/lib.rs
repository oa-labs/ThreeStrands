#![cfg_attr(mobile, allow(dead_code, unused_imports))]

pub mod agents;
pub mod ai;
#[cfg(desktop)]
pub mod app_startup;
pub mod attachment_reader;
pub mod attachment_security;
pub mod attachment_sharing;
pub mod attachment_text;
pub mod auth;
pub mod availability;
pub mod backoff;
pub mod calendar;
pub mod clock;
pub mod contact_interchange;
pub mod correspondence;
pub mod credentials;
pub mod daily_plan;
pub mod db;
pub mod draft_pull;
pub mod draft_push;
pub mod endpoint_origin;
pub mod enrollment;
pub mod error;
pub mod error_text;
pub mod file_preview;
pub mod google_oauth_json;
pub mod html_escape;
pub mod http_client;
pub mod icalendar;
pub mod image_format;
pub mod image_proxy;
pub mod imap_diagnostics;
pub mod keychain;
pub mod limits;
pub mod mail_verification;
pub mod mail_work;
pub mod mcp_policy;
pub mod meeting_excerpt;
pub mod meeting_follow_through;
pub mod meeting_policy;
pub mod meeting_prep_sources;
pub mod models;
pub mod net_safety;
pub mod note_additions;
pub mod note_entities;
pub mod note_meetings;
pub mod note_publishing;
pub mod notes;
pub mod notes_export;
pub mod notes_import;
pub mod org_channels;
pub mod pdf_worker;
#[cfg(desktop)]
pub mod profiles;
pub mod proposed_times;
pub mod provider;
pub mod recording;
pub mod replicated_sync;
pub mod runtime_events;
pub mod s3_transport;
pub mod scheduled_send;
pub mod schema;
pub mod services;
pub mod signatures;
pub mod smime;
pub mod storage_maintenance;
pub mod sync;
pub mod sync_connectors;
pub mod sync_folder;
pub mod sync_policy;
pub mod sync_projection;
#[cfg(test)]
pub mod sync_sim;
pub mod system_contacts;
#[cfg(any(test, feature = "test-support"))]
pub mod test_util;
pub mod tls_provider;
pub mod transfer;
pub mod transport_limits;
pub mod transport_validation;
#[path = "unsubscribe.rs"]
pub mod unsubscribe_service;

pub use threestrands_dkim as dkim;
pub use threestrands_dns as dns;
pub use threestrands_mail_mime::{body_unsubscribe, html_plain_text, mime, sender_trust};
pub use threestrands_mail_text::{quoted_history, search_query};

pub use ai::evaluation as ai_evaluation;
#[cfg(desktop)]
pub use app_startup::startup_account_credentials;
pub use error::{AppError, AppResult};

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use auth::AuthConfig;
use db::Database;
use sync::SyncService;

/// Records a background operation's failure instead of silently discarding
/// it. Used where there is no caller to hand the error back to (spawned
/// loops, best-effort startup and maintenance steps), so failures still land
/// in the app log.
pub fn log_failure<T, E: std::fmt::Display>(operation: &str, result: Result<T, E>) -> Option<T> {
    match result {
        Ok(value) => Some(value),
        Err(error) => {
            log::warn!(target: "threestrands", "{operation} failed: {error}");
            None
        }
    }
}

/// A connected account: its own credentials and the task running its own
/// sync loop. Removing the account aborts `poll_task`. Shared with
/// `Correspondence`, which resolves a draft's own account through the same
/// registry rather than assuming one account sends everything.
pub struct ConnectedAccount {
    pub auth: auth::AccountAuth,
    pub sync: SyncService,
    pub poll_task: tokio::task::JoinHandle<()>,
}

/// Every connected account, keyed by account id. Held by `AppState` and
/// shared with `Correspondence` as the same `Arc`.
pub type AccountRegistry = Arc<tokio::sync::Mutex<HashMap<String, ConnectedAccount>>>;

/// Moves the pre-connect placeholder entry onto the real address once
/// `accept_identity` has learned it. `AccountAuth` and `SyncService` both read
/// their key through a shared cell, so the entry's contents already describe
/// the real account — only the map key is stale.
pub async fn rekey_placeholder_account(accounts: &AccountRegistry, identity: &str) {
    if identity == auth::LEGACY_KEY {
        return;
    }
    let mut accounts = accounts.lock().await;
    if let Some(connected) = accounts.remove(auth::LEGACY_KEY) {
        accounts.insert(identity.to_string(), connected);
    }
}

/// SQLite and the mutex guarding its connection are synchronous. Run database
/// work reached from async code on Tokio's blocking pool so contention or a
/// slow query cannot stall an async worker.
pub async fn run_database_task<T, E, F>(operation: F) -> AppResult<T>
where
    T: Send + 'static,
    E: Into<AppError> + Send + 'static,
    F: FnOnce() -> Result<T, E> + Send + 'static,
{
    let guards = mail_work::storage_guards().await;
    // Scoped correspondence work may record an already accepted provider
    // operation. Retain its guards until the queued write finishes.
    let abort_if_queued = guards.0.is_none() && guards.1.is_some();
    let job = tokio::task::spawn_blocking(move || {
        let _guards = guards;
        operation()
    });
    let _abort_if_queued = abort_if_queued.then(|| mail_work::AbortIfQueued(job.abort_handle()));
    job.await
        .map_err(|error| AppError::message(format!("Database task stopped unexpectedly: {error}")))?
        .map_err(Into::into)
}

pub fn database_result<T>(result: db::DbResult<T>) -> AppResult<T> {
    result.map_err(AppError::from)
}

/// Narrows an existing directory to `0700` on Unix.
pub fn restrict_dir_to_owner(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// App data directories use best-effort permissions with failure logging.
pub fn restrict_data_dir_to_owner(path: &Path) {
    log_failure(
        "restricting data directory permissions",
        restrict_dir_to_owner(path),
    );
}

/// Payload of the `mail-sync-activity` event.
#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MailSyncActivityEvent<'a> {
    pub account_id: &'a str,
    pub active: bool,
}

/// Stops the polling loop of every connected account that a synchronized
/// deletion from another device removed from the local catalog.
pub async fn reconcile_accounts(database: Arc<Database>, accounts: AccountRegistry) {
    let catalog = database
        .list_accounts()
        .unwrap_or_default()
        .into_iter()
        .map(|account| account.email)
        .collect::<HashSet<_>>();
    let removed = {
        let mut accounts = accounts.lock().await;
        let emails = accounts
            .keys()
            .filter(|email| *email != auth::LEGACY_KEY && !catalog.contains(*email))
            .cloned()
            .collect::<Vec<_>>();
        emails
            .into_iter()
            .filter_map(|email| accounts.remove(&email))
            .collect::<Vec<_>>()
    };
    // The deletion already purged local data, so also stop runs started
    // outside the polling loop before they write any more of it back.
    for account in removed {
        account.poll_task.abort();
        account.sync.retire().await;
    }
}

/// Whether `url` uses the `mailto:` scheme (case-insensitive).
pub fn is_mailto(url: &str) -> bool {
    url.get(..7)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("mailto:"))
}

/// Whether `path` has an `.ics` extension (case-insensitive).
pub fn is_calendar_file(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("ics"))
}

// Keep `AuthConfig` imported cleanly for callers/docs without warnings.
#[allow(dead_code)]
fn _check_auth_config(_: &AuthConfig) {}
