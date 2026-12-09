# Agent workflow

Use this runbook to plan and track work in Beads and to delegate and review
worker subtasks. Follow the [worktree rules](../AGENTS.md#working-tree) and
[Tart VM rules](../AGENTS.md#in-the-tart-vm). The worker sandbox settings below
specify the build environment for delegated work.

## Roles

- The orchestrator (`claude`, `agy`, `codex`) owns architecture, task
  decomposition, dependency setup, code review, branch integration, and the
  feature's changelog entry.
- The worker (`muse` or `opencode`) implements one bead (feature code,
  boilerplate, migrations, unit tests) in its assigned worktree. A
  worker does not create worktrees, merge branches, write changelog entries, or
  update Beads (see [Workers run sandboxed](#workers-run-sandboxed)).

## Task tracking with Beads

Avoid interactive commands such as `bd edit`.

- **Plan the work (orchestrator).**

  1. Create an epic for the feature:
     `bd create "<Feature title>" -t epic -p 1 --json`
  2. Create atomic subtasks (1–3 files each) with acceptance criteria:
     `bd create "<Subtask>" --parent <epic-id> --json`
  3. Wire dependencies so blocked tasks stay out of the queue:
     `bd dep add <blocked-id> <blocker-id>`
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
  7. If a subtask adds a crate or package, follow the
     [dependency rules](../AGENTS.md#dependencies) before dispatching it.

- **Execute the work (worker or orchestrator).** Only the orchestrator writes Beads.

  1. Check unblocked tasks: `bd ready --json`
  2. Claim a task before touching files: `bd update <id> --claim` (the
     orchestrator does this for a Muse or opencode worker).
  3. If a blocker or side-bug is discovered, log it instead of expanding scope:
     `bd create "<Issue>" -t bug --deps discovered-from:<id> --json`
  4. Commit the work on the task's branch, then record a concise summary of
     changes and test results: `bd update <id> --append-notes "<summary>"`.
     A worker leaves the bead open and puts its summary in its final message;
     the orchestrator records it and closes the bead after review with
     `bd close <id> --reason "<summary>"`.

## Delegation and review

The [root orchestration rules](../AGENTS.md#multi-agent-orchestration) determine
when to delegate. Use Muse for self-contained subtasks, with opencode as a
fallback.

1. Create the feature's worktree and branch once using the
   [worktree rules](../AGENTS.md#working-tree). In the VM, run
   `git fetch origin` and branch from `origin/master`.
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
   accept the branch. Record the worker's summary as a bead note.
5. Fix any architectural or edge-case issues, merge `<id>` into the feature
   branch from the feature's worktree, and close the bead. Subtask
   worktrees and branches are never landed: check
   `git merge-base --is-ancestor <id> <feature-branch>`, then
   `git worktree remove` the worktree and `git branch -D <id>` (`-d`
   refuses, because the merge is not in `master`). A worker must not report
   a subtask branch as waiting to land.
6. Add the feature's single changelog entry, then hand over the feature
   branch using the [worktree rules](../AGENTS.md#working-tree) and
   [Tart VM rules](../AGENTS.md#in-the-tart-vm).

## Workers run sandboxed

Muse and opencode each run inside an OS sandbox that can write only its
worktree, `/tmp`, and `$TMPDIR`, and has no loopback sockets.

- A worker builds with `CARGO_TARGET_DIR=/tmp/cargo-target` (one shared
  directory, not one per worktree) and `CARGO_INCREMENTAL=0`. This replaces the
  [Tart VM shared-target rule](../AGENTS.md#in-the-tart-vm) for workers. The
  VM's hourly cargo-target trim job clears this directory past its size limit.
- A worker can't write the Beads database, which lives in the primary
  checkout; it reports its summary in its final message instead.
- A worker's test failure that is `PermissionDenied` at a socket bind is a
  sandbox artifact, not a regression.
- Don't widen the sandbox to get around this. `--workspace` on a parent
  directory or `--disable-sandbox` would expose the primary checkout and
  `~/Source/.host` (the VM's origin). `--sandbox-network enabled` opens all
  network access, not just loopback. For opencode, also keep its permissions
  worktree-scoped, and never run it from the primary checkout.
