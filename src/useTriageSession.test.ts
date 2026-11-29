import { act, renderHook } from "@testing-library/react";
import { StrictMode, type RefObject } from "react";
import { afterEach, beforeEach, describe, expect, it, vi, type MockInstance } from "vitest";
import { mailClient } from "./data/client";
import type { ThreadDetail } from "./domain";
import { useTriageSession } from "./useTriageSession";

const detail = (id: string) => ({ thread: { id }, messages: [] }) as unknown as ThreadDetail;
const stack = { current: null } as RefObject<HTMLDivElement | null>;

describe("useTriageSession", () => {
  let record: MockInstance<typeof mailClient.recordTriageEvent>;
  beforeEach(() => {
    vi.useFakeTimers();
    record = vi.spyOn(mailClient, "recordTriageEvent").mockResolvedValue(undefined as never);
  });
  afterEach(() => { vi.useRealTimers(); vi.restoreAllMocks(); });
  const kinds = () => record.mock.calls.map(([event]) => event.kind);
  type Props = { d: ThreadDetail | null; mailbox?: "inbox" | "sent"; includeArchived?: boolean };
  const render = (initialProps: Props, wrapper?: typeof StrictMode) =>
    renderHook((p: Props) => useTriageSession({ visibleDetail: p.d, mailbox: p.mailbox ?? "inbox", includeArchived: p.includeArchived ?? false, messageStackRef: stack }), { initialProps, wrapper });

  it("records an open event with the inbox context, and none without a conversation", () => {
    const view = render({ d: null });
    expect(record).not.toHaveBeenCalled();
    view.rerender({ d: detail("a") });
    expect(record).toHaveBeenCalledExactlyOnceWith({ threadId: "a", kind: "open", context: "inbox" });
  });

  it("uses the other context outside the active inbox", () => {
    render({ d: detail("a"), mailbox: "sent" });
    render({ d: detail("b"), includeArchived: true });
    expect(record.mock.calls.map(([e]) => e.context)).toEqual(["other", "other"]);
  });

  it("closes the previous conversation and opens the next when the selection changes", () => {
    const view = render({ d: detail("a") });
    view.rerender({ d: detail("b") });
    expect(record.mock.calls.map(([e]) => [e.threadId, e.kind])).toEqual([["a", "open"], ["a", "close"], ["b", "open"]]);
  });

  it("records the close one tick after the conversation is dismissed", () => {
    const view = render({ d: detail("a") });
    view.rerender({ d: null });
    expect(kinds()).toEqual(["open"]);
    act(() => { vi.advanceTimersByTime(1); });
    expect(kinds()).toEqual(["open", "close"]);
    expect(view.result.current.triageSessionRef.current).toBeNull();
  });

  it("reuses the session when Strict Mode replays the effect", () => {
    const view = render({ d: detail("a") }, StrictMode);
    act(() => { vi.advanceTimersByTime(5); });
    expect(kinds()).toEqual(["open"]);
    expect(view.result.current.triageSessionRef.current?.threadId).toBe("a");
  });

  it("pauses on blur and visibility hidden, and resumes on focus", () => {
    const view = render({ d: detail("a") });
    const session = () => view.result.current.triageSessionRef.current!;
    act(() => { window.dispatchEvent(new Event("blur")); });
    expect(session().active).toBe(false);
    act(() => { window.dispatchEvent(new Event("focus")); });
    expect(session().active).toBe(true);
    const state = vi.spyOn(document, "visibilityState", "get");
    state.mockReturnValue("hidden");
    act(() => { document.dispatchEvent(new Event("visibilitychange")); });
    expect(session().active).toBe(false);
    state.mockReturnValue("visible");
    act(() => { document.dispatchEvent(new Event("visibilitychange")); });
    expect(session().active).toBe(true);
  });

  it("does not count paused time in the close event's dwell", () => {
    const now = vi.spyOn(performance, "now");
    now.mockReturnValue(1000);
    const view = render({ d: detail("a") });
    now.mockReturnValue(1500);
    act(() => { window.dispatchEvent(new Event("blur")); });
    now.mockReturnValue(9000);
    act(() => { window.dispatchEvent(new Event("focus")); });
    now.mockReturnValue(9200);
    view.rerender({ d: null });
    act(() => { vi.advanceTimersByTime(1); });
    expect(record.mock.calls.at(-1)![0]).toMatchObject({ kind: "close", dwellMs: 700 });
  });

  it("marks the session scrolled once the message stack scrolls past a few pixels", () => {
    const element = document.createElement("div");
    const ref = { current: element } as RefObject<HTMLDivElement | null>;
    const view = renderHook(() => useTriageSession({ visibleDetail: detail("a"), mailbox: "inbox", includeArchived: false, messageStackRef: ref }));
    element.scrollTop = 4;
    element.dispatchEvent(new Event("scroll"));
    expect(view.result.current.triageSessionRef.current?.scrolled).toBe(false);
    element.scrollTop = 20;
    element.dispatchEvent(new Event("scroll"));
    expect(view.result.current.triageSessionRef.current?.scrolled).toBe(true);
  });

  it("never lets a failed recording break the caller", async () => {
    record.mockRejectedValue(new Error("disk full"));
    const log = vi.spyOn(console, "error").mockImplementation(() => {});
    const view = render({ d: detail("a") });
    await act(async () => { await Promise.resolve(); });
    expect(view.result.current.triageSessionRef.current?.threadId).toBe("a");
    log.mockRestore();
  });
});
