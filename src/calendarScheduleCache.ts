import type { ScheduleEvent, ScheduleResult } from "./domain";

export type ScheduleRequest = { timeMin: string; timeMax: string; timeZone: string };
// Retain complete ranges, including empty weeks, rather than truncating busy weeks.
export const MAX_CACHED_SCHEDULE_RANGES = 12;
const ranges = new Map<string, ScheduleResult>();
const lastAttempt = new Map<string, number>();
const pending = new Map<string, Promise<ScheduleResult>>();
// Ranges kept on screen after a local change but not yet confirmed by a refetch.
const stale = new Set<string>();
const listeners = new Set<() => void>();
let generation = 0;

export const scheduleCacheGeneration = () => generation;
export function subscribeScheduleCache(listener: () => void) {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

export function clearScheduleCache() {
  generation += 1;
  ranges.clear();
  pending.clear();
  lastAttempt.clear();
  stale.clear();
  listeners.forEach((listener) => listener());
}

/**
 * Refetch every range after a change made from this app (an RSVP, edit, or new event)
 * while keeping cached events visible, so the grid does not blank out. Account or
 * calendar selection changes must use clearScheduleCache so other events never linger.
 */
export function revalidateScheduleCache(updated?: ScheduleEvent) {
  revalidate((events, key) => {
    if (!updated) return events;
    const replace = (event: ScheduleEvent) => sameScheduleEvent(event, updated);
    if (updated.allDay) {
      return events.some(replace) ? events.map((event) => replace(event) ? updated : event) : events;
    }
    const [timeMin, timeMax] = JSON.parse(key) as [string, string, string];
    const updatedStart = Date.parse(updated.start);
    const updatedEnd = Date.parse(updated.end);
    const rangeStart = Date.parse(timeMin);
    const rangeEnd = Date.parse(timeMax);
    const overlaps = Number.isFinite(updatedStart) && Number.isFinite(updatedEnd)
      && Number.isFinite(rangeStart) && Number.isFinite(rangeEnd)
      && updatedStart < rangeEnd && updatedEnd > rangeStart;
    const existed = events.some(replace);
    if (!existed && !overlaps) return events;
    if (existed && overlaps) {
      return events.map((event) => replace(event) ? updated : event);
    }
    if (existed && !overlaps) {
      return events.filter((event) => !replace(event));
    }
    return [...events, updated].sort((left, right) => left.start.localeCompare(right.start));
  });
}

/** Like revalidateScheduleCache, but drops an event deleted from this app right away. */
export function removeFromScheduleCache(removed: ScheduleEvent) {
  revalidate((events) => events.some((event) => sameScheduleEvent(event, removed))
    ? events.filter((event) => !sameScheduleEvent(event, removed))
    : events);
}

/** Drops every cached occurrence of the series deleted from this app right away. */
export function removeSeriesFromScheduleCache(removed: ScheduleEvent) {
  if (!removed.seriesId) return;
  revalidate((events) => {
    const inSeries = (event: ScheduleEvent) => event.seriesId === removed.seriesId && event.accountId === removed.accountId;
    return events.some(inSeries) ? events.filter((event) => !inSeries(event)) : events;
  });
}

function startsAtOrAfter(candidate: ScheduleEvent, anchor: ScheduleEvent): boolean {
  if (candidate.allDay && anchor.allDay) return candidate.start >= anchor.start;
  const candidateTime = Date.parse(candidate.start);
  const anchorTime = Date.parse(anchor.start);
  if (Number.isFinite(candidateTime) && Number.isFinite(anchorTime)) return candidateTime >= anchorTime;
  return candidate.start >= anchor.start;
}

/** Drops the chosen occurrence and every later cached occurrence of the series right away. */
export function removeFollowingFromScheduleCache(removed: ScheduleEvent) {
  if (!removed.seriesId) return;
  revalidate((events) => {
    const drop = (event: ScheduleEvent) =>
      event.seriesId === removed.seriesId
      && event.accountId === removed.accountId
      && (sameScheduleEvent(event, removed) || startsAtOrAfter(event, removed));
    return events.some(drop) ? events.filter((event) => !drop(event)) : events;
  });
}

const sameScheduleEvent = (left: ScheduleEvent, right: ScheduleEvent) =>
  left.id === right.id && left.accountId === right.accountId;

function revalidate(change: (events: ScheduleEvent[], key: string) => ScheduleEvent[]) {
  generation += 1;
  pending.clear();
  lastAttempt.clear();
  for (const [key, result] of ranges) {
    stale.add(key);
    const events = change(result.events, key);
    if (events !== result.events) ranges.set(key, { ...result, events });
  }
  listeners.forEach((listener) => listener());
}

const keyFor = ({ timeMin, timeMax, timeZone }: ScheduleRequest) => JSON.stringify([timeMin, timeMax, timeZone]);

export function readScheduleCache(request: ScheduleRequest): ScheduleResult | undefined {
  const key = keyFor(request);
  const result = ranges.get(key);
  if (result) {
    ranges.delete(key);
    ranges.set(key, result);
  }
  return result;
}

export const isScheduleRangeFresh = (request: ScheduleRequest) =>
  ranges.has(keyFor(request)) && !stale.has(keyFor(request));

export function refreshScheduleCache(
  request: ScheduleRequest,
  load: () => Promise<ScheduleResult>,
  cooldownMs = 0,
): Promise<ScheduleResult> {
  const key = keyFor(request);
  const existing = pending.get(key);
  if (existing) return existing;
  const cached = ranges.get(key);
  // Automatic checks share recent requests across views; explicit reloads bypass the cooldown.
  if (cached && Date.now() - (lastAttempt.get(key) ?? -Infinity) < cooldownMs) return Promise.resolve(cached);
  const startedAt = Date.now();
  if (cached) lastAttempt.set(key, startedAt);
  const startedGeneration = generation;
  const promise = load().then((result) => {
    // Partial failures must not replace a complete cached schedule.
    if (generation === startedGeneration && result.errors.length === 0) {
      ranges.delete(key);
      ranges.set(key, result);
      lastAttempt.set(key, startedAt);
      stale.delete(key);
      while (ranges.size > MAX_CACHED_SCHEDULE_RANGES) {
        const oldest = ranges.keys().next().value!;
        ranges.delete(oldest);
        stale.delete(oldest);
        lastAttempt.delete(oldest);
      }
    }
    return result;
  }).finally(() => {
    if (pending.get(key) === promise) pending.delete(key);
  });
  pending.set(key, promise);
  return promise;
}
