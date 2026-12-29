import { getStorageItem, setStorageItem } from "./clientStorage";

/**
 * Where the user stopped scrolling recently opened notes, so switching away
 * from a long note and returning to the notebook lands back on their place.
 * Kept per device, outside the `threestrands.settings.` namespace and the
 * settings-transfer allowlist: it is a reading convenience, not a preference.
 * Storage can be unavailable (private windows, blocked site data), so every
 * access tolerates failure.
 */

export const NOTE_SCROLL_POSITIONS_KEY = "threestrands.notes.scrollPositions";
/** Oldest positions drop off past this many notes. */
export const NOTE_SCROLL_POSITION_LIMIT = 100;
/** A position older than this is forgotten, matching conversation reading positions. */
export const NOTE_SCROLL_POSITION_MAX_AGE_MS = 2 * 24 * 60 * 60 * 1000;
/** Scroll offsets at or below this are treated as the top of the note and forgotten. */
export const NOTE_SCROLL_MIN_TOP = 1;

export type NoteScrollPosition = { noteKey: string; scrollTop: number; savedAt: number };

/**
 * Unlike emails (where reaching the bottom means finished reading), users
 * frequently scroll to the bottom of a long note to read or append entries,
 * so any finite offset past the top is worth remembering.
 */
export function worthRememberingNoteScroll(scrollTop: number): boolean {
  return Number.isFinite(scrollTop) && scrollTop > NOTE_SCROLL_MIN_TOP;
}

function isPosition(value: unknown): value is NoteScrollPosition {
  if (!value || typeof value !== "object") return false;
  const entry = value as Record<string, unknown>;
  return typeof entry.noteKey === "string"
    && entry.noteKey.length > 0
    && typeof entry.scrollTop === "number"
    && worthRememberingNoteScroll(entry.scrollTop)
    && typeof entry.savedAt === "number"
    && Number.isFinite(entry.savedAt);
}

export function readNoteScrollPositions(): NoteScrollPosition[] {
  try {
    const parsed: unknown = JSON.parse(getStorageItem(NOTE_SCROLL_POSITIONS_KEY) ?? "[]");
    return Array.isArray(parsed) ? parsed.filter(isPosition).slice(0, NOTE_SCROLL_POSITION_LIMIT) : [];
  } catch {
    return [];
  }
}

/**
 * Puts the note's scroll position first (or removes it when `scrollTop` is at
 * the top), dropping expired and overflow entries.
 */
export function updateNoteScrollPositions(
  positions: readonly NoteScrollPosition[],
  noteKey: string,
  scrollTop: number,
  now: number,
): NoteScrollPosition[] {
  const others = positions.filter((entry) => entry.noteKey !== noteKey && now - entry.savedAt < NOTE_SCROLL_POSITION_MAX_AGE_MS);
  const next = noteKey.length > 0 && worthRememberingNoteScroll(scrollTop)
    ? [{ noteKey, scrollTop, savedAt: now }, ...others]
    : others;
  return next.slice(0, NOTE_SCROLL_POSITION_LIMIT);
}

export function saveNoteScrollPosition(noteKey: string, scrollTop: number, now = Date.now()): void {
  try {
    setStorageItem(NOTE_SCROLL_POSITIONS_KEY, JSON.stringify(updateNoteScrollPositions(readNoteScrollPositions(), noteKey, scrollTop, now)));
  } catch {
    // Reopening simply starts at the top of the note.
  }
}

export function forgetNoteScrollPosition(noteKey: string, now = Date.now()): void {
  saveNoteScrollPosition(noteKey, 0, now);
}

/** The scroll offset to reopen a note at, unless it has expired. */
export function noteScrollPositionFor(
  positions: readonly NoteScrollPosition[],
  noteKey: string,
  now: number,
): number | null {
  const entry = positions.find((candidate) => candidate.noteKey === noteKey);
  if (!entry || now - entry.savedAt >= NOTE_SCROLL_POSITION_MAX_AGE_MS) return null;
  return entry.scrollTop;
}
