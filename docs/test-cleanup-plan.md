# Test suite cleanup plan

**Status:** Done. All 13 chunks landed by 2026-11-30. All decisions are
settled. Based on an audit of the whole suite on 2026-11-29 at
commit `db78624a`.

This plan turns that audit into chunks of work. Each chunk is one branch, sized
to land on its own, and ordered so the risky items go first. Follow the
**Testing** rules in [AGENTS.md](../AGENTS.md) for every chunk. They decide
which tests can move, which can go, and what must never be weakened.

## Where the suite stands

| Suite | Tests | Wall time | Result |
| --- | --- | --- | --- |
| Frontend (`pnpm test`) | 5,096 in 329 files | 59 s | all pass |
| Rust, `src-tauri` (`cargo test`) | 3,024 | 504 s (`db::` alone: 194 s) | all pass |
| Rust crates (`cargo test --workspace`) | ~330 | not timed | not run in the audit |
| Playwright (`tests/e2e`, `tests/site`) | 14 + 1 spec files | not run | not run in the audit |

After the cleanup, `pnpm test` runs 5,392 tests and `cargo test` in
`src-tauri` runs 3,049 in about 93 s. All pass, as do 249 e2e tests and the
site tests.

The suite is healthy overall:

- There are no `.skip`, `.only`, `.todo`, or commented-out tests.
- Every Rust `#[ignore]` is a documented regenerator or an environment-bound
  smoke test.
- Settings transfer has a frozen fixture for every export format, v1 to v5,
  and each still imports.
- The sync-envelope golden vectors are all referenced.
- The email rendering security negatives are strong.
- No frontend test takes longer than 2.1 s.

The work below is mostly targeted:

- 3 production bugs the audit turned up
- tests that will start failing on a date or at certain hours
- CI gaps
- about 60 duplicate or can't-fail tests
- tests at the wrong level
- missing coverage of failure paths that could lose data

## How to use this plan

- **One chunk, one branch.** Name the branch after the chunk, for example
  `test-cleanup-time-bombs`. Tick the chunk off in the table below when it
  lands.
- **Line numbers are as of `db78624a`.** They will drift, so every item also
  names the test or function. Search by name.
- **Moving a test is not deleting it.** Before you delete an App-level or
  duplicate test, confirm that each of its assertions exists at the lower
  level or lands there in the same change. If the higher test was the only
  check that a button, shortcut, or setting reaches its code, keep a slim
  wiring test.
- **Never weaken security, settings-transfer, or rendering invariants.** This
  plan never asks you to. If an item seems to, stop and ask.
- **Changelog:** only chunk 1 changes what users can notice. The others are
  test-only and need no `changes/` entry.

## Chunks at a glance

| # | Chunk | Why | Size | Status |
| --- | --- | --- | --- | --- |
| 1 | [Production bugs found by the audit](#1-production-bugs-found-by-the-audit) | security and correctness | S | ☑ |
| 2 | [Tests that will start failing](#2-tests-that-will-start-failing) | first failure about 2027-02-12 | S | ☑ |
| 3 | [Personal data in fixtures](#3-personal-data-in-fixtures) | privacy | XS | ☑ |
| 4 | [CI coverage and the command contract](#4-ci-coverage-and-the-command-contract) | suites that never run | M (decided) | ☑ |
| 5 | [Test hygiene and run noise](#5-test-hygiene-and-run-noise) | false passes, warnings | S | ☑ |
| 6 | [Data-safety coverage (frontend)](#6-data-safety-coverage-frontend) | untested failure paths | M | ☑ |
| 7 | [Data-safety coverage (Rust)](#7-data-safety-coverage-rust) | retries, migrations | M | ☑ |
| 8 | [Slim the App-level tests](#8-slim-the-app-level-tests) | CI time, duplicates | L (split in two) | ☑ |
| 9 | [Email rendering test structure](#9-email-rendering-test-structure) | boundary gaps, 4.7 s test | M | ☑ |
| 10 | [Frontend helpers and can't-fail tests](#10-frontend-helpers-and-cant-fail-tests) | maintenance | M | ☑ |
| 11 | [Rust test infrastructure and speed](#11-rust-test-infrastructure-and-speed) | 504 s run, copy-paste | M | ☑ |
| 12 | [Mobile app tests](#12-mobile-app-tests) | untested sync screen | S | ☑ |
| 13 | [End-to-end, site, and script tests](#13-end-to-end-site-and-script-tests) | fixed waits, brittle checks | S | ☑ |

Chunks 1–3 are independent and small; do them first, in any order. Chunk 4
needs your decisions before an agent starts. Chunks 5–13 can run in parallel
worktrees, with two exceptions:

- Do chunk 5 before chunk 8, because both touch `App.test.tsx`.
- Do chunk 6 before chunk 10, because both touch `Composer.test.tsx`.

---

## 1. Production bugs found by the audit

Each fix ships with a test that fails before the fix.

1. **Snippet `{first_name}` puts sender HTML into outgoing mail.**
   `firstNameFromRecipient` in `src/snippets.ts:18` takes the first word of the
   To display name. On a reply, the original sender controls that name.
   `renderSnippetBody` substitutes it without escaping, and
   `ComposeBodyEditor.tsx:626` inserts the result with `insertHtmlAtRange`
   (`richText.ts:635`). A display name with no spaces, such as
   `<a/href=https://x>`, becomes markup in the user's reply.
   - Fix: escape substituted values in `renderSnippetBody`. The snippet body
     stays HTML; only the variable values are text.
   - Tests: add security-negative cases to `snippets.test.ts` (tags,
     attributes, entities, a name that is only markup). Inserting a snippet has
     no test at any level, so also add one Composer-level test: Mod+; opens the
     picker, the snippet is inserted at the caret, and `{first_name}` is
     filled.
2. **Duplicate React keys in sender checks.** In `src/SenderSections.tsx:313`,
   `TrustDetails` and `SenderFeedback` are siblings in one fragment, and both
   use `key={message.id}`. This causes the 548 duplicate-key warnings in every
   `pnpm test` run (seen as `welcome-message` and `m1`). Fix: give them
   distinct keys.
3. **Invalid HTML in inline confirmations.** `src/InlineConfirm.tsx:42` wraps
   its children in a `<p>`, and Notes import (`NotesSettings`) passes a
   `<details>` and a `<ul>` through it. React reports `<summary>`/`<ul>`
   cannot be a descendant of `<p>`. Fix: use a `<div>` with the same class, and
   check that the CSS still applies.

**Done when:** each bug has a regression test, and `pnpm test` prints no
duplicate-key or DOM-nesting warnings from these components. Add a `### Fixed`
entry in `changes/` for the snippet fix.

## 2. Tests that will start failing

These pass today, but they depend on the real clock. Each failure below was
reproduced by running the area under a shifted clock. The usual fix is to pin
the clock with `vi.setSystemTime`, or to build dates relative to a pinned
`now`.

| Test | Fails | Fix |
| --- | --- | --- |
| `CalendarSidebar.test.tsx:16-18` `dayRequests` helper (fails at :316) | Every year in the 30 days before the spring clock change; **first ~2027-02-12** | Compare calendar days, not milliseconds divided by 24 h |
| `MessageCard.test.tsx:501, 524, 584, 603` (`confirmedAt: "2026-10-2x"`) | From **~2027-10-26**: past `DELIVERY_TRUST_DAYS = 365` against the real clock | Derive from a pinned `now`; add a 366-days-ago case |
| `ContextPanel.test.tsx:698` (same pattern, fails at :703) | From **~2027-10-26** | Same |
| `App.notesRequest.test.tsx:121, 145, 164, 193, 244, 284, 332` (meeting "now + 10 min") | Daily, 23:50–midnight New York time; CI can hit it | Pin a midday clock, as `TodayWorkspace.test.tsx:119-122` does |
| `CreateCalendarEventDialog.test.tsx:563-618` (start = now, end = now + 1 h) | During the repeated hour when the clocks go back | Fixed dates, like the rest of the file |
| `ThreadTasks.test.tsx:50` | If the run crosses midnight | `setSystemTime` |
| `calendarTime.test.ts:210` (Detroit zone label) | During the repeated fall-back hour | Pin the clock. The label code reads the real date, so the app's zone list looks odd in that hour too; note it for the developer |
| `src/data/demoClient.test.ts:94` | Real 5 ms sleep: slow and order-sensitive | `setSystemTime` |

**Done when:** the area passes under the shifted-clock check for each date
above (late January 2027, 2027-10-27, 23:55 New York time, and the fall-back
hour). A cheap way to check: a scratch setup file that offsets `Date` and
`Date.now()`, passed to the runner for one run. Don't commit it.

## 3. Personal data in fixtures

Replace real people's details in test data with `example.com` placeholders.

- `src/AccountScope.test.tsx:12, 24, 39`
- `src/AccountSwitcher.test.tsx:93-168` (about 9 places)
- `src/SettingsPanel.splitInboxes.test.tsx:15, 61`
- `crates/mail-text/src/quoted_history.rs:853`: a real email signature,
  including a phone number. Keep the structure the test needs (name, title
  line, phone-shaped line, tagline) with made-up values.
- `src/MessageCard.test.tsx:584` uses `noreply@botmd.io` and
  `url1106.botmd.io`, which look captured from real mail. Use reserved
  domains.

Afterwards, search the tracked test files for other real domains and personal
names. The search should find only the copyright and site credits, which
belong there.

**Done when:** that search finds no personal addresses or phone numbers in test
code or fixtures.

## 4. CI coverage and the command contract

**Decided on 2026-11-29:** add `pnpm lint` and the TypeScript checks (app and
site) as a pull-request workflow. Keep `pnpm test:e2e` local-only and say so
in DEVELOPERS.md. Keep the script tests on release tags only. No macOS
pull-request job. The decisions below are kept for context.

Gaps found in `.github/workflows/`:

- `pnpm test:e2e` (the app's Playwright suite) runs in **no** workflow. Only
  the site suite (`pnpm test:site`) runs.
- `scripts/release.test.mjs`, `changelog.test.mjs` and `license-rtf.test.mjs`
  run only on tag push (`release.yml:32`). A pull request can break them, or
  the changelog format check that AGENTS.md relies on, without anyone
  noticing.
- `scripts/test-frontend.test.mjs` runs nowhere.
- On pull requests, unit and Rust tests run only in `windows-build.yml`. Rust
  tests marked `cfg(target_os = "macos")`, such as the recording capture tests,
  run only in the release job.
- No workflow runs `pnpm lint`. `tsc --noEmit` runs only in `android-build.yml`.

Decisions:

1. Add a pull-request job for `pnpm test:e2e` (Chromium is enough to start),
   or keep it local-only and say so in DEVELOPERS.md?
2. Run `node --test scripts/*.test.mjs` on every pull request? It takes
   seconds.
3. Add `pnpm lint` and `tsc --noEmit` to a pull-request workflow?
4. Is a macOS pull-request job worth the runner cost, for the macOS-only Rust
   tests?

Independent of those decisions, add a **command contract test**. The frontend
calls about 290 Tauri commands by name (`src/data/client.ts`, plus direct
`invoke("…")` calls elsewhere in `src/`). Every frontend test uses the demo
client, so a mistyped or removed command fails only in the shipped app.

- The test should parse each command name from the TS sources and check it
  appears in `generate_handler!` in `src-tauri/src/commands/desktop.rs`.
- A node test under `scripts/`, or a Vitest test that reads both files, is
  enough.
- It replaces the about 10 tests in `src/replicatedSync.test.ts` that only
  repeat a command name back (see chunk 10).

Also extend `src/data/providerContract.test.ts:53`. It runs only against the
demo client, so it can't catch drift from the native client. Run the same
expectations against `client.ts`, with `invoke` mocked to record calls.

## 5. Test hygiene and run noise

Small fixes. Some tests here can pass without proving anything; others print
noise that hides real warnings.

- **Raised per-call timeouts**, which AGENTS.md forbids:
  - `App.settingsImport.test.tsx:89` (`findByRole(..., { timeout: 10_000 })`).
  - `SERVER_SEARCH_WAIT` in `App.splitInboxSearch.test.tsx`.
  - Fix the underlying slowness instead. For the lazy Settings import,
    preload the module in the test. For search, use fake timers (next item).
- **Real-time waits:** `App.splitInboxSearch.test.tsx:226, 511, 554` wait about
  0.8 s each, and `MessageCard.test.tsx:429, 671` wait 200 ms. Use
  `vi.useFakeTimers({ shouldAdvanceTime: true })` with
  `advanceTimersByTimeAsync`, as `App.test.tsx:1911` already does.
- **Order-dependent state in `App.test.tsx`:**
  - The "account selection persistence" (:1945) and "empty mail states"
    (:2251) describes never reset the demo store; add `resetDemoThreads()` in
    `beforeEach`.
  - "search debounce" (:1914) leaves `threestrands.demoCorrespondence` set.
  - :1143 leaves `threestrands.notes.last` set.
  - "trash and batch actions" (:1305) re-implements `resetDemoThreads` by
    hand; extend the helper instead.
- **Assertions that can't fail:** `App.agents.test.tsx:38` uses
  `waitFor(() => expect(createTask).not.toHaveBeenCalled())`, which passes on
  the first tick. Assert after the draft renders, without `waitFor`.
- **Absence checks by CSS class**, which pass silently after a rename. Query by
  role or state:
  - `FilesWorkspace.test.tsx:385`: the risky-file warning, which has
    `role="note"`. This one matters most.
  - `ThreadAssist.test.tsx:530, 571, 652, 936`
  - `MessageCard.test.tsx:725, 748`
- **Mock leaks:** `MessageCard.test.tsx` has 29 `spyOn` calls that are only
  cleared, never restored. Add `vi.restoreAllMocks()` in `afterEach`.
- **Stylesheet reads that skip imports:** 16 files (19 call sites) read
  `src/styles.css` with `readFileSync`, which skips its `@import`s
  (`themeColors.css`, `todayBackdrop.css`).
  - Because of this, `typography.test.ts` never checks the imported files.
  - Switch every site to `src/test/readStylesheet.ts`.
  - Fix any violations this uncovers in the same change.
- **Run noise:**
  - "The current testing environment is not configured to support act(...)",
    from `WorkspaceContextRail.test.tsx`: find the async update that escapes
    `act`.
  - "receiving mail links failed: TypeError: number is not iterable", from
    `App.settingsImport.test.tsx`: its blanket `invoke` mock returns a number
    for `take_pending_mail_links`. Route that command to `[]`.
  - Duplicate key `2`, from `ContextPanel.test.tsx` near :670: check whether
    the fixture or the component is at fault.

**Done when:** `pnpm test` output contains no React key, nesting, act, or
mail-link warnings, and no per-call timeouts remain. Chunk 1 removes the
SenderSections key warnings.

## 6. Data-safety coverage (frontend)

Failure paths where a user could lose data, send the wrong thing, or see
success that didn't happen. Test each at the lowest level that owns it.

| Gap | Where | Add |
| --- | --- | --- |
| Meeting prep never sends an excluded note to the AI | `MeetingPrepBrief.tsx:47-50`; only a happy path in `MeetingPreparation.test.tsx:259`, which counts calls without checking arguments | New `MeetingPrepBrief.test.tsx`: an excluded note that is selected is absent from the `prepareMeetingBrief` request; unchecking a source removes it; over budget or nothing selected disables Generate; preview, generate and save failures show an alert; citations open the right item |
| Note conflict resolution | `NoteConflictBanner.tsx`; partial coverage via `NotesWorkspace.test.tsx:942-1025` | New `NoteConflictBanner.test.tsx`: **Keep This Version** (never clicked by any test today); failures of Keep This Version and Use Other Version; the picker for 3+ conflicting devices; the compare view when the other device trashed, restored or retitled the note; the double-click guard |
| Send failure | `Composer.tsx:182`; e2e only (`compose.spec.ts:743`) | Composer test where `queueDraft` rejects: the draft stays open with its content and an error shows |
| Discard Draft | `Composer.tsx:172`; never clicked in `Composer.test.tsx` | Discard succeeds and closes; a failed discard keeps the draft and says so |
| Scheduled send failure | `ScheduleSendPicker.tsx` (no test file); success only at `Composer.test.tsx:2738` | Picker tests plus a failed schedule |
| Failed Undo | "Undo could not be saved" in `useCommandExecution.ts:34, 47`; no test anywhere | renderHook tests for `useCommandUndo`, including the failure path. Chunk 8 builds on these |
| Older settings imports | `useSettingsIntegration.ts:68-99` `applyImportedSettings` applies its own defaults for older exports (`markReadOnOpen ?? true`, `afterTriage`, `emailZoom`, availability profiles); covered by one App test of 5 fields | renderHook test fed an older-schema import, checking that the defaults match what `userPreferences` stores; the remove-then-reload with `null`; the reconnect-failure reload |
| Switch Gmail to IMAP | `SwitchGmailToImap.tsx` (clears local drafts and Outbox); happy path via `AccountsSettings.test.tsx:457` | Commit fails on the review step; "Keep rule without an IMAP label" sends `labelId: null` |
| IMAP label editor | `ImapLabelEditorSettings.tsx`; happy path only | Non-editor and not-ready states, handoff failure, load failure |
| Inbox assistant config limits | `InboxAgentConfigModal`; validated only in `AgentsWorkspace.test.tsx:264` at age 0 | Own test file: 365/366 and 30/31 boundaries; save returning `false` |
| Triage session | `useTriageSession.ts`; no test, and callers' `vi.fn()` is never asserted | Open and close events, Strict Mode reuse, pause on blur |
| Opening a conversation | `useThreadDetail`: "Could not open conversation" notice, stale-response guard | Hook tests |
| Goals | `GoalDialog.tsx:122, 169` save failure; `GoalLinkPicker.tsx:86` link failure | Add to `TaskSidebar.test.tsx`'s goals describe, or to new component files |
| Keep in Touch | `KeepInTouchSection` error path | Add to the `ContactsWorkspace.test.tsx:978` describe |

Smaller gaps, if time allows:

- the proposal-switch reset of draft mode (`AssistantProposalDetail.tsx:47`)
- a failed `summarizeThread`
- FolderSwitcher closing on Escape and outside click
- `SnippetPicker.tsx:98`, which deletes without confirmation and swallows
  errors. Ask whether that is intended before adding a test.

## 7. Data-safety coverage (Rust)

- **Gmail request retries** (`src-tauri/src/provider/gmail.rs:266-357`, up to
  4 retries): no client-level test. Today's tests exercise only paths with no
  retries. First make the backoff delay injectable, or use paused tokio time.
  Then cover:
  - a 5xx followed by success
  - retries running out
  - `Retry-After` parsing and its 1–60 s clamp
  - a transport error that is retried
  - a history 404 that becomes `InvalidCursor`
- **Migrations that change data but have no upgrade test.** Migrations run
  v75 to v134, and 38 have upgrade-from-previous tests. The schema-only ones
  are covered by the v74-to-latest chain test. Add seeded upgrade tests for:
  - **v124**: drops six agent tables and deletes three settings keys. Most
    important.
  - **v90**: queues every existing thread for search reindex.
  - **v106**: adds a column and reindexes notes.
  - **v116**: adds a column and a table to existing accounts.
- **No secrets in settings exports.** The IMAP password and the OAuth and AI
  keys stay out of exports only because no struct field holds them. Add a test
  that no export key path matches `/password|secret|token|api_?key/i`, reusing
  `key_paths` (`transfer.rs:4770`). Allow-list any legitimate match by name, in
  the test.
- **Removing a calendar account through replicated sync**
  (`sync_projection.rs:109`) calls the real keychain directly and has no test.
  Inject the credential clear, as the mail-account branch does, then test it.
- **The next v5-current settings fixture freeze:** set non-default values for
  `meeting_assistance` and `meeting_summary_instructions`, so the frozen file
  exercises them. Do this as part of the next format change, not on its own.

## 8. Slim the App-level tests

AGENTS.md: rendering `<App />` is slow and the main source of CI timeouts.
Much of the logic these tests cover has moved into hooks that now have their
own tests, often under the same test name, but the App copies were never
removed. Target: about 30 of ~100 App renders in `App.test.tsx`, about 15 of
45 in `App.detailRefresh.test.tsx`, 7 of 18 in `App.splitInboxSearch.test.tsx`,
and 4 of the 7 App renders in `CalendarSidebar.test.tsx`.

Split this into two branches.

### 8a. Remove duplicates, trim tables, move pure tests

Exact duplicates. Before deleting each one, confirm the lower test asserts the
same things.

- `App.detailRefresh.test.tsx`, against `useThreadIntelligence.test.ts`:
  - :939 duplicates :188 (same name).
  - :782 duplicates :273 (same name).
  - :878 duplicates :325 (same name).
  - :899 is covered by :344 plus `ThreadChat.test.tsx:211`.
  - :965 is covered by :163 plus `ThreadAssist.test.tsx:1008`.
- `App.detailRefresh.test.tsx:1137` duplicates `threadPresentation.test.ts:55`
  and renders nothing.
- `App.test.tsx`:
  - :65 duplicates `useNotice.test.ts:27`.
  - :2201 duplicates `commands.test.ts:861`.
  - :2315 duplicates `inboxZero.test.ts:45`.
  - :2325 duplicates `inboxZero.test.ts:35`.
  - :1005 is mislabelled ("with 4" but it presses 5) and is covered by :1043
    and :1065.
  - :1683 is a subset of :1695 and :1719.
- `App.splitInboxSearch.test.tsx:554` duplicates `SearchStatusToast.test.tsx:36`;
  fold its dismiss click into :511.
- `CalendarSidebar.test.tsx:324` and :373 duplicate `useWorkspaces.test.ts:122`.

Move without changing them:

- `App.detailRefresh.test.tsx:1390` and :1465 test only
  `messagesWithQueuedReplies`. Move them to a new `src/queuedReplies.test.ts`,
  rename them (they render nothing, so "shows" is wrong), and add an
  `undo_pending` → `canceled` → `failed` row.

Trim `it.each` tables:

- `App.test.tsx:318`: 12 renders down to 4. The plain-versus-HTML split
  belongs to `selectedMessageQuote.test.ts`.
- `App.test.tsx:1600`: 8 sidebar destinations down to 2–3.
- `App.test.tsx:1323`: 5 batch keys down to 1.
- `App.test.tsx:593`: 2 rows down to 1.

Static text (AGENTS.md: assert copy only when it depends on state or states a
promise):

- `App.detailRefresh.test.tsx:33` asserts the full "Set up AI…" sentence.
- `App.detailRefresh.test.tsx:284` is a whole App render for one static
  tooltip. Remove it; `AppChrome.test.tsx:28` owns tooltips.
- `App.test.tsx:1108`, :1181 and :1012 assert static tooltip and label text.

### 8b. Move logic down to hooks and components

Write the lower-level test first, then slim the App test to its wiring:

- **Undo stack:** `App.test.tsx:83`, :108, :125, :145, :159 and :1554 check
  `useCommandUndo` rules. Build on the hook tests from chunk 6, then keep one
  App check each for z, Shift+E, and the toast Undo button.
- **Pending-send undo priority:** `App.test.tsx:1516` and :1537 check
  `useAppCommandContext.ts:343`. Extract a pure helper and keep one App case.
- **Batch read and star values:** `App.test.tsx:1342` checks
  `useAppCommandContext.ts:228/230`. Extract and unit-test.
- **Auto-read:** `App.test.tsx:550` goes to `useThreadMutations.test.ts`.
  `App.test.tsx:497` goes to `useReaderState.test.ts`, with a new case seeding
  unread messages.
- **Mailbox pagination:** `App.splitInboxSearch.test.tsx:94` (5 rows) goes to
  `useMailboxThreads.test.ts`. Keep 1 App row for Load More. Slim :65 to "s
  shows the Starred tab".
- **Workspaces:** `CalendarSidebar.test.tsx:276` and :365 go to
  `useWorkspaces.test.ts`. Move the remaining App tests in that file into an
  `App.*` file, so the component test stops importing App.
- **Mail refresh:** `App.detailRefresh.test.tsx:1279` (sync fails but the list
  still reloads) goes to `useMailRefresh.test.ts`.
- **Context panel:** `App.detailRefresh.test.tsx:371` (4 AI-mode rows) becomes
  a ContextPanel test with 4 props.
- **Overlaps with MeetingScheduler.test.tsx:** `App.detailRefresh.test.tsx:178`,
  :219, :596 and :630. Keep :146, :513 and :556 as the full-flow checks.
- **Other trims:**
  - `App.test.tsx:1194`: drop the details-dialog editing half.
  - `App.test.tsx:2083`: keep the toast and Undo, and drop the slot math that
    `todayBooking.test.ts` owns.
  - `App.test.tsx:1990`: move to the TaskEditorDialog tests.
  - Merge `App.test.tsx:1163` and :1174.
- **TodayWorkspace:**
  - The "Done by email" pair at :1091 and :1103 repeats `DoneByEmail.test.tsx`;
    keep one wiring test.
  - Done card tests :1842, :1978 and :1985 repeat `DoneCard.test.tsx`. Keep
    their sent-mail loading and slow-answer parts, which are tested only here.
- **Rename** `App.detailRefresh.test.tsx` to match what it now tests (mostly
  context panel and AI wiring), for example `App.contextPanel.test.tsx`.

**Done when:** the App-rendering files have about 50 fewer renders, every
removed assertion is accounted for in the PR description, and
`App.test.tsx`'s file time (17.5 s at audit) drops noticeably.

## 9. Email rendering test structure

Read **Email rendering** in AGENTS.md first. Nothing here relaxes a security
check; it adds missing boundaries and moves tests to the level that owns them.

Additions:

- **Hostile values for every allowed CSS property.** Add one table-driven test
  that runs every allowed CSS property against hostile values: `url()`, the
  escaped `u\72l(`, `expression()`, `var()`, `attr()`, `image-set()`,
  `;position:fixed`, `</style>`, `calc()`, `env()`.
  - Today the negatives cover only margin, background, list-style, border,
    box-shadow and mix-blend. A throwaway sweep of all 83 properties found
    nothing gets through.
  - The `url(` check doesn't catch CSS escapes, so each property's validator
    is the real guard, and this test protects it.
- **No test at all:** `maxFontSizeRelative` (16em/rem).
- **Missing below-limit cases:**
  - `maxRelativeLength` (rem not tested at all)
  - CSS `maxPercentage`
  - `maxFontSizePx` and its percentage form
  - unitless line-height, flex factor, opacity
  - box-shadow's px bound
- **Quote-folding limits with no boundary tests:**
  - In TS: `wrappedAttributionLookaheadLines`, `maxHeaderClusterLines`,
    `foldScoreThreshold`.
  - In Rust, the limits are checked only against the TS constants.
- **Possible TS/Rust mismatch:** `quoted_history.rs:392` compares
  `MAX_ATTRIBUTION_LENGTH + 3` against a byte length, while the TS code counts
  characters. Add a multibyte-name boundary test in both, and align them if
  they disagree.
- **Per-message data-URI budget:** no test checks that when several images
  together exceed the budget, the later ones are dropped (`SafeMessage.tsx:355`,
  :738).
- **`fillResolvedImages` accepts any `data:` value**, including `text/html` and
  `image/svg+xml`. The proxy returns only validated images, so this is defense
  in depth, but pin the intended behaviour in a test.

Restructuring:

- Create `src/quotedHistory.test.ts`. 38 of `SafeMessage.test.tsx`'s
  non-rendering tests call only `quotedHistory` functions (lines 1132–1471 and
  1764–1806); move them. Keep the 7 render tests in SafeMessage as wiring
  checks.
- Turn `SafeMessage.test.tsx:1776` and :1795 into one `minQuoteRunLines`
  below/exact/above test. :1776 uses 3 lines, which misses the real lower
  boundary of 4.
- Move the value-grammar checks at `SafeMessage.test.tsx:2523`, :2453, :2531,
  :1718, :1725 and :2438 into `emailRenderingPolicy.test.ts` as table rows.
- `SafeMessage.test.tsx:2649` takes 4.7 s, because it pushes a 20 MiB data URI
  through DOMPurify. Test the budget in `sanitizeMessageHtml` with a small
  mocked `EMAIL_IMAGE_LIMITS`, and keep the SVG and HTML negatives. Don't just
  delete it: it is the only check that the budget is wired up.
- Replace "constant equals literal" checks with inputs built from the constant:
  `SafeMessage.test.tsx:1435`, `senderSignals.test.ts:549` and :662,
  `lookalike.test.ts:111`, `quoted_history.rs:806` and :850.
- Rename `SafeMessage.test.tsx:625` and :645, and `emailStyleSheet.test.tsx:320`,
  after the behaviour they check rather than Word/Outlook, and add one fixture
  without `MsoNormal` markup.
- Fix the mislabelled `emailStyleSheet.test.tsx:143`: `position` is allowed,
  and only `fixed` is rejected.
- `MessageCard.test.tsx:82` renders 105 recipients (1.1 s), where 21 would test
  the same thing.

## 10. Frontend helpers and can't-fail tests

- **Shared factories in `src/test/`:**
  - `contactProfile()`: the 17-field literal is hand-written in 13 files.
  - `appHarness.ts` for App tests: `selectFolder`, `withWorkAccount`,
    `workSplit`, `mockConnectedCalendar`, `threadTask`, `withMessages`,
    `installTauriInternals`. The fake `__TAURI_INTERNALS__` install alone is
    copied into about 12 files.
  - `renderComposer()`: the same Composer render call is written out 132 times.
  - A draft fixture for `DraftReviewSection.test.tsx`.
  - The `demoCorrespondence` try/finally in `App.detailRefresh.test.tsx`
    (19 copies) becomes an `afterEach`.
  - Hoist the `value()` helper copied 7 times in `styleTokens.test.ts`.
- **Tests that can't fail:**
  - `Composer.test.tsx:1497` mocks a `tooLargeToSync` field that no longer
    exists. Remove it; "Draft saved" is asserted elsewhere.
  - About 10 tests in `replicatedSync.test.ts` only repeat a command name back
    (e.g. :62, :68, :74, :216, :228, :270). Remove them once chunk 4's command
    contract test exists, or collapse them into one table.
  - CSS literal copies, about 15 assertions. Keep the relational checks (tokens
    defined, contrast, ordering, motion uses only opacity and transform):
    - `styleTokens.test.ts:45-55`, :101-110, :184-200, :222-241, :576-587
    - `typography.test.ts:48-55`, :80-85
    - `iconAssets.test.ts:73-80`
    - `toastLayout.test.ts:20-34` (slices App.tsx source text)
    - `AppChrome.test.tsx:204`
- **CSS checks inside component tests:** move to the style tests, or drop if
  they only copy values:
  - `AccountsSettings.test.tsx:226-251`
  - `ReplicatedSyncSettings.test.tsx:295-309`
  - `FrontierConflictEditor.test.tsx:~84`
  - `AiActivityList.test.tsx:~82`
  - `ThreadDrafts.test.tsx:38`
  - `MessageCard.test.tsx:471`
- **Misleading names:**
  - 6 of the 8 `SettingsPanel.*.test.tsx` files never render `SettingsPanel`:
    `ai`, `appearance`, `calendarAccounts`, `dataTransfer`, `diagnostics`,
    `snippets`. Rename each after the component it tests.
  - `SettingsPanel.splitInboxes.test.tsx:53` says "alignment" but checks class
    names.
- **Counts that break on every new section:** `SettingsPanel.navigation.test.tsx:170`
  hard-codes 19 sections, and :69 uses `> 15`. Derive both from the section
  catalog.
- **Near-duplicates:**
  - `useShortcutHandler.test.ts:480` repeats `commands.test.ts:762`.
  - `Composer.test.tsx:932` and :946 have identical setup; merge them.
- **Tests at the wrong level (optional):**
  - About 11 caret tests in `Composer.test.tsx` could render
    `ComposeBodyEditor` directly.
  - About 12 of Composer's 29 recipient tests cover single-field behaviour that
    belongs in `RecipientField.test.tsx`, which has 6 tests for a 739-line
    component.
- **Fixture integrity:** `ErrorBoundary.test.tsx:101-134` regex-matches App.tsx,
  main.tsx and styles.css source text. It is brittle but cheap, so leave it
  unless it gets in the way.

## 11. Rust test infrastructure and speed

- **Database test speed:** `db::` tests take 194 s of the 504 s run. Each test
  calls `test_support::database()`, which runs the full migration chain on a
  new in-memory database.
  - Migrate once into a template, for example a `OnceLock`-held serialized
    database, and copy it per test with SQLite's backup API or `deserialize`.
  - Measure before and after. Keep the chain test, which must still migrate
    from v74.
- **Temp directories:** 11 hand-rolled temp-dir helpers live in notes_export,
  notes_import_tests, draft_push, replicated_sync, sync_folder,
  enrollment/tests, ai/requests, db/tests/notes, recording/test_support,
  db/test_support and calendar_files.
  - Promote `recording::test_support::TempDir` to crate level and use
    `TempDbPath` for the database cases.
  - Fix about 15 sites that clean up only when a test passes, so a failure
    leaves the directory behind: `file_preview.rs` (×5),
    `contact_management.rs:405`, `mobile_drafts.rs:85`, `maintenance.rs:8`,
    `attachment_security` (×3), and others.
  - `correspondence/tests.rs:4227` and `draft_pull.rs:480` use the system temp
    directory itself as the attachment root.
- **Test servers:**
  - About 38 copies of the axum startup boilerplate (calendar 9, gmail 8,
    ai/provider 8) can share one `serve(router)` helper.
  - The three fake SMTP servers (`smtp/tests.rs:105`, :1140, `send.rs:672`)
    and six copies of the self-signed certificate setup can share one helper.
- **Fixtures:**
  - The "in-memory db + account + compose identity" setup is copied in six
    files.
  - `ImapAccountSettings` (about 16 fields, no `Default`) is written out about
    20 times; add a test builder.
  - `sync.rs` has 11 hand-written fake providers and `correspondence/tests.rs`
    has 4. One scripted fake would serve them; lower priority.
- **Real-time waits:**
  - `smtp/tests.rs:725` and :744 each wait 1.5 s. Scale the values down 10×.
  - `scheduler/tests.rs:1399` uses a fixed 100 ms sleep to show something
    hasn't happened.
- **Assertions:**
  - `native_label_edits.rs:459` and :504 check error text where a
    `ProviderError` variant exists.
  - `ai/brief.rs` checks 36 prompt sentences word for word. Keep the checks
    that protect behaviour (privacy instructions, output schema) and loosen the
    rest.
- **Constant restatements:** about 10 tests in `provider/imap/policy.rs` (1526,
  1706, 1756, 1913, 2120, 2154, 2251, 2333, 2366, …) restate a constant that a
  `const { assert! }` beside it already checks. Remove them, and keep the
  relationship checks (e.g. `APPEND_MAX_BYTES == MAX_RAW_MESSAGE_BYTES`) as
  const asserts.
- **Format before committing:** run `cargo fmt --all` at the root and with
  `--manifest-path src-tauri/Cargo.toml`.

## 12. Mobile app tests

- `apps/mobile/SyncScreen.tsx`: no tests. Cover:
  - the two-step join
  - sending credentials only when needed
  - clearing typed secrets when the join code changes
  - the revoked and keep-data messages
  - the disconnect confirmation
  - the export result
- `apps/mobile/useSync.ts`: no tests. Cover:
  - deduping a sync already in flight
  - still refreshing after a failed cycle
  - the interval, visibility, and online triggers
- `apps/mobile/useMobileNavigation.ts`: `popstate` (Android hardware back) and
  scroll restoration.
- `useDurableDraft`: write ordering, and "reopen waits for the pending write".
  That last one is the data-loss guard.

## 13. End-to-end, site, and script tests

- `tests/e2e/read-triage.spec.ts`:
  - :664 and :669 (color picker, fixed 50 ms and 500 ms waits): the debounce is
    unit-tested in `AccountsSettings.test.tsx:320/336`. Slim the e2e to
    "reopen Settings and check the saved value".
  - :778 waits 2 s to show something doesn't happen. Use `page.clock`, as
    `compose.spec.ts:41` does.
  - :442-447 check five static shortcut-help labels that
    `AppChrome.test.tsx:195` covers. Keep the wiring, drop the labels.
  - :743 and :763 repeat the `useThreadMutations` mark-read tests. Keep them
    only if they check something the unit tests can't.
- **CSS-class locators with a role alternative**, about 10 of about 102. For
  example, `.save-status` at `compose.spec.ts:176` already has `role="status"`.
  The `.unread-dot` checks (`read-triage.spec.ts:751`, :759, :780) read state
  from a class because the dot has no accessible state. Give it one.
- **`playwright.config.ts`:** set `timezoneId: "America/New_York"` and
  `locale: "en-US"`, to match the unit test runner.
- **`tests/site/site.spec.ts`:**
  - About 6 of the 11 "feature claims" tests (:67, :91, :154, :172, :200) pin
    tour and roadmap wording. Keep the ones that state a promise to users
    (privacy, licensing).
  - 7 tests use no page (:676-806, :961) but still wait for the site build
    server; move them to a node test.
- **`scripts/release.test.mjs`:** 11 tests parse workflow YAML by splitting on
  exact indentation (e.g. :36-60). Parse with a YAML library through one shared
  helper. Check dependency policy first: if no YAML parser is already in the
  lockfile, ask before adding one.

---

## Decisions for the developer

These came up in the audit but are product or policy calls, not test cleanups:

1. **Decided and done: CI scope.** See the four questions in [chunk 4](#4-ci-coverage-and-the-command-contract).
2. **Decided and done: `src-tauri/src/recording/policy.rs` dead code
   removed.** The unbuilt recap and offer stages' staged items were deleted
   with their tests (`recap_summary_fits`, `worker_memory_exceeded`,
   `sanitize_initial_prompt`, `macos_has_speech_analyzer`, and the constants
   `SPEECH_ANALYZER_MIN_MACOS`, `VAD_CONTINUE_THRESHOLD`,
   `VAD_CONTINUE_OFFSET`, `CLOUD_DEFAULT_MODEL_OPENAI`,
   `CLOUD_DEFAULT_MODEL_FIREWORKS`), and the file's `allow(dead_code)` is gone
   so the compiler guards it. `transcribe/worker.rs` keeps its own memory
   check.
3. **Decided and done: numeric limits moved into
   `src/emailRenderingPolicy.ts`.** The 200-character font-family cap is
   `EMAIL_CSS_LIMITS.maxFontFamilyLength`, and the header field counts 3 and 4
   are `EMAIL_QUOTE_FOLDING_LIMITS.minHeaderClusterFields` and
   `.completeHeaderClusterFields`, each with boundary tests.
4. **Decided: provider-specific link analysis stays as-is.**
   `senderSignals.ts` special-cases Google and Microsoft Safe Links redirect
   URLs. It's link-trust analysis, not rendering.
5. **Decided and done: the demo client doesn't re-test Rust-owned logic.**
   The demo client is a stand-in compiled out of release builds, so its tests
   cover only demo-specific things: seeded showcase data and the client
   contract. Removed: co-recipient ranking, availability, offered-time holds,
   contact groups, keep in touch, goals, account nicknames, and split-inbox
   exclusion tests in `demoClient.test.ts`; the rule-mirroring tests in
   `demoNotes.test.ts`; and all of `demoPlans.test.ts`, `demoMeetings.test.ts`
   and `demoInboxAgents.test.ts`. The Rust tests in `src-tauri/` own each of
   those behaviours.
6. **Decided and done: old sync vectors are frozen.** The `regenerate`
   helper in `crates/sync-envelope/tests/golden_vectors.rs` no longer writes
   `key_rotation_v3.hex`; it regenerates only the current format's vectors.
7. **Decided and done: snippet deletes ask first.** Deleting a snippet asks
   for confirmation, both in the snippet picker and in **Settings →
   Snippets**.
