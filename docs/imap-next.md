# IMAP next: completeness, modernity, and remaining gaps

**Question:** Is ThreeStrands' IMAP support complete, well-rounded, and modern?

**Short answer:** For a local-first, direct-connect IMAP/SMTP client, yes. The
IMAP provider covers the full mail workflow — sync, search, triage, labels,
folders, drafts, sending, snooze, settings transfer, and Gmail-to-IMAP
conversion — and is unusually careful about protocol behavior, security, and
multi-device invariants. It is **not** complete in the "connect to any
mainstream mail provider over IMAP" sense: authentication is password or app
password only (`LOGIN`), with no `XOAUTH2`/`OAUTHBEARER`, so Microsoft 365,
Outlook.com, and Google accounts that disallow app passwords remain
unsupported. A short list of optional IMAP extensions is also still deferred.

This file records the findings behind that answer and the code evidence for
each claim. The strengths are also summarized in
[the IMAP design](imap-design.md#strengths).

## Scope

- Repository state: commit `ac04bb921` on `master`.
- Code read: `src-tauri/crates/core/src/provider/imap/` (23 top-level Rust
  source files plus the `provider/`, `smtp/`, `write/`, and `fixtures/`
  trees; about 52,000 lines including tests), the database layer under
  `src-tauri/crates/core/src/db/imap/`, the frontend setup and settings
  components (`src/ImapAccountSetup.tsx`, `src/ImapServerSettings.tsx`,
  `src/ImapSendingSettings.tsx`, `src/ImapLabelEditorSettings.tsx`,
  `src/SwitchGmailToImap.tsx`), and the Dovecot test harness under
  `docker/dovecot-test/` and `scripts/dovecot-test-server.sh`.
- Documentation read: `docs/imap-design.md`, `docs/imap-parity-plan.md`,
  `docs/imap-gmail-extensions.md`, `docs/gmail-connection-plan.md`,
  `README.md`.

## Strengths

1. **Capability-driven, not hostname-driven.** Every behavior is selected from
   the server's `CAPABILITY` response, `PERMANENTFLAGS`, and `LIST` attributes
   (`session.rs`, `mailboxes.rs`, `write.rs`). Gmail's `X-GM-EXT-1`
   extensions (`X-GM-MSGID`, `X-GM-THRID`, `X-GM-LABELS`, `X-GM-RAW`) are
   used only when advertised; plain IMAP4rev1 keeps working. The lowest
   capability tier (the Proton Mail Bridge profile: no `CONDSTORE`, no
   `QRESYNC`, no `SPECIAL-USE` capability but special-use attributes in plain
   `LIST`, no `\*` permanent keyword) is the most-tested path.
2. **Standard IMAP protocol implementation with modern extensions where they
   exist.** Built on `async-imap` 0.12 (tokio runtime), `imap-proto` 0.17, and
   `mail-send` 0.6.2 (`src-tauri/crates/core/Cargo.toml`). Implemented: `IDLE`
   (RFC 2177), `CONDSTORE` (RFC 7162: `ENABLE CONDSTORE`,
   `HIGHESTMODSEQ` gating, `CHANGEDSINCE` flag fetches; `session.rs`,
   `provider/refresh.rs`, `provider/tests/condstore.rs`), `MOVE` (RFC 6851),
   `UIDPLUS` (RFC 4315), `SPECIAL-USE` (RFC 6154), `TRYCREATE` handling, and
   RFC 5530 response-code error mapping (`error.rs`).
3. **Strict transport security.** Implicit TLS or STARTTLS only, never a
   plaintext fallback; a server configured for STARTTLS that does not offer it
   fails before `LOGIN` (`connection.rs`). rustls with the ring provider and
   hybrid post-quantum `X25519MLKEM768` key exchange (`tls_provider.rs`);
   platform trust store verification, or an explicit SHA-256 leaf-certificate
   pin with change detection that never re-pins silently (`tls.rs`). SMTP uses
   the same TLS configuration and pinning (`smtp.rs`). Passwords are stored as
   `StoredCredential::ImapPassword` in the OS keychain (`credentials.rs`).
4. **Polite, bounded, resumable sync.** At most two connections per account —
   one `IDLE` connection and one warm command connection, with commands
   serialized (`connection.rs::ImapConnectionManager::MAX_CONNECTIONS = 2`).
   `IDLE` is renewed every 25 minutes (`policy.rs::IDLE_RENEW_INTERVAL`), and
   reconnect retries back off from 15 seconds to five minutes (`sync.rs`
   `MIN_POLL_INTERVAL`/`MAX_POLL_INTERVAL`). INBOX is synced first; windows
   are bounded (`MAX_INBOX_SYNC_MESSAGES = 5_000`, `SENT_SYNC_WINDOW = 5_000`,
   `FOLDER_SYNC_WINDOW = 2_000`, `MAX_SYNCED_MAILBOXES = 500`). Each round
   commits atomically with a durable per-mailbox journal. Bodies are fetched
   once per stable message ID with `BODY.PEEK[]` only, capped at 64 MiB
   (`MAX_RAW_MESSAGE_BYTES`), and survive `UIDVALIDITY` resets.
5. **Safe writes and honest delivery.** Reading never sets `\Seen`
   (`fetch.rs`, `BODY.PEEK` only). Writes respect `PERMANENTFLAGS`, verify
   read-back, record a durable copy intent before `COPY`, and never issue a
   destructive `EXPUNGE` without `UIDPLUS`. Sends are classified as `Accepted`,
   `NotDelivered`, or `Unknown`; an uncertain SMTP outcome is never resent
   automatically, and the Sent copy is verified when the server keeps one
   (`provider/mail_send.rs::find_sent_copy`, `write.rs::decide_sent_copy`).
6. **Full workflow parity, not read-only mail.** Archive, trash, spam, read,
   star, move-to-folder; user labels via IMAP keywords, label folders, or
   native Gmail `X-GM-LABELS` (create, apply, remove, rename, delete,
   hierarchies, cross-device editing authority); server drafts; identities with
   default From and Reply-To; snoozes; scheduled send; server search with
   `X-GM-RAW` or standard `SEARCH` and local fallback for terms IMAP cannot
   express; settings export/import and replicated sync; and per-device
   **Switch to Gmail via IMAP…** conversion.
7. **Same trust boundary as Gmail.** IMAP mail goes through the same MIME
   normalization, sanitizer, and remote-image proxy as Gmail mail. Autodiscovery
   is HTTPS-only and SSRF-filtered (`discovery.rs`), and mailbox names, IDs,
   flags, message sizes, MIME depth/part counts, and counts are all bounded
   (`policy.rs`).
8. **Tested at every layer.** About 800 test functions under
   `src-tauri/crates/core/src/provider/imap/`, including a scripted-server
   capability matrix, a capability-masked Dovecot integration harness
   (`docker/dovecot-test/`, gated by `THREESTRANDS_IMAP_IT=1`), security-negative
   tests, and frontend component tests (`src/ImapAccountSetup.test.tsx`,
   `src/ImapServerSettings.test.tsx`, `src/ImapSendingSettings.test.tsx`,
   `src/ImapLabelEditorSettings.test.tsx`, `src/SwitchGmailToImap.test.tsx`).

## Gaps and limits

| Gap | Status | Evidence and impact |
| --- | --- | --- |
| OAuth2 authentication (`XOAUTH2`/`OAUTHBEARER`) | Not implemented | IMAP login is `client.login(username, password)` in `connection.rs`; no `XOAUTH2` or `OAUTHBEARER` string exists under `src-tauri/crates/core/src/provider/imap/`. `docs/imap-design.md` ("Decisions already made") fixes v1 to password/app password. Microsoft 365 and Outlook.com are listed as unsupported in `README.md`; Google accounts without app passwords cannot connect. |
| `QRESYNC` / `VANISHED` (RFC 7162) | Not used | `session.rs::capabilities` treats `QRESYNC` as implying `CONDSTORE` only; deletions are found by searching the newest window by sequence number and checking retained UIDs below it (`provider/refresh.rs`, `provider/mod.rs` module docs). Correct, but more round trips on large mailboxes. |
| `OBJECTID` (RFC 8474) live `EMAILID`/`THREADID` | Namespace reserved; wire acquisition deferred | `identity.rs` reserves the `objectid-emailid` namespace; `fetch.rs` has only the pure parser; `provider/tests/identity_contract.rs` asserts `body.inputs.email_id == None` even when `OBJECTID` is advertised. Ordinary IMAP uses header-derived message IDs and local reference threading. |
| `UTF8=ACCEPT` (RFC 6855), `LIST-STATUS` (RFC 5819), `ESEARCH` (RFC 4731), `ID` (RFC 2971) | Deferred | `docs/imap-design.md` "Server capabilities" table; no implementation under `provider/imap/`. Consequences: mailbox names use modified UTF-7 (`write.rs::encode_modified_utf7`/`decode_modified_utf7`), counters need one `STATUS` per mailbox, and search results are plain `SEARCH` lists. |
| DNS SRV autodiscovery (RFC 6186/8314) and guarded hostname guesses | Deferred | `discovery.rs` tries `autoconfig.<domain>`, `/.well-known/autoconfig/mail/config-v1.1.xml`, and the Mozilla ISP database only; sources 4 and 5 are marked deferred in the module docs. Manual setup remains a first-class path. |
| `BODYSTRUCTURE` / text-first fetch with lazy attachment downloads | Not implemented | `fetch.rs` requests `BODY.PEEK[]` whole (`MAX_RAW_FETCH_BYTES = MAX_RAW_MESSAGE_BYTES + 1`); messages advertised over 64 MiB are rejected rather than partially fetched. `docs/imap-design.md` calls this future read-path work. |
| Account-wide keyword rename and removal | Not implemented | Unchecked item in `docs/imap-parity-plan.md` Stage 2; `provider/keyword_labels.rs` handles per-selection apply/remove only (documented in `docs/imap-gmail-extensions.md#keyword-edits`). |
| Resumable Gmail-to-IMAP conversion preserving drafts, queued/scheduled sends, delivery receipts, pending mutations, and local reader state | Not implemented | Unchecked items in `docs/imap-parity-plan.md` Stage 3; shipped conversion clears drafts, Outbox items, and pending writes on that device. |
| Scale and efficiency budgets | Not established | Unchecked items in `docs/imap-parity-plan.md` Stage 4 ("Establish numeric budgets before optimizing; do not claim API parity without measurements"). No recorded command counts, fetched bytes, or duplicate-acquisition metrics. |
| Gmail signature import over IMAP | Unbuilt | `docs/imap-parity-plan.md` "Remaining gaps to retain": implemented for Gmail API connections only. |
| Live Dovecot integration tests in CI | Not in GitHub Actions | `docs/imap-design.md` "Testing" says the `THREESTRANDS_IMAP_IT=1` tests run manually/locally, not in CI. Unit/scripted-server tests cover the same protocol paths, but live-server coverage depends on a local run. |

## Documentation updated

- `docs/imap-design.md`: status line now lists `CONDSTORE` as implemented and
  names the remaining deferred extensions; added the **Strengths** section; split
  the `ENABLE` row (used for `ENABLE CONDSTORE`) from the deferred
  `UTF8=ACCEPT`/`ID` row; updated the Message-ID domain paragraph to describe the
  implemented sender-domain rule; corrected code paths from
  `src-tauri/src/...` to `src-tauri/crates/core/src/...`.
- `docs/imap-parity-plan.md`: status now records `CONDSTORE` incremental sync as
  landed; Stage 4's combined `CONDSTORE`/`QRESYNC` item is split into a checked
  `CONDSTORE` item and an unchecked `QRESYNC`/`VANISHED` item; added an optional
  extensions row to "Remaining gaps to retain"; linked to this file.
- `docs/gmail-connection-plan.md`: remaining Phase 1 line no longer lists
  `CONDSTORE` as remaining (it is implemented); it now lists `QRESYNC` deletion
  hints and account-wide keyword rename/removal.
- `docs/imap-gmail-extensions.md`: corrected code paths from `src-tauri/src/...`
  to `src-tauri/crates/core/src/...`.

## Bottom line and priorities

**Bottom line:** ThreeStrands' IMAP/SMTP support is already modern and
well-rounded as an IMAP/SMTP client: capability-driven behavior, strict TLS
with certificate pinning and post-quantum key exchange, bounded and resumable
sync, safe writes and honest delivery classification, full workflow parity
(including Gmail extensions), and extensive tests.

Priorities for the next IMAP work, in order:

1. **Lazy downloads** — `BODYSTRUCTURE`/text-first fetching with on-demand
   attachment downloads.
2. **Large mailbox efficiency** — `QRESYNC`/`VANISHED` deletion hints,
   round-trip reductions, and measured scale budgets.
3. **OAuth / Microsoft 365 support** — `XOAUTH2`/`OAUTHBEARER` authentication.

Each is described below with what exists today, what is missing, and where the
work lands.

### 1. Lazy downloads

- **Today:** every body fetch is a whole-message `BODY.PEEK[]` request,
  `(UID BODY.PEEK[]<0.67108865>)` (`fetch.rs::BODY_ITEMS`,
  `MAX_RAW_FETCH_BYTES = MAX_RAW_MESSAGE_BYTES + 1 =
  64 * 1024 * 1024 + 1`). An advertised `RFC822.SIZE` above 64 MiB is rejected
  before the body is requested, and an understated or missing size is caught by
  the bounded partial request; oversize responses are rejected whole, never
  cached truncated. Fetched bodies are cached once per stable message ID and
  survive `UIDVALIDITY` resets. The parser already enforces `MAX_MIME_DEPTH =
  32` and `MAX_MIME_PART_COUNT = 4096` (`policy.rs`).
- **Missing:** `BODYSTRUCTURE` parsing, per-part fetches, and a partial-body
  cache state. `docs/imap-design.md` ("Bodies") calls this the planned
  read-path optimization: fetch `BODYSTRUCTURE` and text parts first above a
  size threshold, with lazy attachment fetches. It is not implemented.
- **Next:** request `BODYSTRUCTURE` for messages above a size threshold, choose
  the displayable text parts, fetch only those with `BODY.PEEK[<part>]`, record
  which parts are cached, and fetch attachments on demand when opened. Keep the
  whole-message `BODY.PEEK[]` path as the fallback for servers without usable
  `BODYSTRUCTURE` and for small messages. Every part must still pass through
  the same `crates/mail-mime` normalization, sanitizer, and remote-image proxy.

### 2. Large mailbox efficiency

- **Today:** `CONDSTORE` incremental flag sync is implemented (`ENABLE
  CONDSTORE`, `HIGHESTMODSEQ` gating, `CHANGEDSINCE` flag fetches,
  `provider/refresh.rs::decide_mailbox_sweep`, `provider/tests/condstore.rs`),
  along with `IDLE` with 25-minute renewal, the two-connection cap and warm
  command session (`connection.rs`), bounded sync windows (INBOX 5,000, Sent
  5,000, other folders 2,000, `MAX_SYNCED_MAILBOXES = 500`), batched UID/body
  fetches (`UID_BATCH_SIZE = 500`, `BODY_BATCH_MAX_BYTES = 4 MiB`,
  `BODY_BATCH_MAX_MESSAGES = 25`), atomic journaled rounds, and bounded server
  search (`MAX_SEARCH_TARGET_MAILBOXES = 12`, `MAX_SEARCH_ACQUIRE = 50`,
  `SEARCH_DEADLINE = 20s`, `MAX_SEARCH_PINS = 2_000`).
- **Missing:** `QRESYNC`/`VANISHED` deletion hints (the design notes that
  `async-imap` does not wrap `VANISHED` and that enabling `QRESYNC` changes
  `EXPUNGE` responses, so this needs the raw-command route or a different
  approach); live `OBJECTID` `EMAILID`/`THREADID`; `LIST-STATUS` (one round
  trip for all mailbox counters); `ESEARCH` (compact search results); and the
  Stage 4 measurements: repeatable scripted-server workloads recording command
  counts, fetched body bytes, duplicate acquisitions, and foreground progress,
  with numeric budgets, covering large All Mail, many overlapping labels,
  several accounts, cold import, no-change sync, bulk flag changes, reconnect,
  sleep/wake, and mailbox reset.
- **Next:** build the Stage 4 scripted-server workloads and record baseline
  numbers first. Then implement `QRESYNC`/`VANISHED` (and, if measurements
  justify them, `LIST-STATUS`/`ESEARCH`) while keeping the no-extension baseline
  correct. Verify that no-change sync fetches no bodies and that INBOX work
  continues while older mail is acquired in bounded rounds.

### 3. OAuth / Microsoft 365 support

- **Today:** IMAP authenticates only with `LOGIN` (`connection.rs::connect`
  calls `client.login(username, password)`), and SMTP uses the same password
  (`send.rs::smtp_credentials`, `mail_send::Credentials::new`). Passwords are
  stored as `StoredCredential::ImapPassword` in the OS keychain
  (`credentials.rs`) and represented in auth as `AccountAuth::Imap(ImapCredential)`
  (`auth.rs`). No `XOAUTH2` or `OAUTHBEARER` implementation exists under
  `provider/imap/`. `docs/imap-design.md` fixes v1 to password/app password and
  says OAuth2 can be added later inside the same credential envelope.
  `README.md` lists Outlook.com / Microsoft 365 / Exchange as not yet supported
  because Microsoft blocks basic password IMAP/SMTP sign-in, and
  `docs/imap-parity-plan.md` notes Microsoft 365 needs an Entra app registration
  while Google IMAP OAuth needs the `https://mail.google.com/` scope and
  verification (`docs/gmail-connection-plan.md`).
- **Missing:** SASL `AUTHENTICATE XOAUTH2` (Gmail, Outlook.com/Microsoft 365)
  and `OAUTHBEARER` (Outlook.com/Microsoft 365) in the IMAP session; OAuth
  credential variants/token storage and refresh in the keychain envelope; SMTP
  `AUTH XOAUTH2`/`OAUTHBEARER` (the pinned `mail-send` 0.6.2 already exposes
  `Credentials::XOauth2` and `Credentials::OAuthBearer`, and `async-imap` 0.12
  exposes `Client::authenticate`); reauthentication handling; and a setup/UI
  flow for OAuth-based IMAP accounts. Microsoft 365 also requires an Entra app
  registration.
- **Next:** add an OAuth credential variant alongside `ImapPassword` (keeping
  existing accounts and settings transfer compatible), implement the SASL
  exchange in `ImapSession` and SMTP, add token refresh and reauth errors, and
  add the setup flow. Google's app-password route should stay unchanged.
