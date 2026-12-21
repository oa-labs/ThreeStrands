import type { MailboxKind } from "./commands";
import type { Label, LabelModel } from "./domain";

const CATEGORY_PREFIX = "CATEGORY_";

// These Gmail system labels describe individual messages or duplicate state
// that already has dedicated controls in the reader. A thread can legitimately
// contain both INBOX and SENT messages, but presenting both as conversation
// labels makes the conversation itself look as though it lives in two places.
const MESSAGE_STATE_LABELS = new Set(["SENT", "DRAFT", "UNREAD", "STARRED"]);

/** Gmail's system category labels (CATEGORY_UPDATES, CATEGORY_SOCIAL, ...) carry
 * their raw id as the display name. Drop the prefix so they read as "UPDATES",
 * "SOCIAL", etc. */
export function formatLabelName(label: Pick<Label, "name">): string {
  return label.name.startsWith(CATEGORY_PREFIX) ? label.name.slice(CATEGORY_PREFIX.length) : label.name;
}

function labelDisplayRank(id: string): number {
  if (id === "INBOX") return 0;
  if (id.startsWith(CATEGORY_PREFIX)) return 1;
  return 2;
}

/** Orders a thread's label ids for display: INBOX first, then Gmail's category
 * labels, then everything else, preserving relative order within each group. */
export function sortLabelIdsForDisplay(ids: string[]): string[] {
  return [...ids].sort((a, b) => labelDisplayRank(a) - labelDisplayRank(b));
}

/** Removes message-level Gmail state from the labels shown for a conversation. */
export function labelIdsForConversationDisplay(ids: string[]): string[] {
  return sortLabelIdsForDisplay(ids.filter((id) => !MESSAGE_STATE_LABELS.has(id)));
}

// Gmail system labels that describe mailbox location or message state and
// already have dedicated controls elsewhere in the app (archive, trash,
// star, read/unread). Listing them as toggleable rows in the labels screen
// would duplicate those controls and let toggling one silently move a
// thread out of view.
const NON_MANAGEABLE_SYSTEM_LABEL_IDS = new Set([
  "INBOX",
  "SENT",
  "DRAFT",
  "TRASH",
  "SPAM",
  "UNREAD",
  "STARRED",
  "CHAT",
]);

/** Whether a label belongs in the "Manage labels" screen: every user label,
 * plus Gmail system labels (like IMPORTANT and the CATEGORY_* labels) that
 * don't already have a dedicated control elsewhere. A `folder` label (an IMAP
 * mailbox a conversation lives in) is a location, not something to toggle:
 * applying or removing it would silently move mail, so it never appears here. */
export function isManageableLabel(label: Pick<Label, "id" | "kind">): boolean {
  if (label.kind === "folder") return false;
  return label.kind === "user" || !NON_MANAGEABLE_SYSTEM_LABEL_IDS.has(label.id);
}

// Opaque provider ids that mean nothing to a reader until the account catalog
// has resolved them to a name: Gmail's `Label_18`, and IMAP's dynamic
// `lf:<label folder>` / `folder:<mailbox>` ids (the catalog carries the display
// name). Showing the raw id while the catalog loads would flash `lf:Clients`.
const OPAQUE_LABEL_ID = /^(label_\d+|lf:.*|folder:.*|imap-label:.*|kw:.*)$/i;

export type ConversationLabelGroups = {
  /** Gmail system/category labels, formatted for display (e.g. "UPDATES"). */
  systemLabelNames: string[];
  /** Labels the user (or an automation) applied deliberately, resolved
   * against the account's catalog so they carry a name, not just an id. */
  userLabels: Label[];
};

/**
 * Splits a conversation's labels into low-signal system context and
 * deliberately-applied user labels, so the two can be given different visual
 * weight instead of running together in one undifferentiated list.
 */
export function conversationLabelGroups(
  labelIds: string[],
  accountLabels: Label[] | undefined,
  omitLabelIds: Iterable<string> = [],
): ConversationLabelGroups {
  const omitted = new Set(omitLabelIds);
  const systemLabelNames: string[] = [];
  const userLabels: Label[] = [];
  for (const id of labelIdsForConversationDisplay(labelIds)) {
    if (omitted.has(id)) continue;
    const label = accountLabels?.find((candidate) => candidate.id === id);
    if (label?.kind === "user") {
      userLabels.push(label);
    } else if (label) {
      systemLabelNames.push(formatLabelName(label));
    } else if (!OPAQUE_LABEL_ID.test(id)) {
      // Opaque provider ids (Gmail "Label_18", IMAP "lf:Clients" / "folder:X")
      // are not useful UI; wait for the account catalog instead of briefly
      // flashing the id.
      systemLabelNames.push(id);
    }
  }
  return { systemLabelNames, userLabels };
}

/** The system label ids that merely name the folder currently open, so the
 * reader eyebrow can omit them as repeated information (a conversation in the
 * Inbox view need not say "INBOX"). Split tabs show inbox mail, so they omit
 * INBOX too. Mailboxes with no single system label (All Mail, Snoozed,
 * Outbox) omit nothing. SPAM is never omitted: Mail has no Spam folder, so
 * the label is the eyebrow's only statement that a conversation is spam. */
export function openMailboxSystemLabelIds(mailbox: MailboxKind): string[] {
  const ids = new Set<string>();
  switch (mailbox) {
    case "inbox":
    case "split":
      ids.add("INBOX");
      break;
    case "sent":
      ids.add("SENT");
      break;
    case "trash":
      ids.add("TRASH");
      break;
    case "drafts":
      ids.add("DRAFT");
      break;
    default:
      break;
  }
  return [...ids];
}

/** Which label actions the UI may offer for an account, derived from its
 * label model. Physical folders are managed separately from membership labels. */
export type LabelCapabilities = {
  canManageFolders: boolean;
  /** Existing user labels can be applied and removed. */
  canManageLabels: boolean;
  canCreateLabels: boolean;
  canDeleteLabels: boolean;
  /** Rename an existing user label is available. */
  canRenameLabels: boolean;
  /** Why labels are unavailable, when `canManageLabels` is false; null when
   * they are available. Provider-neutral, user-facing text. */
  unavailableReason: string | null;
};

/** Derives an account's label capabilities from its label model. Default
 * (`undefined`, e.g. before accounts load) is the permissive Gmail model, so
 * nothing is hidden spuriously while data is loading. */
export function labelCapabilities(labelModel: LabelModel | undefined): LabelCapabilities {
  switch (labelModel) {
    case "imapLabelFolders":
      return { canManageFolders: true, canManageLabels: true, canCreateLabels: true, canDeleteLabels: true, canRenameLabels: true, unavailableReason: null };
    case "imapKeywords":
      return { canManageFolders: true, canManageLabels: true, canCreateLabels: true, canDeleteLabels: false, canRenameLabels: false, unavailableReason: null };
    case "imapNoUserLabels":
      return {
        canManageFolders: true,
        canManageLabels: false,
        canCreateLabels: false,
        canDeleteLabels: false,
        canRenameLabels: false,
        unavailableReason: "This account uses folders.",
      };
    case "imapNativeLabels":
    case "gmailLabels":
    default:
      return { canManageFolders: false, canManageLabels: true, canCreateLabels: true, canDeleteLabels: true, canRenameLabels: true, unavailableReason: null };
  }
}
