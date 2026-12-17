import { useSyncExternalStore } from "react";
import { getStorageItem, removeStorageItem, setStorageItem } from "./clientStorage";

/** Mirrors `MAX_RECAP_INSTRUCTIONS_CHARS` in `src-tauri/src/recording/policy.rs`, counted in characters. */
export const MAX_MEETING_SUMMARY_INSTRUCTIONS_CHARS = 2000;

export const MEETING_SUMMARY_INSTRUCTIONS_KEY = "threestrands.meetingSummaryInstructions";

export type MeetingSummaryPreset = {
  id: string;
  label: string;
  instructions: string;
};

/** Starter templates users can pick or customize for AI meeting summaries. */
export const MEETING_SUMMARY_PRESETS: readonly MeetingSummaryPreset[] = [
  {
    id: "default",
    label: "Default",
    instructions: "",
  },
  {
    id: "executive",
    label: "Executive Brief",
    instructions:
      "Lead with a crisp 2-sentence bottom-line outcome, then group into concise bold topic headings covering strategic decisions, risks/trade-offs, and key commitments. Keep bullets tight and scannable.",
  },
  {
    id: "detailed",
    label: "Detailed Discussion",
    instructions:
      "Provide a brief overview followed by a thorough topic-by-topic breakdown. Under each bold topic heading, capture context, options considered, key arguments, and important specifics.",
  },
  {
    id: "oneOnOne",
    label: "1:1 & Coaching",
    instructions:
      "Organize around progress & wins, blockers or concerns raised, feedback & coaching themes, and career or priority check-ins. Keep the tone constructive and specific.",
  },
];

const listeners = new Set<() => void>();
let snapshot: string | undefined;

/** Replicated Sync distinguishes an intentional reset from older unmarked blanks. */
export const USE_DEFAULT_MEETING_SUMMARY_INSTRUCTIONS = { useDefault: true } as const;

export function isDefaultMeetingSummaryInstructions(value: unknown): value is typeof USE_DEFAULT_MEETING_SUMMARY_INSTRUCTIONS {
  return typeof value === "object" && value !== null && "useDefault" in value
    && value.useDefault === true && Object.keys(value).length === 1;
}

/** Mirrors the controls Rust's shared validator rejects: C0/C1 controls except `\n`, `\r` and `\t`. */
const UNSUPPORTED_INSTRUCTION_CONTROLS = /[\u0000-\u0008\u000B\u000C\u000E-\u001F\u007F-\u009F]/g;

/**
 * Strips unsupported controls before storage, sync, or export. Line breaks and
 * tabs survive, and CRLF is normalized to LF, so text saved by older builds
 * that carried stray controls can still be exported and applied.
 */
export function normalizeMeetingSummaryInstructions(value: string): string {
  return value.replace(UNSUPPORTED_INSTRUCTION_CONTROLS, "").replace(/\r\n/g, "\n");
}

/**
 * Normalizes synced, imported, or locally stored summary instructions. Non-strings,
 * whitespace-only text, or values exceeding `MAX_MEETING_SUMMARY_INSTRUCTIONS_CHARS`
 * fall back to empty.
 */
export function sanitizeMeetingSummaryInstructions(value: unknown): string {
  if (typeof value !== "string") return "";
  const normalized = normalizeMeetingSummaryInstructions(value);
  if (!normalized.trim()) return "";
  if ([...normalized].length > MAX_MEETING_SUMMARY_INSTRUCTIONS_CHARS) return "";
  return normalized;
}

/** An empty stored string represents an explicit choice to use the default. */
export function readStoredMeetingSummaryInstructions(): string | undefined {
  try {
    const stored = getStorageItem(MEETING_SUMMARY_INSTRUCTIONS_KEY);
    return stored === "" ? stored : sanitizeMeetingSummaryInstructions(stored) || undefined;
  } catch {
    return snapshot;
  }
}

export function readMeetingSummaryInstructions(): string {
  return readStoredMeetingSummaryInstructions() ?? "";
}

/** Replaces the stored summary instructions (used by Settings, transfer import, and sync). */
export function saveMeetingSummaryInstructions(value: unknown, { explicitDefault = false } = {}): void {
  const instructions = sanitizeMeetingSummaryInstructions(value);
  const cleared = explicitDefault && typeof value === "string" && !value.trim();
  snapshot = cleared ? "" : instructions || undefined;
  try {
    if (snapshot !== undefined) setStorageItem(MEETING_SUMMARY_INSTRUCTIONS_KEY, snapshot);
    else removeStorageItem(MEETING_SUMMARY_INSTRUCTIONS_KEY);
  } catch {
    // Instructions still apply in memory for this session when storage is unavailable.
  }
  listeners.forEach((listener) => listener());
}

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

function getSnapshot(): string {
  snapshot ??= readStoredMeetingSummaryInstructions();
  return snapshot ?? "";
}

/** Re-reads storage on next access; for tests that seed or clear it directly. */
export function resetMeetingSummaryInstructionsForTests(): void {
  snapshot = undefined;
  listeners.forEach((listener) => listener());
}

/** Synced meeting summary instructions shared across Settings and summarization callers. */
export function useMeetingSummaryInstructions(): string {
  return useSyncExternalStore(subscribe, getSnapshot);
}
