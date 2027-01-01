//! Shared database connection and error infrastructure.
//!
//! All persistence lives under `db/`: feature modules own their SQL and tests,
//! and the rest of the app calls named `Database` methods. Connection
//! handles are private to this module, and `db/tests/boundary.rs` rejects SQL or
//! `rusqlite` in production code anywhere else.
//! Operations that coordinate features (ingestion and settings transfer) keep
//! a single caller-owned transaction.

use rusqlite::Connection;
use std::{
    collections::HashMap,
    ops::{Deref, DerefMut},
    panic::Location,
    path::PathBuf,
    sync::{Mutex, MutexGuard},
    thread::ThreadId,
};

mod accounts;
pub use accounts::switch_to_imap::{GmailImapSwitchPreview, SplitLabelChoice};
mod agents;
mod ai;
mod calendar_accounts;
pub mod client_storage;
mod co_recipients;
mod compose_settings;
pub mod contact_groups;
pub mod contact_management;
mod contact_suggestions;
pub mod contacts;
mod correspondence_summaries;
pub mod daily_plan;
pub mod drafts;
mod enrollment;
mod files;
pub mod gmail_identities;
mod goals;
pub mod google_oauth_clients;
pub mod imap;
mod imap_bodies;
mod ingestion;
mod join_codes;
mod labels;
mod lock_diagnostics;
mod mail_sync;
mod maintenance;
pub mod microsoft_oauth_clients;
// Consumed by the MCP host, Settings, and tools as their beads land
// (settings/client CRUD for .5, approval decisions for .6).
#[cfg(desktop)]
#[allow(dead_code)]
pub mod mcp;
#[cfg(desktop)]
#[allow(dead_code)]
pub mod mcp_proposals;
pub mod meeting_agenda;
pub mod meeting_follow_through;
pub mod meetings;
pub mod messages;
#[cfg(any(test, target_os = "android"))]
pub mod mobile_drafts;
mod mutations;
pub mod note_additions;
pub mod note_attachments;
pub mod note_entities;
pub mod note_publishing;
pub mod notes;
pub mod org_channels;
pub mod organizations;
pub mod plan_review;
pub mod plan_save;
pub mod plan_sources;
pub mod profile_cleanup;
mod wal_checkpointer;
pub use note_additions::{AddToNoteRequest, NoteAddition};
pub use note_entities::{MeetingCapture, NoteDocument, NoteTask};
pub mod offered_holds;
mod outbox;
mod readers;
pub mod receipts;
pub mod recordings;
mod recovery;
pub mod replicated_sync;
mod scheduled_send;
mod search;
mod sender;
pub mod sender_feedback;
pub mod sender_rules;
mod server_drafts;
mod settings_transfer;
pub mod shared_links;
mod signatures;
pub mod signing_preferences;
mod snippets;
pub mod snoozes;
pub mod split_inboxes;
pub mod sync_state;
mod synced_preferences;
mod system_contacts;
pub mod task_attachments;
pub mod task_suggestions;
mod tasks;
mod threads;
pub use compose_settings::SignatureVerification;
pub use threads::AccountInboxCount;
mod today;
mod triage;

pub use drafts::DraftHandoff;
pub use join_codes::{
    rfc3339_from_ms, JoinCodeEnrollmentCommit, JoinCodeRosterEntry, RedemptionRecord,
};
pub use labels::cache_label_listing;
pub use mail_sync::SentBackfillProgress;
pub use mutations::PendingMutation;
pub use notes::reconcile_titles;
pub use recovery::{open_with_recovery, OpenError, RecoveryOutcome};
pub use scheduled_send::{record_schedule_report, ScheduledDraftRow};
pub use sender::{
    payload_smime_kind, PayloadSmimeKind, SmimeCertificateRecord, StoredSignature,
    StoredSmimeCertificate, StoredSmimeSigner, StoredSmimeVerification, StoredVerification,
    MAX_SENDER_THREADS,
};
pub use settings_transfer::TransferImportData;
pub use signing_preferences::SigningPreference;
pub use threads::MailViewFlags;
pub use today::PROMISE_LOOKBACK_DAYS;

#[cfg(any(test, feature = "test-support"))]
pub mod test_support;

/// Errors produced by the local persistence layer. The command surface still
/// converts these to strings for backwards compatibility with the frontend,
/// but database and sync code can preserve the original category until that
/// boundary.
#[derive(Debug, thiserror::Error)]
pub enum DatabaseError {
    #[error("database task was cancelled")]
    TaskCancelled,
    #[error("database connection lock was poisoned")]
    ConnectionPoisoned,
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    /// Input or state the operation refuses. The message is user-facing.
    #[error("{0}")]
    Validation(String),
    /// An optimistic-concurrency conflict, such as a stale draft revision or
    /// an outbox row that changed state concurrently.
    #[error("{0}")]
    Conflict(String),
    /// The named record does not exist, e.g. `NotFound("Thread")`.
    #[error("{0} not found")]
    NotFound(&'static str),
    #[error("database serialization failed: {0}")]
    Serialization(String),
    /// Stored or replicated data that no longer decodes, such as a malformed
    /// device id or synced payload.
    #[error("{0}")]
    Corrupt(String),
    /// The OS keychain refused an operation the database write depends on.
    #[error("{0}")]
    Keychain(String),
}

pub type DbResult<T> = Result<T, DatabaseError>;

impl DatabaseError {
    pub fn invalid(message: impl Into<String>) -> Self {
        Self::Validation(message.into())
    }

    pub fn conflict(message: impl Into<String>) -> Self {
        Self::Conflict(message.into())
    }

    pub fn corrupt(message: impl Into<String>) -> Self {
        Self::Corrupt(message.into())
    }
}

/// Compatibility conversion for Tauri commands and older async service APIs
/// that still expose `Result<_, String>` to the frontend.
impl From<DatabaseError> for String {
    fn from(error: DatabaseError) -> Self {
        error.to_string()
    }
}

pub struct Database {
    // Declared first so the checkpointer's connection is closed before the
    // writer's: SQLite checkpoints and removes the WAL when the last closes.
    checkpointer: Option<wal_checkpointer::CheckpointThread>,
    // Drop readers first so the writer can checkpoint when it closes.
    readers: Option<readers::ReaderPool>,
    connection: Mutex<Connection>,
    /// Who holds the writer and reader connections, for slow-lock warnings and
    /// the watchdog.
    locks: lock_diagnostics::LockRegistry,
    imap_bodies: imap_bodies::ImapBodyStore,
    /// `None` only for the in-memory test database, which has no file to
    /// snapshot or checkpoint alongside.
    path: Option<PathBuf>,
    /// Threads currently applying an already-authenticated remote (or
    /// conflict-resolution) operation into local tables, with their nesting
    /// depth, so the shared materializer path used by both local commands
    /// and that projection does not re-enqueue the projected write as a new
    /// local event. Scoped per thread: a local command running on another
    /// thread while a projection is in progress must still be recorded. See
    /// `replicated_sync.rs`.
    pub replicated_sync_projecting: Mutex<HashMap<ThreadId, usize>>,
    /// Per account, when its Gmail sending addresses last failed to refresh
    /// and how many times in a row. Kept in memory: a restart may simply try
    /// again.
    pub gmail_identity_refresh_failures: Mutex<HashMap<String, (i64, u32)>>,
    /// Control objects the enrollment sweep couldn't verify yet, as CIDs and
    /// retry state only. In memory: a restart simply starts over.
    pub deferred_control_objects: Mutex<crate::enrollment::DeferredControlObjects>,
    /// Stops the lock watchdog thread when the database drops. `None` for the
    /// in-memory test database.
    _watchdog: Option<lock_diagnostics::Watchdog>,
}

/// The writer connection guard. It dereferences to the connection and, while
/// alive, keeps the writer's holder recorded for the diagnostics.
pub struct WriterGuard<'a> {
    connection: MutexGuard<'a, Connection>,
    _hold: lock_diagnostics::Hold,
}

impl Deref for WriterGuard<'_> {
    type Target = Connection;
    fn deref(&self) -> &Connection {
        &self.connection
    }
}

impl DerefMut for WriterGuard<'_> {
    fn deref_mut(&mut self) -> &mut Connection {
        &mut self.connection
    }
}

impl Database {
    // Connection helpers stay private to `db`: persistence goes through named
    // `Database` methods. Tests elsewhere use the `test_*` accessors in
    // `test_support`.
    //
    // `#[track_caller]` runs through every helper below, so a slow or stuck
    // lock is attributed to the `Database` method that asked for it.
    #[track_caller]
    fn connection(&self) -> DbResult<WriterGuard<'_>> {
        let wait = self
            .locks
            .begin_wait(lock_diagnostics::Kind::Writer, Location::caller());
        let connection = self
            .connection
            .lock()
            .map_err(|_| DatabaseError::ConnectionPoisoned)?;
        Ok(WriterGuard {
            connection,
            _hold: wait.acquired(),
        })
    }

    /// Runs an operation while holding the writer connection guard.
    #[track_caller]
    pub(crate) fn with_connection<R>(
        &self,
        work: impl FnOnce(&Connection) -> DbResult<R>,
    ) -> DbResult<R> {
        let connection = self.connection()?;
        work(&connection)
    }

    /// Runs a query on a pooled file reader. In-memory test databases have
    /// their own private SQLite database and read through their sole connection.
    #[track_caller]
    fn with_read_connection<R>(
        &self,
        work: impl FnOnce(&Connection) -> DbResult<R>,
    ) -> DbResult<R> {
        match &self.readers {
            Some(readers) => readers.with_connection(work),
            None => self.with_connection(work),
        }
    }

    /// Pins one committed snapshot across related queries while sync writes.
    #[track_caller]
    fn with_read_snapshot<R>(&self, work: impl FnOnce(&Connection) -> DbResult<R>) -> DbResult<R> {
        self.with_read_connection(|connection| {
            let snapshot = rusqlite::Transaction::new_unchecked(
                connection,
                rusqlite::TransactionBehavior::Deferred,
            )?;
            let result = work(&snapshot)?;
            snapshot.commit()?;
            Ok(result)
        })
    }

    /// Runs an operation in a transaction and commits only when the operation
    /// succeeds. Dropping the transaction on an error rolls it back.
    #[track_caller]
    fn with_transaction<R>(
        &self,
        work: impl FnOnce(&rusqlite::Transaction<'_>) -> DbResult<R>,
    ) -> DbResult<R> {
        let mut connection = self.connection()?;
        let transaction = connection.transaction()?;
        let result = work(&transaction)?;
        transaction.commit()?;
        Ok(result)
    }
}

pub fn normalize_sender(value: &str) -> (String, String) {
    let trimmed = value.trim();
    let candidate = match (trimmed.rfind('<'), trimmed.rfind('>')) {
        (Some(open), Some(close)) if close > open => &trimmed[open + 1..close],
        _ => trimmed,
    };
    let email = candidate
        .trim()
        .trim_matches(|character| character == '"' || character == '\'')
        .to_ascii_lowercase();
    let domain = email
        .rsplit_once('@')
        .map(|(_, domain)| domain.to_string())
        .unwrap_or_default();
    (email, domain)
}

/// The NORMALIZED set of addresses that count as "sent by me" for one account:
/// every sending identity, not only the login address (`docs/imap-design.md`,
/// "Identities" > "Sent by me"). An IMAP account reads its stored identity
/// list from `imap_account_settings.identities_json`; Gmail reads its verified
/// cache, or yields `{account}` until discovery. The account/login address
/// is always included, preserving single-identity account behavior.
///
/// This is ONE query per call (the identities JSON for the account), so a
/// caller running inside a sync/triage transaction loads it ONCE per
/// thread/batch and reuses the returned set across every message — no second
/// connection and no N+1. Addresses are normalized the same way
/// `normalize_sender` normalizes a message's From (ASCII-lowercase, plus-tags
/// preserved), so the two never disagree about whether a `From` is "mine".
pub fn sending_addresses_for_account(
    connection: &rusqlite::Connection,
    account_id: &str,
) -> std::collections::BTreeSet<String> {
    use rusqlite::OptionalExtension;
    if let Ok(Some(identities)) = gmail_identities::cached_gmail_identities(connection, account_id)
    {
        return identities
            .iter()
            .map(crate::provider::imap::identity_normalized)
            .collect();
    }
    // Read the stored identity list (if this is an IMAP account with a row).
    let stored: Vec<crate::provider::imap::Identity> = connection
        .query_row(
            "SELECT identities_json FROM imap_account_settings WHERE account_id = ?1",
            [account_id],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .ok()
        .flatten()
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default();
    crate::provider::imap::account_identities(account_id, &stored)
        .iter()
        .map(crate::provider::imap::identity_normalized)
        .collect()
}

pub fn decode_json(value: String) -> rusqlite::Result<Vec<String>> {
    serde_json::from_str(&value).map_err(|error| {
        rusqlite::Error::FromSqlConversionFailure(
            value.len(),
            rusqlite::types::Type::Text,
            Box::new(error),
        )
    })
}

pub(super) fn display_error(error: impl std::fmt::Display) -> DatabaseError {
    DatabaseError::Validation(error.to_string())
}

pub fn serialization_error(error: serde_json::Error) -> DatabaseError {
    DatabaseError::Serialization(error.to_string())
}

#[cfg(test)]
#[path = "db/tests/connection.rs"]
mod connection_tests;

#[cfg(test)]
#[path = "db/tests/boundary.rs"]
mod boundary_tests;

#[cfg(test)]
#[path = "db/tests/lock_diagnostics.rs"]
mod lock_diagnostics_tests;

#[cfg(test)]
#[path = "db/tests/wal_checkpointer.rs"]
mod wal_checkpointer_tests;

#[cfg(test)]
#[path = "db/tests/write_paths.rs"]
mod write_paths_tests;
