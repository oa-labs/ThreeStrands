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
        InboxWatch, MailMutate, MailSync, ProviderError, ProviderResult, SearchReport, SyncCursor,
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
pub(crate) const MAX_SENT_BACKFILL_THREADS: usize = 5_000;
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
    pub(crate) fn account_wide(account_id: impl Into<String>) -> Self {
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
    pub(crate) fn mailbox_change(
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
pub(crate) struct FolderRound {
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
}

/// Returned by a sync attempt on an account that is being removed.
pub(crate) const ACCOUNT_REMOVED: &str = "This account was removed";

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
        }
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
    pub(crate) async fn wait_for_staggered_start(&self, delay: Duration) {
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
    pub(crate) async fn retire(&self) {
        self.retired.send_replace(true);
        let _guard = self.gate.lock().await;
        let _local = self.local_ops.write().await;
    }

    /// Undoes [`Self::retire`] when removal fails and the account stays.
    pub(crate) fn resume(&self) {
        self.retired.send_replace(false);
    }

    /// Warms this account's credential cache on a blocking thread. A no-op
    /// once warm and for Gmail.
    pub(crate) async fn prime_auth(&self) {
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
    pub(crate) fn account_id(&self) -> String {
        self.auth.key()
    }

    /// An archived task link can outlive the local mail cache. The caller
    /// has already verified that this is a conversation reserved by conversion.
    pub(crate) async fn recover_converted_gmail_thread(&self, thread: &str) -> ProviderResult<()> {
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
            let work = sync_inbox_with(&self.database, &account_id, provider.as_ref());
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
pub(crate) async fn sync_with(
    database: &Arc<Database>,
    account_id: &str,
    provider: &(impl MailSync + MailMutate + ?Sized),
) -> ProviderResult<bool> {
    sync_with_scope(database, account_id, provider, SyncScope::All).await
}

pub(crate) async fn sync_inbox_with(
    database: &Arc<Database>,
    account: &str,
    provider: &(impl MailSync + MailMutate + ?Sized),
) -> ProviderResult<bool> {
    sync_with_scope(database, account, provider, SyncScope::Inbox).await
}

pub(crate) async fn sync_folders_with(
    database: &Arc<Database>,
    account: &str,
    provider: &(impl MailSync + ?Sized),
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
    provider: &(impl MailSync + MailMutate + ?Sized),
    scope: SyncScope,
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
    let result = sync_active_with(database, account_id, provider, scope)
        .await
        .map(|changed| changed || identities_changed);
    pause_for_permanent_auth_failure(database, account_id, result).await
}

async fn sync_active_with(
    database: &Arc<Database>,
    account_id: &str,
    provider: &(impl MailSync + MailMutate + ?Sized),
    scope: SyncScope,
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
    let refresh = sync_database(database, account_id, |db, account| {
        db.snooze_refresh_ids(account, chrono::Utc::now())
    })
    .await?;
    let refreshed = !refresh.is_empty();
    if refreshed {
        let schedules = sync_database(database, account_id, |db, account| {
            db.list_snooze_records(Some(account))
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
    provider: &(impl MailSync + MailMutate + ?Sized),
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
    provider: &(impl MailSync + MailMutate + ?Sized),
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
    provider: &(impl MailSync + ?Sized),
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
    provider: &(impl MailSync + ?Sized),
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
    provider: &(impl MailSync + ?Sized),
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
    provider: &(impl MailSync + ?Sized),
) -> ProviderResult<()> {
    // Reconciliation failures are otherwise swallowed by the poller, so a
    // revoked grant must pause the account here just as a sync would.
    let result = match reconcile_inbox(database, account_id, provider).await {
        Ok(()) => sync_database(database, account_id, Database::mark_reconciled).await,
        Err(error) => Err(error),
    };
    pause_for_permanent_auth_failure(database, account_id, result).await
}

/// `pub(crate)` so the IMAP provider tests can drive the real backfill path
/// end to end (search, then engine ingest of the returned ids).
///
/// Returns the provider's [`SearchReport`] (Phase 5 run 5) so the caller can
/// word the UI. The report is taken from the FIRST `search` call (the search
/// is one bounded page for IMAP; `next` paging exists only for Gmail, which
/// always reports `Complete`), so a multi-page Gmail scan still reports
/// `Complete`. An early return (empty query, zero scan limit) reports
/// `Complete` without a round trip.
pub(crate) async fn search_and_ingest_missing(
    database: &Arc<Database>,
    account_id: &str,
    provider: &(impl MailSync + ?Sized),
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
    provider: &(impl MailSync + ?Sized),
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
    provider: &(impl MailSync + ?Sized),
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

pub(crate) async fn ingest_threads(
    database: &Arc<Database>,
    account_id: &str,
    provider: &(impl MailSync + ?Sized),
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
pub(crate) fn is_draft_message(message: &crate::mime::RawMessage) -> bool {
    message.label_ids.iter().any(|label| label == "DRAFT")
}

/// Normalizes a thread within the per-thread message and size limits.
///
/// When a conversation is over a limit, its newest messages are the ones
/// kept: the recent part of a conversation is what the reader needs, and a
/// long reply chain usually quotes its older messages anyway. Messages are
/// considered newest first by the provider's receive time, falling back to
/// the provider's order. Kept messages are returned in the provider's order.
pub(crate) fn normalize_thread(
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
                    provider.modify_messages(&message_ids, &add, &remove).await
                }
                ThreadMutation::Star { .. }
                | ThreadMutation::Label { .. }
                | ThreadMutation::Read { value: false, .. } => {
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
                _ => {
                    provider
                        .modify_thread(&mutation.provider_thread_id, &add, &remove)
                        .await
                }
            };
            match result {
                Ok(()) => {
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
                    reject_mutations(
                        database,
                        vec![(
                            mutation.id.clone(),
                            ProviderError::LabelBindingPending.to_string(),
                            Some(next_attempt_at),
                        )],
                    )
                    .await?;
                }
                Err(ProviderError::OperationRefused(detail)) => {
                    // The server refused the change without saying why, as
                    // Gmail does while throttling. Retry with backoff until
                    // the attempt cap, then reject permanently with the
                    // server's text. `attempts` already counts this claim.
                    let error = ProviderError::OperationRefused(detail);
                    let rejections = mutations[index..batch_end]
                        .iter()
                        .map(|item| {
                            let next_attempt_at = (item.attempts < MAX_REFUSED_MUTATION_ATTEMPTS)
                                .then(|| mutation_next_attempt_at(item.attempts));
                            (item.id.clone(), error.to_string(), next_attempt_at)
                        })
                        .collect();
                    reject_mutations(database, rejections).await?;
                }
                Err(error) if error.retry_mutation() => {
                    // Every mutation still claimed in this batch — not just
                    // the group that hit the temporary failure — must go back
                    // to `pending` with a durable retry time. Anything left `running` here would
                    // otherwise sit unclaimed and undelivered until the next
                    // app restart, since only startup recovery clears stuck
                    // `running` rows.
                    let rejections = mutations[index..]
                        .iter()
                        .map(|item| {
                            (
                                item.id.clone(),
                                error.to_string(),
                                Some(mutation_next_attempt_at(item.attempts)),
                            )
                        })
                        .collect();
                    reject_mutations(database, rejections).await?;
                    return Err(error);
                }
                Err(error) => {
                    let rejections = mutations[index..batch_end]
                        .iter()
                        .map(|item| (item.id.clone(), error.to_string(), None))
                        .collect();
                    reject_mutations(database, rejections).await?;
                }
            }
            index = batch_end;
        }
    }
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

fn mutation_next_attempt_at(attempts: u32) -> String {
    retry_at(attempts)
}

fn mutation_labels(mutation: &PendingMutation) -> (Vec<String>, Vec<String>) {
    // Trashing/untrashing moves the thread across INBOX as well as TRASH,
    // matching Gmail's own trash/untrash behavior, so it needs both arrays
    // rather than the single label toggle the other mutation kinds use.
    if let ThreadMutation::Trash { value, .. } = &mutation.mutation {
        return if *value {
            (vec!["TRASH".to_string()], vec!["INBOX".to_string()])
        } else {
            (vec!["INBOX".to_string()], vec!["TRASH".to_string()])
        };
    }
    if let ThreadMutation::Spam { value, .. } = &mutation.mutation {
        return if *value {
            (vec!["SPAM".to_string()], vec!["INBOX".to_string()])
        } else {
            (vec!["INBOX".to_string()], vec!["SPAM".to_string()])
        };
    }
    let (label, value) = match &mutation.mutation {
        ThreadMutation::Archive { value, .. } => ("INBOX", !value),
        ThreadMutation::Trash { .. } => unreachable!(),
        ThreadMutation::Spam { .. } => unreachable!(),
        ThreadMutation::Read { value, .. } => ("UNREAD", !value),
        ThreadMutation::Star { value, .. } => ("STARRED", *value),
        ThreadMutation::Label {
            label_id, value, ..
        } => (label_id.as_str(), *value),
    };
    if value {
        (vec![label.to_string()], vec![])
    } else {
        (vec![], vec![label.to_string()])
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Mutex as StdMutex,
    };

    use async_trait::async_trait;
    use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};

    use super::*;

    #[tokio::test]
    async fn database_blocking_returns_an_error_after_runtime_shutdown() {
        let database = Arc::new(Database::open_memory());
        let stopped = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let handle = stopped.handle().clone();
        stopped.shutdown_background();
        let _runtime = handle.enter();
        let result = database_blocking(&database, |_| Ok(())).await;
        assert!(matches!(result, Err(DatabaseError::TaskCancelled)));
    }

    use crate::{
        mime::{MimeBody, MimeHeader, MimePart, RawMessage},
        provider::{SyncBatch, ThreadPage},
    };

    fn offline_service() -> SyncService {
        let credential = crate::auth::OAuthCredential::in_memory_for_test(
            "http://127.0.0.1:9/token",
            crate::auth::Tokens {
                access_token: "token".into(),
                refresh_token: Some("refresh".into()),
                expires_at: u64::MAX,
            },
        );
        SyncService::new(
            Arc::new(Database::open_memory()),
            AccountAuth::Gmail(credential),
        )
    }

    #[tokio::test(start_paused = true)]
    async fn a_staggered_account_starts_after_its_delay() {
        let service = offline_service();
        let started = tokio::time::Instant::now();
        service
            .wait_for_staggered_start(Duration::from_secs(3))
            .await;
        assert_eq!(started.elapsed(), Duration::from_secs(3));
    }

    #[tokio::test(start_paused = true)]
    async fn prioritizing_an_account_ends_its_startup_wait_early() {
        let service = offline_service();
        let waiting = service.clone();
        let start = tokio::spawn(async move {
            waiting
                .wait_for_staggered_start(Duration::from_secs(60))
                .await;
        });
        tokio::task::yield_now().await;
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert!(!start.is_finished());

        service.prioritize();
        tokio::time::timeout(Duration::from_millis(1), start)
            .await
            .expect("the account starts as soon as it is prioritized")
            .unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn prioritizing_before_the_wait_begins_is_not_lost() {
        let service = offline_service();
        service.prioritize();
        let started = tokio::time::Instant::now();
        service
            .wait_for_staggered_start(Duration::from_secs(60))
            .await;
        assert_eq!(started.elapsed(), Duration::ZERO);
    }

    #[tokio::test(start_paused = true)]
    async fn only_one_account_runs_background_backfill_at_a_time() {
        let activity = SyncActivity::default();
        let first = activity.background_slot().await;

        let waiting = activity.clone();
        let second = tokio::spawn(async move { waiting.background_slot().await });
        tokio::time::sleep(Duration::from_secs(60)).await;
        assert!(!second.is_finished(), "a second account must wait its turn");

        drop(first);
        let second = tokio::time::timeout(Duration::from_secs(1), second)
            .await
            .expect("the next account starts once the slot frees")
            .unwrap();
        drop(second);
    }

    #[tokio::test(start_paused = true)]
    async fn background_backfill_waits_for_user_initiated_work() {
        let activity = SyncActivity::default();
        let user = activity.user_work();
        let other_user = activity.user_work();

        let waiting = activity.clone();
        let backfill = tokio::spawn(async move { waiting.background_slot().await });
        tokio::time::sleep(Duration::from_secs(60)).await;
        assert!(!backfill.is_finished(), "backfill yields to the user");

        drop(user);
        tokio::time::sleep(Duration::from_secs(60)).await;
        assert!(
            !backfill.is_finished(),
            "every user action must finish first"
        );

        drop(other_user);
        let _slot = tokio::time::timeout(Duration::from_secs(1), backfill)
            .await
            .expect("backfill resumes once the user is idle")
            .unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn backfill_that_took_the_slot_gives_way_to_user_work_that_arrived_meanwhile() {
        let activity = SyncActivity::default();
        let held = activity.background_slot().await;

        let waiting = activity.clone();
        let backfill = tokio::spawn(async move { waiting.background_slot().await });
        tokio::task::yield_now().await;
        // The user acts while backfill is still queued for the slot.
        let user = activity.user_work();
        drop(held);
        tokio::time::sleep(Duration::from_secs(60)).await;
        assert!(!backfill.is_finished());

        drop(user);
        let _slot = tokio::time::timeout(Duration::from_secs(1), backfill)
            .await
            .expect("backfill resumes after the user finishes")
            .unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn a_manual_refresh_counts_as_user_work_until_it_finishes() {
        let service = offline_service();
        let activity = service.activity.clone();
        assert!(
            tokio::time::timeout(Duration::from_secs(1), activity.wait_for_user_idle())
                .await
                .is_ok()
        );

        // An empty query returns early; the guard must still drop afterwards.
        let _ = service.backfill_search("  ").await;
        let _ = service.sync_if_stale().await;
        assert!(
            tokio::time::timeout(Duration::from_secs(1), activity.wait_for_user_idle())
                .await
                .is_ok()
        );
    }

    #[tokio::test(flavor = "current_thread")]
    async fn retirement_waits_for_started_blocking_mail_work() {
        let service = offline_service();
        let (started, entered) = tokio::sync::oneshot::channel();
        let (release, blocked) = std::sync::mpsc::channel();
        let async_thread = std::thread::current().id();
        let run = tokio::spawn({
            let service = service.clone();
            async move {
                service
                    .exclusive(mail_work::run(move || {
                        started.send(std::thread::current().id()).unwrap();
                        // Bounded even if the test fails before releasing this job.
                        blocked.recv_timeout(Duration::from_secs(5)).unwrap();
                        Ok(())
                    }))
                    .await
            }
        });
        assert_ne!(entered.await.unwrap(), async_thread);

        let retire = service.retire();
        tokio::pin!(retire);
        assert!(
            std::future::poll_fn(|cx| {
                std::task::Poll::Ready(retire.as_mut().poll(cx).is_pending())
            })
            .await
        );
        // Retirement cancels the caller, but the worker still owns the gate.
        assert!(run.await.unwrap().is_none());
        assert!(service.gate.try_lock().is_err());

        release.send(()).unwrap();
        tokio::time::timeout(Duration::from_secs(5), retire)
            .await
            .unwrap();
        assert!(service.gate.try_lock().is_ok());
    }

    #[tokio::test]
    async fn retiring_an_account_drops_a_run_in_flight_on_another_clone_before_it_writes() {
        let service = offline_service();
        let foreground = service.clone();
        let writes = Arc::new(AtomicUsize::new(0));
        let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
        let (provider_tx, provider_rx) = tokio::sync::oneshot::channel::<()>();
        let run = tokio::spawn({
            let writes = Arc::clone(&writes);
            async move {
                foreground
                    .exclusive(async {
                        entered_tx.send(()).unwrap();
                        // Waiting on the provider, then writing what it returned.
                        let _ = provider_rx.await;
                        writes.fetch_add(1, Ordering::SeqCst);
                    })
                    .await
            }
        });
        entered_rx.await.unwrap();

        tokio::time::timeout(Duration::from_secs(5), service.retire())
            .await
            .expect("retire waits only for the run to stop");
        let _ = provider_tx.send(());
        assert_eq!(run.await.unwrap(), None);
        assert_eq!(writes.load(Ordering::SeqCst), 0);

        // Later runs on any clone don't start.
        let later = service
            .clone()
            .exclusive(async { writes.fetch_add(1, Ordering::SeqCst) })
            .await;
        assert_eq!(later, None);
        assert_eq!(writes.load(Ordering::SeqCst), 0);
        let error = service.sync().await.unwrap_err();
        assert!(error.contains(ACCOUNT_REMOVED), "{error}");
    }

    #[tokio::test]
    async fn overlapping_refreshes_share_one_result_and_survive_the_first_caller_closing() {
        let service = offline_service();
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let (finish_tx, finish_rx) = tokio::sync::oneshot::channel();
        let first = tokio::spawn({
            let service = service.clone();
            async move {
                service
                    .share_inbox_check(false, async {
                        started_tx.send(()).unwrap();
                        finish_rx.await.unwrap();
                        Err(ProviderError::RetryableServer("busy".into()))
                    })
                    .await
            }
        });
        started_rx.await.unwrap();

        use futures::FutureExt;
        let must_join = || async {
            panic!("an overlapping request must join");
        };
        let mut refresh = Box::pin(service.share_inbox_check(false, must_join()));
        let mut catch_up = Box::pin(service.share_inbox_check(true, must_join()));
        assert!(refresh.as_mut().now_or_never().is_none());
        assert!(catch_up.as_mut().now_or_never().is_none());
        first.abort();
        finish_tx.send(()).unwrap();
        for result in [refresh.await, catch_up.await] {
            assert!(
                matches!(result, Err(ProviderError::RetryableServer(message)) if message == "busy")
            );
        }
        assert!(service
            .share_inbox_check(false, async { Ok(true) })
            .await
            .unwrap());
    }

    #[tokio::test]
    async fn inbox_request_interrupts_folder_io_and_can_use_the_sync_gate_immediately() {
        let service = offline_service();
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let folders = tokio::spawn({
            let service = service.clone();
            async move {
                service
                    .run_interruptible_folders(async {
                        started_tx.send(()).unwrap();
                        std::future::pending::<()>().await
                    })
                    .await
            }
        });
        started_rx.await.unwrap();

        let inbox = {
            let foreground = service.clone();
            service.share_inbox_check(false, async move {
                Ok(foreground.exclusive(async { true }).await.unwrap())
            })
        };
        assert!(tokio::time::timeout(Duration::from_secs(1), inbox)
            .await
            .unwrap()
            .unwrap());
        assert!(folders.await.unwrap().is_none());
        assert!(matches!(
            service.run_interruptible_folders(async { 7 }).await,
            Some(Ok(7))
        ));
    }

    #[tokio::test]
    async fn a_failed_removal_resumes_sync_for_the_account() {
        let service = offline_service();
        service.retire().await;
        service.resume();
        assert_eq!(service.clone().exclusive(async { 7 }).await, Some(7));
    }

    type ModifyCall = (Vec<String>, Vec<String>, Vec<String>);

    struct ContractProvider {
        invalidate_stale_cursor: AtomicBool,
        full_lists: AtomicUsize,
        thread_fetches: AtomicUsize,
        modifies: AtomicUsize,
        message_modifies: StdMutex<Vec<ModifyCall>>,
        fail_mutation: bool,
        permanently_fail_mutation: bool,
        reauth_mutation: bool,
        /// Return `InvalidOperation` from every mutation entry point — exactly
        /// what the IMAP provider's phase-2 `MailMutate` stubs do. Used by the
        /// mutation-queue regression test that pins the engine's handling of a
        /// provider that cannot mutate.
        invalid_operation_mutation: bool,
        /// Return `OperationRefused` (an uncoded IMAP `NO`) from every mutation.
        refused_mutation: bool,
        thread_messages: Option<Vec<RawMessage>>,
        /// `Some` makes the provider track label changes; `None` leaves the
        /// trait default (untracked, like Gmail).
        tracked_labels: Option<AtomicBool>,
    }

    impl ContractProvider {
        fn normal() -> Self {
            Self {
                invalidate_stale_cursor: AtomicBool::new(false),
                full_lists: AtomicUsize::new(0),
                thread_fetches: AtomicUsize::new(0),
                modifies: AtomicUsize::new(0),
                message_modifies: StdMutex::new(vec![]),
                fail_mutation: false,
                permanently_fail_mutation: false,
                reauth_mutation: false,
                invalid_operation_mutation: false,
                refused_mutation: false,
                thread_messages: None,
                tracked_labels: None,
            }
        }

        fn message() -> RawMessage {
            RawMessage {
                id: "message-1".into(),
                thread_id: "gmail-thread".into(),
                label_ids: vec!["INBOX".into(), "UNREAD".into()],
                snippet: "provider snippet".into(),
                internal_date: "1700000000000".into(),
                payload: MimePart {
                    mime_type: "text/plain".into(),
                    headers: vec![
                        MimeHeader {
                            name: "Subject".into(),
                            value: "Provider subject".into(),
                        },
                        MimeHeader {
                            name: "From".into(),
                            value: "sender@example.com".into(),
                        },
                    ],
                    body: MimeBody {
                        data: Some(URL_SAFE_NO_PAD.encode("provider body")),
                        ..Default::default()
                    },
                    ..Default::default()
                },
            }
        }
    }

    #[async_trait]
    impl MailSync for ContractProvider {
        fn take_labels_changed(&self) -> Option<bool> {
            self.tracked_labels
                .as_ref()
                .map(|flag| flag.swap(false, Ordering::SeqCst))
        }

        async fn baseline_cursor(&self) -> ProviderResult<SyncCursor> {
            Ok(SyncCursor::new("current"))
        }

        async fn list_inbox(&self, page: Option<&str>) -> ProviderResult<ThreadPage> {
            assert!(page.is_none());
            self.full_lists.fetch_add(1, Ordering::SeqCst);
            Ok(ThreadPage {
                thread_ids: vec!["gmail-thread".into()],
                next: None,
            })
        }

        async fn search(&self, query: &str, page: Option<&str>) -> ProviderResult<ThreadPage> {
            assert_eq!(query, "126");
            assert!(page.is_none());
            Ok(ThreadPage {
                thread_ids: vec!["gmail-thread".into()],
                next: None,
            })
        }

        async fn fetch_thread(&self, id: &str) -> ProviderResult<Vec<RawMessage>> {
            self.thread_fetches.fetch_add(1, Ordering::SeqCst);
            // Anything besides the one thread this fake Gmail actually
            // knows about — e.g. `Database::open_memory()`'s local-only
            // demo/welcome thread — isn't real Gmail mail, so a real
            // history/inbox reconciliation would 404 on it, same as here.
            if id != "gmail-thread" {
                return Err(ProviderError::NotFound);
            }
            Ok(self
                .thread_messages
                .clone()
                .unwrap_or_else(|| vec![Self::message()]))
        }

        async fn poll(&self, cursor: &SyncCursor) -> ProviderResult<SyncBatch> {
            if cursor.as_str() == "stale"
                && self.invalidate_stale_cursor.swap(false, Ordering::SeqCst)
            {
                return Err(ProviderError::InvalidCursor);
            }
            Ok(SyncBatch {
                changed_threads: vec![],
                cursor: SyncCursor::new("current"),
                more: false,
            })
        }
    }

    #[async_trait]
    impl MailMutate for ContractProvider {
        async fn modify_thread(
            &self,
            _id: &str,
            _add: &[String],
            _remove: &[String],
        ) -> ProviderResult<()> {
            self.modifies.fetch_add(1, Ordering::SeqCst);
            if self.permanently_fail_mutation {
                Err(ProviderError::PermanentClientRejection(
                    "invalid label".into(),
                ))
            } else if self.invalid_operation_mutation {
                Err(ProviderError::InvalidOperation(
                    "mutations not supported until phase 3".into(),
                ))
            } else if self.refused_mutation {
                Err(ProviderError::OperationRefused(
                    "System Error (Failure)".into(),
                ))
            } else if self.reauth_mutation {
                Err(ProviderError::ReauthenticationRequired(
                    "invalid_grant".into(),
                ))
            } else if self.fail_mutation {
                Err(ProviderError::RetryableServer("rate limited".into()))
            } else {
                Ok(())
            }
        }

        async fn modify_messages(
            &self,
            ids: &[String],
            add: &[String],
            remove: &[String],
        ) -> ProviderResult<()> {
            self.modifies.fetch_add(1, Ordering::SeqCst);
            self.message_modifies.lock().unwrap().push((
                ids.to_vec(),
                add.to_vec(),
                remove.to_vec(),
            ));
            if self.permanently_fail_mutation {
                Err(ProviderError::PermanentClientRejection(
                    "invalid label".into(),
                ))
            } else if self.invalid_operation_mutation {
                Err(ProviderError::InvalidOperation(
                    "mutations not supported until phase 3".into(),
                ))
            } else if self.refused_mutation {
                Err(ProviderError::OperationRefused(
                    "System Error (Failure)".into(),
                ))
            } else if self.reauth_mutation {
                Err(ProviderError::ReauthenticationRequired(
                    "persistent 401".into(),
                ))
            } else if self.fail_mutation {
                Err(ProviderError::RetryableServer("rate limited".into()))
            } else {
                Ok(())
            }
        }

        async fn list_labels(&self) -> ProviderResult<Vec<Label>> {
            Ok(vec![])
        }

        async fn create_label(&self, _name: &str) -> ProviderResult<Label> {
            unreachable!()
        }

        async fn update_label(&self, _id: &str, _name: &str) -> ProviderResult<Label> {
            unreachable!()
        }

        async fn delete_label(&self, _id: &str) -> ProviderResult<()> {
            unreachable!()
        }
    }

    type RecordedActivity = Arc<StdMutex<Vec<(String, bool)>>>;

    fn recording_activity() -> (SyncActivity, RecordedActivity) {
        let events = Arc::new(StdMutex::new(Vec::new()));
        let recorded = Arc::clone(&events);
        let activity = SyncActivity::with_listener(move |account_id, active| {
            recorded
                .lock()
                .unwrap()
                .push((account_id.to_string(), active));
        });
        (activity, events)
    }

    #[test]
    fn sync_activity_reports_each_accounts_first_start_and_last_finish() {
        let (activity, events) = recording_activity();

        let first = activity.begin("a@example.com");
        let overlapping = activity.begin("a@example.com");
        let other = activity.begin("b@example.com");
        assert_eq!(
            activity.active_accounts(),
            ["a@example.com", "b@example.com"]
        );

        drop(first);
        assert_eq!(
            activity.active_accounts(),
            ["a@example.com", "b@example.com"]
        );
        drop(other);
        drop(overlapping);
        assert!(activity.active_accounts().is_empty());

        assert_eq!(
            *events.lock().unwrap(),
            [
                ("a@example.com".to_string(), true),
                ("b@example.com".to_string(), true),
                ("b@example.com".to_string(), false),
                ("a@example.com".to_string(), false),
            ]
        );
    }

    #[tokio::test]
    async fn due_snooze_checks_provider_trash_and_empty_evidence_before_returning() {
        for evidence in ["TRASH", "empty", "safe"] {
            let database = Arc::new(Database::open_memory());
            database.adopt_account("work@example.com").unwrap();
            let initial = ContractProvider::normal();
            sync_with(&database, "work@example.com", &initial)
                .await
                .unwrap();
            let id = "work@example.com:gmail-thread".to_string();
            let mut record = database
                .snooze_threads(&[id.clone()], "2099-01-01T09:00:00Z")
                .unwrap()
                .remove(0);
            record.until = "2000-01-01T09:00:00Z".into();
            database.upsert_synced_snooze(&record).unwrap();
            let mut message = ContractProvider::message();
            if evidence == "TRASH" {
                message.label_ids = vec!["TRASH".into()];
            }
            let provider = ContractProvider {
                thread_messages: Some(if evidence == "empty" {
                    vec![]
                } else {
                    vec![message]
                }),
                ..ContractProvider::normal()
            };
            let result = sync_with(&database, "work@example.com", &provider).await;
            let saved = database
                .list_snooze_records(Some("work@example.com"))
                .unwrap()
                .remove(0);
            if evidence == "empty" {
                assert!(result.is_err());
                assert_eq!(saved.state, "active");
                assert!(database.get_thread(&id).unwrap().thread.archived);
            } else {
                result.unwrap();
                assert_eq!(
                    saved.state,
                    if evidence == "TRASH" {
                        "cancelled"
                    } else {
                        "returned"
                    }
                );
                assert_eq!(
                    database.get_thread(&id).unwrap().thread.archived,
                    evidence == "TRASH"
                );
            }
            assert_eq!(
                provider.modifies.load(Ordering::SeqCst),
                if evidence == "safe" { 2 } else { 1 }
            );
        }
    }

    #[tokio::test]
    async fn a_sync_reports_activity_while_it_runs_and_a_retired_account_reports_none() {
        let credential = crate::auth::OAuthCredential::in_memory_for_test(
            "http://127.0.0.1:9/token",
            crate::auth::Tokens {
                access_token: "token".into(),
                refresh_token: Some("refresh".into()),
                expires_at: u64::MAX,
            },
        );
        let database = Arc::new(Database::open_memory());
        let (activity, events) = recording_activity();
        let service = SyncService::new(Arc::clone(&database), AccountAuth::Gmail(credential))
            .with_activity(activity.clone());
        let account_id = service.account_id();
        // A paused account syncs without contacting the provider.
        database.adopt_account(&account_id).unwrap();
        database
            .mark_account_needs_reauth(&account_id, "revoked")
            .unwrap();

        service.sync().await.unwrap();
        assert_eq!(
            *events.lock().unwrap(),
            [(account_id.clone(), true), (account_id.clone(), false)]
        );
        assert!(activity.active_accounts().is_empty());

        service.retire().await;
        events.lock().unwrap().clear();
        assert!(service.sync().await.is_err());
        assert!(events.lock().unwrap().is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn an_undisturbed_wait_sleeps_out_the_backed_off_delay() {
        let started = tokio::time::Instant::now();

        let delay = wait_for_next_poll(
            &watch::Sender::new(false),
            &watch::Sender::new(false),
            &Notify::new(),
            true,
            MAX_POLL_INTERVAL,
            Duration::ZERO,
        )
        .await;

        assert_eq!(delay, MAX_POLL_INTERVAL);
        assert_eq!(started.elapsed(), MAX_POLL_INTERVAL);
    }

    #[tokio::test(start_paused = true)]
    async fn foregrounding_does_not_shorten_a_failed_polls_backoff() {
        let foreground = Arc::new(watch::Sender::new(false));
        let started = tokio::time::Instant::now();
        let waiter = tokio::spawn({
            let foreground = foreground.clone();
            async move {
                wait_for_next_poll(
                    &foreground,
                    &watch::Sender::new(false),
                    &Notify::new(),
                    false,
                    MAX_POLL_INTERVAL,
                    Duration::ZERO,
                )
                .await
            }
        });
        tokio::time::sleep(Duration::from_secs(60)).await;
        foreground.send_replace(true);
        assert_eq!(waiter.await.unwrap(), MAX_POLL_INTERVAL);
        assert_eq!(started.elapsed(), MAX_POLL_INTERVAL);
    }

    #[tokio::test]
    async fn a_catch_up_leaves_a_rate_limited_account_alone_until_its_backoff_ends() {
        let service = offline_service();
        let account = service.account_id();
        // A paused account syncs without contacting the provider, so an
        // attempt shows only as the recorded attempt time.
        service.database.adopt_account(&account).unwrap();
        service
            .database
            .mark_account_needs_reauth(&account, "revoked")
            .unwrap();
        let attempted = || service.last_attempt.lock().unwrap().is_some();

        let refused: ProviderResult<()> = Err(ProviderError::RetryableServer(
            "403 Forbidden: Quota exceeded".into(),
        ));
        service.record_backoff(&refused, Instant::now());
        service.sync_if_stale().await.unwrap();
        assert!(
            !attempted(),
            "returning to the window doesn't ask a rate-limited server again"
        );

        // The backoff has run out.
        service.record_backoff(&refused, Instant::now() - MAX_POLL_INTERVAL);
        service.sync_if_stale().await.unwrap();
        assert!(attempted());
    }

    #[test]
    fn only_a_refused_sync_backs_off_catch_ups() {
        let service = offline_service();
        let now = Instant::now();
        service.record_backoff(
            &ProviderResult::<()>::Err(ProviderError::RetryableServer("503".into())),
            now,
        );
        assert!(service.backing_off(now + MAX_POLL_INTERVAL - Duration::from_secs(1)));
        assert!(!service.backing_off(now + MAX_POLL_INTERVAL));
        service.record_backoff(&ProviderResult::<()>::Ok(()), now);
        assert!(!service.backing_off(now));
        service.record_backoff(
            &ProviderResult::<()>::Err(ProviderError::TransientTransport("offline".into())),
            now,
        );
        assert!(!service.backing_off(now));
    }

    #[test]
    fn a_throttled_folder_round_extends_the_backoff_and_never_clears_one() {
        let service = offline_service();
        let now = Instant::now();
        let busy = ProviderError::RetryableServer("[LIMIT] slow down".into());
        service.extend_backoff(&busy, now);
        assert!(service.backing_off(now + MAX_POLL_INTERVAL - Duration::from_secs(1)));
        assert!(!service.backing_off(now + MAX_POLL_INTERVAL));
        // Other failures neither start nor clear a backoff.
        service.extend_backoff(&ProviderError::TransientTransport("offline".into()), now);
        service.extend_backoff(&ProviderError::InvalidOperation("bad".into()), now);
        assert!(service.backing_off(now));
        // An earlier throttle never shortens a later one.
        service.extend_backoff(&busy, now - Duration::from_secs(100));
        assert!(service.backing_off(now + MAX_POLL_INTERVAL - Duration::from_secs(1)));
        // A later one lengthens it.
        let later = now + Duration::from_secs(100);
        service.extend_backoff(&busy, later);
        assert!(service.backing_off(later + MAX_POLL_INTERVAL - Duration::from_secs(1)));
        // Without any throttle, other errors leave it unset.
        let fresh = offline_service();
        fresh.extend_backoff(&ProviderError::TransientTransport("x".into()), now);
        assert!(!fresh.backing_off(now));
    }

    #[test]
    fn polling_backoff_uses_structured_rate_limit_classification() {
        assert_eq!(
            next_poll_delay(
                MIN_POLL_INTERVAL,
                0,
                Err(ProviderError::RetryableServer("rate limited".into())),
                false,
                false
            ),
            MAX_POLL_INTERVAL
        );
        assert_eq!(
            next_poll_delay(
                MIN_POLL_INTERVAL,
                0,
                Err(ProviderError::Other(
                    "display text happens to mention rate limit".into(),
                )),
                false,
                false
            ),
            POLL_FAILURE_RETRY_INTERVAL
        );
    }

    #[test]
    fn active_mail_keeps_thirty_second_checks_and_background_mail_backs_off() {
        let status = || SyncStatus {
            state: "idle",
            last_successful_sync: None,
            cursor: None,
            pending_mutations: 0,
            failed_mutations: vec![],
            quarantined_messages: vec![],
            error: None,
            fetch_errors: vec![],
        };
        for interval in [MIN_POLL_INTERVAL, ACTIVE_POLL_INTERVAL, MAX_POLL_INTERVAL] {
            assert_eq!(
                next_poll_delay(interval, 0, Ok(status()), true, false),
                ACTIVE_POLL_INTERVAL
            );
        }
        let mut interval = ACTIVE_POLL_INTERVAL;
        for expected in [60, 120, 240, 300, 300] {
            interval = next_poll_delay(interval, 0, Ok(status()), false, false);
            assert_eq!(interval, Duration::from_secs(expected));
        }
        // Focus must not bypass failure backoff or delay queued outgoing changes.
        assert_eq!(
            next_poll_delay(
                MIN_POLL_INTERVAL,
                0,
                Err(ProviderError::RetryableServer("limited".into())),
                true,
                false
            ),
            MAX_POLL_INTERVAL
        );
        assert_eq!(
            next_poll_delay(
                MIN_POLL_INTERVAL,
                0,
                Err(ProviderError::TransientTransport("offline".into())),
                true,
                false
            ),
            POLL_FAILURE_RETRY_INTERVAL
        );
        assert_eq!(
            next_poll_delay(MAX_POLL_INTERVAL, 1, Ok(status()), true, false),
            MIN_POLL_INTERVAL
        );
        // Progress (draining mutations) or newly queued mutations keep the fast
        // 15s cadence, whereas stuck mutations (pending count unchanged) fall back
        // to normal foreground/background backoff instead of polling every 15s.
        let status_with_pending = |pending_mutations| SyncStatus {
            pending_mutations,
            ..status()
        };
        assert_eq!(
            next_poll_delay(
                MAX_POLL_INTERVAL,
                0,
                Ok(status_with_pending(2)),
                true,
                false
            ),
            MIN_POLL_INTERVAL
        );
        assert_eq!(
            next_poll_delay(
                MIN_POLL_INTERVAL,
                3,
                Ok(status_with_pending(2)),
                false,
                false
            ),
            MIN_POLL_INTERVAL
        );
        assert_eq!(
            next_poll_delay(
                MIN_POLL_INTERVAL,
                2,
                Ok(status_with_pending(2)),
                true,
                false
            ),
            ACTIVE_POLL_INTERVAL
        );
        assert_eq!(
            next_poll_delay(
                ACTIVE_POLL_INTERVAL,
                2,
                Ok(status_with_pending(2)),
                false,
                false
            ),
            Duration::from_secs(60)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn foregrounding_shortens_a_backed_off_wait_and_backgrounding_preserves_it() {
        let foreground = Arc::new(watch::Sender::new(false));
        let started = tokio::time::Instant::now();
        let waiter = tokio::spawn({
            let foreground = foreground.clone();
            async move {
                wait_for_next_poll(
                    &foreground,
                    &watch::Sender::new(false),
                    &Notify::new(),
                    true,
                    MAX_POLL_INTERVAL,
                    Duration::ZERO,
                )
                .await
            }
        });
        tokio::time::sleep(Duration::from_secs(60)).await;
        foreground.send_replace(true);
        assert_eq!(waiter.await.unwrap(), ACTIVE_POLL_INTERVAL);
        assert_eq!(started.elapsed(), Duration::from_secs(90));

        let foreground = Arc::new(watch::Sender::new(true));
        let started = tokio::time::Instant::now();
        let waiter = tokio::spawn({
            let foreground = foreground.clone();
            async move {
                wait_for_next_poll(
                    &foreground,
                    &watch::Sender::new(false),
                    &Notify::new(),
                    true,
                    ACTIVE_POLL_INTERVAL,
                    Duration::ZERO,
                )
                .await
            }
        });
        tokio::time::sleep(Duration::from_secs(5)).await;
        foreground.send_replace(false);
        assert_eq!(waiter.await.unwrap(), ACTIVE_POLL_INTERVAL);
        assert_eq!(started.elapsed(), ACTIVE_POLL_INTERVAL);
    }

    fn idle_status(pending_mutations: i64) -> SyncStatus {
        SyncStatus {
            state: "idle",
            last_successful_sync: None,
            cursor: None,
            pending_mutations,
            failed_mutations: vec![],
            quarantined_messages: vec![],
            error: None,
            fetch_errors: vec![],
        }
    }

    #[test]
    fn a_connected_idle_watch_stretches_the_fallback_poll_in_either_focus_state() {
        for foreground in [true, false] {
            for current in [MIN_POLL_INTERVAL, ACTIVE_POLL_INTERVAL, MAX_POLL_INTERVAL] {
                assert_eq!(
                    next_poll_delay(current, 0, Ok(idle_status(0)), foreground, true),
                    IDLE_FALLBACK_POLL_INTERVAL
                );
            }
            // Stuck mutations (count unchanged) still get the idle fallback.
            assert_eq!(
                next_poll_delay(
                    ACTIVE_POLL_INTERVAL,
                    2,
                    Ok(idle_status(2)),
                    foreground,
                    true
                ),
                IDLE_FALLBACK_POLL_INTERVAL
            );
            // Pending mutations that progressed keep the fast cadence.
            assert_eq!(
                next_poll_delay(
                    IDLE_FALLBACK_POLL_INTERVAL,
                    3,
                    Ok(idle_status(2)),
                    foreground,
                    true
                ),
                MIN_POLL_INTERVAL
            );
            // Errors are unaffected by IDLE.
            assert_eq!(
                next_poll_delay(
                    MIN_POLL_INTERVAL,
                    0,
                    Err(ProviderError::RetryableServer("busy".into())),
                    foreground,
                    true
                ),
                MAX_POLL_INTERVAL
            );
            assert_eq!(
                next_poll_delay(
                    MIN_POLL_INTERVAL,
                    0,
                    Err(ProviderError::TransientTransport("offline".into())),
                    foreground,
                    true
                ),
                POLL_FAILURE_RETRY_INTERVAL
            );
        }
        // Without IDLE the cadence is unchanged.
        assert_eq!(
            next_poll_delay(MIN_POLL_INTERVAL, 0, Ok(idle_status(0)), true, false),
            ACTIVE_POLL_INTERVAL
        );
    }

    #[tokio::test(start_paused = true)]
    async fn losing_idle_pulls_a_long_fallback_wait_in_to_the_normal_cadence() {
        let idle = Arc::new(watch::Sender::new(true));
        let started = tokio::time::Instant::now();
        let waiter = tokio::spawn({
            let idle = idle.clone();
            async move {
                wait_for_next_poll(
                    &watch::Sender::new(false),
                    &idle,
                    &Notify::new(),
                    true,
                    IDLE_FALLBACK_POLL_INTERVAL,
                    Duration::ZERO,
                )
                .await
            }
        });
        tokio::time::sleep(Duration::from_secs(60)).await;
        idle.send_replace(false);
        assert_eq!(waiter.await.unwrap(), ACTIVE_POLL_INTERVAL);
        assert_eq!(
            started.elapsed(),
            Duration::from_secs(60) + ACTIVE_POLL_INTERVAL
        );
    }

    #[tokio::test(start_paused = true)]
    async fn losing_idle_does_not_bypass_a_failed_polls_backoff() {
        let idle = Arc::new(watch::Sender::new(true));
        let started = tokio::time::Instant::now();
        let waiter = tokio::spawn({
            let idle = idle.clone();
            async move {
                wait_for_next_poll(
                    &watch::Sender::new(false),
                    &idle,
                    &Notify::new(),
                    false,
                    MAX_POLL_INTERVAL,
                    Duration::ZERO,
                )
                .await
            }
        });
        tokio::time::sleep(Duration::from_secs(10)).await;
        idle.send_replace(false);
        assert_eq!(waiter.await.unwrap(), MAX_POLL_INTERVAL);
        assert_eq!(started.elapsed(), MAX_POLL_INTERVAL);
    }

    #[tokio::test(start_paused = true)]
    async fn foregrounding_while_idle_is_connected_keeps_the_long_fallback_wait() {
        let foreground = Arc::new(watch::Sender::new(false));
        let started = tokio::time::Instant::now();
        let waiter = tokio::spawn({
            let foreground = foreground.clone();
            async move {
                wait_for_next_poll(
                    &foreground,
                    &watch::Sender::new(true),
                    &Notify::new(),
                    true,
                    IDLE_FALLBACK_POLL_INTERVAL,
                    Duration::ZERO,
                )
                .await
            }
        });
        tokio::time::sleep(Duration::from_secs(5)).await;
        foreground.send_replace(true);
        assert_eq!(waiter.await.unwrap(), IDLE_FALLBACK_POLL_INTERVAL);
        assert_eq!(started.elapsed(), IDLE_FALLBACK_POLL_INTERVAL);
    }

    #[test]
    fn folder_polling_slows_only_in_the_steady_state() {
        assert_eq!(imap_folder_delay(true, false, 0), IMAP_FOLDER_POLL_INTERVAL);
        assert_eq!(
            imap_folder_delay(false, false, 0),
            IMAP_BACKGROUND_FOLDER_INTERVAL
        );
        assert_eq!(
            imap_folder_delay(true, true, 0),
            IMAP_STEADY_FOLDER_POLL_INTERVAL
        );
        assert_eq!(
            imap_folder_delay(false, true, 0),
            IMAP_STEADY_BACKGROUND_FOLDER_INTERVAL
        );
        assert!(IMAP_STEADY_FOLDER_POLL_INTERVAL > IMAP_FOLDER_POLL_INTERVAL);
        assert!(IMAP_STEADY_BACKGROUND_FOLDER_INTERVAL > IMAP_BACKGROUND_FOLDER_INTERVAL);
    }

    #[test]
    fn folder_failures_double_the_delay_up_to_the_cap() {
        let secs = Duration::from_secs;
        // Foreground: 30s base -> 60, 120, 240, 480, then 900 (cap, exact at
        // 30 * 2^5 = 960 > 900).
        for (failures, expected) in [(1, 60), (2, 120), (3, 240), (4, 480), (5, 900), (6, 900)] {
            assert_eq!(imap_folder_delay(true, false, failures), secs(expected));
        }
        // Background: 120s base -> 240, 480, then 900 (960 is over the cap).
        for (failures, expected) in [(1, 240), (2, 480), (3, 900), (4, 900)] {
            assert_eq!(imap_folder_delay(false, false, failures), secs(expected));
        }
        // The steady flag does not matter once failing.
        assert_eq!(
            imap_folder_delay(true, true, 1),
            imap_folder_delay(true, false, 1)
        );
        // Exactly at the cap: 15 minutes is reachable and not exceeded.
        assert_eq!(IMAP_FOLDER_MAX_FAILURE_DELAY, secs(900));
        // Far past the cap, including counts that would overflow a shift.
        for failures in [20, 21, 31, 32, 33, 64, 1000, u32::MAX] {
            for foreground in [true, false] {
                assert_eq!(
                    imap_folder_delay(foreground, false, failures),
                    IMAP_FOLDER_MAX_FAILURE_DELAY
                );
            }
        }
        // Delay never shrinks as failures accumulate.
        let mut previous = Duration::ZERO;
        for failures in 0..40 {
            let delay = imap_folder_delay(true, false, failures);
            assert!(delay >= previous);
            previous = delay;
        }
    }

    #[tokio::test]
    async fn the_notification_watch_marks_idle_active_only_while_established() {
        let idle = Arc::new(watch::Sender::new(false));
        let changed = Arc::new(Notify::new());
        let hints = Arc::new(AtomicU64::new(0));
        let (ready_tx, ready_rx) = tokio::sync::oneshot::channel::<()>();
        let (release_tx, release_rx) = tokio::sync::oneshot::channel::<()>();
        let task = tokio::spawn({
            let (idle, changed, hints) = (idle.clone(), changed.clone(), hints.clone());
            async move {
                watch_with_idle_flag(&idle, &changed, &hints, |watch| async move {
                    watch.idle_started();
                    let _ = ready_tx.send(());
                    let _ = release_rx.await;
                    Err(ProviderError::TransientTransport("disconnected".into()))
                })
                .await
            }
        });
        ready_rx.await.unwrap();
        assert!(*idle.borrow(), "idle_started marks the watch established");
        assert_eq!(hints.load(Ordering::Relaxed), 1, "and asks for a catch-up");
        changed.notified().await;
        release_tx.send(()).unwrap();
        assert!(task.await.unwrap().is_err());
        assert!(!*idle.borrow(), "an ended watch clears the flag");

        // Cancellation clears it too.
        let (ready_tx, ready_rx) = tokio::sync::oneshot::channel::<()>();
        let task = tokio::spawn({
            let (idle, changed, hints) = (idle.clone(), changed.clone(), hints.clone());
            async move {
                watch_with_idle_flag(&idle, &changed, &hints, |watch| async move {
                    watch.idle_started();
                    let _ = ready_tx.send(());
                    std::future::pending().await
                })
                .await
            }
        });
        ready_rx.await.unwrap();
        assert!(*idle.borrow());
        task.abort();
        let _ = task.await;
        assert!(!*idle.borrow());
    }

    #[tokio::test(start_paused = true)]
    async fn inbox_notifications_coalesce_and_wake_a_backed_off_background_poll() {
        let changes = Arc::new(Notify::new());
        let started = tokio::time::Instant::now();
        let waiter = tokio::spawn({
            let changes = changes.clone();
            async move {
                wait_for_next_poll(
                    &watch::Sender::new(false),
                    &watch::Sender::new(false),
                    &changes,
                    true,
                    MAX_POLL_INTERVAL,
                    Duration::ZERO,
                )
                .await
            }
        });
        tokio::time::sleep(Duration::from_secs(60)).await;
        for _ in 0..20 {
            changes.notify_one();
        }
        assert_eq!(waiter.await.unwrap(), MAX_POLL_INTERVAL);
        assert_eq!(
            started.elapsed(),
            Duration::from_secs(60) + MAIL_CHANGE_DEBOUNCE
        );
    }

    #[tokio::test(start_paused = true)]
    async fn inbox_notifications_do_not_bypass_a_failed_polls_retry_backoff() {
        let changes = Notify::new();
        changes.notify_one();
        let started = tokio::time::Instant::now();
        wait_for_next_poll(
            &watch::Sender::new(true),
            &watch::Sender::new(false),
            &changes,
            false,
            MAX_POLL_INTERVAL,
            Duration::ZERO,
        )
        .await;
        assert_eq!(started.elapsed(), MAX_POLL_INTERVAL);
    }

    #[tokio::test(start_paused = true)]
    async fn a_failed_removal_resumes_background_polling_without_replacing_the_task() {
        let service = offline_service();
        let account = service.account_id();
        service.database.adopt_account(&account).unwrap();
        // A paused credential avoids network calls while exercising the real loops.
        service
            .database
            .mark_account_needs_reauth(&account, "paused")
            .unwrap();
        let task = tokio::spawn(service.clone().polling_loop(true));
        tokio::time::sleep(Duration::from_secs(31)).await;
        let before = service
            .last_attempt
            .lock()
            .unwrap()
            .expect("first check ran");
        service.retire().await;
        tokio::time::sleep(MAX_POLL_INTERVAL).await;
        assert_eq!(*service.last_attempt.lock().unwrap(), Some(before));
        assert!(!task.is_finished());
        service.resume();
        tokio::time::sleep(Duration::from_secs(31)).await;
        assert_ne!(*service.last_attempt.lock().unwrap(), Some(before));
        task.abort();
        let _ = task.await;
    }

    #[tokio::test]
    async fn foreground_changes_are_shared_and_repeated_focus_does_not_restart_polling() {
        let service = offline_service();
        let mut foreground = service.foreground.subscribe();
        service.clone().set_foreground(true);
        foreground.changed().await.unwrap();
        assert!(*foreground.borrow_and_update());
        service.set_foreground(true);
        assert!(!foreground.has_changed().unwrap());
        service.set_foreground(false);
        assert!(foreground.has_changed().unwrap());
        assert!(!*foreground.borrow());
    }

    #[tokio::test(start_paused = true)]
    async fn notification_watch_reconnects_with_bounded_backoff_and_stops_when_dropped() {
        let attempts = Arc::new(StdMutex::new(Vec::new()));
        let started = tokio::time::Instant::now();
        let task = tokio::spawn({
            let attempts = attempts.clone();
            async move {
                retry_mail_watch(
                    || {
                        attempts.lock().unwrap().push(started.elapsed().as_secs());
                        async { Err(ProviderError::TransientTransport("disconnected".into())) }
                    },
                    |_| {},
                )
                .await;
            }
        });
        tokio::time::sleep(Duration::from_secs(766)).await;
        assert_eq!(*attempts.lock().unwrap(), [0, 15, 45, 105, 225, 465, 765]);
        task.abort();
        let _ = task.await;
        tokio::time::sleep(MAX_POLL_INTERVAL).await;
        assert_eq!(attempts.lock().unwrap().len(), 7);
    }

    #[tokio::test]
    async fn sync_reports_whether_local_mail_changed() {
        let database = Arc::new(Database::open_memory());
        let provider = ContractProvider::normal();

        // No cursor yet: the full sync rebuilds the local snapshot.
        assert!(sync_with(&database, "default", &provider).await.unwrap());
        // The follow-up incremental poll finds no changed threads.
        assert!(!sync_with(&database, "default", &provider).await.unwrap());
    }

    #[test]
    fn labels_are_refreshed_when_changed_or_when_the_provider_does_not_track_them() {
        let labelled = |tracked: Option<bool>| {
            let heard = Arc::new(StdMutex::new(Vec::new()));
            let sink = Arc::clone(&heard);
            let service = offline_service().with_labels_listener(move |account| {
                sink.lock().unwrap().push(account.to_string())
            });
            let provider = ContractProvider {
                tracked_labels: tracked.map(AtomicBool::new),
                ..ContractProvider::normal()
            };
            service.notify_labels_if_changed(&provider);
            // Taking cleared the flag, so a second sync with no edit is quiet.
            let first = heard.lock().unwrap().len();
            service.notify_labels_if_changed(&provider);
            let second = heard.lock().unwrap().len();
            (first, second)
        };
        assert_eq!(labelled(Some(true)), (1, 1));
        assert_eq!(labelled(Some(false)), (0, 0));
        // Untracked providers keep the refresh-after-every-sync behavior.
        assert_eq!(labelled(None), (1, 2));
    }

    #[test]
    fn the_fallback_view_flags_cover_every_mailbox() {
        let all = crate::db::MailViewFlags::all();
        assert!(all.inbox && all.sent && all.trash && all.all_mail && all.snoozed);
    }

    #[test]
    fn polls_notify_the_ui_only_when_something_changed() {
        assert!(!mail_changed(false, 0, 0));
        assert!(mail_changed(true, 0, 0));
        assert!(mail_changed(false, 0, 1));
    }

    #[tokio::test]
    async fn provider_contract_imports_and_advances_cursor() {
        let database = Arc::new(Database::open_memory());
        let provider = ContractProvider::normal();
        sync_with(&database, "default", &provider).await.unwrap();
        assert_eq!(
            database.cursor("default").unwrap().as_deref(),
            Some("current")
        );
        assert_eq!(provider.full_lists.load(Ordering::SeqCst), 1);
        assert_eq!(
            database.list_threads(None).unwrap()[0].id,
            "default:gmail-thread"
        );
    }

    /// A provider that reports changes across two pages and, like Gmail,
    /// names its newest position on every page — including the first.
    struct PagedProvider {
        polls: StdMutex<Vec<String>>,
    }

    #[async_trait]
    impl MailSync for PagedProvider {
        async fn baseline_cursor(&self) -> ProviderResult<SyncCursor> {
            unreachable!()
        }

        async fn list_inbox(&self, _: Option<&str>) -> ProviderResult<ThreadPage> {
            unreachable!()
        }

        async fn fetch_thread(&self, id: &str) -> ProviderResult<Vec<RawMessage>> {
            let mut message = ContractProvider::message();
            message.id = id.into();
            message.thread_id = id.into();
            Ok(vec![message])
        }

        async fn poll(&self, cursor: &SyncCursor) -> ProviderResult<SyncBatch> {
            self.polls.lock().unwrap().push(cursor.as_str().into());
            Ok(match cursor.as_str() {
                // First page: more to come, so the position carries a token
                // alongside the newest history id.
                "start" => SyncBatch {
                    changed_threads: vec!["gmail-thread".into()],
                    cursor: SyncCursor::new("newest page-2"),
                    more: true,
                },
                // Final page: a page-free cursor, safe to persist.
                _ => SyncBatch {
                    changed_threads: vec!["gmail-thread".into()],
                    cursor: SyncCursor::new("newest"),
                    more: false,
                },
            })
        }
    }

    #[tokio::test]
    async fn a_multi_page_poll_persists_only_the_cursor_from_its_final_page() {
        let database = Arc::new(Database::open_memory());
        let provider = PagedProvider {
            polls: StdMutex::new(Vec::new()),
        };
        incremental_sync(&database, "default", &provider, &SyncCursor::new("start"))
            .await
            .unwrap();

        // The second request resumes from the first page's position rather
        // than restarting, and the persisted cursor is the page-free one.
        assert_eq!(
            *provider.polls.lock().unwrap(),
            vec!["start".to_string(), "newest page-2".to_string()]
        );
        assert_eq!(
            database.cursor("default").unwrap().as_deref(),
            Some("newest"),
            "persisting a mid-round cursor would skip the pages not yet read"
        );
    }

    /// A provider whose change listing always reports another page, either
    /// repeating the position it was asked for or minting a new one forever.
    struct EndlessPagesProvider {
        repeat_position: bool,
        polls: AtomicUsize,
    }

    #[async_trait]
    impl MailSync for EndlessPagesProvider {
        async fn baseline_cursor(&self) -> ProviderResult<SyncCursor> {
            unreachable!()
        }

        async fn list_inbox(&self, _: Option<&str>) -> ProviderResult<ThreadPage> {
            unreachable!()
        }

        async fn fetch_thread(&self, _: &str) -> ProviderResult<Vec<RawMessage>> {
            unreachable!("an unfinished round must not ingest anything")
        }

        async fn poll(&self, cursor: &SyncCursor) -> ProviderResult<SyncBatch> {
            let poll = self.polls.fetch_add(1, Ordering::SeqCst);
            Ok(SyncBatch {
                changed_threads: vec!["gmail-thread".into()],
                cursor: if self.repeat_position {
                    cursor.clone()
                } else {
                    SyncCursor::new(format!("start page-{poll}"))
                },
                more: true,
            })
        }
    }

    #[tokio::test]
    async fn a_poll_page_that_does_not_advance_requests_a_full_resync() {
        let database = Arc::new(Database::open_memory());
        let provider = EndlessPagesProvider {
            repeat_position: true,
            polls: AtomicUsize::new(0),
        };

        let result =
            incremental_sync(&database, "default", &provider, &SyncCursor::new("start")).await;

        assert!(matches!(result, Err(ProviderError::InvalidCursor)));
        assert_eq!(provider.polls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn an_incremental_round_that_never_ends_is_bounded() {
        let database = Arc::new(Database::open_memory());
        let provider = EndlessPagesProvider {
            repeat_position: false,
            polls: AtomicUsize::new(0),
        };

        let result =
            incremental_sync(&database, "default", &provider, &SyncCursor::new("start")).await;

        assert!(matches!(result, Err(ProviderError::InvalidCursor)));
        assert_eq!(
            provider.polls.load(Ordering::SeqCst),
            MAX_INCREMENTAL_SYNC_PAGES
        );
    }

    #[tokio::test]
    async fn remote_search_ingests_only_missing_archived_matches() {
        let database = Arc::new(Database::open_memory());
        let mut archived = ContractProvider::message();
        archived.label_ids.clear();
        archived.snippet = "Historical reference 126".into();
        archived.payload.body.data = Some(URL_SAFE_NO_PAD.encode("Historical reference 126"));
        let provider = ContractProvider {
            thread_messages: Some(vec![archived]),
            ..ContractProvider::normal()
        };

        search_and_ingest_missing(&database, "default", &provider, "126", 200)
            .await
            .unwrap();
        let report = search_and_ingest_missing(&database, "default", &provider, "126", 200)
            .await
            .unwrap();
        // A Gmail-shaped provider inherits the default report path: always
        // Complete, byte-identical ingest behaviour (its scan limit stays
        // unreported). No branching on provider kind was needed.
        assert_eq!(report.status, crate::provider::SearchReportStatus::Complete);
        assert_eq!(report.unsynced_mailboxes, 0);
        assert_eq!(report.skipped_over_cap, 0);

        let matches = database
            .search_threads(
                &crate::models::SearchThreadsRequest {
                    query: "126".into(),
                    limit: None,
                    offset: None,
                    include_archived: Some(true),
                },
                Some("default"),
            )
            .unwrap();
        assert_eq!(matches.len(), 1);
        assert!(matches[0].archived);
        assert_eq!(provider.thread_fetches.load(Ordering::SeqCst), 1);
    }

    /// Phase 5 run 5: a provider error during the backfill search still
    /// propagates as `Err` from `search_and_ingest_missing` (the command then
    /// surfaces the existing "unavailable" state), never a silent `Complete`.
    #[tokio::test]
    async fn a_search_error_propagates_from_the_backfill_path() {
        use crate::provider::{MailSync, ProviderError, ProviderResult, SyncBatch, ThreadPage};

        struct FailingSearch;

        #[async_trait::async_trait]
        impl MailSync for FailingSearch {
            async fn baseline_cursor(&self) -> ProviderResult<SyncCursor> {
                unreachable!()
            }
            async fn poll(&self, _cursor: &SyncCursor) -> ProviderResult<SyncBatch> {
                unreachable!()
            }
            async fn list_inbox(&self, _page: Option<&str>) -> ProviderResult<ThreadPage> {
                unreachable!()
            }
            async fn fetch_thread(&self, _id: &str) -> ProviderResult<Vec<RawMessage>> {
                unreachable!()
            }
            async fn search(
                &self,
                _query: &str,
                _page: Option<&str>,
            ) -> ProviderResult<ThreadPage> {
                Err(ProviderError::TransientTransport("offline".into()))
            }
        }

        let database = Arc::new(Database::open_memory());
        let got = search_and_ingest_missing(&database, "default", &FailingSearch, "126", 200).await;
        assert!(matches!(got, Err(ProviderError::TransientTransport(_))));
    }

    #[tokio::test]
    async fn malformed_message_is_quarantined_without_blocking_cursor_or_thread() {
        let database = Arc::new(Database::open_memory());
        let valid = ContractProvider::message();
        let mut malformed = valid.clone();
        malformed.id = "malformed-message".into();
        malformed.payload.body.data = Some("*** invalid base64 ***".into());
        let provider = ContractProvider {
            thread_messages: Some(vec![valid, malformed]),
            ..ContractProvider::normal()
        };

        sync_with(&database, "default", &provider).await.unwrap();

        assert_eq!(
            database.cursor("default").unwrap().as_deref(),
            Some("current")
        );
        assert_eq!(database.list_threads(None).unwrap().len(), 1);
        let status = database.sync_status("default").unwrap();
        assert_eq!(status.quarantined_messages.len(), 1);
        assert_eq!(
            status.quarantined_messages[0].message_id,
            "malformed-message"
        );
        assert!(status.quarantined_messages[0]
            .error
            .contains("Invalid Gmail base64url body"));

        database.dismiss_sync_problems().unwrap();
        assert!(database
            .sync_status("default")
            .unwrap()
            .quarantined_messages
            .is_empty());
        assert_eq!(database.list_threads(None).unwrap().len(), 1);
    }

    #[tokio::test]
    async fn successful_reingestion_clears_a_message_quarantine() {
        let database = Arc::new(Database::open_memory());
        let mut malformed = ContractProvider::message();
        malformed.payload.body.data = Some("*** invalid base64 ***".into());
        let malformed_provider = ContractProvider {
            thread_messages: Some(vec![malformed]),
            ..ContractProvider::normal()
        };
        ingest_threads(
            &database,
            "default",
            &malformed_provider,
            vec!["gmail-thread".into()],
        )
        .await
        .unwrap();
        assert_eq!(
            database
                .sync_status("default")
                .unwrap()
                .quarantined_messages
                .len(),
            1
        );

        ingest_threads(
            &database,
            "default",
            &ContractProvider::normal(),
            vec!["gmail-thread".into()],
        )
        .await
        .unwrap();
        assert!(database
            .sync_status("default")
            .unwrap()
            .quarantined_messages
            .is_empty());
    }

    #[tokio::test]
    async fn unsent_drafts_never_become_conversation_messages() {
        let database = Arc::new(Database::open_memory());
        let sent = ContractProvider::message();
        let mut draft = ContractProvider::message();
        draft.id = "draft-message".into();
        draft.label_ids = vec!["DRAFT".into()];
        let conversation = |database: &Database| {
            database
                .list_threads(None)
                .unwrap()
                .into_iter()
                .find(|thread| thread.provider_thread_id == sent.thread_id)
        };
        let provider = ContractProvider {
            thread_messages: Some(vec![sent.clone(), draft.clone()]),
            ..ContractProvider::normal()
        };
        ingest_threads(
            &database,
            "default",
            &provider,
            vec![sent.thread_id.clone()],
        )
        .await
        .unwrap();
        let detail = database
            .get_thread(&conversation(&database).unwrap().id)
            .unwrap();
        assert_eq!(
            detail
                .messages
                .iter()
                .map(|m| m.id.as_str())
                .collect::<Vec<_>>(),
            [sent.id.as_str()]
        );

        // A conversation holding only a draft is not a conversation.
        let draft_only = ContractProvider {
            thread_messages: Some(vec![draft]),
            ..ContractProvider::normal()
        };
        ingest_threads(
            &database,
            "default",
            &draft_only,
            vec![sent.thread_id.clone()],
        )
        .await
        .unwrap();
        assert!(conversation(&database).is_none());
    }

    fn dated_message(id: &str, received_millis: u64) -> crate::mime::RawMessage {
        let mut message = ContractProvider::message();
        message.id = id.into();
        message.internal_date = received_millis.to_string();
        message
    }

    #[test]
    fn thread_message_limit_keeps_the_newest_and_sets_aside_the_oldest() {
        let messages: Vec<_> = (0..=MAX_THREAD_MESSAGES)
            .map(|index| dated_message(&format!("message-{index}"), 1_000 + index as u64))
            .collect();

        let (normalized, quarantined) = normalize_thread(&messages);

        assert_eq!(normalized.len(), MAX_THREAD_MESSAGES);
        assert_eq!(normalized.first().unwrap().id, "message-1");
        assert_eq!(
            normalized.last().unwrap().id,
            format!("message-{MAX_THREAD_MESSAGES}")
        );
        assert_eq!(quarantined.len(), 1);
        assert_eq!(quarantined[0].0, "message-0");
        assert!(quarantined[0]
            .1
            .contains(&format!("more than {MAX_THREAD_MESSAGES} messages")));
    }

    #[test]
    fn normalized_thread_size_keeps_the_newest_messages_that_fit() {
        // Three ~10 MB messages, delivered out of order: only the newest fits.
        let large = |id: &str, received: u64| {
            let mut message = dated_message(id, received);
            message.snippet = "a".repeat(5 * 1024 * 1024);
            message
        };
        let messages = [
            large("middle", 2_000),
            large("newest", 3_000),
            large("oldest", 1_000),
        ];

        let (normalized, quarantined) = normalize_thread(&messages);

        assert_eq!(
            normalized.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["newest"]
        );
        let set_aside: Vec<_> = quarantined.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(set_aside, ["middle", "oldest"]);
        assert!(quarantined
            .iter()
            .all(|(_, error)| error.contains("larger than 16 MB")));
    }

    #[test]
    fn a_small_older_message_still_fits_after_a_large_one_is_set_aside() {
        // Two ~9 MB messages and a small one: the newer large one fits, the
        // older large one does not, and the small oldest one still does.
        let mut huge = dated_message("huge", 2_000);
        huge.snippet = "a".repeat(9 * 512 * 1024);
        let mut newest = huge.clone();
        newest.id = "newest".into();
        newest.internal_date = "3000".into();
        let small = dated_message("small", 1_000);

        let (normalized, quarantined) = normalize_thread(&[small, huge, newest]);

        // Kept messages stay in conversation order.
        assert_eq!(
            normalized.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(),
            ["small", "newest"]
        );
        assert_eq!(
            quarantined
                .iter()
                .map(|(id, _)| id.as_str())
                .collect::<Vec<_>>(),
            ["huge"]
        );
    }

    #[test]
    fn messages_without_a_receive_time_fall_back_to_provider_order() {
        let messages: Vec<_> = (0..=MAX_THREAD_MESSAGES)
            .map(|index| {
                let mut message = dated_message(&format!("message-{index}"), 0);
                message.internal_date = String::new();
                message
            })
            .collect();

        let (_, quarantined) = normalize_thread(&messages);

        assert_eq!(
            quarantined
                .iter()
                .map(|(id, _)| id.as_str())
                .collect::<Vec<_>>(),
            ["message-0"]
        );
    }

    #[tokio::test]
    async fn invalid_history_cursor_recovers_with_full_resync() {
        let database = Arc::new(Database::open_memory());
        database.finish_sync("default", "stale").unwrap();
        let provider = ContractProvider {
            invalidate_stale_cursor: AtomicBool::new(true),
            ..ContractProvider::normal()
        };
        sync_with(&database, "default", &provider).await.unwrap();
        assert_eq!(provider.full_lists.load(Ordering::SeqCst), 1);
        assert_eq!(
            database.cursor("default").unwrap().as_deref(),
            Some("current")
        );
    }

    #[tokio::test]
    async fn rate_limit_leaves_claimed_mutation_durable_for_retry() {
        let database = Arc::new(Database::open_memory());
        database
            .mutate_thread(&ThreadMutation::Star {
                thread_id: "welcome".into(),
                value: true,
            })
            .unwrap();
        let provider = ContractProvider {
            fail_mutation: true,
            ..ContractProvider::normal()
        };
        assert!(matches!(
            sync_with(&database, "default", &provider).await,
            Err(ProviderError::RetryableServer(_))
        ));
        assert_eq!(
            database.sync_status("default").unwrap().pending_mutations,
            1
        );
        assert!(
            database.claim_mutations("default", 10).unwrap().is_empty(),
            "a retry must not be claimable before its persisted next_attempt_at"
        );
    }

    #[tokio::test]
    async fn permanent_auth_failure_marks_account_and_pauses_queued_work() {
        let database = Arc::new(Database::open_memory());
        database.adopt_account("work@example.com").unwrap();
        database
            .mutate_thread(&ThreadMutation::Star {
                thread_id: "welcome".into(),
                value: true,
            })
            .unwrap();
        let provider = ContractProvider {
            reauth_mutation: true,
            ..ContractProvider::normal()
        };

        assert!(matches!(
            sync_with(&database, "work@example.com", &provider).await,
            Err(ProviderError::ReauthenticationRequired(_))
        ));
        assert_eq!(
            database
                .get_account("work@example.com")
                .unwrap()
                .unwrap()
                .status,
            "needs_reauth"
        );
        assert_eq!(
            database
                .sync_status("work@example.com")
                .unwrap()
                .pending_mutations,
            1
        );
        let attempts = provider.modifies.load(Ordering::SeqCst);
        sync_with(&database, "work@example.com", &provider)
            .await
            .unwrap();
        assert_eq!(
            provider.modifies.load(Ordering::SeqCst),
            attempts,
            "paused accounts must not retry provider work"
        );
        assert!(database
            .claim_mutations("work@example.com", 10)
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn transient_token_failure_keeps_account_connected_and_retryable() {
        let database = Arc::new(Database::open_memory());
        database.adopt_account("work@example.com").unwrap();
        database
            .mutate_thread(&ThreadMutation::Star {
                thread_id: "welcome".into(),
                value: true,
            })
            .unwrap();
        struct TransientAuthProvider;
        #[async_trait]
        impl MailSync for TransientAuthProvider {
            async fn baseline_cursor(&self) -> ProviderResult<SyncCursor> {
                unreachable!()
            }
            async fn list_inbox(&self, _: Option<&str>) -> ProviderResult<ThreadPage> {
                unreachable!()
            }
            async fn fetch_thread(&self, _: &str) -> ProviderResult<Vec<RawMessage>> {
                unreachable!()
            }
            async fn poll(&self, _: &SyncCursor) -> ProviderResult<SyncBatch> {
                unreachable!()
            }
        }

        #[async_trait]
        impl MailMutate for TransientAuthProvider {
            async fn modify_thread(
                &self,
                _: &str,
                _: &[String],
                _: &[String],
            ) -> ProviderResult<()> {
                Err(ProviderError::Authentication(
                    "token endpoint unavailable".into(),
                ))
            }
            async fn modify_messages(
                &self,
                _: &[String],
                _: &[String],
                _: &[String],
            ) -> ProviderResult<()> {
                Err(ProviderError::Authentication(
                    "token endpoint unavailable".into(),
                ))
            }
            async fn list_labels(&self) -> ProviderResult<Vec<Label>> {
                unreachable!()
            }
            async fn create_label(&self, _: &str) -> ProviderResult<Label> {
                unreachable!()
            }
            async fn update_label(&self, _: &str, _: &str) -> ProviderResult<Label> {
                unreachable!()
            }
            async fn delete_label(&self, _: &str) -> ProviderResult<()> {
                unreachable!()
            }
        }

        assert!(matches!(
            sync_with(&database, "work@example.com", &TransientAuthProvider).await,
            Err(ProviderError::Authentication(_))
        ));
        assert_eq!(
            database
                .get_account("work@example.com")
                .unwrap()
                .unwrap()
                .status,
            "connected"
        );
        assert_eq!(
            database
                .sync_status("work@example.com")
                .unwrap()
                .pending_mutations,
            1
        );
    }

    #[tokio::test]
    async fn permanent_mutation_failure_is_exposed_by_sync_status() {
        let database = Arc::new(Database::open_memory());
        database
            .mutate_thread(&ThreadMutation::Archive {
                thread_id: "welcome".into(),
                value: true,
            })
            .unwrap();
        let provider = ContractProvider {
            permanently_fail_mutation: true,
            ..ContractProvider::normal()
        };

        sync_with(&database, "default", &provider).await.unwrap();

        let status = database.sync_status("default").unwrap();
        assert_eq!(status.pending_mutations, 0);
        assert_eq!(status.failed_mutations.len(), 1);
        assert_eq!(status.failed_mutations[0].kind, "archive");
        assert!(status.failed_mutations[0].error.contains("invalid label"));
    }

    // Waiting for the database writer must not stall the async worker: with
    // the writer held by another OS thread, an unrelated task on a
    // single-threaded runtime keeps running while a flush waits.
    #[tokio::test(flavor = "current_thread")]
    async fn flushing_waits_for_the_writer_without_blocking_the_async_worker() {
        let database = Arc::new(Database::open_memory());
        let (acquired, acquired_rx) = std::sync::mpsc::channel();
        let (release, release_rx) = std::sync::mpsc::channel();
        let holder = {
            let database = database.clone();
            std::thread::spawn(move || database.test_hold_writer(acquired, release_rx))
        };
        acquired_rx.recv().unwrap();
        let releaser = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            let _ = release.send(());
        });

        let ticks = Arc::new(AtomicUsize::new(0));
        let provider = ContractProvider::normal();
        let flush = async {
            let result = flush_pending_with(&database, "default", &provider).await;
            (result, ticks.load(Ordering::SeqCst))
        };
        let ticker = async {
            for _ in 0..5 {
                tokio::time::sleep(Duration::from_millis(10)).await;
                ticks.fetch_add(1, Ordering::SeqCst);
            }
        };
        let ((result, ticks_when_flushed), ()) = tokio::join!(flush, ticker);

        result.unwrap();
        assert_eq!(
            ticks_when_flushed, 5,
            "the unrelated task ran while the flush waited on the writer"
        );
        holder.join().unwrap();
        releaser.join().unwrap();
    }

    fn imap_service(
        email: &str,
    ) -> (
        Arc<Database>,
        SyncService,
        crate::auth::ImapCredential,
        Arc<crate::auth::tests_support::FakeImapKeychain>,
    ) {
        let database = Arc::new(Database::open_memory());
        database.adopt_account(email).unwrap();
        let fake = Arc::new(crate::auth::tests_support::FakeImapKeychain::default());
        let credential = crate::auth::ImapCredential::with_fake_keychain(email, fake.clone());
        let service = SyncService::new(database.clone(), AccountAuth::Imap(credential.clone()));
        (database, service, credential, fake)
    }

    fn account_status(database: &Database, email: &str) -> String {
        database
            .list_accounts()
            .unwrap()
            .into_iter()
            .find(|account| account.email == email)
            .unwrap()
            .status
    }

    #[tokio::test]
    async fn a_missing_imap_password_asks_the_user_to_reconnect() {
        let (database, service, credential, _fake) = imap_service("gone@example.com");
        assert!(!credential.available());
        service.report_unavailable_password(&credential).await;

        assert_eq!(
            account_status(&database, "gone@example.com"),
            "needs_reauth"
        );
        let status = database.sync_status("gone@example.com").unwrap();
        assert!(status.error.unwrap().contains("Reconnect"));
    }

    #[tokio::test]
    async fn a_keychain_error_is_shown_without_asking_to_reconnect() {
        let (database, service, credential, fake) = imap_service("locked@example.com");
        fake.fail_reads_with(Some("keychain is locked"));
        assert!(!credential.available());
        service.report_unavailable_password(&credential).await;
        // Repeating it with the same error changes nothing.
        service.report_unavailable_password(&credential).await;

        assert_eq!(account_status(&database, "locked@example.com"), "connected");
        let error = database
            .sync_status("locked@example.com")
            .unwrap()
            .error
            .unwrap();
        assert!(
            error.contains("Couldn't read the saved password from the keychain"),
            "{error}"
        );
        assert!(error.contains("keychain is locked"), "{error}");
    }

    #[tokio::test]
    async fn a_password_saved_after_the_failed_read_is_not_flagged() {
        let (database, service, credential, _fake) = imap_service("saved@example.com");
        assert!(!credential.available());
        credential
            .save(&crate::credentials::ImapPassword {
                imap: "pw".into(),
                smtp: None,
            })
            .unwrap();
        service.report_unavailable_password(&credential).await;

        assert_eq!(account_status(&database, "saved@example.com"), "connected");
    }

    fn clear_mutation_backoff(database: &Database) {
        database
            .test_connection()
            .unwrap()
            .execute("UPDATE mutations SET next_attempt_at = NULL", [])
            .unwrap();
    }

    // A server that refuses a change without a reason (an uncoded IMAP `NO`)
    // gets a bounded number of attempts, each after a backoff, and is then
    // listed as failed with the server's text.
    #[tokio::test]
    async fn a_refused_mutation_is_retried_up_to_the_cap_then_fails() {
        let database = Arc::new(Database::open_memory());
        database
            .mutate_thread(&ThreadMutation::Archive {
                thread_id: "welcome".into(),
                value: true,
            })
            .unwrap();
        let provider = ContractProvider {
            refused_mutation: true,
            ..ContractProvider::normal()
        };

        for attempt in 1..MAX_REFUSED_MUTATION_ATTEMPTS {
            deliver_mutations(&database, "default", &provider)
                .await
                .unwrap();
            assert_eq!(provider.modifies.load(Ordering::SeqCst) as u32, attempt);
            let status = database.sync_status("default").unwrap();
            assert_eq!(status.pending_mutations, 1, "attempt {attempt} is retried");
            assert!(status.failed_mutations.is_empty(), "attempt {attempt}");
            // Not yet due: another delivery leaves it alone.
            deliver_mutations(&database, "default", &provider)
                .await
                .unwrap();
            assert_eq!(provider.modifies.load(Ordering::SeqCst) as u32, attempt);
            clear_mutation_backoff(&database);
        }

        // The attempt at the cap is the last.
        deliver_mutations(&database, "default", &provider)
            .await
            .unwrap();
        assert_eq!(
            provider.modifies.load(Ordering::SeqCst) as u32,
            MAX_REFUSED_MUTATION_ATTEMPTS
        );
        let status = database.sync_status("default").unwrap();
        assert_eq!(status.pending_mutations, 0);
        assert_eq!(status.failed_mutations.len(), 1);
        assert!(status.failed_mutations[0]
            .error
            .contains("System Error (Failure)"));

        // Above the cap: a failed mutation is never claimed again.
        clear_mutation_backoff(&database);
        deliver_mutations(&database, "default", &provider)
            .await
            .unwrap();
        assert_eq!(
            provider.modifies.load(Ordering::SeqCst) as u32,
            MAX_REFUSED_MUTATION_ATTEMPTS
        );
    }

    // Regression pin for SLICE5A_BRIEF work item 5: a provider whose
    // `MailMutate` returns `InvalidOperation` — exactly what the IMAP stubs do
    // this phase — must make the queued local mutation roll back to a PERMANENT
    // `failed` state, NOT retry forever and NOT wedge the queue. `InvalidOperation`
    // is neither `retry_mutation()` nor `requires_reauthentication()`, so
    // `deliver_mutations` rejects it with `next_attempt_at = None`, which
    // `reject_mutation` records as `failed` (never re-claimed by
    // `claim_mutations`, which only selects `pending`). This test fails loudly
    // if that engine behaviour ever regresses into a retry loop.
    #[tokio::test]
    async fn an_invalid_operation_mutation_rolls_back_permanently_and_does_not_wedge() {
        let database = Arc::new(Database::open_memory());
        database
            .mutate_thread(&ThreadMutation::Archive {
                thread_id: "welcome".into(),
                value: true,
            })
            .unwrap();
        let provider = ContractProvider {
            invalid_operation_mutation: true,
            ..ContractProvider::normal()
        };

        // One delivery attempt: the mutation is tried once and rejected.
        deliver_mutations(&database, "default", &provider)
            .await
            .unwrap();
        assert_eq!(
            provider.modifies.load(Ordering::SeqCst),
            1,
            "the mutation was attempted exactly once"
        );

        let status = database.sync_status("default").unwrap();
        assert_eq!(
            status.pending_mutations, 0,
            "nothing is left pending/running"
        );
        assert_eq!(status.failed_mutations.len(), 1, "it failed permanently");
        assert_eq!(status.failed_mutations[0].kind, "archive");

        // A second delivery pass must NOT re-attempt it — a `failed` row is
        // never re-claimed, so the queue is not wedged and does not retry.
        deliver_mutations(&database, "default", &provider)
            .await
            .unwrap();
        assert_eq!(
            provider.modifies.load(Ordering::SeqCst),
            1,
            "a failed InvalidOperation mutation is never retried"
        );
        assert_eq!(
            database
                .sync_status("default")
                .unwrap()
                .failed_mutations
                .len(),
            1
        );
    }

    #[test]
    fn reports_a_failed_check_for_new_mail_per_account_until_the_next_success() {
        let database = Arc::new(Database::open_memory());
        database
            .fail_sync("default", "connection timed out")
            .unwrap();
        let status = database.sync_status("default").unwrap();
        assert_eq!(status.fetch_errors.len(), 1);
        assert_eq!(status.fetch_errors[0].account_id, "default");
        assert_eq!(status.fetch_errors[0].error, "connection timed out");

        database.finish_sync("default", "1").unwrap();
        assert!(database
            .sync_status("default")
            .unwrap()
            .fetch_errors
            .is_empty());
    }

    #[tokio::test]
    async fn failed_mutations_can_be_retried_or_dismissed() {
        let database = Arc::new(Database::open_memory());
        database
            .mutate_thread(&ThreadMutation::Archive {
                thread_id: "welcome".into(),
                value: true,
            })
            .unwrap();
        let failing = ContractProvider {
            permanently_fail_mutation: true,
            ..ContractProvider::normal()
        };
        sync_with(&database, "default", &failing).await.unwrap();
        assert_eq!(
            database
                .sync_status("default")
                .unwrap()
                .failed_mutations
                .len(),
            1
        );

        assert_eq!(database.retry_failed_mutations().unwrap(), 1);
        let status = database.sync_status("default").unwrap();
        assert!(status.failed_mutations.is_empty());
        assert_eq!(status.pending_mutations, 1);
        assert_eq!(status.error, None);

        sync_with(&database, "default", &failing).await.unwrap();
        let status = database.sync_status("default").unwrap();
        assert_eq!(status.failed_mutations.len(), 1);
        assert_eq!(status.failed_mutations[0].attempts, 1);
        assert_eq!(status.state, "error");
        assert!(
            status.fetch_errors.is_empty(),
            "a failed action is not a failed check for new mail"
        );

        database.dismiss_sync_problems().unwrap();
        let status = database.sync_status("default").unwrap();
        assert!(status.failed_mutations.is_empty());
        assert_eq!(status.pending_mutations, 0);
        assert_eq!(status.error, None);
        assert_eq!(status.state, "idle");
    }

    #[tokio::test]
    async fn rate_limit_resets_the_entire_remaining_claimed_batch_to_pending() {
        let database = Arc::new(Database::open_memory());
        let mut second = ContractProvider::message();
        second.id = "message-2".into();
        second.thread_id = "second-thread".into();
        database
            .upsert_thread("default", &[crate::mime::normalize(&second).unwrap()])
            .unwrap();
        // Two separately-delivered mutations (different threads, so each is
        // its own batch group). The provider fails every delivery attempt,
        // so only the first group is ever attempted — the regression this
        // guards against is the second, never-attempted group being left
        // `running` forever instead of also reset to `pending`.
        database
            .mutate_thread(&ThreadMutation::Star {
                thread_id: "welcome".into(),
                value: true,
            })
            .unwrap();
        database
            .mutate_thread(&ThreadMutation::Star {
                thread_id: "default:second-thread".into(),
                value: true,
            })
            .unwrap();
        let provider = ContractProvider {
            fail_mutation: true,
            ..ContractProvider::normal()
        };
        assert!(matches!(
            sync_with(&database, "default", &provider).await,
            Err(ProviderError::RetryableServer(_))
        ));
        assert_eq!(
            database.sync_status("default").unwrap().pending_mutations,
            2,
            "both mutations must be retryable, not just the one actually attempted"
        );
    }

    #[test]
    fn trashing_adds_trash_and_removes_inbox() {
        let mutation = PendingMutation {
            id: "m1".into(),
            provider_thread_id: "gmail-thread".into(),
            target_message_id: None,
            attempts: 1,
            mutation: ThreadMutation::Trash {
                thread_id: "welcome".into(),
                value: true,
            },
        };
        assert_eq!(
            mutation_labels(&mutation),
            (vec!["TRASH".to_string()], vec!["INBOX".to_string()]),
        );
    }

    #[test]
    fn untrashing_restores_inbox_and_removes_trash() {
        let mutation = PendingMutation {
            id: "m1".into(),
            provider_thread_id: "gmail-thread".into(),
            target_message_id: None,
            attempts: 1,
            mutation: ThreadMutation::Trash {
                thread_id: "welcome".into(),
                value: false,
            },
        };
        assert_eq!(
            mutation_labels(&mutation),
            (vec!["INBOX".to_string()], vec!["TRASH".to_string()]),
        );
    }

    #[test]
    fn marking_spam_adds_spam_and_removes_inbox() {
        let mutation = PendingMutation {
            id: "m1".into(),
            provider_thread_id: "gmail-thread".into(),
            target_message_id: None,
            attempts: 1,
            mutation: ThreadMutation::Spam {
                thread_id: "welcome".into(),
                value: true,
            },
        };
        assert_eq!(
            mutation_labels(&mutation),
            (vec!["SPAM".to_string()], vec!["INBOX".to_string()]),
        );
    }

    #[test]
    fn undoing_spam_restores_inbox_and_removes_spam() {
        let mutation = PendingMutation {
            id: "m1".into(),
            provider_thread_id: "gmail-thread".into(),
            target_message_id: None,
            attempts: 1,
            mutation: ThreadMutation::Spam {
                thread_id: "welcome".into(),
                value: false,
            },
        };
        assert_eq!(
            mutation_labels(&mutation),
            (vec!["INBOX".to_string()], vec!["SPAM".to_string()]),
        );
    }

    #[tokio::test]
    async fn spam_delivery_batches_every_message_with_the_gmail_payload() {
        let database = Arc::new(Database::open_memory());
        let mut first = ContractProvider::message();
        first.id = "message-1".into();
        let mut second = ContractProvider::message();
        second.id = "message-2".into();
        database
            .upsert_thread(
                "default",
                &[
                    crate::mime::normalize(&first).unwrap(),
                    crate::mime::normalize(&second).unwrap(),
                ],
            )
            .unwrap();
        database
            .mutate_thread(&ThreadMutation::Spam {
                thread_id: "default:gmail-thread".into(),
                value: true,
            })
            .unwrap();
        let provider = ContractProvider::normal();

        deliver_mutations(&database, "default", &provider)
            .await
            .unwrap();

        assert_eq!(
            *provider.message_modifies.lock().unwrap(),
            vec![(
                vec!["message-1".to_string(), "message-2".to_string()],
                vec!["SPAM".to_string()],
                vec!["INBOX".to_string()],
            )],
        );
    }

    #[tokio::test]
    async fn metadata_targets_root_and_mark_unread_targets_captured_latest_message() {
        let database = Arc::new(Database::open_memory());
        let mut root = ContractProvider::message();
        root.id = "root-message".into();
        root.internal_date = "1700000000000".into();
        let mut latest = ContractProvider::message();
        latest.id = "latest-message".into();
        latest.internal_date = "1700000001000".into();
        database
            .upsert_thread(
                "default",
                &[
                    crate::mime::normalize(&latest).unwrap(),
                    crate::mime::normalize(&root).unwrap(),
                ],
            )
            .unwrap();
        database
            .mutate_threads(&[
                ThreadMutation::Star {
                    thread_id: "default:gmail-thread".into(),
                    value: true,
                },
                ThreadMutation::Label {
                    thread_id: "default:gmail-thread".into(),
                    label_id: "Label_project".into(),
                    value: true,
                },
                ThreadMutation::Read {
                    thread_id: "default:gmail-thread".into(),
                    value: false,
                },
            ])
            .unwrap();

        // Delivery is deliberately delayed until a newer message exists. The
        // unread action must still target the message that was latest when the
        // user performed it.
        let mut newer = ContractProvider::message();
        newer.id = "newer-message".into();
        newer.internal_date = "1700000002000".into();
        database
            .upsert_thread(
                "default",
                &[
                    crate::mime::normalize(&root).unwrap(),
                    crate::mime::normalize(&latest).unwrap(),
                    crate::mime::normalize(&newer).unwrap(),
                ],
            )
            .unwrap();
        let provider = ContractProvider::normal();

        deliver_mutations(&database, "default", &provider)
            .await
            .unwrap();

        assert_eq!(
            *provider.message_modifies.lock().unwrap(),
            vec![
                (
                    vec!["root-message".to_string()],
                    vec!["STARRED".to_string()],
                    vec![],
                ),
                (
                    vec!["root-message".to_string()],
                    vec!["Label_project".to_string()],
                    vec![],
                ),
                (
                    vec!["latest-message".to_string()],
                    vec!["UNREAD".to_string()],
                    vec![],
                ),
            ],
        );
    }

    #[tokio::test]
    async fn mark_read_and_archive_remain_thread_wide() {
        let database = Arc::new(Database::open_memory());
        let message = ContractProvider::message();
        database
            .upsert_thread("default", &[crate::mime::normalize(&message).unwrap()])
            .unwrap();
        database
            .mutate_threads(&[
                ThreadMutation::Read {
                    thread_id: "default:gmail-thread".into(),
                    value: true,
                },
                ThreadMutation::Archive {
                    thread_id: "default:gmail-thread".into(),
                    value: true,
                },
            ])
            .unwrap();
        let provider = ContractProvider::normal();

        deliver_mutations(&database, "default", &provider)
            .await
            .unwrap();

        assert_eq!(provider.modifies.load(Ordering::SeqCst), 2);
        assert!(provider.message_modifies.lock().unwrap().is_empty());
    }

    #[test]
    fn resume_catch_up_skips_inside_the_poll_interval() {
        let start = Instant::now();
        assert!(should_skip_stale_sync(
            Some(start),
            start + Duration::from_secs(1),
            MIN_POLL_INTERVAL,
        ));
        assert!(!should_skip_stale_sync(
            Some(start),
            start + MIN_POLL_INTERVAL,
            MIN_POLL_INTERVAL,
        ));
        assert!(!should_skip_stale_sync(None, start, MIN_POLL_INTERVAL));
    }

    #[tokio::test]
    async fn inactivity_flush_skips_provider_when_nothing_is_pending() {
        let database = Arc::new(Database::open_memory());
        let provider = ContractProvider::normal();
        flush_pending_with(&database, "default", &provider)
            .await
            .unwrap();
        assert_eq!(provider.modifies.load(Ordering::SeqCst), 0);
        assert_eq!(provider.full_lists.load(Ordering::SeqCst), 0);
    }

    struct ReconcileProvider {
        inbox_ids: Vec<String>,
        threads: std::collections::HashMap<String, RawMessage>,
        list_calls: AtomicUsize,
        fail_thread_once: StdMutex<Option<String>>,
        /// Thread ids this provider rejects the way Gmail answers a locally
        /// minted id: a permanent 400 "Invalid id value".
        invalid_thread_ids: Vec<String>,
        /// Thread ids Gmail rejects with a 400 that doesn't say the id is
        /// invalid, such as `failedPrecondition`.
        rejected_thread_ids: Vec<String>,
    }

    #[async_trait]
    impl MailSync for ReconcileProvider {
        async fn baseline_cursor(&self) -> ProviderResult<SyncCursor> {
            Ok(SyncCursor::new("resynced"))
        }

        async fn list_inbox(&self, page: Option<&str>) -> ProviderResult<ThreadPage> {
            assert!(page.is_none());
            self.list_calls.fetch_add(1, Ordering::SeqCst);
            Ok(ThreadPage {
                thread_ids: self.inbox_ids.clone(),
                next: None,
            })
        }

        async fn fetch_thread(&self, id: &str) -> ProviderResult<Vec<RawMessage>> {
            if self.invalid_thread_ids.iter().any(|invalid| invalid == id) {
                // Gmail's structured invalid-id answer is reported as NotFound
                // by the provider (`is_invalid_identifier`).
                return Err(ProviderError::NotFound);
            }
            if self.rejected_thread_ids.iter().any(|thread| thread == id) {
                return Err(ProviderError::InvalidOperation(
                    "400 Bad Request: Precondition check failed (failedPrecondition)".into(),
                ));
            }
            let mut fail_thread = self.fail_thread_once.lock().unwrap();
            if fail_thread.as_deref() == Some(id) {
                fail_thread.take();
                return Err(ProviderError::RetryableServer("rate limited".into()));
            }
            drop(fail_thread);
            Ok(vec![self
                .threads
                .get(id)
                .unwrap_or_else(|| panic!("unexpected thread id: {id}"))
                .clone()])
        }

        async fn poll(&self, _cursor: &SyncCursor) -> ProviderResult<SyncBatch> {
            Ok(SyncBatch {
                changed_threads: vec![],
                cursor: SyncCursor::new("resynced"),
                more: false,
            })
        }
    }

    #[async_trait]
    impl MailMutate for ReconcileProvider {
        async fn modify_thread(
            &self,
            _id: &str,
            _add: &[String],
            _remove: &[String],
        ) -> ProviderResult<()> {
            // Delivering the setup mutation that produced this provider's
            // "already archived locally" fixture state (see
            // `full_sync_preserves_already_archived_threads`) — treat it as
            // a successful, already-applied Gmail-side change.
            Ok(())
        }

        async fn modify_messages(
            &self,
            _ids: &[String],
            _add: &[String],
            _remove: &[String],
        ) -> ProviderResult<()> {
            unreachable!()
        }

        async fn list_labels(&self) -> ProviderResult<Vec<Label>> {
            unreachable!()
        }

        async fn create_label(&self, _name: &str) -> ProviderResult<Label> {
            unreachable!()
        }

        async fn update_label(&self, _id: &str, _name: &str) -> ProviderResult<Label> {
            unreachable!()
        }

        async fn delete_label(&self, _id: &str) -> ProviderResult<()> {
            unreachable!()
        }
    }

    #[tokio::test]
    async fn reconcile_inbox_corrects_drift_without_touching_undrifted_threads() {
        // A distinct account id so the demo threads `Database::open_memory`
        // seeds under "default" don't factor into the inbox diff.
        let account = "acct";
        let database = Arc::new(Database::open_memory());

        // Locally archived, but Gmail's live INBOX listing says it's back —
        // the exact scenario a missed/delayed label change produces.
        let mut restored = ContractProvider::message();
        restored.id = "restored-message".into();
        restored.thread_id = "restored-thread".into();
        database
            .upsert_thread(account, &[crate::mime::normalize(&restored).unwrap()])
            .unwrap();
        database
            .mutate_thread(&ThreadMutation::Archive {
                thread_id: format!("{account}:restored-thread"),
                value: true,
            })
            .unwrap();

        // Locally still shown as inbox, but Gmail no longer lists it there.
        let mut orphaned = ContractProvider::message();
        orphaned.id = "orphaned-message".into();
        orphaned.thread_id = "orphaned-thread".into();
        database
            .upsert_thread(account, &[crate::mime::normalize(&orphaned).unwrap()])
            .unwrap();

        // Untouched by drift: stays archived, and reconcile must never fetch it.
        let mut settled = ContractProvider::message();
        settled.id = "settled-message".into();
        settled.thread_id = "settled-thread".into();
        settled.label_ids = vec![];
        database
            .upsert_thread(account, &[crate::mime::normalize(&settled).unwrap()])
            .unwrap();
        database
            .mutate_thread(&ThreadMutation::Archive {
                thread_id: format!("{account}:settled-thread"),
                value: true,
            })
            .unwrap();
        // Drift means the archives already reached Gmail (or were lost);
        // an undelivered archive is the user's pending intent, which
        // reconcile keeps instead (see
        // `reconcile_keeps_an_archive_that_has_not_been_delivered_yet`).
        database
            .test_connection()
            .unwrap()
            .execute("UPDATE mutations SET state = 'done'", [])
            .unwrap();

        assert!(
            database
                .list_all_mail(Some(account))
                .unwrap()
                .iter()
                .find(|thread| thread.id == format!("{account}:restored-thread"))
                .unwrap()
                .archived
        );

        let mut server_orphaned = ContractProvider::message();
        server_orphaned.id = "orphaned-message".into();
        server_orphaned.thread_id = "orphaned-thread".into();
        server_orphaned.label_ids = vec![];

        let provider = ReconcileProvider {
            inbox_ids: vec!["restored-thread".into()],
            threads: [
                ("restored-thread".to_string(), restored),
                ("orphaned-thread".to_string(), server_orphaned),
            ]
            .into_iter()
            .collect(),
            list_calls: AtomicUsize::new(0),
            fail_thread_once: StdMutex::new(None),
            invalid_thread_ids: vec![],
            rejected_thread_ids: vec![],
        };

        reconcile_inbox(&database, account, &provider)
            .await
            .unwrap();

        let threads = database.list_all_mail(Some(account)).unwrap();
        let restored = threads
            .iter()
            .find(|thread| thread.id == format!("{account}:restored-thread"))
            .unwrap();
        assert!(
            !restored.archived,
            "drifted-back thread must be un-archived"
        );

        let orphaned = threads
            .iter()
            .find(|thread| thread.id == format!("{account}:orphaned-thread"))
            .unwrap();
        assert!(orphaned.archived, "drifted-away thread must be archived");
    }

    #[tokio::test]
    async fn reconcile_keeps_an_archive_that_has_not_been_delivered_yet() {
        let account = "acct";
        let database = Arc::new(Database::open_memory());
        let mut pending = ContractProvider::message();
        pending.id = "pending-message".into();
        pending.thread_id = "pending-thread".into();
        database
            .upsert_thread(account, &[crate::mime::normalize(&pending).unwrap()])
            .unwrap();
        database
            .mutate_thread(&ThreadMutation::Archive {
                thread_id: format!("{account}:pending-thread"),
                value: true,
            })
            .unwrap();

        // Gmail still lists it in INBOX because the archive hasn't reached it.
        let provider = ReconcileProvider {
            inbox_ids: vec!["pending-thread".into()],
            threads: [("pending-thread".to_string(), pending)]
                .into_iter()
                .collect(),
            list_calls: AtomicUsize::new(0),
            fail_thread_once: StdMutex::new(None),
            invalid_thread_ids: vec![],
            rejected_thread_ids: vec![],
        };
        reconcile_inbox(&database, account, &provider)
            .await
            .unwrap();

        let thread = database
            .list_all_mail(Some(account))
            .unwrap()
            .into_iter()
            .find(|thread| thread.id == format!("{account}:pending-thread"))
            .unwrap();
        assert!(
            thread.archived,
            "the user's pending archive must survive reconciliation"
        );
        let pending: i64 = database
            .test_connection()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM mutations WHERE state = 'pending'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(pending, 1);
    }

    #[tokio::test]
    async fn failed_reconciliation_remains_due_until_a_successful_retry() {
        let account = "acct-reconcile-retry";
        let database = Arc::new(Database::open_memory());
        database
            .test_connection()
            .unwrap()
            .execute("INSERT INTO sync_state(account_id) VALUES (?1)", [account])
            .unwrap();

        let mut message = ContractProvider::message();
        message.id = "retry-message".into();
        message.thread_id = "retry-thread".into();
        let provider = ReconcileProvider {
            inbox_ids: vec!["retry-thread".into()],
            threads: [("retry-thread".to_string(), message)]
                .into_iter()
                .collect(),
            list_calls: AtomicUsize::new(0),
            fail_thread_once: StdMutex::new(Some("retry-thread".into())),
            invalid_thread_ids: vec![],
            rejected_thread_ids: vec![],
        };

        assert!(reconcile_and_mark(&database, account, &provider)
            .await
            .is_err());
        assert!(database.reconciliation_due(account, 1).unwrap());

        reconcile_and_mark(&database, account, &provider)
            .await
            .unwrap();
        assert!(!database.reconciliation_due(account, 1).unwrap());
        assert_eq!(provider.list_calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn reconciliation_with_revoked_credentials_pauses_the_account() {
        struct RevokedProvider;
        #[async_trait]
        impl MailSync for RevokedProvider {
            async fn baseline_cursor(&self) -> ProviderResult<SyncCursor> {
                unreachable!()
            }
            async fn list_inbox(&self, _: Option<&str>) -> ProviderResult<ThreadPage> {
                Err(ProviderError::ReauthenticationRequired(
                    "401 Unauthorized".into(),
                ))
            }
            async fn fetch_thread(&self, _: &str) -> ProviderResult<Vec<RawMessage>> {
                unreachable!()
            }
            async fn poll(&self, _: &SyncCursor) -> ProviderResult<SyncBatch> {
                unreachable!()
            }
        }
        let account = "work@example.com";
        let database = Arc::new(Database::open_memory());
        database.adopt_account(account).unwrap();

        assert!(reconcile_and_mark(&database, account, &RevokedProvider)
            .await
            .is_err());

        assert!(database.account_needs_reauth(account).unwrap());
        assert!(database.reconciliation_due(account, 1).unwrap());
    }

    #[tokio::test]
    async fn full_sync_preserves_already_archived_threads() {
        // A fresh account (no cursor yet), so `sync_with` routes through
        // `full_sync` — the regression this guards against previously wiped
        // every cached thread here before relisting only the server's
        // current INBOX, permanently losing anything the user had archived.
        let account = "acct-full-sync";
        let database = Arc::new(Database::open_memory());
        // A plain new-account sync_state row, deliberately not going through
        // `adopt_account` — that call migrates `Database::open_memory()`'s
        // local-only demo thread onto the first adopted account, which would
        // otherwise leak into this test's fixture.
        database
            .test_connection()
            .unwrap()
            .execute("INSERT INTO sync_state(account_id) VALUES (?1)", [account])
            .unwrap();

        let mut archived = ContractProvider::message();
        archived.id = "archived-message".into();
        archived.thread_id = "archived-thread".into();
        database
            .upsert_thread(account, &[crate::mime::normalize(&archived).unwrap()])
            .unwrap();
        database
            .mutate_thread(&ThreadMutation::Archive {
                thread_id: format!("{account}:archived-thread"),
                value: true,
            })
            .unwrap();

        // This thread exists in both inbox snapshots, but its cached contents
        // predate the expired cursor. Recovery must refresh it even though its
        // inbox membership did not drift.
        let mut stale_common = ContractProvider::message();
        stale_common.id = "common-message".into();
        stale_common.thread_id = "common-thread".into();
        // The inbox preview comes from the latest message's body, so the body
        // marks which copy of the thread is cached.
        stale_common.payload.body.data = Some(URL_SAFE_NO_PAD.encode("stale body"));
        database
            .upsert_thread(account, &[crate::mime::normalize(&stale_common).unwrap()])
            .unwrap();
        let mut fresh_common = stale_common;
        fresh_common.payload.body.data = Some(URL_SAFE_NO_PAD.encode("fresh body"));

        let mut inbox_message = ContractProvider::message();
        inbox_message.id = "inbox-message".into();
        inbox_message.thread_id = "inbox-thread".into();
        let provider = ReconcileProvider {
            inbox_ids: vec!["common-thread".into(), "inbox-thread".into()],
            threads: [
                ("common-thread".to_string(), fresh_common),
                ("inbox-thread".to_string(), inbox_message),
            ]
            .into_iter()
            .collect(),
            list_calls: AtomicUsize::new(0),
            fail_thread_once: StdMutex::new(None),
            invalid_thread_ids: vec![],
            rejected_thread_ids: vec![],
        };

        sync_with(&database, account, &provider).await.unwrap();

        let threads = database.list_all_mail(Some(account)).unwrap();
        let archived_thread = threads
            .iter()
            .find(|thread| thread.id == format!("{account}:archived-thread"))
            .expect("a full resync must never delete an already-archived thread");
        assert!(archived_thread.archived);
        assert!(
            threads
                .iter()
                .any(|thread| thread.id == format!("{account}:inbox-thread")),
            "the server's current inbox listing must still be ingested"
        );
        assert_eq!(
            threads
                .iter()
                .find(|thread| thread.id == format!("{account}:common-thread"))
                .unwrap()
                .snippet,
            "fresh body",
            "cursor recovery must refresh threads common to both inbox snapshots"
        );
    }

    #[tokio::test]
    async fn interrupted_full_sync_resumes_its_durable_recovery_generation() {
        let account = "acct-resume";
        let database = Arc::new(Database::open_memory());
        database
            .test_connection()
            .unwrap()
            .execute("INSERT INTO sync_state(account_id) VALUES (?1)", [account])
            .unwrap();

        let mut message = ContractProvider::message();
        message.id = "resume-message".into();
        message.thread_id = "resume-thread".into();
        let provider = ReconcileProvider {
            inbox_ids: vec!["resume-thread".into()],
            threads: [("resume-thread".to_string(), message)]
                .into_iter()
                .collect(),
            list_calls: AtomicUsize::new(0),
            fail_thread_once: StdMutex::new(Some("resume-thread".into())),
            invalid_thread_ids: vec![],
            rejected_thread_ids: vec![],
        };

        assert!(matches!(
            sync_with(&database, account, &provider).await,
            Err(ProviderError::RetryableServer(_))
        ));
        assert_eq!(provider.list_calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            database.recovery_cursor(account).unwrap().as_deref(),
            Some("resynced")
        );

        sync_with(&database, account, &provider).await.unwrap();
        assert_eq!(
            provider.list_calls.load(Ordering::SeqCst),
            1,
            "recovery should resume its saved generation rather than relisting"
        );
        assert!(database.recovery_cursor(account).unwrap().is_none());
        assert_eq!(
            database.cursor(account).unwrap().as_deref(),
            Some("resynced")
        );
    }

    #[tokio::test]
    async fn a_thread_the_provider_permanently_rejects_is_dropped_not_wedged() {
        // Regression: a locally seeded fixture thread (provider id
        // "demo-welcome") adopted onto a real account joined every full
        // sync's recovery set. Gmail answers such an id with 400 "Invalid
        // id value" — `InvalidOperation`, not `NotFound` — which aborted
        // each round before `finish_sync` could run, so the account
        // re-fetched the same threads forever and never recorded a
        // successful sync.
        let account = "acct-invalid-thread-id";
        let database = Arc::new(Database::open_memory());
        database
            .test_connection()
            .unwrap()
            .execute("INSERT INTO sync_state(account_id) VALUES (?1)", [account])
            .unwrap();

        // The fixture thread: cached locally, in the inbox, and never
        // fetchable from the provider.
        let mut fixture = ContractProvider::message();
        fixture.id = "fixture-message".into();
        fixture.thread_id = "demo-welcome".into();
        database
            .upsert_thread(account, &[crate::mime::normalize(&fixture).unwrap()])
            .unwrap();

        let mut real = ContractProvider::message();
        real.id = "real-message".into();
        real.thread_id = "real-thread".into();
        let provider = ReconcileProvider {
            inbox_ids: vec!["real-thread".into()],
            threads: [("real-thread".to_string(), real)].into_iter().collect(),
            list_calls: AtomicUsize::new(0),
            fail_thread_once: StdMutex::new(None),
            invalid_thread_ids: vec!["demo-welcome".into()],
            rejected_thread_ids: vec![],
        };

        sync_with(&database, account, &provider).await.unwrap();

        let threads = database.list_all_mail(Some(account)).unwrap();
        assert!(
            threads
                .iter()
                .any(|thread| thread.id == format!("{account}:real-thread")),
            "the server's current inbox listing must still be ingested"
        );
        assert!(
            threads
                .iter()
                .all(|thread| thread.id != format!("{account}:demo-welcome")),
            "a thread the provider permanently rejects must be dropped locally"
        );
        // The round completed instead of wedging, so success was recorded.
        assert_eq!(
            database.cursor(account).unwrap().as_deref(),
            Some("resynced")
        );
        assert!(database
            .sync_status(account)
            .unwrap()
            .last_successful_sync
            .is_some());
    }

    #[tokio::test]
    async fn a_thread_the_provider_rejects_without_calling_it_gone_is_kept_and_does_not_wedge() {
        // A 400 that isn't Gmail's invalid-id answer says nothing about
        // whether the thread exists. The local copy stays, the rest of the
        // round is ingested, and the round still records success.
        let account = "acct-rejected-thread";
        let database = Arc::new(Database::open_memory());
        database
            .test_connection()
            .unwrap()
            .execute("INSERT INTO sync_state(account_id) VALUES (?1)", [account])
            .unwrap();
        let mut existing = ContractProvider::message();
        existing.id = "kept-message".into();
        existing.thread_id = "kept-thread".into();
        database
            .upsert_thread(account, &[crate::mime::normalize(&existing).unwrap()])
            .unwrap();
        let mut real = ContractProvider::message();
        real.id = "real-message".into();
        real.thread_id = "real-thread".into();
        let provider = ReconcileProvider {
            inbox_ids: vec!["real-thread".into()],
            threads: [("real-thread".to_string(), real)].into_iter().collect(),
            list_calls: AtomicUsize::new(0),
            fail_thread_once: StdMutex::new(None),
            invalid_thread_ids: vec![],
            rejected_thread_ids: vec!["kept-thread".into()],
        };

        sync_with(&database, account, &provider).await.unwrap();

        let threads = database.list_all_mail(Some(account)).unwrap();
        for id in ["kept-thread", "real-thread"] {
            assert!(
                threads
                    .iter()
                    .any(|thread| thread.id == format!("{account}:{id}")),
                "{id} must be present"
            );
        }
        assert!(database
            .sync_status(account)
            .unwrap()
            .last_successful_sync
            .is_some());
    }

    #[tokio::test]
    async fn inactivity_flush_delivers_pending_mutations_without_listing() {
        let database = Arc::new(Database::open_memory());
        database
            .mutate_thread(&ThreadMutation::Archive {
                thread_id: "welcome".into(),
                value: true,
            })
            .unwrap();
        let provider = ContractProvider::normal();
        flush_pending_with(&database, "default", &provider)
            .await
            .unwrap();
        assert_eq!(provider.modifies.load(Ordering::SeqCst), 1);
        assert_eq!(provider.full_lists.load(Ordering::SeqCst), 0);
        assert_eq!(
            database.sync_status("default").unwrap().pending_mutations,
            0
        );
    }

    const BACKFILL_ACCOUNT: &str = "me@example.com";

    /// Fake Gmail whose `in:sent` search answers from fixed pages, keyed by
    /// page token (`""` for the first page).
    struct SentBackfillProvider {
        pages: std::collections::HashMap<String, (Vec<String>, Option<String>)>,
        missing_threads: Vec<String>,
        expired_tokens: Vec<String>,
        searches: AtomicUsize,
        fetched: StdMutex<Vec<String>>,
    }

    impl SentBackfillProvider {
        fn new(pages: &[(&str, &[&str], Option<&str>)]) -> Self {
            Self {
                pages: pages
                    .iter()
                    .map(|(token, ids, next)| {
                        (
                            token.to_string(),
                            (
                                ids.iter().map(|id| id.to_string()).collect(),
                                next.map(str::to_string),
                            ),
                        )
                    })
                    .collect(),
                missing_threads: vec![],
                expired_tokens: vec![],
                searches: AtomicUsize::new(0),
                fetched: StdMutex::new(vec![]),
            }
        }

        fn fetched(&self) -> Vec<String> {
            self.fetched.lock().unwrap().clone()
        }
    }

    fn sent_message(thread_id: &str) -> RawMessage {
        let mut message = ContractProvider::message();
        message.id = format!("{thread_id}-message");
        message.thread_id = thread_id.into();
        message.label_ids = vec!["SENT".into()];
        message.payload.headers = vec![
            MimeHeader {
                name: "Subject".into(),
                value: format!("About {thread_id}"),
            },
            MimeHeader {
                name: "From".into(),
                value: format!("Me <{BACKFILL_ACCOUNT}>"),
            },
            MimeHeader {
                name: "To".into(),
                value: format!("Person <{thread_id}@example.org>"),
            },
        ];
        message
    }

    #[async_trait]
    impl MailSync for SentBackfillProvider {
        async fn baseline_cursor(&self) -> ProviderResult<SyncCursor> {
            unreachable!()
        }
        async fn list_inbox(&self, _: Option<&str>) -> ProviderResult<ThreadPage> {
            unreachable!()
        }
        async fn poll(&self, _: &SyncCursor) -> ProviderResult<SyncBatch> {
            unreachable!()
        }
        async fn search(&self, query: &str, page: Option<&str>) -> ProviderResult<ThreadPage> {
            assert_eq!(query, SENT_BACKFILL_QUERY);
            self.searches.fetch_add(1, Ordering::SeqCst);
            let token = page.unwrap_or_default();
            if self.expired_tokens.iter().any(|expired| expired == token) {
                return Err(ProviderError::InvalidOperation(
                    "400 Invalid pageToken".into(),
                ));
            }
            let (thread_ids, next) = self.pages.get(token).cloned().expect("known page token");
            Ok(ThreadPage { thread_ids, next })
        }
        async fn fetch_thread(&self, id: &str) -> ProviderResult<Vec<RawMessage>> {
            self.fetched.lock().unwrap().push(id.to_string());
            if self.missing_threads.iter().any(|missing| missing == id) {
                return Err(ProviderError::NotFound);
            }
            Ok(vec![sent_message(id)])
        }
    }

    fn backfill_database() -> Arc<Database> {
        let database = Arc::new(Database::open_memory());
        database
            .test_connection()
            .unwrap()
            .execute(
                "INSERT INTO sync_state(account_id, cursor) VALUES (?1, 'synced')",
                [BACKFILL_ACCOUNT],
            )
            .unwrap();
        database
    }

    async fn run_sent_backfill(database: &Arc<Database>, provider: &SentBackfillProvider) -> usize {
        let mut steps = 0;
        while backfill_sent_step(database, BACKFILL_ACCOUNT, provider)
            .await
            .unwrap()
        {
            steps += 1;
            assert!(steps < 100, "backfill never finished");
        }
        steps + 1
    }

    #[tokio::test]
    async fn sent_backfill_imports_uncached_sent_threads_as_contacts() {
        let database = backfill_database();
        let provider = SentBackfillProvider::new(&[
            ("", &["cached", "older"], Some("p2")),
            ("p2", &["oldest"], None),
        ]);
        ingest_threads(
            &database,
            BACKFILL_ACCOUNT,
            &provider,
            vec!["cached".into()],
        )
        .await
        .unwrap();
        provider.fetched.lock().unwrap().clear();

        run_sent_backfill(&database, &provider).await;

        assert_eq!(provider.fetched(), ["older", "oldest"]);
        assert_eq!(
            database.sent_backfill_progress(BACKFILL_ACCOUNT).unwrap(),
            None
        );
        let contacts = database
            .list_contact_suggestions(BACKFILL_ACCOUNT, "", 50)
            .unwrap();
        for email in [
            "cached@example.org",
            "older@example.org",
            "oldest@example.org",
        ] {
            let contact = contacts
                .iter()
                .find(|contact| contact.email == email)
                .unwrap_or_else(|| panic!("{email} missing from {contacts:?}"));
            assert_eq!(contact.sent_count, 1);
        }

        // Finished for good: later polls don't search again.
        let searches = provider.searches.load(Ordering::SeqCst);
        assert!(!backfill_sent_step(&database, BACKFILL_ACCOUNT, &provider)
            .await
            .unwrap());
        assert_eq!(provider.searches.load(Ordering::SeqCst), searches);
    }

    #[tokio::test]
    async fn sent_backfill_bounds_fetches_per_step_and_resumes_mid_page() {
        let database = backfill_database();
        let ids = (0..SENT_BACKFILL_FETCHES_PER_STEP + 5)
            .map(|index| format!("thread-{index}"))
            .collect::<Vec<_>>();
        let id_refs = ids.iter().map(String::as_str).collect::<Vec<_>>();
        let provider = SentBackfillProvider::new(&[("", &id_refs, None)]);

        assert!(backfill_sent_step(&database, BACKFILL_ACCOUNT, &provider)
            .await
            .unwrap());
        assert_eq!(provider.fetched().len(), SENT_BACKFILL_FETCHES_PER_STEP);
        assert_eq!(
            database.sent_backfill_progress(BACKFILL_ACCOUNT).unwrap(),
            Some(SentBackfillProgress {
                page: None,
                offset: SENT_BACKFILL_FETCHES_PER_STEP,
                scanned: 0
            })
        );

        assert!(!backfill_sent_step(&database, BACKFILL_ACCOUNT, &provider)
            .await
            .unwrap());
        assert_eq!(provider.fetched(), ids);
    }

    #[tokio::test]
    async fn sent_backfill_moves_past_threads_that_never_import() {
        let database = backfill_database();
        let ids = (0..SENT_BACKFILL_FETCHES_PER_STEP + 1)
            .map(|index| format!("gone-{index}"))
            .chain(["kept".to_string()])
            .collect::<Vec<_>>();
        let id_refs = ids.iter().map(String::as_str).collect::<Vec<_>>();
        let mut provider = SentBackfillProvider::new(&[("", &id_refs, None)]);
        provider.missing_threads = ids[..ids.len() - 1].to_vec();

        assert_eq!(run_sent_backfill(&database, &provider).await, 2);
        assert_eq!(provider.fetched(), ids);
        assert!(database
            .list_contact_suggestions(BACKFILL_ACCOUNT, "kept", 5)
            .unwrap()
            .iter()
            .any(|contact| contact.email == "kept@example.org"));
    }

    #[tokio::test]
    async fn sent_backfill_restarts_when_a_page_token_expires() {
        let database = backfill_database();
        let mut provider = SentBackfillProvider::new(&[("", &["fresh"], None)]);
        provider.expired_tokens = vec!["stale".into()];
        database
            .record_sent_backfill(
                BACKFILL_ACCOUNT,
                Some(&SentBackfillProgress {
                    page: Some("stale".into()),
                    offset: 3,
                    scanned: 100,
                }),
            )
            .unwrap();

        assert!(backfill_sent_step(&database, BACKFILL_ACCOUNT, &provider)
            .await
            .unwrap());
        assert_eq!(
            database.sent_backfill_progress(BACKFILL_ACCOUNT).unwrap(),
            Some(SentBackfillProgress::default())
        );
        run_sent_backfill(&database, &provider).await;
        assert_eq!(provider.fetched(), ["fresh"]);
    }

    #[tokio::test]
    async fn sent_backfill_stops_at_the_thread_limit() {
        let database = backfill_database();
        let provider = SentBackfillProvider::new(&[("p9", &["last", "beyond"], Some("p10"))]);
        database
            .record_sent_backfill(
                BACKFILL_ACCOUNT,
                Some(&SentBackfillProgress {
                    page: Some("p9".into()),
                    offset: 0,
                    scanned: MAX_SENT_BACKFILL_THREADS - 1,
                }),
            )
            .unwrap();

        assert!(!backfill_sent_step(&database, BACKFILL_ACCOUNT, &provider)
            .await
            .unwrap());
        assert_eq!(provider.fetched(), ["last"]);
        assert_eq!(
            database.sent_backfill_progress(BACKFILL_ACCOUNT).unwrap(),
            None
        );
    }

    #[tokio::test]
    async fn sent_backfill_surfaces_transient_failures_without_losing_progress() {
        struct FlakySearch;
        #[async_trait]
        impl MailSync for FlakySearch {
            async fn baseline_cursor(&self) -> ProviderResult<SyncCursor> {
                unreachable!()
            }
            async fn list_inbox(&self, _: Option<&str>) -> ProviderResult<ThreadPage> {
                unreachable!()
            }
            async fn poll(&self, _: &SyncCursor) -> ProviderResult<SyncBatch> {
                unreachable!()
            }
            async fn fetch_thread(&self, _: &str) -> ProviderResult<Vec<RawMessage>> {
                unreachable!()
            }
            async fn search(&self, _: &str, _: Option<&str>) -> ProviderResult<ThreadPage> {
                Err(ProviderError::RetryableServer("503".into()))
            }
        }
        let database = backfill_database();
        let saved = SentBackfillProgress {
            page: Some("p3".into()),
            offset: 7,
            scanned: 200,
        };
        database
            .record_sent_backfill(BACKFILL_ACCOUNT, Some(&saved))
            .unwrap();

        assert!(
            backfill_sent_step(&database, BACKFILL_ACCOUNT, &FlakySearch)
                .await
                .is_err()
        );
        assert_eq!(
            database.sent_backfill_progress(BACKFILL_ACCOUNT).unwrap(),
            Some(saved)
        );
    }

    // Phase 5 run 4: flipping `server_search` on for IMAP makes
    // `backfill_sent_if_pending` call `provider.search(SENT_BACKFILL_QUERY, ..)`
    // for IMAP accounts too. SENT_BACKFILL_QUERY is `in:sent -in:trash -in:spam`;
    // the negations (`-in:trash`, `-in:spam`) are `Raw` tokens the IMAP renderer
    // SKIPS (proven in `provider::imap::search` renderer tests and in the
    // provider's `search_exec::a_skipped_query_makes_no_network_call_and_returns
    // _empty`), so an IMAP `search()` returns an EMPTY page. This must make the
    // Sent backfill finish AT ONCE: no fetch, no error, progress cleared, and no
    // repeated work on later polls. Proven here through `backfill_sent_step` with
    // an IMAP-shaped provider that returns what the IMAP `search()` returns for
    // that query (an empty page) — provider-neutrally, no branching on kind.
    #[tokio::test]
    async fn imap_sent_backfill_finishes_at_once_because_the_negated_query_is_skipped() {
        // An IMAP-SHAPED provider: server_search is on, but `search()` for the
        // negated query returns an empty page (what the real IMAP search does
        // for a Skipped render). Driven through `backfill_sent_step`.
        struct ImapShapedSearch {
            searches: AtomicUsize,
        }
        #[async_trait]
        impl MailSync for ImapShapedSearch {
            async fn baseline_cursor(&self) -> ProviderResult<SyncCursor> {
                unreachable!()
            }
            async fn list_inbox(&self, _: Option<&str>) -> ProviderResult<ThreadPage> {
                unreachable!()
            }
            async fn poll(&self, _: &SyncCursor) -> ProviderResult<SyncBatch> {
                unreachable!()
            }
            async fn fetch_thread(&self, _: &str) -> ProviderResult<Vec<RawMessage>> {
                // The backfill must never fetch: the page is empty.
                panic!("backfill must not fetch when the server search is skipped");
            }
            async fn search(&self, query: &str, _: Option<&str>) -> ProviderResult<ThreadPage> {
                assert_eq!(query, SENT_BACKFILL_QUERY);
                self.searches.fetch_add(1, Ordering::SeqCst);
                // A Skipped render => empty page, next: None (no error).
                Ok(ThreadPage::default())
            }
        }

        let database = backfill_database();
        let provider = ImapShapedSearch {
            searches: AtomicUsize::new(0),
        };
        // Finishes at once: no more work, no error.
        assert!(
            !backfill_sent_step(&database, BACKFILL_ACCOUNT, &provider)
                .await
                .unwrap(),
            "an empty search finishes the Sent backfill in one step"
        );
        // Progress cleared (nothing left to resume), so later polls don't loop.
        assert_eq!(
            database.sent_backfill_progress(BACKFILL_ACCOUNT).unwrap(),
            None
        );
        assert_eq!(
            provider.searches.load(Ordering::SeqCst),
            1,
            "exactly one search, then done — no repeated scanning every poll"
        );
        // A follow-up step does nothing (progress is cleared) and never searches
        // again.
        assert!(!backfill_sent_step(&database, BACKFILL_ACCOUNT, &provider)
            .await
            .unwrap());
        assert_eq!(
            provider.searches.load(Ordering::SeqCst),
            1,
            "no repeated work"
        );
    }

    fn imap_label_test_service() -> (Arc<Database>, SyncService) {
        let account = "me@proton.me";
        let database = Arc::new(Database::open_memory());
        database
            .adopt_mail_account(account, crate::models::MailProviderKind::Imap)
            .unwrap();
        let settings = crate::provider::imap::ImapAccountSettings {
            label_storage: crate::provider::imap::LabelStorage::Folders,
            label_container: Some("Labels".into()),
            ..crate::test_util::fixtures::imap_settings()
        };
        database
            .save_imap_account_settings(account, &settings)
            .unwrap();
        let store = crate::provider::imap::ImapStateStore::new(database.clone(), account);
        for (name, special) in [("INBOX", None), ("Labels/Clients", None)] {
            store
                .upsert_mailbox(&crate::provider::imap::ImapMailbox {
                    name: name.into(),
                    delimiter: Some("/".into()),
                    special_use: special.map(str::to_string),
                    uidvalidity: 1,
                    uidnext: 1,
                    highestmodseq: None,
                    permanent_flags_json: None,
                    permanent_keywords: None,
                })
                .unwrap();
        }
        let service = SyncService::new(
            database.clone(),
            AccountAuth::Imap(crate::auth::ImapCredential::for_account(account)),
        );
        (database, service)
    }

    #[tokio::test]
    async fn imap_list_labels_does_not_block_on_sync_gate() {
        let (database, service) = imap_label_test_service();
        let _held_gate = service.gate.lock().await;

        let labels = tokio::time::timeout(Duration::from_secs(2), service.list_labels())
            .await
            .expect("IMAP list_labels must not wait on SyncService::gate")
            .expect("IMAP list_labels succeeds from local DB");
        let clients = labels
            .iter()
            .find(|label| label.name == "Clients")
            .expect("expected Labels/Clients in labels");
        assert_eq!(
            database.label_ids_named("me@proton.me", "Clients").unwrap(),
            vec![clients.id.clone()]
        );
    }

    #[tokio::test]
    async fn imap_list_labels_rejects_retired_account() {
        let (_database, service) = imap_label_test_service();
        service.retire().await;
        let error = service.list_labels().await.unwrap_err();
        assert!(error.contains(ACCOUNT_REMOVED), "{error}");
    }
}
