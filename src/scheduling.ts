import type { BusyInterval, MeetingType, ActionProposal, AvailabilityCandidate, AvailabilityWindow, ChatAvailability, MeetingProposal, ProposedTime, TimeSearch } from "./domain";
import { dateInputValue } from "./calendarTime";

/** Days searched when a meeting names no usable time or range. */
export const SCHEDULE_LOOKAHEAD_DAYS = 7;
/** Longest range searched for open times in one card. */
export const MAX_SCHEDULE_RANGE_DAYS = 14;
/** Open times offered in a card at first, and added by each "Show 3 More". */
export const SUGGESTED_SLOT_COUNT = 3;
/** Open times fetched per day, so "Show 3 More" has later slots to offer. */
export const SLOTS_PER_DAY = 3;
/** Longest adjustment the user can type for Find Times; the native layer enforces the same limit. */
export const FIND_TIMES_INSTRUCTION_MAX_CHARS = 300;
/** Where Mornings end and Afternoons begin, in the user's time zone. */
export const MIDDAY = "12:00";
/** A break shorter than this beside an offered time is marked as tight in its day's preview. */
export const TIGHT_BREAK_MINUTES = 15;
export const MIN_MEETING_MINUTES = 5;
export const MAX_MEETING_MINUTES = 720;

const DAY_MS = 86_400_000;

/** Earliest start Find Times may offer, as a timestamp independent of timezone. */
export function earliestMeetingSuggestion(minimumNoticeMinutes: number, now = Date.now()): number {
  return now + minimumNoticeMinutes * 60_000;
}

/**
 * What to check on the calendar: one exact time, or a range to search for
 * open times. `null` means the proposed time or range has already passed,
 * unless the plan names a `day` or is `undated`.
 */
export type ScheduleQuery =
  | { kind: "specific"; start: string; end: string }
  | { kind: "range"; start: string; end: string };

export type SchedulePlan = {
  meetingType?: MeetingType | null;
  query: ScheduleQuery | null;
  proposedTimes?: ProposedTime[];
  durationMinutes: number;
  /**
   * Nothing stated a length, so `durationMinutes` is the profile's default
   * meeting length and follows a change of availability profile.
   */
  durationIsDefault?: boolean;
  /** The meeting gave no timezone, so the user's own is assumed. */
  timeZoneAssumed: boolean;
  /**
   * An event the email announces at a set time, rather than one still to be
   * agreed: it is added as given, never answered with other times.
   */
  announced?: boolean;
  /** A `YYYY-MM-DD` day whose time must be entered before adding. */
  day?: string;
  /** An announced event that names no date yet. */
  undated?: boolean;
  /** Days and hours a range search starts limited to. */
  bounds?: DayBounds;
  /**
   * The range came from the email, a chat answer, or the AI search, so only
   * it is searched: Show More never offers days after what was asked for.
   */
  rangeStated?: boolean;
  /** Local `YYYY-MM-DD` days the AI search named; searched only while the stated range is shown. */
  dates?: string[];
  /** Times a participant said do not work; always avoided while they stand. */
  excludedTimes?: BusyInterval[];
};

const DATE_PATTERN = /^\d{4}-\d{2}-\d{2}$/;

/** Marks a plan whose length came from the profile rather than the email. */
export function defaultLength(value: number | null | undefined): { durationIsDefault?: true } {
  return value == null || !Number.isFinite(value) ? { durationIsDefault: true } : {};
}

export function clampMeetingMinutes(value: number | null | undefined, fallback: number): number {
  const minutes = value ?? fallback;
  if (!Number.isFinite(minutes)) return fallback;
  return Math.min(MAX_MEETING_MINUTES, Math.max(MIN_MEETING_MINUTES, Math.round(minutes)));
}

/** A search range that never starts in the past and never exceeds the maximum. */
export function boundedRange(start: Date, end: Date, now: Date): ScheduleQuery | null {
  const from = Math.max(start.getTime(), now.getTime());
  const to = Math.min(end.getTime(), from + MAX_SCHEDULE_RANGE_DAYS * DAY_MS);
  if (!Number.isFinite(from) || !Number.isFinite(to) || to <= from) return null;
  return { kind: "range", start: new Date(from).toISOString(), end: new Date(to).toISOString() };
}

export function lookaheadRange(now: Date): ScheduleQuery {
  return { kind: "range", start: now.toISOString(), end: new Date(now.getTime() + SCHEDULE_LOOKAHEAD_DAYS * DAY_MS).toISOString() };
}

/**
 * Plans the calendar check for a meeting suggestion: its exact time when it
 * has a start (ending at its stated end, or after its duration), otherwise its
 * day, otherwise its search range, otherwise the next week. An announced event
 * without a date is never matched against the next week's open times.
 */
export function planMeeting(proposal: MeetingProposal, now: Date, defaultDurationMinutes: number): SchedulePlan {
  const timeZoneAssumed = !proposal.timeZone;
  const announced = proposal.intent === "attend";
  const kind = announced ? { announced } : {};
  const start = proposal.normalizedStart ? new Date(proposal.normalizedStart) : null;
  if (start && Number.isFinite(start.getTime())) {
    const statedEnd = proposal.normalizedEnd ? new Date(proposal.normalizedEnd) : null;
    const hasEnd = statedEnd !== null && Number.isFinite(statedEnd.getTime()) && statedEnd > start;
    const durationMinutes = hasEnd
      ? clampMeetingMinutes(Math.round((statedEnd.getTime() - start.getTime()) / 60_000), defaultDurationMinutes)
      : clampMeetingMinutes(proposal.durationMinutes, defaultDurationMinutes);
    const end = hasEnd ? statedEnd : new Date(start.getTime() + durationMinutes * 60_000);
    // A specific time keeps the length it was checked with.
    return {
      query: start > now ? { kind: "specific", start: start.toISOString(), end: end.toISOString() } : null,
      durationMinutes,
      timeZoneAssumed,
      ...kind,
    };
  }
  const durationMinutes = clampMeetingMinutes(proposal.durationMinutes, defaultDurationMinutes);
  const length = { durationMinutes, ...defaultLength(proposal.durationMinutes) };
  if (proposal.eventDate && DATE_PATTERN.test(proposal.eventDate)) {
    return {
      query: null,
      ...(proposal.eventDate >= dateInputValue(now) ? { day: proposal.eventDate } : {}),
      durationMinutes,
      timeZoneAssumed: false,
      ...kind,
    };
  }
  if (proposal.searchRangeStart && proposal.searchRangeEnd) {
    // Days the email named, such as "Tuesday or Thursday", narrow the range; the card can widen it again.
    const weekdays = (proposal.weekdays ?? []).filter((day) => Number.isInteger(day) && day >= 0 && day <= 6);
    const bounds = weekdays.length ? { bounds: { ...ANY_TIME, weekdays: [...new Set(weekdays)].sort((left, right) => left - right) } } : {};
    const query = boundedRange(new Date(proposal.searchRangeStart), new Date(proposal.searchRangeEnd), now);
    return { query, ...(query ? { rangeStated: true } : {}), ...length, ...bounds, timeZoneAssumed, ...kind };
  }
  if (announced) return { query: null, undated: true, durationMinutes, timeZoneAssumed, announced };
  return { query: lookaheadRange(now), ...length, timeZoneAssumed };
}

/**
 * What tells one meeting suggestion from another in the same conversation:
 * the message it came from, its title, and the range it searches. Every place
 * that starts a session from a suggestion uses this key, so the one in
 * Availability and the one from the suggestion's own card agree.
 */
export function meetingProposalKey(proposal: MeetingProposal): string {
  return JSON.stringify([proposal.evidence.sourceMessageId, proposal.title, proposal.searchRangeStart, proposal.searchRangeEnd]);
}

/** A search already found for a conversation, with why it was chosen. */
export type SuggestedSearch = { plan: SchedulePlan; reason: string; proposalKey: string };

/**
 * The date range a meeting suggestion (from a brief, Suggestions, or Thread
 * Chat) already found for a conversation, so Find Times can offer it without
 * asking again. Only a meeting still to be arranged over a range that hasn't
 * passed counts; an exact time is checked on the suggestion's own card.
 */
export function suggestedSearch(proposals: ActionProposal[], now: Date, defaultDurationMinutes: number): SuggestedSearch | null {
  for (const proposal of proposals) {
    if (proposal.type !== "meeting" || proposal.intent !== "schedule" || proposal.normalizedStart) continue;
    if (!proposal.searchRangeStart || !proposal.searchRangeEnd) continue;
    const plan = planMeeting(proposal, now, defaultDurationMinutes);
    if (plan.query?.kind !== "range") continue;
    const words = proposal.rawTimeLanguage.trim();
    return { plan, reason: words ? `From the suggested meeting: “${words}”.` : "From the suggested meeting.", proposalKey: meetingProposalKey(proposal) };
  }
  return null;
}

/**
 * Whether reading a conversation should offer Find Times. Before suggestions
 * have run, or when they can't run, it is offered; the loading guard hides it
 * while suggestions (or a proactive brief) are read so it doesn't show and
 * then vanish. Open-ended range meetings render as follow-up tasks in
 * Suggestions rather than offering a second Find Times, so suggestions no
 * longer hide the header Find Times button. A reply always offers it.
 */
export function offersFindTimes({ replying, suggestionsAvailable, loading }: {
  replying: boolean;
  suggestionsAvailable: boolean;
  loading: boolean;
}): boolean {
  if (replying || !suggestionsAvailable) return true;
  // Held back while suggestions are read, so it doesn't show and then vanish.
  if (loading) return false;
  return true;
}

/** Plans the calendar search a chat answer asked for, with any weekdays and hours it named. */
export function planChatAvailability(request: ChatAvailability, now: Date, defaultDurationMinutes: number): SchedulePlan {
  const query = boundedRange(new Date(request.rangeStart), new Date(request.rangeEnd), now);
  return {
    query,
    ...(query ? { rangeStated: true } : {}),
    durationMinutes: clampMeetingMinutes(request.durationMinutes, defaultDurationMinutes),
    ...defaultLength(request.durationMinutes),
    timeZoneAssumed: false,
    bounds: { weekdays: request.weekdays, dayStart: request.dayStart, dayEnd: request.dayEnd },
  };
}

export const slotKey = (slot: Pick<AvailabilityCandidate, "start" | "end">) => `${slot.start}/${slot.end}`;

/** Which days and hours of the working week a range search keeps. */
export type DayBounds = {
  /** Allowed weekdays, 0 for Sunday; empty allows every day. */
  weekdays: number[];
  /** Earliest local start, `HH:MM`. */
  dayStart: string | null;
  /** Latest local end, `HH:MM`. */
  dayEnd: string | null;
};

export const ANY_TIME: DayBounds = { weekdays: [], dayStart: null, dayEnd: null };
export const MORNINGS = { dayStart: null, dayEnd: MIDDAY } as const;
export const AFTERNOONS = { dayStart: MIDDAY, dayEnd: null } as const;

/**
 * Working windows limited to the allowed weekdays and clipped to the day's
 * bounds; a window left empty is dropped.
 */
export function windowsWithin(windows: AvailabilityWindow[], bounds: DayBounds): AvailabilityWindow[] {
  return windows.flatMap((window) => {
    if (bounds.weekdays.length > 0 && !bounds.weekdays.includes(window.weekday)) return [];
    // Clock values are zero-padded `HH:MM`, so they compare as strings.
    const start = bounds.dayStart && bounds.dayStart > window.start ? bounds.dayStart : window.start;
    const end = bounds.dayEnd && bounds.dayEnd < window.end ? bounds.dayEnd : window.end;
    return start < end ? [{ ...window, start, end }] : [];
  });
}

/** Plans the calendar search Find Times read from a conversation. */
export function planTimeSearch(search: TimeSearch, now: Date, defaultDurationMinutes: number): SchedulePlan {
  const stated = boundedRange(new Date(search.rangeStart), new Date(search.rangeEnd), now);
  return {
    ...(search.meetingType ? { meetingType: search.meetingType } : {}),
    ...(search.proposedTimes?.length ? { proposedTimes: search.proposedTimes } : {}),
    // The provider only returns ranges that end in the future; one that has
    // since passed falls back to the coming week.
    query: stated ?? lookaheadRange(now),
    ...(stated ? { rangeStated: true } : {}),
    ...(search.dates?.length ? { dates: [...search.dates] } : {}),
    ...(search.excludedTimes?.length ? { excludedTimes: search.excludedTimes.map((time) => ({ ...time })) } : {}),
    durationMinutes: clampMeetingMinutes(search.durationMinutes, defaultDurationMinutes),
    ...defaultLength(search.durationMinutes),
    timeZoneAssumed: false,
    bounds: { weekdays: search.weekdays, dayStart: search.dayStart, dayEnd: search.dayEnd },
  };
}

/** The same-length range after (positive steps) or before (negative steps) a search range. */
export function shiftedRange(query: ScheduleQuery, steps: number): ScheduleQuery {
  const start = Date.parse(query.start);
  const span = Math.min(Date.parse(query.end) - start, MAX_SCHEDULE_RANGE_DAYS * DAY_MS);
  return { kind: "range", start: new Date(start + steps * span).toISOString(), end: new Date(start + (steps + 1) * span).toISOString() };
}

/**
 * The range a search covers: the shown range plus one more span after it,
 * which Show More draws later days from. A stated range is searched alone.
 */
export function searchedRange(query: ScheduleQuery, stated = false): ScheduleQuery {
  return { kind: "range", start: query.start, end: stated ? query.end : shiftedRange(query, 1).end };
}

/**
 * Orders open times so the first few, the ones offered by default, are spread
 * across the whole range rather than bunched on its first days: one on the
 * first day, one on the last, the rest evenly between, alternating mornings
 * and afternoons where a day has both. After them, each day's first slot
 * comes before any day's second, so "Show 3 More" still covers new days first.
 * With `rangeEnd`, the leading times come only from days inside the shown
 * range; times after it, found by searching beyond it, follow in the same
 * order and so come before any day's second time.
 *
 * A time already offered in another conversation (`heldBy`) is still shown,
 * but the leading times come from unheld ones, and held times follow the
 * unheld ones after them. Held times lead only when there aren't enough
 * unheld ones.
 *
 * With `longestFirst`, for flexible windows, a day's windows rank by length,
 * earliest among equal lengths: each offered day leads with its longest
 * window, morning or afternoon, and a day's longest comes before any day's
 * second longest.
 */
export function spreadAcrossDays<T extends Pick<AvailabilityCandidate, "start"> & { end?: string; heldBy?: readonly unknown[] }>(candidates: T[], timeZone: string, leading = SUGGESTED_SLOT_COUNT, rangeEnd?: string, { longestFirst = false }: { longestFirst?: boolean } = {}): T[] {
  const dayOf = new Intl.DateTimeFormat("en-CA", { year: "numeric", month: "2-digit", day: "2-digit", timeZone });
  const hourOf = new Intl.DateTimeFormat("en-GB", { hour: "2-digit", hourCycle: "h23", timeZone });
  const held = (candidate: T) => Boolean(candidate.heldBy?.length);
  const chronological = [...candidates].sort((left, right) => Date.parse(left.start) - Date.parse(right.start));
  const days = new Map<string, T[]>();
  for (const candidate of chronological) {
    const day = dayOf.format(new Date(candidate.start));
    days.set(day, [...(days.get(day) ?? []), candidate]);
  }
  if (longestFirst) {
    const minutes = (candidate: T) => (Date.parse(candidate.end ?? candidate.start) - Date.parse(candidate.start)) || 0;
    // A stable sort keeps equal lengths in time order.
    for (const slots of days.values()) slots.sort((left, right) => minutes(right) - minutes(left));
  }
  const rankOf = new Map<T, number>();
  for (const slots of days.values()) slots.forEach((slot, rank) => rankOf.set(slot, rank));
  const byRank = chronological
    .map((candidate) => ({ candidate, rank: rankOf.get(candidate) ?? 0 }))
    .sort((left, right) => left.rank - right.rank || Date.parse(left.candidate.start) - Date.parse(right.candidate.start))
    .map(({ candidate }) => candidate);
  const end = rangeEnd === undefined ? Infinity : Date.parse(rangeEnd);
  const slotsByDay = [...days.values()]
    .map((slots) => slots.filter((slot) => Date.parse(slot.start) < end && !held(slot)))
    .filter((slots) => slots.length > 0);
  const count = Math.min(leading, slotsByDay.length);
  const picks: T[] = [];
  for (let index = 0; index < count; index += 1) {
    const daySlots = slotsByDay[count === 1 ? 0 : Math.round(index * (slotsByDay.length - 1) / (count - 1))];
    if (!daySlots) continue;
    const afternoon = !longestFirst && index % 2 === 1 ? daySlots.find((slot) => Number(hourOf.format(new Date(slot.start))) >= Number(MIDDAY.slice(0, 2))) : undefined;
    const pick = afternoon ?? daySlots[0];
    if (pick) picks.push(pick);
  }
  // Too few unheld times in the range: held ones fill the leading places.
  const fallback = byRank.filter((candidate) => held(candidate) && Date.parse(candidate.start) < end).slice(0, leading - picks.length);
  picks.push(...fallback);
  const rest = byRank.filter((candidate) => !picks.includes(candidate));
  return [...picks, ...rest.filter((candidate) => !held(candidate)), ...rest.filter(held)];
}
