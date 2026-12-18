/** A Markdown note. A daily note's title is its date. `updatedAt` is when
 * this device saw the latest change, and is the version a save checks. */
export type Note = {
  id: string;
  title: string;
  /** Authored title when the displayed name has a sync collision suffix. */
  authoredTitle?: string;
  body: string;
  dailyDate: string | null;
  createdAt: string;
  updatedAt: string;
  trashed: boolean;
  starred?: boolean;
  excludeFromAi?: boolean;
  trashedAt: string | null;
};

/** A note as the note list shows it. */
export type NoteSummary = {
  id: string;
  title: string;
  dailyDate: string | null;
  preview: string;
  updatedAt: string;
  visitedAt: string | null;
  starred?: boolean;
  trashedAt: string | null;
};

/** A save's outcome: `saved` is false when the note changed or was deleted
 * after the edit began, and `note` is then the note as it is now. */
export type NoteSave = { saved: boolean; note: Note | null; relink?: NoteRelink };

/** What renaming a note did to links in other notes: how many now use the
 * new title, and which notes keep the old link (too long to sync, or in
 * conflict). */
export type NoteRelink = { updated: number; keptOldLink: string[] };

/** A note named in a link or offered by the link picker. */
export type NoteTitle = { id: string; title: string; dailyDate: string | null };

/** Another note's link to this one, with the line it sits on. */
export type NoteBacklink = { reference?: import("../noteEntities").NoteReference; noteId: string; title: string; dailyDate: string | null; context: string };

/** A note's links: notes that link here, titles it links to that no note
 * has yet, and every title it links to. */
export type NoteLinks = { backlinks: NoteBacklink[]; unlinked: string[]; links: string[] };

/** How much of the sync space set aside for notes they use, and the files
 * attached to them, which sync separately and don't count toward it. */
export type NotesStorage = { usedBytes: number; limitBytes: number; attachmentCount: number; attachmentBytes: number };

/** A file attached to a note. `available` is false until sync downloads
 * another device's file; `image` marks a picture the note shows in place. */
export type NoteAttachment = { id: string; noteId: string; name: string; mimeType: string; size: number; image: boolean; available: boolean };

/** The folder chosen for Export to Markdown Folder: empty, holding an
 * earlier export (which exporting again replaces), or holding other files
 * (which the export refuses). */
export type NotesExportFolder = { path: string; state: "empty" | "earlierExport" | "inUse" };

/** Something in a folder being imported that won't become a note, and why. */
export type NotesImportProblem = { file: string; reason: string };

/** What importing a folder would do, read before anything is written. */
export type NotesImportSummary = { path: string; notes: number; dailyNotes: number; files: number; alreadyHere: number; problems: NotesImportProblem[] };

/** What an import did; `problems` are notes that couldn't be saved after all. */
export type NotesImportOutcome = { notes: number; files: number; problems: NotesImportProblem[] };

/** What an export wrote. Files this device hasn't downloaded yet are left out. */
export type NotesExportOutcome = { path: string; notes: number; attachments: number; missingAttachments: number };

/** The lifecycle states included in a note search; omitted scopes mean active notes. */
export type NoteSearchScope = "active" | "all" | "trash" | "starred" | "published";

/** A note matching a search; U+0001 and U+0002 mark the matching text. */
export type NoteSearchHit = { id: string; title: string; dailyDate: string | null; matchSnippet: string; trashed: boolean; starred?: boolean };
