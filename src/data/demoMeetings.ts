import type { FollowThroughItem, FollowThroughRecord, FollowThroughSave, MeetingAgendaSave, MeetingCommitment, MeetingContext, MeetingConversation, MeetingLimits, MeetingNoteSource, MeetingOccurrence, MeetingPrepBrief, MeetingPrepSelection, MeetingPrepSourceItem, MeetingReadiness, MeetingSection, MeetingSourcePreview, PrepReservation, ScheduleEvent, Thread, ThreadTask, Note } from "../domain";
import { boundedText, insertPrepTask, meetingBlocks, occurrenceBlocks, PREP_TASK_PREFIX, type MeetingBlock } from "../meetingExcerpt";
import { insertMeetingLine, meetingLine, meetingNoteTitle } from "../noteMeetings";
import { MAX_READINESS_EVENTS } from "../meetingReadinessPolicy";
import { adhocDailyMeetingLine, followThroughSections, insertAdhocFollowThrough, insertAdhocFollowThroughInNote, insertFollowThrough } from "../meetingFollowThrough";
import { escapeMarkdownText, extractNoteEntityLinks, normalizeContactAddress, noteReferenceKey, type NoteReference } from "../noteEntities";
import { extractWikiLinks } from "../noteWikiLinks";
import type { MailClient } from "./clientTypes";

/** The native limits (`src-tauri/src/meeting_policy.rs`), so the demo bounds results the same way. */
export const DEMO_MEETING_LIMITS: MeetingLimits = { noteSources: 20, priorOccurrences: 8, excerptBytes: 4096, linkedNotePreviewBytes: 1024, attendees: 50, conversations: 10, mailLookbackDays: 90, commitments: 25, files: 10, promises: 10, relatedNotes: 8 };

type Sources = {
  events(): ScheduleEvent[];
  threads(): Thread[];
  tasks(): ThreadTask[];
  mailAccounts(): string[];
  ownAddresses(): string[];
  threadForMessage(id: string): string | null;
  addTask?(task: ThreadTask): void;
  updateTask?(task: ThreadTask): void;
  now?(): Date;
  notes: Pick<MailClient, "noteBacklinks" | "getNote" | "noteDocument" | "findNoteByTitle" | "getDailyNote" | "saveDailyNote" | "updateNote" | "createNote" | "trashNote">;
};

function bounded<T>(items: T[], limit: number): MeetingSection<T> {
  const omitted = Math.max(0, items.length - limit);
  return { status: omitted ? "limited" : "ready", items: items.slice(0, limit), omitted, message: null };
}
const unavailable = <T>(message: string): MeetingSection<T> => ({ status: "unavailable", items: [], omitted: 0, message });

/** As natively (`GENERIC_TITLE_WORDS`): words too common to say two titles share a topic. */
const GENERIC_TITLE_WORDS = new Set(["about", "accepted", "call", "catch", "chat", "check", "daily", "declined", "from", "invitation", "meeting", "meetings", "monthly", "review", "standup", "sync", "team", "tentative", "update", "updated", "updates", "weekly", "with"]);
const titleWords = (text: string) => new Set(text.split(/[^\p{L}\p{N}]+/u).map((word) => word.replace(/[A-Z]/g, (ch) => ch.toLowerCase())).filter((word) => [...word].length >= 4 && !GENERIC_TITLE_WORDS.has(word)));

const instant = (start: string) => /^\d{4}-\d{2}-\d{2}$/.test(start) ? new Date(`${start}T00:00:00`).getTime() : Date.parse(start);
const localDate = (time: number) => { const d = new Date(time); return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`; };

/** Meeting preparation for the browser demo: the native rules over in-memory data. */
export function createDemoMeetings(sources: Sources): Pick<MailClient, "meetingContext" | "meetingSourcePreview" | "prepareMeetingBrief" | "saveMeetingAgenda" | "undoMeetingAgenda" | "meetingReadiness" | "reserveMeetingPrep" | "saveMeetingFollowThrough" | "saveAdhocFollowThrough" | "undoMeetingFollowThrough"> {
  /** Receipts, as natively: a retry with the same operation returns its first result. */
  const receipts = new Map<string, {
    scope: string;
    result: FollowThroughSave;
    undone: boolean;
    dailyDate?: string;
    dailyPreviousBody?: string;
    dailyUpdatedAt?: string;
    createdMeetingNote?: boolean;
  }>();
  const agendaReceipts = new Map<string, { scope: string; result: MeetingAgendaSave; undone: boolean }>();
  /** Creates each waiting item's task and rewrites it as a link to the task,
   * as the native save does in its transaction. */
  const resolveWaitingItems = (acceptedItems: readonly FollowThroughItem[]) => {
    const waitingTaskIds: string[] = [];
    const items = acceptedItems.map((item) => {
      if (item.kind !== "waiting") return item;
      if (!/^\d{4}-\d{2}-\d{2}$/.test(item.followUp) || Number.isNaN(Date.parse(`${item.followUp}T00:00:00Z`)) || !new Date(`${item.followUp}T00:00:00Z`).toISOString().startsWith(item.followUp)) {
        throw new Error("That waiting follow-up date isn't a valid date.");
      }
      if (!sources.mailAccounts().includes(item.accountId)) throw new Error("That account isn't on this device.");
      const title = item.text.split(/\s+/u).filter(Boolean).join(" ");
      if (!title || [...title].length > 240) throw new Error("Task title must be between 1 and 240 characters");
      const now = new Date().toISOString();
      const task: ThreadTask = {
        id: `demo-task-${crypto.randomUUID()}`,
        accountId: item.accountId,
        threadId: null,
        sourceMessageId: null,
        subjectSnapshot: null,
        title,
        notes: null,
        kind: "waiting_for",
        dueKind: "date",
        dueValue: item.followUp,
        timeZone: null,
        repeatIntervalDays: null,
        status: "open",
        completionSource: null,
        evidenceText: null,
        waitAfter: null,
        createdAt: now,
        updatedAt: now,
        completedAt: null,
        goalId: null,
      };
      if (sources.addTask) sources.addTask(task);
      else sources.tasks().push(task);
      waitingTaskIds.push(task.id);
      return { kind: "link" as const, task: { version: 1 as const, kind: "task" as const, id: task.id }, title };
    });
    return { items, waitingTaskIds };
  };
  const cached = (reference: NoteReference) => sources.events().find((event) => event.accountId === reference.account && event.calendarId === reference.calendar && event.id === reference.id) ?? null;
  const notesLinking = async (reference: NoteReference) => {
    const notes: Note[] = [];
    for (const backlink of await sources.notes.noteBacklinks(reference)) {
      const note = await sources.notes.getNote(backlink.noteId);
      if (note && !note.trashed) notes.push(note);
    }
    return notes;
  };
  const toSources = (note: Note, blocks: MeetingBlock[]): MeetingNoteSource[] => blocks.map((block) => {
    const { text, truncated } = boundedText(note.body.slice(block.start, block.end), DEMO_MEETING_LIMITS.excerptBytes);
    return { noteId: note.id, title: note.title, dailyDate: note.dailyDate, revision: note.updatedAt, kind: block.kind, text, truncated, start: block.start, end: block.end };
  });

  async function context(reference: NoteReference, mailScope: string[] | null = null): Promise<MeetingContext> {
    if (reference.kind !== "event" || !reference.account || !reference.calendar) throw new Error("Invalid event reference");
    const now = sources.now?.() ?? new Date();
    const event = cached(reference);
    const key = noteReferenceKey(reference);

    const excerpts: { note: Note; block: MeetingBlock }[] = [];
    const thisSources: MeetingNoteSource[] = [];
    const seen = new Set<string>();
    for (const note of await notesLinking(reference)) {
      const blocks = occurrenceBlocks(note.body, reference);
      if (!blocks.length) continue;
      seen.add(note.id);
      thisSources.push(...toSources(note, blocks));
      for (const block of blocks) if (block.kind === "excerpt") excerpts.push({ note, block });
    }
    for (const { note, block } of excerpts) for (const link of extractWikiLinks(note.body.slice(block.start, block.end))) {
      const linked = await sources.notes.findNoteByTitle(link.title);
      const full = linked && !linked.dailyDate ? await sources.notes.getNote(linked.id) : null;
      if (!full || full.trashed || seen.has(full.id)) continue;
      seen.add(full.id);
      const { text, truncated } = boundedText(full.body, DEMO_MEETING_LIMITS.linkedNotePreviewBytes);
      thisSources.push({ noteId: full.id, title: full.title, dailyDate: null, revision: full.updatedAt, kind: "linkedNote", text, truncated, start: 0, end: text.length });
    }

    const seriesId = (event?.seriesId ?? reference.series ?? null);
    const series = seriesId && seriesId !== reference.id ? { ...reference, id: seriesId, series: undefined, contact: undefined } : null;
    const seriesKey = series ? noteReferenceKey(series) : null;
    const seriesSources: MeetingNoteSource[] = [];
    const occurrences = new Map<string, { reference: NoteReference; date: string | null }>();
    if (series) for (const note of await notesLinking(series)) {
      seriesSources.push(...toSources(note, meetingBlocks(note.body, (link) => link.kind === "event" && noteReferenceKey(link) === seriesKey)));
      for (const link of extractNoteEntityLinks(note.body).links) {
        const other = link.reference;
        if (other.kind !== "event" || other.series !== seriesId || noteReferenceKey(other) === key || other.account !== reference.account || other.calendar !== reference.calendar) continue;
        const known = occurrences.get(noteReferenceKey(other));
        const date = [known?.date, note.dailyDate].filter((d): d is string => Boolean(d)).sort()[0] ?? null;
        occurrences.set(noteReferenceKey(other), { reference: other, date });
      }
    }
    const priorExcerpts: { note: Note; block: MeetingBlock }[] = [];
    let previousMeetings: MeetingSection<MeetingOccurrence>;
    if (!series) previousMeetings = bounded([], 0);
    else if (!event) previousMeetings = unavailable("Earlier meetings can't be ordered until this meeting's time is on this device.");
    else {
      const thisStart = instant(event.start), thisDate = localDate(thisStart);
      const prior: { order: number; key: string; reference: NoteReference; start: string | null; date: string | null }[] = [];
      for (const [occurrenceKey, { reference: other, date }] of occurrences) {
        const start = cached(other)?.start ?? null;
        const order = start ? instant(start) : date && date < thisDate ? new Date(`${date}T00:00:00`).getTime() : NaN;
        if (!Number.isFinite(order) || order >= thisStart) continue;
        prior.push({ order, key: occurrenceKey, reference: other, start, date });
      }
      prior.sort((a, b) => b.order - a.order || a.key.localeCompare(b.key));
      const items: MeetingOccurrence[] = [];
      for (const item of prior.slice(0, DEMO_MEETING_LIMITS.priorOccurrences)) {
        const occurrenceSources: MeetingNoteSource[] = [];
        for (const note of await notesLinking(item.reference)) {
          const blocks = occurrenceBlocks(note.body, item.reference);
          occurrenceSources.push(...toSources(note, blocks));
          for (const block of blocks) if (block.kind === "excerpt") priorExcerpts.push({ note, block });
        }
        items.push({ reference: item.reference, start: item.start, date: item.date, sources: occurrenceSources.slice(0, DEMO_MEETING_LIMITS.noteSources) });
      }
      const omitted = Math.max(0, prior.length - DEMO_MEETING_LIMITS.priorOccurrences);
      previousMeetings = { status: omitted ? "limited" : "ready", items, omitted, message: null };
    }

    const known = new Set(sources.mailAccounts());
    if (mailScope?.some((account) => !known.has(account))) throw new Error("That mail account isn't on this device");
    const scope = mailScope === null ? (known.has(reference.account) ? [reference.account] : []) : mailScope;
    const own = new Set(sources.ownAddresses().map(normalizeContactAddress));
    const attendees = [...new Set((event?.attendees ?? []).map(normalizeContactAddress))].filter((address) => address.includes("@") && !own.has(address));
    const lookup = attendees.slice(0, DEMO_MEETING_LIMITS.attendees);

    let conversations: MeetingSection<MeetingConversation>;
    if (!event) conversations = unavailable("Related mail needs this meeting's attendees, which aren't on this device.");
    else {
      const items: MeetingConversation[] = [];
      const originThread = event.sourceMessageId ? sources.threadForMessage(event.sourceMessageId) : null;
      const origin = originThread ? sources.threads().find((thread) => thread.id === originThread && known.has(thread.accountId) && !thread.trashed) : undefined;
      if (origin) items.push({ threadId: origin.id, accountId: origin.accountId, subject: origin.subject, lastMessageAt: origin.lastMessageAt, reason: "origin", attendees: [], related: true, snippet: origin.snippet || null, unread: origin.unread });
      if (!scope.length) conversations = { ...bounded(items, DEMO_MEETING_LIMITS.conversations), status: "scopeRequired", message: "Choose which mail accounts to look in for related mail." };
      else {
        const since = now.getTime() - DEMO_MEETING_LIMITS.mailLookbackDays * 86_400_000;
        const recent = sources.threads()
          .filter((thread) => scope.includes(thread.accountId) && !thread.trashed && Date.parse(thread.lastMessageAt) >= since)
          .sort((a, b) => b.lastMessageAt.localeCompare(a.lastMessageAt) || a.id.localeCompare(b.id));
        // As natively: conversations naming the meeting first, then related
        // attendee mail, then the rest, newest first within each.
        const title = event.title.split(/\s+/).filter(Boolean).join(" ").toLowerCase();
        if ([...title].length >= 4) for (const thread of recent) {
          if (thread.subject.toLowerCase().includes(title) && !items.some((item) => item.threadId === thread.id)) items.push({ threadId: thread.id, accountId: thread.accountId, subject: thread.subject, lastMessageAt: thread.lastMessageAt, reason: "title", attendees: [], related: true, snippet: thread.snippet || null, unread: thread.unread });
        }
        const topic = titleWords(event.title);
        const matches = recent
          .filter((thread) => !items.some((item) => item.threadId === thread.id))
          .map((thread) => {
            const matched = lookup.filter((address) => thread.participants.some((participant) => normalizeContactAddress(participant).includes(address))).sort();
            const related = matched.length === lookup.length || (lookup.length >= 3 && matched.length >= 2) || [...titleWords(thread.subject)].some((word) => topic.has(word));
            return { thread, matched, related };
          })
          .filter(({ matched }) => matched.length)
          .sort((a, b) => Number(!a.related) - Number(!b.related));
        for (const { thread, matched, related } of matches) items.push({ threadId: thread.id, accountId: thread.accountId, subject: thread.subject, lastMessageAt: thread.lastMessageAt, reason: "attendees", attendees: matched, related, snippet: thread.snippet || null, unread: thread.unread });
        conversations = bounded(items, DEMO_MEETING_LIMITS.conversations);
      }
    }

    const commitments: MeetingCommitment[] = [];
    const active = (task: ThreadTask) => task.status === "open" || task.status === "in_progress";
    const addNoteCommitments = async (list: { note: Note; block: MeetingBlock }[], origin: "meetingNote" | "previousMeetingNote") => {
      for (const { note, block } of list) {
        const inside = (at: number) => block.start <= at && at < block.end;
        const document = await sources.notes.noteDocument(note.id);
        for (const item of document.items) if (item.task && !item.checked && inside(item.start)) commitments.push({ id: `note:${note.id}:${item.id}`, title: item.title, status: "open", kind: "action", noteId: note.id, threadId: null, accountId: null, origin, candidate: false });
        for (const link of document.links) if (link.reference.kind === "task" && inside(link.start) && !link.reference.note) {
          const task = sources.tasks().find((candidate) => candidate.id === link.reference.id && active(candidate));
          if (task) commitments.push({ id: task.id, title: task.title, status: task.status, kind: task.kind, noteId: null, threadId: task.threadId, accountId: task.accountId, origin, candidate: false });
        }
      }
    };
    await addNoteCommitments(excerpts, "meetingNote");
    await addNoteCommitments(priorExcerpts, "previousMeetingNote");
    for (const conversation of conversations.items) for (const task of sources.tasks().filter((task) => task.threadId === conversation.threadId && active(task))) {
      const candidate = conversation.reason === "attendees";
      commitments.push({ id: task.id, title: task.title, status: task.status, kind: task.kind, noteId: null, threadId: task.threadId, accountId: task.accountId, origin: candidate ? "attendeeConversation" : conversation.reason === "title" ? "titleConversation" : "originConversation", candidate });
    }
    const followThrough: FollowThroughRecord[] = [];
    for (const note of await notesLinking(reference)) for (const section of followThroughSections(note.body, reference)) {
      const { text, truncated } = boundedText(note.body.slice(section.start, section.end), DEMO_MEETING_LIMITS.excerptBytes);
      followThrough.push({ noteId: note.id, title: note.title, dailyDate: note.dailyDate, revision: note.updatedAt, date: section.date, text, truncated, start: section.start, end: section.end });
    }
    const unique = commitments.filter((item, index) => commitments.findIndex((other) => other.id === item.id) === index);
    unique.sort((a, b) => Number(a.candidate) - Number(b.candidate));

    return {
      reference,
      event: event ? { title: event.title, start: event.start, end: event.end, allDay: event.allDay, seriesId: series ? seriesId : null, attendees, attendeesOmitted: Math.max(0, attendees.length - DEMO_MEETING_LIMITS.attendees), sourceMessageId: event.sourceMessageId ?? null, responseStatus: event.responseStatus ?? null, description: event.description?.trim() || null } : null,
      mailScope: scope,
      thisMeeting: bounded(thisSources, DEMO_MEETING_LIMITS.noteSources),
      previousMeetings,
      seriesNotes: bounded(seriesSources, DEMO_MEETING_LIMITS.noteSources),
      relatedNotes: bounded([], DEMO_MEETING_LIMITS.relatedNotes ?? 8),
      conversations,
      commitments: { ...bounded(unique, DEMO_MEETING_LIMITS.commitments), message: event ? null : "Only commitments in this meeting's notes are shown." },
      promises: bounded([], DEMO_MEETING_LIMITS.promises ?? 10),
      files: bounded([], DEMO_MEETING_LIMITS.files ?? 10),
      followThrough: bounded(followThrough, DEMO_MEETING_LIMITS.noteSources),
      limits: DEMO_MEETING_LIMITS,
    };
  }

  const prepTaskId = async (note: Note, occurrence: NoteReference) => {
    const block = occurrenceBlocks(note.body, occurrence).find((candidate) => candidate.kind === "excerpt");
    if (!block) return null;
    const prefix = PREP_TASK_PREFIX.trimEnd().toLowerCase();
    const item = (await sources.notes.noteDocument(note.id)).items.find((item) => item.task && block.start < item.start && item.start < block.end && item.title.toLowerCase().startsWith(prefix));
    return item ? `note:${note.id}:${item.id}` : null;
  };

  return {
    async reserveMeetingPrep(date, expected, entry): Promise<PrepReservation> {
      const note = await sources.notes.getDailyNote(date);
      if ((note?.updatedAt ?? null) !== expected || note?.trashed) throw new Error("That day's note changed. Open it before reserving prep time.");
      const previousBody = note?.body ?? "";
      let body = previousBody, addedMeetingLine = false;
      let result = insertPrepTask(body, entry.event, entry.name);
      if (result === "noMeetingLine") {
        if (extractNoteEntityLinks(body).links.some((link) => noteReferenceKey(link.reference) === noteReferenceKey(entry.event))) throw new Error("This meeting is mentioned in that day's note, but not as a meeting line. Open the note to add prep time.");
        const withLine = insertMeetingLine(body, meetingLine({ ...entry, linkNote: false }, null));
        if (withLine === null) throw new Error("That day's note has a code block that never closes where the meeting would go. Open it before reserving prep time.");
        body = withLine;
        addedMeetingLine = true;
        result = insertPrepTask(body, entry.event, entry.name);
      }
      if (result === "existing") return { note: note!, added: false, addedMeetingLine: false, previousBody, taskId: await prepTaskId(note!, entry.event) };
      if (result === "noMeetingLine") throw new Error("The meeting's line couldn't be found after adding it");
      const saved = await sources.notes.saveDailyNote(date, result, expected);
      if (!saved.saved || !saved.note) throw new Error("That day's note changed. Open it before reserving prep time.");
      return { note: saved.note, added: true, addedMeetingLine, previousBody, taskId: await prepTaskId(saved.note, entry.event) };
    },
    meetingContext: (reference, mailScope = null) => context(reference, mailScope),
    async meetingSourcePreview(reference, mailScope = null, selection: MeetingPrepSelection | null = null): Promise<MeetingSourcePreview> {
      const ctx = await context(reference, mailScope);
      if (!ctx.event) throw new Error("This meeting isn't in this device's calendar cache, so an agenda can't be prepared.");
      const budgetCharacters = 36_000;
      const items: MeetingPrepSourceItem[] = [];
      const excludedNoteTitles: string[] = [];
      let totalSelectedCharacters = 0;
      const seenNotes = new Set<string>();
      const noteCandidates = [
        ...ctx.thisMeeting.items.map((item) => ({ item, label: "This meeting", def: true })),
        ...ctx.previousMeetings.items.flatMap((occ) => occ.sources.map((item) => ({ item, label: "Previous meeting", def: true }))),
        ...ctx.seriesNotes.items.map((item) => ({ item, label: "Series note", def: true })),
        ...(ctx.relatedNotes?.items ?? []).map((item, index) => ({ item, label: "Related note", def: index < 3 })),
      ];
      for (const { item, label, def } of noteCandidates) {
        if (seenNotes.has(item.noteId)) continue;
        seenNotes.add(item.noteId);
        const full = await sources.notes.getNote(item.noteId);
        const excluded = Boolean(full?.excludeFromAi);
        if (excluded) excludedNoteTitles.push(item.title);
        const chars = item.text.length;
        const selected = excluded ? false : selection?.noteIds ? selection.noteIds.includes(item.noteId) : def && totalSelectedCharacters + chars <= budgetCharacters;
        if (selected) totalSelectedCharacters += chars;
        items.push({ sourceId: `note:${item.noteId}`, kind: "note", id: item.noteId, title: item.dailyDate ?? item.title, detail: label, revision: item.revision, characters: chars, truncated: item.truncated, selected, excludedByNoteSetting: excluded });
      }
      const anyRelated = ctx.conversations.items.some((item) => item.related);
      for (const [index, conv] of ctx.conversations.items.entries()) {
        const text = conv.snippet ?? conv.subject;
        const chars = text.length;
        const selected = selection?.threadIds ? selection.threadIds.includes(conv.threadId) : (anyRelated ? conv.related : index < 5) && totalSelectedCharacters + chars <= budgetCharacters;
        if (selected) totalSelectedCharacters += chars;
        items.push({ sourceId: `thread:${conv.threadId}`, kind: "conversation", id: conv.threadId, title: conv.subject || "(No subject)", detail: conv.lastMessageAt, revision: conv.lastMessageAt, characters: chars, truncated: false, selected, excludedByNoteSetting: false });
      }
      const payloadRevision = `demo:${items.filter((i) => i.selected).map((i) => `${i.sourceId}@${i.revision}`).join("|")}`;
      return { payloadRevision, sources: items, excludedNoteTitles, totalSelectedCharacters, budgetCharacters, overBudget: totalSelectedCharacters > budgetCharacters };
    },
    async prepareMeetingBrief(reference, mailScope = null, selection = null, expectedPayloadRevision): Promise<MeetingPrepBrief> {
      const preview = await this.meetingSourcePreview(reference, mailScope, selection);
      if (preview.payloadRevision !== expectedPayloadRevision) {
        throw new Error("One or more sources changed since you reviewed them. Review the updated sources and try again.");
      }
      if (preview.overBudget) {
        throw new Error("Selected sources exceed the preparation size budget. Deselect some sources and try again.");
      }
      const chosen = preview.sources.filter((item) => item.selected && !item.excludedByNoteSetting);
      if (!chosen.length) throw new Error("Select at least one source before preparing an agenda.");
      const cite = (item: MeetingPrepSourceItem) => ({ sourceId: item.sourceId, kind: item.kind, id: item.id, title: item.title });
      const agendaItems = chosen.slice(0, 4).map((item) => ({
        topic: `Review ${item.title}`,
        detail: `Align on updates and open decisions from ${item.title}.`,
        citations: [cite(item)],
      }));
      const followUps = chosen
        .filter((item) => item.kind === "promise" || item.kind === "commitment")
        .slice(0, 4)
        .map((item) => ({
          text: item.title,
          owner: item.kind === "promise" ? "you" : "unclear",
          citations: [cite(item)],
        }));
      const recentContext = chosen
        .filter((item) => item.kind === "conversation" || item.kind === "note")
        .slice(0, 3)
        .map((item) => ({
          summary: `${item.title}${item.detail ? ` (${item.detail})` : ""}`,
          citations: [cite(item)],
        }));
      return { payloadRevision: preview.payloadRevision, agendaItems, followUps, recentContext, withheldCount: 0 };
    },
    async saveMeetingAgenda(reference, noteId, date, expectedRevision, operationId, entry, items): Promise<MeetingAgendaSave> {
      const scope = noteReferenceKey(reference);
      const existingReceipt = agendaReceipts.get(operationId);
      if (existingReceipt) {
        if (existingReceipt.scope !== scope) throw new Error("This change was already used for something else. Try again.");
        return { ...existingReceipt.result, replayed: true };
      }
      const cleaned = items.map((raw) => escapeMarkdownText(raw.replace(/\s+/g, " ").trim())).filter(Boolean);
      if (!cleaned.length) throw new Error("Select at least one agenda item to add to the note.");
      const targetId = noteId ?? `daily:${date}`;
      const existing = noteId ? await sources.notes.getNote(targetId) : await sources.notes.getDailyNote(date);
      if (existing?.trashed) throw new Error("That note is in Trash. Restore it or choose another note.");
      if ((existing?.updatedAt ?? null) !== expectedRevision) {
        throw new Error("That note changed since you started preparing. Refresh and try again.");
      }
      const currentBody = existing?.body ?? "";
      const isDaily = existing ? Boolean(existing.dailyDate) : targetId === `daily:${date}`;
      const insertUnder = (body: string) => {
        const block = occurrenceBlocks(body, reference).find((b) => b.kind === "excerpt");
        if (!block) return null;
        const firstLine = body.slice(block.start, block.end).split("\n")[0] ?? "";
        const indent = /^[ \t]*/.exec(firstLine)?.[0] ?? "";
        const prefix = !body.slice(0, block.end).endsWith("\n") ? "\n" : "";
        const inserted = prefix + cleaned.map((item) => `${indent}  - ${item}\n`).join("");
        const start = block.end;
        const end = start + inserted.length;
        return { body: body.slice(0, start) + inserted + body.slice(start), inserted, start, end };
      };
      let next = insertUnder(currentBody);
      if (!next && isDaily) {
        const withLine = insertMeetingLine(currentBody, meetingLine({ ...entry, linkNote: false }, null));
        if (withLine === null) throw new Error("That day's note has an unclosed code block where the meeting would go.");
        const final = insertUnder(withLine);
        if (!final) throw new Error("Could not locate the added meeting line");
        let start = 0;
        while (start < currentBody.length && start < final.body.length && currentBody[start] === final.body[start]) start += 1;
        let suffix = 0;
        while (
          suffix < currentBody.length - start
          && suffix < final.body.length - start
          && currentBody[currentBody.length - 1 - suffix] === final.body[final.body.length - 1 - suffix]
        ) suffix += 1;
        const end = final.body.length - suffix;
        next = { body: final.body, inserted: final.body.slice(start, end), start, end };
      } else if (!next) {
        const prefix = currentBody ? (currentBody.endsWith("\n\n") ? "" : currentBody.endsWith("\n") ? "\n" : "\n\n") : "";
        const inserted = `${prefix}## Agenda\n\n${cleaned.map((item) => `- ${item}\n`).join("")}`;
        const start = currentBody.length;
        next = { body: currentBody + inserted, inserted, start, end: start + inserted.length };
      }
      const saved = isDaily
        ? await sources.notes.saveDailyNote(existing?.dailyDate ?? date, next.body, expectedRevision)
        : await sources.notes.updateNote(existing!.id, existing!.authoredTitle ?? existing!.title, next.body, expectedRevision!);
      if (!saved.saved || !saved.note) throw new Error("That note changed since you started preparing. Refresh and try again.");
      const result: MeetingAgendaSave = { operationId, note: saved.note, inserted: next.inserted, start: next.start, end: next.end, replayed: false };
      agendaReceipts.set(operationId, { scope, result, undone: false });
      return result;
    },
    async undoMeetingAgenda(operationId) {
      const receipt = agendaReceipts.get(operationId);
      if (!receipt) throw new Error("That agenda addition can no longer be undone.");
      const note = await sources.notes.getNote(receipt.result.note.id);
      if (!note) throw new Error("That note no longer exists.");
      if (receipt.undone) return { note };
      const { result } = receipt;
      if (note.trashed || note.updatedAt !== result.note.updatedAt || note.body.slice(result.start, result.end) !== result.inserted) {
        throw new Error("That note changed after the agenda was added, so it can't be undone automatically.");
      }
      const restoredBody = note.body.slice(0, result.start) + note.body.slice(result.end);
      const saved = note.dailyDate
        ? await sources.notes.saveDailyNote(note.dailyDate, restoredBody, note.updatedAt)
        : await sources.notes.updateNote(note.id, note.authoredTitle ?? note.title, restoredBody, note.updatedAt);
      if (!saved.saved) throw new Error("That note changed after the agenda was added, so it can't be undone automatically.");
      receipt.undone = true;
      return { note: saved.note ?? { ...note, body: restoredBody } };
    },
    async saveMeetingFollowThrough(reference, destination, expectedRevision, operationId, accepted) {
      const scope = noteReferenceKey(reference);
      const receipt = receipts.get(operationId);
      if (receipt) {
        if (receipt.scope !== scope) throw new Error("This change was already used for something else. Try again.");
        return { ...receipt.result, replayed: true };
      }
      const note = await sources.notes.getNote(destination.noteId);
      if (!note) throw new Error("Note not found");
      if (note.trashed) throw new Error("That note is in Trash. Restore it or choose another note.");
      if (note.updatedAt !== expectedRevision) throw new Error("That note changed since you started this review. Check the destination and save again.");
      const full = await context(reference);
      if (!full.thisMeeting.items.some((source) => source.noteId === note.id)) throw new Error("That note isn't about this meeting. Choose one of its notes, or add a note first.");
      const waiting = resolveWaitingItems(accepted.items);
      const items = waiting.items.map((item) => {
        if (item.kind !== "link" || item.task.note) return item;
        const task = sources.tasks().find((candidate) => candidate.id === item.task.id);
        if (!task) throw new Error("A linked task no longer exists. Remove it and try again.");
        return { ...item, title: task.title };
      });
      const inserted = insertFollowThrough(note.body, reference, accepted.meeting, accepted.date, items, { summary: accepted.summary });
      const saved = note.dailyDate
        ? await sources.notes.saveDailyNote(note.dailyDate, inserted.body, expectedRevision)
        : await sources.notes.updateNote(note.id, note.authoredTitle ?? note.title, inserted.body, expectedRevision);
      if (!saved.saved || !saved.note) throw new Error("That note changed since you started this review. Check the destination and save again.");
      const end = saved.note.body.length - (inserted.body.length - inserted.end);
      const document = await sources.notes.noteDocument(saved.note.id);
      const inside = document.items.filter((item) => inserted.start <= item.start && item.start < end);
      const result: FollowThroughSave = {
        operationId, note: saved.note, section: saved.note.body.slice(inserted.start, end), start: inserted.start, end,
        taskIds: inside.filter((item) => item.task).map((item) => `note:${saved.note!.id}:${item.id}`),
        checklistIds: inside.filter((item) => !item.task).map((item) => `note:${saved.note!.id}:${item.id}`),
        waitingTaskIds: waiting.waitingTaskIds,
        recordingId: accepted.recordingId ?? null,
        replayed: false,
      };
      receipts.set(operationId, { scope, result, undone: false });
      return result;
    },
    async saveAdhocFollowThrough(date, timeLabel, expectedRevision, operationId, accepted, linkNote = false) {
      const scope = `adhoc:${date}`;
      const receipt = receipts.get(operationId);
      if (receipt) {
        if (receipt.scope !== scope) throw new Error("This change was already used for something else. Try again.");
        return { ...receipt.result, replayed: true };
      }
      const existing = await sources.notes.getDailyNote(date);
      if (existing?.trashed) throw new Error("That note is in Trash. Restore it or choose another note.");
      if ((existing?.updatedAt ?? null) !== expectedRevision) {
        throw new Error("That note changed since you started this review. Check the destination and save again.");
      }
      const waiting = resolveWaitingItems(accepted.items);
      const items = waiting.items.map((item) => {
        if (item.kind !== "link" || item.task.note) return item;
        const task = sources.tasks().find((candidate) => candidate.id === item.task.id);
        if (!task) throw new Error("A linked task no longer exists. Remove it and try again.");
        return { ...item, title: task.title };
      });
      if (!linkNote) {
        const inserted = insertAdhocFollowThrough(existing?.body ?? "", timeLabel, accepted.meeting, accepted.date, items, { summary: accepted.summary });
        const saved = await sources.notes.saveDailyNote(date, inserted.body, expectedRevision);
        if (!saved.saved || !saved.note) throw new Error("That note changed since you started this review. Check the destination and save again.");
        const end = saved.note.body.length - (inserted.body.length - inserted.end);
        const document = await sources.notes.noteDocument(saved.note.id);
        const inside = document.items.filter((item) => inserted.start <= item.start && item.start < end);
        const result: FollowThroughSave = {
          operationId, note: saved.note, section: saved.note.body.slice(inserted.start, end), start: inserted.start, end,
          taskIds: inside.filter((item) => item.task).map((item) => `note:${saved.note!.id}:${item.id}`),
          checklistIds: inside.filter((item) => !item.task).map((item) => `note:${saved.note!.id}:${item.id}`),
          waitingTaskIds: waiting.waitingTaskIds,
          recordingId: accepted.recordingId ?? null,
          replayed: false,
        };
        receipts.set(operationId, { scope, result, undone: false });
        return result;
      }

      const title = meetingNoteTitle(accepted.meeting, accepted.date, accepted.dateFormat ?? "long");
      const foundNote = await sources.notes.findNoteByTitle(title);
      const createdMeetingNote = !foundNote;
      const meetingNote = foundNote
        ? await sources.notes.getNote(foundNote.id)
        : await sources.notes.createNote(title, "");
      if (!meetingNote) throw new Error("Note not found");
      if (meetingNote.trashed) throw new Error("That note is in Trash. Restore it or choose another note.");
      const inserted = insertAdhocFollowThroughInNote(meetingNote.body, timeLabel, accepted.meeting, accepted.date, items, { summary: accepted.summary });
      const savedMeeting = await sources.notes.updateNote(meetingNote.id, meetingNote.authoredTitle ?? meetingNote.title, inserted.body, meetingNote.updatedAt);
      if (!savedMeeting.saved || !savedMeeting.note) throw new Error("That note changed since you started this review. Check the destination and save again.");

      const dailyPreviousBody = existing?.body ?? "";
      let dailyUpdatedAt: string | undefined;
      if (!dailyPreviousBody.includes(`[[${savedMeeting.note.title}]]`)) {
        const dailyNext = insertMeetingLine(dailyPreviousBody, adhocDailyMeetingLine(timeLabel, savedMeeting.note.title));
        if (dailyNext === null) throw new Error("This note has a code block that never closes. Open it before saving follow-through.");
        const savedDaily = await sources.notes.saveDailyNote(date, dailyNext, expectedRevision);
        if (!savedDaily.saved || !savedDaily.note) throw new Error("That note changed since you started this review. Check the destination and save again.");
        dailyUpdatedAt = savedDaily.note.updatedAt;
      }

      const end = savedMeeting.note.body.length - (inserted.body.length - inserted.end);
      const document = await sources.notes.noteDocument(savedMeeting.note.id);
      const inside = document.items.filter((item) => inserted.start <= item.start && item.start < end);
      const result: FollowThroughSave = {
        operationId, note: savedMeeting.note, section: savedMeeting.note.body.slice(inserted.start, end), start: inserted.start, end,
        taskIds: inside.filter((item) => item.task).map((item) => `note:${savedMeeting.note!.id}:${item.id}`),
        checklistIds: inside.filter((item) => !item.task).map((item) => `note:${savedMeeting.note!.id}:${item.id}`),
        waitingTaskIds: waiting.waitingTaskIds,
        recordingId: accepted.recordingId ?? null,
        replayed: false,
      };
      receipts.set(operationId, {
        scope,
        result,
        undone: false,
        ...(dailyUpdatedAt ? { dailyDate: date, dailyPreviousBody, dailyUpdatedAt } : {}),
        createdMeetingNote,
      });
      return result;
    },
    async undoMeetingFollowThrough(operationId) {
      const receipt = receipts.get(operationId);
      if (!receipt) throw new Error("This follow-through can no longer be undone here.");
      const note = await sources.notes.getNote(receipt.result.note.id);
      if (!note) throw new Error("Note not found");
      if (receipt.undone) return { note };
      const { result } = receipt;
      if (note.trashed || note.updatedAt !== result.note.updatedAt || note.body.slice(result.start, result.end) !== result.section) {
        throw new Error("That note changed after the follow-through was saved. Open it to change the follow-through.");
      }
      const waitingTasks = (result.waitingTaskIds ?? []).map((id) => sources.tasks().find((task) => task.id === id));
      if (waitingTasks.some((task) => task && task.status !== "open" && task.status !== "in_progress")) {
        throw new Error("That note changed after the follow-through was saved. Open it to change the follow-through.");
      }
      for (const task of waitingTasks) {
        if (!task) continue;
        const next: ThreadTask = { ...task, status: "cancelled", completionSource: "user", completedAt: new Date().toISOString(), updatedAt: new Date().toISOString(), boardRank: null };
        if (sources.updateTask) sources.updateTask(next);
        else Object.assign(task, next);
      }
      const body = note.body.slice(0, result.start) + note.body.slice(result.end);
      const saved = note.dailyDate
        ? await sources.notes.saveDailyNote(note.dailyDate, body, note.updatedAt)
        : await sources.notes.updateNote(note.id, note.authoredTitle ?? note.title, body, note.updatedAt);
      if (!saved.saved || !saved.note) throw new Error("That note changed after the follow-through was saved. Open it to change the follow-through.");
      let finalNote = saved.note;
      if (receipt.createdMeetingNote && finalNote.body === "") {
        finalNote = await sources.notes.trashNote(finalNote.id);
      }
      if (receipt.dailyDate && receipt.dailyUpdatedAt !== undefined) {
        const dailySaved = await sources.notes.saveDailyNote(receipt.dailyDate, receipt.dailyPreviousBody ?? "", receipt.dailyUpdatedAt);
        if (!dailySaved.saved) throw new Error("That note changed after the follow-through was saved. Open it to change the follow-through.");
      }
      receipt.undone = true;
      return { note: finalNote };
    },
    async meetingReadiness(references, mailScope = null) {
      if (references.length > MAX_READINESS_EVENTS) throw new Error(`At most ${MAX_READINESS_EVENTS} meetings can be checked at once`);
      return Promise.all(references.map(async (reference): Promise<MeetingReadiness> => {
        const full = await context(reference, mailScope);
        const sections = { thisMeeting: full.thisMeeting, previousMeetings: full.previousMeetings, seriesNotes: full.seriesNotes, conversations: full.conversations, commitments: full.commitments };
        return {
          reference,
          eventAvailable: full.event !== null,
          hasOccurrenceNote: full.thisMeeting.items.some((source) => source.kind !== "reference"),
          priorOccurrencesWithNotes: full.previousMeetings.items.filter((item) => item.sources.length).length + full.previousMeetings.omitted,
          seriesNotes: full.seriesNotes.items.length + full.seriesNotes.omitted,
          openCommitments: full.commitments.items.filter((item) => !item.candidate).length,
          candidateCommitments: full.commitments.items.filter((item) => item.candidate).length,
          latestCorrespondenceAt: full.conversations.items.map((item) => item.lastMessageAt).sort().at(-1) ?? null,
          scopeRequired: full.conversations.status === "scopeRequired",
          followThrough: full.followThrough.items.length ? "reviewed" : "notReviewed",
          unavailableSections: Object.entries(sections).filter(([, section]) => section.status === "unavailable").map(([name]) => name),
          error: null,
        };
      }));
    },
  };
}
