# Agent guidance

## Multi-agent orchestration

These rules apply when an orchestrator hands work to a worker. When the
developer runs any agent directly, that agent plays both roles: it plans with
Beads if the task has several steps, implements it, and follows **Working
tree** below.

The **Working tree** and **In the tart VM** rules always take precedence over
this section, except where **Workers run sandboxed** overrides them for workers.

### Roles
- **Orchestrator (`claude`, `agy`, `codex`):** Architecture, task decomposition,
  dependency setup, code review, integrating workers' branches, and the
  feature's changelog entry.
- **Worker (`muse` or `opencode`):** Implements one bead (feature code,
  boilerplate, migrations, unit tests) in the worktree it was started in. A
  worker does not create worktrees, merge branches, write changelog entries, or
  update Beads (see **Workers run sandboxed**).

### Task tracking (`bd` / Beads)
- Track all multi-step features in Beads (`bd`). Never use interactive commands like `bd edit`.
- **Decompose (Orchestrator):**
  1. Create an epic for the feature: `bd create "<Feature title>" -t epic -p 1 --json`
  2. Create atomic subtasks (1–3 files each) with acceptance criteria: `bd create "<Subtask>" --parent <epic-id> --json`
  3. Wire dependencies so blocked tasks stay out of the queue: `bd dep add <blocked-id> <blocker-id>`
  4. Put the design contract in the epic's description: the goal, decisions the
     developer has made, data and wire formats, names, dependencies, test
     expectations, and workflow constraints. Each subtask names the files it
     owns and its acceptance check, and tells the worker to read the epic with
     `bd show <epic-id>`. Record corrections as bead notes
     (`bd update <id> --append-notes`), not by re-briefing in the prompt.
  5. State anything that changes (the next migration number, a protocol or
     schema version, a count) as an instruction to look it up, such as "use the
     next free migration number", never as a literal. A worker that finds a
     literal in a bead that doesn't match the code follows the code and says so.
  6. Each subtask branch must leave the workspace building with its tests
     passing. If a subtask removes or changes an API, keep the old one until the
     subtask that moves its callers lands. Otherwise the bead names which crate
     stays broken and which later bead owns the fix, and a green run elsewhere
     is not evidence for the broken crate.
  7. If a subtask adds a crate or package, follow **Dependencies** before
     dispatching it.
- **Execute (Worker or Orchestrator; only the Orchestrator writes Beads):**
  1. Check unblocked tasks: `bd ready --json`
  2. Claim a task before touching files: `bd update <id> --claim`. A Muse or
     opencode worker can't write Beads, so the orchestrator claims for it.
  3. If a blocker or side-bug is discovered, log it instead of expanding scope: `bd create "<Issue>" -t bug --deps discovered-from:<id> --json`
  4. Commit the work on the task's branch, then record a concise summary of
     changes and test results: `bd update <id> --append-notes "<summary>"`.
     A worker leaves the bead open; the orchestrator closes it after review
     with `bd close <id> --reason "<summary>"`. A Muse or opencode worker puts
     that summary in its final message instead, and the orchestrator records it.

### Delegation & review loop (Orchestrator)
- **Skip delegation** for changes under ~50 lines or tightly coupled core refactors—implement directly.
- **Delegate to Muse, use opencode as a fallback** for self-contained subtasks:
  1. Create the feature's worktree and branch once, as **Working tree**
     describes (in the VM, run `git fetch origin` and branch from
     `origin/master`).
  2. For each subtask, create a worktree on a branch from the feature branch:
     `git worktree add ../dispatch-worktrees/<id> -b <id> <feature-branch>`.
     Branch names contain no `/`, since changelog files are named after them.
     Use absolute paths in later commands: `../dispatch-worktrees/...` resolves
     differently from the primary checkout and from a worktree.
  3. Claim the bead for the worker (`bd update <id> --claim`), then invoke the
     worker headless inside that worktree with Muse:
     `muse exec --trust-workspace --disable-approval "Implement bead <id> in this worktree: read the design with bd show <epic-id> and bd show <id>, run the relevant tests, commit, and put your summary in your final message."`
     or with opencode:
     `opencode run --auto "Implement bead <id> in this worktree: read the design with bd show <epic-id> and bd show <id>, run the relevant tests, commit, and put your summary in your final message."`
  4. Review `git -C ../dispatch-worktrees/<id> diff <feature-branch>` and run
     the relevant tests yourself. Run the full suites in the VM before you
     accept the branch (see **Workers run sandboxed**), and record the
     worker's summary as a bead note.
  5. Fix any architectural or edge-case issues, merge `<id>` into the feature
     branch from the feature's worktree, and close the bead. Subtask
     worktrees and branches are never landed: check
     `git merge-base --is-ancestor <id> <feature-branch>`, then
     `git worktree remove` the worktree and `git branch -D <id>` (`-d`
     refuses, because the merge is not in `master`). A worker must not report
     a subtask branch as waiting to land.
  6. Add the feature's single changelog entry, then hand over the feature
     branch as **Working tree** and **In the tart VM** describe.

### Workers run sandboxed

Muse and opencode each run inside an OS sandbox that can write only its
worktree, `/tmp`, and `$TMPDIR`, and has no loopback sockets:
- A worker builds with `CARGO_TARGET_DIR=/tmp/cargo-target` (one shared
  directory, not one per worktree) and `CARGO_INCREMENTAL=0`. This replaces the
  shared-target rule in **In the tart VM** for workers only. The VM's hourly
  cargo-target trim job clears this directory past its size limit.
- A worker can't write the Beads database, which lives in the primary checkout.
  It puts its summary in its final message and the orchestrator records it.
- A worker's test failure that is `PermissionDenied` at a socket bind is a
  sandbox artifact, not a regression. The orchestrator runs the full suites in
  the VM before accepting a branch.
- Don't widen the sandbox to get around this. `--workspace` on a parent
  directory or `--disable-sandbox` would expose the primary checkout and
  `~/Source/.host`, the VM's origin, and `--sandbox-network enabled` opens all
  network access, not just loopback. For opencode, keep its permissions
  worktree-scoped and never run it from the primary checkout.

## Working tree

Do every task that changes files in its own git worktree on a new branch from
`master` (for example under `../dispatch-worktrees/<branch>`), never in the
developer's primary checkout. Other agents and the developer may be editing the
primary checkout at the same time. If you were started inside a task worktree
(not the primary checkout), work there; don't create another.

Exception: documentation-only changes and small bug fixes may be made directly
in the primary checkout. Touch only the files the change needs, check the
checkout's status first, and leave any other agent's uncommitted edits alone.
The rules below still apply, including no `git stash`, `checkout`, or `reset`.

- Do not run `git stash`, `git checkout`, `git reset`, or other commands that
  rewrite files in the primary checkout.
- Run tests and changelog edits inside the worktree. A changelog entry that
  accompanies a code change does not qualify for the documentation-only
  exception above.
- Merge into the primary checkout only when the developer asks. Before merging,
  check the primary checkout's status and report any files another agent has
  also changed.
- Leave nothing behind. Once the branch is merged, or the developer drops the
  work, remove the worktree (`git worktree remove`) and delete its branch. A
  worktree should exist only while its task is in progress or waiting to be
  merged. Mention any still waiting in the final summary.

### In the tart VM

You're in the developer's tart VM when `git remote get-url origin` is a path
under `~/Source/.host/`. There, work reaches `master` only when the developer
runs `tart-vm mac land <branch>` on the host. `land` signs copies of the
branch's commits and lands them on the host's `master`. It fast-forwards when
the branch includes `master`, and otherwise makes a signed merge commit if the
two merge without conflicts. Then it removes the branch and its worktree from
the VM. So, in the VM, the merge and cleanup rules below replace the ones above:

- Start each task from fresh commits: run `git fetch origin`, then create the
  worktree on a new branch from `origin/master`, not the local `master`.
- Never merge into the VM's `master`, even when the developer asks you to merge
  or says "merge the worktree". Commits merged there never reach the host. When
  the work is committed and ready, tell the developer to run
  `tart-vm mac land <branch>` on the host. Pushing is disabled in the VM, so
  don't try it.
- Leave the worktree and branch in place once the work is ready; `land` removes
  them. Remove them yourself only when the developer drops the work. This is
  about the feature branch: a subtask branch is merged into it and removed, as
  **Delegation & Review Loop** describes.
- Don't rebase or merge just because the branch is behind `origin/master`;
  `land` merges branches that don't conflict.
- Run cargo from a worktree with
  `CARGO_TARGET_DIR=~/Source/.cargo-target CARGO_INCREMENTAL=0`, and add
  `CARGO_TARGET_AARCH64_APPLE_DARWIN_RUNNER=env` for `cargo test` in
  `src-tauri`. A per-worktree target dir or incremental cache fills the VM's
  disk, and the repository's signing runner can't sign in the VM. Set these on
  the command line only; don't change `.cargo/config.toml`. Muse and opencode
  workers are the exception; see **Workers run sandboxed**.
- `land` refuses a branch with untracked files. If you symlinked `node_modules`
  into a worktree to run tests, remove the symlink before handing the branch
  over (`git status --short` should be clean).
- If `land` reports conflicts, run `git fetch origin` in the branch's worktree
  and merge or rebase `origin/master` into it. Resolve the conflicts yourself,
  rerun the tests affected by the conflicting files and by the combined
  changes, and ask the developer to run `land` again. If `land` says some of
  the branch's commits have already landed, rebase it onto `origin/master`,
  which drops them. The developer may need to run `tart-vm mac sync` first, so
  that `origin/master` has their latest commits.
- At the start of a task, after `git fetch origin`, look for leftovers. A branch
  has fully landed when `git cherry origin/master <branch>` prints no `+` lines
  and the branch has commits of its own. Remove its worktree and the branch. Use
  `git worktree remove` without `--force`. If it refuses because of
  uncommitted changes, keep the worktree and tell the developer. The developer
  can also run `tart-vm mac prune` from the host to do the same cleanup.
- If `git fetch origin` shows the VM's primary `master` has diverged from
  `origin/master` (for example after a host-side amend), mention it in the
  final summary so the developer can reset it from the host; still never run
  `git reset` in the primary checkout.
- In the final summary, list each branch that's waiting to land, along with its
  `land` command, each as an easily copyable line.

## Testing

Agents own the automated test suite. The developer owns looking at the running app.

Treat existing tests as the current product contract.

### Finding and running relevant tests

- Before editing, start with tests next to the affected component, hook, or
  Rust module. If ownership is unclear, use `rg --files` to find test files
  and `rg -l` to search them for a distinctive symbol, command, or accessible
  label. Read the matching cases and the fixtures they use.
- When changing a UI label, route, shortcut, or command, also search test
  files for the old value. Check the integration test that covers the entry
  point when the change crosses a component or workspace boundary.
- Iterate with `pnpm test <path-to-test-file>` for frontend work and
  `cargo test <module-or-test-name>` in the relevant Rust workspace.
  Before handoff, run the broader suites required below. Read the summary
  and failing cases first, and open more source or logs as needed.

When a test fails:
1. If this task did not mean to change that behavior, fix the implementation.
2. If this task did change the contract, update the test to the new contract and
   say so in the summary. Do not weaken security, settings-transfer, or
   rendering invariants to make a change easier.
3. Never delete a test, skip it, or comment it out to get green.
4. Add tests for new behavior; prefer extending an existing describe over a
   one-off assertion in an unrelated file.

Test behavior at the lowest level that owns it: a hook with `renderHook`, or a
component rendered directly (see `src/test/settingsHarness.tsx`). Render
`<App />` only to check wiring between panes, shortcuts, workspaces, or
overlays; it is slow and the main source of CI timeouts. Do not fix a slow
test by raising one call's timeout.

Moving a test to a lower level is not deleting it, provided every assertion
lands somewhere. If the App test was the only check that a button, shortcut,
or setting reaches its code, keep a slim App test for that wiring.

Assert on-screen text only when it depends on state, or when it states a
promise (security, data retention, settings transfer). For help text, check
that it is attached with `toHaveAccessibleDescription()` rather than repeating
its wording. Finding elements by role and accessible name is still preferred.

Run `pnpm test` for frontend changes. Run `cargo test` in `src-tauri` for Rust
changes, and `cargo test --workspace` at the repository root when a change
touches `crates/` (mail parsing lives in `crates/mail-mime`).

Before committing Rust changes, run `cargo fmt --all` at the repository root
and `cargo fmt --all --manifest-path src-tauri/Cargo.toml`; CI rejects
unformatted code.

### Browser tests

- For compose, triage, or email rendering changes, start with the affected
  Playwright specs. Choose the relevant browser project with `--project` and
  use `--grep` to select the affected workflows. Add `--list` to confirm which
  cases a filter selects without launching the browser. For example:

  ```sh
  pnpm test:e2e tests/e2e/read-triage.spec.ts --project=chromium --grep 'recent email subjects'
  ```

- Focused browser coverage is enough for a scoped change when it exercises
  the affected workflows and browser engines. Include the relevant WebKit
  project for behavior that depends on the macOS web view. Run the full
  `pnpm test:e2e` suite when a shared change has broad or uncertain effects,
  or when the developer asks for a full run. Report the scope you ran.
- Group related specs in one invocation to share server startup. After a
  failure, rerun the affected test by name, or use `--last-failed` with the
  same Playwright output directory. Compare suspected baseline failures with
  the same focused filters on the base commit.
- Let Playwright manage its test server. On a shared VM, prefer running the
  full frontend and browser suites one at a time, and avoid overlapping
  Playwright runs that use the same port. The default local configuration can
  reuse an existing server, so concurrent runs from different worktrees need
  separate ports. Limit `--workers` when the VM is already busy.

Leave hands-on UI verification to the developer. Do not start the dev server
manually, click through the UI, take screenshots, or use a browser to judge
look and feel.

## Dependencies

When a change adds or updates an npm package or Rust crate, follow
[Dependency safety](DEVELOPERS.md#dependency-safety) and run `cargo vet` and
`cargo deny` in the affected workspace. Do not relax `pnpm-workspace.yaml`
policies, add `cargo vet` exemptions or certifications, or ignore advisories
to get a change through; name the package and version in the summary and let
the developer decide.

Before handing over a branch that touches any `Cargo.toml`, `Cargo.lock`,
`supply-chain/`, `src-tauri/supply-chain/`, or `deny.toml`, run `pnpm
supply-chain`. It runs the same four `cargo vet` and `cargo deny` checks as CI,
plus a check that no locked crate version is under 7 days old. It takes
seconds and fetches the pinned tools on first use; run it on any branch you
like. If a check also fails on `origin/master` (try it in a temporary
detached worktree, not the primary checkout), the failure isn't the branch's:
report it in the summary and don't fix it there. Unvetted crates and advisories
are always reported to the developer, never certified, exempted, or ignored by
an agent. The same goes for a crate that is too new: never add an exclusion to
`supply-chain-release-age.json` or downgrade the crate. Report the crate and
version and let the developer decide.

When a decomposition adds a crate or package, the orchestrator adds it in the
feature worktree and runs `pnpm supply-chain` before dispatching the subtask,
and asks the developer about any unvetted crate then, not at handoff. Workers
still never add exemptions.

## Settings transfer compatibility

Treat the encrypted settings export as a persistent, cross-version format. Do not remove a field, add a required field, or change a field's meaning under the existing format version without a backward-compatible default or migration. If compatibility cannot be preserved, bump the format version intentionally and keep support for importing earlier versions. Every transfer schema change must include regression coverage for exports produced by the preceding schema.

## Email rendering

ThreeStrands renders untrusted sender HTML inside a sandboxed, CSP-scoped iframe. Keep that trust boundary intact, but treat safe sender-authored structure as the source of truth.

- Do not remove markup solely because it is empty, whitespace-only, or visually redundant. Sanitization removes unsafe capabilities, not layout structure.
- Never branch on a sender, domain, brand, provider class, provider ID, or one captured template. A compatibility fix must express a provider-neutral rendering or security invariant and include at least two structurally different fixtures.
- Add CSS properties by complete capability family (typography, box model, table, flex/flow, visibility, or cosmetic). Document why the family cannot fetch resources, execute code, escape the iframe, or create an unsafe interaction.
- Put every numeric limit in `src/emailRenderingPolicy.ts`. Use the shared parser and test below-limit, exact-limit, and above-limit behavior. Do not silently clamp values in component code.
- Keep iframe fallback CSS low-specificity and non-invasive. It must not override author CSS or HTML presentational attributes such as table cell spacing.
- Quote folding must use semantic, conservative evidence. Provider-specific selectors are prohibited in production quote detection; uncertain quoted content stays visible.
- Any remote image or background URL must remain behind the existing native proxy and blocked-source flow. Do not admit CSS URLs through a new path.
- Rendering changes require security-negative tests and visual or fixture-based regression coverage. If a provider-specific exception appears unavoidable, stop and document the invariant and review need instead of adding it silently.

## Handling outside data

Never `panic!`, `unwrap`, `expect`, `assert!`, or index unchecked on data that
came from the wire, a connector, another device, an enrollment request, a file
the user opened, or any source this device doesn't control. Return an error, or
`None` when callers can't tell the reasons apart, and test the refusal at the
boundary. Reject an invalid key, length, or format where it enters, not where
it is first used.

## Application versioning

Do not change the application version. `pnpm release` picks it when the
developer cuts a release, from the changelog entries waiting in `changes/`, and
writes it to `package.json`, `src-tauri/tauri.conf.json`, `src-tauri/Cargo.toml`,
and the `threestrands` entry in `src-tauri/Cargo.lock`. If a change is
intentionally incompatible and needs a major version, say so in the final
summary so the developer can release it with `--major`.

## Changelog

`CHANGELOG.md` feeds GitHub release notes and the website's changelog page, so
users read it. Whenever a task changes the shipped application in a way users
can notice, add a new file in `changes/`, named after the task's branch (for
example `changes/starred-inbox-tab.md`). See `changes/README.md` for the
format. Do not add entries to `CHANGELOG.md` itself.

- Use `### New`, `### Improved`, or `### Fixed`, in that order. The group
  sets the release's version: any **New** entry makes it a minor release, so
  use **New** only for new functionality, not for improvements to an existing
  feature. Never write a `##` heading.
- Write one or two plain sentences for someone who uses the app, not someone
  who reads the code: what they can now do, or what no longer goes wrong. Name
  features as the UI does (**Settings → Mail Accounts**). No file names,
  components, schema versions, phases, or ticket language.
- Add to an existing entry about the same feature rather than adding a near
  duplicate, whether it is in another `changes/` file or under
  `## Unreleased` in `CHANGELOG.md`. Skip changes users cannot notice:
  refactors, tests, internal hardening, and development tooling.
- Run `node --test scripts/changelog.test.mjs` after editing; it rejects any
  other structure.

