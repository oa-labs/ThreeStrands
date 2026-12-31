# Fix: snoozed conversation reappears after archive across Gmail thread-ID schemes

## Problem report

Email titled `RE: HD18-3769820 ITEM(S) MISSING FROM ORDER` was once snoozed.
Now it cannot be archived: it disappears and then reappears. All machines in the
sync group except the Android devices are on the latest code.

## Evidence gathered (MacBook Air, `~/Library/Application Support/app.threestrands.mail/threestrands.sqlite`)

### Conversation

- Thread: `joelwreed@gmail.com:1a2a924df9cb005e`
- Subject: `RE: HD18-3769820 ITEM(S) MISSING FROM ORDER [CSE: oHT8E4, TKT: Hmrb5M]`
- Account: `joelwreed@gmail.com`, `provider='imap'`, `gmail_imap_converted=1`
- Messages:
  - `1a2a924df9cb005e` (Chadwicks Help, received)
  - `1a2a95a9025e4f85` (Joel Reed, sent reply)

### Live reproduction

- `2026-12-31T00:16:52Z`: thread was archived. `mutations` has a delivered
  `archive {value:true}` row (`e967cf76-7ca1-4408-8723-aaf54ee91b36`), state
  `done`, attempts `1`. The archive mutation also existed for the earlier
  archive at `2026-12-29T01:34:12Z` (`19836f58-5fdf-4003-8697-092033863b37`).
- At `2026-12-31T00:28Z` the thread had `archived=1` and no INBOX location.
- At `2026-12-31T00:33:37Z` IMAP INBOX sync observed the message back on the
  server:
  - `INBOX server_messages=5` (was 4), `locations_written=1`,
    `label_snapshots=1`, `journaled_threads=1`, `inbox_gained=1`.
  - New INBOX location: mailbox `INBOX`, UIDVALIDITY `2`, UID `230812`.
  - `threads.archived` flipped from `1` to `0`.
- No local unarchive mutation was recorded and no local snooze wake ran. The
  message was re-added to Gmail's INBOX by an external actor/device.
- The earlier archive at `2026-12-29T01:34:12Z` had the same outcome: the
  `2026-12-29T13:35Z` backup had INBOX UID `230731` and `archived=0`.

### Legacy snooze record for this exact conversation

There is one snooze record for this conversation, under the legacy IMAP hash ID:

```text
id:
  joelwreed@gmail.com:imap:gmail-thread:47c6893d801f94eb9d57a00af3cd44f75075c6271ef9b171305cf1c2cca3dae9
providerThreadId:
  imap:gmail-thread:47c6893d801f94eb9d57a00af3cd44f75075c6271ef9b171305cf1c2cca3dae9
until: 2026-12-26T18:02:03.358+00:00
state: cancelled
created by device: 08fe7cd42a41de190b2072d3524a6d5d ("Joels-iMac-Home.local")
messageIds:
  imap:joelwreed@gmail.com:4251ad50a3c6ec16c1e69f402f934c73e77bd13cb132ce9a186e0ad7ff9c20a6
  imap:joelwreed@gmail.com:5f6eaae4c0421c76d180c3b316bc4f35da5039cbc635f1d3544b9c70fc45f12a
```

The hash is the existing `gmail_thread_id`/`thread_hash` formula in
`src-tauri/crates/core/src/provider/imap/threading.rs:44-59`:

```text
SHA-256("imap-thread\n" + "joelwreed@gmail.com\0" + "1a2a924df9cb005e")
= 47c6893d801f94eb9d57a00af3cd44f75075c6271ef9b171305cf1c2cca3dae9
```

Key facts:
- This MacBook's thread identity is canonical:
  `joelwreed@gmail.com:1a2a924df9cb005e`.
- The snooze record is stored under the iMac's legacy hashed identity:
  `joelwreed@gmail.com:imap:gmail-thread:47c6893d...`.
- There is no snooze row under the canonical ID.
- The legacy record's `messageIds` (`4251ad...`, `5f6eae...`) do not match this
  device's message IDs (`a593b5...`, `78434c...`), so only the native Gmail
  thread ID connects them.
- The iMac publishes `provider="imap"` for this account
  (`sync_values`, `mail_account`, device `08fe7cd...`), and created all five
  Gmail snooze records under hashed IDs.

## Root cause

Gmail conversations have two interchangeable local thread identities:

- Gmail-native canonical hex ID (used by Gmail API and "Switch to Gmail via
  IMAP" converted accounts), e.g. `1a2a924df9cb005e`.
- Legacy IMAP hash ID (used by plain Gmail-over-IMAP connections), e.g.
  `imap:gmail-thread:47c6893d...`.

Snooze records are keyed by the local thread ID, so a snooze created on one
connection mode is invisible to the other. Archiving on the converted MacBook
only looks up a snooze by the exact canonical thread ID and therefore cannot
cancel the legacy hashed snooze. A peer that recognizes the legacy record can
still wake it and return the conversation to Gmail's INBOX; the MacBook then
re-ingests INBOX and the conversation reappears.

### Relevant code

1. `src-tauri/crates/core/src/db/snoozes.rs:283-307`
   - `Database::cancel_snooze_for_mutation` calls `get(tx, mutation.thread_id())`
     only. Archiving `joelwreed@gmail.com:1a2a924df9cb005e` never finds
     `joelwreed@gmail.com:imap:gmail-thread:47c6893d...`.

2. `src-tauri/crates/core/src/db/snoozes.rs:519-534`
   - `SnoozeAccountContext::tracks_snooze` deliberately returns `false` on a
     converted account when the record ID is missing locally and
     `canonical_gmail_id(provider_thread_id)` is `None`. The legacy record is
     ignored on this device but is never migrated or cancelled.

3. `src-tauri/crates/core/src/db/accounts/switch_to_imap.rs:192-208`
   - `switch_gmail_to_imap` preserves `conversation_snoozes` and sets
     `pending_apply=1` on active rows, but does not map hashed IDs to canonical
     IDs (or vice versa).

4. `src-tauri/crates/core/src/db/accounts/switch_to_imap.rs:279-303`
   - `reserve_gmail_ids` only binds already-canonical hex snooze
     `providerThreadId` values. Legacy hashed records are skipped.

5. `src-tauri/crates/core/src/db/snoozes.rs:227-250`
   - `migrate_snooze_alias` only runs for IMAP thread-merge aliases and only
     transfers `active` records. It does not handle Gmail canonical <-> hashed
     identities.

6. `src-tauri/crates/core/src/db/sync_state.rs:737-781`
   - `conversation_snooze_winner` resolves active/returned/cancelled conflicts
     only within one `entity_id`, not across alias records for the same Gmail
     conversation.

7. `src-tauri/crates/core/src/db/ingestion.rs:227-300`
   - `reconcile_ingested_snooze` and `migrate_snooze_alias` operate only on the
     ingested local thread ID.

8. All snooze-facing SQL joins by exact ID:
   - `src-tauri/crates/core/src/db/threads.rs` (`INBOX_FILTER`, unread counts,
     retention)
   - `src-tauri/crates/core/src/db/today.rs` (`UNREAD_FILTER`)
   - `src-tauri/crates/core/src/db/search.rs`
   - `src-tauri/crates/core/src/db/snoozes.rs` (`list_snoozed_page_filtered`)
   - `src-tauri/crates/core/src/db/imap/thread_repair.rs` (pending-work guard)

The prior fix `1adc41e0` ("Prevent archived post-snooze conversations from
returning via replicated sync", shipped in v0.220.7+) fixed returned records
with `pending_apply=1` for the same entity ID. The installed desktop app is
v0.221.0 and includes it. The remaining bug is the cross-ID alias case.

### Android / stale replication state

- `be4b0745...` ("Pixel 11"): state sequence `2`, last merged
  `2026-12-28T14:18:26Z`, head published `2026-12-27T04:40:40Z`.
- `ae3847f6...` ("OnePlus 10r"): listed in `sync_devices` but has no
  `sync_context` or `sync_remote_states` row on this machine (never contributed
  replicated state here).
- An older full-mail Android build running before `1adc41e0` could still hold a
  `returned` snooze with `pending_apply=1` and re-apply `return_to_inbox`
  locally, adding INBOX on Gmail without this device seeing current replicated
  state.

### Secondary observation

This account also has 11 old pending mail mutations from `2026-12-11` with
`attempts=160`, including both `archive true` and `archive false`, scheduled to
retry later. They are for other threads, but demonstrate that stale label writes
can reach Gmail long after the original action.

## What is proven vs. still requires a cross-device check

Proven from this machine:
- Archive mutations reached Gmail and were marked delivered.
- Gmail later re-added `\Inbox`, and this app correctly re-ingested it
  (`INBOX` UID `230812`), causing the reappearance.
- This device did not perform a local unarchive.
- The only snooze record for this conversation uses the legacy hashed Gmail
  thread ID from the iMac; no canonical-ID record exists.
- Archiving on this converted device cannot cancel the legacy record.

Still needs checking on the other devices:
- Which remote actor added INBOX at `00:33Z`: iMac legacy snooze return, a
  retried mutation, an older Android full-mail build with unsynced local state,
  or Gmail's native snooze/manual action.
- Check iMac and Android local databases/logs for snooze records for
  `1a2a924df9cb005e` or
  `imap:gmail-thread:47c6893d801f94eb9d57a00af3cd44f75075c6271ef9b171305cf1c2cca3dae9`.

## Implementation plan

### 1. Define one logical snooze identity for Gmail conversations

Add a helper in `src-tauri/crates/core/src/db/snoozes.rs` that resolves a local
thread to all equivalent snooze IDs:

- exact local thread ID;
- canonical Gmail form `account:1a2a924df9cb005e` when the native Gmail ID is
  known via `imap_gmail_threads`, `canonical_gmail_id`, or `gmail_thread_lookup_id`;
- legacy hash form
  `account:imap:gmail-thread:<sha256("imap-thread\n" + account + "\0" + native_id)>`
  using existing `gmail_thread_id` in
  `src-tauri/crates/core/src/provider/imap/threading.rs`.

Resolution must work in both directions:
- canonical local thread -> legacy hashed snooze record;
- hashed local thread -> canonical snooze record using
  `imap_gmail_threads.gmail_thread_id`.

### 2. Cancel every equivalent snooze on explicit archive/unarchive/trash/spam

Update `cancel_snooze_for_mutation` so it:
- finds every snooze record whose ID maps to the thread's logical Gmail
  conversation;
- sets `state='cancelled'` and `pending_apply=0` for each;
- records replicated cancellation writes for each record;
- ensures a later peer snapshot cannot re-activate a snooze for a conversation
  archived here.

This is the direct fix for the archive action not stopping the hashed snooze.

### 3. Resolve aliases throughout snooze lifecycle

Use the resolved alias set in:
- `reconcile_ingested_snooze`
- `snooze_refresh_ids`
- `has_due_snoozes`
- `wake_verified_snoozes`
- `list_snoozed_page_filtered`
- inbox `INBOX_FILTER`, today unread filter, search filters, retention, and
  thread-repair pending-work SQL
- `upsert_synced_snooze` and `return_to_inbox`: a canonical snooze arriving on
  an unconverted device must target that device's local hashed thread ID, and a
  hashed legacy snooze arriving on a converted device must target its canonical
  thread ID
- `conversation_snooze_winner` / conflict handling across alias records so
  concurrent states converge deterministically and cannot both wake

Consider maintaining a provider-neutral logical snooze ID (Gmail native thread ID)
in the snooze payload and resolving it to the local thread ID at materialization
and return time. That is cleaner than storing different entity IDs per device.

### 4. Migrate existing snooze records

On conversion/startup (or materialization):
- detect legacy hashed snooze records whose hash matches a canonical Gmail thread
  and re-key/alias them to the canonical conversation;
- cancel duplicate records deterministically;
- preserve `until`, terminal state, and message references;
- never allow both alias records to wake independently.

### 5. Handle archive-before-pull race

If a peer's active snooze arrives after this device already archived the
conversation, local archive intent must win. This likely requires either:
- a replicated cancellation/tombstone for snooze state, or
- writing/cancelling the canonical logical snooze record during archive even
  when no local snooze row exists yet.

Add a test for: device B archives before pulling device A's active snooze; after
merge, the conversation stays archived and the snooze does not later return it.

### 6. Mixed-version safety

- Document and enforce that every device in the sync group must run a version
  understanding the snooze entity and the `1adc41e0` returned-record semantics.
- Until all devices are updated, old Android/plain-IMAP peers can still hold
  snooze state that adds INBOX on Gmail.
- For immediate mitigation on the user's machines, cancel/dismiss the stale
  snooze for this conversation on the iMac and update or disconnect any older
  Android full-mail installation.

### 7. Tests

Add tests under `src-tauri/crates/core/src/db/tests/snoozes.rs` and provider/sync
tests:

1. Converted account with canonical thread ID plus legacy hashed active snooze:
   archiving cancels the legacy record and records the replicated cancellation.
2. Legacy hashed snooze on an unconverted peer does not later wake/unarchive
   after the converted device archives.
3. Snooze created on a converted device is visible, returnable, and cancellable
   on an unconverted Gmail-IMAP peer.
4. Concurrent alias records with `active`/`returned`/`cancelled` converge and
   never both call `return_to_inbox`.
5. Archive-before-pull race keeps the conversation archived.
6. Regression: returned records with legacy `pending_apply=1` still do not
   unarchive on ingest.

## Verification before handoff

- Run `pnpm test` for frontend tests, `pnpm lint`, `pnpm lint:types`,
  `pnpm exec tsc --noEmit`, `pnpm exec tsc --noEmit -p site`,
  `cargo test --manifest-path src-tauri/Cargo.toml`, and `cargo test --workspace`
  (or `pnpm validate:changed` for a single-side branch during development).
- Add a user-visible changelog entry under `changes/` per `changes/README.md`.
- Verify with a converted Gmail-IMAP device and an unconverted Gmail-IMAP peer:
  snooze on one, archive on the other, wait past the return time, confirm the
  conversation stays archived on both devices and on Gmail.
