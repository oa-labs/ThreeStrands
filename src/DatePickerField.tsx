import { CalendarDays, ChevronLeft, ChevronRight } from "lucide-react";
import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { dateInputValue, startOfLocalDay } from "./calendarTime";
import { MonthGrid, shiftMonth } from "./MonthGrid";
import { ICON_SIZE } from "./iconSizes";
import { useEscapeDismiss } from "./useEscapeDismiss";

/** Parse a local calendar day without UTC conversion or Date's rollover of invalid days. */
export function parseCalendarDate(value: string): Date | null {
  if (!/^\d{4}-\d{2}-\d{2}$/.test(value) || value.startsWith("0000")) return null;
  const date = new Date(`${value}T12:00:00`);
  return Number.isFinite(date.getTime()) && dateInputValue(date) === value ? date : null;
}

/** Show a canonical YYYY-MM-DD value as a readable date, such as "Dec 22, 2026". A non-date value is returned unchanged. */
export function formatCalendarDate(value: string): string {
  const date = parseCalendarDate(value);
  return date
    ? new Intl.DateTimeFormat(undefined, { month: "short", day: "numeric", year: "numeric" }).format(date)
    : value;
}

function foldName(name: string): string {
  return name.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase();
}

const englishMonthNames = [
  "January", "February", "March", "April", "May", "June",
  "July", "August", "September", "October", "November", "December",
];
const englishWeekdayNames = [
  "Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday",
  "Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat",
];

function monthNameMatches(token: string): number | null {
  const folded = foldName(token);
  if (folded.length < 3) return null;
  const matches = new Set<number>();
  englishMonthNames.forEach((name, month) => {
    if (foldName(name).startsWith(folded) || foldName(name.slice(0, 3)).startsWith(folded)) matches.add(month);
  });
  for (let month = 0; month < 12; month += 1) {
    const day = new Date(2026, month, 15);
    for (const style of ["long", "short"] as const) {
      const name = new Intl.DateTimeFormat(undefined, { month: style }).format(day);
      if (foldName(name).startsWith(folded)) matches.add(month);
    }
  }
  return matches.size === 1 ? [...matches][0] ?? null : null;
}

function isWeekdayName(token: string): boolean {
  const folded = foldName(token);
  if (folded.length < 2) return false;
  if (englishWeekdayNames.some((name) => foldName(name).startsWith(folded))) return true;
  for (let offset = 0; offset < 7; offset += 1) {
    const day = new Date(2026, 0, 4 + offset);
    for (const style of ["long", "short", "narrow"] as const) {
      const name = new Intl.DateTimeFormat(undefined, { weekday: style }).format(day);
      if (foldName(name).startsWith(folded)) return true;
    }
  }
  return false;
}

function eventDateCandidate(year: number, month: number, day: number): string | null {
  const value = `${String(year).padStart(4, "0")}-${String(month).padStart(2, "0")}-${String(day).padStart(2, "0")}`;
  return parseCalendarDate(value) ? value : null;
}

function eventYear(token: string | undefined, referenceYear: number): number | null {
  if (token === undefined) return Number.isInteger(referenceYear) ? referenceYear : null;
  if (/^\d{2}$/.test(token)) return 2000 + Number(token);
  return /^\d{4}$/.test(token) ? Number(token) : null;
}

/**
 * Parse a typed date to canonical YYYY-MM-DD, or null. Accepts ISO dates,
 * month-name dates in any order, and numeric dates in the locale's field
 * order; a missing year uses `referenceYear` and a 2-digit year means 20YY.
 */
export function parseEventDate(text: string, referenceYear: number): string | null {
  try {
    if (typeof text !== "string") return null;
    const trimmed = text.trim();
    if (!trimmed || trimmed.length > 100) return null;
    if (/^\d{4}-\d{2}-\d{2}$/.test(trimmed)) return parseCalendarDate(trimmed) ? trimmed : null;

    let rest = trimmed;
    const leading = /^(\p{L}+)[\s,.]+(.+)$/us.exec(rest);
    if (leading) {
      const [, weekday, remainder] = leading;
      if (weekday !== undefined && remainder !== undefined && isWeekdayName(weekday)) rest = remainder.trim();
    }
    if (!rest) return null;

    const numeric = /^(\d{1,2})[/.-](\d{1,2})(?:[/.-](\d{2}|\d{4}))?$/.exec(rest);
    if (numeric) {
      const order: string[] = [];
      for (const part of new Intl.DateTimeFormat(undefined).formatToParts(new Date(2026, 11, 22))) {
        if ((part.type === "day" || part.type === "month" || part.type === "year") && !order.includes(part.type)) {
          order.push(part.type);
        }
      }
      const tokens = numeric.slice(1).filter((token): token is string => token !== undefined);
      const fields = tokens.length === 3 ? order : order.filter((field) => field !== "year");
      if (fields.length !== tokens.length) return null;
      const byField = Object.fromEntries(fields.map((field, index) => [field, tokens[index]]));
      if (!byField.day || !byField.month) return null;
      const year = eventYear(byField.year, referenceYear);
      return year === null ? null : eventDateCandidate(year, Number(byField.month), Number(byField.day));
    }
    if (/^[\d/.-]+$/.test(rest)) return null;

    const tokens = rest.split(/[\s,.\-/]+/).filter(Boolean);
    if (tokens.length < 2 || tokens.length > 3) return null;
    const monthTokens = tokens.filter((token) => /^\p{L}+$/u.test(token));
    if (monthTokens.length !== 1) return null;
    const monthToken = monthTokens[0];
    if (monthToken === undefined) return null;
    const month = monthNameMatches(monthToken);
    if (month === null) return null;
    const numbers = tokens.filter((token) => token !== monthToken);
    const dayToken = numbers[0];
    if (dayToken === undefined || numbers.length > 2 || !/^\d{1,2}$/.test(dayToken)) return null;
    const year = eventYear(numbers[1], referenceYear);
    return year === null ? null : eventDateCandidate(year, month + 1, Number(dayToken));
  } catch {
    return null;
  }
}

/**
 * Parse a typed "go to" date to YYYY-MM-DD, or null, never throwing. Built on
 * parseEventDate: a typed year is honoured as written; a missing year means
 * this year unless that day is more than 60 days before `today`, then next
 * year. A day that does not exist in the chosen year (Feb 29) tries the
 * following year once. Parsing with two reference years tells typed years
 * from filled-in ones: a typed year comes back the same either way.
 */
export function parseGoToDate(text: string, today: Date): string | null {
  try {
    if (typeof text !== "string") return null;
    const year = today.getFullYear();
    const thisYear = parseEventDate(text, year);
    const nextYear = parseEventDate(text, year + 1);
    if (thisYear && nextYear && thisYear === nextYear) return thisYear;
    const candidate = thisYear ?? nextYear;
    if (!candidate) return null;
    const day = parseCalendarDate(candidate);
    if (!day) return null;
    const daysBefore = Math.round((startOfLocalDay(today).getTime() - startOfLocalDay(day).getTime()) / 86_400_000);
    if (daysBefore <= 60) return candidate;
    return parseEventDate(text, day.getFullYear() + 1);
  } catch {
    return null;
  }
}

export function DatePickerField({ label, value, onChange }: {
  label: string;
  value: string;
  onChange(value: string): void;
}) {
  const [open, setOpen] = useState(false);
  const [draft, setDraft] = useState<{ text: string; value: string } | null>(null);
  const root = useRef<HTMLDivElement>(null);
  const input = useRef<HTMLInputElement>(null);
  const popupId = useId();
  const close = () => { setOpen(false); input.current?.focus(); };
  // Typing replaces the selected date, which empties the value; a date typed
  // without a year keeps the year the field last held, not today's.
  const lastYear = useRef<number | null>(null);
  const valueYear = parseCalendarDate(value)?.getFullYear();
  if (valueYear !== undefined) lastYear.current = valueYear;
  const referenceYear = valueYear ?? lastYear.current ?? new Date().getFullYear();
  const example = formatCalendarDate(dateInputValue(new Date()));
  const validityMessage = `Enter a date such as ${example}.`;
  const text = draft?.value === value ? draft.text : formatCalendarDate(value);
  useLayoutEffect(() => {
    input.current?.setCustomValidity(text && !parseEventDate(text, referenceYear) ? validityMessage : "");
  }, [text, referenceYear, validityMessage]);
  useEffect(() => {
    if (!open) return;
    const outside = (event: PointerEvent) => {
      if (!root.current?.contains(event.target as Node)) setOpen(false);
    };
    document.addEventListener("pointerdown", outside);
    return () => document.removeEventListener("pointerdown", outside);
  }, [open]);

  return <div className="date-picker-field" ref={root} onBlur={(event) => {
    if (!event.currentTarget.contains(event.relatedTarget)) setOpen(false);
  }}>
    <label><span className="sr-only">{label}</span><input
      ref={input} type="text" value={text} required placeholder={example}
      autoComplete="off"
      onFocus={(event) => { event.currentTarget.select(); }}
      onChange={(event) => {
        const next = event.target.value;
        const parsed = parseEventDate(next, referenceYear);
        setDraft({ text: next, value: parsed ?? "" });
        input.current?.setCustomValidity(next && !parsed ? validityMessage : "");
        onChange(parsed ?? "");
      }}
      onBlur={() => {
        const parsed = parseEventDate(text, referenceYear);
        if (parsed || !text) setDraft(null);
      }}
      onKeyDown={(event) => {
        if (event.key === "ArrowDown") { event.preventDefault(); setOpen(true); }
      }}
    /></label>
    <button type="button" className="btn-icon btn-icon-sm date-picker-trigger" aria-label={`Choose ${label.toLowerCase()}`}
      aria-haspopup="dialog" aria-expanded={open} aria-controls={open ? popupId : undefined}
      onClick={() => setOpen(!open)}><CalendarDays size={ICON_SIZE.sm} /></button>
    {open ? <CalendarDatePicker id={popupId} label={label} value={draft?.value || value} onClose={close}
      onSelect={(date) => { setDraft(null); onChange(date); close(); }} /> : null}
  </div>;
}

function CalendarDatePicker({ id, label, value, onSelect, onClose }: {
  id: string;
  label: string;
  value: string;
  onSelect(value: string): void;
  onClose(): void;
}) {
  const [cursor, setCursor] = useState(() => parseCalendarDate(value) ?? new Date());
  useEscapeDismiss(onClose);
  const today = dateInputValue(new Date());
  const title = new Intl.DateTimeFormat(undefined, { month: "long", year: "numeric" }).format(cursor);
  return <div id={id} className="date-picker-panel" role="dialog" aria-label={`Choose ${label.toLowerCase()}`} data-shortcut-scope="modal">
    <div className="date-picker-heading">
      <button type="button" className="btn-icon btn-icon-sm" aria-label="Previous Month" onClick={() => setCursor(shiftMonth(cursor, -1))}><ChevronLeft size={ICON_SIZE.sm} /></button>
      <span id={`${id}-month`} aria-live="polite">{title}</span>
      <button type="button" className="btn-icon btn-icon-sm" aria-label="Next Month" onClick={() => setCursor(shiftMonth(cursor, 1))}><ChevronRight size={ICON_SIZE.sm} /></button>
    </div>
    <MonthGrid labelledBy={`${id}-month`} cursor={cursor} onCursorChange={setCursor} selected={value} onSelect={onSelect} focusCursor="always" />
    <button type="button" className="btn btn-sm date-picker-today" onClick={() => onSelect(today)}>Today</button>
  </div>;
}
