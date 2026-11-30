import { act, cleanup, renderHook } from "@testing-library/react";
import { useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { mailClient } from "./data/client";
import type { Thread, ThreadDetail } from "./domain";
import type { CommandResult } from "./commands";
import { useThreadMutations } from "./useThreadMutations";

function conversation(id: string, unread: boolean): Thread {
  return {
    id, providerThreadId: id, accountId: "person@example.com", subject: id, snippet: "",
    participants: [], lastMessageAt: "2026-11-01T12:00:00Z", lastReceivedAt: "2026-11-01T12:00:00Z",
    unread, archived: false, trashed: false, starred: false, labels: ["INBOX"],
    summary: null, summaryGeneratedAt: null, summaryRevision: null, hasAttachments: false,
  };
}

type ExtraOptions = Partial<Pick<Parameters<typeof useThreadMutations>[0], "markReadOnTrash" | "autoReadDelaySeconds" | "afterTriage" | "mailbox" | "includeArchived" | "setSelectedId" | "recordTriageEvent" | "loadThreadsRef">>;

function setup(markReadOnArchive: boolean, selectedId: string | null = null, markReadOnOpen?: boolean, extra: ExtraOptions = {}, initialThreads?: Thread[]) {
  const initial = initialThreads ?? [conversation("unread", true), conversation("read", false)];
  const initialDetail = {
    thread: initial[0], messages: [{ id: "m1", unread: true }, { id: "m2", unread: true }],
  } as ThreadDetail;
  const reload = vi.fn().mockResolvedValue(undefined);
  const hook = renderHook(() => {
    const [threads, setThreads] = useState(initial);
    const [detail, setDetail] = useState<ThreadDetail | null>(initialDetail);
    const mutate = useThreadMutations({
      threads, detail, visibleDetail: detail, selectedId,
      setThreads, setDetail, setSelectedId: vi.fn(), setCheckedIds: vi.fn(),
      setSyncStatus: vi.fn(), setNotice: vi.fn(), refreshMailboxUnreadCounts: vi.fn(),
      mailbox: "allMail", activeAccountId: null, activeSplitInboxId: null,
      includeArchived: true, isThreadMailbox: true, autoReadDelaySeconds: 60, markReadOnArchive, markReadOnOpen,
      triageSessionRef: { current: null }, recordTriageEvent: vi.fn(),
      loadThreadsRef: { current: reload }, queryRef: { current: "" },
      ...extra,
    });
    return { mutate, threads, detail };
  });
  return hook;
}

describe("mark read after opening", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.spyOn(mailClient, "mutateThreads").mockResolvedValue(undefined);
    vi.spyOn(mailClient, "flushPending").mockResolvedValue({} as never);
  });
  afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.useRealTimers(); });

  it("marks the open conversation read once the delay passes", async () => {
    const { result } = setup(false, "unread");
    await act(async () => { await vi.advanceTimersByTimeAsync(60_000); });
    expect(result.current.threads[0].unread).toBe(false);
  });

  it("keeps the conversation unread after an explicit unread action, instead of the timer reverting it", async () => {
    const { result } = setup(false, "unread");
    await act(async () => { await vi.advanceTimersByTimeAsync(60_000); });
    expect(result.current.threads[0].unread).toBe(false);

    await act(async () => { await result.current.mutate(["unread"], { kind: "read", value: false }); });
    expect(result.current.threads[0].unread).toBe(true);
    await act(async () => { await vi.advanceTimersByTimeAsync(120_000); });

    expect(result.current.threads[0].unread).toBe(true);
  });

  it("reschedules when the delay changes, without reverting an explicit unread action", async () => {
    const options: ExtraOptions = { autoReadDelaySeconds: 60 };
    const { result, rerender } = setup(false, "unread", undefined, options);
    await act(async () => { await vi.advanceTimersByTimeAsync(30_000); });
    expect(result.current.threads[0].unread).toBe(true);

    options.autoReadDelaySeconds = 1;
    rerender();
    await act(async () => { await vi.advanceTimersByTimeAsync(1000); });
    expect(result.current.threads[0].unread).toBe(false);

    await act(async () => { await result.current.mutate(["unread"], { kind: "read", value: false }); });
    await act(async () => { await vi.advanceTimersByTimeAsync(2000); });
    expect(result.current.threads[0].unread).toBe(true);
  });

  it("leaves the open conversation unread when set to Never", async () => {
    const { result } = setup(false, "unread", false);
    await act(async () => { await vi.advanceTimersByTimeAsync(120_000); });
    expect(result.current.threads[0].unread).toBe(true);
    expect(mailClient.mutateThreads).not.toHaveBeenCalled();
  });
});

describe("what opens after triage", () => {
  beforeEach(() => {
    vi.spyOn(mailClient, "mutateThreads").mockResolvedValue(undefined);
    vi.spyOn(mailClient, "flushPending").mockResolvedValue({} as never);
  });
  afterEach(() => { cleanup(); vi.restoreAllMocks(); });

  // Newest first, as the list shows them.
  const list = () => [conversation("newest", false), conversation("middle", false), conversation("oldest", false)];

  it.each([
    ["older", "middle", "oldest"],
    ["newer", "middle", "newest"],
    ["list", "middle", null],
    // At either end of the list, the neighbor that exists opens instead.
    ["newer", "newest", "middle"],
    ["older", "oldest", "middle"],
  ] as const)("with %s, archiving %s opens %s", async (afterTriage, selected, expected) => {
    const setSelectedId = vi.fn();
    const { result } = setup(false, selected, undefined, { afterTriage, setSelectedId, mailbox: "inbox", includeArchived: false }, list());
    await act(async () => { await result.current.mutate([selected], { kind: "archive", value: true }); });
    expect(setSelectedId).toHaveBeenCalledWith(expected);
  });

  it("opens the next older conversation by default", async () => {
    const setSelectedId = vi.fn();
    const { result } = setup(false, "middle", undefined, { setSelectedId, mailbox: "inbox", includeArchived: false }, list());
    await act(async () => { await result.current.mutate(["middle"], { kind: "trash", value: true }); });
    expect(setSelectedId).toHaveBeenCalledWith("oldest");
  });
});

describe("trash read status", () => {
  beforeEach(() => {
    vi.spyOn(mailClient, "mutateThreads").mockResolvedValue(undefined);
    vi.spyOn(mailClient, "flushPending").mockResolvedValue({} as never);
  });
  afterEach(() => { cleanup(); vi.restoreAllMocks(); });

  it("preserves unread status with the preference off", async () => {
    const { result } = setup(false);
    await act(async () => { await result.current.mutate(["unread"], { kind: "trash", value: true }); });
    expect(mailClient.mutateThreads).toHaveBeenCalledWith([{ kind: "trash", threadId: "unread", value: true }]);
  });

  it("marks conversations read when moving them to Trash, and Undo restores only the unread ones", async () => {
    const { result } = setup(false, null, undefined, { markReadOnTrash: true });
    let command!: CommandResult;
    await act(async () => { command = await result.current.mutate(["unread", "read"], { kind: "trash", value: true }); });
    expect(mailClient.mutateThreads).toHaveBeenCalledWith([
      { kind: "read", threadId: "unread", value: true }, { kind: "trash", threadId: "unread", value: true },
      { kind: "read", threadId: "read", value: true }, { kind: "trash", threadId: "read", value: true },
    ]);
    await act(async () => { await command.undoAction?.(); });
    expect(mailClient.mutateThreads).toHaveBeenLastCalledWith([
      { kind: "trash", threadId: "unread", value: false }, { kind: "read", threadId: "unread", value: false },
      { kind: "trash", threadId: "read", value: false },
    ]);
  });

  it("does not mark archives read through the Trash preference", async () => {
    const { result } = setup(false, null, undefined, { markReadOnTrash: true });
    await act(async () => { await result.current.mutate(["unread"], { kind: "archive", value: true }); });
    expect(mailClient.mutateThreads).toHaveBeenCalledWith([{ kind: "archive", threadId: "unread", value: true }]);
  });
});

describe("retrying a failed Undo", () => {
  beforeEach(() => {
    vi.spyOn(mailClient, "mutateThreads").mockResolvedValue(undefined);
    vi.spyOn(mailClient, "flushPending").mockResolvedValue({} as never);
  });
  afterEach(() => { cleanup(); vi.restoreAllMocks(); });

  it("repeats the same inverse mutations and records restore events only once", async () => {
    const recordTriageEvent = vi.fn();
    const reload = vi.fn().mockRejectedValueOnce(new Error("offline")).mockResolvedValue(undefined);
    const { result } = setup(false, null, undefined, { recordTriageEvent, loadThreadsRef: { current: reload } });
    let command!: CommandResult;
    await act(async () => { command = await result.current.mutate(["read"], { kind: "archive", value: true }); });
    recordTriageEvent.mockClear();
    await act(async () => { await expect(command.undoAction?.()).rejects.toThrow("offline"); });
    await act(async () => { await command.undoAction?.(); });
    const inverse = [{ kind: "archive", threadId: "read", value: false }];
    expect(mailClient.mutateThreads).toHaveBeenNthCalledWith(2, inverse);
    expect(mailClient.mutateThreads).toHaveBeenNthCalledWith(3, inverse);
    expect(recordTriageEvent.mock.calls.filter(([event]) => event.kind === "restore")).toHaveLength(1);
  });
});

describe("undoing from another view", () => {
  beforeEach(() => {
    vi.spyOn(mailClient, "mutateThreads").mockResolvedValue(undefined);
    vi.spyOn(mailClient, "flushPending").mockResolvedValue({} as never);
  });
  afterEach(() => { cleanup(); vi.restoreAllMocks(); });

  it("still undoes the change but does not repaint the list now on screen", async () => {
    const options: ExtraOptions = { mailbox: "inbox", includeArchived: false };
    const { result, rerender } = setup(false, null, undefined, options);
    let command!: CommandResult;
    await act(async () => { command = await result.current.mutate(["unread"], { kind: "archive", value: true }); });
    expect(result.current.threads.map((thread) => thread.id)).toEqual(["read"]);

    // The user opens Trash, whose list is empty of the rows the archive captured.
    options.mailbox = "trash";
    rerender();
    await act(async () => { await command.undoAction?.(); });

    expect(mailClient.mutateThreads).toHaveBeenLastCalledWith([{ kind: "archive", threadId: "unread", value: false }]);
    expect(result.current.threads.map((thread) => thread.id)).toEqual(["read"]);
  });

  it("repaints the list when Undo runs in the view the change was made in", async () => {
    const { result } = setup(false, null, undefined, { mailbox: "inbox", includeArchived: false });
    let command!: CommandResult;
    await act(async () => { command = await result.current.mutate(["unread"], { kind: "archive", value: true }); });
    await act(async () => { await command.undoAction?.(); });
    expect(result.current.threads.map((thread) => thread.id)).toContain("unread");
  });
});

describe("archive read status", () => {
  beforeEach(() => {
    vi.spyOn(mailClient, "mutateThreads").mockResolvedValue(undefined);
    vi.spyOn(mailClient, "flushPending").mockResolvedValue({} as never);
  });
  afterEach(() => { cleanup(); vi.restoreAllMocks(); });

  it("preserves unread status with the preference off", async () => {
    const { result } = setup(false);
    await act(async () => { await result.current.mutate(["unread"], { kind: "archive", value: true }); });
    expect(result.current.threads[0]).toMatchObject({ archived: true, unread: true });
    expect(mailClient.mutateThreads).toHaveBeenCalledWith([{ kind: "archive", threadId: "unread", value: true }]);
  });

  it.each([null, "unread"])("marks bulk archives read before the timer, with selection %s, and Undo restores mixed read states", async (selection) => {
    const { result } = setup(true, selection);
    let command!: CommandResult;
    await act(async () => { command = await result.current.mutate(["unread", "read"], { kind: "archive", value: true }); });
    expect(result.current.threads.every((thread) => thread.archived && !thread.unread)).toBe(true);
    expect(result.current.detail?.messages.every((message) => !message.unread)).toBe(true);
    expect(mailClient.mutateThreads).toHaveBeenCalledWith([
      { kind: "read", threadId: "unread", value: true }, { kind: "archive", threadId: "unread", value: true },
      { kind: "read", threadId: "read", value: true }, { kind: "archive", threadId: "read", value: true },
    ]);
    await act(async () => { await command.undoAction?.(); });
    expect(mailClient.mutateThreads).toHaveBeenLastCalledWith([
      { kind: "archive", threadId: "unread", value: false }, { kind: "read", threadId: "unread", value: false },
      { kind: "archive", threadId: "read", value: false },
    ]);
    expect(result.current.threads.find((thread) => thread.id === "unread")).toMatchObject({ archived: false, unread: true });
    expect(result.current.threads.find((thread) => thread.id === "read")).toMatchObject({ archived: false, unread: false });
  });

  it("restores unloaded conversations' unread status on Undo too", async () => {
    vi.spyOn(mailClient, "getThread").mockResolvedValue({ thread: conversation("unloaded", true), messages: [] } as unknown as ThreadDetail);
    const { result } = setup(true);
    let command!: CommandResult;
    await act(async () => { command = await result.current.mutate(["unloaded"], { kind: "archive", value: true }, { includeUnloaded: true }); });
    await act(async () => { await command.undoAction?.(); });
    expect(mailClient.mutateThreads).toHaveBeenLastCalledWith([
      { kind: "archive", threadId: "unloaded", value: false }, { kind: "read", threadId: "unloaded", value: false },
    ]);
  });

  it("rolls back both read status and location when saving fails", async () => {
    vi.mocked(mailClient.mutateThreads).mockRejectedValueOnce(new Error("failed"));
    const { result } = setup(true);
    await act(async () => { await result.current.mutate(["unread"], { kind: "archive", value: true }); });
    expect(result.current.threads.find((thread) => thread.id === "unread")).toMatchObject({ archived: false, unread: true });
    expect(result.current.detail?.messages.every((message) => message.unread)).toBe(true);
  });

  it.each(["archive", "trash", "spam"] as const)("does not mark read for %s with value false", async (kind) => {
    const { result } = setup(true);
    await act(async () => { await result.current.mutate(["unread"], { kind, value: false }); });
    expect(mailClient.mutateThreads).toHaveBeenCalledWith([{ kind, threadId: "unread", value: false }]);
  });

  it.each(["trash", "spam"] as const)("does not extend the archive preference to %s", async (kind) => {
    const { result } = setup(true);
    await act(async () => { await result.current.mutate(["unread"], { kind, value: true }); });
    expect(mailClient.mutateThreads).toHaveBeenCalledWith([{ kind, threadId: "unread", value: true }]);
  });
});

describe("blocked senders", () => {
  beforeEach(() => {
    vi.spyOn(mailClient, "flushPending").mockResolvedValue({} as never);
  });
  afterEach(() => { cleanup(); vi.restoreAllMocks(); });

  it("Undo of Mark Spam removes only the blocks it created, and the sender lists re-read", async () => {
    const mutateThreads = vi.spyOn(mailClient, "mutateThreads")
      .mockResolvedValueOnce({ createdBlockIds: ["block-new"], blocksChanged: true })
      .mockResolvedValueOnce({ createdBlockIds: [], blocksChanged: true });
    const changed = vi.fn();
    window.addEventListener("threestrands:sender-rules-changed", changed);
    try {
      const { result } = setup(false);
      let command!: CommandResult;
      await act(async () => { command = await result.current.mutate(["unread", "read"], { kind: "spam", value: true }); });
      expect(mutateThreads).toHaveBeenCalledWith([
        { kind: "spam", threadId: "unread", value: true }, { kind: "spam", threadId: "read", value: true },
      ]);
      expect(changed).toHaveBeenCalledTimes(1);
      await act(async () => { await command.undoAction?.(); });
      expect(mutateThreads).toHaveBeenLastCalledWith([
        { kind: "spam", threadId: "unread", value: false }, { kind: "spam", threadId: "read", value: false },
      ], { undoBlocks: ["block-new"] });
      expect(changed).toHaveBeenCalledTimes(2);
    } finally {
      window.removeEventListener("threestrands:sender-rules-changed", changed);
    }
  });

  it("Not spam names the unblocked address, and Undo restores the exact blocks and re-reads the lists", async () => {
    const block = { id: "block-1", accountId: "you@example.com", matchKind: "address" as const, matchValue: "noreply@example.com", action: "block" as const, createdAt: "2026-03-01T00:00:00Z", lastMatchedAt: "2026-03-02T00:00:00Z" };
    const mutateThreads = vi.spyOn(mailClient, "mutateThreads")
      .mockResolvedValueOnce({ createdBlockIds: [], blocksChanged: true, removedBlocks: [block] })
      .mockResolvedValueOnce({ createdBlockIds: [], blocksChanged: true });
    const changed = vi.fn();
    window.addEventListener("threestrands:sender-rules-changed", changed);
    try {
      const { result } = setup(false);
      let command!: CommandResult;
      await act(async () => { command = await result.current.mutate(["unread"], { kind: "spam", value: false }); });
      expect(mutateThreads).toHaveBeenCalledWith([{ kind: "spam", threadId: "unread", value: false }]);
      expect(command.message).toBe("Moved to Inbox · Unblocked noreply@example.com");
      expect(changed).toHaveBeenCalledTimes(1);
      await act(async () => { await command.undoAction?.(); });
      expect(mutateThreads).toHaveBeenLastCalledWith(
        [{ kind: "spam", threadId: "unread", value: true }],
        { restoreBlocks: [block] },
      );
      expect(changed).toHaveBeenCalledTimes(2);
    } finally {
      window.removeEventListener("threestrands:sender-rules-changed", changed);
    }
  });

  it("Not spam without a block to remove says only that it moved, and Undo restores nothing new", async () => {
    const mutateThreads = vi.spyOn(mailClient, "mutateThreads").mockResolvedValue({ createdBlockIds: [], blocksChanged: false, removedBlocks: [] });
    const { result } = setup(false);
    let command!: CommandResult;
    await act(async () => { command = await result.current.mutate(["unread", "read"], { kind: "spam", value: false }); });
    expect(command.message).toBe("Moved 2 conversations to Inbox");
    await act(async () => { await command.undoAction?.(); });
    expect(mutateThreads).toHaveBeenLastCalledWith(expect.any(Array), { restoreBlocks: [] });
  });

  it("Undo of other changes doesn't touch blocks", async () => {
    const mutateThreads = vi.spyOn(mailClient, "mutateThreads").mockResolvedValue(undefined);
    const { result } = setup(false);
    let command!: CommandResult;
    await act(async () => { command = await result.current.mutate(["unread"], { kind: "archive", value: true }); });
    await act(async () => { await command.undoAction?.(); });
    expect(mutateThreads).toHaveBeenLastCalledWith([{ kind: "archive", threadId: "unread", value: false }]);
  });
});
