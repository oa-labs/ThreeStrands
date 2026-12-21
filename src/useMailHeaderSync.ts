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
const CONTEXT_EXPANDED_SELECTOR = ":scope > .context-section, :scope > .assistant-context-section";

function isContextExpandedSection(element: HTMLElement): boolean {
  return element.classList.contains("context-section") || element.classList.contains("assistant-context-section");
}

function isVisibleHeader(element: HTMLElement): boolean {
  if (getComputedStyle(element).display === "none") return false;
  const parent = element.parentElement;
  if (parent) {
    const parentStyle = getComputedStyle(parent);
    if (parentStyle.display === "none" || parentStyle.visibility === "hidden") return false;
  }
  return true;
}

function measureHeaderContent(header: HTMLElement): {
  naturalHeight: number;
  contentBottom: number;
  hasTopContent: boolean;
  horizonBorder: number;
  rowGap: number;
  paddingTop: number;
} {
  const style = getComputedStyle(header);
  const borderTop = parseFloat(style.borderTopWidth) || 0;
  const borderBottom = parseFloat(style.borderBottomWidth) || 0;
  const paddingTop = parseFloat(style.paddingTop) || CONTEXT_TOP_PADDING;
  const rowGap = parseFloat(style.rowGap) || CONTEXT_ROW_GAP;

  if (
    header.classList.contains("reader-header-empty") ||
    header.classList.contains("context-panel-sky-cap") ||
    header.classList.contains("side-panel-strip-header")
  ) {
    return {
      naturalHeight: MIN_HEADER_HEIGHT,
      contentBottom: 0,
      hasTopContent: false,
      horizonBorder: borderBottom,
      rowGap: CONTEXT_ROW_GAP,
      paddingTop: CONTEXT_TOP_PADDING,
    };
  }

  const isContextAiRow = header.classList.contains("context-ai-row");
  const headerRect = header.getBoundingClientRect();
  const useRects = headerRect.height > 0;
  let contentBottom = 0;
  let hasTopContent = false;
  for (const child of Array.from(header.children)) {
    if (!(child instanceof HTMLElement)) continue;
    if (child.classList.contains("today-backdrop")) continue;
    if (isContextAiRow && isContextExpandedSection(child)) continue;
    const childRect = useRects ? child.getBoundingClientRect() : null;
    const marginBottom = parseFloat(getComputedStyle(child).marginBottom) || 0;
    const bottom = childRect && childRect.height > 0
      ? childRect.bottom - headerRect.top + marginBottom
      : borderTop + child.offsetTop + child.offsetHeight + marginBottom;
    if (bottom > contentBottom) contentBottom = bottom;
    if ((childRect ? childRect.height > 0 : child.offsetHeight > 0) || child.children.length > 0) {
      hasTopContent = true;
    }
  }

  const firstSection = isContextAiRow ? header.querySelector<HTMLElement>(CONTEXT_EXPANDED_SELECTOR) : null;
  const bottomPad = isContextAiRow
    ? (firstSection ? SKY_BOTTOM_PADDING : parseFloat(style.paddingBottom) || SKY_BOTTOM_PADDING)
    : parseFloat(style.paddingBottom) || 0;
  const horizonBorder = firstSection
    ? (parseFloat(getComputedStyle(firstSection).borderTopWidth) || borderBottom)
    : borderBottom;
  const naturalHeight = hasTopContent ? contentBottom + bottomPad + horizonBorder : MIN_HEADER_HEIGHT;
  return { naturalHeight, contentBottom, hasTopContent, horizonBorder, rowGap, paddingTop };
}

/**
 * Synchronizes the three Mail column header heights onto `--mail-header-height`
 * on the app shell whenever Mail is in view, with or without the Header
 * Backdrop, and caps the context panel's `.context-ai-row` sky strip to that
 * exact horizon height so expanded Brief or Availability cards stay below the
 * sky. The backdrop is paint only: it must not change any header's size.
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
        for (const element of shell.querySelectorAll<HTMLElement>(selector)) {
          if (isVisibleHeader(element)) {
            headers.push(element);
            break;
          }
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
      let contextMeasure: {
        element: HTMLElement;
        contentBottom: number;
        hasTopContent: boolean;
        hasSection: boolean;
        horizonBorder: number;
        rowGap: number;
        paddingTop: number;
      } | null = null;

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
            hasSection: Boolean(header.querySelector(CONTEXT_EXPANDED_SELECTOR)),
            horizonBorder: measured.horizonBorder,
            rowGap: measured.rowGap,
            paddingTop: measured.paddingTop,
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
        const skyHeight = Math.max(0, synced - contextMeasure.horizonBorder);
        const gap = contextMeasure.hasTopContent
          ? Math.max(0, skyHeight - contextMeasure.contentBottom - contextMeasure.rowGap)
          : Math.max(0, skyHeight - contextMeasure.paddingTop);
        const formattedGap = `${Number(gap.toFixed(2))}px`;
        contextMeasure.element.style.setProperty("--context-sky-height", `${skyHeight}px`);
        contextMeasure.element.style.setProperty("--context-sky-gap", formattedGap);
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
        for (const header of shell.querySelectorAll<HTMLElement>(selector)) {
          const isContextAiRow = header.classList.contains("context-ai-row");
          for (const child of Array.from(header.children)) {
            if (!(child instanceof HTMLElement)) continue;
            if (child.classList.contains("today-backdrop")) continue;
            if (isContextAiRow && isContextExpandedSection(child)) continue;
            nextElements.add(child);
          }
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
