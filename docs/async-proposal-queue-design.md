# Async Proposal Queue Design

Follow-up epic to `docs/core-runtime-headless-auth-design.md` and
`docs/agent-domain-tools-design.md` (roadmap in `docs/headless-agentic.md`).
Adds a durable, device-local **Async Proposal Queue** (`mcp_proposals`,
migration `v169`) that lets headless and interactive MCP assistants stage
outbound actions (`send_draft`, attendee-emailing `create_event` /
`update_event`) via `stageForReview: true` without raising a window or timing
out at 120 seconds, and unifies reviewing and approving those proposals inside
the **Inbox Assistants** workspace (`src/AgentsWorkspace.tsx`).

Zero new crate or npm dependencies. Zero CSS edits. Zero changes to
`McpAccessLevel` or `mcp_tokens` (capability tokens remain capped at
`read_only` / `read_organize`).

## Security and Privacy Invariants

1. **No blind unattended sends**: Interactive `send_draft` and
   attendee-emailing `create_event` / `update_event` remain gated by
   `ReadOrganizeSend` and interactive desktop approval. Passing
   `stageForReview: true` works at `ReadOrganize` because it only writes a
   pending local proposal row — nothing is queued to the outbox or sent to
   calendar attendees until a human explicitly approves it in **Inbox
   Assistants**.
2. **No MCP approval tool**: There is intentionally NO `approve_proposal` MCP
   tool. Approval happens exclusively via desktop Tauri
   `mcp_resolve_proposal`. MCP callers may only `list_proposals`,
   `get_proposal`, `cancel_proposal` (pending MCP proposals only), and
   `list_inbox_assistants`.
3. **Device-local, non-replicated, non-exported**: `mcp_proposals` lives in
   local SQLite only, outside the encrypted settings export allowlist and
   replicated sync (guarded by `transfer::tests::mcp_proposals_never_enter_the_settings_export`).
4. **Re-check at approval time + single execution**: Approving a `send_draft`
   proposal re-checks draft existence, revision, and recipients via the shared
   `execute_send` helper. Approving a calendar update re-checks the event
   snapshot via the shared `execute_calendar_invitation` helper. An in-process
   `ProposalExecutionGuard` plus atomic `WHERE state = 'pending'` SQL
   transitions prevent double-sends and double-creates.
5. **Account visibility & indistinguishability**: `list_proposals`,
   `get_proposal`, `cancel_proposal`, and `list_inbox_assistants` scope
   strictly to `visible_task_owner_ids()` (MCP proposals) and
   `visible_account_ids()` (Inbox Assistant proposals). Missing and hidden
   proposals answer identically with `"proposal not found"`.
6. **Bounds & lifecycle**: At most `MAX_PENDING_PROPOSALS = 50` pending rows;
   pending rows expire after `PROPOSAL_EXPIRY_DAYS = 7` (lazily on read/write);
   resolved rows are pruned after `PROPOSAL_RETENTION_DAYS = 30` or past
   `MAX_PROPOSAL_ROWS = 500`; optional `reason` is capped at
   `MAX_PROPOSAL_REASON_CHARS = 500`.
7. **Safe desktop review UX**: **Send** / **Send Invitation** buttons in
   `McpProposalDetail` arm after `APPROVAL_ARMING_DELAY_MS` (700 ms). Keyboard
   shortcuts `e` and `Enter` never approve or send an MCP proposal; `x`
   declines it.
8. **SQL boundary**: All SQL lives strictly inside `src-tauri/src/db/`. Stack
   `#[cfg(test)]` and `#[cfg(desktop)]` separately.

## Schema (`v169`)

`src-tauri/src/schema/v169.rs` creates `mcp_proposals`:
- `id TEXT PRIMARY KEY`
- `kind TEXT CHECK(kind IN ('send_draft', 'calendar_create', 'calendar_update'))`
- `state TEXT CHECK(state IN ('pending', 'approved', 'declined', 'edited_by_user', 'voided', 'failed', 'canceled', 'expired'))`
- `account_id`, `client_name`, `client_version`, `token_id`, `token_label`
- `title`, `summary`, `reason`
- `payload_json`, `result_json`, `error`
- `created_at`, `updated_at`, `expires_at`, `resolved_at`
- Indexes: `mcp_proposals_by_state(state, created_at DESC)`,
  `mcp_proposals_by_account(account_id, state, created_at DESC)`

## Components and Waves

- **Wave 1 (`.1`)**:
  - `src-tauri/src/db/mcp_proposals.rs`: durable CRUD, lazy expiry, pending cap,
    pruning, case-insensitive SQL scoping, atomic cancel & transition.
  - `src-tauri/src/db/agents.rs`: `list_inbox_agent_proposals_for_accounts` and
    `get_inbox_agent_proposal_for_accounts`.
  - `src-tauri/src/mcp/tools/calendar.rs`: extract shared
    `execute_calendar_invitation` helper used by both interactive and async
    paths.
  - `src-tauri/src/services/proposals.rs`: `MCP_PROPOSALS_CHANGED_EVENT`,
    `emit_proposals_changed`, `ProposalExecutionGuard`, and
    `resolve_mcp_proposal`.
  - `src-tauri/src/transfer/tests.rs`: settings-export exclusion test.
- **Wave 2 (`.2` — MCP staging & 4 proposal tools)**:
  - `send_draft`, `create_event`, `update_event`: optional `stageForReview` and
    `reason` inputs (`ReadOrganize`), returning `proposalId` and
    `status: "staged_for_review"`. `get_send_status` and `cancel_send` fall back
    to staged `send_draft` proposals when not in live `ApprovalRegistry`.
  - `src-tauri/src/mcp/tools/proposals.rs`: `list_proposals` (`ReadOnly`),
    `get_proposal` (`ReadOnly`), `cancel_proposal` (`ReadOrganize`),
    `list_inbox_assistants` (`ReadOnly`).
- **Wave 2 (`.3` — Tauri commands & unified UI)**:
  - `src-tauri/src/commands/mcp.rs` + `src-tauri/src/lib.rs`:
    `ProposalExecutionGuard` on `AppState`, `mcp_list_proposals`,
    `mcp_resolve_proposal`.
  - `src/mcpSettings.ts`, `src/useInboxAgents.ts`, `src/McpProposalDetail.tsx`,
    `src/AgentsWorkspace.tsx`, `src/App.tsx`: unified queue in **Inbox
    Assistants** with `"Connected Assistants"` filter, live refresh on
    `mcp-proposals-changed`, arming delay, `(new)` recipient chips, **Edit in
    Composer**, and safe keyboard handling.
- **Final (`.4`)**:
  - `src-tauri/src/mcp/host/duplex_tests.rs`: 55 tools (33 read-only) + end-to-end
    headless `read_organize` token stage/list/get/cancel duplex test.
  - `changes/async-proposal-queue.md` + full `validate`.
