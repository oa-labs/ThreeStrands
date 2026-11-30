import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { mobile, type SyncStatus } from "./api";
import { useSync } from "./useSync";

const enrolled: SyncStatus = { enrolled: true, revoked: false, awaitingAdmissionFrom: null, lastSuccessAt: null, lastError: null };
const noop = () => undefined;
const flush = () => act(async () => { await Promise.resolve(); await Promise.resolve(); });

beforeEach(() => vi.useFakeTimers());
afterEach(() => { vi.useRealTimers(); vi.restoreAllMocks(); });

describe("useSync", () => {
  it("shares one sync already in flight between callers", async () => {
    let finish: (status: SyncStatus) => void = () => undefined;
    const syncNow = vi.spyOn(mobile, "syncNow").mockImplementation(() => new Promise(resolve => { finish = resolve; }));
    const onChange = vi.fn();
    const { result } = renderHook(() => useSync(onChange));
    expect(syncNow).toHaveBeenCalledTimes(1);
    expect(result.current.running).toBe(true);
    act(() => { void result.current.sync(); void result.current.sync(); });
    expect(syncNow).toHaveBeenCalledTimes(1);
    await act(async () => { finish(enrolled); });
    expect(result.current.running).toBe(false);
    expect(result.current.status).toEqual(enrolled);
    expect(onChange).toHaveBeenCalledTimes(1);
    act(() => { void result.current.sync(); });
    expect(syncNow).toHaveBeenCalledTimes(2);
  });

  it("does not refresh after a successful sync on a phone that is not enrolled", async () => {
    vi.spyOn(mobile, "syncNow").mockResolvedValue({ ...enrolled, enrolled: false });
    const onChange = vi.fn();
    renderHook(() => useSync(onChange));
    await flush();
    expect(onChange).not.toHaveBeenCalled();
  });

  it("still refreshes after a failed cycle and keeps the cycle error", async () => {
    vi.spyOn(mobile, "syncNow").mockRejectedValue(new Error("push failed"));
    vi.spyOn(mobile, "syncStatus").mockRejectedValue(new Error("status failed"));
    const onChange = vi.fn();
    const { result } = renderHook(() => useSync(onChange));
    await flush();
    expect(onChange).toHaveBeenCalledTimes(1);
    expect(result.current.issue).toBe("push failed");
    expect(result.current.running).toBe(false);
  });

  it("loads the status after a failed cycle", async () => {
    vi.spyOn(mobile, "syncNow").mockRejectedValue(new Error("push failed"));
    vi.spyOn(mobile, "syncStatus").mockResolvedValue({ ...enrolled, lastError: "push failed" });
    const { result } = renderHook(() => useSync(noop));
    await flush();
    expect(result.current.status?.lastError).toBe("push failed");
  });

  it("syncs on mount, on the interval, when visible again, online and on resume", async () => {
    const syncNow = vi.spyOn(mobile, "syncNow").mockResolvedValue(enrolled);
    renderHook(() => useSync(noop));
    await flush();
    expect(syncNow).toHaveBeenCalledTimes(1);
    await act(async () => { vi.advanceTimersByTime(29_999); });
    expect(syncNow).toHaveBeenCalledTimes(1);
    await act(async () => { vi.advanceTimersByTime(1); });
    expect(syncNow).toHaveBeenCalledTimes(2);
    await act(async () => { window.dispatchEvent(new Event("online")); });
    expect(syncNow).toHaveBeenCalledTimes(3);
    await act(async () => { window.dispatchEvent(new Event("threestrands-resume")); });
    expect(syncNow).toHaveBeenCalledTimes(4);
    await act(async () => { document.dispatchEvent(new Event("visibilitychange")); });
    expect(syncNow).toHaveBeenCalledTimes(5);
  });

  it("skips triggers while the page is hidden and stops after unmount", async () => {
    const syncNow = vi.spyOn(mobile, "syncNow").mockResolvedValue(enrolled);
    const visibility = vi.spyOn(document, "visibilityState", "get").mockReturnValue("hidden");
    const { unmount } = renderHook(() => useSync(noop));
    await act(async () => { vi.advanceTimersByTime(60_000); window.dispatchEvent(new Event("online")); });
    expect(syncNow).not.toHaveBeenCalled();
    visibility.mockReturnValue("visible");
    unmount();
    await act(async () => { vi.advanceTimersByTime(60_000); window.dispatchEvent(new Event("online")); });
    expect(syncNow).not.toHaveBeenCalled();
  });
});
