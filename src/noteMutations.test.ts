import { act, cleanup, renderHook } from "@testing-library/react";
import { listen } from "@tauri-apps/api/event";
import { afterEach, expect, it, vi } from "vitest";
import { affectsNote, notesChanged, useNoteChanges } from "./noteMutations";

vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn() }));
const original = Object.getOwnPropertyDescriptor(window, "__TAURI_INTERNALS__");
afterEach(() => {
  cleanup();
  vi.clearAllMocks();
  if (original) Object.defineProperty(window, "__TAURI_INTERNALS__", original);
  else Reflect.deleteProperty(window, "__TAURI_INTERNALS__");
});

it("shares one native listener and delivers only workspace note data changes", async () => {
  Object.defineProperty(window, "__TAURI_INTERNALS__", { configurable: true, value: {} });
  const stop = vi.fn(), first = vi.fn(), second = vi.fn();
  vi.mocked(listen).mockResolvedValue(stop);
  const view = renderHook(() => {
    useNoteChanges((change) => { if (affectsNote(change, "one")) first(); });
    useNoteChanges((change) => { if (affectsNote(change, "two")) second(); });
  });
  await act(async () => {});
  expect(listen).toHaveBeenCalledExactlyOnceWith("workspace-data-changed", expect.any(Function));
  const firstCall = vi.mocked(listen).mock.calls[0];
  if (!firstCall) throw new Error("expected listen to be called");
  const notify = firstCall[1];
  if (!notify) throw new Error("expected a listen handler");
  await act(async () => {
    notify({ event: "workspace-data-changed", id: 1, payload: { kind: "notes", noteIds: [] } });
    notify({ event: "workspace-data-changed", id: 1, payload: { kind: "tasks" } });
  });
  expect(first).not.toHaveBeenCalled();
  expect(second).not.toHaveBeenCalled();
  await act(async () => {
    notify({ event: "workspace-data-changed", id: 1, payload: { kind: "notes", noteIds: ["one"] } });
    await notesChanged("two");
  });
  expect(first).toHaveBeenCalledOnce();
  expect(second).toHaveBeenCalledOnce();
  await act(async () => {
    notify({ event: "workspace-data-changed", id: 1, payload: { kind: "notes" } });
  });
  expect(first).toHaveBeenCalledTimes(2);
  expect(second).toHaveBeenCalledTimes(2);
  view.unmount();
  expect(stop).toHaveBeenCalledOnce();
});

it("removes a native listener that finishes registering after unmount", async () => {
  Object.defineProperty(window, "__TAURI_INTERNALS__", { configurable: true, value: {} });
  let ready!: (stop: () => void) => void;
  vi.mocked(listen).mockReturnValue(new Promise((resolve) => { ready = resolve; }));
  const { unmount } = renderHook(() => useNoteChanges(vi.fn()));
  unmount();
  const stop = vi.fn();
  await act(async () => { ready(stop); });
  expect(stop).toHaveBeenCalledOnce();
});
