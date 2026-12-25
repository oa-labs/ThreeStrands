import { expect, test } from "@playwright/test";
import { mountInboxVista } from "./helpers";

for (const [hour, phase] of [["17", "day"], ["23", "dusk"], ["03", "night"]]) {
  test(`Inbox zero landscape limits Snowy Village motion at ${phase} and pauses when hidden`, async ({ page }) => {
    await page.emulateMedia({ reducedMotion: "no-preference" });
    const village = await mountInboxVista(page, 7, hour);
    await expect(village).toHaveAttribute("data-phase", phase);
    const animations = () => village.evaluate(svg => svg.getAnimations({ subtree: true })
      .map(a => `${(a as CSSAnimation).animationName} ${a.playState}`).sort());
    const names = await village.evaluate(svg => svg.getAnimations({ subtree: true }).map(a => (a as CSSAnimation).animationName).sort());
    const expected = ["village-snowfall", "village-smoke-rise"];
    if (phase !== "day") expected.push("vista-twinkle", "village-lamp");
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
    await expect(village.locator(".village-snow").first()).toBeVisible();
    await expect(village.locator(".village-smoke-static").first()).toBeVisible();
    await expect(village.locator(".village-smoke-plume").first()).toBeHidden();
    if (phase !== "day") {
      const opacities = await village.locator(".village-window-lit").evaluateAll(nodes =>
        nodes.map(node => Number(getComputedStyle(node).opacity)));
      expect(opacities.every(opacity => opacity === 1)).toBe(true);
    }
    if (phase === "night") {
      await expect(village.locator(".vista-meteor")).toHaveCSS("opacity", "0");
    }
  });
}

test("Inbox zero landscape Snowy Village snow drifts, smoke rises and lights and meteors recur", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  const village = await mountInboxVista(page, 7, "03");
  const snow = await village.locator(".village-snow").evaluateAll(layers => layers.map(layer => {
    const fall = layer.getAnimations()[0];
    const { duration, delay } = fall.effect!.getTiming();
    const ys = [1.2, 1.8].map(fraction => {
      fall.currentTime = delay! + Number(duration) * fraction;
      return new DOMMatrix(getComputedStyle(layer).transform).f;
    });
    return { duration, delay, ys };
  }));
  expect(snow).toHaveLength(4);
  expect(new Set(snow.map(layer => layer.duration)).size).toBe(4);
  expect(new Set(snow.map(layer => layer.delay)).size).toBe(4);
  for (const { ys } of snow) expect(ys[1] - ys[0]).toBeGreaterThan(20);

  const smoke = await village.locator(".village-smoke").first().evaluate(puff => {
    const rise = puff.getAnimations()[0];
    const { duration, delay } = rise.effect!.getTiming();
    const samples = [2.1, 2.7].map(fraction => {
      rise.currentTime = delay! + Number(duration) * fraction;
      const matrix = new DOMMatrix(getComputedStyle(puff).transform);
      return { y: matrix.f, scale: Math.hypot(matrix.a, matrix.b) };
    });
    return samples;
  });
  expect(smoke[1].y).toBeLessThan(smoke[0].y);
  expect(smoke[1].scale).toBeGreaterThan(smoke[0].scale);

  const glow = village.locator(".village-window-glow");
  const firstWindow = await glow.getAttribute("data-window");
  const lampHandle = await glow.elementHandle();
  const opacities = await lampHandle.evaluate(el => {
    const lamp = el.getAnimations()[0];
    const { duration, delay } = lamp.effect!.getTiming();
    const values = [0, .5, 1].map(fraction => {
      lamp.currentTime = delay! + Number(duration) * fraction;
      return Number(getComputedStyle(el).opacity);
    });
    lamp.finish();
    return values;
  });
  expect(opacities[0]).toBeLessThan(.05);
  expect(opacities[1]).toBeGreaterThan(.95);
  expect(opacities[2]).toBeLessThan(.05);
  await expect.poll(() => lampHandle.evaluate(el => el.isConnected)).toBe(false);
  await lampHandle.dispose();
  await expect(glow).not.toHaveAttribute("data-window", firstWindow!);
  expect(await glow.evaluate(el => el.getAnimations()[0].effect!.getTiming().delay)).toBeGreaterThanOrEqual(14_000);

  const meteorHandle = await village.locator(".vista-meteor").elementHandle();
  const meteorSamples = await meteorHandle.evaluate(el => {
    const streak = el.getAnimations()[0];
    const { duration, delay } = streak.effect!.getTiming();
    const values = [-.01, .55, .99].map(fraction => {
      streak.currentTime = delay! + Number(duration) * fraction;
      return Number(getComputedStyle(el).opacity);
    });
    streak.finish();
    return values;
  });
  expect(meteorSamples[0]).toBe(0);
  expect(meteorSamples[1]).toBeGreaterThan(.7);
  expect(meteorSamples[2]).toBeLessThan(.1);
  await expect.poll(() => meteorHandle.evaluate(el => el.isConnected)).toBe(false);
  await meteorHandle.dispose();
  expect(await village.locator(".vista-meteor").evaluate(el => el.getAnimations()[0].effect!.getTiming().delay)).toBeGreaterThanOrEqual(60_000);
});
