import { expect, test } from "@playwright/test";
import { mountInboxVista } from "./helpers";

test("Inbox zero landscape Lighthouse sweeps from the lamp, pauses and keeps a still night with Reduce Motion", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  const coast = await mountInboxVista(page, 1, "03");
  const beam = coast.locator("[data-beam]");
  await expect(beam).toBeVisible();
  const animations = () => coast.evaluate(el => el.getAnimations({ subtree: true }).map(a => a.playState));
  await expect.poll(animations).toHaveLength(21); // 16 stars, three wave groups, buoy and beam.
  await page.evaluate(() => {
    Object.defineProperty(document, "hidden", { configurable: true, value: true });
    document.dispatchEvent(new Event("visibilitychange"));
  });
  await expect.poll(async () => new Set(await animations())).toEqual(new Set(["paused"]));
  await page.evaluate(() => {
    Object.defineProperty(document, "hidden", { configurable: true, value: false });
    document.dispatchEvent(new Event("visibilitychange"));
  });
  await expect.poll(async () => new Set(await animations())).toEqual(new Set(["running"]));
  const [right, near, left] = await beam.evaluate(el => {
    const sweep = el.getAnimations()[0];
    sweep.pause();
    const inverse = el.closest<SVGGElement>("[data-detail]")!.getScreenCTM()!.inverse();
    return [0, .25, .5].map(progress => {
      sweep.currentTime = Number(sweep.effect!.getTiming().duration) * progress;
      const matrix = inverse.multiply((el as SVGGElement).getScreenCTM()!);
      return { x: matrix.e, y: matrix.f, reach: matrix.a, opacity: Number(getComputedStyle(el).opacity) };
    });
  });
  for (const position of [right, near, left]) {
    expect(position.x).toBeCloseTo(306, 1);
    expect(position.y).toBeCloseTo(272, 1);
  }
  expect(right.reach).toBeGreaterThan(.9);
  expect(left.reach).toBeLessThan(-.9);
  expect(near.opacity).toBeLessThan(.05);
  await page.emulateMedia({ reducedMotion: "reduce" });
  await expect.poll(animations).toEqual([]);
  await expect(beam).toBeVisible();
  await expect(coast.locator(".landscape-birds, .coast-whale")).toHaveCount(0);
});

test("Inbox zero landscape Lighthouse rolls waves toward shore and lets the whale dive and return", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  const coast = await mountInboxVista(page, 1);
  await expect(coast.locator(".vista-flock")).toBeVisible();
  const waves = await coast.locator(".coast-wave").evaluateAll(elements => elements.map(el => {
    const wave = el.getAnimations()[0];
    const { duration, delay } = wave.effect!.getTiming();
    const positions = [1.1, 1.6].map(fraction => {
      wave.currentTime = delay! + Number(duration) * fraction;
      return new DOMMatrix(getComputedStyle(el).transform).e;
    });
    return { delay, positions };
  }));
  expect(new Set(waves.map(wave => wave.delay)).size).toBe(3);
  for (const { positions } of waves) expect(positions[0] - positions[1]).toBeGreaterThan(20);
  const whale = coast.locator(".coast-whale");
  const visit = await whale.elementHandle();
  const [start, surface, dive] = await visit.evaluate(el => {
    const animations = el.getAnimations({ subtree: true });
    const back = el.querySelector(".coast-back")!;
    const plume = el.querySelector(".coast-spout")!;
    const samples = [0, .36, .95].map(fraction => {
      for (const a of animations) {
        const { duration, delay } = a.effect!.getTiming();
        a.currentTime = delay! + Number(duration) * fraction;
      }
      return { depth: new DOMMatrix(getComputedStyle(back).transform).f, mist: Number(getComputedStyle(plume).opacity) };
    });
    for (const a of animations) a.finish();
    return samples;
  });
  expect(start.depth).toBeGreaterThan(12);
  expect(surface.depth).toBeLessThan(2);
  expect(surface.mist).toBeGreaterThan(.95);
  expect(dive.depth).toBeGreaterThan(12);
  expect(dive.mist).toBeLessThan(.05);
  await expect.poll(() => visit.evaluate(el => el.isConnected)).toBe(false);
  await visit.dispose();
  expect(await whale.evaluate(el => el.getAnimations()[0].effect!.getTiming().delay)).toBeGreaterThanOrEqual(105_000);
  await page.emulateMedia({ reducedMotion: "reduce" });
  await expect(whale).toHaveCSS("opacity", "0");
  await expect(coast.locator(".landscape-birds")).toBeVisible();
  await expect.poll(() => coast.evaluate(el => el.getAnimations({ subtree: true }).length)).toBe(0);
});
