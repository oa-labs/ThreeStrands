# First-class JSON CLI & Reactive Event Stream — Design Contract

Epic: `threestrands-b1q` · Branch: `json-cli-and-events`

## Goals

Expose ThreeStrands' existing 55-tool MCP surface and backend event bus over the
same profile-scoped local socket (`mcp.sock` on Unix `0600`, SID-DACL named pipe
on Windows) so scripts, shell-driven coding agents, cron jobs, and reactive
automations can drive a running desktop or headless `threestrands daemon` with
**zero new Cargo/npm dependencies**, **zero duplicate SQLite openers**, **zero
CSS/frontend edits**, and **zero SQL outside `src-tauri/src/db/`**.

## Non-goals & Hard Invariants

- No new crates or npm packages.
- No change to `McpAccessLevel` or `mcp_tokens` (tokens remain capped at
  `read_only` / `read_organize`; never `read_organize_send`).
- No blind unattended sends: outbound sends and attendee-emailing calendar
  writes remain gated on `--stage` (which stages a proposal in Inbox
  Assistants) or interactive desktop approval.
- `THREESTRANDS_MCP_TOKEN` is read from the environment only — never from CLI
  argv, never logged, never echoed in errors or audit rows.
- CLI and event-stream sessions require a **valid capability token** and fail
  closed (`code: "unauthorized"`) without one. They never trigger a GUI
  approval popup.
- Hidden accounts remain indistinguishable from missing items.

## 1. Extended Socket Preamble (`src-tauri/src/mcp/host.rs`)

`Preamble` gains an optional `mode: Option<String>`:

- `None` or `Some("mcp")`: existing `rmcp` MCP session (unchanged).
- `Some("cli")`: single-request NDJSON RPC over the same socket.
- `Some("events")`: NDJSON reactive event stream over the same socket.
- Any other `mode`: refused without panic, connection closed.

Both `"cli"` and `"events"` sessions:
1. Validate `preamble.token` with `database.verify_mcp_token` (required;
   absent/invalid/revoked -> write structured error line
   `{"ok":false,"code":"unauthorized","error":"invalid or missing MCP token"}\n`
   and close).
2. Register in `McpHost`'s `sessions` map with `token_id`, so token revocation
   (`disconnect_token`) and `McpHost::shutdown` immediately terminate active
   streams and in-flight CLI calls.
3. Never enroll a GUI approval and never fall back to `SessionAuth::Interactive`.

### CLI Wire Protocol (`mode: "cli"`)

Client sends one bounded JSON line (max 1 MiB, timeout 10s):

- `{"op":"ping"}`
  -> `{"ok":true,"data":{"ok":true,"version":"...","accessLevel":"...","tokenLabel":"...","toolCount":55,"eventTopics":[...]}}\n`
- `{"op":"list_tools"}`
  -> `{"ok":true,"data":{"tools":[{"name":"...","description":"...","readOnly":bool,"inputSchema":{...},"outputSchema":{...}},...]}}\n`
- `{"op":"call","tool":"<name>","arguments":{...}}`
  Dispatches through the shared `execute_tool_call` helper (same semaphore,
  `require_access`, visibility checks, `mcp_activity` audit under
  `token:<label>`, and `enforce_response_size` as MCP `call_tool`).
  - Success: `{"ok":true,"tool":"<name>","data":<structuredContent>}\n`
  - Refusal/error: `{"ok":false,"code":"refused"|"not_found"|"bad_request"|"unauthorized"|"error","error":"<message>"}\n`

### Events Wire Protocol (`mode: "events"`)

Client sends one bounded JSON filter line (max 16 KiB, timeout 5s):

```json
{"topics":["mail.changed","snooze.woke"],"account":"you@example.com"}
```

- `topics`: optional array of canonical topic names (omitted or empty = all
  11 canonical topics). Unknown topic -> `{"ok":false,"code":"bad_request","error":"unknown event topic: ..."}\n` and close.
- `account`: optional account filter string. If provided and not visible to
  the token -> `{"ok":false,"code":"refused","error":"account not visible"}\n` and close.
- Valid filter -> host replies with handshake ack:
  `{"ok":true,"subscribed":true,"topics":[...],"account":...}\n`
- Each matching event is sent as one NDJSON line:
  `{"type":"<topic>","timestamp":"<RFC3339 UTC>","accountId":"..."|null,"data":{...}}\n`
- On `tokio::sync::broadcast::error::RecvError::Lagged(skipped)`:
  `{"type":"stream.lagged","timestamp":"<RFC3339 UTC>","accountId":null,"data":{"skipped":<N>}}\n`

## 2. Broadcast `AppEventSink` Parity & Canonical Events

### `src-tauri/src/runtime_events.rs`

Add to `AppEventSink`:

```rust
fn subscribe(&self) -> Option<tokio::sync::broadcast::Receiver<RuntimeEvent>> {
    None
}
```

- `BroadcastEventSink`: implements `subscribe()` returning `Some(self.sender.subscribe())`.
- `TauriEventSink`: carries an internal `broadcast::Sender<RuntimeEvent>` (cap 256)
  alongside `tauri::AppHandle`; `emit_json` emits to both `handle.emit` and the
  broadcast channel; `subscribe()` returns `Some(self.sender.subscribe())`.
- Desktop `AppState` holds `events: Arc<dyn AppEventSink>`, reused in
  `commands/mcp.rs`, `tray.rs` (`AppNotifier::recordings_changed`), and `lib.rs`
  (`spawn_synced_account_after`).
- `core_runtime.rs` (`spawn_snooze_loop`) emits `"snooze-woke"` with
  `{ "accountId": account, "count": ids.len() }` alongside
  `unread-counts-changed`.

### Canonical Event Taxonomy (`src-tauri/src/mcp/events.rs`)

11 allowlisted topics:

| Topic | Source event | Scope & privacy rule | Payload `data` |
| --- | --- | --- | --- |
| `mail.changed` | `unread-counts-changed` | Account-scoped (`is_account_visible` + optional `account` filter) | `{ accountId, inbox, sent, trash, allMail, snoozed }` |
| `snooze.woke` | `snooze-woke` | Account-scoped | `{ accountId, count }` |
| `sync.activity` | `mail-sync-activity` | Account-scoped | `{ accountId, active }` |
| `labels.changed` | `labels-changed` | Account-scoped (payload is account id string) | `{ accountId }` |
| `recording.changed` | `recordings-changed` | Feature-gated (`calendar_enabled`) + DB lookup of recording's optional `event.account` via `is_task_owner_visible` + `account` filter (hidden/missing dropped) | `{ recordingId }` |
| `drafts.changed` | `drafts-changed` | Metadata-only ping; suppressed if `account` filter is set | `{}` |
| `tasks.changed` | `workspace-data-changed` (`kind == "tasks"`) | Requires `tasks_enabled`; metadata-only ping; suppressed if `account` filter is set | `{}` |
| `notes.changed` | `workspace-data-changed` (`kind == "notes"`) | Requires `notes_enabled`; metadata-only ping; suppressed if `account` filter is set | `{}` |
| `calendar.changed` | `calendar-schedule-changed` | Requires `calendar_enabled`; metadata-only ping; suppressed if `account` filter is set | `{}` |
| `proposals.changed` | `mcp-proposals-changed` | Metadata-only ping; suppressed if `account` filter is set | `{}` |
| `sync.replicated` | `replicated-sync-status` | Metadata-only ping; suppressed if `account` filter is set | `{}` |

**Never emitted**: `mcp-approval-requested`, `draft-server-status`,
`recording-state`, `compose-before-exit`, `recording-quit-requested`,
`system-contacts-changed`, `org-clients-changed`.

## 3. CLI Surface & Exit Codes (`src-tauri/src/cli/`)

- Global flags (accepted in any position before `--`):
  `--profile <NAME>`, `--profile-dir <DIR>`, `--json`, `--compact`, `-h`/`--help`.
- Exit codes:
  - `0` — success
  - `1` — runtime/auth/connection/tool error
  - `2` — usage/argument error
  - `124` — `events --timeout` elapsed before `--limit` reached
- Output contract:
  - `--json` writes the raw RPC `data` payload as pretty-printed JSON to stdout
    (`--compact` implies JSON and emits single-line JSON); errors go to stderr
    as `{"ok":false,"code":"...","error":"..."}` (single-line when
    `--compact`).
  - Default (non-JSON) renders concise human-readable text.
- Subcommands:
  - `status`
  - `accounts [list]`
  - `mail list|search|get|message|attachment|labels|splits|archive|unarchive|read|unread|star|unstar|label|trash|snooze|unsnooze|trust|sender-history`
  - `drafts list|get|create|update|discard|send|status|cancel|snippets`
  - `tasks list|create|update|promises|today`
  - `notes list|search|get|daily|create|update|append-daily|add`
  - `calendar list|availability|create|update|respond` (`list`/`availability`
    default to the next 7 days in the system timezone and support `--today`,
    `--yesterday`, `--week`, `--days N`, keywords, `YYYY-MM-DD`, local
    datetimes, and RFC 3339 bounds; `create` defaults `--end` to start + 30m
    (timed) or +1 day (all-day) and accepts `--duration`; `update` accepts
    `--duration` in place of `--end`; start must precede end)
  - `contacts list|search|timeline|keep-in-touch`
  - `notes list|search|get|daily|create|update|append-daily|add` (`daily`
    defaults to today; `list --filter daily_dates` defaults to the last 30
    days; `append-daily` defaults its date to today; date flags accept
    `today`/`tomorrow`/`yesterday`)
  - `meetings list|transcript|context|save-follow-through`
  - `sync status|now|flush`
  - `proposals list|get|cancel|assistants`
  - `events [--topic <T>]... [--account <A>] [--limit <N>] [--timeout <SECS>]`
  - `tool list`, `tool schema <NAME>`, `tool call <NAME> [--args <JSON> | --args-file <PATH> | --stdin]`
- Ergonomics shared by the domain groups (`mail`, `drafts`, `tasks`, `notes`,
  `calendar`, `contacts`, `meetings`):
  - A bare group (or a leading flag) defaults to the read-only `list`;
    `ls` aliases `list`. Unknown subcommands exit 2 with a
    `did you mean '<closest>'?` hint when a name is close.
  - `-n` spells `--limit` and `-a` spells `--account`/`--account-id`
    wherever those flags exist; `--account-id` is also accepted on
    `meetings`, `--tz` on `tasks` and `drafts send`, and `--revision`
    wherever `--expected-updated-at`/`--expected-revision` is taken.
  - Blank values (`trim().is_empty()`) on identifier flags (`--account`,
    `--calendar`, `--event-id`, `--thread-id`, `--message-id`,
    `--time-zone`, `--note-id`, `--contact-id`, `--recording-id`,
    `--draft-id`, `--task-id`, `--split`) are usage errors.
  - `--body -`, `--text -`, and `--draft-body -` read stdin (via the
    shared `resolve_text_input`) and conflict with the matching
    `--*-file` / `--*-stdin` spellings.
  - Dates accept `today`/`tomorrow`/`yesterday` next to `YYYY-MM-DD`;
    datetimes accept local `YYYY-MM-DDTHH:MM` forms resolved in
    `--time-zone` (or the system zone) next to RFC 3339.
  - `tasks --due`/`--due-value` accept keywords (kind `date`) and
    `YYYY-MM-DD HH:MM` (normalized to `T`, kind `datetime`, zone
    defaulting to the system zone). `drafts send --schedule` accepts a
    space separator and defaults its zone to the system zone.
    `mail snooze --until` accepts presets, RFC 3339, relative durations
    (`30m`, `2h`, `3d`; > 0 and ≤ 365d), and future local datetimes.
    `meetings save-follow-through` defaults `--date` to today and
    `--operation-id` to a fresh UUID.

## 4. Subtask File Ownership

- **`.1` (Wave 1)**: `runtime_events.rs`, `core_runtime.rs`, `lib.rs`, `tray.rs`,
  `commands/mcp.rs`, `mcp/mod.rs`, `mcp/events.rs`, `mcp/host.rs`.
- **`.2` (Wave 2, parallel)**: `cli/mod.rs`, `cli/client.rs`, `cli/format.rs`,
  `cli/core_cmds.rs`.
- **`.3` (Wave 2, parallel)**: `cli/mail_cmds.rs`, `cli/workspace_cmds.rs`,
  `cli/help.rs`.
- **`.4` (Wave 3)**: `main.rs`, `cli_help.rs`, `cli/e2e_tests.rs`,
  `docs/headless-agentic.md`, `changes/json-cli-and-events.md`, full `validate`.

Shared foundation (`cli/args.rs`, stubs for `cli/{mod,help,mail_cmds,workspace_cmds}.rs`,
`lib.rs` `run_cli_if_requested`) lands in Step 0 so `.2` and `.3` touch 100%
disjoint files.
