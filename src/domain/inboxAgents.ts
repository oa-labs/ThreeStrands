/** Standing, configurable Inbox Assistants backed by local SQLite state. */
export type InboxAgentId = "stale_reads" | "resolved_and_expired" | "aging_replies" | "sender_hygiene" | "stale_reads_digest" | "unanswered_sent";

export type InboxAgentRunState = "queued" | "running" | "paused" | "completed" | "failed" | "cancelled";

export type ProposalKind = "archive_with_summary" | "archive_as_resolved" | "archive_as_expired" | "draft_reply" | "sender_hygiene" | "digest_item" | "draft_follow_up";

export type ProposalState = "pending" | "accepted" | "dismissed" | "superseded" | "expired";

export type InboxAgentConfig = {
  agentId: InboxAgentId;
  name: string;
  description: string;
  enabled: boolean;
  ageDays: number;
  maxThreadsPerRun: number;
  includeStarred: boolean;
  accountId: string | null;
  scheduleHours: number | null;
  lastRun: InboxAgentLastRun | null;
  /** Up to 10 recent completed runs with measured AI usage, newest first; for projecting what a schedule costs. */
  recentRuns: InboxAgentRunCost[];
  updatedAt: number;
};

/** A finished run. `accountId` null means the run covered all accounts. */
export type InboxAgentLastRun = {
  accountId: string | null;
  state: "completed" | "failed";
  error: string | null;
  scanned: number;
  proposed: number;
  /** Unix seconds. */
  finishedAt: number;
  /** False for runs that finished before usage was tracked; `usage` is then empty and unknown. */
  usageRecorded: boolean;
  /** What the run asked of each AI model; empty with `usageRecorded` means it made no AI calls. */
  usage: InboxAgentRunUsage[];
};

/** One run's requests to one AI model. Same shape as the priced fields of `AiUsageDay`. */
export type InboxAgentRunUsage = {
  provider: string;
  model: string;
  requests: number;
  inputTokens: number;
  outputTokens: number;
  cacheReadInputTokens?: number;
  cacheCreationInputTokens?: number;
  reportedCostRequests: number;
  reportedCostUsd: number;
};

export type InboxAgentRunCost = {
  runId: string;
  /** Unix seconds. */
  finishedAt: number;
  accountId: string | null;
  usage: InboxAgentRunUsage[];
};

export type UpdateInboxAgentConfig = {
  agentId: InboxAgentId;
  enabled: boolean;
  ageDays: number;
  maxThreadsPerRun: number;
  includeStarred: boolean;
  accountId: string | null;
  scheduleHours: number | null;
};

export type AiRunModelPrice = {
  inputPerMillion: number;
  outputPerMillion: number;
  cacheReadPerMillion?: number;
  cacheWritePerMillion?: number;
};

export type AiRunConfig = {
  provider: "none" | "openai" | "anthropic" | "openrouter" | "fireworks" | "straitly" | "custom";
  model: string;
  fastModel: string | null;
  modelPrice?: AiRunModelPrice | null;
  fastModelPrice?: AiRunModelPrice | null;
  endpoint: string | null;
  customEndpointId?: string | null;
  reasoning: "default" | "off";
};

export type InboxAgentRun = {
  id: string;
  agentId: InboxAgentId;
  accountId: string | null;
  state: InboxAgentRunState;
  reason: string | null;
  scannedCount: number;
  proposedCount: number;
  createdAt: number;
  startedAt: number | null;
  finishedAt: number | null;
};

export type AssistantProposalEvidence = {
  kind: string;
  id: string;
  label: string;
  excerpt: string | null;
};

export type ProposalPayload = {
  summary?: string;
  takeaways?: string[];
  deadline?: string | null;
  noteTitle?: string;
  suggestSaveToNote?: boolean;
  resolvedByKind?: string;
  resolvedById?: string;
  taskCompletionSource?: "user" | "reply" | "external";
  expiredDate?: string;
  messageId?: string;
  replyDraft?: string;
  gentleOutDraft?: string;
  /** Sender Hygiene: the sender's normalized address and display name. */
  senderEmail?: string;
  senderName?: string;
  agingUnreadCount?: number;
  quickDismissCount?: number;
  dismissCount?: number;
  /** The sender's conversations still in the Inbox. */
  inboxThreadIds?: string[];
  recommendation?: "unsubscribe" | "mute";
  /** Unanswered Sent Follow-Up: consecutive own messages at the tail of the thread. */
  consecutiveOwnCount?: number | null;
  /** Unanswered Sent Follow-Up: warning when an offered meeting slot passed or conflicted. */
  offeredHoldStatus?: string | null;
  /** Unanswered Sent Follow-Up: external To/Cc recipients on the latest sent message. */
  recipients?: string[] | null;
};

export type InboxAgentProposal = {
  id: string;
  agentId: InboxAgentId;
  accountId: string;
  threadId: string;
  threadRevision: string;
  threadSubject: string;
  threadSender: string;
  threadLastReceivedAt: string;
  threadSnippet: string;
  threadUnread: boolean;
  threadStarred: boolean;
  kind: ProposalKind;
  state: ProposalState;
  headline: string;
  reason: string;
  payload: ProposalPayload;
  evidence: AssistantProposalEvidence[];
  createdAt: number;
  updatedAt: number;
};

export type InboxAgentsSnapshot = {
  runnerEnabled: boolean;
  agents: InboxAgentConfig[];
  activeRuns: InboxAgentRun[];
  proposals: InboxAgentProposal[];
};
