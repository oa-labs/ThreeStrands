use super::*;
use crate::db::test_support::{database, message};
use crate::models::{SearchThreadsRequest, ThreadMutation};

#[test]
fn spam_and_label_mutations_preserve_label_editing_semantics() {
    for (mutation, expected_labels, archived) in [
        (
            ThreadMutation::Spam {
                thread_id: "welcome".into(),
                value: true,
            },
            vec!["SPAM", "STARRED", "UNREAD", "work", "z"],
            true,
        ),
        (
            ThreadMutation::Spam {
                thread_id: "welcome".into(),
                value: false,
            },
            vec!["INBOX", "STARRED", "UNREAD", "work", "z"],
            false,
        ),
        (
            ThreadMutation::Label {
                thread_id: "welcome".into(),
                label_id: "work".into(),
                value: true,
            },
            vec!["INBOX", "SPAM", "STARRED", "UNREAD", "work", "z"],
            false,
        ),
        (
            ThreadMutation::Label {
                thread_id: "welcome".into(),
                label_id: "work".into(),
                value: false,
            },
            vec!["z", "INBOX", "SPAM", "UNREAD", "STARRED", "z"],
            false,
        ),
    ] {
        let database = database();
        database.connection().unwrap().execute(
            "UPDATE threads SET labels_json = ?1, archived = 0, unread = 0, starred = 0 WHERE id = 'welcome'",
            [r#"["z","INBOX","SPAM","UNREAD","STARRED","work","z"]"#],
        ).unwrap();

        database.mutate_thread(&mutation).unwrap();

        let thread = database.get_thread("welcome").unwrap().thread;
        assert_eq!(thread.labels, expected_labels, "{mutation:?}");
        assert_eq!(thread.archived, archived, "{mutation:?}");
        assert!(!thread.unread, "unrelated read state changed: {mutation:?}");
        assert!(
            !thread.starred,
            "unrelated star state changed: {mutation:?}"
        );
    }
}

#[test]
fn spam_and_label_mutations_reject_corrupt_labels_without_queueing() {
    for mutation in [
        ThreadMutation::Spam {
            thread_id: "welcome".into(),
            value: true,
        },
        ThreadMutation::Label {
            thread_id: "welcome".into(),
            label_id: "work".into(),
            value: true,
        },
    ] {
        let database = database();
        database
            .connection()
            .unwrap()
            .execute(
                "UPDATE threads SET labels_json = 'invalid json' WHERE id = 'welcome'",
                [],
            )
            .unwrap();

        let error = database.mutate_thread(&mutation).unwrap_err();

        assert!(matches!(error, DatabaseError::Serialization(_)), "{error}");
        let queued: i64 = database
            .connection()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM mutations", [], |row| row.get(0))
            .unwrap();
        assert_eq!(queued, 0);
    }
}

#[test]
fn batch_mutations_commit_together() {
    let database = database();
    database
        .mutate_threads(&[
            ThreadMutation::Star {
                thread_id: "welcome".into(),
                value: true,
            },
            ThreadMutation::Star {
                thread_id: "roadmap".into(),
                value: false,
            },
        ])
        .unwrap();
    let threads = database.list_threads(None).unwrap();
    assert!(
        threads
            .iter()
            .find(|thread| thread.id == "welcome")
            .unwrap()
            .starred
    );
    assert!(
        !threads
            .iter()
            .find(|thread| thread.id == "roadmap")
            .unwrap()
            .starred
    );
}

#[test]
fn a_failing_mutation_rolls_back_the_whole_batch() {
    let database = database();
    let starred = |database: &Database, id: &str| {
        database
            .list_threads(None)
            .unwrap()
            .into_iter()
            .find(|thread| thread.id == id)
            .unwrap()
            .starred
    };
    let queued = |database: &Database| -> i64 {
        database
            .connection()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM mutations", [], |row| row.get(0))
            .unwrap()
    };
    let welcome_before = starred(&database, "welcome");
    let roadmap_before = starred(&database, "roadmap");
    let queued_before = queued(&database);

    let error = database
        .mutate_threads(&[
            ThreadMutation::Star {
                thread_id: "welcome".into(),
                value: !welcome_before,
            },
            ThreadMutation::Star {
                thread_id: "roadmap".into(),
                value: !roadmap_before,
            },
            ThreadMutation::Spam {
                thread_id: "no-such-thread".into(),
                value: true,
            },
        ])
        .unwrap_err();

    assert!(
        matches!(error, DatabaseError::NotFound("Thread")),
        "{error}"
    );
    assert_eq!(error.to_string(), "Thread not found");
    assert_eq!(
        starred(&database, "welcome"),
        welcome_before,
        "an earlier mutation leaked out of the failed batch"
    );
    assert_eq!(
        starred(&database, "roadmap"),
        roadmap_before,
        "an earlier mutation leaked out of the failed batch"
    );
    assert_eq!(
        queued(&database),
        queued_before,
        "a failed batch must not queue provider mutations"
    );
}

#[test]
fn trashing_a_thread_hides_it_from_the_inbox_and_search() {
    let database = database();
    database
        .mutate_thread(&ThreadMutation::Trash {
            thread_id: "welcome".into(),
            value: true,
        })
        .unwrap();
    assert!(!database
        .list_threads(None)
        .unwrap()
        .iter()
        .any(|thread| thread.id == "welcome"));

    let hidden = database
        .search_threads(
            &SearchThreadsRequest {
                query: "keyboard".into(),
                limit: None,
                offset: None,
                include_archived: None,
            },
            None,
        )
        .unwrap();
    assert!(hidden.is_empty());

    // Searching all mail still leaves Trash out, as Gmail does...
    let all_mail = database
        .search_threads(
            &SearchThreadsRequest {
                query: "keyboard".into(),
                limit: None,
                offset: None,
                include_archived: Some(true),
            },
            None,
        )
        .unwrap();
    assert!(all_mail.is_empty());

    // ...until the query asks for it.
    let shown = database
        .search_threads(
            &SearchThreadsRequest {
                query: "keyboard in:trash".into(),
                limit: None,
                offset: None,
                include_archived: Some(true),
            },
            None,
        )
        .unwrap();
    assert!(shown[0].trashed);
}

#[test]
fn mutation_is_optimistic_and_durable() {
    let database = database();
    let mutation = ThreadMutation::Archive {
        thread_id: "welcome".into(),
        value: true,
    };
    database.mutate_thread(&mutation).unwrap();
    database.mutate_thread(&mutation).unwrap();
    assert!(!database
        .list_threads(None)
        .unwrap()
        .iter()
        .any(|thread| thread.id == "welcome"));
    assert_eq!(
        database.sync_status("default").unwrap().pending_mutations,
        1
    );
}

#[test]
fn claim_mutations_only_claims_the_given_accounts_mutations() {
    let database = database();
    database
        .upsert_thread(
            "work@example.com",
            &[message("m1", "t1", "2026-01-01T00:00:00Z", "body")],
        )
        .unwrap();
    database
        .upsert_thread(
            "personal@example.com",
            &[message("m2", "t2", "2026-01-01T00:00:00Z", "body")],
        )
        .unwrap();
    database
        .mutate_thread(&ThreadMutation::Star {
            thread_id: "work@example.com:t1".into(),
            value: true,
        })
        .unwrap();
    database
        .mutate_thread(&ThreadMutation::Star {
            thread_id: "personal@example.com:t2".into(),
            value: true,
        })
        .unwrap();

    let claimed = database.claim_mutations("work@example.com", 10).unwrap();
    assert_eq!(claimed.len(), 1);
    assert_eq!(claimed[0].provider_thread_id, "t1");
}

#[test]
fn claim_mutations_fails_rather_than_orphans_a_mutation_whose_thread_is_gone() {
    let database = database();
    database
        .upsert_thread(
            "work@example.com",
            &[message("m1", "t1", "2026-01-01T00:00:00Z", "body")],
        )
        .unwrap();
    database
        .mutate_thread(&ThreadMutation::Star {
            thread_id: "work@example.com:t1".into(),
            value: true,
        })
        .unwrap();
    // Simulate the thread row disappearing out from under a still-pending
    // mutation (e.g. the thread left Gmail entirely, or — historically —
    // a full resync wiped it).
    database
        .connection()
        .unwrap()
        .execute("DELETE FROM threads WHERE id = 'work@example.com:t1'", [])
        .unwrap();

    let claimed = database.claim_mutations("work@example.com", 10).unwrap();
    assert!(claimed.is_empty(), "orphaned mutation must not be claimed");

    let (state, error): (String, Option<String>) = database
        .connection()
        .unwrap()
        .query_row(
            "SELECT state, last_error FROM mutations WHERE account_id = 'work@example.com'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(state, "failed");
    assert!(error.unwrap().contains("no longer exists"));
}

#[test]
fn archive_trash_star_and_read_only_change_their_column() {
    // Flags are (archived, trashed, starred, unread). The labels sentinel
    // keeps its order and duplicate, proving these arms leave
    // `labels_json` untouched rather than recomputing it.
    for (mutation, preset, expected) in [
        (
            ThreadMutation::Archive {
                thread_id: "welcome".into(),
                value: true,
            },
            (false, false, true, true),
            (true, false, true, true),
        ),
        (
            ThreadMutation::Archive {
                thread_id: "welcome".into(),
                value: false,
            },
            (true, true, false, false),
            (false, true, false, false),
        ),
        (
            ThreadMutation::Trash {
                thread_id: "welcome".into(),
                value: true,
            },
            (false, false, true, true),
            (false, true, true, true),
        ),
        (
            ThreadMutation::Trash {
                thread_id: "welcome".into(),
                value: false,
            },
            (true, true, false, false),
            (true, false, false, false),
        ),
        (
            ThreadMutation::Star {
                thread_id: "welcome".into(),
                value: true,
            },
            (true, true, false, false),
            (true, true, true, false),
        ),
        (
            ThreadMutation::Star {
                thread_id: "welcome".into(),
                value: false,
            },
            (false, false, true, true),
            (false, false, false, true),
        ),
        (
            ThreadMutation::Read {
                thread_id: "welcome".into(),
                value: true,
            },
            (true, true, true, true),
            (true, true, true, false),
        ),
        (
            ThreadMutation::Read {
                thread_id: "welcome".into(),
                value: false,
            },
            (true, true, true, false),
            (true, true, true, true),
        ),
    ] {
        let database = database();
        database
            .connection()
            .unwrap()
            .execute(
                "UPDATE threads SET labels_json = ?1, archived = ?2, trashed = ?3, \
                 starred = ?4, unread = ?5 WHERE id = 'welcome'",
                rusqlite::params![
                    r#"["z","INBOX","z"]"#,
                    preset.0,
                    preset.1,
                    preset.2,
                    preset.3
                ],
            )
            .unwrap();

        database.mutate_thread(&mutation).unwrap();

        let thread = database.get_thread("welcome").unwrap().thread;
        assert_eq!(
            (
                thread.archived,
                thread.trashed,
                thread.starred,
                thread.unread
            ),
            expected,
            "{mutation:?}"
        );
        assert_eq!(
            thread.labels,
            vec!["z".to_string(), "INBOX".to_string(), "z".to_string()],
            "labels_json changed: {mutation:?}"
        );
    }
}

#[test]
fn read_mutation_clears_all_messages_but_marking_unread_only_marks_latest() {
    let message_unread = |database: &Database, id: &str| -> i64 {
        database
            .connection()
            .unwrap()
            .query_row("SELECT unread FROM messages WHERE id = ?1", [id], |row| {
                row.get(0)
            })
            .unwrap()
    };
    let add_older_message = |database: &Database| {
        database
            .connection()
            .unwrap()
            .execute(
                "INSERT INTO messages(id, thread_id, sender, recipients_json, sent_at, \
                 body_html, body_text, unread) \
                 VALUES('welcome-old', 'welcome', 'Old <hello@threestrands.local>', '[]', \
                 '2026-03-01T00:00:00Z', '', 'old', 1)",
                [],
            )
            .unwrap();
    };

    {
        let database = database();
        add_older_message(&database);
        database
            .mutate_thread(&ThreadMutation::Read {
                thread_id: "welcome".into(),
                value: true,
            })
            .unwrap();
        assert!(!database.get_thread("welcome").unwrap().thread.unread);
        assert_eq!(message_unread(&database, "welcome-message"), 0);
        assert_eq!(message_unread(&database, "welcome-old"), 0);
    }

    {
        let database = database();
        add_older_message(&database);
        database
            .connection()
            .unwrap()
            .execute("UPDATE threads SET unread = 0 WHERE id = 'welcome'", [])
            .unwrap();
        database
            .connection()
            .unwrap()
            .execute(
                "UPDATE messages SET unread = 0 WHERE thread_id = 'welcome'",
                [],
            )
            .unwrap();
        database
            .mutate_thread(&ThreadMutation::Read {
                thread_id: "welcome".into(),
                value: false,
            })
            .unwrap();
        assert!(database.get_thread("welcome").unwrap().thread.unread);
        assert_eq!(message_unread(&database, "welcome-message"), 1);
        assert_eq!(message_unread(&database, "welcome-old"), 0);
    }
}

#[test]
fn label_mutations_for_system_labels_update_their_flag_column() {
    // Flags are (archived, starred, unread); preset is the opposite of the
    // value the mutation should leave behind.
    for (label_id, value, initial_labels, preset, expected_flags, expected_labels) in [
        (
            "UNREAD",
            true,
            r#"["INBOX"]"#,
            (true, true, false),
            (true, true, true),
            vec!["INBOX".to_string(), "UNREAD".to_string()],
        ),
        (
            "UNREAD",
            false,
            r#"["INBOX","UNREAD"]"#,
            (true, true, true),
            (true, true, false),
            vec!["INBOX".to_string()],
        ),
        (
            "STARRED",
            true,
            r#"["INBOX"]"#,
            (true, false, true),
            (true, true, true),
            vec!["INBOX".to_string(), "STARRED".to_string()],
        ),
        (
            "STARRED",
            false,
            r#"["INBOX","STARRED"]"#,
            (true, true, true),
            (true, false, true),
            vec!["INBOX".to_string()],
        ),
        (
            "INBOX",
            true,
            r#"[]"#,
            (true, true, true),
            (false, true, true),
            vec!["INBOX".to_string()],
        ),
        (
            "INBOX",
            false,
            r#"["INBOX"]"#,
            (false, true, true),
            (true, true, true),
            vec![],
        ),
    ] {
        let database = database();
        database
            .connection()
            .unwrap()
            .execute(
                "UPDATE threads SET labels_json = ?1, archived = ?2, starred = ?3, \
                 unread = ?4 WHERE id = 'welcome'",
                rusqlite::params![initial_labels, preset.0, preset.1, preset.2],
            )
            .unwrap();

        database
            .mutate_thread(&ThreadMutation::Label {
                thread_id: "welcome".into(),
                label_id: label_id.into(),
                value,
            })
            .unwrap();

        let thread = database.get_thread("welcome").unwrap().thread;
        assert_eq!(
            (thread.archived, thread.starred, thread.unread),
            expected_flags,
            "label {label_id} value {value}"
        );
        assert_eq!(
            thread.labels, expected_labels,
            "label {label_id} value {value}"
        );
    }
}

#[test]
fn archive_supersedes_pending_opposite_archive_and_trash_or_spam_supersedes_unarchive() {
    // Archive(true) supersedes pending Archive(false).
    {
        let database = database();
        database
            .mutate_thread(&ThreadMutation::Archive {
                thread_id: "welcome".into(),
                value: false,
            })
            .unwrap();
        database
            .mutate_thread(&ThreadMutation::Archive {
                thread_id: "welcome".into(),
                value: true,
            })
            .unwrap();
        let claimed = database.claim_mutations("default", 10).unwrap();
        assert_eq!(claimed.len(), 1);
        assert!(matches!(
            claimed[0].mutation,
            ThreadMutation::Archive { value: true, .. }
        ));
    }

    // Archive(false) supersedes pending Archive(true).
    {
        let database = database();
        database
            .mutate_thread(&ThreadMutation::Archive {
                thread_id: "welcome".into(),
                value: true,
            })
            .unwrap();
        database
            .mutate_thread(&ThreadMutation::Archive {
                thread_id: "welcome".into(),
                value: false,
            })
            .unwrap();
        let claimed = database.claim_mutations("default", 10).unwrap();
        assert_eq!(claimed.len(), 1);
        assert!(matches!(
            claimed[0].mutation,
            ThreadMutation::Archive { value: false, .. }
        ));
    }

    // Trash(true) and Spam(true) supersede pending Archive(false).
    for superseding in [
        ThreadMutation::Trash {
            thread_id: "welcome".into(),
            value: true,
        },
        ThreadMutation::Spam {
            thread_id: "welcome".into(),
            value: true,
        },
    ] {
        let database = database();
        database
            .mutate_thread(&ThreadMutation::Archive {
                thread_id: "welcome".into(),
                value: false,
            })
            .unwrap();
        database.mutate_thread(&superseding).unwrap();
        let claimed = database.claim_mutations("default", 10).unwrap();
        assert_eq!(claimed.len(), 1, "{superseding:?}");
        assert_eq!(
            serde_json::to_value(&claimed[0].mutation).unwrap(),
            serde_json::to_value(&superseding).unwrap(),
            "{superseding:?}"
        );
    }

    // Duplicate identical mutations still dedup cleanly.
    {
        let database = database();
        let mutation = ThreadMutation::Archive {
            thread_id: "welcome".into(),
            value: true,
        };
        database.mutate_thread(&mutation).unwrap();
        database.mutate_thread(&mutation).unwrap();
        assert_eq!(database.claim_mutations("default", 10).unwrap().len(), 1);
    }
}

#[test]
fn release_unattempted_mutations_restores_pending_without_tainting_metadata() {
    let database = database();
    database
        .mutate_thread(&ThreadMutation::Star {
            thread_id: "welcome".into(),
            value: true,
        })
        .unwrap();
    let claimed = database.claim_mutations("default", 10).unwrap();
    assert_eq!(claimed.len(), 1);
    let id = claimed[0].id.clone();

    database
        .release_unattempted_mutations(std::slice::from_ref(&id))
        .unwrap();

    let (state, attempts, last_error, next_attempt_at): (
        String,
        i64,
        Option<String>,
        Option<String>,
    ) = database
        .connection()
        .unwrap()
        .query_row(
            "SELECT state, attempts, last_error, next_attempt_at FROM mutations WHERE id = ?1",
            [&id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    assert_eq!(state, "pending");
    assert_eq!(attempts, 0);
    assert_eq!(last_error, None);
    assert_eq!(next_attempt_at, None);
}
