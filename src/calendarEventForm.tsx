import { parseCalendarDate } from "./DatePickerField";
import type { ReactNode } from "react";
import { type LucideIcon } from "lucide-react";
import { ICON_SIZE } from "./iconSizes";
import { addDays, dateInputValue } from "./calendarTime";
import { isEmailAddress } from "./emailAddress";

export function localDateTimeValue(date: Date): string {
  const pad = (value: number) => String(value).padStart(2, "0");
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}T${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

/** Reads a `YYYY-MM-DD` value as a local calendar day, not UTC midnight. */
export function localDate(value: string): Date {
  return parseCalendarDate(value.slice(0, 10)) ?? new Date(NaN);
}

export function eventFieldTime(value: string, allDay: boolean): number {
  // Date-only fields use calendar-day arithmetic, independent of DST. Timed
  // events keep their elapsed duration in the user's local time zone.
  if (!parseCalendarDate(value.split("T")[0] ?? "")) return NaN;
  return new Date(allDay ? `${value}T00:00:00Z` : value).getTime();
}

export function eventDuration(start: number, end: number, allDay: boolean): number | null {
  const duration = end - start;
  return Number.isFinite(duration) && (allDay ? duration >= 0 : duration > 0) ? duration : null;
}

/** Rows for the edit description: each line wraps at 60 characters, clamped to 5..12. */
export function descriptionRows(text: string): number {
  const estimated = text.split("\n").reduce((total, line) => total + Math.max(1, Math.ceil(line.length / 60)), 0);
  return Math.min(12, Math.max(5, estimated));
}

/**
 * Text left in Invite People that is not an address blocks saving; the field
 * already says why, so focus it to fix.
 */
export function blockedByPendingInvitee(form: HTMLFormElement, pending: string): boolean {
  if (!pending.trim()) return false;
  form.querySelector<HTMLInputElement>('input[aria-label="Invite People"]')?.focus();
  return true;
}

/** One icon-led field row: the icon names the field, the control keeps its label. */
export function EventFieldRow({ icon: Icon, children }: { icon: LucideIcon; children: ReactNode }) {
  return (
    <div className="calendar-event-field-row">
      <Icon className="calendar-event-field-icon" size={ICON_SIZE.md} aria-hidden="true" />
      {children}
    </div>
  );
}

export function validateEventTitle(title: string): string | null {
  return title.trim() ? null : "Enter an event title.";
}

export function validateAllDayRange(startValue: string, endValue: string): { ok: true; start: string; end: string } | { ok: false; error: string } {
  const startDay = localDate(startValue);
  const lastDay = localDate(endValue);
  if (!Number.isFinite(startDay.getTime()) || !Number.isFinite(lastDay.getTime()) || lastDay < startDay) {
    return { ok: false, error: "The end date must be on or after the start date." };
  }
  return { ok: true, start: dateInputValue(startDay), end: dateInputValue(addDays(lastDay, 1)) };
}

export function validateEventInvitees(invitees: readonly string[]): { ok: true; attendees: string[] } | { ok: false; error: string } {
  const invalid = invitees.filter((email) => !isEmailAddress(email));
  if (invalid.length) {
    return { ok: false, error: `Check these invitee email addresses: ${invalid.join(", ")}.` };
  }
  return { ok: true, attendees: [...new Set(invitees.map((email) => email.toLowerCase()))] };
}

export function toggleAllDayValues(next: boolean, startValue: string, endValue: string, keepTimeUnspecified = false): { startValue: string; endValue: string } {
  if (next) {
    const start = startValue.slice(0, 10);
    return { startValue: start, endValue: endValue.slice(0, 10) < start ? start : endValue.slice(0, 10) };
  }
  if (keepTimeUnspecified) {
    return { startValue: startValue.slice(0, 10), endValue: endValue.slice(0, 10) };
  }
  return { startValue: `${startValue.slice(0, 10)}T09:00`, endValue: `${startValue.slice(0, 10)}T10:00` };
}
