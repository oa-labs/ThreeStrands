import { expect, test } from "@playwright/test";

test("copies a share link from the attachment chip, reissues it for 1 day, and stops it from the notice", async ({ page, context, browserName }) => {
  // Headless Chromium denies clipboard writes unless granted; WebKit allows
  // them during a click and has no such permission.
  if (browserName === "chromium") await context.grantPermissions(["clipboard-read", "clipboard-write"]);
  // Records what is copied but keeps the browser's real clipboard.write, so a
  // write WebKit refuses (one outside the click) fails this test.
  await page.addInitScript(() => {
    const copied: string[] = [];
    const clipboard = navigator.clipboard;
    const write = clipboard.write.bind(clipboard);
    clipboard.write = async (items: ClipboardItem[]) => {
      const written = write(items);
      const text = items[0].getType("text/plain").then((blob) => blob.text());
      await written;
      copied.push(await text);
    };
    clipboard.writeText = async () => {
      throw new Error("Share links must be copied with clipboard.write during the click.");
    };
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
  await expect(toast.getByRole("button", { name: "Stop Sharing" })).toBeVisible();
  const copiedLinks = () => page.evaluate(() =>
    (window as unknown as { copiedShareLinks: string[] }).copiedShareLinks);
  await expect.poll(copiedLinks).toEqual([
    expect.stringContaining("demo.threestrands.local/shared/demo-share-1"),
  ]);
  expect((await copiedLinks())[0]).toContain("expires=259200");

  await toast.getByRole("button", { name: "1 day" }).click();
  await expect(toast).toContainText(/Link copied · expires/);
  await expect.poll(async () => (await copiedLinks()).length).toBe(2);
  expect((await copiedLinks())[1]).toContain("expires=86400");

  await toast.getByRole("button", { name: "Stop Sharing" }).click();
  await expect(toast).toContainText("Stopped sharing threestrands-shortcuts.txt. Its links no longer work.");
});

test("keeps the chip's icon segments full width when the chip is squeezed", async ({ page }) => {
  await page.goto("/");
  await expect(page.getByRole("heading", { name: "Welcome to ThreeStrands" })).toBeVisible();
  // Several chips share a grid column narrower than any one chip's content;
  // squeeze the only demo chip the same way.
  await page.addStyleTag({ content: ".message-attachments { grid-template-columns: 220px; }" });

  const name = "threestrands-shortcuts.txt";
  const segments = [
    page.getByRole("button", { name: `Save ${name} as…` }),
    page.getByRole("button", { name: `Copy share link for ${name}` }),
    page.getByRole("button", { name: /^(Un)?star threestrands-shortcuts\.txt$/i }),
  ];
  const boxes: { x: number; width: number }[] = [];
  for (const segment of segments) {
    await expect(segment).toBeVisible();
    const button = (await segment.boundingBox())!;
    const icon = (await segment.locator("svg").first().boundingBox())!;
    boxes.push(button);
    // The icon sits in the middle of its segment.
    expect(Math.abs(icon.x + icon.width / 2 - (button.x + button.width / 2))).toBeLessThanOrEqual(1);
  }
  // No segment runs under the next one.
  for (let i = 1; i < boxes.length; i += 1) {
    expect(boxes[i - 1].x + boxes[i - 1].width).toBeLessThanOrEqual(boxes[i].x + 0.5);
  }
});
