//! Stage 4 efficiency-budget workloads: repeatable scripted-server
//! workloads asserting numeric wire budgets (command counts, fetched
//! body bytes, duplicate body acquisitions) across three capability
//! profiles. The counters live on `FakeMailbox` (`WireTelemetry` in
//! `tests/mod.rs`); every workload also inherits the unconditional
//! invariants — no `UID SEARCH ... ALL`, no non-PEEK body fetch — via
//! [`EfficiencyBudget::assert_within`].
//!
//! Slice 1 covers four workloads: no-change steady-state poll,
//! overlapping labels + All Mail dedup + lazy attachments, bulk flag
//! changes + pure arrivals, and UIDVALIDITY reset. Large All Mail
//! backfill / foreground progress and lifecycle / multi-account
//! workloads are later slices (see `docs/imap-next.md`).

use super::*;
use crate::provider::imap::settings::AttachmentDownloadMode;
use base64::{engine::general_purpose::STANDARD as B64, Engine};

/// The three server capability profiles every workload runs against.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ServerProfile {
    /// IMAP4rev1 only: no CONDSTORE, no LIST-STATUS, no X-GM-EXT-1.
    Plain,
    /// IMAP4rev1 + ENABLE + CONDSTORE + LIST-STATUS.
    CondstoreListStatus,
    /// CondstoreListStatus + X-GM-EXT-1 (native Gmail labels).
    GmailExt,
}

impl ServerProfile {
    fn capabilities(&self) -> Vec<String> {
        match self {
            ServerProfile::Plain => vec!["IMAP4rev1".into()],
            ServerProfile::CondstoreListStatus => vec![
                "IMAP4rev1".into(),
                "ENABLE".into(),
                "CONDSTORE".into(),
                "LIST-STATUS".into(),
            ],
            ServerProfile::GmailExt => vec![
                "IMAP4rev1".into(),
                "ENABLE".into(),
                "CONDSTORE".into(),
                "LIST-STATUS".into(),
                "X-GM-EXT-1".into(),
            ],
        }
    }
    fn enables_modseq(&self) -> bool {
        !matches!(self, ServerProfile::Plain)
    }
    fn is_gmail(&self) -> bool {
        matches!(self, ServerProfile::GmailExt)
    }
}

/// Optional per-workload ceilings over a [`WireTelemetry`] snapshot (or a
/// `delta_since` slice of one). `None` means unbounded — except the two
/// unconditional invariants `assert_within` always enforces.
#[derive(Clone, Copy, Debug, Default)]
struct EfficiencyBudget {
    max_total_commands: Option<usize>,
    max_list_plain: Option<usize>,
    max_list_status: Option<usize>,
    max_examine: Option<usize>,
    max_uid_search: Option<usize>,
    max_uid_fetch_flags: Option<usize>,
    max_uid_fetch_identity: Option<usize>,
    max_uid_fetch_bodystructure: Option<usize>,
    max_uid_fetch_body_full: Option<usize>,
    max_uid_fetch_body_part: Option<usize>,
    max_fetched_body_bytes: Option<usize>,
    max_duplicate_body_acquisitions: Option<usize>,
}

fn budget_check(violations: &mut Vec<String>, name: &str, value: usize, max: Option<usize>) {
    if let Some(max) = max {
        if value > max {
            violations.push(format!("{name}={value} exceeds budget {max}"));
        }
    }
}

impl EfficiencyBudget {
    /// Assert `actual` stays within every set ceiling, and unconditionally
    /// assert no `UID SEARCH ... ALL` and no non-PEEK body fetch was
    /// issued. The failure message lists every violation plus the full
    /// telemetry snapshot.
    fn assert_within(&self, label: &str, actual: &WireTelemetry) {
        let mut violations: Vec<String> = Vec::new();
        if actual.uid_search_all_commands != 0 {
            violations.push(format!(
                "uid_search_all_commands={} (must be 0: no UID SEARCH ALL)",
                actual.uid_search_all_commands
            ));
        }
        if actual.non_peek_body_commands != 0 {
            violations.push(format!(
                "non_peek_body_commands={} (must be 0: BODY.PEEK only)",
                actual.non_peek_body_commands
            ));
        }
        budget_check(
            &mut violations,
            "total_commands",
            actual.total_commands(),
            self.max_total_commands,
        );
        budget_check(
            &mut violations,
            "list_plain_commands",
            actual.list_plain_commands,
            self.max_list_plain,
        );
        budget_check(
            &mut violations,
            "list_status_commands",
            actual.list_status_commands,
            self.max_list_status,
        );
        budget_check(
            &mut violations,
            "examine_commands",
            actual.examine_commands,
            self.max_examine,
        );
        budget_check(
            &mut violations,
            "uid_search_commands",
            actual.uid_search_commands,
            self.max_uid_search,
        );
        budget_check(
            &mut violations,
            "uid_fetch_flags_commands",
            actual.uid_fetch_flags_commands,
            self.max_uid_fetch_flags,
        );
        budget_check(
            &mut violations,
            "uid_fetch_identity_commands",
            actual.uid_fetch_identity_commands,
            self.max_uid_fetch_identity,
        );
        budget_check(
            &mut violations,
            "uid_fetch_bodystructure_commands",
            actual.uid_fetch_bodystructure_commands,
            self.max_uid_fetch_bodystructure,
        );
        budget_check(
            &mut violations,
            "uid_fetch_body_full_commands",
            actual.uid_fetch_body_full_commands,
            self.max_uid_fetch_body_full,
        );
        budget_check(
            &mut violations,
            "uid_fetch_body_part_commands",
            actual.uid_fetch_body_part_commands,
            self.max_uid_fetch_body_part,
        );
        budget_check(
            &mut violations,
            "fetched_body_bytes",
            actual.fetched_body_bytes,
            self.max_fetched_body_bytes,
        );
        budget_check(
            &mut violations,
            "duplicate_body_acquisitions",
            actual.duplicate_body_acquisitions(),
            self.max_duplicate_body_acquisitions,
        );
        assert!(
            violations.is_empty(),
            "efficiency budget violated [{label}]:\n{}\nactual telemetry: {actual:?}",
            violations.join("\n")
        );
    }
}

/// A multipart message whose PDF attachment is section `2` (the lazy
/// path's on-demand target) with an eager inline image at `1.2`.
fn mixed_pdf_email(message_id: &str, subject: &str, pdf_bytes: &[u8]) -> String {
    let pdf_b64 = B64.encode(pdf_bytes);
    let png_b64 = B64.encode(b"\x89PNG\r\n\x1a\nfake");
    format!(
        "Message-ID: {message_id}\r\n\
Date: Mon, 06 Oct 2025 09:00:00 +0000\r\n\
From: alice@example.com\r\n\
To: bob@example.com\r\n\
Subject: {subject}\r\n\
MIME-Version: 1.0\r\n\
Content-Type: multipart/mixed; boundary=\"mix\"\r\n\
\r\n\
--mix\r\n\
Content-Type: multipart/related; boundary=\"rel\"\r\n\
\r\n\
--rel\r\n\
Content-Type: text/html; charset=\"utf-8\"\r\n\
Content-Transfer-Encoding: 7bit\r\n\
\r\n\
<p>Hello {subject} <img src=\"cid:logo@x\"></p>\r\n\
--rel\r\n\
Content-Type: image/png\r\n\
Content-Transfer-Encoding: base64\r\n\
Content-ID: <logo@x>\r\n\
Content-Disposition: inline\r\n\
\r\n\
{png_b64}\r\n\
--rel--\r\n\
--mix\r\n\
Content-Type: application/pdf\r\n\
Content-Transfer-Encoding: base64\r\n\
Content-Disposition: attachment; filename=\"report.pdf\"\r\n\
\r\n\
{pdf_b64}\r\n\
--mix--\r\n"
    )
}

/// Add one message to a fake folder, stamping the Gmail identity fields
/// when given. Returns the assigned UID.
fn add_msg(
    mb: &mut FakeMailbox,
    folder: &str,
    uidvalidity: u32,
    flags: &[&str],
    raw: &str,
    advertised_size: Option<usize>,
    gmail: Option<(u64, u64)>,
    gmail_labels: Option<Vec<String>>,
) -> u32 {
    let uid = mb
        .folder(folder, uidvalidity)
        .add_sized(flags, raw, advertised_size);
    let entry = mb
        .folders
        .get_mut(folder)
        .expect("folder just created")
        .messages
        .last_mut()
        .expect("message just pushed");
    if let Some((message_id, thread_id)) = gmail {
        entry.gmail_message_id = Some(message_id);
        entry.gmail_thread_id = Some(thread_id);
    }
    entry.gmail_labels = gmail_labels;
    uid
}

/// The `(gmail_message_id, gmail_thread_id)` pair for workload message
/// `idx` on the GmailExt profile (unique thread per message), else None.
fn gmail_pair(profile: ServerProfile, idx: u32) -> Option<(u64, u64)> {
    profile
        .is_gmail()
        .then_some((10_000 + u64::from(idx), 20_000 + u64::from(idx)))
}

/// Gmail labels for a copy on the GmailExt profile, else None.
fn gmail_labels(profile: ServerProfile, labels: &[&str]) -> Option<Vec<String>> {
    profile
        .is_gmail()
        .then(|| labels.iter().map(|label| label.to_string()).collect())
}

fn telemetry_of(mailbox: &Arc<Mutex<FakeMailbox>>) -> WireTelemetry {
    mailbox.lock().unwrap().telemetry()
}

/// Poll the full plan walk until a coverage epoch completes beyond the
/// current count (with more folders than one poll's budget this takes
/// several polls; with LIST-STATUS gating the idle polls complete it).
async fn complete_baseline_epoch(provider: &ImapProvider, store: &ImapStateStore) {
    let start = store.complete_walks().unwrap();
    for _ in 0..40 {
        provider.refresh_all().await.unwrap();
        if store.complete_walks().unwrap() > start {
            return;
        }
    }
    panic!("baseline coverage epoch never completed (walks stuck at {start})");
}

/// Workload 1 — no-change steady-state poll: after a completed baseline
/// epoch over INBOX + Sent + All Mail (overlapping INBOX) + 20 user
/// folders, one more poll must fetch no bodies at all. On
/// CONDSTORE/LIST-STATUS servers it costs a single LIST-STATUS and the
/// INBOX EXAMINE, with no SEARCH or FETCH; on a Plain server it stays
/// inside the schedule bounds (INBOX + always-visited system roles +
/// one per-poll folder budget of EXAMINEs, cadence-skipped folders
/// issuing nothing else).
#[tokio::test]
async fn workload1_no_change_steady_state_poll() {
    for profile in [
        ServerProfile::Plain,
        ServerProfile::CondstoreListStatus,
        ServerProfile::GmailExt,
    ] {
        let mut mb = FakeMailbox::new(100);
        mb.capabilities = profile.capabilities();
        for i in 0..10u32 {
            add_msg(
                &mut mb,
                "INBOX",
                100,
                &["\\Seen"],
                &message(&format!("<w1-inbox-{i}@efficiency>"), "Inbox", ""),
                None,
                gmail_pair(profile, i),
                gmail_labels(profile, &["\\Inbox"]),
            );
        }
        for i in 0..10u32 {
            add_msg(
                &mut mb,
                "Sent",
                200,
                &["\\Seen"],
                &message(&format!("<w1-sent-{i}@efficiency>"), "Sent", ""),
                None,
                gmail_pair(profile, 100 + i),
                gmail_labels(profile, &["\\Sent"]),
            );
        }
        // All Mail: the same 10 messages as INBOX plus 5 archived-only.
        for i in 0..10u32 {
            add_msg(
                &mut mb,
                "All Mail",
                300,
                &["\\Seen"],
                &message(&format!("<w1-inbox-{i}@efficiency>"), "Inbox", ""),
                None,
                gmail_pair(profile, i),
                gmail_labels(profile, &["\\Inbox"]),
            );
        }
        for i in 0..5u32 {
            add_msg(
                &mut mb,
                "All Mail",
                300,
                &["\\Seen"],
                &message(&format!("<w1-arch-{i}@efficiency>"), "Archived", ""),
                None,
                gmail_pair(profile, 200 + i),
                gmail_labels(profile, &[]),
            );
        }
        let user_names: Vec<String> = (1..=20).map(|i| format!("Folder{i:02}")).collect();
        for (index, name) in user_names.iter().enumerate() {
            for j in 0..2u32 {
                add_msg(
                    &mut mb,
                    name,
                    400 + index as u32,
                    &["\\Seen"],
                    &message(
                        &format!("<w1-{}-{j}@efficiency>", name.to_ascii_lowercase()),
                        "Folder",
                        "",
                    ),
                    None,
                    gmail_pair(profile, 300 + index as u32 * 2 + j),
                    gmail_labels(profile, &[]),
                );
            }
        }
        if profile.enables_modseq() {
            for folder in mb.folders.values_mut() {
                folder.enable_modseq(50);
            }
        }
        let mailbox = Arc::new(Mutex::new(mb));
        let (mut provider, store) = provider_with(mailbox.clone());
        provider.force_user_folders = Some(user_names.iter().cloned().collect());

        complete_baseline_epoch(&provider, &store).await;

        let before = telemetry_of(&mailbox);
        let generation_before = store.generation().unwrap();
        let walks_before = store.complete_walks().unwrap();
        provider.refresh_all().await.unwrap();
        let delta = telemetry_of(&mailbox).delta_since(&before);

        assert_eq!(delta.fetched_body_bytes, 0, "{profile:?}: {delta:?}");
        assert_eq!(delta.fetched_header_bytes, 0, "{profile:?}: {delta:?}");
        assert_eq!(delta.uid_fetch_body_full_commands, 0, "{profile:?}");
        assert_eq!(delta.uid_fetch_body_part_commands, 0, "{profile:?}");
        assert_eq!(delta.uid_fetch_bodystructure_commands, 0, "{profile:?}");
        assert_eq!(delta.uid_fetch_identity_commands, 0, "{profile:?}");
        assert_eq!(
            store.generation().unwrap(),
            generation_before,
            "{profile:?}: an idle poll must not bump the generation"
        );
        match profile {
            ServerProfile::Plain => {
                // System roles are always visited and user folders are
                // bounded by the per-poll budget; INBOX adds one EXAMINE
                // (plus its flag sweep) on top.
                let budget = EfficiencyBudget {
                    max_list_status: Some(0),
                    max_examine: Some(1 + 2 + policy::FOLDER_ROUNDS_PER_POLL),
                    max_uid_search: Some(1),
                    max_uid_fetch_flags: Some(1),
                    max_fetched_body_bytes: Some(0),
                    ..Default::default()
                };
                budget.assert_within("workload1/plain steady poll", &delta);
                assert_eq!(delta.list_status_commands, 0, "{delta:?}");
            }
            ServerProfile::CondstoreListStatus | ServerProfile::GmailExt => {
                let budget = EfficiencyBudget {
                    max_list_plain: Some(0),
                    max_list_status: Some(1),
                    max_examine: Some(1),
                    max_uid_search: Some(0),
                    max_uid_fetch_flags: Some(0),
                    max_fetched_body_bytes: Some(0),
                    ..Default::default()
                };
                budget.assert_within("workload1/condstore steady poll", &delta);
                assert_eq!(delta.list_status_commands, 1, "{delta:?}");
                assert_eq!(delta.list_plain_commands, 0, "{delta:?}");
                assert!(delta.examine_commands <= 1, "{delta:?}");
                assert_eq!(delta.uid_search_commands, 0, "{delta:?}");
                assert_eq!(delta.uid_fetch_flags_commands, 0, "{delta:?}");
                assert_eq!(
                    store.complete_walks().unwrap(),
                    walks_before + 1,
                    "{profile:?}: the epoch completes in the idle poll"
                );
            }
        }
    }
}

/// The label folders (indices into `Labels/L1..L8`) holding workload-2
/// message `i`: three for every message, a fourth for even indices.
fn workload2_labels(i: usize) -> Vec<usize> {
    let mut labels = vec![i % 8, (i + 3) % 8, (i + 5) % 8];
    if i % 2 == 0 {
        labels.push((i + 1) % 8);
    }
    labels
}

struct Workload2Run {
    mailbox: Arc<Mutex<FakeMailbox>>,
    provider: ImapProvider,
    store: ImapStateStore,
    telemetry: WireTelemetry,
    large_inbox_uids: Vec<u32>,
}

/// Build the workload-2 server: 30 distinct messages (20 small plain +
/// 10 multipart with a ~40 KiB PDF advertised just over the lazy
/// threshold), each present in INBOX and All Mail, the first five also
/// in Sent. On Plain / CondstoreListStatus, each message is also copied
/// into 3–4 label folders `Labels/L1..L8`. On GmailExt, those labels are
/// carried as native `X-GM-LABELS` (`L1..L8` plus `\Inbox`, and `\Sent`
/// for the first five) with no physical `Labels/L*` copies.
fn workload2_mailbox(profile: ServerProfile, pdf: &[u8]) -> (FakeMailbox, Vec<u32>) {
    let mut mb = FakeMailbox::new(100);
    mb.capabilities = profile.capabilities();
    let mut large_inbox_uids = Vec::new();
    for i in 0..30u32 {
        let msgid = format!("<w2-msg-{i}@efficiency>");
        let subject = format!("Msg {i}");
        let (raw, advertised) = if i < 20 {
            (message(&msgid, &subject, ""), None)
        } else {
            (
                mixed_pdf_email(&msgid, &subject, pdf),
                Some(policy::LAZY_ATTACHMENT_THRESHOLD_BYTES + 4096),
            )
        };
        let gmail = gmail_pair(profile, i);
        let msg_labels = workload2_labels(i as usize);
        let mut native_labels: Vec<String> = vec!["\\Inbox".into()];
        if i < 5 {
            native_labels.push("\\Sent".into());
        }
        for label in &msg_labels {
            native_labels.push(format!("L{}", label + 1));
        }
        let native_label_opt = profile.is_gmail().then_some(native_labels);
        let inbox_uid = add_msg(
            &mut mb,
            "INBOX",
            100,
            &["\\Seen"],
            &raw,
            advertised,
            gmail,
            native_label_opt.clone(),
        );
        if i >= 20 {
            large_inbox_uids.push(inbox_uid);
        }
        add_msg(
            &mut mb,
            "All Mail",
            300,
            &["\\Seen"],
            &raw,
            advertised,
            gmail,
            native_label_opt.clone(),
        );
        if i < 5 {
            add_msg(
                &mut mb,
                "Sent",
                200,
                &["\\Seen"],
                &raw,
                advertised,
                gmail,
                native_label_opt,
            );
        }
        if !profile.is_gmail() {
            for label in msg_labels {
                add_msg(
                    &mut mb,
                    &format!("Labels/L{}", label + 1),
                    410 + label as u32,
                    &["\\Seen"],
                    &raw,
                    advertised,
                    gmail,
                    None,
                );
            }
        }
    }
    if profile.enables_modseq() {
        for folder in mb.folders.values_mut() {
            folder.enable_modseq(50);
        }
    }
    (mb, large_inbox_uids)
}

fn workload2_complete(
    profile: ServerProfile,
    provider: &ImapProvider,
    store: &ImapStateStore,
    large_inbox_uids: &[u32],
) -> bool {
    if store.locations_in_mailbox("INBOX").unwrap().len() != 30
        || store.locations_in_mailbox("All Mail").unwrap().len() != 30
        || store.locations_in_mailbox("Sent").unwrap().len() != 5
    {
        return false;
    }
    if !profile.is_gmail() {
        for label in 0..8usize {
            let expected = (0..30usize)
                .filter(|i| workload2_labels(*i).contains(&label))
                .count();
            if store
                .locations_in_mailbox(&format!("Labels/L{}", label + 1))
                .unwrap()
                .len()
                != expected
            {
                return false;
            }
        }
    }
    // Automatic mode leaves large messages partial-only; All mode
    // caches them whole. Either counts as acquired.
    large_inbox_uids.iter().all(|uid| {
        store
            .location_message_id("INBOX", 100, i64::from(*uid))
            .unwrap()
            .is_some_and(|id| {
                provider.cache.get_partial(&id).unwrap().is_some()
                    || provider.cache.get(&id).unwrap().is_some()
            })
    })
}

async fn run_workload2(profile: ServerProfile, mode: AttachmentDownloadMode) -> Workload2Run {
    let pdf = vec![b'E'; 40 * 1024];
    let (mb, large_inbox_uids) = workload2_mailbox(profile, &pdf);
    let mailbox = Arc::new(Mutex::new(mb));
    let (mut provider, store) = provider_with(mailbox.clone());
    provider.settings.attachment_download_mode = mode;
    let mut complete = false;
    for _ in 0..24 {
        provider.refresh_all().await.unwrap();
        if workload2_complete(profile, &provider, &store, &large_inbox_uids) {
            complete = true;
            break;
        }
    }
    assert!(
        complete,
        "{profile:?}/{mode:?}: workload 2 never reached full acquisition"
    );
    Workload2Run {
        telemetry: telemetry_of(&mailbox),
        mailbox,
        provider,
        store,
        large_inbox_uids,
    }
}

/// Workload 2 — overlapping labels + All Mail dedup + lazy attachments:
/// the same stable message in INBOX, All Mail, Sent, and several label
/// folders is acquired exactly once per body part. In Automatic mode
/// the 20 small messages arrive as whole bodies while the 10 large
/// ones arrive as BODYSTRUCTURE + eager parts only (batched, never
/// serial, and never section `2`); All mode fetches those ten whole,
/// which must cost at least ten PDF payloads more in body bytes. The
/// first on-demand `attachment_bytes` for section `2` issues exactly
/// one part fetch; the second is served from the part cache. GmailExt
/// cold import issues no standalone Gmail-thread probes.
#[tokio::test]
async fn workload2_overlapping_labels_dedup_and_lazy_attachments() {
    let pdf_len = 40 * 1024;
    let mut automatic_condstore: Option<WireTelemetry> = None;
    for profile in [
        ServerProfile::Plain,
        ServerProfile::CondstoreListStatus,
        ServerProfile::GmailExt,
    ] {
        let run = run_workload2(profile, AttachmentDownloadMode::Automatic).await;
        let t = &run.telemetry;
        assert_eq!(
            t.duplicate_body_acquisitions(),
            0,
            "{profile:?} Automatic duplicates: {t:?}"
        );
        assert_eq!(
            t.full_body_fetches_by_key.len(),
            20,
            "{profile:?} Automatic whole-body keys: {t:?}"
        );
        assert!(
            t.uid_fetch_bodystructure_commands <= 2,
            "{profile:?} Automatic BODYSTRUCTURE must batch: {t:?}"
        );
        assert!(
            t.uid_fetch_body_part_commands <= 2,
            "{profile:?} Automatic eager parts must batch: {t:?}"
        );
        assert!(
            t.part_fetches_by_key_section
                .iter()
                .all(|((_, section), _)| section != "2"),
            "{profile:?} Automatic fetched a lazy section during sync: {t:?}"
        );
        EfficiencyBudget {
            max_uid_fetch_bodystructure: Some(2),
            max_uid_fetch_body_part: Some(2),
            max_duplicate_body_acquisitions: Some(0),
            ..Default::default()
        }
        .assert_within("workload2/automatic", t);

        if profile == ServerProfile::GmailExt {
            let log = run
                .mailbox
                .lock()
                .unwrap()
                .fetch_log
                .lock()
                .unwrap()
                .clone();
            let probes: Vec<_> = log
                .iter()
                .filter(|(_, command)| command.contains("(UID X-GM-MSGID X-GM-THRID)"))
                .collect();
            assert!(
                probes.is_empty(),
                "GmailExt cold import issued standalone thread probes: {probes:?}"
            );
            // Verify native X-GM-LABELS snapshots landed without physical
            // Labels/L* folders.
            for label in 0..8usize {
                assert!(
                    run.store
                        .locations_in_mailbox(&format!("Labels/L{}", label + 1))
                        .unwrap()
                        .is_empty(),
                    "GmailExt must not sync physical Labels/L{} copies",
                    label + 1
                );
            }
            for i in 0..30usize {
                let uid = i as i64 + 1;
                let msg_id = run
                    .store
                    .location_message_id("INBOX", 100, uid)
                    .unwrap()
                    .unwrap();
                let mut expected: std::collections::BTreeSet<String> =
                    ["\\Inbox".to_string()].into_iter().collect();
                if i < 5 {
                    expected.insert("\\Sent".to_string());
                }
                for label in workload2_labels(i) {
                    expected.insert(format!("L{}", label + 1));
                }
                let actual: std::collections::BTreeSet<String> = run
                    .store
                    .message_labels(&msg_id)
                    .unwrap()
                    .expect("native label snapshot persisted")
                    .into_iter()
                    .collect();
                assert_eq!(actual, expected, "GmailExt native labels for uid {uid}");
            }
        }
        if profile == ServerProfile::CondstoreListStatus {
            automatic_condstore = Some(t.clone());
            // On-demand: first attachment read fetches section "2" once,
            // the second comes straight from the part cache.
            let large_id = run
                .store
                .location_message_id("INBOX", 100, i64::from(run.large_inbox_uids[0]))
                .unwrap()
                .unwrap();
            assert!(
                !run.provider.cache.has_part(&large_id, "2").unwrap(),
                "section 2 must not be cached before on-demand fetch"
            );
            let before = telemetry_of(&run.mailbox);
            let bytes = run.provider.attachment_bytes(&large_id, "2").await.unwrap();
            assert_eq!(bytes.len(), pdf_len);
            let after_first = telemetry_of(&run.mailbox);
            let d1 = after_first.delta_since(&before);
            assert_eq!(d1.uid_fetch_body_part_commands, 1, "first read: {d1:?}");
            assert_eq!(
                d1.part_fetches_by_key_section.values().sum::<usize>(),
                1,
                "first read ledger: {d1:?}"
            );
            let bytes_again = run.provider.attachment_bytes(&large_id, "2").await.unwrap();
            assert_eq!(bytes_again, bytes);
            let d2 = telemetry_of(&run.mailbox).delta_since(&after_first);
            assert_eq!(d2.total_commands(), 0, "second read must be local: {d2:?}");
            assert_eq!(d2.fetched_body_bytes, 0, "second read: {d2:?}");
        }
    }

    let all_run = run_workload2(
        ServerProfile::CondstoreListStatus,
        AttachmentDownloadMode::All,
    )
    .await;
    let t = &all_run.telemetry;
    assert_eq!(t.duplicate_body_acquisitions(), 0, "All duplicates: {t:?}");
    assert_eq!(
        t.full_body_fetches_by_key.len(),
        30,
        "All mode fetches every distinct body whole: {t:?}"
    );
    assert!(
        t.part_fetches_by_key_section
            .iter()
            .all(|((_, section), _)| section != "2"),
        "All mode must not fetch section 2 separately: {t:?}"
    );
    EfficiencyBudget {
        max_duplicate_body_acquisitions: Some(0),
        ..Default::default()
    }
    .assert_within("workload2/all", t);
    let automatic = automatic_condstore.expect("Automatic Condstore run captured");
    assert!(
        automatic.fetched_body_bytes + 10 * pdf_len <= t.fetched_body_bytes,
        "Automatic ({} bytes) must save at least {} bytes over All ({} bytes)",
        automatic.fetched_body_bytes,
        10 * pdf_len,
        t.fetched_body_bytes
    );
}

/// Workload 3 — bulk flag changes + pure arrivals: changing flags on 40
/// of 60 INBOX messages costs no body bytes and no identity fetch (one
/// CHANGEDSINCE flag fetch under CONDSTORE, one compact flag sweep on
/// Plain), and five pure arrivals afterwards cost exactly one
/// `UID SEARCH UID 61:*` probe, one batched identity fetch, and at most
/// five whole-body fetches — with no duplicate acquisition anywhere.
#[tokio::test]
async fn workload3_bulk_flag_changes_and_pure_arrivals() {
    for profile in [
        ServerProfile::Plain,
        ServerProfile::CondstoreListStatus,
        ServerProfile::GmailExt,
    ] {
        let mut mb = FakeMailbox::new(100);
        mb.capabilities = profile.capabilities();
        for i in 0..60u32 {
            add_msg(
                &mut mb,
                "INBOX",
                100,
                &[],
                &message(&format!("<w3-msg-{i}@efficiency>"), &format!("Msg {i}"), ""),
                None,
                gmail_pair(profile, i),
                gmail_labels(profile, &["\\Inbox"]),
            );
        }
        if profile.enables_modseq() {
            mb.inbox().enable_modseq(50);
        }
        let mailbox = Arc::new(Mutex::new(mb));
        let (provider, store) = provider_with(mailbox.clone());
        for _ in 0..8 {
            provider.refresh_all().await.unwrap();
            if store.locations_in_mailbox("INBOX").unwrap().len() == 60 {
                break;
            }
        }
        assert_eq!(
            store.locations_in_mailbox("INBOX").unwrap().len(),
            60,
            "{profile:?}: initial sync incomplete"
        );

        // Phase A: bulk flag change on UIDs 1..=40 (bumps modseqs).
        let base = telemetry_of(&mailbox);
        {
            let mut mb = mailbox.lock().unwrap();
            for uid in 1..=40u32 {
                if uid % 2 == 0 {
                    mb.inbox().set_flags(uid, &["\\Seen"]);
                } else {
                    mb.inbox().set_flags(uid, &["\\Flagged"]);
                }
            }
        }
        provider.refresh_all().await.unwrap();
        let delta = telemetry_of(&mailbox).delta_since(&base);
        assert_eq!(
            delta.fetched_body_bytes, 0,
            "{profile:?} phase A: {delta:?}"
        );
        assert_eq!(delta.uid_fetch_body_full_commands, 0, "{profile:?} phase A");
        assert_eq!(delta.uid_fetch_identity_commands, 0, "{profile:?} phase A");
        // All 40 updates landed locally; the untouched 20 keep no flags.
        let flags_by_uid: std::collections::BTreeMap<i64, Vec<String>> = store
            .locations_in_mailbox("INBOX")
            .unwrap()
            .into_iter()
            .map(|location| {
                (
                    location.uid,
                    serde_json::from_str(&location.flags_json).unwrap(),
                )
            })
            .collect();
        for uid in 1..=40i64 {
            let expected = if uid % 2 == 0 { "\\Seen" } else { "\\Flagged" };
            assert_eq!(
                flags_by_uid[&uid],
                vec![expected.to_string()],
                "{profile:?} local flags for uid {uid}"
            );
        }
        assert!(flags_by_uid[&41].is_empty(), "{profile:?} uid 41 untouched");
        match profile {
            ServerProfile::Plain => {
                EfficiencyBudget {
                    max_uid_search: Some(1),
                    max_uid_fetch_flags: Some(1),
                    ..Default::default()
                }
                .assert_within("workload3/plain phase A", &delta);
                assert_eq!(delta.uid_fetch_flags_commands, 1, "{delta:?}");
            }
            ServerProfile::CondstoreListStatus | ServerProfile::GmailExt => {
                assert_eq!(delta.uid_search_commands, 0, "{profile:?}: {delta:?}");
                assert_eq!(delta.uid_fetch_flags_commands, 1, "{delta:?}");
                EfficiencyBudget {
                    max_uid_search: Some(0),
                    max_uid_fetch_flags: Some(1),
                    ..Default::default()
                }
                .assert_within("workload3/condstore phase A", &delta);
            }
        }

        // Phase B: five pure arrivals (UIDs 61..=65), no expunges.
        let base2 = telemetry_of(&mailbox);
        let searches_before = mailbox.lock().unwrap().search_log.lock().unwrap().len();
        {
            let mut mb = mailbox.lock().unwrap();
            for i in 60..65u32 {
                add_msg(
                    &mut mb,
                    "INBOX",
                    100,
                    &[],
                    &message(&format!("<w3-msg-{i}@efficiency>"), &format!("Msg {i}"), ""),
                    None,
                    gmail_pair(profile, i),
                    gmail_labels(profile, &["\\Inbox"]),
                );
            }
        }
        provider.refresh_all().await.unwrap();
        let delta2 = telemetry_of(&mailbox).delta_since(&base2);
        assert_eq!(
            delta2.uid_search_commands, 1,
            "{profile:?} phase B: {delta2:?}"
        );
        {
            let log = mailbox.lock().unwrap().search_log.lock().unwrap().clone();
            let new_searches: Vec<_> = log[searches_before..]
                .iter()
                .filter(|(mailbox, _)| mailbox == "INBOX")
                .collect();
            assert!(
                new_searches
                    .iter()
                    .any(|(_, query)| query.contains("UID 61:*")),
                "{profile:?} phase B must probe UID 61:*: {new_searches:?}"
            );
        }
        assert_eq!(
            delta2.uid_fetch_identity_commands, 1,
            "{profile:?} phase B: {delta2:?}"
        );
        assert!(
            delta2.uid_fetch_body_full_commands <= 5,
            "{profile:?} phase B: {delta2:?}"
        );
        assert_eq!(
            delta2.full_body_fetches_by_key.len(),
            5,
            "{profile:?} phase B fetched each arrival once: {delta2:?}"
        );
        EfficiencyBudget {
            max_uid_search: Some(1),
            max_uid_fetch_identity: Some(1),
            max_uid_fetch_body_full: Some(5),
            max_duplicate_body_acquisitions: Some(0),
            ..Default::default()
        }
        .assert_within("workload3 phase B", &delta2);
        assert_eq!(
            telemetry_of(&mailbox).duplicate_body_acquisitions(),
            0,
            "{profile:?} cumulative duplicates after phase B"
        );
        assert_eq!(
            store.locations_in_mailbox("INBOX").unwrap().len(),
            65,
            "{profile:?} arrivals stored"
        );
    }
}

/// Workload 4 — UIDVALIDITY reset: recreating INBOX under a new
/// UIDVALIDITY with renumbered UIDs (same Message-IDs, Gmail ids, and
/// flags) must re-acquire identity only — cached whole bodies and lazy
/// partials are reused by stable message id, so the reset poll fetches
/// zero body bytes and zero BODYSTRUCTURE, and the thread reads back
/// with no further IMAP commands.
#[tokio::test]
async fn workload4_uidvalidity_reset_reuses_cached_bodies() {
    for profile in [
        ServerProfile::Plain,
        ServerProfile::CondstoreListStatus,
        ServerProfile::GmailExt,
    ] {
        let pdf = b"%PDF-1.4 reset-lazy";
        let mut mb = FakeMailbox::new(100);
        mb.capabilities = profile.capabilities();
        for i in 0..20u32 {
            add_msg(
                &mut mb,
                "INBOX",
                100,
                &["\\Seen"],
                &message(&format!("<w4-msg-{i}@efficiency>"), &format!("Msg {i}"), ""),
                None,
                gmail_pair(profile, i),
                gmail_labels(profile, &["\\Inbox"]),
            );
        }
        for i in 20..25u32 {
            add_msg(
                &mut mb,
                "INBOX",
                100,
                &["\\Seen"],
                &mixed_pdf_email(
                    &format!("<w4-msg-{i}@efficiency>"),
                    &format!("Msg {i}"),
                    pdf,
                ),
                Some(policy::LAZY_ATTACHMENT_THRESHOLD_BYTES + 4096),
                gmail_pair(profile, i),
                gmail_labels(profile, &["\\Inbox"]),
            );
        }
        for i in 0..15u32 {
            add_msg(
                &mut mb,
                "All Mail",
                300,
                &["\\Seen"],
                &message(&format!("<w4-arch-{i}@efficiency>"), "Archived", ""),
                None,
                gmail_pair(profile, 100 + i),
                gmail_labels(profile, &[]),
            );
        }
        if profile.enables_modseq() {
            for folder in mb.folders.values_mut() {
                folder.enable_modseq(50);
            }
        }
        let mailbox = Arc::new(Mutex::new(mb));
        let (mut provider, store) = provider_with(mailbox.clone());
        provider.settings.attachment_download_mode = AttachmentDownloadMode::Automatic;
        for _ in 0..16 {
            provider.refresh_all().await.unwrap();
            if store.locations_in_mailbox("INBOX").unwrap().len() == 25
                && store.locations_in_mailbox("All Mail").unwrap().len() == 15
            {
                break;
            }
        }
        assert_eq!(
            store.locations_in_mailbox("INBOX").unwrap().len(),
            25,
            "{profile:?}: initial INBOX sync incomplete"
        );
        assert_eq!(
            store.locations_in_mailbox("All Mail").unwrap().len(),
            15,
            "{profile:?}: initial All Mail sync incomplete"
        );

        let before_reset = telemetry_of(&mailbox);
        {
            let mut mb = mailbox.lock().unwrap();
            let folder = mb.inbox();
            folder.uidvalidity = 200;
            folder.uidnext = 1026;
            folder.enable_modseq(500);
            for (index, message) in folder.messages.iter_mut().enumerate() {
                message.uid = 1001 + index as u32;
            }
        }
        provider.refresh_all().await.unwrap();
        let after = telemetry_of(&mailbox);
        let delta = after.delta_since(&before_reset);
        assert_eq!(delta.fetched_body_bytes, 0, "{profile:?} reset: {delta:?}");
        assert_eq!(delta.uid_fetch_body_full_commands, 0, "{profile:?}");
        assert_eq!(delta.uid_fetch_body_part_commands, 0, "{profile:?}");
        assert_eq!(delta.uid_fetch_bodystructure_commands, 0, "{profile:?}");
        assert!(
            delta.uid_fetch_identity_commands <= 2,
            "{profile:?} reset identity budget: {delta:?}"
        );
        EfficiencyBudget {
            max_uid_fetch_identity: Some(2),
            max_uid_fetch_bodystructure: Some(0),
            max_uid_fetch_body_full: Some(0),
            max_uid_fetch_body_part: Some(0),
            max_fetched_body_bytes: Some(0),
            ..Default::default()
        }
        .assert_within("workload4 reset", &delta);
        assert_eq!(
            after.duplicate_body_acquisitions(),
            0,
            "{profile:?} cumulative duplicates after reset"
        );

        let locations = store.locations_in_mailbox("INBOX").unwrap();
        assert_eq!(locations.len(), 25, "{profile:?}");
        assert!(
            locations.iter().all(|location| location.uidvalidity == 200),
            "{profile:?}: every location under the new UIDVALIDITY"
        );
        let mut uids: Vec<i64> = locations.iter().map(|location| location.uid).collect();
        uids.sort_unstable();
        assert_eq!(uids, (1001..=1025).collect::<Vec<i64>>(), "{profile:?}");

        // The thread reads back from cache with zero IMAP commands.
        let stable_id = locations[0].message_id.clone();
        let thread_id = thread_of(&store, &stable_id);
        let before_read = telemetry_of(&mailbox);
        let messages = provider.fetch_thread(&thread_id).await.unwrap();
        assert!(!messages.is_empty(), "{profile:?}");
        let read_delta = telemetry_of(&mailbox).delta_since(&before_read);
        assert_eq!(
            read_delta.total_commands(),
            0,
            "{profile:?}: {read_delta:?}"
        );
        assert_eq!(read_delta.fetched_body_bytes, 0, "{profile:?}");
    }
}
