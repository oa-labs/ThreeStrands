use super::*;
use crate::db::test_support::database;
use std::collections::HashSet;
use threestrands_sync_protocol::{note_body_bytes, MAX_NOTE_BODY_BYTES};

const DAY: &str = "2026-11-09";

fn synced() -> Database {
    let db = database();
    db.set_beta_features_enabled(true).unwrap();
    db
}

fn sync_into(peer: &Database, source: &Database) {
    let touched = peer
        .merge_replica_state(&source.load_replica_state().unwrap())
        .unwrap();
    peer.materialize_touched_entities(&touched).unwrap();
}

fn sync_both(a: &Database, b: &Database) {
    sync_into(a, b);
    sync_into(b, a);
    sync_into(a, b);
}

/// Each field of the note the replica holds, with every surviving value's
/// counter, so a test can see which fields a write touched.
fn replica_fields(db: &Database, id: &str) -> Vec<(String, i64)> {
    let connection = db.test_connection().unwrap();
    let mut statement = connection
        .prepare(
            "SELECT field, counter FROM sync_values WHERE entity_type='note' AND entity_id=?1
             ORDER BY field, counter",
        )
        .unwrap();
    let rows = statement
        .query_map([id], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    rows
}

fn sql_count(db: &Database, sql: &str, id: &str) -> i64 {
    db.test_connection()
        .unwrap()
        .query_row(sql, [id], |row| row.get(0))
        .unwrap()
}

fn note_conflicts(db: &Database) -> Vec<(String, String)> {
    db.list_frontier_conflicts()
        .unwrap()
        .into_iter()
        .filter(|conflict| conflict.entity_type == "note")
        .map(|conflict| (conflict.entity_id, conflict.field))
        .collect()
}

#[test]
fn creating_and_editing_records_only_changed_fields_and_saving_unchanged_text_writes_nothing() {
    let db = synced();
    let note = db.create_note("  Project   plan ", "First draft").unwrap();
    assert_eq!(note.title, "Project plan");
    let created = replica_fields(&db, &note.id);
    let fields: Vec<&str> = created.iter().map(|(field, _)| field.as_str()).collect();
    assert_eq!(
        fields,
        [
            "_entity",
            "body",
            "createdAt",
            "excludeFromAi",
            "id",
            "starred",
            "title",
            "trashed"
        ]
    );

    let same = db
        .update_note(&note.id, "Project plan", "First draft")
        .unwrap();
    assert_eq!(same, note);
    assert_eq!(replica_fields(&db, &note.id), created);

    db.update_note(&note.id, "Project plan", "Second draft")
        .unwrap();
    let after = replica_fields(&db, &note.id);
    let counter = |rows: &[(String, i64)], field: &str| {
        rows.iter().find(|(name, _)| name == field).unwrap().1
    };
    assert!(counter(&after, "body") > counter(&created, "body"));
    for field in ["_entity", "createdAt", "id", "starred", "title", "trashed"] {
        assert_eq!(counter(&after, field), counter(&created, field), "{field}");
    }
    assert_eq!(db.get_note(&note.id).unwrap().unwrap().body, "Second draft");
}

#[test]
fn titles_are_unique_among_notes_in_use_and_trashed_notes_cant_be_edited() {
    let db = database();
    let first = db.create_note("Plan", "").unwrap();
    assert!(db.create_note("plan", "").is_err());
    let second = db.create_note("Other", "").unwrap();
    assert!(db.update_note(&second.id, "PLAN", "").is_err());
    assert!(db.create_note("2026-11-09", "").is_err());
    assert!(db.create_note("a [link]", "").is_err());

    db.trash_note(&first.id).unwrap();
    assert!(db.update_note(&first.id, "Plan", "edit").is_err());
    let replacement = db.create_note("Plan", "").unwrap();
    assert_ne!(replacement.id, first.id);
    assert!(db.delete_note(&replacement.id).is_err());
    db.delete_note(&first.id).unwrap();
    assert!(db.get_note(&first.id).unwrap().is_none());
}

#[test]
fn restoring_a_note_whose_title_was_taken_meanwhile_is_refused() {
    let db = database();
    let first = db.create_note("Plan", "old").unwrap();
    db.trash_note(&first.id).unwrap();
    let replacement = db.create_note("plan", "new").unwrap();
    let error = db.restore_note(&first.id).unwrap_err().to_string();
    assert!(error.contains("Rename that note"), "{error}");
    assert!(db.get_note(&first.id).unwrap().unwrap().trashed);

    db.update_note(&replacement.id, "New plan", "new").unwrap();
    assert!(!db.restore_note(&first.id).unwrap().trashed);
}

#[test]
fn a_day_deleted_from_trash_can_be_written_again_on_every_device() {
    let (a, b) = (synced(), synced());
    a.save_daily_note(DAY, "first").unwrap();
    let id = format!("daily:{DAY}");
    a.trash_note(&id).unwrap();
    a.delete_note(&id).unwrap();
    sync_both(&a, &b);
    assert!(b.get_daily_note(DAY).unwrap().is_none());

    a.save_daily_note(DAY, "again").unwrap();
    sync_both(&a, &b);
    for db in [&a, &b] {
        let note = db
            .get_daily_note(DAY)
            .unwrap()
            .expect("the day's note is back");
        assert_eq!(note.body, "again");
        assert!(!note.trashed);
    }
}

#[test]
fn daily_note_dates_list_written_days_in_range_outside_trash() {
    let db = synced();
    for (day, body) in [
        ("2026-10-31", "before the range"),
        ("2026-11-01", "first day"),
        ("2026-11-05", " \n\t "),
        ("2026-11-09", "Standup"),
        ("2026-11-20", "trashed"),
        ("2026-11-30", "last day"),
        ("2026-12-01", "after the range"),
    ] {
        db.save_daily_note(day, body).unwrap();
    }
    db.trash_note("daily:2026-11-20").unwrap();
    db.create_note("Planning", "a regular note").unwrap();

    assert_eq!(
        db.list_daily_note_dates("2026-11-01", "2026-11-30")
            .unwrap(),
        ["2026-11-01", "2026-11-09", "2026-11-30"]
    );
    assert_eq!(
        db.list_daily_note_dates("2026-11-09", "2026-11-09")
            .unwrap(),
        ["2026-11-09"]
    );
    assert!(db
        .list_daily_note_dates("2026-11-30", "2026-11-01")
        .unwrap()
        .is_empty());
    db.restore_note("daily:2026-11-20").unwrap();
    assert!(db
        .list_daily_note_dates("2026-11-01", "2026-11-30")
        .unwrap()
        .contains(&"2026-11-20".to_string()));
    assert!(db
        .list_daily_note_dates("2026-11-31", "2026-12-01")
        .is_err());
    assert!(db.list_daily_note_dates("2026-11-01", "daily").is_err());
}

#[test]
fn a_daily_note_exists_only_once_written_and_keeps_its_date_as_title() {
    let db = synced();
    assert!(db.save_daily_note(DAY, "").unwrap().is_none());
    assert!(db.get_daily_note(DAY).unwrap().is_none());
    assert!(replica_fields(&db, "daily:2026-11-09").is_empty());

    let note = db.save_daily_note(DAY, "Standup").unwrap().unwrap();
    assert_eq!(note.id, "daily:2026-11-09");
    assert_eq!(note.title, DAY);
    assert_eq!(note.daily_date.as_deref(), Some(DAY));
    let renamed = db
        .update_note(&note.id, "Something else", "Standup")
        .unwrap();
    assert_eq!(renamed.title, DAY);
    let fields: Vec<String> = replica_fields(&db, &note.id)
        .into_iter()
        .map(|(field, _)| field)
        .collect();
    assert!(!fields.contains(&"createdAt".to_string()));
    assert!(fields.contains(&"dailyDate".to_string()));
    assert!(db.get_daily_note("2026-02-30").is_err());
    assert!(db.save_daily_note("2026-13-01", "x").is_err());
}

#[test]
fn notes_reach_a_peer_with_links_search_and_deletion() {
    let (a, b) = (synced(), synced());
    let plan = a.create_note("Plan", "Ship the budget").unwrap();
    let daily = a
        .save_daily_note(DAY, "Talked about [[Plan|the plan]] and [[Missing]]")
        .unwrap()
        .unwrap();
    sync_into(&b, &a);

    assert_eq!(
        b.get_note(&plan.id).unwrap().unwrap().body,
        "Ship the budget"
    );
    assert_eq!(b.search_notes("budg", 10).unwrap()[0].id, plan.id);
    let links = b.note_links(&plan.id).unwrap();
    assert_eq!(links.backlinks.len(), 1);
    assert_eq!(links.backlinks[0].note_id, daily.id);
    assert_eq!(
        links.backlinks[0].context,
        "Talked about the plan and Missing"
    );
    assert_eq!(b.note_links(&daily.id).unwrap().unlinked, ["Missing"]);

    a.update_note(&plan.id, "Plan", "Ship the forecast")
        .unwrap();
    sync_into(&b, &a);
    assert!(b.search_notes("budget", 10).unwrap().is_empty());
    assert_eq!(b.search_notes("forecast", 10).unwrap().len(), 1);

    b.record_note_visit(&plan.id).unwrap();
    a.trash_note(&plan.id).unwrap();
    a.delete_note(&plan.id).unwrap();
    sync_into(&b, &a);
    assert!(b.get_note(&plan.id).unwrap().is_none());
    for table in ["note_links", "note_search", "note_visits"] {
        let sql = format!("SELECT COUNT(*) FROM {table} WHERE note_id=?1");
        assert_eq!(sql_count(&b, &sql, &plan.id), 0, "{table}");
    }
    assert_eq!(
        b.note_links(&daily.id).unwrap().unlinked,
        ["Plan", "Missing"]
    );
}

#[test]
fn a_day_started_offline_on_two_devices_is_one_note_with_only_its_body_in_conflict() {
    let (a, b) = (synced(), synced());
    a.save_daily_note(DAY, "From A").unwrap();
    b.save_daily_note(DAY, "From B").unwrap();
    sync_both(&a, &b);

    for db in [&a, &b] {
        assert_eq!(db.list_recent_notes(10).unwrap().len(), 1);
        assert_eq!(
            note_conflicts(db),
            [("daily:2026-11-09".to_string(), "body".to_string())]
        );
    }
    let shown = a.get_daily_note(DAY).unwrap().unwrap().body;
    assert_eq!(b.get_daily_note(DAY).unwrap().unwrap().body, shown);

    // Editing now would discard the other version, so it waits for a choice.
    let error = a.save_daily_note(DAY, "typed over both").unwrap_err();
    assert_eq!(error.to_string(), CONFLICTED);
    assert_eq!(a.get_daily_note(DAY).unwrap().unwrap().body, shown);
    assert_eq!(note_conflicts(&a).len(), 1);

    // Choosing the version this device wasn't showing updates it here too.
    let other = if shown == "From A" {
        "From B"
    } else {
        "From A"
    };
    let conflict = a
        .list_frontier_conflicts()
        .unwrap()
        .into_iter()
        .find(|conflict| conflict.entity_type == "note")
        .unwrap();
    let chosen = conflict
        .candidates
        .iter()
        .find(|candidate| candidate.value == Some(serde_json::json!(other)))
        .unwrap();
    a.resolve_frontier_conflict(
        EntityType::Note,
        &conflict.entity_id,
        "body",
        &chosen.operation_id,
    )
    .unwrap();
    assert_eq!(a.get_daily_note(DAY).unwrap().unwrap().body, other);
    assert_eq!(a.search_notes(other, 10).unwrap().len(), 1);
    sync_into(&b, &a);
    assert_eq!(b.get_daily_note(DAY).unwrap().unwrap().body, other);
    assert!(note_conflicts(&a).is_empty());
    assert!(note_conflicts(&b).is_empty());
    a.save_daily_note(DAY, "settled").unwrap();
}

#[test]
fn an_edit_racing_trash_survives_in_the_trashed_note() {
    let (a, b) = (synced(), synced());
    let note = a.create_note("Draft", "v1").unwrap();
    sync_into(&b, &a);
    a.update_note(&note.id, "Draft", "v2 written while B trashed it")
        .unwrap();
    b.trash_note(&note.id).unwrap();
    sync_both(&a, &b);

    for db in [&a, &b] {
        let stored = db.get_note(&note.id).unwrap().unwrap();
        assert!(stored.trashed);
        assert!(stored.trashed_at.is_some());
        assert_eq!(stored.body, "v2 written while B trashed it");
        assert!(note_conflicts(db).is_empty());
        assert_eq!(db.list_trashed_notes(10).unwrap()[0].id, note.id);
        assert!(db.list_recent_notes(10).unwrap().is_empty());
    }
    b.restore_note(&note.id).unwrap();
    sync_into(&a, &b);
    assert!(!a.get_note(&note.id).unwrap().unwrap().trashed);
}

#[test]
fn trashing_on_two_devices_at_once_isnt_a_conflict() {
    let (a, b) = (synced(), synced());
    let note = a.create_note("Old", "").unwrap();
    sync_into(&b, &a);
    a.trash_note(&note.id).unwrap();
    b.trash_note(&note.id).unwrap();
    sync_both(&a, &b);
    assert!(note_conflicts(&a).is_empty());
    assert!(a.get_note(&note.id).unwrap().unwrap().trashed);
}

#[test]
fn an_edit_racing_permanent_deletion_leaves_the_note_deleted() {
    let (a, b) = (synced(), synced());
    let note = a.create_note("Gone", "v1").unwrap();
    a.trash_note(&note.id).unwrap();
    sync_into(&b, &a);
    a.delete_note(&note.id).unwrap();
    b.restore_note(&note.id).unwrap();
    b.update_note(&note.id, "Gone", "v2").unwrap();
    sync_both(&a, &b);
    assert!(a.get_note(&note.id).unwrap().is_none());
    assert!(b.get_note(&note.id).unwrap().is_none());
}

#[test]
fn edits_made_while_sync_is_off_stay_local_until_it_is_on() {
    let db = database();
    let note = db.create_note("Offline", "v1").unwrap();
    assert!(replica_fields(&db, &note.id).is_empty());
    db.update_note(&note.id, "Offline", "v2").unwrap();
    assert!(replica_fields(&db, &note.id).is_empty());

    db.set_beta_features_enabled(true).unwrap();
    db.reconcile_replicated_sync_backlog().unwrap();
    let recorded = replica_fields(&db, &note.id);
    assert_eq!(recorded.len(), 8);
    let peer = synced();
    sync_into(&peer, &db);
    assert_eq!(peer.get_note(&note.id).unwrap().unwrap().body, "v2");

    // Toggling excludeFromAi replicates across devices.
    db.set_note_exclude_from_ai(&note.id, true).unwrap();
    sync_into(&peer, &db);
    assert!(peer.get_note(&note.id).unwrap().unwrap().exclude_from_ai);
    db.set_note_exclude_from_ai(&note.id, false).unwrap();
    sync_into(&peer, &db);
    assert!(!peer.get_note(&note.id).unwrap().unwrap().exclude_from_ai);
    let recorded = replica_fields(&db, &note.id);

    // Only the fields edited while off are recorded again.
    db.set_beta_features_enabled(false).unwrap();
    db.update_note(&note.id, "Offline renamed", "v2").unwrap();
    assert_eq!(replica_fields(&db, &note.id), recorded);
    db.set_beta_features_enabled(true).unwrap();
    db.reconcile_replicated_sync_backlog().unwrap();
    let after = replica_fields(&db, &note.id);
    for ((field, before), (_, now)) in recorded.iter().zip(&after) {
        assert_eq!(before < now, field == "title", "{field}");
    }
}

#[test]
fn an_edit_made_while_sync_was_off_conflicts_with_a_peer_edit_instead_of_replacing_it() {
    let (a, b) = (synced(), synced());
    let note = a.create_note("Shared", "v1").unwrap();
    sync_into(&b, &a);
    b.set_beta_features_enabled(false).unwrap();
    b.update_note(&note.id, "Shared", "from B offline").unwrap();
    a.update_note(&note.id, "Shared", "from A").unwrap();

    // Sync records the backlog before it pulls (`sync_once`), so B's edit
    // and A's are concurrent and both are kept.
    b.set_beta_features_enabled(true).unwrap();
    b.reconcile_replicated_sync_backlog().unwrap();
    sync_both(&a, &b);
    let shown = a.get_note(&note.id).unwrap().unwrap().body;
    assert_eq!(b.get_note(&note.id).unwrap().unwrap().body, shown);
    for db in [&a, &b] {
        assert_eq!(note_conflicts(db), [(note.id.clone(), "body".to_string())]);
    }
}

#[test]
fn projection_leaves_a_note_with_unrecorded_local_changes_alone() {
    let db = synced();
    let note = db.create_note("Mine", "v1").unwrap();
    db.set_beta_features_enabled(false).unwrap();
    db.update_note(&note.id, "Mine", "local").unwrap();
    let mut payload = sync_payload(&note);
    payload["body"] = serde_json::json!("remote");
    db.upsert_synced_note(&note.id, &payload).unwrap();
    assert_eq!(db.get_note(&note.id).unwrap().unwrap().body, "local");
}

#[test]
fn deleting_a_note_the_replica_holds_is_recorded_even_while_sync_is_off() {
    let (a, b) = (synced(), synced());
    let note = a.create_note("Temp", "").unwrap();
    sync_into(&b, &a);
    a.set_beta_features_enabled(false).unwrap();
    a.trash_note(&note.id).unwrap();
    a.delete_note(&note.id).unwrap();
    a.set_beta_features_enabled(true).unwrap();
    a.reconcile_replicated_sync_backlog().unwrap();
    sync_into(&b, &a);
    assert!(b.get_note(&note.id).unwrap().is_none());
}

#[test]
fn a_body_is_refused_above_the_encoded_value_limit() {
    let db = synced();
    let note = db.create_note("Long", "").unwrap();
    let at_limit = "a".repeat(MAX_NOTE_BODY_BYTES - 2);
    assert_eq!(note_body_bytes(&at_limit), MAX_NOTE_BODY_BYTES);
    db.update_note(&note.id, "Long", &at_limit[1..]).unwrap();
    db.update_note(&note.id, "Long", &at_limit).unwrap();
    let error = db
        .update_note(&note.id, "Long", &format!("{at_limit}a"))
        .unwrap_err();
    assert_eq!(error.to_string(), TOO_LONG);
    // Newlines take two bytes once encoded, so a shorter body can be over.
    let newlines = "\n".repeat(MAX_NOTE_BODY_BYTES / 2);
    assert!(db.update_note(&note.id, "Long", &newlines).is_err());
    assert_eq!(db.get_note(&note.id).unwrap().unwrap().body, at_limit);
    assert!(db.create_note("Longer", &format!("{at_limit}a")).is_err());
}

#[test]
fn the_notes_budget_refuses_growth_past_it_but_allows_trimming() {
    let db = synced();
    let filler = db.create_note("Filler", "").unwrap();
    let note = db.create_note("Note", "abc").unwrap();
    let own = |db: &Database| sql_count(db, "SELECT sync_bytes FROM notes WHERE id=?1", &note.id);
    let set_filler = |bytes: i64| {
        db.test_connection()
            .unwrap()
            .execute(
                "UPDATE notes SET sync_bytes=?1 WHERE id=?2",
                params![bytes, filler.id],
            )
            .unwrap();
    };
    let limit = MAX_SYNCED_NOTES_TOTAL_BYTES as i64;
    // Growing by one byte to exactly the limit is allowed.
    set_filler(limit - own(&db) - 1);
    db.update_note(&note.id, "Note", "abcd").unwrap();
    assert_eq!(db.notes_storage().unwrap().used_bytes, limit as u64);
    // One byte past it is refused.
    let error = db.update_note(&note.id, "Note", "abcde").unwrap_err();
    assert_eq!(error.to_string(), OUT_OF_SPACE);
    assert!(db.create_note("New", "").is_err());
    // Over the budget (another device's notes arrived), edits that don't
    // grow the note still save.
    set_filler(limit);
    db.update_note(&note.id, "Note", "wxyz").unwrap();
    db.update_note(&note.id, "Note", "w").unwrap();
    assert_eq!(db.get_note(&note.id).unwrap().unwrap().body, "w");
    assert_eq!(
        db.notes_storage().unwrap().limit_bytes,
        MAX_SYNCED_NOTES_TOTAL_BYTES as u64
    );
}

#[test]
fn recent_notes_follow_edits_not_visits_and_search_skips_trash() {
    let db = database();
    let first = db.create_note("First", "alpha words").unwrap();
    let second = db.create_note("Second", "alpha more").unwrap();
    {
        let connection = db.test_connection().unwrap();
        connection
            .execute(
                "UPDATE notes SET updated_at=?2 WHERE id=?1",
                rusqlite::params![first.id, "2026-11-18T10:00:00Z"],
            )
            .unwrap();
        connection
            .execute(
                "UPDATE notes SET updated_at=?2 WHERE id=?1",
                rusqlite::params![second.id, "2026-12-20T10:00:00Z"],
            )
            .unwrap();
    }
    db.record_note_visit(&first.id).unwrap();
    let recent = db.list_recent_notes(10).unwrap();
    assert_eq!(recent[0].id, second.id);
    assert_eq!(recent[1].id, first.id);
    assert_eq!(recent[1].preview, "alpha words");
    assert!(recent[1].visited_at.is_some());
    assert_eq!(db.suggest_note_titles("", 10).unwrap()[0].id, first.id);
    db.update_note(&first.id, "First", "alpha words edited")
        .unwrap();
    assert_eq!(db.list_recent_notes(10).unwrap()[0].id, first.id);
    assert_eq!(db.list_recent_notes(1).unwrap().len(), 1);

    assert_eq!(db.search_notes("alpha", 10).unwrap().len(), 2);
    assert!(db.search_notes("   ", 10).unwrap().is_empty());
    let hit = &db.search_notes("words", 10).unwrap()[0];
    assert!(hit.match_snippet.contains("\u{1}words\u{2}"));
    db.trash_note(&first.id).unwrap();
    assert_eq!(db.search_notes("alpha", 10).unwrap().len(), 1);
    use crate::models::NoteSearchScope;
    let all = db
        .search_notes_in_scope("alpha", 10, NoteSearchScope::All)
        .unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(all.iter().filter(|hit| hit.trashed).count(), 1);
    let trash = db
        .search_notes_in_scope("alpha", 10, NoteSearchScope::Trash)
        .unwrap();
    assert_eq!(trash.len(), 1);
    assert_eq!(trash[0].id, first.id);
    assert!(trash[0].trashed);
    assert!(db
        .search_notes_in_scope("more", 10, NoteSearchScope::Trash)
        .unwrap()
        .is_empty());
    assert!(db
        .search_notes_in_scope(" ", 10, NoteSearchScope::All)
        .unwrap()
        .is_empty());
    assert_eq!(
        db.search_notes_in_scope("alpha", 1, NoteSearchScope::All)
            .unwrap()
            .len(),
        1
    );
    db.restore_note(&first.id).unwrap();
    assert!(db
        .search_notes_in_scope("alpha", 10, NoteSearchScope::Trash)
        .unwrap()
        .is_empty());
    assert_eq!(db.search_notes("alpha", 10).unwrap().len(), 2);
    db.record_note_visit("missing").unwrap();
    assert_eq!(
        sql_count(
            &db,
            "SELECT COUNT(*) FROM note_visits WHERE note_id=?1",
            "missing"
        ),
        0
    );
}

#[test]
fn a_long_body_preview_is_cut_with_an_ellipsis() {
    assert_eq!(preview("a\n\n b"), "a b");
    let words = "words ".repeat(23);
    assert_eq!(
        preview(&format!("{words}longer ending")),
        format!("{}…", words.trim_end())
    );
    let long = "x".repeat(PREVIEW_CHARS + 1);
    let cut = preview(&long);
    assert_eq!(cut.chars().count(), PREVIEW_CHARS);
    assert!(cut.ends_with('…'));
    assert_eq!(
        preview(&"x".repeat(PREVIEW_CHARS)),
        "x".repeat(PREVIEW_CHARS)
    );
}

#[test]
fn a_synced_note_must_match_its_entity_and_pass_validation() {
    let db = synced();
    let payload = serde_json::json!({"id": "n-1", "title": "T", "body": "", "createdAt": "2026-11-09T00:00:00Z"});
    assert!(db.upsert_synced_note("n-2", &payload).is_err());
    assert!(db
        .check_projection_readiness(
            EntityType::Note,
            &serde_json::json!({"id": "n-1", "title": "T"})
        )
        .is_err());
    db.upsert_synced_note("n-1", &payload).unwrap();
    let stored = db.get_note("n-1").unwrap().unwrap();
    assert!(!stored.trashed);
    assert_eq!(stored.created_at, "2026-11-09T00:00:00Z");
    // Applying the same payload again changes nothing.
    db.upsert_synced_note("n-1", &payload).unwrap();
    assert_eq!(db.get_note("n-1").unwrap().unwrap(), stored);
    // Projection writes nothing back to the replica.
    assert!(replica_fields(&db, "n-1").is_empty());
}

#[test]
fn a_save_based_on_an_older_version_writes_nothing_and_returns_the_current_note() {
    let (a, b) = (synced(), synced());
    let note = a.create_note("Shared", "v1").unwrap();
    sync_into(&b, &a);
    let loaded = b.get_note(&note.id).unwrap().unwrap();

    let saved = b
        .save_note(&note.id, "Shared", "v2 from B", &loaded.updated_at)
        .unwrap();
    assert!(saved.saved);
    let current = saved.note.unwrap();
    assert_eq!(current.body, "v2 from B");

    // A's edit, made after it saw B's, arrives while B keeps typing from the
    // version it loaded.
    sync_into(&a, &b);
    a.update_note(&note.id, "Shared", "v3 from A").unwrap();
    sync_into(&b, &a);
    let stale = b
        .save_note(&note.id, "Shared", "v4 from B", &current.updated_at)
        .unwrap();
    assert!(!stale.saved);
    assert_eq!(stale.note.as_ref().unwrap().body, "v3 from A");
    assert_eq!(b.get_note(&note.id).unwrap().unwrap().body, "v3 from A");

    // Saving again from the version now shown is the user's choice to replace it.
    let kept = b
        .save_note(
            &note.id,
            "Shared",
            "v4 from B",
            &stale.note.unwrap().updated_at,
        )
        .unwrap();
    assert!(kept.saved);

    a.trash_note(&note.id).unwrap();
    a.delete_note(&note.id).unwrap();
    sync_into(&b, &a);
    let deleted = b
        .save_note(&note.id, "Shared", "v5", &kept.note.unwrap().updated_at)
        .unwrap();
    assert_eq!(
        deleted,
        NoteSave {
            saved: false,
            note: None,
            relink: None,
        }
    );
}

#[test]
fn a_daily_save_checks_whether_the_day_gained_a_note_meanwhile() {
    let (a, b) = (synced(), synced());
    let empty = b.save_daily_note_edit(DAY, "", None).unwrap();
    assert_eq!(
        empty,
        NoteSave {
            saved: true,
            note: None,
            relink: None,
        }
    );

    a.save_daily_note_edit(DAY, "From A", None).unwrap();
    sync_into(&b, &a);
    let stale = b.save_daily_note_edit(DAY, "From B", None).unwrap();
    assert!(!stale.saved);
    let current = stale.note.unwrap();
    assert_eq!(current.body, "From A");

    let saved = b
        .save_daily_note_edit(DAY, "From A, then B", Some(&current.updated_at))
        .unwrap();
    assert!(saved.saved);
    assert_eq!(saved.note.unwrap().body, "From A, then B");
    assert!(b.save_daily_note_edit("2026-02-30", "x", None).is_err());
}

fn rename(db: &Database, id: &str, title: &str) -> NoteSave {
    let note = db.get_note(id).unwrap().unwrap();
    db.save_note(id, title, &note.body, &note.updated_at)
        .unwrap()
}

#[test]
fn renaming_a_note_points_links_in_other_notes_at_the_new_title() {
    let db = synced();
    let plan = db.create_note("Project Plan", "the plan").unwrap();
    let meeting = db
        .create_note(
            "Meeting",
            "See [[project plan]] and [[Project Plan|it]].\n`[[Project Plan]]`",
        )
        .unwrap();
    db.save_daily_note(DAY, "Worked on [[Project  Plan]]")
        .unwrap();
    let trashed = db.create_note("Old", "Was [[Project Plan]]").unwrap();
    db.trash_note(&trashed.id).unwrap();

    let saved = rename(&db, &plan.id, "Roadmap");
    assert_eq!(
        saved.relink,
        Some(NoteRelink {
            updated: 2,
            kept_old_link: vec![]
        })
    );
    assert_eq!(
        db.get_note(&meeting.id).unwrap().unwrap().body,
        "See [[Roadmap]] and [[Roadmap|it]].\n`[[Project Plan]]`"
    );
    assert_eq!(
        db.get_daily_note(DAY).unwrap().unwrap().body,
        "Worked on [[Roadmap]]"
    );
    assert_eq!(
        db.get_note(&trashed.id).unwrap().unwrap().body,
        "Was [[Project Plan]]"
    );
    // Only the body changed in the linking notes, and the index follows.
    assert_eq!(db.note_links(&plan.id).unwrap().backlinks.len(), 3);
    assert!(replica_fields(&db, &meeting.id)
        .iter()
        .any(|(field, counter)| field == "body" && *counter > 1));

    // Changing only case or spacing keeps links working without rewriting them.
    assert_eq!(rename(&db, &plan.id, "roadmap").relink, None);
    assert_eq!(
        db.get_note(&meeting.id).unwrap().unwrap().body,
        "See [[Roadmap]] and [[Roadmap|it]].\n`[[Project Plan]]`"
    );
}

#[test]
fn a_note_keeps_the_old_link_when_the_rename_would_pass_its_size_limit() {
    let db = synced();
    let plan = db.create_note("P", "").unwrap();
    let link = "[[P]]";
    let filler = "a".repeat(MAX_NOTE_BODY_BYTES - 2 - link.len());
    let full = db.create_note("Full", &format!("{filler}{link}")).unwrap();
    let below = db
        .create_note("Below", &format!("{}{link}", &filler[1..]))
        .unwrap();

    let saved = rename(&db, &plan.id, "PQ");
    assert_eq!(
        saved.relink,
        Some(NoteRelink {
            updated: 1,
            kept_old_link: vec!["Full".to_string()]
        })
    );
    assert!(db
        .get_note(&full.id)
        .unwrap()
        .unwrap()
        .body
        .ends_with("[[P]]"));
    assert!(db
        .get_note(&below.id)
        .unwrap()
        .unwrap()
        .body
        .ends_with("[[PQ]]"));
    assert_eq!(db.get_note(&plan.id).unwrap().unwrap().title, "PQ");
}

#[test]
fn a_note_in_conflict_keeps_the_old_link_instead_of_settling_the_conflict() {
    let (a, b) = (synced(), synced());
    let plan = a.create_note("Plan", "").unwrap();
    let journal = a.create_note("Journal", "about [[Plan]]").unwrap();
    sync_into(&b, &a);
    a.update_note(&journal.id, "Journal", "A: about [[Plan]]")
        .unwrap();
    b.update_note(&journal.id, "Journal", "B: about [[Plan]]")
        .unwrap();
    sync_both(&a, &b);
    assert!(note_conflicts(&a).contains(&(journal.id.clone(), "body".to_string())));

    let saved = rename(&a, &plan.id, "Plan B");
    assert_eq!(
        saved.relink,
        Some(NoteRelink {
            updated: 0,
            kept_old_link: vec!["Journal".to_string()]
        })
    );
    assert!(note_conflicts(&a).contains(&(journal.id.clone(), "body".to_string())));
}

#[test]
fn titles_are_suggested_by_contained_text_and_links_resolve_by_key() {
    let db = database();
    let roadmap = db.create_note("Product Roadmap", "").unwrap();
    let road = db.create_note("Road trip", "").unwrap();
    let gone = db.create_note("Roadkill", "").unwrap();
    db.trash_note(&gone.id).unwrap();
    db.save_daily_note(DAY, "road").unwrap();

    let titles = |query: &str| -> Vec<String> {
        db.suggest_note_titles(query, 10)
            .unwrap()
            .into_iter()
            .map(|note| note.title)
            .collect()
    };
    assert_eq!(titles("road"), ["Road trip", "Product Roadmap"]);
    assert_eq!(titles("  ROAD   trip "), ["Road trip"]);
    assert!(titles("").contains(&"Product Roadmap".to_string()));
    assert_eq!(db.suggest_note_titles("", 1).unwrap().len(), 1);

    assert_eq!(
        db.find_note_by_title("product   ROADMAP")
            .unwrap()
            .map(|note| note.id),
        Some(roadmap.id)
    );
    assert_eq!(
        db.find_note_by_title("Road trip")
            .unwrap()
            .map(|note| note.id),
        Some(road.id)
    );
    assert_eq!(db.find_note_by_title("Roadkill").unwrap(), None);

    let links = db
        .note_links(
            &db.create_note("Hub", "[[Road trip]] [[road TRIP]] [[Nowhere]]")
                .unwrap()
                .id,
        )
        .unwrap();
    assert_eq!(links.links, ["Road trip", "Nowhere"]);
    assert_eq!(links.unlinked, ["Nowhere"]);
}

#[test]
fn export_takes_every_note_outside_trash_days_first() {
    let db = database();
    db.create_note("beta", "").unwrap();
    db.create_note("Alpha", "").unwrap();
    let gone = db.create_note("Gone", "").unwrap();
    db.trash_note(&gone.id).unwrap();
    db.save_daily_note("2026-11-10", "later").unwrap();
    db.save_daily_note(DAY, "earlier").unwrap();
    let titles: Vec<String> = db
        .notes_for_export()
        .unwrap()
        .into_iter()
        .map(|note| note.title)
        .collect();
    assert_eq!(titles, [DAY, "2026-11-10", "Alpha", "beta"]);
}

#[test]
fn independently_created_titles_converge_without_publishing_projection_names() {
    let (a, b, c) = (synced(), synced(), synced());
    let first = a.create_note("Project plan", "first").unwrap();
    let second = b.create_note("PROJECT PLAN", "second").unwrap();
    let natural = c.create_note("Project plan 2", "natural suffix").unwrap();
    let links = c.create_note("Links", "[[project plan]]").unwrap();
    // Start with opposite local incumbents and bring a natural suffix in later.
    sync_both(&a, &b);
    sync_both(&c, &b);
    sync_both(&a, &c);
    sync_both(&a, &b);
    let (winner, loser) = if first.id < second.id {
        (&first, &second)
    } else {
        (&second, &first)
    };
    for db in [&a, &b, &c] {
        assert_eq!(
            db.get_note(&winner.id).unwrap().unwrap().title,
            winner.title
        );
        assert_eq!(
            db.get_note(&loser.id).unwrap().unwrap().title,
            format!("{} 3", loser.title)
        );
        assert_eq!(
            db.get_note(&natural.id).unwrap().unwrap().title,
            natural.title
        );
        assert_eq!(
            db.find_note_by_title("project   PLAN").unwrap().unwrap().id,
            winner.id
        );
        assert_eq!(
            db.note_links(&winner.id).unwrap().backlinks[0].note_id,
            links.id
        );
        assert!(db.note_links(&loser.id).unwrap().backlinks.is_empty());
        let titles = db.suggest_note_titles("project", 10).unwrap();
        assert_eq!(titles.len(), 3);
        assert_eq!(
            titles
                .iter()
                .map(|n| title_key(&n.title))
                .collect::<HashSet<_>>()
                .len(),
            3
        );
        assert!(note_conflicts(db).is_empty());
    }
    let before = replica_fields(&a, &loser.id);
    let projected = a.get_note(&loser.id).unwrap().unwrap();
    a.update_note(&loser.id, &projected.title, "edited body")
        .unwrap();
    let after = replica_fields(&a, &loser.id);
    assert_eq!(
        before.iter().find(|(f, _)| f == "title"),
        after.iter().find(|(f, _)| f == "title")
    );
    assert_eq!(
        a.note_sync_payloads()
            .unwrap()
            .into_iter()
            .find(|(id, _)| id == &loser.id)
            .unwrap()
            .1["title"],
        loser.title
    );
    sync_both(&a, &b);
    assert_eq!(b.get_note(&loser.id).unwrap().unwrap().body, "edited body");
    assert_eq!(
        b.get_note(&loser.id).unwrap().unwrap().title,
        projected.title
    );
    let stable = b.get_note(&loser.id).unwrap().unwrap();
    sync_into(&b, &a);
    assert_eq!(b.get_note(&loser.id).unwrap().unwrap(), stable);
    a.update_note(&loser.id, "Distinct title", "edited body")
        .unwrap();
    sync_both(&a, &b);
    assert_eq!(
        b.get_note(&loser.id).unwrap().unwrap().title,
        "Distinct title"
    );
}

#[test]
fn synced_restore_collisions_and_long_unicode_titles_stay_unique() {
    let (a, b) = (synced(), synced());
    let title = "界".repeat(MAX_NOTE_TITLE_CHARS);
    let old = a.create_note(&title, "old").unwrap();
    a.trash_note(&old.id).unwrap();
    sync_both(&a, &b);
    let replacement = b.create_note(&title, "new").unwrap();
    a.restore_note(&old.id).unwrap();
    sync_both(&a, &b);
    let (winner, loser) = if old.id < replacement.id {
        (&old, &replacement)
    } else {
        (&replacement, &old)
    };
    for db in [&a, &b] {
        let restored = db.get_note(&loser.id).unwrap().unwrap();
        assert_eq!(restored.title.chars().count(), MAX_NOTE_TITLE_CHARS);
        assert_eq!(
            restored.title,
            format!("{} 2", "界".repeat(MAX_NOTE_TITLE_CHARS - 2))
        );
        assert!(clean_note_title(&restored.title).is_ok());
        assert_eq!(
            db.find_note_by_title(&title).unwrap().unwrap().id,
            winner.id
        );
    }
    // Removing the winner frees the authored title on both peers.
    a.trash_note(&winner.id).unwrap();
    sync_both(&a, &b);
    assert_eq!(a.get_note(&loser.id).unwrap().unwrap().title, title);
    assert_eq!(b.get_note(&loser.id).unwrap().unwrap().title, title);
}

#[test]
fn offline_body_edits_of_disambiguated_notes_keep_the_authored_title() {
    let (a, b) = (synced(), synced());
    let first = a.create_note("Plan", "first").unwrap();
    let second = b.create_note("Plan", "second").unwrap();
    sync_both(&a, &b);
    let loser = if first.id > second.id {
        &first
    } else {
        &second
    };
    let projected = a.get_note(&loser.id).unwrap().unwrap();
    assert_eq!(projected.title, "Plan 2");
    a.set_beta_features_enabled(false).unwrap();
    a.update_note(&loser.id, &projected.title, "offline body")
        .unwrap();
    a.set_beta_features_enabled(true).unwrap();
    a.reconcile_replicated_sync_backlog().unwrap();
    sync_both(&a, &b);
    assert_eq!(b.get_note(&loser.id).unwrap().unwrap().title, "Plan 2");
    assert_eq!(b.get_note(&loser.id).unwrap().unwrap().body, "offline body");
    assert_eq!(
        a.note_sync_payloads()
            .unwrap()
            .into_iter()
            .find(|(id, _)| id == &loser.id)
            .unwrap()
            .1["title"],
        "Plan"
    );
}

#[test]
fn synced_titles_are_independent_of_arrival_order_and_replays() {
    let (a, b) = (synced(), synced());
    let payloads = [
        serde_json::json!({"id":"n-a", "title":"Plan", "body":"one"}),
        serde_json::json!({"id":"n-b", "title":"plan", "body":"two"}),
        serde_json::json!({"id":"n-c", "title":"Plan 2", "body":"three"}),
    ];
    for payload in &payloads {
        a.upsert_synced_note(payload["id"].as_str().unwrap(), payload)
            .unwrap();
    }
    for payload in payloads.iter().rev() {
        b.upsert_synced_note(payload["id"].as_str().unwrap(), payload)
            .unwrap();
    }
    for db in [&a, &b] {
        assert_eq!(db.get_note("n-a").unwrap().unwrap().title, "Plan");
        assert_eq!(db.get_note("n-b").unwrap().unwrap().title, "plan 3");
        assert_eq!(db.get_note("n-c").unwrap().unwrap().title, "Plan 2");
        let stable = db.get_note("n-b").unwrap().unwrap();
        db.upsert_synced_note("n-b", &payloads[1]).unwrap();
        assert_eq!(db.get_note("n-b").unwrap().unwrap(), stable);
        assert!(replica_fields(db, "n-b").is_empty());
        assert_eq!(db.search_notes("plan", 10).unwrap().len(), 3);
    }
}

#[test]
fn upgrading_existing_duplicate_titles_repairs_names_and_search_without_sync_writes() {
    let db = synced();
    let first = db.create_note("Plan", "first body").unwrap();
    let second = db.create_note("Different", "second body").unwrap();
    let before = replica_fields(&db, &second.id);
    {
        let mut connection = db.test_connection().unwrap();
        connection
            .execute(
                "UPDATE notes SET title='Plan', title_key='plan' WHERE id=?1",
                [&second.id],
            )
            .unwrap();
        connection
            .execute(
                "UPDATE note_search SET title='Plan' WHERE note_id=?1",
                [&second.id],
            )
            .unwrap();
        connection
            .execute_batch("ALTER TABLE notes DROP COLUMN authored_title; PRAGMA user_version=102;")
            .unwrap();
        crate::schema::migrate(&mut connection).unwrap();
    }
    let (winner, loser) = if first.id < second.id {
        (&first, &second)
    } else {
        (&second, &first)
    };
    assert_eq!(db.get_note(&winner.id).unwrap().unwrap().title, "Plan");
    assert_eq!(db.get_note(&loser.id).unwrap().unwrap().title, "Plan 2");
    assert_eq!(db.get_note(&first.id).unwrap().unwrap().body, "first body");
    assert_eq!(
        db.get_note(&second.id).unwrap().unwrap().body,
        "second body"
    );
    assert_eq!(db.search_notes("plan", 10).unwrap().len(), 2);
    assert_eq!(replica_fields(&db, &second.id), before);
}

#[test]
fn two_devices_importing_one_note_agree_except_on_text_that_differs() {
    let (a, b) = (synced(), synced());
    let imported = |created_at: &str, body: &str| Note {
        id: "import-0123456789abcdef0123456789abcdef".into(),
        title: "Retreat".into(),
        authored_title: None,
        body: body.into(),
        daily_date: None,
        created_at: created_at.into(),
        updated_at: created_at.into(),
        trashed: false,
        starred: false,
        exclude_from_ai: false,
        trashed_at: None,
    };
    // Each device read the file with its own modification time.
    assert!(a
        .import_note(imported("2026-09-01T10:00:00Z", "Plans"), &[])
        .unwrap());
    assert!(b
        .import_note(imported("2026-09-03T08:00:00Z", "Plans"), &[])
        .unwrap());
    sync_both(&a, &b);
    for db in [&a, &b] {
        let all = db.list_frontier_conflicts().unwrap();
        assert!(
            all.iter().all(|conflict| conflict.entity_type != "note"),
            "{all:?}"
        );
        assert!(!db
            .import_note(imported("2026-09-01T10:00:00Z", "Plans"), &[])
            .unwrap());
    }

    // Text that really differs is still a conflict to resolve.
    let (c, d) = (synced(), synced());
    c.import_note(imported("2026-09-01T10:00:00Z", "Plans"), &[])
        .unwrap();
    d.import_note(imported("2026-09-01T10:00:00Z", "Other plans"), &[])
        .unwrap();
    sync_both(&c, &d);
    let id = "import-0123456789abcdef0123456789abcdef".to_string();
    assert_eq!(note_conflicts(&c), [(id, "body".to_string())]);
}

#[test]
fn a_note_trashed_on_another_device_while_typing_comes_back_stale_not_as_an_error() {
    let (a, b) = (synced(), synced());
    let note = a.create_note("Shared", "v1").unwrap();
    a.save_daily_note(DAY, "today").unwrap();
    sync_both(&a, &b);
    let loaded = b.get_note(&note.id).unwrap().unwrap();
    let day = b.get_daily_note(DAY).unwrap().unwrap();

    // A trashes both while B is typing; trashing changes no text.
    a.trash_note(&note.id).unwrap();
    a.trash_note(&day.id).unwrap();
    sync_both(&a, &b);
    let trashed = b.get_note(&note.id).unwrap().unwrap();
    assert!(trashed.trashed);
    assert_eq!(trashed.updated_at, loaded.updated_at);

    let save = b
        .save_note(&note.id, "Shared", "typed on B", &loaded.updated_at)
        .unwrap();
    assert!(!save.saved);
    assert!(save.note.unwrap().trashed);
    let save = b
        .save_daily_note_edit(DAY, "typed on B", Some(&day.updated_at))
        .unwrap();
    assert!(!save.saved);
    assert!(save.note.unwrap().trashed);
    assert_eq!(b.get_note(&note.id).unwrap().unwrap().body, "v1");

    // Restoring it, then saving over the version it now is, keeps the typing.
    let restored = b.restore_note(&note.id).unwrap();
    let save = b
        .save_note(&note.id, "Shared", "typed on B", &restored.updated_at)
        .unwrap();
    assert!(save.saved);
    assert_eq!(save.note.unwrap().body, "typed on B");
}

#[test]
fn note_tasks_completed_window_requires_checked_unconflicted_records_in_bounds() {
    let db = synced();
    let note = db
        .create_note("Window", "- ( ) Done\n- ( ) Open\n")
        .unwrap();
    let done = db
        .list_note_tasks()
        .unwrap()
        .into_iter()
        .find(|task| task.title == "Done")
        .unwrap();
    db.patch_note_item(
        &note.id,
        &done.marker_id,
        &note.updated_at,
        Some(true),
        None,
    )
    .unwrap();
    let completed = db
        .list_note_tasks()
        .unwrap()
        .into_iter()
        .find(|task| task.marker_id == done.marker_id)
        .unwrap();
    assert!(completed.checked);
    let at = completed.completed_at.unwrap();
    let instant = chrono::DateTime::parse_from_rfc3339(&at).unwrap();
    let day_before =
        (instant - chrono::Duration::days(1)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let day_after =
        (instant + chrono::Duration::days(1)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let at_z = instant.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);

    // The window holds the checked task only: the open one never matches,
    // and the unbounded list still returns both.
    let window = db
        .list_note_tasks_completed_between(Some(&day_before), Some(&day_after))
        .unwrap();
    assert_eq!(window.len(), 1);
    assert_eq!(window[0].marker_id, done.marker_id);
    assert_eq!(db.list_note_tasks().unwrap().len(), 2);

    // Inclusive start, exclusive end, compared as instants: the stored
    // `+00:00` stamp and a `Z` bound naming the same instant agree.
    for bound in [&at, &at_z] {
        let window = db
            .list_note_tasks_completed_between(Some(bound), Some(&day_after))
            .unwrap();
        assert_eq!(window.len(), 1, "start {bound} is inclusive");
        let window = db
            .list_note_tasks_completed_between(Some(&day_before), Some(bound))
            .unwrap();
        assert!(window.is_empty(), "end {bound} is exclusive");
    }

    // Open sides and degenerate or malformed windows.
    assert_eq!(
        db.list_note_tasks_completed_between(Some(&day_before), None)
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        db.list_note_tasks_completed_between(None, Some(&day_after))
            .unwrap()
            .len(),
        1
    );
    assert!(db
        .list_note_tasks_completed_between(Some(&at), Some(&at))
        .unwrap()
        .is_empty());
    assert!(db
        .list_note_tasks_completed_between(Some("not-a-date"), None)
        .is_err());
    assert!(db
        .list_note_tasks_completed_between(None, Some("2026-13-40"))
        .is_err());

    // A conflicted note's tasks never match, even checked and in bounds.
    let a = synced();
    let b = synced();
    let shared = a.create_note("Follow up", "- ( ) Call\n").unwrap();
    sync_both(&a, &b);
    let marker = a.list_note_tasks().unwrap()[0].marker_id.clone();
    let remote = b.get_note(&shared.id).unwrap().unwrap();
    b.patch_note_item(&shared.id, &marker, &remote.updated_at, Some(true), None)
        .unwrap();
    a.update_note(
        &shared.id,
        "Follow up",
        &(shared.body.clone() + "\nLocal text\n"),
    )
    .unwrap();
    sync_both(&a, &b);
    assert!(a.list_note_tasks().unwrap()[0].conflicted);
    let wide = a
        .list_note_tasks_completed_between(Some(&day_before), Some(&day_after))
        .unwrap();
    assert!(wide.is_empty(), "conflicted tasks stay out of the window");
}

#[test]
fn note_tasks_project_save_toggle_convert_and_restore_without_creating_task_entities() {
    let db = synced();
    let note = db
        .create_note("Checklist vs Tasks", "- [ ] Milk\n- ( ) Send proposal\n")
        .unwrap();
    let tasks = db.list_note_tasks().unwrap();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0].title, "Send proposal");
    let marker = &tasks[0].marker_id;
    let done = db
        .patch_note_item(&note.id, marker, &note.updated_at, Some(true), None)
        .unwrap();
    assert!(db.list_note_tasks().unwrap()[0].checked);
    assert!(done.body.contains("- [ ] Milk"));
    assert!(done.body.contains("- (x) Send proposal"));
    assert!(db
        .patch_note_item(&note.id, marker, &note.updated_at, Some(false), None)
        .is_err());
    let square = db
        .patch_note_item(&note.id, marker, &done.updated_at, None, Some(false))
        .unwrap();
    assert!(db.list_note_tasks().unwrap().is_empty());
    let round = db
        .patch_note_item(&note.id, marker, &square.updated_at, None, Some(true))
        .unwrap();
    assert_eq!(db.list_note_tasks().unwrap()[0].marker_id, *marker);
    db.trash_note(&note.id).unwrap();
    assert!(db.list_note_tasks().unwrap().is_empty());
    assert!(db
        .patch_note_item(&note.id, marker, &round.updated_at, Some(false), None)
        .is_err());
    db.restore_note(&note.id).unwrap();
    assert_eq!(db.list_note_tasks().unwrap().len(), 1);
    assert_eq!(
        sql_count(
            &db,
            "SELECT count(*) FROM sync_values WHERE entity_type='task' AND entity_id=?1",
            marker
        ),
        0
    );
    db.trash_note(&note.id).unwrap();
    db.delete_note(&note.id).unwrap();
    assert!(db.list_note_tasks().unwrap().is_empty());
}

fn link_only(
    db: &Database,
    thread: &str,
    expected: Option<&str>,
) -> DbResult<crate::db::NoteAddition> {
    use crate::db::note_additions::{AddTarget, AddToNoteRequest};
    db.add_to_note(
        &AddToNoteRequest {
            target: AddTarget::Note {
                id: format!("daily:{DAY}"),
            },
            expected: expected.map(str::to_string),
            thread: thread.into(),
            message: String::new(),
            quote: None,
            draft: None,
            date_label: String::new(),
            files: Vec::new(),
        },
        Vec::new(),
    )
}

#[test]
fn added_conversation_references_are_atomic_idempotent_and_preserve_authored_text() {
    let db = database();
    let before = db.get_daily_note(DAY).unwrap();
    assert!(before.is_none());
    let captured = link_only(&db, "welcome", None).unwrap();
    assert!(captured.added);
    let doc = db.note_document(&captured.note.id).unwrap();
    assert_eq!(doc.links.len(), 1);
    assert!(doc.items.is_empty());
    let reference = &doc.links[0].reference;
    assert_eq!(
        db.resolve_note_conversation(reference).unwrap().as_deref(),
        Some("welcome")
    );
    assert_eq!(db.note_backlinks(reference).unwrap().len(), 1);
    let duplicate = link_only(&db, "welcome", Some(&captured.note.updated_at)).unwrap();
    assert!(!duplicate.added);
    assert_eq!(duplicate.note.updated_at, captured.note.updated_at);
    assert!(link_only(&db, "roadmap", None).is_err());
    let saved = db
        .save_daily_note_edit(DAY, "User text\n```\n", Some(&captured.note.updated_at))
        .unwrap()
        .note
        .unwrap();
    assert!(link_only(&db, "roadmap", Some(&saved.updated_at)).is_err());
    assert_eq!(db.get_note(&saved.id).unwrap().unwrap().body, saved.body);
    db.trash_note(&saved.id).unwrap();
    assert!(db.note_backlinks(reference).unwrap().is_empty());
    assert!(link_only(&db, "welcome", Some(&saved.updated_at)).is_err());
}

#[test]
fn note_task_projection_converges_and_conflicts_cannot_be_toggled() {
    let a = synced();
    let b = synced();
    let note = a.create_note("Follow up", "- ( ) Call\n").unwrap();
    sync_both(&a, &b);
    let marker = a.list_note_tasks().unwrap()[0].marker_id.clone();
    let remote = b.get_note(&note.id).unwrap().unwrap();
    b.patch_note_item(&note.id, &marker, &remote.updated_at, Some(true), None)
        .unwrap();
    a.update_note(
        &note.id,
        "Follow up",
        &(note.body.clone() + "\nLocal text\n"),
    )
    .unwrap();
    sync_both(&a, &b);
    assert_eq!(
        a.list_note_tasks().unwrap()[0].checked,
        b.list_note_tasks().unwrap()[0].checked
    );
    assert!(a.list_note_tasks().unwrap()[0].conflicted);
    let current = a.get_note(&note.id).unwrap().unwrap();
    assert!(a
        .patch_note_item(
            &note.id,
            &marker,
            &current.updated_at,
            Some(!a.list_note_tasks().unwrap()[0].checked),
            None
        )
        .is_err());
    assert_eq!(a.get_note(&note.id).unwrap().unwrap().body, current.body);
}

#[test]
fn event_note_links_keep_provider_identity_across_rescheduling_and_account_collisions() {
    let db = database();
    db.adopt_calendar_account("you@example.com").unwrap();
    let mut event:crate::models::ScheduleEvent=serde_json::from_value(serde_json::json!({
        "id":"cal:instance-original","seriesId":"cal:series","accountId":"you@example.com","calendarId":"cal",
        "title":"Weekly review","start":"2026-11-10T09:00:00Z","end":"2026-11-10T10:00:00Z",
        "allDay":false,"attendees":[],"attendeeResponses":{},"canRespond":false,"canEdit":true
    })).unwrap();
    db.cache_note_events("you@example.com", &[], "", "", std::slice::from_ref(&event))
        .unwrap();
    let choices = db.note_link_choices("event", "Weekly").unwrap();
    assert_eq!(choices.len(), 2);
    let instance = choices
        .iter()
        .find(|c| c.reference.id == event.id)
        .unwrap()
        .reference
        .clone();
    let series = choices
        .iter()
        .find(|c| c.reference.id == "cal:series")
        .unwrap()
        .reference
        .clone();
    let note = db
        .create_note(
            "Review notes",
            &format!("[Meeting]({})", instance.href().unwrap()),
        )
        .unwrap();
    event.start = "2026-11-11T14:00:00Z".into();
    event.end = "2026-11-11T15:00:00Z".into();
    db.cache_note_events("you@example.com", &[], "", "", std::slice::from_ref(&event))
        .unwrap();
    assert_eq!(
        db.resolve_note_event(&instance).unwrap().unwrap().start,
        event.start
    );
    assert!(db.resolve_note_event(&series).unwrap().is_some());
    assert!(db
        .resolve_note_event(&crate::note_entities::NoteReference {
            account: Some("other@example.com".into()),
            ..instance.clone()
        })
        .unwrap()
        .is_none());
    assert_eq!(db.note_backlinks(&instance).unwrap()[0].note_id, note.id);
    db.forget_note_event("you@example.com", "cal", &event.id)
        .unwrap();
    assert!(db.resolve_note_event(&instance).unwrap().is_none());
    assert_eq!(db.note_document(&note.id).unwrap().links.len(), 1);
    db.cache_note_events("you@example.com", &[], "", "", std::slice::from_ref(&event))
        .unwrap();
    db.remove_calendar_account("you@example.com").unwrap();
    assert!(db.resolve_note_event(&instance).unwrap().is_none());
    db.adopt_calendar_account("you@example.com").unwrap();
    assert!(db.resolve_note_event(&instance).unwrap().is_none());
    assert_eq!(db.note_document(&note.id).unwrap().links.len(), 1);
}

#[test]
fn forgetting_a_series_drops_only_that_series_occurrences() {
    let db = database();
    db.adopt_calendar_account("you@example.com").unwrap();
    db.adopt_calendar_account("other@example.com").unwrap();
    let cached_event = |id: &str, series: Option<&str>, account: &str| {
        let mut value = serde_json::json!({
            "id": id, "accountId": account, "calendarId": "cal",
            "title": "Weekly review", "start": "2026-11-10T09:00:00Z",
            "end": "2026-11-10T10:00:00Z", "allDay": false,
            "attendees": [], "attendeeResponses": {}, "canRespond": false,
            "canEdit": true
        });
        if let Some(series) = series {
            value["seriesId"] = serde_json::json!(series);
        }
        let event: crate::models::ScheduleEvent = serde_json::from_value(value).unwrap();
        db.cache_note_events(account, &[], "", "", std::slice::from_ref(&event))
            .unwrap();
    };
    cached_event("cal:inst-1", Some("cal:series"), "you@example.com");
    cached_event("cal:inst-2", Some("cal:series"), "you@example.com");
    cached_event("cal:series", None, "you@example.com");
    cached_event("cal:solo", None, "you@example.com");
    cached_event("cal:inst-9", Some("cal:series"), "other@example.com");
    let reference = |id: &str, account: &str| crate::note_entities::NoteReference {
        version: 1,
        kind: "event".into(),
        id: id.into(),
        account: Some(account.into()),
        calendar: Some("cal".into()),
        note: None,
        contact: None,
        series: None,
    };
    assert!(db
        .resolve_note_event(&reference("cal:inst-1", "you@example.com"))
        .unwrap()
        .is_some());
    db.forget_note_events_for_series("you@example.com", "cal", "cal:series")
        .unwrap();
    assert!(db
        .resolve_note_event(&reference("cal:inst-1", "you@example.com"))
        .unwrap()
        .is_none());
    assert!(db
        .resolve_note_event(&reference("cal:inst-2", "you@example.com"))
        .unwrap()
        .is_none());
    assert!(db
        .resolve_note_event(&reference("cal:series", "you@example.com"))
        .unwrap()
        .is_none());
    assert!(db
        .resolve_note_event(&reference("cal:solo", "you@example.com"))
        .unwrap()
        .is_some());
    assert!(db
        .resolve_note_event(&reference("cal:inst-9", "other@example.com"))
        .unwrap()
        .is_some());
}

#[test]
fn conversation_link_check_requires_an_account() {
    let db = database();
    let reference = crate::note_entities::NoteReference {
        version: 1,
        kind: "conversation".into(),
        id: "provider-id".into(),
        account: None,
        calendar: None,
        note: None,
        contact: None,
        series: None,
    };
    let parsed = crate::note_entities::parse("note-id", "").unwrap();
    let result = db.with_transaction(|tx| {
        crate::db::note_entities::links_conversation(tx, &parsed, &reference)
    });
    assert!(matches!(result, Err(DatabaseError::Validation(_))));
}

#[test]
fn conversation_note_links_follow_verified_aliases_but_never_match_subjects_or_other_accounts() {
    let db = database();
    let detail = db.get_thread("welcome").unwrap();
    let reference = crate::note_entities::NoteReference {
        version: 1,
        kind: "conversation".into(),
        id: "old-provider-id".into(),
        account: Some(detail.thread.account_id.clone()),
        calendar: None,
        note: None,
        contact: None,
        series: None,
    };
    let note = db
        .create_note(
            "Mail references",
            &format!("[Mail]({})", reference.href().unwrap()),
        )
        .unwrap();
    assert!(db.resolve_note_conversation(&reference).unwrap().is_none());
    db.test_connection()
        .unwrap()
        .execute(
            "INSERT INTO imap_thread_aliases(account_id,old_id,new_id) VALUES (?1,?2,?3)",
            rusqlite::params![
                detail.thread.account_id,
                reference.id,
                detail.thread.provider_thread_id
            ],
        )
        .unwrap();
    assert_eq!(
        db.resolve_note_conversation(&reference).unwrap().as_deref(),
        Some("welcome")
    );
    let current = crate::note_entities::NoteReference {
        id: detail.thread.provider_thread_id,
        ..reference.clone()
    };
    assert_eq!(db.note_backlinks(&current).unwrap()[0].note_id, note.id);
    assert!(db
        .resolve_note_conversation(&crate::note_entities::NoteReference {
            account: Some("other@example.com".into()),
            ..reference
        })
        .unwrap()
        .is_none());
}

#[test]
fn v103_upgrade_indexes_existing_round_tasks_without_authoring_note_edits() {
    let db = synced();
    let note = db.create_note("Earlier note", "").unwrap();
    let before = replica_fields(&db, &note.id);
    {
        let mut connection = db.test_connection().unwrap();
        connection
            .execute(
                "UPDATE notes SET body='- [ ] Checklist\n- ( ) Existing task\n' WHERE id=?1",
                [&note.id],
            )
            .unwrap();
        connection.execute_batch("DROP TABLE note_tasks; DROP TABLE note_entity_links; DROP TABLE note_index_warnings; DROP TABLE note_event_cache; PRAGMA user_version=103;").unwrap();
        crate::schema::migrate(&mut connection).unwrap();
    }
    assert_eq!(db.list_note_tasks().unwrap().len(), 1);
    let loaded = db.get_note(&note.id).unwrap().unwrap();
    assert_eq!(loaded.updated_at, note.updated_at);
    assert_eq!(loaded.body, "- [ ] Checklist\n- ( ) Existing task\n");
    assert_eq!(replica_fields(&db, &note.id), before);
    assert!(!db.note_document(&note.id).unwrap().items[1].persisted);
}

#[test]
fn v150_adds_task_origin_and_reindexes_it_without_editing_notes() {
    let db = database();
    let note = db
        .create_note(
            "Earlier note",
            "- 2:15 PM for Chat <!-- threestrands-follow-through -->\n  - ( ) Legacy task\n- ( ) Suggested task <!-- threestrands-origin:ai -->\n- ( ) Mine\n",
        )
        .unwrap();
    // The old parser's origin-marker probe started at byte 89, inside the
    // em dash in this synthetic task. Insert it as text already on disk.
    let unicode_title = format!(
        "{}—{}",
        "a".repeat(81),
        "b".repeat(crate::note_entities::ORIGIN_AI_MARKER.len() - 1)
    );
    let legacy_body = format!("{}- ( ) {unicode_title}\n", note.body);
    {
        let mut connection = db.test_connection().unwrap();
        connection
            .execute_batch("UPDATE note_tasks SET origin=NULL; PRAGMA user_version=149;")
            .unwrap();
        connection
            .execute(
                "UPDATE notes SET body=?1 WHERE id=?2",
                rusqlite::params![legacy_body, note.id],
            )
            .unwrap();
        crate::schema::migrate(&mut connection).unwrap();
        let version: i64 = connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, crate::schema::LATEST_VERSION);
    }
    let loaded = db.get_note(&note.id).unwrap().unwrap();
    assert_eq!(loaded.updated_at, note.updated_at);
    assert_eq!(loaded.body, legacy_body);
    let origin_of = |title: &str| {
        db.list_note_tasks()
            .unwrap()
            .into_iter()
            .find(|task| task.title == title)
            .unwrap()
            .origin
    };
    assert_eq!(origin_of("Legacy task").as_deref(), Some("ai"));
    assert_eq!(origin_of("Suggested task").as_deref(), Some("ai"));
    assert_eq!(origin_of("Mine"), None);
    assert_eq!(origin_of(&unicode_title), None);
}

#[test]
fn adding_task_identity_past_the_body_budget_rolls_back_text_and_projection() {
    let db = database();
    let note = db.create_note("Budget", "Kept text").unwrap();
    let body = format!("- ( ) {}", "x".repeat(MAX_NOTE_BODY_BYTES - 10));
    assert!(note_body_bytes(&body) <= MAX_NOTE_BODY_BYTES);
    assert!(db
        .save_note(&note.id, &note.title, &body, &note.updated_at)
        .is_err());
    assert_eq!(db.get_note(&note.id).unwrap().unwrap(), note);
    assert!(db.list_note_tasks().unwrap().is_empty());
}

#[test]
fn received_over_limit_notes_remain_readable_with_warning_and_no_partial_task_index() {
    let db = database();
    let id = uuid::Uuid::new_v4().to_string();
    let payload = serde_json::json!({"id":id,"title":"From an older device","body":"- ( ) Task\n".repeat(threestrands_sync_protocol::MAX_NOTE_TASKS+1),"createdAt":"2026-11-10T00:00:00Z","trashed":false});
    db.upsert_synced_note(&id, &payload).unwrap();
    assert!(db.list_note_tasks().unwrap().is_empty());
    assert!(!db.get_note(&id).unwrap().unwrap().body.is_empty());
    assert_eq!(db.note_task_warnings().unwrap().len(), 1);
    assert!(db.note_document(&id).unwrap().warning.is_some());
    let mut trimmed = payload.clone();
    trimmed["body"] = serde_json::json!("- ( ) One task\n");
    db.upsert_synced_note(&id, &trimmed).unwrap();
    assert_eq!(db.list_note_tasks().unwrap().len(), 1);
    assert!(db.note_task_warnings().unwrap().is_empty());
}

#[test]
fn note_task_ids_and_entity_references_survive_folder_export_and_import() {
    let source = database();
    let note = source
        .create_note("Outbound", "- ( ) Follow through\n")
        .unwrap();
    let marker = source.list_note_tasks().unwrap()[0].marker_id.clone();
    let reference = crate::note_entities::NoteReference {
        version: 1,
        kind: "task".into(),
        id: marker.clone(),
        account: None,
        calendar: None,
        note: Some(note.id.clone()),
        contact: None,
        series: None,
    };
    let saved = source
        .update_note(
            &note.id,
            &note.title,
            &format!("{}\n[Task]({})\n", note.body, reference.href().unwrap()),
        )
        .unwrap();
    let folder = crate::test_util::TempDir::named("note-task-round-trip");
    crate::notes_export::export(
        folder.path(),
        &source.notes_for_export().unwrap(),
        &[],
        |_| Ok(None),
        false,
    )
    .unwrap();
    let target = database();
    let plan = crate::notes_import::plan(
        folder.path(),
        &crate::notes_import::Existing {
            ids: HashSet::new(),
            titles: HashSet::new(),
        },
    )
    .unwrap();
    let result = crate::notes_import::run(plan, |note, files| {
        target.import_note(note, files).map_err(|e| e.to_string())
    });
    assert_eq!(result.notes, 1);
    let imported = target.get_note(&note.id).unwrap().unwrap();
    assert_eq!(imported.body, saved.body);
    assert_eq!(target.list_note_tasks().unwrap()[0].marker_id, marker);
    assert_eq!(
        target.note_backlinks(&reference).unwrap()[0].note_id,
        note.id
    );
}

fn saved_contact(db: &Database, name: &str, addresses: &[&str]) -> crate::models::ContactProfile {
    db.save_contact_profile(&crate::models::SaveContactRequest {
        birthday: None,
        keep_in_touch: None,
        id: None,
        display_name: Some(name.into()),
        role: None,
        company: None,
        phone: None,
        location: None,
        bio: None,
        notes: None,
        links: vec![],
        photo_data: None,
        favorite: false,
        addresses: addresses.iter().map(|a| a.to_string()).collect(),
        time_zone: None,
    })
    .unwrap()
}

#[test]
fn note_contact_choices_search_names_and_addresses_without_confusing_identical_names() {
    let db = database();
    let ada = saved_contact(&db, "Ada", &["ada@example.com", "ada@work.example"]);
    let other = saved_contact(&db, "Ada", &["other@example.com"]);
    let choices = db.note_link_choices("contact", "Ada").unwrap();
    assert_eq!(choices.len(), 2);
    let targets: HashSet<_> = choices
        .iter()
        .map(|choice| choice.reference.contact.clone().unwrap())
        .collect();
    assert_eq!(targets, HashSet::from([ada.id.clone(), other.id]));
    let choices = db.note_link_choices("contact", "ada@work.example").unwrap();
    assert_eq!(choices.len(), 1);
    assert_eq!(choices[0].label, "Ada");
    assert!(choices[0].detail.contains("ada@work.example"));
    assert!(choices[0].reference.validate());
    assert_eq!(
        db.resolve_note_contact(&choices[0].reference).unwrap(),
        Some(ada.id)
    );
    assert!(db
        .note_link_choices("contact", "Nobody here")
        .unwrap()
        .is_empty());
}

#[test]
fn note_conversation_choices_search_participants_and_keep_account_scoped_provider_ids() {
    let db = database();
    for account in ["personal@example.com", "work@example.com"] {
        db.adopt_account(account).unwrap();
        let mut message = crate::db::test_support::message(
            &format!("message-{account}"),
            "same-provider-thread",
            "2026-11-10T12:00:00Z",
            "review",
        );
        message.subject = "Project review".into();
        message.from = account.into();
        message.to = vec!["Jane <jane@example.com>".into()];
        db.upsert_thread(account, &[message]).unwrap();
    }
    let choices = db.note_link_choices("conversation", "Jane").unwrap();
    assert_eq!(choices.len(), 2);
    for choice in &choices {
        assert_eq!(choice.label, "Project review");
        assert_eq!(choice.reference.id, "same-provider-thread");
        assert_eq!(choice.sent_at.as_deref(), Some("2026-11-10T12:00:00Z"));
        assert!(choice.detail.contains("jane@example.com"));
        assert!(choice.reference.validate());
    }
    let first = db
        .resolve_note_conversation(&choices[0].reference)
        .unwrap()
        .unwrap();
    let second = db
        .resolve_note_conversation(&choices[1].reference)
        .unwrap()
        .unwrap();
    assert_ne!(first, second);
    let contacts = db.note_link_choices("contact", "jane@example.com").unwrap();
    assert_eq!(contacts.len(), 1);
    assert!(contacts[0].reference.contact.is_none());
    assert!(db
        .resolve_note_contact(&contacts[0].reference)
        .unwrap()
        .is_some());
}

#[test]
fn note_contact_choices_rank_recent_correspondence_before_alphabetical_names() {
    let db = database();
    db.adopt_account("you@example.com").unwrap();
    saved_contact(&db, "Mention Z recent", &["recent@example.com"]);
    saved_contact(&db, "Mention A older", &["older@example.com"]);
    for (id, address, date) in [
        ("recent", "recent@example.com", "2026-11-10T12:00:00Z"),
        ("older", "older@example.com", "2026-11-01T12:00:00Z"),
    ] {
        let mut message = crate::db::test_support::message(id, id, date, "hello");
        message.from = "you@example.com".into();
        message.to = vec![address.into()];
        db.upsert_thread("you@example.com", &[message]).unwrap();
    }
    let choices = db.note_link_choices("contact", "Mention").unwrap();
    assert_eq!(
        choices
            .iter()
            .map(|choice| choice.label.as_str())
            .collect::<Vec<_>>(),
        vec!["Mention Z recent", "Mention A older"]
    );
}

fn contact_reference(address: &str, contact: Option<&str>) -> crate::note_entities::NoteReference {
    crate::note_entities::NoteReference {
        version: 1,
        kind: "contact".into(),
        id: address.into(),
        account: None,
        calendar: None,
        note: None,
        contact: contact.map(Into::into),
        series: None,
    }
}

#[test]
fn contact_references_resolve_through_merges_and_share_backlinks() {
    let db = database();
    let pete = saved_contact(&db, "Pete B", &["pete@example.com"]);
    let work = saved_contact(&db, "Pete (work)", &["pete@work.example"]);
    let with_id = contact_reference("pete@example.com", Some(&pete.id));
    let without_id = contact_reference("pete@example.com", None);
    let first = db
        .create_note(
            "Standup",
            &format!("- met with [Pete B]({})", with_id.href().unwrap()),
        )
        .unwrap();
    let second = db
        .create_note(
            "Planning",
            &format!(
                "[Pete]({}) and [again]({})",
                without_id.href().unwrap(),
                with_id.href().unwrap()
            ),
        )
        .unwrap();
    let third = db
        .create_note(
            "Vendor call",
            &format!(
                "[Pete]({})",
                contact_reference("pete@work.example", Some(&work.id))
                    .href()
                    .unwrap()
            ),
        )
        .unwrap();

    assert_eq!(
        db.resolve_note_contact(&with_id).unwrap(),
        Some(pete.id.clone())
    );
    assert_eq!(
        db.resolve_note_contact(&without_id).unwrap(),
        Some(pete.id.clone())
    );

    // One target for an address, whichever form the link took; each row keeps
    // the note's own first link so opening it finds that text.
    let rows = db.note_backlinks(&without_id).unwrap();
    assert_eq!(
        rows.iter()
            .map(|row| row.note_id.as_str())
            .collect::<HashSet<_>>(),
        HashSet::from([first.id.as_str(), second.id.as_str()])
    );
    let planning = rows.iter().find(|row| row.note_id == second.id).unwrap();
    assert_eq!(planning.reference.as_ref(), Some(&without_id));
    assert_eq!(db.note_backlinks(&with_id).unwrap().len(), 2);

    // Merging Pete into the work contact deletes Pete's record; the link
    // follows the address to the contact that kept it.
    db.merge_contacts(&work.id, std::slice::from_ref(&pete.id))
        .unwrap();
    assert_eq!(
        db.resolve_note_contact(&with_id).unwrap(),
        Some(work.id.clone())
    );
    let merged = db.get_contact_profile(&work.id).unwrap().unwrap();
    let all: HashSet<String> = merged
        .addresses
        .iter()
        .flat_map(|address| {
            db.note_backlinks(&contact_reference(address, None))
                .unwrap()
        })
        .map(|row| row.note_id)
        .collect();
    assert_eq!(
        all,
        HashSet::from([first.id.clone(), second.id.clone(), third.id.clone()])
    );

    // Trash hides the backlink; an address nobody owns resolves to nothing.
    db.trash_note(&first.id).unwrap();
    assert_eq!(db.note_backlinks(&without_id).unwrap().len(), 1);
    assert_eq!(
        db.resolve_note_contact(&contact_reference("nobody@example.com", None))
            .unwrap(),
        None
    );
    assert!(db.resolve_note_contact(&reference_of_kind("task")).is_err());
}

fn reference_of_kind(kind: &str) -> crate::note_entities::NoteReference {
    crate::note_entities::NoteReference {
        version: 1,
        kind: kind.into(),
        id: "x".into(),
        account: None,
        calendar: None,
        note: None,
        contact: None,
        series: None,
    }
}

#[test]
fn upgrading_indexes_contact_references_received_before_they_were_understood() {
    let db = database();
    let reference = contact_reference("pete@example.com", Some("c1"));
    let note = db
        .create_note(
            "Standup",
            &format!("- met with [Pete B]({})", reference.href().unwrap()),
        )
        .unwrap();
    {
        // The note arrived on a version that indexed links by text and
        // didn't know contact references.
        let mut connection = db.test_connection().unwrap();
        connection
            .execute_batch(
                "DROP INDEX note_entity_link_targets;
                 ALTER TABLE note_entity_links DROP COLUMN target;
                 CREATE INDEX note_entity_link_targets ON note_entity_links(href);
                 DELETE FROM note_entity_links;
                 PRAGMA user_version=104;",
            )
            .unwrap();
        crate::schema::migrate(&mut connection).unwrap();
    }
    let rows = db
        .note_backlinks(&contact_reference("pete@example.com", None))
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].note_id, note.id);
    assert_eq!(
        db.get_note(&note.id).unwrap().unwrap().updated_at,
        note.updated_at
    );
}

#[test]
fn v106_adds_the_series_column_and_reindexes_notes_without_editing_them() {
    let db = database();
    let occurrence = crate::note_entities::NoteReference {
        version: 1,
        kind: "event".into(),
        id: "standup_1112".into(),
        account: Some("you@example.com".into()),
        calendar: Some("work".into()),
        note: None,
        contact: None,
        series: Some("standup".into()),
    };
    let whole_series = crate::note_entities::NoteReference {
        id: "standup".into(),
        series: None,
        ..occurrence.clone()
    };
    let note = db
        .create_note(
            "Standup notes",
            &format!("- [Monday]({}) went well", occurrence.href().unwrap()),
        )
        .unwrap();
    assert_eq!(db.note_backlinks(&whole_series).unwrap().len(), 1);
    {
        // The v105 shape: no series column, and links indexed without one.
        let connection = db.test_connection().unwrap();
        connection
            .execute_batch(
                "DROP INDEX note_entity_link_series;
                 ALTER TABLE note_entity_links DROP COLUMN series;
                 DELETE FROM note_entity_links;
                 PRAGMA user_version=105;",
            )
            .unwrap();
    }
    {
        let mut connection = db.test_connection().unwrap();
        crate::schema::migrate(&mut connection).unwrap();
        let has_series: bool = connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('note_entity_links') WHERE name='series')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let has_index: bool = connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='index' AND name='note_entity_link_series')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(has_series && has_index);
    }
    // The rebuilt index knows the series, so the note counts toward it.
    let rows = db.note_backlinks(&whole_series).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].note_id, note.id);
    let loaded = db.get_note(&note.id).unwrap().unwrap();
    assert_eq!(loaded.updated_at, note.updated_at);
    assert_eq!(loaded.body, note.body);
}

#[test]
fn upgrading_rewrites_backlink_lines_as_text_without_changing_notes() {
    let db = database();
    let target = db.create_note("OA Monthly", "").unwrap();
    let line = "- [3:00 pm](threestrands:event/%7B%22id%22%3A%22e%22%7D) for [[OA Monthly]]";
    let daily = db.save_daily_note(DAY, line).unwrap().unwrap();
    {
        // A version before v107 kept each link's line as Markdown.
        let mut connection = db.test_connection().unwrap();
        connection
            .execute(
                "UPDATE note_links SET context=?1 WHERE note_id=?2",
                rusqlite::params![line, daily.id],
            )
            .unwrap();
        connection
            .execute_batch("PRAGMA user_version=106;")
            .unwrap();
        crate::schema::migrate(&mut connection).unwrap();
    }
    let links = db.note_links(&target.id).unwrap();
    assert_eq!(links.backlinks[0].context, "3:00 pm for OA Monthly");
    assert_eq!(
        db.get_note(&daily.id).unwrap().unwrap().updated_at,
        daily.updated_at
    );
}

#[test]
fn a_contact_reference_to_someone_only_mailed_opens_their_derived_contact() {
    let db = database();
    db.adopt_account("you@example.com").unwrap();
    let mut sent =
        crate::db::test_support::message("sent", "thread", "2026-09-01T12:00:00Z", "hello");
    sent.from = "you@example.com".into();
    sent.to = vec!["Jane <jane@example.com>".into()];
    db.upsert_thread("you@example.com", &[sent]).unwrap();
    let reference = contact_reference("jane@example.com", None);
    assert_eq!(
        db.resolve_note_contact(&reference).unwrap().as_deref(),
        Some("derived:jane@example.com")
    );
    // Saving Jane later makes the same link open the saved contact.
    let jane = saved_contact(&db, "Jane", &["jane@example.com"]);
    assert_eq!(db.resolve_note_contact(&reference).unwrap(), Some(jane.id));
}

fn meeting(event: &str, link_note: bool) -> crate::note_meetings::MeetingEntry {
    crate::note_meetings::MeetingEntry {
        event: crate::note_entities::NoteReference {
            version: 1,
            kind: "event".into(),
            id: event.into(),
            account: Some("you@example.com".into()),
            calendar: Some("work".into()),
            note: None,
            contact: None,
            series: None,
        },
        time: "9:30am".into(),
        attendees: vec![crate::note_meetings::MeetingAttendee {
            label: "Pete B".into(),
            reference: contact_reference("pete@example.com", None),
        }],
        name: "CS Leadership [Sync]".into(),
        link_note,
        date_format: crate::note_meetings::MeetingNoteDateFormat::Long,
    }
}

fn notes_titled(db: &Database, title: &str) -> Vec<Note> {
    db.list_recent_notes(500)
        .unwrap()
        .into_iter()
        .chain(db.list_trashed_notes(500).unwrap())
        .filter(|note| note.title == title)
        .map(|note| db.get_note(&note.id).unwrap().unwrap())
        .collect()
}

#[test]
fn note_search_snippets_highlight_visible_text_instead_of_markdown() {
    let db = database();
    let mut entry = meeting("juniper", true);
    entry.name = "Design review at Juniper".into();
    let meeting = db.add_meeting_to_daily_note(DAY, &entry).unwrap();
    let checklist = db
        .create_note(
            "Workshop",
            "---\n\n- **Venue:** Book [Juniper](https://example.com/%7B%7D).",
        )
        .unwrap();

    let hits = db.search_notes("juniper", 10).unwrap();
    let daily = hits.iter().find(|hit| hit.id == meeting.note.id).unwrap();
    assert!(daily.match_snippet.starts_with('…'));
    assert!(daily
        .match_snippet
        .contains("for Design review at \u{1}Juniper\u{2}"));
    let (leading, _) = daily.match_snippet.split_once('\u{1}').unwrap();
    assert!(leading.chars().count() <= 1 + SNIPPET_LEADING_CHARS);
    let workshop = hits.iter().find(|hit| hit.id == checklist.id).unwrap();
    assert_eq!(workshop.match_snippet, "Venue: Book \u{1}Juniper\u{2}.");
}

#[test]
fn upgrading_notes_replaces_raw_markdown_in_the_search_index() {
    let db = database();
    let note = db
        .create_note(
            "Workshop",
            "- **Venue:** Book [Juniper](https://example.com/private-path).",
        )
        .unwrap();
    db.trash_note(&note.id).unwrap();
    let trashed = db.get_note(&note.id).unwrap().unwrap();
    {
        let mut connection = db.test_connection().unwrap();
        connection
            .execute(
                "UPDATE note_search SET body=?1 WHERE note_id=?2",
                rusqlite::params![note.body, note.id],
            )
            .unwrap();
        connection.pragma_update(None, "user_version", 143).unwrap();
        crate::schema::migrate(&mut connection).unwrap();
    }

    let scope = crate::models::NoteSearchScope::Trash;
    let hits = db.search_notes_in_scope("junip", 10, scope).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, note.id);
    assert_eq!(hits[0].match_snippet, "Venue: Book \u{1}Juniper\u{2}.");
    assert!(db
        .search_notes_in_scope("private-path", 10, scope)
        .unwrap()
        .is_empty());
    assert_eq!(db.get_note(&note.id).unwrap().unwrap(), trashed);
}

#[test]
fn note_search_ranks_title_above_prose_above_link_only_references() {
    let db = database();
    let overview = db
        .create_note(
            "My EO Software Consultancy Forum - Overview",
            &"Detailed background notes covering product roadmap and hiring. ".repeat(40),
        )
        .unwrap();
    let prose = db
        .create_note(
            "Joel/Jill - May 13, 2026",
            "Spoke with her team and consultant about onboarding.",
        )
        .unwrap();
    let link_list = db
        .create_note(
            "EO",
            "- [[My EO Software Consultancy Forum - Overview]]\n- [[My EO Software Consultancy Forum - December, 2026]]",
        )
        .unwrap();
    let mut entry = meeting("eo-forum", true);
    entry.name = "My EO Software Consultancy Forum".into();
    let captured = db.add_meeting_to_daily_note(DAY, &entry).unwrap();
    let meeting_note = captured.meeting_note.unwrap();

    let hits = db.search_notes("consultan", 10).unwrap();
    let ids: Vec<&str> = hits.iter().map(|hit| hit.id.as_str()).collect();
    assert_eq!(ids.len(), 5);
    assert!(ids[..2].contains(&overview.id.as_str()));
    assert!(ids[..2].contains(&meeting_note.id.as_str()));
    assert_eq!(ids[2], prose.id.as_str());
    assert!(ids[3..].contains(&link_list.id.as_str()));
    assert!(ids[3..].contains(&captured.note.id.as_str()));

    let daily_hit = hits.iter().find(|hit| hit.id == captured.note.id).unwrap();
    assert!(daily_hit
        .match_snippet
        .contains("for My EO Software \u{1}Consultancy\u{2}"));
    let eo_hit = hits.iter().find(|hit| hit.id == link_list.id).unwrap();
    assert!(eo_hit.match_snippet.contains("\u{1}Consultancy\u{2}"));
}

#[test]
fn note_search_keeps_daily_note_with_prose_above_link_only_matches() {
    let db = database();
    let target = db
        .create_note("Quarterly Forum", "Agenda items for next quarter.")
        .unwrap();
    let prose_note = db
        .create_note("Hiring Notes", "Planning a forum with the leadership team.")
        .unwrap();
    let link_list = db
        .create_note("People Index", "- [[Consultant Notes]]")
        .unwrap();
    let daily = db
        .save_daily_note(
            DAY,
            "- 10:00 am met for [[Quarterly Forum]]\n- Discussed hiring a consultant",
        )
        .unwrap()
        .unwrap();

    let consultant_ids: Vec<String> = db
        .search_notes("consultant", 10)
        .unwrap()
        .into_iter()
        .map(|hit| hit.id)
        .collect();
    assert_eq!(consultant_ids, vec![daily.id.clone(), link_list.id]);

    let forum_ids: Vec<String> = db
        .search_notes("forum", 10)
        .unwrap()
        .into_iter()
        .map(|hit| hit.id)
        .collect();
    assert_eq!(forum_ids, vec![target.id, prose_note.id, daily.id]);
}

#[test]
fn note_search_ranks_split_title_and_prose_above_link_only_query_match() {
    let db = database();
    let split = db
        .create_note("Consultancy Notes", "Drafted the Q1 roadmap yesterday.")
        .unwrap();
    let link_only = db
        .create_note("Daily Log", "Reviewed roadmap for [[Consultancy]]")
        .unwrap();

    let ids: Vec<String> = db
        .search_notes("consultan roadmap", 10)
        .unwrap()
        .into_iter()
        .map(|hit| hit.id)
        .collect();
    assert_eq!(ids, vec![split.id, link_only.id]);
}

#[test]
fn note_search_selects_title_or_body_snippet_without_exposing_prose_column() {
    let db = database();
    let title_only = db
        .create_note(
            "Consultancy Overview",
            "No matching terms inside this body.",
        )
        .unwrap();
    let title_and_body = db
        .create_note(
            "Consultancy Playbook",
            "How our consultancy engages with clients.",
        )
        .unwrap();

    let hits = db.search_notes("consultan", 10).unwrap();
    let title_hit = hits.iter().find(|hit| hit.id == title_only.id).unwrap();
    assert_eq!(title_hit.match_snippet, "\u{1}Consultancy\u{2} Overview");
    let body_hit = hits.iter().find(|hit| hit.id == title_and_body.id).unwrap();
    assert_eq!(
        body_hit.match_snippet,
        "How our \u{1}consultancy\u{2} engages with clients."
    );
}

#[test]
fn note_search_prefers_more_matches_over_shorter_notes() {
    let db = database();
    let filler = "Detailed background context on operations and planning. ".repeat(60);
    let same_time = "2026-12-01T12:00:00Z";

    // Tier 0 (title match): long note with title + 4 body matches beats empty title stub.
    let rich_title = db
        .create_note(
            "Consultancy Playbook",
            &format!(
                "{filler} Our consultancy met the consultant team; each consultancy review helps the consultant."
            ),
        )
        .unwrap();
    let stub_title = db.create_note("Consultancy Stub", "").unwrap();

    // Tier 1 (prose match): long note with 4 body matches beats tiny 1-match note.
    let rich_prose = db
        .create_note(
            "Quarterly Review",
            &format!(
                "{filler} First consultant call, second consultant review, third consultant note, fourth consultant update."
            ),
        )
        .unwrap();
    let tiny_prose = db.create_note("Quick Jotting", "ask a consultant").unwrap();

    {
        let connection = db.test_connection().unwrap();
        for id in [
            &rich_title.id,
            &stub_title.id,
            &rich_prose.id,
            &tiny_prose.id,
        ] {
            connection
                .execute(
                    "UPDATE notes SET updated_at=?2 WHERE id=?1",
                    rusqlite::params![id, same_time],
                )
                .unwrap();
        }
    }

    let ids: Vec<String> = db
        .search_notes("consultan", 10)
        .unwrap()
        .into_iter()
        .map(|hit| hit.id)
        .collect();
    assert_eq!(
        ids,
        vec![rich_title.id, stub_title.id, rich_prose.id, tiny_prose.id]
    );
}

#[test]
fn note_search_weights_recency_from_edits_and_visits() {
    let db = database();
    let now = Utc::now();
    let ts = |days_ago: i64| (now - chrono::Duration::days(days_ago)).to_rfc3339();

    let recent_edit = db.create_note("Consultancy Alpha", "notes").unwrap();
    let older_edit = db.create_note("Consultancy Beta", "notes").unwrap();
    {
        let connection = db.test_connection().unwrap();
        connection
            .execute(
                "UPDATE notes SET updated_at=?2 WHERE id=?1",
                rusqlite::params![older_edit.id, ts(365)],
            )
            .unwrap();
    }
    let ids: Vec<String> = db
        .search_notes("consultan", 10)
        .unwrap()
        .into_iter()
        .map(|hit| hit.id)
        .collect();
    assert_eq!(ids, vec![recent_edit.id.clone(), older_edit.id.clone()]);

    // Visiting the older note refreshes its recency ahead of a 120-day-old edit.
    {
        let connection = db.test_connection().unwrap();
        connection
            .execute(
                "UPDATE notes SET updated_at=?2 WHERE id=?1",
                rusqlite::params![recent_edit.id, ts(120)],
            )
            .unwrap();
    }
    db.record_note_visit(&older_edit.id).unwrap();
    let visited_ids: Vec<String> = db
        .search_notes("consultan", 10)
        .unwrap()
        .into_iter()
        .map(|hit| hit.id)
        .collect();
    assert_eq!(visited_ids, vec![older_edit.id, recent_edit.id]);

    // Prose tier: a 30-day-old 5-match note beats a today 1-match stub,
    // while a today 1-match stub beats a 2-year-old 1-match note.
    let db2 = database();
    let recent_rich = db2
        .create_note(
            "Deep Dive",
            "consultant one consultant two consultant three consultant four consultant five",
        )
        .unwrap();
    let today_single = db2.create_note("Fresh Note", "consultant").unwrap();
    let stale_single = db2.create_note("Old Note", "consultant").unwrap();
    {
        let connection = db2.test_connection().unwrap();
        connection
            .execute(
                "UPDATE notes SET updated_at=?2 WHERE id=?1",
                rusqlite::params![recent_rich.id, ts(30)],
            )
            .unwrap();
        connection
            .execute(
                "UPDATE notes SET updated_at=?2 WHERE id=?1",
                rusqlite::params![today_single.id, ts(0)],
            )
            .unwrap();
        connection
            .execute(
                "UPDATE notes SET updated_at=?2 WHERE id=?1",
                rusqlite::params![stale_single.id, ts(730)],
            )
            .unwrap();
    }
    let prose_ids: Vec<String> = db2
        .search_notes("consultant", 10)
        .unwrap()
        .into_iter()
        .map(|hit| hit.id)
        .collect();
    assert_eq!(
        prose_ids,
        vec![recent_rich.id, today_single.id, stale_single.id]
    );
}

#[test]
fn note_search_weights_partial_title_match_above_short_body_only_match() {
    let db = database();
    let filler = "Background notes for the team meeting. ".repeat(60);
    let same_time = "2026-12-01T12:00:00Z";

    let partial_title = db
        .create_note("Consultancy Notes", &format!("{filler} Q1 roadmap."))
        .unwrap();
    let short_body = db
        .create_note("Scratchpad", "consultancy roadmap note")
        .unwrap();
    {
        let connection = db.test_connection().unwrap();
        for id in [&partial_title.id, &short_body.id] {
            connection
                .execute(
                    "UPDATE notes SET updated_at=?2 WHERE id=?1",
                    rusqlite::params![id, same_time],
                )
                .unwrap();
        }
    }

    let ids: Vec<String> = db
        .search_notes("consultan roadmap", 10)
        .unwrap()
        .into_iter()
        .map(|hit| hit.id)
        .collect();
    assert_eq!(ids, vec![partial_title.id, short_body.id]);
}

#[test]
fn count_highlighted_tokens_counts_adjacent_and_separated_matches_equally() {
    assert_eq!(
        count_highlighted_tokens("\u{1}Software Consultancy\u{2}"),
        2
    );
    assert_eq!(
        count_highlighted_tokens("\u{1}Software\u{2} ... \u{1}Consultancy\u{2}"),
        2
    );
    assert_eq!(count_highlighted_tokens(""), 0);
    assert_eq!(count_highlighted_tokens("\u{1}\u{2}"), 0);
    assert_eq!(count_highlighted_tokens("\u{1}---\u{2}"), 0);
    assert_eq!(count_highlighted_tokens("\u{1}unclosed"), 1);

    let now = Utc::now();
    let valid = note_search_score(1, 0, 0, &now.to_rfc3339(), now);
    let invalid = note_search_score(1, 0, 0, "not-a-timestamp", now);
    let empty = note_search_score(1, 0, 0, "", now);
    assert!(valid > invalid);
    assert!(valid > empty);
}

#[test]
fn a_meeting_line_goes_into_its_days_meetings_section_once_per_occurrence() {
    let db = database();
    let first = db
        .add_meeting_to_daily_note(DAY, &meeting("evt-1", false))
        .unwrap();
    assert!(first.added);
    assert_eq!(first.previous_body, "");
    assert!(first.meeting_note.is_none());
    assert!(first
        .note
        .body
        .starts_with("## Meetings\n\n- [9:30am](threestrands:event/"));
    assert!(first.note.body.ends_with(" for CS Leadership \\[Sync\\]\n"));
    let event = meeting("evt-1", false).event;
    assert_eq!(db.note_backlinks(&event).unwrap()[0].note_id, first.note.id);
    assert_eq!(
        db.note_backlinks(&contact_reference("pete@example.com", None))
            .unwrap()
            .len(),
        1
    );

    // The same occurrence again adds nothing, even after the user typed
    // around it; another occurrence lands under the same heading.
    let edited = db
        .save_daily_note_edit(
            DAY,
            &format!("Morning\n\n{}\n## Later\n", first.note.body),
            Some(&first.note.updated_at),
        )
        .unwrap()
        .note
        .unwrap();
    let again = db
        .add_meeting_to_daily_note(DAY, &meeting("evt-1", true))
        .unwrap();
    assert!(!again.added);
    assert_eq!(again.note.updated_at, edited.updated_at);
    assert!(notes_titled(&db, "CS Leadership -Sync- - November 9th, 2026").is_empty());
    let second = db
        .add_meeting_to_daily_note(DAY, &meeting("evt-2", false))
        .unwrap();
    let lines: Vec<&str> = second.note.body.lines().collect();
    assert_eq!(lines[0], "Morning");
    assert_eq!(lines[2], "## Meetings");
    assert!(lines[4].contains("evt%2D1"));
    assert!(lines[5].contains("evt%2D2"));
    assert_eq!(&lines[6..], ["", "## Later"]);
    assert_eq!(second.previous_body, edited.body);

    // A link the user wrote to an occurrence counts as already there.
    let typed = format!(
        "{}\nSee [standup]({})\n",
        second.note.body,
        meeting("evt-3", false).event.href().unwrap()
    );
    db.save_daily_note_edit(DAY, &typed, Some(&second.note.updated_at))
        .unwrap();
    assert!(
        !db.add_meeting_to_daily_note(DAY, &meeting("evt-3", false))
            .unwrap()
            .added
    );
}

#[test]
fn meetings_are_saved_in_time_order_with_nested_notes_and_backlinks_intact() {
    let db = database();
    let mut late = meeting("mark", false);
    late.time = "11:00 am".into();
    let mut early = meeting("frank", false);
    early.time = "9:30 am".into();
    let first = db.add_meeting_to_daily_note(DAY, &late).unwrap();
    let body = format!(
        "{}  - Grok bot demo/setup\n\n## Tasks\n- ( ) Follow up\n",
        first.note.body
    );
    let edited = db
        .save_daily_note_edit(DAY, &body, Some(&first.note.updated_at))
        .unwrap()
        .note
        .unwrap();
    let second = db.add_meeting_to_daily_note(DAY, &early).unwrap();
    assert_eq!(second.previous_body, edited.body);
    let expected = edited.body.replacen(
        "## Meetings\n\n",
        &format!(
            "## Meetings\n\n{}\n",
            crate::note_meetings::meeting_line(&early, None).unwrap()
        ),
        1,
    );
    assert_eq!(db.get_daily_note(DAY).unwrap().unwrap().body, expected);
    for entry in [&early, &late] {
        let backlinks = db.note_backlinks(&entry.event).unwrap();
        assert_eq!(backlinks.len(), 1);
        assert_eq!(backlinks[0].note_id, second.note.id);
    }
    let duplicate = db.add_meeting_to_daily_note(DAY, &late).unwrap();
    assert!(!duplicate.added);
    assert_eq!(duplicate.note.body, second.note.body);
}

#[test]
fn a_linked_meeting_note_is_per_occurrence_and_shared_within_the_day() {
    let db = database();
    let first = db
        .add_meeting_to_daily_note(DAY, &meeting("evt-1", true))
        .unwrap();
    assert!(first.created_meeting_note);
    let created = first.meeting_note.unwrap();
    assert!(db
        .note_backlinks(&meeting("evt-1", true).event)
        .unwrap()
        .iter()
        .any(|row| row.note_id == created.id));
    assert_eq!(created.title, "CS Leadership -Sync- - November 9th, 2026");
    assert_eq!(created.body, "");
    assert!(first
        .note
        .body
        .contains(" for [[CS Leadership -Sync- - November 9th, 2026]]\n"));
    assert_eq!(db.note_links(&created.id).unwrap().backlinks.len(), 1);

    // Another meeting with the same name on the same day shares the note.
    let same_day = db
        .add_meeting_to_daily_note(DAY, &meeting("evt-2", true))
        .unwrap();
    assert!(!same_day.created_meeting_note);
    assert_eq!(same_day.meeting_note.unwrap().id, created.id);
    assert_eq!(
        notes_titled(&db, "CS Leadership -Sync- - November 9th, 2026").len(),
        1
    );
    assert_eq!(db.note_links(&created.id).unwrap().backlinks.len(), 2);

    // The next occurrence gets its own dated note.
    let next_day = db
        .add_meeting_to_daily_note("2026-11-16", &meeting("evt-1b", true))
        .unwrap();
    assert!(next_day.created_meeting_note);
    let next_created = next_day.meeting_note.unwrap();
    assert_ne!(next_created.id, created.id);
    assert_eq!(
        next_created.title,
        "CS Leadership -Sync- - November 16th, 2026"
    );
    assert_eq!(
        notes_titled(&db, "CS Leadership -Sync- - November 16th, 2026").len(),
        1
    );
    assert_eq!(db.note_links(&created.id).unwrap().backlinks.len(), 2);

    // A same-titled note in Trash doesn't hold the title.
    db.trash_note(&created.id).unwrap();
    let after_trash = db
        .add_meeting_to_daily_note(DAY, &meeting("evt-1c", true))
        .unwrap();
    assert!(after_trash.created_meeting_note);
    assert_ne!(after_trash.meeting_note.unwrap().id, created.id);
}

#[test]
fn a_linked_meeting_note_uses_the_entrys_date_format_and_rejects_bad_dates() {
    let db = database();
    let mut entry = meeting("evt-1", true);
    entry.date_format = crate::note_meetings::MeetingNoteDateFormat::Iso;
    let capture = db.add_meeting_to_daily_note(DAY, &entry).unwrap();
    assert_eq!(
        capture.meeting_note.unwrap().title,
        "CS Leadership -Sync- - 2026-11-09"
    );
    assert!(db
        .add_meeting_to_daily_note("2026-02-29", &meeting("evt-2", true))
        .is_err());
    assert!(db
        .add_meeting_to_daily_note("not-a-date", &meeting("evt-2", true))
        .is_err());
}

#[test]
fn existing_daily_meeting_links_resolve_the_meeting_note_without_rewriting_notes() {
    let db = database();
    let event = standup("occurrence", Some("series"));
    let meeting = db
        .create_note(
            "My EO Software Consultancy Forum - November 18th, 2026",
            "Meeting notes",
        )
        .unwrap();
    let body = format!(
        "## Meetings\n\n- [10:00 am]({}) met with chris@alpha.example, hector@beta.example, Alder, Mark, Nora Löwen, Marco Muñiz, harley@gamma.example, Hana Beck, MEng for [[{}|Forum]]\n",
        event.href().unwrap(),
        meeting.title
    );
    let day = db.save_daily_note(DAY, &body).unwrap().unwrap();
    let ids = |reference: &crate::note_entities::NoteReference| {
        db.note_backlinks(reference)
            .unwrap()
            .into_iter()
            .map(|row| row.note_id)
            .collect::<HashSet<_>>()
    };
    assert_eq!(
        ids(&event),
        HashSet::from([day.id.clone(), meeting.id.clone()])
    );
    assert_eq!(ids(&standup("series", None)), ids(&event));
    assert!(ids(&standup("another-occurrence", Some("series"))).is_empty());
    for other in [
        crate::note_entities::NoteReference {
            account: Some("other".into()),
            ..event.clone()
        },
        crate::note_entities::NoteReference {
            calendar: Some("other".into()),
            ..event.clone()
        },
    ] {
        assert!(ids(&other).is_empty());
    }
    assert_eq!(
        db.get_note(&day.id).unwrap().unwrap().updated_at,
        day.updated_at
    );
    assert_eq!(
        db.get_note(&meeting.id).unwrap().unwrap().updated_at,
        meeting.updated_at
    );
    db.update_note(&meeting.id, "Renamed forum", &meeting.body)
        .unwrap();
    assert!(ids(&event).contains(&meeting.id));
    db.trash_note(&meeting.id).unwrap();
    assert_eq!(ids(&event), HashSet::from([day.id.clone()]));
    db.restore_note(&meeting.id).unwrap();
    db.trash_note(&day.id).unwrap();
    assert!(ids(&event).is_empty());
}

#[test]
fn unrelated_or_ambiguous_wiki_links_are_not_meeting_note_destinations() {
    for body in [
        "- [Meeting](EVENT) for plain title\n- [[Target]]",
        "- [Meeting](EVENT) for plain title\n  - Read [[Target]]",
        "- [Meeting](EVENT) for `[[Target]]`",
        "- [Meeting](EVENT) for \\[[Target]]",
        "- [Meeting](EVENT) for [[Target]] and [[Other]]",
        "> [Meeting](EVENT) for [[Target]]",
        "```\n- [Meeting](EVENT) for [[Target]]\n```",
    ] {
        let db = database();
        let event = standup("occurrence", None);
        let target = db.create_note("Target", "").unwrap();
        db.create_note("Other", "").unwrap();
        db.save_daily_note(DAY, &body.replace("EVENT", &event.href().unwrap()))
            .unwrap();
        assert!(
            !db.note_backlinks(&event)
                .unwrap()
                .iter()
                .any(|row| row.note_id == target.id),
            "{body}"
        );
    }
}

#[test]
fn a_refused_meeting_writes_neither_note() {
    let db = database();
    let note = db
        .save_daily_note_edit(DAY, "Notes\n```\ncode\n", None)
        .unwrap()
        .note
        .unwrap();
    // An unclosed code block, followed by a failed write during restoration.
    db.trash_note(&note.id).unwrap();
    let fence = db
        .add_meeting_to_daily_note(DAY, &meeting("evt-1", true))
        .unwrap_err()
        .to_string();
    assert!(fence.contains("code block"), "{fence}");
    assert!(db.get_note(&note.id).unwrap().unwrap().trashed);
    db.restore_note(&note.id).unwrap();
    let long = format!("{}\n", "x".repeat(MAX_NOTE_BODY_BYTES - 200));
    let near = db
        .save_daily_note_edit(DAY, &long, Some(&note.updated_at))
        .unwrap()
        .note
        .unwrap();
    let mut wide = meeting("evt-1", true);
    wide.attendees = (0..40)
        .map(|i| crate::note_meetings::MeetingAttendee {
            label: format!("Person {i}"),
            reference: contact_reference(&format!("p{i}@example.com"), None),
        })
        .collect();
    let trashed = db.trash_note(&near.id).unwrap();
    assert!(db.add_meeting_to_daily_note(DAY, &wide).is_err());
    assert_eq!(db.get_note(&near.id).unwrap(), Some(trashed));
    assert!(notes_titled(&db, "CS Leadership -Sync- - November 9th, 2026").is_empty());
    assert_eq!(db.get_note(&near.id).unwrap().unwrap().body, near.body);
    assert!(db
        .note_backlinks(&meeting("evt-1", false).event)
        .unwrap()
        .is_empty());
}

#[test]
fn meeting_capture_restores_a_trashed_day_and_keeps_its_prior_body_for_undo() {
    let db = database();
    let before = db.save_daily_note(DAY, "Earlier notes").unwrap().unwrap();
    db.trash_note(&before.id).unwrap();
    let mut entry = meeting("retro", true);
    entry.name = "Quarterly design review".into();

    let capture = db.add_meeting_to_daily_note(DAY, &entry).unwrap();
    assert!(capture.added && capture.restored_daily_note);
    assert_eq!(capture.note.id, before.id);
    assert!(!capture.note.trashed);
    assert_eq!(capture.previous_body, before.body);
    assert!(capture.note.body.starts_with("Earlier notes"));
    assert!(capture
        .note
        .body
        .contains("for [[Quarterly design review - November 9th, 2026]]"));
    let linked = capture.meeting_note.unwrap();
    assert!(db
        .note_backlinks(&entry.event)
        .unwrap()
        .iter()
        .any(|note| note.note_id == linked.id));

    db.trash_note(&before.id).unwrap();
    let restored = db.add_meeting_to_daily_note(DAY, &entry).unwrap();
    assert!(!restored.added && restored.restored_daily_note);
    assert_eq!(restored.note.body, capture.note.body);
    assert_eq!(notes_titled(&db, &linked.title).len(), 1);

    let undone = db
        .undo_add_to_note(&crate::db::note_additions::UndoAddToNote {
            note_id: before.id,
            expected: restored.note.updated_at,
            previous_body: capture.previous_body,
            move_to_trash: true,
            attachments: vec![],
        })
        .unwrap();
    assert!(undone.trashed);
    assert_eq!(undone.body, before.body);
}

#[test]
fn a_meeting_is_refused_while_its_days_note_is_in_conflict() {
    let a = synced();
    let b = synced();
    a.save_daily_note(DAY, "From A").unwrap();
    b.save_daily_note(DAY, "From B").unwrap();
    sync_both(&a, &b);
    let current = a.get_daily_note(DAY).unwrap().unwrap();
    let error = a
        .add_meeting_to_daily_note(DAY, &meeting("evt-1", true))
        .unwrap_err()
        .to_string();
    assert!(error.contains("conflict"), "{error}");
    assert_eq!(a.get_daily_note(DAY).unwrap().unwrap().body, current.body);
    assert!(notes_titled(&a, "CS Leadership -Sync- - November 9th, 2026").is_empty());
}

fn standup(id: &str, series: Option<&str>) -> crate::note_entities::NoteReference {
    crate::note_entities::NoteReference {
        version: 1,
        kind: "event".into(),
        id: id.into(),
        account: Some("you@example.com".into()),
        calendar: Some("work".into()),
        note: None,
        contact: None,
        series: series.map(Into::into),
    }
}

fn schedule_event(id: &str, series: Option<&str>) -> crate::models::ScheduleEvent {
    serde_json::from_value(serde_json::json!({
        "id": id, "seriesId": series, "accountId": "you@example.com", "calendarId": "work",
        "title": "Standup", "start": "2026-11-12T15:00:00Z", "end": "2026-11-12T15:15:00Z", "allDay": false,
        "attendees": [], "attendeeResponses": {}, "canRespond": false, "canEdit": true,
    }))
    .unwrap()
}

#[test]
fn a_recurring_series_lists_the_notes_about_every_occurrence() {
    let db = database();
    db.adopt_calendar_account("you@example.com").unwrap();
    let link = |label: &str, reference: &crate::note_entities::NoteReference| {
        format!("[{label}]({})", reference.href().unwrap())
    };
    let tuesday = db
        .create_note(
            "Tuesday standup",
            &link("Standup", &standup("standup_1110", Some("standup"))),
        )
        .unwrap();
    let series = db
        .create_note("Standup notes", &link("Standup", &standup("standup", None)))
        .unwrap();
    // Written before this device knew the occurrence's series.
    let thursday = db
        .create_note(
            "Thursday standup",
            &link("Standup", &standup("standup_1112", None)),
        )
        .unwrap();
    let other = db
        .create_note(
            "Retro",
            &link("Retro", &standup("retro_1112", Some("retro"))),
        )
        .unwrap();
    let ids = |rows: Vec<crate::models::NoteBacklink>| {
        rows.into_iter()
            .map(|row| row.note_id)
            .collect::<HashSet<_>>()
    };

    // An occurrence lists only its own notes, whichever form its link took.
    assert_eq!(
        ids(db.note_backlinks(&standup("standup_1110", None)).unwrap()),
        HashSet::from([tuesday.id.clone()])
    );
    assert_eq!(
        ids(db
            .note_backlinks(&standup("standup_1110", Some("standup")))
            .unwrap()),
        HashSet::from([tuesday.id.clone()])
    );
    let whole = standup("standup", None);
    assert_eq!(
        ids(db.note_backlinks(&whole).unwrap()),
        HashSet::from([tuesday.id.clone(), series.id.clone()])
    );

    // Loading Thursday in Calendar tells this device its series, and the
    // older link counts from then on; so does a note written afterwards.
    db.cache_note_events(
        "you@example.com",
        &["work".into()],
        "2026-11-12T00:00:00Z",
        "2026-11-13T00:00:00Z",
        &[schedule_event("standup_1112", Some("standup"))],
    )
    .unwrap();
    assert_eq!(
        ids(db.note_backlinks(&whole).unwrap()),
        HashSet::from([tuesday.id.clone(), series.id.clone(), thursday.id.clone()])
    );
    let later = db
        .create_note(
            "Thursday follow-up",
            &link("Standup", &standup("standup_1112", None)),
        )
        .unwrap();
    assert!(ids(db.note_backlinks(&whole).unwrap()).contains(&later.id));
    assert!(!ids(db.note_backlinks(&whole).unwrap()).contains(&other.id));

    // Link to… offers the occurrence with its series, and the series alone.
    let choices = db.note_link_choices("event", "standup").unwrap();
    assert!(choices
        .iter()
        .any(|choice| choice.reference == standup("standup_1112", Some("standup"))));
    assert!(choices.iter().any(|choice| choice.reference == whole));
}

fn note_created(id: &str, title: &str, created_at: &str, daily: Option<&str>) -> Note {
    Note {
        id: id.into(),
        title: title.into(),
        authored_title: None,
        body: format!("About {title}"),
        daily_date: daily.map(String::from),
        created_at: created_at.into(),
        updated_at: created_at.into(),
        trashed: false,
        starred: false,
        exclude_from_ai: false,
        trashed_at: None,
    }
}

#[test]
fn notes_done_between_keeps_the_day_and_skips_daily_and_trashed_notes() {
    let db = database();
    for (id, title, at) in [
        (
            "import-00000000000000000000000000000001",
            "Before start",
            "2026-11-09T23:59:59Z",
        ),
        (
            "import-00000000000000000000000000000002",
            "At start",
            "2026-11-10T00:00:00Z",
        ),
        (
            "import-00000000000000000000000000000003",
            "Before end",
            "2026-11-10T23:59:59Z",
        ),
        (
            "import-00000000000000000000000000000004",
            "At end",
            "2026-11-11T00:00:00Z",
        ),
        (
            "import-00000000000000000000000000000005",
            "Trashed",
            "2026-11-10T12:00:00Z",
        ),
    ] {
        assert!(db
            .import_note(note_created(id, title, at, None), &[])
            .unwrap());
    }
    db.trash_note("import-00000000000000000000000000000005")
        .unwrap();
    db.import_note(
        note_created(
            &crate::notes::daily_note_id("2026-11-10"),
            "2026-11-10",
            "2026-11-10T08:00:00Z",
            Some("2026-11-10"),
        ),
        &[],
    )
    .unwrap();

    let titles = |start: &str, end: &str| {
        db.list_notes_done_between(start, end, 100)
            .unwrap()
            .into_iter()
            .map(|note| note.title)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        titles("2026-11-10T00:00:00Z", "2026-11-11T00:00:00Z"),
        ["Before end", "At start"]
    );
    assert_eq!(
        titles("2026-11-10T00:00:00.000Z", "2026-11-11T00:00:00.000Z"),
        ["Before end", "At start"]
    );
    let first = &db
        .list_notes_done_between("2026-11-10T00:00:00Z", "2026-11-11T00:00:00Z", 1)
        .unwrap()[0];
    assert_eq!(first.at, "2026-11-10T23:59:59Z");
    assert!(!first.edited);
    assert_eq!(first.preview, "About Before end");
}

#[test]
fn done_notes_include_only_starred_edits_in_range_once_newest_first() {
    let db = database();
    let start = "2026-11-10T00:00:00.000Z";
    let end = "2026-11-11T00:00:00.000Z";
    for (suffix, title, created, updated, starred, daily) in [
        (
            "01",
            "Before start",
            "2026-11-01T00:00:00Z",
            "2026-11-09T23:59:59Z",
            true,
            None,
        ),
        (
            "02",
            "At start",
            "2026-11-01T00:00:00Z",
            "2026-11-10T00:00:00Z",
            true,
            None,
        ),
        (
            "03",
            "Before end",
            "2026-11-01T00:00:00Z",
            "2026-11-10T23:59:59Z",
            true,
            None,
        ),
        (
            "04",
            "At end",
            "2026-11-01T00:00:00Z",
            "2026-11-11T00:00:00Z",
            true,
            None,
        ),
        (
            "05",
            "Unstarred edit",
            "2026-11-01T00:00:00Z",
            "2026-11-10T22:00:00Z",
            false,
            None,
        ),
        (
            "06",
            "Created and edited",
            "2026-11-10T01:00:00Z",
            "2026-11-10T21:00:00Z",
            true,
            None,
        ),
        (
            "07",
            "Trashed edit",
            "2026-11-01T00:00:00Z",
            "2026-11-10T22:00:00Z",
            true,
            None,
        ),
        (
            "08",
            "2026-11-09",
            "2026-11-09T00:00:00Z",
            "2026-11-10T20:00:00Z",
            true,
            Some("2026-11-09"),
        ),
        (
            "09",
            "Created then edited later",
            "2026-11-10T02:00:00Z",
            "2026-11-11T12:00:00Z",
            true,
            None,
        ),
    ] {
        let id = daily
            .map(crate::notes::daily_note_id)
            .unwrap_or_else(|| format!("import-000000000000000000000000000000{suffix}"));
        let mut note = note_created(&id, title, created, daily);
        note.updated_at = updated.into();
        note.starred = starred;
        db.import_note(note, &[]).unwrap();
        if title == "Trashed edit" {
            db.trash_note(&id).unwrap();
        }
    }
    let listed = db.list_notes_done_between(start, end, 100).unwrap();
    assert_eq!(
        listed
            .iter()
            .map(|note| note.title.as_str())
            .collect::<Vec<_>>(),
        [
            "Before end",
            "Created and edited",
            "2026-11-09",
            "Created then edited later",
            "At start"
        ]
    );
    assert_eq!(
        listed.iter().map(|note| note.edited).collect::<Vec<_>>(),
        [true, true, true, false, true]
    );
    assert_eq!(listed[1].at, "2026-11-10T21:00:00Z");
    assert_eq!(
        db.list_notes_done_between(start, end, 1).unwrap(),
        listed[..1]
    );

    // Opening or starring an old untouched note does not make an edit.
    let id = "import-00000000000000000000000000000010";
    db.import_note(
        note_created(id, "Only starred and visited", "2026-11-01T00:00:00Z", None),
        &[],
    )
    .unwrap();
    db.set_note_starred(id, true).unwrap();
    db.record_note_visit(id).unwrap();
    let today = chrono::Utc::now().date_naive();
    assert!(!db
        .list_notes_done_between(
            &format!("{today}T00:00:00Z"),
            &format!("{}T00:00:00Z", today.succ_opt().unwrap()),
            100,
        )
        .unwrap()
        .iter()
        .any(|note| note.id == id));
}

#[test]
fn starring_preserves_unsaved_edit_versions_and_survives_trash_and_restore() {
    let db = database();
    let note = db.create_note("Focus", "Original text").unwrap();
    let starred = db.set_note_starred(&note.id, true).unwrap();
    assert!(starred.starred);
    assert_eq!(starred.updated_at, note.updated_at);
    assert_eq!(starred.body, note.body);
    let save = db
        .save_note(&note.id, "Renamed", "Local edit", &note.updated_at)
        .unwrap();
    assert!(save.saved);
    assert!(save.note.unwrap().starred);
    assert_eq!(db.list_starred_notes(20).unwrap()[0].id, note.id);
    db.trash_note(&note.id).unwrap();
    assert!(db.list_starred_notes(20).unwrap().is_empty());
    assert!(db.set_note_starred(&note.id, false).is_err());
    assert!(db.restore_note(&note.id).unwrap().starred);
    db.set_note_starred(&note.id, false).unwrap();
    assert!(db.list_starred_notes(20).unwrap().is_empty());
}

#[test]
fn starred_list_and_search_filter_before_limiting_and_include_daily_notes() {
    let db = database();
    let ordinary = db.create_note("Focus", "needle").unwrap();
    let star = db.create_note("Older focus", "needle").unwrap();
    db.set_note_starred(&star.id, true).unwrap();
    db.save_daily_note(DAY, "needle").unwrap();
    db.set_note_starred(&daily_note_id(DAY), true).unwrap();
    {
        let connection = db.test_connection().unwrap();
        connection
            .execute(
                "UPDATE notes SET updated_at=?2 WHERE id=?1",
                rusqlite::params![star.id, "2026-11-18T10:00:00Z"],
            )
            .unwrap();
        connection
            .execute(
                "UPDATE notes SET updated_at=?2 WHERE id=?1",
                rusqlite::params![daily_note_id(DAY), "2026-12-20T10:00:00Z"],
            )
            .unwrap();
        connection
            .execute(
                "UPDATE notes SET updated_at=?2 WHERE id=?1",
                rusqlite::params![ordinary.id, "2026-12-21T10:00:00Z"],
            )
            .unwrap();
    }
    db.record_note_visit(&star.id).unwrap();
    let listed = db.list_starred_notes(10).unwrap();
    assert_eq!(listed.len(), 2);
    assert_eq!(
        listed
            .iter()
            .map(|note| note.id.as_str())
            .collect::<Vec<_>>(),
        vec![daily_note_id(DAY), star.id.clone()]
    );
    assert!(listed.iter().all(|note| note.starred));
    assert_eq!(db.list_recent_notes(1).unwrap()[0].id, ordinary.id);
    assert_eq!(db.list_starred_notes(1).unwrap().len(), 1);
    let matches = db
        .search_notes_in_scope("needle", 10, NoteSearchScope::Starred)
        .unwrap();
    assert_eq!(matches.len(), 2);
    assert!(matches.iter().all(|note| note.starred && !note.trashed));
    db.trash_note(&star.id).unwrap();
    assert_eq!(
        db.search_notes_in_scope("needle", 1, NoteSearchScope::Starred)
            .unwrap()[0]
            .id,
        daily_note_id(DAY)
    );
}

#[test]
fn stars_sync_independently_of_concurrent_text_edits() {
    let (a, b) = (synced(), synced());
    let note = a.create_note("Focus", "Original").unwrap();
    sync_both(&a, &b);
    a.set_note_starred(&note.id, true).unwrap();
    b.update_note(&note.id, "Focus", "Peer edit").unwrap();
    sync_both(&a, &b);
    for db in [&a, &b] {
        let loaded = db.get_note(&note.id).unwrap().unwrap();
        assert!(loaded.starred);
        assert_eq!(loaded.body, "Peer edit");
        assert_eq!(db.list_starred_notes(10).unwrap().len(), 1);
    }
    b.set_note_starred(&note.id, false).unwrap();
    sync_both(&a, &b);
    assert!(!a.get_note(&note.id).unwrap().unwrap().starred);
}

#[test]
fn stars_default_false_for_older_databases_and_sync_payloads() {
    let db = database();
    let note = db.create_note("Focus", "Keep this").unwrap();
    {
        let mut connection = db.test_connection().unwrap();
        connection.execute_batch("DROP INDEX notes_starred; ALTER TABLE notes DROP COLUMN starred; PRAGMA user_version=110;").unwrap();
        crate::schema::migrate(&mut connection).unwrap();
    }
    assert!(!db.get_note(&note.id).unwrap().unwrap().starred);
    let payload = serde_json::json!({"id":"old-note", "title":"Old note", "body":"Old text", "createdAt":"2026-11-09T00:00:00Z"});
    db.upsert_synced_note("old-note", &payload).unwrap();
    assert!(!db.get_note("old-note").unwrap().unwrap().starred);
}

#[test]
fn upgrades_of_pre_star_notes_can_rebuild_their_derived_indexes() {
    for version in [102, 103, 104, 105, 106, 107, 110] {
        let db = database();
        let note = db
            .create_note("Legacy focus", "- ( ) Keep this task\n")
            .unwrap();
        {
            let mut connection = db.test_connection().unwrap();
            connection
                .execute_batch("DROP INDEX notes_starred; ALTER TABLE notes DROP COLUMN starred;")
                .unwrap();
            connection
                .pragma_update(None, "user_version", version)
                .unwrap();
            crate::schema::migrate(&mut connection).unwrap();
        }
        let loaded = db.get_note(&note.id).unwrap().unwrap();
        assert!(!loaded.starred, "version {version}");
        assert_eq!(loaded.body, note.body, "version {version}");
        assert_eq!(db.search_notes("legacy", 10).unwrap().len(), 1);
        db.set_note_starred(&note.id, true).unwrap();
        assert_eq!(db.list_starred_notes(10).unwrap()[0].id, note.id);
    }
}

#[test]
fn active_or_upcoming_meeting_and_cached_event_end_respect_lead_status_and_kind() {
    use chrono::{TimeZone, Utc};
    use std::time::{Duration, SystemTime};

    let db = database();
    db.adopt_calendar_account("you@example.com").unwrap();
    db.adopt_calendar_account("off@example.com").unwrap();
    db.remove_calendar_account("off@example.com").unwrap();

    let mk = |id: &str,
              account: &str,
              title: &str,
              start: &str,
              end: &str,
              all_day: bool,
              response: Option<&str>,
              event_type: Option<&str>,
              wloc: Option<&str>|
     -> crate::models::ScheduleEvent {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "seriesId": null,
            "accountId": account,
            "calendarId": "work",
            "title": title,
            "start": start,
            "end": end,
            "allDay": all_day,
            "attendees": ["ann@example.org"],
            "attendeeResponses": {},
            "responseStatus": response,
            "canRespond": true,
            "canEdit": false,
            "eventType": event_type,
            "workingLocationType": wloc
        }))
        .unwrap()
    };

    let events = vec![
        // Disconnected account: ignored
        mk(
            "off-evt",
            "off@example.com",
            "Disconnected",
            "2026-11-27T15:00:00Z",
            "2026-11-27T16:00:00Z",
            false,
            None,
            None,
            None,
        ),
        // All-day: ignored
        mk(
            "allday",
            "you@example.com",
            "Offsite",
            "2026-11-27T00:00:00Z",
            "2026-11-28T00:00:00Z",
            true,
            None,
            None,
            None,
        ),
        // Declined: ignored
        mk(
            "declined",
            "you@example.com",
            "Declined Sync",
            "2026-11-27T15:00:00Z",
            "2026-11-27T16:00:00Z",
            false,
            Some("declined"),
            None,
            None,
        ),
        // Working location: ignored
        mk(
            "wloc",
            "you@example.com",
            "Home",
            "2026-11-27T15:00:00Z",
            "2026-11-27T16:00:00Z",
            false,
            None,
            Some("workingLocation"),
            Some("home"),
        ),
        // Upcoming at 15:10
        mk(
            "upcoming",
            "you@example.com",
            "Design Review",
            "2026-11-27T15:10:00Z",
            "2026-11-27T15:40:00Z",
            false,
            Some("accepted"),
            None,
            None,
        ),
        // Overlapping in-progress 14:50..15:30 (unaccepted/needsAction should still be offered)
        mk(
            "live-overlap",
            "you@example.com",
            "Architecture Sync",
            "2026-11-27T14:50:00Z",
            "2026-11-27T15:30:00Z",
            false,
            Some("needsAction"),
            None,
            None,
        ),
        // In-progress 14:45..15:15
        mk(
            "live",
            "you@example.com",
            "Weekly Sync",
            "2026-11-27T14:45:00Z",
            "2026-11-27T15:15:00Z",
            false,
            Some("accepted"),
            None,
            None,
        ),
    ];
    db.cache_note_events("you@example.com", &[], "", "", &events)
        .unwrap();
    db.cache_note_events("off@example.com", &[], "", "", &events[..1])
        .unwrap();

    let lead = Duration::from_secs(10 * 60);
    // At 14:34:59 (below 10 min lead before 14:45): no offers yet.
    let before = SystemTime::from(Utc.with_ymd_and_hms(2026, 11, 27, 14, 34, 59).unwrap());
    assert_eq!(
        db.active_or_upcoming_meetings(before, lead).unwrap(),
        vec![]
    );

    // At 14:35:00 (exact 10 min lead before 14:45): offers Weekly Sync only.
    let at_lead = SystemTime::from(Utc.with_ymd_and_hms(2026, 11, 27, 14, 35, 0).unwrap());
    let first = db.active_or_upcoming_meetings(at_lead, lead).unwrap();
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].title, "Weekly Sync");
    assert_eq!(first[0].event_ref.id, "live");

    // At 15:05:00 (two live meetings + one upcoming within lead): returns all three,
    // ordered with in-progress meetings (earliest end first) before upcoming.
    let during = SystemTime::from(Utc.with_ymd_and_hms(2026, 11, 27, 15, 5, 0).unwrap());
    let during_ids: Vec<String> = db
        .active_or_upcoming_meetings(during, lead)
        .unwrap()
        .into_iter()
        .map(|m| m.event_ref.id)
        .collect();
    assert_eq!(during_ids, vec!["live", "live-overlap", "upcoming"]);

    // At 15:15:00 (live has ended): both still-active overlap and now-live upcoming appear.
    let after_live = SystemTime::from(Utc.with_ymd_and_hms(2026, 11, 27, 15, 15, 0).unwrap());
    let next = db.active_or_upcoming_meetings(after_live, lead).unwrap();
    let next_ids: Vec<&str> = next.iter().map(|m| m.event_ref.id.as_str()).collect();
    assert_eq!(next_ids, vec!["live-overlap", "upcoming"]);
    assert_eq!(
        db.cached_event_end(&next[1].event_ref).unwrap(),
        Some(SystemTime::from(
            Utc.with_ymd_and_hms(2026, 11, 27, 15, 40, 0).unwrap()
        ))
    );
    assert!(next[0].is_meeting);
    assert_eq!(next[0].join_provider, None);

    // Solo event without attendees or join link has is_meeting = false;
    // solo event with join link has is_meeting = true and join_provider populated.
    let solo_plain: crate::models::ScheduleEvent = serde_json::from_value(serde_json::json!({
        "id": "solo-plain",
        "seriesId": null,
        "accountId": "you@example.com",
        "calendarId": "work",
        "title": "Deep Work",
        "start": "2026-11-27T16:00:00Z",
        "end": "2026-11-27T16:30:00Z",
        "allDay": false,
        "attendees": [],
        "attendeeResponses": {},
        "responseStatus": "accepted",
        "canRespond": false,
        "canEdit": true,
    }))
    .unwrap();
    let solo_zoom: crate::models::ScheduleEvent = serde_json::from_value(serde_json::json!({
        "id": "solo-zoom-offer",
        "seriesId": null,
        "accountId": "you@example.com",
        "calendarId": "work",
        "title": "Webinar",
        "start": "2026-11-27T16:00:00Z",
        "end": "2026-11-27T16:30:00Z",
        "allDay": false,
        "attendees": [],
        "attendeeResponses": {},
        "responseStatus": "accepted",
        "canRespond": false,
        "canEdit": true,
        "conferenceUrl": "https://zoom.us/j/999888"
    }))
    .unwrap();
    db.cache_note_events("you@example.com", &[], "", "", &[solo_plain, solo_zoom])
        .unwrap();
    let at_1605 = SystemTime::from(Utc.with_ymd_and_hms(2026, 11, 27, 16, 5, 0).unwrap());
    let offered = db.active_or_upcoming_meetings(at_1605, lead).unwrap();
    let plain_offer = offered
        .iter()
        .find(|m| m.event_ref.id == "solo-plain")
        .unwrap();
    assert!(!plain_offer.is_meeting);
    assert_eq!(plain_offer.join_provider, None);
    let zoom_offer = offered
        .iter()
        .find(|m| m.event_ref.id == "solo-zoom-offer")
        .unwrap();
    assert!(zoom_offer.is_meeting);
    assert_eq!(zoom_offer.join_provider.as_deref(), Some("Zoom"));
    assert_eq!(
        db.cached_event_recording_meta(&zoom_offer.event_ref)
            .unwrap(),
        Some((
            Some(SystemTime::from(
                Utc.with_ymd_and_hms(2026, 11, 27, 16, 30, 0).unwrap()
            )),
            Some("Zoom".into())
        ))
    );
}

#[test]
fn upcoming_tray_meetings_filters_non_meetings_caps_today_and_falls_back_to_tomorrow() {
    use chrono::{TimeZone, Utc};

    let db = database();
    db.adopt_calendar_account("you@example.com").unwrap();

    let mut events: Vec<crate::models::ScheduleEvent> = Vec::new();
    let push_event = |events: &mut Vec<crate::models::ScheduleEvent>,
                      id: &str,
                      cal: &str,
                      title: &str,
                      start: &str,
                      end: &str,
                      extra: serde_json::Value| {
        let mut obj = serde_json::json!({
            "id": id,
            "seriesId": null,
            "accountId": "you@example.com",
            "calendarId": cal,
            "title": title,
            "start": start,
            "end": end,
            "allDay": false,
            "attendees": ["ann@example.org"],
            "attendeeResponses": {},
            "responseStatus": "accepted",
            "canRespond": true,
            "canEdit": false,
        });
        if let (Some(base), Some(ext)) = (obj.as_object_mut(), extra.as_object()) {
            for (k, v) in ext {
                base.insert(k.clone(), v.clone());
            }
        }
        events.push(serde_json::from_value(obj).unwrap());
    };

    // Already ended
    push_event(
        &mut events,
        "ended",
        "work",
        "Morning Standup",
        "2026-11-27T08:00:00Z",
        "2026-11-27T08:30:00Z",
        serde_json::json!({}),
    );
    // Exclusions: focusTime, outOfOffice, workingLocation, task, tasks calendar, sourceTaskId, solo no-link
    push_event(
        &mut events,
        "focus",
        "work",
        "Focus Time",
        "2026-11-27T10:00:00Z",
        "2026-11-27T11:00:00Z",
        serde_json::json!({"eventType": "focusTime", "attendees": []}),
    );
    push_event(
        &mut events,
        "ooo",
        "work",
        "Out of Office",
        "2026-11-27T10:00:00Z",
        "2026-11-27T11:00:00Z",
        serde_json::json!({"eventType": "outOfOffice", "attendees": []}),
    );
    push_event(
        &mut events,
        "wloc",
        "work",
        "Office",
        "2026-11-27T10:00:00Z",
        "2026-11-27T11:00:00Z",
        serde_json::json!({"eventType": "workingLocation", "workingLocationType": "office"}),
    );
    push_event(
        &mut events,
        "gtask-type",
        "work",
        "Pay Invoice",
        "2026-11-27T10:00:00Z",
        "2026-11-27T10:30:00Z",
        serde_json::json!({"eventType": "task", "attendees": []}),
    );
    push_event(
        &mut events,
        "gtask-cal",
        "user#tasks@group.v.calendar.google.com",
        "Submit Expenses",
        "2026-11-27T10:00:00Z",
        "2026-11-27T10:30:00Z",
        serde_json::json!({"attendees": ["ann@example.org"]}),
    );
    push_event(
        &mut events,
        "local-task",
        "work",
        "Write Spec",
        "2026-11-27T10:00:00Z",
        "2026-11-27T10:30:00Z",
        serde_json::json!({"sourceTaskId": "task-1"}),
    );
    push_event(
        &mut events,
        "solo",
        "work",
        "Lunch",
        "2026-11-27T12:00:00Z",
        "2026-11-27T12:30:00Z",
        serde_json::json!({"attendees": []}),
    );
    // Solo event WITH a conferencing link IS treated as a meeting.
    push_event(
        &mut events,
        "solo-zoom",
        "work",
        "Quick Webinar",
        "2026-11-27T10:30:00Z",
        "2026-11-27T11:00:00Z",
        serde_json::json!({"attendees": [], "location": "https://zoom.us/j/555666"}),
    );
    // Active meeting now (09:45..10:15) with conferenceUrl
    push_event(
        &mut events,
        "m1",
        "work",
        "Weekly Sync",
        "2026-11-27T09:45:00Z",
        "2026-11-27T10:15:00Z",
        serde_json::json!({"conferenceUrl": "https://meet.google.com/aaa-bbbb-ccc"}),
    );
    // Five more meetings today (total 7 valid today so cap=6 drops the last one).
    for (idx, hour) in [(2, 11), (3, 13), (4, 14), (5, 15), (6, 16)] {
        push_event(
            &mut events,
            &format!("m{idx}"),
            "work",
            &format!("Meeting {idx}"),
            &format!("2026-11-27T{hour:02}:00:00Z"),
            &format!("2026-11-27T{hour:02}:30:00Z"),
            serde_json::json!({}),
        );
    }
    // Two tomorrow meetings
    push_event(
        &mut events,
        "tmr1",
        "work",
        "Tomorrow Kickoff",
        "2026-11-28T09:00:00Z",
        "2026-11-28T09:30:00Z",
        serde_json::json!({"description": "Join with Microsoft Teams: https://teams.microsoft.com/l/meetup-join/123"}),
    );
    push_event(
        &mut events,
        "tmr2",
        "work",
        "Tomorrow Later",
        "2026-11-28T11:00:00Z",
        "2026-11-28T11:30:00Z",
        serde_json::json!({}),
    );

    db.cache_note_events("you@example.com", &[], "", "", &events)
        .unwrap();

    let now = Utc.with_ymd_and_hms(2026, 11, 27, 10, 0, 0).unwrap();
    let today = db.upcoming_tray_meetings(now, 6).unwrap();
    let ids: Vec<&str> = today.iter().map(|m| m.event_ref.id.as_str()).collect();
    assert_eq!(ids, ["m1", "solo-zoom", "m2", "m3", "m4", "m5"]);
    assert_eq!(
        today[0].join_url.as_deref(),
        Some("https://meet.google.com/aaa-bbbb-ccc")
    );
    assert_eq!(today[0].join_provider.as_deref(), Some("Google Meet"));
    assert_eq!(
        today[1].join_url.as_deref(),
        Some("https://zoom.us/j/555666")
    );
    assert_eq!(today[1].join_provider.as_deref(), Some("Zoom"));
    assert!(today.iter().all(|m| !m.is_tomorrow));

    // After all today's meetings end: only tomorrow's first meeting returns.
    let evening = Utc.with_ymd_and_hms(2026, 11, 27, 17, 0, 0).unwrap();
    let next = db.upcoming_tray_meetings(evening, 6).unwrap();
    assert_eq!(next.len(), 1);
    assert_eq!(next[0].event_ref.id, "tmr1");
    assert!(next[0].is_tomorrow);
    assert_eq!(next[0].join_provider.as_deref(), Some("Teams"));
}
