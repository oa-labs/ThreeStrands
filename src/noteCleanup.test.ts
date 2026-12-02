import { describe, expect, it } from "vitest";
import { docToMarkdown, markdownToDoc } from "@meowdown/core";
import { applyNoteLayout, cleanupNoteFormatting, noteLayoutCandidateLines } from "./noteCleanup";

describe("Note formatting cleanup", () => {
  it("restores imported bullets with either escape depth and preserves the wording", () => {
    const original = "## Supplies\r\n\\- Potting mix&#x20;\r\n\\\\- Spare tray\r\n\r\n## Schedule\r\n\r\n\\- Water on Friday";
    const expected = "## Supplies\r\n- Potting mix\r\n- Spare tray\r\n\r\n## Schedule\r\n\r\n- Water on Friday";
    expect(cleanupNoteFormatting(original)).toBe(expected);
    expect(cleanupNoteFormatting(expected)).toBe(expected);
    const parsed = markdownToDoc(cleanupNoteFormatting(original));
    expect(docToMarkdown(parsed)).toContain("- Potting mix\n- Spare tray");
  });

  it("preserves code, comments, quoted text, and deliberate escapes", () => {
    const original = [
      "---", "title: Spec", "\\- property", "---", "",
      "```text", "\\- fenced", "```", "",
      "    \\- indented", "", "> \\- quoted", "",
      "<!--", "\\- comment", "-->", "",
      "<pre>", "", "\\- raw HTML", "</pre>", "",
      "See `multi-line", "\\- code span`", "",
      "\\- [ ] literal checkbox", "", "\\- ( ) literal task", "",
      "- ( ) Real task <!-- threestrands-task:11111111-2222-4333-8444-555555555555 -->", "",
      "Keep C:\\path, \\*literal asterisks\\*, and a hard break\\",
    ].join("\n");
    expect(cleanupNoteFormatting(original)).toBe(original);
  });

  it("applies layout suggestions only to eligible paragraphs without replacing text", () => {
    const markdown = "## Garden\n\nSpring supplies\n\nMulch\n\n- [ ] Turn soil\n\n```\nLeave this\n```\n";
    expect(noteLayoutCandidateLines(markdown)).toEqual([3, 5]);
    expect(applyNoteLayout(markdown, [
      { line: 3, style: "subheading" }, { line: 5, style: "bullet" }, { line: 7, style: "heading" }, { line: 10, style: "bullet" },
    ])).toBe("## Garden\n\n### Spring supplies\n\n- Mulch\n\n- [ ] Turn soil\n\n```\nLeave this\n```\n");
  });
});
