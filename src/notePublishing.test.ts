import { describe, expect, it } from "vitest";
import { renderPublishedNoteBody } from "./notePublishing";

describe("public note rendering", () => {
  it("preserves Markdown formatting and shows record links without their destinations", () => {
    const html = renderPublishedNoteBody([
      "## Baking", "",
      "Use **whole wheat** and see [[Local recipes|other recipes]].",
      "Read the [oven manual](https://example.org/manual) before using the oven.",
      "Ask [the baker](threestrands:contact/example) or see [the mail](threestrands:conversation/example).",
      "[Local handbook](/file) and [recipe card](attachment:recipe).", "",
      "- (x) Preheat the oven", "- [ ] Mix", "",
      "`[[Example code]]`",
    ].join("\n"));
    expect(html).toContain("<h2>Baking</h2>");
    expect(html).toContain("<strong>whole wheat</strong>");
    expect(html).toContain("other recipes");
    expect(html).toContain('<a href="https://example.org/manual">oven manual</a>');
    expect(html).toContain("Ask the baker or see the mail.");
    expect(html).toContain("Local handbook and recipe card.");
    expect(html).toContain("☑ Preheat the oven");
    expect(html).toContain("☐ Mix");
    expect(html).toContain("<code>[[Example code]]</code>");
    expect(html).not.toMatch(/Local recipes|threestrands:|attachment:|href="\/file"/);
  });

  it("keeps authored lines, explicit breaks, and paragraph boundaries", () => {
    const html = renderPublishedNoteBody([
      "**Garden:** North plot",
      "**Crop:** Peas",
      "**Status:** Planted  ",
      "Water after lunch\\",
      "Check the soil",
      "",
      "Next visit on Friday.",
    ].join("\r\n"));
    expect(html).toContain(
      "<p><strong>Garden:</strong> North plot<br><strong>Crop:</strong> Peas<br>"
      + "<strong>Status:</strong> Planted<br>Water after lunch<br>Check the soil</p>",
    );
    expect(html).toContain("<p>Next visit on Friday.</p>");
  });

  it("excludes private metadata, embedded images, and active HTML", () => {
    const html = renderPublishedNoteBody([
      "---", "reference: private-metadata", "---", "",
      "Photo ![flour on a worktop](https://example.org/tracking.png)",
      "![remote asset](attachment:local-id)", "",
      "[unknown](javascript:alert%281%29) [network path](//example.org/track)",
      "[user info](https://user:pass@example.org/track)", "",
      "<script>alert(1)</script>", "",
      '<img src="https://example.org/pixel" onerror="alert(1)">', "",
      "- [x] Mixed <!-- threestrands-task:00000000-0000-0000-0000-000000000000 -->",
    ].join("\r\n"));
    expect(html).toContain("flour on a worktop");
    expect(html).toContain("remote asset");
    expect(html).toContain("☑ Mixed");
    expect(html).not.toMatch(/private-metadata|local-id|https:|track\)|<img|<script|onerror|javascript:|user:pass|threestrands-task|href=/);
  });
});
