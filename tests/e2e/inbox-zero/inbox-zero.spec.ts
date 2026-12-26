import { expect, test } from "@playwright/test";
import { threadOptions } from "./helpers";

for (const [phase, hour] of [["day", "17"], ["dusk", "23"], ["night", "03"]] as const) {
  test(`Inbox zero landscape blends Split Inboxes into the ${phase} sky until Undo`, async ({ page }) => {
    await page.clock.setFixedTime(new Date(`2026-11-18T${hour}:43:00Z`));
    await page.addInitScript(() => localStorage.setItem("threestrands.today.backdrop", "all"));
    await page.goto("/");
    await page.getByRole("button", { name: "Hide Getting Started" }).click();
    const main = page.getByRole("tab", { name: "Main" });
    const starred = page.getByRole("tab", { name: "Starred" });
    const rail = page.locator(".mailbox-tabs");
    await expect(main).toBeVisible();
    const height = await rail.evaluate(el => el.clientHeight);
    for (const remaining of [3, 2, 1]) {
      await expect(threadOptions(page)).toHaveCount(remaining);
      await threadOptions(page).first().click();
      await page.keyboard.press("e");
    }
    await expect(page.locator(".inbox-landscape")).toHaveAttribute("data-phase", phase);
    await expect(rail).toHaveCSS("background-image", /linear-gradient/);
    await expect(rail).toHaveJSProperty("clientHeight", height);
    await expect(main).toHaveCSS("text-decoration-line", "underline");
    await expect(main).toHaveCSS("color", await page.locator(".inbox-zero-title").evaluate(el => getComputedStyle(el).color));
    if (phase !== "day") await expect(starred).toHaveCSS("color", await page.locator(".inbox-zero-copy").evaluate(el => getComputedStyle(el).color));
    await starred.hover();
    await expect(starred).not.toHaveCSS("background-color", "rgba(0, 0, 0, 0)");
    await page.getByRole("button", { name: "Undo" }).click();
    await expect(threadOptions(page)).toHaveCount(1);
    await expect(rail).toHaveCSS("background-image", "none");
    await expect(main).toHaveCSS("text-decoration-line", "none");
  });
}

test("Inbox zero landscape transitions in on the final archive and respects reduced motion on Undo and retry", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  await page.clock.setFixedTime(new Date("2026-11-18T03:43:00Z"));
  await page.addInitScript(() => {
    localStorage.setItem("threestrands.settings.showStarredInbox", "false");
    localStorage.setItem("threestrands.today.backdrop", "all");
  });
  await page.goto("/");
  await page.getByRole("button", { name: "Hide Getting Started" }).click();
  for (const remaining of [3, 2, 1]) {
    await expect(threadOptions(page)).toHaveCount(remaining);
    await threadOptions(page).first().click();
    await page.keyboard.press("e");
  }
  await expect(page.getByText("Today · 3 archived")).toBeVisible();
  await expect(page.locator(".inbox-landscape")).toBeVisible();
  await expect(page.locator(".inbox-plane")).toHaveCount(0);
  await expect(page.locator(".inbox-vista")).toHaveCSS("animation-name", "inbox-vista-enter");
  await expect(page.locator(".inbox-zero-copy")).toHaveCSS("animation-name", "inbox-copy-enter");
  await expect(page.locator(".inbox-backdrop-picker")).toHaveCSS("animation-name", "inbox-picker-enter");
  await expect(page.locator(".inbox-zero")).not.toHaveClass(/\bentering\b/);
  await expect(page.locator(".inbox-vista")).toHaveCSS("animation-name", "none");
  await page.emulateMedia({ reducedMotion: "reduce" });
  await page.getByRole("button", { name: "Undo" }).click();
  await expect(threadOptions(page)).toHaveCount(1);
  await threadOptions(page).first().click();
  await page.keyboard.press("e");
  await expect(page.getByText("Today · 3 archived")).toBeVisible();
  await expect(page.locator(".inbox-zero")).not.toHaveClass(/\bentering\b/);
  await expect(page.locator(".inbox-vista")).toHaveCSS("animation-name", "none");
  await page.getByRole("button", { name: "Undo" }).click();
  await threadOptions(page).first().click();
  await page.keyboard.press("h");
  await page.getByRole("dialog", { name: "Snooze Conversation" }).getByRole("button", { name: "Tomorrow", exact: true }).click();
  await expect(page.getByText("Today · 2 archived · 1 snoozed")).toBeVisible();
  await page.keyboard.press("g");
  await page.keyboard.press("a");
  await expect(threadOptions(page).first()).toBeVisible();
  await page.emulateMedia({ reducedMotion: "no-preference" });
  await page.keyboard.press("g");
  await page.keyboard.press("i");
  await expect(page.getByText("Today · 2 archived · 1 snoozed")).toBeVisible();
  await expect(page.locator(".inbox-zero")).not.toHaveClass(/\bentering\b/);
  await expect(page.locator(".inbox-vista")).toHaveCSS("animation-name", "none");
  for (const viewport of [{ width: 1917, height: 1050 }, { width: 1180, height: 900 }, { width: 2560, height: 900 }, { width: 1000, height: 1000 }]) {
    await page.setViewportSize(viewport);
    await expect.poll(async () => page.locator(".inbox-zero").evaluate(pane => {
      const scene = pane.querySelector(".inbox-landscape")?.getBoundingClientRect();
      const bounds = pane.getBoundingClientRect();
      const header = document.querySelector(".thread-header");
      if (!header || getComputedStyle(header).borderBottomWidth !== "0px") return Infinity;
      return scene ? Math.max(
        Math.abs(bounds.left - document.querySelector(".sidebar")!.getBoundingClientRect().right),
        Math.abs(bounds.right - window.innerWidth),
        Math.abs(bounds.top - header.getBoundingClientRect().bottom),
        Math.abs(bounds.bottom - window.innerHeight),
        ...(["left", "right", "top", "bottom"] as const)
        .map(edge => Math.abs(bounds[edge] - scene[edge]))) : Infinity;
    })).toBeLessThan(1);
    await expect(page.locator(".inbox-vista")).toHaveCSS("mask-image", "none");
    await expect(page.locator('.inbox-landscape [data-orb] circle[clip-path]')).toBeInViewport({ ratio: 0.99 });
  }
});
test("Inbox zero landscape picker cycles backdrops without replaying the arrival transition", async ({ page }) => {
  await page.emulateMedia({ reducedMotion: "no-preference" });
  await page.goto("/");
  await page.getByRole("button", { name: "Hide Getting Started" }).click();
  const picker = page.getByRole("radiogroup", { name: "Inbox zero backdrop" });
  await expect(picker).toHaveCount(0);
  for (const remaining of [3, 2, 1]) {
    await expect(threadOptions(page)).toHaveCount(remaining);
    await threadOptions(page).first().click();
    await page.keyboard.press("e");
  }
  const dots = picker.getByRole("radio");
  const scene = page.locator(".inbox-landscape");
  await expect(dots).toHaveCount(8);
  const notice = page.locator(".toast").filter({ has: page.getByRole("button", { name: "Undo" }) });
  await expect(notice).toBeVisible();
  expect((await notice.boundingBox())!.y + (await notice.boundingBox())!.height).toBeLessThan((await picker.boundingBox())!.y);
  await expect(picker.getByRole("radio", { checked: true })).toHaveCount(1);
  await expect(page.locator(".inbox-zero")).not.toHaveClass(/\bentering\b/);
  await expect(page.locator(".inbox-vista")).toHaveCSS("animation-name", "none");
  await picker.getByRole("radio", { name: "Lighthouse" }).click();
  await expect(scene.locator('[data-detail="lighthouse"]')).toBeVisible();
  await dots.nth(1).focus();
  for (let i = 2; i <= 9; i++) {
    await page.keyboard.press("ArrowRight");
    await expect(dots.nth(i % 8)).toBeFocused();
    await expect(dots.nth(i % 8)).toBeChecked();
    await expect(scene).toHaveAttribute("data-scene", String([0, 1, 2, 3, 4, 5, 7, 8][i % 8]));
  }
  await page.keyboard.press("ArrowLeft");
  await expect(dots.first()).toBeChecked();
  await page.keyboard.press("ArrowRight");
  await expect(page.getByText("Today · 3 archived")).toBeVisible();
  await expect(page.locator(".inbox-zero")).not.toHaveClass(/\bentering\b/);
  await expect(page.locator(".inbox-vista")).toHaveCSS("animation-name", "none");
  await page.keyboard.press("g");
  await page.keyboard.press("a");
  await expect(threadOptions(page).first()).toBeVisible();
  await expect(picker).toHaveCount(0);
  await page.keyboard.press("g");
  await page.keyboard.press("i");
  await expect(scene).toHaveAttribute("data-scene", "1");
  await expect(dots.nth(1)).toBeChecked();
  await page.setViewportSize({ width: 1000, height: 900 });
  await expect(dots.first()).toBeInViewport({ ratio: 1 });
  await expect(dots.last()).toBeInViewport({ ratio: 1 });
});
