import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AgentsWorkspace } from "./AgentsWorkspace";
import { mailClient } from "./data/client";
import { formatFullDate } from "./dateFormatting";
import type { Account, InboxAgentProposal, InboxAgentsSnapshot, ThreadDetail } from "./domain";
import type { McpProposal } from "./mcpSettings";
import type { SenderHygieneHandlers } from "./SenderHygieneActions";
import type { InboxAgentsController } from "./useInboxAgents";

const ACCOUNTS: Account[] = [
  {
    email: "you@example.com",
    displayName: "You",
    color: "#4285F4",
    status: "connected",
    provider: "gmail",
    labelModel: "gmailLabels",
    sortOrder: 0,
    connectedAt: "2026-11-01T00:00:00Z",
    lastSyncedAt: null,
    onThisDevice: true,
  },
];

function makeSnapshot(overrides?: Partial<InboxAgentsSnapshot>): InboxAgentsSnapshot {
  return {
    runnerEnabled: true,
    agents: [
      {
        agentId: "stale_reads",
        name: "Stale Reads Summarizer",
        description: "Summarizes aging reads.",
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
      {
        agentId: "resolved_and_expired",
        name: "Expired & Already-Handled Sweeper",
        description: "Spots resolved and expired mail.",
        enabled: false,
        ageDays: 7,
        maxThreadsPerRun: 15,
        includeStarred: false,
        accountId: null,
        scheduleHours: null,
        lastRun: null,
        recentRuns: [],
        updatedAt: 0,
      },
      {
        agentId: "aging_replies",
        name: "Aging Reply Drafter",
        description: "Drafts replies to aging emails.",
        enabled: true,
        ageDays: 3,
        maxThreadsPerRun: 10,
        includeStarred: true,
        accountId: null,
        scheduleHours: 24,
        lastRun: null,
        recentRuns: [],
        updatedAt: 0,
      },
    ],
    activeRuns: [],
    proposals: [
      {
        id: "p1",
        agentId: "stale_reads",
        accountId: "you@example.com",
        threadId: "t1",
        threadRevision: "2026-11-01T00:00:00Z",
        threadSubject: "Engineering Weekly",
        threadSender: "news@example.com",
        threadLastReceivedAt: "2026-11-01T00:00:00Z",
        threadSnippet: "Release notes",
        threadUnread: true,
        threadStarred: false,
        kind: "archive_with_summary",
        state: "pending",
        headline: "Summary of Engineering Weekly",
        reason: "Informational digest from 3 weeks ago.",
        payload: { summary: "• Key highlights", noteTitle: "Engineering Weekly", suggestSaveToNote: true },
        evidence: [],
        createdAt: 100,
        updatedAt: 100,
      },
      {
        id: "p2",
        agentId: "resolved_and_expired",
        accountId: "you@example.com",
        threadId: "t2",
        threadRevision: "2026-11-02T00:00:00Z",
        threadSubject: "Old Webinar",
        threadSender: "events@example.com",
        threadLastReceivedAt: "2026-11-02T00:00:00Z",
        threadSnippet: "Nov 10 webinar",
        threadUnread: true,
        threadStarred: false,
        kind: "archive_as_expired",
        state: "pending",
        headline: "Webinar on Nov 10 already passed",
        reason: "Event date passed.",
        payload: { expiredDate: "2026-11-10" },
        evidence: [],
        createdAt: 99,
        updatedAt: 99,
      },
      {
        id: "p3",
        agentId: "resolved_and_expired",
        accountId: "you@example.com",
        threadId: "t3",
        threadRevision: "2026-11-03T00:00:00Z",
        threadSubject: "Send Invoice",
        threadSender: "acct@example.com",
        threadLastReceivedAt: "2026-11-03T00:00:00Z",
        threadSnippet: "Please send invoice",
        threadUnread: false,
        threadStarred: false,
        kind: "archive_as_resolved",
        state: "pending",
        headline: "Completed task \"Send invoice\"",
        reason: "You marked the linked task \"Send invoice\" done after this email arrived.",
        payload: { resolvedByKind: "task", resolvedById: "task-1", taskCompletionSource: "user" },
        evidence: [{ kind: "task", id: "task-1", label: "Send invoice", excerpt: null }],
        createdAt: 98,
        updatedAt: 98,
      },
    ],
    ...overrides,
  };
}

function firstProposal(): InboxAgentProposal {
  const proposal = makeSnapshot().proposals[0];
  if (!proposal) throw new Error("expected a proposal");
  return proposal;
}

function makeController(
  snapshot: InboxAgentsSnapshot,
  extras: Partial<InboxAgentsController> = {},
): InboxAgentsController {
  return {
    snapshot,
    mcpProposals: [],
    loaded: true,
    busy: false,
    error: "",
    pendingCount: snapshot.proposals.length,
    refresh: vi.fn().mockResolvedValue(undefined),
    retryAiConfigSync: vi.fn(),
    toggleRunner: vi.fn().mockResolvedValue(true),
    updateConfig: vi.fn().mockResolvedValue(true),
    runAgent: vi.fn().mockResolvedValue(true),
    runEnabled: vi.fn().mockResolvedValue(true),
    resolveProposals: vi.fn().mockResolvedValue(true),
    resolveProposal: vi.fn().mockResolvedValue(true),
    resolveMcpProposal: vi.fn().mockResolvedValue(true),
    proposalsForThread: (tid) => snapshot.proposals.filter((p) => p.threadId === tid),
    ...extras,
  };
}

function makeMcpProposal(overrides: Partial<McpProposal> = {}): McpProposal {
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
    reason: "Weekly update",
    payloadJson: {
      draftId: "draft-1",
      from: "you@example.com",
      to: "alex@example.com",
      subject: "Hello",
      bodyText: "Hi Alex",
      attachmentNames: [],
      newRecipients: [],
    },
    resultJson: null,
    error: null,
    createdAt: "2026-12-20T12:00:00Z",
    updatedAt: "2026-12-20T12:00:00Z",
    expiresAt: "2026-12-27T12:00:00Z",
    resolvedAt: null,
    ...overrides,
  };
}

function hygieneHandlers(overrides: Partial<SenderHygieneHandlers> = {}): SenderHygieneHandlers {
  return {
    splits: [],
    onUnsubscribe: vi.fn(),
    onMute: vi.fn(),
    onNewSplit: vi.fn(),
    onArchiveAll: vi.fn(),
    ...overrides,
  };
}

function hygieneProposal(overrides: Partial<InboxAgentProposal["payload"]> = {}): InboxAgentProposal {
  return {
    id: "h1",
    agentId: "sender_hygiene",
    accountId: "you@example.com",
    threadId: "t-h1",
    threadRevision: "2026-11-20T00:00:00Z",
    threadSubject: "Weekend deals",
    threadSender: "Acme Deals <deals@acme.example>",
    threadLastReceivedAt: "2026-11-20T00:00:00Z",
    threadSnippet: "Save big",
    threadUnread: true,
    threadStarred: false,
    kind: "sender_hygiene",
    state: "pending",
    headline: "You usually skip Acme Deals",
    reason: "Dismissed 6 of 7 emails within a second; 4 unread emails older than 14 days.",
    payload: {
      senderEmail: "deals@acme.example",
      senderName: "Acme Deals",
      agingUnreadCount: 4,
      quickDismissCount: 6,
      dismissCount: 7,
      inboxThreadIds: ["t-h1", "t-h2", "t-h3"],
      recommendation: "unsubscribe",
      messageId: "m-h1",
      ...overrides,
    },
    evidence: [
      { kind: "thread", id: "t-h1", label: "Weekend deals", excerpt: "Save big" },
      { kind: "thread", id: "t-h2", label: "Flash sale", excerpt: "Today only" },
    ],
    createdAt: 120,
    updatedAt: 120,
  };
}

describe("AgentsWorkspace", () => {
  beforeEach(() => localStorage.clear());
  afterEach(() => { cleanup(); vi.restoreAllMocks(); });

  it("retries AI config sync and refreshes when clicking Try Again on the error banner", () => {
    const retryAiConfigSync = vi.fn();
    const controller = makeController(makeSnapshot(), {
      error: "Could not update AI settings for Inbox Assistants: db locked",
      retryAiConfigSync,
    });
    render(
      <AgentsWorkspace
        controller={controller}
        accounts={ACCOUNTS}
        accountId={null}
        onOpenThread={vi.fn()}
        onOpenTask={vi.fn()}
        onArchiveProposal={vi.fn()}
        onArchiveBatch={vi.fn()}
        onSaveToNoteAndArchive={vi.fn()}
        onCreateTask={vi.fn()}
        onReopenTask={vi.fn()}
        onReviewDraft={vi.fn()}
        onOpenAiSettings={vi.fn()}
        senderHygiene={hygieneHandlers()}
      />,
    );

    const alert = screen.getByRole("alert");
    expect(alert).toHaveTextContent("Inbox Assistants");
    fireEvent.click(within(alert).getByRole("button", { name: "Try Again" }));
    expect(retryAiConfigSync).toHaveBeenCalledTimes(1);
    expect(controller.refresh).toHaveBeenCalledTimes(1);
  });

  it("renders assistants, validates configuration modal, and supports batch safe archive & keyboard shortcuts", async () => {
    const controller = makeController(makeSnapshot());
    const onArchiveProposal = vi.fn();
    const onArchiveBatch = vi.fn();
    const onSaveToNoteAndArchive = vi.fn();
    const onOpenThread = vi.fn();

    render(
      <AgentsWorkspace
        controller={controller}
        accounts={ACCOUNTS}
        accountId={null}
        onOpenThread={onOpenThread}
        onOpenTask={vi.fn()}
        onArchiveProposal={onArchiveProposal}
        onArchiveBatch={onArchiveBatch}
        onSaveToNoteAndArchive={onSaveToNoteAndArchive}
        onCreateTask={vi.fn()}
        onReopenTask={vi.fn()}
        onReviewDraft={vi.fn()}
        onOpenAiSettings={vi.fn()}
        senderHygiene={hygieneHandlers()}
      />,
    );

    const heading = screen.getByRole("heading", { name: "Inbox Assistants" });
    expect(heading).toBeInTheDocument();
    const titleGroup = heading.closest(".agents-toolbar-title");
    expect(titleGroup).not.toBeNull();
    const eyebrow = titleGroup?.querySelector(".eyebrow");
    expect(eyebrow).toHaveTextContent("Assistants");
    expect(eyebrow?.querySelector(".account-scope-chip")).not.toBeNull();
    expect(titleGroup?.querySelector(".account-scope-chip")).not.toBeNull();
    const actionsGroup = titleGroup?.parentElement?.querySelector(".agents-toolbar-actions");
    expect(actionsGroup).not.toBeNull();
    for (const label of ["Run Enabled", "Pause All", "Refresh"]) {
      const btn = screen.getByRole("button", { name: label });
      expect(actionsGroup).toContainElement(btn);
      expect(titleGroup).not.toContainElement(btn);
    }
    expect(screen.getByRole("button", { name: "Archive All 2 Safe" })).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Archive All 2 Safe" }));
    expect(onArchiveBatch).toHaveBeenCalledTimes(1);
    const firstBatchCall = onArchiveBatch.mock.calls[0];
    if (!firstBatchCall) throw new Error("expected an archive batch call");
    expect(firstBatchCall[0]).toHaveLength(2);

    // Default sort is Priority: Already Handled (p3, Nov 3) -> Expired (p2, Nov 2) -> Stale Read (p1, Nov 1).
    const section = screen.getByRole("region", { name: "Inbox Assistants" });
    fireEvent.keyDown(section, { key: "e" });
    expect(onArchiveProposal).toHaveBeenCalledWith(expect.objectContaining({ id: "p3" }));

    fireEvent.keyDown(section, { key: "j" });
    fireEvent.keyDown(section, { key: "j" });
    fireEvent.keyDown(section, { key: "n" });
    expect(onSaveToNoteAndArchive).toHaveBeenCalledWith(expect.objectContaining({ id: "p1" }));

    // Configure modal layout, initial focus, validation, and save
    const configureBtn = screen.getByRole("button", { name: "Configure Stale Reads Summarizer" });
    fireEvent.click(configureBtn);
    const dialog = await screen.findByRole("dialog", { name: "Configure Stale Reads Summarizer" });
    expect(dialog.querySelector("form.modal-form")).not.toBeNull();
    expect(dialog.querySelector(".modal-form-actions")).not.toBeNull();
    expect(dialog.querySelectorAll(".modal-form-check")).toHaveLength(2);
    const ageInput = within(dialog).getByLabelText("Only Review Emails Older Than (Days)");
    expect(ageInput).toHaveFocus();

    fireEvent.change(ageInput, { target: { value: "0" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("1 and 365");
    expect(ageInput).toHaveValue(0);

    fireEvent.change(ageInput, { target: { value: "10" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(controller.updateConfig).toHaveBeenCalledWith(expect.objectContaining({ agentId: "stale_reads", ageDays: 10 })));
  });

  it("shows paused banner when runner is paused", () => {
    const controller = makeController(makeSnapshot({ runnerEnabled: false, proposals: [] }));
    render(
      <AgentsWorkspace
        controller={controller}
        accounts={ACCOUNTS}
        accountId={null}
        onOpenThread={vi.fn()}
        onOpenTask={vi.fn()}
        onArchiveProposal={vi.fn()}
        onArchiveBatch={vi.fn()}
        onSaveToNoteAndArchive={vi.fn()}
        onCreateTask={vi.fn()}
        onReopenTask={vi.fn()}
        onReviewDraft={vi.fn()}
        onOpenAiSettings={vi.fn()}
        senderHygiene={hygieneHandlers()}
      />,
    );
    expect(screen.getByText(/Inbox assistants are paused/)).toBeInTheDocument();
  });

  it("renders digestible stale read cards with takeaways, clean sender, deadline, optional Save to Notes, and Create Task", () => {
    const controller = makeController(makeSnapshot({
      proposals: [
        {
          id: "p-eo",
          agentId: "stale_reads",
          accountId: "you@example.com",
          threadId: "t-eo",
          threadRevision: "2026-11-17T00:00:00Z",
          threadSubject: "Member Leaders: Encourage Your EO Chapter to Participate in the EO Member Experience Survey",
          threadSender: "\"Entrepreneurs' Organization (EO)\" <memberengagement@eonetwork.org>",
          threadLastReceivedAt: "2026-11-17T00:00:00Z",
          threadSnippet: "2026-2027 survey open",
          threadUnread: true,
          threadStarred: false,
          kind: "archive_with_summary",
          state: "pending",
          headline: "EO Member Experience Survey open through Dec 16",
          reason: "This repetition should stay hidden on stale read cards.",
          payload: {
            takeaways: [
              "Encourage chapter members to complete the 2026–2027 Member Experience Survey.",
              "Area and Member Engagement Directors are asked to promote participation before renewal season.",
            ],
            deadline: "Dec 16",
            suggestSaveToNote: false,
          },
          evidence: [{ kind: "message", id: "m-eo", label: "EO Survey", excerpt: "is now open through 16 December." }],
          createdAt: 101,
          updatedAt: 101,
        },
        {
          id: "p-handled",
          agentId: "resolved_and_expired",
          accountId: "you@example.com",
          threadId: "t-handled",
          threadRevision: "2026-11-10T00:00:00Z",
          threadSubject: "Contract confirmation",
          threadSender: "partner@example.com",
          threadLastReceivedAt: "2026-11-10T00:00:00Z",
          threadSnippet: "Signed copy attached",
          threadUnread: false,
          threadStarred: false,
          kind: "archive_as_resolved",
          state: "pending",
          headline: "Contract already confirmed",
          reason: "You replied on another thread.",
          payload: { resolvedByKind: "thread", resolvedById: "t-reply" },
          evidence: [{ kind: "thread", id: "t-reply", label: "Re: Contract", excerpt: "Received, thank you." }],
          createdAt: 100,
          updatedAt: 100,
        },
      ],
    }));
    const onCreateTask = vi.fn();

    render(
      <AgentsWorkspace
        controller={controller}
        accounts={ACCOUNTS}
        accountId={null}
        onOpenThread={vi.fn()}
        onOpenTask={vi.fn()}
        onArchiveProposal={vi.fn()}
        onArchiveBatch={vi.fn()}
        onSaveToNoteAndArchive={vi.fn()}
        onCreateTask={onCreateTask}
        onReopenTask={vi.fn()}
        onReviewDraft={vi.fn()}
        onOpenAiSettings={vi.fn()}
        senderHygiene={hygieneHandlers()}
      />,
    );

    const eoCard = screen.getByRole("article", {
      name: "Member Leaders: Encourage Your EO Chapter to Participate in the EO Member Experience Survey",
    });
    expect(within(eoCard).getByRole("heading", { name: "EO Member Experience Survey open through Dec 16" })).toBeInTheDocument();
    expect(within(eoCard).getByText("Member Leaders: Encourage Your EO Chapter to Participate in the EO Member Experience Survey")).toBeInTheDocument();

    // Parsed clean display name without raw angle brackets, with raw email tooltip.
    const senderLabel = within(eoCard).getByText("Entrepreneurs' Organization (EO)");
    expect(senderLabel).toHaveAttribute("title", "memberengagement@eonetwork.org");
    expect(within(eoCard).queryByText(/memberengagement@eonetwork\.org/)).not.toBeInTheDocument();

    // Single connected account omits account email noise.
    expect(within(eoCard).queryByText("you@example.com")).not.toBeInTheDocument();

    // Takeaways list + deadline chip shown; redundant rationale and excerpt omitted.
    expect(within(eoCard).getByText("Deadline: Dec 16")).toBeInTheDocument();
    const bullets = within(eoCard).getAllByRole("listitem");
    expect(bullets).toHaveLength(2);
    expect(within(eoCard).queryByText("This repetition should stay hidden on stale read cards.")).not.toBeInTheDocument();
    expect(within(eoCard).queryByText("is now open through 16 December.")).not.toBeInTheDocument();

    // `suggestSaveToNote: false` omits Save to Notes & Archive; Create Task is wired.
    expect(within(eoCard).queryByRole("button", { name: "Save to Notes & Archive" })).not.toBeInTheDocument();
    fireEvent.click(within(eoCard).getByRole("button", { name: "Create Task" }));
    expect(onCreateTask).toHaveBeenCalledWith(expect.objectContaining({ id: "p-eo" }));

    // Selecting the handled item in the queue displays its reason and verbatim evidence in the detail pane.
    fireEvent.click(screen.getByRole("option", { name: /Contract already confirmed/ }));
    const handledCard = screen.getByRole("article", { name: "Contract confirmation" });
    expect(within(handledCard).getByText("You replied on another thread.")).toBeInTheDocument();
    expect(within(handledCard).getByText("Received, thank you.")).toBeInTheDocument();
  });

  it("shows proposal account only when viewing All Accounts with multiple connected accounts", () => {
    const primaryAccount = ACCOUNTS[0];
    if (!primaryAccount) throw new Error("expected an account");
    const twoAccounts: Account[] = [
      primaryAccount,
      { ...primaryAccount, email: "work@example.com", displayName: "Work", sortOrder: 1 },
    ];
    const snapshot = makeSnapshot({ proposals: [firstProposal()] });

    const { rerender } = render(
      <AgentsWorkspace
        controller={makeController(snapshot)}
        accounts={twoAccounts}
        accountId={null}
        onOpenThread={vi.fn()}
        onOpenTask={vi.fn()}
        onArchiveProposal={vi.fn()}
        onArchiveBatch={vi.fn()}
        onSaveToNoteAndArchive={vi.fn()}
        onCreateTask={vi.fn()}
        onReopenTask={vi.fn()}
        onReviewDraft={vi.fn()}
        onOpenAiSettings={vi.fn()}
        senderHygiene={hygieneHandlers()}
      />,
    );
    expect(within(screen.getByRole("article", { name: "Engineering Weekly" })).getByText("you@example.com")).toBeInTheDocument();

    rerender(
      <AgentsWorkspace
        controller={makeController(snapshot)}
        accounts={twoAccounts}
        accountId="you@example.com"
        onOpenThread={vi.fn()}
        onOpenTask={vi.fn()}
        onArchiveProposal={vi.fn()}
        onArchiveBatch={vi.fn()}
        onSaveToNoteAndArchive={vi.fn()}
        onCreateTask={vi.fn()}
        onReopenTask={vi.fn()}
        onReviewDraft={vi.fn()}
        onOpenAiSettings={vi.fn()}
        senderHygiene={hygieneHandlers()}
      />,
    );
    expect(within(screen.getByRole("article", { name: "Engineering Weekly" })).queryByText("you@example.com")).not.toBeInTheDocument();
  });

  it("formats task completion evidence, offers Reopen Task or Create Task appropriately, and guards Archive All Safe", () => {
    const onReopenTask = vi.fn();
    const onCreateTask = vi.fn();
    const onArchiveBatch = vi.fn();
    const completedIso = "2026-11-16T18:17:01.778288+00:00";
    const expectedDone = `Marked done ${formatFullDate(new Date(completedIso))}`;

    const snapshot = makeSnapshot({
      proposals: [
        {
          id: "p-task",
          agentId: "resolved_and_expired",
          accountId: "you@example.com",
          threadId: "t-task",
          threadRevision: "2026-11-15T00:00:00Z",
          threadSubject: "Re: Data Quality Resources",
          threadSender: "Carol Vance <carolyn@example.com>",
          threadLastReceivedAt: "2026-11-15T00:00:00Z",
          threadSnippet: "Guidance attached",
          threadUnread: true,
          threadStarred: false,
          kind: "archive_as_resolved",
          state: "pending",
          headline: "Completed task \"Review links\"",
          reason: "You marked the linked task \"Review links\" done after this email arrived.",
          payload: { resolvedByKind: "task", resolvedById: "task-99", taskCompletionSource: "user" },
          evidence: [{ kind: "task", id: "task-99", label: "Review links", excerpt: `Completed ${completedIso}` }],
          createdAt: 102,
          updatedAt: 102,
        },
        {
          id: "p-thread-resolved",
          agentId: "resolved_and_expired",
          accountId: "you@example.com",
          threadId: "t-other",
          threadRevision: "2026-11-14T00:00:00Z",
          threadSubject: "Water system quote",
          threadSender: "vendor@example.com",
          threadLastReceivedAt: "2026-11-14T00:00:00Z",
          threadSnippet: "Quote details",
          threadUnread: false,
          threadStarred: false,
          kind: "archive_as_resolved",
          state: "pending",
          headline: "Handled in another thread",
          reason: "Replied elsewhere.",
          payload: { resolvedByKind: "thread", resolvedById: "t-reply-2" },
          evidence: [{ kind: "thread", id: "t-reply-2", label: "Re: Quote", excerpt: "Confirmed" }],
          createdAt: 101,
          updatedAt: 101,
        },
        {
          id: "p-legacy-task",
          agentId: "resolved_and_expired",
          accountId: "you@example.com",
          threadId: "t-legacy",
          threadRevision: "2026-11-13T00:00:00Z",
          threadSubject: "Legacy item",
          threadSender: "legacy@example.com",
          threadLastReceivedAt: "2026-11-13T00:00:00Z",
          threadSnippet: "Legacy",
          threadUnread: false,
          threadStarred: false,
          kind: "archive_as_resolved",
          state: "pending",
          headline: "Completed task \"Old item\"",
          reason: "Legacy proposal without source metadata.",
          payload: { resolvedByKind: "task", resolvedById: "task-old" },
          evidence: [{ kind: "task", id: "task-old", label: "Old item", excerpt: null }],
          createdAt: 100,
          updatedAt: 100,
        },
        {
          id: "p-expired",
          agentId: "resolved_and_expired",
          accountId: "you@example.com",
          threadId: "t-exp",
          threadRevision: "2026-11-01T00:00:00Z",
          threadSubject: "Past workshop",
          threadSender: "events@example.com",
          threadLastReceivedAt: "2026-11-01T00:00:00Z",
          threadSnippet: "Workshop ended",
          threadUnread: false,
          threadStarred: false,
          kind: "archive_as_expired",
          state: "pending",
          headline: "Workshop already passed",
          reason: "Event date passed.",
          payload: { expiredDate: "2026-11-05" },
          evidence: [],
          createdAt: 99,
          updatedAt: 99,
        },
      ],
    });

    render(
      <AgentsWorkspace
        controller={makeController(snapshot)}
        accounts={ACCOUNTS}
        accountId={null}
        onOpenThread={vi.fn()}
        onOpenTask={vi.fn()}
        onArchiveProposal={vi.fn()}
        onArchiveBatch={onArchiveBatch}
        onSaveToNoteAndArchive={vi.fn()}
        onCreateTask={onCreateTask}
        onReopenTask={onReopenTask}
        onReviewDraft={vi.fn()}
        onOpenAiSettings={vi.fn()}
        senderHygiene={hygieneHandlers()}
      />,
    );

    // Task-linked card is selected first (newest rank-2 item); formats completion timestamp cleanly and offers Reopen Task.
    const taskCard = screen.getByRole("article", { name: "Re: Data Quality Resources" });
    expect(within(taskCard).getByText(expectedDone)).toBeInTheDocument();
    expect(within(taskCard).queryByText(/T18:17:01/)).not.toBeInTheDocument();
    expect(within(taskCard).queryByRole("button", { name: "Create Task" })).not.toBeInTheDocument();
    fireEvent.click(within(taskCard).getByRole("button", { name: "Reopen Task" }));
    expect(onReopenTask).toHaveBeenCalledWith(expect.objectContaining({ id: "p-task" }), "task-99");

    // Non-task cards offer Create Task when selected from the queue.
    fireEvent.click(screen.getByRole("option", { name: /Handled in another thread/ }));
    const threadCard = screen.getByRole("article", { name: "Water system quote" });
    fireEvent.click(within(threadCard).getByRole("button", { name: "Create Task" }));
    expect(onCreateTask).toHaveBeenCalledWith(expect.objectContaining({ id: "p-thread-resolved" }));

    fireEvent.click(screen.getByRole("option", { name: /Workshop already passed/ }));
    const expiredCard = screen.getByRole("article", { name: "Past workshop" });
    fireEvent.click(within(expiredCard).getByRole("button", { name: "Create Task" }));
    expect(onCreateTask).toHaveBeenCalledWith(expect.objectContaining({ id: "p-expired" }));

    // Batch safe archive includes only user-completed task + expired (excludes thread-resolved and legacy unknown source).
    fireEvent.click(screen.getByRole("button", { name: "Archive All 2 Safe" }));
    expect(onArchiveBatch).toHaveBeenCalledTimes(1);
    const firstBatchCall = onArchiveBatch.mock.calls[0];
    if (!firstBatchCall) throw new Error("expected an archive batch call");
    expect(firstBatchCall[0].map((p: { id: string }) => p.id)).toEqual(["p-task", "p-expired"]);
  });

  describe("Sender Hygiene suggestions", () => {
    function renderHygiene(proposal: InboxAgentProposal, handlers = hygieneHandlers(), extra: { onArchiveProposal?: () => void } = {}) {
      const snapshot = makeSnapshot({ proposals: [proposal] });
      const controller = makeController(snapshot);
      render(
        <AgentsWorkspace
          controller={controller}
          accounts={ACCOUNTS}
          accountId={null}
          onOpenThread={vi.fn()}
          onOpenTask={vi.fn()}
          onArchiveProposal={extra.onArchiveProposal ?? vi.fn()}
          onArchiveBatch={vi.fn()}
          onSaveToNoteAndArchive={vi.fn()}
          onCreateTask={vi.fn()}
          onReopenTask={vi.fn()}
          onReviewDraft={vi.fn()}
          onOpenAiSettings={vi.fn()}
          senderHygiene={handlers}
        />,
      );
      return { controller, card: screen.getByRole("article", { name: "Weekend deals" }) };
    }

    it("leads with Unsubscribe when the sender offers it and wires every action", () => {
      const handlers = hygieneHandlers();
      const proposal = hygieneProposal();
      const { controller, card } = renderHygiene(proposal, handlers);
      expect(within(card).getByText("Ignored Sender")).toBeInTheDocument();
      expect(within(card).getByText(proposal.reason)).toBeInTheDocument();
      expect(within(card).getByText("Flash sale")).toBeInTheDocument();
      expect(within(card).getByRole("button", { name: "Unsubscribe" })).toHaveClass("btn-primary");
      expect(within(card).getByRole("button", { name: "Mute…" })).not.toHaveClass("btn-primary");
      fireEvent.click(within(card).getByRole("button", { name: "Unsubscribe" }));
      fireEvent.click(within(card).getByRole("button", { name: "Mute…" }));
      fireEvent.click(within(card).getByRole("button", { name: "New Split…" }));
      fireEvent.click(within(card).getByRole("button", { name: "Archive 3 in Inbox" }));
      expect(handlers.onUnsubscribe).toHaveBeenCalledWith(proposal);
      expect(handlers.onMute).toHaveBeenCalledWith(proposal);
      expect(handlers.onNewSplit).toHaveBeenCalledWith(proposal);
      expect(handlers.onArchiveAll).toHaveBeenCalledWith(proposal);
      fireEvent.click(within(card).getByRole("button", { name: "Dismiss" }));
      expect(controller.resolveProposal).toHaveBeenCalledWith("h1", "dismissed");
    });

    it("leads with Mute and hides Unsubscribe and the bulk archive when they do not apply", () => {
      const { card } = renderHygiene(hygieneProposal({
        recommendation: "mute",
        messageId: undefined,
        inboxThreadIds: ["t-h1"],
      }));
      expect(within(card).queryByRole("button", { name: "Unsubscribe" })).toBeNull();
      expect(within(card).queryByRole("button", { name: /Archive \d+ in Inbox/ })).toBeNull();
      expect(within(card).getByRole("button", { name: "Mute…" })).toHaveClass("btn-primary");
    });

    it("shows the split that already sorts the sender instead of New Split", () => {
      const { card } = renderHygiene(hygieneProposal(), hygieneHandlers({
        splits: [{ id: "s1", accountId: "you@example.com", name: "Deals", matchKind: "domain", matchValue: "acme.example", sortOrder: 0, createdAt: "2026-11-01T00:00:00Z" }],
      }));
      expect(within(card).getByText("Sorted into Deals")).toBeInTheDocument();
      expect(within(card).queryByRole("button", { name: "New Split…" })).toBeNull();
    });

    it("never offers the safe batch archive, and e still archives the anchor conversation", () => {
      const first = hygieneProposal();
      const second = { ...hygieneProposal(), id: "h2", threadId: "t-other", threadSubject: "Other deals" };
      const onArchiveProposal = vi.fn();
      const snapshot = makeSnapshot({ proposals: [first, second] });
      render(
        <AgentsWorkspace
          controller={makeController(snapshot)}
          accounts={ACCOUNTS}
          accountId={null}
          onOpenThread={vi.fn()}
          onOpenTask={vi.fn()}
          onArchiveProposal={onArchiveProposal}
          onArchiveBatch={vi.fn()}
          onSaveToNoteAndArchive={vi.fn()}
          onCreateTask={vi.fn()}
          onReopenTask={vi.fn()}
          onReviewDraft={vi.fn()}
          onOpenAiSettings={vi.fn()}
          senderHygiene={hygieneHandlers()}
        />,
      );
      expect(screen.queryByRole("button", { name: /Archive All/ })).toBeNull();
      fireEvent.keyDown(screen.getByRole("region", { name: "Inbox Assistants" }), { key: "e" });
      expect(onArchiveProposal).toHaveBeenCalledWith(first);
    });
  });

  describe("3-column layout, sorting, rail, reply workbench, and thread preview", () => {
    function renderWorkspace(snapshot: InboxAgentsSnapshot, overrides: Partial<Parameters<typeof AgentsWorkspace>[0]> = {}) {
      const controller = makeController(snapshot);
      const { unmount } = render(
        <AgentsWorkspace
          controller={controller}
          accounts={ACCOUNTS}
          accountId={null}
          onOpenThread={vi.fn()}
          onOpenTask={vi.fn()}
          onArchiveProposal={vi.fn()}
          onArchiveBatch={vi.fn()}
          onSaveToNoteAndArchive={vi.fn()}
          onCreateTask={vi.fn()}
          onReopenTask={vi.fn()}
          onReviewDraft={vi.fn()}
          onOpenAiSettings={vi.fn()}
          senderHygiene={hygieneHandlers()}
          {...overrides}
        />,
      );
      return { controller, unmount };
    }

    it("supports sort order switching and filtering via queue select and right-rail pending pill", () => {
      const replyProposal: InboxAgentProposal = {
        ...firstProposal(),
        id: "p-reply",
        agentId: "aging_replies",
        threadId: "t-reply",
        threadSubject: "Re: Proposal",
        threadSender: "Alex <alex@example.com>",
        threadLastReceivedAt: "2026-11-04T00:00:00Z",
        kind: "draft_reply",
        headline: "Reply to Alex",
        reason: "Waiting on your answer.",
        payload: { replyDraft: "Hi Alex, sounds good." },
        createdAt: 50,
        updatedAt: 50,
      };
      const base = makeSnapshot();
      renderWorkspace({ ...base, proposals: [...base.proposals, replyProposal] });

      const queue = screen.getByRole("listbox", { name: "Inbox suggestions" });
      const sortSelect = screen.getByRole("combobox", { name: "Sort suggestions" });
      expect(sortSelect).toHaveValue("priority");
      expect(within(queue).getAllByRole("option").map((o) => o.textContent ?? "")[0]).toContain("Reply to Alex");

      fireEvent.change(sortSelect, { target: { value: "oldest" } });
      expect(within(queue).getAllByRole("option").map((o) => o.textContent ?? "")[0]).toContain("Summary of Engineering Weekly");

      fireEvent.change(sortSelect, { target: { value: "recent" } });
      expect(within(queue).getAllByRole("option").map((o) => o.textContent ?? "")[0]).toContain("Summary of Engineering Weekly");

      // Filter using the queue dropdown.
      const filterSelect = screen.getByRole("combobox", { name: "Filter by assistant" });
      fireEvent.change(filterSelect, { target: { value: "aging_replies" } });
      expect(within(queue).getAllByRole("option")).toHaveLength(1);

      // Reset to all, then filter via the right-rail pending pill.
      fireEvent.change(filterSelect, { target: { value: "all" } });
      expect(within(queue).getAllByRole("option")).toHaveLength(4);
      fireEvent.click(screen.getByRole("button", { name: "Filter by Stale Reads Summarizer (1 suggestions)" }));
      expect(within(queue).getAllByRole("option")).toHaveLength(1);
      expect(within(queue).getByRole("option")).toHaveTextContent("Summary of Engineering Weekly");
    });

    it("renders right-rail switches, chips, run status, and collapses/expands the rail", () => {
      const nowSec = Math.floor(Date.now() / 1000);
      const base = makeSnapshot();
      const agents = base.agents.map((agent, index) => {
        if (index === 0) return { ...agent, lastRun: { accountId: "alice@example.com", state: "completed" as const, error: null, scanned: 4, proposed: 1, finishedAt: nowSec - 1800, usageRecorded: false, usage: [] } };
        if (index === 1) return { ...agent, lastRun: { accountId: null, state: "failed" as const, error: "Provider timeout", scanned: 0, proposed: 0, finishedAt: nowSec - 60, usageRecorded: false, usage: [] } };
        return agent;
      });
      const { controller } = renderWorkspace({ ...base, agents });

      const staleCard = screen.getByRole("article", { name: "Stale Reads Summarizer" });
      expect(within(staleCard).getByText("Manual")).toBeInTheDocument();
      expect(within(staleCard).getByText(">7d")).toBeInTheDocument();
      expect(within(staleCard).getByText("≤15")).toBeInTheDocument();
      expect(within(staleCard).getByText(/Ran 30m ago · 1 suggested/)).toBeInTheDocument();
      // The tooltip names the account the run covered.
      expect(within(staleCard).getByText(/Ran 30m ago/).closest("p")).toHaveAttribute(
        "title",
        expect.stringMatching(/^Last run .+, on alice@example\.com: 4 scanned, 1 suggested$/),
      );

      const toggle = within(staleCard).getByRole("switch", { name: "Disable Stale Reads Summarizer" });
      expect(toggle).toHaveAttribute("aria-checked", "true");
      fireEvent.click(toggle);
      expect(controller.updateConfig).toHaveBeenCalledWith(expect.objectContaining({ agentId: "stale_reads", enabled: false }));

      const sweeperCard = screen.getByRole("article", { name: "Expired & Already-Handled Sweeper" });
      expect(within(sweeperCard).getByText("Failed: Provider timeout")).toBeInTheDocument();
      expect(within(sweeperCard).getByText("Failed: Provider timeout").closest("p")).toHaveAttribute(
        "title",
        expect.stringMatching(/, on all accounts: 0 scanned, 0 suggested$/),
      );

      // Collapse and expand the Assistants right rail.
      const hideButton = screen.getAllByRole("button", { name: "Hide Assistants" })[0];
      if (!hideButton) throw new Error("expected a Hide Assistants button");
      fireEvent.click(hideButton);
      expect(screen.queryByRole("complementary", { name: "Assistants" })).not.toBeInTheDocument();
      fireEvent.click(screen.getByRole("button", { name: "Show Assistants" }));
      expect(screen.getByRole("complementary", { name: "Assistants" })).toBeInTheDocument();
    });

    it("shows what the last run cost, says No AI cost, and shows nothing for runs before usage was tracked", () => {
      const nowSec = Math.floor(Date.now() / 1000);
      const run = { accountId: null, state: "completed" as const, error: null, scanned: 4, proposed: 1, finishedAt: nowSec - 1800 };
      const row = { provider: "openrouter", model: "m", requests: 2, inputTokens: 10_000, outputTokens: 2_300, reportedCostRequests: 2, reportedCostUsd: 0.03 };
      const base = makeSnapshot();
      const agents = base.agents.map((agent, index) => {
        if (index === 0) return { ...agent, lastRun: { ...run, usageRecorded: true, usage: [row] } };
        if (index === 1) return { ...agent, lastRun: { ...run, usageRecorded: true, usage: [] } };
        if (index === 2) return { ...agent, lastRun: { ...run, usageRecorded: true, usage: [{ ...row, provider: "custom", reportedCostRequests: 0, reportedCostUsd: 0 }] } };
        return agent;
      });
      const { unmount } = renderWorkspace({ ...base, agents });
      const status = (name: string) => within(screen.getByRole("article", { name })).getByText(/^Ran /).closest("p")!;
      expect(status("Stale Reads Summarizer")).toHaveTextContent("Ran 30m ago · 1 suggested · $0.03");
      expect(status("Stale Reads Summarizer")).toHaveAttribute("title", expect.stringMatching(/ · 12\.3K tokens · \$0\.03$/));
      expect(status("Expired & Already-Handled Sweeper")).toHaveTextContent("Ran 30m ago · 1 suggested · No AI cost");
      // No price: tokens only, never $0.00, and the hover text says where to enter one.
      expect(status("Aging Reply Drafter")).toHaveTextContent("Ran 30m ago · 1 suggested · 12.3K tokens");
      expect(status("Aging Reply Drafter")).not.toHaveTextContent("$");
      expect(status("Aging Reply Drafter")).toHaveAttribute("title", expect.stringContaining("Settings → AI Provider"));
      // A run from before usage was tracked shows no cost at all.
      unmount();
      renderWorkspace({ ...base, agents: base.agents.map((agent, index) => (index === 0 ? { ...agent, lastRun: { ...run, usageRecorded: false, usage: [] } } : agent)) });
      expect(status("Stale Reads Summarizer").textContent).toBe("Ran 30m ago · 1 suggested");
    });

    it("says all accounts in the last-run tooltip for an all-accounts run", () => {
      const base = makeSnapshot();
      const agents = base.agents.map((agent, index) =>
        index === 0
          ? { ...agent, lastRun: { accountId: null, state: "completed" as const, error: null, scanned: 2, proposed: 2, finishedAt: Math.floor(Date.now() / 1000) - 60, usageRecorded: false, usage: [] } }
          : agent,
      );
      renderWorkspace({ ...base, agents });
      const staleCard = screen.getByRole("article", { name: "Stale Reads Summarizer" });
      expect(within(staleCard).getByText(/Ran 1m ago/).closest("p")).toHaveAttribute(
        "title",
        expect.stringMatching(/, on all accounts: 2 scanned, 2 suggested$/),
      );
    });

    it("switches between Full Reply and Quick Check-In drafts and supports Create Task on replies", () => {
      const onReviewDraft = vi.fn();
      const onCreateTask = vi.fn();
      const replyProposal: InboxAgentProposal = {
        ...firstProposal(),
        id: "p-reply-2",
        agentId: "aging_replies",
        threadId: "t-reply-2",
        threadSubject: "Re: AI Log Insights",
        threadSender: "Brian Anderson <brian@example.com>",
        threadLastReceivedAt: "2026-10-20T00:00:00Z",
        kind: "draft_reply",
        headline: "Re: AI Log Insights",
        reason: "Brian asked for a sample summary.",
        payload: {
          replyDraft: "Hi Brian, I will send the sample summary today.",
          gentleOutDraft: "Hi Brian, sorry for the delay — is this still on your radar?",
        },
        createdAt: 200,
        updatedAt: 200,
      };
      renderWorkspace(makeSnapshot({ proposals: [replyProposal] }), { onReviewDraft, onCreateTask });

      expect(screen.getByText("Hi Brian, I will send the sample summary today.")).toBeInTheDocument();
      fireEvent.click(screen.getByRole("button", { name: "Quick Check-In" }));
      expect(screen.getByText("Hi Brian, sorry for the delay — is this still on your radar?")).toBeInTheDocument();

      fireEvent.click(screen.getByRole("button", { name: "Review Quick Check-In" }));
      expect(onReviewDraft).toHaveBeenCalledWith(
        expect.objectContaining({ id: "p-reply-2" }),
        "Hi Brian, sorry for the delay — is this still on your radar?",
      );

      fireEvent.click(screen.getByRole("button", { name: "Create Task" }));
      expect(onCreateTask).toHaveBeenCalledWith(expect.objectContaining({ id: "p-reply-2" }));
    });

    it("renders inline conversation preview, expands older messages, summarizes on demand, and handles getThread errors", async () => {
      localStorage.setItem("threestrands.settings.ai.provider", "openai");
      localStorage.setItem("threestrands.settings.ai.model", "gpt-4o");
      const detail: ThreadDetail = {
        thread: {
          id: "t-preview",
          providerThreadId: "pt-preview",
          subject: "Q4 Planning",
          snippet: "Let's finalize dates",
          participants: ["Alice <alice@example.com>", "You <you@example.com>"],
          lastMessageAt: "2026-11-20T12:00:00Z",
          lastReceivedAt: "2026-11-20T12:00:00Z",
          unread: true,
          starred: false,
          archived: false,
          trashed: false,
          labels: ["INBOX"],
          accountId: "you@example.com",
          summary: null,
          summaryGeneratedAt: null,
          summaryRevision: null,
          hasAttachments: false,
        },
        messages: [
          {
            id: "m1",
            threadId: "t-preview",
            sender: "You <you@example.com>",
            recipients: ["Alice <alice@example.com>"],
            sentAt: "2026-11-18T10:00:00Z",
            bodyHtml: "",
            bodyText: "Initial Q4 timeline proposal.",
            unread: false,
            attachments: [],
          },
          {
            id: "m2",
            threadId: "t-preview",
            sender: "Alice <alice@example.com>",
            recipients: ["You <you@example.com>"],
            sentAt: "2026-11-20T12:00:00Z",
            bodyHtml: "",
            bodyText: "Looks good — can we move kickoff to Monday?",
            unread: true,
            attachments: [],
          },
        ],
      };

      const getThreadSpy = vi.spyOn(mailClient, "getThread").mockResolvedValue(detail);
      const summarizeSpy = vi.spyOn(mailClient, "summarizeThread").mockResolvedValue({
        summary: "You proposed a Q4 timeline; Alice asked to move kickoff to Monday.",
        generatedAt: "2026-11-28T12:00:00Z",
        revision: "2026-11-20T12:00:00Z",
      });

      const proposal: InboxAgentProposal = {
        ...firstProposal(),
        id: "p-preview",
        threadId: "t-preview",
        threadSubject: "Q4 Planning",
        threadSnippet: "Fallback snippet",
      };
      renderWorkspace(makeSnapshot({ proposals: [proposal] }));

      const preview = await screen.findByRole("region", { name: "Conversation Preview" });
      expect(within(preview).getByText("2 messages · 1:1")).toBeInTheDocument();
      expect(within(preview).getByText("Looks good — can we move kickoff to Monday?")).toBeInTheDocument();

      // Earlier message starts collapsed and expands on click.
      const earlierBtn = within(preview).getByRole("button", { name: /You.*Initial Q4 timeline proposal\./ });
      expect(earlierBtn).toHaveAttribute("aria-expanded", "false");
      fireEvent.click(earlierBtn);
      expect(within(preview).getByText("Initial Q4 timeline proposal.")).toBeInTheDocument();

      // On-demand summary populates the summary callout.
      fireEvent.click(within(preview).getByRole("button", { name: "Summarize Thread" }));
      await waitFor(() => expect(summarizeSpy).toHaveBeenCalledWith("t-preview", "openai", "gpt-4o", null, "default"));
      expect(await within(preview).findByText("You proposed a Q4 timeline; Alice asked to move kickoff to Monday.")).toBeInTheDocument();

      // Graceful fallback when getThread rejects: no alert, shows fallback snippet.
      cleanup();
      getThreadSpy.mockRejectedValueOnce(new Error("Thread not found"));
      renderWorkspace(makeSnapshot({ proposals: [proposal] }));
      await waitFor(() => expect(screen.getByText("Fallback snippet")).toBeInTheDocument());
      expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    });
  });

  it("ignores archive (e) and opens follow-up draft (r) on draft_follow_up proposals", () => {
    const onArchiveProposal = vi.fn();
    const onReviewDraft = vi.fn();
    const followUp: InboxAgentProposal = {
      ...firstProposal(),
      id: "fu-1",
      agentId: "unanswered_sent",
      kind: "draft_follow_up",
      threadSender: "Stan <stan@example.com>",
      headline: "Follow up with Stan",
      payload: {
        messageId: "m-own",
        replyDraft: "Checking in on Tuesday.",
        consecutiveOwnCount: 2,
        recipients: ["Stan <stan@example.com>", "Ana <ana@example.com>"],
      },
    };
    const controller = makeController(makeSnapshot({ proposals: [followUp] }));
    render(
      <AgentsWorkspace
        controller={controller}
        accounts={ACCOUNTS}
        accountId={null}
        onOpenThread={vi.fn()}
        onOpenTask={vi.fn()}
        onArchiveProposal={onArchiveProposal}
        onArchiveBatch={vi.fn()}
        onSaveToNoteAndArchive={vi.fn()}
        onCreateTask={vi.fn()}
        onReopenTask={vi.fn()}
        onReviewDraft={onReviewDraft}
        onOpenAiSettings={vi.fn()}
        senderHygiene={hygieneHandlers()}
      />,
    );
    const region = screen.getByRole("region", { name: "Inbox Assistants" });
    expect(screen.getAllByText("Follow Up #2").length).toBeGreaterThanOrEqual(1);
    expect(screen.getAllByText("To: Stan, Ana").length).toBeGreaterThanOrEqual(1);
    fireEvent.keyDown(region, { key: "e" });
    expect(onArchiveProposal).not.toHaveBeenCalled();
    fireEvent.keyDown(region, { key: "r" });
    expect(onReviewDraft).toHaveBeenCalledWith(followUp, "Checking in on Tuesday.");
  });

  it("shows connected-assistant proposals in one queue with safe j/k, x, e, and Enter handling", async () => {
    const resolveMcpProposal = vi.fn().mockResolvedValue(true);
    const onArchiveProposal = vi.fn();
    const onOpenThread = vi.fn();
    const mcpSend = makeMcpProposal();
    const mcpCalendar = makeMcpProposal({
      id: "mcp-2",
      kind: "calendar_create",
      title: "Send invitation: Planning",
      summary: "A staged invitation",
      payloadJson: {
        tool: "create_event",
        accountId: "you@example.com",
        calendarId: "calendar-1",
        title: "Planning",
        start: "2026-12-28T15:00:00Z",
        end: "2026-12-28T16:00:00Z",
        location: "Room 4",
        descriptionText: "Bring the roadmap.",
        attendees: ["alex@example.com"],
      },
    });
    const controller = makeController(makeSnapshot({ proposals: [firstProposal()] }), {
      mcpProposals: [mcpSend, mcpCalendar],
      resolveMcpProposal,
    });
    render(
      <AgentsWorkspace
        controller={controller}
        accounts={ACCOUNTS}
        accountId={null}
        onOpenThread={onOpenThread}
        onOpenTask={vi.fn()}
        onArchiveProposal={onArchiveProposal}
        onArchiveBatch={vi.fn()}
        onSaveToNoteAndArchive={vi.fn()}
        onCreateTask={vi.fn()}
        onReopenTask={vi.fn()}
        onReviewDraft={vi.fn()}
        onOpenAiSettings={vi.fn()}
        senderHygiene={hygieneHandlers()}
      />,
    );

    const queue = screen.getByRole("listbox", { name: "Inbox suggestions" });
    expect(within(queue).getAllByRole("option")).toHaveLength(3);
    const sendRow = within(queue).getByRole("option", { name: /Send draft: Hello/ });
    expect(sendRow).toHaveTextContent("Send Draft");
    expect(sendRow).toHaveTextContent("Claude Desktop");
    const calendarRow = within(queue).getByRole("option", { name: /Send invitation: Planning/ });
    expect(calendarRow).toHaveTextContent("Calendar Invite");

    const filterSelect = screen.getByRole("combobox", { name: "Filter by assistant" });
    expect(within(filterSelect).getByRole("option", { name: "All Suggestions (3)" })).toBeInTheDocument();
    expect(within(filterSelect).getByRole("option", { name: "Connected Assistants (2)" })).toBeInTheDocument();

    const section = screen.getByRole("region", { name: "Inbox Assistants" });
    const detail = screen.getByRole("region", { name: "Suggestion details" });

    // j moves from the built-in suggestion onto the MCP send proposal.
    fireEvent.keyDown(section, { key: "j" });
    expect(within(detail).getByText("Send draft: Hello")).toBeInTheDocument();
    expect(within(detail).getByRole("button", { name: "Send" })).toBeInTheDocument();

    // e and Enter never approve or send an MCP proposal.
    fireEvent.keyDown(section, { key: "e" });
    fireEvent.keyDown(section, { key: "Enter" });
    expect(resolveMcpProposal).not.toHaveBeenCalled();
    expect(onArchiveProposal).not.toHaveBeenCalled();
    expect(onOpenThread).not.toHaveBeenCalled();

    // j/k and arrows keep moving through the unified queue.
    fireEvent.keyDown(section, { key: "j" });
    expect(within(detail).getByText("Send invitation: Planning")).toBeInTheDocument();
    fireEvent.keyDown(section, { key: "ArrowUp" });
    expect(within(detail).getByText("Send draft: Hello")).toBeInTheDocument();
    fireEvent.keyDown(section, { key: "k" });
    expect(within(detail).queryByText("Send draft: Hello")).not.toBeInTheDocument();
    fireEvent.keyDown(section, { key: "ArrowDown" });
    expect(within(detail).getByText("Send draft: Hello")).toBeInTheDocument();

    // x declines the selected MCP proposal.
    fireEvent.keyDown(section, { key: "x" });
    expect(resolveMcpProposal).toHaveBeenCalledTimes(1);
    expect(resolveMcpProposal).toHaveBeenCalledWith("mcp-1", "declined");

    // The Connected Assistants filter shows only MCP proposals.
    fireEvent.change(filterSelect, { target: { value: "connected_assistants" } });
    expect(within(queue).getAllByRole("option")).toHaveLength(2);
    fireEvent.change(filterSelect, { target: { value: "all" } });
    expect(within(queue).getAllByRole("option")).toHaveLength(3);
    await Promise.resolve();
  });

  it("shows only the empty state when both queues are empty, and MCP detail otherwise", () => {
    const renderWith = (mcpProposals: McpProposal[]) =>
      render(
        <AgentsWorkspace
          controller={makeController(makeSnapshot({ proposals: [] }), { mcpProposals })}
          accounts={ACCOUNTS}
          accountId={null}
          onOpenThread={vi.fn()}
          onOpenTask={vi.fn()}
          onArchiveProposal={vi.fn()}
          onArchiveBatch={vi.fn()}
          onSaveToNoteAndArchive={vi.fn()}
          onCreateTask={vi.fn()}
          onReopenTask={vi.fn()}
          onReviewDraft={vi.fn()}
          onOpenAiSettings={vi.fn()}
          senderHygiene={hygieneHandlers()}
        />,
      );

    const { unmount } = renderWith([]);
    expect(screen.getByRole("heading", { name: "No pending suggestions" })).toBeInTheDocument();
    unmount();

    renderWith([makeMcpProposal()]);
    expect(screen.queryByRole("heading", { name: "No pending suggestions" })).not.toBeInTheDocument();
    const detail = screen.getByRole("region", { name: "Suggestion details" });
    expect(within(detail).getByText("Send draft: Hello")).toBeInTheDocument();
  });

  it("opens the composer draft after Edit in Composer resolves in the workspace", async () => {
    const resolveMcpProposal = vi.fn().mockResolvedValue(true);
    const onOpenDraft = vi.fn();
    render(
      <AgentsWorkspace
        controller={makeController(makeSnapshot({ proposals: [] }), {
          mcpProposals: [makeMcpProposal()],
          resolveMcpProposal,
        })}
        accounts={ACCOUNTS}
        accountId={null}
        onOpenThread={vi.fn()}
        onOpenTask={vi.fn()}
        onArchiveProposal={vi.fn()}
        onArchiveBatch={vi.fn()}
        onSaveToNoteAndArchive={vi.fn()}
        onCreateTask={vi.fn()}
        onReopenTask={vi.fn()}
        onReviewDraft={vi.fn()}
        onOpenAiSettings={vi.fn()}
        senderHygiene={hygieneHandlers()}
        onOpenDraft={onOpenDraft}
      />,
    );
    const detail = screen.getByRole("region", { name: "Suggestion details" });
    fireEvent.click(within(detail).getByRole("button", { name: "Edit in Composer" }));
    await waitFor(() => expect(resolveMcpProposal).toHaveBeenCalledWith("mcp-1", "edit_in_composer"));
    await waitFor(() => expect(onOpenDraft).toHaveBeenCalledWith("draft-1"));
  });

  it("ignores x hotkey for MCP proposals when busy and renders a single alert with the backend reason", async () => {
    const resolveMcpProposal = vi.fn().mockResolvedValue(false);
    const { rerender } = render(
      <AgentsWorkspace
        controller={makeController(makeSnapshot({ proposals: [] }), {
          busy: true,
          mcpProposals: [makeMcpProposal()],
          resolveMcpProposal,
        })}
        accounts={ACCOUNTS}
        accountId={null}
        onOpenThread={vi.fn()}
        onOpenTask={vi.fn()}
        onArchiveProposal={vi.fn()}
        onArchiveBatch={vi.fn()}
        onSaveToNoteAndArchive={vi.fn()}
        onCreateTask={vi.fn()}
        onReopenTask={vi.fn()}
        onReviewDraft={vi.fn()}
        onOpenAiSettings={vi.fn()}
        senderHygiene={hygieneHandlers()}
        onOpenDraft={vi.fn()}
      />,
    );
    fireEvent.keyDown(screen.getByRole("region", { name: "Inbox Assistants" }), { key: "x" });
    expect(resolveMcpProposal).not.toHaveBeenCalled();

    rerender(
      <AgentsWorkspace
        controller={makeController(makeSnapshot({ proposals: [] }), {
          busy: false,
          error: "Draft revision no longer matches.",
          mcpProposals: [makeMcpProposal()],
          resolveMcpProposal,
        })}
        accounts={ACCOUNTS}
        accountId={null}
        onOpenThread={vi.fn()}
        onOpenTask={vi.fn()}
        onArchiveProposal={vi.fn()}
        onArchiveBatch={vi.fn()}
        onSaveToNoteAndArchive={vi.fn()}
        onCreateTask={vi.fn()}
        onReopenTask={vi.fn()}
        onReviewDraft={vi.fn()}
        onOpenAiSettings={vi.fn()}
        senderHygiene={hygieneHandlers()}
        onOpenDraft={vi.fn()}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Don't Send" }));
    await waitFor(() => expect(resolveMcpProposal).toHaveBeenCalledWith("mcp-1", "declined"));
    const alerts = screen.getAllByRole("alert");
    expect(alerts).toHaveLength(1);
    expect(alerts[0]).toHaveTextContent("Draft revision no longer matches.");
  });
});
