import { describe, expect, it } from "vitest";
import { createDemoSharingClient } from "./demoClient";

const attachments: Record<string, { filename: string; size: number }> = {
  "m1/a-report": { filename: "report.pdf", size: 90_000 },
  "m1/a-exe": { filename: "invoice.exe", size: 9_000 },
  "m1/a-html": { filename: "page.html", size: 4_000 },
};

const client = () => createDemoSharingClient((messageId, attachmentId) => attachments[`${messageId}/${attachmentId}`]);

describe("demo sharing client", () => {
  it("reports ready and issues a three-day link for a stored attachment", async () => {
    const sharing = client();
    await expect(sharing.status()).resolves.toEqual({ state: "ready", message: null });

    const link = await sharing.shareAttachment("m1", "a-report");
    expect(link.filename).toBe("report.pdf");
    expect(link.size).toBe(90_000);
    expect(link.url).toContain("expires=259200");
    expect(Date.parse(link.linkExpiresAt) - Date.now()).toBeGreaterThan(3 * 86_400_000 - 5_000);
    expect(link.storedUntil).toBe(link.linkExpiresAt);
  });

  it("reuses the stored copy on a second share instead of creating a new one", async () => {
    const sharing = client();
    const first = await sharing.shareAttachment("m1", "a-report");
    const second = await sharing.shareAttachment("m1", "a-report");
    expect(second.id).toBe(first.id);
    expect(await sharing.listSharedLinks()).toHaveLength(1);
  });

  it("refuses blocked files and unknown attachments", async () => {
    const sharing = client();
    await expect(sharing.shareAttachment("m1", "a-exe")).rejects.toThrow(".exe files can run code");
    await expect(sharing.shareAttachment("m1", "a-missing")).rejects.toThrow("Attachment not found");
    await expect(sharing.shareAttachment("m1", "a-html")).resolves.toMatchObject({ filename: "page.html" });
    expect(await sharing.listSharedLinks()).toHaveLength(1);
  });

  it("reissues 1 and 7 day links, raises the stored expiry, and copies until the current expiry with null", async () => {
    const sharing = client();
    const link = await sharing.shareAttachment("m1", "a-report");

    const oneDay = await sharing.reissueShareLink(link.id, 1);
    expect(oneDay.url).toContain("expires=86400");
    expect(oneDay.storedUntil).toBe(link.storedUntil);

    const sevenDays = await sharing.reissueShareLink(link.id, 7);
    expect(sevenDays.url).toContain("expires=604800");
    expect(Date.parse(sevenDays.linkExpiresAt)).toBeGreaterThan(Date.parse(link.linkExpiresAt));
    expect(sevenDays.storedUntil).toBe(sevenDays.linkExpiresAt);

    const untilExpiry = await sharing.reissueShareLink(link.id, null);
    expect(untilExpiry.linkExpiresAt).toBe(sevenDays.storedUntil);

    await expect(sharing.reissueShareLink(link.id, 2)).rejects.toThrow("1, 3, or 7 days");
    await expect(sharing.reissueShareLink("missing", 1)).rejects.toThrow("no longer exists");
  });

  it("stops sharing idempotently; reissue then refuses the stopped copy", async () => {
    const sharing = client();
    const link = await sharing.shareAttachment("m1", "a-report");

    await sharing.stopSharing(link.id);
    await sharing.stopSharing(link.id);
    await sharing.stopSharing("missing");

    await expect(sharing.reissueShareLink(link.id, null)).rejects.toThrow("has been stopped");
    const rows = await sharing.listSharedLinks();
    expect(rows).toHaveLength(1);
    const row = rows[0];
    if (!row) throw new Error("expected one shared link");
    expect(row).toMatchObject({ id: link.id, filename: "report.pdf" });
    expect(row.deletedAt).not.toBeNull();
  });

  it("lists newest first", async () => {
    const sharing = client();
    await sharing.shareAttachment("m1", "a-report");
    await new Promise((resolve) => setTimeout(resolve, 5));
    await sharing.shareAttachment("m1", "a-html");
    expect((await sharing.listSharedLinks()).map((row) => row.filename)).toEqual(["page.html", "report.pdf"]);
  });
});
