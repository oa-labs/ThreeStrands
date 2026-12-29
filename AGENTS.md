# Agent guidance

Workflow parameters are in [`agents.toml`](agents.toml).

Before planning in Beads, delegating, or working as a delegated agent, read the
[agent workflow runbook](docs/agent-workflow.md) for this project's worker
commands and sandbox settings.

## Worktree

Do every file-changing task in its own worktree on a new branch from `master`,
under `../dispatch-worktrees/<branch>` from the primary checkout — never edit
the primary checkout. This applies even when the shared `tart-vm` rules are not
installed in the current CLI (for example on the host or after reinstalling a
CLI). In the Tart VM, run `git fetch origin` first and branch from
`origin/master`; branch names contain no `/`. Commit on the branch and leave
the worktree and branch for `land`/`prune`. Started inside a task worktree? Work
there; don't create another.

## In the Tart VM (`origin` under `~/Source/.host/`)

- Read [Landing work from the VM](DEVELOPERS.md#landing-work-from-the-vm)
  before starting work there.
- Run cargo from a worktree with
  `CARGO_TARGET_DIR=~/Source/.cargo-target CARGO_INCREMENTAL=0`. For
  `cargo test` in `src-tauri`, also set
  `CARGO_TARGET_AARCH64_APPLE_DARWIN_RUNNER=env`. Set these on the command line
  and leave `.cargo/config.toml` alone. Delegated workers use the
  [sandbox build settings](docs/agent-workflow.md#workers-run-sandboxed).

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
  `cargo test <module-or-test-name>` in the relevant Rust workspace. When
  iterating in `src-tauri`, pass `--lib`
  (`cargo test --manifest-path src-tauri/Cargo.toml --lib <module-or-test-name>`):
  bare `cargo test` compiles `threestrands_lib` twice (once as an `.rlib` for
  `main.rs` and the worker integration tests, and once as the unit-test binary),
  so `--lib` roughly halves edit-compile-test rebuilds. Reserve bare
  `cargo test` for final handoff or worker-binary changes. Before handoff, run
  the broader suites required below. Read the summary and failing cases first,
  and open more source or logs as needed.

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

Before handoff, run every `validate` command in `agents.toml`: the frontend
tests, lint, both type checks, and the Rust tests in `src-tauri` and at the
repository root (mail parsing lives in `crates/mail-mime`). For single-side
branches during development, `pnpm validate:changed` (supports `--dry-run`)
runs only the checks affected by changed paths — including cross-boundary
checks such as `src/data/commandContract.test.ts` when command handlers change
— and automatically uses `THREESTRANDS_TEST_WORKERS=max` when Rust tests are
skipped. Cross-stack changes, unknown paths, and release preflight still run the
full `validate` suite unconditionally. CI runs
lint, typechecks, and JavaScript tests (`lint.yml`) plus Windows Rust tests
and the NSIS installer build (`windows-build.yml`)
on pushes to master, so direct `tart-vm mac land` merges still get post-push
CI — but it runs after landing and does not replace running `validate` before
handoff. Linux container tests/builds (`linux-build.yml`) and Android
(`android-build.yml`) run on pull requests and manual `workflow_dispatch`
(which can target any branch before landing, no PR needed) rather than on
master pushes. Release builds (`release.yml`) run JavaScript tests once in
`validate`; macOS-only `cfg(target_os = "macos")` tests run in CI only in
`release.yml`'s macOS job (and locally in release preflight).

The pnpm commands and the cargo commands don't depend on each other: run them
as two chains at once (in the VM this took a full run from about 4½ minutes to
under 4). Within each chain, run the commands one after another. The two cargo
commands share the target directory, so a second cargo would only wait for the
first one's lock.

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

## UI and design

Before changing UI layout, side panels, modals, forms, shortcuts, icons, or
AI-assisted interactions, read [Design standards](DESIGN.md). Reuse the shared
primitives it lists (`ContextSectionHeader`, `ContextRow`,
`WorkspaceContextRail`, `Modal`, `InlineConfirm`, `AttachmentIcon`,
`ICON_SIZE`, `formatShortcut`) and tokens in `src/styles/tokens.css` rather
than inventing one-off styles or components.

## Stylesheet

When a change touches a feature's styles, move that feature's stray rules into
its partial in `src/styles/` in a commit of its own, and run
`pnpm css:move-check` as [The app stylesheet](DEVELOPERS.md#the-app-stylesheet)
describes. Leave rules with hard or co-occur conflicts where they are, and
name any possible conflicts you accepted in the summary.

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

## Mail safety and AI data boundaries

Before changing Mail Trust checks, bulk detection, pre-send warnings, Muted
Senders sync rules, or AI context-sharing/proactive-brief behavior, read
[Mail safety and privacy invariants](docs/mail-safety-invariants.md) and
[Data-sharing and privacy boundaries](docs/ai-request-foundations.md#data-sharing-and-privacy-boundaries).
Do not weaken these boundaries or make silent network/AI disclosures.

## Handling outside data

Never `panic!`, `unwrap`, `expect`, `assert!`, or index unchecked on data from
the wire, a connector, another device, an enrollment request, or a file the user
opened. Return an error, or `None` when callers can't tell the reasons apart,
and test the refusal at the boundary.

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
