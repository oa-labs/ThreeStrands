import { describe, expect, it } from "vitest";
import type { InboxAgentProposal } from "./domain";
import {
  formatMessageExcerpt,
  formatRelativeRunTime,
  formatScheduleLabel,
  formatShortAge,
  proposalPriorityRank,
  sortProposals,
} from "./inboxAssistantCard";

function makeProposal(overrides: Partial<InboxAgentProposal>): InboxAgentProposal {
  return {
    id: "p",
    agentId: "stale_reads",
    accountId: "you@example.com",
    threadId: "t",
    threadRevision: "2026-11-10T00:00:00Z",
    threadSubject: "Subject",
    threadSender: "sender@example.com",
    threadLastReceivedAt: "2026-11-10T00:00:00Z",
    threadSnippet: "Snippet",
    threadUnread: true,
    threadStarred: false,
    kind: "archive_with_summary",
    state: "pending",
    headline: "Headline",
    reason: "Reason",
    payload: {},
    evidence: [],
    createdAt: 100,
    updatedAt: 100,
    ...overrides,
  };
}

describe("inboxAssistantCard sorting and formatting helpers", () => {
  it("ranks proposals by priority: deadline, draft_reply, resolved/expired, summary, digest, hygiene", () => {
    const deadline = makeProposal({ id: "deadline", kind: "archive_with_summary", payload: { deadline: "Dec 16" } });
    const reply = makeProposal({ id: "reply", kind: "draft_reply" });
    const resolved = makeProposal({ id: "resolved", kind: "archive_as_resolved" });
    const expired = makeProposal({ id: "expired", kind: "archive_as_expired" });
    const summary = makeProposal({ id: "summary", kind: "archive_with_summary" });
    const digest = makeProposal({ id: "digest", kind: "digest_item" });
    const hygiene = makeProposal({ id: "hygiene", kind: "sender_hygiene" });

    expect(proposalPriorityRank(deadline)).toBe(0);
    expect(proposalPriorityRank(reply)).toBe(1);
    expect(proposalPriorityRank(resolved)).toBe(2);
    expect(proposalPriorityRank(expired)).toBe(2);
    expect(proposalPriorityRank(summary)).toBe(3);
    expect(proposalPriorityRank(digest)).toBe(4);
    expect(proposalPriorityRank(hygiene)).toBe(5);

    const sorted = sortProposals([hygiene, summary, digest, expired, reply, deadline, resolved], "priority");
    expect(sorted.map((p) => p.id)).toEqual(["deadline", "reply", "expired", "resolved", "summary", "digest", "hygiene"]);
  });

  it("sorts proposals by oldest, newest, and recently suggested", () => {
    const oldHighCreated = makeProposal({ id: "old", threadLastReceivedAt: "2026-11-01T00:00:00Z", createdAt: 300 });
    const midLowCreated = makeProposal({ id: "mid", threadLastReceivedAt: "2026-11-10T00:00:00Z", createdAt: 100 });
    const newMidCreated = makeProposal({ id: "new", threadLastReceivedAt: "2026-11-20T00:00:00Z", createdAt: 200 });

    expect(sortProposals([midLowCreated, newMidCreated, oldHighCreated], "oldest").map((p) => p.id)).toEqual([
      "old",
      "mid",
      "new",
    ]);
    expect(sortProposals([midLowCreated, oldHighCreated, newMidCreated], "newest").map((p) => p.id)).toEqual([
      "new",
      "mid",
      "old",
    ]);
    expect(sortProposals([midLowCreated, newMidCreated, oldHighCreated], "recent").map((p) => p.id)).toEqual([
      "old",
      "new",
      "mid",
    ]);
  });

  it("formats schedule labels, short age, and relative run times", () => {
    expect(formatScheduleLabel(24)).toBe("Daily");
    expect(formatScheduleLabel(168)).toBe("Weekly");
    expect(formatScheduleLabel(null)).toBe("Manual");

    const nowMs = Date.parse("2026-11-28T12:00:00Z");
    const nowSec = Math.floor(nowMs / 1000);
    expect(formatRelativeRunTime(nowSec - 20, nowMs)).toBe("Just now");
    expect(formatRelativeRunTime(nowSec - 15 * 60, nowMs)).toBe("15m ago");
    expect(formatRelativeRunTime(nowSec - 5 * 3600, nowMs)).toBe("5h ago");
    expect(formatRelativeRunTime(nowSec - 3 * 86400, nowMs)).toBe("3d ago");
    expect(formatRelativeRunTime(nowSec - 20 * 86400, nowMs)).toContain("2026");

    expect(formatShortAge("not-a-date")).toBe("");
    expect(formatShortAge(new Date(Date.now() - 5 * 86_400_000).toISOString())).toBe("5d");
  });

  it("normalizes plain text, strips fallback HTML safely, and truncates long excerpts", () => {
    expect(formatMessageExcerpt("Line 1\r\n\r\n\r\n\r\nLine 2  \n")).toEqual({
      text: "Line 1\n\nLine 2",
      truncated: false,
    });
    expect(formatMessageExcerpt("", "<style>p{color:red}</style><p>Hello &amp; welcome</p><p>World</p>")).toEqual({
      text: "Hello & welcome\nWorld",
      truncated: false,
    });
    const long = "a".repeat(650);
    const truncated = formatMessageExcerpt(long, undefined, 600);
    expect(truncated.truncated).toBe(true);
    expect(truncated.text.length).toBe(601);
    expect(truncated.text.endsWith("…")).toBe(true);
  });
});
