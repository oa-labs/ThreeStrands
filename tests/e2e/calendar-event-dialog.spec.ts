import { expect, test } from "@playwright/test";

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
  const create = dialog.getByRole("button", { name: "Create event", exact: true });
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
