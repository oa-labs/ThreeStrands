use super::lock_diagnostics::Thresholds;
use super::test_support::{database_with_lock_thresholds, TempDbPath};
use super::*;
use crate::ai::test_support::capture_logs;
use std::{
    sync::{mpsc, Arc},
    time::{Duration, Instant},
};

fn short_thresholds() -> Thresholds {
    Thresholds {
        slow: Duration::from_millis(20),
        stuck: Duration::from_secs(1),
        interval: Duration::from_secs(5),
    }
}

#[test]
fn a_slow_hold_is_logged_with_the_callers_location() {
    let database = database_with_lock_thresholds(short_thresholds());
    let lines = capture_logs(|| {
        // The location is this call site, not the `with_connection` helper.
        database
            .with_connection(|_| {
                std::thread::sleep(Duration::from_millis(60));
                Ok(())
            })
            .unwrap();
    });
    let line = lines
        .iter()
        .find(|line| line.contains("writer connection held for"))
        .unwrap_or_else(|| panic!("no hold warning in {lines:?}"));
    let line = line.replace('\\', "/");
    assert!(line.contains("db/tests/lock_diagnostics.rs"), "{line}");
    assert!(!line.contains("src/db.rs"), "{line}");
}

#[test]
fn a_fast_hold_is_not_logged() {
    let database = database_with_lock_thresholds(Thresholds {
        slow: Duration::from_secs(30),
        ..short_thresholds()
    });
    let lines = capture_logs(|| {
        database.with_connection(|_| Ok(())).unwrap();
        database.with_transaction(|_| Ok(())).unwrap();
    });
    assert!(lines.is_empty(), "{lines:?}");
}

#[test]
fn a_slow_wait_is_logged_for_the_waiting_caller() {
    let database = Arc::new(database_with_lock_thresholds(short_thresholds()));
    let (acquired, acquired_rx) = mpsc::channel();
    let (release, release_rx) = mpsc::channel();
    let holder = {
        let database = Arc::clone(&database);
        std::thread::spawn(move || database.test_hold_writer(acquired, release_rx))
    };
    acquired_rx.recv().unwrap();
    let releaser = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(80));
        release.send(()).unwrap();
    });
    let lines = capture_logs(|| {
        database.with_transaction(|_| Ok(())).unwrap();
    });
    holder.join().unwrap();
    releaser.join().unwrap();
    let line = lines
        .iter()
        .find(|line| line.contains("writer lock wait of"))
        .unwrap_or_else(|| panic!("no wait warning in {lines:?}"));
    let line = line.replace('\\', "/");
    assert!(line.contains("db/tests/lock_diagnostics.rs"), "{line}");
}

#[test]
fn the_watchdog_names_a_long_held_writer_and_who_waits_behind_it() {
    let database = Arc::new(database_with_lock_thresholds(short_thresholds()));
    let (acquired, acquired_rx) = mpsc::channel();
    let (release, release_rx) = mpsc::channel();
    let holder = {
        let database = Arc::clone(&database);
        std::thread::Builder::new()
            .name("test-writer-holder".into())
            .spawn(move || database.test_hold_writer(acquired, release_rx))
            .unwrap()
    };
    acquired_rx.recv().unwrap();
    let waiter = {
        let database = Arc::clone(&database);
        std::thread::spawn(move || database.with_connection(|_| Ok(())).unwrap())
    };

    // Wait for the waiter to queue behind the writer. Each poll looks ten
    // seconds further ahead, so it is always past the report interval.
    let base = Instant::now();
    let mut ahead = 60;
    let (reported_at, lines) = loop {
        let at = base + Duration::from_secs(ahead);
        let lines = database.locks.stuck_reports(at);
        if lines.iter().any(|line| line.contains("1 callers waiting")) {
            break (at, lines);
        }
        assert!(base.elapsed() < Duration::from_secs(10), "{lines:?}");
        ahead += 10;
        std::thread::sleep(Duration::from_millis(5));
    };
    let line = &lines[0];
    assert!(line.contains("writer connection held for"), "{line}");
    assert!(line.contains("test-writer-holder"), "{line}");
    assert!(
        line.contains("lock_diagnostics.rs"),
        "holder and waiter: {line}"
    );

    // The same holder is not reported again within the interval, but is once
    // the interval has passed.
    assert!(database
        .locks
        .stuck_reports(reported_at + Duration::from_secs(1))
        .is_empty());
    assert_eq!(
        database
            .locks
            .stuck_reports(reported_at + Duration::from_secs(5))
            .len(),
        1
    );

    release.send(()).unwrap();
    holder.join().unwrap();
    waiter.join().unwrap();
    assert!(database
        .locks
        .stuck_reports(Instant::now() + Duration::from_secs(600))
        .is_empty());
}

#[test]
fn a_connection_held_below_the_stuck_threshold_is_not_reported() {
    let database = Arc::new(database_with_lock_thresholds(short_thresholds()));
    let (acquired, acquired_rx) = mpsc::channel();
    let (release, release_rx) = mpsc::channel();
    let holder = {
        let database = Arc::clone(&database);
        std::thread::spawn(move || database.test_hold_writer(acquired, release_rx))
    };
    acquired_rx.recv().unwrap();
    assert!(database.locks.stuck_reports(Instant::now()).is_empty());
    release.send(()).unwrap();
    holder.join().unwrap();
}

#[test]
fn a_file_database_runs_a_watchdog_that_repeats_and_stops_on_drop() {
    let path = TempDbPath::new();
    let database = Arc::new(
        Database::open_with_lock_thresholds(
            &path.path,
            Thresholds {
                slow: Duration::from_secs(30),
                stuck: Duration::from_millis(10),
                interval: Duration::from_millis(20),
            },
        )
        .unwrap(),
    );
    let (acquired, acquired_rx) = mpsc::channel();
    let (release, release_rx) = mpsc::channel();
    let holder = {
        let database = Arc::clone(&database);
        std::thread::spawn(move || database.test_hold_writer(acquired, release_rx))
    };
    acquired_rx.recv().unwrap();
    let started = Instant::now();
    while database.locks.reports_emitted() < 2 {
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "the watchdog did not repeat its report"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    release.send(()).unwrap();
    holder.join().unwrap();

    let locks = database.locks.clone();
    let reports = locks.reports_emitted();
    drop(database);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(
        locks.reports_emitted(),
        reports,
        "the watchdog stopped with the database"
    );
}

#[test]
fn the_watchdog_reports_a_long_held_reader_lease() {
    let path = TempDbPath::new();
    let database = Arc::new(
        Database::open_with_lock_thresholds(
            &path.path,
            Thresholds {
                slow: Duration::from_secs(30),
                stuck: Duration::from_secs(1),
                interval: Duration::from_secs(3600),
            },
        )
        .unwrap(),
    );
    let (acquired, acquired_rx) = mpsc::channel();
    let (release, release_rx) = mpsc::channel::<()>();
    let holder = {
        let database = Arc::clone(&database);
        std::thread::spawn(move || {
            database
                .with_read_connection(|_| {
                    let _ = acquired.send(());
                    let _ = release_rx.recv();
                    Ok(())
                })
                .unwrap()
        })
    };
    acquired_rx.recv().unwrap();
    let lines = database
        .locks
        .stuck_reports(Instant::now() + Duration::from_secs(30));
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(
        lines[0].contains("reader connection held for"),
        "{}",
        lines[0]
    );
    assert!(lines[0].contains("lock_diagnostics.rs"), "{}", lines[0]);
    release.send(()).unwrap();
    holder.join().unwrap();
    assert_eq!(database.locks.held_count(), 0);
}
