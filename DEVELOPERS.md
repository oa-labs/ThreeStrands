# Developing ThreeStrands

This guide covers building, testing, and releasing ThreeStrands from source.
For what the app does and how to install it, see the [README](README.md).
Start with the repository rules in [`AGENTS.md`](AGENTS.md). It links to
feature policies and the [agent workflow runbook](docs/agent-workflow.md).

The detailed product definition, architecture, and delivery roadmap are in
[`PLAN.MD`](PLAN.MD).

## Implementation status

The browser development build runs against deterministic fixtures. The native
Tauri build uses local SQLite through the same typed client interface. User
documentation lives in [`site/docs/`](site/docs/) and live-account release
checks are listed below; architecture and design notes live in [`docs/`](docs/).

## Getting started

Prerequisites:

- Node.js 22 or newer
- Rust stable installed through `rustup`
- the [Tauri 2 platform prerequisites](https://v2.tauri.app/start/prerequisites/)

Optional:
- Beads via `bd init --skip-agents --skip-hooks --stealth`

```sh
pnpm install
pnpm dev       # browser preview with fixture mail
pnpm lint
pnpm test
pnpm test:e2e  # first run: pnpm exec playwright install chromium webkit
pnpm build
pnpm tauri dev # native app with local SQLite
```

`pnpm test` runs the desktop and mobile frontend suites with Bun. The first
run downloads a checksum-pinned Bun canary to the user's cache. This build
has the Vitest compatibility the suite needs. pnpm installs the project
dependencies. To run a subset, pass a file path or name filter, for example
`pnpm test apps/mobile`. Use `pnpm test:watch` for watch mode and
`pnpm test:coverage` for the Vitest coverage reports.

CI runs `pnpm lint`, the TypeScript checks, and the JavaScript tests
(`lint.yml`) and the Windows Rust tests and NSIS build (`windows-build.yml`)
on pull requests and pushes to master. `linux-build.yml` (Linux container
Rust tests and packages) and `android-build.yml` run on pull requests and
manual `workflow_dispatch` (including `gh workflow run linux-build.yml --ref
<branch>` on a branch before merging) rather than on pushes to master;
`release.yml` runs the JavaScript tests once in `validate` and builds the
platform release packages on version tags, and macOS-only tests run in
release preflight and `release.yml`'s macOS job.
It does not run `pnpm test:e2e`: the Playwright suite is a local check. See
[Running browser tests](#running-browser-tests) for coverage and commands.

Rust code is formatted with `rustfmt`, and CI rejects unformatted code. The
root workspace excludes `src-tauri`, so format both:

```sh
cargo fmt --all
cargo fmt --all --manifest-path src-tauri/Cargo.toml
```

Linux release packages are built in the repository's reproducible Ubuntu
devcontainer. It produces x86-64 Debian, RPM, and AppImage artifacts whether
the host is Linux or Apple Silicon. See the [Linux build guide](docs/linux-builds.md).

### Running browser tests

Follow the [browser coverage rules](AGENTS.md#browser-tests). Select the
affected spec, use `--project` for the browser engine, and use `--grep` for the
workflow. Add `--list` to see the selected cases without launching a browser.

```sh
pnpm test:e2e tests/e2e/read-triage.spec.ts --project=chromium --grep 'recent email subjects'
```

- Group related specs in one invocation to share server startup. After a
  failure, rerun the affected test by name, or use `--last-failed` with the
  same Playwright output directory. Compare suspected baseline failures with
  the same focused filters on the base commit.
- On a shared VM, prefer running the full frontend and browser suites one at
  a time. Avoid overlapping Playwright runs that use the same port. The default
  local configuration can reuse an existing server, so use separate ports for
  concurrent runs from different worktrees. Limit `--workers` when the VM is busy.

### The app stylesheet

`src/styles.css` imports the partials in `src/styles/` in cascade order. Each
partial began as a slice of one older file, so some rules sit outside their
feature's partial. Move them when a branch already changes that feature, not
in a separate cleanup:

- Put the move in a commit of its own, with no other edits to the moved rules.
  The move check matches rules by their text, so a rule that is both edited
  and moved shows up only as "not checked".
- Run `pnpm css:move-check`. It compares the stylesheet with the branch point
  on `origin/master` (`--base <ref>` picks another commit, such as the
  commit before the move) and lists rule pairs whose order changed and that
  could now resolve differently: same specificity, overlapping properties,
  and selectors that may match one element.
  - **hard** and **co-occur** conflicts fail the check. Leave those rules
    where they are.
  - **possible** conflicts are listed for review: the two rules use
    different classes, never found together in one source literal. Check
    that no element carries both, for example through a `className` prop
    passed to a shared component. `--strict` makes them fail too.

`pnpm css:unused` lists classes in the stylesheet that no source file,
class-name pattern, or dependency seems to emit, and marks the rules that
would go with them. It is a list of candidates and deletes nothing. Confirm
each one before removing it, and update any test the report says names it.

## Dependency safety

npm packages and Rust crates run code on the machine that builds them: npm
packages whenever a tool like Vite, Vitest, or ESLint loads them, and crates
through build scripts and procedural macros on every build, including the
background checks rust-analyzer runs in your editor.

### Development container

`.devcontainer/dev` is a native-architecture Ubuntu container (arm64 on Apple
Silicon) for day-to-day work, so that code runs in Linux, not on your Mac. In
VS Code, run **Dev Containers: Reopen in Container** and pick **ThreeStrands
development**. It installs the locked dependencies and Playwright's Chromium and WebKit,
and keeps `node_modules` and both Cargo `target` directories in named volumes
so they never mix with macOS build output.

Use it for `pnpm dev`, `pnpm lint`, `pnpm test`, `pnpm test:e2e`, `pnpm build`,
`cargo test`, `cargo clippy`, and rust-analyzer. It cannot build or run the
macOS app, and code under `#[cfg(target_os = "macos")]` is not compiled there;
`pnpm tauri dev` and macOS builds run on the host or in the
[macOS VM](#macos-vm-tart). The
**ThreeStrands Linux build** container remains the x86-64 release environment.

The container is a boundary for your files and keychain, not for the
repository: the checkout is mounted read-write, so anything that runs inside
can edit sources or `.git/hooks`. VS Code also forwards your Git credentials
and SSH agent into the container by default. Review diffs before committing
from the host.

### macOS VM (Tart)

To build and run the macOS app without dependency code running on your Mac,
work in a Tart macOS VM managed by the separate `tart-vm` tool. Its README
covers installing it, the projects files, SSH and VS Code setup, toolchains, and
moving work in and out. Add this repository's primary checkout to the macOS
VM's projects file (`~/.config/tart-vm/mac-projects`) under the name
`threestrands`, then run `tart-vm mac sync`:

```text
threestrands=/Users/you/Source/dispatch
```

The VM then works in `~/Source/threestrands`. It sees only commits that
`tart-vm mac sync` has sent it; `scripts/vm-build.sh` and `scripts/release.sh`
sync first. In the VM, build and run as usual:

```sh
pnpm tauri dev
pnpm tauri build --debug --bundles app --config '{"bundle":{"macOS":{"signingIdentity":"-"}}}'
```

The `--config` override signs ad hoc, because the VM has no Developer ID
certificate. `--debug` skips the [Gmail OAuth credentials](#gmail-oauth-credentials)
that release builds require.

To build a committed branch from the host and copy the app back, run:

```sh
scripts/vm-build.sh build                    # current branch, debug
scripts/vm-build.sh build --branch master --release --sign
scripts/vm-build.sh build --branch master --release --dmg   # installer for other Macs
```

`build` starts the VM headless if it is stopped, checks the branch out in a
persistent VM worktree (`~/Source/threestrands-build`, or
`THREESTRANDS_VM_BUILD`), builds with ad hoc signing and Cargo's target at
`src-tauri/target`, and copies the app to `artifacts/macos-vm/`. Release
preflight (`scripts/release.sh preflight` and the check before a release
bumps) reuses this same worktree and Cargo target so their caches stay warm
for each other; both scripts hold a kernel file lock (`<worktree>.lock`, an
empty file that stays on disk) while checking out and building so they never
check out over each other. A busy worktree fails fast rather than waiting;
the kernel releases the lock automatically once the holding run's processes
exit, even if a run is killed, so stale locks never block later runs.
`build` copies its app bundle right after building; `pull-app` only copies a
build you ran by hand in the main VM checkout (`~/Source/threestrands`), and
preflight builds test binaries rather than `.app` bundles. The VM sees only
commits, so uncommitted changes are not built. `--release` needs the Gmail
OAuth credentials set in your host shell; they reach the VM over SSH stdin, not
a command line. `scripts/vm-build.sh pull-app` copies a build made by hand in
`~/Source/threestrands`.

`--sign` (or `scripts/vm-build.sh sign-app`) signs that copy on the host with
the Developer ID identity, the hardened runtime, and a timestamp, as Tauri
does. Keep the Developer ID key out of the VM: any dependency code that runs
there could read it. `codesign` only hashes the bundle and runs nothing from
it. `--notarize` (or `scripts/vm-build.sh notarize`) then submits the signed
copy to Apple's notary service from the host and staples the ticket, using the
notarytool keychain profile named by `APPLE_KEYCHAIN_PROFILE` (create one with
`xcrun notarytool store-credentials`). The VM never receives `APPLE_*`
credentials. Updater-signed releases still come from the release workflow.

`--dmg` (or `scripts/vm-build.sh dmg`) builds the drag-to-install disk image
that `pnpm tauri build` used to make. The VM builds only the app, because a
disk image made there would hold an app signed only ad hoc. `--dmg` implies
`--notarize` and needs `--release`. It packages the notarized app with an
Applications shortcut, then signs, notarizes, and staples the image on the
host. The image is named after the built app's version and architecture, as
Tauri names its own, for example `artifacts/macos-vm/ThreeStrands_1.2.3_aarch64.dmg`.

Running a copied app on the host runs its dependency code there. Debug and
local builds use the installed app's identifier (`app.threestrands.mail`), so
they open your real mailbox, settings, and keychain items. Test inside the VM
unless you mean to do that. Before running a VM-made branch on the host,
review it, especially changes to `pnpm-lock.yaml`, `Cargo.lock`, and
`supply-chain/`.

#### Landing work from the VM

Follow the [Tart VM rules](AGENTS.md#in-the-tart-vm-origin-under-sourceshost) when preparing a branch.
The shared Cargo target directory and disabled incremental builds conserve VM
disk space. The test runner override bypasses the repository's signing runner
because it cannot sign test binaries in the VM.

From the host, the developer runs `tart-vm mac land <branch>`. It signs
copies of the branch's commits, fast-forwards the host's `master` when
possible, or makes a signed merge commit if the branches merge cleanly. It
then removes the branch and worktree from the VM.

- Leave a clean worktree for landing. Remove temporary symlinks such as
  `node_modules` and check `git status --short`. Landing refuses untracked
  files.
- A branch behind `origin/master` can land if it merges cleanly.
- If `land` reports conflicts, run `git fetch origin` in the branch's worktree
  and merge or rebase `origin/master` into it. Resolve the conflicts yourself,
  rerun the tests affected by the conflicting files and by the combined
  changes, and ask the developer to run `land` again. If `land` says some of
  the branch's commits have already landed, rebase it onto `origin/master`,
  which drops them. The developer may need to run `tart-vm mac sync` first, so
  that `origin/master` has their latest commits.
- After fetching at task start, look for branches whose changes have landed.
  For task branches with commits of their own, `git cherry origin/master <branch>`
  should show no `+` lines when the changes are present. Remove the worktree
  with `git worktree remove` and then delete the branch. If removal refuses
  because of uncommitted changes, keep the worktree and report it. The developer
  can also run `tart-vm mac prune` from the host.

If `tart-vm mac land` or `tart-vm mac prune` reports that the VM's `master`
has unlanded commits and was not updated (for example after amending or
rebasing a commit on the host), confirm the VM's primary checkout has no wanted
work and reset it cleanly to `origin/master` from the host:

```sh
tart-vm mac ssh "git -C ~/Source/threestrands fetch origin && git -C ~/Source/threestrands reset --keep origin/master"
```

### npm

`pnpm-workspace.yaml` adds to pnpm's defaults, which already refuse dependency
install scripts that are not explicitly allowed:

- `minimumReleaseAge: 10080` — new versions are not installed until they have
  been public for 7 days. Most compromised releases are removed within that
  window. To take an urgent fix sooner, add that exact version to
  `minimumReleaseAgeExclude`. This covers pnpm itself: keep `PNPM_VERSION`
  in `.devcontainer/Dockerfile` equal to `packageManager` in `package.json`,
  or the container's pnpm will try to switch to a version the rule may still
  hold back.
- `trustPolicy: no-downgrade` — installs fail when a package version has
  weaker publishing evidence (trusted publisher, provenance) than an earlier
  release, a common sign of a hijacked maintainer account.
  `trustPolicyExclude` lists reviewed exceptions, such as `semver@6.3.1`, a
  legitimate 6.x backport published after provenance-signed 7.x releases.

### Rust

Both Cargo workspaces (the root `crates/` workspace and `src-tauri`) are
checked with [`cargo vet`](https://mozilla.github.io/cargo-vet/) and
[`cargo deny`](https://embarkstudios.github.io/cargo-deny/). Both tools are
installed in the development container. Elsewhere, `pnpm supply-chain`
runs the four checks below, plus the crate age rule, with pinned,
checksum-verified copies of the tools (cached under `~/.cache/threestrands/supply-chain-tools`), keeps going after a
failure, and prints a pass/fail line per check.

```sh
pnpm supply-chain                              # all checks, including crate age
cargo vet                                      # root workspace
(cd src-tauri && cargo vet)
cargo deny check advisories sources            # uses deny.toml
cargo deny --manifest-path src-tauri/Cargo.toml check advisories sources
```

`cargo vet` imports audits published by Mozilla, Google, the Bytecode
Alliance, and others (`supply-chain/` and `src-tauri/supply-chain/`). Crates
locked before it was adopted are listed as exemptions. Any new crate or
version must be covered by an imported audit, audited with `cargo vet
certify`, or deliberately exempted, so dependency changes show up in review.
After a dependency change, run `cargo vet` in the affected workspace; `cargo
vet suggest` lists the smallest diffs to review. `cargo vet prune` drops
exemptions that imported audits now cover.

`cargo deny` fails on RustSec security advisories, yanked crates, and
dependencies from any source other than crates.io.

Like npm's `minimumReleaseAge`, crates.io versions in either `Cargo.lock` must
have been published at least 7 days ago (workspace, path, and git packages are
skipped). `pnpm supply-chain` and CI fail otherwise, listing each version with
its publish date and the date it becomes eligible. To take an urgent fix sooner,
add that exact version to `exclude` in `supply-chain-release-age.json` with a
reason. Exclusions never match the next release, and the check warns when one is
no longer needed. Publish times come from the crates.io sparse index (`pubtime`),
with a rate-limited API fallback, and are cached in
`~/.cache/threestrands/crate-publish-times.json`.
`node scripts/supply-chain.mjs --only release-age` runs just this check.

The **Supply chain** workflow (`.github/workflows/supply-chain.yml`) runs all
five checks on pull requests that touch Cargo manifests, lockfiles, audit
files, or the pinned tool versions, on every push to `master`, and weekly,
since new advisories can fail an unchanged lockfile. It installs pinned, checksum-verified release
binaries; keep their versions in step with `CARGO_VET_VERSION` and
`CARGO_DENY_VERSION` in `.devcontainer/Dockerfile` and `scripts/supply-chain.mjs`
(`node --test scripts/supply-chain.test.mjs` fails if they drift).

## Releases

Changes don't bump the version. Between releases, `package.json` and the
other version files hold the last released version, and each change adds its
release notes as a file in [`changes/`](changes/README.md). The release picks
the version. With everything for the release on `master`, run:

```sh
scripts/release.sh          # on a host without Node; uses the macOS VM (see above)
pnpm release                # where Node is installed
```

A release builds for Apple Silicon and Intel Macs. When the Intel build can't
run, `pnpm release --no-intel` or `scripts/release.sh --no-intel` leaves it
out by adding the line `Intel: skipped` to the signed tag's message, which the
release workflow reads back; any other tag, including a lightweight one,
builds both. A release without Intel leaves it out of the assets and
`latest.json`, so Intel Macs keep their version until a release includes
them, and its notes open by linking the latest published release that has an
Intel installer. Re-cutting a release decides again, so pass `--no-intel`
again if the first cut had it.

The release checks that the version in `package.json` matches the Tauri
configuration, Cargo manifest, and application entry in `src-tauri/Cargo.lock`,
that `CHANGELOG.md` and every file in `changes/` are well formed, and that
`pnpm supply-chain` (`cargo vet`, `cargo deny`, and crate release age) passes. It then
folds the `changes/` files into `## Unreleased`, in file-name order after any
entries already there, and picks the next version: minor when any entry is
under **New**, otherwise patch, even with no entries at all. It sets that
version in all four files, stamps the entries with the version and today's
date, sets each help page marked `reviewed: next` to the version (a beta
leaves them for the stable release), deletes the `changes/` files, and commits all of it as `Release
v<version>`. Then it pushes `master`, creates a signed `v<version>` tag, and
pushes that tag.

Pass `--major` for the next major version, or an exact version, such as
`0.57.0-beta.1` for a beta prerelease or `0.60.0` to skip ahead; with
`pnpm`, that's `pnpm release --major` or `pnpm release 0.57.0-beta.1`. Passing
the current version re-cuts it (see below). A version older than the current
one is refused.

The release requires `master`, a clean working tree, a tag that doesn't exist
yet, and your configured Git signing key. It checks everything it can before
changing any file, and stops if any Git command fails.

`scripts/release.sh` does the checks, version, and changelog work in the
[macOS VM](#macos-vm-tart) against the committed `master`, shows you the
resulting changes, and asks before it applies and commits them and does the
pushes and the signed tag on the host, with your Git signing key and
credentials. `--dry-run` stops after showing the changes; `--yes` skips the
question. `scripts/release.sh docs` lists names missing from the docs, like
`pnpm release:docs`. It also refuses to release when `master` is behind
`primary/master`.

Before bumping the version, a normal release runs
`scripts/preflight-release.sh` in the macOS VM on the committed HEAD.
Preflight reuses `vm-build.sh`'s persistent VM build worktree (by default
`~/Source/threestrands-build`; `THREESTRANDS_VM_BUILD` sets the shared
worktree for both scripts and `THREESTRANDS_VM_PREFLIGHT_WORK` overrides it
for preflight only) and its `src-tauri/target` and `node_modules`, so local
builds and preflights share warm Cargo and `pnpm` caches. A forced checkout
and `git clean -fd` reset tracked and untracked files each run without
deleting ignored caches; preflight and `vm-build.sh` serialize through a
kernel file lock on `<worktree>.lock` (failing fast when another run is
active, and released automatically by the kernel once the holding
processes exit, even on kill). Only a registered worktree of the VM clone
is ever reset; if another directory or non-worktree sits at that path, the
run refuses and leaves it untouched. The version bump still
runs in a throwaway worktree. The preflight runs fast checks first, in order and stopping at the first
failure: `pnpm install --frozen-lockfile`, `pnpm lint`,
`pnpm exec tsc --noEmit` (app and site), `pnpm supply-chain`, and
`cargo fmt --all --check` (workspace and `src-tauri`). It then runs the
frontend/script test chain (`pnpm test`, followed by the
release/changelog/license/supply-chain `node --test` scripts) in parallel with
the Rust test chain (`cargo test --locked` for `src-tauri`, followed by the
workspace). If any check fails, the release aborts before any file, commit, tag,
or push changes. `--dry-run` runs the preflight by default too; pass
`--skip-preflight` to skip it for a re-cut or a quick diff preview. To run
the checks on their own, without bumping, committing, tagging, or pushing,
run `scripts/release.sh preflight` (it warns that uncommitted changes are
not checked, because the VM sees only commits).

Before stamping, it warns about bold UI names in the unreleased **New** and
**Improved** entries that appear nowhere in `site/docs` or `site/index.html`,
then releases anyway. Run `pnpm release:docs` (or `scripts/release.sh docs`)
to see that list before releasing. Update the docs, or add names the site words differently to
`DOCS_CHECK_IGNORED` in `scripts/release.mjs`.

The release workflow builds installers and attaches them to a draft GitHub
Release for installation checks before publishing. If the final tag push fails,
retry `git push origin v<version>`; the signed tag already exists locally.

Only the requested macOS builds are required. Tests run once, in the Apple
Silicon build. If the Linux or Windows build fails, the
draft is still created without that platform's installers and without its entry
in `latest.json`, and the run summary names what is missing. Copies on that
platform keep their current version until a later release includes it. To fill
the gap before publishing, re-run the failed job and then the release job.

### Release builds on your own Mac

The macOS builds can run on your Mac instead of GitHub's, which bills each
macOS minute. `scripts/release-runner.sh`, run on the host, serves each
release job in a throwaway tart VM: it clones a base VM, registers a
single-use GitHub Actions runner in the clone, lets it take one job, then
deletes the clone. The signing secrets stay in GitHub's repository secrets and
exist only inside that clone during its job, as on GitHub's runners. Don't
serve release jobs from the development VM: agents and work-in-progress
branches run code there, and the Developer ID and updater keys must stay out
of it (see [macOS VM](#macos-vm-tart)).

The `MACOS_RELEASE_RUNNER` repository variable picks where the macOS jobs run.
Unset, they run on GitHub's Macs; Linux and Windows always do.

Set up once, on the host. Sign `gh` in with admin access to the repository
(`gh auth login`, or a fine-grained token with **Administration: write**),
then run:

```sh
scripts/release-runner.sh setup      # --image IMAGE picks the image, --replace rebuilds
```

`setup` first sets **Settings → Actions → General → Approval for running fork
pull request workflows** to require approval for all outside contributors.
The repository is public, so otherwise a fork's pull request could run its own
workflow on your Mac; `serve` refuses to start while the setting is anything
else, and `scripts/release-runner.sh require-approval` sets it alone. Then it
builds the base VM `threestrands-release-base` from a Cirrus Labs macOS image
with Xcode 26 (`ghcr.io/cirruslabs/macos-tahoe-xcode:latest`), refusing an
image with an older Xcode, which can't build the Icon Composer app icon. It
logs in once with the image's password (`admin`) to install your SSH public
key, installs the latest Apple Silicon
[Actions runner](https://github.com/actions/runner/releases) in
`~/actions-runner` after checking GitHub's published SHA-256, and turns off
SSH password logins. The runner isn't registered; each job registers its own.
The base holds no secrets, jobs never change it, and the workflow installs
Node, pnpm, and Rust itself. If a step fails, `setup` deletes the half-built
VM and leaves any existing base alone.

Then start serving and point the macOS jobs at it:

```sh
scripts/release-runner.sh            # serves until interrupted; --jobs N stops after N
gh variable set MACOS_RELEASE_RUNNER --body '["self-hosted", "threestrands-release"]'
```

Keep `scripts/release-runner.sh` running, and the Mac awake, while a
release builds; queued jobs wait for it. If a job can't start, for example
because a freshly booted VM is slow to answer, it deletes that VM and tries
again with a fresh one, and stops after three failures in a row. A release uses one clone per macOS
build, one after another, because macOS runs at most two VMs at a time and the
development VM may be one. The `RUNNER_*` settings listed at the top of the script
change its defaults. To go back to GitHub's
Macs, run `gh variable delete MACOS_RELEASE_RUNNER`.

### Release notes and the changelog

`CHANGELOG.md` is the only source of release notes; `changes/` holds the
entries waiting for the next release. The draft release's notes
combine every changelog section newer than the last *published* release (drafts
never shipped, so they don't count), grouped as New, Improved, and Fixed, with a
link to the code changes. The marketing site's `changelog.html` shows the same
released sections; `## Unreleased` entries and `changes/` files stay off the
site until a release stamps them.

If a release build fails before its draft is published, fix it on `master`,
then move the tag by releasing the same version again:

```sh
git tag -d v<version> && git push origin :refs/tags/v<version>
pnpm release <version>
```

`scripts/release.sh <version>` works the same way.

Entries added since the first attempt merge into that version's section. Once a
release is published, always ship fixes under a new version.

### Automatic updates

Installed copies check
`https://github.com/oa-labs/ThreeStrands/releases/latest/download/latest.json`
at launch and every six hours, and install only after the user chooses
**Install and restart**. GitHub's "latest" release excludes drafts and
prereleases, so publishing a stable draft is what offers it as an update; betas
are never offered. The Mac app and the AppImage replace themselves. Mac copies
still running from the disk image, and deb and rpm installs, are linked to the
release page instead. Development builds never check.

Every update is signed with a Tauri updater key, separate from the Apple
certificate. The app trusts only the public key in `src-tauri/tauri.conf.json`
(`plugins.updater.pubkey`), and `pnpm release` refuses to tag without it. To
set it up once:

```sh
pnpm tauri signer generate -w ~/.tauri/threestrands-updater.key
```

Put the contents of `~/.tauri/threestrands-updater.key.pub` in
`plugins.updater.pubkey`, and add the private key file's contents and its
password as the `TAURI_SIGNING_PRIVATE_KEY` and
`TAURI_SIGNING_PRIVATE_KEY_PASSWORD` repository secrets. Keep an offline backup
of the private key and password. If they are lost, installed copies can never
be updated again and every user must reinstall by hand.

Release builds pass `src-tauri/tauri.updater.conf.json`, which makes Tauri sign
the update packages; local builds don't, so they need no key. Before
publishing, the release job verifies every signature against the configured
public key, so a mismatched secret fails the release instead of users' updates.

## Marketing screenshots

The browser preview can run against a fictional showcase mailbox instead of
the test fixtures. It has two accounts, multi-message threads, calendar,
tasks, and contacts, and every address is on a reserved `.example` domain:

```sh
VITE_DEMO_DATASET=showcase pnpm dev  # explore it by hand
pnpm screenshots                     # capture every scene, light and dark
```

`pnpm screenshots` writes 2x PNGs to `artifacts/screenshots/<theme>/` with the
clock frozen to a Tuesday morning. Set `SCREENSHOT_DIR` or `SCREENSHOT_NOW` to
override either. `pnpm site:images` honors the same `SCREENSHOT_DIR`, and validates
the complete light/dark capture set before replacing assets. Scenes live in
`tests/screenshots/marketing.spec.ts`; data and deterministic AI responses live
in `src/data/showcaseDataset.ts`.
The brief, thread-chat, calendar-creation, newsletter, Trust, Inbox zero, and
signature scenes use fictional inputs. AI captures configure an in-memory
placeholder key and never call a provider. The Files capture supplies the
bundled rollout image as the native preview response because Quick Look is
unavailable in the browser; it does not change the app or demo client.
Hands-on visual review remains the developer’s responsibility. Keep the default
fixtures in `src/data/demoDataset.ts` unchanged, because the test suites depend
on them.

## Website

The marketing site in `site/` builds static pages with Vite, including the
homepage, Workflows and help guides. It self-hosts its fonts and makes no
third-party requests. The screenshot converter checks scenes referenced by
both marketing pages and the help guides.

```sh
pnpm site:dev     # local preview at http://localhost:1423
pnpm test:site    # build it, then run its Playwright checks
pnpm site:images  # after `pnpm screenshots`: refresh the committed AVIF/WebP set
pnpm site:og      # re-render the social card (site/public/og.png)
```

`.github/workflows/site.yml` deploys to GitHub Pages when `site/` changes on
`master`. The production build uses relative asset URLs so the same output
works at both the custom-domain root and `/ThreeStrands/` on GitHub Pages.
The site tests cover both hosting paths.

## Google OAuth credentials

ThreeStrands does **not** ship a bundled public Gmail OAuth client:

- **Google Workspace Gmail (and administrator-managed Calendar):** Users or IT administrators
  import their own Internal **Desktop app** OAuth JSON file in **Settings → Mail
  Accounts** (or **Settings → Google Calendar**).
- **Personal `@gmail.com` mail:** Users connect via **Gmail with an app password**
  (IMAP/SMTP).
- **Google Calendar for personal and work accounts:** Official builds may
  bundle a separate Calendar-only public **Desktop app** OAuth client via
  `THREESTRANDS_GOOGLE_CALENDAR_CLIENT_ID` and
  `THREESTRANDS_GOOGLE_CALENDAR_CLIENT_SECRET` (Sensitive Calendar scopes only,
  never Gmail scopes).

For local development or a single-client runtime pilot, you may also launch with a
runtime environment override (never baked into release binaries):

```sh
THREESTRANDS_GOOGLE_CLIENT_ID="1234.apps.googleusercontent.com" \
THREESTRANDS_GOOGLE_CLIENT_SECRET="value-from-downloaded-desktop-client-json" \
pnpm tauri dev
```

Release builds do not require `THREESTRANDS_GOOGLE_CLIENT_ID` or
`THREESTRANDS_GOOGLE_CLIENT_SECRET`, and `THREESTRANDS_GOOGLE_CALENDAR_CLIENT_ID` /
`THREESTRANDS_GOOGLE_CALENDAR_CLIENT_SECRET` are optional at build time.

For Outlook.com / Microsoft 365 IMAP/SMTP OAuth2, builds may optionally supply a
public Microsoft Entra **PKCE** client (no client secret) with
`THREESTRANDS_MICROSOFT_CLIENT_ID` and optional
`THREESTRANDS_MICROSOFT_TENANT_ID` (defaults to `common`). Organizations can
also add their own Entra client ID and tenant at runtime in **Settings → Mail
Accounts**. See [Microsoft Entra app registration setup](docs/microsoft-entra-setup.md)
for the redirect URI (`http://localhost/oauth/callback`), required Exchange
Online scopes, and publisher verification file.

Google labels Desktop `client_secret` values as secrets, though installed desktop
applications are public clients and cannot keep bundled values confidential.
Imported Desktop client secrets and user OAuth tokens are stored in the
operating-system keychain. Never commit real credential values.

Sign-in opens the system browser and listens on a random loopback port, so
both must be available. Token storage needs a logged-in desktop keychain
service.

## Live-account release checks

Automated coverage includes native SQLite restart and migration tests, provider
contract suites, fault injection, MIME round trips, controlled send clocks and
transports, and Playwright keyboard, compose, and layout workflows. Checks
against real accounts are left to the developer and remain release gates until
recorded as done:

1. Connect a Google test account and confirm OAuth, initial import, and
   incremental sync.
2. Compose and send only to a designated test recipient; inspect received
   To/Cc/Bcc behavior and message text.
3. Reply and reply-all; confirm Gmail threading, including edited subjects.
4. Forward and compare attachment bytes and Unicode filenames at receipt.
5. Save offline, quit and relaunch, reconnect, send, and undo.
6. Exercise file-picker cancel, window close and app quit, token expiry, and
   account disconnect/reconnect while mail is queued.
7. Verify a scheduled send, sleep/wake and restart recovery, and read-only
   visibility on a second enrolled computer.
8. Once a public Microsoft Entra app registration is configured, connect an
   Outlook.com or Microsoft 365 test account over IMAP/SMTP OAuth2 and confirm
   sign-in, token refresh, initial import, sending, and switching between an
   organization Entra client and the built-in default.

If a delivery outcome is unresolved, check the provider's Sent folder before
composing another message.


## Maintaining user help

User instructions live in `site/docs/`. When shipping a user-visible change, check the affected guide, set its front matter to `reviewed: next` only after reviewing the content, and run `pnpm test:site`. The page says it was reviewed for the upcoming release until the next stable release replaces `next` with its version. Preserve explicit heading IDs when renaming sections; keep old section links when moving content. The shortcut reference and transferred-settings list are generated from app catalogs. Do not recreate a second feature inventory in repository docs.
