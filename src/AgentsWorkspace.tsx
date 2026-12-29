import { useCallback, useEffect, useRef, useState, type CSSProperties } from "react";
import { PanelRightClose, PauseCircle, Play, Settings2, Sparkles } from "lucide-react";
import { readAiCustomEndpointId, useAiPrices } from "./aiSettings";
import { getStorageItem } from "./clientStorage";
import { useWorkspaceBackdrop } from "./TodayBackdrop";
import { AccountScopeChip } from "./AccountScope";
import { AssistantProposalDetail } from "./AssistantProposalDetail";
import { isEditableTarget } from "./commands";
import { formatDateTime } from "./dateFormatting";
import { formatShortcut } from "./shortcutLabels";
import type { Account, InboxAgentConfig, InboxAgentId, InboxAgentProposal } from "./domain";
import { ICON_SIZE } from "./iconSizes";
import {
  ASSISTANT_SORT_OPTIONS,
  describeRunCost,
  digestGist,
  formatProposalParty,
  formatRelativeRunTime,
  formatScheduleLabel,
  formatShortAge,
  isSafeForBatchArchive,
  proposalKindLabel,
  proposalTakeaways,
  sortProposals,
  type AssistantSortOrder,
} from "./inboxAssistantCard";
import { InboxAgentConfigModal } from "./InboxAgentConfigModal";
import { McpProposalDetail } from "./McpProposalDetail";
import type { McpProposal } from "./mcpSettings";
import { PanelResizeHandle, useResizableWidth } from "./PanelResizeHandle";
import { type SenderHygieneHandlers } from "./SenderHygieneActions";
import { DIGEST_ENTRY_ID, sortDigestItems, StaleReadsDigestCard, type DigestHandlers } from "./StaleReadsDigestCard";
import { useLocalStorageState } from "./useLocalStorageState";
import { readCurrentAiRunConfig, type InboxAgentsController } from "./useInboxAgents";
import { WorkspaceContextRail } from "./WorkspaceContextRail";
import { useWorkspaceCommands } from "./workspaceCommands";

type QueueEntry =
  | { kind: "inbox"; id: string; proposal: InboxAgentProposal }
  | { kind: "digest"; id: string; proposal: null }
  | { kind: "mcp"; id: string; mcpProposal: McpProposal };

type QueueFilter = InboxAgentId | "all" | "connected_assistants";

const SORT_STORAGE_KEY = "threestrands.agentsSortOrder";

function readSortOrder(raw: string): AssistantSortOrder {
  return raw === "oldest" || raw === "newest" || raw === "recent" ? raw : "priority";
}

function queueRowPreview(proposal: InboxAgentProposal): string {
  if (proposal.kind === "archive_with_summary") {
    return proposalTakeaways(proposal)[0] || proposal.reason || proposal.threadSnippet;
  }
  return proposal.reason || proposal.threadSnippet;
}

export function AgentsWorkspace({
  controller,
  accounts,
  accountId,
  onOpenThread,
  onOpenTask,
  onArchiveProposal,
  onArchiveBatch,
  onSaveToNoteAndArchive,
  onCreateTask,
  onReopenTask,
  onReviewDraft,
  onOpenAiSettings,
  senderHygiene,
  onOpenDraft,
}: {
  controller: InboxAgentsController;
  accounts: readonly Account[];
  accountId: string | null;
  onOpenThread(threadId: string): void;
  onOpenTask(taskId: string): void;
  onArchiveProposal(proposal: InboxAgentProposal): void;
  onArchiveBatch(proposals: InboxAgentProposal[]): void;
  onSaveToNoteAndArchive(proposal: InboxAgentProposal): void;
  onCreateTask(proposal: InboxAgentProposal): void;
  onReopenTask(proposal: InboxAgentProposal, taskId: string): void;
  onReviewDraft(proposal: InboxAgentProposal, draftText: string): void;
  onOpenAiSettings(): void;
  senderHygiene: SenderHygieneHandlers;
  onOpenDraft?(draftId: string): void;
}) {
  const { snapshot, loaded, busy, error } = controller;
  // Older test mocks have no connected-assistant queue fields.
  const mcpProposals = controller.mcpProposals ?? [];
  const { effectivePrices: aiPrices } = useAiPrices();
  const [filterAgent, setFilterAgent] = useState<QueueFilter>("all");
  const [sortOrder, setSortOrder] = useLocalStorageState<AssistantSortOrder>(
    SORT_STORAGE_KEY,
    () => {
      try {
        return readSortOrder(getStorageItem(SORT_STORAGE_KEY) ?? "");
      } catch {
        return "priority";
      }
    },
    (value) => value,
  );
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [editingConfig, setEditingConfig] = useState<InboxAgentConfig | null>(null);
  const rowRefs = useRef<Map<string, HTMLButtonElement>>(new Map());

  const queueSize = useResizableWidth({
    storageKey: "threestrands.agentsQueueWidth",
    minimumWidth: 260,
    defaultWidth: 320,
    maximumWidth: 480,
    reservedWidth: 58 + 340 + 420,
  });

  const isConnectedFilter = filterAgent === "connected_assistants";
  const visibleProposals = isConnectedFilter
    ? []
    : snapshot.proposals.filter(
        (p) => filterAgent === "all" || p.agentId === filterAgent,
      );
  const visibleMcpProposals =
    filterAgent === "all" || isConnectedFilter ? mcpProposals : [];
  const sortedProposals = sortProposals(visibleProposals, sortOrder);
  const safeBatch = sortedProposals.filter(isSafeForBatchArchive);
  const digestItems = sortedProposals.filter((p) => p.kind === "digest_item");
  const sortedDigestRows = sortDigestItems(digestItems);

  // Every digest item shares one entry, placed where its highest-sorted item sits in the queue.
  // Connected-assistant proposals follow the built-in entries, so j/k and
  // ArrowUp/ArrowDown move through one seamless queue.
  const entries: QueueEntry[] = [];
  for (const proposal of sortedProposals) {
    if (proposal.kind !== "digest_item") entries.push({ kind: "inbox", id: proposal.id, proposal });
    else if (!entries.some((e) => e.id === DIGEST_ENTRY_ID)) entries.push({ kind: "digest", id: DIGEST_ENTRY_ID, proposal: null });
  }
  for (const mcpProposal of visibleMcpProposals) {
    entries.push({ kind: "mcp", id: mcpProposal.id, mcpProposal });
  }
  const activeEntry = entries.find((e) => e.id === selectedId) ?? entries[0] ?? null;
  const activeProposal = activeEntry?.kind === "inbox" ? activeEntry.proposal : null;
  const activeMcpProposal = activeEntry?.kind === "mcp" ? activeEntry.mcpProposal : null;
  const entryKey = entries.map((e) => e.id).join("|");

  useEffect(() => {
    if (entries.length === 0) {
      setSelectedId(null);
    } else if (!selectedId || !entries.some((e) => e.id === selectedId)) {
      setSelectedId(entries[0].id);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [selectedId, entryKey]);

  const selectEntry = useCallback((id: string) => {
    setSelectedId(id);
    rowRefs.current.get(id)?.scrollIntoView?.({ block: "nearest" });
  }, []);

  const focusActiveRow = useCallback(() => {
    if (activeEntry) rowRefs.current.get(activeEntry.id)?.focus();
  }, [activeEntry]);

  const digestHandlers: DigestHandlers = {
    onArchiveAll: onArchiveBatch,
    onDismissAll: (items) => {
      void controller.resolveProposals(items.map((item) => item.id), "dismissed");
    },
    onDismiss: (item) => { void controller.resolveProposal(item.id, "dismissed"); },
    onSaveToNoteAndArchive,
    onOpenThread,
  };

  useWorkspaceCommands({
    "agents.runAll": () => { void controller.runEnabled(); },
  });

  const aiConfigured = Boolean(readCurrentAiRunConfig());
  const enabledCount = snapshot.agents.filter((a) => a.enabled).length;
  const anyEnabled = enabledCount > 0;
  const anyRunning = snapshot.activeRuns.length > 0;
  const showAccount = accountId === null && accounts.filter((a) => a.onThisDevice !== false).length > 1;
  const sky = useWorkspaceBackdrop("agents");

  return (
    <section
      className="agents-workspace"
      aria-label="Inbox Assistants"
      onKeyDown={(e) => {
        if (isEditableTarget(e.target) || editingConfig || entries.length === 0) return;
        const stepTo = (delta: number) => {
          e.preventDefault();
          const idx = entries.findIndex((entry) => entry.id === activeEntry?.id);
          const next = entries[Math.min(entries.length - 1, Math.max(0, Math.max(0, idx) + delta))];
          if (next) selectEntry(next.id);
        };
        if (e.key === "j" || e.key === "ArrowDown") {
          stepTo(1);
          return;
        }
        if (e.key === "k" || e.key === "ArrowUp") {
          stepTo(-1);
          return;
        }
        if (activeEntry?.id === DIGEST_ENTRY_ID) {
          if (e.key === "e") {
            e.preventDefault();
            digestHandlers.onArchiveAll(sortedDigestRows);
          } else if (e.key === "x") {
            e.preventDefault();
            digestHandlers.onDismissAll(sortedDigestRows);
          } else if ((e.key === "o" || e.key === "Enter") && sortedDigestRows[0]) {
            if (e.target instanceof HTMLButtonElement) return;
            e.preventDefault();
            onOpenThread(sortedDigestRows[0].threadId);
          }
          return;
        }
        if (activeEntry?.kind === "mcp") {
          // Only x (decline) acts on a connected-assistant proposal.
          // e and Enter must never approve or send one.
          if (e.key === "x") {
            e.preventDefault();
            if (busy) return;
            void controller.resolveMcpProposal?.(activeEntry.id, "declined");
          }
          return;
        }
        if (!activeProposal) return;
        if (e.key === "e") {
          if (activeProposal.kind === "draft_follow_up") return;
          e.preventDefault();
          onArchiveProposal(activeProposal);
        } else if (e.key === "n" && activeProposal.kind === "archive_with_summary") {
          e.preventDefault();
          onSaveToNoteAndArchive(activeProposal);
        } else if (e.key === "r" && (activeProposal.kind === "draft_reply" || activeProposal.kind === "draft_follow_up") && activeProposal.payload.replyDraft) {
          e.preventDefault();
          onReviewDraft(activeProposal, activeProposal.payload.replyDraft);
        } else if (e.key === "x") {
          e.preventDefault();
          void controller.resolveProposal(activeProposal.id, "dismissed");
        } else if (e.key === "o" || e.key === "Enter") {
          if (e.target instanceof HTMLButtonElement) return;
          e.preventDefault();
          onOpenThread(activeProposal.threadId);
        }
      }}
    >
      <header className="agents-toolbar" data-sky={sky.skyAttr}>
        {sky.backdrop}
        <div className="agents-toolbar-title">
          <span className="eyebrow">Assistants <AccountScopeChip accountId={accountId} /></span>
          <h1>Inbox Assistants</h1>
        </div>
        <div className="agents-toolbar-actions">
          <button
            type="button"
            className="btn btn-primary"
            disabled={busy || !snapshot.runnerEnabled || !anyEnabled}
            onClick={() => void controller.runEnabled()}
          >
            <Play size={ICON_SIZE.sm} aria-hidden="true" />
            {anyRunning ? "Running…" : "Run Enabled"}
          </button>
          <button
            type="button"
            className="btn"
            disabled={busy}
            onClick={() => void controller.toggleRunner(!snapshot.runnerEnabled)}
          >
            {snapshot.runnerEnabled ? "Pause All" : "Resume All"}
          </button>
          <button type="button" className="btn" disabled={busy} onClick={() => void controller.refresh()}>
            Refresh
          </button>
        </div>
      </header>

      {!snapshot.runnerEnabled ? (
        <div className="agents-paused" role="status">
          <PauseCircle size={ICON_SIZE.sm} aria-hidden="true" />
          <span><strong>Inbox assistants are paused.</strong> Scheduled and manual runs will not start until resumed.</span>
          <button type="button" className="btn" disabled={busy} onClick={() => void controller.toggleRunner(true)}>
            Resume All
          </button>
        </div>
      ) : null}

      {!aiConfigured ? (
        <div className="agents-paused" role="status">
          <Sparkles size={ICON_SIZE.sm} aria-hidden="true" />
          <span>
            <strong>AI provider not configured.</strong> Completed-task checks, Sender Hygiene, and the Stale Reads Digest (with preview text) run locally, while summaries, cross-thread checks, reply drafts, and written digest gists require an AI provider.
          </span>
          <button type="button" className="btn" onClick={onOpenAiSettings}>AI Provider Settings</button>
        </div>
      ) : null}

      {error ? (
        <p className="form-error assistant-error-banner" role="alert">
          {error}{" "}
          <button
            type="button"
            className="btn-link"
            onClick={() => {
              controller.retryAiConfigSync?.();
              void controller.refresh();
            }}
          >
            Try Again
          </button>
        </p>
      ) : null}

      <div className="agents-layout" style={{ "--agents-queue-width": `${queueSize.width}px` } as CSSProperties}>
        <PanelResizeHandle
          {...queueSize}
          label="Resize suggestions list"
          controlsId="agents-queue-pane"
          title="Drag to resize the suggestions list. Use arrow keys to adjust; double-click to reset."
        />

        <div id="agents-queue-pane" className="assistant-queue-pane">
          <div className="assistant-queue-controls">
            <select
              className="assistant-queue-select"
              aria-label="Filter by assistant"
              value={filterAgent}
              onChange={(e) => setFilterAgent(e.target.value as QueueFilter)}
            >
              <option value="all">
                All Suggestions ({snapshot.proposals.length + mcpProposals.length})
              </option>
              {mcpProposals.length > 0 || isConnectedFilter ? (
                <option value="connected_assistants">
                  Connected Assistants ({mcpProposals.length})
                </option>
              ) : null}
              {snapshot.agents.map((agent) => {
                const count = snapshot.proposals.filter((p) => p.agentId === agent.agentId).length;
                return (
                  <option key={agent.agentId} value={agent.agentId}>
                    {agent.name} ({count})
                  </option>
                );
              })}
            </select>
            <select
              className="assistant-queue-select"
              aria-label="Sort suggestions"
              value={sortOrder}
              onChange={(e) => setSortOrder(readSortOrder(e.target.value))}
            >
              {ASSISTANT_SORT_OPTIONS.map((opt) => (
                <option key={opt.value} value={opt.value}>
                  {opt.label}
                </option>
              ))}
            </select>
          </div>

          {safeBatch.length >= 2 ? (
            <div className="assistant-batch-bar">
              <span>{safeBatch.length} expired or already-handled ready to clear</span>
              <button
                type="button"
                className="btn btn-sm btn-primary"
                disabled={busy}
                onClick={() => onArchiveBatch(safeBatch)}
              >
                Archive All {safeBatch.length} Safe
              </button>
            </div>
          ) : null}

          {entries.length > 0 ? (
            <div className="assistant-queue-list" role="listbox" aria-label="Inbox suggestions">
              {entries.map((entry) => {
                const isSelected = activeEntry?.id === entry.id;
                const proposal = entry.kind === "inbox" ? entry.proposal : null;
                if (entry.kind === "digest") {
                  const firstRow = sortedDigestRows[0];
                  const digestCount = digestItems.length;
                  return (
                    <button
                      key={entry.id}
                      ref={(el) => {
                        if (el) rowRefs.current.set(entry.id, el);
                        else rowRefs.current.delete(entry.id);
                      }}
                      type="button"
                      role="option"
                      aria-selected={isSelected}
                      className={`assistant-queue-row${isSelected ? " selected" : ""}`}
                      onClick={() => selectEntry(entry.id)}
                    >
                      <div className="assistant-queue-row-top">
                        <span className="assistant-kind-badge">Digest</span>
                        <span className="assistant-queue-age">{digestCount} unread</span>
                      </div>
                      <span className="assistant-queue-subject">
                        Stale Reads Digest ({digestCount})
                      </span>
                      {firstRow ? (
                        <span className="assistant-queue-preview">
                          {firstRow.threadSubject || digestGist(firstRow)}
                        </span>
                      ) : null}
                    </button>
                  );
                }

                if (entry.kind === "mcp") {
                  const mcpProposal = entry.mcpProposal;
                  const mcpAge = formatShortAge(mcpProposal.createdAt);
                  const mcpPreview =
                    mcpProposal.summary && mcpProposal.summary !== mcpProposal.title
                      ? mcpProposal.summary
                      : mcpProposal.reason && mcpProposal.reason !== mcpProposal.title
                        ? mcpProposal.reason
                        : null;
                  return (
                    <button
                      key={entry.id}
                      ref={(el) => {
                        if (el) rowRefs.current.set(entry.id, el);
                        else rowRefs.current.delete(entry.id);
                      }}
                      type="button"
                      role="option"
                      aria-selected={isSelected}
                      className={`assistant-queue-row${isSelected ? " selected" : ""}`}
                      onClick={() => selectEntry(entry.id)}
                    >
                      <div className="assistant-queue-row-top">
                        <span className="assistant-kind-badge">
                          {mcpProposal.kind === "send_draft" ? "Send Draft" : "Calendar Invite"}
                        </span>
                        {mcpAge ? <span className="assistant-queue-age">{mcpAge}</span> : null}
                      </div>
                      <span className="assistant-queue-subject">{mcpProposal.title}</span>
                      <span className="assistant-queue-sender">
                        {mcpProposal.clientName}
                        {showAccount ? ` · ${mcpProposal.accountId}` : ""}
                      </span>
                      {mcpPreview ? (
                        <span className="assistant-queue-preview">{mcpPreview}</span>
                      ) : null}
                    </button>
                  );
                }
                if (!proposal) return null;

                const sender = formatProposalParty(proposal);
                const shortAge = formatShortAge(proposal.threadLastReceivedAt);
                const deadline = proposal.payload.deadline?.trim();
                const subject = proposal.headline || proposal.threadSubject || "(No subject)";
                const preview = queueRowPreview(proposal);

                return (
                  <button
                    key={proposal.id}
                    ref={(el) => {
                      if (el) rowRefs.current.set(proposal.id, el);
                      else rowRefs.current.delete(proposal.id);
                    }}
                    type="button"
                    role="option"
                    aria-selected={isSelected}
                    className={`assistant-queue-row${isSelected ? " selected" : ""}`}
                    onClick={() => selectEntry(proposal.id)}
                  >
                    <div className="assistant-queue-row-top">
                      <span className="assistant-kind-badge">{proposalKindLabel(proposal)}</span>
                      {deadline ? <span className="assistant-deadline-badge">{deadline}</span> : null}
                      {shortAge ? <span className="assistant-queue-age">{shortAge}</span> : null}
                    </div>
                    <span className="assistant-queue-subject">{subject}</span>
                    <span className="assistant-queue-sender">
                      {sender.label}
                      {showAccount ? ` · ${proposal.accountId}` : ""}
                    </span>
                    {preview ? <span className="assistant-queue-preview">{preview}</span> : null}
                  </button>
                );
              })}
            </div>
          ) : (
            <p className="assistant-queue-empty">
              {!loaded ? "Loading…" : "No matching suggestions"}
            </p>
          )}
        </div>

        <div className="assistant-detail-pane" role="region" aria-label="Suggestion details">
          {!loaded ? (
            <p className="assistant-empty" role="status">Loading inbox assistants…</p>
          ) : visibleProposals.length === 0 && visibleMcpProposals.length === 0 ? (
            <div className="agent-empty">
              <h2>{accounts.length === 0 ? "No mail account connected" : "No pending suggestions"}</h2>
              <p>
                {accounts.length === 0
                  ? "Connect a mail account to run Inbox Assistants."
                  : <>Enable one or more assistants in the <strong>Assistants</strong> panel on the right and choose <strong>Run Now</strong> (or set a schedule) to review aging reads, handled threads, and unanswered emails. Nothing is archived or sent without your review.</>}
              </p>
            </div>
          ) : activeMcpProposal ? (
            <McpProposalDetail
              proposal={activeMcpProposal}
              busy={busy}
              showAccount={showAccount}
              onResolve={async (id, decision) =>
                controller.resolveMcpProposal
                  ? controller.resolveMcpProposal(id, decision)
                  : false
              }
              onOpenDraft={onOpenDraft}
            />
          ) : activeEntry?.id === DIGEST_ENTRY_ID ? (
            <StaleReadsDigestCard
              items={digestItems}
              selected
              busy={busy}
              showAccount={showAccount}
              handlers={digestHandlers}
              onSelect={() => setSelectedId(DIGEST_ENTRY_ID)}
            />
          ) : activeProposal ? (
            <AssistantProposalDetail
              proposal={activeProposal}
              busy={busy}
              showAccount={showAccount}
              aiConfigured={aiConfigured}
              onOpenThread={onOpenThread}
              onOpenTask={onOpenTask}
              onArchiveProposal={onArchiveProposal}
              onSaveToNoteAndArchive={onSaveToNoteAndArchive}
              onCreateTask={onCreateTask}
              onReopenTask={onReopenTask}
              onReviewDraft={onReviewDraft}
              onDismiss={(p) => { void controller.resolveProposal(p.id, "dismissed"); }}
              senderHygiene={senderHygiene}
            />
          ) : null}
        </div>

        <WorkspaceContextRail label="Assistants" onReturn={focusActiveRow}>
          {({ collapse }) => (
            <>
              <div className="context-section-header">
                <h2>Assistants</h2>
                <div className="assistant-rail-header-actions">
                  <span className="context-count">{enabledCount}/{snapshot.agents.length}</span>
                  <button
                    type="button"
                    className="btn-icon btn-icon-sm assistant-rail-collapse"
                    aria-label={`Hide Assistants (${formatShortcut("\\")})`}
                    title={`Hide assistants (${formatShortcut("\\")})`}
                    onClick={collapse}
                  >
                    <PanelRightClose size={ICON_SIZE.sm} aria-hidden="true" />
                  </button>
                </div>
              </div>

              <div className="assistant-config-list">
                {snapshot.agents.map((agent) => {
                  const running = snapshot.activeRuns.some((r) => r.agentId === agent.agentId);
                  const count = snapshot.proposals.filter((p) => p.agentId === agent.agentId).length;
                  const lastRun = agent.lastRun;
                  const failed = lastRun?.state === "failed";
                  const runDotState = running ? "running" : failed ? "failed" : lastRun ? "ok" : "idle";
                  const runCost = lastRun ? describeRunCost(lastRun, aiPrices, readAiCustomEndpointId()) : null;
                  const runStatusText = running
                    ? "Running…"
                    : lastRun
                      ? failed
                        ? `Failed: ${lastRun.error || "Run failed"}`
                        : `Ran ${formatRelativeRunTime(lastRun.finishedAt)} · ${lastRun.proposed} suggested${runCost ? ` · ${runCost.line}` : ""}`
                      : "Not run yet";
                  const runStatusTitle = lastRun
                    ? `Last run ${formatDateTime(new Date(lastRun.finishedAt * 1000))}, on ${lastRun.accountId ?? "all accounts"}: ${lastRun.scanned} scanned, ${lastRun.proposed} suggested${runCost ? ` · ${runCost.title}` : ""}`
                    : undefined;

                  return (
                    <article
                      className={`assistant-config-card${agent.enabled ? " enabled" : ""}`}
                      key={agent.agentId}
                      aria-label={agent.name}
                    >
                      <div className="assistant-config-head">
                        <strong>{agent.name}</strong>
                        <button
                          type="button"
                          role="switch"
                          aria-checked={agent.enabled}
                          aria-label={`${agent.enabled ? "Disable" : "Enable"} ${agent.name}`}
                          className={`assistant-switch${agent.enabled ? " checked" : ""}`}
                          disabled={busy}
                          onClick={() =>
                            void controller.updateConfig({
                              agentId: agent.agentId,
                              enabled: !agent.enabled,
                              ageDays: agent.ageDays,
                              maxThreadsPerRun: agent.maxThreadsPerRun,
                              includeStarred: agent.includeStarred,
                              accountId: agent.accountId,
                              scheduleHours: agent.scheduleHours,
                            })
                          }
                        >
                          <span className="assistant-switch-thumb" aria-hidden="true" />
                        </button>
                      </div>

                      <p className="agent-hint">{agent.description}</p>

                      <div className="assistant-config-chips">
                        <span className="assistant-config-chip">{formatScheduleLabel(agent.scheduleHours)}</span>
                        <span className="assistant-config-chip">&gt;{agent.ageDays}d</span>
                        <span className="assistant-config-chip">&le;{agent.maxThreadsPerRun}</span>
                        {count > 0 ? (
                          <button
                            type="button"
                            className={`assistant-count-badge assistant-count-filter${filterAgent === agent.agentId ? " selected" : ""}`}
                            aria-pressed={filterAgent === agent.agentId}
                            aria-label={`Filter by ${agent.name} (${count} suggestions)`}
                            onClick={() => setFilterAgent((curr) => (curr === agent.agentId ? "all" : agent.agentId))}
                          >
                            {count} pending
                          </button>
                        ) : null}
                      </div>

                      <p className={`assistant-run-status${failed ? " failed" : ""}`} title={runStatusTitle}>
                        <span className={`assistant-run-dot ${runDotState}`} aria-hidden="true" />
                        <span>{runStatusText}</span>
                      </p>

                      <div className="assistant-config-actions">
                        <button
                          type="button"
                          className="btn btn-sm"
                          disabled={busy || !snapshot.runnerEnabled || running}
                          aria-label={`Run ${agent.name} now`}
                          onClick={() => void controller.runAgent(agent.agentId)}
                        >
                          {running ? "Running…" : "Run Now"}
                        </button>
                        <button
                          type="button"
                          className="btn btn-sm"
                          disabled={busy}
                          aria-label={`Configure ${agent.name}`}
                          onClick={() => setEditingConfig(agent)}
                        >
                          <Settings2 size={ICON_SIZE.xs} aria-hidden="true" />
                          Configure…
                        </button>
                      </div>
                    </article>
                  );
                })}
              </div>
            </>
          )}
        </WorkspaceContextRail>
      </div>

      {editingConfig ? (
        <InboxAgentConfigModal
          config={editingConfig}
          accounts={accounts}
          busy={busy}
          onSave={controller.updateConfig}
          onClose={() => setEditingConfig(null)}
        />
      ) : null}
    </section>
  );
}
