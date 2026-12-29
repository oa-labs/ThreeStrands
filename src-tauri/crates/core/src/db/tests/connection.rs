use super::*;
use crate::db::test_support::database;
use rusqlite::OptionalExtension;

#[test]
fn database_combinators_keep_sqlite_errors_typed_and_roll_back() {
    let database = database();
    let error = database
        .with_connection(|connection| {
            connection
                .execute("SELECT missing_database_table", [])
                .map(|_| ())
                .map_err(DatabaseError::from)
        })
        .unwrap_err();
    assert!(matches!(error, DatabaseError::Sqlite(_)));

    let result: DbResult<()> = database.with_transaction(|transaction| {
        transaction
            .execute(
                "INSERT INTO compose_settings(key, value) VALUES ('rollback-test', 'value')",
                [],
            )
            .map_err(DatabaseError::from)?;
        Err(DatabaseError::invalid("test rollback"))
    });
    assert!(matches!(result, Err(DatabaseError::Validation(_))));
    let present: Option<String> = database
        .connection()
        .unwrap()
        .query_row(
            "SELECT value FROM compose_settings WHERE key='rollback-test'",
            [],
            |row| row.get(0),
        )
        .optional()
        .unwrap();
    assert_eq!(present, None);
}

#[test]
fn rejected_input_and_missing_records_keep_distinct_categories() {
    let database = database();
    let missing = database
        .update_split_inbox("no-such-split", "Renamed")
        .unwrap_err();
    assert!(
        matches!(missing, DatabaseError::NotFound("Split inbox")),
        "{missing}"
    );
    assert_eq!(missing.to_string(), "Split inbox not found");

    let rejected = database
        .update_split_inbox("no-such-split", "  ")
        .unwrap_err();
    assert!(
        matches!(rejected, DatabaseError::Validation(_)),
        "{rejected}"
    );
    assert_eq!(rejected.to_string(), "Split inbox name cannot be empty");

    // The frontend still receives the user-facing sentence, unprefixed.
    assert_eq!(String::from(rejected), "Split inbox name cannot be empty");
}

mod wal_readers {
    use super::*;
    use crate::db::recovery::insert_demo;
    use crate::db::test_support::{clear_seed_threads, TempDbPath};
    use crate::models::SearchThreadsRequest;
    use std::{sync::mpsc, thread, time::Duration};

    const READ_TIMEOUT: Duration = Duration::from_secs(5);

    #[test]
    fn mail_reads_finish_while_the_writer_holds_uncommitted_changes() {
        let path = TempDbPath::new();
        let database = Database::open(&path.path).unwrap();
        clear_seed_threads(&database);
        database
            .with_transaction(|tx| {
                for (id, participant) in [("elm", "Gardener"), ("fir", "Forester")] {
                    insert_demo(
                        tx,
                        id,
                        "Seedlings",
                        "Seedling inventory",
                        participant,
                        "2026-01-02T00:00:00Z",
                        true,
                        true,
                        "<p>Seedling inventory</p>",
                    )?;
                }
                Ok(())
            })
            .unwrap();
        let split = database
            .create_split_inbox("Forest", "pattern", "forester", "default")
            .unwrap();

        let search = |query: &str| SearchThreadsRequest {
            query: query.into(),
            limit: None,
            offset: None,
            include_archived: None,
        };
        thread::scope(|scope| {
            let mut writer = database.connection().unwrap();
            let tx = writer.transaction().unwrap();
            tx.execute_batch(
                "UPDATE threads SET archived = 1, unread = 0, starred = 0 WHERE id = 'elm';
                 UPDATE messages SET body_text = 'Revised inventory' WHERE id = 'elm-message';
                 UPDATE thread_search SET body = 'Revised inventory', snippet = 'Revised inventory'
                 WHERE thread_id = 'elm';",
            )
            .unwrap();

            let (finished, completion) = mpsc::channel();
            let database = &database;
            let split_id = &split.id;
            let reader = scope.spawn(move || {
                let inbox = database.list_threads_page(None, 0, 10).unwrap();
                assert_eq!(inbox.threads.len(), 1);
                assert_eq!(inbox.threads[0].id, "elm");
                assert_eq!(
                    database
                        .list_split_inbox_page(split_id, 0, 10)
                        .unwrap()
                        .threads[0]
                        .id,
                    "fir"
                );
                assert_eq!(
                    database.get_thread("elm").unwrap().messages[0].body_text,
                    "Seedling inventory"
                );
                assert!(database.get_reader_thread("elm").unwrap().messages[0].body_pending);
                assert_eq!(
                    database
                        .get_reader_message_body("elm", "elm-message")
                        .unwrap()
                        .body_text,
                    "Seedling inventory"
                );
                for query in ["seedling", "is:unread seedling"] {
                    let hits = database.search_threads(&search(query), None).unwrap();
                    assert_eq!(hits.len(), 2, "{query}");
                    assert!(hits.iter().any(|hit| hit.id == "elm"));
                }
                let counts = database.mailbox_unread_counts(None).unwrap();
                assert_eq!(counts.inbox, 1);
                assert_eq!(counts.splits.get(split_id), Some(&1));
                assert_eq!(counts.starred, 2);
                assert_eq!(database.count_unread_inbox().unwrap(), 2);
                assert_eq!(
                    database.list_account_inbox_counts().unwrap()["default"].unread,
                    2
                );
                let _ = finished.send(());
            });
            let completed_while_writing = completion.recv_timeout(READ_TIMEOUT);
            tx.commit().unwrap();
            drop(writer);
            reader.join().unwrap();
            completed_while_writing.expect("mail reads should finish before the writer commits");
        });

        assert!(database
            .list_threads_page(None, 0, 10)
            .unwrap()
            .threads
            .is_empty());
        assert_eq!(
            database
                .get_reader_message_body("elm", "elm-message")
                .unwrap()
                .body_text,
            "Revised inventory"
        );
        assert_eq!(database.mailbox_unread_counts(None).unwrap().inbox, 0);
        assert_eq!(database.count_unread_inbox().unwrap(), 1);
        let hits = database.search_threads(&search("seedling"), None).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, "fir");
    }

    #[test]
    fn readers_are_read_only_and_can_use_different_committed_snapshots() {
        let path = TempDbPath::new();
        let database = Database::open(&path.path).unwrap();
        let count = |connection: &Connection| -> DbResult<i64> {
            Ok(connection.query_row("SELECT COUNT(*) FROM threads", [], |row| row.get(0))?)
        };

        thread::scope(|scope| {
            database
                .with_read_snapshot(|first| {
                    assert!(first.is_readonly("main")?);
                    let journal_mode: String =
                        first.query_row("PRAGMA journal_mode", [], |row| row.get(0))?;
                    assert_eq!(journal_mode, "wal");
                    let error = first.execute("DELETE FROM threads", []).unwrap_err();
                    assert_eq!(
                        error.sqlite_error_code(),
                        Some(rusqlite::ErrorCode::ReadOnly)
                    );
                    let before = count(first)?;

                    let (finished, completion) = mpsc::channel();
                    let database = &database;
                    scope.spawn(move || {
                        database
                            .with_connection(|writer| {
                                writer.execute("DELETE FROM threads", [])?;
                                Ok(())
                            })
                            .unwrap();
                        let after = database.with_read_connection(count).unwrap();
                        let _ = finished.send(after);
                    });

                    assert_eq!(
                        completion.recv_timeout(READ_TIMEOUT).expect(
                            "writer and second reader should finish with a snapshot still open"
                        ),
                        0
                    );
                    assert!(before > 0);
                    assert_eq!(count(first)?, before);
                    Ok(())
                })
                .unwrap();
        });
        assert_eq!(database.with_read_connection(count).unwrap(), 0);
    }

    #[test]
    fn account_outbox_summary_and_idle_agent_reads_do_not_wait_on_the_writer() {
        let path = TempDbPath::new();
        let database = Database::open(&path.path).unwrap();
        database.adopt_account("you@example.com").unwrap();
        let mut draft = database
            .create_draft("new", None, "you@example.com", &[])
            .unwrap();
        draft.to = "jane@example.com".into();
        draft.body = "Pending note".into();
        let draft = database.save_draft(draft).unwrap();
        let outbox_item = database
            .queue(
                &draft.id,
                draft.revision,
                false,
                &[],
                None,
                std::path::Path::new("/unused"),
            )
            .unwrap();
        let open_draft = database
            .create_draft("new", None, "you@example.com", &[])
            .unwrap();

        thread::scope(|scope| {
            let writer = database.connection().unwrap();
            let (finished, completion) = mpsc::channel();
            let database = &database;
            let outbox_id = &outbox_item.id;
            let draft_id = &open_draft.id;
            let worker = scope.spawn(move || {
                assert!(!database.account_needs_reauth("you@example.com").unwrap());
                assert_eq!(
                    database
                        .account_sending_identities("you@example.com")
                        .unwrap()
                        .len(),
                    1
                );
                assert_eq!(database.outbox().unwrap().len(), 1);
                assert_eq!(database.due_outbox(i64::MAX).unwrap().len(), 1);
                assert!(!database.has_scheduled_sends().unwrap());
                assert!(!database.outbox_raw(outbox_id).unwrap().is_empty());
                assert_eq!(database.outbox_summaries().unwrap().len(), 1);
                assert_eq!(database.draft_summaries().unwrap()[0].id, *draft_id);
                database.enqueue_due_scheduled_inbox_agents(0).unwrap();
                assert!(database
                    .claim_inbox_agent_run("owner-1", 0)
                    .unwrap()
                    .is_none());
                let _ = finished.send(());
            });
            let completed = completion.recv_timeout(READ_TIMEOUT);
            drop(writer);
            worker.join().unwrap();
            completed
                .expect("read-only queries and idle agent polls should not wait on the writer");
        });
    }

    #[test]
    fn an_overdue_schedule_with_a_run_in_progress_does_not_wait_on_the_writer() {
        use crate::agents::{AgentId, UpdateInboxAgentConfig};

        let path = TempDbPath::new();
        let database = Database::open(&path.path).unwrap();
        database
            .update_inbox_agent_config(
                &UpdateInboxAgentConfig {
                    agent_id: AgentId::StaleReads,
                    enabled: true,
                    age_days: 7,
                    max_threads_per_run: 10,
                    include_starred: false,
                    account_id: None,
                    schedule_hours: Some(24),
                },
                0,
            )
            .unwrap();
        let now = 1_000_000;
        // The last finished run is long past the interval, but a run with a
        // live lease is still going, so enqueueing would add nothing.
        database
            .connection()
            .unwrap()
            .execute(
                "INSERT INTO inbox_agent_runs(id, agent_id, state, scanned_count, proposed_count, created_at, finished_at, lease_until)
                 VALUES ('old', 'stale_reads', 'completed', 0, 0, ?1, ?1, NULL),
                        ('live', 'stale_reads', 'running', 0, 0, ?2, NULL, ?3)",
                rusqlite::params![now - 48 * 3600, now - 60, now + 600],
            )
            .unwrap();

        thread::scope(|scope| {
            let writer = database.connection().unwrap();
            let (finished, completion) = mpsc::channel();
            let database = &database;
            let worker = scope.spawn(move || {
                database.enqueue_due_scheduled_inbox_agents(now).unwrap();
                let _ = finished.send(());
            });
            let completed = completion.recv_timeout(READ_TIMEOUT);
            drop(writer);
            worker.join().unwrap();
            completed
                .expect("a schedule whose run is already in progress should not take the writer");
        });
        let queued: i64 = database
            .with_read_connection(|connection| {
                Ok(connection.query_row(
                    "SELECT COUNT(*) FROM inbox_agent_runs WHERE state = 'queued'",
                    [],
                    |row| row.get(0),
                )?)
            })
            .unwrap();
        assert_eq!(queued, 0);
    }
}

mod template_copy {
    use super::*;

    fn snapshot(database: &Database) -> (Vec<String>, Vec<(String, String)>) {
        let connection = database.connection().unwrap();
        let pragmas = [
            "foreign_keys",
            "synchronous",
            "secure_delete",
            "busy_timeout",
            "wal_autocheckpoint",
            "journal_size_limit",
            "journal_mode",
            "user_version",
        ]
        .map(|name| {
            let value: rusqlite::types::Value = connection
                .query_row(&format!("PRAGMA {name}"), [], |row| row.get(0))
                .unwrap();
            format!("{name}={value:?}")
        })
        .to_vec();
        let mut statement = connection
            .prepare("SELECT name, sql FROM sqlite_master WHERE sql IS NOT NULL ORDER BY name")
            .unwrap();
        let schema = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        (pragmas, schema)
    }

    #[test]
    fn a_copy_matches_a_freshly_migrated_database() {
        let fresh = Database::open_memory_migrating();
        let copy = Database::open_memory();
        assert_eq!(snapshot(&copy), snapshot(&fresh));
        for database in [&fresh, &copy] {
            let connection = database.connection().unwrap();
            let folded: String = connection
                .query_row("SELECT fold_case('MiXed')", [], |row| row.get(0))
                .unwrap();
            assert_eq!(folded, "mixed");
        }
        let count = |database: &Database| -> i64 {
            database
                .connection()
                .unwrap()
                .query_row("SELECT count(*) FROM threads", [], |row| row.get(0))
                .unwrap()
        };
        assert_eq!(count(&copy), count(&fresh));
    }

    #[test]
    fn copies_do_not_share_changes() {
        let first = Database::open_memory();
        let second = Database::open_memory();
        let before: i64 = second
            .connection()
            .unwrap()
            .query_row("SELECT count(*) FROM threads", [], |row| row.get(0))
            .unwrap();
        first
            .connection()
            .unwrap()
            .execute("DELETE FROM threads", [])
            .unwrap();
        let after: i64 = second
            .connection()
            .unwrap()
            .query_row("SELECT count(*) FROM threads", [], |row| row.get(0))
            .unwrap();
        assert_eq!(after, before);
        assert!(Database::open_memory().connection().is_ok());
    }
}
