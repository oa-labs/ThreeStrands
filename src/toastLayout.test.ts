import postcss, { type Rule } from "postcss";
import { describe, expect, it } from "vitest";
import { readStylesheet } from "./test/readStylesheet";

const css = postcss.parse(readStylesheet("src/styles.css"));

function declarations(selector: string) {
  const values = new Map<string, string>();
  css.walkRules((rule: Rule) => {
    if (rule.parent?.type !== "root" || !rule.selectors.includes(selector)) return;
    rule.walkDecls((decl) => { values.set(decl.prop, decl.value); });
  });
  return values;
}

describe("toast layout", () => {
  it("anchors the bottom-left stack to the bottom and lays its toasts out in flow so they cannot overlap", () => {
    const container = declarations(".toast-stack-bottom-left");
    expect(container.get("position")).toBe("fixed");
    expect(container.has("bottom")).toBe(true);
    expect(container.has("left")).toBe(true);
    expect(container.has("top")).toBe(false);
    expect(container.get("flex-direction")).toBe("column");
    expect(declarations(".toast-stack-bottom-left > .toast").get("position")).toBe("static");
  });

  it("keeps the top-right join request from stretching to the bottom edge", () => {
    // Must outrank the base .toast rule's bottom, which comes later.
    const toast = declarations(".toast.enrollment-request-toast");
    expect(toast.has("top")).toBe(true);
    expect(toast.get("bottom")).toBe("auto");
    expect(declarations(".enrollment-request-toast").size).toBe(0);
  });
});
