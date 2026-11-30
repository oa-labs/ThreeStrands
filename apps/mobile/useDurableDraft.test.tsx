import { act, renderHook, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { NoteDraft } from "../../src/noteDrafts";
import { mobile } from "./api";
import { useDurableDraft } from "./useDurableDraft";

const draft = (body: string): NoteDraft => ({ title: "T", body, base: "2026-11-20T00:00:00Z" } as NoteDraft);
const gate = () => {
  let release: () => void = () => undefined;
  const promise = new Promise<void>(resolve => { release = resolve; });
  return { promise, release };
};
afterEach(() => vi.restoreAllMocks());

describe("useDurableDraft", () => {
  it("runs writes for a key strictly in order, even after a failed one", async () => {
    const log: string[] = [];
    const first = gate();
    vi.spyOn(mobile, "draft").mockResolvedValue(null);
    vi.spyOn(mobile, "writeDraft").mockImplementation(async (_key, value) => {
      const body = value?.body ?? "null";
      log.push(`start ${body}`);
      if (body === "a") { await first.promise; throw new Error("disk"); }
      log.push(`end ${body}`);
    });
    const { result } = renderHook(() => useDurableDraft("order"));
    await waitFor(() => expect(result.current.ready).toBe(true));
    let last: Promise<void> = Promise.resolve();
    act(() => { void result.current.write(draft("a")).catch(() => undefined); last = result.current.write(draft("b")); });
    await act(async () => { await Promise.resolve(); });
    expect(log).toEqual(["start a"]);
    expect(result.current.pending).toBe(true);
    first.release();
    await act(async () => { await last; });
    expect(log).toEqual(["start a", "start b", "end b"]);
    await waitFor(() => expect(result.current.pending).toBe(false));
    expect(result.current.error).toBeUndefined();
    expect(result.current.latest.current?.body).toBe("b");
  });

  it("makes a reopened editor wait for the pending write before reading", async () => {
    const stored = new Map<string, NoteDraft>();
    const commit = gate();
    vi.spyOn(mobile, "writeDraft").mockImplementation(async (key, value) => {
      await commit.promise;
      if (value) stored.set(key, value);
    });
    const read = vi.spyOn(mobile, "draft").mockImplementation(async key => stored.get(key) ?? null);

    const first = renderHook(() => useDurableDraft("reopen"));
    await waitFor(() => expect(first.result.current.ready).toBe(true));
    read.mockClear();
    act(() => { void first.result.current.write(draft("typed last")); });
    first.unmount();

    const second = renderHook(() => useDurableDraft("reopen"));
    await act(async () => { await new Promise(resolve => setTimeout(resolve, 20)); });
    expect(read).not.toHaveBeenCalled();
    expect(second.result.current.ready).toBe(false);

    commit.release();
    await waitFor(() => expect(second.result.current.ready).toBe(true));
    expect(second.result.current.draft?.body).toBe("typed last");
  });

  it("reopens from storage when the pending write failed, and reports the failure", async () => {
    vi.spyOn(mobile, "draft").mockResolvedValue(null);
    vi.spyOn(mobile, "writeDraft").mockRejectedValue(new Error("write failed"));
    const { result } = renderHook(() => useDurableDraft("failing"));
    await waitFor(() => expect(result.current.ready).toBe(true));
    await act(async () => { await result.current.write(draft("x")).catch(() => undefined); });
    await waitFor(() => expect(result.current.error).toBe("write failed"));
    const again = renderHook(() => useDurableDraft("failing"));
    await waitFor(() => expect(again.result.current.ready).toBe(true));
  });
});
