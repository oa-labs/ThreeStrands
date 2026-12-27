# Headless and agentic drivability

Status: assessment and roadmap notes, 2026-12-26 (updated 2026-12-27).

## Current status (shipped)

All four roadmap milestones are implemented on `master` / this branch:

1. **Tauri-free `CoreRuntime`, headless daemon, and capability tokens**
   ([core-runtime-headless-auth-design.md](core-runtime-headless-auth-design.md)):
   `AppEventSink` + `CoreRuntime`, `threestrands daemon`, and device-local
   `threestrands token create|list|revoke` (capped at `read_only` /
   `read_organize`, read from `THREESTRANDS_MCP_TOKEN`).
2. **High-value agent domain tools** (34 → 51 MCP tools; 55 total with the
   proposal tools below, 33 read-only):
   sync (`sync_status`, `sync_now`, `flush_mutations`), notes write & daily
   notes, contacts/Mail Trust (`get_contact_timeline`, `list_keep_in_touch`,
   `get_sender_history`, `get_message_trust`), and meetings/transcripts
   (`list_recordings`, `get_recording_transcript`, `get_meeting_context`,
   `save_meeting_follow_through`).
3. **Async Proposal Queue** ([async-proposal-queue-design.md](async-proposal-queue-design.md)):
   durable `mcp_proposals` table, `stageForReview` on `send_draft` /
   `create_event` / `update_event` at `read_organize`, MCP tools
   (`list_proposals`, `get_proposal`, `cancel_proposal`,
   `list_inbox_assistants`), and unified desktop review in **Inbox Assistants**.
4. **First-class JSON CLI & reactive NDJSON event stream**
   ([cli-and-events-design.md](cli-and-events-design.md)):
   `status`, `accounts`, `mail`, `drafts`, `tasks`, `notes`, `calendar`,
   `contacts`, `meetings`, `sync`, `proposals`, `tool`, and `events` over the
   same profile-scoped local socket with token auth, privacy filtering, and
   `--json`/`--compact` output.

The assessment below is preserved as the original 2026-12-26 baseline.

## Context and verdict

> "Every app that cannot be driven headlessly by an agentic workflow is going
> to be replaced by one that can."

ThreeStrands is **well ahead of most desktop mail clients on interactive
AI-assistant integration**, and **not yet truly headless**.

Today it is built for a *human-present* desktop assistant (Claude Desktop,
Claude Code, Cursor) talking to an already-open GUI window over MCP
([mcp-server-design.md](mcp-server-design.md)). An unattended, headless, or
event-driven agentic workflow — cron/scheduled agents, background triage
pipelines, headless Linux/SSH hosts, CLI-driven subagents — runs into hard
architectural walls in both startup lifecycle and access/approval handling.

## What ThreeStrands already does well

- **Substantial, well-typed MCP server (`rmcp`)**: 34 tools across 6 families
  (`src-tauri/src/mcp/tools/{mail_read,organize,drafts,send,workspace,calendar}.rs`)
  plus 3 workflow prompts (`morning_briefing`, `end_of_day`,
  `prepare_meeting` in `src-tauri/src/mcp/prompts.rs`).
- **Strong agent-facing contracts**: Every tool advertises self-contained
  `schemars` input and `outputSchema` definitions, `ToolAnnotations`,
  `structuredContent`, and centralized pagination, size, and concurrency bounds
  in `src-tauri/src/mcp/policy.rs`.
- **Serious prompt-injection and exfiltration posture**: Mail, attachment, and
  note content is isolated in structured fields, tagged with the canonical
  `untrusted_data_guard!` wording (`src-tauri/src/ai/prompts.rs`), scoped per
  account and feature, audited without storing content (`mcp_activity`), and
  excluded for `exclude_from_ai` notes.
- **Local-first data and pure-Rust core**: Local SQLite + FTS, pure-Rust
  crates (`crates/mail-mime`, `crates/mail-text`, `crates/sync-*`), and the
  shared service layer pattern in `src-tauri/src/services.rs` give agents fast,
  unified multi-account access without a cloud intermediary.
- **Local client onboarding**: `threestrands mcp --launch`
  (`src-tauri/src/mcp/bridge.rs`), Unix multi-profile socket routing, and
  on-the-fly `.mcpb` Claude Desktop bundle generation.

## Current gaps

### 1. Not actually headless

- **No headless/daemon runtime**: `setup_app` in `src-tauri/src/lib.rs` always
  boots Tauri and constructs the `main` `WebviewWindow`. Even
  `threestrands mcp --launch` starts the GUI bundle. ThreeStrands cannot run
  under `launchd`/`systemd` without a display session, over SSH, or on a
  headless host.
- **Per-session GUI approval blocks unattended runs**: In
  `src-tauri/src/mcp/host.rs`, `gate_client_approval` attaches approval only to
  a live socket session — never persisted — because `clientInfo.name` is not
  authenticated. On every new connection, the first tool call invokes
  `notify_requested` (`src-tauri/src/mcp/approval.rs`), focuses the main
  window, and waits up to 120 seconds for a human to click **Allow**. A
  scheduled job or subagent that spawns `threestrands mcp` cannot complete even
  a read-only call unattended.
- **Send and invite approvals are synchronous GUI modals**: `send_draft` and
  attendee-emailing `create_event`/`update_event` raise the window and wait up
  to 120 seconds. That protects against exfiltration, but there is no quiet
  "stage for later review" mode for background workflows.

### 2. Narrow domain coverage (34 MCP tools vs. 475 Tauri commands)

Major capabilities that distinguish ThreeStrands from a plain IMAP wrapper are
missing or read-only for agents:

| Domain | Tauri commands | Exposed to agents today | Biggest missing capabilities |
| --- | ---: | --- | --- |
| Notes & Daily Notes | 46 | 2 (`search_notes`, `get_note`) | Read-only — no create/update/append, no daily notes, no backlinks or `add_to_note` |
| Recordings & Meetings | 41 | 0 | No access to meeting transcripts, summaries, `meeting_context`, or `save_meeting_follow_through` |
| Contacts & Mail Trust | 42 | 1 (`search_contacts`) | No `contact_timeline`, `sender_history`, `list_keep_in_touch`, `message_trust` / verification signals, or profile writes |
| Sync & Server Search | 7 + mail | 0 | No `sync_status`, trigger sync, or flush mutations; `search_threads` in `src-tauri/src/mcp/tools/mail_read.rs` is local-cache-only (`include_server: true` from [mcp-server-design.md](mcp-server-design.md) is not wired up) |
| Daily Plan & Goals | 6 + tasks | Partial (`get_today`, 3 task tools) | No `daily_plan` read/write, no note-tasks or task attachments |
| Inbox Assistants | 7 | 0 | External agents cannot inspect/trigger the 6 built-in assistants (`src-tauri/src/agents/mod.rs`) or submit proposals into the same review queue |

### 3. Pull-only (no events, subscriptions, or triggers)

`ServerCapabilities` in `src-tauri/src/mcp/host.rs` enables only `tools` and
`prompts`. There are:

- No MCP resources or resource subscriptions
  (`notifications/resources/updated`).
- No local event stream (`mail.received`, `mail.changed`,
  `recording.transcribed`, `snooze.woke`, `outbox.updated`,
  `approval.resolved`).
- No hook or trigger mechanism to run an agent workflow when mail arrives or a
  meeting transcript finishes.

### 4. No composable CLI

`src-tauri/src/cli_help.rs` and `src-tauri/src/profiles_cli.rs` expose only
`--help`, `--version`, `profiles [--json]`, and `mcp [--launch]`. Many agentic
workflows (coding agents with shell tools, cron jobs, scripts, skills) prefer a
fast, scriptable JSON CLI over maintaining an MCP client session for every
invocation.

### 5. Backend coupling to Tauri and Windows profile gap

- **Shallow runtime coupling, deeper command coupling**: Roughly 10 non-command
  backend modules (`replicated_sync.rs`, `agents/runner.rs`, `org_channels.rs`,
  `attachment_sharing.rs`, `system_contacts.rs`, `storage_maintenance.rs`,
  `services.rs`, `mcp/{host,approval,tools/mod}.rs`) depend directly on
  `tauri::AppHandle` or `tauri::async_runtime::spawn` — mostly to spawn tasks
  and emit UI events. Most domain orchestration, however, still lives inside
  the 475 `#[tauri::command]` handlers in `src-tauri/src/commands/*.rs` rather
  than `src-tauri/src/services.rs`.
- **Windows named pipe scoping**: On Windows, `src-tauri/src/mcp/transport.rs`
  binds a single global per-SID named pipe (`\\.\pipe\threestrands-mcp-<SID>`)
  rather than scoping endpoints by profile/data dir as Unix does.

## Prioritized improvement roadmap

The guiding constraint is preserving ThreeStrands' mail-safety and privacy
invariants ([mail-safety-invariants.md](mail-safety-invariants.md)): email is a
primary prompt-injection vector, so the goal is **headless execution + scoped
capabilities + asynchronous human-in-the-loop review**, never blind unattended
sends.

### 1. Tauri-free `CoreRuntime` and headless daemon mode

- Introduce a small `AppEventSink` trait (no-op or `tokio::sync::broadcast`
  channel in headless mode; `AppHandle::emit` in desktop mode).
- Replace `tauri::async_runtime::spawn` in backend modules with `tokio::spawn`.
- Extract database open, `AccountRegistry` polling, `Correspondence`,
  `ReplicatedSync`, snooze loop, `agents::Runner`, and `McpHost` out of
  `setup_app` into a `CoreRuntime`.
- Add `threestrands daemon` (or `--headless`) using the same profile lock and
  local socket (`mcp.sock` / per-profile Windows named pipe).

### 2. Scoped capability tokens and async proposal queue

- **Device-local capability tokens**: Minted in **Settings → Connected
  Assistants**, stored hashed in SQLite (secret shown once), revocable per
  token, and scoped by profile, visible accounts, domains (mail, notes, tasks,
  calendar, transcripts), and access level (e.g., `read_only`, `read_organize`,
  `propose_send`). A client presenting a valid token via environment variable or
  MCP preamble authenticates cryptographically instead of relying on unverified
  `clientInfo.name`, eliminating the per-session GUI approval popup.
- **Unify MCP approvals with the Inbox Assistants proposal queue**: Add an
  async / `stage_for_review` mode for `send_draft`, attendee-emailing
  `create_event`/`update_event`, and future sensitive actions (unsubscribe, bulk
  trash). A background agent can draft replies, organize mail, and stage
  outbound actions into the review queue without raising a window or timing out
  at 120 seconds, and the user approves them in one batch later.

### 3. Close high-value domain gaps

Move domain logic from `src-tauri/src/commands/*.rs` into `services/` as each
area is exposed:

1. **Sync and server search**: `sync_status`, trigger sync / flush mutations,
   and `search_threads(include_server: true)` so agents know whether data is
   fresh and can reach older mail.
2. **Recordings, transcripts, and meeting prep**: Read access to
   `recording_transcript` and `meeting_context`; write access to
   `save_meeting_follow_through`.
3. **Notes write and daily notes**: `list_notes`, `create_note`, `update_note`,
   and `append_daily_note` / `add_to_note` (preserving `exclude_from_ai` and
   `workspace-data-changed`).
4. **Contacts and Mail Trust**: `contact_timeline`, `sender_history`,
   `list_keep_in_touch`, and `message_trust` so agents can check relationship
   history and spoofing/trust risk before drafting.
5. **Daily Plan and Inbox Assistants**: Read/propose `daily_plan` items and
   read, trigger, or submit proposals into the Inbox Assistants queue.

### 4. First-class JSON CLI over the local daemon socket

Expose the service layer as ergonomic subcommands (all supporting `--json`,
`--profile`, and capability-token auth) talking to the single owning process
over the local socket — no duplicate SQLite opener:

- `threestrands mail list|search|get|archive|snooze|draft ...`
- `threestrands tasks list|create|update ...`
- `threestrands notes search|get|daily|append ...`
- `threestrands calendar list|availability ...`
- `threestrands sync status|now`
- `threestrands proposals list`

### 5. Reactive event stream and MCP resource subscriptions

Once `AppEventSink` is backed by a `tokio::sync::broadcast` bus, expose
`threestrands events --json` (NDJSON over the local socket) and/or MCP resource
subscriptions for `mail.received`, `mail.changed`, `recording.transcribed`,
`snooze.woke`, `outbox.updated`, and `approval.resolved`. This enables reactive
workflows (for example, drafting follow-ups, creating tasks, and appending to
today's note when a transcript finishes) instead of polling loops.

## Sequencing note: starting with `CoreRuntime` and headless daemon

### Why starting with `CoreRuntime` works well

Non-command Tauri coupling in the backend is shallow — almost entirely
`tauri::async_runtime::spawn` and `AppHandle::emit` across ~10 modules.
Extracting `CoreRuntime` + `AppEventSink` first is therefore relatively
low-risk, establishes the clean seam that capability tokens, the CLI, the event
stream, and new MCP tools will all build on, and immediately unlocks headless
Rust integration tests for full runtime lifecycles.

### Two caveats to settle upfront

1. **A headless daemon cannot execute a single MCP tool without headless
   auth.** Because `gate_client_approval` blocks every new session waiting for
   a GUI **Allow** click (120-second timeout), a standalone `daemon` with no
   window would fail on its very first tool call. Either land `CoreRuntime` as
   an internal refactor first and pair the user-facing `daemon` subcommand with
   minimal scoped capability-token auth, or build both together as one
   milestone.
2. **`ProfileLock` coexistence (daemon vs. desktop GUI).** Decide upfront
   whether a profile runs exclusively as *either* daemon or desktop app (with
   the desktop app optionally staying resident in background/tray, or taking
   over from a daemon), versus making the desktop GUI a thin IPC client of an
   always-on daemon. The thin-client model is a much larger rewrite given 475
   in-process Tauri commands; keeping `CoreRuntime` embedded in the desktop app
   with an exclusive `threestrands daemon` mode for headless hosts is the
   pragmatic starting point.
