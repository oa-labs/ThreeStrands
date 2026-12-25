import { expect, test } from "@playwright/test";
import { mountInboxVista } from "./helpers";

test("Inbox zero landscape Lake & Canoe glides, paddles and pauses between fish visits", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  const lake = await mountInboxVista(page, 4);
  await expect(lake.locator(".lake-fish")).toHaveCSS("opacity", "0");
  const sample = (selector: string, fractions: number[]) => lake.locator(selector).first().evaluate((node, times) => {
    const motion = node.getAnimations()[0];
    const { delay, duration } = motion.effect!.getTiming();
    return times.map(time => {
      motion.currentTime = delay! + Number(duration) * time;
      const style = getComputedStyle(node);
      const { a, b, e, f } = new DOMMatrix(style.transform);
      return { scale: a, turn: b, x: e, y: f, opacity: Number(style.opacity) };
    });
  }, fractions);
  const [left, right] = await sample(".lake-canoe", [0, .48]);
  expect(right.x - left.x).toBeGreaterThan(35);
  const [reach, pull] = await sample(".lake-paddle", [.08, .22]);
  expect(reach.turn).toBeLessThan(0);
  expect(pull.turn).toBeGreaterThan(0);
  const [wake, rest] = await sample(".lake-wake", [.25, .6]);
  expect(wake.opacity).toBeGreaterThan(.8);
  expect(rest.opacity).toBe(0);
  // Glints start with negative delays. Sample the next full cycle.
  const [dim, bright] = await sample(".lake-glint", [1, 1.46]);
  expect(bright.scale).toBeGreaterThan(dim.scale);
  expect(bright.opacity).toBeGreaterThan(dim.opacity);

  await page.evaluate(() => {
    Object.defineProperty(document, "hidden", { configurable: true, value: true });
    document.dispatchEvent(new Event("visibilitychange"));
  });
  await expect.poll(() => lake.evaluate(svg => svg.getAnimations({ subtree: true }).every(a => a.playState === "paused"))).toBe(true);
  await page.evaluate(() => {
    Reflect.deleteProperty(document, "hidden");
    document.dispatchEvent(new Event("visibilitychange"));
  });
  await expect.poll(() => lake.evaluate(svg => svg.getAnimations({ subtree: true }).every(a => a.playState === "running"))).toBe(true);
  const [rise, peak, dive, gone] = await sample(".lake-fish", [.04, .16, .28, .4]);
  expect(rise.x).toBeLessThan(peak.x);
  expect(dive.x).toBeGreaterThan(peak.x);
  expect(peak.y).toBeLessThan(Math.min(rise.y, dive.y) - 10);
  expect(peak.opacity).toBe(1);
  expect(gone.opacity).toBe(0);
  const [early, splash, fading] = await sample(".lake-splash", [.2, .36, .92]);
  expect(early.opacity).toBe(0);
  expect(fading.scale).toBeGreaterThan(splash.scale);
  expect(fading.opacity).toBeLessThan(splash.opacity);
  const ring = lake.locator(".lake-splash");
  await ring.evaluate(el => el.getAnimations()[0].finish());
  await expect.poll(() => ring.evaluate(el => el.getAnimations()[0]?.effect?.getTiming().delay ?? 0)).toBeGreaterThanOrEqual(65_000);
  await page.emulateMedia({ reducedMotion: "reduce" });
  await expect.poll(() => lake.evaluate(svg => svg.getAnimations({ subtree: true }).length)).toBe(0);
  await expect(lake.locator(".landscape-birds")).toBeVisible();
  await expect(lake.locator(".lake-canoe")).toBeVisible();
  for (const detail of ["fish", "splash", "spray", "wake"]) {
    await expect(lake.locator(`.lake-${detail}`)).toHaveCSS("opacity", "0");
  }
});

test("Inbox zero landscape Lake & Canoe mirrors a shooting star and renews the pair together", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  const lake = await mountInboxVista(page, 4, "03");
  const streaks = lake.locator(".vista-meteor");
  await expect(streaks).toHaveCount(2);
  const [sky, water] = await streaks.evaluateAll(nodes => nodes.map(node => {
    const animation = node.getAnimations()[0];
    const { delay, duration } = animation.effect!.getTiming();
    const [start, end] = [.25, .65].map(time => {
      animation.currentTime = delay! + Number(duration) * time;
      return node.querySelector("circle")!.getBoundingClientRect().toJSON();
    });
    return { delay, start, end };
  }));
  expect(water.delay).toBe(sky.delay);
  expect(sky.end.y).toBeGreaterThan(sky.start.y);
  expect(water.end.y).toBeLessThan(water.start.y);
  expect(water.end.x).toBeCloseTo(sky.end.x, 0);
  const reflection = await streaks.last().elementHandle();
  await streaks.first().evaluate(el => el.getAnimations()[0].finish());
  await expect.poll(() => reflection.evaluate(el => el.isConnected)).toBe(false);
  await reflection.dispose();
  await expect(streaks).toHaveCount(2);
});
