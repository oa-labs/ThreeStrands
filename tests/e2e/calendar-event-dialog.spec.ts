import { expect, test } from "@playwright/test";
import { connectCalendar } from "./googleOAuth";

test("the Event details heading icon aligns with the detail row icons", async ({ page }) => {
  await page.clock.setFixedTime(new Date("2026-09-21T14:00:00Z"));
  await page.goto("/");
  await page.getByRole("button", { name: /^Settings \((⌘|Ctrl\+),\)$/ }).click();
  const settings = page.getByRole("dialog", { name: "Settings" });
  await settings.getByRole("button", { name: "Calendar Accounts", exact: true }).click();
  await connectCalendar(settings);
  await settings.getByRole("button", { name: "Close", exact: true }).click();
  await page.getByRole("button", { name: "Calendar (2)" }).click();
  await page.getByRole("button", { name: "New Event…", exact: true }).click();
  const dialog = page.getByRole("dialog", { name: "New Event" });
  await dialog.getByRole("textbox", { name: "Title" }).fill("Planning review");
  await dialog.getByRole("button", { name: "Create Event", exact: true }).click();
  const heading = page.getByRole("heading", { name: "Event details", exact: true });
  const details = page.getByRole("region", { name: "Planning review details" });
  const headingIcon = heading.locator("svg");
  const timeIcon = details.locator(".calendar-event-viewer-details > p > svg").first();
  await expect(headingIcon).toBeVisible();
  await expect(timeIcon).toBeVisible();
  const [headingBox, timeBox] = await Promise.all([headingIcon.boundingBox(), timeIcon.boundingBox()]);
  expect(headingBox!.x).toBeCloseTo(timeBox!.x, 0);
});

test("the event dialog keeps its title and actions in view while the fields scroll", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 600 });
  await page.goto("/");
  await page.getByRole("button", { name: "Calendar (2)" }).click();
  await expect(page.getByRole("button", { name: "New Event…", exact: true })).toBeVisible();
  await page.keyboard.press("Shift+n");
  const dialog = page.getByRole("dialog", { name: "New Event" });
  await expect(dialog).toBeVisible();
  // The fields must overflow, or this test proves nothing about the pinned header and footer.
  await expect.poll(() => dialog.evaluate((modal) => modal.scrollHeight > modal.clientHeight)).toBe(true);
  const create = dialog.getByRole("button", { name: "Create Event", exact: true });
  const close = dialog.getByRole("button", { name: "Close", exact: true });
  for (const position of ["top", "bottom"] as const) {
    await dialog.evaluate((modal, to) => { modal.scrollTop = to === "top" ? 0 : modal.scrollHeight; }, position);
    await expect(create).toBeInViewport({ ratio: 1 });
    await expect(close).toBeInViewport({ ratio: 1 });
  }
  // Fields scroll beneath the footer rather than past it.
  await dialog.evaluate((modal) => { modal.scrollTop = 0; });
  await expect(dialog.getByRole("textbox", { name: "Description" })).not.toBeInViewport({ ratio: 1 });
});

for (const { width, columns } of [{ width: 1440, columns: 2 }, { width: 800, columns: 1 }]) {
  test(`the event dialog lays out guests beside the details when wide and after them when narrow (${width}px)`, async ({ page }) => {
    await page.setViewportSize({ width, height: 900 });
    await page.goto("/");
    await page.getByRole("button", { name: "Calendar (2)" }).click();
    await expect(page.getByRole("button", { name: "New Event…", exact: true })).toBeVisible();
    await page.keyboard.press("Shift+n");
    const dialog = page.getByRole("dialog", { name: "New Event" });
    await expect(dialog).toBeVisible();
    const title = await dialog.getByRole("textbox", { name: "Title" }).boundingBox();
    const description = await dialog.getByRole("textbox", { name: "Description" }).boundingBox();
    const guests = await dialog.getByRole("region", { name: /guests?$/ }).boundingBox();
    expect(title && description && guests).toBeTruthy();
    if (columns === 2) {
      // Guests start at the top of the right column, beside the title, not under the details.
      expect(guests!.x).toBeGreaterThanOrEqual(title!.x + title!.width);
      expect(guests!.y).toBeLessThan(description!.y);
    } else {
      // One column: guests follow the details, aligned with them.
      expect(guests!.y).toBeGreaterThan(description!.y + description!.height);
      expect(guests!.x).toBeLessThan(description!.x + description!.width / 2);
    }
    // Each date shows in full rather than clipped by its field.
    for (const name of ["Start date", "End date"]) {
      const date = dialog.getByRole("textbox", { name });
      expect(await date.evaluate((input) => input.scrollWidth <= input.clientWidth)).toBe(true);
    }
    // Nothing in the dialog scrolls sideways at either width.
    expect(await dialog.evaluate((modal) => modal.scrollWidth <= modal.clientWidth)).toBe(true);
  });
}
