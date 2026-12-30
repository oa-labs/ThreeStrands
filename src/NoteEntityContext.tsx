import { useEffect, useState, type ReactNode } from "react";
import { NotebookPen, NotebookText } from "lucide-react";
import { ContextRow, ContextSection } from "./ContextSections";
import { errorMessage } from "./errors";
import { ICON_SIZE } from "./iconSizes";
import { affectsBacklinks, readNoteBacklinks, useNoteChanges } from "./noteMutations";
import { noteReferenceKey, noteReferenceHref, type NoteBacklink, type NoteReference } from "./noteEntities";
import { primaryMeetingNote } from "./meetingNoteEntry";

type OpenNote = (id: string, markerId?: string, referenceHref?: string) => void;

/** Notes outside Trash that link to any of `references`, one row per note,
 * reloaded when notes change. */
export function useNoteBacklinks(references: NoteReference[], refreshKey: string | number = "") {
  const [state, setState] = useState<{ key: string; rows: NoteBacklink[]; error?: string }>({ key: "", rows: [] });
  const [revision, setRevision] = useState(0);
  const key = references.map(noteReferenceKey).join(";");
  useNoteChanges(references.length ? (change) => {
    const rows = state.key === key ? state.rows : [];
    if (references.some((reference) => affectsBacklinks(change, reference, rows))) setRevision((value) => value + 1);
  } : null);
  useEffect(() => {
    let active = true;
    setState((previous) => previous.error ? { ...previous, error: undefined } : previous);
    if (!references.length) return;
    void Promise.all(references.map(readNoteBacklinks)).then((groups) => groups.flat().filter((row, index, rows) => rows.findIndex((other) => other.noteId === row.noteId) === index)).then((rows) => { if (active) setState({ key, rows }); }, (reason) => { if (active) setState((previous) => ({ key, rows: previous.key === key ? previous.rows : [], error: errorMessage(reason) })); });
    return () => { active = false; };
    // Reference identity, independent of the caller's object allocation.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key, revision, refreshKey]);
  // Rows answering these references stay up across a reload; a different set of references shows none.
  const current = state.key === key ? state : null;
  return { rows: current?.rows ?? [], error: current?.error ?? null };
}

/** The Notes section listing backlinks; opening a row selects its link. */
export function NoteBacklinkSection({ rows, error, onOpenNote, title = "Notes", id = "entity-note-backlinks", closing }: { rows: NoteBacklink[]; error: string | null; onOpenNote?: OpenNote; title?: string; id?: string; /** An action under the rows, such as Add Note; it keeps the section visible with no notes. */ closing?: ReactNode }) {
  return <>{error ? <p role="alert" className="form-error">{error}</p> : null}{rows.length || closing ? <ContextSection id={id} title={title} count={rows.length || undefined} closing={closing} rows={rows.map((row) => <ContextRow key={row.noteId} title={row.title} detail={row.context} icon={<NotebookText size={ICON_SIZE.sm} />} onActivate={() => onOpenNote?.(row.noteId, undefined, row.reference ? noteReferenceHref(row.reference) : undefined)} />)} /> : null}</>;
}

export function NoteBacklinks({ reference, onOpenNote, refreshKey = "", additional, closing }: { reference: NoteReference; onOpenNote?: OpenNote; refreshKey?: string | number; additional?: NoteReference[]; closing?: ReactNode }) {
  const { rows, error } = useNoteBacklinks([reference, ...additional ?? []], refreshKey);
  return <NoteBacklinkSection rows={rows} error={error} onOpenNote={onOpenNote} closing={closing} />;
}

/** An event's notes: those about this occurrence, then those about the rest
 * of its recurring series (any other occurrence, or the series as a whole),
 * newest day first. */
export function EventNoteBacklinks({ occurrence, onOpenNote }: { occurrence: NoteReference; onOpenNote?: OpenNote }) {
  const own = useNoteBacklinks([occurrence]);
  const series = occurrence.series ? [{ ...occurrence, id: occurrence.series, series: undefined }] : [];
  const all = useNoteBacklinks(series);
  const shown = new Set(own.rows.map((row) => row.noteId));
  const rest = all.rows.filter((row) => !shown.has(row.noteId))
    .sort((a, b) => (b.dailyDate ?? "").localeCompare(a.dailyDate ?? "") || a.title.localeCompare(b.title));
  return <>
    <NoteBacklinkSection rows={own.rows} error={own.error} onOpenNote={onOpenNote} />
    <NoteBacklinkSection id="entity-series-note-backlinks" title="Series notes" rows={rest} error={all.error} onOpenNote={onOpenNote} />
  </>;
}

/** The event action uses occurrence links only, never another meeting in the series. */
export function EventNoteAction({ occurrence, onActivate, labelSuffix }: { occurrence: NoteReference; onActivate(): void; labelSuffix?: string }) {
  const { rows } = useNoteBacklinks([occurrence]);
  const label = primaryMeetingNote(rows) ? "Open Note" : "Add Note";
  return <button type="button" className="btn-icon btn-icon-sm" aria-label={labelSuffix ? `${label}: ${labelSuffix}` : label} title={label === "Open Note" ? "Open note" : "Add note"} onClick={onActivate}><NotebookPen size={ICON_SIZE.sm} aria-hidden="true" /></button>;
}
