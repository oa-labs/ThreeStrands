import { expect, test } from "@playwright/test";
import { mountInboxVista } from "./helpers";

for (const [hour, phase] of [["17", "day"], ["23", "dusk"], ["03", "night"]]) {
  test(`Inbox zero landscape limits Desert Mesa motion at ${phase} and pauses when hidden`, async ({ page }) => {
    await page.emulateMedia({ reducedMotion: "no-preference" });
    const mesa = await mountInboxVista(page, 2, hour);
    await expect(mesa).toHaveAttribute("data-phase", phase);
    const animations = () => mesa.evaluate(svg => svg.getAnimations({ subtree: true })
      .map(a => `${(a as CSSAnimation).animationName} ${a.playState}`).sort());
    const names = await mesa.evaluate(svg => svg.getAnimations({ subtree: true }).map(a => (a as CSSAnimation).animationName).sort());
    const expected = ["mesa-gust"];
    if (phase !== "night") expected.push("vista-cross", "vista-soar", "vista-flap");
    if (phase !== "day") expected.push("vista-twinkle");
    if (phase === "night") expected.push("vista-streak");
    expect(new Set(names)).toEqual(new Set(expected));
    await expect.poll(animations).toEqual(names.map(name => `${name} running`));
    const setHidden = (hidden: boolean) => page.evaluate(hidden => {
      Object.defineProperty(document, "hidden", { configurable: true, value: hidden });
      document.dispatchEvent(new Event("visibilitychange"));
    }, hidden);
    await setHidden(true);
    await expect.poll(animations).toEqual(names.map(name => `${name} paused`));
    await setHidden(false);
    await expect.poll(animations).toEqual(names.map(name => `${name} running`));
    await page.emulateMedia({ reducedMotion: "reduce" });
    await expect.poll(animations).toEqual([]);
    await expect(mesa.locator(".vista-flock")).toBeHidden();
    if (phase === "night") {
      await expect(mesa.locator(".vista-meteor")).toHaveCSS("opacity", "0");
      await expect(mesa.locator(".landscape-birds")).toHaveCount(0);
    } else {
      await expect(mesa.locator(".landscape-birds")).toBeVisible();
    }
    await page.emulateMedia({ reducedMotion: "no-preference" });
    await expect.poll(animations).toEqual(names.map(name => `${name} running`));
    // Delayed animations have no active frame during the quiet interval.
    expect(await mesa.evaluate(svg => svg.getAnimations({ subtree: true })
      .every(a => (a as CSSAnimation).animationName === "vista-twinkle" || a.effect!.getComputedTiming().progress === null))).toBe(true);
  });
}

test("Inbox zero landscape keeps sending birds through the same open Mesa", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  const mesa = await mountInboxVista(page, 2);
  const routes = new Set<string>();
  for (let pass = 0; pass < 8; pass++) {
    const group = await mesa.locator(".vista-flock").elementHandle();
    const timing = await group.evaluate(el => {
      const animations = el.getAnimations({ subtree: true });
      const bird = el.querySelector<SVGGElement>(".vista-flight")!;
      const { delay, duration } = bird.getAnimations()[0].effect!.getTiming();
      const positions = [.01, .3, .89].map(progress => {
        for (const a of animations) a.currentTime = delay! + Number(duration) * progress;
        return bird.getScreenCTM()!.e;
      });
      for (const a of animations) a.finish();
      return { delay: delay!, duration: Number(duration), positions };
    });
    const [start, middle, end] = timing.positions;
    routes.add(start < middle ? "right" : "left");
    expect(timing.delay).toBeGreaterThanOrEqual(pass ? 20_000 : 2000);
    expect(timing.delay).toBeLessThanOrEqual(pass ? 45_000 : 5000);
    expect(timing.duration).toBeGreaterThanOrEqual(12_000);
    expect(timing.duration).toBeLessThanOrEqual(22_000);
    expect((middle - start) * (end - middle)).toBeGreaterThan(0);
    await expect.poll(() => group.evaluate(el => el.isConnected)).toBe(false);
    await group.dispose();
  }
  expect(routes.size).toBe(2);
});

test("Inbox zero landscape birds cross the sky, dip below the recap and flap between glides", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  const mesa = await mountInboxVista(page, 2);
  const [start, flap, glide, middle, end] = await mesa.locator(".vista-flock").evaluate(flock => {
    const flight = flock.getAnimations({ subtree: true });
    const wings = flock.querySelector(".vista-wings")!;
    const pane = flock.closest("svg")!.getBoundingClientRect();
    return [0, .14, .3, .5, .99].map(progress => {
      for (const a of flight) {
        a.pause();
        const { duration, delay } = a.effect!.getTiming();
        a.currentTime = delay! + Number(duration) * progress;
      }
      const bird = wings.getBoundingClientRect();
      return { x: (bird.x - pane.x) / pane.width, y: (bird.y - pane.y) / pane.height,
        lift: new DOMMatrix(getComputedStyle(wings).transform).d };
    });
  });
  expect(Math.min(start.x, end.x)).toBeLessThan(0);
  expect(Math.max(start.x, end.x)).toBeGreaterThan(1);
  expect(flap.lift).toBeLessThan(0);
  expect(glide.lift).toBeGreaterThan(0);
  expect(middle.x).toBeCloseTo(.5, 1);
  expect(middle.y).toBeGreaterThan(.38);
  expect(middle.y).toBeLessThan(.55);
});

test("Inbox zero landscape gusts pass from one rooted plant to the next", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  const mesa = await mountInboxVista(page, 2);
  const brush = mesa.locator(".mesa-brush");
  await expect(brush).toHaveCount(2);
  const original = await brush.first().elementHandle();
  const plants = await brush.evaluateAll(elements => elements.map(element => {
    const plant = element as SVGGElement;
    const gust = plant.getAnimations()[0];
    const { delay, duration } = gust.effect!.getTiming();
    const { x, y, height } = plant.getBBox();
    const sample = (progress: number) => {
      gust.currentTime = delay! + Number(duration) * progress;
      const matrix = plant.getScreenCTM()!;
      return { tip: new DOMPoint(x, y).matrixTransform(matrix).x,
        root: new DOMPoint(x, y + height).matrixTransform(matrix).x };
    };
    const start = sample(0);
    const bend = sample(.18);
    gust.finish();
    return { delay: delay!, duration: Number(duration), movement: bend.tip - start.tip, drift: bend.root - start.root };
  }));
  const [first, second] = [...plants].sort((a, b) => a.delay - b.delay);
  expect(first.delay).toBeGreaterThanOrEqual(30_000);
  expect(first.delay).toBeLessThanOrEqual(90_000);
  expect(second.delay - first.delay).toBeGreaterThanOrEqual(500);
  expect(second.delay - first.delay + second.duration).toBeLessThanOrEqual(5000);
  for (const plant of plants) {
    expect(Math.abs(plant.drift)).toBeLessThan(.1);
    expect(Math.abs(plant.movement)).toBeGreaterThan(4);
  }
  expect(first.movement * second.movement).toBeGreaterThan(0);
  expect(first.movement > 0).toBe(first === plants[0]);
  await expect.poll(() => original.evaluate(el => el.isConnected)).toBe(false);
  await original.dispose();
  await expect(brush).toHaveCount(2);
});

test("Inbox zero landscape stars twinkle and occasional meteors fade as they cross the night sky", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  const mesa = await mountInboxVista(page, 2, "03");
  const dots = mesa.locator('[data-star="dot"]');
  await expect(dots).toHaveCount(20);
  const shades = await dots.evaluateAll(nodes => nodes.map(node => getComputedStyle(node).fill));
  expect(new Set(shades).size).toBeGreaterThan(3);
  const glints = await mesa.locator(".vista-twinkle").evaluateAll(stars => stars.map(star => {
    const pulse = star.getAnimations()[0];
    pulse.pause();
    const { duration, delay } = pulse.effect!.getTiming();
    const sample = (fraction: number) => {
      pulse.currentTime = delay! + Number(duration) * fraction;
      const { x, y, width, height } = star.getBoundingClientRect();
      return { x: x + width / 2, y: y + height / 2, width, opacity: Number(getComputedStyle(star).opacity) };
    };
    return { kind: star.parentElement!.getAttribute("data-star"), delay,
      // Sample a complete cycle after the initial negative offsets.
      resting: sample(1.72), still: sample(1.95), bright: sample(2.13) };
  }));
  expect(glints).toHaveLength(16);
  expect(new Set(glints.map(g => g.delay)).size).toBe(glints.length);
  for (const { kind, resting, still, bright } of glints) {
    expect(still).toEqual(resting);
    expect(bright.opacity - resting.opacity).toBeGreaterThan(.35);
    expect(bright.width / resting.width).toBeCloseTo(kind === "round" ? 1.15 : kind === "diamond" ? 1.24 : 1.3, 2);
    expect(bright.x).toBeCloseTo(resting.x, 2);
    expect(bright.y).toBeCloseTo(resting.y, 2);
  }
  for (const width of [600, 1200, 1500, 1920]) {
    await page.setViewportSize({ width, height: 600 });
    const meteor = await mesa.locator(".vista-meteor").elementHandle();
    const { delay, duration, samples } = await meteor.evaluate(el => {
      const flight = el.getAnimations()[0];
      const { delay, duration } = flight.effect!.getTiming();
      const samples = [-.01, .55, .99].map(fraction => {
        flight.currentTime = delay! + Number(duration) * fraction;
        const head = el.querySelector("circle")!.getBoundingClientRect();
        const sky = el.closest("svg")!.getBoundingClientRect();
        return { opacity: Number(getComputedStyle(el).opacity), x: (head.x - sky.x) / sky.width, y: (head.y - sky.y) / sky.height };
      });
      flight.finish();
      return { delay: delay!, duration: Number(duration), samples };
    });
    expect(delay).toBeGreaterThanOrEqual(60_000);
    expect(delay + duration).toBeLessThanOrEqual(180_000);
    const [start, middle, end] = samples;
    expect(start.opacity).toBe(0);
    expect(middle.opacity).toBeGreaterThan(.7);
    expect(end.opacity).toBeLessThan(.1);
    expect(Math.abs(end.x - start.x)).toBeGreaterThan(.1);
    expect(end.y).toBeGreaterThan(start.y);
    expect(middle.x).toBeGreaterThan(0);
    expect(middle.x).toBeLessThan(1);
    expect(middle.y).toBeGreaterThan(0);
    expect(middle.y).toBeLessThan(.45);
    await expect.poll(() => meteor.evaluate(el => el.isConnected)).toBe(false);
    await meteor.dispose();
  }
});
