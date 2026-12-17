import { describe, expect, it } from "vitest";
import {
  collapseQuotedHistoryHtml,
  collapseQuotedHistoryText,
  sanitizeMessageHtml,
} from "./SafeMessage";
import { EMAIL_QUOTE_FOLDING_LIMITS } from "./emailRenderingPolicy";
import { buildThreadTextIndex, foldQuotedHistoryHtml, QUOTED_HISTORY_FOLD_ATTRIBUTE, type PriorThreadText } from "./quotedHistory";
import { emailRenderingFixtures } from "./test/emailRenderingFixtures";
import { threadTextIndex } from "./threadTextIndex";

const LIMITS = EMAIL_QUOTE_FOLDING_LIMITS;

describe("quoted history folding", () => {
  it("marks the fold at the same place in the folded and expanded documents", () => {
    const html = `<p>Current reply</p><div>On Mon, A. Sender wrote:</div><blockquote>Earlier message</blockquote>`;
    const fold = foldQuotedHistoryHtml(sanitizeMessageHtml(html));
    expect(fold).not.toBeNull();
    const marker = `<span ${QUOTED_HISTORY_FOLD_ATTRIBUTE}="" aria-hidden="true"></span>`;
    expect(fold!.visible).toBe(`<p>Current reply</p>${marker}`);
    expect(fold!.expanded.startsWith(`<p>Current reply</p>${marker}<div>On Mon, A. Sender wrote:</div>`)).toBe(true);
    expect(fold!.expanded.split(QUOTED_HISTORY_FOLD_ATTRIBUTE)).toHaveLength(2);

    const textOffset = foldQuotedHistoryHtml("Fixed now.<br><br>On Mon, A. Sender wrote:<blockquote>Earlier message</blockquote>");
    expect(textOffset!.expanded.indexOf(QUOTED_HISTORY_FOLD_ATTRIBUTE)).toBeLessThan(textOffset!.expanded.indexOf("On Mon"));
    expect(textOffset!.expanded.indexOf(QUOTED_HISTORY_FOLD_ATTRIBUTE)).toBeGreaterThan(textOffset!.expanded.indexOf("Fixed now."));
  });


  it("collapses generic original-message separators while preserving the current HTML", () => {
    const collapsed = collapseQuotedHistoryHtml(`
      <p>Current answer</p>
      <div>------ Original Message ------</div>
      <div>From A. Sender</div>
    `);

    expect(collapsed).toContain("Current answer");
    expect(collapsed).not.toContain("Original Message");
    expect(collapsed).not.toContain("From A. Sender");
  });

  it("does not hide a blockquote when it is the only message content", () => {
    expect(collapseQuotedHistoryHtml("<blockquote>A standalone quotation</blockquote>")).toBeNull();
  });

  it("folds semantic reply and forwarded markers without provider selectors", () => {
    const reply = collapseQuotedHistoryHtml(emailRenderingFixtures.reply);
    expect(reply).toContain("Here is my answer.");
    expect(reply).not.toContain("Earlier message content");

    const forwarded = collapseQuotedHistoryHtml(emailRenderingFixtures.forwarded);
    expect(forwarded).toContain("FYI, see below.");
    expect(forwarded).not.toContain("Original details.");
  });

  it("folds an 'On ... wrote:' opener whose 'wrote:' hard-wrapped onto its own line or node", () => {
    const acrossLineBreak = collapseQuotedHistoryHtml(emailRenderingFixtures.replyWrappedWroteLineBreak);
    expect(acrossLineBreak).toContain("Here is my answer.");
    expect(acrossLineBreak).not.toContain("Earlier message content");

    const acrossParagraphs = collapseQuotedHistoryHtml(emailRenderingFixtures.replyWrappedWroteParagraphs);
    expect(acrossParagraphs).toContain("Here is my answer.");
    expect(acrossParagraphs).not.toContain("Earlier message content");
  });

  it("keeps ambiguous quoted prose visible", () => {
    const html = "<p>My answer includes a quotation:</p><blockquote><p>Important cited text.</p></blockquote>";
    expect(collapseQuotedHistoryHtml(html)).toBeNull();
  });

  it("folds a trailing header-and-quote cluster without relying on provider markup", () => {
    const html = `<p>Current answer.</p><div><div>From: sender@example.com<br>Date: Tue, Sep 15, 2026<br>Subject: Details</div><blockquote>Earlier details.</blockquote></div>`;
    expect(collapseQuotedHistoryHtml(html)).toContain("Current answer.");
    expect(collapseQuotedHistoryHtml(html)).not.toContain("Earlier details.");
  });

  // These go through the real sanitize pass, which linkifies bare addresses
  // and so splits an attribution line across text nodes and an <a>.
  const foldSanitized = (html: string) => collapseQuotedHistoryHtml(sanitizeMessageHtml(html));
  const foldSanitizedWith = (html: string, prior?: PriorThreadText) => collapseQuotedHistoryHtml(sanitizeMessageHtml(html), prior);

  it.each([
    { fixture: "replyBorderedHeaderAfterSignature", visible: "Field Operations" },
    { fixture: "replyBorderedHeaderInSection", visible: "I'll bring the samples." },
  ] as const)("folds $fixture at the divider", ({ fixture, visible }) => {
    const fold = foldQuotedHistoryHtml(sanitizeMessageHtml(emailRenderingFixtures[fixture]));
    expect(fold?.visible).toContain(visible);
    expect(fold?.visible).not.toMatch(/border-top|From:|Earlier message content/);
    expect(fold?.expanded).toContain("Earlier message content.");
    expect(fold?.expanded).toMatch(/data-quoted-history-fold[^>]*><\/span>\s*<div style="[^"]*border-top/);
  });

  it.each([
    "border-top:0px solid #ccc",
    "border-top:1px none #ccc",
    "border-top:1px solid transparent",
    "border-top:1px solid rgba(0, 0, 0, 0)",
    "border:1px solid #ccc",
    "border-bottom:1px solid #ccc",
  ])("keeps the header and prose visible with %s", (style) => {
    expect(foldSanitized(`<p>Current reply</p><div style="${style}">
      From: morgan@example.com<br>Sent: Tuesday 9:30 AM<br>Subject: Supplies
    </div><p>Current notes.</p>`)).toBeNull();
  });

  it("does not treat a top border by itself as quoted history", () => {
    expect(foldSanitized('<p>Current reply</p><div style="border-top:1px solid #ccc">Current notes.</div>')).toBeNull();
  });

  it.each([
    { fixture: "replyAttributionWithLinkedAddress", current: "Thanks, that works.", quoted: "Earlier message content." },
    { fixture: "replyAttributionInsideCitation", current: "Sounds good.", quoted: "Earlier message content." },
    { fixture: "replyRuleThenHeaderBlock", current: "Thanks, will do.", quoted: "Earlier message content." },
    { fixture: "replyCompleteHeaderBlockWithoutQuote", current: "Thanks", quoted: "Earlier message content." },
    { fixture: "replyAngleQuotedLines", current: "This is resolved now.", quoted: "Earlier message content." },
    { fixture: "replyAngleQuotedLinesWithoutAttribution", current: "This is resolved now.", quoted: "Earlier message content." },
  ] as const)("folds a sanitized $fixture at its attribution", ({ fixture, current, quoted }) => {
    const folded = foldSanitized(emailRenderingFixtures[fixture]);
    expect(folded).toContain(current);
    expect(folded).not.toContain(quoted);
    expect(folded).not.toMatch(/wrote:|From:|Is this still happening/);
  });

  it("cuts before the quoting wrapper so the visible copy has no empty citation or rule", () => {
    expect(foldSanitized(emailRenderingFixtures.replyAttributionInsideCitation)).not.toContain("<blockquote");
    expect(foldSanitized(emailRenderingFixtures.replyRuleThenHeaderBlock)).not.toContain("<hr");
  });

  it("keeps an inline reply between quoted lines visible", () => {
    expect(foldSanitized(emailRenderingFixtures.inlineReplyBetweenQuotes)).toBeNull();
  });

  it("does not fold a mid-message header cluster that lacks a rule or complete fields", () => {
    const html = "<p>Notes from the call:</p><p>From: sender@example.com<br>To: team<br>Subject: Plan</p><p>My follow-up thoughts.</p>";
    expect(foldSanitized(html)).toBeNull();
  });

  it("does not treat a lone header-like line as quoted history", () => {
    expect(foldSanitized("<p>Answer.</p><p>Subject: budget review at 10:30</p><p>More answer.</p>")).toBeNull();
  });

  it.each([
    { lines: EMAIL_QUOTE_FOLDING_LIMITS.minQuoteRunLines - 1, folds: false },
    { lines: EMAIL_QUOTE_FOLDING_LIMITS.minQuoteRunLines, folds: true },
    { lines: EMAIL_QUOTE_FOLDING_LIMITS.minQuoteRunLines + 1, folds: true },
  ])("folds a trailing run of $lines '>' lines in HTML: $folds", ({ lines, folds }) => {
    const quoted = Array.from({ length: lines }, (_, index) => `&gt; quoted line ${index}`).join("<br>");
    const folded = foldSanitized(`Current answer<br><br>${quoted}`);
    if (folds) expect(folded).toBe("Current answer<br><br>");
    else expect(folded).toBeNull();
  });

  it.each([
    { length: EMAIL_QUOTE_FOLDING_LIMITS.maxAttributionLength - 1, folds: true },
    { length: EMAIL_QUOTE_FOLDING_LIMITS.maxAttributionLength, folds: true },
    { length: EMAIL_QUOTE_FOLDING_LIMITS.maxAttributionLength + 1, folds: false },
  ])("recognizes an attribution with a $length-character middle: $folds", ({ length, folds }) => {
    const folded = foldSanitized(`<p>Current answer</p><p>On ${"x".repeat(length)} wrote:</p><p>Earlier message content.</p>`);
    if (folds) expect(folded).toContain("Current answer");
    else expect(folded).toBeNull();
  });

  describe("repeated thread text", () => {
    const signature = "Sam Rivera<br>Engineering Lead, Example Co<br>555-0100";
    const earlier = "Can you check the feed?\n\nSam Rivera\nEngineering Lead, Example Co\n555-0100";
    const priorTo = (...texts: string[]) => buildThreadTextIndex(texts).before(texts.length);
    const reply = (sig: string) => `Fixed now.<br><br>${sig}<br><br>On Mon, A. Sender wrote:<blockquote>Is the feed fixed?</blockquote>`;

    it("extends a structural fold over a signature repeated from an earlier message", () => {
      const folded = foldSanitizedWith(reply(signature), priorTo(earlier));
      expect(folded).toContain("Fixed now.");
      expect(folded).not.toMatch(/Engineering Lead|wrote:/);
      expect(foldSanitizedWith(reply(signature))).toContain("Engineering Lead");
    });

    it.each([
      { fixture: "tableFooterWithEmptyQuote", earlier: "earlierTableReport", address: "123 Example Street", notice: "please unsubscribe", quoted: false },
      { fixture: "flowFooterWithEmptyQuote", earlier: "earlierFlowReport", address: "456 Demonstration Avenue", notice: "unsubscribe from future updates", quoted: false },
      { fixture: "tableFooterBeforeQuote", earlier: "earlierTableReport", address: "123 Example Street", notice: "please unsubscribe", quoted: true },
      { fixture: "flowFooterBeforeQuote", earlier: "earlierFlowReport", address: "456 Demonstration Avenue", notice: "unsubscribe from future updates", quoted: true },
    ] as const)("preserves the complete layout of $fixture", ({ fixture, earlier, address, notice, quoted }) => {
      const prior = threadTextIndex([{ bodyText: "", bodyHtml: emailRenderingFixtures[earlier] }]).before(1);
      const untrusted = emailRenderingFixtures[fixture].replace("<img ", '<img onerror="alert(1)" ')
        .replace('href="https://example.com/unsubscribe"', 'href="javascript:alert(2)"');
      const html = sanitizeMessageHtml(`${untrusted}<script>alert(3)</script>`);
      const fold = foldQuotedHistoryHtml(html, prior);
      if (quoted) {
        expect(fold).not.toBeNull();
        expect(fold!.visible).toContain(address);
        expect(fold!.visible).toContain(notice);
        expect(fold!.visible).not.toContain("Earlier quoted message.");
        expect(fold!.expanded).toContain("Earlier quoted message.");
        for (const output of [fold!.visible, fold!.expanded]) {
          expect(output).not.toMatch(/<script|onerror|javascript:|\ssrc="https:/);
          expect(output).toContain("data-blocked-src=");
        }
        const visible = new DOMParser().parseFromString(fold!.visible, "text/html");
        const original = new DOMParser().parseFromString(html, "text/html");
        expect(visible.querySelector("table, div[style]")!.outerHTML)
          .toBe(original.querySelector("table, div[style]")!.outerHTML);
      } else {
        expect(fold).toBeNull();
      }
    });

    it.each([
      "<blockquote></blockquote>",
      "<blockquote><div><br>&nbsp;\u200b</div></blockquote>",
      "<blockquote><span hidden>Repeated content from an earlier message.</span></blockquote>",
      "<blockquote><div>On Monday, A. Sender wrote:</div></blockquote>",
      '<blockquote><img src="https://example.com/tracker.gif" width="1" height="1"></blockquote>',
    ])("requires meaningful quoted text in %s", (quote) => {
      const html = `${emailRenderingFixtures.repeatedTableFooter}${quote}`;
      const prior = threadTextIndex([{ bodyText: "", bodyHtml: emailRenderingFixtures.earlierTableReport }]).before(1);
      expect(foldSanitizedWith(html, prior)).toBeNull();
      expect(foldSanitizedWith(`${emailRenderingFixtures.repeatedTableFooter}<div>On Monday, A. Sender wrote:</div>${quote}`, prior)).toBeNull();
    });

    it("keeps empty reply markers and quote runs visible in plain text", () => {
      const prior = priorTo(earlier);
      for (const suffix of ["On Monday, A. Sender wrote:", Array(EMAIL_QUOTE_FOLDING_LIMITS.minQuoteRunLines).fill(">").join("\n")]) {
        expect(collapseQuotedHistoryText(`New answer.\n${earlier}\n${suffix}`, prior)).toBeNull();
      }
    });

    it("can extend over an entire repeated layout without splitting it", () => {
      const html = `<p>Fixed now.</p><table><tr><td>${signature}</td></tr></table><div>On Monday, A. Sender wrote:</div><blockquote>Earlier question.</blockquote>`;
      const folded = foldSanitizedWith(html, priorTo(earlier));
      expect(folded).toBe("<p>Fixed now.</p>");
    });

    it("does not extend inside a shared table that already contains the quote", () => {
      const html = `<table><tr><td>Fixed now.<br><br>${signature}<div>On Monday, A. Sender wrote:</div><blockquote>Earlier question.</blockquote></td></tr></table>`;
      const folded = foldSanitizedWith(html, priorTo(earlier));
      expect(folded).toContain("Engineering Lead");
      expect(folded).not.toContain("Earlier question.");
    });

    it("does not split a wrapper whose layout is supplied by a stylesheet", () => {
      const html = `<p>Fixed now.</p><div class="signature-layout"><img src="https://example.com/logo.png"><div>${signature}</div></div><div>On Monday, A. Sender wrote:</div><blockquote>Earlier question.</blockquote>`;
      const folded = foldSanitizedWith(html, priorTo(earlier));
      expect(folded).toContain("Engineering Lead");
      expect(folded).not.toContain("Earlier question.");
    });

    it.each(["replyWithPaddedSignature", "replyWithLayoutSignature"] as const)(
      "folds the complete signature in %s when the quoted reply credits the same sender",
      (fixture) => {
        const html = sanitizeMessageHtml(emailRenderingFixtures[fixture]);
        const fold = foldQuotedHistoryHtml(html, undefined, "SAM@example.com");
        expect(fold?.visible).not.toContain("Field Operations");
        expect(fold?.visible).toContain("The workshop is booked.");
        expect(fold?.expanded).toContain("Field Operations");
        expect(fold?.expanded).toContain("Earlier workshop arrangements.");
        expect(fold?.expanded).not.toMatch(/\ssrc="https:\/\//);
        // Other consumers still inspect current content using the quote cut.
        expect(foldQuotedHistoryHtml(html)?.visible).toContain("Field Operations");
      },
    );

    it("requires a contiguous matching block in an earlier conversation message", () => {
      const html = sanitizeMessageHtml(emailRenderingFixtures.replyWithPaddedSignature);
      const isolated = html.slice(0, html.indexOf("<blockquote>")) + "<blockquote>Earlier question.</blockquote>";
      const prior = priorTo("Sam Rivera, Field Operations, Example Workshop. Workshop scheduling and support.");
      expect(foldQuotedHistoryHtml(isolated, prior, "sam@example.com")?.visible).not.toContain("Field Operations");
      const fragments = priorTo("Sam Rivera, Field Operations, Example Workshop.", "Workshop scheduling and support.");
      expect(foldQuotedHistoryHtml(isolated, fragments, "sam@example.com")?.visible).toContain("Field Operations");
    });

    it("keeps a complete signature visible when corroboration is ambiguous", () => {
      const reply = emailRenderingFixtures.replyWithPaddedSignature;
      const altered = [
        reply.replace("sam@example.com", "someone-else@example.com"),
        reply.replace("Workshop scheduling and ", "New schedule details and "),
        reply.replace("<blockquote>", "<div>").replace("</blockquote>", "</div>"),
        reply.replace("</blockquote>", "<p>New quoted text after the footer.</p></blockquote>"),
        reply.replace("Earlier workshop arrangements.</p>", "Earlier workshop arrangements.</p></blockquote><div>")
          .replace("support</a></p></div></blockquote>", "support</a></p></div></div>"),
        reply.replace("<hr>", '<img src="https://example.com/current.png"><hr>'),
      ];
      for (const html of altered) {
        const fold = foldQuotedHistoryHtml(sanitizeMessageHtml(html), undefined, "sam@example.com");
        expect(fold?.visible).toContain("Field Operations");
      }
    });

    it("keeps a signature the thread has not shown before", () => {
      expect(foldSanitizedWith(reply(signature), priorTo("Can you check the feed?"))).toContain("Engineering Lead");
    });

    it("only sees messages earlier than the one being folded", () => {
      const index = buildThreadTextIndex(["Can you check the feed?", earlier]);
      expect(foldSanitizedWith(reply(signature), index.before(1))).toContain("Engineering Lead");
      expect(foldSanitizedWith(reply(signature), index.before(2))).not.toContain("Engineering Lead");
    });

    it("normalizes quote markers, case, punctuation and line wrapping", () => {
      const index = buildThreadTextIndex(["> Alpha, BRAVO!\n> charlie\ndelta"]);
      expect(index.before(1).has("alpha bravo charlie delta")).toBe(true);
      expect(index.before(0).has("alpha bravo charlie delta")).toBe(false);
    });

    const words = (count: number, prefix = "w") => Array.from({ length: count }, (_, index) => `${prefix}${index}`).join(" ");

    it.each([
      { quoteWords: EMAIL_QUOTE_FOLDING_LIMITS.minCorroboratingShingles + EMAIL_QUOTE_FOLDING_LIMITS.shingleWords - 2, folds: false },
      { quoteWords: EMAIL_QUOTE_FOLDING_LIMITS.minCorroboratingShingles + EMAIL_QUOTE_FOLDING_LIMITS.shingleWords - 1, folds: true },
      { quoteWords: EMAIL_QUOTE_FOLDING_LIMITS.minCorroboratingShingles + EMAIL_QUOTE_FOLDING_LIMITS.shingleWords, folds: true },
    ])("requires corroboration inside a $quoteWords-word citation: $folds", ({ quoteWords, folds }) => {
      const copied = words(quoteWords, "cited");
      const prior = threadTextIndex([{ bodyText: "", bodyHtml: `${emailRenderingFixtures.earlierTableReport}<p>${copied}</p>` }]).before(1);
      const html = sanitizeMessageHtml(`${emailRenderingFixtures.repeatedTableFooter}<blockquote>${copied}</blockquote>`);
      const fold = foldQuotedHistoryHtml(html, prior);
      if (folds) {
        expect(fold).not.toBeNull();
        expect(fold!.visible).toContain("123 Example Street");
        expect(fold!.visible).toContain("please unsubscribe");
        expect(fold!.visible).not.toContain("cited0");
      } else {
        expect(fold).toBeNull();
      }
    });

    it.each([
      { sigWords: EMAIL_QUOTE_FOLDING_LIMITS.minCorroboratingShingles + EMAIL_QUOTE_FOLDING_LIMITS.shingleWords - 2, folds: false },
      { sigWords: EMAIL_QUOTE_FOLDING_LIMITS.minCorroboratingShingles + EMAIL_QUOTE_FOLDING_LIMITS.shingleWords - 1, folds: true },
      { sigWords: EMAIL_QUOTE_FOLDING_LIMITS.minCorroboratingShingles + EMAIL_QUOTE_FOLDING_LIMITS.shingleWords, folds: true },
    ])("extends over a $sigWords-word repeated signature: $folds", ({ sigWords, folds }) => {
      const sig = words(sigWords, "sig");
      const folded = foldSanitizedWith(reply(sig), priorTo(`Earlier question?\n\n${sig}`));
      expect(folded).toContain("Fixed now.");
      if (folds) expect(folded).not.toContain("sig0");
      else expect(folded).toContain("sig0");
    });

    it.each([
      { shift: -1, folds: false },
      { shift: 0, folds: true },
      { shift: 1, folds: true },
    ])("treats a ten-word line as repeated at the coverage limit (limit + $shift repeated words): $folds", ({ shift, folds }) => {
      const lineWords = 10;
      const repeatedWords = Math.ceil(lineWords * EMAIL_QUOTE_FOLDING_LIMITS.minSeenLineCoverage) + shift;
      const repeated = words(repeatedWords, "sig");
      const folded = foldSanitizedWith(reply(`${repeated} ${words(lineWords - repeatedWords, "new")}`.trim()), priorTo(`Earlier question?\n\n${repeated}`));
      if (folds) expect(folded).not.toContain("sig0");
      else expect(folded).toContain("sig0");
    });

    it.each([10, 11, 12, 100])("keeps %i repeated trailing words visible without quote evidence", (copiedWords) => {
      const copied = words(copiedWords, "old");
      const html = `<p>Agreed, ship it.</p><div>${copied}</div>`;
      expect(foldSanitizedWith(html, priorTo(copied))).toBeNull();
      expect(collapseQuotedHistoryText(`Agreed, ship it.\n\n${copied}`, priorTo(copied))).toBeNull();
    });

    it("confirms a lone trailing citation whose text came from the thread", () => {
      const html = "<p>Sounds right.</p><blockquote>we should move the launch to Friday</blockquote>";
      expect(foldSanitizedWith(html)).toBeNull();
      expect(foldSanitizedWith(html, priorTo("I think we should move the launch to Friday."))).toBe("<p>Sounds right.</p>");
    });

    it("keeps a citation of text the thread never contained", () => {
      const html = "<p>As the manual says:</p><blockquote>measure twice and cut once every time</blockquote>";
      expect(foldSanitizedWith(html, priorTo("Unrelated earlier message about budgets and timelines."))).toBeNull();
    });

    it("keeps repeated text that is followed by new text", () => {
      const copied = words(16, "old");
      expect(foldSanitizedWith(`<p>Intro.</p><div>${copied}</div><p>But here is my new answer.</p>`, priorTo(copied))).toBeNull();
    });

    it("falls back to the structural fold when the whole current message repeats earlier text", () => {
      const body = "Fixed now.<br><br>On Mon, A. Sender wrote:<blockquote>Is the feed fixed?</blockquote>";
      expect(foldSanitizedWith(body, priorTo("Fixed now.\n\nOn Mon, A. Sender wrote:\nIs the feed fixed?")))
        .toBe("Fixed now.<br><br>");
    });

    it("applies the same evidence to plain-text messages", () => {
      const prior = priorTo(earlier);
      const text = "Fixed now.\n\nSam Rivera\nEngineering Lead, Example Co\n555-0100\n\nOn Mon, A. Sender wrote:\n> Is the feed fixed?";
      expect(collapseQuotedHistoryText(text, prior)).toBe("Fixed now.");
      expect(collapseQuotedHistoryText(text)).toContain("Engineering Lead");

      const copied = words(12, "old");
      expect(collapseQuotedHistoryText(`Agreed.\n\n${copied}`, priorTo(copied))).toBeNull();
      expect(collapseQuotedHistoryText(`Agreed.\n\n${copied}\nNew closing thought.`, priorTo(copied))).toBeNull();
    });

  });


  describe("limit boundaries", () => {
    const current = "<p>Current answer</p>";
    const earlier = "<p>Earlier message content.</p>";
    const folds = (html: string) => foldSanitized(html) !== null;
    const textFolds = (text: string) => collapseQuotedHistoryText(text) !== null;

    // The reader counts characters in UTF-16 units (a string's length) and the
    // plain-text history code in the Rust crate must agree, so a name written
    // in accented, CJK or astral characters is not judged by its byte length.
    // `crates/mail-text/src/quoted_history.rs` carries the matching table.
    const letters = [
      { name: "ASCII", unit: "x", units: 1 },
      { name: "accented two-byte", unit: "é", units: 1 },
      { name: "CJK three-byte", unit: "名", units: 1 },
      { name: "astral surrogate-pair", unit: "😀", units: 2 },
    ];

    it.each(letters)("measures a $name attribution in characters: at and past the limit", ({ unit, units }) => {
      const fits = Math.floor(LIMITS.maxAttributionLength / units);
      for (const [count, expected] of [[fits - 1, true], [fits, true], [fits + 1, false]] as const) {
        const middle = unit.repeat(count);
        expect([count, textFolds(`Current answer\n\nOn ${middle} wrote:\n> Earlier message content.`)]).toEqual([count, expected]);
        expect([count, folds(`${current}<p>On ${middle} wrote:</p>${earlier}`)]).toEqual([count, expected]);
      }
    });

    it.each(letters)("measures a wrapped $name attribution in characters, counting the wrapped 'wrote:'", ({ unit, units }) => {
      // "On " + name, a space, and "wrote:" together stay within the limit.
      const fits = Math.floor((LIMITS.maxAttributionLength - "On  wrote:".length) / units);
      for (const [count, expected] of [[fits - 1, true], [fits, true], [fits + 1, false]] as const) {
        const name = unit.repeat(count);
        expect([count, textFolds(`Current answer\n\nOn ${name}\nwrote:\n> Earlier message content.`)]).toEqual([count, expected]);
        expect([count, folds(`${current}<p>On ${name}</p><p>wrote:</p>${earlier}`)]).toEqual([count, expected]);
      }
    });

    it("looks for a hard-wrapped 'wrote:' only within the lookahead lines", () => {
      const lookahead = LIMITS.wrappedAttributionLookaheadLines;
      for (const [between, expected] of [[lookahead - 2, true], [lookahead - 1, true], [lookahead, false]] as const) {
        const filler = Array.from({ length: between }, (_, index) => `Jane Doe ${index}`);
        const text = ["Current answer", "", "On Mon, Sep 21, 2026 at 2:33 PM", ...filler, "wrote:", "> Earlier message content."].join("\n");
        expect([between, textFolds(text)]).toEqual([between, expected]);
        const html = `${current}<div>On Mon, Sep 21, 2026 at 2:33 PM</div>${filler.map((line) => `<div>${line}</div>`).join("")}<div>wrote:</div>${earlier}`;
        expect([between, folds(html)]).toEqual([between, expected]);
      }
    });

    const headerLines = ["From: sender@example.com", "Sent: Tue, Sep 15, 2026", "To: team", "Subject: Plan", "Cc: boss@example.com"];

    it("reads a header cluster only up to its line limit", () => {
      // Four fields complete a cluster; the fourth (Subject) must land inside the limit.
      const complete = LIMITS.completeHeaderClusterFields;
      for (const [fillerLines, expected] of [[LIMITS.maxHeaderClusterLines - complete - 1, true], [LIMITS.maxHeaderClusterLines - complete, true], [LIMITS.maxHeaderClusterLines - complete + 1, false]] as const) {
        const filler = Array.from({ length: fillerLines }, (_, index) => `note ${index}`);
        const cluster = [headerLines[0], ...filler, ...headerLines.slice(1, complete)].join("<br>");
        expect([fillerLines, folds(`${current}<p>${cluster}</p>${earlier}`)]).toEqual([fillerLines, expected]);
      }
    });

    it("needs the complete number of header fields, with a Sent or Date, to fold without a quote", () => {
      const complete = LIMITS.completeHeaderClusterFields;
      for (const [fields, expected] of [[complete - 1, false], [complete, true], [complete + 1, true]] as const) {
        const cluster = headerLines.slice(0, fields).join("<br>");
        expect([fields, folds(`${current}<p>${cluster}</p>${earlier}`)]).toEqual([fields, expected]);
      }
      // Enough fields, but no Sent or Date: only a partial cluster.
      const undated = ["From: sender@example.com", "To: team", "Cc: boss@example.com", "Subject: Plan"].slice(0, complete).join("<br>");
      expect(folds(`${current}<p>${undated}</p>${earlier}`)).toBe(false);
    });

    it("needs the minimum number of header fields, with a quote beside them", () => {
      const min = LIMITS.minHeaderClusterFields;
      for (const [fields, expected] of [[min - 1, false], [min, true], [min + 1, true]] as const) {
        const cluster = headerLines.slice(0, fields).join("<br>");
        expect([fields, folds(`${current}<div><div>${cluster}</div><blockquote>Earlier details.</blockquote></div>`)]).toEqual([fields, expected]);
      }
    });

    it("folds only when the evidence reaches the score threshold", () => {
      // An attribution alone scores one point short of a header cluster plus a
      // quote; a header cluster alone scores below the threshold.
      expect(folds(`${current}<p>On Mon, A. Sender wrote:</p>${earlier}`)).toBe(true);
      const partial = headerLines.slice(0, LIMITS.minHeaderClusterFields).join("<br>");
      expect(folds(`${current}<p>${partial}</p>${earlier}`)).toBe(false);
      expect(folds(`${current}<p>${partial}</p><blockquote>Earlier details.</blockquote>`)).toBe(true);

      // The threshold itself is wired through: raising it past the attribution's score stops the fold.
      const mutable = LIMITS as { foldScoreThreshold: number };
      const original = mutable.foldScoreThreshold;
      try {
        mutable.foldScoreThreshold = original + 1;
        expect(folds(`${current}<p>On Mon, A. Sender wrote:</p>${earlier}`)).toBe(false);
        mutable.foldScoreThreshold = original - 1;
        expect(folds(`${current}<p>${partial}</p>${earlier}`)).toBe(true);
      } finally {
        mutable.foldScoreThreshold = original;
      }
    });
  });
});

describe("plain-text quoted history", () => {
  it("collapses an 'On ... wrote:' opener whose 'wrote:' hard-wrapped onto the next line", () => {
    const text = [
      "Please let me know if there are any other edits needed.",
      "",
      "On Mon, Sep 21, 2026 at 2:33 PM A. Sender <sender@example.com>",
      "wrote:",
      "",
      "> Yes, these are examples of several recurring issues.",
    ].join("\n");
    expect(collapseQuotedHistoryText(text)).toBe("Please let me know if there are any other edits needed.");
  });

  it("starts a plain-text header fold at the separator above the header, keeping every current line", () => {
    const current = Array.from({ length: 15 }, (_, index) => `Current line ${index}`);
    const header = ["From: A. Sender <sender@example.com>", "Sent: Monday, October 5, 2026 9:00 AM", "To: Reader", "Subject: Feed", "", "Earlier message"];
    expect(collapseQuotedHistoryText([...current, "", "________________________________", ...header].join("\n")))
      .toBe([...current, ""].join("\n").trimEnd());
    expect(collapseQuotedHistoryText(["Short reply", "", "-----", ...header].join("\n"))).toBe("Short reply");
  });

  it("does not fold a plain-text header block without a separator directly above it", () => {
    const header = ["From: A. Sender <sender@example.com>", "Sent: Monday 9:00 AM", "Subject: Feed", "", "Earlier message"];
    const reply = Array.from({ length: 13 }, (_, index) => `Reply line ${index}`);
    expect(collapseQuotedHistoryText(["Intro", "-----", ...reply, "", ...header].join("\n"))).toBeNull();
  });

  it("folds a plain-text '>' run only from the minimum run length", () => {
    const min = EMAIL_QUOTE_FOLDING_LIMITS.minQuoteRunLines;
    for (const [lines, folds] of [[min - 1, false], [min, true], [min + 1, true]] as const) {
      const quoted = Array.from({ length: lines }, (_, index) => `> line ${index}`);
      const result = collapseQuotedHistoryText(["Current answer", "", ...quoted].join("\n"));
      expect([lines, result]).toEqual([lines, folds ? "Current answer" : null]);
    }
  });
});
