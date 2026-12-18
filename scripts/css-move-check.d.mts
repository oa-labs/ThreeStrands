export type Specificity = [number, number, number];

export type CssDeclaration = { prop: string; value: string; important: boolean };

export type KeyframeFrame = { selector: string; declarations: CssDeclaration[] };

export type CssUnit = {
  kind: "rule" | "keyframes";
  /** Enclosing @media/@container/@supports chain, or "" at the top level. */
  context: string;
  /** Whitespace-normalized selector; for keyframes, "@keyframes <name>". */
  selector: string;
  /** Individual selectors of the rule's list (empty for keyframes/unparsable). */
  selectors: string[];
  declarations: CssDeclaration[];
  /** Repo-relative stylesheet path, e.g. "src/styles/calendar.css". */
  file: string;
  line: number;
  unparsed?: boolean;
  keyframesName?: string;
  atName?: string;
  frames?: KeyframeFrame[];
};

export type StylesheetFile = { path: string; source: string; lineOffset?: number };

export type UnparsedEntry = {
  file: string;
  line: number | null;
  selector: string | null;
  message: string;
};

export type ParseUnitsResult = { units: CssUnit[]; unparsed: UnparsedEntry[] };

export type ClassCoOccurrence = { file: string; line: number; classes: string[] };

export type UnitRef = {
  kind: "rule" | "keyframes";
  selector: string;
  context: string;
  file: string;
  line: number;
};

export type ConflictTier = "hard" | "co-occur" | "possible";

export type ConflictLocation = { file: string; line: number };

export type Conflict = {
  tier: ConflictTier;
  kind: "cascade" | "keyframes";
  first: { selector: string; work: ConflictLocation; base: ConflictLocation };
  second: { selector: string; work: ConflictLocation; base: ConflictLocation };
  selectorA: string;
  selectorB: string;
  specificity: Specificity | null;
  properties: { a: string; b: string }[];
  evidence: { file: string; line: number; classes: [string, string] } | null;
};

export type Comparison = {
  matchedCount: number;
  onlyBase: UnitRef[];
  onlyWork: UnitRef[];
  flippedPairs: number;
  conflicts: Conflict[];
  unparsed: (UnparsedEntry & { version: "base" | "work" })[];
};

/** Specificity of one selector, or null when it cannot be parsed. */
export function specificityOf(selector: string): Specificity | null;

/** Possible conflicts, one line per pair, grouped under the rule in most of them. */
export function formatReview(conflicts: Conflict[]): string;
/** Whether two property names can set the same longhand under the y44.1 rules. */
export function propertiesOverlap(a: string, b: string): boolean;
/** Whether two selectors provably cannot match the same element (subjects only). */
export function selectorsProvablyDisjoint(a: string, b: string): boolean;
/** Parses ordered stylesheet files into cascade-ordered units; never throws on bad CSS. */
export function parseUnits(files: StylesheetFile[]): ParseUnitsResult;
/**
 * Expands @import lines (readStylesheet semantics) into ordered segments.
 * readSource must return the file text for a repo-relative path or throw.
 */
export function expandStylesheet(
  entryPath: string,
  readSource: (path: string) => string,
): StylesheetFile[];
/** String/template literals in the sources that hold at least two class tokens. */
export function findClassCoOccurrences(
  sources: { file: string; source: string }[],
): ClassCoOccurrence[];
/** Compares base and working-tree units; see css-move-check.mjs for the rules. */
export function compareUnits(
  baseUnits: CssUnit[],
  workUnits: CssUnit[],
  options?: { coOccurrences?: ClassCoOccurrence[] },
): Comparison;
