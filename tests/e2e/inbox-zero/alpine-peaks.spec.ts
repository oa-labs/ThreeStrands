import { expect, test } from "@playwright/test";
import { mountInboxVista } from "./helpers";

for (const [hour, phase] of [["17", "day"], ["23", "dusk"], ["03", "night"]]) {
  test(`Inbox zero landscape Alpine Peaks at ${phase} respects reduced motion`, async ({ page }) => {
    await page.emulateMedia({ reducedMotion: "no-preference" });
    const peaks = await mountInboxVista(page, 0, hour);
    await expect(peaks).toHaveAttribute("data-phase", phase);
    const names = await peaks.evaluate(svg => svg.getAnimations({ subtree: true })
      .map(a => (a as CSSAnimation).animationName));
    expect(names.filter(n => n === "alpine-gust")).toHaveLength(4);
    expect(names.filter(n => n === "village-smoke-rise")).toHaveLength(3);
    expect(names.includes("vista-twinkle")).toBe(phase !== "day");
    expect(names.includes("vista-streak")).toBe(phase === "night");
    expect(names.filter(n => n === "alpine-bank").length).toBe(phase === "night" ? 0 : await peaks.locator(".vista-flight").count());
    if (phase !== "night") expect([1, 2]).toContain(await peaks.locator(".vista-flight").count());
    await page.evaluate(() => {
      Object.defineProperty(document, "hidden", { configurable: true, value: true });
      document.dispatchEvent(new Event("visibilitychange"));
    });
    await expect.poll(() => peaks.evaluate(svg => svg.getAnimations({ subtree: true })
      .every(a => a.playState === "paused"))).toBe(true);
    await page.emulateMedia({ reducedMotion: "reduce" });
    await expect.poll(() => peaks.evaluate(svg => svg.getAnimations({ subtree: true }).length)).toBe(0);
    await expect(peaks.locator(".vista-static-only")).toBeVisible();
    await expect(peaks.locator(".vista-flock")).toBeHidden();
    await expect(peaks.locator(".landscape-birds")).toHaveCount(phase === "night" ? 0 : 1);
  });
}
