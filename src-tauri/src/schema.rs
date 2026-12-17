//! Database schema and migration ownership.
//!
//! Connection lifecycle and locking belong to `db`; all changes to the shape
//! of persisted data belong here so the current schema and its upgrade path
//! are reviewed together.

use chrono::Utc;
use rusqlite::Connection;

/// The version `INITIAL_SCHEMA` builds: the fully-migrated v74 baseline. A
/// database older than this is refused (see [`migrate`]); a fresh one starts
/// here and runs every migration above it.
pub(crate) const BASELINE_VERSION: i64 = 74;

/// A schema change above the baseline: the version it upgrades a database
/// to, and the change, run inside [`migrate`]'s transaction.
type Migration = (i64, fn(&rusqlite::Transaction) -> Result<(), String>);

const IMAP_BODY_CACHE_VERSION: i64 = 139;

/// Every schema change above the baseline, in order. A new schema change adds
/// a step here, numbered one above the last; [`LATEST_VERSION`] follows.
const MIGRATIONS: &[Migration] = &[
    (75, to_v75),
    (76, to_v76),
    (77, to_v77),
    (78, to_v78),
    (79, to_v79),
    (80, to_v80),
    (81, to_v81),
    (82, to_v82),
    (83, to_v83),
    (84, to_v84),
    (85, to_v85),
    (86, to_v86),
    (87, to_v87),
    (88, to_v88),
    (89, to_v89),
    (90, to_v90),
    (91, to_v91),
    (92, to_v92),
    (93, to_v93),
    (94, to_v94),
    (95, to_v95),
    (96, to_v96),
    (97, to_v97),
    (98, to_v98),
    (99, to_v99),
    (100, to_v100),
    (101, to_v101),
    (102, to_v102),
    (103, to_v103),
    (104, to_v104),
    (105, to_v105),
    (106, to_v106),
    (107, to_v107),
    (108, to_v108),
    (109, to_v109),
    (110, to_v110),
    (111, to_v111),
    (112, to_v112),
    (113, to_v113),
    (114, to_v114),
    (115, to_v115),
    (116, to_v116),
    (117, to_v117),
    (118, to_v118),
    (119, to_v119),
    (120, to_v120),
    (121, to_v121),
    (122, to_v122),
    (123, to_v123),
    (124, to_v124),
    (125, to_v125),
    (126, to_v126),
    (127, to_v127),
    (128, to_v128),
    (129, to_v129),
    (130, to_v130),
    (131, to_v131),
    (132, to_v132),
    (133, to_v133),
    (134, to_v134),
    (135, to_v135),
    (136, to_v136),
    (137, to_v137),
    (138, to_v138),
    (IMAP_BODY_CACHE_VERSION, to_v139),
    (140, to_v140),
    (141, to_v141),
    (142, to_v142),
    (143, to_v143),
    (144, to_v144),
    (145, to_v145),
    (146, to_v146),
    (147, to_v147),
    (148, to_v148),
    (149, to_v149),
    (150, to_v150),
    (151, to_v151),
    (152, to_v152),
    (153, to_v153),
    (154, to_v154),
    (155, to_v155),
    (156, to_v156),
    (157, to_v157),
    (158, to_v158),
];

// Steps number consecutively from the baseline, so a gap or a repeat fails to
// compile instead of skipping a change or stamping a version too early.
const _: () = {
    let mut index = 0;
    while index < MIGRATIONS.len() {
        assert!(MIGRATIONS[index].0 == BASELINE_VERSION + 1 + index as i64);
        index += 1;
    }
};

/// The current schema version: the last migration's.
pub(crate) const LATEST_VERSION: i64 = MIGRATIONS[MIGRATIONS.len() - 1].0;

pub(crate) const INITIAL_SCHEMA: &str = r#"
PRAGMA journal_mode = WAL;
PRAGMA foreign_keys = ON;
-- Durability/perf tradeoff: NORMAL is safe under WAL (never corrupts the
-- database) and only risks losing the most recent commit(s) on an OS crash
-- or power loss. Acceptable here since Gmail remains the source of truth
-- and the local cache is resyncable.
PRAGMA synchronous = NORMAL;
-- Overwrite deleted content with zeros instead of leaving it in free pages,
-- so removing an account or deleting mail removes it from the file too.
PRAGMA secure_delete = ON;
-- Unset defaults to 0 (immediate SQLITE_BUSY). Matters once more than one
-- connection can touch this file at a time (e.g. a backup connection).
PRAGMA busy_timeout = 5000;
-- The database's checkpointer thread copies the WAL back from its own
-- connection, so commits normally never checkpoint inside the writer lock.
-- The automatic checkpoint stays only as a backstop for a long write burst
-- the thread cannot keep up with, bounding the WAL near 32 MiB (8192 pages;
-- `wal_checkpointer::BACKSTOP_CHECKPOINT_PAGES`).
PRAGMA wal_autocheckpoint = 8192;
-- Bounds how large the WAL file can grow between checkpoints.
PRAGMA journal_size_limit = 67108864;

-- This baseline is the fully-migrated v74 schema, generated from a real
-- 0->74 run of migrate() (see schema squash). A fresh database is born at
-- v74; migrate() only applies versions above the baseline. Keep this in
-- lockstep with LATEST_VERSION and the user_version stamp at the end.

-- Tables
CREATE TABLE IF NOT EXISTS account_labels (
                account_id TEXT NOT NULL,
                label_id   TEXT NOT NULL,
                name       TEXT NOT NULL,
                kind       TEXT NOT NULL,
                PRIMARY KEY (account_id, label_id)
            );

CREATE TABLE IF NOT EXISTS accounts (
    email TEXT PRIMARY KEY,
    display_name TEXT,
    color TEXT NOT NULL,
    status TEXT NOT NULL CHECK(status IN ('connected', 'needs_reauth')),
    sort_order INTEGER NOT NULL,
    connected_at TEXT NOT NULL,
    last_synced_at TEXT
, provider TEXT NOT NULL DEFAULT 'gmail', nickname TEXT, on_this_device INTEGER NOT NULL DEFAULT 1);

CREATE TABLE IF NOT EXISTS ai_thread_analyses (
                thread_id TEXT PRIMARY KEY REFERENCES threads(id) ON DELETE CASCADE,
                last_message_at TEXT NOT NULL,
                analysis_json TEXT NOT NULL,
                generated_at TEXT NOT NULL
            );

CREATE TABLE IF NOT EXISTS ai_usage (
                day TEXT NOT NULL,
                provider TEXT NOT NULL,
                model TEXT NOT NULL,
                requests INTEGER NOT NULL,
                input_tokens INTEGER NOT NULL,
                output_tokens INTEGER NOT NULL,
                reported_cost_requests INTEGER NOT NULL,
                reported_cost_usd REAL NOT NULL,
                PRIMARY KEY (day, provider, model)
            );

CREATE TABLE IF NOT EXISTS calendar_accounts (
    email TEXT PRIMARY KEY,
    connected_at TEXT NOT NULL
, selection_initialized INTEGER NOT NULL DEFAULT 0, status TEXT NOT NULL DEFAULT 'connected' CHECK(status IN ('connected','needs_reauth')));

CREATE TABLE IF NOT EXISTS calendar_selections (
                account_id TEXT NOT NULL REFERENCES calendar_accounts(email) ON DELETE CASCADE,
                calendar_id TEXT NOT NULL,
                PRIMARY KEY (account_id, calendar_id)
            );

CREATE TABLE IF NOT EXISTS compose_settings(key TEXT PRIMARY KEY, value TEXT NOT NULL);

CREATE TABLE IF NOT EXISTS contact_addresses (
                contact_id TEXT NOT NULL REFERENCES contacts(id) ON DELETE CASCADE,
                email TEXT NOT NULL UNIQUE, position INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY(contact_id, email)
            );

CREATE TABLE IF NOT EXISTS contact_group_members (
                group_id TEXT NOT NULL REFERENCES contact_groups(id) ON DELETE CASCADE,
                contact_id TEXT NOT NULL,
                PRIMARY KEY(group_id, contact_id)
            );

CREATE TABLE IF NOT EXISTS contact_groups (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

CREATE TABLE IF NOT EXISTS contact_interactions (
                message_id TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
                thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
                account_id TEXT NOT NULL,
                email TEXT NOT NULL,
                display_name TEXT,
                direction TEXT NOT NULL CHECK(direction IN ('sent','received')),
                sent_at TEXT NOT NULL,
                PRIMARY KEY(message_id,email,direction)
            );

CREATE TABLE IF NOT EXISTS contact_suggestion_suppressions(
            email TEXT PRIMARY KEY NOT NULL
        );

CREATE TABLE IF NOT EXISTS contacts (
                id TEXT PRIMARY KEY,
                display_name TEXT,
                role TEXT,
                company TEXT,
                location TEXT,
                bio TEXT,
                notes TEXT,
                links_json TEXT NOT NULL DEFAULT '[]',
                photo_data TEXT,
                favorite INTEGER NOT NULL DEFAULT 0,
                updated_at TEXT NOT NULL
            , birthday TEXT, kit_interval_days INTEGER, kit_started_at TEXT, kit_snoozed_until TEXT, kit_snoozed_at TEXT, kit_last_touch_at TEXT);

CREATE TABLE IF NOT EXISTS drafts(id TEXT PRIMARY KEY, revision INTEGER NOT NULL, payload TEXT NOT NULL);

CREATE TABLE IF NOT EXISTS file_attachments (
                message_id TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
                attachment_id TEXT NOT NULL,
                filename TEXT NOT NULL,
                mime_type TEXT NOT NULL,
                size INTEGER NOT NULL,
                PRIMARY KEY(message_id, attachment_id)
            );

CREATE TABLE IF NOT EXISTS file_stars (
                message_id TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
                attachment_id TEXT NOT NULL,
                PRIMARY KEY(message_id, attachment_id)
            );

CREATE TABLE IF NOT EXISTS goals (
                id TEXT PRIMARY KEY,
                account_id TEXT NOT NULL,
                title TEXT NOT NULL,
                notes TEXT,
                horizon TEXT NOT NULL CHECK(horizon IN ('year', 'half', 'quarter')),
                period TEXT NOT NULL,
                status TEXT NOT NULL CHECK(status IN ('active', 'achieved', 'dropped')),
                parent_goal_id TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                closed_at TEXT
            );

CREATE TABLE IF NOT EXISTS imap_account_settings (
                account_id TEXT PRIMARY KEY,     -- the account's email (accounts.email)
                imap_host TEXT NOT NULL,
                imap_port INTEGER NOT NULL,
                imap_security TEXT NOT NULL,     -- 'implicit_tls' | 'starttls'
                imap_username TEXT NOT NULL,
                smtp_host TEXT NOT NULL,
                smtp_port INTEGER NOT NULL,
                smtp_security TEXT NOT NULL,     -- 'implicit_tls' | 'starttls'
                smtp_username TEXT NOT NULL,
                mailbox_overrides_json TEXT NOT NULL DEFAULT '{}',  -- system-mailbox name overrides
                archive_mailbox TEXT,            -- chosen Archive mailbox, or NULL to decide at Slice 3
                label_storage TEXT NOT NULL,     -- 'keywords' | 'folders' | 'none'
                label_container TEXT,            -- container mailbox for label-folder mode
                identities_json TEXT NOT NULL DEFAULT '[]',  -- ordered [{address, displayName?}]
                pinned_fingerprints_json TEXT NOT NULL DEFAULT '{}', -- {"host:port": "SHA-256 hex"}
                server_saves_sent INTEGER NOT NULL DEFAULT 0
            );

CREATE TABLE IF NOT EXISTS imap_change_journal (
                account_id TEXT NOT NULL,
                generation INTEGER NOT NULL,
                thread_id TEXT NOT NULL,
                PRIMARY KEY (account_id, generation, thread_id)
            );

CREATE TABLE IF NOT EXISTS imap_copy_intents (
                account_id TEXT NOT NULL,
                message_id TEXT NOT NULL,
                destination TEXT NOT NULL,
                identity_id TEXT NOT NULL,
                PRIMARY KEY (account_id, message_id, destination)
            );

CREATE TABLE IF NOT EXISTS imap_hot_threads (
                account_id TEXT NOT NULL,
                thread_id TEXT NOT NULL, emptied_at_walk INTEGER, expiry_journaled INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (account_id, thread_id)
            );

CREATE TABLE IF NOT EXISTS imap_locations (
                account_id TEXT NOT NULL,
                mailbox TEXT NOT NULL,
                uidvalidity INTEGER NOT NULL,
                uid INTEGER NOT NULL,
                message_id TEXT NOT NULL,        -- the stable id above
                flags_json TEXT NOT NULL,
                modseq INTEGER,
                PRIMARY KEY (account_id, mailbox, uidvalidity, uid)
            );

CREATE TABLE IF NOT EXISTS imap_mailbox_sync_state (
                account_id TEXT NOT NULL,
                mailbox TEXT NOT NULL,
                last_exists INTEGER NOT NULL DEFAULT 0,
                last_uidnext INTEGER NOT NULL DEFAULT 0,
                last_sweep_at INTEGER NOT NULL DEFAULT 0,
                backfill_low_uid INTEGER, last_visited_at INTEGER NOT NULL DEFAULT 0, visited_in_epoch INTEGER NOT NULL DEFAULT 0, last_attempt INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (account_id, mailbox)
            );

CREATE TABLE IF NOT EXISTS imap_mailboxes (
                account_id TEXT NOT NULL,
                name TEXT NOT NULL,
                delimiter TEXT,
                special_use TEXT,
                uidvalidity INTEGER NOT NULL,
                uidnext INTEGER NOT NULL,
                highestmodseq INTEGER,
                permanent_flags_json TEXT,
                permanent_keywords INTEGER,
                PRIMARY KEY (account_id, name)
            );

CREATE TABLE IF NOT EXISTS imap_message_tokens (
                account_id TEXT NOT NULL,
                message_id TEXT NOT NULL,
                token TEXT NOT NULL,
                PRIMARY KEY (account_id, message_id, token)
            );

CREATE TABLE IF NOT EXISTS imap_search_pins (
                account_id TEXT NOT NULL,
                mailbox TEXT NOT NULL,
                uidvalidity INTEGER NOT NULL,
                uid INTEGER NOT NULL,
                pinned_at INTEGER NOT NULL,      -- unix seconds the pin was (re)acquired
                PRIMARY KEY (account_id, mailbox, uidvalidity, uid)
            );

CREATE TABLE IF NOT EXISTS imap_sent_copy_detection (
                account_id TEXT PRIMARY KEY,
                server_saves_sent INTEGER NOT NULL,
                decided_at INTEGER NOT NULL
            );

CREATE TABLE IF NOT EXISTS imap_sync_state (
                account_id TEXT PRIMARY KEY,
                generation INTEGER NOT NULL DEFAULT 0
            , tokens_backfilled INTEGER NOT NULL DEFAULT 0, complete_walks INTEGER NOT NULL DEFAULT 0);

CREATE TABLE IF NOT EXISTS imap_thread_aliases (
                account_id TEXT NOT NULL,
                old_id TEXT NOT NULL,
                new_id TEXT NOT NULL,
                PRIMARY KEY (account_id, old_id)
            );

CREATE TABLE IF NOT EXISTS imap_threads (
                account_id TEXT NOT NULL,
                message_id TEXT NOT NULL,
                thread_id TEXT NOT NULL,
                created_generation INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (account_id, message_id)
            );

CREATE TABLE IF NOT EXISTS message_metadata(id TEXT PRIMARY KEY, payload TEXT NOT NULL, payload_z BLOB);

CREATE TABLE IF NOT EXISTS messages (
    id TEXT PRIMARY KEY,
    thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
    sender TEXT NOT NULL,
    recipients_json TEXT NOT NULL,
    sent_at TEXT NOT NULL,
    body_html TEXT NOT NULL,
    body_text TEXT NOT NULL
, unsubscribe_json TEXT, unread INTEGER NOT NULL DEFAULT 0, attachments_json TEXT NOT NULL DEFAULT '[]', body_html_z BLOB, body_text_z BLOB);

CREATE TABLE IF NOT EXISTS mutations (
    id TEXT PRIMARY KEY,
    account_id TEXT NOT NULL,
    thread_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    payload_json TEXT NOT NULL,
    state TEXT NOT NULL CHECK(state IN ('pending', 'running', 'done', 'failed')),
    attempts INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    last_error TEXT
, target_message_id TEXT, next_attempt_at TEXT);

CREATE TABLE IF NOT EXISTS outbox_messages(id TEXT PRIMARY KEY, draft_id TEXT NOT NULL, revision INTEGER NOT NULL, account TEXT NOT NULL, state TEXT NOT NULL, deadline INTEGER NOT NULL, payload TEXT NOT NULL, raw BLOB NOT NULL, error TEXT, provider_id TEXT, attempts INTEGER NOT NULL DEFAULT 0, last_attempt_at INTEGER, archive_on_send INTEGER NOT NULL DEFAULT 0, schedule_json TEXT, sent_copy_state TEXT, sent_copy_attempts INTEGER NOT NULL DEFAULT 0, sent_copy_next_at INTEGER, sent_copy_append_attempted INTEGER NOT NULL DEFAULT 0, sent_copy_error TEXT, UNIQUE(draft_id, revision));

CREATE TABLE IF NOT EXISTS pending_entity_materializations (
                entity_type TEXT NOT NULL,
                entity_id TEXT NOT NULL,
                reason TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                PRIMARY KEY(entity_type, entity_id)
            );

CREATE TABLE IF NOT EXISTS pending_search_reindex (thread_id TEXT PRIMARY KEY);

CREATE TABLE IF NOT EXISTS pinned_contacts (
    account_id TEXT NOT NULL,
    email TEXT NOT NULL,
    display_name TEXT,
    pinned_at TEXT NOT NULL,
    PRIMARY KEY (account_id, email)
);

CREATE TABLE IF NOT EXISTS quarantined_messages (
                account_id TEXT NOT NULL,
                provider_thread_id TEXT NOT NULL,
                message_id TEXT NOT NULL,
                error TEXT NOT NULL,
                created_at TEXT NOT NULL,
                PRIMARY KEY (account_id, message_id)
            );

CREATE TABLE IF NOT EXISTS replicated_sync_enrollment_requests (
                request_id TEXT PRIMARY KEY,
                direction TEXT NOT NULL CHECK(direction IN ('outgoing','incoming')),
                device_id TEXT,
                ed25519_public BLOB,
                x25519_public BLOB,
                fingerprint TEXT NOT NULL,
                status TEXT NOT NULL DEFAULT 'pending' CHECK(status IN ('pending','approved','rejected','staged','completed')),
                pending_grant_cbor BLOB,
                created_at TEXT NOT NULL
            );

CREATE TABLE IF NOT EXISTS replicated_sync_invitation_redemptions (
                redemption_cid TEXT PRIMARY KEY,
                invitation_cid TEXT NOT NULL,
                inviter_device_id TEXT,
                device_id TEXT NOT NULL,
                ed25519_public BLOB NOT NULL,
                x25519_public BLOB NOT NULL,
                device_name TEXT NOT NULL,
                created_at_ms INTEGER NOT NULL,
                state TEXT NOT NULL,
                notice_dismissed INTEGER NOT NULL DEFAULT 0,
                received_at TEXT NOT NULL
            );

CREATE TABLE IF NOT EXISTS replicated_sync_invitations (
                invitation_cid TEXT PRIMARY KEY,
                direction TEXT NOT NULL,
                status TEXT NOT NULL,
                inviter_device_id TEXT NOT NULL,
                inviter_name TEXT,
                invite_ed25519_public BLOB,
                created_at TEXT NOT NULL,
                expires_at_ms INTEGER NOT NULL,
                redeemed_by_device_id TEXT,
                redemption_cid TEXT,
                object_deleted INTEGER NOT NULL DEFAULT 0
            );

CREATE TABLE IF NOT EXISTS scheduled_send_summaries (id TEXT PRIMARY KEY, report TEXT NOT NULL);

CREATE TABLE IF NOT EXISTS snippets (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                body TEXT NOT NULL,
                created_at TEXT NOT NULL
            , updated_at TEXT);

CREATE TABLE IF NOT EXISTS split_inboxes (
                id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                match_kind TEXT NOT NULL CHECK(match_kind IN ('domain', 'label', 'pattern')),
                match_value TEXT NOT NULL,
                sort_order INTEGER NOT NULL,
                created_at TEXT NOT NULL
            , account_id TEXT NOT NULL DEFAULT '', updated_at TEXT);

CREATE TABLE IF NOT EXISTS sync_context (
                device_id TEXT PRIMARY KEY,
                counter INTEGER NOT NULL
            );

CREATE TABLE IF NOT EXISTS sync_control_objects_seen (
                cid TEXT PRIMARY KEY,
                object_kind TEXT NOT NULL
            );

CREATE TABLE IF NOT EXISTS sync_deliveries (
                cid TEXT NOT NULL,
                transport_instance_id TEXT NOT NULL,
                state TEXT NOT NULL DEFAULT 'pending' CHECK(state IN ('pending','delivered','failed')),
                remote_id TEXT,
                attempts INTEGER NOT NULL DEFAULT 0,
                retry_at TEXT,
                last_error TEXT,
                PRIMARY KEY(cid, transport_instance_id)
            );

CREATE TABLE IF NOT EXISTS sync_device_labels (
                device_id TEXT PRIMARY KEY,
                label TEXT NOT NULL
            );

CREATE TABLE IF NOT EXISTS sync_devices (
                device_id TEXT PRIMARY KEY,
                public_key BLOB,
                status TEXT NOT NULL DEFAULT 'active' CHECK(status IN ('active','revoked')),
                added_by_operation TEXT,
                revoked_by_operation TEXT
            , x25519_public BLOB, is_self INTEGER NOT NULL DEFAULT 0);

CREATE TABLE IF NOT EXISTS sync_epoch_history (
                key_epoch INTEGER PRIMARY KEY,
                activated_at TEXT NOT NULL,
                source_cid TEXT
            );

CREATE TABLE IF NOT EXISTS sync_head_publications (
                transport_instance_id TEXT PRIMARY KEY,
                head_content TEXT NOT NULL,
                published_at_ms INTEGER NOT NULL
            );

CREATE TABLE IF NOT EXISTS sync_local_state (
                id INTEGER PRIMARY KEY CHECK(id = 1),
                dirty INTEGER NOT NULL DEFAULT 1,
                state_sequence INTEGER NOT NULL DEFAULT 0,
                sealed_epoch INTEGER,
                last_change_at TEXT
            , generation INTEGER NOT NULL DEFAULT 0);

CREATE TABLE IF NOT EXISTS sync_notices (
                kind TEXT PRIMARY KEY,
                created_at TEXT NOT NULL
            );

CREATE TABLE IF NOT EXISTS sync_objects (
                cid TEXT PRIMARY KEY,
                object_kind TEXT NOT NULL,
                state_sequence INTEGER,
                chunk_index INTEGER NOT NULL,
                chunk_count INTEGER NOT NULL,
                bytes BLOB NOT NULL
            );

CREATE TABLE IF NOT EXISTS sync_pending_keychain_cleanup (
                id INTEGER PRIMARY KEY CHECK(id = 1),
                highest_epoch INTEGER NOT NULL
            );

CREATE TABLE IF NOT EXISTS sync_recovery (
                account_id TEXT PRIMARY KEY,
                history_id TEXT NOT NULL
            );

CREATE TABLE IF NOT EXISTS sync_recovery_threads (
                account_id TEXT NOT NULL,
                provider_thread_id TEXT NOT NULL,
                PRIMARY KEY (account_id, provider_thread_id)
            );

CREATE TABLE IF NOT EXISTS sync_remote_states (
                device_id TEXT PRIMARY KEY,
                state_sequence INTEGER NOT NULL DEFAULT 0,
                merged_at TEXT,
                last_head_published_at_ms INTEGER,
                last_head_seen_at_ms INTEGER,
                last_head_epoch INTEGER,
                keys_shared_epoch INTEGER
            );

CREATE TABLE IF NOT EXISTS sync_retired_objects (
                cid TEXT NOT NULL,
                transport_instance_id TEXT NOT NULL,
                state_sequence INTEGER NOT NULL,
                PRIMARY KEY(cid, transport_instance_id)
            );

CREATE TABLE IF NOT EXISTS sync_spaces (
                id TEXT PRIMARY KEY,
                active_epoch INTEGER NOT NULL DEFAULT 0,
                -- NULL until the Phase 5 key hierarchy generates a real
                -- recovery keypair; the plan's suggested schema treats this
                -- as required, but nothing can populate it yet.
                recovery_public_key BLOB,
                lamport INTEGER NOT NULL DEFAULT 0,
                enabled INTEGER NOT NULL DEFAULT 0,
                last_error TEXT
            , recovery_x25519_public BLOB);

CREATE TABLE IF NOT EXISTS sync_state (
    account_id TEXT PRIMARY KEY,
    cursor TEXT,
    last_successful_sync TEXT,
    last_error TEXT
, last_reconciled_at TEXT, sent_backfill_page TEXT, sent_backfill_offset INTEGER NOT NULL DEFAULT 0, sent_backfill_scanned INTEGER NOT NULL DEFAULT 0, sent_backfill_completed_at TEXT);

CREATE TABLE IF NOT EXISTS sync_transports (
                instance_id TEXT PRIMARY KEY,
                kind TEXT NOT NULL,
                account_id TEXT,
                required INTEGER NOT NULL DEFAULT 1,
                enabled INTEGER NOT NULL DEFAULT 0,
                cursor TEXT,
                last_success_at TEXT,
                last_error TEXT
            , config_json TEXT);

CREATE TABLE IF NOT EXISTS sync_values (
                entity_type TEXT NOT NULL,
                entity_id TEXT NOT NULL,
                field TEXT NOT NULL,
                device_id TEXT NOT NULL,
                counter INTEGER NOT NULL,
                lamport INTEGER NOT NULL,
                value TEXT,
                PRIMARY KEY(entity_type, entity_id, field, device_id, counter)
            );

CREATE TABLE IF NOT EXISTS synced_preferences (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

CREATE TABLE IF NOT EXISTS tasks (
                id TEXT PRIMARY KEY,
                account_id TEXT NOT NULL,
                thread_id TEXT,
                source_message_id TEXT,
                subject_snapshot TEXT,
                title TEXT NOT NULL,
                notes TEXT,
                kind TEXT NOT NULL CHECK(kind IN ('action', 'follow_up', 'waiting_for')),
                due_kind TEXT NOT NULL CHECK(due_kind IN ('none', 'date', 'datetime')),
                due_value TEXT,
                time_zone TEXT,
                repeat_interval_days INTEGER,
                status TEXT NOT NULL CHECK(status IN ('open', 'in_progress', 'completed', 'cancelled')),
                completion_source TEXT CHECK(completion_source IS NULL OR completion_source IN ('user', 'reply', 'external')),
                evidence_text TEXT,
                wait_after TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                completed_at TEXT
            , goal_id TEXT);

CREATE VIRTUAL TABLE IF NOT EXISTS thread_search USING fts5(
    thread_id UNINDEXED,
    subject,
    snippet,
    participants,
    body,
    tokenize = 'unicode61 remove_diacritics 2'
);

CREATE TABLE IF NOT EXISTS threads (
    id TEXT PRIMARY KEY,
    provider_thread_id TEXT NOT NULL,
    subject TEXT NOT NULL,
    snippet TEXT NOT NULL,
    participants_json TEXT NOT NULL,
    last_message_at TEXT NOT NULL,
    unread INTEGER NOT NULL DEFAULT 0,
    starred INTEGER NOT NULL DEFAULT 0,
    archived INTEGER NOT NULL DEFAULT 0,
    labels_json TEXT NOT NULL DEFAULT '[]'
, trashed INTEGER NOT NULL DEFAULT 0, account_id TEXT NOT NULL DEFAULT 'default', summary TEXT, summary_generated_at TEXT, has_attachments INTEGER NOT NULL DEFAULT 0, last_received_at TEXT NOT NULL DEFAULT '', summary_revision TEXT);

CREATE TABLE IF NOT EXISTS triage_events (
    id TEXT PRIMARY KEY,
    account_id TEXT NOT NULL,
    thread_id TEXT NOT NULL,
    sender_email TEXT NOT NULL,
    sender_domain TEXT NOT NULL,
    event_kind TEXT NOT NULL CHECK(event_kind IN ('open', 'close', 'disposition', 'restore', 'response')),
    context TEXT NOT NULL CHECK(context IN ('inbox', 'other')),
    action TEXT CHECK(action IS NULL OR action IN ('archive', 'trash')),
    opened INTEGER NOT NULL DEFAULT 0,
    dwell_ms INTEGER,
    scrolled INTEGER NOT NULL DEFAULT 0,
    batch INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS unsubscribe_requests(
                id TEXT PRIMARY KEY,
                message_id TEXT NOT NULL,
                thread_id TEXT NOT NULL,
                method TEXT NOT NULL,
                state TEXT NOT NULL CHECK(state IN ('pending', 'succeeded', 'opened', 'failed')),
                http_status INTEGER,
                created_at TEXT NOT NULL,
                completed_at TEXT,
                last_error TEXT
            );

-- `default` is only the pre-connect placeholder. Recreating it after a real
-- account has been adopted makes the next identity refresh collide with that
-- account's existing sync-state primary key.
INSERT OR IGNORE INTO sync_state(account_id)
SELECT 'default' WHERE NOT EXISTS (SELECT 1 FROM accounts);

-- Indexes
CREATE INDEX IF NOT EXISTS account_labels_by_name
                ON account_labels(account_id, name COLLATE NOCASE);

CREATE INDEX IF NOT EXISTS contact_group_members_contact ON contact_group_members(contact_id);

CREATE INDEX IF NOT EXISTS contact_interactions_account_email_time ON contact_interactions(account_id,email,sent_at DESC);

CREATE INDEX IF NOT EXISTS contact_interactions_email_time ON contact_interactions(email,sent_at DESC);

CREATE INDEX IF NOT EXISTS contact_interactions_thread ON contact_interactions(thread_id,sent_at DESC);

CREATE INDEX IF NOT EXISTS contacts_favorite_updated ON contacts(favorite, updated_at DESC);

CREATE INDEX IF NOT EXISTS file_attachments_by_name ON file_attachments(filename COLLATE NOCASE);

CREATE INDEX IF NOT EXISTS goals_account_period ON goals(account_id, period, status);

CREATE INDEX IF NOT EXISTS imap_change_journal_by_generation
                ON imap_change_journal(account_id, generation);

CREATE INDEX IF NOT EXISTS imap_locations_by_message
                ON imap_locations(account_id, message_id);

CREATE INDEX IF NOT EXISTS imap_mailbox_sync_state_by_attempt
                 ON imap_mailbox_sync_state(account_id, last_attempt);

CREATE INDEX IF NOT EXISTS imap_message_tokens_by_message
                ON imap_message_tokens(account_id, message_id);

CREATE INDEX IF NOT EXISTS imap_message_tokens_by_token
                ON imap_message_tokens(account_id, token);

CREATE INDEX IF NOT EXISTS imap_search_pins_by_account
                ON imap_search_pins(account_id);

CREATE INDEX IF NOT EXISTS imap_thread_aliases_by_survivor
                 ON imap_thread_aliases(account_id, new_id);

CREATE INDEX IF NOT EXISTS imap_threads_by_thread
                ON imap_threads(account_id, thread_id);

CREATE INDEX IF NOT EXISTS messages_by_thread
ON messages(thread_id, sent_at);

CREATE INDEX IF NOT EXISTS messages_file_order ON messages(sent_at DESC,id);

CREATE INDEX IF NOT EXISTS mutations_pending
                ON mutations(state, next_attempt_at, created_at);

CREATE INDEX IF NOT EXISTS outbox_sent_copy_due
                 ON outbox_messages(sent_copy_state, sent_copy_next_at);

CREATE INDEX IF NOT EXISTS quarantined_messages_account_time
                ON quarantined_messages(account_id, created_at DESC);

CREATE INDEX IF NOT EXISTS replicated_sync_invitation_redemptions_invitation
                ON replicated_sync_invitation_redemptions(invitation_cid);

CREATE INDEX IF NOT EXISTS tasks_account_status ON tasks(account_id, status, updated_at);

CREATE INDEX IF NOT EXISTS tasks_goal ON tasks(goal_id);

CREATE INDEX IF NOT EXISTS tasks_status_due ON tasks(status, due_value, updated_at);

CREATE INDEX IF NOT EXISTS tasks_thread ON tasks(thread_id, status);

CREATE INDEX IF NOT EXISTS threads_account_mailbox_order
                ON threads(account_id, trashed, archived, last_received_at DESC);

CREATE UNIQUE INDEX IF NOT EXISTS threads_account_provider_unique
                ON threads(account_id, provider_thread_id);

CREATE INDEX IF NOT EXISTS threads_inbox_order ON threads(archived, last_received_at DESC);

CREATE INDEX IF NOT EXISTS threads_mailbox_order
                ON threads(trashed, archived, last_received_at DESC);

CREATE INDEX IF NOT EXISTS threads_trashed ON threads(trashed);

CREATE INDEX IF NOT EXISTS triage_events_account_sender
ON triage_events(account_id, sender_email, created_at);

CREATE INDEX IF NOT EXISTS triage_events_account_time
ON triage_events(account_id, created_at);

CREATE INDEX IF NOT EXISTS unsubscribe_requests_message
                ON unsubscribe_requests(message_id, created_at);

-- Triggers
CREATE TRIGGER IF NOT EXISTS imap_search_pins_follow_location
                AFTER DELETE ON imap_locations
                BEGIN
                    DELETE FROM imap_search_pins
                     WHERE account_id = OLD.account_id AND mailbox = OLD.mailbox
                       AND uidvalidity = OLD.uidvalidity AND uid = OLD.uid;
                END;

CREATE TRIGGER IF NOT EXISTS files_after_message_insert AFTER INSERT ON messages BEGIN
                INSERT OR REPLACE INTO file_attachments
                SELECT NEW.id, json_extract(a.value,'$.id'), json_extract(a.value,'$.filename'),
                       CASE WHEN json_type(a.value,'$.mimeType')='text' THEN json_extract(a.value,'$.mimeType') ELSE 'application/octet-stream' END, CASE WHEN json_type(a.value,'$.size')='integer' AND json_extract(a.value,'$.size')>=0 THEN json_extract(a.value,'$.size') ELSE 0 END
                  FROM json_each(CASE WHEN json_valid(NEW.attachments_json) THEN NEW.attachments_json ELSE '[]' END) a
                 WHERE a.type='object' AND COALESCE(json_extract(a.value,'$.inline'),0)=0
                   AND json_type(a.value,'$.id')='text' AND json_type(a.value,'$.filename')='text';
            END;

CREATE TRIGGER IF NOT EXISTS files_after_message_update AFTER UPDATE OF attachments_json ON messages BEGIN
                DELETE FROM file_attachments WHERE message_id=NEW.id;
                INSERT OR REPLACE INTO file_attachments
                SELECT NEW.id, json_extract(a.value,'$.id'), json_extract(a.value,'$.filename'),
                       CASE WHEN json_type(a.value,'$.mimeType')='text' THEN json_extract(a.value,'$.mimeType') ELSE 'application/octet-stream' END, CASE WHEN json_type(a.value,'$.size')='integer' AND json_extract(a.value,'$.size')>=0 THEN json_extract(a.value,'$.size') ELSE 0 END
                  FROM json_each(CASE WHEN json_valid(NEW.attachments_json) THEN NEW.attachments_json ELSE '[]' END) a
                 WHERE a.type='object' AND COALESCE(json_extract(a.value,'$.inline'),0)=0
                   AND json_type(a.value,'$.id')='text' AND json_type(a.value,'$.filename')='text';
                DELETE FROM file_stars WHERE message_id=NEW.id AND attachment_id NOT IN
                    (SELECT attachment_id FROM file_attachments WHERE message_id=NEW.id);
            END;

"#;

fn error(error: impl std::fmt::Display) -> String {
    error.to_string()
}

#[cfg(test)]
pub(crate) fn migrate(connection: &mut Connection) -> Result<(), String> {
    migrate_with_imap_cache(connection, |_| Ok(()))
}

pub(crate) fn migrate_with_imap_cache(
    connection: &mut Connection,
    copy_imap_bodies: impl FnOnce(&rusqlite::Transaction<'_>) -> Result<(), String>,
) -> Result<(), String> {
    let tx = connection
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(error)?;
    let stored: i64 = tx
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(error)?;
    // INITIAL_SCHEMA builds the fully-migrated v74 baseline but does NOT stamp
    // user_version itself (stamping on every open would clobber an existing
    // database's version). The historical 0->74 migration chain has been
    // retired: this build only creates databases at the baseline and applies
    // migrations ABOVE it. A database older than the baseline must be
    // converted out of band.
    //
    //   version == 0              -> a brand-new baseline database; its tables
    //                                match the baseline, so migrate from there.
    //   0 < version < BASELINE    -> created by a build predating the squash;
    //                                refuse, pointing at the converter.
    //   BASELINE <= version       -> apply each migration above it.
    //   version >  LATEST         -> created by a newer build; refuse rather
    //                                than silently run against unknown schema.
    let version = if stored == 0 {
        BASELINE_VERSION
    } else {
        stored
    };
    if version < BASELINE_VERSION {
        return Err(format!(
            "database schema v{version} predates the v{BASELINE_VERSION} baseline and can \
             no longer be upgraded in-app; convert it with threestrands-cli before opening"
        ));
    }
    if version > LATEST_VERSION {
        return Err(format!(
            "database schema v{version} is newer than this build's v{LATEST_VERSION} \
             schema; update the application"
        ));
    }
    if version < IMAP_BODY_CACHE_VERSION {
        copy_imap_bodies(&tx)?;
    }
    for &(target, step) in MIGRATIONS {
        if version < target {
            step(&tx)?;
        }
    }
    if stored == 0 {
        // Only new installations get the 90-day default. Existing databases
        // without a retention setting still mean Forever. Keep the default
        // separate from a chosen value so joining sync cannot publish it as
        // a concurrent settings change.
        tx.execute(
            "INSERT OR IGNORE INTO compose_settings(key, value) VALUES ('retention_days_default', '90')",
            [],
        ).map_err(error)?;
    }
    if version < LATEST_VERSION || stored == 0 {
        tx.pragma_update(None, "user_version", LATEST_VERSION)
            .map_err(error)?;
    }
    tx.commit().map_err(error)?;

    post_open_outbox_fixups(connection)
}

fn to_v75(tx: &rusqlite::Transaction) -> Result<(), String> {
    // Muted senders: a per-account rule whose new mail sync marks read
    // and archives, and a device-local log of the messages each rule has
    // acted on, so a conversation the user moves back is left alone.
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS sender_rules (
             id TEXT PRIMARY KEY,
             account_id TEXT NOT NULL,
             match_kind TEXT NOT NULL CHECK(match_kind IN ('address', 'domain')),
             match_value TEXT NOT NULL,
             action TEXT NOT NULL CHECK(action IN ('mute')),
             created_at TEXT NOT NULL,
             updated_at TEXT
         );
         CREATE INDEX IF NOT EXISTS sender_rules_by_account ON sender_rules(account_id);
         CREATE TABLE IF NOT EXISTS sender_rule_actions (
             account_id TEXT NOT NULL,
             message_id TEXT NOT NULL,
             rule_id TEXT NOT NULL REFERENCES sender_rules(id) ON DELETE CASCADE,
             acted_at TEXT NOT NULL,
             PRIMARY KEY(account_id, message_id)
         );",
    )
    .map_err(error)?;
    Ok(())
}

fn to_v76(tx: &rusqlite::Transaction) -> Result<(), String> {
    tx.execute_batch("CREATE TABLE signatures(id TEXT PRIMARY KEY, payload TEXT NOT NULL); CREATE TABLE signature_defaults(id TEXT PRIMARY KEY, payload TEXT NOT NULL);").map_err(error)?;
    Ok(())
}

fn to_v77(tx: &rusqlite::Transaction) -> Result<(), String> {
    // Cc and Bcc recipients, so search's `to:` matches them as Gmail's
    // does. Existing mail is filled in from each message's stored payload
    // by the bounded search-reindex queue (`reindex_next_search_batch`).
    tx.execute_batch(
        "ALTER TABLE messages ADD COLUMN cc_bcc_json TEXT NOT NULL DEFAULT '[]';
         INSERT OR IGNORE INTO pending_search_reindex(thread_id)
             SELECT DISTINCT thread_id FROM messages;",
    )
    .map_err(error)?;
    Ok(())
}

fn to_v78(tx: &rusqlite::Transaction) -> Result<(), String> {
    // Inbox previews now decode entity references before collapsing and
    // capping, so padding like `&zwnj;&nbsp;` disappears instead of
    // leaving blank space and a cut-off reference. Queue every thread so
    // the bounded search-reindex batch rebuilds its preview.
    tx.execute_batch(
        "INSERT OR IGNORE INTO pending_search_reindex(thread_id)
             SELECT id FROM threads;",
    )
    .map_err(error)?;
    Ok(())
}

fn to_v79(tx: &rusqlite::Transaction) -> Result<(), String> {
    // Server drafts: each local draft's link to its copy in the account's
    // server drafts, and server copies waiting to be deleted after the
    // draft was sent, discarded, or moved to another account. Device-local,
    // never synced or exported. See docs/server-drafts-design.md.
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS draft_server_links (
             draft_id TEXT PRIMARY KEY,
             account TEXT NOT NULL,
             server_id TEXT,
             pushed_revision INTEGER NOT NULL DEFAULT 0,
             pending_since INTEGER,
             due_at INTEGER,
             state TEXT NOT NULL CHECK(state IN ('pending', 'retrying', 'failed', 'saved')),
             error TEXT,
             attempts INTEGER NOT NULL DEFAULT 0
         );
         CREATE TABLE IF NOT EXISTS draft_server_deletions (
             id INTEGER PRIMARY KEY,
             account TEXT NOT NULL,
             server_id TEXT,
             message_id TEXT NOT NULL,
             due_at INTEGER NOT NULL,
             attempts INTEGER NOT NULL DEFAULT 0
         );",
    )
    .map_err(error)?;
    Ok(())
}

fn to_v80(tx: &rusqlite::Transaction) -> Result<(), String> {
    // Server drafts, pull: the version of the server copy this device last
    // wrote or read, to tell edits made elsewhere from its own, and the
    // server's version held back when both sides changed the draft.
    tx.execute_batch(
        "ALTER TABLE draft_server_links ADD COLUMN server_version TEXT;
         ALTER TABLE draft_server_links ADD COLUMN conflict TEXT;",
    )
    .map_err(error)?;
    Ok(())
}

fn to_v81(tx: &rusqlite::Transaction) -> Result<(), String> {
    // A text/plain alternative missing most of what its HTML sibling says
    // (a stub, an unfilled template, a stale copy) now takes its text from
    // the HTML, and previews lead with the HTML's hidden preheader. Queue
    // every thread so the bounded search-reindex batch re-normalizes its
    // messages and rebuilds its preview.
    tx.execute_batch(
        "INSERT OR IGNORE INTO pending_search_reindex(thread_id)
             SELECT id FROM threads;",
    )
    .map_err(error)?;
    Ok(())
}

fn to_v82(tx: &rusqlite::Transaction) -> Result<(), String> {
    // Cc recipients on their own, so the reader can show who was copied.
    // `cc_bcc_json` stays for search. Existing mail is filled in from each
    // message's stored payload by the bounded search-reindex queue.
    tx.execute_batch(
        "ALTER TABLE messages ADD COLUMN cc_json TEXT NOT NULL DEFAULT '[]';
         INSERT OR IGNORE INTO pending_search_reindex(thread_id)
             SELECT DISTINCT thread_id FROM messages;",
    )
    .map_err(error)?;
    Ok(())
}

fn to_v83(tx: &rusqlite::Transaction) -> Result<(), String> {
    // Calendar accounts keep a chosen order, like mail accounts. Existing
    // accounts keep the order they were listed in: oldest connection first.
    tx.execute_batch(
        "ALTER TABLE calendar_accounts ADD COLUMN sort_order INTEGER NOT NULL DEFAULT 0;
         UPDATE calendar_accounts SET sort_order = (
             SELECT count(*) FROM calendar_accounts AS earlier
             WHERE earlier.connected_at < calendar_accounts.connected_at
                OR (earlier.connected_at = calendar_accounts.connected_at AND earlier.email < calendar_accounts.email)
         );",
    )
    .map_err(error)?;
    Ok(())
}

fn to_v84(tx: &rusqlite::Transaction) -> Result<(), String> {
    // Discarded drafts, held for a while so Undo can bring them back with
    // their attachment files. Device-local, never synced or exported.
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS discarded_drafts (
             id TEXT PRIMARY KEY,
             revision INTEGER NOT NULL,
             payload TEXT NOT NULL,
             discarded_at INTEGER NOT NULL
         );",
    )
    .map_err(error)?;
    Ok(())
}

fn to_v85(tx: &rusqlite::Transaction) -> Result<(), String> {
    // Briefs focus on messages the user hasn't been briefed on: where a
    // saved summary's and saved suggestions' new messages started. And a
    // device-local log of AI requests (metadata only, never email text)
    // for Settings → AI.
    tx.execute_batch(
        "ALTER TABLE threads ADD COLUMN summary_focus_from TEXT;
         ALTER TABLE ai_thread_analyses ADD COLUMN focus_from TEXT;
         CREATE TABLE IF NOT EXISTS ai_activity (
             id INTEGER PRIMARY KEY,
             at TEXT NOT NULL,
             feature TEXT NOT NULL,
             provider TEXT NOT NULL,
             model TEXT NOT NULL,
             subject TEXT,
             message_count INTEGER,
             input_tokens INTEGER NOT NULL,
             output_tokens INTEGER NOT NULL
         );",
    )
    .map_err(error)?;
    Ok(())
}

fn to_v86(tx: &rusqlite::Transaction) -> Result<(), String> {
    // Explicit sender feedback is separate from contact aliases. Keep it
    // after cached messages age out.
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS sender_delivery_patterns (
             id TEXT PRIMARY KEY,
             account_id TEXT NOT NULL,
             requester TEXT NOT NULL,
             sender_email TEXT NOT NULL,
             reply_to TEXT,
             link_origins TEXT NOT NULL,
             authenticated INTEGER NOT NULL,
             source_message_id TEXT NOT NULL,
             confirmed_at TEXT NOT NULL,
             UNIQUE(account_id, requester, sender_email, link_origins)
         );
         CREATE INDEX IF NOT EXISTS sender_delivery_requester ON sender_delivery_patterns(account_id, requester);",
    ).map_err(error)?;
    Ok(())
}

fn to_v87(tx: &rusqlite::Transaction) -> Result<(), String> {
    // Equivalent confirmations on different devices must share an identity
    // so forgetting removes every copy. Preserve all original evidence.
    let rows = {
        let mut statement = tx.prepare("SELECT id, account_id, requester, sender_email, link_origins FROM sender_delivery_patterns").map_err(error)?;
        let rows = statement
            .query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                ))
            })
            .map_err(error)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(error)?
    };
    for (id, account, requester, sender, origins) in rows {
        let stable =
            crate::db::sender_feedback::confirmation_id(&account, &requester, &sender, &origins);
        tx.execute(
            "UPDATE sender_delivery_patterns SET id=?1 WHERE id=?2",
            rusqlite::params![stable, id],
        )
        .map_err(error)?;
    }
    Ok(())
}

fn to_v88(tx: &rusqlite::Transaction) -> Result<(), String> {
    // NULL retains the primary-only default independently of visibility.
    tx.execute_batch("ALTER TABLE calendar_accounts ADD COLUMN availability_calendar_ids TEXT;")
        .map_err(error)?;
    Ok(())
}

fn to_v89(tx: &rusqlite::Transaction) -> Result<(), String> {
    // Previews now end at the earliest quoted header block, skip link
    // lead-ins, divider rules, spelled-out images, HTML comments, and an
    // opening line that repeats the subject, and show the forwarded
    // message under a signature-only forward. Queue every thread so the
    // bounded search-reindex batch rebuilds its preview.
    tx.execute_batch(
        "INSERT OR IGNORE INTO pending_search_reindex(thread_id)
             SELECT id FROM threads;",
    )
    .map_err(error)?;
    Ok(())
}

fn to_v90(tx: &rusqlite::Transaction) -> Result<(), String> {
    // Plain-text parts carrying <br> tags now yield to the HTML part, or
    // have the tags turned into line breaks. Queue every thread so the
    // bounded search-reindex batch rebuilds its preview.
    tx.execute_batch(
        "INSERT OR IGNORE INTO pending_search_reindex(thread_id)
             SELECT id FROM threads;",
    )
    .map_err(error)?;
    Ok(())
}

fn to_v91(tx: &rusqlite::Transaction) -> Result<(), String> {
    tx.execute_batch("CREATE TABLE IF NOT EXISTS conversation_snoozes (
        id TEXT PRIMARY KEY, account_id TEXT NOT NULL, record_json TEXT NOT NULL, pending_apply INTEGER NOT NULL DEFAULT 0, replica_dirty INTEGER NOT NULL DEFAULT 0
    ); CREATE INDEX IF NOT EXISTS conversation_snoozes_account ON conversation_snoozes(account_id);").map_err(error)?;
    Ok(())
}

fn to_v92(tx: &rusqlite::Transaction) -> Result<(), String> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS gmail_sending_identities (
        account_id TEXT PRIMARY KEY REFERENCES accounts(email) ON DELETE CASCADE,
        identities_json TEXT NOT NULL, refreshed_at INTEGER NOT NULL
    );",
    )
    .map_err(error)?;
    Ok(())
}

fn to_v93(tx: &rusqlite::Transaction) -> Result<(), String> {
    tx.execute_batch("CREATE TABLE IF NOT EXISTS system_contact_connection(id INTEGER PRIMARY KEY CHECK(id=1), connection_json TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS system_contact_cache(id TEXT PRIMARY KEY, data_json TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS system_contact_addresses(contact_id TEXT NOT NULL REFERENCES system_contact_cache(id) ON DELETE CASCADE, email TEXT NOT NULL, display_name TEXT, PRIMARY KEY(contact_id,email));
        CREATE INDEX IF NOT EXISTS system_contact_email ON system_contact_addresses(email);").map_err(error)?;
    Ok(())
}

fn to_v94(tx: &rusqlite::Transaction) -> Result<(), String> {
    // Device-local, rebuildable header index. Never a replicated entity.
    tx.execute_batch("CREATE TABLE IF NOT EXISTS co_recipient_addresses (
        message_id TEXT NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
        account_id TEXT NOT NULL, email TEXT NOT NULL, display_name TEXT,
        sender TEXT NOT NULL, sent_at TEXT NOT NULL,
        PRIMARY KEY(message_id,email));
        CREATE INDEX IF NOT EXISTS co_recipient_seed ON co_recipient_addresses(account_id,email,sent_at);
        CREATE INDEX IF NOT EXISTS co_recipient_shared_seed ON co_recipient_addresses(email,sent_at);").map_err(error)?;
    Ok(())
}

fn to_v95(tx: &rusqlite::Transaction) -> Result<(), String> {
    tx.execute_batch("CREATE TABLE IF NOT EXISTS agent_tasks (
        id TEXT PRIMARY KEY, account_id TEXT NOT NULL REFERENCES accounts(email) ON DELETE CASCADE,
        source_thread_id TEXT REFERENCES threads(id) ON DELETE SET NULL,
        linked_task_id TEXT REFERENCES tasks(id) ON DELETE SET NULL,
        record_json TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS agent_runs (
            id TEXT PRIMARY KEY, task_id TEXT NOT NULL REFERENCES agent_tasks(id) ON DELETE CASCADE,
            state TEXT NOT NULL CHECK(state IN ('queued','running','waiting_for_input','paused','completed','failed','cancelled')),
            generation INTEGER NOT NULL, lease_until INTEGER, not_before INTEGER NOT NULL,
            record_json TEXT NOT NULL);
        CREATE INDEX IF NOT EXISTS agent_runnable ON agent_runs(state,not_before,lease_until);
        CREATE UNIQUE INDEX IF NOT EXISTS agent_one_active_run ON agent_runs(task_id)
            WHERE state IN ('queued','running','waiting_for_input','paused');
        CREATE TABLE IF NOT EXISTS agent_turns (
            id INTEGER PRIMARY KEY AUTOINCREMENT, task_id TEXT NOT NULL REFERENCES agent_tasks(id) ON DELETE CASCADE,
            answer_to TEXT, record_json TEXT NOT NULL, UNIQUE(task_id,answer_to));
        CREATE TABLE IF NOT EXISTS agent_steps (
            id TEXT PRIMARY KEY, run_id TEXT NOT NULL REFERENCES agent_runs(id) ON DELETE CASCADE,
            checkpoint INTEGER NOT NULL, generation INTEGER NOT NULL, status TEXT NOT NULL,
            result_json TEXT);
        CREATE TABLE IF NOT EXISTS agent_artifacts (
            id TEXT PRIMARY KEY, task_id TEXT NOT NULL REFERENCES agent_tasks(id) ON DELETE CASCADE,
            version INTEGER NOT NULL, record_json TEXT NOT NULL, UNIQUE(task_id,version));").map_err(error)?;
    Ok(())
}

fn to_v96(tx: &rusqlite::Transaction) -> Result<(), String> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS agent_research (
        task_id TEXT PRIMARY KEY REFERENCES agent_tasks(id) ON DELETE CASCADE,
        expires_at INTEGER, record_json TEXT NOT NULL);
        CREATE INDEX IF NOT EXISTS agent_evidence_expiry ON agent_research(expires_at);",
    )
    .map_err(error)?;
    Ok(())
}

fn to_v97(tx: &rusqlite::Transaction) -> Result<(), String> {
    // Device-local identity reservations outlive locations and body eviction.
    // Multiple candidates retain contradictory evidence instead of overwriting it.
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS imap_message_identities (
        account_id TEXT NOT NULL,
        namespace TEXT NOT NULL,
        external_id TEXT NOT NULL,
        message_id TEXT NOT NULL,
        PRIMARY KEY(account_id, namespace, external_id, message_id)
    ); CREATE INDEX IF NOT EXISTS imap_message_identities_message
        ON imap_message_identities(account_id, message_id, namespace);",
    )
    .map_err(error)?;
    Ok(())
}

fn to_v98(tx: &rusqlite::Transaction) -> Result<(), String> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS imap_label_snapshots (
        account_id TEXT NOT NULL, message_id TEXT NOT NULL, labels_json TEXT NOT NULL,
        PRIMARY KEY(account_id,message_id)
    );",
    )
    .map_err(error)?;
    Ok(())
}

fn to_v99(tx: &rusqlite::Transaction) -> Result<(), String> {
    // Device-local, negotiated protocol support; never exported as settings.
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS imap_server_capabilities (
        account_id TEXT PRIMARY KEY, native_labels INTEGER NOT NULL DEFAULT 0,
        native_labels_seen INTEGER NOT NULL DEFAULT 0
    );",
    )
    .map_err(error)?;
    Ok(())
}

fn to_v100(tx: &rusqlite::Transaction) -> Result<(), String> {
    // Notes are synchronized through the replica. Everything else here is
    // rebuilt from them on this device: the link and search indexes, and
    // when this device last opened each note. `updated_at` and `trashed_at`
    // record when this device saw the change. `sync_bytes` is the note's
    // share of the snapshot; `replica_dirty_fields` lists fields edited while
    // sync was off, which are recorded once it is on.
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS notes (
            id TEXT PRIMARY KEY,
            title TEXT NOT NULL,
            title_key TEXT NOT NULL,
            body TEXT NOT NULL,
            daily_date TEXT,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            trashed INTEGER NOT NULL DEFAULT 0,
            trashed_at TEXT,
            sync_bytes INTEGER NOT NULL,
            replica_dirty_fields TEXT
        );
        CREATE INDEX IF NOT EXISTS notes_by_title_key ON notes(title_key);
        CREATE TABLE IF NOT EXISTS note_links (
            note_id TEXT NOT NULL,
            position INTEGER NOT NULL,
            target_key TEXT NOT NULL,
            target_title TEXT NOT NULL,
            context TEXT NOT NULL,
            PRIMARY KEY(note_id, position)
        );
        CREATE INDEX IF NOT EXISTS note_links_by_target ON note_links(target_key);
        CREATE VIRTUAL TABLE IF NOT EXISTS note_search USING fts5(
            note_id UNINDEXED,
            title,
            body,
            tokenize = 'unicode61 remove_diacritics 2'
        );
        CREATE TABLE IF NOT EXISTS note_visits (
            note_id TEXT PRIMARY KEY,
            visited_at TEXT NOT NULL
        );",
    )
    .map_err(error)?;
    Ok(())
}

fn to_v103(tx: &rusqlite::Transaction) -> Result<(), String> {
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
    crate::db::reconcile_titles(tx).map_err(error)
}

fn to_v101(tx: &rusqlite::Transaction) -> Result<(), String> {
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

fn to_v102(tx: &rusqlite::Transaction) -> Result<(), String> {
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

fn to_v104(tx: &rusqlite::Transaction) -> Result<(), String> {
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
fn to_v105(tx: &rusqlite::Transaction) -> Result<(), String> {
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
fn to_v106(tx: &rusqlite::Transaction) -> Result<(), String> {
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

/// Retain generation provenance with each cached AI result.
fn to_v108(tx: &rusqlite::Transaction) -> Result<(), String> {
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
fn to_v109(tx: &rusqlite::Transaction) -> Result<(), String> {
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
fn to_v110(tx: &rusqlite::Transaction) -> Result<(), String> {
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

/// Earlier migrations use the current note reader while rebuilding indexes.
/// Ensure its new column exists before they read pre-star note rows.
fn ensure_note_starred_column(tx: &rusqlite::Transaction) -> Result<(), String> {
    let exists: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('notes') WHERE name='starred')",
            [],
            |row| row.get(0),
        )
        .map_err(|error| error.to_string())?;
    if !exists {
        tx.execute_batch("ALTER TABLE notes ADD COLUMN starred INTEGER NOT NULL DEFAULT 0;")
            .map_err(|error| error.to_string())?;
    }
    ensure_note_exclude_from_ai_column(tx)?;
    Ok(())
}

fn ensure_note_exclude_from_ai_column(tx: &rusqlite::Transaction) -> Result<(), String> {
    let exists: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('notes') WHERE name='exclude_from_ai')",
            [],
            |row| row.get(0),
        )
        .map_err(|error| error.to_string())?;
    if !exists {
        tx.execute_batch(
            "ALTER TABLE notes ADD COLUMN exclude_from_ai INTEGER NOT NULL DEFAULT 0;",
        )
        .map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// A saved contact can remember which timezone their proposed meeting times
/// are in. Null means "same as mine", which is every existing contact.
fn to_v115(tx: &rusqlite::Transaction) -> Result<(), String> {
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

fn to_v120(tx: &rusqlite::Transaction) -> Result<(), String> {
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

fn to_v144(tx: &rusqlite::Transaction) -> Result<(), String> {
    crate::db::notes::rebuild_search_index(tx).map_err(error)
}

/// Records whether share links can leave the download name out (the
/// provider serves the stored `Content-Disposition`). Existing ready
/// results have no value, so the privacy check runs once more.
fn to_v155(tx: &rusqlite::Transaction) -> Result<(), String> {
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
fn to_v156(tx: &rusqlite::Transaction) -> Result<(), String> {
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
fn to_v157(tx: &rusqlite::Transaction) -> Result<(), String> {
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
fn to_v158(tx: &rusqlite::Transaction) -> Result<(), String> {
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS client_storage (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );",
    )
    .map_err(error)
}

/// The ipfs_rpc sync connector removed. Its transport rows and every
/// per-transport ledger row naming them go; other kinds are untouched.
/// Keychain secrets for removed connectors cannot be reached from a
/// migration and are left in place.
fn to_v154(tx: &rusqlite::Transaction) -> Result<(), String> {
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

/// Filebase with IPNS publishing removed. A Filebase destination and all
/// of its publications go; with an S3 (or no) destination, only
/// publications carrying pins go. The pins column is dropped either way.
/// S3 destinations and their publications are untouched.
fn to_v153(tx: &rusqlite::Transaction) -> Result<(), String> {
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

/// Device-local share links for mail attachments (docs/attachment-share-links-design.md):
/// one uploaded copy per row, its subject file named only in the object's
/// signed download headers. The row records the latest expiry of any link
/// issued for the copy; cleanup deletes the object once that passes and
/// rows are purged 30 days after deletion. `note_attachment` sources are
/// reserved for later; only mail attachments share today. The privacy
/// table holds the last privacy-check result for one destination +
/// credential pair so sharing does not recheck on every link. Neither
/// table replicates or transfers with settings.
fn to_v152(tx: &rusqlite::Transaction) -> Result<(), String> {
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

fn to_v151(tx: &rusqlite::Transaction) -> Result<(), String> {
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

/// A note task's origin (`"ai"` for a task written from an AI-suggested
/// meeting follow-through item, NULL for the user's own), derived from the
/// note body like the rest of the row. Existing rows are filled by the
/// reindex, which also reads legacy tasks nested under a follow-through
/// line as AI-suggested.
fn to_v150(tx: &rusqlite::Transaction) -> Result<(), String> {
    ensure_note_task_origin_column(tx)?;
    reindex_notes(tx)
}

/// `note_tasks.origin` (v150), ensured here too because an upgrade through
/// v106 reindexes notes before v150 runs (see `ensure_note_starred_column`).
fn ensure_note_task_origin_column(tx: &rusqlite::Transaction) -> Result<(), String> {
    let table_exists: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='note_tasks')",
            [],
            |row| row.get(0),
        )
        .map_err(error)?;
    if !table_exists {
        return Ok(());
    }
    let exists: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('note_tasks') WHERE name='origin')",
            [],
            |row| row.get(0),
        )
        .map_err(error)?;
    if !exists {
        tx.execute_batch("ALTER TABLE note_tasks ADD COLUMN origin TEXT")
            .map_err(error)?;
    }
    Ok(())
}

/// The pinned roots managed for each publication. Existing S3 rows have no pins.
fn to_v149(tx: &rusqlite::Transaction) -> Result<(), String> {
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

/// Public copies can outlive a local note. Keep their storage records
/// device-local and independently manageable even after the note is deleted.
fn to_v148(tx: &rusqlite::Transaction) -> Result<(), String> {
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

/// MCP server device-local storage (docs/mcp-server-design.md): settings,
/// connected clients, and activity. Never synced or exported; the activity
/// table holds identifiers and counts only.
fn to_v147(tx: &rusqlite::Transaction) -> Result<(), String> {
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

/// Caches AI commitment-verification verdicts per sent message so each
/// candidate is classified at most once per prompt version.
fn to_v146(tx: &rusqlite::Transaction) -> Result<(), String> {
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

fn to_v145(tx: &rusqlite::Transaction) -> Result<(), String> {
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

/// Adds an indexed normalized `sender_email` column on `messages` so sender
/// familiarity and sender history queries seek directly instead of scanning
/// every message with `instr(lower(sender), ...)`.
fn to_v143(tx: &rusqlite::Transaction) -> Result<(), String> {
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

/// Moves `outbox_messages.raw` out of the main outbox table so summary, due,
/// and schedule-existence queries do not walk past MIME blob overflow pages on
/// historical rows, and indexes `(state, deadline)` and scheduled rows.
fn to_v142(tx: &rusqlite::Transaction) -> Result<(), String> {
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

/// Lets ingestion replace a thread's search row by rowid. `thread_search`
/// keeps `thread_id` UNINDEXED, so `DELETE ... WHERE thread_id = ?` decodes
/// every indexed conversation (bodies included) while the sync holds the
/// writer lock. This maps each indexed thread to its row. Only ingestion and
/// the demo seed insert search rows and both record the mapping; bulk
/// removals still delete by `thread_id`, and cascade from `threads` drops the
/// mapping with its thread.
fn to_v141(tx: &rusqlite::Transaction) -> Result<(), String> {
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

/// The CONDSTORE watermark each synced IMAP mailbox was last reconciled to:
/// its `HIGHESTMODSEQ` and the `UIDVALIDITY` that modseq belongs to. NULL
/// until a CONDSTORE-capable server reports one, which keeps the full flag
/// comparison for every mailbox synced before this version.
fn to_v140(tx: &rusqlite::Transaction) -> Result<(), String> {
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

fn to_v139(tx: &rusqlite::Transaction) -> Result<(), String> {
    tx.execute_batch("DROP TABLE IF EXISTS imap_bodies;")
        .map_err(error)
}

fn to_v138(tx: &rusqlite::Transaction) -> Result<(), String> {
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

fn to_v137(tx: &rusqlite::Transaction) -> Result<(), String> {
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

fn to_v136(tx: &rusqlite::Transaction) -> Result<(), String> {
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

fn to_v135(tx: &rusqlite::Transaction) -> Result<(), String> {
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

fn to_v134(tx: &rusqlite::Transaction) -> Result<(), String> {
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

fn to_v133(tx: &rusqlite::Transaction) -> Result<(), String> {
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

fn to_v132(tx: &rusqlite::Transaction) -> Result<(), String> {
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

fn to_v131(tx: &rusqlite::Transaction) -> Result<(), String> {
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

fn to_v130(tx: &rusqlite::Transaction) -> Result<(), String> {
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

fn to_v129(tx: &rusqlite::Transaction) -> Result<(), String> {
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

fn to_v128(tx: &rusqlite::Transaction) -> Result<(), String> {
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

fn to_v127(tx: &rusqlite::Transaction) -> Result<(), String> {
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

fn to_v126(tx: &rusqlite::Transaction) -> Result<(), String> {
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

fn to_v125(tx: &rusqlite::Transaction) -> Result<(), String> {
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

fn to_v124(tx: &rusqlite::Transaction) -> Result<(), String> {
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

fn to_v123(tx: &rusqlite::Transaction) -> Result<(), String> {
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

fn to_v122(tx: &rusqlite::Transaction) -> Result<(), String> {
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

fn to_v121(tx: &rusqlite::Transaction) -> Result<(), String> {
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

fn to_v119(tx: &rusqlite::Transaction) -> Result<(), String> {
    ensure_note_exclude_from_ai_column(tx)
}

fn to_v118(tx: &rusqlite::Transaction) -> Result<(), String> {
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

fn to_v117(tx: &rusqlite::Transaction) -> Result<(), String> {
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

fn to_v116(tx: &rusqlite::Transaction) -> Result<(), String> {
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

fn to_v114(tx: &rusqlite::Transaction) -> Result<(), String> {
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

fn to_v113(tx: &rusqlite::Transaction) -> Result<(), String> {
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

fn to_v112(tx: &rusqlite::Transaction) -> Result<(), String> {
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

fn to_v111(tx: &rusqlite::Transaction) -> Result<(), String> {
    ensure_note_starred_column(tx)?;
    tx.execute_batch("CREATE INDEX IF NOT EXISTS notes_starred ON notes(starred, trashed);")
        .map_err(error)
}

/// A `[[link]]`'s backlink context is the line as text rather than its
/// Markdown, so rows written before then are rebuilt.
fn to_v107(tx: &rusqlite::Transaction) -> Result<(), String> {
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

/// Rebuilds every note's derived task and link rows from its stored text,
/// without editing a note or publishing a change.
fn reindex_notes(tx: &rusqlite::Transaction) -> Result<(), String> {
    ensure_note_starred_column(tx)?;
    ensure_note_task_origin_column(tx)?;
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
        crate::db::note_entities::index(tx, &note).map_err(error)?;
    }
    Ok(())
}

/// Outbox reconciliation that runs on every open, independent of schema
/// version: a send interrupted mid-flight is marked uncertain, an undo window
/// is re-armed briefly, and an overdue scheduled send is surfaced.
fn post_open_outbox_fixups(connection: &Connection) -> Result<(), String> {
    connection.execute("UPDATE outbox_messages SET state='uncertain', error='Application stopped during delivery. Check sent mail before sending again.' WHERE state='sending'", []).map_err(error)?;
    connection
        .execute(
            "UPDATE outbox_messages SET deadline=?1 WHERE state='undo_pending'",
            [Utc::now().timestamp_millis() + 10_000],
        )
        .map_err(error)?;
    connection
        .execute(
            "UPDATE outbox_messages SET state='overdue' WHERE state='scheduled' AND deadline<?1",
            [Utc::now().timestamp_millis()],
        )
        .map_err(error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use rusqlite::Connection;

    /// The exact `sqlite_master` object set a fully-migrated v74 database must
    /// have, captured from a real 0->74 run of `migrate()`. The new
    /// `INITIAL_SCHEMA` baseline must reproduce this set exactly, including the
    /// FTS5 shadow tables that `CREATE VIRTUAL TABLE thread_search` creates.
    const EXPECTED_V74_OBJECTS: &[&str] = &[
        "index:account_labels_by_name",
        "index:contact_group_members_contact",
        "index:contact_interactions_account_email_time",
        "index:contact_interactions_email_time",
        "index:contact_interactions_thread",
        "index:contacts_favorite_updated",
        "index:file_attachments_by_name",
        "index:goals_account_period",
        "index:imap_change_journal_by_generation",
        "index:imap_locations_by_message",
        "index:imap_mailbox_sync_state_by_attempt",
        "index:imap_message_tokens_by_message",
        "index:imap_message_tokens_by_token",
        "index:imap_search_pins_by_account",
        "index:imap_thread_aliases_by_survivor",
        "index:imap_threads_by_thread",
        "index:messages_by_thread",
        "index:messages_file_order",
        "index:mutations_pending",
        "index:outbox_sent_copy_due",
        "index:quarantined_messages_account_time",
        "index:replicated_sync_invitation_redemptions_invitation",
        "index:tasks_account_status",
        "index:tasks_goal",
        "index:tasks_status_due",
        "index:tasks_thread",
        "index:threads_account_mailbox_order",
        "index:threads_account_provider_unique",
        "index:threads_inbox_order",
        "index:threads_mailbox_order",
        "index:threads_trashed",
        "index:triage_events_account_sender",
        "index:triage_events_account_time",
        "index:unsubscribe_requests_message",
        "table:account_labels",
        "table:accounts",
        "table:ai_thread_analyses",
        "table:ai_usage",
        "table:calendar_accounts",
        "table:calendar_selections",
        "table:compose_settings",
        "table:contact_addresses",
        "table:contact_group_members",
        "table:contact_groups",
        "table:contact_interactions",
        "table:contact_suggestion_suppressions",
        "table:contacts",
        "table:drafts",
        "table:file_attachments",
        "table:file_stars",
        "table:goals",
        "table:imap_account_settings",
        "table:imap_change_journal",
        "table:imap_copy_intents",
        "table:imap_hot_threads",
        "table:imap_locations",
        "table:imap_mailbox_sync_state",
        "table:imap_mailboxes",
        "table:imap_message_tokens",
        "table:imap_search_pins",
        "table:imap_sent_copy_detection",
        "table:imap_sync_state",
        "table:imap_thread_aliases",
        "table:imap_threads",
        "table:message_metadata",
        "table:messages",
        "table:mutations",
        "table:outbox_messages",
        "table:pending_entity_materializations",
        "table:pending_search_reindex",
        "table:pinned_contacts",
        "table:quarantined_messages",
        "table:replicated_sync_enrollment_requests",
        "table:replicated_sync_invitation_redemptions",
        "table:replicated_sync_invitations",
        "table:scheduled_send_summaries",
        "table:snippets",
        "table:split_inboxes",
        "table:sync_context",
        "table:sync_control_objects_seen",
        "table:sync_deliveries",
        "table:sync_device_labels",
        "table:sync_devices",
        "table:sync_epoch_history",
        "table:sync_head_publications",
        "table:sync_local_state",
        "table:sync_notices",
        "table:sync_objects",
        "table:sync_pending_keychain_cleanup",
        "table:sync_recovery",
        "table:sync_recovery_threads",
        "table:sync_remote_states",
        "table:sync_retired_objects",
        "table:sync_spaces",
        "table:sync_state",
        "table:sync_transports",
        "table:sync_values",
        "table:synced_preferences",
        "table:tasks",
        "table:thread_search",
        "table:thread_search_config",
        "table:thread_search_content",
        "table:thread_search_data",
        "table:thread_search_docsize",
        "table:thread_search_idx",
        "table:threads",
        "table:triage_events",
        "table:unsubscribe_requests",
        "trigger:files_after_message_insert",
        "trigger:files_after_message_update",
        "trigger:imap_search_pins_follow_location",
    ];

    /// Every explicit object (type:name) in `sqlite_master`, excluding
    /// SQLite's internal `sqlite_*` autoindex rows (which have NULL sql).
    fn schema_objects(connection: &Connection) -> Vec<String> {
        let mut statement = connection
            .prepare(
                "SELECT type || ':' || name FROM sqlite_master \
                 WHERE sql IS NOT NULL AND name NOT LIKE 'sqlite_%' \
                 ORDER BY type, name",
            )
            .unwrap();
        let mut rows: Vec<String> = statement
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        rows.sort();
        rows
    }

    #[test]
    fn fresh_initial_schema_is_born_at_the_v74_baseline() {
        // INITIAL_SCHEMA builds the fully-migrated v74 shape but intentionally
        // leaves user_version at 0 (stamping on every open would clobber an
        // older database). The baseline version is reached by migrate(), which
        // stamps a fresh (version-0) database to LATEST_VERSION without walking
        // the historical chain — exactly how production opens a new database.
        let mut connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(crate::schema::INITIAL_SCHEMA)
            .unwrap();
        assert_eq!(
            connection
                .query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))
                .unwrap(),
            0,
            "INITIAL_SCHEMA must not self-stamp a version"
        );
        super::migrate(&mut connection).unwrap();
        assert_eq!(
            connection
                .query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))
                .unwrap(),
            super::LATEST_VERSION,
            "migrate() must stamp a fresh database to the current baseline"
        );
    }

    #[test]
    fn retention_default_preserves_existing_installations_and_choices() {
        use rusqlite::OptionalExtension;

        for version in [super::BASELINE_VERSION, super::LATEST_VERSION] {
            for choice in [None, Some(30), Some(90), Some(365)] {
                let mut connection = Connection::open_in_memory().unwrap();
                connection.execute_batch(super::INITIAL_SCHEMA).unwrap();
                if version == super::LATEST_VERSION {
                    super::migrate(&mut connection).unwrap();
                    connection
                        .execute(
                            "DELETE FROM compose_settings WHERE key='retention_days_default'",
                            [],
                        )
                        .unwrap();
                } else {
                    connection
                        .pragma_update(None, "user_version", version)
                        .unwrap();
                }
                if let Some(days) = choice {
                    connection
                        .execute(
                            "INSERT INTO compose_settings(key, value) VALUES ('retention_days', ?1)",
                            [days.to_string()],
                        )
                        .unwrap();
                }

                // An upgrade and subsequent opens must preserve both finite
                // choices and the absence that historically means Forever.
                for _ in 0..2 {
                    super::migrate(&mut connection).unwrap();
                    let chosen: Option<String> = connection
                        .query_row(
                            "SELECT value FROM compose_settings WHERE key='retention_days'",
                            [],
                            |row| row.get(0),
                        )
                        .optional()
                        .unwrap();
                    assert_eq!(chosen, choice.map(|days| days.to_string()));
                    let defaults: i64 = connection
                        .query_row(
                            "SELECT COUNT(*) FROM compose_settings WHERE key='retention_days_default'",
                            [],
                            |row| row.get(0),
                        )
                        .unwrap();
                    assert_eq!(
                        defaults, 0,
                        "existing v{version} must not acquire a new default"
                    );
                }
            }
        }
    }

    #[test]
    fn fresh_initial_schema_matches_the_fully_migrated_object_set() {
        // The new baseline must reproduce EXACTLY the sqlite_master object set
        // a 0->74 migration produced (captured in EXPECTED_V74_OBJECTS from a
        // real dump). This is the regression guard for the schema squash: any
        // drift between INITIAL_SCHEMA and the historical chain fails here.
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(crate::schema::INITIAL_SCHEMA)
            .unwrap();
        let actual = schema_objects(&connection);
        let expected: Vec<String> = EXPECTED_V74_OBJECTS.iter().map(|s| s.to_string()).collect();
        assert_eq!(
            actual, expected,
            "fresh INITIAL_SCHEMA object set drifted from the fully-migrated v74 schema"
        );
    }

    /// Objects each migration above the v74 baseline adds, in `schema_objects` form.
    const ABOVE_BASELINE_OBJECTS: &[&str] = &[
        "table:thread_search_rows",
        "table:split_inbox_label_bindings",
        "table:imap_gmail_message_threads",
        "table:imap_gmail_threads",
        "table:imap_label_bindings",
        "table:imap_label_edits",
        "table:note_tasks",
        "table:note_entity_links",
        "index:note_entity_link_targets",
        "index:note_entity_link_series",
        "table:note_index_warnings",
        "table:note_event_cache",
        "table:imap_label_snapshots",
        "table:imap_server_capabilities",
        "table:imap_message_identities",
        "index:imap_message_identities_message",
        "table:inbox_agent_configs",
        "table:inbox_agent_runs",
        "index:inbox_agent_runs_runnable",
        "index:inbox_agent_runs_finished",
        "table:inbox_agent_run_usage",
        "table:inbox_agent_proposals",
        "index:inbox_agent_proposals_state",
        "index:inbox_agent_proposals_thread",
        "index:inbox_agent_proposals_unique_active",
        "table:co_recipient_addresses",
        "index:co_recipient_seed",
        "index:co_recipient_shared_seed",
        "index:sender_rules_by_account",
        "table:sender_rule_actions",
        "table:sender_rules",
        "table:signatures",
        "table:signature_defaults",
        "table:draft_server_links",
        "table:draft_server_deletions",
        "table:discarded_drafts",
        "table:ai_activity",
        "table:ai_result_provenance",
        "table:plan_save_receipts",
        "index:plan_save_receipts_created",
        "table:sender_delivery_patterns",
        "index:sender_delivery_requester",
        "table:conversation_snoozes",
        "table:gmail_sending_identities",
        "table:system_contact_connection",
        "table:system_contact_cache",
        "table:system_contact_addresses",
        "index:system_contact_email",
        "index:conversation_snoozes_account",
        "table:notes",
        "index:notes_by_title_key",
        "index:notes_starred",
        "table:note_links",
        "index:note_links_by_target",
        "table:note_search",
        "table:note_search_config",
        "table:note_search_content",
        "table:note_search_data",
        "table:note_search_docsize",
        "table:note_search_idx",
        "table:note_visits",
        "table:note_attachments",
        "index:note_attachments_by_note",
        "table:note_attachment_data",
        "table:note_attachment_objects",
        "table:operation_receipts",
        "index:operation_receipts_by_time",
        "table:draft_handoffs",
        "index:draft_handoffs_by_time",
        "table:meeting_recordings",
        "index:meeting_recordings_by_event",
        "table:meeting_recording_tracks",
        "table:meeting_recording_segments",
        "table:meeting_recording_settings",
        "table:offered_time_holds",
        "index:offered_time_holds_by_thread",
        "table:google_oauth_clients",
        "table:org_subscriptions",
        "table:managed_org_channels",
        "table:organizations",
        "table:mail_account_organizations",
        "index:mail_account_organizations_by_org",
        "table:outbox_raw",
        "index:outbox_due",
        "index:outbox_scheduled",
        "index:messages_sender_email",
        "table:promise_verifications",
        "table:mcp_settings",
        "table:mcp_clients",
        "index:mcp_clients_by_last_seen",
        "table:mcp_activity",
        "index:mcp_activity_by_time",
        "table:note_publications",
        "table:note_publishing_destination",
        "table:sender_message_confirmations",
        "index:sender_message_confirmations_by_message",
        "table:shared_attachment_links",
        "index:shared_attachment_links_by_source",
        "index:shared_attachment_links_by_expiry",
        "index:shared_attachment_links_by_deleted",
        "table:attachment_sharing_privacy",
        "table:client_storage",
    ];

    #[test]
    fn migrate_adds_only_the_versions_above_the_baseline_and_is_idempotent() {
        // A fresh database is born at the baseline and runs every migration
        // above it; opening it again changes nothing.
        let mut connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(crate::schema::INITIAL_SCHEMA)
            .unwrap();
        let before = schema_objects(&connection);
        super::migrate(&mut connection).unwrap();
        let after = schema_objects(&connection);
        let mut expected = before.clone();
        expected.extend(
            ABOVE_BASELINE_OBJECTS
                .iter()
                .map(|object| object.to_string()),
        );
        expected.sort();
        assert_eq!(
            after, expected,
            "migrate() must add exactly the post-baseline objects"
        );
        super::migrate(&mut connection).unwrap();
        assert_eq!(
            schema_objects(&connection),
            after,
            "a second migrate() must not alter the schema"
        );
        assert_eq!(
            connection
                .query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))
                .unwrap(),
            super::LATEST_VERSION
        );
    }

    #[test]
    fn v96_identity_mapping_upgrade_keeps_existing_account_and_location_ids() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(super::INITIAL_SCHEMA).unwrap();
        super::migrate(&mut connection).unwrap();
        connection
            .execute_batch(
                "DROP TABLE imap_message_identities;
            PRAGMA user_version=96;
            INSERT INTO accounts(email,color,status,sort_order,connected_at,provider)
                VALUES('me@example.com','#000000','connected',0,'now','imap');
            INSERT INTO imap_locations(account_id,mailbox,uidvalidity,uid,message_id,flags_json)
                VALUES('me@example.com','INBOX',1,7,'existing-id','[]');",
            )
            .unwrap();
        super::migrate(&mut connection).unwrap();
        let id: String = connection
            .query_row(
                "SELECT message_id FROM imap_locations WHERE uid=7",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(id, "existing-id");
        let count: i64 = connection
            .query_row("SELECT COUNT(*) FROM imap_message_identities", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(
            count, 0,
            "do not infer authoritative IDs from legacy headers"
        );
        connection.execute("INSERT INTO imap_message_identities VALUES('me@example.com','gmail-message-id','7b','existing-id')", []).unwrap();
        super::migrate(&mut connection).unwrap();
        assert_eq!(
            connection
                .query_row("SELECT message_id FROM imap_message_identities", [], |r| {
                    r.get::<_, String>(0)
                })
                .unwrap(),
            "existing-id"
        );
    }

    #[test]
    fn v97_adds_label_snapshots_without_rekeying_or_erasing_cached_mail() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(super::INITIAL_SCHEMA).unwrap();
        super::migrate(&mut connection).unwrap();
        connection.execute_batch("DROP TABLE imap_label_snapshots; PRAGMA user_version=97;
            CREATE TABLE imap_bodies(account_id TEXT,message_id TEXT,raw BLOB,size INTEGER,fetched_at INTEGER);
            INSERT INTO imap_message_identities VALUES('me@example.com','gmail-message-id','7b','stable-message');
            INSERT INTO imap_bodies VALUES('me@example.com','stable-message',x'616263',3,1);").unwrap();
        // Exercise v98 itself. The production upgrade's later v139 step
        // relocates the raw body to the separate cache.
        let tx = connection.transaction().unwrap();
        super::to_v98(&tx).unwrap();
        tx.commit().unwrap();
        assert_eq!(
            connection
                .query_row(
                    "SELECT message_id FROM imap_message_identities",
                    [],
                    |row| row.get::<_, String>(0)
                )
                .unwrap(),
            "stable-message"
        );
        assert_eq!(
            connection
                .query_row("SELECT raw FROM imap_bodies", [], |row| row
                    .get::<_, Vec<u8>>(0))
                .unwrap(),
            b"abc"
        );
        assert_eq!(
            connection
                .query_row("SELECT COUNT(*) FROM imap_label_snapshots", [], |row| row
                    .get::<_, i64>(
                    0
                ))
                .unwrap(),
            0
        );
        connection
            .execute(
                "INSERT INTO imap_label_snapshots VALUES('me@example.com','stable-message','[]')",
                [],
            )
            .unwrap();
        super::migrate(&mut connection).unwrap();
        assert_eq!(
            connection
                .query_row("SELECT labels_json FROM imap_label_snapshots", [], |row| {
                    row.get::<_, String>(0)
                })
                .unwrap(),
            "[]"
        );
    }

    #[test]
    fn v98_adds_local_native_capability_without_changing_membership_or_identity() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(super::INITIAL_SCHEMA).unwrap();
        super::migrate(&mut connection).unwrap();
        connection.execute_batch("DROP TABLE imap_server_capabilities; PRAGMA user_version=98;
            INSERT INTO imap_message_identities VALUES('me@example.com','gmail-message-id','7b','stable');
            INSERT INTO imap_label_snapshots VALUES('me@example.com','stable','[\"Project\"]');").unwrap();
        super::migrate(&mut connection).unwrap();
        assert_eq!(
            connection
                .query_row("SELECT COUNT(*) FROM imap_server_capabilities", [], |row| {
                    row.get::<_, i64>(0)
                })
                .unwrap(),
            0
        );
        assert_eq!(
            connection
                .query_row(
                    "SELECT message_id FROM imap_message_identities",
                    [],
                    |row| row.get::<_, String>(0)
                )
                .unwrap(),
            "stable"
        );
        assert_eq!(
            connection
                .query_row("SELECT labels_json FROM imap_label_snapshots", [], |row| {
                    row.get::<_, String>(0)
                })
                .unwrap(),
            "[\"Project\"]"
        );
        super::migrate(&mut connection).unwrap();
    }

    #[test]
    fn v109_adds_empty_local_receipt_and_handoff_tables_and_keeps_earlier_data() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(super::INITIAL_SCHEMA).unwrap();
        super::migrate(&mut connection).unwrap();
        connection
            .execute_batch(
                "DROP TABLE operation_receipts; DROP TABLE draft_handoffs; PRAGMA user_version=108;
                 INSERT INTO snippets(id, name, body, created_at) VALUES('s','Hi','Hello','2026-01-01T00:00:00Z');
                 INSERT INTO drafts VALUES('d1', 1, '{}');",
            )
            .unwrap();
        super::migrate(&mut connection).unwrap();
        for table in ["operation_receipts", "draft_handoffs"] {
            let count: i64 = connection
                .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                    row.get(0)
                })
                .unwrap();
            assert_eq!(count, 0, "{table}");
        }
        let kept: (String, i64) = connection
            .query_row(
                "SELECT (SELECT body FROM snippets WHERE id='s'), (SELECT COUNT(*) FROM drafts)",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(kept, ("Hello".to_string(), 1));
        let version: i64 = connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, super::LATEST_VERSION);
        // Running it again changes nothing.
        super::migrate(&mut connection).unwrap();
    }

    #[test]
    fn v155_keeps_a_ready_privacy_check_without_a_link_name_so_it_rechecks() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(super::INITIAL_SCHEMA).unwrap();
        super::migrate(&mut connection).unwrap();
        connection
            .execute_batch(
                "ALTER TABLE attachment_sharing_privacy DROP COLUMN link_download_name;
             PRAGMA user_version=154;
             INSERT INTO attachment_sharing_privacy VALUES
                 (1, '{}', 'cred', 'fp', 'ready', NULL, '2026-12-01T00:00:00Z');",
            )
            .unwrap();
        super::migrate(&mut connection).unwrap();
        let row: (String, Option<String>) = connection
            .query_row(
                "SELECT state, link_download_name FROM attachment_sharing_privacy",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(row, ("ready".into(), None));
        assert!(connection
            .execute(
                "UPDATE attachment_sharing_privacy SET link_download_name = 'short'",
                [],
            )
            .is_err());
    }

    #[test]
    fn v156_adds_group_style_columns_and_keeps_existing_groups_unstyled() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(super::INITIAL_SCHEMA).unwrap();
        super::migrate(&mut connection).unwrap();
        connection
            .execute_batch(
                "ALTER TABLE contact_groups DROP COLUMN color;
             ALTER TABLE contact_groups DROP COLUMN icon;
             PRAGMA user_version=155;
             INSERT INTO contact_groups(id,name,created_at,updated_at)
                 VALUES('group-1','Board','2026-12-01T00:00:00Z','2026-12-01T00:00:00Z');",
            )
            .unwrap();
        super::migrate(&mut connection).unwrap();
        let row: (String, Option<String>, Option<String>) = connection
            .query_row(
                "SELECT name, color, icon FROM contact_groups WHERE id='group-1'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(row, ("Board".into(), None, None));
        let version: i64 = connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, super::LATEST_VERSION);
        // Running it again changes nothing.
        super::migrate(&mut connection).unwrap();
    }

    #[test]
    fn v153_removes_filebase_destination_and_all_its_publications() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(super::INITIAL_SCHEMA).unwrap();
        super::migrate(&mut connection).unwrap();
        connection
            .execute_batch(
                "ALTER TABLE note_publications ADD COLUMN filebase_pins TEXT NOT NULL DEFAULT '[]';
             PRAGMA user_version=152;
             INSERT INTO note_publishing_destination VALUES
                 (1, '{\"provider\":\"filebase\",\"publicBaseUrl\":\"https://pins.example.org\"}', 'cred');
             INSERT INTO note_publications VALUES
                 ('pinned', 'page-pinned', 'https://pins.example.org/key/index.html', 'Recipe', '2030-01-01', '[\"bafyone\"]'),
                 ('plain', 'page-plain', 'https://pins.example.org/other/index.html', 'Other', '2030-01-01', '[]');",
            )
            .unwrap();
        super::migrate(&mut connection).unwrap();
        let destinations: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM note_publishing_destination",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let publications: i64 = connection
            .query_row("SELECT COUNT(*) FROM note_publications", [], |row| {
                row.get(0)
            })
            .unwrap();
        let pins_column: bool = connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('note_publications') WHERE name='filebase_pins')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(destinations, 0);
        assert_eq!(publications, 0);
        assert!(!pins_column);
        let version: i64 = connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, super::LATEST_VERSION);
        // Running it again changes nothing.
        super::migrate(&mut connection).unwrap();
    }

    #[test]
    fn v153_keeps_s3_destination_and_publications_without_pins() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(super::INITIAL_SCHEMA).unwrap();
        super::migrate(&mut connection).unwrap();
        connection
            .execute_batch(
                "ALTER TABLE note_publications ADD COLUMN filebase_pins TEXT NOT NULL DEFAULT '[]';
             PRAGMA user_version=152;
             INSERT INTO note_publishing_destination VALUES
                 (1, '{\"storage\":{\"endpoint\":\"https://example.org\",\"region\":\"auto\",\"bucket\":\"public-pages\",\"prefix\":\"notes\",\"pathStyle\":true},\"publicBaseUrl\":\"https://notes.example.org\"}', 'cred');
             INSERT INTO note_publications VALUES
                 ('s3-note', 'page-s3', 'https://notes.example.org/page-s3.html', 'Recipe', '2030-01-01', '[]'),
                 ('pinned-note', 'page-pinned', 'https://pins.example.org/key/index.html', 'Other', '2030-01-01', '[\"bafyone\"]');",
            )
            .unwrap();
        super::migrate(&mut connection).unwrap();
        let destinations: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM note_publishing_destination",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(destinations, 1);
        let kept: (String, String) = connection
            .query_row(
                "SELECT url, title FROM note_publications WHERE note_id = 's3-note'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(
            kept,
            (
                "https://notes.example.org/page-s3.html".into(),
                "Recipe".into()
            )
        );
        let publications: i64 = connection
            .query_row("SELECT COUNT(*) FROM note_publications", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(publications, 1);
        let pins_column: bool = connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('note_publications') WHERE name='filebase_pins')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(!pins_column);
        super::migrate(&mut connection).unwrap();
    }

    #[test]
    fn v154_removes_ipfs_rpc_transports_and_their_ledger_rows() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(super::INITIAL_SCHEMA).unwrap();
        super::migrate(&mut connection).unwrap();
        connection
            .execute_batch(
                "PRAGMA user_version=153;
             INSERT INTO sync_transports(instance_id, kind, enabled) VALUES
                 ('ipfs-1', 'ipfs_rpc', 1),
                 ('s3-1', 's3', 1),
                 ('folder-1', 'folder', 1);
             INSERT INTO sync_deliveries(cid, transport_instance_id, state, attempts) VALUES
                 ('c-ipfs', 'ipfs-1', 'pending', 0),
                 ('c-s3', 's3-1', 'delivered', 1),
                 ('c-folder', 'folder-1', 'failed', 2);
             INSERT INTO sync_head_publications(transport_instance_id, head_content, published_at_ms) VALUES
                 ('ipfs-1', 'head-ipfs', 1),
                 ('s3-1', 'head-s3', 2);
             INSERT INTO sync_retired_objects(cid, transport_instance_id, state_sequence) VALUES
                 ('c-ipfs', 'ipfs-1', 1),
                 ('c-folder', 'folder-1', 3);",
            )
            .unwrap();
        super::migrate(&mut connection).unwrap();
        let remaining: Vec<String> = {
            let mut statement = connection
                .prepare(
                    "SELECT instance_id || ':' || kind FROM sync_transports ORDER BY instance_id",
                )
                .unwrap();
            statement
                .query_map([], |row| row.get(0))
                .unwrap()
                .collect::<Result<Vec<String>, _>>()
                .unwrap()
        };
        assert_eq!(remaining, ["folder-1:folder", "s3-1:s3"]);
        for table in [
            "sync_deliveries",
            "sync_head_publications",
            "sync_retired_objects",
        ] {
            let leaked: i64 = connection
                .query_row(
                    &format!("SELECT COUNT(*) FROM {table} WHERE transport_instance_id='ipfs-1'"),
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(leaked, 0, "{table}");
        }
        let kept: (i64, i64, i64) = connection
            .query_row(
                "SELECT (SELECT COUNT(*) FROM sync_deliveries WHERE transport_instance_id='s3-1'),
                        (SELECT COUNT(*) FROM sync_head_publications WHERE transport_instance_id='s3-1'),
                        (SELECT COUNT(*) FROM sync_retired_objects WHERE transport_instance_id='folder-1')",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(kept, (1, 1, 1));
        let version: i64 = connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, super::LATEST_VERSION);
        // Running it again changes nothing.
        super::migrate(&mut connection).unwrap();
        let transports: i64 = connection
            .query_row("SELECT COUNT(*) FROM sync_transports", [], |row| row.get(0))
            .unwrap();
        assert_eq!(transports, 2);
    }

    #[test]
    fn v147_adds_empty_mcp_tables_and_keeps_earlier_data() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(super::INITIAL_SCHEMA).unwrap();
        super::migrate(&mut connection).unwrap();
        connection
            .execute_batch(
                "DROP TABLE mcp_settings; DROP TABLE mcp_clients; DROP TABLE mcp_activity; PRAGMA user_version=146;
                 INSERT INTO snippets(id, name, body, created_at) VALUES('s','Hi','Hello','2026-01-01T00:00:00Z');
                 INSERT INTO drafts VALUES('d1', 1, '{}');",
            )
            .unwrap();
        super::migrate(&mut connection).unwrap();
        for table in ["mcp_settings", "mcp_clients", "mcp_activity"] {
            let count: i64 = connection
                .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                    row.get(0)
                })
                .unwrap();
            assert_eq!(count, 0, "{table}");
        }
        let kept: (String, i64) = connection
            .query_row(
                "SELECT (SELECT body FROM snippets WHERE id='s'), (SELECT COUNT(*) FROM drafts)",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(kept, ("Hello".to_string(), 1));
        // The activity and client tables carry their constraints.
        let index: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='index' AND name='mcp_activity_by_time'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(index, 1);
        let version: i64 = connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, super::LATEST_VERSION);
        // Running it again changes nothing.
        super::migrate(&mut connection).unwrap();
    }

    #[test]
    fn v129_rebuilds_agent_proposals_to_accept_sender_hygiene_and_keeps_rows() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(super::INITIAL_SCHEMA).unwrap();
        super::migrate(&mut connection).unwrap();
        connection
            .execute_batch(
                "INSERT INTO accounts(email, color, status, sort_order, connected_at, provider) VALUES('me@example.com','#000','connected',0,'2026-01-01T00:00:00Z','gmail');
                 INSERT INTO threads(id, provider_thread_id, subject, snippet, participants_json, last_message_at, labels_json, account_id)
                     VALUES('t129','t129','Hi','','[]','2026-11-01T00:00:00Z','[]','me@example.com');
                 INSERT INTO inbox_agent_proposals(id, agent_id, account_id, thread_id, thread_revision, kind, state, headline, reason, payload_json, evidence_json, created_at, updated_at)
                     VALUES('p129','stale_reads','me@example.com','t129','2026-11-01T00:00:00Z','archive_with_summary','pending','H','R','{}','[]',1,1);
                 PRAGMA user_version=128;",
            )
            .unwrap();
        super::migrate(&mut connection).unwrap();
        let (kind, headline): (String, String) = connection
            .query_row(
                "SELECT kind, headline FROM inbox_agent_proposals WHERE id='p129'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(
            (kind.as_str(), headline.as_str()),
            ("archive_with_summary", "H")
        );
        connection
            .execute(
                "INSERT INTO inbox_agent_proposals(id, agent_id, account_id, thread_id, thread_revision, kind, state, headline, reason, payload_json, evidence_json, created_at, updated_at)
                 VALUES('p2','sender_hygiene','me@example.com','t129','2026-11-01T00:00:00Z','sender_hygiene','pending','H','R','{}','[]',1,1)",
                [],
            )
            .unwrap();
        for index in [
            "inbox_agent_proposals_state",
            "inbox_agent_proposals_thread",
            "inbox_agent_proposals_unique_active",
        ] {
            let exists: bool = connection
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='index' AND name=?1)",
                    [index],
                    |r| r.get(0),
                )
                .unwrap();
            assert!(exists, "{index}");
        }
        super::migrate(&mut connection).unwrap();
    }

    #[test]
    fn v137_keeps_existing_managed_subscribed_and_static_organizations() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(super::INITIAL_SCHEMA).unwrap();
        super::migrate(&mut connection).unwrap();
        connection.execute_batch(
            "DROP TABLE mail_account_organizations;
             DROP TABLE organizations;
             ALTER TABLE org_subscriptions DROP COLUMN logo_png;
             INSERT INTO managed_org_channels(org_id, org_name, verify_key_hex, sources_json, created_at)
                 VALUES ('managed', 'Managed team', 'key', '[]', '2026-11-29');
             INSERT INTO org_subscriptions(org_id, org_name, verify_key_hex, sources_json, created_at)
                 VALUES ('joined', 'Joined team', 'key', '[]', '2026-11-29');
             INSERT INTO google_oauth_clients(client_id, display_name, created_at, org_id)
                 VALUES ('example.apps.googleusercontent.com', 'Static team', '2026-11-29', 'static');
             PRAGMA user_version=136;",
        ).unwrap();
        super::migrate(&mut connection).unwrap();

        let rows = connection
            .prepare("SELECT org_id, org_name FROM organizations ORDER BY org_id")
            .unwrap()
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(
            rows,
            vec![
                ("joined".to_owned(), "Joined team".to_owned()),
                ("managed".to_owned(), "Managed team".to_owned()),
                ("static".to_owned(), "Static team".to_owned()),
            ]
        );
        let logo: Option<Vec<u8>> = connection
            .query_row(
                "SELECT logo_png FROM org_subscriptions WHERE org_id = 'joined'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(logo, None);
    }

    #[test]
    fn v136_adds_org_channels_tables_and_oauth_client_org_id_while_keeping_rows() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(super::INITIAL_SCHEMA).unwrap();
        super::migrate(&mut connection).unwrap();
        connection
            .execute_batch(
                "DROP TABLE org_subscriptions;
                 DROP TABLE managed_org_channels;
                 ALTER TABLE google_oauth_clients DROP COLUMN org_id;
                 INSERT INTO google_oauth_clients(client_id, display_name, project_id, created_at)
                     VALUES('c1.apps.googleusercontent.com', 'Acme', 'proj', '2026-11-29T00:00:00Z');
                 PRAGMA user_version=135;",
            )
            .unwrap();
        super::migrate(&mut connection).unwrap();

        let org_id: Option<String> = connection
            .query_row(
                "SELECT org_id FROM google_oauth_clients WHERE client_id='c1.apps.googleusercontent.com'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(org_id, None);

        for table in ["org_subscriptions", "managed_org_channels"] {
            let exists: bool = connection
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
                    [table],
                    |row| row.get(0),
                )
                .unwrap();
            assert!(exists, "{table} should exist after v136 migration");
        }
    }

    #[test]
    fn v135_adds_google_oauth_clients_and_account_bindings_while_keeping_rows() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(super::INITIAL_SCHEMA).unwrap();
        super::migrate(&mut connection).unwrap();
        connection
            .execute_batch(
                "DROP TABLE google_oauth_clients;
                 ALTER TABLE accounts DROP COLUMN oauth_client_id;
                 ALTER TABLE calendar_accounts DROP COLUMN provider;
                 ALTER TABLE calendar_accounts DROP COLUMN oauth_client_id;
                 INSERT INTO accounts(email, color, status, sort_order, connected_at, provider)
                     VALUES('mail@example.com', '#000000', 'connected', 0, '2026-11-01T00:00:00Z', 'gmail');
                 INSERT INTO calendar_accounts(email, connected_at, status, sort_order)
                     VALUES('cal@example.com', '2026-11-01T00:00:00Z', 'connected', 0);
                 PRAGMA user_version=134;",
            )
            .unwrap();
        super::migrate(&mut connection).unwrap();

        let mail_client: Option<String> = connection
            .query_row(
                "SELECT oauth_client_id FROM accounts WHERE email='mail@example.com'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(mail_client, None);

        let (cal_provider, cal_client): (String, Option<String>) = connection
            .query_row(
                "SELECT provider, oauth_client_id FROM calendar_accounts WHERE email='cal@example.com'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(cal_provider, "google");
        assert_eq!(cal_client, None);

        let table_exists: bool = connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='google_oauth_clients')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(table_exists);
        super::migrate(&mut connection).unwrap();
    }

    #[test]
    fn v133_adds_run_usage_and_keeps_existing_runs_unrecorded() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(super::INITIAL_SCHEMA).unwrap();
        super::migrate(&mut connection).unwrap();
        connection
            .execute_batch(
                "DROP TABLE inbox_agent_run_usage;
                 ALTER TABLE inbox_agent_runs DROP COLUMN usage_recorded;
                 INSERT INTO inbox_agent_runs(id, agent_id, state, created_at, finished_at)
                     VALUES('old', 'stale_reads', 'completed', 1, 2);
                 PRAGMA user_version=132;",
            )
            .unwrap();
        super::migrate(&mut connection).unwrap();
        let recorded: i64 = connection
            .query_row(
                "SELECT usage_recorded FROM inbox_agent_runs WHERE id='old'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(recorded, 0);
        connection
            .execute(
                "INSERT INTO inbox_agent_run_usage VALUES('old','openai','m',1,2,3,0,0.0)",
                [],
            )
            .unwrap();
        // Usage rows follow their run.
        connection
            .execute("DELETE FROM inbox_agent_runs WHERE id='old'", [])
            .unwrap();
        let left: i64 = connection
            .query_row("SELECT COUNT(*) FROM inbox_agent_run_usage", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(left, 0);
        super::migrate(&mut connection).unwrap();
    }

    #[test]
    fn v132_drops_the_assistant_last_run_columns_and_indexes_finished_runs() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(super::INITIAL_SCHEMA).unwrap();
        super::migrate(&mut connection).unwrap();
        connection
            .execute_batch(
                "ALTER TABLE inbox_agent_configs ADD COLUMN last_run_at INTEGER;
                 ALTER TABLE inbox_agent_configs ADD COLUMN last_run_status TEXT;
                 ALTER TABLE inbox_agent_configs ADD COLUMN last_run_error TEXT;
                 ALTER TABLE inbox_agent_configs ADD COLUMN last_run_scanned INTEGER NOT NULL DEFAULT 0;
                 ALTER TABLE inbox_agent_configs ADD COLUMN last_run_proposed INTEGER NOT NULL DEFAULT 0;
                 DROP INDEX inbox_agent_runs_finished;
                 INSERT INTO inbox_agent_configs(agent_id, enabled, age_days, max_threads_per_run, include_starred, updated_at)
                     VALUES('stale_reads', 1, 9, 10, 0, 5);
                 PRAGMA user_version=131;",
            )
            .unwrap();
        super::migrate(&mut connection).unwrap();
        let (enabled, age_days): (i64, i64) = connection
            .query_row(
                "SELECT enabled, age_days FROM inbox_agent_configs WHERE agent_id='stale_reads'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((enabled, age_days), (1, 9));
        let columns: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('inbox_agent_configs') WHERE name LIKE 'last_run%'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(columns, 0);
        let index: bool = connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='index' AND name='inbox_agent_runs_finished')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(index);
        super::migrate(&mut connection).unwrap();
    }

    #[test]
    fn v131_rebuilds_agent_proposals_to_accept_expired_and_keeps_rows() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(super::INITIAL_SCHEMA).unwrap();
        super::migrate(&mut connection).unwrap();
        connection
            .execute_batch(
                "INSERT INTO accounts(email, color, status, sort_order, connected_at, provider) VALUES('me@example.com','#000','connected',0,'2026-01-01T00:00:00Z','gmail');
                 INSERT INTO threads(id, provider_thread_id, subject, snippet, participants_json, last_message_at, labels_json, account_id)
                     VALUES('t131','t131','Hi','','[]','2026-11-01T00:00:00Z','[]','me@example.com');
                 INSERT INTO inbox_agent_proposals(id, agent_id, account_id, thread_id, thread_revision, kind, state, headline, reason, payload_json, evidence_json, created_at, updated_at)
                     VALUES('p131','stale_reads','me@example.com','t131','2026-11-01T00:00:00Z','archive_with_summary','dismissed','H','R','{}','[]',1,1);
                 PRAGMA user_version=130;",
            )
            .unwrap();
        super::migrate(&mut connection).unwrap();
        let (state, headline): (String, String) = connection
            .query_row(
                "SELECT state, headline FROM inbox_agent_proposals WHERE id='p131'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((state.as_str(), headline.as_str()), ("dismissed", "H"));
        connection
            .execute(
                "INSERT INTO inbox_agent_proposals(id, agent_id, account_id, thread_id, thread_revision, kind, state, headline, reason, payload_json, evidence_json, created_at, updated_at)
                 VALUES('p2','aging_replies','me@example.com','t131','2026-11-01T00:00:00Z','draft_reply','expired','H','R','{}','[]',1,1)",
                [],
            )
            .unwrap();
        // An expired row holds the unique slot, as a dismissed one does.
        let duplicate = connection.execute(
            "INSERT INTO inbox_agent_proposals(id, agent_id, account_id, thread_id, thread_revision, kind, state, headline, reason, payload_json, evidence_json, created_at, updated_at)
             VALUES('p3','aging_replies','me@example.com','t131','2026-11-01T00:00:00Z','draft_reply','pending','H','R','{}','[]',1,1)",
            [],
        );
        assert!(duplicate.is_err());
        for index in [
            "inbox_agent_proposals_state",
            "inbox_agent_proposals_thread",
            "inbox_agent_proposals_unique_active",
        ] {
            let exists: bool = connection
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='index' AND name=?1)",
                    [index],
                    |r| r.get(0),
                )
                .unwrap();
            assert!(exists, "{index}");
        }
        super::migrate(&mut connection).unwrap();
    }

    #[test]
    fn v130_rebuilds_agent_proposals_to_accept_digest_item_and_keeps_rows() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(super::INITIAL_SCHEMA).unwrap();
        super::migrate(&mut connection).unwrap();
        connection
            .execute_batch(
                "INSERT INTO accounts(email, color, status, sort_order, connected_at, provider) VALUES('me@example.com','#000','connected',0,'2026-01-01T00:00:00Z','gmail');
                 INSERT INTO threads(id, provider_thread_id, subject, snippet, participants_json, last_message_at, labels_json, account_id)
                     VALUES('t130','t130','Hi','','[]','2026-11-01T00:00:00Z','[]','me@example.com');
                 INSERT INTO inbox_agent_proposals(id, agent_id, account_id, thread_id, thread_revision, kind, state, headline, reason, payload_json, evidence_json, created_at, updated_at)
                     VALUES('p130','stale_reads','me@example.com','t130','2026-11-01T00:00:00Z','archive_with_summary','pending','H','R','{}','[]',1,1);
                 PRAGMA user_version=129;",
            )
            .unwrap();
        super::migrate(&mut connection).unwrap();
        let (kind, headline): (String, String) = connection
            .query_row(
                "SELECT kind, headline FROM inbox_agent_proposals WHERE id='p130'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(
            (kind.as_str(), headline.as_str()),
            ("archive_with_summary", "H")
        );
        connection
            .execute(
                "INSERT INTO inbox_agent_proposals(id, agent_id, account_id, thread_id, thread_revision, kind, state, headline, reason, payload_json, evidence_json, created_at, updated_at)
                 VALUES('p2','stale_reads_digest','me@example.com','t130','2026-11-01T00:00:00Z','digest_item','pending','H','R','{}','[]',1,1)",
                [],
            )
            .unwrap();
        for index in [
            "inbox_agent_proposals_state",
            "inbox_agent_proposals_thread",
            "inbox_agent_proposals_unique_active",
        ] {
            let exists: bool = connection
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='index' AND name=?1)",
                    [index],
                    |r| r.get(0),
                )
                .unwrap();
            assert!(exists, "{index}");
        }
        super::migrate(&mut connection).unwrap();
    }

    #[test]
    fn v128_adds_segment_speaker_label_and_keeps_existing_data() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(super::INITIAL_SCHEMA).unwrap();
        super::migrate(&mut connection).unwrap();
        connection
            .execute_batch(
                "INSERT INTO meeting_recordings(id,title,started_at,state,audio_dir)
                 VALUES('r128','Sync','2026-11-27T10:00:00Z','transcribed','/a/r128');
                 INSERT INTO meeting_recording_segments(recording_id,seq,track,start_ms,end_ms,text,rms,dropped_as_echo)
                 VALUES('r128',0,'system',0,1000,'Hi',0.1,0);
                 PRAGMA user_version=127;",
            )
            .unwrap();
        super::migrate(&mut connection).unwrap();
        let exists: bool = connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('meeting_recording_segments') WHERE name='speaker_label')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(exists, "meeting_recording_segments.speaker_label");
        let text: String = connection
            .query_row(
                "SELECT text FROM meeting_recording_segments WHERE recording_id='r128' AND seq=0",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(text, "Hi");
        super::migrate(&mut connection).unwrap();
    }

    #[test]
    fn v157_adds_interrupted_at_and_backfills_interrupted_recordings() {
        let mut connection = migrated();
        connection
            .execute_batch(
                "ALTER TABLE meeting_recordings DROP COLUMN interrupted_at;
                 INSERT INTO meeting_recordings(id,title,started_at,ended_at,state,audio_dir)
                 VALUES('ended','Sync','2026-11-27T09:00:00Z','2026-11-27T09:30:00Z','interrupted','/a/ended');
                 INSERT INTO meeting_recordings(id,title,started_at,state,audio_dir)
                 VALUES('open','Sync','2026-11-27T10:00:00Z','interrupted','/a/open');
                 INSERT INTO meeting_recordings(id,title,started_at,ended_at,state,audio_dir)
                 VALUES('stopped','Sync','2026-11-27T11:00:00Z','2026-11-27T11:30:00Z','recorded','/a/stopped');
                 PRAGMA user_version=156;",
            )
            .unwrap();
        super::migrate(&mut connection).unwrap();
        let at = |id: &str| -> Option<String> {
            connection
                .query_row(
                    "SELECT interrupted_at FROM meeting_recordings WHERE id=?1",
                    [id],
                    |r| r.get(0),
                )
                .unwrap()
        };
        assert_eq!(at("ended").as_deref(), Some("2026-11-27T09:30:00Z"));
        assert_eq!(at("open").as_deref(), Some("2026-11-27T10:00:00Z"));
        assert_eq!(at("stopped"), None);
        let version: i64 = connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, super::LATEST_VERSION);
        // Running it again changes nothing.
        super::migrate(&mut connection).unwrap();
    }

    #[test]
    fn v127_adds_recording_hardening_columns_and_keeps_rows() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(super::INITIAL_SCHEMA).unwrap();
        super::migrate(&mut connection).unwrap();
        connection
            .execute_batch(
                "INSERT INTO meeting_recordings(id,title,started_at,state,audio_dir)
                 VALUES('r127','Sync','2026-11-27T10:00:00Z','recorded','/a/r127');
                 PRAGMA user_version=126;",
            )
            .unwrap();
        super::migrate(&mut connection).unwrap();
        let title: String = connection
            .query_row(
                "SELECT title FROM meeting_recordings WHERE id='r127'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(title, "Sync");
        for (table, col) in [
            ("meeting_recording_segments", "rms"),
            ("meeting_recording_tracks", "is_headphones"),
            ("meeting_recordings", "attendees_json"),
        ] {
            let exists: bool = connection
                .query_row(
                    &format!("SELECT EXISTS(SELECT 1 FROM pragma_table_info('{table}') WHERE name='{col}')"),
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert!(exists, "{table}.{col}");
        }
        super::migrate(&mut connection).unwrap();
    }

    #[test]
    fn v126_adds_device_local_recording_tables_and_keeps_existing_data() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(super::INITIAL_SCHEMA).unwrap();
        super::migrate(&mut connection).unwrap();
        connection
            .execute_batch(
                "DROP TABLE meeting_recording_segments; DROP TABLE meeting_recording_tracks;
                 DROP TABLE meeting_recordings; DROP TABLE meeting_recording_settings;
                 PRAGMA user_version=125;
                 INSERT INTO tasks(id,account_id,title,kind,due_kind,status,created_at,updated_at)
                 VALUES('t-rec','you@example.com','Plan','action','none','open','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z');",
            )
            .unwrap();
        super::migrate(&mut connection).unwrap();
        let title: String = connection
            .query_row("SELECT title FROM tasks WHERE id='t-rec'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(title, "Plan");
        for table in [
            "meeting_recordings",
            "meeting_recording_tracks",
            "meeting_recording_segments",
            "meeting_recording_settings",
        ] {
            let count: i64 = connection
                .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
                .unwrap();
            assert_eq!(count, 0, "{table}");
        }
        // The state checks refuse unknown values.
        assert!(connection
            .execute(
                "INSERT INTO meeting_recordings(id,title,started_at,state,audio_dir)
                 VALUES('r','t','2026-01-01T00:00:00Z','paused','d')",
                [],
            )
            .is_err());
        let version: i64 = connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, super::LATEST_VERSION);
        // Running it again changes nothing.
        super::migrate(&mut connection).unwrap();
    }

    /// A fully migrated database, for tests that rewind one migration's
    /// effect and run that single step again.
    fn migrated() -> Connection {
        let mut connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(super::INITIAL_SCHEMA).unwrap();
        super::migrate(&mut connection).unwrap();
        connection
    }

    fn run_step(
        connection: &mut Connection,
        step: fn(&rusqlite::Transaction) -> Result<(), String>,
    ) {
        let tx = connection.transaction().unwrap();
        step(&tx).unwrap();
        tx.commit().unwrap();
    }

    fn table_exists(connection: &Connection, name: &str) -> bool {
        connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
                [name],
                |row| row.get(0),
            )
            .unwrap()
    }

    #[test]
    fn v124_drops_the_agent_tables_and_three_settings_but_keeps_everything_else() {
        let mut connection = migrated();
        // The v123 shape: six agent tables with rows, plus the old settings.
        // The inbox-agent tables v124 introduces did not exist yet.
        connection
            .execute_batch(
                "DROP TABLE inbox_agent_proposals; DROP TABLE inbox_agent_runs; DROP TABLE inbox_agent_configs;
                 CREATE TABLE agent_tasks(id TEXT PRIMARY KEY);
                 CREATE TABLE agent_runs(id TEXT PRIMARY KEY);
                 CREATE TABLE agent_turns(id TEXT PRIMARY KEY);
                 CREATE TABLE agent_steps(id TEXT PRIMARY KEY);
                 CREATE TABLE agent_artifacts(id TEXT PRIMARY KEY);
                 CREATE TABLE agent_research(id TEXT PRIMARY KEY);
                 INSERT INTO agent_tasks VALUES('a'); INSERT INTO agent_runs VALUES('a');
                 INSERT INTO agent_turns VALUES('a'); INSERT INTO agent_steps VALUES('a');
                 INSERT INTO agent_artifacts VALUES('a'); INSERT INTO agent_research VALUES('a');
                 INSERT INTO compose_settings(key,value) VALUES
                     ('agent_research_config','{}'),('agent_model_verified','1'),('agent_runner_enabled','1'),
                     ('signature_default','Best, Pat'),('agent_unrelated','keep'),('undo_send_seconds','10');
                 INSERT INTO threads(id, provider_thread_id, subject, snippet, participants_json, last_message_at, labels_json, account_id)
                 VALUES ('thread-a','a','Keep me','Hello','[]','2026-01-01T00:00:00Z','[]','you@example.com');
                 INSERT INTO tasks(id,account_id,title,kind,due_kind,status,created_at,updated_at)
                 VALUES('t1','you@example.com','Plan','action','none','open','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z');",
            )
            .unwrap();
        run_step(&mut connection, super::to_v124);
        for table in [
            "agent_tasks",
            "agent_runs",
            "agent_turns",
            "agent_steps",
            "agent_artifacts",
            "agent_research",
        ] {
            assert!(!table_exists(&connection, table), "{table} should be gone");
        }
        let settings: Vec<String> = connection
            .prepare("SELECT key FROM compose_settings WHERE key LIKE 'agent%' OR key IN ('signature_default','undo_send_seconds') ORDER BY key")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(
            settings,
            vec!["agent_unrelated", "signature_default", "undo_send_seconds"]
        );
        let value: String = connection
            .query_row(
                "SELECT value FROM compose_settings WHERE key='signature_default'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(value, "Best, Pat");
        let subject: String = connection
            .query_row(
                "SELECT subject FROM threads WHERE id='thread-a'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(subject, "Keep me");
        let title: String = connection
            .query_row("SELECT title FROM tasks WHERE id='t1'", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(title, "Plan");
        // The replacement inbox-agent tables exist and are empty.
        for table in [
            "inbox_agent_configs",
            "inbox_agent_runs",
            "inbox_agent_proposals",
        ] {
            let rows: i64 = connection
                .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                    row.get(0)
                })
                .unwrap();
            assert_eq!(rows, 0, "{table}");
        }
        // Running it again is harmless.
        run_step(&mut connection, super::to_v124);
    }

    #[test]
    fn v90_queues_every_existing_thread_for_search_reindex_and_keeps_the_queue() {
        let mut connection = migrated();
        connection
            .execute_batch(
                "DELETE FROM pending_search_reindex;
                 INSERT INTO threads(id, provider_thread_id, subject, snippet, participants_json, last_message_at, labels_json, account_id)
                 VALUES ('thread-a','a','A','one','[]','2026-01-01T00:00:00Z','[]','you@example.com'),
                        ('thread-b','b','B','two','[]','2026-01-02T00:00:00Z','[]','you@example.com'),
                        ('thread-c','c','C','three','[]','2026-01-03T00:00:00Z','[]','you@example.com');
                 INSERT INTO pending_search_reindex(thread_id) VALUES ('thread-b');",
            )
            .unwrap();
        run_step(&mut connection, super::to_v90);
        let queued: Vec<String> = connection
            .prepare("SELECT thread_id FROM pending_search_reindex ORDER BY thread_id")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        // Every thread once, including the one already queued.
        assert_eq!(queued, vec!["thread-a", "thread-b", "thread-c"]);
        let snippet: String = connection
            .query_row(
                "SELECT snippet FROM threads WHERE id='thread-a'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            snippet, "one",
            "the migration only queues; it rewrites nothing"
        );
    }

    #[test]
    fn v116_adds_the_converted_flag_off_for_existing_accounts_and_a_binding_table() {
        let mut connection = migrated();
        connection
            .execute_batch(
                "DROP TABLE split_inbox_label_bindings;
                 ALTER TABLE accounts DROP COLUMN gmail_imap_converted;
                 INSERT INTO accounts(email,color,status,sort_order,connected_at) VALUES
                     ('you@example.com','#111111','connected',0,'2026-01-01T00:00:00Z'),
                     ('work@example.org','#222222','connected',1,'2026-01-02T00:00:00Z');
                 INSERT INTO split_inboxes(id, name, match_kind, match_value, sort_order, created_at, account_id)
                 VALUES ('split','News','domain','news.example',0,'2026-10-01T00:00:00Z','you@example.com');",
            )
            .unwrap();
        run_step(&mut connection, super::to_v116);
        let flags: Vec<(String, i64)> = connection
            .prepare("SELECT email, gmail_imap_converted FROM accounts ORDER BY email")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(
            flags,
            vec![
                ("work@example.org".to_string(), 0),
                ("you@example.com".to_string(), 0)
            ]
        );
        // The new table accepts a binding for the existing split inbox, only
        // for a known provider, and follows the split when it is removed.
        connection
            .execute(
                "INSERT INTO split_inbox_label_bindings(split_id, provider, source_label_id) VALUES ('split','gmail','Label_1')",
                [],
            )
            .unwrap();
        assert!(connection
            .execute(
                "INSERT INTO split_inbox_label_bindings(split_id, provider, source_label_id) VALUES ('split','pop3','x')",
                [],
            )
            .is_err());
        connection
            .execute_batch("PRAGMA foreign_keys=ON; DELETE FROM split_inboxes WHERE id='split';")
            .unwrap();
        let bindings: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM split_inbox_label_bindings",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(bindings, 0);
        // A database that already has the column is left alone.
        run_step(&mut connection, super::to_v116);
    }

    #[test]
    fn v125_adds_an_unplaced_board_rank_and_keeps_tasks() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(super::INITIAL_SCHEMA).unwrap();
        super::migrate(&mut connection).unwrap();
        connection
            .execute_batch(
                "ALTER TABLE tasks DROP COLUMN board_rank; PRAGMA user_version=124;
                 INSERT INTO tasks(id,account_id,title,kind,due_kind,status,created_at,updated_at)
                 VALUES('t-rank','you@example.com','Plan','action','none','in_progress','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z');",
            )
            .unwrap();
        super::migrate(&mut connection).unwrap();
        let (title, status, rank): (String, String, Option<f64>) = connection
            .query_row(
                "SELECT title,status,board_rank FROM tasks WHERE id='t-rank'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(
            (title.as_str(), status.as_str(), rank),
            ("Plan", "in_progress", None)
        );
        let version: i64 = connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, super::LATEST_VERSION);
        // Running it again changes nothing.
        super::migrate(&mut connection).unwrap();
    }

    #[test]
    fn v118_adds_a_nullable_contact_phone_and_keeps_contacts() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(super::INITIAL_SCHEMA).unwrap();
        super::migrate(&mut connection).unwrap();
        connection
            .execute_batch(
                "ALTER TABLE contacts DROP COLUMN phone; PRAGMA user_version=117;
                 INSERT INTO contacts(id,display_name,updated_at) VALUES('c-phone','Ana','2026-01-01T00:00:00Z');",
            )
            .unwrap();
        super::migrate(&mut connection).unwrap();
        let (name, phone): (String, Option<String>) = connection
            .query_row(
                "SELECT display_name,phone FROM contacts WHERE id='c-phone'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!((name.as_str(), phone), ("Ana", None));
        let version: i64 = connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, super::LATEST_VERSION);
    }

    #[test]
    fn v112_adds_a_nullable_contact_time_zone_and_keeps_contacts() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(super::INITIAL_SCHEMA).unwrap();
        super::migrate(&mut connection).unwrap();
        connection
            .execute_batch(
                "ALTER TABLE contacts DROP COLUMN time_zone; PRAGMA user_version=111;
                 INSERT INTO contacts(id,display_name,updated_at) VALUES('c','Ana','2026-01-01T00:00:00Z');",
            )
            .unwrap();
        super::migrate(&mut connection).unwrap();
        let (name, zone): (String, Option<String>) = connection
            .query_row(
                "SELECT display_name,time_zone FROM contacts WHERE id='c'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!((name.as_str(), zone), ("Ana", None));
        let version: i64 = connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, super::LATEST_VERSION);
    }

    #[test]
    fn v110_adds_an_empty_plan_receipt_table_and_keeps_earlier_data() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(super::INITIAL_SCHEMA).unwrap();
        super::migrate(&mut connection).unwrap();
        connection
            .execute_batch(
                "DROP TABLE plan_save_receipts; PRAGMA user_version=109;
                 INSERT INTO snippets(id, name, body, created_at) VALUES('s','Hi','Hello','2026-01-01T00:00:00Z');",
            )
            .unwrap();
        super::migrate(&mut connection).unwrap();
        let count: i64 = connection
            .query_row("SELECT COUNT(*) FROM plan_save_receipts", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(count, 0);
        let snippet: String = connection
            .query_row("SELECT body FROM snippets WHERE id='s'", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(snippet, "Hello");
        let version: i64 = connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, super::LATEST_VERSION);
    }

    #[test]
    fn v100_adds_empty_note_tables_and_keeps_earlier_data() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(super::INITIAL_SCHEMA).unwrap();
        super::migrate(&mut connection).unwrap();
        connection
            .execute_batch(
                "DROP TABLE notes; DROP TABLE note_links; DROP TABLE note_search;
                 DROP TABLE note_visits; PRAGMA user_version=99;
                 INSERT INTO snippets(id, name, body, created_at) VALUES('s','Hi','Hello','2026-01-01T00:00:00Z');",
            )
            .unwrap();
        super::migrate(&mut connection).unwrap();
        for table in ["notes", "note_links", "note_search", "note_visits"] {
            let count: i64 = connection
                .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                    row.get(0)
                })
                .unwrap();
            assert_eq!(count, 0, "{table}");
        }
        let snippet: String = connection
            .query_row("SELECT body FROM snippets WHERE id='s'", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(snippet, "Hello");
        super::migrate(&mut connection).unwrap();
    }

    #[test]
    fn v88_defaults_availability_to_primary_without_reusing_visible_calendars() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(super::INITIAL_SCHEMA).unwrap();
        super::migrate(&mut connection).unwrap();
        connection.execute_batch("ALTER TABLE calendar_accounts DROP COLUMN availability_calendar_ids; PRAGMA user_version=87;
            INSERT INTO calendar_accounts(email,connected_at,selection_initialized) VALUES('me@example.com','2026-10-27',1);
            INSERT INTO calendar_selections(account_id,calendar_id) VALUES('me@example.com','holiday-feed');").unwrap();
        super::migrate(&mut connection).unwrap();
        let selection: Option<String> = connection
            .query_row(
                "SELECT availability_calendar_ids FROM calendar_accounts",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(selection, None);
        let visible: String = connection
            .query_row("SELECT calendar_id FROM calendar_selections", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(visible, "holiday-feed");
        super::migrate(&mut connection).unwrap();
    }

    #[test]
    fn v87_preserves_existing_confirmation_evidence_with_stable_sync_ids() {
        let mut connection = rusqlite::Connection::open_in_memory().unwrap();
        connection.execute_batch(super::INITIAL_SCHEMA).unwrap();
        super::migrate(&mut connection).unwrap();
        connection.execute_batch("INSERT INTO sender_delivery_patterns VALUES ('old-uuid','you@example.com','ana@partner.example','requests@service.example','ana@partner.example','[\"https://service.example\"]',0,'old-message','2026-10-26T12:00:00Z'); ALTER TABLE calendar_accounts DROP COLUMN availability_calendar_ids; PRAGMA user_version=86;").unwrap();
        super::migrate(&mut connection).unwrap();
        let (id, authenticated, source, origins): (String, bool, String, String) = connection.query_row("SELECT id,authenticated,source_message_id,link_origins FROM sender_delivery_patterns", [], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?))).unwrap();
        assert_eq!(
            id,
            crate::db::sender_feedback::confirmation_id(
                "you@example.com",
                "ana@partner.example",
                "requests@service.example",
                &origins
            )
        );
        assert!(!authenticated);
        assert_eq!(source, "old-message");
        assert_eq!(origins, "[\"https://service.example\"]");
    }

    #[test]
    fn v85_adds_sender_feedback_without_changing_existing_data() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(super::INITIAL_SCHEMA).unwrap();
        super::migrate(&mut connection).unwrap();
        connection.execute_batch("DROP TABLE sender_delivery_patterns; ALTER TABLE calendar_accounts DROP COLUMN availability_calendar_ids; PRAGMA user_version = 85;").unwrap();
        connection.execute("INSERT INTO compose_settings(key, value) VALUES ('feedback-upgrade-test', 'preserved')", []).unwrap();
        super::migrate(&mut connection).unwrap();
        let value: String = connection
            .query_row(
                "SELECT value FROM compose_settings WHERE key = 'feedback-upgrade-test'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(value, "preserved");
        let count: i64 = connection
            .query_row("SELECT count(*) FROM sender_delivery_patterns", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(count, 0);
        super::migrate(&mut connection).unwrap();
    }

    #[test]
    fn a_v74_database_upgrades_to_v76_and_keeps_its_data() {
        // A database a 0.121 build left at v74 gains the sender rule tables
        // without losing what it already holds.
        let mut connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(crate::schema::INITIAL_SCHEMA)
            .unwrap();
        connection.pragma_update(None, "user_version", 74).unwrap();
        connection
            .execute(
                "INSERT INTO split_inboxes(id, name, match_kind, match_value, sort_order, created_at, account_id)
                 VALUES ('split', 'News', 'domain', 'news.example', 0, '2026-10-01T00:00:00Z', 'you@example.com')",
                [],
            )
            .unwrap();
        super::migrate(&mut connection).unwrap();
        assert_eq!(
            connection
                .query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))
                .unwrap(),
            super::LATEST_VERSION
        );
        assert_eq!(
            connection
                .query_row(
                    "SELECT name FROM split_inboxes WHERE id = 'split'",
                    [],
                    |row| row.get::<_, String>(0)
                )
                .unwrap(),
            "News"
        );
        connection
            .execute(
                "INSERT INTO sender_rules(id, account_id, match_kind, match_value, action, created_at)
                 VALUES ('rule', 'you@example.com', 'address', 'news@launch.example', 'mute', '2026-10-14T00:00:00Z')",
                [],
            )
            .unwrap();
        assert!(connection
            .execute(
                "INSERT INTO sender_rules(id, account_id, match_kind, match_value, action, created_at)
                 VALUES ('bad', 'you@example.com', 'pattern', 'news', 'mute', '2026-10-14T00:00:00Z')",
                [],
            )
            .is_err(), "only address and domain rules are stored");
    }

    #[test]
    fn a_v119_database_keeps_its_muted_senders_and_their_log_and_can_store_blocks() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(crate::schema::INITIAL_SCHEMA)
            .unwrap();
        super::migrate(&mut connection).unwrap();
        // Put back the v75 tables a 0.211 database has.
        connection
            .execute_batch(
                "DROP TABLE sender_rule_actions; DROP TABLE sender_rules;
                 CREATE TABLE sender_rules (
                     id TEXT PRIMARY KEY,
                     account_id TEXT NOT NULL,
                     match_kind TEXT NOT NULL CHECK(match_kind IN ('address', 'domain')),
                     match_value TEXT NOT NULL,
                     action TEXT NOT NULL CHECK(action IN ('mute')),
                     created_at TEXT NOT NULL,
                     updated_at TEXT
                 );
                 CREATE INDEX sender_rules_by_account ON sender_rules(account_id);
                 CREATE TABLE sender_rule_actions (
                     account_id TEXT NOT NULL,
                     message_id TEXT NOT NULL,
                     rule_id TEXT NOT NULL REFERENCES sender_rules(id) ON DELETE CASCADE,
                     acted_at TEXT NOT NULL,
                     PRIMARY KEY(account_id, message_id)
                 );
                 INSERT INTO sender_rules VALUES
                     ('address', 'you@example.com', 'address', 'news@launch.example', 'mute', '2026-10-14T00:00:00Z', '2026-10-15T00:00:00Z'),
                     ('domain', 'you@example.com', 'domain', 'launch.example', 'mute', '2026-10-16T00:00:00Z', NULL);
                 INSERT INTO sender_rule_actions VALUES ('you@example.com', 'message-1', 'address', '2026-10-17T00:00:00Z');",
            )
            .unwrap();
        connection.pragma_update(None, "user_version", 119).unwrap();
        super::migrate(&mut connection).unwrap();

        // id, match_kind, match_value, action, updated_at, last_matched_at
        type Row = (
            String,
            String,
            String,
            String,
            Option<String>,
            Option<String>,
        );
        let rules: Vec<Row> = connection
            .prepare("SELECT id, match_kind, match_value, action, updated_at, last_matched_at FROM sender_rules ORDER BY id")
            .unwrap()
            .query_map([], |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?, row.get(5)?))
            })
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(
            rules,
            vec![
                (
                    "address".into(),
                    "address".into(),
                    "news@launch.example".into(),
                    "mute".into(),
                    Some("2026-10-15T00:00:00Z".into()),
                    None
                ),
                (
                    "domain".into(),
                    "domain".into(),
                    "launch.example".into(),
                    "mute".into(),
                    None,
                    None
                ),
            ]
        );
        let logged: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM sender_rule_actions WHERE rule_id = 'address'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(logged, 1, "the action log survives the rebuild");
        connection
            .execute(
                "INSERT INTO sender_rules(id, account_id, match_kind, match_value, action, created_at, last_matched_at)
                 VALUES ('block', 'you@example.com', 'address', 'prize@lottery.example', 'block', '2026-11-01T00:00:00Z', '2026-11-02T00:00:00Z')",
                [],
            )
            .unwrap();
        assert!(connection
            .execute(
                "INSERT INTO sender_rules(id, account_id, match_kind, match_value, action, created_at)
                 VALUES ('domain-block', 'you@example.com', 'domain', 'lottery.example', 'block', '2026-11-01T00:00:00Z')",
                [],
            )
            .is_err(), "a block names one address");
        assert!(connection
            .execute(
                "INSERT INTO sender_rules(id, account_id, match_kind, match_value, action, created_at)
                 VALUES ('other', 'you@example.com', 'address', 'a@b.example', 'filter', '2026-11-01T00:00:00Z')",
                [],
            )
            .is_err(), "only mutes and blocks are stored");
        // Deleting a rule still drops its log.
        connection
            .execute("DELETE FROM sender_rules WHERE id = 'address'", [])
            .unwrap();
        let logged: i64 = connection
            .query_row("SELECT COUNT(*) FROM sender_rule_actions", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(logged, 0);
    }

    /// A device enrolled in a protocol 3 sync group, as a v120 database
    /// holds it, with local data that must survive leaving the group.
    fn v120_database_in_a_protocol_3_group() -> Connection {
        let mut connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(crate::schema::INITIAL_SCHEMA)
            .unwrap();
        super::migrate(&mut connection).unwrap();
        connection
            .execute_batch(
                "INSERT OR REPLACE INTO sync_spaces(id, active_epoch, recovery_public_key, lamport, enabled, recovery_x25519_public)
                     VALUES ('default', 2, x'01', 9, 1, x'02');
                 INSERT INTO sync_epoch_history(key_epoch, activated_at, source_cid) VALUES
                     (0, '2026-11-01T00:00:00Z', 'cid-0'), (1, '2026-11-02T00:00:00Z', 'cid-1'), (2, '2026-11-03T00:00:00Z', 'cid-2');
                 INSERT INTO sync_devices(device_id, public_key, status, x25519_public, is_self) VALUES
                     ('self', x'03', 'active', x'04', 1), ('peer', x'05', 'active', x'06', 0);
                 INSERT INTO sync_values VALUES ('snippet', 's1', 'name', 'self', 1, 1, '\"Kept\"');
                 INSERT INTO sync_context(device_id, counter) VALUES ('self', 1);
                 INSERT INTO sync_control_objects_seen(cid, object_kind) VALUES ('cid-2', 'key_rotation');
                 INSERT INTO replicated_sync_enrollment_requests(request_id, direction, fingerprint, created_at)
                     VALUES ('request', 'incoming', 'AAAA-BBBB', '2026-11-04T00:00:00Z');
                 INSERT INTO snippets(id, name, body, created_at) VALUES ('s1', 'Kept', 'body', '2026-11-01T00:00:00Z');
                 INSERT INTO sync_transports(instance_id, kind, enabled) VALUES ('folder-1', 'folder', 1);",
            )
            .unwrap();
        connection.pragma_update(None, "user_version", 120).unwrap();
        connection
    }

    #[test]
    fn a_v120_device_leaves_its_protocol_3_sync_group_and_is_told_once() {
        let mut connection = v120_database_in_a_protocol_3_group();
        super::migrate(&mut connection).unwrap();

        let count = |connection: &Connection, sql: &str| -> i64 {
            connection.query_row(sql, [], |row| row.get(0)).unwrap()
        };
        for table in [
            "sync_epoch_history",
            "sync_devices",
            "sync_values",
            "sync_context",
            "sync_control_objects_seen",
            "replicated_sync_enrollment_requests",
        ] {
            assert_eq!(
                count(&connection, &format!("SELECT COUNT(*) FROM {table}")),
                0,
                "{table} should be empty"
            );
        }
        let space: (i64, Option<Vec<u8>>, Option<Vec<u8>>) = connection
            .query_row(
                "SELECT active_epoch, recovery_public_key, recovery_x25519_public FROM sync_spaces WHERE id='default'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(space, (0, None, None));
        assert_eq!(
            count(
                &connection,
                "SELECT COUNT(*) FROM sync_notices WHERE kind='protocol_reset'"
            ),
            1
        );
        assert_eq!(
            count(
                &connection,
                "SELECT highest_epoch FROM sync_pending_keychain_cleanup WHERE id=1"
            ),
            2,
            "every old epoch key is forgotten"
        );
        // Local data and connectors stay.
        assert_eq!(count(&connection, "SELECT COUNT(*) FROM snippets"), 1);
        assert_eq!(
            count(&connection, "SELECT COUNT(*) FROM sync_transports"),
            1
        );

        // Opening again changes nothing, and a dismissed notice stays gone.
        connection
            .execute("DELETE FROM sync_notices WHERE kind='protocol_reset'", [])
            .unwrap();
        super::migrate(&mut connection).unwrap();
        assert_eq!(count(&connection, "SELECT COUNT(*) FROM sync_notices"), 0);
    }

    #[test]
    fn a_v120_device_outside_any_sync_group_gets_no_reset_notice() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(crate::schema::INITIAL_SCHEMA)
            .unwrap();
        super::migrate(&mut connection).unwrap();
        connection
            .execute_batch(
                "INSERT INTO sync_devices(device_id, public_key, status, x25519_public, is_self)
                     VALUES ('self', x'03', 'active', x'04', 1);
                 INSERT INTO replicated_sync_enrollment_requests(request_id, direction, fingerprint, created_at)
                     VALUES ('mine', 'outgoing', 'AAAA-BBBB', '2026-11-04T00:00:00Z');
                 INSERT INTO snippets(id, name, body, created_at) VALUES ('s1', 'Kept', 'body', '2026-11-01T00:00:00Z');",
            )
            .unwrap();
        connection.pragma_update(None, "user_version", 120).unwrap();
        super::migrate(&mut connection).unwrap();

        let count = |sql: &str| -> i64 { connection.query_row(sql, [], |row| row.get(0)).unwrap() };
        assert_eq!(count("SELECT COUNT(*) FROM sync_notices"), 0);
        assert_eq!(
            count("SELECT COUNT(*) FROM sync_pending_keychain_cleanup"),
            0
        );
        // A request to join a protocol 3 group can't complete any more.
        assert_eq!(
            count("SELECT COUNT(*) FROM replicated_sync_enrollment_requests"),
            0
        );
        // This device's identity and data stay.
        assert_eq!(
            count("SELECT COUNT(*) FROM sync_devices WHERE is_self=1"),
            1
        );
        assert_eq!(count("SELECT COUNT(*) FROM snippets"), 1);
    }

    /// A device enrolled in a protocol 4 sync group, as a v144 database
    /// holds it, with local data that must survive leaving the group.
    fn v144_database_in_a_protocol_4_group() -> Connection {
        let mut connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(crate::schema::INITIAL_SCHEMA)
            .unwrap();
        super::migrate(&mut connection).unwrap();
        connection
            .execute_batch(
                "INSERT OR REPLACE INTO sync_spaces(id, active_epoch, recovery_public_key, lamport, enabled, recovery_x25519_public, recovery_mlkem_public)
                     VALUES ('default', 2, x'01', 9, 1, x'02', x'07');
                 INSERT INTO sync_epoch_history(key_epoch, activated_at, source_cid) VALUES
                     (0, '2026-11-01T00:00:00Z', 'cid-0'), (1, '2026-11-02T00:00:00Z', 'cid-1'), (2, '2026-11-03T00:00:00Z', 'cid-2');
                 INSERT INTO sync_devices(device_id, public_key, status, x25519_public, mlkem_public, is_self) VALUES
                     ('self', x'03', 'active', x'04', x'08', 1), ('peer', x'05', 'active', x'06', x'09', 0);
                 INSERT INTO sync_values VALUES ('snippet', 's1', 'name', 'self', 1, 1, '\"Kept\"');
                 INSERT INTO sync_context(device_id, counter) VALUES ('self', 1);
                 INSERT INTO sync_control_objects_seen(cid, object_kind) VALUES ('cid-2', 'key_rotation');
                 INSERT INTO replicated_sync_enrollment_requests(request_id, direction, fingerprint, created_at, mlkem_public)
                     VALUES ('request', 'incoming', 'AAAA-BBBB', '2026-11-04T00:00:00Z', x'0a');
                 INSERT INTO snippets(id, name, body, created_at) VALUES ('s1', 'Kept', 'body', '2026-11-01T00:00:00Z');
                 INSERT INTO sync_transports(instance_id, kind, enabled) VALUES ('folder-1', 'folder', 1);",
            )
            .unwrap();
        connection.pragma_update(None, "user_version", 144).unwrap();
        connection
    }

    #[test]
    fn a_v144_device_leaves_its_protocol_4_sync_group_and_is_told_once() {
        let mut connection = v144_database_in_a_protocol_4_group();
        super::migrate(&mut connection).unwrap();

        let count = |connection: &Connection, sql: &str| -> i64 {
            connection.query_row(sql, [], |row| row.get(0)).unwrap()
        };
        for table in [
            "sync_epoch_history",
            "sync_devices",
            "sync_values",
            "sync_context",
            "sync_control_objects_seen",
            "replicated_sync_enrollment_requests",
        ] {
            assert_eq!(
                count(&connection, &format!("SELECT COUNT(*) FROM {table}")),
                0,
                "{table} should be empty"
            );
        }
        let space: (i64, Option<Vec<u8>>, Option<Vec<u8>>, Option<Vec<u8>>) = connection
            .query_row(
                "SELECT active_epoch, recovery_public_key, recovery_x25519_public, recovery_mlkem_public FROM sync_spaces WHERE id='default'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .unwrap();
        assert_eq!(space, (0, None, None, None));
        assert_eq!(
            count(
                &connection,
                "SELECT COUNT(*) FROM sync_notices WHERE kind='protocol_reset'"
            ),
            1
        );
        assert_eq!(
            count(
                &connection,
                "SELECT highest_epoch FROM sync_pending_keychain_cleanup WHERE id=1"
            ),
            2,
            "every old epoch key is forgotten"
        );
        // Local data and connectors stay.
        assert_eq!(count(&connection, "SELECT COUNT(*) FROM snippets"), 1);
        assert_eq!(
            count(&connection, "SELECT COUNT(*) FROM sync_transports"),
            1
        );

        // Opening again changes nothing, and a dismissed notice stays gone.
        connection
            .execute("DELETE FROM sync_notices WHERE kind='protocol_reset'", [])
            .unwrap();
        super::migrate(&mut connection).unwrap();
        assert_eq!(count(&connection, "SELECT COUNT(*) FROM sync_notices"), 0);
    }

    #[test]
    fn a_v144_device_outside_any_sync_group_gets_no_reset_notice() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(crate::schema::INITIAL_SCHEMA)
            .unwrap();
        super::migrate(&mut connection).unwrap();
        connection
            .execute_batch(
                "INSERT INTO sync_devices(device_id, public_key, status, x25519_public, mlkem_public, is_self)
                     VALUES ('self', x'03', 'active', x'04', x'08', 1);
                 INSERT INTO replicated_sync_enrollment_requests(request_id, direction, fingerprint, created_at, mlkem_public)
                     VALUES ('mine', 'outgoing', 'AAAA-BBBB', '2026-11-04T00:00:00Z', x'0a');
                 INSERT INTO snippets(id, name, body, created_at) VALUES ('s1', 'Kept', 'body', '2026-11-01T00:00:00Z');",
            )
            .unwrap();
        connection.pragma_update(None, "user_version", 144).unwrap();
        super::migrate(&mut connection).unwrap();

        let count = |sql: &str| -> i64 { connection.query_row(sql, [], |row| row.get(0)).unwrap() };
        assert_eq!(count("SELECT COUNT(*) FROM sync_notices"), 0);
        assert_eq!(
            count("SELECT COUNT(*) FROM sync_pending_keychain_cleanup"),
            0
        );
        // A request to join a protocol 4 group can't complete any more.
        assert_eq!(
            count("SELECT COUNT(*) FROM replicated_sync_enrollment_requests"),
            0
        );
        // This device's identity and data stay.
        assert_eq!(
            count("SELECT COUNT(*) FROM sync_devices WHERE is_self=1"),
            1
        );
        assert_eq!(count("SELECT COUNT(*) FROM snippets"), 1);
        // The new columns exist even though no reset ran.
        for (table, column) in [
            ("sync_devices", "mlkem_public"),
            ("sync_spaces", "recovery_mlkem_public"),
            ("replicated_sync_enrollment_requests", "mlkem_public"),
            ("replicated_sync_invitation_redemptions", "mlkem_public"),
        ] {
            let exists: bool = connection
                .query_row(
                    &format!("SELECT EXISTS(SELECT 1 FROM pragma_table_info('{table}') WHERE name='{column}')"),
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            assert!(exists, "{table}.{column} should exist");
        }
    }

    #[test]
    fn a_v78_database_gains_server_draft_tables_and_keeps_its_drafts_local_until_edited() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(crate::schema::INITIAL_SCHEMA)
            .unwrap();
        super::migrate(&mut connection).unwrap();
        // Roll back to what a 0.147 database looks like.
        connection
            .execute_batch("ALTER TABLE calendar_accounts DROP COLUMN availability_calendar_ids; DROP TABLE draft_server_links; DROP TABLE draft_server_deletions; ALTER TABLE messages DROP COLUMN cc_json; ALTER TABLE calendar_accounts DROP COLUMN sort_order; ALTER TABLE threads DROP COLUMN summary_focus_from; ALTER TABLE ai_thread_analyses DROP COLUMN focus_from; DROP TABLE ai_activity;")
            .unwrap();
        connection.pragma_update(None, "user_version", 78).unwrap();
        connection
            .execute(
                "INSERT INTO drafts VALUES ('draft-1', 4, '{\"id\":\"draft-1\"}')",
                [],
            )
            .unwrap();
        super::migrate(&mut connection).unwrap();
        let count = |sql: &str| {
            connection
                .query_row(sql, [], |row| row.get::<_, i64>(0))
                .unwrap()
        };
        assert_eq!(count("SELECT count(*) FROM drafts"), 1);
        assert_eq!(
            count("SELECT count(*) FROM draft_server_links"),
            0,
            "existing drafts wait for an edit"
        );
        assert_eq!(count("SELECT count(*) FROM draft_server_deletions"), 0);
        assert!(connection
            .execute("INSERT INTO draft_server_links(draft_id, account, state) VALUES ('d', 'a', 'pushing')", [])
            .is_err(), "only known push states are stored");
    }

    #[test]
    fn a_v139_database_gains_an_empty_condstore_watermark_per_mailbox() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(crate::schema::INITIAL_SCHEMA)
            .unwrap();
        super::migrate(&mut connection).unwrap();
        connection
            .execute_batch(
                "ALTER TABLE imap_mailbox_sync_state DROP COLUMN highestmodseq;
                 ALTER TABLE imap_mailbox_sync_state DROP COLUMN modseq_uidvalidity;
                 INSERT INTO imap_mailbox_sync_state(account_id, mailbox, last_exists, last_uidnext)
                     VALUES ('a@example.com', 'INBOX', 3, 4);",
            )
            .unwrap();
        connection.pragma_update(None, "user_version", 139).unwrap();
        super::migrate(&mut connection).unwrap();

        let (exists, modseq, uidvalidity): (i64, Option<i64>, Option<i64>) = connection
            .query_row(
                "SELECT last_exists, highestmodseq, modseq_uidvalidity FROM imap_mailbox_sync_state",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!(exists, 3, "existing cadence counters survive");
        assert_eq!(
            (modseq, uidvalidity),
            (None, None),
            "a mailbox synced before the upgrade compares flags in full first"
        );
    }

    #[test]
    fn a_v140_database_maps_each_indexed_thread_to_its_newest_search_row() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(crate::schema::INITIAL_SCHEMA)
            .unwrap();
        super::migrate(&mut connection).unwrap();
        connection
            .execute_batch(
                "DROP TABLE thread_search_rows;
                 INSERT INTO threads(id, provider_thread_id, subject, snippet, participants_json,
                     last_message_at, unread, starred, archived, labels_json, trashed, account_id,
                     has_attachments, last_received_at)
                 VALUES ('a:1', '1', 's', 's', '[]', '2026-01-01T00:00:00Z', 0, 0, 0, '[]', 0, 'a', 0, '2026-01-01T00:00:00Z'),
                        ('a:2', '2', 's', 's', '[]', '2026-01-01T00:00:00Z', 0, 0, 0, '[]', 0, 'a', 0, '2026-01-01T00:00:00Z');
                 INSERT INTO thread_search(rowid, thread_id, subject, snippet, participants, body)
                 VALUES (5, 'a:1', 'old', '', '', 'stale duplicate'),
                        (9, 'a:1', 'new', '', '', 'current'),
                        (7, 'a:2', 'two', '', '', 'only row'),
                        (8, 'gone', 'orphan', '', '', 'no thread');",
            )
            .unwrap();
        connection.pragma_update(None, "user_version", 140).unwrap();
        super::migrate(&mut connection).unwrap();

        let rows: Vec<(String, i64)> = connection
            .prepare("SELECT thread_id, search_rowid FROM thread_search_rows ORDER BY thread_id")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(rows, vec![("a:1".to_string(), 9), ("a:2".to_string(), 7)]);
        let remaining: Vec<i64> = connection
            .prepare("SELECT rowid FROM thread_search ORDER BY rowid")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(
            remaining,
            vec![7, 8, 9],
            "the older duplicate goes; rows of unknown threads are left alone"
        );
        connection
            .execute("DELETE FROM threads WHERE id = 'a:2'", [])
            .unwrap();
        assert_eq!(
            connection
                .query_row("SELECT count(*) FROM thread_search_rows", [], |row| row
                    .get::<_, i64>(0))
                .unwrap(),
            1,
            "a mapping goes with its thread"
        );
    }

    #[test]
    fn a_v141_database_moves_outbox_raw_and_adds_outbox_indexes() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(crate::schema::INITIAL_SCHEMA)
            .unwrap();
        super::migrate(&mut connection).unwrap();
        connection
            .execute_batch(
                "DROP INDEX IF EXISTS outbox_due;
                 DROP INDEX IF EXISTS outbox_scheduled;
                 DROP TABLE IF EXISTS outbox_raw;
                 ALTER TABLE outbox_messages ADD COLUMN raw BLOB NOT NULL DEFAULT x'';
                 INSERT INTO outbox_messages(
                     id, draft_id, revision, account, state, deadline, payload, raw, schedule_json
                 ) VALUES
                     ('o-sent', 'd1', 1, 'a@example.com', 'sent', 100, '{}', x'48656c6c6f', NULL),
                     ('o-sched', 'd2', 1, 'a@example.com', 'scheduled', 200, '{}', x'576f726c64', '{\"at\":200}');",
            )
            .unwrap();
        connection.pragma_update(None, "user_version", 141).unwrap();
        super::migrate(&mut connection).unwrap();

        let has_raw_column: bool = connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('outbox_messages') WHERE name = 'raw')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(!has_raw_column, "v142 must drop raw from outbox_messages");

        let sent_raw: Vec<u8> = connection
            .query_row(
                "SELECT raw FROM outbox_raw WHERE id = 'o-sent'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(sent_raw, b"Hello");
        let sched_raw: Vec<u8> = connection
            .query_row(
                "SELECT raw FROM outbox_raw WHERE id = 'o-sched'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(sched_raw, b"World");

        let due_plan: String = connection
            .query_row(
                "EXPLAIN QUERY PLAN
                 SELECT id FROM outbox_messages
                 WHERE deadline <= 150 AND state IN ('undo_pending','ready','scheduled','uncertain')",
                [],
                |row| row.get(3),
            )
            .unwrap();
        assert!(due_plan.contains("outbox_due"), "due plan: {due_plan}");

        let scheduled_plan: Vec<String> = connection
            .prepare(
                "EXPLAIN QUERY PLAN
                 SELECT EXISTS(SELECT 1 FROM outbox_messages WHERE schedule_json IS NOT NULL)",
            )
            .unwrap()
            .query_map([], |row| row.get(3))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert!(
            scheduled_plan
                .iter()
                .any(|detail| detail.contains("outbox_scheduled")),
            "scheduled plan: {scheduled_plan:?}"
        );

        connection
            .execute("DELETE FROM outbox_messages WHERE id = 'o-sent'", [])
            .unwrap();
        let remaining_raw: i64 = connection
            .query_row(
                "SELECT count(*) FROM outbox_raw WHERE id = 'o-sent'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(
            remaining_raw, 0,
            "deleting an outbox row must cascade to outbox_raw"
        );
    }

    #[test]
    fn a_v121_database_gains_draft_senders_and_keeps_its_queued_deletions() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(crate::schema::INITIAL_SCHEMA)
            .unwrap();
        super::migrate(&mut connection).unwrap();
        connection
            .execute_batch(
                "ALTER TABLE draft_server_links DROP COLUMN sender;
                 ALTER TABLE draft_server_deletions DROP COLUMN sender;
                 INSERT INTO draft_server_links(draft_id, account, state) VALUES ('d', 'a@example.com', 'saved');
                 INSERT INTO draft_server_deletions(account, server_id, message_id, due_at)
                     VALUES ('a@example.com', NULL, 'draft-d', 1);",
            )
            .unwrap();
        connection.pragma_update(None, "user_version", 121).unwrap();
        super::migrate(&mut connection).unwrap();

        let sender = |table: &str| -> Option<String> {
            connection
                .query_row(&format!("SELECT sender FROM {table}"), [], |row| row.get(0))
                .unwrap()
        };
        assert_eq!(sender("draft_server_links"), None);
        assert_eq!(
            sender("draft_server_deletions"),
            None,
            "a row queued before the upgrade keeps the account lookup"
        );
        connection
            .execute(
                "UPDATE draft_server_deletions SET sender='alias@other.example'",
                [],
            )
            .unwrap();
        assert_eq!(
            sender("draft_server_deletions").as_deref(),
            Some("alias@other.example")
        );
        // Running the step again over a database that has the columns is a no-op.
        connection.pragma_update(None, "user_version", 121).unwrap();
        super::migrate(&mut connection).unwrap();
    }

    #[test]
    fn a_v81_database_gains_cc_and_queues_its_mail_for_backfill() {
        // Mail stored before v82 has no separate Cc yet: it gets an empty list
        // and its thread is queued so the reindex batch can fill it in.
        let mut connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(crate::schema::INITIAL_SCHEMA)
            .unwrap();
        connection
            .execute_batch(
                "ALTER TABLE messages ADD COLUMN cc_bcc_json TEXT NOT NULL DEFAULT '[]';",
            )
            .unwrap();
        connection.pragma_update(None, "user_version", 81).unwrap();
        connection
            .pragma_update(None, "foreign_keys", false)
            .unwrap();
        connection
            .execute_batch(
                "INSERT INTO messages(id, thread_id, sender, recipients_json, sent_at, body_html, body_text, cc_bcc_json)
                 VALUES ('m1', 'thread-a', 'a@example.com', '[\"b@example.com\"]', '2026-01-01T00:00:00Z', '', '', '[\"c@example.com\"]'),
                        ('m2', 'thread-b', 'b@example.com', '[]', '2026-01-02T00:00:00Z', '', '', '[]');",
            )
            .unwrap();
        super::migrate(&mut connection).unwrap();
        let stored: Vec<(String, String)> = connection
            .prepare("SELECT cc_json, cc_bcc_json FROM messages ORDER BY id")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(
            stored,
            vec![
                ("[]".to_string(), "[\"c@example.com\"]".to_string()),
                ("[]".to_string(), "[]".to_string())
            ]
        );
        let queued: Vec<String> = connection
            .prepare("SELECT thread_id FROM pending_search_reindex ORDER BY thread_id")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(queued, vec!["thread-a", "thread-b"]);
        assert_eq!(
            connection
                .query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))
                .unwrap(),
            super::LATEST_VERSION
        );
    }

    #[test]
    fn a_v82_database_orders_its_calendar_accounts_by_when_they_were_connected() {
        // Before v83 calendar accounts were listed oldest connection first;
        // the new order keeps that, breaking ties by email.
        let mut connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(crate::schema::INITIAL_SCHEMA)
            .unwrap();
        connection
            .execute_batch(
                "ALTER TABLE messages ADD COLUMN cc_bcc_json TEXT NOT NULL DEFAULT '[]';
             ALTER TABLE messages ADD COLUMN cc_json TEXT NOT NULL DEFAULT '[]';",
            )
            .unwrap();
        connection.pragma_update(None, "user_version", 82).unwrap();
        connection
            .execute_batch(
                "INSERT INTO calendar_accounts(email, connected_at) VALUES
                     ('work@example.com', '2026-03-01T00:00:00Z'),
                     ('home@example.com', '2026-01-01T00:00:00Z'),
                     ('b@example.com', '2026-02-01T00:00:00Z'),
                     ('a@example.com', '2026-02-01T00:00:00Z');",
            )
            .unwrap();
        super::migrate(&mut connection).unwrap();
        let ordered: Vec<(String, i64)> = connection
            .prepare("SELECT email, sort_order FROM calendar_accounts ORDER BY sort_order")
            .unwrap()
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(
            ordered,
            vec![
                ("home@example.com".to_string(), 0),
                ("a@example.com".to_string(), 1),
                ("b@example.com".to_string(), 2),
                ("work@example.com".to_string(), 3),
            ]
        );
    }

    #[test]
    fn a_v84_database_keeps_its_summaries_and_gains_brief_focus_and_ai_activity() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(crate::schema::INITIAL_SCHEMA)
            .unwrap();
        super::migrate(&mut connection).unwrap();
        connection
            .execute_batch(
                "ALTER TABLE calendar_accounts DROP COLUMN availability_calendar_ids; ALTER TABLE threads DROP COLUMN summary_focus_from;
                 ALTER TABLE ai_thread_analyses DROP COLUMN focus_from;
                 DROP TABLE ai_activity;
                 INSERT INTO threads(id, provider_thread_id, subject, snippet, participants_json, last_message_at, labels_json, account_id, summary, summary_revision)
                 VALUES ('thread-a', 'a', 'A', '', '[]', '2026-01-01T00:00:00Z', '[]', 'you@example.com', '- Earlier brief', '2026-01-01T00:00:00Z');
                 INSERT INTO ai_thread_analyses(thread_id, last_message_at, analysis_json, generated_at)
                 VALUES ('thread-a', '2026-01-01T00:00:00Z', '{\"proposals\":[]}', '2026-01-01T00:00:00Z');",
            )
            .unwrap();
        connection.pragma_update(None, "user_version", 84).unwrap();
        super::migrate(&mut connection).unwrap();
        // A brief saved before focus existed reads as covering the whole thread.
        let (summary, focus): (String, Option<String>) = connection
            .query_row(
                "SELECT summary, summary_focus_from FROM threads WHERE id = 'thread-a'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!((summary.as_str(), focus), ("- Earlier brief", None));
        let analysis_focus: Option<String> = connection
            .query_row(
                "SELECT focus_from FROM ai_thread_analyses WHERE thread_id = 'thread-a'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(analysis_focus, None);
        let activity: i64 = connection
            .query_row("SELECT count(*) FROM ai_activity", [], |row| row.get(0))
            .unwrap();
        assert_eq!(activity, 0);
        assert_eq!(
            connection
                .query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))
                .unwrap(),
            super::LATEST_VERSION
        );
    }

    #[test]
    fn a_v77_database_queues_every_thread_to_rebuild_its_preview() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(crate::schema::INITIAL_SCHEMA)
            .unwrap();
        connection
            .execute_batch(
                "ALTER TABLE messages ADD COLUMN cc_bcc_json TEXT NOT NULL DEFAULT '[]';",
            )
            .unwrap();
        connection.pragma_update(None, "user_version", 77).unwrap();
        connection
            .execute_batch(
                "INSERT INTO threads(id, provider_thread_id, subject, snippet, participants_json, last_message_at, labels_json, account_id)
                 VALUES ('thread-a', 'a', 'A', 'Shutterstock &amp;zwnj', '[]', '2026-01-01T00:00:00Z', '[]', 'you@example.com'),
                        ('thread-b', 'b', 'B', 'Hello', '[]', '2026-01-02T00:00:00Z', '[]', 'you@example.com');",
            )
            .unwrap();
        super::migrate(&mut connection).unwrap();
        let queued: Vec<String> = connection
            .prepare("SELECT thread_id FROM pending_search_reindex ORDER BY thread_id")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(queued, vec!["thread-a", "thread-b"]);
        assert_eq!(
            connection
                .query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))
                .unwrap(),
            super::LATEST_VERSION
        );
    }

    #[test]
    fn a_v76_database_gains_cc_bcc_and_queues_its_mail_for_backfill() {
        // Mail stored before v77 has no Cc/Bcc yet: it gets an empty list and
        // its thread is queued so the reindex batch can fill it in.
        let mut connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(crate::schema::INITIAL_SCHEMA)
            .unwrap();
        connection.pragma_update(None, "user_version", 76).unwrap();
        connection
            .pragma_update(None, "foreign_keys", false)
            .unwrap();
        connection
            .execute_batch(
                "INSERT INTO messages(id, thread_id, sender, recipients_json, sent_at, body_html, body_text)
                 VALUES ('m1', 'thread-a', 'a@example.com', '[\"b@example.com\"]', '2026-01-01T00:00:00Z', '', ''),
                        ('m2', 'thread-a', 'b@example.com', '[]', '2026-01-02T00:00:00Z', '', ''),
                        ('m3', 'thread-b', 'c@example.com', '[]', '2026-01-03T00:00:00Z', '', '');",
            )
            .unwrap();
        super::migrate(&mut connection).unwrap();
        let cc_bcc: Vec<String> = connection
            .prepare("SELECT cc_bcc_json FROM messages ORDER BY id")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(cc_bcc, vec!["[]", "[]", "[]"]);
        let queued: Vec<String> = connection
            .prepare("SELECT thread_id FROM pending_search_reindex ORDER BY thread_id")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(queued, vec!["thread-a", "thread-b"]);
        assert_eq!(
            connection
                .query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))
                .unwrap(),
            super::LATEST_VERSION
        );
    }

    #[test]
    fn a_v88_database_queues_every_thread_to_rebuild_its_preview() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(crate::schema::INITIAL_SCHEMA)
            .unwrap();
        super::migrate(&mut connection).unwrap();
        connection
            .execute_batch(
                "INSERT INTO threads(id, provider_thread_id, subject, snippet, participants_json, last_message_at, labels_json, account_id)
                 VALUES ('thread-a', 'a', 'A', 'View this post on the web at', '[]', '2026-01-01T00:00:00Z', '[]', 'you@example.com'),
                        ('thread-b', 'b', 'B', 'Hello', '[]', '2026-01-02T00:00:00Z', '[]', 'you@example.com');",
            )
            .unwrap();
        connection.pragma_update(None, "user_version", 88).unwrap();
        super::migrate(&mut connection).unwrap();
        let queued: Vec<String> = connection
            .prepare("SELECT thread_id FROM pending_search_reindex ORDER BY thread_id")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(queued, vec!["thread-a", "thread-b"]);
        assert_eq!(
            connection
                .query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))
                .unwrap(),
            super::LATEST_VERSION
        );
    }

    #[test]
    fn a_v80_database_queues_every_thread_to_recheck_its_plain_text() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(crate::schema::INITIAL_SCHEMA)
            .unwrap();
        super::migrate(&mut connection).unwrap();
        connection
            .execute_batch(
                "INSERT INTO threads(id, provider_thread_id, subject, snippet, participants_json, last_message_at, labels_json, account_id)
                 VALUES ('thread-a', 'a', 'A', '${H1-Headline-Text}', '[]', '2026-01-01T00:00:00Z', '[]', 'you@example.com'),
                        ('thread-b', 'b', 'B', 'Hello', '[]', '2026-01-02T00:00:00Z', '[]', 'you@example.com');",
            )
            .unwrap();
        connection.execute_batch("ALTER TABLE calendar_accounts DROP COLUMN availability_calendar_ids; ALTER TABLE messages DROP COLUMN cc_json; ALTER TABLE calendar_accounts DROP COLUMN sort_order; ALTER TABLE threads DROP COLUMN summary_focus_from; ALTER TABLE ai_thread_analyses DROP COLUMN focus_from; DROP TABLE ai_activity;").unwrap();
        connection.pragma_update(None, "user_version", 80).unwrap();
        super::migrate(&mut connection).unwrap();
        let queued: Vec<String> = connection
            .prepare("SELECT thread_id FROM pending_search_reindex ORDER BY thread_id")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(queued, vec!["thread-a", "thread-b"]);
        assert_eq!(
            connection
                .query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))
                .unwrap(),
            super::LATEST_VERSION
        );
    }

    #[test]
    fn migrate_refuses_a_database_older_than_the_baseline() {
        // The historical chain is retired: a database stamped below the
        // baseline can no longer be upgraded in-app and must be refused with
        // guidance toward the converter, rather than silently mis-migrated.
        let mut connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(crate::schema::INITIAL_SCHEMA)
            .unwrap();
        connection.pragma_update(None, "user_version", 60).unwrap();
        let error = super::migrate(&mut connection).unwrap_err();
        assert!(
            error.contains("v60") && error.contains("threestrands-cli"),
            "a pre-baseline database should be refused with converter guidance, got: {error}"
        );
        // The refusal must not have advanced the version.
        assert_eq!(
            connection
                .query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))
                .unwrap(),
            60
        );
    }

    #[test]
    fn migrate_refuses_a_database_newer_than_the_baseline() {
        // A database from a newer build (version above the baseline) is also
        // refused rather than run against a schema this build does not know.
        let mut connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(crate::schema::INITIAL_SCHEMA)
            .unwrap();
        connection
            .pragma_update(None, "user_version", super::LATEST_VERSION + 1)
            .unwrap();
        let error = super::migrate(&mut connection).unwrap_err();
        assert!(
            error.contains("newer"),
            "a future-version database should be refused, got: {error}"
        );
    }

    #[test]
    fn v143_backfills_sender_email_and_indexes_it() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(crate::schema::INITIAL_SCHEMA)
            .unwrap();
        // Run migrations up to v142 by temporarily stamping version 74 and
        // running everything except v143, or run migrate() then drop back to v142
        // is harder—instead walk MIGRATIONS < 143 directly.
        {
            let tx = connection.transaction().unwrap();
            for &(version, step) in super::MIGRATIONS {
                if version < 143 {
                    step(&tx).unwrap();
                }
            }
            tx.execute(
                "INSERT INTO threads(id, provider_thread_id, subject, snippet, participants_json, last_message_at, account_id)
                 VALUES ('t1', 'p1', 'Hello', '', '[]', '2026-10-01T00:00:00Z', 'you@example.com')",
                [],
            )
            .unwrap();
            tx.execute(
                "INSERT INTO messages(id, thread_id, sender, recipients_json, sent_at, body_html, body_text)
                 VALUES ('m1', 't1', 'Launch News <News@Launch.example>', '[]', '2026-10-01T00:00:00Z', '', '')",
                [],
            )
            .unwrap();
            tx.pragma_update(None, "user_version", 142).unwrap();
            tx.commit().unwrap();
        }

        super::migrate(&mut connection).unwrap();

        let email: String = connection
            .query_row(
                "SELECT sender_email FROM messages WHERE id = 'm1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(email, "news@launch.example");

        let plan: String = connection
            .query_row(
                "EXPLAIN QUERY PLAN SELECT sent_at FROM messages
                 WHERE sender_email = 'news@launch.example' AND sent_at < '2026-10-02T00:00:00Z' AND id <> 'm2'
                 ORDER BY sent_at ASC, id ASC LIMIT 1",
                [],
                |r| r.get(3),
            )
            .unwrap();
        assert!(
            plan.contains("messages_sender_email"),
            "expected messages_sender_email index in query plan, got: {plan}"
        );
    }

    #[test]
    fn v146_creates_promise_verifications_table() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(crate::schema::INITIAL_SCHEMA)
            .unwrap();
        {
            let tx = connection.transaction().unwrap();
            for &(version, step) in super::MIGRATIONS {
                if version < 146 {
                    step(&tx).unwrap();
                }
            }
            tx.pragma_update(None, "user_version", 145).unwrap();
            tx.commit().unwrap();
        }

        super::migrate(&mut connection).unwrap();

        let exists: bool = connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'promise_verifications')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(exists);

        connection
            .execute(
                "INSERT INTO threads(id, provider_thread_id, subject, snippet, participants_json, last_message_at, account_id)
                 VALUES ('t1', 'p1', 'Hello', '', '[]', '2026-10-01T00:00:00Z', 'you@example.com')",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO messages(id, thread_id, sender, recipients_json, sent_at, body_html, body_text)
                 VALUES ('m1', 't1', 'you@example.com', '[]', '2026-10-01T00:00:00Z', '', '')",
                [],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO promise_verifications(message_id, is_commitment, prompt_version, model, verified_at)
                 VALUES ('m1', 1, 1, 'gpt-4o-mini', '2026-10-01T00:00:00Z')",
                [],
            )
            .unwrap();
        connection
            .execute("DELETE FROM messages WHERE id = 'm1'", [])
            .unwrap();
        let remaining: i64 = connection
            .query_row("SELECT COUNT(*) FROM promise_verifications", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(remaining, 0);
    }

    #[test]
    fn v158_creates_client_storage_table_and_is_idempotent() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(crate::schema::INITIAL_SCHEMA)
            .unwrap();
        {
            let tx = connection.transaction().unwrap();
            for &(version, step) in super::MIGRATIONS {
                if version < 158 {
                    step(&tx).unwrap();
                }
            }
            tx.pragma_update(None, "user_version", 157).unwrap();
            tx.commit().unwrap();
        }

        super::migrate(&mut connection).unwrap();
        super::migrate(&mut connection).unwrap();

        let exists: bool = connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'client_storage')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(exists);

        connection
            .execute(
                "INSERT INTO client_storage(key, value, updated_at)
                 VALUES ('threestrands.theme', 'dark', '2026-12-17T00:00:00Z')",
                [],
            )
            .unwrap();
        let value: String = connection
            .query_row(
                "SELECT value FROM client_storage WHERE key = 'threestrands.theme'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(value, "dark");
    }
}
