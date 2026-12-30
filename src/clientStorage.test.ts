import fs from "node:fs";
import path from "node:path";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

import { invoke } from "@tauri-apps/api/core";
import {
  __resetClientStorageForTest,
  flushClientStorage,
  getLastClientStorageError,
  getStorageItem,
  migrateLegacyLocalStorageIfNeeded,
  persistStorageItem,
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
      const firstUpdate = updates[0];
      if (!firstUpdate) throw new Error("expected update");
      order.push(`start:${firstUpdate.value}`);
      if (firstUpdate.value === "first") {
        await firstPending;
      }
      order.push(`end:${firstUpdate.value}`);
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

  it("logs failed writes, retains pending updates, surfaces the error, and retries cleanly", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    __resetClientStorageForTest({
      entries: {},
      migrated: true,
      allowLegacyMigration: true,
    });

    vi.mocked(invoke)
      .mockRejectedValueOnce("database busy")
      .mockResolvedValueOnce(undefined);

    setStorageItem("threestrands.theme", "dark");
    await expect(flushClientStorage()).rejects.toBe("database busy");

    expect(warn).toHaveBeenCalledWith("Client storage write failed:", "database busy");
    expect(getLastClientStorageError()).toBe("database busy");

    await expect(flushClientStorage()).resolves.toBeUndefined();
    expect(getLastClientStorageError()).toBeNull();
    expect(invoke).toHaveBeenCalledTimes(2);
    expect(invoke).toHaveBeenNthCalledWith(2, "client_storage_update", {
      updates: [{ key: "threestrands.theme", value: "dark" }],
    });
    warn.mockRestore();
  });

  it("continues later batches when an earlier batch fails and retries only the failed batch", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    __resetClientStorageForTest({
      entries: {},
      migrated: true,
      allowLegacyMigration: true,
    });

    vi.mocked(invoke)
      .mockRejectedValueOnce("batch 1 failed")
      .mockResolvedValueOnce(undefined)
      .mockResolvedValueOnce(undefined);

    for (let index = 0; index < 257; index++) {
      setStorageItem(`threestrands.test.${index}`, "enabled");
    }

    await expect(flushClientStorage()).rejects.toBe("batch 1 failed");
    expect(invoke).toHaveBeenCalledTimes(2);
    expect(invoke).toHaveBeenNthCalledWith(2, "client_storage_update", {
      updates: [{ key: "threestrands.test.256", value: "enabled" }],
    });
    expect(getLastClientStorageError()).toBe("batch 1 failed");

    await expect(flushClientStorage()).resolves.toBeUndefined();
    expect(invoke).toHaveBeenCalledTimes(3);
    const retryCall = vi.mocked(invoke).mock.calls[2];
    if (!retryCall) throw new Error("expected retry call");
    const retryUpdates = (retryCall[1] as { updates: { key: string }[] }).updates;
    expect(retryUpdates).toHaveLength(256);
    expect(retryUpdates[0]?.key).toBe("threestrands.test.0");
    expect(retryUpdates[255]?.key).toBe("threestrands.test.255");
    expect(getLastClientStorageError()).toBeNull();
    warn.mockRestore();
  });

  it("uses a newer write or deletion when retrying a background batch that failed in flight", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    __resetClientStorageForTest({
      entries: {},
      migrated: true,
      allowLegacyMigration: true,
    });

    const deletedKey = "threestrands.test.deleted";
    const updatedKey = "threestrands.test.updated";
    let rejectWrite!: (reason: string) => void;
    vi.mocked(invoke).mockReturnValueOnce(new Promise((_resolve, reject) => {
      rejectWrite = reject;
    }));

    setStorageItem(deletedKey, "wide");
    setStorageItem(updatedKey, "first");
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledTimes(1));

    removeStorageItem(deletedKey);
    setStorageItem(updatedKey, "second");
    rejectWrite("database unavailable");

    await expect(flushClientStorage()).resolves.toBeUndefined();
    expect(invoke).toHaveBeenCalledTimes(2);
    expect(invoke).toHaveBeenLastCalledWith("client_storage_update", {
      updates: [
        { key: deletedKey, value: null },
        { key: updatedKey, value: "second" },
      ],
    });
    expect(getLastClientStorageError()).toBeNull();
    warn.mockRestore();
  });

  it("logs, retains, and retries a failed legacy migration on flush", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    localStorage.setItem("threestrands.theme", "dark");
    __resetClientStorageForTest({
      entries: {},
      migrated: false,
      allowLegacyMigration: true,
    });

    vi.mocked(invoke)
      .mockRejectedValueOnce("migration failed")
      .mockRejectedValueOnce("migration still failed")
      .mockResolvedValueOnce(true);

    migrateLegacyLocalStorageIfNeeded();
    await expect(flushClientStorage()).rejects.toBe("migration still failed");
    expect(warn).toHaveBeenCalledWith("Client storage legacy migration failed:", "migration failed");
    expect(warn).toHaveBeenCalledWith("Client storage legacy migration failed:", "migration still failed");
    expect(getLastClientStorageError()).toBe("migration still failed");

    await expect(flushClientStorage()).resolves.toBeUndefined();
    expect(getLastClientStorageError()).toBeNull();
    expect(invoke).toHaveBeenCalledTimes(3);
    expect(invoke).toHaveBeenLastCalledWith("client_storage_migrate_legacy", {
      entries: { "threestrands.theme": "dark" },
    });
    warn.mockRestore();
  });

  it("acknowledges persistStorageItem only after the native write settles and coalesces waiters", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    __resetClientStorageForTest({
      entries: {},
      migrated: true,
      allowLegacyMigration: true,
    });

    let resolveFirst!: () => void;
    vi.mocked(invoke).mockReturnValueOnce(new Promise<void>((resolve) => {
      resolveFirst = resolve;
    }));

    let firstSettled = false;
    let secondSettled = false;
    const first = persistStorageItem("threestrands.draft.1", "v1").then(() => { firstSettled = true; });
    const second = persistStorageItem("threestrands.draft.1", "v2").then(() => { secondSettled = true; });

    expect(getStorageItem("threestrands.draft.1")).toBe("v2");
    await Promise.resolve();
    expect(firstSettled).toBe(false);
    expect(secondSettled).toBe(false);

    const flush = flushClientStorage();
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledTimes(1));
    expect(firstSettled).toBe(false);
    expect(secondSettled).toBe(false);

    resolveFirst();
    await Promise.all([first, second, flush]);
    expect(firstSettled).toBe(true);
    expect(secondSettled).toBe(true);
    expect(invoke).toHaveBeenCalledWith("client_storage_update", {
      updates: [{ key: "threestrands.draft.1", value: "v2" }],
    });

    vi.mocked(invoke).mockRejectedValueOnce("disk full");
    const failing = persistStorageItem("threestrands.draft.2", "x");
    await expect(Promise.allSettled([failing, flushClientStorage()])).resolves.toEqual([
      { status: "rejected", reason: "disk full" },
      { status: "rejected", reason: "disk full" },
    ]);

    const removed = persistStorageItem("threestrands.draft.3", "temp");
    removeStorageItem("threestrands.draft.3");
    await expect(removed).rejects.toThrow("removed before persisting");
    warn.mockRestore();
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
