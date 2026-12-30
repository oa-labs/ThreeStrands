import { createRef } from "react";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ComposeBodyEditor, type ComposeBodyEditorHandle } from "./ComposeBodyEditor";
import type { Draft } from "./correspondence";
import type { Snippet } from "./domain";
import { baseDraft } from "./test/draftFixture";

/** Renders the editor alone, with an input beside it to take focus away. */
function renderEditor(draft: Partial<Draft> = {}, { snippets = [] as Snippet[], recipientTo = "" } = {}) {
  const ref = createRef<ComposeBodyEditorHandle>();
  render(
    <>
      <input aria-label="Elsewhere" />
      <ComposeBodyEditor
        ref={ref} initial={baseDraft(draft)} attachments={[]} busy={false} recipientTo={recipientTo} availabilityText={null}
        snippets={snippets} onCreateSnippet={vi.fn()} onUpdateSnippet={vi.fn()} onDeleteSnippet={vi.fn()}
        onChange={vi.fn()} onError={vi.fn()} onAttachImage={vi.fn()} onRemoveImage={vi.fn()} readInlineImage={vi.fn()}
      />
    </>,
  );
  return { ref, body: screen.getByRole("textbox", { name: "Message Body" }) };
}

describe("ComposeBodyEditor spell check", () => {
  afterEach(cleanup);

  it.each(["new", "reply"] as const)("enables spell check for a %s message body", (mode) => {
    const { body } = renderEditor({ mode });
    expect(body).toHaveAttribute("spellcheck", "true");
  });
});

describe("ComposeBodyEditor caret", () => {
  afterEach(() => {
    cleanup();
    delete (Range.prototype as Partial<Range>).getBoundingClientRect;
    window.getSelection()?.removeAllRanges();
  });

  function mockContentBounds(top: number, bottom: number) {
    Range.prototype.getBoundingClientRect = () => ({ top, bottom, left: 0, right: 40, width: 40, height: bottom - top, x: 0, y: top, toJSON() { return {}; } }) as DOMRect;
  }
  function select(node: Node, offset: number, focusNode = node, focusOffset = offset) {
    const selection = window.getSelection()!;
    selection.removeAllRanges();
    selection.setBaseAndExtent(node, offset, focusNode, focusOffset);
  }
  function caretIsAtEnd(body: HTMLElement) {
    const end = document.createRange();
    end.selectNodeContents(body);
    end.collapse(false);
    const selection = window.getSelection()!;
    return selection.isCollapsed && selection.rangeCount === 1 && selection.getRangeAt(0).compareBoundaryPoints(Range.START_TO_START, end) === 0;
  }

  it("puts a caret in an empty message body when its blank area is clicked", () => {
    const { body } = renderEditor();

    fireEvent.click(body, { button: 0, clientY: 240 });

    expect(body).toHaveFocus();
    expect(body.querySelector("br[data-caret-anchor]")).toBeInTheDocument();
    const selection = window.getSelection();
    expect(selection?.isCollapsed).toBe(true);
    expect(selection?.anchorNode && body.contains(selection.anchorNode)).toBe(true);
  });

  it("moves the caret to the end when the click falls below the text", () => {
    const { body } = renderEditor({ body: "Hello" });
    mockContentBounds(10, 30);

    fireEvent.click(body, { button: 0, clientY: 200 });

    expect(caretIsAtEnd(body)).toBe(true);
  });

  it("leaves a click on existing text alone", () => {
    const { body } = renderEditor({ body: "Hello" });
    // The press has already focused the body and placed the caret by click time.
    body.focus();
    select(body.firstChild!, 1);
    mockContentBounds(10, 30);

    fireEvent.click(body, { button: 0, clientY: 20 });

    expect(window.getSelection()?.anchorOffset).toBe(1);
  });

  it("keeps a drag or Shift-click selection that ends in the blank area", () => {
    const { body } = renderEditor({ body: "Hello" });
    mockContentBounds(10, 30);
    const text = body.firstChild!;
    body.focus();

    expect(fireEvent.pointerDown(body, { button: 0, clientY: 200 })).toBe(true);
    select(text, 0, text, 5);
    fireEvent.click(body, { button: 0, clientY: 200 });
    expect(window.getSelection()?.toString()).toBe("Hello");

    select(text, 2);
    fireEvent.click(body, { button: 0, clientY: 200, shiftKey: true });
    expect(window.getSelection()?.anchorOffset).toBe(2);
  });

  it("brings the caret line back after the body is cleared, and captures an empty body", () => {
    const { ref, body } = renderEditor({ body: "Hello" });
    body.focus();
    body.innerHTML = "";
    fireEvent.input(body);

    expect(body.querySelector("br[data-caret-anchor]")).toBeInTheDocument();
    expect(ref.current!.captureChanges()).toEqual(expect.objectContaining({ body: "", bodyHtml: "" }));
  });

  it("keeps the caret line as a real break once it holds a line inside a block", () => {
    const { body } = renderEditor();
    body.focus();
    body.innerHTML = '<div><br data-caret-anchor="true"></div><div>Next</div>';
    fireEvent.input(body);

    expect(body.querySelector("br[data-caret-anchor]")).toBeNull();
    expect(body.querySelectorAll("div > br")).toHaveLength(1);
  });

  it("returns the caret to where it was when focus comes back to the body", () => {
    const { body } = renderEditor({ body: "Hello there" });
    body.focus();
    select(body.firstChild!, 5);
    screen.getByRole("textbox", { name: "Elsewhere" }).focus();

    body.focus();

    expect(window.getSelection()?.anchorNode).toBe(body.firstChild);
    expect(window.getSelection()?.anchorOffset).toBe(5);
  });

  it("does not move the caret when focus lands on a control inside the body", () => {
    const { body } = renderEditor();
    const slider = document.createElement("span");
    slider.tabIndex = 0;
    slider.contentEditable = "false";
    body.append(slider);

    slider.focus();

    expect(slider).toHaveFocus();
    expect(body.querySelector("br[data-caret-anchor]")).toBeNull();
    expect(window.getSelection()?.anchorNode).not.toBe(body);
  });
});

describe("ComposeBodyEditor snippet insertion", () => {
  afterEach(cleanup);

  it("sanitizes snippet HTML after variable substitution before inserting it into the editor", () => {
    const snippet: Snippet = {
      id: "malicious",
      name: "Malicious",
      body: '<style>body{display:none}</style><script>window.x=1</script><form action="https://evil.test"><input name="a"></form><img src="https://evil.test/p.png" onerror="window.x=2"><a href="java{first_name}:alert(1)">click</a><b>Hi {first_name}</b>',
      createdAt: "2026-12-30T00:00:00Z",
    };
    const { body } = renderEditor({}, { snippets: [snippet], recipientTo: "script <a@example.com>" });
    body.focus();
    fireEvent.keyDown(body, { key: ";", ctrlKey: true });
    fireEvent.click(screen.getByRole("option", { name: /Malicious/ }));

    expect(body.querySelector("b")?.textContent).toBe("Hi script");
    const link = body.querySelector("a");
    expect(link?.textContent).toBe("click");
    expect(link?.hasAttribute("href")).toBe(false);
    expect(body.querySelector("style")).toBeNull();
    expect(body.querySelector("script")).toBeNull();
    expect(body.querySelector("form")).toBeNull();
    expect(body.querySelector("input")).toBeNull();
    expect(body.querySelector("img")).toBeNull();
    expect(body.innerHTML).not.toContain("onerror");
  });
});
