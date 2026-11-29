/**
 * Bounds for standing Inbox Assistant settings, shared by the config modal and
 * the demo client.
 *
 * These must equal the constants of the same meaning in
 * `src-tauri/src/agents/policy.rs`; `src/data/inboxAssistantPolicyContract.test.ts`
 * reads that file and fails if either side changes alone.
 */
export const INBOX_ASSISTANT_LIMITS = {
  minAgeDays: 1,
  maxAgeDays: 365,
  minThreadsPerRun: 1,
  maxThreadsPerRun: 30,
} as const;

export const inboxAssistantAgeInRange = (days: number): boolean =>
  Number.isFinite(days) && days >= INBOX_ASSISTANT_LIMITS.minAgeDays && days <= INBOX_ASSISTANT_LIMITS.maxAgeDays;

export const inboxAssistantThreadsInRange = (threads: number): boolean =>
  Number.isFinite(threads)
  && threads >= INBOX_ASSISTANT_LIMITS.minThreadsPerRun && threads <= INBOX_ASSISTANT_LIMITS.maxThreadsPerRun;
