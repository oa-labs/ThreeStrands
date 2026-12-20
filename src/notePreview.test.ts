import { describe, expect, it } from "vitest";
import { NOTE_PREVIEW_CHARS, notePlainText, noteProseText, notePreview, noteInlineText } from "./notePreview";

// The same cases as `plain_text` in src-tauri/src/notes.rs.
describe("note previews", () => {
  it("drop Markdown syntax", () => {
    const body = "---\ntitle: x\n---\n## The Basics\n- **Dates (LOCKED):** Friday\n  * _Lodging_ ~~old~~ ==new== `code` see [VRBO](https://vrbo.com) <https://a.b>\n> quoted\n1. [ ] task [[Ada Lovelace|Ada]] [[Plan]] ![photo](x.png)\n---\n```js\nlet snake_case = 1;\n```\n| a | b |\n| --- | :-: |\n| 1 | 2 |\n\\*literal\\* 3 * 4";
    expect(notePlainText(body)).toBe("The Basics Dates (LOCKED): Friday Lodging old new code see VRBO https://a.b quoted task Ada Plan photo let snake_case = 1; a b 1 2 *literal* 3 4");
    expect(notePlainText("#hashtag and # heading")).toBe("#hashtag and # heading");
    expect(notePlainText("")).toBe("");
    expect(notePlainText("---\n\nA note after a rule")).toBe("A note after a rule");
    expect(noteInlineText("1. **Send** [mail](https://example.com)")).toBe("1. Send mail");
    expect(notePlainText("- () Round task\n- (X) Done\n- [] Checklist")).toBe("Round task Done Checklist");
    expect(notePlainText("See ![](attachment:0123456789abcdef0123456789abcdef)<!-- {\"width\":320} --> and [Plan.pdf](attachment:0123456789abcdef0123456789abcdef) <!-- open")).toBe("See and Plan.pdf");
  });

  it("omits wiki links from prose text while keeping literals and external links", () => {
    expect(noteProseText("- [10:00 am](threestrands:event/%7B%22id%22%3A%22e%22%7D) met with [Hector](threestrands:contact/%7B%7D) for [[My EO Software Consultancy Forum - December, 2026]]")).toBe("10:00 am met with Hector for");
    expect(noteProseText("- [[A]]\n- [[B|alias]]")).toBe("");
    expect(noteProseText("Spoke with consultant about [[Forum]].")).toBe("Spoke with consultant about .");
    expect(noteProseText("foo[[Bar]]baz")).toBe("foo baz");
    expect(noteProseText("```md\n[[InFence]]\n```\n`[[Literal]]` and ``x ` [[Double]]`` \\[[Escaped]] [Juniper](https://example.com)")).toBe("InFence [[Literal]] and x ` [[Double]] [[Escaped]] Juniper");
  });

  it("cut at the preview length", () => {
    const words = "words ".repeat(23);
    expect(notePreview(`${words}longer ending`)).toBe(`${words.trimEnd()}…`);
    const below = "a".repeat(NOTE_PREVIEW_CHARS - 1);
    expect(notePreview(below)).toBe(below);
    expect(notePreview("a".repeat(NOTE_PREVIEW_CHARS))).toBe("a".repeat(NOTE_PREVIEW_CHARS));
    expect(notePreview("a".repeat(NOTE_PREVIEW_CHARS + 1))).toBe(`${"a".repeat(NOTE_PREVIEW_CHARS - 1)}…`);
  });
});
