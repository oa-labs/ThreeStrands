import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "./App";
import { mailClient } from "./data/client";
import type { InboxAgentProposal } from "./domain";

vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: vi.fn(() => Promise.resolve()) }));

describe("Inbox Assistants wiring", () => {
  beforeEach(() => localStorage.clear());
  afterEach(() => { cleanup(); vi.restoreAllMocks(); });

  it("keeps the suggestion pending during and after a failed archive, then retries with the saved note", async () => {
    const start = "2026-11-01T00:00:00Z";
    const proposal: InboxAgentProposal = {
      id: "summary-proposal", agentId: "stale_reads", accountId: "reader@example.com",
      threadId: "summary-source", threadRevision: start, threadSubject: "Trail Report",
      threadSender: "trail@example.com", threadLastReceivedAt: start, threadSnippet: "Bridge repaired",
      threadUnread: false, threadStarred: false, kind: "archive_with_summary", state: "pending",
      headline: "Trail maintenance update", reason: "Older informational mail",
      payload: { summary: "The bridge reopened.", noteTitle: "Trail Report Summary", suggestSaveToNote: true },
      evidence: [], createdAt: 100, updatedAt: 100,
    };
    vi.spyOn(mailClient, "getInboxAgentsSnapshot").mockResolvedValue({
      runnerEnabled: true, agents: [], activeRuns: [], proposals: [proposal],
    });
    const accept = vi.spyOn(mailClient, "resolveInboxAgentProposal").mockResolvedValue(undefined);
    vi.spyOn(mailClient, "findNoteByTitle").mockResolvedValue(null);
    const create = vi.spyOn(mailClient, "createNote").mockResolvedValue({
      id: "summary-note", title: "Trail Report Summary", body: "The bridge reopened.",
      dailyDate: null, createdAt: start, updatedAt: start, trashed: false, trashedAt: null,
    });
    let rejectArchive!: (reason: Error) => void;
    const pending = new Promise<void>((_resolve, reject) => { rejectArchive = reject; });
    const archive = vi.spyOn(mailClient, "mutateThreads")
      .mockReturnValueOnce(pending)
      .mockResolvedValue(undefined);

    render(<App />);
    await screen.findByRole("region", { name: "Inbox" });
    fireEvent.keyDown(window, { key: "7" });
    const save = await screen.findByRole("button", { name: /Save to Notes? & Archive/i });
    fireEvent.click(save);
    await waitFor(() => expect(archive).toHaveBeenCalledOnce());
    expect(accept).not.toHaveBeenCalled();

    await act(async () => { rejectArchive(new Error("Archive failed")); });
    expect(await screen.findByText("Saved summary to note, but the conversation could not be archived")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Open Note" })).toBeInTheDocument();
    expect(accept).not.toHaveBeenCalled();

    fireEvent.click(save);
    expect(await screen.findByText("Saved summary to note and archived")).toBeInTheDocument();
    expect(create).toHaveBeenCalledOnce();
    expect(accept).toHaveBeenCalledExactlyOnceWith(proposal.id, "accepted");
  });

  const taskProposal = (taskId: string): InboxAgentProposal => ({
    id: "p-task",
    agentId: "resolved_and_expired",
    accountId: "demo@example.com",
    threadId: "welcome",
    threadRevision: "2026-11-15T00:00:00Z",
    threadSubject: "Trail map update",
    threadSender: "Alex Example <alex@example.com>",
    threadLastReceivedAt: "2026-11-15T00:00:00Z",
    threadSnippet: "Updated trail map attached",
    threadUnread: true,
    threadStarred: false,
    kind: "archive_as_resolved",
    state: "pending",
    headline: "Completed task \"Review the checklist\"",
    reason: "You marked the linked task done after this email arrived.",
    payload: { resolvedByKind: "task", resolvedById: taskId, taskCompletionSource: "user" },
    evidence: [{ kind: "task", id: taskId, label: "Review the checklist", excerpt: null }],
    createdAt: 102,
    updatedAt: 102,
  });

  async function showTaskProposal(taskId: string) {
    const snapshot = await mailClient.getInboxAgentsSnapshot();
    vi.spyOn(mailClient, "getInboxAgentsSnapshot").mockResolvedValue({ ...snapshot, proposals: [taskProposal(taskId)] });
    render(<App />);
    fireEvent.keyDown(window, { key: "7" });
    const workspace = await screen.findByRole("region", { name: "Inbox Assistants" });
    fireEvent.click(await within(workspace).findByRole("button", { name: "View Completed Task" }));
  }

  it("opens a proposal's linked personal task by reading it by id", async () => {
    const task = await mailClient.createTask({
      accountId: "demo@example.com", threadId: null, sourceMessageId: null, subjectSnapshot: null,
      title: "Review the checklist", notes: null, kind: "action",
    });
    await mailClient.setTaskStatus(task.id, "completed", "user");
    const getTask = vi.spyOn(mailClient, "getTask");
    await showTaskProposal(task.id);
    await waitFor(() => expect(getTask).toHaveBeenCalledWith(task.id));
    const editor = await screen.findByRole("dialog", { name: "Edit Task" });
    expect(within(editor).getByRole("textbox", { name: "Task" })).toHaveValue(task.title);
  });

  it("reports when a proposal's linked personal task is missing", async () => {
    vi.spyOn(mailClient, "getTask").mockResolvedValue(null);
    await showTaskProposal("missing-task");
    expect(await screen.findByText("The personal task is no longer available")).toBeInTheDocument();
  });

  it("opens Agents with shortcut 7, runs an assistant, surfaces suggestions in Mail context, and opens a reply draft for review", async () => {
    const createTask = vi.spyOn(mailClient, "createTask");
    render(<App />);

    // Open Agents workspace via shortcut 7
    await screen.findByRole("option", { name: /Welcome to ThreeStrands/ });
    fireEvent.keyDown(window, { key: "7" });
    const workspace = await screen.findByRole("region", { name: "Inbox Assistants" });

    // Run the Aging Reply Drafter directly from Agents
    const agingCard = within(workspace).getByRole("article", { name: "Aging Reply Drafter" });
    fireEvent.click(within(agingCard).getByRole("button", { name: "Run Aging Reply Drafter now" }));

    // A reply suggestion card appears in the queue
    const welcomeSuggestion = await within(workspace).findByRole("article", { name: "Welcome to ThreeStrands" });
    expect(within(welcomeSuggestion).getByRole("button", { name: "Review Draft" })).toBeInTheDocument();

    // Jump back to Mail and verify the context panel shows the active suggestion for the selected thread
    fireEvent.click(screen.getByRole("button", { name: "Inbox (1)" }));
    fireEvent.click(await screen.findByRole("option", { name: /Welcome to ThreeStrands/ }));
    const banner = await screen.findByRole("region", { name: "Inbox Assistant Suggestions" });
    fireEvent.click(within(banner).getByRole("button", { name: "Review Draft" }));

    // Draft opens for review in compose without creating personal tasks
    const composer = await screen.findByRole("dialog", { name: "Reply Message" });
    // Wait for the draft body itself, so the check below runs after the draft is in place.
    const body = await within(composer).findByRole("textbox", { name: "Message Body" });
    expect(body.textContent).toContain("Welcome to ThreeStrands");
    expect(createTask).not.toHaveBeenCalled();
  });
});
