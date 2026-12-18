use super::*;
use serde_json::json;
use std::collections::BTreeSet;

#[test]
fn periodic_cycles_stay_silent_while_the_feature_is_off() {
    assert!(!should_report_cycle(false, false));
    assert!(should_report_cycle(false, true));
    assert!(should_report_cycle(true, true));
    // One last report when the feature turns off, then silence.
    assert!(should_report_cycle(true, false));
}

fn fields(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|name| name.to_string()).collect()
}

#[test]
fn parses_the_environment_flag_conservatively() {
    assert!(!parse_flag(None));
    assert!(!parse_flag(Some("")));
    assert!(!parse_flag(Some("0")));
    assert!(!parse_flag(Some("false")));
    assert!(!parse_flag(Some("FALSE")));
    assert!(parse_flag(Some("1")));
    assert!(parse_flag(Some("true")));
    assert!(parse_flag(Some("yes")));
}

fn values(db: &Database, entity_id: &str) -> Vec<(String, i64, Option<String>)> {
    let connection = db.test_connection().unwrap();
    let mut statement = connection
            .prepare("SELECT field, counter, value FROM sync_values WHERE entity_id=?1 ORDER BY field, counter")
            .unwrap();
    let rows = statement
        .query_map(params![entity_id], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    rows
}

fn own_counter(db: &Database) -> i64 {
    db.test_connection()
            .unwrap()
            .query_row(
                "SELECT c.counter FROM sync_context c JOIN sync_devices d ON d.device_id = c.device_id WHERE d.is_self = 1",
                [],
                |row| row.get(0),
            )
            .unwrap()
}

#[test]
fn recording_a_creation_writes_every_field_and_existence_as_one_write() {
    let db = Database::open_memory();
    db.record_replicated_write(
        EntityType::Snippet,
        "one",
        &fields(&["name", "body"]),
        &json!({"name": "n", "body": "b"}),
    )
    .unwrap();
    // _entity=true, name, and body, all the device's first write.
    assert_eq!(
        values(&db, "one"),
        vec![
            ("_entity".to_string(), 1, Some("true".to_string())),
            ("body".to_string(), 1, Some("\"b\"".to_string())),
            ("name".to_string(), 1, Some("\"n\"".to_string())),
        ]
    );
    assert_eq!(own_counter(&db), 1);
    assert!(
        db.local_state_status().unwrap().0,
        "a write marks the replica changed"
    );
}

#[test]
fn a_later_update_replaces_the_value_and_keeps_existence() {
    let db = Database::open_memory();
    db.record_replicated_write(
        EntityType::Snippet,
        "one",
        &fields(&["name"]),
        &json!({"name": "n"}),
    )
    .unwrap();
    db.record_replicated_write(
        EntityType::Snippet,
        "one",
        &fields(&["name"]),
        &json!({"name": "n2"}),
    )
    .unwrap();
    assert_eq!(
        values(&db, "one"),
        vec![
            ("_entity".to_string(), 1, Some("true".to_string())),
            ("name".to_string(), 2, Some("\"n2\"".to_string()))
        ]
    );
    assert_eq!(own_counter(&db), 2);
}

#[test]
fn every_write_advances_lamport_time() {
    let db = Database::open_memory();
    let lamport = |db: &Database| -> i64 {
        db.test_connection()
            .unwrap()
            .query_row("SELECT MAX(lamport) FROM sync_values", [], |row| row.get(0))
            .unwrap()
    };
    db.record_replicated_write(
        EntityType::Snippet,
        "one",
        &fields(&["name"]),
        &json!({"name": "n"}),
    )
    .unwrap();
    let first = lamport(&db);
    db.record_replicated_write(
        EntityType::Snippet,
        "two",
        &fields(&["name"]),
        &json!({"name": "n"}),
    )
    .unwrap();
    assert!(lamport(&db) > first);
}

#[test]
fn deletion_removes_every_value_and_leaves_no_tombstone() {
    let db = Database::open_memory();
    db.record_replicated_write(
        EntityType::Snippet,
        "one",
        &fields(&["name"]),
        &json!({"name": "n"}),
    )
    .unwrap();
    db.record_replicated_deletion(EntityType::Snippet, "one")
        .unwrap();
    assert!(values(&db, "one").is_empty());
    // The context still records the deleted write, which is what keeps
    // a peer's older copy from bringing it back.
    assert_eq!(own_counter(&db), 1);
    assert!(!db.entity_recorded(EntityType::Snippet, "one").unwrap());
}

#[test]
fn remote_projection_suppresses_local_recording() {
    let db = Database::open_memory();
    db.with_remote_projection(|| {
        db.record_replicated_write(
            EntityType::Snippet,
            "one",
            &fields(&["name"]),
            &json!({"name": "n"}),
        )
    })
    .unwrap();
    assert!(values(&db, "one").is_empty());
    assert!(!db.is_projecting_remote_operation());
}

#[test]
fn field_winner_and_known_fields_read_the_replica() {
    let db = Database::open_memory();
    assert_eq!(
        db.resolve_field_winner(EntityType::Snippet, "one", "name")
            .unwrap(),
        None
    );
    db.record_replicated_write(
        EntityType::Snippet,
        "one",
        &fields(&["name"]),
        &json!({"name": "first"}),
    )
    .unwrap();
    db.record_replicated_write(
        EntityType::Snippet,
        "one",
        &fields(&["name"]),
        &json!({"name": "second"}),
    )
    .unwrap();
    assert_eq!(
        db.resolve_field_winner(EntityType::Snippet, "one", "name")
            .unwrap(),
        Some(json!("second"))
    );
    let mut known = db.known_fields(EntityType::Snippet, "one").unwrap();
    known.sort();
    assert_eq!(
        known,
        vec![ENTITY_EXISTENCE_FIELD.to_string(), "name".to_string()]
    );
    assert!(db.entity_recorded(EntityType::Snippet, "one").unwrap());
    assert!(!db.entity_recorded(EntityType::Snippet, "two").unwrap());
}

#[test]
fn remote_projection_does_not_suppress_a_local_write_on_another_thread() {
    let db = Arc::new(Database::open_memory());
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let projecting = {
        let db = Arc::clone(&db);
        std::thread::spawn(move || {
            db.with_remote_projection(|| {
                entered_tx.send(()).unwrap();
                release_rx.recv().unwrap();
                db.record_replicated_write(
                    EntityType::Snippet,
                    "remote",
                    &fields(&["name"]),
                    &json!({"name": "r"}),
                )
            })
            .unwrap();
        })
    };
    entered_rx.recv().unwrap();
    // A local command on another thread, mid-projection.
    assert!(!db.is_projecting_remote_operation());
    db.record_replicated_write(
        EntityType::Snippet,
        "local",
        &fields(&["name"]),
        &json!({"name": "l"}),
    )
    .unwrap();
    release_tx.send(()).unwrap();
    projecting.join().unwrap();
    assert!(!values(&db, "local").is_empty());
    assert!(values(&db, "remote").is_empty());
}

#[test]
fn nested_remote_projection_stays_engaged_until_the_outer_call_ends() {
    let db = Database::open_memory();
    db.with_remote_projection(|| {
        db.with_remote_projection(|| Ok::<_, String>(()))?;
        assert!(db.is_projecting_remote_operation());
        Ok::<_, String>(())
    })
    .unwrap();
    assert!(!db.is_projecting_remote_operation());
}

#[test]
fn remote_projection_flag_is_restored_after_a_panic() {
    let db = Database::open_memory();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        db.with_remote_projection::<(), String>(|| panic!("boom"))
    }));
    assert!(result.is_err());
    assert!(!db.is_projecting_remote_operation());
}

#[test]
fn remote_projection_flag_is_restored_even_after_an_error() {
    let db = Database::open_memory();
    let result = db.with_remote_projection(|| Err::<(), _>("boom".to_string()));
    assert!(result.is_err());
    assert!(!db.is_projecting_remote_operation());
}

#[test]
fn projection_readiness_accepts_a_complete_valid_entity() {
    let db = Database::open_memory();
    let readiness = db
        .check_projection_readiness(EntityType::Snippet, &json!({"name": "n", "body": "b"}))
        .unwrap();
    assert_eq!(readiness, ProjectionReadiness::Ready);
}

#[test]
fn account_nicknames_reconcile_project_and_clear_without_changing_sender_names() {
    let source = Database::open_memory();
    source.adopt_account("you@example.com").unwrap();
    source
        .set_account_display_name("you@example.com", Some("Sam Rivera"))
        .unwrap();
    source
        .set_account_nickname("you@example.com", Some("Work"))
        .unwrap();
    source.reconcile_replicated_sync_backlog().unwrap();
    assert_eq!(
        source
            .resolve_field_winner(EntityType::MailAccount, "you@example.com", "nickname")
            .unwrap(),
        Some(json!("Work"))
    );

    let destination = Database::open_memory();
    let mut payload = json!({"email":"you@example.com","displayName":"Sam Rivera","nickname":"Work","color":"#123456","provider":"gmail","sortOrder":0});
    destination
        .materialize_entity(
            EntityType::MailAccount,
            "you@example.com",
            Some(&payload),
            false,
        )
        .unwrap();
    let account = destination.get_account("you@example.com").unwrap().unwrap();
    assert_eq!(account.nickname.as_deref(), Some("Work"));
    assert_eq!(account.display_name.as_deref(), Some("Sam Rivera"));
    assert_eq!(account.status, "needs_reauth");
    destination.adopt_account("you@example.com").unwrap();
    payload["nickname"] = Value::Null;
    destination
        .materialize_entity(
            EntityType::MailAccount,
            "you@example.com",
            Some(&payload),
            false,
        )
        .unwrap();
    let account = destination.get_account("you@example.com").unwrap().unwrap();
    assert!(account.nickname.is_none());
    assert_eq!(account.display_name.as_deref(), Some("Sam Rivera"));
    assert_eq!(account.status, "connected");
    // A payload produced before this field existed remains readable.
    payload.as_object_mut().unwrap().remove("nickname");
    destination
        .materialize_entity(
            EntityType::MailAccount,
            "you@example.com",
            Some(&payload),
            false,
        )
        .unwrap();
    assert!(destination
        .get_account("you@example.com")
        .unwrap()
        .unwrap()
        .nickname
        .is_none());
}

#[test]
fn a_synced_in_account_arrives_available_and_never_publishes_its_device_state() {
    let destination = Database::open_memory();
    let payload =
        json!({"email":"personal@example.com","color":"#123456","provider":"imap","sortOrder":0});
    destination
        .materialize_entity(
            EntityType::MailAccount,
            "personal@example.com",
            Some(&payload),
            false,
        )
        .unwrap();
    let account = destination
        .get_account("personal@example.com")
        .unwrap()
        .unwrap();
    assert!(
        !account.on_this_device,
        "a new account from another device is offered, not set up"
    );
    assert_eq!(account.status, "needs_reauth");

    // Connecting here sets it up; a later catalog update keeps that.
    destination
        .adopt_mail_account(
            "personal@example.com",
            crate::models::MailProviderKind::Imap,
        )
        .unwrap();
    destination
        .materialize_entity(
            EntityType::MailAccount,
            "personal@example.com",
            Some(&payload),
            false,
        )
        .unwrap();
    assert!(
        destination
            .get_account("personal@example.com")
            .unwrap()
            .unwrap()
            .on_this_device
    );

    // Disconnecting locally puts it back to "available" without removing it.
    destination
        .disconnect_account_locally("personal@example.com")
        .unwrap();
    assert!(
        !destination
            .get_account("personal@example.com")
            .unwrap()
            .unwrap()
            .on_this_device
    );
    destination.reconcile_replicated_sync_backlog().unwrap();
    for field in ["onThisDevice", "on_this_device", "status"] {
        assert_eq!(
            destination
                .resolve_field_winner(EntityType::MailAccount, "personal@example.com", field)
                .unwrap(),
            None
        );
    }
}

#[test]
fn projection_readiness_rejects_an_incomplete_entity() {
    let db = Database::open_memory();
    let result = db.check_projection_readiness(EntityType::Snippet, &json!({"name": "n"}));
    assert!(result.is_err());
}

#[test]
fn projection_readiness_defers_a_calendar_selection_missing_its_account() {
    let db = Database::open_memory();
    let readiness = db
        .check_projection_readiness(
            EntityType::CalendarSelection,
            &json!({"accountId": "missing@example.com", "calendarIds": ["primary"]}),
        )
        .unwrap();
    assert_eq!(
        readiness,
        ProjectionReadiness::Pending {
            reason: "calendar account missing@example.com has not materialized yet".to_string()
        }
    );
}
