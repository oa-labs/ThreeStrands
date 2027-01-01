//! CONDSTORE (RFC 7162) incremental sync, and the bounded UID discovery every
//! server gets: no round searches `UID SEARCH ALL`.

use super::*;

const NOW: i64 = 1_700_000_000;

fn condstore_mailbox(messages: usize) -> FakeMailbox {
    let mut mailbox = FakeMailbox::new(100);
    mailbox.capabilities = vec!["IMAP4rev1".into(), "ENABLE".into(), "CONDSTORE".into()];
    mailbox.inbox().enable_modseq(10);
    for index in 0..messages {
        mailbox.add(&[], &message(&format!("<m{index}@condstore>"), "Hello", ""));
    }
    mailbox
}

fn take_log(log: &Arc<Mutex<Vec<(String, String)>>>, mailbox: &str) -> Vec<String> {
    let mut log = log.lock().unwrap();
    let commands = log
        .iter()
        .filter(|(selected, _)| selected == mailbox)
        .map(|(_, command)| command.clone())
        .collect();
    log.clear();
    commands
}

fn flags_of(store: &ImapStateStore, mailbox: &str, uid: i64) -> Vec<String> {
    let location = store
        .locations_in_mailbox(mailbox)
        .unwrap()
        .into_iter()
        .find(|location| location.uid == uid)
        .expect("location present");
    serde_json::from_str(&location.flags_json).unwrap()
}

fn uids_of(store: &ImapStateStore, mailbox: &str) -> Vec<i64> {
    let mut uids: Vec<i64> = store
        .locations_in_mailbox(mailbox)
        .unwrap()
        .iter()
        .map(|location| location.uid)
        .collect();
    uids.sort_unstable();
    uids
}

#[tokio::test]
async fn an_unchanged_condstore_inbox_is_skipped_without_search_or_fetch() {
    let server = Arc::new(Mutex::new(condstore_mailbox(3)));
    let (provider, store) = provider_with(server.clone());
    provider.refresh_all().await.unwrap();
    assert_eq!(store.mailbox_modseq("INBOX").unwrap(), Some((100, 13)));
    let (searches, fetches) = {
        let server = server.lock().unwrap();
        (server.search_log.clone(), server.fetch_log.clone())
    };
    take_log(&searches, "INBOX");
    take_log(&fetches, "INBOX");
    let generation = store.generation().unwrap();

    provider.refresh_all().await.unwrap();

    assert!(take_log(&searches, "INBOX").is_empty());
    assert!(take_log(&fetches, "INBOX").is_empty());
    assert_eq!(store.generation().unwrap(), generation);
    assert_eq!(store.mailbox_modseq("INBOX").unwrap(), Some((100, 13)));
}

#[tokio::test]
async fn a_condstore_flag_change_fetches_only_changed_flags() {
    let server = Arc::new(Mutex::new(condstore_mailbox(3)));
    let (provider, store) = provider_with(server.clone());
    provider.refresh_all().await.unwrap();
    let (searches, fetches) = {
        let server = server.lock().unwrap();
        (server.search_log.clone(), server.fetch_log.clone())
    };
    take_log(&searches, "INBOX");
    take_log(&fetches, "INBOX");

    server.lock().unwrap().inbox().set_flags(2, &["\\Seen"]);
    provider.refresh_all().await.unwrap();

    assert!(
        take_log(&searches, "INBOX").is_empty(),
        "a flag change moves neither EXISTS nor UIDNEXT, so no UID search runs"
    );
    let fetched = take_log(&fetches, "INBOX");
    assert_eq!(fetched.len(), 1, "{fetched:?}");
    assert!(fetched[0].contains("(CHANGEDSINCE 13)"), "{fetched:?}");
    assert_eq!(flags_of(&store, "INBOX", 2), vec!["\\Seen".to_string()]);
    assert!(flags_of(&store, "INBOX", 1).is_empty());
    assert_eq!(store.mailbox_modseq("INBOX").unwrap(), Some((100, 14)));
}

#[tokio::test]
async fn changed_flags_uses_the_compact_sparse_uid_set_not_the_whole_span() {
    let mut mailbox = condstore_mailbox(12);
    // Bulk change on the intermediate UIDs (2..=9): neither the pinned
    // UID 1 nor the recent window 10..=12 changed, but the old span fetch
    // `1:12` would have named them all anyway.
    for uid in 2..=9 {
        mailbox.inbox().set_flags(uid, &["\\Seen"]);
    }
    let server = Arc::new(Mutex::new(mailbox));
    let (provider, _store) = provider_with(server.clone());
    let fetches = server.lock().unwrap().fetch_log.clone();
    let snapshot = server.lock().unwrap().clone();
    let mut session = open_scripted_session(snapshot).await;
    // Pinned old UID 1 + recent window 10..=12 (unsorted, as a sweep set
    // assembled from pins + window could hand them over).
    let (flags, _labels) = provider
        .fetch_changed_flags(session.as_mut(), &[10, 1, 12, 11], 10)
        .await
        .unwrap();
    let _ = session.logout().await;

    let commands = take_log(&fetches, "INBOX");
    assert_eq!(commands.len(), 1, "{commands:?}");
    assert!(commands[0].contains("UID FETCH 1,10:12 "), "{commands:?}");
    assert!(!commands[0].contains("1:12"), "{commands:?}");
    assert!(commands[0].contains("(CHANGEDSINCE 10)"), "{commands:?}");
    // Only requested UIDs come back; the changed intermediates were not
    // requested and stay out.
    assert!(flags.contains_key(&1), "{flags:?}");
    assert!(!flags.contains_key(&2), "{flags:?}");
}

#[tokio::test]
async fn changed_flags_chunks_beyond_the_batch_size() {
    let server = Arc::new(Mutex::new(condstore_mailbox(0)));
    let (provider, _store) = provider_with(server.clone());
    let fetches = server.lock().unwrap().fetch_log.clone();
    let snapshot = server.lock().unwrap().clone();
    let mut session = open_scripted_session(snapshot).await;
    let uids: Vec<u32> = (1..=501).collect();
    provider
        .fetch_changed_flags(session.as_mut(), &uids, 1)
        .await
        .unwrap();
    let _ = session.logout().await;

    let commands = take_log(&fetches, "INBOX");
    assert_eq!(commands.len(), 2, "{commands:?}");
    assert!(commands[0].contains("UID FETCH 1:500 "), "{commands:?}");
    assert!(commands[1].contains("UID FETCH 501 "), "{commands:?}");
}

#[tokio::test]
async fn multi_uid_flag_fetch_uses_compact_ranges() {
    let server = Arc::new(Mutex::new(condstore_mailbox(3)));
    let (provider, _store) = provider_with(server.clone());
    let fetches = server.lock().unwrap().fetch_log.clone();
    let snapshot = server.lock().unwrap().clone();
    let mut session = open_scripted_session(snapshot).await;
    provider
        .fetch_flags(session.as_mut(), &[3, 1, 2])
        .await
        .unwrap();
    let _ = session.logout().await;

    assert_eq!(
        take_log(&fetches, "INBOX"),
        vec!["UID FETCH 1:3 (UID FLAGS)".to_string()]
    );
}

#[tokio::test]
async fn condstore_new_mail_and_expunges_are_found_without_searching_all() {
    let server = Arc::new(Mutex::new(condstore_mailbox(3)));
    let (provider, store) = provider_with(server.clone());
    provider.refresh_all().await.unwrap();
    let searches = server.lock().unwrap().search_log.clone();
    take_log(&searches, "INBOX");

    {
        let mut server = server.lock().unwrap();
        server.inbox().expunge(1);
        server.add(&[], &message("<new@condstore>", "New", ""));
    }
    provider.refresh_all().await.unwrap();

    assert_eq!(uids_of(&store, "INBOX"), vec![2, 3, 4]);
    let searched = take_log(&searches, "INBOX");
    assert!(
        searched
            .iter()
            .all(|query| !query.to_ascii_uppercase().ends_with("ALL")),
        "{searched:?}"
    );
}

#[tokio::test]
async fn a_condstore_watermark_from_another_uidvalidity_is_not_trusted() {
    let server = Arc::new(Mutex::new(condstore_mailbox(2)));
    let (provider, store) = provider_with(server.clone());
    provider.refresh_all().await.unwrap();
    assert_eq!(store.mailbox_modseq("INBOX").unwrap(), Some((100, 12)));

    // The mailbox was recreated: same counters and modseq, new UIDVALIDITY.
    server.lock().unwrap().inbox().uidvalidity = 101;
    provider.refresh_all().await.unwrap();

    let locations = store.locations_in_mailbox("INBOX").unwrap();
    assert_eq!(locations.len(), 2);
    assert!(locations.iter().all(|location| location.uidvalidity == 101));
    assert_eq!(store.mailbox_modseq("INBOX").unwrap(), Some((101, 12)));
}

#[tokio::test]
async fn a_server_modseq_rollback_forces_full_flag_comparison() {
    let server = Arc::new(Mutex::new(condstore_mailbox(2)));
    let (provider, store) = provider_with(server.clone());
    provider.refresh_all().await.unwrap();
    assert_eq!(store.mailbox_modseq("INBOX").unwrap(), Some((100, 12)));
    let fetches = server.lock().unwrap().fetch_log.clone();
    take_log(&fetches, "INBOX");

    // Keep UIDVALIDITY, EXISTS and UIDNEXT stable while the server's modseq
    // falls behind the persisted watermark.
    {
        let mut server = server.lock().unwrap();
        server.inbox().enable_modseq(4);
        server.inbox().set_flags(2, &["\\Flagged"]);
    }
    provider.refresh_all().await.unwrap();

    let commands = take_log(&fetches, "INBOX");
    assert!(!commands.is_empty());
    assert!(commands
        .iter()
        .all(|command| !command.contains("CHANGEDSINCE")));
    assert_eq!(flags_of(&store, "INBOX", 2), ["\\Flagged"]);
    assert_eq!(store.mailbox_modseq("INBOX").unwrap(), Some((100, 5)));
}

#[tokio::test]
async fn the_periodic_full_sweep_still_compares_every_flag_under_condstore() {
    let server = Arc::new(Mutex::new(condstore_mailbox(2)));
    let (mut provider, store) = provider_with(server.clone());
    provider.refresh_all().await.unwrap();
    // A change the server failed to give a new modseq.
    server.lock().unwrap().inbox().messages[0].flags = vec!["\\Flagged".into()];

    provider.refresh_all().await.unwrap();
    assert!(flags_of(&store, "INBOX", 1).is_empty(), "modseq unchanged");

    provider.now = || NOW + policy::FOLDER_SWEEP_INTERVAL_SECS;
    provider.refresh_all().await.unwrap();
    assert_eq!(flags_of(&store, "INBOX", 1), vec!["\\Flagged".to_string()]);
}

#[tokio::test]
async fn a_mailbox_without_modseqs_keeps_the_every_poll_inbox_sweep() {
    let mut mailbox = condstore_mailbox(0);
    mailbox.inbox().highestmodseq = 0;
    mailbox.add(&[], &message("<a@nomodseq>", "Hello", ""));
    let server = Arc::new(Mutex::new(mailbox));
    let (provider, store) = provider_with(server.clone());
    provider.refresh_all().await.unwrap();
    assert_eq!(store.mailbox_modseq("INBOX").unwrap(), None);

    server.lock().unwrap().inbox().messages[0].flags = vec!["\\Seen".into()];
    provider.refresh_all().await.unwrap();

    assert_eq!(flags_of(&store, "INBOX", 1), vec!["\\Seen".to_string()]);
}

#[tokio::test]
async fn uid_discovery_searches_only_the_newest_window() {
    let mut mailbox = FakeMailbox::new(100);
    for index in 0..5 {
        mailbox.add(&[], &message(&format!("<w{index}@window>"), "Hello", ""));
    }
    let server = Arc::new(Mutex::new(mailbox));
    let (mut provider, store) = provider_with(server.clone());
    provider.limits = SyncLimits {
        mailbox_window: 3,
        ..SyncLimits::inbox()
    };
    provider.refresh_all().await.unwrap();

    assert_eq!(uids_of(&store, "INBOX"), vec![3, 4, 5]);
    let searches = server.lock().unwrap().search_log.clone();
    assert_eq!(
        take_log(&searches, "INBOX"),
        vec!["UID SEARCH 3:*".to_string()]
    );

    // Newer mail ages the oldest location out of the window.
    server
        .lock()
        .unwrap()
        .add(&[], &message("<w5@window>", "Hello", ""));
    provider.refresh_all().await.unwrap();
    assert_eq!(uids_of(&store, "INBOX"), vec![4, 5, 6]);
}

#[tokio::test]
async fn retained_sent_locations_below_the_window_are_checked_by_uid() {
    let mut mailbox = FakeMailbox::new(100);
    for index in 0..3 {
        mailbox.add_to(
            "Sent",
            200,
            &[],
            &message(&format!("<s{index}@sent>"), "Sent", ""),
        );
    }
    let server = Arc::new(Mutex::new(mailbox));
    let (mut provider, store) = provider_with(server.clone());
    provider.folder_window_override = Some(3);
    provider.refresh_all().await.unwrap();
    assert_eq!(uids_of(&store, "Sent"), vec![1, 2, 3]);

    {
        let mut server = server.lock().unwrap();
        for index in 3..5 {
            server.add_to(
                "Sent",
                200,
                &[],
                &message(&format!("<s{index}@sent>"), "Sent", ""),
            );
        }
        server.folder("Sent", 200).messages.retain(|m| m.uid != 1);
        server.folder("Sent", 200).messages[0].flags = vec!["\\Flagged".into()];
    }
    let searches = server.lock().unwrap().search_log.clone();
    take_log(&searches, "Sent");
    provider.refresh_all().await.unwrap();

    // Sent keeps acquired mail beyond its window while the server has it.
    assert_eq!(uids_of(&store, "Sent"), vec![2, 3, 4, 5]);
    assert_eq!(flags_of(&store, "Sent", 2), vec!["\\Flagged".to_string()]);
    assert_eq!(
        take_log(&searches, "Sent"),
        vec![
            "UID SEARCH 2:*".to_string(),
            "UID SEARCH UID 1:2".to_string()
        ]
    );
}

fn gmail_mailbox(condstore: bool) -> FakeMailbox {
    let mut mailbox = FakeMailbox::new(1);
    mailbox.capabilities.push("X-GM-EXT-1".into());
    if condstore {
        mailbox.capabilities.push("ENABLE".into());
        mailbox.capabilities.push("CONDSTORE".into());
        mailbox.inbox().enable_modseq(50);
        mailbox.folder("All Mail", 2).enable_modseq(70);
    }
    for (folder, uidvalidity) in [("INBOX", 1), ("All Mail", 2)] {
        mailbox.add_to(
            folder,
            uidvalidity,
            &["\\Seen"],
            &message("<1@all-mail.test>", "Invoice", ""),
        );
        let entry = mailbox
            .folders
            .get_mut(folder)
            .unwrap()
            .messages
            .last_mut()
            .unwrap();
        entry.gmail_message_id = Some(1);
        entry.gmail_labels = Some(vec!["\\Inbox".into()]);
    }
    mailbox
}

fn relabel_all_mail(server: &Arc<Mutex<FakeMailbox>>, labels: &[&str]) {
    let mut server = server.lock().unwrap();
    let folder = server.folder("All Mail", 2);
    let modseq = folder.bump_modseq();
    let entry = &mut folder.messages[0];
    entry.gmail_labels = Some(labels.iter().map(|label| label.to_string()).collect());
    entry.modseq = modseq;
}

fn all_mail_labels(store: &ImapStateStore) -> Vec<String> {
    let id = store.locations_in_mailbox("All Mail").unwrap()[0]
        .message_id
        .clone();
    store.message_labels(&id).unwrap().unwrap_or_default()
}

#[tokio::test]
async fn all_mail_without_condstore_is_swept_on_the_label_cadence() {
    let server = Arc::new(Mutex::new(gmail_mailbox(false)));
    let (mut provider, store) = provider_with(server.clone());
    provider.refresh_all().await.unwrap();
    let searches = server.lock().unwrap().search_log.clone();
    take_log(&searches, "All Mail");

    relabel_all_mail(&server, &["Projects"]);
    provider.refresh_all().await.unwrap();
    assert!(take_log(&searches, "All Mail").is_empty(), "not yet due");
    assert_eq!(all_mail_labels(&store), vec!["\\Inbox".to_string()]);

    provider.now = || NOW + policy::LABEL_SWEEP_INTERVAL_SECS;
    provider.refresh_all().await.unwrap();
    assert_eq!(take_log(&searches, "All Mail").len(), 1);
    assert_eq!(all_mail_labels(&store), vec!["Projects".to_string()]);
}

#[tokio::test]
async fn all_mail_label_changes_under_condstore_are_seen_on_the_next_poll() {
    let server = Arc::new(Mutex::new(gmail_mailbox(true)));
    let (provider, store) = provider_with(server.clone());
    provider.refresh_all().await.unwrap();
    let (searches, fetches) = {
        let server = server.lock().unwrap();
        (server.search_log.clone(), server.fetch_log.clone())
    };
    take_log(&searches, "All Mail");
    take_log(&fetches, "All Mail");

    provider.refresh_all().await.unwrap();
    // Gmail's conversation-repair probes (X-GM-THRID) are separate,
    // bounded work; only flag fetches belong to the sweep.
    let flag_fetches = |fetches: &Arc<Mutex<Vec<(String, String)>>>| {
        take_log(fetches, "All Mail")
            .into_iter()
            .filter(|command| command.contains("FLAGS"))
            .collect::<Vec<_>>()
    };
    let unchanged = flag_fetches(&fetches);
    assert!(unchanged.is_empty(), "{unchanged:?}");

    relabel_all_mail(&server, &["Projects"]);
    provider.refresh_all().await.unwrap();

    assert!(take_log(&searches, "All Mail").is_empty());
    let fetched = flag_fetches(&fetches);
    assert_eq!(fetched.len(), 1, "{fetched:?}");
    assert!(
        fetched[0].contains("X-GM-LABELS) (CHANGEDSINCE 71)"),
        "{fetched:?}"
    );
    assert_eq!(all_mail_labels(&store), vec!["Projects".to_string()]);
}

// =====================================================================
// Pure-arrival fast path and the chunked-backfill UID cache.
// =====================================================================

/// The window for Sent in these tests (no `folder_window_override`).
fn sent_window() -> usize {
    SyncLimits::for_class(policy::SyncWindowClass::Sent).mailbox_window
}

#[tokio::test]
async fn pure_arrival_without_condstore_probes_only_the_stored_uidnext() {
    let mut mailbox = FakeMailbox::new(100);
    for index in 0..5 {
        mailbox.add(&[], &message(&format!("<p{index}@arrival>"), "Hello", ""));
    }
    let server = Arc::new(Mutex::new(mailbox));
    let (mut provider, store) = provider_with(server.clone());
    provider.limits = SyncLimits {
        mailbox_window: 3,
        ..SyncLimits::inbox()
    };
    provider.refresh_all().await.unwrap();
    assert_eq!(uids_of(&store, "INBOX"), vec![3, 4, 5]);
    let searches = server.lock().unwrap().search_log.clone();
    take_log(&searches, "INBOX");

    server
        .lock()
        .unwrap()
        .add(&[], &message("<p5@arrival>", "Hello", ""));
    provider.refresh_all().await.unwrap();

    // EXISTS (6) > window (3), yet the only search is the arrival probe
    // anchored at the stored UIDNEXT (6): no sequence-window search and no
    // retained-UID liveness search.
    assert_eq!(
        take_log(&searches, "INBOX"),
        vec!["UID SEARCH UID 6:*".to_string()]
    );
    // The oldest window location aged out; the remainder is exactly the
    // window, so 3 messages lie beyond it.
    assert_eq!(uids_of(&store, "INBOX"), vec![4, 5, 6]);
}

#[tokio::test]
async fn pure_arrival_with_condstore_probes_only_the_stored_uidnext() {
    let server = Arc::new(Mutex::new(condstore_mailbox(5)));
    let (mut provider, store) = provider_with(server.clone());
    provider.limits = SyncLimits {
        mailbox_window: 3,
        ..SyncLimits::inbox()
    };
    provider.refresh_all().await.unwrap();
    assert_eq!(uids_of(&store, "INBOX"), vec![3, 4, 5]);
    let searches = server.lock().unwrap().search_log.clone();
    take_log(&searches, "INBOX");

    server
        .lock()
        .unwrap()
        .add(&[], &message("<new@condstore-arrival>", "New", ""));
    provider.refresh_all().await.unwrap();

    assert_eq!(
        take_log(&searches, "INBOX"),
        vec!["UID SEARCH UID 6:*".to_string()]
    );
    assert_eq!(uids_of(&store, "INBOX"), vec![4, 5, 6]);
    assert_eq!(store.mailbox_modseq("INBOX").unwrap(), Some((100, 16)));
}

#[tokio::test]
async fn pure_arrival_on_sent_retains_below_window_without_a_liveness_search() {
    let mut mailbox = FakeMailbox::new(100);
    for index in 0..5 {
        mailbox.add_to(
            "Sent",
            200,
            &[],
            &message(&format!("<r{index}@sent>"), "Sent", ""),
        );
    }
    let server = Arc::new(Mutex::new(mailbox));
    let (mut provider, store) = provider_with(server.clone());
    provider.folder_window_override = Some(3);
    provider.sent_round_budget = Some(10);
    provider.refresh_all().await.unwrap();
    assert_eq!(uids_of(&store, "Sent"), vec![3, 4, 5]);
    let searches = server.lock().unwrap().search_log.clone();
    take_log(&searches, "Sent");

    server
        .lock()
        .unwrap()
        .add_to("Sent", 200, &[], &message("<r5@sent>", "Sent", ""));
    provider.refresh_all().await.unwrap();

    assert_eq!(
        take_log(&searches, "Sent"),
        vec!["UID SEARCH UID 6:*".to_string()],
        "no retained-UID liveness search for the below-window UID 3"
    );
    // Sent is non-evicting: UID 3 stays even though the window moved past it.
    assert_eq!(uids_of(&store, "Sent"), vec![3, 4, 5, 6]);
}

#[tokio::test]
async fn mixed_arrival_and_expunge_skips_the_probe_and_falls_back_live() {
    let mut mailbox = FakeMailbox::new(100);
    for index in 0..3 {
        mailbox.add(&[], &message(&format!("<m{index}@mixed>"), "Hello", ""));
    }
    let server = Arc::new(Mutex::new(mailbox));
    let (provider, store) = provider_with(server.clone());
    provider.refresh_all().await.unwrap();
    assert_eq!(uids_of(&store, "INBOX"), vec![1, 2, 3]);
    let searches = server.lock().unwrap().search_log.clone();
    take_log(&searches, "INBOX");

    // One expunge + two arrivals: EXISTS moves by 1, UIDNEXT by 2, so the
    // round is not a pure arrival and must not spend the probe.
    {
        let mut server = server.lock().unwrap();
        server.inbox().expunge(2);
        server.add(&[], &message("<m3@mixed>", "Hello", ""));
        server.add(&[], &message("<m4@mixed>", "Hello", ""));
    }
    provider.refresh_all().await.unwrap();

    assert_eq!(
        take_log(&searches, "INBOX"),
        vec!["UID SEARCH 1:*".to_string()]
    );
    // The expunge was not missed: UID 2 is gone, both arrivals acquired.
    assert_eq!(uids_of(&store, "INBOX"), vec![1, 3, 4, 5]);
}

#[tokio::test]
async fn a_due_sweep_forces_live_discovery_over_the_pure_arrival_probe() {
    let server = Arc::new(Mutex::new(condstore_mailbox(5)));
    let (mut provider, store) = provider_with(server.clone());
    provider.limits = SyncLimits {
        mailbox_window: 3,
        ..SyncLimits::inbox()
    };
    provider.refresh_all().await.unwrap();
    assert_eq!(uids_of(&store, "INBOX"), vec![3, 4, 5]);
    let searches = server.lock().unwrap().search_log.clone();
    take_log(&searches, "INBOX");

    server
        .lock()
        .unwrap()
        .add(&[], &message("<sweep@condstore>", "New", ""));
    provider.now = || NOW + policy::FOLDER_SWEEP_INTERVAL_SECS;
    provider.refresh_all().await.unwrap();

    // sweep_due defeats the probe: the full live window search runs instead
    // (and still acquires the arrival).
    assert_eq!(
        take_log(&searches, "INBOX"),
        vec!["UID SEARCH 4:*".to_string()]
    );
    assert_eq!(uids_of(&store, "INBOX"), vec![4, 5, 6]);
}

#[tokio::test]
async fn an_rfc3501_trap_reply_is_filtered_and_falls_back_live() {
    let mut mailbox = FakeMailbox::new(100);
    for index in 0..3 {
        mailbox.add(&[], &message(&format!("<t{index}@trap>"), "Hello", ""));
    }
    let server = Arc::new(Mutex::new(mailbox));
    let (provider, store) = provider_with(server.clone());
    provider.refresh_all().await.unwrap();
    assert_eq!(uids_of(&store, "INBOX"), vec![1, 2, 3]);
    let searches = server.lock().unwrap().search_log.clone();
    take_log(&searches, "INBOX");

    // A misbehaving server whose counters claim one pure arrival
    // (EXISTS 4, UIDNEXT 5, stored 3/4) while no UID >= 4 exists: its
    // `UID 4:*` answer is the RFC 3501 trap value, the highest UID below
    // 4 (UID 3, via the duplicate message and uidnext bump below). The
    // filter drops it, the count mismatches, and the round falls back live.
    {
        let mut server = server.lock().unwrap();
        let duplicate = server.inbox().messages[0].clone();
        server.inbox().messages.push(duplicate);
        server.inbox().uidnext = 5;
    }
    provider.refresh_all().await.unwrap();

    assert_eq!(
        take_log(&searches, "INBOX"),
        vec![
            "UID SEARCH UID 4:*".to_string(),
            "UID SEARCH 1:*".to_string()
        ]
    );
    assert_eq!(uids_of(&store, "INBOX"), vec![1, 2, 3]);
}

fn sent_backfill_fixture() -> (Arc<Mutex<FakeMailbox>>, ImapProvider, ImapStateStore) {
    let mut mailbox = FakeMailbox::new(100);
    for index in 1..=3 {
        mailbox.add_to(
            "Sent",
            200,
            &[],
            &message(&format!("<b{index}@sent>"), "Sent", ""),
        );
    }
    let server = Arc::new(Mutex::new(mailbox));
    let (mut provider, store) = provider_with(server.clone());
    provider.sent_round_budget = Some(1); // one UID per chunk
    (server, provider, store)
}

#[tokio::test]
async fn chunked_sent_backfill_searches_only_on_the_first_chunk() {
    let (server, provider, store) = sent_backfill_fixture();
    let searches = server.lock().unwrap().search_log.clone();
    let window = sent_window();

    // Chunk 1 discovers the UID list live and caches it under the counters.
    provider.refresh_all().await.unwrap();
    assert_eq!(uids_of(&store, "Sent"), vec![3]);
    assert_eq!(
        take_log(&searches, "Sent"),
        vec!["UID SEARCH 1:*".to_string()]
    );
    assert!(
        provider
            .backfill_uid_cache
            .get_if_matching("Sent", 200, 3, 4, window)
            .is_some(),
        "chunk 1 caches its UID list"
    );

    // Chunk 2 reuses the cache: zero UID SEARCH calls.
    provider.refresh_all().await.unwrap();
    assert_eq!(uids_of(&store, "Sent"), vec![2, 3]);
    assert!(
        take_log(&searches, "Sent").is_empty(),
        "chunk 2 runs no UID SEARCH"
    );

    // Chunk 3 completes the backfill and clears the cache.
    provider.refresh_all().await.unwrap();
    assert_eq!(uids_of(&store, "Sent"), vec![1, 2, 3]);
    assert!(
        take_log(&searches, "Sent").is_empty(),
        "chunk 3 runs no UID SEARCH"
    );
    assert!(
        provider
            .backfill_uid_cache
            .get_if_matching("Sent", 200, 3, 4, window)
            .is_none(),
        "the cache entry is removed once the backfill completes"
    );
}

#[tokio::test]
async fn a_new_arrival_mid_backfill_invalidates_the_cached_uid_list() {
    let (server, provider, store) = sent_backfill_fixture();
    let searches = server.lock().unwrap().search_log.clone();
    let window = sent_window();

    provider.refresh_all().await.unwrap();
    assert_eq!(uids_of(&store, "Sent"), vec![3]);
    take_log(&searches, "Sent");
    assert!(provider
        .backfill_uid_cache
        .get_if_matching("Sent", 200, 3, 4, window)
        .is_some());

    // A new arrival moves EXISTS/UIDNEXT, so the cached list no longer
    // matches and the next chunk re-discovers it live.
    server
        .lock()
        .unwrap()
        .add_to("Sent", 200, &[], &message("<b4@sent>", "Sent", ""));
    provider.refresh_all().await.unwrap();

    assert_eq!(
        take_log(&searches, "Sent"),
        vec!["UID SEARCH 1:*".to_string()],
        "the invalidated round searches live again"
    );
    assert_eq!(uids_of(&store, "Sent"), vec![3, 4]);
    assert!(
        provider
            .backfill_uid_cache
            .get_if_matching("Sent", 200, 3, 4, window)
            .is_none(),
        "the stale snapshot no longer matches"
    );
    assert!(
        provider
            .backfill_uid_cache
            .get_if_matching("Sent", 200, 4, 5, window)
            .is_some(),
        "the new round caches under the new counters"
    );
}

// =====================================================================
// LIST-STATUS (RFC 5819) multi-folder poll gating.
// =====================================================================

/// Drain the examine log, returning the examined mailbox names in order.
fn examined_mailboxes(log: &Arc<Mutex<Vec<(String, String)>>>) -> Vec<String> {
    log.lock()
        .unwrap()
        .drain(..)
        .map(|(name, _)| name)
        .collect()
}

/// Drain the LIST log.
fn list_commands(log: &Arc<Mutex<Vec<String>>>) -> Vec<String> {
    std::mem::take(&mut *log.lock().unwrap())
}

/// A LIST-STATUS + CONDSTORE server: INBOX plus one modseq'd message in
/// each named folder (UIDVALIDITY 200, 210, … in order).
fn list_status_server(folder_names: &[&str]) -> FakeMailbox {
    let mut mb = FakeMailbox::new(100);
    mb.capabilities = vec![
        "IMAP4rev1".into(),
        "ENABLE".into(),
        "CONDSTORE".into(),
        "LIST-STATUS".into(),
    ];
    mb.inbox().enable_modseq(10);
    mb.add(&[], &message("<inbox@list-status>", "Inbox", ""));
    for (index, name) in folder_names.iter().enumerate() {
        let uidvalidity = 200 + index as u32 * 10;
        mb.folder(name, uidvalidity).enable_modseq(70);
        mb.add_to(
            name,
            uidvalidity,
            &[],
            &message(&format!("<{name}@list-status>"), "Folder mail", ""),
        );
    }
    mb
}

fn forced_user_folders(names: &[&str]) -> std::collections::BTreeSet<String> {
    names.iter().map(|name| name.to_string()).collect()
}

/// Poll until a coverage epoch completes (a budget above may need several
/// polls to visit every folder once).
async fn sync_until_epoch(provider: &ImapProvider, store: &ImapStateStore) {
    for _ in 0..16 {
        provider.refresh_all().await.unwrap();
        if store.complete_walks().unwrap() > 0 {
            return;
        }
    }
    panic!("baseline coverage epoch never completed");
}

#[tokio::test]
async fn list_status_gates_idle_folders_and_examines_only_the_changed_one() {
    let names: Vec<String> = (1..=12).map(|i| format!("Folder{i:02}")).collect();
    let name_refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let server = Arc::new(Mutex::new(list_status_server(&name_refs)));
    let list_log = server.lock().unwrap().list_log.clone();
    let examine_log = server.lock().unwrap().examine_log.clone();
    let (mut provider, store) = provider_with(server.clone());
    provider.force_user_folders = Some(forced_user_folders(&name_refs));
    provider.folder_rounds_per_poll_override = Some(3);

    // Baseline, first poll: the catalog refresh's LIST-STATUS snapshot is
    // reused by the folder pass — exactly one LIST — and the budget-3
    // schedule EXAMINEs only three of the twelve folders.
    provider.refresh_all().await.unwrap();
    let lists = list_commands(&list_log);
    assert_eq!(lists.len(), 1, "one LIST round-trip: {lists:?}");
    assert!(lists[0].contains("RETURN (STATUS"), "{lists:?}");
    let examined = examined_mailboxes(&examine_log);
    assert_eq!(examined.len(), 4, "INBOX + budget-3 folders: {examined:?}");
    assert_eq!(examined[0], "INBOX");

    // Finish the baseline coverage walk, then clear the logs.
    sync_until_epoch(&provider, &store).await;
    let _ = examined_mailboxes(&examine_log);
    let _ = list_commands(&list_log);

    // Idle poll: one LIST-STATUS, no folder EXAMINE, and the walk completes
    // in this single poll because every skip stamped the current epoch.
    let walks_before = store.complete_walks().unwrap();
    provider.refresh_all().await.unwrap();
    let lists = list_commands(&list_log);
    assert_eq!(lists.len(), 1, "{lists:?}");
    assert!(lists[0].contains("RETURN (STATUS"), "{lists:?}");
    assert_eq!(
        examined_mailboxes(&examine_log),
        vec!["INBOX".to_string()],
        "an idle poll examines only INBOX"
    );
    assert_eq!(
        store.complete_walks().unwrap(),
        walks_before + 1,
        "the walk completes in one poll"
    );

    // Mutate only the last folder: it alone is EXAMINEd, its new mail lands
    // immediately, and the walk still completes in this one poll.
    server.lock().unwrap().add_to(
        "Folder12",
        310,
        &[],
        &message("<folder12-new@list-status>", "New", ""),
    );
    let _ = examined_mailboxes(&examine_log);
    let _ = list_commands(&list_log);
    let walks_before = store.complete_walks().unwrap();
    provider.refresh_all().await.unwrap();
    let lists = list_commands(&list_log);
    assert_eq!(lists.len(), 1, "{lists:?}");
    assert_eq!(
        examined_mailboxes(&examine_log),
        vec!["INBOX".to_string(), "Folder12".to_string()],
        "only the changed folder is examined"
    );
    assert_eq!(uids_of(&store, "Folder12"), vec![1, 2]);
    assert_eq!(store.complete_walks().unwrap(), walks_before + 1);
}

/// INBOX + Archive (UIDVALIDITY 200) + Junk (210) on a LIST-STATUS server,
/// both folders forced to user class. One baseline poll syncs everything;
/// the helpers return the shared server and its LIST/EXAMINE logs.
fn list_status_two_folder_setup() -> (
    ImapProvider,
    ImapStateStore,
    Arc<Mutex<FakeMailbox>>,
    Arc<Mutex<Vec<String>>>,
    Arc<Mutex<Vec<(String, String)>>>,
) {
    let server = Arc::new(Mutex::new(list_status_server(&["Archive", "Junk"])));
    let list_log = server.lock().unwrap().list_log.clone();
    let examine_log = server.lock().unwrap().examine_log.clone();
    let (mut provider, store) = provider_with(server.clone());
    provider.force_user_folders = Some(forced_user_folders(&["Archive", "Junk"]));
    (provider, store, server, list_log, examine_log)
}

#[tokio::test]
async fn list_status_never_skips_a_folder_with_expired_pins() {
    let (provider, store, _server, _list_log, examine_log) = list_status_two_folder_setup();
    provider.refresh_all().await.unwrap();

    // An expired search pin on Archive's only message: its round must run
    // to release the pin, LIST-STATUS or not. Junk stays gated.
    store
        .commit_sync_round(&SyncRoundWrite {
            pin_upserts: vec![("Archive".into(), 200, 1, NOW - policy::SEARCH_PIN_TTL - 100)],
            ..Default::default()
        })
        .unwrap();
    let _ = examined_mailboxes(&examine_log);
    provider.refresh_all().await.unwrap();
    assert_eq!(
        examined_mailboxes(&examine_log),
        vec!["INBOX".to_string(), "Archive".to_string()]
    );
}

#[tokio::test]
async fn list_status_never_skips_a_uidvalidity_change() {
    let (provider, store, server, _list_log, examine_log) = list_status_two_folder_setup();
    provider.refresh_all().await.unwrap();

    // Archive is recreated server-side: same counters, new UIDVALIDITY.
    server.lock().unwrap().folder("Archive", 200).uidvalidity = 201;
    let _ = examined_mailboxes(&examine_log);
    provider.refresh_all().await.unwrap();

    assert_eq!(
        examined_mailboxes(&examine_log),
        vec!["INBOX".to_string(), "Archive".to_string()]
    );
    let locations = store.locations_in_mailbox("Archive").unwrap();
    assert_eq!(locations.len(), 1);
    assert_eq!(locations[0].uidvalidity, 201);
}

#[tokio::test]
async fn list_status_never_skips_a_due_periodic_sweep() {
    let (mut provider, _store, _server, _list_log, examine_log) = list_status_two_folder_setup();
    provider.refresh_all().await.unwrap();

    // Past the folder sweep interval every folder is due its full sweep,
    // unchanged counters and modseqs notwithstanding.
    provider.now = || NOW + policy::FOLDER_SWEEP_INTERVAL_SECS;
    let _ = examined_mailboxes(&examine_log);
    provider.refresh_all().await.unwrap();

    let mut examined = examined_mailboxes(&examine_log);
    examined.sort();
    assert_eq!(
        examined,
        vec![
            "Archive".to_string(),
            "INBOX".to_string(),
            "Junk".to_string()
        ]
    );
}

#[tokio::test]
async fn list_status_never_skips_a_chunked_backfill_in_progress() {
    let mut mb = list_status_server(&["Archive"]);
    // Sent is chunked: three messages acquired one per poll, so after the
    // first poll its backfill is still incomplete.
    mb.folder("Sent", 300).enable_modseq(70);
    for index in 0..3 {
        mb.add_to(
            "Sent",
            300,
            &[],
            &message(&format!("<s{index}@list-status>"), "Sent", ""),
        );
    }
    let server = Arc::new(Mutex::new(mb));
    let examine_log = server.lock().unwrap().examine_log.clone();
    let (mut provider, store) = provider_with(server.clone());
    provider.force_user_folders = Some(forced_user_folders(&["Archive"]));
    provider.sent_round_budget = Some(1);

    provider.refresh_all().await.unwrap();
    assert_eq!(uids_of(&store, "Sent"), vec![3], "first chunk only");

    let _ = examined_mailboxes(&examine_log);
    provider.refresh_all().await.unwrap();
    assert_eq!(
        examined_mailboxes(&examine_log),
        vec!["INBOX".to_string(), "Sent".to_string()],
        "unchanged counters do not skip an incomplete backfill; Archive stays gated"
    );
    assert_eq!(uids_of(&store, "Sent"), vec![2, 3]);
}

#[tokio::test]
async fn list_status_falls_back_to_examine_when_status_is_omitted() {
    let mut mb = list_status_server(&["Archive", "Junk"]);
    mb.folder("Archive", 200).omit_status = true;
    let server = Arc::new(Mutex::new(mb));
    let examine_log = server.lock().unwrap().examine_log.clone();
    let (mut provider, _store) = provider_with(server.clone());
    provider.force_user_folders = Some(forced_user_folders(&["Archive", "Junk"]));
    provider.refresh_all().await.unwrap();

    let _ = examined_mailboxes(&examine_log);
    provider.refresh_all().await.unwrap();
    assert_eq!(
        examined_mailboxes(&examine_log),
        vec!["INBOX".to_string(), "Archive".to_string()],
        "no STATUS for Archive means EXAMINE; Junk is gated"
    );
}

#[tokio::test]
async fn list_status_falls_back_to_examine_for_the_selected_mailbox() {
    let (provider, _store, server, _list_log, examine_log) = list_status_two_folder_setup();
    provider.refresh_all().await.unwrap();

    // A session that has Archive selected: the server need not (and this
    // client does not) report STATUS counters for it, so the folder pass
    // examines it while Junk is gated.
    let snapshot = server.lock().unwrap().clone();
    let mut session = open_scripted_session(snapshot).await;
    session.capabilities().await.unwrap();
    session.examine("Archive").await.unwrap();
    let _ = examined_mailboxes(&examine_log);

    provider
        .refresh_folders_with(session.as_mut(), false, None)
        .await
        .unwrap();
    assert_eq!(
        examined_mailboxes(&examine_log),
        vec!["Archive".to_string()]
    );
    let _ = session.logout().await;
}

#[tokio::test]
async fn poll_inbox_never_runs_list_status() {
    let (provider, _store, _server, list_log, examine_log) = list_status_two_folder_setup();
    provider.refresh_all().await.unwrap();
    let cursor = provider.inbox_baseline().await.unwrap();

    let _ = examined_mailboxes(&examine_log);
    let _ = list_commands(&list_log);
    provider.poll_inbox(&cursor).await.unwrap();

    assert!(
        list_commands(&list_log).is_empty(),
        "poll_inbox issues no LIST at all"
    );
    assert_eq!(examined_mailboxes(&examine_log), vec!["INBOX".to_string()]);
}

#[tokio::test]
async fn without_list_status_the_examine_schedule_is_unchanged() {
    let names: Vec<String> = (1..=12).map(|i| format!("Folder{i:02}")).collect();
    let name_refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut mb = list_status_server(&name_refs);
    mb.capabilities = vec!["IMAP4rev1".into(), "ENABLE".into(), "CONDSTORE".into()];
    let server = Arc::new(Mutex::new(mb));
    let list_log = server.lock().unwrap().list_log.clone();
    let examine_log = server.lock().unwrap().examine_log.clone();
    let (mut provider, store) = provider_with(server.clone());
    provider.force_user_folders = Some(forced_user_folders(&name_refs));
    provider.folder_rounds_per_poll_override = Some(3);
    sync_until_epoch(&provider, &store).await;

    let _ = examined_mailboxes(&examine_log);
    let _ = list_commands(&list_log);
    let walks_before = store.complete_walks().unwrap();
    provider.refresh_all().await.unwrap();

    let lists = list_commands(&list_log);
    assert!(
        lists.iter().all(|command| !command.contains("RETURN")),
        "no LIST-STATUS without the capability: {lists:?}"
    );
    let examined = examined_mailboxes(&examine_log);
    let non_inbox = examined.iter().filter(|name| *name != "INBOX").count();
    assert_eq!(non_inbox, 3, "budget-3 EXAMINE schedule: {examined:?}");
    assert_eq!(
        store.complete_walks().unwrap(),
        walks_before,
        "without gating the epoch still takes several polls"
    );
}
