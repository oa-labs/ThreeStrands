import { act, cleanup, render, renderHook } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { inboxScene, InboxVista } from "./InboxVista";
import { useInboxRecap } from "./useInboxRecap";

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

it("resolves account collisions through ten scenes independently of sidebar order", () => {
  const ids = Array.from({ length: 10 }, (_, i) => `box${i * 10}@example.org`);
  const scenes = ids.map(id => inboxScene(ids, id));
  expect(new Set(scenes).size).toBe(10);
  expect(ids.map(id => inboxScene([...ids].reverse(), id))).toEqual(scenes);
  expect(inboxScene([ids[3]], null)).toBe(inboxScene([ids[3]], ids[3]));
  expect(inboxScene([...ids, "z"], "z")).toBeLessThan(10);
});

it("changes the sky while the empty inbox remains open", () => {
  vi.useFakeTimers();
  vi.setSystemTime(new Date(2026, 0, 1, 20, 59));
  const { container } = render(<InboxVista scene={2} />);
  expect(container.querySelector("svg")).toHaveAttribute("data-phase", "dusk");
  act(() => vi.advanceTimersByTime(60_000));
  expect(container.querySelector("svg")).toHaveAttribute("data-phase", "night");
});

it("scopes session totals and reverses an earlier batch exactly once", () => {
  const accounts = [{ email: "a" }, { email: "b" }];
  const { result, rerender } = renderHook(({ active }: { active: string | null }) => useInboxRecap(accounts, active), { initialProps: { active: null as string | null } });
  let undo: () => void;
  act(() => {
    undo = result.current.record(["a", "b"], "archive", false);
    result.current.record(["a"], "trash", true);
  });
  expect(result.current.summary).toBe("2 archived · 1 moved to Trash");
  expect(result.current.flight).toBe(1);
  rerender({ active: "b" });
  expect(result.current.summary).toBe("1 archived");
  act(() => { undo(); undo(); });
  expect(result.current.summary).toBe("");
  rerender({ active: "a" });
  expect(result.current.summary).toBe("1 moved to Trash");
});
