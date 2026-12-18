import type { TaskKind, TaskDueKind } from "./tasks";

export type ProposalEvidence = {
  sourceMessageId: string;
  excerpt: string;
};

export type MeetingProposal = {
  type: "meeting";
  intent: string;
  title: string;
  participants: string[];
  location: string | null;
  rawTimeLanguage: string;
  normalizedStart: string | null;
  normalizedEnd: string | null;
  /** A `YYYY-MM-DD` day for an event with a date but no time; absent from earlier suggestions. */
  eventDate?: string | null;
  searchRangeStart: string | null;
  searchRangeEnd: string | null;
  /** Weekdays (0 for Sunday) the email named within the search range; empty or absent allows every day. */
  weekdays?: number[];
  durationMinutes: number | null;
  timeZone: string | null;
  confidence: number;
  /** The detail most likely wrong, such as "Duration not stated"; absent from earlier suggestions. */
  uncertain?: string | null;
  evidence: ProposalEvidence;
};

export type TaskProposal = {
  type: "task";
  kind: TaskKind;
  title: string;
  notes: string | null;
  dueKind: TaskDueKind;
  dueValue: string | null;
  timeZone: string | null;
  repeatIntervalDays: number | null;
  /** A goal the suggested task would support; only a goal of the thread's account that the app listed. */
  goalId?: string | null;
  confidence: number;
  /** The detail most likely wrong; absent from earlier suggestions. */
  uncertain?: string | null;
  evidence: ProposalEvidence;
};

export type ActionProposal = MeetingProposal | TaskProposal;

/**
 * Verified proposals plus how many the provider returned that failed
 * validation, and how many valid ones fell past the per-analysis limit.
 */
export type ActionAnalysis = {
  proposals: ActionProposal[];
  hiddenCount: number;
  extraCount?: number;
};
