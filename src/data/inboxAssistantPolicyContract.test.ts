import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import { INBOX_ASSISTANT_LIMITS } from "../inboxAssistantPolicy";

/**
 * The Inbox Assistant bounds are defined twice: in Rust (the authority that
 * rejects out-of-range saves) and in `src/inboxAssistantPolicy.ts` (the form
 * and demo client). This reads the Rust constants so a change on one side
 * fails CI until the other matches.
 */
const rust = readFileSync(join(process.cwd(), "src-tauri/crates/core/src/agents/policy.rs"), "utf8");

function rustConst(name: string): number {
  const match = rust.match(new RegExp(`const ${name}: i64 = (\\d[\\d_]*);`));
  if (!match) throw new Error(`${name} not found in src-tauri/crates/core/src/agents/policy.rs`);
  const value = match[1];
  if (value === undefined) throw new Error(`${name} not found in src-tauri/crates/core/src/agents/policy.rs`);
  return Number(value.replace(/_/g, ""));
}

describe("Inbox Assistant limits contract", () => {
  it.each([
    ["MIN_AGE_DAYS", "minAgeDays"],
    ["MAX_AGE_DAYS", "maxAgeDays"],
    ["MIN_THREADS_PER_RUN", "minThreadsPerRun"],
    ["MAX_THREADS_PER_RUN", "maxThreadsPerRun"],
  ] as const)("%s matches the frontend %s", (rustName, key) => {
    expect(INBOX_ASSISTANT_LIMITS[key]).toBe(rustConst(rustName));
  });
});
