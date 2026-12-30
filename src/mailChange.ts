import type { MailboxKind } from "./commands";

/** Burst of account polls and folder batches collapse into one UI refresh. */
export const MAIL_EVENT_COALESCE_MS = 400;

/**
 * Longest a steady stream of events may postpone a refresh, measured from the
 * first event still waiting. Without it a chatty account starves the UI.
 */
export const MAIL_EVENT_MAX_WAIT_MS = 2000;

/** Trailing debounce of `MAIL_EVENT_COALESCE_MS`, forced out after `MAIL_EVENT_MAX_WAIT_MS`. */
export function createMailEventCoalescer(flush: () => void) {
  let timer: ReturnType<typeof setTimeout> | undefined;
  let firstAt = 0;
  const cancel = () => {
    if (timer !== undefined) clearTimeout(timer);
    timer = undefined;
  };
  const run = () => {
    timer = undefined;
    flush();
  };
  return {
    schedule() {
      const now = Date.now();
      if (timer === undefined) firstAt = now;
      else clearTimeout(timer);
      const untilMaxWait = Math.max(0, firstAt + MAIL_EVENT_MAX_WAIT_MS - now);
      timer = setTimeout(run, Math.min(MAIL_EVENT_COALESCE_MS, untilMaxWait));
    },
    cancel,
  };
}

/** Payload of the backend's `unread-counts-changed` event. */
export type MailChangedEvent = {
  accountId: string;
  /** Inbox membership or unread state changed. */
  inbox: boolean;
  sent: boolean;
  trash: boolean;
  allMail: boolean;
  snoozed: boolean;
};

/**
 * Validates an untrusted `unread-counts-changed` payload. Older emitters
 * sent only the account id, meaning every visible mailbox. Otherwise the
 * payload must be an object with a non-empty string `accountId`; the five
 * flags are coerced strictly (`=== true`), so a missing or non-boolean flag
 * becomes `false` rather than `undefined`, and partial flag additions stay
 * tolerant. Returns `null` for anything else — including an empty-string
 * account id — so callers skip the event instead of throwing or keying
 * state by `undefined`.
 */
export function normalizeMailChanged(payload: unknown): MailChangedEvent | null {
  if (typeof payload === "string") {
    return payload
      ? { accountId: payload, inbox: true, sent: true, trash: true, allMail: true, snoozed: true }
      : null;
  }
  if (typeof payload !== "object" || payload === null || Array.isArray(payload)) return null;
  const candidate = payload as { accountId?: unknown; inbox?: unknown; sent?: unknown; trash?: unknown; allMail?: unknown; snoozed?: unknown };
  if (typeof candidate.accountId !== "string" || !candidate.accountId) return null;
  return {
    accountId: candidate.accountId,
    inbox: candidate.inbox === true,
    sent: candidate.sent === true,
    trash: candidate.trash === true,
    allMail: candidate.allMail === true,
    snoozed: candidate.snoozed === true,
  };
}

export function mergeMailChanged(left: MailChangedEvent, right: MailChangedEvent): MailChangedEvent {
  return {
    accountId: left.accountId,
    inbox: left.inbox || right.inbox,
    sent: left.sent || right.sent,
    trash: left.trash || right.trash,
    allMail: left.allMail || right.allMail,
    snoozed: left.snoozed || right.snoozed,
  };
}

/** Whether committed threads can show up in the mailbox the user has open. */
export function mailChangeAffectsMailbox(
  change: MailChangedEvent,
  mailbox: MailboxKind,
  { includesArchived = false }: { includesArchived?: boolean } = {},
): boolean {
  switch (mailbox) {
    case "inbox":
    case "split":
      // Starred and all-mail searches list archived threads, which only the
      // All Mail flag reports (it also covers Sent-only threads).
      return change.inbox || (includesArchived && change.allMail);
    case "sent":
      return change.sent;
    case "trash":
      return change.trash;
    case "allMail":
      return change.allMail;
    case "snoozed":
      return change.snoozed;
    case "drafts":
    case "outbox":
      return false;
  }
}

/** Per-account Inbox badges follow Inbox unread, including mail waking from snooze. */
export function mailChangeAffectsUnreadCounts(change: MailChangedEvent): boolean {
  return change.inbox || change.snoozed;
}

/** Mailbox badges also count Starred (archived included) and Trash. */
export function mailChangeAffectsMailboxUnreadCounts(change: MailChangedEvent): boolean {
  return change.inbox || change.snoozed || change.allMail || change.trash;
}
