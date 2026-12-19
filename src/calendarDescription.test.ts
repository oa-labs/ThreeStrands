import { afterEach, describe, expect, it } from "vitest";
import { calendarDescriptionText, isLongEventDescription } from "./calendarDescription";

describe("calendarDescriptionText", () => {
  afterEach(() => {
    delete (window as { calendarDescriptionProbe?: boolean }).calendarDescriptionProbe;
  });

  it("turns line breaks into newlines instead of showing literal tags", () => {
    expect(
      calendarDescriptionText(
        "<br/>Phone: +1 262-735-5488, PIN: 812868058<br/>Phone: +1 406-616-2916, PIN: 270438939",
      ),
    ).toBe("Phone: +1 262-735-5488, PIN: 812868058\nPhone: +1 406-616-2916, PIN: 270438939");
  });

  it("separates block elements and list items onto their own lines", () => {
    expect(
      calendarDescriptionText(
        "<p>Agenda</p><ul>\n  <li>Roadmap</li>\n  <li>Hiring</li>\n</ul><div><b>Join</b> by phone</div>",
      ),
    ).toBe("Agenda\nRoadmap\nHiring\nJoin by phone");
  });

  it("decodes entities and keeps link text", () => {
    expect(calendarDescriptionText('R&amp;D sync &mdash; <a href="https://example.com/doc">notes</a>')).toBe(
      "R&D sync — notes",
    );
  });

  it("leaves plain-text descriptions verbatim, including angle brackets and newlines", () => {
    expect(calendarDescriptionText("Budget < $5k & timeline > Q3\n\nBring laptops")).toBe(
      "Budget < $5k & timeline > Q3\n\nBring laptops",
    );
  });

  it("hides standalone colon/tilde separators while retaining meeting details", () => {
    const separator = "-::~:~::~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~:~::~:~::-";
    expect(calendarDescriptionText([
      "Review the roadmap", separator,
      "Join: https://video.example.com/planning", "PIN: 123456",
      "Please do not edit this section.", separator, "Bring laptops",
    ].join("\r\n"))).toBe([
      "Review the roadmap", "Join: https://video.example.com/planning", "PIN: 123456",
      "Please do not edit this section.", "Bring laptops",
    ].join("\r\n"));
  });

  it("hides separators after flattening HTML blocks, line breaks, and entities", () => {
    expect(calendarDescriptionText(
      "<div>Agenda</div><div>&#58;&#58;~:~::~:~:~:~:</div>" +
      '<p>Join <a href="https://video.example.org/review">review</a><br>Phone: +1 555 123 4567</p>' +
      "<div> :~:~:~:~:~: </div><p>Bring notes</p>",
    )).toBe("Agenda\nJoin review\nPhone: +1 555 123 4567\nBring notes");
  });

  it("preserves inline markers and other punctuation and handles separator-only descriptions", () => {
    const text = "Keep :~:~:~: here\n12:30 — 13:30\n---\n:~\n~= approximate\nBudget notes";
    expect(calendarDescriptionText(text)).toBe(text);
    expect(calendarDescriptionText("  -::~:~::~:~:~::- \n:~:~:~:~:\n")).toBe("");
  });

  it("drops script and style content without running it", () => {
    const text = calendarDescriptionText(
      "<style>body{background:url(https://tracker.example/bg.png)}</style>" +
        "<script>window.calendarDescriptionProbe = true</script>" +
        '<img src="https://tracker.example/pixel.png" onerror="window.calendarDescriptionProbe = true">Dial in',
    );
    expect(text).toBe("Dial in");
    expect((window as { calendarDescriptionProbe?: boolean }).calendarDescriptionProbe).toBeUndefined();
  });
});

describe("isLongEventDescription", () => {
  it("keeps short agendas unclamped up to six estimated lines", () => {
    expect(isLongEventDescription("Growth Strategy\nFinal budget number\nTraining day")).toBe(false);
    expect(isLongEventDescription("Line 1\nLine 2\nLine 3\nLine 4\nLine 5\nLine 6")).toBe(false);
  });

  it("clamps descriptions with seven or more lines, including blank lines", () => {
    expect(isLongEventDescription("Join meeting\n\nPhone: +1 555 0100\nPIN: 123456\n\nMore numbers\nHelp")).toBe(true);
  });

  it("clamps a single long paragraph that wraps beyond six lines", () => {
    expect(isLongEventDescription("a".repeat(6 * 44))).toBe(false);
    expect(isLongEventDescription("a".repeat(6 * 44 + 1))).toBe(true);
  });
});
