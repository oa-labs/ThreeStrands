import { act, fireEvent, render, renderHook } from "@testing-library/react";
import { createElement } from "react";
import { describe, expect, it, vi } from "vitest";
import type { Message, ThreadDetail } from "./domain";
import { READING_POSITION_MAX_AGE_MS, READING_POSITIONS_KEY, readReadingPositions } from "./readingPositions";
import { READER_PRESENTATION_KEY, saveReaderPresentation } from "./readerPresentation";
import { useReaderState } from "./useReaderState";

const message = (id: string, unread = false): Message => ({
  id,
  threadId: "thread-1",
  sender: `${id}@example.com`,
  recipients: ["me@example.com"],
  sentAt: "2026-09-18T12:00:00Z",
  bodyHtml: `<p>${id}</p>`,
  bodyText: id,
  unread,
  attachments: [],
});

const detail: ThreadDetail = {
  thread: {
    id: "thread-1",
    providerThreadId: "provider-1",
    subject: "Subject",
    snippet: "Snippet",
    participants: ["sender@example.com"],
    lastMessageAt: "2026-09-18T12:00:00Z",
    lastReceivedAt: "2026-09-18T12:00:00Z",
    unread: true,
    starred: false,
    archived: false,
    trashed: false,
    labels: ["INBOX"],
    accountId: "account@example.com",
    summary: null,
    summaryGeneratedAt: null,
    summaryRevision: null,
    hasAttachments: false,
  },
  messages: [message("older"), message("latest")],
};

describe("useReaderState", () => {
  it("expands the latest message and tracks the displayed latest message", () => {
    const { result } = renderHook((props) => useReaderState(props), {
      initialProps: {
        selectedThreadId: "thread-1",
        detail: detail as ThreadDetail | null,
        displayedMessages: detail.messages,
        composerOpen: false,
      },
    });

    expect(result.current.messageExpansionOverrides).toEqual(new Map([
      ["older", false],
      ["latest", true],
    ]));
    expect(result.current.activeMessageId).toBe("latest");
    expect(result.current.latestDisplayedMessageId).toBe("latest");
  });

  it.each(["older", "latest"])("restores expansion choices and the focused %s message after a fresh start", (focused) => {
    const props = { selectedThreadId: "thread-1", detail, displayedMessages: detail.messages, composerOpen: false };
    const first = renderHook(() => useReaderState(props), { reactStrictMode: true });
    const expanded = new Map([["older", focused === "older"], ["latest", focused === "latest"]]);
    act(() => {
      first.result.current.setMessageExpansionOverrides(expanded);
      first.result.current.setQuoteExpanded(focused, true);
      first.result.current.setActiveMessageId(focused);
      first.result.current.activeMessageIdRef.current = focused;
    });
    first.unmount();
    // A real restart initially has no detail; it arrives asynchronously.
    const restarted = renderHook((input) => useReaderState(input), {
      reactStrictMode: true,
      initialProps: { ...props, detail: null as ThreadDetail | null, displayedMessages: [] as Message[] },
    });
    restarted.rerender(props);
    expect(restarted.result.current.messageExpansionOverrides).toEqual(expanded);
    expect(restarted.result.current.expandedQuoteMessageIds).toEqual(new Set([focused]));
    expect(restarted.result.current.activeMessageId).toBe(focused);
    expect(restarted.result.current.activeMessageIdRef.current).toBe(focused);
    expect(restarted.result.current.readingMessageId).toBe(focused);
  });

  it("restores each conversation independently when switching with detail already loaded", () => {
    const props = { selectedThreadId: "thread-1", detail, displayedMessages: detail.messages, composerOpen: false };
    const { result, rerender, unmount } = renderHook((input) => useReaderState(input), { initialProps: props });
    act(() => {
      result.current.setMessageExpansionOverrides(new Map([["older", true], ["latest", false]]));
      result.current.setActiveMessageId("older");
      result.current.setQuoteExpanded("older", true);
    });
    const other = { ...detail, thread: { ...detail.thread, id: "thread-2" }, messages: [message("other")] };
    rerender({ ...props, selectedThreadId: "thread-2", detail: other, displayedMessages: other.messages });
    expect(result.current.activeMessageId).toBe("other");
    expect(result.current.messageExpansionOverrides).toEqual(new Map([["other", true]]));
    expect(result.current.expandedQuoteMessageIds.size).toBe(0);
    rerender(props);
    expect(result.current.activeMessageId).toBe("older");
    expect(result.current.messageExpansionOverrides).toEqual(new Map([["older", true], ["latest", false]]));
    expect(result.current.expandedQuoteMessageIds).toEqual(new Set(["older"]));
    act(() => result.current.setQuoteExpanded("older", false));
    unmount();
    const reopened = renderHook(() => useReaderState(props));
    expect(reopened.result.current.expandedQuoteMessageIds.size).toBe(0);
  });

  it("restores all-collapsed conversations and falls back when the focused message was removed", () => {
    saveReaderPresentation({ threadId: "thread-1", latestMessageId: "latest", activeMessageId: "deleted",
      expanded: [["older", false], ["latest", false], ["deleted", true]] });
    const { result } = renderHook(() => useReaderState({ selectedThreadId: "thread-1", detail, displayedMessages: detail.messages, composerOpen: false }));
    expect(result.current.messageExpansionOverrides).toEqual(new Map([["older", false], ["latest", false]]));
    expect(result.current.activeMessageId).toBe("latest");
  });

  it("opens a newly arrived message while retaining earlier expansion choices", () => {
    saveReaderPresentation({ threadId: "thread-1", latestMessageId: "previous", activeMessageId: "older",
      expanded: [["older", true]] });
    const { result } = renderHook(() => useReaderState({ selectedThreadId: "thread-1", detail, displayedMessages: detail.messages, composerOpen: false }));
    expect(result.current.messageExpansionOverrides).toEqual(new Map([["older", true], ["latest", true]]));
    expect(result.current.activeMessageId).toBe("latest");
  });

  it("preserves explicit expansion choices while detail messages refresh", () => {
    const { result, rerender } = renderHook((props) => useReaderState(props), {
      initialProps: {
        selectedThreadId: "thread-1",
        detail: detail as ThreadDetail | null,
        displayedMessages: detail.messages,
        composerOpen: true,
      },
    });

    act(() => {
      result.current.setMessageExpansionOverrides(new Map([["older", true], ["latest", false]]));
      result.current.setQuoteExpanded("latest", true);
    });
    rerender({
      selectedThreadId: "thread-1",
      detail: { ...detail, messages: [...detail.messages, message("newest")] },
      displayedMessages: [...detail.messages, message("newest")],
      composerOpen: true,
    });

    expect(result.current.messageExpansionOverrides).toEqual(new Map([
      ["older", true],
      ["latest", false],
      ["newest", true],
    ]));
    expect(result.current.expandedQuoteMessageIds).toEqual(new Set(["latest"]));
  });

  it("keeps every unread message expanded after auto-read marks the conversation read", () => {
    const unread = [message("first-unread", true), message("second-unread", true), message("latest", true)];
    const open = { ...detail, messages: unread };
    const { result, rerender } = renderHook((props) => useReaderState(props), {
      initialProps: { selectedThreadId: "thread-1", detail: open as ThreadDetail | null, displayedMessages: unread, composerOpen: false },
    });
    const expanded = new Map([["first-unread", true], ["second-unread", true], ["latest", true]]);
    expect(result.current.messageExpansionOverrides).toEqual(expanded);

    // The auto-read timer's mutation clears the unread flag on the same messages.
    const read = unread.map((item) => ({ ...item, unread: false }));
    rerender({ selectedThreadId: "thread-1", detail: { ...open, messages: read }, displayedMessages: read, composerOpen: false });

    expect(result.current.messageExpansionOverrides).toEqual(expanded);
    expect(result.current.activeMessageId).toBe("latest");
  });

  it("resets reader state when selection changes and does not scroll without thread detail", () => {
    const scrollIntoView = vi.fn();
    const { result, rerender } = renderHook((props) => useReaderState(props), {
      initialProps: {
        selectedThreadId: "thread-1",
        detail: detail as ThreadDetail | null,
        displayedMessages: detail.messages,
        composerOpen: false,
      },
    });
    result.current.latestMessageRef.current = { scrollIntoView } as unknown as HTMLElement;
    act(() => result.current.attachMessageStack(document.createElement("div")));
    scrollIntoView.mockClear();
    rerender({
      selectedThreadId: "thread-2",
      detail: null,
      displayedMessages: [],
      composerOpen: false,
    });

    expect(result.current.messageExpansionOverrides).toEqual(new Map());
    expect(result.current.activeMessageId).toBeNull();
    expect(scrollIntoView).not.toHaveBeenCalled();
  });

  it.each(["read status", "summary", "refresh"])("preserves scroll and active message after a %s update", (update) => {
    const scrollIntoView = vi.fn();
    const { result, rerender } = renderHook((props) => useReaderState(props), {
      initialProps: {
        selectedThreadId: "thread-1",
        detail: null as ThreadDetail | null,
        displayedMessages: [] as Message[],
        composerOpen: false,
      },
    });
    result.current.latestMessageRef.current = { scrollIntoView } as unknown as HTMLElement;
    act(() => result.current.attachMessageStack(document.createElement("div")));
    rerender({ selectedThreadId: "thread-1", detail, displayedMessages: detail.messages, composerOpen: false });
    expect(scrollIntoView).toHaveBeenCalledTimes(1);
    act(() => {
      result.current.activeMessageIdRef.current = "older";
      result.current.setActiveMessageId("older");
    });
    const refreshed: ThreadDetail = {
      ...detail,
      thread: {
        ...detail.thread,
        ...(update === "read status" ? { unread: false } : {}),
        ...(update === "summary" ? { summary: "A new summary" } : {}),
      },
      messages: detail.messages.map((item) => ({ ...item, unread: false })),
    };
    rerender({ selectedThreadId: "thread-1", detail: refreshed, displayedMessages: refreshed.messages, composerOpen: false });

    expect(scrollIntoView).toHaveBeenCalledTimes(1);
    expect(result.current.activeMessageId).toBe("older");
    expect(result.current.activeMessageIdRef.current).toBe("older");
  });

  it("scrolls when a new latest message arrives and when a conversation is reopened", () => {
    const scrollIntoView = vi.fn();
    const { result, rerender } = renderHook((props) => useReaderState(props), {
      initialProps: {
        selectedThreadId: "thread-1" as string | null,
        detail: null as ThreadDetail | null,
        displayedMessages: [] as Message[],
        composerOpen: false,
      },
    });
    result.current.latestMessageRef.current = { scrollIntoView } as unknown as HTMLElement;
    act(() => result.current.attachMessageStack(document.createElement("div")));
    rerender({ selectedThreadId: "thread-1", detail, displayedMessages: detail.messages, composerOpen: false });
    const next = { ...detail, messages: [...detail.messages, message("newest")] };
    rerender({ selectedThreadId: "thread-1", detail: next, displayedMessages: next.messages, composerOpen: false });
    expect(scrollIntoView).toHaveBeenCalledTimes(2);
    expect(result.current.activeMessageId).toBe("newest");

    rerender({ selectedThreadId: null, detail: null, displayedMessages: [], composerOpen: false });
    rerender({ selectedThreadId: "thread-1", detail: next, displayedMessages: next.messages, composerOpen: false });
    expect(scrollIntoView).toHaveBeenCalledTimes(3);
  });

  it("does not scroll again when a composer closes after the conversation was positioned", () => {
    const scrollIntoView = vi.fn();
    const { result, rerender } = renderHook((props) => useReaderState(props), {
      initialProps: {
        selectedThreadId: "thread-1",
        detail: null as ThreadDetail | null,
        displayedMessages: [] as Message[],
        composerOpen: false,
      },
    });
    result.current.latestMessageRef.current = { scrollIntoView } as unknown as HTMLElement;
    act(() => result.current.attachMessageStack(document.createElement("div")));
    rerender({ selectedThreadId: "thread-1", detail, displayedMessages: detail.messages, composerOpen: false });
    rerender({ selectedThreadId: "thread-1", detail, displayedMessages: detail.messages, composerOpen: true });
    rerender({ selectedThreadId: "thread-1", detail, displayedMessages: detail.messages, composerOpen: false });
    expect(scrollIntoView).toHaveBeenCalledTimes(1);
  });

  it.each([
    { composerOpen: false, scrolls: true },
    { composerOpen: true, scrolls: false },
  ])("scrolls to the latest message when detail loads only without a composer (composerOpen: $composerOpen)", ({ composerOpen, scrolls }) => {
    const scrollIntoView = vi.fn();
    const { result, rerender } = renderHook((props) => useReaderState(props), {
      initialProps: {
        selectedThreadId: "thread-1",
        detail: null as ThreadDetail | null,
        displayedMessages: [] as Message[],
        composerOpen,
      },
    });
    result.current.latestMessageRef.current = { scrollIntoView } as unknown as HTMLElement;
    act(() => result.current.attachMessageStack(document.createElement("div")));

    rerender({ selectedThreadId: "thread-1", detail, displayedMessages: detail.messages, composerOpen });

    if (scrolls) {
      expect(scrollIntoView).toHaveBeenCalledTimes(1);
      expect(scrollIntoView).toHaveBeenCalledWith({ block: "start" });
    } else {
      expect(scrollIntoView).not.toHaveBeenCalled();
    }
    expect(result.current.latestDisplayedMessageId).toBe("latest");
  });

  it("scrolls to the latest message once the composer closes over loaded detail", () => {
    const scrollIntoView = vi.fn();
    const { result, rerender } = renderHook((props) => useReaderState(props), {
      initialProps: {
        selectedThreadId: "thread-1",
        detail: detail as ThreadDetail | null,
        displayedMessages: detail.messages,
        composerOpen: true,
      },
    });
    result.current.latestMessageRef.current = { scrollIntoView } as unknown as HTMLElement;
    act(() => result.current.attachMessageStack(document.createElement("div")));
    rerender({ selectedThreadId: "thread-1", detail, displayedMessages: detail.messages, composerOpen: true });
    expect(scrollIntoView).not.toHaveBeenCalled();

    rerender({ selectedThreadId: "thread-1", detail, displayedMessages: detail.messages, composerOpen: false });
    expect(scrollIntoView).toHaveBeenCalledTimes(1);
    expect(scrollIntoView).toHaveBeenCalledWith({ block: "start" });
  });

  describe("keeping the latest message at the top while its body sizes", () => {
    /** Mounts a stack whose latest message grows later, with a controllable ResizeObserver. */
    function mountGrowingReader() {
      const resize = { notify: () => {}, disconnected: false };
      vi.stubGlobal("ResizeObserver", class {
        constructor(callback: () => void) { resize.notify = () => { if (!resize.disconnected) callback(); }; }
        observe() {}
        disconnect() { resize.disconnected = true; }
      });
      const scrollIntoView = vi.fn();
      function Reader() {
        const reader = useReaderState({ selectedThreadId: "thread-1", detail, displayedMessages: detail.messages, composerOpen: false });
        return createElement("div", { ref: reader.attachMessageStack, "data-testid": "stack" },
          createElement("article", { ref: (node: HTMLElement | null) => {
            if (node) {
              node.scrollIntoView = scrollIntoView;
              Object.defineProperty(node, "offsetTop", { configurable: true, value: 900 });
            }
            reader.latestMessageRef.current = node;
          } }));
      }
      const view = render(createElement(Reader));
      return { stack: view.getByTestId("stack"), resize, scrollIntoView, unmount: view.unmount };
    }

    it("scrolls the stack back to the latest message's top, inside its scroll padding, each time it grows", () => {
      try {
        const reader = mountGrowingReader();
        expect(reader.scrollIntoView).toHaveBeenCalledTimes(1);
        reader.stack.style.scrollPaddingTop = "24px";
        reader.resize.notify();
        expect(reader.stack.scrollTop).toBe(876);
        reader.stack.scrollTop = 500;
        reader.resize.notify();
        expect(reader.stack.scrollTop).toBe(876);
        reader.unmount();
        expect(reader.resize.disconnected).toBe(true);
      } finally {
        vi.unstubAllGlobals();
      }
    });

    it.each(["wheel", "touchMove", "pointerDown", "keyDown"] as const)("stops pinning once the reader moves through the conversation (%s)", (event) => {
      try {
        const reader = mountGrowingReader();
        fireEvent[event](window);
        expect(window).toBeDefined();
        reader.resize.notify();
        expect(reader.stack.scrollTop).toBe(0);
        reader.unmount();
        expect(reader.resize.disconnected).toBe(true);
      } finally {
        vi.unstubAllGlobals();
      }
    });

    it("stops pinning when the stack scrolls away from where it was pinned, as from inside the email", () => {
      try {
        const reader = mountGrowingReader();
        fireEvent.scroll(reader.stack);
        reader.stack.scrollTop = 240;
        fireEvent.scroll(reader.stack);
        reader.resize.notify();
        expect(reader.stack.scrollTop).toBe(240);
        reader.unmount();
        expect(reader.resize.disconnected).toBe(true);
      } finally {
        vi.unstubAllGlobals();
      }
    });

    it("keeps the latest message pinned when an earlier card above it grows", () => {
      let notify = () => {};
      let disconnected = false;
      vi.stubGlobal("ResizeObserver", class {
        constructor(callback: () => void) { notify = () => { if (!disconnected) callback(); }; }
        observe() {}
        disconnect() { disconnected = true; }
      });
      const scrollIntoView = vi.fn();
      let earlierOffsetTop = 100;
      let latestOffsetTop = 900;
      function Reader() {
        const reader = useReaderState({ selectedThreadId: "thread-1", detail, displayedMessages: detail.messages, composerOpen: false });
        return createElement("div", { ref: reader.attachMessageStack, "data-testid": "stack" },
          createElement("article", {
            "data-testid": "earlier",
            ref: (node: HTMLElement | null) => {
              if (!node) return;
              reader.messageRefs.current.set("older", node);
              Object.defineProperty(node, "offsetTop", { configurable: true, get: () => earlierOffsetTop });
            },
          }),
          createElement("article", {
            "data-testid": "latest",
            ref: (node: HTMLElement | null) => {
              if (!node) return;
              node.scrollIntoView = scrollIntoView;
              reader.messageRefs.current.set("latest", node);
              reader.latestMessageRef.current = node;
              Object.defineProperty(node, "offsetTop", { configurable: true, get: () => latestOffsetTop });
            },
          }));
      }
      try {
        const view = render(createElement(Reader));
        const stack = view.getByTestId("stack");
        stack.style.scrollPaddingTop = "24px";
        notify();
        expect(stack.scrollTop).toBe(876);

        // An earlier card above `latest` finishes loading and grows by 400px.
        earlierOffsetTop = 100;
        latestOffsetTop = 1300;
        notify();
        expect(stack.scrollTop).toBe(1276);

        view.unmount();
        expect(disconnected).toBe(true);
      } finally {
        vi.unstubAllGlobals();
      }
    });

    it("anchors the visible/active card when earlier cards grow after the open pin releases, without moving on below/self resize or at top", () => {
      let notify = () => {};
      vi.stubGlobal("ResizeObserver", class {
        constructor(callback: () => void) { notify = callback; }
        observe() {}
        disconnect() {}
      });
      const rect = (top: number, height: number) => ({ top, bottom: top + height, height, left: 0, right: 0, width: 0, x: 0, y: top, toJSON: () => ({}) }) as DOMRect;
      let latestOffsetTop = 900;
      let latestHeight = 300;
      const earlierOffsetTop = 100;
      function Reader() {
        const reader = useReaderState({ selectedThreadId: "thread-1", detail, displayedMessages: detail.messages, composerOpen: false });
        return createElement("div", { ref: reader.attachMessageStack, "data-testid": "stack" },
          createElement("article", {
            "data-testid": "earlier",
            ref: (node: HTMLElement | null) => {
              if (!node) return;
              reader.messageRefs.current.set("older", node);
              Object.defineProperty(node, "offsetTop", { configurable: true, get: () => earlierOffsetTop });
              node.getBoundingClientRect = () => rect(earlierOffsetTop - (node.parentElement?.scrollTop ?? 0), 200);
            },
          }),
          createElement("article", {
            "data-testid": "latest",
            ref: (node: HTMLElement | null) => {
              if (!node) return;
              node.scrollIntoView = vi.fn();
              reader.messageRefs.current.set("latest", node);
              reader.latestMessageRef.current = node;
              Object.defineProperty(node, "offsetTop", { configurable: true, get: () => latestOffsetTop });
              node.getBoundingClientRect = () => rect(latestOffsetTop - (node.parentElement?.scrollTop ?? 0), latestHeight);
            },
          }));
      }
      try {
        const view = render(createElement(Reader));
        const stack = view.getByTestId("stack");
        Object.defineProperty(stack, "clientHeight", { configurable: true, value: 600 });
        Object.defineProperty(stack, "scrollHeight", { configurable: true, value: 3000 });
        stack.getBoundingClientRect = () => rect(0, 600);
        stack.scrollTop = 900;

        // User interacts, releasing the open pin onto `latest` (offsetTop = 900).
        fireEvent.pointerDown(window);
        // Resizing `latest` itself (or a card below it) does not move its offsetTop.
        latestHeight = 800;
        notify();
        expect(stack.scrollTop).toBe(900);

        // An earlier card above `latest` grows by 350px.
        latestOffsetTop = 1250;
        notify();
        expect(stack.scrollTop).toBe(1250);

        // When scrolled to the very top, resizing cards never pushes away from 0.
        stack.scrollTop = 0;
        fireEvent.scroll(stack);
        latestOffsetTop = 1600;
        notify();
        expect(stack.scrollTop).toBe(0);

        view.unmount();
      } finally {
        vi.unstubAllGlobals();
      }
    });

    it("keeps pinning through brief browser scroll clamping and ignores self-scroll events in anchor mode", () => {
      let notify = () => {};
      vi.stubGlobal("ResizeObserver", class {
        constructor(callback: () => void) { notify = callback; }
        observe() {}
        disconnect() {}
      });
      const rect = (top: number, height: number) => ({ top, bottom: top + height, height, left: 0, right: 0, width: 0, x: 0, y: top, toJSON: () => ({}) }) as DOMRect;
      let latestOffsetTop = 900;
      let scrollHeight = 1600;
      function Reader() {
        const reader = useReaderState({ selectedThreadId: "thread-1", detail, displayedMessages: detail.messages, composerOpen: false });
        return createElement("div", { ref: reader.attachMessageStack, "data-testid": "stack" },
          createElement("article", {
            ref: (node: HTMLElement | null) => {
              if (!node) return;
              reader.messageRefs.current.set("older", node);
              Object.defineProperty(node, "offsetTop", { configurable: true, value: 100 });
              node.getBoundingClientRect = () => rect(100 - (node.parentElement?.scrollTop ?? 0), 200);
            },
          }),
          createElement("article", {
            ref: (node: HTMLElement | null) => {
              if (!node) return;
              node.scrollIntoView = vi.fn();
              reader.messageRefs.current.set("latest", node);
              reader.latestMessageRef.current = node;
              Object.defineProperty(node, "offsetTop", { configurable: true, get: () => latestOffsetTop });
              node.getBoundingClientRect = () => rect(latestOffsetTop - (node.parentElement?.scrollTop ?? 0), 600);
            },
          }));
      }
      try {
        const view = render(createElement(Reader));
        const stack = view.getByTestId("stack");
        Object.defineProperty(stack, "clientHeight", { configurable: true, value: 600 });
        Object.defineProperty(stack, "scrollHeight", { configurable: true, get: () => scrollHeight });
        stack.getBoundingClientRect = () => rect(0, 600);
        stack.scrollTop = 900;
        notify();
        expect(stack.scrollTop).toBe(900);

        // Brief shrink clamps scrollTop down to maxScrollTop (884); pin must stay active.
        scrollHeight = 1484;
        stack.scrollTop = 884;
        fireEvent.scroll(stack);
        scrollHeight = 2000;
        latestOffsetTop = 1400;
        notify();
        expect(stack.scrollTop).toBe(1400);

        // Release pin, then simulate brief -16px shrink followed by +500px growth
        // whose async self-scroll event arrives AFTER layout already grew.
        fireEvent.pointerDown(window);
        latestOffsetTop = 1384;
        notify();
        expect(stack.scrollTop).toBe(1384);
        latestOffsetTop = 1884;
        fireEvent.scroll(stack);
        notify();
        expect(stack.scrollTop).toBe(1884);

        view.unmount();
      } finally {
        vi.unstubAllGlobals();
      }
    });
  });
});

describe("the message being read", () => {
  const three = [message("first"), message("middle"), message("latest")];
  const threeDetail = { ...detail, messages: three };

  /** Mounts the reader's scroll container and message nodes, with their positions set by `layout`. */
  function mountReader() {
    let reader!: ReturnType<typeof useReaderState>;
    function Reader() {
      reader = useReaderState({ selectedThreadId: "thread-1", detail: threeDetail, displayedMessages: three, composerOpen: false });
      return createElement("div", { ref: reader.attachMessageStack, "data-testid": "stack" },
        three.map((item) => createElement("article", { key: item.id, ref: (node: HTMLElement | null) => { if (node) reader.messageRefs.current.set(item.id, node); } })));
    }
    const view = render(createElement(Reader));
    const stack = view.getByTestId("stack");
    const rect = (top: number, height: number) => ({ top, bottom: top + height, height, left: 0, right: 0, width: 0, x: 0, y: top, toJSON: () => ({}) }) as DOMRect;
    /** Places each message's top relative to the reader, which is 600px tall at the viewport's top. */
    const layout = (tops: Record<string, number>, atBottom = false) => {
      stack.getBoundingClientRect = () => rect(0, 600);
      Object.defineProperty(stack, "clientHeight", { configurable: true, value: 600 });
      Object.defineProperty(stack, "scrollHeight", { configurable: true, value: 3000 });
      Object.defineProperty(stack, "scrollTop", { configurable: true, value: atBottom ? 2400 : 1000 });
      for (const item of three) {
        const top = tops[item.id];
        if (top === undefined) throw new Error(`expected a layout top for ${item.id}`);
        reader.messageRefs.current.get(item.id)!.getBoundingClientRect = () => rect(top, 500);
      }
    };
    const scroll = () => act(() => { fireEvent.scroll(stack); });
    return { current: () => reader, layout, scroll };
  }

  it("follows the message at the reading line as the reader scrolls, without changing the active message", () => {
    vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => { callback(0); return 0; });
    try {
      const reader = mountReader();
      expect(reader.current().readingMessageId).toBe("latest");

      reader.layout({ first: -300, middle: 100, latest: 700 });
      reader.scroll();
      expect(reader.current().readingMessageId).toBe("middle");
      expect(reader.current().activeMessageId).toBe("latest");

      reader.layout({ first: 50, middle: 650, latest: 1250 });
      reader.scroll();
      expect(reader.current().readingMessageId).toBe("first");

      // At the end of the conversation the last message counts, even when short.
      reader.layout({ first: -1900, middle: -1300, latest: 500 }, true);
      reader.scroll();
      expect(reader.current().readingMessageId).toBe("latest");
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("holds a clicked message while any of it is on screen", () => {
    vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => { callback(0); return 0; });
    try {
      const reader = mountReader();
      act(() => reader.current().setReadingMessage("latest", true));

      reader.layout({ first: -300, middle: 100, latest: 550 });
      reader.scroll();
      expect(reader.current().readingMessageId).toBe("latest");

      reader.layout({ first: -200, middle: 0, latest: 700 });
      reader.scroll();
      expect(reader.current().readingMessageId).toBe("middle");
    } finally {
      vi.unstubAllGlobals();
    }
  });
});

describe("returning to where the user stopped reading", () => {
  /** Mounts the reader for `thread-1`, whose messages sit at fixed offsets in the stack, with a controllable ResizeObserver. */
  function mountReader() {
    const resize = { notify: () => {}, disconnected: false, observed: new Set<Element>() };
    vi.stubGlobal("ResizeObserver", class {
      constructor(callback: () => void) {
        resize.disconnected = false;
        resize.notify = () => { if (!resize.disconnected) callback(); };
      }
      observe(node: Element) { resize.observed.add(node); }
      disconnect() { resize.disconnected = true; resize.observed.clear(); }
    });
    vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => { callback(0); return 0; });
    const scrollIntoView = vi.fn();
    const olderScrollIntoView = vi.fn();
    let reader!: ReturnType<typeof useReaderState>;
    function Reader({ selectedThreadId, visible = true }: { selectedThreadId: string | null; visible?: boolean }) {
      const open = selectedThreadId === "thread-1";
      reader = useReaderState({ selectedThreadId, detail: open ? detail : null, displayedMessages: open ? detail.messages : [], composerOpen: false });
      if (!visible) return null;
      return createElement("div", {
        "data-testid": "stack",
        ref: (node: HTMLDivElement | null) => {
          reader.attachMessageStack(node);
          if (!node) return;
          Object.defineProperty(node, "clientHeight", { configurable: true, value: 600 });
          Object.defineProperty(node, "scrollHeight", { configurable: true, value: 4300 });
        },
      }, open ? detail.messages.map((item, index) => createElement("article", {
          key: item.id,
          ref: (node: HTMLElement | null) => {
            if (!node) return;
            reader.messageRefs.current.set(item.id, node);
            Object.defineProperty(node, "offsetTop", { configurable: true, value: index * 300 });
            node.scrollIntoView = olderScrollIntoView;
            if (item.id === "latest") {
              node.scrollIntoView = scrollIntoView;
              reader.latestMessageRef.current = node;
            }
          },
        })) : null);
    }
    const view = render(createElement(Reader, { selectedThreadId: "thread-1" }));
    const stack = view.getByTestId("stack");
    const rect = (top: number, height: number) => ({ top, bottom: top + height, height, left: 0, right: 0, width: 0, x: 0, y: top, toJSON: () => ({}) }) as DOMRect;
    /**
     * Lays the 600px reader out scrolled to `scrollTop` over a 300px older
     * message and a 4000px latest one, and fires the scroll. `moveStack: false`
     * leaves the stack's own offset where the pin put it.
     */
    const scrollTo = (scrollTop: number, { moveStack = true } = {}) => {
      stack.getBoundingClientRect = () => rect(0, 600);
      if (moveStack) stack.scrollTop = scrollTop;
      reader.messageRefs.current.get("older")!.getBoundingClientRect = () => rect(-scrollTop, 300);
      reader.messageRefs.current.get("latest")!.getBoundingClientRect = () => rect(300 - scrollTop, 4000);
      act(() => { fireEvent.scroll(stack); });
    };
    return {
      stack,
      resize,
      scrollIntoView,
      olderScrollIntoView,
      scrollTo,
      current: () => reader,
      select: (selectedThreadId: string | null) => view.rerender(createElement(Reader, { selectedThreadId })),
      show: (visible: boolean) => view.rerender(createElement(Reader, { selectedThreadId: "thread-1", visible })),
      stackNow: () => view.getByTestId("stack"),
    };
  }

  const saved = (anchor: { messageId: string; offset: number }, latestMessageId = "latest") => {
    localStorage.setItem(READING_POSITIONS_KEY, JSON.stringify([{ threadId: "thread-1", latestMessageId, anchor, savedAt: Date.now() }]));
  };

  it("saves the user's place when they leave the conversation", () => {
    try {
      const reader = mountReader();
      fireEvent.wheel(window);
      reader.scrollTo(2100);
      reader.select("thread-2");
      expect(readReadingPositions()).toEqual([expect.objectContaining({
        threadId: "thread-1",
        latestMessageId: "latest",
        anchor: { messageId: "latest", offset: 1800 },
      })]);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("restores a remounted reader and keeps tracking its position with the same conversation loaded", () => {
    try {
      const reader = mountReader();
      fireEvent.wheel(window);
      reader.scrollTo(2100);
      reader.show(false);
      expect(reader.resize.disconnected).toBe(true);
      reader.show(true);
      const restored = reader.stackNow();
      expect(restored).not.toBe(reader.stack);
      expect(restored.scrollTop).toBe(2100);
      restored.scrollTop = 400;
      reader.resize.notify();
      expect(restored.scrollTop).toBe(2100);

      // Input and scroll listeners must follow the replacement host too.
      fireEvent.wheel(window);
      const rect = (top: number, bottom: number) => ({ top, bottom }) as DOMRect;
      restored.getBoundingClientRect = () => rect(0, 600);
      reader.current().messageRefs.current.get("older")!.getBoundingClientRect = () => rect(-2700, -2400);
      reader.current().messageRefs.current.get("latest")!.getBoundingClientRect = () => rect(-2400, 1600);
      restored.scrollTop = 2700;
      act(() => { fireEvent.scroll(restored); });
      reader.show(false);
      reader.show(true);
      expect(reader.stackNow().scrollTop).toBe(2700);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("does not save the place it is holding while the email sizes, only one the user scrolls to", () => {
    try {
      const reader = mountReader();
      reader.resize.notify();
      reader.scrollTo(2100, { moveStack: false });
      expect(reader.resize.disconnected).toBe(false);
      reader.select("thread-2");
      expect(readReadingPositions()).toEqual([]);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("forgets the place once the user finishes the email or goes back near the top", () => {
    try {
      saved({ messageId: "latest", offset: 1800 });
      const reader = mountReader();
      fireEvent.wheel(window);
      reader.scrollTo(3700);
      reader.select("thread-2");
      expect(readReadingPositions()).toEqual([]);

      saved({ messageId: "latest", offset: 1800 });
      reader.select("thread-1");
      fireEvent.wheel(window);
      reader.scrollTo(500);
      reader.select(null);
      expect(readReadingPositions()).toEqual([]);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("reopens at the saved place and holds it while the email sizes", () => {
    try {
      saved({ messageId: "latest", offset: 1800 });
      const reader = mountReader();
      expect(reader.scrollIntoView).not.toHaveBeenCalled();
      expect(reader.stack.scrollTop).toBe(2100);
      reader.stack.scrollTop = 400;
      reader.resize.notify();
      expect(reader.stack.scrollTop).toBe(2100);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("keeps restored focus when another expanded email has a saved offset and grows later", () => {
    try {
      saved({ messageId: "older", offset: 120 });
      saveReaderPresentation({ threadId: "thread-1", latestMessageId: "latest", activeMessageId: "latest",
        expanded: [["older", true], ["latest", true]] });
      const reader = mountReader();
      expect(reader.scrollIntoView).toHaveBeenCalledWith({ block: "start" });
      const nodes = reader.current().messageRefs.current;
      expect(reader.resize.observed.has(nodes.get("older")!)).toBe(true);
      Object.defineProperty(nodes.get("latest")!, "offsetTop", { value: 3600 });
      reader.resize.notify();
      expect(reader.stack.scrollTop).toBe(3600);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("does not reopen a collapsed first message from a scroll anchor while the last message is focused", () => {
    try {
      saved({ messageId: "older", offset: 0 });
      localStorage.setItem(READER_PRESENTATION_KEY, JSON.stringify([{
        threadId: "thread-1", latestMessageId: "latest", activeMessageId: "latest",
        expanded: [["older", false], ["latest", true]],
      }]));
      const reader = mountReader();
      expect(reader.current().messageExpansionOverrides.get("older")).toBe(false);
      expect(reader.current().activeMessageId).toBe("latest");
      expect(reader.scrollIntoView).toHaveBeenCalledWith({ block: "start" });
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("scrolls to the restored focused message even without a saved scroll position", () => {
    try {
      saveReaderPresentation({ threadId: "thread-1", latestMessageId: "latest", activeMessageId: "older",
        expanded: [["older", true], ["latest", false]] });
      const reader = mountReader();
      expect(reader.current().activeMessageId).toBe("older");
      expect(reader.olderScrollIntoView).toHaveBeenCalledWith({ block: "start" });
      expect(reader.scrollIntoView).not.toHaveBeenCalled();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("opens an earlier message the user was reading", () => {
    try {
      saved({ messageId: "older", offset: 120 });
      const reader = mountReader();
      expect(reader.current().messageExpansionOverrides.get("older")).toBe(true);
      expect(reader.stack.scrollTop).toBe(120);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it.each([
    { reason: "a newer message arrived", latestMessageId: "previous", age: 0 },
    { reason: "the place expired", latestMessageId: "latest", age: READING_POSITION_MAX_AGE_MS },
  ])("opens at the latest message when $reason", ({ latestMessageId, age }) => {
    try {
      localStorage.setItem(READING_POSITIONS_KEY, JSON.stringify([{
        threadId: "thread-1", latestMessageId, anchor: { messageId: "latest", offset: 1800 }, savedAt: Date.now() - age,
      }]));
      const reader = mountReader();
      expect(reader.scrollIntoView).toHaveBeenCalledWith({ block: "start" });
      expect(reader.stack.scrollTop).toBe(0);
    } finally {
      vi.unstubAllGlobals();
    }
  });
});
