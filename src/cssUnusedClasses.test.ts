import { readFileSync, readdirSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";
import {
  analyzeUnusedClasses,
  expandStylesheet,
  formatUnusedReport,
  isSourceFile,
  isTestFile,
} from "../scripts/css-unused-classes.mjs";

const stylesheet = (text: string) => [{ file: "src/styles/fixture.css", text }];
const source = (text: string, file = "src/fixture.tsx") => [{ file, text }];

describe("analyzeUnusedClasses", () => {
  it("matches whole tokens only, in both directions", () => {
    const css = ".btn {}\n.btn-icon {}";

    const iconOnly = analyzeUnusedClasses({
      stylesheets: stylesheet(css),
      sources: source('const className = "btn-icon";'),
    });
    expect(iconOnly.counts).toMatchObject({ total: 2, used: 1, unused: 1 });
    expect(iconOnly.unused.map((entry) => entry.name)).toEqual(["btn"]);

    const btnOnly = analyzeUnusedClasses({
      stylesheets: stylesheet(css),
      sources: source('const className = "btn";'),
    });
    expect(btnOnly.counts).toMatchObject({ total: 2, used: 1, unused: 1 });
    expect(btnOnly.unused.map((entry) => entry.name)).toEqual(["btn-icon"]);
  });

  it("collects classes inside :not(), :is(), and :has()", () => {
    const result = analyzeUnusedClasses({
      stylesheets: stylesheet(".a:not(.b) {}\n.c:is(.d) {}\n.e:has(> .f) {}"),
      sources: source('const className = "a c e";'),
    });
    expect(result.counts).toMatchObject({ total: 6, used: 3, unused: 3 });
    expect(result.unused.map((entry) => entry.name)).toEqual(["b", "d", "f"]);
  });

  it("marks classes built by dynamic prefix and suffix patterns", () => {
    const templateAndConcat = analyzeUnusedClasses({
      stylesheets: stylesheet(".calendar-day {}\n.btn-active {}\n.note-pinned {}\n.tag-selected {}"),
      sources: source('const a = `calendar-${kind}`;\nconst b = `${base}-active`;\nconst c = "note-" + kind;\nconst d = kind + "-pinned";'),
    });
    // .tag-selected matches no pattern in this source.
    const byName = new Map(templateAndConcat.dynamic.map((entry) => [entry.name, entry]));
    expect(templateAndConcat.counts).toMatchObject({ dynamic: 3, unused: 1 });
    expect(byName.get("calendar-day")).toMatchObject({ kind: "prefix", pattern: "calendar-", file: "src/fixture.tsx", line: 1 });
    expect(byName.get("btn-active")).toMatchObject({ kind: "suffix", pattern: "-active", line: 2 });
    expect(byName.get("note-pinned")).toMatchObject({ kind: "prefix", pattern: "note-", line: 3 });
    expect(templateAndConcat.unused.map((entry) => entry.name)).toEqual(["tag-selected"]);
  });

  it("marks a class matched by a suffix concatenation pattern", () => {
    const result = analyzeUnusedClasses({
      stylesheets: stylesheet(".item-selected {}"),
      sources: source('const className = "item" + "-selected";'),
    });
    expect(result.dynamic).toEqual([
      expect.objectContaining({ name: "item-selected", kind: "suffix", pattern: "-selected" }),
    ]);
    expect(result.counts.unused).toBe(0);
  });

  it("prefers a literal use over a dynamic pattern", () => {
    const result = analyzeUnusedClasses({
      stylesheets: stylesheet(".calendar-day {}"),
      sources: source('const a = "calendar-day"; const b = `calendar-${kind}`;'),
    });
    expect(result.counts).toMatchObject({ used: 1, dynamic: 0 });
  });

  it("finds library classes as whole tokens in dependency text", () => {
    const result = analyzeUnusedClasses({
      stylesheets: stylesheet(".lib-only {}\n.lib-extra {}"),
      sources: [],
      libraries: [{ name: "some-lib", text: 'const className = "lib-only lib-extra-token";' }],
    });
    expect(result.counts).toMatchObject({ library: 1, unused: 1 });
    expect(result.library).toEqual([{ name: "lib-only", package: "some-lib" }]);
    expect(result.unused.map((entry) => entry.name)).toEqual(["lib-extra"]);
  });

  it("does not let a dynamic pattern claim a library class", () => {
    const result = analyzeUnusedClasses({
      stylesheets: stylesheet(".calendar-day {}"),
      sources: source('const className = `calendar-${kind}`;'),
      libraries: [{ name: "some-lib", text: "calendar-day" }],
    });
    expect(result.counts).toMatchObject({ dynamic: 1, library: 0 });
  });

  it("distinguishes dead and partly dead rules", () => {
    const result = analyzeUnusedClasses({
      stylesheets: stylesheet(".gone {}\n.gone, .also-gone {}\n.gone, .present {}"),
      sources: source('const className = "present";'),
    });
    const gone = result.unused.find((entry) => entry.name === "gone");
    expect(gone?.rules).toHaveLength(3);
    expect(gone?.rules.map((rule) => rule.dead)).toEqual([true, true, false]);
    expect(gone?.rules[2]?.removableSelectors).toEqual([".gone"]);
    expect(gone?.rules[0]).toMatchObject({ file: "src/styles/fixture.css", line: 1, selector: ".gone" });

    const alsoGone = result.unused.find((entry) => entry.name === "also-gone");
    expect(alsoGone?.rules).toEqual([
      expect.objectContaining({ dead: true, removableSelectors: [".gone", ".also-gone"] }),
    ]);
  });

  it("flags unused classes that a test names, without counting tests as use", () => {
    const result = analyzeUnusedClasses({
      stylesheets: stylesheet(".gone {}\n.quiet {}"),
      sources: [],
      tests: [{ file: "src/Thing.test.ts", text: 'import x;\nexpect(px(".gone")).toBe(13);\nconst y = "gone-ish";' }],
    });
    expect(result.counts.unused).toBe(2);
    expect(result.unused.find((entry) => entry.name === "gone")?.namedInTests).toEqual(["src/Thing.test.ts:2"]);
    expect(result.unused.find((entry) => entry.name === "quiet")?.namedInTests).toEqual([]);
    expect(formatUnusedReport(result)).toContain("named in tests (update them too): src/Thing.test.ts:2");
  });

  it("reports an unparsable selector without crashing", () => {
    const result = analyzeUnusedClasses({
      stylesheets: stylesheet(".ok {}\n.bad:: {}"),
      sources: source('const className = "ok";'),
    });
    expect(result.counts).toMatchObject({ total: 1, used: 1 });
    expect(result.unparsed).toEqual([
      expect.objectContaining({ file: "src/styles/fixture.css", line: 2 }),
    ]);
    expect(result.unparsed[0]?.reason).toBeTruthy();
  });

  it("reports an unparsable stylesheet without crashing", () => {
    const result = analyzeUnusedClasses({
      stylesheets: [{ file: "src/styles/broken.css", text: ".a { color: red;" }],
      sources: [],
    });
    expect(result.counts.total).toBe(0);
    expect(result.unparsed).toEqual([expect.objectContaining({ file: "src/styles/broken.css", line: null })]);
  });
});

describe("formatUnusedReport", () => {
  it("prints counts, grouped unused rules, and dynamic and library sections", () => {
    const report = formatUnusedReport(
      analyzeUnusedClasses({
        stylesheets: stylesheet(".gone {}\n.gone, .present {}\n.calendar-day {}\n.lib-only {}"),
        sources: source('const a = "present"; const b = `calendar-${kind}`;'),
        libraries: [{ name: "some-lib", text: "lib-only" }],
      }),
    );
    expect(report).toContain("4 total");
    expect(report).toContain("src/styles/fixture.css");
    expect(report).toContain(".gone — src/styles/fixture.css:1 dead: .gone");
    expect(report).toContain("partly dead: .gone, .present");
    expect(report).toContain("removable selectors: .gone");
    expect(report).toContain('.calendar-day — prefix "calendar-" in src/fixture.tsx:1');
    expect(report).toContain('.lib-only — package "some-lib"');
  });
});

describe("expandStylesheet", () => {
  it("expands imports depth-first and lists each file once", () => {
    const texts = new Map([
      ["src/styles.css", '@import "./styles/a.css";\n@import "./styles/b.css";'],
      ["src/styles/a.css", '@import "./b.css";\n.a {}'],
      ["src/styles/b.css", ".b {}"],
    ]);
    const files = expandStylesheet("src/styles.css", (file) => {
      const text = texts.get(file);
      if (text === undefined) throw new Error(`unexpected read ${file}`);
      return text;
    });
    expect(files.map((entry) => entry.file)).toEqual(["src/styles.css", "src/styles/a.css", "src/styles/b.css"]);
  });
});

describe("isSourceFile", () => {
  it("admits the corpus and excludes tests", () => {
    expect(isSourceFile("index.html")).toBe(true);
    expect(isSourceFile("src/App.tsx")).toBe(true);
    expect(isSourceFile("src-tauri/src/mail/render.rs")).toBe(true);
    expect(isSourceFile("crates/mail-mime/src/lib.rs")).toBe(true);
    expect(isSourceFile("src/App.test.tsx")).toBe(false);
    expect(isSourceFile("src/test/readStylesheet.ts")).toBe(false);
    expect(isSourceFile("src/styles.css")).toBe(false);
    expect(isSourceFile("src-tauri/tests/it.rs")).toBe(false);
    expect(isSourceFile("site/src/page.ts")).toBe(false);
  });
});

describe("isTestFile", () => {
  it("admits frontend tests and test helpers only", () => {
    expect(isTestFile("src/App.test.tsx")).toBe(true);
    expect(isTestFile("src/test/readStylesheet.ts")).toBe(true);
    expect(isTestFile("tests/e2e/compose.spec.ts")).toBe(true);
    expect(isTestFile("src/App.tsx")).toBe(false);
    expect(isTestFile("src/styles.css")).toBe(false);
  });
});

describe("real tree smoke", () => {
  it("runs on the app stylesheet and reports only stylesheet classes", () => {
    const stylesheets = expandStylesheet("src/styles.css", (file) => readFileSync(file, "utf8"));
    expect(stylesheets.map((entry) => entry.file)).toContain("src/styles/calendar.css");

    const walk = (dir: string): string[] =>
      readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
        if (entry.name === "node_modules") return [];
        const path = join(dir, entry.name);
        return entry.isDirectory() ? walk(path) : [path];
      });
    const sources = [...walk("src"), ...(readdirSync(".").includes("index.html") ? ["index.html"] : [])]
      .map((file) => file.replaceAll("\\", "/"))
      .filter(isSourceFile)
      .map((file) => ({ file, text: readFileSync(file, "utf8") }));

    const result = analyzeUnusedClasses({ stylesheets, sources, libraries: [] });
    expect(result.counts.total).toBeGreaterThan(0);
    expect(result.counts.used + result.counts.dynamic + result.counts.library + result.counts.unused).toBe(
      result.counts.total,
    );

    const joined = stylesheets.map((entry) => entry.text).join("\n");
    const reported = [
      ...result.unused.map((entry) => entry.name),
      ...result.dynamic.map((entry) => entry.name),
      ...result.library.map((entry) => entry.name),
    ];
    for (const name of reported) expect(joined).toContain(`.${name}`);
  });
});
