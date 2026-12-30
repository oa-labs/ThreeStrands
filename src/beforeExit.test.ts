import { describe, expect, it, vi } from "vitest";
import { onBeforeExit, runBeforeExitTasks } from "./beforeExit";

describe("before-exit tasks", () => {
  it("runs every registered task, logs failures without stopping others, and forgets removed ones", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    const reason = new Error("offline");
    const saved = vi.fn(async () => {});
    const removed = vi.fn(async () => {});
    const stopFailing = onBeforeExit(async () => { throw reason; });
    const stopSaved = onBeforeExit(saved);
    onBeforeExit(removed)();
    await expect(runBeforeExitTasks()).resolves.toBeUndefined();
    expect(saved).toHaveBeenCalledTimes(1);
    expect(removed).not.toHaveBeenCalled();
    expect(warn).toHaveBeenCalledWith("Before-exit task failed:", reason);
    stopFailing(); stopSaved();
    warn.mockRestore();
  });
});
