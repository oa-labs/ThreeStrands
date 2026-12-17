import { useEffect, useState } from "react";
import { getStorageItem, setStorageItem } from "./clientStorage";

/**
 * How the occurrence date is spelled in a meeting note's title, set in
 * **Settings → Notes → Meeting note titles**. A preference of this device, so
 * it isn't synchronized or exported.
 * - `long`: "December 15th, 2026"
 * - `medium`: "Dec 15, 2026"
 * - `iso`: "2026-12-15"
 * - `us`: "12/15/2026"
 */
export type MeetingNoteDateFormat = "long" | "medium" | "iso" | "us";

export const MEETING_NOTE_DATE_FORMATS: MeetingNoteDateFormat[] = ["long", "medium", "iso", "us"];
export const DEFAULT_MEETING_NOTE_DATE_FORMAT: MeetingNoteDateFormat = "long";
const STORAGE_KEY = "threestrands.notes.meetingDateFormat";
const CHANGED = "threestrands:meeting-note-date-format";

export function readMeetingNoteDateFormat(): MeetingNoteDateFormat {
  try {
    const saved = getStorageItem(STORAGE_KEY);
    return MEETING_NOTE_DATE_FORMATS.includes(saved as MeetingNoteDateFormat) ? saved as MeetingNoteDateFormat : DEFAULT_MEETING_NOTE_DATE_FORMAT;
  } catch {
    return DEFAULT_MEETING_NOTE_DATE_FORMAT;
  }
}

export function writeMeetingNoteDateFormat(format: MeetingNoteDateFormat): void {
  try { setStorageItem(STORAGE_KEY, format); } catch { /* the choice lasts until the window closes */ }
  window.dispatchEvent(new CustomEvent(CHANGED, { detail: format }));
}

/** The current choice, following changes made in Settings. */
export function useMeetingNoteDateFormat(): MeetingNoteDateFormat {
  const [format, setFormat] = useState(readMeetingNoteDateFormat);
  useEffect(() => {
    const changed = (event: Event) => setFormat(event instanceof CustomEvent ? event.detail as MeetingNoteDateFormat : readMeetingNoteDateFormat());
    window.addEventListener(CHANGED, changed);
    return () => window.removeEventListener(CHANGED, changed);
  }, []);
  return format;
}
