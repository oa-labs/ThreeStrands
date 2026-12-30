import DOMPurify from "dompurify";
import { Marked } from "marked";
import { matchesShortcut } from "./commands";
import { sanitizeCssDeclaration } from "./emailRenderingPolicy";
import { LINKIFY_PATTERN, linkHrefFor, trimTrailingPunctuation } from "./linkify";

export type FormattingShortcut = {
  id: string;
  title: string;
  key: string;
  command: string;
  value?: string;
  prompt?: "link" | "color";
  listOnly?: boolean;
};

export const formattingShortcuts: FormattingShortcut[] = [
  { id: "format.bold", title: "Bold", key: "Mod+b", command: "bold" },
  { id: "format.italic", title: "Italics", key: "Mod+i", command: "italic" },
  { id: "format.underline", title: "Underline", key: "Mod+u", command: "underline" },
  { id: "format.link", title: "Hyperlink", key: "Mod+k", command: "createLink", prompt: "link" },
  { id: "format.color", title: "Color", key: "Mod+Shift+c", command: "foreColor", prompt: "color" },
  { id: "format.strike", title: "Strikethrough", key: "Mod+Shift+x", command: "strikeThrough" },
  { id: "format.fixedWidth", title: "Fixed-Width", key: "Mod+Shift+m", command: "fontName", value: "monospace" },
  { id: "format.numbers", title: "Numbered List", key: "Mod+Shift+7", command: "insertOrderedList" },
  { id: "format.bullets", title: "Bulleted List", key: "Mod+Shift+8", command: "insertUnorderedList" },
  { id: "format.quote", title: "Quote", key: "Mod+Shift+9", command: "formatBlock", value: "blockquote" },
  { id: "format.codeBlock", title: "Code Block", key: "Mod+Shift+0", command: "formatBlock", value: "pre" },
  { id: "format.normal", title: "Normal Text", key: "Mod+0", command: "formatBlock", value: "p" },
  { id: "format.clear", title: "Clear Formatting", key: "Mod+\\", command: "removeFormat" },
  { id: "format.indentList", title: "Indent List", key: "Tab", command: "indent", listOnly: true },
  { id: "format.outdentList", title: "Outdent List", key: "Shift+Tab", command: "outdent", listOnly: true },
  { id: "format.indent", title: "Increase Indent", key: "Mod+]", command: "indent" },
  { id: "format.outdent", title: "Decrease Indent", key: "Mod+[", command: "outdent" },
];

/** The everyday formats offered as hints while body text is selected. */
export const selectionFormattingHints = ["format.bold", "format.italic", "format.clear", "format.link", "format.normal", "format.codeBlock", "format.strike", "format.bullets", "format.numbers"]
  .flatMap((id) => {
    const shortcut = formattingShortcuts.find((candidate) => candidate.id === id);
    return shortcut ? [shortcut] : [];
  });

/**
 * Hints shown only while the composer has room for them on one line, keyed to
 * the order they drop out: 4 goes first, then 3, then 2, then 1.
 */
export const optionalFormattingHints: Record<string, 1 | 2 | 3 | 4> = { "format.codeBlock": 1, "format.bullets": 2, "format.numbers": 3, "format.strike": 4 };

export function formattingShortcutFor(event: KeyboardEvent): FormattingShortcut | undefined {
  return formattingShortcuts.find((shortcut) => matchesShortcut(event, shortcut.key));
}

export function selectionIsInList(editor: HTMLElement): boolean {
  const node = window.getSelection()?.anchorNode;
  const element = node instanceof Element ? node : node?.parentElement;
  return Boolean(element?.closest("li") && editor.contains(element));
}

// Markdown-style markers that start a list when typed alone and followed by
// a space: `*` for bullets, `1.` for numbers.
const listShortcutMarkers: Record<string, "ul" | "ol"> = { "*": "ul", "1.": "ol" };

// A Markdown code fence typed alone and followed by Enter starts a code block.
const codeFenceMarker = "```";

/**
 * The block holding a collapsed caret when that block's only text is a typed
 * marker ending at the caret, together with the marker. The editor itself
 * counts as the block while it holds nothing but the marker. Lists and code
 * blocks never start another block this way.
 */
function caretMarkerBlock(editor: HTMLElement, isMarker: (text: string) => boolean): { container: Element; marker: string; selection: Selection } | null {
  const selection = window.getSelection();
  if (!selection?.rangeCount || !selection.isCollapsed) return null;

  const range = selection.getRangeAt(0);
  if (!editor.contains(range.endContainer)) return null;

  const anchorElement = range.endContainer instanceof Element
    ? range.endContainer
    : range.endContainer.parentElement;
  if (anchorElement?.closest("li, pre")) return null;

  const block = anchorElement?.closest("p, div, blockquote");
  const container = block && block !== editor && editor.contains(block)
    ? block
    : isMarker(editor.textContent ?? "") && !editor.querySelector("p, div, blockquote, pre, br")
      ? editor
      : null;
  if (!container) return null;

  const contents = document.createRange();
  contents.selectNodeContents(container);
  const beforeCaret = contents.cloneRange();
  beforeCaret.setEnd(range.endContainer, range.endOffset);
  const afterCaret = contents.cloneRange();
  afterCaret.setStart(range.endContainer, range.endOffset);
  const marker = beforeCaret.toString();
  if (!isMarker(marker) || afterCaret.toString() !== "") return null;
  return { container, marker, selection };
}

/** Replaces a marker block with `replacement` and puts the caret at the start of `caretIn`. */
function replaceMarkerBlock(editor: HTMLElement, container: Element, replacement: Element, caretIn: Node, selection: Selection) {
  if (container === editor) editor.replaceChildren(replacement);
  else container.replaceWith(replacement);
  placeCaretAtStart(caretIn, selection);
}

function placeCaretAtStart(node: Node, selection: Selection) {
  const caret = document.createRange();
  caret.setStart(node, 0);
  caret.collapse(true);
  selection.removeAllRanges();
  selection.addRange(caret);
}

/**
 * Converts a standalone list marker (`*` or `1.`) followed by a space into an
 * empty bulleted or numbered list. The caller invokes this while handling the
 * space key, before the browser inserts the space itself.
 */
export function applyListShortcut(editor: HTMLElement): boolean {
  const found = caretMarkerBlock(editor, (text) => Object.hasOwn(listShortcutMarkers, text));
  if (!found) return false;

  const listTag = listShortcutMarkers[found.marker];
  if (!listTag) return false;
  const list = document.createElement(listTag);
  const item = document.createElement("li");
  item.append(document.createElement("br"));
  list.append(item);
  replaceMarkerBlock(editor, found.container, list, item, found.selection);
  return true;
}

export function selectionCodeBlock(editor: HTMLElement): HTMLPreElement | null {
  const node = window.getSelection()?.anchorNode;
  const element = node instanceof Element ? node : node?.parentElement;
  const pre = element?.closest("pre");
  return pre && editor.contains(pre) ? pre : null;
}

/** The code blocks the selection reaches into, including through a select-all anchored on the editor. */
function selectedCodeBlocks(editor: HTMLElement): HTMLPreElement[] {
  const selection = window.getSelection();
  if (!selection?.rangeCount) return [];
  const range = selection.getRangeAt(0);
  const blocks = Array.from(editor.querySelectorAll("pre")).filter((pre) => range.intersectsNode(pre));
  const enclosing = selectionCodeBlock(editor);
  return enclosing && !blocks.includes(enclosing) ? [enclosing, ...blocks] : blocks;
}

/**
 * Turns code blocks back into ordinary lines and selects what they held.
 * `formatBlock` cannot do this reliably: around nested blocks such as a list
 * it wraps the contents in a new block and leaves the `<pre>` in place.
 */
function unwrapCodeBlocks(blocks: HTMLPreElement[]) {
  const lines = blocks.map((pre) => {
    const line = document.createElement("div");
    line.append(...Array.from(pre.childNodes));
    pre.replaceWith(line);
    return line;
  });
  const selection = window.getSelection();
  if (!selection || !lines.length) return;
  const first = lines[0];
  const last = lines[lines.length - 1];
  if (!first || !last) return;
  const range = document.createRange();
  range.setStart(first, 0);
  range.setEnd(last, last.childNodes.length);
  selection.removeAllRanges();
  selection.addRange(range);
}

/** The deepest last descendant of `node`, or `node` itself when it has no children. */
function lastLeaf(node: Node): Node {
  while (node.lastChild) node = node.lastChild;
  return node;
}

/** Removes the code block's final line break, whether written as `\n` text or `<br>`. */
function removeTrailingLineBreak(pre: HTMLPreElement) {
  for (let leaf = lastLeaf(pre); leaf !== pre; leaf = lastLeaf(pre)) {
    if (leaf instanceof Text && !leaf.data) {
      leaf.remove();
      continue;
    }
    if (leaf instanceof HTMLBRElement) leaf.remove();
    else if (leaf instanceof Text && leaf.data.endsWith("\n")) {
      leaf.data = leaf.data.slice(0, -1);
      if (!leaf.data) leaf.remove();
    }
    return;
  }
}

/**
 * Handles Enter for code blocks. A code fence (```) typed alone starts an
 * empty code block. Inside a code block, Enter adds a line to the block,
 * except on an empty last line, where it leaves the block and starts a normal
 * line after it. Returns false when Enter should keep its usual behavior.
 */
export function applyCodeBlockEnter(editor: HTMLElement): boolean {
  const fence = caretMarkerBlock(editor, (text) => text === codeFenceMarker);
  if (fence) {
    const pre = document.createElement("pre");
    pre.append(document.createElement("br"));
    replaceMarkerBlock(editor, fence.container, pre, pre, fence.selection);
    return true;
  }

  const selection = window.getSelection();
  const pre = selectionCodeBlock(editor);
  if (!pre || !selection?.rangeCount || !selection.isCollapsed) return false;

  const range = selection.getRangeAt(0);
  const beforeCaret = document.createRange();
  beforeCaret.selectNodeContents(pre);
  beforeCaret.setEnd(range.endContainer, range.endOffset);
  const afterCaret = document.createRange();
  afterCaret.selectNodeContents(pre);
  afterCaret.setStart(range.endContainer, range.endOffset);
  const before = composeHtmlToText(beforeCaret.cloneContents());
  // Engines keep a trailing line break so an empty last line can render.
  const atEnd = composeHtmlToText(afterCaret.cloneContents()).replace(/\n$/, "") === "";
  if (!atEnd || (before && !before.endsWith("\n"))) {
    document.execCommand("insertLineBreak");
    return true;
  }

  afterCaret.deleteContents();
  const line = document.createElement("div");
  line.append(document.createElement("br"));
  if (before) {
    removeTrailingLineBreak(pre);
    pre.after(line);
  } else {
    pre.replaceWith(line);
  }
  placeCaretAtStart(line, selection);
  return true;
}

/**
 * The composer's fixed-width face, applied with `fontName` and removed by the
 * same shortcut again — WebKit's `fontName` implementation never toggles off
 * on its own, so the undo path is ours to provide.
 */
const fixedWidthFamily = "monospace";

function isFixedWidthMarked(element: Element): boolean {
  if (element instanceof HTMLFontElement) {
    const face = element.getAttribute("face");
    return face !== null && sanitizeCssDeclaration("font-family", face) === fixedWidthFamily;
  }
  return element instanceof HTMLElement
    && sanitizeCssDeclaration("font-family", element.style.fontFamily) === fixedWidthFamily;
}

function fixedWidthAnchorElement(editor: HTMLElement): Element | null {
  const node = window.getSelection()?.anchorNode;
  const element = node instanceof Element ? node : node?.parentElement;
  return element && editor.contains(element) ? element : null;
}

/** True when the selection's anchor sits in text explicitly marked fixed-width. */
export function selectionIsFixedWidth(editor: HTMLElement): boolean {
  let element = fixedWidthAnchorElement(editor);
  while (element && element !== editor) {
    if (isFixedWidthMarked(element)) return true;
    element = element.parentElement;
  }
  return false;
}

function stripFixedWidth(editor: HTMLElement): void {
  let element = fixedWidthAnchorElement(editor);
  while (element && element !== editor) {
    const parent = element.parentElement;
    if (isFixedWidthMarked(element)) {
      if (element instanceof HTMLFontElement) element.removeAttribute("face");
      else if (element instanceof HTMLElement) {
        element.style.removeProperty("font-family");
        if (element.getAttribute("style") === "") element.removeAttribute("style");
      }
      // A span that carried only the fixed-width family was structure we
      // added; unwrap it so repeated toggles don't nest empty spans.
      if (element instanceof HTMLSpanElement && !element.attributes.length) {
        element.replaceWith(...element.childNodes);
      }
    }
    element = parent;
  }
}

export function applyFormattingShortcut(
  editor: HTMLElement,
  shortcut: FormattingShortcut,
  // Callers ask in-app (FormattingPromptDialog): the desktop webview has no `window.prompt`.
  ask: (message: string, initial: string) => string | null = () => null,
): boolean {
  if (shortcut.listOnly && !selectionIsInList(editor)) return false;

  let value = shortcut.value ?? "";
  if (shortcut.prompt === "link") {
    const input = ask("Link URL", "https://")?.trim();
    if (!input) return true;
    value = /^(https?:\/\/|mailto:|tel:)/i.test(input) ? input : `https://${input}`;
  } else if (shortcut.prompt === "color") {
    const input = ask("Text color", "#2563eb")?.trim();
    if (!input) return true;
    value = input;
  }

  editor.focus();
  if (shortcut.command === "removeFormat") {
    document.execCommand("removeFormat");
    document.execCommand("unlink");
    return true;
  }
  if (shortcut.command === "fontName" && selectionIsFixedWidth(editor)) {
    stripFixedWidth(editor);
    return true;
  }
  // Like `fontName`, `formatBlock` never toggles off; the same shortcut turns
  // a code block back into ordinary text.
  const codeBlocks = shortcut.command === "formatBlock" && shortcut.value === "pre" ? selectedCodeBlocks(editor) : [];
  if (codeBlocks.length) {
    unwrapCodeBlocks(codeBlocks);
    return true;
  }
  document.execCommand(shortcut.command, false, value);
  return true;
}

export function plainTextToHtml(text: string): string {
  const container = document.createElement("div");
  text.split("\n").forEach((line, index) => {
    if (index) container.append(document.createElement("br"));
    container.append(document.createTextNode(line));
  });
  return container.innerHTML;
}

const replyAttributionLine = /^On .+ wrote:$/;

/**
 * Inline style ThreeStrands writes on a reply's citation so recipients that do
 * not style `<blockquote type="cite">` themselves still show a quote bar. It is
 * a fixed value set by the compose sanitizer, never copied from content.
 */
const CITATION_STYLE = "margin: 0px 0px 0px 0.8ex; border-left: 1px solid rgb(204, 204, 204); padding-left: 1ex;";

/** Inline style for a code block (`<pre>`) in compose HTML; see sanitizeComposeHtml. */
const CODE_BLOCK_STYLE = "margin: 8px 0px; padding: 8px 12px; border: 1px solid rgb(204, 204, 204); border-radius: 4px; font-family: monospace; white-space: pre-wrap;";

/** Inline style for a table (`<table>`) in compose HTML; see sanitizeComposeHtml. */
const TABLE_STYLE = "border-collapse: collapse; margin: 8px 0px;";

/** Inline style for a table cell (`<th>`/`<td>`) in compose HTML; see sanitizeComposeHtml. */
const CELL_STYLE = "border: 1px solid rgb(204, 204, 204); padding: 4px 8px; vertical-align: top;";

/** Table elements whose own styles sanitizeComposeHtml replaces with the fixed styles above. */
const TABLE_ELEMENT_TAGS = new Set(["TABLE", "THEAD", "TBODY", "TR", "TH", "TD"]);

function appendCitation(parent: Element, lines: string[]) {
  const quote = document.createElement("blockquote");
  quote.setAttribute("type", "cite");
  let continuesLine = false;
  for (let index = 0; index < lines.length;) {
    const line = lines[index];
    if (line === undefined) break;
    if (line.startsWith(">")) {
      const nested: string[] = [];
      while (index < lines.length) {
        const nestedLine = lines[index];
        if (nestedLine === undefined || !nestedLine.startsWith(">")) break;
        nested.push(nestedLine.replace(/^> ?/, ""));
        index++;
      }
      appendCitation(quote, nested);
      continuesLine = false;
      continue;
    }
    if (continuesLine) quote.append(document.createElement("br"));
    quote.append(document.createTextNode(line));
    index++;
    continuesLine = true;
  }
  parent.append(quote);
}

/**
 * Converts a native draft's text body to compose HTML. A reply body — an
 * "On … wrote:" attribution followed only by `>`-quoted lines — becomes a real
 * `<blockquote type="cite">` (nested for deeper `>` levels) so recipients'
 * mail clients, and ThreeStrands' own reader, recognize and fold the quoted
 * history. Any other text converts line for line.
 */
export function draftTextToComposeHtml(text: string): string {
  const lines = text.split("\n");
  const attribution = lines.findIndex((line) => replyAttributionLine.test(line));
  const quoted = attribution >= 0 ? lines.slice(attribution + 1) : [];
  if (!quoted.length || !quoted.every((line) => line.startsWith(">"))) return plainTextToHtml(text);
  const container = document.createElement("div");
  container.innerHTML = plainTextToHtml(lines.slice(0, attribution + 1).join("\n"));
  appendCitation(container, quoted.map((line) => line.replace(/^> ?/, "")));
  return container.innerHTML;
}

const TEXT_BLOCK_ELEMENTS = new Set(["BLOCKQUOTE", "DIV", "LI", "OL", "P", "PRE", "UL"]);

function isBlankTrailingNode(node: Node): boolean {
  return (node.nodeType === Node.TEXT_NODE && !(node as Text).data.trim())
    || (node instanceof Element && node.tagName === "BR");
}

/**
 * Splits compose HTML into the part the user writes and the quoted history a
 * reply starts with, so the composer can keep the history out of the editor
 * the user types in. Assistive and dictation software reads the focused
 * editor's entire text, which stalls on a long quoted thread.
 *
 * Only a body that ends with an "On … wrote:" attribution followed by a
 * `<blockquote type="cite">` splits; anything after the citation (an inline
 * answer) or a citation without its attribution leaves the body whole.
 */
export function splitReplyQuote(html: string): { authoredHtml: string; quotedHtml: string } | null {
  const template = document.createElement("template");
  template.innerHTML = html;
  const root = template.content;
  let citation = root.lastChild;
  while (citation && isBlankTrailingNode(citation)) citation = citation.previousSibling;
  if (!(citation instanceof Element) || citation.tagName !== "BLOCKQUOTE" || citation.getAttribute("type")?.toLowerCase() !== "cite") return null;

  // The attribution is either the inline run since the last line break, or
  // one block element when editing wrapped the line.
  let start: ChildNode | null = citation.previousSibling;
  if (start instanceof Element && TEXT_BLOCK_ELEMENTS.has(start.tagName)) {
    if (!replyAttributionLine.test(start.textContent?.trim() ?? "")) return null;
  } else {
    let attribution = "";
    let node: ChildNode | null = start;
    while (node && !(node instanceof Element && (node.tagName === "BR" || TEXT_BLOCK_ELEMENTS.has(node.tagName)))) {
      attribution = `${node.textContent ?? ""}${attribution}`;
      start = node;
      node = node.previousSibling;
    }
    if (!start || start === citation || !replyAttributionLine.test(attribution.trim())) return null;
  }

  const authored = document.createElement("div");
  const quoted = document.createElement("div");
  while (root.firstChild && root.firstChild !== start) authored.append(root.firstChild);
  while (root.firstChild) quoted.append(root.firstChild);
  while (authored.lastChild && isBlankTrailingNode(authored.lastChild)) authored.lastChild.remove();
  return { authoredHtml: authored.innerHTML, quotedHtml: quoted.innerHTML };
}

/**
 * Plain-text alternative for compose HTML. `innerText` cannot be used: the
 * editor is serialized from a detached clone, where engines fall back to
 * `textContent` and drop the line breaks that blocks and (in Chromium) `<br>`
 * render. Blocks and `<br>` break lines the way the editor shows them, and
 * each blockquote level prefixes its lines with "> ". A table becomes
 * Markdown pipe rows; callers whose tables are layout, not data (signature
 * text), pass `markdownTables: false` to keep the flat cell text instead.
 */
export function composeHtmlToText(root: Node, options: { markdownTables?: boolean } = {}): string {
  const markdownTables = options.markdownTables ?? true;
  let text = "";
  let pendingBreak = false;
  const emit = (value: string) => {
    if (pendingBreak && text && !text.endsWith("\n")) text += "\n";
    pendingBreak = false;
    text += value;
  };
  root.childNodes.forEach(function visit(node: Node) {
    if (node.nodeType === Node.TEXT_NODE) {
      const data = (node as Text).data;
      if (data) emit(data.replace(/\u00a0/g, " "));
      return;
    }
    if (!(node instanceof Element)) return;
    if (node.tagName === "BR") {
      emit("\n");
      return;
    }
    if (node.tagName === "TABLE" && markdownTables) {
      const lines: string[] = [];
      const rows = Array.from(node.querySelectorAll("tr")).filter((row) => row.closest("table") === node);
      rows.forEach((row, rowIndex) => {
        const cells = Array.from(row.querySelectorAll("th, td")).filter((cell) => cell.closest("tr") === row);
        lines.push(`| ${cells.map((cell) => composeHtmlToText(cell, options).replace(/\n+/g, " ").replace(/\|/g, "\\|")).join(" | ")} |`);
        if (rowIndex === 0 && cells.length && cells.every((cell) => cell.tagName === "TH")) {
          lines.push(`| ${cells.map(() => "---").join(" | ")} |`);
        }
      });
      pendingBreak = true;
      if (lines.length) emit(lines.join("\n"));
      pendingBreak = true;
      return;
    }
    if (node.tagName === "BLOCKQUOTE") {
      const inner = composeHtmlToText(node, options).replace(/\n+$/, "");
      pendingBreak = true;
      emit(inner.split("\n").map((line) => (line ? `> ${line}` : ">")).join("\n"));
      pendingBreak = true;
      return;
    }
    const block = TEXT_BLOCK_ELEMENTS.has(node.tagName);
    if (block) pendingBreak = true;
    node.childNodes.forEach(visit);
    if (block) pendingBreak = true;
  });
  return text;
}

/** Turns bare URLs/emails pasted into the composer into real <a> tags. */
/**
 * The link destination for pasted text that is exactly one URL or email
 * address (surrounding whitespace aside), or null when the text is anything
 * else. Pasting such text over a selection links the selection instead of
 * replacing it.
 */
export function pastedLinkHref(text: string): string | null {
  const candidate = text.trim();
  const match = candidate.match(new RegExp(`^${LINKIFY_PATTERN.source}$`, "i"));
  if (!match) return null;
  const { url } = trimTrailingPunctuation(candidate);
  return url ? linkHrefFor(url) : null;
}

export function linkifyPlainText(text: string): string {
  const container = document.createElement("div");
  text.split("\n").forEach((line, lineIndex) => {
    if (lineIndex) container.append(document.createElement("br"));
    let lastIndex = 0;
    for (const match of line.matchAll(LINKIFY_PATTERN)) {
      const index = match.index ?? 0;
      const { url, trailing } = trimTrailingPunctuation(match[0]);
      if (!url) continue;
      if (index > lastIndex) container.append(document.createTextNode(line.slice(lastIndex, index)));
      const anchor = document.createElement("a");
      anchor.setAttribute("href", linkHrefFor(url));
      anchor.textContent = url;
      container.append(anchor);
      lastIndex = index + match[0].length;
      if (trailing) container.append(document.createTextNode(trailing));
    }
    if (lastIndex < line.length) container.append(document.createTextNode(line.slice(lastIndex)));
  });
  return container.innerHTML;
}

const composeMarkdown = new Marked({
  gfm: true,
  breaks: true,
  tokenizer: {
    heading(src) {
      // A tab right after the opening hashes is tab-separated text (a pasted
      // table's first cell), not a heading. Vetoing the heading lets the
      // paragraph tokenizer keep the line literal, "#" included; returning
      // false would fall back to Marked's own heading tokenizer.
      if (/^ {0,3}#{1,6}\t/.test(src)) return undefined;
      return false;
    },
  },
  renderer: {
    heading({ tokens }) { return `<p><strong>${this.parser.parseInline(tokens)}</strong></p>\n`; },
    codespan({ text }) { return `<span style="font-family: monospace">${plainTextToHtml(text)}</span>`; },
    del({ tokens }) { return `<strike>${this.parser.parseInline(tokens)}</strike>`; },
    html({ raw }) { return plainTextToHtml(raw); },
    image({ raw }) { return plainTextToHtml(raw); },
    hr({ raw }) { return `<p>${plainTextToHtml(raw.trimEnd())}</p>\n`; },
    checkbox({ checked }) { return checked ? "[x] " : "[ ] "; },
  },
});

const markdownFormatting = new Set(["strong", "em", "del", "heading", "codespan"]);

export function pastedMarkdownToComposeHtml(text: string): string | null {
  const tokens = composeMarkdown.lexer(text);
  let detected = false;
  // The callback is synchronous; ignore the Promise array walkTokens may return.
  void composeMarkdown.walkTokens(tokens, (token) => {
    // A lone dash item, indented text, email quotes, and automatic links are
    // common in plain-text clipboard content.
    detected ||= markdownFormatting.has(token.type)
      || token.type === "table"
      || (token.type === "list" && token.items.length > 1)
      || (token.type === "code" && token.codeBlockStyle !== "indented")
      || (token.type === "link" && !token.autolink);
  });
  if (!detected) return null;
  const first = tokens[0];
  if (tokens.length === 1 && first?.type === "paragraph" && "tokens" in first && first.tokens) {
    return sanitizeComposeHtml(composeMarkdown.Parser.parseInline(first.tokens, composeMarkdown.defaults));
  }

  const fragment = document.createElement("template");
  fragment.innerHTML = composeMarkdown.parser(tokens);
  // Marked writes column alignment as an `align` attribute, which the compose
  // sanitizer does not allow. Carried as `text-align` instead, the sanitizer
  // keeps exactly that one declaration on cells (see sanitizeComposeHtml).
  fragment.content.querySelectorAll("th[align], td[align]").forEach((cell) => {
    const align = cell.getAttribute("align")?.trim().toLowerCase();
    cell.removeAttribute("align");
    if (align === "left" || align === "center" || align === "right") {
      (cell as HTMLElement).style.textAlign = align;
    }
  });
  fragment.innerHTML = sanitizeComposeHtml(fragment.innerHTML);
  // Marked pretty-prints blocks with newlines. Compose uses pre-wrap, so
  // those become extra lines on top of the spacing from the blocks themselves.
  // Remove the separators while retaining inline breaks and preformatted text.
  for (const parent of [fragment.content, ...fragment.content.querySelectorAll("blockquote, ol, ul, li, table, thead, tbody, tr")]) {
    for (const child of Array.from(parent.childNodes)) {
      if (child instanceof Text && child.data.includes("\n") && !child.data.trim()) child.remove();
    }
  }
  return fragment.innerHTML;
}

export function sanitizeComposeHtml(html: string): string {
  const clean = DOMPurify.sanitize(html, {
    ALLOWED_TAGS: ["a", "b", "blockquote", "br", "div", "em", "font", "i", "img", "li", "ol", "p", "pre", "span", "strike", "strong", "table", "tbody", "td", "th", "thead", "tr", "u", "ul"],
    ALLOWED_ATTR: ["alt", "color", "face", "href", "src", "start", "style", "type", "width"],
    ALLOW_DATA_ATTR: false,
    ALLOW_ARIA_ATTR: false,
  });
  const container = document.createElement("div");
  container.innerHTML = clean;
  container.querySelectorAll("[start]").forEach((element) => {
    if (element.tagName !== "OL" || !/^-?\d+$/.test(element.getAttribute("start") ?? "")) {
      element.removeAttribute("start");
    }
  });
  // Legacy <font face> is the older HTML spelling of font-family, and what
  // WebKit's `fontName` produces live. Normalize every face through the
  // shared CSS policy: valid families move to inline style (which the reader
  // already renders), invalid ones are dropped while the element's content
  // and other attributes survive.
  container.querySelectorAll("font[face]").forEach((font) => {
    const family = sanitizeCssDeclaration("font-family", font.getAttribute("face") ?? "");
    const span = document.createElement("span");
    if (family) span.style.fontFamily = family;
    for (const attribute of Array.from(font.attributes)) {
      if (attribute.name !== "face") span.setAttribute(attribute.name, attribute.value);
    }
    while (font.firstChild) span.append(font.firstChild);
    font.replaceWith(span);
  });
  const cellTextAlign = new Map<Element, string>();
  container.querySelectorAll<HTMLElement>("[style]").forEach((element) => {
    if (TABLE_ELEMENT_TAGS.has(element.tagName)) {
      // Table elements get fixed styles below. Of their incoming styles only
      // a cell's text alignment survives, and only exactly left, center or
      // right; every other declaration on a table element is dropped.
      const align = element.style.textAlign.trim().toLowerCase();
      if ((element.tagName === "TH" || element.tagName === "TD")
        && (align === "left" || align === "center" || align === "right")) {
        cellTextAlign.set(element, align);
      }
      element.removeAttribute("style");
      return;
    }
    const margin = element.style.marginLeft;
    const family = element.style.fontFamily;
    element.removeAttribute("style");
    if (/^\d+(\.\d+)?px$/.test(margin)) {
      element.style.marginLeft = `${Math.min(parseFloat(margin), 320)}px`;
    }
    // A font family cannot fetch resources, execute code, or escape the
    // compose surface; the shared policy grammar bounds what counts as one.
    const safeFamily = sanitizeCssDeclaration("font-family", family);
    if (safeFamily) element.style.fontFamily = safeFamily;
  });
  // `type` exists only to mark a reply citation. A citation gets ThreeStrands'
  // fixed quote-bar style in place of whatever style it carried.
  container.querySelectorAll<HTMLElement>("[type]").forEach((element) => {
    if (element.tagName !== "BLOCKQUOTE" || element.getAttribute("type")?.toLowerCase() !== "cite") {
      element.removeAttribute("type");
      return;
    }
    element.setAttribute("type", "cite");
    element.setAttribute("style", CITATION_STYLE);
  });
  // A code block gets ThreeStrands' fixed style so recipients see monospace,
  // kept spacing, and a frame, without colors that fight their theme.
  container.querySelectorAll<HTMLElement>("pre").forEach((pre) => pre.setAttribute("style", CODE_BLOCK_STYLE));
  // Tables get fixed frame and cell styles, like code blocks above, so
  // recipients see a grid that does not fight their theme. A cell keeps a
  // validated text alignment after the fixed cell style. Table elements
  // carry no other attributes: the global allowlist's width, href and src
  // are for other elements (images, links), not table structure.
  container.querySelectorAll("table, thead, tbody, tr, th, td").forEach((element) => {
    Array.from(element.attributes).forEach((attr) => {
      if (attr.name !== "style") element.removeAttribute(attr.name);
    });
  });
  container.querySelectorAll<HTMLElement>("table").forEach((table) => table.setAttribute("style", TABLE_STYLE));
  container.querySelectorAll<HTMLElement>("th, td").forEach((cell) => {
    const align = cellTextAlign.get(cell);
    cell.setAttribute("style", align ? `${CELL_STYLE} text-align: ${align};` : CELL_STYLE);
  });
  container.querySelectorAll<HTMLAnchorElement>("a").forEach((link) => {
    if (!/^(https?:\/\/|mailto:|tel:)/i.test(link.getAttribute("href") ?? "")) {
      link.removeAttribute("href");
    }
  });
  container.querySelectorAll<HTMLImageElement>("img").forEach((image) => {
    const source = image.getAttribute("src") ?? "";
    if (!/^data:image\/(?:avif|gif|jpe?g|png|webp);base64,[a-z0-9+/]+=*$/i.test(source)
        && !/^cid:[a-z0-9._@-]+$/i.test(source)) {
      image.remove();
      return;
    }
    const width = Number.parseInt(image.getAttribute("width") ?? "", 10);
    if (Number.isFinite(width)) image.setAttribute("width", String(Math.min(Math.max(width, 80), 2000)));
    else image.removeAttribute("width");
    image.removeAttribute("style");
    if (!image.getAttribute("alt")) image.setAttribute("alt", "Pasted image");
  });
  return container.innerHTML;
}

const HIDDEN_STYLE = /(?:^|;)\s*(?:display\s*:\s*none|visibility\s*:\s*hidden|mso-hide\s*:\s*all)\s*(?:!important\s*)?(?:;|$)/i;
const FORWARDED_LINE_BLOCKS = "address, article, aside, caption, center, dd, dl, dt, figcaption, figure, footer, h1, h2, h3, h4, h5, h6, header, main, nav, pre, section, table, tbody, tfoot, thead, tr";

function renameElement(element: Element, tagName: string): HTMLElement {
  const replacement = document.createElement(tagName);
  replacement.append(...Array.from(element.childNodes));
  element.replaceWith(replacement);
  return replacement;
}

/**
 * Turns a forward's preserved sender HTML into editable compose HTML. The
 * compose sanitizer drops inline styles, so content the sender hid from
 * readers, such as preview text, would otherwise appear in the editor and
 * send. It also unwraps tags outside its small set, which would run table
 * rows and headings together, so those become the blocks it keeps and the
 * reader's line breaks survive. Parsing happens in an inert template:
 * nothing loads or runs.
 */
export function forwardedComposeHtml(html: string): string {
  const template = document.createElement("template");
  template.innerHTML = html;
  const content = template.content;
  content.querySelectorAll("[hidden], [style]").forEach((element) => {
    if (element.hasAttribute("hidden") || HIDDEN_STYLE.test(element.getAttribute("style") ?? "")) element.remove();
  });
  content.querySelectorAll(FORWARDED_LINE_BLOCKS).forEach((element) => {
    const heading = /^H[1-6]$/.test(element.tagName);
    const block = renameElement(element, "div");
    if (!heading) return;
    const bold = document.createElement("b");
    bold.append(...Array.from(block.childNodes));
    block.append(bold);
  });
  content.querySelectorAll("td, th").forEach((cell) => {
    const next = cell.nextElementSibling;
    renameElement(cell, "span").after(next && /^T[DH]$/.test(next.tagName) ? " " : "");
  });
  return sanitizeComposeHtml(template.innerHTML);
}

/**
 * Turns tab-separated clipboard text into a table in compose HTML, with the
 * first line as the header row. Spreadsheet quoting (quoted cells holding
 * embedded newlines) is not supported: it fails the equal-tab-count or
 * blank-line rules below and falls through to the plain-text path. Cell text
 * is escaped and linkified like `linkifyPlainText`, with no Markdown parsing.
 */
export function tabSeparatedToComposeHtml(text: string): string | null {
  const normalized = text.replace(/\r\n/g, "\n");
  const lines = (normalized.endsWith("\n") ? normalized.slice(0, -1) : normalized).split("\n");
  if (lines.length < 2 || lines.some((line) => line === "")) return null;
  const tabCounts = lines.map((line) => line.split("\t").length - 1);
  if (tabCounts.some((count) => count === 0) || !tabCounts.every((count) => count === tabCounts[0])) return null;
  // A header row names every column. An empty header cell is far more often
  // tab-indented text or code than a table, so leave that as plain text.
  const header = lines[0];
  if (header === undefined || header.split("\t").some((cell) => !cell.trim())) return null;

  const table = document.createElement("table");
  const thead = document.createElement("thead");
  const tbody = document.createElement("tbody");
  lines.forEach((line, lineIndex) => {
    const row = document.createElement("tr");
    line.split("\t").forEach((cellText) => {
      const cell = document.createElement(lineIndex === 0 ? "th" : "td");
      cell.innerHTML = linkifyPlainText(cellText.trim());
      row.append(cell);
    });
    (lineIndex === 0 ? thead : tbody).append(row);
  });
  table.append(thead, tbody);
  const container = document.createElement("div");
  container.append(table);
  return sanitizeComposeHtml(container.innerHTML);
}

/**
 * Turns clipboard HTML holding a rendered table into compose HTML, keeping
 * the whole fragment (text, lists, and formatting around the table) through
 * `sanitizeComposeHtml`. Returns null when the HTML has no table, when a
 * table merges cells or nests another table (layout markup we cannot keep
 * faithfully), or when nothing but whitespace remains — the caller then
 * falls back to the plain-text paste paths. Parsing happens in an inert
 * template: nothing loads or runs.
 *
 * Pasted sender styling must not leak into the editor, so this strips what
 * `sanitizeComposeHtml` would otherwise keep — font families, left margins,
 * and `<font>` color/face — before sanitizing. The result carries only
 * ThreeStrands' fixed styles plus a cell's validated `text-align`. Images
 * are removed: pasted images arrive only through the file path.
 */
export function pastedHtmlToComposeHtml(html: string): string | null {
  const template = document.createElement("template");
  template.innerHTML = html;
  const content = template.content;
  const tables = Array.from(content.querySelectorAll("table"));
  if (!tables.length) return null;
  for (const table of tables) {
    if (table.querySelector("table")) return null;
    for (const cell of table.querySelectorAll("th, td")) {
      for (const attribute of ["colspan", "rowspan"]) {
        const value = cell.getAttribute(attribute);
        if (value !== null && Number.parseInt(value.trim(), 10) > 1) return null;
      }
    }
  }

  content.querySelectorAll("[hidden], [style]").forEach((element) => {
    if (element.hasAttribute("hidden") || HIDDEN_STYLE.test(element.getAttribute("style") ?? "")) element.remove();
  });
  content.querySelectorAll("script, style, head, meta, title, link, img").forEach((element) => element.remove());
  const comments: Comment[] = [];
  const commentWalker = document.createTreeWalker(content, NodeFilter.SHOW_COMMENT);
  for (let comment: Node | null = commentWalker.nextNode(); comment; comment = commentWalker.nextNode()) {
    comments.push(comment as Comment);
  }
  comments.forEach((comment) => comment.remove());

  // Unwrapping <font> drops its color/face styling; any color attribute left
  // on other elements goes too. Font families and left margins in inline
  // styles are removed here because the sanitizer would otherwise keep them.
  content.querySelectorAll("font").forEach((font) => font.replaceWith(...Array.from(font.childNodes)));
  content.querySelectorAll("[color]").forEach((element) => element.removeAttribute("color"));
  content.querySelectorAll<HTMLElement>("[style]").forEach((element) => {
    element.style.removeProperty("font-family");
    element.style.removeProperty("margin-left");
    if (!element.getAttribute("style")) element.removeAttribute("style");
  });
  // A cell's alignment arrives as an `align` attribute or a text-align style;
  // carry it as a text-align style the sanitizer validates, like the
  // Markdown table path in pastedMarkdownToComposeHtml.
  content.querySelectorAll("th[align], td[align]").forEach((cell) => {
    const align = cell.getAttribute("align")?.trim().toLowerCase();
    cell.removeAttribute("align");
    if (align === "left" || align === "center" || align === "right") {
      (cell as HTMLElement).style.textAlign = align;
    }
  });
  content.querySelectorAll("h1, h2, h3, h4, h5, h6").forEach((heading) => {
    const block = renameElement(heading, "p");
    const bold = document.createElement("strong");
    bold.append(...Array.from(block.childNodes));
    block.append(bold);
  });

  // Rendered HTML pretty-printing leaves newline-only text between blocks;
  // compose uses pre-wrap, so those would show as extra lines.
  for (const parent of [content, ...content.querySelectorAll("blockquote, ol, ul, li, table, thead, tbody, tr")]) {
    for (const child of Array.from(parent.childNodes)) {
      if (child instanceof Text && child.data.includes("\n") && !child.data.trim()) child.remove();
    }
  }
  // Whitespace in rendered HTML is not significant, but compose shows it:
  // collapse runs to single spaces everywhere except inside <pre>.
  const texts: Text[] = [];
  const textWalker = document.createTreeWalker(content, NodeFilter.SHOW_TEXT);
  for (let text: Node | null = textWalker.nextNode(); text; text = textWalker.nextNode()) texts.push(text as Text);
  for (const text of texts) {
    if (text.parentElement?.closest("pre")) continue;
    text.data = text.data.replace(/[ \t\r\n\f]+/g, " ");
  }
  // Indentation inside a cell or paragraph collapses to a space at its edges;
  // trim it so the editor shows no leading or trailing blank.
  content.querySelectorAll("th, td, p, li, div").forEach((block) => {
    const first = block.firstChild;
    if (first instanceof Text) first.data = first.data.replace(/^ +/, "");
    const last = block.lastChild;
    if (last instanceof Text) last.data = last.data.replace(/ +$/, "");
  });

  if (!content.querySelector("table") && !content.textContent?.trim()) return null;
  return sanitizeComposeHtml(template.innerHTML);
}

/**
 * Inserts an HTML string at a `Range`, then collapses the selection to just
 * after the inserted content. Used instead of `execCommand("insertHTML", …)`
 * when the range was captured before focus moved elsewhere (e.g. into a
 * modal) and then restored — some WebKit-based webviews normalize or drop a
 * programmatically restored selection on focus, so `execCommand` can insert
 * nothing even though the range object itself is still valid.
 */
export function insertHtmlAtRange(editor: HTMLElement, range: Range, html: string): void {
  const template = document.createElement("template");
  template.innerHTML = html;
  const fragment = template.content;
  const lastNode = fragment.lastChild;
  range.deleteContents();
  range.insertNode(fragment);
  const selection = window.getSelection();
  if (!selection) return;
  const after = document.createRange();
  if (lastNode && editor.contains(lastNode)) after.setStartAfter(lastNode);
  else after.selectNodeContents(editor);
  after.collapse(false);
  selection.removeAllRanges();
  selection.addRange(after);
}

/** Keeps the editor's leading spaces visible in email clients that collapse whitespace. */
function preserveComposeIndentation(root: HTMLElement): void {
  let atLineStart = true;
  root.childNodes.forEach(function visit(node: Node) {
    if (node instanceof Text) {
      if (!atLineStart) return;
      const indent = node.data.match(/^[ \u00a0]+/)?.[0];
      if (indent?.includes(" ")) node.data = "\u00a0".repeat(indent.length) + node.data.slice(indent.length);
      atLineStart = node.length === (indent?.length ?? 0);
      return;
    }
    if (!(node instanceof Element)) return;
    const block = TEXT_BLOCK_ELEMENTS.has(node.tagName);
    if (block || node.tagName === "BR") atLineStart = true;
    if (node.tagName === "IMG") atLineStart = false;
    // Code blocks already preserve their whitespace when sent.
    if (node.tagName !== "PRE") node.childNodes.forEach(visit);
    if (block) atLineStart = true;
  });
}

/**
 * Removes compose-only image controls and returns the draft's HTML and plain
 * text. Both come from a single clone: the body includes the quoted thread,
 * so every extra copy adds autosave cost proportional to the whole thread.
 *
 * A reply's separately edited quoted history (see `splitReplyQuote`) joins
 * the authored text after a blank line, the shape a native reply starts with.
 */
export function serializeComposeBody(editor: HTMLElement, quoted?: HTMLElement | null, onAuthoredBoundary?: (body: { html: string; text: string }) => void): { html: string; text: string } {
  const clone = editor.cloneNode(true) as HTMLElement;
  // The caret anchor is a line box for WebKit, not part of the message. Strip
  // it before the sanitizer, which would otherwise keep the break and drop
  // only its attribute.
  stripCaretAnchors(clone);
  const hasQuote = quoted && (quoted.textContent?.trim() || quoted.querySelector("img"));
  if (hasQuote) while (clone.lastChild && isBlankTrailingNode(clone.lastChild)) clone.lastChild.remove();
  preserveComposeIndentation(clone);
  if (onAuthoredBoundary) {
    stripComposeImageControls(clone);
    onAuthoredBoundary({ html: sanitizeComposeHtml(clone.innerHTML), text: composeHtmlToText(clone) });
  }
  if (hasQuote) clone.append(document.createElement("br"), document.createElement("br"), ...Array.from(quoted.cloneNode(true).childNodes));
  stripComposeImageControls(clone);
  return { html: sanitizeComposeHtml(clone.innerHTML), text: composeHtmlToText(clone) };
}

function stripCaretAnchors(root: ParentNode) {
  root.querySelectorAll("br[data-caret-anchor]").forEach((anchor) => anchor.remove());
}

function stripComposeImageControls(root: HTMLElement): void {
  root.querySelectorAll<HTMLElement>("[data-compose-image]").forEach((wrapper) => {
    const image = wrapper.querySelector("img");
    const composeSource = image?.dataset.composeSource;
    if (image && composeSource) image.setAttribute("src", composeSource);
    if (image) wrapper.replaceWith(image);
    else wrapper.remove();
  });
}

/** Removes compose-only image controls before a draft is saved or sent. */
export function serializeComposeHtml(editor: HTMLElement): string {
  return serializeComposeBody(editor).html;
}
