import { formatFullDate } from "./dateFormatting";
import type { AiModelPrice } from "./aiSettings";
import { aiUsageTotals, formatTokens, formatUsd } from "./aiUsage";
import type { InboxAgentRunCost, InboxAgentRunUsage, InboxAgentProposal } from "./domain";
import { formatDisplayName, parseAddress } from "./emailAddress";

export const ASSISTANT_KIND_LABELS: Record<InboxAgentProposal["kind"], string> = {
  archive_with_summary: "Stale Read",
  archive_as_resolved: "Already Handled",
  archive_as_expired: "Expired",
  draft_reply: "Suggested Reply",
  sender_hygiene: "Ignored Sender",
  digest_item: "Digest",
  draft_follow_up: "Follow Up",
};

/** Badge label for a proposal, numbering repeated follow-ups ("Follow Up #2"). */
export function proposalKindLabel(proposal: Pick<InboxAgentProposal, "kind" | "payload">): string {
  if (proposal.kind === "draft_follow_up" && (proposal.payload.consecutiveOwnCount ?? 0) >= 2) {
    return `Follow Up #${proposal.payload.consecutiveOwnCount}`;
  }
  return ASSISTANT_KIND_LABELS[proposal.kind];
}

/** Formats the sender (for inbound) or recipients (for outbound follow-ups) for queue and card headers. */
export function formatProposalParty(proposal: Pick<InboxAgentProposal, "kind" | "threadSender" | "payload">): { label: string; title?: string } {
  if (proposal.kind !== "draft_follow_up") return formatProposalSender(proposal.threadSender);
  const recipients = proposal.payload.recipients?.filter((item) => item.trim().length > 0) ?? [];
  if (recipients.length === 0) return { label: `To: ${formatProposalSender(proposal.threadSender).label}` };
  const formatted = recipients.map((item) => formatProposalSender(item));
  const label = `To: ${formatted.map((item) => item.label).join(", ")}`;
  const full = recipients.join(", ");
  return { label, ...(full !== formatted.map((item) => item.label).join(", ") ? { title: full } : {}) };
}

/** Extracts a concise sender display label and exposes the raw email in tooltip only when it adds info. */
export function formatProposalSender(raw: string): { label: string; title?: string } {
  const trimmed = raw.trim();
  if (!trimmed) return { label: "Unknown sender" };
  const parsed = parseAddress(trimmed);
  const display = formatDisplayName(parsed.name);
  const label = display || parsed.email || trimmed;
  const email = parsed.email.trim();
  const title = email && label.toLowerCase() !== email.toLowerCase() ? email : undefined;
  return { label, ...(title ? { title } : {}) };
}

/** Returns clean plain-text takeaway bullets, falling back to legacy prose summary lines when needed. */
export function proposalTakeaways(proposal: InboxAgentProposal): string[] {
  const structured = proposal.payload.takeaways
    ?.map((item) => item.replace(/^[•\-*]\s*/, "").trim())
    .filter((item) => item.length > 0);
  if (structured && structured.length > 0) return structured;

  const summary = proposal.payload.summary?.trim();
  if (!summary) return [];
  return summary
    .split(/\r?\n+/)
    .map((line) => line.replace(/^[•\-*]\s*/, "").trim())
    .filter((line) => line.length > 0);
}

/** Suppresses redundant subject sublines when the AI headline already matches or wraps the subject. */
export function shouldShowSubjectSubline(headline: string, subject: string): boolean {
  const normalizedSubject = subject.trim().toLowerCase().replace(/\s+/g, " ");
  if (!normalizedSubject) return false;
  const normalizedHeadline = headline.trim().toLowerCase().replace(/\s+/g, " ");
  return Boolean(normalizedHeadline) && normalizedHeadline !== normalizedSubject;
}

/** Builds clean Markdown body text when saving a proposal to Notes or prefilling a new Task. */
export function formatProposalNoteBody(proposal: InboxAgentProposal): string {
  const sections: string[] = [];
  const deadline = proposal.payload.deadline?.trim();
  if (deadline) sections.push(`Deadline: ${deadline}`);
  const takeaways = proposalTakeaways(proposal);
  if (takeaways.length > 0) {
    sections.push(takeaways.map((item) => `- ${item}`).join("\n"));
  } else {
    const fallback = proposal.payload.summary?.trim() || proposal.reason.trim();
    if (fallback) sections.push(fallback);
  }
  return sections.join("\n\n");
}

const TIMESTAMP_EVIDENCE = /^(Completed|Marked done)\s+(\d{4}-\d{2}-\d{2}T\S+)$/i;

/** Formats deterministic task completion ISO timestamps cleanly for user display. */
export function formatEvidenceExcerpt(excerpt: string): string {
  const match = TIMESTAMP_EVIDENCE.exec(excerpt.trim());
  if (!match) return excerpt;
  const timestamp = match[2];
  if (timestamp === undefined) return excerpt;
  const parsed = new Date(timestamp);
  if (!Number.isFinite(parsed.getTime())) return excerpt;
  return `Marked done ${formatFullDate(parsed)}`;
}

/** Limits one-click bulk archive to expired items or tasks explicitly marked done by the user. */
export function isSafeForBatchArchive(proposal: InboxAgentProposal): boolean {
  if (proposal.kind === "archive_as_expired") return true;
  return (
    proposal.kind === "archive_as_resolved" &&
    proposal.payload.resolvedByKind === "task" &&
    proposal.payload.taskCompletionSource === "user"
  );
}

/** "Today", "1 day old", or "N days old" for a received-at timestamp; empty when unparseable. */
export function formatAgeDays(iso: string): string {
  const ts = Date.parse(iso);
  if (!Number.isFinite(ts)) return "";
  const days = Math.max(0, Math.floor((Date.now() - ts) / 86_400_000));
  if (days === 0) return "Today";
  if (days === 1) return "1 day old";
  return `${days} days old`;
}

/** The digest's gist for one item: its summary, else first takeaway, else the reason. */
export function digestGist(proposal: InboxAgentProposal): string {
  return proposal.payload.summary?.trim() || proposalTakeaways(proposal)[0] || proposal.reason;
}

export type AssistantSortOrder = "priority" | "oldest" | "newest" | "recent";

export const ASSISTANT_SORT_OPTIONS: readonly { value: AssistantSortOrder; label: string }[] = [
  { value: "priority", label: "Priority" },
  { value: "oldest", label: "Oldest email first" },
  { value: "newest", label: "Newest email first" },
  { value: "recent", label: "Recently suggested" },
];

export function proposalPriorityRank(proposal: InboxAgentProposal): number {
  if (proposal.payload.deadline?.trim()) return 0;
  switch (proposal.kind) {
    case "draft_reply":
    case "draft_follow_up":
      return 1;
    case "archive_as_resolved":
    case "archive_as_expired":
      return 2;
    case "archive_with_summary":
      return 3;
    case "digest_item":
      return 4;
    case "sender_hygiene":
      return 5;
  }
}

function receivedTimestamp(proposal: InboxAgentProposal): number {
  const ts = Date.parse(proposal.threadLastReceivedAt);
  return Number.isFinite(ts) ? ts : 0;
}

export function sortProposals(
  proposals: readonly InboxAgentProposal[],
  order: AssistantSortOrder,
): InboxAgentProposal[] {
  return [...proposals].sort((a, b) => {
    switch (order) {
      case "priority":
        return (
          proposalPriorityRank(a) - proposalPriorityRank(b) ||
          receivedTimestamp(b) - receivedTimestamp(a) ||
          b.createdAt - a.createdAt ||
          a.id.localeCompare(b.id)
        );
      case "oldest":
        return (
          receivedTimestamp(a) - receivedTimestamp(b) ||
          b.createdAt - a.createdAt ||
          a.id.localeCompare(b.id)
        );
      case "newest":
        return (
          receivedTimestamp(b) - receivedTimestamp(a) ||
          b.createdAt - a.createdAt ||
          a.id.localeCompare(b.id)
        );
      case "recent":
        return (
          b.createdAt - a.createdAt ||
          receivedTimestamp(b) - receivedTimestamp(a) ||
          a.id.localeCompare(b.id)
        );
    }
  });
}

/** Compact age label for dense suggestion list rows ("Today", "1d", "17d"). */
export function formatShortAge(iso: string): string {
  const ts = Date.parse(iso);
  if (!Number.isFinite(ts)) return "";
  const days = Math.max(0, Math.floor((Date.now() - ts) / 86_400_000));
  if (days === 0) return "Today";
  return `${days}d`;
}

export function formatScheduleLabel(scheduleHours: number | null): string {
  if (scheduleHours === 24) return "Daily";
  if (scheduleHours === 168) return "Weekly";
  return "Manual";
}

export function formatRelativeRunTime(unixSeconds: number, nowMs = Date.now()): string {
  const diffSecs = Math.max(0, Math.floor(nowMs / 1000 - unixSeconds));
  if (diffSecs < 60) return "Just now";
  const diffMins = Math.floor(diffSecs / 60);
  if (diffMins < 60) return `${diffMins}m ago`;
  const diffHours = Math.floor(diffMins / 60);
  if (diffHours < 24) return `${diffHours}h ago`;
  const diffDays = Math.floor(diffHours / 24);
  if (diffDays < 14) return `${diffDays}d ago`;
  return formatFullDate(new Date(unixSeconds * 1000));
}

function stripHtmlTags(html: string): string {
  return html
    .replace(/<(style|script)\b[^>]*>[\s\S]*?<\/\1>/gi, " ")
    .replace(/<(br|\/p|\/div|\/li|\/tr|\/h[1-6])\b[^>]*>/gi, "\n")
    .replace(/<[^>]+>/g, " ")
    .replace(/&nbsp;/gi, " ")
    .replace(/&amp;/gi, "&")
    .replace(/&lt;/gi, "<")
    .replace(/&gt;/gi, ">")
    .replace(/&quot;/gi, '"')
    .replace(/&#39;/gi, "'");
}

/** Plain-text excerpt normalized and bounded for inline thread previews. */
export function formatMessageExcerpt(
  bodyText: string,
  bodyHtml?: string,
  maxChars = 600,
): { text: string; truncated: boolean } {
  const raw = bodyText.trim() ? bodyText : bodyHtml ? stripHtmlTags(bodyHtml) : "";
  const normalized = raw
    .replace(/\r\n?/g, "\n")
    .replace(/[ \t]+\n/g, "\n")
    .replace(/\n[ \t]+/g, "\n")
    .replace(/\n{3,}/g, "\n\n")
    .trim();
  if (!normalized) return { text: "", truncated: false };
  if (normalized.length <= maxChars) return { text: normalized, truncated: false };
  const slice = normalized.slice(0, maxChars).trimEnd();
  return { text: `${slice}…`, truncated: true };
}

export type RunCost = {
  requests: number;
  tokens: number;
  /** Null when there were requests but none could be priced; never shown as $0.00. */
  costUsd: number | null;
  /** Part of the cost is missing, so `costUsd` is a lower bound. */
  partlyUnpriced: boolean;
};

function usageAsDay(row: InboxAgentRunUsage) {
  return { day: "", ...row };
}

/** Prices one run's usage rows with the same rules as the AI usage summary. */
export function priceRunUsage(
  usage: readonly InboxAgentRunUsage[],
  prices: Record<string, AiModelPrice>,
  customEndpointId?: string | null,
): RunCost {
  const totals = aiUsageTotals(usage.map(usageAsDay), prices, customEndpointId);
  const allUnpriced = totals.requests > 0 && totals.unpricedRequests >= totals.requests;
  return {
    requests: totals.requests,
    tokens: totals.inputTokens + totals.outputTokens,
    costUsd: allUnpriced ? null : totals.costUsd,
    partlyUnpriced: totals.unpricedRequests > 0,
  };
}

const RUNS_PER_MONTH: Record<number, number> = { 24: 30, 168: 52 / 12 };

export type CostProjection = {
  /** Average over the recorded runs; null when none of their requests could be priced. */
  perRunUsd: number | null;
  /** Per-run average times the schedule's runs per month; null for a manual schedule or unknown cost. */
  monthlyUsd: number | null;
  partlyUnpriced: boolean;
  /** Every recorded run made no AI calls. */
  noAiCalls: boolean;
};

/** Average cost per completed run and what a schedule would cost per month; null without recorded runs. */
export function projectedMonthlyCost(
  recentRuns: readonly InboxAgentRunCost[],
  prices: Record<string, AiModelPrice>,
  scheduleHours: number | null,
  customEndpointId?: string | null,
): CostProjection | null {
  if (recentRuns.length === 0) return null;
  const totals = aiUsageTotals(recentRuns.flatMap((run) => run.usage.map(usageAsDay)), prices, customEndpointId);
  const noAiCalls = totals.requests === 0;
  const allUnpriced = !noAiCalls && totals.unpricedRequests >= totals.requests;
  const perRunUsd = allUnpriced ? null : totals.costUsd / recentRuns.length;
  const runsPerMonth = scheduleHours === null ? undefined : RUNS_PER_MONTH[scheduleHours];
  return {
    perRunUsd,
    monthlyUsd: perRunUsd !== null && runsPerMonth !== undefined ? perRunUsd * runsPerMonth : null,
    partlyUnpriced: totals.unpricedRequests > 0,
    noAiCalls,
  };
}

/** The "$0.03" or "<$0.01+" part of a cost line; "+" marks a lower bound. */
export function formatCostUsd(costUsd: number, lowerBound: boolean): string {
  return `${formatUsd(costUsd)}${lowerBound ? "+" : ""}`;
}

/** What a finished run cost, for the card's status line and its hover text; null when it was not measured. */
export function describeRunCost(
  run: { usageRecorded: boolean; usage: readonly InboxAgentRunUsage[] },
  prices: Record<string, AiModelPrice>,
  customEndpointId?: string | null,
): { line: string; title: string } | null {
  if (!run.usageRecorded) return null;
  const cost = priceRunUsage(run.usage, prices, customEndpointId);
  if (cost.requests === 0) return { line: "No AI cost", title: "No AI cost" };
  const tokens = `${formatTokens(cost.tokens)} tokens`;
  if (cost.costUsd === null) {
    return { line: tokens, title: `${tokens} · no price yet; enter the model's price in Settings → AI Provider` };
  }
  const money = formatCostUsd(cost.costUsd, cost.partlyUnpriced);
  return { line: money, title: `${tokens} · ${money}` };
}
