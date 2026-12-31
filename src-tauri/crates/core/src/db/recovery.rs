//! Database startup, initialization, and corruption-only file recovery.

use super::imap_bodies::ImapBodyStore;
use super::maintenance::{latest_periodic_backup, path_string, pre_migration_backup, sidecar_path};
use super::Database;
use chrono::Utc;
use rusqlite::{params, Connection, ErrorCode, Transaction};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Mutex,
};

/// What [`open_with_recovery`] had to do to get a usable database open.
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum RecoveryOutcome {
    /// The database opened normally; no recovery was needed.
    Clean,
    /// The original file failed to open (or failed its post-open integrity
    /// check) and was replaced with the most recent periodic backup.
    RestoredFromBackup {
        corrupt_path: Option<String>,
        backup_path: String,
    },
    /// No usable backup existed, or the restored copy was itself broken, so
    /// a brand-new empty database was created. The caller is expected to
    /// trigger a full resync.
    FreshDatabase { corrupt_path: Option<String> },
}

/// Error from opening or initializing the database. Kept structured (rather
/// than collapsed to a `String`) so [`open_with_recovery`] can tell an
/// actually-corrupt file apart from a transient/environmental failure —
/// see [`OpenError::is_corruption`].
#[derive(Debug)]
pub enum OpenError {
    Sqlite(rusqlite::Error),
    /// `PRAGMA quick_check` ran successfully but reported a problem; the
    /// payload is its diagnostic text.
    IntegrityCheckFailed(String),
    Other(String),
}

impl std::fmt::Display for OpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OpenError::Sqlite(error) => write!(f, "{error}"),
            OpenError::IntegrityCheckFailed(detail) => {
                write!(f, "Database integrity check failed: {detail}")
            }
            OpenError::Other(message) => write!(f, "{message}"),
        }
    }
}

impl From<rusqlite::Error> for OpenError {
    fn from(error: rusqlite::Error) -> Self {
        OpenError::Sqlite(error)
    }
}

impl From<String> for OpenError {
    fn from(message: String) -> Self {
        OpenError::Other(message)
    }
}

impl OpenError {
    /// Whether this failure means the database file itself is broken, as
    /// opposed to a transient or environmental problem (disk full,
    /// permissions, another process holding a lock, a migration bug, …)
    /// that replacing the file would not fix and could make worse.
    /// [`open_with_recovery`] only quarantines and replaces the file for
    /// this class of error.
    fn is_corruption(&self) -> bool {
        match self {
            OpenError::IntegrityCheckFailed(_) => true,
            OpenError::Sqlite(rusqlite::Error::SqliteFailure(sqlite_error, _)) => matches!(
                sqlite_error.code,
                ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase
            ),
            _ => false,
        }
    }
}

impl Database {
    pub fn open(path: &Path) -> Result<Self, super::OpenError> {
        Self::open_with_settings(path, Default::default(), Default::default())
    }

    /// [`Self::open`] with the lock diagnostics' thresholds set, so tests can
    /// watch a held lock without waiting seconds.
    #[cfg(test)]
    pub(super) fn open_with_lock_thresholds(
        path: &Path,
        thresholds: super::lock_diagnostics::Thresholds,
    ) -> Result<Self, super::OpenError> {
        Self::open_with_settings(path, thresholds, Default::default())
    }

    /// [`Self::open_with_lock_thresholds`] with the background checkpointer's
    /// settings set too.
    pub(super) fn open_with_settings(
        path: &Path,
        thresholds: super::lock_diagnostics::Thresholds,
        checkpoint: super::wal_checkpointer::CheckpointSettings,
    ) -> Result<Self, super::OpenError> {
        // Checked before opening: a clean shutdown checkpoints WAL back to
        // (near) zero length, so a non-empty WAL here means the last run
        // didn't shut down cleanly.
        let had_pending_wal = wal_sidecar_nonempty(path);
        let mut connection = Connection::open(path)?;
        restrict_to_owner(path);
        register_connection_functions(&connection)?;
        connection.execute_batch(crate::schema::INITIAL_SCHEMA)?;
        let reset_running = connection.execute(
            "UPDATE mutations SET state = 'pending', last_error = 'Interrupted before acknowledgement'
             WHERE state = 'running'",
            [],
        )?;
        let version_before_migration: i64 =
            connection.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if version_before_migration < crate::schema::LATEST_VERSION {
            // Best-effort: a failed snapshot (e.g. a full disk) must not
            // block the migration itself — the migration's own single
            // transaction is the real safety net either way.
            let _ = pre_migration_backup(&connection, path, version_before_migration);
        }
        let imap_bodies = ImapBodyStore::open(path)?;
        crate::schema::migrate_with_imap_cache(&mut connection, |source| {
            imap_bodies.copy_legacy(source).map_err(String::from)
        })
        .map_err(OpenError::Other)?;
        ensure_query_indexes(&connection)?;
        if had_pending_wal || reset_running > 0 {
            run_quick_check(&connection)?;
        }
        seed_if_empty(&connection)?;
        let locks = super::lock_diagnostics::LockRegistry::new(thresholds);
        let database = Self {
            // Started last: the writer has finished its migrations, so the
            // first round checkpoints whatever they left in the WAL.
            checkpointer: Some(super::wal_checkpointer::CheckpointThread::start(
                path, checkpoint,
            )),
            readers: Some(super::readers::ReaderPool::open(path, locks.clone())?),
            connection: Mutex::new(connection),
            _watchdog: Some(super::lock_diagnostics::Watchdog::start(locks.clone())),
            locks,
            imap_bodies,
            path: Some(path.to_path_buf()),
            replicated_sync_projecting: Mutex::new(HashMap::new()),
            gmail_identity_refresh_failures: Mutex::new(HashMap::new()),
            deferred_control_objects: Mutex::new(Default::default()),
        };
        // Reconcile Gmail canonical/legacy snooze aliases on open so existing
        // schedules from either connection mode are recognised locally.
        database
            .reconcile_all_snooze_aliases()
            .map_err(|error| OpenError::Other(error.to_string()))?;
        // The v44 contact-interactions reindex was an upgrade-only fixup for
        // databases below v44. The historical migration chain is retired and
        // migrate() refuses any database below the v74 baseline, so the only
        // versions that reach here are a fresh database (nothing to rebuild)
        // and one already at or above the baseline. The rebuild is gone with
        // the chain.
        Ok(database)
    }

    /// A fully migrated, seeded in-memory database. The migration chain runs
    /// once per test binary into a template; each call copies that template
    /// with SQLite's online backup, then redoes the per-connection setup.
    #[cfg(any(test, feature = "test-support"))]
    pub fn open_memory() -> Self {
        static TEMPLATE: std::sync::OnceLock<Mutex<Connection>> = std::sync::OnceLock::new();
        let template = TEMPLATE.get_or_init(|| {
            let database = Self::open_memory_migrating();
            let connection = database.connection.into_inner().unwrap();
            Mutex::new(connection)
        });
        let connection = {
            let source = template.lock().unwrap_or_else(|e| e.into_inner());
            copy_memory_database(&source)
        };
        Self::from_memory_connection(connection)
    }

    /// Builds an in-memory database by running the real migration chain.
    #[cfg(any(test, feature = "test-support"))]
    pub fn open_memory_migrating() -> Self {
        let mut connection = Connection::open_in_memory().unwrap();
        register_connection_functions(&connection).unwrap();
        connection
            .execute_batch(crate::schema::INITIAL_SCHEMA)
            .unwrap();
        crate::schema::migrate(&mut connection).unwrap();
        ensure_query_indexes(&connection).unwrap();
        seed_if_empty(&connection).unwrap();
        let database = Self::from_memory_connection(connection);
        database.rebuild_contact_interactions().unwrap();
        database.reconcile_all_snooze_aliases().unwrap();
        database
    }

    #[cfg(any(test, feature = "test-support"))]
    fn from_memory_connection(connection: Connection) -> Self {
        Self {
            checkpointer: None,
            readers: None,
            connection: Mutex::new(connection),
            locks: super::lock_diagnostics::LockRegistry::new(Default::default()),
            _watchdog: None,
            imap_bodies: ImapBodyStore::open_memory(),
            path: None,
            replicated_sync_projecting: Mutex::new(HashMap::new()),
            gmail_identity_refresh_failures: Mutex::new(HashMap::new()),
            deferred_control_objects: Mutex::new(Default::default()),
        }
    }
}

pub(super) fn register_connection_functions(connection: &Connection) -> rusqlite::Result<()> {
    super::files::register_functions(connection)?;
    super::correspondence_summaries::register_functions(connection)
}

/// Copies a database into a new in-memory connection and repeats the
/// per-connection setup a fresh migration performs: the SQL functions and
/// the connection pragmas from the initial schema.
#[cfg(any(test, feature = "test-support"))]
fn copy_memory_database(source: &Connection) -> Connection {
    use rusqlite::ffi;
    let destination = Connection::open_in_memory().unwrap();
    // SAFETY: both handles belong to live connections that outlive the
    // backup, which is finished before the block ends.
    unsafe {
        let backup = ffi::sqlite3_backup_init(
            destination.handle(),
            c"main".as_ptr(),
            source.handle(),
            c"main".as_ptr(),
        );
        assert!(!backup.is_null(), "SQLite refused to start the backup");
        let step = ffi::sqlite3_backup_step(backup, -1);
        let finish = ffi::sqlite3_backup_finish(backup);
        assert!(
            step == ffi::SQLITE_DONE && finish == ffi::SQLITE_OK,
            "SQLite backup failed: step {step}, finish {finish}"
        );
    }
    register_connection_functions(&destination).unwrap();
    // The pragma lines of `INITIAL_SCHEMA`; the journal mode is stored in the
    // database and does not apply to memory databases.
    destination
        .execute_batch(
            "PRAGMA foreign_keys = ON; PRAGMA synchronous = NORMAL; \
             PRAGMA secure_delete = ON; PRAGMA busy_timeout = 5000; \
             PRAGMA wal_autocheckpoint = 8192; PRAGMA journal_size_limit = 67108864;",
        )
        .unwrap();
    destination
}

/// Best-effort: narrow the database file to owner-only access. Not fatal if
/// it fails (e.g. an unsupported filesystem) since the containing directory
/// is already locked down by the caller.
#[cfg(unix)]
pub(super) fn restrict_to_owner(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
}

#[cfg(not(unix))]
pub(super) fn restrict_to_owner(_path: &Path) {}

pub(super) fn wal_sidecar_nonempty(path: &Path) -> bool {
    std::fs::metadata(sidecar_path(path, "-wal"))
        .map(|metadata| metadata.len() > 0)
        .unwrap_or(false)
}

/// Runs `PRAGMA quick_check` (a cheap, non-exhaustive integrity check, unlike
/// the much slower `integrity_check`). Only called when startup looked
/// suspicious in the first place — see the callers in [`Database::open`].
fn run_quick_check(connection: &Connection) -> Result<(), OpenError> {
    let result: String = connection.query_row("PRAGMA quick_check", [], |row| row.get(0))?;
    if result == "ok" {
        Ok(())
    } else {
        Err(OpenError::IntegrityCheckFailed(result))
    }
}

/// Moves a broken database file (and its `-wal`/`-shm` sidecars, if present)
/// aside rather than deleting it, so it remains available for support/
/// diagnosis. Returns the quarantined main file's path.
fn quarantine_broken_database(path: &Path) -> Option<PathBuf> {
    if !path.exists() {
        return None;
    }
    let timestamp = Utc::now().format("%Y%m%dT%H%M%S%.3fZ");
    let suffix = format!(".corrupt-{timestamp}");
    let quarantined = sidecar_path(path, &suffix);
    for extra in ["-wal", "-shm"] {
        let source = sidecar_path(path, extra);
        if source.exists() {
            let _ = std::fs::rename(&source, sidecar_path(&quarantined, extra));
        }
    }
    std::fs::rename(path, &quarantined).ok()?;
    Some(quarantined)
}

/// Opens the database at `path`, recovering from a corrupt file rather than
/// failing to launch at all: retries against the most recent periodic
/// backup, and falls all the way back to a fresh empty database if no usable
/// backup exists. The original file is quarantined (renamed aside, not
/// deleted) at each step so it stays available for diagnosis.
///
/// Only a corruption-class failure (a structured SQLite corruption error, or
/// a failed `quick_check`) triggers this — see [`OpenError::is_corruption`].
/// Anything else (disk full, permissions, a lock held by another process, a
/// migration bug, …) leaves the file untouched and aborts startup instead,
/// since replacing it in that case could discard a perfectly good database.
pub fn open_with_recovery(path: &Path) -> (Database, RecoveryOutcome) {
    let error = match Database::open(path) {
        Ok(database) => return (database, RecoveryOutcome::Clean),
        Err(error) => error,
    };

    if !error.is_corruption() {
        panic!(
            "Unable to open local database at {}: {error}. This does not look like database \
             corruption, so the existing file was left in place rather than replaced — check \
             for a full disk, a permissions problem, or another process holding the database open.",
            path.display()
        );
    }

    // A restored primary can describe an older IMAP server or login.
    // Its metadata must never be paired with bodies from the current cache.
    ImapBodyStore::discard(path).unwrap_or_else(|error| panic!("{error}"));
    let corrupt_path = quarantine_broken_database(path).map(|p| path_string(&p));

    if let Some(backup) = latest_periodic_backup(path) {
        if std::fs::copy(&backup, path).is_ok() {
            match Database::open(path) {
                Ok(database) => {
                    return (
                        database,
                        RecoveryOutcome::RestoredFromBackup {
                            corrupt_path,
                            backup_path: path_string(&backup),
                        },
                    );
                }
                Err(_) => {
                    // The restored copy is itself unusable; discard it and
                    // fall through to a fresh database below.
                    ImapBodyStore::discard(path).unwrap_or_else(|error| panic!("{error}"));
                    let _ = std::fs::remove_file(path);
                    let _ = std::fs::remove_file(sidecar_path(path, "-wal"));
                    let _ = std::fs::remove_file(sidecar_path(path, "-shm"));
                }
            }
        }
    }

    let database = Database::open(path).unwrap_or_else(|error| {
        panic!("Unable to open local database even starting fresh: {error}")
    });
    (database, RecoveryOutcome::FreshDatabase { corrupt_path })
}

fn ensure_query_indexes(connection: &Connection) -> rusqlite::Result<()> {
    connection.execute_batch(
        "CREATE INDEX IF NOT EXISTS threads_account_mailbox_order
         ON threads(account_id, trashed, archived, last_received_at DESC);
         CREATE INDEX IF NOT EXISTS threads_mailbox_order
         ON threads(trashed, archived, last_received_at DESC);
         CREATE INDEX IF NOT EXISTS mutations_account_pending
         ON mutations(account_id, state, created_at);",
    )
}

fn seed_if_empty(connection: &Connection) -> rusqlite::Result<()> {
    let count: i64 = connection.query_row("SELECT count(*) FROM threads", [], |row| row.get(0))?;
    if count != 0 {
        return Ok(());
    }
    let transaction = connection.unchecked_transaction()?;
    insert_demo(
        &transaction,
        "welcome",
        "Welcome to ThreeStrands",
        "A keyboard-first inbox that keeps your mail on this device.",
        "ThreeStrands",
        "2026-03-05T16:30:00Z",
        true,
        false,
        "<p>Welcome to <strong>ThreeStrands</strong>.</p><p>Use <kbd>j</kbd> and <kbd>k</kbd> to move, <kbd>e</kbd> to archive, <kbd>s</kbd> to star, and <kbd>⌘K</kbd> to open the command palette.</p>",
    )?;
    transaction.commit()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn insert_demo(
    transaction: &Transaction<'_>,
    id: &str,
    subject: &str,
    snippet: &str,
    participant: &str,
    sent_at: &str,
    unread: bool,
    starred: bool,
    body: &str,
) -> rusqlite::Result<()> {
    let participants = serde_json::to_string(&[participant]).expect("static data serializes");
    let labels = serde_json::to_string(&["INBOX"]).expect("static data serializes");
    transaction.execute(
        "INSERT INTO threads(
            id, provider_thread_id, subject, snippet, participants_json, last_message_at,
            unread, starred, archived, labels_json, trashed, account_id, summary,
            summary_generated_at, has_attachments, last_received_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0, ?9, 0, 'default', NULL, NULL, 0, ?6)",
        params![
            id,
            format!("demo-{id}"),
            subject,
            snippet,
            participants,
            sent_at,
            unread,
            starred,
            labels
        ],
    )?;
    transaction.execute(
        "INSERT INTO messages(
            id, thread_id, sender, sender_email, recipients_json, sent_at, body_html, body_text, unread
         ) VALUES (?1, ?2, ?3, 'hello@threestrands.local', ?4, ?5, ?6, ?7, ?8)",
        params![
            format!("{id}-message"),
            id,
            format!("{participant} <hello@threestrands.local>"),
            "[\"You <you@example.com>\"]",
            sent_at,
            body,
            snippet,
            unread,
        ],
    )?;
    transaction.execute(
        "INSERT INTO thread_search(thread_id, subject, snippet, participants, body)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![id, subject, snippet, participant, snippet],
    )?;
    transaction.execute(
        "INSERT INTO thread_search_rows(thread_id, search_rowid) VALUES (?1, last_insert_rowid())",
        [id],
    )?;
    Ok(())
}

#[cfg(test)]
#[path = "tests/recovery.rs"]
mod tests;
