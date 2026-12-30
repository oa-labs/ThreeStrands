import { cleanup, fireEvent, render } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { LakeFish } from "./LakeFish";

afterEach(() => cleanup());

// React uses the prefixed event in jsdom, which lacks AnimationEvent.
const end = "AnimationEvent" in window ? "animationend" : "webkitAnimationEnd";
const finish = (element: Element, animationName: string) =>
  fireEvent(element, Object.assign(new Event(end, { bubbles: true }), { animationName }));

const FILL = "rgb(10, 20, 30)";
const GLINT = "rgb(200, 210, 220)";

function renderFish(seed = 7) {
  return render(<svg viewBox="0 0 1200 675"><LakeFish seed={seed} fill={FILL} glint={GLINT} /></svg>);
}

function outer(container: HTMLElement): SVGGElement {
  return container.querySelector<SVGGElement>("svg > g")!;
}

const waitMs = (group: SVGGElement) => parseFloat(group.style.getPropertyValue("--fish-wait"));

function place(group: SVGGElement) {
  const match = group.getAttribute("transform")!.match(
    /^translate\(([-\d.]+) ([-\d.]+)\) scale\((-?\d+) 1\)$/);
  expect(match, group.getAttribute("transform") ?? "").toBeTruthy();
  const [, x, y, direction] = match ?? [];
  if (!x || !y || !direction) throw new Error("expected transform coordinates");
  return { x: parseFloat(x), y: parseFloat(y), direction: parseInt(direction) };
}

function expectRoute(group: SVGGElement) {
  const { x, y, direction } = place(group);
  expect(x >= 456 && x <= 475 || x >= 841 && x <= 864, `x=${x}`).toBe(true);
  expect(y).toBeGreaterThanOrEqual(482);
  expect(y).toBeLessThanOrEqual(495);
  expect([-1, 1]).toContain(direction);
  return { x, y, direction };
}

describe("LakeFish", () => {
  it("draws a small right-pointing fork-tailed silhouette in the fill color", () => {
    const { container } = renderFish();
    const fish = container.querySelector(".lake-fish")!;
    const paths = fish.querySelectorAll("path");
    expect(paths).toHaveLength(1);
    const firstPath = paths[0];
    if (!firstPath) throw new Error("expected a fish path");
    expect(firstPath).toHaveAttribute("fill", FILL);
    const numbers = firstPath.getAttribute("d")!.match(/-?\d*\.?\d+/g)!.map(Number);
    const xs = numbers.filter((_, i) => i % 2 === 0);
    // Length ~24 SVG units, nose (rightmost point) at +12, fork tips at -12.
    expect(Math.max(...xs) - Math.min(...xs)).toBeGreaterThanOrEqual(22);
    expect(Math.max(...xs) - Math.min(...xs)).toBeLessThanOrEqual(26);
    expect(Math.max(...xs)).toBe(12);
    expect(Math.min(...xs)).toBe(-12);
  });

  it("puts splash rings and spray above the +32 landing in glint", () => {
    const { container } = renderFish();
    const splash = container.querySelector(".lake-splash")!;
    const landing = splash.parentElement!;
    expect(landing).toHaveAttribute("transform", "translate(32 0)");
    const rings = splash.querySelectorAll("ellipse");
    expect(rings.length).toBeGreaterThanOrEqual(2);
    rings.forEach(ring => {
      expect(ring).toHaveAttribute("cx", "0");
      expect(ring).toHaveAttribute("cy", "0");
      expect(ring).toHaveAttribute("stroke", GLINT);
      expect(ring).toHaveAttribute("fill", "none");
    });
    const widest = [...rings].reduce((a, b) =>
      Number(b.getAttribute("rx")) > Number(a.getAttribute("rx")) ? b : a);
    expect(Number(widest.getAttribute("rx")) * 2).toBeGreaterThanOrEqual(48);
    expect(Number(widest.getAttribute("rx")) * 2).toBeLessThanOrEqual(60);
    expect(Number(widest.getAttribute("ry")) * 2).toBeGreaterThanOrEqual(6);
    expect(Number(widest.getAttribute("ry")) * 2).toBeLessThanOrEqual(10);

    const spray = container.querySelector(".lake-spray")!;
    expect(spray.parentElement).toBe(landing);
    const drops = spray.querySelectorAll("circle");
    expect(drops).toHaveLength(3);
    drops.forEach(drop => {
      expect(drop).toHaveAttribute("fill", GLINT);
      expect(Number(drop.getAttribute("cy"))).toBeLessThan(0);
      expect(Number(drop.getAttribute("r"))).toBeLessThanOrEqual(1.5);
    });
  });

  it("keeps every first visit on a route with a 20-40s wait, both ways round", () => {
    const { container, rerender } = renderFish(0);
    const routes = new Set<string>();
    const directions = new Set<number>();
    for (let seed = 0; seed < 40; seed++) {
      rerender(<svg viewBox="0 0 1200 675"><LakeFish seed={seed} fill={FILL} glint={GLINT} /></svg>);
      const group = outer(container);
      const { x, direction } = expectRoute(group);
      routes.add(x < 600 ? "near" : "far");
      directions.add(direction);
      expect(waitMs(group)).toBeGreaterThanOrEqual(20_000);
      expect(waitMs(group)).toBeLessThanOrEqual(40_000);
      expect(group.style.getPropertyValue("--fish-wait")).toMatch(/^\d+ms$/);
    }
    expect(routes).toEqual(new Set(["near", "far"]));
    expect(directions).toEqual(new Set([-1, 1]));
  });

  it("is stable across rerenders with the same seed", () => {
    const { container, rerender } = renderFish(7);
    const group = outer(container);
    const transform = group.getAttribute("transform");
    const wait = group.style.getPropertyValue("--fish-wait");
    rerender(<svg viewBox="0 0 1200 675"><LakeFish seed={7} fill={FILL} glint={GLINT} /></svg>);
    rerender(<svg viewBox="0 0 1200 675"><LakeFish seed={7} fill={FILL} glint={GLINT} /></svg>);
    expect(outer(container)).toBe(group);
    expect(group.getAttribute("transform")).toBe(transform);
    expect(group.style.getPropertyValue("--fish-wait")).toBe(wait);
  });

  it("schedules the next visit only when the splash ring animation ends", () => {
    const { container } = renderFish(7);
    const first = outer(container);
    const splash = container.querySelector(".lake-splash")!;

    finish(splash, "fish-leap");
    expect(outer(container)).toBe(first);
    finish(container.querySelector(".lake-fish")!, "fish-ring");
    expect(outer(container)).toBe(first);

    // A ring event can also bubble from a child ellipse.
    finish(splash.querySelector("ellipse")!, "fish-ring");
    expect(first.isConnected).toBe(false);
    const second = outer(container);
    expectRoute(second);
    expect(waitMs(second)).toBeGreaterThanOrEqual(65_000);
    expect(waitMs(second)).toBeLessThanOrEqual(135_000);

    finish(container.querySelector(".lake-splash")!, "fish-ring");
    expect(second.isConnected).toBe(false);
    const third = outer(container);
    expectRoute(third);
    expect(waitMs(third)).toBeGreaterThanOrEqual(65_000);
    expect(waitMs(third)).toBeLessThanOrEqual(135_000);
  });
});
