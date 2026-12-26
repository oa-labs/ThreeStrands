# `CoreRuntime` and minimal headless auth

Status: accepted, 2026-12-26. This document defines the design contract for
extracting a Tauri-free `CoreRuntime` and adding minimal scoped capability-token
auth so ThreeStrands can run headlessly without weakening its mail-safety
invariants ([headless-agentic.md](headless-agentic.md),
[mcp-server-design.md](mcp-server-design.md),
[mail-safety-invariants.md](mail-safety-invariants.md)).

## Goals

1. **Tauri-free `CoreRuntime`**: Extract the backend engine out of
   `src-tauri/src/lib.rs` (`setup_app`) so the desktop app and a new headless
   `threestrands daemon` run the exact same runtime, with zero WebView or
   display-server requirement in headless mode.
2. **Minimal scoped capability-token auth**: Allow local unattended workflows
   to authenticate to MCP over the existing user-only socket or named pipe
   without triggering a per-session GUI **Allow** popup, while preserving
   every send-approval and data-isolation invariant.

## Security and architectural invariants

- **No blind unattended sends**: Capability tokens are capped at `read_only` or
  `read_organize`. `read_organize_send` is refused at creation and enforcement.
  `send_draft` and attendee-emailing `create_event`/`update_event` always
  require interactive desktop approval, and fail immediately with an actionable
  error when running headless (`!events.supports_interactive_approvals()`),
  never waiting 120 seconds.
- **Device-local, non-replicated, non-exported**: `mcp_tokens` lives in local
  SQLite, outside the encrypted settings export allowlist and replicated sync.
  Raw tokens are 32-byte CSPRNG secrets formatted as `ts_tok_<base64url>`
  (URL-safe, unpadded), shown once on creation, stored only as SHA-256 hex
  digests (`token_hash UNIQUE`), and never logged or echoed in `mcp_activity`.
- **Fail closed and live revocation**: An invalid or revoked token is rejected
  immediately and never falls back to interactive GUI approval. Effective
  permissions are the intersection of the token grant and live `McpSettings`
  (access level, visible accounts, domain toggles). Revoking a token or
  disabling Connected Assistants drops active sessions immediately.
- **No secrets in `argv`**: `threestrands mcp` reads the token from
  `THREESTRANDS_MCP_TOKEN` (never a CLI flag visible in `ps`) and sends it in
  an optional `token` field of the existing one-line JSON preamble over the
  `0600` Unix socket or user-DACL Windows named pipe.
- **One process per profile (`ProfileLock`)**: Exclusive `.profile.lock` in
  `src-tauri/src/profiles.rs` remains unchanged. Desktop embeds `CoreRuntime`;
  `threestrands daemon` runs it standalone. Lock files stamp `pid` and mode
  (`desktop` vs. `daemon`) so lock conflicts report what owns the profile.
- **SQL boundary**: All SQL stays strictly inside `src-tauri/src/db/` and
  `src-tauri/src/schema/` (enforced by `src-tauri/src/db/tests/boundary.rs`).
- **Zero new crate dependencies**: Signal handling, hashing, randomness, and
  encoding reuse crates already in `src-tauri/Cargo.lock` (`libc` on Unix,
  `windows` on Windows, `sha2`, `rand`, `base64`, `tokio`).

## Decisions settled by the developer (2026-12-26)

1. **Daemon signal handling (`SIGINT`/`SIGTERM`)**: Use a small OS signal
   handler built on crates already in the tree (`libc` on Unix and `windows`
   `SetConsoleCtrlHandler` on Windows) — no new dependencies or lockfile
   changes.
2. **`threestrands daemon` when `mcp_settings.enabled` is off**: Start the MCP
   listener automatically when `daemon` runs (serving only token-authenticated
   sessions headless), while honoring all other `McpSettings` bounds (access
   level, visible accounts, domain toggles), and warn on stderr if no active
   tokens exist yet.
3. **Windows multi-profile named pipe scoping**: Fold into the daemon/CLI
   subtask (keep the legacy `\\.\pipe\threestrands-mcp-<SID>` name for the
   default profile; append a short deterministic hash of the canonical
   `data_dir` for named and `--profile-dir` profiles).

## Schema migration rule

Add `mcp_tokens` in a new migration file under `src-tauri/src/schema/` using
the **next free migration number** (look up `src-tauri/src/schema.rs` and
`src-tauri/src/schema/` at implementation time). Register it in `schema.rs`.

Table shape:

```sql
CREATE TABLE IF NOT EXISTS mcp_tokens (
    id TEXT PRIMARY KEY,
    label TEXT NOT NULL,
    token_hash TEXT NOT NULL UNIQUE,
    access_level TEXT NOT NULL CHECK(access_level IN ('read_only', 'read_organize')),
    visible_accounts_json TEXT,
    created_at TEXT NOT NULL,
    last_used_at TEXT,
    revoked_at TEXT
);
CREATE INDEX IF NOT EXISTS mcp_tokens_by_state
    ON mcp_tokens(revoked_at, created_at);
```

## Key abstractions

### `AppEventSink` (`src-tauri/src/runtime_events.rs`)

- `emit_json(&self, event: &'static str, payload: serde_json::Value)`
- `focus_window(&self) -> bool` (default `false`)
- `supports_interactive_approvals(&self) -> bool` (default `false`)
- `emit<T: serde::Serialize>` helper (method or extension trait)
- Implementations:
  - `#[cfg(desktop)] TauriEventSink`: wraps `tauri::AppHandle`, emits to the
    webview, focuses `main`, and returns `true` for
    `supports_interactive_approvals()`.
  - `BroadcastEventSink`: backed by `tokio::sync::broadcast::Sender<RuntimeEvent>`,
    used by `threestrands daemon` and headless tests; returns `false` for
    `focus_window()` and `supports_interactive_approvals()`.

### `CoreRuntime` (`src-tauri/src/core_runtime.rs`)

Owns `ProfileLock`, `ActiveProfile`, `Arc<Database>`, `AuthConfig`,
`SyncActivity`, `AccountRegistry`, `Correspondence`, `ReplicatedSync`,
`agents::Runner`, `Arc<McpHostSlot>`, `Arc<dyn AppEventSink>`, and a
`CancellationToken` for clean background teardown.

Background loops run on plain `tokio::spawn`: mail polling, draft push/pull,
outbox delivery, snooze wakeups, replicated sync, org channels, storage
maintenance, Inbox Assistants runner, and the MCP host. Desktop-only pieces
(WebView, tray, dock/taskbar badge loop, recording runtime, macOS Contacts
loop, window events, `mailto:`/`.ics` delivery) stay in `lib.rs`.

`CoreRuntime::shutdown().await` cancels background tasks, aborts poll loops,
shuts down `McpHost` (removing `mcp.sock`), stops `agents::Runner`, and
checkpoints the SQLite WAL (`database.checkpoint_on_exit()`).

### CLI surface (`main.rs` before Tauri, plus `cli_help.rs`)

- `threestrands daemon [--profile <NAME> | --profile-dir <DIR>]`
- `threestrands token create --name <LABEL> [--access read_only|read_organize] [--profile <NAME> | --profile-dir <DIR>] [--json]`
- `threestrands token list [--profile <NAME> | --profile-dir <DIR>] [--json]`
- `threestrands token revoke <ID> [--profile <NAME> | --profile-dir <DIR>]`

Offline `token` commands acquire `ProfileLock` briefly so they never race a
running instance; if locked, they exit with a clear message telling the user to
stop the running instance or use **Settings → Connected Assistants**.

## Beads decomposition and dependencies

1. **`AppEventSink` trait and backend `tokio` decoupling** *(refactor only)*:
   `src-tauri/src/runtime_events.rs`, `services.rs`, `replicated_sync.rs`,
   `agents/runner.rs`, `org_channels.rs`, `system_contacts.rs`,
   `storage_maintenance.rs`, `attachment_sharing.rs`,
   `mcp/{host,approval,tools/mod,tools/calendar}.rs`, `lib.rs`,
   `app_startup.rs`, `commands/mcp.rs`.
2. **Extract `CoreRuntime` from `lib.rs` `setup_app`** *(refactor only;
   blocked by 1)*: `src-tauri/src/core_runtime.rs`, `lib.rs`,
   `app_startup.rs`, `profiles.rs`.
3. **MCP capability-token schema, db storage, and policy** *(parallel with
   1–2)*: next free migration in `src-tauri/src/schema/`,
   `src-tauri/src/mcp/policy.rs`, `src-tauri/src/db/mcp.rs`.
4. **Token-authenticated MCP sessions and headless gating** *(blocked by 1,
   3)*: `src-tauri/src/mcp/bridge.rs`, `mcp/host.rs`, `mcp/tools/send.rs`,
   `mcp/tools/calendar.rs`.
5. **Headless `daemon` and `token` CLI subcommands plus Windows pipe scoping**
   *(blocked by 2, 4)*: `src-tauri/src/daemon_cli.rs`,
   `src-tauri/src/token_cli.rs`, `main.rs`, `cli_help.rs`,
   `mcp/transport.rs`, `mcp/host.rs`.
6. **Settings UI and Tauri commands for MCP access tokens** *(blocked by 3,
   4)*: `src-tauri/src/commands/mcp.rs`,
   `src/ConnectedAssistantsSettings.tsx`, `src/mcpSettings.ts`,
   `src/ConnectedAssistantsSettings.test.tsx`.
7. **Pending changelog entry and final integration verification** *(blocked by
   5, 6)*: `changes/core-runtime-headless-auth.md`, full `validate`.

## Testing expectations

- Keep all SQL inside `db/` and `schema/` (`db::tests::boundary`).
- Boundary tests below, at, and above every new limit in `mcp/policy.rs`.
- Confirm `mcp_tokens` is excluded from encrypted settings export and
  replicated sync.
- Duplex `rmcp` tests for valid token bypass, `read_only` write refusal,
  `read_organize` headless send/invite fast refusal, fail-closed invalid/revoked
  token handling, live revocation disconnect, and content-free audit rows
  (token label only, never secret or hash).
- Headless `CoreRuntime` integration test with `BroadcastEventSink` verifying
  listener bind, clean shutdown, socket removal, and WAL checkpoint.
- `SettingsHarness` tests for token creation/one-time reveal/revoke with
  `InlineConfirm` and help text checked via `toHaveAccessibleDescription()`.
- End-to-end headless test: mint token, start headless runtime, connect via
  `mcp` bridge with `THREESTRANDS_MCP_TOKEN`, invoke read tools, shut down
  cleanly.
