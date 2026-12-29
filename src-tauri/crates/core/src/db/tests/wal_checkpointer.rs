use super::lock_diagnostics::Thresholds;
use super::test_support::TempDbPath;
use super::wal_checkpointer::{CheckpointSettings, Checkpointer};
use super::*;
use crate::ai::test_support::capture_logs;
use std::{
    sync::{atomic::Ordering, mpsc, Arc},
    time::{Duration, Instant},
};

/// Settings whose thread never runs a second round on its own, so a test
/// drives rounds itself.
fn manual_settings() -> CheckpointSettings {
    CheckpointSettings {
        interval: Duration::from_secs(3600),
        high_water_bytes: 8 * 4096,
        stuck_rounds: 2,
        warning_interval: Duration::from_secs(3600),
    }
}

fn open(path: &TempDbPath, settings: CheckpointSettings) -> Database {
    let database =
        Database::open_with_settings(&path.path, Thresholds::default(), settings).unwrap();
    // Let the thread's first round finish, so it cannot race a test's own rounds.
    let rounds = database.checkpointer.as_ref().unwrap().rounds();
    let started = Instant::now();
    while rounds.load(Ordering::SeqCst) < 1 {
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "no first round"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    database
}

fn write_rows(database: &Database, count: usize) {
    for _ in 0..count {
        database
            .with_transaction(|transaction| {
                transaction.execute(
                    "INSERT INTO scratch (payload) VALUES (randomblob(2000))",
                    [],
                )?;
                Ok(())
            })
            .unwrap();
    }
}

fn create_scratch(database: &Database) {
    database
        .with_connection(|connection| {
            connection.execute_batch(
                "CREATE TABLE scratch (id INTEGER PRIMARY KEY, payload BLOB NOT NULL);",
            )?;
            Ok(())
        })
        .unwrap();
}

#[test]
fn the_writer_connection_only_checkpoints_automatically_as_a_backstop() {
    let path = TempDbPath::new();
    let database = open(&path, manual_settings());
    let value: i64 = database
        .connection()
        .unwrap()
        .query_row("PRAGMA wal_autocheckpoint", [], |row| row.get(0))
        .unwrap();
    assert_eq!(value, super::wal_checkpointer::BACKSTOP_CHECKPOINT_PAGES);
    let page_size: i64 = database
        .connection()
        .unwrap()
        .query_row("PRAGMA page_size", [], |row| row.get(0))
        .unwrap();
    assert_eq!(
        (value * page_size) as u64,
        super::wal_checkpointer::WAL_HIGH_WATER_BYTES,
        "the backstop sits at the high-water mark"
    );
    // Below the backstop the WAL keeps growing past SQLite's old 1000-frame
    // default until the checkpointer copies it back.
    create_scratch(&database);
    write_rows(&database, 1500);
    let wal_len = std::fs::metadata(path.path.with_extension("sqlite-wal"))
        .unwrap()
        .len();
    assert!(wal_len > 1000 * 4096, "WAL is {wal_len} bytes");
}

#[test]
fn the_backstop_bounds_the_wal_during_a_burst_the_thread_cannot_keep_up_with() {
    let path = TempDbPath::new();
    // The thread runs only its first round, so the backstop alone acts.
    let database = open(&path, manual_settings());
    create_scratch(&database);
    let backstop = super::wal_checkpointer::BACKSTOP_CHECKPOINT_PAGES as u64;
    let frame_bytes = 4096 + 24;
    let mut largest = 0;
    // Overflow-page rows write several frames per commit; write well past
    // one backstop's worth of frames.
    for _ in 0..(backstop as usize * 2 / 4) {
        database
            .with_transaction(|transaction| {
                transaction.execute(
                    "INSERT INTO scratch (payload) VALUES (randomblob(16000))",
                    [],
                )?;
                Ok(())
            })
            .unwrap();
        largest = largest.max(
            std::fs::metadata(path.path.with_extension("sqlite-wal"))
                .unwrap()
                .len(),
        );
    }
    assert!(
        largest > 1000 * frame_bytes,
        "the burst never grew the WAL past the old default: {largest} bytes"
    );
    assert!(
        largest <= (backstop + 64) * frame_bytes,
        "the backstop let the WAL grow to {largest} bytes"
    );
}

#[test]
fn the_checkpointer_catches_up_and_the_wal_is_reused_from_the_start() {
    let path = TempDbPath::new();
    let database = open(&path, manual_settings());
    create_scratch(&database);
    let mut checkpointer = Checkpointer::new(&path.path, manual_settings());

    write_rows(&database, 300);
    let outcome = checkpointer.run_round().unwrap();
    assert!(outcome.log_frames >= 300, "{outcome:?}");
    assert_eq!(outcome.checkpointed_frames, outcome.log_frames);

    // The next write transaction restarts the log at the beginning of the file
    // instead of appending to the 300+ frames already copied.
    write_rows(&database, 1);
    let outcome = checkpointer.run_round().unwrap();
    assert!(outcome.log_frames < 20, "{outcome:?}");
    assert_eq!(outcome.checkpointed_frames, outcome.log_frames);
}

#[test]
fn the_background_thread_checkpoints_under_sustained_writes() {
    let path = TempDbPath::new();
    let database = open(
        &path,
        CheckpointSettings {
            interval: Duration::from_millis(5),
            ..manual_settings()
        },
    );
    let rounds = database.checkpointer.as_ref().unwrap().rounds();
    let wait_for_rounds = |count: u64| {
        let target = rounds.load(Ordering::SeqCst) + count;
        let started = Instant::now();
        while rounds.load(Ordering::SeqCst) < target {
            assert!(started.elapsed() < Duration::from_secs(10), "no rounds ran");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    let main_len = || std::fs::metadata(&path.path).unwrap().len();
    create_scratch(&database);
    wait_for_rounds(2);
    let before = main_len();
    write_rows(&database, 300);
    wait_for_rounds(3);
    // The writer connection never checkpoints, so only the thread can have
    // copied the 300 rows (about 600 KB) into the database file.
    let copied = main_len() - before;
    assert!(copied >= 300 * 2000, "{copied} bytes reached the main file");
}

#[test]
fn a_checkpoint_round_does_not_wait_for_the_writer_lock() {
    let path = TempDbPath::new();
    let database = Arc::new(open(
        &path,
        CheckpointSettings {
            interval: Duration::from_millis(5),
            ..manual_settings()
        },
    ));
    create_scratch(&database);
    write_rows(&database, 20);
    let rounds = database.checkpointer.as_ref().unwrap().rounds();

    let (acquired, acquired_rx) = mpsc::channel();
    let (release, release_rx) = mpsc::channel();
    let holder = {
        let database = Arc::clone(&database);
        std::thread::spawn(move || database.test_hold_writer(acquired, release_rx))
    };
    acquired_rx.recv().unwrap();
    let before = rounds.load(Ordering::SeqCst);
    let started = Instant::now();
    while rounds.load(Ordering::SeqCst) < before + 3 {
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "the checkpointer stalled behind the writer lock"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    release.send(()).unwrap();
    holder.join().unwrap();
    write_rows(&database, 1);
}

#[test]
fn a_reader_pinning_a_snapshot_logs_one_warning_and_blocks_nothing() {
    let path = TempDbPath::new();
    let database = Arc::new(open(&path, manual_settings()));
    create_scratch(&database);
    let mut checkpointer = Checkpointer::new(&path.path, manual_settings());

    let (pinned, pinned_rx) = mpsc::channel();
    let (release, release_rx) = mpsc::channel::<()>();
    let reader = {
        let database = Arc::clone(&database);
        std::thread::spawn(move || {
            database
                .with_read_snapshot(|connection| {
                    connection
                        .query_row("SELECT COUNT(*) FROM scratch", [], |r| r.get::<_, i64>(0))?;
                    let _ = pinned.send(());
                    let _ = release_rx.recv();
                    Ok(())
                })
                .unwrap()
        })
    };
    pinned_rx.recv().unwrap();

    let lines = capture_logs(|| {
        for _ in 0..5 {
            write_rows(&database, 10);
            let outcome = checkpointer.run_round().unwrap();
            assert!(outcome.checkpointed_frames < outcome.log_frames);
        }
    });
    let warnings: Vec<_> = lines.iter().filter(|line| line.contains("WAL")).collect();
    assert_eq!(warnings.len(), 1, "{lines:?}");
    assert!(warnings[0].contains("rounds"), "{}", warnings[0]);

    release.send(()).unwrap();
    reader.join().unwrap();
    // Once the reader lets go the checkpointer catches up and stops counting.
    let outcome = checkpointer.run_round().unwrap();
    assert_eq!(outcome.checkpointed_frames, outcome.log_frames);
}

#[test]
fn the_checkpointer_thread_stops_when_the_database_drops() {
    let path = TempDbPath::new();
    let database = open(
        &path,
        CheckpointSettings {
            interval: Duration::from_millis(5),
            ..manual_settings()
        },
    );
    let rounds = database.checkpointer.as_ref().unwrap().rounds();
    let started = Instant::now();
    while rounds.load(Ordering::SeqCst) < 3 {
        assert!(started.elapsed() < Duration::from_secs(10), "no rounds ran");
        std::thread::sleep(Duration::from_millis(5));
    }
    drop(database);
    let after_drop = rounds.load(Ordering::SeqCst);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(rounds.load(Ordering::SeqCst), after_drop);
}

#[test]
fn the_first_round_checkpoints_what_startup_left_in_the_wal() {
    let path = TempDbPath::new();
    {
        let database = open(&path, manual_settings());
        create_scratch(&database);
        write_rows(&database, 50);
    }
    let database = open(&path, manual_settings());
    let rounds = database.checkpointer.as_ref().unwrap().rounds();
    let started = Instant::now();
    while rounds.load(Ordering::SeqCst) < 1 {
        assert!(started.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut checkpointer = Checkpointer::new(&path.path, manual_settings());
    let outcome = checkpointer.run_round().unwrap();
    assert_eq!(outcome.checkpointed_frames, outcome.log_frames);
}

#[test]
fn an_explicit_truncate_never_meets_a_background_round() {
    let path = TempDbPath::new();
    // Rounds back to back, so an unguarded TRUNCATE would keep meeting one.
    let database = open(
        &path,
        CheckpointSettings {
            interval: Duration::from_millis(1),
            ..manual_settings()
        },
    );
    create_scratch(&database);
    for attempt in 0..50 {
        write_rows(&database, 5);
        database.checkpoint_wal().unwrap();
        let wal_len = std::fs::metadata(path.path.with_extension("sqlite-wal"))
            .unwrap()
            .len();
        assert_eq!(wal_len, 0, "attempt {attempt} left {wal_len} WAL bytes");
    }
}

#[test]
fn a_truncate_that_cannot_finish_is_an_error_not_a_quiet_success() {
    let path = TempDbPath::new();
    let database = open(&path, manual_settings());
    create_scratch(&database);
    write_rows(&database, 5);
    // A reader pins its snapshot, then more frames land after it.
    let reader = rusqlite::Connection::open(&path.path).unwrap();
    reader.execute_batch("BEGIN").unwrap();
    let _: i64 = reader
        .query_row("SELECT count(*) FROM scratch", [], |row| row.get(0))
        .unwrap();
    write_rows(&database, 5);

    let maintenance = rusqlite::Connection::open(&path.path).unwrap();
    maintenance.busy_timeout(Duration::from_millis(20)).unwrap();
    assert!(super::maintenance::truncate_wal(&maintenance).is_err());

    reader.execute_batch("COMMIT").unwrap();
    super::maintenance::truncate_wal(&maintenance).unwrap();
}
