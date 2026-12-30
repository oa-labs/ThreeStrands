import { act, cleanup, render, renderHook } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { inboxScene, InboxVista } from "./InboxVista";
import { useInboxRecap } from "./useInboxRecap";

afterEach(() => {
  cleanup();
  localStorage.removeItem("threestrands.inboxRecap");
  vi.useRealTimers();
});

it("resolves account collisions through eight scenes independently of sidebar order", () => {
  const ids = Array.from({ length: 8 }, (_, i) => `box${i * 8}@example.org`);
  const scenes = ids.map(id => inboxScene(ids, id));
  expect(new Set(scenes).size).toBe(8);
  expect(ids.map(id => inboxScene([...ids].reverse(), id))).toEqual(scenes);
  const third = ids[3];
  if (!third) throw new Error("expected a fourth account");
  expect(inboxScene([third], null)).toBe(inboxScene([third], third));
  expect(inboxScene([...ids, "z"], "z")).toBeLessThan(8);
});

it("changes the sky while the empty inbox remains open", () => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date(2026, 0, 1, 20, 59));
  const { container } = render(<InboxVista scene={2} />);
  expect(container.querySelector("svg")).toHaveAttribute("data-phase", "dusk");
  act(() => { vi.advanceTimersByTime(60_000); });
  expect(container.querySelector("svg")).toHaveAttribute("data-phase", "night");
});

it("pauses the landscape while another window has focus", () => {
  const focus = vi.spyOn(document, "hasFocus").mockReturnValue(false);
  try {
    const { container } = render(<InboxVista scene={2} />);
    const vista = container.querySelector(".inbox-vista");
    expect(vista).toHaveAttribute("data-paused");
    focus.mockReturnValue(true);
    act(() => { window.dispatchEvent(new Event("focus")); });
    expect(vista).not.toHaveAttribute("data-paused");
    focus.mockReturnValue(false);
    act(() => { window.dispatchEvent(new Event("blur")); });
    expect(vista).toHaveAttribute("data-paused");
  } finally {
    focus.mockRestore();
  }
});

it("scopes daily totals and reverses an earlier batch exactly once", () => {
  const accounts = [{ email: "a" }, { email: "b" }];
  const { result, rerender } = renderHook(({ active }: { active: string | null }) => useInboxRecap(accounts, active), { initialProps: { active: null as string | null } });
  let undo: () => void;
  act(() => {
    undo = result.current.record(["a", "b"], "archive", false);
    result.current.record(["a"], "trash", true);
  });
  expect(result.current.summary).toBe("2 archived · 1 moved to Trash");
  expect(result.current.arrival).toBe(1);
  rerender({ active: "b" });
  expect(result.current.summary).toBe("1 archived");
  act(() => { undo(); undo(); });
  expect(result.current.summary).toBe("");
  rerender({ active: "a" });
  expect(result.current.summary).toBe("1 moved to Trash");
  act(() => { result.current.arrive(); });
  expect(result.current.arrival).toBe(2);
  expect(result.current.summary).toBe("1 moved to Trash");
});

it("restores today's counts without replaying the arrival and isolates Undo across midnight", () => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date(2026, 0, 1, 23, 59, 59));
  const useRecap = () => useInboxRecap([{ email: "a" }], "a");
  const first = renderHook(useRecap);
  act(() => { first.result.current.record(["a"], "spam", true); });
  first.unmount();
  const { result } = renderHook(useRecap);
  expect(result.current.summary).toBe("1 marked as spam");
  expect(result.current.arrival).toBe(0);
  let undo: () => void;
  act(() => { undo = result.current.record(["a"], "archive", true); });
  act(() => { vi.advanceTimersByTime(1000); });
  expect(result.current.summary).toBe("");
  act(() => {
    result.current.record(["a"], "archive", true);
    undo();
  });
  expect(result.current.summary).toBe("1 archived");
});

it("ignores stale or malformed stored counts", () => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date(2026, 0, 2, 9));
  for (const [day, count] of [["2026-01-01", 2], ["2026-01-02", -1], ["2026-01-02", "2"]]) {
    localStorage.setItem("threestrands.inboxRecap", JSON.stringify({ day, rows: [["a", count, 0, 0, 0]] }));
    const { result, unmount } = renderHook(() => useInboxRecap([{ email: "a" }], null));
    expect(result.current.summary).toBe("");
    unmount();
  }
});
