import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { mailClient } from "./data/client";
import type { InboxAgentProposal } from "./domain";
import { threadTask } from "./test/appHarness";
import { useInboxAssistantActions } from "./useInboxAssistantActions";

type Options = Parameters<typeof useInboxAssistantActions>[0];

const timestamp = "2026-11-01T00:00:00Z";
const summary: InboxAgentProposal = {
  id: "summary-proposal", agentId: "stale_reads", accountId: "reader@example.com",
  threadId: "summary-source", threadRevision: timestamp, threadSubject: "Trail Report",
  threadSender: "trail@example.com", threadLastReceivedAt: timestamp, threadSnippet: "Bridge repaired",
  threadUnread: false, threadStarred: false, kind: "archive_with_summary", state: "pending",
  headline: "Trail maintenance update", reason: "Older informational mail",
  payload: { summary: "The bridge reopened.", noteTitle: "Trail Report Summary" },
  evidence: [], createdAt: 100, updatedAt: 100,
};

function setup() {
  const options = {
    resolveProposal: vi.fn<Options["resolveProposal"]>().mockResolvedValue(true),
    resolveProposals: vi.fn<Options["resolveProposals"]>().mockResolvedValue(true),
    archiveThreads: vi.fn<Options["archiveThreads"]>().mockImplementation(async (ids) => ids),
    openNote: vi.fn<Options["openNote"]>(),
    openTaskEditor: vi.fn<Options["openTaskEditor"]>(),
    tasksChanged: vi.fn<Options["tasksChanged"]>().mockResolvedValue(undefined),
    openReplyDraft: vi.fn<Options["openReplyDraft"]>().mockResolvedValue(true),
    setNotice: vi.fn<Options["setNotice"]>(),
    splits: [],
    openThread: vi.fn(),
    openUnsubscribe: vi.fn(),
    openMute: vi.fn(),
    openSplit: vi.fn(),
  } satisfies Options;
  return { ...renderHook(() => useInboxAssistantActions(options)), options };
}

describe("useInboxAssistantActions", () => {
  afterEach(() => { cleanup(); vi.restoreAllMocks(); });

  it("waits for the archive, keeps a saved note after failure, and uses it on retry", async () => {
    vi.spyOn(mailClient, "findNoteByTitle").mockResolvedValue(null);
    const create = vi.spyOn(mailClient, "createNote").mockResolvedValue({
      id: "summary-note", title: "Trail Report Summary", body: "The bridge reopened.",
      dailyDate: null, createdAt: timestamp, updatedAt: timestamp, trashed: false, trashedAt: null,
    });
    const { result, options, rerender } = setup();
    let finishArchive!: (ids: string[]) => void;
    options.archiveThreads.mockReturnValueOnce(new Promise((resolve) => { finishArchive = resolve; }));

    const pending = result.current.saveProposalToNoteAndArchive(summary);
    await waitFor(() => expect(options.archiveThreads).toHaveBeenCalledWith([summary.threadId]));
    expect(options.resolveProposals).not.toHaveBeenCalled();
    rerender();
    await result.current.archiveProposal(summary);
    expect(options.archiveThreads).toHaveBeenCalledOnce();

    await act(async () => { finishArchive([]); await pending; });
    expect(options.resolveProposals).not.toHaveBeenCalled();
    const notice = options.setNotice.mock.lastCall?.[0];
    expect(notice?.message).toBe("Saved summary to note, but the conversation could not be archived");
    notice?.action?.run();
    expect(options.openNote).toHaveBeenCalledWith("summary-note");

    await act(async () => { await result.current.saveProposalToNoteAndArchive(summary); });
    expect(create).toHaveBeenCalledOnce();
    expect(options.resolveProposals).toHaveBeenCalledExactlyOnceWith([summary.id], "accepted");
    expect(options.setNotice.mock.lastCall?.[0].message).toBe("Saved summary to note and archived");
  });

  it("archives the selected sender's inbox conversations before accepting its suggestion", async () => {
    const { result, options } = setup();
    const proposal = { ...summary, id: "sender-hygiene", payload: { inboxThreadIds: ["mail-a", "mail-b", "mail-a"] } };
    act(() => { result.current.senderHygiene.onArchiveAll(proposal); });
    await waitFor(() => expect(options.resolveProposals).toHaveBeenCalledExactlyOnceWith([proposal.id], "accepted"));
    expect(options.archiveThreads).toHaveBeenCalledExactlyOnceWith(["mail-a", "mail-b"]);
  });

  it("resolves a task suggestion when the task editor saves", async () => {
    const thread = await mailClient.getThread("welcome");
    vi.spyOn(mailClient, "getThread").mockResolvedValue(thread);
    const { result, options } = setup();
    await act(async () => { await result.current.createTaskFromProposal(summary); });

    const editor = options.openTaskEditor.mock.lastCall?.[0];
    expect(editor).toMatchObject({ kind: "new", thread, initial: { title: summary.headline } });
    expect(options.resolveProposal).not.toHaveBeenCalled();
    if (editor?.kind === "new") editor.onSaved?.(threadTask());
    expect(options.resolveProposal).toHaveBeenCalledExactlyOnceWith(summary.id, "accepted");
  });

  it("accepts a draft suggestion only after opening the draft", async () => {
    const proposal = { ...summary, payload: { messageId: "source-message" } };
    const { result, options } = setup();
    options.openReplyDraft.mockResolvedValueOnce(false);
    await result.current.reviewProposalDraft(proposal, "Thanks for the update.");
    expect(options.openReplyDraft).toHaveBeenCalledWith("source-message", summary.accountId, "Thanks for the update.", "reply");
    expect(options.resolveProposal).not.toHaveBeenCalled();

    await result.current.reviewProposalDraft(proposal, "Thanks for the update.");
    expect(options.resolveProposal).toHaveBeenCalledExactlyOnceWith(proposal.id, "accepted");
  });

  it("opens replyAll for multi-recipient follow-ups and reply for single-recipient ones", async () => {
    const { result, options } = setup();
    const single: InboxAgentProposal = {
      ...summary, id: "fu-single", agentId: "unanswered_sent", kind: "draft_follow_up",
      payload: { messageId: "m-1", recipients: ["stan@example.com"] },
    };
    const multi: InboxAgentProposal = {
      ...summary, id: "fu-multi", agentId: "unanswered_sent", kind: "draft_follow_up",
      payload: { messageId: "m-2", recipients: ["stan@example.com", "ana@example.com"] },
    };

    await result.current.reviewProposalDraft(single, "Bumping this.");
    expect(options.openReplyDraft).toHaveBeenLastCalledWith("m-1", summary.accountId, "Bumping this.", "reply");
    await result.current.reviewProposalDraft(multi, "Bumping this.");
    expect(options.openReplyDraft).toHaveBeenLastCalledWith("m-2", summary.accountId, "Bumping this.", "replyAll");
  });

  it("prefills a waiting_for task when adding a waiting task from a follow-up proposal", async () => {
    const thread = await mailClient.getThread("welcome");
    vi.spyOn(mailClient, "getThread").mockResolvedValue(thread);
    const { result, options } = setup();
    const followUp: InboxAgentProposal = {
      ...summary, id: "fu-task", agentId: "unanswered_sent", kind: "draft_follow_up",
      headline: "Follow up with Stan",
    };

    await act(async () => { await result.current.createTaskFromProposal(followUp); });
    const editor = options.openTaskEditor.mock.lastCall?.[0];
    expect(editor).toMatchObject({ kind: "new", thread, initial: { title: "Follow up with Stan", kind: "waiting_for" } });
    if (editor?.kind === "new") editor.onSaved?.(threadTask());
    expect(options.resolveProposal).toHaveBeenCalledExactlyOnceWith(followUp.id, "accepted");
  });
});
