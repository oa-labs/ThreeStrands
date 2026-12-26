# Agent Domain Tools Design

Follow-up epic to `docs/core-runtime-headless-auth-design.md` (roadmap in
`docs/headless-agentic.md`). Adds 17 high-value MCP tools and extends
`search_threads` across four domains so unattended/headless and interactive
agents can drive sync, notes, meeting transcripts/follow-through, and
contacts/Mail Trust workflows safely.

Zero new dependencies, zero SQLite schema migrations, and zero frontend edits
(`src/NotesWorkspace.tsx` already listens to `workspace-data-changed` with
`kind: "notes"`).

## Shared Invariants

1. **Account visibility**: Every mail, sync, contact-timeline, sender-history,
   message-trust, recording, meeting-context, and follow-through tool scopes
   strictly to `context.visible_account_ids()` (or `is_task_owner_visible` for
   calendar accounts, which covers both mail and calendar-only accounts
   intersected with `McpSettings.visible_accounts` and capability-token
   `visible_accounts`). Hidden accounts and items belonging to hidden accounts
   answer as not found / not visible.
2. **Per-note AI exclusion (`exclude_from_ai`)**: Notes marked
   `exclude_from_ai` must never be returned, listed, dated, modified, or used
   as follow-through destinations. Refuse as `"note not found"` (or omit from
   lists/contexts) without leaking existence or content.
3. **Mail Trust privacy invariant (`docs/mail-safety-invariants.md`)**:
   `get_message_trust` is strictly local/cached-only
   (`database.message_trust(&message_id)`, `open_world: false`). It must NEVER
   call `mail_verification::ensure_for_message*` or trigger DNS, certificate,
   or provider fetches.
4. **Access levels & settings toggles**: Read tools require `ReadOnly`; write
   and network-sync tools require `ReadOrganize`. Notes tools honor
   `notes_enabled`; contact-timeline and keep-in-touch tools honor
   `contacts_enabled`; recording and meeting tools honor `calendar_enabled`
   (and `notes_enabled` for note writes / note sections).
5. **SQL boundary**: All SQL lives strictly inside `src-tauri/src/db/`. Never
   use `#[cfg(all(test, desktop))]`; stack `#[cfg(test)]` and `#[cfg(desktop)]`
   separately so `db::tests::boundary` passes.
6. **Input/output safety**: Validate all outside inputs without panicking.
   Every tool advertises self-contained `inputSchema` and `outputSchema`
   (no `$ref`/`$defs`), carries `UNTRUSTED_GUARD` on every reading tool, and
   stays within `TOOL_RESPONSE_MAX_BYTES` (256 KiB). Never log message text,
   queries, or note content in `mcp_activity`.
7. **Live UI refresh & sync**: Writes kick replicated sync when active via
   `crate::services::kick_if_active` and emit `workspace-data-changed`
   (`WorkspaceKind::Notes` and/or `WorkspaceKind::Tasks`).

## Policy Bounds (`src-tauri/src/mcp/policy.rs`)

- `MAX_NOTE_TITLE_CHARS = 300`
- `MAX_NOTE_BODY_BYTES = threestrands_sync_protocol::MAX_NOTE_BODY_BYTES`
- `TRANSCRIPT_LINES_DEFAULT = 200`, `MAX_TRANSCRIPT_LINES = 500`
- `MAX_TRANSCRIPT_CHARS = 60_000`
- `MAX_FOLLOW_THROUGH_ITEMS = 50`
- `MAX_DAILY_DATE_RANGE_DAYS = 366`

## Domain 1: Sync & Server Search (`.1`)

Shared service: `src-tauri/src/services/sync.rs`. Tool module:
`src-tauri/src/mcp/tools/sync.rs`. Also extends `search_threads` in
`src-tauri/src/mcp/tools/mail_read.rs` + `src-tauri/src/mcp/schema.rs`.

| Tool | Access | Annotations | Behavior |
|------|--------|-------------|----------|
| `sync_status` | `ReadOnly` | read-only, `open_world: false` | Combined + per-account sync status for visible accounts only. Empty visible set never falls back to `LEGACY_KEY`. |
| `sync_now` | `ReadOrganize` | write, idempotent, `open_world: true` | Runs sync (`catchUp` optional) for visible scoped accounts only. |
| `flush_mutations` | `ReadOrganize` | write, idempotent, `open_world: true` | Flushes pending mutations for connected visible scoped accounts. |
| `search_threads` (ext) | `ReadOnly` | read-only, `open_world: true` | Optional `includeServer: bool`. When `true`, runs `backfill_search_for_accounts` on visible accounts before local search; degrades cleanly with `serverSearch: { status: "unavailable", ... }` on offline/error. |

## Domain 2: Notes Write & Daily Notes (`.2`)

DB helpers: `src-tauri/src/db/notes.rs` (`*_for_ai` list queries filtering
`exclude_from_ai = 0`). Shared service: `src-tauri/src/services/notes.rs`.
Tool module: `src-tauri/src/mcp/tools/notes.rs`. All gated by `notes_enabled`.

| Tool | Access | Annotations | Behavior |
|------|--------|-------------|----------|
| `list_notes` | `ReadOnly` | read-only, `open_world: false` | `filter: "recent" \| "starred" \| "daily_dates"`, paginated, AI-filtered in SQL. |
| `get_daily_note` | `ReadOnly` | read-only, `open_world: false` | Returns `{ exists, note }`; trashed or `exclude_from_ai` returns `{ exists: false, note: null }`. Body truncated at `MESSAGE_BODY_CHARS`. |
| `create_note` | `ReadOrganize` | write, non-idempotent | Validates title/body bounds, creates note, kicks sync, emits `WorkspaceKind::Notes`. |
| `update_note` | `ReadOrganize` | write, idempotent | Optimistic concurrency via `expectedUpdatedAt`. Refuses `exclude_from_ai`/trashed as `"note not found"` and refuses daily notes. Kicks sync, emits `WorkspaceKind::Notes`. |
| `append_daily_note` | `ReadOrganize` | write, non-idempotent | Checks `expectedUpdatedAt`, refuses `exclude_from_ai`/trashed as `"note not found"`, guards unclosed code fences and `MAX_NOTE_BODY_BYTES`. Kicks sync, emits `WorkspaceKind::Notes`. |
| `add_to_note` | `ReadOrganize` | write, non-idempotent | Requires visible `threadId` and matching `messageId`, refuses `exclude_from_ai` target note, no local file attachments (`files: vec![]`). Kicks sync + emits `WorkspaceKind::Notes` when added. |

## Domain 3: Contacts & Local Mail Trust Read (`.3`)

DB helpers: `src-tauri/src/db/contacts.rs` (`contact_timeline_for_accounts`),
`src-tauri/src/db/sender.rs` (`message_account_id`). Tool module:
`src-tauri/src/mcp/tools/contacts.rs`.

| Tool | Access | Toggle | Annotations | Behavior |
|------|--------|--------|-------------|----------|
| `get_contact_timeline` | `ReadOnly` | `contacts_enabled` | read-only, `open_world: false` | Scoped to visible accounts in SQL before `LIMIT`/`OFFSET`; `limit + 1` for exact `hasMore`. |
| `list_keep_in_touch` | `ReadOnly` | `contacts_enabled` | read-only, `open_world: false` | Paginated keep-in-touch/birthday contacts, omitting `photo_data`. |
| `get_sender_history` | `ReadOnly` | none (mail) | read-only, `open_world: false` | Requires visible `accountId` and valid email; bounded by `MAX_SENDER_THREADS`. |
| `get_message_trust` | `ReadOnly` | none (mail) | read-only, `open_world: false` | Verifies message belongs to visible account; reads `database.message_trust` ONLY (zero network/DNS). |

## Domain 4: Meeting Recordings, Transcripts, Context & Follow-Through (`.4`)

DB helpers: `src-tauri/src/db/recordings.rs` (`list_recent_recordings`),
`src-tauri/src/db/meetings.rs` (`meeting_context_for_ai`). Shared service:
`src-tauri/src/services/recordings.rs` (pure-DB `recording_transcript`,
delegated to by `RecordingRuntime::recording_transcript`). Tool module:
`src-tauri/src/mcp/tools/meetings.rs`.

| Tool | Access | Toggle | Annotations | Behavior |
|------|--------|--------|-------------|----------|
| `list_recordings` | `ReadOnly` | `calendar_enabled` | read-only, `open_world: false` | By `eventRef` or recent recordings (allowing ad-hoc recordings with `eventRef: null`); filters hidden calendar accounts. |
| `get_recording_transcript` | `ReadOnly` | `calendar_enabled` | read-only, `open_world: false` | Headless-safe pure-DB read; checks event account visibility; paginated and bounded by `MAX_TRANSCRIPT_CHARS`. |
| `get_meeting_context` | `ReadOnly` | `calendar_enabled` | read-only, `open_world: false` | Scopes mail to `visible_account_ids()`, strips `exclude_from_ai` notes from every section (and note-backed commitments/files), respects `notes_enabled`. |
| `save_meeting_follow_through` | `ReadOrganize` | `calendar_enabled` + `notes_enabled` (+ `tasks_enabled` for waiting items) | write, idempotent (`operationId`) | Refuses `exclude_from_ai` destination note, hidden event/waiting-task/recording accounts, validates `date` and `MAX_FOLLOW_THROUGH_ITEMS`. Kicks sync, emits `WorkspaceKind::Notes` (and `Tasks` if tasks created), refreshes tray when desktop `recording` is `Some`. |

## Disjoint Wave Structure

1. **Wave 1**: `.1` (Sync & server search) + `.2` (Notes write & Daily Notes).
2. **Wave 2**: `.3` (Contacts & local Mail Trust) + `.4` (Recordings, transcripts, context & follow-through).
3. **Final**: `.5` (Changelog entry `changes/agent-domain-tools.md` + full `validate`).
