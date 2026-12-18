import { Check, Pencil, Sparkles, X } from "lucide-react";
import { forwardRef, useLayoutEffect, useRef, type RefObject, type TextareaHTMLAttributes } from "react";
import { ICON_SIZE } from "./iconSizes";
import type { MeetingRecap, MeetingRecording, RecordingReviewContext } from "./domain";
import type { ReviewEvidence } from "./meetingFollowThrough";
import { NoteEditor } from "./NoteEditor";
import { formatElapsed } from "./recordingPolicy";

export const AutoGrowingTextarea = forwardRef<HTMLTextAreaElement, TextareaHTMLAttributes<HTMLTextAreaElement>>(
  function AutoGrowingTextarea({ value, ...props }, forwardedRef) {
    const innerRef = useRef<HTMLTextAreaElement | null>(null);
    useLayoutEffect(() => {
      const element = innerRef.current;
      if (!element) return;
      element.style.height = "auto";
      if (element.scrollHeight > 0) {
        element.style.height = `${element.scrollHeight + element.offsetHeight - element.clientHeight}px`;
      }
    }, [value]);
    return <textarea
      ref={(node) => {
        innerRef.current = node;
        if (typeof forwardedRef === "function") forwardedRef(node);
        else if (forwardedRef) forwardedRef.current = node;
      }}
      value={value}
      {...props}
    />;
  },
);

export function FollowThroughSummarySection({
  panelSource,
  sourcePanelId,
  onCloseSourcePanel,
  summaryId,
  summaryProblemId,
  recording,
  cleanSummary,
  reviewCtx,
  includeMyNotes,
  onIncludeMyNotesChange,
  saving,
  summarizing,
  showSummaryText,
  summaryProblem,
  onToggleEditSummary,
  recap,
  hasRecapNotice,
  rangeStartMin,
  rangeEndMin,
  onRangeStartChange,
  onRangeEndChange,
  onRunSummarize,
  hasActiveAiRequest,
  onCancelSummarize,
  aiError,
  summaryText,
  summaryBox,
  onSummaryChange,
  summaryMarkdown,
  reviewId,
  onSummaryLeave,
}: {
  panelSource: { id: string; label: string; text: string; evidence: ReviewEvidence[] } | null;
  sourcePanelId: string;
  onCloseSourcePanel(id: string): void;
  summaryId: string;
  summaryProblemId: string;
  recording: MeetingRecording | null;
  cleanSummary: string;
  reviewCtx: RecordingReviewContext | null;
  includeMyNotes: boolean;
  onIncludeMyNotesChange(checked: boolean): void;
  saving: boolean;
  summarizing: boolean;
  showSummaryText: boolean;
  summaryProblem: string | null;
  onToggleEditSummary(): void;
  recap: MeetingRecap | null;
  hasRecapNotice: boolean;
  rangeStartMin: number;
  rangeEndMin: number;
  onRangeStartChange(min: number): void;
  onRangeEndChange(min: number): void;
  onRunSummarize(): void;
  hasActiveAiRequest: boolean;
  onCancelSummarize(): void;
  aiError: string | null;
  summaryText: string;
  summaryBox: RefObject<HTMLTextAreaElement | null>;
  onSummaryChange(value: string): void;
  summaryMarkdown: string | null;
  reviewId: string;
  onSummaryLeave(): void;
}) {
  return <>
    {panelSource ? <section id={sourcePanelId} className="follow-through-source-panel" aria-label={panelSource.label}>
      <div className="follow-through-source-panel-header">
        <span className="follow-through-source-panel-label">Source · {formatElapsed(panelSource.evidence[0]!.startMs)}</span>
        <span className="follow-through-source-panel-text">{panelSource.text}</span>
        <button type="button" className="btn-icon btn-icon-sm" aria-label="Close Source" onClick={() => onCloseSourcePanel(panelSource.id)}><X size={ICON_SIZE.sm} aria-hidden="true" /></button>
      </div>
      <div className="follow-through-source-panel-body">
        {panelSource.evidence.map((ev, evIndex) => (
          <span key={`${ev.segmentId}:${evIndex}`} className="follow-through-source-line">
            <span className="follow-through-source-time">[{formatElapsed(ev.startMs)}]</span>{" "}
            <span className="follow-through-source-speaker">{ev.speakerLabel}:</span>{" "}
            <span>“{ev.text}”</span>
          </span>
        ))}
      </div>
    </section> : null}
    <div className="follow-through-summary-field">
      <div className="follow-through-summary-header">
        <label htmlFor={summaryId}>Summary</label>
        {recording || cleanSummary ? <div className="follow-through-recap-controls">
          {reviewCtx?.hasUserNotes ? <label className="modal-form-check follow-through-include-notes">
            <input type="checkbox" checked={includeMyNotes} disabled={saving || summarizing} onChange={(change) => onIncludeMyNotesChange(change.target.checked)} />
            Include My Notes
          </label> : null}
          {/* One button for both states, so focus stays on it when the view switches. */}
          {cleanSummary && summaryProblem === null ? <button type="button" className="btn btn-sm" disabled={saving}
            aria-label={showSummaryText ? "Done Editing Summary" : "Edit Summary"}
            onClick={onToggleEditSummary}>
            {showSummaryText ? <Check size={ICON_SIZE.sm} aria-hidden="true" /> : <Pencil size={ICON_SIZE.sm} aria-hidden="true" />}
            {showSummaryText ? "Done" : "Edit"}
          </button> : null}
          {!recording ? null : !summarizing ? (
            <button type="button" className="btn btn-sm" disabled={saving || Boolean(reviewCtx?.overBudget && rangeEndMin <= rangeStartMin)} onClick={onRunSummarize}>
              <Sparkles size={ICON_SIZE.sm} aria-hidden="true" />
              {recap || recording.hasRecap ? "Re-summarize" : "Summarize"}
            </button>
          ) : (
            <>
              <span className="modal-form-hint" role="status">Summarizing…</span>
              {hasActiveAiRequest ? <button type="button" className="btn btn-sm" onClick={onCancelSummarize}>Cancel</button> : null}
            </>
          )}
        </div> : null}
      </div>
      {recording && hasRecapNotice ? <div className="follow-through-recap-notice">
        {reviewCtx?.notesExcludedFromAi ? <p className="modal-form-hint">
          {reviewCtx.hasUserNotes ? "One or more notes for this meeting are excluded from AI." : "This meeting's note is excluded from AI."}
        </p> : null}
        {reviewCtx?.overBudget ? <div className="follow-through-recap-range">
          <p className="modal-form-hint" role="note">This transcript is longer than one summary can hold. Choose a minute range to summarize.</p>
          <label>Start (min)<input type="number" min={0} max={Math.max(0, rangeEndMin - 1)} value={rangeStartMin} disabled={saving || summarizing} onChange={(e) => onRangeStartChange(Math.max(0, Number(e.target.value) || 0))} /></label>
          <label>End (min)<input type="number" min={rangeStartMin + 1} value={rangeEndMin} disabled={saving || summarizing} onChange={(e) => onRangeEndChange(Math.max(1, Number(e.target.value) || 1))} /></label>
        </div> : null}
        {recap?.withheldCount ? <p className="modal-form-hint" role="status">
          {recap.withheldCount} {recap.withheldCount === 1 ? "suggestion was" : "suggestions were"} withheld because {recap.withheldCount === 1 ? "it wasn't" : "they weren't"} grounded in the transcript.
        </p> : null}
        {aiError ? <p className="form-error" role="alert">{aiError}</p> : null}
      </div> : null}
      {showSummaryText ? <>
        <AutoGrowingTextarea
          ref={summaryBox}
          id={summaryId}
          className="follow-through-summary"
          rows={3}
          value={summaryText}
          maxLength={4000}
          disabled={saving}
          aria-describedby={summaryProblem ? summaryProblemId : undefined}
          placeholder={recording && !summarizing ? `Use ${recap || recording.hasRecap ? "Re-summarize" : "Summarize"} to draft this from the transcript, or write your own.` : undefined}
          onChange={(change) => onSummaryChange(change.target.value)}
        />
        {summaryProblem ? <p id={summaryProblemId} className="form-error">{summaryProblem}</p> : null}
      </> : <div className="follow-through-summary-view">
        <NoteEditor noteKey={reviewId} label="Summary" mode="hide" readOnly value={summaryMarkdown ?? ""}
          onChange={() => {}} onLeave={onSummaryLeave} />
      </div>}
    </div>
  </>;
}
