import { act, fireEvent, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { runBeforeExitTasks } from "./beforeExit";
import {
  NOTE_SCROLL_POSITIONS_KEY,
  readNoteScrollPositions,
  saveNoteScrollPosition,
} from "./noteScrollPositions";
import { useNoteScrollPosition } from "./useNoteScrollPosition";

function installFakeResizeObserver() {
  const observed = new Set<Element>();
  let callback: ResizeObserverCallback = () => {};
  let disconnected = false;
  class FakeResizeObserver {
    constructor(cb: ResizeObserverCallback) { callback = cb; }
    observe(target: Element) { observed.add(target); }
    unobserve(target: Element) { observed.delete(target); }
    disconnect() { disconnected = true; }
  }
  vi.stubGlobal("ResizeObserver", FakeResizeObserver);
  return {
    observed,
    get disconnected() { return disconnected; },
    notify: () => callback([], {} as ResizeObserver),
  };
}

function makePane({ clientHeight = 600, scrollHeight = 4000, scrollTop = 0 } = {}) {
  const pane = document.createElement("div");
  const body = document.createElement("div");
  body.className = "note-editor-surface";
  pane.appendChild(body);
  Object.defineProperty(pane, "clientHeight", { configurable: true, value: clientHeight });
  Object.defineProperty(pane, "scrollHeight", { configurable: true, value: scrollHeight });
  pane.scrollTop = scrollTop;
  document.body.appendChild(pane);
  return pane;
}

describe("useNoteScrollPosition", () => {
  afterEach(() => {
    localStorage.removeItem(NOTE_SCROLL_POSITIONS_KEY);
    document.body.innerHTML = "";
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });

  it("saves the scrolled offset when switching notes, unmounting, on pagehide, and before exit", async () => {
    const pane = makePane();
    const view = renderHook(
      ({ noteKey, ready }) => useNoteScrollPosition({ pane, noteKey, ready }),
      { initialProps: { noteKey: "note-1", ready: true } },
    );

    pane.scrollTop = 1400;
    fireEvent.scroll(pane);
    view.rerender({ noteKey: "note-2", ready: true });
    expect(readNoteScrollPositions()).toEqual([expect.objectContaining({ noteKey: "note-1", scrollTop: 1400 })]);

    pane.scrollTop = 900;
    fireEvent.scroll(pane);
    act(() => { window.dispatchEvent(new Event("pagehide")); });
    expect(readNoteScrollPositions()[0]).toEqual(expect.objectContaining({ noteKey: "note-2", scrollTop: 900 }));

    pane.scrollTop = 1800;
    fireEvent.scroll(pane);
    await act(async () => { await runBeforeExitTasks(); });
    expect(readNoteScrollPositions()[0]).toEqual(expect.objectContaining({ noteKey: "note-2", scrollTop: 1800 }));

    pane.scrollTop = 2100;
    fireEvent.scroll(pane);
    view.unmount();
    expect(readNoteScrollPositions()[0]).toEqual(expect.objectContaining({ noteKey: "note-2", scrollTop: 2100 }));
  });

  it("restores a saved offset and holds it across resizes and DOM mutations until the user moves", async () => {
    const resize = installFakeResizeObserver();
    saveNoteScrollPosition("note-1", 1500);
    const pane = makePane();

    const view = renderHook(
      ({ noteKey, ready }) => useNoteScrollPosition({ pane, noteKey, ready }),
      { initialProps: { noteKey: "note-1", ready: true } },
    );

    expect(pane.scrollTop).toBe(1500);
    expect(resize.observed.has(pane)).toBe(true);
    expect(resize.observed.has(pane.firstElementChild!)).toBe(true);

    // Simulating the editor remounting short, clamping scrollTop, then growing back.
    pane.scrollTop = 0;
    resize.notify();
    expect(pane.scrollTop).toBe(1500);

    const prose = document.createElement("div");
    prose.className = "ProseMirror";
    pane.scrollTop = 0;
    await act(async () => {
      pane.firstElementChild!.appendChild(prose);
      await Promise.resolve();
    });
    expect(pane.scrollTop).toBe(1500);
    expect(resize.observed.has(prose)).toBe(true);

    // Once the user interacts, the pin releases and scrolling updates the saved offset.
    fireEvent.wheel(window);
    expect(resize.disconnected).toBe(true);
    pane.scrollTop = 2200;
    fireEvent.scroll(pane);
    view.unmount();
    expect(readNoteScrollPositions()).toEqual([expect.objectContaining({ noteKey: "note-1", scrollTop: 2200 })]);
  });

  it("releases the pin when a scroll moves away from the restored offset", () => {
    const resize = installFakeResizeObserver();
    saveNoteScrollPosition("note-1", 1500);
    const pane = makePane();

    const view = renderHook(() => useNoteScrollPosition({ pane, noteKey: "note-1", ready: true }));
    expect(pane.scrollTop).toBe(1500);

    pane.scrollTop = 400;
    fireEvent.scroll(pane);
    expect(resize.disconnected).toBe(true);
    view.unmount();
    expect(readNoteScrollPositions()).toEqual([expect.objectContaining({ noteKey: "note-1", scrollTop: 400 })]);
  });

  it("does not overwrite a saved position when leaving without scrolling or while loading", () => {
    const savedAt = Date.now();
    saveNoteScrollPosition("note-1", 1600, savedAt);
    const pane = makePane();

    const view = renderHook(
      ({ noteKey, ready }) => useNoteScrollPosition({ pane, noteKey, ready }),
      { initialProps: { noteKey: "note-1", ready: false } },
    );
    pane.scrollTop = 300;
    fireEvent.scroll(pane);
    view.rerender({ noteKey: "note-2", ready: false });
    expect(readNoteScrollPositions()).toEqual([{ noteKey: "note-1", scrollTop: 1600, savedAt }]);

    view.rerender({ noteKey: "note-1", ready: true });
    expect(pane.scrollTop).toBe(1600);
    view.unmount();
    expect(readNoteScrollPositions()).toEqual([{ noteKey: "note-1", scrollTop: 1600, savedAt }]);
  });

  it("forgets a saved position when scrolling back to the top and keeps a bottom position", () => {
    saveNoteScrollPosition("note-1", 1500);
    const pane = makePane({ clientHeight: 600, scrollHeight: 4000 });

    const view = renderHook(() => useNoteScrollPosition({ pane, noteKey: "note-1", ready: true }));
    fireEvent.pointerDown(window);
    pane.scrollTop = 3400;
    fireEvent.scroll(pane);
    view.unmount();
    expect(readNoteScrollPositions()).toEqual([expect.objectContaining({ noteKey: "note-1", scrollTop: 3400 })]);

    const second = renderHook(() => useNoteScrollPosition({ pane, noteKey: "note-1", ready: true }));
    expect(pane.scrollTop).toBe(3400);
    fireEvent.keyDown(window, { key: "ArrowUp" });
    pane.scrollTop = 0;
    fireEvent.scroll(pane);
    second.unmount();
    expect(readNoteScrollPositions()).toEqual([]);
  });

  it("resets scrollTop to 0 when opening a note with no saved position without recording it", () => {
    const pane = makePane({ scrollTop: 950 });
    const view = renderHook(() => useNoteScrollPosition({ pane, noteKey: "note-new", ready: true }));
    expect(pane.scrollTop).toBe(0);
    fireEvent.scroll(pane);
    view.unmount();
    expect(readNoteScrollPositions()).toEqual([]);
  });

  it("skips restoring when suppressRestore is true and releases an active pin when it turns true", () => {
    const resize = installFakeResizeObserver();
    saveNoteScrollPosition("note-1", 1500);
    const pane = makePane();

    const suppressed = renderHook(() => useNoteScrollPosition({ pane, noteKey: "note-1", ready: true, suppressRestore: true }));
    expect(pane.scrollTop).toBe(0);
    suppressed.unmount();

    const live = renderHook(
      ({ suppressRestore }) => useNoteScrollPosition({ pane, noteKey: "note-1", ready: true, suppressRestore }),
      { initialProps: { suppressRestore: false } },
    );
    expect(pane.scrollTop).toBe(1500);
    expect(resize.disconnected).toBe(false);
    live.rerender({ suppressRestore: true });
    expect(resize.disconnected).toBe(true);
    live.unmount();
  });
});
