import { useLayoutEffect, useRef } from "react";
import { onBeforeExit } from "./beforeExit";
import { noteScrollPositionFor, readNoteScrollPositions, saveNoteScrollPosition } from "./noteScrollPositions";

/** Input that means the user is moving through the note themselves. */
const RELEASE_EVENTS = ["wheel", "touchmove", "pointerdown", "keydown"] as const;

/**
 * Restores and saves a note's scroll position across view switches, note
 * switches, and reloads. `NoteEditor` remounts its ProseMirror surface a tick
 * after `value` updates and attached images load asynchronously, so a restored
 * offset is held across resizes and DOM mutations until the user interacts or
 * scrolls away.
 */
export function useNoteScrollPosition({
  pane,
  noteKey,
  ready,
  suppressRestore = false,
}: {
  pane: HTMLElement | null;
  noteKey: string;
  ready: boolean;
  suppressRestore?: boolean;
}): void {
  const scrollPlaceRef = useRef<{ noteKey: string; scrollTop: number } | null>(null);
  const suppressRestoreRef = useRef(suppressRestore);
  suppressRestoreRef.current = suppressRestore;
  const releasePinRef = useRef<(() => void) | null>(null);

  useLayoutEffect(() => {
    if (suppressRestore) releasePinRef.current?.();
  }, [suppressRestore]);

  useLayoutEffect(() => {
    if (!pane || !ready) return;

    let pinning = false;
    let pinnedScrollTop = 0;
    let ignoreScrollTop: number | null = null;
    let observer: ResizeObserver | null = null;
    let mutations: MutationObserver | null = null;

    const savePlace = () => {
      if (scrollPlaceRef.current?.noteKey !== noteKey) return;
      saveNoteScrollPosition(scrollPlaceRef.current.noteKey, scrollPlaceRef.current.scrollTop);
      scrollPlaceRef.current = null;
    };

    const onReleaseEvent = () => releasePin();

    const releasePin = () => {
      if (!pinning) return;
      pinning = false;
      observer?.disconnect();
      observer = null;
      mutations?.disconnect();
      mutations = null;
      for (const type of RELEASE_EVENTS) window.removeEventListener(type, onReleaseEvent, true);
      if (releasePinRef.current === releasePin) releasePinRef.current = null;
    };

    if (!suppressRestoreRef.current) {
      const saved = noteScrollPositionFor(readNoteScrollPositions(), noteKey, Date.now());
      if (saved !== null) {
        pinning = true;
        releasePinRef.current = releasePin;
        const applyPin = () => {
          if (!pinning) return;
          pane.scrollTop = saved;
          pinnedScrollTop = pane.scrollTop;
        };
        applyPin();

        const observed = new Set<Element>();
        const observeContent = () => {
          if (!observer) return;
          const observe = (element: Element) => {
            if (observed.has(element)) return;
            observed.add(element);
            observer?.observe(element);
          };
          observe(pane);
          for (const child of pane.children) observe(child);
          for (const descendant of pane.querySelectorAll(".note-editor-surface, .ProseMirror")) {
            observe(descendant);
          }
        };

        if (typeof ResizeObserver !== "undefined") {
          observer = new ResizeObserver(applyPin);
          observeContent();
        }
        if (typeof MutationObserver !== "undefined") {
          mutations = new MutationObserver(() => {
            observeContent();
            applyPin();
          });
          mutations.observe(pane, { childList: true, subtree: true });
        }
        for (const type of RELEASE_EVENTS) {
          window.addEventListener(type, onReleaseEvent, { capture: true, passive: true });
        }
      } else if (pane.scrollTop !== 0) {
        pane.scrollTop = 0;
        ignoreScrollTop = 0;
      }
    }

    const onScroll = () => {
      const maxScrollTop = Math.max(0, pane.scrollHeight - pane.clientHeight);
      if (pinning) {
        if (pane.scrollHeight > 0 && pinnedScrollTop > maxScrollTop && Math.abs(pane.scrollTop - maxScrollTop) <= 1) {
          pinnedScrollTop = pane.scrollTop;
          return;
        }
        if (Math.abs(pane.scrollTop - pinnedScrollTop) <= 1) return;
        releasePin();
      }
      if (ignoreScrollTop !== null && Math.abs(pane.scrollTop - ignoreScrollTop) <= 1) {
        ignoreScrollTop = null;
        return;
      }
      ignoreScrollTop = null;
      scrollPlaceRef.current = { noteKey, scrollTop: pane.scrollTop };
    };

    pane.addEventListener("scroll", onScroll, { passive: true });
    window.addEventListener("pagehide", savePlace);
    const stopBeforeExit = onBeforeExit(async () => { savePlace(); });

    return () => {
      releasePin();
      pane.removeEventListener("scroll", onScroll);
      window.removeEventListener("pagehide", savePlace);
      stopBeforeExit();
      savePlace();
      scrollPlaceRef.current = null;
    };
  }, [pane, noteKey, ready]);
}
