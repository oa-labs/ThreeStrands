import { describe, expect, it } from "vitest";
import { sanitizeStyleSheet } from "./emailStyleSheet";
import { EMAIL_CSS_LIMITS } from "./emailRenderingPolicy";
import { extractSafeStyleSheet, sanitizeMessageHtml } from "./SafeMessage";

describe("sanitizeStyleSheet", () => {
  it("keeps an allowlisted property/value under a media query and a class selector", () => {
    const css = sanitizeStyleSheet(`
      .dark-logo { display: none; }
      @media (prefers-color-scheme: dark) {
        .light-logo { display: none; }
        .dark-logo { display: inline-block; }
      }
    `);
    expect(css).toContain("@media (prefers-color-scheme: dark)");
    expect(css).toContain(".dark-logo");
    expect(css).toContain("display: inline-block");
  });

  it("keeps a unitless zero font-size in table and flow layouts", () => {
    // A responsive table that hides a desktop-only image cell on small screens.
    const table = sanitizeStyleSheet(`
      @media only screen and (max-width: 600px) {
        td.desktop-only img { display: none !important; font-size: 0 !important; line-height: 0 !important; max-height: 0 !important; }
      }
    `);
    expect(table).toContain("font-size: 0 !important");
    expect(table).toContain("line-height: 0 !important");
    // An inline-block row that removes whitespace gaps between its children.
    const flow = sanitizeStyleSheet(".row { font-size: 0; } .row > .item { display: inline-block; font-size: 14px; }");
    expect(flow).toContain("font-size: 0;");
    expect(flow).toContain("font-size: 14px");
    // Negative and malformed zeros stay out.
    expect(sanitizeStyleSheet(".row { font-size: -0; }")).toBe("");
    expect(sanitizeStyleSheet(".row { font-size: 0 url(https://tracker.invalid); }")).toBe("");
  });

  it("preserves basic floats used to separate email action links", () => {
    const css = sanitizeStyleSheet(".open-action { float: right; }");
    expect(css).toContain("float: right");

    const body = sanitizeMessageHtml('<a href="https://example.com" style="float:right">Open</a>');
    expect(body).toContain("float: right");
  });

  it("keeps a sender's list-marker reset on element selectors so UA markers don't leak", () => {
    // Two structurally different real-world shapes that both repurpose a list
    // as layout and reset its markers: a flex <ul> nav bar and an <ol> footer.
    // Without the list-marker family these list-style-* lines were dropped
    // while the surrounding layout survived, so the default decimal/disc
    // markers rendered — the "1." "2." other clients suppress.
    const nav = sanitizeStyleSheet(`
      ul {
        list-style-type: none;
        list-style-position: outside;
        padding: 0px;
        margin: 0px;
        display: flex;
        flex-direction: row;
        flex-wrap: nowrap;
        width: 100%;
      }
    `);
    expect(nav).toContain("list-style-type: none");
    expect(nav).toContain("list-style-position: outside");
    expect(nav).toContain("display: flex");

    const footer = sanitizeStyleSheet(".footer ol { list-style: none; margin: 0; padding: 0; }");
    expect(footer).toContain("[data-email-root] .footer ol");
    expect(footer).toContain("list-style: none");
  });

  it("still refuses a remote list-marker image inside a stylesheet", () => {
    const css = sanitizeStyleSheet("ol { list-style-image: url(https://tracker.invalid/dot.gif); color: red; }");
    expect(css).toContain("color: red");
    expect(css).not.toContain("list-style-image");
    expect(css).not.toContain("url(");
  });

  it("keeps safe theme overrides and scopes them to the message root", () => {
    const css = sanitizeStyleSheet(`
      @media (prefers-color-scheme: dark) {
        .wrapper { background-color: #000000; color: #000000; display: block; }
      }
    `, "dark");
    expect(css).toContain('[data-email-root][data-theme="dark"] .wrapper');
    expect(css).not.toContain('[data-email-root] [data-email-root]');
    expect(css).toContain("background-color: #000000");
    expect(css).toContain("display: block");
  });

  it("resolves color-scheme media against the selected light theme", () => {
    const css = sanitizeStyleSheet(`
      @media (prefers-color-scheme: dark) { .copy { color: white; } }
      @media (prefers-color-scheme: light) { .copy { color: black; } }
    `, "light");
    expect(css).toContain('[data-email-root][data-theme="light"] .copy');
    expect(css).toContain("color: black");
    expect(css).not.toContain("color: white");
  });

  it("drops active/resource at-rules while keeping safe responsive media queries", () => {
    const css = sanitizeStyleSheet(`
      @import url(https://tracker.invalid/evil.css);
      @font-face { font-family: "Evil"; src: url(https://tracker.invalid/evil.woff); }
      @keyframes flash { from { opacity: 0; } to { opacity: 1; } }
      @supports (display: grid) { .x { color: red; } }
      @media (min-width: 100px) { .x { color: red; } }
      @media screen { .x { color: blue; } }
    `);
    expect(css).toContain("@media (min-width: 100px)");
    expect(css).toContain("@media screen");
    expect(css).toContain("color: red");
    expect(css).not.toContain("@font-face");
    expect(css).not.toContain("@import");
    expect(css).not.toContain("@keyframes");
    expect(css).not.toContain("@supports");
  });

  it("drops ambiguous mixed themed media branches", () => {
    expect(sanitizeStyleSheet("@media (prefers-color-scheme: dark), screen { .x { color: red; } }", "dark")).toBe("");
  });

  it("parses selector lists, rewrites global roots, and scopes every selector", () => {
    const css = sanitizeStyleSheet(`
      body, .safe-one { color: red; }
      html { color: red; }
      :root { color: red; }
      * { color: red; }
      * > .also-unsafe { color: red; }
      .safe-two, div.safe-three { color: blue; }
    `);
    expect(css).toContain("[data-email-root]");
    expect(css).toContain("[data-email-root] .safe-one");
    expect(css).toContain("[data-email-root] .safe-two");
    expect(css).toContain("[data-email-root] div.safe-three");
    expect(css).not.toMatch(/\bbody\b/);
    expect(css).not.toMatch(/\bhtml\b/);
    expect(css).not.toMatch(/:root/);
    expect(css).toContain("[data-email-root] *");
  });

  it("drops properties outside the allowlist, and the fixed value of an allowed position", () => {
    const css = sanitizeStyleSheet(`
      .x {
        position: fixed;
        top: 0;
        animation: spin 1s infinite;
        cursor: pointer;
        content: "injected";
        color: red;
      }
    `);
    expect(css).toContain("color: red");
    expect(css).not.toContain("position");
    expect(css).toContain("top: 0");
    expect(css).not.toContain("animation");
    expect(css).not.toContain("cursor");
    expect(css).not.toContain("content:");
  });

  it("keeps the allowed position values, so only fixed is rejected", () => {
    const css = sanitizeStyleSheet(".a { position: absolute; } .b { position: relative; } .c { position: fixed; } .d { position: sticky; }");
    expect(css).toContain(".a");
    expect(css).toContain("position: absolute");
    expect(css).toContain("position: relative");
    expect(css).not.toContain("fixed");
    expect(css).not.toContain("sticky");
  });

  it("drops any declaration whose value carries a url(), even on an otherwise-allowed property", () => {
    // Generated background images are allowed, but this
    // guards the general case: a selector can match zero, one, or many
    // elements, so there's no single DOM node to gate through the image
    // proxy the way inline style="background-image:..." and <img src> both
    // are — so no property may carry url() here, full stop.
    const css = sanitizeStyleSheet('.x { background: url(https://tracker.invalid/pixel.gif); color: red; }');
    expect(css).toContain("color: red");
    expect(css).not.toContain("url(");
    expect(css).not.toContain("background");
  });

  describe("HTML comment markers (<!-- and -->) between rules", () => {
    it("keeps a stylesheet wrapped in one comment pair spanning lines", () => {
      const css = sanitizeStyleSheet([
        "<!--",
        "/* Style Definitions */",
        "p.MsoNormal, div.MsoNormal",
        "\t{margin:0in;",
        "\tfont-size:12.0pt;}",
        "@page WordSection1",
        "\t{size:8.5in 11.0in;}",
        "-->",
      ].join("\n"));
      expect(css).toContain("[data-email-root] p.MsoNormal, [data-email-root] div.MsoNormal");
      expect(css).toMatch(/margin:\s*0in/);
      expect(css).not.toContain("--");
      expect(css).not.toContain("@page");
    });

    it("keeps rules between several markers sharing lines with them and a media query", () => {
      const css = sanitizeStyleSheet(
        "<!-- .lead { margin: 0; } --> <!-- @media (max-width: 600px) { .lead { margin: 0 0 8px; } } --><!--.foot{color:#333}-->",
      );
      expect(css).toContain("[data-email-root] .lead { margin: 0; }");
      expect(css).toContain("@media (max-width: 600px)");
      expect(css).toContain("[data-email-root] .foot{color:#333}");
      expect(css).not.toContain("--");
    });

    it("leaves markers inside strings and comments as written", () => {
      const css = sanitizeStyleSheet('<!-- /* --> */ [title="-->"] { color: red; } [title=\'<!--\'] { color: blue; } -->');
      expect(css).toContain("/* --> */");
      expect(css).toContain('[title="-->"] { color: red; }');
      expect(css).toMatch(/\[title='[^']*!--'\] \{ color: blue; \}/);
      expect(css).not.toContain("<");
    });

    it("still drops unsafe at-rules and declarations inside a wrapped stylesheet", () => {
      const css = sanitizeStyleSheet(
        '<!-- @import url("https://evil.example/x.css"); .a { color: red; background-image: url("https://evil.example/t.png"); } -->',
      );
      expect(css).toBe("[data-email-root] .a { color: red; }");
    });

    it("keeps a wrapped </style> breakout attempt escaped", () => {
      const css = sanitizeStyleSheet('<!-- [title="--></style><script>alert(1)</script>"] { color: red; } -->');
      expect(css).not.toContain("</style");
      expect(css).not.toContain("<script");
      expect(css).not.toContain("<");
    });
  });

  it("returns an empty string for unparseable CSS instead of throwing", () => {
    expect(sanitizeStyleSheet("{{{ not css at all ]]]")).toBe("");
  });

  it("escapes a literal < so a crafted selector or value can't break out of the <style> tag", () => {
    // A quoted attribute-selector value is a free-form string as far as CSS
    // syntax is concerned — nothing about parsing it as a selector rejects
    // "</style><script>alert(1)</script>" appearing inside the quotes.
    const css = sanitizeStyleSheet('[title="</style><script>alert(1)<\\/script>"] { color: red; }');
    expect(css).not.toContain("</style");
    expect(css).not.toContain("<script");
    expect(css).not.toContain("<");
    // The rule itself survives; only the raw-text breakout is neutralized.
    expect(css).toMatch(/^\[data-email-root\] \[title="[^"]*&lt;script>[^"]*"\] \{ color: red; \}$/);
  });

  describe("media-query width bound (EMAIL_CSS_LIMITS.maxAbsolutePx)", () => {
    const limit = EMAIL_CSS_LIMITS.maxAbsolutePx;

    it.each(["min-width", "max-width"])("keeps %s below and at the limit and drops it above", (feature) => {
      for (const width of [limit - 1, limit]) {
        const css = sanitizeStyleSheet(`@media (${feature}: ${width}px) { .x { color: red; } }`);
        expect(css).toContain(`@media (${feature}: ${width}px)`);
        expect(css).toContain("color: red");
      }
      expect(sanitizeStyleSheet(`@media (${feature}: ${limit + 1}px) { .x { color: red; } }`)).toBe("");
    });

    it("drops the whole query when any and-joined or comma-listed width is above the limit", () => {
      expect(sanitizeStyleSheet(`@media screen and (min-width: ${limit}px) { .x { color: red; } }`)).toContain(`(min-width: ${limit}px)`);
      expect(sanitizeStyleSheet(`@media screen and (min-width: 100px) and (max-width: ${limit + 1}px) { .x { color: red; } }`)).toBe("");
      expect(sanitizeStyleSheet(`@media (max-width: 600px), (min-width: ${limit + 1}px) { .x { color: red; } }`)).toBe("");
    });
  });
});

describe("extractSafeStyleSheet + sanitizeMessageHtml integration", () => {
  it("supports a stylesheet-driven dark-mode image swap end to end", () => {
    const html = `
      <style>
        .light-logo { display: inline-block; }
        .dark-logo { display: none; }
        @media (prefers-color-scheme: dark) {
          .light-logo { display: none; }
          .dark-logo { display: inline-block; }
        }
      </style>
      <img class="light-logo" src="https://example.com/logo-light.png">
      <img class="dark-logo" src="https://example.com/logo-dark.png">
    `;
    const styleSheet = extractSafeStyleSheet(html);
    expect(styleSheet).toContain("@media (prefers-color-scheme: dark)");
    expect(styleSheet).toContain(".dark-logo");

    const body = sanitizeMessageHtml(html);
    expect(body).toContain('class="light-logo"');
    expect(body).toContain('class="dark-logo"');
    // <style> tags themselves are still stripped from the body by
    // DOMPurify — extractSafeStyleSheet pulls them from the original html
    // independently and the caller places the result in <head> instead.
    expect(body).not.toContain("<style");
  });

  it("supports a stylesheet-driven dark-mode table-row swap scoped to the selected theme", () => {
    // Structurally different from the image swap: the swapped elements are
    // table rows carrying text, and the reader-selected theme (not the OS)
    // decides which branch applies.
    const html = `
      <style>
        .dark-row { display: none; }
        @media (prefers-color-scheme: dark) {
          .light-row { display: none; }
          .dark-row { display: table-row; background-color: #111111; color: #eeeeee; }
        }
      </style>
      <table role="presentation">
        <tr class="light-row"><td>Light banner</td></tr>
        <tr class="dark-row"><td>Dark banner</td></tr>
      </table>
    `;
    const dark = extractSafeStyleSheet(html, "dark");
    expect(dark).toContain('[data-email-root][data-theme="dark"] .dark-row');
    expect(dark).toContain("display: table-row");
    expect(dark).not.toContain("prefers-color-scheme");

    const light = extractSafeStyleSheet(html, "light");
    expect(light).toContain("[data-email-root] .dark-row");
    expect(light).not.toContain("display: table-row");

    const body = sanitizeMessageHtml(html);
    expect(body).toContain('class="light-row"');
    expect(body).toContain('class="dark-row"');
    expect(body).not.toContain("<style");
  });

  it("keeps a class-targeted paragraph reset from a stylesheet wrapped in an HTML comment", () => {
    const html = `<html><head>
<meta name="Generator" content="Microsoft Word 15 (filtered medium)">
<style><!--
@font-face
\t{font-family:Aptos;}
p.MsoNormal, li.MsoNormal, div.MsoNormal
\t{margin:0in;
\tfont-size:12.0pt;
\tfont-family:"Aptos",sans-serif;
\tmso-ligatures:standardcontextual;}
div.WordSection1
\t{page:WordSection1;}
--></style></head>
<body><div class="WordSection1">
<p class="MsoNormal"><span style="font-size:11.0pt">Hello,<o:p></o:p></span></p>
<p class="MsoNormal"><span style="font-size:11.0pt"><o:p>&nbsp;</o:p></span></p>
<p class="MsoNormal"><span style="font-size:11.0pt">Thanks.<o:p></o:p></span></p>
</div></body></html>`;
    const styleSheet = extractSafeStyleSheet(html);
    expect(styleSheet).toContain("[data-email-root] p.MsoNormal");
    expect(styleSheet).toMatch(/margin:\s*0in/);

    const body = sanitizeMessageHtml(html);
    expect(body.match(/<p class="MsoNormal">/g)).toHaveLength(3);
  });
  it.each([
    {
      layout: "flow",
      html: `<style><!--
.lead, .body-copy
\t{margin:0in;
\tfont-size:12.0pt;}
--></style><section><p class="lead">Hello,</p><p class="body-copy">&nbsp;</p><p class="lead">Thanks.</p></section>`,
      selector: ".lead",
      kept: 2,
    },
    {
      layout: "table",
      html: `<style><!--
td.note
\t{padding:0in 5.4pt;
\tfont-size:11pt;}
--></style><table><tr><td class="note">Hello,</td></tr><tr><td class="note">Thanks.</td></tr></table>`,
      selector: "td.note",
      kept: 2,
    },
  ])("keeps a stylesheet wrapped in an HTML comment for $layout markup with no Word class names", ({ html, selector, kept }) => {
    const styleSheet = extractSafeStyleSheet(html);
    expect(styleSheet).toContain(`[data-email-root] ${selector}`);
    expect(styleSheet).toMatch(/(?:margin|padding):\s*0in/);
    expect(styleSheet).not.toContain("<!--");
    const body = sanitizeMessageHtml(html);
    expect(body).not.toContain("<style");
    expect(body.match(/class="(?:lead|note)"/g)).toHaveLength(kept);
  });


  it("produces no stylesheet when the message has none", () => {
    expect(extractSafeStyleSheet("<p>Hello</p>")).toBe("");
  });
});
