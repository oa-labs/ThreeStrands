import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  MAIL_EVENT_COALESCE_MS,
  MAIL_EVENT_MAX_WAIT_MS,
  createMailEventCoalescer,
  mailChangeAffectsMailbox,
  mailChangeAffectsMailboxUnreadCounts,
  mailChangeAffectsUnreadCounts,
  mergeMailChanged,
  normalizeMailChanged,
  type MailChangedEvent,
} from "./mailChange";

const none: MailChangedEvent = { accountId: "a", inbox: false, sent: false, trash: false, allMail: false, snoozed: false };

describe("createMailEventCoalescer", () => {
  beforeEach(() => { vi.useFakeTimers(); });
  afterEach(() => { vi.useRealTimers(); });

  it("waits for the stream to go quiet, then flushes once", () => {
    const flush = vi.fn();
    const coalescer = createMailEventCoalescer(flush);
    coalescer.schedule();
    vi.advanceTimersByTime(MAIL_EVENT_COALESCE_MS - 1);
    coalescer.schedule();
    vi.advanceTimersByTime(MAIL_EVENT_COALESCE_MS - 1);
    expect(flush).not.toHaveBeenCalled();
    vi.advanceTimersByTime(1);
    expect(flush).toHaveBeenCalledTimes(1);
  });

  it("flushes a steady stream by the max wait, measured from the first event", () => {
    const flush = vi.fn();
    const coalescer = createMailEventCoalescer(flush);
    let elapsed = 0;
    while (elapsed < MAIL_EVENT_MAX_WAIT_MS) {
      coalescer.schedule();
      vi.advanceTimersByTime(300);
      elapsed += 300;
      if (elapsed < MAIL_EVENT_MAX_WAIT_MS) expect(flush).not.toHaveBeenCalled();
    }
    expect(flush).toHaveBeenCalledTimes(1);
    // The next event starts a fresh window.
    coalescer.schedule();
    vi.advanceTimersByTime(MAIL_EVENT_COALESCE_MS);
    expect(flush).toHaveBeenCalledTimes(2);
  });

  it("cancels a pending flush", () => {
    const flush = vi.fn();
    const coalescer = createMailEventCoalescer(flush);
    coalescer.schedule();
    coalescer.cancel();
    vi.advanceTimersByTime(MAIL_EVENT_MAX_WAIT_MS);
    expect(flush).not.toHaveBeenCalled();
  });
});

describe("normalizeMailChanged", () => {
  it("keeps the legacy string payload meaning every mailbox changed", () => {
    expect(normalizeMailChanged("a@example.com")).toEqual({
      accountId: "a@example.com", inbox: true, sent: true, trash: true, allMail: true, snoozed: true,
    });
  });

  it("preserves each boolean flag, keeping false flags false", () => {
    expect(normalizeMailChanged({
      accountId: "a@example.com", inbox: true, sent: false, trash: true, allMail: false, snoozed: true,
    })).toEqual({
      accountId: "a@example.com", inbox: true, sent: false, trash: true, allMail: false, snoozed: true,
    });
    expect(normalizeMailChanged({
      accountId: "a@example.com", inbox: false, sent: false, trash: false, allMail: false, snoozed: false,
    })).toEqual({
      accountId: "a@example.com", inbox: false, sent: false, trash: false, allMail: false, snoozed: false,
    });
  });

  it("coerces missing or non-boolean flags to false instead of undefined", () => {
    expect(normalizeMailChanged({ accountId: "a@example.com" })).toEqual({
      accountId: "a@example.com", inbox: false, sent: false, trash: false, allMail: false, snoozed: false,
    });
    expect(normalizeMailChanged({
      accountId: "a@example.com", inbox: 1, sent: "yes", trash: true, allMail: null, snoozed: {},
    })).toEqual({
      accountId: "a@example.com", inbox: false, sent: false, trash: true, allMail: false, snoozed: false,
    });
  });

  it.each<unknown>([
    null,
    undefined,
    42,
    true,
    [],
    ["a@example.com"],
    {},
    { accountId: null },
    { accountId: 123 },
    { accountId: "" },
    { accountId: true },
    { inbox: true },
    "",
  ])("returns null for invalid payload %j", (payload) => {
    expect(() => normalizeMailChanged(payload)).not.toThrow();
    expect(normalizeMailChanged(payload)).toBeNull();
  });

  it("never feeds invalid values into merge or the filters", () => {
    const valid = normalizeMailChanged({ accountId: "a@example.com", inbox: true });
    expect(valid).not.toBeNull();
    const merged = mergeMailChanged(valid!, { ...none, sent: true });
    expect(merged).toEqual({ accountId: "a@example.com", inbox: true, sent: true, trash: false, allMail: false, snoozed: false });
    expect(mailChangeAffectsUnreadCounts(merged)).toBe(true);
    expect(mailChangeAffectsMailboxUnreadCounts(merged)).toBe(true);
    // Callers skip null before merging or filtering, as the production
    // handlers do; assert the guard pattern they rely on.
    for (const payload of [null, {}, { accountId: 1 }]) {
      const change = normalizeMailChanged(payload);
      if (!change) continue;
      throw new Error(`expected null for ${JSON.stringify(payload)}`);
    }
  });
});

describe("mailChange filters", () => {
  it("treats archived-inclusive views as affected by All Mail changes only when asked", () => {
    const archived = { ...none, allMail: true };
    expect(mailChangeAffectsMailbox(archived, "inbox")).toBe(false);
    expect(mailChangeAffectsMailbox(archived, "split")).toBe(false);
    expect(mailChangeAffectsMailbox(archived, "split", { includesArchived: true })).toBe(true);
    expect(mailChangeAffectsMailbox(archived, "inbox", { includesArchived: true })).toBe(true);
    expect(mailChangeAffectsMailbox({ ...none, sent: true }, "inbox", { includesArchived: true })).toBe(false);
  });

  it("splits Inbox badges from mailbox badges", () => {
    expect(mailChangeAffectsUnreadCounts({ ...none, allMail: true })).toBe(false);
    expect(mailChangeAffectsMailboxUnreadCounts({ ...none, allMail: true })).toBe(true);
    expect(mailChangeAffectsMailboxUnreadCounts({ ...none, trash: true })).toBe(true);
    expect(mailChangeAffectsMailboxUnreadCounts({ ...none, sent: true })).toBe(false);
  });
});
