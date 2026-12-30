import { readdirSync, readFileSync } from "node:fs";
import { resolve } from "node:path";
import postcss from "postcss";
import { describe, expect, it } from "vitest";
import { ICON_SIZE } from "./iconSizes";
import { readStylesheet } from "./test/readStylesheet";

const css = postcss.parse(readStylesheet("src/styles.css"));
const headers = [
  ".thread-header",
  ".calendar-week-header",
  ".tasks-workspace .tasks-sidebar-header",
  ".notes-header",
  ".contacts-header",
  ".files-header",
  ".agents-toolbar",
];

/** Every <button ...> opening tag in the app's components, read with JSX braces balanced. */
function buttonTags() {
  const dir = resolve(process.cwd(), "src");
  const tags: { file: string; attributes: string }[] = [];
  for (const file of readdirSync(dir).filter((name) => name.endsWith(".tsx") && !name.includes(".test."))) {
    const source = readFileSync(resolve(dir, file), "utf8");
    for (const match of source.matchAll(/<button\b/g)) {
      let index = match.index + match[0].length;
      let depth = 0;
      for (; index < source.length; index += 1) {
        if (source[index] === "{") depth += 1;
        else if (source[index] === "}") depth -= 1;
        else if (source[index] === ">" && depth === 0) break;
      }
      tags.push({ file, attributes: source.slice(match.index + match[0].length, index) });
    }
  }
  return tags;
}

/** The raw className value of a button tag: a string literal or a brace-balanced expression. */
function classNameOf(attributes: string) {
  const start = /\bclassName=/.exec(attributes);
  if (!start) return undefined;
  const value = attributes.slice(start.index + start[0].length);
  if (value.startsWith('"')) return value.slice(0, value.indexOf('"', 1) + 1);
  let depth = 0;
  for (let index = 0; index < value.length; index += 1) {
    if (value[index] === "{") depth += 1;
    else if (value[index] === "}" && --depth === 0) return value.slice(0, index + 1);
  }
  return value;
}

/** Class names that appear literally in a button's className. */
function buttonClassNames() {
  const names = new Set<string>();
  for (const { attributes } of buttonTags()) {
    const className = classNameOf(attributes) ?? "";
    for (const literal of className.matchAll(/["`]([^"`]*)["`]/g)) {
      for (const name of (literal[1] ?? "").split(/[\s${}]+/)) if (/^[a-z][\w-]*$/.test(name)) names.add(name);
    }
  }
  return names;
}

function lastDeclaration(selector: string, property: string) {
  let value: string | undefined;
  css.walkRules((rule) => {
    if (!rule.selectors.includes(selector)) return;
    rule.walkDecls(property, (declaration) => { value = declaration.value; });
  });
  return value;
}

/** Pixel value of a length, following a var() reference to its :root token. */
function tokenPx(value: string | undefined): number {
  const reference = /^var\((--[\w-]+)\)$/.exec(value ?? "")?.[1];
  if (reference) return tokenPx(lastDeclaration(":root", reference));
  const calc = /^calc\(([\d.]+)px(?:\s*\*\s*var\((--[\w-]+)\))?\)$/.exec(value ?? "");
  if (calc) return Number.parseFloat(calc[1] ?? "") * (calc[2] ? tokenPx(lastDeclaration(":root", calc[2])) : 1);
  return Number.parseFloat(value ?? "");
}

describe("primary workspace headers", () => {
  it("uses the same top, left, and right inset, height, and title spacing in all primary views", () => {
    const positions = headers.map((header) => ({
      padding: lastDeclaration(header, "padding"),
      topOverride: lastDeclaration(header, "padding-top"),
      leftOverride: lastDeclaration(header, "padding-left"),
      rightOverride: lastDeclaration(header, "padding-right"),
      minHeight: lastDeclaration(header, "min-height"),
      alignment: lastDeclaration(header, "align-items"),
      titleMargin: lastDeclaration(`${header} h1`, "margin"),
      titleSize: lastDeclaration(`${header} h1`, "font-size"),
      titleWeight: lastDeclaration(`${header} h1`, "font-weight"),
      titleTracking: lastDeclaration(`${header} h1`, "letter-spacing"),
    }));

    expect(positions[0]).toEqual({
      padding: "var(--pane-header-padding)",
      topOverride: undefined,
      leftOverride: undefined,
      rightOverride: undefined,
      minHeight: "90px",
      alignment: "flex-start",
      titleMargin: "var(--space-1) 0 0",
      titleSize: "var(--text-page-title)",
      titleWeight: "var(--weight-semibold)",
      titleTracking: "var(--tracking-tight)",
    });
    for (const position of positions.slice(1)) expect(position).toEqual(positions[0]);
    // Today stays inset to align with its cards below, while sharing the same header height and title spacing.
    expect(lastDeclaration(".today-header", "min-height")).toBe("90px");
    expect(lastDeclaration(".today-header h1", "margin")).toBe("var(--space-1) 0 0");
  });

  it("gives the reader and side-pane headers the same inset as the workspace headers", () => {
    for (const header of [".reader-header", ".calendar-sidebar-header", ".tasks-sidebar-header"]) {
      expect(lastDeclaration(header, "padding"), header).toBe("var(--pane-header-padding)");
    }
  });

  it("centres the reader actions on the subject line, sharing the list title's metrics", () => {
    // Both titles sit below eyebrow rows of one shared fixed height and carry
    // the same type metrics, so the subject and the conversation count share
    // a baseline; the actions live in the subject row, centred on its line.
    for (const property of ["margin", "font-size", "font-weight", "line-height", "letter-spacing"]) {
      expect(lastDeclaration(".reader-header h2", property), property)
        .toBe(lastDeclaration(".thread-header h1", property));
    }
    expect(lastDeclaration(".reader-header h2", "transform")).toBeUndefined();
    expect(lastDeclaration(".subject-row", "align-items")).toBe("center");
    expect(lastDeclaration(".reader-actions", "margin-top"))
      .toBe(lastDeclaration(".mailbox-header-actions", "margin-top"));
    expect(lastDeclaration(".reader-actions", "margin-left")).toBe("auto");
    expect(lastDeclaration(".reader-eyebrow", "height")).toBe("var(--mail-header-eyebrow-height)");
    expect(lastDeclaration(".mailbox-heading-context", "height"))
      .toBe(lastDeclaration(".reader-eyebrow", "height"));
    expect(lastDeclaration(":root", "--mail-header-eyebrow-height")).toBe("var(--control-h-xs)");
    expect(lastDeclaration(".reader-eyebrow", "flex-wrap")).toBe("nowrap");
    expect(lastDeclaration(".reader-system-labels", "text-overflow")).toBe("ellipsis");
  });

  it("divides the reader toolbar into groups and quiets the subject prefix", () => {
    expect(lastDeclaration(".reader-action-group", "display")).toBe("flex");
    expect(lastDeclaration(".reader-action-group + .reader-action-group", "border-left"))
      .toBe("1px solid var(--border)");
    expect(lastDeclaration('.reader-header[data-sky="dark"] .reader-action-group + .reader-action-group', "border-left-color"))
      .toMatch(/var\(--backdrop-ink\)/);
    expect(lastDeclaration(".subject-prefix", "font-weight")).toBe("var(--weight-regular)");
    expect(lastDeclaration(".subject-prefix", "color")).toBe("var(--muted)");
    expect(lastDeclaration('.reader-header[data-sky="dark"] .subject-prefix', "color"))
      .toBe("var(--backdrop-ink-soft)");
  });

  it("single-line truncates reader subjects without shrinking action icons", () => {
    expect(lastDeclaration(".reader-heading", "min-width")).toBe("0");
    expect(lastDeclaration(".subject-row", "flex-wrap")).toBe("nowrap");
    expect(lastDeclaration(".subject-row", "min-width")).toBe("0");
    expect(lastDeclaration(".subject-row h2", "white-space")).toBe("nowrap");
    expect(lastDeclaration(".subject-row h2", "overflow")).toBe("hidden");
    expect(lastDeclaration(".subject-row h2", "text-overflow")).toBe("ellipsis");
    expect(lastDeclaration(".reader-actions", "flex-shrink")).toBe("0");
  });

  it("lands the Mail header band at or under 90px from its tokens", () => {
    // Eyebrow + title margin + title line box + pane header padding must fit
    // the shared 90px, so useMailHeaderSync settles on 90px for a normal
    // conversation instead of growing the band past every other workspace.
    const eyebrow = tokenPx(lastDeclaration(":root", "--mail-header-eyebrow-height"));
    const titleMargin = tokenPx(lastDeclaration(".thread-header h1", "margin")?.split(" ")[0]);
    const titleLineBox = tokenPx(lastDeclaration(":root", "--text-page-title")) * tokenPx(lastDeclaration(":root", "--leading-tight"));
    const headerPadding = lastDeclaration(":root", "--pane-header-padding")?.split(" ") ?? [];
    const paddingTop = tokenPx(headerPadding[0]);
    const paddingBottom = tokenPx(headerPadding[2]);
    expect(eyebrow + titleMargin + titleLineBox + paddingTop + paddingBottom).toBeLessThanOrEqual(90);
  });

  it("places right-rail launchers beside the contact inside the Mail header grid in both backdrop modes", () => {
    const rowSelector = ".mail-context-panel > .context-ai-row";
    expect(lastDeclaration(rowSelector, "display")).toBe("grid");
    expect(lastDeclaration(rowSelector, "grid-template-columns")).toBe("minmax(0, 1fr) auto");
    expect(lastDeclaration(`${rowSelector} > .context-ai-launcher`, "grid-column")).toBe("2");
    const detailSelector = ".mail-context-panel > :is(.context-ai-row, .compose-context-header) > .context-person :is(.context-person-role, .context-person-email)";
    expect(lastDeclaration(detailSelector, "white-space")).toBe("nowrap");
    expect(lastDeclaration(detailSelector, "overflow")).toBe("hidden");
    expect(lastDeclaration(detailSelector, "text-overflow")).toBe("ellipsis");
  });

  it("stretches a stacked launcher button wrapped in a tooltip anchor to the shared width", () => {
    // Get Brief sits inside HoverTooltip's anchor span, so the stacked rule
    // must reach through it or Get Brief renders narrower than Find Times.
    const stacked = ".mail-context-panel > .context-ai-row:has(> .context-ai-launcher ~ .context-ai-launcher) > .context-ai-launcher";
    expect(lastDeclaration(`${stacked} > .btn`, "width")).toBe("100%");
    expect(lastDeclaration(`${stacked} > .tooltip-anchor`, "width")).toBe("100%");
    expect(lastDeclaration(`${stacked} > .tooltip-anchor > .btn`, "width")).toBe("100%");
    expect(lastDeclaration(`${stacked} > .tooltip-anchor > .btn`, "height")).toBe("var(--control-h-xs)");
    expect(lastDeclaration(`${stacked} > .tooltip-anchor > .btn`, "justify-content")).toBe("center");
  });

  it("puts the rail person row on the reader icon centerline and keeps the stacked launchers centered", () => {
    // The avatar+name row starts where the list title and reader subject row
    // start (eyebrow + title margin below the header padding) and takes
    // --control-h, matching the reader toolbar icons so all three panes share
    // one centerline.
    const person = ".mail-context-panel > .context-ai-row > .context-person";
    expect(lastDeclaration(person, "margin-top")).toBe("calc(var(--mail-header-eyebrow-height) + var(--space-1))");
    expect(lastDeclaration(`${person} .context-person-header`, "height")).toBe("var(--control-h)");
    expect(lastDeclaration(`${person} .context-person-header`, "align-items")).toBe("center");
    // A lone launcher shares that line instead of centring across the eyebrow and title rows.
    const lone = ".mail-context-panel > .context-ai-row:not(:has(> .context-ai-launcher ~ .context-ai-launcher)) > .context-ai-launcher";
    expect(lastDeclaration(lone, "align-self")).toBe("start");
    expect(lastDeclaration(lone, "margin-top")).toBe(lastDeclaration(person, "margin-top"));
    expect(lastDeclaration(lone, "height")).toBe(lastDeclaration(`${person} .context-person-header`, "height"));
    // Two stacked launchers stay packed in row 1 while row 2 absorbs extra contact height.
    expect(lastDeclaration(".mail-context-panel > .context-ai-row:has(> .context-ai-launcher ~ .context-ai-launcher)", "grid-template-rows"))
      .toBe("max-content 1fr");
    expect(lastDeclaration(".contact-avatar.context-person-avatar", "--avatar-size")).toBe("var(--control-h-sm)");
    // Detail and notes sit under the name, indented past the avatar and its gap.
    expect(lastDeclaration(".context-person-notes", "margin-left")).toBe("calc(var(--control-h-sm) + var(--space-2))");
    expect(lastDeclaration(".context-person-role", "margin-left")).toBe("calc(var(--control-h-sm) + var(--space-2))");
    // The rail's natural height matches the reader header band, and the
    // two-button stack sits centered with equal space above and below it.
    const railPadding = lastDeclaration(".mail-context-panel > :is(.context-ai-row, .compose-context-header)", "padding")?.split(" ") ?? [];
    const headerPadding = lastDeclaration(":root", "--pane-header-padding")?.split(" ") ?? [];
    const offset = tokenPx(lastDeclaration(":root", "--mail-header-eyebrow-height")) + tokenPx("var(--space-1)");
    const controlH = tokenPx(lastDeclaration(":root", "--control-h"));
    const railHeight = tokenPx(railPadding[0]) + offset + controlH + tokenPx(railPadding[2]);
    const readerHeight = tokenPx(headerPadding[0]) + offset + controlH + tokenPx(headerPadding[2]);
    expect(railHeight).toBe(readerHeight);
    const stackHeight = 2 * tokenPx(lastDeclaration(":root", "--control-h-xs")) + tokenPx(lastDeclaration(".mail-context-panel > .context-ai-row", "row-gap"));
    const topSpace = tokenPx(railPadding[0]);
    expect(railHeight - topSpace - stackHeight).toBe(topSpace);
  });

  it("aligns sender feedback to the shared rail text edge while keeping banner feedback flush", () => {
    expect(lastDeclaration(".context-sender-feedback", "padding"))
      .toBe("0 var(--context-row-inset) 0 calc(var(--context-row-inset) + var(--context-glyph-column))");
    expect(lastDeclaration(".context-sender-feedback", "margin-top")).toBe("var(--space-3)");
    expect(lastDeclaration(".context-sender-feedback > .context-sender-actions", "margin")).toBe("0");
    expect(lastDeclaration(".message-trust-banner .context-sender-feedback", "margin-top")).toBe("0");
    expect(lastDeclaration(".message-trust-banner .context-sender-feedback", "padding")).toBe("0");
    expect(lastDeclaration(".message-trust-card > .context-sender-feedback", "margin-top")).toBeUndefined();
  });

  it("centers the mail rail contact avatar over the section chevron and bullet column", () => {
    const person = ".mail-context-panel > .context-ai-row > .context-person";
    expect(lastDeclaration(person, "margin-left")).toBe("calc(var(--space-1) * -1)");
    expect(lastDeclaration(person, "padding")).toBe("0");
    expect(lastDeclaration(".mail-context-panel > .context-ai-row:not(:has(> .context-ai-launcher)) > .context-person", "padding")).toBe("0 var(--context-row-inset) 0 0");
    const composePerson = ".mail-context-panel > .compose-context-header > .context-person";
    expect(lastDeclaration(composePerson, "margin-left")).toBe("calc(var(--space-1) * -1)");
    expect(lastDeclaration(composePerson, "padding")).toBe("0 var(--context-row-inset) 0 0");

    const avatarCenter = tokenPx("var(--side-pane-inset)") - tokenPx("var(--space-1)")
      + tokenPx(lastDeclaration(".contact-avatar.context-person-avatar", "--avatar-size")) / 2;
    const glyphCenter = tokenPx("var(--side-pane-inset)") + tokenPx("var(--context-row-inset)") + ICON_SIZE.xs / 2;
    expect(avatarCenter).toBe(glyphCenter);
  });

  it("keeps every Mail header layout rule ungated by the backdrop, so paint alone changes with the sky", () => {
    // Layout properties that must not depend on the Header Backdrop being on.
    const layoutProperty = /^(min-height|height|padding(-.+)?|margin(-.+)?|display|grid-.+|flex(-.+)?|align-.+|justify-.+|order|top)$/;
    // Mail header classes whose rules form the aligned band.
    const mailHeader = /\.(thread-header|reader-header|mail-context-panel|context-ai-row|compose-context-header|context-panel-sky-cap)(?![\w-])/;
    // The backdrop element's own sizing, and the seam lines that only exist
    // to hide column dividers under the sky, are paint: gated on purpose.
    const allowListed = (selector: string): boolean =>
      /(^|[\s>+~])\.today-backdrop(?![\w-])/.test(selector.replace(/:not\([^)]*\)/g, ""))
      || (/::(after|before)$/.test(selector) && selector.includes(".today-backdrop"));
    const gatedLayout: string[] = [];
    css.walkRules((rule) => {
      for (const selector of rule.selectors) {
        if (!mailHeader.test(selector)) continue;
        const gated = (selector.includes(":has(") && selector.includes(".today-backdrop")) || selector.includes("[data-sky");
        if (!gated || allowListed(selector)) continue;
        rule.walkDecls((declaration) => {
          if (layoutProperty.test(declaration.prop)) gatedLayout.push(`${selector} { ${declaration.prop} }`);
        });
      }
    });
    expect(gatedLayout).toEqual([]);
    // The shared height reaches every Mail header state without the backdrop.
    expect(lastDeclaration(".app-shell > .thread-column > .thread-header", "min-height")).toBe("var(--mail-header-height, 90px)");
    expect(lastDeclaration(".reader-header", "min-height")).toBe("var(--mail-header-height, 90px)");
    expect(lastDeclaration(".mail-context-panel > .context-ai-row:not(:has(> :is(.context-section, .assistant-context-section)))", "min-height")).toBe("var(--mail-header-height, 90px)");
    expect(lastDeclaration(".mail-context-panel > .compose-context-header", "min-height")).toBe("var(--mail-header-height, 90px)");
    expect(lastDeclaration(".mail-context-panel > .context-panel-sky-cap", "min-height")).toBe("var(--mail-header-height, 90px)");
  });

  it("fills the account chip and rail launchers on a light sky so they read as controls", () => {
    const chipSelector = `:is(.thread-header, .reader-header):has(> .today-backdrop):not([data-sky="dark"]) .account-scope-chip`;
    expect(lastDeclaration(chipSelector, "background")).toBe("var(--surface)");
    expect(lastDeclaration(chipSelector, "box-shadow")).toBe("inset 0 0 0 1px var(--border-strong)");
    // A border would grow the chip when the backdrop turns on; the outline must be paint only.
    expect(lastDeclaration(chipSelector, "border")).toBeUndefined();
    const launcherSelector = `.mail-context-panel > .context-ai-row:has(> .today-backdrop):not([data-sky="dark"]) > .context-ai-launcher .btn`;
    expect(lastDeclaration(launcherSelector, "background")).toBe("var(--surface)");
    expect(lastDeclaration(launcherSelector, "border-color")).toBe("var(--border-strong)");
  });

  it("centers the message reply and forward icons on the sender's name", () => {
    // Baseline alignment pinned the name to the top of the row while the taller
    // icon buttons centered in it, leaving the icons visibly below the name.
    expect(lastDeclaration(".message-sender-row", "align-items")).toBe("center");
    expect(lastDeclaration(".message-header-actions", "align-self")).toBeUndefined();
  });

  it("shares the rail's row inset for file details and aligns each label with its value's baseline", () => {
    expect(lastDeclaration(".file-detail", "padding-inline")).toBe("var(--context-row-inset)");
    expect(lastDeclaration(".file-detail", "padding-left")).toBeUndefined();
    expect(lastDeclaration(".file-detail-metadata > div", "align-items")).toBe("baseline");
  });

  it("keeps sidebar content edges aligned across Tasks, Files, and Contacts", () => {
    expect(lastDeclaration(".workspace-context-rail .task-detail-form", "padding")).toBe("0 var(--context-row-inset) var(--space-4)");
    expect(lastDeclaration(".task-note-details", "padding")).toBe("0 var(--context-row-inset) var(--space-4)");
    expect(lastDeclaration(".workspace-context-rail > .context-status", "padding-inline")).toBe("var(--context-row-inset)");
    expect(lastDeclaration(".task-source-conversation details", "margin")).toBe("var(--space-1) 0 var(--space-2) calc(var(--context-row-inset) + var(--context-glyph-column))");
    expect(lastDeclaration(".file-detail", "padding-inline")).toBe("var(--context-row-inset)");
    expect(lastDeclaration(".file-source-actions", "margin")).toBe("var(--space-1-5) 0 0 var(--context-row-inset)");
    expect(lastDeclaration(".notes-ai-exclusion", "flex")).toBe("none");
    expect(lastDeclaration(".notes-ai-exclusion", "display")).toBe("flex");
    expect(lastDeclaration(".notes-ai-exclusion", "justify-content")).toBe("center");
    expect(lastDeclaration(".notes-ai-exclusion", "margin-block-start")).toBe("auto");
    expect(lastDeclaration(".notes-ai-exclusion", "padding")).toBe("var(--space-3) var(--context-row-inset) 0");
    expect(lastDeclaration(".notes-ai-exclusion", "border-block-start")).toBeUndefined();
    expect(lastDeclaration(".notes-ai-exclusion-toggle", "gap")).toBe("var(--space-1-5)");
    expect(lastDeclaration(".notes-timestamps", "margin-block-start")).toBe("auto");
    expect(lastDeclaration(".notes-ai-exclusion + .notes-timestamps", "margin-block-start")).toBe("0");
    expect(lastDeclaration(".notes-ai-exclusion + .notes-timestamps", "padding-block-start")).toBe("var(--space-2)");
    expect(lastDeclaration(".contact-enrichment > .context-status", "padding-inline")).toBe("var(--context-row-inset)");
    expect(lastDeclaration(".workspace-context-rail > .context-section-header:has(+ .calendar-event-details) .context-row-glyph", "inset-inline-start")).toBeUndefined();
    expect(lastDeclaration(".workspace-context-rail .calendar-event-details", "padding")).toBe("0 var(--context-row-inset) var(--context-section-pad-end)");
    expect(lastDeclaration(".workspace-context-rail .calendar-event-details > header", "grid-template-columns")).toBe("var(--context-glyph-column) minmax(0, 1fr) auto");
    expect(lastDeclaration(".workspace-context-rail .calendar-event-details > header", "gap")).toBe("0");
    expect(lastDeclaration(".workspace-context-rail .calendar-event-details .calendar-event-viewer-actions", "margin-left")).toBe("var(--space-2)");
    expect(lastDeclaration(".workspace-context-rail .calendar-event-details .calendar-event-viewer-actions", "margin-right")).toBe("calc(var(--context-icon-button-bleed) * -1)");
    expect(lastDeclaration(".workspace-context-rail .calendar-event-viewer-details", "--event-detail-icon-column")).toBe("var(--context-glyph-column)");
    expect(lastDeclaration(".workspace-context-rail .calendar-event-viewer-details > p", "gap")).toBe("0");
  });

  it("stacks only the sender's email under the name, leaving the name's hidden hint hidden", () => {
    // A rule for every span in a detail value also displayed the sender's hidden
    // "Opens in Contacts" description, running it into the name.
    const spanDisplay: string[] = [];
    css.walkRules((rule) => {
      if (rule.selectors.some((selector) => /\.file-detail-metadata\b.*\bspan\b/.test(selector))) rule.walkDecls("display", () => { spanDisplay.push(rule.selector); });
    });
    expect(spanDisplay).toEqual([]);
    expect(lastDeclaration(".file-detail-sender-email", "display")).toBe("block");
  });

  it("titles Settings with the same page title type as the four workspaces", () => {
    for (const property of ["font-size", "font-weight", "letter-spacing"]) {
      expect(lastDeclaration(".settings-page-header h2", property)).toBe(lastDeclaration(".contacts-header h1", property));
    }
  });

  it("matches eyebrow and Inbox Assistants header alignment to Mail", () => {
    const mailGap = lastDeclaration(".mailbox-heading-context", "gap");
    expect(lastDeclaration(".eyebrow:has(.account-scope-chip)", "display")).toBe("flex");
    expect(lastDeclaration(".eyebrow:has(.account-scope-chip)", "align-items")).toBe("center");
    expect(lastDeclaration(".eyebrow:has(.account-scope-chip)", "gap")).toBe(mailGap);
    expect(lastDeclaration(".eyebrow:has(.account-scope-chip)", "min-width")).toBe("0");

    expect(lastDeclaration(".agents-toolbar", "justify-content")).toBe("space-between");
    expect(lastDeclaration(".agents-toolbar-title", "min-width")).toBe("0");
    expect(lastDeclaration(".agents-toolbar h1", "margin")).toBe("var(--space-1) 0 0");
  });
});

describe("primary workspace header buttons", () => {
  const headerControls = [
    ".thread-header",
    ".filters-trigger",
    ".calendar-week-controls",
    ".tasks-sidebar-header-actions",
    ".contacts-header",
    ".contacts-view-switch",
  ];
  const shapeProperties = ["height", "min-height", "padding", "border", "border-radius", "font-size", "font-weight", "letter-spacing", "text-transform"];
  /** Pixel value of a length, following a var() reference to its :root token. */
  const px = (value: string | undefined): number => {
    const reference = /^var\((--[\w-]+)\)$/.exec(value ?? "")?.[1];
    return reference ? px(lastDeclaration(":root", reference)) : Number.parseFloat(value ?? "");
  };

  it("gives buttons, icon buttons, and segmented toggles one shared height", () => {
    const controlHeight = px(lastDeclaration(":root", "--control-h"));
    const segmentHeight = px(lastDeclaration(":root", "--control-h-sm"));
    expect(lastDeclaration(".btn", "height")).toBe("var(--control-h)");
    expect(lastDeclaration(".btn-icon", "height")).toBe("var(--control-h)");
    expect(lastDeclaration(".btn-icon", "width")).toBe("var(--control-h)");
    expect(lastDeclaration(".segment", "height")).toBe("var(--control-h-sm)");
    const inset = px(lastDeclaration(".segmented", "padding"));
    const border = px(lastDeclaration(".segmented", "border"));
    expect(segmentHeight + 2 * inset + 2 * border).toBe(controlHeight);
  });

  it("leaves button shape to the shared classes instead of per-view rules", () => {
    const overrides: string[] = [];
    css.walkRules((rule) => {
      for (const selector of rule.selectors) {
        const scoped = headerControls.some((control) => selector.includes(control));
        const targetsButton = /\bbutton\b|\.filters-trigger(?![\w-])/.test(selector);
        if (!scoped || !targetsButton) continue;
        rule.walkDecls((declaration) => {
          if (shapeProperties.includes(declaration.prop)) overrides.push(`${selector} { ${declaration.prop} }`);
        });
      }
    });
    expect(overrides).toEqual([]);
  });

  it("keeps button labels in their written case", () => {
    for (const selector of [".btn", ".btn-icon", ".segment"]) {
      expect(lastDeclaration(selector, "text-transform")).toBeUndefined();
    }
  });
});

describe("primary and form action buttons", () => {
  const actionRows = [
    ".modal-form-actions",
    ".snippet-editor-actions",
    ".task-quick-add",
    ".contact-save-bar",
    ".goal-dialog-footer",
    ".goal-review-actions",
    ".unsubscribe-actions",
  ];

  it("fills a primary button with --primary, the one primary look", () => {
    expect(lastDeclaration(".btn-primary", "background")).toBe("var(--primary)");
    expect(lastDeclaration(".btn-primary", "border-color")).toBe("var(--primary-border)");
    expect(lastDeclaration(".btn-primary", "color")).toBe("var(--primary-text)");
  });

  it("never fills a button with the solid accent color", () => {
    const classes = [...buttonClassNames()];
    const accentFilled: string[] = [];
    css.walkRules((rule) => {
      const buttons = rule.selectors.filter((selector) => /(?<![\w-])button(?![\w-])/.test(selector)
        || classes.some((name) => new RegExp(`\\.${name}(?![\\w-])`).test(selector)));
      if (!buttons.length) return;
      rule.walkDecls(/^background(-color)?$/, (declaration) => {
        if (declaration.value === "var(--accent)") accentFilled.push(buttons.join(", "));
      });
    });
    expect(accentFilled).toEqual([]);
  });

  it("leaves form action buttons to the shared classes", () => {
    const styled: string[] = [];
    css.walkRules((rule) => {
      for (const selector of rule.selectors) {
        if (actionRows.some((row) => selector.includes(row)) && /\bbutton\b/.test(selector)) styled.push(selector);
      }
    });
    expect(styled).toEqual([]);
  });

  it("styles Settings buttons by their own class, not a section-wide button rule", () => {
    const blankets: string[] = [];
    css.walkRules((rule) => {
      blankets.push(...rule.selectors.filter((selector) => /^\.settings-section button(?![\w.[-])/.test(selector)));
    });
    expect(blankets).toEqual([]);
  });
});

describe("button system", () => {
  it("gives every button a class, so no button depends on its container for its look", () => {
    const unstyled = buttonTags()
      .filter(({ attributes }) => {
        const className = classNameOf(attributes);
        // A bare ternary with an empty branch can still leave the button classless.
        return !className || className === '""' || /\?\s*"[^"]*"\s*:\s*(""|undefined)\s*\}$/.test(className);
      })
      .map(({ file, attributes }) => `${file}: <button${attributes.slice(0, 60)}`);
    expect(unstyled).toEqual([]);
  });

  it("styles buttons by class instead of by element inside a container", () => {
    const elementRules: string[] = [];
    css.walkRules((rule) => {
      for (const selector of rule.selectors) {
        if (/(?<![\w-])button(?![\w-])/.test(selector) && !["button", "button:disabled", "button:focus-visible"].includes(selector)) {
          elementRules.push(selector);
        }
      }
    });
    expect(elementRules).toEqual([]);
  });

  it("sizes the small icon button from the shared control scale", () => {
    expect(lastDeclaration(".btn-icon-sm", "width")).toBe("var(--control-h-xs)");
    expect(lastDeclaration(".btn-icon-sm", "height")).toBe("var(--control-h-xs)");
    expect(lastDeclaration(".btn-sm", "height")).toBe("var(--control-h-sm)");
  });
});

describe("task detail heading", () => {
  it("edits the title in the detail dialog at the pane title size", () => {
    expect(lastDeclaration(".modal-form .task-detail-title-field input", "font-size")).toBe("var(--text-pane-title)");
  });
});

describe("contact detail header", () => {
  it("starts near the top of the pane while retaining responsive side spacing", () => {
    expect(lastDeclaration(".contact-profile-main", "padding")).toBe("var(--space-6) clamp(var(--space-6),4vw,var(--space-12)) clamp(var(--space-6),4vw,var(--space-12))");
  });
});

describe("settings section headers", () => {
  it("lets descriptions use the available width and moves actions below when space runs out", () => {
    expect(lastDeclaration(".accounts-manager-header p", "max-width")).toBeUndefined();
    expect(lastDeclaration(".accounts-manager-header > div", "flex")).toBe("1 1 420px");
    expect(lastDeclaration(".accounts-manager-header > div", "min-width")).toBe("0");
    expect(lastDeclaration(".accounts-manager-header", "flex-wrap")).toBe("wrap");
  });
});

describe("mail workspace with the calendar schedule open", () => {
  it("puts the schedule in the context panel's column instead of adding a fifth", () => {
    let scheduleColumn: string | undefined;
    css.walkRules(".app-shell > .calendar-sidebar", (rule) => {
      if (rule.parent === css) rule.walkDecls("grid-column", (declaration) => { scheduleColumn = declaration.value; });
    });
    expect(lastDeclaration(".context-panel", "grid-column")).toBe("4");
    expect(scheduleColumn).toBe("4");
    const fiveColumns: string[] = [];
    css.walkDecls("grid-template-columns", (declaration) => {
      if ((declaration.parent as { selector?: string }).selector?.startsWith(".app-shell") && declaration.value.split(" minmax(").length >= 5) {
        fiveColumns.push((declaration.parent as { selector: string }).selector);
      }
    });
    expect(fiveColumns).toEqual([]);
  });

  it("keeps the schedule on the first row, like the context panel it replaces", () => {
    let scheduleRow: string | undefined;
    css.walkRules(".app-shell > .calendar-sidebar", (rule) => {
      if (rule.parent === css) rule.walkDecls("grid-row", (declaration) => { scheduleRow = declaration.value; });
    });
    expect(scheduleRow).toBe("1");
    expect(lastDeclaration(".context-panel", "grid-row")).toBe("1");
  });

  it("keeps the schedule in its column on narrow screens rather than floating it over the reader", () => {
    const floating: string[] = [];
    css.walkAtRules("media", (media) => {
      if (media.params !== "(max-width: 1100px)") return;
      media.walkRules((rule) => {
        if (rule.selector.includes("calendar-sidebar")) rule.walkDecls("position", (declaration) => { floating.push(declaration.value); });
      });
    });
    expect(floating).toEqual([]);
  });
});

describe("conversation participant layout", () => {
  it("top-aligns dates with the first title line across shared context rows", () => {
    // Baseline alignment pushed the smaller date below the title's top edge.
    // Explicit leading keeps dates independent of the surrounding panel's typography.
    expect(lastDeclaration(".context-row-line", "align-items")).toBe("flex-start");
    expect(lastDeclaration(".context-row-date", "line-height")).toBe("var(--leading-normal)");
    expect(lastDeclaration(".context-row-date", "line-height")).toBe(lastDeclaration(".context-row-title", "line-height"));
    expect(lastDeclaration(".context-row-date", "flex")).toBe("0 0 auto");
    expect(lastDeclaration(".context-row-wrap .context-row-title", "white-space")).toBe("normal");
  });

  it("gives the workspace rail's first heading its full width, except beside the narrow window's close button", () => {
    /** A property's values for `selector`, outside and inside the narrow-window query. */
    const values = (selector: string, property: string) => {
      const found = { wide: [] as string[], narrow: [] as string[] };
      css.walkRules((rule) => {
        if (!rule.selectors.includes(selector)) return;
        const narrow = rule.parent?.type === "atrule" && (rule.parent as postcss.AtRule).params === "(max-width: 900px)";
        rule.walkDecls(property, (declaration) => { found[narrow ? "narrow" : "wide"].push(declaration.value); });
      });
      return found;
    };
    // A wide window hides the rail from its divider, so no button floats over its first heading there.
    expect(values(".workspace-context-close", "display")).toEqual({ wide: ["none"], narrow: ["inline-flex"] });
    // In a narrow window the close button is absolutely placed, so a section's count badge would slide under it.
    expect(lastDeclaration(".workspace-context-toggle", "position")).toBe("absolute");
    for (const heading of [".workspace-context-rail > .context-section-header:first-child", ".workspace-context-rail > :first-child > .context-section-header:first-child"]) {
      expect(values(heading, "padding-right")).toEqual({ wide: [], narrow: ["var(--space-8)"] });
    }
    // The divider sits between the rail and the view, not at the window's edge.
    expect(lastDeclaration(".workspace-context-container > .panel-resizer", "left")).toBe("-4px");
  });

  it("hides Mail's and Contacts' side panels in the layout, except where Contacts stacks its panel under the profile", () => {
    expect(lastDeclaration(".app-shell.side-panel-collapsed > :is(.context-panel, .calendar-sidebar, .pane-error.side)", "display")).toBe("none");
    expect(lastDeclaration(".app-shell.side-panel-collapsed", "grid-template-columns")).toMatch(/ 36px$/);
    expect(lastDeclaration(".contact-profile-layout.has-rail.side-panel-collapsed", "grid-template-columns")).toBe("minmax(0,1fr)");
    expect(lastDeclaration(".contact-profile-layout.has-rail > .contact-context-rail[hidden]", "display")).toBe("block");
    expect(lastDeclaration(".contact-profile-layout.has-rail > :is(.side-panel-edge, .side-panel-strip)", "display")).toBe("none");
  });

  it("draws section counts as badges", () => {
    expect(lastDeclaration(".context-count", "border")).toBe("1px solid var(--border)");
    expect(lastDeclaration(".context-count", "border-radius")).toBe("var(--radius-xs)");
  });

  it("opens a reader contact card that fits narrow windows and keeps keyboard focus visible", () => {
    // The card grows with its longest line, such as the history facts, instead of wrapping it at a fixed width.
    expect(lastDeclaration(".address-card", "width")).toBe("max-content");
    expect(lastDeclaration(".address-card", "max-width")).toBe("min(var(--popover-w), calc(100vw - 32px))");
    expect(lastDeclaration(".address-card", "min-width")).toBe("min(280px, calc(100vw - 32px))");
    expect(lastDeclaration(".address-card", "white-space")).toBe("normal");
    // Fixed at the top of the stacking order so the reader's scroll area can't clip it and other panes can't cover it.
    expect(lastDeclaration(".address-card", "position")).toBe("fixed");
    expect(lastDeclaration(".address-card", "z-index")).toBe("var(--z-popover)");
    expect(lastDeclaration(".address-contact .address-name:focus-visible", "outline")).toBe("2px solid var(--accent)");
    expect(lastDeclaration(".address-selected .address-name", "text-decoration")).toBeUndefined();
  });
});
