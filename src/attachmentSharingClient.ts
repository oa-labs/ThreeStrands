import { BOUNDED_LOCAL_READ, invokeWithPolicy, WAIT_FOR_NATIVE_COMPLETION } from "./invoke";
import { demoSharingClient } from "./data/demoClient";

import type { SharedLink, SharedLinkSummary, SharingStatus } from "./data/clientTypes";
import { isTauri } from "./runtime";

export type { SharedLink, SharedLinkSummary, SharingStatus } from "./data/clientTypes";

/** The browser preview and frontend tests have no native side, so they use
 * the demo sharing client, like `mailClient` uses the demo mail client. */
const demoClientEnabled = () => __DEMO_CLIENT__ && !isTauri();

export const attachmentSharingClient = {
  status: () => demoClientEnabled()
    ? demoSharingClient.status()
    : invokeWithPolicy<SharingStatus>("attachment_sharing_status", undefined, BOUNDED_LOCAL_READ),
  /** Uploads the attachment (or reuses its stored copy) and issues a
   * three-day link. */
  share: (messageId: string, attachmentId: string) => demoClientEnabled()
    ? demoSharingClient.shareAttachment(messageId, attachmentId)
    : invokeWithPolicy<SharedLink>("share_attachment", { messageId, attachmentId }, WAIT_FOR_NATIVE_COMPLETION),
  /** Issues a fresh link for a stored copy without uploading again.
   * `days` is 1, 3, or 7, or null for a link until the copy's expiry. */
  reissue: (id: string, days: number | null) => demoClientEnabled()
    ? demoSharingClient.reissueShareLink(id, days)
    : invokeWithPolicy<SharedLink>("reissue_share_link", { id, days }, WAIT_FOR_NATIVE_COMPLETION),
  stop: (id: string) => demoClientEnabled()
    ? demoSharingClient.stopSharing(id)
    : invokeWithPolicy<void>("stop_sharing", { id }, WAIT_FOR_NATIVE_COMPLETION),
  list: () => demoClientEnabled()
    ? demoSharingClient.listSharedLinks()
    : invokeWithPolicy<SharedLinkSummary[]>("list_shared_links", undefined, BOUNDED_LOCAL_READ),
};
