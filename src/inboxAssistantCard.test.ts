import { describe, expect, it } from "vitest";
import type { InboxAgentRunCost, InboxAgentRunUsage, InboxAgentProposal } from "./domain";
import {
  formatMessageExcerpt,
  formatProposalParty,
  formatRelativeRunTime,
  formatScheduleLabel,
  describeRunCost,
  formatShortAge,
  isSafeForBatchArchive,
  priceRunUsage,
  projectedMonthlyCost,
  proposalKindLabel,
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

describe("assistant run cost", () => {
  const row = (overrides: Partial<InboxAgentRunUsage> = {}): InboxAgentRunUsage => ({
    provider: "openai",
    model: "gpt-x",
    requests: 2,
    inputTokens: 1_000_000,
    outputTokens: 500_000,
    reportedCostRequests: 0,
    reportedCostUsd: 0,
    ...overrides,
  });
  const run = (usage: InboxAgentRunUsage[], id = "r"): InboxAgentRunCost => ({ runId: id, finishedAt: 1, accountId: null, usage });
  const prices = { "openai:gpt-x": { inputPerMillion: 1, outputPerMillion: 2 } };

  it("uses the reported cost when every request reported one", () => {
    const cost = priceRunUsage([row({ reportedCostRequests: 2, reportedCostUsd: 0.04 })], {});
    expect(cost).toEqual({ requests: 2, tokens: 1_500_000, costUsd: 0.04, partlyUnpriced: false });
  });

  it("estimates from the entered price when the provider reported none", () => {
    expect(priceRunUsage([row()], prices)).toMatchObject({ costUsd: 2, partlyUnpriced: false });
  });

  it("marks a lower bound when only part of the usage can be priced", () => {
    const cost = priceRunUsage([row({ reportedCostRequests: 1, reportedCostUsd: 0.5 }), row({ model: "other", requests: 1 })], {});
    expect(cost).toMatchObject({ costUsd: 0.5, partlyUnpriced: true });
    expect(describeRunCost({ usageRecorded: true, usage: [row({ reportedCostRequests: 1, reportedCostUsd: 0.5 })] }, {})?.line).toBe("$0.50+");
  });

  it("has no cost, but keeps tokens, when nothing can be priced", () => {
    expect(priceRunUsage([row()], {})).toEqual({ requests: 2, tokens: 1_500_000, costUsd: null, partlyUnpriced: true });
    const described = describeRunCost({ usageRecorded: true, usage: [row()] }, {});
    expect(described?.line).toBe("1.5M tokens");
    expect(described?.title).toContain("Settings → AI Provider");
  });

  it("says no AI cost for a measured run without requests and nothing for an unmeasured one", () => {
    expect(priceRunUsage([], {})).toEqual({ requests: 0, tokens: 0, costUsd: 0, partlyUnpriced: false });
    expect(describeRunCost({ usageRecorded: true, usage: [] }, {})?.line).toBe("No AI cost");
    expect(describeRunCost({ usageRecorded: false, usage: [] }, {})).toBeNull();
    expect(describeRunCost({ usageRecorded: true, usage: [row()] }, prices)?.line).toBe("$2.00");
  });

  it("projects the monthly cost from the average run", () => {
    const runs = [run([row()], "a"), run([row({ requests: 1, inputTokens: 0, outputTokens: 0 })], "b")];
    // $2 and $0 average to $1 per run.
    expect(projectedMonthlyCost(runs, prices, 24)).toMatchObject({ perRunUsd: 1, monthlyUsd: 30, noAiCalls: false });
    expect(projectedMonthlyCost(runs, prices, 168)?.monthlyUsd).toBeCloseTo(52 / 12);
    expect(projectedMonthlyCost(runs, prices, null)).toMatchObject({ perRunUsd: 1, monthlyUsd: null });
  });

  it("projects nothing without recorded runs, zero without AI calls, and unknown without prices", () => {
    expect(projectedMonthlyCost([], prices, 24)).toBeNull();
    expect(projectedMonthlyCost([run([])], prices, 24)).toMatchObject({ perRunUsd: 0, monthlyUsd: 0, noAiCalls: true });
    expect(projectedMonthlyCost([run([row()])], {}, 24)).toMatchObject({ perRunUsd: null, monthlyUsd: null, partlyUnpriced: true });
    expect(projectedMonthlyCost([run([row()]), run([row({ reportedCostRequests: 2, reportedCostUsd: 1 })])], {}, 24)).toMatchObject({ partlyUnpriced: true });
  });
});

describe("unanswered sent follow-up helpers", () => {
  it("labels repeated follow-ups, formats recipients, ranks with replies, and blocks batch archive", () => {
    const first = makeProposal({
      agentId: "unanswered_sent",
      kind: "draft_follow_up",
      threadSender: "Stan <stan@example.com>",
      payload: { consecutiveOwnCount: 1, recipients: ["Stan <stan@example.com>"] },
    });
    const second = makeProposal({
      agentId: "unanswered_sent",
      kind: "draft_follow_up",
      threadSender: "Stan <stan@example.com>",
      payload: { consecutiveOwnCount: 2, recipients: ["Stan <stan@example.com>", "Ana <ana@example.com>"] },
    });

    expect(proposalKindLabel(first)).toBe("Follow Up");
    expect(proposalKindLabel(second)).toBe("Follow Up #2");
    expect(formatProposalParty(first)).toEqual({ label: "To: Stan", title: "Stan <stan@example.com>" });
    expect(formatProposalParty(second)).toEqual({
      label: "To: Stan, Ana",
      title: "Stan <stan@example.com>, Ana <ana@example.com>",
    });
    expect(formatProposalParty(makeProposal({ kind: "draft_reply", threadSender: "Alice <alice@example.com>" }))).toEqual({
      label: "Alice",
      title: "alice@example.com",
    });
    expect(proposalPriorityRank(first)).toBe(1);
    expect(isSafeForBatchArchive(first)).toBe(false);
  });
});
