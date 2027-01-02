# IMAP next: status, gaps, and roadmap

**Question:** Is ThreeStrands' IMAP support complete, well-rounded, and modern?

**Short answer:** For a local-first, direct-connect IMAP/SMTP client, yes. The
IMAP provider covers the full mail workflow — sync, search, triage, labels,
folders, drafts, sending, snooze, settings transfer, Microsoft OAuth2
(`XOAUTH2` / `OAUTHBEARER`) for Outlook.com / Microsoft 365, and Gmail-to-IMAP
conversion — and is unusually careful about protocol behavior, security, and
multi-device invariants. Remaining gaps are Stage 4 efficiency workloads and
numeric budgets, live Dovecot CI, Google IMAP `XOAUTH2` reuse (deferred behind
CASA verification for `https://mail.google.com/`), and optional protocol
extensions.

Architecture, protocol invariants, and strengths live in
[the IMAP design](imap-design.md) ([Strengths](imap-design.md#strengths)). This
file tracks only what is currently incomplete, deferred, or queued next.

## Scope and recent baseline

- Repository state: feature branch `imap-microsoft-oauth` (from `cb6e696d4`).
- Code footprint: `src-tauri/crates/core/src/provider/imap/` (24 top-level Rust
  source files plus `provider/`, `smtp/`, `write/`, and `fixtures/`; about
  58,000 lines and ~850 test functions), database layer at
  `src-tauri/crates/core/src/db/imap.rs`,
  `src-tauri/crates/core/src/db/imap_bodies.rs`,
  `src-tauri/crates/core/src/db/microsoft_oauth_clients.rs`, and
  `src-tauri/crates/core/src/db/imap/`, 7 frontend setup/settings components
  (`src/ImapAccountSetup.tsx`, `src/MicrosoftImapSetup.tsx`,
  `src/ImapServerSettings.tsx`, `src/ImapAttachmentSettings.tsx`,
  `src/ImapSendingSettings.tsx`, `src/ImapLabelEditorSettings.tsx`,
  `src/SwitchGmailToImap.tsx`), and the Dovecot test harness under
  `docker/dovecot-test/` and `scripts/dovecot-test-server.sh`.
- Recently completed (Dec 31, 2026 – Jan 1, 2027):
  - Microsoft OAuth2 (`XOAUTH2` / `OAUTHBEARER`) for Outlook.com / Microsoft
    365: Entra v2.0 PKCE loopback flow, built-in default + org Entra client
    catalog, dynamic `ImapAuthSource` token refresh retry across command,
    `IDLE`, and SMTP sessions, atomic test-before-save setup, and reconnect/UI
    support (`changes/imap-microsoft-oauth.md`).
  - `BODYSTRUCTURE` lazy attachment downloads (`AttachmentDownloadMode`:
    `Automatic`, `All`, `OnDemand`) plus batched `BODYSTRUCTURE`/header/eager-part
    ingestion with strict UID matching and single-UID fallback
    (`changes/imap-lazy-attachments.md`).
  - Large-mailbox round-trip wins: pure-arrival `UID <stored_uidnext>:*` fast
    path, `BackfillUidCache` across chunked backfill rounds, single-RTT Gmail
    identity/thread fetch, compact UID ranges, and single-`EXAMINE`
    search/snooze acquisition (`changes/imap-large-mailbox-wins.md`).
  - `LIST-STATUS` (RFC 5819) single-RTT mailbox discovery and multi-folder poll
    gating with batched `record_skipped_mailboxes` and sticky refusal fallback
    (`changes/imap-list-status.md`).

## Gaps and limits

| Gap | Status | Evidence and impact |
| --- | --- | --- |
| OAuth2 authentication (`XOAUTH2` / `OAUTHBEARER`) | Implemented for Microsoft 365 / Outlook.com; Google IMAP `XOAUTH2` deferred (CASA) | Microsoft Entra PKCE loopback flow, `OAUTHBEARER`/`XOAUTH2` wire plumbing in `connection.rs` and `smtp.rs`, dynamic `ImapAuthSource`, and `MicrosoftImapSetup.tsx` are implemented and verified against local stub OAuth + scripted TLS IMAP/SMTP servers. Live Entra registration verification remains a release gate. Google IMAP `XOAUTH2` reuse is deferred while public Google IMAP OAuth requires CASA verification for `https://mail.google.com/`. |
| Scale and efficiency budgets (Stage 4 scripted-server workloads) | Slice 1 established; Slices 2–3 open | `WireTelemetry` instrumentation in the fake mailbox plus four numeric-budget workloads (no-change steady-state poll, overlapping labels + lazy attachments, bulk flag changes + pure arrivals, UIDVALIDITY reset) are established in `provider/tests/efficiency_budgets.rs`. Still open: large All Mail backfill with foreground progress, reconnect / sleep-wake / multi-account workloads, and live Dovecot CI. |
| Live Dovecot integration tests in CI | Not in GitHub Actions | `docker/dovecot-test/` (`THREESTRANDS_IMAP_IT=1`) runs manually/locally only. Unit/scripted-server tests cover the same protocol paths, but live-server coverage depends on a local run. |
| `QRESYNC` / `VANISHED` (RFC 7162) | Not used | `session.rs::capabilities` treats `QRESYNC` as implying `CONDSTORE` only; deletions are found via window-bounded `UID SEARCH` (skipped on pure arrivals). Gmail IMAP, iCloud Mail, and Proton Mail Bridge do not advertise `QRESYNC`, and `async-imap` does not wrap `VANISHED`. |
| `OBJECTID` (RFC 8474) live `EMAILID` / `THREADID` | Namespace reserved; wire acquisition deferred | `identity.rs` reserves the `objectid-emailid` namespace; `fetch.rs` has only the pure parser; `provider/tests/identity_contract.rs` asserts `body.inputs.email_id == None` even when `OBJECTID` is advertised. |
| `UTF8=ACCEPT` (RFC 6855), `ESEARCH` (RFC 4731), `ID` (RFC 2971) | Deferred | No implementation under `provider/imap/`. Mailbox names use modified UTF-7 (`write.rs::encode_modified_utf7`/`decode_modified_utf7`), and search results are plain `SEARCH` lists. |
| DNS SRV autodiscovery (RFC 6186/8314) and guarded hostname guesses | Deferred | `discovery.rs` tries `autoconfig.<domain>`, `/.well-known/autoconfig/mail/config-v1.1.xml`, and the Mozilla ISP database only; sources 4 and 5 are marked deferred. Manual setup remains a first-class path. |
| Account-wide keyword rename and removal | Not implemented | `provider/keyword_labels.rs` handles per-selection apply/remove only (see [Keyword edits](imap-design.md#keyword-edits)). Full rename/removal needs a resumable scan across every selectable mailbox that can hold the keyword, verifying new membership before removing the original and reporting coverage gaps. |
| Resumable Gmail-to-IMAP conversion preserving drafts, queued/scheduled sends, delivery receipts, pending mutations, and local reader state | Not implemented | Shipped conversion ([Gmail-to-IMAP conversion](imap-design.md#gmail-to-imap-conversion)) rebuilds the local mail cache and clears drafts, Outbox items, and pending writes on that device. Remaining work: freeze mutations/sends during conversion; preserve drafts, queued/scheduled sends, delivery receipts, uncertain sends, pending mutations, and local reader presentation (`readerPresentation.ts`, `readingPositions.ts`, `returnNavigation.ts`, `useReaderState.ts`); add a resumable conversion journal so the old connection stays usable until commit and interruption/revocation never causes data loss or duplicate delivery. |
| Sending identity auto-discovery & Gmail signature import over IMAP | Unbuilt | Manual addresses, default From, Reply-To, and reply-address selection work. Automatic Gmail Send mail as discovery and `gmail_signatures::import_gmail_signature` remain Gmail API only. |

## Priorities

In order:

### 1. Stage 4 scripted-server efficiency workloads & numeric budgets (plus live Dovecot CI) *(top priority)*

- Build repeatable scripted-server workloads recording command counts, fetched
  body bytes, duplicate acquisitions, and foreground progress across large All
  Mail, many overlapping labels, several accounts, cold import, no-change sync,
  bulk flag changes, reconnect, sleep/wake, and mailbox reset.
- Establish numeric budgets and lock in the recent round-trip and lazy-download
  gains against regressions. Verify that no-change sync fetches no bodies,
  each body is fetched once per stable message unless invalidated, and INBOX
  work continues while older mail is acquired in bounded rounds.
- Slice 1 is established: `WireTelemetry` in the fake mailbox
  (`provider/tests/mod.rs`) plus the first four workloads in
  `provider/tests/efficiency_budgets.rs` (no-change steady-state poll,
  overlapping labels + All Mail dedup + lazy attachments, bulk flag changes +
  pure arrivals, UIDVALIDITY reset) assert numeric budgets across Plain,
  CondstoreListStatus, and GmailExt profiles. Slices 2–3 (large All Mail
  backfill / foreground progress; warm-pool reconnect, sleep/wake,
  multi-account) and live Dovecot CI remain open.
- Wire the existing `docker/dovecot-test/` suite (`THREESTRANDS_IMAP_IT=1`) into
  GitHub Actions CI to catch live-server wire regressions automatically.

### 2. Remaining optional extensions & parity backlog

- Live Microsoft Entra public app registration verification against Outlook.com
  and Microsoft 365 accounts once the registration is ready.
- Google IMAP `XOAUTH2` reuse (deferred until CASA verification for
  `https://mail.google.com/` is feasible, per
  [Gmail connection plan](gmail-connection-plan.md)).
- `QRESYNC` / `VANISHED` (RFC 7162) only if Stage 4 measurements justify it on
  supporting servers (Dovecot/Fastmail/Cyrus); keep the no-extension baseline
  correct.
- `OBJECTID` (RFC 8474) live `EMAILID`/`THREADID`, `ESEARCH` (RFC 4731),
  `UTF8=ACCEPT` (RFC 6855), `ID` (RFC 2971), and DNS SRV autodiscovery
  (RFC 6186/8314).
- Account-wide keyword rename/removal with resumable per-mailbox verification.
- Resumable, draft/Outbox/receipt/reader-state-preserving Gmail-to-IMAP
  conversion.
