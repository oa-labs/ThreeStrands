//! Schema migrations v126 through v158, in ascending version order.
//! Bodies are unchanged; the registry in the parent module applies them.

use chrono::Utc;

use super::ensure_note_search_schema;
use super::ensure_note_task_origin_column;
use super::error;
use super::reindex_notes;

pub(super) fn to_v126(tx: &rusqlite::Transaction) -> Result<(), String> {
    // Meeting recordings and their transcripts. Device-local by design: none
    // of these tables replicate, sync, or enter settings transfer, because
    // they hold audio of other people. `event_target` is the event
    // occurrence's `NoteReference::target()` (its href without contact or
    // series), the key `list_recordings` looks an occurrence up by.
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS meeting_recordings (
             id TEXT PRIMARY KEY,
             event_ref TEXT,
             event_target TEXT,
             title TEXT NOT NULL,
             started_at TEXT NOT NULL,
             ended_at TEXT,
             duration_ms INTEGER NOT NULL DEFAULT 0,
             state TEXT NOT NULL CHECK (state IN
                 ('recording','interrupted','recorded','transcribing','transcribed','failed')),
             engine TEXT,
             model TEXT,
             audio_dir TEXT NOT NULL,
             audio_deleted_at TEXT,
             recap_json TEXT,
             reviewed_operation_id TEXT,
             error TEXT
         );
         CREATE INDEX IF NOT EXISTS meeting_recordings_by_event
             ON meeting_recordings(event_target, started_at DESC);
         CREATE TABLE IF NOT EXISTS meeting_recording_tracks (
             recording_id TEXT NOT NULL REFERENCES meeting_recordings(id) ON DELETE CASCADE,
             track TEXT NOT NULL CHECK (track IN ('mic','system')),
             state TEXT NOT NULL CHECK (state IN ('active','failed','unavailable')),
             device_name TEXT,
             first_frame_offset_ms INTEGER,
             error TEXT,
             PRIMARY KEY (recording_id, track)
         );
         CREATE TABLE IF NOT EXISTS meeting_recording_segments (
             recording_id TEXT NOT NULL REFERENCES meeting_recordings(id) ON DELETE CASCADE,
             seq INTEGER NOT NULL,
             track TEXT NOT NULL CHECK (track IN ('mic','system')),
             start_ms INTEGER NOT NULL,
             end_ms INTEGER NOT NULL,
             text TEXT NOT NULL,
             dropped_as_echo INTEGER NOT NULL DEFAULT 0 CHECK (dropped_as_echo IN (0,1)),
             PRIMARY KEY (recording_id, seq)
         );
         CREATE TABLE IF NOT EXISTS meeting_recording_settings (
             id INTEGER PRIMARY KEY CHECK (id = 1),
             settings_json TEXT NOT NULL
         );",
    )
    .map_err(error)?;
    Ok(())
}

pub(super) fn to_v127(tx: &rusqlite::Transaction) -> Result<(), String> {
    let has_column = |table: &str, column: &str| -> Result<bool, String> {
        tx.query_row(
            &format!(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('{table}') WHERE name='{column}')"
            ),
            [],
            |row| row.get(0),
        )
        .map_err(error)
    };
    if !has_column("meeting_recording_segments", "rms")? {
        tx.execute_batch("ALTER TABLE meeting_recording_segments ADD COLUMN rms REAL;")
            .map_err(error)?;
    }
    if !has_column("meeting_recording_tracks", "is_headphones")? {
        tx.execute_batch(
            "ALTER TABLE meeting_recording_tracks ADD COLUMN is_headphones INTEGER CHECK (is_headphones IN (0, 1));",
        )
        .map_err(error)?;
    }
    if !has_column("meeting_recordings", "attendees_json")? {
        tx.execute_batch("ALTER TABLE meeting_recordings ADD COLUMN attendees_json TEXT;")
            .map_err(error)?;
    }
    Ok(())
}

pub(super) fn to_v128(tx: &rusqlite::Transaction) -> Result<(), String> {
    let exists: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('meeting_recording_segments') WHERE name='speaker_label')",
            [],
            |row| row.get(0),
        )
        .map_err(error)?;
    if !exists {
        tx.execute_batch("ALTER TABLE meeting_recording_segments ADD COLUMN speaker_label TEXT;")
            .map_err(error)?;
    }
    Ok(())
}

pub(super) fn to_v129(tx: &rusqlite::Transaction) -> Result<(), String> {
    // The Sender Hygiene Advisor adds a proposal kind. SQLite cannot change a
    // CHECK constraint in place, so the table is rebuilt with its rows and
    // indexes. Nothing references the table, so dropping it cascades nowhere.
    tx.execute_batch(
        "CREATE TABLE inbox_agent_proposals_v129 (
             id TEXT PRIMARY KEY,
             agent_id TEXT NOT NULL,
             account_id TEXT NOT NULL REFERENCES accounts(email) ON DELETE CASCADE,
             thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
             thread_revision TEXT NOT NULL,
             kind TEXT NOT NULL CHECK(kind IN ('archive_with_summary','archive_as_resolved','archive_as_expired','draft_reply','sender_hygiene')),
             state TEXT NOT NULL CHECK(state IN ('pending','accepted','dismissed','superseded')),
             headline TEXT NOT NULL,
             reason TEXT NOT NULL,
             payload_json TEXT NOT NULL,
             evidence_json TEXT NOT NULL,
             created_at INTEGER NOT NULL,
             updated_at INTEGER NOT NULL
         );
         INSERT INTO inbox_agent_proposals_v129(
             id, agent_id, account_id, thread_id, thread_revision, kind, state,
             headline, reason, payload_json, evidence_json, created_at, updated_at)
             SELECT id, agent_id, account_id, thread_id, thread_revision, kind, state,
                    headline, reason, payload_json, evidence_json, created_at, updated_at
             FROM inbox_agent_proposals;
         DROP TABLE inbox_agent_proposals;
         ALTER TABLE inbox_agent_proposals_v129 RENAME TO inbox_agent_proposals;
         CREATE INDEX IF NOT EXISTS inbox_agent_proposals_state ON inbox_agent_proposals(state, agent_id, created_at DESC);
         CREATE INDEX IF NOT EXISTS inbox_agent_proposals_thread ON inbox_agent_proposals(thread_id, state);
         CREATE UNIQUE INDEX IF NOT EXISTS inbox_agent_proposals_unique_active
             ON inbox_agent_proposals(agent_id, thread_id, thread_revision)
             WHERE state IN ('pending', 'dismissed');",
    )
    .map_err(error)?;
    Ok(())
}

pub(super) fn to_v130(tx: &rusqlite::Transaction) -> Result<(), String> {
    // The Stale Reads Digest adds a proposal kind. SQLite cannot change a
    // CHECK constraint in place, so the table is rebuilt with its rows and
    // indexes. Nothing references the table, so dropping it cascades nowhere.
    tx.execute_batch(
        "CREATE TABLE inbox_agent_proposals_v130 (
             id TEXT PRIMARY KEY,
             agent_id TEXT NOT NULL,
             account_id TEXT NOT NULL REFERENCES accounts(email) ON DELETE CASCADE,
             thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
             thread_revision TEXT NOT NULL,
             kind TEXT NOT NULL CHECK(kind IN ('archive_with_summary','archive_as_resolved','archive_as_expired','draft_reply','sender_hygiene','digest_item')),
             state TEXT NOT NULL CHECK(state IN ('pending','accepted','dismissed','superseded')),
             headline TEXT NOT NULL,
             reason TEXT NOT NULL,
             payload_json TEXT NOT NULL,
             evidence_json TEXT NOT NULL,
             created_at INTEGER NOT NULL,
             updated_at INTEGER NOT NULL
         );
         INSERT INTO inbox_agent_proposals_v130(
             id, agent_id, account_id, thread_id, thread_revision, kind, state,
             headline, reason, payload_json, evidence_json, created_at, updated_at)
             SELECT id, agent_id, account_id, thread_id, thread_revision, kind, state,
                    headline, reason, payload_json, evidence_json, created_at, updated_at
             FROM inbox_agent_proposals;
         DROP TABLE inbox_agent_proposals;
         ALTER TABLE inbox_agent_proposals_v130 RENAME TO inbox_agent_proposals;
         CREATE INDEX IF NOT EXISTS inbox_agent_proposals_state ON inbox_agent_proposals(state, agent_id, created_at DESC);
         CREATE INDEX IF NOT EXISTS inbox_agent_proposals_thread ON inbox_agent_proposals(thread_id, state);
         CREATE UNIQUE INDEX IF NOT EXISTS inbox_agent_proposals_unique_active
             ON inbox_agent_proposals(agent_id, thread_id, thread_revision)
             WHERE state IN ('pending', 'dismissed');",
    )
    .map_err(error)?;
    Ok(())
}

pub(super) fn to_v131(tx: &rusqlite::Transaction) -> Result<(), String> {
    // Unanswered suggestions expire. SQLite cannot change a CHECK constraint in
    // place, so the table is rebuilt with its rows and indexes, and the unique
    // index also covers expired rows so they block re-proposal like dismissals.
    // Nothing references the table, so dropping it cascades nowhere.
    tx.execute_batch(
        "CREATE TABLE inbox_agent_proposals_v131 (
             id TEXT PRIMARY KEY,
             agent_id TEXT NOT NULL,
             account_id TEXT NOT NULL REFERENCES accounts(email) ON DELETE CASCADE,
             thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
             thread_revision TEXT NOT NULL,
             kind TEXT NOT NULL CHECK(kind IN ('archive_with_summary','archive_as_resolved','archive_as_expired','draft_reply','sender_hygiene','digest_item')),
             state TEXT NOT NULL CHECK(state IN ('pending','accepted','dismissed','superseded','expired')),
             headline TEXT NOT NULL,
             reason TEXT NOT NULL,
             payload_json TEXT NOT NULL,
             evidence_json TEXT NOT NULL,
             created_at INTEGER NOT NULL,
             updated_at INTEGER NOT NULL
         );
         INSERT INTO inbox_agent_proposals_v131(
             id, agent_id, account_id, thread_id, thread_revision, kind, state,
             headline, reason, payload_json, evidence_json, created_at, updated_at)
             SELECT id, agent_id, account_id, thread_id, thread_revision, kind, state,
                    headline, reason, payload_json, evidence_json, created_at, updated_at
             FROM inbox_agent_proposals;
         DROP TABLE inbox_agent_proposals;
         ALTER TABLE inbox_agent_proposals_v131 RENAME TO inbox_agent_proposals;
         CREATE INDEX IF NOT EXISTS inbox_agent_proposals_state ON inbox_agent_proposals(state, agent_id, created_at DESC);
         CREATE INDEX IF NOT EXISTS inbox_agent_proposals_thread ON inbox_agent_proposals(thread_id, state);
         CREATE UNIQUE INDEX IF NOT EXISTS inbox_agent_proposals_unique_active
             ON inbox_agent_proposals(agent_id, thread_id, thread_revision)
             WHERE state IN ('pending', 'dismissed', 'expired');",
    )
    .map_err(error)?;
    Ok(())
}

pub(super) fn to_v132(tx: &rusqlite::Transaction) -> Result<(), String> {
    // An assistant's last run now comes from its finished rows in
    // inbox_agent_runs, which know their account. The per-assistant summary
    // columns were overwritten by every run and are dropped.
    for column in [
        "last_run_at",
        "last_run_status",
        "last_run_error",
        "last_run_scanned",
        "last_run_proposed",
    ] {
        let exists: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('inbox_agent_configs') WHERE name=?1)",
                [column],
                |row| row.get(0),
            )
            .map_err(error)?;
        if exists {
            tx.execute_batch(&format!(
                "ALTER TABLE inbox_agent_configs DROP COLUMN {column};"
            ))
            .map_err(error)?;
        }
    }
    tx.execute_batch(
        "CREATE INDEX IF NOT EXISTS inbox_agent_runs_finished
             ON inbox_agent_runs(agent_id, state, finished_at);",
    )
    .map_err(error)?;
    Ok(())
}

pub(super) fn to_v133(tx: &rusqlite::Transaction) -> Result<(), String> {
    // What each finished assistant run asked of the AI provider, per model, so
    // the card can show a run's cost and the settings can project a month.
    // `usage_recorded` tells "measured, made no AI calls" from "ran before
    // this was tracked".
    let exists: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('inbox_agent_runs') WHERE name='usage_recorded')",
            [],
            |row| row.get(0),
        )
        .map_err(error)?;
    if !exists {
        tx.execute_batch(
            "ALTER TABLE inbox_agent_runs ADD COLUMN usage_recorded INTEGER NOT NULL DEFAULT 0;",
        )
        .map_err(error)?;
    }
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS inbox_agent_run_usage (
             run_id TEXT NOT NULL REFERENCES inbox_agent_runs(id) ON DELETE CASCADE,
             provider TEXT NOT NULL,
             model TEXT NOT NULL,
             requests INTEGER NOT NULL,
             input_tokens INTEGER NOT NULL,
             output_tokens INTEGER NOT NULL,
             reported_cost_requests INTEGER NOT NULL,
             reported_cost_usd REAL NOT NULL,
             PRIMARY KEY(run_id, provider, model)
         );",
    )
    .map_err(error)?;
    Ok(())
}

pub(super) fn to_v134(tx: &rusqlite::Transaction) -> Result<(), String> {
    // Times a sent reply offered, held in ThreeStrands only so the meeting
    // card can mark them for other conversations. Never written to a calendar.
    // `thread_id` is the draft's conversation; a new message has none and
    // keeps the sent message's provider id instead. `replica_dirty` marks a
    // change made while sync was off, published when it resumes.
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS offered_time_holds (
             id TEXT PRIMARY KEY,
             account_id TEXT NOT NULL,
             thread_id TEXT,
             sent_message_id TEXT,
             recipients_json TEXT NOT NULL,
             start_at TEXT NOT NULL,
             end_at TEXT NOT NULL,
             offered_at TEXT NOT NULL,
             expires_at TEXT NOT NULL,
             released_at TEXT,
             release_reason TEXT,
             conflict_json TEXT,
             replica_dirty INTEGER NOT NULL DEFAULT 0
         );
         CREATE INDEX IF NOT EXISTS offered_time_holds_by_thread
             ON offered_time_holds(account_id, thread_id);",
    )
    .map_err(error)?;
    Ok(())
}

pub(super) fn to_v135(tx: &rusqlite::Transaction) -> Result<(), String> {
    // Device-local Google OAuth client catalog (non-secret metadata only; the
    // client_secret lives strictly in the OS keychain) and per-account client
    // bindings. `calendar_accounts.provider` prepares for future CalDAV support.
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS google_oauth_clients (
             client_id TEXT PRIMARY KEY,
             display_name TEXT NOT NULL,
             project_id TEXT,
             created_at TEXT NOT NULL
         );",
    )
    .map_err(error)?;
    let has_column = |table: &str, column: &str| -> Result<bool, String> {
        tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info(?1) WHERE name=?2)",
            rusqlite::params![table, column],
            |row| row.get(0),
        )
        .map_err(error)
    };
    if !has_column("accounts", "oauth_client_id")? {
        tx.execute_batch("ALTER TABLE accounts ADD COLUMN oauth_client_id TEXT;")
            .map_err(error)?;
    }
    if !has_column("calendar_accounts", "provider")? {
        tx.execute_batch(
            "ALTER TABLE calendar_accounts ADD COLUMN provider TEXT NOT NULL DEFAULT 'google';",
        )
        .map_err(error)?;
    }
    if !has_column("calendar_accounts", "oauth_client_id")? {
        tx.execute_batch("ALTER TABLE calendar_accounts ADD COLUMN oauth_client_id TEXT;")
            .map_err(error)?;
    }
    Ok(())
}

pub(super) fn to_v136(tx: &rusqlite::Transaction) -> Result<(), String> {
    // Tier-2 organization channels (employee subscriptions + admin-managed
    // signing/publishing channels) and optional org provenance on
    // device-local Google OAuth clients.
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS org_subscriptions (
             org_id TEXT PRIMARY KEY,
             org_name TEXT NOT NULL,
             verify_key_hex TEXT NOT NULL,
             pending_verify_key_hex TEXT,
             has_read_key INTEGER NOT NULL DEFAULT 0,
             sources_json TEXT NOT NULL,
             poll_interval_secs INTEGER NOT NULL DEFAULT 3600,
             last_revision INTEGER NOT NULL DEFAULT 0,
             last_polled_at TEXT,
             last_applied_at TEXT,
             last_error TEXT,
             created_at TEXT NOT NULL
         );
         CREATE TABLE IF NOT EXISTS managed_org_channels (
             org_id TEXT PRIMARY KEY,
             org_name TEXT NOT NULL,
             verify_key_hex TEXT NOT NULL,
             has_read_key INTEGER NOT NULL DEFAULT 0,
             sources_json TEXT NOT NULL,
             poll_interval_secs INTEGER NOT NULL DEFAULT 3600,
             published_revision INTEGER NOT NULL DEFAULT 0,
             last_published_at TEXT,
             client_ids_json TEXT NOT NULL DEFAULT '[]',
             created_at TEXT NOT NULL
         );",
    )
    .map_err(error)?;
    let has_org_id: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('google_oauth_clients') WHERE name='org_id')",
            [],
            |row| row.get(0),
        )
        .map_err(error)?;
    if !has_org_id {
        tx.execute_batch("ALTER TABLE google_oauth_clients ADD COLUMN org_id TEXT;")
            .map_err(error)?;
    }
    Ok(())
}

pub(super) fn to_v137(tx: &rusqlite::Transaction) -> Result<(), String> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS organizations (
             org_id TEXT PRIMARY KEY,
             org_name TEXT NOT NULL,
             logo_png BLOB
         );
         CREATE TABLE IF NOT EXISTS mail_account_organizations (
             email TEXT PRIMARY KEY REFERENCES accounts(email) ON DELETE CASCADE,
             org_id TEXT NOT NULL REFERENCES organizations(org_id) ON DELETE CASCADE
         );
         CREATE INDEX IF NOT EXISTS mail_account_organizations_by_org ON mail_account_organizations(org_id);
         INSERT OR IGNORE INTO organizations(org_id, org_name)
             SELECT org_id, org_name FROM managed_org_channels;
         INSERT OR IGNORE INTO organizations(org_id, org_name)
             SELECT org_id, org_name FROM org_subscriptions;
         INSERT OR IGNORE INTO organizations(org_id, org_name)
             SELECT org_id, display_name FROM google_oauth_clients
             WHERE org_id IS NOT NULL ORDER BY created_at, client_id;",
    )
    .map_err(error)?;
    let has_logo: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('org_subscriptions') WHERE name='logo_png')",
            [],
            |row| row.get(0),
        )
        .map_err(error)?;
    if !has_logo {
        tx.execute_batch("ALTER TABLE org_subscriptions ADD COLUMN logo_png BLOB;")
            .map_err(error)?;
    }
    Ok(())
}

pub(super) fn to_v138(tx: &rusqlite::Transaction) -> Result<(), String> {
    let has_preview = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('messages') WHERE name='reader_preview')",
            [],
            |row| row.get::<_, bool>(0),
        )
        .map_err(|error| error.to_string())?;
    if !has_preview {
        tx.execute_batch("ALTER TABLE messages ADD COLUMN reader_preview TEXT;")
            .map_err(|error| error.to_string())?;
    }
    Ok(())
}

pub(super) fn to_v139(tx: &rusqlite::Transaction) -> Result<(), String> {
    tx.execute_batch("DROP TABLE IF EXISTS imap_bodies;")
        .map_err(error)
}

/// The CONDSTORE watermark each synced IMAP mailbox was last reconciled to:
/// its `HIGHESTMODSEQ` and the `UIDVALIDITY` that modseq belongs to. NULL
/// until a CONDSTORE-capable server reports one, which keeps the full flag
/// comparison for every mailbox synced before this version.
pub(super) fn to_v140(tx: &rusqlite::Transaction) -> Result<(), String> {
    for column in ["highestmodseq", "modseq_uidvalidity"] {
        let exists = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('imap_mailbox_sync_state') WHERE name = ?1)",
                [column],
                |row| row.get::<_, bool>(0),
            )
            .map_err(error)?;
        if !exists {
            tx.execute_batch(&format!(
                "ALTER TABLE imap_mailbox_sync_state ADD COLUMN {column} INTEGER;"
            ))
            .map_err(error)?;
        }
    }
    Ok(())
}

/// Lets ingestion replace a thread's search row by rowid. `thread_search`
/// keeps `thread_id` UNINDEXED, so `DELETE ... WHERE thread_id = ?` decodes
/// every indexed conversation (bodies included) while the sync holds the
/// writer lock. This maps each indexed thread to its row. Only ingestion and
/// the demo seed insert search rows and both record the mapping; bulk
/// removals still delete by `thread_id`, and cascade from `threads` drops the
/// mapping with its thread.
pub(super) fn to_v141(tx: &rusqlite::Transaction) -> Result<(), String> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS thread_search_rows(
             thread_id TEXT PRIMARY KEY REFERENCES threads(id) ON DELETE CASCADE,
             search_rowid INTEGER NOT NULL
         ) WITHOUT ROWID;
         INSERT OR REPLACE INTO thread_search_rows(thread_id, search_rowid)
             SELECT s.thread_id, max(s.rowid) FROM thread_search s
               JOIN threads t ON t.id = s.thread_id GROUP BY s.thread_id;
         -- Older builds could leave a second row for one thread; keep the newest.
         DELETE FROM thread_search
          WHERE rowid NOT IN (SELECT search_rowid FROM thread_search_rows)
            AND thread_id IN (SELECT thread_id FROM thread_search_rows);",
    )
    .map_err(error)
}

/// Moves `outbox_messages.raw` out of the main outbox table so summary, due,
/// and schedule-existence queries do not walk past MIME blob overflow pages on
/// historical rows, and indexes `(state, deadline)` and scheduled rows.
pub(super) fn to_v142(tx: &rusqlite::Transaction) -> Result<(), String> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS outbox_raw (
             id TEXT PRIMARY KEY REFERENCES outbox_messages(id) ON DELETE CASCADE,
             raw BLOB NOT NULL
         );",
    )
    .map_err(error)?;
    let has_raw_column = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('outbox_messages') WHERE name = 'raw')",
            [],
            |row| row.get::<_, bool>(0),
        )
        .map_err(error)?;
    if has_raw_column {
        tx.execute_batch(
            "INSERT OR REPLACE INTO outbox_raw(id, raw)
                 SELECT id, raw FROM outbox_messages;
             ALTER TABLE outbox_messages DROP COLUMN raw;",
        )
        .map_err(error)?;
    }
    tx.execute_batch(
        "CREATE INDEX IF NOT EXISTS outbox_due
             ON outbox_messages(state, deadline);
         CREATE INDEX IF NOT EXISTS outbox_scheduled
             ON outbox_messages(id) WHERE schedule_json IS NOT NULL;",
    )
    .map_err(error)
}

/// Adds an indexed normalized `sender_email` column on `messages` so sender
/// familiarity and sender history queries seek directly instead of scanning
/// every message with `instr(lower(sender), ...)`.
pub(super) fn to_v143(tx: &rusqlite::Transaction) -> Result<(), String> {
    let has_column = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('messages') WHERE name = 'sender_email')",
            [],
            |row| row.get::<_, bool>(0),
        )
        .map_err(error)?;
    if !has_column {
        tx.execute_batch("ALTER TABLE messages ADD COLUMN sender_email TEXT NOT NULL DEFAULT '';")
            .map_err(error)?;
    }
    let rows = {
        let mut select = tx
            .prepare("SELECT id, sender FROM messages WHERE sender_email = '' AND sender <> ''")
            .map_err(error)?;
        let collected = select
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .map_err(error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(error)?;
        collected
    };
    {
        let mut update = tx
            .prepare("UPDATE messages SET sender_email = ?1 WHERE id = ?2")
            .map_err(error)?;
        for (id, sender) in rows {
            let (email, _) = crate::db::normalize_sender(&sender);
            if !email.is_empty() {
                update
                    .execute(rusqlite::params![email, id])
                    .map_err(error)?;
            }
        }
    }
    tx.execute_batch(
        "CREATE INDEX IF NOT EXISTS messages_sender_email
             ON messages(sender_email, sent_at, id);",
    )
    .map_err(error)
}

pub(super) fn to_v144(tx: &rusqlite::Transaction) -> Result<(), String> {
    ensure_note_search_schema(tx)?;
    crate::db::notes::rebuild_search_index(tx).map_err(error)
}

pub(super) fn to_v145(tx: &rusqlite::Transaction) -> Result<(), String> {
    // Replicated-sync protocol version 5: epoch keys are wrapped with a
    // hybrid X25519 + ML-KEM-768 sealed box, and every enrollment object
    // carries a mandatory ML-KEM public key. A protocol 4 group has none,
    // so a device in one leaves it, as version 121 left protocol 3 groups:
    // local data, connectors, and the beta toggle stay, the user is told
    // once, and the sync loop forgets the old keys (including the new
    // ML-KEM device seed) via `sync_pending_keychain_cleanup`. The
    // statements match `Database::leave_sync_space` as of this version,
    // plus clearing the new ML-KEM columns.
    for (table, column, definition) in [
        ("sync_devices", "mlkem_public", "BLOB"),
        ("sync_spaces", "recovery_mlkem_public", "BLOB"),
        (
            "replicated_sync_enrollment_requests",
            "mlkem_public",
            "BLOB",
        ),
        (
            "replicated_sync_invitation_redemptions",
            "mlkem_public",
            "BLOB",
        ),
    ] {
        let exists: bool = tx
            .query_row(
                &format!("SELECT EXISTS(SELECT 1 FROM pragma_table_info('{table}') WHERE name='{column}')"),
                [],
                |row| row.get(0),
            )
            .map_err(error)?;
        if !exists {
            tx.execute_batch(&format!(
                "ALTER TABLE {table} ADD COLUMN {column} {definition};"
            ))
            .map_err(error)?;
        }
    }
    let was_enrolled: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sync_epoch_history)",
            [],
            |row| row.get(0),
        )
        .map_err(error)?;
    if !was_enrolled {
        // A request to join a protocol 4 group can never complete now.
        tx.execute("DELETE FROM replicated_sync_enrollment_requests", [])
            .map_err(error)?;
        return Ok(());
    }
    let highest_epoch: i64 = tx
        .query_row(
            "SELECT MAX(COALESCE((SELECT MAX(key_epoch) FROM sync_epoch_history), 0),
                        COALESCE((SELECT MAX(active_epoch) FROM sync_spaces), 0))",
            [],
            |row| row.get(0),
        )
        .map_err(error)?;
    tx.execute(
        "INSERT OR REPLACE INTO sync_pending_keychain_cleanup(id, highest_epoch) VALUES (1, ?1)",
        [highest_epoch],
    )
    .map_err(error)?;
    tx.execute(
        "INSERT OR IGNORE INTO sync_notices(kind, created_at) VALUES ('protocol_reset', ?1)",
        [Utc::now().to_rfc3339()],
    )
    .map_err(error)?;
    tx.execute_batch(
        "DELETE FROM scheduled_send_summaries;
         DELETE FROM sync_deliveries;
         DELETE FROM sync_values;
         DELETE FROM sync_context;
         DELETE FROM sync_objects;
         DELETE FROM sync_epoch_history;
         DELETE FROM replicated_sync_enrollment_requests;
         DELETE FROM replicated_sync_invitation_redemptions;
         DELETE FROM replicated_sync_invitations;
         DELETE FROM sync_control_objects_seen;
         DELETE FROM sync_device_labels;
         DELETE FROM sync_devices;
         DELETE FROM sync_remote_states;
         DELETE FROM sync_local_state;
         DELETE FROM sync_retired_objects;
         DELETE FROM sync_head_publications;
         DELETE FROM note_attachment_objects;
         DELETE FROM note_attachments WHERE id NOT IN (SELECT id FROM note_attachment_data);
         UPDATE note_attachments SET sealed_by=NULL, index_cid=NULL,
             fetch_attempts=0, fetch_after=NULL, fetch_error=NULL;
         UPDATE sync_spaces SET active_epoch=0, lamport=0, recovery_public_key=NULL,
             recovery_x25519_public=NULL, recovery_mlkem_public=NULL, last_error=NULL;",
    )
    .map_err(error)?;
    Ok(())
}

/// Caches AI commitment-verification verdicts per sent message so each
/// candidate is classified at most once per prompt version.
pub(super) fn to_v146(tx: &rusqlite::Transaction) -> Result<(), String> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS promise_verifications (
             message_id TEXT PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
             is_commitment INTEGER NOT NULL CHECK (is_commitment IN (0, 1)),
             prompt_version INTEGER NOT NULL,
             model TEXT NOT NULL,
             verified_at TEXT NOT NULL
         );",
    )
    .map_err(error)
}

/// MCP server device-local storage (docs/mcp-server-design.md): settings,
/// connected clients, and activity. Never synced or exported; the activity
/// table holds identifiers and counts only.
pub(super) fn to_v147(tx: &rusqlite::Transaction) -> Result<(), String> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS mcp_settings (
             key TEXT PRIMARY KEY,
             value TEXT NOT NULL
         );
         CREATE TABLE IF NOT EXISTS mcp_clients (
             name TEXT PRIMARY KEY,
             decision TEXT CHECK(decision IN ('allowed', 'denied')),
             first_seen_at TEXT NOT NULL,
             last_seen_at TEXT NOT NULL
         );
         CREATE INDEX IF NOT EXISTS mcp_clients_by_last_seen ON mcp_clients(last_seen_at);
         CREATE TABLE IF NOT EXISTS mcp_activity (
             id INTEGER PRIMARY KEY,
             at TEXT NOT NULL,
             session_id TEXT NOT NULL,
             client_name TEXT NOT NULL,
             tool_name TEXT NOT NULL,
             account_id TEXT,
             thread_id TEXT,
             draft_id TEXT,
             task_id TEXT,
             outcome TEXT NOT NULL CHECK(outcome IN ('ok','refused','error','approved','declined','timed_out')),
             result_count INTEGER
         );
         CREATE INDEX IF NOT EXISTS mcp_activity_by_time ON mcp_activity(at, id);",
    )
    .map_err(error)
}

/// Public copies can outlive a local note. Keep their storage records
/// device-local and independently manageable even after the note is deleted.
pub(super) fn to_v148(tx: &rusqlite::Transaction) -> Result<(), String> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS note_publishing_destination (
             id INTEGER PRIMARY KEY CHECK(id=1),
             config_json TEXT NOT NULL,
             credential_id TEXT NOT NULL
         );
         CREATE TABLE IF NOT EXISTS note_publications (
             note_id TEXT PRIMARY KEY,
             page_id TEXT NOT NULL UNIQUE,
             url TEXT NOT NULL,
             title TEXT NOT NULL,
             published_at TEXT
         );",
    )
    .map_err(error)
}

/// The pinned roots managed for each publication. Existing S3 rows have no pins.
pub(super) fn to_v149(tx: &rusqlite::Transaction) -> Result<(), String> {
    let exists: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('note_publications') WHERE name='filebase_pins')",
        [], |row| row.get(0),
    ).map_err(error)?;
    if exists {
        return Ok(());
    }
    tx.execute_batch(
        "ALTER TABLE note_publications ADD COLUMN filebase_pins TEXT NOT NULL DEFAULT '[]'",
    )
    .map_err(error)
}

/// A note task's origin (`"ai"` for a task written from an AI-suggested
/// meeting follow-through item, NULL for the user's own), derived from the
/// note body like the rest of the row. Existing rows are filled by the
/// reindex, which also reads legacy tasks nested under a follow-through
/// line as AI-suggested.
pub(super) fn to_v150(tx: &rusqlite::Transaction) -> Result<(), String> {
    ensure_note_task_origin_column(tx)?;
    reindex_notes(tx)
}

pub(super) fn to_v151(tx: &rusqlite::Transaction) -> Result<(), String> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS sender_message_confirmations (
             id TEXT PRIMARY KEY,
             message_id TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
             sender_email TEXT NOT NULL,
             reply_to TEXT,
             link_origins TEXT NOT NULL,
             confirmed_at TEXT NOT NULL
         );
         CREATE INDEX IF NOT EXISTS sender_message_confirmations_by_message ON sender_message_confirmations(message_id);",
    )
    .map_err(error)
}

/// Device-local share links for mail attachments (docs/attachment-share-links-design.md):
/// one uploaded copy per row, its subject file named only in the object's
/// signed download headers. The row records the latest expiry of any link
/// issued for the copy; cleanup deletes the object once that passes and
/// rows are purged 30 days after deletion. `note_attachment` sources are
/// reserved for later; only mail attachments share today. The privacy
/// table holds the last privacy-check result for one destination +
/// credential pair so sharing does not recheck on every link. Neither
/// table replicates or transfers with settings.
pub(super) fn to_v152(tx: &rusqlite::Transaction) -> Result<(), String> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS shared_attachment_links (
             id TEXT PRIMARY KEY,
             object_key TEXT NOT NULL,
             filename TEXT NOT NULL,
             size INTEGER NOT NULL,
             source_kind TEXT NOT NULL CHECK(source_kind IN ('mail_attachment', 'note_attachment')),
             source_message_id TEXT,
             source_attachment_id TEXT,
             source_note_attachment_id TEXT,
             created_at TEXT NOT NULL,
             expires_at TEXT NOT NULL,
             deleted_at TEXT,
             CHECK(
                 (source_kind = 'mail_attachment'
                  AND source_message_id IS NOT NULL
                  AND source_attachment_id IS NOT NULL)
                 OR (source_kind = 'note_attachment'
                  AND source_note_attachment_id IS NOT NULL)
             )
         );
         CREATE INDEX IF NOT EXISTS shared_attachment_links_by_source
             ON shared_attachment_links(source_kind, source_message_id, source_attachment_id)
             WHERE deleted_at IS NULL;
         CREATE INDEX IF NOT EXISTS shared_attachment_links_by_expiry
             ON shared_attachment_links(expires_at) WHERE deleted_at IS NULL;
         CREATE INDEX IF NOT EXISTS shared_attachment_links_by_deleted
             ON shared_attachment_links(deleted_at) WHERE deleted_at IS NOT NULL;
         CREATE TABLE IF NOT EXISTS attachment_sharing_privacy (
             id INTEGER PRIMARY KEY CHECK(id = 1),
             destination_json TEXT NOT NULL,
             credential_id TEXT NOT NULL,
             credential_fingerprint TEXT NOT NULL,
             state TEXT NOT NULL CHECK(state IN ('ready', 'failed')),
             message TEXT,
             checked_at TEXT NOT NULL
         );",
    )
    .map_err(error)
}

/// Filebase with IPNS publishing removed. A Filebase destination and all
/// of its publications go; with an S3 (or no) destination, only
/// publications carrying pins go. The pins column is dropped either way.
/// S3 destinations and their publications are untouched.
pub(super) fn to_v153(tx: &rusqlite::Transaction) -> Result<(), String> {
    use rusqlite::OptionalExtension;

    fn table_exists(tx: &rusqlite::Transaction, name: &str) -> Result<bool, String> {
        tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
            [name],
            |row| row.get(0),
        )
        .map_err(error)
    }

    let mut filebase_destination = false;
    if table_exists(tx, "note_publishing_destination")? {
        let config: Option<String> = tx
            .query_row(
                "SELECT config_json FROM note_publishing_destination WHERE id=1",
                [],
                |row| row.get(0),
            )
            .optional()
            .map_err(error)?;
        filebase_destination = config.as_deref().is_some_and(|config| {
            serde_json::from_str::<serde_json::Value>(config)
                .ok()
                .and_then(|value| {
                    value
                        .get("provider")
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_owned)
                })
                .as_deref()
                == Some("filebase")
        });
        if filebase_destination {
            tx.execute("DELETE FROM note_publishing_destination WHERE id=1", [])
                .map_err(error)?;
        }
    }
    if table_exists(tx, "note_publications")? {
        let pins_column: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('note_publications') WHERE name='filebase_pins')",
                [],
                |row| row.get(0),
            )
            .map_err(error)?;
        if pins_column {
            if filebase_destination {
                tx.execute_batch("DELETE FROM note_publications")
                    .map_err(error)?;
            } else {
                tx.execute_batch(
                    "DELETE FROM note_publications
                     WHERE filebase_pins IS NOT NULL
                       AND REPLACE(TRIM(filebase_pins), ' ', '') NOT IN ('', '[]')",
                )
                .map_err(error)?;
            }
            tx.execute_batch("ALTER TABLE note_publications DROP COLUMN filebase_pins")
                .map_err(error)?;
        } else if filebase_destination {
            tx.execute_batch("DELETE FROM note_publications")
                .map_err(error)?;
        }
    }
    Ok(())
}

/// The ipfs_rpc sync connector removed. Its transport rows and every
/// per-transport ledger row naming them go; other kinds are untouched.
/// Keychain secrets for removed connectors cannot be reached from a
/// migration and are left in place.
pub(super) fn to_v154(tx: &rusqlite::Transaction) -> Result<(), String> {
    fn table_exists(tx: &rusqlite::Transaction, name: &str) -> Result<bool, String> {
        tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
            [name],
            |row| row.get(0),
        )
        .map_err(error)
    }

    if !table_exists(tx, "sync_transports")? {
        return Ok(());
    }
    for table in [
        "sync_deliveries",
        "sync_head_publications",
        "sync_retired_objects",
    ] {
        if table_exists(tx, table)? {
            tx.execute(
                &format!(
                    "DELETE FROM {table} WHERE transport_instance_id IN \
                     (SELECT instance_id FROM sync_transports WHERE kind='ipfs_rpc')"
                ),
                [],
            )
            .map_err(error)?;
        }
    }
    tx.execute("DELETE FROM sync_transports WHERE kind='ipfs_rpc'", [])
        .map_err(error)?;
    Ok(())
}

/// Records whether share links can leave the download name out (the
/// provider serves the stored `Content-Disposition`). Existing ready
/// results have no value, so the privacy check runs once more.
pub(super) fn to_v155(tx: &rusqlite::Transaction) -> Result<(), String> {
    let exists: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('attachment_sharing_privacy') \
             WHERE name='link_download_name')",
            [],
            |row| row.get(0),
        )
        .map_err(error)?;
    if !exists {
        tx.execute_batch(
            "ALTER TABLE attachment_sharing_privacy ADD COLUMN link_download_name TEXT \
                 CHECK(link_download_name IN ('stored', 'in_link'));",
        )
        .map_err(error)?;
    }
    Ok(())
}

/// A contact group's color and icon: palette and icon ids from
/// `src/contactGroupStyles.json`, NULL for the default look (the accent
/// tint and the people icon). Existing groups start unstyled.
pub(super) fn to_v156(tx: &rusqlite::Transaction) -> Result<(), String> {
    for column in ["color", "icon"] {
        let exists: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('contact_groups') \
                 WHERE name=?1)",
                [column],
                |row| row.get(0),
            )
            .map_err(error)?;
        if !exists {
            tx.execute(
                &format!("ALTER TABLE contact_groups ADD COLUMN {column} TEXT"),
                [],
            )
            .map_err(error)?;
        }
    }
    Ok(())
}

/// When an interrupted recording ended unexpectedly: set for recordings
/// that ended by a crash or forced quit (state `interrupted`, and later
/// states a launched transcription moved it through), NULL for a normal
/// stop. It is what makes a recording continuable.
pub(super) fn to_v157(tx: &rusqlite::Transaction) -> Result<(), String> {
    let exists: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('meeting_recordings') \
             WHERE name='interrupted_at')",
            [],
            |row| row.get(0),
        )
        .map_err(error)?;
    if !exists {
        tx.execute_batch(
            "ALTER TABLE meeting_recordings ADD COLUMN interrupted_at TEXT;
             UPDATE meeting_recordings
             SET interrupted_at = COALESCE(ended_at, started_at)
             WHERE state = 'interrupted';",
        )
        .map_err(error)?;
    }
    Ok(())
}

/// Frontend UI preferences and local UI state moved out of WebView
/// `localStorage` into SQLite so every profile directory is self-contained.
pub(super) fn to_v158(tx: &rusqlite::Transaction) -> Result<(), String> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS client_storage (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );",
    )
    .map_err(error)
}
