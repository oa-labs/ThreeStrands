//! The sync seam: refreshing every synced mailbox against the server, ingesting
//! new mail, loading thread state, and the [`MailSync`] impl the engine polls.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use async_trait::async_trait;

use crate::provider::{
    MailSync, ProviderError, ProviderResult, SearchReport, SyncBatch, SyncCursor, ThreadPage,
};
use crate::{imap_diagnostics, mail_work, mime::RawMessage};

use crate::db::imap::MailboxLocation;
use crate::provider::imap::connection::BackfillUidSnapshot;
use crate::provider::imap::delta::MailboxDelta;
use crate::provider::imap::fetch::{
    cache_bodies_with_overflow, fetch_partial_batch_or_fallback, parse_threading_headers,
    threading_headers_from_header_section, PendingBodyFetch, SessionBodyFetcher,
};
use crate::provider::imap::labels::merge_label_sets;
use crate::provider::imap::plan::{self, CatalogMailbox, SyncPlan};
use crate::provider::imap::policy::{self, SyncLimits};
use crate::provider::imap::rfc822;
use crate::provider::imap::session::{
    with_session, ImapSession, MailboxEntry, MailboxStatusCounters,
};
use crate::provider::imap::threading::{self, ThreadState, ThreadingInput};
use crate::provider::imap::{
    BodyCache, ImapAccountSettings, ImapLocation, ImapStateStore, SyncRoundWrite,
};

use super::server_search::imap_search_report;
use super::{
    chunk, db_err, is_transient, uid_set, AcquireError, AcquireOutcome, ImapProvider,
    IngestOutcome, Refreshed, INBOX,
};

/// Whether the header-only pass left out any of the threading triple. A root
/// message has no `In-Reply-To`/`References`, so this is a reason to look at a
/// body that is cheap to read, not proof the server dropped anything.
fn is_sparse_threading_block(headers: &rfc822::ThreadingHeaders) -> bool {
    headers.message_id.is_none() || headers.in_reply_to.is_none() || headers.references.is_none()
}

/// Wire headers are authoritative for the threading triple. A server can answer
/// the header-only pass with a sparse block, so fill ONLY the fields it omitted
/// from the message's own body headers, then fall back to the identity pass's
/// Message-ID. This never replaces wire evidence with body evidence. All three
/// sources go through the wire header parser, so values keep one `<id>` form.
pub(super) fn complete_threading_headers(
    wire: rfc822::ThreadingHeaders,
    from_body: Option<rfc822::ThreadingHeaders>,
    identity_message_id: Option<String>,
) -> rfc822::ThreadingHeaders {
    let cached = from_body.unwrap_or_default();
    rfc822::ThreadingHeaders {
        message_id: wire
            .message_id
            .or(cached.message_id)
            .or(identity_message_id),
        in_reply_to: wire.in_reply_to.or(cached.in_reply_to),
        references: wire.references.or(cached.references),
    }
}

/// Facts gathered for one mailbox's sweep decision: the EXAMINE result, the
/// provider clock, the stored cadence/modseq state and the two conditions
/// that defeat the cheap gate (an incomplete chunked backfill, an expired
/// search pin). Gathering stays in `refresh_mailbox_with` in its original
/// read order; [`decide_mailbox_sweep`] is the pure decision over these facts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MailboxSweepFacts {
    now: i64,
    epoch: i64,
    is_inbox: bool,
    force_sweep_requested: bool,
    /// `(last_exists, last_uidnext, last_sweep_at)` when swept before.
    stored: Option<(i64, i64, i64)>,
    server_exists: i64,
    server_uidnext: i64,
    server_uidvalidity: i64,
    uidvalidity_changed: bool,
    backfill_incomplete: bool,
    has_expired_pins: bool,
    server_modseq: Option<i64>,
    stored_modseq: Option<(i64, i64)>,
}

/// The sweep decision for one mailbox round.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MailboxSweepDecision {
    skip: bool,
    counters_unchanged: bool,
    /// Whether the periodic full-sweep cadence is due this round. A due
    /// sweep compares every local UID live, so it defeats the pure-arrival
    /// fast path (but not the CONDSTORE unchanged-counters shortcut's own
    /// gating, which rides `changed_since`).
    sweep_due: bool,
    /// CONDSTORE watermark for an incremental flag fetch.
    changed_since: Option<i64>,
    new_last_sweep_at: i64,
}

/// The no-op round for a skipped sweep: record the unchanged counters
/// WITHOUT bumping the generation, keeping `last_sweep_at` as stored.
/// A cadence-gate no-op still COUNTS as a visit: stamp
/// `last_visited_at=now` AND `visited_in_epoch=epoch` so the fair
/// scheduler rotates this mailbox forward and the coverage epoch counts
/// it as visited, even though no full sweep ran.
fn skipped_round(mailbox: &str, facts: &MailboxSweepFacts) -> SyncRoundWrite {
    SyncRoundWrite {
        mailbox_state: Some((
            mailbox.to_string(),
            facts.server_exists,
            facts.server_uidnext,
            facts.stored.map(|(_, _, s)| s).unwrap_or(facts.now),
            facts.now,
            facts.epoch,
        )),
        mailbox_modseq: facts
            .server_modseq
            .map(|modseq| (facts.server_uidvalidity, modseq)),
        ..Default::default()
    }
}

/// The LIST-STATUS index key for a mailbox name: INBOX is case-insensitive
/// (RFC 3501 §5.1), every other name is exact — mirroring how the session
/// matches `* STATUS` responses to `* LIST` entries. A folder therefore
/// matches its snapshot counters only under its exact wire name (INBOX
/// excepted, and INBOX never reaches the folder gating below).
fn mailbox_status_key(name: &str) -> String {
    if name.eq_ignore_ascii_case(INBOX) {
        INBOX.to_string()
    } else {
        name.to_string()
    }
}

/// Decide skip / incremental / full for one mailbox round from its gathered
/// facts. Pure: no store, clock or session access.
///
/// A UIDVALIDITY change is NEVER skipped — it invalidates every local UID.
/// A chunked mailbox whose backfill is still INCOMPLETE is NEVER skipped
/// either: EXISTS/UIDNEXT unchanged does not mean the window is fully
/// acquired. With CONDSTORE (RFC 7162) the server's HIGHESTMODSEQ moves on
/// every flag or label change, so unchanged UIDVALIDITY + EXISTS + UIDNEXT +
/// HIGHESTMODSEQ means nothing changed, even for INBOX and All Mail. Without
/// it a flag change moves neither counter, so INBOX is swept every poll
/// (`force_sweep_requested`) and other mailboxes on the periodic cadence.
fn decide_mailbox_sweep(facts: &MailboxSweepFacts) -> MailboxSweepDecision {
    let sweep_due = match facts.stored {
        Some((_, _, last_sweep_at)) => policy::folder_sweep_due(last_sweep_at, facts.now),
        None => true, // never synced -> always sweep
    };
    let counters_unchanged = match facts.stored {
        Some((last_exists, last_uidnext, _)) => policy::folder_counters_unchanged(
            last_exists,
            last_uidnext,
            facts.server_exists,
            facts.server_uidnext,
        ),
        None => false,
    };
    // The stored modseq when it belongs to this UIDVALIDITY and has not run
    // ahead of the server's (a server that reset its modseqs gets a full
    // comparison).
    let since_modseq = match (facts.stored_modseq, facts.server_modseq) {
        (Some((uidvalidity, stored)), Some(server))
            if !facts.uidvalidity_changed
                && uidvalidity == facts.server_uidvalidity
                && stored <= server =>
        {
            Some(stored)
        }
        _ => None,
    };
    // Without CONDSTORE, All Mail's label view is forced only on its own
    // cadence; INBOX keeps its every-poll sweep.
    let force_sweep = facts.force_sweep_requested
        && facts.server_modseq.is_none()
        && (facts.is_inbox
            || facts.stored.is_none_or(|(_, _, last_sweep_at)| {
                policy::label_sweep_due(last_sweep_at, facts.now)
            }));
    // CONDSTORE incremental round: fetch only the flags that changed since
    // the stored modseq. The periodic sweep still compares every flag, as a
    // safety net against a server whose modseqs are unreliable.
    let changed_since = since_modseq.filter(|_| !sweep_due);
    // A full sweep advances the sweep clock when due or forced. An
    // incremental round does not, so the periodic full sweep still runs.
    let new_last_sweep_at = if changed_since.is_none() && (sweep_due || force_sweep) {
        facts.now
    } else {
        facts.stored.map(|(_, _, s)| s).unwrap_or(facts.now)
    };
    let nothing_owed = !facts.uidvalidity_changed
        && !facts.backfill_incomplete
        && !facts.has_expired_pins
        && counters_unchanged
        && !sweep_due;
    let unchanged = match facts.server_modseq {
        Some(server) => since_modseq == Some(server),
        None => !force_sweep,
    };
    MailboxSweepDecision {
        skip: nothing_owed && unchanged,
        counters_unchanged,
        sweep_due,
        changed_since,
        new_last_sweep_at,
    }
}

/// Whether this round's counter move can only be pure contiguous arrivals,
/// so the server's UIDs are the local ones plus a `UID <stored_uidnext>:*`
/// probe — no window search and no retained-UID liveness searches. Returns
/// the stored `(exists, uidnext)` the probe is anchored on when eligible.
///
/// Every condition must hold:
/// * no UIDVALIDITY reset, no incomplete chunked backfill, no expired pins
///   (each already forces its own fuller round);
/// * the counters actually moved (`!counters_unchanged`);
/// * no periodic sweep due (the sweep is the safety net that re-checks
///   every local UID live, so a due sweep always takes the full path);
/// * the stored counters exist with `stored_uidnext > 0`, both server
///   counters advanced, and they advanced by the SAME amount
///   (`server_exists - stored_exists == server_uidnext - stored_uidnext`):
///   a mixed arrival+expunge moves UIDNEXT more than EXISTS and is rejected
///   here without spending the probe round-trip;
/// * local coverage: the local view knows the stored mailbox — some local
///   UID exists unless the stored mailbox was empty, every local UID is
///   below `stored_uidnext` (nothing past the stored watermark was somehow
///   already acquired), and an evicting mailbox holds at least
///   `min(stored_exists, window)` locals (its full window), so chaining the
///   locals with the arrivals reproduces the server's UID set exactly: the
///   unacquired remainder is precisely the `beyond_window` tail.
fn pure_arrival_eligible<V>(
    uidvalidity_changed: bool,
    backfill_incomplete: bool,
    has_expired_pins: bool,
    counters_unchanged: bool,
    sweep_due: bool,
    stored: Option<(i64, i64, i64)>,
    server_exists: i64,
    server_uidnext: i64,
    by_uid: &HashMap<u32, V>,
    limits: &SyncLimits,
) -> Option<(i64, i64)> {
    if uidvalidity_changed
        || backfill_incomplete
        || has_expired_pins
        || counters_unchanged
        || sweep_due
    {
        return None;
    }
    let (stored_exists, stored_uidnext, _) = stored?;
    let stored_uidnext_u32 = u32::try_from(stored_uidnext).ok()?;
    if stored_uidnext == 0
        || server_uidnext <= stored_uidnext
        || server_exists <= stored_exists
        || server_exists - stored_exists != server_uidnext - stored_uidnext
    {
        return None;
    }
    let coverage = (stored_exists == 0 || !by_uid.is_empty())
        && by_uid.keys().max().copied().unwrap_or(0) < stored_uidnext_u32
        && (!limits.evicts || by_uid.len() >= (stored_exists as usize).min(limits.mailbox_window));
    coverage.then_some((stored_exists, stored_uidnext))
}

/// Drain a chunked mailbox's still-unacquired UIDs (ascending) to the
/// newest `budget` — the ascending tail — returning how many remain for
/// later rounds. Pure over the UID list; the caller logs the remainder.
fn drain_chunked_acquisition(new_uids: &mut Vec<u32>, budget: usize) -> usize {
    let acquiring_total = new_uids.len();
    if acquiring_total > budget {
        // Keep the NEWEST (highest) `budget` UIDs; the ascending tail is
        // the newest.
        new_uids.drain(0..acquiring_total - budget);
    }
    acquiring_total.saturating_sub(new_uids.len())
}

/// The backfill watermark to persist while a chunked backfill is incomplete:
/// the lowest UID acquired so far, i.e. `min(prior, chunk_low)`, falling back
/// to UIDNEXT when neither exists yet (the caller guarantees a non-NULL
/// marker so the gate keeps re-running). On a UIDVALIDITY reset the caller
/// passes `prior: None` — the old incarnation's watermark is meaningless.
fn chunked_backfill_low_uid(
    prior: Option<i64>,
    chunk_low: Option<i64>,
    server_uidnext: i64,
) -> i64 {
    let low = match (prior, chunk_low) {
        (Some(p), Some(c)) => Some(p.min(c)),
        (Some(p), None) => Some(p),
        (None, c) => c,
    };
    low.unwrap_or(server_uidnext.max(1))
}

/// Inputs for [`prepare_sync_round`]: the gathered EXAMINE/cadence state,
/// the computed delta, the local rows by UID, the server flags/labels this
/// round fetched and the effective pin set. Borrows everything the caller
/// already holds; the caller keeps ownership of the delta and views.
struct SyncRoundInputs<'a> {
    mailbox: &'a str,
    server_uidvalidity: i64,
    server_exists: i64,
    server_uidnext: i64,
    new_last_sweep_at: i64,
    now: i64,
    epoch: i64,
    sent_backfill_low_uid: Option<Option<i64>>,
    server_modseq: Option<i64>,
    pin_releases: Vec<(String, i64, i64)>,
    delta: &'a MailboxDelta,
    local_locations: &'a [MailboxLocation],
    by_uid: &'a HashMap<u32, &'a MailboxLocation>,
    server_flags: &'a BTreeMap<u32, Vec<String>>,
    server_labels: BTreeMap<u32, Vec<String>>,
    effective_pins: &'a BTreeSet<u32>,
}

/// A prepared durable round plus the lists its threading step consumes.
struct PreparedSyncRound {
    round: SyncRoundWrite,
    changed_message_ids: Vec<String>,
    dropped_message_ids: Vec<String>,
    threading_inputs: Vec<ThreadingInput>,
    gmail_threads: Vec<(String, String)>,
    new_message_ids: Vec<String>,
}

/// Assemble one round's durable [`SyncRoundWrite`] from the delta, the
/// gathered server flags/labels and the ingest outcome, in the original
/// append order: mailbox state + backfill watermark + modseq, the initial
/// pin releases, UIDVALIDITY-reset drops, label snapshots (server-observed
/// then ingest), ingest locations then flag-change locations, and deletions
/// with their pinned-pin releases. Pure over its inputs — no store, session
/// or clock access — so the caller still commits exactly once, after
/// threading, in a single transaction.
fn prepare_sync_round(inputs: SyncRoundInputs<'_>, ingest: IngestOutcome) -> PreparedSyncRound {
    let delta = inputs.delta;
    let by_uid = inputs.by_uid;
    let IngestOutcome {
        locations: ingest_locations,
        label_snapshots: ingest_label_snapshots,
        threading_inputs,
        gmail_threads,
        new_message_ids,
    } = ingest;

    let mut round = SyncRoundWrite {
        mailbox_state: Some((
            inputs.mailbox.to_string(),
            inputs.server_exists,
            inputs.server_uidnext,
            inputs.new_last_sweep_at,
            inputs.now,
            inputs.epoch,
        )),
        // Sent backfill watermark, written in the SAME transaction as this
        // round's acquired chunk so progress is exactly as crash-safe as the
        // locations it accompanies. `None` for every non-Sent mailbox.
        sent_backfill_low_uid: inputs.sent_backfill_low_uid,
        // EXAMINE reported this modseq before any fetch, so every change
        // after it has a higher modseq and is seen next round.
        mailbox_modseq: inputs
            .server_modseq
            .map(|modseq| (inputs.server_uidvalidity, modseq)),
        pin_releases: inputs.pin_releases,
        ..Default::default()
    };

    // On a UIDVALIDITY reset the local UIDs are meaningless: drop every
    // location IN THIS MAILBOX only (bodies survive — keyed by stable id,
    // and other mailboxes' locations and message->thread mappings are
    // untouched). The reset's "new" set is the whole windowed server view.
    let dropped_message_ids: Vec<String> = if delta.uidvalidity_reset {
        round.deletions = inputs
            .local_locations
            .iter()
            .map(|row| {
                let location = &row.location;
                (location.mailbox.clone(), location.uidvalidity, location.uid)
            })
            .collect();
        inputs
            .local_locations
            .iter()
            .map(|row| row.location.message_id.clone())
            .collect()
    } else {
        Vec::new()
    };

    let mut changed_message_ids = Vec::new();
    if !delta.uidvalidity_reset {
        for (uid, labels) in inputs.server_labels {
            if let Some(row) = by_uid.get(&uid) {
                if row.labels.as_ref() != Some(&labels) {
                    let id = row.location.message_id.clone();
                    changed_message_ids.push(id.clone());
                    round.label_snapshots.push((id, labels));
                }
            }
        }
    }

    // Ingest locations/snapshots first, exactly as the inline fold did.
    round.locations.extend(ingest_locations);
    round.label_snapshots.extend(ingest_label_snapshots);
    changed_message_ids.extend(new_message_ids.iter().cloned());

    // Flag changes: collect an updated location row (not applied yet).
    if !delta.uidvalidity_reset {
        for &uid in &delta.flag_changed_uids {
            if let Some(flags) = inputs.server_flags.get(&uid) {
                if let Some(row) = by_uid.get(&uid) {
                    let message_id = row.location.message_id.clone();
                    round.locations.push(ImapLocation {
                        mailbox: inputs.mailbox.to_string(),
                        uidvalidity: inputs.server_uidvalidity,
                        uid: uid as i64,
                        message_id: message_id.clone(),
                        flags_json: serde_json::to_string(flags)
                            .unwrap_or_else(|_| "[]".to_string()),
                        modseq: None,
                    });
                    changed_message_ids.push(message_id);
                }
            }
        }

        // Deletions: collect the location coordinate to delete.
        for &uid in &delta.deleted_uids {
            if let Some(row) = by_uid.get(&uid) {
                let message_id = row.location.message_id.clone();
                round.deletions.push((
                    inputs.mailbox.to_string(),
                    inputs.server_uidvalidity,
                    uid as i64,
                ));
                changed_message_ids.push(message_id);
            }
            // A pinned UID that the delta reports deleted was expunged on
            // the server (a pin never ages out of the window). Release its
            // pin in the same round so a stale pin cannot resurrect it.
            if inputs.effective_pins.contains(&uid) {
                round.pin_releases.push((
                    inputs.mailbox.to_string(),
                    inputs.server_uidvalidity,
                    uid as i64,
                ));
            }
        }
    }

    PreparedSyncRound {
        round,
        changed_message_ids,
        dropped_message_ids,
        threading_inputs,
        gmail_threads,
        new_message_ids,
    }
}

impl ImapProvider {
    fn message_label_ids(
        store: &ImapStateStore,
        plan: &SyncPlan,
        message_id: &str,
        locations: &[ImapLocation],
    ) -> ProviderResult<Vec<String>> {
        if let Some(membership) = store.message_labels(message_id).map_err(db_err)? {
            // A UID still present in the Inbox is direct evidence of
            // membership even when Gmail omits it from X-GM-LABELS.
            let inbox = locations
                .iter()
                .find(|l| l.mailbox.eq_ignore_ascii_case(INBOX));
            let preferred = inbox
                .or_else(|| {
                    locations.iter().find(|l| {
                        plan.entry_for(&l.mailbox).is_some_and(|e| {
                            e.role == Some(crate::provider::imap::MailboxRole::All)
                        })
                    })
                })
                .or_else(|| locations.first());
            let flags = preferred
                .and_then(|l| serde_json::from_str::<Vec<String>>(&l.flags_json).ok())
                .unwrap_or_default();
            let mut labels = crate::provider::imap::labels::labels_for_server_membership(
                plan,
                &membership,
                &flags,
            );
            if inbox.is_some() && !labels.iter().any(|label| label == INBOX) {
                labels.push(INBOX.to_string());
            }
            return Ok(labels);
        }
        let per_copy: Vec<Vec<String>> = locations
            .iter()
            .map(|location| {
                let flags: Vec<String> =
                    serde_json::from_str(&location.flags_json).unwrap_or_default();
                plan.labels_for_copy(&location.mailbox, &flags)
            })
            .collect();
        Ok(merge_label_sets(&per_copy))
    }
    async fn validate_cursor(&self, cursor: &SyncCursor) -> ProviderResult<u64> {
        let generation = cursor.generation().ok_or(ProviderError::InvalidCursor)?;
        let current = self.current_generation().await?;
        if !policy::journal_cursor_is_answerable(generation, current) {
            return Err(ProviderError::InvalidCursor);
        }
        Ok(generation)
    }

    async fn current_generation(&self) -> ProviderResult<u64> {
        let store = self.store.clone();
        mail_work::run(move || store.generation().map_err(db_err)).await
    }

    async fn changes_since(
        &self,
        before: u64,
        generation: Option<u64>,
    ) -> ProviderResult<SyncBatch> {
        let store = self.store.clone();
        mail_work::run(move || {
            let generation = match generation {
                Some(generation) => generation,
                None => store.generation().map_err(db_err)?,
            };
            Ok(SyncBatch {
                changed_threads: store.journal_since(before).map_err(db_err)?,
                cursor: SyncCursor::from_generation(generation),
                more: false,
            })
        })
        .await
    }

    async fn inbox_baseline_from(&self, generation: u64) -> ProviderResult<SyncCursor> {
        let store = self.store.clone();
        mail_work::run(move || {
            // The engine seeds full recovery from list_inbox alone. Re-journal
            // every other hot thread, including acquired Sent mail from an earlier
            // interrupted baseline and threads whose last location disappeared.
            // Rebuild from durable hotness rather than old journal rows, which may
            // already have been pruned. Repeating this after a crash is harmless.
            let inbox: std::collections::BTreeSet<String> = store
                .inbox_thread_ids()
                .map_err(db_err)?
                .into_iter()
                .collect();
            let changed_threads = store
                .hot_thread_ids()
                .map_err(db_err)?
                .into_iter()
                .filter(|thread| !inbox.contains(thread))
                .collect();
            store
                .commit_sync_round(&SyncRoundWrite {
                    changed_threads,
                    ..Default::default()
                })
                .map_err(db_err)?;
            // The engine's follow-up incremental pass consumes the replay above.
            Ok(SyncCursor::from_generation(generation))
        })
        .await
    }

    /// Refresh every synced mailbox against the server and return the new
    /// generation. INBOX is swept first and every poll; the other synced
    /// mailboxes (Trash, Junk, then Sent) follow in plan order with cheap
    /// cadence gating. Each mailbox round is its OWN atomic commit, so a
    /// failure in one mailbox leaves the others' committed work intact and the
    /// at-least-once cursor contract whole.
    pub(super) async fn refresh_all(&self) -> ProviderResult<Refreshed> {
        let session = self.open_session().await?;
        with_session(session, |mut session| async move {
            let session = &mut **session;
            self.refresh_all_with(session).await
        })
        .await
    }

    /// The full plan walk against an already-open session. INBOX first (always
    /// a full sweep), then each other `synced_now` mailbox in plan order up to
    /// the per-poll budget, each with cadence gating. The last-committed
    /// generation is returned. INBOX failures propagate (nothing is ingested
    /// without INBOX); a failing folder is logged and skipped, since mailboxes
    /// that already committed are durable and the folder is retried next poll.
    pub(super) async fn refresh_all_with(
        &self,
        session: &mut dyn ImapSession,
    ) -> ProviderResult<Refreshed> {
        let store = self.store.clone();
        let native_labels = session.supports_label_extensions();
        mail_work::run(move || store.set_native_labels(native_labels).map_err(db_err)).await?;
        // Catalog refresh (item 3): at baseline and whenever the account's
        // periodic sweep is due, LIST the server and upsert NAME/DELIMITER/
        // SPECIAL_USE so a mailbox created after setup (a new Sent/Trash/Junk)
        // is noticed and the plan picks it up. Catalog-only — never clobbers
        // counters/write-capabilities. A failure here is logged and IGNORED:
        // it must never abort a poll (INBOX mail keeps flowing).
        // The catalog refresh's LIST-STATUS snapshot (when it ran and carried
        // counters) rides along so the folder pass gates from it instead of
        // paying a second LIST round-trip.
        let prefetched_list = self.refresh_catalog_if_due(session).await;

        self.refresh_inbox_with(session).await?;
        self.refresh_folders_with(session, false, prefetched_list.as_deref())
            .await
    }

    async fn refresh_inbox(&self) -> ProviderResult<u64> {
        let mut session = self.open_session().await?;
        let result = self.refresh_inbox_with(session.as_mut()).await;
        // Releasing this read-only connection needs no server response.
        drop(session);
        result
    }

    /// The LIST-STATUS skip decision for the allowed real folders: from one
    /// LIST snapshot, gather each folder's sweep facts in a single blocking
    /// job (the same reads, in the same short-circuit order, as
    /// `refresh_mailbox_with`) and let [`decide_mailbox_sweep`] pick. A
    /// folder the snapshot proves unchanged yields its [`skipped_round`];
    /// every other folder — no counters, UIDVALIDITY missing or zero, a
    /// changed counter/modseq, a UIDVALIDITY reset, an incomplete chunked
    /// backfill, expired pins, or a due periodic sweep — yields nothing and
    /// stays in the caller's EXAMINE schedule. The currently selected
    /// mailbox never carries counters (the session strips them), so it too
    /// falls back to EXAMINE. A failed LIST-STATUS likewise falls back to
    /// the EXAMINE schedule (an authentication refusal propagates).
    async fn list_status_skipped_rounds(
        &self,
        session: &mut dyn ImapSession,
        real_allowed: &[&plan::PlanEntry],
        prefetched_list: Option<&[MailboxEntry]>,
        now: i64,
        epoch: i64,
    ) -> ProviderResult<Vec<SyncRoundWrite>> {
        // Reuse the catalog refresh's snapshot only when it actually carried
        // counters; a plain LIST snapshot proves nothing.
        let prefetched_usable = prefetched_list
            .is_some_and(|prefetched| prefetched.iter().any(|entry| entry.status.is_some()));
        let fetched: Option<Vec<MailboxEntry>> = if prefetched_usable {
            None
        } else {
            match session.list_mailboxes_with_status().await {
                Ok(fresh) => Some(fresh),
                Err(error) if error.requires_reauthentication() => return Err(error),
                Err(error) => {
                    log::warn!(
                        "imap sync: LIST-STATUS failed, examining folders as before: {error}"
                    );
                    return Ok(Vec::new());
                }
            }
        };
        let entries: &[MailboxEntry] = match prefetched_list {
            Some(prefetched) if prefetched_usable => prefetched,
            _ => fetched.as_deref().unwrap_or(&[]),
        };
        let mut counters_by_name: HashMap<String, MailboxStatusCounters> = HashMap::new();
        for entry in entries {
            if let Some(counters) = entry.status {
                counters_by_name.insert(mailbox_status_key(&entry.name), counters);
            }
        }
        // Only folders whose snapshot carries a usable UIDVALIDITY can be
        // gated; the rest keep their EXAMINE round.
        let mut gated: Vec<(&plan::PlanEntry, MailboxStatusCounters, i64)> = Vec::new();
        for entry in real_allowed {
            if let Some(&counters) = counters_by_name.get(&mailbox_status_key(&entry.mailbox)) {
                if let Some(uidvalidity) =
                    counters.uid_validity.filter(|uidvalidity| *uidvalidity > 0)
                {
                    gated.push((entry, counters, uidvalidity as i64));
                }
            }
        }
        if gated.is_empty() {
            return Ok(Vec::new());
        }
        let store = self.store.clone();
        let queries: Vec<(String, i64, bool)> = gated
            .iter()
            .map(|(entry, _, server_uidvalidity)| {
                let is_chunked = matches!(
                    entry.role,
                    Some(
                        crate::provider::imap::MailboxRole::Sent
                            | crate::provider::imap::MailboxRole::All
                    )
                );
                (entry.mailbox.clone(), *server_uidvalidity, is_chunked)
            })
            .collect();
        let facts_rows = mail_work::run(move || {
            let mut rows = Vec::with_capacity(queries.len());
            for (mailbox, server_uidvalidity, is_chunked) in &queries {
                let local_uidvalidity = store.location_uidvalidity(mailbox).map_err(db_err)?;
                let reset = matches!(
                    local_uidvalidity,
                    Some(stored) if stored != *server_uidvalidity
                );
                let stored = store.mailbox_sync_state(mailbox).map_err(db_err)?;
                let backfill_incomplete = *is_chunked
                    && policy::sent_backfill_incomplete(
                        store.sent_backfill_low_uid(mailbox).map_err(db_err)?,
                    );
                let has_expired_pins = !reset
                    && !store
                        .expired_pins(mailbox, *server_uidvalidity, policy::search_pin_cutoff(now))
                        .map_err(db_err)?
                        .is_empty();
                let stored_modseq = store.mailbox_modseq(mailbox).map_err(db_err)?;
                rows.push((
                    local_uidvalidity,
                    stored,
                    backfill_incomplete,
                    has_expired_pins,
                    stored_modseq,
                ));
            }
            Ok(rows)
        })
        .await?;
        let mut skips = Vec::new();
        for ((entry, counters, server_uidvalidity), row) in gated.into_iter().zip(facts_rows) {
            let (local_uidvalidity, stored, backfill_incomplete, has_expired_pins, stored_modseq) =
                row;
            let server_modseq = counters
                .highest_modseq
                .filter(|_| session.supports_condstore())
                .and_then(|modseq| i64::try_from(modseq).ok())
                .filter(|modseq| *modseq > 0);
            let facts = MailboxSweepFacts {
                now,
                epoch,
                is_inbox: false,
                force_sweep_requested: entry.role == Some(crate::provider::imap::MailboxRole::All)
                    && session.supports_label_extensions(),
                stored,
                server_exists: counters.exists as i64,
                server_uidnext: counters.uid_next.unwrap_or(0) as i64,
                server_uidvalidity,
                uidvalidity_changed: matches!(
                    local_uidvalidity,
                    Some(stored) if stored != server_uidvalidity
                ),
                backfill_incomplete,
                has_expired_pins,
                server_modseq,
                stored_modseq,
            };
            if decide_mailbox_sweep(&facts).skip {
                skips.push(skipped_round(&entry.mailbox, &facts));
            }
        }
        Ok(skips)
    }

    /// The foreground pass already committed Inbox. Each folder has its own
    /// transaction and durable attempt order, even if this batch is interrupted.
    pub(super) async fn refresh_folders_with(
        &self,
        session: &mut dyn ImapSession,
        background: bool,
        prefetched_list: Option<&[MailboxEntry]>,
    ) -> ProviderResult<Refreshed> {
        let mut generation = self.current_generation().await?;
        let plan = self.sync_plan().await?;
        // Background batches rotate all roles by durable attempt order.
        // A complete walk still visits system roles before rotating user
        // folders. Both enforce the same cap on tracked mailboxes.
        let synced_non_inbox: Vec<plan::PlanEntry> =
            plan.synced().filter(|e| !e.is_inbox).cloned().collect();

        // Candidates for the cap + scheduler, carrying each mailbox's persisted
        // attempt order, successful visit clock and coverage stamp. Attempts
        // rotate even on failure; only successful visits count toward coverage.
        let tracked_mailboxes: Vec<_> = synced_non_inbox
            .iter()
            .map(|entry| (entry.mailbox.clone(), entry.role.is_some()))
            .collect();
        let store = self.store.clone();
        let (current_epoch, mut candidates) = mail_work::run(move || {
            let epoch = store.complete_walks().map_err(db_err)? as i64;
            let mut candidates = Vec::with_capacity(tracked_mailboxes.len());
            for (mailbox, is_system_role) in tracked_mailboxes {
                candidates.push(policy::ScheduleCandidate {
                    last_attempt: store.mailbox_last_attempt(&mailbox).map_err(db_err)?,
                    last_visited_at: store.mailbox_last_visited_at(&mailbox).map_err(db_err)?,
                    visited_in_epoch: store.mailbox_visited_in_epoch(&mailbox).map_err(db_err)?,
                    mailbox,
                    is_system_role,
                });
            }
            Ok((epoch, candidates))
        })
        .await?;
        // TEST KNOB: inject synthetic synced candidates so a fairness test can
        // exercise the scheduler with many user folders without a huge plan.
        // Never set in production.
        if let Some(extra) = &self.extra_synced_candidates {
            candidates.extend(extra.iter().cloned());
        }

        // Cap the synced set; LOG the count dropped, never silently.
        let (allowed, dropped) =
            policy::cap_synced_mailboxes(&candidates, policy::MAX_SYNCED_MAILBOXES);
        if dropped > 0 {
            log::warn!(
                "imap sync: {dropped} synced mailbox(es) over the {}-mailbox cap are not synced this poll",
                policy::MAX_SYNCED_MAILBOXES
            );
        }
        let allowed_set: std::collections::BTreeSet<&str> =
            allowed.iter().map(String::as_str).collect();
        let allowed_candidates: Vec<policy::ScheduleCandidate> = candidates
            .iter()
            .filter(|c| allowed_set.contains(c.mailbox.as_str()))
            .cloned()
            .collect();

        let entry_by_name: std::collections::BTreeMap<&str, &plan::PlanEntry> = synced_non_inbox
            .iter()
            .map(|e| (e.mailbox.as_str(), e))
            .collect();

        // LIST-STATUS gating (RFC 5819): when the server advertises it and
        // at least two real folders are allowed, one LIST round-trip proves
        // most folders unchanged, and their skip rounds batch into a single
        // no-generation-bump transaction below instead of one EXAMINE each.
        // Every folder the snapshot cannot prove unchanged — and every
        // synthetic test candidate, which has no plan entry — stays in the
        // EXAMINE schedule. Servers without LIST-STATUS (or a failed LIST)
        // keep the exact pre-existing schedule.
        let mut batch_skips: Vec<SyncRoundWrite> = Vec::new();
        if session.supports_list_status() {
            let real_allowed: Vec<&plan::PlanEntry> = allowed_candidates
                .iter()
                .filter_map(|candidate| entry_by_name.get(candidate.mailbox.as_str()).copied())
                .collect();
            if real_allowed.len() >= 2 {
                let now = (self.now)();
                batch_skips = self
                    .list_status_skipped_rounds(
                        session,
                        &real_allowed,
                        prefetched_list,
                        now,
                        current_epoch,
                    )
                    .await?;
            }
        }
        let skipped_names: std::collections::BTreeSet<String> = batch_skips
            .iter()
            .filter_map(|round| round.mailbox_state.as_ref().map(|state| state.0.clone()))
            .collect();
        if !batch_skips.is_empty() {
            let store = self.store.clone();
            mail_work::run(move || store.record_skipped_mailboxes(&batch_skips).map_err(db_err))
                .await?;
        }
        let candidates_needing_examine: Vec<policy::ScheduleCandidate> = allowed_candidates
            .iter()
            .filter(|candidate| {
                !(entry_by_name.contains_key(candidate.mailbox.as_str())
                    && skipped_names.contains(&candidate.mailbox))
            })
            .cloned()
            .collect();

        // The per-poll visit order (system roles first, then LRV folders up to
        // the budget). A COVERAGE EPOCH is coverage ACROSS polls, not a single
        // poll that visited every mailbox: run B syncs more user/label folders
        // than one poll's budget can visit, so no single poll covers them all.
        // Each mailbox visited this poll stamped `visited_in_epoch` with the
        // current epoch (inside refresh_mailbox_with; a LIST-STATUS skip
        // stamps it in the batch above). After the poll, the epoch advances
        // iff INBOX plus every allowed real plan entry has been successfully
        // visited in the current epoch. Capped-out entries cannot hold
        // coverage open because they are never scheduled. Synthetic test
        // candidates are NOT server-backed and are excluded.
        let budget = self
            .folder_rounds_per_poll_override
            .unwrap_or(policy::FOLDER_ROUNDS_PER_POLL);
        let visit_order = if background {
            policy::schedule_background_visits(&candidates_needing_examine, current_epoch, budget)
        } else {
            policy::schedule_visits(&candidates_needing_examine, current_epoch, budget)
        };
        let scheduled_real: Vec<&plan::PlanEntry> = visit_order
            .iter()
            .filter_map(|name| entry_by_name.get(name.as_str()).copied())
            .collect();
        for entry in scheduled_real {
            let store = self.store.clone();
            let mailbox = entry.mailbox.clone();
            mail_work::run(move || store.record_mailbox_attempt(&mailbox).map_err(db_err)).await?;
            // A failed folder keeps its prior coverage stamp. Rotate it behind
            // other folders and retry it on a later batch. A dropped connection
            // ends this session, and a credential rejection pauses the account.
            // Membership changes need not alter EXISTS/UIDNEXT. All Mail is
            // the authoritative label view: with CONDSTORE its HIGHESTMODSEQ
            // shows label changes; without it, its bounded window is swept on
            // the label cadence even when counters are unchanged (never
            // re-downloading cached bodies).
            let labels_changed_without_counters = entry.role
                == Some(crate::provider::imap::MailboxRole::All)
                && session.supports_label_extensions();
            match self
                .refresh_mailbox_with(session, entry, labels_changed_without_counters)
                .await
            {
                Ok(committed) => generation = committed,
                Err(error) if error.requires_reauthentication() => return Err(error),
                Err(error) => {
                    log::warn!(
                        "imap sync for {}: skipping mailbox {:?} this poll: {error}",
                        self.account_id,
                        entry.mailbox
                    );
                    if is_transient(&error) {
                        break;
                    }
                }
            }
        }

        // End-of-poll coverage check (Slice 5b-2 item 4). The full currently-
        // synced set is INBOX plus every real entry allowed by the cap (NOT
        // just this poll's schedule, and NOT synthetic test candidates). The epoch
        // advances only when every one has been visited in the current epoch;
        // on advance, emptied hot threads whose grace just expired are journaled
        // (same transaction) — bumping the generation only when something
        // actually expired. Visit recording never bumps the generation.
        let mut synced_all: Vec<String> = Vec::with_capacity(synced_non_inbox.len() + 1);
        synced_all.push(
            plan.entries
                .iter()
                .find(|entry| entry.is_inbox)
                .map_or_else(|| INBOX.to_string(), |entry| entry.mailbox.clone()),
        );
        synced_all.extend(
            synced_non_inbox
                .iter()
                .filter(|e| allowed_set.contains(e.mailbox.as_str()))
                .map(|e| e.mailbox.clone()),
        );
        let store = self.store.clone();
        let (after_epoch, outstanding) = mail_work::run(move || {
            store
                .advance_coverage_epoch_if_complete(&synced_all)
                .map_err(db_err)
        })
        .await?;
        generation = generation.max(after_epoch);
        if !outstanding.is_empty() {
            // Coverage still open this epoch: the emptied-thread grace cannot
            // advance until these mailboxes are successfully visited. This
            // fires at most once per poll and only while coverage is genuinely
            // incomplete. A mailbox that VANISHED from the server no longer
            // holds the epoch open forever — the catalog refresh retires it
            // (item 5 / `retire_vanished_mailboxes`), so it drops out of the
            // synced set. A mailbox that is still LISTed but transiently fails
            // EXAMINE legitimately holds the epoch open until it recovers (the
            // safe direction: the grace never advances early).
            log::debug!(
                "imap sync: coverage epoch still open — {} mailbox(es) not yet visited this epoch: {:?}",
                outstanding.len(),
                outstanding
            );
        }
        if session.supports_label_extensions() {
            match mail_work::timeout_at(
                tokio::time::Instant::now() + policy::GMAIL_THREAD_REPAIR_DEADLINE,
                self.advance_gmail_thread_repair(session),
            )
            .await
            {
                Ok(Ok(())) => {}
                Ok(Err(error)) if error.requires_reauthentication() => return Err(error),
                Ok(Err(error)) => log::warn!(
                    "imap sync: could not repair Gmail conversation grouping this poll: {error}"
                ),
                Err(_) => log::warn!(
                    "imap sync: Gmail conversation repair timed out; keeping the existing grouping"
                ),
            }
            generation = generation.max(self.current_generation().await?);
        }
        Ok(Refreshed { last: generation })
    }

    async fn advance_gmail_thread_repair(
        &self,
        session: &mut dyn ImapSession,
    ) -> ProviderResult<()> {
        use std::collections::BTreeMap;
        let mut by_mailbox = BTreeMap::<String, Vec<_>>::new();
        let store = self.store.clone();
        let probes = mail_work::run(move || {
            store
                .gmail_thread_probes(policy::GMAIL_THREAD_REPAIR_PROBES)
                .map_err(db_err)
        })
        .await?;
        for probe in probes {
            if by_mailbox.len() < policy::GMAIL_THREAD_REPAIR_MAILBOXES
                || by_mailbox.contains_key(&probe.mailbox)
            {
                by_mailbox
                    .entry(probe.mailbox.clone())
                    .or_default()
                    .push(probe);
            }
        }
        for (mailbox, probes) in by_mailbox {
            let status = match session.examine(&mailbox).await {
                Ok(status) => Some(status),
                Err(error) if error.requires_reauthentication() => return Err(error),
                Err(_) => None,
            };
            let valid: Vec<_> = probes
                .iter()
                .filter(|probe| {
                    status.as_ref().and_then(|status| status.uid_validity)
                        == Some(probe.uidvalidity)
                })
                .map(|probe| probe.uid)
                .collect();
            let observed = session.uid_gmail_threads(&valid).await?;
            let uidvalidity = status.as_ref().and_then(|status| status.uid_validity);
            let store = self.store.clone();
            mail_work::run(move || {
                for probe in &probes {
                    let native = observed
                        .get(&probe.uid)
                        .copied()
                        .filter(|_| uidvalidity == Some(probe.uidvalidity));
                    store
                        .record_gmail_thread_probe(probe, native)
                        .map_err(db_err)?;
                }
                Ok(())
            })
            .await?;
        }
        let limit = crate::mime::MAX_THREAD_MESSAGES;
        let store = self.store.clone();
        let Some(repair) =
            mail_work::run(move || store.next_gmail_thread_repair(limit).map_err(db_err)).await?
        else {
            return Ok(());
        };
        let mut fetched = BTreeMap::new();
        // Binding-only repairs have no membership to reproject.
        if repair.changes_membership() {
            for id in &repair.projected {
                let members: Vec<_> = repair.groups[id].iter().cloned().collect();
                let raw = self
                    .fetch_assigned_messages(id, &members, Some(&mut *session))
                    .await?;
                let raw: Vec<_> = raw
                    .into_iter()
                    .filter(|message| !crate::sync::is_draft_message(message))
                    .collect();
                let (normalized, _) =
                    mail_work::run(move || Ok(crate::sync::normalize_thread(&raw))).await?;
                fetched.insert(id.clone(), normalized);
            }
        }
        let store = self.store.clone();
        mail_work::run(move || {
            store
                .commit_gmail_thread_repair(&repair, &fetched, limit)
                .map_err(db_err)
        })
        .await?;
        Ok(())
    }

    async fn fetch_assigned_messages(
        &self,
        thread_id: &str,
        message_ids: &[String],
        mut repair_session: Option<&mut dyn ImapSession>,
    ) -> ProviderResult<Vec<RawMessage>> {
        let plan = self.sync_plan().await?;
        let store = self.store.clone();
        let ids = message_ids.to_vec();
        let (copies, thread_dynamic) = mail_work::run(move || {
            // Union the dynamic labels across every live copy. The engine
            // takes these labels from the root, so every returned message
            // carries the union, while system labels stay per message.
            let mut thread_dynamic = std::collections::BTreeSet::new();
            let mut copies = Vec::new();
            for message_id in ids {
                let locations = store.locations_for_message(&message_id).map_err(db_err)?;
                if locations.is_empty() {
                    continue;
                }
                let labels = Self::message_label_ids(&store, &plan, &message_id, &locations)?;
                thread_dynamic.extend(
                    labels
                        .iter()
                        .filter(|id| {
                            id.starts_with("folder:")
                                || id.starts_with("lf:")
                                || id.starts_with("imap-label:")
                        })
                        .cloned(),
                );
                copies.push((message_id, labels));
            }
            Ok((copies, thread_dynamic.into_iter().collect::<Vec<_>>()))
        })
        .await?;

        let mut messages = Vec::new();
        // Messages that exist on the server but were refused under our limits.
        // Unlike an expunged message they do not prove the thread is gone.
        let mut skipped: Vec<(String, String)> = Vec::new();
        for (message_id, labels) in &copies {
            let label_ids = merge_label_sets(&[labels.clone(), thread_dynamic.clone()]);
            // Body: cache first (full or partial), else fetch per account policy.
            let cached = match self.cached_message_body(message_id).await? {
                Some(cached) => cached,
                None => {
                    let fetched = match repair_session.as_mut() {
                        Some(session) => {
                            self.fetch_cached_body_from_server(&mut **session, message_id)
                                .await
                        }
                        None => {
                            let session = self.open_session().await?;
                            with_session(session, |mut session| async move {
                                let session = &mut **session;
                                self.fetch_cached_body_from_server(session, message_id)
                                    .await
                            })
                            .await
                        }
                    };
                    match fetched {
                        Ok(Some(cached)) => cached,
                        // The server returned no body although this device
                        // still holds a location for the message. That is not
                        // proof it was expunged: async-imap drops a tagged
                        // `NO` to a FETCH (Dovecot's "Some messages could not
                        // be FETCHed") and returns an empty result. A real
                        // expunge removes the location at the next sync round,
                        // which is what makes the thread `NotFound`.
                        Ok(None) => {
                            log::warn!(
                                "imap fetch_thread: no body returned for {message_id}; keeping its thread"
                            );
                            skipped.push((
                                message_id.clone(),
                                "The mail server returned no content for this message".to_string(),
                            ));
                            continue;
                        }
                        // Oversize/unfetchable body: skip this message with a
                        // reason, do NOT fail the whole thread (design rule /
                        // SLICE5A_FIXES item 2). Only transport/auth propagates.
                        Err(ProviderError::PermanentClientRejection(reason)) => {
                            log::warn!(
                                "imap fetch_thread: skipping {message_id} (oversize body): {reason}"
                            );
                            skipped.push((message_id.clone(), reason));
                            continue;
                        }
                        Err(error) => return Err(error),
                    }
                }
            };

            let id = message_id.clone();
            match mail_work::run(move || {
                super::body_fetch::cached_to_raw_message(cached, &id, label_ids)
            })
            .await
            {
                Ok(mut message) => {
                    // Point the message at the surviving thread id.
                    message.thread_id = thread_id.to_string();
                    messages.push(message);
                }
                Err(ProviderError::PermanentClientRejection(reason)) => {
                    // Per-message oversize: skip this message with a recorded
                    // reason, do NOT fail the whole thread (design rule).
                    log::warn!("imap fetch_thread: skipping {message_id}: {reason}");
                    skipped.push((message_id.clone(), reason));
                    continue;
                }
                Err(error) => return Err(error),
            }
        }

        if messages.is_empty() {
            // Every message was expunged (NotFound), or at least one is still
            // on the server but could not be fetched, so the thread remains.
            if skipped.is_empty() {
                return Err(ProviderError::NotFound);
            }
            return Err(ProviderError::ThreadUnfetchable {
                reason: skipped[0].1.clone(),
                messages: skipped,
            });
        }
        Ok(messages)
    }

    /// Build the account's sync plan from the persisted catalog + settings.
    pub(super) fn build_sync_plan(&self) -> ProviderResult<SyncPlan> {
        Self::build_sync_plan_on(
            &self.store,
            &self.settings,
            self.force_user_folders.as_ref(),
        )
    }

    pub(super) async fn sync_plan(&self) -> ProviderResult<SyncPlan> {
        let store = self.store.clone();
        let settings = self.settings.clone();
        let forced = self.force_user_folders.clone();
        mail_work::run(move || Self::build_sync_plan_on(&store, &settings, forced.as_ref())).await
    }

    pub(super) fn build_sync_plan_on(
        store: &ImapStateStore,
        settings: &ImapAccountSettings,
        forced: Option<&std::collections::BTreeSet<String>>,
    ) -> ProviderResult<SyncPlan> {
        let rows = store.mailboxes().map_err(db_err)?;
        let delimiter = rows
            .iter()
            .find_map(|row| row.delimiter.clone())
            .unwrap_or_else(|| "/".to_string());
        let catalog: Vec<CatalogMailbox> = rows
            .iter()
            .map(|row| CatalogMailbox {
                name: row.name.clone(),
                special_use: row.special_use.clone(),
            })
            .collect();
        let mut plan = if store.uses_native_labels().map_err(db_err)? {
            plan::build_native_plan(&catalog, Some(&delimiter), settings)
        } else {
            plan::build_plan(&catalog, Some(&delimiter), settings)
        };
        plan.set_mailbox_bindings(store.label_bindings().map_err(db_err)?);
        // TEST KNOB: re-class named mailboxes as synced USER FOLDERS (role
        // None, synced_now true) so the coverage-epoch logic can be exercised
        // with real server-backed folders that are subject to the per-poll
        // budget (run B produces such entries naturally).
        if let Some(forced) = forced {
            for entry in plan.entries.iter_mut() {
                if forced.contains(&entry.mailbox) {
                    entry.role = None;
                    entry.synced_now = true;
                    entry.label_kind = plan::LabelKind::UserFolder;
                    entry.window_class = policy::SyncWindowClass::Folder;
                    entry.location_label_id = Some(format!("folder:{}", entry.mailbox));
                }
            }
        }
        Ok(plan)
    }

    /// Round-time catalog refresh (item 3) + vanished-mailbox retirement
    /// (item 5). When the account's periodic catalog sweep is due (always true
    /// at baseline), `LIST` the server and record NAME/DELIMITER/SPECIAL_USE
    /// for every SELECTABLE mailbox via the catalog-only upsert, so a mailbox
    /// created after account setup is noticed and the plan can act on it.
    /// `\Noselect` containers are skipped (they are never locations). After a
    /// SUCCESSFUL non-empty `LIST`, any catalog row the server no longer lists
    /// (and that is not INBOX) is RETIRED — its catalog row, sync-state row and
    /// locations are deleted and its hot threads journaled — so a deleted
    /// Proton label/folder stops failing EXAMINE forever and holding the
    /// coverage epoch open. An empty `LIST` is treated as a failure and retires
    /// nothing. Any failure — the `LIST` itself, a single upsert, or the
    /// retirement — is logged and swallowed, because this must NEVER abort a
    /// poll: if it did, a transient `LIST` error would stop INBOX mail flowing.
    /// Returns the LIST entries when a refresh ran, so the caller can reuse
    /// their LIST-STATUS counters for folder gating; `None` when no refresh
    /// ran or the LIST failed (the folder pass then decides for itself).
    pub(super) async fn refresh_catalog_if_due(
        &self,
        session: &mut dyn ImapSession,
    ) -> Option<Vec<MailboxEntry>> {
        let now = (self.now)();
        let store = self.store.clone();
        let due = mail_work::run(move || {
            Ok(store.catalog_refresh_due(now).map_err(db_err)?
                || store.pending_label_edit().ok().flatten().is_some())
        })
        .await;
        match due {
            Ok(true) => {}
            Ok(false) => return None,
            Err(error) => {
                log::warn!("imap sync: catalog refresh skipped (state read failed): {error}");
                return None;
            }
        }
        // LIST-STATUS when the server advertises it (the session trait falls
        // back to a plain LIST otherwise, and to a plain LIST again after a
        // refusal), so the snapshot carries counters the folder pass can
        // gate from without a second LIST round-trip.
        let entries = match session.list_mailboxes_with_status().await {
            Ok(entries) => entries,
            Err(error) => {
                log::warn!("imap sync: catalog refresh LIST failed, ignored this poll: {error}");
                return None;
            }
        };
        if let Err(error) = self.recover_mailbox_label_edit(session, &entries).await {
            log::warn!("imap sync: checking a pending label edit: {error}");
            return None;
        }
        if let Err(error) = self.verify_mailbox_label_bindings(session, &entries).await {
            log::warn!("imap sync: verifying renamed labels: {error}");
            return None;
        }
        let store = self.store.clone();
        let to_persist = entries.clone();
        let saved = mail_work::run(move || {
            Self::persist_live_catalog(&store, &to_persist, now);
            Ok(())
        })
        .await;
        if let Err(error) = saved {
            log::warn!("imap sync: catalog refresh write interrupted: {error}");
        }
        Some(entries)
    }

    fn persist_live_catalog(store: &ImapStateStore, entries: &[MailboxEntry], now: i64) {
        // The SELECTABLE mailboxes the server reported this LIST (the catalog
        // only ever holds selectable rows; `\Noselect` containers are never
        // catalog locations). This is both the upsert set and the "present"
        // set for vanished-mailbox retirement.
        let present: Vec<String> = entries
            .iter()
            .filter(|entry| !entry.no_select)
            .map(|entry| entry.name.clone())
            .collect();
        for entry in entries {
            if entry.no_select {
                continue; // \Noselect containers are never catalog locations.
            }
            if let Err(error) = store.upsert_mailbox_catalog(
                &entry.name,
                entry.delimiter.as_deref(),
                entry.special_use.as_deref(),
            ) {
                log::warn!(
                    "imap sync: catalog refresh could not record {:?}, ignored: {error}",
                    entry.name
                );
            }
        }
        // Vanished-mailbox retirement (item 5 / fact 5). A SUCCESSFUL LIST that
        // returned at least one selectable mailbox lets us retire any catalog
        // row the server no longer lists: it would otherwise fail EXAMINE
        // forever and hold the coverage epoch — and the emptied-thread grace —
        // open indefinitely. An empty `present` is treated as a FAILURE (a
        // server that momentarily lists nothing must not wipe the catalog), so
        // we skip retirement entirely; `retire_vanished_mailboxes` guards this
        // too. INBOX is never retired.
        if present.is_empty() {
            log::warn!(
                "imap sync: catalog refresh LIST returned no selectable mailboxes; \
                 treating as a failure and retiring nothing this poll"
            );
        } else {
            match store.retire_vanished_mailboxes(&present) {
                Ok(retired) if !retired.is_empty() => {
                    log::info!(
                        "imap sync: retired {} vanished mailbox(es) from the catalog: {:?}",
                        retired.len(),
                        retired
                    );
                }
                Ok(_) => {}
                Err(error) => {
                    log::warn!(
                        "imap sync: vanished-mailbox retirement failed, ignored this poll: {error}"
                    );
                }
            }
        }
        if let Err(error) = store.record_catalog_refresh(now) {
            log::warn!("imap sync: catalog refresh clock not recorded: {error}");
        }
    }

    /// Inbox is always reconciled, including flag-only changes and deletions.
    pub(super) async fn refresh_inbox_with(
        &self,
        session: &mut dyn ImapSession,
    ) -> ProviderResult<u64> {
        let plan = self.sync_plan().await?;
        let fallback = plan::PlanEntry {
            mailbox: INBOX.to_string(),
            role: None,
            is_inbox: true,
            window_class: policy::SyncWindowClass::Inbox,
            label_kind: plan::LabelKind::SystemRole,
            location_label_id: Some("INBOX".to_string()),
            synced_now: true,
        };
        let entry = plan
            .entries
            .iter()
            .find(|entry| entry.is_inbox)
            .unwrap_or(&fallback);
        self.refresh_mailbox_with(session, entry, true).await
    }

    /// The sync round for ONE mailbox against an already-open session, driven
    /// by its plan entry. `force_sweep` marks a mailbox whose state can change
    /// without EXISTS/UIDNEXT moving: INBOX (swept every poll) and a label
    /// view such as All Mail (swept on [`policy::LABEL_SWEEP_INTERVAL_SECS`]).
    /// When the server reports `HIGHESTMODSEQ`, an unchanged modseq replaces
    /// the forced sweep and a changed one fetches only `CHANGEDSINCE` flags.
    /// Otherwise the cheap cadence check decides whether to sweep or skip to
    /// just recording its counters.
    ///
    /// Every durable write this round decides — new/updated locations,
    /// deletions, thread assignments, aliases, newly-hot threads, the journal,
    /// the mailbox cadence counters and the generation bump — is collected into
    /// one [`SyncRoundWrite`] and applied in a SINGLE transaction at the end
    /// (`commit_sync_round`). A failure before that commit changes no mail,
    /// cadence counters or coverage for this mailbox. Attempt ordering is
    /// recorded separately before network work so retries rotate fairly.
    /// Body-cache puts happen eagerly
    /// during fetch because the cache is rebuildable and deduplicated by stable
    /// id. EXAMINE only, so sync never sets `\Seen`.
    pub(super) async fn refresh_mailbox_with(
        &self,
        session: &mut dyn ImapSession,
        entry: &plan::PlanEntry,
        force_sweep: bool,
    ) -> ProviderResult<u64> {
        let mailbox = entry.mailbox.as_str();
        let mailbox_role = if entry.is_inbox {
            "inbox"
        } else {
            entry.role.map_or("folder", |role| role.attribute())
        };
        let trace = imap_diagnostics::current_run();
        // INBOX honors the provider's `limits` knob (tests shrink the window
        // there); every other mailbox uses its plan class's limits, with an
        // optional test override of the window ceiling (eviction semantics
        // preserved).
        let limits = if entry.is_inbox {
            self.limits
        } else {
            let mut limits = SyncLimits::for_class(entry.window_class);
            if let Some(window) = self.folder_window_override {
                limits.mailbox_window = window;
            }
            limits
        };
        // Inbox, Sent, and All Mail acquire bodies into the hot store.
        let makes_hot = entry.is_inbox
            || matches!(
                entry.role,
                Some(
                    crate::provider::imap::MailboxRole::Sent
                        | crate::provider::imap::MailboxRole::All
                )
            );
        // Sent and All Mail are acquired newest-first in bounded chunks,
        // sharing the durable per-mailbox backfill watermark. Sent remains
        // non-evicting; All Mail uses the folder window. Incomplete backfill
        // defeats the cheap cadence skip below.
        let is_chunked = matches!(
            entry.role,
            Some(
                crate::provider::imap::MailboxRole::Sent | crate::provider::imap::MailboxRole::All
            )
        );

        // 1. EXAMINE (read-only) — never SELECT, so sync never sets \Seen.
        let status = session.examine(mailbox).await?;
        let server_uidvalidity =
            crate::provider::imap::session::require_uidvalidity(&status, mailbox)?;
        let server_exists = status.exists as i64;
        let server_uidnext = status.uid_next.unwrap_or(0) as i64;

        // Sweep gating: gather the EXAMINE/clock/store facts in the original
        // read order, then let the pure decision pick skip / incremental /
        // full. The expired-pin read is skipped on a UIDVALIDITY reset (the
        // reset test mirrors the decision's, as before), and a chunked
        // mailbox's backfill read happens only while chunked.
        let now = (self.now)();
        // The server's HIGHESTMODSEQ (see `decide_mailbox_sweep`).
        let server_modseq = status
            .highest_modseq
            .filter(|_| session.supports_condstore())
            .and_then(|modseq| i64::try_from(modseq).ok())
            .filter(|modseq| *modseq > 0);
        // The sweep-facts store reads run as one blocking job, in the
        // original read order and with the same short-circuits: the epoch
        // (the COVERAGE EPOCH this visit belongs to — stable during a poll,
        // only the end-of-poll `advance_coverage_epoch_if_complete` changes
        // it), local UIDVALIDITY/cadence state, the chunked-backfill flag
        // (chunked mailboxes only) and the expired-pin probe (skipped on a
        // UIDVALIDITY reset), then the stored modseq.
        let store = self.store.clone();
        let name = mailbox.to_owned();
        let (
            epoch,
            local_uidvalidity_pre,
            stored,
            backfill_incomplete,
            has_expired_pins,
            stored_modseq,
        ) = mail_work::run(move || {
            let epoch = store.complete_walks().map_err(db_err)? as i64;
            let local_uidvalidity_pre = store.location_uidvalidity(&name).map_err(db_err)?;
            let reset = matches!(
                local_uidvalidity_pre,
                Some(stored_uidvalidity) if stored_uidvalidity != server_uidvalidity
            );
            let stored = store.mailbox_sync_state(&name).map_err(db_err)?;
            let backfill_incomplete = is_chunked
                && policy::sent_backfill_incomplete(
                    store.sent_backfill_low_uid(&name).map_err(db_err)?,
                );
            let has_expired_pins = !reset
                && !store
                    .expired_pins(&name, server_uidvalidity, policy::search_pin_cutoff(now))
                    .map_err(db_err)?
                    .is_empty();
            let stored_modseq = store.mailbox_modseq(&name).map_err(db_err)?;
            Ok((
                epoch,
                local_uidvalidity_pre,
                stored,
                backfill_incomplete,
                has_expired_pins,
                stored_modseq,
            ))
        })
        .await?;
        let uidvalidity_changed =
            matches!(local_uidvalidity_pre, Some(stored) if stored != server_uidvalidity);
        let facts = MailboxSweepFacts {
            now,
            epoch,
            is_inbox: entry.is_inbox,
            force_sweep_requested: force_sweep,
            stored,
            server_exists,
            server_uidnext,
            server_uidvalidity,
            uidvalidity_changed,
            backfill_incomplete,
            has_expired_pins,
            server_modseq,
            stored_modseq,
        };
        let sweep = decide_mailbox_sweep(&facts);
        if sweep.skip {
            return self.commit_sync_round(skipped_round(mailbox, &facts)).await;
        }
        let MailboxSweepDecision {
            counters_unchanged,
            sweep_due,
            changed_since,
            new_last_sweep_at,
            ..
        } = sweep;

        // 2. Local view: stored UIDVALIDITY + per-UID flags for this mailbox.
        let store = self.store.clone();
        let name = mailbox.to_owned();
        let (local_locations, local_view) = mail_work::run(move || {
            let rows = store.mailbox_locations_with_labels(&name).map_err(db_err)?;
            let view = crate::provider::imap::delta::LocalMailboxView {
                uidvalidity: rows.first().map(|row| row.location.uidvalidity),
                flags_by_uid: rows
                    .iter()
                    .map(|row| {
                        (
                            row.location.uid as u32,
                            serde_json::from_str(&row.location.flags_json).unwrap_or_default(),
                        )
                    })
                    .collect(),
            };
            Ok((rows, view))
        })
        .await?;
        let local_uidvalidity = local_view.uidvalidity;
        let by_uid: HashMap<_, _> = local_locations
            .iter()
            .filter(|row| row.location.uidvalidity == server_uidvalidity)
            .map(|row| (row.location.uid as u32, row))
            .collect();

        // SEARCH PINS (schema v70, Phase 5 run 3). A pinned location is a
        // search-acquired message that is usually OLD — outside this evicting
        // mailbox's window — and must NOT age out. The pinned set is passed to
        // the delta so a pinned out-of-window UID is retained (deleted only
        // when the SERVER expunged it), and pinned UIDs still on the server get
        // their flags refreshed like a non-evicting mailbox's retained UIDs.
        //
        // On a UIDVALIDITY reset the old incarnation's pins are meaningless
        // (its UIDs are renumbered); they are dropped alongside the locations,
        // and the EFFECTIVE pin set for this round's delta is empty.
        //
        // TTL (SEARCH_PIN_TTL): a pin older than the TTL is RELEASED this round
        // and, once released, no longer protects its UID — it drops from the
        // effective set, so an out-of-window evicting location ages out
        // normally. Re-acquiring (the acquire path) refreshes `pinned_at`.
        // The pin reads run as one blocking job, in the original order:
        // a UIDVALIDITY reset drops every pin under the OLD incarnation
        // (the local UID's uidvalidity — what we stored — is the incarnation
        // whose pins die) and the effective set is empty; otherwise expired
        // pins are released, and the effective set is the live pins plus
        // active snoozes (which retain their locations independently of
        // search-pin TTLs/caps; expunges still remove a location, and
        // cancellation or return releases this workflow hold next round).
        let store = self.store.clone();
        let name = mailbox.to_owned();
        let (pin_releases, effective_pins) = mail_work::run(move || {
            let mut pin_releases: Vec<(String, i64, i64)> = Vec::new();
            let effective_pins = if uidvalidity_changed {
                if let Some(old_uidvalidity) = local_uidvalidity {
                    for uid in store.pinned_uids(&name, old_uidvalidity).map_err(db_err)? {
                        pin_releases.push((name.clone(), old_uidvalidity, uid as i64));
                    }
                }
                std::collections::BTreeSet::new()
            } else {
                let cutoff = policy::search_pin_cutoff(now);
                let expired: std::collections::BTreeSet<u32> = store
                    .expired_pins(&name, server_uidvalidity, cutoff)
                    .map_err(db_err)?
                    .into_iter()
                    .collect();
                for uid in &expired {
                    pin_releases.push((name.clone(), server_uidvalidity, *uid as i64));
                }
                let all_pins: std::collections::BTreeSet<u32> = store
                    .pinned_uids(&name, server_uidvalidity)
                    .map_err(db_err)?
                    .into_iter()
                    .collect();
                // Effective = pinned AND not expired, plus active snoozes.
                let mut effective: std::collections::BTreeSet<u32> =
                    all_pins.difference(&expired).copied().collect();
                effective.extend(
                    store
                        .snoozed_uids(&name, server_uidvalidity)
                        .map_err(db_err)?,
                );
                effective
            };
            Ok((pin_releases, effective_pins))
        })
        .await?;

        // 3. The server's UIDs. With CONDSTORE and unchanged EXISTS/UIDNEXT
        // no message arrived or was expunged since the last round, so the
        // local UIDs are the server's. A chunked backfill whose counters are
        // unchanged reuses the UID list cached by its first round. A pure
        // contiguous-arrival move (see `pure_arrival_eligible`) probes only
        // `UID <stored_uidnext>:*` and chains the arrivals onto the local
        // UIDs. Otherwise search only the newest window by sequence number,
        // plus a liveness check for retained locations below it — never
        // `UID SEARCH ALL` over the whole mailbox.
        let mut retained: Vec<u32> = effective_pins.iter().copied().collect();
        if !limits.evicts && !uidvalidity_changed {
            retained.extend(by_uid.keys().copied());
        }
        // Chunked-backfill cache: only an incomplete backfill with unchanged
        // counters can reuse the list an earlier round discovered; any
        // arrival mid-backfill moves the counters and misses here.
        let backfill_cached = if is_chunked
            && backfill_incomplete
            && !uidvalidity_changed
            && !has_expired_pins
            && counters_unchanged
        {
            self.backfill_uid_cache.get_if_matching(
                mailbox,
                server_uidvalidity,
                server_exists,
                server_uidnext,
                limits.mailbox_window,
            )
        } else {
            None
        };
        let pure_arrival = pure_arrival_eligible(
            uidvalidity_changed,
            backfill_incomplete,
            has_expired_pins,
            counters_unchanged,
            sweep_due,
            stored,
            server_exists,
            server_uidnext,
            &by_uid,
            &limits,
        );
        let (server_uids, beyond_window) = if changed_since.is_some()
            && counters_unchanged
            && !backfill_incomplete
            && !has_expired_pins
        {
            let uids: Vec<u32> = by_uid.keys().copied().collect();
            let beyond = (server_exists as usize).saturating_sub(uids.len());
            (uids, beyond)
        } else if let Some(cached) = backfill_cached {
            cached
        } else if let Some((stored_exists, stored_uidnext)) = pure_arrival {
            // RFC 3501 `n:*` trap: when no UID >= n exists the server
            // answers with the highest UID BELOW n, so filter the probe
            // reply to genuine arrivals before counting them.
            let mut arrivals: Vec<u32> = session
                .uid_search(&format!("UID {}:*", stored_uidnext))
                .await?
                .into_iter()
                .filter(|uid| *uid >= stored_uidnext as u32)
                .collect();
            arrivals.sort_unstable();
            arrivals.dedup();
            if stored_exists + arrivals.len() as i64 == server_exists {
                let mut uids: Vec<u32> = by_uid.keys().copied().chain(arrivals).collect();
                uids.sort_unstable();
                uids.dedup();
                let beyond = (server_exists as usize).saturating_sub(limits.mailbox_window);
                (uids, beyond)
            } else {
                // The probe disagrees with the counters (e.g. the trap
                // reply): fall back to the full live discovery so no
                // expunge or arrival is missed.
                self.live_server_uids(session, status.exists, limits.mailbox_window, &retained)
                    .await?
            }
        } else {
            self.live_server_uids(session, status.exists, limits.mailbox_window, &retained)
                .await?
        };

        let mut flag_uids: std::collections::BTreeSet<u32> =
            policy::select_window(server_uids.clone(), limits.mailbox_window)
                .in_window
                .into_iter()
                .collect();
        // Non-evicting mailboxes keep acquired locations beyond the acquisition
        // window, and pinned or snoozed locations outlive an evicting window.
        // Keep refreshing their flags while they remain on the server, but
        // never carry UIDs across a UIDVALIDITY reset.
        let live_server: std::collections::BTreeSet<u32> = server_uids.iter().copied().collect();
        if !limits.evicts && !uidvalidity_changed {
            flag_uids.extend(
                local_view
                    .flags_by_uid
                    .keys()
                    .filter(|uid| live_server.contains(uid))
                    .copied(),
            );
        }
        flag_uids.extend(
            effective_pins
                .iter()
                .filter(|uid| live_server.contains(uid))
                .copied(),
        );

        // The identity pass fetches flags and native labels for new locations.
        // The separate sweep only reconciles already-acquired locations.
        let existing_flag_uids: Vec<u32> = flag_uids
            .into_iter()
            .filter(|uid| !uidvalidity_changed && local_view.flags_by_uid.contains_key(uid))
            .collect();
        let (server_flags, server_labels) = match changed_since {
            Some(modseq) => {
                self.fetch_changed_flags(session, &existing_flag_uids, modseq as u64)
                    .await?
            }
            None => self.fetch_flags(session, &existing_flag_uids).await?,
        };
        let server_view = crate::provider::imap::delta::ServerMailboxView {
            uidvalidity: server_uidvalidity,
            all_uids: server_uids.clone(),
            flags_by_uid: server_flags,
        };
        let mut delta = crate::provider::imap::delta::compute_delta(
            &local_view,
            &server_view,
            &limits,
            &effective_pins,
        );
        // The delta saw only the window and retained UIDs, not the whole
        // mailbox; report the count the server's EXISTS implies.
        delta.beyond_window = beyond_window;

        if delta.beyond_window > 0 {
            log::info!(
                "imap sync for {}: {} {mailbox} messages beyond the sync window",
                self.account_id,
                delta.beyond_window
            );
        }

        // Sent chunked acquisition (item 2). `delta.new_uids` is every
        // still-unacquired in-window UID (ascending). For Sent we take only the
        // newest SENT_ROUND_MESSAGES this round and defer the rest, so a 5,000-
        // message Sent folder fills over many polls instead of one giant round.
        // Flag changes and deletions for already-acquired messages are NOT
        // budgeted — only the new-mail acquisition is chunked. Progress is
        // crash-safe because "still unacquired" is derived from local
        // locations every round: an interrupted round commits nothing (the
        // whole round is one transaction), so it loses nothing and the next
        // round recomputes the same remaining set and acquires nothing twice.
        //
        // The watermark (`backfill_low_uid`) is the lowest UID acquired while
        // the backfill is INCOMPLETE, NULL once complete. "Complete" = after
        // this chunk there is no still-unacquired in-window UID left AND none
        // fell beyond the window unseen. We record it in the SAME round, so the
        // cadence gate above reads an accurate pending flag next poll.
        let mut sent_backfill_write: Option<Option<i64>> = None;
        // Set by the chunked block below; read after the commit to decide
        // whether this round's UID list stays cached for the next chunk.
        let mut remaining_after_chunk = 0usize;
        if is_chunked {
            let budget = self
                .sent_round_budget
                .unwrap_or(policy::SENT_ROUND_MESSAGES);
            // After this chunk, is anything still unacquired in-window? If
            // this round takes every remaining new UID, complete (NULL).
            remaining_after_chunk = drain_chunked_acquisition(&mut delta.new_uids, budget);
            if remaining_after_chunk == 0 {
                // Nothing left to acquire in-window: backfill complete (NULL).
                sent_backfill_write = Some(None);
            } else {
                let chunk_low = delta.new_uids.first().copied().map(|u| u as i64);
                // On a UIDVALIDITY reset the old incarnation's watermark is
                // meaningless (locations were dropped, UIDs renumbered), so the
                // backfill restarts from this chunk's low UID.
                let prior = if delta.uidvalidity_reset {
                    None
                } else {
                    let store = self.store.clone();
                    let name = mailbox.to_owned();
                    mail_work::run(move || store.sent_backfill_low_uid(&name).map_err(db_err))
                        .await?
                };
                sent_backfill_write = Some(Some(chunked_backfill_low_uid(
                    prior,
                    chunk_low,
                    server_uidnext,
                )));
            }
            if delta.beyond_window > 0 {
                log::info!(
                    "imap sync for {}: {mailbox:?} backfill — {} UID(s) beyond the {}-message window will not be acquired",
                    self.account_id,
                    delta.beyond_window,
                    limits.mailbox_window
                );
            }
            log::info!(
                "imap sync for {}: {mailbox:?} backfill — acquiring {} this round, {} still pending",
                self.account_id,
                delta.new_uids.len(),
                remaining_after_chunk
            );
        }

        // New mail: identity pass + (for hot mailboxes) body fetch, threading
        // inputs, and location rows. Factored into `ingest_new_uids` so the
        // explicit-UID acquire path (`acquire_uids`, Phase 5 run 3) runs the
        // byte-identical ingest for a search's UID list; `refresh_mailbox_with`
        // keeps calling it with `delta.new_uids`, so the existing sync tests
        // (the contract) are unchanged.
        let ingest = self
            .ingest_new_uids(
                session,
                mailbox,
                server_uidvalidity,
                &delta.new_uids,
                makes_hot,
            )
            .await?;
        // Durable round preparation: assemble the `SyncRoundWrite` from the
        // delta, the server flags/labels and the ingest outcome. Pure — the
        // single commit still happens after threading, below.
        let prepared = prepare_sync_round(
            SyncRoundInputs {
                mailbox,
                server_uidvalidity,
                server_exists,
                server_uidnext,
                new_last_sweep_at,
                now,
                epoch,
                sent_backfill_low_uid: sent_backfill_write,
                server_modseq,
                pin_releases,
                delta: &delta,
                local_locations: &local_locations,
                by_uid: &by_uid,
                server_flags: &server_view.flags_by_uid,
                server_labels,
                effective_pins: &effective_pins,
            },
            ingest,
        );
        let PreparedSyncRound {
            mut round,
            changed_message_ids,
            dropped_message_ids,
            threading_inputs,
            gmail_threads,
            new_message_ids,
        } = prepared;

        // Existing assignments seed the threader. The body cache is used
        // later by the engine to normalize the committed messages.
        let (mut outcome, message_tokens) = self.thread_new_messages(threading_inputs).await?;
        let store = self.store.clone();
        let generation = mail_work::run(move || {
            outcome.assignments.extend(gmail_threads);

            // Resolve each message's thread id after this round's assignments, so
            // hotness and journaling see the final grouping.
            let mut assignment_of: std::collections::BTreeMap<String, String> =
                std::collections::BTreeMap::new();
            for (message_id, thread_id) in &outcome.assignments {
                assignment_of.insert(message_id.clone(), thread_id.clone());
            }

            // Changed thread ids: threading effects, plus the threads of any
            // flag-changed / deleted / dropped message.
            let mut changed_threads: std::collections::BTreeSet<String> =
                outcome.changed_threads.iter().cloned().collect();
            let touched: BTreeSet<_> = changed_message_ids
                .iter()
                .chain(&dropped_message_ids)
                .map(String::as_str)
                .collect();
            let prior_threads = store.threads_for_messages(&touched).map_err(db_err)?;
            for message_id in touched {
                if let Some(thread) = prior_threads.get(message_id) {
                    changed_threads.insert(thread.clone());
                }
            }
            for (_, thread_id) in &outcome.assignments {
                changed_threads.insert(thread_id.clone());
            }

            // Hotness (item 5): a thread with a NEW location in INBOX/Sent is hot.
            // Resolve each new message to its (post-assignment) thread id. A merge
            // survivor is carried across aliases by commit_sync_round's resolver.
            let mut hot_threads: std::collections::BTreeSet<String> =
                std::collections::BTreeSet::new();
            if makes_hot {
                for message_id in &new_message_ids {
                    if let Some(thread) = assignment_of
                        .get(message_id)
                        .or_else(|| prior_threads.get(message_id))
                    {
                        hot_threads.insert(thread.clone());
                    }
                }
            }

            round.thread_assignments = outcome.assignments;
            round.aliases = outcome.aliases;
            round.message_tokens = message_tokens;
            // Only hot threads (including newly hot ones) reach the engine.
            round.changed_threads = store
                .journalable_threads(changed_threads, &hot_threads)
                .map_err(db_err)?;
            round.hot_threads = hot_threads.into_iter().collect();

            // Idle round: nothing content-changed. Still persist cadence counters
            // (item 4) without bumping the generation. commit_sync_round handles
            // the mailbox_state write on an empty round.
            let generation = store.commit_sync_round(&round).map_err(db_err)?;
            if let Some(trace) = trace {
                trace.mailbox_commit(
                    mailbox_role,
                    server_exists,
                    uidvalidity_changed,
                    &round,
                    generation,
                );
            }
            store.prune_journal().map_err(db_err)?;
            Ok(generation)
        })
        .await?;

        // The commit landed, so the backfill cache may follow it: while a
        // chunked backfill still has rounds owed, cache this round's UID
        // list under its counters for the next chunk; otherwise drop any
        // entry (backfill complete, or a mailbox that is not chunked).
        if is_chunked && remaining_after_chunk > 0 {
            self.backfill_uid_cache.store(
                mailbox.to_owned(),
                BackfillUidSnapshot {
                    uidvalidity: server_uidvalidity,
                    exists: server_exists,
                    uidnext: server_uidnext,
                    window: limits.mailbox_window,
                    server_uids: server_uids.clone(),
                    beyond_window,
                },
            );
        } else {
            self.backfill_uid_cache.remove(mailbox);
        }
        Ok(generation)
    }

    /// Ingest a list of UIDs in one mailbox: for each UID run the SAME identity
    /// pass → (hot: body fetch) → threading-input derivation → location row the
    /// live-sync new-mail loop runs, in UID batches. Returns the accumulated
    /// location rows, threading inputs and message-id lists for the caller to
    /// fold into its round. Does NOT touch the round, the delta or the store's
    /// generation — it is the pure ingest step shared by `refresh_mailbox_with`
    /// (driven by `delta.new_uids`) and `acquire_uids` (driven by a search's
    /// explicit UID list), so both behave byte-identically. `makes_hot` selects
    /// the hot (identity+body) vs index-tier (headers only) path exactly as the
    /// live loop did.
    async fn ingest_new_uids(
        &self,
        session: &mut dyn ImapSession,
        mailbox: &str,
        server_uidvalidity: i64,
        uids: &[u32],
        makes_hot: bool,
    ) -> ProviderResult<IngestOutcome> {
        let mut outcome = IngestOutcome::default();
        if uids.is_empty() {
            return Ok(outcome);
        }
        let store = self.store.clone();
        let known_gmail =
            mail_work::run(move || store.uses_native_labels().map_err(db_err)).await?;
        for batch in chunk(uids, policy::UID_BATCH_SIZE) {
            // One header fetch serves both tiers (and, on Gmail, carries the
            // native thread ids in the same round trip). References and
            // In-Reply-To come from the wire header block even when the body
            // is cached; only a sparse wire block needs cached-body evidence.
            let rows = session.uid_fetch_identity_index(batch).await?;
            if rows.is_empty() {
                continue;
            }
            let store = self.store.clone();
            let cache = self.cache.clone();
            let name = mailbox.to_owned();
            let (rows, ids, gmail_threads, mut cached) = mail_work::run(move || {
                let ids = store
                    .resolve_message_identities(
                        &name,
                        server_uidvalidity,
                        rows.iter()
                            .map(|(row, _, _)| (i64::from(row.uid), &row.inputs)),
                    )
                    .map_err(db_err)?;
                let observations = rows
                    .iter()
                    .zip(&ids)
                    .map(|((_, _, thread), id)| Ok((id.as_str(), *thread)))
                    .collect::<ProviderResult<Vec<_>>>()?;
                let gmail_threads = store
                    .resolve_gmail_threads(&observations, known_gmail)
                    .map_err(db_err)?;
                let cached = if makes_hot {
                    cache.cached_message_ids(&ids).map_err(db_err)?
                } else {
                    Default::default()
                };
                Ok((rows, ids, gmail_threads, cached))
            })
            .await?;
            // Wire headers are authoritative. A sparse block (any threading
            // field absent) is completed from the body only where that is
            // cheap and can change the outcome: a body fetched this round is
            // parsed from the bytes already in memory, and an already-cached
            // body is read only when its message has no thread yet. A threaded
            // message keeps its thread through its stable-id token, so a root
            // that was threaded before is never reread.
            let mut pending_threading: Vec<(String, rfc822::ThreadingHeaders, Option<String>)> =
                Vec::new();
            let mut from_body: HashMap<String, rfc822::ThreadingHeaders> = HashMap::new();
            let mut cached_candidates: BTreeSet<String> = BTreeSet::new();
            let mut to_fetch: Vec<(u32, String, usize, bool)> = Vec::new();
            let mut to_fetch_index: HashMap<String, usize> = HashMap::new();
            for (((row, headers, _), message_id), gmail_thread) in
                rows.into_iter().zip(ids).zip(gmail_threads)
            {
                let needs_threading = gmail_thread.is_none() && is_sparse_threading_block(&headers);
                if makes_hot && !cached.contains(&message_id) {
                    if let Some(&idx) = to_fetch_index.get(&message_id) {
                        to_fetch[idx].3 |= needs_threading;
                    } else {
                        to_fetch_index.insert(message_id.clone(), to_fetch.len());
                        to_fetch.push((
                            row.uid,
                            message_id.clone(),
                            row.inputs.rfc822_size as usize,
                            needs_threading,
                        ));
                    }
                } else if needs_threading && cached.contains(&message_id) {
                    cached_candidates.insert(message_id.clone());
                }
                if let Some(labels) = row.labels {
                    outcome.label_snapshots.push((message_id.clone(), labels));
                }
                outcome.locations.push(ImapLocation {
                    mailbox: mailbox.to_owned(),
                    uidvalidity: server_uidvalidity,
                    uid: i64::from(row.uid),
                    message_id: message_id.clone(),
                    flags_json: serde_json::to_string(&row.flags)
                        .unwrap_or_else(|_| "[]".to_string()),
                    modseq: None,
                });
                outcome.new_message_ids.push(message_id.clone());
                if let Some(thread) = gmail_thread {
                    outcome.gmail_threads.push((message_id, thread));
                } else {
                    pending_threading.push((message_id, headers, row.inputs.message_id));
                }
            }

            if !to_fetch.is_empty() {
                let mode = self.settings.attachment_download_mode;
                let mut eager_fetch = Vec::new();
                let mut lazy_fetch = Vec::new();
                for item in &to_fetch {
                    if policy::should_use_bodystructure(mode, item.2) {
                        lazy_fetch.push(item.clone());
                    } else {
                        eager_fetch.push(item);
                    }
                }

                let now = (self.now)();
                if !eager_fetch.is_empty() {
                    let pending: Vec<PendingBodyFetch<'_>> = eager_fetch
                        .iter()
                        .map(|(uid, message_id, advertised_size, read_threading)| {
                            PendingBodyFetch {
                                uid: *uid,
                                message_id,
                                advertised_size: *advertised_size,
                                read_threading: *read_threading,
                            }
                        })
                        .collect();
                    let mut fetcher = SessionBodyFetcher { session };
                    let (stored_ids, fetched_threading, overflow) =
                        cache_bodies_with_overflow(&mut fetcher, &self.cache, &pending, now)
                            .await?;
                    cached.extend(stored_ids);
                    from_body.extend(fetched_threading);
                    lazy_fetch.extend(overflow);
                }

                if !lazy_fetch.is_empty() {
                    let (stored_ids, fetched_threading) =
                        fetch_partial_batch_or_fallback(session, &self.cache, &lazy_fetch, now)
                            .await?;
                    cached.extend(stored_ids);
                    from_body.extend(fetched_threading);
                }
            }

            if !cached_candidates.is_empty() {
                let store = self.store.clone();
                let cache = self.cache.clone();
                let read = mail_work::run(move || {
                    let threaded = store
                        .threads_for_messages(
                            &cached_candidates.iter().map(String::as_str).collect(),
                        )
                        .map_err(db_err)?;
                    let mut headers = HashMap::new();
                    for id in cached_candidates {
                        if threaded.contains_key(&id) {
                            continue;
                        }
                        match cache.get_cached(&id).map_err(db_err)? {
                            Some(crate::db::imap::CachedMessageBody::Full(body)) => {
                                headers
                                    .insert(id, threading_headers_from_header_section(&body.raw));
                            }
                            Some(crate::db::imap::CachedMessageBody::Partial(partial)) => {
                                headers.insert(id, parse_threading_headers(&partial.headers));
                            }
                            None => {}
                        }
                    }
                    Ok(headers)
                })
                .await?;
                from_body.extend(read);
            }
            for (message_id, wire, identity_message_id) in pending_threading {
                let headers = complete_threading_headers(
                    wire,
                    from_body.get(&message_id).cloned(),
                    identity_message_id,
                );
                outcome.threading_inputs.push(ThreadingInput {
                    message_id,
                    message_id_header: headers.message_id,
                    in_reply_to: headers.in_reply_to,
                    references: headers.references,
                });
            }
        }
        Ok(outcome)
    }

    /// Acquire an EXPLICIT list of UIDs in one mailbox and PIN them, for the
    /// server-search ingest path (Phase 5 run 3; run 4 is the only caller).
    ///
    /// A search hit is usually OLD — outside the mailbox's newest-N sync window
    /// — so acquiring it the way `refresh_mailbox_with` acquires new mail is not
    /// enough: the next poll's delta would age the out-of-window location out of
    /// an evicting mailbox and delete it. So every UID this acquires is also
    /// PINNED (schema v70): the delta then retains it until the SERVER expunges
    /// it or the pin's TTL releases it. Acquired threads are marked HOT so the
    /// engine ingests them (only hot threads are journaled) and the emptied-
    /// thread grace protects them if a pinned location later vanishes; hotness
    /// adds no INBOX label (labels come from the location's mailbox, not from
    /// hotness), so INBOX semantics stay correct — an Archive hit is labelled
    /// `folder:Archive`, never INBOX, and never appears in `list_inbox`.
    ///
    /// Steps, all in ONE transaction (a failure before commit writes nothing):
    ///   1. EXAMINE (read-only — never SELECT, so acquiring never sets `\Seen`).
    ///   2. Verify the server's UIDVALIDITY matches the caller's expectation
    ///      (the incarnation its UID list is addressed under); on a mismatch
    ///      REFUSE with [`AcquireError::UidValidityMismatch`] rather than
    ///      ingesting under the wrong incarnation.
    ///   3. Skip UIDs already located locally (no duplicate message/location),
    ///      but still PIN them (idempotently refreshing an existing pin's TTL).
    ///   4. Fetch + thread the rest (via the shared `ingest_new_uids`).
    ///   5. Enforce [`policy::MAX_SEARCH_PINS`] per account: pin up to the cap,
    ///      NEWEST (highest UID) first, and REFUSE the over-cap UIDs — reported
    ///      in [`AcquireOutcome::skipped_over_cap`], never silently dropped and
    ///      never evicting an existing pin. A refused UID is NOT acquired at all
    ///      (acquiring an unpinned out-of-window hit would just let it age out
    ///      next poll, which defeats the purpose), so partial acceptance is the
    ///      documented behaviour.
    ///
    /// Returns the affected thread ids (resolved through merge aliases) so the
    /// caller can report them. Bodies may be cached eagerly during the fetch
    /// (the body cache is rebuildable and keyed by stable id), exactly as the
    /// live sync does — only the durable location/thread/pin/hot/journal writes
    /// are deferred to the atomic commit.
    #[cfg(test)]
    pub(super) async fn acquire_uids(
        &self,
        session: &mut dyn ImapSession,
        entry: &plan::PlanEntry,
        uids: &[u32],
        expected_uidvalidity: i64,
    ) -> Result<AcquireOutcome, AcquireError> {
        let mailbox = entry.mailbox.as_str();
        self.ensure_mailbox_synced(entry).await?;

        // 1. EXAMINE (read-only).
        let status = session
            .examine(mailbox)
            .await
            .map_err(AcquireError::Provider)?;
        let server_uidvalidity =
            crate::provider::imap::session::require_uidvalidity(&status, mailbox)
                .map_err(AcquireError::Provider)?;

        // 2. UIDVALIDITY guard: refuse rather than ingest under the wrong
        // incarnation. The caller's UID list is meaningful only under the
        // incarnation it was searched in.
        if server_uidvalidity != expected_uidvalidity {
            return Err(AcquireError::UidValidityMismatch {
                mailbox: mailbox.to_string(),
                expected: expected_uidvalidity,
                found: server_uidvalidity,
            });
        }

        self.acquire_uids_inner(session, entry, uids, server_uidvalidity)
            .await
    }

    /// Acquire UIDs in a mailbox the caller has ALREADY EXAMINEd on this
    /// session, under the UIDVALIDITY that EXAMINE reported. Server search
    /// and snooze recovery each EXAMINE once per mailbox before searching,
    /// so re-EXAMINing here would be a redundant round trip per mailbox.
    pub(super) async fn acquire_examined_uids(
        &self,
        session: &mut dyn ImapSession,
        entry: &plan::PlanEntry,
        uids: &[u32],
        examined_uidvalidity: i64,
    ) -> Result<AcquireOutcome, AcquireError> {
        self.ensure_mailbox_synced(entry).await?;
        self.acquire_uids_inner(session, entry, uids, examined_uidvalidity)
            .await
    }

    /// Only a mailbox the sync visits can hold a pin: TTL release, flag
    /// refresh and expunge detection all run inside that mailbox's sync
    /// round. A pin in a mailbox outside the sync cap would never be
    /// maintained or released, so refuse before any network work.
    async fn ensure_mailbox_synced(&self, entry: &plan::PlanEntry) -> Result<(), AcquireError> {
        let mailbox = entry.mailbox.as_str();
        if !entry.synced_now
            || !self
                .sync_plan()
                .await
                .map_err(AcquireError::Provider)?
                .sync_eligible_mailboxes()
                .contains(mailbox)
        {
            return Err(AcquireError::MailboxNotSynced {
                mailbox: mailbox.to_string(),
            });
        }
        Ok(())
    }

    /// The post-EXAMINE body of [`acquire_uids`](Self::acquire_uids): steps
    /// 3+ under an already-verified `server_uidvalidity`.
    async fn acquire_uids_inner(
        &self,
        session: &mut dyn ImapSession,
        entry: &plan::PlanEntry,
        uids: &[u32],
        server_uidvalidity: i64,
    ) -> Result<AcquireOutcome, AcquireError> {
        let mailbox = entry.mailbox.as_str();
        let now = (self.now)();
        // Acquired threads are hot (see the doc comment): the search ingest
        // path always marks hot so the engine ingests the thread and the
        // emptied-thread grace protects it. This is independent of the
        // mailbox's role — an Archive hit is still hot (but unlabelled INBOX).
        // Whether to fetch bodies at ingest: a message we will show needs its
        // body, so the acquire path always fetches like a hot mailbox.
        let fetch_bodies = true;

        // 3. Partition the requested UIDs into already-local (skip the fetch,
        // but still pin) and to-fetch. Dedup and sort so "newest first" for the
        // cap is well-defined.
        let mut unique: Vec<u32> = uids.to_vec();
        unique.sort_unstable();
        unique.dedup();

        let store = self.store.clone();
        let name = mailbox.to_owned();
        let (unique, local) = mail_work::run(move || {
            let local = store
                .uid_acquisition_state(&name, server_uidvalidity, &unique)
                .map_err(db_err)?;
            Ok((unique, local))
        })
        .await
        .map_err(AcquireError::Provider)?;
        let (already_local, to_fetch): (Vec<_>, Vec<_>) = unique
            .iter()
            .copied()
            .partition(|uid| local.messages.contains_key(uid));

        // A UID already pinned refreshes in place and consumes no new room.
        let new_pin_candidates: Vec<_> = unique
            .into_iter()
            .filter(|uid| !local.pinned.contains(uid))
            .collect();
        let existing_total = local.pin_count;
        let cap = policy::cap_search_pins(existing_total, new_pin_candidates.len());
        // Newest-first acceptance: keep the highest `accepted` UIDs among the
        // new candidates; the rest are refused.
        let refused_count = cap.refused;
        let accepted_new: std::collections::BTreeSet<u32> = new_pin_candidates
            .iter()
            .rev()
            .take(cap.accepted)
            .copied()
            .collect();
        // The UIDs this acquisition will PIN: every refresh (already pinned)
        // plus the accepted new ones. A refused new UID is pinned by neither,
        // and is not fetched/located either.
        let pinned_now: std::collections::BTreeSet<u32> = local
            .pinned
            .iter()
            .copied()
            .chain(accepted_new.iter().copied())
            .collect();

        // The UIDs we will actually fetch bodies for: to-fetch UIDs that are
        // being pinned this round (a refused UID is skipped entirely).
        let fetch_set: Vec<u32> = to_fetch
            .iter()
            .copied()
            .filter(|uid| pinned_now.contains(uid))
            .collect();

        // 4. Fetch + thread the to-acquire set via the shared ingest step.
        let ingest = self
            .ingest_new_uids(
                session,
                mailbox,
                server_uidvalidity,
                &fetch_set,
                fetch_bodies,
            )
            .await
            .map_err(AcquireError::Provider)?;

        let mut round = SyncRoundWrite {
            locations: ingest.locations,
            label_snapshots: ingest.label_snapshots,
            ..Default::default()
        };

        // Pin every UID we are keeping (refresh or newly accepted), at `now`,
        // but ONLY if it has a location after this round: an already-local
        // UID, or one the fetch actually returned. A UID expunged between the
        // caller's SEARCH and this FETCH yields no location, and a pin without
        // a location is never released by the delta (which only deletes local
        // UIDs), so it would sit in the cap until its TTL.
        let located_after: std::collections::BTreeSet<u32> = already_local
            .iter()
            .copied()
            .chain(round.locations.iter().map(|l| l.uid as u32))
            .collect();
        for &uid in pinned_now.intersection(&located_after) {
            round
                .pin_upserts
                .push((mailbox.to_string(), server_uidvalidity, uid as i64, now));
        }

        // Thread the newly-fetched messages, seeding prior thread state from
        // PERSISTED tokens, exactly as the live loop does.
        let (mut outcome, message_tokens) = self
            .thread_new_messages(ingest.threading_inputs)
            .await
            .map_err(AcquireError::Provider)?;
        let store = self.store.clone();
        mail_work::run(move || {
            outcome.assignments.extend(ingest.gmail_threads);

            let mut assignment_of: std::collections::BTreeMap<String, String> =
                std::collections::BTreeMap::new();
            for (message_id, thread_id) in &outcome.assignments {
                assignment_of.insert(message_id.clone(), thread_id.clone());
            }

            // Affected threads: every acquired message's thread, plus every
            // already-local pinned UID's thread (so re-pinning an existing hit also
            // keeps/affirms its thread hot), resolved through aliases.
            let mut affected_threads: std::collections::BTreeSet<String> =
                std::collections::BTreeSet::new();
            let existing_pinned = already_local
                .iter()
                .filter(|uid| pinned_now.contains(uid))
                .filter_map(|uid| local.messages.get(uid));
            let touched: BTreeSet<_> = existing_pinned
                .clone()
                .chain(&ingest.new_message_ids)
                .map(String::as_str)
                .collect();
            let prior_threads = store.threads_for_messages(&touched).map_err(db_err)?;
            for message_id in &ingest.new_message_ids {
                if let Some(thread) = assignment_of
                    .get(message_id)
                    .or_else(|| prior_threads.get(message_id))
                {
                    affected_threads.insert(thread.clone());
                }
            }
            for message_id in existing_pinned {
                if let Some(thread) = prior_threads.get(message_id) {
                    affected_threads.insert(thread.clone());
                }
            }
            for (_, thread_id) in &outcome.assignments {
                affected_threads.insert(thread_id.clone());
            }

            round.thread_assignments = outcome.assignments;
            round.aliases = outcome.aliases;
            round.message_tokens = message_tokens;

            // Journal both the affected ids and their prior survivors, then
            // report the survivors after this commit's aliases are in place.
            let aliases = store
                .aliases_for_threads(&affected_threads)
                .map_err(db_err)?;
            round.hot_threads = aliases
                .values()
                .cloned()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            round.changed_threads = affected_threads
                .iter()
                .cloned()
                .chain(round.hot_threads.iter().cloned())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();

            let generation = store.commit_sync_round(&round).map_err(db_err)?;
            store.prune_journal().map_err(db_err)?;
            let affected = store
                .aliases_for_threads(&affected_threads)
                .map_err(db_err)?
                .into_values()
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();

            Ok(AcquireOutcome {
                generation,
                affected_threads: affected,
                skipped_over_cap: refused_count,
            })
        })
        .await
        .map_err(AcquireError::Provider)
    }

    /// The server's UIDs for the newest `window` messages of a mailbox with
    /// `exists` messages, plus whichever of the `retained` UIDs below that
    /// window are still on the server, and how many messages lie beyond the
    /// window. Uses a sequence-range `UID SEARCH` for the window and
    /// `UID SEARCH UID <set>` for retained locations, so the cost scales with
    /// the window and the local mail, not the size of the server mailbox.
    async fn live_server_uids(
        &self,
        session: &mut dyn ImapSession,
        exists: u32,
        window: usize,
        retained: &[u32],
    ) -> ProviderResult<(Vec<u32>, usize)> {
        let Some(query) = policy::newest_window_query(exists, window) else {
            // An empty mailbox holds nothing to search for.
            return Ok((Vec::new(), 0));
        };
        let mut uids = session.uid_search(&query).await?;
        let beyond_window = (exists as usize).saturating_sub(uids.len());
        if beyond_window > 0 {
            // Every live UID above the window's lowest is in the window, so
            // only retained UIDs below it need a liveness check.
            let lowest = uids.iter().copied().min().unwrap_or(u32::MAX);
            let mut below: Vec<u32> = retained
                .iter()
                .copied()
                .filter(|uid| *uid < lowest)
                .collect();
            below.sort_unstable();
            below.dedup();
            for batch in chunk(&below, policy::UID_BATCH_SIZE) {
                let set = policy::uid_ranges(batch);
                uids.extend(session.uid_search(&format!("UID {set}")).await?);
            }
        }
        uids.sort_unstable();
        uids.dedup();
        Ok((uids, beyond_window))
    }

    /// Fetch FLAGS (and Gmail labels) for those of `uids` whose modseq is
    /// above `modseq`, in `CHANGEDSINCE` fetches over compact UID ranges,
    /// chunked by [`policy::UID_BATCH_SIZE`]. A sparse set (a pinned old UID
    /// plus a recent window) must not blow up into its whole span: the gaps
    /// are not requested at all. The server returns only changed messages;
    /// any outside `uids` are ignored.
    pub(super) async fn fetch_changed_flags(
        &self,
        session: &mut dyn ImapSession,
        uids: &[u32],
        modseq: u64,
    ) -> ProviderResult<(
        std::collections::BTreeMap<u32, Vec<String>>,
        std::collections::BTreeMap<u32, Vec<String>>,
    )> {
        let mut flags_by_uid = std::collections::BTreeMap::new();
        let mut labels_by_uid = std::collections::BTreeMap::new();
        let mut sorted: Vec<u32> = uids.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        if sorted.is_empty() {
            return Ok((flags_by_uid, labels_by_uid));
        }
        let wanted: std::collections::BTreeSet<u32> = sorted.iter().copied().collect();
        for batch in chunk(&sorted, policy::UID_BATCH_SIZE) {
            for (uid, flags, labels) in crate::provider::imap::fetch::fetch_flags_changed_since(
                session,
                &policy::uid_ranges(batch),
                modseq,
            )
            .await?
            {
                if !wanted.contains(&uid) {
                    continue;
                }
                flags_by_uid.insert(uid, flags);
                if let Some(labels) = labels {
                    labels_by_uid.insert(uid, labels);
                }
            }
        }
        Ok((flags_by_uid, labels_by_uid))
    }

    /// Fetch FLAGS for a UID set, batched, returning uid -> wire flags. Uses
    /// the FLAGS-ONLY fetch item (no body, no headers, no size), so the
    /// per-poll flag sweep over the window is cheap even at the ceiling.
    pub(super) async fn fetch_flags(
        &self,
        session: &mut dyn ImapSession,
        uids: &[u32],
    ) -> ProviderResult<(
        std::collections::BTreeMap<u32, Vec<String>>,
        std::collections::BTreeMap<u32, Vec<String>>,
    )> {
        let mut out = std::collections::BTreeMap::new();
        let mut labels_by_uid = std::collections::BTreeMap::new();
        for batch in chunk(uids, policy::UID_BATCH_SIZE) {
            if batch.is_empty() {
                continue;
            }
            let set = uid_set(batch);
            for (uid, flags, labels) in
                crate::provider::imap::fetch::fetch_flags_only(session, &set).await?
            {
                out.insert(uid, flags);
                if let Some(labels) = labels {
                    labels_by_uid.insert(uid, labels);
                }
            }
        }
        Ok((out, labels_by_uid))
    }

    /// Seed the threader's prior state from PERSISTED tokens — never from
    /// cached bodies. Given the tokens the incoming batch carries, the store
    /// finds existing messages that share any token, resolves their threads
    /// through aliases, and returns each seeded thread's full token set plus
    /// its persisted creation generation. Only the threads the batch can
    /// actually touch are seeded, so cost scales with the batch, not with all
    /// mail, and an index-tier message with no cached body threads fine.
    ///
    /// `thread_state_loads` still counts a real load here (an idle round
    /// skips it, as before), so the 75f2704 counter test stays meaningful.
    #[cfg(test)]
    pub(super) fn load_thread_state_from_tokens(
        &self,
        batch_tokens: &[String],
    ) -> ProviderResult<ThreadState> {
        Self::seed_thread_state(&self.store, &self.thread_state_loads, batch_tokens)
    }

    fn seed_thread_state(
        store: &ImapStateStore,
        loads: &std::sync::atomic::AtomicUsize,
        batch_tokens: &[String],
    ) -> ProviderResult<ThreadState> {
        loads.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut state = ThreadState::new();
        let seeded = store.seed_state_for_tokens(batch_tokens).map_err(db_err)?;
        for (thread_id, (created_generation, tokens)) in seeded {
            state.seed(&thread_id, created_generation, &tokens);
        }
        Ok(state)
    }

    /// Run the one-time, idempotent, bounded-batch, crash-resumable upgrade
    /// backfill that fills `imap_message_tokens` for threads that predate v59
    /// (a database with threaded mail from 0.94.x has no token rows). It reads
    /// each cached body's header section with the same parser as the wire
    /// header pass, so backfilled tokens match what live ingest would write. A
    /// message with no cached body gets only its stable-id token (matching
    /// c77fa3f's absent-body behaviour). It runs just before the first threading that needs tokens;
    /// a new account is already marked done, so this returns immediately.
    ///
    /// Each message's tokens are written in their own transaction and the
    /// completion flag is set only after the queue drains, so a crash mid-way
    /// leaves every finished message whole and the next run resumes from the
    /// messages still missing tokens.
    #[cfg(test)]
    pub(super) fn ensure_tokens_backfilled(&self) -> ProviderResult<()> {
        Self::backfill_tokens(&self.store, &self.cache)
    }

    fn backfill_tokens(store: &ImapStateStore, cache: &BodyCache) -> ProviderResult<()> {
        if store.tokens_backfilled().map_err(db_err)? {
            return Ok(());
        }
        use crate::provider::imap::identity::normalize_message_id;
        loop {
            let batch = store
                .messages_missing_tokens(policy::TOKEN_BACKFILL_BATCH_SIZE)
                .map_err(db_err)?;
            if batch.is_empty() {
                break;
            }
            for message_id in &batch {
                // Reconstruct this message's token set from its cached body.
                // No body (expunged, oversize-skipped, index-tier) => only the
                // stable-id anchor, exactly as c77fa3f seeded such a message.
                let tokens = match cache.get_cached(message_id).map_err(db_err)? {
                    Some(cached) => {
                        let headers = match cached {
                            crate::db::imap::CachedMessageBody::Full(body) => {
                                threading_headers_from_header_section(&body.raw)
                            }
                            crate::db::imap::CachedMessageBody::Partial(partial) => {
                                parse_threading_headers(&partial.headers)
                            }
                        };
                        let input = ThreadingInput {
                            message_id: message_id.clone(),
                            message_id_header: headers
                                .message_id
                                .as_deref()
                                .map(normalize_message_id)
                                .or_else(|| Some(message_id.clone())),
                            in_reply_to: headers.in_reply_to,
                            references: headers.references,
                        };
                        input.token_set()
                    }
                    None => vec![message_id.clone()],
                };
                store
                    .write_message_tokens(message_id, &tokens)
                    .map_err(db_err)?;
            }
            // A full batch that returned fewer than the limit means the queue
            // is drained; loop once more only if it was exactly the limit.
            if batch.len() < policy::TOKEN_BACKFILL_BATCH_SIZE {
                break;
            }
        }
        store.mark_tokens_backfilled().map_err(db_err)?;
        Ok(())
    }

    async fn thread_new_messages(
        &self,
        inputs: Vec<ThreadingInput>,
    ) -> ProviderResult<(threading::ThreadingOutcome, Vec<(String, Vec<String>)>)> {
        if inputs.is_empty() {
            return Ok((threading::ThreadingOutcome::default(), Vec::new()));
        }
        let store = self.store.clone();
        let cache = self.cache.clone();
        let loads = self.thread_state_loads.clone();
        mail_work::run(move || {
            Self::backfill_tokens(&store, &cache)?;
            let message_tokens: Vec<_> = inputs
                .iter()
                .map(|input| (input.message_id.clone(), input.token_set()))
                .collect();
            let tokens: Vec<_> = message_tokens
                .iter()
                .flat_map(|(_, tokens)| tokens.iter().cloned())
                .collect();
            let mut state = Self::seed_thread_state(&store, &loads, &tokens)?;
            Ok((threading::thread_batch(&mut state, &inputs), message_tokens))
        })
        .await
    }

    pub(super) async fn commit_sync_round(&self, round: SyncRoundWrite) -> ProviderResult<u64> {
        let store = self.store.clone();
        mail_work::run(move || store.commit_sync_round(&round).map_err(db_err)).await
    }

    /// TEST-ONLY ORACLE: the pre-5b1 body-parsing seeder, kept so the
    /// equivalence tests can assert the token loader threads identically. It
    /// reads every cached body's header section (what 5b-1 removed from the
    /// hot path) with the same parser as the backfill; it must never be called
    /// from production.
    #[cfg(test)]
    pub(super) fn load_thread_state(&self) -> ProviderResult<ThreadState> {
        use crate::provider::imap::identity::normalize_message_id;
        let mut state = ThreadState::new();
        let rows = self.store.all_message_threads().map_err(db_err)?;
        let mut by_thread: std::collections::BTreeMap<String, (u64, Vec<String>)> =
            std::collections::BTreeMap::new();
        for (message_id, thread_id, created) in rows {
            let entry = by_thread
                .entry(
                    self.store
                        .resolve_thread_alias(&thread_id)
                        .map_err(db_err)?,
                )
                .or_insert((created, Vec::new()));
            entry.0 = entry.0.min(created);
            entry.1.push(message_id);
        }
        for (thread_id, (created_generation, message_ids)) in by_thread {
            let mut tokens: Vec<String> = Vec::new();
            for message_id in &message_ids {
                tokens.push(message_id.clone());
                if let Some(cached) = self.cache.get_cached(message_id).map_err(db_err)? {
                    let headers = match cached {
                        crate::db::imap::CachedMessageBody::Full(body) => {
                            threading_headers_from_header_section(&body.raw)
                        }
                        crate::db::imap::CachedMessageBody::Partial(partial) => {
                            parse_threading_headers(&partial.headers)
                        }
                    };
                    let input = ThreadingInput {
                        message_id: message_id.clone(),
                        message_id_header: headers.message_id.clone(),
                        in_reply_to: headers.in_reply_to,
                        references: headers.references,
                    };
                    tokens.extend(input.reference_tokens().0);
                    if let Some(raw_id) = headers.message_id {
                        let normalized = normalize_message_id(&raw_id);
                        if !normalized.is_empty() {
                            tokens.push(normalized);
                        }
                    }
                }
            }
            state.seed(&thread_id, created_generation, &tokens);
        }
        Ok(state)
    }
}

#[async_trait]
impl MailSync for ImapProvider {
    async fn folder_backfill_pending(&self) -> ProviderResult<bool> {
        // Pending while the first coverage walk has not completed, or any
        // mailbox (in practice Sent) still has an incomplete chunked backfill.
        // Reading every mailbox's marker avoids resolving the Sent mailbox here.
        let store = self.store.clone();
        mail_work::run(move || {
            Ok(store.complete_walks().map_err(db_err)? == 0
                || store.any_backfill_incomplete().map_err(db_err)?)
        })
        .await
    }

    async fn watch_inbox(&self, watch: crate::provider::InboxWatch) -> ProviderResult<()> {
        let Some(mut session) =
            tokio::time::timeout(policy::IDLE_COMMAND_TIMEOUT, self.source.open_idle())
                .await
                .map_err(|_| {
                    ProviderError::TransientTransport(
                        "IMAP notification connection timed out".into(),
                    )
                })??
        else {
            return std::future::pending().await;
        };
        let supports_idle =
            tokio::time::timeout(policy::IDLE_COMMAND_TIMEOUT, session.capabilities())
                .await
                .map_err(|_| {
                    ProviderError::TransientTransport("IMAP capability check timed out".into())
                })??
                .iter()
                .any(|capability| super::super::write::capability_matches(capability, "IDLE"));
        if !supports_idle {
            let _ = tokio::time::timeout(policy::IDLE_COMMAND_TIMEOUT, session.logout()).await;
            drop(session);
            return std::future::pending().await;
        }
        tokio::time::timeout(policy::IDLE_COMMAND_TIMEOUT, session.examine(INBOX))
            .await
            .map_err(|_| {
                ProviderError::TransientTransport("IMAP IDLE mailbox selection timed out".into())
            })??;
        // The manager's shared activity lets this short-lived provider tell
        // an echo of its own writes from other clients' changes.
        let watch = match &self.manager {
            Some(manager) => super::self_echo::filter_self_echo(watch, manager.activity()),
            None => watch,
        };
        session.watch_inbox(watch).await
    }

    async fn thread_aliases(&self) -> ProviderResult<Vec<(String, String)>> {
        let store = self.store.clone();
        mail_work::run(move || store.thread_aliases().map_err(db_err)).await
    }

    async fn baseline_cursor(&self) -> ProviderResult<SyncCursor> {
        let refreshed = self.refresh_all().await?;
        self.inbox_baseline_from(refreshed.last).await
    }

    async fn inbox_baseline(&self) -> ProviderResult<SyncCursor> {
        let generation = self.refresh_inbox().await?;
        self.inbox_baseline_from(generation).await
    }

    async fn poll(&self, cursor: &SyncCursor) -> ProviderResult<SyncBatch> {
        let before = self.validate_cursor(cursor).await?;
        let refreshed = self.refresh_all().await?;
        self.changes_since(before, Some(refreshed.last)).await
    }

    async fn poll_inbox(&self, cursor: &SyncCursor) -> ProviderResult<SyncBatch> {
        let before = self.validate_cursor(cursor).await?;
        let generation = self.refresh_inbox().await?;
        self.changes_since(before, Some(generation)).await
    }

    async fn poll_folders(&self, cursor: &SyncCursor) -> ProviderResult<SyncBatch> {
        let before = self.validate_cursor(cursor).await?;
        let mut session = self.open_session().await?;
        // Folder visits precede the catalog refresh so a slow LIST or label
        // verification cannot prevent all known folders from making progress.
        // No prefetched snapshot here: folder visits deliberately precede
        // the catalog refresh, so the folder pass runs its own LIST-STATUS.
        self.refresh_folders_with(session.as_mut(), true, None)
            .await?;
        let _prefetched_list = self.refresh_catalog_if_due(session.as_mut()).await;
        drop(session);
        // Catalog retirement may have advanced the generation after the folder batch.
        self.changes_since(before, None).await
    }

    fn take_labels_changed(&self) -> Option<bool> {
        Some(self.store.take_labels_changed())
    }

    async fn list_inbox(&self, _page: Option<&str>) -> ProviderResult<ThreadPage> {
        // A single page from the local store: thread ids with an INBOX
        // location. next = None (no server paging this slice).
        let store = self.store.clone();
        mail_work::run(move || {
            let thread_ids = store.inbox_thread_ids().map_err(db_err)?;
            Ok(ThreadPage {
                thread_ids,
                next: None,
            })
        })
        .await
    }

    async fn prepare_snoozed_thread(&self, id: &str, references: &[String]) -> ProviderResult<()> {
        self.recover_snoozed_thread(id, references).await
    }

    async fn fetch_thread(&self, id: &str) -> ProviderResult<Vec<RawMessage>> {
        let store = self.store.clone();
        let id = id.to_owned();
        let thread = mail_work::run(move || {
            // Resolve an aliased (merged-away) id to its survivor.
            let thread_id = store.resolve_thread_alias(&id).map_err(db_err)?;
            let message_ids = store.messages_in_thread(&thread_id).map_err(db_err)?;

            // Does this thread have ANY live location right now? A message row can
            // outlive its last location (the location was expunged / the message
            // was moved to a mailbox not swept this poll), so "has messages" is not
            // "has a location". Zero locations is the trigger for the emptied-hot-
            // thread grace (Slice 5b-2 item 4).
            let mut has_any_location = false;
            for message_id in &message_ids {
                if !store
                    .locations_for_message(message_id)
                    .map_err(db_err)?
                    .is_empty()
                {
                    has_any_location = true;
                    break;
                }
            }

            if !has_any_location {
                // The thread has no locations. If it is (or ever was) HOT, do NOT
                // report NotFound immediately: another client may have moved a hot
                // message out of INBOX into a mailbox not swept this poll, so the
                // thread momentarily has zero locations but regains one as soon as
                // the destination is visited. Return `Ok(empty)` during the grace
                // (the engine's ingest_threads applies nothing and leaves the local
                // thread, its tasks and labels untouched), and `NotFound` only once
                // EMPTIED_THREAD_GRACE_WALKS completed COVERAGE EPOCHS have passed
                // (an epoch = every synced mailbox visited across one or more polls).
                if store.is_thread_hot(&thread_id).map_err(db_err)? {
                    let walks = store.complete_walks().map_err(db_err)?;
                    match store
                        .hot_thread_emptied_at_walk(&thread_id)
                        .map_err(db_err)?
                    {
                        None => {
                            // First observation of emptiness: start the grace
                            // clock at the current completed-epoch count and keep
                            // the local copy for now.
                            store
                                .mark_hot_thread_emptied(&thread_id, walks)
                                .map_err(db_err)?;
                            return Ok(None);
                        }
                        Some(emptied_at) => {
                            if policy::emptied_grace_expired(emptied_at, walks) {
                                // Grace spent: the thread really is gone.
                                return Err(ProviderError::NotFound);
                            }
                            // Still within the grace window.
                            return Ok(None);
                        }
                    }
                }
                // Not a hot thread (cold threads are never journaled, so the engine
                // never asks about one that is gone — but keep the original
                // contract): the engine deletes the local copy.
                return Err(ProviderError::NotFound);
            }

            // The thread regained (or still has) a location: clear any emptied
            // marker so a future emptiness restarts the grace from scratch.
            store.clear_hot_thread_emptied(&thread_id).map_err(db_err)?;

            Ok(Some((thread_id, message_ids)))
        })
        .await?;
        let Some((thread_id, message_ids)) = thread else {
            return Ok(Vec::new());
        };
        self.fetch_assigned_messages(&thread_id, &message_ids, None)
            .await
    }

    /// Server-side search (Phase 5 run 4). Thin wrapper over
    /// [`ImapProvider::search_detailed`]: it discards the rich result (partial
    /// reason, skipped/no-match notices, unsynced mailboxes, over-cap count —
    /// run 5 will surface those) and returns only the thread ids as a
    /// [`ThreadPage`]. `next` is always `None`: an IMAP search returns one
    /// bounded, deduplicated page (budget + deadline bound it), so there is no
    /// server paging token to hand back. A `Skipped` or `NoServerMatches`
    /// render returns an EMPTY page (never an error), so `search_and_ingest_
    /// missing` and the Sent backfill simply ingest nothing and move on.
    async fn search(&self, query: &str, page: Option<&str>) -> ProviderResult<ThreadPage> {
        let result = self.search_detailed(query, page).await?;
        Ok(ThreadPage {
            thread_ids: result.thread_ids,
            next: None,
        })
    }

    /// IMAP's report-carrying search (Phase 5 run 5): run the rich
    /// [`ImapProvider::search_detailed`] and map its outcome to the
    /// provider-neutral [`SearchReport`] the UI words, WITHOUT the caller ever
    /// branching on provider kind. A provider error still propagates as `Err`
    /// (the UI's existing "unavailable" state), unchanged. The thread-id page
    /// is byte-identical to [`MailSync::search`]'s (same ids, `next: None`).
    async fn search_with_report(
        &self,
        query: &str,
        page: Option<&str>,
    ) -> ProviderResult<(ThreadPage, SearchReport)> {
        let result = self.search_detailed(query, page).await?;
        let report = imap_search_report(&result);
        let page = ThreadPage {
            thread_ids: result.thread_ids,
            next: None,
        };
        Ok((page, report))
    }
}

#[cfg(test)]
#[path = "tests/refresh_round.rs"]
mod tests;
