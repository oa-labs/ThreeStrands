//! Who holds the database connections, and for how long.
//!
//! Every writer lock and reader lease is recorded with the caller's source
//! location (`#[track_caller]` carries it from the `Database` method that
//! asked), the thread that holds it, and when it was taken. A lock wait or
//! hold longer than [`SLOW_LOCK`] logs a warning when it ends. A watchdog
//! thread, started only for a file-backed database, checks every
//! [`WATCHDOG_INTERVAL`] for connections held longer than [`STUCK_HOLD`] and
//! logs the holder and the callers queued behind it while it is still
//! happening, so a lock wedged for minutes shows in the log before it frees.
//!
//! The bookkeeping lock guards a short list and is never held across the
//! database work itself.

use std::{
    panic::Location,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Condvar, Mutex,
    },
    thread::{JoinHandle, Thread},
    time::{Duration, Instant},
};

/// A lock wait or hold at least this long is logged as a warning.
pub(super) const SLOW_LOCK: Duration = Duration::from_millis(250);
/// How often the watchdog looks at what is held.
pub(super) const WATCHDOG_INTERVAL: Duration = Duration::from_secs(5);
/// How long a connection must be held before the watchdog reports it.
pub(super) const STUCK_HOLD: Duration = Duration::from_secs(5);
/// How many queued writer callers a watchdog report names.
const REPORTED_WAITERS: usize = 5;

#[derive(Clone, Copy)]
pub(super) struct Thresholds {
    pub(super) slow: Duration,
    pub(super) stuck: Duration,
    pub(super) interval: Duration,
}

impl Default for Thresholds {
    fn default() -> Self {
        Self {
            slow: SLOW_LOCK,
            stuck: STUCK_HOLD,
            interval: WATCHDOG_INTERVAL,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Kind {
    Writer,
    Reader,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Writer => "writer",
            Kind::Reader => "reader",
        }
    }
}

struct Entry {
    id: u64,
    kind: Kind,
    /// Queued for the lock rather than holding it.
    waiting: bool,
    location: &'static Location<'static>,
    thread: Thread,
    since: Instant,
    last_reported: Option<Instant>,
}

struct Shared {
    thresholds: Thresholds,
    next_id: AtomicU64,
    entries: Mutex<Vec<Entry>>,
    /// Watchdog reports emitted, for tests.
    reports: AtomicU64,
}

/// A cheap handle to the shared bookkeeping, passed to the writer and the
/// reader pool.
#[derive(Clone)]
pub(super) struct LockRegistry {
    shared: Arc<Shared>,
}

impl LockRegistry {
    pub(super) fn new(thresholds: Thresholds) -> Self {
        Self {
            shared: Arc::new(Shared {
                thresholds,
                next_id: AtomicU64::new(0),
                entries: Mutex::new(Vec::new()),
                reports: AtomicU64::new(0),
            }),
        }
    }

    fn entries(&self) -> std::sync::MutexGuard<'_, Vec<Entry>> {
        self.shared
            .entries
            .lock()
            .unwrap_or_else(|error| error.into_inner())
    }

    fn insert(&self, kind: Kind, waiting: bool, location: &'static Location<'static>) -> Ticket {
        let id = self.shared.next_id.fetch_add(1, Ordering::Relaxed);
        let since = Instant::now();
        self.entries().push(Entry {
            id,
            kind,
            waiting,
            location,
            thread: std::thread::current(),
            since,
            last_reported: None,
        });
        Ticket {
            registry: self.clone(),
            id,
            since,
        }
    }

    fn remove(&self, id: u64) {
        let mut entries = self.entries();
        if let Some(position) = entries.iter().position(|entry| entry.id == id) {
            entries.swap_remove(position);
        }
    }

    /// Records that the calling thread is queued for a connection. Pair with
    /// [`Wait::acquired`] once the lock is taken.
    pub(super) fn begin_wait(&self, kind: Kind, location: &'static Location<'static>) -> Wait {
        Wait {
            ticket: self.insert(kind, true, location),
            kind,
            location,
        }
    }

    /// Entries for connections currently held, for tests.
    #[cfg(test)]
    pub(super) fn held_count(&self) -> usize {
        self.entries().iter().filter(|entry| !entry.waiting).count()
    }

    /// Decides what the watchdog reports at `now`: every connection held for
    /// at least the stuck threshold and not reported within the last interval,
    /// plus the callers queued for the writer. Returns the log lines.
    pub(super) fn stuck_reports(&self, now: Instant) -> Vec<String> {
        let thresholds = self.shared.thresholds;
        let mut entries = self.entries();
        let mut waiters: Vec<(Duration, &'static Location<'static>)> = entries
            .iter()
            .filter(|entry| entry.waiting && entry.kind == Kind::Writer)
            .map(|entry| (now.saturating_duration_since(entry.since), entry.location))
            .collect();
        waiters.sort_by_key(|(waited, _)| std::cmp::Reverse(*waited));
        let mut lines = Vec::new();
        for entry in entries.iter_mut().filter(|entry| !entry.waiting) {
            let held = now.saturating_duration_since(entry.since);
            let due = entry
                .last_reported
                .is_none_or(|at| now.saturating_duration_since(at) >= thresholds.interval);
            if held < thresholds.stuck || !due {
                continue;
            }
            entry.last_reported = Some(now);
            let mut line = format!(
                "database {} connection held for {:.1}s by {} on thread {:?} ({:?})",
                entry.kind.name(),
                held.as_secs_f64(),
                entry.location,
                entry.thread.name().unwrap_or("<unnamed>"),
                entry.thread.id(),
            );
            if entry.kind == Kind::Writer {
                line.push_str(&format!(
                    "; {} callers waiting on the writer",
                    waiters.len()
                ));
                for (waited, location) in waiters.iter().take(REPORTED_WAITERS) {
                    line.push_str(&format!(
                        " [{} waiting {:.1}s]",
                        location,
                        waited.as_secs_f64()
                    ));
                }
            }
            lines.push(line);
        }
        lines
    }

    fn report_stuck(&self, now: Instant) {
        for line in self.stuck_reports(now) {
            self.shared.reports.fetch_add(1, Ordering::Relaxed);
            log::warn!("{line}");
        }
    }

    #[cfg(test)]
    pub(super) fn reports_emitted(&self) -> u64 {
        self.shared.reports.load(Ordering::Relaxed)
    }
}

struct Ticket {
    registry: LockRegistry,
    id: u64,
    since: Instant,
}

impl Drop for Ticket {
    fn drop(&mut self) {
        self.registry.remove(self.id);
    }
}

/// A caller queued for a connection.
pub(super) struct Wait {
    ticket: Ticket,
    kind: Kind,
    location: &'static Location<'static>,
}

impl Wait {
    /// The lock is taken: stop counting as a waiter and start the hold.
    pub(super) fn acquired(self) -> Hold {
        let waited = self.ticket.since.elapsed();
        let registry = self.ticket.registry.clone();
        drop(self.ticket);
        if waited >= registry.shared.thresholds.slow {
            log::warn!(
                "database {} lock wait of {}ms at {}",
                self.kind.name(),
                waited.as_millis(),
                self.location
            );
        }
        Hold {
            ticket: registry.insert(self.kind, false, self.location),
            kind: self.kind,
            location: self.location,
        }
    }
}

/// A held connection. Dropping it ends the hold and logs it if it was slow.
pub(super) struct Hold {
    ticket: Ticket,
    kind: Kind,
    location: &'static Location<'static>,
}

impl Drop for Hold {
    fn drop(&mut self) {
        let held = self.ticket.since.elapsed();
        if held >= self.ticket.registry.shared.thresholds.slow {
            log::warn!(
                "database {} connection held for {}ms by {}",
                self.kind.name(),
                held.as_millis(),
                self.location
            );
        }
    }
}

/// The watchdog thread. Dropping it stops and joins the thread.
pub(super) struct Watchdog {
    stop: Arc<(Mutex<bool>, Condvar)>,
    handle: Option<JoinHandle<()>>,
}

impl Watchdog {
    pub(super) fn start(registry: LockRegistry) -> Self {
        let stop = Arc::new((Mutex::new(false), Condvar::new()));
        let signal = Arc::clone(&stop);
        let interval = registry.shared.thresholds.interval;
        let handle = std::thread::Builder::new()
            .name("database-watchdog".into())
            .spawn(move || {
                let (flag, wake) = &*signal;
                let mut stopped = flag.lock().unwrap_or_else(|error| error.into_inner());
                loop {
                    let (guard, _) = wake
                        .wait_timeout_while(stopped, interval, |stopped| !*stopped)
                        .unwrap_or_else(|error| error.into_inner());
                    stopped = guard;
                    if *stopped {
                        return;
                    }
                    registry.report_stuck(Instant::now());
                }
            })
            .ok();
        Self { stop, handle }
    }
}

impl Drop for Watchdog {
    fn drop(&mut self) {
        let (flag, wake) = &*self.stop;
        *flag.lock().unwrap_or_else(|error| error.into_inner()) = true;
        wake.notify_all();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}
