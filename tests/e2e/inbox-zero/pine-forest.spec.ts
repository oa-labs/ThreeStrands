import { expect, test } from "@playwright/test";
import { mountInboxVista } from "./helpers";

for (const [hour, phase] of [["17", "day"], ["23", "dusk"], ["03", "night"]]) {
  test(`Inbox zero landscape limits Pine Forest motion at ${phase} and pauses when hidden`, async ({ page }) => {
    await page.emulateMedia({ reducedMotion: "no-preference" });
    const forest = await mountInboxVista(page, 3, hour);
    await expect(forest).toHaveAttribute("data-phase", phase);
    const animations = () => forest.evaluate(svg => svg.getAnimations({ subtree: true })
      .map(a => `${(a as CSSAnimation).animationName} ${a.playState}`).sort());
    const names = await forest.evaluate(svg => svg.getAnimations({ subtree: true }).map(a => (a as CSSAnimation).animationName).sort());
    const expected = ["forest-sway"];
    if (phase !== "night") expected.push("forest-leaf-fall", "forest-leaf-flutter");
    if (phase !== "day") expected.push("vista-twinkle", "forest-firefly-drift", "forest-gather");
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
    await expect(forest.locator(".forest-pine").first()).toBeVisible();
    await expect(forest.locator(".forest-leaves")).toBeHidden();
    await expect(forest.locator(".forest-gathering")).toBeHidden();
    if (phase !== "day") {
      await expect(forest.locator(".forest-firefly")).toHaveCount(9);
      for (let i = 0; i < 9; i++) {
        await expect(forest.locator(".forest-firefly").nth(i)).toBeVisible();
      }
    }
  });
}

test("Inbox zero landscape Pine Forest sways trees and drops leaves", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  const day = await mountInboxVista(page, 3, "17");
  const pineData = await day.locator(".forest-pine").evaluateAll(pines => pines.map(el => {
    const sway = el.getAnimations()[0];
    const { duration, delay } = sway.effect!.getTiming();
    sway.currentTime = delay! + Number(duration) * .22;
    return { delay: delay!, skew: new DOMMatrix(getComputedStyle(el).transform).c };
  }));
  expect(pineData).toHaveLength(10);
  expect(new Set(pineData.map(p => p.delay)).size).toBe(10);
  for (const pine of pineData) expect(Math.abs(pine.skew)).toBeGreaterThan(.01);

  const downwindIndex = pineData[0].delay < pineData[pineData.length - 1].delay ? pineData.length - 1 : 0;
  const firstPineHandle = await day.locator(".forest-pine").nth(downwindIndex).elementHandle();
  await firstPineHandle.evaluate(el => el.getAnimations()[0].finish());
  await expect.poll(() => firstPineHandle.evaluate(el => el.isConnected)).toBe(false);
  await firstPineHandle.dispose();
  const nextDelays = await day.locator(".forest-pine").evaluateAll(pines => pines.map(el => el.getAnimations()[0].effect!.getTiming().delay!));
  expect(Math.min(...nextDelays)).toBeGreaterThanOrEqual(14_000);

  const leafGroup = await day.locator(".forest-leaves").elementHandle();
  const leafSamples = await leafGroup.evaluate(group => {
    const falls = [...group.querySelectorAll(".forest-leaf-fall")];
    const lastFall = falls[falls.length - 1];
    const flutter = lastFall.querySelector(".forest-leaf-flutter")!;
    const fallAnim = lastFall.getAnimations()[0];
    const flutterAnim = flutter.getAnimations()[0];
    const { duration, delay } = fallAnim.effect!.getTiming();
    const values = [.15, .85].map(fraction => {
      fallAnim.currentTime = delay! + Number(duration) * fraction;
      flutterAnim.currentTime = delay! + Number(duration) * fraction;
      return {
        y: new DOMMatrix(getComputedStyle(lastFall).transform).f,
        flutter: getComputedStyle(flutter).transform,
      };
    });
    fallAnim.finish();
    return values;
  });
  expect(leafSamples[1].y - leafSamples[0].y).toBeGreaterThan(50);
  expect(leafSamples[1].flutter).not.toBe(leafSamples[0].flutter);
  await expect.poll(() => leafGroup.evaluate(el => el.isConnected)).toBe(false);
  await leafGroup.dispose();
  expect(await day.locator(".forest-leaf-fall").first().evaluate(el => el.getAnimations()[0].effect!.getTiming().delay)).toBeGreaterThanOrEqual(14_000);
});

test("Inbox zero landscape Pine Forest drifts and gathers fireflies at dusk", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  const dusk = await mountInboxVista(page, 3, "23");
  const fireflySamples = await dusk.locator(".forest-firefly").evaluateAll(flies => flies.map(el => {
    const drift = el.getAnimations()[0];
    const { duration, delay } = drift.effect!.getTiming();
    const values = [2.0, 2.24].map(fraction => {
      drift.currentTime = delay! + Number(duration) * fraction;
      return {
        opacity: Number(getComputedStyle(el).opacity),
        transform: getComputedStyle(el).transform,
      };
    });
    return { duration, delay, values };
  }));
  expect(fireflySamples).toHaveLength(9);
  expect(new Set(fireflySamples.map(f => f.duration)).size).toBe(9);
  for (const { values } of fireflySamples) {
    expect(values[1].opacity).toBeGreaterThan(values[0].opacity + .3);
    expect(values[1].transform).not.toBe(values[0].transform);
  }

  const gatherGroup = await dusk.locator(".forest-gathering").elementHandle();
  const gatherSamples = await gatherGroup.evaluate(group => {
    const flies = [...group.querySelectorAll(".forest-gather-fly")];
    const lastFly = flies[flies.length - 1];
    const gather = lastFly.getAnimations()[0];
    const { duration, delay } = gather.effect!.getTiming();
    const values = [0, .24, 1].map(fraction => {
      gather.currentTime = delay! + Number(duration) * fraction;
      return {
        opacity: Number(getComputedStyle(lastFly).opacity),
        x: new DOMMatrix(getComputedStyle(lastFly).transform).e,
      };
    });
    gather.finish();
    return values;
  });
  expect(gatherSamples[0].opacity).toBeLessThan(.05);
  expect(gatherSamples[1].opacity).toBeGreaterThan(.95);
  expect(gatherSamples[2].opacity).toBeLessThan(.05);
  expect(Math.abs(gatherSamples[1].x - gatherSamples[0].x)).toBeGreaterThan(20);
  await expect.poll(() => gatherGroup.evaluate(el => el.isConnected)).toBe(false);
  await gatherGroup.dispose();
  expect(await dusk.locator(".forest-gather-fly").first().evaluate(el => el.getAnimations()[0].effect!.getTiming().delay)).toBeGreaterThanOrEqual(75_000);
});
