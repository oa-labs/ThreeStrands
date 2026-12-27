import { useCallback, useEffect, useMemo, useRef, useState } from "react";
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

  // Keep native scheduled runs aware of non-secret AI settings whenever Settings closes.
  useEffect(() => {
    if (settingsOpen) return;
    void mailClient.syncInboxAgentAiConfig(readCurrentAiRunConfig()).catch(() => {});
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
    error,
    pendingCount: snapshot.proposals.length + mcpProposals.length,
    refresh,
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

// Existing test mocks predate the connected-assistant queue, so the
// MCP fields stay optional on the controller alias: consumers read
// `controller.mcpProposals ?? []` and guard the resolver. The hook
// itself always provides both.
export type InboxAgentsController = Omit<
  ReturnType<typeof useInboxAgents>,
  "mcpProposals" | "resolveMcpProposal"
> & {
  mcpProposals?: McpProposal[];
  resolveMcpProposal?: (id: string, decision: McpApprovalDecision) => Promise<boolean>;
};
