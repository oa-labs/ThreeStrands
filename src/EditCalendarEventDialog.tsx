import { EventDateTimeField } from "./EventDateTimeField";
import { MeetingAvailabilityPicker } from "./MeetingAvailabilityPicker";
import { readAvailabilityPreferencesFor } from "./settings";
import { schedulingConflicts, schedulingCoverage } from "./meetingAvailability";
import { useEffect, useId, useMemo, useRef, useState, type FormEvent } from "react";
import { CalendarSearch, Clock3, MapPin, Repeat, TextAlignStart, Users, Video } from "lucide-react";
import { ICON_SIZE } from "./iconSizes";
import { Modal } from "./AppChrome";
import { calendarDescriptionText } from "./calendarDescription";
import { eventDateTimeInZone, eventTimeInZone } from "./eventEditorTime";
import { addDays, dateInputValue, formatEventDuration, friendlyZoneName, timeZoneChoices } from "./calendarTime";
import { submitOnModEnter } from "./submitOnModEnter";
import { mailClient } from "./data/client";
import type { EventChangeScope, ScheduleEvent, UpdateCalendarEventRequest } from "./domain";
import { errorMessage } from "./errors";
import { recurrenceSummary } from "./recurrenceSummary";
import { EventGuestColumn } from "./EventGuestColumn";
import { CalendarResponseControls } from "./CalendarResponseControls";
import { LocationField } from "./LocationField";
import { conferenceLink, EventConferenceRow } from "./EventConferenceRow";
import { blockedByPendingInvitee, descriptionRows, eventDuration, eventFieldTime, EventFieldRow, localDate, toggleAllDayValues, validateAllDayRange, validateEventInvitees, validateEventTitle } from "./calendarEventForm";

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
    const nextValues = toggleAllDayValues(next, startValue, endValue);
    const startTime = next ? eventFieldTime(nextValues.startValue, true) : eventTimeInZone(nextValues.startValue, timeZone);
    const endTime = next ? eventFieldTime(nextValues.endValue, true) : eventTimeInZone(nextValues.endValue, timeZone);
    setRange({ startValue: nextValues.startValue, endValue: nextValues.endValue, startTime, endTime, duration: eventDuration(startTime, endTime, next) });
  }

  async function submit(formEvent: FormEvent<HTMLFormElement>) {
    formEvent.preventDefault();
    setError(null);
    if (blockedByPendingInvitee(formEvent.currentTarget, pendingInvitee)) return;
    const attendees = invitees;
    if (!event.calendarId) { setError("This event's calendar is unknown. Refresh the calendar and try again."); return; }
    const titleError = validateEventTitle(title);
    if (titleError) { setError(titleError); return; }
    let start: string;
    let end: string;
    if (allDay) {
      const allDayRange = validateAllDayRange(startValue, endValue);
      if (!allDayRange.ok) { setError(allDayRange.error); return; }
      start = allDayRange.start;
      end = allDayRange.end;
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
    const inviteeCheck = validateEventInvitees(attendees);
    if (!inviteeCheck.ok) { setError(inviteeCheck.error); return; }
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
      attendees: inviteeCheck.attendees,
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
      <form className="modal-form" onSubmit={(formEvent) => { void submit(formEvent); }} onKeyDown={submitOnModEnter}>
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
              {error ? <p className="form-error" role="alert">{error}</p> : null}
            </div>
            <button type="button" className="btn" onClick={onClose} disabled={saving}>Cancel</button>
            <button type="submit" className="btn btn-primary" disabled={saving}>{saving ? "Saving…" : "Save Changes"}</button>
          </div>
        </fieldset>
      </form>
    </Modal>
  );
}
