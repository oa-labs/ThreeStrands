use super::*;
use crate::db::test_support::{database, message};

const ACCOUNT: &str = "you@example.com";
const FUTURE: &str = "2099-01-01T09:00:00Z";
fn id() -> String {
    format!("{ACCOUNT}:conversation")
}
fn setup() -> Database {
    let db = database();
    db.adopt_account(ACCOUNT).unwrap();
    let mut item = message("first", "conversation", "2026-01-01T09:00:00Z", "hello");
    item.from = "other@example.com".into();
    item.labels = vec!["INBOX".into(), "UNREAD".into()];
    db.upsert_thread(ACCOUNT, &[item]).unwrap();
    db
}
fn snooze(db: &Database) -> ConversationSnooze {
    db.snooze_threads(&[id()], FUTURE).unwrap().remove(0)
}
fn state(db: &Database) -> String {
    db.list_snooze_records(Some(ACCOUNT)).unwrap()[0]
        .state
        .clone()
}
fn archived(db: &Database) -> bool {
    db.get_thread(&id()).unwrap().thread.archived
}
fn due() -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(FUTURE)
        .unwrap()
        .with_timezone(&Utc)
}

#[test]
fn snoozing_archives_through_the_queue_preserves_unread_and_lists_by_account() {
    let db = setup();
    snooze(&db);
    assert!(archived(&db));
    assert!(db.get_thread(&id()).unwrap().thread.unread);
    let page = db.list_snoozed_page(Some(ACCOUNT), 0, 20).unwrap();
    assert_eq!(page.threads.len(), 1);
    assert_eq!(
        page.threads[0].snoozed_until.as_deref(),
        Some("2099-01-01T09:00:00+00:00")
    );
    assert!(db
        .list_snoozed_page(Some("other@example.com"), 0, 20)
        .unwrap()
        .threads
        .is_empty());
    assert!(!db
        .list_threads(Some(ACCOUNT))
        .unwrap()
        .iter()
        .any(|thread| thread.id == id()));
    assert_eq!(db.claim_mutations(ACCOUNT, 10).unwrap().len(), 1);
}

#[test]
fn snoozed_page_filters_apply_before_paging() {
    let db = database();
    db.adopt_account(ACCOUNT).unwrap();
    // All snoozed to the same time, so the page orders by thread id; only
    // the last one on the unfiltered page order carries an attachment.
    for (thread_id, attached) in [("alpha", false), ("beta", false), ("zeta", true)] {
        let mut item = message(thread_id, thread_id, "2026-01-01T09:00:00Z", "hello");
        item.from = "other@example.com".into();
        if attached {
            item.attachments = vec![crate::models::MessageAttachment {
                id: "spec.pdf".into(),
                filename: "spec.pdf".into(),
                mime_type: "application/pdf".into(),
                size: 10,
                content_id: None,
                inline: false,
            }];
        }
        db.upsert_thread(ACCOUNT, &[item]).unwrap();
    }
    let ids: Vec<String> = ["alpha", "beta", "zeta"]
        .iter()
        .map(|thread_id| format!("{ACCOUNT}:{thread_id}"))
        .collect();
    db.snooze_threads(&ids, FUTURE).unwrap();

    let page_ids = |page: &crate::models::ThreadPage| {
        page.threads
            .iter()
            .map(|thread| thread.id.clone())
            .collect::<Vec<_>>()
    };
    let unfiltered = db.list_snoozed_page(Some(ACCOUNT), 0, 2).unwrap();
    assert_eq!(
        page_ids(&unfiltered),
        [format!("{ACCOUNT}:alpha"), format!("{ACCOUNT}:beta")]
    );
    assert!(unfiltered
        .threads
        .iter()
        .all(|thread| !thread.has_attachments));

    let filtered = db
        .list_snoozed_page_filtered(Some(ACCOUNT), 0, 2, &[MailMessageFilter::HasAttachments])
        .unwrap();
    assert_eq!(page_ids(&filtered), [format!("{ACCOUNT}:zeta")]);
    assert!(!filtered.has_more);
    assert!(filtered.threads[0].has_attachments);

    // The account scope still applies to the filtered page.
    assert!(db
        .list_snoozed_page_filtered(
            Some("other@example.com"),
            0,
            2,
            &[MailMessageFilter::HasAttachments],
        )
        .unwrap()
        .threads
        .is_empty());
}

#[test]
fn returns_at_exact_time_and_catches_up_when_overdue_without_repeating() {
    for elapsed in [0, 60 * 60 * 48] {
        let db = setup();
        snooze(&db);
        assert!(!db
            .wake_due_snoozes(ACCOUNT, due() - chrono::Duration::milliseconds(1))
            .unwrap());
        assert!(archived(&db));
        assert!(db
            .wake_due_snoozes(ACCOUNT, due() + chrono::Duration::seconds(elapsed))
            .unwrap());
        assert!(!archived(&db));
        assert_eq!(state(&db), "returned");
        assert!(!db.wake_due_snoozes(ACCOUNT, due()).unwrap());
        assert!(db.get_thread(&id()).unwrap().thread.unread);
    }
}

#[test]
fn returns_unread_only_when_this_device_chose_it() {
    for returns_unread in [false, true] {
        let db = setup();
        assert!(!db.snooze_returns_unread().unwrap());
        db.set_snooze_returns_unread(returns_unread).unwrap();
        assert_eq!(db.snooze_returns_unread().unwrap(), returns_unread);
        db.with_transaction(|tx| {
            Database::apply_mutation(
                tx,
                &ThreadMutation::Read {
                    thread_id: id(),
                    value: true,
                },
            )
        })
        .unwrap();
        snooze(&db);
        assert!(db.wake_due_snoozes(ACCOUNT, due()).unwrap());
        let thread = db.get_thread(&id()).unwrap();
        assert!(!thread.thread.archived);
        assert_eq!(thread.thread.unread, returns_unread);
        assert_eq!(
            thread.messages.iter().any(|message| message.unread),
            returns_unread
        );
    }
}

#[test]
fn new_incoming_reply_wakes_but_own_sent_messages_and_old_refreshes_do_not() {
    let db = setup();
    snooze(&db);
    let mut old = message("first", "conversation", "2026-01-01T09:00:00Z", "hello");
    old.from = "other@example.com".into();
    old.labels = vec![];
    db.upsert_thread(ACCOUNT, &[old.clone()]).unwrap();
    assert_eq!(state(&db), "active");
    let mut sent = message("sent", "conversation", "2026-01-02T09:00:00Z", "my reply");
    sent.from = ACCOUNT.into();
    sent.labels = vec!["SENT".into()];
    db.upsert_thread(ACCOUNT, &[old.clone(), sent.clone()])
        .unwrap();
    assert_eq!(state(&db), "active");
    let mut reply = message(
        "reply",
        "conversation",
        "2026-01-01T08:00:00Z",
        "clock skew",
    );
    reply.from = "other@example.com".into();
    reply.labels = vec!["INBOX".into(), "UNREAD".into()];
    db.upsert_thread(ACCOUNT, &[old, sent, reply]).unwrap();
    assert_eq!(state(&db), "returned");
    assert!(!archived(&db));
}

#[test]
fn explicit_archive_trash_spam_and_unarchive_cancel_the_return() {
    for mutation in [
        ThreadMutation::Archive {
            thread_id: id(),
            value: true,
        },
        ThreadMutation::Archive {
            thread_id: id(),
            value: false,
        },
        ThreadMutation::Trash {
            thread_id: id(),
            value: true,
        },
        ThreadMutation::Spam {
            thread_id: id(),
            value: true,
        },
    ] {
        let db = setup();
        snooze(&db);
        db.mutate_thread(&mutation).unwrap();
        assert_eq!(state(&db), "cancelled");
        assert!(!db.wake_due_snoozes(ACCOUNT, due()).unwrap());
    }
}

#[test]
fn provider_trash_and_spam_cancel_instead_of_resurrecting_mail() {
    for label in ["TRASH", "SPAM"] {
        let db = setup();
        snooze(&db);
        let mut mail = message("first", "conversation", "2026-01-01T09:00:00Z", "hello");
        mail.from = "other@example.com".into();
        mail.labels = vec![label.into()];
        db.upsert_thread(ACCOUNT, &[mail]).unwrap();
        assert_eq!(state(&db), "cancelled");
        assert!(!db.wake_due_snoozes(ACCOUNT, due()).unwrap());
    }
}

#[test]
fn invalid_time_or_invalid_batch_rolls_everything_back() {
    let db = setup();
    for until in ["invalid", "2000-01-01T09:00:00Z"] {
        assert!(db.snooze_threads(&[id()], until).is_err());
    }
    assert!(db
        .snooze_threads(&[id(), "missing".into()], FUTURE)
        .is_err());
    assert!(!archived(&db));
    assert!(db.list_snooze_records(None).unwrap().is_empty());
    assert!(db.claim_mutations(ACCOUNT, 10).unwrap().is_empty());
}

#[test]
fn reschedule_and_return_undo_restore_prior_schedule_and_original_archive_state() {
    let db = setup();
    let first = snooze(&db);
    db.snooze_threads(&[id()], "2099-02-01T09:00:00Z").unwrap();
    db.restore_snoozes(&[first.clone()], &[]).unwrap();
    assert_eq!(db.list_snooze_records(None).unwrap(), vec![first.clone()]);
    db.return_snoozed_threads(&[id()]).unwrap();
    assert!(!archived(&db));
    db.restore_snoozes(&[first.clone()], &[]).unwrap();
    assert!(archived(&db));
    let mut cancelled = first;
    cancelled.state = "cancelled".into();
    db.restore_snoozes(&[cancelled.clone()], &[]).unwrap();
    assert!(!archived(&db));
    db.restore_snoozes(&[cancelled], &[id()]).unwrap();
    assert!(archived(&db));
}

#[test]
fn pending_archive_return_archive_preserves_last_requested_provider_action() {
    let db = setup();
    snooze(&db);
    db.return_snoozed_threads(&[id()]).unwrap();
    snooze(&db);
    let mutations = db.claim_mutations(ACCOUNT, 10).unwrap();
    assert_eq!(mutations.len(), 1);
    assert!(matches!(
        mutations.last().unwrap().mutation,
        ThreadMutation::Archive { value: true, .. }
    ));
}

#[test]
fn replicated_schedule_survives_missing_cache_and_never_contains_mail_content() {
    let source = setup();
    source.set_beta_features_enabled(true).unwrap();
    let item = snooze(&source);
    let payload = serde_json::json!({"schedule": item});
    assert!(!payload.to_string().contains("hello"));
    let peer = database();
    peer.adopt_account(ACCOUNT).unwrap();
    peer.materialize_entity(EntityType::ConversationSnooze, &id(), Some(&payload), false)
        .unwrap();
    assert_eq!(
        peer.snooze_refresh_ids(ACCOUNT, Utc::now()).unwrap(),
        vec!["conversation"]
    );
    assert!(peer
        .list_snoozed_page(Some(ACCOUNT), 0, 20)
        .unwrap()
        .threads
        .is_empty());
    assert!(source
        .entity_recorded(EntityType::ConversationSnooze, &id())
        .unwrap());
}

#[test]
fn synchronized_payload_rejects_identity_mismatch_invalid_dates_and_extra_content() {
    let db = setup();
    let mut item = snooze(&db);
    item.id = "other".into();
    assert!(db.upsert_synced_snooze(&item).is_err());
    item.id = id();
    item.until = "invalid".into();
    assert!(db.upsert_synced_snooze(&item).is_err());
    let payload = serde_json::json!({"schedule": item, "body": "private"});
    assert!(EntityType::ConversationSnooze
        .validate_payload(&payload)
        .is_err());
}

fn sync_into(peer: &Database, source: &Database) {
    let touched = peer
        .merge_replica_state(&source.load_replica_state().unwrap())
        .unwrap();
    peer.materialize_touched_entities(&touched).unwrap();
}

#[test]
fn schedule_reschedule_and_cancellation_replicate_without_mail_or_returning_cancelled_work() {
    let source = setup();
    source.set_beta_features_enabled(true).unwrap();
    let peer = setup();
    peer.set_beta_features_enabled(true).unwrap();
    snooze(&source);
    sync_into(&peer, &source);
    assert_eq!(state(&peer), "active");
    assert!(peer
        .list_threads(Some(ACCOUNT))
        .unwrap()
        .iter()
        .all(|thread| thread.id != id()));
    source
        .snooze_threads(&[id()], "2099-02-01T09:00:00Z")
        .unwrap();
    sync_into(&peer, &source);
    assert_eq!(
        peer.list_snooze_records(None).unwrap()[0].until,
        "2099-02-01T09:00:00+00:00"
    );
    source
        .mutate_thread(&ThreadMutation::Archive {
            thread_id: id(),
            value: true,
        })
        .unwrap();
    sync_into(&peer, &source);
    assert_eq!(state(&peer), "cancelled");
    assert!(!peer
        .wake_due_snoozes(ACCOUNT, due() + chrono::Duration::days(100))
        .unwrap());
}

#[test]
fn changes_made_while_sync_is_disabled_are_published_when_it_resumes() {
    let source = setup();
    source.set_beta_features_enabled(true).unwrap();
    let peer = setup();
    snooze(&source);
    sync_into(&peer, &source);
    source.set_beta_features_enabled(false).unwrap();
    source
        .mutate_thread(&ThreadMutation::Archive {
            thread_id: id(),
            value: true,
        })
        .unwrap();
    source.set_beta_features_enabled(true).unwrap();
    source.publish_dirty_snoozes().unwrap();
    sync_into(&peer, &source);
    assert_eq!(state(&peer), "cancelled");
}

#[test]
fn imported_return_does_not_reapply_to_provider_and_clears_legacy_pending_apply() {
    for trashed in [false, true] {
        let source = setup();
        let mut item = snooze(&source);
        item.state = "returned".into();
        let peer = database();
        peer.adopt_account(ACCOUNT).unwrap();
        peer.upsert_synced_snooze(&item).unwrap();
        assert!(peer
            .snooze_refresh_ids(ACCOUNT, Utc::now())
            .unwrap()
            .is_empty());
        let mut mail = message("first", "conversation", "2026-01-01T09:00:00Z", "hello");
        mail.from = "other@example.com".into();
        mail.labels = if trashed {
            vec!["TRASH".into()]
        } else {
            vec![]
        };
        peer.upsert_thread(ACCOUNT, &[mail.clone()]).unwrap();
        assert!(archived(&peer));
        assert!(peer.claim_mutations(ACCOUNT, 10).unwrap().is_empty());

        // Legacy pre-upgrade row with state='returned' and pending_apply=1
        // must neither trigger a refresh nor unarchive the thread on ingest.
        peer.with_connection(|conn| {
            conn.execute(
                "UPDATE conversation_snoozes SET pending_apply=1 WHERE id=?1",
                [&item.id],
            )?;
            Ok(())
        })
        .unwrap();
        assert!(peer
            .snooze_refresh_ids(ACCOUNT, Utc::now())
            .unwrap()
            .is_empty());
        peer.upsert_thread(ACCOUNT, &[mail]).unwrap();
        let pending_after: bool = peer
            .with_connection(|conn| {
                Ok(conn.query_row(
                    "SELECT pending_apply FROM conversation_snoozes WHERE id=?1",
                    [&item.id],
                    |row| row.get(0),
                )?)
            })
            .unwrap();
        assert!(!pending_after);
        assert!(archived(&peer));
        assert!(peer.claim_mutations(ACCOUNT, 10).unwrap().is_empty());
    }

    // Importing an active snooze still waits for hydration and archives on ingest.
    let source = setup();
    let item = snooze(&source);
    let peer = database();
    peer.adopt_account(ACCOUNT).unwrap();
    peer.upsert_synced_snooze(&item).unwrap();
    assert_eq!(
        peer.snooze_refresh_ids(ACCOUNT, Utc::now()).unwrap(),
        vec!["conversation"]
    );
    let mut mail = message("first", "conversation", "2026-01-01T09:00:00Z", "hello");
    mail.from = "other@example.com".into();
    mail.labels = vec!["INBOX".into()];
    peer.upsert_thread(ACCOUNT, &[mail]).unwrap();
    assert!(archived(&peer));
}

#[test]
fn peer_ingesting_archived_thread_after_return_before_cancel_keeps_it_archived() {
    let device_a = setup();
    device_a.set_beta_features_enabled(true).unwrap();
    let device_b = setup();
    device_b.set_beta_features_enabled(true).unwrap();
    let mut item = snooze(&device_a);
    sync_into(&device_b, &device_a);
    // Device A wakes the snooze and pushes "returned".
    item.until = "2020-01-01T09:00:00Z".into();
    device_a
        .with_transaction(|tx| store(tx, &item, true))
        .unwrap();
    assert!(device_a.wake_due_snoozes(ACCOUNT, Utc::now()).unwrap());
    assert_eq!(state(&device_a), "returned");
    sync_into(&device_b, &device_a);
    assert_eq!(state(&device_b), "returned");
    // User archives on Device A; Device B sees archived mail before "cancelled" replicates.
    device_a
        .apply_user_mutations(
            &[ThreadMutation::Archive {
                thread_id: id(),
                value: true,
            }],
            None,
        )
        .unwrap();
    assert_eq!(state(&device_a), "cancelled");
    let mut mail = message("first", "conversation", "2026-01-01T09:00:00Z", "hello");
    mail.from = "other@example.com".into();
    mail.labels = vec![];
    device_b.upsert_thread(ACCOUNT, &[mail]).unwrap();
    assert!(archived(&device_b));
    assert!(device_b.claim_mutations(ACCOUNT, 10).unwrap().is_empty());
}

#[test]
fn concurrent_wake_and_archive_for_same_schedule_resolve_to_cancelled_without_conflict() {
    let device_a = setup();
    device_a.set_beta_features_enabled(true).unwrap();
    let device_b = setup();
    device_b.set_beta_features_enabled(true).unwrap();
    let base = snooze(&device_a);
    sync_into(&device_b, &device_a);

    // Device A wakes and archives with lower lamport (using Z format).
    let mut cancelled = base.clone();
    cancelled.until = "2099-01-01T09:00:00Z".into();
    cancelled.state = "cancelled".into();
    device_a
        .with_transaction(|tx| store(tx, &cancelled, true))
        .unwrap();

    // Device B independently wakes with higher lamport (using +00:00 format).
    let mut returned = base;
    returned.until = "2099-01-01T09:00:00+00:00".into();
    returned.state = "returned".into();
    // Advance lamport on device B so returned would win under plain LWW.
    device_b
        .with_transaction(|tx| {
            tx.execute(
                "UPDATE sync_spaces SET lamport = lamport + 100 WHERE id = ?1",
                [crate::replicated_sync::SPACE_ID],
            )?;
            store(tx, &returned, true)
        })
        .unwrap();

    sync_into(&device_a, &device_b);
    sync_into(&device_b, &device_a);

    assert_eq!(state(&device_a), "cancelled");
    assert_eq!(state(&device_b), "cancelled");
    assert!(device_a.list_frontier_conflicts().unwrap().is_empty());
    assert!(device_b.list_frontier_conflicts().unwrap().is_empty());
    for db in [&device_a, &device_b] {
        let pending: bool = db
            .with_connection(|conn| {
                Ok(conn.query_row(
                    "SELECT pending_apply FROM conversation_snoozes WHERE id=?1",
                    [id()],
                    |row| row.get(0),
                )?)
            })
            .unwrap();
        assert!(!pending);
    }
}

#[test]
fn concurrent_active_and_returned_for_same_schedule_resolve_to_returned_without_conflict() {
    let device_a = setup();
    device_a.set_beta_features_enabled(true).unwrap();
    let device_b = setup();
    device_b.set_beta_features_enabled(true).unwrap();
    let base = snooze(&device_a);
    sync_into(&device_b, &device_a);

    // Device A writes "returned" with lower lamport.
    let mut returned = base.clone();
    returned.state = "returned".into();
    device_a
        .with_transaction(|tx| store(tx, &returned, true))
        .unwrap();

    // Device B writes "active" with higher lamport (same until).
    device_b
        .with_transaction(|tx| {
            tx.execute(
                "UPDATE sync_spaces SET lamport = lamport + 100 WHERE id = ?1",
                [crate::replicated_sync::SPACE_ID],
            )?;
            store(tx, &base, true)
        })
        .unwrap();

    sync_into(&device_a, &device_b);
    sync_into(&device_b, &device_a);

    assert_eq!(state(&device_a), "returned");
    assert_eq!(state(&device_b), "returned");
    assert!(device_a.list_frontier_conflicts().unwrap().is_empty());
    assert!(device_b.list_frontier_conflicts().unwrap().is_empty());
}

#[test]
fn concurrent_reschedule_to_different_until_still_reports_frontier_conflict() {
    let device_a = setup();
    device_a.set_beta_features_enabled(true).unwrap();
    let device_b = setup();
    device_b.set_beta_features_enabled(true).unwrap();
    snooze(&device_a);
    sync_into(&device_b, &device_a);

    device_a
        .snooze_threads(&[id()], "2099-02-01T09:00:00Z")
        .unwrap();
    device_b
        .snooze_threads(&[id()], "2099-03-01T09:00:00Z")
        .unwrap();

    sync_into(&device_a, &device_b);
    sync_into(&device_b, &device_a);

    assert_eq!(device_a.list_frontier_conflicts().unwrap().len(), 1);
    assert_eq!(device_b.list_frontier_conflicts().unwrap().len(), 1);
}

#[test]
fn has_due_snoozes_filters_by_state_time_and_account_compatibility() {
    let db = setup();
    assert!(!db.has_due_snoozes(ACCOUNT, due()).unwrap());
    snooze(&db);
    assert!(!db
        .has_due_snoozes(ACCOUNT, due() - chrono::Duration::milliseconds(1))
        .unwrap());
    assert!(db.has_due_snoozes(ACCOUNT, due()).unwrap());

    // Returned and cancelled snoozes are not due.
    assert!(db.wake_due_snoozes(ACCOUNT, due()).unwrap());
    assert!(!db.has_due_snoozes(ACCOUNT, due()).unwrap());

    // Gmail ignores missing or present imap:* thread references.
    let imap_snooze = ConversationSnooze {
        id: format!("{ACCOUNT}:imap:t:1"),
        account_id: ACCOUNT.into(),
        provider_thread_id: "imap:t:1".into(),
        until: "2020-01-01T09:00:00Z".into(),
        state: "active".into(),
        message_ids: vec![],
        references: vec![],
    };
    db.with_connection(|conn| {
        conn.execute(
            "UPDATE accounts SET provider='gmail' WHERE email=?1",
            [ACCOUNT],
        )?;
        Ok(())
    })
    .unwrap();
    db.with_transaction(|tx| store(tx, &imap_snooze, false))
        .unwrap();
    assert!(!db.has_due_snoozes(ACCOUNT, Utc::now()).unwrap());

    // Converted Gmail-to-IMAP accounts ignore non-canonical missing IDs.
    let legacy = ConversationSnooze {
        id: format!("{ACCOUNT}:legacy-non-hex"),
        account_id: ACCOUNT.into(),
        provider_thread_id: "legacy-non-hex".into(),
        until: "2020-01-01T09:00:00Z".into(),
        state: "active".into(),
        message_ids: vec![],
        references: vec![],
    };
    db.with_connection(|conn| {
        conn.execute(
            "UPDATE accounts SET provider='imap', gmail_imap_converted=1 WHERE email=?1",
            [ACCOUNT],
        )?;
        Ok(())
    })
    .unwrap();
    db.with_transaction(|tx| store(tx, &legacy, false)).unwrap();
    assert!(!db.has_due_snoozes(ACCOUNT, Utc::now()).unwrap());
}

#[test]
fn apply_user_mutations_reports_snooze_cancellation_separately_from_blocks() {
    let db = setup();
    let other = message("other", "plain", "2026-01-01T09:00:00Z", "plain");
    db.upsert_thread(ACCOUNT, &[other]).unwrap();

    // Archiving a plain thread sets neither blocks nor snooze_cancelled.
    let plain_changes = db
        .apply_user_mutations(
            &[ThreadMutation::Archive {
                thread_id: format!("{ACCOUNT}:plain"),
                value: true,
            }],
            None,
        )
        .unwrap();
    assert!(plain_changes.is_empty());
    assert!(!plain_changes.snooze_cancelled);

    // Archiving an active snooze cancels it without marking blocks changed.
    snooze(&db);
    let active_changes = db
        .apply_user_mutations(
            &[ThreadMutation::Archive {
                thread_id: id(),
                value: true,
            }],
            None,
        )
        .unwrap();
    assert!(active_changes.is_empty());
    assert!(active_changes.snooze_cancelled);
    assert_eq!(state(&db), "cancelled");

    // Archiving a returned snooze also reports snooze_cancelled.
    snooze(&db);
    assert!(db.wake_due_snoozes(ACCOUNT, due()).unwrap());
    assert_eq!(state(&db), "returned");
    let returned_changes = db
        .apply_user_mutations(
            &[ThreadMutation::Archive {
                thread_id: id(),
                value: true,
            }],
            None,
        )
        .unwrap();
    assert!(returned_changes.is_empty());
    assert!(returned_changes.snooze_cancelled);
    assert_eq!(state(&db), "cancelled");

    // Archiving an already-cancelled snooze does not report a transition again.
    let repeat_changes = db
        .apply_user_mutations(
            &[ThreadMutation::Archive {
                thread_id: id(),
                value: true,
            }],
            None,
        )
        .unwrap();
    assert!(repeat_changes.is_empty());
    assert!(!repeat_changes.snooze_cancelled);
}

#[test]
fn retention_keeps_active_snoozed_mail_until_return_and_aliases_keep_the_schedule() {
    let db = setup();
    snooze(&db);
    db.set_retention_days(Some(30)).unwrap();
    db.prune_expired_threads().unwrap();
    assert!(db.get_thread(&id()).is_ok());
    let original = db.list_snooze_records(None).unwrap()[0].clone();
    let mut mail = message("first", "survivor", "2026-01-01T09:00:00Z", "hello");
    mail.from = "other@example.com".into();
    mail.labels = vec![];
    // Alias cleanup happens before ingestion. A later failure must restore
    // both the original schedule and its message references atomically.
    assert!(db
        .apply_ingested_threads_with_aliases(
            ACCOUNT,
            &[("survivor".into(), vec![mail.clone(), mail.clone()], vec![])],
            &[("conversation".into(), "survivor".into())],
        )
        .is_err());
    assert_eq!(
        db.list_snooze_records(None).unwrap(),
        vec![original.clone()]
    );
    assert!(db.get_thread(&id()).is_ok());
    db.apply_ingested_threads_with_aliases(
        ACCOUNT,
        &[("survivor".into(), vec![mail], vec![])],
        &[("conversation".into(), "survivor".into())],
    )
    .unwrap();
    let survivor = format!("{ACCOUNT}:survivor");
    let records = db.list_snooze_records(None).unwrap();
    assert_eq!(
        records
            .iter()
            .find(|item| item.id == original.id)
            .unwrap()
            .state,
        "cancelled"
    );
    let replacement = records.iter().find(|item| item.id == survivor).unwrap();
    assert_eq!(replacement.state, "active");
    assert_eq!(replacement.until, original.until);
    assert_eq!(replacement.message_ids, original.message_ids);
    assert!(db.get_thread(&survivor).unwrap().thread.archived);
}

#[test]
fn restart_preserves_the_schedule_and_queued_provider_work() {
    let path = crate::db::test_support::TempDbPath::new();
    let saved;
    {
        let db = Database::open(&path.path).unwrap();
        db.adopt_account(ACCOUNT).unwrap();
        let item = message("persisted", "conversation", "2026-01-01T09:00:00Z", "hello");
        db.upsert_thread(ACCOUNT, &[item]).unwrap();
        saved = snooze(&db);
    }
    let reopened = Database::open(&path.path).unwrap();
    assert_eq!(reopened.list_snooze_records(None).unwrap(), vec![saved]);
    assert!(archived(&reopened));
    assert_eq!(reopened.claim_mutations(ACCOUNT, 10).unwrap().len(), 1);
    assert!(reopened
        .wake_due_snoozes(ACCOUNT, due() + chrono::Duration::days(1))
        .unwrap());
    assert!(!archived(&reopened));
}

#[test]
fn a_due_schedule_not_verified_in_this_sync_round_stays_pending() {
    let db = setup();
    snooze(&db);
    assert!(!db.wake_verified_snoozes(ACCOUNT, due(), &[]).unwrap());
    assert_eq!(state(&db), "active");
    assert!(archived(&db));
}

// --- Gmail canonical hex ID <-> legacy `imap:gmail-thread:<sha256>` aliases ---

const GMAIL_ACCOUNT: &str = "joelwreed@gmail.com";
const NATIVE: &str = "1a2a924df9cb005e";
const PAST: &str = "2020-01-01T09:00:00Z";

fn legacy_provider() -> String {
    crate::provider::imap::gmail_thread_id(GMAIL_ACCOUNT, NATIVE)
}
fn canonical_id() -> String {
    format!("{GMAIL_ACCOUNT}:{NATIVE}")
}
fn legacy_id() -> String {
    format!("{GMAIL_ACCOUNT}:{}", legacy_provider())
}

fn gmail_message(
    id: &str,
    thread: &str,
    labels: &[&str],
    from: &str,
) -> crate::mime::NormalizedMessage {
    let mut item = message(id, thread, "2026-01-01T09:00:00Z", "hello");
    item.from = from.into();
    item.labels = labels.iter().map(|label| label.to_string()).collect();
    item
}

/// Converted MacBook: canonical Gmail hex thread ID.
fn converted_device() -> Database {
    let db = database();
    db.adopt_account(GMAIL_ACCOUNT).unwrap();
    db.with_connection(|conn| {
        conn.execute(
            "UPDATE accounts SET provider='imap', gmail_imap_converted=1 WHERE email=?1",
            [GMAIL_ACCOUNT],
        )?;
        conn.execute(
            "INSERT INTO imap_gmail_threads(account_id,gmail_thread_id,thread_id) VALUES(?1,?2,?2)",
            params![GMAIL_ACCOUNT, NATIVE],
        )?;
        Ok(())
    })
    .unwrap();
    db.upsert_thread(
        GMAIL_ACCOUNT,
        &[gmail_message(
            "a593b5",
            NATIVE,
            &[],
            "chadwicks@example.com",
        )],
    )
    .unwrap();
    db
}

/// Plain Gmail-over-IMAP peer: legacy hashed thread ID.
fn unconverted_peer() -> Database {
    let db = database();
    db.adopt_account(GMAIL_ACCOUNT).unwrap();
    db.with_connection(|conn| {
        conn.execute(
            "UPDATE accounts SET provider='imap', gmail_imap_converted=0 WHERE email=?1",
            [GMAIL_ACCOUNT],
        )?;
        conn.execute(
            "INSERT INTO imap_gmail_threads(account_id,gmail_thread_id,thread_id) VALUES(?1,?2,?3)",
            params![GMAIL_ACCOUNT, NATIVE, legacy_provider()],
        )?;
        Ok(())
    })
    .unwrap();
    db.upsert_thread(
        GMAIL_ACCOUNT,
        &[gmail_message(
            "imap:joelwreed@gmail.com:4251ad",
            &legacy_provider(),
            &[],
            "chadwicks@example.com",
        )],
    )
    .unwrap();
    db
}

fn legacy_snooze(until: &str, state: &str) -> ConversationSnooze {
    ConversationSnooze {
        id: legacy_id(),
        account_id: GMAIL_ACCOUNT.into(),
        provider_thread_id: legacy_provider(),
        until: until.into(),
        state: state.into(),
        message_ids: vec![
            "imap:joelwreed@gmail.com:4251ad".into(),
            "imap:joelwreed@gmail.com:5f6eae".into(),
        ],
        references: vec![],
    }
}

fn archived_gmail(db: &Database, id: &str) -> bool {
    db.get_thread(id).unwrap().thread.archived
}

fn replicate(from: &Database, to: &Database) {
    let touched = to
        .merge_replica_state(&from.load_replica_state().unwrap())
        .unwrap();
    to.materialize_touched_entities(&touched).unwrap();
}

fn scheduled_state(db: &Database, entity_id: &str) -> Option<String> {
    db.with_connection(|conn| {
        Ok(
            crate::db::sync_state::conversation_snooze_winner(conn, entity_id)?.and_then(|value| {
                value
                    .get("state")
                    .and_then(|state| state.as_str())
                    .map(str::to_string)
            }),
        )
    })
    .unwrap()
}

#[test]
fn archiving_a_canonical_gmail_thread_cancels_a_legacy_hashed_snooze_and_replicates_it() {
    let db = converted_device();
    db.set_beta_features_enabled(true).unwrap();
    db.upsert_synced_snooze(&legacy_snooze(FUTURE, "active"))
        .unwrap();
    assert_eq!(
        db.list_snooze_records(Some(GMAIL_ACCOUNT)).unwrap().len(),
        1
    );
    assert_eq!(
        db.snooze_refresh_ids(GMAIL_ACCOUNT, Utc::now()).unwrap(),
        vec![NATIVE]
    );
    assert_eq!(
        db.list_snoozed_page(Some(GMAIL_ACCOUNT), 0, 20)
            .unwrap()
            .threads
            .len(),
        1
    );

    let changes = db
        .apply_user_mutations(
            &[ThreadMutation::Archive {
                thread_id: canonical_id(),
                value: true,
            }],
            None,
        )
        .unwrap();
    assert!(changes.snooze_cancelled);
    assert_eq!(
        db.list_snooze_records(Some(GMAIL_ACCOUNT)).unwrap()[0].state,
        "cancelled"
    );
    assert_eq!(
        scheduled_state(&db, &legacy_id()).as_deref(),
        Some("cancelled")
    );
    assert_eq!(
        scheduled_state(&db, &canonical_id()).as_deref(),
        Some("cancelled")
    );
    assert!(!db.has_due_snoozes(GMAIL_ACCOUNT, due()).unwrap());
    assert!(!db.wake_due_snoozes(GMAIL_ACCOUNT, due()).unwrap());
    assert!(archived_gmail(&db, &canonical_id()));
    let mutations = db.claim_mutations(GMAIL_ACCOUNT, 10).unwrap();
    assert_eq!(mutations.len(), 1);
    assert!(matches!(
        mutations[0].mutation,
        ThreadMutation::Archive { value: true, .. }
    ));
}

#[test]
fn a_legacy_hashed_snooze_cannot_unarchive_after_the_converted_device_archives() {
    let converted = converted_device();
    let peer = unconverted_peer();
    converted.set_beta_features_enabled(true).unwrap();
    peer.set_beta_features_enabled(true).unwrap();

    // Device A creates an active schedule under the canonical ID and sets it
    // past due so it would wake immediately if cancellation did not replicate.
    let item = converted
        .snooze_threads(&[canonical_id()], FUTURE)
        .unwrap()
        .remove(0);
    let mut due_item = item.clone();
    due_item.until = PAST.into();
    converted
        .with_transaction(|tx| {
            store(tx, &due_item, true)?;
            publish_alias_schedule(tx, &legacy_id(), "active", PAST)
        })
        .unwrap();
    replicate(&converted, &peer);
    assert_eq!(
        peer.list_snooze_records(Some(GMAIL_ACCOUNT)).unwrap().len(),
        2
    );

    // Device B archives before any due wake runs.
    converted
        .apply_user_mutations(
            &[ThreadMutation::Archive {
                thread_id: canonical_id(),
                value: true,
            }],
            None,
        )
        .unwrap();
    replicate(&converted, &peer);

    assert_eq!(
        scheduled_state(&peer, &legacy_id()).as_deref(),
        Some("cancelled")
    );
    assert_eq!(
        scheduled_state(&peer, &canonical_id()).as_deref(),
        Some("cancelled")
    );
    assert!(!peer.has_due_snoozes(GMAIL_ACCOUNT, Utc::now()).unwrap());
    let verified = peer.snooze_refresh_ids(GMAIL_ACCOUNT, Utc::now()).unwrap();
    assert!(!peer
        .wake_verified_snoozes(GMAIL_ACCOUNT, Utc::now(), &verified)
        .unwrap());
    assert!(archived_gmail(&peer, &legacy_id()));
    assert!(peer.claim_mutations(GMAIL_ACCOUNT, 10).unwrap().is_empty());
}

#[test]
fn a_snooze_created_on_a_converted_device_returns_and_cancels_on_a_hashed_peer() {
    let converted = converted_device();
    let peer = unconverted_peer();
    converted.set_beta_features_enabled(true).unwrap();
    peer.set_beta_features_enabled(true).unwrap();

    let item = converted
        .snooze_threads(&[canonical_id()], FUTURE)
        .unwrap()
        .remove(0);
    // The local row on the converted device is canonical; the hashed peer
    // learns the same snooze under its own thread ID.
    assert_eq!(
        converted.list_snooze_records(Some(GMAIL_ACCOUNT)).unwrap(),
        vec![item.clone()]
    );
    assert_eq!(
        scheduled_state(&converted, &legacy_id()).as_deref(),
        Some("active")
    );
    replicate(&converted, &peer);

    assert_eq!(
        peer.snooze_refresh_ids(GMAIL_ACCOUNT, Utc::now()).unwrap(),
        vec![legacy_provider()]
    );
    assert_eq!(
        peer.list_snoozed_page(Some(GMAIL_ACCOUNT), 0, 20)
            .unwrap()
            .threads
            .len(),
        1
    );
    assert!(peer
        .wake_verified_snoozes(GMAIL_ACCOUNT, due(), &[legacy_provider()])
        .unwrap());
    assert!(!archived_gmail(&peer, &legacy_id()));
    let mutations = peer.claim_mutations(GMAIL_ACCOUNT, 10).unwrap();
    assert_eq!(mutations.len(), 1);
    assert_eq!(mutations[0].provider_thread_id, legacy_provider());
    assert!(matches!(
        mutations[0].mutation,
        ThreadMutation::Archive { value: false, .. }
    ));
    replicate(&peer, &converted);
    assert_eq!(
        scheduled_state(&converted, &canonical_id()).as_deref(),
        Some("returned")
    );
    assert_eq!(
        scheduled_state(&converted, &legacy_id()).as_deref(),
        Some("returned")
    );
}

#[test]
fn concurrent_alias_states_converge_and_never_both_wake() {
    let device_a = converted_device();
    let device_b = converted_device();
    device_a.set_beta_features_enabled(true).unwrap();
    device_b.set_beta_features_enabled(true).unwrap();

    let item = device_a
        .snooze_threads(&[canonical_id()], FUTURE)
        .unwrap()
        .remove(0);
    replicate(&device_a, &device_b);
    // Discard the initial snooze archive mutations so the assertions below
    // only observe mutations caused by waking a snooze.
    for db in [&device_a, &device_b] {
        db.with_connection(|conn| {
            conn.execute("UPDATE mutations SET state='done'", [])?;
            Ok(())
        })
        .unwrap();
    }
    let mut cancelled = item.clone();
    cancelled.state = "cancelled".into();
    device_a
        .with_transaction(|tx| store(tx, &cancelled, true))
        .unwrap();
    let returned = legacy_snooze(FUTURE, "returned");
    device_b
        .with_transaction(|tx| store(tx, &returned, true))
        .unwrap();

    replicate(&device_a, &device_b);
    replicate(&device_b, &device_a);

    for db in [&device_a, &device_b] {
        assert_eq!(
            scheduled_state(db, &canonical_id()).as_deref(),
            Some("cancelled")
        );
        assert_eq!(
            scheduled_state(db, &legacy_id()).as_deref(),
            Some("cancelled")
        );
        assert!(!db.has_due_snoozes(GMAIL_ACCOUNT, due()).unwrap());
        let verified = vec![NATIVE.to_string(), legacy_provider()];
        assert!(!db
            .wake_verified_snoozes(GMAIL_ACCOUNT, due(), &verified)
            .unwrap());
        assert!(archived_gmail(db, &canonical_id()));
        assert!(db.claim_mutations(GMAIL_ACCOUNT, 10).unwrap().is_empty());
    }
}

#[test]
fn archiving_before_pulling_a_peers_active_snooze_keeps_the_conversation_archived() {
    let device_a = unconverted_peer();
    let device_b = converted_device();
    device_a.set_beta_features_enabled(true).unwrap();
    device_b.set_beta_features_enabled(true).unwrap();

    // Device A snoozes under its legacy hashed ID but has not replicated yet.
    let active = legacy_snooze(PAST, "active");
    device_a
        .with_transaction(|tx| store(tx, &active, true))
        .unwrap();
    // Device B archives before pulling device A's active schedule.
    device_b
        .apply_user_mutations(
            &[ThreadMutation::Archive {
                thread_id: canonical_id(),
                value: true,
            }],
            None,
        )
        .unwrap();
    assert_eq!(
        scheduled_state(&device_b, &legacy_id()).as_deref(),
        Some("cancelled")
    );

    replicate(&device_b, &device_a);
    assert_eq!(
        scheduled_state(&device_a, &legacy_id()).as_deref(),
        Some("cancelled")
    );
    assert_eq!(
        scheduled_state(&device_a, &canonical_id()).as_deref(),
        Some("cancelled")
    );
    let verified = device_a
        .snooze_refresh_ids(GMAIL_ACCOUNT, Utc::now())
        .unwrap();
    assert!(!device_a
        .wake_verified_snoozes(GMAIL_ACCOUNT, Utc::now(), &verified)
        .unwrap());
    assert!(archived_gmail(&device_a, &legacy_id()));
    assert!(device_a
        .claim_mutations(GMAIL_ACCOUNT, 10)
        .unwrap()
        .is_empty());
}

#[test]
fn reopening_migrates_a_legacy_hashed_snooze_onto_a_converted_account() {
    let path = crate::db::test_support::TempDbPath::new();
    {
        let db = Database::open(&path.path).unwrap();
        db.adopt_account(GMAIL_ACCOUNT).unwrap();
        db.with_connection(|conn| {
            conn.execute(
                "UPDATE accounts SET provider='imap', gmail_imap_converted=1 WHERE email=?1",
                [GMAIL_ACCOUNT],
            )?;
            conn.execute(
                "INSERT INTO imap_gmail_threads(account_id,gmail_thread_id,thread_id) VALUES(?1,?2,?2)",
                params![GMAIL_ACCOUNT, NATIVE],
            )?;
            Ok(())
        })
        .unwrap();
        db.upsert_thread(
            GMAIL_ACCOUNT,
            &[gmail_message(
                "a593b5",
                NATIVE,
                &["INBOX", "UNREAD"],
                "chadwicks@example.com",
            )],
        )
        .unwrap();
        db.with_transaction(|tx| store(tx, &legacy_snooze(FUTURE, "active"), false))
            .unwrap();
    }
    let reopened = Database::open(&path.path).unwrap();
    assert!(reopened
        .list_all_snooze_records(Some(GMAIL_ACCOUNT))
        .unwrap()
        .iter()
        .any(|record| record.id == canonical_id()));
    assert_eq!(
        reopened.snooze_refresh_ids(GMAIL_ACCOUNT, due()).unwrap(),
        vec![NATIVE]
    );
    assert_eq!(
        reopened
            .list_snoozed_page(Some(GMAIL_ACCOUNT), 0, 20)
            .unwrap()
            .threads
            .len(),
        1
    );
    reopened
        .apply_user_mutations(
            &[ThreadMutation::Archive {
                thread_id: canonical_id(),
                value: true,
            }],
            None,
        )
        .unwrap();
    assert_eq!(
        reopened.list_snooze_records(Some(GMAIL_ACCOUNT)).unwrap()[0].state,
        "cancelled"
    );
    assert!(!reopened.wake_due_snoozes(GMAIL_ACCOUNT, due()).unwrap());
}

#[test]
fn synced_cancelled_snooze_clears_pending_unarchive_across_gmail_aliases() {
    let device_a = unconverted_peer();
    let device_b = converted_device();
    device_a.set_beta_features_enabled(true).unwrap();
    device_b.set_beta_features_enabled(true).unwrap();

    // Device B starts with an active legacy snooze mirrored on its canonical ID,
    // plus a pending Archive(false) queued when the snooze previously woke.
    let active = legacy_snooze(PAST, "active");
    device_a
        .with_transaction(|tx| store(tx, &active, true))
        .unwrap();
    replicate(&device_a, &device_b);
    // Queue Archive(false) via apply_mutation directly (simulating a snooze
    // wake rather than an explicit user unarchive that cancels locally).
    device_b
        .with_transaction(|tx| {
            Database::apply_mutation(
                tx,
                &ThreadMutation::Archive {
                    thread_id: canonical_id(),
                    value: false,
                },
            )
        })
        .unwrap();
    assert_eq!(
        device_b.claim_mutations(GMAIL_ACCOUNT, 10).unwrap().len(),
        1
    );
    // Reset back to pending to simulate an undelivered unarchive mutation.
    device_b
        .with_connection(|conn| {
            conn.execute(
                "UPDATE mutations SET state='pending', attempts=0 WHERE account_id=?1",
                [GMAIL_ACCOUNT],
            )?;
            Ok(())
        })
        .unwrap();

    // Device A cancels the snooze and replicates the cancellation.
    device_a
        .apply_user_mutations(
            &[ThreadMutation::Archive {
                thread_id: legacy_id(),
                value: true,
            }],
            None,
        )
        .unwrap();
    replicate(&device_a, &device_b);

    // The pending Archive(false) mutation on device B must be cleared.
    assert!(device_b
        .claim_mutations(GMAIL_ACCOUNT, 10)
        .unwrap()
        .is_empty());
}

#[test]
fn reconciling_an_already_cancelled_snooze_keeps_a_new_manual_unarchive() {
    let db = converted_device();
    db.with_transaction(|tx| store(tx, &legacy_snooze(PAST, "cancelled"), false))
        .unwrap();
    db.reconcile_all_snooze_aliases().unwrap();

    // Simulate an offline user moving the thread back to Inbox later.
    db.mutate_thread(&ThreadMutation::Archive {
        thread_id: canonical_id(),
        value: false,
    })
    .unwrap();
    db.reconcile_all_snooze_aliases().unwrap();

    let claimed = db.claim_mutations(GMAIL_ACCOUNT, 10).unwrap();
    assert_eq!(claimed.len(), 1);
    assert!(matches!(
        claimed[0].mutation,
        ThreadMutation::Archive { value: false, .. }
    ));
}
