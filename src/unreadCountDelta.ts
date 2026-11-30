import type { MailboxUnreadCounts, Thread, UnreadCounts } from "./domain";

/** A change to the mailbox tab badges. Only the bucket the change landed in is set. */
export type MailboxUnreadDelta = {
  inbox: number;
  starred: number;
  splits: Record<string, number>;
};

/** Which tab badge the rows of the list on screen count toward, when that is knowable. */
export type UnreadBucket = { kind: "inbox" } | { kind: "split"; splitId: string };

/** Mirrors the backend's Inbox unread query: unarchived, untrashed, not actively snoozed. */
export function countsAsInboxUnread(thread: Thread): boolean {
  return thread.unread && !thread.archived && !thread.trashed && !thread.snoozedUntil;
}

/** Mirrors the backend's starred total: starred mail that is not in Trash or Spam. */
export function countsAsStarred(thread: Thread): boolean {
  return thread.starred && !thread.trashed && !thread.labels.includes("SPAM");
}

export type UnreadChange = {
  /** Per-account Inbox unread change, keyed by account email. */
  accounts: Record<string, number>;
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
    const inbox = Number(countsAsInboxUnread(after)) - Number(countsAsInboxUnread(before));
    const starred = Number(countsAsStarred(after)) - Number(countsAsStarred(before));
    if (before.snoozedUntil && inbox !== 0) change.certain = false;
    if (inbox !== 0) change.accounts[before.accountId] = (change.accounts[before.accountId] ?? 0) + inbox;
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

export function applyAccountDelta(counts: UnreadCounts, delta: Record<string, number>): UnreadCounts {
  const next = { ...counts };
  for (const [accountId, value] of Object.entries(delta)) next[accountId] = Math.max(0, (next[accountId] ?? 0) + value);
  return next;
}
