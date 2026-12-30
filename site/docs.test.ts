// Site content checks that need no browser. They ran inside the Playwright site
// suite, which waits for the site build server; `pnpm test:site` now runs them
// first with Vitest (site/vitest.config.ts), so CI's site workflow still
// covers them.
import { readdirSync } from "node:fs";
import path from "node:path";
import { describe, expect, test } from "vitest";
import { renderChangelogPage } from "./changelog";
import { DOC_SLUGS, headingId, parseFrontMatter, renderDoc, reviewedNote, searchEntries } from "./docs";
import { searchDocs } from "./src/docsSearch";
import { GETTING_STARTED_STEPS } from "../src/gettingStartedSteps";
import { SETTINGS_HELP } from "../src/helpDocs";
import { TRANSFERRED_DATA } from "../src/settingsTransferCatalog";

describe("docs", () => {
  test("all help sections, app links, and old anchors resolve", () => {
    const docs = new Map(DOC_SLUGS.map((slug) => [slug, renderDoc(slug)]));
    const validate = (slug: string, section?: string) => {
      const doc = docs.get(slug as typeof DOC_SLUGS[number]);
      expect(doc, slug).toBeDefined();
      if (section) expect(doc!.html, `${slug}#${section}`).toContain(`id="${section}"`);
    };
    for (const help of [...GETTING_STARTED_STEPS.map((step) => ({ slug: step.docSlug, section: step.docSection })), ...Object.values(SETTINGS_HELP)]) validate(help.slug, help.section);
    for (const doc of docs.values()) {
      for (const match of doc.html.matchAll(/href="([\w-]+)\.html#([^"]+)"/g)) validate(match[1]!, match[2]);
    }
    for (const id of ["today", "search", "files", "trust-and-attachment-warnings"]) validate("triage", id);
    validate("compose", "suggestions-for-people-you-email-together");
    validate("getting-started", "proton-mail-bridge");
    validate("settings-and-sync", "replicated-sync");
    const transfer = docs.get("settings-and-sync")!.html;
    for (const item of TRANSFERRED_DATA) expect(transfer).toContain(item.label);
    expect(transfer).toContain("It is not a backup of mail, drafts, tasks, goals, or queued sends.");
    expect(transfer).toContain("import replaces");
  });

  test("a page is reviewed for a version, or for the upcoming release until the release fills in its version", () => {
    const page = (reviewed: string) => `---\ntitle: T\nnav: T\nsummary: S\nreviewed: ${reviewed}\n---\n## Section`;
    expect(renderDoc("triage", page("next")).reviewed).toBe("next");
    expect(renderDoc("triage", page("0.204.0")).reviewed).toBe("0.204.0");
    for (const invalid of ["upcoming", "v0.204.0", "0.204"]) expect(() => renderDoc("triage", page(invalid))).toThrow(/invalid reviewed version/);
    expect(reviewedNote("next")).toMatch(/^Content reviewed for the upcoming release\./);
    expect(reviewedNote("0.204.0")).toMatch(/^Content reviewed for v0\.204\.0\./);
  });

  test("stable explicit IDs survive title changes and duplicates fail at every level", () => {
    const source = "---\ntitle: T\nnav: T\nsummary: S\nreviewed: 0.178.10\n---\n";
    expect(renderDoc("triage", source + "## Renamed section {#original-link}").headings).toEqual([{ id: "original-link", text: "Renamed section" }]);
    expect(() => renderDoc("triage", source + "## A {#same}\n### B {#same}")).toThrow(/two sections/);
    expect(() => renderDoc("triage", source + "## A\n### B\n### B")).toThrow(/two sections/);
  });

  test("labeled callouts keep their content and ordinary quotations keep their semantics", () => {
    const source = "---\ntitle: T\nnav: T\nsummary: S\nreviewed: next\n---\n";
    const html = renderDoc("triage", source + "> **Tip** Use the [shortcut](#example).\n\n> A quotation.\n").html;
    expect(html).toContain('<div class="docs-callout docs-callout-tip">');
    expect(html).toContain('<strong>Tip</strong> Use the <a href="#example">shortcut</a>.');
    expect(html).toContain("<blockquote>\n<p>A quotation.</p>");
  });

  test("search indexes article bodies and headings with useful synonym matches", () => {
    const entries = searchEntries();
    for (const [query, target] of [
      ["backup", "settings-and-sync.html"],
      ["convert to task", "notes.html#note-tasks-and-checklists"],
      ["attachment", "files.html"],
      ["delayed send", "compose.html"],
      ["availability unknown", "calendar.html"],
      ["recovery phrase", "sync.html"],
      ["outlook", "getting-started.html"],
      ["icloud", "getting-started.html"],
      ["keychain", "troubleshooting.html"],
      ["Connected Assistant proposal", "keyboard-shortcuts.html"],
    ]) {
      if (query === undefined || target === undefined) throw new Error("expected query and target");
      expect(searchDocs(entries, query).some((match) => match.href.startsWith(target)), query).toBe(true);
    }
    expect(searchDocs(entries, "")).toEqual([]);
    expect(searchDocs(entries, "zzqnomatch")).toEqual([]);
    expect(searchDocs(entries, "mail").length).toBeLessThanOrEqual(12);
    for (const entry of entries) {
      const [file, id] = entry.href.split("#");
      const doc = renderDoc(file!.replace(".html", "") as typeof DOC_SLUGS[number]);
      if (id) expect(doc.html).toContain(`id="${id}"`);
      expect(entry.text).not.toContain("<ts-");
    }
  });

  test("every Markdown page is published, in sidebar order", () => {
    const sources = readdirSync(path.resolve("site/docs")).filter((file) => file.endsWith(".md")).map((file) => file.slice(0, -3));
    expect([...sources].sort()).toEqual([...DOC_SLUGS].sort());
    expect(DOC_SLUGS[0]).toBe("index");
  });

  test("the renderer requires front matter and keeps the page title out of the body", () => {
    expect(() => parseFrontMatter("## No front matter")).toThrow(/front matter/);
    expect(parseFrontMatter("---\ntitle: A: B\nnav: A\n---\nBody")).toEqual({ meta: { title: "A: B", nav: "A" }, body: "Body" });
    expect(() => renderDoc("triage", "---\ntitle: T\nnav: T\n---\nBody")).toThrow(/summary/);
    expect(() => renderDoc("triage", "---\ntitle: T\nnav: T\nsummary: S\nreviewed: 0.178.10\n---\n# Title")).toThrow(/start headings at ##/);
    expect(() => renderDoc("triage", "---\ntitle: T\nnav: T\nsummary: S\nreviewed: 0.178.10\n---\n## Same\n\n## Same")).toThrow(/two sections/);
    expect(headingId("Send, Undo, and <em>Send Later</em>")).toBe("send-undo-and-send-later");
  });
});

const fixture = [
  "# Changelog", "", "Repository preamble.", "",
  "## Unreleased", "", "### New", "- Not shipped yet.", "",
  "## 1.2.0 — 2026-10-14", "", "### New", "- A **bold** feature with `code`.", "", "### Fixed", "- A fix.", "",
  "## Highlights: Early Days", "", "How it started.", "", "### Improved", "- Summary entry.", "",
].join("\n");

describe("changelog", () => {
  test("renders released and summary sections, never Unreleased entries or the preamble", () => {
    const html = renderChangelogPage(fixture);
    expect(html).not.toContain("Not shipped yet");
    expect(html).not.toContain("Repository preamble");
    expect(html).toContain('<h2 id="v1-2-0">1.2.0</h2>');
    expect(html).toContain('<time datetime="2026-10-14">October 14, 2026</time>');
    expect(html).toContain("<li>A <strong>bold</strong> feature with <code>code</code>.</li>");
    expect(html).toContain('<h2 id="highlights-early-days">Highlights: Early Days</h2>');
    expect(html).toContain("<p>How it started.</p>");
    expect(() => renderChangelogPage(fixture.replace("### Fixed", "### Changes"))).toThrow(/groups are New, Improved, Fixed/);
  });
});
