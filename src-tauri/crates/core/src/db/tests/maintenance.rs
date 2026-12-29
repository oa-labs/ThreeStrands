use super::*;
use crate::db::test_support::{clear_seed_threads, database, list_matching, message, TempDbPath};
use rusqlite::Connection;
use uuid::Uuid;

#[test]
fn reclaim_space_returns_every_free_page() {
    let temp = crate::db::test_support::TempDbPath::new();
    let path = temp.path.clone();
    {
        let database = Database::open(&path).unwrap();
        database.vacuum_to_incremental().unwrap();
        let connection = database.connection().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE reclaim_probe (body BLOB);
                 WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 200)
                 INSERT INTO reclaim_probe SELECT zeroblob(16384) FROM n;
                 DROP TABLE reclaim_probe;",
            )
            .unwrap();
        let free_pages = |connection: &Connection| -> i64 {
            connection
                .query_row("PRAGMA freelist_count", [], |row| row.get(0))
                .unwrap()
        };
        assert!(free_pages(&connection) > 100);
        drop(connection);

        database.reclaim_space().unwrap();

        assert_eq!(free_pages(&database.connection().unwrap()), 0);
    }
}

#[test]
fn compress_next_body_batch_converts_legacy_rows_and_drains_to_zero() {
    let database = database();
    clear_seed_threads(&database);
    database
        .upsert_thread(
            "work@example.com",
            &[message("m1", "t1", "2026-01-01T00:00:00Z", "placeholder")],
        )
        .unwrap();
    database
        .connection()
        .unwrap()
        .execute(
            "UPDATE messages SET body_html = 'Legacy <b>html</b>', body_text = 'Legacy text',
                body_html_z = NULL, body_text_z = NULL
             WHERE id = 'm1'",
            [],
        )
        .unwrap();
    let converted = database.compress_next_body_batch(500).unwrap();
    assert_eq!(converted, 1);
    assert_eq!(database.compress_next_body_batch(500).unwrap(), 0);
    let detail = database.get_thread("work@example.com:t1").unwrap();
    assert_eq!(detail.messages[0].body_html, "Legacy <b>html</b>");
    assert_eq!(detail.messages[0].body_text, "Legacy text");
}

#[test]
fn checkpoint_on_exit_truncates_the_wal_so_the_next_open_skips_quick_check() {
    let temp = TempDbPath::new();
    let database = Database::open(&temp.path).unwrap();
    database
        .upsert_thread(
            "work@example.com",
            &[message("m1", "t1", "2026-01-01T00:00:00Z", "body")],
        )
        .unwrap();
    assert!(
        wal_sidecar_nonempty(&temp.path),
        "a write should leave frames in the WAL"
    );
    database.checkpoint_on_exit().unwrap();
    assert!(
        !wal_sidecar_nonempty(&temp.path),
        "an exit checkpoint must leave the WAL empty, or the next launch runs quick_check"
    );
    assert_eq!(
        database
            .get_thread("work@example.com:t1")
            .unwrap()
            .messages
            .len(),
        1
    );
}

#[test]
fn compress_next_metadata_batch_converts_legacy_rows_and_drains_to_zero() {
    let database = database();
    database
        .connection()
        .unwrap()
        .execute_batch(
            "INSERT INTO message_metadata(id, payload) VALUES ('a', '{\"id\":\"a\"}'), ('b', '{\"id\":\"b\"}');",
        )
        .unwrap();
    assert_eq!(database.compress_next_metadata_batch(1).unwrap(), 1);
    assert_eq!(database.compress_next_metadata_batch(10).unwrap(), 1);
    assert_eq!(database.compress_next_metadata_batch(10).unwrap(), 0);
    assert_eq!(
        database.message_metadata("a").unwrap().as_deref(),
        Some("{\"id\":\"a\"}")
    );
    assert_eq!(
        database.message_metadata("b").unwrap().as_deref(),
        Some("{\"id\":\"b\"}")
    );
}

#[test]
fn prune_orphaned_message_metadata_removes_payloads_whose_message_is_gone() {
    let database = database();
    database
        .upsert_thread(
            "work@example.com",
            &[
                message("m1", "t1", "2026-01-01T00:00:00Z", "body"),
                message("m2", "t1", "2026-01-02T00:00:00Z", "body"),
            ],
        )
        .unwrap();
    // A resync that no longer includes m2 replaces the thread's messages.
    database
        .upsert_thread(
            "work@example.com",
            &[message("m1", "t1", "2026-01-01T00:00:00Z", "body")],
        )
        .unwrap();
    database.put_message_metadata("never-synced", "{}").unwrap();
    assert_eq!(database.prune_orphaned_message_metadata().unwrap(), 2);
    assert!(database.message_metadata("m1").unwrap().is_some());
    assert!(database.message_metadata("m2").unwrap().is_none());
    assert_eq!(database.prune_orphaned_message_metadata().unwrap(), 0);
}

#[test]
fn prune_orphaned_message_metadata_batches_large_cleanups_and_prunes_action_logs() {
    let database = database();
    clear_seed_threads(&database);
    database
        .upsert_thread(
            "work@example.com",
            &[message("live-msg", "t1", "2026-01-01T00:00:00Z", "body")],
        )
        .unwrap();
    let orphan_count = ORPHAN_PRUNE_BATCH_SIZE + 25;
    database
        .with_transaction(|tx| {
            tx.execute(
                "INSERT INTO sender_rules(id, account_id, match_kind, match_value, action, created_at)
                 VALUES ('r1', 'work@example.com', 'address', 'a@example.com', 'mute', '2026-01-01T00:00:00Z')",
                [],
            )?;
            tx.execute(
                "INSERT INTO sender_rule_actions(account_id, message_id, rule_id, acted_at)
                 VALUES ('work@example.com', 'live-msg', 'r1', '2026-01-01T00:00:00Z')",
                [],
            )?;
            for i in 0..orphan_count {
                let id = format!("orphan-{i}");
                tx.execute(
                    "INSERT INTO message_metadata(id, payload) VALUES (?1, '{}')",
                    [&id],
                )?;
                tx.execute(
                    "INSERT INTO sender_rule_actions(account_id, message_id, rule_id, acted_at)
                     VALUES ('work@example.com', ?1, 'r1', '2026-01-01T00:00:00Z')",
                    [&id],
                )?;
            }
            Ok(())
        })
        .unwrap();

    assert_eq!(
        database.prune_orphaned_message_metadata().unwrap(),
        orphan_count
    );
    assert!(database.message_metadata("live-msg").unwrap().is_some());
    assert_eq!(database.prune_orphaned_message_metadata().unwrap(), 0);
    let remaining_actions: i64 = database
        .connection()
        .unwrap()
        .query_row("SELECT COUNT(*) FROM sender_rule_actions", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(remaining_actions, 1);
}

#[test]
fn prune_orphaned_message_metadata_skips_the_writer_lock_when_no_orphans_exist() {
    let temp = TempDbPath::new();
    let database = Database::open(&temp.path).unwrap();
    clear_seed_threads(&database);
    database
        .upsert_thread(
            "work@example.com",
            &[message("live-msg", "t1", "2026-01-01T00:00:00Z", "body")],
        )
        .unwrap();

    std::thread::scope(|scope| {
        let writer = database.connection().unwrap();
        let (finished, completion) = std::sync::mpsc::channel();
        let database = &database;
        let worker = scope.spawn(move || {
            let removed = database.prune_orphaned_message_metadata().unwrap();
            let _ = finished.send(removed);
        });
        let removed = completion
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("empty orphan prune should not wait on the writer lock");
        assert_eq!(removed, 0);
        drop(writer);
        worker.join().unwrap();
    });
}

#[test]
fn pre_migration_backup_creates_a_versioned_snapshot_and_prunes_old_ones() {
    let temp = TempDbPath::new();
    // Opening already takes its own v0000 snapshot (this schema starts
    // at version 0); use a version range well clear of that so this
    // test's own rotation assertion isn't affected by it.
    let database = Database::open(&temp.path).unwrap();
    let connection = database.connection().unwrap();

    for version in 100..105 {
        pre_migration_backup(&connection, &temp.path, version).unwrap();
    }
    drop(connection);

    assert_eq!(
        list_matching(&temp.dir, ".pre-migration-v").len(),
        PRE_MIGRATION_BACKUPS_KEPT,
        "only the most recent PRE_MIGRATION_BACKUPS_KEPT snapshots should survive"
    );
    assert!(
        !list_matching(&temp.dir, "pre-migration-v0104").is_empty(),
        "the highest injected version should be the one kept"
    );
}

#[test]
fn backup_and_checkpoint_do_not_wait_on_the_shared_connection() {
    let temp = TempDbPath::new();
    let database = std::sync::Arc::new(Database::open(&temp.path).unwrap());
    database
        .upsert_thread(
            "work@example.com",
            &[message("m1", "keep-me", "2026-01-01T00:00:00Z", "body")],
        )
        .unwrap();

    // Hold the shared connection the way a long sync batch or UI read
    // would, then run maintenance on another thread.
    let guard = database.connection().unwrap();
    let (sender, receiver) = std::sync::mpsc::channel();
    let maintenance_db = database.clone();
    std::thread::spawn(move || {
        let result = maintenance_db
            .checkpoint_wal()
            .and_then(|_| maintenance_db.create_periodic_backup());
        let _ = sender.send(result.map_err(|error| error.to_string()));
    });
    let outcome = receiver.recv_timeout(std::time::Duration::from_secs(10));
    drop(guard);

    outcome
        .expect("maintenance blocked on the shared connection mutex")
        .unwrap();
    assert_eq!(list_matching(&temp.dir, ".backup-").len(), 1);
}

#[test]
fn periodic_backup_round_trips_data_and_prunes_old_snapshots() {
    let temp = TempDbPath::new();
    let database = Database::open(&temp.path).unwrap();
    database
        .upsert_thread(
            "work@example.com",
            &[message("m1", "keep-me", "2026-01-01T00:00:00Z", "body")],
        )
        .unwrap();

    for _ in 0..(PERIODIC_BACKUPS_KEPT + 2) {
        database.create_periodic_backup().unwrap();
        // Keep consecutive snapshot filenames (timestamp-based) from
        // colliding within the same millisecond.
        std::thread::sleep(std::time::Duration::from_millis(2));
    }

    assert_eq!(
        list_matching(&temp.dir, ".backup-").len(),
        PERIODIC_BACKUPS_KEPT
    );

    let latest = latest_periodic_backup(&temp.path).unwrap();
    let restored_path = temp.dir.join("restored.sqlite");
    std::fs::copy(&latest, &restored_path).unwrap();
    let restored = Database::open(&restored_path).unwrap();
    let threads = restored.list_threads(Some("work@example.com")).unwrap();
    assert!(threads.iter().any(|t| t.id == "work@example.com:keep-me"));
}

use crate::db::recovery::wal_sidecar_nonempty;

/// Whether any file directly in `dir` contains `needle`.
fn files_containing(dir: &std::path::Path, needle: &[u8]) -> Vec<String> {
    let mut found: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|entry| entry.ok())
        .filter(|entry| {
            std::fs::read(entry.path())
                .is_ok_and(|bytes| bytes.windows(needle.len()).any(|window| window == needle))
        })
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    found.sort();
    found
}

#[test]
fn scrubbing_after_account_removal_leaves_its_mail_in_no_database_file_or_copy() {
    let temp = TempDbPath::new();
    let marker = format!("removed-mail-{}", Uuid::new_v4());
    let database = Database::open(&temp.path).unwrap();
    database.vacuum_to_incremental().unwrap();
    database.adopt_account("gone@example.com").unwrap();
    database.adopt_account("kept@example.com").unwrap();
    let mut removed = message("m1", "removed-thread", "2026-01-01T00:00:00Z", &marker);
    removed.subject = marker.clone();
    database
        .upsert_thread("gone@example.com", &[removed])
        .unwrap();
    database
        .upsert_thread(
            "kept@example.com",
            &[message(
                "m2",
                "kept-thread",
                "2026-01-01T00:00:00Z",
                "kept body",
            )],
        )
        .unwrap();
    // Every kind of whole-file copy kept beside the database holds the mail.
    database.create_periodic_backup().unwrap();
    let stem = temp
        .path
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    std::fs::copy(
        &temp.path,
        temp.dir.join(format!("{stem}.pre-migration-v0100.bak")),
    )
    .unwrap();
    std::fs::copy(
        &temp.path,
        temp.dir.join(format!("{stem}.corrupt-20260101T000000Z")),
    )
    .unwrap();
    std::fs::write(temp.dir.join("unrelated.txt"), b"not a database copy").unwrap();
    assert!(!files_containing(&temp.dir, marker.as_bytes()).is_empty());

    database.remove_account("gone@example.com").unwrap();
    database.scrub_deleted_data().unwrap();

    assert_eq!(
        files_containing(&temp.dir, marker.as_bytes()),
        Vec::<String>::new()
    );
    assert!(temp.dir.join("unrelated.txt").exists());
    assert!(list_matching(&temp.dir, ".pre-migration-v").is_empty());
    assert!(list_matching(&temp.dir, ".corrupt-").is_empty());
    // One fresh backup replaces the old ones, and still holds the other account.
    assert_eq!(list_matching(&temp.dir, ".backup-").len(), 1);
    let restored_path = temp.dir.join("restored.sqlite");
    std::fs::copy(latest_periodic_backup(&temp.path).unwrap(), &restored_path).unwrap();
    let restored = Database::open(&restored_path).unwrap();
    assert_eq!(
        restored
            .list_threads(Some("kept@example.com"))
            .unwrap()
            .len(),
        1
    );
}
