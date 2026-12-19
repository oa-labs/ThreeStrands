import { EventDateTimeField } from "./EventDateTimeField";
import { useMemo, useState, type FormEvent } from "react";
import { CalendarDays, Clock3, MapPin, TextAlignStart, Users } from "lucide-react";
import { Modal } from "./AppChrome";
import { dateInputValue } from "./calendarTime";
import { submitOnModEnter } from "./submitOnModEnter";
import { mailClient } from "./data/client";
import type { CalendarAccount, CalendarOption, CreateCalendarEventRequest, ScheduleEvent } from "./domain";
import { errorMessage } from "./errors";
import { EventGuestColumn } from "./EventGuestColumn";
import { LocationField } from "./LocationField";
import { blockedByPendingInvitee, EventFieldRow, localDateTimeValue, toggleAllDayValues, validateAllDayRange, validateEventInvitees, validateEventTitle } from "./calendarEventForm";
import { defaultEventCalendar, primaryCalendarsFirst, showCalendar, writableCalendars } from "./taskBooking";

export { EditCalendarEventDialog } from "./EditCalendarEventDialog";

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
  sourceSender,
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
  /** The sender email of the source message, kept privately for matching future emails. */
  sourceSender?: string;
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
    const nextValues = toggleAllDayValues(next, startValue, endValue, initialTimeUnspecified);
    setStartValue(nextValues.startValue);
    setEndValue(nextValues.endValue);
  }

  async function submit(event: FormEvent<HTMLFormElement>) {
    event.preventDefault();
    setError(null);
    if (blockedByPendingInvitee(event.currentTarget, pendingInvitee)) return;
    const calendar = writable.find((option) => `${option.accountId}\n${option.id}` === selectedCalendarKey);
    const attendees = invitees;
    if (!calendar) { setError("Choose a calendar where you can create events."); return; }
    const titleError = validateEventTitle(title);
    if (titleError) { setError(titleError); return; }
    let startAt: string;
    let endAt: string;
    if (allDay) {
      const allDayRange = validateAllDayRange(startValue, endValue);
      if (!allDayRange.ok) { setError(allDayRange.error); return; }
      startAt = allDayRange.start;
      endAt = allDayRange.end;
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
    const inviteeCheck = validateEventInvitees(attendees);
    if (!inviteeCheck.ok) { setError(inviteeCheck.error); return; }
    const request: CreateCalendarEventRequest = {
      accountId: calendar.accountId,
      calendarId: calendar.id,
      title: title.trim(),
      start: startAt,
      end: endAt,
      allDay,
      location: location.trim(),
      description,
      attendees: inviteeCheck.attendees,
      ...(sourceMessageId ? { sourceMessageId } : {}),
      ...(sourceSender ? { sourceSender } : {}),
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
      <form className="modal-form" onSubmit={(event) => { void submit(event); }} onKeyDown={submitOnModEnter}>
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
