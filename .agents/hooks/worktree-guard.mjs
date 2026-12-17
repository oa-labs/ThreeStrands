#!/usr/bin/env node
// Antigravity PreToolUse guard: refuse file edits in the primary checkout.
// Project work happens in a worktree under ../dispatch-worktrees (see AGENTS.md).
import { execFileSync } from "node:child_process";
import { realpathSync, readFileSync } from "node:fs";
import path from "node:path";

function finish(payload) {
  process.stdout.write(JSON.stringify(payload));
  process.exit(0);
}

function allow() {
  finish({});
}

function deny(reason) {
  finish({ decision: "deny", reason });
}

let input;
try {
  input = JSON.parse(readFileSync(0, "utf8"));
} catch {
  allow();
}

const tool = input?.toolCall?.name;
if (tool !== "write_file" && tool !== "edit_file") allow();

const args = input?.toolCall?.args ?? {};
const rawPath = args.Path ?? args.path;
if (typeof rawPath !== "string" || rawPath.trim() === "") allow();

const cwd =
  typeof input.cwd === "string" && input.cwd !== ""
    ? input.cwd
    : Array.isArray(input.workspacePaths) && typeof input.workspacePaths[0] === "string"
      ? input.workspacePaths[0]
      : "";
if (cwd === "") allow();

const trimmedPath = rawPath.trim().replace(/^["']|["']$/g, "");
const target = path.isAbsolute(trimmedPath) ? trimmedPath : path.resolve(cwd, trimmedPath);

function realPath(p) {
  try {
    return realpathSync(p);
  } catch {
    // New file: resolve its directory instead when possible.
  }
  try {
    return path.join(realpathSync(path.dirname(p)), path.basename(p));
  } catch {
    return p;
  }
}

function primaryRootFor(dir) {
  try {
    const commonDir = execFileSync(
      "git",
      ["-C", dir, "rev-parse", "--path-format=absolute", "--git-common-dir"],
      { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] },
    ).trim();
    if (!commonDir) return null;
    const absoluteCommonDir = path.isAbsolute(commonDir) ? commonDir : path.resolve(dir, commonDir);
    return path.dirname(realPath(absoluteCommonDir));
  } catch {
    return null;
  }
}

function isInside(parent, child) {
  const relative = path.relative(parent, child);
  return (
    relative === "" ||
    (!path.isAbsolute(relative) && relative !== ".." && !relative.startsWith(`..${path.sep}`))
  );
}

const primaryRoot = primaryRootFor(cwd) ?? primaryRootFor(path.dirname(target));
if (!primaryRoot) allow();
if (!isInside(primaryRoot, realPath(target))) allow();

deny(
  "File edits in the primary checkout are blocked. Work in a task worktree on a new branch from master instead: " +
    "run `git fetch origin` and `git worktree add ../dispatch-worktrees/<branch> -b <branch> origin/master`, " +
    "then make the edit in that worktree. Commit on the branch and leave the worktree for land/prune.",
);
