# Agent guidance

## Multi-agent orchestration

An agent the developer runs directly handles orchestration and implementation.
Use Beads for multi-step tasks and claim each bead before editing. Implement
changes under about 50 lines or tightly coupled core refactors directly.
Delegate other self-contained subtasks.

Before planning in Beads, delegating, or working as a delegated agent, read the
[agent workflow](docs/agent-workflow.md). Follow the worktree and Tart VM rules
below, including the runbook's worker sandbox settings when applicable.

## Working tree

Do every task that changes files in its own git worktree on a new branch from
`master` (for example under `../dispatch-worktrees/<branch>`), never in the
developer's primary checkout. Other agents and the developer may be editing the
primary checkout at the same time. If you were started inside a task worktree
(not the primary checkout), work there; don't create another.

Exception: documentation-only changes and small bug fixes may be made directly
in the primary checkout. Touch only the files the change needs, check the
checkout's status first, and leave any other agent's uncommitted edits alone.
The rules below still apply.

- Do not run `git stash`, `git checkout`, `git reset`, or other commands that
  rewrite files in the primary checkout.
- Run tests and make changelog edits inside the worktree. A changelog entry
  that accompanies a code change does not qualify for the documentation-only
  exception above.
- Merge into the primary checkout only when the developer asks. Before merging,
  check the primary checkout's status and report any files another agent has
  also changed.
- Leave nothing behind. Once the branch is merged, or the developer drops the
  work, remove the worktree (`git worktree remove`) and delete its branch. A
  worktree should exist only while its task is in progress or waiting to be
  merged. Mention any still waiting in the final summary.

### In the tart VM

A Git origin under `~/Source/.host/` identifies the developer's Tart VM.
Read [Landing work from the VM](DEVELOPERS.md#landing-work-from-the-vm)
before starting work there.

- Run `git fetch origin`, check for landed worktrees as described in the
  landing guide, and branch from `origin/master`.
- Leave the ready feature branch and its clean worktree in place for the
  developer to land from the host. Never merge into the VM's `master` or
  push from the VM. Remove a pending feature worktree only if the developer
  drops the work.
- Run cargo from a worktree with
  `CARGO_TARGET_DIR=~/Source/.cargo-target CARGO_INCREMENTAL=0`. For
  `cargo test` in `src-tauri`, also set
  `CARGO_TARGET_AARCH64_APPLE_DARWIN_RUNNER=env`. Set these on the command line
  and leave `.cargo/config.toml` alone. Delegated workers use the
  [sandbox build settings](docs/agent-workflow.md#workers-run-sandboxed).
- Report any divergence between the VM's primary `master` and
  `origin/master`. In the final summary, put `tart-vm mac land <branch>` on
  its own line for each branch waiting to land.

## Testing

Agents own the automated test suite; the developer owns hands-on verification
of the running app.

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

Run affected Playwright specs for compose, triage, and email rendering changes.
Focused coverage must exercise the affected workflows and browser engines.
Include WebKit for behavior that depends on the macOS web view. Run the full
`pnpm test:e2e` suite for shared changes with broad or uncertain effects or
when the developer requests it. Report the scope you ran.

Let Playwright manage its test server. Leave hands-on UI verification to the
developer. Do not start the dev server manually, click through the UI, take
screenshots, or use a browser to judge look and feel. See
[Running browser tests](DEVELOPERS.md#running-browser-tests) for commands and
reruns.

## Dependencies

When a change adds or updates an npm package or Rust crate, follow
[Dependency safety](DEVELOPERS.md#dependency-safety) and run `cargo vet` and
`cargo deny` in the affected workspace.

Before handing over a branch that touches any `Cargo.toml`, `Cargo.lock`,
`supply-chain/`, `src-tauri/supply-chain/`, or `deny.toml`, run
`pnpm supply-chain`. It runs the same four `cargo vet` and `cargo deny` checks
as CI, plus a check that no locked crate version is under 7 days old. It takes
seconds and fetches the pinned tools on first use, so run it on any branch. If
a check also fails on `origin/master` (try a temporary detached worktree, not
the primary checkout), the failure isn't the branch's: report it and don't fix
it there.

Never relax `pnpm-workspace.yaml` policies, add `cargo vet` exemptions or
certifications, ignore an advisory, add an exclusion to
`supply-chain-release-age.json`, or downgrade a crate. Name the package and
version in the summary and let the developer decide. When a decomposition adds
a crate or package, the orchestrator adds it in the feature worktree, runs
`pnpm supply-chain`, and asks the developer about any unvetted crate before
dispatching the subtask.

## Settings transfer compatibility

Before changing exported settings or the import path, read
[Format and compatibility](docs/settings-transfer.md#format-and-compatibility).
Preserve compatibility with existing exports. Cover every schema change with
regression tests for exports produced by the preceding schema.

## Email rendering

Read the [email rendering policy](docs/email-rendering-policy.md) before
changing rendering, sanitization, quote folding, or image loading. Preserve
safe sender-authored structure, keep untrusted HTML in the restrictive,
CSP-scoped sandboxed iframe, and keep remote images and backgrounds behind
the native proxy and blocked-source flow. Use provider-neutral fixes and
cover rendering changes with security-negative and visual or fixture-based
regression tests.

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

For user-visible changes, follow the
[pending changelog entry guide](changes/README.md).
Add a branch-named entry in `changes/` or update an existing entry for the
same feature. Run `node --test scripts/changelog.test.mjs` after editing.
