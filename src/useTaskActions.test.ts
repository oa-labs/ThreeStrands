import { act, renderHook, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { mailClient } from "./data/client";
import type { MeetingProposal, TaskProposal, ThreadDetail, ThreadTask } from "./domain";
import type { ProposalSource } from "./useThreadIntelligence";
import { TASK_ATTACHMENTS_CHANGED } from "./taskAttachments";
import { useTaskActions } from "./useTaskActions";

function task(id: string, overrides: Partial<ThreadTask> = {}): ThreadTask {
  return {
    id, accountId: "you@example.com", threadId: null, sourceMessageId: null, subjectSnapshot: null, title: `Task ${id}`, notes: null,
    kind: "action", dueKind: "none", dueValue: null, timeZone: null, repeatIntervalDays: null, status: "open", completionSource: null,
    evidenceText: null, waitAfter: null, createdAt: "2026-10-01T00:00:00Z", updatedAt: "2026-10-01T00:00:00Z", completedAt: null, ...overrides,
  };
}

function renderActions(overrides: { taskAccountIds?: string[]; activeAccountId?: string | null; removeActionProposal?: ReturnType<typeof vi.fn> } = {}) {
  const setNotice = vi.fn();
  const removeActionProposal = overrides.removeActionProposal ?? vi.fn();
  const options = {
    correspondence: { replyWithFollowUp: vi.fn() }, setSelectedId: vi.fn(), setDetail: vi.fn(), taskAccountIds: [], activeAccountId: null,
    visibleDetail: null, selectedId: null, setNotice, setTaskRevision: vi.fn(), refreshTaskIndicators: vi.fn(async () => {}),
    updateActionProposal: vi.fn(), removeActionProposal,
    ...overrides,
  } as unknown as Parameters<typeof useTaskActions>[0];
  return { ...renderHook(() => useTaskActions(options)), setNotice, removeActionProposal };
}

const values = { title: "Draft the proposal", notes: null, kind: "action" as const, dueKind: "none" as const, dueValue: null, timeZone: null, repeatIntervalDays: null };

describe("useTaskActions: a new task for a caller", () => {
  afterEach(() => vi.restoreAllMocks());

  it("opens the editor for a goal and resolves with the task once it saves, keeping the goal", async () => {
    vi.spyOn(mailClient, "listGoals").mockResolvedValue([]);
    const createTask = vi.spyOn(mailClient, "createTask").mockResolvedValue(task("made", { goalId: "g1" }));
    const { result } = renderActions();
    let created!: Promise<ThreadTask | null>;
    act(() => { created = result.current.createTaskInEditor({ kind: "goal", goalId: "g1", accountId: "you@example.com" }); });
    expect(result.current.taskEditor).toMatchObject({ kind: "goal", goalId: "g1", accountId: "you@example.com" });
    expect(result.current.taskEditorAccountId).toBe("you@example.com");
    await act(async () => { await result.current.submitTaskEditor(values); });
    expect(createTask).toHaveBeenCalledWith({ accountId: "you@example.com", threadId: null, subjectSnapshot: null, ...values, goalId: "g1" });
    await expect(created).resolves.toMatchObject({ id: "made" });
    expect(result.current.taskEditor).toBeNull();
  });

  it("creates a workspace task for the only calendar account when there is no mail account", async () => {
    const createTask = vi.spyOn(mailClient, "createTask").mockResolvedValue(task("made", { accountId: "cal@example.com" }));
    const { result } = renderActions({ taskAccountIds: ["cal@example.com"] });
    await act(async () => { await result.current.createWorkspaceTask("Book the venue"); });
    expect(createTask).toHaveBeenCalledWith({ accountId: "cal@example.com", threadId: null, subjectSnapshot: null, title: "Book the venue", kind: "action" });
  });

  it("creates a workspace task for a chosen calendar account and rejects an unconnected one", async () => {
    const createTask = vi.spyOn(mailClient, "createTask").mockResolvedValue(task("made", { accountId: "cal@example.com" }));
    const { result } = renderActions({ taskAccountIds: ["you@example.com", "cal@example.com"] });
    await act(async () => { await result.current.createWorkspaceTask("Book the venue", "cal@example.com"); });
    expect(createTask).toHaveBeenCalledWith(expect.objectContaining({ accountId: "cal@example.com" }));
    await expect(result.current.createWorkspaceTask("Nope", "gone@example.com")).rejects.toThrow("Choose a connected account for this task");
    await expect(result.current.createWorkspaceTask("Nope")).rejects.toThrow("Choose an account before adding a task");
    expect(createTask).toHaveBeenCalledTimes(1);
  });

  it("asks to connect an account when no mail or calendar account can own a task", async () => {
    const createTask = vi.spyOn(mailClient, "createTask").mockResolvedValue(task("made"));
    const { result } = renderActions();
    await expect(result.current.createWorkspaceTask("Nope")).rejects.toThrow("Connect an account before adding a task");
    expect(createTask).not.toHaveBeenCalled();
  });

  it("respects a goal the user cleared in the form", async () => {
    vi.spyOn(mailClient, "listGoals").mockResolvedValue([]);
    const createTask = vi.spyOn(mailClient, "createTask").mockResolvedValue(task("made"));
    const { result } = renderActions();
    act(() => { void result.current.createTaskInEditor({ kind: "goal", goalId: "g1", accountId: "you@example.com" }); });
    await act(async () => { await result.current.submitTaskEditor({ ...values, goalId: null }); });
    expect(createTask).toHaveBeenCalledWith(expect.objectContaining({ goalId: null }));
  });

  it("opens the editor from a conversation, linked to it, and resolves null without creating anything on Cancel", async () => {
    const thread = { thread: { id: "th9", accountId: "you@example.com", subject: "Board deck" }, messages: [{ id: "m1", bodyText: "Can you send it?" }] } as unknown as ThreadDetail;
    vi.spyOn(mailClient, "getThread").mockResolvedValue(thread);
    vi.spyOn(mailClient, "listGoals").mockResolvedValue([]);
    const createTask = vi.spyOn(mailClient, "createTask").mockResolvedValue(task("made", { threadId: "th9" }));
    const { result } = renderActions();

    let cancelled!: Promise<ThreadTask | null>;
    act(() => { cancelled = result.current.createTaskInEditor({ kind: "conversation", threadId: "th9", accountId: "you@example.com" }); });
    await waitFor(() => expect(result.current.taskEditor).toMatchObject({ kind: "new" }));
    act(() => result.current.closeTaskEditor());
    await expect(cancelled).resolves.toBeNull();
    expect(createTask).not.toHaveBeenCalled();

    let saved!: Promise<ThreadTask | null>;
    act(() => { saved = result.current.createTaskInEditor({ kind: "conversation", threadId: "th9", accountId: "you@example.com" }); });
    await waitFor(() => expect(result.current.taskEditor).toMatchObject({ kind: "new" }));
    await act(async () => { await result.current.submitTaskEditor(values); });
    expect(createTask).toHaveBeenCalledWith(expect.objectContaining({ accountId: "you@example.com", threadId: "th9", sourceMessageId: "m1", subjectSnapshot: "Board deck" }));
    await expect(saved).resolves.toMatchObject({ id: "made" });
  });

  it("resolves null and says why when the conversation can't be read", async () => {
    vi.spyOn(mailClient, "getThread").mockRejectedValue(new Error("Not on this device"));
    const { result, setNotice } = renderActions();
    let pending!: Promise<ThreadTask | null>;
    act(() => { pending = result.current.createTaskInEditor({ kind: "conversation", threadId: "gone", accountId: "you@example.com" }); });
    await expect(pending).resolves.toBeNull();
    expect(setNotice).toHaveBeenCalledWith({ message: "Not on this device" });
  });

  it("removes the original sourceProposal when accepting a task derived from a range meeting", async () => {
    vi.spyOn(mailClient, "listGoals").mockResolvedValue([]);
    vi.spyOn(mailClient, "createTask").mockResolvedValue(task("made", { threadId: "th9" }));
    const thread = { thread: { id: "th9", accountId: "you@example.com", subject: "Planning" }, messages: [{ id: "m1", bodyText: "Let's meet in January." }] } as unknown as ThreadDetail;
    const source: ProposalSource = { key: "th9:rev1", threadId: "th9", revision: "rev1" };
    const sourceProposal: MeetingProposal = {
      type: "meeting", intent: "schedule", title: "Planning", participants: [], location: null,
      rawTimeLanguage: "in January", normalizedStart: null, normalizedEnd: null,
      searchRangeStart: "2027-01-01T00:00:00Z", searchRangeEnd: "2027-02-01T00:00:00Z",
      durationMinutes: 30, timeZone: null, confidence: 0.9,
      evidence: { sourceMessageId: "m1", excerpt: "Let's meet in January." },
    };
    const proposal: TaskProposal = {
      type: "task", kind: "action", title: "Schedule: Planning", notes: "Asked for “in January”",
      dueKind: "date", dueValue: "2026-12-22", timeZone: null, repeatIntervalDays: null,
      confidence: 0.9, evidence: sourceProposal.evidence,
    };
    const { result, removeActionProposal } = renderActions();
    act(() => result.current.setTaskEditor({ kind: "proposal", thread, source, index: 0, proposal, sourceProposal, intent: "accept" }));
    await act(async () => { await result.current.submitTaskEditor(values); });
    expect(removeActionProposal).toHaveBeenCalledWith(source, sourceProposal);
  });

  it("copies checked mail files onto a new task and announces the change, but never sends them on an edit", async () => {
    vi.spyOn(mailClient, "listGoals").mockResolvedValue([]);
    const createTask = vi.spyOn(mailClient, "createTask").mockResolvedValue(task("made", { threadId: "th9" }));
    const updateTask = vi.spyOn(mailClient, "updateTask").mockResolvedValue(task("existing"));
    const thread = { thread: { id: "th9", accountId: "you@example.com", subject: "Board deck" }, messages: [{ id: "m1", bodyText: "Can you send it?" }] } as unknown as ThreadDetail;
    const { result } = renderActions();
    const changed = vi.fn();
    window.addEventListener(TASK_ATTACHMENTS_CHANGED, changed);
    try {
      const selectedAttachments = [{ messageId: "m1", attachmentId: "guide" }];
      act(() => result.current.setTaskEditor({ kind: "new", thread }));
      await act(async () => { await result.current.submitTaskEditor({ ...values, selectedAttachments }); });
      expect(createTask).toHaveBeenCalledWith(expect.objectContaining({ attachments: selectedAttachments }));
      expect(changed).toHaveBeenCalledTimes(1);

      act(() => result.current.setTaskEditor({ kind: "edit", task: task("existing") }));
      await act(async () => { await result.current.submitTaskEditor({ ...values, selectedAttachments }); });
      expect(updateTask).toHaveBeenCalledTimes(1);
      const firstUpdate = updateTask.mock.calls[0];
      expect(firstUpdate).toBeDefined();
      if (!firstUpdate) throw new Error("expected update call");
      expect(firstUpdate[0]).not.toHaveProperty("selectedAttachments");
      expect(firstUpdate[0]).not.toHaveProperty("attachments");
      expect(changed).toHaveBeenCalledTimes(1);
    } finally {
      window.removeEventListener(TASK_ATTACHMENTS_CHANGED, changed);
    }
  });

  it("leaves the underlying suggestion in place when accepting a Remind Me task (index -1)", async () => {
    vi.spyOn(mailClient, "listGoals").mockResolvedValue([]);
    vi.spyOn(mailClient, "createTask").mockResolvedValue(task("made", { threadId: "th9" }));
    const thread = { thread: { id: "th9", accountId: "you@example.com", subject: "Planning" }, messages: [{ id: "m1", bodyText: "Thursday at 3?" }] } as unknown as ThreadDetail;
    const source: ProposalSource = { key: "th9:rev1", threadId: "th9", revision: "rev1" };
    const proposal: TaskProposal = {
      type: "task", kind: "action", title: "Reply with times: Planning", notes: "Asked for “Thursday at 3”",
      dueKind: "date", dueValue: "2026-12-22", timeZone: null, repeatIntervalDays: null,
      confidence: 0.9, evidence: { sourceMessageId: "m1", excerpt: "Thursday at 3?" },
    };
    const { result, removeActionProposal } = renderActions();
    act(() => result.current.setTaskEditor({ kind: "proposal", thread, source, index: -1, proposal, intent: "accept" }));
    await act(async () => { await result.current.submitTaskEditor(values); });
    expect(removeActionProposal).not.toHaveBeenCalled();
  });
});
