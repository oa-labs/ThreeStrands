import { CALENDAR_AVAILABILITY_CHANGED } from "./calendarAvailability";
import { CalendarCheck, CalendarPlus, ChevronLeft, ChevronRight, CircleCheck, CircleAlert, RotateCcw } from "lucide-react";
import { type ReactNode, type SetStateAction, useContext, useCallback, useEffect, useEffectEvent, useId, useRef, useState } from "react";
import { useStableValue } from "./useStableValue";
import { availabilityKey, readAvailability, rememberAvailabilityView, sameAvailability, storeAvailability, type AvailabilityView } from "./availabilityCache";
import { IN_PERSON_MEETING_TYPES, type AvailabilityCandidate, type AvailabilityPreferences, type AvailabilityResult, type BusyInterval, type CoworkerCalendars, type OfferedTimeHold, type ProposedTimeCheck, type ReleaseOfferedHoldsRequest, type ScheduleEvent } from "./domain";
import { rangesOverlap } from "./calendarTime";
import { announceOfferedHoldsChanged, heldChip, holdPeople, OFFERED_HOLDS_CHANGED, peopleFull, peopleShort } from "./offeredHolds";
import { findCalendarMatch, findDayMatch, sameAccountEvent, SAME_EVENT_START_TOLERANCE_MINUTES, type CalendarMatch, type EventIdentity } from "./eventMatching";
import { mailClient } from "./data/client";
import { breakWarning, cachedEventsInRange, eventsInRange, eventsOnDay } from "./SlotDayPreview";
import { SlotDayToggle } from "./SlotDayToggle";
import { AvailabilityProfileChoiceContext, AvailabilityProfileSelect } from "./AvailabilityProfileChoice";
import { errorMessage } from "./errors";
import {
  AFTERNOONS, ANY_TIME, earliestMeetingSuggestion, lookaheadRange, MORNINGS, searchedRange, shiftedRange, slotKey, SLOTS_PER_DAY, spreadAcrossDays, SUGGESTED_SLOT_COUNT,
  windowsWithin, type DayBounds, type SchedulePlan, type ScheduleQuery,
} from "./scheduling";
import { ICON_SIZE } from "./iconSizes";
import { MoreActionsMenu, type MoreAction } from "./MoreActionsMenu";
import {
  adjustSchedulingSession, readSchedulingSession, selectInSchedulingSession, useSchedulingSession,
  type SchedulingAdjustments, type SchedulingSession, type SchedulingSessionKey,
} from "./schedulingSession";

export type ScheduleSlot = Pick<AvailabilityCandidate, "start" | "end">;
/** All-day and time-unspecified additions carry inclusive local `YYYY-MM-DD` days. */
export type CalendarAddition = ScheduleSlot & { allDay?: boolean; timeUnspecified?: boolean };

type CheckState =
  | { phase: "idle" | "loading" }
  | { phase: "error"; message: string }
  | { phase: "specific"; check: ProposedTimeCheck; conflictTitles: string[]; match: CalendarMatch | null; dayEvents: ScheduleEvent[] | null }
  | { phase: "range"; flexibleWindows: boolean; candidates: AvailabilityCandidate[]; verified: boolean; unchecked: string[]; errors: string[] };

type DayLookup = { day: string; identity: EventIdentity } & ({ match: CalendarMatch | null } | { error: string });

/** Names the calendars a check could not read, once for the whole card, such as "Couldn't check Team, so these times may conflict with it." */
export function uncheckedNote(unchecked: string[], subject: "this time" | "these times"): string {
  if (unchecked.length === 0) return `Some calendars couldn’t be checked, so ${subject} may conflict with them.`;
  const names = new Intl.ListFormat(undefined, { type: "conjunction" }).format(unchecked);
  return `Couldn’t check ${names}, so ${subject} may conflict with ${unchecked.length === 1 ? "it" : "them"}.`;
}

function slotParts(slot: ScheduleSlot, timeZone: string): { day: string; time: string } {
  const start = new Date(slot.start);
  const end = new Date(slot.end);
  const day = new Intl.DateTimeFormat(undefined, { weekday: "short", month: "short", day: "numeric", timeZone }).format(start);
  // A shared day period is named once, as in "9:00 – 9:30 AM".
  const time = new Intl.DateTimeFormat(undefined, { hour: "numeric", minute: "2-digit", timeZone }).formatRange(start, end);
  return { day, time };
}

function formatSlot(slot: ScheduleSlot, timeZone: string): string {
  const { day, time } = slotParts(slot, timeZone);
  return `${day} · ${time}`;
}

/**
 * An offered time as a date column and a time column, so a list of them lines
 * up. The separator stays in the text for screen readers and copying.
 */
function SlotWhen({ slot, timeZone }: { slot: ScheduleSlot; timeZone: string }) {
  const { day, time } = slotParts(slot, timeZone);
  return <span className="meeting-slot-when">
    <span className="meeting-slot-date">{day}</span>
    <span className="sr-only"> · </span>
    <span className="meeting-slot-time">{time}</span>
  </span>;
}

/** A meeting length, such as "30 min" or "1 hr". */
export function formatLength(minutes: number): string {
  return minutes >= 60 && minutes % 60 === 0 ? `${minutes / 60} hr` : `${minutes} min`;
}

/** Meeting lengths offered beside a range search; the current one is always among them. */
export const MEETING_LENGTHS = [15, 30, 45, 60, 90, 120];

function formatRange(query: ScheduleQuery, timeZone: string): string {
  const day = new Intl.DateTimeFormat(undefined, { weekday: "short", month: "short", day: "numeric", timeZone });
  // The range end is exclusive; name the last day it covers.
  const first = day.format(new Date(query.start));
  const last = day.format(new Date(Date.parse(query.end) - 1));
  return first === last ? first : `${first} – ${last}`;
}

/** The last day a range covers, such as "Thu, Jan 14". */
function formatLastDay(query: ScheduleQuery, timeZone: string): string {
  return new Intl.DateTimeFormat(undefined, { weekday: "short", month: "short", day: "numeric", timeZone }).format(new Date(Date.parse(query.end) - 1));
}

/** A range's days without weekdays, such as "Jan 15 – 28". */
function formatShortRange(query: ScheduleQuery, timeZone: string): string {
  const day = new Intl.DateTimeFormat(undefined, { month: "short", day: "numeric", timeZone });
  // The range end is exclusive; name the last day it covers.
  return day.formatRange(new Date(query.start), new Date(Date.parse(query.end) - 1));
}

function formatClock(clock: string): string {
  const [hours, minutes] = clock.split(":").map(Number);
  return new Intl.DateTimeFormat(undefined, { hour: "numeric", minute: "2-digit" }).format(new Date(2000, 0, 1, hours, minutes));
}

/** The hours a search is limited to, such as "from 3:00 PM"; empty for any time. */
function formatHours(bounds: DayBounds): string {
  return bounds.dayStart && bounds.dayEnd ? `${formatClock(bounds.dayStart)}–${formatClock(bounds.dayEnd)}`
    : bounds.dayStart ? `from ${formatClock(bounds.dayStart)}`
      : bounds.dayEnd ? `until ${formatClock(bounds.dayEnd)}` : "";
}

/** The weekdays a search is limited to, such as "Tue and Thu". */
function formatWeekdays(weekdays: number[]): string {
  const weekday = new Intl.DateTimeFormat(undefined, { weekday: "short" });
  // 2000-01-02 was a Sunday, weekday 0.
  return new Intl.ListFormat(undefined, { type: "conjunction" }).format([...weekdays].sort((left, right) => left - right).map((day) => weekday.format(new Date(2000, 0, 2 + day))));
}

/** The search a range card is showing, after any adjustments. */
export type EffectiveSearch = {
  query: ScheduleQuery;
  durationMinutes: number;
  bounds: DayBounds;
  /** Named days still limiting the stated range, when any stand. */
  dates?: string[];
  /** Excluded times still standing, when any stand. */
  excludedTimes?: BusyInterval[];
};

function formatDay(date: string): string {
  const [year = 0, month = 1, day = 1] = date.split("-").map(Number);
  return new Intl.DateTimeFormat(undefined, { weekday: "short", month: "short", day: "numeric" }).format(new Date(year, month - 1, day));
}

const NO_DATES: string[] = [];
const NO_EXCLUDED_TIMES: BusyInterval[] = [];

/** Named days as ranges, such as "Thu, Dec 17 and Mon, Dec 21 – Wed, Dec 23". */
function formatNamedDates(dates: string[]): string {
  const days = [...new Set(dates)].sort();
  const parts: string[] = [];
  const initial = days[0];
  if (initial === undefined) return new Intl.ListFormat(undefined, { type: "conjunction" }).format(parts);
  let first = initial;
  let previous = initial;
  const flush = () => parts.push(first === previous ? formatDay(first) : `${formatDay(first)} – ${formatDay(previous)}`);
  for (const day of days.slice(1)) {
    if (Date.parse(`${day}T00:00:00Z`) - Date.parse(`${previous}T00:00:00Z`) === 86_400_000) {
      previous = day;
    } else {
      flush();
      first = day;
      previous = day;
    }
  }
  if (days.length) flush();
  return new Intl.ListFormat(undefined, { type: "conjunction" }).format(parts);
}

/** One adjustment to a search: the session's when the card has one, otherwise the card's own. */
function useAdjustment<K extends keyof SchedulingAdjustments>(
  session: SchedulingSession | null,
  sessionKey: SchedulingSessionKey | undefined,
  field: K,
  initial: SchedulingAdjustments[K],
) {
  const [local, setLocal] = useState(initial);
  const value = session ? session.adjustments[field] : local;
  const set = useCallback((update: SetStateAction<SchedulingAdjustments[K]>) => {
    const current = sessionKey ? readSchedulingSession(sessionKey) : null;
    if (!current || !sessionKey) {
      setLocal(update);
      return;
    }
    const previous = current.adjustments[field];
    const next = typeof update === "function" ? (update as (value: SchedulingAdjustments[K]) => SchedulingAdjustments[K])(previous) : update;
    adjustSchedulingSession(sessionKey, { [field]: next } as Partial<SchedulingAdjustments>);
  }, [sessionKey, field]);
  return [value, set] as const;
}

/** When a held time starts, such as "Thu, Dec 3 · 1:00 PM". */
function formatHoldTime(hold: Pick<OfferedTimeHold, "start">, timeZone: string): string {
  const start = new Date(hold.start);
  const day = new Intl.DateTimeFormat(undefined, { weekday: "short", month: "short", day: "numeric", timeZone }).format(start);
  const time = new Intl.DateTimeFormat(undefined, { hour: "numeric", minute: "2-digit", timeZone }).format(start);
  return `${day} · ${time}`;
}

/** What now sits over a held time: the booking another conversation recorded, or a timed event on the loaded schedule. */
function heldTimeBooking(hold: OfferedTimeHold, events: readonly ScheduleEvent[], matched: ScheduleEvent | null): string | null {
  if (hold.conflict) return hold.conflict.title;
  const event = events.find((candidate) => !candidate.allDay && rangesOverlap(candidate, hold) && candidate.responseStatus !== "declined"
    && !(matched && sameAccountEvent(candidate, matched)));
  return event?.title ?? null;
}

/** "Already on your calendar", with the time when the event sits at another one that day. */
function addedText(match: CalendarMatch, slot: ScheduleSlot, timeZone: string): string {
  const moved = !match.event.allDay
    && Math.abs(Date.parse(match.event.start) - Date.parse(slot.start)) > SAME_EVENT_START_TOLERANCE_MINUTES * 60_000;
  if (!moved) return "Already on your calendar";
  const time = new Intl.DateTimeFormat(undefined, { hour: "numeric", minute: "2-digit", timeZone }).format(new Date(match.event.start));
  return `Already on your calendar at ${time}`;
}

/** When a matched event happens on its day, such as "10:00 AM" or "All day". */
function matchedTime(event: ScheduleEvent, timeZone: string): string {
  if (event.allDay) return "All day";
  return new Intl.DateTimeFormat(undefined, { hour: "numeric", minute: "2-digit", timeZone }).format(new Date(event.start));
}

/** Whether two schedule entries are the same event. */

/** Whether two searches cover the same times. */
const sameQuery = (left: ScheduleQuery | null, right: ScheduleQuery | null) =>
  left === right || (left !== null && right !== null && left.kind === right.kind && left.start === right.start && left.end === right.end);

/** Whether two identities would recognize the same calendar event. */
const sameIdentity = (left: EventIdentity | undefined, right: EventIdentity | undefined) =>
  left === right || (left !== undefined && right !== undefined
    && left.title === right.title && (left.location ?? "") === (right.location ?? "")
    && (left.sourceMessageId ?? "") === (right.sourceMessageId ?? "")
    && (left.people ?? []).join(",") === (right.people ?? []).join(",")
    && (left.senderNames ?? []).join(",") === (right.senderNames ?? []).join(","));

/** Whether a caller told about one matched event needs telling about the other. */
const sameMatchedEvent = (left: ScheduleEvent | null, right: ScheduleEvent | null) =>
  left === right || (left !== null && right !== null && sameAccountEvent(left, right) && (left.conferenceUrl ?? "") === (right.conferenceUrl ?? ""));

/**
 * Checks a meeting against the user's calendar without involving AI: an
 * exact time is checked for conflicts, a range yields open slots spread
 * across its days. A range can be adjusted in place — mornings, afternoons,
 * or earlier and later days — and shows more slots on request. Each offered
 * slot has a checkbox for whether to offer it, and opens its day below it;
 * a specific time opens its day by default. Every outcome goes
 * through a review step: the event dialog or a reply in the composer.
 * Given what the event is called, a time or day already on the calendar
 * under that name reads as added rather than as a conflict. Once added,
 * opening it is the main action and adding it again moves to the ⋯ menu.
 */
export function MeetingScheduler({
  plan: initialPlan,
  preferences: latestPreferences,
  calendarConnected,
  onAddToCalendar,
  onReplyWithTimes,
  onConfirmTime,
  onOpenCalendarSettings,
  onSearchChange,
  adjustInput,
  onFindOtherTimes,
  coworkers: latestCoworkers,
  identity: latestIdentity,
  onOpenCalendarEvent,
  onMatchChange,
  matchedActions,
  moreActions = [],
  extraActions,
  intoDraft = false,
  offerFormat,
  threadId,
  sessionKey,
}: {
  plan: SchedulePlan;
  preferences: AvailabilityPreferences;
  calendarConnected: boolean;
  onAddToCalendar(slot: CalendarAddition): void;
  onReplyWithTimes(slots: AvailabilityCandidate[]): void;
  onConfirmTime(slot: ScheduleSlot): void;
  onOpenCalendarSettings(): void;
  /** Times go into the open draft rather than a new reply. */
  intoDraft?: boolean;
  /** Lets Find Times switch between continuous windows and fixed-length slots. */
  offerFormat?: { flexibleWindows: boolean; onChange(flexibleWindows: boolean): void };
  /** Told the range being searched each time it changes. */
  onSearchChange?(search: EffectiveSearch): void;
  /** Shown with the adjustment chips, for example a field to adjust with AI. */
  adjustInput?: ReactNode;
  /**
   * Sends "Find Other Times" and "Find New Times" to the shared scheduling
   * session, instead of replacing the times here. Called with the shown time
   * or instant, as an ISO string; without it the times change in place.
   */
  onFindOtherTimes?(fromDay: string): void;
  coworkers?: CoworkerCalendars;
  /** What the event is called and where, to recognize it already on the calendar. */
  identity?: EventIdentity;
  /** Opens a calendar event the suggestion already appears as. */
  onOpenCalendarEvent?(event: ScheduleEvent): void;
  /** Told the calendar event this one already is, or null, so the caller can drop what the scheduler now covers. */
  onMatchChange?(event: ScheduleEvent | null): void;
  /** The caller's own actions, shown in the scheduler's row once the event is on the calendar. */
  matchedActions?: ReactNode;
  /** The caller's less common actions, added to the ⋯ menu once the event is on the calendar. */
  moreActions?: MoreAction[];
  /** The caller's own actions, after the scheduler's, while the event is not on the calendar. */
  extraActions?: ReactNode;
  /**
   * The conversation the card is for. Its own offered times are not marked
   * as held, and the card shows and releases the times it holds.
   */
  threadId?: string;
  /**
   * The scheduling session the card shows. Its adjustments and ticked times
   * live there, so they outlast the card; the caller passes the session's
   * plan and remounts the card when its revision changes.
   */
  sessionKey?: SchedulingSessionKey;
}) {
  // Searches computed from "now" differ on every render. A date-only
  // invitation names an explicit day and follows any change to that day.
  const [mountedPlan] = useState(initialPlan);
  const plan = mountedPlan.day ? initialPlan : mountedPlan;
  // Re-check only when preference values change, not when an equal object
  // arrives: replacing the result with "Checking…" reads as a flash.
  const profileChoice = useContext(AvailabilityProfileChoiceContext);
  const meetingHours = profileChoice?.forMeetingType?.(plan.meetingType);
  const needsHours = Boolean(plan.meetingType && meetingHours?.selectedId === null);
  const preferences = useStableValue(meetingHours?.preferences ?? latestPreferences);
  // A length nothing stated follows the availability profile in use, until the user picks one.
  const flexibleWindows = offerFormat?.flexibleWindows ?? false;
  const [checkingWindows, setCheckingWindows] = useState(false);
  const session = useSchedulingSession(sessionKey ?? null);
  const [chosenLength, setChosenLength] = useAdjustment(session, sessionKey, "chosenLength", null);
  const durationMinutes = chosenLength ?? (plan.durationIsDefault ? preferences.defaultDurationMinutes : plan.durationMinutes);
  // "Find Other Times" replaces a conflicting exact time with a search.
  const [override, setOverride] = useAdjustment(session, sessionKey, "override", null as ScheduleQuery | null);
  const baseQuery = override ?? plan.query;
  // Adjustments to a range search: part of the day, and ranges later or earlier.
  const [bounds, setBounds] = useAdjustment(session, sessionKey, "bounds", (plan.bounds ?? ANY_TIME) as DayBounds);
  const [shift, setShift] = useAdjustment(session, sessionKey, "shift", 0);
  // The AI search's named days and excluded times, until the user clears them.
  // A session written before these fields existed reads as the plan's.
  const [storedDates, setDates] = useAdjustment(session, sessionKey, "dates", (plan.dates ?? NO_DATES) as string[]);
  const [storedExcludedTimes, setExcludedTimes] = useAdjustment(session, sessionKey, "excludedTimes", (plan.excludedTimes ?? NO_EXCLUDED_TIMES) as BusyInterval[]);
  const namedDates = storedDates ?? plan.dates ?? NO_DATES;
  const excludedTimes = storedExcludedTimes ?? plan.excludedTimes ?? NO_EXCLUDED_TIMES;
  // A shifted range is rebuilt on each render; effects follow the times it covers.
  const query = useStableValue(baseQuery?.kind === "range" && shift !== 0 ? shiftedRange(baseQuery, shift) : baseQuery, sameQuery);
  // The range the email or search asked for is searched alone; moving away from it searches past it again.
  const rangeStated = plan.rangeStated === true && !override && shift === 0;
  // Where Show More goes once the times run out: past the days searched, which a stated range ends at its own end.
  const nextShift = rangeStated ? 1 : 2;
  // Named days are more specific than weekdays, so the note names the ones the weekdays still allow.
  const shownDates = rangeStated ? namedDates.filter((date) => {
    const [year = 0, month = 1, day = 1] = date.split("-").map(Number);
    return !bounds.weekdays.length || bounds.weekdays.includes(new Date(Date.UTC(year, month - 1, day)).getUTCDay());
  }) : NO_DATES;
  const [visibleCount, setVisibleCount] = useState(SUGGESTED_SLOT_COUNT);
  const [state, setState] = useState<CheckState>({ phase: "idle" });
  const [selected, setSelected] = useState<ReadonlySet<string>>(() => new Set());
  // The one offered time whose day is open below it.
  const [previewing, setPreviewing] = useState<string | null>(null);
  // A specific time opens its day once; collapsing stays until the time changes.
  const [specificOpen, setSpecificOpen] = useState(true);
  const specificSlotSeen = useRef<string | null>(null);
  const previewId = useId();
  const [attempt, setAttempt] = useState(0);
  useEffect(() => {
    const refresh = () => setAttempt((value) => value + 1);
    window.addEventListener(CALENDAR_AVAILABILITY_CHANGED, refresh);
    // A send, booking, or release changes which times are held.
    window.addEventListener(OFFERED_HOLDS_CHANGED, refresh);
    return () => {
      window.removeEventListener(CALENDAR_AVAILABILITY_CHANGED, refresh);
      window.removeEventListener(OFFERED_HOLDS_CHANGED, refresh);
    };
  }, []);
  // The times this conversation's sent replies offered and still hold.
  const [holds, setHolds] = useState<OfferedTimeHold[]>([]);
  const [holdError, setHoldError] = useState("");
  useEffect(() => {
    if (!threadId || !calendarConnected) {
      setHolds([]);
      return;
    }
    let current = true;
    mailClient.listOfferedHolds(threadId)
      .then((found) => { if (current) setHolds(found); })
      // Without them the card still works, just without the held times.
      .catch(() => { if (current) setHolds([]); });
    return () => { current = false; };
  }, [threadId, calendarConnected, attempt]);
  const releaseHolds = useCallback(async (request: Omit<ReleaseOfferedHoldsRequest, "threadId">) => {
    if (!threadId) return;
    setHoldError("");
    try {
      await mailClient.releaseOfferedHolds({ threadId, ...request });
      announceOfferedHoldsChanged();
    } catch (reason) {
      setHoldError(`Couldn’t release the held times. ${errorMessage(reason)}`);
    }
  }, [threadId]);
  // Callers build the identity on each render; re-check only when its values change.
  const identity = useStableValue(latestIdentity, sameIdentity);
  // Stable across draft edits that do not change the selected calendars.
  const coworkers = useStableValue(latestCoworkers);
  const timeZone = preferences.timeZone;
  const announced = plan.announced === true;

  // The search whose times are shown.
  const rangeKey = useRef<string | null>(null);
  const inPerson = plan.meetingType ? IN_PERSON_MEETING_TYPES[plan.meetingType] : false;
  const run = useCallback(async (target: ScheduleQuery, isCurrent: () => boolean) => {
    const eligibleAvailability = (result: AvailabilityResult): AvailabilityResult => {
      const earliest = earliestMeetingSuggestion(preferences.minimumNoticeMinutes);
      return { ...result, candidates: result.candidates.filter((candidate) => Date.parse(candidate.start) >= earliest) };
    };
    // Shows a range's times, keeping the user's choices among them where they still apply.
    const showRange = (result: AvailabilityResult, cachedView: AvailabilityView | null, keepCurrent: boolean) => {
      // The session's ticks outlast the cache, which only keeps them for a few minutes.
      const view = (sessionKey ? readSchedulingSession(sessionKey)?.selection : null) ?? cachedView;
      // Times past the range are only for Show More; a range with none of its own shows the empty state.
      const inRange = result.candidates.some((candidate) => Date.parse(candidate.start) < Date.parse(target.end));
      const candidates = inRange ? spreadAcrossDays(result.candidates, timeZone, SUGGESTED_SLOT_COUNT, target.end, { longestFirst: flexibleWindows }) : [];
      const keys = new Set(candidates.map(slotKey));
      const defaults = () => new Set(candidates.filter((candidate) => Date.parse(candidate.start) < Date.parse(target.end)).slice(0, SUGGESTED_SLOT_COUNT).map(slotKey));
      setState({
        phase: "range",
        flexibleWindows,
        candidates,
        verified: result.totalCalendarCount > 0 && result.checkedCalendarCount === result.totalCalendarCount,
        unchecked: result.uncheckedCalendars,
        errors: result.errors,
      });
      if (keepCurrent) {
        setSelected((current) => {
          const kept = [...current].filter((key) => keys.has(key));
          return kept.length ? new Set(kept) : defaults();
        });
        setPreviewing((current) => current && keys.has(current) ? current : null);
        return;
      }
      const restored = view?.selected.filter((key) => keys.has(key)) ?? [];
      setSelected(view && (restored.length || view.selected.length === 0) ? new Set(restored) : defaults());
      setPreviewing(view?.previewing && keys.has(view.previewing) ? view.previewing : null);
      setVisibleCount(view?.visibleCount ?? SUGGESTED_SLOT_COUNT);
    };
    try {
      if (target.kind === "specific") {
        setState({ phase: "loading" });
        const check = await mailClient.checkProposedTime({ start: target.start, end: target.end, timeZone, driveTimeBufferMinutes: preferences.driveTimeBufferMinutes, ...(inPerson ? { inPerson } : {}) });
        // The day feeds conflict names, match detection, break warnings, and the day preview.
        // A failed read stays null so the day preview reads it again and can offer Try Again.
        const dayEvents = await eventsOnDay(new Date(target.start)).catch(() => null);
        // An in-person time also conflicts with a meeting inside the drive time buffer.
        const pad = inPerson ? preferences.driveTimeBufferMinutes * 60_000 : 0;
        const bufferedTarget = { start: new Date(Date.parse(target.start) - pad).toISOString(), end: new Date(Date.parse(target.end) + pad).toISOString() };
        const overlapping = check.status === "conflicting" ? (dayEvents ?? []).filter((event) => !event.allDay && rangesOverlap(event, bufferedTarget)) : [];
        const match = identity ? findCalendarMatch(identity, target, dayEvents ?? []) : null;
        const conflictTitles = [...new Set(overlapping.filter((event) => !match || !sameAccountEvent(event, match.event)).map((event) => event.title))];
        if (isCurrent()) setState({ phase: "specific", check, conflictTitles, match, dayEvents });
      } else {
        const request = {
          rangeStart: target.start,
          // One more span than shown, so Show More can offer later days, unless the range was stated.
          rangeEnd: searchedRange(target, rangeStated).end,
          ...(rangeStated ? {} : { shownRangeEnd: target.end }),
          preferences: {
            ...preferences,
            workingWindows: windowsWithin(preferences.workingWindows, bounds),
            defaultDurationMinutes: durationMinutes,
          },
          maxPerDay: SLOTS_PER_DAY,
          ...(flexibleWindows ? { flexibleWindows } : {}),
          ...(inPerson ? { inPerson } : {}),
          ...(coworkers ? { coworkers } : {}),
          // Named dates limit only the stated range; excluded times always apply.
          ...(rangeStated && namedDates.length ? { dates: namedDates } : {}),
          ...(excludedTimes.length ? { excludedTimes } : {}),
          // This conversation's own offered times show plainly.
          ...(threadId ? { threadId } : {}),
        };
        const key = availabilityKey(request);
        rangeKey.current = key;
        // Times found moments ago show at once while the calendar is checked again.
        const cached = readAvailability(key);
        const cachedEligible = cached ? eligibleAvailability(cached.result) : null;
        if (cachedEligible) showRange(cachedEligible, cached?.view ?? null, false);
        else setState({ phase: "loading" });
        if (flexibleWindows) setCheckingWindows(true);
        const result = await mailClient.findAvailability(request);
        storeAvailability(key, result);
        if (!isCurrent()) return;
        const eligible = eligibleAvailability(result);
        if (cachedEligible && sameAvailability(cachedEligible, eligible)) return;
        showRange(eligible, null, cached !== null);
      }
    } catch (reason) {
      if (isCurrent()) setState({ phase: "error", message: errorMessage(reason) });
    } finally {
      if (isCurrent()) setCheckingWindows(false);
    }
  }, [bounds, coworkers, identity, durationMinutes, flexibleWindows, inPerson, preferences, rangeStated, timeZone, threadId, sessionKey, namedDates, excludedTimes]);

  // The user's choices among the shown times outlast the card.
  useEffect(() => {
    if (state.phase === "range" && rangeKey.current) {
      const view = { selected: [...selected], previewing, visibleCount };
      rememberAvailabilityView(rangeKey.current, view);
      if (sessionKey) {
        const kept = readSchedulingSession(sessionKey)?.selection;
        if (!kept || kept.previewing !== view.previewing || kept.visibleCount !== view.visibleCount || kept.selected.join("|") !== view.selected.join("|")) {
          selectInSchedulingSession(sessionKey, view);
        }
      }
    }
  }, [state, selected, previewing, visibleCount, sessionKey]);

  // A newly checked exact time opens its day; collapsing is kept for that same time.
  const specificSlotKey = query?.kind === "specific" ? `${query.start}|${query.end}` : null;
  useEffect(() => {
    if (!specificSlotKey || specificSlotKey === specificSlotSeen.current) return;
    specificSlotSeen.current = specificSlotKey;
    setSpecificOpen(true);
  }, [specificSlotKey]);

  // The range's meetings, read once, flag a time with little break beside it before its day is opened.
  const [rangeEvents, setRangeEvents] = useState<ScheduleEvent[] | null>(null);
  const rangeStart = state.phase === "range" && query?.kind === "range" ? query.start : null;
  const rangeEnd = rangeStart && query ? searchedRange(query, rangeStated).end : null;
  useEffect(() => {
    setRangeEvents(rangeStart && rangeEnd ? cachedEventsInRange(rangeStart, rangeEnd) : null);
    if (!rangeStart || !rangeEnd) return;
    let current = true;
    eventsInRange(rangeStart, rangeEnd)
      .then((events) => { if (current) setRangeEvents(events); })
      // Without them the times still show, just without the flag.
      .catch(() => undefined);
    return () => { current = false; };
  }, [rangeStart, rangeEnd, attempt]);

  useEffect(() => {
    if (!calendarConnected || !query || (needsHours && query.kind === "range")) return;
    let current = true;
    void run(query, () => current);
    return () => { current = false; };
    // `attempt` re-runs after a failure or a calendar change.
  }, [calendarConnected, query, attempt, run, needsHours]);
  // A date-only lookup checks whether this event is already on that day.
  const day = plan.day;
  const [dayLookup, setDayLookup] = useState<DayLookup | null>(null);
  const currentDay = calendarConnected && !query && dayLookup?.day === day && dayLookup?.identity === identity ? dayLookup : null;
  const dayMatch = currentDay && "match" in currentDay ? currentDay.match : null;
  useEffect(() => {
    if (!calendarConnected || query || !day || !identity) return;
    let current = true;
    const [year = 0, month = 1, date = 1] = day.split("-").map(Number);
    eventsOnDay(new Date(year, month - 1, date))
      .then((events) => { if (current) setDayLookup({ day, identity, match: findDayMatch(identity, day, events) }); })
      .catch((reason) => { if (current) setDayLookup({ day, identity, error: errorMessage(reason) }); });
    return () => { current = false; };
  }, [calendarConnected, day, query, identity, attempt]);
  const matchedEvent = useStableValue(query
    ? (state.phase === "specific" && state.match?.kind === "same" ? state.match.event : null)
    : (plan.day ? dayMatch?.event ?? null : null), sameMatchedEvent);
  const matched = matchedEvent !== null;
  // Reported when the matched event changes, not when the caller's callback does.
  const reportMatch = useEffectEvent((event: ScheduleEvent | null) => onMatchChange?.(event));
  useEffect(() => { reportMatch(matchedEvent); }, [matchedEvent]);
  // The conversation's event is on the calendar, so it is booked: its held times are released.
  const releaseBooked = useEffectEvent((event: ScheduleEvent) => {
    void releaseHolds({ reason: "booked", event: event.allDay ? null : { title: event.title, start: event.start, end: event.end } });
  });
  // Once per event and set of holds, so a re-check that finds it again asks nothing more.
  const bookedRelease = useRef<string | null>(null);
  const holding = holds.length > 0;
  const holdIds = holds.map((hold) => hold.id).join("|");
  useEffect(() => {
    if (!matchedEvent || !holdIds) return;
    const key = `${matchedEvent.accountId}|${matchedEvent.id}|${holdIds}`;
    if (bookedRelease.current === key) return;
    bookedRelease.current = key;
    releaseBooked(matchedEvent);
  }, [matchedEvent, holdIds]);
  // Reported once per distinct search and length, not when the caller's callback changes.
  const reportSearch = useEffectEvent((search: EffectiveSearch) => onSearchChange?.(search));
  useEffect(() => {
    if (query?.kind === "range") reportSearch({
      query, durationMinutes, bounds,
      ...(rangeStated && namedDates.length ? { dates: namedDates } : {}),
      ...(excludedTimes.length ? { excludedTimes } : {}),
    });
  }, [query, durationMinutes, bounds, rangeStated, namedDates, excludedTimes]);

  // Each held time can be released from the ⋯ menu, or all at once from the note.
  const holdActions = holds.map((hold) => ({ label: `Release ${formatHoldTime(hold, timeZone)}`, onSelect: () => void releaseHolds({ reason: "manual", holdIds: [hold.id] }) }));
  const loadedEvents = [...(rangeEvents ?? []), ...(state.phase === "specific" ? state.dayEvents ?? [] : [])];
  const holdNotes = holding || holdError ? <>
    {holding ? <p className="meeting-scheduler-note" role="note">
      {(() => {
        const until = new Intl.DateTimeFormat(undefined, { weekday: "short", month: "short", day: "numeric", timeZone })
          .format(new Date(Math.max(...holds.map((hold) => Date.parse(hold.expiresAt)))));
        const people = holdPeople(holds);
        return <span title={`Offered to ${peopleFull(people)}`}>Holding {holds.length === 1 ? "1 time" : `${holds.length} times`} for {peopleShort(people)} until {until}</span>;
      })()}{" "}
      <button type="button" className="btn-link" aria-label="Release Held Times" onClick={() => void releaseHolds({ reason: "manual" })}>Release</button>
    </p> : null}
    {holds.map((hold) => {
      const booking = heldTimeBooking(hold, loadedEvents, matchedEvent);
      if (!booking) return null;
      const when = formatHoldTime(hold, timeZone);
      return <p key={hold.id} className="meeting-scheduler-note meeting-slot-conflicting" role="note">
        <CircleAlert size={ICON_SIZE.xs} aria-hidden="true" /> {when}, which you offered {peopleShort(hold.recipients)}, is now booked: {booking}.{" "}
        <button type="button" className="btn-link" aria-label={`Release ${when}`} onClick={() => void releaseHolds({ reason: "manual", holdIds: [hold.id] })}>Release</button>
      </p>;
    })}
    {holdError ? <p className="meeting-scheduler-note" role="alert">{holdError}</p> : null}
  </> : null;

  // Other times go to the shared session when the caller owns one; otherwise
  // they replace the times here, from that day forward.
  const findOtherTimes = (start: string) => {
    if (onFindOtherTimes) {
      onFindOtherTimes(start);
      return;
    }
    const day = new Date(start);
    day.setHours(0, 0, 0, 0);
    setOverride(lookaheadRange(new Date(Math.max(day.getTime(), Date.now()))));
  };
  const mornings = bounds.dayStart === MORNINGS.dayStart && bounds.dayEnd === MORNINGS.dayEnd;
  const afternoons = bounds.dayStart === AFTERNOONS.dayStart && bounds.dayEnd === AFTERNOONS.dayEnd;
  // A part of the day replaces any hours already set and keeps the weekdays; pressing it again clears the hours.
  const toggleHours = (hours: typeof MORNINGS | typeof AFTERNOONS, pressed: boolean) =>
    setBounds((current) => ({ ...current, ...(pressed ? { dayStart: null, dayEnd: null } : hours) }));
  // Part of the day narrows the times shown; the arrows beside the range move to other days.
  // The length sits with the part of the day: both change which times fit, while the range row only pages.
  const adjust = <div className="meeting-scheduler-adjust">
    <AvailabilityProfileSelect meetingType={plan.meetingType} />
    <div className="meeting-scheduler-when">
      <div className="segmented meeting-scheduler-hours" role="group" aria-label="Part of the day">
        <button type="button" className="segment" aria-pressed={!bounds.dayStart && !bounds.dayEnd} onClick={() => setBounds((current) => ({ ...current, dayStart: null, dayEnd: null }))}>Any Time</button>
        <button type="button" className="segment" aria-pressed={mornings} onClick={() => toggleHours(MORNINGS, mornings)}>Mornings</button>
        <button type="button" className="segment" aria-pressed={afternoons} onClick={() => toggleHours(AFTERNOONS, afternoons)}>Afternoons</button>
      </div>
      {flexibleWindows ? null : <select
        className="meeting-scheduler-length"
        aria-label="Meeting Length"
        value={durationMinutes}
        onChange={(event) => setChosenLength(Number(event.target.value))}
      >{[...new Set([...MEETING_LENGTHS, durationMinutes])].sort((left, right) => left - right)
          .map((minutes) => <option key={minutes} value={minutes}>{formatLength(minutes)}</option>)}</select>}
    </div>
    {/* Days the email named narrow the search; the user can still look at the others. */}
    {bounds.weekdays.length || shownDates.length ? <p className="meeting-scheduler-note">
      Only {shownDates.length ? formatNamedDates(shownDates) : formatWeekdays(bounds.weekdays)}{" "}
      <button type="button" className="btn-link" onClick={() => {
        setBounds((current) => ({ ...current, weekdays: [] }));
        setDates([]);
      }}>Show All Days</button>
    </p> : null}
    {excludedTimes.length ? <p className="meeting-scheduler-note">
      Excluding {new Intl.ListFormat(undefined, { type: "conjunction" }).format(excludedTimes.map((time) => formatSlot(time, timeZone)))}{" "}
      <button type="button" className="btn-link" onClick={() => setExcludedTimes([])}>Include These Times</button>
    </p> : null}
    {adjustInput}
  </div>;
  const coverageNote = (text: string) => <p className="meeting-scheduler-note" role="note">
    {text} <button type="button" className="btn-link" onClick={onOpenCalendarSettings}>Calendar Settings</button>
  </p>;

  if (calendarConnected && needsHours && query?.kind === "range") return <div className="meeting-scheduler" role="group" aria-label="Schedule">
    {adjust}
    <p className="context-status" role="status">Choose hours for this {plan.meetingType} invitation, or associate a profile in Settings → Availability.</p>
    {profileChoice?.onOpenAvailabilitySettings ? <button type="button" className="btn btn-sm" onClick={profileChoice.onOpenAvailabilitySettings}>Availability Settings</button> : null}
  </div>;

  if (!calendarConnected) {
    return <div className="meeting-scheduler" role="group" aria-label="Schedule">
      <p className="context-status">Connect a calendar to check times for this meeting.</p>
      <button type="button" className="btn-link context-link-button" onClick={onOpenCalendarSettings}>Calendar Settings</button>
      {extraActions ? <div className="meeting-scheduler-actions">{extraActions}</div> : null}
    </div>;
  }
  // A bare day or an undated event has nothing to check against the calendar.
  if (!query && day) {
    return <div className="meeting-scheduler" role="group" aria-label="Schedule">
      {/* The calendar copy says when it happens, which the email did not. */}
      <p className="meeting-slot">{formatDay(day)} · {dayMatch ? matchedTime(dayMatch.event, timeZone) : "Time not set"}</p>
      {dayMatch ? <p className="meeting-slot-status meeting-slot-added"><CircleCheck size={ICON_SIZE.xs} aria-hidden="true" /> Already on your calendar</p> : null}
      {currentDay && "error" in currentDay ? <div className="meeting-scheduler-error" role="alert">
        <p>Couldn’t check whether this event is already on your calendar. {currentDay.error}</p>
        <button type="button" className="btn btn-sm" onClick={() => setAttempt((value) => value + 1)}><RotateCcw size={ICON_SIZE.sm} /> Try Again</button>
      </div> : null}
      {dayMatch ? <div className="meeting-scheduler-actions">
        {onOpenCalendarEvent ? <button type="button" className="btn btn-sm btn-primary" onClick={() => onOpenCalendarEvent(dayMatch.event)}><CalendarCheck size={ICON_SIZE.sm} /> Open in Calendar</button> : null}
        {matchedActions}
        <MoreActionsMenu label="More actions" actions={[{ label: "Add Again", onSelect: () => onAddToCalendar({ start: day, end: day, allDay: false, timeUnspecified: true }) }, ...moreActions, ...holdActions]} />
      </div> : <div className="meeting-scheduler-actions">
        <button type="button" className={`btn btn-sm${announced ? " btn-primary" : ""}`} onClick={() => onAddToCalendar({ start: day, end: day, allDay: false, timeUnspecified: true })}><CalendarPlus size={ICON_SIZE.sm} /> Add to Calendar</button>
      </div>}
    </div>;
  }
  if (!query && plan.undated) {
    return <div className="meeting-scheduler" role="group" aria-label="Schedule">
      <p className="context-status">No date yet. Use Edit to set one.</p>
    </div>;
  }
  if (!query) {
    return <div className="meeting-scheduler" role="group" aria-label="Schedule">
      <p className="context-status">{announced ? "This event has already happened." : "That time has already passed."}</p>
      {announced ? null : <div className="meeting-scheduler-actions">
        <button type="button" className="btn btn-sm" onClick={() => findOtherTimes(new Date().toISOString())}>Find New Times</button>
      </div>}
    </div>;
  }

  const changingFormat = state.phase === "range" && state.flexibleWindows !== flexibleWindows;
  return <div className="meeting-scheduler" role="group" aria-label="Schedule">
    {offerFormat && query.kind === "range" ? <div className="segmented meeting-scheduler-hours" role="group" aria-label="Offer format">
      <button type="button" className="segment" aria-pressed={flexibleWindows} onClick={() => offerFormat.onChange(true)}>Flexible Windows</button>
      <button type="button" className="segment" aria-pressed={!flexibleWindows} onClick={() => offerFormat.onChange(false)}>Specific Times</button>
    </div> : null}
    {state.phase === "idle" || state.phase === "loading" || changingFormat ? <p className="context-status" role="status">Checking your calendar…</p> : null}
    {state.phase === "error" ? <div className="meeting-scheduler-error" role="alert">
      <p>{state.message}</p>
      <button type="button" className="btn btn-sm" onClick={() => setAttempt((value) => value + 1)}><RotateCcw size={ICON_SIZE.sm} /> Try Again</button>
    </div> : null}
    {state.phase === "specific" && query.kind === "specific" ? <>
      <SlotDayToggle
        id={`${previewId}-specific`}
        label={formatSlot(query, timeZone)}
        slot={query}
        timeZone={timeZone}
        warning={state.dayEvents ? breakWarning(state.dayEvents, query, { conflicts: state.check.conflicts, matched: state.match }) : null}
        events={state.dayEvents}
        context={{ conflicts: state.check.conflicts, matched: state.match }}
        open={specificOpen}
        onToggle={() => setSpecificOpen((current) => !current)}
      >
        {state.match?.kind === "same" ? <>
          <p className="meeting-slot-status meeting-slot-added"><CircleCheck size={ICON_SIZE.xs} aria-hidden="true" /> {addedText(state.match, query, timeZone)}</p>
          {state.conflictTitles.length ? <p className="meeting-slot-status meeting-slot-conflicting"><CircleAlert size={ICON_SIZE.xs} aria-hidden="true" /> Also overlaps {state.conflictTitles.join(", ")}</p> : null}
        </> : state.match?.kind === "maybe" ? <>
          <p className="meeting-slot-status"><CircleAlert size={ICON_SIZE.xs} aria-hidden="true" /> May already be on your calendar as {state.match.event.title}</p>
          {state.conflictTitles.length ? <p className="meeting-slot-status meeting-slot-conflicting"><CircleAlert size={ICON_SIZE.xs} aria-hidden="true" /> Also overlaps {state.conflictTitles.join(", ")}</p> : null}
        </> : <p className={`meeting-slot-status meeting-slot-${state.check.status}`}>
          {state.check.status === "free" ? <><CircleCheck size={ICON_SIZE.xs} aria-hidden="true" /> You&rsquo;re free</> : null}
          {state.check.status === "conflicting" ? <><CircleAlert size={ICON_SIZE.xs} aria-hidden="true" /> {state.conflictTitles.length ? `Conflicts with ${state.conflictTitles.join(", ")}` : "Conflicts with another event"}</> : null}
          {state.check.status === "partiallyChecked" ? <>Free on the calendars that could be checked</> : null}
          {state.check.status === "unverified" ? <>No calendar could be checked</> : null}
        </p>}
        {state.check.status === "partiallyChecked" ? coverageNote(uncheckedNote(state.check.uncheckedCalendars, "this time")) : null}
        {state.check.errors.length > 0 ? <details className="meeting-scheduler-note"><summary>Calendar check details</summary><ul>{state.check.errors.map((error, index) => <li key={index}>{error}</li>)}</ul></details> : null}
      </SlotDayToggle>
      <div className="meeting-scheduler-actions">
        {state.match && onOpenCalendarEvent ? <button type="button" className={`btn btn-sm${matched ? " btn-primary" : ""}`} onClick={() => onOpenCalendarEvent(state.match!.event)}><CalendarCheck size={ICON_SIZE.sm} /> Open in Calendar</button> : null}
        {/* Adding a second copy of an event already there takes a deliberate choice, so it waits in the ⋯ menu. */}
        {matched ? null : <button type="button" className={`btn btn-sm${announced && !state.match ? " btn-primary" : ""}`} onClick={() => onAddToCalendar(query)}><CalendarPlus size={ICON_SIZE.sm} /> Add to Calendar</button>}
        {/* The matched event is this one, so only other overlaps rule out a reply that the time works. */}
        {announced || (state.check.status === "conflicting" && !(state.match?.kind === "same" && state.conflictTitles.length === 0)) ? null
          : <button type="button" className="btn btn-sm" onClick={() => onConfirmTime(query)}>Reply &ldquo;That Works&rdquo;</button>}
        {announced ? null : <button type="button" className="btn btn-sm" onClick={() => findOtherTimes(query.start)}>Find Other Times</button>}
        {matched ? null : extraActions}
        {matched ? <>
          {matchedActions}
          <MoreActionsMenu label="More actions" actions={[{ label: "Add Again", onSelect: () => onAddToCalendar(query) }, ...moreActions, ...holdActions]} />
        </> : holdActions.length ? <MoreActionsMenu label="More actions" actions={holdActions} /> : null}
      </div>
    </> : null}
    {state.phase === "range" && !changingFormat && query.kind === "range" ? <>
      <div className="meeting-scheduler-range">
        <button type="button" className="btn-icon btn-icon-sm" aria-label="Earlier" title="Earlier days" disabled={shift === 0} onClick={() => setShift((current) => current - 1)}><ChevronLeft size={ICON_SIZE.sm} /></button>
        <p>{[formatRange(query, timeZone), formatHours(bounds)].filter(Boolean).join(" · ")}</p>
        <button type="button" className="btn-icon btn-icon-sm" aria-label="Later" title="Later days" onClick={() => setShift((current) => current + 1)}><ChevronRight size={ICON_SIZE.sm} /></button>
      </div>
      {/* Ways to change the times come before the times. */}
      {adjust}
      {state.candidates.length === 0 ? <>
        <p className="context-status">No open times within the selected hours for this range.</p>
        {extraActions || holdActions.length ? <div className="meeting-scheduler-actions">
          {extraActions}
          {holdActions.length ? <MoreActionsMenu label="More actions" actions={holdActions} /> : null}
        </div> : null}
      </> : <>
        <div className="meeting-slots" role="group" aria-label="Open times">
          {state.candidates.slice(0, visibleCount)
            .sort((left, right) => Date.parse(left.start) - Date.parse(right.start))
            .map((candidate, index) => {
              const key = slotKey(candidate);
              const checked = selected.has(key);
              const open = previewing === key;
              const label = formatSlot(candidate, timeZone);
              const id = `${previewId}-${index}`;
              // A window is tight only when the meeting can't fit in it with a break from its neighbors.
              const warning = rangeEvents ? breakWarning(rangeEvents, candidate, {}, inPerson ? preferences.driveTimeBufferMinutes : 0, state.flexibleWindows ? durationMinutes : undefined) : null;
              // Offered in another conversation: still offered here, but marked.
              const held = heldChip(candidate.heldBy);
              // Including a time and looking at its day are separate choices.
              return <SlotDayToggle
                key={key}
                id={id}
                label={<SlotWhen slot={candidate} timeZone={timeZone} />}
                slot={candidate}
                timeZone={timeZone}
                warning={warning}
                held={held}
                open={open}
                onToggle={() => setPreviewing(open ? null : key)}
                checked={checked}
                leading={<label className="meeting-slot-check">
                  <input type="checkbox" aria-label={`Include ${label}`} checked={checked} onChange={() => setSelected((current) => {
                    const next = new Set(current);
                    if (checked) next.delete(key);
                    else next.add(key);
                    return next;
                  })} />
                </label>}
              />;
            })}
        </div>
        <p className="context-status meeting-slots-coverage">Showing {Math.min(visibleCount, state.candidates.length)} of {state.candidates.length} {flexibleWindows ? "windows" : "times"} through {formatLastDay(searchedRange(query, rangeStated), timeZone)}</p>
        {(() => {
          const chosen = state.candidates
            .filter((candidate) => selected.has(slotKey(candidate)))
            .sort((left, right) => Date.parse(left.start) - Date.parse(right.start));
          // The count follows each checkbox, so the times above read as the button's choice.
          const label = flexibleWindows ? "Window" : "Time";
          const countLabel = chosen.length === 0 ? `${label}s` : `${chosen.length} ${label}${chosen.length === 1 ? "" : "s"}`;
          const reply = () => {
            const earliest = earliestMeetingSuggestion(preferences.minimumNoticeMinutes);
            if (chosen.some((candidate) => Date.parse(candidate.start) < earliest)) {
              setAttempt((value) => value + 1);
              return;
            }
            onReplyWithTimes(flexibleWindows
              ? chosen.map((candidate) => ({ ...candidate, window: inPerson ? "local" : "zoned", meetingMinutes: durationMinutes }))
              : chosen);
          };
          return <div className="meeting-scheduler-actions">
            <button type="button" className="btn btn-sm btn-primary" disabled={chosen.length === 0 || (flexibleWindows && (checkingWindows || !state.verified))} onClick={reply}>{intoDraft ? "Insert" : "Draft Reply With"} {countLabel}</button>
            {visibleCount < state.candidates.length
              ? <button type="button" className="btn btn-sm" onClick={() => setVisibleCount((current) => current + SUGGESTED_SLOT_COUNT)}>Show {Math.min(SUGGESTED_SLOT_COUNT, state.candidates.length - visibleCount)} More</button>
              // Out of times: the button moves on to the days after the ones searched, as the Later arrow does.
              : <button type="button" className="btn btn-sm" onClick={() => setShift((current) => current + nextShift)}>Show {formatShortRange(shiftedRange(query, nextShift), timeZone)}</button>}
            {extraActions}
            {holdActions.length ? <MoreActionsMenu label="More actions" actions={holdActions} /> : null}
          </div>;
        })()}
      </>}
      {state.verified ? null : coverageNote(state.unchecked.length === 0 && !state.candidates.some((candidate) => candidate.status === "partiallyChecked")
          ? "No calendar could be checked, so these times may conflict."
          : uncheckedNote(state.unchecked, "these times"))}
      {!state.verified && flexibleWindows && state.candidates.length > 0 ? <p className="context-status">All selected calendars need to be checked before you can share windows.</p> : null}
      {!state.verified && state.errors.length > 0 ? <details className="meeting-scheduler-note">
        <summary>Calendar check details</summary>
        <ul>{state.errors.map((error, index) => <li key={index}>{error}</li>)}</ul>
      </details> : null}
    </> : null}
    {holdNotes}
  </div>;
}
