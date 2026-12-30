import { cleanup, fireEvent, render } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import { MesaBrush } from "./MesaBrush";

afterEach(() => cleanup());

const PLANTS = [
  "M367 564l-26 -38 29 24 -4 -47 14 45 23 -32 -13 40 36 -13 -26 23Z",
  "M783 578l-25 -23 26 11 3 -29 7 29 18 -17 -10 26Z",
];
// React uses the prefixed event in jsdom, which lacks AnimationEvent.
const end = "AnimationEvent" in window ? "animationend" : "webkitAnimationEnd";
const finish = (element: Element, animationName: string) =>
  fireEvent(element, Object.assign(new Event(end, { bubbles: true }), { animationName }));

function brushes(container: HTMLElement): SVGGElement[] {
  return [...container.querySelectorAll<SVGGElement>(".mesa-brush")];
}
const waitMs = (brush: SVGGElement) => parseFloat(brush.style.getPropertyValue("--gust-wait"));
const leanDeg = (brush: SVGGElement) => parseFloat(brush.style.getPropertyValue("--gust-lean"));
function at<T>(items: T[], index: number): T {
  const item = items[index];
  if (item === undefined) throw new Error(`expected item at index ${index}`);
  return item;
}

it("draws the two DesertScene spiky plants exactly, one path per brush", () => {
  const { container } = render(<svg viewBox="0 0 1200 675"><MesaBrush fill="rgb(1, 2, 3)" seed={7} night={false} /></svg>);
  const plants = brushes(container);
  expect(plants).toHaveLength(2);
  plants.forEach((brush, i) => {
    expect(brush.querySelectorAll("path")).toHaveLength(1);
    expect(brush.querySelector("path")).toHaveAttribute("d", PLANTS[i]);
    expect(brush.querySelector("path")).toHaveAttribute("fill", "rgb(1, 2, 3)");
  });
});

it("schedules staggered gusts in range, leaning one random way per gust", () => {
  const { container } = render(<svg viewBox="0 0 1200 675"><MesaBrush fill="red" seed={7} night={false} /></svg>);
  const signs = new Set<number>();
  for (let gust = 0; gust < 40; gust++) {
    const plants = brushes(container);
    expect(plants).toHaveLength(2);
    const ordered = [...plants].sort((a, b) => waitMs(a) - waitMs(b));
    const waits = ordered.map(waitMs);
    expect(at(waits, 0)).toBeGreaterThanOrEqual(30_000);
    expect(at(waits, 0)).toBeLessThanOrEqual(90_000);
    expect(at(waits, 1) - at(waits, 0)).toBeGreaterThanOrEqual(500);
    expect(at(waits, 1) - at(waits, 0)).toBeLessThanOrEqual(900);
    const leans = plants.map(leanDeg);
    const lean = at(leans, 0);
    expect(at(leans, 1)).toBe(lean);
    expect(Math.abs(lean)).toBeGreaterThanOrEqual(12);
    expect(Math.abs(lean)).toBeLessThanOrEqual(16);
    signs.add(Math.sign(lean));
    expect(at(ordered, 0)).toBe(at(plants, lean < 0 ? 0 : 1));
    finish(at(ordered, 1), "mesa-gust");
    expect(at(ordered, 1).isConnected).toBe(false);
  }
  expect(signs).toEqual(new Set([-1, 1]));
});

it("paces night gusts at 90-180s", () => {
  const { container } = render(<svg viewBox="0 0 1200 675"><MesaBrush fill="red" seed={7} night /></svg>);
  for (let gust = 0; gust < 10; gust++) {
    const plants = brushes(container);
    const ordered = [...plants].sort((a, b) => waitMs(a) - waitMs(b));
    const waits = ordered.map(waitMs);
    expect(at(waits, 0)).toBeGreaterThanOrEqual(90_000);
    expect(at(waits, 0)).toBeLessThanOrEqual(180_000);
    expect(at(waits, 1) - at(waits, 0)).toBeGreaterThanOrEqual(500);
    expect(at(waits, 1) - at(waits, 0)).toBeLessThanOrEqual(900);
    finish(at(ordered, 1), "mesa-gust");
  }
});

it("advances only on the last brush's mesa-gust ending", () => {
  const { container } = render(<svg viewBox="0 0 1200 675"><MesaBrush fill="red" seed={7} night={false} /></svg>);
  const [first, last] = brushes(container).sort((a, b) => waitMs(a) - waitMs(b));
  if (!first || !last) throw new Error("expected two brushes");
  finish(first, "mesa-gust");
  expect(first.isConnected).toBe(true);
  finish(last, "vista-flap");
  expect(last.isConnected).toBe(true);
  finish(last, "mesa-gust");
  expect(last.isConnected).toBe(false);
  expect(brushes(container)).toHaveLength(2);
});
