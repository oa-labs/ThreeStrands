import { cleanup, fireEvent, render } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { InboxLandscape } from "./InboxLandscape";

afterEach(cleanup);

const at = (hour: number, minute = 0) => new Date(2026, 10, 18, hour, minute);
const village = (hour: number, minute = 0) => <InboxLandscape scene={7} now={at(hour, minute)} />;

function finish(element: Element, animationName: string) {
  const end = "AnimationEvent" in window ? "animationend" : "webkitAnimationEnd";
  fireEvent(element, Object.assign(new Event(end, { bubbles: true }), { animationName }));
}

describe("Snowy Village", () => {
  it("falls snow and rises chimney smoke in daylight without lights, stars or meteors", () => {
    const { container } = render(village(12));
    const snowLayers = [...container.querySelectorAll<SVGGElement>(".village-snow")];
    expect(snowLayers).toHaveLength(4);
    expect(container.querySelectorAll(".village-snow circle")).toHaveLength(42);
    expect(new Set(snowLayers.map(layer => layer.style.getPropertyValue("--snow-duration"))).size).toBe(4);
    expect(new Set(snowLayers.map(layer => layer.style.animationDelay)).size).toBe(4);

    expect(container.querySelectorAll(".village-smoke-static")).toHaveLength(3);
    const puffs = [...container.querySelectorAll<SVGGElement>(".village-smoke")];
    expect(puffs).toHaveLength(9);
    expect(new Set(puffs.map(puff => puff.style.getPropertyValue("--smoke-duration"))).size).toBe(3);

    expect(container.querySelector(".vista-twinkle, .vista-meteor, .village-window-steady, .village-window-lit")).toBeNull();
  });

  it("transitions across dusk, night, dawn and morning while preserving twilight stars", () => {
    const { container, rerender } = render(village(17, 59));
    expect(container.querySelector(".vista-twinkle, .vista-meteor, .village-window-glow")).toBeNull();

    rerender(village(18));
    expect(container.querySelectorAll(".inbox-landscape-star")).toHaveLength(14);
    expect(container.querySelectorAll(".vista-twinkle")).toHaveLength(6);
    expect(container.querySelectorAll(".village-window-steady")).toHaveLength(2);
    expect(container.querySelectorAll(".village-window-lit")).toHaveLength(4);
    expect(container.querySelectorAll(".village-window-glow")).toHaveLength(1);
    expect(container.querySelector(".vista-meteor")).toBeNull();

    const earlySparkle = container.querySelector('[data-star="sparkle"]');
    expect(earlySparkle).not.toBeNull();

    rerender(village(21));
    expect(container.querySelectorAll(".inbox-landscape-star")).toHaveLength(36);
    expect(container.querySelectorAll(".vista-twinkle")).toHaveLength(16);
    expect(container.querySelector('[data-star="sparkle"]')).toBe(earlySparkle);
    expect(container.querySelectorAll(".village-window-steady")).toHaveLength(3);
    expect(container.querySelectorAll(".village-window-lit")).toHaveLength(3);
    expect(container.querySelectorAll(".village-window-glow")).toHaveLength(1);
    expect(container.querySelector(".vista-meteor")).not.toBeNull();

    rerender(village(5));
    expect(container.querySelector(".vista-meteor")).toBeNull();
    expect(container.querySelectorAll(".village-window-steady")).toHaveLength(2);
    expect(container.querySelectorAll(".village-window-lit")).toHaveLength(4);
    expect(container.querySelectorAll(".village-window-glow")).toHaveLength(1);

    rerender(village(6));
    expect(container.querySelector(".vista-twinkle, .vista-meteor, .village-window-steady, .village-window-lit")).toBeNull();
  });

  it("cycles cabin windows with quiet waits and preserves pending events across minute updates", () => {
    for (const [hour, firstMin, firstMax, laterMin, laterMax] of [
      [19, 3000, 6000, 8000, 18_000],
      [22, 5000, 10_000, 14_000, 28_000],
    ] as const) {
      const { container, rerender, unmount } = render(village(hour));
      let previousWindow: string | null = null;
      const seenWindows = new Set<string>();
      const waits = new Set<number>();

      for (let pass = 0; pass < 10; pass++) {
        const glow = container.querySelector<SVGGElement>(".village-window-glow")!;
        const id = glow.getAttribute("data-window")!;
        const wait = parseFloat(glow.style.getPropertyValue("--lamp-wait"));
        expect(id).not.toBe(previousWindow);
        expect(wait).toBeGreaterThanOrEqual(pass === 0 ? firstMin : laterMin);
        expect(wait).toBeLessThanOrEqual(pass === 0 ? firstMax : laterMax);
        seenWindows.add(id);
        waits.add(wait);

        rerender(village(hour, pass + 1));
        expect(container.querySelector(".village-window-glow")).toBe(glow);
        finish(glow, "unrelated-animation");
        expect(container.querySelector(".village-window-glow")).toBe(glow);

        finish(glow, "village-lamp");
        expect(glow.isConnected).toBe(false);
        previousWindow = id;
      }

      expect(seenWindows.size).toBeGreaterThan(1);
      expect(waits.size).toBeGreaterThan(1);
      unmount();
    }
  });

  it("keeps a pending shooting star across minute updates and varies its next route and wait", () => {
    const { container, rerender } = render(village(22));
    const routes = new Set<string | null>();
    const waits = new Set<number>();

    for (let pass = 0; pass < 12; pass++) {
      const meteor = container.querySelector<SVGGElement>(".vista-meteor")!;
      const delay = parseFloat(meteor.style.animationDelay);
      expect(delay).toBeGreaterThanOrEqual(60);
      expect(delay).toBeLessThan(180);
      waits.add(delay);
      routes.add(meteor.parentElement!.getAttribute("transform"));

      rerender(village(22, pass + 1));
      expect(container.querySelector(".vista-meteor")).toBe(meteor);
      finish(meteor, "unrelated-animation");
      expect(container.querySelector(".vista-meteor")).toBe(meteor);

      finish(meteor, "vista-streak");
      expect(meteor.isConnected).toBe(false);
    }

    expect(waits.size).toBeGreaterThan(1);
    expect(routes.size).toBeGreaterThan(1);
  });

  it("varies initial window choice and timing between visits", () => {
    const starts = new Set<string>();
    const waits = new Set<string>();
    for (let i = 0; i < 8; i++) {
      const { container, unmount } = render(
        <InboxLandscape scene={7} now={new Date(2026, 10, 18, 22, i * 7, i * 13)} />,
      );
      const glow = container.querySelector<SVGGElement>(".village-window-glow")!;
      starts.add(glow.getAttribute("data-window")!);
      waits.add(glow.style.getPropertyValue("--lamp-wait"));
      unmount();
    }
    expect(starts.size).toBeGreaterThan(1);
    expect(waits.size).toBeGreaterThan(1);
  });
});
