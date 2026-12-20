import { expect, test, type Page } from "@playwright/test";
import { connectCalendar } from "./googleOAuth";

async function openCalendar(page: Page) {
  // Monday Sep 21, 2026 at 10:00 AM EDT (browser timezone is America/New_York).
  await page.clock.setFixedTime(new Date("2026-09-21T14:00:00Z"));
  await page.goto("/");
  await page.getByRole("button", { name: /^Settings \((⌘|Ctrl\+),\)$/ }).click();
  const settings = page.getByRole("dialog", { name: "Settings" });
  await settings.getByRole("button", { name: "Calendar Accounts", exact: true }).click();
  await connectCalendar(settings);
  await settings.getByRole("button", { name: "Close", exact: true }).click();
  await page.getByRole("button", { name: "Calendar (2)" }).click();
  await expect(page.getByRole("button", { name: "New Event…", exact: true })).toBeVisible();
  // Ensure Workweek is active so Mon–Fri columns are visible.
  await page.getByRole("group", { name: "Calendar Range" }).getByRole("button", { name: "Workweek", exact: true }).click();
}

async function createEvent(page: Page, title: string, guest?: string) {
  await page.getByRole("button", { name: "New Event…", exact: true }).click();
  const dialog = page.getByRole("dialog", { name: "New Event" });
  await dialog.getByRole("textbox", { name: "Title" }).fill(title);
  if (guest) {
    const invite = dialog.getByRole("textbox", { name: "Invite People" });
    await invite.fill(guest);
    await invite.blur();
  }
  await dialog.getByRole("button", { name: "Create Event", exact: true }).click();
  await expect(dialog).toBeHidden();
}

async function dragBlockToColumn(page: Page, title: string, targetColumnIndex: number, targetYOffsetRatio = 0.5) {
  const block = page.locator(".calendar-schedule-event", { hasText: title }).first();
  await expect(block).toBeVisible();
  await block.scrollIntoViewIfNeeded();
  const scroller = page.locator(".calendar-week-scroll");
  const view = (await scroller.boundingBox())!;
  const targetColumn = page.locator(".calendar-week-column").nth(targetColumnIndex);
  const colBox = (await targetColumn.boundingBox())!;
  const from = (await block.boundingBox())!;
  const startX = from.x + from.width / 2;
  const startY = from.y + from.height / 2;
  const endX = colBox.x + colBox.width / 2;
  const endY = view.y + view.height * targetYOffsetRatio;
  await page.mouse.move(startX, startY);
  await page.mouse.down();
  await page.mouse.move(startX + 10, startY + 10, { steps: 3 });
  await page.mouse.move(endX, endY, { steps: 10 });
  return { from, endX, endY };
}

test("drags a solo meeting to a future day and Undo restores it", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await openCalendar(page);
  await createEvent(page, "Solo focus");

  const { from } = await dragBlockToColumn(page, "Solo focus", 2, 0.55);
  await expect(page.locator(".calendar-create-selection")).toBeVisible();
  await expect(page.locator(".calendar-create-selection")).not.toHaveAttribute("data-invalid", "true");
  await page.mouse.up();

  await expect(page.getByText(/Moved “Solo focus” to/)).toBeVisible();
  const movedBox = (await page.locator(".calendar-schedule-event", { hasText: "Solo focus" }).first().boundingBox())!;
  expect(movedBox.x).toBeGreaterThan(from.x + from.width);

  await page.getByRole("button", { name: "Undo", exact: true }).click();
  await expect(page.getByText("Moved “Solo focus” back")).toBeVisible();
  const restoredBox = (await page.locator(".calendar-schedule-event", { hasText: "Solo focus" }).first().boundingBox())!;
  expect(Math.abs(restoredBox.x - from.x)).toBeLessThan(4);
});

test("blocks dropping a meeting onto a past time", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await openCalendar(page);
  await createEvent(page, "Afternoon sync");

  // Scroll to show 7 AM – 12 PM so Monday 8:00 AM (past, since clock is Mon 10:00 AM) is in view.
  await page.locator(".calendar-week-scroll").evaluate((el) => { el.scrollTop = 7 * 64; });
  const before = (await page.locator(".calendar-schedule-event", { hasText: "Afternoon sync" }).first().boundingBox())!;
  await dragBlockToColumn(page, "Afternoon sync", 0, 0.16);
  const preview = page.locator(".calendar-create-selection");
  await expect(preview).toHaveAttribute("data-invalid", "true");
  await expect(preview).toContainText("Past time");
  await page.mouse.up();

  await expect(page.getByText("Meetings can only be moved to a future time.")).toBeVisible();
  const after = (await page.locator(".calendar-schedule-event", { hasText: "Afternoon sync" }).first().boundingBox())!;
  expect(Math.abs(after.y - before.y)).toBeLessThan(2);
  expect(Math.abs(after.x - before.x)).toBeLessThan(2);
});

test("prompts before moving a meeting with guests and still opens details on click", async ({ page }) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await openCalendar(page);
  await createEvent(page, "Client review", "guest@example.com");

  // Close the newly created event details first, then click the block to verify click opens details.
  await page.getByRole("button", { name: "Close Event Details", exact: true }).click();
  await expect(page.getByRole("region", { name: "Client review details" })).toBeHidden();
  await page.locator(".calendar-schedule-event", { hasText: "Client review" }).first().click();
  await expect(page.getByRole("region", { name: "Client review details" })).toBeVisible();

  const before = (await page.locator(".calendar-schedule-event", { hasText: "Client review" }).first().boundingBox())!;
  await dragBlockToColumn(page, "Client review", 3, 0.5);
  await page.mouse.up();

  const confirm = page.getByRole("dialog", { name: "Move Event" });
  await expect(confirm).toBeVisible();
  await expect(confirm.getByText("Guests will be notified of the new time.")).toBeVisible();
  await confirm.getByRole("button", { name: "Cancel", exact: true }).click();
  await expect(confirm).toBeHidden();
  const unchanged = (await page.locator(".calendar-schedule-event", { hasText: "Client review" }).first().boundingBox())!;
  expect(Math.abs(unchanged.x - before.x)).toBeLessThan(2);

  await dragBlockToColumn(page, "Client review", 3, 0.5);
  await page.mouse.up();
  await expect(confirm).toBeVisible();
  await confirm.getByRole("button", { name: "Move Event", exact: true }).click();
  await expect(confirm).toBeHidden();
  await expect(page.getByText(/Moved “Client review” to/)).toBeVisible();
  const moved = (await page.locator(".calendar-schedule-event", { hasText: "Client review" }).first().boundingBox())!;
  expect(moved.x).toBeGreaterThan(before.x + before.width);
});
