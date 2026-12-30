import { cleanup, fireEvent, render } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import { InboxLandscape } from "./InboxLandscape";

afterEach(cleanup);

const mesa = (hour: number, minute = 0) => <InboxLandscape scene={2} now={new Date(2026, 10, 18, hour, minute)} />;
function finish(element: Element, animationName: string) {
  const end = "AnimationEvent" in window ? "animationend" : "webkitAnimationEnd";
  fireEvent(element, Object.assign(new Event(end, { bubbles: true }), { animationName }));
}

it("thins out Mesa flights at twilight and clears the sky for meteors at night", () => {
  const { container, rerender } = render(mesa(17, 59));
  expect(container.querySelector(".vista-flock")).toBeTruthy();
  expect(container.querySelector(".vista-meteor, .vista-twinkle, .mesa-rabbit")).toBeNull();
  rerender(mesa(18));
  expect(container.querySelector(".vista-twinkle")).toBeTruthy();
  expect(container.querySelector(".vista-meteor")).toBeNull();
  const sizes = new Set<number>();
  for (let pass = 0; pass < 20; pass++) {
    const birds = container.querySelectorAll<SVGGElement>(".vista-flight");
    sizes.add(birds.length);
    if (pass) {
      const first = birds[0];
      if (!first) throw new Error("expected a bird");
      const gap = parseFloat(first.style.getPropertyValue("--takeoff"));
      expect(gap).toBeGreaterThanOrEqual(45_000);
      expect(gap).toBeLessThanOrEqual(90_000);
    }
    const last = birds[birds.length - 1];
    if (!last) throw new Error("expected a bird");
    finish(last, "vista-cross");
  }
  expect(sizes).toEqual(new Set([1, 2]));
  rerender(mesa(21));
  expect(container.querySelector(".vista-flock, .landscape-birds")).toBeNull();
  expect(container.querySelector(".vista-meteor")).toBeTruthy();
  rerender(mesa(5));
  expect(container.querySelector(".vista-meteor")).toBeNull();
  expect(container.querySelector(".vista-flock")).toBeTruthy();
  rerender(mesa(6));
  expect(container.querySelector(".vista-twinkle")).toBeNull();
});

it("keeps the twilight highlights in place as the Mesa sky fills in", () => {
  const { container, rerender } = render(mesa(19));
  const stars = (kind: string) => [...container.querySelectorAll(`[data-star="${kind}"]`)];
  const counts = () => ["dot", "round", "diamond", "sparkle"].map(kind => stars(kind).length);
  expect(counts()).toEqual([8, 3, 2, 1]);
  const early = stars("sparkle")[0];
  rerender(mesa(22));
  expect(stars("sparkle")[0]).toBe(early);
  expect(counts()).toEqual([20, 9, 5, 2]);
  for (const dot of stars("dot")) expect(dot.querySelector(".vista-twinkle")).toBeNull();
  for (const round of stars("round")) expect(round.querySelector(".vista-twinkle circle")).toBeTruthy();
  for (const diamond of stars("diamond")) expect(diamond.querySelectorAll("path")).toHaveLength(1);
  for (const sparkle of stars("sparkle")) expect(sparkle.querySelectorAll("path")).toHaveLength(2);
});

it("keeps most stars steady and preserves a pending meteor across minute updates", () => {
  const { container, rerender } = render(mesa(22));
  const stars = container.querySelectorAll<SVGGElement>(".vista-twinkle");
  expect(stars.length).toBeGreaterThan(1);
  expect(stars.length).toBeLessThan(container.querySelectorAll(".inbox-landscape-star").length / 2);
  expect(new Set([...stars].map(star => star.style.animationDuration)).size).toBe(stars.length);
  const routes = new Set<string | null>();
  const waits = new Set<number>();
  for (let i = 0; i < 12; i++) {
    const meteor = container.querySelector<SVGGElement>(".vista-meteor")!;
    const delay = parseFloat(meteor.style.animationDelay);
    expect(delay).toBeGreaterThanOrEqual(60);
    expect(delay).toBeLessThan(180);
    waits.add(delay);
    routes.add(meteor.parentElement!.getAttribute("transform"));
    rerender(mesa(22, i + 1));
    expect(container.querySelector(".vista-meteor")).toBe(meteor);
    finish(meteor, "vista-streak");
    expect(meteor.isConnected).toBe(false);
  }
  expect(waits.size).toBeGreaterThan(1);
  expect(routes.size).toBeGreaterThan(1);
});
