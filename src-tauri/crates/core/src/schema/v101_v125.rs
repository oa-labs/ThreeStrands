//! Schema migrations v101 through v125, in ascending version order.
//! Bodies are unchanged; the registry in the parent module applies them.

use chrono::Utc;

use super::ensure_note_exclude_from_ai_column;
use super::ensure_note_search_schema;
use super::ensure_note_starred_column;
use super::error;
use super::reindex_notes;
use super::v075_v100::to_v75;

pub(super) fn to_v101(tx: &rusqlite::Transaction) -> Result<(), String> {
    // Files attached to notes. A file's description is a replicated entity;
    // its bytes stay here (`note_attachment_data`) and travel to other
    // devices as sealed objects of their own. `sealed_by` and `index_cid`
    // stay NULL until this device or another has sealed the bytes;
    // `note_attachment_objects` lists the objects this device sealed, so it
    // can remove them from its connectors once the attachment is deleted.
    // The `fetch_*` columns pace downloading another device's file.
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS note_attachments (
            id TEXT PRIMARY KEY,
            note_id TEXT NOT NULL,
            name TEXT NOT NULL,
            mime_type TEXT NOT NULL,
            size INTEGER NOT NULL,
            sha256 TEXT NOT NULL,
            created_at TEXT NOT NULL,
            sealed_by TEXT,
            index_cid TEXT,
            fetch_attempts INTEGER NOT NULL DEFAULT 0,
            fetch_after TEXT,
            fetch_error TEXT
        );
        CREATE INDEX IF NOT EXISTS note_attachments_by_note ON note_attachments(note_id);
        CREATE TABLE IF NOT EXISTS note_attachment_data (
            id TEXT PRIMARY KEY,
            bytes BLOB NOT NULL
        );
        CREATE TABLE IF NOT EXISTS note_attachment_objects (
            attachment_id TEXT NOT NULL,
            cid TEXT NOT NULL,
            PRIMARY KEY(attachment_id, cid)
        );",
    )
    .map_err(error)?;
    Ok(())
}

pub(super) fn to_v102(tx: &rusqlite::Transaction) -> Result<(), String> {
    // A star on a note's file in Files. Device-local like mail file stars;
    // a synced update of the attachment leaves it alone.
    // Checked first: upgrade tests rerun the steps above an older stamped
    // version on a database that already has every table.
    let present: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('note_attachments') WHERE name='starred')",
            [],
            |row| row.get(0),
        )
        .map_err(error)?;
    if !present {
        tx.execute_batch(
            "ALTER TABLE note_attachments ADD COLUMN starred INTEGER NOT NULL DEFAULT 0;",
        )
        .map_err(error)?;
    }
    Ok(())
}

pub(super) fn to_v103(tx: &rusqlite::Transaction) -> Result<(), String> {
    let has_authored: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('notes') WHERE name='authored_title')",
            [],
            |row| row.get(0),
        )
        .map_err(error)?;
    if !has_authored {
        tx.execute_batch(
            "ALTER TABLE notes ADD COLUMN authored_title TEXT NOT NULL DEFAULT '';
             UPDATE notes SET authored_title=title;",
        )
        .map_err(error)?;
    }
    ensure_note_starred_column(tx)?;
    ensure_note_search_schema(tx)?;
    crate::db::reconcile_titles(tx).map_err(error)
}

pub(super) fn to_v104(tx: &rusqlite::Transaction) -> Result<(), String> {
    tx.execute_batch("CREATE TABLE IF NOT EXISTS note_tasks (
        note_id TEXT NOT NULL, marker_id TEXT NOT NULL, title TEXT NOT NULL,
        checked INTEGER NOT NULL, completed_at TEXT, PRIMARY KEY(note_id,marker_id));
        CREATE TABLE IF NOT EXISTS note_entity_links (
        note_id TEXT NOT NULL, position INTEGER NOT NULL, href TEXT NOT NULL,
        context TEXT NOT NULL, start INTEGER NOT NULL, PRIMARY KEY(note_id,position));
        CREATE INDEX IF NOT EXISTS note_entity_link_targets ON note_entity_links(href);
        CREATE TABLE IF NOT EXISTS note_index_warnings(note_id TEXT PRIMARY KEY,warning TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS note_event_cache(account TEXT NOT NULL,calendar TEXT NOT NULL,id TEXT NOT NULL, start TEXT NOT NULL,end TEXT NOT NULL,body TEXT NOT NULL, PRIMARY KEY(account,calendar,id));").map_err(error)?;
    // Pre-existing Markdown is indexed by v105, which every database
    // reaching this step also runs, once the index has its target column.
    Ok(())
}

/// Note links are matched by the target they name rather than their exact
/// text, so a contact reference with and without a contact id is one target.
/// v106 indexes every note again, which also indexes contact references a
/// device received before it understood them.
pub(super) fn to_v105(tx: &rusqlite::Transaction) -> Result<(), String> {
    let has_target: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('note_entity_links') WHERE name='target')",
            [],
            |r| r.get(0),
        )
        .map_err(error)?;
    if !has_target {
        tx.execute_batch(
            "ALTER TABLE note_entity_links ADD COLUMN target TEXT NOT NULL DEFAULT '';
             DROP INDEX IF EXISTS note_entity_link_targets;
             CREATE INDEX note_entity_link_targets ON note_entity_links(target);",
        )
        .map_err(error)?;
    }
    // Every database reaching this step also runs v106, which indexes every
    // note once the index has its series column.
    Ok(())
}

/// An event link also records the recurring series its occurrence belongs
/// to, so a series lists the notes about every one of its occurrences.
pub(super) fn to_v106(tx: &rusqlite::Transaction) -> Result<(), String> {
    let has_series: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('note_entity_links') WHERE name='series')",
            [],
            |r| r.get(0),
        )
        .map_err(error)?;
    if !has_series {
        tx.execute_batch(
            "ALTER TABLE note_entity_links ADD COLUMN series TEXT;
             CREATE INDEX note_entity_link_series ON note_entity_links(series);",
        )
        .map_err(error)?;
    }
    reindex_notes(tx)
}

/// A `[[link]]`'s backlink context is the line as text rather than its
/// Markdown, so rows written before then are rebuilt.
pub(super) fn to_v107(tx: &rusqlite::Transaction) -> Result<(), String> {
    ensure_note_starred_column(tx)?;
    let ids = {
        let mut q = tx.prepare("SELECT id FROM notes").map_err(error)?;
        let rows = q
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(error)?;
        rows
    };
    for id in ids {
        let note = crate::db::notes::get(tx, &id).map_err(error)?.unwrap();
        crate::db::notes::index_links(tx, &note).map_err(error)?;
    }
    Ok(())
}

/// Retain generation provenance with each cached AI result.
pub(super) fn to_v108(tx: &rusqlite::Transaction) -> Result<(), String> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS ai_result_provenance (
        thread_id TEXT PRIMARY KEY REFERENCES threads(id) ON DELETE CASCADE,
        summary_json TEXT, analysis_json TEXT
    );",
    )
    .map_err(|error| error.to_string())
}

/// Local receipts for guarded writes, so retrying an operation whose
/// response was lost returns its first result instead of writing twice, and
/// the one draft each follow-up handoff opened. Both belong to this device:
/// neither syncs nor goes into a settings export.
pub(super) fn to_v109(tx: &rusqlite::Transaction) -> Result<(), String> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS operation_receipts (
             operation_id TEXT PRIMARY KEY,
             kind TEXT NOT NULL,
             scope TEXT NOT NULL,
             note_id TEXT,
             result TEXT NOT NULL,
             created_at TEXT NOT NULL,
             undone_at TEXT
         );
         CREATE INDEX IF NOT EXISTS operation_receipts_by_time ON operation_receipts(created_at);
         CREATE TABLE IF NOT EXISTS draft_handoffs (
             handoff_id TEXT PRIMARY KEY,
             draft_id TEXT NOT NULL,
             account TEXT NOT NULL,
             created_at TEXT NOT NULL
         );
         CREATE INDEX IF NOT EXISTS draft_handoffs_by_time ON draft_handoffs(created_at);",
    )
    .map_err(error)
}

/// Local receipts for plan saves, so a save whose response was lost can be
/// retried with the same operation id and return what it did, and Undo can
/// restore exactly the body that save replaced. Device-local: never synced
/// or exported.
pub(super) fn to_v110(tx: &rusqlite::Transaction) -> Result<(), String> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS plan_save_receipts (
             operation_id TEXT PRIMARY KEY,
             date TEXT NOT NULL,
             saved_revision TEXT NOT NULL,
             result_json TEXT NOT NULL,
             created_at TEXT NOT NULL,
             undone_at TEXT
         );
         CREATE INDEX IF NOT EXISTS plan_save_receipts_created ON plan_save_receipts(created_at);",
    )
    .map_err(error)
}

pub(super) fn to_v111(tx: &rusqlite::Transaction) -> Result<(), String> {
    ensure_note_starred_column(tx)?;
    tx.execute_batch("CREATE INDEX IF NOT EXISTS notes_starred ON notes(starred, trashed);")
        .map_err(error)
}

pub(super) fn to_v112(tx: &rusqlite::Transaction) -> Result<(), String> {
    let exists: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('contacts') WHERE name='time_zone')",
            [],
            |row| row.get(0),
        )
        .map_err(error)?;
    if !exists {
        tx.execute_batch("ALTER TABLE contacts ADD COLUMN time_zone TEXT;")
            .map_err(error)?;
    }
    Ok(())
}

pub(super) fn to_v113(tx: &rusqlite::Transaction) -> Result<(), String> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS imap_gmail_threads (
            account_id TEXT NOT NULL REFERENCES accounts(email) ON DELETE CASCADE,
            gmail_thread_id TEXT NOT NULL,
            thread_id TEXT NOT NULL,
            PRIMARY KEY (account_id, gmail_thread_id),
            UNIQUE (account_id, thread_id)
        );",
    )
    .map_err(error)
}

pub(super) fn to_v114(tx: &rusqlite::Transaction) -> Result<(), String> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS imap_label_bindings (
            account_id TEXT NOT NULL REFERENCES accounts(email) ON DELETE CASCADE,
            label_id TEXT NOT NULL,
            mailbox TEXT,
            uidvalidity INTEGER,
            PRIMARY KEY(account_id, label_id),
            UNIQUE(account_id, mailbox)
        );
        CREATE TABLE IF NOT EXISTS imap_label_edits (
            account_id TEXT PRIMARY KEY REFERENCES accounts(email) ON DELETE CASCADE,
            pending_json TEXT NOT NULL
        );",
    )
    .map_err(error)
}

/// A saved contact can remember which timezone their proposed meeting times
/// are in. Null means "same as mine", which is every existing contact.
pub(super) fn to_v115(tx: &rusqlite::Transaction) -> Result<(), String> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS imap_gmail_message_threads (
            account_id TEXT NOT NULL REFERENCES accounts(email) ON DELETE CASCADE,
            message_id TEXT NOT NULL,
            gmail_thread_id TEXT,
            conflicted INTEGER NOT NULL DEFAULT 0,
            probe_at INTEGER NOT NULL DEFAULT 0,
            repair_at INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY(account_id, message_id)
        );",
    )
    .map_err(error)
}

pub(super) fn to_v116(tx: &rusqlite::Transaction) -> Result<(), String> {
    let converted_column: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('accounts') WHERE name='gmail_imap_converted')",
        [],
        |row| row.get(0),
    ).map_err(error)?;
    if !converted_column {
        tx.execute_batch(
            "ALTER TABLE accounts ADD COLUMN gmail_imap_converted INTEGER NOT NULL DEFAULT 0;",
        )
        .map_err(error)?;
    }
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS split_inbox_label_bindings (
            split_id TEXT NOT NULL REFERENCES split_inboxes(id) ON DELETE CASCADE,
            provider TEXT NOT NULL CHECK(provider IN ('gmail','imap')),
            source_label_id TEXT NOT NULL,
            label_id TEXT,
            PRIMARY KEY(split_id, provider)
         );",
    )
    .map_err(error)
}

pub(super) fn to_v117(tx: &rusqlite::Transaction) -> Result<(), String> {
    let exists: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('threads') WHERE name='summary_evidence_json')",
        [],
        |row| row.get(0),
    ).map_err(error)?;
    if !exists {
        tx.execute_batch("ALTER TABLE threads ADD COLUMN summary_evidence_json TEXT;")
            .map_err(error)?;
    }
    Ok(())
}

pub(super) fn to_v118(tx: &rusqlite::Transaction) -> Result<(), String> {
    let exists: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('contacts') WHERE name='phone')",
            [],
            |row| row.get(0),
        )
        .map_err(error)?;
    if !exists {
        tx.execute_batch("ALTER TABLE contacts ADD COLUMN phone TEXT;")
            .map_err(error)?;
    }
    Ok(())
}

pub(super) fn to_v119(tx: &rusqlite::Transaction) -> Result<(), String> {
    ensure_note_exclude_from_ai_column(tx)
}

pub(super) fn to_v120(tx: &rusqlite::Transaction) -> Result<(), String> {
    // Blocked senders: Mark Spam adds a `block` rule, whose sender's new
    // mail sync moves to Spam, and every rule records when its sender's
    // mail last arrived so blocks that go quiet can be pruned. SQLite
    // cannot change a CHECK constraint in place, so the table is rebuilt.
    // Dropping `sender_rules` would cascade into its action log, so the log
    // is set aside first and restored after. A database that skipped v75's
    // tables gets them first, so there is always something to rebuild.
    to_v75(tx)?;
    tx.execute_batch(
        "CREATE TEMP TABLE sender_rule_actions_v119 AS SELECT * FROM sender_rule_actions;
         DROP TABLE sender_rule_actions;
         CREATE TABLE sender_rules_v120 (
             id TEXT PRIMARY KEY,
             account_id TEXT NOT NULL,
             match_kind TEXT NOT NULL CHECK(match_kind IN ('address', 'domain')),
             match_value TEXT NOT NULL,
             action TEXT NOT NULL CHECK(action IN ('mute', 'block')),
             created_at TEXT NOT NULL,
             updated_at TEXT,
             last_matched_at TEXT,
             CHECK(action <> 'block' OR match_kind = 'address')
         );
         INSERT INTO sender_rules_v120(id, account_id, match_kind, match_value, action, created_at, updated_at)
             SELECT id, account_id, match_kind, match_value, action, created_at, updated_at FROM sender_rules;
         DROP TABLE sender_rules;
         ALTER TABLE sender_rules_v120 RENAME TO sender_rules;
         CREATE INDEX sender_rules_by_account ON sender_rules(account_id);
         CREATE TABLE sender_rule_actions (
             account_id TEXT NOT NULL,
             message_id TEXT NOT NULL,
             rule_id TEXT NOT NULL REFERENCES sender_rules(id) ON DELETE CASCADE,
             acted_at TEXT NOT NULL,
             PRIMARY KEY(account_id, message_id)
         );
         INSERT INTO sender_rule_actions(account_id, message_id, rule_id, acted_at)
             SELECT account_id, message_id, rule_id, acted_at FROM sender_rule_actions_v119;
         DROP TABLE temp.sender_rule_actions_v119;",
    )
    .map_err(error)?;
    Ok(())
}

pub(super) fn to_v121(tx: &rusqlite::Transaction) -> Result<(), String> {
    // Replicated-sync protocol version 4: key rotations carry a recovery
    // anchor (genesis) or an epoch link (every later epoch), so a
    // recovery-phrase join can tell the group's rotations from ones planted
    // in its storage. A protocol 3 group has neither, so a device in one
    // leaves it, as version 36 left protocol 2 groups: local data,
    // connectors, and the beta toggle stay, the user is told once, and the
    // sync loop forgets the old keys (`sync_pending_keychain_cleanup`). The
    // statements match `Database::leave_sync_space` as of this version.
    let was_enrolled: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sync_epoch_history)",
            [],
            |row| row.get(0),
        )
        .map_err(error)?;
    if !was_enrolled {
        // A request to join a protocol 3 group can never complete now.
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
             recovery_x25519_public=NULL, last_error=NULL;",
    )
    .map_err(error)?;
    Ok(())
}

pub(super) fn to_v122(tx: &rusqlite::Transaction) -> Result<(), String> {
    // A draft's server copy carries a Message-ID whose domain comes from the
    // sender address the draft was pushed with, which can be an alias on
    // another domain. Remember that sender on the link and on a queued
    // deletion so the copy can be found again. Rows from before this version
    // have none and fall back to the account address.
    for table in ["draft_server_links", "draft_server_deletions"] {
        let table_exists: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
                [table],
                |row| row.get(0),
            )
            .map_err(error)?;
        if !table_exists {
            continue;
        }
        let exists: bool = tx
            .query_row(
                &format!(
                    "SELECT EXISTS(SELECT 1 FROM pragma_table_info('{table}') WHERE name='sender')"
                ),
                [],
                |row| row.get(0),
            )
            .map_err(error)?;
        if !exists {
            tx.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN sender TEXT;"))
                .map_err(error)?;
        }
    }
    Ok(())
}

pub(super) fn to_v123(tx: &rusqlite::Transaction) -> Result<(), String> {
    // The message that finished a task, as JSON: set when sending a draft
    // linked to the task completes it. Tasks from before this version have
    // none.
    let exists: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('tasks') WHERE name='completed_by_email')",
            [],
            |row| row.get(0),
        )
        .map_err(error)?;
    if !exists {
        tx.execute_batch("ALTER TABLE tasks ADD COLUMN completed_by_email TEXT;")
            .map_err(error)?;
    }
    Ok(())
}

pub(super) fn to_v124(tx: &rusqlite::Transaction) -> Result<(), String> {
    tx.execute_batch(
        "DROP TABLE IF EXISTS agent_research;
         DROP TABLE IF EXISTS agent_artifacts;
         DROP TABLE IF EXISTS agent_steps;
         DROP TABLE IF EXISTS agent_turns;
         DROP TABLE IF EXISTS agent_runs;
         DROP TABLE IF EXISTS agent_tasks;
         DELETE FROM compose_settings WHERE key IN ('agent_research_config', 'agent_model_verified', 'agent_runner_enabled');
         CREATE TABLE IF NOT EXISTS inbox_agent_configs (
             agent_id TEXT PRIMARY KEY,
             enabled INTEGER NOT NULL DEFAULT 0,
             age_days INTEGER NOT NULL DEFAULT 7,
             max_threads_per_run INTEGER NOT NULL DEFAULT 15,
             include_starred INTEGER NOT NULL DEFAULT 0,
             account_id TEXT,
             schedule_hours INTEGER,
             last_run_at INTEGER,
             last_run_status TEXT,
             last_run_error TEXT,
             last_run_scanned INTEGER NOT NULL DEFAULT 0,
             last_run_proposed INTEGER NOT NULL DEFAULT 0,
             updated_at INTEGER NOT NULL
         );
         CREATE TABLE IF NOT EXISTS inbox_agent_runs (
             id TEXT PRIMARY KEY,
             agent_id TEXT NOT NULL,
             account_id TEXT,
             state TEXT NOT NULL CHECK(state IN ('queued','running','paused','completed','failed','cancelled')),
             reason TEXT,
             ai_config_json TEXT,
             scanned_count INTEGER NOT NULL DEFAULT 0,
             proposed_count INTEGER NOT NULL DEFAULT 0,
             lease_until INTEGER,
             owner TEXT,
             created_at INTEGER NOT NULL,
             started_at INTEGER,
             finished_at INTEGER
         );
         CREATE INDEX IF NOT EXISTS inbox_agent_runs_runnable ON inbox_agent_runs(state, lease_until);
         CREATE TABLE IF NOT EXISTS inbox_agent_proposals (
             id TEXT PRIMARY KEY,
             agent_id TEXT NOT NULL,
             account_id TEXT NOT NULL REFERENCES accounts(email) ON DELETE CASCADE,
             thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
             thread_revision TEXT NOT NULL,
             kind TEXT NOT NULL CHECK(kind IN ('archive_with_summary','archive_as_resolved','archive_as_expired','draft_reply')),
             state TEXT NOT NULL CHECK(state IN ('pending','accepted','dismissed','superseded')),
             headline TEXT NOT NULL,
             reason TEXT NOT NULL,
             payload_json TEXT NOT NULL,
             evidence_json TEXT NOT NULL,
             created_at INTEGER NOT NULL,
             updated_at INTEGER NOT NULL
         );
         CREATE INDEX IF NOT EXISTS inbox_agent_proposals_state ON inbox_agent_proposals(state, agent_id, created_at DESC);
         CREATE INDEX IF NOT EXISTS inbox_agent_proposals_thread ON inbox_agent_proposals(thread_id, state);
         CREATE UNIQUE INDEX IF NOT EXISTS inbox_agent_proposals_unique_active
             ON inbox_agent_proposals(agent_id, thread_id, thread_revision)
             WHERE state IN ('pending', 'dismissed');",
    )
    .map_err(error)?;
    Ok(())
}

pub(super) fn to_v125(tx: &rusqlite::Transaction) -> Result<(), String> {
    // Where the user placed a task in its task board column. Tasks from
    // before this version have none and show unplaced.
    let exists: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('tasks') WHERE name='board_rank')",
            [],
            |row| row.get(0),
        )
        .map_err(error)?;
    if !exists {
        tx.execute_batch("ALTER TABLE tasks ADD COLUMN board_rank REAL;")
            .map_err(error)?;
    }
    Ok(())
}
