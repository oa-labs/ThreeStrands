import { refreshSyncedData } from "./refreshSyncedData";
import { usePullToRefresh } from "./usePullToRefresh";
import { PullToRefreshStatus } from "./PullToRefreshStatus";
import { useWorkspaceBackdrop } from "./TodayBackdrop";
import { formatDateTime, formatTimeOrDate } from "./dateFormatting";
import { NoteLinkPicker } from "./NoteLinkPicker";
import { markdownEntityLink, parseNoteReference, type NoteDocument } from "./noteEntities";
import { affectsNote, changeNoteItem, notesChanged, prepareNoteMutation, useNoteChanges } from "./noteMutations";
import { useCallback, useEffect, useId, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type ReactNode } from "react";
import { ArrowLeft, Broom, CalendarDays, Check, ClipboardList, ChevronLeft, ChevronRight, CircleCheck, Copy, FilePlus, FileUp, GitCompareArrows, Globe, Mail, NotebookText, Plus, RotateCcw, Search, Star, Trash2, UserRound, X } from "lucide-react";
import type { CalendarOption, ContactProfile, Note, NoteLinks, NoteRelink, NoteSearchHit, NoteSearchScope, NoteSummary, ScheduleEvent } from "./domain";
import { mailClient } from "./data/client";
import { errorMessage, logBackgroundFailure } from "./errors";
import { formatHistoryDate } from "./contactContext";
import { isEditableTarget } from "./commands";
import { ICON_SIZE } from "./iconSizes";
import { SEARCH_INPUT_ATTRIBUTES } from "./searchInputAttributes";
import { escapeDismissPending } from "./useEscapeDismiss";
import { useWorkspaceCommands } from "./workspaceCommands";
import { PanelResizeHandle, useNoteListWidth } from "./PanelResizeHandle";
import { WorkspaceContextRail } from "./WorkspaceContextRail";
import { ContextRow, ContextSection } from "./ContextSections";
import { NoteChecklistSection } from "./NoteChecklistSection";
import { InlineConfirm } from "./InlineConfirm";
import { NoteEditor, type NoteEditorHandle, type NoteLinkSuggestion } from "./NoteEditor";
import { noteFiles } from "./noteAttachments";
import { noteTitleKey } from "./noteWikiLinks";
import { notePreview } from "./notePreview";
import { PublishNoteDialog } from "./PublishNoteDialog";
import { notePublishingClient, type PublishingPreview } from "./notePublishingClient";
import { copyNoteToClipboard } from "./noteClipboard";
import { NoteCleanupDialog } from "./NoteCleanupDialog";
import { NewNoteDialog } from "./NewNoteDialog";
import { NoteConflictBanner } from "./NoteConflictBanner";
import { NoteStarConflict } from "./NoteStarConflict";
import { noteConflictsById } from "./noteConflicts";
import { noteTargetKey, parseNoteTargetKey, readLastNoteTarget, todayTarget, writeLastNoteTarget, type NoteTarget } from "./noteDrafts";
import { forgetNoteScrollPosition } from "./noteScrollPositions";
import { readNotesSearchState, writeNotesSearchState, type NotesListView } from "./noteSearchState";
import { formatNoteDate } from "./noteDates";
import { NoteMatchSnippet, noteLabel } from "./NoteMatchSnippet";
import { useNoteSyntaxMode } from "./noteSyntaxMode";
import { useNoteEditor } from "./useNoteEditor";
import { useNoteScrollPosition } from "./useNoteScrollPosition";
import { replicatedSyncConflicts, replicatedSyncDeviceRoster, type DeviceRosterEntry, type FrontierConflict } from "./replicatedSync";
import { plural } from "./plural";
import type { Notice } from "./useNotice";
import type { NotesRequest } from "./useWorkspaces";
import { formatShortcut } from "./shortcutLabels";
import { FormattingHints } from "./FormattingHints";
import { scrollBehavior } from "./useReaderActions";
import { NotesDayCalendar } from "./NotesDayCalendar";
import { CalendarAgenda } from "./CalendarAgenda";
import { parseCalendarDate } from "./DatePickerField";
import { addDays, dateInputValue, formatEventTime } from "./calendarTime";
import { meetingEventReference } from "./meetingNoteEntry";
import { noteReferenceHref, noteReferenceKey } from "./noteEntities";

/** Most notes the Recent list shows. */
const RECENT_LIMIT = 200;
/** Most notes the Trash list shows. */
const TRASH_LIMIT = 200;
/** Most notes the `[[` picker offers. */
const LINK_SUGGESTIONS = 8;
/** Most of a note's links checked against saved contacts for People. */
const PEOPLE_LOOKUPS = 30;
/** Most notes a search lists. */
const SEARCH_LIMIT = 50;
const SEARCH_DELAY_MS = 150;
/** How long a note stays open before a visit counts for search and link suggestions. */
export const NOTE_VISIT_DELAY_MS = 2500;
/** How long "Saved" stays after a save before it clears. */
const SAVED_SHOWN_MS = 2000;
/** How long "Copied" stays after copying a note before it clears. */
const COPIED_SHOWN_MS = 1500;
const summaryTarget = (note: { id: string; dailyDate: string | null }): NoteTarget => note.dailyDate ? { kind: "daily", date: note.dailyDate } : { kind: "note", id: note.id };
const formatTime = (value: string) => formatTimeOrDate(new Date(value));
const exactTime = (value: string) => formatDateTime(new Date(value));

/** Each linked kind's glyph in the Links section. */
const LINK_ICON = { conversation: <Mail size={ICON_SIZE.sm} />, task: <CircleCheck size={ICON_SIZE.sm} />, event: <CalendarDays size={ICON_SIZE.sm} /> } as const;

type Row = { key: string; target: NoteTarget; title: string; detail: ReactNode; date?: string; trashed?: boolean; starred?: boolean };

/** A `[[link]]` that names a day opens that day's note. */
const linkedDay = (title: string) => {
  const date = title.trim();
  if (!/^\d{4}-\d{2}-\d{2}$/.test(date)) return null;
  const [year, month, day] = date.split("-").map(Number);
  const parsed = new Date(year!, month! - 1, day);
  return parsed.getFullYear() === year && parsed.getMonth() === month! - 1 && parsed.getDate() === day ? date : null;
};

/** What a rename did to links elsewhere, in a sentence. */
export function relinkMessage({ updated, keptOldLink }: NoteRelink): string | null {
  const parts: string[] = [];
  if (updated) parts.push(`Updated links in ${updated} ${updated === 1 ? "note" : "notes"}.`);
  if (keptOldLink.length) {
    const names = keptOldLink.map((title) => linkedDay(title) ? formatNoteDate(title) : `“${title}”`).join(", ");
    parts.push(`${names} ${keptOldLink.length === 1 ? "keeps" : "keep"} the old link, because changing ${keptOldLink.length === 1 ? "it" : "them"} would make ${keptOldLink.length === 1 ? "it" : "them"} too long to sync or would settle a conflict.`);
  }
  return parts.length ? parts.join(" ") : null;
}

/**
 * Notes: the note list on the left, the open note in the middle, and its
 * context on the right. The list is read mode, where Space and Shift+Space
 * page the open note; the note is a writing surface entered with Enter or a
 * click and left with Escape. Trash sits at
 * the bottom of the list, and a trashed note opens read-only. The rail's
 * calendar opens any day's note, and a daily note lists that day's agenda,
 * where Add Note writes a meeting into it.
 */
export function NotesWorkspace({ request = null, onRequestConsumed, refreshKey = "", onOpenContact, onOpenEntity, onReturn, onOpenPublishingSettings, onOpenAiSettings, onOpenSyncSettings, onNotice, calendars, onOpenEvent, onAddNote, renderMeetingPreparation, meetingPreparation, onMeetingPreparationChange, onPreparationVisibilityChange, noteFormattingAi = false }: {
  noteFormattingAi?: boolean;
  onOpenAiSettings?(): void;
  onOpenSyncSettings?(): void;
  onNotice?(notice: Notice | null): void;
  request?: NotesRequest | null;
  onOpenEntity?(href: string): Promise<void>;
  onReturn?(): void;
  onOpenPublishingSettings?(): void;
  /** Acknowledge the request after selecting its target. */
  onRequestConsumed?(id: number): void;
  refreshKey?: string;
  /** Opens a saved contact in Contacts, for the People section. */
  onOpenContact?(id: string): void;
  /** The user's calendars; a daily note lists its day's agenda when there are any. */
  calendars?: CalendarOption[];
  onOpenEvent?(event: ScheduleEvent): void;
  /** Add Note on an agenda event: records the meeting in its day's note. */
  onAddNote?(event: ScheduleEvent): void;
  /** Preparation stays beside the note editor rather than replacing Today. */
  renderMeetingPreparation?(event: ScheduleEvent, close: () => void, noteId: string): ReactNode;
  onPreparationVisibilityChange?(visible: boolean): void;
  meetingPreparation?: { noteId: string; event: ScheduleEvent } | null;
  onMeetingPreparationChange?(next: { noteId: string; event: ScheduleEvent } | null): void;
}) {
  const [target, setTarget] = useState<NoteTarget>(() => readLastNoteTarget() ?? todayTarget());
  const sky = useWorkspaceBackdrop("notes");
  const [initialSearch] = useState(readNotesSearchState);
  const [selectedView, setListView] = useState<NotesListView>(initialSearch.listView);
  const [includeTrash, setIncludeTrash] = useState(initialSearch.includeTrash);
  const [searchOpen, setSearchOpen] = useState(Boolean(initialSearch.query.trim()));
  const [recent, setRecent] = useState<NoteSummary[]>([]);
  const [starred, setStarred] = useState<NoteSummary[]>([]);
  const starredIds = useMemo(() => new Set(starred.map((note) => note.id)), [starred]);
  const [published, setPublished] = useState<NoteSummary[]>([]);
  const [conflicts, setConflicts] = useState<Map<string, FrontierConflict[]>>(() => new Map());
  const [conflictNotes, setConflictNotes] = useState<Map<string, Note>>(() => new Map());
  const conflictReview = useRef(Symbol());
  const [returnToSyncSettings, setReturnToSyncSettings] = useState(false);
  const noteTabs: { view: NotesListView; label: string }[] = [{ view: "notes", label: "All Notes" }];
  if (starred.length) noteTabs.push({ view: "starred", label: "Starred" });
  if (published.length) noteTabs.push({ view: "published", label: "Published" });
  if (conflicts.size) noteTabs.push({ view: "conflicts", label: `Conflicts (${conflicts.size})` });
  const listView = selectedView === "trash" || noteTabs.some(({ view }) => view === selectedView) ? selectedView : "notes";
  const canCycleViews = listView !== "trash" && noteTabs.length > 1;
  const [publishedError, setPublishedError] = useState<string | null>(null);
  const [trashed, setTrashed] = useState<NoteSummary[]>([]);
  const [listError, setListError] = useState<string | null>(null);
  const [query, setQuery] = useState(initialSearch.query);
  const scope: NoteSearchScope = listView === "notes" ? (includeTrash ? "all" : "active") : listView === "conflicts" ? "all" : listView;
  const [result, setResult] = useState<{ query: string; scope: NoteSearchScope; hits: NoteSearchHit[] } | null>(null);
  const searchCurrent = result?.query === query && result.scope === scope;
  const hits = query.trim() ? searchCurrent ? result.hits : [] : null;
  const [searchRevision, setSearchRevision] = useState(0);
  const [calendarRevision, setCalendarRevision] = useState(0);
  const searchStateRef = useRef({ query, scope });
  searchStateRef.current = { query, scope };
  const searchVersion = useRef(0);
  useEffect(() => { writeNotesSearchState({ query, listView: selectedView, includeTrash }); }, [query, selectedView, includeTrash]);
  const [creating, setCreating] = useState(false);
  const [publishing, setPublishing] = useState<PublishingPreview | null>(null);
  const [cleanup, setCleanup] = useState<{ key: string; source: string } | null>(null);
  const [focusEditor, setFocusEditor] = useState(false);
  const [roster, setRoster] = useState<DeviceRosterEntry[]>([]);
  const [confirmingDelete, setConfirmingDelete] = useState(false);
  const [busy, setBusy] = useState(false);
  const [textSelected, setTextSelected] = useState(false);
  const [actionError, setActionError] = useState<string | null>(null);
  const [links, setLinks] = useState<{ noteId: string; links: NoteLinks } | null>(null);
  const [entityDocument, setEntityDocument] = useState<(NoteDocument & { noteId: string; version: string }) | null>(null);
  const [localPreparing, setLocalPreparing] = useState<{ noteId: string; event: ScheduleEvent } | null>(null);
  const preparing = onMeetingPreparationChange ? meetingPreparation : localPreparing;
  const setPreparing = onMeetingPreparationChange ?? setLocalPreparing;
  const [railVisible, setRailVisible] = useState(false);
  const preparationPane = useRef<HTMLDivElement>(null);
  const preparationTrigger = useRef<string | null>(null);
  const focusPreparation = useRef(false);
  const [linkPicker, setLinkPicker] = useState(false);
  const [people, setPeople] = useState<ContactProfile[]>([]);
  const [agendaEventsByKey, setAgendaEventsByKey] = useState<Map<string, ScheduleEvent>>(() => new Map());
  const [resolvedLinkEvents, setResolvedLinkEvents] = useState<Map<string, ScheduleEvent | null>>(() => new Map());
  const [relinkNotice, setRelinkNotice] = useState<string | null>(null);
  /** The note Copy last succeeded for, while its check is showing. */
  const [copiedKey, setCopiedKey] = useState<string | null>(null);
  /** The note last saved here, so "Saved" confirms typing rather than greeting every note opened. */
  const [lastSave, setLastSave] = useState<{ noteId: string } | null>(null);
  // Each save is a new object, so a later save restarts the wait.
  useEffect(() => {
    if (!lastSave) return;
    const timer = window.setTimeout(() => setLastSave(null), SAVED_SHOWN_MS);
    return () => window.clearTimeout(timer);
  }, [lastSave]);
  const rows = useRef(new Map<string, HTMLButtonElement>());
  const editorPane = useRef<HTMLDivElement>(null);
  const [editorPaneNode, setEditorPaneNode] = useState<HTMLDivElement | null>(null);
  const attachEditorPane = useCallback((node: HTMLDivElement | null) => {
    editorPane.current = node;
    setEditorPaneNode(node);
  }, []);
  const listPane = useRef<HTMLDivElement>(null);
  const search = useRef<HTMLInputElement>(null);
  const focusSearchOnOpen = useRef(false);
  const titleInput = useRef<HTMLInputElement>(null);
  const body = useRef<NoteEditorHandle>(null);
  const copiedTimer = useRef<number | null>(null);
  const syntaxMode = useNoteSyntaxMode();
  const listSize = useNoteListWidth();
  const today = todayTarget();
  const todayKey = noteTargetKey(today);
  const selectedKey = noteTargetKey(target);
  // Files go to the open note: its id, which for a day not yet written in is that day's note id.
  const openKey = useRef(selectedKey);
  useEffect(() => { openKey.current = selectedKey; });
  const files = useMemo(() => noteFiles(() => openKey.current, setActionError), []);
  useEffect(() => () => {
    if (copiedTimer.current !== null) window.clearTimeout(copiedTimer.current);
  }, []);

  const loadRecent = useCallback(() => {
    return mailClient.listRecentNotes(RECENT_LIMIT).then((notes) => { setRecent(notes); setListError(null); return true; }, (reason) => { setListError(errorMessage(reason)); return false; });
  }, []);
  const starLoadVersion = useRef(0);
  const loadStarred = useCallback(() => {
    const version = ++starLoadVersion.current;
    return mailClient.listStarredNotes(RECENT_LIMIT).then((notes) => {
      if (version === starLoadVersion.current) {
        setStarred(notes);
        if (!notes.length) setListView((current) => current === "starred" ? "notes" : current);
      }
      return true;
    }, (reason) => { setListError(errorMessage(reason)); return false; });
  }, []);
  const publicationLoadVersion = useRef(0);
  const loadPublished = useCallback(() => {
    const version = ++publicationLoadVersion.current;
    return mailClient.listPublishedNotes(RECENT_LIMIT).then((notes) => {
      if (version === publicationLoadVersion.current) {
        setPublished(notes);
        if (!notes.length) setListView((current) => current === "published" ? "notes" : current);
        setPublishedError(null);
      }
      return true;
    }, (reason) => {
      if (version === publicationLoadVersion.current) setPublishedError(errorMessage(reason));
      return false;
    });
  }, []);
  const loadTrash = useCallback(() => {
    return mailClient.listTrashedNotes(TRASH_LIMIT).then((notes) => { setTrashed(notes); setListError(null); return true; }, (reason) => { setListError(errorMessage(reason)); return false; });
  }, []);
  const conflictLoadVersion = useRef(0);
  const loadConflicts = useCallback(() => {
    const version = ++conflictLoadVersion.current;
    return replicatedSyncConflicts().then((found) => {
      const byNote = noteConflictsById(found);
      const otherCount = found.filter((conflict) => conflict.entityType !== "note").length;
      if (version === conflictLoadVersion.current) {
        setConflicts(byNote);
        if (!byNote.size) setListView((current) => current === "conflicts" ? "notes" : current);
        if (byNote.size) void replicatedSyncDeviceRoster().then(setRoster, logBackgroundFailure("Sync device names"));
      }
      return { byNote, otherCount };
    }, logBackgroundFailure("Note conflicts"));
  }, []);
  const patchNoteLists = useCallback((note: Note) => {
    const patch = (current: NoteSummary[], include: boolean, insert: boolean, limit: number) => {
      const summary = current.find((item) => item.id === note.id);
      if (!include) return summary ? current.filter((item) => item.id !== note.id) : current;
      if (!summary && !insert) return current;
      const updated: NoteSummary = { id: note.id, title: note.title, dailyDate: note.dailyDate, preview: notePreview(note.body), updatedAt: note.updatedAt, visitedAt: summary?.visitedAt ?? null, trashedAt: note.trashedAt, starred: note.starred };
      // A note keeps its place while it is being written in.
      return summary ? current.map((item) => item.id === note.id ? updated : item) : [updated, ...current].slice(0, limit);
    };
    setRecent((current) => patch(current, !note.trashed, true, RECENT_LIMIT));
    setStarred((current) => patch(current, !note.trashed && Boolean(note.starred), false, RECENT_LIMIT));
    setPublished((current) => patch(current, !note.trashed, false, RECENT_LIMIT));
    setTrashed((current) => patch(current, note.trashed, true, TRASH_LIMIT));
  }, []);
  const select = useCallback((next: NoteTarget) => { setTarget(next); setCleanup(null); setPublishing(null); setConfirmingDelete(false); setActionError(null); setRelinkNotice(null); }, []);
  const linksVersion = useRef(0);
  const loadLinks = useCallback((noteId: string | null) => {
    const version = ++linksVersion.current;
    if (!noteId) { setLinks(null); return; }
    return mailClient.noteLinks(noteId).then((found) => { if (version === linksVersion.current) setLinks({ noteId, links: found }); }, logBackgroundFailure("Note links"));
  }, []);
  const openNoteId = useRef<string | null>(null);
  const onSaved = useCallback((note: Note, relink?: NoteRelink) => {
    setLastSave({ noteId: note.id });
    if (relink) setRelinkNotice(relinkMessage(relink));
  }, []);
  const editor = useNoteEditor(target, { onSaved, onReplaced: (note) => select({ kind: "note", id: note.id }) });
  useEffect(() => { openNoteId.current = editor.note?.id ?? null; });
  const { refresh } = editor;
  const loadLists = useCallback(() => Promise.all([loadRecent(), loadStarred(), loadPublished(), loadTrash(), loadConflicts()]),
    [loadRecent, loadStarred, loadPublished, loadTrash, loadConflicts]);
  const refreshNotes = useCallback(async () => {
    const [synced] = await Promise.allSettled([refreshSyncedData()]);
    const results = await Promise.all([loadLists(), loadLinks(openNoteId.current), refresh()]).then(([lists]) => lists);
    setCalendarRevision((value) => value + 1);
    files.retry();
    const search = searchStateRef.current;
    if (search.query.trim()) {
      const version = ++searchVersion.current;
      const hits = await mailClient.searchNotes(search.query, SEARCH_LIMIT, search.scope);
      if (version === searchVersion.current && search.query === searchStateRef.current.query && search.scope === searchStateRef.current.scope) {
        setResult({ ...search, hits });
      }
    }
    if (synced.status === "rejected") throw synced.reason;
    if (results.includes(false)) throw new Error("Notes could not be fully refreshed.");
  }, [loadLists, loadLinks, refresh, files]);
  const pull = usePullToRefresh(listPane, refreshNotes);
  const noteId = editor.note?.id ?? null;
  useEffect(() => {
    let active = true;
    const version = editor.note?.updatedAt ?? "";
    setEntityDocument((current) => current?.noteId === noteId ? current : null);
    if (noteId) void mailClient.noteDocument(noteId).then((value) => { if (active) setEntityDocument({ ...value, noteId, version }); }, (e) => { if (active) setActionError(errorMessage(e)); });
    return () => { active = false; };
  }, [noteId, editor.note?.updatedAt]);
  useNoteChanges((change) => {
    setSearchRevision((value) => value + 1);
    if (change.kind === "publication") return loadPublished();
    if (change.editor === conflictReview.current) return undefined;
    if (change.kind === "metadata") return Promise.all([loadRecent(), loadStarred()]);

    const open = openNoteId.current;
    const { note, previous } = change;
    if (change.ids === null || change.ids.length !== 1 || note === undefined) {
      if (change.ids === null || change.ids.some((id) => id.startsWith("daily:"))) setCalendarRevision((value) => value + 1);
      if (affectsNote(change, selectedKey)) files.retry();
      return Promise.all([loadLists(), loadLinks(open)]);
    }

    if (note) patchNoteLists(note);
    else {
      setRecent((current) => current.filter((item) => !change.ids?.includes(item.id)));
      setTrashed((current) => current.filter((item) => !change.ids?.includes(item.id)));
      setStarred((current) => current.filter((item) => !change.ids?.includes(item.id)));
      setPublished((current) => current.filter((item) => !change.ids?.includes(item.id)));
    }
    if (change.ids[0]?.startsWith("daily:") && (previous === undefined || Boolean(previous?.body.trim() && !previous.trashed) !== Boolean(note?.body.trim() && !note.trashed))) {
      setCalendarRevision((value) => value + 1);
    }
    // Wiki links can change when either the source or its target changes.
    const linksChanged = open === note?.id || previous === undefined ||
      note?.title !== previous?.title || note?.trashed !== previous?.trashed ||
      Boolean(note?.body.includes("[[") || previous?.body.includes("[["));
    if (change.kind !== "saved" && affectsNote(change, selectedKey)) files.retry();
    if (note && previous?.trashed !== note.trashed && change.kind !== "saved") {
      return Promise.all([loadStarred(), loadPublished(), linksChanged && loadLinks(open)]);
    }
    if (linksChanged) return loadLinks(note === null && affectsNote(change, open ?? "") ? null : open);
    return undefined;
  });
  const pendingFocus = useRef<Extract<NotesRequest, { kind: "note" }> | null>(null);
  useEffect(() => { void loadLinks(noteId); }, [noteId, loadLinks]);
  // People: the note's contact references, then its links whose titles are
  // saved contacts' names, up to PEOPLE_LOOKUPS lookups in all.
  const linkTitles = links?.noteId === noteId ? links.links.links : null;
  const contactReferences = useMemo(() => {
    if (entityDocument?.noteId !== noteId) return [];
    const seen = new Set<string>();
    return entityDocument.links.map((link) => link.reference).filter((reference) => reference.kind === "contact" && !seen.has(reference.id) && seen.add(reference.id));
  }, [entityDocument, noteId]);
  useEffect(() => {
    if (!linkTitles?.length && !contactReferences.length) { setPeople([]); return; }
    let active = true;
    const referenced = contactReferences.slice(0, PEOPLE_LOOKUPS).map((reference) => mailClient.resolveNoteContact(reference).then((id) => id ? mailClient.getContactProfile(id) : null));
    const named = (linkTitles ?? []).slice(0, PEOPLE_LOOKUPS - referenced.length).map((title) => mailClient.listContactProfiles(title, 5).then((found) => found.find((contact) => contact.displayName && noteTitleKey(contact.displayName) === noteTitleKey(title))));
    void Promise.all([...referenced, ...named])
      .then((found) => {
        if (!active) return;
        const unique = new Map<string, ContactProfile>();
        for (const contact of found) if (contact) unique.set(contact.id, contact);
        setPeople([...unique.values()]);
      }, logBackgroundFailure("Linked people"));
    return () => { active = false; };
  }, [linkTitles, contactReferences]);

  useEffect(() => { void loadLists(); }, [loadLists, refreshKey]);
  useEffect(() => {
    writeLastNoteTarget(target);
  }, [target]);
  useEffect(() => {
    const timer = window.setTimeout(() => {
      void mailClient.recordNoteVisit(selectedKey).catch(logBackgroundFailure("Note visit"));
    }, NOTE_VISIT_DELAY_MS);
    return () => window.clearTimeout(timer);
  }, [selectedKey]);
  useEffect(() => {
    if (!request) return;
    setQuery("");
    setListView(request.kind === "note" && request.view ? request.view : "notes");
    setReturnToSyncSettings(Boolean(request.kind === "note" && request.returnToSyncSettings));
    if (request.kind === "note") pendingFocus.current = request;
    select(request.kind === "today" ? todayTarget() : parseNoteTargetKey(request.noteId));
    onRequestConsumed?.(request.id);
  }, [request, select, onRequestConsumed]);
  useEffect(() => {
    const pending = pendingFocus.current;
    if (!pending || editor.loading || editor.note?.id !== pending.noteId || selectedKey !== pending.noteId) return;
    pendingFocus.current = null;
    requestAnimationFrame(() => {
      if (pending.markerId) body.current?.revealTask(pending.markerId);
      else if (pending.referenceHref) body.current?.revealReference(pending.referenceHref);
    });
  }, [request, selectedKey, editor.loading, editor.note]);

  useEffect(() => {
    const version = ++searchVersion.current;
    if (!query.trim()) return;
    let active = true;
    const timer = window.setTimeout(() => {
      void mailClient.searchNotes(query, SEARCH_LIMIT, scope).then((found) => { if (active && version === searchVersion.current) { setResult({ query, scope, hits: found }); setListError(null); } }, (reason) => { if (active && version === searchVersion.current) setListError(errorMessage(reason)); });
    }, SEARCH_DELAY_MS);
    return () => { active = false; window.clearTimeout(timer); };
  }, [query, scope, searchRevision]);

  const editorReady = !editor.loading && !editor.missing && !editor.loadError;
  const revealTarget = Boolean(
    (request?.kind === "note" && request.noteId === selectedKey && (request.markerId || request.referenceHref))
    || (pendingFocus.current?.noteId === selectedKey && (pendingFocus.current.markerId || pendingFocus.current.referenceHref)),
  );
  useNoteScrollPosition({
    pane: editorPaneNode,
    noteKey: selectedKey,
    ready: editorReady && editor.loadedKey === selectedKey,
    suppressRestore: revealTarget,
  });
  useEffect(() => {
    if (!focusEditor || !editorReady) return;
    setFocusEditor(false);
    requestAnimationFrame(() => body.current?.focus());
  }, [focusEditor, editorReady]);

  const linkHintId = useId();
  const excludeAiHintId = useId();
  const inTrash = Boolean(editor.note?.trashed);
  const noteConflicts = editor.note ? conflicts.get(editor.note.id) ?? [] : [];
  const starConflict = noteConflicts.find(({ field }) => field === "starred");
  const versionConflicts = noteConflicts.filter(({ field }) => field !== "starred");

  const missingConflictIdsKey = [...conflicts.keys()]
    .filter((id) => !recent.some((note) => note.id === id) && !trashed.some((note) => note.id === id) && !conflictNotes.has(id))
    .join("\n");
  useEffect(() => {
    if (!missingConflictIdsKey) return;
    const ids = missingConflictIdsKey.split("\n");
    let active = true;
    void Promise.all(
      ids.map((id) => mailClient.getNote(id).then((note) => note ? [id, note] as const : null, (reason) => {
        logBackgroundFailure("Conflicted note")(reason);
        return null;
      })),
    ).then((entries) => {
      if (!active) return;
      const found = entries.filter((entry): entry is readonly [string, Note] => entry !== null);
      if (!found.length) return;
      setConflictNotes((current) => {
        const next = new Map(current);
        for (const [id, note] of found) next.set(id, note);
        return next;
      });
    });
    return () => { active = false; };
  }, [missingConflictIdsKey]);

  const conflictIds = [...conflicts.keys()];
  const conflictIndex = editor.note ? conflictIds.indexOf(editor.note.id) : -1;
  const conflictProgress = conflictIds.length > 1 && conflictIndex >= 0
    ? { current: conflictIndex + 1, total: conflictIds.length }
    : undefined;
  const visibleHits = hits && listView === "conflicts" ? hits.filter((hit) => conflicts.has(hit.id)) : hits;
  const conflictRows: Row[] = conflictIds.map((id) => {
    const summary = recent.find((note) => note.id === id) ?? trashed.find((note) => note.id === id);
    if (summary) {
      return {
        key: summary.id,
        target: summaryTarget(summary),
        title: noteLabel(summary),
        detail: summary.preview || "No text yet",
        date: summary.trashedAt ?? summary.updatedAt,
        trashed: Boolean(summary.trashedAt),
        starred: summary.starred,
      };
    }
    const loaded = conflictNotes.get(id);
    if (loaded) {
      return {
        key: loaded.id,
        target: summaryTarget(loaded),
        title: noteLabel(loaded),
        detail: notePreview(loaded.body) || "No text yet",
        date: loaded.trashedAt ?? loaded.updatedAt,
        trashed: loaded.trashed,
        starred: loaded.starred,
      };
    }
    return {
      key: id,
      target: parseNoteTargetKey(id),
      title: id.startsWith("daily:") ? formatNoteDate(id.slice("daily:".length)) : "Untitled",
      detail: "Changed on two devices",
    };
  });

  const list: Row[] = visibleHits
    ? visibleHits.map((hit) => ({ key: hit.id, target: summaryTarget(hit), title: noteLabel(hit), detail: <NoteMatchSnippet text={hit.matchSnippet} />, trashed: hit.trashed, starred: hit.starred }))
    : listView === "trash"
      ? trashed.map((note): Row => ({ key: note.id, target: summaryTarget(note), title: noteLabel(note), detail: note.preview || "No text", date: note.trashedAt ?? note.updatedAt }))
      : listView === "conflicts"
        ? conflictRows
        : listView === "starred" || listView === "published"
          ? (listView === "starred" ? starred : published).map((note): Row => ({
            key: note.id, target: summaryTarget(note), title: noteLabel(note), detail: note.preview || "No text yet",
            date: note.updatedAt, starred: note.starred,
          }))
      : [
        { key: todayKey, target: today, title: "Today", detail: formatNoteDate(today.date) },
        ...recent.filter((note) => note.id !== todayKey).map((note): Row => ({
          key: note.id,
          target: summaryTarget(note),
          title: noteLabel(note),
          detail: note.preview || "No text yet",
          date: note.updatedAt,
        })),
      ];
  const moveSelection = (direction: 1 | -1, { focus = true }: { focus?: boolean } = {}) => {
    const index = list.findIndex((row) => row.key === selectedKey);
    const next = list[Math.max(0, Math.min(list.length - 1, index + direction))];
    if (!next) return;
    if (next.key !== selectedKey) select(next.target);
    const row = rows.current.get(next.key);
    if (focus) row?.focus();
    else row?.scrollIntoView?.({ block: "nearest" });
  };
  /** Pages the open note by most of a screen, as Space pages a message. */
  const pageNote = (direction: 1 | -1) => {
    const pane = editorPane.current;
    if (pane) pane.scrollBy({ top: direction * pane.clientHeight * 0.9, behavior: scrollBehavior() });
  };
  const focusSelectedRow = () => (rows.current.get(selectedKey) ?? rows.current.values().next().value)?.focus();
  const returnToList = () => {
    void editor.flush();
    focusSelectedRow();
  };
  /** Selects the row after `key` in the list, else the one before it, else Today. */
  const selectNeighbor = (key: string) => {
    const index = list.findIndex((row) => row.key === key);
    const next = index < 0 ? undefined : list[index + 1] ?? list[index - 1];
    select(next ? next.target : todayTarget());
  };
  const act = async (action: () => Promise<void>) => {
    if (busy) return;
    setBusy(true);
    setActionError(null);
    try { await action(); } catch (reason) { setActionError(errorMessage(reason)); } finally { setBusy(false); }
  };
  const openPublishingPreview = () => act(async () => {
    const id = editor.note?.id;
    if (!id) return;
    await editor.flush();
    if (editor.unsaved()) throw new Error("Save or resolve this note before publishing.");
    if (openNoteId.current !== id) return;
    const preview = await notePublishingClient.preview(id);
    if (openNoteId.current === id && !editor.unsaved()) setPublishing(preview);
  });
  const toggleStar = (id: string) => act(async () => {
    // The native mutation changes only the star, so unfinished titles and text stay put.
    try {
      const note = await mailClient.setNoteStarred(id, !starredIds.has(id));
      await notesChanged(id, { kind: "metadata", note });
    } catch (reason) {
      const current = await loadConflicts();
      if (!current || !current.byNote.get(id)?.some(({ field }) => field === "starred")) throw reason;
      if (openNoteId.current !== id) throw new Error("Open the note to choose whether to keep it starred.", { cause: reason });
      return;
    }
  });
  const toggleExcludeFromAi = (id: string, excluded: boolean) => act(async () => {
    const note = await mailClient.setNoteExcludeFromAi(id, excluded);
    await notesChanged(id, { kind: "metadata", note });
  });
  const handleConflictResolved = async (resolvedId: string, resolvedTitle: string) => {
    const previousOrder = [...conflicts.keys()];
    const [, , , , conflictResult] = await loadLists();
    void notesChanged(resolvedId, { editor: conflictReview.current });
    void loadLinks(openNoteId.current);
    if (!conflictResult || conflictResult.byNote.has(resolvedId)) return;
    const { byNote, otherCount } = conflictResult;
    const returnAction = onOpenSyncSettings ? { label: "Back to Replicated Sync", run: onOpenSyncSettings } : undefined;
    if (byNote.size > 0) {
      const previousIndex = previousOrder.indexOf(resolvedId);
      const after = previousIndex >= 0 ? previousOrder.slice(previousIndex + 1).find((id) => byNote.has(id)) : undefined;
      const nextId = after ?? byNote.keys().next().value!;
      const nextNote = recent.find((note) => note.id === nextId)
        ?? trashed.find((note) => note.id === nextId)
        ?? conflictNotes.get(nextId);
      select(nextNote ? summaryTarget(nextNote) : parseNoteTargetKey(nextId));
      onNotice?.({
        message: `Resolved “${resolvedTitle}” — ${plural(byNote.size, "note conflict")} remaining`,
        ...(returnToSyncSettings && returnAction ? { action: returnAction } : {}),
      });
    } else {
      if (otherCount > 0 && returnAction) {
        onNotice?.({
          message: `All note conflicts resolved — ${plural(otherCount, "other conflict")} remaining`,
          action: returnAction,
        });
      } else {
        onNotice?.({
          message: `Resolved “${resolvedTitle}” — all note conflicts resolved`,
          ...(returnToSyncSettings && returnAction ? { action: returnAction } : {}),
        });
      }
      setReturnToSyncSettings(false);
    }
  };
  const switchList = (next: NotesListView) => {
    setListView(next);
    requestAnimationFrame(focusSelectedRow);
  };
  const cycleList = (direction: 1 | -1) => {
    const index = noteTabs.findIndex(({ view }) => view === listView);
    const next = noteTabs[(index + direction + noteTabs.length) % noteTabs.length];
    if (next) switchList(next.view);
  };
  const openSearch = () => {
    if (search.current) {
      search.current.focus();
      return;
    }
    focusSearchOnOpen.current = true;
    setSearchOpen(true);
  };
  useLayoutEffect(() => {
    if (!searchOpen || !focusSearchOnOpen.current) return;
    focusSearchOnOpen.current = false;
    search.current?.focus();
  }, [searchOpen]);
  const closeSearch = () => { setQuery(""); setSearchOpen(false); requestAnimationFrame(focusSelectedRow); };
  const importNote = () => act(async () => {
    await editor.flush();
    if (editor.unsaved()) throw new Error("This note has changes that weren't saved. Resolve them before importing a note.");
    const note = await mailClient.importNoteFile();
    if (!note) return;
    await notesChanged(note.id, { kind: "saved", note, previous: null });
    // Preserve any edits made while the file picker was open, too.
    await editor.flush();
    if (editor.unsaved()) throw new Error("The imported note is in Notes. Save or resolve this note's changes before opening it.");
    setQuery("");
    setListView("notes");
    select({ kind: "note", id: note.id });
    setFocusEditor(true);
  });
  /** Opens the note a `[[link]]` names: that day's note for a date, the note with the title, or a new note with it. */
  const openLink = (title: string) => act(async () => {
    await editor.flush();
    const day = linkedDay(title);
    if (day) { setListView("notes"); select({ kind: "daily", date: day }); return; }
    const found = await mailClient.findNoteByTitle(title);
    if (found) { select(summaryTarget(found)); return; }
    const created = await mailClient.createNote(title, "");
    setListView("notes");
    void notesChanged(created.id, { kind: "saved", note: created, previous: null });
    select({ kind: "note", id: created.id });
  });
  /** Opens `date`'s note, from the calendar or the day arrows, in the Notes list. */
  const [dayChosen, setDayChosen] = useState(0);
  const selectDay = (date: string) => { setListView("notes"); select({ kind: "daily", date }); setDayChosen((count) => count + 1); };
  /** Opens the note `days` days from the open daily note's; nothing while a regular note is open. */
  const shiftDay = (days: number) => {
    const day = target.kind === "daily" ? parseCalendarDate(target.date) : null;
    if (day) selectDay(dateInputValue(addDays(day, days)));
  };
  const searchLinks = useCallback(async (query: string): Promise<NoteLinkSuggestion[]> => {
    const found = await mailClient.suggestNoteTitles(query, LINK_SUGGESTIONS);
    return found.filter((note) => note.id !== openNoteId.current).map((note) => ({ title: note.title }));
  }, []);
  const searchEntities = useCallback(async (query: string) => {
    const [contacts, conversations, tasks] = await Promise.all([mailClient.noteLinkChoices("contact", query), mailClient.noteLinkChoices("conversation", query), mailClient.noteLinkChoices("task", query)]);
    return [...contacts.slice(0, LINK_SUGGESTIONS), ...conversations.slice(0, LINK_SUGGESTIONS), ...tasks.slice(0, LINK_SUGGESTIONS)];
  }, []);
  const moveToTrash = () => act(async () => {
    const note = editor.note;
    if (!note || note.trashed || readOnly) return;
    await editor.flush();
    if (editor.unsaved()) throw new Error("This note has changes that weren't saved. Resolve them before moving it to Trash.");
    const trashed = await mailClient.trashNote(note.id);
    // Today stays at the top of the list, so its note stays open, now in Trash.
    if (listView !== "trash" && note.id !== todayKey) selectNeighbor(note.id);
    await notesChanged(note.id, { note: trashed, previous: note });
  });
  const restore = () => act(async () => {
    const note = editor.note;
    if (!note) return;
    const restored = await mailClient.restoreNote(note.id);
    await notesChanged(note.id, { note: restored, previous: note });
  });
  const deletePermanently = () => act(async () => {
    const note = editor.note;
    if (!note) return;
    await mailClient.deleteNote(note.id);
    forgetNoteScrollPosition(note.id);
    setConfirmingDelete(false);
    // Today stays at the top of the list, so its day stays open, now without a note.
    if (note.id !== todayKey) {
      if (listView === "trash") selectNeighbor(note.id);
      else select(todayTarget());
    }
    await notesChanged(note.id, { note: null, previous: note });
  });

  const stale = editor.saveState.kind === "stale" ? editor.saveState : null;
  const daily = target.kind === "daily";
  const readOnly = Boolean(stale) || editor.loading || inTrash || versionConflicts.length > 0;
  const editorTitle = daily ? formatNoteDate(target.date) : editor.text.title;
  // A daily note always has its date, so it has something to copy only once written in.
  const canCopy = Boolean(editor.text.body.trim() || (!daily && editorTitle.trim()));
  const copied = copiedKey === selectedKey;
  const preparationVisible = Boolean(preparing?.noteId === selectedKey && !inTrash && renderMeetingPreparation && railVisible);
  useLayoutEffect(() => {
    onPreparationVisibilityChange?.(preparationVisible);
    return () => onPreparationVisibilityChange?.(false);
  }, [preparationVisible, onPreparationVisibilityChange]);
  useLayoutEffect(() => {
    if (preparationVisible && focusPreparation.current) {
      focusPreparation.current = false;
      preparationPane.current?.focus();
    }
  }, [preparationVisible]);
  const openAgendaPreparation = (event: ScheduleEvent) => {
    const reference = meetingEventReference(event);
    if (!reference || !renderMeetingPreparation || inTrash || readOnly) return;
    const targetKey = selectedKey;
    void act(async () => {
      await editor.flush();
      if (editor.unsaved()) throw new Error("Resolve your unsaved note first.");
      if (openKey.current !== targetKey) return;
      preparationTrigger.current = `agenda:${noteReferenceHref(reference)}`;
      focusPreparation.current = true;
      setPreparing({ noteId: targetKey, event });
    });
  };
  const closePreparation = () => {
    if (!preparationVisible) return;
    setPreparing(null);
    requestAnimationFrame(() => {
      const trigger = [...document.querySelectorAll<HTMLButtonElement>("[data-prepare-trigger]")]
        .find((button) => button.dataset.prepareTrigger === preparationTrigger.current && !button.closest("[hidden]"));
      if (trigger) trigger.focus();
      else focusSelectedRow();
    });
  };
  const copyNote = () => act(async () => {
    if (!canCopy) return;
    await copyNoteToClipboard(editorTitle, editor.text.body);
    setCopiedKey(selectedKey);
    if (copiedTimer.current !== null) window.clearTimeout(copiedTimer.current);
    copiedTimer.current = window.setTimeout(() => setCopiedKey(null), COPIED_SHOWN_MS);
  });
  const editorShown = !editor.loadError && !editor.missing;
  const canStar = Boolean(editorShown && editor.note && !inTrash && !readOnly && !starConflict && !busy);
  const canTrash = Boolean(editorShown && editor.note && !inTrash && !readOnly && !busy);
  const canLink = editorShown && !readOnly;
  const canWrite = editorShown && !readOnly;
  const canCopyNote = editorShown && canCopy && !busy;
  useWorkspaceCommands("notes", {
    ...(preparationVisible ? { "meetings.closePrepare": closePreparation } : {}),
    ...(list.length > 0 ? { "notes.next": () => moveSelection(1), "notes.previous": () => moveSelection(-1) } : {}),
    ...(!busy ? { "notes.new": () => setCreating(true) } : {}),
    "notes.search": openSearch,
    ...(canStar ? { "notes.star": () => void toggleStar(editor.note!.id) } : {}),
    ...(canCopyNote ? { "notes.copy": () => void copyNote() } : {}),
    ...(canCycleViews ? { "notes.nextView": () => cycleList(1), "notes.previousView": () => cycleList(-1) } : {}),
    ...(canTrash ? { "notes.trash": () => void moveToTrash() } : {}),
    ...(canLink ? { "notes.link": () => setLinkPicker(true) } : {}),
    ...(editorShown ? { "notes.pageDown": () => pageNote(1), "notes.pageUp": () => pageNote(-1) } : {}),
    ...(canWrite ? { "notes.write": () => setFocusEditor(true) } : {}),
    ...(daily ? { "notes.previousDay": () => shiftDay(-1), "notes.nextDay": () => shiftDay(1) } : {}),
    "notes.goToday": () => selectDay(todayTarget().date),
  });

  const entityItemsCurrent = entityDocument?.noteId === noteId && entityDocument?.version === editor.note?.updatedAt;
  const saved = !editor.loading && editor.saveState.kind !== "saving" && !editor.dirty && Boolean(editor.note) && lastSave?.noteId === editor.note?.id;
  const status = editor.loading ? "Loading note…" : editor.saveState.kind === "saving" ? "Saving…" : editor.dirty ? "Not saved yet" : saved ? "Saved" : "";
  // Contact references are listed under People rather than Links.
  const entityLinks = useMemo(
    () => (entityDocument?.noteId === noteId ? entityDocument.links : []).filter((link, index, all) => link.reference.kind !== "contact" && all.findIndex((other) => other.href === link.href) === index),
    [entityDocument, noteId],
  );
  const handleVisibleAgendaEvents = useCallback((events: readonly ScheduleEvent[]) => {
    const next = new Map<string, ScheduleEvent>();
    for (const event of events) {
      const ref = meetingEventReference(event);
      if (ref) next.set(noteReferenceKey(ref), event);
    }
    setAgendaEventsByKey(next);
  }, []);
  useEffect(() => {
    if (!daily) setAgendaEventsByKey(new Map());
  }, [daily, selectedKey]);
  // Resolve cached event titles for event links not already shown in the daily agenda.
  useEffect(() => {
    const unresolved = entityLinks.filter((link) => link.reference.kind === "event" && !(daily && agendaEventsByKey.has(noteReferenceKey(link.reference))));
    if (!unresolved.length) return;
    let active = true;
    void Promise.all(unresolved.map(async (link) => [link.href, await mailClient.resolveNoteEvent(link.reference).catch(() => null)] as const)).then((entries) => {
      if (!active) return;
      setResolvedLinkEvents((current) => {
        const next = new Map(current);
        for (const [href, event] of entries) next.set(href, event);
        return next;
      });
    });
    return () => { active = false; };
  }, [entityLinks, daily, agendaEventsByKey]);

  return <section className="notes-workspace" aria-label="Notes" onKeyDown={(event) => {
    if (event.defaultPrevented || event.metaKey || event.ctrlKey || event.altKey || isEditableTarget(event.target)) return;
    if (event.key === "Escape" && searchOpen) { event.preventDefault(); event.stopPropagation(); closeSearch(); return; }
    if (event.key === "Escape" && onReturn) { event.preventDefault(); onReturn(); return; }
    if (!(event.target instanceof HTMLElement) || !event.target.closest(".notes-list")) return;
    // Space pages the open note from the list, rather than choosing the row again.
    if (event.code === "Space") { event.preventDefault(); event.stopPropagation(); pageNote(event.shiftKey ? -1 : 1); return; }
    if (!["j", "k", "ArrowDown", "ArrowUp"].includes(event.key)) return;
    event.preventDefault(); event.stopPropagation();
    moveSelection(["j", "ArrowDown"].includes(event.key) ? 1 : -1);
  }}>
    <header className="notes-header" data-sky={sky.skyAttr}>
      {sky.backdrop}
      <div className="notes-header-title">
        <span className="eyebrow">Notebook</span>
        <div className="notes-title-row">
          <h1>Notes</h1>
          {onReturn ? <button type="button" className="btn-link" onClick={onReturn}>Back to Mail</button> : null}
        </div>
      </div>
      <div className="notes-header-actions">
        <button type="button" className="btn" disabled={busy} title={`New note (${formatShortcut("Shift+n")})`} aria-keyshortcuts="Shift+N" onClick={() => setCreating(true)}><Plus size={ICON_SIZE.md} aria-hidden="true" />New Note</button>
        <button type="button" className="btn" disabled={busy || editor.loading} title="Import a Markdown file" onClick={() => void importNote()}><FileUp size={ICON_SIZE.md} aria-hidden="true" />Import Note</button>
      </div>
    </header>
    <div className="notes-workspace-body" style={{ "--notes-list-width": `${listSize.width}px` } as CSSProperties}>
      <PanelResizeHandle {...listSize} label="Resize note list" controlsId="notes-list-pane" title="Drag to resize the note list. Use arrow keys to adjust; double-click to reset." />
      <div ref={listPane} id="notes-list-pane" className="notes-list-pane" aria-busy={pull.refreshing}>
        <PullToRefreshStatus {...pull} />
        {listView !== "trash" ? <div className="mailbox-tabs notes-tabs">
          <div className="mailbox-tab-list" role="tablist" aria-label="Note views">
            {noteTabs.map(({ view, label }) => <button key={view} type="button" role="tab" data-mailbox-tab-shortcut
              aria-selected={listView === view} className={`mailbox-tab${listView === view ? " active" : ""}`}
              onClick={() => switchList(view)}>{label}</button>)}
          </div>
        </div> : null}
        {searchOpen ? <div className="notes-search">
          <label className="search-box">
            <Search size={ICON_SIZE.md} aria-hidden="true" />
            <input ref={search} type="search" {...SEARCH_INPUT_ATTRIBUTES} aria-label="Search Notes" value={query} placeholder={listView === "trash" ? "Search Trash" : listView === "published" ? "Search published notes" : listView === "conflicts" ? "Search conflicted notes" : "Search notes"}
              data-shortcut-scope="search" data-mailbox-tab-shortcut
              onChange={(event) => setQuery(event.target.value)}
              onKeyDown={(event) => {
                if (event.nativeEvent.isComposing) return;
                if (
                  query.trim()
                  && (event.key === "ArrowDown" || event.key === "ArrowUp")
                  && !event.metaKey && !event.ctrlKey && !event.altKey && !event.shiftKey
                ) {
                  event.preventDefault();
                  event.stopPropagation();
                  moveSelection(event.key === "ArrowDown" ? 1 : -1, { focus: false });
                  return;
                }
                if (event.key === "Enter") { event.preventDefault(); search.current?.blur(); focusSelectedRow(); return; }
                if (event.key !== "Escape") return;
                event.preventDefault(); event.stopPropagation();
                closeSearch();
              }} />
            <span className="search-input-actions">
              {listView === "notes" && query.trim() ? <button type="button"
                className={`btn-icon btn-icon-sm search-toggle${includeTrash ? " active" : ""}`}
                aria-label="Include Trash" aria-pressed={includeTrash}
                title={includeTrash ? "Searching notes and Trash. Click to exclude Trash." : "Searching notes only. Click to include Trash."}
                onMouseDown={(event) => event.preventDefault()}
                onClick={() => setIncludeTrash((current) => !current)}><Trash2 size={ICON_SIZE.sm} aria-hidden="true" /></button> : null}
              <button type="button" className="btn-icon btn-icon-sm search-close" aria-label={`Close Search (${formatShortcut("Escape")})`} title={`Close search (${formatShortcut("Escape")})`}
                onMouseDown={(event) => event.preventDefault()}
                onClick={closeSearch}><X size={ICON_SIZE.sm} /></button>
            </span>
          </label>
        </div> : null}
        {listError ? <p className="form-error" role="alert">{listError}</p> : null}
        {publishedError ? <p className="form-error" role="alert">{publishedError}</p> : null}
        {listView === "trash" && !hits ? <h2 className="eyebrow notes-list-heading">Trash</h2> : null}
        <div className="notes-list" role="list" aria-label={visibleHits ? "Matching notes" : listView === "trash" ? "Trash" : listView === "starred" ? "Starred notes" : listView === "published" ? "Published notes" : listView === "conflicts" ? "Conflicted notes" : "Notes"}>
          {list.map((row) => <div key={row.key} role="listitem" className={`notes-list-item${row.key === selectedKey ? " selected" : ""}`}>
            <button type="button" data-mailbox-tab-shortcut className="notes-list-select" aria-current={row.key === selectedKey ? "true" : undefined}
              ref={(node) => { if (node) rows.current.set(row.key, node); else rows.current.delete(row.key); }}
              onClick={() => select(row.target)}
              onKeyDown={(event) => {
                // Enter takes the note into writing; other controls keep native Enter.
                if (event.key !== "Enter" || event.metaKey || event.ctrlKey || event.altKey || event.shiftKey) return;
                event.preventDefault();
                select(row.target);
                setFocusEditor(true);
              }}>
              <span className="notes-list-title-line">
                <strong className="notes-list-title">{row.title}</strong>
                {row.trashed ? <span className="eyebrow">Trash</span> : null}
                {conflicts.has(row.key) ? <span className="notes-list-conflict" title="Changed on two devices"><GitCompareArrows size={ICON_SIZE.sm} aria-hidden="true" /><span className="sr-only">Changed on two devices</span></span> : null}
                {row.date ? <time className="notes-list-date" dateTime={row.date}>{formatHistoryDate(row.date)}</time> : null}
              </span>
              <span className="notes-list-detail">{row.detail}</span>
            </button>
            {!row.trashed ? <button type="button" data-mailbox-tab-shortcut className={`btn-icon btn-icon-sm notes-list-star${starredIds.has(row.key) ? " starred" : ""}`}
              aria-label={starredIds.has(row.key) ? "Unstar" : "Star"} title={`${starredIds.has(row.key) ? "Unstar" : "Star"} ${row.title}`} aria-pressed={starredIds.has(row.key)}
              disabled={busy || conflicts.get(row.key)?.some(({ field }) => field === "starred") || (row.key === todayKey && !recent.some((note) => note.id === row.key))}
              onClick={() => void toggleStar(row.key)}><Star size={ICON_SIZE.sm} fill={starredIds.has(row.key) ? "currentColor" : "none"} aria-hidden="true" /></button> : null}
          </div>)}
        </div>
        {visibleHits && searchCurrent && !visibleHits.length ? <p className="context-status">No notes match “{query.trim()}”.</p> : null}
        {!visibleHits && listView === "trash" && !trashed.length ? <p className="context-status">Trash is empty.</p> : null}
        <div className="notes-list-footer">
          {listView !== "trash"
            ? <button type="button" className="btn btn-sm" onClick={() => { setListView("trash"); void loadTrash(); }}>
              <Trash2 size={ICON_SIZE.sm} aria-hidden="true" />Trash{trashed.length ? <span className="notes-trash-count">{trashed.length}</span> : null}
            </button>
            : <button type="button" className="btn btn-sm" onClick={() => { setListView("notes"); }}>
              <ArrowLeft size={ICON_SIZE.sm} aria-hidden="true" />Back to Notes
            </button>}
        </div>
      </div>
      <div className="notes-editor-column">
      <div ref={attachEditorPane} className="notes-editor-pane" data-shortcut-scope="compose" onBlur={(event) => {
        if (!event.currentTarget.contains(event.relatedTarget as Node | null)) void editor.flush();
      }}>
        {editor.loadError ? <p className="form-error" role="alert">{editor.loadError}</p>
          : editor.missing ? <p className="context-status">This note was deleted.</p>
          : <>
            {stale ? <div className="notes-stale" role="alert">
              <p>{stale.current?.trashed ? "This note was moved to Trash on another device after you started typing. Your text is kept here until you choose."
                : stale.current ? "This note changed on another device after you started typing. Your text is kept here until you choose."
                : "This note was deleted on another device. Your text is kept here until you choose."}</p>
              {stale.error ? <p className="form-error">{stale.error}</p> : null}
              <div className="notes-stale-actions">
                <button type="button" className="btn btn-primary" onClick={() => void editor.keepMine()}>{stale.current?.trashed ? "Restore and Keep My Text" : stale.current ? "Keep My Version" : "Keep as New Note"}</button>
                <button type="button" className="btn" onClick={editor.takeTheirs}>{stale.current && !stale.current.trashed ? "Use Other Version" : "Discard My Text"}</button>
              </div>
            </div> : null}
            {editor.note && !stale && versionConflicts.length ? <NoteConflictBanner key={editor.note.id} note={editor.note} title={editorTitle} conflicts={versionConflicts} roster={roster}
              progress={conflictProgress}
              onResolved={() => handleConflictResolved(editor.note!.id, editorTitle)}
              onKeptBoth={(note) => { void notesChanged(note.id, { kind: "saved", note, previous: null }); }} /> : null}
            {starConflict ? <NoteStarConflict key={`star:${starConflict.entityId}`} conflict={starConflict}
              progress={versionConflicts.length ? undefined : conflictProgress}
              onResolved={() => handleConflictResolved(editor.note!.id, editorTitle)} /> : null}
            {inTrash && !versionConflicts.length ? <div className="notes-trashed" role="region" aria-label="Note in Trash">
              <p>This note is in Trash. Restore it to edit it.</p>
              <div className="notes-stale-actions">
                <button type="button" className="btn btn-primary" disabled={busy} onClick={() => void restore()}><RotateCcw size={ICON_SIZE.md} aria-hidden="true" />Restore</button>
                <button type="button" className="btn btn-danger" disabled={busy} onClick={() => setConfirmingDelete(true)}>Delete Permanently</button>
              </div>
              {confirmingDelete ? <InlineConfirm ariaLabel="Delete note permanently" stacked focusCancel cancelLabel="Cancel" onCancel={() => setConfirmingDelete(false)} disabled={busy}
                title={`Delete “${editorTitle}” permanently?`}
                actions={[{ label: "Delete Permanently", className: "btn-danger", onClick: () => void deletePermanently() }]}>
                It is removed from every device that syncs with this one. This can't be undone.
              </InlineConfirm> : null}
            </div> : null}
            {actionError ? <p className="form-error" role="alert">{actionError}</p> : null}
            <div className="notes-editor-heading">
              {daily ? <div className="notes-day-title">
                <h2 className="notes-editor-title">{editorTitle}</h2>
                <button type="button" className="btn-icon btn-icon-sm" aria-label="Previous Day" title={`Previous Day (${formatShortcut("-")})`} aria-keyshortcuts="-" onClick={() => shiftDay(-1)}><ChevronLeft size={ICON_SIZE.sm} aria-hidden="true" /></button>
                <button type="button" className="btn-icon btn-icon-sm" aria-label="Next Day" title={`Next Day (${formatShortcut("=")})`} aria-keyshortcuts="=" onClick={() => shiftDay(1)}><ChevronRight size={ICON_SIZE.sm} aria-hidden="true" /></button>
              </div>
                : <input ref={titleInput} className="notes-editor-title" aria-label="Title" value={editor.text.title} readOnly={readOnly} maxLength={200}
                  {...SEARCH_INPUT_ATTRIBUTES}
                  onChange={(event) => editor.edit({ title: event.target.value })}
                  onBlur={() => void editor.flush()}
                  onKeyDown={(event) => {
                    if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); returnToList(); }
                    if (event.key === "Enter") { event.preventDefault(); body.current?.focus(); }
                  }} />}
              {editor.saveState.kind === "error" ? null : <p className="notes-save-status" role="status">{status}</p>}
              {!inTrash ? <button type="button" className="btn btn-icon" title="Cleanup formatting" aria-label="Cleanup formatting"
                disabled={busy || readOnly || !editor.text.body.trim()}
                onClick={() => setCleanup({ key: selectedKey, source: editor.text.body })}><Broom size={ICON_SIZE.lg} aria-hidden="true" /></button> : null}
              {canCopy ? <button type="button" className="btn btn-icon" title="Copy note as Markdown and formatted text"
                aria-label={copied ? "Copied" : "Copy Note"} disabled={busy} onClick={() => void copyNote()}>{copied ? <Check size={ICON_SIZE.lg} aria-hidden="true" /> : <Copy size={ICON_SIZE.lg} aria-hidden="true" />}</button> : null}
              {editor.note && !inTrash ? <button type="button" className={`btn btn-icon${starredIds.has(editor.note.id) ? " starred" : ""}`}
                aria-label={starredIds.has(editor.note.id) ? "Unstar Note" : "Star Note"} aria-pressed={starredIds.has(editor.note.id)}
                title={`Star note (${formatShortcut("s")})`} aria-keyshortcuts="s" disabled={busy || readOnly || Boolean(starConflict)} onClick={() => void toggleStar(editor.note!.id)}><Star size={ICON_SIZE.lg} fill={starredIds.has(editor.note.id) ? "currentColor" : "none"} aria-hidden="true" /></button> : null}
              {editor.note && !inTrash && notePublishingClient.available() ? <button type="button" className="btn btn-icon" title="Publish Note" aria-label="Publish Note"
                disabled={busy || readOnly} onClick={() => void openPublishingPreview()}><Globe size={ICON_SIZE.lg} aria-hidden="true" /></button> : null}
              {editor.note && !inTrash ? <button type="button" className="btn btn-icon" title={`Move to Trash (${formatShortcut("#")})`} aria-label={`Move to Trash (${formatShortcut("#")})`} aria-keyshortcuts="#" disabled={busy || readOnly} onClick={() => void moveToTrash()}><Trash2 size={ICON_SIZE.lg} aria-hidden="true" /></button> : null}
            </div>
            {relinkNotice ? <p className="notes-relink-notice" role="status">{relinkNotice}</p> : null}
            <NoteEditor ref={body} noteKey={selectedKey} value={editor.text.body} label="Note text" readOnly={readOnly} mode={syntaxMode} files={files}
              onSelectionChange={setTextSelected}
              placeholder={daily ? "Write about the day" : "Write in Markdown"}
              onChange={(value) => editor.edit({ body: value })} onLeave={returnToList}
              onOpenEntity={(href) => void act(async () => { if (!parseNoteReference(href)) throw new Error("Invalid note reference"); await editor.flush(); if (editor.unsaved()) throw new Error("Save or resolve this note before opening its link."); await onOpenEntity?.(href); })}
              onSearchLinks={searchLinks} onSearchEntities={searchEntities} onOpenLink={(title) => void openLink(title)} />
            {editor.saveState.kind === "error" ? <p className="form-error" role="alert">{editor.saveState.message}</p> : null}
          </>}
      </div>
      {textSelected && !readOnly && !editor.loading ? <div className="notes-format-note"><FormattingHints /></div> : null}
      </div>
      <WorkspaceContextRail label="Note context" pane="notes" onReturn={focusSelectedRow} onVisibilityChange={setRailVisible}>
        {preparing?.noteId === selectedKey && !inTrash && renderMeetingPreparation ? <div ref={preparationPane} className="notes-meeting-preparation" tabIndex={-1} role="group" aria-label="Meeting Preparation" onKeyDown={(event) => {
          if (event.key === "Escape" && !event.nativeEvent.isComposing && !event.defaultPrevented && event.currentTarget.contains(event.target as Node) && !escapeDismissPending()) {
            event.preventDefault(); event.stopPropagation(); closePreparation();
          }
        }}>{renderMeetingPreparation(preparing.event, closePreparation, preparing.noteId)}</div> : <>
        <NotesDayCalendar selected={daily ? target.date : null} today={today.date} onSelect={selectDay} revision={calendarRevision} reveal={dayChosen} />
        {daily && calendars?.length && onOpenEvent ? <CalendarAgenda key={target.date} today={parseCalendarDate(target.date) ?? new Date()} day="chosen" id="notes-agenda" calendarFilterKey="notes-agenda" showDate={false}
          calendars={calendars} onOpenEvent={onOpenEvent} onAddNote={onAddNote} onPrepare={renderMeetingPreparation && !inTrash ? openAgendaPreparation : undefined} onVisibleEventsChange={handleVisibleAgendaEvents} /> : null}
        {entityDocument?.warning ? <p role="alert" className="form-error">{entityDocument.warning}</p> : null}
        {entityLinks.length || !readOnly ? <ContextSection id="note-links" className="note-links" title="Links" count={entityLinks.length || undefined}
          closing={!entityLinks.length ? <div className="note-links-empty">
            <button type="button" className="btn-link" aria-describedby={linkHintId} onClick={() => setLinkPicker(true)}><span className="context-row-glyph" aria-hidden="true"><Plus size={ICON_SIZE.sm} /></span>Add link</button>
            <span id={linkHintId} hidden>Link to a contact, conversation, task, or event</span>
          </div> : undefined}
          actions={entityLinks.length && !readOnly ? <button type="button" className="btn-icon btn-icon-sm" aria-label="Link to…" title="Link to a contact, conversation, task, or event" onClick={() => setLinkPicker(true)}><Plus size={ICON_SIZE.sm} aria-hidden="true" /></button> : null}
          rows={entityLinks.map((link) => {
            const agendaEvent = link.reference.kind === "event" && daily ? agendaEventsByKey.get(noteReferenceKey(link.reference)) : undefined;
            const resolvedEvent = link.reference.kind === "event" ? (agendaEvent ?? resolvedLinkEvents.get(link.href) ?? null) : null;
            const linkTitle = resolvedEvent?.title || link.label;
            const linkDetail = resolvedEvent
              ? [formatEventTime(resolvedEvent), link.reference.account].filter(Boolean).join(" · ")
              : link.reference.account;
            const showPrepare = link.reference.kind === "event" && renderMeetingPreparation && !inTrash && !agendaEvent;
            return <ContextRow key={link.href} icon={LINK_ICON[link.reference.kind as keyof typeof LINK_ICON]} title={linkTitle} detail={linkDetail}
              actions={showPrepare ? [<button key="prepare" type="button" className="btn-icon btn-icon-sm" data-prepare-reference={link.href} data-prepare-trigger={`link:${link.href}`} aria-label={`Prepare Meeting: ${linkTitle}`} title="Prepare meeting" disabled={busy || readOnly} onClick={() => {
                const targetKey = selectedKey;
                void act(async () => {
                  await editor.flush();
                  if (editor.unsaved()) throw new Error("Resolve your unsaved note first.");
                  const event = await mailClient.resolveNoteEvent(link.reference);
                  if (!event) throw new Error("Unavailable on this device");
                  if (openKey.current !== targetKey) return;
                  preparationTrigger.current = `link:${link.href}`;
                  focusPreparation.current = true;
                  setPreparing({ noteId: targetKey, event });
                });
              }}><ClipboardList size={ICON_SIZE.sm} /></button>] : undefined}
              onActivate={() => void act(async () => { await editor.flush(); if (editor.unsaved()) throw new Error("Resolve your unsaved note first."); await onOpenEntity?.(link.href); })} />;
          })} /> : null}
        {entityDocument?.noteId === noteId && entityDocument?.items.length && !inTrash ? <NoteChecklistSection key={noteId} items={entityDocument.items}
          disabled={readOnly || busy || !entityItemsCurrent} onChange={(item, patch) => void act(async () => { await changeNoteItem(noteId!, item.id, editor.note!.updatedAt, patch); })} /> : null}
        {editor.note && links?.noteId === editor.note.id ? <>
          {links.links.backlinks.length ? <ContextSection id="notes-backlinks" className="note-backlinks" title="Backlinks" count={links.links.backlinks.length}
            rows={links.links.backlinks.map((link, index) => <ContextRow key={`${link.noteId}-${index}`} icon={<NotebookText size={ICON_SIZE.sm} />}
              title={noteLabel(link)} detail={link.context} onActivate={() => select(summaryTarget({ id: link.noteId, dailyDate: link.dailyDate }))} />)} /> : null}
          {links.links.unlinked.length && !inTrash ? <ContextSection id="notes-unlinked" title="Unlinked" count={links.links.unlinked.length}
            rows={links.links.unlinked.map((title) => <ContextRow key={title} icon={<FilePlus size={ICON_SIZE.sm} />}
              title={linkedDay(title) ? formatNoteDate(title) : title} detail={linkedDay(title) ? "No note for this day yet" : "Create this note"} disabled={busy} onActivate={() => void openLink(title)} />)} /> : null}
          {people.length && onOpenContact ? <ContextSection id="notes-people" title="People" count={people.length}
            rows={people.map((contact) => <ContextRow key={contact.id} icon={<UserRound size={ICON_SIZE.sm} />}
              title={contact.displayName ?? contact.addresses[0]} detail={contact.company ?? contact.addresses[0]} onActivate={() => onOpenContact(contact.id)} />)} /> : null}
        </> : null}
        {editor.note ? <>
          {!inTrash ? <div className="notes-ai-exclusion">
            <label className="notes-ai-exclusion-toggle">
              <input
                type="checkbox"
                checked={Boolean(editor.note.excludeFromAi)}
                disabled={busy || readOnly}
                aria-describedby={excludeAiHintId}
                onChange={(event) => void toggleExcludeFromAi(editor.note!.id, event.target.checked)}
              />
              <span>Exclude from AI</span>
            </label>
            <span id={excludeAiHintId} hidden>Excludes this note from AI meeting preparation and other AI requests; local search and reading are unaffected.</span>
          </div> : null}
          <footer className="notes-timestamps">
            <dl className="notes-details">
              <div><dt>Created</dt><dd><time dateTime={editor.note.createdAt} title={exactTime(editor.note.createdAt)}>{formatTime(editor.note.createdAt)}</time></dd></div>
              {Date.parse(editor.note.updatedAt) !== Date.parse(editor.note.createdAt) ? <div><dt>Updated</dt><dd><time dateTime={editor.note.updatedAt} title={exactTime(editor.note.updatedAt)}>{formatTime(editor.note.updatedAt)}</time></dd></div> : null}
              {editor.note.trashedAt ? <div className="notes-detail-trashed"><dt>Trashed</dt><dd><time dateTime={editor.note.trashedAt} title={exactTime(editor.note.trashedAt)}>{formatTime(editor.note.trashedAt)}</time></dd></div> : null}
            </dl>
          </footer>
        </> : <p className="context-status">{daily ? "This day's note starts when you write in it." : "Select a note to see its details."}</p>}
        </>}
      </WorkspaceContextRail>
    </div>
    {linkPicker ? <NoteLinkPicker onClose={() => setLinkPicker(false)} onSelect={async (choice) => {
      // Stabilize a provisional target before storing a durable task link.
      if (choice.reference.kind === "task" && choice.reference.note) {
        await prepareNoteMutation(choice.reference.note);
        const target = await mailClient.getNote(choice.reference.note);
        if (!target) throw new Error("Unavailable on this device");
        const doc = await mailClient.noteDocument(target.id);
        const item = doc.items.find((item) => item.id === choice.reference.id && item.task);
        if (!item) throw new Error("Unavailable on this device");
        if (!item.persisted) await changeNoteItem(target.id, item.id, target.updatedAt, { checked: item.checked });
      }
      body.current?.insert(markdownEntityLink(choice.label, choice.reference));
      setLinkPicker(false);
    }} /> : null}
    {cleanup?.key === selectedKey ? <NoteCleanupDialog source={cleanup.source}
      aiNoteId={noteFormattingAi && editor.note && !editor.note.excludeFromAi ? editor.note.id : null}
      aiBlocked={!noteFormattingAi ? "setup" : editor.note?.excludeFromAi ? "excluded" : null}
      onOpenAiSettings={onOpenAiSettings}
      stale={readOnly || busy || !editorReady || cleanup.source !== editor.text.body}
      onClose={() => setCleanup(null)} onApply={(markdown) => {
        if (readOnly || busy || !editorReady || cleanup.source !== editor.text.body) return;
        editor.edit({ body: markdown });
        setCleanup(null);
      }} /> : null}
    {publishing && publishing.note.id === noteId ? <PublishNoteDialog key={publishing.note.id} preview={publishing}
      onClose={() => setPublishing(null)} onOpenSettings={onOpenPublishingSettings} onPublicationChanged={() => { void notesChanged(publishing.note.id, { kind: "publication" }); }} /> : null}
    {creating ? <NewNoteDialog onClose={() => setCreating(false)} onCreated={(note) => {
      setCreating(false);
      setListView("notes");
      void notesChanged(note.id, { kind: "saved", note, previous: null });
      select({ kind: "note", id: note.id });
      setFocusEditor(true);
    }} /> : null}
  </section>;
}
