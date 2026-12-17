import { expect, test } from "@playwright/test";

// WebKit (Tauri's macOS web view) doesn't focus a clicked button, so clicks
// inside the popover must not read as focus leaving it.
test("Go to Date jumps by typed date or month grid, and the month arrows keep it open", async ({ page }) => {
  await page.goto("/");
  await page.getByRole("button", { name: "Calendar (2)" }).click();
  await expect(page.getByRole("button", { name: "New Event…", exact: true })).toBeVisible();

  await page.getByRole("heading", { level: 1 }).getByRole("button").click();
  const popover = page.getByRole("dialog", { name: "Go to Date" });
  const field = popover.getByRole("textbox", { name: "Date" });
  await expect(field).toBeFocused();

  await popover.getByRole("button", { name: "Next Month" }).click();
  await popover.getByRole("button", { name: "Next Month" }).click();
  await expect(popover).toBeVisible();

  await field.fill("nonsense");
  await field.press("Enter");
  await expect(popover).toBeVisible();
  expect(await field.evaluate((input: HTMLInputElement) => input.validationMessage)).toContain("Enter a date such as");

  await field.fill("jun 15 2027");
  await field.press("Enter");
  await expect(popover).toBeHidden();
  await expect(page.getByRole("heading", { level: 1, name: "June 2027" })).toBeVisible();

  await page.keyboard.press("Shift+T");
  await expect(field).toBeFocused();
  await expect(field).toHaveValue("");
  await popover.getByRole("button", { name: "Next Month" }).click();
  await popover.getByRole("button", { name: "Wednesday, July 14, 2027" }).click();
  await expect(popover).toBeHidden();
  await expect(page.getByRole("heading", { level: 1, name: "July 2027" })).toBeVisible();
});
