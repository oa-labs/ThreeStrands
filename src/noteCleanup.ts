import { markdownToDoc } from "@meowdown/core";
import { Marked, type Tokens } from "marked";
import { noteCleanupRanges } from "./noteEntities";

export type NoteLayoutEdit = { line: number; style: "heading" | "subheading" | "bullet" | "numbered" | "quote" };

const LAYOUT_PREFIX = { heading: "## ", subheading: "### ", bullet: "- ", numbered: "1. ", quote: "> " } as const;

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

const markdownLexer = new Marked();
const singleLineItem = /^[^\n]+(?:\n[ \t]*)*$/;
const lineBreakCount = (text: string) => text.split("\n").length - 1;

function noteBlocks(markdown: string) {
  const blocks: ReturnType<typeof markdownToDoc>[] = [];
  markdownToDoc(markdown, { frontmatter: true }).forEach((node) => {
    if (node.type.name !== "paragraph" || node.content.size > 0) blocks.push(node);
  });
  return blocks;
}

/** Use top-level list tokens to keep spacing in structured items and other blocks. */
function tightenSimpleLists(markdown: string): string {
  const lines: string[] = markdown.match(/[^\r\n]*(?:\r\n?|\n)|[^\r\n]+$/g) ?? [];
  const normalized = markdown.replace(/\r\n?/g, "\n");
  const frontmatter = /^---[ \t]*\n(?:[\s\S]*?\n)?---[ \t]*(?:\n|$)/.exec(normalized)?.[0] ?? "";
  const body = normalized.slice(frontmatter.length);
  const tokens = markdownLexer.lexer(body);
  if (tokens.map(({ raw }) => raw).join("") !== body) return markdown;

  let line = lineBreakCount(frontmatter);
  for (const [index, token] of tokens.entries()) {
    const items: Tokens.ListItem[] = token.type === "list" ? token.items : [];
    if (items.length > 1 && items.every(({ raw }) => singleLineItem.test(raw))) {
      let itemLine = line;
      for (const item of items.slice(0, -1)) {
        const nextItemLine = itemLine + lineBreakCount(item.raw);
        lines.fill("", itemLine + 1, nextItemLine);
        itemLine = nextItemLine;
      }
      const gap = tokens[index - 1];
      if (gap?.type === "space" && tokens[index - 2]?.type === "heading") {
        lines.fill("", line - lineBreakCount(gap.raw) + 2, line);
      }
    }
    line += lineBreakCount(token.raw);
  }

  const tightened = lines.join("");
  // Notes also support syntax outside the lexer grammar, such as math fences.
  // Check with the editor's parser before accepting changes to source spacing.
  if (tightened === markdown) return markdown;
  const before = noteBlocks(markdown), after = noteBlocks(tightened);
  return before.length === after.length && before.every((block, index) => {
    const afterBlock = after[index];
    return afterBlock !== undefined && block.eq(afterBlock);
  })
    ? tightened : markdown;
}

/** Restore imported bullet syntax and tighten simple lists. */
export function cleanupNoteFormatting(markdown: string): string {
  const repaired = editRanges(markdown, ({ kind }, text) => {
    if (kind !== "escapedBullet") return undefined;
    const cleaned = text.replace(/^\\+-[ \t]+/, "- ").replace(/(?:[ \t]*(?:&#x20;|&#32;))+[ \t]*$/i, "");
    if (/^- \S/.test(cleaned) && !/^(?:-[ \t]*){3,}$/.test(cleaned)) return cleaned;
    return undefined;
  });
  return tightenSimpleLists(repaired);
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
    return undefined;
  });
}
