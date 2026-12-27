import { useState } from "react";
import { errorMessage } from "./errors";
import { replicatedSyncResolveConflict, type FrontierCandidate, type FrontierConflict } from "./replicatedSync";

export function NoteStarConflict({ conflict, progress, onResolved }: {
  conflict: FrontierConflict;
  progress?: { current: number; total: number };
  onResolved(): Promise<unknown>;
}) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const starred = conflict.candidates.find((candidate) => candidate.value === true);
  // Missing star values on older notes are read as unstarred.
  const unstarred = conflict.candidates.find((candidate) => candidate.value !== true);
  const choose = async (candidate: FrontierCandidate) => {
    setBusy(true);
    setError(null);
    try {
      await replicatedSyncResolveConflict(conflict, candidate);
      await onResolved();
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setBusy(false);
    }
  };
  return <div className="notes-conflict" role="region" aria-label="Note star conflict">
    <div className="notes-conflict-header">
      <h3>{starred && unstarred ? "Choose whether to keep this note starred" : "Confirm this note’s star status"}</h3>
      {progress ? <span className="notes-conflict-progress">{progress.current} of {progress.total} conflicted notes</span> : null}
    </div>
    {starred && unstarred ? <p>Your devices saved different star settings for this note.</p> : null}
    <div className="notes-conflict-actions">
      {starred ? <button type="button" className="btn" disabled={busy} onClick={() => void choose(starred)}>Keep Starred</button> : null}
      {unstarred ? <button type="button" className="btn" disabled={busy} onClick={() => void choose(unstarred)}>Keep Unstarred</button> : null}
    </div>
    {error ? <p className="form-error" role="alert">{error}</p> : null}
  </div>;
}
