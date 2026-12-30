import { act, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { mailClient } from "./data/client";
import { useConversationSnooze } from "./useConversationSnooze";
import type { CommandResult } from "./commands";
import type { ConversationSnooze } from "./domain";

const until = "2099-01-01T09:00:00Z";
describe("useConversationSnooze", () => {
  afterEach(() => { vi.restoreAllMocks(); });
  it("undoes a batch to its original archive state, retaining an earlier snooze", async () => {
    const threads = (await mailClient.listThreads()).slice(0, 2);
    const firstThread = threads[0];
    if (!firstThread) throw new Error("expected a thread");
    const saved: ConversationSnooze[] = threads.map((thread) => ({ id: thread.id, accountId: thread.accountId, providerThreadId: thread.providerThreadId, until, state: "active", messageIds: [] }));
    const firstSaved = saved[0];
    const secondSaved = saved[1];
    if (!firstSaved || !secondSaved) throw new Error("expected saved snoozes");
    const before = { ...firstSaved, until: "2098-01-01T09:00:00Z" };
    vi.spyOn(mailClient, "listSnoozeRecords").mockResolvedValue([before]);
    vi.spyOn(mailClient, "snoozeThreads").mockResolvedValue(saved);
    const restore = vi.spyOn(mailClient, "restoreSnoozes").mockResolvedValue();
    const refresh = vi.fn().mockResolvedValue(undefined);
    const { result } = renderHook(() => useConversationSnooze(refresh));
    let response: CommandResult = {};
    await act(async () => { response = await result.current.snooze(threads.map((thread, index) => ({ ...thread, archived: index === 0 })), until); });
    expect(response.message).toBe("Snoozed 2 conversations");
    await act(async () => { await response.undoAction?.(); });
    expect(restore).toHaveBeenCalledWith([before, { ...secondSaved, state: "cancelled" }], [firstThread.id]);
    expect(refresh).toHaveBeenCalledTimes(2);
  });
  it("marks unread conversations read when asked, after saving the snooze, and Undo makes them unread again", async () => {
    const [first, second] = (await mailClient.listThreads()).slice(0, 2);
    if (!first || !second) throw new Error("expected two threads");
    const threads = [{ ...first, unread: true }, { ...second, unread: false }];
    const saved: ConversationSnooze[] = threads.map((thread) => ({ id: thread.id, accountId: thread.accountId, providerThreadId: thread.providerThreadId, until, state: "active", messageIds: [] }));
    vi.spyOn(mailClient, "listSnoozeRecords").mockResolvedValue([]);
    const snooze = vi.spyOn(mailClient, "snoozeThreads").mockResolvedValue(saved);
    vi.spyOn(mailClient, "restoreSnoozes").mockResolvedValue();
    const mutate = vi.spyOn(mailClient, "mutateThreads").mockResolvedValue();
    const { result } = renderHook(() => useConversationSnooze(vi.fn().mockResolvedValue(undefined), true));
    let response: CommandResult = {};
    await act(async () => { response = await result.current.snooze(threads, until); });
    expect(mutate).toHaveBeenCalledWith([{ kind: "read", threadId: first.id, value: true }]);
    const snoozeOrder = snooze.mock.invocationCallOrder[0];
    const mutateOrder = mutate.mock.invocationCallOrder[0];
    if (snoozeOrder === undefined || mutateOrder === undefined) throw new Error("expected call order");
    expect(snoozeOrder).toBeLessThan(mutateOrder);
    await act(async () => { await response.undoAction?.(); });
    expect(mutate).toHaveBeenLastCalledWith([{ kind: "read", threadId: first.id, value: false }]);
  });

  it("leaves read status alone by default", async () => {
    const [first] = await mailClient.listThreads();
    if (!first) throw new Error("expected a thread");
    vi.spyOn(mailClient, "listSnoozeRecords").mockResolvedValue([]);
    vi.spyOn(mailClient, "snoozeThreads").mockResolvedValue([{ id: first.id, accountId: first.accountId, providerThreadId: first.providerThreadId, until, state: "active", messageIds: [] }]);
    const mutate = vi.spyOn(mailClient, "mutateThreads").mockResolvedValue();
    const { result } = renderHook(() => useConversationSnooze(vi.fn().mockResolvedValue(undefined)));
    await act(async () => { await result.current.snooze([{ ...first, unread: true }], until); });
    expect(mutate).not.toHaveBeenCalled();
  });

  it("keeps a failed native operation from refreshing or creating an undo", async () => {
    vi.spyOn(mailClient, "listSnoozeRecords").mockResolvedValue([]);
    vi.spyOn(mailClient, "snoozeThreads").mockRejectedValue(new Error("Database busy"));
    const refresh = vi.fn();
    const { result } = renderHook(() => useConversationSnooze(refresh));
    await expect(result.current.snooze([], until)).rejects.toThrow("Database busy");
    expect(refresh).not.toHaveBeenCalled();
  });
});
