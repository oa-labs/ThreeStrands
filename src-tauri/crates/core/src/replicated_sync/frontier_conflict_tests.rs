use super::*;
use serde_json::json;

fn fields(names: &[&str]) -> BTreeSet<String> {
    names.iter().map(|name| name.to_string()).collect()
}

/// Forces a genuine two-way conflict on `field`: two other devices each
/// start from this replica, rewrite the field before hearing from the
/// other, and this replica merges both.
fn force_conflict(
    database: &Database,
    entity_id: &str,
    field: &str,
    value_a: Value,
    value_b: Value,
) {
    let base = database.load_replica_state().unwrap();
    for value in [value_a, value_b] {
        let mut remote = base.clone();
        remote.write(
            random_id(),
            10,
            EntityType::Snippet,
            entity_id,
            [(field.to_string(), Some(value))],
        );
        database.merge_replica_state(&remote).unwrap();
    }
}

#[test]
fn conflict_only_merge_still_reports_the_note_as_projected() {
    let database = Database::open_memory();
    database.set_beta_features_enabled(true).unwrap();
    let note = database.create_note("Shared", "v1").unwrap();
    let base = database.load_replica_state().unwrap();

    // The higher-lamport write wins and projects.
    let mut winner = base.clone();
    winner.write(
        [1; 16],
        10,
        EntityType::Note,
        &note.id,
        [("body".to_string(), Some(json!("v2")))],
    );
    let touched = database.merge_replica_state(&winner).unwrap();
    let projected = database.materialize_touched_entities(&touched).unwrap();
    assert_eq!(database.get_note(&note.id).unwrap().unwrap().body, "v2");
    assert!(projected
        .iter()
        .any(|entity| { entity.entity_type == EntityType::Note && entity.entity_id == note.id }));

    // A lower-lamport concurrent write loses: the winning body does not
    // change, but the field is now in conflict, and the note still
    // counts as projected for this cycle.
    let mut loser = base.clone();
    loser.write(
        [2; 16],
        9,
        EntityType::Note,
        &note.id,
        [("body".to_string(), Some(json!("v3")))],
    );
    let touched = database.merge_replica_state(&loser).unwrap();
    let projected = database.materialize_touched_entities(&touched).unwrap();
    assert_eq!(database.get_note(&note.id).unwrap().unwrap().body, "v2");
    assert!(database
        .list_frontier_conflicts()
        .unwrap()
        .iter()
        .any(|conflict| conflict.entity_id == note.id && conflict.field == "body"));
    assert!(projected
        .iter()
        .any(|entity| { entity.entity_type == EntityType::Note && entity.entity_id == note.id }));
}

#[test]
fn lists_a_genuine_concurrent_write_as_a_conflict() {
    let database = Database::open_memory();
    database
            .record_replicated_write(
                EntityType::Snippet,
                "s1",
                &fields(&["id", "name", "body", "createdAt"]),
                &json!({"id": "s1", "name": "original", "body": "b", "createdAt": "2026-01-01T00:00:00Z"}),
            )
            .unwrap();

    force_conflict(&database, "s1", "name", json!("From A"), json!("From B"));

    let conflicts = database.list_frontier_conflicts().unwrap();
    let conflict = conflicts
        .iter()
        .find(|conflict| conflict.entity_id == "s1" && conflict.field == "name")
        .expect("the forced conflict should be listed");
    assert_eq!(conflict.entity_type, "snippet");
    assert_eq!(conflict.candidates.len(), 2);
    let values: std::collections::HashSet<_> = conflict
        .candidates
        .iter()
        .map(|c| c.value.clone())
        .collect();
    assert!(values.contains(&Some(json!("From A"))));
    assert!(values.contains(&Some(json!("From B"))));

    // Every other field (untouched by the forced conflict) must not be
    // reported.
    assert!(!conflicts.iter().any(|c| c.field == "body"));
}

#[test]
fn does_not_list_concurrent_writes_that_agree_on_the_value() {
    let database = Database::open_memory();
    database
            .record_replicated_write(
                EntityType::Snippet,
                "s1",
                &fields(&["id", "name", "body", "createdAt"]),
                &json!({"id": "s1", "name": "original", "body": "b", "createdAt": "2026-01-01T00:00:00Z"}),
            )
            .unwrap();

    force_conflict(&database, "s1", "name", json!("Same"), json!("Same"));

    let values: i64 = database
            .test_connection()
            .unwrap()
            .query_row(
                "SELECT COUNT(*) FROM sync_values WHERE entity_type='snippet' AND entity_id='s1' AND field='name'",
                [],
                |row| row.get(0),
            )
            .unwrap();
    assert_eq!(values, 2, "both concurrent writes stay in the field");
    assert!(!database
        .list_frontier_conflicts()
        .unwrap()
        .iter()
        .any(|conflict| conflict.entity_id == "s1" && conflict.field == "name"));
}

const MEETING_INSTRUCTIONS: &str = "meetingSummaryInstructions";

#[test]
fn meeting_summary_instructions_ignore_unset_or_invalid_candidates() {
    for legacy in [
        None,
        Some(Value::Null),
        Some(json!("")),
        Some(json!(" \n")),
        Some(json!("List decisions.\u{0}")),
    ] {
        let db = Database::open_memory();
        db.set_beta_features_enabled(true).unwrap();
        db.update_synced_preferences(json!({"fontFamily": "system"}))
            .unwrap();
        let base = db.load_replica_state().unwrap();
        let custom = Some(json!("Summarize the decision and owners."));
        for (device, lamport, value) in [
            (1, 2, custom.clone()),
            (2, 3, custom.clone()),
            (3, 4, legacy.clone()),
        ] {
            let mut peer = base.clone();
            peer.write(
                [device; 16],
                lamport,
                EntityType::Preferences,
                "portable",
                [(MEETING_INSTRUCTIONS.to_owned(), value)],
            );
            let touched = db.merge_replica_state(&peer).unwrap();
            db.materialize_touched_entities(&touched).unwrap();
        }
        assert_eq!(
            db.resolve_field_winner(EntityType::Preferences, "portable", MEETING_INSTRUCTIONS)
                .unwrap(),
            custom
        );
        assert!(db.list_frontier_conflicts().unwrap().is_empty());

        // A previous build might have already projected the newer blank.
        db.store_synced_preferences(
            &json!({"fontFamily": "system", MEETING_INSTRUCTIONS: legacy}).to_string(),
        )
        .unwrap();
        assert_eq!(
            db.synced_preferences().unwrap().unwrap()[MEETING_INSTRUCTIONS],
            custom.clone().unwrap()
        );
        assert!(!db
            .update_synced_preferences(json!({MEETING_INSTRUCTIONS: custom}))
            .unwrap());
        assert!(db
            .update_synced_preferences(json!({"fontFamily": "Georgia", MEETING_INSTRUCTIONS: ""}))
            .unwrap());
        assert!(db.list_frontier_conflicts().unwrap().is_empty());
        assert_eq!(
            db.synced_preferences().unwrap().unwrap()[MEETING_INSTRUCTIONS],
            custom.unwrap()
        );
    }
}

#[test]
fn meeting_summary_clear_replaces_the_value_it_has_seen() {
    let db = Database::open_memory();
    db.set_beta_features_enabled(true).unwrap();
    db.update_synced_preferences(json!({MEETING_INSTRUCTIONS: "List follow-ups."}))
        .unwrap();
    let old = db.load_replica_state().unwrap();
    let clear = json!({MEETING_INSTRUCTIONS: {"useDefault": true}});
    assert!(db.update_synced_preferences(clear.clone()).unwrap());
    assert!(db.merge_replica_state(&old).unwrap().is_empty());

    let peer = Database::open_memory();
    for snapshot in [old, db.load_replica_state().unwrap()] {
        let touched = peer.merge_replica_state(&snapshot).unwrap();
        peer.materialize_touched_entities(&touched).unwrap();
    }
    assert_eq!(peer.synced_preferences().unwrap(), Some(clear));
    assert!(peer.list_frontier_conflicts().unwrap().is_empty());
}

#[test]
fn meeting_summary_conflict_offers_each_distinct_edit_and_the_explicit_clear() {
    let db = Database::open_memory();
    db.set_beta_features_enabled(true).unwrap();
    db.update_synced_preferences(json!({MEETING_INSTRUCTIONS: "List follow-ups."}))
        .unwrap();
    let base = db.load_replica_state().unwrap();
    let clear = json!({"useDefault": true});
    db.update_synced_preferences(json!({MEETING_INSTRUCTIONS: clear}))
        .unwrap();
    let custom = json!("Group decisions by topic.");
    for (device, value) in [(1, custom.clone()), (2, custom.clone()), (3, json!(""))] {
        let mut peer = base.clone();
        peer.write(
            [device; 16],
            10,
            EntityType::Preferences,
            "portable",
            [(MEETING_INSTRUCTIONS.to_owned(), Some(value))],
        );
        let touched = db.merge_replica_state(&peer).unwrap();
        db.materialize_touched_entities(&touched).unwrap();
    }
    let conflicts = db.list_frontier_conflicts().unwrap();
    assert_eq!(conflicts.len(), 1);
    let conflict = &conflicts[0];
    assert_eq!(conflict.field, MEETING_INSTRUCTIONS);
    assert_eq!(conflict.candidates.len(), 2);
    assert!(conflict
        .candidates
        .iter()
        .any(|candidate| candidate.value.as_ref() == Some(&custom)));
    let default = conflict
        .candidates
        .iter()
        .find(|candidate| candidate.value.as_ref() == Some(&clear))
        .unwrap();
    db.resolve_frontier_conflict(
        EntityType::Preferences,
        "portable",
        MEETING_INSTRUCTIONS,
        &default.operation_id,
    )
    .unwrap();
    assert_eq!(
        db.synced_preferences().unwrap().unwrap()[MEETING_INSTRUCTIONS],
        clear
    );
    assert!(db.list_frontier_conflicts().unwrap().is_empty());
}

#[test]
fn task_null_and_absent_optional_values_are_not_reported_as_conflicts() {
    let database = Database::open_memory();
    let payload = json!({
        "id": "t1", "title": "Follow up", "notes": null, "kind": "follow_up",
        "dueKind": "none", "dueValue": null, "timeZone": null,
        "repeatIntervalDays": null, "status": "open", "createdAt": "2026-01-01T00:00:00Z",
        "updatedAt": "2026-01-01T00:00:00Z"
    });
    let task_fields = payload.as_object().unwrap().keys().cloned().collect();
    database
        .record_replicated_write(EntityType::Task, "t1", &task_fields, &payload)
        .unwrap();

    for field in ["dueValue", "timeZone", "repeatIntervalDays", "notes"] {
        let base = database.load_replica_state().unwrap();
        for value in [None, Some(Value::Null)] {
            let mut remote = base.clone();
            remote.write(
                random_id(),
                10,
                EntityType::Task,
                "t1",
                [(field.to_string(), value)],
            );
            database.merge_replica_state(&remote).unwrap();
        }
    }

    assert!(database.list_frontier_conflicts().unwrap().is_empty());
}

#[test]
fn absent_required_values_remain_conflicts() {
    let database = Database::open_memory();
    database
        .record_replicated_write(
            EntityType::Snippet,
            "s1",
            &fields(&["id", "name", "body", "createdAt"]),
            &json!({
                "id": "s1",
                "name": "original",
                "body": "b",
                "createdAt": "2026-01-01T00:00:00Z"
            }),
        )
        .unwrap();

    let base = database.load_replica_state().unwrap();
    for value in [None, Some(json!("Edited"))] {
        let mut remote = base.clone();
        remote.write(
            random_id(),
            10,
            EntityType::Snippet,
            "s1",
            [("name".to_string(), value)],
        );
        database.merge_replica_state(&remote).unwrap();
    }
    assert!(database
        .list_frontier_conflicts()
        .unwrap()
        .iter()
        .any(|conflict| { conflict.entity_id == "s1" && conflict.field == "name" }));
}

#[test]
fn preexisting_sql_null_and_json_null_contact_rows_are_not_conflicts() {
    let database = Database::open_memory();
    let payload = json!({
        "id": "c1",
        "displayName": "Ada",
        "role": null,
        "company": null,
        "phone": null,
        "location": null,
        "bio": null,
        "notes": null,
        "links": [],
        "photoData": null,
        "favorite": false,
        "addresses": ["ada@example.com"],
        "birthday": null,
        "keepInTouch": {},
        "timeZone": null
    });
    let contact_fields = payload.as_object().unwrap().keys().cloned().collect();
    database
        .record_replicated_write(EntityType::Contact, "c1", &contact_fields, &payload)
        .unwrap();

    // Simulate a peer snapshot decoded before normalization (SQL NULL) vs local "null".
    let base = database.load_replica_state().unwrap();
    let mut peer_null = base.clone();
    peer_null.write(
        random_id(),
        10,
        EntityType::Contact,
        "c1",
        [("phone".to_string(), None)],
    );
    database.merge_replica_state(&peer_null).unwrap();
    assert!(database.list_frontier_conflicts().unwrap().is_empty());

    // A genuine value alongside SQL NULL is still a real conflict.
    let mut peer_phone = base;
    peer_phone.write(
        random_id(),
        11,
        EntityType::Contact,
        "c1",
        [("phone".to_string(), Some(json!("+1 555-0100")))],
    );
    database.merge_replica_state(&peer_phone).unwrap();
    assert!(database
        .list_frontier_conflicts()
        .unwrap()
        .iter()
        .any(|conflict| conflict.entity_id == "c1" && conflict.field == "phone"));
}

#[test]
fn resolving_replaces_every_value_in_the_field_with_the_chosen_one() {
    let database = Database::open_memory();
    database
            .record_replicated_write(
                EntityType::Snippet,
                "s1",
                &fields(&["id", "name", "body", "createdAt"]),
                &json!({"id": "s1", "name": "original", "body": "b", "createdAt": "2026-01-01T00:00:00Z"}),
            )
            .unwrap();
    force_conflict(&database, "s1", "name", json!("From A"), json!("From B"));

    let conflict = database
        .list_frontier_conflicts()
        .unwrap()
        .into_iter()
        .find(|conflict| conflict.entity_id == "s1" && conflict.field == "name")
        .unwrap();
    let chosen = conflict
        .candidates
        .iter()
        .find(|candidate| candidate.value == Some(json!("From B")))
        .unwrap();
    database
        .resolve_frontier_conflict(EntityType::Snippet, "s1", "name", &chosen.operation_id)
        .unwrap();

    // One value is left, the chosen one, written by this device (so it
    // supersedes both candidates on every replica that merges it).
    assert!(database.list_frontier_conflicts().unwrap().is_empty());
    let rows: Vec<(String, Option<String>)> = {
        let connection = database.test_connection().unwrap();
        let mut statement = connection
                .prepare("SELECT device_id, value FROM sync_values WHERE entity_type='snippet' AND entity_id='s1' AND field='name'")
                .unwrap();
        let rows = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        rows
    };
    let self_device: String = database
        .test_connection()
        .unwrap()
        .query_row(
            "SELECT device_id FROM sync_devices WHERE is_self=1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(rows, vec![(self_device, Some("\"From B\"".to_string()))]);
    assert!(
        database
            .resolve_frontier_conflict(EntityType::Snippet, "s1", "name", &chosen.operation_id)
            .is_err(),
        "a stale choice is refused"
    );
}
