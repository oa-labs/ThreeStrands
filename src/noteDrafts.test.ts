import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

import { invoke } from "@tauri-apps/api/core";
import { __resetClientStorageForTest, flushClientStorage } from "./clientStorage";
import { clearNoteDraft, noteTargetKey, parseNoteTargetKey, readLastNoteTarget, readNoteDraft, todayTarget, writeLastNoteTarget, writeNoteDraft } from "./noteDrafts";

describe("note targets and drafts", () => {
  beforeEach(() => {
    localStorage.clear();
    __resetClientStorageForTest();
    vi.clearAllMocks();
    vi.mocked(invoke).mockResolvedValue(undefined);
  });

  afterEach(() => {
    localStorage.clear();
    __resetClientStorageForTest();
    vi.restoreAllMocks();
  });

  it("keys a day by its daily note id and reads keys back", () => {
    const today = todayTarget(new Date(2026, 10, 9, 23, 30));
    expect(today).toEqual({ kind: "daily", date: "2026-11-09" });
    expect(noteTargetKey(today)).toBe("daily:2026-11-09");
    expect(parseNoteTargetKey("daily:2026-11-09")).toEqual(today);
    expect(parseNoteTargetKey("note-1")).toEqual({ kind: "note", id: "note-1" });
    expect(parseNoteTargetKey("daily:soon")).toEqual({ kind: "note", id: "daily:soon" });
  });

  it("keeps an unsaved draft with the version it started from, and ignores a malformed one", async () => {
    expect(await writeNoteDraft("n1", { title: "Plan", body: "typed", base: "v1" })).toBe(true);
    expect(readNoteDraft("n1")).toEqual({ title: "Plan", body: "typed", base: "v1" });
    clearNoteDraft("n1");
    expect(readNoteDraft("n1")).toBeNull();
    localStorage.setItem("threestrands.notes.draft.n2", "{\"title\":1}");
    expect(readNoteDraft("n2")).toBeNull();
    localStorage.setItem("threestrands.notes.draft.n3", "not json");
    expect(readNoteDraft("n3")).toBeNull();
  });

  it("reports when storage refuses a draft", async () => {
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => { throw new Error("full"); });
    expect(await writeNoteDraft("n1", { title: "", body: "x", base: null })).toBe(false);
  });

  it("waits for native storage acknowledgment before resolving true, and reports failures or cancellation", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    __resetClientStorageForTest({ entries: {}, migrated: true, allowLegacyMigration: true });

    let resolveWrite!: () => void;
    vi.mocked(invoke).mockReturnValueOnce(new Promise<void>((resolve) => {
      resolveWrite = resolve;
    }));

    let settled = false;
    const saved = writeNoteDraft("n1", { title: "Plan", body: "typed", base: "v1" }).then((ok) => {
      settled = true;
      return ok;
    });
    expect(readNoteDraft("n1")).toEqual({ title: "Plan", body: "typed", base: "v1" });
    await Promise.resolve();
    expect(settled).toBe(false);

    const flush = flushClientStorage();
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledTimes(1));
    expect(settled).toBe(false);

    resolveWrite();
    expect(await saved).toBe(true);
    await flush;

    vi.mocked(invoke).mockRejectedValueOnce("sqlite locked");
    const failed = writeNoteDraft("n2", { title: "Fail", body: "body", base: null });
    await expect(flushClientStorage()).rejects.toBe("sqlite locked");
    expect(await failed).toBe(false);

    const cleared = writeNoteDraft("n3", { title: "Temp", body: "body", base: null });
    clearNoteDraft("n3");
    expect(await cleared).toBe(false);
    warn.mockRestore();
  });

  it("remembers the last open note on this device", () => {
    expect(readLastNoteTarget()).toBeNull();
    writeLastNoteTarget({ kind: "note", id: "n1" });
    expect(readLastNoteTarget()).toEqual({ kind: "note", id: "n1" });
  });
});
