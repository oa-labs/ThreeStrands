import "@testing-library/jest-dom/vitest";
import { cleanup, configure } from "@testing-library/react";
import { afterEach } from "vitest";
import { clearAvailabilityCache } from "../availabilityCache";
import { clearSchedulingSessions } from "../schedulingSession";

// The full App mounts lazily and does a lot on first render; on a busy CI
// runner its first screen can take longer than Testing Library's 1 s default
// wait. A longer wait only slows tests that are already failing.
configure({ asyncUtilTimeout: 5_000 });

// Use the same explicit cleanup with both runners. Vitest globals are off,
// and the Bun launcher disables Testing Library's automatic cleanup. The app reopens
// the last workspace it showed, so each test starts back in Mail, and reopens
// conversations where they were left, so each test starts at the latest message.
afterEach(() => {
  cleanup();
  // Found times are kept between cards; each test finds its own.
  clearAvailabilityCache();
  // Scheduling sessions last until the app quits; each test starts its own.
  clearSchedulingSessions();
  // The app persists view, selection and layout choices; none may carry into
  // the next test, whatever order the tests run in.
  sessionStorage.clear();
  localStorage.clear();
});

Object.defineProperty(HTMLCanvasElement.prototype, "getContext", {
  configurable: true,
  value: () => null,
});

// jsdom lacks two browser APIs the note editor's menus call unguarded:
// running animations (none here) and media queries (none match).
if (!("getAnimations" in Element.prototype)) {
  Object.defineProperty(Element.prototype, "getAnimations", { configurable: true, writable: true, value: () => [] });
}
if (typeof window.matchMedia !== "function") {
  Object.defineProperty(window, "matchMedia", {
    configurable: true,
    writable: true,
    value: (media: string) => ({ matches: false, media, onchange: null, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {}, dispatchEvent: () => false }),
  });
}
