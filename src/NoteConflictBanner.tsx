import { useId, useMemo, useRef, useState } from "react";
import type { Note } from "./domain";
import { mailClient } from "./data/client";
import { errorMessage } from "./errors";
import { replicatedSyncResolveConflict, type DeviceRosterEntry, type FrontierConflict } from "./replicatedSync";
import { noteConflictPreview } from "./noteConflictPreview";
import { conflictChoices, deviceName, keptBothTitle, noteConflictView } from "./noteConflicts";

/**
 * Shown above a note that two devices changed before either saw the other's
 * change. Every device shows the same version until someone chooses; the
 * note stays read-only meanwhile, since typing would quietly discard the
 * other version.
 */
export function NoteConflictBanner({ note, title, conflicts, roster, onResolved, onKeptBoth }: {
  note: Note;
  /** The note's name as the editor shows it. */
  title: string;
  conflicts: FrontierConflict[];
  roster: DeviceRosterEntry[];
  /** Called after a choice is saved, to reload the note and its conflicts. */
  onResolved(): void;
  onKeptBoth(created: Note): void;
}) {
  const { others } = noteConflictView(note, conflicts);
  const [pick, setPick] = useState(0);
  const [comparing, setComparing] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const compareId = useId();
  const copyDescriptionId = useId();
  // The saved copy, so trying again after a failure resolves the
  // conflict instead of making a second copy.
  const kept = useRef<{ deviceId: string | null; note: Note } | null>(null);
  const other = others[Math.min(pick, others.length - 1)];
  const otherBody = other?.body;
  const bodyDiffers = otherBody !== undefined && note.body !== otherBody;
  // An empty alternative is explained in the summary. The shown text can
  // already be read in the note below, so it needs no second preview.
  const canCompare = bodyDiffers && Boolean(otherBody?.trim());
  const preview = useMemo(() => comparing && canCompare && otherBody !== undefined
    ? noteConflictPreview(note.body, otherBody)
    : null, [comparing, canCompare, note.body, otherBody]);
  if (!other) return null;
  const otherName = deviceName(other.deviceId, roster);

  const run = async (action: () => Promise<void>) => {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      await action();
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setBusy(false);
    }
  };
  const keep = (deviceId: string | null) => run(async () => {
    for (const { conflict, chosen } of conflictChoices(note, conflicts, deviceId)) {
      await replicatedSyncResolveConflict(conflict, chosen);
    }
    onResolved();
  });
  const saveOtherAsCopy = () => run(async () => {
    // The other version becomes its own note first, so nothing is lost if keeping this one fails.
    let created = kept.current?.deviceId === other.deviceId ? kept.current.note : null;
    if (!created) {
      const base = other.title === note.title ? title : other.title;
      // A name already in use (an earlier resolution, say) moves on to " 2", " 3", ….
      for (let attempt = 1; !created; attempt++) {
        const name = keptBothTitle(base, otherName, attempt);
        if (attempt < 100 && await mailClient.findNoteByTitle(name)) continue;
        created = await mailClient.createNote(name, other.body);
      }
      kept.current = { deviceId: other.deviceId, note: created };
      onKeptBoth(created);
    }
    for (const { conflict, chosen } of conflictChoices(note, conflicts, null)) {
      await replicatedSyncResolveConflict(conflict, chosen);
    }
    onResolved();
  });

  const otherTitle = conflictChoices(note, conflicts, other.deviceId)
    .find(({ conflict }) => conflict.field === "title")?.chosen.value;
  const shownTitle = note.authoredTitle ?? note.title;
  const titleDiffers = typeof otherTitle === "string" && otherTitle !== shownTitle;
  const trashDiffers = other.trashed !== note.trashed;
  const canCopy = Boolean(other.body.trim()) && (bodyDiffers || titleDiffers);
  const heading = !trashDiffers ? "Choose a note version"
    : other.trashed ? "Keep this note or move it to Trash?" : "Keep this note in Trash or restore it?";
  const keepLabel = !trashDiffers ? "Keep Shown Version" : other.trashed ? "Keep Note" : "Keep in Trash";
  const useOtherLabel = !trashDiffers ? "Use Other Version" : other.trashed ? "Move to Trash" : "Restore from Trash";
  return <div className="notes-conflict" role="region" aria-label="Note conflict">
    <h3>{heading}</h3>
    <p>Your devices saved different versions before they synced.</p>
    {others.length > 1 ? <label className="notes-conflict-pick">Other version
      <select value={pick} disabled={busy} onChange={(event) => setPick(Number(event.target.value))}>
        {others.map((version, index) => <option key={version.deviceId} value={index}>From {deviceName(version.deviceId, roster)}</option>)}
      </select>
    </label> : null}
    {trashDiffers ? <p>{other.trashed
      ? <>The version from <strong>{otherName}</strong> is in Trash.</>
      : <>The version shown below is in Trash. The version from <strong>{otherName}</strong> is outside Trash.</>}</p>
      : <p>{note.trashed ? "Both versions are in Trash. " : ""}Comparing the version shown below with the one from <strong>{otherName}</strong>.</p>}
    {titleDiffers ? <p>The title from {otherName} is <strong>{otherTitle}</strong>. The title in the shown version is <strong>{shownTitle}</strong>.</p> : null}
    {!bodyDiffers ? <p>The note text is the same in both versions.</p>
      : !other.body.trim() ? <p>The version from {otherName} has no note text.</p>
      : !note.body.trim() ? <p>The version shown below has no note text.</p> : null}
    {trashDiffers && bodyDiffers && other.body.trim() ? <p>{other.trashed ? "Moving to Trash" : "Restoring from Trash"} will use the text from {otherName}.</p> : null}
    {canCompare ? <button type="button" className="btn notes-conflict-toggle" aria-expanded={comparing} aria-controls={compareId}
      onClick={() => setComparing((open) => !open)}>{comparing ? "Hide Comparison" : "Compare Changes"}</button> : null}
    {canCompare ? <div id={compareId} hidden={!comparing}>
      {preview ? <div className="notes-conflict-compare">
        {preview.changedLinks.length ? <p>Link destinations changed for {preview.changedLinks.map((label) => label ? `“${label}”` : "an unlabeled link").join(", ")}.</p> : null}
        {preview.removed.length || preview.added.length
          ? <div className="notes-conflict-passages" role="region" aria-label="Changed note passages" tabIndex={0}>
            <section aria-label="Changed passages in the shown version">
              <h4>Shown below</h4>
              {preview.removed.length
                ? preview.removed.map((html, index) => <div key={index} className="notes-conflict-excerpt" dangerouslySetInnerHTML={{ __html: html }} />)
                : <p>No text here at the changed passages.</p>}
            </section>
            <section aria-label={`Changed passages from ${otherName}`}>
              <h4>From {otherName}</h4>
              {preview.added.length
                ? preview.added.map((html, index) => <div key={index} className="notes-conflict-excerpt" dangerouslySetInnerHTML={{ __html: html }} />)
                : <p>No text here at the changed passages.</p>}
            </section>
          </div>
          : <p>The note looks the same in both versions. The underlying Markdown differs.</p>}
      </div> : null}
    </div> : null}
    <div className="notes-conflict-actions">
      <button type="button" className={!note.trashed ? "btn btn-primary" : "btn"} disabled={busy} onClick={() => void keep(null)}>{keepLabel}</button>
      <button type="button" className={trashDiffers && !other.trashed ? "btn btn-primary" : "btn"} disabled={busy} onClick={() => void keep(other.deviceId)}>{useOtherLabel}</button>
      {canCopy ? <button type="button" className="btn" aria-describedby={copyDescriptionId} disabled={busy}
        onClick={() => void saveOtherAsCopy()}>Save Other Version as a Copy</button> : null}
    </div>
    {canCopy ? <p id={copyDescriptionId}>Saving a copy keeps the shown version as the original and saves the other version’s text in a new note.</p> : null}
    {error ? <p className="form-error" role="alert">{error}</p> : null}
  </div>;
}
