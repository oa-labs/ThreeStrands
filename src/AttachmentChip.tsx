import { Download, ExternalLink, Link2, TriangleAlert } from "lucide-react";
import { useId, useState, type ReactNode } from "react";
import { HoverTooltip } from "./AppChrome";
import { attachmentRisk, shareBlockReason } from "./attachmentRisk";
import { attachmentSharingClient, type SharedLink, type SharingStatus } from "./attachmentSharingClient";
import { copyTextWhenReady } from "./copyTextWhenReady";
import type { MessageAttachment } from "./domain";
import { errorMessage } from "./errors";
import { FileStarButton } from "./FileStarButton";
import { ICON_SIZE } from "./iconSizes";
import { formatAttachmentSize, formatShareLinkExpiry, splitAttachmentName } from "./threadPresentation";
import type { Notice } from "./useNotice";

const UNCONFIGURED_SHARE_MESSAGE =
  "Set up a publishing destination in Settings → Notes → Publishing before sharing files.";

/**
 * One reader attachment: the filename opens the file in its default app, the
 * save segment writes a copy through a Save dialog, the share segment copies
 * an expiring download link, and the trailing star keeps it in Files. Each
 * target names its own verb in a tooltip, and the chip stretches to its grid
 * column so a column of chips shares a right edge. A file type that can harm
 * the computer carries a warning glyph and says why, and a file that cannot
 * be shared as a link shows the share segment disabled with the reason.
 */
export function AttachmentChip({ messageId, attachment, icon, starrable, sharable = false, onOpen, onSave, onNotice, onOpenPublishingSettings }: {
  messageId: string;
  attachment: MessageAttachment;
  icon: ReactNode;
  starrable: boolean;
  /** Offers Copy Share Link; calendar invitation chips pass nothing. */
  sharable?: boolean;
  onOpen(): void;
  onSave(): void;
  onNotice?: (notice: Notice) => void;
  /** Opens Settings → Notes → Publishing when sharing is not set up. */
  onOpenPublishingSettings?: () => void;
}) {
  const { base, extension } = splitAttachmentName(attachment.filename);
  const risk = attachmentRisk(attachment.filename, attachment.mimeType);
  const riskId = useId();
  const openLabel = `Open ${attachment.filename}`;
  const saveLabel = `Save ${attachment.filename} as…`;
  const shareLabel = `Copy share link for ${attachment.filename}`;
  const blockReason = sharable ? shareBlockReason(attachment.filename) : null;
  const shareReasonId = useId();
  const [sharing, setSharing] = useState(false);

  const showCopied = (link: SharedLink) => {
    onNotice?.({
      message: `Link copied · expires ${formatShareLinkExpiry(link.linkExpiresAt)}`,
      actions: [
        ...[1, 7].map((days) => ({
          label: `${days} day${days === 1 ? "" : "s"}`,
          run: () => void reissueFor(days, link.id),
        })),
        { label: "Stop Sharing", run: () => void stopSharing(link) },
      ],
    });
  };
  const stopSharing = async (link: SharedLink) => {
    try {
      await attachmentSharingClient.stop(link.id);
      onNotice?.({ message: `Stopped sharing ${link.filename}. Its links no longer work.` });
    } catch (reason) {
      onNotice?.({ message: errorMessage(reason) });
    }
  };
  // Each copy starts inside the click (see copyTextWhenReady); the link
  // arrives later. A rejection is reported once, through the link's promise.
  const copyLink = (link: Promise<SharedLink>) => {
    const copied = copyTextWhenReady(link.then((value) => value.url));
    copied.catch(() => undefined);
    return copied;
  };
  const reissueFor = async (days: number, id: string) => {
    setSharing(true);
    const link = attachmentSharingClient.reissue(id, days);
    const copied = copyLink(link);
    try {
      const issued = await link;
      await copied;
      showCopied(issued);
    } catch (reason) {
      onNotice?.({ message: errorMessage(reason) });
    } finally {
      setSharing(false);
    }
  };
  const share = async () => {
    if (sharing || blockReason) return;
    setSharing(true);
    const outcome = attachmentSharingClient.status().then(async (status): Promise<{ status: SharingStatus; link?: SharedLink }> =>
      status.state === "unconfigured" || status.state === "unsupported" || status.state === "failed"
        ? { status }
        : { status, link: await attachmentSharingClient.share(messageId, attachment.id) });
    const copied = copyLink(outcome.then((result) => result.link ?? Promise.reject(new Error("Sharing isn't set up."))));
    try {
      const result = await outcome;
      if (!result.link) {
        onOpenPublishingSettings?.();
        onNotice?.({
          message: result.status.message
            ?? (result.status.state === "unconfigured"
              ? UNCONFIGURED_SHARE_MESSAGE
              : "Share links aren't available yet. Set them up in Settings → Notes → Publishing."),
        });
        return;
      }
      await copied;
      showCopied(result.link);
    } catch (reason) {
      onNotice?.({ message: errorMessage(reason) });
    } finally {
      setSharing(false);
    }
  };

  return (
    <div className={`message-attachment${risk ? " message-attachment-risky" : ""}`}>
      <HoverTooltip label={risk ? `${openLabel} · ${risk.reason}` : openLabel} placement="bottom">
        <button type="button" className="attachment-badge" aria-label={openLabel} aria-describedby={risk ? riskId : undefined} onClick={onOpen}>
          {icon}
          <span className="attachment-name">
            <span className="attachment-name-base">{base}</span>
            {extension ? <span className="attachment-name-ext">{extension}</span> : null}
          </span>
          {risk ? <TriangleAlert className="attachment-risk" size={ICON_SIZE.xs} aria-hidden="true" /> : null}
          {risk ? <span id={riskId} hidden>{risk.reason}</span> : null}
          <small>{formatAttachmentSize(attachment.size)}</small>
          <ExternalLink size={ICON_SIZE.xs} aria-hidden="true" />
        </button>
      </HoverTooltip>
      <HoverTooltip label={saveLabel} placement="bottom">
        <button type="button" className="attachment-download" aria-label={saveLabel} onClick={onSave}>
          <Download size={ICON_SIZE.sm} aria-hidden="true" />
        </button>
      </HoverTooltip>
      {sharable ? <>
        <HoverTooltip label={blockReason ? `${shareLabel} · ${blockReason}` : shareLabel} placement="bottom">
          <button type="button" className="attachment-download" aria-label={shareLabel} aria-describedby={blockReason ? shareReasonId : undefined}
            disabled={Boolean(blockReason) || sharing} onClick={() => void share()}>
            <Link2 size={ICON_SIZE.sm} aria-hidden="true" />
          </button>
        </HoverTooltip>
        {blockReason ? <span id={shareReasonId} hidden>{blockReason}</span> : null}
      </> : null}
      {starrable ? <FileStarButton messageId={messageId} attachmentId={attachment.id} filename={attachment.filename} /> : null}
    </div>
  );
}
