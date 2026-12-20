import { formatEventDate, formatEventTime } from "./calendarTime";
import { SLOT_MINUTES } from "./DayTimeGrid";
import type { EventChangeScope, ScheduleEvent, UpdateCalendarEventRequest } from "./domain";
import { isWorkingLocation } from "./WorkingLocation";

const MINUTE_MS = 60_000;
const DAY_MINUTES = 24 * 60;
const DEFAULT_DURATION_MS = 60 * MINUTE_MS;

/** Timed events the user organizes on a writable calendar can be dragged to reschedule. */
export function canDragCalendarEvent(event: ScheduleEvent): boolean {
  return Boolean(event.canEdit && event.calendarId && !event.allDay && !isWorkingLocation(event));
}

/** Moves that notify guests or touch a repeating series require explicit confirmation before saving. */
export function needsMoveConfirmation(event: ScheduleEvent): boolean {
  return Boolean(event.attendees?.length || event.seriesId);
}

/** Meetings can only be dropped onto a start time strictly in the future. */
export function isFutureEventStart(start: Date, now: Date): boolean {
  return Number.isFinite(start.getTime()) && start.getTime() > now.getTime();
}

export function isUnchangedEventStart(event: ScheduleEvent, nextStart: Date): boolean {
  return Date.parse(event.start) === nextStart.getTime();
}

export function eventDurationMs(event: ScheduleEvent): number {
  const startMs = Date.parse(event.start);
  const endMs = Date.parse(event.end);
  if (!Number.isFinite(startMs) || !Number.isFinite(endMs) || endMs <= startMs) return DEFAULT_DURATION_MS;
  return Math.max(SLOT_MINUTES * MINUTE_MS, endMs - startMs);
}

/**
 * Computes the snapped local start/end dates and single-column preview bounds
 * for dropping `event` onto `day`, preserving where inside the block the user
 * grabbed it and keeping the exact elapsed duration.
 */
export function computeDroppedEventRange(
  event: ScheduleEvent,
  day: Date,
  rawPointerMinutes: number,
  grabOffsetMinutes: number,
): { start: Date; end: Date; startMinutes: number; endMinutes: number } {
  const durationMs = eventDurationMs(event);
  const durationMinutes = Math.max(SLOT_MINUTES, Math.round(durationMs / MINUTE_MS));
  const snapped = Math.round((rawPointerMinutes - grabOffsetMinutes) / SLOT_MINUTES) * SLOT_MINUTES;
  const maxStart = durationMinutes < DAY_MINUTES ? DAY_MINUTES - durationMinutes : DAY_MINUTES - SLOT_MINUTES;
  const startMinutes = Math.max(0, Math.min(maxStart, snapped));
  const start = new Date(
    day.getFullYear(),
    day.getMonth(),
    day.getDate(),
    Math.floor(startMinutes / 60),
    startMinutes % 60,
    0,
    0,
  );
  const end = new Date(start.getTime() + durationMs);
  const endMinutes = Math.min(DAY_MINUTES, startMinutes + durationMinutes);
  return { start, end, startMinutes, endMinutes };
}

/** Builds an update request that changes only the time while keeping every other field (including raw HTML description) verbatim. */
export function buildRescheduleRequest(
  event: ScheduleEvent,
  start: Date,
  end: Date,
  scope: EventChangeScope = "instance",
): UpdateCalendarEventRequest {
  if (!event.calendarId) {
    throw new Error("This event's calendar is unknown. Refresh the calendar and try again.");
  }
  return {
    accountId: event.accountId,
    calendarId: event.calendarId,
    eventId: event.id,
    title: event.title,
    start: start.toISOString(),
    end: end.toISOString(),
    allDay: false,
    location: event.location ?? "",
    description: event.description ?? "",
    attendees: event.attendees ?? [],
    ...(scope === "series" ? { scope } : {}),
  };
}

/** Formats a proposed or saved timed range using the calendar's date and time formatting. */
export function formatMovedWhen(event: ScheduleEvent, start: Date, end: Date): string {
  const sample: ScheduleEvent = { ...event, start: start.toISOString(), end: end.toISOString(), allDay: false };
  return `${formatEventDate(sample)} ${formatEventTime(sample)}`;
}
