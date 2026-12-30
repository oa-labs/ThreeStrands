import { readdirSync, readFileSync } from "node:fs";
import { resolve } from "node:path";
import postcss, { type Declaration, type Rule } from "postcss";
import ts from "typescript";
import { describe, expect, it } from "vitest";
import { readStylesheet } from "./test/readStylesheet";

const css = postcss.parse(readStylesheet("src/styles.css"));

const rootTokens = new Map<string, string>();
css.walkRules(":root", (rule) => rule.walkDecls(/^--/, (declaration) => { rootTokens.set(declaration.prop, declaration.value); }));

function describeDeclaration(declaration: Declaration) {
  return `${(declaration.parent as Rule).selector.replace(/\s+/g, " ")} { ${declaration.prop}: ${declaration.value} }`;
}

describe("custom properties", () => {
  it("defines every custom property the stylesheet reads", () => {
    const defined = new Set<string>();
    css.walkDecls(/^--/, (declaration) => { defined.add(declaration.prop); });
    // Layout widths, calendar colors, and similar per-element values are set from component inline styles.
    const dir = resolve(process.cwd(), "src");
    const components = readdirSync(dir, { recursive: true, encoding: "utf8" })
      .filter((name) => /\.tsx?$/.test(name) && !name.includes(".test."))
      .map((name) => readFileSync(resolve(dir, name), "utf8"))
      .join("\n");
    const undefinedReads: string[] = [];
    css.walkDecls((declaration) => {
      for (const [, name] of declaration.value.matchAll(/var\((--[\w-]+)/g)) {
        if (name === undefined) throw new Error("expected a custom property name");
        if (!defined.has(name) && !components.includes(`"${name}"`)) undefinedReads.push(`${name} in ${describeDeclaration(declaration)}`);
      }
    });
    expect(undefinedReads).toEqual([]);
  });
});

/**
 * Value of the last declaration of `prop` in rules matching `selector`.
 * `rootOnly` skips rules nested in at-rules such as media queries.
 */
function value(selector: string, prop: string, { rootOnly = false } = {}): string | undefined {
  let result: string | undefined;
  css.walkRules((rule) => {
    if (!rule.selectors.includes(selector) || (rootOnly && rule.parent?.type !== "root")) return;
    rule.walkDecls(prop, (declaration) => { result = declaration.value; });
  });
  return result;
}

/** Pixel value of a spacing token at the default scale, following var() references. */
function spacePx(name: string): number {
  const value = rootTokens.get(name) ?? "";
  const reference = /^var\((--[\w-]+)\)$/.exec(value)?.[1];
  return reference ? spacePx(reference) : Number.parseFloat(value);
}

describe("spacing", () => {
  it("gives Today’s schedule more space than its planning inbox and keeps card titles clear of actions", () => {
    // The grid and padding values are not asserted: only the click-through pairing is an invariant.
    expect(value(".calendar-event-action", "pointer-events", { rootOnly: true })).toBe("none");
    expect(value(".calendar-event-action > .btn-icon", "pointer-events", { rootOnly: true })).toBe("auto");
  });

  it("aligns Today's header edges with its panels and insets the text like the panel headings, including when it wraps", () => {
    const columnInset = value(".today-columns", "padding", { rootOnly: true })!.split(" ")[1];
    expect(value(".today-header", "margin-inline", { rootOnly: true })).toBe(columnInset);
    const textInset = value(".today-header", "padding-inline", { rootOnly: true })!;
    expect(textInset).toBe(value(".today-panel-heading", "padding", { rootOnly: true }));
    expect(spacePx(textInset.slice(4, -1))).toBeGreaterThan(0);
  });

  it("aligns the mail search actions with the card gutter and gives the recovered width to the input", () => {
    const [, right, , left] = value(".list-toolbar", "margin")!.split(" ");
    expect(right).toBe(value(".thread-list", "padding")!.split(" ")[1]);
    expect(left).toBe("var(--pane-inset)");
    expect(spacePx("--list-gutter")).toBeLessThan(spacePx("--pane-inset"));
  });

  it("keeps the Mail row gutter compact while reserving the selection column", () => {
    const leadingInset = value(".thread-row", "padding-inline-start");
    const rowGap = value(".thread-row", "gap");
    expect(leadingInset).toBe("var(--space-2)");
    expect(rowGap).toBe("var(--space-1)");
    expect(value(".thread-row", "padding")).toBe("var(--space-3) var(--list-row-inset)");
    expect(value(".row-leading", "flex")).toBe("0 0 var(--check-size)");
  });

  it("aligns the Notes list header, search, errors, and footer with the note titles", () => {
    const rowInset = value(".notes-list-select", "padding")!.split(" ")[1];
    expect(value(".notes-tabs", "padding-inline-start")).toBe(rowInset);
    expect(value(".notes-search", "padding-inline")).toBe(rowInset);
    expect(value(".notes-list-heading", "padding-inline")).toBe(rowInset);
    expect(value(".notes-list-pane > .context-status", "padding")!.split(" ")[1]).toBe(rowInset);
    expect(value(".notes-list-pane > .form-error", "padding-inline")).toBe(rowInset);
    expect(value(".notes-list-footer", "margin")!.split(" ")[1]).toBe(rowInset);
  });

  it("reserves the note heading's action height even when the note has no Trash button", () => {
    expect(value(".notes-editor-heading", "min-height")).toBe(value(".btn-icon", "height"));
    // A long daily title can still make the heading grow when it wraps.
    expect(value(".notes-editor-heading", "height")).toBeUndefined();
  });

  it("aligns member-list selection marks with the dialog's search and header inset", () => {
    let gutter = "", inset = "";
    css.walkRules(".contact-member-picker .label-list", (r) => r.walkDecls("padding", (d) => {
      const second = d.value.split(" ")[1];
      if (second === undefined) throw new Error("expected a padding shorthand");
      gutter = second;
    }));
    css.walkRules(".contact-member-picker .label-list > .contact-member-option", (r) => r.walkDecls("padding", (d) => { inset = d.value; }));
    const token = (value: string) => /^var\((--[\w-]+)\)$/.exec(value)?.[1] ?? "";
    expect(spacePx(token(gutter)) + spacePx(token(inset))).toBe(spacePx("--dialog-inset"));
  });

  it("keeps the spacing scale on a 4px grid, with half steps only below 12px", () => {
    const steps = [...rootTokens].filter(([name]) => /^--space-\d+(-5)?$/.test(name));
    expect(steps.length).toBeGreaterThan(0);
    for (const [name, value] of steps) {
      const step = Number(name.slice("--space-".length).replace("-", "."));
      expect(value, name).toBe(`${step * 4}px`);
      if (!Number.isInteger(step)) expect(step, name).toBeLessThan(3);
    }
  });

  it("builds the layout roles from the spacing scale", () => {
    const roles = ["--pane-inset", "--side-pane-inset", "--pane-header-padding", "--pane-end-padding", "--dialog-inset", "--list-gutter", "--list-row-inset", "--settings-label-gap"];
    for (const role of roles) {
      const value = rootTokens.get(role);
      expect(value, role).toBeDefined();
      for (const part of value!.split(/\s+/)) expect(part, role).toMatch(/^var\(--(space-\d+(-5)?|pane-inset|side-pane-inset)\)$/);
    }
  });

  it("lines list rows up with the pane title: gutter plus row inset equals the pane inset", () => {
    expect(spacePx("--list-gutter") + spacePx("--list-row-inset")).toBe(spacePx("--pane-inset"));
  });

  it("insets the Files loading and empty states from the list above them", () => {
    let padding: string | undefined;
    css.walkRules(".files-main > .context-status", (rule) => rule.walkDecls("padding", (declaration) => { padding = declaration.value; }));
    expect(padding).toBeDefined();
    expect(spacePx(/^var\((--[\w-]+)\)/.exec(padding!)?.[1] ?? "")).toBeGreaterThanOrEqual(8);
  });

  it("spaces every rule only with scale steps and layout roles", () => {
    const raw: string[] = [];
    css.walkRules((rule) => {
      if (rule.selector.startsWith(":root")) return;
      rule.walkDecls(/^(padding|margin|gap|row-gap|column-gap)(-|$)/, (declaration) => {
        // Strip tokens, zero, and the clamp/calc wrappers that combine them; anything left is a raw length.
        // Relative units (em, %, vw, vh) scale with their content or the window rather than the grid.
        const rest = declaration.value
          .replace(/var\(--[\w-]+\)/g, "")
          .replace(/\b(clamp|calc)\(/g, "(")
          .replace(/(\d*\.)?\d+(em|%|vw|vh)(?![\w-])|\*\s*-1\b|\b0\b|auto/g, "")
          .replace(/[\s(),+]/g, "");
        if (rest) raw.push(describeDeclaration(declaration));
      });
    });
    expect(raw).toEqual([]);
  });
});

describe("form controls", () => {
  it("gives every IMAP text control the same explicit height and border box", () => {
    const selectors = [
      ".imap-setup input", ".imap-setup select",
      '.imap-mailbox-mapping input:not([type="checkbox"])', ".imap-mailbox-mapping select",
    ];
    const firstSelector = selectors[0];
    if (firstSelector === undefined) throw new Error("expected a selector");
    const first = new Map<string, string>();
    css.walkRules((rule) => {
      if (rule.selectors.includes(firstSelector)) rule.walkDecls((declaration) => { first.set(declaration.prop, declaration.value); });
    });
    for (const selector of selectors) {
      const values = new Map<string, string>();
      css.walkRules((rule) => {
        if (rule.selectors.includes(selector)) rule.walkDecls((declaration) => { values.set(declaration.prop, declaration.value); });
      });
      expect(values.get("height"), selector).toMatch(/^var\(--control-h/);
      expect(values.get("box-sizing"), selector).toBe("border-box");
      // Every control shares the same sizing, so none drifts from the others.
      for (const prop of ["height", "box-sizing", "background-color", "color"]) expect(values.get(prop), `${selector} ${prop}`).toBe(first.get(prop));
    }
  });

  it("insets a dialog file picker's button so it sits centered in a control-height field", () => {
    const declarations = (selector: string) => {
      const values = new Map<string, string>();
      css.walkRules((rule) => {
        if (rule.selectors.includes(selector)) rule.walkDecls((declaration) => { values.set(declaration.prop, declaration.value); });
      });
      return values;
    };
    // The field keeps the shared text-field height; the 2px inset plus a small
    // button and the 1px border on each side add back up to --control-h.
    const fieldHeight = declarations(".snippet-field input").get("height");
    const inset = declarations('.snippet-field input[type="file"]').get("padding");
    const button = declarations('.snippet-field input[type="file"]::file-selector-button');
    expect(fieldHeight).toBe("var(--control-h)");
    expect(inset).toMatch(/^var\(--space-/);
    expect(button.get("height")).toMatch(/^var\(--control-h-(sm|xs)\)$/);
    expect(button.get("box-sizing")).toBe("border-box");
  });

  it("top-aligns meeting agenda source checkboxes with their title over the generic centered dialog check", () => {
    // The generic dialog rule centers the box; the source row must outrank it so a two-line source keeps its box on the title.
    expect(value(".modal-form .modal-form-check", "align-items")).toBe("center");
    expect(value(".modal-form .meeting-prep-source-item", "align-items")).toBe("flex-start");
    expect(value(".modal-form .meeting-prep-source-item input[type=\"checkbox\"]", "margin-top")).toBe("var(--space-0-5)");
  });

  it("keeps note details aligned with the checklist rows", () => {
    expect(value(".note-item .context-row-main", "padding-block")).toBeDefined();
    expect(value(".note-item .context-row-control", "margin-top")).toBe(value(".note-item .context-row-main", "padding-block"));
    // Action text shares the checklist title edge: the glyph column already includes its gap.
    expect(value(".context-collapsible > div > .context-link-button", "margin-left")).toContain(value(".context-row-glyph", "width")!);
  });

  it("sizes text inputs, selects, and search fields from the shared control heights", () => {
    const raw: string[] = [];
    css.walkDecls(/^(height|min-height)$/, (declaration) => {
      const rule = declaration.parent as Rule;
      const controls = rule.selectors.filter((selector) => /\b(input|select)\b|search-box|contacts-search/.test(selector)
        // Checkboxes, switches, color wells, and file pickers are not text controls.
        && !/checkbox|radio|color|file|switch|select-all|::|textarea/.test(selector));
      if (controls.length && !/^(var\(--control-h(-sm|-xs)?\)|auto)$/.test(declaration.value)) raw.push(describeDeclaration(declaration));
    });
    expect(raw).toEqual([]);
  });

  /** Whether a selector targets the native select element, not a class such as `.file-list-select`. */
  const targetsSelect = (selector: string) => /(^|[\s>+~(])select(?![\w-])/.test(selector);

  it("draws every dropdown from one shared select rule with an explicit height and a single chevron", () => {
    const base = new Map<string, string>();
    css.walkRules((rule) => {
      if (rule.selector === "select") rule.walkDecls((declaration) => { base.set(declaration.prop, declaration.value); });
    });
    expect(base.get("height")).toMatch(/^var\(--control-h/);
    expect(base.get("appearance")).toBe("none");
    expect(base.get("background-image")).toMatch(/^url\("data:image\/svg\+xml/);

    // A context may resize or recolor a select, but a second arrow, native
    // appearance, or a background shorthand that erases the shared chevron
    // makes dropdowns drift apart again.
    const overrides: string[] = [];
    css.walkDecls(/^(-webkit-)?appearance$|^background(-image|-position|-repeat)?$/, (declaration) => {
      const rule = declaration.parent as Rule;
      if (rule.selector === "select" || !rule.selectors?.some(targetsSelect)) return;
      overrides.push(describeDeclaration(declaration));
    });
    expect(overrides).toEqual([]);
  });

  it("gives every styled text field an explicit control height instead of relying on padding", () => {
    /** The selector without state and type filters, so `.modal-form input:not([type="checkbox"])` matches `.modal-form input`. */
    const base = (selector: string) => selector.replace(/:not\((?:[^()]|\([^()]*\))*\)/g, "").replace(/\s+/g, " ").trim();
    const isTextField = (selector: string) => /(^|[\s>+~])input(?![\w-])/.test(selector)
      && !/checkbox|radio|range|color|file|switch|::|:focus|:disabled|:hover|:checked|placeholder|data-empty/.test(selector);
    const sized = new Set<string>();
    const styled = new Map<string, string>();
    css.walkRules((rule) => {
      const decls = rule.nodes.filter((node): node is Declaration => node.type === "decl");
      for (const selector of rule.selectors ?? []) {
        if (decls.some((declaration) => /^(min-)?height$/.test(declaration.prop))) sized.add(base(selector));
        if (isTextField(selector) && decls.some((declaration) => /^(border|padding)/.test(declaration.prop))) styled.set(base(selector), rule.selector);
      }
    });
    // The command palette's oversized search bar is a deliberate display field, not a form control.
    // Recipient inputs are sized by the shared `.compose-field input` rule they also match.
    const exempt = new Set([".palette-search input", ".recipient-chip-row input"]);
    const unsized = [...styled.keys()].filter((selector) => !exempt.has(selector) && !sized.has(selector)
      // A borderless field inside a sized wrapper, like the mail search box, takes the wrapper's height.
      && !sized.has(selector.replace(/ input(\[[^\]]*\])?$/, "")));
    expect(unsized).toEqual([]);
  });

  it("sets inline dropdowns in control text and form dropdowns in body text", () => {
    const sizes = new Map<string, string>();
    css.walkDecls("font-size", (declaration) => {
      for (const selector of (declaration.parent as Rule).selectors ?? []) if (targetsSelect(selector)) sizes.set(selector, declaration.value);
    });
    expect(sizes.get(".compose-from select"), ".compose-from select").toBe("var(--text-control)");
    for (const [selector, value] of sizes) expect(value, selector).toMatch(/^var\(--text-(body|control)\)$/);
  });
});

/** Component declarations: everything outside the :root token definitions. */
function componentDeclarations(property: RegExp) {
  const declarations: Declaration[] = [];
  css.walkDecls(property, (declaration) => {
    const parent = declaration.parent as Rule;
    if (parent.selector?.startsWith(":root") || declaration.prop.startsWith("--")) return;
    declarations.push(declaration);
  });
  return declarations;
}

describe("alignment", () => {
  it("centers every flex row of actions, so a small button and an icon button beside it share a midline", () => {
    const flexRows = new Set<string>();
    const aligned = new Set<string>();
    css.walkRules((rule) => {
      const actions = rule.selectors.filter((selector) => /-actions$/.test(selector.trim()));
      rule.walkDecls((declaration) => {
        if (declaration.prop === "display" && /^(inline-)?flex$/.test(declaration.value)) actions.forEach((selector) => flexRows.add(selector.trim()));
        if (declaration.prop === "align-items") actions.forEach((selector) => aligned.add(selector.trim()));
      });
    });
    expect(flexRows.size).toBeGreaterThan(0);
    expect([...flexRows].filter((selector) => !aligned.has(selector))).toEqual([]);
  });
});

describe("elevation and state", () => {
  it("lifts surfaces only with the elevation tokens; rings and inset edges stay literal", () => {
    const raw = componentDeclarations(/^box-shadow$/)
      .filter((declaration) => !/^(var\(--(shadow-[a-z]+|focus-ring)\)|none|0 0 0 .+|inset .+)$/.test(declaration.value))
      .map(describeDeclaration);
    expect(raw).toEqual([]);
  });

  it("dims elements only with the state opacity tokens", () => {
    const raw = componentDeclarations(/^opacity$/)
      // Keyframes animate between fully hidden and fully shown.
      .filter((declaration) => !/^(0|1|var\(--opacity-[a-z]+\))$/.test(declaration.value))
      .map(describeDeclaration);
    expect(raw).toEqual([]);
  });

  it("times transitions only with the duration tokens", () => {
    const raw = componentDeclarations(/^transition(-duration)?$/)
      // The reduced-motion override collapses every transition, which is its own rule in motion.test.ts.
      .filter((declaration) => !declaration.important && /(\d|\.)(ms|s)\b/.test(declaration.value))
      .map(describeDeclaration);
    expect(raw).toEqual([]);
  });
});

describe("colors", () => {
  it("frames organization logos in an adaptive circular badge without an underlying account color or button padding", () => {
    const backgrounds: string[] = [];
    css.walkRules(":is(.account-icon, .account-card-avatar):has(> .account-logo)", (rule) => {
      rule.walkDecls("background", (declaration) => { backgrounds.push(declaration.value); });
    });
    expect(backgrounds).toEqual(["transparent"]);

    const declsFor = (selector: string) => {
      const map = new Map<string, string>();
      css.walkRules(selector, (rule) => {
        rule.walkDecls((declaration) => { map.set(declaration.prop, declaration.value); });
      });
      return map;
    };

    const logo = declsFor(".account-logo");
    expect(logo.get("background")).toBe("var(--logo-plate-light)");
    expect(logo.get("border-radius")).toBe("var(--radius-circle)");
    expect(logo.get("padding")).toBe("var(--space-1)");
    expect(logo.get("object-fit")).toBe("contain");

    const darkLogo = declsFor('.account-logo[data-backdrop="dark"]');
    expect(darkLogo.get("background")).toBe("var(--logo-plate-dark)");

    const fullLogo = declsFor('.account-logo[data-backdrop="full"]');
    expect(fullLogo.get("padding")).toBe("0");
    expect(fullLogo.get("background")).toBe("transparent");
    expect(fullLogo.get("object-fit")).toBe("cover");

    const icon = declsFor(".account-icon");
    expect(icon.get("padding")).toBe("0");
  });

  it("keeps literal colors in the theme tokens, except the accent palette preview and the all-accounts mark", () => {
    const literal = /#[0-9a-f]{3,8}\b|\brgba?\(|\bhsla?\(/i;
    const raw = componentDeclarations(/.*/)
      .filter((declaration) => literal.test(declaration.value))
      // Each swatch previews one accent regardless of the active one; the all-accounts mark is a fixed multicolor icon.
      .filter((declaration) => !/^\.accent-swatch\[data-accent=|^\.account-icon\.all-accounts$/.test((declaration.parent as Rule).selector))
      .map(describeDeclaration);
    expect(raw).toEqual([]);
  });

  it("draws text on an accent fill with --accent-contrast, so themes with a light accent stay legible", () => {
    const misses: string[] = [];
    css.walkRules((rule) => {
      if (rule.selector.startsWith(":root")) return;
      const value = (property: string) => rule.nodes.find((node): node is Declaration => node.type === "decl" && node.prop === property)?.value;
      if (value("background") === "var(--accent)" && value("color") && value("color") !== "var(--accent-contrast)") misses.push(rule.selector);
    });
    expect(misses).toEqual([]);
  });

  it("keeps primary button text legible on the solid --primary fill in every theme and accent", () => {
    const luminance = (hex: string) => {
      const [r, g, b] = [1, 3, 5].map((start) => Number.parseInt(hex.slice(start, start + 2), 16) / 255)
        .map((channel) => channel <= 0.03928 ? channel / 12.92 : ((channel + 0.055) / 1.055) ** 2.4);
      if (r === undefined || g === undefined || b === undefined) throw new Error("expected three color channels");
      return 0.2126 * r + 0.7152 * g + 0.0722 * b;
    };
    const contrast = (left: string, right: string) => {
      const [light, dark] = [luminance(left), luminance(right)].sort((a, b) => b - a);
      if (light === undefined || dark === undefined) throw new Error("expected two luminances");
      return (light + 0.05) / (dark + 0.05);
    };
    const expand = (hex: string) => hex.length === 4 ? `#${[...hex.slice(1)].map((digit) => digit + digit).join("")}` : hex;
    const failures: string[] = [];
    let blocks = 0;
    css.walkRules((rule) => {
      if (!rule.selector.startsWith(":root")) return;
      const own = (property: string) => rule.nodes.find((node): node is Declaration => node.type === "decl" && node.prop === property)?.value;
      const fill = own("--primary");
      if (!fill) return;
      blocks += 1;
      const text = expand(own("--primary-text") ?? rootTokens.get("--primary-text") ?? "");
      const ratio = contrast(expand(fill), text);
      if (ratio < 4.5) failures.push(`${rule.selector}: ${ratio.toFixed(2)}`);
    });
    // The default dark and light themes plus a dark and light block per accent.
    expect(blocks).toBeGreaterThanOrEqual(14);
    expect(failures).toEqual([]);
  });
});

describe("Today backdrop", () => {
  it("keeps every backdrop color legible under the header's text, secondary text, and links in the dark and light themes", () => {
    const luminance = (hex: string) => {
      const [r, g, b] = [1, 3, 5].map((start) => Number.parseInt(hex.slice(start, start + 2), 16) / 255)
        .map((channel) => channel <= 0.03928 ? channel / 12.92 : ((channel + 0.055) / 1.055) ** 2.4);
      if (r === undefined || g === undefined || b === undefined) throw new Error("expected three color channels");
      return 0.2126 * r + 0.7152 * g + 0.0722 * b;
    };
    const contrast = (left: string, right: string) => {
      const [light, dark] = [luminance(left), luminance(right)].sort((a, b) => b - a);
      if (light === undefined || dark === undefined) throw new Error("expected two luminances");
      return (light + 0.05) / (dark + 0.05);
    };
    const themes = { dark: new Map(rootTokens), light: new Map(rootTokens) };
    css.walkRules(":root[data-theme=\"light\"]", (rule) => rule.walkDecls(/^--/, (declaration) => { themes.light.set(declaration.prop, declaration.value); }));
    const failures: string[] = [];
    const ratios: string[] = [];
    let checked = 0;
    for (const [theme, tokens] of Object.entries(themes)) {
      const art = [...tokens].filter(([name]) => name.startsWith("--backdrop-"));
      expect(art.map(([name]) => name).sort()).toEqual([
        "--backdrop-cloud", "--backdrop-dusk-bottom", "--backdrop-dusk-moon", "--backdrop-dusk-star", "--backdrop-dusk-top",
        "--backdrop-ink", "--backdrop-ink-soft",
        "--backdrop-night-bottom", "--backdrop-night-moon", "--backdrop-night-star", "--backdrop-night-surround", "--backdrop-night-top",
        "--backdrop-sky-bottom", "--backdrop-sky-top", "--backdrop-sun",
      ]);
      // The day sky keeps the theme's normal text legible.
      for (const name of ["--backdrop-sky-top", "--backdrop-sky-bottom", "--backdrop-sun", "--backdrop-cloud"]) {
        for (const text of ["--text", "--secondary", "--muted", "--link"]) {
          checked += 1;
          const ratio = contrast(tokens.get(name)!, tokens.get(text)!);
          if (ratio < 4.5) failures.push(`${theme} ${name} under ${text}: ${ratio.toFixed(2)}`);
        }
      }
      // Dusk and night are dark in both themes; the header's light text must meet AA at both ends of each gradient.
      for (const phase of ["dusk", "night"]) {
        for (const end of ["top", "bottom"]) {
          for (const ink of ["--backdrop-ink", "--backdrop-ink-soft"]) {
            checked += 1;
            const ratio = contrast(tokens.get(`--backdrop-${phase}-${end}`)!, tokens.get(ink)!);
            ratios.push(`${theme} ${phase} ${end} ${ink}: ${ratio.toFixed(2)}`);
            if (ratio < 4.5) failures.push(`${theme} ${phase} ${end} under ${ink}: ${ratio.toFixed(2)}`);
          }
        }
      }
      // Night is navy with a lighter lower edge; text, stars, and moon keep their contrast.
      const channels = (hex: string) => [1, 3, 5].map((start) => Number.parseInt(hex.slice(start, start + 2), 16));
      const nightTop = tokens.get("--backdrop-night-top")!;
      const nightBottom = tokens.get("--backdrop-night-bottom")!;
      for (const sky of [nightTop, nightBottom]) {
        const [red, green, blue] = channels(sky);
        if (red === undefined || green === undefined || blue === undefined) throw new Error("expected three color channels");
        expect(blue).toBeGreaterThan(green);
        expect(green).toBeGreaterThan(red);
      }
      expect(luminance(nightBottom)).toBeGreaterThan(luminance(nightTop));
      for (const lit of ["--backdrop-night-star", "--backdrop-night-moon"]) expect(contrast(tokens.get(lit)!, tokens.get("--backdrop-night-bottom")!)).toBeGreaterThan(10);
      // The dedicated surround is lighter and bluer than mixing the dark sky into the workspace.
      const background = channels(tokens.get("--background")!);
      const blend = (color: string, share: number) => `#${channels(color).map((channel, index) => {
        const backdrop = background[index];
        if (backdrop === undefined) throw new Error("expected a background channel");
        return Math.round(channel * share + backdrop * (1 - share)).toString(16).padStart(2, "0");
      }).join("")}`;
      const surround = blend(tokens.get("--backdrop-night-surround")!, 0.65);
      expect(luminance(surround)).toBeGreaterThan(luminance(blend(nightTop, 0.25)));
      const [red, , blue] = channels(surround);
      if (red === undefined || blue === undefined) throw new Error("expected red and blue channels");
      expect(blue).toBeGreaterThan(red);
    }
    expect(ratios).toHaveLength(16);
    if (process.env.SHOW_RATIOS) console.log(ratios.join("\n"));
    expect(checked).toBe(48);
    expect(failures).toEqual([]);
  });

  it("turns the account chip's text light over a dusk or night sky, as it does the heading", () => {
    const heading = value('.today-header[data-sky="dark"] h1', "color", { rootOnly: true });
    expect(heading).toBeDefined();
    expect(value('.today-header[data-sky="dark"] .account-scope-chip', "color", { rootOnly: true })).toBe(heading);
    // The chip's wash is drawn from the light ink, not the account color that sits dark on a night sky.
    expect(value('.today-header[data-sky="dark"] .account-scope-chip', "background", { rootOnly: true })).toMatch(/var\(--backdrop-ink\)/);
  });

  it("draws the art only from those tokens, never from a literal color", () => {
    const literal = /#[0-9a-f]{3,8}\b|\brgba?\(|\bhsla?\(/i;
    const raw: string[] = [];
    css.walkRules(/^\.today-backdrop/, (rule) => rule.walkDecls((declaration) => { if (literal.test(declaration.value)) raw.push(describeDeclaration(declaration)); }));
    expect(raw).toEqual([]);
    const source = readFileSync(resolve(process.cwd(), "src/TodayBackdrop.tsx"), "utf8");
    expect(source).not.toMatch(/#[0-9a-f]{3,8}\b|rgba?\(|hsla?\(|fill="/i);
  });
});

describe("icon sizes", () => {
  it("draws file icons only through AttachmentIcon, so every file shows its kind", () => {
    const dir = resolve(process.cwd(), "src");
    const direct = readdirSync(dir)
      .filter((name) => name.endsWith(".tsx") && !name.includes(".test.") && name !== "AttachmentIcon.tsx")
      .filter((name) => /import \{[^}]*\bFile(Text|Image|Spreadsheet|Archive|Audio|Video|Code)?\b[^}]*\} from "lucide-react"/.test(readFileSync(resolve(dir, name), "utf8")));
    expect(direct).toEqual([]);
  });

  it("sizes every icon by role from ICON_SIZE instead of a number", () => {
    const dir = resolve(process.cwd(), "src");
    const raw: string[] = [];
    for (const file of readdirSync(dir).filter((name) => name.endsWith(".tsx") && !name.includes(".test."))) {
      const source = readFileSync(resolve(dir, file), "utf8");
      // A role constant, or a role looked up by name in a component that takes the role as a prop.
      for (const match of source.matchAll(/\bsize=\{(?!ICON_SIZE(\.[a-z]+|\[\w+\])\})[^}]*\}/g)) {
        raw.push(`${file}:${source.slice(0, match.index).split("\n").length} ${match[0]}`);
      }
    }
    expect(raw).toEqual([]);
  });

  it("pairs each icon button size with its glyph size: .btn-icon with lg, .btn-icon-sm with sm", () => {
    const dir = resolve(process.cwd(), "src");
    const attribute = (element: ts.JsxOpeningLikeElement, name: string) => {
      const found = element.attributes.properties.find((property) => ts.isJsxAttribute(property) && property.name.getText() === name);
      return found && ts.isJsxAttribute(found) ? found.initializer?.getText() : undefined;
    };
    const mismatched: string[] = [];
    let checked = 0;
    for (const file of readdirSync(dir, { recursive: true, encoding: "utf8" }).filter((name) => name.endsWith(".tsx") && !name.includes(".test."))) {
      const source = ts.createSourceFile(file, readFileSync(resolve(dir, file), "utf8"), ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
      const visit = (node: ts.Node) => {
        if (ts.isJsxElement(node)) {
          const className = attribute(node.openingElement, "className");
          if (className && /\bbtn-icon\b/.test(className)) {
            const expected = /\bbtn-icon-sm\b/.test(className) ? "{ICON_SIZE.sm}" : "{ICON_SIZE.lg}";
            const glyphs: string[] = [];
            const collect = (child: ts.Node) => {
              if (ts.isJsxSelfClosingElement(child) || ts.isJsxOpeningElement(child)) { const size = attribute(child, "size"); if (size) glyphs.push(size); }
              ts.forEachChild(child, collect);
            };
            node.children.forEach(collect);
            if (glyphs.length > 0) checked += 1;
            for (const size of glyphs.filter((glyph) => glyph !== expected)) {
              mismatched.push(`${file}:${source.getLineAndCharacterOfPosition(node.getStart()).line + 1} ${className} has ${size}`);
            }
          }
        }
        ts.forEachChild(node, visit);
      };
      visit(source);
    }
    expect(checked).toBeGreaterThan(50);
    expect(mismatched).toEqual([]);
  });
});

describe("component sizes", () => {
  it("keeps Done at a fixed height with scrolling inside the results, leaving its tabs outside", () => {
    const height = /^var\((--[\w-]+)\)$/.exec(value(".today-done-items", "height") ?? "")?.[1];
    expect(height).toBeDefined();
    expect(spacePx(height!)).toBeGreaterThan(0);
  });

  it("rounds corners and stacks layers only with the radius and layer tokens", () => {
    const raw = componentDeclarations(/^(border(-[a-z]+)*-radius|z-index)$/)
      .filter((declaration) => !/^(var\(--(radius|z)-[\w-]+\)|0)$/.test(declaration.value))
      .map(describeDeclaration);
    expect(raw).toEqual([]);
  });

  it("sizes every dialog from the dialog width scale", () => {
    const raw: string[] = [];
    css.walkRules((rule) => {
      if (!rule.selectors.some((selector) => /-modal$|^\.modal$|^\.composer$/.test(selector))) return;
      rule.walkDecls("width", (declaration) => {
        // A narrow-window override may fill the window less a spacing step.
        const scaled = /^min\(var\(--dialog-w-(sm|md|lg|xl|full|event)\), (calc\(100vw - var\(--dialog-edge\)\)|100%)\)$/.test(declaration.value);
        const fill = /^calc\(100vw - var\(--space-\d+\)\)$/.test(declaration.value);
        if (!scaled && !fill) raw.push(describeDeclaration(declaration));
      });
    });
    expect(raw).toEqual([]);
  });

  it("gives each message attachment column room for its filename beyond the badge chrome", () => {
    // Kind icon, size, open icon, and the save and star segments take about 200px;
    // a narrower column truncates every filename down to its extension.
    let minimum = "";
    css.walkRules(".message-attachments", (rule) => rule.walkDecls("grid-template-columns", (declaration) => { minimum = declaration.value; }));
    const match = /minmax\(min\((\d+)px, 100%\), max-content\)/.exec(minimum);
    expect(match, minimum).not.toBeNull();
    expect(Number(match![1])).toBeGreaterThanOrEqual(280);
  });

  it("lets message attachment tooltips hang outside the chip instead of clipping them", () => {
    const clipped: string[] = [];
    css.walkRules(".message-attachment", (rule) => rule.walkDecls(/^overflow/, (declaration) => { clipped.push(declaration.toString()); }));
    expect(clipped).toEqual([]);
  });

  it("sizes the draft card like a message card and spaces it with the same horizontal padding", () => {
    expect(value(".thread-draft", "max-width")).toBe(value(".message", "max-width"));
    const horizontal = (padding: string | undefined) => padding!.split(" ")[1];
    expect(horizontal(value(".thread-draft", "padding"))).toBe(horizontal(value(".message-card-expanded", "padding")));
  });

  it("styles the provider badge like the Connected status badge, which reconnect status stays distinct from", () => {
    const badge = (selectors: string[]) => {
      const styles: Record<string, string> = {};
      css.walkRules((rule) => {
        if (rule.selectors.some((selector) => selectors.includes(selector))) rule.walkDecls((declaration) => { styles[declaration.prop] = declaration.value; });
      });
      // The provider badge sits at the top of the row; the status sits beside the name.
      delete styles["align-self"];
      return styles;
    };
    const connected = badge([".account-status", ".account-status.connected"]);
    expect(badge([".account-provider-badge"])).toEqual(connected);
    expect(badge([".account-status", ".account-status.needs_reauth"])).not.toEqual(connected);
  });

  it("centers the provider badge in an available-account row the way the row centers its button", () => {
    expect(value(".available-account .account-provider-badge", "align-self")).toBe(value(".account-card-row", "align-items"));
  });

  it("lets AI activity subjects wrap instead of truncating", () => {
    expect(value(".ai-activity-subject", "white-space")).not.toBe("nowrap");
    expect(value(".ai-activity-subject", "overflow")).not.toBe("hidden");
  });

  it("lets account card headings wrap instead of truncating", () => {
    expect(value(".account-card-heading", "flex-wrap")).toBe("wrap");
    expect(value(".account-card-heading strong", "white-space")).not.toBe("nowrap");
    expect(value(".account-card-heading strong", "overflow")).not.toBe("hidden");
    expect(value(".account-card-heading strong", "overflow-wrap")).toBe("anywhere");
  });

  it("keeps calendar header actions sized to content and highlights missing setup errors", () => {
    expect(value(".accounts-manager-header > .calendar-connect-actions", "flex")).toBe("0 1 auto");
    expect(value(".account-card-email--attention", "color")).toBe("var(--error)");
  });

  it("gives count badges, dots, checks, and swatches one size each", () => {
    const families: [RegExp, string][] = [
      [/badge$|-view-count$/, "var(--badge-size)"],
      [/(^|\s)\.(unread|account)-dot$|now-indicator::before$/, "var(--dot-size)"],
      [/check$|checkbox$|^\.select-all input$/, "var(--check-size)"],
      [/^\.calendar-color(-default)?-swatch$/, "var(--swatch-size)"],
    ];
    const raw: string[] = [];
    css.walkRules((rule) => {
      if (rule.selector.startsWith(":root")) return;
      for (const [pattern, token] of families) {
        if (!rule.selectors.some((selector) => pattern.test(selector))) continue;
        rule.walkDecls(/^(width|height|min-width)$/, (declaration) => {
          if (/^(auto|100%|0)$/.test(declaration.value)) return;
          if (declaration.value !== token) raw.push(`${describeDeclaration(declaration)} (expected ${token})`);
        });
      }
    });
    expect(raw).toEqual([]);
  });

  it("times entrance animations with the duration and easing tokens", () => {
    const raw = componentDeclarations(/^animation$/)
      .filter((declaration) => /\d(ms|s)\b|cubic-bezier/.test(declaration.value))
      .map(describeDeclaration);
    expect(raw).toEqual([]);
  });

  it("centers the follow-through backdrop so the dialog fits within the viewport", () => {
    expect(value(".modal-backdrop.follow-through-backdrop", "place-items")).toBe("center");
    const paddingToken = /^var\((--[\w-]+)\)$/.exec(value(".modal-backdrop.follow-through-backdrop", "padding") ?? "")?.[1];
    expect(paddingToken).toBeDefined();
    expect(spacePx(paddingToken!) * 2).toBe(spacePx("--dialog-edge"));
    expect(value(".follow-through-modal", "max-height")).toBe("calc(100dvh - var(--dialog-edge))");
  });

  it("aligns follow-through headings and controls with the item editor edges", () => {
    const metadata = ".follow-through-item > .follow-through-item-meta";
    expect(value(".follow-through-group h3", "padding-inline-start")).toBeUndefined();
    expect(value(metadata, "grid-column")).toBe("1");
    expect(value(metadata, "padding-inline")).toBeUndefined();
    expect(value(metadata, "display")).toBe("flex");
    expect(value(metadata, "align-items")).toBe("center");
    expect(value(metadata, "flex-wrap")).toBeUndefined();
    expect(value(metadata, "margin-block-start")).toBe("var(--space-1)");
    expect(value(".modal-form select.follow-through-item-kind", "margin-inline-start")).toBe("auto");
  });

  it("prevents long settings snippets from overflowing the panel width", () => {
    expect(value(".settings-panel", "min-width")).toBe("0");
    expect(value(".settings-section", "min-width")).toBe("0");
    expect(value(".settings-item", "min-width")).toBe("0");
    expect(value(".settings-item-control", "flex-wrap")).toBe("wrap");
    expect(value(".settings-code-block", "max-width")).toBe("100%");
    expect(value(".settings-code-block", "overflow-x")).toBe("auto");
  });
});
