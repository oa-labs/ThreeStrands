import { useEffect, useState } from "react";
import { AssistantThreadPreview } from "./AssistantThreadPreview";
import type { InboxAgentProposal } from "./domain";
import {
  formatAgeDays,
  formatEvidenceExcerpt,
  formatProposalParty,
  proposalKindLabel,
  proposalTakeaways,
  shouldShowSubjectSubline,
} from "./inboxAssistantCard";
import { SenderHygieneActions, type SenderHygieneHandlers } from "./SenderHygieneActions";

/** Center detail pane for the currently selected Inbox Assistant suggestion. */
export function AssistantProposalDetail({
  proposal,
  busy,
  showAccount,
  aiConfigured,
  onOpenThread,
  onOpenTask,
  onArchiveProposal,
  onSaveToNoteAndArchive,
  onCreateTask,
  onReopenTask,
  onReviewDraft,
  onDismiss,
  senderHygiene,
}: {
  proposal: InboxAgentProposal;
  busy: boolean;
  showAccount: boolean;
  aiConfigured: boolean;
  onOpenThread(threadId: string): void;
  onOpenTask(taskId: string): void;
  onArchiveProposal(proposal: InboxAgentProposal): void;
  onSaveToNoteAndArchive(proposal: InboxAgentProposal): void;
  onCreateTask(proposal: InboxAgentProposal): void;
  onReopenTask(proposal: InboxAgentProposal, taskId: string): void;
  onReviewDraft(proposal: InboxAgentProposal, draftText: string): void;
  onDismiss(proposal: InboxAgentProposal): void;
  senderHygiene: SenderHygieneHandlers;
}) {
  const [draftMode, setDraftMode] = useState<"full" | "checkin">("full");

  useEffect(() => {
    setDraftMode("full");
  }, [proposal.id]);

  const linkedThread = proposal.evidence.find((e) => e.kind === "thread");
  const linkedTask = proposal.evidence.find((e) => e.kind === "task");
  const evidenceExcerpt = proposal.evidence.find((e) => e.excerpt)?.excerpt;
  const isSummary = proposal.kind === "archive_with_summary";
  const isHygiene = proposal.kind === "sender_hygiene";
  const isFollowUp = proposal.kind === "draft_follow_up";
  const sender = formatProposalParty(proposal);
  const ageLabel = formatAgeDays(proposal.threadLastReceivedAt);
  const deadline = proposal.payload.deadline?.trim();
  const holdStatus = proposal.payload.offeredHoldStatus?.trim();
  const takeaways = isSummary ? proposalTakeaways(proposal) : [];
  const primaryHeading = proposal.headline || proposal.threadSubject || "(No subject)";
  const replyDraft = proposal.payload.replyDraft;
  const gentleOutDraft = proposal.payload.gentleOutDraft;
  const activeDraftText = draftMode === "checkin" && gentleOutDraft ? gentleOutDraft : replyDraft;

  return (
    <div className="assistant-detail-stack">
      <article
        className="assistant-proposal-card selected"
        aria-label={proposal.threadSubject || primaryHeading}
      >
        <header className="assistant-proposal-header">
          <span className="assistant-kind-badge">{proposalKindLabel(proposal)}</span>
          <span className="assistant-meta-sep" aria-hidden="true">·</span>
          <span className="assistant-sender-label" title={sender.title}>{sender.label}</span>
          {ageLabel ? (
            <>
              <span className="assistant-meta-sep" aria-hidden="true">·</span>
              <span className="assistant-age-label">{ageLabel}</span>
            </>
          ) : null}
          {showAccount ? (
            <>
              <span className="assistant-meta-sep" aria-hidden="true">·</span>
              <span className="assistant-account-label">{proposal.accountId}</span>
            </>
          ) : null}
          {deadline ? <span className="assistant-deadline-badge">Deadline: {deadline}</span> : null}
        </header>

        <h3 className="assistant-proposal-subject">{primaryHeading}</h3>
        {shouldShowSubjectSubline(proposal.headline, proposal.threadSubject) ? (
          <p className="assistant-proposal-subline">{proposal.threadSubject}</p>
        ) : null}

        {isSummary ? (
          <>
            {takeaways.length > 0 ? (
              <ul className="assistant-takeaways">
                {takeaways.map((item, idx) => (
                  <li key={idx}>{item}</li>
                ))}
              </ul>
            ) : null}
            {proposal.payload.suggestSaveToNote === true && proposal.payload.noteTitle ? (
              <p className="assistant-note-hint">
                Note title: <strong>{proposal.payload.noteTitle}</strong>
              </p>
            ) : null}
          </>
        ) : (
          <>
            <p className="assistant-card-reason">{proposal.reason}</p>
            {holdStatus ? (
              <p className="assistant-note-hint" role="note">{holdStatus}</p>
            ) : null}
            {isHygiene ? (
              <ul className="assistant-takeaways">
                {proposal.evidence.filter((e) => e.kind === "thread").map((e) => (
                  <li key={e.id}>{e.label}</li>
                ))}
              </ul>
            ) : evidenceExcerpt ? (
              <blockquote className="assistant-evidence-quote">{formatEvidenceExcerpt(evidenceExcerpt)}</blockquote>
            ) : null}
          </>
        )}

        {replyDraft ? (
          <div className="assistant-draft-workbench">
            {gentleOutDraft ? (
              <div className="assistant-draft-tabs">
                <div className="segmented" role="group" aria-label={isFollowUp ? "Follow-up draft option" : "Reply draft option"}>
                  <button
                    type="button"
                    className={`segment${draftMode === "full" ? " active" : ""}`}
                    aria-pressed={draftMode === "full"}
                    onClick={() => setDraftMode("full")}
                  >
                    {isFollowUp ? "Follow-Up" : "Full Reply"}
                  </button>
                  <button
                    type="button"
                    className={`segment${draftMode === "checkin" ? " active" : ""}`}
                    aria-pressed={draftMode === "checkin"}
                    onClick={() => setDraftMode("checkin")}
                  >
                    {isFollowUp ? "Gentle Close" : "Quick Check-In"}
                  </button>
                </div>
                {draftMode === "checkin" ? (
                  <span className="assistant-draft-hint">
                    {isFollowUp
                      ? "Brief close-the-loop check-in asking if timing changed or if this is still relevant."
                      : "Brief, low-friction check-in asking if this thread is still needed."}
                  </span>
                ) : null}
              </div>
            ) : null}
            <div className="assistant-card-preview">
              <span className="assistant-preview-label">
                {draftMode === "checkin" && gentleOutDraft
                  ? (isFollowUp ? "Gentle close draft:" : "Quick check-in draft:")
                  : (isFollowUp ? "Suggested follow-up:" : "Suggested reply:")}
              </span>
              {activeDraftText}
            </div>
          </div>
        ) : null}

        <div className="assistant-card-actions">
          {proposal.kind === "archive_with_summary" ? (
            <>
              <button type="button" className="btn btn-sm btn-primary" disabled={busy} onClick={() => onArchiveProposal(proposal)}>
                Archive
              </button>
              {proposal.payload.suggestSaveToNote === true ? (
                <button type="button" className="btn btn-sm" disabled={busy} onClick={() => onSaveToNoteAndArchive(proposal)}>
                  Save to Notes &amp; Archive
                </button>
              ) : null}
              <button type="button" className="btn btn-sm" disabled={busy} onClick={() => onCreateTask(proposal)}>
                Create Task
              </button>
            </>
          ) : null}
          {(proposal.kind === "archive_as_resolved" || proposal.kind === "archive_as_expired") ? (
            <>
              <button type="button" className="btn btn-sm btn-primary" disabled={busy} onClick={() => onArchiveProposal(proposal)}>
                Archive
              </button>
              {linkedThread ? (
                <button type="button" className="btn btn-sm" onClick={() => onOpenThread(linkedThread.id)}>
                  View Resolving Thread
                </button>
              ) : null}
              {linkedTask ? (
                <>
                  <button type="button" className="btn btn-sm" disabled={busy} onClick={() => onReopenTask(proposal, linkedTask.id)}>
                    Reopen Task
                  </button>
                  <button type="button" className="btn btn-sm" onClick={() => onOpenTask(linkedTask.id)}>
                    View Completed Task
                  </button>
                </>
              ) : (
                <button type="button" className="btn btn-sm" disabled={busy} onClick={() => onCreateTask(proposal)}>
                  Create Task
                </button>
              )}
            </>
          ) : null}
          {isHygiene ? (
            <SenderHygieneActions proposal={proposal} busy={busy} handlers={senderHygiene} />
          ) : null}
          {proposal.kind === "draft_reply" && replyDraft ? (
            <>
              <button
                type="button"
                className="btn btn-sm btn-primary"
                disabled={busy}
                onClick={() => onReviewDraft(proposal, activeDraftText!)}
              >
                {draftMode === "checkin" && gentleOutDraft ? "Review Quick Check-In" : "Review Draft"}
              </button>
              <button type="button" className="btn btn-sm" disabled={busy} onClick={() => onCreateTask(proposal)}>
                Create Task
              </button>
              <button type="button" className="btn btn-sm" disabled={busy} onClick={() => onArchiveProposal(proposal)}>
                Archive
              </button>
            </>
          ) : null}
          {isFollowUp && replyDraft ? (
            <>
              <button
                type="button"
                className="btn btn-sm btn-primary"
                disabled={busy}
                onClick={() => onReviewDraft(proposal, activeDraftText!)}
              >
                {draftMode === "checkin" && gentleOutDraft ? "Review Gentle Close" : "Review Follow-Up"}
              </button>
              <button type="button" className="btn btn-sm" disabled={busy} onClick={() => onCreateTask(proposal)}>
                Add Waiting Task
              </button>
            </>
          ) : null}
          <button type="button" className="btn btn-sm" onClick={() => onOpenThread(proposal.threadId)}>
            Open Conversation
          </button>
          <button
            type="button"
            className="btn-link assistant-dismiss-btn"
            disabled={busy}
            onClick={() => onDismiss(proposal)}
          >
            Dismiss
          </button>
        </div>
      </article>

      <AssistantThreadPreview
        threadId={proposal.threadId}
        fallbackSnippet={proposal.threadSnippet}
        aiConfigured={aiConfigured}
        onOpenThread={onOpenThread}
      />
    </div>
  );
}
