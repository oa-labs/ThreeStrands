/**
 * Stylesheet move check: reports whether style rules whose relative order
 * changed between the base commit and the working tree could now resolve
 * differently in the cascade. Moving rules between the partials under
 * src/styles/ is safe when this passes; see the bead threestrands-y44 design
 * for the exact rules. Run by hand with `pnpm css:move-check`.
 *
 * Exit codes: 0 pass, 1 conflicts at the failing tier, 2 usage or I/O error.
 */

import { execFileSync } from "node:child_process";
import { readdirSync, readFileSync } from "node:fs";
import { join, posix, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import postcss from "postcss";
import selectorParser from "postcss-selector-parser";

const ENTRY_PATH = "src/styles.css";
const IMPORT_LINE = /^@import "(.+)";$/;
const CONTEXT_AT_RULES = new Set(["media", "container", "supports"]);
const LEGACY_PSEUDO_ELEMENTS = new Set(["before", "after", "first-line", "first-letter"]);
const ARGUMENT_MAX_PSEUDOS = new Set(["is", "not", "has", "matches"]);
const NTH_OF_PSEUDOS = new Set(["nth-child", "nth-last-child"]);
const CO_OCCURRENCE_TOKEN_CAP = 40;

// Property groups whose members can conflict with each other even though
// their names share no family prefix (threestrands-y44.1 design).
const OVERLAP_GROUPS = [
  ["inset", "top", "right", "bottom", "left"],
  ["font", "line-height"],
  ["place-items", "align-items", "justify-items"],
  ["place-content", "align-content", "justify-content"],
  ["place-self", "align-self", "justify-self"],
  ["gap", "row-gap", "column-gap"],
  ["columns", "column-width", "column-count"],
  ["width", "inline-size"],
  ["height", "block-size"],
  ["min-width", "min-inline-size"],
  ["max-width", "max-inline-size"],
  ["min-height", "min-block-size"],
  ["max-height", "max-block-size"],
];
const GROUP_INDEX = new Map();
OVERLAP_GROUPS.forEach((group, index) => {
  for (const prop of group) GROUP_INDEX.set(prop, index);
});

function normalizeWhitespace(text) {
  return String(text).replace(/\s+/g, " ").trim();
}

// Custom property names are case-sensitive; standard ones are not.
function normalizeProp(prop) {
  const name = String(prop).trim();
  return name.startsWith("--") ? name : name.toLowerCase();
}

// First hyphen segment after stripping one vendor prefix: the deliberate
// over-broad family (border-left-color and border are one family).
function familyOf(prop) {
  const stripped = prop.toLowerCase().replace(/^-[a-z]+-/, "");
  const dash = stripped.indexOf("-");
  return dash === -1 ? stripped : stripped.slice(0, dash);
}

// Overlap keys for one property. Two non-custom properties may overlap when
// their key sets intersect; `all` is handled by flags, custom properties
// only ever carry their own name key.
function propOverlapInfo(rawProp) {
  const prop = String(rawProp).trim();
  if (prop.startsWith("--")) {
    return { keys: [`c:${prop}`], isAll: false, isCustom: true };
  }
  const lower = prop.toLowerCase();
  if (lower === "all") return { keys: [], isAll: true, isCustom: false };
  const keys = [`p:${lower}`, `f:${familyOf(lower)}`];
  const group = GROUP_INDEX.get(lower);
  if (group !== undefined) keys.push(`g:${group}`);
  return { keys, isAll: false, isCustom: false };
}

/** Whether two CSS property names can set the same longhand (y44.1 rules). */
export function propertiesOverlap(a, b) {
  const infoA = propOverlapInfo(a);
  const infoB = propOverlapInfo(b);
  if (infoA.isCustom || infoB.isCustom) {
    return infoA.isCustom && infoB.isCustom && String(a).trim() === String(b).trim();
  }
  if (infoA.isAll || infoB.isAll) return true;
  const keysB = new Set(infoB.keys);
  return infoA.keys.some((key) => keysB.has(key));
}

// --- Specificity -----------------------------------------------------------

function compareSpecificity(a, b) {
  for (let index = 0; index < 3; index += 1) {
    if (a[index] !== b[index]) return a[index] - b[index];
  }
  return 0;
}

function maxSpecificity(list) {
  let best = [0, 0, 0];
  for (const candidate of list) {
    if (candidate && compareSpecificity(candidate, best) > 0) best = candidate;
  }
  return best;
}

// Splits on commas that are not inside () or [] (strings are skipped).
function splitTopLevelCommas(text) {
  const parts = [];
  let depth = 0;
  let start = 0;
  for (let index = 0; index < text.length; index += 1) {
    const char = text[index];
    if (char === '"' || char === "'") {
      index += 1;
      while (index < text.length && text[index] !== char) {
        if (text[index] === "\\") index += 1;
        index += 1;
      }
    } else if (char === "(" || char === "[") {
      depth += 1;
    } else if (char === ")" || char === "]") {
      depth -= 1;
    } else if (char === "," && depth === 0) {
      parts.push(text.slice(start, index));
      start = index + 1;
    }
  }
  parts.push(text.slice(start));
  return parts;
}

// The selector list after a top-level `of` in :nth-child(2n of S), or null.
function nthOfSelectorList(rawPseudo) {
  const open = rawPseudo.indexOf("(");
  const close = rawPseudo.lastIndexOf(")");
  if (open === -1 || close <= open) return null;
  const inner = rawPseudo.slice(open + 1, close);
  let depth = 0;
  const isIdent = (char) => /[A-Za-z0-9_-]/.test(char ?? "");
  for (let index = 0; index < inner.length; index += 1) {
    const char = inner[index];
    if (char === '"' || char === "'") {
      index += 1;
      while (index < inner.length && inner[index] !== char) {
        if (inner[index] === "\\") index += 1;
        index += 1;
      }
    } else if (char === "(" || char === "[") {
      depth += 1;
    } else if (char === ")" || char === "]") {
      depth -= 1;
    } else if (
      depth === 0
      && inner.slice(index, index + 2).toLowerCase() === "of"
      && !isIdent(inner[index - 1])
      && !isIdent(inner[index + 2])
    ) {
      return inner.slice(index + 2).trim() || null;
    }
  }
  return null;
}

function specificityOfNode(node, out) {
  switch (node.type) {
    case "id":
      out[0] += 1;
      return;
    case "class":
    case "attribute":
      out[1] += 1;
      return;
    case "tag":
      if (node.value !== "*") out[2] += 1;
      return;
    case "pseudo": {
      const raw = String(node.value).toLowerCase();
      if (raw.startsWith("::")) {
        out[2] += 1;
        return;
      }
      const name = raw.slice(1);
      if (LEGACY_PSEUDO_ELEMENTS.has(name)) {
        out[2] += 1;
      } else if (name === "where") {
        // Contributes nothing, arguments included.
      } else if (ARGUMENT_MAX_PSEUDOS.has(name)) {
        const args = (node.nodes ?? []).map((arg) => specificityOf(arg.toString()));
        const best = maxSpecificity(args);
        if (best[0] === 0 && best[1] === 0 && best[2] === 0 && !(node.nodes ?? []).length) {
          out[1] += 1;
        } else {
          out[0] += best[0];
          out[1] += best[1];
          out[2] += best[2];
        }
      } else if (NTH_OF_PSEUDOS.has(name)) {
        out[1] += 1;
        const list = nthOfSelectorList(node.toString());
        if (list) {
          const best = maxSpecificity(
            splitTopLevelCommas(list).map((piece) => specificityOf(piece.trim())),
          );
          out[0] += best[0];
          out[1] += best[1];
          out[2] += best[2];
        }
      } else {
        out[1] += 1;
      }
      return;
    }
    default:
      // Combinators, the universal selector and nesting count 0.
  }
}

function specificityOfSelectorNode(selectorNode) {
  const out = [0, 0, 0];
  for (const node of selectorNode.nodes) specificityOfNode(node, out);
  return out;
}

/**
 * Specificity (ids, classes+attributes+pseudo-classes, types+pseudo-elements)
 * of one selector, or null when it cannot be parsed (a selector list with a
 * top-level comma counts as unparsable here: ask per selector instead).
 */
export function specificityOf(selector) {
  try {
    const ast = selectorParser().astSync(String(selector));
    if (ast.nodes.length !== 1) return null;
    return specificityOfSelectorNode(ast.nodes[0]);
  } catch {
    return null;
  }
}

// --- Subjects and provable disjointness ------------------------------------

function pseudoElementName(node) {
  const raw = String(node.value).toLowerCase();
  if (raw.startsWith("::")) return raw.slice(2);
  const name = raw.slice(1);
  return LEGACY_PSEUDO_ELEMENTS.has(name) ? name : null;
}

// The rightmost compound of a parsed selector: type, classes, ids,
// attributes and pseudo-elements that constrain the matched element itself.
// (Anything inside :is() etc. arguments is not part of the compound here.)
function subjectOf(selectorNode) {
  let start = 0;
  selectorNode.nodes.forEach((node, index) => {
    if (node.type === "combinator") start = index + 1;
  });
  const subject = { tag: null, classes: [], ids: [], attributes: [], pseudoElements: [] };
  for (const node of selectorNode.nodes.slice(start)) {
    if (node.type === "class") subject.classes.push(node.value);
    else if (node.type === "id") subject.ids.push(node.value);
    else if (node.type === "tag") {
      if (subject.tag === null && node.value !== "*") subject.tag = node.value.toLowerCase();
    } else if (node.type === "attribute") {
      subject.attributes.push({
        name: String(node.attribute ?? "").toLowerCase(),
        operator: node.operator ?? null,
        value: node.value ?? null,
        insensitive: Boolean(node.insensitive),
      });
    } else if (node.type === "pseudo") {
      const element = pseudoElementName(node);
      if (element) subject.pseudoElements.push(element);
    }
  }
  return subject;
}

function sameStringSet(a, b) {
  const setA = new Set(a);
  const setB = new Set(b);
  return setA.size === setB.size && [...setA].every((value) => setB.has(value));
}

function subjectsDisjoint(a, b) {
  if (!sameStringSet(a.pseudoElements, b.pseudoElements)) return true;
  if (a.tag && b.tag && a.tag !== b.tag) return true;
  for (const attrA of a.attributes) {
    if (attrA.operator !== "=" || attrA.value === null) continue;
    for (const attrB of b.attributes) {
      if (attrB.operator !== "=" || attrB.value === null || attrA.name !== attrB.name) continue;
      const insensitive = attrA.insensitive || attrB.insensitive;
      const valueA = insensitive ? attrA.value.toLowerCase() : attrA.value;
      const valueB = insensitive ? attrB.value.toLowerCase() : attrB.value;
      if (valueA !== valueB) return true;
    }
  }
  return false;
}

// Parses a (possibly comma-separated) selector list. Returns one entry per
// selector, or null when the list cannot be parsed at all.
function parseSelectorList(selectorText) {
  let ast;
  try {
    ast = selectorParser().astSync(selectorText);
  } catch {
    return null;
  }
  if (!ast.nodes.length) return null;
  return ast.nodes.map((selectorNode) => ({
    text: normalizeWhitespace(selectorNode.toString()),
    specificity: specificityOfSelectorNode(selectorNode),
    subject: subjectOf(selectorNode),
  }));
}

function parseSingleSelector(text) {
  try {
    const ast = selectorParser().astSync(String(text));
    if (ast.nodes.length !== 1) return null;
    return subjectOf(ast.nodes[0]);
  } catch {
    return null;
  }
}

/**
 * Whether two selectors provably cannot match the same element, comparing
 * only their subject compounds. Unparsable selectors are never disjoint.
 */
export function selectorsProvablyDisjoint(a, b) {
  const subjectA = parseSingleSelector(a);
  const subjectB = parseSingleSelector(b);
  if (!subjectA || !subjectB) return false;
  return subjectsDisjoint(subjectA, subjectB);
}

// --- Units -----------------------------------------------------------------

function declarationsOf(node) {
  return (node.nodes ?? [])
    .filter((child) => child.type === "decl")
    .map((decl) => ({
      prop: normalizeProp(decl.prop),
      value: normalizeWhitespace(decl.value),
      important: Boolean(decl.important),
    }));
}

function firstLine(message) {
  return String(message).split(/\r?\n/)[0];
}

function emitStyleUnit(ruleNode, context, file, lineOffset, units, unparsed) {
  const selector = normalizeWhitespace(ruleNode.selector);
  const parsed = parseSelectorList(selector);
  const unit = {
    kind: "rule",
    context,
    selector,
    selectors: parsed ? parsed.map((entry) => entry.text) : [],
    declarations: declarationsOf(ruleNode),
    file,
    line: (ruleNode.source?.start?.line ?? 1) + lineOffset,
  };
  if (!parsed) {
    unit.unparsed = true;
    unparsed.push({ file, line: unit.line, selector, message: "unparsable selector" });
  }
  units.push(unit);
}

function emitKeyframesUnit(atNode, context, file, lineOffset, units) {
  const atName = atNode.name.toLowerCase();
  let name = normalizeWhitespace(atNode.params);
  if (
    (name.startsWith('"') && name.endsWith('"'))
    || (name.startsWith("'") && name.endsWith("'"))
  ) {
    name = name.slice(1, -1);
  }
  const frames = (atNode.nodes ?? [])
    .filter((child) => child.type === "rule")
    .map((frame) => ({
      selector: normalizeWhitespace(frame.selector),
      declarations: declarationsOf(frame),
    }));
  units.push({
    kind: "keyframes",
    context,
    selector: `@${atName} ${name}`,
    selectors: [],
    declarations: [],
    frames,
    keyframesName: name,
    atName,
    file,
    line: (atNode.source?.start?.line ?? 1) + lineOffset,
  });
}

function collectUnits(node, context, file, lineOffset, units, unparsed) {
  for (const child of node.nodes ?? []) {
    if (child.type === "rule") {
      emitStyleUnit(child, context, file, lineOffset, units, unparsed);
      // Nested rules keep document order after their parent.
      collectUnits(child, context, file, lineOffset, units, unparsed);
    } else if (child.type === "atrule") {
      const name = child.name.toLowerCase();
      if (name.includes("keyframes")) {
        emitKeyframesUnit(child, context, file, lineOffset, units);
      } else if (CONTEXT_AT_RULES.has(name)) {
        const condition = normalizeWhitespace(child.params);
        const childContext = context ? `${context} > @${name} ${condition}` : `@${name} ${condition}`;
        collectUnits(child, childContext, file, lineOffset, units, unparsed);
      } else {
        collectUnits(child, context, file, lineOffset, units, unparsed);
      }
    }
  }
}

/**
 * Parses already-ordered stylesheet files into units in cascade order. Each
 * file parses on its own (with `from` set to its path), so every unit keeps
 * its real file and line; `lineOffset` shifts lines for expansion segments.
 * Unparsable files and selectors are reported in `unparsed`, never thrown.
 */
export function parseUnits(files) {
  const units = [];
  const unparsed = [];
  for (const file of files) {
    const lineOffset = file.lineOffset ?? 0;
    let root;
    try {
      root = postcss.parse(file.source, { from: file.path });
    } catch (error) {
      unparsed.push({ file: file.path, line: null, selector: null, message: firstLine(error.message) });
      continue;
    }
    collectUnits(root, "", file.path, lineOffset, units, unparsed);
  }
  return { units, unparsed };
}

// --- Import expansion ------------------------------------------------------

/**
 * Expands `@import` lines like src/test/readStylesheet.ts (whole lines
 * matching `^@import "(.+)";$`, paths relative to the importing file), but
 * returns ordered segments instead of one text: splicing at the import line
 * keeps cascade order exact even when the entry file has rules of its own
 * between imports. `readSource(path)` must return the file's text or throw.
 * Throws on unreadable files and import cycles.
 */
export function expandStylesheet(entryPath, readSource) {
  const files = [];
  const visiting = new Set();
  const visit = (path) => {
    if (visiting.has(path)) throw new Error(`circular @import involving ${path}`);
    let source;
    try {
      source = readSource(path);
    } catch (error) {
      throw new Error(`cannot read ${path}: ${firstLine(error.message)}`);
    }
    if (typeof source !== "string") throw new Error(`cannot read ${path}`);
    visiting.add(path);
    try {
      const lines = source.split(/\r?\n/);
      let segmentStart = 0;
      const flush = (end) => {
        const text = lines.slice(segmentStart, end).join("\n");
        if (text.trim()) files.push({ path, source: text, lineOffset: segmentStart });
      };
      lines.forEach((line, index) => {
        const match = IMPORT_LINE.exec(line);
        if (match) {
          flush(index);
          visit(posix.normalize(posix.join(posix.dirname(path), match[1])));
          segmentStart = index + 1;
        }
      });
      flush(lines.length);
    } finally {
      visiting.delete(path);
    }
  };
  visit(entryPath);
  return files;
}

// --- Class co-occurrence evidence ------------------------------------------

const REGEX_ALLOWED_AFTER = new Set([
  "return", "throw", "typeof", "instanceof", "in", "of", "new", "delete",
  "void", "case", "do", "else", "yield", "await",
]);

function classTokens(text) {
  const seen = new Set();
  const tokens = [];
  for (const match of text.matchAll(/[A-Za-z0-9_-]+/g)) {
    if (!seen.has(match[0])) {
      seen.add(match[0]);
      tokens.push(match[0]);
    }
  }
  return tokens;
}

/**
 * Scans TS/TSX-like source for string and template literals holding at
 * least two class-like tokens. Best effort by design: comments and regex
 * literals are skipped heuristically, and single-quoted strings that run
 * into a newline (apostrophes in JSX text) are discarded.
 */
export function findClassCoOccurrences(sources) {
  const occurrences = [];
  for (const { file, source } of sources) {
    scanSourceLiterals(file, source, occurrences);
  }
  return occurrences;
}

function scanSourceLiterals(file, source, occurrences) {
  let index = 0;
  let line = 1;
  // Frames: {kind:"code", templateExpr, braces} | {kind:"string"|"template", quote, startLine, text}
  const stack = [{ kind: "code", templateExpr: false, braces: 0 }];
  let prevSignificant = "operator";
  let lastWord = "";

  const finishLiteral = (frame) => {
    const tokens = classTokens(frame.text);
    if (tokens.length >= 2) {
      occurrences.push({ file, line: frame.startLine, classes: tokens });
    }
  };

  while (index < source.length) {
    const frame = stack[stack.length - 1];
    const char = source[index];

    if (frame.kind === "string") {
      if (char === "\\") {
        if (source[index + 1] === "\n") line += 1;
        frame.text += source[index + 1] ?? "";
        index += 2;
      } else if (char === frame.quote) {
        stack.pop();
        finishLiteral(frame);
        prevSignificant = "value";
        lastWord = "";
        index += 1;
      } else if (char === "\n") {
        // Unterminated string: discard (JSX apostrophes land here).
        stack.pop();
        prevSignificant = "operator";
        lastWord = "";
        line += 1;
        index += 1;
      } else {
        frame.text += char;
        index += 1;
      }
      continue;
    }

    if (frame.kind === "template") {
      if (char === "\\") {
        if (source[index + 1] === "\n") line += 1;
        frame.text += source[index + 1] ?? "";
        index += 2;
      } else if (char === "`") {
        stack.pop();
        finishLiteral(frame);
        prevSignificant = "value";
        lastWord = "";
        index += 1;
      } else if (char === "$" && source[index + 1] === "{") {
        frame.text += " ";
        stack.push({ kind: "code", templateExpr: true, braces: 0 });
        prevSignificant = "operator";
        lastWord = "";
        index += 2;
      } else {
        if (char === "\n") line += 1;
        frame.text += char;
        index += 1;
      }
      continue;
    }

    // Code frame.
    if (char === "\n") {
      line += 1;
      index += 1;
    } else if (char === "/" && source[index + 1] === "/") {
      while (index < source.length && source[index] !== "\n") index += 1;
    } else if (char === "/" && source[index + 1] === "*") {
      index += 2;
      while (index < source.length && !(source[index] === "*" && source[index + 1] === "/")) {
        if (source[index] === "\n") line += 1;
        index += 1;
      }
      index += 2;
    } else if (char === "'" || char === '"') {
      stack.push({ kind: "string", quote: char, startLine: line, text: "" });
      index += 1;
    } else if (char === "`") {
      stack.push({ kind: "template", quote: char, startLine: line, text: "" });
      index += 1;
    } else if (char === "/" && (prevSignificant !== "value" || REGEX_ALLOWED_AFTER.has(lastWord))) {
      // Regex literal: skip to the closing slash outside a character class.
      index += 1;
      let inClass = false;
      while (index < source.length && source[index] !== "\n") {
        const rc = source[index];
        if (rc === "\\") index += 2;
        else if (rc === "[") { inClass = true; index += 1; }
        else if (rc === "]") { inClass = false; index += 1; }
        else if (rc === "/" && !inClass) { index += 1; break; }
        else index += 1;
      }
      while (index < source.length && /[a-z]/.test(source[index])) index += 1;
      prevSignificant = "value";
      lastWord = "";
    } else if (frame.templateExpr && char === "{" ) {
      frame.braces += 1;
      prevSignificant = "operator";
      lastWord = "";
      index += 1;
    } else if (frame.templateExpr && char === "}" && frame.braces === 0) {
      stack.pop();
      prevSignificant = "value";
      lastWord = "";
      index += 1;
    } else if (/[A-Za-z0-9_$]/.test(char)) {
      if (prevSignificant !== "word") lastWord = "";
      lastWord += char;
      prevSignificant = "word";
      index += 1;
    } else {
      if (char === "}" && frame.templateExpr) frame.braces -= 1;
      prevSignificant = /[\])}]/.test(char) ? "value" : "operator";
      if (!/\s/.test(char)) lastWord = "";
      index += 1;
    }
  }
}

// --- Comparison ------------------------------------------------------------

function declarationKey(declarations) {
  return declarations
    .map((decl) => `${decl.prop}:${decl.value}${decl.important ? "!" : ""}`)
    .join("\u0001");
}

function unitKey(unit) {
  if (unit.kind === "keyframes") {
    const frames = (unit.frames ?? [])
      .map((frame) => `${frame.selector}{${declarationKey(frame.declarations)}}`)
      .join("\u0001");
    return `k|${unit.context}|${unit.atName}|${unit.keyframesName}|${frames}`;
  }
  return `r|${unit.context}|${unit.selector}|${declarationKey(unit.declarations)}`;
}

function unitRef(unit) {
  return {
    kind: unit.kind,
    selector: unit.selector,
    context: unit.context,
    file: unit.file,
    line: unit.line,
  };
}

function locationOf(unit) {
  return { file: unit.file, line: unit.line };
}

// Index: sorted class pair -> first occurrence. Literals with implausibly
// many tokens are text, not class lists, and are not paired up.
function buildCoOccurrenceIndex(coOccurrences) {
  const index = new Map();
  for (const occurrence of coOccurrences ?? []) {
    const classes = [...new Set(occurrence.classes)];
    if (classes.length < 2 || classes.length > CO_OCCURRENCE_TOKEN_CAP) continue;
    for (let i = 0; i < classes.length; i += 1) {
      for (let j = i + 1; j < classes.length; j += 1) {
        const key = [classes[i], classes[j]].sort().join("\u0000");
        if (!index.has(key)) index.set(key, { file: occurrence.file, line: occurrence.line });
      }
    }
  }
  return index;
}

function tierFor(subjectA, subjectB, coOccurrenceIndex) {
  const sharesClass = subjectA.classes.some((name) => subjectB.classes.includes(name));
  const sharesId = subjectA.ids.some((name) => subjectB.ids.includes(name));
  const lacksClassAndId = (subject) => subject.classes.length === 0 && subject.ids.length === 0;
  if (sharesClass || sharesId || lacksClassAndId(subjectA) || lacksClassAndId(subjectB)) {
    return { tier: "hard", evidence: null };
  }
  for (const classA of subjectA.classes) {
    for (const classB of subjectB.classes) {
      const key = [classA, classB].sort().join("\u0000");
      const hit = coOccurrenceIndex.get(key);
      if (hit) {
        return {
          tier: "co-occur",
          evidence: { file: hit.file, line: hit.line, classes: [classA, classB] },
        };
      }
    }
  }
  return { tier: "possible", evidence: null };
}

// Per-importance overlap keys for one unit, the cheap pre-filter that keeps
// the flipped-pair examination to pairs that can actually interact.
function unitPropInfo(unit) {
  const buckets = {
    normal: { keys: new Set(), hasAll: false, hasNonCustom: false },
    important: { keys: new Set(), hasAll: false, hasNonCustom: false },
  };
  for (const decl of unit.declarations) {
    const info = propOverlapInfo(decl.prop);
    const bucket = decl.important ? buckets.important : buckets.normal;
    if (info.isAll) bucket.hasAll = true;
    if (!info.isCustom) bucket.hasNonCustom = true;
    for (const key of info.keys) bucket.keys.add(key);
  }
  return buckets;
}

function propInfoMayOverlap(a, b) {
  for (const name of ["normal", "important"]) {
    const bucketA = a[name];
    const bucketB = b[name];
    if ((bucketA.hasAll && bucketB.hasNonCustom) || (bucketB.hasAll && bucketA.hasNonCustom)) {
      return true;
    }
    for (const key of bucketA.keys) {
      if (bucketB.keys.has(key)) return true;
    }
  }
  return false;
}

function overlappingDeclarations(unitA, unitB) {
  const pairs = [];
  const seen = new Set();
  for (const declA of unitA.declarations) {
    for (const declB of unitB.declarations) {
      if (declA.important !== declB.important) continue;
      if (!propertiesOverlap(declA.prop, declB.prop)) continue;
      const key = `${declA.prop}\u0000${declB.prop}`;
      if (seen.has(key)) continue;
      seen.add(key);
      pairs.push({ a: declA.prop, b: declB.prop });
    }
  }
  return pairs;
}

/**
 * Compares base and working-tree units. Units match by identity (context,
 * selector, declarations; keyframes by name and body), duplicates by
 * occurrence order. Only matched pairs whose relative order flipped are
 * examined for conflicts; units present in one version only are reported
 * as not checked. `options.coOccurrences` upgrades possible conflicts to
 * co-occur when the two classes appear together in one source literal.
 */
export function compareUnits(baseUnits, workUnits, options = {}) {
  const coOccurrenceIndex = buildCoOccurrenceIndex(options.coOccurrences ?? []);
  const parsedCache = new WeakMap();
  const propInfoCache = new WeakMap();
  const parsedOf = (unit) => {
    if (!parsedCache.has(unit)) parsedCache.set(unit, parseSelectorList(unit.selector));
    return parsedCache.get(unit);
  };
  const propInfoOf = (unit) => {
    if (!propInfoCache.has(unit)) propInfoCache.set(unit, unitPropInfo(unit));
    return propInfoCache.get(unit);
  };

  // Occurrence index per identity key, for both versions.
  const occurrencesOf = (units) => {
    const map = new Map();
    const counts = new Map();
    units.forEach((unit, position) => {
      const key = unitKey(unit);
      const occurrence = counts.get(key) ?? 0;
      counts.set(key, occurrence + 1);
      if (!map.has(key)) map.set(key, new Map());
      map.get(key).set(occurrence, { unit, position });
    });
    return map;
  };
  const workOccurrences = occurrencesOf(workUnits);

  const matched = [];
  const onlyBase = [];
  const onlyWork = [];
  const baseCounts = new Map();
  baseUnits.forEach((unit, position) => {
    const key = unitKey(unit);
    const occurrence = baseCounts.get(key) ?? 0;
    baseCounts.set(key, occurrence + 1);
    const counterpart = workOccurrences.get(key)?.get(occurrence);
    if (counterpart) {
      matched.push({ base: unit, work: counterpart.unit, baseIndex: position, workIndex: counterpart.position });
    } else {
      onlyBase.push(unitRef(unit));
    }
  });
  const matchedWorkUnits = new Set(matched.map((pair) => pair.work));
  for (const unit of workUnits) {
    if (!matchedWorkUnits.has(unit)) onlyWork.push(unitRef(unit));
  }

  // Flipped pairs: inversions of workIndex when sorted by baseIndex.
  const byBase = [...matched].sort((a, b) => a.baseIndex - b.baseIndex);
  const flipped = [];
  for (let i = 0; i < byBase.length; i += 1) {
    for (let j = i + 1; j < byBase.length; j += 1) {
      if (byBase[i].workIndex > byBase[j].workIndex) flipped.push([byBase[i], byBase[j]]);
    }
  }

  const conflicts = [];
  for (const [pairA, pairB] of flipped) {
    const { base: baseA, work: workA } = pairA;
    const { base: baseB, work: workB } = pairB;

    if (workA.kind === "keyframes" || workB.kind === "keyframes") {
      const sameKeyframes = workA.kind === "keyframes"
        && workB.kind === "keyframes"
        && workA.atName === workB.atName
        && workA.keyframesName === workB.keyframesName;
      if (sameKeyframes) {
        conflicts.push({
          tier: "hard",
          kind: "keyframes",
          first: { selector: workA.selector, work: locationOf(workA), base: locationOf(baseA) },
          second: { selector: workB.selector, work: locationOf(workB), base: locationOf(baseB) },
          selectorA: workA.selector,
          selectorB: workB.selector,
          specificity: null,
          properties: [],
          evidence: null,
        });
      }
      continue;
    }

    if (workA.unparsed || workB.unparsed) continue;
    if (!propInfoMayOverlap(propInfoOf(workA), propInfoOf(workB))) continue;
    const parsedA = parsedOf(workA);
    const parsedB = parsedOf(workB);
    if (!parsedA || !parsedB) continue;
    const properties = overlappingDeclarations(workA, workB);
    if (!properties.length) continue;

    for (const selectorA of parsedA) {
      for (const selectorB of parsedB) {
        if (compareSpecificity(selectorA.specificity, selectorB.specificity) !== 0) continue;
        if (subjectsDisjoint(selectorA.subject, selectorB.subject)) continue;
        const { tier, evidence } = tierFor(selectorA.subject, selectorB.subject, coOccurrenceIndex);
        conflicts.push({
          tier,
          kind: "cascade",
          first: { selector: workA.selector, work: locationOf(workA), base: locationOf(baseA) },
          second: { selector: workB.selector, work: locationOf(workB), base: locationOf(baseB) },
          selectorA: selectorA.text,
          selectorB: selectorB.text,
          specificity: selectorA.specificity,
          properties,
          evidence,
        });
      }
    }
  }

  const unparsed = [];
  for (const [version, units] of [["base", baseUnits], ["work", workUnits]]) {
    for (const unit of units) {
      if (unit.unparsed) {
        unparsed.push({
          file: unit.file,
          line: unit.line,
          selector: unit.selector,
          message: "unparsable selector",
          version,
        });
      }
    }
  }

  return {
    matchedCount: matched.length,
    onlyBase,
    onlyWork,
    flippedPairs: flipped.length,
    conflicts,
    unparsed,
  };
}

// --- CLI -------------------------------------------------------------------

const USAGE = "usage: css-move-check [--base <git-ref>] [--strict] [--json]";

function usageError(message) {
  const error = new Error(message);
  error.name = "UsageError";
  return error;
}

function parseArgs(argv) {
  const options = { base: null, strict: false, json: false, help: false };
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    if (arg === "--strict") options.strict = true;
    else if (arg === "--json") options.json = true;
    else if (arg === "--help" || arg === "-h") options.help = true;
    else if (arg === "--base") {
      const value = argv[index + 1];
      if (!value || value.startsWith("--")) throw usageError(`--base needs a value (${USAGE})`);
      options.base = value;
      index += 1;
    } else if (arg.startsWith("--base=")) {
      options.base = arg.slice("--base=".length);
      if (!options.base) throw usageError(`--base needs a value (${USAGE})`);
    } else {
      throw usageError(`unknown argument ${arg} (${USAGE})`);
    }
  }
  return options;
}

function gitOutput(args) {
  return execFileSync("git", args, { encoding: "utf8", maxBuffer: 64 * 1024 * 1024 });
}

function gitShow(ref, path) {
  try {
    return gitOutput(["show", `${ref}:${path}`]);
  } catch {
    throw new Error(`cannot read ${path} at ${ref}`);
  }
}

function defaultBaseRef() {
  try {
    return gitOutput(["merge-base", "HEAD", "origin/master"]).trim();
  } catch {
    throw new Error("cannot find merge-base of HEAD and origin/master (fetch first, or pass --base)");
  }
}

function collectAppSources() {
  const sources = [];
  const stack = ["src"];
  while (stack.length) {
    const dir = stack.pop();
    let entries;
    try {
      entries = readdirSync(dir, { withFileTypes: true });
    } catch {
      continue;
    }
    for (const entry of entries) {
      const path = join(dir, entry.name);
      if (entry.isDirectory()) {
        if (path !== join("src", "test")) stack.push(path);
      } else if (
        entry.isFile()
        && (entry.name.endsWith(".ts") || entry.name.endsWith(".tsx"))
        && !entry.name.includes(".test.")
      ) {
        try {
          sources.push({ file: path, source: readFileSync(path, "utf8") });
        } catch {
          // Unreadable source files simply contribute no evidence.
        }
      }
    }
  }
  return sources;
}

function formatLocation(loc) {
  return `${loc.file}:${loc.line}`;
}

function formatConflict(conflict) {
  const lines = [];
  if (conflict.kind === "keyframes") {
    lines.push(
      `[hard] ${conflict.selectorA} definitions flipped order`,
      `  first:  working tree ${formatLocation(conflict.first.work)}, base ${formatLocation(conflict.first.base)}`,
      `  second: working tree ${formatLocation(conflict.second.work)}, base ${formatLocation(conflict.second.base)}`,
    );
    return lines.join("\n");
  }
  const spec = conflict.specificity ? `(${conflict.specificity.join(", ")})` : "";
  const props = conflict.properties
    .map((pair) => (pair.a === pair.b ? pair.a : `${pair.a} / ${pair.b}`))
    .join(", ");
  lines.push(
    `[${conflict.tier}] ${conflict.selectorA} ${spec}`,
    `  working tree ${formatLocation(conflict.first.work)}, base ${formatLocation(conflict.first.base)}`,
    `  vs ${conflict.selectorB}`,
    `  working tree ${formatLocation(conflict.second.work)}, base ${formatLocation(conflict.second.base)}`,
    `  overlapping properties: ${props}`,
  );
  if (conflict.evidence) {
    lines.push(
      `  evidence: ${conflict.evidence.file}:${conflict.evidence.line} ("${conflict.evidence.classes[0]}" + "${conflict.evidence.classes[1]}")`,
    );
  }
  return lines.join("\n");
}

/**
 * Possible conflicts, one line per pair, grouped under the rule that takes
 * part in the most of them (in a move, that is the rule that moved).
 */
export function formatReview(conflicts) {
  const sideKey = (side) => `${side.work.file}:${side.work.line}`;
  const counts = new Map();
  for (const conflict of conflicts) {
    for (const side of [conflict.first, conflict.second]) counts.set(sideKey(side), (counts.get(sideKey(side)) ?? 0) + 1);
  }
  const groups = new Map();
  for (const conflict of conflicts) {
    const firstLeads = counts.get(sideKey(conflict.first)) >= counts.get(sideKey(conflict.second));
    const [lead, other, otherSelector] = firstLeads
      ? [conflict.first, conflict.second, conflict.selectorB]
      : [conflict.second, conflict.first, conflict.selectorA];
    const key = sideKey(lead);
    if (!groups.has(key)) groups.set(key, { lead, partners: [] });
    const props = conflict.properties.map((pair) => (pair.a === pair.b ? pair.a : `${pair.a} / ${pair.b}`)).join(", ");
    groups.get(key).partners.push(`    ${otherSelector} — ${formatLocation(other.work)} (${props})`);
  }
  const lines = [];
  for (const { lead, partners } of groups.values()) {
    const moved = sideKey(lead) === `${lead.base.file}:${lead.base.line}` ? "" : `, was ${formatLocation(lead.base)}`;
    lines.push(`  ${lead.selector} — ${formatLocation(lead.work)}${moved}; same specificity as ${partners.length} rule(s) it now orders differently against:`, ...partners);
  }
  return lines.join("\n");
}

function formatHuman(report, { baseRef, strict }) {
  const counts = { hard: 0, "co-occur": 0, possible: 0 };
  for (const conflict of report.conflicts) counts[conflict.tier] += 1;
  const lines = [
    `Stylesheet move check against ${baseRef}`,
    `  units in both: ${report.matchedCount}`,
    `  only in base (not checked): ${report.onlyBase.length}`,
    `  only in working tree (not checked): ${report.onlyWork.length}`,
    `  flipped pairs: ${report.flippedPairs}`,
    `  conflicts: ${counts.hard} hard, ${counts["co-occur"]} co-occur, ${counts.possible} possible`,
  ];
  const failing = report.conflicts.filter(
    (conflict) => conflict.tier !== "possible" || strict,
  );
  const review = strict ? [] : report.conflicts.filter((conflict) => conflict.tier === "possible");
  if (failing.length) {
    lines.push("", "Conflicts:");
    for (const conflict of failing) lines.push(formatConflict(conflict), "");
  }
  if (review.length) {
    lines.push("", "Review (possible conflicts: different classes, never found together in one source literal;", "check that no element carries both):", formatReview(review));
  }
  if (report.unparsed.length) {
    lines.push("", "Unparsed (skipped):");
    for (const entry of report.unparsed) {
      const where = entry.line === null ? entry.file : `${entry.file}:${entry.line}`;
      lines.push(`  ${entry.version} ${where} ${entry.selector ?? ""} (${entry.message})`);
    }
  }
  if (report.onlyBase.length) {
    lines.push("", "Not checked (only in base):");
    for (const ref of report.onlyBase) lines.push(`  ${ref.file}:${ref.line} ${ref.selector}`);
  }
  if (report.onlyWork.length) {
    lines.push("", "Not checked (only in working tree):");
    for (const ref of report.onlyWork) lines.push(`  ${ref.file}:${ref.line} ${ref.selector}`);
  }
  lines.push("", failing.length ? "css-move-check: FAILED" : "css-move-check: passed");
  return `${lines.join("\n")}\n`;
}

function main() {
  let options;
  try {
    options = parseArgs(process.argv.slice(2));
  } catch (error) {
    console.error(`css-move-check: ${firstLine(error.message)}`);
    process.exitCode = 2;
    return;
  }
  if (options.help) {
    console.log(`${USAGE}\n\nCompares src/styles.css (with its @imports) at the base commit\n(default: merge-base of HEAD and origin/master) with the working tree\nand reports rule pairs whose flipped order could change the cascade.\n--strict also fails on possible conflicts; --json prints the report as JSON.`);
    return;
  }

  try {
    const baseRef = options.base ?? defaultBaseRef();
    const baseFiles = expandStylesheet(ENTRY_PATH, (path) => gitShow(baseRef, path));
    const workFiles = expandStylesheet(ENTRY_PATH, (path) => {
      try {
        return readFileSync(path, "utf8");
      } catch {
        throw new Error(`cannot read ${path}`);
      }
    });
    const baseParsed = parseUnits(baseFiles);
    const workParsed = parseUnits(workFiles);
    const coOccurrences = findClassCoOccurrences(collectAppSources());
    const comparison = compareUnits(baseParsed.units, workParsed.units, { coOccurrences });

    // Parse-level entries (whole-file failures) merge with the per-unit ones.
    const seen = new Set(comparison.unparsed.map((e) => `${e.version}|${e.file}|${e.line}|${e.selector}`));
    const unparsed = [...comparison.unparsed];
    for (const [version, parsed] of [["base", baseParsed], ["work", workParsed]]) {
      for (const entry of parsed.unparsed) {
        const key = `${version}|${entry.file}|${entry.line}|${entry.selector}`;
        if (!seen.has(key)) {
          seen.add(key);
          unparsed.push({ ...entry, version });
        }
      }
    }

    const report = { base: baseRef, ...comparison, unparsed };
    const failed = comparison.conflicts.some((conflict) => conflict.tier !== "possible")
      || (options.strict && comparison.conflicts.some((conflict) => conflict.tier === "possible"));

    if (options.json) {
      console.log(JSON.stringify(report, null, 2));
    } else {
      process.stdout.write(formatHuman(report, { baseRef, strict: options.strict }));
    }
    process.exitCode = failed ? 1 : 0;
  } catch (error) {
    console.error(`css-move-check: ${firstLine(error.message)}`);
    process.exitCode = 2;
  }
}

const isEntryPoint = process.argv[1]
  && import.meta.url === pathToFileURL(resolve(process.argv[1])).href;
if (isEntryPoint) main();
