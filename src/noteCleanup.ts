import { noteCleanupRanges } from "./noteEntities";

export type NoteLayoutEdit = { line: number; style: "heading" | "subheading" | "bullet" };

const LAYOUT_PREFIX = { heading: "## ", subheading: "### ", bullet: "- " } as const;

function editRanges(markdown: string, replace: (
  range: ReturnType<typeof noteCleanupRanges>[number], text: string,
) => string | undefined): string {
  const parts: string[] = [];
  let offset = 0;
  for (const range of noteCleanupRanges(markdown)) {
    const text = markdown.slice(range.start, range.end);
    const replacement = replace(range, text);
    if (replacement === undefined || replacement === text) continue;
    parts.push(markdown.slice(offset, range.start), replacement);
    offset = range.end;
  }
  return parts.length ? parts.join("") + markdown.slice(offset) : markdown;
}

/** Restore imported bullet syntax without interpreting other backslashes. */
export function cleanupNoteFormatting(markdown: string): string {
  return editRanges(markdown, ({ kind }, text) => {
    if (kind !== "escapedBullet") return;
    const cleaned = text.replace(/^\\+-[ \t]+/, "- ").replace(/(?:[ \t]*(?:&#x20;|&#32;))+[ \t]*$/i, "");
    if (/^- \S/.test(cleaned) && !/^(?:-[ \t]*){3,}$/.test(cleaned)) return cleaned;
  });
}

export function noteLayoutCandidateLines(markdown: string): number[] {
  return noteCleanupRanges(markdown).filter(({ kind }) => kind === "paragraph").map(({ line }) => line);
}

/** The provider picks a format. The original note supplies every word. */
export function applyNoteLayout(markdown: string, edits: readonly NoteLayoutEdit[]): string {
  const byLine = new Map(edits.map(({ line, style }) => [line, style]));
  return editRanges(markdown, ({ line, kind }, text) => {
    const style = byLine.get(line);
    if (kind === "paragraph" && style && Object.hasOwn(LAYOUT_PREFIX, style)) return LAYOUT_PREFIX[style] + text;
  });
}
