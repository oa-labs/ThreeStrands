import { formatCompactDate } from "./dateFormatting";
import type { ScheduleEvent } from "./domain";

/** Pixel height of one hour row in every time-grid calendar surface. */
export const HOUR_HEIGHT = 64;
export const HOURS = Array.from({ length: 24 }, (_, hour) => hour);

export function startOfLocalDay(date: Date): Date {
  return new Date(date.getFullYear(), date.getMonth(), date.getDate());
}

export function addDays(date: Date, offset: number): Date {
  const next = new Date(date);
  next.setDate(next.getDate() + offset);
  return next;
}

export function isSameDay(left: Date, right: Date): boolean {
  return left.getFullYear() === right.getFullYear()
    && left.getMonth() === right.getMonth()
    && left.getDate() === right.getDate();
}

/** Sunday-anchored start of the week containing `date`. */
export function startOfWeek(date: Date): Date {
  const start = startOfLocalDay(date);
  return addDays(start, -start.getDay());
}

/** The instant local midnight begins a `YYYY-MM-DD` day, as an ISO string. */
export function localDayStart(day: string, days = 0): string {
  const [year = 0, month = 1, date = 1] = day.split("-").map(Number);
  return new Date(year, month - 1, date + days).toISOString();
}

/** A local date as `YYYY-MM-DD`. */
export function localDay(date: Date): string {
  const pad = (value: number) => String(value).padStart(2, "0");
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
}

export function dateInputValue(date: Date): string {
  const local = new Date(date.getTime() - date.getTimezoneOffset() * 60_000);
  return local.toISOString().slice(0, 10);
}

/** A stored instant as a `datetime-local` value in local time, or its first 16 characters when it does not parse. */
export function dateTimeInputValue(value: string | null | undefined): string {
  if (!value) return "";
  const parsed = new Date(value);
  if (Number.isNaN(parsed.getTime())) return value.slice(0, 16);
  return new Date(parsed.getTime() - parsed.getTimezoneOffset() * 60_000).toISOString().slice(0, 16);
}

export function timeZoneLabel(date: Date): string {
  const part = new Intl.DateTimeFormat(undefined, {
    timeZoneName: "short",
    hour: "numeric",
  })
    .formatToParts(date)
    .find((candidate) => candidate.type === "timeZoneName");
  return part?.value ?? "UTC";
}

export function hourLabel(hour: number): string {
  if (hour === 0) return "12 am";
  if (hour === 12) return "12 pm";
  return `${hour > 12 ? hour - 12 : hour} ${hour >= 12 ? "pm" : "am"}`;
}

export function isValidTimeZone(value: string): boolean {
  try {
    new Intl.DateTimeFormat("en-US", { timeZone: value }).format();
    return true;
  } catch {
    return false;
  }
}

export function listSupportedTimeZones(): string[] {
  try {
    return Intl.supportedValuesOf("timeZone");
  } catch {
    return ["UTC"];
  }
}

/** Zones most people pick from, listed before the full set in timezone menus. */
export const COMMON_TIME_ZONES = [
  "America/New_York", "America/Chicago", "America/Denver", "America/Phoenix", "America/Los_Angeles",
  "America/Anchorage", "Pacific/Honolulu", "Europe/London", "Europe/Paris", "Asia/Kolkata", "Asia/Tokyo", "Australia/Sydney", "UTC",
];

/**
 * Minutes east of UTC in an offset-only name such as "GMT-03:00", "GMT+5:30",
 * or a bare "GMT", however the engine spells it, or null for a named zone.
 */
function offsetMinutes(name: string): number | null {
  const normalized = name.trim().replaceAll("−", "-").replaceAll(/\s+/g, "");
  if (/^(GMT|UTC)$/i.test(normalized)) return 0;
  const match = /^(?:GMT|UTC|)([+-])(\d{1,2})(?::(\d{2}))?$/i.exec(normalized);
  if (!match) return null;
  const minutes = Number(match[2]) * 60 + Number(match[3] ?? 0);
  return match[1] === "-" ? -minutes : minutes;
}

/** A short offset such as "GMT+0" or "GMT+5:30", with no leading zero hour. */
function shortOffsetLabel(minutes: number): string {
  const sign = minutes < 0 ? "-" : "+";
  const absolute = Math.abs(minutes);
  const rest = absolute % 60;
  return `GMT${sign}${Math.trunc(absolute / 60)}${rest ? `:${String(rest).padStart(2, "0")}` : ""}`;
}

/**
 * A name people recognize, such as "Eastern Time (ET)", instead of the IANA
 * identifier. The generic name stays right across daylight saving changes.
 * When an engine's generic name is only an offset, such as "GMT+00:00", the
 * label names the place instead: "Reykjavik (GMT+0)".
 */
export function friendlyZoneName(timeZone: string, at = new Date()): string {
  if (timeZone === "UTC" || timeZone === "Etc/UTC") return "Coordinated Universal Time (UTC)";
  const part = (style: "longGeneric" | "shortGeneric" | "shortOffset" | "longOffset") => {
    try {
      return new Intl.DateTimeFormat("en-US", { timeZone, timeZoneName: style }).formatToParts(at)
        .find((item) => item.type === "timeZoneName")?.value ?? null;
    } catch { return null; }
  };
  const long = part("longGeneric");
  if (!long) return timeZone;
  const longOffset = offsetMinutes(long);
  if (longOffset !== null) {
    const offset = offsetMinutes(part("shortOffset") ?? "")
      ?? offsetMinutes(part("longOffset") ?? "")
      ?? longOffset;
    const label = shortOffsetLabel(offset);
    const city = timeZoneCity(timeZone);
    // Etc/GMT+5-style identifiers name an offset, not a place to show.
    return offsetMinutes(city) !== null ? label : `${city} (${label})`;
  }
  const short = part("shortGeneric");
  // Offsets such as "GMT+1" add nothing a reader recognizes.
  return short && short !== long && !/^(GMT|UTC)[+-]/.test(short) ? `${long} (${short})` : long;
}

/** The city in an IANA identifier, such as "New York" for America/New_York. */
function timeZoneCity(timeZone: string): string {
  return timeZone.split("/").pop()!.replaceAll("_", " ");
}

/**
 * Timezone menu entries: common zones by their familiar names first, then
 * every zone by city, so zones sharing a name stay distinguishable.
 */
export function timeZoneChoices(current: string): { common: { value: string; label: string }[]; all: { value: string; label: string }[] } {
  const supported = new Set(listSupportedTimeZones());
  const common = COMMON_TIME_ZONES.filter((zone) => zone === "UTC" || supported.has(zone));
  const all = [...new Set([...supported, current])].filter((zone) => !common.includes(zone));
  return {
    common: common.map((value) => ({ value, label: friendlyZoneName(value) })),
    all: all.map((value) => {
      const city = timeZoneCity(value);
      const friendly = friendlyZoneName(value);
      // A place-named label such as "Reykjavik (GMT+0)" already names the city.
      const label = friendly === city || friendly.startsWith(`${city} (`) ? friendly : `${city} — ${friendly}`;
      return { value, label };
    }).sort((left, right) => left.label.localeCompare(right.label)),
  };
}

/**
 * Carries the entered date across a date/date-time input switch instead of
 * discarding it: a `date` value truncates to its first 10 characters, and a
 * bare date gains a default time when switching to `datetime`.
 */
export function convertDueInputValue(value: string, toKind: "date" | "datetime"): string {
  if (!value) return "";
  if (toKind === "date") return value.slice(0, 10);
  return value.length > 10 ? value : `${value}T09:00`;
}

export function formatEventTime(event: ScheduleEvent): string {
  if (event.allDay) return "All day";
  const formatter = new Intl.DateTimeFormat(undefined, {
    hour: "numeric",
    minute: "2-digit",
  });
  const start = formatter.formatToParts(new Date(event.start))
    .filter((part) => part.type !== "dayPeriod")
    .map((part) => part.value)
    .join("")
    .trim();
  const end = formatter.formatToParts(new Date(event.end))
    .map((part) => part.type === "dayPeriod" ? part.value.toLocaleLowerCase() : part.value)
    .join("");
  return `${start}–${end}`;
}

export function eventDate(event: ScheduleEvent): Date {
  if (!event.allDay) return new Date(event.start);
  const [year = 0, month = 1, day = 1] = event.start.split("-").map(Number);
  return new Date(year, month - 1, day);
}

/** A compact elapsed time, such as "45 min", "1 hr 30 min", or "2 days 3 hr". Minutes drop out once days are shown. */
export function formatEventDuration(durationMs: number): string {
  const totalMinutes = Number.isFinite(durationMs) ? Math.max(0, Math.round(durationMs / 60_000)) : 0;
  if (totalMinutes < 60) return `${totalMinutes} min`;
  if (totalMinutes < 24 * 60) {
    const hours = Math.floor(totalMinutes / 60);
    const minutes = totalMinutes % 60;
    return minutes ? `${hours} hr ${minutes} min` : `${hours} hr`;
  }
  const totalHours = Math.floor(totalMinutes / 60);
  const days = Math.floor(totalHours / 24);
  const hours = totalHours % 24;
  const dayLabel = days === 1 ? "1 day" : `${days} days`;
  return hours ? `${dayLabel} ${hours} hr` : dayLabel;
}

export function formatEventDate(event: ScheduleEvent): string {
  return new Intl.DateTimeFormat(undefined, {
    weekday: "short",
    month: "short",
    day: "numeric",
  }).format(eventDate(event));
}

/**
 * A short date for an upcoming event, so its title keeps the room in a narrow
 * list: "Today", "Tomorrow", the weekday within the coming week ("Fri"), then
 * "Oct 21", with the year only when it is not this year's.
 */
export function formatUpcomingDate(event: ScheduleEvent, now = new Date()): string {
  const date = eventDate(event);
  const days = Math.round((startOfLocalDay(date).getTime() - startOfLocalDay(now).getTime()) / 86_400_000);
  if (days <= 0) return "Today";
  if (days === 1) return "Tomorrow";
  if (days < 7) return new Intl.DateTimeFormat(undefined, { weekday: "short" }).format(date);
  return formatCompactDate(date, now);
}

export function safeWebUrl(value: string | null | undefined): string | null {
  if (!value) return null;
  try {
    const url = new URL(value);
    return url.protocol === "https:" || url.protocol === "http:" ? url.href : null;
  } catch {
    return null;
  }
}

/**
 * Minute offsets of an event clamped to the given local day, so a multi-day
 * or overnight event still renders as a bounded block inside one column.
 */
export function eventDayBounds(event: ScheduleEvent, day: Date): { start: number; end: number } {
  const dayStart = startOfLocalDay(day);
  const dayEnd = addDays(dayStart, 1);
  const start = new Date(event.start);
  const end = new Date(event.end);
  const clamp = (value: Date) => value <= dayStart
    ? 0
    : value >= dayEnd
      ? 24 * 60
      : value.getHours() * 60 + value.getMinutes();
  return { start: clamp(start), end: clamp(end) };
}

/** Whether two half-open ranges share an instant; touching endpoints do not overlap. */
export function rangesOverlap(
  left: { start: string | Date; end: string | Date },
  right: { start: string | Date; end: string | Date },
): boolean {
  const time = (value: string | Date) => value instanceof Date ? value.getTime() : Date.parse(value);
  return time(left.start) < time(right.end) && time(left.end) > time(right.start);
}

export function occursOnDay(event: ScheduleEvent, day: Date): boolean {
  if (event.allDay) {
    const date = dateInputValue(day);
    return event.start <= date && date < event.end;
  }
  const dayStart = startOfLocalDay(day);
  const dayEnd = addDays(dayStart, 1);
  return new Date(event.start) < dayEnd && new Date(event.end) > dayStart;
}

export type LaidOutEvent = {
  event: ScheduleEvent;
  lane: number;
  lanes: number;
  span: number;
  /** 0 for the base layer; an event that starts well inside another's span is drawn on top, one layer up. */
  layer: number;
};

/** Events starting within this many minutes of each other sit side by side. */
export const SIDE_BY_SIDE_START_MINUTES = 30;
/** How far each stacking layer is inset from the left, as a fraction of the column. */
export const STACK_INSET = 0.14;
/** The deepest stacking layer; further events share it side by side. */
export const MAX_STACK_LAYER = 3;

/** The left edge and width of a laid-out event, as fractions of its day column. */
export function eventColumnBox({ lane, lanes, span, layer }: Pick<LaidOutEvent, "lane" | "lanes" | "span" | "layer">): { left: number; width: number } {
  const inset = layer * STACK_INSET;
  const room = 1 - inset;
  return { left: inset + (lane / lanes) * room, width: (span / lanes) * room };
}

/**
 * Placement for events that overlap in time. Events whose starts are within
 * `SIDE_BY_SIDE_START_MINUTES` of an overlapping event's start sit beside it
 * in lanes (and fill free lanes to their right). An event that starts later
 * inside another's span, with no lane free for it, does not narrow the earlier
 * one: it is drawn on top in the next layer, inset from the left. Lane counts
 * are per layer, so each layer's columns line up among themselves.
 */
export function layOutDayEvents(events: ScheduleEvent[], day: Date): LaidOutEvent[] {
  const ordered = [...events].sort((left, right) => {
    const leftBounds = eventDayBounds(left, day);
    const rightBounds = eventDayBounds(right, day);
    return leftBounds.start - rightBounds.start || rightBounds.end - leftBounds.end;
  });
  type Item = { entry: LaidOutEvent; start: number; end: number };
  const items: Item[] = [];
  /** Per layer: lanes used by its current cluster of mutual overlap. */
  const lanesInUse: number[] = [];

  for (const event of ordered) {
    const bounds = eventDayBounds(event, day);
    const end = Math.max(bounds.end, bounds.start + 15);
    const active = items.filter((item) => item.end > bounds.start);
    const takenIn = (layer: number) => new Set(active.filter((item) => item.entry.layer === layer).map((item) => item.entry.lane));
    let layer = 0;
    if (active.length > 0) {
      const activeLayers = [...new Set(active.map((item) => item.entry.layer))].sort((a, b) => b - a);
      const near = activeLayers.find((candidate) => active.some((item) => item.entry.layer === candidate
        && bounds.start - item.start <= SIDE_BY_SIDE_START_MINUTES));
      const roomy = activeLayers.find((candidate) => {
        const taken = takenIn(candidate);
        return Array.from({ length: lanesInUse[candidate] ?? 0 }, (_, lane) => lane).some((lane) => !taken.has(lane));
      });
      layer = near ?? roomy ?? Math.min((activeLayers[0] ?? 0) + 1, MAX_STACK_LAYER);
    }
    const taken = takenIn(layer);
    let lane = 0;
    while (taken.has(lane)) lane += 1;
    const clusterOpen = active.some((item) => item.entry.layer === layer);
    lanesInUse[layer] = Math.max(clusterOpen ? lanesInUse[layer] ?? 0 : 0, lane + 1);
    items.push({ entry: { event, lane, lanes: lane + 1, span: 1, layer }, start: bounds.start, end });
  }

  // Close each layer's clusters: every event in one shares its lane count, and
  // spans into lanes to its right that nothing overlapping it occupies.
  const layers = new Set(items.map((item) => item.entry.layer));
  for (const layer of layers) {
    let cluster: Item[] = [];
    let clusterEnd = -1;
    const close = () => {
      const lanes = cluster.reduce((max, item) => Math.max(max, item.entry.lane + 1), 0);
      for (const item of cluster) {
        item.entry.lanes = lanes;
        for (let lane = item.entry.lane + 1; lane < lanes; lane += 1) {
          const occupied = cluster.some((other) => other.entry.lane === lane && other.start < item.end && other.end > item.start);
          if (occupied) break;
          item.entry.span += 1;
        }
      }
      cluster = [];
      clusterEnd = -1;
    };
    for (const item of items) {
      if (item.entry.layer !== layer) continue;
      if (cluster.length > 0 && item.start >= clusterEnd) close();
      cluster.push(item);
      clusterEnd = Math.max(clusterEnd, item.end);
    }
    close();
  }
  return items.map((item) => item.entry);
}
