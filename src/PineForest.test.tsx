import { cleanup, fireEvent, render } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { InboxLandscape } from "./InboxLandscape";

afterEach(cleanup);

const at = (hour: number, minute = 0) => new Date(2026, 10, 18, hour, minute);
const forest = (hour: number, minute = 0) => <InboxLandscape scene={3} now={at(hour, minute)} />;

function required<T>(value: T | undefined, what = "element"): T {
  if (value === undefined) throw new Error(`expected ${what}`);
  return value;
}

function finish(element: Element, animationName: string) {
  const end = "AnimationEvent" in window ? "animationend" : "webkitAnimationEnd";
  fireEvent(element, Object.assign(new Event(end, { bubbles: true }), { animationName }));
}

describe("Pine Forest", () => {
  it("staggers treetop sways and drops leaves in daylight without stars or fireflies", () => {
    const { container } = render(forest(12));
    const pines = [...container.querySelectorAll<SVGGElement>(".forest-pine")];
    expect(pines).toHaveLength(10);
    const waits = pines.map(pine => parseFloat(pine.style.getPropertyValue("--pine-wait")));
    const lean = parseFloat(required(pines[0]).style.getPropertyValue("--pine-lean"));
    const ordered = lean < 0 ? waits : [...waits].reverse();
    for (let i = 1; i < ordered.length; i++) expect(required(ordered[i])).toBeGreaterThan(required(ordered[i - 1]));

    const leaves = container.querySelectorAll(".forest-leaf-fall");
    expect(leaves.length).toBeGreaterThanOrEqual(1);
    expect(leaves.length).toBeLessThanOrEqual(3);
    expect(container.querySelector(".vista-twinkle, [data-fireflies], .forest-firefly, .forest-gathering")).toBeNull();
  });

  it("transitions across dusk, night, dawn and morning while preserving twilight stars", () => {
    const { container, rerender } = render(forest(17, 59));
    expect(container.querySelector(".vista-twinkle, [data-fireflies], .forest-gathering")).toBeNull();
    expect(container.querySelector(".forest-leaves")).not.toBeNull();

    rerender(forest(18));
    expect(container.querySelectorAll(".inbox-landscape-star")).toHaveLength(14);
    expect(container.querySelectorAll(".vista-twinkle")).toHaveLength(6);
    expect(container.querySelectorAll(".forest-pine")).toHaveLength(10);
    const duskLeaves = container.querySelectorAll(".forest-leaf-fall");
    expect(duskLeaves.length).toBeGreaterThanOrEqual(1);
    expect(duskLeaves.length).toBeLessThanOrEqual(2);
    expect(container.querySelector("[data-fireflies]")).not.toBeNull();
    const fireflies = [...container.querySelectorAll<SVGGElement>(".forest-firefly")];
    expect(fireflies).toHaveLength(9);
    expect(new Set(fireflies.map(fly => fly.style.getPropertyValue("--firefly-duration"))).size).toBe(9);
    expect(new Set(fireflies.map(fly => fly.style.animationDelay)).size).toBe(9);
    expect(container.querySelectorAll(".forest-gather-fly")).toHaveLength(7);

    const earlySparkle = container.querySelector('[data-star="sparkle"]');
    expect(earlySparkle).not.toBeNull();

    rerender(forest(21));
    expect(container.querySelectorAll(".inbox-landscape-star")).toHaveLength(36);
    expect(container.querySelectorAll(".vista-twinkle")).toHaveLength(16);
    expect(container.querySelector('[data-star="sparkle"]')).toBe(earlySparkle);
    expect(container.querySelectorAll(".forest-pine")).toHaveLength(10);
    expect(container.querySelector(".forest-leaves")).toBeNull();
    expect(container.querySelectorAll(".forest-firefly")).toHaveLength(9);
    expect(container.querySelectorAll(".forest-gather-fly")).toHaveLength(7);

    rerender(forest(5));
    expect(container.querySelector(".forest-leaves")).not.toBeNull();
    expect(container.querySelectorAll(".forest-firefly")).toHaveLength(9);
    expect(container.querySelectorAll(".forest-gather-fly")).toHaveLength(7);

    rerender(forest(6));
    expect(container.querySelector(".vista-twinkle, [data-fireflies], .forest-firefly, .forest-gathering")).toBeNull();
    expect(container.querySelector(".forest-leaves")).not.toBeNull();
  });

  it("recurs pine gusts from the downwind tree and respects quiet waits across phases", () => {
    for (const [hour, laterMin, laterMax] of [[12, 14_000, 28_000], [22, 24_000, 48_000]] as const) {
      const { container, rerender, unmount } = render(forest(hour));
      const directions = new Set<boolean>();
      for (let pass = 0; pass < 10; pass++) {
        const pines = [...container.querySelectorAll<SVGGElement>(".forest-pine")];
        const lean = parseFloat(required(pines[0]).style.getPropertyValue("--pine-lean"));
        const upwind = lean < 0 ? required(pines[0]) : required(pines[pines.length - 1]);
        const downwind = lean < 0 ? required(pines[pines.length - 1]) : required(pines[0]);
        const lead = parseFloat(upwind.style.getPropertyValue("--pine-wait"));
        expect(lead).toBeGreaterThanOrEqual(pass === 0 ? 1500 : laterMin);
        expect(lead).toBeLessThanOrEqual(pass === 0 ? 3500 : laterMax);
        directions.add(lean < 0);

        rerender(forest(hour, pass + 1));
        expect(container.querySelectorAll(".forest-pine")[0]).toBe(pines[0]);
        finish(upwind, "forest-sway");
        expect(container.querySelectorAll(".forest-pine")[0]).toBe(pines[0]);
        finish(downwind, "unrelated-animation");
        expect(container.querySelectorAll(".forest-pine")[0]).toBe(pines[0]);

        finish(downwind, "forest-sway");
        expect(downwind.isConnected).toBe(false);
      }
      expect(directions.size).toBe(2);
      unmount();
    }
  });

  it("recurs falling leaves after the last leaf finishes and varies counts", () => {
    for (const [hour, maxCount, laterMin, laterMax] of [
      [12, 3, 14_000, 32_000],
      [19, 2, 26_000, 50_000],
    ] as const) {
      const { container, rerender, unmount } = render(forest(hour));
      const counts = new Set<number>();
      for (let pass = 0; pass < 12; pass++) {
        const group = container.querySelector(".forest-leaves")!;
        const leaves = [...container.querySelectorAll<SVGGElement>(".forest-leaf-fall")];
        expect(leaves.length).toBeGreaterThanOrEqual(1);
        expect(leaves.length).toBeLessThanOrEqual(maxCount);
        counts.add(leaves.length);
        const wait = parseFloat(required(leaves[0]).style.getPropertyValue("--leaf-wait"));
        if (pass > 0) {
          expect(wait).toBeGreaterThanOrEqual(laterMin);
          expect(wait).toBeLessThanOrEqual(laterMax);
        }

        rerender(forest(hour, pass + 1));
        expect(container.querySelector(".forest-leaves")).toBe(group);
        if (leaves.length > 1) {
          finish(required(leaves[0]), "forest-leaf-fall");
          expect(container.querySelector(".forest-leaves")).toBe(group);
        }
        finish(required(leaves[leaves.length - 1]), "forest-leaf-flutter");
        expect(container.querySelector(".forest-leaves")).toBe(group);

        finish(required(leaves[leaves.length - 1]), "forest-leaf-fall");
        expect(group.isConnected).toBe(false);
      }
      expect(counts.size).toBeGreaterThan(1);
      unmount();
    }
  });

  it("recurs firefly gatherings across dusk and night and preserves pending events", () => {
    for (const [hour, firstMin, firstMax, laterMin, laterMax] of [
      [19, 25_000, 45_000, 75_000, 140_000],
      [22, 35_000, 65_000, 100_000, 180_000],
    ] as const) {
      const { container, rerender, unmount } = render(forest(hour));
      const places = new Set<string | null>();
      for (let pass = 0; pass < 8; pass++) {
        const group = container.querySelector<SVGGElement>(".forest-gathering")!;
        const flies = [...group.querySelectorAll<SVGGElement>(".forest-gather-fly")];
        expect(flies).toHaveLength(7);
        places.add(group.getAttribute("transform"));
        const wait = parseFloat(required(flies[0]).style.getPropertyValue("--gather-wait"));
        expect(wait).toBeGreaterThanOrEqual(pass === 0 ? firstMin : laterMin);
        expect(wait).toBeLessThanOrEqual(pass === 0 ? firstMax : laterMax);

        rerender(forest(hour, pass + 1));
        expect(container.querySelector(".forest-gathering")).toBe(group);
        finish(required(flies[0]), "forest-gather");
        expect(container.querySelector(".forest-gathering")).toBe(group);
        finish(required(flies[flies.length - 1]), "unrelated-animation");
        expect(container.querySelector(".forest-gathering")).toBe(group);

        finish(required(flies[flies.length - 1]), "forest-gather");
        expect(group.isConnected).toBe(false);
      }
      expect(places.size).toBeGreaterThan(1);
      unmount();
    }
  });

  it("varies initial gust, leaf and gathering timing between visits", () => {
    const gusts = new Set<string>();
    const leaves = new Set<string>();
    const gatherings = new Set<string>();
    for (let i = 0; i < 8; i++) {
      const { container, unmount } = render(
        <InboxLandscape scene={3} now={new Date(2026, 10, 18, 19, i * 7, i * 13)} />,
      );
      gusts.add(container.querySelector<SVGGElement>(".forest-pine")!.style.getPropertyValue("--pine-wait"));
      leaves.add(container.querySelector<SVGGElement>(".forest-leaf-fall")!.style.getPropertyValue("--leaf-wait"));
      gatherings.add(container.querySelector<SVGGElement>(".forest-gather-fly")!.style.getPropertyValue("--gather-wait"));
      unmount();
    }
    expect(gusts.size).toBeGreaterThan(1);
    expect(leaves.size).toBeGreaterThan(1);
    expect(gatherings.size).toBeGreaterThan(1);
  });
});
