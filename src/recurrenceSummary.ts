// A read-only sentence for a calendar series' repeat rule, such as
// "Repeats monthly on the third Monday". The rule comes from the provider,
// so anything this cannot describe exactly yields null instead of a guess.

const WEEKDAYS = [["MO", "Monday"], ["TU", "Tuesday"], ["WE", "Wednesday"], ["TH", "Thursday"], ["FR", "Friday"], ["SA", "Saturday"], ["SU", "Sunday"]] as const;
type WeekdayCode = (typeof WEEKDAYS)[number][0];
const WORKWEEK: readonly WeekdayCode[] = ["MO", "TU", "WE", "TH", "FR"];
const ORDINALS: Record<string, string> = { "1": "first", "2": "second", "3": "third", "4": "fourth", "5": "fifth", "-1": "last" };
const UNITS = { DAILY: ["daily", "day"], WEEKLY: ["weekly", "week"], MONTHLY: ["monthly", "month"], YEARLY: ["annually", "year"] } as const;
type Frequency = keyof typeof UNITS;
const KNOWN_PARTS = new Set(["FREQ", "INTERVAL", "COUNT", "UNTIL", "BYDAY", "BYMONTHDAY", "BYMONTH", "WKST"]);
const MAX_INTERVAL = 999;
const MAX_COUNT = 9999;

export function recurrenceSummary(lines: readonly string[], start: Date, timeZone: string): string | null {
  try {
    return describe(lines, start, timeZone);
  } catch {
    // An unknown time zone makes Intl throw; the caller shows a plain "Repeats".
    return null;
  }
}

function describe(lines: readonly string[], start: Date, timeZone: string): string | null {
  if (Number.isNaN(start.getTime())) return null;
  const rules = lines.map((line) => line.trim()).filter((line) => /^RRULE:/i.test(line));
  // Extra rules or exception rules change which dates occur; one sentence can't say that.
  if (rules.length !== 1 || lines.some((line) => /^EXRULE[:;]/i.test(line.trim()))) return null;
  const parts = ruleParts(rules[0]!.slice("RRULE:".length));
  if (!parts) return null;

  const frequency = parts.get("FREQ");
  if (!frequency || !(frequency in UNITS)) return null;
  const interval = parts.has("INTERVAL") ? positiveInteger(parts.get("INTERVAL")!, MAX_INTERVAL) : 1;
  if (interval === null) return null;
  const pattern = patternFor(frequency as Frequency, parts, start, timeZone);
  if (pattern === null) return null;
  const end = endFor(parts, timeZone);
  if (end === null) return null;

  const [adverb, unit] = UNITS[frequency as Frequency];
  const cadence = interval === 1 ? adverb : `every ${interval} ${unit}s`;
  return `Repeats ${cadence}${pattern ? ` ${pattern}` : ""}${end}`;
}

/** The rule's KEY=VALUE parts, or null when a key repeats, is malformed, or is one this can't describe. */
function ruleParts(text: string): Map<string, string> | null {
  const parts = new Map<string, string>();
  for (const part of text.split(";")) {
    if (!part) continue;
    const separator = part.indexOf("=");
    if (separator <= 0) return null;
    const key = part.slice(0, separator).toUpperCase();
    const value = part.slice(separator + 1).toUpperCase();
    if (!KNOWN_PARTS.has(key) || !value || parts.has(key)) return null;
    parts.set(key, value);
  }
  return parts;
}

function positiveInteger(value: string, max: number): number | null {
  if (!/^\d{1,4}$/.test(value)) return null;
  const number = Number(value);
  return number >= 1 && number <= max ? number : null;
}

/** The "on …" phrase for the rule, "" when none is needed, or null when it can't be described. */
function patternFor(frequency: Frequency, parts: Map<string, string>, start: Date, timeZone: string): string | null {
  const byDay = parts.get("BYDAY");
  const byMonthDay = parts.get("BYMONTHDAY");
  const byMonth = parts.get("BYMONTH");
  switch (frequency) {
    case "DAILY":
      return byDay || byMonthDay || byMonth ? null : "";
    case "WEEKLY": {
      if (byMonthDay || byMonth) return null;
      const days = byDay ? weekdays(byDay) : [weekdayIn(start, timeZone)];
      if (!days) return null;
      if (days.length === WORKWEEK.length && WORKWEEK.every((day) => days.includes(day))) return "on weekdays";
      return `on ${listOf(days.map(weekdayName))}`;
    }
    case "MONTHLY": {
      if (byMonth || (byDay && byMonthDay)) return null;
      if (byDay) {
        const match = /^([+-]?\d)(MO|TU|WE|TH|FR|SA|SU)$/.exec(byDay);
        const ordinal = match ? ORDINALS[match[1]!.replace("+", "")] : undefined;
        return match && ordinal ? `on the ${ordinal} ${weekdayName(match[2] as WeekdayCode)}` : null;
      }
      const day = byMonthDay ? monthDay(byMonthDay) : Number(partsIn(start, timeZone, { day: "numeric" }).day);
      if (day === null) return null;
      return day === -1 ? "on the last day" : `on day ${day}`;
    }
    case "YEARLY": {
      if (byDay) return null;
      if (!byMonth && !byMonthDay) return `on ${new Intl.DateTimeFormat(undefined, { month: "short", day: "numeric", timeZone }).format(start)}`;
      const month = byMonth ? positiveInteger(byMonth, 12) : Number(partsIn(start, timeZone, { month: "numeric" }).month);
      const day = byMonthDay ? monthDay(byMonthDay) : Number(partsIn(start, timeZone, { day: "numeric" }).day);
      if (month === null || day === null || day === -1) return null;
      // A fixed calendar date has no time zone of its own, so format it in UTC.
      const date = new Date(Date.UTC(2000, month - 1, day));
      if (date.getUTCMonth() !== month - 1) return null;
      return `on ${new Intl.DateTimeFormat(undefined, { month: "short", day: "numeric", timeZone: "UTC" }).format(date)}`;
    }
  }
}

function weekdays(value: string): WeekdayCode[] | null {
  const codes = value.split(",");
  if (!codes.every((code): code is WeekdayCode => WEEKDAYS.some(([candidate]) => candidate === code))) return null;
  if (new Set(codes).size !== codes.length) return null;
  return WEEKDAYS.map(([code]) => code).filter((code) => codes.includes(code));
}

function monthDay(value: string): number | null {
  if (value === "-1") return -1;
  return positiveInteger(value, 31);
}

function weekdayIn(date: Date, timeZone: string): WeekdayCode {
  const index = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"].indexOf(new Intl.DateTimeFormat("en-US", { weekday: "short", timeZone }).format(date));
  return WEEKDAYS[Math.max(index, 0)]![0];
}

function weekdayName(code: WeekdayCode): string {
  return WEEKDAYS.find(([candidate]) => candidate === code)![1];
}

function partsIn(date: Date, timeZone: string, options: Intl.DateTimeFormatOptions): Partial<Record<Intl.DateTimeFormatPartTypes, string>> {
  return Object.fromEntries(new Intl.DateTimeFormat("en-US", { ...options, timeZone }).formatToParts(date).map(({ type, value }) => [type, value]));
}

function listOf(items: string[]): string {
  if (items.length <= 2) return items.join(" and ");
  return `${items.slice(0, -1).join(", ")}, and ${items.at(-1)}`;
}

/** The ", 10 times" or " until Jan 5, 2027" ending, "" for a rule without one, or null when it is invalid. */
function endFor(parts: Map<string, string>, timeZone: string): string | null {
  const count = parts.get("COUNT");
  const until = parts.get("UNTIL");
  if (count && until) return null;
  if (count) {
    const times = positiveInteger(count, MAX_COUNT);
    if (times === null) return null;
    return times === 1 ? ", once" : `, ${times} times`;
  }
  if (until) {
    const match = /^(\d{4})(\d{2})(\d{2})(?:T(\d{2})(\d{2})(\d{2})(Z?))?$/.exec(until);
    if (!match) return null;
    const [year, month, day, hour = 0, minute = 0, second = 0] = match.slice(1, 7).filter((part) => part !== undefined).map(Number);
    if (hour > 23 || minute > 59 || second > 59) return null;
    const calendarDate = new Date(Date.UTC(year!, month! - 1, day!));
    if (calendarDate.getUTCFullYear() !== year || calendarDate.getUTCMonth() !== month! - 1 || calendarDate.getUTCDate() !== day) return null;
    // A UTC end time is shown on its date in the event's zone; a date or a
    // floating local time already names its own calendar date.
    const exact = match[7] === "Z";
    const date = exact ? new Date(Date.UTC(year!, month! - 1, day!, hour, minute, second)) : calendarDate;
    return ` until ${new Intl.DateTimeFormat(undefined, { month: "short", day: "numeric", year: "numeric", timeZone: exact ? timeZone : "UTC" }).format(date)}`;
  }
  return "";
}
