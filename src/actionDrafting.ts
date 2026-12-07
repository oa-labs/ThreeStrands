import type { AvailabilityCandidate } from "./domain";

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
  const timeFormatter = new Intl.DateTimeFormat(undefined, {
    hour: "numeric",
    minute: "2-digit",
    timeZone,
  });
  // en-US carries the widely recognized North American abbreviations; zones
  // without one fall back to a GMT offset such as "GMT+2".
  const zoneFormatter = new Intl.DateTimeFormat("en-US", { timeZone, timeZoneName: "short" });
  const zoneName = (date: Date) =>
    zoneFormatter.formatToParts(date).find((part) => part.type === "timeZoneName")?.value ?? timeZone;
  const format = (value: string) => new Date(value);
  const lines = candidates.map((candidate) => {
    const start = format(candidate.start);
    const end = format(candidate.end);
    const startZone = zoneName(start);
    const endZone = zoneName(end);
    const startTime = timeFormatter.format(start);
    const endTime = timeFormatter.format(end);
    const range = startZone === endZone
      ? `${startTime}–${endTime} ${endZone}`
      : `${startTime} ${startZone}–${endTime} ${endZone}`;
    return `- ${dateFormatter.format(start)} · ${range}`;
  });
  return `Here are some times that work for me:\n\n${lines.join("\n")}`;
}

/** Confirms one proposed time in a reply, formatted like the availability list. */
export function formatConfirmationText(slot: Pick<AvailabilityCandidate, "start" | "end">, timeZone: string): string {
  const [line] = formatAvailabilityText([{ ...slot, status: "verified" }], timeZone).split("\n").slice(-1);
  return `That time works for me: ${line.replace(/^- /, "")}.`;
}
