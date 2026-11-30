import { act, renderHook } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { Command, CommandResult } from "./commands";
import type { Notice } from "./useNotice";
import { useCommandUndo } from "./useCommandExecution";

function command(id: string, undo: Command["undo"] = vi.fn().mockResolvedValue(undefined)): Command {
  return { id, title: `Title ${id}`, keys: [], group: "Triage", enabled: () => true, run: async () => ({}), undo };
}

function setup() {
  const setNotice = vi.fn<(notice: Notice | null) => void>();
  const hook = renderHook(() => useCommandUndo(setNotice));
  const lastNotice = () => setNotice.mock.calls.filter(([n]) => n).at(-1)![0]!;
  return { ...hook, setNotice, lastNotice };
}

describe("useCommandUndo", () => {
  it("offers an undo notice with the result message or the command title", () => {
    const { result, lastNotice } = setup();
    act(() => { result.current.rememberUndo(command("a"), { message: "Archived" }); });
    expect(lastNotice().message).toBe("Archived");
    act(() => { result.current.rememberUndo(command("b"), {}); });
    expect(lastNotice().message).toBe("Title b");
  });

  it("does not show a notice when asked not to, but still remembers the undo", () => {
    const { result, setNotice } = setup();
    act(() => { result.current.rememberUndo(command("a"), {}, false); });
    expect(setNotice).not.toHaveBeenCalled();
    expect(result.current.canUndoAction).toBe(true);
  });

  it("allows archive undo only while the last undo is an archive", () => {
    const { result } = setup();
    expect(result.current.canUndoAction).toBe(false);
    expect(result.current.canUndoArchive).toBe(false);
    act(() => { result.current.rememberUndo(command("archive"), { undoKind: "archive" }); });
    expect(result.current.canUndoAction).toBe(true);
    expect(result.current.canUndoArchive).toBe(true);
    act(() => { result.current.rememberUndo(command("snooze"), {}); });
    expect(result.current.canUndoAction).toBe(true);
    expect(result.current.canUndoArchive).toBe(false);
  });

  it("runs the undo once, and consuming it consumes both the generic and archive undo", async () => {
    const { result, setNotice } = setup();
    const cmd = command("archive");
    const outcome: CommandResult = { undoKind: "archive" };
    act(() => { result.current.rememberUndo(cmd, outcome); });
    await act(async () => { await result.current.undoLastAction(); });
    expect(cmd.undo).toHaveBeenCalledExactlyOnceWith(outcome);
    expect(result.current.canUndoAction).toBe(false);
    expect(result.current.canUndoArchive).toBe(false);
    expect(setNotice).toHaveBeenLastCalledWith(null);
    await act(async () => { await result.current.undoLastAction(); });
    expect(cmd.undo).toHaveBeenCalledOnce();
  });

  it("does nothing when there is nothing to undo or the command has no undo", async () => {
    const { result } = setup();
    await act(async () => { await result.current.undoLastAction(); });
    act(() => { result.current.rememberUndo(command("none", undefined), {}); });
    await act(async () => { await result.current.undoLastAction(); });
  });

  it("lets a newer action replace the archive undo", async () => {
    const { result } = setup();
    const archive = command("archive"), star = command("star");
    act(() => { result.current.rememberUndo(archive, { undoKind: "archive" }); });
    const before = result.current.lastUndoOrder;
    act(() => { result.current.rememberUndo(star, {}); });
    expect(result.current.lastUndoOrder).toBeGreaterThan(before);
    expect(result.current.canUndoArchive).toBe(false);
    await act(async () => { await result.current.undoLastAction(); });
    expect(star.undo).toHaveBeenCalledOnce();
    expect(archive.undo).not.toHaveBeenCalled();
  });

  it("undoes a still-visible notice's own action after another action took over", async () => {
    const { result, lastNotice } = setup();
    const first = command("first"), second = command("second");
    act(() => { result.current.rememberUndo(first, { message: "First" }); });
    const firstNotice = lastNotice();
    act(() => { result.current.rememberUndo(second, { message: "Second" }); });
    await act(async () => { firstNotice.undo!(); });
    expect(first.undo).toHaveBeenCalledOnce();
    expect(second.undo).not.toHaveBeenCalled();
    // The newer action is still the global undo target.
    expect(result.current.canUndoAction).toBe(true);
    await act(async () => { await result.current.undoLastAction(); });
    expect(second.undo).toHaveBeenCalledOnce();
  });

  it("consumes the global undo when its own notice is used", async () => {
    const { result, lastNotice } = setup();
    const cmd = command("a");
    act(() => { result.current.rememberUndo(cmd, { message: "A" }); });
    await act(async () => { lastNotice().undo!(); });
    expect(cmd.undo).toHaveBeenCalledOnce();
    expect(result.current.canUndoAction).toBe(false);
  });

  const failOnce = () => vi.fn().mockRejectedValueOnce(new Error("offline")).mockResolvedValue(undefined);

  it("keeps the undo available after a failure, and the notice's Undo retries it", async () => {
    const { result, setNotice, lastNotice } = setup();
    const cmd = command("a", failOnce());
    const outcome: CommandResult = {};
    act(() => { result.current.rememberUndo(cmd, outcome, false); });
    await act(async () => { await result.current.undoLastAction(); });
    expect(lastNotice().message).toBe("Undo could not be saved");
    expect(lastNotice().undo).toBeTypeOf("function");
    expect(result.current.canUndoAction).toBe(true);
    await act(async () => { lastNotice().undo!(); });
    expect(cmd.undo).toHaveBeenCalledTimes(2);
    expect(cmd.undo).toHaveBeenLastCalledWith(outcome);
    expect(result.current.canUndoAction).toBe(false);
    expect(setNotice).toHaveBeenLastCalledWith(null);
  });

  it("restores the archive undo after a failure", async () => {
    const { result } = setup();
    act(() => { result.current.rememberUndo(command("archive", failOnce()), { undoKind: "archive" }, false); });
    await act(async () => { await result.current.undoLastAction(); });
    expect(result.current.canUndoArchive).toBe(true);
    expect(result.current.canUndoAction).toBe(true);
    await act(async () => { await result.current.undoLastAction(); });
    expect(result.current.canUndoArchive).toBe(false);
  });

  it("keeps a newer action as the target when the failing undo was in flight", async () => {
    const { result, lastNotice } = setup();
    let reject!: (error: Error) => void;
    const slow = command("old", vi.fn(() => new Promise<void>((_, r) => { reject = r; })));
    const newer = command("new");
    act(() => { result.current.rememberUndo(slow, { undoKind: "archive" }, false); });
    let pending!: Promise<void>;
    act(() => { pending = result.current.undoLastAction(); });
    act(() => { result.current.rememberUndo(newer, {}, false); });
    await act(async () => { reject(new Error("offline")); await pending; });
    expect(result.current.canUndoArchive).toBe(false);
    await act(async () => { await result.current.undoLastAction(); });
    expect(newer.undo).toHaveBeenCalledOnce();
    expect(slow.undo).toHaveBeenCalledOnce();
    // The older action can still be retried from its failure notice.
    await act(async () => { lastNotice().undo!(); });
    expect(slow.undo).toHaveBeenCalledTimes(2);
  });

  it("does not run an undo twice while it is in flight", async () => {
    const { result, lastNotice } = setup();
    let resolve!: () => void;
    const cmd = command("a", vi.fn(() => new Promise<void>((r) => { resolve = r; })));
    act(() => { result.current.rememberUndo(cmd, { message: "A" }); });
    const notice = lastNotice();
    let first!: Promise<void>;
    act(() => { first = result.current.undoLastAction(); });
    await act(async () => { await result.current.undoLastAction(); notice.undo!(); });
    expect(cmd.undo).toHaveBeenCalledOnce();
    await act(async () => { resolve(); await first; });
    expect(cmd.undo).toHaveBeenCalledOnce();
    expect(result.current.canUndoAction).toBe(false);
  });

  it("offers a retry from an older notice's failure, without taking over the global target", async () => {
    const { result, lastNotice } = setup();
    const old = command("old", failOnce());
    act(() => { result.current.rememberUndo(old, { message: "Old" }); });
    const oldNotice = lastNotice();
    const newer = command("new");
    act(() => { result.current.rememberUndo(newer, { message: "New" }); });
    await act(async () => { oldNotice.undo!(); });
    expect(lastNotice().message).toBe("Undo could not be saved");
    await act(async () => { lastNotice().undo!(); });
    expect(old.undo).toHaveBeenCalledTimes(2);
    await act(async () => { await result.current.undoLastAction(); });
    expect(newer.undo).toHaveBeenCalledOnce();
  });
});
