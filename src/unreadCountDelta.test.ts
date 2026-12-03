import { describe, expect, it } from "vitest";
import type { Thread } from "./domain";
import {
  applyAccountDelta, applyMailboxDelta, countsAsInbox, countsAsStarred, mailboxDelta, unreadChange,
} from "./unreadCountDelta";

function thread(overrides: Partial<Thread> = {}): Thread {
  return {
    id: "t", providerThreadId: "t", accountId: "a@example.com", subject: "", snippet: "", participants: [],
    lastMessageAt: "2026-11-01T12:00:00Z", lastReceivedAt: "2026-11-01T12:00:00Z", unread: true, archived: false,
    trashed: false, starred: false, labels: ["INBOX"], summary: null, summaryGeneratedAt: null, summaryRevision: null,
    hasAttachments: false, ...overrides,
  };
}

describe("what counts toward a badge", () => {
  it.each([
    [{}, true],
    [{ unread: false }, true],
    [{ archived: true }, false],
    [{ trashed: true }, false],
    [{ snoozedUntil: "2026-12-01T09:00:00Z" }, false],
  ] as Array<[Partial<Thread>, boolean]>)("Inbox membership for %j is %s", (overrides, expected) => {
    expect(countsAsInbox(thread(overrides))).toBe(expected);
  });

  it.each([
    [{ starred: true }, true],
    [{ starred: true, archived: true, unread: false }, true],
    [{ starred: false }, false],
    [{ starred: true, trashed: true }, false],
    [{ starred: true, labels: ["SPAM"] }, false],
  ] as Array<[Partial<Thread>, boolean]>)("starred for %j is %s", (overrides, expected) => {
    expect(countsAsStarred(thread(overrides))).toBe(expected);
  });
});

describe("unreadChange", () => {
  it("sums per account and flags a snoozed row as uncertain", () => {
    const a = thread({ id: "1" });
    const b = thread({ id: "2", accountId: "b@example.com" });
    const change = unreadChange([[a, { ...a, archived: true }], [b, { ...b, trashed: true }]]);
    expect(change).toEqual({ accounts: { "a@example.com": { total: -1, unread: -1 }, "b@example.com": { total: -1, unread: -1 } }, inbox: -2, starred: 0, certain: true });

    const snoozed = thread({ snoozedUntil: "2026-12-01T09:00:00Z" });
    expect(unreadChange([[snoozed, { ...snoozed, snoozedUntil: null }]]).certain).toBe(false);
  });

  it("treats a read-only change of an already-hidden row as no change", () => {
    const archived = thread({ archived: true });
    expect(unreadChange([[archived, { ...archived, unread: false }]])).toMatchObject({ inbox: 0, certain: true, accounts: {} });
  });
});

describe("mailboxDelta", () => {
  const change = { accounts: {}, inbox: -2, starred: -1, certain: true };

  it("lands the Inbox change in the bucket of the list on screen", () => {
    expect(mailboxDelta(change, { kind: "inbox" })).toEqual({ inbox: -2, starred: -1, splits: {} });
    expect(mailboxDelta(change, { kind: "split", splitId: "work" })).toEqual({ inbox: 0, starred: -1, splits: { work: -2 } });
  });

  it("gives up only when an Inbox change has no known bucket", () => {
    expect(mailboxDelta(change, null)).toBeNull();
    expect(mailboxDelta({ ...change, inbox: 0 }, null)).toEqual({ inbox: 0, starred: -1, splits: {} });
  });
});

describe("applying deltas", () => {
  it("never drops a badge below zero and keeps an unknown Starred total unknown", () => {
    expect(applyMailboxDelta({ inbox: 1, splits: { work: 2 }, inboxTotal: 4, splitTotals: { work: 5 } }, { inbox: -3, starred: 0, splits: { work: -1, other: -1 } }))
      .toEqual({ inbox: 0, splits: { work: 1, other: 0 }, inboxTotal: 4, splitTotals: { work: 5 } });
    expect(applyMailboxDelta({ inbox: 1, splits: {}, starred: 4, inboxTotal: 4, splitTotals: { work: 5 } }, { inbox: 0, starred: -1, splits: {} }))
      .toEqual({ inbox: 1, splits: {}, starred: 3, inboxTotal: 4, splitTotals: { work: 5 } });
    expect(applyAccountDelta(
      { "a@example.com": { total: 1, unread: 1 } },
      { "a@example.com": { total: -2, unread: -2 }, "b@example.com": { total: 1, unread: 1 } },
    )).toEqual({ "a@example.com": { total: 0, unread: 0 }, "b@example.com": { total: 1, unread: 1 } });
  });
});
