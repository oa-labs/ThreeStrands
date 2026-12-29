import { describe, expect, it } from "vitest";
import {
  createNoteMarkdownParser,
  noteExternalHref,
  noteMarkdownSource,
  sanitizeNoteMarkdown,
} from "./noteMarkdown";

describe("noteExternalHref", () => {
  it("allows http and https addresses and rejects credentials", () => {
    expect(noteExternalHref("https://example.org/path")).toBe("https://example.org/path");
    expect(noteExternalHref(" http://example.org ")).toBe("http://example.org/");
    expect(noteExternalHref("https://user:pass@example.org/track")).toBeNull();
    expect(noteExternalHref("https://user@example.org/track")).toBeNull();
  });

  it("gates mailto and bare www links behind options", () => {
    expect(noteExternalHref("mailto:a@example.com")).toBeNull();
    expect(noteExternalHref("mailto:a@example.com", { allowMailto: true })).toBe("mailto:a@example.com");
    expect(noteExternalHref("www.example.com")).toBeNull();
    expect(noteExternalHref("www.example.com", { allowBareWww: true })).toBe("https://www.example.com/");
    expect(noteExternalHref("www.example.com", { allowMailto: true, allowBareWww: true })).toBe("https://www.example.com/");
  });

  it("rejects unsafe schemes, relative links, and malformed URLs", () => {
    for (const href of [
      "javascript:alert(1)",
      "JAVASCRIPT:alert(1)",
      "file:///etc/passwd",
      "data:text/html,<script>alert(1)</script>",
      "threestrands:contact/abc",
      "//example.org/track",
      "/relative/path",
      "relative/path",
      "https://[::1",
      "",
    ]) {
      expect(noteExternalHref(href)).toBeNull();
      expect(noteExternalHref(href, { allowMailto: true, allowBareWww: true })).toBeNull();
    }
  });
});

describe("noteMarkdownSource", () => {
  it("normalizes CRLF and strips only terminated YAML frontmatter", () => {
    expect(noteMarkdownSource("---\r\ntitle: Private\r\n---\r\nLine 1\r\nLine 2")).toBe("Line 1\nLine 2");
    expect(noteMarkdownSource("---\r\nunterminated\r\nBody")).toBe("---\nunterminated\nBody");
  });
});

describe("createNoteMarkdownParser and sanitizeNoteMarkdown", () => {
  const sample = [
    "---",
    "secret: yes",
    "---",
    "First line",
    "Second line",
    "",
    "| Item | Qty |",
    "| :--- | ---: |",
    "| Pears | 3 |",
    "",
    "[Docs](https://example.org/docs) [Mail](mailto:hi@example.org) [Creds](https://user:pass@example.org) [[Garden|The Garden]]",
    "",
    "<script>alert(1)</script><p>raw html</p><!-- comment -->",
    "",
    "![Alt](https://example.org/pixel.png)",
  ].join("\r\n");

  const render = (mode: "plain" | "published" | "interactive", md = sample) =>
    sanitizeNoteMarkdown(createNoteMarkdownParser({ mode }).parse(noteMarkdownSource(md), { async: false }), mode);

  it("preserves single line breaks, strips frontmatter and raw HTML, and keeps table align", () => {
    for (const mode of ["plain", "published", "interactive"] as const) {
      const html = render(mode);
      expect(html).not.toContain("secret");
      expect(html).toContain("First line<br>Second line");
      expect(html).toContain('align="left"');
      expect(html).toContain('align="right"');
      expect(html).not.toContain("script");
      expect(html).not.toContain("raw html");
      expect(html).not.toContain("comment");
      expect(html).not.toContain("<img");
      expect(html).not.toContain("user:pass");
    }
  });

  it("enforces per-mode link and wiki-link markup", () => {
    const plain = render("plain");
    expect(plain).not.toContain("<a ");
    expect(plain).not.toContain("<button");
    expect(plain).toContain("Docs Mail Creds The Garden");

    const published = render("published");
    expect(published).toContain('<a href="https://example.org/docs">Docs</a>');
    expect(published).not.toContain("mailto:");
    expect(published).not.toContain("<button");
    expect(published).toContain("The Garden");

    const interactive = render("interactive");
    expect(interactive).not.toContain("<a ");
    expect(interactive).toContain('<button type="button" class="inline-link" data-external="https://example.org/docs">Docs</button>');
    expect(interactive).toContain('<button type="button" class="inline-link" data-external="mailto:hi@example.org">Mail</button>');
    expect(interactive).toContain('<button type="button" class="inline-link" data-wiki="Garden">The Garden</button>');
    expect(interactive).toContain('<span class="muted">Alt</span>');
  });

  it("strips disallowed tags and unlisted aria/data attributes per mode", () => {
    const dirty = [
      '<a href="https://example.org" data-evil="1">Link</a>',
      '<img src="x" onerror="alert(1)">',
      '<input type="checkbox" checked>',
      '<button type="button" role="checkbox" aria-checked="true" aria-label="Task" aria-hidden="true" data-note-item="id-1" data-wiki="Note" data-external="https://example.org" data-evil="1" onclick="alert(1)">Go</button>',
    ].join("");

    const plain = sanitizeNoteMarkdown(dirty, "plain");
    expect(plain).toBe("LinkGo");

    const published = sanitizeNoteMarkdown(dirty, "published");
    expect(published).toBe('<a href="https://example.org">Link</a>Go');

    const interactive = sanitizeNoteMarkdown(dirty, "interactive");
    expect(interactive).not.toContain("<a ");
    expect(interactive).not.toContain("<img");
    expect(interactive).not.toContain("<input");
    expect(interactive).not.toContain("aria-hidden");
    expect(interactive).not.toContain("data-evil");
    expect(interactive).not.toContain("onclick");
    expect(interactive).toContain('aria-checked="true"');
    expect(interactive).toContain('aria-label="Task"');
    expect(interactive).toContain('data-note-item="id-1"');
    expect(interactive).toContain('data-wiki="Note"');
    expect(interactive).toContain('data-external="https://example.org"');
  });
});
