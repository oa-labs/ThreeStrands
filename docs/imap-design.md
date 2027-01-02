# IMAP/SMTP provider design

This is the living architecture and protocol reference for ThreeStrands'
IMAP/SMTP provider, including Gmail's advertised `X-GM-EXT-1` extensions, All
Mail acquisition, native labels, and per-device Gmail-to-IMAP conversion. For
current completeness, remaining gaps, and prioritized next steps, see
[IMAP next](imap-next.md). For Gmail API / organization-supplied OAuth client
sequencing and Calendar split decisions, see
[Gmail connection implementation plan](gmail-connection-plan.md).

Status: core IMAP/SMTP sync, sending, search, labels/folders, server drafts,
`IDLE`, connection limits, `CONDSTORE` incremental flag sync, `LIST-STATUS`
single-RTT discovery and multi-folder poll gating, `BODYSTRUCTURE` lazy
attachment downloads (with batched initial ingestion), large-mailbox round-trip
optimizations, Microsoft OAuth2 (`XOAUTH2` / `OAUTHBEARER`) for Outlook.com and
Microsoft 365, Gmail `X-GM-EXT-1` extensions, All Mail, label/folder hierarchy
editing, Sent-copy delivery verification, and per-device Gmail-to-IMAP
conversion are implemented. Remaining gaps (Google IMAP `XOAUTH2` deferred
behind CASA, Stage 4 efficiency budgets, live Dovecot CI, and deferred
extensions `QRESYNC`/`VANISHED`, live `OBJECTID` `EMAILID`/`THREADID`,
`UTF8=ACCEPT`, `ESEARCH`, `ID`) are tracked in [IMAP next](imap-next.md).

## Strengths

An IMAP/SMTP account in ThreeStrands gets the same local-first workflow as a
Gmail account, directly from the user's own mail server: no project-operated
backend, no OAuth requirement, and no plaintext fallback.
[IMAP next](imap-next.md) records the code-level gap assessment and roadmap.

- **Standards-driven, not brand-driven.** Every behavior comes from the server's
  advertised `CAPABILITY` list, `PERMANENTFLAGS`, and `LIST` attributes
  (`session.rs`, `mailboxes.rs`, `write.rs`). A plain IMAP4rev1 server works
  end to end, optional extensions are used when offered, and Gmail's
  `X-GM-EXT-1` extensions (`X-GM-MSGID`, `X-GM-THRID`, `X-GM-LABELS`,
  `X-GM-RAW`) are negotiated only when advertised.
- **Strict, modern transport security.** Implicit TLS or STARTTLS only, with
  no plaintext fallback (a missing STARTTLS is a hard error before `LOGIN`).
  TLS uses rustls with the ring provider and hybrid post-quantum
  `X25519MLKEM768` key exchange (`tls_provider.rs`), verifies against the
  platform trust store, or pins the exact SHA-256 leaf certificate the user
  reviewed, and warns on certificate change instead of re-pinning silently
  (`tls.rs`, `connection.rs`). SMTP shares the same TLS configuration and
  pinning (`smtp.rs`). Passwords and Microsoft OAuth2 tokens live in the OS
  keychain (`credentials.rs`).
- **Polite, bounded, resumable sync.** At most two connections per account
  (one `IDLE`, one command), `IDLE` renewed every 25 minutes with exponential
  reconnect backoff from 15 seconds to five minutes, INBOX-first scheduling,
  bounded windows (INBOX up to 5,000 messages, Sent 5,000, other folders
  2,000, `MAX_SYNCED_MAILBOXES = 500`), `CONDSTORE` incremental flag sync
  (`ENABLE CONDSTORE`, `HIGHESTMODSEQ` gating, `CHANGEDSINCE`) with a periodic
  full sweep, `LIST-STATUS` single-RTT discovery and multi-folder poll gating
  (batching unchanged skips in one `db/imap.rs::record_skipped_mailboxes`
  transaction with sticky refusal fallback), pure-arrival `UID <stored_uidnext>:*`
  fast path (`provider/refresh.rs::pure_arrival_eligible`), `BackfillUidCache`
  across chunked Sent/All Mail backfill rounds (`connection.rs`), single-RTT
  Gmail identity/thread fetches (`session.rs::uid_fetch_identity_index`),
  compact UID ranges (`policy.rs::uid_ranges`), and single-`EXAMINE`
  acquisition for search and snooze recovery (`acquire_examined_uids`). Each
  sync round commits atomically through a durable per-mailbox journal. Bodies
  are fetched once per stable message ID using `BODY.PEEK[]` (capped at 64 MiB)
  or batched `BODYSTRUCTURE` + header + eager-part text-first fetches
  (`fetch.rs::fetch_partial_batch_or_fallback`) with on-demand attachment
  downloads (`AttachmentDownloadMode`), and survive `UIDVALIDITY` resets.
- **Safe writes and honest delivery.** Reading never sets `\Seen`. Writes check
  `PERMANENTFLAGS` and verify the result; `MOVE` and `UIDPLUS` (`COPYUID`,
  `APPENDUID`, targeted `UID EXPUNGE`) are used when advertised, and the
  fallback never issues a destructive `EXPUNGE`. `COPY` is preceded by a
  durable copy intent; sends are classified as `Accepted`, `NotDelivered`, or
  `Unknown`, an uncertain SMTP outcome is never resent automatically, and the
  Sent copy is verified when the server keeps one.
- **A complete mail workflow, not just reading.** Archive, trash, spam, read,
  star, and move; user labels as IMAP keywords, label folders, or native Gmail
  labels (including creation, hierarchy edits, and cross-device editing
  authority); server drafts; identities, default From and Reply-To; snoozes;
  scheduled send; server search with `X-GM-RAW` or standard `SEARCH` and local
  fallback for unsupported terms; settings transfer and replicated sync; and
  per-device **Switch to Gmail via IMAP…** conversion.
- **The same trust boundary as Gmail.** IMAP mail passes through the same MIME
  normalization, sanitizer, and remote-image proxy as Gmail mail.
  Autodiscovery is HTTPS-only and SSRF-filtered, and mailbox names, IDs,
  flags, message sizes, MIME depth/part counts, and counts are all bounded
  (`policy.rs`).
- **Tested at every layer.** About 850 test functions under
  `src-tauri/crates/core/src/provider/imap/`, including a scripted-server
  capability matrix (plain IMAP4rev1, plus `CONDSTORE`, plus `QRESYNC`, plus
  `MOVE`/`UIDPLUS`, no special-use attributes, no custom keywords), a
  capability-masked Dovecot integration harness (`docker/dovecot-test/`,
  `scripts/dovecot-test-server.sh`), security-negative tests for TLS,
  certificate pinning, password leakage, and autodiscovery, and frontend
  component tests (`src/ImapAccountSetup.test.tsx`,
  `src/MicrosoftImapSetup.test.tsx`, `src/ImapServerSettings.test.tsx`,
  `src/ImapAttachmentSettings.test.tsx`, `src/ImapSendingSettings.test.tsx`,
  `src/ImapLabelEditorSettings.test.tsx`, `src/SwitchGmailToImap.test.tsx`).

## Decisions already made

| Question | Decision |
| --- | --- |
| Which servers | Any standards-compliant IMAP server, whose extension support isn't known in advance. That includes ISP and hosting servers and local bridges such as Proton Mail Bridge, which the primary user runs. The design works on a plain IMAP4rev1 server and uses newer extensions when a server advertises them. IMAP capabilities drive sync. Outgoing S/MIME signing has a separate SMTP compatibility check (see [Sending](#sending)). |
| Authentication | Password/app password (`LOGIN`) or Microsoft OAuth2 (`OAUTHBEARER` / `XOAUTH2`) for Outlook.com and Microsoft 365, stored in the OS keychain inside the same credential envelope, TLS required. Google IMAP `XOAUTH2` remains deferred behind CASA verification for `https://mail.google.com/` (see [IMAP next](imap-next.md)). |
| Labels | System states use folders (or native Gmail labels when `X-GM-EXT-1` is advertised). Archive, Trash, Spam, and Sent map to special-use folders. The user's existing folders appear as locations and have their own management controls. ThreeStrands user labels are stored as IMAP keywords when `PERMANENTFLAGS` includes `\*`, as **label folders** (copies in children of a container mailbox the user picks at setup), or as native Gmail labels. The primary account uses label folders (decided 2026-10-08). See [User labels](#user-labels). |
| Calendar and contacts | Mail first. IMAP v1 covers mail and server search. CalDAV/CardDAV is a later step that needs a calendar provider interface. A Google Calendar connection still works alongside an IMAP mail account. |

## Guiding rules

1. **Act on capabilities, never on hostnames.** Behaviour is chosen from the
   server's `CAPABILITY` response, `PERMANENTFLAGS`, and `LIST` attributes, never
   from the server's hostname or brand. This is the same rule as the
   email-rendering policy in `AGENTS.md`. Matching mailbox names such as
   "Sent Items" is allowed only as a fallback when `LIST` returns no
   special-use attributes, and the user can always override the result.
2. **The sync engine and UI stay provider-neutral.** The IMAP provider
   implements the existing `MailSync`/`MailFetch`/`MailMutate`/`MailSend`
   traits. It produces `RawMessage` envelopes with the same system label names
   the rest of the app already understands (`INBOX`, `UNREAD`, `STARRED`,
   `SENT`, `SPAM`, `TRASH`). Database, triage, and rendering code do not branch
   on the provider.
3. **Never cause side effects by reading.** Every body fetch uses
   `BODY.PEEK[...]`, so opening or syncing a message never sets `\Seen` on the
   server.
4. **When unsure, do nothing destructive.** No `EXPUNGE` without `UIDPLUS`.
   No automatic resend after an uncertain SMTP result. Threads are never merged
   on subject alone.
5. **Same trust boundary.** IMAP mail goes through `crates/mail-mime/src/mime.rs`
   normalization, the sanitizer, and the remote-image proxy exactly like Gmail
   mail. No IMAP content takes any other path to the renderer.

## Recommended stack

| Concern | Choice | Why |
| --- | --- | --- |
| IMAP client | [`async-imap`](https://crates.io/crates/async-imap) 0.12 with `default-features = false, features = ["runtime-tokio"]`, behind an internal `ImapSession` trait | Actively maintained and widely used (Delta Chat runs it against every kind of server). Covers `idle()`, `uid_mv`, `uid_expunge`, `append`, `id()`, and `select_condstore`. Wraps any `AsyncRead + AsyncWrite` stream, so STARTTLS and certificate pinning stay in our own rustls code. Its default runtime is async-std, so the feature flags matter. |
| IMAP fallback | [`imap-codec`](https://crates.io/crates/imap-codec) 1.0 / [`imap-next`](https://crates.io/crates/imap-next) | The most complete typed model of the protocol, including `CONDSTORE`/`QRESYNC`/`VANISHED`. `imap-next` is low-level, so we would write the command flow ourselves. It remains the replacement if `async-imap` stops fitting; the `ImapSession` trait keeps that swap local. |
| SMTP | [`mail-send`](https://crates.io/crates/mail-send) 0.6.2 (Stalwart Labs; pinned `=0.6.2`, `default-features = false`) | Exposes its `tls_connector` field publicly, so we inject the SAME ring-backed rustls `ClientConfig` + `PinnedCertVerifier` the IMAP side uses, for both implicit TLS and STARTTLS, and a wrong pin fails in the handshake before any AUTH. Pulls no second rustls, no aws-lc, and no second mail-builder. We drive the submission phases with its low-level API (`mail_from`/`rcpt_to`/`cmd`/`read`) rather than its one-shot `send()`, which merges the body write and the final reply and so cannot distinguish definite non-delivery from an unknown result — see [Sending](#sending). We validate envelope addresses and frame the body ourselves (mail-send does neither safely). |
| MIME | `mail-parser` / `mail-builder` (already dependencies) | Reuse. Raw `BODY.PEEK[]` bytes (and partial `BODYSTRUCTURE` assemblies) are parsed into `RawMessage`. |
| TLS | rustls 0.23 with the `ring` provider (already a dependency), with certificates always verified | The same stack `reqwest` already uses. A certificate that doesn't chain to a trusted root is accepted only if it matches the certificate the user pinned at setup (see [Account setup](#account-setup)). On IMAP AND SMTP alike it's the custom `PinnedCertVerifier` comparing the SHA-256 fingerprint, injected into mail-send's `tls_connector`. Verification is never switched off. |
| DNS SRV *(deferred)* | `hickory-resolver` | Only needed if RFC 6186 SRV autodiscovery is added (not in `Cargo.toml`). |

The blocking [`imap`](https://crates.io/crates/imap) crate and
[`imap-client`](https://crates.io/crates/imap-client) were rejected (stale
alpha / discards `COPYUID` and owns its TLS connection).

**Known `async-imap` gaps and how we handle them:**
- `uid_mv` and `append` return `()`, discarding `COPYUID`/`APPENDUID`. We send
  those commands through `run_command` and read the tagged response code, which
  `imap-proto` parses as `CopyUid`/`AppendUid`, falling back to finding the
  message by Message-ID on the next sync when a server omits `UIDPLUS`.
- `QRESYNC` and `VANISHED` aren't wrapped. Enabling `QRESYNC` turns every later
  `EXPUNGE` response on that connection into `VANISHED`, which `async-imap`
  doesn't parse for its expunge calls. Sync finds deletions with a
  window-bounded `UID SEARCH` (and skips it via the pure-arrival fast path when
  counters prove no expunges occurred) — see [Incremental sync for one mailbox](#incremental-sync-for-one-mailbox).
- `EMAILID`/`THREADID` (RFC 8474 `OBJECTID`) aren't exposed by `async-imap`'s
  typed fetch response yet, so live wire acquisition remains deferred.

## Server capabilities

Every extension below is optional. Extensions marked *(deferred)* are not yet
wired in `src-tauri/crates/core/src/provider/imap/` and currently always use the
fallback column. Each row says what the provider does when supported and what
it falls back to when absent.

| Extension | When present | When absent |
| --- | --- | --- |
| `IDLE` (RFC 2177) | One connection idles on INBOX. `IDLE` is re-issued every 25 minutes. | Poll INBOX on the existing schedule. |
| `CONDSTORE` (RFC 7162) | `ENABLE CONDSTORE`, then skip a mailbox whose `UIDVALIDITY`, `EXISTS`, `UIDNEXT`, and `HIGHESTMODSEQ` are unchanged, and fetch only `CHANGEDSINCE` flags otherwise. A full flag sweep still runs every 15 minutes. | Re-fetch `FLAGS` over the sync window: INBOX every poll, a label view such as All Mail every 5 minutes, other folders when their counters move or every 15 minutes. |
| `LIST-STATUS` (RFC 5819) | Single-RTT `LIST "" "*" RETURN (STATUS (MESSAGES UIDNEXT UIDVALIDITY [HIGHESTMODSEQ]))` for mailbox discovery and multi-folder poll gating (`session.rs::list_mailboxes_with_status`, `mailboxes.rs`, `provider/refresh.rs::refresh_folders_with`). Unchanged folders batch their skips in one `db/imap.rs::record_skipped_mailboxes` transaction without bumping generation; a refusal sticks for the session and falls back to plain `LIST` (preserving auth-refusal propagation). | Plain `LIST` for discovery and per-mailbox `EXAMINE` on the existing folder-poll schedule. |
| `QRESYNC` (RFC 7162) *(not used)* | Treated as `CONDSTORE`. | Find deletions by searching the newest window by sequence number and checking retained UIDs below it (skipped on pure arrivals). |
| `MOVE` (RFC 6851) | Moves are atomic. | `COPY` + `\Deleted` + `UID EXPUNGE`, which needs `UIDPLUS`. |
| `UIDPLUS` (RFC 4315) | New UIDs come back from `COPYUID`/`APPENDUID`. Targeted `UID EXPUNGE`. | No expunge. The source copy is only marked `\Deleted`, because a plain `EXPUNGE` would also remove other clients' deleted mail. The new location is found on the next sync. |
| `SPECIAL-USE` (RFC 6154) | `\Sent`, `\Archive`, `\Junk`, `\Trash`, `\Drafts`, `\All`, `\Flagged` come from `LIST`. | Special-use attributes are still read from a plain `LIST` when present; some servers return them without advertising the extension. Only when none come back are common mailbox names matched, and the user confirms the result at account setup. |
| `ENABLE` (RFC 5161) | Sends `ENABLE CONDSTORE` once, before the first `EXAMINE`, when `CONDSTORE` is advertised, so servers that only report `HIGHESTMODSEQ` to CONDSTORE-aware clients do so. A refusal only costs the fast path. | Mailboxes are examined without `ENABLE`; `CONDSTORE` gating falls back to a reported `HIGHESTMODSEQ` if the server supplies one. |
| `OBJECTID` (RFC 8474) *(deferred on live wire)* | Resolver reserves the `objectid-emailid` namespace; live `EMAILID`/`THREADID` wire acquisition is deferred. | IDs are derived locally (or via `X-GM-MSGID`/`X-GM-THRID` when `X-GM-EXT-1` is advertised). |
| `ESEARCH` (RFC 4731) *(deferred)* | Planned (if Stage 4 measurements justify it): compact search result sets. | Plain `SEARCH` results. |
| `UTF8=ACCEPT` (RFC 6855), `ID` (RFC 2971) *(deferred)* | Planned: turn on when offered / send `ID`. | Mailbox names are decoded from modified UTF-7. |

The **minimum requirement** is IMAP4rev1 over implicit TLS (usually port 993)
or STARTTLS (usually port 143, but any port the user configures, such as
Bridge's 1143). If a server set up for STARTTLS doesn't offer it, connecting
fails. There is no plaintext fallback, which closes off attacks that strip
STARTTLS.

## The primary account

The primary user's server, captured 2026-10-08 (Proton Mail Bridge, IMAP on
`127.0.0.1:1143` over STARTTLS):

```text
before login: AUTH=PLAIN ID IDLE IMAP4rev1 STARTTLS
after login:  AUTH=PLAIN ID IDLE IMAP4rev1 MOVE STARTTLS UIDPLUS UNSELECT
certificate:  self-signed, CN=127.0.0.1, O=Proton AG
```

`LIST "" "*"` (no folders or labels created yet):

```text
* LIST (\Marked \Noinferiors \Trash) "/" "Trash"
* LIST (\Noinferiors \Sent \Unmarked) "/" "Sent"
* LIST (\Drafts \Noinferiors \Unmarked) "/" "Drafts"
* LIST (\All \Marked \Noinferiors) "/" "All Mail"
* LIST (\Noselect \Unmarked) "/" "Folders"
* LIST (\Noselect \Unmarked) "/" "Labels"
* LIST (\Marked \Noinferiors) "/" "INBOX"
* LIST (\Flagged \Noinferiors \Unmarked) "/" "Starred"
* LIST (\Archive \Marked \Noinferiors) "/" "Archive"
* LIST (\Junk \Marked \Noinferiors) "/" "Spam"
```

`SELECT INBOX`:

```text
* FLAGS ($Forwarded Forwarded \Deleted \Flagged \Seen)
* OK [PERMANENTFLAGS ($Forwarded Forwarded \Deleted \Flagged \Seen)] Flags permitted
* OK [UIDNEXT 979] Predicted next UID
* OK [UIDVALIDITY 95479608] UIDs valid
a3 OK [READ-WRITE] SELECT
```

Everything below follows from capabilities and `LIST` attributes, so none of it
needs code that checks for Bridge:

| Observation | Consequence |
| --- | --- |
| No `CONDSTORE` or `QRESYNC` | Every poll uses the "neither" sync path: re-fetch `FLAGS` over the sync window and compare the window's UIDs with local UIDs to find deletions (pure arrivals skip the window/retained-UID searches). This is the daily path, not a fallback, so the lowest capability tier gets the most test coverage. |
| `IDLE` | New INBOX mail arrives without polling. |
| `MOVE` + `UIDPLUS` | Moves are atomic and return new UIDs through `COPYUID`. Archive, trash, and spam don't wait for the next sync to learn where messages went. |
| `SPECIAL-USE` not advertised, but plain `LIST` returns `\Sent`, `\Drafts`, `\Trash`, `\Junk`, `\Archive`, `\All`, and `\Flagged` | Always send a plain `LIST` (`RETURN (SPECIAL-USE)` needs `LIST-EXTENDED`, which isn't advertised) and trust the attributes it returns. Every system mailbox is mapped from attributes, so no name matching is needed and setup has nothing to confirm. An Archive mailbox already exists, so creating one isn't needed here. |
| `\Noselect` containers (`Folders`, `Labels`) | Mailboxes with `\Noselect` aren't locations and never become `folder:` labels. Only their selectable children do. |
| `\All` (`All Mail`) and `\Flagged` (`Starred`) | `\Flagged` is skipped as an aggregate view; `\All` is synced in bounded rounds when present without generating a `folder:` label (see [All Mail, archive, and search completeness](#all-mail-archive-and-search-completeness)). |
| No `LIST-STATUS` | Folder checks fall back to per-mailbox `EXAMINE` on the existing schedule. |
| No `OBJECTID` | Message and thread IDs are derived locally (below). |
| No `ENABLE` / `UTF8=ACCEPT` | Mailbox names are decoded from modified UTF-7. |
| Self-signed certificate for `127.0.0.1` | Strict verification fails. Setup needs the fingerprint-pinning path (see [Account setup](#account-setup)). |
| `PERMANENTFLAGS` has no `\*` | Custom keywords can't be stored, so ThreeStrands user labels can't be keywords on this account. The account uses label folders instead (see [User labels](#user-labels)). |
| `PERMANENTFLAGS` has no `\Answered`, `\Draft`, `$Junk`, or `$NotJunk` | Only flags listed in `PERMANENTFLAGS` (or any keyword when `\*` is present) are ever stored. The spam action skips the `$Junk`/`$NotJunk` hint here, and moving to `\Junk` is enough. Replies don't set `\Answered`. |
| `$Forwarded` is permanent | Forwarding can set `$Forwarded`. It's a standard keyword and needs no custom-keyword support. |
| A local server on a non-standard port | Autodiscovery from the email domain finds Proton's public hosts, not the local server. Manual setup is a first-class path. |

User folders and labels appear as children of the `Folders` and `Labels`
containers. Proton labels are many-to-many, so a labelled message shows up both
in its folder and under `Labels/…`. Because of the multi-location model, that
needs no special case. ThreeStrands writes its own labels the same way, with
`Labels` as the account's label container (see [User labels](#user-labels)).

## Data model

### Message identity

See [Message and thread identity mappings](#message-and-thread-identity-mappings)
for external identity mappings (`imap_message_identities`, `X-GM-MSGID`, and
converted-account rules).

IMAP UIDs are only unique within one mailbox while its `UIDVALIDITY` stays the
same, and they change whenever a message moves. ThreeStrands needs a message ID
that stays stable across moves. It must also be unique across accounts, because
`messages.id` is a primary key over all accounts.

- **Message ID:** `imap:<account>:<hash>`, where the hash covers the normalized
  `Message-ID` header (or `Date`, `From`, `Subject`, and `RFC822.SIZE` when
  absent), unless resolved via `X-GM-MSGID` / `imap_message_identities` (or
  future `OBJECTID`).
- **One message, several places:** if the same Message-ID appears in two
  mailboxes (for example a Bcc to yourself arrives in INBOX and is also stored
  in Sent), it is **one message with two locations**. This matches the "one
  message, several labels" model the app already uses.
- **Location table** (provider-internal state):

```sql
CREATE TABLE imap_mailboxes (
    account_id TEXT NOT NULL,
    name TEXT NOT NULL,              -- LIST wire name; delimiter kept separately
    delimiter TEXT,
    special_use TEXT,                -- \Sent, \Archive, … or NULL
    uidvalidity INTEGER NOT NULL,
    uidnext INTEGER NOT NULL,
    highestmodseq INTEGER,           -- NULL without CONDSTORE
    permanent_flags_json TEXT,       -- writable SELECT flags; NULL until known
    permanent_keywords INTEGER,     -- writable SELECT permits \*; NULL until known
    PRIMARY KEY (account_id, name)
);

CREATE TABLE imap_locations (
    account_id TEXT NOT NULL,
    mailbox TEXT NOT NULL,
    uidvalidity INTEGER NOT NULL,
    uid INTEGER NOT NULL,
    message_id TEXT NOT NULL,        -- the stable id above
    flags_json TEXT NOT NULL,
    modseq INTEGER,
    PRIMARY KEY (account_id, mailbox, uidvalidity, uid)
);
CREATE INDEX imap_locations_by_message ON imap_locations(account_id, message_id);
```

Mailbox coordinates and dynamic label IDs retain the modified UTF-7 spelling
returned by `LIST`, matching the existing persisted state. Commands quote those
names without encoding them again. Newly typed label names are encoded once
before creating their mailbox; label display names are decoded separately.
This preserves existing mailbox coordinates, settings, and label associations.

Before `COPY`, `imap_copy_intents` durably records the account, message,
destination, and normal sync identity. The intent remains until the destination
location is saved. After a lost reply or restart, retry scans the destination's
identity headers in bounded `PEEK` batches before copying again. Servers that
omit `COPYUID` use the same reconciliation before reporting success. This
recovery state is local to the provider and excluded from settings transfer.

**Seam:** the IMAP provider gets a narrow `ImapStateStore` handle onto these
tables when constructed. The opaque `SyncCursor` itself stays small, holding
only a sync generation number. The Gmail provider is unaffected.

Mailbox write capabilities remain unknown until a writable `SELECT` supplies
`PERMANENTFLAGS`. Read-only discovery uses `EXAMINE` for counters and preserves
any known write capabilities; its read-only permissions never replace them
(baked into baseline `INITIAL_SCHEMA` v74 in `schema.rs`). This provider-internal
metadata is not part of settings transfer.

### Threading

Most ISP servers don't return `THREADID` (for Gmail `X-GM-THRID` bindings and
repair, see [Gmail IMAP extensions](#message-and-thread-identity-mappings) and
[Legacy Gmail thread repair](#legacy-gmail-thread-repair)), so local threading
(`provider/imap/threading.rs`) is the path for ordinary IMAP:

- Threads are grouped by message references. Each message's normalized
  `Message-ID`, `In-Reply-To`, and `References` are combined per account, and
  messages that point at each other share a thread. This is the reference part
  of the JWZ threading algorithm, without its subject grouping.
- **There is no subject-based merging.** Merging on subject joins unrelated
  "Invoice" or "Re: hello" threads. A thread that is wrongly left split is
  harmless; a wrong merge is not.
- A provider thread ID is fixed when created: `imap:t:<SHA256>` (plus
  `imap:gmail-thread:<SHA256>` or raw Gmail hex IDs on converted Gmail
  accounts); `db/threads.rs::local_thread_id` adds the `<account>:` prefix.
- **Merges:** a late message can link two existing threads. When that happens,
  the older thread's ID survives and the other thread's messages are re-pointed
  to it. An `imap_thread_aliases(account_id, old_id, new_id)` row lets tasks,
  triage events, and replicated-sync references that hold the old ID resolve to
  the new one. Both IDs are reported as changed so the sync engine re-ingests
  them.
- When the server returns `X-GM-THRID` (or future `THREADID`), it is used and
  header merging is bypassed for those bindings.

`ProviderCapabilities.provided_threads` is `false` for local threading.

### Labels in the `RawMessage` envelope

Labels are worked out from where a message is stored and its flags:

| IMAP state | `label_ids` entry |
| --- | --- |
| Message is in `INBOX` | `INBOX` |
| Message is in the `\Sent` mailbox | `SENT` |
| Message is in the `\Junk` mailbox | `SPAM` |
| Message is in the `\Trash` mailbox | `TRASH` |
| No `\Seen` flag | `UNREAD` |
| `\Flagged` | `STARRED` |
| Keyword `foo` (keyword mode) | `kw:foo`, a user label on keyword-mode accounts. |
| Copy in `<container>/foo` (label-folder mode) | `lf:foo`, a user label |
| Message is in user folder `Clients/Acme` | `folder:Clients/Acme`, a `kind: "folder"` label |

A message stored only in the Archive mailbox therefore has no `INBOX` label.
The existing rule "archived = no INBOX" in `db.rs` works without changes.

**Aggregate mailboxes:** `\Flagged` (`Starred`) is skipped so starred messages
do not acquire a `folder:` label (status comes from `\Flagged`). When an `\All`
(`All Mail`) mailbox is present, it is synced in bounded rounds without
generating a `folder:` label (see [All Mail, archive, and search completeness](#all-mail-archive-and-search-completeness)).

**`\Noselect` mailboxes** are containers in the hierarchy. They hold no
messages, aren't synced, and don't produce labels.

**A message in several user folders** is already one message with several
locations, so it gets several `folder:` labels. On servers that expose
many-to-many labels as mailboxes, this is how those labels show up, without any
name-based special case.

`list_labels` returns user labels (`kind: "user"`, from keywords or label
folders, depending on the account's mode) and folders (`kind: "folder"`). The
frontend shows folders as locations, not as labels that can be toggled.

### User labels

Each account has a `label_storage` setting (`None`, `Keywords`, or `Folders` in
`provider/imap/settings.rs`), alongside `LabelModel::ImapNativeLabels` when
`X-GM-EXT-1` is negotiated (see [Native labels, folder trees, and editing](#native-labels-folder-trees-and-editing)):

- **`keywords`**: the default when INBOX's `PERMANENTFLAGS` includes `\*`.
- **`folders`**: the user picks a container mailbox, either a `\Noselect`
  container or a top-level folder (`Labels` on the primary account). Each child
  of the container is one label. Nothing is detected by name. The choice is
  shown at setup when keywords are unavailable, and it can be changed later in
  account settings.

When `PERMANENTFLAGS` lacks `\*` and the user hasn't picked a container (`None`),
user labels are unavailable and the UI offers folder management for that account.

In keyword mode, the catalog lists custom keywords from synced mail and locally
declared labels. Creating a label saves the name locally. IMAP stores the keyword
when it is first applied to a message. Applying or removing it uses
`UID STORE ±FLAGS.SILENT` with a fresh writable selection and flag read-back for
each message copy. System flags and service keywords remain message state.
Folder creation, full folder-tree renaming (`imap_label_bindings`), and leaf
deletion live in **Manage Folders**. Deletion requires a verified surviving
copy of every message in the folder.

In label-folder mode:

- **Reading:** a message's locations in the container's children become
  `lf:<name>` user labels, not `folder:` labels. Labels added in other clients
  (Proton's own apps, on the primary account) appear the same way. The
  container and its children are left out of the Move-to-folder list.
- **Adding a label:** `UID COPY` the thread's messages from one of their
  current locations into `<container>/<name>`. If the server answers
  `TRYCREATE`, create the mailbox and retry once. With `UIDPLUS`, the new
  location comes from `COPYUID`; otherwise the next sync finds it.
- **Removing a label:** in `<container>/<name>`, `UID STORE +FLAGS.SILENT
  (\Deleted)` the copies, then `UID EXPUNGE` those UIDs only. This needs
  `UIDPLUS`; without it, removing labels is unavailable, because a plain
  `EXPUNGE` could remove mail flagged `\Deleted` by other clients. Only
  locations inside the label mailbox are touched, never the message's other
  locations.
- **Creating, renaming, and deleting labels:** `CREATE`, `RENAME`, and `DELETE`
  on the container's children. Deleting a label deletes only that label
  mailbox.
- **System actions don't touch label copies.** Archive, trash, spam, and
  move-to-folder act only on the message's locations outside the container.
  On servers where label mailboxes are views of one stored message, as on the
  primary account, the server keeps the views consistent. On servers where
  they're real copies, a trashed message keeps its labels, the same as Gmail.
- **Sync:** label mailboxes sync headers and flags like other user folders.
  Bodies are shared through the stable message ID, so a labelled message is
  never downloaded twice.

## Sync

### What gets synced

- **Mailboxes:** INBOX, Sent, Archive, Junk, Trash, and (when present) `\All`
  are synced continuously. Drafts are not: they are read and written as server
  drafts ([server-drafts-design.md](server-drafts-design.md)), never as
  conversation messages. `\Flagged` aggregate views are not synced; see above.
  User folders are listed, their headers sync inside the window below, and
  bodies are fetched when a message is opened.
- **Initial window** (decided 2026-10-08, matching Gmail):
  - **INBOX:** all of it. The inbox is a to-do list, and a cutoff would hide
    old mail that still needs handling. A count limit applies only to inboxes
    too large to sync in full.
  - **Sent:** the newest 5,000 messages, filled in the background after the
    first INBOX sync. This reuses the Gmail limit
    (`MAX_SENT_BACKFILL_THREADS` in `sync.rs`), so the address book, contact
    timelines, and Keep in Touch see the same depth of history on both
    providers. This is an acquisition bound: already acquired messages remain
    tracked after newer mail pushes them beyond the window. Sweeps refresh
    flags for those retained UIDs until the server expunges them.
  - **Archive and user folders, including label folders:** headers for the
    newest 2,000 messages in each, with bodies fetched when a message is
    opened.
  - **Junk and Trash:** headers inside the same per-folder limit.
  - **Older mail** is reached through server search, as with Gmail today.

  There is no age cutoff. All of these limits live in `provider/imap/policy.rs`
  with boundary tests just below, at, and just above each limit.
- **Bodies:** message bodies never change in IMAP. Only flags and locations
  do. So bodies are fetched once per stable message ID and cached; a flag
  change never re-downloads a thread.

  Each account chooses a **Download Attachments** mode
  (`AttachmentDownloadMode`, defaulting to `Automatic`):
  - **`Automatic`:** messages up to 2 MiB (`LAZY_ATTACHMENT_THRESHOLD_BYTES`)
    use whole-message `BODY.PEEK[]` (single round trip, fully offline). Above
    2 MiB — or when a message exceeds `MAX_RAW_MESSAGE_BYTES` (64 MiB) or
    returns `BodyRead::TooLarge` — the provider fetches `BODYSTRUCTURE`,
    bounded `BODY.PEEK[HEADER]`, displayable text/HTML parts, and small inline
    `cid:` images first, storing them in the sidecar `.imap-cache`
    (`partial_bodies` and `body_parts`). Remaining attachments download on
    demand via bounded `BODY.PEEK[<section>]` and are cached once fetched.
  - **`All`:** fetches whole messages up to 64 MiB via `BODY.PEEK[]`, falling
    back to `BODYSTRUCTURE` text-first above 64 MiB instead of dropping the
    message.
  - **`OnDemand`:** always attempts `BODYSTRUCTURE` text-first, downloading
    attachments only when opened.

  Initial ingestion batches `BODYSTRUCTURE`, header, and eager-part fetches
  (`fetch_bodystructure_and_header_batch`, `fetch_eager_parts_batch`,
  `fetch_partial_batch_or_fallback` in `fetch.rs`, wired into `ingest_new_uids`),
  matching strictly by UID with single-UID fallback when a multi-UID response
  omits `UID`.

  S/MIME containers (`multipart/signed`, `multipart/encrypted`,
  `application/pkcs7-mime`, `application/x-pkcs7-mime`) and messages with
  missing or unusable `BODYSTRUCTURE` unconditionally fall back to bounded
  `BODY.PEEK[]` (up to 64 MiB). Oversize raw responses are never cached
  truncated. Every partial message is assembled into `RawMessage` and flows
  through the same `crates/mail-mime` normalization, sanitizer, and
  remote-image proxy pipeline. Automatic Mail Trust verification skips
  fetching full raw bytes for partial IMAP messages (explicit checks still
  run). Cached attachment downloads preserve transfer-decoded bytes, including
  text files in their original charset and attached emails. Only display bodies
  and encoded display headers are converted to Unicode.

### Incremental sync for one mailbox

```text
LIST-STATUS (when advertised, folder polls only)
  └─ unchanged counters (+ HIGHESTMODSEQ) and no sweep/reset/backfill due
       → batch skip in record_skipped_mailboxes (no EXAMINE)

SELECT/EXAMINE mailbox
  ├─ UIDVALIDITY changed? → drop that mailbox's locations, resync only it
  ├─ CONDSTORE: EXISTS, UIDNEXT, HIGHESTMODSEQ unchanged → nothing to do
  │             only HIGHESTMODSEQ moved → UID FETCH lo:hi (FLAGS) (CHANGEDSINCE modseq)
  │             counters moved → pure-arrival probe or window search below, plus CHANGEDSINCE flags
  │             every 15 minutes → full flag sweep, as in "neither"
  └─ neither:   pure arrival (ΔEXISTS == ΔUIDNEXT, no sweep/reset/backfill due)
                  → UID SEARCH UID <stored_uidnext>:*
                otherwise
                  → UID SEARCH <exists-window+1>:*        the newest window's UIDs
                  → UID SEARCH UID <retained below it>    retained locations still present
                UID FETCH <window> (FLAGS)                flag changes
                new UIDs → identity pass                  new mail
```

Key round-trip optimizations in place:
- **`LIST-STATUS` folder gating:** `refresh_folders_with` decides skips from
  one `LIST-STATUS` snapshot (reusing the catalog refresh's when it ran) and
  batches unchanged skips in one `db/imap.rs::record_skipped_mailboxes`
  transaction that stamps `visited_in_epoch` without bumping the generation.
- **Pure-arrival fast path:** `pure_arrival_eligible` skips the window search
  and retained-UID liveness searches when `EXISTS` and `UIDNEXT` advanced by the
  same amount with no due sweep, `UIDVALIDITY` reset, incomplete backfill, or
  expired pins.
- **`BackfillUidCache`:** shared across short-lived `ImapProvider` instances
  (`connection.rs`), letting chunked Sent / All Mail backfill rounds 2..n skip
  repeated `UID SEARCH` while `UIDVALIDITY`, `EXISTS`, `UIDNEXT`, and window
  size match.
- **Single-RTT Gmail identity, compact UID ranges, single `EXAMINE`:**
  `session.rs::uid_fetch_identity_index` fetches Gmail message and thread IDs
  together in one `FETCH`; `policy.rs::uid_ranges` collapses contiguous UIDs
  into compact ranges; search and snooze recovery call `acquire_examined_uids`
  to reuse the already-`EXAMINE`d mailbox without a second `EXAMINE`.
- **Batched lazy ingestion:** `fetch_partial_batch_or_fallback` replaces
  serial per-message `BODYSTRUCTURE` + header + eager-part fetches.

`UID SEARCH ALL` is never sent: sequence numbers ascend with UID, so the
newest window is a sequence range, and a 200,000-message All Mail costs a
search over its window, not its archive. The `HIGHESTMODSEQ` from `EXAMINE` is
stored with its `UIDVALIDITY` in the same transaction as the round, so any
change made during the round has a higher modseq and is seen next time.

A `UIDVALIDITY` reset (a local bridge does this when it rebuilds its cache)
throws away locations, not bodies. The body cache is keyed by the stable message
ID, so a resync re-reads headers and flags but doesn't download every message
again. Raw RFC 5322 bodies and their fetch timestamps live in a separate
device-local SQLite cache. The primary database keeps the message identities,
locations, and normalized mail used by the reader and local search. New primary
backups exclude the raw cache, which IMAP can rebuild after recovery.

New, changed, and deleted locations are mapped to message IDs and then to
thread IDs. These go back to the existing engine as `SyncBatch.changed_threads`.
`fetch_thread` builds the thread from the location table and the body cache.

Full recovery lists INBOX, then consumes an incremental pass. The IMAP
baseline re-journals every durable hot thread outside that INBOX snapshot and
returns the generation before the replay. This includes earlier Sent chunks,
retired aliases, and threads with no remaining locations, so interrupted
baselines and journal pruning cannot hide acquired mail, merges, or deletions.
Ordinary polls do not replay unchanged threads.

Folder scheduling uses a durable logical attempt order, including failed
attempts, so one failing folder cannot monopolize the budget. Successful visits
remain separate coverage stamps. Coverage includes INBOX and the real mailboxes
allowed by the sync cap, across polls; capped-out folders do not hold it open.
An emptied hot thread's expiry is journaled and acknowledged atomically once
per empty period. The original grace marker remains available after restart,
and regaining a location resets both the marker and its acknowledgment.

**What triggers a sync:** `IDLE`, periodic polling, focus catch-up, and manual
refresh request an Inbox check. Requests for the same account join a check in
progress. Each account publishes its Inbox changes as soon as its check
finishes. IMAP reconciles Inbox flags and deletions during this check.

Folder maintenance starts after the first Inbox result. It runs every 30
seconds while the window is focused and every two minutes when it is in the
background. Explicit refresh also requests a folder visit. At most two
accounts run folder batches at once. Each batch visits a bounded set of folders
and releases its command connection if an Inbox check arrives or the batch
reaches its deadline. A completed mailbox round keeps its locations and history
watermark. Its journal remains available until the app imports the changes and
advances the shared cursor. Folder checks use `LIST-STATUS` when available,
falling back to `EXAMINE` counters and periodic sweeps to catch flag changes
that leave the counters unchanged.

The app watches INBOX on a dedicated, read-only `EXAMINE` connection when the
server advertises `IDLE` after login. Notifications request an Inbox check after
a one-second debounce. The listener sends `DONE` and renews `IDLE` at an
absolute 25-minute deadline, even when keepalives arrive. Setup and `DONE`
handshakes have 30-second timeouts. Disconnects retry with exponential backoff
from 15 seconds up to five minutes. Polling remains available throughout.
Removing an account cancels the listener and releases its connection slot.

Inbox polling runs every 30 seconds while the main window is focused. When the
window is in the background, successful polls back off up to five minutes.
Pending outgoing changes keep the existing 15-second floor, and failures
retain their retry backoff.

**Connections:** at most two per account, one idling and one for commands,
with commands run one at a time. ISP servers often cap connections per user
across all of that user's devices. Dovecot's default is 10.

**Errors** are mapped onto `ProviderError` using RFC 5530 response codes:
- `AUTHENTICATIONFAILED` → `ReauthenticationRequired`.
- `UNAVAILABLE`, `INUSE`, or `LIMIT` (only in the response-code position) →
  `RetryableServer`, so sync backs off instead of retrying every few seconds.
- A dropped connection or a timeout → `TransientTransport`.
- `OVERQUOTA` → `PermanentClientRejection`, with a message the user can read.
- `TRYCREATE` → create the target mailbox, then retry once.
- `BAD` → `InvalidOperation`.

Only an explicit authentication failure pauses the account. This matches the
Gmail rule that only `invalid_grant` forces a reconnect.

## Changes (archive, read, star, labels)

`MailMutate::modify_thread(id, add, remove)` remains the single point where
label changes are translated. For IMAP it applies them to each message's
current locations:

| Change | IMAP operation |
| --- | --- |
| Archive (remove `INBOX`) | Move the thread's INBOX messages to the Archive mailbox (or remove Inbox membership on `X-GM-EXT-1` servers). Sent copies stay in Sent. |
| Move back to inbox (add `INBOX`) | Move the messages from Archive, Trash, or Junk back to INBOX (or add Inbox membership on `X-GM-EXT-1` servers). |
| Trash / untrash | Move to `\Trash` / move back to INBOX (or native label write on `X-GM-EXT-1`). |
| Spam / not spam | Move to `\Junk` and set `$Junk`, clearing `$NotJunk`. The reverse moves to INBOX and sets `$NotJunk`. The keywords help server-side spam filters learn. They're set only when `PERMANENTFLAGS` allows them; otherwise the move alone counts. |
| Read / unread | `UID STORE ±FLAGS.SILENT (\Seen)` |
| Star | `±FLAGS.SILENT (\Flagged)` |
| Add or remove a user label | Native mode: `+X-GM-LABELS` / `-X-GM-LABELS`. Label-folder mode: copy into, or expunge from, `<container>/<label>` (see [User labels](#user-labels)). Keyword mode verifies `±FLAGS.SILENT (keyword)` on each synced copy. With no usable mode, fail with `InvalidOperation` and a clear message. |
| Move to folder | Move to the chosen mailbox. |

- **Only permanent flags:** a `STORE` is limited to flags the mailbox's
  `PERMANENTFLAGS` allows. A label change the server can't keep fails with
  `InvalidOperation` instead of appearing to work until the next reselect.
  This includes `\Deleted`: fallback moves and label removals require it,
  verify the `STORE`, and confirm the targeted UIDs disappeared after expunge.
- **Deleting a label mailbox:** every known message must have another synced
  copy, and the server's `UIDVALIDITY` and actual UID set must match the local
  locations. Matching message counts alone cannot establish that all mail is
  known. A mismatch refuses deletion until the mailbox is resynced.
- **Idempotent:** each change first checks where the message currently is, so
  retries from the outbox do no harm.
- **New locations:** the new UID is recorded from `COPYUID` when available.
  Otherwise the next sync finds the moved message by its Message-ID.
- **No Archive mailbox** (decided 2026-10-08): the Archive mailbox is chosen
  at setup, on the same mapping screen as the other system mailboxes (omitted
  when `X-GM-EXT-1` and `\All` supply the `labelArchive` runtime hint).
  1. If `LIST` marks a mailbox `\Archive`, it is used without asking.
  2. Otherwise, a folder whose name matches a known archive name is
     preselected (the existing name-matching fallback), and the user confirms
     or changes it.
  3. If no folder matches, the default is "Create `Archive`", and the user can
     pick any existing folder instead.

  The choice is saved as a mailbox override and can be changed in account
  settings. Archive is never turned off for an account.

## Sending

Proton Mail Bridge can turn a detached S/MIME signature into an ordinary
attachment. A loopback SMTP endpoint whose pinned certificate names Proton AG
as its organization disables signing across all From addresses. A local SMTP
port of 1025 alone warrants a warning. The UI can inspect an existing local
pin with a credential-free SMTP certificate probe. Observations stay in memory
and apply only to the matching fingerprint. They never grant certificate trust.

The authenticated SMTP connection checks its actual leaf again before
submitting signed mail, including scheduled messages. A refusal leaves the
signature intact and reports definite non-delivery. Only an explicit draft
choice can override a saved signing default for that message. Changing SMTP
servers preserves the default and certificate selection.

1. **Choose the From address** from the account's identities (see
   [Identities](#identities)).
2. **Submit over SMTP** with `mail-send` (driven at the low level; see the
   stack table's SMTP row):
   - Implicit TLS on port 465 is preferred (RFC 8314). STARTTLS on port 587,
     or any port the user sets (Bridge's default is 1025), is accepted but
     required; there is no plaintext fallback. With STARTTLS, a server that
     does not advertise the extension fails before AUTH — credentials never
     cross the wire in the clear.
   - The SMTP connection uses the same certificate rules, including a pinned
     fingerprint (the IMAP `PinnedCertVerifier` injected into mail-send's
     `tls_connector`). A wrong pin fails in the TLS handshake before AUTH.
   - Same username and password as IMAP unless the user sets separate SMTP
     credentials.
   - **Delivery is classified by phase** into one of three outcomes, because
     the receipt cannot be checked against the server (only we would have
     saved a Sent copy): `Accepted` (a 2xx final reply), `NotDelivered` (a
     definite failure — connect/TLS/pin/AUTH, a 5xx/4xx on the envelope, any
     rejected recipient, or a 4xx/5xx final reply), or `Unknown` (any
     drop/timeout from the first body byte through the wait for the final
     reply). An `Unknown` result is the "may have been sent: check before
     resending" state and is NEVER resent automatically. Envelope addresses
     are validated and the body is CRLF-normalised and dot-stuffed before any
     bytes reach the wire.
3. **Save the sent copy** with `APPEND` to `\Sent`, flagged `\Seen`. With
   `UIDPLUS`, `APPENDUID` records the location immediately.
4. **Avoid duplicate sent copies:** some hosts save submitted mail to Sent
   themselves. After the first send on an account, look in Sent for the
   Message-ID. If it's already there, skip `APPEND` and remember
   `server_saves_sent` for that account. The user can override this in account
   settings. Bridge is expected to save sent mail itself, so on the primary
   account this detection runs on the first send.

How this differs from Gmail's delivery:

- **The receipt doesn't wait for `APPEND`.** The stable message ID comes from
  the Message-ID header, which we generate, so it is known as soon as SMTP
  accepts the message. A failed `APPEND` is queued as its own retry job and
  never causes a resend.
- **Uncertain SMTP outcomes and Sent verification:** if the connection drops
  after the message data was sent but before the server's `250` reply, the send
  enters the uncertain state and is NEVER resent automatically. When the
  account is known to save Sent copies on the server (`server_saves_sent`,
  `sent_copy_detection() == Some(true)`, or `native_label_model().is_some()`),
  `ImapProvider::find_sent_copy` (`provider/imap/provider/mail_send.rs`) and
  `capabilities().verifiable_delivery` reconcile against Sent; otherwise the
  outcome stays `Unverifiable`.
- **Threading:** replies already set `In-Reply-To` and `References`
  (`correspondence/mime.rs`), so local threading places the sent copy in its
  thread.
- **Message-ID domain** (decided 2026-10-08): IMAP sends generate
  `<uuid@sender-domain>`, where the domain comes from the From address
  actually used, so it follows the identity choice
  (`provider/imap/sending_identity.rs::message_id_domain_for_address`, reached
  through `provider/imap/provider/mail_send.rs::message_id_domain`). Gmail
  sends pass no domain and keep `@threestrands.local`
  (`correspondence/mime.rs`). `find_sent_copy` compares the exact Message-ID
  value, so it needs no change. Content-IDs for inline attachments are internal
  to one message and keep `@threestrands.local`.

### Identities

The primary user sends from more than one Proton address over one Bridge login
(Bridge's combined-addresses mode). Each IMAP account therefore has an ordered
**identity list** (`Identity` in `provider/imap/settings.rs`): the login address
first, then addresses the user adds in account settings, each with `address`,
optional `name`, optional `reply_to`, and `is_default`. Nothing is discovered
automatically, because IMAP has no standard way to list a login's addresses.

- **Compose** shows a From picker only when the account has more than one
  identity. A new message starts with the `is_default` identity (falling back
  to the first).
- **Replies and forwards** use whichever identity the original was sent to.
  The match is checked against `To`, then `Cc`, then `Delivered-To`/`X-Original-To`
  on the original message, comparing normalized addresses. If nothing matches,
  the account's first identity is used.
- **"Sent by me":** a message counts as yours for threading, the address book,
  Keep in Touch, and `find_sent_copy` when its `From` is any identity on the
  account, not only the login address.
- **Rejection:** if SMTP rejects the sender (for example `553` or `550` on
  `MAIL FROM`), the error names the identity and suggests checking it in
  account settings. Rejection is a permanent failure and is never retried.
- The identity list is non-secret account settings, so it's included in
  settings transfer and replicated sync.

## Server search

Queries are parsed once into a provider-neutral `SearchQuery` AST: free-text
terms, `from:`, `to:`, `subject:`, `before:`/`after:`, `is:unread`,
`is:starred`, `label:`, `in:`, and `has:attachment`. Gmail renders the AST into
Gmail syntax; IMAP renders it into `UID SEARCH CHARSET UTF-8 …`
(`TEXT`/`FROM`/`TO`/`SUBJECT`/`SINCE`/`BEFORE`/`UNSEEN`/`FLAGGED`/`KEYWORD`)
or `X-GM-RAW` when `X-GM-EXT-1` and an `\All` mailbox are active.

- **Unsupported terms:** anything IMAP can't express, such as
  `has:attachment`, is applied to the local results only. The search reports
  the term as filtered locally instead of guessing on the server.
- **Mailboxes searched:** INBOX, Archive, Sent, All Mail (when present), user
  folders, and label folders by default (Trash and Spam excluded unless
  `in:anywhere` or explicitly requested). Results are capped and ingested
  through `search_and_ingest_missing`; see
  [Server search and partial coverage](#server-search-and-partial-coverage) for
  `X-GM-RAW` and partial coverage.
- **Speed:** servers without a full-text index scan message bodies, so every
  search has a timeout and partial results are shown.

`server_search: true` for IMAP accounts.

**Renderer decisions** (`provider::imap::search::render_imap`): `to:` renders
`(OR OR TO … CC … BCC …)` to match Gmail, where `to:` includes Cc and Bcc;
`before:`/`after:` use `BEFORE`/`SINCE` with fixed English month abbreviations
(`1-Jan-2024`, day unpadded) and are server-timezone, date-only comparisons of
the server's `INTERNALDATE` (arrival time), not the `Date:` header; address
matching (`from:`, `to:`) is a substring match on the server, unlike Gmail's. A
term the server cannot honestly evaluate — a `Raw` token (negation, `OR`/`AND`,
an unknown operator), a value with CR/LF/NUL, an over-limit value, or an empty
query — skips the whole server search and keeps local results only; a `Raw`
token is never sent as `TEXT`. A term the server can prove matches nothing (an
unknown label, an unknown folder, a label name that cannot be a keyword atom)
reports "no server matches". `in:` and a folder-mode `label:` restrict which
mailboxes are searched; two terms naming different mailboxes cannot be one
server search and are refused rather than guessing an intersection.
`has:attachment` has no server key and is applied to the fetched results
locally. All search numeric limits live in `provider::imap::policy`
(`MAX_SEARCH_*`).

## Account setup

1. The user enters an email address and password.
2. **Autodiscovery, in order, HTTPS sources only:**
   1. `autoconfig.<domain>`;
   2. `https://<domain>/.well-known/autoconfig/mail/config-v1.1.xml`;
   3. the Mozilla ISP database (domain lookup; MX-host lookup is deferred);
   4. *(deferred)* RFC 6186/8314 SRV records (`_imaps._tcp`, `_submissions._tcp`,
      `_submission._tcp`);
   5. *(deferred)* guarded hostname guesses (`imap.<domain>`, `mail.<domain>`).
3. **Confirm before the password goes anywhere.** The user sees the discovered
   hosts, ports, and security settings and confirms or edits them. Manual setup
   (host, port, implicit TLS or STARTTLS) is a first-class choice, not buried,
   because local bridges and self-hosted servers can't be discovered from the
   email domain.
4. **Untrusted certificate:** if the certificate doesn't verify, setup stops
   before `LOGIN`. It shows the certificate's subject, issuer, and SHA-256
   fingerprint and offers "Trust this certificate for this server", with a
   prompt to compare the fingerprint against the server's own export, such as
   Bridge's "Export TLS certificates". The pin is stored per host and port with
   the server settings. If the certificate changes later, the account pauses
   until the user reviews the new certificate; it is never re-pinned silently.
   The pin covers one exact certificate. It never turns off hostname or
   validity checks for other hosts.
5. **Connection test:** IMAP `CAPABILITY`, `LOGIN`, `LIST`, and the
   special-use mapping. SMTP `EHLO` and `AUTH` without sending anything.
   Problems are reported in plain language: wrong password, app password
   required, certificate mismatch, port blocked.
6. **Save:**
   - The password goes in the keychain as
     `StoredCredential::ImapPassword { imap, smtp: Option<…> }` (represented
     in auth as `AccountAuth::Imap(ImapCredential)`).
   - Non-secret server settings live in `imap_account_settings`: hosts, ports,
     security mode, usernames, mailbox overrides, the Archive choice,
     `label_storage` and its container mailbox, `attachment_download_mode`, the
     identity list, pinned certificate fingerprints, and `server_saves_sent`.
   - The account row is created with `adopt_mail_account(email,
     MailProviderKind::Imap)`. `LabelModel` (`src-tauri/crates/core/src/provider.rs`)
     exposes `GmailLabels`, `ImapNativeLabels`, `ImapKeywords`,
     `ImapLabelFolders`, or `ImapNoUserLabels` to the UI via
     `db/accounts.rs::enrich_label_model`.

These hosts are entered by the user, not taken from message content, so the
`net_safety.rs` SSRF filter doesn't apply. Self-hosted servers on a LAN must
keep working.

### Microsoft OAuth2 (`XOAUTH2` / `OAUTHBEARER`)

See [Microsoft Entra app registration setup](microsoft-entra-setup.md) for the
portal registration steps, redirect URI, Exchange Online permissions, and
publisher verification file.

Outlook.com and Microsoft 365 accounts stay on `MailProviderKind::Imap` with
`ImapAuthMethod::MicrosoftOAuth` (persisted on `imap_account_settings.auth_method`,
defaulting to `password`).

- **Entra v2.0 PKCE loopback flow:** `auth.rs` implements
  `OAuthProvider::Microsoft` using a public PKCE client (no client secret),
  dual-stack loopback callback `http://localhost:<port>/oauth/callback`,
  `prompt=select_account`, and scopes `openid email profile offline_access
  https://outlook.office.com/IMAP.AccessAsUser.All
  https://outlook.office.com/SMTP.Send` (passed on both code exchange and
  refresh). Tokens are stored in the OS keychain wrapped in
  `StoredCredential::MicrosoftOAuth(Tokens)`.
- **Built-in and org-supplied clients:** builds may bundle a default public
  Entra client via `THREESTRANDS_MICROSOFT_CLIENT_ID` (and optional
  `THREESTRANDS_MICROSOFT_TENANT_ID`, defaulting to `"common"`). Locked-down
  Microsoft 365 tenants can register their own client ID and tenant in the
  device-local `microsoft_oauth_clients` table via **Settings → Mail Accounts**
  (`src/MicrosoftImapSetup.tsx`), with in-use delete protection and explicit
  switching between org clients and the built-in default (empty-string sentinel
  in `reconnect_account`).
- **Pre-login negotiation and dynamic token refresh:** `connection.rs` fetches
  pre-login `CAPABILITY` over the verified TLS stream (validating the greeting
  first, capped line count and timeout) and selects RFC 7628 `OAUTHBEARER` when
  advertised, falling back to `XOAUTH2`. `smtp.rs` drives a manual two-step
  `AUTH` over `mail-send` 0.6.2 `client.cmd()` so RFC 7628 GS2 headers and `334`
  error challenges terminate cleanly. `ImapAuthSource` fetches tokens
  dynamically for command, `IDLE`, and SMTP sessions, with a single
  forced-refresh retry on `AUTHENTICATIONFAILED` / SMTP `535`.
- **Setup, atomicity, and cleanup:** `connect_microsoft_imap_account` defaults
  to `outlook.office365.com:993` (Implicit TLS) and `smtp.office365.com:587`
  (STARTTLS) with expandable custom server overrides and certificate pinning.
  Both IMAP and SMTP are verified before committing the account, settings, and
  client binding atomically via `adopt_tested_imap_account_with_client`; any
  failure discards the just-authorized token and writes no account row.
- **Settings transfer:** exports keep `auth_method` without secrets or
  device-local Entra client registrations; another device sets up the account
  through `<MicrosoftImapSetup initialEmail={...} initialClientId={...} />`.
  Accounts whose bound client is missing on a device are skipped gracefully at
  startup and surfaced for reconnection in Settings.

## Gmail IMAP extensions (`X-GM-EXT-1`), All Mail, and native labels

Protocol references:
[Google's advertised IMAP extensions](https://developers.google.com/workspace/gmail/imap/imap-extensions),
[IMAP CREATE](https://www.rfc-editor.org/rfc/rfc3501.html#section-6.3.3), and
[IMAP mailbox commands](https://www.rfc-editor.org/rfc/rfc3501.html#section-6.3.4).

### Message and thread identity mappings

Schema migration 97 adds the device-local `imap_message_identities` table:

| Column | Meaning |
| --- | --- |
| `account_id` | Existing ThreeStrands account key |
| `namespace` | `gmail-message-id`, `objectid-emailid`, or `header-hash` |
| `external_id` | Canonical external token, or account-scoped header hash |
| `message_id` | Stable ThreeStrands message ID |

The primary key includes all four columns so contradictory observations can be
retained without silently overwriting evidence. An index supports reverse
ownership checks; all reads and writes are account-scoped.

- `gmail-message-id` canonicalizes the wire's unsigned decimal integer to
  lowercase hexadecimal without floating-point conversion, matching Gmail API
  spelling.
- `objectid-emailid` tokens remain case-sensitive and separate. Tokens are
  bounded by `MAX_EXTERNAL_ID_BYTES` (1024) in
  `src-tauri/crates/core/src/provider/imap/policy.rs` and reject whitespace and
  control characters. (`async-imap` still does not expose live RFC 8474
  `EMAILID`, so live `EMAILID` acquisition remains deferred.)
- `header-hash` entries are weaker evidence and never establish an authoritative
  cross-provider match.

#### Resolution (`ImapStateStore::resolve_message_identity`)

Used transactionally (`src-tauri/crates/core/src/db/imap/identity.rs`) by body
acquisition, index-only ingestion, and server search:

1. Look up the exact mailbox/UIDVALIDITY/UID location and all supplied server IDs.
2. If they identify different internal messages, retain conflicting candidates
   and return an error rather than guessing or mutating locations.
3. An existing exact location can learn additional identity namespaces; a second
   different ID in an already bound authoritative namespace is a conflict.
4. A known server mapping resolves a new folder location or new UIDVALIDITY to
   the same internal ID independently of header evidence.
5. For a new `gmail-message-id`:
   - On accounts converted from Gmail API (`gmail_imap_converted`), use the raw
     canonical Gmail hex ID directly (`db/imap/identity.rs`) so new acquisitions
     match existing Gmail API task, goal, and workflow IDs.
   - On non-converted IMAP accounts, create a deterministic, namespace-separated
     internal ID. Matching headers alone never attach a new server identity to
     legacy header-derived mail.
6. Without server IDs, plain IMAP's header-derived fallback runs, stopping if
   existing mappings show it is ambiguous or would impersonate a known
   authoritative message.

Reservations commit independently of a sync round (surviving failed body fetches
or restarts), never advance generations/cursors on their own, and commit
conflict evidence before returning an error.

#### Protocol integration & `X-GM-THRID`

When `X-GM-EXT-1` is advertised, sessions
(`src-tauri/crates/core/src/provider/imap/session.rs`) request `X-GM-MSGID` and
`X-GM-LABELS` in identity and flag/label FETCH lists (never from a plain IMAP
server).

Migration 113 adds account-scoped `imap_gmail_threads` bindings. Typed FETCHes
read `X-GM-THRID` alongside `X-GM-MSGID` for the same UID and verify the message
ID before accepting the thread ID. New server conversations receive deterministic
internal IDs (`imap:gmail-thread:<SHA256>`, or raw Gmail hex IDs on converted
accounts via `db/imap/thread_repair.rs`); verified existing messages keep their
established internal conversation, and inconsistent bindings surface as sync
errors. Known thread bindings also let ThreeStrands match imported reply drafts
and look up snoozed conversations (`provider/imap/provider/snoozes.rs`).

### Legacy Gmail thread repair

Migration 115 adds `imap_gmail_message_threads`
(`src-tauri/crates/core/src/db/imap/thread_repair.rs`). For older Gmail IMAP
caches originally grouped by RFC headers, normal sync rechecks retained UID
locations in small batches after the mailbox walk (`advance_gmail_thread_repair`
in `provider/imap/provider/refresh.rs`). It requires matching `UIDVALIDITY` and
verifies the native `X-GM-MSGID` against any established binding, never matching
bodies, subjects, or sender-authored headers.

- Each poll can repair one verified group. A split keeps an established native
  binding when a matching member exists; for an unbound legacy group, the oldest
  cached member whose Gmail conversation has no local binding can keep the old
  thread ID.
- A whole merge into another conversation keeps an alias for the old thread ID;
  an ambiguous split never gains a whole-thread alias.
- Provider assignments, cached reader rows, message IDs, and attachment stars
  commit together, with cached summaries rebuilt. Tasks and drafts with a
  verified source message follow that message (using replicated task writes that
  leave other fields alone); unambiguous whole merges carry thread-only
  references.
- Repair leaves a group untouched if members have unavailable or contradictory
  identities, a cached message is missing from the new projection, or the change
  would widen a pending mail mutation, snooze, or Outbox item, resuming when
  affected work settles. Ordinary IMAP accounts keep header-derived threading.

### All Mail, archive, and search completeness

#### Aggregate acquisition and state

The catalog's `\All` (`All Mail`) role is a synced, label-free location bounded
by `FOLDER_SYNC_WINDOW` and `SENT_ROUND_MESSAGES`. Inbox runs first; All Mail
backfills in bounded rounds using the durable watermark, aging unpinned
locations out of the window while search pins and active snoozes keep needed
locations. Cached bodies and message identities are shared across copies.

Schema migration 98 adds device-local `imap_label_snapshots` (keyed by account
and stable message ID). Complete label membership—including empty sets—commits
atomically with location changes, thread assignments, generation updates, and
journals. Unchanged snapshots do not advance generations. Authoritative
`X-GM-LABELS` membership overrides stale physical folder copies for Inbox, Sent,
Trash, Spam, Draft, and user labels while retaining the thread-wide dynamic
label union.

Because label changes need not alter `EXISTS` or `UIDNEXT`, a negotiated All Mail
view sweeps its bounded window every poll (unless `CONDSTORE` proves nothing
changed) while reusing cached bodies.

#### Archive, undo, trash, spam, and snooze return

For messages with authoritative label identities, system actions use only
capability-gated additions/removals of Inbox, Trash, and Spam membership—never
replacing the complete label set, marking `\Deleted`, expunging, or moving to
a synthetic Archive folder.

Each native action locates the message by `X-GM-MSGID`, checks destination and
`UIDVALIDITY` guards (re-locating the destination after adding a label since the
source UID may vanish), and requires read-back confirmation preserving unrelated
labels before committing location changes and label state per message. Unarchive,
Undo, and snooze return add Inbox membership through this same path. Setup
discovery supplies a `labelArchive` runtime hint when `X-GM-EXT-1` and an `\All`
mailbox are present so the mapping screen omits the unused physical Archive
destination (verified server-side before accepting).

#### Server search and partial coverage

Default IMAP search covers All Mail, Archive, Sent, user folders, and label
folders (Inbox first, Trash and Spam excluded unless `in:anywhere` or explicitly
targeted). When `X-GM-EXT-1` and an All Mail view are active, search issues
`X-GM-RAW` as a single escaped quoted string (`in:archive` maps to not-in-Inbox),
evaluating labels, boolean syntax, and attachments server-side while respecting
deadlines, acquisition budgets, and term/query limits. Excess mailbox targets
yield partial results with unsearched-folder counts rather than dropping hits;
All Mail search hits stay pinned across window sweeps and deduplicate by stable
message/conversation identity.

### Native labels, folder trees, and editing

Servers advertising `X-GM-EXT-1` expose user labels in **Manage Labels**
(`LabelModel::ImapNativeLabels`) with create, apply, remove, rename, and delete
actions (`src/labels.ts`, `src/LabelManager.tsx`,
`src-tauri/crates/core/src/provider/imap/provider/{native_labels.rs,mutate.rs}`),
independently of configured keyword/folder storage modes.

- **Label & catalog model:** Existing native user folders become `user` labels
  keeping their exact `folder:` or `lf:` IDs so Split Inboxes and saved
  references remain intact. Display names decode modified UTF-7; protocol
  arguments retain wire encoding without double-escaping. System roles and
  advertised special-use views stay separate and excluded from user-label writes.
- **Capability state (migration 99):** `imap_server_capabilities` persists
  device-local negotiated extension support across restarts and is rechecked on
  every write. Once native semantics are observed, losing `X-GM-EXT-1` disables
  label writes rather than falling back to deleting folder copies.
- **Creation:** Accepts full label paths (including nested and non-ASCII names)
  without prepending a container. Reuses an exact selectable match if present or
  sends one quoted modified-UTF-7 `CREATE`, publishing only after a fresh `LIST`
  confirms a selectable user label.
- **Membership writes:** Mutations resolve an exact catalog label and message
  `X-GM-MSGID`, select an independent source (usually All Mail) under
  `UIDVALIDITY` guard when removing, send only `+X-GM-LABELS` / `-X-GM-LABELS`,
  and verify read-back before committing.
- **Quoted-name edge case & recency limit:** Native `LIST` parsing decodes
  quoted-string escapes once and preserves literals verbatim (correcting an
  earlier bug that retained escapes on labels containing quotes/backslashes).
  Separately, the UI label recency map enforces `MAX_LABEL_ID_LENGTH = 200`
  (`src/settings.ts`), which can discard recency history for very long encoded
  IMAP IDs without affecting identity or rules.

#### Editing label hierarchies

Migration 114 adds `imap_label_bindings` and `imap_label_edits`
(`src-tauri/crates/core/src/db/imap/label_edits.rs`, `label_replica.rs`), and
settings transfer v5 carries `TransferAccount::imap_label_bindings` and
`TransferSplitInbox::label_bindings` (`src-tauri/crates/core/src/transfer.rs`).

- **Renaming a Gmail label or parent:** Sends one IMAP `RENAME`, records every
  visible selectable descendant, confirms every destination via `LIST`, and
  publishes verified paths in one transaction. Split Inboxes and pending label
  actions keep their logical label IDs; cached locations and search pins move
  when `UIDVALIDITY` is unchanged. Missing children block the edit, and lost
  acknowledgements/partial renames keep verified bindings while leaving vanished
  IDs available for explicit relinking.
- **Deleting a Gmail label or parent:** Sends one `DELETE` for the selected
  label, verifies the parent vanished as a selectable label while preserving
  messages and nested children in place with their original IDs, and retires the
  deleted ID so a new label at the same path gets a fresh ID while Split Inboxes
  stay preserved for relinking.
- **Plain IMAP folder trees:** Share the same journal and ID bindings to rename
  physical folder trees (carrying cached UIDs when `UIDVALIDITY` matches).
  Physical folder deletion stays limited to individual leaf folders and requires
  live proof of a surviving copy for every message and the folder's full UID set.

#### Cross-device edits

IMAP structural edits use the
[account-scoped device authority contract](replicated-sync-design.md#device-authority-for-external-operations).

- ThreeStrands prefers an active device that introduced the account to
  Replicated Sync as its initial editing device; all active devices must
  acknowledge the assignment before rename or delete is permitted. Older clients
  must update and sync before structural edits unlock.
- On the current editor, open **Settings → Mail Accounts**, open the account's
  **More actions** menu, and choose **IMAP Editing Device…**
  (`src/AccountsSettings.tsx`, `src/ImapLabelEditorSettings.tsx`) to hand
  editing authority to another enrolled desktop device. Unfinished edits block
  handoff until reconciled; transfer editing before removing that device from
  Replicated Sync.
- Verified bindings and retired IDs replicate in the encrypted Mail Account
  record. Each IMAP peer verifies the live path and `UIDVALIDITY` on its own
  connection before attaching the ID, parking queued label actions while a
  binding is unverified and keeping provider-specific Split Inbox selections
  local when a peer uses another provider.

#### Keyword edits

Keyword apply and remove (`provider/imap/provider/keyword_labels.rs`) operate on
individual selections only when the selected mailbox advertises permanent
keyword support in `PERMANENTFLAGS` and verify resulting flags by UID.
Account-wide keyword rename and removal remain unimplemented (tracked in
[IMAP next](imap-next.md)) because they require a resumable scan across every
applicable mailbox, including mail outside the local sync window.

### Gmail-to-IMAP conversion

**Settings → Mail Accounts → Switch to Gmail via IMAP…**
(`src/SwitchGmailToImap.tsx`) converts an existing Gmail API account in place per
device while keeping Calendar authorization independent. It validates both IMAP
and SMTP connections, reviews label-based Split Inboxes (letting the user map
any unmatched rule), and preserves task IDs, goal IDs, account preferences,
sender rules, signature defaults, and cached sending addresses. A native Gmail
ID reservation reconnects mail-linked tasks as mail arrives, and opening an
older task conversation can recover it by native ID outside the usual sync
window.

Each enrolled device can switch independently while staying in Replicated Sync,
keeping the installed provider and confirmed label bindings local. Conversion
rebuilds the local mail cache and clears drafts, Outbox items, and pending mail
writes on that device; it cancels unsent schedules owned by that installation
while preserving other devices' reports and delivery authority. A fuller
resumable conversion that preserves drafts, Outbox items, delivery receipts,
and device-local reader state remains open in [IMAP next](imap-next.md).

## Settings transfer and replicated sync

- **Export:** an IMAP account is exported with `provider: "imap"` and its
  non-secret server settings (including `attachment_download_mode`, identities,
  Archive choice, `label_storage`, and `imap_label_bindings`). Passwords are
  never exported. Importing an IMAP account on another device marks it
  `needs_reauth` until the password is entered.
- **Format version:** IMAP support bumped `transfer.rs` `VERSION` to 4 (the
  format version is 5 today). Versions 1–3 must still import, with regression
  tests for exports produced by preceding schemas, as `AGENTS.md` requires.
- **Replicated sync:** the mail-account entity carries the same non-secret
  settings.
- **Per-device accounts (0.116.0):** whether an account is set up on a device
  is device-local (`accounts.on_this_device`) and never synced or exported. An
  account another device syncs in arrives as "available" instead of
  `needs_reauth`. Settings lists it under "On Your Other Devices" with
  **Set Up Here**, and it stays out of the switcher, mail views, and startup
  registry until then. A local disconnect on a sync-enrolled device moves the
  account back to "available". Settings import lets the user untick accounts,
  and unticked ones import as "available". Import never disconnects an account
  that is already set up.

## Testing

- **Unit & scripted-server tests** (~850 test functions under
  `src-tauri/crates/core/src/provider/imap/`) run against a scripted fake
  `ImapSession` across a matrix of server capabilities: IMAP4rev1 only; plus
  `CONDSTORE`; plus `LIST-STATUS`; plus `QRESYNC`; plus `MOVE`/`UIDPLUS`;
  without special-use attributes; without custom keywords; and the exact
  primary-account profile captured in [The primary account](#the-primary-account).
  Coverage includes:
  - `UIDVALIDITY` resets (keeping cached bodies);
  - external moves, flag changes, and expunges;
  - duplicate/missing Message-IDs, thread merges, and alias resolution;
  - `TRYCREATE`, `AUTHENTICATIONFAILED`, `OVERQUOTA`, and sticky `LIST-STATUS`
    refusals;
  - `IDLE` disconnects and renewals;
  - `BODYSTRUCTURE` lazy attachment downloads, batched ingestion with UID
    fallback, S/MIME `BODY.PEEK[]` fallback, and Mail Trust partial guards;
  - pure-arrival fast path, `BackfillUidCache`, single-RTT Gmail identity,
    compact UID ranges, and single-`EXAMINE` acquisition;
  - multi-folder deduplication, `\Noselect` containers, label-folder mode,
    keyword mode, native Gmail labels, hierarchy edits, and cross-device edit
    authority;
  - initial sync window boundaries, sending identities, and sender-domain
    Message-ID generation.
- **Integration tests:** Dovecot in Docker (`docker/dovecot-test/`), with
  extensions removed through `imap_capability`, plus `smtp-sink.py`. They live
  in a separate cargo test target gated by `THREESTRANDS_IMAP_IT=1` (run
  manually/locally; not yet in GitHub Actions CI — tracked in
  [IMAP next](imap-next.md)).
- **Security-negative tests:** same MIME normalize/sanitize/proxy boundary;
  passwords never appear in logs, errors, or exports; missing STARTTLS fails;
  certificate mismatch fails; untrusted certificate fails until pinned, pinned
  connects, and changed certificate on a pinned host fails; autodiscovery never
  contacts a host over plain HTTP.
- **Settings transfer:** regression tests for importing older export schemas
  and round-tripping the identity list, Archive choice, `label_storage`,
  `attachment_download_mode`, and label bindings.
- **Frontend & end-to-end:** component tests in
  `src/ImapAccountSetup.test.tsx`, `src/ImapServerSettings.test.tsx`,
  `src/ImapAttachmentSettings.test.tsx`, `src/ImapSendingSettings.test.tsx`,
  `src/ImapLabelEditorSettings.test.tsx`, and `src/SwitchGmailToImap.test.tsx`.
  `pnpm test:e2e` (`tests/e2e/mail-accounts.spec.ts`) covers switching to IMAP
  and opening Sending Addresses and Signature Defaults.
