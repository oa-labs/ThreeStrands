//! Background WAL checkpointing for file-backed databases.
//!
//! The writer connection's automatic checkpoint is raised to a backstop
//! ([`BACKSTOP_CHECKPOINT_PAGES`]), so in normal use a commit never copies WAL
//! pages back into the database file while it holds the writer mutex. This
//! thread does that work instead, on its own connection, with
//! `PRAGMA wal_checkpoint(PASSIVE)`. PASSIVE never waits for or blocks a
//! writer or a reader: it copies the frames no reader still needs and stops
//! at the oldest reader's snapshot. It never takes the writer mutex.
//!
//! A PASSIVE round cannot reset the log while writes keep arriving, so during
//! a long write burst the WAL would otherwise keep growing. The backstop
//! makes the committing connection checkpoint once the WAL reaches that size,
//! which bounds it near [`WAL_HIGH_WATER_BYTES`] at the cost of one slow
//! commit per burst-sized stretch of writes.
//!
//! A reader that pins an old snapshot for a long time stops the WAL from
//! being reset, so it can grow. The thread logs one warning (at most once a
//! minute) when the WAL stays above a high-water mark for several rounds. It
//! does not escalate to RESTART or TRUNCATE, which would block writers; the
//! periodic TRUNCATE in the storage maintenance loop and the one on exit
//! still shrink the file.

use rusqlite::Connection;
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Condvar, Mutex, MutexGuard,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

/// How often the checkpointer copies WAL frames into the database file.
pub(super) const CHECKPOINT_INTERVAL: Duration = Duration::from_secs(2);
/// How long the checkpointer's connection waits on a lock before giving up on
/// a round. Short so the thread never stalls.
pub(super) const CHECKPOINT_BUSY_TIMEOUT: Duration = Duration::from_millis(100);
/// A WAL larger than this after a round counts toward being stuck.
pub(super) const WAL_HIGH_WATER_BYTES: u64 = 32 * 1024 * 1024;
/// The writer's `wal_autocheckpoint`, in pages, as set in `INITIAL_SCHEMA`:
/// [`WAL_HIGH_WATER_BYTES`] at SQLite's default 4 KiB page size.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the schema sets it as SQL; tests check they agree"
    )
)]
pub(super) const BACKSTOP_CHECKPOINT_PAGES: i64 = 8192;
/// How many consecutive rounds above the high-water mark, with frames the
/// checkpoint could not copy, make the WAL "stuck".
pub(super) const STUCK_ROUNDS: u32 = 5;
/// The least time between two stuck-WAL warnings.
pub(super) const STUCK_WARNING_INTERVAL: Duration = Duration::from_secs(60);

#[derive(Clone, Copy)]
pub(super) struct CheckpointSettings {
    pub(super) interval: Duration,
    pub(super) high_water_bytes: u64,
    pub(super) stuck_rounds: u32,
    pub(super) warning_interval: Duration,
}

impl Default for CheckpointSettings {
    fn default() -> Self {
        Self {
            interval: CHECKPOINT_INTERVAL,
            high_water_bytes: WAL_HIGH_WATER_BYTES,
            stuck_rounds: STUCK_ROUNDS,
            warning_interval: STUCK_WARNING_INTERVAL,
        }
    }
}

/// What one PASSIVE checkpoint reported.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct RoundOutcome {
    /// Frames in the WAL, or -1 when the database is not in WAL mode.
    pub(super) log_frames: i64,
    /// Frames copied into the database file so far.
    pub(super) checkpointed_frames: i64,
}

/// The checkpointer's own state: its connection, opened on first use, and the
/// run of stuck rounds.
pub(super) struct Checkpointer {
    path: PathBuf,
    settings: CheckpointSettings,
    connection: Option<Connection>,
    stuck_rounds: u32,
    last_warning: Option<Instant>,
}

impl Checkpointer {
    pub(super) fn new(path: &Path, settings: CheckpointSettings) -> Self {
        Self {
            path: path.to_path_buf(),
            settings,
            connection: None,
            stuck_rounds: 0,
            last_warning: None,
        }
    }

    fn connect(&mut self) -> rusqlite::Result<&Connection> {
        if self.connection.is_none() {
            let connection = Connection::open(&self.path)?;
            connection.busy_timeout(CHECKPOINT_BUSY_TIMEOUT)?;
            self.connection = Some(connection);
        }
        Ok(self.connection.as_ref().expect("connection was just set"))
    }

    /// Runs one PASSIVE checkpoint. Errors are logged, never returned, and the
    /// connection is reopened next round.
    pub(super) fn run_round(&mut self) -> Option<RoundOutcome> {
        match self.checkpoint() {
            Ok(outcome) => {
                self.track_stuck(outcome);
                Some(outcome)
            }
            Err(error) => {
                self.connection = None;
                log::warn!("database WAL checkpoint failed: {error}");
                None
            }
        }
    }

    fn checkpoint(&mut self) -> rusqlite::Result<RoundOutcome> {
        let connection = self.connect()?;
        let (log_frames, checkpointed_frames) =
            connection.query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |row| {
                Ok((row.get::<_, i64>(1)?, row.get::<_, i64>(2)?))
            })?;
        Ok(RoundOutcome {
            log_frames,
            checkpointed_frames,
        })
    }

    fn track_stuck(&mut self, outcome: RoundOutcome) {
        let page_size = self
            .connection
            .as_ref()
            .and_then(|connection| {
                connection
                    .query_row("PRAGMA page_size", [], |row| row.get::<_, i64>(0))
                    .ok()
            })
            .unwrap_or(4096)
            .max(1) as u64;
        let uncopied = outcome.log_frames > outcome.checkpointed_frames;
        let wal_bytes = outcome.log_frames.max(0) as u64 * page_size;
        if !(uncopied && wal_bytes > self.settings.high_water_bytes) {
            self.stuck_rounds = 0;
            return;
        }
        self.stuck_rounds = self.stuck_rounds.saturating_add(1);
        let due = self
            .last_warning
            .is_none_or(|at| at.elapsed() >= self.settings.warning_interval);
        if self.stuck_rounds >= self.settings.stuck_rounds && due {
            self.last_warning = Some(Instant::now());
            log::warn!(
                "database WAL is {} MB and has stayed above {} MB for {} checkpoint rounds; \
                 a long-lived reader is probably holding an old snapshot",
                wal_bytes / (1024 * 1024),
                self.settings.high_water_bytes / (1024 * 1024),
                self.stuck_rounds
            );
        }
    }
}

/// The checkpointer thread. Dropping it stops and joins the thread.
pub(super) struct CheckpointThread {
    stop: Arc<(Mutex<bool>, Condvar)>,
    rounds: Arc<AtomicU64>,
    /// Held for each round, and by [`Self::exclusive`]. SQLite runs one
    /// checkpoint at a time and does not wait for another to finish: a
    /// TRUNCATE that meets a round in progress reports busy and leaves the WAL
    /// in place. Explicit checkpoints take this first, so they never meet one.
    gate: Arc<Mutex<()>>,
    handle: Option<JoinHandle<()>>,
}

impl CheckpointThread {
    /// Starts the thread; its first round runs at once, which checkpoints
    /// whatever startup and migrations left in the WAL.
    pub(super) fn start(path: &Path, settings: CheckpointSettings) -> Self {
        let stop = Arc::new((Mutex::new(false), Condvar::new()));
        let rounds = Arc::new(AtomicU64::new(0));
        let signal = Arc::clone(&stop);
        let counter = Arc::clone(&rounds);
        let gate = Arc::new(Mutex::new(()));
        let round_gate = Arc::clone(&gate);
        let mut checkpointer = Checkpointer::new(path, settings);
        let handle = std::thread::Builder::new()
            .name("database-checkpointer".into())
            .spawn(move || {
                let (flag, wake) = &*signal;
                let mut stopped = flag.lock().unwrap_or_else(|error| error.into_inner());
                loop {
                    if *stopped {
                        return;
                    }
                    // Not holding the stop flag while checkpointing, so drop
                    // never waits on the stop mutex for a round to finish.
                    drop(stopped);
                    {
                        let _round = round_gate.lock().unwrap_or_else(|error| error.into_inner());
                        checkpointer.run_round();
                    }
                    counter.fetch_add(1, Ordering::SeqCst);
                    stopped = flag.lock().unwrap_or_else(|error| error.into_inner());
                    let (guard, _) = wake
                        .wait_timeout_while(stopped, settings.interval, |stopped| !*stopped)
                        .unwrap_or_else(|error| error.into_inner());
                    stopped = guard;
                }
            })
            .ok();
        Self {
            stop,
            rounds,
            gate,
            handle,
        }
    }

    /// Keeps the thread from starting a round until the guard drops, waiting
    /// for a round already running to finish.
    pub(super) fn exclusive(&self) -> MutexGuard<'_, ()> {
        self.gate.lock().unwrap_or_else(|error| error.into_inner())
    }

    /// How many rounds have finished.
    #[cfg(test)]
    pub(super) fn rounds(&self) -> Arc<AtomicU64> {
        Arc::clone(&self.rounds)
    }
}

impl Drop for CheckpointThread {
    fn drop(&mut self) {
        let _ = &self.rounds;
        let (flag, wake) = &*self.stop;
        *flag.lock().unwrap_or_else(|error| error.into_inner()) = true;
        wake.notify_all();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}
