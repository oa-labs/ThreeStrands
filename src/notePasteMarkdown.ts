import type { TypedEditor } from "@meowdown/core";
import { Lexer, type Token } from "marked";

type PasteSlice = Parameters<NonNullable<TypedEditor["view"]["props"]["handlePaste"]>>[2];
type PasteContent = PasteSlice["content"];

function inlineWithInvisibleBreaks(tokens: Token[]): string {
  return tokens.map((token) => {
    if (token.type === "br" && token.raw === "\\\n") return "  \n";
    if (!("tokens" in token) || !token.tokens || !("text" in token) || !token.text.includes("\\\n")) return token.raw;
    const inner = inlineWithInvisibleBreaks(token.tokens);
    const start = token.raw.indexOf(token.text);
    if (start < 0 || inner === token.text) return token.raw;
    return token.raw.slice(0, start) + inner + token.raw.slice(start + token.text.length);
  }).join("");
}

function normalizeContent(content: PasteContent): PasteContent {
  let normalized = content;
  content.forEach((node, _offset, index) => {
    if (node.type.spec.code) return;
    if (node.isText && node.text?.includes("\\\n")) {
      const text = inlineWithInvisibleBreaks(Lexer.lexInline(node.text));
      if (text !== node.text) normalized = normalized.replaceChild(index, node.type.schema.text(text, node.marks));
    } else if (node.childCount) {
      const children = normalizeContent(node.content);
      if (children !== node.content) normalized = normalized.replaceChild(index, node.copy(children));
    }
  });
  return normalized;
}

// Meowdown keeps newline characters in inline source and displays the
// backslash in a Markdown hard break. Use the equivalent two-space spelling.
export function normalizeNotePaste(slice: PasteSlice): PasteSlice {
  const content = normalizeContent(slice.content);
  if (content === slice.content) return slice;
  const Slice = slice.constructor as new (content: PasteContent, openStart: number, openEnd: number) => PasteSlice;
  return new Slice(content, slice.openStart, slice.openEnd);
}
