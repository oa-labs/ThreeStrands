use super::*;

fn table_exists(database: &Database, table: &str) -> bool {
    database
        .test_connection()
        .unwrap()
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1)",
            [table],
            |row| row.get(0),
        )
        .unwrap()
}

#[test]
fn the_protocol_reset_notice_and_keychain_cleanup_apis_round_trip() {
    // The v35/v36 protocol-reset migrations that populated these tables
    // were removed with the historical chain (migrate() now refuses a
    // pre-baseline database). The RUNTIME surface that reads them is still
    // wired into the app (see commands/replicated_sync.rs replicated_sync_*_protocol_reset_*),
    // so exercise it directly: a notice and a pending keychain-cleanup row
    // are read, and the notice can be dismissed.
    let database = Database::open_memory();
    assert!(!database.protocol_reset_notice().unwrap());
    assert_eq!(database.pending_keychain_cleanup().unwrap(), None);

    database
            .test_connection()
            .unwrap()
            .execute_batch(
                "INSERT INTO sync_notices(kind, created_at) VALUES ('protocol_reset', '2026-09-01T00:00:00Z');
                 INSERT INTO sync_pending_keychain_cleanup(id, highest_epoch) VALUES (1, 3);",
            )
            .unwrap();

    assert!(database.protocol_reset_notice().unwrap());
    assert_eq!(database.pending_keychain_cleanup().unwrap(), Some(3));

    database.dismiss_protocol_reset_notice().unwrap();
    assert!(!database.protocol_reset_notice().unwrap());
}

#[test]
fn a_fresh_database_has_the_replica_tables_and_no_event_log() {
    let database = Database::open_memory();
    for table in [
        "sync_values",
        "sync_context",
        "sync_local_state",
        "sync_remote_states",
        "sync_objects",
        "sync_retired_objects",
    ] {
        assert!(table_exists(&database, table), "{table} should exist");
    }
    for table in [
        "sync_events",
        "sync_operations",
        "sync_operation_parents",
        "sync_field_frontier",
        "sync_device_progress",
    ] {
        assert!(!table_exists(&database, table), "{table} should not exist");
    }
}

#[test]
fn catches_up_an_entity_created_without_being_enqueued() {
    let database = Database::open_memory();
    // Simulates the crash window: the app-table write happened, but the
    // enqueue call that should follow it never ran.
    let snippet = database.create_snippet("Signature", "Best, Alex").unwrap();
    let connection = database.test_connection().unwrap();
    let before: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM sync_values WHERE entity_id=?1",
            [&snippet.id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(before, 0);
    drop(connection);

    let repaired = database.reconcile_replicated_sync_backlog().unwrap();
    assert!(repaired >= 1);

    let connection = database.test_connection().unwrap();
    let existence: String = connection
        .query_row(
            "SELECT value FROM sync_values WHERE entity_id=?1 AND field='_entity'",
            [&snippet.id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(existence, "true");
    let name: String = connection
        .query_row(
            "SELECT value FROM sync_values WHERE entity_id=?1 AND field='name'",
            [&snippet.id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(name, "\"Signature\"");
}

#[test]
fn is_a_no_op_for_an_entity_already_recorded() {
    let database = Database::open_memory();
    let snippet = database.create_snippet("Signature", "Best, Alex").unwrap();
    let payload = serde_json::to_value(&snippet).unwrap();
    let fields: std::collections::BTreeSet<String> =
        payload.as_object().unwrap().keys().cloned().collect();
    database
        .record_replicated_write(EntityType::Snippet, &snippet.id, &fields, &payload)
        .unwrap();

    let connection = database.test_connection().unwrap();
    let before: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM sync_values WHERE entity_id=?1",
            [&snippet.id],
            |row| row.get(0),
        )
        .unwrap();
    drop(connection);

    // Only assert the *snippet* is untouched — not that the whole sweep
    // found nothing to do.
    database.reconcile_replicated_sync_backlog().unwrap();

    let connection = database.test_connection().unwrap();
    let after: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM sync_values WHERE entity_id=?1",
            [&snippet.id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        before, after,
        "reconciling an already-recorded entity must not create duplicate operations"
    );
}

#[test]
fn covers_every_locally_enumerable_entity_type_in_one_sweep() {
    let database = Database::open_memory();
    database.create_snippet("Signature", "Best, Alex").unwrap();
    database
        .create_split_inbox(
            "Newsletters",
            "domain",
            "news.example.com",
            "you@example.com",
        )
        .unwrap();
    database.set_retention_days(Some(90)).unwrap();
    database.adopt_account("you@example.com").unwrap();
    database
        .create_task(&crate::models::CreateTaskRequest {
            account_id: "you@example.com".into(),
            thread_id: None,
            source_message_id: None,
            subject_snapshot: None,
            title: "Renew passport".into(),
            notes: None,
            kind: "action".into(),
            due_kind: "none".into(),
            due_value: None,
            time_zone: None,
            repeat_interval_days: None,
            evidence_text: None,
            goal_id: None,
        })
        .unwrap();
    database
        .save_contact_profile(&crate::models::SaveContactRequest {
            birthday: None,
            keep_in_touch: None,
            id: None,
            display_name: Some("Sweep person".into()),
            role: None,
            company: None,
            phone: None,
            location: None,
            bio: None,
            notes: None,
            links: vec![],
            photo_data: None,
            favorite: false,
            addresses: vec!["sweep@example.com".into()],
            time_zone: None,
        })
        .unwrap();

    database
        .create_goal(&crate::models::CreateGoalRequest {
            account_id: "you@example.com".into(),
            title: "Travel lighter".into(),
            notes: None,
            horizon: "year".into(),
            period: "2026".into(),
            parent_goal_id: None,
        })
        .unwrap();

    database
        .mute_sender("you@example.com", "address", "news@launch.example", &[])
        .unwrap();

    let repaired = database.reconcile_replicated_sync_backlog().unwrap();
    // Task, goal, snippet, contact, split inbox, muted sender, mail
    // account, and the explicitly chosen retention setting.
    assert_eq!(repaired, 8);
    // A contact in the sweep must not break the snapshot that follows.
    database.load_replica_state().unwrap();

    let second_pass = database.reconcile_replicated_sync_backlog().unwrap();
    assert_eq!(
        second_pass, 0,
        "a second sweep over the same state must repair nothing"
    );
}

fn retention_operation_count(database: &Database) -> i64 {
    database
        .test_connection()
        .unwrap()
        .query_row(
            "SELECT COUNT(*) FROM sync_values WHERE entity_type=?1 AND entity_id='mail'",
            [EntityType::Retention.as_str()],
            |row| row.get(0),
        )
        .unwrap()
}

#[test]
fn does_not_seed_an_untouched_retention_default() {
    // A freshly joining device has never chosen a retention period.
    // Seeding its installation default would enter the graph as a
    // concurrent write and conflict with the space's agreed value.
    let database = Database::open_memory();
    assert_eq!(database.retention_days().unwrap(), Some(90));
    database.reconcile_replicated_sync_backlog().unwrap();
    assert_eq!(retention_operation_count(&database), 0);
}

#[test]
fn does_not_seed_legacy_unlimited_retention() {
    let database = Database::open_memory();
    // Older installations represented Forever with no setting at all.
    database
        .test_connection()
        .unwrap()
        .execute(
            "DELETE FROM compose_settings WHERE key='retention_days_default'",
            [],
        )
        .unwrap();
    assert_eq!(database.retention_days().unwrap(), None);
    database.reconcile_replicated_sync_backlog().unwrap();
    assert_eq!(retention_operation_count(&database), 0);
}

#[test]
fn seeds_an_explicit_retention_choice() {
    let database = Database::open_memory();
    database.set_retention_days(Some(365)).unwrap();
    database.reconcile_replicated_sync_backlog().unwrap();
    assert!(retention_operation_count(&database) > 0);
    let days: String = database
            .test_connection()
            .unwrap()
            .query_row(
                "SELECT value FROM sync_values WHERE entity_type=?1 AND entity_id='mail' AND field='days'",
                [EntityType::Retention.as_str()],
                |row| row.get(0),
            )
            .unwrap();
    assert_eq!(days, "365");
}

#[test]
fn skips_legacy_oversized_snippet_without_blocking_reconciliation_or_sealing() {
    let database = Database::open_memory();
    database.set_beta_features_enabled(true).unwrap();
    let oversized_body = "😀".repeat(30_000);
    database
        .test_connection()
        .unwrap()
        .execute(
            "INSERT INTO snippets(id, name, body, created_at) VALUES (?1, ?2, ?3, ?4)",
            params![
                "legacy-oversized",
                "Huge",
                oversized_body,
                "2026-01-01T00:00:00Z"
            ],
        )
        .unwrap();
    let valid = database.create_snippet("Small", "Hello").unwrap();

    let repaired = database.reconcile_replicated_sync_backlog().unwrap();
    assert!(repaired >= 1);
    assert!(!database
        .entity_recorded(EntityType::Snippet, "legacy-oversized")
        .unwrap());
    assert!(database
        .entity_recorded(EntityType::Snippet, &valid.id)
        .unwrap());

    let device_id = {
        let mut connection = database.test_connection().unwrap();
        let tx = connection.transaction().unwrap();
        let device_id = ensure_space_and_device(&tx).unwrap();
        tx.commit().unwrap();
        device_id
    };
    let signing_key = threestrands_sync_envelope::HybridSigningKey::generate();
    let keys = LocalKeys {
        signing_key,
        k_epoch: [7u8; 32],
        key_epoch: 0,
        earlier_epoch_keys: BTreeMap::new(),
        device_id: EnvelopeDeviceId::from_bytes(device_id),
        sync_space_id: b"test-space".to_vec(),
    };
    assert!(database.seal_local_state(&keys, &[]).unwrap());
}
