export type StylesheetInput = { file: string; text: string };
export type SourceInput = { file: string; text: string };
export type LibraryInput = { name: string; text: string };
export type ClassStatus = "used" | "dynamic" | "library" | "unused";
export type RuleReport = {
  file: string;
  line: number;
  selector: string;
  dead: boolean;
  removableSelectors: string[];
};
/** namedInTests: file:line where a test names the class; removing its rules means updating those tests. */
export type UnusedClass = { name: string; rules: RuleReport[]; namedInTests: string[] };
export type DynamicClass = {
  name: string;
  kind: "prefix" | "suffix";
  pattern: string;
  file: string;
  line: number;
};
export type LibraryClass = { name: string; package: string };
export type UnparsedSelector = { file: string; line: number | null; selector: string; reason: string };
export type UnusedClassesResult = {
  counts: { total: number; used: number; dynamic: number; library: number; unused: number };
  unused: UnusedClass[];
  dynamic: DynamicClass[];
  library: LibraryClass[];
  unparsed: UnparsedSelector[];
};

export function expandStylesheet(entryFile: string, readText: (file: string) => string): StylesheetInput[];
export function isSourceFile(filePath: string): boolean;
export function isTestFile(filePath: string): boolean;
export function analyzeUnusedClasses(input: {
  stylesheets?: StylesheetInput[];
  sources?: SourceInput[];
  libraries?: LibraryInput[];
  tests?: SourceInput[];
}): UnusedClassesResult;
export function formatUnusedReport(result: UnusedClassesResult): string;
export function main(argv?: string[]): number;
