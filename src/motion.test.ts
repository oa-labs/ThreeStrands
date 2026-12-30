import { readdirSync } from "node:fs";
import postcss, { type AtRule } from "postcss";
import { describe, expect, it } from "vitest";
import { readStylesheet } from "./test/readStylesheet";

const css = postcss.parse(readStylesheet("src/styles.css"));
const landscapeAnimations = new Set<string>();
for (const file of [
  "src/styles/inboxZero.css",
  ...readdirSync("src/styles/landscapes")
    .filter((name) => name.endsWith(".css"))
    .map((name) => `src/styles/landscapes/${name}`),
]) {
  postcss.parse(readStylesheet(file)).walkAtRules("keyframes", (rule) => {
    landscapeAnimations.add(rule.params.trim());
  });
}

const rootTokens = new Map<string, string>();
css.walkRules(":root", (rule) => rule.walkDecls(/^--/, (declaration) => { rootTokens.set(declaration.prop, declaration.value); }));

/** Durations in a value, in ms, with var() references resolved to their :root token. */
function durationMs(value: string): number[] {
  const resolved = value.replace(/var\((--[\w-]+)\)/g, (reference, name: string) => rootTokens.get(name) ?? reference);
  return [...resolved.matchAll(/(\d*\.?\d+)(ms|s)\b/g)].map(([, amount, unit]) => Number(amount) * (unit === "s" ? 1000 : 1));
}

describe("interface motion", () => {
  it("animates entrances with compositor-only properties", () => {
    const animated = new Set<string>();
    css.walkAtRules("keyframes", (rule) => {
      rule.walkDecls((declaration) => { animated.add(declaration.prop); });
    });
    // Opacity and transform animate without layout or paint work, so an
    // entrance never competes with the reader's input for the main thread.
    expect([...animated].sort()).toEqual(["opacity", "transform"]);
  });

  it("keeps one-shot entrances short and never leaves animated values applied", () => {
    // Decorative Inbox Zero animations never delay controls; browser tests
    // check that each encounter ends and the next one waits before moving.
    css.walkDecls("animation", (declaration) => {
      if (declaration.value.includes("infinite")) return;
      const [duration] = durationMs(declaration.value);
      // A highlight pulse fades out slowly enough to be noticed; it still only animates opacity.
      const name = declaration.value.split(" ")[0] ?? "";
      const limit = landscapeAnimations.has(name) ? 22_000 : /-pulse\b/.test(declaration.value) ? 600 : 200;
      expect(duration, declaration.parent?.toString()).toBeLessThanOrEqual(limit);
      // `both`/`forwards` would pin the final keyframe (e.g. a transform)
      // onto the element after the entrance, changing stacking contexts.
      expect(declaration.value).not.toMatch(/\b(both|forwards)\b/);
    });
  });

  it("turns off animations and transitions when the OS asks to reduce motion", () => {
    let override: AtRule | undefined;
    css.walkAtRules("media", (rule) => {
      if (rule.params.includes("prefers-reduced-motion: reduce")) override = rule;
    });
    expect(override).toBeDefined();
    const declarations = new Map<string, string>();
    override!.walkDecls((declaration) => { declarations.set(declaration.prop, declaration.value); });
    expect(declarations.get("animation-duration")).toMatch(/!important|^0/);
    expect(declarations.get("transition-duration")).toMatch(/!important|^0/);
  });
});
