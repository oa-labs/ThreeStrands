import { AccountScopeChip } from "./AccountScope";
import { CalendarDays, ChevronLeft, ChevronRight, ListChecks, Mail, NotebookPen, Plus } from "lucide-react";
import { meetingEventReference } from "./meetingNoteEntry";
import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { isPreparable, meetingsToPrepare, preparationKey, readinessByKey, readinessSummary } from "./meetingPrep";
import { useMeetingReadiness } from "./useMeetingPreparation";
import { useWorkspaceCommands } from "./workspaceCommands";
import type { Notice } from "./useNotice";
import { isWorkingLocation } from "./WorkingLocation";
import { CalendarAgenda } from "./CalendarAgenda";
import { ContextSection } from "./ContextSections";
import type { Account, CalendarAccount, CalendarOption, CommitmentReply, ScheduleEvent, ThreadTask } from "./domain";
import { agendaEventsFor, isDeclined, isPastEvent } from "./agendaEvents";
import { addDays, dateInputValue, eventDate, isSameDay, startOfLocalDay } from "./calendarTime";
import { ICON_SIZE } from "./iconSizes";
import { useWorkspaceBackdrop } from "./TodayBackdrop";
import { useCalendarSchedule } from "./useCalendarSchedule";
import { todayTarget } from "./noteDrafts";
import { bookedTaskFor } from "./taskBooking";
import { isTaskOwnerAccount, taskOwnerAccounts } from "./taskAccounts";
import type { WorkingHours } from "./todayInsights";
import { usePlanSourcePage } from "./usePlanSourcePage";
import type { TaskFormRequest } from "./useTaskActions";
import { useDailyPlan } from "./useDailyPlan";
import { useTodayCompletedNotes } from "./useTodayCompletedNotes";
import { useDoneOnDay } from "./useDoneOnDay";
import { useTodayCompletionTransition } from "./useTodayCompletionTransition";
import { DoneCard } from "./DoneCard";
import { activeDayChoice, clearDayChoice, localDay, readDayChoice, writeDayChoice, type DayChoice } from "./todayDayChoice";
import { TaskDragChip } from "./TaskDragChip";
import { PlanningInbox, readInboxFilter, type InboxFilter, type PlanningInboxHandle } from "./PlanningInbox";
import { TodayDayView } from "./TodayDayView";
import { EventNoteAction } from "./NoteEntityContext";
import { RecordMeetingButton } from "./RecordMeetingButton";
import { recordOffer } from "./recordingPolicy";
import { useRecording } from "./recordingContext";
import { usePullToRefresh } from "./usePullToRefresh";
import { PullToRefreshStatus } from "./PullToRefreshStatus";
import { CreateCalendarEventDialog } from "./CreateCalendarEventDialog";
import { revalidateScheduleCache } from "./calendarScheduleCache";
import { TaskEditorDialog } from "./TaskEditorDialog";
import { TodayDailyNote, type TodayDailyNoteHandle } from "./TodayDailyNote";
import { readLocalStorage, useLocalStorageState } from "./useLocalStorageState";
import { formatShortcut } from "./shortcutLabels";
import { useTodaySources } from "./useTodaySources";
import { useTodayBookingAndPlan } from "./useTodayBookingAndPlan";
import { useTodayViewModels } from "./useTodayViewModels";

type Schedule = ReturnType<typeof useCalendarSchedule>;

export type TodayWorkspaceProps = {
  /** The mail account in view, or null for all accounts; scopes mail and tasks. */
  accountId: string | null;
  /** How many mail accounts are configured; the account in view is named only when there is more than one. */
  mailAccountCount?: number;
  /** Changes when mail syncs, so the unread list is read again. */
  refreshKey: string;
  taskRefreshKey: number;
  calendarConnected: boolean;
  calendars: CalendarOption[];
  /** Connected calendar accounts, for where a booked block can go. */
  calendarAccounts?: CalendarAccount[];
  onOpenThread(threadId: string): void;
  onOpenMessage?(threadId: string, messageId: string): void;
  onDraftCommitmentReply?(reply: CommitmentReply): void;
  onDraftCommitmentFollowUp?(task: ThreadTask): void;
  /** Opens a message for a planning item: a task's (linked, so sending finishes it) or a contact's (to the contact, unlinked). */
  onWriteEmail?(request: WriteEmailRequest): void;
  cachedCommitmentAi?: boolean;
  onOpenEvent(event: ScheduleEvent): void;
  /** Add Note for an event: its line in that day's note. */
  onAddNote?(event: ScheduleEvent): void;
  onEditTask(task: ThreadTask): void;
  onTasksChanged(): void;
  onOpenCalendar(day: Date): void;
  onEventCreated?(): void;
  onOpenContact(contactId: string): void;
  /** Opens a note, such as today's note when a plan write was refused. */
  onOpenNote?(noteId: string): void;
  onOpenEntity?(href: string): Promise<void>;
  /** Says what a plan change or booking did, with Undo. */
  onNotice?(notice: Notice): void;
  /** The default availability profile's working hours, which bound Book's free time; unknown without them. */
  workingHours?: WorkingHours | null;
  /** Opens the task editor for a new task, resolving with the task once saved, or null when cancelled. */
  onCreateTask?(request: TaskFormRequest): Promise<ThreadTask | null>;
  /** Opens Settings → Calendar Accounts so the user can connect a calendar. */
  onOpenCalendarSettings?(): void;
  mailAccounts?: readonly Account[];
  /** The Getting Started card, shown above the planning inbox for a calendar-only user. */
  onboarding?: ReactNode;
};

/** What Write Email starts from: a mail or standalone task, or a Keep in Touch contact's address. */
export type WriteEmailRequest = { kind: "task"; task: ThreadTask } | { kind: "contact"; address: string };

export function TodayWorkspace(props: TodayWorkspaceProps) {
  const [now, setNow] = useState(() => new Date());
  useEffect(() => {
    const timer = window.setInterval(() => setNow(new Date()), 60_000);
    return () => window.clearInterval(timer);
  }, []);
  const start = startOfLocalDay(now);
  const today = dateInputValue(start);
  // The picked day outlives leaving Today for another workspace, but not the day it was picked on.
  const [choice, setChoice] = useState<DayChoice | null>(() => readDayChoice(today));
  const active = activeDayChoice(choice, today);
  useEffect(() => {
    if (choice && !active && choice.chosenOn !== today) { clearDayChoice(); setChoice(null); }
  }, [choice, active, today]);
  const chosenDay = active ? localDay(active.day) : null;
  const changeDay = useCallback((next: Date | null) => {
    const picked = next && dateInputValue(next) !== today ? dateInputValue(next) : null;
    if (!picked) { clearDayChoice(); setChoice(null); return; }
    const stored = { chosenOn: today, day: picked };
    writeDayChoice(stored); setChoice(stored);
  }, [today]);
  const day = chosenDay ?? start;
  return props.calendarConnected
    ? <ScheduledToday {...props} now={now} day={day} onChangeDay={changeDay} />
    : <TodayLayout {...props} now={now} schedule={null} scheduleDay={day} onChangeDay={changeDay} />;
}

function ScheduledToday({ now, day, onChangeDay, ...props }: TodayWorkspaceProps & { now: Date; day: Date; onChangeDay(day: Date | null): void }) {
  const start = startOfLocalDay(now);
  const showingToday = isSameDay(day, start);
  const timeZone = Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC";
  const schedule = useCalendarSchedule({ timeMin: start.toISOString(), timeMax: addDays(start, 1).toISOString(), timeZone });
  const otherDay = useCalendarSchedule({ timeMin: day.toISOString(), timeMax: addDays(day, 1).toISOString(), timeZone }, false, !showingToday);
  return <TodayLayout {...props} now={now} schedule={schedule} displaySchedule={showingToday ? schedule : otherDay} scheduleDay={day} onChangeDay={onChangeDay} />;
}

function TodayLayout({
  accountId, mailAccountCount = 1, refreshKey, taskRefreshKey, calendars, calendarAccounts = [], now, schedule,
  displaySchedule = schedule, scheduleDay, onChangeDay,
  onOpenThread, onOpenMessage, onDraftCommitmentReply, onDraftCommitmentFollowUp, onWriteEmail, cachedCommitmentAi = false,
  onOpenEvent, onAddNote, onEditTask, onTasksChanged, onOpenCalendar, onOpenCalendarSettings, onEventCreated, onOpenContact,
  onOpenNote, onOpenEntity, onNotice, workingHours = null, onCreateTask, mailAccounts, onboarding,
}: TodayWorkspaceProps & {
  now: Date;
  schedule: Schedule | null;
  displaySchedule?: Schedule | null;
  scheduleDay?: Date;
  onChangeDay?(day: Date | null): void;
}) {
  const shownDay = scheduleDay ?? now;
  const showingToday = isSameDay(shownDay, now);
  const [panel, setPanel] = useLocalStorageState<"agenda" | "note">("threestrands.today.panel", () => readLocalStorage("threestrands.today.panel", (raw) => raw === "note" ? "note" : "agenda", "agenda"));
  const [noteVisited, setNoteVisited] = useState(panel === "note");
  const dailyNote = useRef<TodayDailyNoteHandle>(null);
  const inboxRef = useRef<PlanningInboxHandle>(null);
  const [inboxSelected, setInboxSelected] = useState(false);
  const agendaPanel = useRef<HTMLDivElement>(null);
  const notePanel = useRef<HTMLDivElement>(null);
  const [noteStatusSlot, setNoteStatusSlot] = useState<HTMLDivElement | null>(null);
  const focusShownPanel = useRef(false);
  // Switching never focuses a control. Focus moves only when it sat inside the panel being hidden, so it is not lost.
  const selectPanel = (next: "agenda" | "note") => {
    if (next === panel) return;
    if (next === "note") {
      setNoteVisited(true);
      inboxRef.current?.clearSelection();
      setInboxSelected(false);
    }
    const hiding = (panel === "agenda" ? agendaPanel : notePanel).current;
    focusShownPanel.current = Boolean(hiding?.contains(document.activeElement));
    setPanel(next);
  };
  useEffect(() => {
    if (!focusShownPanel.current) return;
    focusShownPanel.current = false;
    (panel === "agenda" ? agendaPanel : notePanel).current?.focus();
  }, [panel]);
  const otherPanel = panel === "agenda" ? "note" : "agenda";
  const otherName = otherPanel === "note" ? "Daily Note" : "Agenda";

  const pageRef = useRef<HTMLElement>(null);
  const completion = useTodayCompletionTransition(pageRef, `${accountId}:${dateInputValue(shownDay)}`, showingToday);
  const planDate = todayTarget(now).date;
  const [inboxFilter, setInboxFilter] = useState(readInboxFilter);
  const { plan, error: planError, reload: reloadPlan } = useDailyPlan(planDate, `${refreshKey}:${taskRefreshKey}`);
  const reloadSchedule = schedule?.refresh;
  const reloadShownSchedule = showingToday ? undefined : displaySchedule?.refresh;
  const {
    mail, tasks, loadedTasks, completedTasks, reconnect, hasKeepInTouchContacts, openPromises, promises, dismissed, setDismissed,
    loadingSources, sourceErrors, announcement, setAnnouncement, currentReplies, inboxRefreshKey,
    refreshToday, trackPromise, applyTaskUpdate, toggleDone, bumpInboxRevision, inboxRevision,
  } = useTodaySources({
    accountId, refreshKey, taskRefreshKey, cachedCommitmentAi, inboxFilter, planRevision: plan?.revision ?? "",
    reloadPlan, reloadSchedule, reloadShownSchedule, onTasksChanged, onEditTask,
  });
  const pull = usePullToRefresh(pageRef, refreshToday);

  const recording = useRecording();
  const notice = useCallback((next: Notice) => { if (onNotice) onNotice(next); else setAnnouncement(next.message); }, [onNotice, setAnnouncement]);

  const starredPage = usePlanSourcePage(planDate, "starredMail", accountId, inboxRefreshKey, true);
  const notesPage = usePlanSourcePage(planDate, "notes", null, inboxRefreshKey, true);
  const shownDate = dateInputValue(shownDay);
  const doneShown = startOfLocalDay(shownDay).getTime() <= startOfLocalDay(now).getTime();
  const completedNotes = useTodayCompletedNotes(shownDate, String(inboxRevision), doneShown);
  const doneOnDay = useDoneOnDay(shownDay, accountId, inboxRefreshKey, doneShown);

  const everyEventToday = agendaEventsFor(schedule?.events ?? [], now, calendars);
  // A working location is not a meeting, so no view of the day lists it as an event.
  const todaysEvents = everyEventToday.filter((event) => !isWorkingLocation(event));
  const shownEvents = showingToday ? todaysEvents : agendaEventsFor(displaySchedule?.events ?? [], shownDay, calendars).filter((event) => !isWorkingLocation(event));
  // Meeting preparation lives with the linked note. Event titles open Calendar;
  // note actions and the Prepare shortcut open the meeting's note.
  const sky = useWorkspaceBackdrop("today", now);
  const next = nextMeeting(shownEvents, now);
  const meetings = shownEvents.filter((event) => isPreparable(event) && !isDeclined(event));
  const chooseEvent = (event: ScheduleEvent) => onOpenEvent(event);
  // What is ready for each meeting still ahead, shown on the day view and the agenda.
  const ahead = meetingsToPrepare(shownEvents, now);
  // The hook keys its request by the references' content, so a new array each render doesn't reload.
  const readiness = useMeetingReadiness(ahead.flatMap((event) => { const reference = meetingEventReference(event); return reference ? [reference] : []; }), `${refreshKey}:${taskRefreshKey}`);
  const readinessRows = readinessByKey(readiness.rows);
  const readinessOf = (event: ScheduleEvent) => {
    const key = ahead.includes(event) ? preparationKey(event) : null;
    return key ? { key, row: readinessRows.get(key) } : null;
  };
  // With no mail account, meeting rows ask for one instead of a choice of accounts.
  // The mail account list decides when it is given; the count covers callers that omit it.
  const noMailAccounts = mailAccounts ? mailAccounts.length === 0 : mailAccountCount === 0;
  const describeReadiness = (event: ScheduleEvent) => {
    const found = readinessOf(event);
    return found?.row ? readinessSummary(found.row, noMailAccounts) : null;
  };
  // Finished events dim without selecting a preparation panel in Today.
  const state = (event: ScheduleEvent) => ({
    past: isPastEvent(event, now),
    selected: false,
  });

  const booking = useTodayBookingAndPlan({
    plan, planDate, reloadPlan, notice, setAnnouncement, onTasksChanged, onOpenNote, onOpenContact, onEditTask,
    tasks, applyTaskUpdate, bumpInboxRevision, calendarAccounts, calendars, workingHours,
    schedule, todaysEvents, now, panel, shownDay, removeStarredCandidate: starredPage.remove, onCreateTask,
  });
  const { drag, canBookShownDay, gridRef, createStandaloneTask } = booking;
  const { unreadFromAttendees, inboxEntries, commitmentEntries, doneEntries } = useTodayViewModels({
    mail, shownEvents, now, tasks, completedTasks, completedNotes, doneOnDay, plan, planDate,
    accountId, mailAccountCount, inboxFilter, shownDate, showingToday, doneShown,
    todaysEvents, starredPage, notesPage, openPromises, promises, reconnect, dismissed, setDismissed, currentReplies,
    completion, toggleDone, trackPromise, bookNext: booking.bookNext, addCandidate: booking.addCandidate,
    removeItem: booking.removeItem, scheduleCandidate: booking.scheduleCandidate, togglePlanItem: booking.togglePlanItem,
    activatePlanItem: booking.activatePlanItem, setNoteTaskDone: booking.setNoteTaskDone, completeEmail: booking.completeEmail,
    busyEmails: booking.busyEmails, openCandidateTask: booking.openCandidateTask, createForPlan: booking.createForPlan,
    notice, onOpenThread, onOpenMessage, onOpenEvent, onEditTask, onOpenContact, onOpenNote,
    onDraftCommitmentReply, onDraftCommitmentFollowUp, onWriteEmail,
  });

  const decorateEvent = (event: ScheduleEvent) => {
    if (!isPreparable(event)) return state(event);
    const found = readinessOf(event);
    const unread = unreadFromAttendees.get(event) ?? 0;
    const row = found?.row;
    const hasNote = Boolean(row?.hasOccurrenceNote);
    const commitments = row?.openCommitments ?? 0;
    // Visible at a glance: a note mark, open commitments, and unread mail from attendees, each with its count.
    const marks = [
      hasNote ? <NotebookPen key="note" size={ICON_SIZE.xs} /> : null,
      commitments ? <span key="commitments" className="calendar-event-mark-count" title="Open commitments"><ListChecks size={ICON_SIZE.xs} />{commitments}</span> : null,
      unread ? <span key="unread" className="calendar-event-mark-count" title="Unread from attendees"><Mail size={ICON_SIZE.xs} />{unread}</span> : null,
    ].filter(Boolean);
    return {
      action: (recording.enabled && recordOffer(recording.status, event, now) !== null) || (onAddNote && meetingEventReference(event)) ? <>
        <RecordMeetingButton event={event} labelSuffix={event.title} />
        {onAddNote && meetingEventReference(event) ? <EventNoteAction occurrence={meetingEventReference(event)!} labelSuffix={event.title} onActivate={() => onAddNote(event)} /> : null}
      </> : null,
      rowKey: `meeting:${preparationKey(event)}`,
      description: [row ? readinessSummary(row, noMailAccounts) : null, unread ? `${unread} unread from attendees` : null].filter(Boolean).join(" · ") || null,
      mark: !onAddNote && marks.length ? <>{marks}</> : null,
      ...state(event),
    };
  };
  // The plan and the day view cover every account; these sources follow the account in view, and say so beside the tabs.
  const scope = mailAccountCount > 1 ? accountId ?? "All accounts" : undefined;
  const doneErrors = { tasks: sourceErrors.tasks, noteTasks: completedNotes.error, ...doneOnDay.errors };
  const doneTitle = showingToday ? "Done Today" : "Done";
  const inboxPages = (filter: InboxFilter) => (filter === "contacts" || filter === "commitments") ? [] : filter === "emails" ? [starredPage] : filter === "meetings" ? [notesPage] : filter === "tasks" ? [notesPage, starredPage] : [notesPage, starredPage];
  const inboxUnavailable = (filter: InboxFilter) => Boolean((filter === "commitments" && currentReplies?.error) || planError
    || ((filter === "all" || filter === "tasks" || filter === "commitments") && sourceErrors.tasks)
    || ((filter === "all" || filter === "emails" || filter === "commitments") && sourceErrors.promises)
    || ((filter === "all" || filter === "contacts") && sourceErrors.contacts)
    || inboxPages(filter).some((page) => page.error));
  const inboxStatus = (filter: InboxFilter) => <>
    {planError ? <p className="form-error" role="alert">{planError}</p> : null}
    {(filter === "all" || filter === "tasks" || filter === "commitments") && sourceErrors.tasks ? <p className="form-error" role="alert">Tasks: {sourceErrors.tasks}</p> : null}
    {(filter === "all" || filter === "emails" || filter === "commitments") && sourceErrors.promises ? <p className="form-error" role="alert">Promises: {sourceErrors.promises}</p> : null}
    {(filter === "all" || filter === "contacts") && sourceErrors.contacts ? <p className="form-error" role="alert">Contacts: {sourceErrors.contacts}</p> : null}
    {filter === "commitments" && currentReplies?.error ? <p className="form-error" role="alert">Reply suggestions: {currentReplies.error}</p> : null}
    {inboxPages(filter).map((page, index) => page.error ? <p key={index} className="form-error" role="alert">{page.error}</p> : null)}
  </>;

  /** The editor, opened with a title typed in the inline field when no single account can take the task. */
  const [addingTask, setAddingTask] = useState<string | null>(null);
  const [newEventRange, setNewEventRange] = useState<{ start: Date; end: Date } | null>(null);
  const taskAccounts = taskOwnerAccounts(mailAccounts ?? [], calendarAccounts);
  const scopedTaskAccount = accountId ? taskAccounts.find((owner) => owner.toLowerCase() === accountId.toLowerCase()) : undefined;
  const defaultTaskAccount = scopedTaskAccount ?? (taskAccounts.length === 1 ? taskAccounts[0] : undefined);
  const startNewEvent = () => {
    const start = new Date(shownDay);
    const current = new Date();
    const hour = isSameDay(start, current) ? Math.min(current.getHours() + (current.getMinutes() ? 1 : 0), 23) : 9;
    start.setHours(hour, 0, 0, 0);
    setNewEventRange({ start, end: new Date(start.getTime() + 60 * 60_000) });
  };
  const canCreateEvents = Boolean(schedule) && calendarAccounts.some((account) => account.status === "connected");
  const canPrepareMeeting = Boolean(onAddNote && (next || ahead[0] || meetings[0]));
  useWorkspaceCommands("today", {
    "today.nextView": () => selectPanel(otherPanel),
    "today.previousView": () => selectPanel(otherPanel),
    ...(panel === "note" && !inboxSelected ? { "today.write": () => dailyNote.current?.focus() } : {}),
    "today.previousDay": () => onChangeDay?.(addDays(shownDay, -1)),
    "today.nextDay": () => onChangeDay?.(addDays(shownDay, 1)),
    "today.goToday": () => onChangeDay?.(null),
    ...(canCreateEvents ? { "today.newEvent": startNewEvent } : {}),
    ...(canPrepareMeeting ? {
      "meetings.prepare": () => {
        const focused = document.activeElement instanceof HTMLElement ? document.activeElement.closest("[data-row-key]")?.getAttribute("data-row-key") : null;
        const target = meetings.find((event) => focused === `meeting:${preparationKey(event)}`) ?? next ?? ahead[0] ?? meetings[0];
        if (target) onAddNote?.(target);
      },
    } : {}),
  });

  return <section ref={pageRef} className="today-workspace" data-backdrop={sky.enabled ? sky.phase : undefined} aria-label="Today" aria-busy={pull.refreshing}>
    <div className="today-page today-page-planning">
    <PullToRefreshStatus {...pull} />
    <header className="today-header" data-sky={sky.skyAttr}>
      {sky.backdrop}
      <div className="today-heading">
        <span className="eyebrow">
          {now.toLocaleDateString(undefined, { weekday: "long", month: "long", day: "numeric" })}
          {mailAccountCount > 1 ? <AccountScopeChip accountId={accountId} /> : null}
        </span>
        <h1>Plan Your Day</h1>
      </div>
    </header>
    <div className="today-columns">
      <div className="today-column today-stack">
      {onboarding}
      <div className="today-work">
        <PlanningInbox ref={inboxRef} hasContacts={hasKeepInTouchContacts ?? true} onSelectionChange={setInboxSelected} onAddTask={taskAccounts.length ? async (title) => {
          if (!defaultTaskAccount) { setAddingTask(title); return; }
          await createStandaloneTask({ title, kind: "action", dueKind: "none", dueValue: null }, defaultTaskAccount);
          setAnnouncement(`Task added: ${title}`);
        } : undefined} entries={inboxEntries} commitments={commitmentEntries} onFilterChange={setInboxFilter} scope={scope} status={inboxStatus} unavailable={inboxUnavailable}
          loading={(filter) => loadingSources || (filter === "commitments" && currentReplies === null) || inboxPages(filter).some((page) => page.loading)}
          hasMore={(filter) => inboxPages(filter).some((page) => Boolean(page.next))}
          onLoadMore={(filter) => { for (const page of inboxPages(filter)) if (page.next) void page.loadMore(); }} drag={{ startDrag: drag.startDrag, clickSuppressed: drag.clickSuppressed, draggingId: drag.draggingId, enabled: canBookShownDay }} />
      </div>
      {doneShown ? <div className="today-work today-done-card">
        <DoneCard title={doneTitle} today={showingToday} dayLabel={showingToday ? undefined : shownDay.toLocaleDateString(undefined, { weekday: "short", month: "short", day: "numeric" })}
          entries={doneEntries} errors={doneErrors} loading={doneOnDay.loading || (loadingSources && loadedTasks === null)} />
      </div> : null}
      </div>
      <div className="today-column today-time" role="group" aria-label="Day Planning">
        <div className="today-panel-heading">
          <div className="today-panel-title">
            <h2>{panel === "agenda" ? <CalendarDays size={ICON_SIZE.md} aria-hidden="true" /> : <NotebookPen size={ICON_SIZE.md} aria-hidden="true" />}{panel === "agenda" ? "Agenda" : "Daily Note"}</h2>
          </div>
          <div className="today-schedule-actions">
            <div ref={setNoteStatusSlot} hidden={panel !== "note"} />
            {panel === "agenda" ? <button type="button" className="btn-link" onClick={() => onOpenCalendar(shownDay)}>Open Calendar</button>
              : onOpenNote ? <button type="button" className="btn-link" onClick={() => void dailyNote.current?.openInNotes()}>Open in Notes</button> : null}
          </div>
        </div>
        <div className="today-schedule-navigation">
          <div className="today-schedule-actions" role="group" aria-label="Schedule Date">
            <button type="button" className="btn btn-sm" aria-label="Previous Day" aria-keyshortcuts="-" onClick={() => onChangeDay?.(addDays(shownDay, -1))}><ChevronLeft size={ICON_SIZE.sm} aria-hidden="true" /></button>
            <button type="button" className="btn btn-sm" aria-keyshortcuts="t" title={`Go to today (${formatShortcut("t")})`} onClick={() => onChangeDay?.(null)}>Today</button>
            <button type="button" className="btn btn-sm" aria-label="Next Day" aria-keyshortcuts="=" onClick={() => onChangeDay?.(addDays(shownDay, 1))}><ChevronRight size={ICON_SIZE.sm} aria-hidden="true" /></button>
            {panel === "agenda" && canCreateEvents ? <button type="button" className="btn btn-sm" aria-label="New Event" aria-keyshortcuts="b" title={`New event (${formatShortcut("b")})`} onClick={startNewEvent}><Plus size={ICON_SIZE.sm} aria-hidden="true" /></button> : null}
          </div>
          {/* Keep controls on the left for every day. The page heading already names today. */}
          <span className={showingToday ? "sr-only" : undefined} aria-live="polite">{shownDay.toLocaleDateString(undefined, { weekday: "long", month: "long", day: "numeric", year: "numeric" })}</span>
          <button type="button" className="today-panel-switch" data-mailbox-tab-shortcut aria-keyshortcuts="Tab" aria-label={`Switch to ${otherName}`} onClick={() => selectPanel(otherPanel)}>
            <kbd aria-hidden="true">{formatShortcut("Tab")}</kbd> for {otherName}
          </button>
        </div>
        <div ref={agendaPanel} role="region" aria-label="Agenda" data-mailbox-tab-shortcut className="today-panel-content today-agenda-panel" hidden={panel !== "agenda"} tabIndex={0}>
        {displaySchedule ? <>
          <TaskDragChip title={drag.draggingTitle} pointerRef={drag.pointerRef} onPointer={drag.onPointer} />
          <TodayDayView events={shownEvents} day={showingToday ? undefined : shownDay} now={now} loading={displaySchedule.loading} error={displaySchedule.error} onRetry={displaySchedule.reload}
            selectedEvent={null} onChooseEvent={chooseEvent} eventDecoration={decorateEvent}
            gridRef={gridRef} preview={drag.preview} dragging={drag.draggingId !== null} workingHours={workingHours} onCreateEvent={canCreateEvents ? setNewEventRange : undefined} />
          {/* Below Today's breakpoint the agenda list takes the day view's place (a container query in CSS). */}
          <div className="today-agenda-fallback">
            {/* The page heading already names today, so its agenda leaves the date out. */}
            <CalendarAgenda pullToRefresh={false} today={shownDay} day={showingToday ? "today" : "chosen"} now={now} showDate={false} workingLocation={null} markConflicts calendars={calendars} schedule={displaySchedule} onOpenEvent={chooseEvent} taskFor={(event) => bookedTaskFor(event, [...tasks, ...completedTasks])} onOpenTask={onEditTask} onAddNote={onAddNote} onPrepare={onAddNote} selectedKey={null} describe={describeReadiness} />
          </div>
        </>
          : <ContextSection id="calendar-agenda" title="Today's agenda" rows={[]}
            footer={<p className="context-status">Connect a calendar in Settings to see today's agenda here.{onOpenCalendarSettings ? <> <button type="button" className="btn-link" onClick={onOpenCalendarSettings}>Connect Google Calendar</button></> : null}</p>} />}
        </div>
        <div ref={notePanel} role="region" aria-label="Daily Note" data-mailbox-tab-shortcut className="today-panel-content" hidden={panel !== "note"} tabIndex={-1}>
          {noteVisited ? <TodayDailyNote key={dateInputValue(shownDay)} ref={dailyNote} date={dateInputValue(shownDay)} active={panel === "note"} statusSlot={noteStatusSlot}
            onLeave={() => notePanel.current?.focus()} onOpenNote={onOpenNote} onOpenEntity={onOpenEntity} /> : null}
        </div>
      </div>
    </div>
    </div>
    <p className="sr-only" aria-live="polite">{announcement}</p>
    {addingTask !== null ? <TaskEditorDialog
      initial={{ title: addingTask }}
      accountId={defaultTaskAccount}
      accountOptions={defaultTaskAccount ? undefined : taskAccounts}
      onClose={() => setAddingTask(null)}
      onSubmit={async (values, selectedAccount) => {
        const taskAccount = defaultTaskAccount ?? selectedAccount;
        if (!taskAccount || !isTaskOwnerAccount(taskAccounts, taskAccount)) throw new Error("Choose a connected account for this task");
        await createStandaloneTask(values, taskAccount);
        setAddingTask(null);
        notice({ message: "Task added" });
      }}
    /> : null}
    {newEventRange ? <CreateCalendarEventDialog
      start={newEventRange.start}
      end={newEventRange.end}
      accounts={calendarAccounts}
      calendars={calendars}
      onClose={() => setNewEventRange(null)}
      onCreated={(event) => {
        revalidateScheduleCache(event);
        setNewEventRange(null);
        onEventCreated?.();
        notice({ message: "Event added" });
      }}
    /> : null}
  </section>;
}

/** The timed meeting under way, or else the next one to start today; declined ones are skipped. */
export function nextMeeting(events: readonly ScheduleEvent[], now: Date): ScheduleEvent | null {
  return events
    .filter((event) => !event.allDay && !isDeclined(event) && new Date(event.end).getTime() > now.getTime())
    .sort((left, right) => eventDate(left).getTime() - eventDate(right).getTime())[0] ?? null;
}
