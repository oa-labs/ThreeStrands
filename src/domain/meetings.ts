import type { Note } from "./notes";

/** How much of a meeting section was read. `limited` lists up to the limit
 * and says how many were left out; `scopeRequired` waits for the user to
 * choose mail accounts; `unavailable` explains itself in `message`. */
export type MeetingSectionStatus = "ready" | "limited" | "scopeRequired" | "unavailable";

export type MeetingSection<T> = { status: MeetingSectionStatus; items: T[]; omitted: number; message: string | null };

/** A meeting event as this device last cached it, without the user's own addresses. */
export type MeetingEventSnapshot = { title: string; start: string; end: string; allDay: boolean; seriesId: string | null; attendees: string[]; attendeesOmitted: number; sourceMessageId: string | null; responseStatus: string | null; description?: string | null };

/** `excerpt` is a meeting block; `reference` only the line linking it; `linkedNote` a preview of a reusable note the block links. */
export type MeetingSourceKind = "excerpt" | "reference" | "linkedNote";

export type MeetingNoteSource = { noteId: string; title: string; dailyDate: string | null; revision: string; kind: MeetingSourceKind; text: string; truncated: boolean; start: number; end: number };

export type MeetingOccurrence = { reference: import("../noteEntities").NoteReference; start: string | null; date: string | null; sources: MeetingNoteSource[] };

export type MeetingConversation = { threadId: string; accountId: string; subject: string; lastMessageAt: string; reason: "origin" | "title" | "attendees"; attendees: string[];
  /** Likely about this meeting: its origin, a subject naming it or sharing a distinctive title word, mail with all its attendees, or 2+ attendees of a group meeting. */
  related: boolean;
  snippet?: string | null;
  unread?: boolean };

export type MeetingCommitment = { id: string; title: string; status: string; kind?: string; noteId: string | null; threadId: string | null; accountId: string | null; origin: "meetingNote" | "previousMeetingNote" | "originConversation" | "titleConversation" | "attendeeConversation"; candidate: boolean };

/** An open promise the user made in a recent sent email to an attendee. */
export type MeetingPromise = { messageId: string; threadId: string; accountId: string; subject: string; recipients: string[]; excerpt: string; sentAt: string };

/** A file attached to a meeting-related email or note. */
export type MeetingFile = { source: "mail" | "note"; accountId: string | null; threadId: string | null; messageId: string | null; noteId: string | null; attachmentId: string; filename: string; mimeType: string; size: number; sentAt: string; starred: boolean; contextLabel: string };

/** The limits a meeting context was read under (`src-tauri/src/meeting_policy.rs`). */
export type MeetingLimits = { noteSources: number; priorOccurrences: number; excerptBytes: number; linkedNotePreviewBytes: number; attendees: number; conversations: number; mailLookbackDays: number; commitments: number; files?: number; promises?: number; relatedNotes?: number };

/** Local, read-only context for preparing one meeting occurrence. */
export type MeetingContext = {
  reference: import("../noteEntities").NoteReference;
  event: MeetingEventSnapshot | null;
  mailScope: string[];
  thisMeeting: MeetingSection<MeetingNoteSource>;
  previousMeetings: MeetingSection<MeetingOccurrence>;
  seriesNotes: MeetingSection<MeetingNoteSource>;
  relatedNotes?: MeetingSection<MeetingNoteSource>;
  conversations: MeetingSection<MeetingConversation>;
  commitments: MeetingSection<MeetingCommitment>;
  promises?: MeetingSection<MeetingPromise>;
  files?: MeetingSection<MeetingFile>;
  /** Follow-through sections saved for this occurrence, in any note. */
  followThrough: MeetingSection<FollowThroughRecord>;
  limits: MeetingLimits;
};

/** Explicit user selection of sources for one AI meeting preparation request. */
export type MeetingPrepSelection = {
  noteIds?: string[];
  threadIds?: string[];
  includeInviteDescription?: boolean;
  includeCommitments?: boolean;
  includePromises?: boolean;
  includeFiles?: boolean;
};

/** One candidate source in a meeting AI source preview manifest. */
export type MeetingPrepSourceItem = {
  sourceId: string;
  kind: "event" | "note" | "conversation" | "promise" | "commitment" | "file";
  id: string;
  title: string;
  detail: string | null;
  revision: string;
  characters: number;
  truncated: boolean;
  selected: boolean;
  excludedByNoteSetting: boolean;
};

/** Native source preview returned before any AI request is sent. */
export type MeetingSourcePreview = {
  payloadRevision: string;
  sources: MeetingPrepSourceItem[];
  excludedNoteTitles: string[];
  totalSelectedCharacters: number;
  budgetCharacters: number;
  overBudget: boolean;
};

/** A source citation attached to an AI meeting preparation brief item. */
export type MeetingEvidenceCitation = {
  sourceId: string;
  kind: "event" | "note" | "conversation" | "promise" | "commitment" | "file" | string;
  id: string;
  title: string;
};

export type MeetingAgendaItem = {
  topic: string;
  detail: string;
  citations: MeetingEvidenceCitation[];
};

export type MeetingFollowUpItem = {
  text: string;
  owner: "you" | "attendee" | "unclear" | string;
  citations: MeetingEvidenceCitation[];
};

export type MeetingContextBullet = {
  summary: string;
  citations: MeetingEvidenceCitation[];
};

/** Source-cited AI preparation brief generated from user-approved local sources. */
export type MeetingPrepBrief = {
  payloadRevision: string;
  agendaItems: MeetingAgendaItem[];
  followUps: MeetingFollowUpItem[];
  recentContext: MeetingContextBullet[];
  withheldCount: number;
};

/** Result of inserting accepted agenda items into a note (`src-tauri/src/db/meeting_agenda.rs`). */
export type MeetingAgendaSave = {
  operationId: string;
  note: Note;
  inserted: string;
  start: number;
  end: number;
  replayed: boolean;
};

export type MeetingAgendaUndo = { note: Note };

/** A follow-through section saved for an occurrence (`src-tauri/src/db/meetings.rs`). */
export type FollowThroughRecord = { noteId: string; title: string; dailyDate: string | null; revision: string; date: string | null; text: string; truncated: boolean; start: number; end: number };

/** Whether a meeting has been reviewed, derived from saved note content; `unknown` when its notes couldn't be read. */
export type FollowThroughState = "reviewed" | "notReviewed" | "unknown";

/** One reviewed decision or action (`src-tauri/src/meeting_follow_through.rs`). */
export type FollowThroughItem =
  | { kind: "task"; text: string; origin?: "ai" }
  | { kind: "decision" | "checklist" | "action" | "question"; text: string }
  | { kind: "link"; task: import("../noteEntities").NoteReference; title: string }
  | { kind: "waiting"; text: string; followUp: string; accountId: string };

/** What the user accepted: the review's date, the meeting's name for the section's link, and the items. */
export type AcceptedFollowThrough = {
  date: string;
  /** How the review day is spelled in a linked note's title; "long" when absent. */
  dateFormat?: import("../meetingNoteDateFormat").MeetingNoteDateFormat;
  meeting: string;
  summary?: string | null;
  items: FollowThroughItem[];
  recordingId?: string | null;
  attachTranscript?: boolean;
};

/** A saved follow-through as first committed; `replayed` when a retry returned it without writing. Offsets are the native note body's. */
export type FollowThroughSave = {
  operationId: string;
  note: Note;
  section: string;
  start: number;
  end: number;
  taskIds: string[];
  checklistIds: string[];
  waitingTaskIds?: string[];
  attachmentId?: string | null;
  recordingId?: string | null;
  replayed: boolean;
};

export type FollowThroughUndo = { note: Note };

/** Where a follow-up handoff's one draft stands (`src-tauri/src/db/drafts.rs`). */
export type DraftHandoffState = "open" | "outbox" | "sent" | "missing";

export type DraftHandoff = { handoffId: string; draftId: string; state: DraftHandoffState; draft: import("../correspondence").Draft | null; created: boolean };

/** The reviewed values a follow-up draft starts with. A reply keeps its own recipients and subject. */
export type DraftHandoffRequest = { handoffId: string; account: string; mode: "new" | "replyAll"; sourceId: string | null; to: string; cc: string; subject: string; body: string };

/** What Reserve Prep Time did: `added` is false when the meeting already had a prep task. */
export type PrepReservation = { note: Note; added: boolean; addedMeetingLine: boolean; previousBody: string; taskId: string | null };

/** Counts for one meeting in a day's list; they agree with its full context. */
export type MeetingReadiness = {
  reference: import("../noteEntities").NoteReference;
  eventAvailable: boolean;
  hasOccurrenceNote: boolean;
  priorOccurrencesWithNotes: number;
  seriesNotes: number;
  openCommitments: number;
  candidateCommitments: number;
  latestCorrespondenceAt: string | null;
  scopeRequired: boolean;
  followThrough: FollowThroughState;
  unavailableSections: string[];
  error: string | null;
};
