import { cleanup, fireEvent, render } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { InboxLandscape } from "./InboxLandscape";

afterEach(cleanup);

const at = (hour: number, minute = 0) => new Date(2026, 10, 18, hour, minute);
const prairie = (hour: number, minute = 0) => <InboxLandscape scene={5} now={at(hour, minute)} />;

function finish(element: Element, animationName: string) {
  const end = "AnimationEvent" in window ? "animationend" : "webkitAnimationEnd";
  fireEvent(element, Object.assign(new Event(end, { bubbles: true }), { animationName }));
}

describe("Prairie Barn", () => {
  it("spins the windmill, staggers grass gusts, flies birds and schedules a weather front in daylight", () => {
    const { container } = render(prairie(12));
    const wheel = container.querySelector<SVGGElement>(".prairie-wheel")!;
    expect(wheel.style.getPropertyValue("--windmill-duration")).toBe("11s");
    expect(wheel.querySelectorAll("path")).toHaveLength(12);

    const grass = [...container.querySelectorAll<SVGGElement>(".prairie-grass")];
    expect(grass).toHaveLength(13);
    const firstGrass = grass[0];
    expect(firstGrass).toBeDefined();
    if (!firstGrass) throw new Error("expected grass stalk");
    const lean = parseFloat(firstGrass.style.getPropertyValue("--grass-lean"));
    const xs = grass.map(stalk => {
      const match = stalk.parentElement!.getAttribute("transform")!.match(/translate\(([-\d.]+)/);
      const x = match?.[1];
      if (x === undefined) throw new Error("expected grass transform");
      return parseFloat(x);
    });
    const ordered = xs.map((x, i) => {
      const stalk = grass[i];
      if (!stalk) throw new Error("expected grass stalk");
      return { x, wait: parseFloat(stalk.style.getPropertyValue("--grass-wait")) };
    }).sort((a, b) => (lean < 0 ? a.x - b.x : b.x - a.x));
    for (let i = 1; i < ordered.length; i++) {
      const current = ordered[i];
      const previous = ordered[i - 1];
      if (!current || !previous) throw new Error("expected ordered grass stalks");
      expect(current.wait).toBeGreaterThanOrEqual(previous.wait);
    }

    const birds = container.querySelectorAll(".vista-flight");
    expect(birds.length).toBeGreaterThanOrEqual(1);
    expect(birds.length).toBeLessThanOrEqual(5);

    const front = container.querySelector<SVGGElement>(".prairie-front")!;
    const frontWait = parseFloat(front.style.getPropertyValue("--front-wait"));
    expect(frontWait).toBeGreaterThanOrEqual(35_000);
    expect(frontWait).toBeLessThanOrEqual(65_000);

    expect(container.querySelector(".vista-twinkle")).toBeNull();
  });

  it("transitions across dusk, night, dawn and morning while preserving twilight stars", () => {
    const { container, rerender } = render(prairie(17, 59));
    expect(container.querySelector(".vista-twinkle")).toBeNull();
    expect(container.querySelector(".vista-flock")).not.toBeNull();
    expect(container.querySelector<SVGGElement>(".prairie-wheel")!.style.getPropertyValue("--windmill-duration")).toBe("11s");

    rerender(prairie(18));
    expect(container.querySelectorAll(".inbox-landscape-star")).toHaveLength(14);
    expect(container.querySelectorAll(".vista-twinkle")).toHaveLength(6);
    expect(container.querySelector<SVGGElement>(".prairie-wheel")!.style.getPropertyValue("--windmill-duration")).toBe("11s");
    const duskBirds = container.querySelectorAll(".vista-flight");
    expect(duskBirds.length).toBeGreaterThanOrEqual(1);
    expect(duskBirds.length).toBeLessThanOrEqual(2);
    expect(container.querySelector(".prairie-front")).not.toBeNull();

    const earlySparkle = container.querySelector('[data-star="sparkle"]');
    expect(earlySparkle).not.toBeNull();

    rerender(prairie(21));
    expect(container.querySelectorAll(".inbox-landscape-star")).toHaveLength(36);
    expect(container.querySelectorAll(".vista-twinkle")).toHaveLength(16);
    expect(container.querySelector('[data-star="sparkle"]')).toBe(earlySparkle);
    expect(container.querySelector<SVGGElement>(".prairie-wheel")!.style.getPropertyValue("--windmill-duration")).toBe("16s");
    expect(container.querySelectorAll(".prairie-grass")).toHaveLength(13);
    expect(container.querySelector(".prairie-front")).not.toBeNull();
    expect(container.querySelector(".vista-flock, .landscape-birds")).toBeNull();

    rerender(prairie(5));
    expect(container.querySelector<SVGGElement>(".prairie-wheel")!.style.getPropertyValue("--windmill-duration")).toBe("11s");
    expect(container.querySelector(".vista-flock")).not.toBeNull();

    rerender(prairie(6));
    expect(container.querySelector(".vista-twinkle")).toBeNull();
    expect(container.querySelector(".vista-flock")).not.toBeNull();
  });

  it("recurs grass gusts from the downwind stalk and respects quiet waits across phases", () => {
    for (const [hour, laterMin, laterMax] of [[12, 16_000, 34_000], [22, 28_000, 56_000]] as const) {
      const { container, rerender, unmount } = render(prairie(hour));
      const directions = new Set<boolean>();
      for (let pass = 0; pass < 10; pass++) {
        const grass = [...container.querySelectorAll<SVGGElement>(".prairie-grass")];
        const firstGrass = grass[0];
        if (!firstGrass) throw new Error("expected grass stalk");
        const lean = parseFloat(firstGrass.style.getPropertyValue("--grass-lean"));
        const stalks = grass.slice(3);
        const upwind = lean < 0 ? stalks[0] : stalks[stalks.length - 1];
        const downwind = lean < 0 ? stalks[stalks.length - 1] : stalks[0];
        if (!upwind || !downwind) throw new Error("expected upwind and downwind stalks");
        const lead = parseFloat(upwind.style.getPropertyValue("--grass-wait"));
        expect(lead).toBeGreaterThanOrEqual(pass === 0 ? 2000 : laterMin);
        expect(lead).toBeLessThanOrEqual(pass === 0 ? 4500 : laterMax);
        directions.add(lean < 0);

        rerender(prairie(hour, pass + 1));
        expect(container.querySelectorAll(".prairie-grass")[0]).toBe(grass[0]);
        finish(upwind, "prairie-gust");
        expect(container.querySelectorAll(".prairie-grass")[0]).toBe(grass[0]);
        finish(downwind, "unrelated-animation");
        expect(container.querySelectorAll(".prairie-grass")[0]).toBe(grass[0]);

        finish(downwind, "prairie-gust");
        expect(downwind.isConnected).toBe(false);
      }
      expect(directions.size).toBe(2);
      unmount();
    }
  });

  it("recurs the distant weather front only on pass end and preserves pending encounters", () => {
    const { container, rerender } = render(prairie(12));
    const positions = new Set<string | null>();
    const flock = container.querySelector(".vista-flock");

    for (let pass = 0; pass < 10; pass++) {
      const front = container.querySelector<SVGGElement>(".prairie-front")!;
      const group = front.parentElement!;
      const wait = parseFloat(front.style.getPropertyValue("--front-wait"));
      expect(wait).toBeGreaterThanOrEqual(pass === 0 ? 35_000 : 110_000);
      expect(wait).toBeLessThanOrEqual(pass === 0 ? 65_000 : 210_000);
      positions.add(group.getAttribute("transform"));

      rerender(prairie(12, pass + 1));
      expect(container.querySelector(".prairie-front")).toBe(front);
      expect(container.querySelector(".vista-flock")).toBe(flock);

      finish(front.querySelector(".prairie-rain")!, "prairie-rain-drift");
      expect(container.querySelector(".prairie-front")).toBe(front);
      finish(front.querySelector(".prairie-lightning")!, "prairie-lightning-flash");
      expect(container.querySelector(".prairie-front")).toBe(front);
      finish(front, "unrelated-animation");
      expect(container.querySelector(".prairie-front")).toBe(front);

      finish(front, "prairie-front-pass");
      expect(front.isConnected).toBe(false);
    }

    expect(positions.size).toBeGreaterThan(1);
  });

  it("varies initial gust, flock and weather front timing between visits", () => {
    const gusts = new Set<string>();
    const flocks = new Set<string>();
    const fronts = new Set<string>();
    for (let i = 0; i < 8; i++) {
      const { container, unmount } = render(
        <InboxLandscape scene={5} now={new Date(2026, 10, 18, 12, i * 7, i * 13)} />,
      );
      gusts.add(container.querySelector<SVGGElement>(".prairie-grass")!.style.getPropertyValue("--grass-wait"));
      flocks.add(container.querySelector<SVGGElement>(".vista-flight")!.style.getPropertyValue("--takeoff"));
      fronts.add(container.querySelector<SVGGElement>(".prairie-front")!.style.getPropertyValue("--front-wait"));
      unmount();
    }
    expect(gusts.size).toBeGreaterThan(1);
    expect(flocks.size).toBeGreaterThan(1);
    expect(fronts.size).toBeGreaterThan(1);
  });
});
