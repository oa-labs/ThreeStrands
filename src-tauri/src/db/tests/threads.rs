use crate::db::test_support::{clear_seed_threads, database, message};
use crate::db::threads::local_thread_id;
use crate::db::MailViewFlags;
use crate::models::{MailMessageFilter, ThreadMutation};
use chrono::Utc;

#[test]
fn reader_headers_and_a_selected_body_ignore_unrelated_body_blobs() {
    let database = database();
    let older = message(
        "reader-old",
        "reader",
        "2026-01-01T10:00:00Z",
        "Older message",
    );
    let latest = message(
        "reader-new",
        "reader",
        "2026-01-01T11:00:00Z",
        "Latest message",
    );
    database
        .apply_ingested_threads("default", &[("reader".into(), vec![older, latest], vec![])])
        .unwrap();
    let thread_id = "default:reader";
    database
        .connection()
        .unwrap()
        .execute(
            "UPDATE messages SET body_text_z = X'00' WHERE id = 'reader-old'",
            [],
        )
        .unwrap();

    let detail = database.get_reader_thread(thread_id).unwrap();
    assert_eq!(detail.messages.len(), 2);
    assert_eq!(detail.messages[0].id, "reader-old");
    assert_eq!(
        detail.messages[0].reader_preview.as_deref(),
        Some("Older message")
    );
    assert!(detail.messages.iter().all(|message| {
        message.body_pending && message.body_html.is_empty() && message.body_text.is_empty()
    }));
    let body = database
        .get_reader_message_body(thread_id, "reader-new")
        .unwrap();
    assert_eq!(body.body_text, "Latest message");
    assert!(database
        .get_reader_message_body("another-thread", "reader-new")
        .is_err());
    assert!(database
        .get_reader_message_body(thread_id, "reader-old")
        .is_err());

    database
        .connection()
        .unwrap()
        .execute(
            "UPDATE messages SET body_text = 'Legacy text', body_text_z = NULL,
                             reader_preview = NULL WHERE id = 'reader-old'",
            [],
        )
        .unwrap();
    let legacy_body = database
        .get_reader_message_body(thread_id, "reader-old")
        .unwrap();
    assert_eq!(legacy_body.body_text, "Legacy text");
}

#[test]
fn thread_messages_are_ordered_by_instant_across_time_zone_offsets() {
    let database = database();
    let thread = "mixed-offsets";
    let original = message("original", thread, "2026-02-10T20:00:00+00:00", "Original");
    let earlier_reply = message(
        "earlier-reply",
        thread,
        "2026-02-10T21:30:00+00:00",
        "Earlier reply",
    );
    let later_reply = message(
        "later-reply",
        thread,
        "2026-02-10T18:45:00-06:00",
        "Later reply",
    );
    database
        .apply_ingested_threads(
            "default",
            &[(
                thread.into(),
                vec![original, earlier_reply, later_reply],
                vec![],
            )],
        )
        .unwrap();
    let thread_id = local_thread_id("default", thread);

    for detail in [
        database.get_reader_thread(&thread_id).unwrap(),
        database.get_thread(&thread_id).unwrap(),
    ] {
        let ids: Vec<_> = detail
            .messages
            .iter()
            .map(|message| message.id.as_str())
            .collect();
        assert_eq!(ids, ["original", "earlier-reply", "later-reply"]);
    }
}

#[test]
fn mail_view_flags_follow_the_mailbox_a_thread_lands_in() {
    let database = database();
    clear_seed_threads(&database);
    let mut inbox = message("in", "inbox-thread", "2026-03-01T00:00:00Z", "hi");
    inbox.labels = vec!["INBOX".into(), "UNREAD".into()];
    let mut sent = message("out", "sent-thread", "2026-03-02T00:00:00Z", "sent");
    sent.labels = vec!["SENT".into()];
    database
        .apply_ingested_threads(
            "acct",
            &[
                ("inbox-thread".into(), vec![inbox], vec![]),
                ("sent-thread".into(), vec![sent], vec![]),
            ],
        )
        .unwrap();

    let sent_only = database
        .mail_view_flags("acct", &["sent-thread".into()])
        .unwrap();
    assert!(!sent_only.inbox);
    assert!(sent_only.sent);
    assert!(sent_only.all_mail);
    assert!(!sent_only.trash);
    assert!(!sent_only.snoozed);

    let inbox_flags = database
        .mail_view_flags("acct", &["inbox-thread".into()])
        .unwrap();
    assert!(inbox_flags.inbox);
    assert!(!inbox_flags.sent);

    let both = sent_only.union(inbox_flags);
    assert!(both.inbox && both.sent && both.all_mail);
    assert_eq!(
        database.mail_view_flags("acct", &[]).unwrap(),
        MailViewFlags::default()
    );
}

#[test]
fn mailbox_pages_report_remaining_rows() {
    let database = database();
    let first = database.list_threads_page(None, 0, 1).unwrap();
    let second = database.list_threads_page(None, 1, 1).unwrap();
    assert_eq!(first.threads.len(), 1);
    assert!(first.has_more);
    assert_eq!(second.threads.len(), 1);
    assert!(!second.has_more);
}

#[test]
fn account_inbox_counts_include_read_and_unread_threads_and_group_by_account() {
    let database = database();
    let connection = database.connection().unwrap();
    connection
        .execute(
            "UPDATE threads SET account_id = 'work@example.com' WHERE id = 'roadmap'",
            [],
        )
        .unwrap();
    connection
        .execute(
            "UPDATE threads SET unread = CASE WHEN id = 'welcome' THEN 1 ELSE 0 END",
            [],
        )
        .unwrap();
    drop(connection);

    let counts = database.list_account_inbox_counts().unwrap();
    assert_eq!((counts["default"].total, counts["default"].unread), (1, 1));
    assert_eq!(
        (
            counts["work@example.com"].total,
            counts["work@example.com"].unread
        ),
        (1, 0)
    );

    let connection = database.connection().unwrap();
    connection
        .execute("UPDATE threads SET archived = 1 WHERE id = 'roadmap'", [])
        .unwrap();
    drop(connection);
    let counts = database.list_account_inbox_counts().unwrap();
    assert_eq!((counts["default"].total, counts["default"].unread), (1, 1));
    assert!(!counts.contains_key("work@example.com"));
}

#[test]
fn deleting_a_thread_also_removes_its_search_index_row() {
    let database = database();
    let indexed: i64 = database
        .connection()
        .unwrap()
        .query_row(
            "SELECT count(*) FROM thread_search WHERE thread_id = 'welcome'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(indexed, 1);
    database.delete_thread("default", "demo-welcome").unwrap();
    let remaining: i64 = database
        .connection()
        .unwrap()
        .query_row(
            "SELECT count(*) FROM thread_search WHERE thread_id = 'welcome'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(remaining, 0);
}

#[test]
fn list_threads_page_excludes_threads_claimed_by_a_split_inbox() {
    let database = database();
    let before = database.list_threads_page(None, 0, 10).unwrap();
    assert_eq!(
        before.threads.len(),
        2,
        "welcome and roadmap are both seeded, unclaimed by any split"
    );

    // "roadmap"'s only participant is "Product Team" (see `insert_demo`),
    // which the `pattern` rule matches on the sender's normalized address.
    // Both seeded threads are account "default" (see `insert_demo`).
    database
        .create_split_inbox("Product", "pattern", "product", "default")
        .unwrap();

    let after = database.list_threads_page(None, 0, 10).unwrap();
    assert_eq!(
        database
            .cached_inbox_ids_for_diagnostics("default")
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        after
            .threads
            .iter()
            .map(|t| t.id.as_str())
            .collect::<Vec<_>>(),
        vec!["welcome"]
    );
}

#[test]
fn diagnostic_inbox_snapshot_tracks_account_membership_changes() {
    let database = database();
    let mut first = message("first", "synthetic-first", "2026-01-02T00:00:00Z", "One");
    let second = message("second", "synthetic-second", "2026-01-03T00:00:00Z", "Two");
    let account = "diagnostics@example.test";
    database.upsert_thread(account, &[first.clone()]).unwrap();
    let before = database.cached_inbox_ids_for_diagnostics(account).unwrap();

    first.labels.clear();
    database.upsert_thread(account, &[first]).unwrap();
    database.upsert_thread(account, &[second]).unwrap();
    let after = database.cached_inbox_ids_for_diagnostics(account).unwrap();

    assert_eq!(before.len(), 1);
    assert_eq!(after.len(), 1);
    assert_eq!(before.difference(&after).count(), 1);
    assert_eq!(after.difference(&before).count(), 1);
}

#[test]
fn list_threads_page_does_not_exclude_a_thread_for_another_accounts_split_rule() {
    let database = database();
    // "roadmap" (account "default") matches this rule's pattern, but the
    // rule belongs to a different account, so it must stay in the Inbox.
    database
        .create_split_inbox("Product", "pattern", "product", "other@example.com")
        .unwrap();

    let after = database.list_threads_page(None, 0, 10).unwrap();
    assert_eq!(after.threads.len(), 2);
}

#[test]
fn mailbox_unread_counts_buckets_unread_threads_by_split_and_excludes_them_from_inbox() {
    let database = database();
    let mut product_message = message(
        "product-message",
        "product-thread",
        "2026-01-02T00:00:00Z",
        "body",
    );
    product_message.from = "Team <team@product.example>".into();
    product_message.labels = vec!["INBOX".into(), "UNREAD".into()];
    database
        .upsert_thread("work@example.com", &[product_message])
        .unwrap();

    // "welcome" (seeded, unread) and the new product thread both count
    // toward the Inbox until a split inbox claims the latter.
    let before = database.mailbox_unread_counts(None).unwrap();
    assert_eq!(before.inbox, 2);
    assert!(before.splits.is_empty());

    let split = database
        .create_split_inbox("Product", "domain", "product.example", "work@example.com")
        .unwrap();
    let after = database.mailbox_unread_counts(None).unwrap();
    assert_eq!(
        after.inbox, 1,
        "the product thread moved out of the Inbox bucket"
    );
    assert_eq!(after.splits.get(&split.id), Some(&1));
}

#[test]
fn mailbox_unread_counts_ignores_a_split_rule_from_a_different_account() {
    let database = database();
    let mut product_message = message(
        "product-message",
        "product-thread",
        "2026-01-02T00:00:00Z",
        "body",
    );
    product_message.from = "Team <team@product.example>".into();
    product_message.labels = vec!["INBOX".into(), "UNREAD".into()];
    // Unread thread lives on "work@example.com"; the rule below belongs
    // to a different account and must not claim it.
    database
        .upsert_thread("work@example.com", &[product_message])
        .unwrap();
    database
        .create_split_inbox("Product", "domain", "product.example", "other@example.com")
        .unwrap();

    let counts = database.mailbox_unread_counts(None).unwrap();
    assert_eq!(
        counts.inbox, 2,
        "the product thread stays in the Inbox bucket"
    );
    assert!(counts.splits.is_empty());
}

/// Seeds one inbox thread per entry, newest first, from `sender` on
/// `account`, unread when asked.
fn seed_inbox(database: &crate::db::Database, threads: &[(&str, &str, &str, bool)]) {
    for (index, (account, thread_id, sender, unread)) in threads.iter().enumerate() {
        let mut item = message(
            &format!("{thread_id}-message"),
            thread_id,
            &format!("2026-01-{:02}T00:00:00Z", 28 - index),
            "body",
        );
        item.from = (*sender).into();
        if *unread {
            item.labels.push("UNREAD".into());
        }
        database.upsert_thread(account, &[item]).unwrap();
    }
}

#[test]
fn list_threads_page_with_split_rules_pages_through_unclaimed_threads_in_order() {
    let database = database();
    clear_seed_threads(&database);
    let claimed = "Team <team@product.example>";
    let person = "person@example.com";
    seed_inbox(
        &database,
        &[
            ("work", "a", person, false),
            ("work", "b", claimed, false),
            ("home", "c", claimed, false),
            ("work", "d", claimed, false),
            ("work", "e", person, false),
            ("work", "f", person, false),
            ("work", "g", claimed, false),
        ],
    );
    database
        .create_split_inbox("Product", "domain", "product.example", "work")
        .unwrap();

    let ids = |page: &crate::models::ThreadPage| {
        page.threads
            .iter()
            .map(|thread| thread.id.clone())
            .collect::<Vec<_>>()
    };
    let first = database.list_threads_page(None, 0, 2).unwrap();
    assert_eq!(ids(&first), ["work:a", "home:c"]);
    assert!(first.has_more);
    let second = database.list_threads_page(None, 2, 2).unwrap();
    assert_eq!(ids(&second), ["work:e", "work:f"]);
    assert!(
        !second.has_more,
        "only a claimed thread follows the last unclaimed one"
    );
    assert!(database
        .list_threads_page(None, 4, 2)
        .unwrap()
        .threads
        .is_empty());

    let work = database.list_threads_page(Some("work"), 1, 1).unwrap();
    assert_eq!(ids(&work), ["work:e"]);
    assert!(work.has_more);
    let empty = database.list_threads_page(None, 0, 0).unwrap();
    assert!(empty.threads.is_empty());
    assert!(empty.has_more);
}

#[test]
fn filtered_mailbox_pages_find_matches_beyond_the_unfiltered_first_page() {
    let database = database();
    clear_seed_threads(&database);
    let claimed = "Team <team@product.example>";
    let person = "person@example.com";
    // Newest first. Only the two oldest carry an attachment; the newest is
    // claimed by a split rule created below.
    let seeds: &[(&str, &str, &[&str], bool)] = &[
        ("t0", claimed, &["INBOX"], false),
        ("t1", person, &["INBOX", "STARRED"], false),
        ("t2", person, &["INBOX"], true),
        ("t3", person, &["INBOX", "STARRED"], true),
    ];
    for (index, (thread_id, sender, labels, attached)) in seeds.iter().enumerate() {
        let mut item = message(
            &format!("{thread_id}-message"),
            thread_id,
            &format!("2026-01-{:02}T00:00:00Z", 28 - index),
            "body",
        );
        item.from = (*sender).into();
        item.labels = labels.iter().map(|label| (*label).into()).collect();
        if *attached {
            item.attachments = vec![crate::models::MessageAttachment {
                id: "spec.pdf".into(),
                filename: "spec.pdf".into(),
                mime_type: "application/pdf".into(),
                size: 10,
                content_id: None,
                inline: false,
            }];
        }
        database.upsert_thread("work", &[item]).unwrap();
    }

    let ids = |page: &crate::models::ThreadPage| {
        page.threads
            .iter()
            .map(|thread| thread.id.clone())
            .collect::<Vec<_>>()
    };
    let attached = [MailMessageFilter::HasAttachments];

    // The old unfiltered first page holds no match for the filter.
    let unfiltered = database.list_threads_page(Some("work"), 0, 2).unwrap();
    assert_eq!(ids(&unfiltered), ["work:t0", "work:t1"]);
    assert!(unfiltered
        .threads
        .iter()
        .all(|thread| !thread.has_attachments));

    // Filtering before paging surfaces the matches beyond that page, in
    // page order, on every mailbox scope.
    let inbox = database
        .list_threads_page_filtered(Some("work"), 0, 2, &attached)
        .unwrap();
    assert_eq!(ids(&inbox), ["work:t2", "work:t3"]);
    assert!(!inbox.has_more);
    assert!(inbox.threads.iter().all(|thread| thread.has_attachments));

    let starred_first = database.list_starred_page(Some("work"), 0, 1).unwrap();
    assert_eq!(ids(&starred_first), ["work:t1"]);
    let starred = database
        .list_starred_page_filtered(Some("work"), 0, 10, &attached)
        .unwrap();
    assert_eq!(ids(&starred), ["work:t3"]);

    let all_mail = database
        .list_all_mail_page_filtered(Some("work"), 0, 10, &attached)
        .unwrap();
    assert_eq!(ids(&all_mail), ["work:t2", "work:t3"]);

    // Scopes the seeded threads do not belong to stay empty.
    assert!(database
        .list_trash_page_filtered(Some("work"), 0, 10, &attached)
        .unwrap()
        .threads
        .is_empty());
    assert!(database
        .list_sent_page_filtered(Some("work"), 0, 10, &attached)
        .unwrap()
        .threads
        .is_empty());

    // With a split rule claiming the newest thread, the streaming inbox
    // path filters the same way, and the split page keeps its own scope.
    let split = database
        .create_split_inbox("Product", "domain", "product.example", "work")
        .unwrap();
    let split_first = database.list_threads_page(Some("work"), 0, 1).unwrap();
    assert_eq!(ids(&split_first), ["work:t1"]);
    let inbox_after_split = database
        .list_threads_page_filtered(Some("work"), 0, 10, &attached)
        .unwrap();
    assert_eq!(ids(&inbox_after_split), ["work:t2", "work:t3"]);

    let split_page = database
        .list_split_inbox_page_filtered(&split.id, 0, 10, &[])
        .unwrap();
    assert_eq!(ids(&split_page), ["work:t0"]);
    let split_filtered = database
        .list_split_inbox_page_filtered(&split.id, 0, 10, &attached)
        .unwrap();
    assert!(split_filtered.threads.is_empty());
    assert!(!split_filtered.has_more);
}

#[test]
fn mailbox_counts_cover_read_and_unread_inbox_threads_with_and_without_rules() {
    let database = database();
    clear_seed_threads(&database);
    let claimed = "Team <team@product.example>";
    let person = "person@example.com";
    seed_inbox(
        &database,
        &[
            ("work", "a", person, true),
            ("work", "b", claimed, true),
            ("work", "c", claimed, false),
            ("home", "d", claimed, true),
            ("home", "e", person, false),
        ],
    );
    let plain = database.mailbox_unread_counts(None).unwrap();
    assert_eq!(plain.inbox, 3);
    assert_eq!(plain.inbox_total, 5);
    assert!(plain.splits.is_empty());
    assert_eq!(
        database.mailbox_unread_counts(Some("home")).unwrap().inbox,
        1
    );

    let split = database
        .create_split_inbox("Product", "domain", "product.example", "work")
        .unwrap();
    let all = database.mailbox_unread_counts(None).unwrap();
    assert_eq!(all.inbox, 2, "work:a and home:d, which no home rule claims");
    assert_eq!(
        all.inbox_total,
        database
            .list_threads_page(None, 0, 50)
            .unwrap()
            .threads
            .len() as i64
    );
    assert_eq!(all.split_totals.get(&split.id), Some(&2));
    assert_eq!(
        all.splits.get(&split.id),
        Some(&1),
        "the read work:c is not counted"
    );
    let home = database.mailbox_unread_counts(Some("home")).unwrap();
    assert_eq!(home.inbox_total, 2);
    assert!(home.split_totals.is_empty());
    assert_eq!(home.inbox, 1);
    assert!(home.splits.is_empty());
    let work = database.mailbox_unread_counts(Some("work")).unwrap();
    assert_eq!(work.inbox, 1);
    assert_eq!(work.splits.get(&split.id), Some(&1));
    assert_eq!(work.inbox_total, 1);
    assert_eq!(work.split_totals.get(&split.id), Some(&2));

    let overlapping = database
        .create_split_inbox("Team", "pattern", "team@product.example", "work")
        .unwrap();
    let read = local_thread_id("work", "c");
    database
        .mutate_thread(&ThreadMutation::Archive {
            thread_id: read,
            value: true,
        })
        .unwrap();
    let work = database.mailbox_unread_counts(Some("work")).unwrap();
    assert_eq!(work.inbox_total, 1);
    for id in [&split.id, &overlapping.id] {
        assert_eq!(work.split_totals.get(id), Some(&1));
        assert_eq!(
            database
                .list_split_inbox_page(id, 0, 50)
                .unwrap()
                .threads
                .len(),
            1
        );
    }
}

#[test]
fn thread_summary_round_trips_through_get_thread() {
    let database = database();
    let before = database.get_thread("welcome").unwrap().thread;
    assert_eq!(before.summary, None);
    assert_eq!(before.summary_generated_at, None);

    assert!(database
        .set_thread_summary(
            "welcome",
            "- Point one\n- Point two",
            "2026-03-05T16:30:00Z",
            &before.last_message_at,
            Some("2026-03-04T09:00:00Z"),
        )
        .unwrap());

    let after = database.get_thread("welcome").unwrap().thread;
    assert_eq!(after.summary.as_deref(), Some("- Point one\n- Point two"));
    assert_eq!(
        after.summary_generated_at.as_deref(),
        Some("2026-03-05T16:30:00Z")
    );
    assert_eq!(
        after.summary_revision.as_deref(),
        Some(before.last_message_at.as_str())
    );
    assert_eq!(
        after.summary_focus_from.as_deref(),
        Some("2026-03-04T09:00:00Z")
    );
}

#[test]
fn a_summary_for_an_older_revision_never_replaces_a_newer_one() {
    let database = database();
    let save = |summary: &str, revision: &str| {
        database
            .set_thread_summary("welcome", summary, "2026-03-05T16:30:00Z", revision, None)
            .unwrap()
    };
    assert!(save("newer", "2026-03-02T00:00:00Z"));
    // A slower request that read the thread before the newer message.
    assert!(!save("older", "2026-03-01T00:00:00Z"));
    // Regenerating for the same revision still replaces it.
    assert!(save("regenerated", "2026-03-02T00:00:00Z"));
    let thread = database.get_thread("welcome").unwrap().thread;
    assert_eq!(thread.summary.as_deref(), Some("regenerated"));
    assert_eq!(
        thread.summary_revision.as_deref(),
        Some("2026-03-02T00:00:00Z")
    );
}

#[test]
fn prune_expired_threads_is_a_noop_when_retention_is_unlimited() {
    let database = database();
    database.set_retention_days(None).unwrap();
    database
        .upsert_thread(
            "work@example.com",
            &[message("m1", "t1", "2000-01-01T00:00:00Z", "body")],
        )
        .unwrap();
    let removed = database.prune_expired_threads().unwrap();
    assert_eq!(removed, 0);
    assert!(database
        .list_threads(None)
        .unwrap()
        .iter()
        .any(|t| t.id == "work@example.com:t1"));
}

#[test]
fn prune_expired_threads_removes_only_old_unstarred_threads() {
    let database = database();
    clear_seed_threads(&database);
    database
        .upsert_thread(
            "work@example.com",
            &[message("m1", "t1", "2000-01-01T00:00:00Z", "body")],
        )
        .unwrap();
    database
        .upsert_thread(
            "work@example.com",
            &[message("m2", "t2", &Utc::now().to_rfc3339(), "body")],
        )
        .unwrap();
    database.set_retention_days(Some(30)).unwrap();
    let removed = database.prune_expired_threads().unwrap();
    assert_eq!(removed, 1);
    let threads = database.list_threads(None).unwrap();
    assert!(!threads.iter().any(|t| t.id == "work@example.com:t1"));
    assert!(threads.iter().any(|t| t.id == "work@example.com:t2"));
}

#[test]
fn pruning_trash_and_archived_mail_uses_newest_message_age_and_star_rules() {
    for retention in [None, Some(30), Some(90), Some(365)] {
        let database = database();
        clear_seed_threads(&database);
        database.set_retention_days(retention).unwrap();
        let mut expected_removed = 0;
        for archived in [false, true] {
            for trashed in [false, true] {
                for starred in [false, true] {
                    for recent_reply in [false, true] {
                        let id = format!("a{archived}-t{trashed}-s{starred}-r{recent_reply}");
                        let old = message(
                            &format!("{id}-old"),
                            &id,
                            "2000-01-01T00:00:00Z",
                            "old body",
                        );
                        let mut messages = vec![old];
                        if recent_reply {
                            messages.push(message(
                                &format!("{id}-new"),
                                &id,
                                &Utc::now().to_rfc3339(),
                                "new body",
                            ));
                        }
                        database
                            .upsert_thread("work@example.com", &messages)
                            .unwrap();
                        let thread_id = format!("work@example.com:{id}");
                        for mutation in [
                            ThreadMutation::Archive {
                                thread_id: thread_id.clone(),
                                value: archived,
                            },
                            ThreadMutation::Trash {
                                thread_id: thread_id.clone(),
                                value: trashed,
                            },
                            ThreadMutation::Star {
                                thread_id,
                                value: starred,
                            },
                        ] {
                            database.mutate_thread(&mutation).unwrap();
                        }
                        if retention.is_some() && !recent_reply && (!starred || trashed) {
                            expected_removed += 1;
                        }
                    }
                }
            }
        }
        assert_eq!(database.prune_expired_threads().unwrap(), expected_removed);

        let connection = database.connection().unwrap();
        for archived in [false, true] {
            for trashed in [false, true] {
                for starred in [false, true] {
                    for recent_reply in [false, true] {
                        let thread_id = format!(
                            "work@example.com:a{archived}-t{trashed}-s{starred}-r{recent_reply}"
                        );
                        let removed = retention.is_some() && !recent_reply && (!starred || trashed);
                        for table in ["threads", "messages", "thread_search"] {
                            let column = if table == "threads" {
                                "id"
                            } else {
                                "thread_id"
                            };
                            let count: i64 = connection
                                .query_row(
                                    &format!("SELECT COUNT(*) FROM {table} WHERE {column}=?1"),
                                    [&thread_id],
                                    |row| row.get(0),
                                )
                                .unwrap();
                            let expected = if removed {
                                0
                            } else if table == "messages" && recent_reply {
                                2
                            } else {
                                1
                            };
                            assert_eq!(
                                count, expected,
                                "{table}: {thread_id}, retention {retention:?}"
                            );
                        }
                    }
                }
            }
        }
        drop(connection);
        assert_eq!(database.prune_expired_threads().unwrap(), 0);
    }
}

#[test]
fn prune_expired_threads_keeps_starred_threads_regardless_of_age() {
    let database = database();
    clear_seed_threads(&database);
    database
        .upsert_thread(
            "work@example.com",
            &[message("m1", "t1", "2000-01-01T00:00:00Z", "body")],
        )
        .unwrap();
    database
        .mutate_thread(&ThreadMutation::Star {
            thread_id: "work@example.com:t1".into(),
            value: true,
        })
        .unwrap();
    database.set_retention_days(Some(30)).unwrap();
    let removed = database.prune_expired_threads().unwrap();
    assert_eq!(removed, 0);
    assert!(database
        .list_threads(None)
        .unwrap()
        .iter()
        .any(|t| t.id == "work@example.com:t1"));
}

#[test]
fn pruning_a_thread_also_removes_its_search_index_row() {
    let database = database();
    database
        .upsert_thread(
            "work@example.com",
            &[message("m1", "t1", "2000-01-01T00:00:00Z", "body")],
        )
        .unwrap();
    let indexed: i64 = database
        .connection()
        .unwrap()
        .query_row(
            "SELECT count(*) FROM thread_search WHERE thread_id = 'work@example.com:t1'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(indexed, 1);
    database.set_retention_days(Some(30)).unwrap();
    database.prune_expired_threads().unwrap();
    let remaining: i64 = database
        .connection()
        .unwrap()
        .query_row(
            "SELECT count(*) FROM thread_search WHERE thread_id = 'work@example.com:t1'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(remaining, 0);
}

#[test]
fn list_threads_merges_by_default_and_filters_when_scoped() {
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
            &[message("m2", "t2", "2026-01-02T00:00:00Z", "body")],
        )
        .unwrap();

    let merged = database.list_threads(None).unwrap();
    assert!(merged.iter().any(|t| t.id == "work@example.com:t1"));
    assert!(merged.iter().any(|t| t.id == "personal@example.com:t2"));

    let scoped = database.list_threads(Some("work@example.com")).unwrap();
    assert_eq!(scoped.len(), 1);
    assert_eq!(scoped[0].id, "work@example.com:t1");
    assert_eq!(scoped[0].account_id, "work@example.com");
}

#[test]
fn list_all_mail_excludes_trash_but_keeps_archived() {
    let database = database();
    database
        .upsert_thread(
            "work@example.com",
            &[message("m1", "inbox", "2026-01-01T00:00:00Z", "body")],
        )
        .unwrap();
    database
        .upsert_thread(
            "work@example.com",
            &[message("m2", "archived", "2026-01-02T00:00:00Z", "body")],
        )
        .unwrap();
    database
        .upsert_thread(
            "work@example.com",
            &[message("m3", "trashed", "2026-01-03T00:00:00Z", "body")],
        )
        .unwrap();
    database
        .mutate_thread(&ThreadMutation::Archive {
            thread_id: "work@example.com:archived".into(),
            value: true,
        })
        .unwrap();
    database
        .mutate_thread(&ThreadMutation::Trash {
            thread_id: "work@example.com:trashed".into(),
            value: true,
        })
        .unwrap();

    let all_mail = database.list_all_mail(None).unwrap();
    let ids: Vec<_> = all_mail.iter().map(|t| t.id.as_str()).collect();
    assert!(ids.contains(&"work@example.com:inbox"));
    assert!(ids.contains(&"work@example.com:archived"));
    assert!(!ids.contains(&"work@example.com:trashed"));
}

#[test]
fn list_trash_only_returns_trashed_threads() {
    let database = database();
    database
        .upsert_thread(
            "work@example.com",
            &[message("m1", "inbox", "2026-01-01T00:00:00Z", "body")],
        )
        .unwrap();
    database
        .upsert_thread(
            "work@example.com",
            &[message("m2", "trashed", "2026-01-02T00:00:00Z", "body")],
        )
        .unwrap();
    database
        .mutate_thread(&ThreadMutation::Trash {
            thread_id: "work@example.com:trashed".into(),
            value: true,
        })
        .unwrap();

    let trash = database.list_trash(None).unwrap();
    assert_eq!(trash.len(), 1);
    assert_eq!(trash[0].id, "work@example.com:trashed");

    let scoped = database.list_trash(Some("personal@example.com")).unwrap();
    assert!(scoped.is_empty());
}

#[test]
fn list_sent_page_returns_conversations_with_a_sent_message_newest_activity_first() {
    let database = database();
    clear_seed_threads(&database);
    let sent = |id: &str, thread: &str, date: &str| {
        let mut message = message(id, thread, date, "body");
        message.from = "work@example.com".into();
        message.labels = vec!["SENT".into()];
        message
    };
    // Only received mail: never in Sent.
    database
        .upsert_thread(
            "work@example.com",
            &[message("m1", "received", "2026-01-05T00:00:00Z", "body")],
        )
        .unwrap();
    // Sent alone, and archived out of the Inbox: still in Sent.
    database
        .upsert_thread(
            "work@example.com",
            &[sent("m2", "sent-only", "2026-01-02T00:00:00Z")],
        )
        .unwrap();
    // Sent, then a reply arrived later: ordered by that latest activity.
    database
        .upsert_thread(
            "work@example.com",
            &[
                sent("m3", "replied", "2026-01-01T00:00:00Z"),
                message("m4", "replied", "2026-01-03T00:00:00Z", "reply"),
            ],
        )
        .unwrap();
    // Sent, then trashed: belongs to Trash, not Sent.
    database
        .upsert_thread(
            "work@example.com",
            &[sent("m5", "trashed", "2026-01-04T00:00:00Z")],
        )
        .unwrap();
    database
        .mutate_thread(&ThreadMutation::Trash {
            thread_id: "work@example.com:trashed".into(),
            value: true,
        })
        .unwrap();
    // Another account's sent mail is scoped out by the account filter.
    database
        .upsert_thread(
            "personal@example.com",
            &[sent("m6", "elsewhere", "2026-01-06T00:00:00Z")],
        )
        .unwrap();

    let page = database
        .list_sent_page(Some("work@example.com"), 0, 10)
        .unwrap();
    let ids: Vec<_> = page.threads.iter().map(|t| t.id.as_str()).collect();
    assert_eq!(
        ids,
        vec!["work@example.com:replied", "work@example.com:sent-only"]
    );
    assert!(!page.has_more);

    let merged = database.list_sent_page(None, 0, 10).unwrap();
    assert_eq!(merged.threads[0].id, "personal@example.com:elsewhere");
    assert_eq!(merged.threads.len(), 3);

    let first = database
        .list_sent_page(Some("work@example.com"), 0, 1)
        .unwrap();
    assert_eq!(first.threads.len(), 1);
    assert!(first.has_more);
}

#[test]
fn a_label_merely_containing_sent_does_not_put_a_conversation_in_sent() {
    let database = database();
    clear_seed_threads(&database);
    let mut lookalike = message("m1", "lookalike", "2026-01-01T00:00:00Z", "body");
    lookalike.labels = vec!["INBOX".into(), "Label_SENT_ITEMS".into(), "UNSENT".into()];
    database
        .upsert_thread("work@example.com", &[lookalike])
        .unwrap();
    assert!(database
        .list_sent_page(None, 0, 10)
        .unwrap()
        .threads
        .is_empty());
}

#[test]
fn starred_pages_and_totals_include_read_and_archived_but_exclude_spam_and_trash() {
    let database = database();
    clear_seed_threads(&database);
    let connection = database.connection().unwrap();
    for (id, account, starred, archived, trashed, unread, labels) in [
        ("read", "work", true, false, false, false, "[]"),
        ("archived", "work", true, true, false, true, "[]"),
        ("trash", "work", true, true, true, false, "[]"),
        ("spam", "work", true, false, false, true, "[\"SPAM\"]"),
        ("unstarred", "work", false, false, false, true, "[]"),
        ("personal", "personal", true, true, false, false, "[]"),
    ] {
        connection.execute(
            "INSERT INTO threads (id, provider_thread_id, account_id, subject, snippet, participants_json, last_message_at, last_received_at, unread, starred, archived, trashed, labels_json) VALUES (?1, ?1, ?2, '', '', '[]', '2026-11-01', ?1, ?3, ?4, ?5, ?6, ?7)",
            rusqlite::params![id, account, unread, starred, archived, trashed, labels],
        ).unwrap();
    }
    drop(connection);
    let first = database.list_starred_page(Some("work"), 0, 1).unwrap();
    assert_eq!(first.threads[0].id, "read");
    assert!(first.has_more);
    let second = database.list_starred_page(Some("work"), 1, 1).unwrap();
    assert_eq!(second.threads[0].id, "archived");
    assert!(!second.has_more);
    assert_eq!(
        database
            .mailbox_unread_counts(Some("work"))
            .unwrap()
            .starred,
        2
    );
    assert_eq!(
        database
            .list_starred_page(None, 0, 50)
            .unwrap()
            .threads
            .len(),
        3
    );
    assert_eq!(database.mailbox_unread_counts(None).unwrap().starred, 3);
    assert_eq!(
        database
            .mailbox_unread_counts(Some("missing"))
            .unwrap()
            .starred,
        0
    );
}
