import { useWorkspaceBackdrop } from "./TodayBackdrop";
import { EventNoteAction, EventNoteBacklinks } from "./NoteEntityContext";
import { RecordMeetingButton } from "./RecordMeetingButton";
import { EventRecordings } from "./EventRecordings";
import { readLocalStorage, writeLocalStorage, useLocalStorageState } from "./useLocalStorageState";
import { calendarAccountVisibility, calendarsForAccount, showHiddenCalendarAccounts } from "./calendarVisibility";
import { useWorkspaceCommands } from "./workspaceCommands";
import { WorkspaceContextRail } from "./WorkspaceContextRail";
import { WorkspaceRelatedContext } from "./WorkspaceRelatedContext";
import { ContextSectionHeader } from "./ContextSections";
import { CalendarAgenda } from "./CalendarAgenda";
import { BookedTask, CalendarTasks, useAccountTasks } from "./CalendarTasks";
import { calendarRange, CALENDAR_RANGES, CALENDAR_RANGE_KEY, readCalendarRange, rangeForEvent, type CalendarRangeMode } from "./calendarRange";
import { CalendarDays, ChevronDown, ChevronLeft, ChevronRight, ClipboardList, Mail, Plus } from "lucide-react";
import { meetingEventReference } from "./meetingNoteEntry";
import { isPreparable, preparationKey, type MeetingPreparationHost } from "./meetingPrep";
import { useCallback, useEffect, useEffectEvent, useId, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type RefObject } from "react";
import { EventViewer, eventCalendarLabel } from "./CalendarSidebar";
import { HoverTooltip } from "./AppChrome";
import {
  HOUR_HEIGHT,
  addDays,
  formatEventTime,
  isSameDay,
  occursOnDay,
  startOfLocalDay,
} from "./calendarTime";
import { useEventSourceThread } from "./useEventSourceThread";
import { useCalendarSchedule } from "./useCalendarSchedule";
import { revalidateScheduleCache } from "./calendarScheduleCache";
import { CreateCalendarEventDialog } from "./CreateCalendarEventDialog";
import { CalendarColorRow } from "./CalendarColorMenu";
import { calendarColorStyle, useCalendarColors } from "./calendarColors";
import { mailClient } from "./data/client";
import type { CalendarAccount, CalendarOption, EventChangeScope, ScheduleEvent, ThreadTask } from "./domain";
import { errorMessage } from "./errors";
import { CalendarGoToDate } from "./CalendarGoToDate";
import { useDrawerDismiss } from "./useDrawerDismiss";
import { ICON_SIZE } from "./iconSizes";
import { bookedTaskFor, defaultEventCalendar, openTasksFor, showCalendar, TASK_BLOCK_MINUTES, taskBlockRequest, writableCalendars } from "./taskBooking";
import type { Notice } from "./useNotice";
import { formatShortcut } from "./shortcutLabels";
import { DayTimeGrid, eventRangeFromSlots, sameEvent, slotAt, type DayGridPreview } from "./DayTimeGrid";
import { useTaskBlockDrag } from "./useTaskBlockDrag";
import { buildRescheduleRequest, canDragCalendarEvent, eventDurationMs, formatMovedWhen, needsMoveConfirmation } from "./calendarEventMove";
import { useCalendarEventDrag } from "./useCalendarEventDrag";
import { ConfirmMoveEventDialog } from "./ConfirmMoveEventDialog";
import { TaskDragChip } from "./TaskDragChip";

export const WEEK_SCROLL_TOP_KEY = "threestrands.calendarWeek.scrollTop";
/** Calendar accounts collapsed in the week view's calendar list, remembered on this device. */
export const COLLAPSED_CALENDAR_ACCOUNTS_KEY = "threestrands.calendarWeek.collapsedAccounts";
const DEFAULT_WEEK_SCROLL_TOP = 7 * HOUR_HEIGHT;
const MAX_WEEK_SCROLL_TOP = 24 * HOUR_HEIGHT;
/** How often the "now" indicator re-renders, in milliseconds. */
const NOW_TICK_MS = 60_000;

function readWeekScrollTop(): number {
  return readLocalStorage(WEEK_SCROLL_TOP_KEY, (stored) => {
    const saved = stored === null || stored.trim() === "" ? Number.NaN : Number(stored);
    return Number.isFinite(saved) && saved >= 0 && saved <= MAX_WEEK_SCROLL_TOP ? saved : DEFAULT_WEEK_SCROLL_TOP;
  }, DEFAULT_WEEK_SCROLL_TOP);
}

function saveWeekScrollTop(scrollTop: number): void {
  if (!Number.isFinite(scrollTop) || scrollTop < 0 || scrollTop > MAX_WEEK_SCROLL_TOP) return;
  writeLocalStorage(WEEK_SCROLL_TOP_KEY, String(scrollTop));
}

const serializeAccounts = (accounts: ReadonlySet<string>) => JSON.stringify([...accounts]);

function readCollapsedCalendarAccounts(): Set<string> {
  return readLocalStorage(COLLAPSED_CALENDAR_ACCOUNTS_KEY, (raw) => {
    const stored: unknown = JSON.parse(raw ?? "[]");
    return new Set(Array.isArray(stored) ? stored.filter((email): email is string => typeof email === "string") : []);
  }, new Set<string>());
}

function monthTitle(date: Date): string {
  return new Intl.DateTimeFormat(undefined, { month: "long", year: "numeric" }).format(date);
}

function CalendarList({
  accounts,
  calendars,
  onToggle,
  onAdd,
}: {
  accounts: CalendarAccount[];
  calendars: CalendarOption[];
  onToggle(accountId: string, calendarId: string, selected: boolean): void;
  onAdd(): void;
}) {
  const [collapsed, setCollapsed] = useLocalStorageState<Set<string>>(COLLAPSED_CALENDAR_ACCOUNTS_KEY, readCollapsedCalendarAccounts, serializeAccounts);
  const { hidden } = calendarAccountVisibility(accounts, calendars);
  return (
    <section className="calendar-list">
      <header>
        <CalendarDays size={ICON_SIZE.lg} />
        <h3>Calendars</h3>
        <HoverTooltip title="Add calendar account"><button type="button" className="btn-icon btn-icon-sm" aria-label="Add Calendar Account" onClick={onAdd}><Plus size={ICON_SIZE.sm} /></button></HoverTooltip>
      </header>
      {accounts.length === 0 ? <p className="calendar-list-empty">No calendar accounts connected.</p> : null}
      {hidden.length > 0 ? (
        <p className="calendar-list-hidden">
          {hidden.length === 1 ? "1 account hidden" : `${hidden.length} accounts hidden`}
          <HoverTooltip title="Turn on each hidden account's primary calendar"><button type="button" className="btn-link" onClick={() => showHiddenCalendarAccounts(accounts, calendars, onToggle)}>Show All</button></HoverTooltip>
        </p>
      ) : null}
      {accounts.map((account) => {
        const accountCalendars = calendarsForAccount(account.email, calendars);
        const open = !collapsed.has(account.email);
        return (
          <div className="calendar-list-account" key={account.email}>
            <button
              type="button"
              className="calendar-list-account-toggle"
              aria-expanded={open}
              onClick={() => setCollapsed((current) => {
                const next = new Set(current);
                if (next.has(account.email)) next.delete(account.email);
                else next.add(account.email);
                return next;
              })}
            >
              <span>{account.email}</span>
              <ChevronLeft size={ICON_SIZE.md} className={open ? "calendar-list-chevron-open" : "calendar-list-chevron"} />
            </button>
            {open ? accountCalendars.map((calendar) => (
              <CalendarColorRow key={calendar.id} accountId={account.email} calendarId={calendar.id} calendarName={calendar.name}>
                <label>
                  <input
                    type="checkbox"
                    checked={calendar.selected}
                    onChange={(event) => onToggle(account.email, calendar.id, event.target.checked)}
                  />
                  <span>{calendar.name}</span>
                </label>
              </CalendarColorRow>
            )) : null}
          </div>
        );
      })}
    </section>
  );
}

export type CalendarWorkspaceSnapshot = { selected: ScheduleEvent | null; initialEvent: ScheduleEvent | null | undefined; mode: CalendarRangeMode; navigationOpen: boolean };

export function CalendarWeekView({
  anchor,
  initialEvent,
  createEventRequested = false,
  onCreateEventRequestHandled,
  onAnchorChange,
  accounts,
  calendars,
  onToggleCalendar,
  onAddCalendarAccount,
  onOpenSettings,
  onCreated,
  mailAccountIds = [],
  ownAccountEmails = [...accounts.map(({ email }) => email), ...mailAccountIds],
  taskAccountIds,
  onOpenThread = () => {},
  onOpenNote,
  onAddNote,
  onSelectedEventChange,
  taskRefreshKey = 0,
  onTasksChanged,
  onEditTask,
  onNotice,
  active = true,
  session,
  preparation,
}: {
  session?: RefObject<CalendarWorkspaceSnapshot | null>;
  /** Meeting preparation in the event details: which meeting is being
   * prepared, and the view to show for it. */
  preparation?: MeetingPreparationHost;
  createEventRequested?: boolean;
  onCreateEventRequestHandled?(): void;
  /** Changes whenever tasks change elsewhere, to reload Open tasks. */
  taskRefreshKey?: number;
  onTasksChanged?(): void;
  /** Opens the task editor, from the task an event books time for. */
  onEditTask?(task: ThreadTask): void;
  /** Says a task block was booked, with Undo, or why it was not. */
  onNotice?(notice: Notice): void;
  active?: boolean;
  mailAccountIds?: string[];
  /** All local account addresses, including those outside the active Mail scope. */
  ownAccountEmails?: readonly string[];
  /** Accounts whose tasks the Open tasks rail shows: mail and calendar owners. Defaults to `mailAccountIds`. */
  taskAccountIds?: string[];
  onOpenThread?(id: string): void;
  onOpenNote?(id: string): void;
  /** Add Note for an event: its line in that day's note. */
  onAddNote?(event: ScheduleEvent): void;
  /** Reports the event whose details are open, for commands that act on it. */
  onSelectedEventChange?(event: ScheduleEvent | null): void;
  anchor: Date;
  /** Opens these event details when arriving from a conversation. */
  initialEvent?: ScheduleEvent | null;
  onAnchorChange(date: Date): void;
  accounts: CalendarAccount[];
  calendars: CalendarOption[];
  onToggleCalendar(accountId: string, calendarId: string, selected: boolean): void;
  onAddCalendarAccount(): void;
  onOpenSettings(): void;
  onCreated?(): void;
}) {
  const [selectedEvent, setSelectedEvent] = useState<ScheduleEvent | null>(() => session?.current?.initialEvent===initialEvent ? session?.current?.selected ?? initialEvent ?? null : initialEvent ?? null);
  const sourceThreadId = useEventSourceThread(selectedEvent?.sourceMessageId, mailAccountIds);
  const [mode, setMode] = useState<CalendarRangeMode>(() => session?.current?.initialEvent===initialEvent && session?.current ? session.current.mode : initialEvent ? rangeForEvent(initialEvent, readCalendarRange()) : readCalendarRange());
  const [navigationOpen, setNavigationOpen] = useState(session?.current?.navigationOpen ?? false);
  const [goToDateOpen, setGoToDateOpen] = useState(false);
  const goToDateTrigger = useRef<HTMLButtonElement>(null);
  const goToDateId = useId();
  const navigationToggle = useRef<HTMLButtonElement>(null);
  const navigationDismiss = useDrawerDismiss(navigationOpen, setNavigationOpen, navigationToggle);
  const eventTrigger = useRef<HTMLButtonElement | null>(null);
  const focusAgendaDetails = useRef(false);
  const [newEventRange, setNewEventRange] = useState<{ start: Date; end: Date; task?: ThreadTask } | null>(null);
  const [selectionPreview, setSelectionPreview] = useState<DayGridPreview | null>(null);
  const [pendingMove, setPendingMove] = useState<{ original: ScheduleEvent; start: string; end: string } | null>(null);
  const [pendingConfirmation, setPendingConfirmation] = useState<{ event: ScheduleEvent; start: Date; end: Date } | null>(null);
  const dragRef = useRef<{ dayIndex: number; anchor: number; pointerId: number } | null>(null);
  const [now, setNow] = useState(() => new Date());
  const gridRef = useRef<HTMLDivElement>(null);
  const calendarColors = useCalendarColors();

  const range = useMemo(() => calendarRange(anchor, mode), [anchor, mode]);
  const weekStart = range.start;
  const days = range.days;
  const today = startOfLocalDay(now);
  const todayVisible = days.some((day) => isSameDay(day, today));
  // The week merges every connected calendar account, so name the scope like the mail "All accounts" view.
  const visibility = calendarAccountVisibility(accounts, calendars);
  const { selectedAccountEmails, label: accountScope } = visibility;
  const showsHiddenCount = visibility.total > 1 && visibility.hidden.length > 0;

  const { events, loading, error, reload, refresh } = useCalendarSchedule({
    timeMin: weekStart.toISOString(),
    timeMax: range.end.toISOString(),
    timeZone: Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC",
  }, range.step);

  useEffect(() => { setSelectedEvent((current) => current && days.some((day) => occursOnDay(current, day)) ? current : null); }, [days]);
  const reportSelection = useEffectEvent((event: ScheduleEvent | null) => onSelectedEventChange?.(event));
  useEffect(() => { reportSelection(selectedEvent); }, [selectedEvent]);
  useEffect(() => () => reportSelection(null), []);
  const restoredInitial=useRef(session?.current?.initialEvent===initialEvent && !!session?.current);
  useEffect(() => { if (restoredInitial.current) { restoredInitial.current=false; return; } if (initialEvent) { setMode(rangeForEvent(initialEvent, readCalendarRange())); setSelectedEvent(initialEvent); } }, [initialEvent]);
  useEffect(() => { if (!loading) setSelectedEvent((current) => current ? events.find((event) => sameEvent(current, event)) ?? (initialEvent && sameEvent(current, initialEvent) ? current : null) : null); }, [events, loading, initialEvent]);

  useEffect(() => {
    if (selectedEvent && focusAgendaDetails.current) {
      focusAgendaDetails.current = false;
      document.getElementById("calendar-event-viewer")?.focus();
    }
  }, [selectedEvent]);

  const prepareButton = useRef<HTMLButtonElement | null>(null);
  const preparingSelected = Boolean(preparation && selectedEvent && preparation.key !== null && preparation.key === preparationKey(selectedEvent));
  const closePreparation = () => {
    preparation?.onChange(null);
    requestAnimationFrame(() => prepareButton.current?.focus());
  };
  useWorkspaceCommands("calendar", { ...(preparingSelected ? { "meetings.closePrepare": closePreparation } : {}) }, active);
  const openAgendaEvent = (event: ScheduleEvent) => {
    focusAgendaDetails.current = true;
    eventTrigger.current = null;
    if (!todayVisible) {
      // A weekend agenda remains available even when the preferred grid is Workweek.
      if (mode === "workweek" && [0, 6].includes(today.getDay())) setMode("day");
      onAnchorChange(today);
    }
    setSelectedEvent(event);
    if (!event.allDay && gridRef.current) {
      const start = new Date(event.start);
      const minutes = isSameDay(start, today) ? start.getHours() * 60 + start.getMinutes() : 0;
      gridRef.current.scrollTop = Math.max(0, minutes / 60 * HOUR_HEIGHT - gridRef.current.clientHeight / 2);
    }
  };

  useEffect(() => {
    if (gridRef.current) gridRef.current.scrollTop = readWeekScrollTop();
  }, []);

  useEffect(() => {
    if (!initialEvent || initialEvent.allDay || !gridRef.current) return;
    const start = new Date(initialEvent.start);
    const minutes = start.getHours() * 60 + start.getMinutes();
    gridRef.current.scrollTop = Math.max(0, minutes / 60 * HOUR_HEIGHT - gridRef.current.clientHeight / 2);
  }, [initialEvent]);

  useEffect(() => {
    const timer = window.setInterval(() => setNow(new Date()), NOW_TICK_MS);
    return () => window.clearInterval(timer);
  }, []);

  const moveWeek = useCallback((offset: number) => {
    const next = addDays(anchor, offset * range.step);
    onAnchorChange(next);
  }, [anchor, onAnchorChange, range.step]);

  const openGoToDate = useCallback(() => setGoToDateOpen(true), []);

  const goToToday = useCallback(() => {
    const target = startOfLocalDay(new Date());
    onAnchorChange(target);
  }, [onAnchorChange]);

  const newEventAtAnchor = useCallback(() => {
    const day = startOfLocalDay(anchor);
    const minutes = isSameDay(day, now) ? Math.min(Math.ceil((now.getHours() * 60 + now.getMinutes()) / 60) * 60, 23 * 60) : 9 * 60;
    const range = eventRangeFromSlots(day, minutes, minutes, false);
    setNewEventRange({ start: range.start, end: range.end });
  }, [anchor, now]);

  useEffect(() => {
    if (!active || !createEventRequested) return;
    newEventAtAnchor();
    onCreateEventRequestHandled?.();
  }, [active, createEventRequested, newEventAtAnchor, onCreateEventRequestHandled]);

  useWorkspaceCommands("calendar", { "calendar.new": newEventAtAnchor, "calendar.goToday": goToToday, "calendar.goToDate": openGoToDate }, active);

  const finishSelection = (day: Date, dayIndex: number, column: HTMLElement, clientY: number, pointerId: number) => {
    const drag = dragRef.current;
    if (!drag || drag.dayIndex !== dayIndex || drag.pointerId !== pointerId) return;
    const current = slotAt(clientY, column);
    const range = eventRangeFromSlots(day, drag.anchor, current, current !== drag.anchor);
    dragRef.current = null;
    setSelectionPreview(null);
    setSelectedEvent(null);
    setNewEventRange({ start: range.start, end: range.end });
  };

  const effectiveTaskAccountIds = taskAccountIds ?? mailAccountIds;
  const { tasks: accountTasks, loading: tasksLoading, error: tasksError, reload: reloadTasks } = useAccountTasks(effectiveTaskAccountIds, taskRefreshKey);
  const openTasks = openTasksFor(accountTasks, effectiveTaskAccountIds, { includeNoteTasks: true });
  const bookedTask = selectedEvent ? bookedTaskFor(selectedEvent, accountTasks) : undefined;
  const tasksChanged = () => { reloadTasks(); onTasksChanged?.(); };

  const bookTask = async (task: ThreadTask, day: Date, startMinutes: number) => {
    const calendar = defaultEventCalendar(writableCalendars(accounts, calendars), task.accountId);
    if (!calendar) {
      onNotice?.({ message: "Connect a Google Calendar account with event access to book time for tasks" });
      return;
    }
    try {
      await showCalendar(calendar, calendars);
      const created = await mailClient.createCalendarEvent(taskBlockRequest(task, calendar, new Date(day.getFullYear(), day.getMonth(), day.getDate(), 0, startMinutes)));
      revalidateScheduleCache();
      onCreated?.();
      const when = `${new Intl.DateTimeFormat(undefined, { weekday: "short" }).format(new Date(created.start))} ${formatEventTime(created)}`;
      onNotice?.({ message: `Booked ${when} for “${task.title}”`, undo: () => void (async () => {
        try {
          await mailClient.deleteCalendarEvent(created);
          revalidateScheduleCache();
          onNotice?.({ message: "Booked time removed" });
        } catch (reason) {
          onNotice?.({ message: errorMessage(reason) });
        }
      })() });
    } catch (reason) {
      onNotice?.({ message: errorMessage(reason) });
    }
  };

  const taskDrag = useTaskBlockDrag<ThreadTask>({
    gridRef,
    days,
    blockMinutes: TASK_BLOCK_MINUTES,
    onDrop: (task, day, startMinutes) => void bookTask(task, day, startMinutes),
  });

  const commitEventMove = useCallback(async (
    event: ScheduleEvent,
    start: Date,
    end: Date,
    scope: EventChangeScope,
    options: { optimistic: boolean; allowUndo: boolean },
  ) => {
    if (options.optimistic) {
      setPendingMove({ original: event, start: start.toISOString(), end: end.toISOString() });
    }
    try {
      const saved = await mailClient.updateCalendarEvent(buildRescheduleRequest(event, start, end, scope));
      setPendingMove(null);
      if (scope === "series") {
        revalidateScheduleCache();
        setSelectedEvent((current) => sameEvent(current, event) ? null : current);
        onNotice?.({ message: `Moved “${event.title}” series to ${formatMovedWhen(event, start, end)}` });
      } else {
        revalidateScheduleCache(saved);
        setSelectedEvent((current) => sameEvent(current, event) ? saved : current);
        onNotice?.({
          message: `Moved “${event.title}” to ${formatMovedWhen(saved, new Date(saved.start), new Date(saved.end))}`,
          ...(options.allowUndo ? {
            undo: () => void (async () => {
              try {
                const restored = await mailClient.updateCalendarEvent(
                  buildRescheduleRequest(saved, new Date(event.start), new Date(event.end), "instance"),
                );
                revalidateScheduleCache(restored);
                setSelectedEvent((current) => sameEvent(current, saved) ? restored : current);
                onNotice?.({ message: `Moved “${event.title}” back` });
              } catch (reason) {
                onNotice?.({ message: errorMessage(reason) });
              }
            })(),
          } : {}),
        });
      }
    } catch (reason) {
      setPendingMove(null);
      if (options.optimistic) {
        onNotice?.({ message: errorMessage(reason) });
      } else {
        throw reason;
      }
    }
  }, [onNotice]);

  const eventDrag = useCalendarEventDrag({
    gridRef,
    days,
    anchor,
    disabled: Boolean(taskDrag.draggingId || pendingMove || pendingConfirmation),
    onNavigate: moveWeek,
    onRestoreAnchor: onAnchorChange,
    onDrop: (event, target) => {
      if (needsMoveConfirmation(event)) {
        setPendingConfirmation({ event, start: target.start, end: target.end });
      } else {
        void commitEventMove(event, target.start, target.end, "instance", { optimistic: true, allowUndo: true });
      }
    },
    onRejectPast: () => {
      onNotice?.({ message: "Meetings can only be moved to a future time." });
    },
  });

  const displayEvents = useMemo(() => {
    if (!pendingMove) return events;
    const moved: ScheduleEvent = { ...pendingMove.original, start: pendingMove.start, end: pendingMove.end };
    const exists = events.some((event) => sameEvent(pendingMove.original, event));
    if (exists) {
      return events.map((event) => sameEvent(pendingMove.original, event) ? moved : event);
    }
    return days.some((day) => occursOnDay(moved, day)) ? [...events, moved] : events;
  }, [events, pendingMove, days]);

  const eventPreview = useMemo<DayGridPreview | null>(() => {
    if (eventDrag.preview && eventDrag.draggingEvent) {
      return {
        ...eventDrag.preview,
        style: calendarColorStyle(calendarColors, eventDrag.draggingEvent.accountId, eventDrag.draggingEvent.calendarId),
      };
    }
    if (pendingConfirmation) {
      const dayIndex = days.findIndex((day) => isSameDay(day, pendingConfirmation.start));
      if (dayIndex >= 0) {
        const startMinutes = pendingConfirmation.start.getHours() * 60 + pendingConfirmation.start.getMinutes();
        const durationMinutes = Math.max(15, Math.round(eventDurationMs(pendingConfirmation.event) / 60_000));
        return {
          dayIndex,
          startMinutes,
          endMinutes: Math.min(24 * 60, startMinutes + durationMinutes),
          label: pendingConfirmation.event.title,
          detail: formatEventTime({
            ...pendingConfirmation.event,
            start: pendingConfirmation.start.toISOString(),
            end: pendingConfirmation.end.toISOString(),
            allDay: false,
          }),
          style: calendarColorStyle(calendarColors, pendingConfirmation.event.accountId, pendingConfirmation.event.calendarId),
        };
      }
    }
    return null;
  }, [eventDrag.preview, eventDrag.draggingEvent, pendingConfirmation, days, calendarColors]);

  /** Opens New Event for the task, at the next half hour on the shown day. */
  const scheduleTask = (task: ThreadTask) => {
    if (taskDrag.clickSuppressed()) return;
    const day = startOfLocalDay(anchor);
    const minutes = isSameDay(day, now)
      ? Math.min(Math.ceil((now.getHours() * 60 + now.getMinutes()) / TASK_BLOCK_MINUTES) * TASK_BLOCK_MINUTES, 24 * 60 - TASK_BLOCK_MINUTES)
      : 9 * 60;
    const start = new Date(day.getFullYear(), day.getMonth(), day.getDate(), 0, minutes);
    setSelectedEvent(null);
    setNewEventRange({ start, end: new Date(start.getTime() + TASK_BLOCK_MINUTES * 60_000), task });
  };

  const selectDate = useCallback((date: Date) => {
    const target = startOfLocalDay(date);
    onAnchorChange(target);
  }, [onAnchorChange]);

  // Calendar week navigation is centralized via workspace commands (calendar.nextWeek/previousWeek),
  // not window listeners (DESIGN: central command registry).
  useWorkspaceCommands("calendar", {
    "calendar.nextWeek": () => { if (active) moveWeek(1); },
    "calendar.previousWeek": () => { if (active) moveWeek(-1); },
  }, active);

  const snapshot=useRef<CalendarWorkspaceSnapshot | null>(null);
  snapshot.current={selected:selectedEvent,initialEvent,mode,navigationOpen};
  useLayoutEffect(() => () => { if (session) session.current=snapshot.current; }, [session]);
  const sky = useWorkspaceBackdrop("calendar", now);

  return (
    <section className={`calendar-week${taskDrag.draggingId ? " calendar-week-task-drag" : ""}${eventDrag.draggingEvent ? " calendar-week-event-drag" : ""}`} aria-label="Calendar week" style={{ "--calendar-day-count": days.length } as CSSProperties}>
      <header className="calendar-week-header" data-sky={sky.skyAttr}>
        {sky.backdrop}
        <div className="calendar-week-heading">
          <span className="eyebrow">Calendar <span className="eyebrow-account" title={selectedAccountEmails.join(", ") || undefined}>· {accountScope}</span></span>
          <div className="calendar-go-to-date-anchor">
            {/* The tooltip wraps the heading so its text stays out of the heading's name. */}
            <HoverTooltip label="Go to date" shortcut="Shift+t" placement="bottom">
              <h1>
                <button ref={goToDateTrigger} type="button" className="calendar-month-title" aria-haspopup="dialog" aria-expanded={goToDateOpen} aria-controls={goToDateOpen ? goToDateId : undefined} aria-keyshortcuts="Shift+T" onClick={() => setGoToDateOpen((open) => !open)}>
                  {monthTitle(weekStart)}
                  <ChevronDown size={ICON_SIZE.sm} aria-hidden="true" />
                </button>
              </h1>
            </HoverTooltip>
            {goToDateOpen ? <CalendarGoToDate id={goToDateId} anchor={anchor} weekStart={0} triggerRef={goToDateTrigger} onSelect={selectDate} onClose={() => setGoToDateOpen(false)} /> : null}
          </div>
          <p className="calendar-visible-range">{weekStart.toLocaleDateString(undefined, { month: "short", day: "numeric" })}{days.length > 1 ? ` – ${days.at(-1)!.toLocaleDateString(undefined, { month: "short", day: "numeric" })}` : ""}</p>
        </div>
        <div className="calendar-week-controls">
          <div className="segmented" role="group" aria-label="Calendar Range">{CALENDAR_RANGES.map((item) => <button key={item.value} type="button" className="segment" aria-pressed={mode === item.value} onClick={() => { setMode(item.value); writeLocalStorage(CALENDAR_RANGE_KEY,item.value); }}>{item.label}</button>)}</div>
          <button ref={navigationToggle} type="button" className="btn" aria-expanded={navigationOpen} aria-label={showsHiddenCount ? `Calendars, ${visibility.shown} of ${visibility.total} accounts shown` : undefined} onClick={() => setNavigationOpen((value) => !value)}><CalendarDays size={ICON_SIZE.sm} />Calendars{showsHiddenCount ? <span className="calendar-shown-count" aria-hidden="true">{visibility.shown}/{visibility.total}</span> : null}</button>
          <button type="button" className="btn" title={`Today (${formatShortcut("t")})`} aria-keyshortcuts="t" onClick={goToToday}>Today</button>
          <div className="calendar-week-nav">
            <HoverTooltip label={`Previous ${mode === "week" || mode === "workweek" ? "week" : "range"}`} shortcut="-"><button type="button" className="btn-icon" data-calendar-nav="prev" aria-label={`Previous ${mode === "week" || mode === "workweek" ? "Week" : "Range"} (${formatShortcut("-")})`} onClick={() => moveWeek(-1)}><ChevronLeft size={ICON_SIZE.lg} /></button></HoverTooltip>
            <HoverTooltip label={`Next ${mode === "week" || mode === "workweek" ? "week" : "range"}`} shortcut="="><button type="button" className="btn-icon" data-calendar-nav="next" aria-label={`Next ${mode === "week" || mode === "workweek" ? "Week" : "Range"} (${formatShortcut("=")})`} onClick={() => moveWeek(1)}><ChevronRight size={ICON_SIZE.lg} /></button></HoverTooltip>
          </div>
          <button type="button" className="btn" title={`New event (${formatShortcut("b")}, ${formatShortcut("Shift+n")})`} aria-keyshortcuts="b Shift+N" onClick={newEventAtAnchor}><Plus size={ICON_SIZE.md} />New Event…</button>
        </div>
      </header>
      <div className="calendar-week-body">
        <div className="calendar-week-main">
        {!loading && !error && accounts.length === 0 ? (
          <div className="notice" role="status">
            <span>No calendar accounts connected.</span>
            <button type="button" className="btn btn-sm btn-primary" onClick={onOpenSettings}>Connect Google Calendar</button>
          </div>
        ) : null}
        {error ? (
          <div className="calendar-error-notice" role="alert">
            <p>Calendar couldn’t be loaded. Try again or reconnect in Calendar Accounts.</p>
            <div>
              <button type="button" className="btn btn-sm" onClick={reload}>Try Again</button>
              <button type="button" className="btn btn-sm" onClick={onOpenSettings}>Calendar Accounts</button>
            </div>
          </div>
        ) : null}
        <DayTimeGrid
          days={days}
          events={displayEvents}
          now={now}
          loading={loading}
          selectedEvent={selectedEvent}
          onToggleEvent={(event, trigger) => { if (eventDrag.clickSuppressed()) return; eventTrigger.current=trigger; setSelectedEvent((current) => sameEvent(current,event) ? null : event); }}
          onOpenEventContext={(event) => { setSelectedEvent(event); window.dispatchEvent(new CustomEvent("threestrands:focus-context", { detail: "Meeting context" })); }}
          preview={eventPreview ?? taskDrag.preview ?? selectionPreview}
          isEventDraggable={canDragCalendarEvent}
          draggingEvent={eventDrag.draggingEvent ?? pendingConfirmation?.event ?? null}
          movingEvent={pendingMove?.original ?? null}
          onEventPointerDown={eventDrag.startDrag}
          scrollRef={gridRef}
          onScroll={(event) => saveWeekScrollTop(event.currentTarget.scrollTop)}
          timeZoneAt={anchor}
          columnProps={(day, dayIndex) => ({
            "aria-label": `Create event on ${new Intl.DateTimeFormat(undefined, { dateStyle: "full" }).format(day)}`,
            onPointerDown: (event) => {
              if (event.button !== 0 || eventDrag.draggingEvent || taskDrag.draggingId || pendingConfirmation || (event.target as HTMLElement).closest("[data-calendar-event-trigger]")) return;
              const anchor = slotAt(event.clientY, event.currentTarget);
              dragRef.current = { dayIndex, anchor, pointerId: event.pointerId };
              setSelectionPreview({ dayIndex, startMinutes: anchor, endMinutes: anchor + 60 });
              event.currentTarget.setPointerCapture?.(event.pointerId);
            },
            onPointerMove: (event) => {
              const drag = dragRef.current;
              if (!drag || drag.dayIndex !== dayIndex || drag.pointerId !== event.pointerId) return;
              const current = slotAt(event.clientY, event.currentTarget);
              const range = eventRangeFromSlots(day, drag.anchor, current, current !== drag.anchor);
              setSelectionPreview({ dayIndex, startMinutes: range.startMinutes, endMinutes: range.endMinutes });
            },
            onPointerUp: (event) => finishSelection(day, dayIndex, event.currentTarget, event.clientY, event.pointerId),
            onPointerCancel: () => { dragRef.current = null; setSelectionPreview(null); },
          })}
        />
        <TaskDragChip
          title={eventDrag.draggingEvent && !eventDrag.preview ? eventDrag.draggingEvent.title : null}
          pointerRef={eventDrag.pointerRef}
          onPointer={eventDrag.onPointer}
        />
        {pendingConfirmation ? <ConfirmMoveEventDialog
          event={pendingConfirmation.event}
          start={pendingConfirmation.start}
          end={pendingConfirmation.end}
          onClose={() => setPendingConfirmation(null)}
          onConfirm={async (scope) => {
            const { event, start, end } = pendingConfirmation;
            await commitEventMove(event, start, end, scope, { optimistic: false, allowUndo: false });
            setPendingConfirmation(null);
          }}
        /> : null}
        {newEventRange ? <CreateCalendarEventDialog
          start={newEventRange.start}
          end={newEventRange.end}
          accounts={accounts}
          calendars={calendars}
          initialTitle={newEventRange.task?.title}
          sourceTask={newEventRange.task}
          onClose={() => setNewEventRange(null)}
          onCreated={(event) => { setNewEventRange(null); setSelectedEvent(event); revalidateScheduleCache(); onCreated?.(); }}
        /> : null}
      </div>
      {navigationOpen ? <aside ref={navigationDismiss.drawer} className="calendar-week-side workspace-calendar-navigation" aria-label="Calendars">
        <CalendarList
          accounts={accounts}
          calendars={calendars}
          onToggle={onToggleCalendar}
          onAdd={onAddCalendarAccount}
        />
      </aside> : null}
      <WorkspaceContextRail label="Meeting context" pane="calendar" active={active} onReturn={() => (eventTrigger.current?.isConnected ? eventTrigger.current : gridRef.current)?.focus()}>
        {selectedEvent ? <>
          <ContextSectionHeader title="Event details" icon={<CalendarDays size={ICON_SIZE.md} />}
            actions={<>
              {preparation && isPreparable(selectedEvent) ? <button ref={prepareButton} type="button" className="btn-icon btn-icon-sm" aria-label="Prepare" title="Prepare" aria-pressed={preparingSelected}
                onClick={() => preparation.onChange(preparingSelected ? null : preparationKey(selectedEvent))}><ClipboardList size={ICON_SIZE.sm} aria-hidden="true" /></button> : null}
              {sourceThreadId ? <button type="button" className="btn-icon btn-icon-sm" aria-label="Open Source Email" title="Open Source Email" onClick={() => onOpenThread(sourceThreadId)}><Mail size={ICON_SIZE.sm} aria-hidden="true" /></button> : null}
              {onAddNote && isPreparable(selectedEvent) ? <EventNoteAction key={`${selectedEvent.accountId}:${selectedEvent.calendarId}:${selectedEvent.id}`} occurrence={meetingEventReference(selectedEvent)!} onActivate={() => onAddNote(selectedEvent)} /> : null}
              {isPreparable(selectedEvent) ? <RecordMeetingButton key={`record:${selectedEvent.accountId}:${selectedEvent.calendarId}:${selectedEvent.id}`} event={selectedEvent} /> : null}
            </>} />
          <EventViewer key={`${selectedEvent.accountId}:${selectedEvent.calendarId}:${selectedEvent.id}`} embedded event={selectedEvent} calendarLabel={eventCalendarLabel(selectedEvent, calendars) ?? selectedEvent.accountId} onDismiss={() => {
            setSelectedEvent(null);
            if (!eventTrigger.current) document.getElementById("workspace-Meeting-context")?.focus();
          }} onUpdated={setSelectedEvent} />
          {bookedTask ? <BookedTask task={bookedTask} onChanged={tasksChanged} onEditTask={onEditTask} /> : null}
          {preparingSelected ? preparation!.render(selectedEvent, closePreparation) : <>
            {meetingEventReference(selectedEvent) ? <EventNoteBacklinks occurrence={meetingEventReference(selectedEvent)!} onOpenNote={onOpenNote} /> : null}
            {meetingEventReference(selectedEvent) ? <EventRecordings occurrence={meetingEventReference(selectedEvent)!} /> : null}
            <WorkspaceRelatedContext target={{ kind: "meeting", event: selectedEvent }} accountIds={mailAccountIds} onOpenThread={onOpenThread} />
          </>}
        </> : <>
          <CalendarAgenda today={today} calendars={calendars} onOpenEvent={openAgendaEvent} onAddNote={onAddNote}
            compactAccountEmails={ownAccountEmails}
            schedule={todayVisible ? { events, loading, error, reload, refresh } : undefined} />
          <CalendarTasks
            tasks={openTasks}
            loading={tasksLoading}
            error={tasksError}
            reload={reloadTasks}
            events={events}
            now={now}
            multipleAccounts={new Set(effectiveTaskAccountIds).size > 1}
            draggingTaskId={taskDrag.draggingId}
            onSchedule={scheduleTask}
            onDragStart={(task, event) => { if (!eventDrag.draggingEvent) taskDrag.startDrag(task, event); }}
            onChanged={tasksChanged}
            onNotice={onNotice}
          />
        </>}
      </WorkspaceContextRail>
      </div>
    </section>
  );
}
