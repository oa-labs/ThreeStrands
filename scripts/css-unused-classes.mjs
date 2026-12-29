/**
 * Unused-class report for the app stylesheet (src/styles.css with its
 * @import partials). Lists classes that nothing in the app's source or its
 * direct dependencies seems to emit, as candidates for the developer to
 * confirm. Report-only: it deletes nothing and always exits 0, or 2 on a
 * usage or I/O error.
 *
 * A class is, in this order:
 *   used    — appears as a whole token in the source corpus (non-test files
 *             in src/, index.html, HTML-building Rust);
 *   dynamic — not literally present, but matched by a pattern that builds
 *             class names in the corpus (a literal ending in "-" before
 *             ${...} or +, or starting with "-" after } or +);
 *   library — found as a whole token in a direct dependency's built files;
 *   unused  — none of the above. An unused class that a test names is
 *             flagged, since removing its rules means changing that test.
 */

import { readFileSync, readdirSync } from "node:fs";
import { join, posix } from "node:path";
import { pathToFileURL } from "node:url";
import postcss from "postcss";
import selectorParser from "postcss-selector-parser";

const tokenPattern = /[A-Za-z0-9_-]+/g;
const importPattern = /^@import "(.+)";$/gm;
const prefixBeforeInterpolation = /([A-Za-z0-9][A-Za-z0-9_-]*-)\$\{/g;
const prefixBeforeConcat = /(["'`])([A-Za-z0-9][A-Za-z0-9_-]*-)\1\s*\+/g;
const suffixAfterInterpolation = /\}(-[A-Za-z0-9_-]+)/g;
const suffixAfterConcat = /\+\s*(["'`])(-[A-Za-z0-9_-]+)\1/g;
const libraryFilePattern = /\.(js|mjs|cjs|css)$/i;

const firstLine = (text) => String(text).split("\n")[0];
const collapseWhitespace = (text) => text.replace(/\s+/g, " ").trim();
const escapeRegExp = (text) => text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
const lineAt = (text, index) => text.slice(0, index).split("\n").length;

function wholeTokenPattern(name) {
  return new RegExp(`(?<![A-Za-z0-9_-])${escapeRegExp(name)}(?![A-Za-z0-9_-])`);
}

/**
 * Expand an entry stylesheet's @imports depth-first, in import order, like
 * src/test/readStylesheet.ts (only lines matching ^@import "(.+)";$). Each
 * file appears once, at its first import, with the path it is reported under.
 * `readText(file)` supplies the text for a normalized, "/"-separated path.
 */
export function expandStylesheet(entryFile, readText) {
  const files = [];
  const seen = new Set();
  const visit = (file) => {
    const normalized = posix.normalize(file.replace(/\\/g, "/"));
    if (seen.has(normalized)) return;
    seen.add(normalized);
    const text = readText(normalized);
    files.push({ file: normalized, text });
    for (const match of text.matchAll(importPattern)) {
      visit(posix.join(posix.dirname(normalized), match[1]));
    }
  };
  visit(entryFile);
  return files;
}

/** Whether a repo-relative path is a frontend test, scanned only to flag unused classes a test names. */
export function isTestFile(filePath) {
  const path = filePath.replace(/\\/g, "/");
  if (!/\.(ts|tsx)$/.test(path)) return false;
  return (path.startsWith("src/") && (path.startsWith("src/test/") || path.includes(".test."))) || path.startsWith("tests/");
}

/** Whether a repo-relative path is in the source corpus scanned for usage. */
export function isSourceFile(filePath) {
  const path = filePath.replace(/\\/g, "/");
  if (path === "index.html") return true;
  if (path.startsWith("src/") && /\.(ts|tsx)$/.test(path)) {
    if (path.startsWith("src/test/")) return false;
    if (path.includes(".test.")) return false;
    return true;
  }
  if (
    path.endsWith(".rs")
    && (path.startsWith("src-tauri/src/") || path.startsWith("src-tauri/crates/") || path.startsWith("crates/"))
  ) {
    if (path.split("/").includes("tests")) return false;
    return true;
  }
  return false;
}

function collectStylesheetClasses(stylesheets) {
  const rules = new Map();
  const classRules = new Map();
  const unparsed = [];
  for (const { file, text } of stylesheets) {
    let root;
    try {
      root = postcss.parse(text, { from: file });
    } catch (error) {
      unparsed.push({ file, line: null, selector: "", reason: firstLine(error?.message ?? error) });
      continue;
    }
    root.walkRules((rule) => {
      const line = rule.source?.start?.line ?? 1;
      let parsed;
      try {
        parsed = selectorParser().astSync(rule.selector);
      } catch (error) {
        unparsed.push({ file, line, selector: collapseWhitespace(rule.selector), reason: firstLine(error?.message ?? error) });
        return;
      }
      const entries = parsed.nodes.map((node) => {
        const classes = [];
        node.walkClasses((classNode) => classes.push(classNode.value));
        return { text: collapseWhitespace(node.toString()), classes };
      });
      const selector = entries.map((entry) => entry.text).join(", ");
      const key = `${file}\0${line}\0${selector}`;
      if (!rules.has(key)) rules.set(key, { file, line, selector, entries });
      for (const entry of entries) {
        for (const name of entry.classes) {
          if (!classRules.has(name)) classRules.set(name, new Set());
          classRules.get(name).add(key);
        }
      }
    });
  }
  return { rules, classRules, unparsed };
}

/** Class-name patterns built dynamically in the corpus, in discovery order. */
function findDynamicPatterns(sources) {
  const patterns = [];
  sources.forEach(({ file, text }, sourceIndex) => {
    const add = (kind, pattern, index) => {
      patterns.push({ kind, pattern, file, line: lineAt(text, index), sourceIndex, index });
    };
    for (const match of text.matchAll(prefixBeforeInterpolation)) add("prefix", match[1], match.index);
    for (const match of text.matchAll(prefixBeforeConcat)) add("prefix", match[2], match.index);
    for (const match of text.matchAll(suffixAfterInterpolation)) add("suffix", match[1], match.index);
    for (const match of text.matchAll(suffixAfterConcat)) add("suffix", match[2], match.index);
  });
  patterns.sort((a, b) => a.sourceIndex - b.sourceIndex || a.index - b.index);
  return patterns.map(({ sourceIndex, index, ...pattern }) => pattern);
}

function patternMatches(pattern, name) {
  if (pattern.kind === "prefix") return name.startsWith(pattern.pattern) && name.length > pattern.pattern.length;
  return name.endsWith(pattern.pattern) && name.length > pattern.pattern.length;
}

/**
 * Decide the status of every class in the stylesheets. `stylesheets`,
 * `sources`, and `libraries` are { file/name, text } lists (libraries are
 * named by package). Returns counts plus the unused, dynamic, library, and
 * unparsed lists; each unused class lists its rules, marked dead when every
 * selector in the rule contains an unused class, partly dead otherwise.
 */
export function analyzeUnusedClasses({ stylesheets = [], sources = [], libraries = [], tests = [] } = {}) {
  const { rules, classRules, unparsed } = collectStylesheetClasses(stylesheets);

  const sourceTokens = new Set();
  for (const { text } of sources) {
    for (const match of text.matchAll(tokenPattern)) sourceTokens.add(match[0]);
  }
  const patterns = findDynamicPatterns(sources);

  const statuses = new Map();
  const dynamicByClass = new Map();
  const unresolved = [];
  for (const name of classRules.keys()) {
    if (sourceTokens.has(name)) {
      statuses.set(name, "used");
      continue;
    }
    const pattern = patterns.find((candidate) => patternMatches(candidate, name));
    if (pattern) {
      statuses.set(name, "dynamic");
      dynamicByClass.set(name, pattern);
    } else {
      unresolved.push(name);
    }
  }

  const libraryByClass = new Map();
  for (const name of unresolved) {
    const pattern = wholeTokenPattern(name);
    const found = libraries.find((library) => library.text.includes(name) && pattern.test(library.text));
    if (found) {
      statuses.set(name, "library");
      libraryByClass.set(name, found.name);
    } else {
      statuses.set(name, "unused");
    }
  }

  const ruleReports = new Map();
  for (const [key, rule] of rules) {
    const removableSelectors = rule.entries
      .filter((entry) => entry.classes.some((name) => statuses.get(name) === "unused"))
      .map((entry) => entry.text);
    const dead = removableSelectors.length === rule.entries.length && rule.entries.length > 0;
    ruleReports.set(key, { file: rule.file, line: rule.line, selector: rule.selector, dead, removableSelectors });
  }

  const byName = (a, b) => (a.name < b.name ? -1 : a.name > b.name ? 1 : 0);
  const unused = [...classRules.keys()]
    .filter((name) => statuses.get(name) === "unused")
    .sort()
    .map((name) => ({ name, rules: [...classRules.get(name)].map((key) => ruleReports.get(key)), namedInTests: namedIn(tests, name) }));
  const dynamic = [...dynamicByClass.keys()]
    .map((name) => ({ name, ...dynamicByClass.get(name) }))
    .sort(byName);
  const library = [...libraryByClass.keys()]
    .map((name) => ({ name, package: libraryByClass.get(name) }))
    .sort(byName);
  const countStatus = (status) => [...statuses.values()].filter((value) => value === status).length;

  return {
    counts: {
      total: statuses.size,
      used: countStatus("used"),
      dynamic: countStatus("dynamic"),
      library: countStatus("library"),
      unused: countStatus("unused"),
    },
    unused,
    dynamic,
    library,
    unparsed,
  };
}

/** file:line of the first whole-token mention of `name` in each file. */
function namedIn(files, name) {
  const pattern = wholeTokenPattern(name);
  const found = [];
  for (const { file, text } of files) {
    if (!text.includes(name)) continue;
    const match = pattern.exec(text);
    if (match) found.push(`${file}:${lineAt(text, match.index)}`);
  }
  return found;
}

/** Render an analyzeUnusedClasses result as the human-readable report. */
export function formatUnusedReport(result) {
  const { counts } = result;
  const lines = [
    "Unused CSS classes in the app stylesheet",
    `Classes: ${counts.total} total — ${counts.used} used, ${counts.dynamic} dynamic, ${counts.library} library, ${counts.unused} unused`,
  ];

  if (result.unused.length) {
    lines.push("", "Unused classes by file:");
    const byFile = new Map();
    for (const { name, rules, namedInTests } of result.unused) {
      for (const rule of rules) {
        if (!byFile.has(rule.file)) byFile.set(rule.file, []);
        byFile.get(rule.file).push({ name, rule, namedInTests });
      }
    }
    for (const [file, entries] of byFile) {
      lines.push("", file);
      for (const { name, rule, namedInTests } of entries) {
        lines.push(`  .${name} — ${file}:${rule.line} ${rule.dead ? "dead" : "partly dead"}: ${rule.selector}`);
        if (!rule.dead && rule.removableSelectors.length) {
          lines.push(`    removable selectors: ${rule.removableSelectors.join(", ")}`);
        }
        if (namedInTests.length) lines.push(`    named in tests (update them too): ${namedInTests.join(", ")}`);
      }
    }
  } else {
    lines.push("", "No unused classes found.");
  }

  if (result.dynamic.length) {
    lines.push("", "Dynamic classes (built by a pattern in source):");
    for (const entry of result.dynamic) {
      lines.push(`  .${entry.name} — ${entry.kind} "${entry.pattern}" in ${entry.file}:${entry.line}`);
    }
  }
  if (result.library.length) {
    lines.push("", "Library classes (emitted by a dependency):");
    for (const entry of result.library) lines.push(`  .${entry.name} — package "${entry.package}"`);
  }
  if (result.unparsed.length) {
    lines.push("", "Unparsed selectors (skipped):");
    for (const entry of result.unparsed) {
      const where = entry.line === null ? entry.file : `${entry.file}:${entry.line}`;
      lines.push(`  ${where} "${entry.selector}" — ${entry.reason}`);
    }
  }
  return `${lines.join("\n")}\n`;
}

function walkFiles(rootDir, relativeDir) {
  const files = [];
  const visit = (dir) => {
    let entries;
    try {
      entries = readdirSync(dir, { withFileTypes: true });
    } catch {
      return;
    }
    for (const entry of entries) {
      if (entry.name === "node_modules" || entry.name === ".git") continue;
      const full = join(dir, entry.name);
      if (entry.isDirectory()) visit(full);
      else if (entry.isFile()) files.push(full.slice(rootDir.length + 1).replace(/\\/g, "/"));
    }
  };
  visit(join(rootDir, relativeDir));
  return files;
}

function collectTests(rootDir) {
  return [...walkFiles(rootDir, "src"), ...walkFiles(rootDir, "tests")]
    .filter(isTestFile)
    .map((file) => ({ file, text: readFileSync(join(rootDir, file), "utf8") }));
}

function collectSources(rootDir) {
  const files = [
    ...walkFiles(rootDir, "src"),
    ...walkFiles(rootDir, "src-tauri/src"),
    ...walkFiles(rootDir, "crates"),
    "index.html",
  ].filter(isSourceFile);
  const sources = [];
  for (const file of files) {
    try {
      sources.push({ file, text: readFileSync(join(rootDir, file), "utf8") });
    } catch {
      // index.html may be absent; other listed files were just walked.
    }
  }
  return sources;
}

/**
 * lucide-react builds each icon's classes at runtime as `lucide-<name>` and
 * `lucide-<alias>` from the icon's data file, so those literals appear in no
 * built file. List them from the icon data instead.
 */
function lucideIconClasses(rootDir) {
  const dir = join(rootDir, "node_modules", "lucide-react", "dist", "esm", "icons");
  let files;
  try {
    files = readdirSync(dir).filter((file) => file.endsWith(".mjs"));
  } catch {
    return "";
  }
  const classes = [];
  for (const file of files) {
    let text;
    try {
      text = readFileSync(join(dir, file), "utf8");
    } catch {
      continue;
    }
    const name = text.match(/\bname: "([a-z0-9-]+)"/)?.[1];
    if (name) classes.push(`lucide-${name}`);
    const aliases = text.match(/\baliases: \[([^\]]*)\]/)?.[1] ?? "";
    for (const alias of aliases.matchAll(/"([a-z0-9-]+)"/g)) classes.push(`lucide-${alias[1]}`);
  }
  return classes.join("\n");
}

function collectLibraries(rootDir) {
  const manifest = JSON.parse(readFileSync(join(rootDir, "package.json"), "utf8"));
  const libraries = [];
  for (const name of Object.keys(manifest.dependencies ?? {})) {
    const texts = [];
    for (const file of walkFiles(rootDir, join("node_modules", name))) {
      if (!libraryFilePattern.test(file)) continue;
      try {
        texts.push(readFileSync(join(rootDir, file), "utf8"));
      } catch {
        // Skip an unreadable built file; the rest of the package still counts.
      }
    }
    if (name === "lucide-react") texts.push(lucideIconClasses(rootDir));
    if (texts.length) libraries.push({ name, text: texts.join("\n") });
  }
  return libraries;
}

export function main(argv = process.argv.slice(2)) {
  const args = new Set(argv);
  for (const arg of args) {
    if (arg !== "--json" && arg !== "--help" && arg !== "-h") {
      throw new Error(`unknown argument "${arg}" (usage: pnpm css:unused [--json])`);
    }
  }
  if (args.has("--help") || args.has("-h")) {
    console.log("Usage: pnpm css:unused [--json]\n\nReport classes in src/styles.css (with its @imports) that no source file or direct dependency seems to emit. Report-only: deletes nothing. Exits 0, or 2 on a usage or I/O error.");
    return 0;
  }
  const rootDir = process.cwd();
  const stylesheets = expandStylesheet("src/styles.css", (file) => readFileSync(join(rootDir, file), "utf8"));
  const result = analyzeUnusedClasses({
    stylesheets,
    sources: collectSources(rootDir),
    libraries: collectLibraries(rootDir),
    tests: collectTests(rootDir),
  });
  console.log(args.has("--json") ? JSON.stringify(result, null, 2) : formatUnusedReport(result).trimEnd());
  return 0;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  try {
    process.exitCode = main();
  } catch (error) {
    console.error(`css-unused: ${firstLine(error?.message ?? error)}`);
    process.exitCode = 2;
  }
}
