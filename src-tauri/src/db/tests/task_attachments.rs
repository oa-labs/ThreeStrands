use super::*;
use crate::db::test_support::database;
use crate::models::CreateTaskRequest;
use threestrands_sync_transport::TransportInstanceId;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nrest-of-image";

fn synced() -> Database {
    let db = database();
    db.set_beta_features_enabled(true).unwrap();
    db
}

fn request(title: &str) -> CreateTaskRequest {
    CreateTaskRequest {
        account_id: "account@example.com".into(),
        thread_id: None,
        source_message_id: None,
        subject_snapshot: None,
        title: title.into(),
        notes: None,
        kind: "action".into(),
        due_kind: "none".into(),
        due_value: None,
        time_zone: None,
        repeat_interval_days: None,
        evidence_text: None,
        goal_id: None,
    }
}

fn file(name: &str, declared_type: &str, bytes: &[u8]) -> AddedTaskFile {
    AddedTaskFile {
        name: name.into(),
        declared_type: declared_type.into(),
        bytes: bytes.to_vec(),
        source_message_id: None,
        source_attachment_id: None,
    }
}

fn sync_into(peer: &Database, source: &Database) {
    let touched = peer
        .merge_replica_state(&source.load_replica_state().unwrap())
        .unwrap();
    peer.materialize_touched_entities(&touched).unwrap();
}

fn count(db: &Database, sql: &str) -> i64 {
    db.test_connection()
        .unwrap()
        .query_row(sql, [], |row| row.get(0))
        .unwrap()
}

/// Stands in for sealing: objects with made-up bytes, enough for the
/// bookkeeping these tests check. `replicated_sync` tests the real thing.
fn seal(db: &Database, id: &str) {
    let sealed = SealedAttachment {
        sealed_by: "ab".repeat(16),
        index_cid: format!("index{}{}", &id[..8], "ab".repeat(16)[..4].to_string()),
        objects: vec![
            (
                format!("chunk{}", &id[..8]),
                "attachment_chunk",
                vec![1, 2, 3],
            ),
            (format!("index{}", &id[..8]), "attachment_index", vec![4]),
        ],
    };
    db.store_sealed_task_attachment(id, &sealed, &[TransportInstanceId("one".into())])
        .unwrap();
}

#[test]
fn an_attachment_keeps_its_bytes_a_safe_name_and_type_and_its_mail_source() {
    let db = database();
    let task = db.create_task(&request("Plan the launch")).unwrap();
    let image = db
        .add_task_attachment(
            &task.id,
            "../../Screens/shot\u{7}.png",
            "text/html",
            PNG,
            Some("msg-1"),
            Some("att-1"),
        )
        .unwrap();
    assert_eq!(image.name, "shot.png");
    // An image is known by its bytes, never by the type it arrived with.
    assert_eq!(image.mime_type, "image/png");
    assert!(image.image && image.available);
    assert_eq!(image.task_id, task.id);
    assert_eq!(image.source_message_id.as_deref(), Some("msg-1"));
    assert_eq!(image.source_attachment_id.as_deref(), Some("att-1"));
    assert!(!image.created_at.is_empty());
    assert_eq!(db.task_attachment_bytes(&image.id).unwrap().unwrap().1, PNG);

    let fake = db
        .add_task_attachment(
            &task.id,
            "fake.png",
            "image/png",
            b"<svg onload=x>",
            None,
            None,
        )
        .unwrap();
    assert_eq!(fake.mime_type, "application/octet-stream");
    assert!(!fake.image);
    assert_eq!(fake.source_message_id, None);

    // Listing is per task, or everything when no task is named.
    let other = db.create_task(&request("Other")).unwrap();
    db.add_task_attachment(&other.id, "b.txt", "text/plain", b"b", None, None)
        .unwrap();
    assert_eq!(db.list_task_attachments(Some(&task.id)).unwrap().len(), 2);
    assert_eq!(db.list_task_attachments(Some(&other.id)).unwrap().len(), 1);
    assert_eq!(db.list_task_attachments(None).unwrap().len(), 3);

    // The task must exist, and a source copied from mail is bounded.
    assert!(db
        .add_task_attachment("missing", "a.txt", "text/plain", b"a", None, None)
        .is_err());
    assert!(db
        .add_task_attachment(
            &task.id,
            "a.txt",
            "text/plain",
            b"a",
            Some(&"m".repeat(2_049)),
            None,
        )
        .is_err());
}

#[test]
fn creating_a_task_with_attachments_is_atomic() {
    let db = synced();
    let task = db
        .create_task_with_attachments(
            &request("Ship it"),
            false,
            &[
                file("a.png", "", PNG),
                AddedTaskFile {
                    source_message_id: Some("msg-9".into()),
                    source_attachment_id: Some("att-9".into()),
                    ..file("../../evil.txt", "text/plain", b"hi")
                },
            ],
        )
        .unwrap();
    let attached = db.list_task_attachments(Some(&task.id)).unwrap();
    assert_eq!(attached.len(), 2);
    assert!(attached.iter().any(|a| a.name == "a.png"));
    let copied = attached.iter().find(|a| a.name == "evil.txt").unwrap();
    assert_eq!(copied.source_message_id.as_deref(), Some("msg-9"));
    assert_eq!(copied.source_attachment_id.as_deref(), Some("att-9"));
    assert_eq!(db.task_attachments_to_seal().unwrap().len(), 2);

    // One oversized file leaves no task behind.
    let too_big = vec![0; MAX_TASK_ATTACHMENT_BYTES as usize + 1];
    let result = db.create_task_with_attachments(
        &request("Nope"),
        false,
        &[
            file("ok.txt", "text/plain", b"ok"),
            file("big.bin", "", &too_big),
        ],
    );
    assert!(result.is_err());
    assert!(db
        .list_tasks(None, None)
        .unwrap()
        .iter()
        .all(|t| t.title != "Nope"));
    assert_eq!(db.list_task_attachments(None).unwrap().len(), 2);
}

#[test]
fn file_size_is_bounded_below_at_and_above_the_limit() {
    let db = database();
    let task = db.create_task(&request("Plan")).unwrap();
    let limit = MAX_TASK_ATTACHMENT_BYTES as usize;
    for (size, ok) in [(limit - 1, true), (limit, true), (limit + 1, false)] {
        let result = db.add_task_attachment(&task.id, "big.bin", "", &vec![0; size], None, None);
        assert_eq!(result.is_ok(), ok, "{size}");
    }
}

#[test]
fn the_number_of_files_is_bounded() {
    let db = database();
    let task = db.create_task(&request("Plan")).unwrap();
    {
        let connection = db.test_connection().unwrap();
        for index in 0..MAX_SYNCED_TASK_ATTACHMENTS - 1 {
            connection
                .execute(
                    "INSERT INTO task_attachments(id, task_id, name, mime_type, size, sha256, created_at)
                     VALUES (?1, ?2, 'a', 'text/plain', 0, '', '')",
                    params![format!("{index:032x}"), task.id],
                )
                .unwrap();
        }
    }
    db.add_task_attachment(&task.id, "last.txt", "text/plain", b"a", None, None)
        .unwrap();
    let error = db
        .add_task_attachment(&task.id, "one-more.txt", "text/plain", b"a", None, None)
        .unwrap_err();
    assert!(error.to_string().contains("2,000"), "{error}");
}

#[test]
fn an_attachment_reaches_the_replica_only_once_sealed_and_only_while_syncing() {
    let local = database();
    let task = local.create_task(&request("Plan")).unwrap();
    local
        .add_task_attachment(&task.id, "a.png", "", PNG, None, None)
        .unwrap();
    assert!(local.task_attachments_to_seal().unwrap().is_empty());

    let db = synced();
    let task = db.create_task(&request("Plan")).unwrap();
    let file = db
        .add_task_attachment(&task.id, "a.png", "", PNG, Some("msg-1"), None)
        .unwrap();
    assert_eq!(db.task_attachments_to_seal().unwrap(), [file.id.clone()]);
    assert_eq!(
        count(
            &db,
            "SELECT COUNT(*) FROM sync_values WHERE entity_type='task_attachment'"
        ),
        0
    );
    seal(&db, &file.id);
    assert!(db.task_attachments_to_seal().unwrap().is_empty());
    assert_eq!(
        count(
            &db,
            "SELECT COUNT(*) FROM sync_deliveries WHERE state='pending'"
        ),
        2
    );
    // The objects aren't part of this device's snapshot.
    assert_eq!(
        count(
            &db,
            "SELECT COUNT(*) FROM sync_objects WHERE object_kind LIKE 'attachment_%' AND state_sequence IS NULL"
        ),
        2
    );
    let payloads = db.task_attachment_sync_payloads().unwrap();
    assert_eq!(payloads.len(), 1);
    assert_eq!(payloads[0].1["sourceMessageId"], "msg-1");
    assert!(payloads[0].1.get("sourceAttachmentId").is_none());
    EntityType::TaskAttachment
        .validate_payload(&payloads[0].1)
        .unwrap();
}

#[test]
fn another_device_learns_of_a_file_and_stores_it_only_when_it_matches() {
    let (a, b) = (synced(), synced());
    let task = a.create_task(&request("Plan")).unwrap();
    let file = a
        .add_task_attachment(&task.id, "a.png", "", PNG, None, None)
        .unwrap();
    seal(&a, &file.id);
    sync_into(&b, &a);

    let seen = b.task_attachment(&file.id).unwrap().unwrap();
    assert_eq!(
        (seen.name.as_str(), seen.size, seen.available),
        ("a.png", PNG.len() as u64, false)
    );
    assert_eq!(seen.task_id, task.id);
    let pending = b.task_attachments_to_fetch().unwrap();
    assert_eq!(pending.len(), 1);
    let fetch = &pending[0];

    assert!(b
        .store_fetched_task_attachment(fetch, b"\x89PNG\r\n\x1a\nother-image")
        .is_err());
    b.record_task_attachment_fetch_failure(&file.id, "not there yet")
        .unwrap();
    // A failed download waits before it is tried again.
    assert!(b.task_attachments_to_fetch().unwrap().is_empty());

    b.store_fetched_task_attachment(fetch, PNG).unwrap();
    assert!(b.task_attachment(&file.id).unwrap().unwrap().available);
    assert_eq!(b.task_attachment_bytes(&file.id).unwrap().unwrap().1, PNG);
}

#[test]
fn deleting_an_attachment_removes_it_everywhere_and_retires_its_objects() {
    let (a, b) = (synced(), synced());
    let task = a.create_task(&request("Plan")).unwrap();
    let other_task = a.create_task(&request("Other")).unwrap();
    let file = a
        .add_task_attachment(&task.id, "a.png", "", PNG, None, None)
        .unwrap();
    let kept = a
        .add_task_attachment(&other_task.id, "b.png", "", PNG, None, None)
        .unwrap();
    seal(&a, &file.id);
    seal(&a, &kept.id);
    a.test_connection()
        .unwrap()
        .execute("UPDATE sync_deliveries SET state='delivered'", [])
        .unwrap();
    sync_into(&b, &a);
    assert!(b.task_attachment(&file.id).unwrap().is_some());

    assert!(a.delete_task_attachment(&file.id).unwrap());
    assert!(!a.delete_task_attachment(&file.id).unwrap());
    assert!(a.task_attachment(&file.id).unwrap().is_none());
    assert!(a.task_attachment(&kept.id).unwrap().is_some());
    // Its objects leave each connector once a snapshot without it is published.
    assert_eq!(count(&a, "SELECT COUNT(*) FROM sync_retired_objects"), 2);
    assert_eq!(
        count(&a, "SELECT COUNT(*) FROM task_attachment_objects"),
        2,
        "only the kept file's objects remain"
    );

    sync_into(&b, &a);
    assert!(b.task_attachment(&file.id).unwrap().is_none());
    assert!(b.task_attachment(&kept.id).unwrap().is_some());
}

#[test]
fn deleting_a_synced_task_deletes_its_files_on_the_receiving_device() {
    let (a, b) = (synced(), synced());
    let task = a.create_task(&request("Plan")).unwrap();
    let file = a
        .add_task_attachment(&task.id, "a.png", "", PNG, None, None)
        .unwrap();
    seal(&a, &file.id);
    sync_into(&b, &a);
    assert!(b.task_attachment(&file.id).unwrap().is_some());

    // What the receiving device does when the task's deletion arrives.
    b.delete_synced_task(&task.id).unwrap();
    assert!(b.get_task(&task.id).unwrap().is_none());
    assert!(b.task_attachment(&file.id).unwrap().is_none());
    assert_eq!(b.list_task_attachments(None).unwrap().len(), 0);
}

#[test]
fn leaving_a_group_keeps_files_this_device_has_and_seals_them_again() {
    let (a, b) = (synced(), synced());
    let task = a.create_task(&request("Plan")).unwrap();
    let mine = a
        .add_task_attachment(&task.id, "a.png", "", PNG, None, None)
        .unwrap();
    seal(&a, &mine.id);
    let theirs = b.create_task(&request("Theirs")).unwrap();
    let never_downloaded = b
        .add_task_attachment(&theirs.id, "b.png", "", PNG, None, None)
        .unwrap();
    seal(&b, &never_downloaded.id);
    sync_into(&a, &b);
    assert!(a.task_attachment(&never_downloaded.id).unwrap().is_some());

    a.leave_sync_space().unwrap();
    assert!(a.task_attachment(&never_downloaded.id).unwrap().is_none());
    assert!(a.task_attachment(&mine.id).unwrap().unwrap().available);
    assert_eq!(a.task_attachments_to_seal().unwrap(), [mine.id]);
    assert_eq!(count(&a, "SELECT COUNT(*) FROM task_attachment_objects"), 0);
}

#[test]
fn a_record_sealed_again_elsewhere_retires_this_devices_copy() {
    let a = synced();
    let task = a.create_task(&request("Plan")).unwrap();
    let file = a
        .add_task_attachment(&task.id, "a.png", "", PNG, None, None)
        .unwrap();
    seal(&a, &file.id);
    a.test_connection()
        .unwrap()
        .execute("UPDATE sync_deliveries SET state='delivered'", [])
        .unwrap();
    let mut payload = a.task_attachment_sync_payloads().unwrap().remove(0).1;
    payload["sealedBy"] = Value::String("cd".repeat(16));
    payload["index"] = Value::String("elsewhere".into());
    a.upsert_synced_task_attachment(&file.id, &payload).unwrap();
    assert_eq!(count(&a, "SELECT COUNT(*) FROM task_attachment_objects"), 0);
    assert_eq!(count(&a, "SELECT COUNT(*) FROM sync_retired_objects"), 2);
    // The same file stays; nothing needs downloading.
    assert!(a.task_attachment(&file.id).unwrap().unwrap().available);
    assert!(a.task_attachments_to_fetch().unwrap().is_empty());

    payload["id"] = Value::String("ef".repeat(16));
    assert!(a.upsert_synced_task_attachment(&file.id, &payload).is_err());
}

#[test]
fn a_file_added_while_its_task_was_deleted_elsewhere_goes_everywhere() {
    let (a, b) = (synced(), synced());
    let task = a.create_task(&request("Plan")).unwrap();
    let kept = a.create_task(&request("Kept")).unwrap();
    sync_into(&b, &a);
    // A deletes the task while B, not yet synced, adds a file to it.
    a.test_connection()
        .unwrap()
        .execute("DELETE FROM tasks WHERE id=?1", [&task.id])
        .unwrap();
    a.record_local_entity_deletion(EntityType::Task, &task.id)
        .unwrap();
    let late = b
        .add_task_attachment(&task.id, "late.png", "", PNG, None, None)
        .unwrap();
    seal(&b, &late.id);
    let other = b
        .add_task_attachment(&kept.id, "kept.png", "", PNG, None, None)
        .unwrap();
    seal(&b, &other.id);
    sync_into(&a, &b);
    sync_into(&b, &a);

    // Each device finds the file's task gone and removes it, for both.
    assert_eq!(a.delete_orphaned_task_attachments().unwrap(), 1);
    assert!(a.task_attachment(&late.id).unwrap().is_none());
    sync_into(&b, &a);
    assert!(b.task_attachment(&late.id).unwrap().is_none());
    assert_eq!(b.delete_orphaned_task_attachments().unwrap(), 0);
    // Files of tasks that exist stay.
    for db in [&a, &b] {
        assert!(db.task_attachment(&other.id).unwrap().is_some());
    }
}

#[test]
fn a_file_whose_task_is_still_arriving_is_kept() {
    let db = synced();
    let task = db.create_task(&request("Arriving")).unwrap();
    let file = db
        .add_task_attachment(&task.id, "a.png", "", PNG, None, None)
        .unwrap();
    // The task's row is gone, but the replica still holds the task, as while
    // its materialization waits to be retried.
    db.test_connection()
        .unwrap()
        .execute("DELETE FROM tasks WHERE id=?1", [&task.id])
        .unwrap();
    assert_eq!(db.delete_orphaned_task_attachments().unwrap(), 0);
    assert!(db.task_attachment(&file.id).unwrap().is_some());
    // Without sync, nothing is swept.
    let local = database();
    let task = local.create_task(&request("Local")).unwrap();
    let file = local
        .add_task_attachment(&task.id, "a.png", "", PNG, None, None)
        .unwrap();
    local
        .test_connection()
        .unwrap()
        .execute("DELETE FROM tasks WHERE id=?1", [&task.id])
        .unwrap();
    assert_eq!(local.delete_orphaned_task_attachments().unwrap(), 0);
    assert!(local.task_attachment(&file.id).unwrap().is_some());
}

#[test]
fn empty_mail_source_fields_normalize_to_none() {
    let db = database();
    let task = db.create_task(&request("Sources")).unwrap();
    let file = db
        .add_task_attachment(&task.id, "a.png", "", PNG, Some(""), Some(""))
        .unwrap();
    assert_eq!(file.source_message_id, None);
    assert_eq!(file.source_attachment_id, None);
    let too_long = "x".repeat(2_049);
    assert!(db
        .add_task_attachment(&task.id, "b.png", "", PNG, Some(&too_long), None)
        .is_err());
}

#[test]
fn removing_an_account_removes_its_tasks_attachments() {
    let db = database();
    db.adopt_account("gone@example.com").unwrap();
    db.adopt_account("shared@example.com").unwrap();
    db.adopt_calendar_account("shared@example.com").unwrap();
    db.adopt_calendar_account("cal-gone@example.com").unwrap();

    let gone_task = db
        .create_task(&CreateTaskRequest {
            account_id: "gone@example.com".into(),
            ..request("Mail gone")
        })
        .unwrap();
    let shared_task = db
        .create_task(&CreateTaskRequest {
            account_id: "shared@example.com".into(),
            ..request("Shared")
        })
        .unwrap();
    let cal_task = db
        .create_task(&CreateTaskRequest {
            account_id: "cal-gone@example.com".into(),
            ..request("Cal gone")
        })
        .unwrap();
    let gone_file = db
        .add_task_attachment(&gone_task.id, "gone.png", "", PNG, None, None)
        .unwrap();
    let shared_file = db
        .add_task_attachment(&shared_task.id, "shared.png", "", PNG, None, None)
        .unwrap();
    let cal_file = db
        .add_task_attachment(&cal_task.id, "cal.png", "", PNG, None, None)
        .unwrap();

    db.remove_account("gone@example.com").unwrap();
    db.remove_account("shared@example.com").unwrap();
    db.remove_calendar_account("cal-gone@example.com").unwrap();

    assert!(db.task_attachment(&gone_file.id).unwrap().is_none());
    assert!(db.task_attachment(&cal_file.id).unwrap().is_none());
    assert!(db.task_attachment(&shared_file.id).unwrap().is_some());
    assert_eq!(count(&db, "SELECT COUNT(*) FROM task_attachment_data"), 1);
}

#[test]
fn deleting_a_synced_task_under_remote_projection_does_not_record_local_edit() {
    let (a, b) = (synced(), synced());
    let task = a.create_task(&request("Remote delete")).unwrap();
    let file = a
        .add_task_attachment(&task.id, "a.png", "", PNG, None, None)
        .unwrap();
    seal(&a, &file.id);
    sync_into(&b, &a);
    let before: Option<String> = b
        .test_connection()
        .unwrap()
        .query_row(
            "SELECT last_change_at FROM sync_local_state WHERE id=1",
            [],
            |row| row.get(0),
        )
        .optional()
        .unwrap()
        .flatten();
    b.with_remote_projection(|| b.delete_synced_task(&task.id))
        .unwrap();
    let after: Option<String> = b
        .test_connection()
        .unwrap()
        .query_row(
            "SELECT last_change_at FROM sync_local_state WHERE id=1",
            [],
            |row| row.get(0),
        )
        .optional()
        .unwrap()
        .flatten();
    assert_eq!(before, after);
    assert!(b.task_attachment(&file.id).unwrap().is_none());
}

#[test]
fn the_same_task_file_sealed_on_two_devices_settles_without_asking() {
    let (a, b) = (synced(), synced());
    let task = a.create_task(&request("Shared task")).unwrap();
    sync_into(&b, &a);
    let id = "0123456789abcdef0123456789abcdef";
    for db in [&a, &b] {
        let tx_db = db.test_connection().unwrap();
        tx_db
            .execute(
                "INSERT INTO task_attachments(id, task_id, name, mime_type, size, sha256, created_at)
                 VALUES (?1, ?2, 'a.png', 'image/png', ?3, ?4, '2026-09-01T10:00:00Z')",
                params![id, task.id, PNG.len() as i64, sha256_hex(PNG)],
            )
            .unwrap();
        tx_db
            .execute(
                "INSERT INTO task_attachment_data(id, bytes) VALUES (?1, ?2)",
                params![id, PNG],
            )
            .unwrap();
    }
    let seal_by = |db: &Database, by: &str| {
        let sealed = SealedAttachment {
            sealed_by: by.into(),
            index_cid: format!("index{by}"),
            objects: vec![
                (format!("chunk{by}"), "attachment_chunk", vec![1, 2, 3]),
                (format!("index{by}"), "attachment_index", vec![4]),
            ],
        };
        db.store_sealed_task_attachment(id, &sealed, &[TransportInstanceId("one".into())])
            .unwrap();
    };
    seal_by(&a, &"aa".repeat(16));
    seal_by(&b, &"bb".repeat(16));
    sync_into(&b, &a);
    sync_into(&a, &b);
    sync_into(&b, &a);
    for db in [&a, &b] {
        let all = db.list_frontier_conflicts().unwrap();
        assert!(all.is_empty(), "{all:?}");
        assert!(db.task_attachment(id).unwrap().unwrap().available);
    }
    let winner = |db: &Database| -> String {
        db.test_connection()
            .unwrap()
            .query_row(
                "SELECT sealed_by FROM task_attachments WHERE id=?1",
                [id],
                |row| row.get(0),
            )
            .unwrap()
    };
    assert_eq!(winner(&a), winner(&b));
    let kept = count(&a, "SELECT COUNT(*) FROM task_attachment_objects")
        + count(&b, "SELECT COUNT(*) FROM task_attachment_objects");
    assert_eq!(kept, 2, "only the winning device keeps its objects");
}

#[test]
fn repeating_a_completed_task_with_attachments_does_not_duplicate_files() {
    let db = database();
    let conn = db.test_connection().unwrap();
    conn.execute(
        "INSERT INTO threads(
            id, provider_thread_id, subject, snippet, participants_json,
            last_message_at, unread, starred, archived, labels_json,
            trashed, account_id, summary, summary_generated_at,
            has_attachments, last_received_at
         ) VALUES ('account@example.com:t1', 't1', 'Minutes', 'Please review', '[]',
                   '2026-09-19T10:00:00Z', 0, 0, 0, '[]', 0, 'account@example.com',
                   NULL, NULL, 1, '2026-09-19T10:00:00Z')",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO messages(id, thread_id, sender, recipients_json, body_text, body_html, sent_at)
         VALUES ('m1', 'account@example.com:t1', 'a@example.com', '[]', 'See attached', '', '2026-09-19T10:00:00Z')",
        [],
    )
    .unwrap();
    drop(conn);

    let req = CreateTaskRequest {
        thread_id: Some("account@example.com:t1".into()),
        source_message_id: Some("m1".into()),
        subject_snapshot: Some("Minutes".into()),
        ..request("Done minutes")
    };
    let files = [file("minutes.png", "", PNG)];
    let first = db.create_task_with_attachments(&req, true, &files).unwrap();
    let second = db.create_task_with_attachments(&req, true, &files).unwrap();
    assert_eq!(first.id, second.id);
    assert_eq!(first.status, "completed");
    assert_eq!(db.list_task_attachments(Some(&first.id)).unwrap().len(), 1);
}
