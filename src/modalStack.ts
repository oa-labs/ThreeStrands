import { useSyncExternalStore } from "react";

const modals = new Map<HTMLElement, string>();
const listeners = new Set<() => void>();

function subscribe(listener: () => void) {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

function topModal() {
  // Shared modals portal to the body and stack in document order.
  let top: HTMLElement | undefined;
  for (const backdrop of modals.keys()) {
    if (!top || top.compareDocumentPosition(backdrop) & Node.DOCUMENT_POSITION_FOLLOWING) {
      top = backdrop;
    }
  }
  return top ? modals.get(top) : undefined;
}

export function registerModal(backdrop: HTMLElement, id: string) {
  modals.set(backdrop, id);
  listeners.forEach((listener) => listener());
  return () => {
    modals.delete(backdrop);
    listeners.forEach((listener) => listener());
  };
}

export function useTopModal() {
  return useSyncExternalStore(subscribe, topModal);
}
