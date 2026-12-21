import { readLocalStorage, writeLocalStorage } from "./useLocalStorageState";
import { openUrl } from "@tauri-apps/plugin-opener";
import { TextAlignStart, CalendarDays, ChevronLeft, ChevronRight, Clock3, Link as LinkIcon, MapPin, Pencil, RefreshCw, Trash, Users, Video, X } from "lucide-react";
import { type PointerEvent as ReactPointerEvent, type RefObject, useCallback, useEffect, useMemo, useRef, useState } from "react";
import { HoverTooltip } from "./AppChrome";
import { formatShortcut } from "./shortcutLabels";
import {
  HOUR_HEIGHT,
  formatEventDate,
  formatEventTime,
  safeWebUrl,
  startOfLocalDay,
  timeZoneLabel,
} from "./calendarTime";
import { EventLocation } from "./EventLocation";
import { ContextSection } from "./ContextSections";
import { calendarDescriptionText, isLongEventDescription } from "./calendarDescription";
import { attendeeResponseLabel, eventAttendeeRows, responseLabel, responseSummaryFor } from "./calendarResponse";
import { calendarColorStyle, useCalendarColors } from "./calendarColors";
import { removeFollowingFromScheduleCache, removeFromScheduleCache, removeSeriesFromScheduleCache, revalidateScheduleCache } from "./calendarScheduleCache";
import { mailClient } from "./data/client";
import type { CalendarAccount, CalendarOption, EventDeleteScope, ScheduleEvent } from "./domain";
import { calendarAccountVisibility, showHiddenCalendarAccounts } from "./calendarVisibility";
import { useEscapeDismiss } from "./useEscapeDismiss";
import { useWorkspaceCommands } from "./workspaceCommands";
import { errorMessage } from "./errors";
import { useCalendarSchedule } from "./useCalendarSchedule";
import { ICON_SIZE } from "./iconSizes";
import { InlineConfirm } from "./InlineConfirm";
import { ConfirmDeleteEventDialog } from "./ConfirmDeleteEventDialog";
import { CreateCalendarEventDialog, EditCalendarEventDialog } from "./CreateCalendarEventDialog";
import { DayTimeGrid, eventRangeFromSlots, sameEvent, slotAt, type DayGridPreview } from "./DayTimeGrid";
import { writableCalendars } from "./taskBooking";
import { CalendarResponseControls } from "./CalendarResponseControls";
import { distinctWorkingLocations, isWorkingLocation, WorkingLocationChip } from "./WorkingLocation";
import { useWorkspaceBackdrop } from "./TodayBackdrop";

export const CALENDAR_SCROLL_TOP_KEY = "threestrands.calendar.scrollTop";
const DEFAULT_CALENDAR_SCROLL_TOP = 7 * HOUR_HEIGHT;
const MAX_CALENDAR_SCROLL_TOP = 24 * HOUR_HEIGHT;

function readCalendarScrollTop(): number {
  return readLocalStorage(CALENDAR_SCROLL_TOP_KEY, (stored) => {
    const saved = stored === null || stored.trim() === "" ? Number.NaN : Number(stored);
    return Number.isFinite(saved) && saved >= 0 && saved <= MAX_CALENDAR_SCROLL_TOP ? saved : DEFAULT_CALENDAR_SCROLL_TOP;
  }, DEFAULT_CALENDAR_SCROLL_TOP);
}

function saveCalendarScrollTop(scrollTop: number): void {
  if (!Number.isFinite(scrollTop) || scrollTop < 0 || scrollTop > MAX_CALENDAR_SCROLL_TOP) return;
  writeLocalStorage(CALENDAR_SCROLL_TOP_KEY, String(scrollTop));
}

const WHEEL_SWIPE_THRESHOLD = 60;
const WHEEL_SWIPE_IDLE_MS = 250;
const WHEEL_LINE_HEIGHT = 16;
const TOUCH_SWIPE_THRESHOLD = 50;
const NOW_TICK_MS = 60_000;

// Trackpad swipes arrive as horizontal wheel events, touch screens as touch pointers.
// Swiping content left advances a day, swiping right goes back. A trackpad gesture
// (including its momentum tail) moves at most one day until the wheel goes idle.
function useDaySwipe(targetRef: RefObject<HTMLElement | null>, moveDay: (offset: number) => void) {
  useEffect(() => {
    const target = targetRef.current;
    if (!target) return;
    let wheelDistance = 0;
    let wheelLocked = false;
    let idleTimer: number | undefined;
    let touchStart: { id: number; x: number; y: number } | null = null;

    const onWheel = (event: WheelEvent) => {
      if (event.ctrlKey || Math.abs(event.deltaX) <= Math.abs(event.deltaY)) return;
      window.clearTimeout(idleTimer);
      idleTimer = window.setTimeout(() => {
        wheelDistance = 0;
        wheelLocked = false;
      }, WHEEL_SWIPE_IDLE_MS);
      if (wheelLocked) return;
      wheelDistance += event.deltaMode === WheelEvent.DOM_DELTA_LINE ? event.deltaX * WHEEL_LINE_HEIGHT : event.deltaX;
      if (Math.abs(wheelDistance) < WHEEL_SWIPE_THRESHOLD) return;
      moveDay(wheelDistance > 0 ? 1 : -1);
      wheelDistance = 0;
      wheelLocked = true;
    };
    const onPointerDown = (event: PointerEvent) => {
      if (event.pointerType !== "touch" || !event.isPrimary) return;
      touchStart = { id: event.pointerId, x: event.clientX, y: event.clientY };
    };
    const onPointerUp = (event: PointerEvent) => {
      if (!touchStart || event.pointerId !== touchStart.id) return;
      const dx = event.clientX - touchStart.x;
      const dy = event.clientY - touchStart.y;
      touchStart = null;
      if (Math.abs(dx) < TOUCH_SWIPE_THRESHOLD || Math.abs(dx) <= Math.abs(dy) * 2) return;
      moveDay(dx < 0 ? 1 : -1);
    };
    const onPointerCancel = () => {
      touchStart = null;
    };

    target.addEventListener("wheel", onWheel, { passive: true });
    target.addEventListener("pointerdown", onPointerDown);
    target.addEventListener("pointerup", onPointerUp);
    target.addEventListener("pointercancel", onPointerCancel);
    return () => {
      window.clearTimeout(idleTimer);
      target.removeEventListener("wheel", onWheel);
      target.removeEventListener("pointerdown", onPointerDown);
      target.removeEventListener("pointerup", onPointerUp);
      target.removeEventListener("pointercancel", onPointerCancel);
    };
  }, [targetRef, moveDay]);
}

export function scheduleRequestFor(date: Date) {
  const start = startOfLocalDay(date);
  const end = new Date(start);
  end.setDate(end.getDate() + 1);
  return {
    timeMin: start.toISOString(),
    timeMax: end.toISOString(),
    timeZone: Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC",
  };
}

// Expandable rows keep the icon column of the rows around them; this small
// chevron replaces the browser's disclosure marker and turns when opened.
function DisclosureChevron() {
  return <ChevronRight className="calendar-event-disclosure" size={ICON_SIZE.xs} aria-hidden="true" />;
}

function EventAttendees({ event }: { event: ScheduleEvent }) {
  const attendees = eventAttendeeRows(event);
  if (!attendees.length) return null;
  const summary = responseSummaryFor(attendees.map(({ status }) => status));
  return (
    <details className="calendar-event-attendees">
      <summary className="calendar-event-attendees-toggle"><Users size={ICON_SIZE.lg} /><span>{attendees.length === 1 ? "1 attendee" : `${attendees.length} attendees`}{summary ? <span className="calendar-event-attendee-summary"> · {summary}</span> : null}</span><DisclosureChevron /></summary>
      <ul>{attendees.map(({ email, isOrganizer, isSelf, name, status }) => {
        const label = attendeeResponseLabel(status);
        const displayName = isSelf ? "You" : name;
        return <li key={email}>
          <span title={displayName !== email ? email : undefined}>{displayName}</span>
          {isOrganizer ? <span className="calendar-event-attendee-organizer"> · Organizer</span> : null}
          {label ? <span className="calendar-event-attendee-response" data-response-status={status}> · {label}</span> : null}
        </li>;
      })}</ul>
    </details>
  );
}

function EventAttendeesSection({ event }: { event: ScheduleEvent }) {
  const attendees = eventAttendeeRows(event);
  if (!attendees.length) return null;
  const summary = responseSummaryFor(attendees.map(({ status }) => status));
  return (
    <ContextSection
      id="calendar-event-attendees"
      className="calendar-event-attendees-section"
      title="Attendees"
      count={attendees.length}
      defaultCollapsed
      actions={summary ? <span className="calendar-event-attendees-summary" title={summary}>· {summary}</span> : undefined}
      rows={[
        <ul key="attendees" className="calendar-event-attendee-list">
          {attendees.map(({ email, isOrganizer, isSelf, name, status }) => {
            const label = attendeeResponseLabel(status);
            const displayName = isSelf ? "You" : name;
            return (
              <li key={email}>
                <span className="calendar-event-attendee-identity">
                  <span className="calendar-event-attendee-name" title={displayName !== email ? email : undefined}>{displayName}</span>
                  {isOrganizer ? <span className="calendar-event-attendee-organizer"> · Organizer</span> : null}
                </span>
                {label ? <span className="calendar-event-attendee-response" data-response-status={status}>{label}</span> : null}
              </li>
            );
          })}
        </ul>,
      ]}
    />
  );
}

function EventDescriptionSection({ description }: { description: string }) {
  const [expandedFor, setExpandedFor] = useState<string | null>(null);
  const expanded = expandedFor === description;
  const long = isLongEventDescription(description);
  const clamped = long && !expanded;
  return (
    <ContextSection
      id="calendar-event-description"
      className="calendar-event-description-section"
      title="Description"
      rows={[
        <div key="description" className="calendar-event-description-body">
          <p className={clamped ? "calendar-event-description-text calendar-event-description-clamped" : "calendar-event-description-text"}>{description}</p>
          {long ? (
            <button
              type="button"
              className="btn-link calendar-event-description-more"
              aria-expanded={expanded}
              onClick={() => setExpandedFor(expanded ? null : description)}
            >
              {expanded ? "Show less" : "Show more"}
            </button>
          ) : null}
        </div>,
      ]}
    />
  );
}

/**
 * What the event's calendar row says: the calendar's own name when it has one,
 * plus the account when several accounts share the view. Null when it would
 * only repeat the single connected account.
 */
export function eventCalendarLabel(event: ScheduleEvent, calendars: CalendarOption[]): string | null {
  const calendar = calendars.find((item) => item.accountId === event.accountId && item.id === event.calendarId);
  const named = calendar && !calendar.primary && calendar.name !== event.accountId ? calendar.name : null;
  if (new Set(calendars.map((item) => item.accountId)).size > 1) return named ? `${named} · ${event.accountId}` : event.accountId;
  return named;
}

export function EventViewer({ event, onDismiss, onUpdated, embedded = false, calendarLabel = event.accountId }: {
  embedded?: boolean;
  event: ScheduleEvent;
  onDismiss(): void;
  onUpdated(event: ScheduleEvent): void;
  /** The calendar row's text; null leaves the row out. */
  calendarLabel?: string | null;
}) {
  const calendarColors = useCalendarColors();
  const viewerRef = useRef<HTMLDivElement>(null);
  const conferenceUrl = safeWebUrl(event.conferenceUrl);
  const detailIconRole = embedded ? "md" : "lg";
  // A location that is only a link reads as its host; the join button already
  // covers a location that repeats the conference link.
  const locationUrl = safeWebUrl(event.location?.trim());
  const showLocation = Boolean(event.location) && !(locationUrl && locationUrl === conferenceUrl);
  const descriptionText = event.description ? calendarDescriptionText(event.description) : "";
  const canReschedule = Boolean(event.canEdit && !event.allDay);
  const hasResponse = Boolean(responseLabel(event));
  const [editing, setEditing] = useState(false);
  const [rescheduling, setRescheduling] = useState(false);
  const [confirmingDelete, setConfirmingDelete] = useState(false);
  const [deletePending, setDeletePending] = useState(false);
  const [deleteError, setDeleteError] = useState<string | null>(null);
  const isRepeating = Boolean(event.seriesId);
  const executeDelete = async (scope: EventDeleteScope = "instance") => {
    await mailClient.deleteCalendarEvent(event, scope);
    if (scope === "series") removeSeriesFromScheduleCache(event);
    else if (scope === "following") removeFollowingFromScheduleCache(event);
    else removeFromScheduleCache(event);
    onDismiss();
  };
  const deleteSingleEvent = async () => {
    setDeletePending(true);
    setDeleteError(null);
    try {
      await executeDelete("instance");
    } catch (error) {
      setDeleteError(errorMessage(error));
      setDeletePending(false);
    }
  };
  useEscapeDismiss(onDismiss, !embedded);

  useEffect(() => {
    if (embedded) return;
    viewerRef.current?.focus();
    const dismissOnOutsidePointer = (pointerEvent: PointerEvent) => {
      const target = pointerEvent.target;
      if (!(target instanceof Node)) return;
      if (viewerRef.current?.contains(target)) return;
      // The edit dialog is portaled outside the viewer but belongs to it.
      if (target instanceof Element && target.closest("[data-calendar-event-trigger], .modal-backdrop")) return;
      onDismiss();
    };
    document.addEventListener("pointerdown", dismissOnOutsidePointer);
    return () => document.removeEventListener("pointerdown", dismissOnOutsidePointer);
  }, [embedded, onDismiss]);

  return (
    <>
      <div
        className={embedded ? "calendar-event-details" : "calendar-event-viewer"}
        id="calendar-event-viewer"
        ref={viewerRef}
        role={embedded ? "region" : "dialog"}
        aria-label={`${event.title} details`}
        tabIndex={-1}
      >
        <header>
          <span className="calendar-event-color" aria-hidden="true" style={calendarColorStyle(calendarColors, event.accountId, event.calendarId)} />
          <h3>{event.title}</h3>
          <div className="calendar-event-viewer-actions">
            {event.canEdit ? <>
              <HoverTooltip title="Edit event" placement="bottom"><button type="button" className="btn-icon btn-icon-sm" aria-label="Edit Event" disabled={deletePending} onClick={() => { setRescheduling(false); setEditing(true); }}><Pencil size={ICON_SIZE.sm} /></button></HoverTooltip>
              <HoverTooltip title="Delete event" placement="bottom"><button type="button" className="btn-icon btn-icon-sm" aria-label="Delete Event" aria-haspopup={isRepeating ? "dialog" : undefined} aria-expanded={isRepeating ? undefined : confirmingDelete} disabled={deletePending} onClick={() => { setDeleteError(null); setConfirmingDelete(true); }}><Trash size={ICON_SIZE.sm} /></button></HoverTooltip>
            </> : null}
            <button type="button" className="btn-icon btn-icon-sm" aria-label="Close Event Details" onClick={onDismiss}><X size={ICON_SIZE.sm} /></button>
          </div>
        </header>
        {confirmingDelete && !isRepeating ? (
          <InlineConfirm ariaLabel="Delete event confirmation" title="Delete this event?" stacked focusCancel cancelLabel="Cancel" onCancel={() => setConfirmingDelete(false)} disabled={deletePending}
            actions={[{ label: deletePending ? "Deleting…" : "Delete Event", className: "btn-danger", onClick: () => void deleteSingleEvent() }]}>
            {event.attendees?.length ? "Guests will be notified." : "This event will be removed from your calendar."}
          </InlineConfirm>
        ) : null}
        {confirmingDelete && isRepeating ? (
          <ConfirmDeleteEventDialog
            event={event}
            onClose={() => setConfirmingDelete(false)}
            onConfirm={(scope) => executeDelete(scope)}
          />
        ) : null}
        {deleteError ? <p className="form-error" role="alert">{deleteError}</p> : null}
        <div className="calendar-event-viewer-details">
          <p className="calendar-event-when"><Clock3 size={ICON_SIZE[detailIconRole]} /><span>{formatEventDate(event)} · {formatEventTime(event)}</span></p>
          {conferenceUrl ? (
            <p>
              <Video size={ICON_SIZE[detailIconRole]} />
              <a href={conferenceUrl} onClick={(clickEvent) => {
                clickEvent.preventDefault();
                void openUrl(conferenceUrl);
              }}>Join video meeting</a>
            </p>
          ) : null}
          {showLocation && event.location ? <p>{locationUrl ? <LinkIcon size={ICON_SIZE[detailIconRole]} /> : <MapPin size={ICON_SIZE[detailIconRole]} />}<span><EventLocation location={event.location} linkLabel={locationUrl ? new URL(locationUrl).host : undefined} /></span></p> : null}
          {calendarLabel ? <p className="calendar-event-calendar"><CalendarDays size={ICON_SIZE[detailIconRole]} /><span>{calendarLabel}</span></p> : null}
          {!embedded ? <>
            <CalendarResponseControls event={event} onUpdated={onUpdated} />
            <EventAttendees event={event} />
            {descriptionText ? <p className="calendar-event-viewer-description"><TextAlignStart size={ICON_SIZE.lg} /><span>{descriptionText}</span></p> : null}
          </> : null}
        </div>
        {embedded ? (
          hasResponse || canReschedule ? (
            <div className="calendar-event-viewer-actions-bar">
              <CalendarResponseControls event={event} onUpdated={onUpdated} />
              {canReschedule ? <button type="button" className="btn btn-sm" disabled={deletePending} onClick={() => { setRescheduling(true); setEditing(true); }}>Reschedule</button> : null}
            </div>
          ) : null
        ) : (
          canReschedule ? <button type="button" className="btn btn-sm" disabled={deletePending} onClick={() => { setRescheduling(true); setEditing(true); }}>Reschedule</button> : null
        )}
        {editing ? <EditCalendarEventDialog
          event={event}
          initialFindingTime={rescheduling}
          onClose={() => setEditing(false)}
          onSaved={(updated, scope) => {
            setEditing(false);
            // A series save returns the series master, not this occurrence:
            // refetch the schedule and close instead of showing the master here.
            if (scope === "series") {
              revalidateScheduleCache();
              onDismiss();
            } else {
              onUpdated(updated);
              revalidateScheduleCache(updated);
            }
          }}
        /> : null}
      </div>
      {embedded ? (
        <>
          <EventAttendeesSection event={event} />
          {descriptionText ? <EventDescriptionSection description={descriptionText} /> : null}
        </>
      ) : null}
    </>
  );
}

export function CalendarSidebar({
  onClose,
  onOpenSettings,
  calendarScope,
  embedded = false,
  initialDate,
}: {
  onClose(): void;
  onOpenSettings(): void;
  /** The connected calendars, to say which accounts the day shows and offer Show All when some are hidden. */
  calendarScope?: { accounts: CalendarAccount[]; calendars: CalendarOption[]; onToggle(accountId: string, calendarId: string, selected: boolean): void };
  embedded?: boolean;
  /** Opens on this day, for example an event's day. */
  initialDate?: Date;
}) {
  const [date, setDate] = useState(() => startOfLocalDay(initialDate ?? new Date()));
  const [selectedEvent, setSelectedEvent] = useState<ScheduleEvent | null>(null);
  const [newEventRange, setNewEventRange] = useState<{ start: Date; end: Date } | null>(null);
  const [selection, setSelection] = useState<DayGridPreview | null>(null);
  const [now, setNow] = useState(() => new Date());
  const selecting = useRef<{ anchor: number; pointerId: number; startX: number; startY: number; pointerType: string } | null>(null);
  const calendarColors = useCalendarColors();
  const gridRef = useRef<HTMLDivElement>(null);
  const sidebarRef = useRef<HTMLElement>(null);
  useEscapeDismiss(onClose, !embedded);
  const visibility = calendarScope ? calendarAccountVisibility(calendarScope.accounts, calendarScope.calendars) : null;

  const { events, loading, error, reload } = useCalendarSchedule(scheduleRequestFor(date));
  useEffect(() => { setSelectedEvent(null); }, [date]);

  useEffect(() => {
    if (gridRef.current) gridRef.current.scrollTop = readCalendarScrollTop();
  }, []);

  useEffect(() => {
    const timer = window.setInterval(() => setNow(new Date()), NOW_TICK_MS);
    return () => window.clearInterval(timer);
  }, []);

  // Working locations, even one set for part of the day, head the all-day
  // row rather than taking a block of time in the day.
  const locations = useMemo(() => distinctWorkingLocations(events), [events]);
  const timedEvents = useMemo(() => events.filter((event) => !event.allDay && !isWorkingLocation(event)), [events]);
  const allDayEvents = useMemo(() => events.filter((event) => event.allDay && !isWorkingLocation(event)), [events]);
  const moveDay = useCallback((offset: number) => {
    setDate((current) => {
      const next = new Date(current);
      next.setDate(next.getDate() + offset);
      return next;
    });
  }, []);

  // Calendar sidebar day navigation is centralized via workspace commands while Mail is focused.
  useWorkspaceCommands({
    "calendarSidebar.nextDay": () => moveDay(1),
    "calendarSidebar.previousDay": () => moveDay(-1),
  });

  useDaySwipe(sidebarRef, moveDay);

  // One stable array per day, so the grid's layouts aren't recomputed every minute.
  const days = useMemo(() => [date], [date]);
  // Creation is only offered when a connected writable calendar exists.
  const canCreate = calendarScope !== undefined && writableCalendars(calendarScope.accounts, calendarScope.calendars).length > 0;
  const columnProps = canCreate ? (columnDay: Date) => ({
    onPointerDown: (event: ReactPointerEvent<HTMLDivElement>) => {
      // Events keep their own pointer handling.
      if (event.button !== 0 || (event.target as HTMLElement).closest("[data-calendar-event-trigger], .calendar-event-action")) return;
      const anchor = slotAt(event.clientY, event.currentTarget);
      selecting.current = { anchor, pointerId: event.pointerId, startX: event.clientX, startY: event.clientY, pointerType: event.pointerType };
      setSelection({ dayIndex: 0, startMinutes: anchor, endMinutes: anchor + 60 });
      event.currentTarget.setPointerCapture?.(event.pointerId);
    },
    onPointerMove: (event: ReactPointerEvent<HTMLDivElement>) => {
      const drag = selecting.current;
      if (!drag || drag.pointerId !== event.pointerId) return;
      const current = slotAt(event.clientY, event.currentTarget);
      const range = eventRangeFromSlots(columnDay, drag.anchor, current, current !== drag.anchor);
      setSelection({ dayIndex: 0, startMinutes: range.startMinutes, endMinutes: range.endMinutes });
    },
    onPointerUp: (event: ReactPointerEvent<HTMLDivElement>) => {
      const drag = selecting.current;
      if (!drag || drag.pointerId !== event.pointerId) return;
      selecting.current = null;
      setSelection(null);
      // A horizontal touch swipe moves the day (useDaySwipe); it must not open the dialog.
      if (drag.pointerType === "touch" && Math.abs(event.clientX - drag.startX) >= TOUCH_SWIPE_THRESHOLD && Math.abs(event.clientX - drag.startX) > Math.abs(event.clientY - drag.startY) * 2) return;
      const current = slotAt(event.clientY, event.currentTarget);
      const range = eventRangeFromSlots(columnDay, drag.anchor, current, current !== drag.anchor);
      setNewEventRange({ start: range.start, end: range.end });
    },
    onPointerCancel: () => { selecting.current = null; setSelection(null); },
  }) : undefined;

  const mailSky = useWorkspaceBackdrop("mail");
  const sky = embedded ? null : mailSky;

  return (
    <aside id="mail-side-panel" className={`calendar-sidebar${canCreate ? "" : " calendar-sidebar-no-create"}`} aria-label="Schedule" ref={sidebarRef}>
      <header className="calendar-sidebar-header" data-sky={sky?.skyAttr}>
        {sky?.backdrop}
        <div className="calendar-sidebar-heading">
          {visibility ? (
            <span className="eyebrow">
              Calendar <span className="eyebrow-account" title={visibility.selectedAccountEmails.join(", ") || undefined}>· {visibility.label}</span>
              {visibility.hidden.length > 0 ? <HoverTooltip title="Turn on each hidden account's primary calendar"><button type="button" className="btn-link calendar-sidebar-show-all" onClick={() => showHiddenCalendarAccounts(calendarScope!.accounts, calendarScope!.calendars, calendarScope!.onToggle)}>Show All</button></HoverTooltip> : null}
            </span>
          ) : null}
          <h2>{new Intl.DateTimeFormat(undefined, {
            weekday: "short",
            month: "short",
            day: "numeric",
          }).format(date)}</h2>
        </div>
        <div className="calendar-sidebar-actions">
          <HoverTooltip label="Previous day" placement="bottom" shortcut="-"><button type="button" className="btn-icon" aria-label={`Previous Day (${formatShortcut("-")})`} onClick={() => moveDay(-1)}>
            <ChevronLeft size={ICON_SIZE.lg} />
          </button></HoverTooltip>
          <HoverTooltip label="Next day" placement="bottom" shortcut="="><button type="button" className="btn-icon" aria-label={`Next Day (${formatShortcut("=")})`} onClick={() => moveDay(1)}>
            <ChevronRight size={ICON_SIZE.lg} />
          </button></HoverTooltip>
          {!embedded ? (
            <button type="button" className="btn-icon" aria-label="Close Schedule" onClick={onClose}>
              <X size={ICON_SIZE.lg} />
            </button>
          ) : null}
        </div>
      </header>
      {allDayEvents.length > 0 || locations.length > 0 ? (
        <div className="calendar-all-day" aria-label="All-day events">
          <span>All day</span>
          <div>
            {locations.map((event) => (
              <WorkingLocationChip
                key={`${event.accountId}:${event.id}`}
                event={event}
                data-calendar-event-trigger
                aria-expanded={selectedEvent === event}
                aria-controls={selectedEvent === event ? "calendar-event-viewer" : undefined}
                onClick={() => setSelectedEvent((current) => current === event ? null : event)}
                style={calendarColorStyle(calendarColors, event.accountId, event.calendarId)}
              />
            ))}
            {allDayEvents.map((event) => {
              const eventKey = `${event.accountId}:${event.id}`;
              return (
                <button
                  type="button"
                  className="calendar-all-day-event"
                  key={eventKey}
                  data-calendar-event-trigger
                  data-response-status={event.responseStatus ?? undefined}
                  aria-expanded={selectedEvent === event}
                  aria-controls={selectedEvent === event ? "calendar-event-viewer" : undefined}
                  onClick={() => setSelectedEvent((current) => current === event ? null : event)}
                  style={calendarColorStyle(calendarColors, event.accountId, event.calendarId)}
                >
                  {event.title}
                </button>
              );
            })}
          </div>
        </div>
      ) : null}
      <div className="calendar-timezone">{timeZoneLabel(date)}</div>
      {!loading && error ? (
        <div className="calendar-error-notice" role="alert">
          <p>Calendar couldn’t be loaded. Try again or reconnect in Calendar Accounts.</p>
          <div>
            <button type="button" className="btn btn-sm" onClick={reload}>
              <RefreshCw size={ICON_SIZE.sm} /> Try Again
            </button>
            <button type="button" className="btn btn-sm" onClick={onOpenSettings}>Calendar Accounts</button>
          </div>
        </div>
      ) : null}
      <DayTimeGrid
        days={days}
        events={timedEvents}
        now={now}
        loading={loading}
        selectedEvent={selectedEvent}
        onToggleEvent={(event) => setSelectedEvent((current) => sameEvent(current, event) ? null : event)}
        preview={selection}
        scrollRef={gridRef}
        onScroll={(event) => saveCalendarScrollTop(event.currentTarget.scrollTop)}
        columnProps={columnProps}
        shortTimes
        showDayLabels={false}
        showTimeZone={false}
        scrollOverlay={!loading && !error && events.length === 0
          ? { top: <p className="calendar-grid-status">No events scheduled.</p> }
          : undefined}
      />
      {selectedEvent ? <EventViewer event={selectedEvent} onDismiss={() => setSelectedEvent(null)} onUpdated={setSelectedEvent} /> : null}
      {newEventRange && calendarScope ? <CreateCalendarEventDialog
        start={newEventRange.start}
        end={newEventRange.end}
        accounts={calendarScope.accounts}
        calendars={calendarScope.calendars}
        onClose={() => setNewEventRange(null)}
        onCreated={() => { setNewEventRange(null); revalidateScheduleCache(); reload(); }}
      /> : null}
    </aside>
  );
}
