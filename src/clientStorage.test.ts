import fs from "node:fs";
import path from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

import { invoke } from "@tauri-apps/api/core";
import {
  __resetClientStorageForTest,
  flushClientStorage,
  getStorageItem,
  migrateLegacyLocalStorageIfNeeded,
  removeStorageItem,
  setStorageItem,
  subscribeStorageKey,
} from "./clientStorage";

function stripComments(source: string): string {
  return source
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .replace(/(^|[^:])\/\/.*$/gm, "$1");
}

function collectSourceFiles(dir: string, out: string[] = []): string[] {
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      collectSourceFiles(full, out);
    } else if (/\.(ts|tsx)$/.test(entry.name)) {
      out.push(full);
    }
  }
  return out;
}

describe("clientStorage", () => {
  beforeEach(() => {
    localStorage.clear();
    __resetClientStorageForTest();
    vi.clearAllMocks();
    vi.mocked(invoke).mockResolvedValue(undefined);
  });

  afterEach(() => {
    vi.useRealTimers();
    __resetClientStorageForTest();
  });

  it("falls back to localStorage in browser mode and honors storage events", () => {
    const listener = vi.fn();
    const unsubscribe = subscribeStorageKey("threestrands.theme", listener);

    expect(getStorageItem("threestrands.theme")).toBeNull();
    setStorageItem("threestrands.theme", "dark");
    expect(localStorage.getItem("threestrands.theme")).toBe("dark");
    expect(getStorageItem("threestrands.theme")).toBe("dark");
    expect(listener).toHaveBeenCalledTimes(1);

    window.dispatchEvent(new StorageEvent("storage", { key: "threestrands.accent" }));
    expect(listener).toHaveBeenCalledTimes(1);
    window.dispatchEvent(new StorageEvent("storage", { key: "threestrands.theme" }));
    expect(listener).toHaveBeenCalledTimes(2);

    removeStorageItem("threestrands.theme");
    expect(localStorage.getItem("threestrands.theme")).toBeNull();
    expect(listener).toHaveBeenCalledTimes(3);
    expect(invoke).not.toHaveBeenCalled();

    unsubscribe();
  });

  it("reads hydrated desktop entries synchronously without touching localStorage", () => {
    localStorage.setItem("threestrands.theme", "light");
    __resetClientStorageForTest({
      entries: { "threestrands.theme": "dark" },
      migrated: true,
      allowLegacyMigration: true,
    });

    expect(getStorageItem("threestrands.theme")).toBe("dark");
    setStorageItem("threestrands.accent", "teal");
    expect(localStorage.getItem("threestrands.accent")).toBeNull();
    expect(getStorageItem("threestrands.accent")).toBe("teal");
  });

  it("coalesces rapid updates into one ordered batch and flushes cleanly", async () => {
    __resetClientStorageForTest({
      entries: {},
      migrated: true,
      allowLegacyMigration: true,
    });

    const listener = vi.fn();
    const unsubscribe = subscribeStorageKey("threestrands.theme", listener);

    setStorageItem("threestrands.theme", "light");
    setStorageItem("threestrands.theme", "dark");
    setStorageItem("threestrands.accent", "amber");
    removeStorageItem("threestrands.accent");

    expect(listener).toHaveBeenCalledTimes(2);
    expect(invoke).not.toHaveBeenCalled();

    await flushClientStorage();

    expect(invoke).toHaveBeenCalledTimes(1);
    expect(invoke).toHaveBeenCalledWith("client_storage_update", {
      updates: [
        { key: "threestrands.theme", value: "dark" },
        { key: "threestrands.accent", value: null },
      ],
    });
    unsubscribe();
  });

  it("serializes IPC writes in order across consecutive flushes", async () => {
    __resetClientStorageForTest({
      entries: {},
      migrated: true,
      allowLegacyMigration: true,
    });

    const order: string[] = [];
    let resolveFirst!: () => void;
    const firstPending = new Promise<void>((resolve) => {
      resolveFirst = resolve;
    });

    vi.mocked(invoke).mockImplementation(async (_command, args) => {
      const updates = (args as { updates: { key: string; value: string | null }[] }).updates;
      order.push(`start:${updates[0].value}`);
      if (updates[0].value === "first") {
        await firstPending;
      }
      order.push(`end:${updates[0].value}`);
    });

    setStorageItem("threestrands.theme", "first");
    const firstFlush = flushClientStorage();

    setStorageItem("threestrands.theme", "second");
    const secondFlush = flushClientStorage();

    await vi.waitFor(() => expect(order).toEqual(["start:first"]));

    resolveFirst();
    await Promise.all([firstFlush, secondFlush]);
    expect(order).toEqual(["start:first", "end:first", "start:second", "end:second"]);
  });

  it("migrates legacy localStorage once for default profile, excludes demo keys, and preserves SQLite values", async () => {
    localStorage.setItem("threestrands.theme", "light");
    localStorage.setItem("threestrands.accent", "green");
    localStorage.setItem("threestrands.demo.fileStars", "[\"f1\"]");
    localStorage.setItem("threestrands.demoCorrespondence", "{}");
    localStorage.setItem("threestrands.demoSignatures", "{}");
    localStorage.setItem("unrelated.key", "ignore");

    __resetClientStorageForTest({
      entries: { "threestrands.theme": "dark" },
      migrated: false,
      allowLegacyMigration: true,
    });

    migrateLegacyLocalStorageIfNeeded();

    // Existing SQLite value wins synchronously; migrated key appears synchronously.
    expect(getStorageItem("threestrands.theme")).toBe("dark");
    expect(getStorageItem("threestrands.accent")).toBe("green");
    expect(getStorageItem("threestrands.demo.fileStars")).toBeNull();
    // Legacy localStorage remains untouched for safe downgrade.
    expect(localStorage.getItem("threestrands.accent")).toBe("green");

    // Subsequent edits are chained after the migration call.
    setStorageItem("threestrands.fontScale", "110");
    await flushClientStorage();

    expect(vi.mocked(invoke).mock.calls).toEqual([
      [
        "client_storage_migrate_legacy",
        {
          entries: {
            "threestrands.theme": "light",
            "threestrands.accent": "green",
          },
        },
      ],
      [
        "client_storage_update",
        {
          updates: [{ key: "threestrands.fontScale", value: "110" }],
        },
      ],
    ]);

    // A repeated migration call in the same session is a no-op.
    vi.clearAllMocks();
    migrateLegacyLocalStorageIfNeeded();
    expect(invoke).not.toHaveBeenCalled();
  });

  it("skips legacy migration when allowLegacyMigration is false or migrated is already true", async () => {
    localStorage.setItem("threestrands.theme", "dark");

    __resetClientStorageForTest({
      entries: {},
      migrated: false,
      allowLegacyMigration: false,
    });
    migrateLegacyLocalStorageIfNeeded();
    await flushClientStorage();
    expect(getStorageItem("threestrands.theme")).toBeNull();
    expect(invoke).not.toHaveBeenCalled();

    __resetClientStorageForTest({
      entries: {},
      migrated: true,
      allowLegacyMigration: true,
    });
    migrateLegacyLocalStorageIfNeeded();
    await flushClientStorage();
    expect(getStorageItem("threestrands.theme")).toBeNull();
    expect(invoke).not.toHaveBeenCalled();
  });

  it("keeps direct localStorage access confined to clientStorage, tests, and browser demos", () => {
    const srcRoot = path.resolve(import.meta.dirname);
    const files = collectSourceFiles(srcRoot);
    const offenders: string[] = [];

    for (const file of files) {
      const rel = path.relative(srcRoot, file).replaceAll(path.sep, "/");
      if (
        rel === "clientStorage.ts"
        || rel.endsWith(".test.ts")
        || rel.endsWith(".test.tsx")
        || rel.startsWith("test/")
        || rel.startsWith("data/demo")
      ) {
        continue;
      }
      const code = stripComments(fs.readFileSync(file, "utf8"));
      if (/\blocalStorage\b/.test(code)) {
        offenders.push(rel);
      }
    }

    expect(offenders).toEqual([]);
  });
});
