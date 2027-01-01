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
