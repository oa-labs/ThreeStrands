use super::*;

// An in-memory database so the store's SQL actually runs (no sandbox FS).
fn store() -> ImapStateStore {
    let database = Arc::new(Database::open_memory());
    ImapStateStore::new(database, "me@example.com")
}

#[test]
fn native_label_capabilities_survive_reopen_are_scoped_and_never_downgrade_to_folder_deletion() {
    let temp = crate::db::test_support::TempDbPath::new();
    {
        let database = Arc::new(Database::open(&temp.path).unwrap());
        let mine = ImapStateStore::new(database.clone(), "me@example.com");
        mine.set_native_labels(true).unwrap();
        ImapStateStore::new(database, "other@example.com")
            .set_native_labels(false)
            .unwrap();
    }
    let database = Arc::new(Database::open(&temp.path).unwrap());
    let mine = ImapStateStore::new(database.clone(), "me@example.com");
    let other = ImapStateStore::new(database.clone(), "other@example.com");
    assert!(mine.native_labels().unwrap());
    assert!(mine.uses_native_labels().unwrap());
    assert!(!other.uses_native_labels().unwrap());
    mine.set_native_labels(false).unwrap();
    assert!(!mine.native_labels().unwrap());
    assert!(mine.uses_native_labels().unwrap());
    mine.set_native_labels(true).unwrap();
    assert!(mine.native_labels().unwrap());
    database.remove_account("me@example.com").unwrap();
    assert!(!mine.uses_native_labels().unwrap());
    assert!(!other.uses_native_labels().unwrap());

    // A preceding-version snapshot is enough evidence to forbid physical
    // label-folder removal, even before the first new capability handshake.
    other
        .commit_sync_round(&SyncRoundWrite {
            label_snapshots: vec![("message".into(), vec!["Project".into()])],
            ..Default::default()
        })
        .unwrap();
    assert!(other.uses_native_labels().unwrap());
    assert!(!other.native_labels().unwrap());
}

#[test]
fn copy_intents_survive_reopen_and_are_account_and_destination_scoped() {
    let temp = crate::db::test_support::TempDbPath::new();
    {
        let database = Arc::new(Database::open(&temp.path).unwrap());
        let store = ImapStateStore::new(database.clone(), "me@example.com");
        store.begin_copy("m", "Labels/A", "original").unwrap();
        store.begin_copy("m", "Labels/A", "replacement").unwrap();
        store.begin_copy("m", "Labels/B", "other-label").unwrap();
        ImapStateStore::new(database, "other@example.com")
            .begin_copy("m", "Labels/A", "other-account")
            .unwrap();
    }
    let database = Arc::new(Database::open(&temp.path).unwrap());
    let store = ImapStateStore::new(database.clone(), "me@example.com");
    assert_eq!(
        store
            .pending_copy_identity("m", "Labels/A")
            .unwrap()
            .as_deref(),
        Some("original")
    );
    store.complete_copy("m", "Labels/A").unwrap();
    assert_eq!(store.pending_copy_identity("m", "Labels/A").unwrap(), None);
    assert_eq!(
        store
            .pending_copy_identity("m", "Labels/B")
            .unwrap()
            .as_deref(),
        Some("other-label")
    );
    assert_eq!(
        ImapStateStore::new(database, "other@example.com")
            .pending_copy_identity("m", "Labels/A")
            .unwrap()
            .as_deref(),
        Some("other-account")
    );
}

#[test]
fn a_mailbox_upserts_and_reads_back_with_its_counters() {
    let store = store();
    let inbox = ImapMailbox {
        name: "INBOX".into(),
        delimiter: Some("/".into()),
        special_use: None,
        uidvalidity: 95479608,
        uidnext: 979,
        highestmodseq: None,
        permanent_flags_json: Some(r#"["\\Seen","\\Flagged"]"#.into()),
        permanent_keywords: Some(false),
    };
    store.upsert_mailbox(&inbox).unwrap();
    // A second upsert updates in place rather than duplicating.
    let moved = ImapMailbox {
        uidnext: 1001,
        ..inbox.clone()
    };
    store.upsert_mailbox(&moved).unwrap();
    let mailboxes = store.mailboxes().unwrap();
    assert_eq!(mailboxes, vec![moved]);
}

#[test]
fn one_message_in_two_mailboxes_resolves_to_both_locations() {
    let store = store();
    for mailbox in ["INBOX", "Sent"] {
        store
            .upsert_location(&ImapLocation {
                mailbox: mailbox.into(),
                uidvalidity: 1,
                uid: 42,
                message_id: "imap:me@example.com:abc".into(),
                flags_json: r#"["\\Seen"]"#.into(),
                modseq: None,
            })
            .unwrap();
    }
    let locations = store
        .locations_for_message("imap:me@example.com:abc")
        .unwrap();
    let mailboxes: Vec<_> = locations
        .iter()
        .map(|location| location.mailbox.as_str())
        .collect();
    assert_eq!(mailboxes, vec!["INBOX", "Sent"]);
}

#[test]
fn dropping_a_mailboxs_locations_leaves_other_mailboxes_alone() {
    let store = store();
    for (mailbox, uid) in [("INBOX", 1), ("Archive", 2)] {
        store
            .upsert_location(&ImapLocation {
                mailbox: mailbox.into(),
                uidvalidity: 1,
                uid,
                message_id: format!("imap:me@example.com:{mailbox}"),
                flags_json: "[]".into(),
                modseq: None,
            })
            .unwrap();
    }
    store.drop_mailbox_locations("INBOX").unwrap();
    assert!(store
        .locations_for_message("imap:me@example.com:INBOX")
        .unwrap()
        .is_empty());
    assert_eq!(
        store
            .locations_for_message("imap:me@example.com:Archive")
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn a_store_only_sees_its_own_accounts_rows() {
    let database = Arc::new(Database::open_memory());
    let mine = ImapStateStore::new(database.clone(), "me@example.com");
    let theirs = ImapStateStore::new(database, "other@example.com");
    theirs
        .upsert_location(&ImapLocation {
            mailbox: "INBOX".into(),
            uidvalidity: 1,
            uid: 1,
            message_id: "imap:other@example.com:x".into(),
            flags_json: "[]".into(),
            modseq: None,
        })
        .unwrap();
    // The other account's row is invisible here, and my own catalog is empty.
    assert!(mine
        .locations_for_message("imap:other@example.com:x")
        .unwrap()
        .is_empty());
    assert!(mine.mailboxes().unwrap().is_empty());
    mine.commit_sync_round(&SyncRoundWrite {
        hot_threads: vec!["mine".into()],
        ..Default::default()
    })
    .unwrap();
    theirs
        .commit_sync_round(&SyncRoundWrite {
            hot_threads: vec!["theirs".into()],
            ..Default::default()
        })
        .unwrap();
    assert_eq!(mine.hot_thread_ids().unwrap(), ["mine"]);
    assert_eq!(theirs.hot_thread_ids().unwrap(), ["theirs"]);
}

#[test]
fn an_empty_sync_round_is_a_no_op_and_does_not_bump_the_generation() {
    // SLICE5A_FIXES item 5 at the store level: committing an empty round
    // leaves the generation and journal untouched.
    let store = store();
    assert_eq!(store.generation().unwrap(), 0);
    let unchanged = store.commit_sync_round(&SyncRoundWrite::default()).unwrap();
    assert_eq!(unchanged, 0, "empty round returns the current generation");
    assert_eq!(store.generation().unwrap(), 0, "no bump");
    assert!(
        store.journal_since(0).unwrap().is_empty(),
        "no journal write"
    );
}

#[test]
fn label_snapshots_are_atomic_with_thread_assignments_and_account_scoped() {
    let mine = store();
    let theirs = ImapStateStore::new(mine.database().clone(), "other@example.com");
    let labels = vec!["\\Inbox".into(), "Projects/Keep".into()];
    mine.commit_sync_round(&SyncRoundWrite {
        label_snapshots: vec![("message".into(), labels.clone())],
        ..Default::default()
    })
    .unwrap();
    assert_eq!(
        mine.message_labels("message").unwrap(),
        Some(labels.clone())
    );
    assert_eq!(theirs.message_labels("message").unwrap(), None);
    let generation = mine.generation().unwrap();
    mine.database()
        .test_with_connection(|c| {
            c.execute_batch(
                "CREATE TEMP TRIGGER fail_labels_round BEFORE INSERT ON imap_threads
            BEGIN SELECT RAISE(ABORT, 'injected failure'); END;",
            )?;
            Ok(())
        })
        .unwrap();
    assert!(mine
        .commit_sync_round(&SyncRoundWrite {
            label_snapshots: vec![("message".into(), Vec::new())],
            thread_assignments: vec![("message".into(), "thread".into())],
            ..Default::default()
        })
        .is_err());
    assert_eq!(mine.message_labels("message").unwrap(), Some(labels));
    assert_eq!(mine.generation().unwrap(), generation);
    mine.database()
        .test_with_connection(|c| {
            c.execute_batch("DROP TRIGGER fail_labels_round")?;
            Ok(())
        })
        .unwrap();
    theirs
        .commit_sync_round(&SyncRoundWrite {
            label_snapshots: vec![("message".into(), vec!["Other".into()])],
            ..Default::default()
        })
        .unwrap();
    mine.database().remove_account("me@example.com").unwrap();
    assert_eq!(mine.message_labels("message").unwrap(), None);
    assert_eq!(
        theirs.message_labels("message").unwrap(),
        Some(vec!["Other".into()])
    );
}

#[test]
fn a_sync_round_applies_locations_deletions_and_journal_atomically() {
    // SLICE5A_FIXES item 1 at the store level: a round's location writes,
    // deletions, thread rows and journal all land together and bump the
    // generation exactly once.
    let store = store();
    // Pre-existing location to be deleted by the round.
    store
        .upsert_location(&ImapLocation {
            mailbox: "INBOX".into(),
            uidvalidity: 1,
            uid: 1,
            message_id: "imap:me@example.com:old".into(),
            flags_json: "[]".into(),
            modseq: None,
        })
        .unwrap();
    let round = SyncRoundWrite {
        locations: vec![ImapLocation {
            mailbox: "INBOX".into(),
            uidvalidity: 1,
            uid: 2,
            message_id: "imap:me@example.com:new".into(),
            flags_json: r#"["\\Seen"]"#.into(),
            modseq: None,
        }],
        deletions: vec![("INBOX".into(), 1, 1)],
        thread_assignments: vec![("imap:me@example.com:new".into(), "imap:t:new".into())],
        changed_threads: vec!["imap:t:new".into()],
        ..Default::default()
    };
    let generation = store.commit_sync_round(&round).unwrap();
    assert_eq!(generation, 1);
    // The new location exists, the old one is gone.
    assert_eq!(
        store
            .locations_for_message("imap:me@example.com:new")
            .unwrap()
            .len(),
        1
    );
    assert!(store
        .locations_for_message("imap:me@example.com:old")
        .unwrap()
        .is_empty());
    // The thread was journaled under the new generation.
    assert_eq!(
        store.journal_since(0).unwrap(),
        vec!["imap:t:new".to_string()]
    );
}

#[test]
fn a_thread_keeps_its_earliest_creation_generation() {
    // SLICE5A_FIXES item 4 at the store level: a thread's creation
    // generation is the minimum across its messages and never increases
    // when a later message joins.
    let store = store();
    store
        .commit_sync_round(&SyncRoundWrite {
            thread_assignments: vec![("imap:me@example.com:m1".into(), "imap:t:x".into())],
            changed_threads: vec!["imap:t:x".into()],
            ..Default::default()
        })
        .unwrap();
    assert_eq!(
        store.thread_created_generation("imap:t:x").unwrap(),
        Some(1)
    );
    // A later round adds a second message to the same thread.
    store
        .commit_sync_round(&SyncRoundWrite {
            thread_assignments: vec![("imap:me@example.com:m2".into(), "imap:t:x".into())],
            changed_threads: vec!["imap:t:x".into()],
            ..Default::default()
        })
        .unwrap();
    assert_eq!(
        store.thread_created_generation("imap:t:x").unwrap(),
        Some(1),
        "the thread keeps its earliest creation generation"
    );
}

#[test]
fn hotness_and_journaling_follow_chained_aliases_atomically() {
    let store = store();
    let initial = store
        .commit_sync_round(&SyncRoundWrite {
            thread_assignments: vec![("hot-message".into(), "hot".into())],
            hot_threads: vec!["hot".into()],
            ..Default::default()
        })
        .unwrap();
    // Fail after alias writes, while materializing inherited hotness.
    store
        .database()
        .with_connection(|c| {
            c.execute_batch(
                "CREATE TRIGGER reject_hot_survivor BEFORE INSERT ON imap_hot_threads
            WHEN NEW.thread_id = 'survivor'
            BEGIN SELECT RAISE(ABORT, 'injected hotness failure'); END;",
            )?;
            Ok(())
        })
        .unwrap();
    let round = SyncRoundWrite {
        aliases: vec![
            ("hot".into(), "middle".into()),
            ("middle".into(), "survivor".into()),
        ],
        ..Default::default()
    };
    assert!(store.commit_sync_round(&round).is_err());
    assert_eq!(store.generation().unwrap(), initial);
    assert_eq!(
        store.thread_of_message("hot-message").unwrap().as_deref(),
        Some("hot")
    );
    assert_eq!(store.resolve_thread_alias("hot").unwrap(), "hot");
    assert!(!store.is_thread_hot("survivor").unwrap());
    assert!(store.journal_since(initial).unwrap().is_empty());
    store
        .database()
        .with_connection(|c| {
            c.execute_batch("DROP TRIGGER reject_hot_survivor;")?;
            Ok(())
        })
        .unwrap();
    assert_eq!(store.commit_sync_round(&round).unwrap(), initial + 1);
    assert_eq!(store.resolve_thread_alias("hot").unwrap(), "survivor");
    assert!(store.is_thread_hot("survivor").unwrap());
    assert_eq!(store.hot_thread_ids().unwrap(), ["hot", "survivor"]);
    assert_eq!(
        store.journal_since(initial).unwrap(),
        ["hot", "middle", "survivor"]
    );
    let canonical_markers: i64 = store
        .database()
        .with_connection(|c| {
            Ok(c.query_row(
                "SELECT COUNT(*) FROM imap_hot_threads
            WHERE account_id = ?1 AND thread_id = 'survivor'",
                [&store.account_id],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(canonical_markers, 1);
}

#[test]
fn a_cold_merge_stays_index_only_and_does_not_inherit_another_accounts_hotness() {
    let store = store();
    let other = ImapStateStore::new(store.database().clone(), "other@example.com");
    other
        .commit_sync_round(&SyncRoundWrite {
            hot_threads: vec!["old".into()],
            ..Default::default()
        })
        .unwrap();
    let generation = store
        .commit_sync_round(&SyncRoundWrite {
            aliases: vec![("old".into(), "survivor".into())],
            ..Default::default()
        })
        .unwrap();
    assert!(!store.is_thread_hot("survivor").unwrap());
    assert!(store.journal_since(0).unwrap().is_empty());
    assert_eq!(generation, 1);
}

#[test]
fn legacy_alias_families_keep_their_tokens_creation_order_and_hotness() {
    let store = store();
    // Earlier versions could leave the only hot marker on a retired id.
    // Include members still stored under several raw ids, a tokenless
    // member, and same-named aliases in another account.
    store
        .database()
        .with_connection(|c| {
            c.execute_batch(
                "INSERT INTO imap_threads VALUES
            ('me@example.com','root-message','root',1),
            ('me@example.com','old-message','old',3),
            ('me@example.com','bare-message','middle',2),
            ('other@example.com','foreign-message','root',0);
            INSERT INTO imap_message_tokens VALUES
            ('me@example.com','root-message','root-token'),
            ('me@example.com','old-message','old-token'),
            ('other@example.com','foreign-message','foreign-token');
            INSERT INTO imap_thread_aliases VALUES
            ('me@example.com','old','middle'),
            ('me@example.com','middle','root'),
            ('other@example.com','root','foreign-root');
            INSERT INTO imap_hot_threads(account_id, thread_id) VALUES ('me@example.com','old');",
            )?;
            Ok(())
        })
        .unwrap();
    assert!(store.is_thread_hot("root").unwrap());
    assert!(store.is_thread_hot("middle").unwrap());
    assert!(
        !ImapStateStore::new(store.database().clone(), "other@example.com")
            .is_thread_hot("root")
            .unwrap()
    );
    for token in ["root-token", "old-token"] {
        let seeded = store.seed_state_for_tokens(&[token.into()]).unwrap();
        assert_eq!(seeded.len(), 1);
        assert_eq!(seeded["root"].0, 1);
        assert_eq!(
            seeded["root"].1,
            [
                "bare-message",
                "old-message",
                "old-token",
                "root-message",
                "root-token"
            ]
        );
    }
    // Corrupt cycles must still terminate in both reverse traversals.
    store
        .database()
        .with_connection(|c| {
            c.execute(
                "INSERT INTO imap_thread_aliases VALUES ('me@example.com','root','old')",
                [],
            )?;
            Ok(())
        })
        .unwrap();
    assert!(store.is_thread_hot("root").unwrap());
    assert_eq!(
        store
            .seed_state_for_tokens(&["root-token".into()])
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn token_seeding_work_does_not_grow_with_unrelated_messages_and_aliases() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let store = store();
    store
        .commit_sync_round(&SyncRoundWrite {
            thread_assignments: vec![("reply-parent".into(), "target".into())],
            message_tokens: vec![("reply-parent".into(), vec!["parent-token".into()])],
            ..Default::default()
        })
        .unwrap();
    let measured_seed = || {
        let operations = Arc::new(AtomicUsize::new(0));
        let counter = operations.clone();
        store
            .database()
            .connection()
            .unwrap()
            .progress_handler(
                1,
                Some(move || {
                    counter.fetch_add(1, Ordering::Relaxed);
                    false
                }),
            )
            .unwrap();
        let seeded = store
            .seed_state_for_tokens(&["parent-token".into()])
            .unwrap();
        store
            .database()
            .connection()
            .unwrap()
            .progress_handler(0, None::<fn() -> bool>)
            .unwrap();
        (seeded, operations.load(Ordering::Relaxed))
    };
    let (expected, small_work) = measured_seed();
    // Populate history directly so the measurement covers just seeding,
    // and not the cost of creating the unrelated fixture.
    store
        .database()
        .with_transaction(|tx| {
            for n in 0..2_000 {
                let message = format!("unrelated-message-{n}");
                let thread = format!("unrelated-thread-{n}");
                tx.execute(
                    "INSERT INTO imap_threads VALUES (?1, ?2, ?3, 1)",
                    rusqlite::params![store.account_id, message, thread],
                )?;
                tx.execute(
                    "INSERT INTO imap_message_tokens VALUES (?1, ?2, ?3)",
                    rusqlite::params![store.account_id, message, format!("unrelated-token-{n}")],
                )?;
                tx.execute(
                    "INSERT INTO imap_thread_aliases VALUES (?1, ?2, ?3)",
                    rusqlite::params![store.account_id, format!("unrelated-old-{n}"), thread],
                )?;
            }
            Ok(())
        })
        .unwrap();
    let (actual, large_work) = measured_seed();
    assert_eq!(actual, expected);
    assert!(large_work <= small_work * 2 + 100,
        "seeding one thread must not scan unrelated history: {small_work} -> {large_work} VM operations");
}

/// An initial sync threads thousands of messages in ONE round, so the
/// incoming token set can far exceed SQLite's bound-variable limit. The
/// seeder must cope (chunked queries), not fail the round.
#[test]
fn seeding_copes_with_a_token_set_larger_than_sqlites_variable_limit() {
    let store = store();
    store
        .commit_sync_round(&SyncRoundWrite {
            thread_assignments: vec![("imap:me@example.com:m1".into(), "imap:t:x".into())],
            message_tokens: vec![(
                "imap:me@example.com:m1".into(),
                vec!["imap:me@example.com:m1".into(), "tok-0".into()],
            )],
            changed_threads: vec!["imap:t:x".into()],
            ..Default::default()
        })
        .unwrap();
    let tokens: Vec<String> = (0..100_000).map(|n| format!("tok-{n}")).collect();
    let seeded = store.seed_state_for_tokens(&tokens).unwrap();
    assert_eq!(seeded.len(), 1, "the one thread sharing tok-0 is seeded");
}

#[test]
fn attempts_are_account_scoped_and_do_not_claim_successful_coverage() {
    let store = store();
    store.record_mailbox_attempt("A").unwrap();
    store.record_mailbox_attempt("B").unwrap();
    let restarted = ImapStateStore::new(store.database().clone(), store.account_id());
    restarted.record_mailbox_attempt("A").unwrap();
    assert_eq!(restarted.mailbox_last_attempt("A").unwrap(), 3);
    assert_eq!(restarted.mailbox_last_attempt("B").unwrap(), 2);
    assert_eq!(restarted.mailbox_visited_in_epoch("A").unwrap(), -1);
    assert_eq!(restarted.mailbox_last_visited_at("A").unwrap(), 0);
    let (_, outstanding) = restarted
        .advance_coverage_epoch_if_complete(&["A".into(), "B".into()])
        .unwrap();
    assert_eq!(outstanding, ["A", "B"]);
    assert_eq!(store.generation().unwrap(), 0);
    assert_eq!(store.complete_walks().unwrap(), 0);
    let other = ImapStateStore::new(store.database().clone(), "other@example.com");
    assert_eq!(other.mailbox_last_attempt("A").unwrap(), 0);
    other.record_mailbox_attempt("A").unwrap();
    assert_eq!(other.mailbox_last_attempt("A").unwrap(), 1);
    assert_eq!(store.mailbox_last_attempt("A").unwrap(), 3);
}

#[test]
fn expiry_acknowledgment_is_atomic_durable_and_rearms_for_a_new_empty_period() {
    let store = store();
    let initial = store
        .commit_sync_round(&SyncRoundWrite {
            hot_threads: vec!["hot".into()],
            ..Default::default()
        })
        .unwrap();
    store.mark_hot_thread_emptied("hot", 0).unwrap();
    let (generation, _) = store.advance_coverage_epoch_if_complete(&[]).unwrap();
    assert_eq!(generation, initial, "one epoch is below the grace boundary");
    store
        .database()
        .with_connection(|c| {
            c.execute_batch(
            "CREATE TRIGGER reject_expiry_ack BEFORE UPDATE OF expiry_journaled ON imap_hot_threads
             WHEN NEW.expiry_journaled = 1
             BEGIN SELECT RAISE(ABORT, 'injected expiry failure'); END;",
        )?;
            Ok(())
        })
        .unwrap();
    assert!(store.advance_coverage_epoch_if_complete(&[]).is_err());
    assert_eq!(store.complete_walks().unwrap(), 1);
    assert_eq!(store.generation().unwrap(), initial);
    assert!(store.journal_since(initial).unwrap().is_empty());
    store
        .database()
        .with_connection(|c| {
            c.execute_batch("DROP TRIGGER reject_expiry_ack;")?;
            Ok(())
        })
        .unwrap();
    let (expired, _) = store.advance_coverage_epoch_if_complete(&[]).unwrap();
    assert_eq!(expired, initial + 1);
    assert_eq!(store.journal_since(initial).unwrap(), ["hot"]);
    let restarted = ImapStateStore::new(store.database().clone(), store.account_id());
    let (idle, _) = restarted.advance_coverage_epoch_if_complete(&[]).unwrap();
    assert_eq!(idle, expired, "acknowledgment survives reconstruction");
    assert_eq!(
        restarted.hot_thread_emptied_at_walk("hot").unwrap(),
        Some(0)
    );
    restarted.clear_hot_thread_emptied("hot").unwrap(); // regained a location
    restarted.mark_hot_thread_emptied("hot", 3).unwrap(); // lost it again
    let (below, _) = restarted.advance_coverage_epoch_if_complete(&[]).unwrap();
    assert_eq!(below, expired);
    let (second_expiry, _) = restarted.advance_coverage_epoch_if_complete(&[]).unwrap();
    assert_eq!(
        second_expiry,
        expired + 1,
        "a new empty period gets its own notification"
    );
    assert_eq!(restarted.journal_since(expired).unwrap(), ["hot"]);
    let (above, _) = restarted.advance_coverage_epoch_if_complete(&[]).unwrap();
    assert_eq!(above, second_expiry);
}

// ---- Slice 5b-2 run B: vanished-mailbox retirement safety rules --------

fn catalog_mb(store: &ImapStateStore, name: &str) {
    store
        .upsert_mailbox(&ImapMailbox {
            name: name.into(),
            delimiter: Some("/".into()),
            special_use: None,
            uidvalidity: 1,
            uidnext: 1,
            highestmodseq: None,
            permanent_flags_json: None,
            permanent_keywords: None,
        })
        .unwrap();
}

#[test]
fn retirement_never_touches_inbox_and_an_empty_list_retires_nothing() {
    let store = store();
    catalog_mb(&store, "INBOX");
    catalog_mb(&store, "Clients/Acme");

    // An empty present-set against a non-empty catalog is a FAILURE signal:
    // retire nothing (safety rule).
    let retired = store.retire_vanished_mailboxes(&[]).unwrap();
    assert!(retired.is_empty(), "an empty LIST retires nothing");
    assert_eq!(store.mailboxes().unwrap().len(), 2, "catalog untouched");

    // A successful LIST missing Clients/Acme retires exactly it; INBOX is
    // never retired even though it, too, is "present" only implicitly.
    let retired = store
        .retire_vanished_mailboxes(&["INBOX".to_string()])
        .unwrap();
    assert_eq!(retired, vec!["Clients/Acme".to_string()]);
    let names: Vec<String> = store
        .mailboxes()
        .unwrap()
        .into_iter()
        .map(|m| m.name)
        .collect();
    assert_eq!(names, vec!["INBOX".to_string()], "only INBOX remains");

    // A LIST that still omits INBOX never retires it.
    let retired = store
        .retire_vanished_mailboxes(&["Something/Else".to_string()])
        .unwrap();
    assert!(retired.is_empty(), "INBOX is never retired");
    assert!(store.mailboxes().unwrap().iter().any(|m| m.name == "INBOX"));
}

#[test]
fn retirement_deletes_locations_and_sync_state_and_journals_hot_threads() {
    let store = store();
    catalog_mb(&store, "INBOX");
    catalog_mb(&store, "Clients/Acme");
    // A hot thread with a location in INBOX and in the user folder.
    store
        .commit_sync_round(&SyncRoundWrite {
            locations: vec![
                ImapLocation {
                    mailbox: "INBOX".into(),
                    uidvalidity: 1,
                    uid: 1,
                    message_id: "imap:me@example.com:m1".into(),
                    flags_json: "[]".into(),
                    modseq: None,
                },
                ImapLocation {
                    mailbox: "Clients/Acme".into(),
                    uidvalidity: 1,
                    uid: 2,
                    message_id: "imap:me@example.com:m1".into(),
                    flags_json: "[]".into(),
                    modseq: None,
                },
            ],
            thread_assignments: vec![("imap:me@example.com:m1".into(), "imap:t:1".into())],
            hot_threads: vec!["imap:t:1".into()],
            changed_threads: vec!["imap:t:1".into()],
            ..Default::default()
        })
        .unwrap();
    // Give the user folder a sync-state row too.
    store.record_catalog_refresh(0).unwrap();
    let gen_before = store.generation().unwrap();

    let retired = store
        .retire_vanished_mailboxes(&["INBOX".to_string()])
        .unwrap();
    assert_eq!(retired, vec!["Clients/Acme".to_string()]);
    // Locations, sync-state and catalog row for the folder are gone.
    assert!(store
        .locations_in_mailbox("Clients/Acme")
        .unwrap()
        .is_empty());
    assert!(store.mailbox_sync_state("Clients/Acme").unwrap().is_none());
    assert!(!store
        .mailboxes()
        .unwrap()
        .iter()
        .any(|m| m.name == "Clients/Acme"));
    // The INBOX copy survives, so the thread is still hot and present.
    assert!(store.is_thread_hot("imap:t:1").unwrap());
    assert!(!store.locations_in_mailbox("INBOX").unwrap().is_empty());
    // The affected hot thread was journaled under a bumped generation.
    let gen_after = store.generation().unwrap();
    assert!(
        gen_after > gen_before,
        "a hot-thread retirement bumps the generation"
    );
    assert!(store
        .journal_since(gen_before)
        .unwrap()
        .contains(&"imap:t:1".to_string()));
}

#[test]
fn mailbox_locations_with_labels_reads_one_mailbox_with_its_label_snapshots() {
    let store = store();
    let location = |mailbox: &str, uid: i64, message_id: &str| ImapLocation {
        mailbox: mailbox.into(),
        uidvalidity: 1,
        uid,
        message_id: message_id.into(),
        flags_json: "[]".into(),
        modseq: None,
    };
    store
        .commit_sync_round(&SyncRoundWrite {
            locations: vec![
                location("INBOX", 2, "m2"),
                location("Archive", 9, "m9"),
                location("INBOX", 1, "m1"),
            ],
            label_snapshots: vec![("m1".into(), vec!["Work".into()])],
            ..Default::default()
        })
        .unwrap();

    let rows = store.mailbox_locations_with_labels("INBOX").unwrap();
    assert_eq!(rows.len(), 2, "other mailboxes are excluded");
    assert_eq!(rows[0].location.uid, 1, "rows are ordered by UID");
    assert_eq!(rows[0].labels, Some(vec!["Work".to_string()]));
    assert_eq!(rows[1].location.message_id, "m2");
    assert_eq!(rows[1].labels, None, "a missing snapshot is not invented");
    assert!(store
        .mailbox_locations_with_labels("Sent")
        .unwrap()
        .is_empty());
}

#[test]
fn uid_acquisition_state_reads_only_requested_uids_and_account_scoped_pins() {
    let store = store();
    let location = |mailbox: &str, uidvalidity: i64, uid: i64, message_id: &str| ImapLocation {
        mailbox: mailbox.into(),
        uidvalidity,
        uid,
        message_id: message_id.into(),
        flags_json: "[]".into(),
        modseq: None,
    };
    store
        .commit_sync_round(&SyncRoundWrite {
            locations: vec![
                location("INBOX", 7, 11, "m11"),
                location("INBOX", 7, 12, "m12"),
                location("INBOX", 8, 11, "stale-validity"),
                location("Archive", 7, 11, "other-mailbox"),
            ],
            ..Default::default()
        })
        .unwrap();
    store.upsert_pin("INBOX", 7, 11, 1).unwrap();
    store.upsert_pin("INBOX", 7, 99, 1).unwrap();

    let state = store
        .uid_acquisition_state("INBOX", 7, &[11, 12, 13, 99])
        .unwrap();
    assert_eq!(state.messages.get(&11).map(String::as_str), Some("m11"));
    assert_eq!(state.messages.get(&12).map(String::as_str), Some("m12"));
    assert!(!state.messages.contains_key(&13), "absent UIDs stay absent");
    assert!(!state.messages.contains_key(&99), "a pin is not a location");
    assert_eq!(
        state.pinned.iter().copied().collect::<Vec<_>>(),
        vec![11, 99]
    );
    assert_eq!(state.pin_count, 2);

    let other = ImapStateStore::new(store.database().clone(), "other@example.com");
    assert_eq!(
        other
            .uid_acquisition_state("INBOX", 7, &[11])
            .unwrap()
            .pin_count,
        0,
        "pins belong to one account"
    );
}

#[test]
fn threads_for_messages_and_aliases_for_threads_are_restricted_to_the_requested_set() {
    let store = store();
    store
        .commit_sync_round(&SyncRoundWrite {
            thread_assignments: vec![("m1".into(), "t1".into()), ("m2".into(), "t2".into())],
            ..Default::default()
        })
        .unwrap();
    store
        .database()
        .with_connection(|connection| {
            connection.execute(
                "INSERT INTO imap_thread_aliases VALUES ('me@example.com','t2','root')",
                [],
            )?;
            Ok(())
        })
        .unwrap();

    let messages = BTreeSet::from(["m1", "m2", "m3"]);
    let threads = store.threads_for_messages(&messages).unwrap();
    assert_eq!(threads.get("m1").map(String::as_str), Some("t1"));
    assert_eq!(threads.get("m2").map(String::as_str), Some("t2"));
    assert!(!threads.contains_key("m3"));

    let aliases = store
        .aliases_for_threads(&BTreeSet::from([
            "t1".to_string(),
            "t2".to_string(),
            "t9".to_string(),
        ]))
        .unwrap();
    assert_eq!(aliases.get("t1").map(String::as_str), Some("t1"));
    assert_eq!(aliases.get("t2").map(String::as_str), Some("root"));
    assert_eq!(aliases.get("t9").map(String::as_str), Some("t9"));
}

#[test]
fn journalable_threads_keeps_newly_hot_ids_and_every_member_of_a_hot_alias_family() {
    let store = store();
    store
        .database()
        .with_connection(|connection| {
            connection.execute_batch(
                "INSERT INTO imap_threads VALUES
                 ('me@example.com','old-message','old',1),
                 ('me@example.com','middle-message','middle',1),
                 ('me@example.com','root-message','root',1),
                 ('me@example.com','cold-message','cold',1);
                 INSERT INTO imap_thread_aliases VALUES
                 ('me@example.com','old','middle'),
                 ('me@example.com','middle','root');
                 INSERT INTO imap_hot_threads(account_id,thread_id) VALUES ('me@example.com','old');",
            )?;
            Ok(())
        })
        .unwrap();

    let changed = BTreeSet::from([
        "old".to_string(),
        "middle".to_string(),
        "root".to_string(),
        "cold".to_string(),
        "new".to_string(),
    ]);
    let journaled = store
        .journalable_threads(changed, &BTreeSet::from(["new".to_string()]))
        .unwrap();
    assert_eq!(journaled, vec!["middle", "new", "old", "root"]);
    assert!(store
        .journalable_threads(BTreeSet::new(), &BTreeSet::new())
        .unwrap()
        .is_empty());
}

#[test]
fn resolve_gmail_threads_commits_the_prefix_before_reporting_a_batch_conflict() {
    let store = store();
    store.database().adopt_account("me@example.com").unwrap();
    store
        .database()
        .with_connection(|connection| {
            connection.execute(
                "INSERT INTO imap_gmail_message_threads(account_id,message_id,gmail_thread_id)
                 VALUES ('me@example.com','m2','1')",
                [],
            )?;
            Ok(())
        })
        .unwrap();

    let resolved = store.resolve_gmail_threads(&[("m1", Some(1)), ("m2", Some(2))], true);
    assert!(resolved.is_err(), "conflicting evidence refuses the batch");

    let evidence = store
        .database()
        .with_connection(|connection| {
            let mut query = connection.prepare(
                "SELECT message_id FROM imap_gmail_message_threads
                 WHERE account_id='me@example.com' ORDER BY message_id",
            )?;
            let rows = query
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok(rows)
        })
        .unwrap();
    assert_eq!(evidence, vec!["m1", "m2"]);
}

#[test]
fn label_changes_are_noted_only_when_the_catalog_or_keywords_really_change() {
    let store = store();
    assert!(!store.take_labels_changed());

    store
        .upsert_mailbox_catalog("Projects", Some("/"), None)
        .unwrap();
    assert!(store.take_labels_changed(), "a new mailbox is a change");
    assert!(!store.take_labels_changed(), "taking clears the flag");

    store
        .upsert_mailbox_catalog("Projects", Some("/"), None)
        .unwrap();
    assert!(
        !store.take_labels_changed(),
        "an identical LIST row is quiet"
    );
    store
        .upsert_mailbox_catalog("Projects", Some("."), None)
        .unwrap();
    assert!(
        store.take_labels_changed(),
        "a renamed delimiter is a change"
    );

    store
        .upsert_mailbox_catalog("INBOX", Some("/"), None)
        .unwrap();
    store.take_labels_changed();
    assert!(store.retire_vanished_mailboxes(&["INBOX".into()]).unwrap() == ["Projects"]);
    assert!(store.take_labels_changed(), "a retired mailbox is a change");
    store.retire_vanished_mailboxes(&["INBOX".into()]).unwrap();
    assert!(!store.take_labels_changed());

    let location = |flags: &str, uid: i64| ImapLocation {
        mailbox: "INBOX".into(),
        uidvalidity: 1,
        uid,
        message_id: format!("m{uid}"),
        flags_json: flags.into(),
        modseq: None,
    };
    store
        .commit_sync_round(&SyncRoundWrite {
            locations: vec![location(r#"["\\Seen","$Forwarded"]"#, 1)],
            ..Default::default()
        })
        .unwrap();
    assert!(
        !store.take_labels_changed(),
        "system and $ flags are not labels"
    );
    store
        .commit_sync_round(&SyncRoundWrite {
            locations: vec![location(r#"["Project"]"#, 2)],
            ..Default::default()
        })
        .unwrap();
    assert!(
        store.take_labels_changed(),
        "a new keyword is a label change"
    );
    store
        .commit_sync_round(&SyncRoundWrite {
            locations: vec![location(r#"["Project"]"#, 3)],
            ..Default::default()
        })
        .unwrap();
    assert!(!store.take_labels_changed(), "a known keyword is quiet");
}

/// A Gmail account shaped like production: every message lives in All Mail,
/// many also in the Inbox, Sent, or a label folder.
fn gmail_shaped_store(messages: usize) -> ImapStateStore {
    let store = store();
    let account = store.account_id.clone();
    store.database().adopt_account(&account).unwrap();
    store
        .database()
        .with_transaction(|tx| {
            for (name, special, validity) in [
                ("INBOX", None, 1),
                ("[Gmail]/All Mail", Some("\\All"), 2),
                ("[Gmail]/Sent Mail", Some("\\Sent"), 3),
                ("Work", None, 4),
                ("Receipts", None, 5),
            ] {
                tx.execute(
                    "INSERT INTO imap_mailboxes(account_id,name,special_use,uidvalidity,uidnext) VALUES(?1,?2,?3,?4,1)",
                    rusqlite::params![account, name, special, validity],
                )?;
            }
            for n in 0..messages {
                let message = format!("m{n}");
                tx.execute(
                    "INSERT INTO imap_threads VALUES(?1,?2,?3,1)",
                    rusqlite::params![account, message, format!("t{}", n / 3)],
                )?;
                let mut places = vec![("[Gmail]/All Mail", 2)];
                match n % 4 {
                    0 => places.push(("INBOX", 1)),
                    1 => places.push(("[Gmail]/Sent Mail", 3)),
                    2 => places.extend([("Work", 4), ("Receipts", 5)]),
                    _ => {}
                }
                for (mailbox, validity) in places {
                    tx.execute(
                        "INSERT INTO imap_locations VALUES(?1,?2,?3,?4,?5,'[]',NULL)",
                        rusqlite::params![account, mailbox, validity, n as i64 + 1, message],
                    )?;
                }
                if n % 5 == 0 {
                    tx.execute(
                        "INSERT INTO imap_gmail_message_threads(account_id,message_id,gmail_thread_id,probe_at,repair_at) VALUES(?1,?2,?3,0,0)",
                        rusqlite::params![account, message, format!("{:x}", n / 3)],
                    )?;
                }
            }
            Ok(())
        })
        .unwrap();
    store
}

fn plan_of(store: &ImapStateStore, sql: &str, params: &[&dyn rusqlite::ToSql]) -> Vec<String> {
    store
        .database()
        .with_connection(|conn| {
            let mut statement = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
            let rows = statement
                .query_map(params, |row| row.get::<_, String>(3))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .unwrap()
}

#[test]
fn gmail_thread_probe_plan_looks_up_locations_per_candidate_and_never_rescans_candidates() {
    let store = gmail_shaped_store(2_000);
    let account = store.account_id.clone();
    let plan = plan_of(
        &store,
        super::thread_repair::PROBES_SQL,
        rusqlite::params![account, 100_i64],
    );
    let text = plan.join("\n");
    // Locations are reached through the message index with both keys, so work
    // follows the candidates rather than multiplying with the location count.
    assert!(
        plan.iter()
            .any(|row| row.contains("imap_locations")
                && row.contains("account_id=? AND message_id=?")),
        "{text}"
    );
    // The candidates co-routine is scanned once, as the outer loop, and
    // never from beneath another scan or search.
    let scans: Vec<_> = plan
        .iter()
        .filter(|row| row.contains("SCAN c") || row.contains("SCAN candidates"))
        .collect();
    assert_eq!(scans.len(), 1, "{text}");
    assert!(
        !plan.iter().any(
            |row| row.contains("SEARCH l USING INDEX imap_locations_by_message (account_id=?)")
        ),
        "{text}"
    );
    // Same answer as before: one probe per candidate, All Mail preferred.
    let probes = store.gmail_thread_probes(50).unwrap();
    assert_eq!(probes.len(), 50);
    assert!(probes
        .iter()
        .all(|probe| probe.mailbox == "[Gmail]/All Mail"));
}

#[test]
fn read_methods_preserve_absent_defaults_and_propagate_database_errors() {
    let store = store();
    assert_eq!(store.location_message_id("INBOX", 1, 1).unwrap(), None);
    assert_eq!(store.generation().unwrap(), 0);
    assert_eq!(store.thread_of_message("missing").unwrap(), None);
    assert!(store.tokens_backfilled().unwrap());
    assert_eq!(store.mailbox_sync_state("INBOX").unwrap(), None);
    assert_eq!(store.mailbox_modseq("INBOX").unwrap(), None);
    assert_eq!(store.sent_backfill_low_uid("Sent").unwrap(), None);
    assert!(!store.any_backfill_incomplete().unwrap());
    assert_eq!(store.mailbox_last_attempt("INBOX").unwrap(), 0);
    assert_eq!(store.mailbox_last_visited_at("INBOX").unwrap(), 0);
    assert_eq!(store.mailbox_visited_in_epoch("INBOX").unwrap(), 0);
    assert_eq!(store.complete_walks().unwrap(), 0);
    assert_eq!(store.hot_thread_emptied_at_walk("missing").unwrap(), None);
    assert_eq!(store.thread_created_generation("missing").unwrap(), None);
    store.prune_journal().unwrap();

    // Leave imap_thread_aliases intact so hot_thread_emptied_at_walk fails on
    // its imap_hot_threads query rather than alias resolution.
    store
        .database()
        .with_connection(|connection| {
            connection.execute_batch(
                "DROP TABLE imap_locations;
                 DROP TABLE imap_sync_state;
                 DROP TABLE imap_threads;
                 DROP TABLE imap_mailbox_sync_state;
                 DROP TABLE imap_hot_threads;",
            )?;
            Ok(())
        })
        .unwrap();

    assert!(store.location_message_id("INBOX", 1, 1).is_err());
    assert!(store.generation().is_err());
    assert!(store.thread_of_message("missing").is_err());
    assert!(store.tokens_backfilled().is_err());
    assert!(store.mailbox_sync_state("INBOX").is_err());
    assert!(store.mailbox_modseq("INBOX").is_err());
    assert!(store.sent_backfill_low_uid("Sent").is_err());
    assert!(store.any_backfill_incomplete().is_err());
    assert!(store.mailbox_last_attempt("INBOX").is_err());
    assert!(store.mailbox_last_visited_at("INBOX").is_err());
    assert!(store.mailbox_visited_in_epoch("INBOX").is_err());
    assert!(store.complete_walks().is_err());
    assert!(store.hot_thread_emptied_at_walk("missing").is_err());
    assert!(store.thread_created_generation("missing").is_err());
    assert!(store.prune_journal().is_err());

    // Corrupt tokens_backfilled must return Err rather than Ok(true).
    let corrupt_store = self::store();
    corrupt_store
        .database()
        .with_connection(|connection| {
            connection.execute(
                "INSERT INTO imap_sync_state(account_id, generation, tokens_backfilled)
                 VALUES (?1, 1, 'corrupt')",
                [corrupt_store.account_id()],
            )?;
            Ok(())
        })
        .unwrap();
    assert!(corrupt_store.tokens_backfilled().is_err());
}

#[test]
fn commit_sync_round_aborts_when_generation_or_existing_thread_read_fails() {
    // Generation read failure inside transaction.
    let gen_store = store();
    gen_store
        .commit_sync_round(&SyncRoundWrite {
            thread_assignments: vec![("m1".into(), "t1".into())],
            changed_threads: vec!["t1".into()],
            ..Default::default()
        })
        .unwrap();
    gen_store
        .database()
        .with_connection(|connection| {
            connection.execute(
                "UPDATE imap_sync_state SET generation = 'corrupt' WHERE account_id = ?1",
                [gen_store.account_id()],
            )?;
            Ok(())
        })
        .unwrap();
    assert!(gen_store
        .commit_sync_round(&SyncRoundWrite {
            locations: vec![ImapLocation {
                mailbox: "INBOX".into(),
                uidvalidity: 1,
                uid: 99,
                message_id: "m-new".into(),
                flags_json: "[]".into(),
                modseq: None,
            }],
            thread_assignments: vec![("m-new".into(), "t-new".into())],
            changed_threads: vec!["t-new".into()],
            ..Default::default()
        })
        .is_err());
    assert!(gen_store.locations_for_message("m-new").unwrap().is_empty());
    assert_eq!(gen_store.journal_since(0).unwrap(), vec!["t1".to_string()]);
    let stored_gen: String = gen_store
        .database()
        .with_connection(|connection| {
            Ok(connection.query_row(
                "SELECT generation FROM imap_sync_state WHERE account_id = ?1",
                [gen_store.account_id()],
                |row| row.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(stored_gen, "corrupt");

    // Existing MIN(created_generation) read failure inside transaction.
    let thread_store = store();
    thread_store
        .commit_sync_round(&SyncRoundWrite {
            thread_assignments: vec![("m1".into(), "t1".into())],
            changed_threads: vec!["t1".into()],
            ..Default::default()
        })
        .unwrap();
    thread_store
        .database()
        .with_connection(|connection| {
            connection.execute(
                "UPDATE imap_threads SET created_generation = 'corrupt'
                 WHERE account_id = ?1 AND message_id = 'm1'",
                [thread_store.account_id()],
            )?;
            Ok(())
        })
        .unwrap();
    assert!(thread_store
        .commit_sync_round(&SyncRoundWrite {
            thread_assignments: vec![("m2".into(), "t1".into())],
            changed_threads: vec!["t1".into()],
            ..Default::default()
        })
        .is_err());
    assert_eq!(thread_store.generation().unwrap(), 1);
    assert_eq!(thread_store.thread_of_message("m2").unwrap(), None);
    assert!(thread_store.journal_since(1).unwrap().is_empty());
}

#[test]
fn transactional_coverage_and_retirement_propagate_query_errors() {
    // advance_coverage_epoch_if_complete propagates visited_in_epoch errors.
    let coverage_store = store();
    coverage_store.record_mailbox_attempt("INBOX").unwrap();
    coverage_store
        .database()
        .with_connection(|connection| {
            connection.execute(
                "UPDATE imap_mailbox_sync_state SET visited_in_epoch = 'corrupt'
                 WHERE account_id = ?1 AND mailbox = 'INBOX'",
                [coverage_store.account_id()],
            )?;
            Ok(())
        })
        .unwrap();
    assert!(coverage_store
        .advance_coverage_epoch_if_complete(&["INBOX".into()])
        .is_err());

    // retire_vanished_mailboxes propagates generation read errors and rolls back.
    let retire_store = store();
    catalog_mb(&retire_store, "INBOX");
    catalog_mb(&retire_store, "Clients/Acme");
    retire_store
        .commit_sync_round(&SyncRoundWrite {
            locations: vec![ImapLocation {
                mailbox: "Clients/Acme".into(),
                uidvalidity: 1,
                uid: 1,
                message_id: "imap:me@example.com:m1".into(),
                flags_json: "[]".into(),
                modseq: None,
            }],
            thread_assignments: vec![("imap:me@example.com:m1".into(), "imap:t:1".into())],
            hot_threads: vec!["imap:t:1".into()],
            changed_threads: vec!["imap:t:1".into()],
            ..Default::default()
        })
        .unwrap();
    retire_store
        .database()
        .with_connection(|connection| {
            connection.execute(
                "UPDATE imap_sync_state SET generation = 'corrupt' WHERE account_id = ?1",
                [retire_store.account_id()],
            )?;
            Ok(())
        })
        .unwrap();
    assert!(retire_store
        .retire_vanished_mailboxes(&["INBOX".into()])
        .is_err());
    assert!(retire_store
        .mailboxes()
        .unwrap()
        .iter()
        .any(|mailbox| mailbox.name == "Clients/Acme"));
    assert!(!retire_store
        .locations_in_mailbox("Clients/Acme")
        .unwrap()
        .is_empty());
}

#[test]
fn retirement_resolves_alias_chains_cycles_and_isolates_accounts() {
    let store = store();
    catalog_mb(&store, "INBOX");
    catalog_mb(&store, "Vanished");
    store
        .database()
        .with_connection(|c| {
            c.execute_batch(
                "INSERT INTO imap_locations(account_id, mailbox, uidvalidity, uid, message_id, flags_json, modseq) VALUES
                    ('me@example.com', 'Vanished', 1, 1, 'm-chain', '[]', NULL),
                    ('me@example.com', 'Vanished', 1, 2, 'm-cycle', '[]', NULL),
                    ('me@example.com', 'Vanished', 1, 3, 'm-cold',  '[]', NULL),
                    ('other@example.com', 'Vanished', 1, 1, 'm-other', '[]', NULL);
                 INSERT INTO imap_threads(account_id, message_id, thread_id, created_generation) VALUES
                    ('me@example.com', 'm-chain', 'old', 1),
                    ('me@example.com', 'm-cycle', 'cyc-a', 1),
                    ('me@example.com', 'm-cold',  'cold', 1),
                    ('other@example.com', 'm-other', 'old', 1);
                 INSERT INTO imap_thread_aliases(account_id, old_id, new_id) VALUES
                    ('me@example.com', 'old', 'mid'),
                    ('me@example.com', 'mid', 'root'),
                    ('me@example.com', 'cyc-a', 'cyc-b'),
                    ('me@example.com', 'cyc-b', 'cyc-a'),
                    ('other@example.com', 'old', 'other-root');
                 INSERT INTO imap_hot_threads(account_id, thread_id) VALUES
                    ('me@example.com', 'old'),
                    ('me@example.com', 'cyc-b'),
                    ('other@example.com', 'cold');",
            )?;
            Ok(())
        })
        .unwrap();

    let gen_before = store.generation().unwrap();
    let retired = store.retire_vanished_mailboxes(&["INBOX".into()]).unwrap();
    assert_eq!(retired, vec!["Vanished".to_string()]);
    let journaled = store.journal_since(gen_before).unwrap();
    assert!(
        journaled.contains(&"root".to_string()),
        "chained alias survivor must be journaled: {journaled:?}"
    );
    assert!(
        journaled.contains(&"cyc-a".to_string()) || journaled.contains(&"cyc-b".to_string()),
        "cycle hot thread must terminate and journal a cycle member: {journaled:?}"
    );
    assert!(
        !journaled.contains(&"cold".to_string()),
        "cold thread must not be journaled (other account hotness must not leak)"
    );
    assert!(
        !journaled.contains(&"other-root".to_string()),
        "other account alias must not leak"
    );
}

#[test]
fn retirement_handles_large_vanished_mailbox_with_mixed_hot_and_cold_threads() {
    let store = store();
    catalog_mb(&store, "INBOX");
    catalog_mb(&store, "Bulk");
    store
        .database()
        .with_transaction(|tx| {
            for i in 0..300 {
                let msg = format!("m-{i}");
                let tid = format!("t-{i}");
                tx.execute(
                    "INSERT INTO imap_locations(account_id, mailbox, uidvalidity, uid, message_id, flags_json, modseq)
                     VALUES (?1, 'Bulk', 1, ?2, ?3, '[]', NULL)",
                    rusqlite::params![store.account_id(), i as i64 + 1, msg],
                )?;
                tx.execute(
                    "INSERT INTO imap_threads(account_id, message_id, thread_id, created_generation)
                     VALUES (?1, ?2, ?3, 1)",
                    rusqlite::params![store.account_id(), msg, tid],
                )?;
                if i % 2 == 0 {
                    tx.execute(
                        "INSERT INTO imap_hot_threads(account_id, thread_id) VALUES (?1, ?2)",
                        rusqlite::params![store.account_id(), tid],
                    )?;
                }
            }
            Ok(())
        })
        .unwrap();

    let gen_before = store.generation().unwrap();
    let retired = store.retire_vanished_mailboxes(&["INBOX".into()]).unwrap();
    assert_eq!(retired, vec!["Bulk".to_string()]);
    let journaled: BTreeSet<String> = store
        .journal_since(gen_before)
        .unwrap()
        .into_iter()
        .collect();
    assert_eq!(journaled.len(), 150);
    for i in 0..300 {
        let tid = format!("t-{i}");
        assert_eq!(
            journaled.contains(&tid),
            i % 2 == 0,
            "unexpected journal status for {tid}"
        );
    }
}

#[test]
fn record_skipped_mailboxes_persists_counters_epoch_and_modseq_without_a_generation_bump() {
    let store = store();
    // Seed a generation with one content round, so "no bump" is observable.
    store
        .commit_sync_round(&SyncRoundWrite {
            locations: vec![ImapLocation {
                mailbox: "INBOX".into(),
                uidvalidity: 100,
                uid: 1,
                message_id: "m1".into(),
                flags_json: "[]".into(),
                modseq: None,
            }],
            changed_threads: vec!["t1".into()],
            ..Default::default()
        })
        .unwrap();
    let generation = store.generation().unwrap();
    assert!(generation > 0);

    // An empty batch is a no-op.
    store.record_skipped_mailboxes(&[]).unwrap();
    assert_eq!(store.generation().unwrap(), generation);

    // Two folders' skip rounds land in one transaction: counters, sweep and
    // visit clocks, coverage stamp and CONDSTORE watermark all persist.
    let rounds = vec![
        SyncRoundWrite {
            mailbox_state: Some(("Archive".into(), 3, 7, 100, 200, 5)),
            mailbox_modseq: Some((11, 42)),
            ..Default::default()
        },
        SyncRoundWrite {
            mailbox_state: Some(("Junk".into(), 0, 1, 300, 400, 5)),
            ..Default::default()
        },
    ];
    store.record_skipped_mailboxes(&rounds).unwrap();
    assert_eq!(store.generation().unwrap(), generation);
    assert!(
        store.journal_since(generation).unwrap().is_empty(),
        "a skip batch writes no journal rows"
    );
    assert_eq!(
        store.mailbox_sync_state("Archive").unwrap(),
        Some((3, 7, 100))
    );
    assert_eq!(store.mailbox_last_visited_at("Archive").unwrap(), 200);
    assert_eq!(store.mailbox_visited_in_epoch("Archive").unwrap(), 5);
    assert_eq!(store.mailbox_modseq("Archive").unwrap(), Some((11, 42)));
    assert_eq!(store.mailbox_sync_state("Junk").unwrap(), Some((0, 1, 300)));
    assert_eq!(store.mailbox_visited_in_epoch("Junk").unwrap(), 5);
    assert_eq!(store.mailbox_modseq("Junk").unwrap(), None);

    // A round carrying content writes is refused and the WHOLE batch rolls
    // back: the good Trash round ahead of it persists nothing.
    let bad_batch = vec![
        SyncRoundWrite {
            mailbox_state: Some(("Trash".into(), 1, 2, 3, 4, 5)),
            ..Default::default()
        },
        SyncRoundWrite {
            locations: vec![ImapLocation {
                mailbox: "Trash".into(),
                uidvalidity: 9,
                uid: 1,
                message_id: "m2".into(),
                flags_json: "[]".into(),
                modseq: None,
            }],
            ..Default::default()
        },
    ];
    assert!(store.record_skipped_mailboxes(&bad_batch).is_err());
    assert_eq!(store.mailbox_sync_state("Trash").unwrap(), None);
    assert_eq!(store.generation().unwrap(), generation);
}
