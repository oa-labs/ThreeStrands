// One scheduling session per conversation, or per new message: the search the
// Availability card shows and everything the user did to it. Every place
// scheduling starts (a meeting suggestion, Find Times, a Thread Chat answer,
// times an email offered, an invitation) starts or replaces the session
// instead of keeping a card of its own. Sessions live in memory until the app
// quits; they are never stored, synced, or exported.

import { useEffect, useSyncExternalStore } from "react";
import { subscribeStorageKey } from "./clientStorage";
import type { BusyInterval, ChatAvailability, MeetingProposal, OfferedTimes, TimeSearch } from "./domain";
import type { EventIdentity } from "./eventMatching";
import {
  ANY_TIME, clampMeetingMinutes, defaultLength, lookaheadRange, meetingProposalKey, planChatAvailability, planMeeting, planTimeSearch,
  type DayBounds, type SchedulePlan, type ScheduleQuery,
} from "./scheduling";
import { readLocalStorage, writeLocalStorage } from "./useLocalStorageState";

/** The key identifying a meeting suggestion; also in scheduling.ts for the search finder. */
export { meetingProposalKey } from "./scheduling";

/** Most sessions kept at once; the least recently used is dropped first. */
export const MAX_SCHEDULING_SESSIONS = 50;

export type SchedulingSessionKey = `thread:${string}` | `draft:${string}`;

/** A conversation's session, whether it is being read or replied to. */
export const threadSessionKey = (threadId: string): SchedulingSessionKey => `thread:${threadId}`;
/** A new message's session, before it belongs to a conversation. */
export const draftSessionKey = (draftId: string): SchedulingSessionKey => `draft:${draftId}`;

/** Where the shown search came from. */
export type SchedulingSource =
  | { kind: "suggestion"; proposalKey: string }
  | { kind: "findTimes" }
  | { kind: "chat"; entryId: string }
  | { kind: "offered"; sourceMessageId: string }
  | { kind: "invitation" }
  | { kind: "comingWeek" };

/** The meeting the times are for, to recognize it once it is on the calendar. */
export type SchedulingMeeting = { identity: EventIdentity; proposalKey: string };

/** Changes the user made to the search on screen. */
export type SchedulingAdjustments = {
  bounds: DayBounds;
  /** Ranges later (positive) or earlier (negative) than the search's own. */
  shift: number;
  /** A length the user picked; null follows the plan or the profile. */
  chosenLength: number | null;
  /** "Find Other Times" or "Find New Times" replacing the plan's query. */
  override: ScheduleQuery | null;
  /**
   * The AI search's named days still standing; empty once cleared with
   * "Show All Days". Optional so sessions written before the field existed
   * still restore, reading as the plan's dates.
   */
  dates?: string[];
  /**
   * The AI search's excluded times still standing; empty once cleared with
   * "Include These Times". Optional like `dates`.
   */
  excludedTimes?: BusyInterval[];
};

/** Which shown times are ticked, which day is open, and how many show. */
export type SchedulingSelection = { selected: string[]; previewing: string | null; visibleCount: number };

export type SchedulingSession = {
  key: SchedulingSessionKey;
  /** Bumped whenever a new search replaces the shown one; cards remount on it. */
  revision: number;
  plan: SchedulePlan;
  /** Why these days, shown above the times. */
  reason: string | null;
  /** Why a fallback search is shown, such as AI being unable to read the conversation. */
  fallback: string | null;
  source: SchedulingSource;
  /** What Find Times last read, so Re-read is offered only once it changes. */
  readFrom: string | null;
  meeting: SchedulingMeeting | null;
  adjustments: SchedulingAdjustments;
  /** Coworkers the user opted in to checking. */
  coworkers: string[];
  /** Null until the user's choice differs from the default ticks. */
  selection: SchedulingSelection | null;
};

/** What starts a session: a new search and where it came from. */
export type SchedulingSeed = {
  plan: SchedulePlan;
  reason: string | null;
  fallback?: string | null;
  source: SchedulingSource;
  readFrom?: string | null;
  meeting?: SchedulingMeeting | null;
};

const sessions = new Map<SchedulingSessionKey, SchedulingSession>();
const listeners = new Set<() => void>();

function notify() {
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

/** Stores a session as the most recently used, dropping the least recently used past the limit. */
function put(session: SchedulingSession) {
  sessions.delete(session.key);
  sessions.set(session.key, session);
  while (sessions.size > MAX_SCHEDULING_SESSIONS) sessions.delete(sessions.keys().next().value!);
  notify();
}

const initialAdjustments = (plan: SchedulePlan): SchedulingAdjustments => ({
  bounds: plan.bounds ?? ANY_TIME, shift: 0, chosenLength: null, override: null,
  ...(plan.dates ? { dates: [...plan.dates] } : {}),
  ...(plan.excludedTimes ? { excludedTimes: plan.excludedTimes.map((time) => ({ ...time })) } : {}),
});

export function readSchedulingSession(key: SchedulingSessionKey): SchedulingSession | null {
  return sessions.get(key) ?? null;
}

/**
 * Starts the session for a meeting suggestion unless it is already about that
 * meeting: pressing a suggestion's Find Times twice, after Availability
 * started it, or after adjusting its times changes nothing; any other meeting
 * takes the session over. Callers show the Availability card either way.
 */
export function ensureMeetingSession(key: SchedulingSessionKey, proposal: MeetingProposal, identity: EventIdentity, now: Date, defaultDurationMinutes: number): SchedulingSession {
  const proposalKey = meetingProposalKey(proposal);
  const current = sessions.get(key);
  if (current && (current.meeting?.proposalKey === proposalKey || (current.source.kind === "suggestion" && current.source.proposalKey === proposalKey))) return current;
  return startSchedulingSession(key, seedFromMeeting(proposal, proposalKey, identity, now, defaultDurationMinutes));
}

/** Replaces whatever the session showed with a new search; the coworkers opted in stay. */
export function startSchedulingSession(key: SchedulingSessionKey, seed: SchedulingSeed): SchedulingSession {
  const previous = sessions.get(key);
  const session: SchedulingSession = {
    key,
    revision: (previous?.revision ?? 0) + 1,
    plan: seed.plan,
    reason: seed.reason,
    fallback: seed.fallback ?? null,
    source: seed.source,
    readFrom: seed.readFrom ?? null,
    meeting: seed.meeting ?? null,
    adjustments: initialAdjustments(seed.plan),
    coworkers: previous?.coworkers ?? [],
    selection: null,
  };
  put(session);
  return session;
}

/**
 * A new search for the same meeting, such as an AI adjustment or Re-read: the
 * meeting and anything not given stay, the user's adjustments start over.
 */
export function replaceSchedulingSearch(key: SchedulingSessionKey, search: Pick<SchedulingSeed, "plan" | "reason"> & Partial<Pick<SchedulingSeed, "fallback" | "source" | "readFrom">>) {
  const previous = sessions.get(key);
  if (!previous) return;
  put({
    ...previous,
    revision: previous.revision + 1,
    plan: search.plan,
    reason: search.reason,
    fallback: search.fallback ?? null,
    source: search.source ?? previous.source,
    readFrom: search.readFrom === undefined ? previous.readFrom : search.readFrom,
    adjustments: initialAdjustments(search.plan),
    selection: null,
  });
}

export function adjustSchedulingSession(key: SchedulingSessionKey, patch: Partial<SchedulingAdjustments>) {
  const previous = sessions.get(key);
  if (!previous) return;
  put({ ...previous, adjustments: { ...previous.adjustments, ...patch } });
}

export function selectInSchedulingSession(key: SchedulingSessionKey, selection: SchedulingSelection) {
  const previous = sessions.get(key);
  if (!previous) return;
  put({ ...previous, selection });
}

export function setSchedulingCoworkers(key: SchedulingSessionKey, coworkers: string[]) {
  const previous = sessions.get(key);
  if (!previous) return;
  put({ ...previous, coworkers });
}

/** Records what Find Times read without changing the search. */
export function setSchedulingReadFrom(key: SchedulingSessionKey, readFrom: string | null) {
  const previous = sessions.get(key);
  if (!previous || previous.readFrom === readFrom) return;
  put({ ...previous, readFrom });
}

export function clearSchedulingSession(key: SchedulingSessionKey) {
  if (sessions.delete(key)) notify();
}

export function clearSchedulingSessions() {
  if (sessions.size === 0) return;
  sessions.clear();
  notify();
}

/** The session for a key, followed as any card changes it; null before one starts. */
export function useSchedulingSession(key: SchedulingSessionKey | null): SchedulingSession | null {
  const session = useSyncExternalStore(subscribe, () => (key ? sessions.get(key) ?? null : null), () => null);
  // Looking at a session counts as using it, so an open conversation's is not the one dropped.
  useEffect(() => {
    const current = key ? sessions.get(key) : undefined;
    if (current) {
      sessions.delete(current.key);
      sessions.set(current.key, current);
    }
  }, [key]);
  return session;
}

// Seeds, one per place scheduling starts.

/** A meeting suggestion's search, with the meeting it is for. */
export function seedFromMeeting(proposal: MeetingProposal, proposalKey: string, identity: EventIdentity, now: Date, defaultDurationMinutes: number): SchedulingSeed {
  const words = proposal.rawTimeLanguage.trim();
  return {
    plan: planMeeting(proposal, now, defaultDurationMinutes),
    reason: /[\p{L}\p{N}]/u.test(words) ? `From the suggested meeting: “${words}”.` : "From the suggested meeting.",
    source: { kind: "suggestion", proposalKey },
    meeting: { identity, proposalKey },
  };
}

/** What Find Times read from the conversation and the draft. */
export function seedFromTimeSearch(search: TimeSearch, readFrom: string | null, now: Date, defaultDurationMinutes: number): SchedulingSeed {
  return { plan: planTimeSearch(search, now, defaultDurationMinutes), reason: search.reason, source: { kind: "findTimes" }, readFrom };
}

/** The days and hours a Thread Chat answer asked to search. */
export function seedFromChat(availability: ChatAvailability, entryId: string, now: Date, defaultDurationMinutes: number): SchedulingSeed {
  return { plan: planChatAvailability(availability, now, defaultDurationMinutes), reason: "From your question in Chat.", source: { kind: "chat", entryId } };
}

/** Times an email offered, checked one by one; a shared stated length is kept. */
export function seedFromOfferedTimes(offered: OfferedTimes, defaultDurationMinutes: number, readFrom: string | null = null): SchedulingSeed {
  const duration = offered.times[0]?.durationMinutes;
  const stated = duration && offered.times.every((time) => time.durationMinutes === duration) ? duration : null;
  return {
    plan: { ...(offered.meetingType ? { meetingType: offered.meetingType } : {}), query: null, proposedTimes: offered.times, durationMinutes: stated ?? defaultDurationMinutes, ...defaultLength(stated), timeZoneAssumed: false },
    reason: "Times offered in this conversation.",
    source: { kind: "offered", sourceMessageId: offered.sourceMessageId },
    readFrom,
  };
}

/** Other times for an invitation, as long as the invitation's own event. */
export function seedFromInvitation(durationMinutes: number | null, now: Date, defaultDurationMinutes: number): SchedulingSeed {
  return {
    plan: { query: lookaheadRange(now), durationMinutes: clampMeetingMinutes(durationMinutes, defaultDurationMinutes), ...defaultLength(durationMinutes), timeZoneAssumed: false },
    reason: null,
    source: { kind: "invitation" },
  };
}

/** The coming week in the user's usual hours, with why it is shown instead of a reading, if it is. */
export function seedComingWeek(now: Date, defaultDurationMinutes: number, fallback: string | null = null, readFrom: string | null = null): SchedulingSeed {
  return {
    plan: { query: lookaheadRange(now), durationMinutes: defaultDurationMinutes, durationIsDefault: true, timeZoneAssumed: false },
    reason: null,
    fallback,
    source: { kind: "comingWeek" },
    readFrom,
  };
}

// Flexible Windows or Specific Times: the user's last choice, everywhere.

export type OfferFormat = "windows" | "times";

/** A device-only UI preference, like remembered collapse states; never synced or exported. */
export const OFFER_FORMAT_KEY = "threestrands.ui.findTimesOfferFormat";

const formatListeners = new Set<() => void>();

/** Flexible Windows unless the user last chose Specific Times; unreadable storage reads as windows. */
export function readOfferFormat(): OfferFormat {
  return readLocalStorage<OfferFormat>(OFFER_FORMAT_KEY, (raw) => (raw === "times" ? "times" : "windows"), "windows");
}

export function saveOfferFormat(format: OfferFormat): void {
  writeLocalStorage(OFFER_FORMAT_KEY, format);
  for (const listener of formatListeners) listener();
}

function subscribeFormat(listener: () => void): () => void {
  formatListeners.add(listener);
  const unsubscribeStorage = subscribeStorageKey(OFFER_FORMAT_KEY, listener);
  return () => { formatListeners.delete(listener); unsubscribeStorage(); };
}

/** The remembered offer format, followed when any card changes it. */
export function useOfferFormat(): [OfferFormat, (format: OfferFormat) => void] {
  return [useSyncExternalStore(subscribeFormat, readOfferFormat, () => "windows"), saveOfferFormat];
}
