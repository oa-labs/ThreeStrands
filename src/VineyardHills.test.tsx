import { cleanup, fireEvent, render } from "@testing-library/react";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { InboxLandscape } from "./InboxLandscape";

afterEach(cleanup);

const at = (hour: number, minute = 0) => new Date(2026, 10, 17, hour, minute);
const vineyard = (hour: number, minute = 0) => <InboxLandscape scene={8} now={at(hour, minute)} />;

function finish(element: Element, animationName: string) {
  const end = "AnimationEvent" in window ? "animationend" : "webkitAnimationEnd";
  fireEvent(element, Object.assign(new Event(end, { bubbles: true }), { animationName }));
}

function placement(balloon: SVGGElement) {
  const match = balloon.getAttribute("transform")!.match(/translate\((-?\d+) (-?\d+)\)/)!;
  return { x: Number(match[1]), y: Number(match[2]) };
}

describe("Vineyard Hills balloon", () => {
  it("flies immediately from the still placement, then varies direction, altitude, colour and delay clear of the centre", () => {
    const { container, rerender } = render(vineyard(12));
    const directions = new Set<boolean>();
    const altitudes = new Set<number>();
    const fills = new Set<string | null>();
    const waits = new Set<number>();

    for (let pass = 0; pass < 40; pass++) {
      const balloon = container.querySelector<SVGGElement>("[data-balloon]")!;
      const flight = container.querySelector<SVGGElement>(".vineyard-balloon")!;
      const { x, y } = placement(balloon);
      const drift = parseFloat(flight.style.getPropertyValue("--balloon-drift"));
      const wait = parseFloat(flight.style.getPropertyValue("--balloon-wait"));
      expect(drift).not.toBe(0);
      // The whole flight stays in the left sky, clear of the centred recap.
      expect(x).toBeGreaterThanOrEqual(40);
      expect(x + drift).toBeGreaterThanOrEqual(40);
      expect(x + drift).toBeLessThanOrEqual(400);
      if (pass === 0) {
        // Visible immediately at the still picture's placement and colours.
        expect(balloon.getAttribute("transform")).toBe("translate(304 278)");
        expect(wait).toBe(0);
        expect(drift).toBeLessThan(0);
        fills.add(balloon.querySelector(".landscape-upright path")?.getAttribute("fill") ?? null);
      } else {
        expect(wait).toBeGreaterThanOrEqual(20_000);
        expect(wait).toBeLessThanOrEqual(45_000);
        expect(y).toBeGreaterThanOrEqual(185);
        expect(y).toBeLessThanOrEqual(265);
        directions.add(drift < 0);
        altitudes.add(y);
        fills.add(balloon.querySelector(".landscape-upright path")?.getAttribute("fill") ?? null);
        waits.add(wait);
      }

      rerender(vineyard(12, pass + 1));
      expect(container.querySelector("[data-balloon]")).toBe(balloon);
      finish(flight.querySelector(".landscape-upright")!, "unrelated-animation");
      expect(container.querySelector("[data-balloon]")).toBe(balloon);

      finish(flight, "vineyard-balloon-drift");
      expect(balloon.isConnected).toBe(false);
    }

    expect(directions.size).toBe(2);
    expect(altitudes.size).toBeGreaterThan(1);
    expect(fills.size).toBeGreaterThan(1);
    expect(waits.size).toBeGreaterThan(1);
  });

  it("keeps the balloon to daylight only", () => {
    const { container, rerender } = render(vineyard(12));
    expect(container.querySelector("[data-balloon]")).not.toBeNull();
    for (const hour of [5, 19, 23]) {
      rerender(vineyard(hour));
      expect(container.querySelector("[data-balloon]"), `hour ${hour}`).toBeNull();
    }
    rerender(vineyard(12));
    expect(container.querySelector<SVGGElement>("[data-balloon]")!.getAttribute("transform")).toBe("translate(304 278)");
  });

  it("animates only with motion allowed, so reduced motion keeps the static placement", () => {
    const css = readFileSync(resolve(process.cwd(), "src/styles/landscapes/vineyard-hills.css"), "utf8");
    expect(css).toContain("--duration-vineyard-balloon: 20s");
    const media = css.indexOf("@media (prefers-reduced-motion: no-preference)");
    expect(media).toBeGreaterThanOrEqual(0);
    expect(css.indexOf(".vineyard-balloon")).toBeGreaterThan(media);
    expect(css).toContain("@keyframes vineyard-balloon-drift");
  });
});
