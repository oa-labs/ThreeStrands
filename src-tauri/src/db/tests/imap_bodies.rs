use super::*;
use crate::db::test_support::TempDbPath;
use std::{
    sync::{mpsc, Arc},
    thread,
    time::Duration,
};

const ACCOUNT: &str = "fixture@example.com";
const OTHER_ACCOUNT: &str = "separate@example.com";

fn cache(database: &Arc<Database>, account: &str) -> BodyCache {
    BodyCache::new(ImapStateStore::new(database.clone(), account))
}

fn persist_legacy_bodies(path: &Path) {
    // The previous schema with the original body table and two accounts
    // sharing a message key.
    let database = Database::open(path).unwrap();
    database
        .connection()
        .unwrap()
        .execute_batch(
            "PRAGMA user_version = 138;
             CREATE TABLE imap_bodies (
                 account_id TEXT NOT NULL, message_id TEXT NOT NULL, raw BLOB NOT NULL,
                 size INTEGER NOT NULL, fetched_at INTEGER NOT NULL, PRIMARY KEY(account_id, message_id)
             );
             INSERT INTO imap_bodies VALUES ('fixture@example.com', 'same-id', X'FF000A', 3, 42);
             INSERT INTO imap_bodies VALUES ('separate@example.com', 'same-id', X'616263', 3, 43);",
        )
        .unwrap();
}

#[test]
fn legacy_bodies_move_with_their_bytes_scope_and_fetch_time_and_reopen() {
    let path = TempDbPath::new();
    persist_legacy_bodies(&path.path);
    for _ in 0..2 {
        let database = Arc::new(Database::open(&path.path).unwrap());
        let primary = database.connection().unwrap();
        let has_legacy: bool = primary
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='imap_bodies')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(!has_legacy);
        let version: i64 = primary
            .pragma_query_value(None, "user_version", |row| row.get(0))
            .unwrap();
        assert_eq!(version, crate::schema::LATEST_VERSION);
        drop(primary);
        for (account, raw, fetched_at) in
            [(ACCOUNT, b"\xff\x00\n", 42), (OTHER_ACCOUNT, b"abc", 43)]
        {
            assert_eq!(
                cache(&database, account).get("same-id").unwrap(),
                Some(CachedBody {
                    raw: raw.to_vec(),
                    size: 3,
                    fetched_at
                }),
            );
        }
    }
}

#[test]
fn failed_copy_keeps_the_primary_source_and_retries() {
    let path = TempDbPath::new();
    persist_legacy_bodies(&path.path);
    let destination = ImapBodyStore::open(&path.path).unwrap();
    destination
        .connection()
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER reject_copy BEFORE INSERT ON bodies
         WHEN NEW.account_id='separate@example.com'
         BEGIN SELECT RAISE(ABORT,'test migration failure'); END;",
        )
        .unwrap();
    assert!(Database::open(&path.path).is_err());

    let primary = Connection::open(&path.path).unwrap();
    let version: i64 = primary
        .pragma_query_value(None, "user_version", |row| row.get(0))
        .unwrap();
    assert_eq!(version, 138);
    let rows: i64 = primary
        .query_row("SELECT COUNT(*) FROM imap_bodies", [], |row| row.get(0))
        .unwrap();
    assert_eq!(rows, 2);
    drop(primary);

    let connection = destination.connection().unwrap();
    let copied: i64 = connection
        .query_row("SELECT COUNT(*) FROM bodies", [], |row| row.get(0))
        .unwrap();
    assert_eq!(copied, 0);
    connection
        .execute_batch("DROP TRIGGER reject_copy;")
        .unwrap();
    drop(connection);
    // Simulate a durable cache commit from an earlier attempt before the
    // primary migration finished. A newer copy must survive the retry.
    destination
        .put(ACCOUNT, "same-id", b"already copied", 99)
        .unwrap();
    drop(destination);

    let database = Arc::new(Database::open(&path.path).unwrap());
    assert_eq!(
        cache(&database, ACCOUNT)
            .get("same-id")
            .unwrap()
            .unwrap()
            .fetched_at,
        99
    );
    assert_eq!(
        cache(&database, OTHER_ACCOUNT)
            .get("same-id")
            .unwrap()
            .unwrap()
            .raw,
        b"abc"
    );
}

#[test]
fn multi_megabyte_cache_io_finishes_while_the_primary_writer_is_locked() {
    let path = TempDbPath::new();
    let database = Arc::new(Database::open(&path.path).unwrap());
    database.checkpoint_wal().unwrap();
    let primary_size = std::fs::metadata(&path.path).unwrap().len();
    let cache = cache(&database, ACCOUNT);
    let raw = vec![b'x'; 5 * 1024 * 1024];
    thread::scope(|scope| {
        let mut primary = database.connection().unwrap();
        let transaction = primary
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .unwrap();
        let (done, finished) = mpsc::channel();
        let reader = scope.spawn(move || {
            cache.put("large", &raw, 123).unwrap();
            assert!(cache.contains("large").unwrap());
            assert_eq!(cache.get("large").unwrap().unwrap().raw, raw);
            let _ = done.send(());
        });
        let result = finished.recv_timeout(Duration::from_secs(10));
        transaction.rollback().unwrap();
        drop(primary);
        reader.join().unwrap();
        result.expect("raw cache operations should finish without the primary writer");
    });
    assert_eq!(std::fs::metadata(&path.path).unwrap().len(), primary_size);
    assert!(!super::super::recovery::wal_sidecar_nonempty(&path.path));
}

#[test]
fn a_corrupt_cache_is_rebuilt_without_replacing_the_primary_database() {
    let path = TempDbPath::new();
    let database = Arc::new(Database::open(&path.path).unwrap());
    database.adopt_account(ACCOUNT).unwrap();
    cache(&database, ACCOUNT)
        .put("m", b"cached body", 1)
        .unwrap();
    drop(database);
    std::fs::write(sidecar_path(&path.path, CACHE_SUFFIX), b"bad cache").unwrap();

    let database = Arc::new(Database::open(&path.path).unwrap());
    assert!(database.get_account(ACCOUNT).unwrap().is_some());
    let cache = cache(&database, ACCOUNT);
    assert!(!cache.contains("m").unwrap());
    cache.put("m", b"refetched", 2).unwrap();
    assert_eq!(cache.get("m").unwrap().unwrap().raw, b"refetched");
}

#[test]
fn cached_message_ids_reads_only_requested_keys_for_one_account() {
    let database = Arc::new(Database::open_memory());
    let primary = cache(&database, ACCOUNT);
    primary.put("same", b"one", 1).unwrap();
    primary.put("second", b"two", 2).unwrap();
    cache(&database, OTHER_ACCOUNT)
        .put("same", b"other", 3)
        .unwrap();

    let found = primary
        .cached_message_ids(&["same".into(), "missing".into()])
        .unwrap();
    assert_eq!(found, std::collections::HashSet::from(["same".to_string()]));
    assert!(primary.cached_message_ids(&[]).unwrap().is_empty());
}

#[test]
fn put_batch_commits_and_updates_entries_within_one_account() {
    let database = Arc::new(Database::open_memory());
    let primary = cache(&database, ACCOUNT);
    let other = cache(&database, OTHER_ACCOUNT);

    primary.put_batch(&[]).unwrap();
    other.put("m1", b"other-account", 1).unwrap();

    primary
        .put_batch(&[("m1", b"first", 10), ("m2", b"second-body", 11)])
        .unwrap();
    assert_eq!(
        primary.get("m1").unwrap(),
        Some(CachedBody {
            raw: b"first".to_vec(),
            size: 5,
            fetched_at: 10,
        })
    );
    assert_eq!(
        primary.get("m2").unwrap(),
        Some(CachedBody {
            raw: b"second-body".to_vec(),
            size: 11,
            fetched_at: 11,
        })
    );
    assert_eq!(
        other.get("m1").unwrap().unwrap().raw,
        b"other-account",
        "put_batch must remain account-scoped"
    );

    primary.put_batch(&[("m1", b"updated", 20)]).unwrap();
    assert_eq!(
        primary.get("m1").unwrap(),
        Some(CachedBody {
            raw: b"updated".to_vec(),
            size: 7,
            fetched_at: 20,
        })
    );
}
