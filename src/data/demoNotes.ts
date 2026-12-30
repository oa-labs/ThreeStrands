import { noteItemRanges, extractNoteEntityLinks, MAX_NOTE_TASKS, noteReferenceKey, noteReferenceSeriesKey, contactNoteReferences, type NoteDocument } from "../noteEntities";
import type { ContactProfile, Thread, ThreadTask, ScheduleEvent, Note, NoteBacklink, NoteLinks, NoteSave, NoteSearchHit, NoteSummary, NoteTitle } from "../domain";
import { collapseWhitespace, extractWikiLinks, noteTitleKey, rewriteWikiLinks } from "../noteWikiLinks";
import { notePlainText, noteProseText, notePreview, noteInlineText } from "../notePreview";
import { insertMeetingLine, meetingLine, meetingNoteTitle } from "../noteMeetings";
import { meetingBlocks } from "../meetingExcerpt";
import { MAX_ADDITION_QUOTE_CHARS } from "../addToNotePolicy";
import { appendBlock, composeAddition } from "../noteAdditions";
import type { MailClient } from "./clientTypes";
import type { DemoNoteSeed } from "./demoDataset";

type DemoNotes = Pick<MailClient, "noteTaskWarnings" | "noteLinkChoices" | "resolveNoteEvent" | "noteDocument" | "listNoteTasks" | "patchNoteItem" | "noteBacklinks" | "resolveNoteConversation" | "resolveNoteContact" | "addToNote" | "undoAddToNote" | "addMeetingToDailyNote" | "listRecentNotes" | "listStarredNotes" | "listPublishedNotes" | "setNoteStarred" | "setNoteExcludeFromAi" | "listNotesDoneBetween" | "getNote" | "getDailyNote" | "createNote" | "updateNote" | "saveDailyNote" | "recordNoteVisit" | "searchNotes" | "listTrashedNotes" | "listDailyNoteDates" | "trashNote" | "restoreNote" | "deleteNote" | "suggestNoteTitles" | "findNoteByTitle" | "noteLinks" | "notesStorage" | "chooseNotesExportFolder" | "exportNotes" | "chooseNotesImportFolder" | "importNotes" | "importNoteFile" | "addNoteAttachment" | "noteAttachment" | "noteAttachmentImage" | "openNoteAttachment" | "saveNoteAttachment" | "noteAttachmentPreview" | "setNoteAttachmentStar">;

const DATE = /^\d{4}-\d{2}-\d{2}$/;
const clean = collapseWhitespace;
const key = noteTitleKey;

/** A note's title, or why it can't be used, by the native rules (db/notes.rs). */
function noteTitle(title: string): string {
  const cleaned = clean(title);
  if (!cleaned) throw new Error("A note needs a title");
  if ([...cleaned].length > 200) throw new Error("A note title can be at most 200 characters");
  if (/[[\]|]/.test(cleaned)) throw new Error("A note title can't contain [, ], or |");
  if (DATE.test(cleaned)) throw new Error("A date names that day's daily note; choose another title");
  return cleaned;
}

const preview = notePreview;
/** Most characters of a backlink's line, as natively (MAX_LINK_CONTEXT_CHARS). */
const LINK_CONTEXT_CHARS = 160;
/** A backlink's line as text, cut with an ellipsis, as natively. */
const linkContext = (line: string) => {
  const text = [...notePlainText(line)];
  return text.length <= LINK_CONTEXT_CHARS ? text.join("") : `${text.slice(0, LINK_CONTEXT_CHARS - 1).join("")}…`;
};

/** In-memory notes for the browser demo and tests, following the native store's rules. */
export function createDemoNotes(sources: { threads(): Thread[]; tasks(): ThreadTask[]; events(): ScheduleEvent[]; contacts?(): ContactProfile[] | Promise<ContactProfile[]> } = { threads: () => [], tasks: () => [], events: () => [] }, seeds: readonly DemoNoteSeed[] = []): DemoNotes {
  const notes = new Map<string, Note>();
  const provisional = new Map<string, string>();
  const itemId = (noteId: string, body: string, item: ReturnType<typeof noteItemRanges>[number], occurrence: number) => {
    if (item.id) return item.id;
    const key = JSON.stringify([noteId, body.slice(item.textStart, item.end), occurrence]);
    if (!provisional.has(key)) provisional.set(key, crypto.randomUUID());
    return provisional.get(key)!;
  };
  const normalize = (id: string, body: string) => {
    const items = noteItemRanges(body);
    if (items.filter((item) => item.task).length > MAX_NOTE_TASKS) throw new Error("This note has too many tasks (maximum 500)");
    extractNoteEntityLinks(body);
    const seen = new Set<string>();
    const markers = items.map((item, i) => { const marker = itemId(id, body, item, i); const duplicate = seen.has(marker); seen.add(marker); return { item, marker: duplicate ? crypto.randomUUID() : marker, duplicate }; });
    for (const { item, marker, duplicate } of markers.reverse()) if (item.task && (!item.id || duplicate)) {
      const before = body.slice(0, item.end).replace(duplicate ? /[ \t]*<!-- threestrands-task:[^\n]* -->$/ : /$^/, "");
      body = before + ` <!-- threestrands-task:${marker} -->` + body.slice(item.end);
    }
    return body;
  };
  const visits = new Map<string, string>();
  // Each change gets a distinct, increasing time, as the native store's versions do.
  let clock = Date.now();
  const now = () => new Date(++clock).toISOString();
  const titleTaken = (title: string, id: string) => [...notes.values()].some((note) => note.id !== id && !note.trashed && key(note.title) === key(title));
  const edit = (note: Note, title: string, body: string): Note => {
    if (note.trashed) throw new Error("Restore this note to edit it");
    if (note.title === title && note.body === body) return note;
    if (note.title !== title && titleTaken(title, note.id)) throw new Error(`A note named “${title}” already exists`);
    const next = { ...note, title, body: normalize(note.id, body), updatedAt: now() };
    notes.set(next.id, next);
    return next;
  };
  const summary = (note: Note): NoteSummary => ({ id: note.id, title: note.title, dailyDate: note.dailyDate, preview: preview(note.body), updatedAt: note.updatedAt, visitedAt: visits.get(note.id) ?? null, starred: Boolean(note.starred), trashedAt: note.trashedAt });
  const existing = (id: string) => {
    const note = notes.get(id);
    if (!note) throw new Error("Note not found");
    return note;
  };
  const setTrashed = (id: string, trashed: boolean): Note => {
    const note = existing(id);
    if (note.trashed === trashed) return structuredClone(note);
    if (!trashed && !note.dailyDate && titleTaken(note.title, id)) throw new Error(`A note named “${note.title}” already exists. Rename that note, then restore this one.`);
    const next = { ...note, trashed, trashedAt: trashed ? now() : null };
    notes.set(id, next);
    return structuredClone(next);
  };
  const document = (note: Note): NoteDocument => {
    const items = noteItemRanges(note.body).map((item, index) => ({ ...item, id: itemId(note.id, note.body, item, index), persisted: Boolean(item.id), title: noteInlineText(note.body.slice(item.textStart, item.end).replace(/<!--.*?-->/g, "").trim()) }));
    const { links } = extractNoteEntityLinks(note.body);
    return { items, links, warning: null };
  };
  // Seeds load in order, so the last one is the most recently changed note.
  for (const [index, seed] of seeds.entries()) {
    const time = now();
    const daily = "dailyDate" in seed;
    if (daily && !DATE.test(seed.dailyDate)) throw new Error("That isn't a valid date");
    const title = daily ? seed.dailyDate : noteTitle(seed.title);
    if (!daily && titleTaken(title, "")) throw new Error(`A note named “${title}” already exists`);
    const id = daily ? `daily:${seed.dailyDate}` : `demo-note-seed-${index}`;
    if (notes.has(id)) throw new Error(`${title} is seeded twice`);
    notes.set(id, { id, title, body: normalize(id, seed.body), dailyDate: daily ? seed.dailyDate : null, createdAt: time, updatedAt: time, trashed: false, trashedAt: null });
  }
  return {
    async noteLinkChoices(kind, query) {
      const conversation = sources.threads().slice().sort((a, b) => b.lastMessageAt.localeCompare(a.lastMessageAt)).map((thread) => ({ label: thread.subject || "(No subject)", detail: `${thread.participants.join(", ")} · ${thread.accountId}`, sentAt: thread.lastMessageAt, reference: { version: 1 as const, kind: "conversation" as const, id: thread.providerThreadId, account: thread.accountId } }));
      if (kind === "contact") return ((await sources.contacts?.()) ?? []).flatMap((contact) => {
        const reference = contactNoteReferences(contact.addresses)[0];
        return reference ? [{ label: contact.displayName?.trim() || reference.id, detail: contact.addresses.join(" · "), reference: { ...reference, ...(!contact.id.startsWith("derived:") ? { contact: contact.id } : {}) } }] : [];
      }).filter((choice) => `${choice.label} ${choice.detail}`.toLowerCase().includes(query.trim().toLowerCase())).slice(0, 50);
      const ordinaryTasks = sources.tasks().map((task) => ({ label: task.title, detail: task.accountId, reference: { version: 1 as const, kind: "task" as const, id: task.id } }));
      const noteTasks = [...notes.values()].filter((note) => !note.trashed).flatMap((note) => document(note).items.filter((item) => item.task).map((item) => ({ label: item.title, detail: `Note · ${note.title}`, reference: { version: 1 as const, kind: "task" as const, id: item.id, note: note.id } })));
      const events = sources.events().flatMap((event) => {
        const reference = { version: 1 as const, kind: "event" as const, id: event.id, account: event.accountId, calendar: event.calendarId };
        return [{ label: event.title, detail: `${event.accountId} · ${event.calendarId} · ${event.start}${event.seriesId ? " · This occurrence" : ""}`, reference }, ...(event.seriesId ? [{ label: event.title, detail: `${event.accountId} · Entire series`, reference: { ...reference, id: event.seriesId } }] : [])];
      });
      return (kind === "conversation" ? conversation : kind === "task" ? [...ordinaryTasks, ...noteTasks] : events).filter((choice) => `${choice.label}${kind === "conversation" ? ` ${choice.detail}` : ""}`.toLowerCase().includes(query.toLowerCase())).slice(0, 50);
    },
    async resolveNoteEvent(reference) { return structuredClone(sources.events().find((event) => event.accountId === reference.account && event.calendarId === reference.calendar && (event.id === reference.id || event.seriesId === reference.id)) ?? null); },
    async noteDocument(id) { return document(existing(id)); },
    async noteTaskWarnings() { return []; },
    async listNoteTasks(completed) {
      const tasks = [...notes.values()].filter((note) => !note.trashed).flatMap((note) => document(note).items.filter((item) => item.task).map((item) => ({ id: `note:${note.id}:${item.id}`, markerId: item.id, noteId: note.id, noteTitle: note.title, title: item.title, checked: item.checked, updatedAt: note.updatedAt, completedAt: item.checked ? note.updatedAt : null, conflicted: false, ...(item.origin ? { origin: item.origin } : {}) })));
      if (!completed) return tasks;
      const start = Date.parse(completed.start);
      const end = Date.parse(completed.end);
      return tasks.filter((task) => {
        const at = Date.parse(task.completedAt ?? "");
        return task.checked && at >= start && at < end;
      });
    },
    async patchNoteItem(id, marker, expected, checked, task) {
      const note = existing(id);
      if (note.updatedAt !== expected || note.trashed) throw new Error("This note changed. Open it to resolve your changes.");
      const item = document(note).items.find((item) => item.id === marker);
      if (!item) throw new Error("This item changed. Open its note to try again.");
      const round = task ?? item.task, state = (checked ?? item.checked) ? "x" : " ";
      let body = note.body;
      if (!item.persisted && (item.task || round)) body = body.slice(0, item.end) + ` <!-- threestrands-task:${item.id} -->` + body.slice(item.end);
      body = body.slice(0, item.markerStart) + (round ? `(${state})` : `[${state}]`) + body.slice(item.markerEnd);
      return structuredClone(edit(note, note.title, body));
    },
    async noteBacklinks(reference) {
      const target = noteReferenceKey(reference);
      const active = [...notes.values()].filter((note) => !note.trashed);
      const rows: NoteBacklink[] = active.flatMap((note) => { const link = document(note).links.find((link) => noteReferenceKey(link.reference) === target || noteReferenceSeriesKey(link.reference) === target); return link ? [{ noteId: note.id, title: note.title, dailyDate: note.dailyDate, context: link.context, reference: link.reference }] : []; });
      if (reference.kind === "event") for (const row of [...rows].filter((row) => row.dailyDate)) {
        const note = existing(row.noteId);
        for (const block of meetingBlocks(note.body, (link) => link.kind === "event" && (noteReferenceKey(link) === target || noteReferenceSeriesKey(link) === target)).filter((block) => block.kind === "excerpt")) {
          const line = note.body.slice(block.start, block.end).split("\n")[0] ?? "";
          const links = extractWikiLinks(line);
          if (links.length !== 1) continue;
          const firstLink = links[0];
          if (!firstLink) continue;
          const linked = active.filter((note) => !note.dailyDate && key(note.title) === key(firstLink.title)).sort((a, b) => a.id.localeCompare(b.id))[0];
          if (linked && !rows.some((row) => row.noteId === linked.id)) rows.push({ noteId: linked.id, title: linked.title, dailyDate: null, context: linkContext(line) });
        }
      }
      return rows;
    },
    async resolveNoteContact(reference) {
      const contacts = await sources.contacts?.() ?? [];
      return (contacts.find((contact) => contact.id === reference.contact) ?? contacts.find((contact) => contact.addresses.includes(reference.id)))?.id ?? null;
    },
    async resolveNoteConversation(reference) { return sources.threads().find((thread) => thread.accountId === reference.account && thread.providerThreadId === reference.id)?.id ?? null; },
    async addToNote(request) {
      const source = sources.threads().find((item) => item.id === request.thread);
      if (!source) throw new Error("Conversation unavailable on this device");
      if (request.files.length) throw new Error("Copying files into notes needs the ThreeStrands app");
      if (request.quote !== null && [...request.quote].length > MAX_ADDITION_QUOTE_CHARS) throw new Error(`That passage is longer than ${MAX_ADDITION_QUOTE_CHARS} characters. Select less of the message.`);
      const reference = { version: 1 as const, kind: "conversation" as const, id: source.providerThreadId, account: source.accountId };
      const id = request.target.kind === "note" ? request.target.id : `demo-note-${crypto.randomUUID()}`;
      const note = request.target.kind === "note" ? notes.get(id) : undefined;
      if (request.target.kind === "new") {
        if (request.expected !== null) throw new Error("A new note has no earlier version");
        if (titleTaken(noteTitle(request.target.title), id)) throw new Error(`A note named “${noteTitle(request.target.title)}” already exists`);
      } else {
        const daily = /^daily:\d{4}-\d{2}-\d{2}$/.test(id);
        if (!note && !daily) throw new Error("Note not found");
        if ((note?.updatedAt ?? null) !== request.expected || note?.trashed) throw new Error("This note changed. Open it before adding to it.");
        if (extractNoteEntityLinks(note?.body ?? "").unclosedFence) throw new Error("This note ends inside a code block. Open it before adding to it.");
      }
      const previousBody = note?.body ?? "";
      const linkPresent = document(note ?? { body: "" } as Note).links.some((link) => noteReferenceKey(link.reference) === noteReferenceKey(reference));
      const block = composeAddition({ quote: request.quote, subject: source.subject, reference, dateLabel: request.dateLabel, linkPresent, draft: request.draft });
      if (block === null) return { note: structuredClone(note!), added: false, previousBody, createdNote: false, attachments: [] };
      const body = appendBlock(previousBody, block, request.draft !== undefined || !block.startsWith("- "));
      let next: Note;
      if (request.target.kind === "new") {
        const time = now();
        next = { id, title: noteTitle(request.target.title), body: normalize(id, body), dailyDate: null, createdAt: time, updatedAt: time, trashed: false, trashedAt: null };
      } else if (note) next = edit(note, note.title, body);
      else { const date = id.slice("daily:".length), time = now(); next = { id, title: date, body: normalize(id, body), dailyDate: date, createdAt: time, updatedAt: time, trashed: false, trashedAt: null }; }
      notes.set(id, next);
      return { note: structuredClone(next), added: true, previousBody, createdNote: request.target.kind === "new", attachments: [] };
    },
    async undoAddToNote(request) {
      const note = notes.get(request.noteId);
      if (!note || note.trashed || note.updatedAt !== request.expected) throw new Error("This note changed after it was added to. Open Note to remove the addition.");
      const restored = edit(note, note.title, request.previousBody);
      return request.moveToTrash ? setTrashed(restored.id, true) : structuredClone(restored);
    },
    async addMeetingToDailyNote(date, entry) {
      if (!DATE.test(date)) throw new Error("Invalid date");
      const id = `daily:${date}`, note = notes.get(id);
      const restoredDailyNote = Boolean(note?.trashed);
      const title = entry.linkNote ? meetingNoteTitle(entry.name, date, entry.dateFormat ?? "long") : null;
      const line = meetingLine(entry, title), previousBody = note?.body ?? "";
      if (note && document(note).links.some((link) => noteReferenceKey(link.reference) === noteReferenceKey(entry.event))) {
        const current = restoredDailyNote ? setTrashed(id, false) : structuredClone(note);
        return { note: current, added: false, previousBody, restoredDailyNote, meetingNote: null, createdMeetingNote: false };
      }
      const body = insertMeetingLine(previousBody, line);
      if (body === null) throw new Error("That day's note has a code block that never closes where the meeting would go. Open it before adding this meeting.");
      let meetingNote: Note | null = null, createdMeetingNote = false;
      if (title !== null) {
        meetingNote = [...notes.values()].find((other) => !other.trashed && !other.dailyDate && key(other.title) === key(title)) ?? null;
        if (!meetingNote) {
          const time = now();
          meetingNote = { id: `demo-note-${crypto.randomUUID()}`, title: noteTitle(title), body: "", dailyDate: null, createdAt: time, updatedAt: time, trashed: false, trashedAt: null };
          createdMeetingNote = true;
        }
      }
      const next = note ? edit({ ...note, trashed: false, trashedAt: null }, note.title, body) : { id, title: date, body: normalize(id, body), dailyDate: date, createdAt: now(), updatedAt: now(), trashed: false, trashedAt: null };
      notes.set(id, next);
      if (createdMeetingNote && meetingNote) notes.set(meetingNote.id, meetingNote);
      return { note: structuredClone(next), added: true, previousBody, restoredDailyNote, meetingNote: meetingNote && structuredClone(meetingNote), createdMeetingNote };
    },
    /** Mirrors `list_notes_done_between` in `src-tauri/src/db/notes.rs`. */
    async listNotesDoneBetween(start, end, limit) {
      const from = Date.parse(start), to = Date.parse(end);
      return [...notes.values()].filter((note) => !note.trashed).flatMap((note) => {
        const updated = Date.parse(note.updatedAt), created = Date.parse(note.createdAt);
        const edited = Boolean(note.starred) && updated > created && updated >= from && updated < to;
        return edited || (note.dailyDate === null && created >= from && created < to)
          ? [{ id: note.id, title: note.title, preview: preview(note.body), at: edited ? note.updatedAt : note.createdAt, edited }] : [];
      })
        .sort((a, b) => Date.parse(b.at) - Date.parse(a.at) || a.id.localeCompare(b.id))
        .slice(0, limit);
    },
    async listRecentNotes(limit) {
      return [...notes.values()].filter((note) => !note.trashed)
        .sort((a, b) => b.updatedAt.localeCompare(a.updatedAt) || a.id.localeCompare(b.id))
        .slice(0, limit)
        .map(summary);
    },
    async listStarredNotes(limit) {
      return [...notes.values()].filter((note) => note.starred && !note.trashed)
        .sort((a, b) => b.updatedAt.localeCompare(a.updatedAt) || a.id.localeCompare(b.id))
        .slice(0, limit).map(summary);
    },
    async listPublishedNotes() { return []; },
    async setNoteStarred(id, starred) {
      const note = existing(id);
      if (note.trashed) throw new Error("Restore this note before starring it");
      note.starred = starred;
      return structuredClone(note);
    },
    async setNoteExcludeFromAi(id, excluded) {
      const note = existing(id);
      if (note.trashed) throw new Error("Restore this note before changing its AI exclusion");
      note.excludeFromAi = excluded;
      return structuredClone(note);
    },
    async listTrashedNotes(limit) {
      return [...notes.values()].filter((note) => note.trashed)
        .sort((a, b) => (b.trashedAt ?? "").localeCompare(a.trashedAt ?? "") || a.id.localeCompare(b.id))
        .slice(0, limit)
        .map(summary);
    },
    async listDailyNoteDates(from, to) {
      if (!DATE.test(from) || !DATE.test(to)) throw new Error("That isn't a valid date");
      return [...notes.values()]
        .filter((note) => note.dailyDate && note.dailyDate >= from && note.dailyDate <= to && !note.trashed && note.body.trim())
        .map((note) => note.dailyDate!)
        .sort();
    },
    async trashNote(id) {
      return setTrashed(id, true);
    },
    async restoreNote(id) {
      return setTrashed(id, false);
    },
    async deleteNote(id) {
      if (!existing(id).trashed) throw new Error("Move this note to Trash before deleting it");
      notes.delete(id);
      visits.delete(id);
    },
    async getNote(id) {
      return structuredClone(notes.get(id) ?? null);
    },
    async getDailyNote(date) {
      if (!DATE.test(date)) throw new Error("That isn't a valid date");
      return structuredClone(notes.get(`daily:${date}`) ?? null);
    },
    async createNote(title, body) {
      const cleaned = noteTitle(title);
      if (titleTaken(cleaned, "")) throw new Error(`A note named “${cleaned}” already exists`);
      const time = now();
      const note: Note = { id: `demo-note-${crypto.randomUUID()}`, title: cleaned, body, dailyDate: null, createdAt: time, updatedAt: time, trashed: false, trashedAt: null };
      note.body = normalize(note.id, note.body);
      notes.set(note.id, note);
      return structuredClone(note);
    },
    async updateNote(id, title, body, expectedUpdatedAt): Promise<NoteSave> {
      const current = notes.get(id) ?? null;
      // A note in Trash is never current, as natively.
      if (current?.updatedAt !== expectedUpdatedAt || current.trashed) return { saved: false, note: structuredClone(current) };
      const oldKey = key(current.title);
      const next = edit(current, current.dailyDate ? current.title : noteTitle(title), body);
      if (key(next.title) === oldKey) return { saved: true, note: structuredClone(next) };
      // Links in other notes follow a rename, as natively.
      let updated = 0;
      for (const other of [...notes.values()]) {
        if (other.id === id || other.trashed) continue;
        const rewritten = rewriteWikiLinks(other.body, oldKey, next.title);
        if (rewritten === null) continue;
        notes.set(other.id, { ...other, body: rewritten, updatedAt: now() });
        updated++;
      }
      return { saved: true, note: structuredClone(next), relink: { updated, keptOldLink: [] } };
    },
    async notesStorage() {
      const usedBytes = [...notes.values()].reduce((total, note) => total + new TextEncoder().encode(JSON.stringify(note)).length, 0);
      return { usedBytes, limitBytes: 3 * 1024 * 1024, attachmentCount: 0, attachmentBytes: 0 };
    },
    // The browser demo keeps no files.
    async addNoteAttachment() {
      throw new Error("Adding files to notes needs the ThreeStrands app");
    },
    async noteAttachment() {
      return null;
    },
    async noteAttachmentImage() {
      return null;
    },
    async openNoteAttachment() {
      throw new Error("Opening files needs the ThreeStrands app");
    },
    async saveNoteAttachment() {
      throw new Error("Saving files needs the ThreeStrands app");
    },
    async noteAttachmentPreview() {
      return null;
    },
    async setNoteAttachmentStar() {
      throw new Error("The browser demo keeps no files in notes");
    },
    // The browser demo has no folders to write to.
    async chooseNotesExportFolder() {
      return null;
    },
    async exportNotes() {
      throw new Error("Exporting notes needs the ThreeStrands app");
    },
    async chooseNotesImportFolder() {
      return null;
    },
    async importNotes() {
      throw new Error("Importing notes needs the ThreeStrands app");
    },
    async importNoteFile() {
      throw new Error("Importing a Markdown file needs the ThreeStrands app");
    },
    async suggestNoteTitles(query, limit) {
      const wanted = noteTitleKey(query);
      const recent = (note: Note) => [visits.get(note.id) ?? "", note.updatedAt].sort().at(-1)!;
      return [...notes.values()]
        .filter((note) => !note.trashed && !note.dailyDate && key(note.title).includes(wanted))
        .sort((a, b) => Number(!key(a.title).startsWith(wanted)) - Number(!key(b.title).startsWith(wanted)) || recent(b).localeCompare(recent(a)))
        .slice(0, limit)
        .map((note): NoteTitle => ({ id: note.id, title: note.title, dailyDate: note.dailyDate }));
    },
    async findNoteByTitle(title) {
      const note = [...notes.values()].find((item) => !item.trashed && key(item.title) === noteTitleKey(title));
      return note ? { id: note.id, title: note.title, dailyDate: note.dailyDate } : null;
    },
    async noteLinks(id): Promise<NoteLinks> {
      const note = notes.get(id);
      if (!note) throw new Error("Note not found");
      const backlinks = [...notes.values()]
        .filter((other) => other.id !== id && !other.trashed)
        .sort((a, b) => b.updatedAt.localeCompare(a.updatedAt))
        .flatMap((other) => extractWikiLinks(other.body)
          .filter((link) => noteTitleKey(link.title) === key(note.title))
          .map((link) => ({ noteId: other.id, title: other.title, dailyDate: other.dailyDate, context: linkContext(link.context) })));
      const links: string[] = [];
      for (const link of extractWikiLinks(note.body)) {
        if (!links.some((title) => noteTitleKey(title) === noteTitleKey(link.title))) links.push(link.title);
      }
      const exists = (title: string) => [...notes.values()].some((other) => !other.trashed && key(other.title) === noteTitleKey(title));
      return { backlinks, unlinked: links.filter((title) => noteTitleKey(title) !== key(note.title) && !exists(title)), links };
    },
    async saveDailyNote(date, body, expectedUpdatedAt): Promise<NoteSave> {
      if (!DATE.test(date)) throw new Error("That isn't a valid date");
      const current = notes.get(`daily:${date}`) ?? null;
      if ((current?.updatedAt ?? null) !== expectedUpdatedAt || current?.trashed) return { saved: false, note: structuredClone(current) };
      if (current) return { saved: true, note: structuredClone(edit(current, current.title, body)) };
      if (!body) return { saved: true, note: null };
      const time = now();
      const note: Note = { id: `daily:${date}`, title: date, body, dailyDate: date, createdAt: time, updatedAt: time, trashed: false, trashedAt: null };
      note.body = normalize(note.id, note.body);
      notes.set(note.id, note);
      return { saved: true, note: structuredClone(note) };
    },
    async recordNoteVisit(id) {
      if (notes.has(id)) visits.set(id, now());
    },
    async searchNotes(query, limit, scope = "active") {
      const words = collapseWhitespace(query.toLowerCase()).split(" ").filter(Boolean);
      if (!words.length || scope === "published") return [];
      const saturated = (hits: number, weight: number, saturation: number) => hits > 0 ? weight * (hits / (hits + saturation)) : 0;
      const countWordMatches = (text: string) => (text.toLowerCase().match(/[\p{L}\p{N}]+/gu) ?? [])
        .filter((token) => words.some((word) => token.startsWith(word))).length;
      const nowMs = Date.parse(now());
      const ranked: { note: Note; tier: number; score: number; lastActive: string }[] = [];
      for (const note of notes.values()) {
        if (scope !== "all" && note.trashed !== (scope === "trash")) continue;
        if (scope === "starred" && !note.starred) continue;
        const title = note.title.toLowerCase();
        const proseBody = noteProseText(note.body);
        const fullBody = notePlainText(note.body);
        const prose = `${note.title} ${proseBody}`.toLowerCase();
        const full = `${note.title} ${fullBody}`.toLowerCase();
        const tier = words.every((word) => title.includes(word)) ? 0
          : words.every((word) => prose.includes(word)) ? 1
          : words.every((word) => full.includes(word)) ? 2
          : -1;
        if (tier < 0) continue;
        const titleHits = countWordMatches(note.title);
        const proseHits = countWordMatches(proseBody);
        const linkHits = Math.max(0, countWordMatches(fullBody) - proseHits);
        const base = saturated(titleHits, 10, 2) + saturated(proseHits, 4, 4) + saturated(linkHits, 1, 4);
        const visited = visits.get(note.id) ?? "";
        const lastActive = visited > note.updatedAt ? visited : note.updatedAt;
        const activeMs = Date.parse(lastActive);
        const ageDays = Number.isFinite(nowMs) && Number.isFinite(activeMs) ? Math.max(0, (nowMs - activeMs) / 86_400_000) : 36_500;
        ranked.push({ note, tier, score: base / (1 + ageDays / 180), lastActive });
      }
      return ranked
        .sort((a, b) => a.tier - b.tier
          || b.score - a.score
          || Number(Boolean(a.note.dailyDate)) - Number(Boolean(b.note.dailyDate))
          || b.lastActive.localeCompare(a.lastActive)
          || a.note.id.localeCompare(b.note.id))
        .slice(0, limit)
        .map(({ note }): NoteSearchHit => ({ id: note.id, title: note.title, dailyDate: note.dailyDate, matchSnippet: preview(note.body), trashed: note.trashed, starred: Boolean(note.starred) }));
    },
  };
}
