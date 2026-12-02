import { collapseWhitespace, splitWikiLink } from "./noteWikiLinks";

/** Most characters of a note shown under its title in the list, as natively. */
export const NOTE_PREVIEW_CHARS = 140;

const isFence = (line: string) => /^ {0,3}(`{3,}|~{3,})/.test(line);
const isRule = (line: string) => {
  const marks = line.replace(/\s/g, "");
  return marks.length >= 3 && /^(-+|\*+|_+)$/.test(marks);
};
const isTableDivider = (line: string) => line.includes("-") && line.includes("|") && /^[|\-: ]+$/.test(line);

function stripBlockMarkers(line: string): string {
  for (;;) {
    const before = line;
    line = line.trimStart().replace(/^>/, "").trimStart();
    line = line.replace(/^#{1,6}(?= )/, "").trimStart();
    line = line.replace(/^[-*+] /, "").replace(/^\d+[.)] /, "").replace(/^(?:\[[ xX]?\]|\([ xX]?\)) /, "");
    if (line === before) return line;
  }
}

function inlinePlain(line: string): string {
  const chars = [...line];
  const nextPositions = (needle: string[]) => {
    const positions = new Int32Array(chars.length + 1); positions.fill(-1);
    let next = -1;
    for (let i = chars.length - 1; i >= 0; i--) { if (needle.every((ch, n) => chars[i + n] === ch)) next = i; positions[i] = next; }
    return positions;
  };
  const squares = nextPositions(["]"]), parens = nextPositions([")"]), angles = nextPositions([">"]), protocols = nextPositions([":", "/", "/"]);
  let out = "";
  let index = 0;
  const run = (ch: string) => { let count = 0; while (chars[index + count] === ch) count++; return count; };
  while (index < chars.length) {
    const ch = chars[index]!;
    const next = chars[index + 1];
    if (ch === "\\" && next !== undefined && /[!-/:-@[-`{-~]/.test(next)) { out += next; index += 2; continue; }
    if (ch === "[" && next === "[") {
      const close = squares[index + 2] ?? -1;
      const inner = close >= 0 && chars[close + 1] === "]" ? chars.slice(index + 2, close).join("") : null;
      if (inner !== null && !inner.includes("[")) {
        const { target, label } = splitWikiLink(inner);
        if (target) { out += label; index = close + 2; continue; }
      }
      out += ch; index++; continue;
    }
    if (ch === "!" && next === "[") { index++; continue; }
    if (ch === "[") {
      const close = squares[index + 1];
      const end = close >= 0 && chars[close + 1] === "(" ? parens[close + 2] : -1;
      if (end >= 0) { out += inlinePlain(chars.slice(index + 1, close).join("")); index = end + 1; continue; }
      out += ch; index++; continue;
    }
    if (ch === "<" && chars.slice(index, index + 4).join("") === "<!--") {
      // An HTML comment, such as the size the editor keeps after a resized image, isn't text.
      let close = index + 4;
      while (close < chars.length && chars.slice(close, close + 3).join("") !== "-->") close++;
      index = Math.min(close + 3, chars.length);
      continue;
    }
    if (ch === "<") {
      const end = angles[index + 1], until = end < 0 ? chars.length : end;
      if (protocols[index + 1] >= 0 && protocols[index + 1] < until) {
        out += chars.slice(index + 1, until).join(""); index = end < 0 ? chars.length : end + 1; continue;
      }
    }
    if ((ch === "*" || ch === "`") || ((ch === "~" || ch === "=") && next === ch)) { index += run(ch); continue; }
    if (ch === "_") {
      const count = run("_");
      const before = chars[index - 1];
      const after = chars[index + count];
      // Underscores mark emphasis at word edges; inside a word (snake_case) they're text.
      if (before && after && /[\p{L}\p{N}]/u.test(before) && /[\p{L}\p{N}]/u.test(after)) out += "_".repeat(count);
      index += count;
      continue;
    }
    out += ch === "|" ? " " : ch;
    index++;
  }
  return out;
}

/** A note's Markdown as the plain text the list shows, by the native rules (src-tauri/src/notes.rs `plain_text`). */
export function notePlainText(body: string): string {
  const lines = body.split(/\r?\n/);
  let start = 0;
  if (lines[0]?.trimEnd() === "---") {
    const end = lines.findIndex((line, index) => index > 0 && ["---", "..."].includes(line.trimEnd()));
    if (end !== -1) start = end + 1;
  }
  const words: string[] = [];
  for (const raw of lines.slice(start)) {
    const line = raw.trim();
    if (isFence(line) || isRule(line) || isTableDivider(line)) continue;
    words.push(...inlinePlain(stripBlockMarkers(line)).split(/\s+/).filter(Boolean));
  }
  return words.join(" ");
}

/** The list's preview: plain text, cut with an ellipsis. */
export function notePreview(body: string): string {
  const text = notePlainText(body);
  const chars = [...text];
  if (chars.length <= NOTE_PREVIEW_CHARS) return text;
  const prefix = chars.slice(0, NOTE_PREVIEW_CHARS - 1).join("");
  const atWordEnd = /\s/u.test(chars[NOTE_PREVIEW_CHARS - 1]);
  const wholeWords = atWordEnd ? prefix : prefix.replace(/\s+\S*$/u, "");
  return `${wholeWords.trimEnd()}…`;
}

/** Inline task titles and link labels keep literal list-like prefixes. */
export function noteInlineText(text: string): string { return collapseWhitespace(inlinePlain(text)); }
