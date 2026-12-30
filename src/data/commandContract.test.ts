import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative, resolve, sep } from "node:path";
import { describe, expect, it } from "vitest";

/**
 * Every frontend test runs against the demo client, so a mistyped or removed
 * native command would only fail in the shipped app. This test reads the
 * frontend sources and the Rust `generate_handler!` lists and checks that each
 * command the frontend invokes by name is registered.
 *
 * How names are found: string-literal first arguments of `invoke`,
 * `invokeWithPolicy`, `invokeAi`, and `invokeAiFlat` anywhere in non-test
 * sources, and of the
 * `read`/`complete` wrappers in `src/data/client.ts`. Calls whose first
 * argument is not a literal are only allowed inside the wrapper definitions
 * (see ALLOWED_DYNAMIC); a new dynamic call site fails the test so it cannot
 * hide a command name. Every correspondence operation is its own registered
 * command invoked by literal name in `src/correspondence.ts` and checked here.
 *
 * cfg-gated registrations: an entry preceded by `#[cfg(...)]` inside the macro
 * still counts as registered. The frontend guards platform-specific commands
 * itself, so the contract is only that the name exists in some build.
 * `plugin:` names belong to Tauri plugins, not `generate_handler!`, and are
 * excluded.
 *
 * Two backends: the desktop app (`src/`) and the Android app (`apps/mobile/`)
 * register different handler lists (`lib.rs` and `mobile.rs`).
 */

const root = process.cwd();

function sourceFiles(dir: string): string[] {
  return readdirSync(dir).flatMap((entry) => {
    const path = join(dir, entry);
    if (statSync(path).isDirectory()) return entry === "node_modules" ? [] : sourceFiles(path);
    return /\.tsx?$/.test(entry) && !/\.test\.tsx?$/.test(entry) ? [path] : [];
  });
}

const stripComments = (text: string) => text.replace(/\/\*[\s\S]*?\*\//g, "").replace(/(^|[^:"'`])\/\/.*$/gm, "$1");

const GENERIC = String.raw`(?:<[^()]*?>)?`;
const invokers = (names: string) => new RegExp(String.raw`\b(?:${names})${GENERIC}\(\s*(?:"([^"]*)"|([^"\s)]))`, "g");

// Wrapper definitions and the one forwarding call inside each.
const ALLOWED_DYNAMIC = new Set([
  "src/invoke.ts",
  "src/aiRequests.ts",
  "src/data/client.ts",
]);

const CORRESPONDENCE_COMMANDS = [
  "sender_identity", "scheduling_info", "schedule_choices", "schedule_draft", "reschedule_send",
  "send_scheduled_now", "list_scheduled_summaries", "create_draft", "draft_handoff",
  "draft_handoff_status", "create_draft_from_sent", "set_draft_account", "list_identities",
  "set_draft_from", "save_draft", "list_drafts", "list_draft_summaries", "get_draft", "discard_draft",
  "restore_draft", "push_draft", "resolve_draft_conflict", "queue_draft", "list_outbox",
  "list_outbox_summaries", "get_outbox_item", "cancel_send", "recover_send", "reconcile_send",
  "attach_files", "attach_inline_image", "read_inline_image", "remove_attachment", "fetch_attachment",
];

function invokedCommands(files: string[], extra: Record<string, string> = {}) {
  const names = new Map<string, string>();
  const dynamic: string[] = [];
  for (const file of files) {
    const rel = relative(root, file).split(sep).join("/");
    const text = stripComments(readFileSync(file, "utf8"));
    const pattern = invokers(["invoke", "invokeWithPolicy", "invokeAiFlat", "invokeAi", extra[rel] ?? ""].filter(Boolean).join("|"));
    for (const match of text.matchAll(pattern)) {
      const before = text.slice(Math.max(0, match.index - 20), match.index);
      if (/(function|const)\s*$/.test(before)) continue;
      if (match[1] !== undefined) names.set(match[1], rel);
      else if (!ALLOWED_DYNAMIC.has(rel)) dynamic.push(`${rel}: ${match[0]}`);
    }
  }
  return { names, dynamic };
}

/** Names inside the `generate_handler![...]` blocks of one Rust file. */
function registeredCommands(rustFile: string): Set<string> {
  const text = readFileSync(resolve(root, rustFile), "utf8");
  const names = new Set<string>();
  for (const block of text.matchAll(/generate_handler!\s*\[([\s\S]*?)\n\s*\]/g)) {
    const body = block[1]!
      .replace(/\/\/.*$/gm, "")
      .replace(/#\[[^\]]*\]/g, "");
    for (const entry of body.split(",")) {
      const name = entry.trim().split("::").pop();
      if (name) names.add(name);
    }
  }
  return names;
}

function expectRegistered(invoked: Map<string, string>, registered: Set<string>) {
  const missing = [...invoked]
    .filter(([name]) => !name.startsWith("plugin:") && !registered.has(name))
    .map(([name, file]) => `${name} (invoked in ${file})`);
  expect(missing, `Commands invoked by the frontend but not in generate_handler!:\n${missing.join("\n")}`).toEqual([]);
}

describe("native command contract", () => {
  const desktopFiles = sourceFiles(resolve(root, "src"));
  const desktop = invokedCommands(desktopFiles, { "src/data/client.ts": "read|complete" });
  const desktopRegistered = registeredCommands("src-tauri/src/commands/desktop.rs");

  it("registers every command the desktop frontend invokes", () => {
    // Guards against the extractors silently matching nothing.
    expect(desktop.names.size).toBeGreaterThan(330);
    expect(desktopRegistered.size).toBeGreaterThan(330);
    expect(desktop.names.has("list_threads")).toBe(true);
    expect(desktop.names.has("cancel_ai_request")).toBe(true);
    expect(desktopRegistered.has("list_threads")).toBe(true);
    expect(desktopRegistered.has("synced_preferences")).toBe(true);
    expectRegistered(desktop.names, desktopRegistered);
  });

  it("registers every correspondence command by its own literal name", () => {
    expect(CORRESPONDENCE_COMMANDS).toHaveLength(34);
    for (const name of CORRESPONDENCE_COMMANDS) {
      expect(desktop.names.get(name), `invoked: ${name}`).toBe("src/correspondence.ts");
      expect(desktopRegistered.has(name), `registered: ${name}`).toBe(true);
    }
    expect(desktop.names.has("correspondence_request")).toBe(false);
    expect(desktopRegistered.has("correspondence_request")).toBe(false);
  });

  it("has no invoke call whose command name cannot be read", () => {
    expect(desktop.dynamic).toEqual([]);
  });

  it("registers every command the mobile frontend invokes", () => {
    const mobile = invokedCommands(sourceFiles(resolve(root, "apps/mobile")));
    const registered = registeredCommands("src-tauri/src/mobile.rs");
    expect(mobile.names.size).toBeGreaterThan(15);
    expect(registered.size).toBeGreaterThan(15);
    expect(mobile.names.has("mobile_notes")).toBe(true);
    expect(registered.has("mobile_notes")).toBe(true);
    expect(mobile.dynamic).toEqual([]);
    expectRegistered(mobile.names, registered);
  });

  it("fails and names a command that is not registered", () => {
    const bogus = new Map([["list_thraeds", "src/data/client.ts"]]);
    expect(() => expectRegistered(bogus, desktopRegistered)).toThrow(/list_thraeds/);
  });
});
