import { afterEach, describe, expect, it, vi } from "vitest";
import { sanitizeMessageHtml } from "./SafeMessage";
import { collapseQuotedHistoryHtml } from "./quotedHistory";
import { formatShortcutStep } from "./shortcutLabels";
import {
  applyCodeBlockEnter,
  applyListShortcut,
  composeHtmlToText,
  draftTextToComposeHtml,
  applyFormattingShortcut,
  formattingShortcutFor,
  formattingShortcuts,
  forwardedComposeHtml,
  insertHtmlAtRange,
  pastedHtmlToComposeHtml,
  pastedLinkHref,
  pastedMarkdownToComposeHtml,
  tabSeparatedToComposeHtml,
  plainTextToHtml,
  selectionFormattingHints,
  sanitizeComposeHtml,
  serializeComposeBody,
  serializeComposeHtml,
  splitReplyQuote,
} from "./richText";

const event = (key: string, options: KeyboardEventInit = {}) =>
  new KeyboardEvent("keydown", { key, ...options });

afterEach(() => {
  vi.restoreAllMocks();
  document.body.innerHTML = "";
});

describe("Markdown clipboard formatting", () => {
  it.each([
    "Shipping note\n  Leave by the side door",
    "- One line",
    "- Outer\n  - Inner",
    "> Previously agreed",
    "    keep my indentation",
    "Use \\*literal asterisks\\*",
    "details at https://example.com or orders@example.com",
  ])("leaves ambiguous or plain clipboard content alone (%s)", (text) => {
    expect(pastedMarkdownToComposeHtml(text)).toBeNull();
  });

  it("keeps a single paragraph inline", () => {
    expect(pastedMarkdownToComposeHtml("a **bold** or *quiet* option"))
      .toBe("a <strong>bold</strong> or <em>quiet</em> option");
  });

  it("formats blocks without adding newlines outside the authored content", () => {
    const root = document.createElement("div");
    root.innerHTML = pastedMarkdownToComposeHtml([
      "## Packing guide", "", "- Containers", "  - Glass", "- Labels", "",
      "3. Seal", "4. Stack", "", "See the [guide](https://example.com/guide) or run `pack`.",
      "", "```sh", "pack --dry-run", "", "pack --check", "```",
    ].join("\r\n"))!;
    expect(root.querySelector("p > strong")).toHaveTextContent("Packing guide");
    expect(root.querySelector("ul ul > li")).toHaveTextContent("Glass");
    expect(root.querySelector("ol")).toHaveAttribute("start", "3");
    expect(root.querySelector("a")).toHaveAttribute("href", "https://example.com/guide");
    expect(root.querySelector("span")).toHaveStyle({ fontFamily: "monospace" });
    expect(root.querySelector("pre")?.textContent).toBe("pack --dry-run\n\npack --check\n");
    root.querySelector("pre")?.replaceChildren();
    expect(root.innerHTML).not.toMatch(/>\n[ \t]*</);
  });

  it("converts a pasted table to a styled HTML table with alignment and inline formatting", () => {
    const html = pastedMarkdownToComposeHtml([
      "| # | Epic | Hours |",
      "| :--- | :---: | ---: |",
      "| **1** | `get-quote` | 6–12 |",
      "| 2 | [Notes](https://example.com/notes) | 3 |",
    ].join("\n"))!;
    const root = document.createElement("div");
    root.innerHTML = html;
    const table = root.querySelector<HTMLElement>("table")!;
    const headerCells = root.querySelectorAll<HTMLElement>("thead th");
    const bodyCells = root.querySelectorAll<HTMLElement>("tbody td");
    expect(table).not.toBeNull();
    expect(headerCells).toHaveLength(3);
    expect(root.querySelectorAll("tbody tr")).toHaveLength(2);
    const headerCell = (index: number) => {
      const cell = headerCells[index];
      if (!cell) throw new Error(`expected header cell ${index}`);
      return cell;
    };
    const bodyCell = (index: number) => {
      const cell = bodyCells[index];
      if (!cell) throw new Error(`expected body cell ${index}`);
      return cell;
    };
    expect(headerCell(0)).toHaveTextContent("#");
    expect(headerCell(0).style.textAlign).toBe("left");
    expect(headerCell(1).style.textAlign).toBe("center");
    expect(headerCell(2).style.textAlign).toBe("right");
    expect(bodyCell(0).querySelector("strong")).toHaveTextContent("1");
    expect(bodyCell(1).querySelector("span")).toHaveTextContent("get-quote");
    expect(bodyCell(2)).toHaveTextContent("6–12");
    expect(bodyCell(4).querySelector("a")).toHaveAttribute("href", "https://example.com/notes");
    expect(table.style.borderCollapse).toBe("collapse");
    expect(bodyCell(0).style.verticalAlign).toBe("top");
    expect(bodyCell(0).style.paddingTop).toBe("4px");
    const stray: string[] = [];
    root.querySelectorAll("table, thead, tbody, tr").forEach((parent) => {
      parent.childNodes.forEach((child) => {
        if (child instanceof Text && child.data.includes("\n") && !child.data.trim()) stray.push(child.data);
      });
    });
    expect(stray).toEqual([]);
    expect(html).not.toMatch(/>\n[ \t]*</);
  });

  it("keeps clipboard HTML and images inert and strips unsafe link destinations", () => {
    const root = document.createElement("div");
    root.innerHTML = pastedMarkdownToComposeHtml(
      "**Example** <img src=x onerror=alert(1)> ![photo](https://example.com/pixel) [unsafe](javascript:alert(1))",
    )!;
    expect(root.querySelector("strong")).toHaveTextContent("Example");
    expect(root.querySelector("img, script, a[href]")).toBeNull();
    expect(root.textContent).toContain("<img src=x onerror=alert(1)>");
    expect(root.textContent).toContain("![photo](https://example.com/pixel)");
    expect(root.querySelector("a")).toHaveTextContent("unsafe");
  });

  it("keeps a tab after opening hashes literal instead of a heading", () => {
    expect(pastedMarkdownToComposeHtml("#\tfoo")).toBeNull();
    expect(pastedMarkdownToComposeHtml("  #\tfoo")).toBeNull();
    expect(pastedMarkdownToComposeHtml("###\tfoo bar")).toBeNull();
    const root = document.createElement("div");
    root.innerHTML = pastedMarkdownToComposeHtml("#\tfoo **bold**")!;
    expect(root.textContent).toBe("#\tfoo bold");
    expect(root.querySelector("strong")).toHaveTextContent("bold");
  });

  it("still treats hashes followed by a space as a heading", () => {
    const root = document.createElement("div");
    root.innerHTML = pastedMarkdownToComposeHtml("# Title")!;
    expect(root.querySelector("p > strong")).toHaveTextContent("Title");
  });

  it("keeps a #-tab line literal beside a real heading", () => {
    const root = document.createElement("div");
    root.innerHTML = pastedMarkdownToComposeHtml("#\tEpic\tScope\n\n# Title")!;
    expect(root.textContent).toContain("#\tEpic\tScope");
    expect(Array.from(root.querySelectorAll("strong"), (node) => node.textContent)).toEqual(["Title"]);
  });
});

describe("tab-separated clipboard tables", () => {
  it("turns the screenshot TSV into a table instead of a heading and tabbed paragraph", () => {
    const root = document.createElement("div");
    root.innerHTML = tabSeparatedToComposeHtml([
      "#\tEpic\tScope\tHours",
      "1\tHierarchy discovery and mapping\tWork with Brian …\t6–12",
      "2\tAPI client\t…\t12–20",
    ].join("\n"))!;
    expect(Array.from(root.querySelectorAll("thead th"), (cell) => cell.textContent)).toEqual(["#", "Epic", "Scope", "Hours"]);
    expect(Array.from(root.querySelectorAll("tbody tr:first-child td"), (cell) => cell.textContent))
      .toEqual(["1", "Hierarchy discovery and mapping", "Work with Brian …", "6–12"]);
    expect(root.querySelectorAll("tbody tr")).toHaveLength(2);
  });

  it("trims cells and accepts CRLF with one trailing newline", () => {
    const root = document.createElement("div");
    root.innerHTML = tabSeparatedToComposeHtml("  A  \t B \r\n1\t2\r\n")!;
    expect(Array.from(root.querySelectorAll("th"), (cell) => cell.textContent)).toEqual(["A", "B"]);
    expect(Array.from(root.querySelectorAll("tbody td"), (cell) => cell.textContent)).toEqual(["1", "2"]);
  });

  it("linkifies cell URLs without Markdown parsing", () => {
    const root = document.createElement("div");
    root.innerHTML = tabSeparatedToComposeHtml("Name\tSite\n**Literal**\thttps://example.com")!;
    expect(root.querySelector("strong")).toBeNull();
    expect(root.querySelector("tbody td")).toHaveTextContent("**Literal**");
    expect(root.querySelector("a")).toHaveAttribute("href", "https://example.com");
  });

  it.each([
    ["unequal tab counts", "A\tB\n1\t2\t3"],
    ["one line only", "A\tB"],
    ["one line with a trailing newline", "A\tB\n"],
    ["a blank line in between", "A\tB\n\n1\t2"],
    ["two trailing newlines", "A\tB\n1\t2\n\n"],
    ["no tabs", "A B\n1 2"],
    ["tab-indented lines", "\tconst a = 1;\n\tconst b = 2;"],
    ["an empty header cell", "A\t\n1\t2"],
  ])("refuses %s", (_name, text) => {
    expect(tabSeparatedToComposeHtml(text)).toBeNull();
  });
});

describe("clipboard HTML tables", () => {
  const render = (html: string) => {
    const root = document.createElement("div");
    root.innerHTML = pastedHtmlToComposeHtml(html)!;
    return root;
  };

  it("keeps a rendered table with formatting, cell alignment, and surrounding text", () => {
    const root = render(
      "<p>Before</p>"
      + '<table><thead><tr><th>#</th><th>Epic</th><th align="right">Hours</th></tr></thead>'
      + '<tbody><tr><td>1</td><td><strong>Hierarchy</strong> mapping</td><td style="text-align: right">6–12</td></tr></tbody></table>'
      + "<p>After</p>",
    );
    expect(Array.from(root.querySelectorAll("p"), (node) => node.textContent)).toEqual(["Before", "After"]);
    expect(Array.from(root.querySelectorAll("thead th"), (cell) => cell.textContent)).toEqual(["#", "Epic", "Hours"]);
    const headerCell = root.querySelectorAll<HTMLElement>("thead th")[2];
    const bodyCell = root.querySelectorAll<HTMLElement>("tbody td")[2];
    if (!headerCell || !bodyCell) throw new Error("expected right-aligned cells");
    expect(headerCell.style.textAlign).toBe("right");
    expect(root.querySelector("tbody td strong")).toHaveTextContent("Hierarchy");
    expect(bodyCell.style.textAlign).toBe("right");
  });

  it("trims pretty-printed indentation at the edges of cells and paragraphs", () => {
    const root = render("<p>\n  Intro\n</p>\n<table>\n  <tr>\n    <th>\n      Epic\n    </th>\n  </tr>\n  <tr>\n    <td>\n      <strong>Mapping</strong> work\n    </td>\n  </tr>\n</table>");
    expect(root.querySelector("p")!.innerHTML).toBe("Intro");
    expect(root.querySelector("th")!.innerHTML).toBe("Epic");
    expect(root.querySelector("td")!.innerHTML).toBe("<strong>Mapping</strong> work");
  });

  it("drops document wrappers, fragment markers, and head-only elements", () => {
    const root = render(
      '<html><head><title>Secret title</title><style>p{color:red}</style><meta charset="utf-8">'
      + '<link rel="stylesheet" href="https://tracker.invalid/x.css"></head><body><!--StartFragment-->'
      + "<table><tr><th>A</th></tr><tr><td>1</td></tr></table><!--EndFragment--></body></html>",
    );
    expect(root.querySelector("table")).not.toBeNull();
    expect(root.querySelector("script, style, head, meta, title, link")).toBeNull();
    expect(root.textContent).not.toContain("Secret title");
    expect(root.innerHTML).not.toContain("StartFragment");
  });

  it("turns headings into bold paragraphs and collapses pretty-printed whitespace outside <pre>", () => {
    const root = render([
      "<h2>Packing    guide</h2>",
      "<table>",
      "  <thead>",
      "    <tr><th>Item</th></tr>",
      "  </thead>",
      "  <tbody>",
      "    <tr><td>  Tape and",
      "      labels  </td></tr>",
      "  </tbody>",
      "</table>",
      "<pre>keep   spacing",
      "  intact</pre>",
    ].join("\n"));
    expect(root.querySelector("p > strong")?.textContent).toBe("Packing guide");
    expect(root.querySelector("tbody td")).toHaveTextContent("Tape and labels");
    expect(root.querySelector("pre")?.textContent).toBe("keep   spacing\n  intact");
    const stray: string[] = [];
    root.querySelectorAll("table, thead, tbody, tr").forEach((parent) => {
      parent.childNodes.forEach((child) => {
        if (child instanceof Text && child.data.includes("\n") && !child.data.trim()) stray.push(child.data);
      });
    });
    expect(stray).toEqual([]);
  });

  it.each([
    ["no table", "<p>Hello <b>world</b></p>"],
    ["empty html", ""],
    ["a colspan over 1", '<table><tr><th colspan="2">A</th></tr><tr><td>1</td></tr></table>'],
    ["a rowspan over 1", '<table><tr><th rowspan="2">A</th></tr><tr><td>1</td></tr></table>'],
    ["a table nested in a cell", "<table><tr><td><table><tr><td>inner</td></tr></table></td></tr></table>"],
  ])("falls back to plain text for %s", (_name, html) => {
    expect(pastedHtmlToComposeHtml(html)).toBeNull();
  });

  it("keeps colspan and rowspan of 1", () => {
    const root = render('<table><tr><th colspan="1" rowspan="1">A</th></tr><tr><td>1</td></tr></table>');
    expect(root.querySelector("th")).toHaveTextContent("A");
  });

  it("strips active content, unsafe destinations, images, and sender styling", () => {
    const html = pastedHtmlToComposeHtml(
      '<p onclick="alert(1)" style="font-family: Arial; margin-left: 48px; color: red">Hi <font color="red" face="Arial">warm</font></p>'
      + "<script>alert(1)</script><style>p{background:url(https://tracker.invalid)}</style>"
      + '<iframe src="https://tracker.invalid"></iframe>'
      + '<img src="https://tracker.invalid/pixel" onerror="alert(1)" alt="pixel">'
      + '<img src="data:image/png;base64,iVBORw0KGgo=" alt="data">'
      + '<table style="background:url(https://tracker.invalid);position:fixed" onclick="alert(1)"><tr>'
      + '<th style="text-align: center; background:url(https://tracker.invalid); position:absolute">Item</th></tr>'
      + '<tr><td><a href="javascript:alert(1)" onclick="alert(1)">bad</a> <a href="https://example.com">ok</a></td></tr></table>',
    )!;
    const root = document.createElement("div");
    root.innerHTML = html;
    expect(root.querySelector("script, style, iframe, img, font")).toBeNull();
    expect(root.querySelector("[onclick], [onerror]")).toBeNull();
    expect(html).not.toMatch(/tracker|url\(|position|background|alert|javascript:|Arial|48px/);
    const paragraph = root.querySelector<HTMLElement>("p")!;
    expect(paragraph).toHaveTextContent("Hi warm");
    expect(paragraph.style.fontFamily).toBe("");
    expect(paragraph.style.marginLeft).toBe("");
    expect(paragraph.style.color).toBe("");
    const header = root.querySelector<HTMLElement>("th")!;
    expect(header.style.textAlign).toBe("center");
    expect(header.style.backgroundImage).toBe("");
    expect(header.style.position).toBe("");
    expect(root.querySelector<HTMLElement>("table")!.style.borderCollapse).toBe("collapse");
    const links = Array.from(root.querySelectorAll("a"));
    const firstLink = links[0];
    const secondLink = links[1];
    if (!firstLink || !secondLink) throw new Error("expected links");
    expect(firstLink).toHaveTextContent("bad");
    expect(firstLink.hasAttribute("href")).toBe(false);
    expect(secondLink).toHaveAttribute("href", "https://example.com");
  });

  it("removes hidden content", () => {
    const root = render(
      "<p>Shown</p><p hidden>hidden words</p>"
      + '<p style="display:none">ghost words</p><p style="visibility: hidden">invisible words</p>'
      + "<table><tr><th>A</th></tr><tr><td>1</td></tr></table>",
    );
    expect(root.querySelector("p")).toHaveTextContent("Shown");
    expect(root.querySelectorAll("p")).toHaveLength(1);
    expect(root.textContent).not.toContain("hidden words");
    expect(root.textContent).not.toContain("ghost words");
    expect(root.textContent).not.toContain("invisible words");
  });
});

describe("Superhuman formatting shortcuts", () => {
  it("registers every formatting combo from the Superhuman shortcut sheet", () => {
    // Fixed-Width and Code Block are additions beyond the Superhuman sheet:
    // Superhuman has neither, so the keys are ours to choose. Code Block
    // follows the 7/8/9 block formats.
    expect(formattingShortcuts.map(({ title, key }) => [title, key])).toEqual([
      ["Bold", "Mod+b"],
      ["Italics", "Mod+i"],
      ["Underline", "Mod+u"],
      ["Hyperlink", "Mod+k"],
      ["Color", "Mod+Shift+c"],
      ["Strikethrough", "Mod+Shift+x"],
      ["Fixed-Width", "Mod+Shift+m"],
      ["Numbered List", "Mod+Shift+7"],
      ["Bulleted List", "Mod+Shift+8"],
      ["Quote", "Mod+Shift+9"],
      ["Code Block", "Mod+Shift+0"],
      ["Normal Text", "Mod+0"],
      ["Clear Formatting", "Mod+\\"],
      ["Indent List", "Tab"],
      ["Outdent List", "Shift+Tab"],
      ["Increase Indent", "Mod+]"],
      ["Decrease Indent", "Mod+["],
    ]);
  });

  it("matches shifted number shortcuts by physical digit key", () => {
    expect(formattingShortcutFor(event("&", { metaKey: true, shiftKey: true, code: "Digit7" }))?.title).toBe("Numbered List");
    expect(formattingShortcutFor(event("*", { ctrlKey: true, shiftKey: true, code: "Digit8" }))?.title).toBe("Bulleted List");
    expect(formattingShortcutFor(event("(", { metaKey: true, shiftKey: true, code: "Digit9" }))?.title).toBe("Quote");
  });

  it("executes formatting and normalizes hyperlink destinations", () => {
    const editor = document.createElement("div");
    document.body.append(editor);
    const execute = vi.fn(() => true);
    Object.defineProperty(document, "execCommand", { configurable: true, value: execute });

    const bold = formattingShortcuts.find(({ id }) => id === "format.bold")!;
    const link = formattingShortcuts.find(({ id }) => id === "format.link")!;
    expect(applyFormattingShortcut(editor, bold)).toBe(true);
    expect(applyFormattingShortcut(editor, link, () => "example.com")).toBe(true);

    expect(execute).toHaveBeenNthCalledWith(1, "bold", false, "");
    expect(execute).toHaveBeenNthCalledWith(2, "createLink", false, "https://example.com");
  });

  it("uses Tab for list indentation only when the caret is in a list item", () => {
    const editor = document.createElement("div");
    editor.innerHTML = "<ul><li>Item</li></ul><p>Outside</p>";
    document.body.append(editor);
    const execute = vi.fn(() => true);
    Object.defineProperty(document, "execCommand", { configurable: true, value: execute });
    const indent = formattingShortcuts.find(({ id }) => id === "format.indentList")!;

    expect(applyFormattingShortcut(editor, indent)).toBe(false);
    const range = document.createRange();
    range.selectNodeContents(editor.querySelector("li")!);
    const selection = window.getSelection()!;
    selection.removeAllRanges();
    selection.addRange(range);
    expect(applyFormattingShortcut(editor, indent)).toBe(true);
    expect(execute).toHaveBeenCalledWith("indent", false, "");
  });
});

describe("selection formatting hints", () => {
  it("offers the everyday formats with footer-style key labels", () => {
    expect(selectionFormattingHints.map(({ title, key }) => [title, formatShortcutStep(key, "mac")])).toEqual([
      ["Bold", "⌘B"],
      ["Italics", "⌘I"],
      ["Clear Formatting", "⌘\\"],
      ["Hyperlink", "⌘K"],
      ["Normal Text", "⌘0"],
      ["Code Block", "⇧⌘0"],
      ["Strikethrough", "⇧⌘X"],
      ["Bulleted List", "⇧⌘8"],
      ["Numbered List", "⇧⌘7"],
    ]);
  });
});

describe("clearing formatting", () => {
  it("removes inline formatting and links through the browser editor", () => {
    const execute = vi.fn(() => true);
    Object.defineProperty(document, "execCommand", { configurable: true, value: execute });
    const editor = document.createElement("div"); document.body.append(editor);
    applyFormattingShortcut(editor, formattingShortcuts.find((shortcut) => shortcut.id === "format.clear")!);
    expect(execute.mock.calls).toEqual([["removeFormat"], ["unlink"]]);
  });

  it("returns selected headings and code blocks to normal text without losing the selection", () => {
    const execute = vi.fn(() => true);
    Object.defineProperty(document, "execCommand", { configurable: true, value: execute });
    const editor = document.createElement("div");
    editor.innerHTML = "<h1>Heading</h1><pre>Code</pre>"; document.body.append(editor);
    const range = document.createRange(); range.selectNodeContents(editor);
    window.getSelection()!.removeAllRanges(); window.getSelection()!.addRange(range);
    applyFormattingShortcut(editor, formattingShortcuts.find((shortcut) => shortcut.id === "format.normal")!);
    expect(window.getSelection()!.toString()).toBe("HeadingCode");
    expect(execute).toHaveBeenCalledWith("formatBlock", false, "p");
  });
});

describe("list marker shortcuts", () => {
  const placeCaretAtEnd = (node: Node) => {
    const range = document.createRange();
    range.selectNodeContents(node);
    range.collapse(false);
    const selection = window.getSelection()!;
    selection.removeAllRanges();
    selection.addRange(range);
    return selection;
  };

  it.each([
    ["*", "<ul><li><br></li></ul>"],
    ["1.", "<ol><li><br></li></ol>"],
  ])("turns a standalone %s into an empty list", (marker, expected) => {
    const editor = document.createElement("div");
    editor.textContent = marker;
    document.body.append(editor);
    const selection = placeCaretAtEnd(editor.firstChild!);

    expect(applyListShortcut(editor)).toBe(true);
    expect(editor.innerHTML).toBe(expected);
    expect(selection.anchorNode).toBe(editor.querySelector("li"));
  });

  it("turns a marker in its own paragraph into a list in place", () => {
    const editor = document.createElement("div");
    editor.innerHTML = "<p>Intro</p><p>1.</p><p>Outro</p>";
    document.body.append(editor);
    const secondParagraph = editor.querySelectorAll("p")[1];
    if (!secondParagraph) throw new Error("expected second paragraph");
    placeCaretAtEnd(secondParagraph.firstChild!);

    expect(applyListShortcut(editor)).toBe(true);
    expect(editor.innerHTML).toBe("<p>Intro</p><ol><li><br></li></ol><p>Outro</p>");
  });

  it.each([
    "<p>Hello *</p>",
    "<ul><li>*</li></ul>",
    "<p>* more</p>",
    "<p>Step 1.</p>",
    "<p>2.</p>",
    "<p>1</p>",
    "<p>1.)</p>",
    "<ol><li>1.</li></ol>",
  ])(
    "leaves %s unchanged",
    (html) => {
      const editor = document.createElement("div");
      editor.innerHTML = html;
      document.body.append(editor);
      placeCaretAtEnd(editor.querySelector("p, li")?.firstChild ?? editor.firstChild!);

      expect(applyListShortcut(editor)).toBe(false);
      expect(editor.innerHTML).toBe(html);
    },
  );
});

describe("code blocks", () => {
  const codeBlock = formattingShortcuts.find(({ id }) => id === "format.codeBlock")!;
  const editorWith = (html: string) => {
    const editor = document.createElement("div");
    editor.innerHTML = html;
    document.body.append(editor);
    return editor;
  };
  const placeCaret = (node: Node, offset: number) => {
    const range = document.createRange();
    range.setStart(node, offset);
    range.collapse(true);
    const selection = window.getSelection()!;
    selection.removeAllRanges();
    selection.addRange(range);
    return selection;
  };
  const stubExecCommand = () => {
    const execute = vi.fn(() => true);
    Object.defineProperty(document, "execCommand", { configurable: true, value: execute });
    return execute;
  };

  it("matches ⌘⇧0 by its digit key, whatever the shifted character", () => {
    expect(formattingShortcutFor(event(")", { code: "Digit0", metaKey: true, shiftKey: true }))?.title).toBe("Code Block");
    expect(formattingShortcutFor(event("0", { code: "Digit0", metaKey: true }))?.title).not.toBe("Code Block");
  });

  it("formats the selection as a code block", () => {
    const execute = stubExecCommand();
    const editor = editorWith("<p>plain</p>");
    placeCaret(editor.querySelector("p")!.firstChild!, 2);

    expect(applyFormattingShortcut(editor, codeBlock)).toBe(true);
    expect(execute).toHaveBeenCalledWith("formatBlock", false, "pre");
  });

  it("turns the code block under the caret back into text and selects it", () => {
    const execute = stubExecCommand();
    const editor = editorWith("<p>plain</p><pre>one\ntwo</pre>");
    placeCaret(editor.querySelector("pre")!.firstChild!, 2);

    expect(applyFormattingShortcut(editor, codeBlock)).toBe(true);
    expect(execute).not.toHaveBeenCalled();
    expect(editor.innerHTML).toBe("<p>plain</p><div>one\ntwo</div>");
    expect(window.getSelection()!.toString()).toBe("one\ntwo");
  });

  it("turns every selected code block back into text, even around nested blocks", () => {
    stubExecCommand();
    const editor = editorWith("<pre>a</pre><p>b</p><blockquote><pre><ol><li>c</li></ol></pre></blockquote>");
    const all = document.createRange();
    all.selectNodeContents(editor);
    window.getSelection()!.removeAllRanges();
    window.getSelection()!.addRange(all);

    expect(applyFormattingShortcut(editor, codeBlock)).toBe(true);
    expect(editor.innerHTML).toBe("<div>a</div><p>b</p><blockquote><div><ol><li>c</li></ol></div></blockquote>");
  });

  it.each([
    ["```", "<pre><br></pre>"],
    ["<div>Intro</div><div>```</div>", "<div>Intro</div><pre><br></pre>"],
  ])("starts an empty code block when %s is followed by Enter", (html, expected) => {
    const editor = editorWith(html);
    const fence = editor.lastChild!;
    const selection = placeCaret(fence.firstChild ?? fence, 3);

    expect(applyCodeBlockEnter(editor)).toBe(true);
    expect(editor.innerHTML).toBe(expected);
    expect(selection.anchorNode).toBe(editor.querySelector("pre"));
  });

  it.each(["<div>see ```</div>", "<div>```js</div>", "<ul><li>```</li></ul>", "<div>plain</div>"])("leaves Enter alone after %s", (html) => {
    const editor = editorWith(html);
    const text = editor.querySelector("div, li")!.firstChild as Text;
    placeCaret(text, text.length);

    expect(applyCodeBlockEnter(editor)).toBe(false);
    expect(editor.innerHTML).toBe(html);
  });

  it("adds a line inside a code block instead of a new paragraph", () => {
    const execute = stubExecCommand();
    const editor = editorWith("<pre>if (ready) {</pre>");
    placeCaret(editor.querySelector("pre")!.firstChild!, 12);

    expect(applyCodeBlockEnter(editor)).toBe(true);
    expect(execute).toHaveBeenCalledWith("insertLineBreak");
  });

  it("adds a line from the middle of a code block's empty line", () => {
    const execute = stubExecCommand();
    const editor = editorWith("<pre>one\n\ntwo</pre>");
    placeCaret(editor.querySelector("pre")!.firstChild!, 4);

    expect(applyCodeBlockEnter(editor)).toBe(true);
    expect(execute).toHaveBeenCalledWith("insertLineBreak");
    expect(editor.innerHTML).toBe("<pre>one\n\ntwo</pre>");
  });

  it.each([
    ["newline text", "<pre>go();\n\n</pre>", (pre: Element) => [pre.firstChild!, 6] as const],
    ["line-break elements", "<pre>go();<br><br></pre>", (pre: Element) => [pre, 2] as const],
  ])("leaves the code block on Enter from an empty last line written as %s", (_name, html, caretAt) => {
    const execute = stubExecCommand();
    const editor = editorWith(`${html}<div>later</div>`);
    const [node, offset] = caretAt(editor.querySelector("pre")!);
    const selection = placeCaret(node, offset);

    expect(applyCodeBlockEnter(editor)).toBe(true);
    expect(execute).not.toHaveBeenCalled();
    expect(editor.innerHTML).toBe("<pre>go();</pre><div><br></div><div>later</div>");
    expect(selection.anchorNode).toBe(editor.querySelector("pre + div"));
  });

  it("turns an empty code block back into an empty line on Enter", () => {
    const editor = editorWith("<pre><br></pre>");
    placeCaret(editor.querySelector("pre")!, 0);

    expect(applyCodeBlockEnter(editor)).toBe(true);
    expect(editor.innerHTML).toBe("<div><br></div>");
  });

  it("keeps a list marker typed in a code block as code", () => {
    const editor = editorWith("<pre>*</pre>");
    placeCaret(editor.querySelector("pre")!.firstChild!, 1);

    expect(applyListShortcut(editor)).toBe(false);
    expect(editor.innerHTML).toBe("<pre>*</pre>");
  });

  it("sends code blocks with a fixed frame the reader keeps and replaces the block's own style", () => {
    const html = sanitizeComposeHtml('<pre style="background-image:url(https://tracker.invalid);position:fixed" onclick="alert(1)">a  b\n  c</pre>');
    const container = document.createElement("div");
    container.innerHTML = html;
    const pre = container.querySelector("pre")!;
    expect(pre.textContent).toBe("a  b\n  c");
    expect(pre.hasAttribute("onclick")).toBe(false);
    expect(pre.style.backgroundImage).toBe("");
    expect(pre.style.position).toBe("");
    expect(pre.style.whiteSpace).toBe("pre-wrap");
    expect(pre.style.fontFamily).toBe("monospace");

    const read = document.createElement("div");
    read.innerHTML = sanitizeMessageHtml(html);
    const readPre = read.querySelector("pre")!;
    expect(readPre.style.whiteSpace).toBe("pre-wrap");
    expect(readPre.style.fontFamily).toBe("monospace");
    expect(readPre.style.borderTopStyle || readPre.style.borderStyle).toBe("solid");
  });

  it("keeps a code block's spacing and lines in the plain-text alternative", () => {
    const editor = editorWith("<div>Try:</div><pre>if (x) {<br>  run();\n}</pre><div>Thanks</div>");
    expect(composeHtmlToText(editor)).toBe("Try:\nif (x) {\n  run();\n}\nThanks");
  });
});

describe("pasted link destinations", () => {
  it.each([
    ["https://example.com/path?q=1", "https://example.com/path?q=1"],
    ["  www.example.com\n", "https://www.example.com"],
    ["person@example.com", "mailto:person@example.com"],
    ["https://example.com/page.", "https://example.com/page"],
  ])("links over a selection when pasting %j", (text, href) => {
    expect(pastedLinkHref(text)).toBe(href);
  });

  it.each(["", "plain words", "see https://example.com", "https://a.example https://b.example", "javascript:alert(1)"])(
    "pastes %j as text",
    (text) => {
      expect(pastedLinkHref(text)).toBeNull();
    },
  );
});

it("converts plain drafts and sanitizes rich compose HTML", () => {
  expect(plainTextToHtml("Hello\nworld")).toBe("Hello<br>world");
  expect(sanitizeComposeHtml('<b>Hi</b><script>alert(1)</script><a href="javascript:alert(1)">bad</a>'))
    .toBe("<b>Hi</b><a>bad</a>");
});

it("keeps tables in compose HTML with fixed styles and strips unsafe attributes and styles", () => {
  const html = sanitizeComposeHtml(
    '<table border="1" width="999" style="background:url(https://tracker.invalid);position:fixed" onclick="alert(1)">'
    + '<thead><tr>'
    + '<th colspan="2" rowspan="2" align="center" style="text-align: center; background:url(https://tracker.invalid)">Item<script>alert(1)</script></th>'
    + '<th style="text-align: justify; background:url(https://tracker.invalid)">Owner</th>'
    + "</tr></thead>"
    + '<tbody><tr><td bgcolor="#ffffff" width="50%" href="https://tracker.invalid" style="text-align: right; position:absolute">Clubs</td><td style="color:red">Sam</td></tr></tbody>'
    + "</table>",
  );
  const container = document.createElement("div");
  container.innerHTML = html;
  const table = container.querySelector<HTMLElement>("table")!;
  const [item, owner] = Array.from(container.querySelectorAll<HTMLElement>("th"));
  const [clubs, sam] = Array.from(container.querySelectorAll<HTMLElement>("td"));
  if (!item || !owner || !clubs || !sam) throw new Error("expected table cells");

  expect(table).not.toBeNull();
  expect(item).toHaveTextContent("Item");
  expect(container.querySelector("script")).toBeNull();
  expect(html).not.toMatch(/colspan|rowspan|border=|bgcolor|onclick|tracker|url\(|position|background|alert/);
  expect(item.hasAttribute("align")).toBe(false);
  expect(table.hasAttribute("width")).toBe(false);
  expect(clubs.hasAttribute("width")).toBe(false);
  expect(clubs.hasAttribute("href")).toBe(false);
  expect(item.style.textAlign).toBe("center");
  expect(owner.style.textAlign).toBe("");
  expect(clubs.style.textAlign).toBe("right");
  expect(sam.style.textAlign).toBe("");
  expect(sam.style.color).toBe("");
  expect(table.style.borderCollapse).toBe("collapse");
  expect(item.style.verticalAlign).toBe("top");
  expect(sanitizeComposeHtml(html)).toBe(html);
});

describe("fixed-width selection", () => {
  const fixedWidth = formattingShortcuts.find(({ id }) => id === "format.fixedWidth")!;

  it("matches ⌘⇧M regardless of the shifted key's case", () => {
    expect(formattingShortcutFor(event("M", { metaKey: true, shiftKey: true }))?.title).toBe("Fixed-Width");
    expect(formattingShortcutFor(event("m", { metaKey: true, shiftKey: true }))?.title).toBe("Fixed-Width");
    expect(formattingShortcutFor(event("m", { metaKey: true }))?.title).not.toBe("Fixed-Width");
  });

  it("applies the monospace face via fontName", () => {
    const editor = document.createElement("div");
    document.body.append(editor);
    const execute = vi.fn(() => true);
    Object.defineProperty(document, "execCommand", { configurable: true, value: execute });

    expect(applyFormattingShortcut(editor, fixedWidth)).toBe(true);
    expect(execute).toHaveBeenCalledWith("fontName", false, "monospace");
  });

  it("strips an inline fixed-width span when the selection is already fixed-width", () => {
    const editor = document.createElement("div");
    editor.innerHTML = '<p>plain <span style="font-family: monospace">code</span></p>';
    document.body.append(editor);
    const execute = vi.fn(() => true);
    Object.defineProperty(document, "execCommand", { configurable: true, value: execute });
    const text = editor.querySelector("span")!.firstChild!;
    const range = document.createRange();
    range.setStart(text, 1);
    range.collapse(true);
    const selection = window.getSelection()!;
    selection.removeAllRanges();
    selection.addRange(range);

    expect(applyFormattingShortcut(editor, fixedWidth)).toBe(true);
    expect(execute).not.toHaveBeenCalled();
    expect(editor.innerHTML).toBe("<p>plain code</p>");
  });

  it("toggles off a legacy <font face> marking while keeping its color", () => {
    const editor = document.createElement("div");
    editor.innerHTML = '<font face="monospace" color="#2563eb">code</font>';
    document.body.append(editor);
    const execute = vi.fn(() => true);
    Object.defineProperty(document, "execCommand", { configurable: true, value: execute });
    const text = editor.querySelector("font")!.firstChild!;
    const range = document.createRange();
    range.setStart(text, 1);
    range.collapse(true);
    const selection = window.getSelection()!;
    selection.removeAllRanges();
    selection.addRange(range);

    expect(applyFormattingShortcut(editor, fixedWidth)).toBe(true);
    expect(execute).not.toHaveBeenCalled();
    expect(editor.innerHTML).toBe('<font color="#2563eb">code</font>');
  });
});

it("normalizes fixed-width compose HTML through the shared font-family policy", () => {
  // WebKit's fontName output is normalized to inline style, which the
  // message reader already renders, so the marking survives sending.
  const face = document.createElement("div");
  face.innerHTML = sanitizeComposeHtml('<font face="monospace">x</font>');
  expect(face.firstElementChild?.tagName).toBe("SPAN");
  expect((face.firstElementChild as HTMLElement).style.fontFamily).toBe("monospace");
  expect(face.querySelector("font")).toBeNull();

  // A valid family alongside the still-supported margin-left.
  const styled = document.createElement("div");
  styled.innerHTML = sanitizeComposeHtml('<span style="margin-left: 24px; font-family: monospace">x</span>');
  expect((styled.firstElementChild as HTMLElement).style.fontFamily).toBe("monospace");
  expect((styled.firstElementChild as HTMLElement).style.marginLeft).toBe("24px");
});

it("strips hostile font families from compose HTML without losing content", () => {
  const face = document.createElement("div");
  face.innerHTML = sanitizeComposeHtml('<font face="monospace; background:url(https://tracker.invalid/x)">x</font>');
  expect(face.firstElementChild?.tagName).toBe("SPAN");
  expect(face.firstElementChild?.getAttribute("style")).toBeNull();
  expect(face.textContent).toBe("x");

  const styled = document.createElement("div");
  styled.innerHTML = sanitizeComposeHtml('<span style="font-family: expression(alert(1)); font-family: monospace">x</span>');
  const style = styled.firstElementChild?.getAttribute("style") ?? "";
  expect(style).not.toContain("expression");
  expect(style).toContain("font-family");
  expect(styled.textContent).toBe("x");
});

it("keeps safe pasted images and strips compose-only image controls", () => {
  const editor = document.createElement("div");
  editor.innerHTML = '<span data-compose-image="true"><img src="data:image/png;base64,aGVsbG8=" alt="Screenshot" width="320"><button>remove</button><span data-compose-image-resize></span></span>';

  expect(serializeComposeHtml(editor)).toBe('<img src="data:image/png;base64,aGVsbG8=" alt="Screenshot" width="320">');
  expect(sanitizeComposeHtml('<img src="javascript:alert(1)"><img src="data:text/html;base64,aGk=">')).toBe("");
});

it("omits the caret anchor break from the saved message", () => {
  const editor = document.createElement("div");
  editor.innerHTML = '<br data-caret-anchor="true">';
  expect(serializeComposeBody(editor)).toEqual({ html: "", text: "" });

  editor.innerHTML = 'Hello<br data-caret-anchor="true">';
  expect(serializeComposeBody(editor)).toEqual({ html: "Hello", text: "Hello" });
});

it.each([
  "- Materials<br>  <b>- Paper</b><br>    - Recycled stock",
  "<div>- Materials</div><div><span> </span> <b>- Paper</b></div><div>&nbsp;   - Recycled stock</div>",
])("preserves composed line indentation through the sent HTML reader", (markup) => {
  const editor = document.createElement("div");
  editor.innerHTML = `${markup}<div>Order <b>today</b>.</div><pre>  Notes</pre>`;
  const { html, text } = serializeComposeBody(editor);

  expect(text).toBe("- Materials\n  - Paper\n    - Recycled stock\nOrder today.\n  Notes");
  const read = document.createElement("div");
  read.innerHTML = sanitizeMessageHtml(html);
  expect(read.textContent).toBe("- Materials\u00a0\u00a0- Paper\u00a0\u00a0\u00a0\u00a0- Recycled stockOrder today.  Notes");
  expect(read.querySelector("b")?.textContent).toBe("- Paper");
  expect(editor.innerHTML).toBe(`${markup}<div>Order <b>today</b>.</div><pre>  Notes</pre>`);
});

it("derives the draft's HTML and plain text from a single clone without image controls", () => {
  const editor = document.createElement("div");
  editor.innerHTML = 'Before <span data-compose-image="true"><img src="data:image/png;base64,aGk=" data-compose-source="cid:image-1@threestrands.local" alt="Screenshot"><button data-compose-image-remove="true">×</button><span data-compose-image-resize="true"></span></span> after<br>&gt; quoted';
  const cloneNode = vi.spyOn(editor, "cloneNode");

  const { html, text } = serializeComposeBody(editor);

  expect(cloneNode).toHaveBeenCalledTimes(1);
  expect(html).toBe('Before <img src="cid:image-1@threestrands.local" alt="Screenshot"> after<br>&gt; quoted');
  expect(text).toBe("Before  after\n> quoted");
  expect(text).not.toContain("×");
});

describe("reply citations", () => {
  const reply = "\n\nOn Mon, Oct 5, 2026 at 10:32 AM, A. Sender <sender@example.com> wrote:\n> Is this still happening?\n> > Earlier thread line";
  const editorFor = (html: string) => {
    const editor = document.createElement("div");
    editor.innerHTML = sanitizeComposeHtml(html);
    return editor;
  };

  it("turns a native reply body into a nested citation under its attribution", () => {
    const editor = editorFor(draftTextToComposeHtml(reply));
    const citation = editor.querySelector(':scope > blockquote[type="cite"]');
    expect(editor.innerHTML.startsWith("<br><br>On Mon, Oct 5, 2026 at 10:32 AM, A. Sender &lt;sender@example.com&gt; wrote:")).toBe(true);
    expect(citation?.firstChild?.textContent).toBe("Is this still happening?");
    expect(citation?.querySelector('blockquote[type="cite"]')).toHaveTextContent("Earlier thread line");
    expect(citation?.getAttribute("style")).toContain("border-left");
  });

  it("round-trips a reply body through the editor to the same quoted text", () => {
    expect(composeHtmlToText(editorFor(draftTextToComposeHtml(reply)))).toBe(reply);
    expect(composeHtmlToText(editorFor(draftTextToComposeHtml("\n\nOn Mon, A wrote:\n> one\n> \n> two"))))
      .toBe("\n\nOn Mon, A wrote:\n> one\n>\n> two");
  });

  it("keeps quoted markup as text rather than HTML", () => {
    const editor = editorFor(draftTextToComposeHtml('\n\nOn Mon, A wrote:\n> <img src=x onerror="alert(1)"><script>alert(2)</script>'));
    expect(editor.querySelector("img, script")).toBeNull();
    expect(editor.querySelector("blockquote")).toHaveTextContent('<img src=x onerror="alert(1)"><script>alert(2)</script>');
  });

  it("leaves non-reply text and replies followed by unquoted text as plain lines", () => {
    expect(draftTextToComposeHtml("Hello\n> not a reply")).toBe("Hello<br>&gt; not a reply");
    expect(draftTextToComposeHtml("On Mon, A wrote:\n> quoted\nmy inline answer")).not.toContain("blockquote");
    expect(draftTextToComposeHtml("\n\nOn Mon, A wrote:\n")).not.toContain("blockquote");
  });

  it("allows type only as a blockquote citation and replaces a citation's own style", () => {
    const html = sanitizeComposeHtml('<div type="cite">a</div><blockquote type="text/javascript">b</blockquote><blockquote type="CITE" style="background-image:url(https://tracker.invalid);position:fixed">c</blockquote>');
    const container = document.createElement("div");
    container.innerHTML = html;
    expect(container.querySelector("div")?.hasAttribute("type")).toBe(false);
    const blockquotes = [...container.querySelectorAll("blockquote")];
    const firstQuote = blockquotes[0];
    const secondQuote = blockquotes[1];
    if (!firstQuote || !secondQuote) throw new Error("expected blockquotes");
    expect(firstQuote.hasAttribute("type")).toBe(false);
    expect(secondQuote.getAttribute("type")).toBe("cite");
    expect(html).not.toMatch(/url\(|position|tracker/);
    expect(sanitizeComposeHtml(html)).toBe(html);
  });

  it("serializes editor blocks, line breaks and nested quotes as a plain-text alternative", () => {
    const editor = document.createElement("div");
    editor.innerHTML = "Hi<div>there</div><div><br></div><div>a&nbsp;b</div><blockquote>q1<br>q2<blockquote><div>deep</div></blockquote></blockquote><div>after</div>";
    expect(composeHtmlToText(editor)).toBe("Hi\nthere\n\na b\n> q1\n> q2\n> > deep\nafter");
  });

  it("serializes a table with a header row as Markdown pipe rows, as a block", () => {
    const editor = document.createElement("div");
    editor.innerHTML = "Before<table><thead><tr><th>#</th><th>Epic</th><th>Hours</th></tr></thead><tbody><tr><td>1</td><td>Alpha</td><td>6–12</td></tr></tbody></table>After";
    expect(composeHtmlToText(editor)).toBe("Before\n| # | Epic | Hours |\n| --- | --- | --- |\n| 1 | Alpha | 6–12 |\nAfter");
  });

  it("serializes a table without an all-header first row, escaping pipes and collapsing cell line breaks", () => {
    const editor = document.createElement("div");
    editor.innerHTML = "<table><tbody><tr><td>a|b</td><td>one<br>two</td></tr><tr><td><strong>bold</strong> cell</td><td></td></tr></tbody></table>";
    expect(composeHtmlToText(editor)).toBe("| a\\|b | one two |\n| bold cell |  |");

    const mixed = document.createElement("div");
    mixed.innerHTML = "<table><tbody><tr><th>Item</th><td>Clubs</td></tr></tbody></table>";
    expect(composeHtmlToText(mixed)).toBe("| Item | Clubs |");
  });

  it("produces a reply the reader folds at its attribution", () => {
    const editor = editorFor(`Friday works.${draftTextToComposeHtml(reply)}`);
    const folded = collapseQuotedHistoryHtml(sanitizeMessageHtml(serializeComposeBody(editor).html));
    expect(folded).toContain("Friday works.");
    expect(folded).not.toMatch(/wrote:|Is this still happening/);
  });
});

describe("reply quote split", () => {
  const reply = "\n\nOn Mon, Oct 5, 2026 at 10:32 AM, A. Sender <sender@example.com> wrote:\n> Is this still happening?\n> > Earlier thread line";
  const nativeHtml = () => sanitizeComposeHtml(draftTextToComposeHtml(reply));
  const editorFor = (html: string) => {
    const editor = document.createElement("div");
    editor.innerHTML = html;
    return editor;
  };

  it("separates a native reply's attribution and citation from the authored text", () => {
    const split = splitReplyQuote(sanitizeComposeHtml(`Friday works.${draftTextToComposeHtml(reply)}`));
    expect(split?.authoredHtml).toBe("Friday works.");
    expect(split?.quotedHtml.startsWith("On Mon, Oct 5, 2026 at 10:32 AM, A. Sender &lt;sender@example.com&gt; wrote:<blockquote type=\"cite\"")).toBe(true);
    expect(splitReplyQuote(nativeHtml())?.authoredHtml).toBe("");
  });

  it("splits an edited reply whose lines and attribution were wrapped in blocks", () => {
    const html = '<div>Friday works.</div><div><br></div><div>On Mon, A wrote:</div><blockquote type="cite">one<br>two</blockquote><br>';
    const split = splitReplyQuote(html);
    expect(split?.authoredHtml).toBe("<div>Friday works.</div><div><br></div>");
    expect(split?.quotedHtml).toBe('<div>On Mon, A wrote:</div><blockquote type="cite">one<br>two</blockquote><br>');
  });

  it("leaves a body whole without conservative evidence of a trailing reply quote", () => {
    expect(splitReplyQuote("Just a note")).toBeNull();
    expect(splitReplyQuote('Hi<br><blockquote type="cite">no attribution</blockquote>')).toBeNull();
    expect(splitReplyQuote("Hi<br>On Mon, A wrote:<blockquote>not a citation</blockquote>")).toBeNull();
    expect(splitReplyQuote('On Mon, A wrote:<blockquote type="cite">q</blockquote>My inline answer')).toBeNull();
    expect(splitReplyQuote('<div>Per our call</div><blockquote type="cite">q</blockquote>')).toBeNull();
  });

  it("rejoins the authored text and quoted history into the native reply shape", () => {
    const split = splitReplyQuote(nativeHtml())!;
    const editor = editorFor("Friday works.<br><br>");
    const { html, text } = serializeComposeBody(editor, editorFor(split.quotedHtml));
    expect(text).toBe(`Friday works.${reply}`);
    expect(splitReplyQuote(html)).toEqual({ authoredHtml: "Friday works.", quotedHtml: split.quotedHtml });
    expect(serializeComposeBody(editorFor(""), editorFor(split.quotedHtml)).html).toBe(nativeHtml());
  });

  it("drops the separator when the quoted history was deleted", () => {
    expect(serializeComposeBody(editorFor("Friday works."), editorFor("")).text).toBe("Friday works.");
  });
});

describe("forwarded message editing", () => {
  const textOf = (html: string) => {
    const editor = document.createElement("div");
    editor.innerHTML = html;
    return composeHtmlToText(editor);
  };

  it("keeps the reader's lines for paragraph and table layouts", () => {
    expect(textOf(forwardedComposeHtml("<h2>Agenda</h2><p>Tee time 9:00</p><p>Lunch after</p>"))).toBe("Agenda\nTee time 9:00\nLunch after");
    const table = forwardedComposeHtml('<table><thead><tr><th>Item</th><th>Owner</th></tr></thead><tbody><tr><td>Clubs</td><td>Sam</td></tr><tr><td>Snacks</td><td>Ana</td></tr></tbody></table>');
    expect(textOf(table)).toBe("Item Owner\nClubs Sam\nSnacks Ana");
    expect(table).not.toMatch(/<t[a-z]/);
  });

  it("bolds converted headings", () => {
    expect(forwardedComposeHtml("<h1>Agenda <em>today</em></h1>")).toBe("<div><b>Agenda <em>today</em></b></div>");
  });

  it("drops content the sender hid from readers", () => {
    const html = forwardedComposeHtml('<div hidden>preheader one</div><span style="color:red; display: none !important">preheader two</span><div style="mso-hide:all">outlook only</div><p style="visibility:hidden">invisible</p><p style="display:block">Visible</p>');
    expect(textOf(html)).toBe("Visible");
  });

  it("removes scripts, handlers, styles, remote resources, and unsafe links", () => {
    const html = forwardedComposeHtml('<style>p{background:url(https://tracker.invalid/css)}</style><p onclick="parent.x=1" style="background-image:url(https://tracker.invalid/bg)">Hi</p><img src="https://tracker.invalid/pixel.png"><img src="cid:logo@example.com" alt="Logo"><script>parent.x=1</script><iframe src="https://tracker.invalid"></iframe><a href="javascript:alert(1)">bad</a><a href="https://example.com">ok</a>');
    expect(html).not.toMatch(/tracker\.invalid|onclick|<script|<iframe|<style|javascript:/);
    expect(html).toContain('<img src="cid:logo@example.com" alt="Logo">');
    expect(html).toContain('<a href="https://example.com">ok</a>');
  });
});

describe("insertHtmlAtRange", () => {
  afterEach(() => {
    document.body.innerHTML = "";
  });

  it("inserts HTML at a collapsed range and leaves the caret just after it", () => {
    const editor = document.createElement("div");
    editor.textContent = "Hello world";
    document.body.append(editor);
    const textNode = editor.firstChild!;
    const range = document.createRange();
    range.setStart(textNode, 5); // "Hello| world"
    range.collapse(true);

    insertHtmlAtRange(editor, range, "<b>!</b>");

    expect(editor.innerHTML).toBe("Hello<b>!</b> world");
    const selection = window.getSelection()!;
    expect(selection.isCollapsed).toBe(true);
    expect(editor.contains(selection.anchorNode)).toBe(true);
  });

  it("replaces a non-collapsed selection with the inserted HTML", () => {
    const editor = document.createElement("div");
    editor.textContent = "Hello world";
    document.body.append(editor);
    const textNode = editor.firstChild!;
    const range = document.createRange();
    range.setStart(textNode, 0);
    range.setEnd(textNode, 5); // selects "Hello"

    insertHtmlAtRange(editor, range, "Goodbye");

    expect(editor.textContent).toBe("Goodbye world");
  });

  it("inserts into an empty editor", () => {
    const editor = document.createElement("div");
    document.body.append(editor);
    const range = document.createRange();
    range.selectNodeContents(editor);
    range.collapse(false);

    insertHtmlAtRange(editor, range, "Hi there");

    expect(editor.textContent).toBe("Hi there");
  });
});

it("serializes inline attachment previews back to their content IDs", () => {
  const editor = document.createElement("div");
  editor.innerHTML = '<span data-compose-image="true"><img src="data:image/png;base64,aGk=" data-compose-source="cid:image-1@threestrands.local" alt="Screenshot"></span>';

  expect(serializeComposeHtml(editor)).toBe('<img src="cid:image-1@threestrands.local" alt="Screenshot">');
});
