use super::*;

/// Baseline facts: counters match, modseqs match, no sweep due
/// (100s < the 900s folder interval), nothing owed — a skip.
fn sweep_facts() -> MailboxSweepFacts {
    MailboxSweepFacts {
        now: 1000,
        epoch: 3,
        is_inbox: false,
        force_sweep_requested: false,
        stored: Some((2, 10, 900)),
        server_exists: 2,
        server_uidnext: 10,
        server_uidvalidity: 7,
        uidvalidity_changed: false,
        backfill_incomplete: false,
        has_expired_pins: false,
        server_modseq: Some(50),
        stored_modseq: Some((7, 50)),
    }
}

#[test]
fn unchanged_condstore_round_is_skipped_and_records_a_visit_only() {
    let facts = sweep_facts();
    let sweep = decide_mailbox_sweep(&facts);
    assert!(sweep.skip);
    assert_eq!(sweep.changed_since, Some(50));
    assert_eq!(sweep.new_last_sweep_at, 900);
    let round = skipped_round("INBOX", &facts);
    assert_eq!(
        round.mailbox_state,
        Some(("INBOX".to_string(), 2, 10, 900, 1000, 3))
    );
    assert_eq!(round.mailbox_modseq, Some((7, 50)));
    assert!(round.is_empty(), "a skip never bumps the generation");
}

#[test]
fn changed_condstore_modseq_is_incremental_and_keeps_the_sweep_clock() {
    let mut facts = sweep_facts();
    facts.stored_modseq = Some((7, 40));
    let sweep = decide_mailbox_sweep(&facts);
    assert!(!sweep.skip);
    assert_eq!(sweep.changed_since, Some(40));
    assert_eq!(sweep.new_last_sweep_at, 900);
}

#[test]
fn a_reset_server_modseq_gets_a_full_comparison_without_advancing_the_clock() {
    let mut facts = sweep_facts();
    facts.stored_modseq = Some((7, 60)); // stored ahead of the server's 50
    let sweep = decide_mailbox_sweep(&facts);
    assert!(!sweep.skip);
    assert_eq!(sweep.changed_since, None);
    assert_eq!(sweep.new_last_sweep_at, 900);
}

#[test]
fn sweep_due_forces_a_full_sweep_and_advances_the_clock() {
    let mut facts = sweep_facts();
    facts.stored = Some((2, 10, 0));
    let sweep = decide_mailbox_sweep(&facts);
    assert!(!sweep.skip);
    assert_eq!(sweep.changed_since, None);
    assert_eq!(sweep.new_last_sweep_at, 1000);
}

#[test]
fn never_synced_always_sweeps() {
    let mut facts = sweep_facts();
    facts.stored = None;
    facts.stored_modseq = None;
    let sweep = decide_mailbox_sweep(&facts);
    assert!(!sweep.counters_unchanged);
    assert!(!sweep.skip);
    assert_eq!(sweep.new_last_sweep_at, 1000);
}

#[test]
fn a_uidvalidity_change_never_skips_and_voids_the_stored_modseq() {
    let mut facts = sweep_facts();
    facts.uidvalidity_changed = true;
    let sweep = decide_mailbox_sweep(&facts);
    assert!(!sweep.skip);
    assert_eq!(sweep.changed_since, None);
}

#[test]
fn backfill_incomplete_and_expired_pins_defeat_the_gate() {
    let mut facts = sweep_facts();
    facts.backfill_incomplete = true;
    assert!(!decide_mailbox_sweep(&facts).skip);

    let mut facts = sweep_facts();
    facts.has_expired_pins = true;
    assert!(!decide_mailbox_sweep(&facts).skip);
}

#[test]
fn changed_counters_never_skip() {
    let mut facts = sweep_facts();
    facts.server_exists = 3;
    let sweep = decide_mailbox_sweep(&facts);
    assert!(!sweep.counters_unchanged);
    assert!(!sweep.skip);
}

#[test]
fn inbox_without_condstore_is_force_swept_every_poll() {
    let mut facts = sweep_facts();
    facts.is_inbox = true;
    facts.force_sweep_requested = true;
    facts.server_modseq = None;
    facts.stored_modseq = None;
    let sweep = decide_mailbox_sweep(&facts);
    assert!(!sweep.skip);
    assert_eq!(sweep.new_last_sweep_at, 1000);
}

#[test]
fn a_label_view_force_waits_for_its_own_cadence() {
    // 100s since the sweep: past neither cadence -> the force request
    // lapses and the round skips.
    let mut facts = sweep_facts();
    facts.force_sweep_requested = true;
    facts.server_modseq = None;
    facts.stored_modseq = None;
    let sweep = decide_mailbox_sweep(&facts);
    assert!(sweep.skip);

    // 400s: past the 300s label cadence, short of the 900s folder
    // sweep -> forced full sweep, sweep clock advances.
    let mut facts = sweep_facts();
    facts.force_sweep_requested = true;
    facts.server_modseq = None;
    facts.stored_modseq = None;
    facts.stored = Some((2, 10, 600));
    let sweep = decide_mailbox_sweep(&facts);
    assert!(!sweep.skip);
    assert_eq!(sweep.new_last_sweep_at, 1000);
}

#[test]
fn condstore_suppresses_the_forced_sweep() {
    let mut facts = sweep_facts();
    facts.is_inbox = true;
    facts.force_sweep_requested = true;
    let sweep = decide_mailbox_sweep(&facts);
    assert!(sweep.skip);
    assert!(!sweep.sweep_due);
}

#[test]
fn a_due_sweep_is_carried_on_the_decision() {
    let mut facts = sweep_facts();
    facts.stored = Some((2, 10, 0));
    let sweep = decide_mailbox_sweep(&facts);
    assert!(sweep.sweep_due);
}

#[test]
fn pure_arrival_eligibility_requires_contiguous_arrivals_and_local_coverage() {
    // Baseline: stored (5, 6), server (6, 7), locals are the window {3,4,5}.
    let limits = SyncLimits {
        mailbox_window: 3,
        evicts: true,
    };
    let by_uid: HashMap<u32, ()> = [3, 4, 5].into_iter().map(|uid| (uid, ())).collect();
    let eligible = |uidvalidity_changed: bool,
                    backfill_incomplete: bool,
                    has_expired_pins: bool,
                    counters_unchanged: bool,
                    sweep_due: bool,
                    stored: Option<(i64, i64, i64)>,
                    server_exists: i64,
                    server_uidnext: i64,
                    by_uid: &HashMap<u32, ()>,
                    limits: &SyncLimits| {
        pure_arrival_eligible(
            uidvalidity_changed,
            backfill_incomplete,
            has_expired_pins,
            counters_unchanged,
            sweep_due,
            stored,
            server_exists,
            server_uidnext,
            by_uid,
            limits,
        )
    };
    let base = || {
        (
            false,
            false,
            false,
            false,
            false,
            Some((5, 6, 900)),
            6,
            7,
            &by_uid,
            &limits,
        )
    };
    let (a, b, c, d, e, f, g, h, i, j) = base();
    assert_eq!(
        eligible(a, b, c, d, e, f, g, h, i, j),
        Some((5, 6)),
        "pure contiguous arrival over a full local window"
    );

    // Each defeating condition on its own.
    let (a, b, c, d, e, f, g, h, i, j) = base();
    assert_eq!(
        eligible(true, b, c, d, e, f, g, h, i, j),
        None,
        "uidvalidity reset"
    );
    let (a, b, c, d, e, f, g, h, i, j) = base();
    assert_eq!(
        eligible(a, true, c, d, e, f, g, h, i, j),
        None,
        "backfill incomplete"
    );
    let (a, b, c, d, e, f, g, h, i, j) = base();
    assert_eq!(
        eligible(a, b, true, d, e, f, g, h, i, j),
        None,
        "expired pins"
    );
    let (a, b, c, d, e, f, g, h, i, j) = base();
    assert_eq!(
        eligible(a, b, c, true, e, f, g, h, i, j),
        None,
        "counters unchanged"
    );
    let (a, b, c, d, e, f, g, h, i, j) = base();
    assert_eq!(eligible(a, b, c, d, true, f, g, h, i, j), None, "sweep due");

    // Counter shapes that are not pure arrivals.
    let (a, b, c, d, e, f, g, h, i, j) = base();
    assert_eq!(
        eligible(a, b, c, d, e, None, g, h, i, j),
        None,
        "never synced"
    );
    let (a, b, c, d, e, _, g, h, i, j) = base();
    assert_eq!(
        eligible(a, b, c, d, e, Some((0, 0, 900)), g, h, i, j),
        None,
        "stored uidnext zero"
    );
    let (a, b, c, d, e, f, _, h, i, j) = base();
    assert_eq!(
        eligible(a, b, c, d, e, f, 6, 8, i, j),
        None,
        "mixed arrival+expunge: uidnext moved further than exists"
    );
    let (a, b, c, d, e, f, g, _, i, j) = base();
    assert_eq!(
        eligible(a, b, c, d, e, f, g, 6, i, j),
        None,
        "uidnext did not advance"
    );

    // Local-coverage failures on an evicting mailbox.
    let (a, b, c, d, e, f, g, h, _, j) = base();
    let short: HashMap<u32, ()> = [4, 5].into_iter().map(|uid| (uid, ())).collect();
    assert_eq!(
        eligible(a, b, c, d, e, f, g, h, &short, j),
        None,
        "evicting mailbox holds less than its window"
    );
    let (a, b, c, d, e, f, g, h, _, j) = base();
    let past: HashMap<u32, ()> = [3, 4, 6].into_iter().map(|uid| (uid, ())).collect();
    assert_eq!(
        eligible(a, b, c, d, e, f, g, h, &past, j),
        None,
        "a local UID sits at or past the stored uidnext"
    );

    // Non-evicting mailboxes need only a non-empty view below the watermark.
    let (a, b, c, d, e, f, g, h, _, _) = base();
    let sent_limits = SyncLimits {
        mailbox_window: 3,
        evicts: false,
    };
    let one: HashMap<u32, ()> = [(5, ())].into_iter().collect();
    assert_eq!(
        eligible(a, b, c, d, e, f, g, h, &one, &sent_limits),
        Some((5, 6)),
        "non-evicting coverage does not demand a full window"
    );
}
#[test]
fn chunked_drain_keeps_the_newest_uids_below_at_and_above_the_budget() {
    let mut uids = vec![1, 2];
    assert_eq!(drain_chunked_acquisition(&mut uids, 100), 0);
    assert_eq!(uids, vec![1, 2]);

    let mut uids = vec![1, 2, 3];
    assert_eq!(drain_chunked_acquisition(&mut uids, 3), 0);
    assert_eq!(uids, vec![1, 2, 3]);

    let mut uids = vec![1, 2, 3, 4, 5];
    assert_eq!(drain_chunked_acquisition(&mut uids, 2), 3);
    assert_eq!(uids, vec![4, 5]);
}

#[test]
fn chunked_watermark_is_the_lowest_acquired_uid_with_a_uidnext_fallback() {
    assert_eq!(chunked_backfill_low_uid(Some(10), Some(5), 42), 5);
    assert_eq!(chunked_backfill_low_uid(Some(3), Some(5), 42), 3);
    assert_eq!(chunked_backfill_low_uid(None, Some(7), 42), 7);
    assert_eq!(chunked_backfill_low_uid(Some(9), None, 42), 9);
    assert_eq!(chunked_backfill_low_uid(None, None, 42), 42);
    assert_eq!(chunked_backfill_low_uid(None, None, 0), 1);
}

fn location_row(
    uidvalidity: i64,
    uid: i64,
    message_id: &str,
    labels: Option<Vec<String>>,
) -> MailboxLocation {
    MailboxLocation {
        location: ImapLocation {
            mailbox: "INBOX".to_string(),
            uidvalidity,
            uid,
            message_id: message_id.to_string(),
            flags_json: "[]".to_string(),
            modseq: None,
        },
        labels,
    }
}

fn rows_by_uid<'a>(
    rows: &'a [MailboxLocation],
    server_uidvalidity: i64,
) -> HashMap<u32, &'a MailboxLocation> {
    rows.iter()
        .filter(|row| row.location.uidvalidity == server_uidvalidity)
        .map(|row| (row.location.uid as u32, row))
        .collect()
}

fn ingest_fixture() -> IngestOutcome {
    IngestOutcome {
        label_snapshots: vec![("m9".to_string(), vec!["INBOX".to_string()])],
        gmail_threads: vec![("m9".to_string(), "t9".to_string())],
        locations: vec![ImapLocation {
            mailbox: "INBOX".to_string(),
            uidvalidity: 7,
            uid: 9,
            message_id: "m9".to_string(),
            flags_json: "[]".to_string(),
            modseq: None,
        }],
        threading_inputs: vec![ThreadingInput {
            message_id: "m9".to_string(),
            message_id_header: None,
            in_reply_to: None,
            references: None,
        }],
        new_message_ids: vec!["m9".to_string()],
    }
}

#[test]
fn prepare_folds_labels_ingest_flags_deletions_and_pin_releases_in_order() {
    let rows = vec![
        location_row(7, 1, "m1", Some(vec!["INBOX".to_string()])),
        location_row(7, 2, "m2", Some(vec!["INBOX".to_string()])),
        location_row(7, 3, "m3", Some(vec!["INBOX".to_string()])),
    ];
    let delta = MailboxDelta {
        uidvalidity_reset: false,
        new_uids: vec![9],
        flag_changed_uids: vec![2],
        deleted_uids: vec![3],
        beyond_window: 0,
    };
    let server_flags: BTreeMap<u32, Vec<String>> =
        BTreeMap::from([(2, vec!["\\Seen".to_string()])]);
    let server_labels: BTreeMap<u32, Vec<String>> = BTreeMap::from([
        (1, vec!["INBOX".to_string(), "Clients".to_string()]),
        (2, vec!["INBOX".to_string()]),
    ]);
    let effective_pins: BTreeSet<u32> = BTreeSet::from([3]);
    let prepared = prepare_sync_round(
        SyncRoundInputs {
            mailbox: "INBOX",
            server_uidvalidity: 7,
            server_exists: 3,
            server_uidnext: 10,
            new_last_sweep_at: 1000,
            now: 1000,
            epoch: 3,
            sent_backfill_low_uid: Some(None),
            server_modseq: Some(50),
            pin_releases: vec![("INBOX".to_string(), 7, 99)],
            delta: &delta,
            local_locations: &rows,
            by_uid: &rows_by_uid(&rows, 7),
            server_flags: &server_flags,
            server_labels,
            effective_pins: &effective_pins,
        },
        ingest_fixture(),
    );
    let round = prepared.round;
    assert_eq!(
        round.mailbox_state,
        Some(("INBOX".to_string(), 3, 10, 1000, 1000, 3))
    );
    assert_eq!(round.sent_backfill_low_uid, Some(None));
    assert_eq!(round.mailbox_modseq, Some((7, 50)));
    // Server-observed snapshot (m1 changed; m2 unchanged) before ingest's.
    assert_eq!(
        round.label_snapshots,
        vec![
            (
                "m1".to_string(),
                vec!["INBOX".to_string(), "Clients".to_string()]
            ),
            ("m9".to_string(), vec!["INBOX".to_string()]),
        ]
    );
    // Ingest location first, then the flag-change location.
    let location_uids: Vec<i64> = round.locations.iter().map(|l| l.uid).collect();
    assert_eq!(location_uids, vec![9, 2]);
    assert!(round.locations[1].flags_json.contains("Seen"));
    assert_eq!(round.deletions, vec![("INBOX".to_string(), 7, 3)]);
    // The caller's release precedes the pinned deletion's release.
    assert_eq!(
        round.pin_releases,
        vec![("INBOX".to_string(), 7, 99), ("INBOX".to_string(), 7, 3),]
    );
    assert_eq!(
        prepared.changed_message_ids,
        vec![
            "m1".to_string(),
            "m9".to_string(),
            "m2".to_string(),
            "m3".to_string()
        ]
    );
    assert!(prepared.dropped_message_ids.is_empty());
    assert_eq!(
        prepared.gmail_threads,
        vec![("m9".to_string(), "t9".to_string())]
    );
    assert_eq!(prepared.new_message_ids, vec!["m9".to_string()]);
    assert_eq!(prepared.threading_inputs.len(), 1);
}

#[test]
fn prepare_on_a_reset_drops_old_locations_and_ignores_server_labels() {
    let rows = vec![
        location_row(6, 1, "m1", None),
        location_row(6, 2, "m2", None),
    ];
    let delta = MailboxDelta {
        uidvalidity_reset: true,
        new_uids: vec![9],
        flag_changed_uids: vec![],
        deleted_uids: vec![],
        beyond_window: 0,
    };
    let server_labels: BTreeMap<u32, Vec<String>> =
        BTreeMap::from([(1, vec!["INBOX".to_string()])]);
    let prepared = prepare_sync_round(
        SyncRoundInputs {
            mailbox: "INBOX",
            server_uidvalidity: 7,
            server_exists: 2,
            server_uidnext: 10,
            new_last_sweep_at: 1000,
            now: 1000,
            epoch: 3,
            sent_backfill_low_uid: Some(Some(5)),
            server_modseq: None,
            pin_releases: vec![("INBOX".to_string(), 6, 1), ("INBOX".to_string(), 6, 2)],
            delta: &delta,
            local_locations: &rows,
            by_uid: &rows_by_uid(&rows, 7),
            server_flags: &BTreeMap::new(),
            server_labels,
            effective_pins: &BTreeSet::new(),
        },
        ingest_fixture(),
    );
    let round = prepared.round;
    assert_eq!(round.sent_backfill_low_uid, Some(Some(5)));
    assert_eq!(round.mailbox_modseq, None);
    assert_eq!(
        round.deletions,
        vec![("INBOX".to_string(), 6, 1), ("INBOX".to_string(), 6, 2),]
    );
    assert_eq!(
        prepared.dropped_message_ids,
        vec!["m1".to_string(), "m2".to_string()]
    );
    // Only the ingest snapshot survives a reset; server labels are void.
    assert_eq!(
        round.label_snapshots,
        vec![("m9".to_string(), vec!["INBOX".to_string()])]
    );
    assert_eq!(round.locations.len(), 1);
    assert_eq!(
        round.pin_releases,
        vec![("INBOX".to_string(), 6, 1), ("INBOX".to_string(), 6, 2),]
    );
    assert_eq!(prepared.changed_message_ids, vec!["m9".to_string()]);
}
