# IMAP next: status, gaps, and roadmap

**Question:** Is ThreeStrands' IMAP support complete, well-rounded, and modern?

**Short answer:** For a local-first, direct-connect IMAP/SMTP client, yes. The
IMAP provider covers the full mail workflow — sync, search, triage, labels,
folders, drafts, sending, snooze, settings transfer, and Gmail-to-IMAP
conversion — and is unusually careful about protocol behavior, security, and
multi-device invariants. It is **not** complete in the "connect to any
mainstream mail provider over IMAP" sense: authentication is password or app
password only (`LOGIN`), with no `XOAUTH2`/`OAUTHBEARER`, so Microsoft 365,
Outlook.com, and Google accounts that disallow app passwords remain
unsupported.

Architecture, protocol invariants, and strengths live in
[the IMAP design](imap-design.md) ([Strengths](imap-design.md#strengths)). This
file tracks only what is currently incomplete, deferred, or queued next.

## Scope and recent baseline

- Repository state: commit `1c317be73` on `master`.
- Code footprint: `src-tauri/crates/core/src/provider/imap/` (24 top-level Rust
  source files plus `provider/`, `smtp/`, `write/`, and `fixtures/`; about
  58,000 lines and ~850 test functions), database layer at
  `src-tauri/crates/core/src/db/imap.rs`,
  `src-tauri/crates/core/src/db/imap_bodies.rs`, and
  `src-tauri/crates/core/src/db/imap/`, 6 frontend setup/settings components
  (`src/ImapAccountSetup.tsx`, `src/ImapServerSettings.tsx`,
  `src/ImapAttachmentSettings.tsx`, `src/ImapSendingSettings.tsx`,
  `src/ImapLabelEditorSettings.tsx`, `src/SwitchGmailToImap.tsx`), and the
  Dovecot test harness under `docker/dovecot-test/` and
  `scripts/dovecot-test-server.sh`.
- Recently completed (Dec 31, 2026 – Jan 1, 2027):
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
| OAuth2 authentication (`XOAUTH2` / `OAUTHBEARER`) | Not implemented | IMAP login is `client.login(username, password)` in `connection.rs`; no `XOAUTH2` or `OAUTHBEARER` exists under `src-tauri/crates/core/src/provider/imap/`. Microsoft 365 and Outlook.com are listed as unsupported in `README.md`; Google accounts without app passwords cannot connect. |
| Scale and efficiency budgets (Stage 4 scripted-server workloads) | Not established | Core round-trip wins have landed, but repeatable scripted-server workloads recording command counts, fetched body bytes, duplicate acquisitions, and foreground progress — with numeric budgets — are not yet built. |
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

### 1. OAuth2 (`XOAUTH2` / `OAUTHBEARER`) for Outlook.com / Microsoft 365 *(top product priority)*

- **Scope:** strictly Microsoft for this milestone — SASL `AUTHENTICATE XOAUTH2`
  and `OAUTHBEARER` in `ImapSession` (`async-imap` 0.12 already exposes
  `Client::authenticate`), SMTP `AUTH XOAUTH2`/`OAUTHBEARER` (`mail-send` 0.6.2
  already exposes `Credentials::XOauth2` and `Credentials::OAuthBearer`),
  Microsoft Entra PKCE loopback flow, OS keychain token storage/refresh and
  reauthentication errors alongside `StoredCredential::ImapPassword`, and the
  setup/UI flow. Leave Google IMAP `XOAUTH2` reuse as a later follow-up
  (public Google IMAP OAuth still requires CASA verification for
  `https://mail.google.com/`, per [Gmail connection plan](gmail-connection-plan.md)).
- **Client model:** built-in default public Entra client (PKCE, no secret) plus
  optional org-supplied Entra client configuration (client ID / tenant),
  mirroring Gmail Phase 2 so locked-down Microsoft 365 tenants can supply their
  own registration. Existing password/app-password accounts and settings
  transfer stay unchanged.
- **Sequencing:** because no public Entra app registration is ready yet, build
  and test the full flow end-to-end against a local stub OAuth server and
  scripted IMAP/SMTP servers first, then plug in the registered Entra client ID
  for live verification.

### 2. Stage 4 scripted-server efficiency workloads & numeric budgets (plus live Dovecot CI)

- Build repeatable scripted-server workloads recording command counts, fetched
  body bytes, duplicate acquisitions, and foreground progress across large All
  Mail, many overlapping labels, several accounts, cold import, no-change sync,
  bulk flag changes, reconnect, sleep/wake, and mailbox reset.
- Establish numeric budgets and lock in the recent round-trip and lazy-download
  gains against regressions. Verify that no-change sync fetches no bodies,
  each body is fetched once per stable message unless invalidated, and INBOX
  work continues while older mail is acquired in bounded rounds.
- Wire the existing `docker/dovecot-test/` suite (`THREESTRANDS_IMAP_IT=1`) into
  GitHub Actions CI to catch live-server wire regressions automatically.

### 3. Remaining optional extensions & parity backlog

- `QRESYNC` / `VANISHED` (RFC 7162) only if Stage 4 measurements justify it on
  supporting servers (Dovecot/Fastmail/Cyrus); keep the no-extension baseline
  correct.
- `OBJECTID` (RFC 8474) live `EMAILID`/`THREADID`, `ESEARCH` (RFC 4731),
  `UTF8=ACCEPT` (RFC 6855), `ID` (RFC 2971), and DNS SRV autodiscovery
  (RFC 6186/8314).
- Account-wide keyword rename/removal with resumable per-mailbox verification.
- Resumable, draft/Outbox/receipt/reader-state-preserving Gmail-to-IMAP
  conversion.
