import { useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import { Sparkles } from "lucide-react";
import { Modal } from "./AppChrome";
import { AiCancelButton } from "./AiRequestControls";
import { aiProviderLabel, readAiCustomEndpointId, readAiProvider, readAiRequestConfig } from "./aiSettings";
import { mailClient } from "./data/client";
import { errorMessage } from "./errors";
import { ICON_SIZE } from "./iconSizes";
import { applyNoteLayout, cleanupNoteFormatting, noteLayoutCandidateLines } from "./noteCleanup";
import { noteConflictPreview } from "./noteConflictPreview";
import { NotePassageComparison } from "./NotePassageComparison";

export function NoteCleanupDialog({ source, aiNoteId, aiBlocked = null, stale, onOpenAiSettings, onApply, onClose }: {
  source: string;
  aiNoteId: string | null;
  /** Why AI formatting is unavailable, when `aiNoteId` is null. */
  aiBlocked?: "setup" | "excluded" | null;
  onOpenAiSettings?(): void;
  stale: boolean;
  onApply(markdown: string): void;
  onClose(): void;
}) {
  const local = useMemo(() => cleanupNoteFormatting(source), [source]);
  const [suggested, setSuggested] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const cancel = useRef<HTMLButtonElement>(null);
  const comparisonRegion = useRef<HTMLDivElement>(null);
  const [showMarkdown, setShowMarkdown] = useState(false);
  const disclosure = useId();
  const markdownId = useId();
  const preview = suggested ?? local;
  const comparison = useMemo(() => preview !== source ? noteConflictPreview(source, preview) : null, [preview, source]);
  const candidateLines = useMemo(() => aiNoteId ? noteLayoutCandidateLines(local) : [], [aiNoteId, local]);
  const aiHint = stale || suggested !== null || local !== source ? null
    : aiNoteId === null ? (aiBlocked === "excluded"
      ? "This note is excluded from AI, so only local cleanup is available."
      : aiBlocked === "setup" ? "AI formatting isn’t set up. Enable Writing and add a provider key in AI settings to get suggestions." : null)
      : candidateLines.length === 0 ? "This note has no plain paragraphs for AI to turn into headings or lists." : null;
  // Layout effect, so focus lands on the comparison region in the same
  // commit that renders it, before paint — not a frame later via a passive
  // effect, when the unmounted AI button has already dropped focus.
  useLayoutEffect(() => {
    if (suggested !== null) (comparisonRegion.current ?? cancel.current)?.focus();
  }, [suggested]);
  const suggest = async () => {
    if (!aiNoteId || !candidateLines.length || busy || stale) return;
    setBusy(true);
    setError(null);
    try {
      const config = readAiRequestConfig("suggesting note formatting", "noteCleanup");
      const edits = await mailClient.suggestNoteLayout(aiNoteId, { markdown: local, candidateLines }, config.provider, config.model, config.endpoint, config.reasoning);
      setSuggested(applyNoteLayout(local, edits));
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setBusy(false);
    }
  };

  return <Modal title="Cleanup formatting" className="note-cleanup-dialog" dismissible={!busy} initialFocusRef={cancel} onClose={onClose}>
    <div className="modal-form">
      {stale ? <p role="alert">This note changed. Reopen cleanup to preview the latest text.</p> : null}
      {comparison ? <>
        <NotePassageComparison preview={comparison} regionRef={comparisonRegion} label="Formatting changes"
          before={{ heading: "Current", label: "Current formatting" }}
          after={suggested === null
            ? { heading: "After cleanup", label: "Formatting after cleanup" }
            : { heading: "With AI formatting", label: "Formatting with AI suggestions" }} />
        <button type="button" className="btn notes-conflict-toggle" aria-expanded={showMarkdown} aria-controls={markdownId}
          onClick={() => setShowMarkdown((open) => !open)}>{showMarkdown ? "Hide Markdown" : "Show Markdown"}</button>
        <label id={markdownId} hidden={!showMarkdown}>Markdown after cleanup
          <textarea readOnly rows={10} value={preview} />
        </label>
      </> : <p className="context-status" role="status">{suggested === null ? "No local formatting changes found." : "No formatting changes found."}</p>}
      {aiHint ? <p className="context-status">{aiHint}</p> : null}
      {aiHint && aiBlocked === "setup" && aiNoteId === null && onOpenAiSettings
        ? <button type="button" className="btn" onClick={() => { onOpenAiSettings(); onClose(); }}>Open AI Settings</button> : null}
      {candidateLines.length > 0 && !stale && suggested === null ? <>
        <p className="context-status" id={disclosure}>Sends this note’s text to {aiProviderLabel(readAiProvider(), readAiCustomEndpointId())} to suggest headings, bullets, numbered lists, and quotes.</p>
        <button type="button" className="btn" aria-describedby={disclosure} disabled={busy} onClick={() => void suggest()}>
          <Sparkles size={ICON_SIZE.sm} aria-hidden="true" />Suggest Formatting with AI
        </button>
      </> : null}
      {busy ? <p className="context-status" role="status">Suggesting formatting…</p> : null}
      {suggested === local && preview !== source ? <p className="context-status" role="status">AI found no additional formatting changes.</p> : null}
      {error ? <p className="form-error" role="alert">{error}</p> : null}
      <div className="modal-form-actions">
        {busy ? <AiCancelButton command="ai_suggest_note_layout" owner={aiNoteId} /> : null}
        <button type="button" className="btn" ref={cancel} disabled={busy} onClick={onClose}>Cancel</button>
        <button type="button" className="btn btn-primary" disabled={busy || stale || preview === source} onClick={() => onApply(preview)}>Apply Cleanup</button>
      </div>
    </div>
  </Modal>;
}
