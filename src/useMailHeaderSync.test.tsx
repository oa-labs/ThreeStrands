import { useRef } from "react";
import { act, cleanup, render } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useMailHeaderSync } from "./useMailHeaderSync";

let resizeCallbacks: ResizeObserverCallback[] = [];
let mutationCallbacks: MutationCallback[] = [];

class MockResizeObserver {
  constructor(callback: ResizeObserverCallback) {
    resizeCallbacks.push(callback);
  }
  observe() {}
  unobserve() {}
  disconnect() {}
}

class MockMutationObserver {
  constructor(callback: MutationCallback) {
    mutationCallbacks.push(callback);
  }
  observe() {}
  disconnect() {}
}

function setBox(element: HTMLElement, { offsetTop = 0, offsetHeight = 0, paddingBottom = "" }: { offsetTop?: number; offsetHeight?: number; paddingBottom?: string }) {
  Object.defineProperty(element, "offsetTop", { configurable: true, get: () => offsetTop });
  Object.defineProperty(element, "offsetHeight", { configurable: true, get: () => offsetHeight });
  if (paddingBottom) element.style.paddingBottom = paddingBottom;
}

function Harness({ active }: { active: boolean }) {
  const ref = useRef<HTMLElement | null>(null);
  useMailHeaderSync(ref, active);
  return (
    <main ref={ref} className="app-shell">
      <section className="thread-column">
        <header className="thread-header">
          <div className="today-backdrop" />
          <div className="thread-header-title" />
        </header>
      </section>
      <section className="reader">
        <header className="reader-header">
          <div className="today-backdrop" />
          <div className="reader-subject" />
        </header>
      </section>
      <aside className="context-panel mail-context-panel">
        <div className="context-ai-row">
          <div className="today-backdrop" />
          <section className="context-person" />
          <section className="context-ai-launcher" />
        </div>
      </aside>
    </main>
  );
}

/** The same three headers with no backdrop element anywhere, in each Mail state. */
function HarnessNoBackdrop({ state }: { state: "conversation" | "empty" | "compose" | "outbox" | "loading" }) {
  const ref = useRef<HTMLElement | null>(null);
  useMailHeaderSync(ref, true);
  return (
    <main ref={ref} className="app-shell">
      <section className="thread-column">
        <header className="thread-header">
          <div className="thread-header-title" />
        </header>
      </section>
      <section className="reader">
        {state === "empty" ? <header className="reader-header reader-header-empty" /> : null}
        {state === "outbox" ? (
          <div className="outbox-detail">
            <header className="reader-header">
              <div className="reader-subject" />
            </header>
          </div>
        ) : state === "empty" ? null : (
          <header className="reader-header">
            <div className="reader-subject" />
          </header>
        )}
      </section>
      <aside className="context-panel mail-context-panel">
        {state === "conversation" ? (
          <div className="context-ai-row">
            <section className="context-person" />
            <section className="context-ai-launcher" />
          </div>
        ) : state === "compose" ? (
          <div className="compose-context-header">
            <section className="context-person" />
          </div>
        ) : state === "empty" || state === "loading" ? (
          <div className="context-panel-sky-cap" aria-hidden="true" />
        ) : null}
      </aside>
    </main>
  );
}

describe("useMailHeaderSync", () => {
  beforeEach(() => {
    resizeCallbacks = [];
    mutationCallbacks = [];
    vi.stubGlobal("ResizeObserver", MockResizeObserver);
    vi.stubGlobal("MutationObserver", MockMutationObserver);
  });

  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
  });

  it("syncs --mail-header-height to the tallest header natural height (>= 90px) and shrinks back when it shortens", () => {
    const { container } = render(<Harness active />);
    const shell = container.querySelector<HTMLElement>("main.app-shell")!;
    const threadHeader = container.querySelector<HTMLElement>(".thread-header")!;
    const threadTitle = container.querySelector<HTMLElement>(".thread-header-title")!;
    const readerHeader = container.querySelector<HTMLElement>(".reader-header")!;
    const readerSubject = container.querySelector<HTMLElement>(".reader-subject")!;
    const contextRow = container.querySelector<HTMLElement>(".context-ai-row")!;
    const person = container.querySelector<HTMLElement>(".context-person")!;
    const launcher = container.querySelector<HTMLElement>(".context-ai-launcher")!;

    setBox(threadHeader, { paddingBottom: "12px" });
    setBox(threadTitle, { offsetTop: 20, offsetHeight: 50 }); // 82 -> floor 90
    setBox(readerHeader, { paddingBottom: "12px" });
    setBox(readerSubject, { offsetTop: 20, offsetHeight: 96 }); // 128
    setBox(contextRow, { paddingBottom: "12px" });
    setBox(person, { offsetTop: 20, offsetHeight: 34 });
    setBox(launcher, { offsetTop: 62, offsetHeight: 28 }); // 102

    act(() => { resizeCallbacks.forEach((cb) => cb([], {} as ResizeObserver)); });
    expect(shell.style.getPropertyValue("--mail-header-height")).toBe("128px");

    setBox(readerSubject, { offsetTop: 20, offsetHeight: 44 }); // 76 -> back to floor 102 from contextRow
    act(() => { resizeCallbacks.forEach((cb) => cb([], {} as ResizeObserver)); });
    expect(shell.style.getPropertyValue("--mail-header-height")).toBe("102px");

    setBox(launcher, { offsetTop: 62, offsetHeight: 0 });
    setBox(person, { offsetTop: 20, offsetHeight: 30 });
    act(() => { resizeCallbacks.forEach((cb) => cb([], {} as ResizeObserver)); });
    expect(shell.style.getPropertyValue("--mail-header-height")).toBe("90px");
  });

  it("caps .context-ai-row sky height to the header band when an expanded .context-section is present", () => {
    const { container } = render(<Harness active />);
    const shell = container.querySelector<HTMLElement>("main.app-shell")!;
    const threadHeader = container.querySelector<HTMLElement>(".thread-header")!;
    const threadTitle = container.querySelector<HTMLElement>(".thread-header-title")!;
    const readerHeader = container.querySelector<HTMLElement>(".reader-header")!;
    const readerSubject = container.querySelector<HTMLElement>(".reader-subject")!;
    const contextRow = container.querySelector<HTMLElement>(".context-ai-row")!;
    const person = container.querySelector<HTMLElement>(".context-person")!;
    const launcher = container.querySelector<HTMLElement>(".context-ai-launcher")!;

    setBox(threadHeader, { paddingBottom: "12px" });
    setBox(threadTitle, { offsetTop: 20, offsetHeight: 50 });
    setBox(readerHeader, { paddingBottom: "12px" });
    setBox(readerSubject, { offsetTop: 20, offsetHeight: 96 }); // 128px tall subject
    setBox(contextRow, { paddingBottom: "0px" });
    setBox(person, { offsetTop: 20, offsetHeight: 32 });
    setBox(launcher, { offsetTop: 60, offsetHeight: 28 }); // contentBottom = 88 -> natural 100

    const brief = document.createElement("section");
    brief.className = "context-section";
    setBox(brief, { offsetTop: 128, offsetHeight: 420 });
    contextRow.appendChild(brief);

    act(() => { mutationCallbacks.forEach((cb) => cb([], {} as MutationObserver)); });

    expect(shell.style.getPropertyValue("--mail-header-height")).toBe("128px");
    expect(contextRow.style.getPropertyValue("--context-sky-height")).toBe("128px");
    // Gap = synced (128) - contentBottom (88) - rowGap (8) = 32px
    expect(contextRow.style.getPropertyValue("--context-sky-gap")).toBe("32px");
  });

  it("syncs --mail-header-height with the backdrop off (no .today-backdrop child)", () => {
    const { container } = render(<HarnessNoBackdrop state="conversation" />);
    const shell = container.querySelector<HTMLElement>("main.app-shell")!;
    const threadTitle = container.querySelector<HTMLElement>(".thread-header-title")!;
    const readerSubject = container.querySelector<HTMLElement>(".reader-subject")!;
    const person = container.querySelector<HTMLElement>(".context-person")!;
    const launcher = container.querySelector<HTMLElement>(".context-ai-launcher")!;

    setBox(threadTitle, { offsetTop: 20, offsetHeight: 50 });
    setBox(readerSubject, { offsetTop: 20, offsetHeight: 96 }); // 116 + paddingBottom 0
    setBox(person, { offsetTop: 20, offsetHeight: 34 });
    setBox(launcher, { offsetTop: 62, offsetHeight: 28 }); // 90

    act(() => { resizeCallbacks.forEach((cb) => cb([], {} as ResizeObserver)); });
    expect(shell.style.getPropertyValue("--mail-header-height")).toBe("116px");
  });

  it("shares the floor height across the empty reader and sky-cap states without a backdrop", () => {
    const { container } = render(<HarnessNoBackdrop state="empty" />);
    const shell = container.querySelector<HTMLElement>("main.app-shell")!;
    expect(container.querySelector(".today-backdrop")).toBeNull();
    expect(shell.style.getPropertyValue("--mail-header-height")).toBe("90px");
  });

  it("measures a loading sky-cap without a backdrop beside the full reader header", () => {
    const { container } = render(<HarnessNoBackdrop state="loading" />);
    const shell = container.querySelector<HTMLElement>("main.app-shell")!;
    const readerSubject = container.querySelector<HTMLElement>(".reader-subject")!;
    expect(container.querySelector(".today-backdrop")).toBeNull();
    expect(container.querySelector(".context-panel-sky-cap")).not.toBeNull();
    setBox(readerSubject, { offsetTop: 20, offsetHeight: 96 }); // 116, sky-cap holds the 90px floor
    act(() => { resizeCallbacks.forEach((cb) => cb([], {} as ResizeObserver)); });
    expect(shell.style.getPropertyValue("--mail-header-height")).toBe("116px");
  });

  it("syncs the compose-context header without a backdrop", () => {
    const { container } = render(<HarnessNoBackdrop state="compose" />);
    const shell = container.querySelector<HTMLElement>("main.app-shell")!;
    const composeHeader = container.querySelector<HTMLElement>(".compose-context-header")!;
    const person = composeHeader.querySelector<HTMLElement>(".context-person")!;
    setBox(composeHeader, { paddingBottom: "12px" });
    setBox(person, { offsetTop: 20, offsetHeight: 80 }); // 112
    act(() => { resizeCallbacks.forEach((cb) => cb([], {} as ResizeObserver)); });
    expect(shell.style.getPropertyValue("--mail-header-height")).toBe("112px");
  });

  it("syncs the outbox detail reader header without a backdrop", () => {
    const { container } = render(<HarnessNoBackdrop state="outbox" />);
    const shell = container.querySelector<HTMLElement>("main.app-shell")!;
    const readerSubject = container.querySelector<HTMLElement>(".reader-subject")!;
    setBox(readerSubject, { offsetTop: 20, offsetHeight: 96 }); // 116
    act(() => { resizeCallbacks.forEach((cb) => cb([], {} as ResizeObserver)); });
    expect(shell.style.getPropertyValue("--mail-header-height")).toBe("116px");
  });

  it("ignores a hidden reader header (narrow layout) in favour of the visible headers", () => {
    const { container } = render(<HarnessNoBackdrop state="conversation" />);
    const shell = container.querySelector<HTMLElement>("main.app-shell")!;
    const reader = container.querySelector<HTMLElement>(".reader")!;
    const readerSubject = container.querySelector<HTMLElement>(".reader-subject")!;
    const launcher = container.querySelector<HTMLElement>(".context-ai-launcher")!;
    reader.style.display = "none";
    setBox(readerSubject, { offsetTop: 20, offsetHeight: 200 }); // 220 if measured, must be ignored
    setBox(launcher, { offsetTop: 62, offsetHeight: 28 }); // bottom 90 + default bottom padding 12 = 102
    act(() => { resizeCallbacks.forEach((cb) => cb([], {} as ResizeObserver)); });
    expect(shell.style.getPropertyValue("--mail-header-height")).toBe("102px");
  });

  it("clears --mail-header-height when inactive", () => {
    const { container, rerender } = render(<Harness active />);
    const shell = container.querySelector<HTMLElement>("main.app-shell")!;
    expect(shell.style.getPropertyValue("--mail-header-height")).toBe("90px");

    rerender(<Harness active={false} />);
    expect(shell.style.getPropertyValue("--mail-header-height")).toBe("");
  });

  it("includes border-bottom width and subpixel bounding rects in border-box height measurement", () => {
    const { container } = render(<Harness active />);
    const shell = container.querySelector<HTMLElement>("main.app-shell")!;
    const contextRow = container.querySelector<HTMLElement>(".context-ai-row")!;
    const person = container.querySelector<HTMLElement>(".context-person")!;
    const launcher = container.querySelector<HTMLElement>(".context-ai-launcher")!;

    contextRow.style.paddingBottom = "12px";
    contextRow.style.borderBottom = "1px solid transparent";
    vi.spyOn(contextRow, "getBoundingClientRect").mockReturnValue({ top: 28, bottom: 138.4, height: 110.4 } as DOMRect);
    vi.spyOn(person, "getBoundingClientRect").mockReturnValue({ top: 48, bottom: 82.2, height: 34.2 } as DOMRect);
    vi.spyOn(launcher, "getBoundingClientRect").mockReturnValue({ top: 90.2, bottom: 125.4, height: 35.2 } as DOMRect);

    act(() => { resizeCallbacks.forEach((cb) => cb([], {} as ResizeObserver)); });
    // contentBottom = 125.4 - 28 = 97.4; + 12px paddingBottom + 1px borderBottom = 110.4 -> ceil 111px
    expect(shell.style.getPropertyValue("--mail-header-height")).toBe("111px");
  });

  it("subtracts the expanded section border-top from --context-sky-height and preserves subpixel gap", () => {
    const { container } = render(<Harness active />);
    const shell = container.querySelector<HTMLElement>("main.app-shell")!;
    const readerHeader = container.querySelector<HTMLElement>(".reader-header")!;
    const readerSubject = container.querySelector<HTMLElement>(".reader-subject")!;
    const contextRow = container.querySelector<HTMLElement>(".context-ai-row")!;
    const person = container.querySelector<HTMLElement>(".context-person")!;
    const launcher = container.querySelector<HTMLElement>(".context-ai-launcher")!;

    setBox(readerHeader, { paddingBottom: "12px" });
    readerHeader.style.borderBottom = "1px solid transparent";
    setBox(readerSubject, { offsetTop: 20, offsetHeight: 95 }); // 115 + 12 + 1 = 128

    contextRow.style.paddingBottom = "0px";
    contextRow.style.rowGap = "8px";
    vi.spyOn(contextRow, "getBoundingClientRect").mockReturnValue({ top: 0, bottom: 500, height: 500 } as DOMRect);
    vi.spyOn(person, "getBoundingClientRect").mockReturnValue({ top: 20, bottom: 52, height: 32 } as DOMRect);
    vi.spyOn(launcher, "getBoundingClientRect").mockReturnValue({ top: 60, bottom: 88.5, height: 28.5 } as DOMRect);

    const brief = document.createElement("section");
    brief.className = "context-section";
    brief.style.borderTop = "1px solid transparent";
    contextRow.appendChild(brief);

    act(() => { mutationCallbacks.forEach((cb) => cb([], {} as MutationObserver)); });

    expect(shell.style.getPropertyValue("--mail-header-height")).toBe("128px");
    expect(contextRow.style.getPropertyValue("--context-sky-height")).toBe("127px");
    // skyHeight (127) - contentBottom (88.5) - rowGap (8) = 30.5px
    expect(contextRow.style.getPropertyValue("--context-sky-gap")).toBe("30.5px");
  });

  it("ignores a hidden context panel in favor of the visible collapsed side-panel strip", () => {
    const { container } = render(<Harness active />);
    const shell = container.querySelector<HTMLElement>("main.app-shell")!;
    const contextPanel = container.querySelector<HTMLElement>(".mail-context-panel")!;
    const contextRow = container.querySelector<HTMLElement>(".context-ai-row")!;
    const person = container.querySelector<HTMLElement>(".context-person")!;
    const launcher = container.querySelector<HTMLElement>(".context-ai-launcher")!;

    contextPanel.style.display = "none";
    setBox(contextRow, { paddingBottom: "12px" });
    setBox(person, { offsetTop: 20, offsetHeight: 60 });
    setBox(launcher, { offsetTop: 90, offsetHeight: 40 }); // 142px if measured, must be ignored

    const strip = document.createElement("div");
    strip.className = "side-panel-strip";
    const stripHeader = document.createElement("div");
    stripHeader.className = "side-panel-strip-header";
    stripHeader.appendChild(Object.assign(document.createElement("div"), { className: "today-backdrop" }));
    strip.appendChild(stripHeader);
    shell.appendChild(strip);

    act(() => { mutationCallbacks.forEach((cb) => cb([], {} as MutationObserver)); });

    expect(shell.style.getPropertyValue("--mail-header-height")).toBe("90px");
  });

  it("keeps --mail-header-height steady at 90px when an inline launcher appears beside the contact", () => {
    const { container } = render(<Harness active />);
    const shell = container.querySelector<HTMLElement>("main.app-shell")!;
    const contextRow = container.querySelector<HTMLElement>(".context-ai-row")!;
    const person = container.querySelector<HTMLElement>(".context-person")!;
    const launcher = container.querySelector<HTMLElement>(".context-ai-launcher")!;

    contextRow.style.paddingBottom = "12px";
    contextRow.style.borderBottom = "1px solid transparent";
    vi.spyOn(contextRow, "getBoundingClientRect").mockReturnValue({ top: 0, bottom: 90, height: 90 } as DOMRect);
    vi.spyOn(person, "getBoundingClientRect").mockReturnValue({ top: 20, bottom: 56, height: 36 } as DOMRect);
    vi.spyOn(launcher, "getBoundingClientRect").mockReturnValue({ top: 20, bottom: 48, height: 0 } as DOMRect);

    act(() => { resizeCallbacks.forEach((cb) => cb([], {} as ResizeObserver)); });
    expect(shell.style.getPropertyValue("--mail-header-height")).toBe("90px");

    vi.spyOn(launcher, "getBoundingClientRect").mockReturnValue({ top: 24, bottom: 52, height: 28 } as DOMRect);
    act(() => { resizeCallbacks.forEach((cb) => cb([], {} as ResizeObserver)); });
    expect(shell.style.getPropertyValue("--mail-header-height")).toBe("90px");
  });

  it("excludes .assistant-context-section from header height and caps sky vars above it", () => {
    const { container } = render(<Harness active />);
    const shell = container.querySelector<HTMLElement>("main.app-shell")!;
    const contextRow = container.querySelector<HTMLElement>(".context-ai-row")!;
    const person = container.querySelector<HTMLElement>(".context-person")!;
    const launcher = container.querySelector<HTMLElement>(".context-ai-launcher")!;

    contextRow.style.paddingBottom = "0px";
    contextRow.style.rowGap = "4px";
    vi.spyOn(contextRow, "getBoundingClientRect").mockReturnValue({ top: 0, bottom: 320, height: 320 } as DOMRect);
    vi.spyOn(person, "getBoundingClientRect").mockReturnValue({ top: 20, bottom: 56, height: 36 } as DOMRect);
    vi.spyOn(launcher, "getBoundingClientRect").mockReturnValue({ top: 24, bottom: 52, height: 28 } as DOMRect);

    const banner = document.createElement("section");
    banner.className = "assistant-context-section";
    banner.style.borderTop = "1px solid transparent";
    vi.spyOn(banner, "getBoundingClientRect").mockReturnValue({ top: 90, bottom: 290, height: 200 } as DOMRect);
    contextRow.appendChild(banner);

    act(() => { mutationCallbacks.forEach((cb) => cb([], {} as MutationObserver)); });

    expect(shell.style.getPropertyValue("--mail-header-height")).toBe("90px");
    expect(contextRow.style.getPropertyValue("--context-sky-height")).toBe("89px");
    // skyHeight (89) - contentBottom (56) - rowGap (4) = 29px
    expect(contextRow.style.getPropertyValue("--context-sky-gap")).toBe("29px");
  });
});
