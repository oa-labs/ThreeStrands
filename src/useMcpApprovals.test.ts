import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { McpApprovalRequest } from "./mcpSettings";
import { useMcpApprovals } from "./useMcpApprovals";
import { installTauriInternals } from "./test/tauriInternals";

const listenMock = vi.hoisted(() => vi.fn());
const listPendingMock = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/event", () => ({ listen: listenMock }));
vi.mock("./mcpSettings", () => ({
  MCP_APPROVAL_REQUESTED_EVENT: "mcp-approval-requested",
  mcpListPendingApprovals: listPendingMock,
  mcpResolveApproval: vi.fn(),
}));

const approval: McpApprovalRequest = {
  id: "approval-1", kind: "send", clientName: "Client", clientVersion: "1.0",
  sessionId: "session-1", toolName: null, title: "Send", description: "details",
  createdAt: "2026-01-01T00:00:00Z", metadata: null,
};

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((done) => { resolve = done; });
  return { promise, resolve };
}

describe("useMcpApprovals", () => {
  let emit: (payload: unknown) => void;
  const unlisten = vi.fn();

  beforeEach(() => {
    emit = () => {};
    installTauriInternals();
    listenMock.mockImplementation(async (_event: string, handler: (event: { payload: unknown }) => void) => {
      emit = (payload) => handler({ payload });
      return unlisten;
    });
    listPendingMock.mockResolvedValue([]);
  });

  afterEach(() => {
    cleanup();
    Reflect.deleteProperty(window, "__TAURI_INTERNALS__");
    vi.restoreAllMocks();
    listenMock.mockReset();
    listPendingMock.mockReset();
    unlisten.mockReset();
  });

  it("drains pending approvals once the listener is live and merges later events", async () => {
    listPendingMock.mockResolvedValue([approval]);
    const { result } = renderHook(() => useMcpApprovals());

    await waitFor(() => expect(result.current.pending).toEqual([approval]));
    expect(listPendingMock).toHaveBeenCalledTimes(1);

    act(() => emit(null));
    act(() => emit({ id: 42 }));
    expect(result.current.pending).toEqual([approval]);
  });

  it("reports a rejected listener without draining or an unhandled rejection on unmount", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    const reason = new Error("listen failed");
    listenMock.mockRejectedValue(reason);
    const { result, unmount } = renderHook(() => useMcpApprovals());

    await waitFor(() => expect(warn).toHaveBeenCalledWith("MCP approval listener failed:", reason));
    expect(listPendingMock).not.toHaveBeenCalled();
    expect(result.current.pending).toEqual([]);
    expect(() => unmount()).not.toThrow();
  });

  it("reports a failed drain under the MCP approval drain label", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    const reason = new Error("drain failed");
    listPendingMock.mockRejectedValue(reason);
    renderHook(() => useMcpApprovals());

    await waitFor(() => expect(warn).toHaveBeenCalledWith("MCP approval drain failed:", reason));
  });

  it("does not drain after unmounting before the listener resolves, and unlistens without leaking", async () => {
    const subscription = deferred<() => void>();
    listenMock.mockReturnValue(subscription.promise);
    const { unmount } = renderHook(() => useMcpApprovals());
    unmount();
    await act(async () => { subscription.resolve(unlisten); await subscription.promise; });

    expect(listPendingMock).not.toHaveBeenCalled();
    expect(unlisten).toHaveBeenCalledTimes(1);
  });
});
