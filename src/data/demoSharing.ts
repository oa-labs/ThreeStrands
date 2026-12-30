import { shareBlockReason } from "../attachmentRisk";
import type { DemoSharingClient, SharedLink, SharedLinkSummary } from "./clientTypes";
import { defaultDemoDataset } from "./demoDataset";
import { buildShowcaseDataset } from "./showcaseDataset";

type DemoSharedLinkRow = SharedLinkSummary & { messageId: string; attachmentId: string };

const DEMO_DAY_MS = 86_400_000;

/**
 * In-memory share links for the browser preview and frontend tests,
 * mirroring the native contract: a second share of a stored copy issues
 * a new link without "uploading" again, reissue refuses stopped and
 * expired copies, and stopping is safe to retry.
 */
export function createDemoSharingClient(
  findAttachment: (messageId: string, attachmentId: string) => { filename: string; size: number } | undefined,
): DemoSharingClient {
  let rows: DemoSharedLinkRow[] = [];
  let nextId = 1;
  const linkFor = (row: DemoSharedLinkRow, seconds: number, linkExpiresAt: string): SharedLink => ({
    id: row.id,
    filename: row.filename,
    size: row.size,
    url: `https://demo.threestrands.local/shared/${row.id}?expires=${seconds}`,
    linkExpiresAt,
    storedUntil: row.storedUntil,
  });
  const findRow = (id: string) => rows.find((row) => row.id === id);
  return {
    async status() {
      return { state: "ready", message: null };
    },
    async shareAttachment(messageId, attachmentId) {
      const found = findAttachment(messageId, attachmentId);
      if (!found) throw new Error("Attachment not found");
      const reason = shareBlockReason(found.filename);
      if (reason) throw new Error(reason);
      const now = Date.now();
      const linkExpiresAt = new Date(now + 3 * DEMO_DAY_MS).toISOString();
      const existing = rows.find((row) => !row.deletedAt && row.messageId === messageId && row.attachmentId === attachmentId && Date.parse(row.storedUntil) > now);
      if (existing) {
        if (Date.parse(linkExpiresAt) > Date.parse(existing.storedUntil)) existing.storedUntil = linkExpiresAt;
        return linkFor(existing, 3 * 86_400, linkExpiresAt);
      }
      const row: DemoSharedLinkRow = {
        id: `demo-share-${nextId++}`,
        filename: found.filename,
        size: found.size,
        createdAt: new Date(now).toISOString(),
        storedUntil: linkExpiresAt,
        deletedAt: null,
        messageId,
        attachmentId,
      };
      rows = [...rows, row];
      return linkFor(row, 3 * 86_400, linkExpiresAt);
    },
    async reissueShareLink(id, days) {
      if (days !== null && days !== 1 && days !== 3 && days !== 7) {
        throw new Error("Choose a link lifetime of 1, 3, or 7 days.");
      }
      const row = findRow(id);
      if (!row) throw new Error("That shared link no longer exists.");
      if (row.deletedAt) {
        throw new Error("This copy has been stopped, so it no longer has a share link. Share the file again to create a new one.");
      }
      const now = Date.now();
      if (Date.parse(row.storedUntil) <= now) throw new Error("This shared link has expired.");
      const seconds = days === null ? Math.round((Date.parse(row.storedUntil) - now) / 1000) : days * 86_400;
      const linkExpiresAt = days === null ? row.storedUntil : new Date(now + seconds * 1000).toISOString();
      if (days !== null && Date.parse(linkExpiresAt) > Date.parse(row.storedUntil)) row.storedUntil = linkExpiresAt;
      return linkFor(row, seconds, linkExpiresAt);
    },
    async stopSharing(id) {
      const row = findRow(id);
      if (!row || row.deletedAt) return;
      row.deletedAt = new Date().toISOString();
    },
    async listSharedLinks() {
      const cutoff = Date.now() - 30 * DEMO_DAY_MS;
      return rows
        .filter((row) => !row.deletedAt || Date.parse(row.deletedAt) > cutoff)
        .sort((a, b) => b.createdAt.localeCompare(a.createdAt))
        .map(({ messageId: _messageId, attachmentId: _attachmentId, ...summary }) => summary);
    },
  };
}

/** The demo sharing client behind `attachmentSharingClient` in the browser
 * preview. Attachments are looked up in the same datasets the demo mail
 * client seeds from, by the message ids those datasets derive. */
export const demoSharingClient: DemoSharingClient = createDemoSharingClient((messageId, attachmentId) => {
  const datasets = import.meta.env.VITE_DEMO_DATASET === "showcase"
    ? [buildShowcaseDataset()]
    : [defaultDemoDataset()];
  for (const dataset of datasets) {
    for (const [threadId, seeds] of Object.entries(dataset.messages)) {
      const index = seeds.findIndex((_seed, position) => (position === 0 ? `${threadId}-message` : `${threadId}-message-${position + 1}`) === messageId);
      if (index < 0) continue;
      const attachment = seeds[index]?.attachments?.find((candidate) => candidate.id === attachmentId);
      return attachment ? { filename: attachment.filename, size: attachment.size } : undefined;
    }
  }
  return undefined;
});
