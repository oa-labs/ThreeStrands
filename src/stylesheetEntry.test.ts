import { readdirSync, readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const entry = readFileSync("src/styles.css", "utf8").replace(/\r\n/g, "\n");
// The form src/test/readStylesheet.ts expands, so style tests see every partial.
const importLine = /^@import "\.\/(.+)";$/;

describe("stylesheet entry", () => {
  it("holds only imports, after its header comment", () => {
    const body = entry.replace(/^\/\*[\s\S]*?\*\/\n/, "").trimEnd().split("\n");
    expect(body.filter((line) => !importLine.test(line))).toEqual([]);
  });

  it("imports every partial in src/styles exactly once", () => {
    const imported = entry.split("\n").flatMap((line) => line.match(importLine)?.[1] ?? []).filter((path) => path.startsWith("styles/"));
    const partials = readdirSync("src/styles", { recursive: true, encoding: "utf8" })
      .filter((name) => name.endsWith(".css"))
      .map((name) => `styles/${name.replace(/\\/g, "/")}`);
    expect([...imported].sort()).toEqual([...partials].sort());
    expect(new Set(imported).size).toBe(imported.length);
  });

  it("keeps imports out of the partials, where CSS would ignore them after the first rule", () => {
    const nested = readdirSync("src/styles", { recursive: true, encoding: "utf8" })
      .filter((name) => name.endsWith(".css") && /^@import\b/m.test(readFileSync(`src/styles/${name}`, "utf8")));
    expect(nested).toEqual([]);
  });
});
