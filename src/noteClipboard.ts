import { FRONTMATTER } from "./noteMarkdown";
import { NOTE_METADATA_MARKER, parseNoteReference } from "./noteEntities";
import { renderPublishedNoteBody } from "./notePublishing";
import { escapeHtml } from "./escapeHtml";

const MARKER_AT_START = new RegExp(`^${NOTE_METADATA_MARKER}`, "i");
const FENCE = /^ {0,3}(`{3,}|~{3,})(.*)$/;

function bracketEnds(line: string): Map<number, number> {
  const ends = new Map<number, number>();
  const stack: number[] = [];
  for (let i = 0; i < line.length; i++) {
    if (line[i] === "\\") { i++; continue; }
    if (line[i] === "[") stack.push(i);
    else if (line[i] === "]") {
      const start = stack.pop();
      if (start !== undefined) ends.set(start, i);
    }
  }
  return ends;
}

/** One non-fence line with metadata comments dropped together with the
 * whitespace before them and entity links reduced to their labels. Code
 * spans and comments (other than the app's own markers) stay as written. */
function cleanLine(line: string, inComment: boolean): { text: string; inComment: boolean } {
  const ends = bracketEnds(line);
  let out = "";
  let i = 0;
  while (i < line.length) {
    if (inComment) {
      const end = line.indexOf("-->", i);
      if (end < 0) { out += line.slice(i); i = line.length; }
      else { out += line.slice(i, end + 3); i = end + 3; inComment = false; }
      continue;
    }
    if (line.startsWith("<!--", i)) {
      const marker = MARKER_AT_START.exec(line.slice(i));
      if (marker) {
        out = out.replace(/[ \t]+$/, "");
        i += marker[0].length;
        continue;
      }
      const end = line.indexOf("-->", i + 4);
      if (end < 0) { out += line.slice(i); inComment = true; i = line.length; }
      else { out += line.slice(i, end + 3); i = end + 3; }
      continue;
    }
    const ch = line.charAt(i);
    if (ch === "\\") { out += line.slice(i, i + 2); i += 2; continue; }
    if (ch === "`") {
      const run = /^`+/.exec(line.slice(i))?.[0];
      if (run === undefined) { out += ch; i++; continue; }
      const close = line.indexOf(run, i + run.length);
      if (close < 0) { out += run; i += run.length; }
      else { out += line.slice(i, close + run.length); i = close + run.length; }
      continue;
    }
    if (ch === "[" && line[i - 1] !== "!") {
      const close = ends.get(i) ?? -1;
      const hrefEnd = close >= 0 && line[close + 1] === "(" ? line.indexOf(")", close + 2) : -1;
      if (hrefEnd >= 0 && parseNoteReference(line.slice(close + 2, hrefEnd))) {
        out += line.slice(i + 1, close);
        i = hrefEnd + 1;
        continue;
      }
    }
    out += ch;
    i++;
  }
  return { text: out, inComment };
}

function cleanBody(body: string): string {
  const out: string[] = [];
  let fence: { ch: string; size: number } | null = null;
  let inComment = false;
  for (const line of body.split("\n")) {
    const run = inComment ? null : FENCE.exec(line);
    const runMark = run?.[1];
    const runRest = run?.[2] ?? "";
    if (!fence && runMark && !(runMark.startsWith("`") && runRest.includes("`"))) {
      fence = { ch: runMark.charAt(0), size: runMark.length };
      out.push(line);
      continue;
    }
    if (fence) {
      out.push(line);
      if (runMark && runMark.charAt(0) === fence.ch && runMark.length >= fence.size && !runRest.trim()) fence = null;
      continue;
    }
    const cleaned = cleanLine(line, inComment);
    inComment = cleaned.inComment;
    out.push(cleaned.text);
  }
  return out.join("\n");
}

/** The note as Markdown for `text/plain`: the title as a heading, then the
 * body without frontmatter, metadata comments, or entity-link destinations. */
export function buildClipboardMarkdown(title: string, body: string): string {
  const cleaned = cleanBody(body.replace(/\r\n?/g, "\n").replace(FRONTMATTER, ""))
    .replace(/^\n+/, "")
    .replace(/\s+$/, "");
  const heading = title.trim();
  const parts = [heading ? `# ${heading}` : "", cleaned].filter(Boolean);
  return parts.length ? `${parts.join("\n\n")}\n` : "";
}

/** The note as formatted HTML for `text/html`: the title as a heading, then
 * the published rendering (sanitized; links and images stay private). */
export function buildClipboardHtml(title: string, body: string): string {
  const heading = title.trim();
  const html = renderPublishedNoteBody(body);
  return heading ? `<h1>${escapeHtml(heading)}</h1>${html}` : html;
}

/** Writes both clipboard forms, falling back to plain Markdown text when
 * `ClipboardItem` or `clipboard.write` is unavailable. A rejected write
 * rejects with the same reason. */
export async function copyNoteToClipboard(title: string, body: string): Promise<void> {
  const markdown = buildClipboardMarkdown(title, body);
  const clipboard = navigator.clipboard;
  if (typeof ClipboardItem === "function" && typeof clipboard?.write === "function") {
    await clipboard.write([new ClipboardItem({
      "text/plain": new Blob([markdown], { type: "text/plain" }),
      "text/html": new Blob([buildClipboardHtml(title, body)], { type: "text/html" }),
    })]);
    return;
  }
  await clipboard.writeText(markdown);
}
