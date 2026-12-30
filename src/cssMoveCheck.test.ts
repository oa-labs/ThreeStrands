import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import {
  compareUnits,
  formatReview,
  expandStylesheet,
  findClassCoOccurrences,
  parseUnits,
  propertiesOverlap,
  selectorsProvablyDisjoint,
  specificityOf,
} from "../scripts/css-move-check.mjs";
import type { ClassCoOccurrence, Comparison } from "../scripts/css-move-check.mjs";

function parse(css: string, path = "test.css") {
  return parseUnits([{ path, source: css }]);
}

function first<T>(items: T[]): T {
  const item = items[0];
  if (item === undefined) throw new Error("expected at least one item");
  return item;
}

function compare(baseCss: string, workCss: string, coOccurrences?: ClassCoOccurrence[]): Comparison {
  return compareUnits(parse(baseCss).units, parse(workCss).units, { coOccurrences });
}

describe("specificityOf", () => {
  it("counts ids, classes/attributes/pseudo-classes, and types/pseudo-elements", () => {
    expect(specificityOf("#a")).toEqual([1, 0, 0]);
    expect(specificityOf(".a")).toEqual([0, 1, 0]);
    expect(specificityOf("[type=text]")).toEqual([0, 1, 0]);
    expect(specificityOf("div")).toEqual([0, 0, 1]);
    expect(specificityOf("*")).toEqual([0, 0, 0]);
    expect(specificityOf("div.a:hover")).toEqual([0, 2, 1]);
    expect(specificityOf("ul li.active::after")).toEqual([0, 1, 3]);
  });

  it("treats legacy one-colon pseudo-elements as pseudo-elements", () => {
    expect(specificityOf(".a:before")).toEqual([0, 1, 1]);
    expect(specificityOf(".a::before")).toEqual([0, 1, 1]);
    expect(specificityOf(".a:first-line")).toEqual([0, 1, 1]);
  });

  it("counts :where() as zero, arguments included", () => {
    expect(specificityOf(":where(#a .b)")).toEqual([0, 0, 0]);
    expect(specificityOf("div:where(#a)")).toEqual([0, 0, 1]);
  });

  it("counts :is()/:not()/:has()/:matches() as their most specific argument", () => {
    expect(specificityOf(":is(.a, #b)")).toEqual([1, 0, 0]);
    expect(specificityOf(".x:not(.a, #b)")).toEqual([1, 1, 0]);
    expect(specificityOf(":has(> .a)")).toEqual([0, 1, 0]);
    expect(specificityOf(":matches(div)")).toEqual([0, 0, 1]);
    expect(specificityOf(":is(.a .b, .c)")).toEqual([0, 2, 0]);
  });

  it("counts :nth-child() of S as one pseudo-class plus the most specific of S", () => {
    expect(specificityOf(":nth-child(2n)")).toEqual([0, 1, 0]);
    expect(specificityOf(":nth-child(2n of .a)")).toEqual([0, 2, 0]);
    expect(specificityOf(":nth-child(2n of #a, .b)")).toEqual([1, 1, 0]);
    expect(specificityOf("li:nth-last-child(odd of .item)")).toEqual([0, 2, 1]);
  });

  it("returns null for unparsable selectors and selector lists", () => {
    expect(specificityOf("[broken")).toBeNull();
    expect(specificityOf(".a, .b")).toBeNull();
  });
});

describe("propertiesOverlap", () => {
  it("matches identical names", () => {
    expect(propertiesOverlap("color", "color")).toBe(true);
    expect(propertiesOverlap("COLOR", "color")).toBe(true);
    expect(propertiesOverlap("color", "background")).toBe(false);
  });

  it("matches by family prefix, over-broad on purpose", () => {
    expect(propertiesOverlap("border", "border-left-color")).toBe(true);
    expect(propertiesOverlap("margin", "margin-inline")).toBe(true);
    expect(propertiesOverlap("grid", "grid-template-columns")).toBe(true);
    expect(propertiesOverlap("min-width", "min-height")).toBe(true);
    expect(propertiesOverlap("-webkit-transform", "transform")).toBe(true);
    expect(propertiesOverlap("border", "margin")).toBe(false);
  });

  it("matches the design's property groups", () => {
    expect(propertiesOverlap("top", "left")).toBe(true);
    expect(propertiesOverlap("inset", "bottom")).toBe(true);
    expect(propertiesOverlap("font", "line-height")).toBe(true);
    expect(propertiesOverlap("align-items", "justify-items")).toBe(true);
    expect(propertiesOverlap("place-content", "align-content")).toBe(true);
    expect(propertiesOverlap("align-self", "justify-self")).toBe(true);
    expect(propertiesOverlap("row-gap", "column-gap")).toBe(true);
    expect(propertiesOverlap("column-width", "column-count")).toBe(true);
    expect(propertiesOverlap("width", "inline-size")).toBe(true);
    expect(propertiesOverlap("height", "block-size")).toBe(true);
    expect(propertiesOverlap("min-width", "min-inline-size")).toBe(true);
    expect(propertiesOverlap("max-height", "max-block-size")).toBe(true);
  });

  it("lets `all` overlap everything except custom properties", () => {
    expect(propertiesOverlap("all", "color")).toBe(true);
    expect(propertiesOverlap("color", "all")).toBe(true);
    expect(propertiesOverlap("all", "--x")).toBe(false);
    expect(propertiesOverlap("--x", "all")).toBe(false);
  });

  it("overlaps custom properties only with the identical name", () => {
    expect(propertiesOverlap("--x", "--x")).toBe(true);
    expect(propertiesOverlap("--x", "--y")).toBe(false);
    expect(propertiesOverlap("--x", "color")).toBe(false);
  });
});

describe("selectorsProvablyDisjoint", () => {
  it("separates different pseudo-elements, including one having none", () => {
    expect(selectorsProvablyDisjoint(".a::before", ".b::after")).toBe(true);
    expect(selectorsProvablyDisjoint(".a::before", ".b")).toBe(true);
    expect(selectorsProvablyDisjoint(".a:before", ".b")).toBe(true);
    expect(selectorsProvablyDisjoint(".a::before", ".b::before")).toBe(false);
    expect(selectorsProvablyDisjoint(".a", ".b")).toBe(false);
  });

  it("separates different subject type selectors", () => {
    expect(selectorsProvablyDisjoint("div.a", "span.b")).toBe(true);
    // Subjects are .a and .b here: ancestor types do not count.
    expect(selectorsProvablyDisjoint("div .a", "span .b")).toBe(false);
    expect(selectorsProvablyDisjoint("div.a", ".a")).toBe(false);
    expect(selectorsProvablyDisjoint("*.a", "div.a")).toBe(false);
    // Ancestor types do not constrain the subject element.
    expect(selectorsProvablyDisjoint("div .a", "span.a")).toBe(false);
  });

  it("separates equal attributes with different values", () => {
    expect(selectorsProvablyDisjoint('[type="text"]', '[type="number"]')).toBe(true);
    expect(selectorsProvablyDisjoint('[type="text"]', '[type="text"]')).toBe(false);
    expect(selectorsProvablyDisjoint('[type="TEXT" i]', '[type="text"]')).toBe(false);
    expect(selectorsProvablyDisjoint("[disabled]", ".a")).toBe(false);
    expect(selectorsProvablyDisjoint('[type="text"]', "[disabled]")).toBe(false);
  });

  it("never calls unparsable selectors disjoint", () => {
    expect(selectorsProvablyDisjoint("[broken", ".a")).toBe(false);
  });
});

describe("compareUnits conflicts", () => {
  it("flags swapping two equal-specificity rules on the same class as hard", () => {
    const base = ".x { color: red; }\n.x { color: blue; }\n";
    const work = ".x { color: blue; }\n.x { color: red; }\n";
    const result = compare(base, work);
    expect(result.flippedPairs).toBe(1);
    expect(result.conflicts).toHaveLength(1);
    expect(first(result.conflicts).tier).toBe("hard");
    expect(first(result.conflicts).kind).toBe("cascade");
    expect(first(result.conflicts).specificity).toEqual([0, 1, 0]);
    expect(first(result.conflicts).properties).toEqual([{ a: "color", b: "color" }]);
    // first is the earlier-in-base unit (the red rule): base line 1, work line 2.
    expect(first(result.conflicts).first.work).toEqual({ file: "test.css", line: 2 });
    expect(first(result.conflicts).first.base).toEqual({ file: "test.css", line: 1 });
    expect(first(result.conflicts).second.work).toEqual({ file: "test.css", line: 1 });
    expect(first(result.conflicts).second.base).toEqual({ file: "test.css", line: 2 });
  });

  it("ignores the same swap when specificity differs", () => {
    const base = ".x { color: red; }\n#y { color: blue; }\n";
    const work = "#y { color: blue; }\n.x { color: red; }\n";
    const result = compare(base, work);
    expect(result.flippedPairs).toBe(1);
    expect(result.conflicts).toEqual([]);
  });

  it("still flags the swap when one rule sits inside @media", () => {
    const base = ".x { color: red; }\n@media (min-width: 1px) { .x { color: blue; } }\n";
    const work = "@media (min-width: 1px) { .x { color: blue; } }\n.x { color: red; }\n";
    const result = compare(base, work);
    expect(result.flippedPairs).toBe(1);
    expect(result.conflicts).toHaveLength(1);
    expect(first(result.conflicts).tier).toBe("hard");
  });

  it("ignores moving a rule past unrelated rules", () => {
    const base = ".a { color: red; }\n.b { margin: 0; }\n.c { padding: 0; }\n";
    const work = ".b { margin: 0; }\n.c { padding: 0; }\n.a { color: red; }\n";
    const result = compare(base, work);
    expect(result.flippedPairs).toBe(2);
    expect(result.conflicts).toEqual([]);
    expect(result.matchedCount).toBe(3);
  });

  it("reports different classes as possible, upgraded by a co-occurring literal", () => {
    const base = ".alpha { color: red; }\n.beta { color: blue; }\n";
    const work = ".beta { color: blue; }\n.alpha { color: red; }\n";
    const without = compare(base, work);
    expect(without.conflicts).toHaveLength(1);
    expect(first(without.conflicts).tier).toBe("possible");
    expect(first(without.conflicts).evidence).toBeNull();

    const together = compare(base, work, [
      { file: "src/Thing.tsx", line: 7, classes: ["alpha", "beta"] },
    ]);
    expect(first(together.conflicts).tier).toBe("co-occur");
    expect(first(together.conflicts).evidence).toEqual({
      file: "src/Thing.tsx",
      line: 7,
      classes: ["alpha", "beta"],
    });

    const apart = compare(base, work, [
      { file: "src/Thing.tsx", line: 7, classes: ["alpha"] },
      { file: "src/Thing.tsx", line: 9, classes: ["beta", "gamma"] },
    ]);
    expect(first(apart.conflicts).tier).toBe("possible");
  });

  it("ignores swaps whose subjects are provably disjoint", () => {
    const base = "div.a { color: red; }\nspan.b { color: blue; }\n";
    const work = "span.b { color: blue; }\ndiv.a { color: red; }\n";
    expect(compare(base, work).conflicts).toEqual([]);
  });

  it("ignores swaps across different importance", () => {
    const base = ".x { color: red !important; }\n.x { color: blue; }\n";
    const work = ".x { color: blue; }\n.x { color: red !important; }\n";
    expect(compare(base, work).conflicts).toEqual([]);
  });

  it("flags `all` against a normal property on different classes as possible", () => {
    const base = ".alpha { all: unset; }\n.beta { color: red; }\n";
    const work = ".beta { color: red; }\n.alpha { all: unset; }\n";
    const result = compare(base, work);
    expect(result.conflicts).toHaveLength(1);
    expect(first(result.conflicts).tier).toBe("possible");
  });

  it("never conflicts added or edited rules; they are not checked", () => {
    const base = ".a { color: red; }\n.b { color: blue; }\n";
    const work = ".b { color: blue; }\n.a { color: green; }\n.c { color: pink; }\n";
    const result = compare(base, work);
    expect(result.matchedCount).toBe(1);
    expect(result.onlyBase).toHaveLength(1);
    expect(first(result.onlyBase).selector).toBe(".a");
    expect(result.onlyWork).toHaveLength(2);
    expect(result.onlyWork.map((ref) => ref.selector)).toEqual([".a", ".c"]);
    expect(result.flippedPairs).toBe(0);
    expect(result.conflicts).toEqual([]);
  });

  it("flags duplicate keyframes definitions that flip as hard", () => {
    const base = "@keyframes spin { from { opacity: 0; } }\n@keyframes spin { to { opacity: 1; } }\n";
    const work = "@keyframes spin { to { opacity: 1; } }\n@keyframes spin { from { opacity: 0; } }\n";
    const result = compare(base, work);
    expect(result.flippedPairs).toBe(1);
    expect(result.conflicts).toHaveLength(1);
    expect(first(result.conflicts).tier).toBe("hard");
    expect(first(result.conflicts).kind).toBe("keyframes");
  });

  it("ignores a keyframes block moving past an unrelated rule", () => {
    const base = "@keyframes spin { from { opacity: 0; } }\n.a { color: red; }\n";
    const work = ".a { color: red; }\n@keyframes spin { from { opacity: 0; } }\n";
    const result = compare(base, work);
    expect(result.flippedPairs).toBe(1);
    expect(result.conflicts).toEqual([]);
  });

  it("reports unparsable selectors and skips them without crashing", () => {
    // Postcss accepts ".a:"; the selector parser rejects it.
    const base = ".a { color: red; }\n.a: { color: blue; }\n";
    const work = ".a: { color: blue; }\n.a { color: red; }\n";
    const baseParsed = parse(base);
    expect(baseParsed.unparsed).toHaveLength(1);
    expect(baseParsed.units.find((unit) => unit.selector === ".a:")?.unparsed).toBe(true);
    const result = compare(base, work);
    expect(result.flippedPairs).toBe(1);
    expect(result.conflicts).toEqual([]);
    expect(result.unparsed.length).toBeGreaterThanOrEqual(1);
  });
});

describe("expandStylesheet", () => {
  it("splices imports in place and keeps real file and line", () => {
    const filesByPath: Record<string, string> = {
      "src/styles.css": '@import "./a.css";\n.x { color: red; }\n@import "./b.css";\n',
      "src/a.css": ".a { color: blue; }\n",
      "src/b.css": ".b { color: green; }\n",
    };
    const expanded = expandStylesheet("src/styles.css", (path) => {
      const source = filesByPath[path];
      if (source === undefined) throw new Error(`missing ${path}`);
      return source;
    });
    const { units } = parseUnits(expanded);
    expect(units.map((unit) => unit.selector)).toEqual([".a", ".x", ".b"]);
    expect(units[1]).toMatchObject({ file: "src/styles.css", line: 2 });
    expect(units[2]).toMatchObject({ file: "src/b.css", line: 1 });
  });

  it("ignores @import lines that do not match the readStylesheet pattern", () => {
    const expanded = expandStylesheet("src/styles.css", (path) => {
      if (path !== "src/styles.css") throw new Error(`unexpected read ${path}`);
      return '@import url("./a.css");\n.x { color: red; }\n';
    });
    const { units } = parseUnits(expanded);
    expect(units.map((unit) => unit.selector)).toEqual([".x"]);
  });

  it("expands @import lines from CRLF-terminated stylesheets", () => {
    const filesByPath: Record<string, string> = {
      "src/styles.css": '@import "./a.css";\r\n.x { color: red; }\r\n@import "./b.css";\r\n',
      "src/a.css": ".a { color: blue; }\r\n",
      "src/b.css": ".b { color: green; }\r\n",
    };
    const expanded = expandStylesheet("src/styles.css", (path) => {
      const source = filesByPath[path];
      if (source === undefined) throw new Error(`missing ${path}`);
      return source;
    });
    const { units } = parseUnits(expanded);
    expect(units.map((unit) => unit.selector)).toEqual([".a", ".x", ".b"]);
    expect(units[1]).toMatchObject({ file: "src/styles.css", line: 2 });
    expect(units[2]).toMatchObject({ file: "src/b.css", line: 1 });
  });
});

describe("findClassCoOccurrences", () => {
  it("collects class tokens from string and template literals with lines", () => {
    const source = [
      'const a = "alpha beta";',
      "const b = `gamma ${a} delta`;",
      'const c = "solo";',
      "// \"comment words here\"",
      'const d = "it\'s fine";',
    ].join("\n");
    const occurrences = findClassCoOccurrences([{ file: "src/Thing.tsx", source }]);
    expect(occurrences).toContainEqual({ file: "src/Thing.tsx", line: 1, classes: ["alpha", "beta"] });
    expect(occurrences).toContainEqual({ file: "src/Thing.tsx", line: 2, classes: ["gamma", "delta"] });
    expect(occurrences.some((entry) => entry.classes.includes("solo"))).toBe(false);
    expect(occurrences.some((entry) => entry.classes.includes("comment"))).toBe(false);
  });

  it("upgrades a possible conflict when the source literal holds both classes", () => {
    const occurrences = findClassCoOccurrences([
      { file: "src/Thing.tsx", source: 'export const cls = "alpha beta";\n' },
    ]);
    const base = ".alpha { color: red; }\n.beta { color: blue; }\n";
    const work = ".beta { color: blue; }\n.alpha { color: red; }\n";
    const result = compare(base, work, occurrences);
    expect(first(result.conflicts).tier).toBe("co-occur");
    expect(first(result.conflicts).evidence?.file).toBe("src/Thing.tsx");
  });
});

describe("formatReview", () => {
  it("groups possible conflicts under the moved rule, one line per partner", () => {
    const base = ".moved { padding: 1px; }\n.one { padding: 2px; }\n.two { padding-left: 3px; }\n";
    const work = ".one { padding: 2px; }\n.two { padding-left: 3px; }\n.moved { padding: 1px; }\n";
    const result = compare(base, work);
    expect(result.conflicts.map((conflict) => conflict.tier)).toEqual(["possible", "possible"]);
    const lines = formatReview(result.conflicts).split("\n");
    expect(lines).toHaveLength(3);
    expect(lines[0]).toContain(".moved");
    expect(lines[0]).toContain("2 rule(s)");
    expect(lines[1]).toContain(".one");
    expect(lines[2]).toContain(".two");
    expect(lines[2]).toContain("padding / padding-left");
  });
});

describe("real stylesheet smoke", () => {
  it("compares the working-tree stylesheet with itself: no flipped pairs", () => {
    const files = expandStylesheet("src/styles.css", (path) => readFileSync(path, "utf8"));
    const { units } = parseUnits(files);
    expect(units.length).toBeGreaterThan(1000);
    const result = compareUnits(units, units);
    expect(result.flippedPairs).toBe(0);
    expect(result.conflicts).toEqual([]);
    expect(result.onlyBase).toEqual([]);
    expect(result.onlyWork).toEqual([]);
    expect(result.matchedCount).toBe(units.length);
  });
});
