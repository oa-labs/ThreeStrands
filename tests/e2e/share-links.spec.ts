import { expect, test } from "@playwright/test";

test("copies a share link from the attachment chip and reissues it for 1 day from the notice", async ({ page }) => {
  await page.addInitScript(() => {
    const copied: string[] = [];
    Object.defineProperty(navigator, "clipboard", {
      configurable: true,
      value: {
        writeText: async (text: string) => {
          copied.push(text);
        },
      },
    });
    (window as unknown as { copiedShareLinks: string[] }).copiedShareLinks = copied;
  });
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Welcome to ThreeStrands" })).toBeVisible();

  const share = page.getByRole("button", { name: "Copy share link for threestrands-shortcuts.txt" });
  await expect(share).toBeVisible();
  await share.click();

  const toast = page.locator(".toast");
  await expect(toast).toContainText(/Link copied · expires/);
  await expect(toast.getByRole("button", { name: "1 day" })).toBeVisible();
  await expect(toast.getByRole("button", { name: "7 days" })).toBeVisible();
  const copiedLinks = () => page.evaluate(() =>
    (window as unknown as { copiedShareLinks: string[] }).copiedShareLinks);
  expect(await copiedLinks()).toEqual([
    expect.stringContaining("demo.threestrands.local/shared/demo-share-1"),
  ]);
  expect((await copiedLinks())[0]).toContain("expires=259200");

  await toast.getByRole("button", { name: "1 day" }).click();
  await expect(toast).toContainText(/Link copied · expires/);
  const after = await copiedLinks();
  expect(after).toHaveLength(2);
  expect(after[1]).toContain("expires=86400");
});
