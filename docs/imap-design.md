# IMAP/SMTP provider design

For the essential Gmail-fallback work, safe connection conversion, and remaining
functional gaps, see [IMAP parity and Gmail fallback](imap-parity-plan.md). For
the current assessment of IMAP completeness, strengths, and remaining gaps, see
[IMAP next](imap-next.md).

For Gmail's advertised extensions (`X-GM-EXT-1`), All Mail acquisition,
label-based archive, `X-GM-RAW` search, identity/thread mappings, legacy thread
repair, and native label/folder hierarchy edits, see
[Gmail IMAP extensions](imap-gmail-extensions.md). Those sections supersede the
historical All Mail and read-only folder descriptions in the original 2026-10-08
design below.

Status: Phases 1–6 and core Phase 7 hardening (IDLE, connection limits,
`CONDSTORE` incremental flag sync, Gmail extensions, All Mail, label/folder
management, Sent-copy delivery verification, and per-device Gmail-to-IMAP
conversion) are implemented. Remaining optional protocol extensions
(`QRESYNC`/`VANISHED`, live `OBJECTID` `EMAILID`/`THREADID`, `UTF8=ACCEPT`,
`LIST-STATUS`, `ESEARCH`, `ID`), full DNS SRV autodiscovery, account-wide
keyword rename/removal, and scale benchmarks are tracked in [IMAP parity and
Gmail fallback](imap-parity-plan.md) and [IMAP next](imap-next.md).

This is the design note `PLAN.MD` asks for before IMAP/SMTP work starts
("after its folder and threading behavior is designed"). IMAP now
comes before Microsoft 365. Microsoft 365 needs an Entra app registration, and
the primary user's mail is not on Microsoft 365. It is on Proton Mail, reached
through Proton Mail Bridge, which runs a local IMAP/SMTP server on the user's
machine. See [The primary account](#the-primary-account) for what that server
advertises and how it changes the design.

## Strengths

An IMAP/SMTP account in ThreeStrands gets the same local-first workflow as a
Gmail account, directly from the user's own mail server: no project-operated
backend, no OAuth requirement, and no plaintext fallback.
[IMAP next](imap-next.md) records the code evidence for each item and the
remaining gaps.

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
  pinning (`smtp.rs`). Passwords live in the OS keychain (`credentials.rs`).
- **Polite, bounded, resumable sync.** At most two connections per account
  (one `IDLE`, one command), `IDLE` renewed every 25 minutes with exponential
  reconnect backoff from 15 seconds to five minutes, INBOX-first scheduling,
  bounded windows (INBOX up to 5,000 messages, Sent 5,000, other folders
  2,000), and `CONDSTORE` incremental flag sync (`ENABLE CONDSTORE`,
  `HIGHESTMODSEQ` gating, `CHANGEDSINCE`) with a periodic full sweep. Each
  sync round commits atomically through a
  durable per-mailbox journal, and bodies are fetched once per stable message
  ID with `BODY.PEEK[]` only and cached across `UIDVALIDITY` resets.
- **Safe writes and honest delivery.** Reading never sets `\Seen`. Writes check
  `PERMANENTFLAGS` and verify the result; `MOVE` and `UIDPLUS` (`COPYUID`,
  `APPENDUID`, targeted `UID EXPUNGE`) are used when advertised, and the
  fallback never issues a destructive `EXPUNGE`. `COPY` is preceded by a
  durable copy intent; sends are classified as Accepted, NotDelivered, or
  Unknown, an uncertain SMTP outcome is never resent automatically, and the
  Sent copy is verified when the server keeps one.
- **A complete mail workflow, not just reading.** Archive, trash, spam, read,
  star and move; user labels as IMAP keywords, label folders, or native Gmail
  labels (including creation, hierarchy edits, and cross-device editing
  authority); server drafts; identities, default From and Reply-To; snoozes;
  scheduled send; server search with `X-GM-RAW` or standard `SEARCH` and local
  fallback for unsupported terms; settings transfer and replicated sync; and
  per-device **Switch to Gmail via IMAP…** conversion.
- **The same trust boundary as Gmail.** IMAP mail passes through the same MIME
  normalization, sanitizer, and remote-image proxy as Gmail mail.
  Autodiscovery is HTTPS-only and SSRF-filtered, and mailbox names, IDs,
  flags, message sizes, and counts are all bounded (`policy.rs`).
- **Tested at every layer.** Over 800 test functions under
  `src-tauri/crates/core/src/provider/imap/`, including a scripted-server
  capability matrix (plain IMAP4rev1, plus `CONDSTORE`, plus `QRESYNC`, plus
  `MOVE`/`UIDPLUS`, no special-use attributes, no custom keywords), a
  capability-masked Dovecot integration harness (`docker/dovecot-test/`,
  `scripts/dovecot-test-server.sh`), and security-negative tests for TLS,
  certificate pinning, password leakage, and autodiscovery.

## Decisions already made

| Question | Decision |
| --- | --- |
| Which servers | Any standards-compliant IMAP server, whose extension support isn't known in advance. That includes ISP and hosting servers and local bridges such as Proton Mail Bridge, which the primary user runs. The design has to work on a plain IMAP4rev1 server and use newer extensions when a server advertises them. IMAP capabilities drive sync. Outgoing S/MIME signing has a separate SMTP compatibility check (see Sending). |
| Authentication | Password or app password only in v1, stored in the OS keychain, TLS required. OAuth2 (XOAUTH2/OAUTHBEARER) can be added later inside the same credential envelope. |
| Labels | System states use folders. Archive, Trash, Spam and Sent map to special-use folders. The user's existing folders appear as locations and have their own management controls. ThreeStrands user labels are stored one of two ways, set per account: as IMAP keywords when `PERMANENTFLAGS` includes `\*`, or as **label folders**, copies in children of a container mailbox the user picks at setup. The primary account uses label folders (decided 2026-10-08). See [User labels](#user-labels). |
| Calendar and contacts | Mail first. IMAP v1 covers mail and server search. CalDAV/CardDAV is a later step that needs a calendar provider interface. A Google Calendar connection still works alongside an IMAP mail account. |

## Guiding rules

1. **Act on capabilities, never on hostnames.** Behaviour is chosen from the
   server's `CAPABILITY` response, `PERMANENTFLAGS` and `LIST` attributes, never
   from the server's hostname or brand. This is the same rule as the
   email-rendering policy in `AGENTS.md`. Matching mailbox names such as
   "Sent Items" is allowed only as a fallback when `LIST` returns no
   special-use attributes, and the user can always override the result.
2. **The sync engine and UI stay provider-neutral.** The IMAP provider
   implements the existing `MailSync`/`MailFetch`/`MailMutate`/`MailSend`
   traits. It produces `RawMessage` envelopes with the same system label names
   the rest of the app already understands (`INBOX`, `UNREAD`, `STARRED`,
   `SENT`, `SPAM`, `TRASH`). Database, triage and rendering code do not branch
   on the provider.
3. **Never cause side effects by reading.** Every body fetch uses
   `BODY.PEEK[...]`, so opening or syncing a message never sets `\Seen` on the
   server.
4. **When unsure, do nothing destructive.** No `EXPUNGE` without `UIDPLUS`.
   No automatic resend after an uncertain SMTP result. Threads are never merged
   on subject alone.
5. **Same trust boundary.** IMAP mail goes through `crates/mail-mime/src/mime.rs`
   normalization, the sanitizer and the remote-image proxy exactly like Gmail
   mail. No IMAP content takes any other path to the renderer.

## Recommended stack

| Concern | Recommendation | Why |
| --- | --- | --- |
| IMAP client | [`async-imap`](https://crates.io/crates/async-imap) 0.12 with `default-features = false, features = ["runtime-tokio"]`, behind an internal `ImapSession` trait | It is actively maintained (0.12.0 released 2026-09-30) and widely used: Delta Chat runs it against every kind of server. It has calls for everything the primary account offers: `idle()`, `uid_mv`, `uid_expunge`, `append`, `id()`, plus `select_condstore` for later. It wraps any `AsyncRead + AsyncWrite` stream, so STARTTLS and certificate pinning stay in our own rustls code. Its default runtime is async-std, so the feature flags matter. |
| IMAP fallback | [`imap-codec`](https://crates.io/crates/imap-codec) 1.0 / [`imap-next`](https://crates.io/crates/imap-next) | The most complete typed model of the protocol, including `CONDSTORE`/`QRESYNC`/`VANISHED`. `imap-next` is low-level, so we would write the command flow ourselves. It's the replacement if `async-imap` turns out to be inadequate. The `ImapSession` trait keeps that swap local. |
| SMTP | [`mail-send`](https://crates.io/crates/mail-send) 0.6.2 (Stalwart Labs; pinned `=0.6.2`, `default-features = false`) | **Supersedes the earlier `lettre` choice.** `lettre` cannot take our custom pinning `ServerCertVerifier` (it only offers a root-store route), which would force a second TLS trust path to reconcile with IMAP's. `mail-send` exposes its `tls_connector` field publicly, so we inject the SAME ring-backed rustls `ClientConfig` + `PinnedCertVerifier` the IMAP side uses, for both implicit TLS and STARTTLS, and a wrong pin fails in the handshake before any AUTH. It pulls no second rustls, no aws-lc and no second mail-builder. We drive the submission phases with its low-level API (`mail_from`/`rcpt_to`/`cmd`/`read`) rather than its one-shot `send()`, which merges the body write and the final reply and so cannot distinguish definite non-delivery from an unknown result — see [Sending](#sending). We validate envelope addresses and frame the body ourselves (mail-send does neither safely). |
| MIME | `mail-parser` / `mail-builder` (already dependencies) | Reuse. Raw `BODY.PEEK[]` bytes are parsed into `RawMessage`. |
| TLS | rustls 0.23 with the `ring` provider (already a dependency), with certificates always verified | The same stack `reqwest` already uses. A certificate that doesn't chain to a trusted root is accepted only if it matches the certificate the user pinned at setup (see [Account setup](#account-setup)). On IMAP AND SMTP alike it's the custom `PinnedCertVerifier` comparing the SHA-256 fingerprint, injected into mail-send's `tls_connector`. Verification is never switched off. |
| DNS SRV *(deferred)* | `hickory-resolver` | Only needed when RFC 6186 SRV autodiscovery is added (not in `Cargo.toml` yet). |

Avoid the blocking [`imap`](https://crates.io/crates/imap) crate (2.4.1, last
released Feb 2025; 3.0 has stayed in alpha) and
[`imap-client`](https://crates.io/crates/imap-client) (0.3, a small user
base). `imap-client` also discards `COPYUID` on move and creates its own TLS
connection, which gets in the way of pinning.

**Known `async-imap` gaps, and the plan for each:**
- `uid_mv` and `append` return `()`, so the `COPYUID`/`APPENDUID` response
  codes are thrown away. Send those commands through `run_command` and read the
  tagged response code, which `imap-proto` already parses as `CopyUid`/`AppendUid`.
  If that turns out to be awkward, fall back to finding the message by its
  Message-ID on the next sync. That fallback already exists for servers without
  `UIDPLUS`, and it's cheap on a local server.
- `QRESYNC` and `VANISHED` aren't wrapped. Enabling `QRESYNC` turns every
  later `EXPUNGE` response on that connection into `VANISHED`, which
  `async-imap` doesn't parse for its expunge calls. Sync finds deletions with a
  window-bounded `UID SEARCH` instead (see "Incremental sync for one mailbox").

**Spike before committing (about a day).** Run it against the primary account's
profile first (a Dovecot container restricted to
`IMAP4rev1 IDLE MOVE UIDPLUS UNSELECT ID`, a self-signed certificate, and no
custom keywords), then against Bridge itself. Check that:
- STARTTLS works on a non-standard port over a stream we upgrade ourselves,
  with a fingerprint-pinning `ServerCertVerifier`;
- `mail-send` with our pinned `tls_connector` (NOT its root-store route)
  connects to a self-signed SMTP server whose certificate names the host only
  in its CN, or only in an IP SAN, for `127.0.0.1`. (Confirmed by the Phase 4
  spike, 14/15 checks; the SMTP row now reflects this decision.)
- `IDLE` survives the 25-minute re-issue and reconnects cleanly after the
  server drops the connection;
- `UID MOVE` and `APPEND` sent through `run_command` return `COPYUID` and
  `APPENDUID`;
- `UID STORE` of a flag that isn't in `PERMANENTFLAGS` is detected rather than
  silently ignored.

Anything that fails decides between the raw-command route and moving to
`imap-next`.

## Server capabilities

Every extension below is optional. Extensions marked *(deferred)* are not yet
wired in `src-tauri/crates/core/src/provider/imap/` and currently always use the
fallback column. Each row says what the provider does when supported and what
it falls back to when absent.

| Extension | When present | When absent |
| --- | --- | --- |
| `IDLE` (RFC 2177) | One connection idles on INBOX. IDLE is re-issued every 25 minutes. | Poll INBOX on the existing schedule. |
| `CONDSTORE` (RFC 7162) | `ENABLE CONDSTORE`, then skip a mailbox whose `UIDVALIDITY`, `EXISTS`, `UIDNEXT` and `HIGHESTMODSEQ` are unchanged, and fetch only `CHANGEDSINCE` flags otherwise. A full flag sweep still runs every 15 minutes. | Re-fetch `FLAGS` over the sync window: INBOX every poll, a label view such as All Mail every 5 minutes, other folders when their counters move or every 15 minutes. |
| `QRESYNC` (RFC 7162) *(not used)* | Treated as `CONDSTORE`. | Find deletions by searching the newest window by sequence number and checking retained UIDs below it. |
| `MOVE` (RFC 6851) | Moves are atomic. | `COPY` + `\Deleted` + `UID EXPUNGE`, which needs `UIDPLUS`. |
| `UIDPLUS` (RFC 4315) | New UIDs come back from `COPYUID`/`APPENDUID`. Targeted `UID EXPUNGE`. | No expunge. The source copy is only marked `\Deleted`, because a plain `EXPUNGE` would also remove other clients' deleted mail. The new location is found on the next sync. |
| `SPECIAL-USE` (RFC 6154) | `\Sent`, `\Archive`, `\Junk`, `\Trash`, `\Drafts`, `\All`, `\Flagged` come from `LIST`. | Special-use attributes are still read from a plain `LIST` when present; some servers return them without advertising the extension. Only when none come back are common mailbox names matched, and the user confirms the result at account setup. |
| `OBJECTID` (RFC 8474) *(deferred on live wire)* | Resolver reserves the `objectid-emailid` namespace; live `EMAILID`/`THREADID` wire acquisition is deferred. | IDs are derived locally (or via `X-GM-MSGID`/`X-GM-THRID` when `X-GM-EXT-1` is advertised). |
| `ESEARCH` (RFC 4731) *(deferred)* | Planned: compact search result sets. | Plain `SEARCH` results. |
| `LIST-STATUS` (RFC 5819) *(deferred)* | Planned: one round trip for every mailbox's counters. | One `STATUS` command per mailbox. |
| `ENABLE` (RFC 5161) | Sends `ENABLE CONDSTORE` once, before the first `EXAMINE`, when `CONDSTORE` is advertised, so servers that only report `HIGHESTMODSEQ` to CONDSTORE-aware clients do so. A refusal only costs the fast path. | Mailboxes are examined without `ENABLE`; `CONDSTORE` gating falls back to a reported `HIGHESTMODSEQ` if the server supplies one. |
| `UTF8=ACCEPT` (RFC 6855), `ID` (RFC 2971) *(deferred)* | Planned: turn on when offered / send `ID`. | Mailbox names are decoded from modified UTF-7. |

The **minimum requirement** is IMAP4rev1 over implicit TLS (usually port 993)
or STARTTLS (usually port 143, but any port the user configures, such as
Bridge's 1143). If a server set up for STARTTLS doesn't offer it, connecting
fails. There is no plaintext fallback, which closes off attacks that
strip STARTTLS.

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

What this means for the design. Everything below follows from capabilities and
`LIST` attributes, so none of it needs code that checks for Bridge:

| Observation | Consequence |
| --- | --- |
| No `CONDSTORE` or `QRESYNC` | Every poll uses the "neither" sync path: re-fetch `FLAGS` over the sync window and compare the window's UIDs with local UIDs to find deletions. This is the daily path, not a fallback, so the lowest capability tier gets the most test coverage. On a loopback server these round trips are cheap. |
| `IDLE` | New INBOX mail arrives without polling. |
| `MOVE` + `UIDPLUS` | Moves are atomic and return new UIDs through `COPYUID`. Archive, trash and spam don't wait for the next sync to learn where messages went. |
| `SPECIAL-USE` not advertised, but plain `LIST` returns `\Sent`, `\Drafts`, `\Trash`, `\Junk`, `\Archive`, `\All` and `\Flagged` | Always send a plain `LIST` (`RETURN (SPECIAL-USE)` needs `LIST-EXTENDED`, which isn't advertised) and trust the attributes it returns. Every system mailbox is mapped from attributes, so no name matching is needed and setup has nothing to confirm. An Archive mailbox already exists, so creating one isn't needed here. |
| `\Noselect` containers (`Folders`, `Labels`) | Mailboxes with `\Noselect` aren't locations and never become `folder:` labels. Only their selectable children do. |
| `\All` (`All Mail`) and `\Flagged` (`Starred`) | `\Flagged` is skipped as an aggregate view; `\All` is synced in bounded rounds when present without generating a `folder:` label (see [Gmail IMAP extensions](imap-gmail-extensions.md#all-mail-archive-and-search-completeness)). |
| No `LIST-STATUS` | Counters come from one `STATUS` per synced mailbox. |
| No `OBJECTID` | Message and thread IDs are derived locally (below). |
| No `ENABLE` / `UTF8=ACCEPT` | Mailbox names are decoded from modified UTF-7. |
| Self-signed certificate for `127.0.0.1` | Strict verification fails. Setup needs the fingerprint-pinning path (see [Account setup](#account-setup)). |
| `PERMANENTFLAGS` has no `\*` | Custom keywords can't be stored, so ThreeStrands user labels can't be keywords on this account. The account uses label folders instead (see [User labels](#user-labels)). |
| `PERMANENTFLAGS` has no `\Answered`, `\Draft`, `$Junk` or `$NotJunk` | Only flags listed in `PERMANENTFLAGS` (or any keyword when `\*` is present) are ever stored. The spam action skips the `$Junk`/`$NotJunk` hint here, and moving to `\Junk` is enough. Replies don't set `\Answered`. |
| `$Forwarded` is permanent | Forwarding can set `$Forwarded`. It's a standard keyword and needs no custom-keyword support. |
| A local server on a non-standard port | Autodiscovery from the email domain finds Proton's public hosts, not the local server. Manual setup has to be a normal path, not a hidden one. |

User folders and labels will appear as children of the `Folders` and `Labels`
containers once some exist.
Proton labels are many-to-many, so a labelled message shows up both in its
folder and under `Labels/…`. Because of the multi-location model, that needs no
special case. ThreeStrands writes its own labels the same way, with `Labels`
as the account's label container (see [User labels](#user-labels)).

## Data model

### Message identity

See [Gmail IMAP extensions](imap-gmail-extensions.md#message-and-thread-identity-mappings)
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
- **Location table** (the provider's own state; see below):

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
returned by LIST, matching the existing persisted state. Commands quote those
names without encoding them again. Newly typed label names are encoded once
before creating their mailbox; label display names are decoded separately.
This preserves existing mailbox coordinates, settings and label associations.

Before COPY, `imap_copy_intents` durably records the account, message,
destination and normal sync identity. The intent remains until the destination
location is saved. After a lost reply or restart, retry scans the destination's
identity headers in bounded PEEK batches before copying again. Servers that omit
COPYUID use the same reconciliation before reporting success. This recovery
state is local to the provider and excluded from settings transfer.

**Seam change:** the IMAP provider needs persistent state that can't fit in
the opaque `SyncCursor`: the UID-to-ID map and each mailbox's counters. It gets
a narrow `ImapStateStore` handle onto these tables when it is constructed. The
cursor itself stays small, holding only a sync generation number. The Gmail
provider is unaffected.

Mailbox write capabilities remain unknown until a writable `SELECT` supplies
`PERMANENTFLAGS`. Read-only discovery uses `EXAMINE` for counters and preserves
any known write capabilities; its read-only permissions never replace them
(baked into baseline `INITIAL_SCHEMA` v74 in `schema.rs`).
This provider-internal metadata is not part of settings transfer.

### Threading

Most ISP servers don't return `THREADID` (for Gmail `X-GM-THRID` bindings and
repair, see [Gmail IMAP extensions](imap-gmail-extensions.md)), so local
threading (`provider/imap/threading.rs`) is the path for ordinary IMAP:

- Threads are grouped by message references. Each message's normalized
  `Message-ID`, `In-Reply-To` and `References` are combined per account, and
  messages that point at each other share a thread. This is the reference
  part of the JWZ threading algorithm, without its subject grouping.
- **There is no subject-based merging.** Merging on subject joins unrelated
  "Invoice" or "Re: hello" threads. A thread that is wrongly left split is
  harmless; a wrong merge is not.
- A provider thread ID is fixed when created: `imap:t:<SHA256>` (plus
  `imap:gmail-thread:<SHA256>` or raw Gmail hex IDs on converted Gmail
  accounts); `db/threads.rs::local_thread_id` adds the `<account>:` prefix.
- **Merges:** a late message can link two existing threads. When that
  happens, the older thread's ID survives and the other thread's messages are
  re-pointed to it. An `imap_thread_aliases(account_id, old_id, new_id)` row
  lets tasks, triage events and replicated-sync references that hold the old ID
  resolve to the new one. Both IDs are reported as changed so the sync engine
  re-ingests them.
- When the server returns `X-GM-THRID` (or future `THREADID`), it is used and
  header merging is bypassed for those bindings.

`ProviderCapabilities` gains a flag `provided_threads: bool`, as already
anticipated in `provider.rs`. It is false for local threading.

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
| Message is in user folder `Clients/Acme` | `folder:Clients/Acme`, a new `kind: "folder"` label |

A message stored only in the Archive mailbox therefore has no `INBOX` label.
The existing rule "archived = no INBOX" in `db.rs` works without changes.

**Aggregate mailboxes:** `\Flagged` (`Starred`) is skipped so starred messages
do not acquire a `folder:` label (status comes from `\Flagged`). When an `\All`
(`All Mail`) mailbox is present, it is synced in bounded rounds without
generating a `folder:` label (see [Gmail IMAP extensions](imap-gmail-extensions.md#all-mail-archive-and-search-completeness)).

**`\Noselect` mailboxes** are containers in the hierarchy. They hold no
messages, aren't synced and don't produce labels.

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
`X-GM-EXT-1` is negotiated (see [Gmail IMAP extensions](imap-gmail-extensions.md#native-labels-folder-trees-and-editing)):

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
- **Creating, renaming and deleting labels:** `CREATE`, `RENAME` and `DELETE`
  on the container's children. Deleting a label deletes only that label
  mailbox.
- **System actions don't touch label copies.** Archive, trash, spam and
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
    timelines and Keep in Touch see the same depth of history on both
    providers. This is an acquisition bound: already acquired messages remain
    tracked after newer mail pushes them beyond the window. Sweeps refresh
    flags for those retained UIDs until the server expunges them.
  - **Archive and user folders, including label folders:** headers for the
    newest 2,000 messages in each, with bodies fetched when a message is
    opened.
  - **Junk and Trash:** headers inside the same per-folder limit.
  - **Older mail** is reached through server search, as with Gmail today.

  There is no age cutoff. All of these limits go in one policy module,
  following the pattern of `emailRenderingPolicy.ts`, with tests just below, at
  and just above each limit.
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

  S/MIME containers (`multipart/signed`, `multipart/encrypted`,
  `application/pkcs7-mime`, `application/x-pkcs7-mime`) and messages with
  missing or unusable `BODYSTRUCTURE` unconditionally fall back to bounded
  `BODY.PEEK[]` (up to 64 MiB). Oversize raw responses are never cached
  truncated. Every partial message is assembled into `RawMessage` and flows
  through the same `crates/mail-mime` normalization, sanitizer, and
  remote-image proxy pipeline. Automatic Mail Trust verification skips
  fetching full raw bytes for partial IMAP messages (explicit checks still
  run).
  Cached attachment downloads preserve transfer-decoded bytes, including
  text files in their original charset and attached emails. Only display
  bodies and encoded display headers are converted to Unicode.

### Incremental sync for one mailbox

```text
SELECT/EXAMINE mailbox
  ├─ UIDVALIDITY changed? → drop that mailbox's locations, resync only it
  ├─ CONDSTORE: EXISTS, UIDNEXT, HIGHESTMODSEQ unchanged → nothing to do
  │             only HIGHESTMODSEQ moved → UID FETCH lo:hi (FLAGS) (CHANGEDSINCE modseq)
  │             counters moved → window search below, plus CHANGEDSINCE flags
  │             every 15 minutes → full flag sweep, as in "neither"
  └─ neither:   UID SEARCH <exists-window+1>:*        the newest window's UIDs
                UID SEARCH UID <retained below it>    retained locations still present
                UID FETCH <window> (FLAGS)            flag changes
                new UIDs → identity pass               new mail
```

`UID SEARCH ALL` is never sent: sequence numbers ascend with UID, so the
newest window is a sequence range, and a 200,000-message All Mail costs a
search over its window, not its archive. The `HIGHESTMODSEQ` from `EXAMINE`
is stored with its `UIDVALIDITY` in the same transaction as the round, so any
change made during the round has a higher modseq and is seen next time.

A `UIDVALIDITY` reset (a local bridge does this when it rebuilds its cache)
throws away locations, not bodies. The body cache is keyed by the stable message
ID, so a resync re-reads headers and flags but doesn't download every message
again. Raw RFC 5322 bodies and their fetch timestamps live in a separate
device-local SQLite cache. The primary database keeps the message identities,
locations, and normalized mail used by the reader and local search. New primary
backups exclude the raw cache, which IMAP can rebuild after recovery.

New, changed and deleted locations are mapped to message IDs and then to
thread IDs. These go back to the existing engine as `SyncBatch.changed_threads`.
`fetch_thread` builds the thread from the location table and the body cache.

Full recovery lists INBOX, then consumes an incremental pass. The IMAP
baseline re-journals every durable hot thread outside that INBOX snapshot and
returns the generation before the replay. This includes earlier Sent chunks,
retired aliases and threads with no remaining locations, so interrupted
baselines and journal pruning cannot hide acquired mail, merges or deletions.
Ordinary polls do not replay unchanged threads.

Folder scheduling uses a durable logical attempt order, including failed
attempts, so one failing folder cannot monopolize the budget. Successful visits
remain separate coverage stamps. Coverage includes INBOX and the real mailboxes
allowed by the sync cap, across polls; capped-out folders do not hold it open.
An emptied hot thread's expiry is journaled and acknowledged atomically once
per empty period. The original grace marker remains available after restart,
and regaining a location resets both the marker and its acknowledgment.

**What triggers a sync:** IDLE, periodic polling, focus catch-up, and
manual refresh request an Inbox check. Requests for the same account join a
check in progress. Each account publishes its Inbox changes as soon as its
check finishes. IMAP reconciles Inbox flags and deletions during this check.

Folder maintenance starts after the first Inbox result. It runs every 30
seconds while the window is focused and every two minutes when it is in the
background. Explicit refresh also requests a folder visit. At most
two accounts run folder batches at once. Each batch visits a bounded set of
folders and releases its command connection if an Inbox check arrives or the
batch reaches its deadline. A completed mailbox round keeps its locations and
history watermark. Its journal remains available until the app imports the
changes and advances the shared cursor. Folder checks use EXAMINE counters
and periodic sweeps to catch flag changes that leave the counters unchanged.

The app watches INBOX on a dedicated, read-only EXAMINE connection when the
server advertises IDLE after login. Notifications request an Inbox check after
a one-second debounce. The listener sends DONE and renews IDLE at an absolute
25-minute deadline, even when keepalives arrive. Setup and DONE handshakes
have 30-second timeouts. Disconnects retry with exponential backoff from 15
seconds up to five minutes. Polling remains available throughout. Removing an
account cancels the listener and releases its connection slot.

Inbox polling runs every 30 seconds while the main window is focused. When the
window is in the background, successful polls back off up to five minutes.
Pending outgoing changes keep the existing 15-second floor, and failures
retain their retry backoff.

**Connections:** at most two per account, one idling and one for commands,
with commands run one at a time. ISP servers often cap connections per user
across all of that user's devices. Dovecot's default is 10.

**Errors** are mapped onto `ProviderError` using RFC 5530 response codes:
- `AUTHENTICATIONFAILED` → `ReauthenticationRequired`.
- `UNAVAILABLE`, `INUSE` or `LIMIT` (only in the response-code position) →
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
| Archive (remove `INBOX`) | Move the thread's INBOX messages to the Archive mailbox. Sent copies stay in Sent. |
| Move back to inbox (add `INBOX`) | Move the messages from Archive, Trash or Junk back to INBOX. |
| Trash / untrash | Move to `\Trash` / move back to INBOX. |
| Spam / not spam | Move to `\Junk` and set `$Junk`, clearing `$NotJunk`. The reverse moves to INBOX and sets `$NotJunk`. The keywords help server-side spam filters learn. They're set only when `PERMANENTFLAGS` allows them; otherwise the move alone counts. |
| Read / unread | `UID STORE ±FLAGS.SILENT (\Seen)` |
| Star | `±FLAGS.SILENT (\Flagged)` |
| Add or remove a user label | Label-folder mode: copy into, or expunge from, `<container>/<label>` (see [User labels](#user-labels)). Keyword mode verifies `±FLAGS.SILENT (keyword)` on each synced copy. With no usable mode, fail with `InvalidOperation` and a clear message. |
| Move to folder (new action) | Move to the chosen mailbox. |

- **Only permanent flags:** a `STORE` is limited to flags the mailbox's
  `PERMANENTFLAGS` allows. A label change the server can't keep fails with
  `InvalidOperation` instead of appearing to work until the next reselect.
  This includes `\Deleted`: fallback moves and label removals require it,
  verify the STORE, and confirm the targeted UIDs disappeared after expunge.
- **Deleting a label mailbox:** every known message must have another synced
  copy, and the server's UIDVALIDITY and actual UID set must match the local
  locations. Matching message counts alone cannot establish that all mail is
  known. A mismatch refuses deletion until the mailbox is resynced.
- **Idempotent:** each change first checks where the message currently is, so
  retries from the outbox do no harm.
- **New locations:** the new UID is recorded from `COPYUID` when available.
  Otherwise the next sync finds the moved message by its Message-ID.
- **No Archive mailbox** (decided 2026-10-08): the Archive mailbox is chosen
  at setup, on the same mapping screen as the other system mailboxes.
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
  (`correspondence/mime.rs`). That domain is reserved and owned by no one,
  receiving spam filters can see it, and it reveals which client sent the
  message. Gmail sends can switch to the same rule later, since it's harmless
  there too. `find_sent_copy` compares the exact Message-ID value, so it needs
  no change. Content-IDs for inline attachments are internal to one message and
  keep `@threestrands.local`.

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
  on the original message, comparing normalized addresses. If nothing
  matches, the account's first identity is used.
- **"Sent by me":** a message counts as yours for threading, the address book,
  Keep in Touch and `find_sent_copy` when its `From` is any identity on the
  account, not only the login address.
- **Rejection:** if SMTP rejects the sender (for example `553` or `550` on
  `MAIL FROM`), the error names the identity and suggests checking it in
  account settings. Rejection is a permanent failure and is never retried.
- The identity list is non-secret account settings, so it's included in
  settings transfer and replicated sync.

## Server search

Today the user's query is sent to Gmail as typed. IMAP needs the query parsed
first:

- **Parse once into a provider-neutral query** (`SearchQuery` AST): free-text
  terms, `from:`, `to:`, `subject:`, `before:`/`after:`, `is:unread`,
  `is:starred`, `label:`, `in:`, `has:attachment`. Gmail turns the AST back
  into Gmail syntax; IMAP turns it into `UID SEARCH CHARSET UTF-8 …`
  (`TEXT`/`FROM`/`TO`/`SUBJECT`/`SINCE`/`BEFORE`/`UNSEEN`/`FLAGGED`/`KEYWORD`).
- **Unsupported terms:** anything IMAP can't express, such as
  `has:attachment`, is applied to the local results only. The search reports
  the term as filtered locally instead of guessing on the server.
- **Mailboxes searched:** INBOX, Archive, Sent, All Mail (when present), user
  folders, and label folders by default (Trash and Spam excluded unless
  `in:anywhere` or explicitly requested). Results are capped and ingested
  through `search_and_ingest_missing`; see
  [Gmail IMAP extensions](imap-gmail-extensions.md#server-search-and-partial-coverage)
  for `X-GM-RAW` and partial coverage.
- **Speed:** servers without a full-text index scan message bodies, so every
  search has a timeout and partial results are shown.

`server_search: true` for IMAP accounts.

**Renderer decisions** (the pure `provider::imap::search::render_imap`, phase 5
run 1): `to:` renders `(OR OR TO … CC … BCC …)` to match Gmail, where `to:`
includes Cc and Bcc; `before:`/`after:` use `BEFORE`/`SINCE` with fixed English
month abbreviations (`1-Jan-2024`, day unpadded) and are server-timezone,
date-only comparisons of the server's INTERNALDATE (arrival time), not the
`Date:` header; address matching (`from:`, `to:`) is a substring match on the
server, unlike Gmail's. A term the server cannot honestly evaluate — a `Raw`
token (negation, `OR`/`AND`, an unknown operator), a value with CR/LF/NUL, an
over-limit value, or an empty query — SKIPS the whole server search and keeps
local results only; a `Raw` token is never sent as `TEXT`. A term the server
can prove matches nothing (an unknown label, an unknown folder, a label name
that cannot be a keyword atom) reports "no server matches". `in:` and a
folder-mode `label:` restrict which mailboxes are searched; two terms naming
DIFFERENT mailboxes cannot be one server search and are refused rather than
guessing an intersection. `has:attachment` has no server key and is applied to
the fetched results locally. All search numeric limits live in
`provider::imap::policy` (`MAX_SEARCH_*`).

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
   hosts, ports and security settings and confirms or edits them. Manual setup
   (host, port, implicit TLS or STARTTLS) is a first-class choice, not buried,
   because local bridges and self-hosted servers can't be discovered from the
   email domain.
4. **Untrusted certificate:** if the certificate doesn't verify, setup stops
   before `LOGIN`. It shows the certificate's subject, issuer and SHA-256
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
   - The password goes in the keychain as a new
     `StoredCredential::ImapPassword { imap, smtp: Option<…> }` variant.
   - The non-secret server settings go in a new `imap_account_settings` table:
     hosts, ports, security mode, usernames, mailbox overrides,
     the Archive choice, `label_storage` and its container mailbox, the
     identity list, pinned
     certificate fingerprints and `server_saves_sent`.
   - The account row is created with `adopt_mail_account(email,
     MailProviderKind::Imap)`.

These hosts are entered by the user, not taken from message content, so the
`net_safety.rs` SSRF filter doesn't apply. Self-hosted servers on a LAN must
keep working.

### Changes to the step-1 seam

- **`AccountAuth`** gets an `Imap(ImapCredential)` variant.
  `AccountAuth::credential()` currently returns an `OAuthCredential`, so it
  becomes OAuth-only: an `Option`, or a match at its callers. IMAP accounts are
  set up with a "test and save" command, not the interactive browser
  sign-in.
- **`MailProviderKind`** gets an `Imap` variant.
- **`LabelModel`** (`src-tauri/crates/core/src/provider.rs`) has 5 variants (`GmailLabels`,
  `ImapNativeLabels`, `ImapKeywords`, `ImapLabelFolders`, `ImapNoUserLabels`);
  the frontend reads `models::Account.label_model` populated by
  `db/accounts.rs::enrich_label_model`. (`ProviderCapabilities.provided_threads`
  and `label_model` exist on the trait struct for capability parity.)
- **`DeliveryReceipt`** and the delivery state machine get the `Unverifiable`
  outcome described above.

## Settings transfer and replicated sync

- **Export:** an IMAP account is exported with `provider: "imap"` and its
  non-secret server settings. Passwords are never exported. Importing an IMAP
  account on another device marks it `needs_reauth` until the password is
  entered.
- **Format version:** older builds reject `provider: "imap"`, so IMAP support
  bumped `transfer.rs` `VERSION` to 4 (the format version has since moved on;
  it is 5 today). Versions 1–3 must still import, with
  regression tests for exports produced by version 3, as `AGENTS.md`
  requires.
- **Replicated sync:** the mail-account entity carries the same non-secret
  settings.
- **Per-device accounts (0.116.0):** whether an account is set up on a device
  is device-local (`accounts.on_this_device`) and never synced or exported.
  An account another device syncs in arrives as "available" instead of
  `needs_reauth`. Settings lists it under "On Your Other Devices" with
  **Set Up Here**, and it stays out of the switcher, mail views and startup
  registry until then. A local disconnect on a sync-enrolled device moves the
  account back to "available". Settings import lets the user untick accounts,
  and unticked ones import as "available". Import never disconnects an account
  that is already set up.

## Gmail assumptions removed

These were found during the step-1 survey and have become provider-neutral or
capability-driven:

- **Interface text:** setup offers "a Gmail account or any IMAP mail server"
  and the Gmail-only search and apply-failure strings are gone
  (`App.tsx`, `SettingsPanel.tsx`).
- **`labels.ts`:** hides `Label_NN` IDs, no longer assumes the `CATEGORY_*`
  labels exist, and implements the `folder` label kind for each account's
  label model.
- **The split-inbox "label" rule** (`SettingsPanel.tsx`,
  `db/split_inboxes.rs`): split inbox rules match IMAP label folders.
- **The `connect_google` first-run path:** onboarding offers a provider
  choice.

## Testing

- **Unit tests** against a scripted fake `ImapSession`, run across a matrix of
  server capabilities: IMAP4rev1 only; plus `CONDSTORE`; plus `QRESYNC`; plus
  `MOVE`/`UIDPLUS`; without special-use attributes; without custom keywords.
  One profile copies the primary account exactly:
  `IMAP4rev1 IDLE MOVE UIDPLUS UNSELECT ID`, no `CONDSTORE`/`QRESYNC`,
  `SPECIAL-USE` not advertised but attributes returned by plain `LIST`, the
  `LIST` response above, `PERMANENTFLAGS ($Forwarded Forwarded \Deleted
  \Flagged \Seen)` (no custom keywords), and a self-signed certificate. Cases:
  - `UIDVALIDITY` changes;
  - another client moves, flags or expunges a message;
  - duplicate Message-IDs, and a missing Message-ID;
  - thread merges and alias resolution;
  - `TRYCREATE`, `AUTHENTICATIONFAILED` and `OVERQUOTA` responses;
  - the connection drops partway through `IDLE`;
  - a `UIDVALIDITY` reset keeps cached bodies;
  - a message in `INBOX`, an `\All` mailbox and two user folders becomes one
    message with two `folder:` labels and no `\All` label;
  - label-folder mode: adding a label copies into the container and handles
    `TRYCREATE`; removing one expunges only the copy's UIDs and leaves the
    INBOX location alone; a label added by another client is read as `lf:`;
    the container's children are left out of Move-to-folder; label removal is
    refused without `UIDPLUS`;
  - keyword mode is never chosen when `PERMANENTFLAGS` lacks `\*`;
  - `\Noselect` containers produce no labels, and their children do;
  - special-use attributes are honoured when the capability isn't advertised;
  - Archive choice at setup: `\Archive` used without asking, a name match
    preselected, and "Create `Archive`" as the default when nothing matches;
  - initial sync: all of INBOX; Sent stops at 5,000; other folders stop at the
    per-folder header limit (below, at and above each limit);
  - identities: reply identity chosen from `To`, `Cc`, then `Delivered-To`; a
    message from any identity counts as sent by you; a rejected sender is a
    permanent failure;
  - the generated Message-ID uses the domain of the chosen From address.
- **Integration tests:** Dovecot in Docker (`docker/dovecot-test/`), with
  extensions removed through its `imap_capability` setting, plus a custom
  `smtp-sink.py`. They live in a separate cargo test target gated by
  `THREESTRANDS_IMAP_IT=1` (run manually/locally; not part of GitHub Actions CI).
- **Security-negative tests:**
  - IMAP-ingested MIME goes through the same normalize, sanitize and proxy
    path;
  - passwords never appear in logs, errors or exports;
  - a missing STARTTLS fails;
  - a certificate mismatch fails;
  - an untrusted certificate fails until pinned, a pinned certificate
    connects, and a changed certificate on a pinned host fails;
  - autodiscovery never contacts a host over plain HTTP.
- **Settings transfer:** regression tests for importing a version 3 export,
  and a round trip of the identity list, Archive choice and `label_storage`.
- **End-to-end:** `pnpm test:e2e` (`tests/e2e/mail-accounts.spec.ts`) covers
  switching to IMAP and opening Sending Addresses and Signature Defaults; full
  IMAP triage is covered by the Rust provider/DB and frontend unit/component
  suites.

## Phasing

1. **Finish the seam, with Gmail unchanged:**
   - an `AccountAuth` variant that isn't OAuth;
   - the new `ProviderCapabilities` flags;
   - the provider state store;
   - the `Unverifiable` delivery outcome;
   - the `SearchQuery` AST, with Gmail rendering it back to Gmail syntax.
2. **Read-only IMAP:** account setup, manual setup and autodiscovery,
   certificate pinning, the password credential, mailbox discovery,
   INBOX/Sent/Archive sync for all three capability tiers, local threading, and
   label construction. Also the `async-imap` spike.
3. **Changes:** flags, moves, keyword labels, label-folder labels (including
   the setup choice of container), move to folder, creating an Archive mailbox.
4. **Sending:** SMTP submission, identities and the From picker, Message-IDs
   on the sender's domain, `APPEND` to Sent, detecting `server_saves_sent`,
   uncertain-outcome handling.
5. **Server search:** turning the AST into IMAP `SEARCH`.
6. **Settings transfer and UI:** transfer format version 4, replicated sync,
   the provider picker, the folder label kind, provider-neutral text.
7. **Hardening:** the integration matrix in CI, connection limits, large
   mailboxes, then CalDAV as a separate design.

## Open questions

None right now. Decisions made while this note was being written:

1. **Server survey** (2026-10-08): capabilities, `LIST` and `PERMANENTFLAGS`
   are recorded in [The primary account](#the-primary-account).
2. **No Archive mailbox** (2026-10-08): an `\Archive` mailbox, else a
   confirmed name match, else "Create `Archive`" by default. See
   [Changes](#changes-archive-read-star-labels).
3. **Initial sync window** (2026-10-08): all of INBOX, the newest 5,000 Sent
   messages, and headers for the newest 2,000 messages in other folders, with
   no age cutoff. See [What gets synced](#what-gets-synced).
4. **Self-signed certificates** (2026-10-08): fingerprint pinning. See
   [Account setup](#account-setup).
5. **Aliases** (2026-10-08): the primary user sends from several Proton
   addresses, so each account has an identity list. See
   [Identities](#identities).
6. **Message-ID domain** (2026-10-08): the domain of the From address used.
   See [Sending](#sending).
7. **User labels without keywords** (2026-10-08): per-account
   `label_storage`, with label folders on the primary account. See
   [User labels](#user-labels).
