use std::{
    collections::{HashMap, HashSet},
    future::Future,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex as StdMutex,
    },
    time::{Duration, Instant},
};

use rand::RngExt;
use tokio::sync::{watch, Mutex, Notify, OwnedSemaphorePermit, RwLock, Semaphore};

use crate::{
    auth::AccountAuth,
    backoff::retry_at,
    db::{Database, DatabaseError, PendingMutation, SentBackfillProgress},
    imap_diagnostics, mail_work,
    mime::{
        normalize, normalized_size, NormalizedMessage, MAX_NORMALIZED_THREAD_BYTES,
        MAX_THREAD_MESSAGES,
    },
    models::{Label, SyncStatus, ThreadMutation},
    provider::{
        InboxWatch, MailFetch, MailMutate, MailSync, ProviderError, ProviderResult, SearchReport,
        SyncCursor,
    },
};

/// Floor used by adaptive polling and by resume/foreground catch-up.
pub const MIN_POLL_INTERVAL: Duration = Duration::from_secs(15);
pub const ACTIVE_POLL_INTERVAL: Duration = Duration::from_secs(30);
/// Coalesce a burst of server notifications into one Inbox check.
const MAIL_CHANGE_DEBOUNCE: Duration = Duration::from_secs(1);
const MAX_POLL_INTERVAL: Duration = Duration::from_secs(300);
/// Retry delay while an account's credentials are unavailable.
const AUTH_UNAVAILABLE_RETRY_INTERVAL: Duration = Duration::from_secs(30);
/// Backoff after a non-retryable poll failure (retryable server errors back
/// off to [`MAX_POLL_INTERVAL`]).
const POLL_FAILURE_RETRY_INTERVAL: Duration = Duration::from_secs(60);
/// Folder maintenance has its own cadence. IDLE does not advance it.
const IMAP_FOLDER_POLL_INTERVAL: Duration = Duration::from_secs(30);
const IMAP_BACKGROUND_FOLDER_INTERVAL: Duration = Duration::from_secs(120);
/// Once the first folder history is downloaded and a round finds nothing new,
/// check folders this often while the app is in the foreground.
const IMAP_STEADY_FOLDER_POLL_INTERVAL: Duration = Duration::from_secs(3 * 60);
/// The same steady-state cadence while the app is in the background.
const IMAP_STEADY_BACKGROUND_FOLDER_INTERVAL: Duration = Duration::from_secs(5 * 60);
/// Fallback Inbox check while the server's notification watch (IDLE) is
/// connected: it only guards against a missed notification, so it is rare.
const IDLE_FALLBACK_POLL_INTERVAL: Duration = Duration::from_secs(5 * 60);
/// Longest wait between folder rounds while consecutive rounds keep failing.
const IMAP_FOLDER_MAX_FAILURE_DELAY: Duration = Duration::from_secs(15 * 60);
/// A stalled folder session releases the shared IMAP command connection.
const IMAP_FOLDER_BATCH_TIMEOUT: Duration = Duration::from_secs(30);
/// Yield through an Inbox burst before resuming folder maintenance.
const IMAP_FOLDER_RESUME_DELAY: Duration = Duration::from_secs(2);
/// Upper bound on pulling peer state before waking a due snooze, so a stalled
/// connector never wedges mail sync.
pub const SNOOZE_REPLICATED_SYNC_TIMEOUT: Duration = Duration::from_secs(10);

/// Accounts that may run background backfill (IMAP folder history, the sent
/// mail scan, periodic reconciliation) at once. One at a time protects the
/// shared mail cache and leaves the rest of the machine to the account the
/// user is looking at.
const BACKGROUND_BACKFILL_CONCURRENCY: usize = 1;
/// Leave CPU and blocking-pool capacity for UI requests during account sync.
const CONCURRENT_SYNC_JOBS: usize = 2;

/// How often the background poll loop re-derives inbox membership from
/// Gmail's live INBOX listing, independent of history-based incremental
/// sync. History sync can miss a label change reaching us — e.g. Gmail-side
/// propagation lag on a change made outside ThreeStrands — and nothing else
/// self-heals that short of a historyId 404. This is a safety net, not the
/// primary sync path, so it runs rarely.
const RECONCILE_INTERVAL_SECS: i64 = 6 * 60 * 60;
const RECOVERY_BATCH_SIZE: usize = 50;
/// Upper bound on change pages in one incremental round. Change detection
/// holds the account's sync gate and persists nothing until its final page,
/// so a provider that never stops paging would otherwise stall the account
/// (and every manual refresh queued behind it) indefinitely. Far above any
/// real backlog; exceeding it falls back to a full resynchronization.
const MAX_INCREMENTAL_SYNC_PAGES: usize = 1_000;
// Fetch enough of Gmail's ranked result set to fill the first local page,
// while keeping a broad query from blocking the UI on hundreds of sequential
// `threads.get` calls (each one is deliberately paced for Gmail quota).
const REMOTE_SEARCH_SCAN_LIMIT: usize = 50;
/// Sent mail the address book learns from. The initial sync lists only the
/// inbox, so without this, people you wrote to in threads that were already
/// archived never become contacts. Trash and spam are left out.
const SENT_BACKFILL_QUERY: &str = "in:sent -in:trash -in:spam";
/// Newest sent threads scanned before the backfill stops for good.
pub const MAX_SENT_BACKFILL_THREADS: usize = 5_000;
/// Thread fetches per backfill step. Each step holds the account's sync gate,
/// so it stays short enough not to stall a manual refresh queued behind it.
const SENT_BACKFILL_FETCHES_PER_STEP: usize = 25;
/// Backfill steps per poll; the gate is released between steps.
const SENT_BACKFILL_STEPS_PER_POLL: usize = 4;

fn database_provider_error(error: DatabaseError) -> ProviderError {
    ProviderError::Other(error.to_string())
}

async fn sync_database<T: Send + 'static>(
    database: &Arc<Database>,
    account: &str,
    work: impl FnOnce(&Database, &str) -> crate::db::DbResult<T> + Send + 'static,
) -> ProviderResult<T> {
    let database = database.clone();
    let account = account.to_owned();
    mail_work::run(move || work(&database, &account).map_err(database_provider_error)).await
}

/// Runs `work` on a blocking thread so that waiting for the database writer
/// never stalls an async worker.
async fn database_blocking<T: Send + 'static>(
    database: &Arc<Database>,
    work: impl FnOnce(&Database) -> crate::db::DbResult<T> + Send + 'static,
) -> crate::db::DbResult<T> {
    let database = database.clone();
    match tokio::task::spawn_blocking(move || work(&database)).await {
        Ok(value) => value,
        Err(error) => match error.try_into_panic() {
            Ok(panic) => std::panic::resume_unwind(panic),
            Err(_) => Err(DatabaseError::TaskCancelled),
        },
    }
}

/// [`database_blocking`] for work that fails with a database error, reported
/// as a provider error. Runs under the account's gate scope when there is one.
async fn database_task<T: Send + 'static>(
    database: &Arc<Database>,
    work: impl FnOnce(&Database) -> crate::db::DbResult<T> + Send + 'static,
) -> ProviderResult<T> {
    let database = database.clone();
    mail_work::run(move || work(&database).map_err(database_provider_error)).await
}

type SyncActivityListener = Arc<dyn Fn(&str, bool) + Send + Sync>;
type MailChangedListener = Arc<dyn Fn(&MailChanged) + Send + Sync>;
type LabelsChangedListener = Arc<dyn Fn(&str) + Send + Sync>;

/// What a committed sync changed, so the UI can refresh only the mailbox
/// that is actually on screen. Inbox checks that cannot tell views apart
/// (Gmail history, an IMAP inbox poll) set every flag.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MailChanged {
    pub account_id: String,
    pub inbox: bool,
    pub sent: bool,
    pub trash: bool,
    pub all_mail: bool,
    pub snoozed: bool,
}

impl MailChanged {
    pub fn account_wide(account_id: impl Into<String>) -> Self {
        Self {
            account_id: account_id.into(),
            inbox: true,
            sent: true,
            trash: true,
            all_mail: true,
            snoozed: true,
        }
    }

    /// One explicit flag set for a single account, for a writer that knows
    /// which mailbox views its change touches. MCP organize tools use this
    /// so the app's refresh matches the tool that ran.
    pub fn mailbox_change(
        account_id: impl Into<String>,
        inbox: bool,
        sent: bool,
        trash: bool,
        all_mail: bool,
        snoozed: bool,
    ) -> Self {
        Self {
            account_id: account_id.into(),
            inbox,
            sent,
            trash,
            all_mail,
            snoozed,
        }
    }

    /// A snooze waking up returns the conversation to the Inbox.
    pub fn waking_snooze(account_id: impl Into<String>) -> Self {
        Self {
            account_id: account_id.into(),
            inbox: true,
            sent: false,
            trash: false,
            all_mail: true,
            snoozed: true,
        }
    }

    fn from_round(account_id: String, round: &FolderRound) -> Self {
        Self {
            account_id,
            inbox: round.inbox,
            sent: round.sent,
            trash: round.trash,
            all_mail: round.all_mail,
            snoozed: round.snoozed,
        }
    }

    fn affects_listing(&self) -> bool {
        self.inbox || self.sent || self.trash || self.all_mail || self.snoozed
    }
}

/// One IMAP folder batch: which visible mailboxes gained or lost threads.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FolderRound {
    pub changed: bool,
    pub inbox: bool,
    pub sent: bool,
    pub trash: bool,
    pub all_mail: bool,
    pub snoozed: bool,
}

struct IncrementalSync {
    changed: bool,
    views: crate::db::MailViewFlags,
}

/// Which accounts are checking their provider for mail right now, shared by
/// every account's [`SyncService`]. The listener hears each account's first
/// sync starting and its last one finishing, so the UI can show that mail is
/// being checked whether the polling loop or a manual refresh started it.
#[derive(Clone)]
pub struct SyncActivity {
    active: Arc<StdMutex<HashMap<String, usize>>>,
    listener: Option<SyncActivityListener>,
    /// Held for the length of one background backfill step.
    backfill_slots: Arc<Semaphore>,
    blocking_slots: Arc<Semaphore>,
    /// How many user-initiated actions (opening a thread, searching,
    /// sending, refreshing) are running. Background backfill waits for zero.
    user_work: Arc<watch::Sender<usize>>,
}

impl Default for SyncActivity {
    fn default() -> Self {
        Self {
            active: Arc::default(),
            listener: None,
            backfill_slots: Arc::new(Semaphore::new(BACKGROUND_BACKFILL_CONCURRENCY)),
            blocking_slots: Arc::new(Semaphore::new(CONCURRENT_SYNC_JOBS)),
            user_work: Arc::new(watch::Sender::new(0)),
        }
    }
}

impl SyncActivity {
    pub fn with_listener(listener: impl Fn(&str, bool) + Send + Sync + 'static) -> Self {
        Self {
            listener: Some(Arc::new(listener)),
            ..Self::default()
        }
    }

    /// Accounts with a sync in progress, sorted, for a UI that mounts after
    /// a sync already announced its start.
    pub fn active_accounts(&self) -> Vec<String> {
        let mut accounts = self
            .active
            .lock()
            .map(|active| active.keys().cloned().collect::<Vec<_>>())
            .unwrap_or_default();
        accounts.sort();
        accounts
    }

    /// Marks `account_id` as syncing until the returned guard drops, which
    /// also covers a run that account retirement cancels mid-flight.
    fn begin(&self, account_id: &str) -> SyncActivityGuard {
        let started = self.active.lock().is_ok_and(|mut active| {
            let runs = active.entry(account_id.to_string()).or_default();
            *runs += 1;
            *runs == 1
        });
        if started {
            self.notify(account_id, true);
        }
        SyncActivityGuard {
            activity: self.clone(),
            account_id: account_id.to_string(),
        }
    }

    fn end(&self, account_id: &str) {
        let finished = self.active.lock().is_ok_and(|mut active| {
            let Some(runs) = active.get_mut(account_id) else {
                return false;
            };
            *runs -= 1;
            if *runs > 0 {
                return false;
            }
            active.remove(account_id);
            true
        });
        if finished {
            self.notify(account_id, false);
        }
    }

    fn notify(&self, account_id: &str, active: bool) {
        if let Some(listener) = &self.listener {
            listener(account_id, active);
        }
    }

    /// Marks a user-initiated action as running until the returned guard
    /// drops. Background backfill starts no new step meanwhile, so opening a
    /// thread, searching, sending, or refreshing is not slowed by history
    /// import.
    pub fn user_work(&self) -> UserWorkGuard {
        self.user_work.send_modify(|running| *running += 1);
        UserWorkGuard(self.user_work.clone())
    }

    /// Returns once no user-initiated action is running.
    pub async fn wait_for_user_idle(&self) {
        let mut running = self.user_work.subscribe();
        // The sender lives in `self`, so the wait cannot fail.
        let _ = running.wait_for(|running| *running == 0).await;
    }

    /// Waits for the global background-backfill slot, yielding to any
    /// user-initiated action first. At most
    /// [`BACKGROUND_BACKFILL_CONCURRENCY`] accounts backfill at a time.
    async fn background_slot(&self) -> OwnedSemaphorePermit {
        loop {
            self.wait_for_user_idle().await;
            let slot = self
                .backfill_slots
                .clone()
                .acquire_owned()
                .await
                .expect("backfill semaphore is never closed");
            // A user action may have started while this waited for the slot.
            if *self.user_work.borrow() == 0 {
                return slot;
            }
        }
    }
}

/// Keeps background backfill paused while a user-initiated action runs; see
/// [`SyncActivity::user_work`].
pub struct UserWorkGuard(Arc<watch::Sender<usize>>);

impl Drop for UserWorkGuard {
    fn drop(&mut self) {
        self.0
            .send_modify(|running| *running = running.saturating_sub(1));
    }
}

struct SyncActivityGuard {
    activity: SyncActivity,
    account_id: String,
}

impl Drop for SyncActivityGuard {
    fn drop(&mut self) {
        self.activity.end(&self.account_id);
    }
}

type InboxResult = ProviderResult<bool>;
type InboxFlight = watch::Receiver<Option<InboxResult>>;

#[derive(Clone)]
pub struct SyncService {
    database: Arc<Database>,
    auth: AccountAuth,
    gate: Arc<Mutex<()>>,
    /// Read-locked by gate-free local DB operations (such as IMAP `list_labels`)
    /// and write-locked by [`Self::retire`], so account removal waits for any
    /// in-flight cache write without blocking local reads behind sync's `gate`.
    local_ops: Arc<RwLock<()>>,
    /// Set while the account is being removed; see [`Self::retire`]. Shared
    /// by every clone, so it reaches runs started outside the polling loop.
    retired: Arc<watch::Sender<bool>>,
    last_attempt: Arc<StdMutex<Option<Instant>>>,
    /// Until when catch-ups leave the account alone, because the server
    /// refused its last sync with a rate limit or server error. Matches the
    /// polling loop's backoff for that failure.
    backoff_until: Arc<StdMutex<Option<Instant>>>,
    activity: SyncActivity,
    foreground: Arc<watch::Sender<bool>>,
    inbox_changed: Arc<Notify>,
    inbox_hints: Arc<AtomicU64>,
    /// True while the server notification watch (IDLE) is established.
    idle_active: Arc<watch::Sender<bool>>,
    inbox_flight: Arc<watch::Sender<Option<InboxFlight>>>,
    folders_ready: Arc<Notify>,
    folders_requested: Arc<Notify>,
    /// Ends this account's staggered startup wait early; see
    /// [`Self::prioritize`].
    start_promoted: Arc<Notify>,
    on_synced: Option<MailChangedListener>,
    on_labels_changed: Option<LabelsChangedListener>,
    replicated_sync: Option<crate::replicated_sync::ReplicatedSync>,
}

/// Returned by a sync attempt on an account that is being removed.
pub const ACCOUNT_REMOVED: &str = "This account was removed";

pub fn should_skip_stale_sync(
    last_attempt: Option<Instant>,
    now: Instant,
    min_age: Duration,
) -> bool {
    last_attempt.is_some_and(|attempt| now.saturating_duration_since(attempt) < min_age)
}

impl SyncService {
    pub fn new(database: Arc<Database>, auth: AccountAuth) -> Self {
        Self {
            database,
            auth,
            gate: Arc::new(Mutex::new(())),
            local_ops: Arc::new(RwLock::new(())),
            retired: Arc::new(watch::Sender::new(false)),
            last_attempt: Arc::new(StdMutex::new(None)),
            backoff_until: Arc::new(StdMutex::new(None)),
            activity: SyncActivity::default(),
            foreground: Arc::new(watch::Sender::new(false)),
            inbox_changed: Arc::new(Notify::new()),
            inbox_hints: Arc::default(),
            idle_active: Arc::new(watch::Sender::new(false)),
            inbox_flight: Arc::new(watch::Sender::new(None)),
            folders_ready: Arc::new(Notify::new()),
            folders_requested: Arc::new(Notify::new()),
            start_promoted: Arc::new(Notify::new()),
            on_synced: None,
            on_labels_changed: None,
            replicated_sync: None,
        }
    }

    /// Supplies the replicated-sync engine so due snooze wakes pull peer
    /// state before unarchiving and push returned states promptly.
    pub fn with_replicated_sync(
        mut self,
        replicated_sync: crate::replicated_sync::ReplicatedSync,
    ) -> Self {
        self.replicated_sync = Some(replicated_sync);
        self
    }

    /// Reports this account's syncs to the app-wide `activity` registry.
    pub fn with_activity(mut self, activity: SyncActivity) -> Self {
        self.activity = activity;
        self
    }

    pub fn with_sync_listener(
        mut self,
        listener: impl Fn(&MailChanged) + Send + Sync + 'static,
    ) -> Self {
        self.on_synced = Some(Arc::new(listener));
        self
    }

    pub fn with_labels_listener(mut self, listener: impl Fn(&str) + Send + Sync + 'static) -> Self {
        self.on_labels_changed = Some(Arc::new(listener));
        self
    }

    fn notify_synced(&self) {
        self.notify_changed(&MailChanged::account_wide(self.account_id()));
    }

    fn notify_changed(&self, change: &MailChanged) {
        if let Some(listener) = &self.on_synced {
            listener(change);
        }
    }

    /// Takes the provider's label flag after a sync, whether or not it
    /// succeeded: a catalog committed before an error must not be lost. A
    /// provider that does not track label changes refreshes after every sync.
    fn notify_labels_if_changed(&self, provider: &(impl MailSync + ?Sized)) {
        if provider.take_labels_changed() != Some(false) {
            self.notify_labels_changed();
        }
    }

    fn notify_labels_changed(&self) {
        if let Some(listener) = &self.on_labels_changed {
            let account_id = self.account_id();
            listener(&account_id);
        }
    }

    /// Waits out `delay` before this account starts, unless it is
    /// [prioritized](Self::prioritize) first, which ends the wait at once.
    pub async fn wait_for_staggered_start(&self, delay: Duration) {
        if delay.is_zero() {
            return;
        }
        tokio::select! {
            _ = tokio::time::sleep(delay) => {},
            _ = self.start_promoted.notified() => {},
        }
    }

    /// The user is looking at this account: if its staggered startup is
    /// still waiting, start it now. A no-op once it has started.
    pub fn prioritize(&self) {
        self.start_promoted.notify_one();
    }

    /// Window focus controls polling cadence for every connected account.
    pub fn set_foreground(&self, foreground: bool) {
        self.foreground.send_if_modified(|current| {
            if *current == foreground {
                return false;
            }
            *current = foreground;
            true
        });
    }

    /// Runs `work` holding the account's sync gate, unless the account is
    /// retired: then it returns `None` without starting, or drops `work` at
    /// its next await if retirement arrives mid-run. Blocking jobs retain
    /// the account gate until they finish, including after cancellation.
    async fn exclusive<T>(&self, work: impl Future<Output = T>) -> Option<T> {
        let mut retired = self.retired.subscribe();
        tokio::select! {
            _ = retired.wait_for(|retired| *retired) => None,
            result = async {
                let guard = self.gate.clone().lock_owned().await;
                if *self.retired.borrow() {
                    return None;
                }
                // Every provider built inside `work` reads the credential
                // cache; fill it here so that never falls back to a
                // synchronous keychain read on this worker.
                self.auth.prime().await;
                Some(mail_work::with_account_gate(guard, self.activity.blocking_slots.clone(), work).await)
            } => result,
        }
    }

    /// Stops sync work for this account across every clone of the service,
    /// and returns once no run is in progress. Account removal calls this
    /// before purging local data, so a run that was waiting on the provider
    /// cannot write the account's threads or cursor back afterwards.
    pub async fn retire(&self) {
        self.retired.send_replace(true);
        let _guard = self.gate.lock().await;
        let _local = self.local_ops.write().await;
    }

    /// Undoes [`Self::retire`] when removal fails and the account stays.
    pub fn resume(&self) {
        self.retired.send_replace(false);
    }

    /// Warms this account's credential cache on a blocking thread. A no-op
    /// once warm and for Gmail.
    pub async fn prime_auth(&self) {
        self.auth.prime().await;
    }

    /// Whether this service's account currently has usable Google credentials.
    ///
    /// Async so an IMAP account's keychain read is done on a blocking thread
    /// (see [`AccountAuth::prime`]) rather than on an async worker.
    pub async fn is_connected(&self) -> bool {
        self.auth.prime().await;
        if !self.auth.available() {
            return false;
        }
        let account = self.account_id();
        database_blocking(&self.database, move |db| {
            Ok(!db.account_needs_reauth(&account).unwrap_or(false))
        })
        .await
        .unwrap_or(false)
    }

    /// The local key for this account's cursor/threads/mutations rows. Reads
    /// through to `auth`'s live keychain key, so it stays correct across a
    /// rekey (e.g. the primary account resolving its real address after
    /// startup) without this service needing to be reconstructed.
    pub fn account_id(&self) -> String {
        self.auth.key()
    }

    /// An archived task link can outlive the local mail cache. The caller
    /// has already verified that this is a conversation reserved by conversion.
    pub async fn recover_converted_gmail_thread(&self, thread: &str) -> ProviderResult<()> {
        self.exclusive(async {
            let account = self.account_id();
            let provider = self.auth.provider(&self.database)?;
            provider.prepare_snoozed_thread(thread, &[]).await?;
            ingest_threads(
                &self.database,
                &account,
                provider.as_ref(),
                vec![thread.to_string()],
            )
            .await
        })
        .await
        .ok_or_else(|| {
            ProviderError::InvalidOperation(
                "The mail connection changed. Try opening the conversation again.".into(),
            )
        })?
    }

    pub async fn sync(&self) -> Result<SyncStatus, String> {
        let _user = self.activity.user_work();
        let status = self
            .sync_provider(false)
            .await
            .map_err(|error| error.to_string())?;
        if matches!(self.auth, AccountAuth::Imap(_)) {
            // Refresh in a folder also asks for a background visit.
            self.folders_requested.notify_one();
        }
        Ok(status)
    }

    pub async fn sync_if_stale(&self) -> Result<SyncStatus, String> {
        let _user = self.activity.user_work();
        self.sync_provider(true)
            .await
            .map_err(|error| error.to_string())
    }

    async fn sync_provider(&self, catch_up: bool) -> ProviderResult<SyncStatus> {
        let service = self.clone();
        self.share_inbox_check(catch_up, async move { service.run_inbox_check().await })
            .await?;
        sync_database(&self.database, &self.account_id(), Database::sync_status).await
    }

    /// All callers for the same account await one check. The task owns the
    /// flight so closing a view cannot cancel the check for other callers.
    async fn share_inbox_check(
        &self,
        catch_up: bool,
        check: impl Future<Output = InboxResult> + Send + 'static,
    ) -> InboxResult {
        let mut flight = None;
        let mut sender = None;
        self.inbox_flight.send_if_modified(|active| {
            if let Some(current) = active
                .as_ref()
                .filter(|current| current.has_changed().is_ok())
            {
                flight = Some(current.clone());
                return false;
            }
            let now = Instant::now();
            let last_attempt = self.last_attempt.lock().ok().and_then(|guard| *guard);
            if catch_up
                && (should_skip_stale_sync(last_attempt, now, MIN_POLL_INTERVAL)
                    || self.backing_off(now))
            {
                return false;
            }
            let (tx, rx) = watch::channel(None);
            flight = Some(rx.clone());
            *active = Some(rx);
            sender = Some(tx);
            true
        });
        let Some(mut flight) = flight else {
            return Ok(false);
        };
        if let Some(sender) = sender {
            let active = self.inbox_flight.clone();
            let folders_ready =
                matches!(self.auth, AccountAuth::Imap(_)).then(|| self.folders_ready.clone());
            tokio::spawn(async move {
                let result = check.await;
                let succeeded = result.is_ok();
                active.send_modify(|slot| {
                    *slot = None;
                    sender.send_replace(Some(result));
                });
                if succeeded {
                    if let Some(ready) = folders_ready {
                        ready.notify_one();
                    }
                }
            });
        }
        let result = flight
            .wait_for(Option::is_some)
            .await
            .map_err(|_| ProviderError::Other("The Inbox check stopped unexpectedly".into()))?;
        result.as_ref().expect("a result was published").clone()
    }

    async fn run_inbox_check(&self) -> InboxResult {
        self.exclusive(async {
            let account_id = self.account_id();
            let pending_before = sync_database(&self.database, &account_id, Database::sync_status)
                .await?
                .pending_mutations;
            let provider = self.auth.provider(&self.database)?;
            let _activity = self.activity.begin(&account_id);
            let hints_before = self.inbox_hints.load(Ordering::Relaxed);
            let work = sync_with_scope(
                &self.database,
                &account_id,
                provider.as_ref(),
                SyncScope::Inbox,
                self.replicated_sync.as_ref(),
            );
            let trace = matches!(self.auth, AccountAuth::Imap(_))
                .then(|| imap_diagnostics::Run::new(account_id.clone(), "inbox"));
            let result = match &trace {
                Some(trace) => trace.scope(work).await,
                None => work.await,
            };
            self.notify_labels_if_changed(provider.as_ref());
            if let Ok(mut last_attempt) = self.last_attempt.lock() {
                *last_attempt = Some(Instant::now());
            }
            self.record_backoff(&result, Instant::now());
            match result {
                Ok(changed) => {
                    // A notification that arrived after this check started
                    // may have been consumed by a poll that joined it. Give
                    // that notification a fresh check after this one ends.
                    if self.inbox_hints.load(Ordering::Relaxed) != hints_before {
                        self.inbox_changed.notify_one();
                    }
                    let status =
                        sync_database(&self.database, &account_id, Database::sync_status).await?;
                    let notify_inbox =
                        mail_changed(changed, status.pending_mutations, pending_before);
                    if let Some(trace) = &trace {
                        trace.finish("ok", notify_inbox, log::Level::Info);
                    }
                    if notify_inbox {
                        self.notify_synced();
                    }
                    Ok(changed)
                }
                Err(error) => {
                    if let Some(trace) = &trace {
                        trace.finish("error", false, log::Level::Warn);
                    }
                    let detail = error.to_string();
                    sync_database(&self.database, &account_id, move |db, account| {
                        db.fail_sync(account, &detail)
                    })
                    .await?;
                    Err(error)
                }
            }
        })
        .await
        .unwrap_or_else(|| Err(ProviderError::Other(ACCOUNT_REMOVED.into())))
    }

    /// A rate-limited or failing server is left alone by catch-ups for the
    /// polling loop's backoff; any other outcome ends the backoff.
    fn record_backoff<T>(&self, result: &ProviderResult<T>, now: Instant) {
        if let Ok(mut backoff_until) = self.backoff_until.lock() {
            *backoff_until = matches!(result, Err(ProviderError::RetryableServer(_)))
                .then(|| now + MAX_POLL_INTERVAL);
        }
    }

    /// A folder round the server throttled makes the Inbox poll and catch-ups
    /// stand off too. Unlike [`Self::record_backoff`] this never clears or
    /// shortens a backoff: a successful folder round says nothing about the
    /// Inbox poll's.
    fn extend_backoff(&self, error: &ProviderError, now: Instant) {
        if !matches!(error, ProviderError::RetryableServer(_)) {
            return;
        }
        if let Ok(mut backoff_until) = self.backoff_until.lock() {
            let until = now + MAX_POLL_INTERVAL;
            *backoff_until = Some(backoff_until.map_or(until, |current| current.max(until)));
        }
    }

    fn backing_off(&self, now: Instant) -> bool {
        self.backoff_until
            .lock()
            .ok()
            .and_then(|guard| *guard)
            .is_some_and(|until| now < until)
    }

    pub async fn flush_pending(&self) -> Result<SyncStatus, String> {
        let _user = self.activity.user_work();
        let account_id = self.account_id();
        if self
            .sync_status_off_worker(&account_id)
            .await?
            .pending_mutations
            == 0
        {
            return self.sync_status_off_worker(&account_id).await;
        }
        self.auth.prime().await;
        if !self.auth.available() {
            return self.sync_status_off_worker(&account_id).await;
        }
        let flushed = self
            .exclusive(async {
                let provider = self.auth.provider(&self.database)?;
                flush_pending_with(&self.database, &account_id, provider.as_ref()).await
            })
            .await
            .ok_or_else(|| ACCOUNT_REMOVED.to_string())?;
        if let Err(error) = flushed {
            let message = error.to_string();
            let (account, text) = (account_id.clone(), message.clone());
            database_blocking(&self.database, move |db| db.fail_sync(&account, &text)).await?;
            return Err(message);
        }
        self.sync_status_off_worker(&account_id).await
    }

    async fn sync_status_off_worker(&self, account_id: &str) -> Result<SyncStatus, String> {
        let account = account_id.to_owned();
        Ok(database_blocking(&self.database, move |db| db.sync_status(&account)).await?)
    }

    /// Imports server-side search hits absent from the local cache. Existing
    /// local threads are deliberately skipped so an archived search does not
    /// turn into a costly refresh of every ordinary inbox match.
    ///
    /// Returns the provider's [`SearchReport`] (Phase 5 run 5) so the command
    /// can word the UI. A no-op early return (empty query, offline, or a
    /// provider that cannot search the server) reports `Complete`: there is
    /// nothing to caveat.
    pub async fn backfill_search(&self, query: &str) -> Result<SearchReport, String> {
        if query.trim().is_empty() || !self.is_connected().await {
            return Ok(SearchReport::not_searched());
        }
        let _user = self.activity.user_work();
        self.exclusive(async {
            let account_id = self.account_id();
            let provider = self
                .auth
                .provider(&self.database)
                .map_err(|error| error.to_string())?;
            // Local search still works without this; a provider that cannot
            // look past the local index simply has nothing to contribute, so
            // asking is a guaranteed round trip to an error.
            if !provider.capabilities().server_search {
                return Ok(SearchReport::not_searched());
            }
            search_and_ingest_missing(
                &self.database,
                &account_id,
                provider.as_ref(),
                query,
                REMOTE_SEARCH_SCAN_LIMIT,
            )
            .await
            .map_err(|error| error.to_string())
        })
        .await
        .unwrap_or_else(|| Ok(SearchReport::not_searched()))
    }

    pub async fn list_labels(&self) -> Result<Vec<Label>, String> {
        if matches!(self.auth, AccountAuth::Imap(_)) {
            if *self.retired.borrow() {
                return Err(ACCOUNT_REMOVED.to_string());
            }
            let guard = self.local_ops.clone().read_owned().await;
            if *self.retired.borrow() {
                return Err(ACCOUNT_REMOVED.to_string());
            }
            let database = self.database.clone();
            let account_id = self.account_id();
            return tokio::task::spawn_blocking(move || {
                let _guard = guard;
                let labels = crate::provider::imap::list_labels_from_db(&database, &account_id)
                    .map_err(|error| error.to_string())?;
                crate::db::cache_label_listing(&database, &account_id, &labels);
                Ok(labels)
            })
            .await
            .map_err(|error| format!("Label listing task stopped unexpectedly: {error}"))?;
        }
        self.exclusive(async {
            let labels = self
                .auth
                .provider(&self.database)
                .map_err(|error| error.to_string())?
                .list_labels()
                .await
                .map_err(|error| error.to_string())?;
            crate::db::cache_label_listing(&self.database, &self.account_id(), &labels);
            Ok(labels)
        })
        .await
        .ok_or_else(|| ACCOUNT_REMOVED.to_string())?
    }

    pub async fn create_label(&self, name: &str, folder: bool) -> Result<Label, String> {
        validate_label_name(name)?;
        let label = self
            .exclusive(async {
                let provider = self
                    .auth
                    .provider(&self.database)
                    .map_err(|error| error.to_string())?;
                let label = if folder {
                    provider.create_folder(name).await
                } else {
                    provider.create_label(name).await
                }
                .map_err(|error| error.to_string())?;
                self.cache_label_change(&label);
                Ok::<_, String>(label)
            })
            .await
            .ok_or_else(|| ACCOUNT_REMOVED.to_string())??;
        self.notify_labels_changed();
        Ok(label)
    }

    pub async fn update_label(&self, id: &str, name: &str) -> Result<Label, String> {
        validate_label_name(name)?;
        let label = self
            .exclusive(async {
                let label = self
                    .auth
                    .provider(&self.database)
                    .map_err(|error| error.to_string())?
                    .update_label(id, name)
                    .await
                    .map_err(|error| error.to_string())?;
                self.cache_label_change(&label);
                Ok::<_, String>(label)
            })
            .await
            .ok_or_else(|| ACCOUNT_REMOVED.to_string())??;
        self.notify_labels_changed();
        Ok(label)
    }

    pub async fn delete_label(&self, id: &str) -> Result<(), String> {
        self.exclusive(async {
            self.auth
                .provider(&self.database)
                .map_err(|error| error.to_string())?
                .delete_label(id)
                .await
                .map_err(|error| error.to_string())?;
            let (account, label) = (self.account_id(), id.to_owned());
            if let Err(error) = database_blocking(&self.database, move |db| {
                db.delete_account_label(&account, &label)
            })
            .await
            {
                log::warn!("label cache: could not drop deleted label {id}: {error}");
            }
            Ok::<_, String>(())
        })
        .await
        .ok_or_else(|| ACCOUNT_REMOVED.to_string())??;
        self.notify_labels_changed();
        Ok(())
    }

    /// Best-effort write-through after a successful provider create/update:
    /// refresh this label's row in the local catalog cache (run 2b-1). A
    /// failure is logged and swallowed, never failing the user's action.
    fn cache_label_change(&self, label: &Label) {
        if let Err(error) = self
            .database
            .upsert_account_label(&self.account_id(), label)
        {
            log::warn!("label cache: could not cache label {}: {error}", label.id);
        }
    }

    /// Syncs once right away when `sync_immediately`, then polls the
    /// provider forever with adaptive backoff. After any sync that changed what the
    /// UI shows, including the startup one, calls `on_synced` with the
    /// account's id, so callers (e.g. the frontend's thread list and
    /// per-account unread badges) can refresh state that this account just
    /// changed without waiting for the user to switch to it. A poll that
    /// found nothing new, which is most of them, stays silent so the UI
    /// doesn't reload its lists and counts every interval.
    pub async fn polling_loop(self, sync_immediately: bool) {
        let mut retired = self.retired.subscribe();
        let mut sync_immediately = sync_immediately;
        loop {
            // Retirement cancels both connections. A failed removal/reconnect can
            // resume the same service, so keep its task alive until it is aborted.
            if retired.wait_for(|retired| !*retired).await.is_err() {
                return;
            }
            tokio::select! {
                biased;
                _ = retired.wait_for(|retired| *retired) => {},
                _ = self.watch_inbox_loop() => {},
                _ = self.poll_loop(sync_immediately) => {},
                _ = self.imap_folder_loop() => {},
            }
            sync_immediately = true;
        }
    }

    async fn watch_inbox_loop(&self) {
        retry_mail_watch(
            || async {
                if !self.is_connected().await {
                    return Ok(());
                }
                let result = match self.auth.provider(&self.database) {
                    Ok(provider) => {
                        watch_with_idle_flag(
                            &self.idle_active,
                            &self.inbox_changed,
                            &self.inbox_hints,
                            |watch| async move { provider.watch_inbox(watch).await },
                        )
                        .await
                    }
                    Err(error) => Err(error),
                };
                pause_for_permanent_auth_failure(&self.database, &self.account_id(), result).await
            },
            |result| {
                // IDLE only supplies hints; ordinary polling remains available.
                if let Err(error) = result {
                    log::debug!("mail notification watch unavailable: {error}");
                }
            },
        )
        .await;
    }

    async fn poll_loop(&self, sync_immediately: bool) {
        let mut delay = if *self.foreground.borrow() {
            ACTIVE_POLL_INTERVAL
        } else {
            MIN_POLL_INTERVAL
        };
        let mut allow_notifications = true;
        if sync_immediately {
            if self.is_connected().await {
                (delay, allow_notifications) = self.poll_once(MIN_POLL_INTERVAL).await;
            } else if let AccountAuth::Imap(credential) = &self.auth {
                if !credential.available() {
                    let reason = credential.read_failure().map_or_else(
                        || "no reason recorded".to_string(),
                        |failure| failure.message,
                    );
                    log::warn!(
                        "IMAP sync for {} skipped at startup: saved password unavailable: {reason}",
                        self.account_id()
                    );
                    self.report_unavailable_password(credential).await;
                }
            }
        }
        loop {
            // Jitter avoids multiple accounts/instances recovering from the
            // same outage and retrying in lockstep; `next_poll_delay` itself
            // stays deterministic so its unit tests aren't flaky.
            let jitter = Duration::from_millis(rand::rng().random_range(0..250));
            delay = wait_for_next_poll(
                &self.foreground,
                &self.idle_active,
                &self.inbox_changed,
                allow_notifications,
                delay,
                jitter,
            )
            .await;
            self.auth.prime().await;
            if !self.auth.available() {
                if let AccountAuth::Imap(credential) = &self.auth {
                    self.report_unavailable_password(credential).await;
                }
                delay = AUTH_UNAVAILABLE_RETRY_INTERVAL;
                allow_notifications = false;
                continue;
            }
            (delay, allow_notifications) = self.poll_once(delay).await;
            if !matches!(self.auth, AccountAuth::Imap(_)) {
                // IMAP covers Sent and reconciles cached folders in its own worker.
                self.reconcile_if_due().await;
                self.backfill_sent_if_pending().await;
            }
        }
    }

    /// Tells the user why an IMAP account cannot sync because its saved
    /// password could not be read. A missing keychain entry is final, so the
    /// account needs reconnecting. Any other failure (a locked keychain) may
    /// clear by itself: it is shown as a sync error and retried.
    async fn report_unavailable_password(&self, credential: &crate::auth::ImapCredential) {
        let Some(failure) = credential.read_failure() else {
            return;
        };
        let account = self.account_id();
        let credential = credential.clone();
        let outcome = database_blocking(&self.database, move |db| -> crate::db::DbResult<()> {
            if failure.missing {
                // A save or Reconnect since the read makes the failure stale.
                if !credential.read_failure_is_current(&failure)
                    || db.account_needs_reauth(&account)?
                {
                    return Ok(());
                }
                return db.mark_account_needs_reauth(&account, MISSING_IMAP_PASSWORD_REASON);
            }
            let message = format!(
                "Couldn't read the saved password from the keychain: {}",
                failure.message
            );
            if db.sync_status(&account)?.error.as_deref() != Some(message.as_str()) {
                db.fail_sync(&account, &message)?;
            }
            Ok(())
        })
        .await;
        if let Err(error) = outcome {
            log::warn!(
                "could not record the unavailable IMAP password for {}: {error}",
                self.account_id()
            );
        }
    }

    /// One Inbox check. Reports the next delay and whether IDLE may shorten it.
    async fn poll_once(&self, delay: Duration) -> (Duration, bool) {
        let before = sync_database(&self.database, &self.account_id(), Database::sync_status)
            .await
            .map(|status| status.pending_mutations)
            .unwrap_or_default();
        let result = self.sync_provider(false).await;
        let allow_notifications = result.is_ok();
        (
            next_poll_delay(
                delay,
                before,
                result,
                *self.foreground.borrow(),
                *self.idle_active.borrow(),
            ),
            allow_notifications,
        )
    }

    async fn imap_folder_loop(&self) {
        if !matches!(self.auth, AccountAuth::Imap(_)) {
            std::future::pending::<()>().await;
        }
        // Publish the first Inbox result before even opening a folder session.
        self.folders_ready.notified().await;
        tokio::time::sleep(IMAP_FOLDER_RESUME_DELAY).await;
        // Slow down only once history is downloaded and a round found nothing.
        let mut steady = false;
        // Consecutive failed rounds; a success resets it, an interrupted round
        // leaves it alone.
        let mut failures: u32 = 0;
        loop {
            if self.is_connected().await && !self.backing_off(Instant::now()) {
                let trace = imap_diagnostics::Run::new(self.account_id(), "folders");
                let result = self
                    .run_interruptible_folders(trace.scope(self.sync_imap_folders()))
                    .await;
                steady = false;
                match result {
                    Some(Ok(Ok(round))) => {
                        failures = 0;
                        let change = MailChanged::from_round(self.account_id(), &round);
                        trace.finish("ok", round.inbox, log::Level::Info);
                        if change.affects_listing() {
                            self.notify_changed(&change);
                        }
                        if !round.changed {
                            steady = self.folder_backfill_finished().await;
                        }
                    }
                    Some(Ok(Err(ProviderError::InvalidCursor))) => {
                        trace.finish("invalid_cursor", false, log::Level::Warn);
                        // The next Inbox check handles recovery of the common cursor.
                        self.inbox_changed.notify_one();
                    }
                    Some(Ok(Err(error))) => {
                        trace.finish("error", false, log::Level::Warn);
                        log::warn!("IMAP folder sync for {} failed: {error}", self.account_id());
                        failures = failures.saturating_add(1);
                        self.extend_backoff(&error, Instant::now());
                    }
                    Some(Err(_)) => {
                        trace.finish("timeout", false, log::Level::Warn);
                        failures = failures.saturating_add(1);
                    }
                    None => {
                        trace.finish("interrupted", false, log::Level::Info);
                        tokio::time::sleep(IMAP_FOLDER_RESUME_DELAY).await;
                        continue;
                    }
                }
            }
            let mut foreground = self.foreground.subscribe();
            let in_foreground = *foreground.borrow_and_update();
            let delay = imap_folder_delay(in_foreground, steady, failures);
            let explicitly_requested = tokio::select! {
                _ = tokio::time::sleep(delay) => false,
                _ = self.folders_requested.notified() => true,
                // Coming to the foreground runs a round now, even when steady,
                // unless the server is failing: that would hammer it.
                _ = foreground.wait_for(|focused| *focused), if !in_foreground && failures == 0 => false,
            };
            if explicitly_requested {
                tokio::time::sleep(IMAP_FOLDER_RESUME_DELAY).await;
            }
        }
    }

    /// Whether first-time folder history is fully downloaded.
    async fn folder_backfill_finished(&self) -> bool {
        match self.auth.provider(&self.database) {
            Ok(provider) => matches!(provider.folder_backfill_pending().await, Ok(false)),
            Err(_) => false,
        }
    }

    async fn run_interruptible_folders<T>(
        &self,
        work: impl Future<Output = T>,
    ) -> Option<Result<T, tokio::time::error::Elapsed>> {
        let mut inbox = self.inbox_flight.subscribe();
        tokio::select! {
            biased;
            _ = inbox.wait_for(|flight| flight.as_ref().is_some_and(|run| run.has_changed().is_ok())) => None,
            result = async {
                let _slot = self.activity.background_slot().await;
                self.exclusive(tokio::time::timeout(IMAP_FOLDER_BATCH_TIMEOUT, work)).await
            } => result,
        }
    }

    async fn sync_imap_folders(&self) -> ProviderResult<FolderRound> {
        imap_diagnostics::phase("prepare");
        self.auth.prime().await;
        let account = self.account_id();
        let provider = self.auth.provider(&self.database)?;
        let result = sync_folders_with(&self.database, &account, provider.as_ref()).await;
        // Take the flag even when thread ingest failed: the catalog is already
        // committed and nothing would set the flag again.
        self.notify_labels_if_changed(provider.as_ref());
        let round = result?;
        let due = {
            let account = account.clone();
            database_blocking(&self.database, move |db| {
                Ok(db.cursor(&account).ok().flatten().is_some()
                    && db
                        .reconciliation_due(&account, RECONCILE_INTERVAL_SECS)
                        .unwrap_or(false))
            })
            .await
            .unwrap_or(false)
        };
        if due {
            imap_diagnostics::phase("reconcile");
            // Keep the periodic cache consistency check off the Inbox path.
            let _ = reconcile_and_mark(&self.database, &account, provider.as_ref()).await;
        }
        Ok(round)
    }

    /// Advances the one-time sent-mail backfill by a few bounded steps once
    /// the account's initial sync has finished. Failures are swallowed and
    /// retried on a later poll; progress is saved after every step.
    async fn backfill_sent_if_pending(&self) {
        for _ in 0..SENT_BACKFILL_STEPS_PER_POLL {
            let account_id = self.account_id();
            let ready = {
                let account_id = account_id.clone();
                database_blocking(&self.database, move |db| {
                    Ok(!db.account_needs_reauth(&account_id).unwrap_or(true)
                        && db.cursor(&account_id).ok().flatten().is_some()
                        && db.recovery_cursor(&account_id).ok().flatten().is_none())
                })
                .await
                .unwrap_or(false)
            };
            if !ready {
                return;
            }
            // One account backfills at a time, and never while the user waits.
            let _slot = self.activity.background_slot().await;
            let more = self
                .exclusive(async {
                    let Ok(provider) = self.auth.provider(&self.database) else {
                        return false;
                    };
                    if !provider.capabilities().server_search {
                        return false;
                    }
                    backfill_sent_step(&self.database, &account_id, provider.as_ref())
                        .await
                        .unwrap_or(false)
                })
                .await
                .unwrap_or(false);
            if !more {
                return;
            }
        }
    }

    /// Best-effort periodic reconciliation; see [`RECONCILE_INTERVAL_SECS`].
    /// Failures are swallowed and retried on a subsequent poll since this runs
    /// alongside the primary sync path, which already surfaces its own errors.
    async fn reconcile_if_due(&self) {
        let account_id = self.account_id();
        let (skip, due) = {
            let account_id = account_id.clone();
            database_blocking(&self.database, move |db| {
                if db.account_needs_reauth(&account_id).unwrap_or(false) {
                    return Ok((true, false));
                }
                Ok((
                    false,
                    db.reconciliation_due(&account_id, RECONCILE_INTERVAL_SECS)
                        .unwrap_or(false),
                ))
            })
            .await
            .unwrap_or((true, false))
        };
        if skip || !due {
            return;
        }
        let _slot = self.activity.background_slot().await;
        self.exclusive(async {
            let Ok(provider) = self.auth.provider(&self.database) else {
                return;
            };
            let _ = reconcile_and_mark(&self.database, &account_id, provider.as_ref()).await;
        })
        .await;
    }
}

fn mail_changed(changed: bool, pending_after: i64, pending_before: i64) -> bool {
    changed || pending_after != pending_before
}

/// How long the folder loop sleeps between rounds. After `failures`
/// consecutive failed rounds the normal (non-steady) cadence doubles per
/// failure, up to [`IMAP_FOLDER_MAX_FAILURE_DELAY`].
fn imap_folder_delay(foreground: bool, steady: bool, failures: u32) -> Duration {
    if failures > 0 {
        let base = if foreground {
            IMAP_FOLDER_POLL_INTERVAL
        } else {
            IMAP_BACKGROUND_FOLDER_INTERVAL
        };
        // 2^20 times any base already exceeds the cap, and keeps the shift
        // and multiplication from overflowing for any count.
        let factor = 1u32 << failures.min(20);
        return base
            .saturating_mul(factor)
            .min(IMAP_FOLDER_MAX_FAILURE_DELAY);
    }
    match (foreground, steady) {
        (true, false) => IMAP_FOLDER_POLL_INTERVAL,
        (false, false) => IMAP_BACKGROUND_FOLDER_INTERVAL,
        (true, true) => IMAP_STEADY_FOLDER_POLL_INTERVAL,
        (false, true) => IMAP_STEADY_BACKGROUND_FOLDER_INTERVAL,
    }
}

/// Marks IDLE as not established when dropped, including when the watch
/// future is cancelled.
struct IdleActiveGuard(Arc<watch::Sender<bool>>);

impl Drop for IdleActiveGuard {
    fn drop(&mut self) {
        self.0.send_replace(false);
    }
}

/// Runs one notification watch. `idle_started` marks IDLE established and asks
/// for a catch-up Inbox check; `changed` asks for a check. The flag is cleared
/// whenever the watch ends or is cancelled, which brings fallback polling back.
async fn watch_with_idle_flag<F, Fut>(
    idle_active: &Arc<watch::Sender<bool>>,
    inbox_changed: &Arc<Notify>,
    inbox_hints: &Arc<AtomicU64>,
    run: F,
) -> ProviderResult<()>
where
    F: FnOnce(InboxWatch) -> Fut,
    Fut: Future<Output = ProviderResult<()>>,
{
    let _guard = IdleActiveGuard(idle_active.clone());
    let request_check: Arc<dyn Fn() + Send + Sync> = {
        let (signal, hints) = (inbox_changed.clone(), inbox_hints.clone());
        Arc::new(move || {
            hints.fetch_add(1, Ordering::Relaxed);
            signal.notify_one();
        })
    };
    let idle_started: Arc<dyn Fn() + Send + Sync> = {
        let (idle_active, request_check) = (idle_active.clone(), request_check.clone());
        Arc::new(move || {
            idle_active.send_replace(true);
            request_check();
        })
    };
    run(InboxWatch::new(idle_started, request_check)).await
}

/// A dropped notification connection must never spin or stop fallback polling.
/// A watch that stayed healthy for a full backoff period gets a fresh retry budget.
async fn retry_mail_watch<W, F>(mut watch: W, mut finished: impl FnMut(ProviderResult<()>))
where
    W: FnMut() -> F,
    F: Future<Output = ProviderResult<()>>,
{
    let mut retry = MIN_POLL_INTERVAL;
    loop {
        let started = tokio::time::Instant::now();
        finished(watch().await);
        if started.elapsed() >= MAX_POLL_INTERVAL {
            retry = MIN_POLL_INTERVAL;
        }
        tokio::time::sleep(retry).await;
        retry = (retry * 2).min(MAX_POLL_INTERVAL);
    }
}

/// Sleeps out `delay` (plus `jitter`) before the next poll. Coming to the
/// foreground brings the poll to within [`ACTIVE_POLL_INTERVAL`], and an
/// inbox notification to within [`MAIL_CHANGE_DEBOUNCE`], but only after a
/// successful poll: neither bypasses a failed poll's retry or rate-limit
/// backoff. Returns the delay the next backoff step grows from.
async fn wait_for_next_poll(
    foreground: &watch::Sender<bool>,
    idle_active: &watch::Sender<bool>,
    inbox_changed: &Notify,
    last_poll_succeeded: bool,
    mut delay: Duration,
    jitter: Duration,
) -> Duration {
    let mut foreground = foreground.subscribe();
    let mut idle = idle_active.subscribe();
    let mut deadline = tokio::time::Instant::now() + delay + jitter;
    loop {
        tokio::select! {
            _ = tokio::time::sleep_until(deadline) => return delay,
            _ = inbox_changed.notified(), if last_poll_succeeded => {
                deadline = deadline.min(tokio::time::Instant::now() + MAIL_CHANGE_DEBOUNCE + jitter);
            }
            changed = foreground.changed() => {
                // While IDLE is established the long fallback wait stands; the
                // notification watch, not focus, drives timely checks.
                if changed.is_ok() && *foreground.borrow_and_update() && last_poll_succeeded && !*idle.borrow() {
                    delay = ACTIVE_POLL_INTERVAL;
                    deadline = deadline.min(tokio::time::Instant::now() + ACTIVE_POLL_INTERVAL + jitter);
                }
            }
            changed = idle.changed() => {
                // IDLE dropped: the long fallback wait no longer has a watcher
                // behind it, so resume the normal cadence.
                if changed.is_ok() && !*idle.borrow_and_update() && last_poll_succeeded {
                    delay = ACTIVE_POLL_INTERVAL;
                    deadline = deadline.min(tokio::time::Instant::now() + ACTIVE_POLL_INTERVAL + jitter);
                }
            }
        }
    }
}

fn next_poll_delay(
    current: Duration,
    pending_before: i64,
    result: ProviderResult<SyncStatus>,
    foreground: bool,
    idle_active: bool,
) -> Duration {
    match result {
        // Keep the fast 15s cadence only while pending mutations actually made
        // progress (or new ones arrived). Stuck mutations — waiting on retry
        // backoff, an unbound IMAP label, or reauthentication — must not pin
        // full sync polls to every 15s.
        Ok(status) if status.pending_mutations != pending_before => MIN_POLL_INTERVAL,
        // A connected IDLE watch delivers changes; this poll is only a safety net.
        Ok(_) if idle_active => IDLE_FALLBACK_POLL_INTERVAL,
        Ok(_) if foreground => ACTIVE_POLL_INTERVAL,
        Ok(_) => (current * 2).min(MAX_POLL_INTERVAL),
        Err(ProviderError::RetryableServer(_)) => MAX_POLL_INTERVAL,
        Err(_) => POLL_FAILURE_RETRY_INTERVAL,
    }
}

fn validate_label_name(name: &str) -> Result<(), String> {
    if name.trim().is_empty() || name.len() > 225 {
        Err("Label name must contain 1–225 characters".into())
    } else {
        Ok(())
    }
}

pub async fn flush_pending_with(
    database: &Arc<Database>,
    account_id: &str,
    provider: &(impl MailMutate + ?Sized),
) -> ProviderResult<()> {
    let idle = database_task(database, {
        let account_id = account_id.to_owned();
        move |db| {
            Ok(db.account_needs_reauth(&account_id)?
                || db.sync_status(&account_id)?.pending_mutations == 0)
        }
    })
    .await?;
    if idle {
        return Ok(());
    }
    let result = deliver_mutations(database, account_id, provider).await;
    pause_for_permanent_auth_failure(database, account_id, result).await
}

#[derive(Clone, Copy)]
enum SyncScope {
    #[cfg(test)]
    All,
    Inbox,
    Folders,
}

#[cfg(test)]
pub async fn sync_with(
    database: &Arc<Database>,
    account_id: &str,
    provider: &(impl MailSync + MailMutate + MailFetch + ?Sized),
) -> ProviderResult<bool> {
    sync_with_scope(database, account_id, provider, SyncScope::All, None).await
}

#[cfg(test)]
pub async fn sync_inbox_with(
    database: &Arc<Database>,
    account: &str,
    provider: &(impl MailSync + MailMutate + MailFetch + ?Sized),
) -> ProviderResult<bool> {
    sync_with_scope(database, account, provider, SyncScope::Inbox, None).await
}

pub async fn sync_folders_with(
    database: &Arc<Database>,
    account: &str,
    provider: &(impl MailSync + MailFetch + ?Sized),
) -> ProviderResult<FolderRound> {
    let cursor = sync_database(database, account, |db, account| {
        if db.account_needs_reauth(account)? {
            return Ok(None);
        }
        db.cursor(account)
    })
    .await?;
    let Some(cursor) = cursor else {
        // Inbox recovery owns the cursor until its snapshot is complete.
        return Ok(FolderRound::default());
    };
    let result = incremental_sync_with_scope(
        database,
        account,
        provider,
        &SyncCursor::new(cursor),
        SyncScope::Folders,
    )
    .await;
    pause_for_permanent_auth_failure(database, account, result)
        .await
        .map(|sync| FolderRound {
            changed: sync.changed,
            inbox: sync.views.inbox,
            sent: sync.views.sent,
            trash: sync.views.trash,
            all_mail: sync.views.all_mail,
            snoozed: sync.views.snoozed,
        })
}

/// Returns whether the sync ingested or removed any local mail.
async fn sync_with_scope(
    database: &Arc<Database>,
    account_id: &str,
    provider: &(impl MailSync + MailMutate + MailFetch + ?Sized),
    scope: SyncScope,
    replicated_sync: Option<&crate::replicated_sync::ReplicatedSync>,
) -> ProviderResult<bool> {
    imap_diagnostics::phase("prepare");
    let (needs_reauth, refresh_identities) = sync_database(database, account_id, |db, account| {
        let needs_reauth = db.account_needs_reauth(account)?;
        let refresh_identities = !needs_reauth
            && db.gmail_identities_refresh_due(account, crate::clock::unix_millis())?;
        Ok((needs_reauth, refresh_identities))
    })
    .await?;
    if needs_reauth {
        return Ok(false);
    }
    let mut identities_changed = false;
    if refresh_identities {
        match provider.refresh_sending_identities(account_id).await {
            Ok(Some(identities)) => {
                identities_changed = database_task(database, {
                    let account_id = account_id.to_owned();
                    move |db| {
                        db.store_gmail_sending_identities(
                            &account_id,
                            &identities,
                            crate::clock::unix_millis(),
                        )
                    }
                })
                .await?
            }
            Ok(None) => {}
            Err(error) => {
                log::warn!("Sending address refresh for {account_id}: {error}");
                sync_database(database, account_id, |db, account| {
                    db.record_gmail_identities_refresh_failure(account, crate::clock::unix_millis())
                })
                .await?;
            }
        }
    }
    let result = sync_active_with(database, account_id, provider, scope, replicated_sync)
        .await
        .map(|changed| changed || identities_changed);
    pause_for_permanent_auth_failure(database, account_id, result).await
}

async fn sync_active_with(
    database: &Arc<Database>,
    account_id: &str,
    provider: &(impl MailSync + MailMutate + MailFetch + ?Sized),
    scope: SyncScope,
    replicated_sync: Option<&crate::replicated_sync::ReplicatedSync>,
) -> ProviderResult<bool> {
    imap_diagnostics::phase("mutations");
    deliver_mutations(database, account_id, provider).await?;
    let changed = match sync_database(database, account_id, Database::cursor).await? {
        Some(cursor) => {
            match incremental_sync_with_scope(
                database,
                account_id,
                provider,
                &SyncCursor::new(cursor),
                scope,
            )
            .await
            {
                Err(ProviderError::InvalidCursor) => {
                    full_sync(database, account_id, provider, scope).await
                }
                Ok(sync) => Ok(sync.changed),
                Err(error) => Err(error),
            }
        }
        None => full_sync(database, account_id, provider, scope).await,
    }?;
    imap_diagnostics::phase("snoozes");
    if let Some(replicated) = replicated_sync {
        let has_due = sync_database(database, account_id, |db, account| {
            db.has_due_snoozes(account, chrono::Utc::now())
        })
        .await?;
        if has_due {
            match tokio::time::timeout(SNOOZE_REPLICATED_SYNC_TIMEOUT, replicated.sync_once()).await
            {
                Ok(Ok(())) => {}
                Ok(Err(error)) => {
                    log::warn!(target: "replicated_sync", "sync before waking snoozes failed: {error}");
                }
                Err(_) => {
                    log::warn!(target: "replicated_sync", "sync before waking snoozes timed out");
                }
            }
        }
    }
    let refresh = sync_database(database, account_id, |db, account| {
        db.snooze_refresh_ids(account, chrono::Utc::now())
    })
    .await?;
    let refreshed = !refresh.is_empty();
    if refreshed {
        let schedules = sync_database(database, account_id, |db, account| {
            db.list_all_snooze_records(Some(account))
        })
        .await?;
        for id in &refresh {
            if let Some(schedule) = schedules
                .iter()
                .find(|schedule| &schedule.provider_thread_id == id)
            {
                provider
                    .prepare_snoozed_thread(id, &schedule.references)
                    .await?;
            }
        }
        ingest_snoozed_threads(database, account_id, provider, &refresh).await?;
    }
    let woke = sync_database(database, account_id, move |db, account| {
        db.wake_verified_snoozes(account, chrono::Utc::now(), &refresh)
    })
    .await?;
    if refreshed || woke {
        deliver_mutations(database, account_id, provider).await?;
    }
    if woke {
        crate::services::kick_if_active(database, replicated_sync);
    }
    Ok(changed || refreshed || woke)
}

async fn pause_for_permanent_auth_failure<T>(
    database: &Arc<Database>,
    account_id: &str,
    result: ProviderResult<T>,
) -> ProviderResult<T> {
    if let Err(error) = &result {
        if error.requires_reauthentication() {
            let (account, reason) = (account_id.to_owned(), error.to_string());
            database_task(database, move |db| {
                db.mark_account_needs_reauth(&account, &reason)
            })
            .await?;
        }
    }
    result
}

async fn full_sync(
    database: &Arc<Database>,
    account_id: &str,
    provider: &(impl MailSync + MailMutate + MailFetch + ?Sized),
    scope: SyncScope,
) -> ProviderResult<bool> {
    match full_sync_attempt(database, account_id, provider, scope).await {
        Err(ProviderError::InvalidCursor) => {
            sync_database(database, account_id, Database::discard_sync_recovery).await?;
            full_sync_attempt(database, account_id, provider, scope).await
        }
        result => result,
    }
}

/// A full sync rebuilds the local snapshot, so it always reports a change.
async fn full_sync_attempt(
    database: &Arc<Database>,
    account_id: &str,
    provider: &(impl MailSync + MailMutate + MailFetch + ?Sized),
    scope: SyncScope,
) -> ProviderResult<bool> {
    imap_diagnostics::phase("recovery_baseline");
    // An interrupted recovery must keep the normal sync cursor cleared rather
    // than running incrementally against an incomplete snapshot. Its separate,
    // durable generation lets the expensive thread refresh resume safely.
    let recovery_cursor = sync_database(database, account_id, |db, account| {
        db.clear_cursor(account)?;
        db.recovery_cursor(account)
    })
    .await?;
    let starting_cursor = match recovery_cursor {
        Some(cursor) => SyncCursor::new(cursor),
        None => {
            // Capture the cursor before listing. The following incremental
            // pass closes the race with mail arriving while the list is
            // downloaded.
            let cursor = match scope {
                #[cfg(test)]
                SyncScope::All => provider.baseline_cursor().await?,
                _ => provider.inbox_baseline().await?,
            };
            let server_inbox_ids = list_inbox_thread_ids(provider).await?;
            let start = cursor.clone();
            sync_database(database, account_id, move |db, account| {
                let local_inbox_ids = db.local_inbox_provider_thread_ids(account)?;
                let mut recovery_ids = server_inbox_ids;
                recovery_ids.extend(local_inbox_ids);
                db.begin_sync_recovery(
                    account,
                    start.as_str(),
                    &recovery_ids.into_iter().collect::<Vec<_>>(),
                )
            })
            .await?;
            cursor
        }
    };
    imap_diagnostics::phase("recovery_ingest");
    loop {
        let batch = sync_database(database, account_id, |db, account| {
            db.pending_sync_recovery_threads(account, RECOVERY_BATCH_SIZE)
        })
        .await?;
        if batch.is_empty() {
            break;
        }
        ingest_threads(database, account_id, provider, batch.clone()).await?;
        sync_database(database, account_id, move |db, account| {
            db.complete_sync_recovery_threads(account, &batch)
        })
        .await?;
    }
    incremental_sync_with_scope(database, account_id, provider, &starting_cursor, scope).await?;
    Ok(true)
}

#[cfg(test)]
async fn incremental_sync(
    database: &Arc<Database>,
    account_id: &str,
    provider: &(impl MailSync + MailFetch + ?Sized),
    cursor: &SyncCursor,
) -> ProviderResult<bool> {
    incremental_sync_with_scope(database, account_id, provider, cursor, SyncScope::All)
        .await
        .map(|sync| sync.changed)
}

/// Threads the provider reported, and which mailboxes a folder batch touched.
async fn incremental_sync_with_scope(
    database: &Arc<Database>,
    account_id: &str,
    provider: &(impl MailSync + MailFetch + ?Sized),
    cursor: &SyncCursor,
    scope: SyncScope,
) -> ProviderResult<IncrementalSync> {
    imap_diagnostics::phase("poll");
    let mut position = cursor.clone();
    let mut changed = HashSet::new();
    // Only the cursor returned by the final page is persisted: a provider may
    // report its newest position on every page, so advancing early would skip
    // the pages not yet read.
    let mut pages = 0;
    let final_cursor = loop {
        let batch = match scope {
            #[cfg(test)]
            SyncScope::All => provider.poll(&position).await?,
            SyncScope::Inbox => provider.poll_inbox(&position).await?,
            SyncScope::Folders => provider.poll_folders(&position).await?,
        };
        changed.extend(batch.changed_threads);
        if !batch.more {
            break batch.cursor;
        }
        pages += 1;
        // A page that does not advance, or a round that never ends, cannot
        // complete; start over from a fresh baseline instead of spinning.
        if batch.cursor == position || pages >= MAX_INCREMENTAL_SYNC_PAGES {
            return Err(ProviderError::InvalidCursor);
        }
        position = batch.cursor;
    };
    let changed_ids: Vec<String> = changed.into_iter().collect();
    let any_changed = !changed_ids.is_empty();
    imap_diagnostics::phase("ingest");
    imap_diagnostics::changed_threads(changed_ids.len());
    // Before and after, so a folder sweep that archives a thread still
    // counts as an Inbox change. Inbox checks leave the flags unset; the
    // caller treats that path as every mailbox.
    let classify = matches!(scope, SyncScope::Folders);
    let before = if classify {
        mail_views(database, account_id, &changed_ids).await
    } else {
        Ok(crate::db::MailViewFlags::default())
    };
    ingest_threads(database, account_id, provider, changed_ids.clone()).await?;
    let after = if classify {
        mail_views(database, account_id, &changed_ids).await
    } else {
        Ok(crate::db::MailViewFlags::default())
    };
    // The classification only narrows what the UI reloads. If it cannot be
    // read, assume every mailbox changed rather than failing the sync.
    let views = match (before, after) {
        (Ok(before), Ok(after)) => before.union(after),
        (Err(error), _) | (_, Err(error)) => {
            log::warn!("sync: could not classify changed mailboxes for {account_id}: {error}");
            crate::db::MailViewFlags::all()
        }
    };
    imap_diagnostics::phase("save_cursor");
    sync_database(database, account_id, move |db, account| match scope {
        SyncScope::Folders => db.finish_folder_sync(account, final_cursor.as_str()),
        _ => db.finish_sync(account, final_cursor.as_str()),
    })
    .await?;
    Ok(IncrementalSync {
        changed: any_changed,
        views,
    })
}

async fn mail_views(
    database: &Arc<Database>,
    account_id: &str,
    ids: &[String],
) -> ProviderResult<crate::db::MailViewFlags> {
    if ids.is_empty() {
        return Ok(crate::db::MailViewFlags::default());
    }
    let ids = ids.to_vec();
    sync_database(database, account_id, move |db, account| {
        db.mail_view_flags(account, &ids)
    })
    .await
}

async fn list_inbox_thread_ids(
    provider: &(impl MailSync + ?Sized),
) -> ProviderResult<HashSet<String>> {
    let mut page = None;
    let mut server_inbox_ids = HashSet::new();
    loop {
        let result = provider.list_inbox(page.as_deref()).await?;
        server_inbox_ids.extend(result.thread_ids);
        page = result.next;
        if page.is_none() {
            break;
        }
    }
    Ok(server_inbox_ids)
}

fn local_inbox_thread_ids(
    database: &Database,
    account_id: &str,
) -> ProviderResult<HashSet<String>> {
    Ok(database
        .local_inbox_provider_thread_ids(account_id)
        .map_err(database_provider_error)?
        .into_iter()
        .collect())
}

/// Diffs Gmail's current INBOX thread listing against what's cached locally
/// and re-ingests only threads whose inbox membership drifted. Unlike cursor
/// recovery, this periodic safety net deliberately avoids refreshing common
/// threads.
async fn reconcile_inbox(
    database: &Arc<Database>,
    account_id: &str,
    provider: &(impl MailSync + MailFetch + ?Sized),
) -> ProviderResult<()> {
    let server_inbox_ids = list_inbox_thread_ids(provider).await?;
    let local_inbox_ids = local_inbox_thread_ids(database, account_id)?;
    let drifted: Vec<String> = server_inbox_ids
        .symmetric_difference(&local_inbox_ids)
        .cloned()
        .collect();
    if drifted.is_empty() {
        return Ok(());
    }
    ingest_threads(database, account_id, provider, drifted).await
}

async fn reconcile_and_mark(
    database: &Arc<Database>,
    account_id: &str,
    provider: &(impl MailSync + MailFetch + ?Sized),
) -> ProviderResult<()> {
    // Reconciliation failures are otherwise swallowed by the poller, so a
    // revoked grant must pause the account here just as a sync would.
    let result = match reconcile_inbox(database, account_id, provider).await {
        Ok(()) => sync_database(database, account_id, Database::mark_reconciled).await,
        Err(error) => Err(error),
    };
    pause_for_permanent_auth_failure(database, account_id, result).await
}

/// `pub` so the IMAP provider tests can drive the real backfill path
/// end to end (search, then engine ingest of the returned ids).
///
/// Returns the provider's [`SearchReport`] (Phase 5 run 5) so the caller can
/// word the UI. The report is taken from the FIRST `search` call (the search
/// is one bounded page for IMAP; `next` paging exists only for Gmail, which
/// always reports `Complete`), so a multi-page Gmail scan still reports
/// `Complete`. An early return (empty query, zero scan limit) reports
/// `Complete` without a round trip.
pub async fn search_and_ingest_missing(
    database: &Arc<Database>,
    account_id: &str,
    provider: &(impl MailSync + MailFetch + ?Sized),
    query: &str,
    scan_limit: usize,
) -> ProviderResult<SearchReport> {
    if query.trim().is_empty() || scan_limit == 0 {
        return Ok(SearchReport::not_searched());
    }

    let cached: HashSet<String> =
        sync_database(database, account_id, Database::local_provider_thread_ids)
            .await?
            .into_iter()
            .collect();
    let mut seen = HashSet::new();
    let mut missing = Vec::new();
    let mut scanned = 0;
    let mut page = None;
    let mut report = None;
    loop {
        let (result, this_report) = provider.search_with_report(query, page.as_deref()).await?;
        // The report describes the whole bounded search; keep the first one.
        // (IMAP returns a single page; Gmail paginates but always reports
        // `Complete`, so the first report is representative either way.)
        report.get_or_insert(this_report);
        for id in result.thread_ids {
            if scanned >= scan_limit {
                break;
            }
            scanned += 1;
            if seen.insert(id.clone()) && !cached.contains(&id) {
                missing.push(id);
            }
        }
        if scanned >= scan_limit || result.next.is_none() {
            break;
        }
        page = result.next;
    }

    let report = report.unwrap_or_else(SearchReport::complete);
    if missing.is_empty() {
        return Ok(report);
    }
    ingest_threads(database, account_id, provider, missing).await?;
    Ok(report)
}

/// Imports up to [`SENT_BACKFILL_FETCHES_PER_STEP`] uncached sent threads
/// from the saved resume point, then saves the next one. The offset within a
/// page advances past every result examined, fetched or not, so a thread that
/// never imports cannot pin the backfill to one page. Returns whether more
/// work remains.
async fn backfill_sent_step(
    database: &Arc<Database>,
    account_id: &str,
    provider: &(impl MailSync + MailFetch + ?Sized),
) -> ProviderResult<bool> {
    let Some(progress) =
        sync_database(database, account_id, Database::sent_backfill_progress).await?
    else {
        return Ok(false);
    };
    let result = match provider
        .search(SENT_BACKFILL_QUERY, progress.page.as_deref())
        .await
    {
        Ok(result) => result,
        // A page token the provider no longer honors. Starting over is cheap:
        // threads already cached are skipped without a fetch.
        Err(
            ProviderError::InvalidOperation(_)
            | ProviderError::OperationRefused(_)
            | ProviderError::InvalidCursor,
        ) if progress.page.is_some() => {
            sync_database(database, account_id, |db, account| {
                db.record_sent_backfill(account, Some(&SentBackfillProgress::default()))
            })
            .await?;
            return Ok(true);
        }
        Err(error) => return Err(error),
    };

    let cached: HashSet<String> =
        sync_database(database, account_id, Database::local_provider_thread_ids)
            .await?
            .into_iter()
            .collect();
    let page_len = result
        .thread_ids
        .len()
        .min(MAX_SENT_BACKFILL_THREADS.saturating_sub(progress.scanned));
    let mut position = progress.offset.min(page_len);
    let mut missing = Vec::new();
    while position < page_len && missing.len() < SENT_BACKFILL_FETCHES_PER_STEP {
        let id = &result.thread_ids[position];
        position += 1;
        if !cached.contains(id) && !missing.contains(id) {
            missing.push(id.clone());
        }
    }
    ingest_threads(database, account_id, provider, missing).await?;

    let next = if position < page_len {
        Some(SentBackfillProgress {
            offset: position,
            ..progress
        })
    } else {
        let scanned = progress.scanned + page_len;
        result
            .next
            .filter(|_| scanned < MAX_SENT_BACKFILL_THREADS)
            .map(|page| SentBackfillProgress {
                page: Some(page),
                offset: 0,
                scanned,
            })
    };
    let more = next.is_some();
    sync_database(database, account_id, move |db, account| {
        db.record_sent_backfill(account, next.as_ref())
    })
    .await?;
    Ok(more)
}

// Flushed periodically, not just once at the end, so a) a transient
// mid-scan failure doesn't discard threads already fetched, and b) matches
// land in the local cache (and become searchable) before the whole scan
// finishes.
const INGEST_FLUSH_BATCH_SIZE: usize = 10;

/// A return requires readable, current provider evidence. The general mail
/// ingester tolerates quarantine and empty-thread grace; neither establishes
/// that returning a snoozed conversation is appropriate.
async fn ingest_snoozed_threads(
    database: &Arc<Database>,
    account_id: &str,
    provider: &(impl MailSync + MailFetch + ?Sized),
    ids: &[String],
) -> ProviderResult<()> {
    for id in ids {
        let raw = match provider.fetch_thread(id).await {
            Ok(raw) => raw,
            Err(ProviderError::NotFound) => {
                delete_ingested_threads(database, account_id, vec![id.clone()]).await?;
                continue;
            }
            Err(error) => return Err(error),
        };
        let raw: Vec<_> = raw
            .into_iter()
            .filter(|message| !is_draft_message(message))
            .collect();
        let raw = unwrap_opaque_signed_messages(database, account_id, provider, raw).await;
        let (messages, quarantined) = mail_work::run(move || Ok(normalize_thread(&raw))).await?;
        if messages.is_empty() || !quarantined.is_empty() {
            return Err(ProviderError::TransientTransport(
                "Snoozed mail could not be verified; its return remains pending".into(),
            ));
        }
        apply_ingested_batch(
            database,
            account_id,
            vec![(id.clone(), messages, quarantined)],
            Arc::new(provider.thread_aliases().await?),
        )
        .await?;
    }
    Ok(())
}

/// Unwraps outermost opaque-signed messages a provider fetched
/// without raw bytes (Gmail `format=full` cannot carry the
/// encapsulated content): the message's id, thread, labels, snippet,
/// and internal date stay the provider's, the payload becomes the
/// signed inner message, marked `smime_unwrapped`. A message the
/// database already holds unwrapped keeps its stored payload (with
/// the fresh provider fields) and is never raw-fetched twice; a raw
/// fetch or unwrap failure keeps the provider copy exactly as
/// fetched. Providers whose fetch already unwraps (IMAP) pass
/// through untouched, as do all non-opaque messages.
async fn unwrap_opaque_signed_messages(
    database: &Arc<Database>,
    account_id: &str,
    fetch: &(impl MailFetch + ?Sized),
    messages: Vec<crate::mime::RawMessage>,
) -> Vec<crate::mime::RawMessage> {
    let mut out = Vec::with_capacity(messages.len());
    for message in messages {
        if message.smime_unwrapped
            || crate::db::payload_smime_kind(&message)
                != Some(crate::db::PayloadSmimeKind::OpaqueSigned)
        {
            out.push(message);
            continue;
        }
        let stored = {
            let message_id = message.id.clone();
            match sync_database(database, account_id, move |db, _account| {
                db.message_metadata(&message_id)
            })
            .await
            {
                Ok(Some(json)) => serde_json::from_str::<crate::mime::RawMessage>(&json).ok(),
                _ => None,
            }
        };
        if let Some(mut kept) = stored.filter(|stored| stored.smime_unwrapped) {
            kept.id = message.id.clone();
            kept.thread_id = message.thread_id.clone();
            kept.label_ids = message.label_ids.clone();
            kept.snippet = message.snippet.clone();
            kept.internal_date = message.internal_date.clone();
            out.push(kept);
            continue;
        }
        match fetch.raw_message(&message.id).await {
            Ok(raw) => {
                let id = message.id.clone();
                let label_ids = message.label_ids.clone();
                let unwrapped = mail_work::run(move || {
                    crate::smime::opaque_to_raw_message(&raw, &id, label_ids)
                        .map_err(|error| ProviderError::Other(error.to_string()))
                })
                .await;
                match unwrapped {
                    Ok(mut inner) => {
                        inner.smime_unwrapped = true;
                        inner.thread_id = message.thread_id.clone();
                        inner.snippet = message.snippet.clone();
                        inner.internal_date = message.internal_date.clone();
                        out.push(inner);
                    }
                    Err(_) => out.push(message),
                }
            }
            Err(_) => out.push(message),
        }
    }
    out
}

pub async fn ingest_threads(
    database: &Arc<Database>,
    account_id: &str,
    provider: &(impl MailSync + MailFetch + ?Sized),
    ids: Vec<String>,
) -> ProviderResult<()> {
    let aliases = Arc::new(provider.thread_aliases().await?);
    let mut ingested_threads = Vec::with_capacity(INGEST_FLUSH_BATCH_SIZE);
    let mut deleted = Vec::new();
    let mut pending_error = None;
    for id in ids {
        let messages = match provider.fetch_thread(&id).await {
            Ok(messages) => messages,
            // Only definite evidence the thread is gone deletes the local
            // copy: the provider says `NotFound` for a 404, an id it reports
            // as invalid (Gmail's 400 "Invalid id value" for a locally seeded
            // fixture thread adopted onto a real account), or every message
            // expunged. A thread that exists but cannot be fetched is kept.
            Err(ProviderError::NotFound) => {
                deleted.push(id);
                continue;
            }
            // Known but unfetchable (for example every message over the size
            // limit): keep the local copy, record the set-aside messages, and
            // let a later round retry. It must not abort the round.
            Err(ProviderError::ThreadUnfetchable { reason, messages }) => {
                log::warn!("sync: thread {id} could not be fetched, keeping it: {reason}");
                ingested_threads.push((id, Vec::new(), messages));
                continue;
            }
            // A permanent rejection that does not say the thread is gone
            // (any other 400, an IMAP BAD): skip this thread for the round
            // and log it, so one bad thread cannot wedge every sync, but
            // never delete it. Later rounds ask for it again.
            Err(
                ProviderError::InvalidOperation(reason) | ProviderError::OperationRefused(reason),
            ) => {
                log::warn!("sync: thread {id} could not be fetched, keeping it: {reason}");
                continue;
            }
            Err(error) => {
                pending_error = Some(error);
                break;
            }
        };
        // Unsent drafts are not part of the conversation. ThreeStrands reads
        // them through the account's server drafts instead
        // (`docs/server-drafts-design.md`), and shows each as a draft.
        let had_messages = !messages.is_empty();
        let messages: Vec<_> = messages
            .into_iter()
            .filter(|message| !is_draft_message(message))
            .collect();
        if had_messages && messages.is_empty() {
            deleted.push(id);
            continue;
        }
        let messages =
            unwrap_opaque_signed_messages(database, account_id, provider, messages).await;
        let (normalized, quarantined) =
            mail_work::run(move || Ok(normalize_thread(&messages))).await?;
        ingested_threads.push((id, normalized, quarantined));
        if ingested_threads.len() >= INGEST_FLUSH_BATCH_SIZE {
            apply_ingested_batch(
                database,
                account_id,
                std::mem::replace(
                    &mut ingested_threads,
                    Vec::with_capacity(INGEST_FLUSH_BATCH_SIZE),
                ),
                aliases.clone(),
            )
            .await?;
        }
    }
    if !ingested_threads.is_empty() {
        apply_ingested_batch(database, account_id, ingested_threads, aliases).await?;
    }
    if !deleted.is_empty() {
        delete_ingested_threads(database, account_id, deleted).await?;
    }
    if let Some(error) = pending_error {
        return Err(error);
    }
    Ok(())
}

type IngestedThread = (String, Vec<NormalizedMessage>, Vec<(String, String)>);

async fn apply_ingested_batch(
    database: &Arc<Database>,
    account_id: &str,
    threads: Vec<IngestedThread>,
    aliases: Arc<Vec<(String, String)>>,
) -> ProviderResult<()> {
    let trace = imap_diagnostics::current_run();
    sync_database(database, account_id, move |db, account| {
        let write = || {
            if aliases.is_empty() {
                db.apply_ingested_threads(account, &threads)
            } else {
                db.apply_ingested_threads_with_aliases(account, &threads, &aliases)
            }
        };
        match trace {
            Some(trace) => trace.observe_write(db, "upsert", threads.len(), write),
            None => write(),
        }
    })
    .await
}

async fn delete_ingested_threads(
    database: &Arc<Database>,
    account_id: &str,
    ids: Vec<String>,
) -> ProviderResult<()> {
    let trace = imap_diagnostics::current_run();
    sync_database(database, account_id, move |db, account| {
        let count = ids.len();
        let write = move || {
            for id in ids {
                db.delete_thread(account, &id)?;
            }
            Ok(())
        };
        match trace {
            Some(trace) => trace.observe_write(db, "delete", count, write),
            None => write(),
        }
    })
    .await
}

/// A message the provider still holds as an unsent draft.
pub fn is_draft_message(message: &crate::mime::RawMessage) -> bool {
    message.label_ids.iter().any(|label| label == "DRAFT")
}

/// Normalizes a thread within the per-thread message and size limits.
///
/// When a conversation is over a limit, its newest messages are the ones
/// kept: the recent part of a conversation is what the reader needs, and a
/// long reply chain usually quotes its older messages anyway. Messages are
/// considered newest first by the provider's receive time, falling back to
/// the provider's order. Kept messages are returned in the provider's order.
pub fn normalize_thread(
    messages: &[crate::mime::RawMessage],
) -> (Vec<NormalizedMessage>, Vec<(String, String)>) {
    let mut newest_first: Vec<usize> = (0..messages.len()).collect();
    newest_first.sort_by_key(|&index| {
        let received = messages[index].internal_date.trim().parse::<u64>().ok();
        std::cmp::Reverse((received, index))
    });
    let mut kept = Vec::with_capacity(messages.len().min(MAX_THREAD_MESSAGES));
    let mut quarantined = Vec::new();
    let mut thread_size = 0_usize;
    for (rank, index) in newest_first.into_iter().enumerate() {
        let message = &messages[index];
        if rank >= MAX_THREAD_MESSAGES {
            quarantined.push((
                message.id.clone(),
                format!(
                    "Conversation has more than {MAX_THREAD_MESSAGES} messages, so its oldest aren\u{2019}t shown"
                ),
            ));
            continue;
        }
        match normalize(message) {
            Ok(candidate) => {
                let Some(candidate_size) = normalized_size(&candidate) else {
                    quarantined.push((
                        message.id.clone(),
                        "Normalized message size overflow".to_string(),
                    ));
                    continue;
                };
                let Some(next_size) = thread_size.checked_add(candidate_size) else {
                    quarantined.push((
                        message.id.clone(),
                        "Normalized thread size overflow".to_string(),
                    ));
                    continue;
                };
                if next_size > MAX_NORMALIZED_THREAD_BYTES {
                    quarantined.push((
                        message.id.clone(),
                        format!(
                            "Conversation is larger than {} MB, so its oldest messages aren\u{2019}t shown",
                            MAX_NORMALIZED_THREAD_BYTES / 1024 / 1024
                        ),
                    ));
                    continue;
                }
                thread_size = next_size;
                kept.push((index, candidate));
            }
            Err(error) => quarantined.push((message.id.clone(), error)),
        }
    }
    kept.sort_by_key(|(index, _)| *index);
    (
        kept.into_iter().map(|(_, message)| message).collect(),
        quarantined,
    )
}

async fn deliver_mutations(
    database: &Arc<Database>,
    account_id: &str,
    provider: &(impl MailMutate + ?Sized),
) -> ProviderResult<()> {
    loop {
        let mutations = sync_database(database, account_id, |db, account| {
            db.claim_mutations(account, 50)
        })
        .await?;
        if mutations.is_empty() {
            return Ok(());
        }
        let mut index = 0;
        while index < mutations.len() {
            let mutation = &mutations[index];
            let (add, remove) = mutation_labels(mutation);
            let mut batch_end = index + 1;
            let result = match &mutation.mutation {
                ThreadMutation::Spam { value, .. } => {
                    while batch_end < mutations.len()
                        && matches!(
                            &mutations[batch_end].mutation,
                            ThreadMutation::Spam { value: next, .. } if next == value
                        )
                    {
                        batch_end += 1;
                    }
                    let thread_ids: Vec<String> = mutations[index..batch_end]
                        .iter()
                        .map(|item| item.mutation.thread_id().to_owned())
                        .collect();
                    let message_ids = database_task(database, move |db| {
                        thread_ids
                            .iter()
                            .map(|thread_id| db.message_ids_for_thread(thread_id))
                            .collect::<Result<Vec<_>, _>>()
                    })
                    .await?
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>();
                    log_mutation_start(account_id, &mutations[index..batch_end]);
                    provider.modify_messages(&message_ids, &add, &remove).await
                }
                ThreadMutation::Star { .. }
                | ThreadMutation::Label { .. }
                | ThreadMutation::Read { value: false, .. } => {
                    log_mutation_start(account_id, &mutations[index..batch_end]);
                    match mutation.target_message_id.as_ref() {
                        Some(message_id) => {
                            provider
                                .modify_messages(std::slice::from_ref(message_id), &add, &remove)
                                .await
                        }
                        None => Err(ProviderError::InvalidOperation(
                            "Mutation target message is unavailable".into(),
                        )),
                    }
                }
                ThreadMutation::Archive { .. }
                | ThreadMutation::Trash { .. }
                | ThreadMutation::Read { value: true, .. } => {
                    log_mutation_start(account_id, &mutations[index..batch_end]);
                    provider
                        .modify_thread(&mutation.provider_thread_id, &add, &remove)
                        .await
                }
            };
            match result {
                Ok(()) => {
                    for item in &mutations[index..batch_end] {
                        let (kind, detail) = mutation_log_summary(&item.mutation);
                        if matches!(kind, "archive" | "trash" | "spam") || item.attempts > 1 {
                            log::info!(
                                target: imap_diagnostics::LOG_TARGET,
                                "mutation_done account={account_id} mutation_id={} thread_id={} kind={kind} {detail} attempts={}",
                                item.id,
                                item.mutation.thread_id(),
                                item.attempts
                            );
                        }
                    }
                    let ids: Vec<String> = mutations[index..batch_end]
                        .iter()
                        .map(|item| item.id.clone())
                        .collect();
                    database_task(database, move |db| {
                        ids.iter().try_for_each(|id| db.complete_mutation(id))
                    })
                    .await?;
                }
                Err(error) if error.requires_reauthentication() => {
                    let reason = error.to_string();
                    sync_database(database, account_id, move |db, account| {
                        db.mark_account_needs_reauth(account, &reason)
                    })
                    .await?;
                    return Err(error);
                }
                Err(ProviderError::LabelBindingPending) => {
                    // A mailbox refresh can resolve this work. Keep delivering
                    // other mutations and let this account reach its mail poll.
                    let next_attempt_at = mutation_next_attempt_at(mutation.attempts);
                    let error_text = ProviderError::LabelBindingPending.to_string();
                    log_mutation_rejection(
                        account_id,
                        mutation,
                        &error_text,
                        Some(&next_attempt_at),
                    );
                    reject_mutations(
                        database,
                        vec![(mutation.id.clone(), error_text, Some(next_attempt_at))],
                    )
                    .await?;
                }
                Err(ProviderError::OperationRefused(detail)) => {
                    // The server refused the change without saying why, as
                    // Gmail does while throttling. Retry with backoff until
                    // the attempt cap, then reject permanently with the
                    // server's text. `attempts` already counts this claim.
                    let error = ProviderError::OperationRefused(detail);
                    let error_text = error.to_string();
                    let rejections = mutations[index..batch_end]
                        .iter()
                        .map(|item| {
                            let next_attempt_at = (item.attempts < MAX_REFUSED_MUTATION_ATTEMPTS)
                                .then(|| mutation_next_attempt_at(item.attempts));
                            log_mutation_rejection(
                                account_id,
                                item,
                                &error_text,
                                next_attempt_at.as_deref(),
                            );
                            (item.id.clone(), error_text.clone(), next_attempt_at)
                        })
                        .collect();
                    reject_mutations(database, rejections).await?;
                }
                Err(error) if error.retry_mutation() => {
                    // Reject the attempted group (bounding transient retries so
                    // one stuck verification error cannot loop forever) and
                    // release unattempted tail rows without tainting their
                    // attempts, error, or backoff schedule.
                    let error_text = error.to_string();
                    let is_transient = matches!(error, ProviderError::TransientTransport(_));
                    let rejections = mutations[index..batch_end]
                        .iter()
                        .map(|item| {
                            let next_attempt_at = (!is_transient
                                || item.attempts < MAX_TRANSIENT_MUTATION_ATTEMPTS)
                                .then(|| mutation_next_attempt_at(item.attempts));
                            log_mutation_rejection(
                                account_id,
                                item,
                                &error_text,
                                next_attempt_at.as_deref(),
                            );
                            (item.id.clone(), error_text.clone(), next_attempt_at)
                        })
                        .collect();
                    reject_mutations(database, rejections).await?;
                    let tail_ids: Vec<String> = mutations[batch_end..]
                        .iter()
                        .map(|item| item.id.clone())
                        .collect();
                    if !tail_ids.is_empty() {
                        database_task(database, move |db| {
                            db.release_unattempted_mutations(&tail_ids)
                        })
                        .await?;
                    }
                    return Err(error);
                }
                Err(error) => {
                    let error_text = error.to_string();
                    let rejections = mutations[index..batch_end]
                        .iter()
                        .map(|item| {
                            log_mutation_rejection(account_id, item, &error_text, None);
                            (item.id.clone(), error_text.clone(), None)
                        })
                        .collect();
                    reject_mutations(database, rejections).await?;
                }
            }
            index = batch_end;
        }
    }
}

fn mutation_log_summary(mutation: &ThreadMutation) -> (&'static str, String) {
    match mutation {
        ThreadMutation::Archive { value, .. } => ("archive", format!("value={value}")),
        ThreadMutation::Trash { value, .. } => ("trash", format!("value={value}")),
        ThreadMutation::Spam { value, .. } => ("spam", format!("value={value}")),
        ThreadMutation::Read { value, .. } => ("read", format!("value={value}")),
        ThreadMutation::Star { value, .. } => ("star", format!("value={value}")),
        ThreadMutation::Label { value, .. } => ("label", format!("value={value}")),
    }
}

fn log_mutation_start(account_id: &str, group: &[PendingMutation]) {
    for item in group {
        let (kind, detail) = mutation_log_summary(&item.mutation);
        if matches!(kind, "archive" | "trash" | "spam") || item.attempts > 1 {
            log::info!(
                target: imap_diagnostics::LOG_TARGET,
                "mutation_deliver account={account_id} mutation_id={} thread_id={} kind={kind} {detail} attempts={}",
                item.id,
                item.mutation.thread_id(),
                item.attempts
            );
        }
    }
}

fn log_mutation_rejection(
    account_id: &str,
    item: &PendingMutation,
    error: &str,
    next_attempt_at: Option<&str>,
) {
    let (kind, detail) = mutation_log_summary(&item.mutation);
    log::warn!(
        target: imap_diagnostics::LOG_TARGET,
        "mutation_rejected account={account_id} mutation_id={} thread_id={} kind={kind} {detail} attempts={} next_attempt_at={} error={error}",
        item.id,
        item.mutation.thread_id(),
        item.attempts,
        next_attempt_at.unwrap_or("failed")
    );
}

/// Records each mutation's rejection: `(id, error, next attempt)`, where no
/// next attempt means it failed for good.
async fn reject_mutations(
    database: &Arc<Database>,
    rejections: Vec<(String, String, Option<String>)>,
) -> ProviderResult<()> {
    database_task(database, move |db| {
        rejections
            .iter()
            .try_for_each(|(id, error, next_attempt_at)| {
                db.reject_mutation(id, error, next_attempt_at.as_deref())
            })
    })
    .await
}

/// Shown in Settings when an IMAP account's saved password is gone.
const MISSING_IMAP_PASSWORD_REASON: &str =
    "The saved password for this account is missing. Reconnect to enter it again.";

/// How many times a mutation the server refuses without a reason (an IMAP `NO`
/// with no response code) is tried before it is listed as failed. A refused
/// change must not be retried forever.
const MAX_REFUSED_MUTATION_ATTEMPTS: u32 = 5;

/// How many times a mutation hitting a transient transport/verification error
/// is tried before it is marked failed instead of retrying hourly forever.
const MAX_TRANSIENT_MUTATION_ATTEMPTS: u32 = 24;

fn mutation_next_attempt_at(attempts: u32) -> String {
    retry_at(attempts)
}

fn mutation_labels(mutation: &PendingMutation) -> (Vec<String>, Vec<String>) {
    // Trashing/untrashing moves the thread across INBOX as well as TRASH,
    // matching Gmail's own trash/untrash behavior, so it needs both arrays
    // rather than the single label toggle the other mutation kinds use.
    match &mutation.mutation {
        ThreadMutation::Trash { value, .. } => {
            if *value {
                (vec!["TRASH".to_string()], vec!["INBOX".to_string()])
            } else {
                (vec!["INBOX".to_string()], vec!["TRASH".to_string()])
            }
        }
        ThreadMutation::Spam { value, .. } => {
            if *value {
                (vec!["SPAM".to_string()], vec!["INBOX".to_string()])
            } else {
                (vec!["INBOX".to_string()], vec!["SPAM".to_string()])
            }
        }
        ThreadMutation::Archive { value, .. } => {
            if *value {
                (vec![], vec!["INBOX".to_string()])
            } else {
                (vec!["INBOX".to_string()], vec![])
            }
        }
        ThreadMutation::Read { value, .. } => {
            if *value {
                (vec![], vec!["UNREAD".to_string()])
            } else {
                (vec!["UNREAD".to_string()], vec![])
            }
        }
        ThreadMutation::Star { value, .. } => {
            if *value {
                (vec!["STARRED".to_string()], vec![])
            } else {
                (vec![], vec!["STARRED".to_string()])
            }
        }
        ThreadMutation::Label {
            label_id, value, ..
        } => {
            if *value {
                (vec![label_id.clone()], vec![])
            } else {
                (vec![], vec![label_id.clone()])
            }
        }
    }
}

#[cfg(test)]
mod tests;
