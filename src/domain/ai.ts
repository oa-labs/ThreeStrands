import type { OfferedTimes } from "./calendar";
import type { ProposalEvidence, ActionAnalysis } from "./proposals";

export type BriefEvidence = { claim: string; source: ProposalEvidence };

export type SummaryResult = {
  evidence?: BriefEvidence[];
  summary: string;
  generatedAt: string;
  /** The thread's `lastMessageAt` the summary was written from. */
  revision: string;
  /** See `Thread.summaryFocusFrom`. */
  focusFrom?: string | null;
};

/** One AI provider request, as Settings → AI lists it; never email text. */
export type AiActivity = {
  at: string;
  /** What the request was for, such as "brief"; see `aiActivityFeatureLabel`. */
  feature: string;
  provider: string;
  model: string;
  subject: string | null;
  messageCount: number | null;
  inputTokens: number;
  outputTokens: number;
};

/** One local day's provider usage for one provider and model. */
export type AiUsageDay = {
  day: string;
  provider: string;
  model: string;
  requests: number;
  inputTokens: number;
  outputTokens: number;
  /** Prompt-cache read tokens, split out of `inputTokens` by the provider. */
  cacheReadInputTokens?: number;
  /** Prompt-cache write (creation) tokens, split out of `inputTokens`. */
  cacheCreationInputTokens?: number;
  /** Requests whose provider reported a price; their total is `reportedCostUsd`. */
  reportedCostRequests: number;
  reportedCostUsd: number;
};

/** One earlier exchange in a thread chat. */
export type ChatTurn = { role: "user" | "assistant"; content: string };

/** A question about the open conversation; mailbox search applies to it alone. */
export type ThreadChatRequest = {
  threadId: string;
  question: string;
  history: ChatTurn[];
  searchMailbox: boolean;
  searchCurrentAccountOnly?: boolean;
  includeProposals: boolean;
  contactId: string | null;
  userTimeZone: string;
  /** Attachments in this conversation the user chose to share for the question. */
  attachments: ChatAttachmentRef[];
};

/** An attachment in the open conversation, by message and attachment id. */
export type ChatAttachmentRef = { messageId: string; attachmentId: string };

/** An attachment whose text was shared with the provider; `truncated` means only its start was. */
export type ChatAttachmentSource = ChatAttachmentRef & { filename: string; truncated: boolean };

/** A range the chat asked the app to search; times always come from the calendar. */
/** A search Thread Chat asked the app to run, limited like Find Times to some weekdays and hours. */
export type ChatAvailability = {
  rangeStart: string; rangeEnd: string; durationMinutes: number | null;
  weekdays: number[]; dayStart: string | null; dayEnd: string | null;
};

/** Another conversation shared with the provider while answering. */
export type ChatSource = { threadId: string; accountId: string; subject: string; lastMessageAt: string };

export type ChatEvidence = {
  claim: string;
  excerpt: string;
  messageId: string;
  threadId: string | null;
  filename: string | null;
};

export type ThreadChatReply = {
  answer: string;
  analysis: ActionAnalysis;
  replyDraft: string | null;
  /** Conversations the answer says it relied on. */
  sources: ChatSource[];
  evidence?: ChatEvidence[];
  /** Every other conversation shared because the question searched all mail. */
  searched: ChatSource[];
  /** Every attachment whose text was shared for this question. */
  attachments: ChatAttachmentSource[];
  availability: ChatAvailability | null;
};

/** One combined request: the persisted summary and the verified suggestions. */
export type ThreadBriefResult = {
  offeredTimes?: OfferedTimes | null;
  offeredTimesError?: string | null;
  summary: SummaryResult;
  analysis: ActionAnalysis;
};

export type ReplyAssistMessage = {
  id: string;
  sender: string;
  sentAt: string;
  bodyText: string;
};

/** The exact, bounded mailbox content that will be sent to the selected AI provider. */
export type ReplyAssistContext = {
  subject: string;
  sourceMessageId?: string;
  messages: ReplyAssistMessage[];
};

export type ReplyAssistResult = {
  body: string;
};

export type DraftReviewRequest = {
  subject: string;
  body: string;
  goal: string;
  /** The sending account's writing profile from AI settings; blank when none. */
  aboutYou: string;
  reviewInstructions: string;
};

export type DraftReviewResult = {
  assessment: string;
  suggestions: {
    title: string;
    field: "subject" | "body";
    excerpt: string;
    reason: string;
    replacement: string;
  }[];
  revisedSubject: string;
  revisedBody: string;
};

/** Device-local validation failures; scheduling details require temporary consent. */
export type AiDiagnosticSnapshot = {
  captureUntil: string | null;
  entries: {
    at: string;
    requestId: string;
    feature: string;
    provider: string;
    model: string;
    reason: string;
    details: Record<string, string | number | boolean | null> | null;
  }[];
};
