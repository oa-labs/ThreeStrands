//! The Tauri-free backend engine shared by the desktop app and a
//! headless `threestrands daemon` (`docs/core-runtime-headless-auth-design.md`).
//! [`CoreRuntime::start`] opens the profile the same way `setup_app`
//! always has; desktop-only pieces (WebView, tray, badge loop, recording,
//! window events) stay in `lib.rs`.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use tokio_util::sync::CancellationToken;

use crate::auth::{self, AccountAuth, AuthConfig};
use crate::db::Database;
use crate::models::MailProviderKind;
use crate::profiles::{ActiveProfile, ProfileLock};
use crate::runtime_events::{emit_event, AppEventSink};
use crate::sync::{self, SyncService};
use crate::{log_failure, AccountRegistry, ConnectedAccount};

/// Which shell owns the runtime: the desktop window or the headless
/// daemon. Stamped into the profile lock and carried for MCP start-up
/// policy (the daemon auto-starts its listener; the desktop does not).
// The daemon variant and the headless API below are consumed by tests
// now and by `threestrands daemon` next; desktop uses `spawn_mcp_host`.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RuntimeMode {
    Desktop,
    Daemon,
}

impl RuntimeMode {
    fn as_str(self) -> &'static str {
        match self {
            Self::Desktop => "desktop",
            Self::Daemon => "daemon",
        }
    }
}

/// Options the embedding shell picks at start-up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CoreRuntimeOptions {
    pub mode: RuntimeMode,
    /// Start the MCP listener even when the stored setting is off
    /// (the daemon; in-memory only, the stored setting is untouched).
    pub auto_start_mcp: bool,
    /// Whether the window currently has focus, for each account's
    /// initial foreground flag. Always `false` headless.
    pub initial_foreground: bool,
}

/// The backend engine: profile lock, database, accounts, correspondence,
/// replicated sync, agents, and the MCP host slot, plus the background
/// tasks they spawn. `shutdown` tears it all down cleanly.
#[allow(dead_code)]
pub(crate) struct CoreRuntime {
    pub(crate) profile: ActiveProfile,
    pub(crate) _profile_lock: ProfileLock,
    pub(crate) database: Arc<Database>,
    pub(crate) recovery: Option<crate::db::RecoveryOutcome>,
    pub(crate) auth_config: AuthConfig,
    pub(crate) sync_activity: sync::SyncActivity,
    pub(crate) accounts: AccountRegistry,
    pub(crate) correspondence: crate::correspondence::Correspondence,
    pub(crate) replicated_sync: crate::replicated_sync::ReplicatedSync,
    pub(crate) agent_runner: crate::agents::Runner,
    pub(crate) mcp_slot: Arc<crate::mcp::host::McpHostSlot>,
    pub(crate) events: Arc<dyn AppEventSink>,
    pub(crate) shutdown_token: CancellationToken,
    pub(crate) background_tasks: std::sync::Mutex<Vec<tokio::task::JoinHandle<()>>>,
    auto_start_mcp: bool,
}

#[allow(dead_code)]
impl CoreRuntime {
    /// Opens (or recovers) the profile database and starts every
    /// background loop. Requires an ambient Tokio runtime to spawn onto
    /// (desktop `setup_app` enters Tauri's; tests run inside
    /// `#[tokio::test]`).
    pub(crate) fn start(
        profile: ActiveProfile,
        events: Arc<dyn AppEventSink>,
        options: CoreRuntimeOptions,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let profile_lock = ProfileLock::acquire_for_mode(&profile.data_dir, options.mode.as_str())
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::WouldBlock, error))?;
        let data_dir = profile.data_dir.clone();
        std::fs::create_dir_all(&data_dir)?;
        crate::restrict_data_dir_to_owner(&data_dir);
        let root = data_dir.join("attachments");
        std::fs::create_dir_all(&root)?;
        crate::restrict_data_dir_to_owner(&root);
        let (opened_database, recovery) =
            crate::db::open_with_recovery(&data_dir.join("threestrands.sqlite"));
        let database = Arc::new(opened_database);
        let recovery = match recovery {
            crate::db::RecoveryOutcome::Clean => None,
            other => Some(other),
        };
        if recovery.is_some() {
            force_full_resync(&database);
        }
        let auth_config = AuthConfig::load(&database);
        // Managed before any account's sync service is built, since each
        // one reports to it.
        let activity_events = events.clone();
        let sync_activity = sync::SyncActivity::with_listener(move |account_id, active| {
            emit_event(
                activity_events.as_ref(),
                "mail-sync-activity",
                &crate::MailSyncActivityEvent { account_id, active },
            );
        });
        let replicated_sync = crate::replicated_sync::ReplicatedSync::new(database.clone());
        // Built before the registry is shared so it is never observed
        // empty by work racing startup.
        let registry = startup_account_registry(
            &database,
            &auth_config,
            profile.is_default_storage,
            &sync_activity,
            &events,
            options.initial_foreground,
            &replicated_sync,
        );
        let accounts: AccountRegistry = Arc::new(tokio::sync::Mutex::new(registry));
        let draft_events_sink = events.clone();
        let correspondence = crate::correspondence::Correspondence {
            sending_identity: Arc::new(crate::scheduled_send::keychain_identity),
            database: database.clone(),
            accounts: accounts.clone(),
            root,
            gate: Arc::new(tokio::sync::RwLock::new(())),
            edits: Arc::new(tokio::sync::Mutex::new(())),
            scheduling: Arc::new(tokio::sync::Mutex::new(())),
            draft_pushes: Arc::new(tokio::sync::Mutex::new(())),
            draft_events: Arc::new(move |event: crate::draft_push::DraftEvent| match event {
                crate::draft_push::DraftEvent::Status(status) => {
                    emit_event(draft_events_sink.as_ref(), "draft-server-status", &status);
                }
                crate::draft_push::DraftEvent::ListChanged => {
                    draft_events_sink.emit_json("drafts-changed", serde_json::Value::Null);
                }
            }),
            draft_pull_requested: Arc::default(),
        };
        // Outgoing attachment files outlive their drafts when an account
        // is removed by another device, or the app quits mid-cleanup.
        // Nothing is attaching files yet, so clearing unreferenced ones
        // here is safe.
        if let Err(error) = correspondence.cleanup() {
            log::warn!(target: "correspondence", "could not remove unused attachment files: {error}");
        }
        let shutdown_token = CancellationToken::new();
        let mut background_tasks = Vec::new();
        background_tasks.push(tokio::spawn(correspondence.clone().run_draft_pushes()));
        let outbox_worker = correspondence.clone();
        background_tasks.push(tokio::spawn(async move {
            if outbox_worker.is_connected().await {
                log_failure(
                    "refreshing account identity",
                    outbox_worker.refresh_identity_if_unknown().await,
                );
            }
            outbox_worker.run().await;
        }));
        background_tasks.push(spawn_snooze_loop(
            database.clone(),
            accounts.clone(),
            replicated_sync.clone(),
            events.clone(),
            shutdown_token.clone(),
        ));
        background_tasks.push(crate::storage_maintenance::spawn(
            database.clone(),
            sync_activity.clone(),
        ));
        let reconcile_database = database.clone();
        let reconcile_accounts = accounts.clone();
        background_tasks.push(replicated_sync.clone().spawn(events.clone(), move || {
            spawn_reconcile_account_registry(
                reconcile_database.clone(),
                reconcile_accounts.clone(),
            );
        }));
        let agent_runner = crate::agents::Runner::new(database.clone());
        agent_runner.start();
        background_tasks.push(crate::org_channels::spawn_org_channel_loop(
            database.clone(),
            auth_config.clone(),
            events.clone(),
        ));
        let mcp_settings = stored_mcp_settings(&database);
        let mcp_slot = Arc::new(crate::mcp::host::McpHostSlot::new(data_dir, mcp_settings));
        Ok(Self {
            profile,
            _profile_lock: profile_lock,
            database,
            recovery,
            auth_config,
            sync_activity,
            accounts,
            correspondence,
            replicated_sync,
            agent_runner,
            mcp_slot,
            events,
            shutdown_token,
            background_tasks: std::sync::Mutex::new(background_tasks),
            auto_start_mcp: options.auto_start_mcp,
        })
    }

    fn base_context(
        &self,
        recording: Option<Arc<crate::recording::runtime::RecordingRuntime>>,
        settings: crate::db::mcp::McpSettings,
    ) -> crate::mcp::host::BaseContext {
        crate::mcp::host::BaseContext {
            database: self.database.clone(),
            correspondence: self.correspondence.clone(),
            auth_config: self.auth_config.clone(),
            recording,
            events: Some(self.events.clone()),
            replicated_sync: Some(self.replicated_sync.clone()),
            settings: Arc::new(std::sync::RwLock::new(settings)),
            // The slot adopts its shared registry over this placeholder.
            approvals: Arc::new(crate::mcp::approval::ApprovalRegistry::new()),
        }
    }

    /// Initializes process-global AI diagnostics, request runtime, and
    /// usage recording for this profile. Kept out of [`Self::start`] so
    /// parallel tests that construct throwaway runtimes never clobber
    /// global state.
    pub(crate) fn initialize_global_ai(&self) {
        crate::ai::diagnostics::initialize(self.profile.data_dir.join("ai-diagnostics.json"));
        if let Err(error) =
            crate::ai::requests::RUNTIME.initialize(self.profile.data_dir.join("ai-requests.json"))
        {
            log::error!(target: "ai_provider", "{error}");
        }
        crate::app_startup::register_ai_usage_recorder(self.database.clone());
    }

    /// Starts the MCP listener when it should run: the stored setting
    /// is on, or this runtime auto-starts it (the daemon). In the
    /// auto-start case the in-memory settings handed to the host carry
    /// `enabled = true` so sessions are accepted, while the stored
    /// `mcp_settings.enabled` in SQLite is left untouched. Returns
    /// whether the listener was started.
    pub(crate) async fn start_mcp_host(
        &self,
        recording: Option<Arc<crate::recording::runtime::RecordingRuntime>>,
    ) -> std::io::Result<bool> {
        if self.shutdown_token.is_cancelled() {
            return Ok(false);
        }
        let stored = stored_mcp_settings(&self.database);
        if !self.auto_start_mcp && !stored.enabled {
            return Ok(false);
        }
        let mut effective = stored.clone();
        if self.auto_start_mcp && !effective.enabled {
            effective.enabled = true;
        }
        let base = self.base_context(recording, effective);
        if self.shutdown_token.is_cancelled() {
            return Ok(false);
        }
        self.mcp_slot.set_enabled(true, base).await?;
        Ok(true)
    }

    /// [`Self::start_mcp_host`] for synchronous callers (desktop
    /// `setup_app`): spawns the start onto Tokio, tracks its handle so
    /// shutdown awaits it, and logs any bind failure without blocking
    /// startup.
    pub(crate) fn spawn_mcp_host(
        &self,
        recording: Option<Arc<crate::recording::runtime::RecordingRuntime>>,
    ) {
        let slot = self.mcp_slot.clone();
        let database = self.database.clone();
        let correspondence = self.correspondence.clone();
        let auth_config = self.auth_config.clone();
        let replicated_sync = self.replicated_sync.clone();
        let events = self.events.clone();
        let auto_start_mcp = self.auto_start_mcp;
        let shutdown_token = self.shutdown_token.clone();
        let handle = tokio::spawn(async move {
            if shutdown_token.is_cancelled() {
                return;
            }
            let stored = stored_mcp_settings(&database);
            if !auto_start_mcp && !stored.enabled {
                return;
            }
            let mut effective = stored.clone();
            if auto_start_mcp && !effective.enabled {
                effective.enabled = true;
            }
            let base = crate::mcp::host::BaseContext {
                database,
                correspondence,
                auth_config,
                recording,
                events: Some(events),
                replicated_sync: Some(replicated_sync),
                settings: Arc::new(std::sync::RwLock::new(effective)),
                approvals: Arc::new(crate::mcp::approval::ApprovalRegistry::new()),
            };
            if shutdown_token.is_cancelled() {
                return;
            }
            if let Err(error) = slot.set_enabled(true, base).await {
                log::warn!(target: "mcp", "could not start MCP listener: {error}");
            }
        });
        let mut guard = self
            .background_tasks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.push(handle);
    }

    /// Cancels every background loop, retires account pollers, stops the
    /// MCP listener (removing `mcp.sock`), stops the Inbox Assistants
    /// runner, and checkpoints the SQLite WAL off the async executor.
    /// The profile lock releases when `self` drops.
    pub(crate) async fn shutdown(&self) {
        self.shutdown_token.cancel();
        let tasks = {
            let mut guard = self
                .background_tasks
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            std::mem::take(&mut *guard)
        };
        for task in &tasks {
            task.abort();
        }
        for task in tasks {
            let _ = task.await;
        }
        let connected_accounts: Vec<ConnectedAccount> = {
            let mut accounts = self.accounts.lock().await;
            accounts.drain().map(|(_, connected)| connected).collect()
        };
        for connected in connected_accounts {
            connected.poll_task.abort();
            let _ = connected.poll_task.await;
            connected.sync.retire().await;
        }
        let stored = stored_mcp_settings(&self.database);
        let base = self.base_context(None, stored);
        if let Err(error) = self.mcp_slot.set_enabled(false, base).await {
            log::warn!(target: "mcp", "could not stop MCP listener: {error}");
        }
        if let Err(error) = self.agent_runner.shutdown().await {
            log::warn!(target: "agents", "could not stop Inbox Assistants runner: {error}");
        }
        let database = self.database.clone();
        match tokio::task::spawn_blocking(move || database.checkpoint_on_exit()).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                log::warn!(target: "threestrands", "checkpointing the WAL at exit failed: {error}");
            }
            Err(error) => {
                log::warn!(target: "threestrands", "WAL checkpoint task stopped unexpectedly: {error}");
            }
        }
    }
}

impl Drop for CoreRuntime {
    fn drop(&mut self) {
        self.shutdown_token.cancel();
        if let Ok(mut guard) = self.background_tasks.lock() {
            for task in guard.drain(..) {
                task.abort();
            }
        }
        if let Ok(accounts) = self.accounts.try_lock() {
            for connected in accounts.values() {
                connected.poll_task.abort();
            }
        }
    }
}

/// The stored MCP settings, or the defaults (with a warning) when the
/// row cannot be read — matching the old startup helper.
fn stored_mcp_settings(database: &Database) -> crate::db::mcp::McpSettings {
    match database.mcp_settings() {
        Ok(settings) => settings,
        Err(error) => {
            log::warn!(target: "mcp", "could not read mcp settings: {error}");
            crate::db::mcp::McpSettings::default()
        }
    }
}

/// A restored-from-backup database's cursors reflect whatever history
/// state that snapshot was taken at, which may since have diverged from
/// Gmail; a fresh database has no cursor at all. Either way, force each
/// known account's next sync to be a full reconciliation rather than
/// trusting a possibly-stale incremental cursor.
pub(crate) fn force_full_resync(database: &Database) {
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

/// Gap between one account's startup sync and the next, so a launch
/// with several accounts doesn't open every mail connection at once.
pub(crate) const STARTUP_ACCOUNT_STAGGER: Duration = Duration::from_millis(1_500);

/// Orders startup accounts with the primary first and no delay, then
/// spaces every other account `stagger` after the one before it, in
/// catalog order.
pub(crate) fn stagger_startup<T>(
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

/// The credential each catalogued account starts with, keyed by account
/// id. The built-in default can also discover a pre-catalog Gmail login
/// under the legacy key. Only configured providers enter the runtime
/// registry.
pub(crate) fn startup_account_credentials(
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
                // IMAP accounts have a real provider, so they enter the
                // runtime registry and sync their INBOX like Gmail. An
                // account with no saved settings or password is caught
                // when its provider is built (it reports needs-reauth),
                // not here — so a half-set-up account still does not
                // block others.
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

/// The provider a catalogued account was connected through. An address
/// no longer in the catalog (e.g. a retried removal) is treated as
/// Gmail, the only provider that existed before the column did.
pub(crate) fn catalogued_mail_provider(
    database: &Database,
    email: &str,
) -> Result<MailProviderKind, String> {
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

/// Builds a `SyncService` for `auth`, runs an immediate sync if it's
/// already connected, and spawns its polling loop — the Tauri-free
/// counterpart of the desktop `spawn_synced_account` in `lib.rs`,
/// reporting through the event sink instead of an app handle and
/// taking its initial foreground flag from the caller.
fn spawn_synced_account_after(
    database: Arc<Database>,
    auth: AccountAuth,
    sync_immediately: bool,
    start_delay: Duration,
    activity: sync::SyncActivity,
    events: &Arc<dyn AppEventSink>,
    initial_foreground: bool,
    replicated_sync: &crate::replicated_sync::ReplicatedSync,
) -> ConnectedAccount {
    let sync_events = events.clone();
    let label_events = events.clone();
    let service = SyncService::new(database, auth.clone())
        .with_activity(activity)
        .with_replicated_sync(replicated_sync.clone())
        .with_sync_listener(move |change| {
            emit_event(sync_events.as_ref(), "unread-counts-changed", change);
        })
        .with_labels_listener(move |account_id| {
            emit_event(label_events.as_ref(), "labels-changed", &account_id);
        });
    service.set_foreground(initial_foreground);
    let polling_service = service.clone();
    let poll_task = tauri::async_runtime::JoinHandle::Tokio(tokio::spawn(async move {
        polling_service.wait_for_staggered_start(start_delay).await;
        // Warm the IMAP credential cache off the async workers before
        // any sync work reads it.
        polling_service.prime_auth().await;
        polling_service.polling_loop(sync_immediately).await;
    }));
    ConnectedAccount {
        auth,
        sync: service,
        poll_task,
    }
}

/// Brings up the profile's catalogued accounts and the built-in
/// default profile's legacy Gmail placeholder when its catalog is
/// empty.
fn startup_account_registry(
    database: &Arc<Database>,
    auth_config: &AuthConfig,
    allow_legacy_gmail: bool,
    activity: &sync::SyncActivity,
    events: &Arc<dyn AppEventSink>,
    initial_foreground: bool,
    replicated_sync: &crate::replicated_sync::ReplicatedSync,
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
            spawn_synced_account_after(
                database.clone(),
                auth,
                true,
                start_delay,
                activity.clone(),
                events,
                initial_foreground,
                replicated_sync,
            ),
        );
    }
    registry
}

/// Runs without a mounted frontend and catches up automatically after
/// sleep, reading the account registry directly.
fn spawn_snooze_loop(
    database: Arc<Database>,
    accounts: AccountRegistry,
    replicated_sync: crate::replicated_sync::ReplicatedSync,
    events: Arc<dyn AppEventSink>,
    shutdown_token: CancellationToken,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            if shutdown_token.is_cancelled() {
                return;
            }
            let services: Vec<SyncService> = {
                let registry = accounts.lock().await;
                registry
                    .values()
                    .map(|account| account.sync.clone())
                    .collect()
            };
            for service in services {
                if shutdown_token.is_cancelled() {
                    return;
                }
                let account = service.account_id();
                let refresh_database = database.clone();
                let refresh_account = account.clone();
                let refresh = crate::run_database_task(move || {
                    refresh_database.snooze_refresh_ids(&refresh_account, chrono::Utc::now())
                })
                .await;
                match refresh {
                    Ok(mut ids) if !ids.is_empty() => {
                        let due_database = database.clone();
                        let due_account = account.clone();
                        let has_due = crate::run_database_task(move || {
                            due_database.has_due_snoozes(&due_account, chrono::Utc::now())
                        })
                        .await
                        .unwrap_or(false);
                        if has_due {
                            match tokio::time::timeout(
                                sync::SNOOZE_REPLICATED_SYNC_TIMEOUT,
                                replicated_sync.sync_once(),
                            )
                            .await
                            {
                                Ok(Ok(())) => {}
                                Ok(Err(error)) => {
                                    log::warn!(target: "replicated_sync", "sync before waking snoozes failed: {error}");
                                }
                                Err(_) => {
                                    log::warn!(target: "replicated_sync", "sync before waking snoozes timed out");
                                }
                            }
                            let recheck_database = database.clone();
                            let recheck_account = account.clone();
                            if let Ok(rechecked) = crate::run_database_task(move || {
                                recheck_database
                                    .snooze_refresh_ids(&recheck_account, chrono::Utc::now())
                            })
                            .await
                            {
                                ids = rechecked;
                            }
                        }
                        if ids.is_empty() {
                            continue;
                        }
                        log_failure("conversation snooze", service.sync().await);
                        emit_event(
                            events.as_ref(),
                            "unread-counts-changed",
                            &sync::MailChanged::waking_snooze(&account),
                        );
                        emit_event(
                            events.as_ref(),
                            "snooze-woke",
                            &serde_json::json!({
                                "accountId": account,
                                "count": ids.len(),
                            }),
                        );
                    }
                    Err(error) => log::warn!("snooze refresh: {error}"),
                    _ => {}
                }
            }
            tokio::select! {
                _ = shutdown_token.cancelled() => return,
                _ = tokio::time::sleep(sync::MIN_POLL_INTERVAL) => {}
            }
        }
    })
}

/// Stops the polling loop of every connected account that a
/// synchronized deletion from another device removed from the local
/// catalog.
pub(crate) async fn reconcile_account_registry(database: Arc<Database>, accounts: AccountRegistry) {
    crate::reconcile_accounts(database, accounts).await;
}

/// [`reconcile_account_registry`] on a fresh task, for the replicated
/// sync loop's synchronous `on_synced` callback.
fn spawn_reconcile_account_registry(database: Arc<Database>, accounts: AccountRegistry) {
    tokio::spawn(async move {
        reconcile_account_registry(database, accounts).await;
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime_events::BroadcastEventSink;

    #[tokio::test]
    async fn headless_daemon_runtime_binds_mcp_and_shuts_down_cleanly() {
        let temp = crate::test_util::TempDir::named("core-runtime");
        let data_dir = temp.path().join("profile");
        let profile = ActiveProfile {
            id: "core-runtime-test".to_string(),
            name: "Core Runtime Test".to_string(),
            base_data_dir: data_dir.clone(),
            data_dir: data_dir.clone(),
            keychain_scope: crate::keychain::KeychainScope::Default,
            is_default_storage: false,
            is_custom_dir: true,
        };
        let events: Arc<dyn AppEventSink> = Arc::new(BroadcastEventSink::new());
        let runtime = CoreRuntime::start(
            profile,
            events,
            CoreRuntimeOptions {
                mode: RuntimeMode::Daemon,
                auto_start_mcp: true,
                initial_foreground: false,
            },
        )
        .unwrap();

        assert!(runtime.start_mcp_host(None).await.unwrap());
        // Auto-starting headless must not mutate the stored desktop setting.
        assert!(
            !runtime.database.mcp_settings().unwrap().enabled,
            "auto_start_mcp must leave stored mcp_settings.enabled false"
        );
        #[cfg(unix)]
        let socket_path = crate::mcp::host::socket_path_from_data_dir(&data_dir);
        #[cfg(unix)]
        assert!(socket_path.exists(), "mcp socket should be bound");
        let lock_error = ProfileLock::acquire(&data_dir).unwrap_err();
        assert!(
            lock_error.contains("daemon"),
            "lock error should name the daemon holder: {lock_error}"
        );

        runtime.shutdown().await;
        #[cfg(unix)]
        assert!(!socket_path.exists(), "shutdown should remove mcp.sock");
        // Calling start_mcp_host after shutdown must not rebind the socket.
        assert!(!runtime.start_mcp_host(None).await.unwrap());
        #[cfg(unix)]
        assert!(!socket_path.exists());
        // WAL sidecar should be empty or absent once checkpoint_on_exit completes.
        let wal_path = data_dir.join("threestrands.sqlite-wal");
        if wal_path.exists() {
            assert_eq!(
                std::fs::metadata(&wal_path).unwrap().len(),
                0,
                "WAL sidecar should be truncated after shutdown"
            );
        }

        drop(runtime);
        let (_database, recovery) =
            crate::db::open_with_recovery(&data_dir.join("threestrands.sqlite"));
        assert!(
            matches!(recovery, crate::db::RecoveryOutcome::Clean),
            "database should reopen cleanly after shutdown"
        );
        assert!(ProfileLock::acquire(&data_dir).is_ok());
    }

    #[tokio::test]
    async fn desktop_runtime_does_not_start_mcp_when_setting_is_off() {
        let temp = crate::test_util::TempDir::named("core-runtime-disabled");
        let data_dir = temp.path().join("profile");
        let profile = ActiveProfile {
            id: "core-runtime-disabled".to_string(),
            name: "Core Runtime Disabled".to_string(),
            base_data_dir: data_dir.clone(),
            data_dir: data_dir.clone(),
            keychain_scope: crate::keychain::KeychainScope::Default,
            is_default_storage: false,
            is_custom_dir: true,
        };
        let events: Arc<dyn AppEventSink> = Arc::new(BroadcastEventSink::new());
        let runtime = CoreRuntime::start(
            profile,
            events,
            CoreRuntimeOptions {
                mode: RuntimeMode::Desktop,
                auto_start_mcp: false,
                initial_foreground: false,
            },
        )
        .unwrap();
        assert!(!runtime.start_mcp_host(None).await.unwrap());
        #[cfg(unix)]
        assert!(!crate::mcp::host::socket_path_from_data_dir(&data_dir).exists());
        runtime.shutdown().await;
    }
}
