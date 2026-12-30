/**
 * Quoted-history folding: finds where a reply's current content ends and the
 * quoted thread begins, using provider-neutral evidence only.
 *
 * Detection works on logical lines rather than individual DOM text nodes.
 * Sender markup and ThreeStrands' own linkification routinely split one
 * visible line ("On …, A. Sender <a@b.example> wrote:") across several text
 * nodes and inline elements, so the HTML is first flattened into lines the way
 * a reader sees them — block elements and <br> break lines, inline elements do
 * not — while every line keeps a map back to its DOM position for the cut.
 *
 * This is visual normalization, not a security decision: callers pass HTML
 * the security stages already sanitized, and the full message stays available
 * when the reader expands the folded part.
 */
import { blockedSrcAttr, EMAIL_QUOTE_FOLDING_LIMITS as LIMITS } from "./emailRenderingPolicy";
import { isEmailAddress, parseAddress } from "./emailAddress";
import { parseComputedColor } from "./emailTextColors";

export type QuotedHistoryBoundary =
  | { node: Element; kind: "element" }
  | { node: Text; kind: "text"; offset: number };

/** Evidence weights; see docs/email-rendering-policy.md. */
const SCORE = {
  separatorMarker: 3,
  completeHeaderCluster: 3,
  headerCluster: 2,
  precedingRule: 1,
  quotedRegion: 2,
  quotedLineRun: 3,
  pairedEvidence: 2,
  currentContent: 1,
} as const;

const quotedHistoryMarker = /(?:^|\n)\s*(?:(?:[-—_]{2,})\s*)?(?:original message|forwarded message|begin forwarded message):?(?:\s*(?:[-—_]{2,}))?\s*(?:\n|$)/i;
const wroteMarker = new RegExp(String.raw`(?:^|\n)\s*On\s+[^\n]{1,${LIMITS.maxAttributionLength}}\s+wrote:\s*(?:\n|$)`, "i");
const headerField = /^(from|sent|date|to|cc|bcc|subject)\s*:/i;
// The lookbehind keeps a long token with no "@" linear; see LINKIFY_PATTERN.
const emailOrTimestamp = /(?:(?<![\w.+-])[\w.+-]+@[\w.-]+\.[a-z]{2,}|\b\d{1,2}:\d{2}\b|\b\d{4}[-/]\d{1,2}[-/]\d{1,2}\b)/i;
const separatorLine = /^\s*[-—_=]{2,}\s*$/;
const quoteLine = /^\s*>/;

/**
 * Mail clients sometimes hard-wrap the "On <date>, <name> <email> wrote:"
 * line — most often when a long display name or address pushes "wrote:"
 * past the wrap column — landing "wrote:" (optionally with the address) on
 * its own line. These patterns recognize an opener ending mid-phrase and that
 * continuation so the pair can still be treated as one boundary, regardless
 * of which client produced the wrap.
 */
const wroteOpenerLine = new RegExp(String.raw`(?:^|\n)\s*On\s+\S[^\n]{0,${LIMITS.maxAttributionLength - 1}}$`, "i");
const wroteContinuationLine = /^\s*(?:<[^<>\s]+@[^<>\s]+>\s*)?wrote:\s*$/i;

/** Elements that start a new visible line; everything else flows inline. */
const LINE_BREAKING_ELEMENTS = new Set([
  "ADDRESS", "ARTICLE", "ASIDE", "BLOCKQUOTE", "CAPTION", "CENTER", "DD", "DIV", "DL", "DT",
  "FIGCAPTION", "FIGURE", "FOOTER", "H1", "H2", "H3", "H4", "H5", "H6", "HEADER", "HR", "LI",
  "MAIN", "NAV", "OL", "P", "PRE", "SECTION", "TABLE", "TBODY", "TD", "TFOOT", "TH", "THEAD",
  "TR", "UL",
]);

type FlatText = {
  text: string;
  segments: Array<{ node: Text; start: number }>;
  spans: Map<Element, { start: number; end: number }>;
};

type Line = { text: string; start: number; end: number; blank: boolean };

type Evidence = {
  line: number;
  lineStart: number;
  offset: number;
  base: number;
  boundary: QuotedHistoryBoundary | null;
};

type Region = { start: number; end: number; base: number; boundary: QuotedHistoryBoundary | null };

/**
 * Flattens the DOM into reader-visible lines. Source-formatting whitespace
 * (newlines and indentation between blocks) is dropped or turned into spaces
 * without changing offsets inside a text node, so every flat offset still
 * maps to a DOM position. Preformatted text keeps its own line breaks.
 */
function flatten(container: Element): FlatText {
  let text = "";
  const segments: FlatText["segments"] = [];
  const spans: FlatText["spans"] = new Map();
  const breakLine = () => {
    if (text && !text.endsWith("\n")) text += "\n";
  };
  const visit = (node: Node, preformatted: boolean) => {
    if (node.nodeType === Node.TEXT_NODE) {
      const data = (node as Text).data;
      if (!preformatted && /^[ \t\r\n]*$/.test(data) && (!text || text.endsWith("\n"))) return;
      segments.push({ node: node as Text, start: text.length });
      text += preformatted ? data.replace(/\r/g, " ") : data.replace(/[\r\n\t]/g, " ");
      return;
    }
    if (!(node instanceof Element)) return;
    // Hidden preview text and empty quote scaffolding are not reader-visible
    // evidence. Keep their markup intact; exclude only their detection text.
    if (node.hasAttribute("hidden")) return;
    if (node.tagName === "BR") {
      text += "\n";
      return;
    }
    const breaks = LINE_BREAKING_ELEMENTS.has(node.tagName);
    if (breaks) breakLine();
    const start = text.length;
    const pre = preformatted || node.tagName === "PRE"
      || /^pre/i.test((node as HTMLElement).style?.whiteSpace ?? "");
    node.childNodes.forEach((child) => visit(child, pre));
    spans.set(node, { start, end: text.length });
    if (breaks) breakLine();
  };
  container.childNodes.forEach((child) => visit(child, false));
  return { text, segments, spans };
}

function splitLines(text: string): Line[] {
  const lines: Line[] = [];
  let start = 0;
  for (const part of text.split("\n")) {
    lines.push({ text: part, start, end: start + part.length, blank: !part.trim() });
    start += part.length + 1;
  }
  return lines;
}

function containsImage(node: Node): boolean {
  return node instanceof Element && (node.tagName === "IMG" || node.querySelector("img") !== null);
}

/**
 * The DOM position where the line at `offset` begins. When that line starts
 * an element (or a chain of them) the cut moves before the outermost such
 * element, so the visible copy does not end in empty clones of the quoted
 * wrappers — for example an empty blockquote border.
 */
function boundaryAt(flat: FlatText, container: Element, offset: number): QuotedHistoryBoundary | null {
  const segment = flat.segments.find(({ node, start }) => start + node.data.length > offset);
  if (!segment) return null;
  const textOffset = Math.max(0, offset - segment.start);
  if (textOffset > 0) return { kind: "text", node: segment.node, offset: textOffset };

  let node: Node = segment.node;
  let hoisted: Element | null = null;
  while (node.parentElement && node.parentElement !== container) {
    const parent: Element = node.parentElement;
    if (flat.spans.get(parent)?.start !== segment.start) break;
    let sibling = node.previousSibling;
    while (sibling && !containsImage(sibling)) sibling = sibling.previousSibling;
    if (sibling) break;
    hoisted = parent;
    node = parent;
  }
  return hoisted ? { kind: "element", node: hoisted } : { kind: "text", node: segment.node, offset: 0 };
}

function isAttributionLine(lines: Line[], index: number): boolean {
  const line = lines[index]?.text ?? "";
  if (quotedHistoryMarker.test(line) || wroteMarker.test(line)) return true;
  if (!wroteOpenerLine.test(line) || /wrote:/i.test(line)) return false;
  let joinedLength = line.trim().length;
  let seen = 0;
  for (let next = index + 1; next < lines.length && seen < LIMITS.wrappedAttributionLookaheadLines; next++) {
    const nextLine = lines[next];
    if (!nextLine || nextLine.blank) return false;
    seen++;
    joinedLength += 1 + nextLine.text.trim().length;
    if (wroteContinuationLine.test(nextLine.text)) return joinedLength <= LIMITS.maxAttributionLength;
  }
  return false;
}

/** A marker, header, quote prefix, or invisible spacer is not quoted prose. */
function hasMeaningfulQuoteContent(lines: Line[], start = 0): boolean {
  return lines.some((line, index) => index >= start
    && !isAttributionLine(lines, index)
    && !wroteContinuationLine.test(line.text)
    && !headerField.test(line.text.trim())
    && lineWords(line.text).length > 0);
}

/**
 * An extension may remove a whole block, but cannot open a new partial wrapper
 * or cut inside table/flex layout. Shared ordinary message wrappers can keep
 * the original quote cut; unfamiliar wrappers stay intact conservatively,
 * including layouts supplied through class-based sender stylesheets.
 */
function preservesExtensionLayout(boundary: QuotedHistoryBoundary, original: QuotedHistoryBoundary, container: Element): boolean {
  for (let parent = boundary.node.parentElement; parent && parent !== container; parent = parent.parentElement) {
    if (/^(?:TABLE|THEAD|TBODY|TFOOT|TR|TD|TH|CAPTION|COLGROUP)$/.test(parent.tagName)
      || /^(?:inline-)?(?:flex|grid|table)(?:-|$)/.test((parent as HTMLElement).style.display)
      || !parent.contains(original.node)) return false;
  }
  return true;
}

/** Base score for a From/Sent/To/Subject cluster starting at `index`, or 0. */
function headerClusterScore(lines: Line[], index: number): number {
  const firstLine = lines[index];
  if (!firstLine || firstLine.blank || !headerField.test(firstLine.text.trim())) return 0;
  const block: string[] = [];
  for (let next = index; next < lines.length && block.length < LIMITS.maxHeaderClusterLines; next++) {
    const nextLine = lines[next];
    if (!nextLine || nextLine.blank) break;
    block.push(nextLine.text.trim());
  }
  const fields = new Set(block.map((line) => line.match(headerField)?.[1]?.toLowerCase()).filter((field): field is string => field !== undefined));
  if (!fields.has("from") || fields.size < LIMITS.minHeaderClusterFields || !emailOrTimestamp.test(block.join(" "))) return 0;
  const complete = fields.size >= LIMITS.completeHeaderClusterFields && (fields.has("sent") || fields.has("date"));
  return complete ? SCORE.completeHeaderCluster : SCORE.headerCluster;
}

/** A top-only inline border on the header wrapper can serve as its divider. */
function hasHeaderDivider(boundary: QuotedHistoryBoundary | null): boolean {
  if (boundary?.kind !== "element" || !(boundary.node instanceof HTMLElement)
    || !["DIV", "P", "SECTION"].includes(boundary.node.tagName)) return false;
  const { style } = boundary.node;
  const drawsBorder = (value: string) => value !== "" && value !== "none" && value !== "hidden";
  return drawsBorder(style.borderTopStyle) && Number.parseFloat(style.borderTopWidth) !== 0
    && style.borderTopColor !== "transparent" && parseComputedColor(style.borderTopColor)?.a !== 0
    && ![style.borderLeftStyle, style.borderRightStyle, style.borderBottomStyle].some(drawsBorder);
}

function hasMeaningfulFollowingContent(element: Element, container: Element): boolean {
  let current: Element = element;
  while (current.parentElement && current.parentElement !== container) {
    if (Array.from(current.parentElement.children).slice(Array.from(current.parentElement.children).indexOf(current) + 1)
      .some((sibling) => Boolean(sibling.textContent?.trim()) || sibling.querySelector("img"))) return true;
    current = current.parentElement;
  }
  if (current.parentElement === container) {
    return Array.from(container.children).slice(Array.from(container.children).indexOf(current) + 1)
      .some((sibling) => Boolean(sibling.textContent?.trim()) || sibling.querySelector("img"));
  }
  return false;
}

/**
 * Start line of a trailing `>`-quoted region: at least `minQuoteRunLines`
 * quoted lines with nothing but blank lines between them and the end of the
 * message. Quoted lines followed by unquoted text (an inline reply) never
 * count, so the reader's interleaved answers stay visible.
 */
function trailingQuoteRunStart(lines: Line[]): number {
  let start = -1;
  let quoted = 0;
  for (let index = lines.length - 1; index >= 0; index--) {
    const line = lines[index];
    if (!line) continue;
    if (line.blank) continue;
    if (!quoteLine.test(line.text)) break;
    start = index;
    quoted++;
  }
  return quoted >= LIMITS.minQuoteRunLines ? start : -1;
}

/**
 * Text already seen earlier in the thread, as 4-word shingles. Repeated text
 * is corroborating evidence only: it extends a structural fold upward over a
 * repeated signature or confirms a lone citation. Repetition by itself is
 * ambiguous: reports and notifications routinely share current footers.
 */
export type PriorThreadText = {
  has(shingle: string): boolean;
  containsWords(words: readonly string[]): boolean;
};

/** Every earlier message's shingles, so position k sees only messages before k. */
export type ThreadTextIndex = { before(position: number): PriorThreadText };

export const EMPTY_PRIOR_THREAD_TEXT: PriorThreadText = {
  has: () => false,
  containsWords: () => false,
};

export type IndexedMessageText = {
  normalized: string;
  shingles: readonly string[];
};

const EMPTY_INDEXED_MESSAGE_TEXT: IndexedMessageText = {
  normalized: "",
  shingles: [],
};

const quoteWord = /[\p{L}\p{N}]+/gu;

/** Normalized words of one line: quote markers, case and punctuation are ignored. */
function lineWords(line: string): string[] {
  return line.replace(/^(?:\s*>)+/, "").toLowerCase().match(quoteWord) ?? [];
}

function shingleAt(words: readonly string[], start: number): string {
  return words.slice(start, start + LIMITS.shingleWords).join(" ");
}

/** Normalizes one plain-text message body into searchable text and shingles. */
export function tokenizeMessageText(text: string): IndexedMessageText {
  if (!text) return EMPTY_INDEXED_MESSAGE_TEXT;
  const words = text.split(/\r?\n/).flatMap(lineWords);
  if (words.length === 0) return EMPTY_INDEXED_MESSAGE_TEXT;
  const shingles: string[] = [];
  for (let start = 0; start + LIMITS.shingleWords <= words.length; start++) {
    shingles.push(shingleAt(words, start));
  }
  return { normalized: ` ${words.join(" ")} `, shingles };
}

/** Builds a thread text index from pre-tokenized messages, oldest first. */
export function buildThreadTextIndexFromEntries(entries: readonly IndexedMessageText[]): ThreadTextIndex {
  const firstSeen = new Map<string, number>();
  const normalized = entries.map((entry, position) => {
    for (const shingle of entry.shingles) {
      if (!firstSeen.has(shingle)) firstSeen.set(shingle, position);
    }
    return entry.normalized;
  });
  let firstNonEmpty = normalized.length;
  for (let index = 0; index < normalized.length; index++) {
    if (normalized[index]) {
      firstNonEmpty = index;
      break;
    }
  }
  const before = (position: number): PriorThreadText => {
    if (position <= 0 || firstNonEmpty >= position) return EMPTY_PRIOR_THREAD_TEXT;
    return {
      has: (shingle) => (firstSeen.get(shingle) ?? Infinity) < position,
      containsWords: (words) => {
        if ((firstSeen.get(shingleAt(words, 0)) ?? Infinity) >= position) return false;
        const sequence = ` ${words.join(" ")} `;
        for (let index = 0; index < position && index < normalized.length; index++) {
          const entry = normalized[index];
          if (entry !== undefined && entry.includes(sequence)) return true;
        }
        return false;
      },
    };
  };
  return { before };
}

/** Indexes each message's text in thread order; texts are plain text, oldest first. */
export function buildThreadTextIndex(texts: readonly string[]): ThreadTextIndex {
  return buildThreadTextIndexFromEntries(texts.map(tokenizeMessageText));
}

type RepeatedLine = { kind: "neutral" | "seen" | "new"; matched: number };

/**
 * Classifies each line against earlier thread text. Shingles run across line
 * breaks, so a short line ("Jody") or a rewrapped quote still matches. A line
 * with no words is neutral; otherwise it is seen when matched shingles cover
 * at least `minSeenLineCoverage` of its words.
 */
function classifyRepeatedLines(lines: readonly string[], prior: PriorThreadText): RepeatedLine[] {
  const words: Array<{ word: string; line: number }> = [];
  lines.forEach((line, index) => lineWords(line).forEach((word) => words.push({ word, line: index })));
  const plain = words.map(({ word }) => word);
  const covered = new Array<boolean>(words.length).fill(false);
  const matched = new Array<number>(lines.length).fill(0);
  for (let start = 0; start + LIMITS.shingleWords <= words.length; start++) {
    if (!prior.has(shingleAt(plain, start))) continue;
    const word = words[start];
    if (!word) continue;
    matched[word.line] = (matched[word.line] ?? 0) + 1;
    covered.fill(true, start, start + LIMITS.shingleWords);
  }
  const totals = new Array<number>(lines.length).fill(0);
  const coveredCounts = new Array<number>(lines.length).fill(0);
  words.forEach(({ line }, index) => {
    totals[line] = (totals[line] ?? 0) + 1;
    if (covered[index]) coveredCounts[line] = (coveredCounts[line] ?? 0) + 1;
  });
  return lines.map((_, index) => {
    const total = totals[index] ?? 0;
    const coveredCount = coveredCounts[index] ?? 0;
    const matchedCount = matched[index] ?? 0;
    return {
      kind: total === 0 ? "neutral"
        : coveredCount / total >= LIMITS.minSeenLineCoverage ? "seen" : "new",
      matched: matchedCount,
    };
  });
}

/** The contiguous run of seen or wordless lines ending just above `end`. */
function repeatedRunAbove(lines: readonly RepeatedLine[], end: number): { top: number; matched: number } {
  let top = end;
  let matched = 0;
  for (let index = end - 1; index >= 0; index--) {
    const line = lines[index];
    if (!line || line.kind === "new") break;
    top = index;
    matched += line.matched;
  }
  return { top, matched };
}

/** A whole block beside the quote, with no intervening content to pull into the fold. */
function precedingBlock(flat: FlatText, boundary: QuotedHistoryBoundary): { node: Element; words: string[] } | null {
  if (boundary.kind !== "element") return null;
  for (let node = boundary.node.previousSibling; node; node = node.previousSibling) {
    if (!(node instanceof Element)) {
      if (node.textContent?.trim()) return null;
      continue;
    }
    if (node.matches("hr, blockquote, cite") || node.querySelector("hr, blockquote, cite")) return null;
    const span = flat.spans.get(node);
    const text = span ? flat.text.slice(span.start, span.end) : "";
    const imageSelector = `img, [${blockedSrcAttr}]`;
    if (!text.trim() && !node.matches(imageSelector) && !node.querySelector(imageSelector)) continue;
    if (!span || !LINE_BREAKING_ELEMENTS.has(node.tagName) || !flat.text.slice(0, span.start).trim()) return null;
    const words = lineWords(text);
    // Opening spacers can belong to the block. An image leading the text has
    // no matching text evidence of its own and can be current message content.
    const firstText = flat.segments.find(({ start, node: segment }) =>
      start >= span.start && start < span.end && node.contains(segment) && segment.data.trim());
    if (!firstText || words.length < LIMITS.shingleWords + LIMITS.minCorroboratingShingles - 1) return null;
    const prefix = document.createRange();
    prefix.setStart(node, 0);
    prefix.setEndBefore(firstText.node);
    if (prefix.cloneContents().querySelector(imageSelector)) return null;
    return { node, words };
  }
  return null;
}

/** An exact copy at the end of a structurally attributed earlier reply. */
function matchesQuotedSignature(
  words: string[],
  flat: FlatText,
  lines: Line[],
  attributions: Evidence[],
  quoteOffset: number,
  senderEmail: string,
): boolean {
  const email = senderEmail.trim().toLowerCase();
  if (!isEmailAddress(email)) return false;
  const blockquoteEnds = new Map<number, number>();
  for (const [element, span] of flat.spans) {
    if (element.tagName === "BLOCKQUOTE") {
      const inside = blockquoteEnds.get(span.start) ?? Infinity;
      blockquoteEnds.set(span.start, Math.min(inside, span.end));
    }
  }
  const signature = ` ${words.join(" ")}`;
  return attributions.some((attribution, index) => {
    if (attribution.offset < quoteOffset) return false;
    const line = lines[attribution.line]?.text.trim() ?? "";
    let first = attribution.line + 1;
    let end = attributions[index + 1]?.offset ?? flat.text.length;
    if (/^from\s*:/i.test(line) && attribution.base >= SCORE.completeHeaderCluster) {
      if (parseAddress(line.replace(/^from\s*:/i, "")).email.toLowerCase() !== email) return false;
      while (first < lines.length && headerField.test(lines[first]?.text.trim() ?? "")) first++;
    } else {
      if (!wroteMarker.test(line) || line.match(/<([^<>]+)>\s+wrote:$/i)?.[1]?.toLowerCase() !== email) return false;
      while (lines[first]?.blank) first++;
      const firstLine = lines[first];
      if (!firstLine) return false;
      const quoteEnd = blockquoteEnds.get(attribution.lineStart) ?? blockquoteEnds.get(firstLine.start);
      if (quoteEnd === undefined) return false;
      end = Math.min(end, quoteEnd);
    }
    const start = lines[first]?.start ?? end;
    return start < end && lineWords(flat.text.slice(start, end)).join(" ").endsWith(signature);
  });
}

/** Marks where the folded part begins so the reader can position the fold toggle. */
export const QUOTED_HISTORY_FOLD_ATTRIBUTE = "data-quoted-history-fold";

type Fold = { boundary: QuotedHistoryBoundary; visible: string };

/**
 * The two renderings of a reply with quoted history: `visible` is the HTML
 * before the quoted section and `expanded` is the full HTML. Both end the
 * visible part with the same fold marker, so the toggle the reader clicks
 * sits at the same place whether the quoted section is shown or hidden.
 */
export type QuotedHistoryFold = { visible: string; expanded: string };

/**
 * Returns the message HTML before a mail client's quoted-reply section.
 * The full sanitized HTML remains available to reveal after the reader asks
 * for it; only this shorter copy is placed in the iframe initially.
 */
export function collapseQuotedHistoryHtml(html: string, prior?: PriorThreadText): string | null {
  const container = document.createElement("div");
  container.innerHTML = html;
  return findQuotedHistoryFold(container, prior)?.visible ?? null;
}

/** Like collapseQuotedHistoryHtml, plus the full HTML with a fold marker at the boundary. */
export function foldQuotedHistoryHtml(html: string, prior?: PriorThreadText, senderEmail?: string): QuotedHistoryFold | null {
  const container = document.createElement("div");
  container.innerHTML = html;
  container.querySelectorAll(`[${QUOTED_HISTORY_FOLD_ATTRIBUTE}]`).forEach((node) => node.removeAttribute(QUOTED_HISTORY_FOLD_ATTRIBUTE));
  const fold = findQuotedHistoryFold(container, prior, senderEmail);
  if (!fold) return null;

  const createMarker = () => {
    const marker = document.createElement("span");
    marker.setAttribute(QUOTED_HISTORY_FOLD_ATTRIBUTE, "");
    marker.setAttribute("aria-hidden", "true");
    return marker;
  };
  const visible = document.createElement("div");
  visible.innerHTML = fold.visible;
  visible.append(createMarker());

  const { boundary } = fold;
  const marker = createMarker();
  if (boundary.kind === "element") boundary.node.before(marker);
  else if (boundary.offset > 0) boundary.node.splitText(boundary.offset).before(marker);
  else boundary.node.before(marker);
  return { visible: visible.innerHTML, expanded: container.innerHTML };
}

function findQuotedHistoryFold(container: Element, prior?: PriorThreadText, senderEmail?: string): Fold | null {
  const flat = flatten(container);
  const lines = splitLines(flat.text);
  const rules = Array.from(container.querySelectorAll("hr"))
    .map((rule) => ({ rule, start: flat.spans.get(rule)?.start ?? -1 }));

  const attributions: Evidence[] = [];
  for (let index = 0; index < lines.length; index++) {
    const currentLine = lines[index];
    if (!currentLine || currentLine.blank) continue;
    const lineStart = currentLine.start;
    if (isAttributionLine(lines, index) && hasMeaningfulQuoteContent(lines, index + 1)) {
      attributions.push({ line: index, lineStart, offset: lineStart, base: SCORE.separatorMarker, boundary: boundaryAt(flat, container, lineStart) });
      continue;
    }
    const headerScore = headerClusterScore(lines, index);
    if (!headerScore || !hasMeaningfulQuoteContent(lines, index + 1)) continue;
    let previous = index - 1;
    while (previous >= 0 && lines[previous]?.blank) previous--;
    const previousLine = previous >= 0 ? lines[previous] : undefined;
    const afterPrevious = previousLine?.end ?? -1;
    const rule = rules.find(({ start }) => start > afterPrevious && start <= lineStart);
    const separator = previousLine && separatorLine.test(previousLine.text) ? previousLine : null;
    const evidence: Evidence = { line: index, lineStart, offset: lineStart, base: headerScore, boundary: boundaryAt(flat, container, lineStart) };
    if (separator) {
      Object.assign(evidence, { offset: separator.start, base: headerScore + SCORE.precedingRule, boundary: boundaryAt(flat, container, separator.start) });
    } else if (rule) {
      Object.assign(evidence, { offset: rule.start, base: headerScore + SCORE.precedingRule, boundary: { kind: "element", node: rule.rule } });
    } else if (hasHeaderDivider(evidence.boundary)) {
      evidence.base += SCORE.precedingRule;
    }
    attributions.push(evidence);
    while (index + 1 < lines.length && headerField.test(lines[index + 1]?.text.trim() ?? "")) index++;
  }

  const regions: Region[] = Array.from(container.querySelectorAll("blockquote, cite"))
    .filter((node) => !hasMeaningfulFollowingContent(node, container))
    .map((node): Region => ({ ...(flat.spans.get(node) ?? { start: 0, end: 0 }), base: SCORE.quotedRegion, boundary: { kind: "element", node } }))
    .filter(({ start, end }) => hasMeaningfulQuoteContent(splitLines(flat.text.slice(start, end))));
  const quoteRun = trailingQuoteRunStart(lines);
  const quoteRunLine = quoteRun >= 0 ? lines[quoteRun] : undefined;
  if (quoteRunLine && hasMeaningfulQuoteContent(lines, quoteRun)) {
    regions.push({ start: quoteRunLine.start, end: flat.text.length, base: SCORE.quotedLineRun, boundary: boundaryAt(flat, container, quoteRunLine.start) });
  }

  const opensRegion = (attribution: Evidence, region: Region) => region.start <= attribution.lineStart
    && attribution.lineStart < region.end
    && !lines.some((line) => !line.blank && line.start >= region.start && line.start < attribution.lineStart);

  const candidates = [
    ...attributions.map((attribution) => ({
      offset: attribution.offset,
      boundary: attribution.boundary,
      score: attribution.base + (regions.some((region) => region.start >= attribution.lineStart || opensRegion(attribution, region))
        ? SCORE.pairedEvidence : 0),
    })),
    ...regions.map((region) => ({
      offset: region.start,
      boundary: region.boundary,
      score: region.base + (attributions.some((attribution) => opensRegion(attribution, region)) ? SCORE.pairedEvidence : 0),
    })),
  ].sort((left, right) => left.offset - right.offset);

  const visibleBefore = (boundary: QuotedHistoryBoundary | null): Fold | null => {
    if (!boundary) return null;
    const range = document.createRange();
    range.setStart(container, 0);
    if (boundary.kind === "text") range.setEnd(boundary.node, boundary.offset);
    else range.setEndBefore(boundary.node);

    const visibleContainer = document.createElement("div");
    visibleContainer.append(range.cloneContents());
    const hasVisibleContent = Boolean(visibleContainer.textContent?.trim())
      || visibleContainer.querySelector("img") !== null;
    return hasVisibleContent ? { boundary, visible: visibleContainer.innerHTML } : null;
  };
  const lineAt = (offset: number) => {
    let index = 0;
    while (index + 1 < lines.length && (lines[index + 1]?.start ?? Infinity) <= offset) index++;
    return index;
  };

  let structural: { line: number; offset: number; fold: Fold } | null = null;
  for (const candidate of candidates) {
    if (candidate.score + SCORE.currentContent < LIMITS.foldScoreThreshold) continue;
    const fold = visibleBefore(candidate.boundary);
    if (fold !== null) {
      structural = { line: lineAt(candidate.offset), offset: candidate.offset, fold };
      break;
    }
  }
  // This visual extension is only used by the reader. Security callers
  // still inspect links in the current message above the original quote.
  if (structural && senderEmail !== undefined) {
    const block = precedingBlock(flat, structural.fold.boundary);
    if (block && (prior?.containsWords(block.words)
      || matchesQuotedSignature(block.words, flat, lines, attributions, structural.offset, senderEmail))) {
      const boundary: QuotedHistoryBoundary = { kind: "element", node: block.node };
      if (preservesExtensionLayout(boundary, structural.fold.boundary, container)) {
        return visibleBefore(boundary) ?? structural.fold;
      }
    }
  }
  if (!prior) return structural?.fold ?? null;

  const repeated = classifyRepeatedLines(lines.map((line) => line.text), prior);
  const extendToLine = (line: number, original: Fold) => {
    const lineStart = lines[line]?.start;
    const boundary = lineStart === undefined ? null : boundaryAt(flat, container, lineStart);
    return boundary && preservesExtensionLayout(boundary, original.boundary, container)
      ? visibleBefore(boundary) ?? original : original;
  };
  if (structural) {
    const run = repeatedRunAbove(repeated, structural.line);
    if (run.top < structural.line && run.matched >= LIMITS.minCorroboratingShingles) {
      return extendToLine(run.top, structural.fold);
    }
    return structural.fold;
  }
  const run = repeatedRunAbove(repeated, lines.length);
  if (run.top >= lines.length) return null;
  const citation = regions.find((region) => {
    const topLine = lines[run.top];
    if (!topLine || region.start < topLine.start) return false;
    // Evidence must come from the quote itself, not a repeated footer beside
    // it. Matching prose outside a citation cannot corroborate that citation.
    const [content] = classifyRepeatedLines([flat.text.slice(region.start, region.end)], prior);
    return content !== undefined && content.kind === "seen" && content.matched >= LIMITS.minCorroboratingShingles;
  });
  const citationFold = citation ? visibleBefore(citation.boundary) : null;
  return citationFold ? extendToLine(run.top, citationFold) : null;
}

/** Index of the first line starting a run of minQuoteRunLines+ consecutive `>`-quoted lines, or -1. */
function findQuoteRunStart(lines: string[]): number {
  let runStart = -1;
  let runLength = 0;
  for (let index = 0; index < lines.length; index++) {
    if (quoteLine.test(lines[index] ?? "")) {
      if (runLength === 0) runStart = index;
      runLength++;
      if (runLength >= LIMITS.minQuoteRunLines) return runStart;
    } else {
      runLength = 0;
      runStart = -1;
    }
  }
  return -1;
}

/** Line index where a plain-text reply's quoted history starts, from structure alone, or -1. */
function structuralTextCut(lines: string[]): number {
  const plainLines = lines.map((line) => ({ text: line, start: 0, end: 0, blank: !line.trim() }));
  const markerIndex = lines.findIndex((_, index) => isAttributionLine(plainLines, index)
    && hasMeaningfulQuoteContent(plainLines, index + 1));
  const quoteRunIndex = findQuoteRunStart(lines);
  const cutCandidates = [markerIndex, quoteRunIndex].filter((index) => index >= 0
    && hasMeaningfulQuoteContent(plainLines, index));
  if (cutCandidates.length > 0) return Math.min(...cutCandidates);
  // A From/Sent/To/Subject block that starts on a header line, directly
  // below a separator line; the fold starts at the separator.
  for (let index = 1; index < lines.length; index++) {
    if (!headerField.test(lines[index]?.trim() ?? "")) continue;
    const block: string[] = [];
    for (let next = index; next < lines.length && block.length < LIMITS.maxHeaderClusterLines; next++) {
      const nextLine = lines[next]?.trim() ?? "";
      if (!nextLine) break;
      block.push(nextLine);
    }
    const fields = new Set(block.map((line) => line.match(headerField)?.[1]?.toLowerCase()).filter((field): field is string => field !== undefined));
    if (!fields.has("from") || fields.size < LIMITS.minHeaderClusterFields || !emailOrTimestamp.test(block.join(" "))
      || !hasMeaningfulQuoteContent(plainLines, index + 1)) continue;
    let separator = index - 1;
    while (separator >= 0 && !(lines[separator]?.trim() ?? "")) separator--;
    if (separator > 0 && separatorLine.test(lines[separator] ?? "") && lines.slice(0, separator).some((line) => line.trim())) {
      return separator;
    }
  }
  return -1;
}

/** Returns the part of a plain-text reply before its quoted history. */
export function collapseQuotedHistoryText(text: string, prior?: PriorThreadText): string | null {
  return foldQuotedHistoryText(text, prior)?.visible ?? null;
}

/** Splits a plain-text reply into the part before its quoted history and the quoted part. */
export function foldQuotedHistoryText(text: string, prior?: PriorThreadText): { visible: string; quoted: string } | null {
  const lines = text.split(/\r?\n/);
  const visibleBefore = (cut: number) => {
    const visible = lines.slice(0, cut).join("\n").trimEnd();
    return visible.trim() ? { visible, quoted: lines.slice(cut).join("\n").replace(/^\n+/, "") } : null;
  };
  const cut = structuralTextCut(lines);
  if (!prior) return cut >= 0 ? visibleBefore(cut) : null;

  const repeated = classifyRepeatedLines(lines, prior);
  if (cut >= 0) {
    const run = repeatedRunAbove(repeated, cut);
    if (run.top < cut && run.matched >= LIMITS.minCorroboratingShingles) {
      return visibleBefore(run.top) ?? visibleBefore(cut);
    }
    return visibleBefore(cut);
  }
  // As with HTML, repeated boilerplate alone does not establish a quote.
  return null;
}
