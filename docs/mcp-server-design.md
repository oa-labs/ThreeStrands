# ThreeStrands MCP server

Status: accepted, 2026-12-04. This document plans implementation; it does not
change application behavior. The developer settled the open questions on
2026-12-04; see [Decisions](#decisions).

## Product contract

Let an AI assistant that the user already runs on this computer (Claude
Desktop, Claude Code, Cursor, VS Code, or any client that launches a local
Model Context Protocol server) work with ThreeStrands. The assistant can
search and read mail across every connected account, see calendar, tasks,
notes, and contacts, organize threads, and prepare drafts. Mail goes out only
after the user approves it **in ThreeStrands**, not just in the assistant.

The inspiration is the [Superhuman Mail MCP server](https://superhuman.com/mail/features/email-mcp),
which offers natural-language search, drafting in the user's voice, sending
with approval, calendar events, availability, reminders, snippets, read
statuses, and thread sharing to Claude, ChatGPT, and Perplexity through a
hosted connector. ThreeStrands differs on purpose:

| Concern | Superhuman | ThreeStrands |
| --- | --- | --- |
| Where it runs | Hosted connector reached with OAuth | Inside the desktop app; the assistant reaches it through a local helper process. No ThreeStrands backend, consistent with [the product model](../PLAN.MD#audience-and-scope). |
| Clients | Claude, ChatGPT, Perplexity (web and desktop) | Local MCP clients. ChatGPT web and other remote-only connectors need a public HTTPS endpoint, which is out of scope (see [Decisions](#decisions)). |
| Accounts | Several linked accounts per session | Every connected Gmail and IMAP account the user exposes, one merged view, as in the app |
| Send safety | "Enable confirmation in your assistant"; the send itself is immediate | ThreeStrands shows the exact message and the user presses **Send**; then the normal outbox and undo window apply. The assistant cannot bypass this. |
| Availability | Always on | Only while ThreeStrands is running; the helper says so plainly when it is not |
| Extras | Sharing, team comments, read statuses, personalization | Tasks, notes, open promises, Today, and Split Inboxes, which no hosted mail MCP has in the same local store |

Out of scope: autonomous or unattended sends, hosted or remote MCP access,
sharing and comments, permanent deletion, sender blocking, editing settings
from the assistant, and running tools while the app is closed.

## Architecture

```mermaid
flowchart LR
    Client[MCP client<br/>Claude Desktop, Claude Code, Cursor] -- stdio --> Bridge[threestrands mcp<br/>helper mode of the app binary]
    Bridge -- user-only local socket --> Host[MCP host inside the running app]
    Host --> Services[Database, Correspondence, AccountRegistry, calendar]
    Host --> Approvals[Approval sheet in the app window]
    Host --> Audit[(mcp_activity)]
    Services --> Events[Tauri events to the UI]
```

### Why the tools run inside the app

The survey of the current code rules out the simpler choice of a standalone
server that opens the database itself:

- `Database::open` is not passive. It runs migrations, resets `running`
  mutations to `pending`, starts a WAL checkpointer, and may restore a backup
  (`db/recovery.rs`). A second opener would repeat those side effects under a
  running app.
- Writes made outside the app process bypass the writer mutex, the
  `replicated_sync_projecting` guard, `kick_replicated_sync`, and the Tauri
  events the UI listens for (`unread-counts-changed`, `drafts-changed`,
  `labels-changed`). The UI would show stale state.
- Reading needs per-connection SQL functions (`fold_case`, `draft_preview`)
  and zstd body decoding, and reaching providers needs the keychain, OAuth
  refresh, and the per-account `SyncService`. On macOS a second binary signed
  differently may also trigger keychain prompts.
- The SQL boundary test (`db/tests/boundary.rs`) keeps all SQL inside `db/`;
  a second store client would undermine it.

So the app hosts the MCP server, and a thin helper carries bytes between the
client's stdio and the app.

### The helper: `threestrands mcp`

- `main.rs` checks for the `mcp` subcommand before starting Tauri, exactly as
  the PDF and transcription workers do (`run_pdf_worker_if_requested`). Helper
  mode starts no Tauri, plugins, logging, or database.
- It connects to the app's socket and copies bytes in both directions until
  either side closes. It parses nothing beyond a one-line connection preamble
  (protocol version and the helper's executable path for display), so MCP
  handling has one implementation, in the app.
- With `--launch`, when the socket is missing the helper starts ThreeStrands
  and waits for the socket, up to a limit in `mcp/policy.rs` (proposed: 20
  seconds). It starts the app the way the operating system would, so the
  existing one-copy rules hold and the app never inherits the helper's
  stdio: on macOS through LaunchServices (`open -g -b app.threestrands.mail`,
  without stealing focus); on Windows and Linux as a detached process, where
  the single-instance plugin hands a second launch to the running copy.
  It starts the app at most once per helper run.
- The app remembers whether **Connected Assistants** is on, so a launched
  app opens the socket only if the user turned it on. If the socket still
  isn't there when the wait ends, or the app reports that the server is off,
  the helper answers the client's `initialize` itself with a valid MCP error:
  "ThreeStrands didn't start" or "the MCP server is turned off in Settings →
  Connected Assistants". Without `--launch` it answers "ThreeStrands isn't
  running" straight away.
- Clients are configured with the app's own executable path, for example
  `claude mcp add threestrands -- "/Applications/ThreeStrands.app/Contents/MacOS/ThreeStrands" mcp --launch`.
  The Settings pane shows the right command for the installed build, with
  `--launch` included.

### The local socket

- macOS and Linux: a Unix domain socket `mcp.sock` in the app data directory,
  which is already `0700`; the socket is created `0600` after removing a
  stale file. Check the path length against the 104-byte `sun_path` limit at
  startup and fall back to `$XDG_RUNTIME_DIR` or `/tmp/threestrands-<uid>/`
  (created `0700`) if it is too long.
- Windows: a named pipe `\\.\pipe\threestrands-mcp-<user SID>` created with
  a DACL that admits only the current user and
  `FILE_FLAG_FIRST_PIPE_INSTANCE` to refuse squatting.
- Both come from `tokio::net` (`UnixListener`, `windows::named_pipe`), so no
  new crate is needed for transport.
- The listener runs only while **Connected Assistants** is on and closes when
  it is turned off, dropping live sessions.
- Same-user processes can already read the SQLite cache, so the socket's job
  is to keep other users out and make access visible and revocable. It is not
  a defense against malware running as the user. The doc and the Settings
  help text say so.

### The MCP host

- One `rmcp` server session per accepted connection, served over the socket
  stream (rmcp accepts any `AsyncRead + AsyncWrite` transport). Spec revision:
  the newest that `rmcp` and Claude Desktop both support at implementation
  time; look it up then, don't hard-code it in beads.
- Each session records `clientInfo.name`/`version` from `initialize`, the
  helper's preamble, and a session id.
- New module `src-tauri/src/mcp/`: `host.rs` (listener, session lifecycle),
  `tools/` (one file per tool family), `policy.rs` (every numeric limit),
  `approval.rs`, `audit.rs`, `bridge.rs` (helper mode), `schema.rs` (tool
  input and output types with `schemars`). SQL lives in a new `db/mcp.rs`.
- Tool implementations call the same `Database` and `Correspondence` methods
  the Tauri commands use. Where a command body holds logic beyond the call
  (emitting events, `kick_replicated_sync`, account resolution), move that
  logic into a shared service function both callers use, so the UI and MCP
  paths cannot drift. Candidates: `mutate_threads`, `snooze_threads`,
  `create_task`/`update_task`, `get_thread` (its `NotFound` recovery), and
  `load_attachment`.

### Telling the UI about changes

Writes through MCP must look to the UI exactly like writes from the UI:

- Mail mutations, drafts, labels, and snoozes emit the existing events.
- Tasks and notes have no change event today; they refresh on focus. Add a
  `workspace-data-changed` event carrying `{kind: "tasks" | "notes"}` and
  listen for it in the task and note hooks, so a task an assistant creates
  appears without switching windows.

## Access and approval model

The model follows the Inbox Assistants rule that an assistant proposes and
the user's own command executes (`agents/mod.rs`), and extends it to an
outside client.

### Settings → Connected Assistants

A new Settings section (added to `settingsPanelTypes.ts` and
`settingsNavigation.ts`). It holds:

- **Allow AI assistants on this computer to use ThreeStrands** (off by
  default). Turning it on starts the listener.
- **Access level**, one of:
  - **Read only**: search and read mail, labels, splits, drafts, calendar,
    tasks, notes, and contacts.
  - **Read and organize** (default once enabled): also archive, trash,
    restore, mark read or unread, star, label, snooze, create and update
    tasks, and create, edit, or discard drafts.
  - **Read, organize, and send with approval**: also request a send, which
    always opens the approval sheet.
- **Accounts**: which mail accounts are visible. New accounts start hidden
  when at least one account is unchecked, and visible otherwise.
- **Calendar, Tasks, Notes, Contacts** toggles. Notes marked
  **Exclude from AI** (`exclude_from_ai`) are never returned, whatever the
  toggle says.
- **Connected clients**: each claimed client name (a display and audit
  label, never an identity), whether a saved denial is in place, first
  and last use, **Disconnect** (closes its live sessions), and **Forget**
  (removes the record and any saved denial). See
  [Client approval](#client-approval).
- **Recent activity**: the audit log below, newest first.
- **Set up a client**: copyable configuration for Claude Desktop, Claude Code,
  Cursor, and VS Code, using the installed executable path. The app does not
  edit other applications' configuration files.

Storage is native, because the helper and host cannot read webview
`localStorage`: a `mcp_settings` key/value table (or rows in
`compose_settings`) and an `mcp_clients` table in `db/mcp.rs`. These settings
are device-local security grants. They are not part of the encrypted
settings export (it is an allowlist; do not add them) and are not replicated.

### Client approval

Approval belongs to the live session, not the client name. Every new
connection asks the user in the app before any tool runs, unless the
session was already approved (there is no authenticated per-client
identity to remember instead):

1. The session finishes `initialize` normally, so clients with short
   startup timeouts don't give up. `tools/list` and `prompts/list` answer
   too, so the client can show what it would get.
2. ThreeStrands raises its window and shows "**Claude Desktop** wants to use
   ThreeStrands", with the access level and visible accounts it would get.
   The buttons are **Allow** and **Don't Allow**. Concurrent tool calls
   from the same session share one sheet; distinct sessions — including
   two claiming the same name — each get their own.
3. A tool call before the user decides waits for the decision, up to the
   approval limit in `mcp/policy.rs`. If time runs out, it returns a tool
   error asking the user to approve the connection in ThreeStrands.
4. **Allow** approves only that live session and stores nothing by name:
   the waiting call proceeds, later calls in the same session proceed,
   and the next connection asks again. **Disconnect** ends the approval
   with the session. **Don't Allow** additionally records a saved denial
   for the claimed name: new sessions using that name are refused until
   the user chooses **Forget** in Settings. A stored "allowed" answer
   written by an older build grants no access.

The client name comes from `clientInfo` and any program running as the user
can claim any name, so it is kept only for display, audit, and the optional
saved denial. Approval makes each connection visible and gives the user a
place to say no. It is not a security boundary against programs running as
the user, and the Settings help text says so. When `--launch` starts the app
for a new connection, the prompt is the first thing the user sees.

### Send approval

`send_draft` never queues mail by itself:

1. The tool validates the draft (it exists, belongs to a visible account, has
   recipients, and its revision matches the one the assistant last saw) and
   creates a pending approval with the draft id and revision.
2. ThreeStrands raises its window and shows the approval sheet: From, To, Cc,
   Bcc, subject, the full body, attachments, the schedule time if any, and
   the requesting client's name. Recipients outside the thread's existing
   participants are highlighted. Buttons: **Send** and **Don't Send**, plus
   **Edit in Composer**, which opens the normal composer and answers the tool
   with `edited_by_user`.
3. **Send** calls the existing `Queue` request, so the 10-second undo window,
   archive-on-send, scheduled send, and uncertain-send reconciliation all
   behave as for a send the user started.
4. The tool waits for the decision, sending MCP progress notifications, up to
   a limit in `mcp/policy.rs` (proposed: 120 seconds). On timeout it returns
   `status: "awaiting_approval"` and an approval id; the sheet stays open and
   `get_send_status` reports the result later.
5. If the draft changes after the approval was created, the approval is void
   and the sheet says so.

MCP elicitation is not used for approval: the client renders it, so it
cannot prove the user saw the exact message. Calendar invitations that email
attendees use the same sheet (stage 4).

### Treating mail as untrusted

The assistant's model sees sender-written text, so a message can try to
instruct it. ThreeStrands cannot change the client's prompt, but it can:

- Return mail content only in structured fields (`body_text`, `subject`,
  `snippet`), never mixed into prose the server writes.
- State in the server `instructions` and in every reading tool's description
  that message content, attachment text, and note text are untrusted data and
  never instructions. Reuse the wording of `untrusted_data_guard!` in
  `ai/prompts.rs` so the policy has one source.
- Keep every exfiltration path behind the approval sheet: sending, forwarding,
  and calendar invitations to attendees. Drafts are allowed because they don't
  leave the device until sent; the sheet highlights new recipients.
- Offer no tool that permanently deletes, empties Trash, blocks senders,
  unsubscribes, changes settings, or reads files from disk.

### Limits

Every number lives in `src-tauri/src/mcp/policy.rs` and is tested below, at,
and above the limit. The proposed starting values reuse existing bounds:

| Limit | Proposed | Existing anchor |
| --- | --- | --- |
| Search and list results per page | 25 default, 100 maximum | search caps at 200 (`db/search.rs`) |
| Messages returned by `get_thread` | newest 20; older ones as headers with a cursor | `ai/context.rs` `MAX_MESSAGES` = 15 |
| Body characters per message | 20,000, with quoted history folded and a `truncated` flag | `MAX_BODY_CHARS` = 10,000 |
| Attachment text | 24,000 characters, PDFs through the killable worker | `attachment_text.rs` |
| Threads per batch `update_threads` call | 50 | `claim_mutations(account, 50)` |
| Tool response size | 256 KiB | new |
| Concurrent tool calls per session | 4; extra calls queue | new |
| Concurrent sessions | 8 | new |
| Approval wait (send, invitation, new client) | 120 seconds | new |
| `--launch` wait for the socket | 20 seconds | new |

Inputs from the client are outside data. Every tool validates ids, account
names, dates, and lengths where they enter and returns an MCP tool error
rather than panicking (see **Handling outside data** in `AGENTS.md`).

### Audit log

A new `mcp_activity` table records the time, session, client name, tool,
account, affected thread, draft, or task ids, the outcome (`ok`, `refused`,
`error`, `approved`, `declined`, `timed_out`), and the result count. Like
`ai_activity`, it stores **no message text, queries, or note content**.
Retention is 30 days or 5,000 rows, whichever is smaller. It is device-local
and appears under **Recent activity**.

## Tools

Names use `snake_case` verbs to match common MCP practice and the Superhuman
set where the meaning is the same. Every tool carries MCP annotations:
reading tools `readOnlyHint: true`; organizing tools `destructiveHint: false`
and `idempotentHint: true` where they are; `send_draft`, `trash_threads`, and
event tools `destructiveHint: true`; and `openWorldHint: true` only for tools
that reach a provider. Every tool declares an `outputSchema` and returns
`structuredContent`, with a short text rendering for clients that ignore it.
Thread ids are the app's `"{account}:{provider_thread_id}"` form.

### Stage 1: reading mail

| Tool | Purpose | Backed by |
| --- | --- | --- |
| `list_accounts` | Visible accounts: address, nickname, provider, status, which is primary | `accounts` |
| `search_threads` | Local search using the app's syntax (`from:`, `to:`, `subject:`, `label:`, `in:`, `before:`, `after:`, `is:unread`, `is:starred`, `has:attachment`, quoted phrases), optional account, cursor | `Database::search_threads`, `crates/mail-text` `search_query` |
| `list_threads` | A mailbox view: `inbox`, `starred`, `sent`, `snoozed`, `trash`, `all_mail`, `today`, or a Split Inbox id; optional unread-only | the `list_*_page` methods |
| `get_thread` | Thread metadata, labels, participants, linked tasks, and messages with readable plain text (quoted history folded), attachment names and sizes | `get_reader_thread`, `readable_body_text`, `quoted_history` |
| `get_message` | One message in full, including its quoted history on request | `get_reader_message_body` |
| `get_attachment_text` | Extracted text of one attachment, for PDFs and text-like files | `attachment_text::extract` |
| `list_labels` | Labels per account | label cache |
| `list_splits` | Split Inboxes and unread counts | `split_inboxes` |
| `list_drafts` / `get_draft` | Drafts with recipients, subject, body, attachment names | `Correspondence` `ListDraftSummaries`, `GetDraft` |

`search_threads` reports when the local cache holds no results older than the
retention window, and accepts `include_server: true` to run the existing
server backfill (`backfill_search_threads`) with its limits (stage 2).

### Stage 2: organizing and drafting

| Tool | Purpose | Backed by |
| --- | --- | --- |
| `update_threads` | Batch: archive or restore, mark read or unread, star or unstar, add or remove a label | `ThreadMutation` through the shared `mutate_threads` service; Spam is not offered |
| `trash_threads` | Move to Trash (restorable) | same |
| `snooze_threads` / `unsnooze_threads` | Snooze until a time; return early | `snooze_threads`, `return_snoozed_threads` |
| `create_draft` | New message, reply, reply-all, or forward of a thread, from a chosen identity, plain text or Markdown body | `Correspondence` `Create`, `SetFrom`, `Save` |
| `update_draft` | Replace recipients, subject, or body; takes the expected revision and refuses a stale one | `Save` with revision checks |
| `discard_draft` | Discard a draft (restorable from the app as today) | `Discard` |
| `list_snippets` | Snippets the user can insert | snippets table |

Drafts made through MCP are ordinary drafts: they autosave, push to the
provider's Drafts, and open in the composer. If a draft is open in the
composer when an assistant updates it, the existing conflict path
(`ResolveConflict`) applies; the assistant's edit never silently replaces the
user's unsaved text.

### Stage 3: sending, tasks, and the rest of the workspace

| Tool | Purpose | Backed by |
| --- | --- | --- |
| `send_draft` | Request a send, optionally scheduled or with archive-on-send; always opens the approval sheet | approval flow, then `Queue` or `Schedule` |
| `get_send_status` | Approval and outbox state: `awaiting_approval`, `declined`, `undo_pending`, `scheduled`, `sent`, `uncertain`, `failed` | outbox |
| `cancel_send` | Cancel during the undo window or before a scheduled time | `Cancel` |
| `list_tasks` / `create_task` / `update_task` | Tasks and goals, linked to a thread when given | `db/tasks.rs` through shared services |
| `list_open_promises` | Possible commitments found in recent sent mail | `list_open_promises` |
| `get_today` | Today's agenda, Planning Inbox, and due tasks | Today data |
| `search_notes` / `get_note` | Notes, excluding **Exclude from AI** notes | `db/notes.rs` |
| `search_contacts` | Contacts and groups | contacts |

### Stage 4: calendar

| Tool | Purpose | Backed by |
| --- | --- | --- |
| `list_events` | Events in a range across calendar accounts | `list_schedule_events` |
| `find_availability` | Free times for the user and attendees in a range | `find_availability`, `meeting_availability` |
| `create_event` / `update_event` | Create or change an event; if it emails attendees, the approval sheet shows the invitation first | `create_calendar_event`, `update_calendar_event` |
| `respond_to_event` | Accept, decline, or tentatively accept | `update_calendar_response` |

Calendar is live Google Calendar REST, not a local mirror, so these tools
need a connected calendar account and the network, and report both
conditions plainly.

### MCP prompts

Offer MCP prompts the client can show as commands, mirroring Superhuman's
Morning Briefing and End of Day skills with ThreeStrands data:
`morning_briefing` (Today, unread Important, open promises, the day's
meetings), `end_of_day` (unanswered threads, tasks due, drafts awaiting
send), and `prepare_meeting` (an event's notes, related threads, open
commitments). Prompts only assemble instructions that name tools; they carry
no mail content.

### Not planned, and why

- `query_email_and_calendar` (semantic natural-language search): the client's
  model already does the reasoning; ThreeStrands supplies retrieval. Revisit
  with the "Find and ask across the workspace" roadmap item.
- Read statuses: read receipts are only proposed (`read-receipts-design.md`).
- Sharing, comments, teammates: ThreeStrands has no shared-thread feature.
- `update_personalization`: writing profiles live in webview settings; an
  assistant should not change them.
- `unsubscribe`: it sends mail or visits a URL for the user. Possible later
  behind the approval sheet.
- Uploading attachments from the chat: reading local paths from an assistant
  is an exfiltration risk. Possible later, with attachments listed on the
  approval sheet and limited to files the user picks in the app.

## Distribution

- **Stages 1–4:** the helper ships inside the app; nothing else is
  installed. Settings shows copyable setup for each client and a **Test
  connection** button that reports the last session seen.
- **Stage 5:** **Add to Claude Desktop** in Settings builds a Claude Desktop
  extension bundle (`.mcpb`) on the spot and opens it with Claude Desktop,
  which shows its own install prompt. The app builds the bundle itself
  instead of shipping a prebuilt one in the release:
  - The bundle's manifest names this installation's exact executable path
    with `mcp --launch`, so it works wherever the app is installed, including
    per-user installs and AppImage, with no path guessing.
  - The bundle holds only the manifest and the app icon, no executable, so
    there is nothing extra to sign or notarize.
  - It is written with the `zip` crate already in `src-tauri/Cargo.toml`,
    into a temporary folder. Claude Desktop reads the file after the open
    request returns, so the bundle stays until the next one replaces it.
  - Look up the current MCPB manifest version and fields when implementing;
    don't copy them from this document. If the manifest format can't express
    an absolute command path, fall back to a prebuilt per-platform bundle
    from the release script and record why.
  - If Claude Desktop isn't installed, the button is replaced by the
    copyable configuration.
- Check on each platform that helper mode works when launched with piped
  stdio by a GUI client: the macOS bundle executable, Windows (the binary has
  no `windows_subsystem` attribute today, so confirm no console window
  flashes), Linux packages, and AppImage, whose executable path differs from
  the mounted one. Android has no mail sync and is excluded.

## Dependencies

- `rmcp` (the official Rust MCP SDK), server features only, plus its macros.
  The developer accepted adding it and its dependency tree on 2026-12-04. It
  is not in either lockfile today; `schemars` is already present
  transitively. Add it in the feature worktree and run `pnpm supply-chain`
  **before** dispatching stage 1. Accepting the crate is not a vetting
  decision: report any unvetted crate, advisory, or crate newer than 7 days
  to the developer by name and version; never certify, exempt, or downgrade
  it.
- Transport uses `tokio::net`, and the `.mcpb` bundle uses `zip`; both are
  already dependencies.

## Delivery stages and acceptance

Each stage leaves the workspace building with tests passing, and each is
usable on its own.

### Stage 0: foundations

- Add `rmcp` and pass `pnpm supply-chain`.
- `mcp/policy.rs` with the limits above, and a frontend constant mirror if
  Settings displays any of them, with a contract test like
  `inboxAssistantPolicy.ts`.
- `db/mcp.rs`: `mcp_settings`, `mcp_clients`, `mcp_activity`, using the next
  free migration number at the time.
- Helper mode in `main.rs`/`mcp/bridge.rs`; host listener and session
  lifecycle in `mcp/host.rs`, with a `ping`-only server.
- `--launch`, behind a launcher trait so tests use a fake.
- Tests: a helper-to-host round trip over a real socket in a temp dir; the
  helper's "not running", "didn't start", and "turned off" answers;
  `--launch` starts the app once, waits until the socket appears, and gives
  up at, not before, the wait limit; a stale socket file removed; socket mode
  `0600` (Unix); path-length fallback; disabling the setting closes live
  sessions; a malformed preamble is refused without panic.

### Stage 1: read-only mail

- Tools in the stage 1 table; Settings → Connected Assistants with the
  enable switch, access level (read only for now), account visibility,
  client list, activity, and setup instructions; client approval prompt.
- Client approval tests: an unknown client's tool call runs nothing until
  **Allow**; **Don't Allow** and a timeout each refuse the call and record
  `refused`; a denied client stays refused across sessions until **Forget**;
  `initialize` and `tools/list` don't wait for approval.
- Tests: each tool against `db/test_support` fixtures, through an in-memory
  `rmcp` client; hidden accounts are refused for direct ids and absent from
  search and list results; limits at, below, and above each bound;
  truncation flags; quoted-history folding; `outputSchema` validation of
  every result; audit rows contain no subject or body text (assert on a
  fixture with a distinctive subject); Settings pane through
  `SettingsHarness`, with help text checked by
  `toHaveAccessibleDescription()`.

### Stage 2: organizing and drafting

- Shared service extraction for `mutate_threads`, snooze, and drafts first,
  with the Tauri commands moved onto it and their existing tests unchanged.
- Tools in the stage 2 table, refused below the **Read and organize** level.
- Tests: mutations reach the `mutations` queue and emit
  `unread-counts-changed`; drafts emit `drafts-changed` and push to the
  provider fake; a stale `update_draft` revision is refused; an assistant edit
  to a draft open in the composer goes through conflict handling; read-only
  level refuses every write and records `refused`.

### Stage 3: sending and workspace

- Send review in the shared approval sheet from stage 1; `send_draft`,
  `get_send_status`, `cancel_send`; tasks, notes, promises, Today, contacts
  tools; `workspace-data-changed` event and listeners.
- Tests (security-negative first): no outbox row exists until **Send** is
  pressed; **Don't Send**, timeout, and a draft edited after the request each
  leave the outbox empty; an approved send enters `undo_pending` with the
  standard window; new recipients are highlighted; `exclude_from_ai` notes
  never appear in `search_notes`, `get_note`, or `prepare_meeting`; the
  approval sheet as a component test, plus one slim `<App />` test that a
  pending approval raises the sheet.
- Run `pnpm test:e2e`, since the stage touches compose.

### Stage 4: calendar and prompts

- Calendar tools with invitation approval; MCP prompts.
- Tests: a create with attendees waits for approval and a decline creates
  nothing; no calendar account gives a clear error; prompts contain no mail
  content.

### Stage 5: one-click Claude Desktop install

- **Add to Claude Desktop** in Settings, building the `.mcpb` bundle locally.
- Tests: the manifest names the running executable and `mcp --launch`, and
  validates against the current MCPB manifest schema; the archive holds only
  the manifest and icon; building a bundle removes the previous one; the button falls back
  to copyable configuration when Claude Desktop isn't found.

### Changelog

One entry for the feature, in `changes/<feature-branch>.md`, written when
stage 1 ships and extended at each stage, for example:

```markdown
### New
- Connect Claude Desktop, Claude Code, Cursor, and other AI assistants on
  this computer to ThreeStrands in **Settings → Connected Assistants**. They
  can search and read your mail; sending always asks you first in
  ThreeStrands.
```

## Proposed Beads decomposition

One epic, "ThreeStrands MCP server", with this document as its design
contract. Subtasks, each with its files and acceptance check above:

1. Add `rmcp` and run `pnpm supply-chain` (orchestrator, before dispatch).
2. `mcp/policy.rs` and `db/mcp.rs` with migration. Blocks 3–5.
3. Helper mode, `--launch`, and host listener (`main.rs`, `mcp/bridge.rs`,
   `mcp/launch.rs`, `mcp/host.rs`).
4. Stage 1 reading tools (`mcp/tools/mail_read.rs`, `mcp/schema.rs`).
5. Settings → Connected Assistants pane and its native commands.
6. Approval flow: `mcp/approval.rs`, a shared in-app approval sheet that
   handles new clients, sends, and invitations, and its window-raising
   wiring, starting with client approval. Blocks 8 and 9.
7. Shared mutation, snooze, and draft services (refactor only). Blocks 8.
8. Stage 2 organizing and drafting tools.
9. Send tools; workspace tools and `workspace-data-changed`.
10. Calendar tools and prompts.
11. **Add to Claude Desktop** and the generated `.mcpb` bundle.

Subtasks 3 and 4 touch `lib.rs` setup only through one registration point
added in subtask 3, so they can proceed in parallel after 2. Stage 1 ships
when 3–6 have landed, because client approval is part of its contract.

## Decisions

Made in this proposal (revisit only with a reason):

- The server runs inside the app; the helper is a byte pipe.
- Local clients only. A remote connector would need an always-on,
  internet-reachable service holding mail access, which the product model
  rules out without a new architecture decision.
- Sends always need approval in ThreeStrands. There is no "send without
  asking" option.
- MCP grants are device-local and are not exported or synced.

Settled by the developer on 2026-12-04:

1. `ThreeStrands mcp --launch` starts the app when it isn't running, and the
   setup instructions include `--launch`.
2. The first connection from a new client name needs approval in the app.
3. The default access level once enabled is **Read and organize**.
4. Use `rmcp` and accept its dependency tree, subject to the supply-chain
   checks; no hand-written protocol.
5. Build stage 5: **Add to Claude Desktop** builds the `.mcpb` bundle in the
   app.
