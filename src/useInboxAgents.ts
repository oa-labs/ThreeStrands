import { useCallback, useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { listen } from "@tauri-apps/api/event";
import { mailClient } from "./data/client";
import {
  listMcpProposals,
  MCP_PROPOSALS_CHANGED_EVENT,
  resolveMcpProposal as resolveMcpProposalRequest,
  type McpApprovalDecision,
  type McpProposal,
} from "./mcpSettings";
import {
  readAiCustomEndpointId,
  readAiFastModel,
  readAiModel,
  readAiProvider,
  resolveActiveCustomEndpointUrl,
  resolveAiModel,
  resolveAiPrice,
} from "./aiSettings";
import type {
  AiRunConfig,
  InboxAgentId,
  InboxAgentProposal,
  InboxAgentsSnapshot,
  ProposalState,
  UpdateInboxAgentConfig,
} from "./domain";
import { errorMessage } from "./errors";
import { flushClientStorage, subscribeStorageKey } from "./clientStorage";

export const INBOX_AGENT_POLL_MS = 1500;

export function readCurrentAiRunConfig(): AiRunConfig | null {
  const provider = readAiProvider();
  if (provider === "none") return null;
  const model = resolveAiModel(provider, readAiModel());
  if (!model) return null;
  const endpoint = provider === "custom" ? resolveActiveCustomEndpointUrl() : null;
  if (provider === "custom" && !endpoint) return null;
  const customEndpointId = provider === "custom" ? readAiCustomEndpointId() : null;
  const fastModel = readAiFastModel().trim() || null;
  const modelPrice = resolveAiPrice(provider, model, customEndpointId) ?? null;
  const fastModelPrice = fastModel ? (resolveAiPrice(provider, fastModel, customEndpointId) ?? null) : null;
  return {
    provider,
    model,
    fastModel,
    modelPrice,
    fastModelPrice,
    endpoint,
    ...(customEndpointId ? { customEndpointId } : {}),
    reasoning: fastModel ? "off" : "default",
  };
}

// Keys read by readCurrentAiRunConfig; these mirror the module-private keys
// in aiSettings.ts. A change to any of them must resync the native copy.
const AI_RUN_CONFIG_STORAGE_KEYS = [
  "threestrands.settings.ai.provider",
  "threestrands.settings.ai.model",
  "threestrands.settings.ai.fastModel",
  "threestrands.settings.ai.endpoint",
  "threestrands.settings.ai.customEndpoints",
  "threestrands.settings.ai.customEndpointId",
  "threestrands.settings.ai.prices",
  "threestrands.settings.ai.catalogPrices",
] as const;

const AI_SYNC_BACKOFF_MS = [1000, 2000, 4000, 8000, 15000] as const;

// Serialized, coalescing coordinator shared by every mounted hook instance:
// at most one drain loop runs at a time. Sequence numbers coalesce duplicate
// requests made before a pass reads config, while a request made during an
// IPC call schedules one more pass with freshly read config.
let aiSyncRequestedSeq = 0;
let aiSyncDoneSeq = 0;
let aiSyncRunning = false;
let aiSyncError = "";
let aiSyncAttempt = 0;
let aiSyncEpoch = 0;
let aiSyncSubscribers = 0;
let aiSyncTimer: ReturnType<typeof setTimeout> | null = null;
let aiSyncWake: (() => void) | null = null;
const aiSyncListeners = new Set<() => void>();

function notifyAiSyncListeners(): void {
  for (const listener of [...aiSyncListeners]) listener();
}

function setAiSyncError(next: string): void {
  if (aiSyncError === next) return;
  aiSyncError = next;
  notifyAiSyncListeners();
}

function subscribeAiSync(listener: () => void): () => void {
  aiSyncListeners.add(listener);
  return () => {
    aiSyncListeners.delete(listener);
  };
}

function getAiSyncError(): string {
  return aiSyncError;
}

function sleepAiSync(ms: number): Promise<void> {
  return new Promise<void>((resolve) => {
    let settled = false;
    const done = () => {
      if (settled) return;
      settled = true;
      if (aiSyncTimer !== null) {
        clearTimeout(aiSyncTimer);
        aiSyncTimer = null;
      }
      if (aiSyncWake === done) aiSyncWake = null;
      resolve();
    };
    aiSyncWake = done;
    aiSyncTimer = setTimeout(done, ms);
  });
}

function resetAiSyncCoordinator(): void {
  aiSyncEpoch += 1;
  aiSyncRequestedSeq = 0;
  aiSyncDoneSeq = 0;
  aiSyncAttempt = 0;
  if (aiSyncTimer !== null) {
    clearTimeout(aiSyncTimer);
    aiSyncTimer = null;
  }
  const wake = aiSyncWake;
  if (wake) wake();
  setAiSyncError("");
}

/** Test-only reset so coordinator state never leaks between tests. */
export function __resetInboxAgentAiSyncForTest(): void {
  resetAiSyncCoordinator();
}

async function drainAiConfigSync(): Promise<void> {
  if (aiSyncRunning) return;
  aiSyncRunning = true;
  try {
    while (aiSyncDoneSeq < aiSyncRequestedSeq) {
      const epoch = aiSyncEpoch;
      let targetSeq = aiSyncRequestedSeq;
      let failed = false;
      let reason: unknown;
      try {
        // Persist client_storage first so the native "none" backstop sees
        // the off-switch even if the config sync below fails.
        await flushClientStorage().catch(() => {});
        if (epoch !== aiSyncEpoch) continue;
        // Requests made up to here are reflected in the config read below;
        // only newer requests (seq > targetSeq) need another pass.
        targetSeq = aiSyncRequestedSeq;
        const config = readCurrentAiRunConfig();
        await mailClient.syncInboxAgentAiConfig(config);
      } catch (caught) {
        failed = true;
        reason = caught;
      }
      // A reset/unmount bumped the epoch: drop this result. The while
      // condition re-checks seq, so a request from the new epoch (which
      // could not start its own loop while this one was running) still runs.
      if (epoch !== aiSyncEpoch) continue;
      if (!failed) {
        aiSyncDoneSeq = targetSeq;
        aiSyncAttempt = 0;
        if (aiSyncError) setAiSyncError("");
        continue;
      }
      console.error("Failed to sync AI settings to Inbox Assistants:", reason);
      setAiSyncError(`Could not update AI settings for Inbox Assistants: ${errorMessage(reason)}`);
      // aiSyncDoneSeq stays below aiSyncRequestedSeq until a sync succeeds,
      // so a later trigger retries.
      if (aiSyncAttempt >= AI_SYNC_BACKOFF_MS.length) break;
      const delay = AI_SYNC_BACKOFF_MS[aiSyncAttempt];
      aiSyncAttempt += 1;
      // An explicit request with resetBackoff (or reset/last unmount) wakes
      // this sleep early; plain requests leave the backoff schedule intact.
      await sleepAiSync(delay);
    }
  } finally {
    aiSyncRunning = false;
  }
}

function requestAiConfigSync({ resetBackoff = false }: { resetBackoff?: boolean } = {}): void {
  aiSyncRequestedSeq += 1;
  if (resetBackoff) {
    aiSyncAttempt = 0;
    if (aiSyncWake) aiSyncWake();
  }
  if (!aiSyncRunning) void drainAiConfigSync();
}

function retryAiConfigSync(): void {
  requestAiConfigSync({ resetBackoff: true });
}

const EMPTY_SNAPSHOT: InboxAgentsSnapshot = {
  runnerEnabled: true,
  agents: [],
  activeRuns: [],
  proposals: [],
};

export function useInboxAgents(accountId: string | null, settingsOpen = false) {
  const [snapshot, setSnapshot] = useState<InboxAgentsSnapshot>(EMPTY_SNAPSHOT);
  const [mcpProposals, setMcpProposals] = useState<McpProposal[]>([]);
  const [loaded, setLoaded] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const syncError = useSyncExternalStore(subscribeAiSync, getAiSyncError);
  const alive = useRef(true);
  const sequence = useRef(0);
  const mutating = useRef(false);
  const inFlightMcpIds = useRef<Set<string>>(new Set());

  const refresh = useCallback(async () => {
    if (mutating.current) return;
    const token = ++sequence.current;
    try {
      // Connected-assistant proposals ride alongside the built-in
      // snapshot, but fail soft to []: unrelated hosts/tests without
      // the proposal commands must not lose the snapshot. Snapshot
      // errors still surface normally below.
      const mcpPromise = listMcpProposals(accountId ?? undefined, "pending")
        .then((value) => (Array.isArray(value) ? value : []))
        .catch(() => [] as McpProposal[]);
      const next = await mailClient.getInboxAgentsSnapshot(accountId ?? undefined);
      const nextMcpProposals = await mcpPromise;
      if (!alive.current || token !== sequence.current) return;
      setSnapshot(next);
      setMcpProposals(nextMcpProposals);
      setLoaded(true);
      setError("");
    } catch (reason) {
      if (!alive.current || token !== sequence.current) return;
      setError(errorMessage(reason));
      setLoaded(true);
    }
  }, [accountId]);

  useEffect(() => {
    alive.current = true;
    void refresh();
    const timer = window.setInterval(() => {
      if (snapshot.activeRuns.length > 0) void refresh();
    }, INBOX_AGENT_POLL_MS);
    window.addEventListener("focus", refresh);
    return () => {
      alive.current = false;
      window.clearInterval(timer);
      window.removeEventListener("focus", refresh);
    };
  }, [refresh, snapshot.activeRuns.length]);

  // Live refresh when the native layer stages or resolves a proposal.
  // Guarded in try/catch: in jsdom tests (and the web build) Tauri
  // event internals are absent, so listen() throws or rejects.
  useEffect(() => {
    let active = true;
    let stop: (() => void) | undefined;
    try {
      const listener = listen(MCP_PROPOSALS_CHANGED_EVENT, () => {
        void refresh();
      }) as unknown as Promise<unknown> | undefined;
      if (listener && typeof (listener as Promise<unknown>).then === "function") {
        void (listener as Promise<unknown>)
          .then((unlisten) => {
            if (typeof unlisten === "function") {
              if (active) stop = unlisten as () => void;
              else (unlisten as () => void)();
            }
          })
          .catch(() => {
            stop = undefined;
          });
      }
    } catch {
      // Tauri event internals are absent; focus/poll refresh still applies.
      stop = undefined;
    }
    return () => {
      active = false;
      try {
        stop?.();
      } catch {
        stop = undefined;
      }
    };
  }, [refresh]);

  // Keep native scheduled runs aware of non-secret AI settings. Storage-key
  // changes and window focus resync immediately (even while Settings is
  // open), and the coordinator serializes/logs/retries failures.
  useEffect(() => {
    aiSyncSubscribers += 1;
    const onAiSettingsChanged = () => requestAiConfigSync({ resetBackoff: true });
    const onWindowFocus = () => {
      if (aiSyncError || aiSyncDoneSeq < aiSyncRequestedSeq) {
        requestAiConfigSync({ resetBackoff: true });
      }
    };
    const unsubscribers = AI_RUN_CONFIG_STORAGE_KEYS.map((key) =>
      subscribeStorageKey(key, onAiSettingsChanged),
    );
    window.addEventListener("focus", onWindowFocus);
    return () => {
      for (const unsubscribe of unsubscribers) unsubscribe();
      window.removeEventListener("focus", onWindowFocus);
      aiSyncSubscribers = Math.max(0, aiSyncSubscribers - 1);
      if (aiSyncSubscribers === 0) resetAiSyncCoordinator();
    };
  }, []);

  // Reconcile on mount and on Settings open/close boundaries; the shared
  // coordinator coalesces these with storage-key and focus triggers.
  useEffect(() => {
    requestAiConfigSync({ resetBackoff: true });
  }, [settingsOpen]);

  const mutate = useCallback(async (op: () => Promise<InboxAgentsSnapshot | void>) => {
    if (mutating.current) return false;
    mutating.current = true;
    sequence.current++;
    setBusy(true);
    setError("");
    try {
      const result = await op();
      if (!alive.current) return false;
      if (result) {
        setSnapshot(result);
        setLoaded(true);
      }
      return true;
    } catch (reason) {
      if (alive.current) setError(errorMessage(reason));
      return false;
    } finally {
      mutating.current = false;
      if (alive.current) setBusy(false);
    }
  }, []);

  const toggleRunner = useCallback(
    (enabled: boolean) => mutate(() => mailClient.setInboxAgentRunnerEnabled(enabled)),
    [mutate],
  );

  const updateConfig = useCallback(
    (config: UpdateInboxAgentConfig) =>
      mutate(async () => {
        const updated = await mailClient.updateInboxAgentConfig(config);
        setSnapshot((curr) => ({
          ...curr,
          agents: curr.agents.map((a) => (a.agentId === updated.agentId ? updated : a)),
        }));
      }),
    [mutate],
  );

  const runAgent = useCallback(
    (agentId: InboxAgentId) =>
      mutate(() => mailClient.runInboxAgent(agentId, readCurrentAiRunConfig(), accountId ?? undefined)),
    [accountId, mutate],
  );

  const runEnabled = useCallback(
    () => mutate(() => mailClient.runEnabledInboxAgents(readCurrentAiRunConfig(), accountId ?? undefined)),
    [accountId, mutate],
  );

  const resolveProposals = useCallback(
    (ids: string[], state: Extract<ProposalState, "accepted" | "dismissed">) =>
      mutate(async () => {
        for (const id of ids) {
          await mailClient.resolveInboxAgentProposal(id, state);
          if (alive.current) {
            setSnapshot((curr) => ({ ...curr, proposals: curr.proposals.filter((p) => p.id !== id) }));
          }
        }
      }),
    [mutate],
  );
  const resolveProposal = useCallback(
    (id: string, state: Extract<ProposalState, "accepted" | "dismissed">) =>
      resolveProposals([id], state),
    [resolveProposals],
  );

  const resolveMcpProposal = useCallback(
    async (id: string, decision: McpApprovalDecision): Promise<boolean> => {
      if (inFlightMcpIds.current.has(id)) return false;
      inFlightMcpIds.current.add(id);
      if (alive.current) {
        setBusy(true);
        setError("");
      }
      try {
        await resolveMcpProposalRequest(id, decision);
        if (alive.current) {
          setMcpProposals((curr) => curr.filter((p) => p.id !== id));
        }
        return true;
      } catch (reason) {
        const message = errorMessage(reason);
        const gone = /expired|void|already been resolved|no longer exists|nothing was queued|not found/i.test(
          message,
        );
        await refresh().catch(() => {});
        if (alive.current) {
          setError(message);
          if (gone) {
            setMcpProposals((curr) => curr.filter((p) => p.id !== id));
          }
        }
        return false;
      } finally {
        inFlightMcpIds.current.delete(id);
        if (alive.current) setBusy(inFlightMcpIds.current.size > 0);
      }
    },
    [refresh],
  );

  const proposalsByThread = useMemo(() => {
    const map = new Map<string, InboxAgentProposal[]>();
    for (const p of snapshot.proposals) {
      const list = map.get(p.threadId);
      if (list) list.push(p);
      else map.set(p.threadId, [p]);
    }
    return map;
  }, [snapshot.proposals]);

  const proposalsForThread = useCallback(
    (threadId: string) => proposalsByThread.get(threadId) ?? [],
    [proposalsByThread],
  );

  return {
    snapshot,
    mcpProposals,
    loaded,
    busy,
    error: syncError || error,
    pendingCount: snapshot.proposals.length + mcpProposals.length,
    refresh,
    retryAiConfigSync,
    toggleRunner,
    updateConfig,
    runAgent,
    runEnabled,
    resolveProposal,
    resolveProposals,
    resolveMcpProposal,
    proposalsForThread,
  };
}

// Existing test mocks predate the connected-assistant queue and the AI
// config sync retry, so those fields stay optional on the controller alias:
// consumers read `controller.mcpProposals ?? []` and guard the resolver and
// retry callback. The hook itself always provides them.
export type InboxAgentsController = Omit<
  ReturnType<typeof useInboxAgents>,
  "mcpProposals" | "resolveMcpProposal" | "retryAiConfigSync"
> & {
  mcpProposals?: McpProposal[];
  resolveMcpProposal?: (id: string, decision: McpApprovalDecision) => Promise<boolean>;
  retryAiConfigSync?: () => void;
};
