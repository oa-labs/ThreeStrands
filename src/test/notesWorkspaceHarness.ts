import { act, screen, within } from "@testing-library/react";
import { installTestShortcuts } from "./commandContext";
import { runWorkspaceCommand } from "../workspaceCommands";

let counter = 0;
export const uniqueTitle = (label: string) => `${label} ${++counter}`;

export function shortcuts(overrides = {}) {
  return installTestShortcuts({ focusedPane: "notes", focusSearch: () => runWorkspaceCommand("notes.search"), ...overrides });
}

export function searchInput() {
  if (!screen.queryByRole("searchbox", { name: "Search Notes" })) act(() => runWorkspaceCommand("notes.search"));
  return screen.getByRole("searchbox", { name: "Search Notes" });
}

export const noteList = () => within(screen.getByRole("list", { name: "Notes" }));

const previousClipboard = Object.getOwnPropertyDescriptor(navigator, "clipboard");
const previousClipboardItem = Object.getOwnPropertyDescriptor(globalThis, "ClipboardItem");

export class FakeClipboardItem {
  constructor(readonly data: Record<string, Blob>) {}
}

export function restoreClipboard() {
  if (previousClipboard) Object.defineProperty(navigator, "clipboard", previousClipboard);
  else Reflect.deleteProperty(navigator, "clipboard");
  if (previousClipboardItem) Object.defineProperty(globalThis, "ClipboardItem", previousClipboardItem);
  else Reflect.deleteProperty(globalThis, "ClipboardItem");
}

export function stubClipboard(write: (items: FakeClipboardItem[]) => Promise<void>, writeText: (text: string) => Promise<void>) {
  Object.defineProperty(globalThis, "ClipboardItem", { configurable: true, value: FakeClipboardItem });
  Object.defineProperty(navigator, "clipboard", { configurable: true, value: { write, writeText } });
}
