# Agent workflow

Dispatch-specific details for delegation, review, and worker sandboxing. The
shared workflow rules are installed globally from
`tart-vm/agent-rules/AGENTS.md`; this project's parameters are in
[`agents.toml`](../agents.toml).

## Delegation and review

Use Muse for self-contained subtasks, with opencode as a fallback.

1. Create the feature worktree and branch as the shared rules describe. In the
   VM, run `git fetch origin` and branch from `origin/master`.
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
   branch from the feature's worktree, and close the bead. Subtask worktrees
   and branches are never landed: check
   `git merge-base --is-ancestor <id> <feature-branch>`, then
   `git worktree remove` the worktree and `git branch -D <id>` (`-d` refuses,
   because the merge is not in `master`). A worker must not report a subtask
   branch as waiting to land.
6. Add the feature's single changelog entry, then hand over the feature branch
   as the shared rules describe.

## Workers run sandboxed

Muse and opencode each run inside an OS sandbox that can write only its
worktree, `/tmp`, and `$TMPDIR`, and has no loopback sockets.

- A worker builds with `CARGO_TARGET_DIR=/tmp/cargo-target` (one shared
  directory, not one per worktree) and `CARGO_INCREMENTAL=0`. This replaces the
  VM's shared-target rule for workers. The VM's hourly cargo-target trim job
  clears this directory past its size limit.
- A worker can't write the Beads database, which lives in the primary
  checkout; it reports its summary in its final message instead.
- A worker's test failure that is `PermissionDenied` at a socket bind is a
  sandbox artifact, not a regression.
- Don't widen the sandbox to get around this. `--workspace` on a parent
  directory or `--disable-sandbox` would expose the primary checkout and
  `~/Source/.host` (the VM's origin). `--sandbox-network enabled` opens all
  network access, not just loopback. For opencode, also keep its permissions
  worktree-scoped, and never run it from the primary checkout.
