import { CalendarPlus, ContactRound, ListPlus, Mail, NotebookPen, Send, Star, X } from "lucide-react";
import { useCallback, useMemo, type Dispatch, type ReactNode, type SetStateAction } from "react";
import { formatClockTime, isDeclined } from "./agendaEvents";
import { HoverTooltip } from "./AppChrome";
import { dateInputValue, eventDate, formatEventDate, startOfLocalDay } from "./calendarTime";
import { formatCompactDate } from "./dateFormatting";
import { planItemKey } from "./dailyPlan";
import { mailClient } from "./data/client";
import type { CommitmentReply, ContactProfile, DailyPlan, DailyPlanItem, OpenPromise, PlanCandidate as SourceCandidate, PlanSourceKind, ScheduleEvent, ThreadTask, TodayMail } from "./domain";
import { DoneByEmail } from "./DoneByEmail";
import { uniqueDoneEntries, type DoneEntry } from "./DoneCard";
import { parseAddress } from "./emailAddress";
import { ICON_SIZE } from "./iconSizes";
import { describeDue } from "./keepInTouch";
import { normalizeContactAddress, type NoteReference } from "./noteEntities";
import { dismissPromise, promiseRecipients } from "./openPromises";
import { interleaveInboxCategories, uniqueInboxEntries, type InboxCategory, type InboxEntry, type InboxFilter } from "./PlanningInbox";
import { bookedSource } from "./taskBooking";
import { formatDue, isActiveTaskStatus, isOverdue } from "./taskViews";
import { isFinished, itemBlock, carriedLabel, linkKey, type PlanCandidate } from "./TodayPlan";
import type { BlockTarget } from "./todayBooking";
import { meetingsWith } from "./todayInsights";
import type { TaskFormRequest } from "./useTaskActions";
import type { useDoneOnDay } from "./useDoneOnDay";
import type { usePlanSourcePage } from "./usePlanSourcePage";
import { TodayCompletionCheckbox, type TodayCompletionTransition } from "./useTodayCompletionTransition";
import type { useTodayCompletedNotes } from "./useTodayCompletedNotes";
import type { Notice } from "./useNotice";

type PlanPage = ReturnType<typeof usePlanSourcePage>;
type WriteEmail = (request: { kind: "task"; task: ThreadTask } | { kind: "contact"; address: string }) => void;

export const taskReference = (id: string): NoteReference => ({ version: 1, kind: "task", id });

/** A note task's owning note and marker, from its Tasks id (`note:<noteId>:<markerId>`), as Calendar reads it. */
export function noteTaskParts(taskId: string | null): { noteId: string; markerId: string } | null {
  const source = bookedSource(taskId);
  return source?.kind === "noteTask" ? { noteId: source.noteId, markerId: source.markerId } : null;
}

export function formatArrival(iso: string, now: Date): string {
  const date = new Date(iso);
  return startOfLocalDay(date).getTime() === startOfLocalDay(now).getTime()
    ? formatClockTime(date)
    : formatCompactDate(date, now);
}

const taskResolution = (task: Pick<ThreadTask, "id" | "title" | "accountId">) => ({ addition: { kind: "link" as const, reference: taskReference(task.id), label: task.title }, block: { title: task.title, sourceTaskId: task.id, accountId: task.accountId, sourcePlanKey: planItemKey(taskReference(task.id)) }, title: task.title });

/**
 * Today's card view models: the candidates each source offers, the planned
 * and done entries built from them, and the unread-from-attendees counts.
 * Every label, action and callback is the row the inbox and Done card show.
 */
export function useTodayViewModels({
  mail, shownEvents, now, tasks, completedTasks, completedNotes, doneOnDay, plan, planDate,
  accountId, mailAccountCount, inboxFilter, shownDate, showingToday, doneShown,
  todaysEvents, starredPage, notesPage, openPromises, promises, reconnect, dismissed, setDismissed, currentReplies,
  completion, toggleDone, trackPromise, bookNext, addCandidate, removeItem, scheduleCandidate,
  togglePlanItem, activatePlanItem, setNoteTaskDone, completeEmail, busyEmails, openCandidateTask, createForPlan,
  notice, onOpenThread, onOpenMessage, onOpenEvent, onEditTask, onOpenContact, onOpenNote,
  onDraftCommitmentReply, onDraftCommitmentFollowUp, onWriteEmail,
}: {
  mail: { threads: TodayMail[]; total: number } | null;
  shownEvents: ScheduleEvent[];
  now: Date;
  tasks: ThreadTask[];
  completedTasks: ThreadTask[];
  completedNotes: ReturnType<typeof useTodayCompletedNotes>;
  doneOnDay: ReturnType<typeof useDoneOnDay>;
  plan: DailyPlan | null;
  planDate: string;
  accountId: string | null;
  mailAccountCount: number;
  inboxFilter: InboxFilter;
  shownDate: string;
  showingToday: boolean;
  doneShown: boolean;
  todaysEvents: ScheduleEvent[];
  starredPage: PlanPage;
  notesPage: PlanPage;
  openPromises: OpenPromise[];
  promises: OpenPromise[];
  reconnect: ContactProfile[];
  dismissed: string[];
  setDismissed: Dispatch<SetStateAction<string[]>>;
  currentReplies: { accountId: string | null; cachedAi: boolean; rows: CommitmentReply[]; error: string | null } | null;
  completion: TodayCompletionTransition;
  toggleDone(task: ThreadTask): Promise<string | null>;
  trackPromise(promise: OpenPromise, edit?: boolean): Promise<ThreadTask | null>;
  bookNext(target: BlockTarget): Promise<unknown>;
  addCandidate(candidate: PlanCandidate): Promise<void>;
  removeItem(item: DailyPlanItem): Promise<void>;
  scheduleCandidate(candidate: PlanCandidate): Promise<void>;
  togglePlanItem(item: DailyPlanItem): Promise<string | null>;
  activatePlanItem(item: DailyPlanItem): Promise<void>;
  setNoteTaskDone(taskId: string | null | undefined, title: string, checked: boolean): Promise<string | null>;
  completeEmail(key: string, save: () => Promise<ThreadTask | null>): Promise<string | null>;
  busyEmails: Set<string>;
  openCandidateTask(taskId: string): Promise<void>;
  createForPlan(request: TaskFormRequest): Promise<ThreadTask | null>;
  notice(notice: Notice): void;
  onOpenThread(threadId: string): void;
  onOpenMessage?(threadId: string, messageId: string): void;
  onOpenEvent(event: ScheduleEvent): void;
  onEditTask(task: ThreadTask): void;
  onOpenContact(contactId: string): void;
  onOpenNote?(noteId: string): void;
  onDraftCommitmentReply?(reply: CommitmentReply): void;
  onDraftCommitmentFollowUp?(task: ThreadTask): void;
  onWriteEmail?: WriteEmail;
}) {
  // Sources: each a tab of cards that can be added to the plan or dragged onto the day.
  const showSource = useCallback((threadId: string, messageId?: string | null) => {
    if (messageId && onOpenMessage) onOpenMessage(threadId, messageId);
    else onOpenThread(threadId);
  }, [onOpenMessage, onOpenThread]);
  /** Write Email for an open mail or standalone task; a note task has no account to send from. */
  const writeTaskEmail = useCallback((task: ThreadTask | undefined): InboxEntry["actions"] =>
    onWriteEmail && task && isActiveTaskStatus(task.status) && task.source !== "note" && !noteTaskParts(task.id)
      ? [{ label: "Write Email", onSelect: () => onWriteEmail({ kind: "task", task }) }] : [], [onWriteEmail]);
  const writeContactEmail = useCallback((address: string | null | undefined): InboxEntry["actions"] =>
    onWriteEmail && address ? [{ label: "Write Email", onSelect: () => onWriteEmail({ kind: "contact", address }) }] : [], [onWriteEmail]);
  const taskSourceOpener = useCallback((task: ThreadTask | undefined) => task?.threadId ? () => showSource(task.threadId!, task.sourceMessageId) : undefined, [showSource]);
  /** A task's due date for a row; an overdue one is marked in color and named for screen readers. */
  const dueRow = useCallback((task: ThreadTask | undefined): { date?: ReactNode; dateClassName?: string } => {
    const due = task ? formatDue(task) : null;
    if (!task || !due) return {};
    const overdue = isOverdue(task);
    return { date: <>{overdue ? <span className="sr-only">Overdue: </span> : null}Due {due}</>, dateClassName: overdue ? "task-due-overdue" : undefined };
  }, []);
  const taskCandidate = useCallback((task: ThreadTask): PlanCandidate => {
    const done = !isActiveTaskStatus(task.status);
    const resolved = { addition: { kind: "link" as const, reference: taskReference(task.id), label: task.title }, block: { title: task.title, sourceTaskId: task.id, accountId: task.accountId, sourcePlanKey: planItemKey(taskReference(task.id)) }, title: task.title };
    return {
      id: `task:${task.id}`,
      taskId: task.id,
      title: task.title,
      planKey: planItemKey(taskReference(task.id)),
      resolve: async () => resolved,
      openSource: taskSourceOpener(task),
      row: {
        as: "article",
        className: done ? "context-task context-task-done" : "context-task",
        control: <HoverTooltip label={done ? "Mark not done" : "Mark done"}>
          <TodayCompletionCheckbox checked={done} transition={completion}
            label={done ? `Mark ${task.title} Not Done` : `Mark ${task.title} Done`} save={() => toggleDone(task)} />
        </HoverTooltip>,
        wrapTitle: true,
        ...dueRow(task),
        // Every task card names its account when Today shows them all.
        detail: [task.subjectSnapshot, accountId === null ? task.accountId : null].filter(Boolean).join(" · ") || undefined,
        onActivate: () => onEditTask(task),
      },
    };
  }, [completion, toggleDone, onEditTask, accountId, taskSourceOpener, dueRow]);
  const promiseCandidate = useCallback((promise: OpenPromise): PlanCandidate => ({
    id: `promise:${promise.messageId}`,
    title: promise.excerpt,
    // A promise isn't a task yet, so nothing in the plan can name it.
    planKey: null,
    openSource: () => showSource(promise.thread.id, promise.messageId),
    resolve: async () => {
      const created = await trackPromise(promise);
      return created ? { addition: { kind: "link", reference: taskReference(created.id), label: created.title }, block: { title: created.title, sourceTaskId: created.id, accountId: created.accountId }, title: created.title } : null;
    },
    row: {
      as: "article",
      icon: <Send size={ICON_SIZE.sm} />,
      wrapTitle: true,
      date: formatArrival(promise.sentAt, now),
      detail: `To ${promiseRecipients(promise)} · Nothing sent to them since`,
      onActivate: () => onOpenThread(promise.thread.id),
      actions: [
        <button key="task" type="button" className="btn-icon btn-icon-sm" aria-label={`Make a task: ${promise.excerpt}`} title="Make a task" onClick={() => void trackPromise(promise)}>
          <ListPlus size={ICON_SIZE.sm} />
        </button>,
        <button key="dismiss" type="button" className="btn-icon btn-icon-sm" aria-label={`Dismiss: ${promise.excerpt}`} title="Dismiss" onClick={() => setDismissed(dismissPromise(promise.messageId))}>
          <X size={ICON_SIZE.sm} />
        </button>,
      ],
    },
  }), [showSource, trackPromise, setDismissed, now, onOpenThread]);
  const contactCandidate = useCallback((profile: ContactProfile): PlanCandidate => {
    const name = profile.displayName || profile.addresses[0] || "Unnamed contact";
    const address = profile.addresses[0] ? normalizeContactAddress(profile.addresses[0]) : null;
    const reference: NoteReference | null = address ? { version: 1, kind: "contact", id: address, ...(profile.id.startsWith("derived:") ? {} : { contact: profile.id }) } : null;
    return {
      id: `contact:${profile.id}`,
      title: name,
      planKey: reference ? planItemKey(reference) : null,
      openSource: () => onOpenContact(profile.id),
      resolve: async () => reference ? { addition: { kind: "link", reference, label: name }, block: { title: `Check in with ${name}`, sourceTaskId: null, accountId: null, sourcePlanKey: reference ? planItemKey(reference) : undefined }, title: name } : null,
      row: {
        icon: <ContactRound size={ICON_SIZE.sm} />,
        date: profile.keepInTouchDueAt ? describeDue(profile.keepInTouchDueAt) : undefined,
        detail: profile.displayName ? profile.addresses[0] : undefined,
        onActivate: () => onOpenContact(profile.id),
      },
    };
  }, [onOpenContact]);
  const remoteCandidate = useCallback((remoteKind: PlanSourceKind | null) => (candidate: SourceCandidate): PlanCandidate => {
    const action = candidate.action;
    const resolve = async () => {
      if (action.kind === "link") {
        // A check-in books an event of its own, as Keep in Touch's cards do.
        const block = action.addition.kind === "link" && action.addition.reference.kind === "contact"
          ? { title: `Check in with ${candidate.title}`, sourceTaskId: null, accountId: null, sourcePlanKey: candidate.key }
          : { title: candidate.title, sourceTaskId: candidate.taskId, accountId: candidate.accountId, sourcePlanKey: candidate.key };
        return { addition: action.addition, block, title: candidate.title };
      }
      if (action.kind === "makeTask") {
        const promise = promises.find((item) => item.messageId === action.messageId);
        const created = promise ? await trackPromise(promise) : null;
        return created ? taskResolution(created) : null;
      }
      // Cancel in the editor writes nothing: no task, no plan line, no booking.
      if (action.kind !== "taskForm") return null;
      const created = await createForPlan({ kind: "conversation", threadId: action.threadId, accountId: action.accountId });
      return created ? taskResolution(created) : null;
    };
    const task = candidate.taskId ? tasks.find((item) => item.id === candidate.taskId) : undefined;
    const noteParts = candidate.taskId ? noteTaskParts(candidate.taskId) : null;
    return {
      id: `${remoteKind}:${candidate.key}`,
      taskId: candidate.taskId,
      origin: candidate.origin ?? null,
      title: candidate.title,
      planKey: candidate.key,
      inPlan: candidate.planned,
      resolve,
      openSource: candidate.threadId ? () => onOpenThread(candidate.threadId!)
        : noteParts ? () => onOpenNote?.(noteParts.noteId)
          : taskSourceOpener(task)
            ?? (candidate.contactId ? () => onOpenContact(candidate.contactId!) : undefined),
      row: {
        as: "article",
        icon: candidate.reason === "starred" ? <Star size={ICON_SIZE.sm} /> : candidate.reason === "noteTask" ? <NotebookPen size={ICON_SIZE.sm} />
          : candidate.reason === "promise" ? <Send size={ICON_SIZE.sm} /> : candidate.reason === "keepInTouch" ? <ContactRound size={ICON_SIZE.sm} /> : undefined,
        wrapTitle: true,
        ...dueRow(task),
        detail: [candidate.detail, candidate.goal?.title, accountId === null ? candidate.accountId : null].filter(Boolean).join(" · ") || undefined,
        // A card opens its task, its note, or the starred conversation; adding never unstars or archives it.
        onActivate: candidate.taskId ? () => void openCandidateTask(candidate.taskId!) : candidate.threadId ? () => onOpenThread(candidate.threadId!)
          : candidate.contactId ? () => onOpenContact(candidate.contactId!) : undefined,
      },
    };
  }, [tasks, promises, trackPromise, createForPlan, onOpenThread, onOpenNote, onOpenContact, taskSourceOpener, dueRow, openCandidateTask, accountId]);
  // Promises dismissed on this device stay out of the inbox.
  const pageCandidates = useCallback((page: PlanPage, kind: PlanSourceKind | null) => page.candidates
    .filter((candidate) => candidate.action.kind !== "makeTask" || !dismissed.includes(candidate.action.messageId)).map(remoteCandidate(kind)), [dismissed, remoteCandidate]);
  const identities = useCallback((key: string | null, taskId?: string | null) => [key ? `plan:${key}` : null, taskId ? `task:${linkKey(taskId) ?? taskId}` : null].filter((key): key is string => Boolean(key)), []);
  const scheduled = useCallback((key: string | null, taskId?: string | null) => todaysEvents.some((event) => !isDeclined(event) && (
    (key !== null && event.sourcePlanKey === key) || (taskId && linkKey(event.sourceTaskId) === linkKey(taskId))
  )), [todaysEvents]);
  const completedIds = useMemo(() => new Set([...completedTasks.map((task) => task.id), ...completedNotes.tasks.map((task) => task.id)]), [completedTasks, completedNotes]);
  const planEntry = useCallback((item: DailyPlanItem): InboxEntry => {
    const done = item.state === "done";
    const checkable = item.taskId && ["task", "noteTask", "newTask"].includes(item.kind) && item.state !== "unavailable";
    const usable = item.state !== "unavailable" && item.kind !== "text";
    const source = { id: `plan:${item.key}`, title: item.title, kind: "item" as const, item };
    const noteParts = noteTaskParts(item.taskId);
    const linkedTask = item.taskId ? tasks.find((task) => task.id === item.taskId) : undefined;
    return {
      id: source.id, identities: identities(item.key, item.taskId), category: item.kind === "contact" ? "contacts" : "tasks", title: item.title,
      source: usable && !done ? source : null, schedule: usable && !done ? () => bookNext(itemBlock(item)) : undefined,
      openSource: noteParts ? () => onOpenNote?.(noteParts.noteId)
        : item.kind === "contact" && item.contactId ? () => onOpenContact(item.contactId!)
          : taskSourceOpener(linkedTask),
      removeOrDismiss: () => removeItem(item),
      actions: [
        ...(item.kind === "contact" ? writeContactEmail(item.reference?.id) : writeTaskEmail(linkedTask)),
        { label: "Remove from Today's Plan", onSelect: () => void removeItem(item) },
      ],
      row: {
        rowKey: source.id, wrapTitle: true, className: "context-task today-plan-card",
        ...(done ? {} : dueRow(linkedTask)),
        control: checkable ? <TodayCompletionCheckbox checked={done} transition={completion} label={`Mark ${item.title} ${done ? "Not Done" : "Done"}`} save={() => togglePlanItem(item)} /> : undefined,
        icon: item.kind === "contact" ? <ContactRound size={ICON_SIZE.sm} /> : item.kind === "noteTask" || item.kind === "newTask" ? <NotebookPen size={ICON_SIZE.sm} /> : undefined,
        detail: [item.state === "unavailable" ? "Unavailable on this device" : item.kind === "noteTask" || item.kind === "newTask" ? "Note" : (accountId === null || item.accountId !== accountId) ? item.accountId : null, item.goal?.title, carriedLabel(item.carryCount ?? 0)].filter(Boolean).join(" · ") || undefined,
        onActivate: item.kind === "text" ? undefined : () => void activatePlanItem(item),
      },
    };
  }, [tasks, identities, writeContactEmail, writeTaskEmail, dueRow, completion, togglePlanItem, removeItem, bookNext, onOpenNote, onOpenContact, taskSourceOpener, activatePlanItem, accountId]);
  const candidateEntry = useCallback((candidate: PlanCandidate, category: InboxCategory, actions: InboxEntry["actions"] = [], removeOrDismiss?: () => Promise<unknown> | void): InboxEntry | null => {
    if (completedIds.has(candidate.taskId ?? "") || scheduled(candidate.planKey, candidate.taskId)) return null;
    const planItem = (plan?.items ?? []).find((item) => item.key === candidate.planKey || (item.taskId && item.taskId === candidate.taskId));
    if (planItem && isFinished(planItem)) return null;
    const keys = identities(candidate.planKey, candidate.taskId);
    const canAdd = !planItem && !candidate.inPlan;
    return {
      id: candidate.id, identities: keys.length ? keys : [candidate.id], category, origin: candidate.origin ?? null, title: candidate.title,
      row: candidate.row, source: { id: candidate.id, title: candidate.title, kind: "candidate", candidate },
      schedule: () => scheduleCandidate(candidate),
      openSource: candidate.openSource,
      addToPlan: canAdd ? () => addCandidate(candidate) : undefined,
      removeOrDismiss,
      actions: [...(canAdd ? [{ label: "Add to Today's Plan", onSelect: () => void addCandidate(candidate) }] : []), ...actions],
    };
  }, [completedIds, scheduled, plan, identities, scheduleCandidate, addCandidate]);
  const dismissCommitment = useCallback((key: string) => {
    setDismissed(dismissPromise(key));
    notice({ message: "Commitment dismissed", undo: () => setDismissed(dismissPromise(key, false)) });
  }, [setDismissed, notice]);
  // Unread conversations whose sender is invited to a meeting still ahead,
  // counted on that meeting in the day view (the mail rows used to say it).
  const unreadFromAttendees = useMemo(() => {
    const unread = new Map<ScheduleEvent, number>();
    for (const item of mail?.threads ?? []) {
      if (!item.sender) continue;
      for (const event of meetingsWith(parseAddress(item.sender).email, shownEvents, now)) unread.set(event, (unread.get(event) ?? 0) + 1);
    }
    return unread;
  }, [mail, shownEvents, now]);
  const inboxEntries = useMemo(() => {
    const plannedEntries = (plan?.items ?? []).filter((item) => !isFinished(item) && !completedIds.has(item.taskId ?? "") && !scheduled(item.key, item.taskId)).map(planEntry);
    const noteCandidates = pageCandidates(notesPage, "notes").map((candidate) => ({ ...candidate, row: {
      ...candidate.row,
      control: <TodayCompletionCheckbox checked={false} transition={completion} label={`Mark ${candidate.title} Done`} save={() => setNoteTaskDone(candidate.taskId, candidate.title, true)} />,
    } }));
    const candidates: (InboxEntry | null)[] = [
      ...tasks.filter((task) => isActiveTaskStatus(task.status) && (accountId === null || task.accountId === accountId)).map((task) => candidateEntry(taskCandidate(task), "tasks", writeTaskEmail(task))),
      ...noteCandidates.map((candidate) => candidateEntry(candidate, "tasks")),
      ...starredPage.candidates.map((source) => {
        const candidate = remoteCandidate("starredMail")(source);
        const entry = candidateEntry(candidate, candidate.taskId ? "tasks" : "emails");
        const action = source.action;
        if (!entry || candidate.taskId || action.kind !== "taskForm" || !action.messageId) return entry;
        const key = source.key;
        const busy = busyEmails.has(key);
        const subject = source.title.trim() || "(no subject)";
        return { ...entry, busy, row: { ...entry.row, control: <TodayCompletionCheckbox checked={false} transition={completion} disabled={busy} label={`Mark ${candidate.title} Done`} save={() => completeEmail(key, () =>
          mailClient.createTask({
            accountId: action.accountId, threadId: action.threadId, sourceMessageId: action.messageId,
            subjectSnapshot: subject, title: subject, kind: "action",
          }, { completed: true }),
        )} /> } };
      }),
      ...openPromises.filter((promise) => accountId === null || promise.thread.accountId === accountId).map((promise) => {
        const candidate = promiseCandidate(promise);
        candidate.row = { ...candidate.row, control: <TodayCompletionCheckbox checked={false} transition={completion} disabled={busyEmails.has(candidate.id)} label={`Mark ${candidate.title} Done`} save={() => completeEmail(candidate.id, async () => {
          const created = await trackPromise(promise, false);
          return created ? mailClient.setTaskStatus(created.id, "completed") : null;
        })} /> };
        const entry = candidateEntry(candidate, "emails", [
          { label: "Make a Task", onSelect: () => void trackPromise(promise) },
          { label: "Dismiss", onSelect: () => setDismissed(dismissPromise(promise.messageId)) },
        ], () => setDismissed(dismissPromise(promise.messageId)));
        return entry ? { ...entry, busy: busyEmails.has(candidate.id) } : null;
      }),
      ...reconnect.map((profile) => candidateEntry(contactCandidate(profile), "contacts", writeContactEmail(profile.addresses[0]))),
    ];
    return uniqueInboxEntries([...plannedEntries, ...interleaveInboxCategories(candidates.filter((entry): entry is InboxEntry => entry !== null))]);
  }, [plan, completedIds, scheduled, planEntry, tasks, accountId, candidateEntry, taskCandidate, writeTaskEmail, pageCandidates, notesPage, completion, setNoteTaskDone, starredPage, remoteCandidate, busyEmails, completeEmail, openPromises, promiseCandidate, trackPromise, setDismissed, reconnect, contactCandidate, writeContactEmail]);
  const commitmentEntries = useMemo((): InboxEntry[] => {
    if (inboxFilter !== "commitments") return [];
    const entries: InboxEntry[] = [];
    const mailTasks = tasks.filter((task) => task.threadId && (accountId === null || task.accountId === accountId));
    for (const task of mailTasks) {
      const waiting = task.kind === "waiting_for";
      const followUp = waiting || task.kind === "follow_up";
      const due = task.dueValue && (task.dueKind === "date" ? task.dueValue <= planDate : task.dueKind === "datetime" && Date.parse(task.dueValue) <= now.getTime());
      if (followUp ? !due : !task.sourceMessageId || !task.evidenceText) continue;
      const candidate = taskCandidate(task);
      const actions: InboxEntry["actions"] = [...writeTaskEmail(task)];
      if (followUp && onDraftCommitmentFollowUp) actions.push({ label: "Draft Follow-up", onSelect: () => onDraftCommitmentFollowUp(task) });
      if (task.sourceMessageId) actions.push({ label: "Open Source Message", onSelect: () => showSource(task.threadId!, task.sourceMessageId!) });
      else actions.push({ label: "Open Conversation", onSelect: () => onOpenThread(task.threadId!) });
      const entry = candidateEntry(candidate, "tasks", actions);
      if (entry) entries.push({
        ...entry, row: { ...entry.row, detail: [waiting ? "Waiting on a reply · Check-in due" : followUp ? "Follow-up due" : "You’re tracking this", entry.row.detail].filter(Boolean).join(" · ") },
      });
    }
    for (const promise of openPromises.filter((item) => (accountId === null || item.thread.accountId === accountId) && !mailTasks.some((task) => task.threadId === item.thread.id))) {
      const candidate = promiseCandidate(promise);
      candidate.row = {
        ...candidate.row,
        detail: [`You promised this to ${promiseRecipients(promise)}`, accountId === null ? promise.thread.accountId : null].filter(Boolean).join(" · "),
        onActivate: () => showSource(promise.thread.id, promise.messageId),
      };
      const entry = candidateEntry(candidate, "emails", [
        { label: "Make a Task", onSelect: () => void trackPromise(promise) },
        { label: "Dismiss", onSelect: () => dismissCommitment(promise.messageId) },
      ], () => dismissCommitment(promise.messageId));
      if (entry) entries.push(entry);
    }
    const promisedThreads = new Set(openPromises.map((promise) => promise.thread.id));
    for (const reply of currentReplies?.rows ?? []) {
      const key = `reply:${reply.messageId}`;
      if (dismissed.includes(key) || promisedThreads.has(reply.threadId) || mailTasks.some((task) => task.threadId === reply.threadId)) continue;
      const sender = parseAddress(reply.sender);
      const title = reply.suggestedTitle || `Reply to ${sender.name || sender.email} about ${reply.subject || "(no subject)"}`;
      const open = () => showSource(reply.threadId, reply.messageId);
      entries.push({
        id: key, identities: [key], category: "emails", title, source: null,
        openSource: open,
        removeOrDismiss: () => dismissCommitment(key),
        row: { icon: <Mail size={ICON_SIZE.sm} />, wrapTitle: true, date: formatArrival(reply.sentAt, now),
          detail: [`Possible reply · “${reply.excerpt}”`, accountId === null ? reply.accountId : null].filter(Boolean).join(" · "), onActivate: open },
        actions: [
          { label: "Draft Reply", onSelect: () => onDraftCommitmentReply ? onDraftCommitmentReply(reply) : open() },
          { label: "Dismiss", onSelect: () => dismissCommitment(key) },
        ],
      });
    }
    return entries;
  }, [inboxFilter, tasks, planDate, now, accountId, taskCandidate, writeTaskEmail, onDraftCommitmentFollowUp, showSource, onOpenThread, candidateEntry, openPromises, promiseCandidate, trackPromise, dismissCommitment, currentReplies, dismissed, onDraftCommitmentReply]);
  const doneEntries = useMemo((): DoneEntry[] => {
    if (!doneShown) return [];
    const finishedOnShownDay = (at: string | null | undefined) => Boolean(at) && dateInputValue(new Date(at as string)) === shownDate;
    return uniqueDoneEntries([
      ...completedTasks.filter((task) => finishedOnShownDay(task.completedAt) && (accountId === null || task.accountId === accountId)).map((task): DoneEntry => ({
        id: `task:${task.id}`, identities: identities(planItemKey(taskReference(task.id)), task.id), category: "tasks", title: task.title, at: task.completedAt ?? null,
        row: { wrapTitle: true, onActivate: () => onEditTask(task), detail: accountId === null ? task.accountId : undefined,
          trailing: <DoneByEmail task={task} onOpen={showSource} />,
          control: <input type="checkbox" className="context-task-checkbox" checked aria-label={`Mark ${task.title} Not Done`} onChange={() => void toggleDone(task)} /> },
      })),
      ...completedNotes.tasks.map((task): DoneEntry => ({
        id: task.id, identities: identities(planItemKey({ version: 1, kind: "task", id: task.markerId, note: task.noteId }), task.id), category: "tasks", title: task.title, at: task.completedAt ?? null,
        row: { wrapTitle: true, detail: task.noteTitle, onActivate: () => onOpenNote?.(task.noteId),
          control: <input type="checkbox" className="context-task-checkbox" checked aria-label={`Mark ${task.title} Not Done`} onChange={() => void setNoteTaskDone(task.id, task.title, false)} /> },
      })),
      // Plan items marked done carry no completion time; they come after the timed rows, and only for today.
      ...(showingToday ? (plan?.items ?? []).filter((item) => item.state === "done" && item.kind !== "contact").map((item): DoneEntry => {
        const { identities: keys, title, row } = planEntry(item);
        return { id: `plan:${item.key}`, identities: keys, category: "tasks", title, at: null, row };
      }) : []),
      ...doneOnDay.sent.map((sent): DoneEntry => ({
        id: `mail:${sent.thread.id}`, identities: [`mail:${sent.thread.id}`], category: "emails", title: sent.thread.subject || "(no subject)", at: sent.lastSentAt,
        row: { wrapTitle: true, icon: <Send size={ICON_SIZE.sm} />, onActivate: () => onOpenThread(sent.thread.id),
          detail: [sent.recipients.map((recipient) => parseAddress(recipient).name || parseAddress(recipient).email).join(", "), accountId === null && mailAccountCount > 1 ? sent.thread.accountId : null].filter(Boolean).join(" · ") || undefined },
      })),
      // A calendar account is named by its address, so a mail account filter keeps the meetings on the calendar of the same address.
      ...doneOnDay.meetings.filter((meeting) => accountId === null || meeting.accountId.toLowerCase() === accountId.toLowerCase()).map((meeting): DoneEntry => {
        const key = `meeting:${meeting.uid ?? meeting.id}`;
        const when = meeting.allDay ? formatEventDate(meeting) : `${formatEventDate(meeting)} · ${formatClockTime(eventDate(meeting))}`;
        const people = (meeting.attendees ?? []).map((address) => meeting.attendeeNames?.[address] ?? address).join(", ");
        return { id: key, identities: [key], category: "meetings", title: meeting.title, at: meeting.created,
          row: { wrapTitle: true, icon: <CalendarPlus size={ICON_SIZE.sm} />, onActivate: () => onOpenEvent(meeting), detail: [when, people].filter(Boolean).join(" · ") } };
      }),
      ...doneOnDay.notes.map((note): DoneEntry => ({
        id: `note:${note.id}`, identities: [`note:${note.id}`], category: "notes", title: note.title, at: note.at,
        row: { wrapTitle: true, icon: <NotebookPen size={ICON_SIZE.sm} />, onActivate: () => onOpenNote?.(note.id), detail: [note.edited ? "Edited" : null, note.preview].filter(Boolean).join(" · ") || undefined },
      })),
    ]);
  }, [doneShown, completedTasks, accountId, completedNotes, showingToday, plan, doneOnDay, shownDate, identities, planEntry, toggleDone, setNoteTaskDone, showSource, onEditTask, onOpenNote, onOpenThread, onOpenEvent, mailAccountCount]);

  return { unreadFromAttendees, inboxEntries, commitmentEntries, doneEntries };
}
