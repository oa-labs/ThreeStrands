import { getStorageItem, setStorageItem } from "./clientStorage";
import type { FollowThroughItem, MeetingContext } from "./domain";
import { fenceRun, headingEnd, headingLevel, indent, isListItem, itemEnd, lineEnd, lines, occurrenceBlocks } from "./meetingExcerpt";
import { escapeMarkdownText, FOLLOW_THROUGH_MARKER, ORIGIN_AI_MARKER, extractNoteEntityLinks, normalizeContactAddress, noteReferenceHref, noteReferenceKey, parseNoteReference, type NoteReference } from "./noteEntities";
import { insertMeetingLine } from "./noteMeetings";

export { FOLLOW_THROUGH_MARKER } from "./noteEntities";
export const FOLLOW_THROUGH_LABEL = "Follow-through";
/** Mirrors `src-tauri/src/meeting_policy.rs`. */
export const MAX_FOLLOW_THROUGH_ITEMS = 50;
export const MAX_FOLLOW_THROUGH_ITEM_CHARS = 500;
export const MAX_FOLLOW_UP_SUBJECT_CHARS = 998;
export const MAX_FOLLOW_UP_BODY_BYTES = 65_536;

export type FollowThroughSection = { date: string | null; start: number; end: number };

const collapse = (text: string) => text.split(/\s+/u).filter(Boolean).join(" ");
const isDate = (value: string) => /^\d{4}-\d{2}-\d{2}$/.test(value) && !Number.isNaN(Date.parse(`${value}T00:00:00Z`)) && new Date(`${value}T00:00:00Z`).toISOString().startsWith(value);
const MAX_FOLLOW_THROUGH_SUMMARY_CHARS = 4_000;
const MAX_RECAP_SUMMARY_WORDS = 400;

function checkedText(text: string): string {
  const out = collapse(text);
  if (!out) throw new Error("Each decision and action needs some text.");
  if ([...out].length > MAX_FOLLOW_THROUGH_ITEM_CHARS) throw new Error(`Shorten each decision and action to ${MAX_FOLLOW_THROUGH_ITEM_CHARS} characters or fewer.`);
  return out;
}

/** Each item's Markdown without a list marker; mirrors `item_lines`. */
export function itemLines(items: readonly FollowThroughItem[]): string[] {
  if (!items.length) throw new Error("Add a decision or an action to save.");
  if (items.length > MAX_FOLLOW_THROUGH_ITEMS) throw new Error(`Save at most ${MAX_FOLLOW_THROUGH_ITEMS} decisions and actions at a time.`);
  return items.map((item) => {
    switch (item.kind) {
      case "decision": return `Decision: ${escapeMarkdownText(checkedText(item.text))}`;
      case "task": {
        if (item.origin !== undefined && item.origin !== "ai") throw new Error(`Unknown task origin ${JSON.stringify(item.origin)}.`);
        return `( ) ${escapeMarkdownText(checkedText(item.text))}${item.origin === "ai" ? ` ${ORIGIN_AI_MARKER}` : ""}`;
      }
      case "checklist": return `[ ] ${escapeMarkdownText(checkedText(item.text))}`;
      case "action": return `Action: ${escapeMarkdownText(checkedText(item.text))}`;
      case "question": return `Open question: ${escapeMarkdownText(checkedText(item.text))}`;
      case "link": {
        if (item.task.kind !== "task") throw new Error("Only a task can be linked as an action.");
        return `[${escapeMarkdownText(collapse(item.title) || "Task")}](${noteReferenceHref(item.task)})`;
      }
      case "waiting": throw new Error("A waiting item needs its task created before it can be written.");
    }
  });
}

function escapePreservingBold(text: string): string {
  let out = "";
  let rest = text;
  while (true) {
    const open = rest.indexOf("**");
    if (open < 0) break;
    const before = rest.slice(0, open);
    const afterOpen = rest.slice(open + 2);
    const close = afterOpen.indexOf("**");
    if (close > 0) {
      const inner = afterOpen.slice(0, close);
      if (!/^\s|\s$/.test(inner)) {
        out += `${escapeMarkdownText(before)}**${escapeMarkdownText(inner)}**`;
        rest = afterOpen.slice(close + 2);
        continue;
      }
    }
    out += escapeMarkdownText(rest.slice(0, open + 2));
    rest = afterOpen;
  }
  return out + escapeMarkdownText(rest);
}

function sanitizeSummaryLine(raw: string): string {
  const escaped = escapePreservingBold(collapse(raw));
  return /^\([ xX]\)\s/.test(escaped) ? `\\${escaped}` : escaped;
}

function stripWrappingBold(line: string): string | null {
  if (!line.startsWith("**") || !line.endsWith("**") || line.length <= 4) return null;
  const inner = line.slice(2, -2);
  if (!inner || inner.includes("**") || /^\s|\s$/.test(inner)) return null;
  return inner;
}

function validateSummaryLines(raw: string | null | undefined): { structured: boolean; lines: string[] } | null {
  if (!raw) return null;
  const normalized = raw.replace(/\r\n/g, "\n");
  const nonEmpty = normalized.split("\n").map((line) => line.trim()).filter(Boolean);
  if (!nonEmpty.length) return null;
  const structured = normalized.includes("\n")
    || nonEmpty[0].startsWith("- ")
    || nonEmpty[0].startsWith("* ")
    || nonEmpty[0].startsWith("• ")
    || nonEmpty[0].startsWith("**");
  if (!structured) {
    const out = collapse(normalized);
    if ([...out].length > MAX_FOLLOW_THROUGH_SUMMARY_CHARS) throw new Error(`Shorten the summary to ${MAX_FOLLOW_THROUGH_SUMMARY_CHARS} characters or fewer.`);
    if (out.split(/\s+/u).filter(Boolean).length > MAX_RECAP_SUMMARY_WORDS) throw new Error(`Shorten the summary to ${MAX_RECAP_SUMMARY_WORDS} words or fewer.`);
    return { structured: false, lines: [out] };
  }

  const cleaned = nonEmpty.map(collapse);
  const totalChars = cleaned.reduce((sum, line) => sum + [...line].length, 0) + Math.max(0, cleaned.length - 1);
  if (totalChars > MAX_FOLLOW_THROUGH_SUMMARY_CHARS) throw new Error(`Shorten the summary to ${MAX_FOLLOW_THROUGH_SUMMARY_CHARS} characters or fewer.`);
  const totalWords = cleaned.reduce((sum, line) => {
    const content = line.replace(/^(?:- |\* |• )/, "");
    return sum + content.split(/\s+/u).filter(Boolean).length;
  }, 0);
  if (totalWords > MAX_RECAP_SUMMARY_WORDS) throw new Error(`Shorten the summary to ${MAX_RECAP_SUMMARY_WORDS} words or fewer.`);
  return { structured: true, lines: cleaned };
}

function checkedSummaryLinesIndented(raw: string | null | undefined, baseIndent: string): string[] {
  const validated = validateSummaryLines(raw);
  if (!validated) return [];
  if (!validated.structured) return [`${baseIndent}- Summary: ${escapeMarkdownText(validated.lines[0])}`];

  const out: string[] = [];
  let hasParent = false;
  for (const [index, line] of validated.lines.entries()) {
    const bulletMatch = /^(?:- |\* |• )(.*)$/.exec(line);
    if (bulletMatch) {
      const safe = sanitizeSummaryLine(bulletMatch[1]);
      if (!safe) continue;
      out.push(hasParent ? `${baseIndent}  - ${safe}` : `${baseIndent}- ${safe}`);
    } else {
      const safe = sanitizeSummaryLine(line);
      if (!safe) continue;
      if (index === 0 && !line.startsWith("**") && !line.startsWith("Summary:") && !line.startsWith("Overview:")) {
        out.push(`${baseIndent}- **Overview:** ${safe}`);
      } else {
        out.push(`${baseIndent}- ${safe}`);
      }
      hasParent = true;
    }
  }
  return out;
}

/**
 * The summary as a dedicated meeting note shows it, by the same rules the
 * save uses (topic lines as headings, bullets kept, everything else escaped),
 * so the review can show exactly what will be written. Throws the save's
 * length errors.
 */
export function summaryNoteMarkdown(raw: string): string {
  return checkedSummaryHeadings(raw).join("\n");
}

function checkedSummaryHeadings(raw: string | null | undefined): string[] {
  const validated = validateSummaryLines(raw);
  if (!validated) return [];
  if (!validated.structured) return [escapeMarkdownText(validated.lines[0])];

  const out: string[] = [];
  let lastWasBullet = false;
  for (const [index, line] of validated.lines.entries()) {
    const bulletMatch = /^(?:- |\* |• )(.*)$/.exec(line);
    if (bulletMatch) {
      const safe = sanitizeSummaryLine(bulletMatch[1]);
      if (!safe) continue;
      if (out.length && !lastWasBullet) out.push("");
      out.push(`- ${safe}`);
      lastWasBullet = true;
    } else {
      const heading = stripWrappingBold(line);
      if (heading !== null) {
        const safe = escapeMarkdownText(heading);
        if (!safe) continue;
        if (out.length) out.push("");
        out.push(`### ${safe}`);
        lastWasBullet = false;
      } else if (index === 0 || line.startsWith("**Overview:**") || line.startsWith("Overview:") || line.startsWith("Summary:")) {
        const safe = sanitizeSummaryLine(line);
        if (!safe) continue;
        if (out.length) out.push("");
        out.push(safe);
        lastWasBullet = false;
      } else {
        const safe = escapeMarkdownText(line);
        if (!safe) continue;
        if (out.length) out.push("");
        out.push(`### ${safe}`);
        lastWasBullet = false;
      }
    }
  }
  return out;
}

function appendSectionChunk(body: string, section: string): string {
  const trimmed = body.trimEnd();
  const separator = !body || body.endsWith("\n\n") ? "" : body.endsWith("\n") ? "\n" : "\n\n";
  if (!trimmed) return `${separator}${section}\n`;
  const lastLine = trimmed.split("\n").pop()?.trim() ?? "";
  if (lastLine === "---" || lastLine === "***" || lastLine === "___") {
    return `${separator}${section}\n`;
  }
  return `${separator}---\n\n${section}\n`;
}

function groupedItemLinesIndented(items: readonly FollowThroughItem[], baseIndent: string): string[] {
  const rendered = itemLines(items);
  const decisions: string[] = [];
  const actions: string[] = [];
  const questions: string[] = [];
  items.forEach((item, index) => {
    const line = `${baseIndent}  - ${rendered[index]}`;
    if (item.kind === "decision") decisions.push(line);
    else if (item.kind === "question") questions.push(line);
    else actions.push(line);
  });
  const out: string[] = [];
  if (decisions.length) out.push(`${baseIndent}- **Decisions**`, ...decisions);
  if (actions.length) out.push(`${baseIndent}- **Actions**`, ...actions);
  if (questions.length) out.push(`${baseIndent}- **Open Questions**`, ...questions);
  return out;
}

function sectionBodyLinesIndented(summary: string | null | undefined, items: readonly FollowThroughItem[], transcript: { label: string; href: string } | null | undefined, baseIndent: string): string[] {
  if (items.length > MAX_FOLLOW_THROUGH_ITEMS) throw new Error(`Save at most ${MAX_FOLLOW_THROUGH_ITEMS} decisions and actions at a time.`);
  const linesOut: string[] = checkedSummaryLinesIndented(summary, baseIndent);
  const hasSummary = linesOut.length > 0;
  if (items.length) {
    linesOut.push(...(hasSummary ? groupedItemLinesIndented(items, baseIndent) : itemLines(items).map((line) => `${baseIndent}- ${line}`)));
  }
  if (transcript) {
    const label = collapse(transcript.label) || "Transcript";
    linesOut.push(`${baseIndent}- Transcript: [${escapeMarkdownText(label)}](${transcript.href})`);
  }
  if (!linesOut.length) throw new Error("Add a decision or an action to save.");
  return linesOut;
}

function headingSectionBodyLines(summary: string | null | undefined, items: readonly FollowThroughItem[], transcript: { label: string; href: string } | null | undefined): string[] {
  if (items.length > MAX_FOLLOW_THROUGH_ITEMS) throw new Error(`Save at most ${MAX_FOLLOW_THROUGH_ITEMS} decisions and actions at a time.`);
  const out: string[] = checkedSummaryHeadings(summary);
  const hasSummary = out.length > 0;
  if (items.length) {
    const rendered = itemLines(items);
    if (hasSummary) {
      const decisions: string[] = [];
      const actions: string[] = [];
      const questions: string[] = [];
      items.forEach((item, index) => {
        const line = `- ${rendered[index]}`;
        if (item.kind === "decision") decisions.push(line);
        else if (item.kind === "question") questions.push(line);
        else actions.push(line);
      });
      for (const [heading, group] of [["### Decisions", decisions], ["### Actions", actions], ["### Open Questions", questions]] as const) {
        if (!group.length) continue;
        if (out.length) out.push("");
        out.push(heading, "", ...group);
      }
    } else {
      out.push(...rendered.map((line) => `- ${line}`));
    }
  }
  if (transcript) {
    const label = collapse(transcript.label) || "Transcript";
    if (out.length) out.push("");
    out.push(`Transcript: [${escapeMarkdownText(label)}](${transcript.href})`);
  }
  if (!out.length) throw new Error("Add a decision or an action to save.");
  return out;
}

function stripTrailingNoteMarkers(line: string): string {
  let trimmed = line.trimEnd();
  while (true) {
    const match = /(?:[ \t]+)?<!-- threestrands-(?:task|plan):[^>\n]* -->$/.exec(trimmed);
    if (!match || trimmed.slice(0, match.index).endsWith("\\")) return trimmed;
    trimmed = trimmed.slice(0, match.index).trimEnd();
  }
}

/** Whether `line` starts a follow-through section; mirrors `is_section_line`. */
export function isSectionLine(line: string): boolean {
  const trimmed = stripTrailingNoteMarkers(line);
  return (isListItem(line) || headingLevel(line) !== null) && trimmed.endsWith(FOLLOW_THROUGH_MARKER) && !trimmed.slice(0, -FOLLOW_THROUGH_MARKER.length).endsWith("\\");
}

function isLabeledFollowThroughItem(line: string): boolean {
  const match = /^[ \t]*(?:[-+*]|\d+[.)])[ \t]+(.*)$/.exec(line);
  return Boolean(match && match[1].trimStart().startsWith(FOLLOW_THROUGH_LABEL));
}

function sectionDate(line: string): string | null {
  const at = line.indexOf(FOLLOW_THROUGH_LABEL);
  if (at < 0) return null;
  const candidate = line.slice(at + FOLLOW_THROUGH_LABEL.length).trimStart().slice(0, 10);
  return isDate(candidate) ? candidate : null;
}

function childIndentOf(body: string, start: number): string {
  const itemLine = body.slice(start).split("\n")[0];
  const match = /^([ \t]*)(\S+)([ \t]+)/.exec(itemLine);
  if (!match) throw new Error("Invalid meeting line");
  return `${match[1]}${" ".repeat(match[2].length + match[3].length)}`;
}

/** Follow-through sections inside this occurrence's meeting blocks; mirrors
 * `sections` in `src-tauri/src/meeting_follow_through.rs`. Both pass
 * `fixtures/meeting-follow-through.json`. Offsets are string indexes. */
export function followThroughSections(body: string, occurrence: NoteReference): FollowThroughSection[] {
  const all = lines(body);
  const out: FollowThroughSection[] = [];
  for (const block of occurrenceBlocks(body, occurrence)) {
    if (block.kind !== "excerpt") continue;
    const first = all.findIndex((line) => line.start === block.start);
    if (first < 0) continue;
    let fence: { mark: string; run: number } | null = null;
    for (let at = first; at < all.length; at++) {
      const line = all[at];
      if (line.start >= block.end) break;
      const run = fenceRun(line.text);
      if (fence) {
        if (run && run.mark === fence.mark && run.run >= fence.run && !run.trailing) fence = null;
        continue;
      }
      if (run) { fence = { mark: run.mark, run: run.run }; continue; }
      if (!isSectionLine(line.text) || out.some((section) => section.start === line.start)) continue;
      const level = headingLevel(line.text);
      let end: number | null;
      if (level !== null) {
        end = headingEnd(all, at, level);
      } else if (at === first || isLabeledFollowThroughItem(line.text)) {
        end = itemEnd(all, at);
      } else {
        const markerIndent = indent(line.text);
        let curEnd = lineEnd(line);
        let innerFence: { mark: string; run: number } | null = null;
        for (let j = at + 1; j < all.length; j++) {
          const next = all[j];
          if (next.start >= block.end) break;
          const nextRun = fenceRun(next.text);
          if (innerFence) {
            if (nextRun && nextRun.mark === innerFence.mark && nextRun.run >= innerFence.run && !nextRun.trailing) innerFence = null;
            curEnd = lineEnd(next);
            continue;
          }
          if (!next.text.trim()) continue;
          if (nextRun) { innerFence = { mark: nextRun.mark, run: nextRun.run }; curEnd = lineEnd(next); continue; }
          if (isSectionLine(next.text) && indent(next.text) <= markerIndent) break;
          curEnd = lineEnd(next);
        }
        end = innerFence ? null : curEnd;
      }
      if (end !== null) out.push({ date: sectionDate(line.text), start: line.start, end });
    }
  }
  return out.sort((a, b) => a.start - b.start);
}

/** Heading-based follow-through section as written into a dedicated or backlinked note. */
export function followThroughSectionText(
  occurrence: NoteReference,
  name: string,
  date: string,
  items: readonly FollowThroughItem[],
  extras?: { summary?: string | null; transcript?: { label: string; href: string } | null },
): string {
  const label = escapeMarkdownText(collapse(name) || "Meeting");
  const bodyLines = headingSectionBodyLines(extras?.summary, items, extras?.transcript);
  return `## ${FOLLOW_THROUGH_LABEL} ${date}: [${label}](${noteReferenceHref(occurrence)}) ${FOLLOW_THROUGH_MARKER}\n\n${bodyLines.join("\n")}`;
}

/** Nested follow-through lines as written directly under an existing meeting bullet in a daily note. */
export function nestedFollowThroughText(
  items: readonly FollowThroughItem[],
  extras?: { summary?: string | null; transcript?: { label: string; href: string } | null },
  baseIndent = "  ",
): string {
  const rendered = sectionBodyLinesIndented(extras?.summary, items, extras?.transcript, baseIndent);
  rendered[0] = `${rendered[0]} ${FOLLOW_THROUGH_MARKER}`;
  return rendered.join("\n");
}

/** Formats the daily-note `## Meetings` entry linking an ad-hoc meeting note. */
export function adhocDailyMeetingLine(timeLabel: string, title: string): string {
  const time = escapeMarkdownText(collapse(timeLabel) || "Meeting");
  return `- ${time} for [[${title}]]`;
}

/** Formats an ad-hoc recording's follow-through section for a daily note (under `## Meetings`). */
export function adhocFollowThroughSectionText(
  timeLabel: string,
  name: string,
  items: readonly FollowThroughItem[],
  extras?: { summary?: string | null; transcript?: { label: string; href: string } | null },
): string {
  const time = escapeMarkdownText(collapse(timeLabel) || "Meeting");
  const label = escapeMarkdownText(collapse(name) || "Meeting");
  return [
    `- ${time} for ${label} ${FOLLOW_THROUGH_MARKER}`,
    ...sectionBodyLinesIndented(extras?.summary, items, extras?.transcript, "  "),
  ].join("\n");
}

/** Formats an ad-hoc recording's heading-based follow-through section for a dedicated note. */
export function adhocHeadingSectionText(
  timeLabel: string,
  name: string,
  items: readonly FollowThroughItem[],
  extras?: { summary?: string | null; transcript?: { label: string; href: string } | null },
): string {
  const time = escapeMarkdownText(collapse(timeLabel) || "Meeting");
  const label = escapeMarkdownText(collapse(name) || "Meeting");
  const bodyLines = headingSectionBodyLines(extras?.summary, items, extras?.transcript);
  return `## ${time} for ${label} ${FOLLOW_THROUGH_MARKER}\n\n${bodyLines.join("\n")}`;
}

/** `body` with the section added; mirrors `insert_with_extras`. */
export function insertFollowThrough(
  body: string,
  occurrence: NoteReference,
  name: string,
  date: string,
  items: readonly FollowThroughItem[],
  extras?: { summary?: string | null; transcript?: { label: string; href: string } | null },
): { body: string; start: number; end: number } {
  if (!isDate(date)) throw new Error("Invalid date");
  const blocks = occurrenceBlocks(body, occurrence).filter((block) => block.kind === "excerpt");
  const meetingBullet = blocks.find((block) => {
    const firstLine = body.slice(block.start).split("\n")[0];
    return isListItem(firstLine) && !isSectionLine(firstLine);
  });
  let at: number, chunk: string;
  if (meetingBullet) {
    const baseIndent = childIndentOf(body, meetingBullet.start);
    const rendered = nestedFollowThroughText(items, extras, baseIndent);
    at = meetingBullet.end;
    chunk = `\n${rendered}`;
  } else {
    if (extractNoteEntityLinks(body).unclosedFence) throw new Error("This note has a code block that never closes. Open it before saving follow-through.");
    const section = followThroughSectionText(occurrence, name, date, items, extras);
    at = body.length;
    chunk = appendSectionChunk(body, section);
  }
  const next = body.slice(0, at) + chunk + body.slice(at);
  if (followThroughSections(next, occurrence).length !== followThroughSections(body, occurrence).length + 1) throw new Error("This note's layout changed. Open it before saving follow-through.");
  return { body: next, start: at, end: at + chunk.length };
}

/** Inserts an ad-hoc recording's follow-through section under `## Meetings` in a daily note. */
export function insertAdhocFollowThrough(
  body: string,
  timeLabel: string,
  name: string,
  date: string,
  items: readonly FollowThroughItem[],
  extras?: { summary?: string | null; transcript?: { label: string; href: string } | null },
): { body: string; start: number; end: number } {
  if (!isDate(date)) throw new Error("Invalid date");
  const section = adhocFollowThroughSectionText(timeLabel, name, items, extras);
  const next = insertMeetingLine(body, section);
  if (next === null) throw new Error("This note has a code block that never closes. Open it before saving follow-through.");
  let start = 0;
  while (start < body.length && start < next.length && body[start] === next[start]) start += 1;
  let suffix = 0;
  while (
    suffix < body.length - start
    && suffix < next.length - start
    && body[body.length - 1 - suffix] === next[next.length - 1 - suffix]
  ) suffix += 1;
  const end = next.length - suffix;
  if (end < start || next.slice(0, start) !== body.slice(0, start) || next.slice(end) !== body.slice(start)) {
    throw new Error("This note's layout changed. Open it before saving follow-through.");
  }
  return { body: next, start, end };
}

/** Inserts an ad-hoc recording's heading-based follow-through section directly into a dedicated meeting note. */
export function insertAdhocFollowThroughInNote(
  body: string,
  timeLabel: string,
  name: string,
  date: string,
  items: readonly FollowThroughItem[],
  extras?: { summary?: string | null; transcript?: { label: string; href: string } | null },
): { body: string; start: number; end: number } {
  if (!isDate(date)) throw new Error("Invalid date");
  const section = adhocHeadingSectionText(timeLabel, name, items, extras);
  if (extractNoteEntityLinks(body).unclosedFence) throw new Error("This note has a code block that never closes. Open it before saving follow-through.");
  const at = body.length;
  const chunk = appendSectionChunk(body, section);
  return { body: `${body}${chunk}`, start: at, end: at + chunk.length };
}

/** A local date as `YYYY-MM-DD`. */
export function localDay(date: Date): string {
  return `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, "0")}-${String(date.getDate()).padStart(2, "0")}`;
}

/** Local state below belongs to this device only: none of it syncs or goes
 * into a settings export, and the note content stays the record. */
function readList<T>(key: string, valid: (value: unknown) => value is T): T[] {
  try {
    const stored: unknown = JSON.parse(getStorageItem(key) ?? "[]");
    return Array.isArray(stored) ? stored.filter(valid) : [];
  } catch {
    return [];
  }
}
function writeList(key: string, values: unknown[]) {
  try { setStorageItem(key, JSON.stringify(values)); } catch { /* Applies until reload. */ }
}


export type ReviewEvidence = { segmentId: number; startMs: number; speaker: "you" | "others" | null; speakerLabel: string; text: string };
/** An item being edited in the review: its kind and text, or the task it links. */
export type ReviewItem = { id: string; suggested?: boolean; owner?: "you" | "attendee" | "unclear"; assignee?: string | null; evidence?: ReviewEvidence[] } & FollowThroughItem;
/** A review in progress, kept on this device until it is saved or discarded. */
export type FollowThroughRecovery = {
  reference: NoteReference | null;
  reviewId: string;
  /** Chosen before the first save attempt, so a retry after a restart replays nothing. */
  operationId: string;
  destinationNoteId: string | null;
  summary?: string;
  attachTranscript?: boolean;
  recordingId?: string | null;
  adhocTitle?: string;
  items: ReviewItem[];
  otherActions?: ReviewItem[];
  updatedAt: number;
};
const RECOVERY_KEY = "threestrands.meetings.followThroughReviews";
/** Reviews kept and how long after their last edit, as `meeting_policy.rs` records. */
export const MAX_FOLLOW_THROUGH_REVIEWS = 50;
export const FOLLOW_THROUGH_REVIEW_RETENTION_MS = 14 * 86_400_000;

const isRecovery = (value: unknown): value is FollowThroughRecovery => typeof value === "object" && value !== null
  && typeof (value as FollowThroughRecovery).reviewId === "string" && typeof (value as FollowThroughRecovery).operationId === "string"
  && Array.isArray((value as FollowThroughRecovery).items) && typeof (value as FollowThroughRecovery).updatedAt === "number"
  && ((value as FollowThroughRecovery).reference === null || typeof (value as FollowThroughRecovery).reference === "object");

function recoveries(now: number): FollowThroughRecovery[] {
  return readList(RECOVERY_KEY, isRecovery).filter((record) => now - record.updatedAt <= FOLLOW_THROUGH_REVIEW_RETENTION_MS);
}
/** The review in progress for this occurrence (or recording), if one was kept. */
export function readFollowThroughRecovery(reference: NoteReference | null, now = Date.now(), recordingId: string | null = null): FollowThroughRecovery | null {
  if (recordingId) {
    const byRec = recoveries(now).filter((record) => record.recordingId === recordingId).sort((a, b) => b.updatedAt - a.updatedAt)[0];
    if (byRec) return byRec;
  }
  if (!reference) return null;
  const key = noteReferenceKey(reference);
  return recoveries(now).filter((record) => record.reference && noteReferenceKey(record.reference) === key).sort((a, b) => b.updatedAt - a.updatedAt)[0] ?? null;
}
/** Keeps a review's edits; the oldest and expired reviews go first. */
export function saveFollowThroughRecovery(record: FollowThroughRecovery, now = Date.now()) {
  const others = recoveries(now).filter((other) => other.reviewId !== record.reviewId);
  writeList(RECOVERY_KEY, [...others, { ...record, updatedAt: now }].sort((a, b) => a.updatedAt - b.updatedAt).slice(-MAX_FOLLOW_THROUGH_REVIEWS));
}
export function discardFollowThroughRecovery(reviewId: string, now = Date.now()) {
  writeList(RECOVERY_KEY, recoveries(now).filter((record) => record.reviewId !== reviewId));
}

const HANDOFF_KEY = "threestrands.meetings.followUpHandoffs";
/** The follow-up draft handoff for each occurrence, so Draft Follow-up resumes it. */
type HandoffRecord = { key: string; handoffId: string; at: number };
const isHandoff = (value: unknown): value is HandoffRecord => typeof value === "object" && value !== null && typeof (value as HandoffRecord).key === "string" && typeof (value as HandoffRecord).handoffId === "string";
export function readFollowUpHandoff(reference: NoteReference): string | null {
  const key = noteReferenceKey(reference);
  return readList(HANDOFF_KEY, isHandoff).find((record) => record.key === key)?.handoffId ?? null;
}
export function rememberFollowUpHandoff(reference: NoteReference, handoffId: string | null) {
  const key = noteReferenceKey(reference);
  const others = readList(HANDOFF_KEY, isHandoff).filter((record) => record.key !== key);
  writeList(HANDOFF_KEY, [...others, ...(handoffId ? [{ key, handoffId, at: Date.now() }] : [])].slice(-MAX_FOLLOW_THROUGH_REVIEWS));
}

/** The attendees a follow-up starts addressed to: the event's other people,
 * without the user's own mail identities or calendar addresses. */
export function followUpRecipients(context: MeetingContext | null, ownAddresses: readonly string[]): string[] {
  const own = new Set(ownAddresses.map(normalizeContactAddress));
  return [...new Set((context?.event?.attendees ?? []).map(normalizeContactAddress))].filter((address) => address.includes("@") && !own.has(address));
}

/** The follow-up's starting text, assembled locally from the reviewed items. */
export function followUpBody(title: string, items: readonly FollowThroughItem[]): string {
  const text = (item: FollowThroughItem) => collapse(item.kind === "link" ? item.title : item.text);
  const decisions = items.filter((item) => item.kind === "decision").map(text).filter(Boolean);
  const actions = items.filter((item) => item.kind !== "decision").map(text).filter(Boolean);
  const parts = [`Thanks for joining ${collapse(title) || "the meeting"}. A quick summary:`];
  if (decisions.length) parts.push(["Decisions:", ...decisions.map((line) => `- ${line}`)].join("\n"));
  if (actions.length) parts.push(["Next steps:", ...actions.map((line) => `- ${line}`)].join("\n"));
  return `${parts.join("\n\n")}\n`;
}

const unescape = (text: string) => text.replace(/\\(.)/g, "$1");

/** The decisions and actions in a saved section's text, for drafting a
 * follow-up from it: the reverse of `itemLines`, reading the nested items
 * only. Task anchors and other comments are left out. */
export function itemsFromSection(text: string): FollowThroughItem[] {
  const items: FollowThroughItem[] = [];
  for (const raw of text.split("\n")) {
    const match = /^[ \t]*[-+*][ \t]+(.*)$/.exec(raw);
    if (!match) continue;
    // A valid AI origin marker may sit anywhere in the trailing comment
    // run (before the task id, or before a follow-through marker); an
    // escaped one is typed text.
    let trailing = match[1];
    let hasOrigin = false;
    for (;;) {
      const comment = /[ \t]*<!--[\s\S]*?-->[ \t]*$/.exec(trailing);
      if (!comment) break;
      // An escaped comment is typed text, not metadata: stop stripping.
      if (comment.index > 0 && trailing[comment.index - 1] === "\\") break;
      if (comment[0].trim() === ORIGIN_AI_MARKER) hasOrigin = true;
      trailing = trailing.slice(0, comment.index);
    }
    const line = trailing.trim();
    const link = /^\[((?:\\.|[^\]\\])*)\]\((threestrands:task\/[^)]+)\)$/.exec(line);
    const linked = link ? parseNoteReference(link[2]) : null;
    if (link && linked) items.push({ kind: "link", task: linked, title: unescape(link[1]) });
    else if (/^\([ xX]\)\s/.test(line)) items.push(hasOrigin ? { kind: "task", text: unescape(line.slice(4)), origin: "ai" } : { kind: "task", text: unescape(line.slice(4)) });
    else if (/^\[[ xX]\]\s/.test(line)) items.push({ kind: "checklist", text: unescape(line.slice(4)) });
    else if (line.startsWith("Decision: ")) items.push({ kind: "decision", text: unescape(line.slice(10)) });
    else if (line.startsWith("Action: ")) items.push({ kind: "action", text: unescape(line.slice(8)) });
    else if (line.startsWith("Open question: ")) items.push({ kind: "question", text: unescape(line.slice(15)) });
  }
  return items;
}
