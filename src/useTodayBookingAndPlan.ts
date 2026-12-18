import { useCallback, useMemo, useRef, useState } from "react";
import { isSameDay, startOfLocalDay } from "./calendarTime";
import { mailClient } from "./data/client";
import type { CalendarAccount, CalendarOption, DailyPlan, DailyPlanItem, ScheduleEvent, ThreadTask } from "./domain";
import { errorMessage } from "./errors";
import { addToDailyPlan, removeFromDailyPlan } from "./noteCapture";
import { changeNoteItem } from "./noteMutations";
import { TASK_BLOCK_MINUTES } from "./taskBooking";
import { bookBlock, nextFreeSlot, withinWorkingHours, type BlockTarget } from "./todayBooking";
import { isFinished, itemBlock, linkKey, type PlanCandidate, type PlanDragSource } from "./TodayPlan";
import type { WorkingHours } from "./todayInsights";
import type { TaskFormRequest } from "./useTaskActions";
import { useTaskBlockDrag } from "./useTaskBlockDrag";
import type { Notice } from "./useNotice";
import type { useCalendarSchedule } from "./useCalendarSchedule";
import { noteTaskParts } from "./useTodayViewModels";

type Schedule = ReturnType<typeof useCalendarSchedule>;

/**
 * Booking and daily-plan writes for Today: booking blocks at a time or in
 * the next free slot, adding and removing plan items, dragging cards onto
 * the day, and the completion writes behind the cards' checkboxes.
 */
export function useTodayBookingAndPlan({
  plan, planDate, reloadPlan, notice, setAnnouncement, onTasksChanged, onOpenNote, onOpenContact, onEditTask,
  tasks, applyTaskUpdate, bumpInboxRevision, calendarAccounts, calendars, workingHours,
  schedule, todaysEvents, now, panel, shownDay, removeStarredCandidate, onCreateTask,
}: {
  plan: DailyPlan | null;
  planDate: string;
  reloadPlan: () => Promise<void>;
  notice: (notice: Notice) => void;
  setAnnouncement: (message: string) => void;
  onTasksChanged(): void;
  onOpenNote?(noteId: string): void;
  onOpenContact(contactId: string): void;
  onEditTask(task: ThreadTask): void;
  tasks: ThreadTask[];
  applyTaskUpdate(updated: ThreadTask): void;
  bumpInboxRevision(): void;
  calendarAccounts: CalendarAccount[];
  calendars: CalendarOption[];
  workingHours: WorkingHours | null;
  schedule: Schedule | null;
  todaysEvents: ScheduleEvent[];
  now: Date;
  panel: "agenda" | "note";
  shownDay: Date;
  removeStarredCandidate(key: string): void;
  /** Opens the task editor for a new task, for a card that creates one on resolve. */
  onCreateTask?(request: TaskFormRequest): Promise<ThreadTask | null>;
}) {
  // Booking: Book takes the next free half hour today; a drop takes the slot under the pointer.
  const booking = useMemo(() => ({ accounts: calendarAccounts, calendars, onNotice: notice }), [calendarAccounts, calendars, notice]);
  const undoBooking = useCallback((undo: () => Promise<void>) => () => void undo().then(
    () => notice({ message: "Booked time removed" }),
    (reason: unknown) => notice({ message: errorMessage(reason) }),
  ), [notice]);
  // A drop is an explicit time, so it books wherever it lands, but says when that is outside working hours.
  const outsideHours = useCallback((start: Date) => withinWorkingHours(start, workingHours) === false ? " (outside working hours)" : "", [workingHours]);
  // Another day's booking names the day, since the schedule on screen may not be the one the person expects.
  const onOtherDay = useCallback((start: Date) => isSameDay(start, now) ? "" : ` on ${start.toLocaleDateString(undefined, { weekday: "short", month: "short", day: "numeric" })}`, [now]);
  const bookAt = useCallback(async (target: BlockTarget, start: Date) => {
    const booked = await bookBlock(target, start, booking);
    if (booked) notice({ message: `Booked ${booked.when}${onOtherDay(start)}${outsideHours(start)} for “${target.title}”`, undo: undoBooking(booked.undo) });
    return booked;
  }, [booking, notice, onOtherDay, outsideHours, undoBooking]);
  const bookNext = useCallback(async (target: BlockTarget) => {
    if (!schedule) { notice({ message: "Connect a calendar in Settings to book time" }); return; }
    // Unknown is not free: without today's schedule or working hours there is no free slot to offer.
    const known = schedule.error || schedule.loading ? null : todaysEvents;
    const start = nextFreeSlot(known, workingHours, new Date());
    if (start === "unknown") { notice({ message: "Today's calendar or working hours couldn't be read, so free time is unknown" }); return; }
    if (!start) { notice({ message: "No free half hour is left in today's working hours" }); return; }
    return bookAt(target, start);
  }, [schedule, todaysEvents, workingHours, notice, bookAt]);

  const openNoteAction = useMemo(() => plan && onOpenNote ? { label: "Open Note", run: () => onOpenNote(plan.noteId) } : undefined, [plan, onOpenNote]);
  const planWriteFailed = useCallback((reason: unknown) => notice({ message: errorMessage(reason), action: openNoteAction }), [notice, openNoteAction]);
  const addCandidate = useCallback(async (candidate: PlanCandidate) => {
    const resolved = await candidate.resolve();
    if (!resolved) return;
    try {
      const saved = await addToDailyPlan(planDate, [resolved.addition]);
      if (!saved.changed.length) { notice({ message: `“${resolved.title}” is already in today's plan` }); return; }
      notice({ message: `Added “${resolved.title}” to today's plan`, undo: () => void saved.undo().catch(planWriteFailed) });
    } catch (reason) {
      planWriteFailed(reason);
    } finally {
      void reloadPlan();
    }
  }, [planDate, notice, planWriteFailed, reloadPlan]);
  const removeItem = useCallback(async (item: DailyPlanItem) => {
    try {
      const saved = await removeFromDailyPlan(planDate, item.key);
      notice({ message: `Removed “${item.title}” from today's plan`, undo: () => void saved.undo().catch(planWriteFailed) });
    } catch (reason) {
      planWriteFailed(reason);
    } finally {
      void reloadPlan();
    }
  }, [planDate, notice, planWriteFailed, reloadPlan]);
  const planBookedCandidate = useCallback(async (resolved: NonNullable<Awaited<ReturnType<PlanCandidate["resolve"]>>>, booked: NonNullable<Awaited<ReturnType<typeof bookBlock>>>) => {
    try {
      const saved = await addToDailyPlan(planDate, [resolved.addition]);
      notice({
        message: `Booked ${booked.when}${outsideHours(new Date(booked.event.start))} for “${resolved.title}” and added it to today's plan`,
        undo: () => { undoBooking(booked.undo)(); if (saved.changed.length) void saved.undo().catch(planWriteFailed); },
      });
    } catch (reason) {
      notice({ message: `Booked ${booked.when} for “${resolved.title}”, but it couldn't be added to today's plan: ${errorMessage(reason)}`, undo: undoBooking(booked.undo), action: openNoteAction });
    } finally { void reloadPlan(); }
  }, [planDate, notice, outsideHours, undoBooking, planWriteFailed, openNoteAction, reloadPlan]);
  const scheduleCandidate = useCallback(async (candidate: PlanCandidate) => {
    const resolved = await candidate.resolve();
    if (!resolved) return;
    const booked = await bookNext(resolved.block);
    if (booked) await planBookedCandidate(resolved, booked);
  }, [bookNext, planBookedCandidate]);
  const dropOnDay = useCallback(async (source: PlanDragSource, day: Date, startMinutes: number) => {
    const start = new Date(day.getFullYear(), day.getMonth(), day.getDate(), 0, startMinutes);
    if (source.kind === "item") { await bookAt(itemBlock(source.item), start); return; }
    const resolved = await source.candidate.resolve();
    if (!resolved) return;
    const booked = await bookBlock(resolved.block, start, booking);
    if (!booked) return;
    // Only today's plan takes the item; a block on another day books the time and leaves the plan alone.
    if (isSameDay(start, now)) await planBookedCandidate(resolved, booked);
    else notice({ message: `Booked ${booked.when}${onOtherDay(start)}${outsideHours(start)} for “${resolved.title}”`, undo: undoBooking(booked.undo) });
  }, [bookAt, booking, notice, onOtherDay, outsideHours, undoBooking, planBookedCandidate, now]);
  const gridRef = useRef<HTMLDivElement>(null);
  const dayStart = startOfLocalDay(now).getTime();
  // Drops book on the day the schedule shows, today or later; a past day takes none.
  const shownDayStart = startOfLocalDay(shownDay).getTime();
  const canBookShownDay = panel === "agenda" && shownDayStart >= dayStart;
  const dragDays = useMemo(() => [new Date(shownDayStart)], [shownDayStart]);
  const drag = useTaskBlockDrag<PlanDragSource>({ gridRef, days: dragDays, blockMinutes: TASK_BLOCK_MINUTES, onDrop: (source, day, minutes) => { if (canBookShownDay) void dropOnDay(source, day, minutes); } });

  // A refused note change offers the note it was refused in.
  const openNoteFor = useCallback((item: DailyPlanItem) => { const parts = noteTaskParts(item.taskId); return parts && onOpenNote ? { label: "Open Note", run: () => onOpenNote(parts.noteId) } : undefined; }, [onOpenNote]);
  const togglePlanItem = useCallback(async (item: DailyPlanItem) => {
    const finished = isFinished(item);
    try {
      const note = noteTaskParts(item.taskId);
      if (note) {
        const expected = note.noteId === plan?.noteId ? plan.revision : (await mailClient.getNote(note.noteId))?.updatedAt ?? null;
        if (!expected) throw new Error("That note isn't on this device");
        await changeNoteItem(note.noteId, note.markerId, expected, { checked: !finished });
      } else if (item.taskId) {
        const updated = await mailClient.setTaskStatus(item.taskId, finished ? "open" : "completed");
        applyTaskUpdate(updated);
      }
      setAnnouncement(`${finished ? "Reopened" : "Completed"}: ${item.title}`);
      onTasksChanged();
      return !finished && item.taskId ? `task:${linkKey(item.taskId) ?? item.taskId}` : null;
    } catch (reason) {
      notice({ message: errorMessage(reason), action: openNoteFor(item) });
      return null;
    } finally {
      void reloadPlan();
    }
  }, [plan, notice, applyTaskUpdate, setAnnouncement, onTasksChanged, reloadPlan, openNoteFor]);
  const activatePlanItem = useCallback(async (item: DailyPlanItem) => {
    const parts = noteTaskParts(item.taskId);
    if (parts) { onOpenNote?.(parts.noteId); return; }
    if (item.kind === "contact") { if (item.contactId) onOpenContact(item.contactId); return; }
    if (!item.taskId) return;
    try {
      const task = tasks.find((candidate) => candidate.id === item.taskId) ?? (await mailClient.listTasks()).find((candidate) => candidate.id === item.taskId);
      if (task) onEditTask(task);
    } catch (reason) {
      setAnnouncement(errorMessage(reason));
    }
  }, [onOpenNote, onOpenContact, tasks, onEditTask, setAnnouncement]);

  const createForPlan = useCallback(async (request: TaskFormRequest) => {
    if (!onCreateTask) return null;
    const created = await onCreateTask(request);
    if (created) onTasksChanged();
    return created;
  }, [onCreateTask, onTasksChanged]);
  const completingEmails = useRef(new Set<string>());
  const [busyEmails, setBusyEmails] = useState(new Set<string>());
  const completeEmail = useCallback(async (key: string, save: () => Promise<ThreadTask | null>) => {
    if (completingEmails.current.has(key)) return null;
    completingEmails.current.add(key); setBusyEmails(new Set(completingEmails.current));
    try {
      const updated = await save();
      if (!updated) return null;
      applyTaskUpdate(updated);
      removeStarredCandidate(key);
      setAnnouncement(`Completed: ${updated.title}`);
      onTasksChanged(); bumpInboxRevision();
      return `task:${updated.id}`;
    } catch (reason) {
      notice({ message: errorMessage(reason) });
      return null;
    } finally {
      completingEmails.current.delete(key); setBusyEmails(new Set(completingEmails.current));
    }
  }, [applyTaskUpdate, removeStarredCandidate, setAnnouncement, onTasksChanged, bumpInboxRevision, notice]);
  const openCandidateTask = useCallback(async (taskId: string) => {
    const parts = noteTaskParts(taskId);
    if (parts) { onOpenNote?.(parts.noteId); return; }
    try {
      const task = tasks.find((candidate) => candidate.id === taskId) ?? (await mailClient.listTasks()).find((candidate) => candidate.id === taskId);
      if (task) onEditTask(task);
    } catch (reason) {
      setAnnouncement(errorMessage(reason));
    }
  }, [onOpenNote, tasks, onEditTask, setAnnouncement]);
  const setNoteTaskDone = useCallback(async (taskId: string | null | undefined, title: string, checked: boolean) => {
    const parts = noteTaskParts(taskId ?? null);
    if (!parts) return null;
    try {
      const note = await mailClient.getNote(parts.noteId);
      if (!note) throw new Error("That note isn't on this device");
      await changeNoteItem(parts.noteId, parts.markerId, note.updatedAt, { checked });
      setAnnouncement(`${checked ? "Completed" : "Reopened"}: ${title}`);
      onTasksChanged(); bumpInboxRevision();
      return checked && taskId ? `task:${linkKey(taskId) ?? taskId}` : null;
    } catch (reason) { notice({ message: errorMessage(reason) }); return null; }
  }, [notice, setAnnouncement, onTasksChanged, bumpInboxRevision]);
  const createStandaloneTask = useCallback(async (values: Omit<Parameters<typeof mailClient.createTask>[0], "accountId" | "threadId" | "subjectSnapshot">, taskAccount: string) => {
    const created = await mailClient.createTask({ ...values, accountId: taskAccount, threadId: null, subjectSnapshot: null });
    applyTaskUpdate(created);
    onTasksChanged();
    return created;
  }, [applyTaskUpdate, onTasksChanged]);

  return {
    bookAt, bookNext, addCandidate, removeItem, planBookedCandidate, scheduleCandidate, dropOnDay,
    drag, canBookShownDay, gridRef, togglePlanItem, activatePlanItem, setNoteTaskDone,
    completeEmail, busyEmails, openCandidateTask, createStandaloneTask, createForPlan,
  };
}
