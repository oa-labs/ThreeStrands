import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  MAIL_EVENT_COALESCE_MS,
  MAIL_EVENT_MAX_WAIT_MS,
  createMailEventCoalescer,
  mailChangeAffectsMailbox,
  mailChangeAffectsMailboxUnreadCounts,
  mailChangeAffectsUnreadCounts,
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
