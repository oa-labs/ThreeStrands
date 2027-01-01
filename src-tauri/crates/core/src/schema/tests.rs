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
            let mut connection = if version == super::LATEST_VERSION {
                let connection = migrated();
                connection
                    .execute(
                        "DELETE FROM compose_settings WHERE key='retention_days_default'",
                        [],
                    )
                    .unwrap();
                connection
            } else {
                let connection = Connection::open_in_memory().unwrap();
                connection.execute_batch(super::INITIAL_SCHEMA).unwrap();
                connection
                    .pragma_update(None, "user_version", version)
                    .unwrap();
                connection
            };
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
    "table:message_verification",
    "table:message_smime_verification",
    "table:smime_certificates",
    "table:signing_preferences",
    "table:task_attachments",
    "index:task_attachments_by_task",
    "table:task_attachment_data",
    "table:task_attachment_objects",
    "table:mcp_tokens",
    "index:mcp_tokens_by_state",
    "table:mcp_proposals",
    "index:mcp_proposals_by_state",
    "index:mcp_proposals_by_account",
    "table:snooze_aliases",
    "index:snooze_aliases_logical",
    "table:microsoft_oauth_clients",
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
    let mut connection = migrated();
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
    let mut connection = migrated();
    connection.execute_batch("DROP TABLE imap_label_snapshots; PRAGMA user_version=97;
            CREATE TABLE imap_bodies(account_id TEXT,message_id TEXT,raw BLOB,size INTEGER,fetched_at INTEGER);
            INSERT INTO imap_message_identities VALUES('me@example.com','gmail-message-id','7b','stable-message');
            INSERT INTO imap_bodies VALUES('me@example.com','stable-message',x'616263',3,1);").unwrap();
    // Exercise v98 itself. The production upgrade's later v139 step
    // relocates the raw body to the separate cache.
    let tx = connection.transaction().unwrap();
    super::v075_v100::to_v98(&tx).unwrap();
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
    let mut connection = migrated();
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
    let mut connection = migrated();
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
    let mut connection = migrated();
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
    let mut connection = migrated();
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
    let mut connection = migrated();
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
    let mut connection = migrated();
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
    let mut connection = migrated();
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
            .prepare("SELECT instance_id || ':' || kind FROM sync_transports ORDER BY instance_id")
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
    let mut connection = migrated();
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
    let mut connection = migrated();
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
    let mut connection = migrated();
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
    let mut connection = migrated();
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
    let mut connection = migrated();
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
    let mut connection = migrated();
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
    let mut connection = migrated();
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
    let mut connection = migrated();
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
fn v160_rebuilds_agent_proposals_to_accept_draft_follow_up_and_keeps_rows() {
    let mut connection = migrated();
    connection
        .execute_batch(
            "INSERT INTO accounts(email, color, status, sort_order, connected_at, provider) VALUES('me@example.com','#000','connected',0,'2026-01-01T00:00:00Z','gmail');
             INSERT INTO threads(id, provider_thread_id, subject, snippet, participants_json, last_message_at, labels_json, account_id)
                 VALUES('t160','t160','Hi','','[]','2026-11-01T00:00:00Z','[]','me@example.com');
             INSERT INTO inbox_agent_proposals(id, agent_id, account_id, thread_id, thread_revision, kind, state, headline, reason, payload_json, evidence_json, created_at, updated_at)
                 VALUES('p160','stale_reads','me@example.com','t160','2026-11-01T00:00:00Z','archive_with_summary','expired','H','R','{}','[]',1,1);
             PRAGMA user_version=159;",
        )
        .unwrap();
    super::migrate(&mut connection).unwrap();
    let (state, headline): (String, String) = connection
        .query_row(
            "SELECT state, headline FROM inbox_agent_proposals WHERE id='p160'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!((state.as_str(), headline.as_str()), ("expired", "H"));
    connection
        .execute(
            "INSERT INTO inbox_agent_proposals(id, agent_id, account_id, thread_id, thread_revision, kind, state, headline, reason, payload_json, evidence_json, created_at, updated_at)
             VALUES('p2','unanswered_sent','me@example.com','t160','2026-11-01T00:00:00Z','draft_follow_up','pending','H','R','{}','[]',1,1)",
            [],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO inbox_agent_proposals(id, agent_id, account_id, thread_id, thread_revision, kind, state, headline, reason, payload_json, evidence_json, created_at, updated_at)
             VALUES('p3','unanswered_sent','me@example.com','t160','2026-11-02T00:00:00Z','draft_follow_up','expired','H','R','{}','[]',1,1)",
            [],
        )
        .unwrap();
    let duplicate = connection.execute(
        "INSERT INTO inbox_agent_proposals(id, agent_id, account_id, thread_id, thread_revision, kind, state, headline, reason, payload_json, evidence_json, created_at, updated_at)
         VALUES('p4','unanswered_sent','me@example.com','t160','2026-11-01T00:00:00Z','draft_follow_up','pending','H','R','{}','[]',1,1)",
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
        assert!(exists, "missing {index}");
    }
    super::migrate(&mut connection).unwrap();
}

#[test]
fn v161_adds_message_verification_with_cascade() {
    let mut connection = migrated();
    connection
        .execute_batch(
            "INSERT INTO accounts(email, color, status, sort_order, connected_at, provider) VALUES('me@example.com','#000','connected',0,'2026-01-01T00:00:00Z','gmail');
             INSERT INTO threads(id, provider_thread_id, subject, snippet, participants_json, last_message_at, labels_json, account_id)
                 VALUES('t161','t161','Hi','','[]','2026-11-01T00:00:00Z','[]','me@example.com');
             INSERT INTO messages(id, thread_id, sender, recipients_json, sent_at, body_html, body_text)
                 VALUES('m161','t161','news@launch.example','[]','2026-11-01T00:00:00Z','','');
             INSERT INTO messages(id, thread_id, sender, recipients_json, sent_at, body_html, body_text)
                 VALUES('m161c','t161','news@launch.example','[]','2026-11-01T00:00:00Z','','');
             PRAGMA user_version=160;",
        )
        .unwrap();
    super::migrate(&mut connection).unwrap();
    connection
        .execute(
            "INSERT INTO message_verification(message_id, dkim_summary, dkim_neutral_reason, dmarc, from_domain, signer_domains, signatures, one_click_url, verified_at)
             VALUES('m161','aligned_pass',NULL,'pass','launch.example','[\"launch.example\"]','[]',NULL,'2026-11-01T00:00:00Z')",
            [],
        )
        .unwrap();
    let (summary, dmarc): (String, Option<String>) = connection
        .query_row(
            "SELECT dkim_summary, dmarc FROM message_verification WHERE message_id='m161'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(
        (summary.as_str(), dmarc.as_deref()),
        ("aligned_pass", Some("pass"))
    );
    for bad in [
        "INSERT INTO message_verification(message_id, dkim_summary, signer_domains, signatures, verified_at) VALUES('m161c','bogus','[]','[]','2026-11-01T00:00:00Z')",
        "INSERT INTO message_verification(message_id, dkim_summary, dmarc, signer_domains, signatures, verified_at) VALUES('m161c','neutral','fail','[]','[]','2026-11-01T00:00:00Z')",
    ] {
        assert!(connection.execute(bad, []).is_err(), "{bad}");
    }
    connection.execute_batch("PRAGMA foreign_keys=ON").unwrap();
    connection
        .execute("DELETE FROM messages WHERE id='m161'", [])
        .unwrap();
    let remaining: i64 = connection
        .query_row(
            "SELECT count(*) FROM message_verification WHERE message_id='m161'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(remaining, 0, "the verdict goes with its message");

    // Account removal deletes the thread, which cascades to the message
    // and on to the verdict.
    connection
        .execute_batch(
            "INSERT INTO messages(id, thread_id, sender, recipients_json, sent_at, body_html, body_text)
                 VALUES('m161b','t161','news@launch.example','[]','2026-11-01T00:00:00Z','','');
             INSERT INTO message_verification(message_id, dkim_summary, signer_domains, signatures, verified_at)
                 VALUES('m161b','neutral','[]','[]','2026-11-01T00:00:00Z');
             DELETE FROM threads WHERE id='t161';",
        )
        .unwrap();
    let remaining: i64 = connection
        .query_row(
            "SELECT count(*) FROM message_verification WHERE message_id='m161b'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(remaining, 0, "the verdict goes with its account");
    super::migrate(&mut connection).unwrap();
}

#[test]
fn v162_adds_message_smime_verification_with_cascade() {
    let mut connection = migrated();
    connection
        .execute_batch(
            "INSERT INTO accounts(email, color, status, sort_order, connected_at, provider) VALUES('me@example.com','#000','connected',0,'2026-01-01T00:00:00Z','gmail');
             INSERT INTO threads(id, provider_thread_id, subject, snippet, participants_json, last_message_at, labels_json, account_id)
                 VALUES('t162','t162','Hi','','[]','2026-11-01T00:00:00Z','[]','me@example.com');
             INSERT INTO messages(id, thread_id, sender, recipients_json, sent_at, body_html, body_text)
                 VALUES('m162','t162','alice@example.com','[]','2026-11-01T00:00:00Z','','');
             INSERT INTO messages(id, thread_id, sender, recipients_json, sent_at, body_html, body_text)
                 VALUES('m162c','t162','alice@example.com','[]','2026-11-01T00:00:00Z','','');
             PRAGMA user_version=161;",
        )
        .unwrap();
    super::migrate(&mut connection).unwrap();
    connection
        .execute(
            "INSERT INTO message_smime_verification(message_id, kind, status, signers, verified_at)
             VALUES('m162','detachedSigned','trusted','[]','2026-11-01T00:00:00Z')",
            [],
        )
        .unwrap();
    let (kind, status): (String, String) = connection
        .query_row(
            "SELECT kind, status FROM message_smime_verification WHERE message_id='m162'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(
        (kind.as_str(), status.as_str()),
        ("detachedSigned", "trusted")
    );
    for bad in [
        "INSERT INTO message_smime_verification(message_id, kind, status, signers, verified_at) VALUES('m162c','signed','trusted','[]','2026-11-01T00:00:00Z')",
        "INSERT INTO message_smime_verification(message_id, kind, status, signers, verified_at) VALUES('m162c','encrypted','notChecked','[]','2026-11-01T00:00:00Z')",
        "INSERT INTO message_smime_verification(message_id, kind, status, signers, verified_at) VALUES('m162c','opaqueSigned','bogus','[]','2026-11-01T00:00:00Z')",
    ] {
        assert!(connection.execute(bad, []).is_err(), "{bad}");
    }
    connection.execute_batch("PRAGMA foreign_keys=ON").unwrap();
    connection
        .execute("DELETE FROM messages WHERE id='m162'", [])
        .unwrap();
    let remaining: i64 = connection
        .query_row(
            "SELECT count(*) FROM message_smime_verification WHERE message_id='m162'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(remaining, 0, "the verdict goes with its message");

    // Account removal deletes the thread, which cascades to the message
    // and on to the verdict.
    connection
        .execute_batch(
            "INSERT INTO messages(id, thread_id, sender, recipients_json, sent_at, body_html, body_text)
                 VALUES('m162b','t162','alice@example.com','[]','2026-11-01T00:00:00Z','','');
             INSERT INTO message_smime_verification(message_id, kind, status, signers, verified_at)
                 VALUES('m162b','opaqueSigned','invalidSignature','[]','2026-11-01T00:00:00Z');
             DELETE FROM threads WHERE id='t162';",
        )
        .unwrap();
    let remaining: i64 = connection
        .query_row(
            "SELECT count(*) FROM message_smime_verification WHERE message_id='m162b'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(remaining, 0, "the verdict goes with its account");
    super::migrate(&mut connection).unwrap();
}

#[test]
fn v163_adds_smime_certificates_that_outlive_their_source_message() {
    let mut connection = migrated();
    connection
        .execute_batch(
            "INSERT INTO accounts(email, color, status, sort_order, connected_at, provider) VALUES('me@example.com','#000','connected',0,'2026-01-01T00:00:00Z','gmail');
             INSERT INTO threads(id, provider_thread_id, subject, snippet, participants_json, last_message_at, labels_json, account_id)
                 VALUES('t163','t163','Hi','','[]','2026-11-01T00:00:00Z','[]','me@example.com');
             INSERT INTO messages(id, thread_id, sender, recipients_json, sent_at, body_html, body_text)
                 VALUES('m163','t163','alice@example.com','[]','2026-11-01T00:00:00Z','','');
             PRAGMA user_version=162;",
        )
        .unwrap();
    super::migrate(&mut connection).unwrap();
    connection
        .execute(
            "INSERT INTO smime_certificates(account_id, email, sha256_fingerprint, certificate_der, subject, issuer, not_before, not_after, first_seen_at, last_seen_at, source_message_id)
             VALUES('me@example.com','alice@example.com','ab',x'01','CN=Alice','CN=CA','2026-01-01T00:00:00Z','2036-01-01T00:00:00Z','2026-11-01T00:00:00Z','2026-11-01T00:00:00Z','m163')",
            [],
        )
        .unwrap();
    // The (account, email, fingerprint) key rejects a duplicate.
    assert!(connection
        .execute(
            "INSERT INTO smime_certificates(account_id, email, sha256_fingerprint, certificate_der, subject, issuer, not_before, not_after, first_seen_at, last_seen_at, source_message_id)
             VALUES('me@example.com','alice@example.com','ab',x'02','CN=Alice','CN=CA','2026-01-01T00:00:00Z','2036-01-01T00:00:00Z','2026-11-01T00:00:00Z','2026-11-01T00:00:00Z',NULL)",
            [],
        )
        .is_err());
    connection.execute_batch("PRAGMA foreign_keys=ON").unwrap();
    // A source message that does not exist is rejected.
    assert!(connection
        .execute(
            "INSERT INTO smime_certificates(account_id, email, sha256_fingerprint, certificate_der, subject, issuer, not_before, not_after, first_seen_at, last_seen_at, source_message_id)
             VALUES('me@example.com','alice@example.com','cd',x'01','CN=Alice','CN=CA','2026-01-01T00:00:00Z','2036-01-01T00:00:00Z','2026-11-01T00:00:00Z','2026-11-01T00:00:00Z','ghost')",
            [],
        )
        .is_err());
    // Deleting the source message keeps the certificate, with a NULL source.
    connection
        .execute("DELETE FROM messages WHERE id='m163'", [])
        .unwrap();
    let source: Option<String> = connection
        .query_row(
            "SELECT source_message_id FROM smime_certificates WHERE sha256_fingerprint='ab'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(source, None, "the certificate outlives its source message");
    super::migrate(&mut connection).unwrap();
}

#[test]
fn v164_adds_signing_preferences_keyed_by_account_and_address() {
    let mut connection = migrated();
    // Back to v163, keeping the tables that later migrations change.
    connection
        .execute_batch(
            "DROP TABLE signing_preferences;
             INSERT INTO accounts(email, color, status, sort_order, connected_at, provider) VALUES('me@example.com','#000','connected',0,'2026-01-01T00:00:00Z','gmail');
             PRAGMA user_version=163;",
        )
        .unwrap();
    assert!(connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='signing_preferences')",
            [],
            |r| r.get::<_, i64>(0),
        )
        .unwrap()
        == 0);
    super::migrate(&mut connection).unwrap();
    connection
        .execute(
            "INSERT INTO signing_preferences(account_id, address, sign_by_default, certificate_fingerprint)
             VALUES('me@example.com','me@example.com',1,'ab')",
            [],
        )
        .unwrap();
    // The (account, address) key rejects a duplicate.
    assert!(connection
        .execute(
            "INSERT INTO signing_preferences(account_id, address, sign_by_default, certificate_fingerprint)
             VALUES('me@example.com','me@example.com',0,NULL)",
            [],
        )
        .is_err());
    // A different sending address on the same account is its own row.
    connection
        .execute(
            "INSERT INTO signing_preferences(account_id, address, sign_by_default, certificate_fingerprint)
             VALUES('me@example.com','alias@example.com',0,NULL)",
            [],
        )
        .unwrap();
    super::migrate(&mut connection).unwrap();
}

#[test]
fn v165_adds_review_dismissed_at_to_meeting_recordings_and_keeps_rows() {
    let mut connection = migrated();
    // Back the database up to v164 without the column, with a recording in it.
    connection
        .execute_batch(
            "ALTER TABLE meeting_recordings DROP COLUMN review_dismissed_at;
             INSERT INTO meeting_recordings(id,title,started_at,state,audio_dir)
             VALUES('r165','Sync','2026-11-27T10:00:00Z','transcribed','/a/r165');
             PRAGMA user_version=164;",
        )
        .unwrap();
    let has_column = |connection: &Connection| -> bool {
        connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('meeting_recordings') WHERE name='review_dismissed_at')",
                [],
                |r| r.get(0),
            )
            .unwrap()
    };
    assert!(!has_column(&connection));
    super::migrate(&mut connection).unwrap();
    assert!(has_column(&connection));
    let dismissed_at = |connection: &Connection| -> Option<String> {
        connection
            .query_row(
                "SELECT review_dismissed_at FROM meeting_recordings WHERE id='r165'",
                [],
                |r| r.get(0),
            )
            .unwrap()
    };
    assert_eq!(
        dismissed_at(&connection),
        None,
        "existing recordings start undismissed"
    );
    let title: String = connection
        .query_row(
            "SELECT title FROM meeting_recordings WHERE id='r165'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(title, "Sync", "existing rows are kept");
    connection
        .execute(
            "UPDATE meeting_recordings SET review_dismissed_at='2026-11-27T12:00:00Z' WHERE id='r165'",
            [],
        )
        .unwrap();
    // Re-running the guarded migration keeps the stamped dismissal.
    connection
        .execute_batch("PRAGMA user_version=164;")
        .unwrap();
    super::migrate(&mut connection).unwrap();
    assert_eq!(
        dismissed_at(&connection).as_deref(),
        Some("2026-11-27T12:00:00Z")
    );
}

#[test]
fn v166_adds_cache_token_columns_to_ai_usage_and_keeps_rows() {
    let mut connection = migrated();
    // Back the database up to v165 without the columns, with a usage row.
    connection
        .execute_batch(
            "ALTER TABLE ai_usage DROP COLUMN cache_read_input_tokens;
             ALTER TABLE ai_usage DROP COLUMN cache_creation_input_tokens;
             INSERT INTO ai_usage(day,provider,model,requests,input_tokens,output_tokens,reported_cost_requests,reported_cost_usd)
             VALUES('2026-12-26','openai','gpt-4o',2,1500,300,1,0.0125);
             PRAGMA user_version=165;",
        )
        .unwrap();
    let has_column = |connection: &Connection, column: &str| -> bool {
        connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('ai_usage') WHERE name=?1)",
                [column],
                |r| r.get(0),
            )
            .unwrap()
    };
    assert!(!has_column(&connection, "cache_read_input_tokens"));
    assert!(!has_column(&connection, "cache_creation_input_tokens"));
    super::migrate(&mut connection).unwrap();
    assert!(has_column(&connection, "cache_read_input_tokens"));
    assert!(has_column(&connection, "cache_creation_input_tokens"));
    let row: (i64, i64, i64) = connection
        .query_row(
            "SELECT input_tokens, cache_read_input_tokens, cache_creation_input_tokens FROM ai_usage WHERE provider='openai'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(
        row,
        (1500, 0, 0),
        "existing rows start with zero cache tokens"
    );
    // Re-running the guarded migration keeps recorded cache counts.
    connection
        .execute(
            "UPDATE ai_usage SET cache_read_input_tokens=42, cache_creation_input_tokens=13 WHERE provider='openai'",
            [],
        )
        .unwrap();
    connection
        .execute_batch("PRAGMA user_version=165;")
        .unwrap();
    super::migrate(&mut connection).unwrap();
    let row: (i64, i64) = connection
        .query_row(
            "SELECT cache_read_input_tokens, cache_creation_input_tokens FROM ai_usage WHERE provider='openai'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(row, (42, 13));
}

#[test]
fn v167_adds_task_attachment_tables_and_keeps_existing_tasks() {
    let mut connection = migrated();
    // Back the database up to v166 without the new tables, with a task.
    connection
        .execute_batch(
            "DROP TABLE task_attachment_objects;
             DROP TABLE task_attachment_data;
             DROP INDEX task_attachments_by_task;
             DROP TABLE task_attachments;
             INSERT INTO accounts(email,color,status,sort_order,connected_at,provider)
                 VALUES('me@example.com','#000','connected',0,'now','gmail');
             INSERT INTO tasks(id,account_id,title,kind,due_kind,status,created_at,updated_at)
                 VALUES('task-167','me@example.com','Existing','action','none','open','now','now');
             PRAGMA user_version=166;",
        )
        .unwrap();
    let objects = schema_objects(&connection);
    for object in [
        "table:task_attachments",
        "index:task_attachments_by_task",
        "table:task_attachment_data",
        "table:task_attachment_objects",
    ] {
        assert!(
            !objects.iter().any(|o| o == object),
            "{object} must be absent at v166"
        );
    }
    super::migrate(&mut connection).unwrap();
    assert_eq!(
        connection
            .query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))
            .unwrap(),
        super::LATEST_VERSION
    );
    let objects = schema_objects(&connection);
    for object in [
        "table:task_attachments",
        "index:task_attachments_by_task",
        "table:task_attachment_data",
        "table:task_attachment_objects",
    ] {
        assert!(
            objects.iter().any(|o| o == object),
            "{object} must exist after v167"
        );
    }
    let columns: Vec<String> = {
        let mut statement = connection
            .prepare("SELECT name FROM pragma_table_info('task_attachments')")
            .unwrap();
        statement
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    assert_eq!(
        columns,
        [
            "id",
            "task_id",
            "name",
            "mime_type",
            "size",
            "sha256",
            "created_at",
            "source_message_id",
            "source_attachment_id",
            "sealed_by",
            "index_cid",
            "fetch_attempts",
            "fetch_after",
            "fetch_error",
        ]
    );
    let title: String = connection
        .query_row("SELECT title FROM tasks WHERE id='task-167'", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(title, "Existing", "existing tasks are kept");
    // The guarded migration is idempotent.
    connection
        .execute_batch("PRAGMA user_version=166;")
        .unwrap();
    super::migrate(&mut connection).unwrap();
    assert_eq!(
        connection
            .query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))
            .unwrap(),
        super::LATEST_VERSION
    );
}

#[test]
fn v130_rebuilds_agent_proposals_to_accept_digest_item_and_keeps_rows() {
    let mut connection = migrated();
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
    let mut connection = migrated();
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
    let mut connection = migrated();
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
                &format!(
                    "SELECT EXISTS(SELECT 1 FROM pragma_table_info('{table}') WHERE name='{col}')"
                ),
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
    let mut connection = migrated();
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

/// Copies a migrated in-memory database into a fresh connection and re-applies
/// the connection pragmas from `INITIAL_SCHEMA`.
fn copy_schema_database(source: &Connection) -> Connection {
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
    destination
        .execute_batch(
            "PRAGMA foreign_keys = ON; PRAGMA synchronous = NORMAL; \
             PRAGMA secure_delete = ON; PRAGMA busy_timeout = 5000; \
             PRAGMA wal_autocheckpoint = 8192; PRAGMA journal_size_limit = 67108864;",
        )
        .unwrap();
    destination
}

/// A fully migrated database, for tests that rewind one migration's
/// effect and run that single step again. Migrates once per test binary and
/// copies the template via SQLite's online backup.
fn migrated() -> Connection {
    static TEMPLATE: std::sync::OnceLock<std::sync::Mutex<Connection>> = std::sync::OnceLock::new();
    let template = TEMPLATE.get_or_init(|| {
        let mut connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(super::INITIAL_SCHEMA).unwrap();
        super::migrate(&mut connection).unwrap();
        std::sync::Mutex::new(connection)
    });
    let source = template.lock().unwrap_or_else(|e| e.into_inner());
    copy_schema_database(&source)
}

fn run_step(connection: &mut Connection, step: fn(&rusqlite::Transaction) -> Result<(), String>) {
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
    run_step(&mut connection, super::v101_v125::to_v124);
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
    run_step(&mut connection, super::v101_v125::to_v124);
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
    run_step(&mut connection, super::v075_v100::to_v90);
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
    run_step(&mut connection, super::v101_v125::to_v116);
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
    run_step(&mut connection, super::v101_v125::to_v116);
}

#[test]
fn v125_adds_an_unplaced_board_rank_and_keeps_tasks() {
    let mut connection = migrated();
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
    let mut connection = migrated();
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
    let mut connection = migrated();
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
    let mut connection = migrated();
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
    let mut connection = migrated();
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
    let mut connection = migrated();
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
    let (id, authenticated, source, origins): (String, bool, String, String) = connection
        .query_row(
            "SELECT id,authenticated,source_message_id,link_origins FROM sender_delivery_patterns",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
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
    let mut connection = migrated();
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
    let mut connection = migrated();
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
    let connection = migrated();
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
    let mut connection = migrated();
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
    let connection = migrated();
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
    let mut connection = migrated();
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
    let mut connection = migrated();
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
    let mut connection = migrated();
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
    let mut connection = migrated();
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
    let mut connection = migrated();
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
    let mut connection = migrated();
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
        .execute_batch("ALTER TABLE messages ADD COLUMN cc_bcc_json TEXT NOT NULL DEFAULT '[]';")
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
    let mut connection = migrated();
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
        .execute_batch("ALTER TABLE messages ADD COLUMN cc_bcc_json TEXT NOT NULL DEFAULT '[]';")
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
    let mut connection = migrated();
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
    let mut connection = migrated();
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

#[test]
fn v159_adds_body_prose_to_note_search_and_is_idempotent() {
    let mut connection = Connection::open_in_memory().unwrap();
    connection
        .execute_batch(crate::schema::INITIAL_SCHEMA)
        .unwrap();
    {
        let tx = connection.transaction().unwrap();
        for &(version, step) in super::MIGRATIONS {
            if version < 159 {
                step(&tx).unwrap();
            }
        }
        tx.execute_batch(
            "DROP TABLE IF EXISTS note_search;
             CREATE VIRTUAL TABLE note_search USING fts5(
                 note_id UNINDEXED,
                 title,
                 body,
                 tokenize = 'unicode61 remove_diacritics 2'
             );",
        )
        .unwrap();
        tx.execute(
            "INSERT INTO notes(id, title, title_key, body, daily_date, created_at, updated_at, trashed, trashed_at, sync_bytes, authored_title, starred, exclude_from_ai)
             VALUES ('n1', 'Log', 'log', 'Discussed roadmap for [[Consultancy Forum]]', NULL, '2026-12-20T00:00:00Z', '2026-12-20T00:00:00Z', 0, NULL, 100, 'Log', 0, 0)",
            [],
        )
        .unwrap();
        tx.execute(
            "INSERT INTO note_search(note_id, title, body) VALUES ('n1', 'Log', 'Discussed roadmap for Consultancy Forum')",
            [],
        )
        .unwrap();
        tx.pragma_update(None, "user_version", 158).unwrap();
        tx.commit().unwrap();
    }

    super::migrate(&mut connection).unwrap();
    super::migrate(&mut connection).unwrap();

    let has_body_prose: bool = connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('note_search') WHERE name='body_prose')",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(has_body_prose);

    let (body_prose, body): (String, String) = connection
        .query_row(
            "SELECT body_prose, body FROM note_search WHERE note_id = 'n1'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(body_prose, "Discussed roadmap for");
    assert_eq!(body, "Discussed roadmap for Consultancy Forum");
}

#[test]
fn v169_creates_mcp_proposals_and_is_idempotent() {
    let mut connection = Connection::open_in_memory().unwrap();
    connection
        .execute_batch(crate::schema::INITIAL_SCHEMA)
        .unwrap();
    {
        let tx = connection.transaction().unwrap();
        for &(version, step) in super::MIGRATIONS {
            if version < 169 {
                step(&tx).unwrap();
            }
        }
        tx.pragma_update(None, "user_version", 168).unwrap();
        tx.commit().unwrap();
    }

    super::migrate(&mut connection).unwrap();
    super::migrate(&mut connection).unwrap();

    let version: i64 = connection
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, super::LATEST_VERSION);

    let bad_kind = connection.execute(
        "INSERT INTO mcp_proposals(id, kind, state, account_id, client_name, client_version, title, summary, payload_json, created_at, updated_at, expires_at)
         VALUES ('p1', 'invalid_kind', 'pending', 'me@example.com', 'Bot', '1.0', 'T', 'S', '{}', '2026-12-27T00:00:00Z', '2026-12-27T00:00:00Z', '2027-01-03T00:00:00Z')",
        [],
    );
    assert!(bad_kind.is_err());

    let bad_state = connection.execute(
        "INSERT INTO mcp_proposals(id, kind, state, account_id, client_name, client_version, title, summary, payload_json, created_at, updated_at, expires_at)
         VALUES ('p2', 'send_draft', 'invalid_state', 'me@example.com', 'Bot', '1.0', 'T', 'S', '{}', '2026-12-27T00:00:00Z', '2026-12-27T00:00:00Z', '2027-01-03T00:00:00Z')",
        [],
    );
    assert!(bad_state.is_err());
}

#[test]
fn v170_queues_reprojection_for_legacy_unset_contact_locations_and_sender_names() {
    let mut connection = migrated();
    connection.pragma_update(None, "user_version", 169).unwrap();
    connection
        .execute_batch(
            r#"INSERT INTO sync_values(entity_type, entity_id, field, device_id, counter, lamport, value)
             VALUES ('contact', 'c1', 'location', 'a', 1, 1, '"North Office"'),
                    ('contact', 'c1', 'location', 'b', 1, 2, NULL),
                    ('mail_account', 'a1', 'displayName', 'a', 1, 1, '""'),
                    ('mail_account', 'a1', 'displayName', 'b', 1, 2, 'null'),
                    ('contact', 'c2', 'location', 'a', 1, 1, 'null'),
                    ('contact', 'c2', 'location', 'b', 1, 2, NULL),
                    ('calendar_account', 'ca1', 'sortOrder', 'a', 1, 1, '4'),
                    ('calendar_account', 'ca1', 'sortOrder', 'b', 1, 2, 'null');"#,
        )
        .unwrap();

    super::migrate(&mut connection).unwrap();
    let mut query = connection
        .prepare("SELECT entity_id FROM pending_entity_materializations ORDER BY entity_id")
        .unwrap();
    let queued: Vec<String> = query
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(queued, ["a1", "c1"]);
}

#[test]
fn a_v171_device_leaves_its_protocol_5_sync_group_and_keeps_v1_org_channels() {
    let mut connection = migrated();
    connection
        .execute_batch(
            "INSERT OR REPLACE INTO sync_spaces(id, active_epoch, recovery_public_key, lamport, enabled, recovery_x25519_public, recovery_mlkem_public)
                 VALUES ('default', 3, x'01', 12, 1, x'02', x'07');
             INSERT INTO sync_epoch_history(key_epoch, activated_at, source_cid) VALUES
                 (0, '2026-11-01T00:00:00Z', 'cid-0'), (3, '2026-11-03T00:00:00Z', 'cid-3');
             INSERT INTO sync_devices(device_id, public_key, status, x25519_public, mlkem_public, is_self) VALUES
                 ('self', x'03', 'active', x'04', x'08', 1), ('peer', x'05', 'active', x'06', x'09', 0);
             INSERT INTO sync_values VALUES ('snippet', 's1', 'name', 'self', 1, 1, '\"Kept\"');
             INSERT INTO replicated_sync_enrollment_requests(request_id, direction, fingerprint, created_at, mlkem_public)
                 VALUES ('req', 'incoming', 'AAAA-BBBB', '2026-11-04T00:00:00Z', x'0a');
             INSERT INTO snippets(id, name, body, created_at) VALUES ('s1', 'Kept', 'body', '2026-11-01T00:00:00Z');
             INSERT INTO sync_transports(instance_id, kind, enabled) VALUES ('folder-1', 'folder', 1);
             INSERT INTO org_subscriptions(org_id, org_name, verify_key_hex, sources_json, created_at)
                 VALUES ('org-v1', 'Legacy Org', 'aa', '[]', '2026-11-01T00:00:00Z');
             INSERT INTO managed_org_channels(org_id, org_name, verify_key_hex, sources_json, created_at)
                 VALUES ('mgr-v1', 'Managed Org', 'bb', '[]', '2026-11-01T00:00:00Z');",
        )
        .unwrap();
    connection.pragma_update(None, "user_version", 171).unwrap();
    super::migrate(&mut connection).unwrap();

    let count = |connection: &Connection, sql: &str| -> i64 {
        connection.query_row(sql, [], |row| row.get(0)).unwrap()
    };
    for table in [
        "sync_epoch_history",
        "sync_devices",
        "sync_values",
        "replicated_sync_enrollment_requests",
    ] {
        assert_eq!(
            count(&connection, &format!("SELECT COUNT(*) FROM {table}")),
            0
        );
    }
    let space: (i64, Option<Vec<u8>>, Option<Vec<u8>>, Option<Vec<u8>>, Option<Vec<u8>>) = connection
        .query_row(
            "SELECT active_epoch, recovery_public_key, recovery_x25519_public, recovery_mlkem_public, recovery_mldsa_public FROM sync_spaces WHERE id='default'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?, row.get(4)?)),
        )
        .unwrap();
    assert_eq!(space, (0, None, None, None, None));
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
        3
    );
    assert_eq!(count(&connection, "SELECT COUNT(*) FROM snippets"), 1);
    assert_eq!(
        count(&connection, "SELECT COUNT(*) FROM sync_transports"),
        1
    );

    // Existing v1 org subscriptions and managed channels survive with NULL ML-DSA hashes.
    let sub_hash: Option<String> = connection
        .query_row(
            "SELECT mldsa_verify_key_hash_hex FROM org_subscriptions WHERE org_id='org-v1'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let mgr_hash: Option<String> = connection
        .query_row(
            "SELECT mldsa_verify_key_hash_hex FROM managed_org_channels WHERE org_id='mgr-v1'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(sub_hash, None);
    assert_eq!(mgr_hash, None);
}

#[test]
fn a_v171_device_outside_any_sync_group_clears_stale_requests_without_notice() {
    let mut connection = migrated();
    connection
        .execute_batch(
            "INSERT INTO sync_devices(device_id, public_key, status, x25519_public, mlkem_public, is_self)
                 VALUES ('self', x'03', 'active', x'04', x'08', 1);
             INSERT INTO replicated_sync_enrollment_requests(request_id, direction, fingerprint, created_at, mlkem_public)
                 VALUES ('mine', 'outgoing', 'AAAA-BBBB', '2026-11-04T00:00:00Z', x'0a');",
        )
        .unwrap();
    connection.pragma_update(None, "user_version", 171).unwrap();
    super::migrate(&mut connection).unwrap();

    let count = |sql: &str| -> i64 { connection.query_row(sql, [], |row| row.get(0)).unwrap() };
    assert_eq!(count("SELECT COUNT(*) FROM sync_notices"), 0);
    assert_eq!(
        count("SELECT COUNT(*) FROM sync_pending_keychain_cleanup"),
        0
    );
    assert_eq!(
        count("SELECT COUNT(*) FROM replicated_sync_enrollment_requests"),
        0
    );
    assert_eq!(
        count("SELECT COUNT(*) FROM sync_devices WHERE is_self=1"),
        1
    );

    for (table, column) in [
        ("sync_devices", "mldsa_public"),
        ("sync_spaces", "recovery_mldsa_public"),
        ("replicated_sync_enrollment_requests", "mldsa_public"),
        ("replicated_sync_invitation_redemptions", "mldsa_public"),
        ("replicated_sync_invitations", "invite_mldsa_public"),
        ("org_subscriptions", "mldsa_verify_key_hash_hex"),
        ("org_subscriptions", "pending_mldsa_verify_key_hash_hex"),
        ("managed_org_channels", "mldsa_verify_key_hash_hex"),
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
fn v173_adds_attachment_download_mode_defaulting_to_automatic_idempotently() {
    let mut connection = migrated();
    connection
        .execute(
            "INSERT INTO imap_account_settings(
                 account_id, imap_host, imap_port, imap_security, imap_username,
                 smtp_host, smtp_port, smtp_security, smtp_username, label_storage)
             VALUES ('me@example.com', 'imap.example.com', 993, 'implicit_tls', 'me@example.com',
                     'smtp.example.com', 465, 'implicit_tls', 'me@example.com', 'keywords')",
            [],
        )
        .unwrap();
    let mode: String = connection
        .query_row(
            "SELECT attachment_download_mode FROM imap_account_settings WHERE account_id='me@example.com'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(mode, "automatic");

    // Simulate re-running v173 on an already-upgraded schema (idempotence).
    connection.pragma_update(None, "user_version", 172).unwrap();
    super::migrate(&mut connection).unwrap();
    let mode_after: String = connection
        .query_row(
            "SELECT attachment_download_mode FROM imap_account_settings WHERE account_id='me@example.com'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(mode_after, "automatic");
}

#[test]
fn v174_adds_auth_method_and_microsoft_clients_idempotently() {
    let mut connection = migrated();
    connection
        .execute(
            "INSERT INTO imap_account_settings(
                 account_id, imap_host, imap_port, imap_security, imap_username,
                 smtp_host, smtp_port, smtp_security, smtp_username, label_storage)
             VALUES ('me@example.com', 'imap.example.com', 993, 'implicit_tls', 'me@example.com',
                     'smtp.example.com', 465, 'implicit_tls', 'me@example.com', 'keywords')",
            [],
        )
        .unwrap();
    let method: String = connection
        .query_row(
            "SELECT auth_method FROM imap_account_settings WHERE account_id='me@example.com'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(method, "password");

    // The catalog table exists with the expected columns.
    let columns: Vec<String> = {
        let mut statement = connection
            .prepare("SELECT name FROM pragma_table_info('microsoft_oauth_clients') ORDER BY cid")
            .unwrap();
        statement
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
    };
    assert_eq!(
        columns,
        [
            "client_id",
            "tenant_id",
            "display_name",
            "created_at",
            "org_id"
        ]
    );

    // Simulate re-running v174 on an already-upgraded schema (idempotence):
    // neither the column nor the table step may fail or reset existing data.
    connection.pragma_update(None, "user_version", 173).unwrap();
    super::migrate(&mut connection).unwrap();
    let method_after: String = connection
        .query_row(
            "SELECT auth_method FROM imap_account_settings WHERE account_id='me@example.com'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(method_after, "password");
}
