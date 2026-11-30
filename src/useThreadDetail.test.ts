import { act, renderHook, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { mailClient } from "./data/client";
import type { Thread, ThreadDetail } from "./domain";
import { useThreadDetail } from "./useThreadDetail";

const detail = (id: string) => ({ thread: { id }, messages: [] }) as unknown as ThreadDetail;
const deferred = <T,>() => {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no; });
  return { promise, resolve, reject };
};
const threads: Thread[] = [];
const notice = vi.fn();

describe("useThreadDetail", () => {
  afterEach(() => vi.restoreAllMocks());

  it("loads the selected conversation", async () => {
    const getThread = vi.spyOn(mailClient, "getThread").mockImplementation(async (id) => detail(id));
    const { result } = renderHook(() => useThreadDetail("a", threads, notice));
    expect(result.current.detailLoading).toBe(true);
    await waitFor(() => expect(result.current.visibleDetail?.thread.id).toBe("a"));
    expect(getThread).toHaveBeenCalledWith("a", { headersOnly: true });
    expect(result.current.detailLoading).toBe(false);
  });

  it("clears the conversation when nothing is selected", async () => {
    vi.spyOn(mailClient, "getThread").mockImplementation(async (id) => detail(id));
    const { result, rerender } = renderHook(({ id }) => useThreadDetail(id, threads, notice), { initialProps: { id: "a" as string | null } });
    await waitFor(() => expect(result.current.visibleDetail).not.toBeNull());
    rerender({ id: null });
    await waitFor(() => expect(result.current.detail).toBeNull());
  });

  it("shows a notice and no conversation when opening fails", async () => {
    vi.spyOn(mailClient, "getThread").mockRejectedValue(new Error("Database is locked"));
    const setNotice = vi.fn();
    const { result } = renderHook(() => useThreadDetail("a", threads, setNotice));
    await waitFor(() => expect(setNotice).toHaveBeenCalledWith({ message: "Could not open conversation: Database is locked" }));
    expect(result.current.detail).toBeNull();
    expect(result.current.detailLoading).toBe(false);
  });

  it("ignores a late response for a previously selected conversation", async () => {
    const first = deferred<ThreadDetail>();
    vi.spyOn(mailClient, "getThread").mockImplementation((id) => id === "a" ? first.promise : Promise.resolve(detail(id)));
    const { result, rerender } = renderHook(({ id }) => useThreadDetail(id, threads, notice), { initialProps: { id: "a" } });
    rerender({ id: "b" });
    await waitFor(() => expect(result.current.visibleDetail?.thread.id).toBe("b"));
    await act(async () => { first.resolve(detail("a")); });
    expect(result.current.detail?.thread.id).toBe("b");
    expect(result.current.detailLoading).toBe(false);
  });

  it("ignores a late failure for a previously selected conversation", async () => {
    const first = deferred<ThreadDetail>();
    vi.spyOn(mailClient, "getThread").mockImplementation((id) => id === "a" ? first.promise : Promise.resolve(detail(id)));
    const setNotice = vi.fn();
    const { result, rerender } = renderHook(({ id }) => useThreadDetail(id, threads, setNotice), { initialProps: { id: "a" } });
    rerender({ id: "b" });
    await waitFor(() => expect(result.current.visibleDetail?.thread.id).toBe("b"));
    await act(async () => { first.reject(new Error("late")); });
    expect(setNotice).not.toHaveBeenCalled();
    expect(result.current.detail?.thread.id).toBe("b");
  });

  it("ignores a response whose conversation is not the selected one", async () => {
    vi.spyOn(mailClient, "getThread").mockResolvedValue(detail("other"));
    const { result } = renderHook(() => useThreadDetail("a", threads, notice));
    await waitFor(() => expect(result.current.detailLoading).toBe(false));
    expect(result.current.detail).toBeNull();
  });
});
