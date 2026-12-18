export type Label = {
  id: string;
  name: string;
  kind: "system" | "user" | string;
  color?: string | null;
};

export type SplitInboxMatchKind = "domain" | "label" | "pattern";

/** Scoped to one account — a split inbox never pulls mail out of a different account's inbox, even when viewing every account merged together. */
export type SplitInbox = {
  id: string;
  name: string;
  matchKind: SplitInboxMatchKind;
  matchValue: string;
  sortOrder: number;
  createdAt: string;
  accountId: string;
};

/** Global (not per-account) — unlike a `SplitInbox`, a snippet has no owning account. */
export type Snippet = {
  id: string;
  name: string;
  body: string;
  createdAt: string;
};

/**
 * Conversation counts scoped to one account or merged across all accounts.
 * Main excludes conversations claimed by a rule-based split.
 */
export type MailboxUnreadCounts = {
  inbox: number;
  splits: Record<string, number>;
  inboxTotal: number;
  splitTotals: Record<string, number>;
  /** Total starred conversations, including read and archived mail. */
  starred?: number;
};
