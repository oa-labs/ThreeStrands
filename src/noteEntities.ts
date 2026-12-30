import { notePreview, noteInlineText } from "./notePreview";
import type { Note, NoteAttachment, NoteBacklink, ThreadTask } from "./domain";

/** An inert link from a note to an item elsewhere in the app. A contact
 * reference's `id` is the person's address, normalized as contact lookup
 * normalizes it; `contact` is the saved contact's id when there was one. */
export type NoteReference = { version: 1; kind: "conversation" | "task" | "event" | "contact"; id: string; account?: string; calendar?: string; note?: string; contact?: string;
  /** An event occurrence's recurring series, so the link also counts toward that series. */
  series?: string };
export type NoteItem = { id: string; title: string; checked: boolean; task: boolean; origin?: "ai"; start: number; markerStart: number; markerEnd: number; end: number; persisted: boolean };
export type EntityLink = { reference: NoteReference; href: string; label: string; context: string; start: number };
export type NoteDocument = { items: NoteItem[]; links: EntityLink[]; warning: string | null };
export type NoteTaskRecord = { id: string; markerId: string; noteId: string; noteTitle: string; title: string; checked: boolean; updatedAt: string; completedAt: string | null; conflicted: boolean; origin?: "ai" };
/** Where Add to Note writes: a note that exists (or a daily note that may not yet), or a new note. */
export type AddToNoteTarget = { kind: "note"; id: string } | { kind: "new"; title: string };
export type NoteCaptureDraft = { body: string; includeSource: boolean };
export type AddToNoteRequest = {
  draft?: NoteCaptureDraft;
  target: AddToNoteTarget;
  /** The note's `updatedAt` the action began from; null for a missing daily note and a new note. */
  expected: string | null;
  thread: string;
  message: string;
  /** The passage to quote; null adds a link to the conversation. */
  quote: string | null;
  dateLabel: string;
  /** Attachment ids of the message to copy into the note. */
  files: string[];
};
export type NoteAddition = { note: Note; added: boolean; previousBody: string; createdNote: boolean; attachments: NoteAttachment[] };
export type UndoAddToNote = { noteId: string; expected: string; previousBody: string; moveToTrash: boolean; attachments: string[] };
export type { NoteBacklink };
export const MAX_NOTE_REFERENCE_BYTES = 2048;
export const MAX_NOTE_TASKS = 500;
export const MAX_NOTE_ENTITY_LINKS = 500;
const utf8 = (text: string) => new TextEncoder().encode(text).length;
const FIELDS = ["account", "calendar", "note", "contact", "series"] as const;

/** An address as contact lookup stores it: trimmed and ASCII-lowercased. */
export function normalizeContactAddress(address: string): string {
  return address.trim().replace(/[A-Z]/g, (c) => c.toLowerCase());
}
const contactAddress = (id: string) => /^[^\s@]+@[^\s@]+$/u.test(id) && normalizeContactAddress(id) === id;

export function parseNoteReference(href: string): NoteReference | null {
  if (utf8(href) > MAX_NOTE_REFERENCE_BYTES) return null;
  const match = /^threestrands:(conversation|task|event|contact)\/(.+)$/.exec(href);
  if (!match) return null;
  try {
    const r: unknown = JSON.parse(decodeURIComponent(match[2] ?? ""));
    if (!r || typeof r !== "object" || Array.isArray(r)) return null;
    const v = r as Record<string, unknown>;
    if (Object.keys(v).some((k) => !["version", "kind", "id", ...FIELDS].includes(k))) return null;
    const valid = (v: unknown) => typeof v === "string" && v.length > 0 && !/[\u0000-\u001f\u007f-\u009f\ud800-\udfff]/u.test(v);
    if (v.version !== 1 || v.kind !== match[1] || !valid(v.id)) return null;
    for (const k of FIELDS) if (k in v && !valid(v[k])) return null;
    if (v.kind !== "contact" && "contact" in v) return null;
    if ("series" in v && (v.kind !== "event" || v.series === v.id)) return null;
    if (v.kind === "conversation" && (!valid(v.account) || "calendar" in v || "note" in v)) return null;
    if (v.kind === "task" && ("account" in v || "calendar" in v)) return null;
    if (v.kind === "event" && (!valid(v.account) || !valid(v.calendar) || "note" in v)) return null;
    if (v.kind === "contact" && (!contactAddress(v.id as string) || "account" in v || "calendar" in v || "note" in v)) return null;
    return v as NoteReference;
  } catch { return null; }
}
export function noteReferenceHref(reference: NoteReference): string {
  const canonical = { version: reference.version, kind: reference.kind, id: reference.id, ...(reference.account !== undefined ? { account: reference.account } : {}), ...(reference.calendar !== undefined ? { calendar: reference.calendar } : {}), ...(reference.note !== undefined ? { note: reference.note } : {}), ...(reference.contact !== undefined ? { contact: reference.contact } : {}), ...(reference.series !== undefined ? { series: reference.series } : {}) };
  const href = `threestrands:${reference.kind}/${encodeURIComponent(JSON.stringify(canonical)).replace(/[!'()*._~-]/g, (c) => `%${c.charCodeAt(0).toString(16).toUpperCase()}`)}`;
  if (!parseNoteReference(href)) throw new Error("Invalid note reference");
  return href;
}
/** The target a reference names. A contact reference names its address, so
 * links written with and without a contact id, or before and after a merge,
 * are one target. */
export function noteReferenceKey(r: NoteReference): string { return JSON.stringify([r.kind, r.account ?? null, r.calendar ?? null, r.note ?? null, r.id]); }
/** The series an event occurrence counts toward, keyed as a link to that whole series is. */
export function noteReferenceSeriesKey(r: NoteReference): string | null { return r.kind === "event" && r.series ? noteReferenceKey({ ...r, id: r.series, series: undefined }) : null; }
/** Contact references naming each of a contact's addresses, for its Notes
 * backlinks. Addresses a reference can't hold are left out. */
export function contactNoteReferences(addresses: string[]): NoteReference[] {
  return [...new Set(addresses.map(normalizeContactAddress))].flatMap((id) => {
    const reference: NoteReference = { version: 1, kind: "contact", id };
    try { noteReferenceHref(reference); return [reference]; } catch { return []; }
  });
}
const isWordChar = (ch: string | undefined) => ch !== undefined && /[\p{Alphabetic}\p{N}]/u.test(ch);
const isMdPunctuation = (ch: string | undefined) => ch !== undefined && /[!"#$%&'()*+,\-./:;<=>?@[\\\]^_`{|}~\u00A1\u2010-\u2027]/.test(ch);
const isTagChar = (ch: string) => /[A-Za-z0-9_-]|[^\x00-\x7F]/.test(ch) && (/[A-Za-z0-9_-]/.test(ch) || /[\p{Alphabetic}\p{N}]/u.test(ch));
const COMMON_HTML_ENTITIES = new Set([
  "amp", "apos", "bull", "cent", "copy", "deg", "divide", "euro", "gt", "hellip", "laquo",
  "ldquo", "lrm", "lsquo", "lt", "mdash", "middot", "nbsp", "ndash", "para", "plusmn", "pound",
  "quot", "raquo", "rdquo", "reg", "rlm", "rsquo", "sect", "shy", "times", "trade", "yen", "zwj",
  "zwnj",
]);

function markInlineMath(chars: string[], escapeMask: boolean[]) {
  let pos = 0;
  while (pos < chars.length) {
    if (chars[pos] !== "$") { pos++; continue; }
    let delimLen = 1;
    while (pos + delimLen < chars.length && chars[pos + delimLen] === "$") delimLen++;
    if (delimLen > 2) { pos += delimLen; continue; }
    const contentFrom = pos + delimLen;
    if (contentFrom >= chars.length || /\s/.test(chars[contentFrom] ?? "")) { pos += delimLen; continue; }
    let matchedEnd = -1;
    for (let i = contentFrom; i < chars.length; i++) {
      if (chars[i] !== "$") continue;
      let closeLen = 1;
      while (i + closeLen < chars.length && chars[i + closeLen] === "$") closeLen++;
      const nextAfter = chars[i + closeLen];
      const validClose = closeLen === delimLen
        && !/\s/.test(chars[i - 1] ?? "")
        && !(nextAfter !== undefined && /^[0-9]$/.test(nextAfter));
      if (validClose) matchedEnd = i;
      break;
    }
    if (matchedEnd >= 0) {
      for (let k = pos; k < pos + delimLen; k++) escapeMask[k] = true;
      for (let k = matchedEnd; k < matchedEnd + delimLen; k++) escapeMask[k] = true;
      pos = matchedEnd + delimLen;
    } else {
      pos += delimLen;
    }
  }
}

function markPairedDoubleDelim(chars: string[], delim: string, escapeMask: boolean[]) {
  const openers: number[] = [];
  let i = 0;
  while (i < chars.length) {
    if (chars[i] !== delim) { i++; continue; }
    let run = 1;
    while (i + run < chars.length && chars[i + run] === delim) run++;
    if (run === 2) {
      const before = chars[i - 1], after = chars[i + 2];
      const spaceBefore = before === undefined || /\s/.test(before);
      const spaceAfter = after === undefined || /\s/.test(after);
      const punctBefore = isMdPunctuation(before);
      const punctAfter = isMdPunctuation(after);
      const canOpen = !spaceAfter && (!punctAfter || spaceBefore || punctBefore);
      const canClose = !spaceBefore && (!punctBefore || spaceAfter || punctAfter);
      if (canClose && openers.length > 0) {
        const openAt = openers.pop();
        if (openAt !== undefined) {
          escapeMask[openAt] = true;
          escapeMask[openAt + 1] = true;
          escapeMask[i] = true;
          escapeMask[i + 1] = true;
        }
      } else if (canOpen) {
        openers.push(i);
      }
    }
    i += run;
  }
}

function startsHashtagOrHeading(chars: string[], index: number): boolean {
  if (index === 0) {
    let hashes = 0;
    while (hashes < chars.length && chars[hashes] === "#") hashes++;
    if (hashes <= 6 && (hashes === chars.length || /\s/.test(chars[hashes] ?? ""))) return true;
  }
  if (index > 0 && !/\s/.test(chars[index - 1] ?? "")) return false;
  let hasLetter = false;
  for (let i = index + 1; i < chars.length; i++) {
    const ch = chars[i] ?? "";
    if (!isTagChar(ch)) break;
    if (/\p{Alphabetic}/u.test(ch)) hasLetter = true;
  }
  return hasLetter;
}

function startsEntity(rest: string[]): boolean {
  const end = rest.indexOf(";");
  if (end <= 0 || end > 32) return false;
  const name = rest.slice(0, end).join("");
  if (/^#[xX][0-9A-Fa-f]{1,6}$/.test(name)) return true;
  if (/^#[0-9]{1,7}$/.test(name)) return true;
  return COMMON_HTML_ENTITIES.has(name);
}

/** Escapes only what would change how the note editor reads a link label or
 * plain text, and turns line breaks into spaces. The editor shows Markdown
 * source, so every backslash is visible; inert punctuation stays as written.
 * `_` is escaped only at a word edge, `&` only where it begins a numeric or
 * common HTML entity, `$`/`$$` only when paired as inline math, `~~`/`==` only
 * when paired (plus leading `~~~`), and `#` only for `#tag` or leading ATX
 * headings. Mirrors `escape_inline` in `src-tauri/src/note_meetings.rs`. */
export function escapeMarkdownText(text: string): string {
  const chars = [...text.replace(/[\r\n]/g, " ")];
  const escapeMask = new Array<boolean>(chars.length).fill(false);
  markInlineMath(chars, escapeMask);
  markPairedDoubleDelim(chars, "~", escapeMask);
  markPairedDoubleDelim(chars, "=", escapeMask);
  if (chars.length >= 3 && chars[0] === "~" && chars[1] === "~" && chars[2] === "~") escapeMask[0] = true;
  return chars.map((ch, index) => {
    const escape = escapeMask[index]
      || /[\\`*[\]<]/.test(ch)
      || (ch === "_" && !(isWordChar(chars[index - 1]) && isWordChar(chars[index + 1])))
      || (ch === "&" && startsEntity(chars.slice(index + 1, index + 34)))
      || (ch === "#" && startsHashtagOrHeading(chars, index));
    return escape ? `\\${ch}` : ch;
  }).join("");
}
export function markdownEntityLink(label: string, reference: NoteReference): string {
  return `[${escapeMarkdownText(label)}](${noteReferenceHref(reference)})`;
}
export function noteTaskAsTask(task: NoteTaskRecord): ThreadTask {
  return { id: task.id, accountId: "", threadId: null, subjectSnapshot: null, title: task.title, kind: "action", dueKind: "none", status: task.checked ? "completed" : "open", createdAt: "", updatedAt: task.updatedAt, completedAt: task.completedAt, source: "note", noteSource: task };
}

function indentationColumns(line: string): number {
  return [...(/^[ \t]*/.exec(line)?.[0] ?? "")].reduce((column, ch) => ch === "\t" ? column + 4 - column % 4 : column + 1, 0);
}

/** Source-range scanner for the editor adapter. Never rewrites a whole body
 * with a regex: fenced/indented code, quotes and comments remain literal.
 * Native owns durable ids and projection; shared fixtures keep the grammar aligned. */
export function noteItemRanges(body: string) { return scanEditorMarkdown(body).items; }
export function noteCleanupRanges(body: string) { return scanEditorMarkdown(body, true).cleanup; }

function scanEditorMarkdown(body: string, collectCleanup = false) {
  const cleanup: { start: number; end: number; line: number; kind: "escapedBullet" | "paragraph" }[] = [];
  const pieces = body.match(/[^\n]*\n|[^\n]+$/g) ?? [];
  let previousBlank = true;
  let lastEscapedBulletLine = -2;
  let rawHtml: string | undefined;
  /** Every list item line the scanner treats as live, task or not. */
  const lines: { start: number; end: number; prefix: string; bullet: string }[] = [];
  const headings: { start: number; end: number }[] = [];
  const headingBlocks: { start: number; end: number; marker: string }[] = [];
  const frontmatterEnd = /^---[ \t]*\r?\n(?:[\s\S]*?\r?\n)?---[ \t]*(?:\r?\n|$)/.exec(body)?.[0].length ?? 0;
  const found: { start: number; end: number; markerStart: number; markerEnd: number; textStart: number; task: boolean; checked: boolean; bullet: string; prefix: string; id?: string; origin?: "ai" }[] = [];
  let offset = 0, fence: { ch: string; size: number } | null = null, comment = false;
  const listStack: number[] = [];
  // Legacy follow-through scope; mirrors the native parser. A list scope
  // stays active down to its floor indent, a heading scope until a
  // heading of the same or a higher level.
  let followListFloor: number | null = null, followHeading: number | null = null;
  for (const [index, piece] of pieces.entries()) {
    const line = piece.replace(/[\r\n]+$/, ""), text = line.replace(/^[ \t]*/, ""), indent = indentationColumns(line);
    const startsParagraph = previousBlank;
    previousBlank = !text;
    if (collectCleanup && !fence && !comment) {
      // Raw preformatted HTML can contain blank lines and Markdown delimiters.
      rawHtml ??= /^<(pre|script|style|textarea)(?=[ \t>])/i.exec(text)?.[1]?.toLowerCase();
      if (rawHtml) {
        if (text.toLowerCase().includes(`</${rawHtml}>`)) rawHtml = undefined;
        offset += piece.length;
        continue;
      }
    }
    if (!fence && text && !text.startsWith(">")) {
      while (listStack.length) {
        const top = listStack[listStack.length - 1];
        if (top === undefined || indent >= top) break;
        listStack.pop();
      }
    }
    const baseCol = listStack[listStack.length - 1] ?? 0;
    const run = /^(`{3,}|~{3,})(.*)$/.exec(text);
    if (run) {
      const marks = run[1] ?? "";
      const rest = run[2] ?? "";
      if (fence || indent < baseCol + 4) {
        if (!fence) fence = { ch: marks.charAt(0), size: marks.length };
        else if (fence.ch === marks.charAt(0) && marks.length >= fence.size && !rest.trim()) fence = null;
        offset += piece.length; continue;
      }
    }
    if (fence) { offset += piece.length; continue; }
    if (text.startsWith(">")) { listStack.length = 0; offset += piece.length; continue; }
    const list = /^([ \t]*)([-+*]|\d+[.)])([ \t]+)/.exec(line);
    const listRaw = list?.[0] ?? "";
    const listBullet = list?.[2] ?? "";
    const code = indent >= baseCol + 4;
    if (code) { offset += piece.length; continue; }
    const headingMatch = !comment ? /^(#{1,6})[ \t]+\S/.exec(text) : null;
    const headingLevel = headingMatch ? (headingMatch[1] ?? "").length : null;
    if (!comment && text) {
      if (headingLevel !== null && followHeading !== null && headingLevel <= followHeading) followHeading = null;
      if (followListFloor !== null && indent < followListFloor) followListFloor = null;
    }
    const underFollow = followHeading !== null || followListFloor !== null;
    const parentCol = listStack.length ? listStack[listStack.length - 1] : undefined;
    let contentCol: number | undefined;
    if (list) {
      contentCol = [...listRaw].reduce((column, ch) => ch === "\t" ? column + 4 - column % 4 : column + 1, 0);
      listStack.push(contentCol);
    }
    if (!comment && offset >= frontmatterEnd && baseCol === 0) {
      const end = offset + line.length;
      if (/^ {0,3}#{1,6}[ \t]+\S/.test(line)) headings.push({ start: offset, end });
      if (line === followThroughHeadingBlock || line === escapedFollowThroughHeadingBlock) {
        headingBlocks.push({ start: offset, end, marker: line === escapedFollowThroughHeadingBlock ? escapedFollowThrough : FOLLOW_THROUGH_MARKER });
      }
    }
    if (collectCleanup && !comment && offset >= frontmatterEnd && baseCol === 0 && indent === 0 && !list) {
      const end = offset + line.length;
      const bullet = /^\\{1,2}-[ \t]+(\S.*)$/.exec(line);
      // A repair must not turn literal checkboxes or task markers into live items.
      if (bullet && !/^(?:\[[ xX]?\]|\([ xX]?\))(?:\s|$)/.test(bullet[1] ?? "")) {
        if (startsParagraph || /^#{1,6}[ \t]/.test(pieces[index - 1] ?? "") ||
          lastEscapedBulletLine === index - 1) {
          lastEscapedBulletLine = index;
          cleanup.push({ start: offset, end, line: index + 1, kind: "escapedBullet" });
        }
      } else if (startsParagraph && !pieces[index + 1]?.trim() && /^[\p{L}\p{N}][^<>[\]`\\]*$/u.test(line)) {
        cleanup.push({ start: offset, end, line: index + 1, kind: "paragraph" });
      }
    }
    if (list && !comment) lines.push({ start: offset, end: offset + line.length, prefix: listRaw, bullet: listBullet });
    const selfFollow = Boolean(list) && line.trimEnd().endsWith(FOLLOW_THROUGH_MARKER)
      && !line.trimEnd().slice(0, -FOLLOW_THROUGH_MARKER.length).endsWith("\\");
    if (list && !comment) {
      const at = listRaw.length, rest = line.slice(at);
      const marker = /^(\((?: |x|X)?\)|\[(?: |x|X)?\])([ \t]+)(.+)$/.exec(rest);
      if (marker) {
        const markerText = marker[1] ?? "";
        const markerSpace = marker[2] ?? "";
        const markerBody = marker[3] ?? "";
        const anchor = /<!-- threestrands-task:([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}) -->$/i.exec(line);
        const explicit = explicitAiOrigin(line, anchor?.index);
        let taskText = markerBody.replace(/\s*<!-- threestrands-task:[^\n]* -->$/, "");
        if (explicit !== null) taskText = taskText.replace(/[ \t]+<!-- threestrands-origin:ai -->(?:[ \t]+<!-- threestrands-follow-through -->)?$/, "");
        taskText = taskText.trim();
        const task = markerText.charAt(0) === "(";
        if (taskText) found.push({ start: offset, end: offset + line.length, markerStart: offset + at, markerEnd: offset + at + markerText.length, textStart: offset + at + markerText.length + markerSpace.length, task, checked: /[xX]/.test(markerText), bullet: listBullet, prefix: listRaw, id: anchor?.[1], origin: explicit !== null || (task && (underFollow || selfFollow)) ? "ai" : undefined });
      }
    }
    if (!comment && headingLevel !== null) {
      const trimmed = line.trimEnd();
      if (trimmed.endsWith(FOLLOW_THROUGH_MARKER) && !trimmed.slice(0, -FOLLOW_THROUGH_MARKER.length).endsWith("\\")) {
        followHeading = headingLevel; followListFloor = null;
      }
    } else if (!comment && list && selfFollow) {
      followListFloor = parentCol ?? contentCol ?? indent;
    }
    for (let i = 0; i < line.length;) {
      if (comment) { const end = line.indexOf("-->", i); if (end < 0) break; i = end + 3; comment = false; }
      else if (line.startsWith("<!--", i)) { comment = true; i += 4; }
      else if (line[i] === "\\") i += 2;
      else if (line[i] === "`") { const n = /^`+/.exec(line.slice(i))?.[0]?.length ?? 1; const close = line.indexOf("`".repeat(n), i + n); i = close < 0 ? line.length : close + n; }
      else i++;
    }
    offset += piece.length;
  }
  return { items: found, lines, headings, headingBlocks, cleanup };
}
/** Mirrors the native marker in `meeting_follow_through.rs`. */
const FOLLOW_THROUGH_TAG = "threestrands-follow-through";
export const FOLLOW_THROUGH_MARKER = `<!-- ${FOLLOW_THROUGH_TAG} -->`;
/** The hidden comment on a task saved from an AI-suggested follow-through
 * item, before its task-id comment. Only `ai` is defined. */
export const ORIGIN_AI_MARKER = "<!-- threestrands-origin:ai -->";
/** Where a valid `ai` origin marker starts on `line`: at its end (allowing
 * a follow-through marker after it), or just before the task-id comment at
 * `anchorIndex`. An escaped marker is authored content. Mirrors
 * `explicit_ai_origin` in `note_entities.rs`. */
function explicitAiOrigin(line: string, anchorIndex: number | undefined): number | null {
  let trimmed = line.slice(0, anchorIndex ?? line.length).trimEnd();
  while (trimmed.endsWith(FOLLOW_THROUGH_MARKER)) trimmed = trimmed.slice(0, -FOLLOW_THROUGH_MARKER.length).trimEnd();
  if (!trimmed.endsWith(ORIGIN_AI_MARKER)) return null;
  const start = trimmed.length - ORIGIN_AI_MARKER.length;
  return start > 0 && /[ \t]/.test(trimmed.charAt(start - 1)) ? start : null;
}
const escapedFollowThrough = `\\${FOLLOW_THROUGH_MARKER}`;
// Distinguish projected heading suffixes from authored standalone comments.
const followThroughHeadingBlock = `<!-- ${FOLLOW_THROUGH_TAG}:heading -->`;
const escapedFollowThroughHeadingBlock = `<!-- ${FOLLOW_THROUGH_TAG}:escaped-heading -->`;
const datedRecapHeading = /^## Follow-through \d{4}-\d{2}-\d{2}:/;

const MARKER_UUID = "[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}";
const MARKER_DATE = "\\d{4}-\\d{2}-\\d{2}";
/** One inert metadata comment the app writes at the end of a list item: a task
 * id, a plan decision (`daily_plan.rs`), the follow-through section marker
 * (`meeting_follow_through.rs`), or an AI task's origin (`note_entities.rs`).
 * Anything else stays authored content. */
export const NOTE_METADATA_MARKER = `<!-- (?:threestrands-task:${MARKER_UUID}|threestrands-plan:(?:carried ${MARKER_DATE}|deferred ${MARKER_DATE}|dropped)|threestrands-origin:ai|${FOLLOW_THROUGH_TAG}) -->`;
const markerSuffix = new RegExp(`((?: ${NOTE_METADATA_MARKER})+)$`, "i");
const markerBlock = new RegExp(`^(?:\\r?\\n)[ \\t]*(?:\\r?\\n[ \\t]*)?(${NOTE_METADATA_MARKER}(?: ${NOTE_METADATA_MARKER})*)(?=[ \\t]*(?:\\r?\\n|$))`, "i");
const planDate = (run: string) => [...run.matchAll(new RegExp(`threestrands-plan:\\w+ (${MARKER_DATE})`, "gi"))].every((m) => !Number.isNaN(Date.parse(`${m[1]}T00:00:00Z`)));
const endsWithMarker = (line: string) => {
  const match = markerSuffix.exec(line);
  return match !== null && planDate(match[1] ?? "");
};

/** Meowdown's + [ ] round tasks are an editor representation. The persisted
 * grammar is ( ); standard Markdown [ ] remains a square checklist. */
export function toEditorMarkdown(body: string): string {
  // As with list items, keep heading metadata in an invisible comment atom.
  for (const { start, end } of scanEditorMarkdown(body).headings.reverse()) {
    const line = body.slice(start, end);
    if (line.endsWith(` ${FOLLOW_THROUGH_MARKER}`)) {
      body = body.slice(0, end - FOLLOW_THROUGH_MARKER.length - 1) + `\n\n${followThroughHeadingBlock}` + body.slice(end);
    } else if (datedRecapHeading.test(line) && line.endsWith(` ${escapedFollowThrough}`)) {
      body = body.slice(0, end - escapedFollowThrough.length - 1) + `\n\n${escapedFollowThroughHeadingBlock}` + body.slice(end);
    }
  }
  // Inert metadata comments trailing a list item (task id, plan decision,
  // follow-through marker) move onto their own indented line: a block comment
  // is an invisible atom in meowdown, while an inline comment would show as
  // prose and stop the rest of the line from rendering. The move is reversible
  // by `fromEditorMarkdown`; only an exactly spaced, validated run moves.
  for (const item of scanEditorMarkdown(body).lines.reverse()) {
    const line = body.slice(item.start, item.end);
    let run = markerSuffix.exec(line);
    if (run && !planDate(run[1] ?? "")) run = null;
    // Legacy leniency: a lone task id after any spacing was always hidden.
    const lone = new RegExp(`[ \\t]*<!-- threestrands-task:${MARKER_UUID} -->$`, "i").exec(line);
    const at = run && !/[ \t]/.test(line[run.index - 1] ?? " ") ? run.index : lone && !run ? lone.index : -1;
    const text = at < 0 ? "" : line.slice(item.prefix.length, at).replace(/^(?:\((?: |x|X)?\)|\[(?: |x|X)?\])[ \t]*/, "");
    if (at < 0 || !text.trim()) continue;
    const indent = item.prefix.replace(/[^ \t]/g, " ");
    body = body.slice(0, item.start + at) + `\n\n${indent}${line.slice(at).trim()}` + body.slice(item.end);
  }
  for (const item of noteItemRanges(body).reverse()) {
    const state = item.checked ? "x" : " ";
    if (item.task) body = body.slice(0, item.start) + item.prefix.replace(item.bullet, "+") + `[${state}]` + body.slice(item.markerEnd);
    else {
      body = body.slice(0, item.markerStart) + `[${state}]` + body.slice(item.markerEnd);
      if (item.bullet === "+") body = body.slice(0, item.start) + item.prefix.replace("+", "-") + body.slice(item.start + item.prefix.length);
    }
  }
  return body;
}
/** A list item with a metadata block holds two blocks, so the editor writes
 * its whole list loose (a blank line between every item). Once the blocks are
 * folded back, take those blank lines out again where the saved note had none
 * between the same items, so an untouched note saves byte for byte. */
function restoreTightLists(body: string, original: string): string {
  const gaps = (text: string) => {
    const lines = scanEditorMarkdown(text).lines;
    return {
      lines,
      gaps: lines.slice(1).map((next, i) => {
        const previous = lines[i];
        return previous ? text.slice(previous.end, next.start) : "";
      }),
    };
  };
  const now = gaps(body), before = gaps(original);
  const aligned = now.lines.length === before.lines.length;
  const originalBlank = before.gaps.some((gap) => /^\r?\n(?:[ \t]*\r?\n)+$/.test(gap));
  for (let i = now.gaps.length - 1; i >= 0; i--) {
    const nowGap = now.gaps[i];
    if (nowGap === undefined || !/^\r?\n(?:[ \t]*\r?\n)+$/.test(nowGap)) continue;
    const beforeGap = before.gaps[i];
    const tight = aligned ? beforeGap !== undefined && /^\r?\n$/.test(beforeGap) : !originalBlank;
    if (!tight) continue;
    const break_ = /^\r?\n/.exec(nowGap)?.[0];
    const nowLine = now.lines[i];
    const nextLine = now.lines[i + 1];
    if (break_ === undefined || !nowLine || !nextLine) continue;
    body = body.slice(0, nowLine.end) + break_ + body.slice(nextLine.start);
  }
  return body;
}
export function fromEditorMarkdown(body: string, original = ""): string {
  const { headings, headingBlocks } = scanEditorMarkdown(body);
  const headingEnds = new Set(headings.map(({ end }) => end));
  for (const { start, end, marker } of headingBlocks.reverse()) {
    const breaks = /(?:\r?\n){1,2}$/.exec(body.slice(Math.max(0, start - 4), start))?.[0] ?? "";
    const headingEnd = start - breaks.length;
    // When a heading was deleted or converted, discard its editor-only block.
    const attached = headingEnds.has(headingEnd);
    body = body.slice(0, attached ? headingEnd : start) + (attached ? ` ${marker}` : "") + body.slice(end);
  }
  // Fold only a validated, adjacent metadata block belonging to a list
  // item. Other comments remain authored content.
  let folded = false;
  for (const item of scanEditorMarkdown(body).lines.reverse()) {
    if (endsWithMarker(body.slice(item.start, item.end))) continue;
    const following = body.slice(item.end);
    const block = markerBlock.exec(following);
    const blockMarker = block?.[1];
    if (block && blockMarker !== undefined && planDate(blockMarker)) { body = body.slice(0, item.end) + ` ${blockMarker}` + following.slice(block[0].length); folded = true; }
  }
  if (folded) body = restoreTightLists(body, original);
  const source = noteItemRanges(original);
  const originalText = (item: ReturnType<typeof noteItemRanges>[number], value: string) => value.slice(item.textStart, item.end).replace(/<!--.*?-->/g, "").trim();
  const ranges = noteItemRanges(body);
  for (const item of [...ranges].reverse()) {
    const round = item.task || item.bullet === "+";
    const previous = source.find((other) => item.id ? other.id === item.id : originalText(item, body) === originalText(other, original));
    const bullet = previous && (previous.task === round || /^\d/.test(previous.bullet)) ? previous.bullet : "-";
    const prefix = item.prefix.replace(item.bullet, bullet);
    const rawMarker = body.slice(item.markerStart, item.markerEnd);
    let marker = round ? `(${item.checked ? rawMarker.includes("X") ? "X" : "x" : " "})` : rawMarker;
    if (previous && previous.task === round && previous.checked === item.checked) marker = original.slice(previous.markerStart, previous.markerEnd);
    body = body.slice(0, item.start) + prefix + marker + body.slice(item.markerEnd);
  }
  return body;
}

function labelEnds(line: string): Map<number, number> {
  const ends = new Map<number, number>(), stack: number[] = [];
  for (let i = 0; i < line.length; i++) {
    if (line[i] === "\\") { i++; continue; }
    if (line[i] === "[") stack.push(i);
    else if (line[i] === "]") { const start = stack.pop(); if (start !== undefined) ends.set(start, i); }
  }
  return ends;
}

/** Entity-link counterpart of the native source scanner, used by the demo.
 * It never resolves or fetches a target. */
export function extractNoteEntityLinks(body: string): { links: EntityLink[]; unclosedFence: boolean } {
  const links: EntityLink[] = [];
  let quoteFence: { ch: string; size: number } | null = null;
  let offset = 0, fence: { ch: string; size: number } | null = null, comment = false;
  const listStack: number[] = [];
  for (const piece of body.match(/[^\n]*\n|[^\n]+$/g) ?? []) {
    const line = piece.replace(/[\r\n]+$/, ""), text = line.replace(/^[ \t]*/, ""), indent = indentationColumns(line);
    if (!fence && text && !text.startsWith(">")) {
      while (listStack.length) {
        const top = listStack[listStack.length - 1];
        if (top === undefined || indent >= top) break;
        listStack.pop();
      }
    }
    const baseCol = listStack[listStack.length - 1] ?? 0;
    const run = /^(`{3,}|~{3,})(.*)$/.exec(text);
    if (run) {
      const marks = run[1] ?? "";
      const rest = run[2] ?? "";
      if (fence || indent < baseCol + 4) {
        if (!fence) fence = { ch: marks.charAt(0), size: marks.length };
        else if (fence.ch === marks.charAt(0) && marks.length >= fence.size && !rest.trim()) fence = null;
        offset += piece.length; continue;
      }
    }
    if (fence) { offset += piece.length; continue; }
    if (text.startsWith(">")) {
      listStack.length = 0;
      const content = text.replace(/^(?:> ?)+/, "");
      const run = /^(`{3,}|~{3,})(.*)$/.exec(content);
      if (run) {
        const marks = run[1] ?? "";
        const rest = run[2] ?? "";
        if (!quoteFence) quoteFence = { ch: marks.charAt(0), size: marks.length };
        else if (quoteFence.ch === marks.charAt(0) && marks.length >= quoteFence.size && !rest.trim()) quoteFence = null;
        offset += piece.length; continue;
      }
      if (quoteFence || content.startsWith("    ") || content.startsWith("\t")) { offset += piece.length; continue; }
    } else quoteFence = null;
    const list = /^([ \t]*)([-+*]|\d+[.)])([ \t]+)/.exec(line);
    const code = indent >= baseCol + 4;
    if (code) { offset += piece.length; continue; }
    if (list) {
      const contentCol = [...list[0]].reduce((column, ch) => ch === "\t" ? column + 4 - column % 4 : column + 1, 0);
      listStack.push(contentCol);
    }
    const labels = labelEnds(line);
    for (let i = 0; i < line.length;) {
      if (comment) { const end = line.indexOf("-->", i); if (end < 0) break; i = end + 3; comment = false; continue; }
      if (line.startsWith("<!--", i)) { comment = true; i += 4; continue; }
      if (line[i] === "\\") { i += 2; continue; }
      if (line[i] === "`") {
        const n = /^`+/.exec(line.slice(i))?.[0]?.length ?? 1;
        let j = i + n, closed = false;
        while (j < line.length) { if (line[j] !== "`") { j++; continue; } const k = /^`+/.exec(line.slice(j))?.[0]?.length ?? 1; j += k; if (k === n) { closed = true; break; } }
        i = closed ? j : i + n; continue;
      }
      if (line[i] === "[" && line[i - 1] !== "!") {
        const close = labels.get(i) ?? -1, end = close < 0 || line[close + 1] !== "(" ? -1 : line.indexOf(")", close + 2);
        if (end >= 0) {
          const href = line.slice(close + 2, end), reference = parseNoteReference(href);
          if (href.startsWith("threestrands:") && utf8(href) > MAX_NOTE_REFERENCE_BYTES) throw new Error("This note contains an item reference that is too long");
          if (reference) links.push({ reference, href: noteReferenceHref(reference), label: noteInlineText(line.slice(i + 1, close)), context: notePreview(line), start: offset + i });
          i = end + 1; continue;
        }
      }
      i++;
    }
    offset += piece.length;
  }
  if (links.length > MAX_NOTE_ENTITY_LINKS) throw new Error("This note has too many item links (maximum 500)");
  return { links, unclosedFence: fence !== null };
}
