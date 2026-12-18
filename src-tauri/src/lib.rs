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
#[path = "tests/navigation_tests.rs"]
mod navigation_tests;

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
#[path = "tests/database_task_tests.rs"]
mod database_task_tests;

#[cfg(test)]
#[path = "tests/account_startup_tests.rs"]
mod account_startup_tests;

#[cfg(test)]
#[path = "tests/background_failure_tests.rs"]
mod background_failure_tests;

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
#[path = "tests/authorize_slot_tests.rs"]
mod authorize_slot_tests;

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
#[path = "tests/mail_sync_activity_event_tests.rs"]
mod mail_sync_activity_event_tests;

#[cfg(test)]
#[path = "tests/combined_sync_status_tests.rs"]
mod combined_sync_status_tests;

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
        .invoke_handler(commands::desktop::invoke_handler())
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
#[path = "tests/startup_stagger_tests.rs"]
mod startup_stagger_tests;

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
