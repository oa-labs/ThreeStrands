import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import type { Message, ThreadDetail } from "./domain";
import { messageAtReadingLine } from "./readingMessage";
import { readingPositionFor, readReadingPositions, saveReadingPlace, type ReadingPlace } from "./readingPositions";
import { readReaderPresentation, saveReaderPresentation, type ReaderPresentation } from "./readerPresentation";
import { captureReaderAnchor } from "./returnNavigation";

/** Input that means the reader is moving through the conversation themselves. */
const RELEASE_EVENTS = ["wheel", "touchmove", "pointerdown", "keydown"] as const;

/** Layout position in the document, ignoring scroll and transforms such as a card's entrance animation. */
function layoutTop(node: HTMLElement) {
  let top = 0;
  for (let current: HTMLElement | null = node; current; current = current.offsetParent as HTMLElement | null) top += current.offsetTop;
  return top;
}

type ViewportAnchor = { node: HTMLElement; top: number };

/** Picks a card whose top stays anchored when cards above it resize after the open pin is released. */
function captureViewportAnchor(
  stack: HTMLElement,
  cards: Iterable<HTMLElement>,
  activeNode: HTMLElement | null,
): ViewportAnchor | null {
  if (stack.clientHeight <= 0) return null;
  const stackTop = stack.getBoundingClientRect().top;
  const stackBottom = stackTop + stack.clientHeight;
  const stackLayoutTop = layoutTop(stack);
  let firstCard: HTMLElement | null = null;
  let firstVisibleTop: { node: HTMLElement; rectTop: number } | null = null;
  let spanningTop: { node: HTMLElement; rectTop: number } | null = null;
  for (const card of cards) {
    if (!firstCard) firstCard = card;
    const rect = card.getBoundingClientRect();
    if (rect.top >= stackTop - 1 && rect.top < stackBottom) {
      if (!firstVisibleTop || rect.top < firstVisibleTop.rectTop) {
        firstVisibleTop = { node: card, rectTop: rect.top };
      }
    } else if (rect.top < stackTop && rect.bottom > stackTop) {
      if (!spanningTop || rect.top > spanningTop.rectTop) {
        spanningTop = { node: card, rectTop: rect.top };
      }
    }
  }
  if (stack.scrollTop <= 1) {
    return firstCard ? { node: firstCard, top: layoutTop(firstCard) - stackLayoutTop } : null;
  }
  if (activeNode?.isConnected) {
    const activeRect = activeNode.getBoundingClientRect();
    if (activeRect.top >= stackTop - 1 && activeRect.top < stackBottom) {
      return { node: activeNode, top: layoutTop(activeNode) - stackLayoutTop };
    }
  }
  const chosen = firstVisibleTop?.node ?? spanningTop?.node ?? null;
  return chosen ? { node: chosen, top: layoutTop(chosen) - stackLayoutTop } : null;
}

/**
 * Owns state that belongs to the conversation reader rather than the mailbox
 * or application shell. Expansion is intentionally keyed by message id so
 * unread mutations cannot unexpectedly collapse cards while they are open.
 */
export function useReaderState({
  selectedThreadId,
  detail,
  displayedMessages,
  composerOpen,
}: {
  selectedThreadId: string | null;
  detail: ThreadDetail | null;
  displayedMessages: Message[];
  composerOpen: boolean;
}) {
  const [messageExpansionOverrides, setMessageExpansionOverrides] = useState<Map<string, boolean>>(new Map());
  const [expandedQuoteMessageIds, setExpandedQuoteMessageIds] = useState<Set<string>>(() => new Set());
  const [restoredThreadId, setRestoredThreadId] = useState<string | null>(null);
  const presentationOnOpenRef = useRef<ReaderPresentation | undefined>(undefined);
  const initializedThreadRef = useRef<string | null>(null);
  const latestMessageRef = useRef<HTMLElement | null>(null);
  const messageStackRef = useRef<HTMLDivElement>(null);
  // Workspaces unmount the reader while this hook stays alive. Track the DOM
  // host as well as the conversation so a returning reader reconnects and
  // restores its place while its email bodies size again.
  const [messageStackNode, setMessageStackNode] = useState<HTMLDivElement | null>(null);
  const attachMessageStack = useCallback((node: HTMLDivElement | null) => {
    messageStackRef.current = node;
    setMessageStackNode(node);
  }, []);
  const messageRefs = useRef<Map<string, HTMLElement>>(new Map());
  const activeMessageIdRef = useRef<string | null>(null);
  const pendingMessageToggleFocusRef = useRef<string | null>(null);
  const [activeMessageId, setActiveMessageId] = useState<string | null>(null);
  // The message being read, for the context panel. It follows a message the
  // reader clicks or moves to, and otherwise whichever message is at the
  // reading line as the reader scrolls. A clicked message holds while any of
  // it is on screen, so scrolling a little does not move the panel away.
  const readingMessageIdRef = useRef<string | null>(null);
  const [readingMessageId, setReadingMessageIdState] = useState<string | null>(null);
  const pinnedReadingRef = useRef<string | null>(null);
  const setReadingMessage = useCallback((messageId: string | null, pinned = false) => {
    pinnedReadingRef.current = pinned ? messageId : null;
    if (readingMessageIdRef.current === messageId) return;
    readingMessageIdRef.current = messageId;
    setReadingMessageIdState(messageId);
  }, []);
  const lastAutoScrollRef = useRef<{ threadId: string; messageId: string; stack: HTMLElement | null } | null>(null);
  // Where the reader last settled in the open conversation, saved on leaving
  // it. Not updated while the reader is pinned to a place it was opened at,
  // since the body is still sizing and that scroll position is not the user's.
  const readingPlaceRef = useRef<ReadingPlace | null>(null);
  const pinningRef = useRef(false);

  // Message nodes register and unregister themselves, so they are not cleared
  // here: a conversation that opens with its detail already loaded has
  // registered its messages before this runs.
  useEffect(() => {
    initializedThreadRef.current = null;
    setRestoredThreadId(null);
    setMessageExpansionOverrides(new Map());
    setExpandedQuoteMessageIds(new Set());
    activeMessageIdRef.current = null;
    pendingMessageToggleFocusRef.current = null;
    setActiveMessageId(null);
    setReadingMessage(null);
    lastAutoScrollRef.current = null;
  }, [selectedThreadId, setReadingMessage]);

  useEffect(() => {
    if (!detail || detail.thread.id !== selectedThreadId) return;
    const opening = initializedThreadRef.current !== detail.thread.id;
    const saved = opening ? readReaderPresentation(detail.thread.id) : undefined;
    if (opening) {
      presentationOnOpenRef.current = saved;
      setExpandedQuoteMessageIds(new Set(saved?.expandedQuoteMessageIds));
    }
    initializedThreadRef.current = detail.thread.id;
    setRestoredThreadId(detail.thread.id);
    setMessageExpansionOverrides((current) => {
      const choices = opening ? new Map(saved?.expanded) : current;
      const next = new Map<string, boolean>();
      for (const [index, message] of detail.messages.entries()) {
        const isLatest = index === detail.messages.length - 1;
        next.set(message.id, choices.get(message.id) ?? (isLatest || message.unread));
      }
      return next;
    });
  }, [detail, selectedThreadId]);

  const displayedMessagesRef = useRef(displayedMessages);
  displayedMessagesRef.current = displayedMessages;
  const latestDisplayedMessageId = displayedMessages.at(-1)?.id;
  const detailThreadId = detail?.thread.id;
  useEffect(() => {
    if (!latestDisplayedMessageId) return;
    const saved = detailThreadId ? readReaderPresentation(detailThreadId) : undefined;
    const active = saved?.latestMessageId === latestDisplayedMessageId
      && displayedMessagesRef.current.some((message) => message.id === saved.activeMessageId)
      ? saved.activeMessageId : latestDisplayedMessageId;
    activeMessageIdRef.current = active;
    setActiveMessageId(active);
    setReadingMessage(active);
  }, [detailThreadId, latestDisplayedMessageId, setReadingMessage]);

  // Save settled state as it changes, so closing the native window does not
  // depend on a final scroll or on the webview delivering pagehide.
  useEffect(() => {
    if (!detailThreadId || restoredThreadId !== detailThreadId || selectedThreadId !== detailThreadId || !latestDisplayedMessageId) return;
    saveReaderPresentation({ threadId: detailThreadId, latestMessageId: latestDisplayedMessageId,
      activeMessageId, expanded: [...messageExpansionOverrides],
      expandedQuoteMessageIds: expandedQuoteMessageIds.size ? [...expandedQuoteMessageIds] : undefined });
  }, [activeMessageId, detailThreadId, expandedQuoteMessageIds, latestDisplayedMessageId, messageExpansionOverrides, restoredThreadId, selectedThreadId]);

  const setQuoteExpanded = useCallback((messageId: string, expanded: boolean) => {
    setExpandedQuoteMessageIds((current) => {
      if (current.has(messageId) === expanded) return current;
      const next = new Set(current);
      if (expanded) next.add(messageId);
      else next.delete(messageId);
      return next;
    });
  }, []);

  useEffect(() => {
    const stack = messageStackNode;
    if (!stack || !detailThreadId) return;
    let frame = 0;
    const update = () => {
      frame = 0;
      const bounds = stack.getBoundingClientRect();
      const atBottom = stack.scrollTop + stack.clientHeight >= stack.scrollHeight - 2;
      const latestMessageId = displayedMessagesRef.current.at(-1)?.id;
      if (!pinningRef.current && latestMessageId) {
        const anchor = captureReaderAnchor(stack, messageRefs.current);
        readingPlaceRef.current = anchor
          ? { threadId: detailThreadId, latestMessageId, anchor, viewportHeight: stack.clientHeight, atBottom }
          : null;
      }
      const pinned = pinnedReadingRef.current ? messageRefs.current.get(pinnedReadingRef.current) : null;
      if (pinned) {
        const rect = pinned.getBoundingClientRect();
        if (rect.bottom > bounds.top && rect.top < bounds.bottom) return;
      }
      const messages = displayedMessagesRef.current.flatMap((message) => {
        const node = messageRefs.current.get(message.id);
        return node ? [{ id: message.id, top: node.getBoundingClientRect().top }] : [];
      });
      const reading = messageAtReadingLine({
        top: bounds.top,
        height: stack.clientHeight,
        atBottom,
      }, messages);
      if (reading) setReadingMessage(reading);
    };
    const onScroll = () => { if (!frame) frame = requestAnimationFrame(update); };
    const savePlace = () => {
      if (readingPlaceRef.current?.threadId === detailThreadId) saveReadingPlace(readingPlaceRef.current);
    };
    stack.addEventListener("scroll", onScroll, { passive: true });
    window.addEventListener("pagehide", savePlace);
    return () => {
      stack.removeEventListener("scroll", onScroll);
      window.removeEventListener("pagehide", savePlace);
      if (frame) cancelAnimationFrame(frame);
      savePlace();
      readingPlaceRef.current = null;
    };
  }, [detailThreadId, messageStackNode, setReadingMessage]);

  useEffect(() => {
    if (!detailThreadId || !latestDisplayedMessageId || composerOpen) return;
    // Read status, summaries, and other metadata replace detail without
    // opening a conversation or adding a message. Leave the reader in place.
    const previous = lastAutoScrollRef.current;
    const stack = messageStackNode;
    if (!stack) return;
    if (previous?.threadId === detailThreadId && previous.messageId === latestDisplayedMessageId && previous.stack === stack) return;
    lastAutoScrollRef.current = { threadId: detailThreadId, messageId: latestDisplayedMessageId, stack };
    // Reopening a conversation goes back to where the user stopped reading,
    // unless that place expired or a newer message arrived since.
    const saved = previous ? readReaderPresentation(detailThreadId) : presentationOnOpenRef.current;
    const anchor = previous?.stack === stack ? null : readingPositionFor(readReadingPositions(), detailThreadId, latestDisplayedMessageId, Date.now());
    // A scroll anchor may be a collapsed row above the email being read.
    // Never expand that row over an explicit remembered collapse choice.
    // A remembered selection takes precedence over a different scroll anchor.
    const focused = saved?.latestMessageId === latestDisplayedMessageId
      && saved.activeMessageId === activeMessageIdRef.current ? saved.activeMessageId : null;
    const resume = anchor && (!focused || focused === anchor.messageId)
      && new Map(saved?.expanded).get(anchor.messageId) !== false ? anchor : null;
    const resumeNode = resume ? messageRefs.current.get(resume.messageId) : undefined;
    let target: HTMLElement | null;
    // How far the stack's top sits past the target message's top.
    let offset: (stack: HTMLElement) => number;
    if (resume && resumeNode && stack) {
      setMessageExpansionOverrides((current) => current.get(resume.messageId) ? current : new Map(current).set(resume.messageId, true));
      target = resumeNode;
      offset = () => resume.offset;
      stack.scrollTop = layoutTop(resumeNode) - layoutTop(stack) + resume.offset;
    } else {
      target = messageRefs.current.get(activeMessageIdRef.current ?? "") ?? latestMessageRef.current;
      target?.scrollIntoView?.({ block: "start" });
      offset = (scroller) => -(parseFloat(getComputedStyle(scroller).scrollPaddingTop) || 0);
    }
    // The email body sizes itself after this first scroll. Until then the card
    // is short, so the stack can only scroll far enough to leave it at the
    // bottom. Keep it in place as it grows, until the reader takes over.
    // Input inside the email's iframe never reaches this window, so a scroll
    // that moves the stack away from where the pin left it also releases it.
    if (!target || !stack || typeof ResizeObserver === "undefined") return;
    const pinned = target;
    pinningRef.current = true;
    let pinnedScrollTop = stack.scrollTop;
    let lastScrollTop = stack.scrollTop;
    let viewportAnchor: ViewportAnchor | null = null;
    const stackCards = () => Array.from(stack.children).filter((child): child is HTMLElement => child instanceof HTMLElement);
    const activeNode = () => messageRefs.current.get(activeMessageIdRef.current ?? "") ?? null;
    // Scroll only the stack: scrollIntoView would also nudge any scrollable
    // ancestor, such as the window, every time a card grows. Keep observing
    // all cards after the open pin releases so earlier messages finishing
    // above the viewport cannot drift the reader backwards in time.
    const observer = new ResizeObserver(() => {
      if (pinningRef.current) {
        stack.scrollTop = layoutTop(pinned) - layoutTop(stack) + offset(stack);
        pinnedScrollTop = stack.scrollTop;
        lastScrollTop = stack.scrollTop;
        return;
      }
      if (viewportAnchor?.node.isConnected) {
        const nextTop = layoutTop(viewportAnchor.node) - layoutTop(stack);
        const delta = nextTop - viewportAnchor.top;
        if (delta !== 0) {
          viewportAnchor.top = nextTop;
          stack.scrollTop += delta;
          lastScrollTop = stack.scrollTop;
        }
      }
    });
    const observed = new Set<Element>();
    const observeCard = (node: Element) => {
      if (observed.has(node)) return;
      observed.add(node);
      observer.observe(node);
    };
    observeCard(pinned);
    for (const child of stack.children) observeCard(child);
    const mutations = typeof MutationObserver === "undefined" ? null : new MutationObserver(() => {
      for (const child of stack.children) observeCard(child);
    });
    mutations?.observe(stack, { childList: true });
    const releasePin = (source: "input" | "scroll") => {
      if (!pinningRef.current) return;
      pinningRef.current = false;
      for (const type of RELEASE_EVENTS) window.removeEventListener(type, onReleaseEvent, true);
      lastScrollTop = stack.scrollTop;
      viewportAnchor = source === "input" && pinned.isConnected
        ? { node: pinned, top: layoutTop(pinned) - layoutTop(stack) }
        : captureViewportAnchor(stack, stackCards(), activeNode());
    };
    const onReleaseEvent = () => releasePin("input");
    const onScroll = () => {
      const maxScrollTop = Math.max(0, stack.scrollHeight - stack.clientHeight);
      if (pinningRef.current) {
        if (stack.scrollHeight > 0 && pinnedScrollTop > maxScrollTop && Math.abs(stack.scrollTop - maxScrollTop) <= 1) {
          pinnedScrollTop = stack.scrollTop;
          lastScrollTop = stack.scrollTop;
          return;
        }
        if (Math.abs(stack.scrollTop - pinnedScrollTop) > 1) releasePin("scroll");
        return;
      }
      if (Math.abs(stack.scrollTop - lastScrollTop) <= 1) return;
      if (stack.scrollHeight > 0 && lastScrollTop > maxScrollTop && Math.abs(stack.scrollTop - maxScrollTop) <= 1) {
        lastScrollTop = stack.scrollTop;
        return;
      }
      lastScrollTop = stack.scrollTop;
      viewportAnchor = captureViewportAnchor(stack, stackCards(), activeNode());
    };
    stack.addEventListener("scroll", onScroll, { passive: true });
    for (const type of RELEASE_EVENTS) window.addEventListener(type, onReleaseEvent, { capture: true, passive: true });
    return () => {
      pinningRef.current = false;
      observer.disconnect();
      mutations?.disconnect();
      stack.removeEventListener("scroll", onScroll);
      for (const type of RELEASE_EVENTS) window.removeEventListener(type, onReleaseEvent, true);
    };
  }, [composerOpen, detailThreadId, latestDisplayedMessageId, messageStackNode]);

  useLayoutEffect(() => {
    // Collapsing tall cards can leave Chrome's scroll offset beyond the new
    // content height. Re-clamp it after layout so the pane cannot go blank.
    const node = messageStackRef.current;
    if (!node) return;
    const maxScrollTop = Math.max(0, node.scrollHeight - node.clientHeight);
    if (node.scrollTop > maxScrollTop) node.scrollTop = maxScrollTop;
  }, [messageExpansionOverrides]);

  useLayoutEffect(() => {
    const messageId = pendingMessageToggleFocusRef.current;
    if (!messageId) return;
    pendingMessageToggleFocusRef.current = null;
    const node = messageRefs.current.get(messageId);
    const toggle = node?.querySelector<HTMLElement>(".message-card-toggle, .message-expanded-toggle");
    toggle?.focus({ preventScroll: true });
  }, [messageExpansionOverrides]);

  return {
    presentationReady: detailThreadId != null && detailThreadId === restoredThreadId,
    messageExpansionOverrides,
    setMessageExpansionOverrides,
    expandedQuoteMessageIds,
    setQuoteExpanded,
    latestMessageRef,
    messageStackRef,
    attachMessageStack,
    messageRefs,
    activeMessageIdRef,
    pendingMessageToggleFocusRef,
    activeMessageId,
    setActiveMessageId,
    readingMessageId,
    readingMessageIdRef,
    setReadingMessage,
    latestDisplayedMessageId,
  };
}
