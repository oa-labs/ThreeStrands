import { readdirSync, readFileSync } from "node:fs";
import { resolve } from "node:path";
import postcss, { type Declaration, type Rule } from "postcss";
import { describe, expect, it } from "vitest";
import { readStylesheet } from "./test/readStylesheet";
import type { RightWorkspace } from "./useWorkspaces";

const css = postcss.parse(readStylesheet("src/styles.css"));

/** Custom properties declared on the base :root rule. */
const rootTokens = new Map<string, string>();
css.walkRules(":root", (rule) => rule.walkDecls(/^--/, (declaration) => { rootTokens.set(declaration.prop, declaration.value); }));

/** Declarations outside :root token definitions, where components set type. */
function componentDeclarations(property: string) {
  const declarations: Declaration[] = [];
  css.walkDecls(property, (declaration) => {
    if ((declaration.parent as Rule).selector?.startsWith(":root")) return;
    declarations.push(declaration);
  });
  return declarations;
}

function describeDeclaration(declaration: Declaration) {
  return `${(declaration.parent as Rule).selector.replace(/\s+/g, " ")} { ${declaration.prop}: ${declaration.value}${declaration.important ? " !important" : ""} }`;
}

function offending(property: string, allowed: RegExp) {
  return componentDeclarations(property).filter((declaration) => declaration.important || !allowed.test(declaration.value)).map(describeDeclaration);
}

/** Pixel size of a type role at the default reader scale. */
function rolePx(role: string) {
  const step = /^var\((--type-[a-z-]+)\)$/.exec(rootTokens.get(role) ?? "")?.[1];
  const px = /calc\((\d+)px \* var\(--font-scale\)\)/.exec(rootTokens.get(step ?? "") ?? "")?.[1];
  return Number(px);
}

function sizeOf(selector: string) {
  let value: string | undefined;
  css.walkRules((rule) => {
    if (rule.selectors.includes(selector)) rule.walkDecls("font-size", (declaration) => { value = declaration.value; });
  });
  return /^var\((--text-[a-z-]+)\)$/.exec(value ?? "")?.[1];
}

const roles = [...rootTokens.keys()].filter((name) => name.startsWith("--text-"));

describe("type roles", () => {
  it("keeps the member dialog's hints and relationship evidence smaller than its UI text", () => {
    const px = (selector: string) => rolePx(sizeOf(selector)!);
    const body = px(".contact-member-name");
    expect(px(".contact-member-modal")).toBe(body);
    expect(px(".contact-member-hint")).toBeLessThan(body);
    for (const selector of [".contact-member-email", ".contact-member-reason", ".contact-member-evidence"]) {
      expect(px(selector), selector).toBeLessThan(px(".contact-member-hint"));
    }
  });

  it("defines every role from one of the nine scaled size steps", () => {
    expect(roles.length).toBeGreaterThan(0);
    for (const role of roles) {
      expect(rootTokens.get(role), role).toMatch(/^var\(--type-[a-z-]+\)$/);
      expect(rolePx(role), role).toBeGreaterThan(0);
    }
  });

  it("orders the roles from page title down to micro text", () => {
    const order = ["--text-page-title", "--text-pane-title", "--text-card-title", "--text-body", "--text-secondary", "--text-meta", "--text-micro"];
    const sizes = order.map(rolePx);
    for (let index = 1; index < sizes.length; index += 1) {
      const current = sizes[index];
      const previous = sizes[index - 1];
      if (current === undefined || previous === undefined) throw new Error("expected role sizes");
      expect(current, order[index]).toBeLessThan(previous);
    }
    expect(rolePx("--text-reading")).toBeGreaterThan(rolePx("--text-body"));
    expect(rolePx("--text-label")).toBe(rolePx("--text-meta"));
  });

  it("ranks heading levels so h1 is the largest", () => {
    const sizes = ["h1", "h2", "h3", "h4"].map((selector) => rolePx(sizeOf(selector)!));
    for (let index = 1; index < sizes.length; index += 1) {
      const current = sizes[index];
      const previous = sizes[index - 1];
      if (current === undefined || previous === undefined) throw new Error("expected heading sizes");
      expect(current, `h${index + 1}`).toBeLessThan(previous);
    }
  });
});

describe("component typography", () => {
  it("gives Agents body text a larger size than its hints, and hints larger than its badges", () => {
    const px = (selector: string) => rolePx(sizeOf(selector)!);
    const body = px(".agents-workspace");
    for (const selector of [".assistant-config-head strong", ".assistant-card-headline", ".assistant-takeaways"]) expect(px(selector), selector).toBe(body);
    const secondary = px(".agent-hint");
    expect(secondary).toBeLessThan(body);
    for (const selector of [".assistant-proposal-subline", ".assistant-card-reason", ".assistant-card-preview"]) expect(px(selector), selector).toBe(secondary);
    for (const selector of [".assistant-count-badge", ".assistant-kind-badge", ".assistant-deadline-badge"]) expect(px(selector), selector).toBeLessThan(secondary);
  });

  it("sizes text only by role, never by a raw value or size step", () => {
    // Avatar initials follow the circle they sit in rather than the reader's text size.
    expect(offending("font-size", /^(var\(--text-[a-z-]+\)|inherit|calc\(var\(--avatar-size\) \* [\d.]+\))$/)).toEqual([]);
    for (const declaration of componentDeclarations("font-size")) {
      const role = /^var\((--text-[a-z-]+)\)$/.exec(declaration.value)?.[1];
      if (role) expect(roles, describeDeclaration(declaration)).toContain(role);
    }
  });

  it("lets authored text show italics even in a chosen font without an italic face", () => {
    // The root turns synthesis off for UI chrome; the editor must re-allow slanting,
    // or Mod+I inserts <i> that renders upright in fonts like Tahoma.
    expect(componentDeclarations("font-synthesis").map(describeDeclaration)).toEqual([".compose-body { font-synthesis: style }"]);
  });

  it("uses size steps only to define roles", () => {
    const stepUses: string[] = [];
    css.walkDecls((declaration) => {
      if (!declaration.value.includes("var(--type-")) return;
      if (declaration.prop.startsWith("--text-") && (declaration.parent as Rule).selector === ":root") return;
      stepUses.push(describeDeclaration(declaration));
    });
    expect(stepUses).toEqual([]);
  });

  it("uses the weight, leading, tracking, and font family tokens", () => {
    expect(offending("font-weight", /^(var\(--weight-[a-z]+\)|inherit)$/)).toEqual([]);
    expect(offending("line-height", /^(var\(--leading-[a-z]+\)|0|normal|inherit)$/)).toEqual([]);
    expect(offending("letter-spacing", /^(var\(--tracking-[a-z]+\)|normal|inherit)$/)).toEqual([]);
    expect(offending("font-family", /^(var\(--font-(family|mono)\)|inherit)$/)).toEqual([]);
    // The shorthand would hide a raw size or family from the checks above.
    expect(offending("font", /^inherit$/)).toEqual([]);
  });

  it("keeps the four weights at standard values every font can render", () => {
    expect(["regular", "medium", "semibold", "bold"].map((name) => rootTokens.get(`--weight-${name}`))).toEqual(["400", "500", "600", "700"]);
  });

  it("uppercases text only in the section and field label recipes", () => {
    const recipes = componentDeclarations("text-transform").filter((declaration) => declaration.value === "uppercase").map((declaration) => declaration.parent as Rule);
    expect(recipes).toHaveLength(2);
    const [section, field] = recipes;
    if (!section || !field) throw new Error("expected uppercase recipes");
    expect(section.selectors).toContain(".eyebrow");
    expect(field.selectors).toContain(".contact-editor-grid label");
    for (const recipe of recipes) {
      const value = (property: string) => recipe.nodes.find((node): node is Declaration => node.type === "decl" && node.prop === property)?.value;
      expect(value("font-size")).toBe("var(--text-label)");
      expect(value("letter-spacing")).toBe("var(--tracking-wide)");
    }
    expect(section.nodes.some((node) => node.type === "decl" && node.prop === "font-weight" && node.value === "var(--weight-semibold)")).toBe(true);
    // Field labels wrap inputs that inherit their weight.
    expect(field.nodes.some((node) => node.type === "decl" && node.prop === "font-weight" && node.value === "var(--weight-regular)")).toBe(true);
  });

  it("leaves label type to the recipes instead of per-rule overrides", () => {
    const labelSelectors = new Set(componentDeclarations("text-transform")
      .filter((declaration) => declaration.value === "uppercase")
      .flatMap((declaration) => (declaration.parent as Rule).selectors));
    const overrides: string[] = [];
    css.walkRules((rule) => {
      if (rule.nodes.some((node) => node.type === "decl" && node.prop === "text-transform" && node.value === "uppercase")) return;
      if (!rule.selectors.some((selector) => labelSelectors.has(selector))) return;
      rule.walkDecls(/^(font-size|font-weight|letter-spacing)$/, (declaration) => { overrides.push(describeDeclaration(declaration)); });
    });
    expect(overrides).toEqual([]);
  });

  it("uses context-panel type roles for proposed times instead of the inherited shell size", () => {
    expect(sizeOf(".proposed-times")).toBe("--text-secondary");
    expect(sizeOf(".context-row-title")).toBe("--text-secondary");
    expect(sizeOf(".context-row-detail")).toBe("--text-meta");
    expect(sizeOf(".context-status")).toBe("--text-meta");
    expect(sizeOf(".context-section-note")).toBe("--text-meta");
    expect(sizeOf(".proposed-times-zone select")).toBe("--text-control");
    expect(sizeOf(".proposed-time-detail")).toBe("--text-meta");
  });

  it("sets a day's event cards in context-panel roles rather than the inherited shell size", () => {
    // The preview shows in the context panel's That Day section and in meeting cards, neither of which sets a size.
    for (const selector of [".slot-day-preview", ".slot-day-rows"]) expect(sizeOf(selector), selector).toBe("--text-secondary");
    for (const selector of [".slot-day-meta", ".slot-day-detail", ".slot-day-break"]) expect(sizeOf(selector), selector).toBe("--text-meta");
    // Show Full Day keeps the link's control size, like the panel's "Show more".
    expect(sizeOf(".slot-day-preview > .btn-link")).toBeUndefined();
    expect(sizeOf(".btn-link")).toBe("--text-control");
  });

  it("uses UI text for the planning inbox and control text for its four filters", () => {
    expect(sizeOf(".planning-inbox")).toBe("--text-body");
    expect(sizeOf(".planning-inbox-tab")).toBe("--text-control");
    expect(sizeOf(".today-work .context-row-title")).toBe("--text-body");
    expect(sizeOf(".today-work .context-row-detail")).toBe("--text-meta");
    const titleOrder: string[] = [];
    css.walkRules((rule) => {
      if (rule.selectors.includes(".today-column .context-row-title") || rule.selectors.includes(".today-work .context-row-title")) titleOrder.push(rule.selector);
    });
    expect(titleOrder).toEqual([".today-column .context-row-title", ".today-work .context-row-title"]);
  });

  it("gives new settings content a UI default and keeps hints quieter than body text", () => {
    // Missing declarations used to pass token validation and inherit the larger shell size.
    expect(sizeOf(".settings-panel")).toBe("--text-body");
    expect(sizeOf(".settings-section p.settings-hint")).toBe("--text-secondary");
    expect(sizeOf(".sending-identity-detail")).toBe("--text-meta");
    expect(sizeOf(".settings-section p.form-error")).toBe("--text-secondary");
    const subsection = css.nodes.filter((node): node is Rule => node.type === "rule" && node.selectors.includes(".account-card .settings-subsection"));
    expect(subsection).toHaveLength(1);
    const firstSubsection = subsection[0];
    expect(firstSubsection).toBeDefined();
    if (!firstSubsection) throw new Error("expected settings subsection");
    expect(firstSubsection.nodes.some((node) => node.type === "decl" && node.prop === "gap" && node.value === "var(--space-3)")).toBe(true);
  });

  it("gives modals and signing settings a UI text default with row addresses subordinate to the section heading", () => {
    const weightOf = (selector: string) => {
      let value: string | undefined;
      css.walkRules((rule) => {
        if (rule.selectors.includes(selector)) rule.walkDecls("font-weight", (declaration) => { value = declaration.value; });
      });
      return value;
    };
    expect(sizeOf(".modal")).toBe("--text-body");
    expect(sizeOf(".signing-settings")).toBe("--text-body");
    expect(sizeOf(".signing-identity-address")).toBe("--text-body");
    expect(rolePx(sizeOf(".signing-identity-address")!)).toBeLessThanOrEqual(rolePx(sizeOf(".signing-settings h4")!));
    expect(weightOf(".signing-identity-address")).toBe("var(--weight-medium)");
    expect(weightOf(".signing-settings h4")).toBe("var(--weight-semibold)");
  });

  it("gives every primary workspace a UI text default rather than the inherited shell size", () => {
    // Keyed by workspace id, so adding a workspace fails type checking until its root is listed here.
    const roots: Record<Exclude<RightWorkspace, null>, string> = {
      today: ".today-workspace",
      week: ".calendar-week",
      tasks: ".tasks-workspace",
      notes: ".notes-workspace",
      contacts: ".contacts-workspace",
      files: ".files-workspace",
      agents: ".agents-workspace",
    };
    const components = readdirSync(resolve("src")).filter((name) => name.endsWith(".tsx") && !name.includes(".test.")).map((name) => readFileSync(resolve("src", name), "utf8")).join("\n");
    for (const [workspace, selector] of Object.entries(roots)) {
      expect(components, `${workspace} renders ${selector}`).toMatch(new RegExp(`className=[{"\`]+${selector.slice(1)}[\\s"\`$]`));
      expect(sizeOf(selector), `${workspace} (${selector})`).toBe("--text-body");
    }
  });

  it("sets every pane empty-state message in default UI text rather than the inherited shell size", () => {
    for (const selector of [".reader-empty p", ".contacts-empty-state p"]) expect(sizeOf(selector), selector).toBe("--text-body");
  });

  it("sets a collapsed message row at the expanded header's sizes rather than the inherited shell size", () => {
    expect(sizeOf(".message-card-toggle")).toBe(sizeOf(".message-header-details"));
    expect(sizeOf(".message-card-snippet")).toBe(sizeOf(".thread-snippet"));
    expect(sizeOf(".message-card-toggle time")).toBe("--text-meta");
  });

  it("sets inline confirmations in default UI text with no browser paragraph margins, wherever they appear", () => {
    expect(sizeOf(".settings-inline-confirm p")).toBe("--text-body");
    let margin: string | undefined;
    css.walkRules(".settings-inline-confirm p", (rule) => rule.walkDecls("margin", (declaration) => { margin = declaration.value; }));
    expect(margin).toBe("0");
    // Block content (a list, details) can't sit in a p, so detail and body text are divs that get the same text and margin.
    for (const selector of [".settings-inline-confirm-body", ".settings-inline-confirm-detail"]) {
      let divMargin: string | undefined;
      css.walkRules((rule) => { if (rule.selector.includes(selector)) rule.walkDecls("margin", (declaration) => { divMargin = declaration.value; }); });
      expect(divMargin, selector).toBe("0");
    }
  });

  it("keeps file browsing at the email list's UI size with quieter metadata and the shared section label", () => {
    const emailSize = sizeOf(".thread-subject");
    for (const selector of [".file-list-select", ".file-list-name strong", ".file-detail-name"]) {
      expect(sizeOf(selector), selector).toBe(emailSize);
    }
    expect(rolePx(sizeOf(".file-detail-meta")!)).toBeLessThan(rolePx(emailSize!));
    expect(rolePx(sizeOf(".file-list-sender")!)).toBeLessThan(rolePx(emailSize!));
    expect(sizeOf(".context-section-header h3")).toBe("--text-label");
  });

  it("sets Today's rows a step above the email list, with details at the list's title size", () => {
    const emailSize = sizeOf(".thread-subject");
    expect(sizeOf(".today-column .context-row-title")).toBe("--text-card-title");
    expect(rolePx(sizeOf(".today-column .context-row-title")!)).toBeGreaterThan(rolePx(emailSize!));
    expect(rolePx(sizeOf(".context-row-title")!)).toBeLessThan(rolePx(emailSize!));
    for (const selector of [".today-column .context-row-detail", ".today-column .context-row-date"]) {
      expect(sizeOf(selector), selector).toBe(emailSize);
      expect(rolePx(sizeOf(selector)!), selector).toBeGreaterThan(rolePx(sizeOf(".context-row-detail")!));
    }
    expect(sizeOf(".context-section-header h3")).toBe("--text-label");
  });

  it("keeps the micro size for badges, key hints, and dense calendar blocks", () => {
    const micro = componentDeclarations("font-size").filter((declaration) => declaration.value === "var(--text-micro)");
    expect(micro.length).toBeGreaterThan(0);
    for (const declaration of micro) {
      expect(describeDeclaration(declaration)).toMatch(/badge|count|kbd|calendar-schedule-event-tight|calendar-date-tile/);
    }
  });
});

describe("component source", () => {
  it("leaves type to the stylesheet instead of inline styles", () => {
    const dir = resolve(process.cwd(), "src");
    const inline: string[] = [];
    for (const file of readdirSync(dir).filter((name) => name.endsWith(".tsx") && !name.includes(".test."))) {
      const source = readFileSync(resolve(dir, file), "utf8");
      for (const match of source.matchAll(/\b(fontSize|fontWeight|lineHeight|letterSpacing)\s*:|var\(--type-/g)) {
        const line = source.slice(0, match.index).split("\n").length;
        inline.push(`${file}:${line}`);
      }
    }
    // The reader's minimum email size is the one inline exception, and it still floors at the reading role.
    expect(inline.filter((location) => !location.startsWith("SafeMessage.tsx:"))).toEqual([]);
  });
});
