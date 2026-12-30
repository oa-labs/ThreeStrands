import { act, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { saveAiCatalogPrices, saveAiCustomEndpointId, saveAiCustomEndpoints, saveAiFastModel, saveAiModel, saveAiPrice, saveAiProvider } from "./aiSettings";
import { mailClient } from "./data/client";
import { __resetClientStorageForTest } from "./clientStorage";
import type { InboxAgentsSnapshot } from "./domain";
import { MCP_PROPOSALS_CHANGED_EVENT, type McpProposal } from "./mcpSettings";
import { __resetInboxAgentAiSyncForTest, readCurrentAiRunConfig, useInboxAgents } from "./useInboxAgents";

const invokeMock = vi.hoisted(() => vi.fn());
const listenMock = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke: invokeMock }));
vi.mock("@tauri-apps/api/event", () => ({ listen: listenMock }));

function sampleMcpProposal(overrides: Partial<McpProposal> = {}): McpProposal {
  return {
    id: "mcp-1",
    kind: "send_draft",
    state: "pending",
    accountId: "you@example.com",
    clientName: "Claude Desktop",
    clientVersion: "1.0",
    tokenId: "tok-1",
    tokenLabel: "Headless laptop",
    title: "Send draft: Hello",
    summary: "A staged send",
    reason: null,
    payloadJson: { draftId: "draft-1" },
    resultJson: null,
    error: null,
    createdAt: "2026-12-20T12:00:00Z",
    updatedAt: "2026-12-20T12:00:00Z",
    expiresAt: "2026-12-27T12:00:00Z",
    resolvedAt: null,
    ...overrides,
  };
}

function sampleSnapshot(): InboxAgentsSnapshot {
  return {
    runnerEnabled: true,
    agents: [
      {
        agentId: "stale_reads",
        name: "Stale Reads Summarizer",
        description: "Summarizes stale reads.",
        enabled: true,
        ageDays: 7,
        maxThreadsPerRun: 15,
        includeStarred: false,
        accountId: null,
        scheduleHours: null,
        lastRun: null,
        recentRuns: [],
        updatedAt: 0,
      },
    ],
    activeRuns: [],
    proposals: [
      {
        id: "prop-1",
        agentId: "stale_reads",
        accountId: "you@example.com",
        threadId: "thread-1",
        threadRevision: "2026-11-01T00:00:00Z",
        threadSubject: "Weekly Digest",
        threadSender: "digest@example.com",
        threadLastReceivedAt: "2026-11-01T00:00:00Z",
        threadSnippet: "Top stories",
        threadUnread: true,
        threadStarred: false,
        kind: "archive_with_summary",
        state: "pending",
        headline: "Digest summary",
        reason: "Informational read from 10 days ago.",
        payload: { summary: "• Key point", noteTitle: "Weekly Digest", suggestSaveToNote: true },
        evidence: [],
        createdAt: 100,
        updatedAt: 100,
      },
    ],
  };
}

describe("useInboxAgents", () => {
  beforeEach(() => {
    __resetInboxAgentAiSyncForTest();
    localStorage.clear();
    invokeMock.mockReset();
    listenMock.mockReset();
    invokeMock.mockResolvedValue([]);
    listenMock.mockResolvedValue(vi.fn());
  });
  afterEach(() => vi.restoreAllMocks());

  it("loads snapshot, tracks pendingCount, resolves proposals, and filters by thread", async () => {
    vi.spyOn(mailClient, "getInboxAgentsSnapshot").mockResolvedValue(sampleSnapshot());
    vi.spyOn(mailClient, "syncInboxAgentAiConfig").mockResolvedValue();
    vi.spyOn(mailClient, "resolveInboxAgentProposal").mockResolvedValue();

    const { result } = renderHook(() => useInboxAgents(null, false));
    await waitFor(() => expect(result.current.loaded).toBe(true));

    expect(result.current.pendingCount).toBe(1);
    expect(result.current.proposalsForThread("thread-1")).toHaveLength(1);
    expect(result.current.proposalsForThread("other")).toHaveLength(0);

    await act(async () => {
      await result.current.resolveProposal("prop-1", "dismissed");
    });
    expect(result.current.pendingCount).toBe(0);
    expect(mailClient.resolveInboxAgentProposal).toHaveBeenCalledWith("prop-1", "dismissed");
  });

  it("resolves each proposal in an archive batch", async () => {
    const snapshot = sampleSnapshot();
    const firstProposal = snapshot.proposals[0];
    expect(firstProposal).toBeDefined();
    if (!firstProposal) throw new Error("expected proposal");
    snapshot.proposals.push({ ...firstProposal, id: "prop-2" });
    vi.spyOn(mailClient, "getInboxAgentsSnapshot").mockResolvedValue(snapshot);
    const accept = vi.spyOn(mailClient, "resolveInboxAgentProposal").mockResolvedValue();

    const { result } = renderHook(() => useInboxAgents(null));
    await waitFor(() => expect(result.current.pendingCount).toBe(2));
    await act(async () => {
      expect(await result.current.resolveProposals(["prop-1", "prop-2"], "accepted")).toBe(true);
    });
    expect(accept.mock.calls).toEqual([["prop-1", "accepted"], ["prop-2", "accepted"]]);
    expect(result.current.pendingCount).toBe(0);
  });

  it("toggles runner and runs an assistant", async () => {
    const snap = sampleSnapshot();
    vi.spyOn(mailClient, "getInboxAgentsSnapshot").mockResolvedValue(snap);
    vi.spyOn(mailClient, "syncInboxAgentAiConfig").mockResolvedValue();
    const toggle = vi.spyOn(mailClient, "setInboxAgentRunnerEnabled").mockResolvedValue({ ...snap, runnerEnabled: false });
    const run = vi.spyOn(mailClient, "runInboxAgent").mockResolvedValue(snap);

    const { result } = renderHook(() => useInboxAgents("you@example.com", false));
    await waitFor(() => expect(result.current.loaded).toBe(true));

    await act(async () => {
      await result.current.toggleRunner(false);
    });
    expect(toggle).toHaveBeenCalledWith(false);
    expect(result.current.snapshot.runnerEnabled).toBe(false);

    await act(async () => {
      await result.current.runAgent("stale_reads");
    });
    expect(run).toHaveBeenCalledWith("stale_reads", null, "you@example.com");
  });

  it("loads MCP proposals alongside the snapshot and includes them in pendingCount", async () => {
    const proposals = [
      sampleMcpProposal(),
      sampleMcpProposal({ id: "mcp-2", kind: "calendar_create", title: "Send invitation: Planning" }),
    ];
    invokeMock.mockImplementation(async (cmd: string) =>
      cmd === "mcp_list_proposals" ? proposals : [],
    );
    vi.spyOn(mailClient, "getInboxAgentsSnapshot").mockResolvedValue(sampleSnapshot());
    vi.spyOn(mailClient, "syncInboxAgentAiConfig").mockResolvedValue();

    const { result } = renderHook(() => useInboxAgents(null, false));
    await waitFor(() => expect(result.current.loaded).toBe(true));
    await waitFor(() => expect(result.current.mcpProposals).toHaveLength(2));

    expect(result.current.mcpProposals.map((p) => p.id)).toEqual(["mcp-1", "mcp-2"]);
    expect(result.current.pendingCount).toBe(3);
    expect(invokeMock).toHaveBeenCalledWith("mcp_list_proposals", {
      accountId: null,
      stateFilter: "pending",
    });
  });

  it("fails soft to no MCP proposals when the proposal command is unavailable", async () => {
    invokeMock.mockRejectedValue(new Error("command unavailable"));
    vi.spyOn(mailClient, "getInboxAgentsSnapshot").mockResolvedValue(sampleSnapshot());
    vi.spyOn(mailClient, "syncInboxAgentAiConfig").mockResolvedValue();

    const { result } = renderHook(() => useInboxAgents(null, false));
    await waitFor(() => expect(result.current.loaded).toBe(true));

    expect(result.current.mcpProposals).toEqual([]);
    expect(result.current.pendingCount).toBe(1);
    expect(result.current.error).toBe("");
  });

  it("refreshes when mcp-proposals-changed fires", async () => {
    let emit: (() => void) | undefined;
    listenMock.mockImplementation(
      async (event: string, handler: (e: { payload: unknown }) => void) => {
        if (event === MCP_PROPOSALS_CHANGED_EVENT) {
          emit = () => handler({ payload: { kind: "mcp_proposals" } });
        }
        return vi.fn();
      },
    );
    const getSnapshot = vi
      .spyOn(mailClient, "getInboxAgentsSnapshot")
      .mockResolvedValue(sampleSnapshot());
    vi.spyOn(mailClient, "syncInboxAgentAiConfig").mockResolvedValue();

    const { result } = renderHook(() => useInboxAgents(null, false));
    await waitFor(() => expect(result.current.loaded).toBe(true));
    await waitFor(() => expect(emit).toBeDefined());
    const initialCalls = getSnapshot.mock.calls.length;

    await act(async () => {
      emit?.();
    });
    await waitFor(() => expect(getSnapshot.mock.calls.length).toBeGreaterThan(initialCalls));
    expect(listenMock).toHaveBeenCalledWith(MCP_PROPOSALS_CHANGED_EVENT, expect.any(Function));
  });

  it("resolveMcpProposal removes the row on success", async () => {
    const proposals = [sampleMcpProposal(), sampleMcpProposal({ id: "mcp-2" })];
    invokeMock.mockImplementation(async (cmd: string, args?: { id?: string }) => {
      if (cmd === "mcp_list_proposals") return proposals;
      if (cmd === "mcp_resolve_proposal") {
        return sampleMcpProposal({ id: args?.id ?? "mcp-1", state: "approved" });
      }
      return [];
    });
    vi.spyOn(mailClient, "getInboxAgentsSnapshot").mockResolvedValue(sampleSnapshot());
    vi.spyOn(mailClient, "syncInboxAgentAiConfig").mockResolvedValue();

    const { result } = renderHook(() => useInboxAgents(null, false));
    await waitFor(() => expect(result.current.mcpProposals).toHaveLength(2));

    await act(async () => {
      expect(await result.current.resolveMcpProposal("mcp-1", "approved")).toBe(true);
    });
    expect(result.current.mcpProposals.map((p) => p.id)).toEqual(["mcp-2"]);
    expect(result.current.pendingCount).toBe(2);
    expect(invokeMock).toHaveBeenCalledWith("mcp_resolve_proposal", {
      id: "mcp-1",
      decision: "approved",
    });
  });

  it("resolveMcpProposal surfaces errors and refreshes on failure", async () => {
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === "mcp_list_proposals") return [sampleMcpProposal()];
      if (cmd === "mcp_resolve_proposal") throw new Error("send failed");
      return [];
    });
    const getSnapshot = vi
      .spyOn(mailClient, "getInboxAgentsSnapshot")
      .mockResolvedValue(sampleSnapshot());
    vi.spyOn(mailClient, "syncInboxAgentAiConfig").mockResolvedValue();

    const { result } = renderHook(() => useInboxAgents(null, false));
    await waitFor(() => expect(result.current.mcpProposals).toHaveLength(1));
    const initialCalls = getSnapshot.mock.calls.length;

    await act(async () => {
      expect(await result.current.resolveMcpProposal("mcp-1", "approved")).toBe(false);
    });
    expect(result.current.error).toBe("send failed");
    expect(getSnapshot.mock.calls.length).toBeGreaterThan(initialCalls);
    expect(result.current.mcpProposals.map((p) => p.id)).toEqual(["mcp-1"]);
  });

  it("resolveMcpProposal ignores concurrent re-entry for the same proposal id", async () => {
    let finishResolve!: (value: McpProposal) => void;
    const resolvePromise = new Promise<McpProposal>((resolve) => {
      finishResolve = resolve;
    });
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === "mcp_list_proposals") return [sampleMcpProposal()];
      if (cmd === "mcp_resolve_proposal") return resolvePromise;
      return [];
    });
    vi.spyOn(mailClient, "getInboxAgentsSnapshot").mockResolvedValue(sampleSnapshot());
    vi.spyOn(mailClient, "syncInboxAgentAiConfig").mockResolvedValue();

    const { result } = renderHook(() => useInboxAgents(null, false));
    await waitFor(() => expect(result.current.mcpProposals).toHaveLength(1));

    let first!: Promise<boolean>;
    let second!: Promise<boolean>;
    await act(async () => {
      first = result.current.resolveMcpProposal("mcp-1", "declined");
      second = result.current.resolveMcpProposal("mcp-1", "declined");
      expect(await second).toBe(false);
    });
    const resolveCalls = invokeMock.mock.calls.filter(([cmd]) => cmd === "mcp_resolve_proposal");
    expect(resolveCalls).toHaveLength(1);

    await act(async () => {
      finishResolve(sampleMcpProposal({ state: "declined" }));
      expect(await first).toBe(true);
    });
    expect(result.current.mcpProposals).toEqual([]);
  });

  it("resolveMcpProposal removes the row when the proposal has expired", async () => {
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === "mcp_list_proposals") return [sampleMcpProposal()];
      if (cmd === "mcp_resolve_proposal") throw new Error("this proposal has expired");
      return [];
    });
    vi.spyOn(mailClient, "getInboxAgentsSnapshot").mockResolvedValue(sampleSnapshot());
    vi.spyOn(mailClient, "syncInboxAgentAiConfig").mockResolvedValue();

    const { result } = renderHook(() => useInboxAgents(null, false));
    await waitFor(() => expect(result.current.mcpProposals).toHaveLength(1));

    await act(async () => {
      expect(await result.current.resolveMcpProposal("mcp-1", "approved")).toBe(false);
    });
    expect(result.current.error).toBe("this proposal has expired");
    expect(result.current.mcpProposals).toEqual([]);
  });
});

describe("readCurrentAiRunConfig", () => {
  beforeEach(() => {
    __resetInboxAgentAiSyncForTest();
    localStorage.clear();
  });

  it("includes main and fast model prices with user overrides taking precedence over catalog prices", async () => {
    saveAiProvider("openrouter");
    saveAiModel("main/model");
    saveAiFastModel("fast/model");
    saveAiCatalogPrices("openrouter", [
      { id: "main/model", label: null, price: { inputPerMillion: 3, outputPerMillion: 15 } },
      { id: "fast/model", label: null, price: { inputPerMillion: 0.5, outputPerMillion: 1.5 } },
    ]);
    await saveAiPrice("openrouter", "main/model", { inputPerMillion: 4, outputPerMillion: 20 });

    expect(readCurrentAiRunConfig()).toEqual({
      provider: "openrouter",
      model: "main/model",
      fastModel: "fast/model",
      modelPrice: { inputPerMillion: 4, outputPerMillion: 20 },
      fastModelPrice: { inputPerMillion: 0.5, outputPerMillion: 1.5 },
      endpoint: null,
      reasoning: "off",
    });
  });

  it("preserves zero-dollar model prices instead of coercing them to null", async () => {
    saveAiProvider("openrouter");
    saveAiModel("free/model");
    saveAiFastModel("free/fast");
    await saveAiPrice("openrouter", "free/model", { inputPerMillion: 0, outputPerMillion: 0 });
    await saveAiPrice("openrouter", "free/fast", { inputPerMillion: 0, outputPerMillion: 0 });

    expect(readCurrentAiRunConfig()).toMatchObject({
      modelPrice: { inputPerMillion: 0, outputPerMillion: 0 },
      fastModelPrice: { inputPerMillion: 0, outputPerMillion: 0 },
    });
  });

  it("resolves custom endpoint prices scoped to the active endpoint with the legacy fallback", async () => {
    saveAiProvider("custom");
    saveAiModel("main");
    saveAiFastModel("fast");
    saveAiCustomEndpoints([{ id: "ep1", name: "Local", endpoint: "http://localhost:8080/v1" }]);
    saveAiCustomEndpointId("ep1");
    await saveAiPrice("custom", "main", { inputPerMillion: 1, outputPerMillion: 2 });
    await saveAiPrice("custom", "fast", { inputPerMillion: 3, outputPerMillion: 4 }, "ep1");

    expect(readCurrentAiRunConfig()).toMatchObject({
      provider: "custom",
      customEndpointId: "ep1",
      modelPrice: { inputPerMillion: 1, outputPerMillion: 2 },
      fastModelPrice: { inputPerMillion: 3, outputPerMillion: 4 },
    });
  });

  it("returns null for unpriced models and does not leak main model price into a distinct fast model", async () => {
    saveAiProvider("openrouter");
    saveAiModel("priced/main");
    saveAiFastModel("unpriced/fast");
    await saveAiPrice("openrouter", "priced/main", { inputPerMillion: 2, outputPerMillion: 8 });

    expect(readCurrentAiRunConfig()).toMatchObject({
      modelPrice: { inputPerMillion: 2, outputPerMillion: 8 },
      fastModelPrice: null,
    });

    await saveAiPrice("openrouter", "priced/main", null);
    saveAiFastModel("");

    expect(readCurrentAiRunConfig()).toMatchObject({
      modelPrice: null,
      fastModelPrice: null,
    });
  });
});

describe("Inbox Assistants AI config sync", () => {
  beforeEach(() => {
    __resetClientStorageForTest();
    __resetInboxAgentAiSyncForTest();
    localStorage.clear();
    invokeMock.mockReset();
    listenMock.mockReset();
    invokeMock.mockResolvedValue([]);
    listenMock.mockResolvedValue(vi.fn());
    vi.spyOn(mailClient, "getInboxAgentsSnapshot").mockResolvedValue(sampleSnapshot());
  });
  afterEach(() => {
    vi.useRealTimers();
    __resetClientStorageForTest();
    __resetInboxAgentAiSyncForTest();
    vi.restoreAllMocks();
  });

  it("syncs null when AI is turned off while Settings is still open", async () => {
    const sync = vi.spyOn(mailClient, "syncInboxAgentAiConfig").mockResolvedValue();
    saveAiProvider("openai");
    saveAiModel("gpt-4o-mini");

    renderHook(() => useInboxAgents(null, true));
    await waitFor(() => expect(sync).toHaveBeenCalled());
    const callsBeforeNone = sync.mock.calls.length;

    act(() => {
      saveAiProvider("none");
    });

    await waitFor(() =>
      expect(sync.mock.calls[sync.mock.calls.length - 1]?.[0]).toBeNull(),
    );
    expect(sync.mock.calls.slice(callsBeforeNone).every(([config]) => config === null)).toBe(true);
  });

  it("logs, surfaces, and retries on backoff after a transient rejection", async () => {
    vi.useFakeTimers();
    const consoleError = vi.spyOn(console, "error").mockImplementation(() => {});
    const sync = vi
      .spyOn(mailClient, "syncInboxAgentAiConfig")
      .mockRejectedValueOnce(new Error("db locked"))
      .mockResolvedValue();
    saveAiProvider("openai");
    saveAiModel("gpt-4o-mini");

    const { result } = renderHook(() => useInboxAgents(null, false));
    await act(async () => {});

    expect(sync).toHaveBeenCalledTimes(1);
    expect(consoleError).toHaveBeenCalledWith(
      "Failed to sync AI settings to Inbox Assistants:",
      expect.any(Error),
    );
    expect(result.current.error).toContain("Inbox Assistants");
    expect(result.current.error).toContain("db locked");

    await act(async () => {
      await vi.advanceTimersByTimeAsync(1000);
    });

    expect(sync).toHaveBeenCalledTimes(2);
    expect(result.current.error).toBe("");
  });

  it("retries on focus after backoff retries are exhausted", async () => {
    vi.useFakeTimers();
    vi.spyOn(console, "error").mockImplementation(() => {});
    let shouldFail = true;
    const sync = vi.spyOn(mailClient, "syncInboxAgentAiConfig").mockImplementation(async () => {
      if (shouldFail) throw new Error("db locked");
    });
    saveAiProvider("openai");
    saveAiModel("gpt-4o-mini");

    const { result } = renderHook(() => useInboxAgents(null, false));
    await act(async () => {});
    expect(sync).toHaveBeenCalledTimes(1);

    for (const delay of [1000, 2000, 4000, 8000, 15000]) {
      await act(async () => {
        await vi.advanceTimersByTimeAsync(delay);
      });
    }
    expect(sync).toHaveBeenCalledTimes(6);
    expect(result.current.error).toContain("db locked");

    shouldFail = false;
    const callsBeforeFocus = sync.mock.calls.length;
    await act(async () => {
      window.dispatchEvent(new Event("focus"));
    });
    await act(async () => {});

    expect(sync.mock.calls.length).toBeGreaterThan(callsBeforeFocus);
    expect(result.current.error).toBe("");
  });

  it("retries when retryAiConfigSync() is called (the Try Again path)", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    let shouldFail = true;
    const sync = vi.spyOn(mailClient, "syncInboxAgentAiConfig").mockImplementation(async () => {
      if (shouldFail) throw new Error("db locked");
    });
    saveAiProvider("openai");
    saveAiModel("gpt-4o-mini");

    const { result } = renderHook(() => useInboxAgents(null, false));
    await waitFor(() => expect(result.current.error).toContain("db locked"));
    const callsBeforeRetry = sync.mock.calls.length;

    shouldFail = false;
    await act(async () => {
      result.current.retryAiConfigSync();
    });

    await waitFor(() => expect(result.current.error).toBe(""));
    expect(sync.mock.calls.length).toBeGreaterThan(callsBeforeRetry);
  });

  it("does not sync AI config again on snapshot refresh() or focus once synced", async () => {
    const sync = vi.spyOn(mailClient, "syncInboxAgentAiConfig").mockResolvedValue();
    saveAiProvider("openai");
    saveAiModel("gpt-4o-mini");
    const { result } = renderHook(() => useInboxAgents(null, false));
    await waitFor(() => expect(sync).toHaveBeenCalledTimes(1));
    // Let the drain pass settle (mark its seq done) before checking no-ops.
    await act(async () => {
      for (let i = 0; i < 10; i += 1) await Promise.resolve();
    });

    await act(async () => {
      await result.current.refresh();
      await result.current.refresh();
      window.dispatchEvent(new Event("focus"));
    });
    expect(sync).toHaveBeenCalledTimes(1);
  });

  it("does not let snapshot refresh() interrupt a pending backoff sleep", async () => {
    vi.useFakeTimers();
    vi.spyOn(console, "error").mockImplementation(() => {});
    const sync = vi.spyOn(mailClient, "syncInboxAgentAiConfig").mockRejectedValue(new Error("db locked"));
    saveAiProvider("openai");

    const { result } = renderHook(() => useInboxAgents(null, false));
    await act(async () => {
      for (let i = 0; i < 10; i += 1) await Promise.resolve();
    });
    expect(sync).toHaveBeenCalledTimes(1);

    await act(async () => {
      await vi.advanceTimersByTimeAsync(400);
      await result.current.refresh();
      await vi.advanceTimersByTimeAsync(400);
    });
    // 800ms elapsed (< 1000ms first backoff); refresh() did not wake the timer.
    expect(sync).toHaveBeenCalledTimes(1);

    await act(async () => {
      await vi.advanceTimersByTimeAsync(200);
    });
    expect(sync).toHaveBeenCalledTimes(2);
  });

  it("persists client_storage before syncing AI config so the native off-switch backstop is in place first", async () => {
    __resetClientStorageForTest({
      entries: {
        "threestrands.settings.ai.provider": "openai",
        "threestrands.settings.ai.model": "gpt-4o-mini",
      },
      migrated: true,
      allowLegacyMigration: false,
    });
    let resolveStorageWrite!: () => void;
    const storageWrite = new Promise<void>((resolve) => {
      resolveStorageWrite = resolve;
    });
    const events: string[] = [];
    invokeMock.mockImplementation(async (cmd: string) => {
      if (cmd === "client_storage_update") {
        events.push("client_storage_update:start");
        await storageWrite;
        events.push("client_storage_update:done");
      }
      return [];
    });
    const sync = vi.spyOn(mailClient, "syncInboxAgentAiConfig").mockImplementation(async () => {
      events.push("sync");
    });

    renderHook(() => useInboxAgents(null, false));
    await waitFor(() => expect(sync).toHaveBeenCalledTimes(1));
    await act(async () => {
      for (let i = 0; i < 10; i += 1) await Promise.resolve();
    });
    events.length = 0;
    sync.mockClear();

    await act(async () => {
      saveAiProvider("none");
    });
    await waitFor(() => expect(events).toContain("client_storage_update:start"));
    // The native config sync must not be invoked until client_storage lands.
    expect(events).toEqual(["client_storage_update:start"]);

    await act(async () => {
      resolveStorageWrite();
      await storageWrite;
    });
    await waitFor(() => expect(sync).toHaveBeenCalledTimes(1));
    expect(events).toEqual(["client_storage_update:start", "client_storage_update:done", "sync"]);
    expect(sync).toHaveBeenLastCalledWith(null);
  });

  it("reconciles AI config when Settings closes without a storage notification", async () => {
    const sync = vi.spyOn(mailClient, "syncInboxAgentAiConfig").mockResolvedValue();
    saveAiProvider("openai");
    saveAiModel("gpt-4o-mini");

    const { rerender } = renderHook(
      ({ open }: { open: boolean }) => useInboxAgents(null, open),
      { initialProps: { open: true } },
    );
    await waitFor(() => expect(sync).toHaveBeenCalledTimes(1));
    const firstSyncCall = sync.mock.calls[0];
    expect(firstSyncCall).toBeDefined();
    if (!firstSyncCall) throw new Error("expected first sync call");
    expect(firstSyncCall[0]).toMatchObject({ provider: "openai" });

    // Direct localStorage write emits no in-process notification (as an external
    // edit or unhooked write would), so Settings close is the reconciliation point.
    localStorage.setItem("threestrands.settings.ai.provider", "none");
    rerender({ open: false });
    await waitFor(() => expect(sync).toHaveBeenCalledTimes(2));
    const secondSyncCall = sync.mock.calls[1];
    expect(secondSyncCall).toBeDefined();
    if (!secondSyncCall) throw new Error("expected second sync call");
    expect(secondSyncCall[0]).toBeNull();
  });

  it("stops backoff timers and storage/focus listeners after the last hook unmounts", async () => {
    vi.useFakeTimers();
    const consoleError = vi.spyOn(console, "error").mockImplementation(() => {});
    const sync = vi.spyOn(mailClient, "syncInboxAgentAiConfig").mockRejectedValue(new Error("db locked"));
    saveAiProvider("openai");
    saveAiModel("gpt-4o-mini");

    const { unmount } = renderHook(() => useInboxAgents(null, false));
    await act(async () => {
      for (let i = 0; i < 10; i += 1) await Promise.resolve();
    });
    expect(sync).toHaveBeenCalledTimes(1);

    await act(async () => {
      await vi.advanceTimersByTimeAsync(500);
    });
    unmount();
    const callsAtUnmount = sync.mock.calls.length;
    const errorsAtUnmount = consoleError.mock.calls.length;

    await act(async () => {
      await vi.advanceTimersByTimeAsync(60_000);
    });
    window.dispatchEvent(new Event("focus"));
    saveAiProvider("none");
    await act(async () => {
      await vi.advanceTimersByTimeAsync(60_000);
    });

    expect(sync.mock.calls.length).toBe(callsAtUnmount);
    expect(consoleError.mock.calls.length).toBe(errorsAtUnmount);
  });

  it("serializes overlapping syncs and writes the newest config last", async () => {
    let resolveFirst!: () => void;
    const firstCall = new Promise<void>((resolve) => {
      resolveFirst = () => resolve();
    });
    const sync = vi
      .spyOn(mailClient, "syncInboxAgentAiConfig")
      .mockImplementationOnce(() => firstCall)
      .mockResolvedValue();
    saveAiProvider("openai");
    saveAiModel("gpt-4o-mini");

    renderHook(() => useInboxAgents(null, false));
    await waitFor(() => expect(sync).toHaveBeenCalledTimes(1));
    const firstSyncCall = sync.mock.calls[0];
    expect(firstSyncCall).toBeDefined();
    if (!firstSyncCall) throw new Error("expected first sync call");
    expect(firstSyncCall[0]).toMatchObject({ provider: "openai", model: "gpt-4o-mini" });

    await act(async () => {
      saveAiProvider("none");
    });
    expect(sync).toHaveBeenCalledTimes(1);

    await act(async () => {
      resolveFirst();
    });
    await waitFor(() => expect(sync).toHaveBeenCalledTimes(2));
    const secondSyncCall = sync.mock.calls[1];
    expect(secondSyncCall).toBeDefined();
    if (!secondSyncCall) throw new Error("expected second sync call");
    expect(secondSyncCall[0]).toBeNull();
  });
});
