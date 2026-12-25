import { expect, test } from "@playwright/test";
import { mountInboxVista } from "./helpers";

for (const [hour, phase] of [["17", "day"], ["23", "dusk"], ["03", "night"]]) {
  test(`Inbox zero landscape vineyard activity at ${phase} respects reduced motion`, async ({ page }) => {
    await page.emulateMedia({ reducedMotion: "no-preference" });
    const vineyard = await mountInboxVista(page, 8, hour);
    await expect(vineyard).toHaveAttribute("data-phase", phase);
    const names = await vineyard.evaluate(svg => svg.getAnimations({ subtree: true })
      .map(a => (a as CSSAnimation).animationName));
    expect(names.filter(n => n === "vine-breeze")).toHaveLength(18);
    expect(names.includes("vine-takeoff")).toBe(phase !== "night");
    expect(names.includes("vista-streak")).toBe(phase === "night");
    expect(names.includes("forest-firefly-drift")).toBe(phase !== "day");
    if (phase === "day") {
      expect(await vineyard.locator("[data-balloon]").evaluate(g => g.getAnimations({ subtree: true }).length)).toBeGreaterThan(0);
    } else {
      await expect(vineyard.locator(".vine-window")).toHaveCount(2);
    }
    await page.evaluate(() => {
      Object.defineProperty(document, "hidden", { configurable: true, value: true });
      document.dispatchEvent(new Event("visibilitychange"));
    });
    await expect.poll(() => vineyard.evaluate(svg => svg.getAnimations({ subtree: true })
      .every(a => a.playState === "paused"))).toBe(true);
    await page.emulateMedia({ reducedMotion: "reduce" });
    await expect.poll(() => vineyard.evaluate(svg => svg.getAnimations({ subtree: true }).length)).toBe(0);
    await expect(vineyard.locator(".vista-flock")).toBeHidden();
    if (phase === "day") await expect(vineyard.locator("[data-balloon]")).toBeVisible();
    else await expect(vineyard.locator(".vine-window").last()).toHaveCSS("opacity", "1");
  });
}
