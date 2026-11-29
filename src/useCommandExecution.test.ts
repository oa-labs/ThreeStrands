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

  it("says the undo could not be saved when the global undo fails", async () => {
    const { result, setNotice } = setup();
    act(() => { result.current.rememberUndo(command("a", vi.fn().mockRejectedValue(new Error("offline"))), {}, false); });
    await act(async () => { await result.current.undoLastAction(); });
    expect(setNotice).toHaveBeenLastCalledWith({ message: "Undo could not be saved" });
  });

  it("says the undo could not be saved when an older notice's undo fails", async () => {
    const { result, setNotice, lastNotice } = setup();
    act(() => { result.current.rememberUndo(command("old", vi.fn().mockRejectedValue(new Error("offline"))), { message: "Old" }); });
    const oldNotice = lastNotice();
    act(() => { result.current.rememberUndo(command("new"), { message: "New" }); });
    await act(async () => { oldNotice.undo!(); });
    expect(setNotice).toHaveBeenLastCalledWith({ message: "Undo could not be saved" });
  });
});
