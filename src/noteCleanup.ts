import { noteCleanupRanges } from "./noteEntities";

export type NoteLayoutEdit = { line: number; style: "heading" | "subheading" | "bullet" };

const LAYOUT_PREFIX = { heading: "## ", subheading: "### ", bullet: "- " } as const;

/** Restore imported bullet syntax without interpreting other backslashes. */
export function cleanupNoteFormatting(markdown: string): string {
  let result = markdown;
  for (const { start, end, kind } of noteCleanupRanges(markdown).reverse()) {
    if (kind !== "escapedBullet") continue;
    const line = markdown.slice(start, end);
    const cleaned = line.replace(/^\\+/, "").replace(/(?:[ \t]*(?:&#x20;|&#32;))+[ \t]*$/i, "");
    if (/^-\s+\S/.test(cleaned)) result = result.slice(0, start) + cleaned + result.slice(end);
  }
  return result;
}

export function noteLayoutCandidateLines(markdown: string): number[] {
  return noteCleanupRanges(markdown).filter(({ kind }) => kind === "paragraph").map(({ line }) => line);
}

/** The provider picks a format. The original note supplies every word. */
export function applyNoteLayout(markdown: string, edits: readonly NoteLayoutEdit[]): string {
  const byLine = new Map(edits.map(({ line, style }) => [line, style]));
  let result = markdown;
  for (const { start, line, kind } of noteCleanupRanges(markdown).reverse()) {
    const style = byLine.get(line);
    if (kind === "paragraph" && style && Object.hasOwn(LAYOUT_PREFIX, style)) {
      result = result.slice(0, start) + LAYOUT_PREFIX[style] + result.slice(start);
    }
  }
  return result;
}
