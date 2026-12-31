#![cfg_attr(mobile, allow(dead_code, unused_imports))]

#[cfg(desktop)]
mod app_update;
mod attachment_sharing;
#[cfg(desktop)]
mod calendar_files;
#[cfg(desktop)]
mod commands;
mod default_apps;
mod gmail_signatures;
#[cfg(desktop)]
mod launch_args;
mod mail_links;
mod mail_verification;
#[cfg(target_os = "android")]
mod mobile;
mod note_publishing;
mod open_external;
mod runtime_events;
#[cfg(any(test, target_os = "windows", target_os = "linux"))]
mod single_instance;
mod system_contacts;
mod system_fonts;
#[cfg(desktop)]
mod tray;

// Core backend, mail verification, MCP/core runtime, and CLI live in workspace
// crates; re-export them here so existing `crate::…` paths inside the Tauri
// shell stay intact.
#[cfg(desktop)]
pub(crate) use threestrands_cli::{
    cli, cli_help, daemon_cli, install_cli, profiles_cli, skill_cli, token_cli,
};
#[cfg(desktop)]
pub(crate) use threestrands_core::profiles;
pub(crate) use threestrands_core::{
    agents, ai, attachment_reader, attachment_security, attachment_text, auth, availability,
    calendar, clock, contact_interchange, correspondence, credentials, daily_plan, database_result,
    db, enrollment, file_preview, google_oauth_json, icalendar, image_format, image_proxy,
    keychain, limits, log_failure, models, note_entities, note_meetings, notes_export,
    notes_import, org_channels, pdf_worker, proposed_times, provider, reconcile_accounts,
    recording, replicated_sync, run_database_task, s3_transport, scheduled_send, sender_trust,
    services, signatures, smime, sync, sync_connectors, transfer, unsubscribe_service,
    AccountRegistry, AppError, AppResult, ConnectedAccount,
};
#[cfg(test)]
pub(crate) use threestrands_core::{storage_maintenance, test_util, MailSyncActivityEvent};
#[cfg(desktop)]
pub(crate) use threestrands_mcp as mcp;
#[cfg(desktop)]
pub(crate) use threestrands_mcp::core_runtime;

use std::sync::Arc;
use std::time::Duration;

use auth::{AccountAuth, AuthConfig};
use db::Database;
use models::SyncStatus;
use sync::SyncService;
use tauri::{Manager, State};

use tokio_util::sync::CancellationToken;
use url::Url;

#[cfg(desktop)]
#[allow(unused_imports)]
pub(crate) use core_runtime::{
    catalogued_mail_provider, force_full_resync, stagger_startup, startup_account_credentials,
};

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

struct AppState {
    /// The one backend event sink: webview emission plus the
    /// broadcast channel the CLI event stream subscribes to. Shared
    /// with the core runtime, MCP host, and tray notifier so every
    /// surface observes the same events exactly once.
    events: Arc<dyn runtime_events::AppEventSink>,
    agent_runner: agents::Runner,
    /// Single-execution guard for async MCP proposal resolution.
    #[cfg(desktop)]
    proposal_guard: Arc<crate::mcp::proposals::ProposalExecutionGuard>,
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
    /// Client-side DKIM verification: the shared DNS cache and the
    /// per-message in-flight guards live here for the app's life.
    mail_verification: mail_verification::MailVerificationService,
    /// Serializes interactive "sign in with Google" flows (connect/add/
    /// reconnect) so two never race two loopback listeners at once — without
    /// blocking unrelated work like outbox delivery, which used to share a
    /// lock with these. A new attempt cancels whichever one it replaces
    /// rather than queuing behind it, so a browser tab closed without
    /// finishing never silently blocks the next "Add account" click.
    authorize_slot: AuthorizeSlot,
    exiting: std::sync::atomic::AtomicBool,
    image_cache: image_proxy::ImageCache,
    attachment_reader: Arc<attachment_reader::ReaderCache>,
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
    /// The Tauri-free core runtime this state mirrors. Owning it here
    /// keeps the profile lock and background tasks alive for the
    /// app's life; the fields above are its handles, cloned so command
    /// code keeps its existing shape.
    #[cfg(desktop)]
    _core: Arc<core_runtime::CoreRuntime>,
}

#[cfg(test)]
#[path = "tests/database_task_tests.rs"]
mod database_task_tests;

#[cfg(test)]
#[cfg(desktop)]
#[path = "tests/account_startup_tests.rs"]
mod account_startup_tests;

#[cfg(test)]
#[cfg(desktop)]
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

#[cfg(test)]
fn merge_sync_statuses(
    statuses: Vec<(String, SyncStatus)>,
    additional_errors: Vec<String>,
) -> SyncStatus {
    services::sync::merge_sync_statuses(statuses, additional_errors)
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
    services::sync::combined_sync_status(database)
}

/// Builds a `SyncService` for `auth`, runs an immediate sync if it's already
/// connected, and spawns its polling loop. Every account is brought up this
/// way, including the pre-connect placeholder.
#[cfg(desktop)]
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
#[cfg(desktop)]
fn spawn_synced_account_after(
    database: Arc<Database>,
    auth: AccountAuth,
    sync_immediately: bool,
    start_delay: Duration,
    app: tauri::AppHandle,
) -> ConnectedAccount {
    let activity = app.state::<sync::SyncActivity>().inner().clone();
    // Reuse the shared sink from state so these events reach the
    // broadcast channel too; before state exists (never on the
    // add-account paths that call this) fall back to a fresh sink.
    let events: Arc<dyn runtime_events::AppEventSink> = app
        .try_state::<AppState>()
        .map(|state| state.events.clone())
        .unwrap_or_else(|| Arc::new(runtime_events::TauriEventSink::new(app.clone())));
    let sync_events = events.clone();
    let label_events = events.clone();
    let replicated_sync = app
        .try_state::<AppState>()
        .map(|state| state.replicated_sync.clone());
    let mut service = SyncService::new(database, auth.clone())
        .with_activity(activity)
        .with_sync_listener(move |change| {
            runtime_events::emit_event(sync_events.as_ref(), "unread-counts-changed", change);
        })
        .with_labels_listener(move |account_id| {
            runtime_events::emit_event(label_events.as_ref(), "labels-changed", &account_id);
        });
    if let Some(replicated_sync) = replicated_sync {
        service = service.with_replicated_sync(replicated_sync);
    }
    service.set_foreground(
        app.get_webview_window("main")
            .is_some_and(|window| window.is_focused().unwrap_or(false)),
    );
    let polling_service = service.clone();
    let poll_task = tokio::spawn(async move {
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

/// Desktop wrapper resolving [`reconcile_accounts`]' inputs from managed
/// state, for the window-focus foreground sync.
fn reconcile_account_registry(handle: &tauri::AppHandle) {
    let handle = handle.clone();
    tauri::async_runtime::spawn(async move {
        let Some(state) = handle.try_state::<AppState>() else {
            return;
        };
        reconcile_accounts(state.database.clone(), state.accounts.clone()).await;
    });
}

fn kick_replicated_sync(state: &State<'_, AppState>) {
    let database = state.database.clone();
    let replicated = state.replicated_sync.clone();
    tauri::async_runtime::spawn_blocking(move || {
        services::kick_if_active(&database, Some(&replicated));
    });
}

/// Records a local entity write for replicated sync over explicit handles,
/// for async commands that group the entity write and this sync record in
/// one `run_database_task`.
pub(crate) fn record_local_entity_write_with<T: serde::Serialize>(
    database: &Database,
    replicated: &replicated_sync::ReplicatedSync,
    entity_type: threestrands_sync_protocol::EntityType,
    entity_id: &str,
    value: &T,
    fields: Option<std::collections::BTreeSet<String>>,
) -> AppResult<()> {
    database.record_local_entity_write(
        entity_type,
        entity_id,
        serde_json::to_value(value).map_err(AppError::message)?,
        fields,
    )?;
    services::kick_if_active(database, Some(replicated));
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

/// Manages MCP access tokens and exits when the process was started as
/// `threestrands token create|list|revoke`. `main` calls this after
/// the help check and the `profiles` listing, before the MCP helper.
/// A no-op without the desktop build, which has no command line.
pub fn run_token_cli_if_requested() {
    #[cfg(desktop)]
    token_cli::run_token_cli_if_requested();
}

/// Becomes the headless daemon and exits on SIGINT/SIGTERM when the
/// process was started as `threestrands daemon`. `main` calls this
/// after the MCP helper and before Tauri; the daemon opens no window.
/// A no-op without the desktop build, which has no command line.
pub fn run_daemon_if_requested() {
    threestrands_core::tls_provider::install_default();
    #[cfg(desktop)]
    daemon_cli::run_daemon_if_requested();
}

/// Installs a `threestrands` symlink into `~/.local/bin` (or `--dir`)
/// when invoked as `threestrands install-cli`.
pub fn run_install_cli_if_requested() {
    #[cfg(desktop)]
    install_cli::run_install_cli_if_requested();
}

/// Prints or installs the embedded `skills/threestrands/SKILL.md` guide
/// when invoked as `threestrands skill [print|install]`.
pub fn run_skill_cli_if_requested() {
    #[cfg(desktop)]
    skill_cli::run_skill_cli_if_requested();
}

/// Runs a JSON CLI or reactive event-stream command over the running
/// desktop or daemon socket when requested. A no-op without the
/// desktop build, which has no command line.
pub fn run_cli_if_requested() {
    #[cfg(desktop)]
    cli::run_cli_if_requested();
}

#[cfg(desktop)]
pub fn run() {
    threestrands_core::tls_provider::install_default();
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
        builder = builder.plugin(single_instance::init(|handle, args, cwd| {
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
    // Tauri invokes `setup` on the event-loop thread without entering its
    // Tokio runtime; enter it here so every `tokio::spawn` during startup
    // attaches to Tauri's runtime instead of panicking.
    let runtime_handle = tauri::async_runtime::handle();
    let _runtime_guard = runtime_handle.inner().enter();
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
    let events: Arc<dyn runtime_events::AppEventSink> =
        Arc::new(runtime_events::TauriEventSink::new(app.handle().clone()));
    let core = core_runtime::CoreRuntime::start(
        active_profile,
        events.clone(),
        core_runtime::CoreRuntimeOptions {
            mode: core_runtime::RuntimeMode::Desktop,
            auto_start_mcp: false,
            initial_foreground: false,
        },
    )?;
    core.initialize_global_ai();
    let data_dir = core.profile.data_dir.clone();
    spawn_badge_loop(core.database.clone(), app.handle().clone());
    system_contacts::spawn(core.database.clone(), events.clone());
    let attachment_root = data_dir.join("attachments");
    let attachment_reader = Arc::new(attachment_reader::ReaderCache::new(
        attachment_root.join("reader"),
    )?);
    let file_previews = file_preview::PreviewRoot::new(attachment_root.join("previews"))?;
    let recording = start_recording_runtime(
        &core.profile.base_data_dir,
        &data_dir,
        &core.database,
        app.handle(),
        events.clone(),
    )?;
    let _recording_sleep_observer = recording::sleep::install(recording.clone());
    let tray_auth = core.auth_config.clone();
    let tray_database = core.database.clone();
    let tray_recording = recording.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(5)).await;
        loop {
            let settings = tray_recording.settings();
            if settings.show_upcoming_meetings_in_tray || settings.record_meetings {
                commands::calendar::refresh_tray_schedule_cache(
                    &tray_auth,
                    tray_database.clone(),
                    &tray_recording,
                )
                .await;
            }
            tokio::time::sleep(recording::policy::TRAY_CALENDAR_REFRESH_INTERVAL).await;
        }
    });
    core.spawn_mcp_host(Some(recording.clone()));
    app.manage(core.sync_activity.clone());
    app.manage(core.mcp_slot.clone());
    let storage_snapshot = log_failure(
        "loading client storage",
        core.database.load_client_storage(),
    )
    .unwrap_or_default();
    let storage_bootstrap = commands::client_storage::bootstrap_script(
        &storage_snapshot,
        core.profile.is_default_storage,
    )?;
    let window_title = core.profile.window_title();
    let mail_verification =
        mail_verification::MailVerificationService::production(core.database.clone());
    let core = Arc::new(core);
    app.manage(AppState {
        events: events.clone(),
        agent_runner: core.agent_runner.clone(),
        proposal_guard: Arc::new(Default::default()),
        database: core.database.clone(),
        mail_verification,
        replicated_sync: core.replicated_sync.clone(),
        auth_config: core.auth_config.clone(),
        accounts: core.accounts.clone(),
        correspondence: core.correspondence.clone(),
        authorize_slot: AuthorizeSlot::default(),
        exiting: std::sync::atomic::AtomicBool::new(false),
        image_cache: image_proxy::ImageCache::new().map_err(std::io::Error::other)?,
        attachment_reader,
        file_previews,
        attachment_text: attachment_text::ExtractCache::default(),
        recovery: core.recovery.clone(),
        staged_import: transfer::StagedImport::default(),
        staged_oauth_client: commands::oauth_clients::StagedGoogleOAuthClient::default(),
        notes_export_folder: notes_export::ChosenFolder::default(),
        note_publishing_lock: tokio::sync::Mutex::new(()),
        notes_import: notes_import::PendingImport::default(),
        recording,
        _recording_sleep_observer,
        active_profile: core.profile.clone(),
        _core: core,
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
    events: Arc<dyn runtime_events::AppEventSink>,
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
        Arc::new(tray::AppNotifier::with_events(handle.clone(), events)),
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

#[cfg(test)]
#[cfg(desktop)]
#[path = "tests/startup_stagger_tests.rs"]
mod startup_stagger_tests;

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
pub use threestrands_core::ai_evaluation;

#[cfg(target_os = "android")]
pub use mobile::run;
