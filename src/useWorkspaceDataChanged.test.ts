import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { installTauriInternals } from "./test/tauriInternals";
import { WORKSPACE_DATA_CHANGED_EVENT } from "./mcpSettings";
import { useWorkspaceDataChanged } from "./useWorkspaceDataChanged";

const listenMock = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/event", () => ({ listen: listenMock }));

describe("useWorkspaceDataChanged", () => {
  let emit: (event: string, payload: unknown) => void;

  beforeEach(() => {
    emit = () => {};
    installTauriInternals();
    listenMock.mockImplementation(async (event: string, handler: (e: { payload: unknown }) => void) => {
      if (event === WORKSPACE_DATA_CHANGED_EVENT) {
        emit = (_event: string, payload: unknown) => handler({ payload });
      }
      return vi.fn();
    });
  });

  afterEach(() => {
    cleanup();
    Reflect.deleteProperty(window, "__TAURI_INTERNALS__");
    listenMock.mockReset();
  });

  it("calls back for its kind and ignores the other", async () => {
    const onChange = vi.fn();
    renderHook(() => useWorkspaceDataChanged("tasks", onChange));
    await act(async () => Promise.resolve());
    act(() => emit(WORKSPACE_DATA_CHANGED_EVENT, { kind: "tasks" }));
    expect(onChange).toHaveBeenCalledTimes(1);
    act(() => emit(WORKSPACE_DATA_CHANGED_EVENT, { kind: "notes" }));
    expect(onChange).toHaveBeenCalledTimes(1);
  });

  it("does nothing outside Tauri", () => {
    Reflect.deleteProperty(window, "__TAURI_INTERNALS__");
    const onChange = vi.fn();
    renderHook(() => useWorkspaceDataChanged("notes", onChange));
    expect(listenMock).not.toHaveBeenCalled();
    expect(onChange).not.toHaveBeenCalled();
  });
});
