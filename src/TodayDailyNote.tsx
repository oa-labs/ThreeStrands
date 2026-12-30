import { useCallback, useEffect, useImperativeHandle, useMemo, useRef, useState, type Ref } from "react";
import { createPortal } from "react-dom";
import { NoteEditor, type NoteEditorHandle } from "./NoteEditor";
import { NoteConflictBanner } from "./NoteConflictBanner";
import { NoteStarConflict } from "./NoteStarConflict";
import { useNoteEditor } from "./useNoteEditor";
import { useNoteSyntaxMode } from "./noteSyntaxMode";
import { noteFiles } from "./noteAttachments";
import { affectsNote, notesChanged, useNoteChanges } from "./noteMutations";
import { noteConflictsById } from "./noteConflicts";
import { replicatedSyncConflicts, replicatedSyncDeviceRoster, type DeviceRosterEntry, type FrontierConflict } from "./replicatedSync";
import { errorMessage, logBackgroundFailure } from "./errors";
import { mailClient } from "./data/client";
import { localDay } from "./todayDayChoice";
import { formatNoteDate } from "./noteDates";
import { parseNoteReference } from "./noteEntities";
import { formatShortcut } from "./shortcutLabels";

export type TodayDailyNoteHandle = { focus(): void; openInNotes(): Promise<void> };

/** The same daily note, draft recovery, and guarded save path as Notes. Opening it never writes. */
export function TodayDailyNote({ ref, date, active, statusSlot, onLeave, onOpenNote, onOpenEntity }: {
  ref?: Ref<TodayDailyNoteHandle>;
  date: string;
  active: boolean;
  /** Where the save status shows: the panel heading, outside the note. */
  statusSlot: HTMLElement | null;
  onLeave(): void;
  onOpenNote?(id: string): void;
  onOpenEntity?(href: string): Promise<void>;
}) {
  const noteId = `daily:${date}`;
  const body = useRef<NoteEditorHandle>(null);
  const [actionError, setActionError] = useState<string | null>(null);
  const [conflicts, setConflicts] = useState<FrontierConflict[] | null>(null);
  const [conflictError, setConflictError] = useState<string | null>(null);
  const [roster, setRoster] = useState<DeviceRosterEntry[]>([]);
  const [saved, setSaved] = useState(false);
  const syntax = useNoteSyntaxMode();
  const files = useMemo(() => noteFiles(() => noteId, setActionError), [noteId]);
  const onSaved = useCallback(() => setSaved(true), []);
  const editor = useNoteEditor({ kind: "daily", date }, { onSaved });
  const { flush } = editor;
  const conflictVersion = useRef(0);
  const reload = useCallback(async () => {
    const version = ++conflictVersion.current;
    await replicatedSyncConflicts().then((found) => {
      if (version !== conflictVersion.current) return;
      const current = noteConflictsById(found).get(noteId) ?? [];
      setConflicts(current);
      setConflictError(null);
      if (current.length) void replicatedSyncDeviceRoster().then(setRoster, logBackgroundFailure("Note conflict devices"));
    }, (reason) => { if (version === conflictVersion.current) setConflictError(errorMessage(reason)); });
  }, [noteId]);
  const cancelReload = useCallback(() => { conflictVersion.current++; }, []);
  useEffect(() => { void reload(); return cancelReload; }, [reload, cancelReload]);
  useNoteChanges((change) => {
    if (!affectsNote(change, noteId) || change.kind === "saved" || change.kind === "metadata") return undefined;
    files.retry();
    if (change.note === undefined) return reload();
    return undefined;
  });
  useEffect(() => { if (!active) void flush(); }, [active, flush]);
  const stale = editor.saveState.kind === "stale" ? editor.saveState : null;
  const starConflict = conflicts?.find(({ field }) => field === "starred");
  const versionConflicts = conflicts?.filter(({ field }) => field !== "starred") ?? [];
  const readOnly = editor.loading || Boolean(editor.loadError || editor.note?.trashed || stale || conflictError) || conflicts === null || versionConflicts.length > 0;
  const leave = () => { void flush(); onLeave(); };
  const act = async (action: () => Promise<void> | void) => {
    setActionError(null);
    try { await action(); } catch (reason) { setActionError(errorMessage(reason)); }
  };
  const beforeOpen = async () => {
    await flush();
    if (editor.unsaved()) throw new Error("Save or resolve this note's changes before opening it in Notes or following a link.");
  };
  useImperativeHandle(ref, () => ({
    focus: () => { if (active && !readOnly) body.current?.focus(); },
    openInNotes: () => act(async () => { await beforeOpen(); onOpenNote?.(noteId); }),
  }));
  const searchLinks = async (query: string) => (await mailClient.suggestNoteTitles(query, 8)).filter((note) => note.id !== noteId).map((note) => ({ title: note.title }));
  const searchEntities = async (query: string) => {
    const [contacts, conversations, tasks] = await Promise.all([mailClient.noteLinkChoices("contact", query), mailClient.noteLinkChoices("conversation", query), mailClient.noteLinkChoices("task", query)]);
    return [...contacts.slice(0, 8), ...conversations.slice(0, 8), ...tasks.slice(0, 8)];
  };
  const status = editor.loading ? "Loading note…" : editor.saveState.kind === "saving" ? "Saving…" : editor.dirty ? "Not saved yet" : saved ? "Saved" : "";
  return <div className="today-daily-note" data-shortcut-scope="compose" onBlur={(event) => {
    if (!event.currentTarget.contains(event.relatedTarget as Node | null)) void flush();
  }}>
    {/* No date heading: the page heading names today, and the schedule controls name any other day. */}
    {statusSlot ? createPortal(<p className="notes-save-status" role="status">{status}</p>, statusSlot) : null}
    <p className="sr-only">Enter or click the note to write. Press Escape when you're done; then {formatShortcut("Tab")} switches to Agenda.</p>
    {editor.loadError ? <p className="form-error" role="alert">{editor.loadError}</p> : null}
    {conflictError ? <div role="alert"><p className="form-error">{conflictError}</p><button type="button" className="btn btn-sm" onClick={() => void reload()}>Try Again</button></div> : null}
    {editor.note?.trashed && !stale ? <p className="context-status">This daily note is in Trash. Open it in Notes to restore it.</p> : null}
    {stale ? <div className="notes-stale" role="alert">
      <p>{stale.current?.trashed ? "This note was moved to Trash on another device after you started typing. Your text is kept here until you choose."
        : stale.current ? "This note changed on another device after you started typing. Your text is kept here until you choose."
        : "This note was deleted on another device. Your text is kept here until you choose."}</p>
      {stale.error ? <p className="form-error">{stale.error}</p> : null}
      <div className="notes-stale-actions">
        <button type="button" className="btn btn-primary" onClick={() => void editor.keepMine()}>{stale.current?.trashed ? "Restore and Keep My Text" : "Keep My Version"}</button>
        <button type="button" className="btn" onClick={editor.takeTheirs}>{stale.current && !stale.current.trashed ? "Use Other Version" : "Discard My Text"}</button>
      </div>
    </div> : null}
    {editor.note && !stale && versionConflicts.length > 0 ? <NoteConflictBanner key={noteId} note={editor.note} title={formatNoteDate(date)} conflicts={versionConflicts} roster={roster}
      onResolved={() => { void notesChanged(noteId); }} onKeptBoth={(note) => { void notesChanged(note.id, { kind: "saved", note, previous: null }); }} /> : null}
    {starConflict?.entityId === noteId ? <NoteStarConflict key={`star:${noteId}`} conflict={starConflict} onResolved={() => notesChanged(noteId)} /> : null}
    {!editor.loadError ? <NoteEditor ref={body} noteKey={noteId} value={editor.text.body} label="Daily Note Text" placeholder="Write about the day" mode={syntax} readOnly={readOnly} files={files}
      onChange={(value) => editor.edit({ body: value })} onLeave={leave}
      onSearchLinks={searchLinks} onSearchEntities={searchEntities}
      onOpenLink={(title) => void act(async () => {
        await beforeOpen();
        const day = title.trim();
        if (localDay(day)) { onOpenNote?.(`daily:${day}`); return; }
        const found = await mailClient.findNoteByTitle(title);
        if (found) { onOpenNote?.(found.id); return; }
        const note = await mailClient.createNote(title, "");
        void notesChanged(note.id, { kind: "saved", note, previous: null });
        onOpenNote?.(note.id);
      })}
      onOpenEntity={(href) => void act(async () => {
        if (!parseNoteReference(href)) throw new Error("Invalid note reference");
        await beforeOpen();
        await onOpenEntity?.(href);
      })} /> : null}
    {editor.saveState.kind === "error" ? <p className="form-error" role="alert">{editor.saveState.message}</p> : null}
    {actionError ? <p className="form-error" role="alert">{actionError}</p> : null}
  </div>;
}
