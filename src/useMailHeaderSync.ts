import { useEffect, type RefObject } from "react";

const MIN_HEADER_HEIGHT = 90;
const SKY_BOTTOM_PADDING = 12;
const CONTEXT_ROW_GAP = 8;
const CONTEXT_TOP_PADDING = 20;

const LEFT_HEADER_SELECTOR = ".thread-column > .thread-header";
const MIDDLE_HEADER_SELECTOR = ".reader > .reader-header, .reader > .outbox-detail > .reader-header";
const RIGHT_HEADER_SELECTOR = [
  ".mail-context-panel > .context-ai-row",
  ".mail-context-panel > .compose-context-header",
  ".mail-context-panel > .context-panel-sky-cap",
  ".calendar-sidebar > .calendar-sidebar-header",
  ".side-panel-strip > .side-panel-strip-header",
].join(", ");

const OBSERVED_CONTAINER_SELECTOR = ".thread-column, .reader, .mail-context-panel, .mail-context-panel > .context-ai-row";

function isVisibleHeader(element: HTMLElement): boolean {
  const parent = element.parentElement;
  if (parent && getComputedStyle(parent).visibility === "hidden") return false;
  return true;
}

function measureHeaderContent(header: HTMLElement): { naturalHeight: number; contentBottom: number; hasTopContent: boolean } {
  if (
    header.classList.contains("reader-header-empty") ||
    header.classList.contains("context-panel-sky-cap") ||
    header.classList.contains("side-panel-strip-header")
  ) {
    return { naturalHeight: MIN_HEADER_HEIGHT, contentBottom: 0, hasTopContent: false };
  }

  const isContextAiRow = header.classList.contains("context-ai-row");
  let contentBottom = 0;
  let hasTopContent = false;
  for (const child of Array.from(header.children)) {
    if (!(child instanceof HTMLElement)) continue;
    if (child.classList.contains("today-backdrop")) continue;
    if (isContextAiRow && child.classList.contains("context-section")) continue;
    const bottom = child.offsetTop + child.offsetHeight;
    if (bottom > contentBottom) contentBottom = bottom;
    if (child.offsetHeight > 0 || child.children.length > 0) hasTopContent = true;
  }

  const style = getComputedStyle(header);
  const bottomPad = isContextAiRow
    ? (header.querySelector(":scope > .context-section") ? SKY_BOTTOM_PADDING : parseFloat(style.paddingBottom) || SKY_BOTTOM_PADDING)
    : parseFloat(style.paddingBottom) || 0;
  const naturalHeight = hasTopContent ? contentBottom + bottomPad : MIN_HEADER_HEIGHT;
  return { naturalHeight, contentBottom, hasTopContent };
}

/**
 * Synchronizes the three Mail column header heights onto `--mail-header-height`
 * on the app shell whenever the Mail Header Backdrop is active, and caps the
 * context panel's `.context-ai-row` sky strip to that exact horizon height so
 * expanded Brief or Availability cards stay below the sky.
 */
export function useMailHeaderSync(shellRef: RefObject<HTMLElement | null>, active: boolean) {
  useEffect(() => {
    const shell = shellRef.current;
    if (!shell || !active) {
      shell?.style.removeProperty("--mail-header-height");
      return;
    }
    if (typeof ResizeObserver === "undefined" || typeof MutationObserver === "undefined") {
      return;
    }

    let lastSynced = "";
    let observedElements = new Set<Element>();
    let observedContainers = new Set<Element>();
    let contextRowWithVars: HTMLElement | null = null;

    const clearContextVars = (row: HTMLElement | null) => {
      if (!row) return;
      row.style.removeProperty("--context-sky-height");
      row.style.removeProperty("--context-sky-gap");
    };

    const sync = () => {
      const headers: HTMLElement[] = [];
      for (const selector of [LEFT_HEADER_SELECTOR, MIDDLE_HEADER_SELECTOR, RIGHT_HEADER_SELECTOR]) {
        const element = shell.querySelector<HTMLElement>(selector);
        if (element && element.querySelector(":scope > .today-backdrop") && isVisibleHeader(element)) {
          headers.push(element);
        }
      }

      if (headers.length === 0) {
        if (lastSynced !== "") {
          shell.style.removeProperty("--mail-header-height");
          lastSynced = "";
        }
        clearContextVars(contextRowWithVars);
        contextRowWithVars = null;
        return;
      }

      let maxNatural = MIN_HEADER_HEIGHT;
      let contextMeasure: { element: HTMLElement; contentBottom: number; hasTopContent: boolean; hasSection: boolean } | null = null;

      for (const header of headers) {
        const measured = measureHeaderContent(header);
        if (measured.naturalHeight > maxNatural) {
          maxNatural = measured.naturalHeight;
        }
        if (header.classList.contains("context-ai-row")) {
          contextMeasure = {
            element: header,
            contentBottom: measured.contentBottom,
            hasTopContent: measured.hasTopContent,
            hasSection: Boolean(header.querySelector(":scope > .context-section")),
          };
        }
      }

      const synced = Math.ceil(maxNatural);
      const nextValue = `${synced}px`;
      if (lastSynced !== nextValue) {
        shell.style.setProperty("--mail-header-height", nextValue);
        lastSynced = nextValue;
      }

      if (contextMeasure && contextMeasure.hasSection) {
        if (contextRowWithVars && contextRowWithVars !== contextMeasure.element) {
          clearContextVars(contextRowWithVars);
        }
        const gap = contextMeasure.hasTopContent
          ? Math.max(0, synced - contextMeasure.contentBottom - CONTEXT_ROW_GAP)
          : Math.max(0, synced - CONTEXT_TOP_PADDING);
        contextMeasure.element.style.setProperty("--context-sky-height", nextValue);
        contextMeasure.element.style.setProperty("--context-sky-gap", `${Math.ceil(gap)}px`);
        contextRowWithVars = contextMeasure.element;
      } else {
        clearContextVars(contextRowWithVars);
        contextRowWithVars = null;
      }
    };

    const resizeObserver = new ResizeObserver(() => {
      sync();
    });

    const refreshObservations = () => {
      const nextElements = new Set<Element>();
      for (const selector of [LEFT_HEADER_SELECTOR, MIDDLE_HEADER_SELECTOR, RIGHT_HEADER_SELECTOR]) {
        const header = shell.querySelector<HTMLElement>(selector);
        if (!header) continue;
        const isContextAiRow = header.classList.contains("context-ai-row");
        for (const child of Array.from(header.children)) {
          if (!(child instanceof HTMLElement)) continue;
          if (child.classList.contains("today-backdrop")) continue;
          if (isContextAiRow && child.classList.contains("context-section")) continue;
          nextElements.add(child);
        }
      }
      for (const element of observedElements) {
        if (!nextElements.has(element)) resizeObserver.unobserve(element);
      }
      for (const element of nextElements) {
        if (!observedElements.has(element)) resizeObserver.observe(element);
      }
      observedElements = nextElements;

      const nextContainers = new Set<Element>([shell]);
      shell.querySelectorAll(OBSERVED_CONTAINER_SELECTOR).forEach((el) => nextContainers.add(el));
      for (const container of nextContainers) {
        if (!observedContainers.has(container)) {
          mutationObserver.observe(container, { childList: true });
        }
      }
      observedContainers = nextContainers;
    };

    const mutationObserver = new MutationObserver(() => {
      refreshObservations();
      sync();
    });

    refreshObservations();
    sync();

    return () => {
      resizeObserver.disconnect();
      mutationObserver.disconnect();
      shell.style.removeProperty("--mail-header-height");
      clearContextVars(contextRowWithVars);
    };
  }, [shellRef, active]);
}
