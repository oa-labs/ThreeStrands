import { parseCalendarDate } from "./DatePickerField";
import { EventDateTimeField } from "./EventDateTimeField";
import { MeetingAvailabilityPicker } from "./MeetingAvailabilityPicker";
import { readAvailabilityPreferencesFor } from "./settings";
import { schedulingConflicts, schedulingCoverage } from "./meetingAvailability";
import { useEffect, useId, useMemo, useRef, useState, type FormEvent, type ReactNode } from "react";
import { CalendarDays, CalendarSearch, Clock3, MapPin, Repeat, TextAlignStart, Users, Video, type LucideIcon } from "lucide-react";
import { ICON_SIZE } from "./iconSizes";
import { Modal } from "./AppChrome";
import { calendarDescriptionText } from "./calendarDescription";
import { eventDateTimeInZone, eventTimeInZone } from "./eventEditorTime";
import { addDays, dateInputValue, formatEventDuration, friendlyZoneName, timeZoneChoices } from "./calendarTime";
import { mailClient } from "./data/client";
import type { CalendarAccount, CalendarOption, CreateCalendarEventRequest, EventChangeScope, ScheduleEvent, UpdateCalendarEventRequest } from "./domain";
import { errorMessage } from "./errors";
import { recurrenceSummary } from "./recurrenceSummary";
import { EventGuestColumn } from "./EventGuestColumn";
import { CalendarResponseControls } from "./CalendarResponseControls";
import { LocationField } from "./LocationField";
import { conferenceLink, EventConferenceRow } from "./EventConferenceRow";
import { isEmailAddress } from "./emailAddress";
import { defaultEventCalendar, primaryCalendarsFirst, showCalendar, writableCalendars } from "./taskBooking";

function localDateTimeValue(date: Date): string {
  const pad = (value: number) => String(value).padStart(2, "0");
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}T${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

/** Reads a `YYYY-MM-DD` value as a local calendar day, not UTC midnight. */
function localDate(value: string): Date {
  return parseCalendarDate(value.slice(0, 10)) ?? new Date(NaN);
}

function eventFieldTime(value: string, allDay: boolean): number {
  // Date-only fields use calendar-day arithmetic, independent of DST. Timed
  // events keep their elapsed duration in the user's local time zone.
  if (!parseCalendarDate(value.split("T")[0])) return NaN;
  return new Date(allDay ? `${value}T00:00:00Z` : value).getTime();
}

function eventDuration(start: number, end: number, allDay: boolean): number | null {
  const duration = end - start;
  return Number.isFinite(duration) && (allDay ? duration >= 0 : duration > 0) ? duration : null;
}

/** Rows for the edit description: each line wraps at 60 characters, clamped to 5..12. */
function descriptionRows(text: string): number {
  const estimated = text.split("\n").reduce((total, line) => total + Math.max(1, Math.ceil(line.length / 60)), 0);
  return Math.min(12, Math.max(5, estimated));
}

/**
 * Text left in Invite People that is not an address blocks saving; the field
 * already says why, so focus it to fix.
 */
function blockedByPendingInvitee(form: HTMLFormElement, pending: string): boolean {
  if (!pending.trim()) return false;
  form.querySelector<HTMLInputElement>('input[aria-label="Invite People"]')?.focus();
  return true;
}

/** One icon-led field row: the icon names the field, the control keeps its label. */
function EventFieldRow({ icon: Icon, children }: { icon: LucideIcon; children: ReactNode }) {
  return (
    <div className="calendar-event-field-row">
      <Icon className="calendar-event-field-icon" size={ICON_SIZE.md} aria-hidden="true" />
      {children}
    </div>
  );
}

/**
 * Splits primary calendars from the rest so they are easy to find in a long
 * list; a list with only one kind needs no headings.
 */
function calendarGroups(ordered: CalendarOption[]): { label: string | null; options: CalendarOption[] }[] {
  const primary = ordered.filter((calendar) => calendar.primary);
  const other = ordered.filter((calendar) => !calendar.primary);
  if (!primary.length || !other.length) return [{ label: null, options: ordered }];
  return [{ label: "Primary Calendars", options: primary }, { label: "Other Calendars", options: other }];
}

export function CreateCalendarEventDialog({
  start,
  end,
  accounts,
  calendars,
  initialTitle = "",
  initialInvitees = [],
  initialDescription = "",
  initialLocation = "",
  initialAllDay = false,
  initialTimeUnspecified = false,
  sourceMessageId,
  sourceTask,
  preferredAccountId,
  onClose,
  onCreated,
}: {
  /** For an all-day event, `start` and `end` are the first and last local days. */
  start: Date;
  end: Date;
  accounts: CalendarAccount[];
  calendars: CalendarOption[];
  /** Prefills from a meeting suggestion; the user still reviews and creates. */
  initialTitle?: string;
  initialInvitees?: string[];
  initialDescription?: string;
  initialLocation?: string;
  initialAllDay?: boolean;
  /** Keep the suggested dates, but require the user to supply times. */
  initialTimeUnspecified?: boolean;
  /** The email the event comes from, so it can be recognized on the calendar later. */
  sourceMessageId?: string;
  /** The task the event books time for; its account's calendar comes first. */
  sourceTask?: { id: string; accountId: string };
  /** The account whose calendar comes first, such as the one the email arrived on. */
  preferredAccountId?: string;
  onClose(): void;
  onCreated(event: ScheduleEvent): void;
}) {
  const writable = useMemo(() => primaryCalendarsFirst(writableCalendars(accounts, calendars)), [accounts, calendars]);
  const defaultCalendar = defaultEventCalendar(writable, sourceTask?.accountId ?? preferredAccountId);
  const [calendarKey, setCalendarKey] = useState(() => defaultCalendar ? `${defaultCalendar.accountId}\n${defaultCalendar.id}` : "");
  const selectedCalendarKey = writable.some((calendar) => `${calendar.accountId}\n${calendar.id}` === calendarKey)
    ? calendarKey : defaultCalendar ? `${defaultCalendar.accountId}\n${defaultCalendar.id}` : "";
  // The chosen calendar's account is the new event's owner and organizer.
  const ownerAddress = (selectedCalendarKey.split("\n")[0] ?? "").toLocaleLowerCase();
  const [title, setTitle] = useState(initialTitle);
  const [allDay, setAllDay] = useState(initialAllDay);
  const [startValue, setStartValue] = useState(() => (initialAllDay || initialTimeUnspecified) ? dateInputValue(start) : localDateTimeValue(start));
  const [endValue, setEndValue] = useState(() => (initialAllDay || initialTimeUnspecified) ? dateInputValue(end) : localDateTimeValue(end));
  const [location, setLocation] = useState(initialLocation);
  const [invitees, setInvitees] = useState<string[]>(initialInvitees);
  const [pendingInvitee, setPendingInvitee] = useState("");
  const [description, setDescription] = useState(initialDescription);
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);

  function changeAllDay(next: boolean) {
    setAllDay(next);
    if (next) {
      setStartValue(startValue.slice(0, 10));
      setEndValue(endValue.slice(0, 10) < startValue.slice(0, 10) ? startValue.slice(0, 10) : endValue.slice(0, 10));
    } else if (initialTimeUnspecified) {
      setStartValue(startValue.slice(0, 10));
      setEndValue(endValue.slice(0, 10));
    } else {
      setStartValue(`${startValue.slice(0, 10)}T09:00`);
      setEndValue(`${startValue.slice(0, 10)}T10:00`);
    }
  }

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setError(null);
    if (blockedByPendingInvitee(event.currentTarget, pendingInvitee)) return;
    const calendar = writable.find((option) => `${option.accountId}\n${option.id}` === selectedCalendarKey);
    const attendees = invitees;
    if (!calendar) { setError("Choose a calendar where you can create events."); return; }
    if (!title.trim()) { setError("Enter an event title."); return; }
    let startAt: string;
    let endAt: string;
    if (allDay) {
      const startDay = localDate(startValue);
      const lastDay = localDate(endValue);
      if (!Number.isFinite(startDay.getTime()) || !Number.isFinite(lastDay.getTime()) || lastDay < startDay) {
        setError("The end date must be on or after the start date."); return;
      }
      startAt = dateInputValue(startDay);
      endAt = dateInputValue(addDays(lastDay, 1));
    } else {
      if (!startValue.includes("T") || !endValue.includes("T") || !startValue.split("T")[1] || !endValue.split("T")[1]) {
        setError("Enter a start and end time, or choose All day."); return;
      }
      const startsAt = new Date(startValue);
      const endsAt = new Date(endValue);
      if (!Number.isFinite(startsAt.getTime()) || !Number.isFinite(endsAt.getTime()) || endsAt <= startsAt) {
        setError("The end time must be after the start time."); return;
      }
      startAt = startsAt.toISOString();
      endAt = endsAt.toISOString();
    }
    const invalid = attendees.filter((email) => !isEmailAddress(email));
    if (invalid.length) {
      setError(`Check these invitee email addresses: ${invalid.join(", ")}.`); return;
    }
    const request: CreateCalendarEventRequest = {
      accountId: calendar.accountId,
      calendarId: calendar.id,
      title: title.trim(),
      start: startAt,
      end: endAt,
      allDay,
      location: location.trim(),
      description,
      attendees: [...new Set(attendees.map((email) => email.toLowerCase()))],
      ...(sourceMessageId ? { sourceMessageId } : {}),
      ...(sourceTask ? { sourceTaskId: sourceTask.id } : {}),
    };
    setSaving(true);
    try {
      // A new event must be visible in the schedule. Do this before creating
      // it, so a selection failure cannot leave an event that a retry duplicates.
      await showCalendar(calendar, calendars);
      onCreated(await mailClient.createCalendarEvent(request));
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setSaving(false);
    }
  }

  return (
    <Modal title="New Event" className="calendar-event-modal" onClose={onClose} dismissible={!saving}>
      <form className="modal-form" onSubmit={(event) => { void submit(event); }} onKeyDown={(keyEvent) => {
        if ((keyEvent.metaKey || keyEvent.ctrlKey) && keyEvent.key === "Enter") {
          keyEvent.preventDefault();
          keyEvent.currentTarget.requestSubmit();
        }
      }}>
        <div className="calendar-event-columns">
          <div className="calendar-event-main">
            <input className="calendar-event-title-input" aria-label="Title" value={title} onChange={(event) => setTitle(event.target.value)} maxLength={1024} required placeholder="Add title" />
            <EventFieldRow icon={Clock3}>
              <div className="calendar-event-group">
                <div className="calendar-event-date-row">
                  <div className="calendar-event-time-fields">
                    <EventDateTimeField label="Starts" allDay={allDay} value={startValue} onChange={setStartValue} />
                    <EventDateTimeField label="Ends" allDay={allDay} value={endValue} onChange={setEndValue} />
                  </div>
                </div>
                <div className="calendar-event-time-line">
                  <label className="calendar-event-all-day-field"><input type="checkbox" checked={allDay} onChange={(change) => changeAllDay(change.target.checked)} />All Day</label>
                </div>
              </div>
            </EventFieldRow>
            <EventFieldRow icon={MapPin}>
              <LocationField value={location} disabled={saving} onChange={setLocation} guests={invitees} ownAddress={ownerAddress || undefined} />
            </EventFieldRow>
            <EventFieldRow icon={CalendarDays}>
              <div className="calendar-event-group">
                <label><span className="sr-only">Calendar</span>
                  <select value={selectedCalendarKey} onChange={(event) => setCalendarKey(event.target.value)} required>
                    {writable.length === 0 ? <option value="">No writable calendars</option> : null}
                    {calendarGroups(writable).map(({ label, options }) => {
                      const items = options.map((calendar) => (
                        <option key={`${calendar.accountId}:${calendar.id}`} value={`${calendar.accountId}\n${calendar.id}`}>
                          {calendar.name} · {calendar.accountId}
                        </option>
                      ));
                      return label ? <optgroup key={label} label={label}>{items}</optgroup> : items;
                    })}
                  </select>
                </label>
                {writable.some((calendar) => `${calendar.accountId}\n${calendar.id}` === selectedCalendarKey && !calendar.selected)
                  ? <p className="modal-form-context">This calendar will be shown in your schedule.</p> : null}
                {writable.length === 0 ? <p className="form-error">Connect or reconnect a Google Calendar account with event access to create meetings.</p> : null}
              </div>
            </EventFieldRow>
            <EventFieldRow icon={TextAlignStart}>
              <label><span className="sr-only">Description</span><textarea value={description} onChange={(event) => setDescription(event.target.value)} rows={5} maxLength={32768} placeholder="Add meeting details" /></label>
            </EventFieldRow>
          </div>
          <div className="calendar-event-side">
            <EventFieldRow icon={Users}>
              <EventGuestColumn invitees={invitees} organizer={ownerAddress || null} ownerAddress={ownerAddress} calendarAccount={selectedCalendarKey.split("\n")[0] || null} disabled={saving} onChange={setInvitees} onPendingChange={setPendingInvitee} />
            </EventFieldRow>
          </div>
        </div>
        {error ? <p className="form-error" role="alert">{error}</p> : null}
        <div className="modal-form-actions">
          <button type="button" className="btn" onClick={onClose} disabled={saving}>Cancel</button>
          <button type="submit" className="btn btn-primary" disabled={saving || writable.length === 0}>{saving ? "Creating…" : "Create Event"}</button>
        </div>
      </form>
    </Modal>
  );
}

/**
 * Edits an event the user organizes. All-day events edit inclusive dates, while
 * Google stores an exclusive end date, so the last day is shifted on the way in
 * and out. An untouched description is sent back verbatim so HTML formatting
 * from other calendar clients survives the plain-text editor.
 */
export function EditCalendarEventDialog({
  event,
  initialFindingTime = false,
  onClose,
  onSaved,
}: {
  event: ScheduleEvent;
  initialFindingTime?: boolean;
  onClose(): void;
  onSaved(event: ScheduleEvent, scope: EventChangeScope): void;
}) {
  const initialDescription = useMemo(() => event.description ? calendarDescriptionText(event.description) : "", [event.description]);
  const descriptionRowCount = descriptionRows(initialDescription);
  const [timeZone, setTimeZone] = useState(() => Intl.DateTimeFormat().resolvedOptions().timeZone);
  const [zoneChanged, setZoneChanged] = useState(false);
  const [zoneOpen, setZoneOpen] = useState(false);
  const zoneSelectRef = useRef<HTMLSelectElement>(null);
  const zoneControlsId = useId();
  const zoneHintId = useId();
  const allDayHintId = useId();
  const scopeLabelId = useId();
  const scopeHintId = useId();
  const conference = useMemo(() => conferenceLink(event.conferenceUrl), [event.conferenceUrl]);
  const availabilityId = useId();
  const [scope, setScope] = useState<EventChangeScope>("instance");
  const zones = useMemo(() => timeZoneChoices(timeZone), [timeZone]);
  const currentZoneLabel = [...zones.common, ...zones.all].find((zone) => zone.value === timeZone)?.label ?? friendlyZoneName(timeZone);
  const [title, setTitle] = useState(event.title);
  const [allDay, setAllDay] = useState(event.allDay);
  const [range, setRange] = useState(() => {
    const startValue = event.allDay ? event.start.slice(0, 10) : eventDateTimeInZone(new Date(event.start).getTime(), timeZone);
    const endValue = event.allDay ? dateInputValue(addDays(localDate(event.end), -1)) : eventDateTimeInZone(new Date(event.end).getTime(), timeZone);
    // Keep instants as well as field text: the same local time occurs twice
    // when DST ends, and parsing the text again would lose that distinction.
    const startTime = event.allDay ? eventFieldTime(startValue, true) : new Date(event.start).getTime();
    const endTime = event.allDay ? eventFieldTime(endValue, true) : new Date(event.end).getTime();
    return { startValue, endValue, startTime, endTime, duration: eventDuration(startTime, endTime, event.allDay) };
  });
  const { startValue, endValue } = range;
  const [location, setLocation] = useState(event.location ?? "");
  const [invitees, setInvitees] = useState<string[]>(() => event.attendees ?? []);
  const [pendingInvitee, setPendingInvitee] = useState("");
  // Your RSVP is sent as soon as you pick it, like everywhere else, not on
  // Save; the guest column's "You" row follows it.
  const [responseStatus, setResponseStatus] = useState(event.responseStatus);
  const [description, setDescription] = useState(initialDescription);
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const [findingTime, setFindingTime] = useState(initialFindingTime);
  const [availabilityUsed, setAvailabilityUsed] = useState(initialFindingTime);
  const [availabilityReviewed, setAvailabilityReviewed] = useState<string | null>(null);
  // The series' rule, read once on open: null while loading, "failed" when it
  // could not be read. The summary follows the time zone shown in the editor.
  const [recurrenceLines, setRecurrenceLines] = useState<string[] | "failed" | null>(null);
  useEffect(() => {
    if (!event.seriesId || !event.calendarId) return;
    let current = true;
    mailClient.calendarSeriesRecurrence(event.accountId, event.calendarId, event.seriesId).then(
      (lines) => { if (current) setRecurrenceLines(lines); },
      () => { if (current) setRecurrenceLines("failed"); },
    );
    return () => { current = false; };
  }, [event.accountId, event.calendarId, event.seriesId]);
  useEffect(() => { if (zoneOpen) zoneSelectRef.current?.focus(); }, [zoneOpen]);
  // Only pressing Find a Time scrolls to the picker; opening the dialog with
  // availability already shown keeps the title in view.
  const scrollToAvailability = useRef(false);
  useEffect(() => {
    if (!findingTime || allDay || !scrollToAvailability.current) return;
    scrollToAvailability.current = false;
    document.getElementById(availabilityId)?.scrollIntoView?.({ block: "nearest" });
  }, [allDay, availabilityId, findingTime]);
  // A rule that can't be described exactly, or can't be read, still repeats.
  const repeats = recurrenceLines === null ? null
    : (recurrenceLines !== "failed" && recurrenceSummary(recurrenceLines, new Date(event.start), timeZone)) || "Repeats";

  function selectTime(startTime: number, endTime: number) {
    setRange({ startTime, endTime, startValue: eventDateTimeInZone(startTime, timeZone), endValue: eventDateTimeInZone(endTime, timeZone), duration: endTime - startTime });
    setAvailabilityReviewed(null);
  }

  function changeStart(next: string) {
    setRange((previous) => {
      const startTime = allDay ? eventFieldTime(next, true) : eventTimeInZone(next, timeZone, previous.startTime);
      const changed = { ...previous, startValue: next, startTime };
      // Clearing or partially typing the start must not discard the duration.
      if (previous.duration === null || !Number.isFinite(startTime)) return changed;
      const endTime = startTime + previous.duration;
      const end = new Date(endTime);
      if (!Number.isFinite(end.getTime())) return changed;
      return { ...changed, endTime, endValue: allDay ? end.toISOString().slice(0, 10) : eventDateTimeInZone(endTime, timeZone) };
    });
  }

  function changeEnd(next: string) {
    setRange((previous) => {
      const endTime = allDay ? eventFieldTime(next, true) : eventTimeInZone(next, timeZone, previous.endTime);
      const duration = eventDuration(previous.startTime, endTime, allDay) ?? previous.duration;
      return { ...previous, endValue: next, endTime, duration };
    });
  }

  function changeAllDay(next: boolean) {
    setAvailabilityReviewed(null);
    if (next) setZoneOpen(false);
    setAllDay(next);
    const nextStart = next ? startValue.slice(0, 10) : `${startValue.slice(0, 10)}T09:00`;
    const nextEnd = next
      ? endValue.slice(0, 10) < startValue.slice(0, 10) ? startValue.slice(0, 10) : endValue.slice(0, 10)
      : `${startValue.slice(0, 10)}T10:00`;
    const startTime = next ? eventFieldTime(nextStart, true) : eventTimeInZone(nextStart, timeZone);
    const endTime = next ? eventFieldTime(nextEnd, true) : eventTimeInZone(nextEnd, timeZone);
    setRange({ startValue: nextStart, endValue: nextEnd, startTime, endTime, duration: eventDuration(startTime, endTime, next) });
  }

  async function submit(formEvent: FormEvent<HTMLFormElement>) {
    formEvent.preventDefault();
    setError(null);
    if (blockedByPendingInvitee(formEvent.currentTarget, pendingInvitee)) return;
    const attendees = invitees;
    if (!event.calendarId) { setError("This event's calendar is unknown. Refresh the calendar and try again."); return; }
    if (!title.trim()) { setError("Enter an event title."); return; }
    let start: string;
    let end: string;
    if (allDay) {
      const startDay = localDate(startValue);
      const lastDay = localDate(endValue);
      if (!Number.isFinite(startDay.getTime()) || !Number.isFinite(lastDay.getTime()) || lastDay < startDay) {
        setError("The end date must be on or after the start date."); return;
      }
      start = dateInputValue(startDay);
      end = dateInputValue(addDays(lastDay, 1));
    } else {
      const startsAt = new Date(range.startTime);
      const endsAt = new Date(range.endTime);
      if (!Number.isFinite(startsAt.getTime()) || !Number.isFinite(endsAt.getTime())) {
        setError("Enter valid times. Times skipped when the clocks change cannot be used."); return;
      }
      if (endsAt <= startsAt) { setError("The end time must be after the start time."); return; }
      start = startsAt.toISOString();
      end = endsAt.toISOString();
    }
    const invalid = attendees.filter((email) => !isEmailAddress(email));
    if (invalid.length) {
      setError(`Check these invitee email addresses: ${invalid.join(", ")}.`); return;
    }
    const request: UpdateCalendarEventRequest = {
      accountId: event.accountId,
      calendarId: event.calendarId,
      eventId: event.id,
      title: title.trim(),
      start,
      end,
      allDay,
      location,
      description: description === initialDescription ? event.description ?? "" : description,
      attendees: [...new Set(attendees.map((email) => email.toLowerCase()))],
      ...(scope === "series" ? { scope } : {}),
    };
    setSaving(true);
    try {
      if (availabilityUsed && !allDay) {
        const result = await mailClient.meetingAvailability({
          eventId: event.id, accountId: event.accountId, calendarId: event.calendarId,
          attendees: request.attendees, rangeStart: start, rangeEnd: end,
          preferences: { ...readAvailabilityPreferencesFor(event.accountId), defaultDurationMinutes: (range.endTime - range.startTime) / 60_000 },
        });
        const conflicts = schedulingConflicts(result, range.startTime, range.endTime);
        const unknown = [result.own, ...result.guests].filter((person) => !person.checked);
        const reviewKey = JSON.stringify({ start, end, attendees: request.attendees, conflicts, unknown });
        if ((conflicts.length || unknown.length) && reviewKey !== availabilityReviewed) {
          setAvailabilityReviewed(reviewKey);
          setError(`${conflicts.length ? `This time overlaps ${conflicts.map((person) => person === result.own ? "your calendar" : person.email).join(", ")}. ` : ""}${unknown.length ? schedulingCoverage(result) + " " : ""}Review the time, then choose Save Changes again to notify guests anyway.`);
          return;
        }
      }
      onSaved(await mailClient.updateCalendarEvent(request), scope);
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setSaving(false);
    }
  }

  return (
    <Modal title="Edit Event" className="calendar-event-modal" onClose={onClose} dismissible={!saving}>
      <form className="modal-form" onSubmit={(formEvent) => { void submit(formEvent); }} onKeyDown={(keyEvent) => {
        if ((keyEvent.metaKey || keyEvent.ctrlKey) && keyEvent.key === "Enter") {
          keyEvent.preventDefault();
          keyEvent.currentTarget.requestSubmit();
        }
      }}>
        <fieldset disabled={saving} className="calendar-event-fields">
          <div className="calendar-event-columns">
            <div className="calendar-event-main">
              <input className="calendar-event-title-input" aria-label="Title" value={title} onChange={(change) => setTitle(change.target.value)} maxLength={1024} required placeholder="Add title" />
              <EventFieldRow icon={Clock3}>
                <div className="calendar-event-group">
                  <div className="calendar-event-date-row">
                    <div className="calendar-event-time-fields">
                      <EventDateTimeField label="Starts" allDay={allDay} value={startValue} onChange={changeStart} />
                      <EventDateTimeField label="Ends" allDay={allDay} value={endValue} onChange={changeEnd} />
                    </div>
                  </div>
                  <div className="calendar-event-time-line">
                    <label className="calendar-event-all-day-field"><input type="checkbox" checked={allDay} disabled={scope === "series"} aria-describedby={scope === "series" ? allDayHintId : undefined} onChange={(change) => changeAllDay(change.target.checked)} />All Day</label>
                    {!allDay && Number.isFinite(range.endTime - range.startTime) && range.endTime > range.startTime ? <p className="modal-form-context calendar-event-duration">{formatEventDuration(range.endTime - range.startTime)}</p> : null}
                    {!allDay ? <>
                      <button type="button" className="btn-link" aria-expanded={zoneOpen} aria-controls={zoneControlsId} onClick={() => setZoneOpen((value) => !value)}><span className="sr-only">{`Time Zone: ${currentZoneLabel}`}</span><span aria-hidden="true">{currentZoneLabel}</span></button>
                      <button type="button" className="btn btn-sm calendar-event-find-time" aria-expanded={findingTime} aria-controls={availabilityId} disabled={saving || !event.calendarId} onClick={() => { setAvailabilityUsed(true); scrollToAvailability.current = !findingTime; setFindingTime(!findingTime); }}><CalendarSearch size={ICON_SIZE.sm} aria-hidden="true" />{findingTime ? "Hide Availability" : "Find a Time"}</button>
                    </> : null}
                  </div>
                  {scope === "series" ? <p id={allDayHintId} className="modal-form-context calendar-event-scope-hint">Switching all-day applies to one event at a time.</p> : null}
                  {!allDay && zoneOpen ? <div className="calendar-event-zone-row" id={zoneControlsId}>
                    <label><span className="sr-only">Time Zone</span><select ref={zoneSelectRef} aria-describedby={zoneHintId} value={timeZone} onChange={(change) => {
                      const zone = change.target.value;
                      setZoneChanged(true);
                      setTimeZone(zone);
                      setRange((previous) => ({ ...previous,
                        startValue: Number.isFinite(previous.startTime) ? eventDateTimeInZone(previous.startTime, zone) : previous.startValue,
                        endValue: Number.isFinite(previous.endTime) ? eventDateTimeInZone(previous.endTime, zone) : previous.endValue,
                      }));
                    }}>
                      <optgroup label="Common Time Zones">{zones.common.map((zone) => <option key={zone.value} value={zone.value}>{zone.label}</option>)}</optgroup>
                      <optgroup label="All Time Zones">{zones.all.map((zone) => <option key={zone.value} value={zone.value}>{zone.label}</option>)}</optgroup>
                    </select></label>
                  </div> : null}
                  {!allDay && zoneOpen ? <p id={zoneHintId} className={zoneChanged ? "modal-form-context" : "sr-only"}>Changing the time zone converts these times without moving the event.</p> : null}
                  {event.seriesId && repeats ? <p className="calendar-event-recurrence"><Repeat size={ICON_SIZE.xs} aria-hidden="true" />{repeats}</p> : null}
                </div>
              </EventFieldRow>
              {conference ? <EventFieldRow icon={Video}><EventConferenceRow url={conference} /></EventFieldRow> : null}
              <EventFieldRow icon={MapPin}>
                <LocationField value={location} disabled={saving} onChange={setLocation} guests={invitees} ownAddress={event.accountId} />
              </EventFieldRow>
              <EventFieldRow icon={TextAlignStart}>
                <label><span className="sr-only">Description</span><textarea value={description} onChange={(change) => setDescription(change.target.value)} rows={descriptionRowCount} maxLength={32768} placeholder="Add meeting details" /></label>
              </EventFieldRow>
            </div>
            <div className="calendar-event-side">
              {event.canRespond ? <CalendarResponseControls event={{ ...event, responseStatus }} onUpdated={(updated) => setResponseStatus(updated.responseStatus)} /> : null}
              <EventFieldRow icon={Users}>
                <EventGuestColumn invitees={invitees} attendeeNames={event.attendeeNames} attendeeResponses={event.attendeeResponses} organizer={event.organizer} ownerAddress={event.accountId} ownerResponseStatus={responseStatus} calendarAccount={event.accountId} disabled={saving} onChange={setInvitees} onPendingChange={setPendingInvitee} />
              </EventFieldRow>
            </div>
          </div>
          {/* The picker's day lanes need the modal's full width, so it opens
            * below both columns rather than inside the guest column. */}
          {findingTime && !allDay && event.calendarId ? <div id={availabilityId} className="calendar-event-availability">
            <MeetingAvailabilityPicker
              eventId={event.id} accountId={event.accountId} calendarId={event.calendarId} attendees={invitees}
              originalStart={event.start} originalEnd={event.end} start={range.startTime} end={range.endTime}
              disabled={saving} onSelect={selectTime}
            />
          </div> : null}
          {error ? <p className="form-error" role="alert">{error}</p> : null}
          <div className="modal-form-actions calendar-event-save-actions">
            <div className="calendar-event-save-context">
              {event.seriesId ? <div className="calendar-event-scope-row">
                <span id={scopeLabelId}>Apply To</span>
                {/* The same segmented choice as Going?, so one dialog asks both questions alike. */}
                <div className="segmented" role="group" aria-labelledby={scopeLabelId} aria-describedby={scope === "series" ? scopeHintId : undefined}>
                  <button type="button" className="segment" aria-pressed={scope === "instance"} onClick={() => setScope("instance")}>This Event</button>
                  <button type="button" className="segment" aria-pressed={scope === "series"} onClick={() => setScope("series")}>All Events</button>
                </div>
              </div> : null}
              {event.seriesId && scope === "series" ? <p id={scopeHintId} className="calendar-event-scope">Changes apply to every event in the series. Events you changed one at a time keep those changes.</p> : null}
              {invitees.length ? <p className="modal-form-context">Guests are notified of changes.</p> : null}
            </div>
            <button type="button" className="btn" onClick={onClose} disabled={saving}>Cancel</button>
            <button type="submit" className="btn btn-primary" disabled={saving}>{saving ? "Saving…" : "Save Changes"}</button>
          </div>
        </fieldset>
      </form>
    </Modal>
  );
}
