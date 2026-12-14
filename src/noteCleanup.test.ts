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

  it("tightens a simple list, keeping a blank line after its heading and preserving line endings", () => {
    const source = "### Equipment\r\n\r\n\r\n* Tent\r\n \r\n\r\n* Lantern\r\n\r\n* Stove\r\n\r\nPack Friday.";
    const expected = "### Equipment\r\n\r\n* Tent\r\n* Lantern\r\n* Stove\r\n\r\nPack Friday.";
    expect(cleanupNoteFormatting(source)).toBe(expected);
    expect(cleanupNoteFormatting(expected)).toBe(expected);
  });

  it("tightens numbered items and preserves spacing between distinct lists", () => {
    const source = "1. Check the valves\n\n2. Fill the tank\n\n- Fuel\n\n* Spare parts";
    expect(cleanupNoteFormatting(source)).toBe("1. Check the valves\n2. Fill the tank\n\n- Fuel\n\n* Spare parts");
  });

  it.each([
    "- Luggage\n\n- Supplies\n\n  - Spare parts\n\n  - Tools",
    "- Luggage\n\n- Supplies\n\n  Load these last.\n\n- Tools",
    "> - Luggage\n>\n> - Supplies",
    "```text\n* Luggage\n\n* Supplies\n```",
    "$$\n* Luggage\n\n* Supplies\n$$",
    "---\npacking:\n- Luggage\n\n- Supplies\n---",
    "<!--\n* Luggage\n\n* Supplies\n-->",
    "\\* Literal marker\n\n\\* Another literal marker",
  ])("preserves spacing in protected or structured Markdown %#", (source) => {
    expect(cleanupNoteFormatting(source)).toBe(source);
  });

  it("applies layout suggestions only to eligible paragraphs without replacing text", () => {
    const markdown = "## Garden\n\nSpring supplies\n\nMulch\n\n- [ ] Turn soil\n\n```\nLeave this\n```\n";
    expect(noteLayoutCandidateLines(markdown)).toEqual([3, 5]);
    expect(applyNoteLayout(markdown, [
      { line: 3, style: "subheading" }, { line: 5, style: "bullet" }, { line: 7, style: "heading" }, { line: 10, style: "bullet" },
    ])).toBe("## Garden\n\n### Spring supplies\n\n- Mulch\n\n- [ ] Turn soil\n\n```\nLeave this\n```\n");
  });

  it("applies numbered and quote prefixes and ignores unknown styles", () => {
    const markdown = "Heat the oven\n\nMix the batter\n\nBake for twenty minutes\n\nIt was delicious, she wrote\n\nServe warm\n";
    expect(noteLayoutCandidateLines(markdown)).toEqual([1, 3, 5, 7, 9]);
    expect(applyNoteLayout(markdown, [
      { line: 1, style: "numbered" }, { line: 3, style: "numbered" }, { line: 5, style: "numbered" },
      { line: 7, style: "quote" }, { line: 9, style: "bold" as never },
    ])).toBe("1. Heat the oven\n\n1. Mix the batter\n\n1. Bake for twenty minutes\n\n> It was delicious, she wrote\n\nServe warm\n");
  });
});
