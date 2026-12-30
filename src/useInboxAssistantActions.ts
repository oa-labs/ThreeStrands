import { useCallback, useMemo, useRef } from "react";
import { mailClient } from "./data/client";
import type { InboxAgentProposal } from "./domain";
import { errorMessage, logBackgroundFailure } from "./errors";
import { formatProposalNoteBody } from "./inboxAssistantCard";
import { markdownEntityLink } from "./noteEntities";
import { notesChanged } from "./noteMutations";
import type { SenderHygieneHandlers } from "./SenderHygieneActions";
import type { SenderTarget } from "./SenderSections";
import type { InboxAgentsController } from "./useInboxAgents";
import type { Notice } from "./useNotice";
import type { TaskEditorState } from "./useTaskActions";

type Options = Pick<InboxAgentsController, "resolveProposal" | "resolveProposals"> & {
  archiveThreads(ids: string[]): Promise<readonly string[] | undefined>;
  openNote(id: string): void;
  openTaskEditor(state: Extract<TaskEditorState, { kind: "new" | "edit" }>): void;
  tasksChanged(): Promise<void>;
  openReplyDraft(messageId: string, accountId: string, draftText: string, mode?: "reply" | "replyAll"): Promise<boolean>;
  setNotice(notice: Notice): void;
  splits: SenderHygieneHandlers["splits"];
  openThread(threadId: string): void;
  openUnsubscribe(messageId: string, proposalId: string): void;
  openMute(target: SenderTarget, threadIds: string[], proposalId: string): void;
  openSplit(target: SenderTarget, proposalId: string): void;
};

function senderTarget(proposal: InboxAgentProposal): SenderTarget {
  const email = proposal.payload.senderEmail ?? "";
  return { accountId: proposal.accountId, email, name: proposal.payload.senderName ?? email };
}

/** One instance serves both the Agents workspace and suggestions in Mail. */
export function useInboxAssistantActions({
  resolveProposal, resolveProposals, archiveThreads, openNote, openTaskEditor, tasksChanged,
  openReplyDraft, setNotice, splits, openThread, openUnsubscribe, openMute, openSplit,
}: Options) {
  const assistantArchiveInProgress = useRef(false);
  // Keep the saved note available when the archive or proposal update needs a retry.
  const savedAssistantNotes = useRef(new Map<string, string>());
  const archiveAssistantProposals = useCallback(async (
    proposals: InboxAgentProposal[],
    { threadIds = proposals.map((p) => p.threadId), summary }: {
      threadIds?: string[];
      summary?: InboxAgentProposal;
    } = {},
  ) => {
    if (proposals.length === 0 || assistantArchiveInProgress.current) return;
    assistantArchiveInProgress.current = true;
    let noteId: string | undefined;
    try {
      if (summary) {
        noteId = savedAssistantNotes.current.get(summary.id);
        if (!noteId) {
          let base = (summary.payload.noteTitle || summary.threadSubject || "Email summary")
            .replace(/[[\]|]/g, " ")
            .replace(/\s+/g, " ")
            .trim()
            .slice(0, 100);
          if (!base || /^\d{4}-\d{2}-\d{2}$/.test(base)) base = `Summary - ${base || "Email"}`;
          let title = base;
          let copy = 1;
          while (await mailClient.findNoteByTitle(title)) title = `${base} (${++copy})`;
          const link = markdownEntityLink(summary.threadSubject || "Source conversation", {
            version: 1,
            kind: "conversation",
            id: summary.threadId,
            account: summary.accountId,
          });
          const note = await mailClient.createNote(title, `${formatProposalNoteBody(summary)}\n\nSource: ${link}\n`);
          noteId = note.id;
          savedAssistantNotes.current.set(summary.id, noteId);
          void notesChanged(noteId, { kind: "saved", note, previous: null }).catch(logBackgroundFailure("Saved summary note refresh"));
        }
      }

      const ids = [...new Set(threadIds)];
      const archived = ids.length > 0 && (await archiveThreads(ids))?.length === ids.length;
      const accepted = archived && await resolveProposals(
        [...new Set(proposals.map((p) => p.id))], "accepted",
      );
      if (accepted) proposals.forEach((p) => savedAssistantNotes.current.delete(p.id));

      const savedId = noteId;
      if (savedId) {
        setNotice({
          message: accepted ? "Saved summary to note and archived"
            : archived ? "Saved summary and archived, but the suggestion could not be updated"
              : "Saved summary to note, but the conversation could not be archived",
          action: { label: "Open Note", run: () => openNote(savedId) },
        });
      } else if (archived && !accepted) {
        setNotice({ message: "Archived, but suggestions could not be updated" });
      }
    } catch (reason) {
      setNotice({ message: errorMessage(reason) });
    } finally {
      assistantArchiveInProgress.current = false;
    }
  }, [archiveThreads, resolveProposals, openNote, setNotice]);

  const archiveProposal = (proposal: InboxAgentProposal) => archiveAssistantProposals([proposal]);
  const saveProposalToNoteAndArchive = (proposal: InboxAgentProposal) =>
    archiveAssistantProposals([proposal], { summary: proposal });

  const senderHygiene = useMemo<SenderHygieneHandlers>(() => ({
    splits,
    onUnsubscribe: (proposal) => {
      const { messageId } = proposal.payload;
      if (!messageId) return;
      openUnsubscribe(messageId, proposal.id);
      openThread(proposal.threadId);
    },
    onMute: (proposal) => {
      openMute(senderTarget(proposal), proposal.payload.inboxThreadIds ?? [proposal.threadId], proposal.id);
    },
    onNewSplit: (proposal) => openSplit(senderTarget(proposal), proposal.id),
    onArchiveAll: (proposal) => {
      void archiveAssistantProposals([proposal], { threadIds: proposal.payload.inboxThreadIds ?? [proposal.threadId] });
    },
  }), [splits, openUnsubscribe, openThread, openMute, openSplit, archiveAssistantProposals]);

  const createTaskFromProposal = useCallback(async (proposal: InboxAgentProposal) => {
    try {
      const thread = await mailClient.getThread(proposal.threadId);
      openTaskEditor({
        kind: "new",
        thread,
        initial: {
          title:
            proposal.kind === "archive_with_summary" || proposal.kind === "draft_follow_up"
              ? (proposal.headline || proposal.threadSubject)
              : (proposal.threadSubject || proposal.headline),
          notes: formatProposalNoteBody(proposal),
          ...(proposal.kind === "draft_follow_up" ? { kind: "waiting_for" as const } : {}),
        },
        onSaved: () => {
          void resolveProposal(
            proposal.id,
            proposal.kind === "archive_with_summary" || proposal.kind === "draft_follow_up" ? "accepted" : "dismissed",
          );
        },
      });
    } catch (reason) {
      setNotice({ message: errorMessage(reason) });
    }
  }, [resolveProposal, setNotice, openTaskEditor]);

  const openAssistantTask = useCallback((id: string) => {
    void mailClient.getTask(id).then(task => {
      if (!task) { setNotice({ message: "The personal task is no longer available" }); return; }
      openTaskEditor({ kind: "edit", task });
    }).catch(reason => setNotice({ message: errorMessage(reason) }));
  }, [setNotice, openTaskEditor]);
  const reopenAssistantTask = useCallback(async (proposal: InboxAgentProposal, taskId: string) => {
    try {
      await mailClient.setTaskStatus(taskId, "open", "user");
      await tasksChanged();
      await resolveProposal(proposal.id, "dismissed");
      setNotice({
        message: "Task reopened",
        action: { label: "Open Task", run: () => openAssistantTask(taskId) },
      });
    } catch (reason) {
      setNotice({ message: errorMessage(reason) });
    }
  }, [resolveProposal, openAssistantTask, tasksChanged, setNotice]);

  const reviewProposalDraft = useCallback(async (proposal: InboxAgentProposal, draftText: string) => {
    try {
      let messageId = proposal.payload.messageId;
      if (!messageId) {
        const detail = await mailClient.getThread(proposal.threadId);
        messageId = detail.messages.at(-1)?.id;
      }
      if (!messageId) {
        setNotice({ message: "That conversation is no longer available" });
        return;
      }
      const mode = proposal.kind === "draft_follow_up" && (proposal.payload.recipients?.length ?? 0) > 1 ? "replyAll" : "reply";
      if (await openReplyDraft(messageId, proposal.accountId, draftText, mode)) {
        await resolveProposal(proposal.id, "accepted");
      }
    } catch (reason) {
      setNotice({ message: errorMessage(reason) });
    }
  }, [openReplyDraft, resolveProposal, setNotice]);

  return {
    archiveProposal,
    archiveProposals: archiveAssistantProposals,
    saveProposalToNoteAndArchive,
    createTaskFromProposal,
    openAssistantTask,
    reopenAssistantTask,
    reviewProposalDraft,
    senderHygiene,
  };
}
