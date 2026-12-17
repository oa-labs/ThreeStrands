// The day around an offered time, so the user can judge the breaks and
// places on either side before offering it.

import { sameAccountEvent } from "./eventMatching";
import { useEffect, useRef, useState } from "react";
import { mailClient } from "./data/client";
import type { AvailabilityCandidate, ScheduleEvent } from "./domain";
import { isDeclined, mergeCalendarCopies } from "./agendaEvents";
import { occursOnDay } from "./calendarTime";
import { readScheduleCache, refreshScheduleCache } from "./calendarScheduleCache";
import { scheduleRequestFor } from "./CalendarSidebar";
import { DayAgendaEvent, formatAgendaSpan } from "./DayAgendaEvent";
import { errorMessage } from "./errors";
import { TIGHT_BREAK_MINUTES } from "./scheduling";

type Slot = Pick<AvailabilityCandidate, "start" | "end">;
export type InvitationMatchDecision = "same" | "different" | null;

/**
 * What a calendar check already knows about a slot. `conflicts` are the busy
 * intervals that made it conflict; an overlapping event inside one blocks the
 * time instead of merely overlapping it. `matched` is an event already on the
 * calendar for this meeting: a sure match at this time stands for the time
 * itself, and a possible one is named as such rather than as a conflict.
 */
export type SlotContext = {
  conflicts?: readonly Slot[];
  matched?: { kind: "same" | "maybe"; event: ScheduleEvent }
    | { kind: "invitation"; event: ScheduleEvent; decision: InvitationMatchDecision } | null;
};

const spans = (left: Slot, right: Slot) => Date.parse(left.start) < Date.parse(right.end) && Date.parse(left.end) > Date.parse(right.start);
const samePreviewEvent = (left: ScheduleEvent, right: ScheduleEvent) =>
  sameAccountEvent(left, right) || Boolean(left.uid && left.uid === right.uid);

/** The day's schedule events last read, if any, to show while they are read again. */
function cachedEventsOnDay(date: Date): ScheduleEvent[] | null {
  return readScheduleCache(scheduleRequestFor(date))?.events ?? null;
}

/** The day's schedule events, from the cache. */
export async function eventsOnDay(date: Date): Promise<ScheduleEvent[]> {
  const request = scheduleRequestFor(date);
  const result = await refreshScheduleCache(request, () => mailClient.listScheduleEvents(request.timeMin, request.timeMax, request.timeZone));
  return result.events;
}

const rangeRequest = (start: string, end: string) => ({ timeMin: start, timeMax: end, timeZone: Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC" });

/** The schedule events across a search's range last read, if any, to show while they are read again. */
export function cachedEventsInRange(start: string, end: string): ScheduleEvent[] | null {
  return readScheduleCache(rangeRequest(start, end))?.events ?? null;
}

/** The schedule events across a search's range, read once for all its offered times. */
export async function eventsInRange(start: string, end: string): Promise<ScheduleEvent[]> {
  const request = rangeRequest(start, end);
  const result = await refreshScheduleCache(request, () => mailClient.listScheduleEvents(request.timeMin, request.timeMax, request.timeZone));
  return result.events;
}

/** The badge an offered time shows when its breaks are too short. */
export const TIGHT_LABEL = "Tight";

/**
 * Whether an offered time leaves too little break beside another meeting, so
 * "Tight" shows before the day is opened. Null when every break is at least
 * the tight limit, or the drive time buffer when that is longer.
 *
 * A flexible window starts and ends at other meetings by its nature, so with
 * `meetingMinutes` it is tight only when the meeting cannot fit inside it with
 * that much break from the meetings on either side.
 */
export function breakWarning(events: readonly ScheduleEvent[], slot: Slot, context: SlotContext = {}, driveTimeBufferMinutes = 0, meetingMinutes?: number): string | null {
  const { rows } = slotNeighborhood(events, slot, false, context);
  // An in-person meeting needs its drive time buffer, when that is longer than a tight break.
  const shortest = Math.max(TIGHT_BREAK_MINUTES, driveTimeBufferMinutes);
  if (meetingMinutes === undefined) {
    return rows.some((row) => row.kind === "break" && row.minutes < shortest) ? TIGHT_LABEL : null;
  }
  // Break still missing on each side with a meeting next to the window.
  const needed = rows.reduce((total, row) => row.kind === "break" ? total + Math.max(0, shortest - row.minutes) : total, 0);
  const spare = Math.round((Date.parse(slot.end) - Date.parse(slot.start)) / 60_000) - meetingMinutes;
  return spare < needed ? TIGHT_LABEL : null;
}

/** A length of free time, such as "30 min" or "1 hr 15 min". */
function formatBreak(minutes: number): string {
  const hours = Math.floor(minutes / 60);
  const rest = minutes % 60;
  return [hours ? `${hours} hr` : "", rest ? `${rest} min` : ""].filter(Boolean).join(" ");
}

function breakText(minutes: number, other: string, side: "before" | "after"): string {
  if (minutes === 0) return side === "before" ? `Right after ${other}` : `Right before ${other}`;
  return `${formatBreak(minutes)} ${side === "before" ? "after" : "before"} ${other}`;
}

/** How an event shown beside a slot overlaps it, if it does. */
type Overlap = "none" | "conflict" | "maybe" | "free" | "invitation" | "confirmed";

type Row =
  | { kind: "event"; event: ScheduleEvent; overlap: Overlap }
  | { kind: "proposed" }
  | { kind: "break"; minutes: number; text: string };

/**
 * What the day holds around a slot: the event that ends before it, any that
 * overlap it without making it busy, and the event that starts after it,
 * with the free time between. The full day adds the rest and all-day events.
 */
export function slotNeighborhood(events: readonly ScheduleEvent[], slot: Slot, full: boolean, context: SlotContext = {}): { rows: Row[]; hidden: number } {
  const start = Date.parse(slot.start);
  const end = Date.parse(slot.end);
  const { conflicts = [], matched = null } = context;
  // The meeting already added at this time is "This time", not a neighbor of it.
  const isThisMeeting = (event: ScheduleEvent) => matched?.kind === "same" && samePreviewEvent(event, matched.event) && spans(event, slot);
  const day = mergeCalendarCopies(events.filter((event) => occursOnDay(event, new Date(slot.start)) && !isDeclined(event)))
    .filter((event) => !isThisMeeting(event));
  const allDay = day.filter((event) => event.allDay);
  const timed = day.filter((event) => !event.allDay).sort((left, right) => Date.parse(left.start) - Date.parse(right.start));
  const overlapping = timed.filter((event) => Date.parse(event.start) < end && Date.parse(event.end) > start);
  const before = timed.filter((event) => Date.parse(event.end) <= start)
    .reduce<ScheduleEvent | null>((latest, event) => !latest || Date.parse(event.end) >= Date.parse(latest.end) ? event : latest, null);
  const after = timed.find((event) => Date.parse(event.start) >= end) ?? null;
  const overlap = (event: ScheduleEvent): Overlap => {
    if (!overlapping.includes(event)) return "none";
    if (matched?.kind === "invitation") {
      if (event === matched.event && matched.decision !== "different") {
        return matched.decision === "same" ? "confirmed" : "invitation";
      }
    } else if (matched && samePreviewEvent(event, matched.event)) return "maybe";
    return conflicts.some((busy) => spans(event, busy) && spans(busy, slot)) ? "conflict" : "free";
  };
  const near = new Set([before, ...overlapping, after].filter(Boolean));
  const shown = full ? timed : timed.filter((event) => near.has(event));

  const rows: Row[] = full ? allDay.map((event) => ({ kind: "event" as const, event, overlap: "none" as const })) : [];
  const earlier = shown.filter((event) => Date.parse(event.start) < start || (Date.parse(event.start) === start && overlapping.includes(event)));
  const later = shown.filter((event) => !earlier.includes(event));
  rows.push(...earlier.map((event) => ({ kind: "event" as const, event, overlap: overlap(event) })));
  if (before && overlapping.length === 0) {
    const minutes = Math.round((start - Date.parse(before.end)) / 60_000);
    rows.push({ kind: "break", minutes, text: breakText(minutes, before.title, "before") });
  }
  if (matched?.kind !== "invitation" || matched.decision !== "same") rows.push({ kind: "proposed" });
  if (after) {
    const minutes = Math.round((Date.parse(after.start) - end) / 60_000);
    rows.push({ kind: "break", minutes, text: breakText(minutes, after.title, "after") });
  }
  rows.push(...later.map((event) => ({ kind: "event" as const, event, overlap: overlap(event) })));
  return { rows, hidden: full ? 0 : allDay.length + timed.length - shown.length };
}

type LoadState = { phase: "loading" } | { phase: "ready"; events: readonly ScheduleEvent[] } | { phase: "error"; message: string };

const OVERLAP_TEXT: Record<Exclude<Overlap, "none">, string> = {
  conflict: "Conflicts with this time",
  maybe: "May already be this meeting",
  invitation: "Same meeting?",
  confirmed: "Already on your calendar",
  free: "Overlaps, but doesn’t block this time",
};

/**
 * An offered time in its day: the meetings on either side, where they are,
 * and how much free time separates them. Read from the calendar only; the
 * AI provider never sees it. A caller that has just read the day passes
 * `events` so it is not read twice.
 */
export function SlotDayPreview({ id, slot, timeZone, events: given, context, onOpenEvent, onInvitationMatchDecision, showResponses = false }: {
  id: string;
  slot: Slot;
  timeZone: string;
  events?: readonly ScheduleEvent[] | null;
  context?: SlotContext;
  onOpenEvent?(event: ScheduleEvent): void;
  onInvitationMatchDecision?(decision: InvitationMatchDecision): void;
  showResponses?: boolean;
}) {
  const [loaded, setState] = useState<LoadState>(() => {
    const cached = given ? null : cachedEventsOnDay(new Date(slot.start));
    return cached ? { phase: "ready", events: cached } : { phase: "loading" };
  });
  const state: LoadState = given ? { phase: "ready", events: given } : loaded;
  const matchAction = useRef<HTMLButtonElement>(null);
  const [full, setFull] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const preloaded = Boolean(given);
  useEffect(() => {
    if (preloaded) return;
    let current = true;
    // A day read before stays on screen while it is read again.
    const cached = cachedEventsOnDay(new Date(slot.start));
    setState(cached ? { phase: "ready", events: cached } : { phase: "loading" });
    eventsOnDay(new Date(slot.start))
      .then((events) => { if (current) setState({ phase: "ready", events }); })
      .catch((reason) => { if (current) setState({ phase: "error", message: errorMessage(reason) }); });
    return () => { current = false; };
  }, [slot.start, attempt, preloaded]);

  const dayName = new Intl.DateTimeFormat(undefined, { weekday: "long", month: "long", day: "numeric", timeZone }).format(new Date(slot.start));
  const view = state.phase === "ready" ? slotNeighborhood(state.events, slot, full, context) : null;
  const alone = view?.rows.length === 1 && view.rows[0]?.kind === "proposed" && view.hidden === 0;
  const invitationMatch = context?.matched?.kind === "invitation" ? context.matched : null;
  return <section id={id} className="slot-day-preview" aria-label={dayName}>
    {state.phase === "loading" ? <p className="context-status" role="status">Loading {dayName}…</p> : null}
    {state.phase === "error" ? <p className="context-status" role="alert">
      {state.message} <button type="button" className="btn-link" onClick={() => setAttempt((value) => value + 1)}>Try Again</button>
    </p> : null}
    {view ? <>
      <ol className="slot-day-rows">
        {view.rows.map((row, index) => {
          if (row.kind === "proposed") {
            return <li key="proposed" className="slot-day-row slot-day-proposed">
              <span className="slot-day-title">This time</span>
              <span className="slot-day-meta">{formatAgendaSpan(slot.start, slot.end, timeZone)}</span>
            </li>;
          }
          if (row.kind === "break") {
            return <li key={`break-${index}`} className={`slot-day-break${row.minutes < TIGHT_BREAK_MINUTES ? " slot-day-break-tight" : ""}`}>{row.text}</li>;
          }
          const { event } = row;
          return <DayAgendaEvent key={`${event.accountId}:${event.calendarId ?? ""}:${event.id}`}
            event={event} timeZone={timeZone} onOpenEvent={onOpenEvent} showResponse={showResponses}
            detail={row.overlap !== "none" ? OVERLAP_TEXT[row.overlap] : undefined} conflict={row.overlap === "conflict"}
            actions={invitationMatch?.event === event && onInvitationMatchDecision ? <>
              <button type="button" className="btn-link" ref={matchAction}
                onClick={() => onInvitationMatchDecision(invitationMatch.decision ? null : "same")}>
                {invitationMatch.decision ? "Undo" : "Same Meeting"}
              </button>
              {invitationMatch.decision === null ? <button type="button" className="btn-link"
                onClick={() => {
                  matchAction.current?.focus();
                  onInvitationMatchDecision("different");
                }}>Different Meeting</button> : null}
            </> : undefined} />;
        })}
      </ol>
      {alone ? <p className="context-status">Nothing else on your calendar that day.</p> : null}
      {view.hidden > 0 || full ? <button type="button" className="btn-link" onClick={() => setFull((value) => !value)}>
        {full ? "Show Less" : "Show Full Day"}
      </button> : null}
    </> : null}
  </section>;
}
