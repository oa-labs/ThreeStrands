import { expect, test } from "@playwright/test";
import { mountInboxVista } from "./helpers";

for (const [hour, phase] of [["17", "day"], ["23", "dusk"], ["03", "night"]]) {
  test(`Inbox zero landscape limits Prairie Barn motion at ${phase} and pauses when hidden`, async ({ page }) => {
    await page.emulateMedia({ reducedMotion: "no-preference" });
    const prairie = await mountInboxVista(page, 5, hour);
    await expect(prairie).toHaveAttribute("data-phase", phase);
    const animations = () => prairie.evaluate(svg => svg.getAnimations({ subtree: true })
      .map(a => `${(a as CSSAnimation).animationName} ${a.playState}`).sort());
    const names = await prairie.evaluate(svg => svg.getAnimations({ subtree: true }).map(a => (a as CSSAnimation).animationName).sort());
    const expected = ["prairie-spin", "prairie-gust", "prairie-front-pass", "prairie-rain-drift", "prairie-lightning-flash"];
    if (phase !== "night") expected.push("vista-cross", "vista-soar", "vista-flap");
    if (phase !== "day") expected.push("vista-twinkle");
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
    await expect(prairie.locator(".prairie-wheel")).toBeVisible();
    await expect(prairie.locator(".prairie-grass").first()).toBeVisible();
    await expect(prairie.locator(".vista-flock")).toBeHidden();
    await expect(prairie.locator(".prairie-front-group")).toBeHidden();
    if (phase === "night") {
      await expect(prairie.locator(".landscape-birds")).toHaveCount(0);
    } else {
      await expect(prairie.locator(".landscape-birds")).toBeVisible();
    }
  });
}

test("Inbox zero landscape Prairie Barn turns the windmill, bends grasses and rolls a weather front", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  const prairie = await mountInboxVista(page, 5, "17");

  const wheelTransforms = await prairie.locator(".prairie-wheel").evaluate(el => {
    const spin = el.getAnimations()[0];
    const duration = Number(spin.effect!.getTiming().duration);
    return [.1, .6].map(fraction => {
      spin.currentTime = duration * fraction;
      return getComputedStyle(el).transform;
    });
  });
  expect(wheelTransforms[1]).not.toBe(wheelTransforms[0]);

  const grassData = await prairie.locator(".prairie-grass").evaluateAll(stalks => stalks.map(el => {
    const gust = el.getAnimations()[0];
    const { duration, delay } = gust.effect!.getTiming();
    gust.currentTime = delay! + Number(duration) * .2;
    return { delay: delay!, skew: new DOMMatrix(getComputedStyle(el).transform).c };
  }));
  expect(grassData).toHaveLength(13);
  expect(new Set(grassData.map(g => g.delay)).size).toBeGreaterThan(1);
  for (const stalk of grassData) expect(Math.abs(stalk.skew)).toBeGreaterThan(.02);

  const downwindIndex = grassData[3].delay < grassData[grassData.length - 1].delay ? grassData.length - 1 : 3;
  const firstStalkHandle = await prairie.locator(".prairie-grass").nth(downwindIndex).elementHandle();
  await firstStalkHandle.evaluate(el => el.getAnimations()[0].finish());
  await expect.poll(() => firstStalkHandle.evaluate(el => el.isConnected)).toBe(false);
  await firstStalkHandle.dispose();
  const nextDelays = await prairie.locator(".prairie-grass").evaluateAll(stalks => stalks.map(el => el.getAnimations()[0].effect!.getTiming().delay!));
  expect(Math.min(...nextDelays)).toBeGreaterThanOrEqual(16_000);

  const frontHandle = await prairie.locator(".prairie-front").elementHandle();
  const frontSamples = await frontHandle.evaluate(el => {
    const pass = el.getAnimations()[0];
    const lightning = el.querySelector(".prairie-lightning")!.getAnimations()[0];
    const { duration, delay } = pass.effect!.getTiming();
    const values = [0, .36, .39, 1].map(fraction => {
      pass.currentTime = delay! + Number(duration) * fraction;
      lightning.currentTime = delay! + Number(duration) * fraction;
      return {
        opacity: Number(getComputedStyle(el).opacity),
        x: new DOMMatrix(getComputedStyle(el).transform).e,
        flash: Number(getComputedStyle(el.querySelector(".prairie-lightning")!).opacity),
      };
    });
    pass.finish();
    return values;
  });
  expect(frontSamples[0].opacity).toBeLessThan(.05);
  expect(frontSamples[1].opacity).toBeGreaterThan(.95);
  expect(frontSamples[3].opacity).toBeLessThan(.05);
  expect(Math.abs(frontSamples[3].x - frontSamples[0].x)).toBeGreaterThan(40);
  expect(frontSamples[1].flash).toBeGreaterThan(.95);
  expect(frontSamples[2].flash).toBeLessThan(.05);
  await expect.poll(() => frontHandle.evaluate(el => el.isConnected)).toBe(false);
  await frontHandle.dispose();
  expect(await prairie.locator(".prairie-front").evaluate(el => el.getAnimations()[0].effect!.getTiming().delay)).toBeGreaterThanOrEqual(110_000);
});

test("Inbox zero landscape keeps the windmill wheel round and in frame as the pane changes shape", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  const prairie = await mountInboxVista(page, 5);
  await expect.poll(() => prairie.evaluate(svg => svg.getAnimations({ subtree: true }).length)).toBe(0);
  const wheel = prairie.locator(".landscape-upright circle").first();
  for (const width of [600, 1200, 1500, 1920]) {
    await page.setViewportSize({ width, height: 600 });
    await expect(wheel).toBeInViewport({ ratio: 0.99 });
    const difference = await wheel.evaluate(element => {
      const bounds = element.getBoundingClientRect();
      return Math.abs(bounds.width - bounds.height);
    });
    expect(difference).toBeLessThan(1);
  }
});
