import { afterEach, describe, expect, it, vi } from "vitest";
import { buildClipboardHtml, buildClipboardMarkdown, copyNoteToClipboard } from "./noteClipboard";
import { noteReferenceHref } from "./noteEntities";

const TASK_MARKER = "<!-- threestrands-task:00000000-0000-0000-0000-000000000000 -->";
const CONTACT_HREF = noteReferenceHref({ version: 1, kind: "contact", id: "ann@example.com" });

describe("clipboard Markdown", () => {
  it("puts the title first and ends with one newline", () => {
    expect(buildClipboardMarkdown("Groceries", "Milk\n\neggs\n\n\n")).toBe("# Groceries\n\nMilk\n\neggs\n");
  });

  it("omits a blank title or body", () => {
    expect(buildClipboardMarkdown("", "Milk")).toBe("Milk\n");
    expect(buildClipboardMarkdown("  ", "Milk")).toBe("Milk\n");
    expect(buildClipboardMarkdown("Groceries", "")).toBe("# Groceries\n");
    expect(buildClipboardMarkdown("", "")).toBe("");
  });

  it("drops terminated frontmatter and normalizes CRLF", () => {
    expect(buildClipboardMarkdown("T", "---\r\ntitle: private\r\n---\r\n\r\nBody\r\n")).toBe("# T\n\nBody\n");
  });

  it("keeps unterminated frontmatter as written", () => {
    expect(buildClipboardMarkdown("", "---\nnot closed\nBody")).toBe("---\nnot closed\nBody\n");
  });

  it.each([
    TASK_MARKER,
    "<!-- threestrands-plan:carried 2026-01-02 -->",
    "<!-- threestrands-plan:deferred 2026-01-02 -->",
    "<!-- threestrands-plan:dropped -->",
    "<!-- threestrands-origin:ai -->",
    "<!-- threestrands-follow-through -->",
  ])("drops the metadata comment %s with its preceding whitespace", (marker) => {
    expect(buildClipboardMarkdown("", `- ( ) Buy milk ${marker}`)).toBe("- ( ) Buy milk\n");
  });

  it("drops a run of metadata comments", () => {
    const body = `- ( ) Task <!-- threestrands-origin:ai --> <!-- threestrands-task:00000000-0000-0000-0000-000000000000 -->`;
    expect(buildClipboardMarkdown("", body)).toBe("- ( ) Task\n");
  });

  it("leaves user comments and unvalidated lookalikes as written", () => {
    const body = "Keep <!-- a note to self --> and <!-- threestrands-task:not-an-id -->.";
    expect(buildClipboardMarkdown("", body)).toBe(`${body}\n`);
  });

  it("reduces entity links to their labels", () => {
    expect(buildClipboardMarkdown("", `Ask [the baker](${CONTACT_HREF}) today.`)).toBe("Ask the baker today.\n");
    expect(buildClipboardMarkdown("", `Ask [**the baker**](${CONTACT_HREF}) today.`)).toBe("Ask **the baker** today.\n");
  });

  it("leaves wiki links, web links, and invalid entity hrefs as written", () => {
    const body = "See [[Recipes|other recipes]], [manual](https://example.org/manual), [draft](threestrands:contact/nope).";
    expect(buildClipboardMarkdown("", body)).toBe(`${body}\n`);
  });

  it("does not rewrite fenced or inline code", () => {
    const body = [
      "```",
      `- ( ) Code ${TASK_MARKER}`,
      `[label](${CONTACT_HREF})`,
      "```",
      "",
      `Inline \`- ( ) Code ${TASK_MARKER}\` and \`[label](${CONTACT_HREF})\`.`,
    ].join("\n");
    expect(buildClipboardMarkdown("", body)).toBe(`${body}\n`);
  });
});

describe("clipboard HTML", () => {
  it("puts the escaped title first, then the published body", () => {
    expect(buildClipboardHtml(`A <b> & "c"`, "Some **text**.")).toBe(
      "<h1>A &lt;b&gt; &amp; &quot;c&quot;</h1><p>Some <strong>text</strong>.</p>\n",
    );
  });

  it("omits a blank title", () => {
    expect(buildClipboardHtml("", "Some text.")).toBe("<p>Some text.</p>\n");
  });

  it("never lets scripts or private destinations reach the HTML", () => {
    const html = buildClipboardHtml("T", [
      "<script>alert(1)</script>",
      `[bad](javascript:alert%281%29) [mail](${CONTACT_HREF})`,
      `[manual](https://example.org/manual)`,
    ].join("\n\n"));
    expect(html).toContain("<h1>T</h1>");
    expect(html).toContain('<a href="https://example.org/manual">manual</a>');
    expect(html).not.toMatch(/script|javascript:|threestrands:|<img/);
    expect(html).toContain("bad");
    expect(html).toContain("mail");
  });
});

const previousClipboard = Object.getOwnPropertyDescriptor(navigator, "clipboard");
const previousClipboardItem = Object.getOwnPropertyDescriptor(globalThis, "ClipboardItem");

afterEach(() => {
  if (previousClipboard) Object.defineProperty(navigator, "clipboard", previousClipboard);
  else Reflect.deleteProperty(navigator, "clipboard");
  if (previousClipboardItem) Object.defineProperty(globalThis, "ClipboardItem", previousClipboardItem);
  else Reflect.deleteProperty(globalThis, "ClipboardItem");
});

class FakeClipboardItem {
  constructor(readonly data: Record<string, Blob>) {}
}

describe("copyNoteToClipboard", () => {
  it("writes Markdown and HTML together", async () => {
    const write = vi.fn(async (_items: FakeClipboardItem[]) => undefined);
    Object.defineProperty(globalThis, "ClipboardItem", { configurable: true, value: FakeClipboardItem });
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { write, writeText: vi.fn() } });

    await copyNoteToClipboard("Groceries", "Milk");

    expect(write).toHaveBeenCalledTimes(1);
    const [item] = write.mock.calls[0]![0];
    if (!item) throw new Error("expected clipboard item");
    await expect(item.data["text/plain"]!.text()).resolves.toBe("# Groceries\n\nMilk\n");
    await expect(item.data["text/html"]!.text()).resolves.toBe("<h1>Groceries</h1><p>Milk</p>\n");
  });

  it("falls back to writeText without ClipboardItem", async () => {
    Reflect.deleteProperty(globalThis, "ClipboardItem");
    const writeText = vi.fn(async () => undefined);
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });

    await copyNoteToClipboard("Groceries", "Milk");

    expect(writeText).toHaveBeenCalledWith("# Groceries\n\nMilk\n");
  });

  it("falls back to writeText when clipboard.write is unavailable", async () => {
    Object.defineProperty(globalThis, "ClipboardItem", { configurable: true, value: FakeClipboardItem });
    const writeText = vi.fn(async () => undefined);
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });

    await copyNoteToClipboard("Groceries", "Milk");

    expect(writeText).toHaveBeenCalledWith("# Groceries\n\nMilk\n");
  });

  it("propagates a rejected write", async () => {
    Object.defineProperty(globalThis, "ClipboardItem", { configurable: true, value: FakeClipboardItem });
    const write = vi.fn(async () => { throw new Error("denied"); });
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { write, writeText: vi.fn() } });

    await expect(copyNoteToClipboard("Groceries", "Milk")).rejects.toThrow("denied");
  });
});
