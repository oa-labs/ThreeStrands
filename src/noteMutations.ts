import { useEffect, useRef } from "react";
import { listen } from "@tauri-apps/api/event";
import { logBackgroundFailure } from "./errors";
import { mailClient } from "./data/client";
import type { Note } from "./domain";
import { noteTargetKey, readNoteDraft, type NoteTarget } from "./noteDrafts";
import { extractNoteEntityLinks, noteReferenceKey, noteReferenceSeriesKey, type NoteBacklink, type NoteReference } from "./noteEntities";
import { WORKSPACE_DATA_CHANGED_EVENT, type WorkspaceDataChangedPayload } from "./mcpSettings";

type NoteOwner = { flush(): Promise<void>; unsaved(): boolean; version?(): string | null };
const owners = new Map<string, Set<NoteOwner>>();

export function registerNoteOwner(key: string, owner: NoteOwner) {
  const editors = owners.get(key) ?? new Set();
  editors.add(owner);
  owners.set(key, editors);
  return () => {
    editors.delete(owner);
    if (!editors.size) owners.delete(key);
  };
}

export async function prepareNoteMutation(id: string) {
  const editors = [...owners.get(id) ?? []];
  const owner = editors.find((editor) => editor.unsaved()) ?? editors[0];
  const before = owner?.version?.();
  for (const editor of editors) await editor.flush();
  if (editors.some((editor) => editor.unsaved())) throw new Error("This note has unsaved changes. Open Note to resolve them first.");
  if (readNoteDraft(id)) throw new Error("This note has a saved draft. Open Note to resolve it first.");
  return { before, after: owner?.version?.() };
}

type NoteChangeDetails = {
  kind?: "saved" | "metadata" | "publication";
  note?: Note | null;
  previous?: Note | null;
  editor?: symbol;
};

export type NoteChange = NoteChangeDetails & {
  /** Null means the writer did not identify which notes changed. */
  ids: readonly string[] | null;
  backlinkTargets: ReadonlySet<string> | null;
};

type NoteListener = (change: NoteChange) => unknown;
const listeners = new Set<NoteListener>();
let stopNative: (() => void) | undefined;
const noteReads = new Map<string, Promise<Note | null>>();
const backlinkReads = new Map<string, Promise<NoteBacklink[]>>();

function shareRead<T>(pending: Map<string, Promise<T>>, key: string, read: () => Promise<T>): Promise<T> {
  const existing = pending.get(key);
  if (existing) return existing;
  const request = read();
  pending.set(key, request);
  const clear = () => { if (pending.get(key) === request) pending.delete(key); };
  void request.then(clear, clear);
  return request;
}

export function readChangedNote(target: NoteTarget) {
  return shareRead(noteReads, noteTargetKey(target), () => target.kind === "daily" ? mailClient.getDailyNote(target.date) : mailClient.getNote(target.id));
}

export function readNoteBacklinks(reference: NoteReference) {
  return shareRead(backlinkReads, noteReferenceKey(reference), () => mailClient.noteBacklinks(reference));
}

export function affectsNote(change: NoteChange, id: string) {
  return change.kind !== "publication" && (change.ids === null || change.ids.includes(id));
}

export function affectsNoteContent(change: NoteChange) {
  return change.kind !== "publication" && change.kind !== "metadata";
}

/** Known saves name the old and new link targets. Unknown writes and title or
 * Trash changes can also change a meeting's indirect wiki-link destination. */
function backlinkTargets(details: NoteChangeDetails): ReadonlySet<string> | null {
  const { previous, note } = details;
  if (details.kind !== "saved" || !note || (previous && previous.title !== note.title)) return null;
  try {
    const targets = new Set<string>();
    for (const body of [previous?.body, note.body]) {
      if (!body?.includes("threestrands:")) continue;
      for (const { reference } of extractNoteEntityLinks(body).links) {
        // IMAP aliases can make two conversation references equivalent.
        targets.add(reference.kind === "conversation" ? "conversation" : noteReferenceKey(reference));
        const series = noteReferenceSeriesKey(reference);
        if (series) targets.add(series);
      }
    }
    return targets;
  } catch {
    return null;
  }
}

export function affectsBacklinks(change: NoteChange, reference: NoteReference, rows: readonly NoteBacklink[]) {
  if (!affectsNoteContent(change)) return false;
  if (!change.backlinkTargets || change.ids === null) return true;
  if (change.previous === null && reference.kind === "event") return true;
  return change.backlinkTargets.has(reference.kind === "conversation" ? "conversation" : noteReferenceKey(reference))
    || rows.some((row) => change.ids?.includes(row.noteId) && Boolean(row.reference));
}

export function affectsNoteTasks(change: NoteChange) {
  if (!affectsNoteContent(change)) return false;
  if (change.kind !== "saved" || change.ids === null || change.previous === undefined) return true;
  // Deliberately conservative. A body may contain legacy task syntax, and a
  // save can change the guarded version even when the task text is identical.
  return [change.previous?.body, change.note?.body].some((body) => body && /\([ xX]?\)[ \t]|threestrands:/u.test(body));
}

export async function notesChanged(ids: string | readonly string[] | null, details: NoteChangeDetails = {}) {
  const change = { ...details, ids: typeof ids === "string" ? [ids] : ids, backlinkTargets: backlinkTargets(details) };
  if (change.ids === null) noteReads.clear();
  else for (const id of change.ids) noteReads.delete(id);
  if (affectsNoteContent(change)) backlinkReads.clear();
  await Promise.all([...listeners].map(async (listener) => {
    try {
      await listener(change);
    } catch (reason) {
      logBackgroundFailure("Note change consumer")(reason);
    }
  }));
}

export function subscribeNoteChanges(listener: NoteListener) {
  listeners.add(listener);
  if (!stopNative && "__TAURI_INTERNALS__" in window) {
    let active = true;
    let unlisten: (() => void) | undefined;
    stopNative = () => { active = false; unlisten?.(); };
    void listen<WorkspaceDataChangedPayload>(WORKSPACE_DATA_CHANGED_EVENT, ({ payload }) => {
      if (!active || payload?.kind !== "notes") return;
      const ids = payload.noteIds;
      if (ids?.length === 0) return;
      void notesChanged(ids ?? null);
    }).then((stop) => { if (active) unlisten = stop; else stop(); })
      .catch(logBackgroundFailure("Note data listener"));
  }
  return () => {
    listeners.delete(listener);
    if (!listeners.size) {
      stopNative?.();
      stopNative = undefined;
    }
  };
}

export function useNoteChanges(changed: NoteListener | null) {
  const latest = useRef(changed);
  latest.current = changed;
  const enabled = changed !== null;
  useEffect(() => enabled ? subscribeNoteChanges((change) => latest.current?.(change)) : undefined, [enabled]);
}

export async function changeNoteItem(noteId: string, markerId: string, expected: string, patch: { checked?: boolean; task?: boolean }) {
  const prepared = await prepareNoteMutation(noteId);
  // Advance only through the editor's own successful flush.
  const version = prepared.before === expected ? prepared.after ?? expected : expected;
  const note = await mailClient.patchNoteItem(noteId, markerId, version, patch.checked, patch.task);
  await notesChanged(noteId, { note });
  return note;
}
