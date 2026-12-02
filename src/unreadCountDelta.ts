import type { AccountInboxCounts, InboxCount, MailboxUnreadCounts, Thread } from "./domain";

/** A change to the mailbox tab badges. Only the bucket the change landed in is set. */
export type MailboxUnreadDelta = {
  inbox: number;
  starred: number;
  splits: Record<string, number>;
};

/** Which tab badge the rows of the list on screen count toward, when that is knowable. */
export type UnreadBucket = { kind: "inbox" } | { kind: "split"; splitId: string };

/** Mirrors Inbox membership for the account rail. */
export function countsAsInbox(thread: Thread): boolean {
  return !thread.archived && !thread.trashed && !thread.snoozedUntil;
}

/** Mirrors the backend's starred total: starred mail that is not in Trash or Spam. */
export function countsAsStarred(thread: Thread): boolean {
  return thread.starred && !thread.trashed && !thread.labels.includes("SPAM");
}

export type UnreadChange = {
  /** Per-account Inbox count changes, keyed by account email. */
  accounts: AccountInboxCounts;
  /** Net change in unread Inbox conversations across the changed rows. */
  inbox: number;
  starred: number;
  /**
   * False when the change cannot be applied without asking the backend: a
   * snoozed row changed (its snooze may or may not survive), or the row has
   * no known tab badge to adjust.
   */
  certain: boolean;
};

/** The unread effect of turning each `before` row into its `after` row. */
export function unreadChange(rows: ReadonlyArray<readonly [before: Thread, after: Thread]>): UnreadChange {
  const change: UnreadChange = { accounts: {}, inbox: 0, starred: 0, certain: true };
  for (const [before, after] of rows) {
    const beforeInInbox = countsAsInbox(before);
    const afterInInbox = countsAsInbox(after);
    const total = Number(afterInInbox) - Number(beforeInInbox);
    const inbox = Number(afterInInbox && after.unread) - Number(beforeInInbox && before.unread);
    const starred = Number(countsAsStarred(after)) - Number(countsAsStarred(before));
    if (before.snoozedUntil && total !== 0) change.certain = false;
    if (total !== 0 || inbox !== 0) {
      const account = change.accounts[before.accountId] ??= { total: 0, unread: 0 };
      account.total += total;
      account.unread += inbox;
    }
    change.inbox += inbox;
    change.starred += starred;
  }
  return change;
}

/** The tab badge change for `change`, or null when the rows' bucket is unknown. */
export function mailboxDelta(change: UnreadChange, bucket: UnreadBucket | null): MailboxUnreadDelta | null {
  if (change.inbox !== 0 && !bucket) return null;
  const delta: MailboxUnreadDelta = { inbox: 0, starred: change.starred, splits: {} };
  if (change.inbox !== 0 && bucket) {
    if (bucket.kind === "inbox") delta.inbox = change.inbox;
    else delta.splits[bucket.splitId] = change.inbox;
  }
  return delta;
}

export function applyMailboxDelta(counts: MailboxUnreadCounts, delta: MailboxUnreadDelta): MailboxUnreadCounts {
  const splits = { ...counts.splits };
  for (const [id, value] of Object.entries(delta.splits)) splits[id] = Math.max(0, (splits[id] ?? 0) + value);
  return {
    ...counts,
    inbox: Math.max(0, counts.inbox + delta.inbox),
    splits,
    ...(counts.starred === undefined && delta.starred === 0
      ? {}
      : { starred: Math.max(0, (counts.starred ?? 0) + delta.starred) }),
  };
}

export const EMPTY_INBOX_COUNT: InboxCount = { total: 0, unread: 0 };

export function applyAccountDelta(counts: AccountInboxCounts, delta: AccountInboxCounts): AccountInboxCounts {
  const next = { ...counts };
  for (const [accountId, change] of Object.entries(delta)) {
    const count = counts[accountId] ?? EMPTY_INBOX_COUNT;
    const unread = Math.max(0, count.unread + change.unread);
    next[accountId] = { total: Math.max(unread, count.total + change.total), unread };
  }
  return next;
}
