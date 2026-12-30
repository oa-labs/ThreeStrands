import type { AvailabilityCandidate, MeetingType } from "./domain";

/** Milliseconds of a strict `YYYY-MM-DD` calendar day, or null when it is not one. */
function calendarDayMs(date: string): number | null {
  const match = /^(\d{4})-(\d{2})-(\d{2})$/.exec(date);
  if (!match) return null;
  const ms = Date.UTC(Number(match[1]), Number(match[2]) - 1, Number(match[3]));
  const parsed = new Date(ms);
  return parsed.getUTCFullYear() === Number(match[1]) && parsed.getUTCMonth() === Number(match[2]) - 1 && parsed.getUTCDate() === Number(match[3]) ? ms : null;
}

/**
 * A calendar day as words ("Saturday, January 9"), read in UTC so the date
 * itself never shifts with the reader's timezone. Unparseable input is
 * returned as-is rather than thrown on.
 */
function formatCalendarDate(date: string, withYear: boolean): string {
  const ms = calendarDayMs(date);
  if (ms === null) return date;
  return new Intl.DateTimeFormat(undefined, {
    weekday: "long", month: "long", day: "numeric", ...(withYear ? { year: "numeric" as const } : {}), timeZone: "UTC",
  }).format(new Date(ms));
}

function formatInstantRange(start: Date, end: Date, timeZone: string): string {
  const timeFormatter = new Intl.DateTimeFormat(undefined, { hour: "numeric", minute: "2-digit", timeZone });
  // en-US carries the widely recognized North American abbreviations; zones
  // without one fall back to a GMT offset such as "GMT+2".
  const zoneFormatter = new Intl.DateTimeFormat("en-US", { timeZone, timeZoneName: "short" });
  const zoneName = (value: Date) => zoneFormatter.formatToParts(value).find((part) => part.type === "timeZoneName")?.value ?? timeZone;
  const startZone = zoneName(start);
  const endZone = zoneName(end);
  const startTime = timeFormatter.format(start);
  const endTime = timeFormatter.format(end);
  return startZone === endZone ? `${startTime}–${endTime} ${endZone}` : `${startTime} ${startZone}–${endTime} ${endZone}`;
}

function formatWindowText(candidates: AvailabilityCandidate[], timeZone: string): string {
  const date = new Intl.DateTimeFormat(undefined, { weekday: "long", month: "long", day: "numeric", timeZone });
  const clock = new Intl.DateTimeFormat(undefined, { hour: "numeric", minute: "2-digit", timeZone });
  const zeroMinute = new Intl.NumberFormat(undefined, { minimumIntegerDigits: 2 }).format(0);
  const zone = new Intl.DateTimeFormat("en-US", { timeZone, timeZoneName: "short" });
  const shortTime = (instant: Date) => {
    const parts = clock.formatToParts(instant);
    const hour = parts.find((part) => part.type === "hour")?.value;
    const minute = parts.find((part) => part.type === "minute")?.value;
    const period = parts.find((part) => part.type === "dayPeriod")?.value.toLocaleLowerCase() ?? "";
    return `${hour}${minute && (!period || minute !== zeroMinute) ? `:${minute}` : ""}${period}`;
  };
  const zoneAt = (instant: Date) => zone.formatToParts(instant).find((part) => part.type === "timeZoneName")?.value ?? timeZone;
  const days = new Set<string>();
  const lines = candidates.map((candidate) => {
    const start = new Date(candidate.start);
    const end = new Date(candidate.end);
    const day = date.format(start);
    days.add(day);
    const startZone = zoneAt(start);
    const endZone = zoneAt(end);
    const crossesClockChange = startZone !== endZone;
    const from = crossesClockChange ? `${shortTime(start)} ${startZone}` : shortTime(start);
    const to = candidate.window === "zoned" || crossesClockChange ? `${shortTime(end)} ${endZone}` : shortTime(end);
    // A window only as long as the meeting is one time, not a choice within it.
    const flexible = !candidate.meetingMinutes || end.getTime() - start.getTime() > candidate.meetingMinutes * 60_000;
    return `- ${day} · ${flexible ? "anytime from " : ""}${from} to ${to}`;
  });
  const heading = days.size === 1 ? "Here’s a day that works for me:" : "Here are a few days that work for me:";
  return `${heading}\n\n${lines.join("\n")}`;
}

/**
 * Builds the availability portion of a reply without involving an AI
 * provider. The ISO instants remain the source of truth; display formatting
 * is always performed in the user's selected IANA timezone, labeled with the
 * familiar abbreviation in effect at each slot (EDT, PST) rather than the
 * IANA identifier.
 */
export function formatAvailabilityText(
  candidates: AvailabilityCandidate[],
  timeZone: string,
): string {
  if (candidates.length > 0 && candidates.every((candidate) => candidate.window)) return formatWindowText(candidates, timeZone);
  const dateFormatter = new Intl.DateTimeFormat(undefined, {
    weekday: "long",
    month: "long",
    day: "numeric",
    year: "numeric",
    timeZone,
  });
  const exactBullet = (candidate: AvailabilityCandidate) => {
    const start = new Date(candidate.start);
    const end = new Date(candidate.end);
    return `- ${dateFormatter.format(start)} · ${formatInstantRange(start, end, timeZone)}`;
  };
  if (!candidates.some((candidate) => candidate.day)) {
    return `Here are some times that work for me:\n\n${candidates.map(exactBullet).join("\n")}`;
  }
  // Offered days: openings of one day share a bullet, in first-seen order,
  // interleaved with any exact times as given.
  type DayEntry = { date: string; whole: boolean; meetingType: MeetingType | null; openings: { start: string; end: string }[] };
  const entries: ({ kind: "day"; day: DayEntry } | { kind: "exact"; candidate: AvailabilityCandidate })[] = [];
  const byDate = new Map<string, DayEntry>();
  for (const candidate of candidates) {
    if (!candidate.day) {
      entries.push({ kind: "exact", candidate });
      continue;
    }
    let day = byDate.get(candidate.day.date);
    if (!day) {
      day = { date: candidate.day.date, whole: candidate.day.whole, meetingType: candidate.day.meetingType, openings: [] };
      byDate.set(day.date, day);
      entries.push({ kind: "day", day });
    }
    day.openings.push({ start: candidate.start, end: candidate.end });
  }
  const bullets = entries.map((entry) => {
    if (entry.kind === "exact") return exactBullet(entry.candidate);
    const label = formatCalendarDate(entry.day.date, false);
    if (entry.day.whole) return `- ${label}`;
    const ranges = entry.day.openings.map((opening) => formatInstantRange(new Date(opening.start), new Date(opening.end), timeZone)).join(", ");
    return `- ${label} · ${ranges}`;
  });
  const firstDay = entries.find((entry) => entry.kind === "day");
  const meetingType = firstDay?.kind === "day" ? firstDay.day.meetingType : null;
  const forType = meetingType ? ` for ${meetingType}` : "";
  if (entries.some((entry) => entry.kind === "exact")) {
    return `Here are some times that work for me:\n\n${bullets.join("\n")}`;
  }
  if (entries.length === 1 && firstDay?.kind === "day" && firstDay.day.whole) {
    return `${formatCalendarDate(firstDay.day.date, false)} works for me${forType}.`;
  }
  const heading = entries.length === 1 ? `This day works for me${forType}:` : `These days work for me${forType}:`;
  return `${heading}\n\n${bullets.join("\n")}`;
}

/** Confirms one proposed time in a reply, formatted like the availability list. */
export function formatConfirmationText(slot: Pick<AvailabilityCandidate, "start" | "end">, timeZone: string): string {
  const [line = ""] = formatAvailabilityText([{ ...slot, status: "verified" }], timeZone).split("\n").slice(-1);
  return `That time works for me: ${line.replace(/^- /, "")}.`;
}

/**
 * Confirms the event that was actually saved, which may differ from the time
 * first proposed when the user edited it in the event dialog. All-day and
 * time-unspecified events carry a bare date; they confirm the date only.
 */
export function formatSavedConfirmationText(event: { start: string; end: string; allDay?: boolean }, timeZone: string): string {
  const timed = !event.allDay && event.start.includes("T") && event.end.includes("T")
    && Number.isFinite(Date.parse(event.start)) && Number.isFinite(Date.parse(event.end));
  if (timed) return formatConfirmationText({ start: event.start, end: event.end }, timeZone);
  const first = event.start.slice(0, 10);
  const label = formatCalendarDate(first, true);
  const endMs = calendarDayMs(event.end.slice(0, 10));
  const firstMs = calendarDayMs(first);
  if (endMs !== null && firstMs !== null && endMs > firstMs + 86_400_000) {
    const lastDay = new Date(endMs - 86_400_000).toISOString().slice(0, 10);
    return `That time works for me: ${label} – ${formatCalendarDate(lastDay, true)}.`;
  }
  return `That time works for me: ${label}.`;
}
