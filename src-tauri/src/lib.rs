#![cfg_attr(mobile, allow(dead_code, unused_imports))]

mod agents;
mod ai;
#[cfg(desktop)]
mod app_update;
mod attachment_reader;
mod attachment_security;
mod attachment_sharing;
mod attachment_text;
mod auth;
mod availability;
mod backoff;
mod calendar;
mod calendar_files;
#[cfg(desktop)]
mod cli_help;
mod clock;
#[cfg(desktop)]
mod commands;
mod contact_interchange;
mod correspondence;
mod credentials;
mod daily_plan;
mod db;
mod default_apps;
mod draft_pull;
mod draft_push;
mod endpoint_origin;
mod enrollment;
mod error;
mod error_text;
mod file_preview;
mod gmail_signatures;
mod google_oauth_json;
mod http_client;
mod image_format;
mod image_proxy;
mod imap_diagnostics;
mod keychain;
mod launch_args;
mod limits;
mod mail_links;
mod mail_work;
#[cfg(desktop)]
pub(crate) mod mcp;
mod meeting_excerpt;
mod meeting_follow_through;
mod meeting_policy;
#[cfg(target_os = "android")]
mod mobile;
mod models;
mod org_channels;
mod pdf_worker;
#[cfg(desktop)]
mod profiles;
#[cfg(desktop)]
mod profiles_cli;
mod proposed_times;
mod scheduled_send;
mod signatures;
mod system_contacts;
mod transport_limits;
mod transport_validation;
#[cfg(desktop)]
mod tray;
// Mail parsing and text handling live in their own crates; these keep `crate::mime::…` and the
// other module paths the app already uses.
use threestrands_mail_mime::{body_unsubscribe, html_plain_text, mime, sender_trust};
use threestrands_mail_text::{quoted_history, search_query};
mod net_safety;
mod note_additions;
mod note_entities;
mod note_meetings;
mod note_publishing;
mod notes;
mod notes_export;
mod notes_import;
mod provider;
mod recording;
mod replicated_sync;
mod s3_transport;
mod schema;
mod services;
mod sync;
mod sync_connectors;
mod sync_folder;
mod sync_policy;
mod sync_projection;
#[cfg(test)]
mod sync_sim;
mod system_fonts;
#[cfg(test)]
mod test_util;
mod transfer;
#[path = "unsubscribe.rs"]
mod unsubscribe_service;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use auth::{AccountAuth, AuthConfig};
use db::Database;
pub(crate) use error::{AppError, AppResult};
use models::{MailProviderKind, SyncStatus};
use sync::SyncService;
use tauri::{async_runtime::JoinHandle, Emitter, Manager, State};

use tokio_util::sync::CancellationToken;
use url::Url;

/// Records a background operation's failure instead of silently discarding
/// it. Used where there is no caller to hand the error back to (spawned
/// loops, best-effort startup and maintenance steps), so failures still land
/// in the app log.
fn log_failure<T, E: std::fmt::Display>(operation: &str, result: Result<T, E>) -> Option<T> {
    match result {
        Ok(value) => Some(value),
        Err(error) => {
            log::warn!(target: "threestrands", "{operation} failed: {error}");
            None
        }
    }
}

/// Keep remote pages out of ThreeStrands even if a platform webview activates an
/// email link before the iframe's DOM click handler can cancel it. This is a
/// final native boundary: app documents may navigate in the webview, ordinary
/// web/mail/telephone URLs are handed to the operating system, and other
/// navigation schemes are denied.
fn allow_in_app_navigation(url: &Url) -> bool {
    match url.scheme() {
        "about" | "tauri" => true,
        "http" | "https" => {
            let host = url.host_str();
            host == Some("tauri.localhost")
                || (cfg!(debug_assertions)
                    && host == Some("localhost")
                    && url.port_or_known_default() == Some(1420))
        }
        _ => false,
    }
}

fn external_navigation_guard<R: tauri::Runtime>() -> tauri::plugin::TauriPlugin<R> {
    tauri::plugin::Builder::new("external-navigation")
        .on_navigation(|webview, url| {
            if allow_in_app_navigation(url) {
                return true;
            }
            // Mail links start a draft here rather than bouncing through the
            // OS mail handler, which may be ThreeStrands itself.
            if url.scheme() == "mailto" {
                mail_links::deliver(webview.app_handle(), url.as_str());
            } else if matches!(url.scheme(), "http" | "https" | "tel") {
                log_failure("opening external link", open::that(url.as_str()));
            }
            false
        })
        .build()
}

#[cfg(test)]
mod navigation_tests {
    use super::allow_in_app_navigation;
    use url::Url;

    #[test]
    fn keeps_only_application_documents_in_the_webview() {
        assert!(allow_in_app_navigation(
            &Url::parse("tauri://localhost/").unwrap()
        ));
        assert!(allow_in_app_navigation(
            &Url::parse("http://tauri.localhost/thread/1").unwrap()
        ));
        assert!(allow_in_app_navigation(
            &Url::parse("about:srcdoc").unwrap()
        ));
    }

    #[test]
    fn rejects_remote_and_active_navigation_from_the_webview() {
        for value in [
            "https://calendar.example/event?action=respond",
            "http://example.com/",
            "mailto:person@example.com",
            "tel:+15551234567",
            "file:///etc/passwd",
            "javascript:alert(1)",
        ] {
            assert!(!allow_in_app_navigation(&Url::parse(value).unwrap()));
        }
    }
}

/// A connected account: its own credentials and the task running its own
/// sync loop. Removing the account aborts `poll_task`. Shared with
/// `Correspondence`, which resolves a draft's own account through the same
/// registry rather than assuming one account sends everything.
pub(crate) struct ConnectedAccount {
    pub(crate) auth: AccountAuth,
    pub(crate) sync: SyncService,
    poll_task: JoinHandle<()>,
}

/// Every connected account, keyed by account id. Held by `AppState` and
/// shared with `Correspondence` as the same `Arc`.
pub(crate) type AccountRegistry = Arc<tokio::sync::Mutex<HashMap<String, ConnectedAccount>>>;

/// Moves the pre-connect placeholder entry onto the real address once
/// `accept_identity` has learned it. `AccountAuth` and `SyncService` both read
/// their key through a shared cell, so the entry's contents already describe
/// the real account — only the map key is stale.
pub(crate) async fn rekey_placeholder_account(accounts: &AccountRegistry, identity: &str) {
    if identity == auth::LEGACY_KEY {
        return;
    }
    let mut accounts = accounts.lock().await;
    if let Some(connected) = accounts.remove(auth::LEGACY_KEY) {
        accounts.insert(identity.to_string(), connected);
    }
}

struct AppState {
    agent_runner: agents::Runner,
    database: Arc<Database>,
    /// The pluggable replicated-sync engine (see `replicated_sync.rs`).
    /// Inert unless the beta toggle or `THREESTRANDS_REPLICATED_SYNC` turns
    /// it on — see `Database::replicated_sync_active`.
    replicated_sync: replicated_sync::ReplicatedSync,
    /// Each identity service's shared OAuth app, used to authorize any
    /// account connected through it.
    auth_config: AuthConfig,
    /// Every connected account, keyed by account id — each with its own sync
    /// cursor and polling loop, independent of the others. Populated at
    /// startup from the `accounts` table and by `add_account`.
    ///
    /// Before the very first connect the map instead holds one entry under
    /// the placeholder key `auth::LEGACY_KEY`, which rekeys onto the real
    /// address once `refresh_identity` learns it. That placeholder is an
    /// account id like any other here, so no code path has to distinguish a
    /// "primary" account from the rest; where one genuinely is needed (the
    /// compose default and the legacy single-account commands) it is derived
    /// from the account catalog by `Database::primary_account_id`.
    accounts: AccountRegistry,
    correspondence: correspondence::Correspondence,
    /// Serializes interactive "sign in with Google" flows (connect/add/
    /// reconnect) so two never race two loopback listeners at once — without
    /// blocking unrelated work like outbox delivery, which used to share a
    /// lock with these. A new attempt cancels whichever one it replaces
    /// rather than queuing behind it, so a browser tab closed without
    /// finishing never silently blocks the next "Add account" click.
    authorize_slot: AuthorizeSlot,
    exiting: std::sync::atomic::AtomicBool,
    image_cache: image_proxy::ImageCache,
    attachment_reader: attachment_reader::ReaderCache,
    /// Scratch space for Quick Look previews in Files.
    file_previews: file_preview::PreviewRoot,
    /// Attachment text recently shared with Thread Chat.
    attachment_text: attachment_text::ExtractCache,
    /// `Some` only when the local database had to be recovered at startup
    /// (restored from a backup, or recreated fresh) — see `open_with_recovery`.
    recovery: Option<db::RecoveryOutcome>,
    /// A decrypted settings import awaiting the user's account choices.
    staged_import: transfer::StagedImport,
    /// A parsed Google Desktop OAuth JSON awaiting the user's display name.
    #[cfg(desktop)]
    staged_oauth_client: commands::oauth_clients::StagedGoogleOAuthClient,
    /// The folder last chosen for Export to Markdown Folder.
    notes_export_folder: notes_export::ChosenFolder,
    note_publishing_lock: tokio::sync::Mutex<()>,
    notes_import: notes_import::PendingImport,
    /// Meeting recording: the one active recording, recovery, retention,
    /// and the tray's source of truth.
    recording: Arc<recording::runtime::RecordingRuntime>,
    _recording_sleep_observer: recording::sleep::SleepObserver,
    #[cfg(desktop)]
    active_profile: profiles::ActiveProfile,
    #[cfg(desktop)]
    _profile_lock: profiles::ProfileLock,
}

/// SQLite and the mutex guarding its connection are synchronous. Run database
/// work reached from async code on Tokio's blocking pool so contention or a
/// slow query cannot stall an async worker.
async fn run_database_task<T, E, F>(operation: F) -> AppResult<T>
where
    T: Send + 'static,
    E: Into<AppError> + Send + 'static,
    F: FnOnce() -> Result<T, E> + Send + 'static,
{
    tokio::task::spawn_blocking(operation)
        .await
        .map_err(|error| AppError::message(format!("Database task stopped unexpectedly: {error}")))?
        .map_err(Into::into)
}

fn database_result<T>(result: db::DbResult<T>) -> AppResult<T> {
    result.map_err(AppError::from)
}

#[cfg(test)]
mod database_task_tests {
    use super::run_database_task;

    #[tokio::test(flavor = "current_thread")]
    async fn database_work_runs_off_the_async_worker() {
        let async_thread = std::thread::current().id();
        let database_thread = run_database_task(|| Ok::<_, String>(std::thread::current().id()))
            .await
            .unwrap();

        assert_ne!(database_thread, async_thread);
    }

    /// Tauri runs plain `#[tauri::command] fn` handlers on the main thread,
    /// which also services WebView input and painting. A command that waits
    /// on the shared database lock there freezes the window, so only
    /// commands that must stay on the main thread (native file dialogs) or do
    /// trivial in-memory work may be synchronous.
    #[test]
    fn only_allowlisted_commands_run_on_the_main_thread() {
        const MAIN_THREAD_COMMANDS: &[&str] = &[
            "export_settings",
            "preview_settings_import",
            "ai_api_key_configured",
            "set_ai_api_key",
            "recovery_status",
            "replicated_sync_check_recovery_phrase",
            "replicated_sync_preview_join_code",
        ];
        // Commands live in `lib.rs` and every module under `commands/`.
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = vec![src.join("lib.rs")];
        for entry in std::fs::read_dir(src.join("commands")).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|ext| ext == "rs") {
                files.push(path);
            }
        }
        let mut synchronous = Vec::new();
        for file in &files {
            let source = std::fs::read_to_string(file).unwrap();
            let lines: Vec<&str> = source.lines().collect();
            synchronous.extend(
                lines
                    .windows(2)
                    .filter(|pair| pair[0].trim() == "#[tauri::command]")
                    .filter_map(|pair| {
                        let item = pair[1].trim();
                        item.strip_prefix("pub(crate) ")
                            .unwrap_or(item)
                            .strip_prefix("fn ")
                    })
                    .filter_map(|rest| rest.split('(').next())
                    .map(str::to_string),
            );
        }

        // Every allowlisted command is synchronous, so a scan that misses
        // one has stopped seeing the command definitions at all.
        let missed: Vec<&&str> = MAIN_THREAD_COMMANDS
            .iter()
            .filter(|name| !synchronous.iter().any(|found| found == *name))
            .collect();
        assert!(
            missed.is_empty(),
            "the scan no longer finds these commands: {missed:?}"
        );

        let unexpected: Vec<&String> = synchronous
            .iter()
            .filter(|name| !MAIN_THREAD_COMMANDS.contains(&name.as_str()))
            .collect();
        assert!(
            unexpected.is_empty(),
            "make these commands async or #[tauri::command(async)]: {unexpected:?}"
        );
    }
}

#[cfg(test)]
mod account_startup_tests {
    use super::{catalogued_mail_provider, startup_account_credentials};
    use crate::{
        auth::{self, AuthConfig},
        db::Database,
        models::MailProviderKind,
    };

    #[test]
    fn the_builtin_default_profile_starts_with_the_legacy_gmail_placeholder() {
        let database = Database::open_memory();
        let credentials =
            startup_account_credentials(&database, &AuthConfig::google_for_test(), true);
        assert_eq!(credentials.len(), 1);
        assert_eq!(credentials[0].0, auth::LEGACY_KEY);
        assert_eq!(credentials[0].1.mail_provider(), MailProviderKind::Gmail);
    }

    #[test]
    fn a_new_named_profile_starts_no_mail_accounts_even_with_gmail_oauth_configured() {
        let database = Database::open_memory();
        assert!(
            startup_account_credentials(&database, &AuthConfig::google_for_test(), false)
                .is_empty()
        );
    }

    #[test]
    fn catalogued_accounts_start_through_their_recorded_provider() {
        let database = Database::open_memory();
        database
            .adopt_mail_account("work@example.com", MailProviderKind::Gmail)
            .unwrap();
        database
            .adopt_mail_account("home@example.com", MailProviderKind::Gmail)
            .unwrap();
        let credentials =
            startup_account_credentials(&database, &AuthConfig::google_for_test(), false);
        let started = credentials
            .iter()
            .map(|(key, auth)| (key.as_str(), auth.key(), auth.mail_provider()))
            .collect::<Vec<_>>();
        assert_eq!(
            started,
            [
                (
                    "work@example.com",
                    "work@example.com".to_string(),
                    MailProviderKind::Gmail
                ),
                (
                    "home@example.com",
                    "home@example.com".to_string(),
                    MailProviderKind::Gmail
                ),
            ]
        );
    }

    #[test]
    fn nothing_starts_without_a_configured_oauth_app() {
        let database = Database::open_memory();
        assert!(startup_account_credentials(&database, &AuthConfig::default(), true).is_empty());
        database
            .adopt_mail_account("work@example.com", MailProviderKind::Gmail)
            .unwrap();
        assert!(startup_account_credentials(&database, &AuthConfig::default(), true).is_empty());
    }

    // Phase 2 Slice 5a INTENTIONALLY changes the previous contract that IMAP
    // accounts are skipped at startup: they now have a real `MailProvider`, so
    // a catalogued IMAP account enters the runtime registry and syncs. (The
    // provider itself is built lazily at sync time from saved settings + the
    // keychain password; an account missing those reports needs-reauth there,
    // not here, so it still cannot block startup.) Unlike Gmail, an IMAP
    // account needs no configured Google OAuth app to start.
    #[test]
    fn an_imap_account_now_enters_the_startup_registry() {
        let database = Database::open_memory();
        database
            .adopt_mail_account("imap@example.com", MailProviderKind::Imap)
            .unwrap();

        for config in [AuthConfig::default(), AuthConfig::google_for_test()] {
            let credentials = startup_account_credentials(&database, &config, false);
            let keys = credentials
                .iter()
                .map(|(key, _)| key.as_str())
                .collect::<Vec<_>>();
            assert_eq!(keys, ["imap@example.com"], "IMAP accounts now start");
            assert_eq!(credentials[0].1.mail_provider(), MailProviderKind::Imap);
        }
        assert_eq!(database.list_accounts().unwrap().len(), 1);
        assert_eq!(
            catalogued_mail_provider(&database, "imap@example.com").unwrap(),
            MailProviderKind::Imap
        );
    }

    #[test]
    fn an_account_not_set_up_on_this_device_stays_out_of_the_startup_registry() {
        let database = Database::open_memory();
        database
            .adopt_mail_account("work@example.com", MailProviderKind::Gmail)
            .unwrap();
        database
            .adopt_mail_account("personal@example.com", MailProviderKind::Imap)
            .unwrap();
        database
            .disconnect_account_locally("personal@example.com")
            .unwrap();

        let credentials =
            startup_account_credentials(&database, &AuthConfig::google_for_test(), false);
        let keys = credentials
            .iter()
            .map(|(key, _)| key.as_str())
            .collect::<Vec<_>>();
        assert_eq!(keys, ["work@example.com"]);
        assert_eq!(
            database.list_accounts().unwrap().len(),
            2,
            "it stays in the catalog"
        );
        assert_eq!(database.primary_account_id(), "work@example.com");
    }

    // The companion to the above: an IMAP PRIMARY account no longer keeps
    // Gmail accounts out of the registry — but now, under the new contract,
    // the IMAP account starts alongside Gmail rather than being skipped.
    #[test]
    fn an_imap_primary_provider_starts_alongside_gmail() {
        let database = Database::open_memory();
        database
            .adopt_mail_account("imap@example.com", MailProviderKind::Imap)
            .unwrap();
        database
            .adopt_mail_account("work@example.com", MailProviderKind::Gmail)
            .unwrap();

        assert_eq!(database.primary_account_id(), "imap@example.com");
        let credentials =
            startup_account_credentials(&database, &AuthConfig::google_for_test(), false);
        let mut started: Vec<(&str, MailProviderKind)> = credentials
            .iter()
            .map(|(key, auth)| (key.as_str(), auth.mail_provider()))
            .collect();
        started.sort_by(|a, b| a.0.cmp(b.0));
        assert_eq!(
            started,
            [
                ("imap@example.com", MailProviderKind::Imap),
                ("work@example.com", MailProviderKind::Gmail),
            ],
            "both the IMAP primary and the Gmail account start"
        );
        assert_eq!(database.list_accounts().unwrap().len(), 2);
    }

    #[test]
    fn an_account_with_an_unsupported_provider_is_skipped_without_blocking_others() {
        let database = Database::open_memory();
        database
            .adopt_mail_account("work@example.com", MailProviderKind::Gmail)
            .unwrap();
        database
            .adopt_mail_account("future@example.com", MailProviderKind::Gmail)
            .unwrap();
        database
            .test_with_connection(|connection| {
                connection.execute(
                    "UPDATE accounts SET provider = 'from-a-newer-build' WHERE email = 'future@example.com'",
                    [],
                )?;
                Ok(())
            })
            .unwrap();
        let credentials =
            startup_account_credentials(&database, &AuthConfig::google_for_test(), false);
        let keys = credentials
            .iter()
            .map(|(key, _)| key.as_str())
            .collect::<Vec<_>>();
        assert_eq!(keys, ["work@example.com"]);
        assert!(catalogued_mail_provider(&database, "future@example.com")
            .unwrap_err()
            .contains("unsupported mail provider"));
    }

    #[test]
    fn an_uncatalogued_address_is_treated_as_gmail() {
        let database = Database::open_memory();
        assert_eq!(
            catalogued_mail_provider(&database, "gone@example.com").unwrap(),
            MailProviderKind::Gmail
        );
    }
}

#[cfg(test)]
mod background_failure_tests {
    use super::{force_full_resync, log_failure, run_storage_maintenance};
    use crate::db::Database;

    #[test]
    fn log_failure_passes_through_success_and_absorbs_errors() {
        assert_eq!(log_failure("test step", Ok::<_, String>(7)), Some(7));
        assert_eq!(
            log_failure("test step", Err::<u8, _>("boom".to_string())),
            None
        );
    }

    #[test]
    fn storage_maintenance_runs_every_step_cleanly_on_a_healthy_database() {
        let database = Database::open_memory();
        assert!(run_storage_maintenance(&database).is_empty());
    }

    #[test]
    fn full_resync_after_recovery_tolerates_a_database_without_cursors() {
        let database = Database::open_memory();
        force_full_resync(&database);
        assert!(database.list_accounts().is_ok());
    }

    #[test]
    fn full_resync_after_recovery_clears_every_accounts_cursor() {
        let database = Database::open_memory();
        for (email, cursor) in [
            ("work@example.com", "work-cursor"),
            ("personal@example.com", "personal-cursor"),
        ] {
            database.adopt_account(email).unwrap();
            database.finish_sync(email, cursor).unwrap();
            assert_eq!(database.cursor(email).unwrap().as_deref(), Some(cursor));
        }

        force_full_resync(&database);

        assert_eq!(database.list_accounts().unwrap().len(), 2);
        assert_eq!(database.cursor("work@example.com").unwrap(), None);
        assert_eq!(database.cursor("personal@example.com").unwrap(), None);
    }
}

#[derive(Clone, Default)]
struct AuthorizeSlot(Arc<tokio::sync::Mutex<Option<CancellationToken>>>);

impl AuthorizeSlot {
    /// Cancels any interactive sign-in flow currently in progress and claims
    /// the slot for a new one, returning the token this flow should race
    /// against.
    async fn claim(&self) -> CancellationToken {
        let mut slot = self.0.lock().await;
        if let Some(previous) = slot.take() {
            previous.cancel();
        }
        let token = CancellationToken::new();
        *slot = Some(token.clone());
        token
    }

    /// Releases the slot, but only if a newer attempt hasn't already claimed
    /// it (which would have canceled `token`) — otherwise this would clear a
    /// slot that isn't this flow's anymore.
    async fn release(&self, token: &CancellationToken) {
        let mut slot = self.0.lock().await;
        if !token.is_cancelled() {
            *slot = None;
        }
    }
}

/// Runs `auth.authorize()` behind the app-wide sign-in slot, canceling
/// whichever attempt it replaces and always releasing the slot afterward.
async fn authorize_interactively(
    state: &AppState,
    auth: &auth::OAuthCredential,
) -> Result<String, String> {
    let token = state.authorize_slot.claim().await;
    let result = auth.authorize(&token).await;
    state.authorize_slot.release(&token).await;
    result
}

#[cfg(test)]
mod authorize_slot_tests {
    use super::AuthorizeSlot;

    #[tokio::test]
    async fn claiming_the_slot_cancels_whatever_it_replaces() {
        let slot = AuthorizeSlot::default();
        let first = slot.claim().await;
        assert!(!first.is_cancelled());
        let second = slot.claim().await;
        assert!(
            first.is_cancelled(),
            "a new claim must cancel the stale one"
        );
        assert!(!second.is_cancelled());
    }

    #[tokio::test]
    async fn releasing_a_superseded_token_does_not_clobber_the_newer_claim() {
        let slot = AuthorizeSlot::default();
        let first = slot.claim().await;
        let second = slot.claim().await;
        // `first` was canceled by `second`'s claim, so its (belated) release
        // must be a no-op rather than clearing `second`'s slot out from
        // under it.
        slot.release(&first).await;
        assert!(!second.is_cancelled());
        slot.release(&second).await;
        // The slot is free again now that its rightful owner released it.
        let third = slot.claim().await;
        assert!(!third.is_cancelled());
    }

    #[tokio::test]
    async fn releasing_the_current_claim_frees_the_slot_for_reuse() {
        let slot = AuthorizeSlot::default();
        let first = slot.claim().await;
        slot.release(&first).await;
        let second = slot.claim().await;
        assert!(
            !second.is_cancelled(),
            "a fresh claim must not start canceled"
        );
    }
}

/// Narrows an existing directory to `0700` on Unix.
pub(crate) fn restrict_dir_to_owner(path: &std::path::Path) -> std::io::Result<()> {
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
fn restrict_data_dir_to_owner(path: &std::path::Path) {
    log_failure(
        "restricting data directory permissions",
        restrict_dir_to_owner(path),
    );
}

/// Resolves the `ConnectedAccount` entry for `account_id`, defaulting to the
/// primary account when the caller didn't name one.
async fn resolve_account<T>(
    state: &AppState,
    account_id: Option<&str>,
    pick: impl FnOnce(&ConnectedAccount) -> T,
) -> Result<T, String> {
    let account_id = match account_id {
        Some(account_id) => account_id.to_string(),
        None => state.database.primary_account_id(),
    };
    state
        .accounts
        .lock()
        .await
        .get(&account_id)
        .map(pick)
        .ok_or_else(|| format!("{account_id} is not connected. Reconnect it before continuing."))
}

/// Every connected account's sync engine, or just one account's when named.
/// An unknown `account_id` yields no services rather than an error: callers
/// here are best-effort refreshes, not user-visible operations.
async fn sync_services(state: &AppState, account_id: Option<&str>) -> Vec<SyncService> {
    let accounts = state.accounts.lock().await;
    match account_id {
        Some(account_id) => accounts
            .get(account_id)
            .map(|account| vec![account.sync.clone()])
            .unwrap_or_default(),
        None => accounts
            .values()
            .map(|account| account.sync.clone())
            .collect(),
    }
}

fn merge_sync_statuses(
    statuses: Vec<(String, SyncStatus)>,
    mut additional_errors: Vec<String>,
) -> SyncStatus {
    let single_account = statuses.len() == 1;
    let mut last_successful_sync = None;
    let mut cursor = None;
    let mut pending_mutations = 0;
    let mut failed_mutations = Vec::new();
    let mut quarantined_messages = Vec::new();
    let mut fetch_errors = Vec::new();

    for (email, status) in statuses {
        if status.last_successful_sync > last_successful_sync {
            last_successful_sync = status.last_successful_sync;
        }
        if single_account {
            cursor = status.cursor;
        }
        pending_mutations += status.pending_mutations;
        failed_mutations.extend(status.failed_mutations);
        quarantined_messages.extend(status.quarantined_messages);
        fetch_errors.extend(status.fetch_errors);
        if let Some(error) = status.error {
            additional_errors.push(format!("{email}: {error}"));
        }
    }

    let error = (!additional_errors.is_empty()).then(|| additional_errors.join("\n"));
    SyncStatus {
        state: if error.is_some() { "error" } else { "idle" },
        last_successful_sync,
        cursor,
        pending_mutations,
        failed_mutations,
        quarantined_messages,
        error,
        fetch_errors,
    }
}

#[cfg(test)]
mod mail_sync_activity_event_tests {
    use super::MailSyncActivityEvent;

    #[test]
    fn serializes_the_shape_the_frontend_listens_for() {
        assert_eq!(
            serde_json::to_value(MailSyncActivityEvent {
                account_id: "a@example.com",
                active: true
            })
            .unwrap(),
            serde_json::json!({ "accountId": "a@example.com", "active": true })
        );
    }
}

#[cfg(test)]
mod combined_sync_status_tests {
    use super::merge_sync_statuses;
    use crate::models::SyncStatus;

    fn status(
        last_successful_sync: Option<&str>,
        cursor: Option<&str>,
        pending_mutations: i64,
        error: Option<&str>,
    ) -> SyncStatus {
        SyncStatus {
            state: if error.is_some() { "error" } else { "idle" },
            last_successful_sync: last_successful_sync.map(str::to_string),
            cursor: cursor.map(str::to_string),
            pending_mutations,
            failed_mutations: vec![],
            quarantined_messages: vec![],
            error: error.map(str::to_string),
            fetch_errors: vec![],
        }
    }

    #[test]
    fn keeps_each_accounts_fetch_errors_when_merging() {
        let mut failing = status(None, None, 0, Some("timed out"));
        failing.fetch_errors = vec![crate::models::AccountSyncError {
            account_id: "second@example.com".into(),
            error: "timed out".into(),
        }];
        let merged = merge_sync_statuses(
            vec![
                (
                    "first@example.com".into(),
                    status(Some("2026-09-18T12:00:00Z"), None, 0, None),
                ),
                ("second@example.com".into(), failing),
            ],
            vec![],
        );
        assert_eq!(merged.fetch_errors.len(), 1);
        assert_eq!(merged.fetch_errors[0].account_id, "second@example.com");
    }

    #[test]
    fn combines_every_accounts_sync_state_and_labels_errors() {
        let merged = merge_sync_statuses(
            vec![
                (
                    "first@example.com".into(),
                    status(Some("2026-09-18T12:00:00Z"), Some("101"), 1, None),
                ),
                (
                    "second@example.com".into(),
                    status(
                        Some("2026-09-18T12:05:00Z"),
                        Some("202"),
                        2,
                        Some("token expired"),
                    ),
                ),
            ],
            vec![],
        );

        assert_eq!(merged.state, "error");
        assert_eq!(
            merged.last_successful_sync.as_deref(),
            Some("2026-09-18T12:05:00Z")
        );
        assert_eq!(merged.cursor, None, "a merged cursor would be misleading");
        assert_eq!(merged.pending_mutations, 3);
        assert_eq!(
            merged.error.as_deref(),
            Some("second@example.com: token expired")
        );
    }

    #[test]
    fn preserves_the_cursor_for_a_single_account() {
        let merged = merge_sync_statuses(
            vec![(
                "only@example.com".into(),
                status(Some("2026-09-18T12:00:00Z"), Some("101"), 0, None),
            )],
            vec![],
        );

        assert_eq!(merged.state, "idle");
        assert_eq!(merged.cursor.as_deref(), Some("101"));
    }
}

/// Diagnostics and refresh state represent every configured account. Once an
/// account catalog exists, never fall back to the pre-connect `default` row:
/// after an in-process settings import that row is not a real mailbox.
fn combined_sync_status(database: &Database) -> AppResult<SyncStatus> {
    let accounts = database.list_accounts()?;
    if accounts.is_empty() {
        return database_result(database.sync_status(auth::LEGACY_KEY));
    }
    // Accounts not set up on this device have nothing to sync here.
    let accounts = accounts
        .into_iter()
        .filter(|account| account.on_this_device);
    let mut statuses = Vec::new();
    let mut errors = Vec::new();
    for account in accounts {
        match database.sync_status(&account.email) {
            Ok(status) => statuses.push((account.email, status)),
            Err(error) if account.status == "connected" => {
                errors.push(format!("{}: {error}", account.email));
            }
            Err(_) => {}
        }
    }
    Ok(merge_sync_statuses(statuses, errors))
}

/// Builds a `SyncService` for `auth`, runs an immediate sync if it's already
/// connected, and spawns its polling loop. Every account is brought up this
/// way, including the pre-connect placeholder.
fn spawn_synced_account(
    database: Arc<Database>,
    auth: AccountAuth,
    sync_immediately: bool,
    app: tauri::AppHandle,
) -> ConnectedAccount {
    spawn_synced_account_after(database, auth, sync_immediately, Duration::ZERO, app)
}

/// Like [`spawn_synced_account`], but the account's credential warm-up, first
/// sync, and polling begin only after `start_delay`. Startup uses this to
/// stagger accounts behind the primary one.
fn spawn_synced_account_after(
    database: Arc<Database>,
    auth: AccountAuth,
    sync_immediately: bool,
    start_delay: Duration,
    app: tauri::AppHandle,
) -> ConnectedAccount {
    let activity = app.state::<sync::SyncActivity>().inner().clone();
    let events = app.clone();
    let label_events = app.clone();
    let service = SyncService::new(database, auth.clone())
        .with_activity(activity)
        .with_sync_listener(move |change| {
            use tauri::Emitter;
            let _ = events.emit("unread-counts-changed", change);
        })
        .with_labels_listener(move |account_id| {
            use tauri::Emitter;
            let _ = label_events.emit("labels-changed", account_id);
        });
    service.set_foreground(
        app.get_webview_window("main")
            .is_some_and(|window| window.is_focused().unwrap_or(false)),
    );
    let polling_service = service.clone();
    let poll_task = tauri::async_runtime::spawn(async move {
        polling_service.wait_for_staggered_start(start_delay).await;
        // Warm the IMAP credential cache off the async workers before any
        // sync work reads it.
        polling_service.prime_auth().await;
        polling_service.polling_loop(sync_immediately).await;
    });
    ConnectedAccount {
        auth,
        sync: service,
        poll_task,
    }
}

/// Payload of the `mail-sync-activity` event.
#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct MailSyncActivityEvent<'a> {
    account_id: &'a str,
    active: bool,
}

/// Resolves the primary account's sync engine for the background refresh
/// helpers below, which are best-effort and stay silent when there is nothing
/// connected to refresh.
async fn primary_service(handle: &tauri::AppHandle) -> Option<SyncService> {
    let state = handle.try_state::<AppState>()?;
    let database = state.database.clone();
    let primary = run_database_task(move || Ok::<_, String>(database.primary_account_id()))
        .await
        .ok()?;
    let service = resolve_account(&state, Some(&primary), |account| account.sync.clone())
        .await
        .ok()?;
    service.is_connected().await.then_some(service)
}

/// Lets an in-flight mutate_thread IPC land in SQLite before flushing.
const PENDING_FLUSH_SETTLE_DELAY: std::time::Duration = std::time::Duration::from_millis(150);

fn spawn_pending_flush(handle: &tauri::AppHandle) {
    let handle = handle.clone();
    tauri::async_runtime::spawn(async move {
        let Some(service) = primary_service(&handle).await else {
            return;
        };
        tokio::time::sleep(PENDING_FLUSH_SETTLE_DELAY).await;
        log_failure("flushing pending mutations", service.flush_pending().await);
    });
}

fn update_mail_foreground(handle: &tauri::AppHandle) {
    let foreground = handle
        .get_webview_window("main")
        .is_some_and(|window| window.is_focused().unwrap_or(false));
    let handle = handle.clone();
    tauri::async_runtime::spawn(async move {
        if let Some(state) = handle.try_state::<AppState>() {
            for service in sync_services(&state, None).await {
                service.set_foreground(foreground);
            }
        }
    });
}

/// Catches up replicated settings when the window comes to the front. Mail
/// catches up through the window's own refresh (`sync_account` with
/// `catch_up`), once per account, so it isn't also synced from here.
fn spawn_foreground_sync(handle: &tauri::AppHandle) {
    let handle = handle.clone();
    tauri::async_runtime::spawn(async move {
        if let Some(state) = handle.try_state::<AppState>() {
            let engine = state.replicated_sync.clone();
            log_failure("foreground replicated sync", engine.sync_once().await);
            reconcile_account_registry(&handle);
        }
    });
}

/// Stops the polling loop of every connected account that a synchronized
/// deletion from another device removed from the local catalog.
fn reconcile_account_registry(handle: &tauri::AppHandle) {
    let handle = handle.clone();
    tauri::async_runtime::spawn(async move {
        let Some(state) = handle.try_state::<AppState>() else {
            return;
        };
        let catalog = state
            .database
            .list_accounts()
            .unwrap_or_default()
            .into_iter()
            .map(|account| account.email)
            .collect::<HashSet<_>>();
        let removed = {
            let mut accounts = state.accounts.lock().await;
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
    });
}

fn kick_replicated_sync(state: &State<'_, AppState>) {
    services::kick_if_active(&state.database, Some(&state.replicated_sync));
}

fn record_synced_value<T: serde::Serialize>(
    state: &State<'_, AppState>,
    entity_type: threestrands_sync_protocol::EntityType,
    entity_id: &str,
    value: &T,
    fields: Option<std::collections::BTreeSet<String>>,
) -> AppResult<()> {
    state.database.record_local_entity_write(
        entity_type,
        entity_id,
        serde_json::to_value(value).map_err(AppError::message)?,
        fields,
    )?;
    kick_replicated_sync(state);
    Ok(())
}

#[cfg(desktop)]
/// Becomes the PDF worker and exits when the process was started as one.
/// `main` calls this before anything else.
pub fn run_pdf_worker_if_requested() {
    pdf_worker::run_worker_if_requested();
}

#[cfg(desktop)]
/// Becomes the transcription worker and exits when the process was started
/// as one. `main` calls this before anything else.
pub fn run_transcription_worker_if_requested() {
    recording::transcribe::worker::run_worker_if_requested();
}

/// Prints the command-line help or version and exits when the process was
/// started with `--help`/`-h` or `--version`/`-V`. `main` calls this before
/// Tauri. A no-op without the desktop build, which has no command line.
pub fn print_cli_help_if_requested() {
    #[cfg(desktop)]
    cli_help::print_and_exit_if_requested();
}

/// Prints the profile listing and exits when the process was started as
/// `threestrands profiles [--json]`. `main` calls this after the help
/// check and before the MCP helper, so `threestrands profiles --help`
/// prints help. A no-op without the desktop build, which has no command line.
pub fn print_profiles_if_requested() {
    #[cfg(desktop)]
    profiles_cli::print_and_exit_if_requested();
}

/// Becomes the MCP helper and exits when the process was started as
/// `threestrands mcp [--launch]`. `main` calls this before Tauri, like
/// the PDF worker; the helper starts no Tauri, plugins, or database.
/// A no-op without the desktop build, where MCP does not run.
pub fn run_mcp_bridge_if_requested() {
    #[cfg(desktop)]
    mcp::bridge::run_bridge_if_requested();
}

#[cfg(desktop)]
pub fn run() {
    let args: Vec<String> = std::env::args_os()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    let base_data_dir = profiles::default_base_data_dir();
    let active_profile = match profiles::resolve_startup_profile(&base_data_dir, &args) {
        Ok(profile) => profile,
        Err(error) => {
            eprintln!("ThreeStrands profile error: {error}");
            std::process::exit(2);
        }
    };
    if let Err(error) = keychain::initialize_scope(active_profile.keychain_scope.clone()) {
        eprintln!("ThreeStrands keychain scope error: {error}");
        std::process::exit(2);
    }

    #[allow(unused_mut)]
    let mut builder = tauri::Builder::default();
    // Registered first (for the default profile) so a second launch forwards
    // its link or file and exits before any other plugin or the database starts.
    // Non-default profiles skip single-instance so they can run side-by-side.
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    if active_profile.is_default_storage {
        builder = builder.plugin(tauri_plugin_single_instance::init(|handle, args, cwd| {
            launch_args::deliver(handle, &args, std::path::Path::new(&cwd));
            focus_main_window(handle);
        }));
    }
    builder
        .manage(active_profile.clone())
        .plugin(
            tauri_plugin_log::Builder::new()
                .level(log::LevelFilter::Info)
                // Keep the full lead-up to a sync timeout through log rotation.
                .max_file_size(512 * 1024)
                .rotation_strategy(tauri_plugin_log::RotationStrategy::KeepSome(3))
                .targets([
                    tauri_plugin_log::Target::new(tauri_plugin_log::TargetKind::LogDir {
                        file_name: active_profile.log_file_name(),
                    }),
                    tauri_plugin_log::Target::new(tauri_plugin_log::TargetKind::Stdout),
                ])
                .build(),
        )
        .plugin(external_navigation_guard())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(app_update::PendingUpdate::default())
        .manage(mail_links::MailLinkInbox::default())
        .manage(calendar_files::CalendarFileInbox::default())
        .plugin(
            tauri_plugin_window_state::Builder::default()
                .with_filename(active_profile.window_state_filename())
                .with_state_flags(
                    tauri_plugin_window_state::StateFlags::SIZE
                        | tauri_plugin_window_state::StateFlags::MAXIMIZED,
                )
                .build(),
        )
        .setup(setup_app)
        .invoke_handler(invoke_handler())
        .build(tauri::generate_context!())
        .expect("error while building ThreeStrands")
        .run(handle_run_event);
}

/// Opens (or recovers) the local database, starts every background loop, and
/// registers `AppState` before the first command can run.
#[cfg(desktop)]
fn setup_app(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    // The link or file that launched this copy; the webview drains both
    // queues once it loads.
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    launch_args::deliver(
        app.handle(),
        &std::env::args_os()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect::<Vec<_>>(),
        &std::env::current_dir().unwrap_or_default(),
    );
    let active_profile = app.state::<profiles::ActiveProfile>().inner().clone();
    let profile_lock = profiles::ProfileLock::acquire(&active_profile.data_dir)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::WouldBlock, error))?;
    let data_dir = active_profile.data_dir.clone();
    std::fs::create_dir_all(&data_dir)?;
    restrict_data_dir_to_owner(&data_dir);
    ai::diagnostics::initialize(data_dir.join("ai-diagnostics.json"));
    if let Err(error) = ai::requests::RUNTIME.initialize(data_dir.join("ai-requests.json")) {
        log::error!(target: "ai_provider", "{error}");
    }
    let (opened_database, recovery) = db::open_with_recovery(&data_dir.join("threestrands.sqlite"));
    let database = Arc::new(opened_database);
    let usage_database = database.clone();
    ai::set_usage_recorder(Arc::new(move |event| {
        let day = chrono::Local::now().format("%Y-%m-%d").to_string();
        if let Err(error) = usage_database.record_ai_usage(
            &day,
            event.provider.id(),
            &event.model,
            event.input_tokens,
            event.output_tokens,
            event.cost_usd,
        ) {
            log::warn!(target: "ai_provider", "could not record AI usage: {error}");
        }
        let to_i64 = |value: u64| i64::try_from(value).unwrap_or(i64::MAX);
        let purpose = event
            .purpose
            .clone()
            .unwrap_or_else(|| ai::RequestPurpose::new("other"));
        let entry = models::AiActivity {
            at: chrono::Utc::now().to_rfc3339(),
            feature: purpose.feature.to_string(),
            provider: event.provider.id().to_string(),
            model: event.model.clone(),
            subject: purpose.subject,
            message_count: purpose
                .message_count
                .map(|count| i64::try_from(count).unwrap_or(i64::MAX)),
            input_tokens: to_i64(event.input_tokens),
            output_tokens: to_i64(event.output_tokens),
        };
        if let Err(error) = usage_database.record_ai_activity(&entry) {
            log::warn!(target: "ai_provider", "could not record AI activity: {error}");
        }
    }));
    let recovery = match recovery {
        db::RecoveryOutcome::Clean => None,
        other => Some(other),
    };
    if recovery.is_some() {
        force_full_resync(&database);
    }
    let auth_config = AuthConfig::load(&database);
    // Managed before any account's sync service is built, since each one
    // reports to it.
    let activity_handle = app.handle().clone();
    app.manage(sync::SyncActivity::with_listener(
        move |account_id, active| {
            use tauri::Emitter;
            let _ = activity_handle.emit(
                "mail-sync-activity",
                MailSyncActivityEvent { account_id, active },
            );
        },
    ));
    spawn_badge_loop(database.clone(), app.handle().clone());
    system_contacts::spawn(database.clone(), app.handle().clone());
    spawn_snooze_loop(database.clone(), app.handle().clone());
    spawn_storage_maintenance(
        database.clone(),
        app.state::<sync::SyncActivity>().inner().clone(),
    );
    let root = data_dir.join("attachments");
    std::fs::create_dir_all(&root)?;
    restrict_data_dir_to_owner(&root);
    let attachment_reader = attachment_reader::ReaderCache::new(root.join("reader"))?;
    let file_previews = file_preview::PreviewRoot::new(root.join("previews"))?;
    // Built before `manage` so the registry is never observed empty by a
    // command racing startup.
    let registry = startup_account_registry(
        &database,
        &auth_config,
        active_profile.is_default_storage,
        app.handle(),
    );
    let accounts: AccountRegistry = Arc::new(tokio::sync::Mutex::new(registry));
    let correspondence = correspondence::Correspondence {
        sending_identity: Arc::new(scheduled_send::keychain_identity),
        database: database.clone(),
        accounts: accounts.clone(),
        root,
        gate: Arc::new(tokio::sync::RwLock::new(())),
        edits: Arc::new(tokio::sync::Mutex::new(())),
        scheduling: Arc::new(tokio::sync::Mutex::new(())),
        draft_pushes: Arc::new(tokio::sync::Mutex::new(())),
        draft_events: {
            let handle = app.handle().clone();
            Arc::new(move |event: draft_push::DraftEvent| {
                use tauri::Emitter;
                let _ = match event {
                    draft_push::DraftEvent::Status(status) => {
                        handle.emit("draft-server-status", status)
                    }
                    draft_push::DraftEvent::ListChanged => handle.emit("drafts-changed", ()),
                };
            })
        },
        draft_pull_requested: Arc::default(),
    };
    // Outgoing attachment files outlive their drafts when an account is
    // removed by another device, or the app quits mid-cleanup. Nothing is
    // attaching files yet, so clearing unreferenced ones here is safe.
    if let Err(error) = correspondence.cleanup() {
        log::warn!(target: "correspondence", "could not remove unused attachment files: {error}");
    }
    tauri::async_runtime::spawn(correspondence.clone().run_draft_pushes());
    let worker = correspondence.clone();
    tauri::async_runtime::spawn(async move {
        if worker.is_connected().await {
            log_failure(
                "refreshing account identity",
                worker.refresh_identity_if_unknown().await,
            );
        }
        worker.run().await;
    });
    let replicated_sync = replicated_sync::ReplicatedSync::new(database.clone());
    replicated_sync
        .clone()
        .spawn(app.handle().clone(), reconcile_account_registry);
    let agent_runner = agents::Runner::new(database.clone());
    agent_runner.start();
    let recording = start_recording_runtime(
        &active_profile.base_data_dir,
        &data_dir,
        &database,
        app.handle(),
    )?;
    org_channels::spawn_org_channel_loop(
        database.clone(),
        auth_config.clone(),
        app.handle().clone(),
    );
    let _recording_sleep_observer = recording::sleep::install(recording.clone());
    let tray_auth = auth_config.clone();
    let tray_database = database.clone();
    let tray_recording = recording.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        loop {
            let settings = tray_recording.settings();
            if settings.show_upcoming_meetings_in_tray || settings.record_meetings {
                commands::calendar::refresh_tray_schedule_cache(
                    &tray_auth,
                    &tray_database,
                    &tray_recording,
                )
                .await;
            }
            tokio::time::sleep(recording::policy::TRAY_CALENDAR_REFRESH_INTERVAL).await;
        }
    });
    // MCP host: the listener runs only while Connected Assistants is on.
    // A start failure logs without blocking startup; the settings toggle
    // starts and stops the slot later, dropping live sessions on stop.
    #[cfg(desktop)]
    {
        let mcp_settings = match database.mcp_settings() {
            Ok(settings) => settings,
            Err(error) => {
                log::warn!(target: "mcp", "could not read mcp settings: {error}");
                crate::db::mcp::McpSettings::default()
            }
        };
        let slot = std::sync::Arc::new(crate::mcp::host::McpHostSlot::new(
            data_dir.clone(),
            mcp_settings.clone(),
        ));
        if mcp_settings.enabled {
            let base = crate::mcp::host::BaseContext {
                database: database.clone(),
                correspondence: correspondence.clone(),
                auth_config: auth_config.clone(),
                recording: Some(recording.clone()),
                app_handle: Some(app.handle().clone()),
                replicated_sync: Some(replicated_sync.clone()),
                settings: std::sync::Arc::new(std::sync::RwLock::new(mcp_settings.clone())),
                // The slot adopts its shared registry over this placeholder.
                approvals: std::sync::Arc::new(crate::mcp::approval::ApprovalRegistry::new()),
            };
            // `setup_app` is synchronous; the start itself is quick
            // (one bind), so hand it to the runtime and keep setup moving.
            let slot_for_start = slot.clone();
            tauri::async_runtime::spawn(async move {
                if let Err(error) = slot_for_start.set_enabled(true, base).await {
                    log::warn!(target: "mcp", "could not start MCP listener: {error}");
                }
            });
        }
        app.manage(slot);
    }
    let storage_snapshot =
        log_failure("loading client storage", database.load_client_storage()).unwrap_or_default();
    let storage_bootstrap = commands::client_storage::bootstrap_script(
        &storage_snapshot,
        active_profile.is_default_storage,
    )?;
    let window_title = active_profile.window_title();
    app.manage(AppState {
        agent_runner,
        database,
        replicated_sync,
        auth_config,
        accounts,
        correspondence,
        authorize_slot: AuthorizeSlot::default(),
        exiting: std::sync::atomic::AtomicBool::new(false),
        image_cache: image_proxy::ImageCache::new().map_err(std::io::Error::other)?,
        attachment_reader,
        file_previews,
        attachment_text: attachment_text::ExtractCache::default(),
        recovery,
        staged_import: transfer::StagedImport::default(),
        staged_oauth_client: commands::oauth_clients::StagedGoogleOAuthClient::default(),
        notes_export_folder: notes_export::ChosenFolder::default(),
        note_publishing_lock: tokio::sync::Mutex::new(()),
        notes_import: notes_import::PendingImport::default(),
        recording,
        _recording_sleep_observer,
        active_profile,
        _profile_lock: profile_lock,
    });
    // Create the main window after AppState and all subsystems are managed so
    // early webview IPC calls never race startup, with preferences hydrated
    // synchronously before first paint.
    tauri::WebviewWindowBuilder::new(app, "main", tauri::WebviewUrl::App("index.html".into()))
        .title(&window_title)
        .disable_drag_drop_handler()
        .inner_size(1280.0, 800.0)
        .min_inner_size(900.0, 600.0)
        .initialization_script(&storage_bootstrap)
        .build()?;
    // Expired share-link copies delete on launch and then hourly.
    attachment_sharing::spawn_shared_link_cleanup(app.handle().clone());
    Ok(())
}

/// Builds the meeting recording runtime, recovers recordings a crash
/// interrupted (before anything can start a new one), and starts the
/// once-a-second tick that drives capture health, limits, the tray's
/// elapsed time, and the daily retention sweep. The first tick also sweeps
/// and shows the tray icon when Record Meetings is on. A second thread runs
/// transcription jobs, one at a time.
#[cfg(desktop)]
fn start_recording_runtime(
    base_data_dir: &std::path::Path,
    data_dir: &std::path::Path,
    database: &Arc<Database>,
    handle: &tauri::AppHandle,
) -> std::io::Result<Arc<recording::runtime::RecordingRuntime>> {
    use recording::transcribe::{memory, models, power, worker};
    let audio_root = data_dir.join("recordings");
    recording::files::ensure_private_dir(&audio_root)?;
    let models_dir = base_data_dir.join("recording-models");
    recording::files::ensure_private_dir(&models_dir)?;
    let transcription = recording::runtime::TranscriptionParts {
        transcriber: Arc::new(worker::WorkerTranscriber {
            command: worker::WorkerCommand::current_exe()?,
            limits: worker::WorkerLimits::default(),
        }),
        cloud: Arc::new(recording::transcribe::cloud::HttpCloudTranscriber::new()),
        power: Arc::new(power::SystemPower),
        memory: Arc::new(memory::SystemMemory),
        models: Arc::new(models::ModelStore::new(
            models_dir.clone(),
            models::Pins::pinned(),
            Arc::new(recording::VolumeProbe(models_dir)),
            models::UrlPolicy::hugging_face(),
        )),
    };
    let runtime = Arc::new(recording::runtime::RecordingRuntime::new(
        database.clone(),
        recording::capture::platform_backend(),
        Arc::new(clock::SystemClock),
        Arc::new(recording::VolumeProbe(audio_root.clone())),
        audio_root,
        Arc::new(tray::AppNotifier::new(handle.clone())),
        transcription,
    ));
    let recovered = runtime.recover();
    if recovered > 0 {
        log::info!(target: "recording", "marked {recovered} interrupted recording(s)");
    }
    let ticking = runtime.clone();
    std::thread::Builder::new()
        .name("recording-tick".into())
        .spawn(move || loop {
            ticking.tick();
            std::thread::sleep(std::time::Duration::from_secs(1));
        })?;
    let transcribing = runtime.clone();
    std::thread::Builder::new()
        .name("recording-transcription".into())
        .spawn(move || loop {
            while transcribing.transcription_step() {}
            transcribing
                .wait_for_transcription_work(recording::policy::TRANSCRIPTION_POLL_INTERVAL);
        })?;
    Ok(runtime)
}

/// A restored-from-backup database's cursors reflect whatever history state
/// that snapshot was taken at, which may since have diverged from Gmail; a
/// fresh database has no cursor at all. Either way, force each known
/// account's next sync to be a full reconciliation rather than trusting a
/// possibly-stale incremental cursor.
fn force_full_resync(database: &Database) {
    let Some(accounts) = log_failure("listing accounts after recovery", database.list_accounts())
    else {
        return;
    };
    for account in &accounts {
        log_failure(
            "clearing sync cursor after recovery",
            database.clear_cursor(&account.email),
        );
    }
}

/// Keeps the dock/taskbar badge in step with the Inbox unread count.
#[cfg(desktop)]
fn spawn_badge_loop(database: Arc<Database>, handle: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            let badge_database = database.clone();
            if let Ok(count) = run_database_task(move || badge_database.count_unread_inbox()).await
            {
                if let Some(window) = handle.get_webview_window("main") {
                    let _ = window.set_badge_count((count > 0).then_some(count));
                }
            }
            tokio::time::sleep(sync::MIN_POLL_INTERVAL).await;
        }
    });
}

/// Runs without a mounted frontend and catches up automatically after sleep.
fn spawn_snooze_loop(database: Arc<Database>, handle: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            if let Some(state) = handle.try_state::<AppState>() {
                for service in sync_services(&state, None).await {
                    let account = service.account_id();
                    let refresh_database = database.clone();
                    let refresh_account = account.clone();
                    let refresh = run_database_task(move || {
                        refresh_database.snooze_refresh_ids(&refresh_account, chrono::Utc::now())
                    })
                    .await;
                    match refresh {
                        Ok(ids) if !ids.is_empty() => {
                            log_failure("conversation snooze", service.sync().await);
                            let _ = handle.emit(
                                "unread-counts-changed",
                                sync::MailChanged::waking_snooze(&account),
                            );
                        }
                        Err(error) => log::warn!("snooze refresh: {error}"),
                        _ => {}
                    }
                }
            }
            tokio::time::sleep(sync::MIN_POLL_INTERVAL).await;
        }
    });
}

const FIRST_STORAGE_MAINTENANCE_DELAY: std::time::Duration = std::time::Duration::from_secs(3 * 60);
const STORAGE_MAINTENANCE_INTERVAL: std::time::Duration =
    std::time::Duration::from_secs(6 * 60 * 60);
/// Pause between storage backfill batches so they don't starve the database
/// mutex that normal sync and read operations also need.
const BACKFILL_BATCH_PAUSE: std::time::Duration = std::time::Duration::from_millis(200);
/// How long after launch the storage conversions wait before their first
/// batch: longer than the account startup stagger of a typical account list.
const STORAGE_BACKFILL_START_DELAY: std::time::Duration = std::time::Duration::from_secs(10);

/// One-time, potentially slow (full file rewrite) conversion to incremental
/// auto-vacuum, then a recurring prune of mail past the user's retention
/// window with cheap incremental reclamation after. All off the blocking
/// pool so a large existing mailbox doesn't stall startup or the UI thread.
fn spawn_storage_maintenance(database: Arc<Database>, activity: sync::SyncActivity) {
    tauri::async_runtime::spawn(async move {
        // The inbox loads and every account runs its first sync in the launch
        // window; one-time conversions are never urgent, so they wait it out
        // and then pause for anything the user is doing.
        tokio::time::sleep(STORAGE_BACKFILL_START_DELAY).await;
        let upgrade_db = database.clone();
        let needs_upgrade = tokio::task::spawn_blocking(move || upgrade_db.needs_vacuum_upgrade())
            .await
            .ok()
            .and_then(|result| log_failure("checking auto-vacuum mode", result))
            .unwrap_or(false);
        if needs_upgrade {
            let upgrade_db = database.clone();
            if let Ok(result) =
                tokio::task::spawn_blocking(move || upgrade_db.vacuum_to_incremental()).await
            {
                log_failure("converting to incremental auto-vacuum", result);
            }
        }
        loop {
            activity.wait_for_user_idle().await;
            let backfill_db = database.clone();
            let indexed =
                tokio::task::spawn_blocking(move || backfill_db.backfill_co_recipients(200))
                    .await
                    .ok()
                    .and_then(|result| log_failure("indexing co-recipients", result))
                    .unwrap_or(0);
            if indexed == 0 {
                break;
            }
            tokio::time::sleep(BACKFILL_BATCH_PAUSE).await;
        }
        // One-time backfill: compress any message bodies left over from
        // before body compression shipped, a batch at a time with a short
        // pause between batches so this doesn't starve the database mutex
        // normal sync/read operations also need. Becomes a no-op once
        // everything has been converted.
        loop {
            activity.wait_for_user_idle().await;
            let backfill_db = database.clone();
            let converted =
                tokio::task::spawn_blocking(move || backfill_db.compress_next_body_batch(500))
                    .await
                    .ok()
                    .and_then(|result| log_failure("compressing message bodies", result))
                    .unwrap_or(0);
            if converted == 0 {
                break;
            }
            tokio::time::sleep(BACKFILL_BATCH_PAUSE).await;
        }
        // Same for raw provider payloads cached before they were compressed.
        loop {
            activity.wait_for_user_idle().await;
            let backfill_db = database.clone();
            let converted =
                tokio::task::spawn_blocking(move || backfill_db.compress_next_metadata_batch(100))
                    .await
                    .ok()
                    .and_then(|result| log_failure("compressing message metadata", result))
                    .unwrap_or(0);
            if converted == 0 {
                break;
            }
            tokio::time::sleep(BACKFILL_BATCH_PAUSE).await;
        }
        // Same for queued search rows and inbox previews, repairing extracted
        // HTML text and removing quoted history the thread already contains.
        loop {
            activity.wait_for_user_idle().await;
            let backfill_db = database.clone();
            let reindexed =
                tokio::task::spawn_blocking(move || backfill_db.reindex_next_search_batch(200))
                    .await
                    .ok()
                    .and_then(|result| log_failure("reindexing search rows", result))
                    .unwrap_or(0);
            if reindexed == 0 {
                break;
            }
            tokio::time::sleep(BACKFILL_BATCH_PAUSE).await;
        }
        // Stay clear of the launch window, when the inbox loads and every
        // account runs its first sync; maintenance is never urgent.
        tokio::time::sleep(FIRST_STORAGE_MAINTENANCE_DELAY).await;
        loop {
            let prune_db = database.clone();
            let _ = tokio::task::spawn_blocking(move || run_storage_maintenance(&prune_db)).await;
            tokio::time::sleep(STORAGE_MAINTENANCE_INTERVAL).await;
        }
    });
}

/// One pass of the periodic maintenance loop. Every step runs even if an
/// earlier one fails; each failure is logged and its step name returned.
fn run_storage_maintenance(database: &Database) -> Vec<&'static str> {
    let mut failed = Vec::new();
    let mut step = |name: &'static str, result: db::DbResult<()>| {
        if log_failure(name, result).is_none() {
            failed.push(name);
        }
    };
    step(
        "pruning expired threads",
        database.prune_expired_threads().map(|_| ()),
    );
    step(
        "pruning orphaned message metadata",
        database.prune_orphaned_message_metadata().map(|_| ()),
    );
    step(
        "pruning idle blocked senders",
        database.prune_idle_blocked_senders().map(|_| ()),
    );
    step("reclaiming free pages", database.reclaim_space());
    // Bound WAL growth, then snapshot: checkpointing first means the backup
    // reflects the latest writes without carrying an ever-growing WAL of its
    // own.
    step("checkpointing the WAL", database.checkpoint_wal());
    step(
        "creating the periodic backup",
        database.create_periodic_backup(),
    );
    failed
}

/// Brings up the profile's catalogued accounts and the built-in default
/// profile's legacy Gmail placeholder when its catalog is empty.
fn startup_account_registry(
    database: &Arc<Database>,
    auth_config: &AuthConfig,
    allow_legacy_gmail: bool,
    handle: &tauri::AppHandle,
) -> HashMap<String, ConnectedAccount> {
    let mut registry = HashMap::new();
    let primary = database.primary_account_id();
    let schedule = stagger_startup(
        startup_account_credentials(database, auth_config, allow_legacy_gmail),
        &primary,
        STARTUP_ACCOUNT_STAGGER,
    );
    for (key, auth, start_delay) in schedule {
        registry.insert(
            key,
            spawn_synced_account_after(database.clone(), auth, true, start_delay, handle.clone()),
        );
    }
    registry
}

/// Gap between one account's startup sync and the next, so a launch with
/// several accounts doesn't open every mail connection at once.
const STARTUP_ACCOUNT_STAGGER: Duration = Duration::from_millis(1_500);

/// Orders startup accounts with the primary first and no delay, then spaces
/// every other account `stagger` after the one before it, in catalog order.
fn stagger_startup<T>(
    accounts: Vec<(String, T)>,
    primary: &str,
    stagger: Duration,
) -> Vec<(String, T, Duration)> {
    let (first, rest): (Vec<_>, Vec<_>) = accounts.into_iter().partition(|(key, _)| key == primary);
    first
        .into_iter()
        .chain(rest)
        .enumerate()
        .map(|(position, (key, value))| {
            let position = u32::try_from(position).unwrap_or(u32::MAX);
            (key, value, stagger.saturating_mul(position))
        })
        .collect()
}

#[cfg(test)]
mod startup_stagger_tests {
    use super::stagger_startup;
    use std::time::Duration;

    fn accounts(keys: &[&str]) -> Vec<(String, ())> {
        keys.iter().map(|key| (key.to_string(), ())).collect()
    }

    fn schedule(keys: &[&str], primary: &str) -> Vec<(String, u64)> {
        stagger_startup(accounts(keys), primary, Duration::from_millis(1_500))
            .into_iter()
            .map(|(key, (), delay)| (key, delay.as_millis() as u64))
            .collect()
    }

    #[test]
    fn the_primary_account_starts_first_and_immediately() {
        assert_eq!(
            schedule(&["a", "b", "c", "d", "e"], "a"),
            [
                ("a", 0),
                ("b", 1_500),
                ("c", 3_000),
                ("d", 4_500),
                ("e", 6_000)
            ]
            .map(|(key, delay)| (key.to_string(), delay))
        );
    }

    #[test]
    fn a_primary_that_is_not_first_in_the_catalog_still_goes_first() {
        assert_eq!(
            schedule(&["a", "b", "c"], "c"),
            [("c", 0), ("a", 1_500), ("b", 3_000)].map(|(key, delay)| (key.to_string(), delay))
        );
    }

    #[test]
    fn a_single_account_has_no_delay_and_an_absent_primary_keeps_catalog_order() {
        assert_eq!(schedule(&["only"], "only"), vec![("only".to_string(), 0)]);
        assert_eq!(
            schedule(&["a", "b"], "missing"),
            [("a", 0), ("b", 1_500)].map(|(key, delay)| (key.to_string(), delay))
        );
        assert!(schedule(&[], "a").is_empty());
    }
}

/// The credential each catalogued account starts with, keyed by account
/// id. The built-in default can also discover a pre-catalog Gmail login
/// under the legacy key. Only configured providers enter the runtime registry.
fn startup_account_credentials(
    database: &Database,
    auth_config: &AuthConfig,
    allow_legacy_gmail: bool,
) -> Vec<(String, AccountAuth)> {
    let catalog =
        log_failure("listing accounts at startup", database.list_accounts()).unwrap_or_default();
    if catalog.is_empty() && allow_legacy_gmail {
        return auth_config
            .mail_account(MailProviderKind::Gmail, auth::LEGACY_KEY)
            .map(|auth| vec![(auth::LEGACY_KEY.to_string(), auth)])
            .unwrap_or_default();
    }
    catalog
        .into_iter()
        // An account only available from another device has no credential
        // here; it enters the registry when the user sets it up.
        .filter(|account| account.on_this_device)
        .filter_map(|account| {
            let provider = MailProviderKind::parse(&account.provider).or_else(|| {
                log::warn!(
                    "skipping {}: unsupported mail provider {:?}",
                    account.email,
                    account.provider
                );
                None
            })?;
            // A recognized kind can be imported before its MailProvider
            // exists. Only implemented providers may enter the registry.
            // Keep this match exhaustive so each new kind needs a decision.
            match provider {
                MailProviderKind::Gmail => {}
                // Phase 2 Slice 5a: IMAP accounts now have a real provider, so
                // they enter the runtime registry and sync their INBOX like
                // Gmail. An account with no saved settings or password is
                // caught when its provider is built (it reports needs-reauth),
                // not here — so a half-set-up account still does not block
                // others.
                MailProviderKind::Imap => {}
            }
            let auth = log_failure(
                "starting a catalogued account",
                auth_config.mail_account_with_client(
                    provider,
                    &account.email,
                    account.oauth_client_id.as_deref(),
                ),
            )?;
            Some((account.email, auth))
        })
        .collect()
}

/// The provider a catalogued account was connected through. An address no
/// longer in the catalog (e.g. a retried removal) is treated as Gmail, the
/// only provider that existed before the column did.
fn catalogued_mail_provider(database: &Database, email: &str) -> Result<MailProviderKind, String> {
    match database.get_account(email)? {
        None => Ok(MailProviderKind::Gmail),
        Some(account) => MailProviderKind::parse(&account.provider).ok_or_else(|| {
            format!(
                "{email} uses an unsupported mail provider: {}",
                account.provider
            )
        }),
    }
}

/// Every IPC command the frontend may invoke, grouped by feature area.
#[cfg(desktop)]
fn invoke_handler() -> impl Fn(tauri::ipc::Invoke) -> bool + Send + Sync + 'static {
    tauri::generate_handler![
        // Replicated (peer) sync
        commands::replicated_sync::synced_preferences,
        commands::replicated_sync::update_synced_preferences,
        commands::replicated_sync::replicated_sync_enabled,
        commands::replicated_sync::replicated_sync_status,
        commands::replicated_sync::replicated_sync_beta_enabled,
        commands::replicated_sync::replicated_sync_set_beta_enabled,
        commands::replicated_sync::replicated_sync_enrollment_status,
        commands::replicated_sync::replicated_sync_pending_requests,
        commands::replicated_sync::replicated_sync_device_roster,
        commands::replicated_sync::replicated_sync_begin_genesis,
        commands::replicated_sync::replicated_sync_inspect_space,
        commands::replicated_sync::replicated_sync_protocol_reset_notice,
        commands::replicated_sync::replicated_sync_dismiss_protocol_reset_notice,
        commands::replicated_sync::replicated_sync_request_enrollment,
        commands::replicated_sync::replicated_sync_approve_request,
        commands::replicated_sync::replicated_sync_reject_request,
        commands::replicated_sync::replicated_sync_confirm_enrollment,
        commands::replicated_sync::replicated_sync_rotate_epoch,
        commands::replicated_sync::replicated_sync_join_with_recovery_phrase,
        commands::replicated_sync::replicated_sync_set_device_label,
        commands::replicated_sync::replicated_sync_leave,
        commands::replicated_sync::replicated_sync_check_recovery_phrase,
        commands::replicated_sync::replicated_sync_add_folder,
        commands::replicated_sync::replicated_sync_probe_s3,
        commands::replicated_sync::replicated_sync_create_join_code,
        commands::replicated_sync::replicated_sync_list_join_codes,
        commands::replicated_sync::replicated_sync_cancel_join_code,
        commands::replicated_sync::replicated_sync_preview_join_code,
        commands::replicated_sync::replicated_sync_pick_join_folder,
        commands::replicated_sync::replicated_sync_join_with_code,
        commands::replicated_sync::replicated_sync_join_code_notices,
        commands::replicated_sync::replicated_sync_dismiss_join_code_notice,
        commands::replicated_sync::replicated_sync_add_s3,
        commands::replicated_sync::replicated_sync_update_connector,
        commands::replicated_sync::replicated_sync_remove_transport,
        commands::replicated_sync::replicated_sync_now,
        commands::replicated_sync::replicated_sync_conflicts,
        commands::replicated_sync::replicated_sync_resolve_conflict,
        // App lifecycle
        commands::client_storage::client_storage_load,
        commands::client_storage::client_storage_update,
        commands::client_storage::client_storage_migrate_legacy,
        commands::profiles::profiles_snapshot,
        commands::profiles::create_profile,
        commands::profiles::choose_profile_directory,
        commands::profiles::rename_profile,
        commands::profiles::set_default_profile,
        commands::profiles::delete_profile,
        commands::profiles::launch_profile,
        commands::profiles::open_profile_folder,
        commands::mail::correspondence_request,
        commands::mail::finish_exit,
        commands::sync::recovery_status,
        // Mailbox reading
        commands::mail::list_threads,
        commands::mail::list_all_mail,
        commands::mail::list_trash,
        commands::mail::list_threads_page,
        commands::mail::list_account_inbox_counts,
        commands::mail::list_today_mail,
        commands::mail::list_open_promises,
        commands::mail::list_commitment_replies,
        commands::mail::mailbox_unread_counts,
        commands::mail::list_all_mail_page,
        commands::mail::list_trash_page,
        commands::mail::list_sent_page,
        commands::mail::list_sent_between,
        commands::mail::list_starred_page,
        commands::mail::get_thread,
        commands::mail::get_reader_message_body,
        commands::mail::find_completed_message,
        commands::mail::search_threads,
        commands::mail::count_search_threads,
        commands::mail::backfill_search_threads,
        // Images and attachments
        commands::attachments::fetch_remote_image,
        commands::attachments::fetch_attachment_image,
        commands::attachments::fetch_attachment_thumbnail,
        commands::attachments::file_preview,
        commands::attachments::preview_calendar_attachment,
        commands::attachments::open_attachment,
        commands::attachments::save_attachment,
        // Triage, contacts, and unsubscribe
        commands::mail::snooze_threads,
        commands::mail::return_snoozed_threads,
        commands::mail::restore_snoozes,
        commands::mail::list_snooze_records,
        commands::mail::list_snoozed_page,
        commands::mail::mutate_thread,
        commands::mail::mutate_threads,
        commands::mail::record_triage_event,
        commands::mail::list_triage_sender_stats,
        commands::contacts::list_contact_suggestions,
        commands::contacts::list_invitee_suggestions,
        commands::contacts::rank_contact_group_candidates,
        commands::contacts::list_contact_profiles,
        system_contacts::system_contacts_status,
        system_contacts::discover_system_contacts,
        system_contacts::refresh_system_contacts,
        commands::contacts::preview_contact_import,
        commands::contacts::import_contacts,
        commands::contacts::export_contacts,
        commands::contacts::merge_contacts,
        commands::contacts::list_contact_suppressions,
        commands::contacts::set_contact_suppressed,
        commands::contacts::resolve_contact_ids,
        commands::contacts::get_contact_profile,
        commands::contacts::get_contact_time_zone,
        commands::contacts::set_contact_time_zone,
        commands::contacts::save_contact_profile,
        commands::contacts::delete_contact_profile,
        commands::contacts::list_contact_groups,
        commands::contacts::list_contact_group_recipients,
        commands::contacts::create_contact_group,
        commands::contacts::rename_contact_group,
        commands::contacts::update_contact_group,
        commands::contacts::add_contact_group_members,
        commands::contacts::remove_contact_group_members,
        commands::contacts::delete_contact_group,
        commands::contacts::list_keep_in_touch,
        commands::contacts::set_keep_in_touch,
        commands::contacts::snooze_keep_in_touch,
        commands::contacts::mark_contacted,
        commands::contacts::contact_timeline,
        commands::contacts::contact_group_timeline,
        commands::contacts::contact_activity,
        commands::contacts::sender_history,
        commands::contacts::message_trust,
        commands::contacts::sender_familiarity,
        commands::contacts::confirm_sender_delivery,
        commands::contacts::forget_sender_delivery,
        commands::settings::list_sender_rules,
        commands::settings::mute_sender,
        commands::settings::delete_sender_rule,
        commands::contacts::contact_files,
        commands::attachments::list_files,
        commands::contacts::context_candidates,
        commands::attachments::set_file_star,
        commands::attachments::file_stars,
        commands::contacts::list_contact_tasks,
        commands::contacts::pin_contact,
        commands::contacts::unpin_contact,
        commands::mail::unsubscribe,
        // Mail sync
        commands::sync::sync_status,
        commands::mail::mail_sync_activity,
        commands::sync::sync_account,
        commands::sync::prioritize_account,
        commands::sync::flush_pending_mutations,
        commands::sync::retry_failed_mutations,
        commands::sync::dismiss_sync_problems,
        // Mail accounts
        commands::accounts::google_auth_status,
        commands::accounts::connect_google,
        commands::accounts::disconnect_google,
        commands::accounts::list_accounts,
        commands::accounts::add_account,
        commands::accounts::discover_imap_settings,
        commands::accounts::probe_imap_certificate,
        commands::accounts::probe_smtp_certificate,
        commands::accounts::check_imap_certificate_changes,
        commands::accounts::test_and_save_imap_account,
        commands::accounts::switch_to_imap::preview_gmail_imap_switch,
        commands::accounts::switch_to_imap::switch_gmail_to_imap,
        commands::accounts::discover_imap_mailboxes,
        commands::accounts::commit_imap_mailbox_mapping,
        commands::accounts::finish_imap_account_setup,
        commands::accounts::get_imap_sending_options,
        commands::accounts::refresh_gmail_aliases,
        commands::accounts::set_imap_identities,
        commands::accounts::set_imap_server_saves_sent,
        commands::accounts::reset_imap_sent_copy_detection,
        commands::accounts::get_imap_connection_settings,
        commands::accounts::update_imap_connection,
        commands::accounts::remove_account,
        commands::accounts::remove_synced_mail_account,
        commands::accounts::reconnect_account,
        commands::accounts::set_account_display_name,
        commands::accounts::set_account_nickname,
        commands::accounts::set_account_color,
        commands::accounts::reorder_accounts,
        // Google OAuth clients
        commands::oauth_clients::list_google_oauth_clients,
        commands::oauth_clients::pick_google_oauth_client_file,
        commands::oauth_clients::stage_google_oauth_org_code,
        commands::oauth_clients::save_staged_google_oauth_client,
        commands::oauth_clients::cancel_staged_google_oauth_client,
        commands::oauth_clients::rename_google_oauth_client,
        commands::oauth_clients::delete_google_oauth_client,
        commands::oauth_clients::export_google_oauth_org_code,
        // Tier-2 organization channels
        commands::organizations::list_organizations,
        commands::organizations::add_organization,
        commands::organizations::remove_organization,
        commands::organizations::choose_organization_logo,
        commands::organizations::pick_organization_logo,
        commands::organizations::remove_organization_logo,
        commands::organizations::set_mail_account_organization,
        commands::org_channels::list_org_subscriptions,
        commands::org_channels::poll_org_subscription_now,
        commands::org_channels::unsubscribe_org_channel,
        commands::org_channels::list_managed_org_channels,
        commands::org_channels::create_managed_org_channel,
        commands::org_channels::publish_managed_org_channel,
        commands::org_channels::export_managed_org_join_code,
        commands::org_channels::delete_managed_org_channel,
        // Calendar and scheduling
        commands::calendar::list_calendar_accounts,
        commands::calendar::add_calendar_account,
        commands::calendar::reconnect_calendar_account,
        commands::calendar::list_calendar_options,
        commands::calendar::create_calendar_event,
        commands::calendar::update_calendar_event,
        commands::calendar::delete_calendar_event,
        commands::calendar::set_calendar_selection,
        commands::calendar::set_availability_calendar_selection,
        commands::calendar::remove_calendar_account,
        commands::calendar::reorder_calendar_accounts,
        commands::calendar::remove_synced_calendar_account,
        commands::calendar::list_schedule_events,
        commands::calendar::list_events_created_between,
        commands::calendar::search_event_locations,
        commands::calendar::update_calendar_response,
        commands::calendar::calendar_series_recurrence,
        commands::calendar::find_availability,
        commands::calendar::list_offered_holds,
        commands::calendar::release_offered_holds,
        commands::calendar::meeting_availability,
        commands::calendar::check_proposed_time,
        commands::calendar::check_proposed_times,
        // Settings transfer and retention
        commands::settings::export_settings,
        commands::settings::preview_settings_import,
        commands::settings::apply_settings_import,
        commands::settings::cancel_settings_import,
        commands::settings::get_retention_days,
        commands::settings::set_retention_days,
        commands::settings::get_download_settings,
        commands::settings::choose_download_directory,
        commands::settings::reset_download_directory,
        commands::settings::set_download_prompt_each_time,
        commands::settings::set_snooze_returns_unread,
        // Split inboxes, snippets, and labels
        commands::settings::list_split_inboxes,
        commands::settings::create_split_inbox,
        commands::settings::update_split_inbox,
        commands::settings::relink_split_inbox_label,
        commands::settings::delete_split_inbox,
        commands::settings::reorder_split_inboxes,
        commands::mail::list_split_inbox_page,
        commands::settings::signature_library,
        commands::settings::save_signature,
        commands::settings::delete_signature,
        commands::settings::save_signature_defaults,
        commands::settings::delete_signature_defaults,
        gmail_signatures::list_gmail_signatures,
        gmail_signatures::import_gmail_signature,
        commands::settings::list_snippets,
        commands::settings::create_snippet,
        commands::settings::update_snippet,
        commands::settings::delete_snippet,
        commands::mail::list_labels,
        commands::mail::create_label,
        commands::mail::update_label,
        commands::mail::delete_label,
        commands::mail::imap_label_editor,
        commands::mail::handoff_imap_label_editor,
        // AI assistance
        commands::ai::ai_api_key_configured,
        commands::ai::set_ai_api_key,
        commands::ai::ai_migrate_legacy_api_key,
        commands::ai::ai_configured_providers,
        commands::ai::ai_test_connection,
        commands::ai::ai_list_models,
        commands::ai::ai_summarize_thread,
        commands::ai::ai_analyze_thread,
        commands::ai::remove_thread_suggestion,
        commands::ai::ai_brief_thread,
        commands::ai::ai_usage_summary,
        commands::ai::ai_activity,
        commands::ai::ai_request_snapshot,
        commands::ai::recover_ai_requests,
        commands::ai::set_ai_request_policy,
        commands::ai::cancel_ai_request,
        commands::ai::ai_diagnostics,
        commands::ai::set_ai_diagnostic_capture,
        commands::ai::clear_ai_diagnostics,
        commands::ai::open_logs_folder,
        commands::ai::ai_thread_chat,
        commands::ai::ai_enrich_contact,
        commands::ai::ai_reply_assist_context,
        commands::ai::ai_generate_reply,
        commands::ai::ai_review_draft,
        commands::ai::ai_draft_email_note,
        commands::ai::ai_suggest_note_layout,
        commands::ai::ai_find_times,
        commands::ai::ai_verify_commitments,
        // Inbox assistants
        commands::agents::get_inbox_agents_snapshot,
        commands::agents::set_inbox_agent_runner_enabled,
        commands::agents::update_inbox_agent_config,
        commands::agents::run_inbox_agent,
        commands::agents::run_enabled_inbox_agents,
        commands::agents::resolve_inbox_agent_proposal,
        commands::agents::sync_inbox_agent_ai_config,
        commands::tasks::list_tasks,
        commands::tasks::get_task,
        commands::tasks::create_task,
        commands::tasks::update_task,
        commands::tasks::list_goals,
        commands::tasks::create_goal,
        commands::tasks::update_goal,
        commands::tasks::delete_goal,
        commands::tasks::set_task_status,
        commands::tasks::place_task_on_board,
        commands::tasks::record_follow_up,
        commands::tasks::suggest_task_for_outbox,
        commands::tasks::link_task_to_outbox,
        commands::tasks::reconcile_tasks,
        // Notes
        commands::notes::list_recent_notes,
        commands::notes::list_starred_notes,
        commands::notes::list_published_notes,
        commands::notes::set_note_starred,
        commands::notes::set_note_exclude_from_ai,
        commands::notes::list_trashed_notes,
        commands::notes::list_daily_note_dates,
        commands::notes::get_note,
        commands::notes::get_daily_note,
        commands::notes::create_note,
        commands::notes::update_note,
        commands::notes::save_daily_note,
        commands::notes::trash_note,
        commands::notes::restore_note,
        commands::notes::delete_note,
        commands::notes::record_note_visit,
        commands::notes::search_notes,
        commands::notes::suggest_note_titles,
        commands::notes::find_note_by_title,
        commands::notes::notes_export_choose_folder,
        commands::notes::notes_export_write,
        note_publishing::note_publishing_settings,
        note_publishing::preview_note_publication,
        note_publishing::save_note_publishing_destination,
        note_publishing::publish_note,
        note_publishing::unpublish_note,
        attachment_sharing::attachment_sharing_status,
        attachment_sharing::share_attachment,
        attachment_sharing::reissue_share_link,
        attachment_sharing::stop_sharing,
        attachment_sharing::list_shared_links,
        commands::notes::note_link_choices,
        commands::notes::resolve_note_event,
        commands::notes::note_document,
        commands::notes::list_note_tasks,
        commands::notes::list_notes_done_between,
        commands::notes::note_task_warnings,
        commands::notes::patch_note_item,
        commands::notes::note_backlinks,
        commands::recordings::recording_settings,
        commands::recordings::set_recording_settings,
        commands::recordings::recording_capabilities,
        commands::recordings::recording_input_devices,
        commands::recordings::open_system_audio_settings,
        commands::recordings::recording_status,
        commands::recordings::recording_start,
        commands::recordings::recording_continue,
        commands::recordings::recording_pause,
        commands::recordings::recording_resume,
        commands::recordings::recording_stop,
        commands::recordings::list_recordings,
        commands::recordings::delete_recording,
        commands::recordings::delete_recording_audio,
        commands::recordings::recordings_usage,
        commands::recordings::delete_all_recording_audio,
        commands::recordings::delete_all_recordings,
        commands::recordings::request_recording_permissions,
        commands::recordings::recording_confirm_quit,
        commands::recordings::transcription_models,
        commands::recordings::download_transcription_model,
        commands::recordings::cancel_transcription_model_download,
        commands::recordings::delete_transcription_model,
        commands::recordings::transcribe_recording,
        commands::recordings::recording_transcript,
        commands::recordings::suggest_recording_vocabulary,
        commands::recordings::cloud_transcribe_recording,
        commands::recordings::latest_transcribed_recording,
        commands::recordings::recording_review_context,
        commands::recordings::summarize_recording,
        commands::meetings::meeting_context,
        commands::meetings::meeting_source_preview,
        commands::meetings::prepare_meeting_brief,
        commands::meetings::save_meeting_agenda,
        commands::meetings::undo_meeting_agenda,
        commands::meetings::meeting_readiness,
        commands::meetings::reserve_meeting_prep,
        commands::meetings::save_meeting_follow_through,
        commands::meetings::save_adhoc_follow_through,
        commands::meetings::undo_meeting_follow_through,
        commands::plans::daily_plan,
        commands::plans::add_to_daily_plan,
        commands::plans::remove_from_daily_plan,
        commands::plans::save_daily_plan,
        commands::plans::undo_daily_plan_save,
        commands::plans::plan_sources,
        commands::notes::resolve_note_conversation,
        commands::notes::resolve_note_contact,
        commands::notes::add_meeting_to_daily_note,
        commands::notes::add_to_note,
        commands::notes::undo_add_to_note,
        commands::notes::note_links,
        commands::notes::notes_storage,
        commands::notes::notes_import_choose_folder,
        commands::notes::notes_import_run,
        commands::notes::import_note_file,
        commands::notes::note_attachment_add,
        commands::notes::note_attachment,
        commands::notes::note_attachment_image,
        commands::notes::note_attachment_open,
        commands::notes::note_attachment_save,
        commands::notes::note_attachment_preview,
        commands::notes::set_note_attachment_star,
        // Connected Assistants
        commands::mcp::mcp_get_settings,
        commands::mcp::mcp_save_settings,
        commands::mcp::mcp_set_enabled,
        commands::mcp::mcp_list_clients,
        commands::mcp::mcp_disconnect_client,
        commands::mcp::mcp_forget_client,
        commands::mcp::mcp_list_activity,
        commands::mcp::mcp_setup_info,
        commands::mcp::mcp_test_connection,
        commands::mcp::mcp_add_to_claude_desktop,
        commands::mcp::mcp_list_pending_approvals,
        commands::mcp::mcp_resolve_approval,
        // System
        system_fonts::list_system_font_families,
        app_update::check_for_app_update,
        app_update::install_app_update,
        mail_links::take_pending_mail_links,
        calendar_files::take_pending_calendar_files,
        commands::calendar::find_calendar_invitation,
        default_apps::default_app_status,
        default_apps::make_default_app,
    ]
}

/// Brings the main window forward for something opened from outside the app
/// (a mail link or calendar file).
pub(crate) fn focus_main_window<R: tauri::Runtime>(handle: &tauri::AppHandle<R>) {
    if let Some(window) = handle.get_webview_window("main") {
        #[cfg(desktop)]
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

/// Holds window close and app exit until the frontend has had a chance to
/// save open compose drafts, and syncs or flushes on focus changes.
#[cfg(desktop)]
fn handle_run_event(handle: &tauri::AppHandle, event: tauri::RunEvent) {
    use tauri::Emitter;
    match &event {
        tauri::RunEvent::WindowEvent {
            event: tauri::WindowEvent::CloseRequested { api, .. },
            ..
        } => {
            if let Some(state) = handle.try_state::<AppState>() {
                let exiting = state.exiting.load(std::sync::atomic::Ordering::SeqCst);
                match tray::close_action(
                    exiting,
                    state.recording.hide_on_close(),
                    state.recording.is_active(),
                ) {
                    tray::CloseAction::Close => {}
                    tray::CloseAction::Hide => {
                        api.prevent_close();
                        if let Some(window) = handle.get_webview_window("main") {
                            let _ = window.hide();
                        }
                    }
                    tray::CloseAction::ExitHandshake => {
                        api.prevent_close();
                        let _ = handle.emit("compose-before-exit", ());
                    }
                }
            }
        }
        tauri::RunEvent::WindowEvent {
            event: tauri::WindowEvent::Focused(focused),
            ..
        } => {
            update_mail_foreground(handle);
            if *focused {
                if let Some(state) = handle.try_state::<AppState>() {
                    state.correspondence.request_draft_pull();
                }
                spawn_foreground_sync(handle);
            } else {
                spawn_pending_flush(handle);
            }
        }
        tauri::RunEvent::ExitRequested { api, .. } => {
            if let Some(state) = handle.try_state::<AppState>() {
                let exiting = state.exiting.load(std::sync::atomic::Ordering::SeqCst);
                match tray::exit_action(exiting, state.recording.is_active()) {
                    tray::ExitAction::Exit => {}
                    tray::ExitAction::ConfirmRecordingQuit => {
                        // The webview asks first, then calls
                        // `recording_confirm_quit` to continue.
                        api.prevent_exit();
                        focus_main_window(handle);
                        let _ = handle.emit("recording-quit-requested", ());
                    }
                    tray::ExitAction::ExitHandshake => {
                        api.prevent_exit();
                        let _ = handle.emit("compose-before-exit", ());
                    }
                }
            }
        }
        // The Dock icon brings back a window hidden while Record Meetings
        // is on.
        #[cfg(target_os = "macos")]
        tauri::RunEvent::Reopen {
            has_visible_windows: false,
            ..
        } => focus_main_window(handle),
        tauri::RunEvent::Resumed => {
            update_mail_foreground(handle);
            if let Some(state) = handle.try_state::<AppState>() {
                log_failure(
                    "recovering scheduled sends after wake",
                    state.correspondence.resume_schedules(),
                );
            }
            spawn_foreground_sync(handle);
        }
        // macOS opens `mailto:` links and `.ics` files here when ThreeStrands
        // handles them (Info.plist declares both), including the one that
        // launched it. Windows and Linux pass them as arguments; see
        // launch_args.rs.
        #[cfg(target_os = "macos")]
        tauri::RunEvent::Opened { urls } => {
            for url in urls {
                match url.scheme() {
                    "mailto" => mail_links::deliver(handle, url.as_str()),
                    "file" => {
                        if let Ok(path) = url.to_file_path() {
                            calendar_files::deliver(handle, &path);
                        }
                    }
                    _ => {}
                }
            }
        }
        tauri::RunEvent::Exit => {
            if let Some(state) = handle.try_state::<AppState>() {
                // Finalize the open segments rather than leave them for
                // crash recovery.
                state.recording.stop_if_active();
                // Kill a running transcription worker; the recording is
                // transcribed again at the next launch.
                state.recording.cancel_transcription();
                state.agent_runner.request_stop();
                log_failure(
                    "checkpointing the WAL at exit",
                    state.database.checkpoint_on_exit(),
                );
            }
        }
        _ => {}
    }
}

/// Synthetic developer evaluations; not exposed as an application command.
pub use ai::evaluation as ai_evaluation;

#[cfg(target_os = "android")]
pub use mobile::run;
