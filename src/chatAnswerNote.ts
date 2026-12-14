import type { ChatEntry } from "./ThreadChat";

type Answer = Extract<ChatEntry, { role: "assistant" }>;

const TITLE_CHARS = 80;

/** What Copy and Save as Note take from an answer: its text, then any reply draft it offered. */
export function chatAnswerText(answer: Pick<Answer, "content" | "replyDraft">): string {
  return [answer.content.trim(), answer.replyDraft?.trim()].filter(Boolean).join("\n\n");
}

/**
 * A title for a note made from a chat answer: the answer's first heading, else
 * the question that prompted it, cleaned to what a note title may hold.
 */
export function chatAnswerNoteTitle(answer: string, question: string | undefined): string {
  const heading = /^\s{0,3}#{1,6}\s+(.+?)\s*#*\s*$/m.exec(answer)?.[1];
  const firstLine = (question ?? "").split("\n").find((line) => line.trim()) ?? "";
  const clean = (text: string) => text.replace(/[[\]|*_`]/g, "").replace(/\s+/g, " ").trim();
  let title = clean(heading ?? "") || clean(firstLine) || "AI answer";
  const chars = [...title];
  if (chars.length > TITLE_CHARS) title = `${chars.slice(0, TITLE_CHARS - 1).join("").trimEnd()}…`;
  // A date alone names that day's note.
  return /^\d{4}-\d{2}-\d{2}$/.test(title) ? `${title} (AI answer)` : title;
}
