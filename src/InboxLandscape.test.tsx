import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { readdirSync, readFileSync } from "node:fs";
import { resolve } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { skyPhase } from "./backdropPreference";
import { INBOX_LANDSCAPE_SCENES, InboxLandscape } from "./InboxLandscape";

afterEach(() => { cleanup(); });

const at = (hours: number, minutes = 0) => new Date(2026, 10, 17, hours, minutes);
const svg = () => document.querySelector("svg.inbox-landscape") as SVGSVGElement;
const detail = () => svg().querySelector("[data-detail]")?.getAttribute("data-detail");

const SCENE_DETAILS = [
  "alpine-peaks",
  "lighthouse",
  "desert-mesa",
  "pine-forest",
  "lake-canoe",
  "prairie-barn",
  "canyon-river",
  "snowy-village",
  "vineyard-hills",
  "waterfall",
];

describe("InboxLandscape", () => {
  it("renders one decorative SVG that fills its parent and stays out of the accessibility tree", () => {
    render(<InboxLandscape scene={0} now={at(12)} />);
    const art = svg();
    expect(art).not.toBeNull();
    expect(art.getAttribute("width")).toBe("100%");
    expect(art.getAttribute("height")).toBe("100%");
    expect(art.getAttribute("aria-hidden")).toBe("true");
    expect(art.getAttribute("focusable")).toBe("false");
    expect(art.getAttribute("viewBox")).toBe("0 0 1200 675");
    expect(art.getAttribute("preserveAspectRatio")).toBe("xMidYMid slice");
    expect(document.querySelectorAll("svg.inbox-landscape")).toHaveLength(1);
    expect(screen.queryByRole("img")).toBeNull();
    expect(art.querySelector("a, button, input, select, textarea, [tabindex]")).toBeNull();
    expect(art.querySelector("animate, animateTransform, animateMotion")).toBeNull();
  });

  it("draws ten distinct scenes, one signature landmark each", () => {
    expect(INBOX_LANDSCAPE_SCENES.map(entry => entry.id)).toEqual(SCENE_DETAILS);
    const seen = new Set<string>();
    const drawings = new Set<string>();
    for (let scene = 0; scene < INBOX_LANDSCAPE_SCENES.length; scene += 1) {
      const entry = INBOX_LANDSCAPE_SCENES[scene];
      if (!entry) throw new Error(`expected landscape scene ${scene}`);
      const { unmount } = render(<InboxLandscape scene={scene} now={at(12)} />);
      expect(svg().getAttribute("data-scene")).toBe(String(scene));
      expect(detail(), `scene ${scene}`).toBe(SCENE_DETAILS[scene]);
      if (!entry.flock) expect(svg().querySelector(".vista-flock")).toBeNull();
      for (const other of INBOX_LANDSCAPE_SCENES) {
        if (other.id !== entry.id && other.sceneSelectors?.length) {
          expect(svg().querySelector(other.sceneSelectors.join(", "))).toBeNull();
        }
      }
      seen.add(detail() ?? "");
      drawings.add(svg().innerHTML);
      unmount();
    }
    expect(seen.size).toBe(10);
    expect(drawings.size).toBe(10);
  });

  it("resolves each scene’s pigment and local paint references in every phase", () => {
    const theme = readFileSync(resolve(process.cwd(), "src/themeColors.css"), "utf8");
    const tokens = new Set([...theme.matchAll(/(--landscape-[a-z-]+):/g)].map(match => match[1]));
    const used = new Set<string>();
    for (const hour of [12, 19, 23]) {
      const palettes = new Set<string>();
      for (let scene = 0; scene < INBOX_LANDSCAPE_SCENES.length; scene++) {
        const entry = INBOX_LANDSCAPE_SCENES[scene];
        if (!entry) throw new Error(`expected landscape scene ${scene}`);
        const { unmount } = render(<InboxLandscape scene={scene} now={at(hour)} />);
        const art = svg();
        if (!entry.meteor) expect(art.querySelector(".vista-meteor")).toBeNull();
        if (!entry.twinkle) expect(art.querySelector(".vista-twinkle")).toBeNull();
        for (const other of INBOX_LANDSCAPE_SCENES) {
          if (other.id !== entry.id && other.sceneSelectors?.length) {
            expect(art.querySelector(other.sceneSelectors.join(", "))).toBeNull();
          }
        }
        expect(art.querySelector("animate, animateTransform, animateMotion")).toBeNull();
        const pigments = new Set([...art.innerHTML.matchAll(/var\((--landscape-[a-z-]+)\)/g)].map(match => {
          const pigment = match[1];
          if (!pigment) throw new Error("expected a landscape pigment");
          return pigment;
        }));
        for (const pigment of pigments) used.add(pigment);
        palettes.add([...pigments].sort().join());
        const ids = new Set([...art.querySelectorAll("[id]")].map(node => node.id));
        for (const match of art.innerHTML.matchAll(/url\(#([^)]+)\)/g)) {
          const ref = match[1];
          if (!ref) throw new Error("expected a paint reference");
          expect(ids.has(ref)).toBe(true);
        }
        if (hour === 23) expect(art.querySelector(".landscape-birds"), `scene ${scene} night birds`).toBeNull();
        unmount();
      }
      expect(palettes.size).toBe(SCENE_DETAILS.length);
    }
    expect([...used].filter(name => !tokens.has(name))).toEqual([]);
  });

  it("preserves the canoe and pending fish across clock updates and quiets the lake at night", () => {
    const { rerender } = render(<InboxLandscape scene={4} now={at(12)} />);
    const canoe = svg().querySelector(".lake-canoe")!;
    const fish = svg().querySelector(".lake-fish")!.parentElement!;
    const route = fish.getAttribute("transform");
    const wait = fish.style.getPropertyValue("--fish-wait");
    expect(canoe.querySelector(".lake-paddle")).toBeTruthy();
    expect(svg().querySelector(".vista-flock")).toBeTruthy();
    expect(svg().querySelector(".vista-twinkle, .vista-meteor")).toBeNull();
    for (const time of [at(12, 1), at(19)]) {
      rerender(<InboxLandscape scene={4} now={time} />);
      expect(svg().querySelector(".lake-fish")!.parentElement).toBe(fish);
      expect(fish.getAttribute("transform")).toBe(route);
      expect(fish.style.getPropertyValue("--fish-wait")).toBe(wait);
    }
    expect(svg().querySelector(".vista-flock")).toBeTruthy();
    expect(svg().querySelector(".vista-twinkle")).toBeTruthy();
    expect(svg().querySelector(".vista-meteor")).toBeNull();
    rerender(<InboxLandscape scene={4} now={at(23)} />);
    expect(svg().querySelector(".lake-canoe")).toBe(canoe);
    expect(svg().querySelector(".lake-fish, .vista-flock, .landscape-birds")).toBeNull();
    expect(svg().querySelectorAll(".vista-meteor")).toHaveLength(2);
  });

  it("wraps out-of-range scenes onto the ten, truncating fractions", () => {
    const { rerender } = render(<InboxLandscape scene={10} now={at(12)} />);
    expect(detail()).toBe("alpine-peaks");
    expect(svg().getAttribute("data-scene")).toBe("0");
    rerender(<InboxLandscape scene={-1} now={at(12)} />);
    expect(detail()).toBe("waterfall");
    rerender(<InboxLandscape scene={13} now={at(12)} />);
    expect(detail()).toBe("pine-forest");
    rerender(<InboxLandscape scene={2.9} now={at(12)} />);
    expect(detail()).toBe("desert-mesa");
    rerender(<InboxLandscape scene={Number.NaN} now={at(12)} />);
    expect(detail()).toBe("alpine-peaks");
  });

  it("follows skyPhase across the whole clock", () => {
    const { rerender } = render(<InboxLandscape scene={4} now={at(4, 59)} />);
    const times: Array<[Date, string]> = [[at(4, 59), "night"], [at(5), "dusk"], [at(6), "day"], [at(12), "day"], [at(18), "dusk"], [at(20, 59), "dusk"], [at(21), "night"], [at(0), "night"]];
    for (const [time, phase] of times) {
      rerender(<InboxLandscape scene={4} now={time} />);
      expect(svg().getAttribute("data-phase"), phase).toBe(phase);
      expect(skyPhase(time)).toBe(phase);
    }
  });

  it("draws the sun by day, a low moon at dusk, and a crescent at night, with stars only after dark", () => {
    const { rerender } = render(<InboxLandscape scene={0} now={at(12)} />);
    expect(svg().querySelector('[data-orb="sun"]')).not.toBeNull();
    expect(svg().querySelector('[data-orb="moon"]')).toBeNull();
    expect(svg().querySelectorAll(".inbox-landscape-star")).toHaveLength(0);

    rerender(<InboxLandscape scene={0} now={at(19, 30)} />);
    expect(svg().querySelector('[data-orb="moon"]')).not.toBeNull();
    expect(svg().querySelector('[data-orb="sun"]')).toBeNull();
    const duskStars = svg().querySelectorAll(".inbox-landscape-star").length;
    expect(duskStars).toBeGreaterThanOrEqual(10);

    rerender(<InboxLandscape scene={0} now={at(23)} />);
    expect(svg().querySelector('[data-orb="moon"]')).not.toBeNull();
    expect(svg().querySelectorAll(".inbox-landscape-star").length).toBeGreaterThan(duskStars);
    // The crescent is cut by a clip unique to this render, never a dark disc.
    const clipIds = [...svg().querySelectorAll("clipPath")].map((node) => node.id);
    expect(clipIds).toHaveLength(1);
    expect(clipIds[0]).not.toBe("");
  });

  it("raises the sun from morning to noon and keeps star places fixed within a phase", () => {
    const { rerender } = render(<InboxLandscape scene={2} now={at(8)} />);
    const sunCy = () => Number(svg().querySelector('[data-orb="sun"] circle[r="34"]')!.getAttribute("cy"));
    const morning = sunCy();
    rerender(<InboxLandscape scene={2} now={at(12)} />);
    expect(sunCy()).toBeLessThan(morning);

    rerender(<InboxLandscape scene={2} now={at(23)} />);
    const places = () => [...svg().querySelectorAll(".inbox-landscape-star")].map(star => star.getAttribute("transform"));
    const first = places();
    rerender(<InboxLandscape scene={2} now={at(2)} />);
    expect(places()).toEqual(first);
    expect(new Set(first).size).toBe(36);
  });

  it("varies Mesa flights and gusts between visits and keeps them stable across clock updates", () => {
    const routes = new Set<string | null>();
    const takeoffs = new Set<string>();
    const gusts = new Set<string>();
    for (let i = 0; i < 8; i++) {
      const now = at(9 + i);
      const { rerender, unmount } = render(<InboxLandscape scene={2} now={now} />);
      const flock = svg().querySelector(".vista-flock")!;
      const brush = svg().querySelector<SVGGElement>(".mesa-brush")!;
      const route = flock.getAttribute("transform");
      routes.add(route);
      takeoffs.add(flock.querySelector<SVGGElement>(".vista-flight")!.style.getPropertyValue("--takeoff"));
      gusts.add(brush.style.getPropertyValue("--gust-wait"));
      rerender(<InboxLandscape scene={2} now={new Date(now.getTime() + 60_000)} />);
      expect(svg().querySelector(".vista-flock")).toBe(flock);
      expect(flock.getAttribute("transform")).toBe(route);
      expect(svg().querySelector(".mesa-brush")).toBe(brush);
      unmount();
    }
    expect(routes.size).toBeGreaterThan(1);
    expect(takeoffs.size).toBeGreaterThan(1);
    expect(gusts.size).toBeGreaterThan(1);
  });

  it("waits for the last bird, then varies flock size, formation, pace and direction", () => {
    render(<InboxLandscape scene={2} now={new Date("2026-11-18T17:00:00Z")} />);
    // React uses the prefixed event in jsdom, which lacks AnimationEvent.
    const end = "AnimationEvent" in window ? "animationend" : "webkitAnimationEnd";
    const finish = (element: Element, animationName: string) =>
      fireEvent(element, Object.assign(new Event(end, { bubbles: true }), { animationName }));
    const sizes = new Map<number, number>();
    const directions = new Set<boolean>();
    const durations = new Set<number>();
    const brush = svg().querySelector(".mesa-brush");
    let trailing = false;
    for (let pass = 0; pass < 80; pass++) {
      const flock = svg().querySelector<SVGGElement>(".vista-flock")!;
      const birds = [...flock.querySelectorAll<SVGGElement>(".vista-flight")];
      sizes.set(birds.length, (sizes.get(birds.length) ?? 0) + 1);
      directions.add(flock.getAttribute("transform")!.includes("scale(-1"));
      const duration = parseFloat(flock.style.getPropertyValue("--duration-vista-flight"));
      durations.add(duration);
      const delays = birds.map(bird => parseFloat(bird.style.getPropertyValue("--takeoff")));
      const firstDelay = delays[0];
      if (firstDelay === undefined) throw new Error("expected a bird delay");
      expect(firstDelay).toBeGreaterThanOrEqual(pass ? 20_000 : 2000);
      expect(firstDelay).toBeLessThanOrEqual(pass ? 45_000 : 5000);
      expect(duration).toBeGreaterThanOrEqual(12_000);
      expect(duration + delays.at(-1)! - firstDelay).toBeLessThanOrEqual(22_000);
      trailing ||= birds.length > 1 && delays.at(-1)! - delays.at(-2)! > 1500;
      finish(flock.querySelector(".vista-wings")!, "vista-flap");
      const firstBird = birds[0];
      if (!firstBird) throw new Error("expected a bird");
      if (birds.length > 1) finish(firstBird, "vista-cross");
      expect(flock.isConnected).toBe(true);
      finish(birds.at(-1)!, "vista-cross");
      expect(flock.isConnected).toBe(false);
    }
    expect([...sizes.keys()].sort()).toEqual([1, 2, 3, 4, 5]);
    expect(sizes.get(2)).toBe(Math.max(...sizes.values()));
    expect(directions.size).toBe(2);
    expect(durations.size).toBeGreaterThan(1);
    expect(trailing).toBe(true);
    expect(svg().querySelector(".mesa-brush")).toBe(brush);
  });

  it("keeps the whale on its own clock and trades gulls and whales for the night watch", () => {
    const coast = (hour: number, minute = 0) => <InboxLandscape scene={1} now={at(hour, minute)} />;
    const { rerender } = render(coast(12));
    const end = "AnimationEvent" in window ? "animationend" : "webkitAnimationEnd";
    const finish = (target: Element, animationName: string) =>
      fireEvent(target, Object.assign(new Event(end, { bubbles: true }), { animationName }));
    const flock = svg().querySelector(".vista-flock")!;
    const routes = new Set<string | null>();
    const delays = new Set<number>();
    for (let pass = 0; pass < 12; pass++) {
      const whale = svg().querySelector(".coast-whale")!;
      const route = whale.parentElement!;
      const wait = parseFloat(route.style.getPropertyValue("--whale-wait"));
      expect(wait).toBeGreaterThanOrEqual(pass ? 105 : 35);
      expect(wait).toBeLessThanOrEqual(pass ? 210 : 65);
      routes.add(route.getAttribute("transform"));
      delays.add(wait);
      rerender(coast(12, pass + 1));
      finish(whale.querySelector(".coast-spout")!, "whale-breath");
      expect(svg().querySelector(".coast-whale")).toBe(whale);
      finish(whale, "whale-surface");
      expect(whale.isConnected).toBe(false);
      expect(svg().querySelector(".vista-flock")).toBe(flock);
    }
    expect(routes.size).toBeGreaterThan(1);
    expect(delays.size).toBeGreaterThan(1);
    rerender(coast(19));
    expect(svg().querySelectorAll(".vista-flight").length).toBeGreaterThan(0);
    expect(svg().querySelectorAll(".vista-flight").length).toBeLessThanOrEqual(2);
    expect(svg().querySelector(".vista-twinkle")).toBeTruthy();
    expect(svg().querySelector(".coast-whale")).toBeTruthy();
    rerender(coast(22));
    expect(svg().querySelector(".coast-whale, .vista-flock, .landscape-birds")).toBeNull();
    expect(svg().querySelectorAll(".coast-wave")).toHaveLength(3);
    expect(svg().querySelectorAll(".vista-twinkle")).toHaveLength(16);
    rerender(coast(6));
    expect(svg().querySelector(".vista-flock")).toBeTruthy();
    expect(svg().querySelector(".vista-twinkle, [data-beam]")).toBeNull();
  });

  it("lights the lighthouse beam and cabin windows only after dark, and the waterfall rainbow only by day", () => {
    const { rerender } = render(<InboxLandscape scene={1} now={at(12)} />);
    expect(svg().querySelector("[data-beam]")).toBeNull();
    rerender(<InboxLandscape scene={1} now={at(22)} />);
    expect(svg().querySelector("[data-beam]")).not.toBeNull();
    rerender(<InboxLandscape scene={1} now={at(19)} />);
    expect(svg().querySelector("[data-beam]")).not.toBeNull();

    rerender(<InboxLandscape scene={9} now={at(12)} />);
    expect(svg().querySelector("[data-rainbow]")).not.toBeNull();
    rerender(<InboxLandscape scene={9} now={at(22)} />);
    expect(svg().querySelector("[data-rainbow]")).toBeNull();
  });

  it("trades the vineyard balloon for evening lights and the forest flowers for fireflies", () => {
    const { rerender } = render(<InboxLandscape scene={8} now={at(12)} />);
    expect(svg().querySelector("[data-balloon]")).not.toBeNull();
    for (const hour of [19, 23]) {
      rerender(<InboxLandscape scene={8} now={at(hour)} />);
      expect(svg().querySelector("[data-balloon]")).toBeNull();
      rerender(<InboxLandscape scene={3} now={at(hour)} />);
      expect(svg().querySelector("[data-fireflies]")).not.toBeNull();
    }
    rerender(<InboxLandscape scene={3} now={at(12)} />);
    expect(svg().querySelector("[data-fireflies]")).toBeNull();
  });

  it("changes with the scene and the hour, and draws identical art for identical inputs", () => {
    const { rerender } = render(<InboxLandscape scene={3} now={at(12)} />);
    const dayForest = svg().innerHTML;
    rerender(<InboxLandscape scene={3} now={at(12)} />);
    expect(svg().innerHTML).toBe(dayForest);
    rerender(<InboxLandscape scene={4} now={at(12)} />);
    expect(svg().innerHTML).not.toBe(dayForest);
    rerender(<InboxLandscape scene={3} now={at(22)} />);
    expect(svg().innerHTML).not.toBe(dayForest);
  });

  it("draws only from theme tokens, never a literal color", () => {
    const landscapeFiles = readdirSync(resolve(process.cwd(), "src/landscapes"))
      .filter(name => name.endsWith(".tsx"))
      .map(name => `src/landscapes/${name}`);
    const files = ["src/InboxLandscape.tsx", "src/MesaBrush.tsx", "src/LakeFish.tsx", ...landscapeFiles];
    for (const file of files) {
      const source = readFileSync(resolve(process.cwd(), file), "utf8");
      expect(source, file).not.toMatch(/#[0-9a-f]{3,8}\b|\brgba?\(|\bhsla?\(/i);
    }
    const entry = readFileSync(resolve(process.cwd(), "src/InboxLandscape.tsx"), "utf8");
    expect(entry).toContain("skyPhase(now)");
    expect(entry).toContain('width="100%"');
    expect(entry).toContain('height="100%"');
    expect(entry).toContain('aria-hidden="true"');
  });
});
