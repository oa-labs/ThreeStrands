# Agent workflow

## Delegation and review

Use Muse for self-contained subtasks, with opencode as a fallback.

1. Create the feature worktree and branch under `../dispatch-worktrees/` from
   `origin/master`. In the VM, run `git fetch origin` first:
   `git worktree add ../dispatch-worktrees/<feature-branch> -b <feature-branch> origin/master`.
   Branch names contain no `/`, since changelog files are named after them.
2. For each subtask, create a worktree on a branch from the feature branch:
   `git worktree add ../dispatch-worktrees/<id> -b <id> <feature-branch>`.
   Use absolute paths in later commands: `../dispatch-worktrees/...` resolves
   differently from the primary checkout and from a worktree.
3. Claim the bead for the worker (`bd update <id> --claim`), check the
   shared Dolt server is up from the primary checkout (`bd dolt status`;
   the first `bd` command starts it), then invoke the worker headless
   inside that worktree with Muse:
   `muse exec --trust-workspace --disable-approval --sandbox-network enabled "Implement bead <id> in this worktree: read the design with bd show <epic-id> and bd show <id>, run the relevant tests, commit, and put your summary in your final message and as a bead note (BEADS_ACTOR=muse bd note <id> …). Use BEADS_ACTOR=muse bd comment <id> … for blockers, questions, deviations from the design, or review risks the orchestrator or developer should know about. Do not change the bead's status."`
   or with opencode (no `--sandbox-network` flag exists or is needed):
   `opencode run --auto "Implement bead <id> in this worktree: read the design with bd show <epic-id> and bd show <id>, run the relevant tests, commit, and put your summary in your final message and as a bead note (BEADS_ACTOR=opencode bd note <id> …). Use BEADS_ACTOR=opencode bd comment <id> … for blockers, questions, deviations from the design, or review risks the orchestrator or developer should know about. Do not change the bead's status."`
4. Review `git -C ../dispatch-worktrees/<id> diff <feature-branch>`, read
   the worker's bead comments and notes (`bd comments <id>`, `bd show
   <id>`) — its questions, deviations, and review risks — and run the
   relevant tests yourself. Run the full suites in the VM before you
   accept the branch. Answer anything the worker raised with your own
   `bd comment` so the thread stays on the bead; if the worker couldn't
   post (its `bd` connection failed), transcribe its summary and
   findings from its final message onto the bead as a note or comment.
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

Muse runs its shell in an OS sandbox that can write only its worktree,
`/tmp`, and `$TMPDIR`. Its default sandbox network mode (`proxy-only`)
blocks direct network access from the shell, loopback included, so the
dispatch above passes `--sandbox-network enabled`: that opens network
access (not just loopback) but keeps the filesystem sandbox on. Inside
the VM, Softnet bounds where that network can reach — no LAN, host, or
other VM — and the VM holds no credentials and cannot push. Pre-starting
the shared Dolt server (step 3) is still required: the worker connects to
`127.0.0.1:3308` as a client, never starts a server, and never writes the
database files.

- A worker builds with `CARGO_TARGET_DIR=/tmp/cargo-target` (one shared
  directory, not one per worktree) and `CARGO_INCREMENTAL=0`. This replaces the
  VM's shared-target rule for workers. The VM's hourly cargo-target trim job
  clears this directory past its size limit.
- Beads: a worker may read (`bd show`, `bd comments`) and append
  (`bd comment` for discussion — blockers, questions, deviations, review
  risks; `bd note` for the work log and handoff summary), attributed with
  `BEADS_ACTOR=<worker-cli>`. It never claims, closes, or creates issues,
  adds dependencies, or changes status, priority, or labels — those stay
  with the orchestrator, and closing waits until the diff is reviewed and
  the suites rerun. If its `bd` connection fails, the same text goes in
  its final message and the orchestrator transcribes it onto the bead.
- A worker's test failure that is `PermissionDenied` at a socket bind is a
  sandbox artifact, not a regression.
- Don't widen Muse's sandbox beyond `--sandbox-network enabled`.
  `--workspace` on a parent directory, `--disable-sandbox`, or `--yolo`
  would expose the primary checkout, the Beads database files, and
  `~/Source/.host` (the VM's origin). For opencode there is no equivalent
  network-sandbox flag to set; its containment is the worktree-scoped run
  inside the VM, so also keep its permissions worktree-scoped, and never
  run it from the primary checkout.
