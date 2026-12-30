import { useWorkspaceBackdrop } from "./TodayBackdrop";
import { AccountScopeChip } from "./AccountScope";
import { refreshSyncedData } from "./refreshSyncedData";
import { usePullToRefresh } from "./usePullToRefresh";
import { PullToRefreshStatus } from "./PullToRefreshStatus";
import { noteTaskAsTask } from "./noteEntities";
import { affectsNoteTasks, changeNoteItem, useNoteChanges } from "./noteMutations";
import { NoteBacklinks } from "./NoteEntityContext";
import { readLocalStorage, useLocalStorageState } from "./useLocalStorageState";
import type { CommandResult } from "./commands";
import { Check, Circle, CircleCheck, CircleDot, CircleSlash, Clock3, Columns3, List, Mail, Paperclip, Plus, RotateCcw, SquareCheckBig, Target, X } from "lucide-react";
import { MoreActionsMenu } from "./MoreActionsMenu";
import { useDrawerDismiss } from "./useDrawerDismiss";
import { Fragment, forwardRef, useCallback, useEffect, useImperativeHandle, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type RefObject } from "react";
import type { BoardColumnStatus, Goal, TaskAttachment, ThreadTask, UpdateGoalRequest, UpdateTaskRequest, TaskStatus } from "./domain";
import { mailClient } from "./data/client";
import { Modal } from "./AppChrome";
import { GoalDialog } from "./GoalDialog";
import { GoalLinkPicker } from "./GoalLinkPicker";
import { GoalReviewDialog } from "./GoalReviewDialog";
import { goalCountsByOtherAccount, goalWithSupporters } from "./goals";
import { GoalsPane, type GoalFilter, type GoalsPaneHandle, type OtherAccountGoals } from "./GoalsPane";
import { WorkspaceContextRail } from "./WorkspaceContextRail";
import { WorkspaceRelatedContext } from "./WorkspaceRelatedContext";
import { ContextSectionHeader } from "./ContextSections";
import { TaskDetailDialog, type TaskDetailDrafts } from "./TaskDetailDialog";
import { errorMessage } from "./errors";
import { planBoardRanks } from "./taskBoardRank";
import { adjacentTaskStatus, compareTasksForBoard, compareTasksForDisplay, formatDue, isActiveTaskStatus, isDue, isOverdue, normalizeTaskStatus, TASK_BOARD_COLUMNS, isAddedByUser, isAllTasksView, TASK_VIEWS, taskBoardColumn, taskBoardColumnStatus, taskMatchesView, taskViewForAll, type TaskBoardColumn, type TaskView } from "./taskViews";
import { ICON_SIZE } from "./iconSizes";
import { subscribeTaskAttachmentsChanged } from "./taskAttachments";
import { SEARCH_INPUT_ATTRIBUTES } from "./searchInputAttributes";
import { submitOnModEnter } from "./submitOnModEnter";
import { useWorkspaceCommands } from "./workspaceCommands";

export type TaskLayout = "board" | "list";
const TASK_LAYOUT_KEY = "threestrands.tasks.layout";

function readTaskLayout(): TaskLayout {
  return readLocalStorage(TASK_LAYOUT_KEY, (stored) => stored === "list" ? "list" : "board", "board");
}

const TASK_VIEW_KEY = "threestrands.tasks.view";

function readTaskView(): TaskView {
  return readLocalStorage(TASK_VIEW_KEY, (stored) => TASK_VIEWS.find((name) => name === stored) ?? "All", "All");
}

const STATUS_ICONS: Record<TaskStatus, typeof Circle> = { open: Circle, in_progress: CircleDot, completed: CircleCheck, cancelled: CircleSlash };
const STATUS_NAMES: Record<TaskStatus, string> = { open: "To Do", in_progress: "In Progress", completed: "Done", cancelled: "Cancelled" };
const TASK_CARD_KIND_LABELS: Partial<Record<ThreadTask["kind"], string>> = { follow_up: "Follow up", waiting_for: "Waiting" };

// The board's Done column already holds finished work, so it has no Completed view.
const BOARD_TASK_VIEWS = TASK_VIEWS.filter((name) => name !== "Completed");
const DRAG_THRESHOLD_PX = 5;

type CardDrag = {
  taskId: string;
  pointerId: number;
  startX: number;
  startY: number;
  offsetX: number;
  offsetY: number;
  width: number;
  x: number;
  y: number;
  active: boolean;
  over: TaskBoardColumn | null;
  /** Where the card would land among the over column's other visible cards, or null when that column has no order. */
  index: number | null;
};

function boardColumnAt(x: number, y: number): TaskBoardColumn | null {
  const column = document.elementFromPoint?.(x, y)?.closest<HTMLElement>("[data-board-column]")?.dataset.boardColumn;
  return TASK_BOARD_COLUMNS.find((name) => name === column) ?? null;
}

/** Where a pointer at `y` would insert among a column's visible cards, not counting the dragged one. */
function insertionIndexAt(column: TaskBoardColumn, y: number, draggedId: string): number {
  const section = document.querySelector(`[data-board-column="${column}"]`);
  const cards = [...(section?.querySelectorAll<HTMLElement>("article.task-card") ?? [])].filter((card) => card.id !== `task-${draggedId}`);
  return cards.filter((card) => {
    const rect = card.getBoundingClientRect();
    return rect.top + rect.height / 2 < y;
  }).length;
}

function pointerPlacement(task: ThreadTask | undefined, x: number, y: number, draggedId: string): { over: TaskBoardColumn | null; index: number | null } {
  const over = boardColumnAt(x, y);
  return { over, index: over && over !== "Done" && !task?.noteSource ? insertionIndexAt(over, y, draggedId) : null };
}

const COMPLETED_RETENTION_MS = 3 * 24 * 60 * 60 * 1000;

function isStaleCompleted(task: ThreadTask): boolean {
  if (task.status !== "completed" || !task.completedAt) return false;
  return Date.now() - new Date(task.completedAt).getTime() > COMPLETED_RETENTION_MS;
}

export type TaskWorkspaceHandle = {
  startNew(): void;
  selectNext(): void;
  selectPrevious(): void;
  openSelected(): void;
  openDetails(): void;
  openTask(id: string): void;
  completeSelected(): void;
  reopenSelected(): void;
  moveSelected(direction: -1 | 1): void;
  /** Swaps the selected board card with its visible neighbour above (-1) or below (1) in its column. */
  moveSelectedInColumn(direction: -1 | 1): void;
  selectAdjacentColumn(direction: -1 | 1): void;
  toggleLayout(): void;
  cycleView(direction: -1 | 1): void;
  focusGoals(): void;
  /** Opens the goal picker for the selected task. */
  linkSelectedToGoal(): void;
};

export type TaskWorkspaceSnapshot = { selectedId: string | null; goalFilter: GoalFilter; view: TaskView; layout: TaskLayout; olderDone: boolean; scroll: number[]; drafts: Map<string, TaskDetailDrafts> };
export type TaskWorkspaceSessions = RefObject<Map<string, TaskWorkspaceSnapshot>>;

/** The Tasks workspace: a list or board of tasks beside the account's goals; each task opens in a detail dialog. */
export const TaskSidebar = forwardRef<TaskWorkspaceHandle, {
  accountId: string | null;
  sessions?: TaskWorkspaceSessions;
  accountOptions?: string[];
  /** Starts a note about the task, linked to it. Not offered for tasks that already live in a note. */
  onAddNote?(task: ThreadTask): void;
  onOpenThread(threadId: string): void;
  onOpenNote?(id: string, markerId?: string): void;
  onTasksChanged?(): void;
  onUndoableCompletion?(result: CommandResult): () => void;
  onDraftFollowUp?(task: ThreadTask): void;
  onCreateTask?(title: string, accountId?: string, goalId?: string): Promise<ThreadTask>;
  refreshKey?: number;
}>(function TaskSidebar({
  accountId,
  sessions,
  accountOptions = [],
  onAddNote,
  onOpenThread, onOpenNote,
  onTasksChanged,
  onUndoableCompletion,
  onDraftFollowUp,
  onCreateTask,
  refreshKey = 0,
}, ref) {
  const sessionKey=accountId ?? "all";
  const restored=useRef(sessions?.current.get(sessionKey));
  const root=useRef<HTMLElement>(null);
  const pendingGoalLink=useRef<{ key: string; goal: Goal } | null>(null);
  const listRef = useRef<HTMLDivElement>(null);
  const [tasks, setTasks] = useState<ThreadTask[]>([]);
  const [taskAttachments, setTaskAttachments] = useState<TaskAttachment[]>([]);
  const [goals, setGoals] = useState<Goal[]>([]);
  const [otherAccountGoals, setOtherAccountGoals] = useState<OtherAccountGoals[]>([]);
  const [goalFilter, setGoalFilter] = useState<GoalFilter>(restored.current?.goalFilter ?? null);
  const [goalDialog, setGoalDialog] = useState<null | { goalId: string | null }>(null);
  const [reviewingGoals, setReviewingGoals] = useState(false);
  const [goalLinkTaskId, setGoalLinkTaskId] = useState<string | null>(null);
  const goalsPane = useRef<GoalsPaneHandle>(null);
  const [goalsOpen, setGoalsOpen] = useState(false);
  const goalsToggle = useRef<HTMLButtonElement>(null);
  const goalsDismiss = useDrawerDismiss(goalsOpen, setGoalsOpen, goalsToggle);
  const taskDrafts = useRef(restored.current?.drafts ?? new Map<string, TaskDetailDrafts>());
  const [now, setNow] = useState(() => new Date());
  const sky = useWorkspaceBackdrop("tasks", now);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [selectedTaskId, setSelectedTaskId] = useState<string | null>(restored.current?.selectedId ?? null);
  const [view, setView] = useLocalStorageState<TaskView>(TASK_VIEW_KEY, () => restored.current?.view ?? readTaskView());
  const [showOlderDone, setShowOlderDone] = useState(restored.current?.olderDone ?? false);
  const [layout, setLayout] = useLocalStorageState<TaskLayout>(TASK_LAYOUT_KEY, () => restored.current?.layout ?? readTaskLayout());
  const board = layout === "board";
  const shownTaskId = useRef<string | null>(null);
  shownTaskId.current = selectedTaskId;
  const saveQueue = useRef<Promise<unknown>>(Promise.resolve());
  const [addingTask, setAddingTask] = useState(false);
  const [newTaskTitle, setNewTaskTitle] = useState("");
  const [newTaskAccountId, setNewTaskAccountId] = useState("");
  const [creatingTask, setCreatingTask] = useState(false);
  const [newTaskError, setNewTaskError] = useState<string | null>(null);
  const [lastAddedTitle, setLastAddedTitle] = useState<string | null>(null);
  const [noteLoadError, setNoteLoadError] = useState<string | null>(null);
  const [noteWarnings, setNoteWarnings] = useState<[string, string, string][]>([]);
  const [requestedTaskId, setRequestedTaskId] = useState<string | null>(null);
  const [taskQuery, setTaskQuery] = useState("");
  const [announcement, setAnnouncement] = useState("");
  const completionUndo = useRef<(() => void) | null>(null);
  const [completionToast, setCompletionToast] = useState<ThreadTask | null>(null);
  const completionToastTimeout = useRef<number | null>(null);
  const taskCards = useRef(new Map<string, HTMLElement>());
  const newTaskInput = useRef<HTMLInputElement>(null);

  const clearCompletionToast = useCallback(() => {
    if (completionToastTimeout.current === null) return;
    window.clearTimeout(completionToastTimeout.current);
    completionToastTimeout.current = null;
  }, []);
  useEffect(() => clearCompletionToast, [clearCompletionToast]);

  const loadGeneration=useRef(0);
  const noteLoadGeneration = useRef(0);
  const loadNoteTasks = useCallback(async () => {
    const generation = ++noteLoadGeneration.current;
    try {
      const [records, warnings] = await Promise.all([mailClient.listNoteTasks(), mailClient.noteTaskWarnings()]);
      if (generation !== noteLoadGeneration.current) return true;
      setTasks((current) => [...current.filter((task) => !task.noteSource), ...records.map(noteTaskAsTask)]);
      setNoteWarnings(warnings);
      setNoteLoadError(null);
      return true;
    } catch (reason) {
      if (generation === noteLoadGeneration.current) setNoteLoadError(errorMessage(reason));
      return false;
    }
  }, []);
  const load = useCallback(async () => {
    const generation=++loadGeneration.current;
    setLoading(true);
    setError(null);
    try {
      // Every account's goals load so an empty pane can name the accounts that do have goals.
      // Notes belong to no single account, so note tasks stay visible under any account scope.
      const [nextTasks, allGoals, loadedNotes] = await Promise.all([
        mailClient.listTasks(accountId ?? undefined),
        mailClient.listGoals(),
        loadNoteTasks(),
      ]);
      if (generation!==loadGeneration.current) return;
      setTasks((current) => [...nextTasks, ...current.filter((task) => task.noteSource)]);
      setGoals(accountId ? allGoals.filter((goal) => goal.accountId === accountId) : allGoals);
      setOtherAccountGoals(accountId ? goalCountsByOtherAccount(allGoals, accountId) : []);
      return loadedNotes;
    } catch (reason) {
      if (generation===loadGeneration.current) setError(errorMessage(reason));
      return false;
    } finally {
      if (generation===loadGeneration.current) setLoading(false);
    }
  }, [accountId, loadNoteTasks]);

  const refreshTasks = useCallback(async () => {
    await saveQueue.current.catch(() => {});
    const [synced] = await Promise.allSettled([refreshSyncedData()]);
    const [reconciled] = await Promise.allSettled([mailClient.reconcileTasks()]);
    const loaded = await load();
    if (synced.status === "rejected") throw synced.reason;
    if (reconciled.status === "rejected") throw reconciled.reason;
    if (loaded === false) throw new Error("Tasks could not be loaded.");
  }, [load]);
  const pull = usePullToRefresh(listRef, board ? undefined : refreshTasks);
  useNoteChanges((change) => { if (affectsNoteTasks(change)) return loadNoteTasks(); return undefined; });
  const cancelLoads=useCallback(() => { loadGeneration.current++; noteLoadGeneration.current++; }, []);
  useEffect(() => { void load(); return cancelLoads; }, [load, refreshKey, cancelLoads]);
  const attachmentLoadSeq = useRef(0);
  const mountedRef = useRef(true);
  useEffect(() => {
    mountedRef.current = true;
    return () => { mountedRef.current = false; };
  }, []);
  const loadTaskAttachments = useCallback(() => {
    const seq = ++attachmentLoadSeq.current;
    void mailClient.listTaskAttachments()
      .then((attachments) => { if (mountedRef.current && seq === attachmentLoadSeq.current) setTaskAttachments(attachments); })
      .catch(() => undefined);
  }, []);
  useEffect(() => { loadTaskAttachments(); }, [loadTaskAttachments, refreshKey]);
  useEffect(() => subscribeTaskAttachmentsChanged(loadTaskAttachments), [loadTaskAttachments]);
  const attachmentCounts = useMemo(() => {
    const counts = new Map<string, number>();
    for (const attachment of taskAttachments) counts.set(attachment.taskId, (counts.get(attachment.taskId) ?? 0) + 1);
    return counts;
  }, [taskAttachments]);
  useEffect(() => {
    const interval = window.setInterval(() => setNow(new Date()), 60_000);
    return () => window.clearInterval(interval);
  }, []);
  const goalsById = useMemo(() => new Map(goals.map((goal) => [goal.id, goal])), [goals]);
  // A goal filter that no longer matches a goal (deleted, another account) falls back to all tasks.
  if (goalFilter?.goalId && !loading && !goalsById.has(goalFilter.goalId)) setGoalFilter(null);
  const filteredTasks = useMemo(() => {
    const matching = tasks.filter((task) => `${task.title} ${task.notes ?? ""} ${task.noteSource?.noteTitle ?? ""}`.toLocaleLowerCase().includes(taskQuery.trim().toLocaleLowerCase()));
    if (!goalFilter) return matching;
    if (goalFilter.goalId === null) return matching.filter((task) => !task.goalId || !goalsById.has(task.goalId));
    const supporting = goalWithSupporters(goals, goalFilter.goalId);
    return matching.filter((task) => task.goalId && supporting.has(task.goalId));
  }, [goalFilter, goals, goalsById, tasks, taskQuery]);
  // An edited goal removed meanwhile (sync, another window) closes its dialog instead of turning it into "Add goal".
  if (goalDialog?.goalId && !loading && !goalsById.has(goalDialog.goalId)) setGoalDialog(null);
  const filterGoal = goalFilter?.goalId ? goalsById.get(goalFilter.goalId) ?? null : null;
  // The same filtered base the view chips count, so the heading always equals the All chip.
  const openCount = useMemo(() => filteredTasks.filter((task) => taskMatchesView(task, "All", now)).length, [filteredTasks, now]);
  // Added by Me is All without the tasks the AI wrote from meeting summaries, done work included.
  const viewTasks = useMemo(() => view === "Added by Me" ? filteredTasks.filter(isAddedByUser) : filteredTasks, [filteredTasks, view]);
  const allView = isAllTasksView(view);
  const sortedTasks = useMemo(() => [...viewTasks].sort(compareTasksForDisplay), [viewTasks]);
  const workspaceGroups = useMemo(() => TASK_VIEWS.filter((name) => !isAllTasksView(name))
    .map((name) => ({ name, tasks: sortedTasks.filter((task) =>
      allView ? taskViewForAll(task, now) === name && isActiveTaskStatus(task.status) : name === view && taskMatchesView(task, view, now),
    ) }))
    .filter((group) => group.tasks.length > 0), [allView, now, sortedTasks, view]);
  const boardSortedTasks = useMemo(() => [...viewTasks].sort(compareTasksForBoard), [viewTasks]);
  const boardColumns = useMemo(() => TASK_BOARD_COLUMNS.map((name) => ({ name, tasks: boardSortedTasks.filter((task) =>
    taskBoardColumn(task.status) === name
    && (allView ? showOlderDone || !isStaleCompleted(task) : taskMatchesView(task, view, now)),
  ) })), [allView, now, showOlderDone, boardSortedTasks, view]);
  // A date or Waiting filter narrows open work, so the board drops the Done column rather than show it permanently empty.
  const visibleBoardColumns = useMemo(() => allView ? boardColumns : boardColumns.filter((column) => column.name !== "Done"), [allView, boardColumns]);
  const previousBoardColumns = useRef(new Map<string, number>());
  useLayoutEffect(() => {
    const next = new Map<string, number>();
    if (board) {
      for (const { name, tasks } of visibleBoardColumns) {
        const index = TASK_BOARD_COLUMNS.indexOf(name);
        for (const task of tasks) {
          next.set(task.id, index);
          const previous = previousBoardColumns.current.get(task.id);
          if (previous !== undefined && previous !== index) {
            const card = taskCards.current.get(task.id);
            if (card) card.dataset.columnArrival = previous < index ? "right" : "left";
          }
        }
      }
    }
    previousBoardColumns.current = next;
  }, [board, visibleBoardColumns]);
  const [cardDrag, setCardDrag] = useState<CardDrag | null>(null);
  const [statusMenuTaskId, setStatusMenuTaskId] = useState<string | null>(null);
  const suppressCardClick = useRef(false);
  const olderDoneCount = useMemo(() => allView ? viewTasks.filter(isStaleCompleted).length : 0, [allView, viewTasks]);
  const displayedGroups = board ? boardColumns : workspaceGroups;
  const orderedTasks = useMemo(() => displayedGroups.flatMap((group) => group.tasks), [displayedGroups]);
  const selectedTask = orderedTasks.find((task) => task.id === selectedTaskId) ?? null;

  useEffect(() => {
    if (loading) return;
    if (orderedTasks.length === 0) {
      setSelectedTaskId(null);
      return;
    }
    const firstTask = orderedTasks[0];
    setSelectedTaskId((current) => current && orderedTasks.some((task) => task.id === current) ? current : firstTask?.id ?? null);
  }, [orderedTasks,loading]);

  useEffect(() => {
    if (!requestedTaskId || loading) return;
    const target = tasks.find((task) => task.id === requestedTaskId);
    if (!target) { setRequestedTaskId(null); setError("Unavailable on this device"); return; }
    const targetView = board || isActiveTaskStatus(target.status) ? view === "Added by Me" && isAddedByUser(target) ? view : "All" : "Completed";
    if (view !== targetView) { setView(targetView); return; }
    if (!orderedTasks.some((task) => task.id === requestedTaskId)) return;
    setSelectedTaskId(requestedTaskId);
    setRequestedTaskId(null);
    requestAnimationFrame(() => window.dispatchEvent(new CustomEvent("threestrands:focus-context", { detail: "Task context" })));
  }, [requestedTaskId, loading, tasks, board, view, setView, orderedTasks]);

  useEffect(() => {
    if (selectedTaskId) taskCards.current.get(selectedTaskId)?.scrollIntoView?.({ block: "nearest" });
  }, [selectedTaskId]);

  useEffect(() => { if (board && view === "Completed") setView("All"); }, [board, view, setView]);

  const changeLayout = setLayout;

  const writeStatus = useCallback(async (task: ThreadTask, status: TaskStatus) => {
    if (!task.noteSource) return mailClient.setTaskStatus(task.id, status);
    if (status !== "open" && status !== "completed") throw new Error("Note tasks support To Do and Done. Open Note to edit this item.");
    if (task.noteSource.conflicted) throw new Error("Resolve the note conflict before changing this task.");
    const note = await changeNoteItem(task.noteSource.noteId, task.noteSource.markerId, task.updatedAt, { checked: status === "completed" });
    return { ...task, status, updatedAt: note.updatedAt, completedAt: status === "completed" ? new Date().toISOString() : null, noteSource: { ...task.noteSource, checked: status === "completed", updatedAt: note.updatedAt } };
  }, []);
  const setStatus = useCallback(async (task: ThreadTask, status: TaskStatus) => {
    try {
      const previous = tasks.find((candidate) => candidate.id === task.id)?.status ?? task.status;
      const operation=saveQueue.current.then(() => writeStatus(task,status));
      saveQueue.current=operation.catch(() => undefined);
      const updated = await operation;
      setTasks((current) => current.map((candidate) => candidate.id === updated.id ? updated : candidate));
      const verb = status === "completed" ? "Completed"
        : status === "in_progress" ? "Started"
          : isActiveTaskStatus(previous) ? "Moved to To Do" : "Reopened";
      setAnnouncement(`${verb}: ${updated.title}`);
      clearCompletionToast();
      if (status === "completed") {
        setCompletionToast(task.noteSource ? { ...updated, status: task.status } : task);
        let undone = false;
        completionUndo.current = onUndoableCompletion?.({ message: `Completed: ${updated.title}`, undoAction: async () => {
          if (undone) return;
          undone = true;
          let restored;
          try {
            const operation = saveQueue.current.then(() => writeStatus(updated, previous));
            saveQueue.current = operation.catch(() => undefined);
            restored = await operation;
          }
          catch (reason) { undone = false; throw reason; }
          setTasks((current) => current.map((candidate) => candidate.id === restored.id ? restored : candidate));
          setCompletionToast(null);
          clearCompletionToast();
          onTasksChanged?.();
        } }) ?? null;
        completionToastTimeout.current = window.setTimeout(() => {
          completionToastTimeout.current = null;
          setCompletionToast(null);
        }, 6000);
      } else {
        setCompletionToast(null);
      }
      onTasksChanged?.();
    } catch (reason) {
      setError(errorMessage(reason));
    }
  }, [clearCompletionToast, onTasksChanged, onUndoableCompletion, tasks, writeStatus]);

  // Saves run one at a time so a slower earlier response cannot overwrite a later edit.
  const updateTask = useCallback((taskId: string, request: Omit<UpdateTaskRequest, "id">) => {
    const save = saveQueue.current.then(async () => {
      const updated = await mailClient.updateTask({ id: taskId, ...request });
      setTasks((current) => current.map((task) => task.id === updated.id ? updated : task));
      onTasksChanged?.();
    });
    saveQueue.current = save.catch(() => undefined);
    return save.catch((reason) => {
      // The detail reports failures for the task it shows; the banner covers the rest.
      if (shownTaskId.current !== taskId) setError(errorMessage(reason));
      throw reason;
    });
  }, [onTasksChanged]);

  const startNew = useCallback(() => {
    // A new task is the user's own, so Added by Me still shows it.
    setView((current) => current === "Added by Me" ? current : "All");
    setError(null);
    setNewTaskTitle("");
    setNewTaskAccountId("");
    setNewTaskError(null);
    setLastAddedTitle(null);
    setAddingTask(true);
  }, [setView]);

  const createTask = async () => {
    const title = newTaskTitle.trim();
    if (!onCreateTask || !title || creatingTask || (!accountId && !filterGoal && accountOptions.length > 1 && !newTaskAccountId)) return;
    setCreatingTask(true);
    setNewTaskError(null);
    try {
      // Adding while one goal is in view links the task to it, in the goal's account.
      const created = filterGoal ? await onCreateTask(title, filterGoal.accountId, filterGoal.id)
        : accountId ? await onCreateTask(title) : await onCreateTask(title, newTaskAccountId || accountOptions[0]);
      setTasks((current) => [created, ...current]);
      setView((current) => current === "Added by Me" ? current : "All");
      setSelectedTaskId(created.id);
      // The dialog stays open, cleared, for batch entry.
      setNewTaskTitle("");
      setLastAddedTitle(created.title);
      onTasksChanged?.();
      newTaskInput.current?.focus();
    } catch (reason) {
      // Keep the typed title so the user can retry from the dialog.
      setNewTaskError(errorMessage(reason));
    } finally {
      setCreatingTask(false);
    }
  };

  // Like task saves, goal saves run one at a time in the order they were made.
  const updateGoal = useCallback((goalId: string, request: Omit<UpdateGoalRequest, "id">) => {
    const save = saveQueue.current.then(async () => {
      const updated = await mailClient.updateGoal({ id: goalId, ...request });
      setGoals((current) => current.map((goal) => goal.id === updated.id ? updated : goal));
      return updated;
    });
    saveQueue.current = save.catch(() => undefined);
    return save;
  }, []);

  const adjacentTaskId = useCallback((direction: -1 | 1): string | null => {
    if (orderedTasks.length === 0) return null;
    if (board) {
      // On the board, up and down stay inside the selected card's column and stop at its ends.
      const column = boardColumns.find((candidate) => candidate.tasks.some((task) => task.id === selectedTaskId));
      if (!column) return orderedTasks[0]?.id ?? null;
      const index = column.tasks.findIndex((task) => task.id === selectedTaskId);
      return column.tasks[Math.max(0, Math.min(column.tasks.length - 1, index + direction))]?.id ?? null;
    }
    const currentIndex = orderedTasks.findIndex((task) => task.id === selectedTaskId);
    const from = currentIndex === -1 ? 0 : currentIndex;
    return orderedTasks[(from + direction + orderedTasks.length) % orderedTasks.length]?.id ?? null;
  }, [board, boardColumns, orderedTasks, selectedTaskId]);

  const moveSelection = useCallback((direction: -1 | 1) => {
    const next = adjacentTaskId(direction);
    if (next) setSelectedTaskId(next);
  }, [adjacentTaskId]);

  /**
   * Moves a task to `index` among the other visible cards of an ordered board column, changing its status when the
   * column differs. The saved order covers the whole column, hidden tasks included, so filters never reshuffle it.
   */
  const placeOnBoard = useCallback(async (task: ThreadTask, column: "To Do" | "In Progress", index: number) => {
    if (task.noteSource) return;
    const status = taskBoardColumnStatus(column) as BoardColumnStatus;
    const visible = (boardColumns.find((candidate) => candidate.name === column)?.tasks ?? []).filter((candidate) => candidate.id !== task.id);
    if (index < 0 || index > visible.length) return;
    const full = tasks.filter((candidate) => !candidate.noteSource && taskBoardColumn(candidate.status) === column).sort(compareTasksForBoard).map((candidate) => candidate.id);
    const rest = full.filter((id) => id !== task.id);
    const above = visible.slice(0, index).reverse().find((candidate) => !candidate.noteSource);
    const below = visible.slice(index).find((candidate) => !candidate.noteSource);
    const at = above ? rest.indexOf(above.id) + 1 : below ? rest.indexOf(below.id) : rest.length;
    const orderedIds = [...rest.slice(0, at), task.id, ...rest.slice(at)];
    const sameColumn = task.status === status;
    if (sameColumn && index === (boardColumns.find((candidate) => candidate.name === column)?.tasks ?? []).findIndex((candidate) => candidate.id === task.id)) return;
    const byId = new Map(tasks.map((candidate) => [candidate.id, candidate]));
    const ranks = planBoardRanks(orderedIds.map((id) => ({ id, boardRank: id === task.id && !sameColumn ? null : byId.get(id)?.boardRank })), task.id);
    const before = new Map<string, ThreadTask>();
    const optimistic = new Map<string, ThreadTask>();
    for (const id of new Set([task.id, ...ranks.keys()])) {
      const current = byId.get(id);
      if (!current) continue;
      before.set(id, current);
      optimistic.set(id, { ...current, ...(id === task.id ? { status, completedAt: null } : {}), boardRank: ranks.get(id) ?? (id === task.id ? null : current.boardRank) });
    }
    setSelectedTaskId(task.id);
    setTasks((current) => current.map((candidate) => optimistic.get(candidate.id) ?? candidate));
    try {
      const operation = saveQueue.current.then(() => mailClient.placeTaskOnBoard(task.id, status, orderedIds));
      saveQueue.current = operation.catch(() => undefined);
      const updated = await operation;
      const returned = new Map(updated.map((candidate) => [candidate.id, candidate]));
      setTasks((current) => current.map((candidate) => returned.get(candidate.id) ?? candidate));
      setAnnouncement(`Moved ${task.title} to position ${index + 1} in ${column}`);
      onTasksChanged?.();
    } catch (reason) {
      setTasks((current) => current.map((candidate) => before.get(candidate.id) ?? candidate));
      setError(errorMessage(reason));
    }
  }, [boardColumns, onTasksChanged, tasks]);

  const openDetails = useCallback((taskId: string) => {
    setSelectedTaskId(taskId);
    window.dispatchEvent(new CustomEvent("threestrands:focus-context", { detail: "Task context" }));
  }, []);

  useEffect(() => {
    if (!cardDrag?.active) return;
    const cancel = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.preventDefault();
      event.stopPropagation();
      setCardDrag(null);
    };
    window.addEventListener("keydown", cancel, true);
    return () => window.removeEventListener("keydown", cancel, true);
  }, [cardDrag?.active]);

  const dropCard = (drag: CardDrag) => {
    const task = tasks.find((candidate) => candidate.id === drag.taskId);
    if (!task || !drag.over) return;
    if (!visibleBoardColumns.some((column) => column.name === drag.over)) return;
    if (drag.over !== "Done" && !task.noteSource && drag.index !== null) {
      void placeOnBoard(task, drag.over, drag.index);
      return;
    }
    if (drag.over === taskBoardColumn(task.status) || (task.noteSource && (drag.over === "In Progress" || task.noteSource.conflicted))) return;
    setSelectedTaskId(task.id);
    void setStatus(task, taskBoardColumnStatus(drag.over));
  };

  const openSelectedTask = useCallback(() => {
    if (selectedTask?.threadId) onOpenThread(selectedTask.threadId);
  }, [onOpenThread, selectedTask]);
  const openSelectedDetails = useCallback(() => { if (selectedTask) openDetails(selectedTask.id); }, [openDetails, selectedTask]);
  const completeSelectedTask = useCallback(() => { if (selectedTask && isActiveTaskStatus(selectedTask.status)) void setStatus(selectedTask, "completed"); }, [selectedTask, setStatus]);
  const reopenSelectedTask = useCallback(() => { if (selectedTask && !isActiveTaskStatus(selectedTask.status)) void setStatus(selectedTask, "open"); }, [selectedTask, setStatus]);
  const moveSelectedTask = useCallback((direction: -1 | 1) => {
    const next = selectedTask ? selectedTask.noteSource ? direction === 1 && selectedTask.status === "open" ? "completed" : direction === -1 && selectedTask.status === "completed" ? "open" : null : adjacentTaskStatus(selectedTask.status, direction) : null;
    if (selectedTask && next) void setStatus(selectedTask, next);
  }, [selectedTask, setStatus]);
  const moveSelectedTaskInColumn = useCallback((direction: -1 | 1) => {
    if (!board || !selectedTask || selectedTask.noteSource || !isActiveTaskStatus(selectedTask.status)) return;
    const column = taskBoardColumn(selectedTask.status) as "To Do" | "In Progress";
    const visible = boardColumns.find((candidate) => candidate.name === column)?.tasks ?? [];
    const position = visible.findIndex((candidate) => candidate.id === selectedTask.id);
    const target = position + direction;
    if (position === -1 || target < 0 || target >= visible.length) return;
    void placeOnBoard(selectedTask, column, target);
  }, [board, boardColumns, placeOnBoard, selectedTask]);
  const selectAdjacentTaskColumn = useCallback((direction: -1 | 1) => {
    if (!board) return;
    const from = selectedTask ? TASK_BOARD_COLUMNS.indexOf(taskBoardColumn(selectedTask.status)) : 0;
    const fromColumn = boardColumns[from];
    const row = selectedTask && fromColumn ? fromColumn.tasks.indexOf(selectedTask) : 0;
    for (let index = from + direction; index >= 0 && index < boardColumns.length; index += direction) {
      const target = boardColumns[index]?.tasks;
      if (target && target.length > 0) {
        const nextTask = target[Math.min(row, target.length - 1)];
        if (nextTask) setSelectedTaskId(nextTask.id);
        return;
      }
    }
  }, [board, boardColumns, selectedTask]);
  const toggleTaskLayout = useCallback(() => changeLayout(layout === "board" ? "list" : "board"), [changeLayout, layout]);
  const focusGoals = useCallback(() => { setGoalsOpen(true); requestAnimationFrame(() => goalsPane.current?.focus()); }, []);
  const linkSelectedToGoal = useCallback(() => { if (selectedTask && !selectedTask.noteSource) setGoalLinkTaskId(selectedTask.id); }, [selectedTask]);
  const cycleTaskView = useCallback((direction: -1 | 1) => {
    const views: readonly TaskView[] = board ? BOARD_TASK_VIEWS : TASK_VIEWS;
    setView((current) => views[(Math.max(0, views.indexOf(current)) + direction + views.length) % views.length] ?? current);
  }, [board, setView]);

  // The handle stays for cross-workspace callers (new-task and open-task
  // routing) and existing tests; keyboard, palette and menu reach the same
  // actions through the workspace registry.
  useImperativeHandle(ref, () => ({
    startNew,
    selectNext: () => moveSelection(1),
    selectPrevious: () => moveSelection(-1),
    openSelected: openSelectedTask,
    openDetails: openSelectedDetails,
    openTask: (id) => { setGoalFilter(null); setTaskQuery(""); setShowOlderDone(true); setRequestedTaskId(id); },
    completeSelected: completeSelectedTask,
    reopenSelected: reopenSelectedTask,
    moveSelected: moveSelectedTask,
    moveSelectedInColumn: moveSelectedTaskInColumn,
    selectAdjacentColumn: selectAdjacentTaskColumn,
    toggleLayout: toggleTaskLayout,
    focusGoals,
    linkSelectedToGoal,
    cycleView: cycleTaskView,
  }), [completeSelectedTask, cycleTaskView, focusGoals, linkSelectedToGoal, moveSelectedTask, moveSelectedTaskInColumn, moveSelection, openSelectedDetails, openSelectedTask, reopenSelectedTask, selectAdjacentTaskColumn, startNew, toggleTaskLayout]);

  // Conditional registration encodes the old enabled rules: the palette and
  // menu offer an action only while this workspace registers it.
  useWorkspaceCommands("tasks", {
    "tasks.new": startNew,
    "tasks.next": () => moveSelection(1),
    "tasks.previous": () => moveSelection(-1),
    "tasks.openDetails": openSelectedDetails,
    ...(selectedTask?.threadId ? { "tasks.openSelected": openSelectedTask } : {}),
    ...(selectedTask && isActiveTaskStatus(selectedTask.status) ? { "tasks.completeSelected": completeSelectedTask } : {}),
    ...(selectedTask && !isActiveTaskStatus(selectedTask.status) ? { "tasks.reopenSelected": reopenSelectedTask } : {}),
    ...(selectedTask && adjacentTaskStatus(selectedTask.status, 1) !== null ? { "tasks.moveForward": () => moveSelectedTask(1) } : {}),
    ...(selectedTask && adjacentTaskStatus(selectedTask.status, -1) !== null ? { "tasks.moveBack": () => moveSelectedTask(-1) } : {}),
    ...(board && selectedTask && !selectedTask.noteSource && isActiveTaskStatus(selectedTask.status) ? {
      "tasks.moveUpInColumn": () => moveSelectedTaskInColumn(-1),
      "tasks.moveDownInColumn": () => moveSelectedTaskInColumn(1),
    } : {}),
    ...(board ? {
      "tasks.nextColumn": () => selectAdjacentTaskColumn(1),
      "tasks.previousColumn": () => selectAdjacentTaskColumn(-1),
    } : {}),
    "tasks.toggleLayout": toggleTaskLayout,
    "tasks.nextView": () => cycleTaskView(1),
    "tasks.previousView": () => cycleTaskView(-1),
    "tasks.focusGoals": focusGoals,
    ...(selectedTask && !selectedTask.noteSource ? { "tasks.linkGoal": linkSelectedToGoal } : {}),
  });

  const renderCard = (task: ThreadTask) => {
    const status = normalizeTaskStatus(task.status);
    const active = isActiveTaskStatus(status);
    // Finished work has no deadline left to show.
    const due = active ? formatDue(task) : null;
    const kindLabel = TASK_CARD_KIND_LABELS[task.kind];
    const sourceLabel = task.subjectSnapshot ? `From email: ${task.subjectSnapshot}` : "From an email";
    const cardGoal = task.goalId ? goalsById.get(task.goalId) ?? null : null;
    const attachmentCount = attachmentCounts.get(task.id) ?? 0;
    const attachmentLabel = `${attachmentCount} ${attachmentCount === 1 ? "attachment" : "attachments"}`;
    const followUp = onDraftFollowUp && task.threadId && task.kind === "follow_up" && isDue(task) ? (
      <button type="button" className="btn btn-sm task-follow-up-button" onClick={() => onDraftFollowUp(task)}>Draft Follow-Up</button>
    ) : null;
    const StatusIcon = STATUS_ICONS[status];
    const statusMenu = board ? <MoreActionsMenu
      className="task-status-menu"
      triggerClassName="task-board-status"
      compact
      label={`Change status of ${task.title}`}
      description={`Status: ${STATUS_NAMES[status]}`}
      disabled={task.noteSource?.conflicted}
      open={statusMenuTaskId === task.id}
      onOpenChange={(open) => setStatusMenuTaskId((current) => open ? task.id : current === task.id ? null : current)}
      onBeforeOpen={() => setSelectedTaskId(task.id)}
      actions={TASK_BOARD_COLUMNS.filter((column) => !(task.noteSource && column === "In Progress")).map((column) => ({
        label: column,
        checked: column === taskBoardColumn(status),
        onSelect: () => { if (column !== taskBoardColumn(status)) void setStatus(task, taskBoardColumnStatus(column)); },
      }))}
    /> : null;
    const main = (
      <button
        type="button"
        className="task-card-main"
        onClick={() => {
          if (suppressCardClick.current) {
            suppressCardClick.current = false;
            return;
          }
          setSelectedTaskId(task.id);
        }}
        onPointerDown={board ? (event) => {
          if (event.button !== 0) return;
          const rect = event.currentTarget.closest("article")?.getBoundingClientRect();
          suppressCardClick.current = false;
          setCardDrag({
            taskId: task.id, pointerId: event.pointerId, startX: event.clientX, startY: event.clientY,
            offsetX: rect ? event.clientX - rect.left : 0, offsetY: rect ? event.clientY - rect.top : 0, width: rect?.width ?? 0,
            x: event.clientX, y: event.clientY, active: false, over: null, index: null,
          });
        } : undefined}
        onPointerMove={board ? (event) => {
          const drag = cardDrag;
          if (!drag || drag.pointerId !== event.pointerId || drag.taskId !== task.id) return;
          if (!drag.active && Math.hypot(event.clientX - drag.startX, event.clientY - drag.startY) < DRAG_THRESHOLD_PX) return;
          if (!drag.active) event.currentTarget.setPointerCapture?.(event.pointerId);
          setCardDrag({ ...drag, active: true, x: event.clientX, y: event.clientY, ...pointerPlacement(tasks.find((candidate) => candidate.id === drag.taskId), event.clientX, event.clientY, drag.taskId) });
        } : undefined}
        onPointerUp={board ? (event) => {
          const drag = cardDrag;
          if (!drag || drag.pointerId !== event.pointerId) return;
          setCardDrag(null);
          if (!drag.active) return;
          suppressCardClick.current = true;
          event.currentTarget.releasePointerCapture?.(event.pointerId);
          dropCard({ ...drag, ...pointerPlacement(tasks.find((candidate) => candidate.id === drag.taskId), event.clientX, event.clientY, drag.taskId) });
        } : undefined}
        onPointerCancel={board ? () => setCardDrag(null) : undefined}
      >
        <strong>{task.title}</strong>
        {!board && status === "in_progress" ? <span className="task-progress-badge">In progress</span> : null}
        {due || kindLabel || task.threadId || status === "cancelled" || cardGoal || attachmentCount > 0 ? <span className="task-card-meta">
          {status === "cancelled" ? <small className="task-card-kind">Cancelled</small> : null}
          {due ? <small className={isOverdue(task) ? "task-due-overdue" : undefined}><Clock3 size={ICON_SIZE.xs} /> {due}</small> : null}
          {kindLabel ? <small className="task-card-kind">{kindLabel}</small> : null}
          {task.threadId ? <small className="task-card-source" title={sourceLabel}><Mail size={ICON_SIZE.xs} aria-hidden="true" /><span className="sr-only">{sourceLabel}</span></small> : null}
          {attachmentCount > 0 ? <small className="task-card-attachments" title={attachmentLabel}><Paperclip size={ICON_SIZE.xs} aria-hidden="true" /><span className="sr-only">{attachmentLabel}</span></small> : null}
          {cardGoal ? <small className="task-card-goal" title={`Supports ${cardGoal.title}`}><Target size={ICON_SIZE.xs} aria-hidden="true" /><span className="sr-only">Supports </span>{cardGoal.title}</small> : null}
        </span> : null}
      </button>
    );
    const noteLink = task.noteSource ? <button type="button" className="btn-link task-card-note" onClick={() => onOpenNote?.(task.noteSource!.noteId, task.noteSource!.markerId)}>Note · {task.noteSource.noteTitle}</button> : null;
    return <article
      id={`task-${task.id}`}
      ref={(node) => { if (node) taskCards.current.set(task.id, node); else taskCards.current.delete(task.id); }}
      className={`task-card task-${status}${selectedTaskId === task.id ? " selected" : ""}${isOverdue(task) ? " task-card-overdue" : ""}${cardDrag?.active && cardDrag.taskId === task.id ? " dragging" : ""}`}
      aria-current={selectedTaskId === task.id ? "true" : undefined}
      key={task.id}
      onContextMenu={board && !task.noteSource?.conflicted ? (event) => {
        event.preventDefault();
        setSelectedTaskId(task.id);
        setStatusMenuTaskId(task.id);
      } : undefined}
    >
      {board ? <div className="task-card-head">
        <button type="button"
          className={`btn-icon btn-icon-sm task-board-status task-board-status-${status}`}
          disabled={task.noteSource?.conflicted}
          aria-label={active ? `Complete ${task.title}` : `Reopen ${task.title}`}
          aria-description={`Status: ${STATUS_NAMES[status]}`}
          onClick={() => {
            setSelectedTaskId(task.id);
            void setStatus(task, active ? "completed" : "open");
          }}
        >
          <StatusIcon size={ICON_SIZE.sm} aria-hidden="true" />
        </button>
        <div className="task-card-body">{main}{noteLink}</div>
        {statusMenu}
      </div> : <>{main}{noteLink}</>}
      {board ? followUp ? <div className="task-board-footer">{followUp}</div> : null : <>
        <button type="button" disabled={task.noteSource?.conflicted} className="btn-icon btn-icon-sm task-status-button" aria-label={active ? `Complete ${task.title}` : `Reopen ${task.title}`} onClick={() => void setStatus(task, active ? "completed" : "open")}>
          {active ? <Check size={ICON_SIZE.sm} /> : <RotateCcw size={ICON_SIZE.sm} />}
        </button>
        {followUp}
      </>}
    </article>;
  };

  const detailTask = selectedTask;
  const goalLinkTask = goalLinkTaskId ? tasks.find((task) => task.id === goalLinkTaskId) ?? null : null;
  // A reload that drops the open task (another account, a sync delete) closes its dialog.

  const snapshot=useRef<TaskWorkspaceSnapshot | null>(null);
  snapshot.current={selectedId:selectedTaskId,goalFilter,view,layout,olderDone:showOlderDone,scroll:[],drafts:taskDrafts.current};
  useLayoutEffect(() => () => {
    if (sessions && snapshot.current) sessions.current.set(sessionKey,{...snapshot.current,scroll:[...(root.current?.querySelectorAll<HTMLElement>(".tasks-list, .task-board-cards") ?? [])].map((node) => node.scrollTop)});
  }, [sessions,sessionKey]);
  const scrollRestored=useRef(false);
  useLayoutEffect(() => {
    if (!loading && !scrollRestored.current) {
      scrollRestored.current=true;
      root.current?.querySelectorAll<HTMLElement>(".tasks-list, .task-board-cards").forEach((node,index) => { node.scrollTop=restored.current?.scroll[index] ?? 0; });
    }
  }, [loading]);

  // The insertion line sits before the card at `line` among the cards other than the dragged one.
  const renderColumnCards = (columnTasks: ThreadTask[], line: number | null, draggedId: string | null) => {
    let others = 0;
    const nodes = columnTasks.map((task) => {
      // Every card sits in a keyed fragment whether or not a line shows, so starting a drag never remounts the card under the pointer.
      const before = task.id !== draggedId && line === others ? <div className="task-insertion-line" aria-hidden="true" /> : null;
      if (task.id !== draggedId) others += 1;
      return <Fragment key={task.id}>{before}{renderCard(task)}</Fragment>;
    });
    if (line !== null && line >= others) nodes.push(<div key="line-end" className="task-insertion-line" aria-hidden="true" />);
    return nodes;
  };
  const draggedTask = cardDrag?.active ? tasks.find((task) => task.id === cardDrag.taskId) ?? null : null;
  const taskList = board ? <div className="task-board" style={{ "--task-board-columns": visibleBoardColumns.length } as CSSProperties}>
    {visibleBoardColumns.map((column) => {
      const headingId = `task-column-${column.name.replace(/\s/g, "-")}`;
      const showLine = Boolean(draggedTask && !draggedTask.noteSource && column.name !== "Done" && cardDrag?.over === column.name && cardDrag.index !== null);
      const dropTarget = draggedTask && !(draggedTask.noteSource && column.name === "In Progress") && cardDrag?.over === column.name && taskBoardColumn(draggedTask.status) !== column.name;
      return <section key={column.name} className={`task-board-column${dropTarget ? " drop-target" : ""}`} aria-labelledby={headingId} data-board-column={column.name}>
        <header><h3 id={headingId}>{column.name}</h3><span className="task-view-count">{column.tasks.length}</span></header>
        <div className="task-board-cards">
          {column.tasks.length > 0 || showLine ? renderColumnCards(column.tasks, showLine ? cardDrag!.index : null, draggedTask?.id ?? null) : olderDoneCount > 0 && column.name === "Done" && !showOlderDone ? null : <p className="task-board-empty">No tasks</p>}
          {column.name === "Done" && olderDoneCount > 0 ? <button type="button" className="btn btn-sm btn-ghost task-board-older" aria-expanded={showOlderDone} onClick={() => setShowOlderDone((shown) => !shown)}>
            {showOlderDone ? "Hide older completed" : `Show ${olderDoneCount} older completed`}
          </button> : null}
        </div>
      </section>;
    })}
  </div> : <div ref={listRef} className="tasks-list" aria-label="Task list" aria-busy={pull.refreshing}>
    {displayedGroups.map((group) => (
      <section key={group.name} aria-labelledby={`task-group-${group.name.replace(/\s/g, "-")}`}>
        <h3 id={`task-group-${group.name.replace(/\s/g, "-")}`}>{group.name}</h3>
        {group.tasks.map(renderCard)}
      </section>
    ))}
  </div>;

  return (
    <section ref={root} className="tasks-workspace" aria-label="Tasks">
      <header className="tasks-sidebar-header" data-sky={sky.skyAttr}>
        {sky.backdrop}
        <div className="thread-header-title">
          <div>
            <span className="eyebrow">
              Tasks
              <AccountScopeChip accountId={accountId} />
            </span>
            <div className="tasks-title-row">
              <h1>{openCount === 0 ? "No open tasks" : `${openCount} open ${openCount === 1 ? "task" : "tasks"}`}</h1>
              {goalFilter ? <button type="button" className="task-goal-filter-chip" aria-label={`Show all tasks, not only ${filterGoal ? `those supporting ${filterGoal.title}` : "those with no goal"}`} onClick={() => setGoalFilter(null)}>
                <Target size={ICON_SIZE.xs} aria-hidden="true" /><span>{filterGoal ? `Supports ${filterGoal.title}` : "No goal"}</span><X size={ICON_SIZE.xs} aria-hidden="true" />
              </button> : null}
            </div>
          </div>
        </div>
        <div className="tasks-sidebar-header-actions">
          <button ref={goalsToggle} type="button" className="btn" aria-expanded={goalsOpen} onClick={() => setGoalsOpen((value) => !value)}><Target size={ICON_SIZE.sm} />Goals</button>
          <div className="segmented" role="group" aria-label="Task layout">
            <button type="button" className="segment" aria-pressed={layout === "list"} onClick={() => changeLayout("list")}><List size={ICON_SIZE.md} />List</button>
            <button type="button" className="segment" aria-pressed={layout === "board"} onClick={() => changeLayout("board")}><Columns3 size={ICON_SIZE.md} />Board</button>
          </div>
          {onCreateTask && (Boolean(accountId) || accountOptions.length > 0) ? <button type="button" className="btn task-add-button" onClick={startNew}><Plus size={ICON_SIZE.md} />Add Task…</button> : null}
        </div>
      </header>
      {noteLoadError ? <p className="form-error" role="alert">{noteLoadError}</p> : null}
      {noteWarnings.map(([id, title, warning]) => <p key={id} className="form-error" role="alert">{title}: {warning}. Tasks from this note are unavailable. <button className="btn-link" onClick={() => onOpenNote?.(id)}>Open Note</button></p>)}
      {error ? <p className="form-error tasks-error" role="alert">
        <span>{error}</span>
        <button type="button" className="btn-icon btn-icon-sm" aria-label="Dismiss Error" onClick={() => setError(null)}><X size={ICON_SIZE.sm} /></button>
      </p> : null}
      <p className="sr-only" role="status" aria-live="polite">{announcement}</p>
      {completionToast ? (
        <div className="toast task-complete-toast" role="status">
          Completed &ldquo;{completionToast.title}&rdquo;
          <button type="button" className="btn-link" onClick={() => completionUndo.current ? completionUndo.current() : void setStatus(completionToast, isActiveTaskStatus(completionToast.status) ? completionToast.status : "open")}>Undo</button>
        </div>
      ) : null}
      {loading ? <p className="tasks-status">Loading tasks…</p> : null}
      {!loading && tasks.length === 0 ? (
        <p className="tasks-status">
          {!accountId && accountOptions.length === 0
            ? "Connect a mail or calendar account in Settings to add tasks."
            : "No tasks yet. Press d to add one."}
        </p>
      ) : null}
      <div className={`tasks-workspace-body${board ? " tasks-board-layout" : ""}`}>
        <div className={board ? "tasks-board-pane" : "tasks-list-pane"}>
          <div className="task-toolbar">
          <label className="task-search"><span className="sr-only">Search tasks</span><input type="search" aria-label="Search tasks" placeholder="Search tasks" value={taskQuery} onChange={(event) => setTaskQuery(event.target.value)} /></label>
          <nav className="task-view-nav" aria-label="Task views">
            {(board ? BOARD_TASK_VIEWS : TASK_VIEWS).map((name) => {
              const count = name === "All" ? openCount : filteredTasks.filter((task) => taskMatchesView(task, name, now)).length;
              return <button key={name} type="button" className="task-view-item" aria-pressed={view === name} onClick={() => setView(name)}>
                <span>{name}</span>{count > 0 ? <span className="task-view-count" aria-hidden="true">{count}</span> : null}
              </button>;
            })}
          </nav>
          </div>
          {!board && !loading && tasks.length > 0 && displayedGroups.length === 0 ? <p className="tasks-status">{view === "All" ? "No open tasks. Add a task or view completed work." : view === "Added by Me" ? "No open tasks you added." : `No tasks in ${view.toLowerCase()}.`}</p> : null}
          <PullToRefreshStatus {...pull} />
          {taskList}
          {draggedTask && cardDrag ? <div className="task-drag-preview" aria-hidden="true" style={{ left: cardDrag.x - cardDrag.offsetX, top: cardDrag.y - cardDrag.offsetY, width: cardDrag.width }}>
            <strong>{draggedTask.title}</strong>
          </div> : null}

        </div>
        {goalsOpen ? <div ref={goalsDismiss.drawer as RefObject<HTMLDivElement>} className="workspace-goals-drawer"><button type="button" className="btn-icon btn-icon-sm drawer-close" aria-label="Close Goals" title="Close Goals" onClick={goalsDismiss.close}><X size={ICON_SIZE.sm} aria-hidden="true" /></button><GoalsPane
          ref={goalsPane}
          goals={goals}
          accountId={accountId}
          otherAccountGoals={otherAccountGoals}
          tasks={tasks}
          filter={goalFilter}
          onFilterChange={setGoalFilter}
          onAddGoal={() => setGoalDialog({ goalId: null })}
          onEditGoal={(goal) => setGoalDialog({ goalId: goal.id })}
          onReview={() => setReviewingGoals(true)}
          onLeave={() => { setGoalsOpen(false); (selectedTaskId ? taskCards.current.get(selectedTaskId)?.querySelector<HTMLElement>(".task-card-main") : null)?.focus(); }}
        /></div> : null}
        <WorkspaceContextRail label="Task context" pane="tasks" onReturn={() => taskCards.current.get(selectedTaskId ?? "")?.querySelector<HTMLElement>(".task-card-main")?.focus()}>
          <ContextSectionHeader title="Task Details" icon={<SquareCheckBig size={ICON_SIZE.md} />} />
          {detailTask ? <>
            {detailTask.noteSource ? <div className="task-note-details">
              <h3>{detailTask.title}</h3>
              {detailTask.noteSource.conflicted ? <p role="status">Resolve this note's conflict before changing its tasks.</p> : null}
              <div className="task-note-details-actions">
              <button type="button" className="btn btn-sm" onClick={() => onOpenNote?.(detailTask.noteSource!.noteId, detailTask.noteSource!.markerId)}>Open Note</button>
              <button type="button" className="btn btn-sm" disabled={detailTask.noteSource.conflicted} onClick={() => void changeNoteItem(detailTask.noteSource!.noteId, detailTask.noteSource!.markerId, detailTask.updatedAt, { task: false }).catch((reason) => setError(errorMessage(reason)))}>Convert to Checklist</button>
              </div>
            </div> : <TaskDetailDialog embedded draftStore={taskDrafts.current} task={detailTask} goals={goals}
              onUpdate={(request) => updateTask(detailTask.id, request)} onSetStatus={(status) => void setStatus(detailTask, status)}
              onNavigate={moveSelection} onOpenThread={onOpenThread}
              onClose={() => taskCards.current.get(detailTask.id)?.querySelector<HTMLElement>(".task-card-main")?.focus()} />}
            {!detailTask.noteSource ? <WorkspaceRelatedContext target={{ kind: "task", task: detailTask }} accountIds={accountId ? [accountId] : accountOptions} onOpenThread={onOpenThread} pinnedAttachments={taskAttachments.filter((attachment) => attachment.taskId === detailTask.id)}
              source={detailTask.threadId ? { threadId: detailTask.threadId, subject: detailTask.subjectSnapshot, excerpt: detailTask.evidenceText ?? null } : undefined} /> : null}
            <NoteBacklinks reference={{ version: 1, kind: "task", id: detailTask.noteSource?.markerId ?? detailTask.id, ...(detailTask.noteSource ? { note: detailTask.noteSource.noteId } : {}) }} onOpenNote={onOpenNote}
              closing={onAddNote && !detailTask.noteSource ? <div className="task-note-backlinks-actions"><button type="button" className="btn btn-sm" onClick={() => onAddNote(detailTask)}>Add Note</button></div> : undefined} />
          </> : <p className="context-status">Select a task to see details and related information.</p>}
        </WorkspaceContextRail>
      </div>
      {reviewingGoals ? <GoalReviewDialog
        goals={goals}
        tasks={tasks}
        onUpdate={updateGoal}
        onClose={() => setReviewingGoals(false)}
      /> : null}
      {addingTask ? <Modal title="Add Task" className="task-quick-add-modal" dismissible={!creatingTask} initialFocusRef={newTaskInput} onClose={() => setAddingTask(false)}>
        <form className="modal-form" onSubmit={(event) => { event.preventDefault(); void createTask(); }} onKeyDown={submitOnModEnter}>
          {filterGoal ? <p className="modal-form-context task-quick-add-goal"><Target size={ICON_SIZE.xs} aria-hidden="true" /> Supports {filterGoal.title}</p> : null}
          <label><span>Task Title</span><input ref={newTaskInput} {...SEARCH_INPUT_ATTRIBUTES} value={newTaskTitle} onChange={(event) => setNewTaskTitle(event.target.value)} placeholder="What needs doing?" maxLength={240} /></label>
          {!accountId && !filterGoal && accountOptions.length > 1 ? <label><span>Account</span><select value={newTaskAccountId} onChange={(event) => setNewTaskAccountId(event.target.value)} required><option value="">Choose an account</option>{accountOptions.map((email) => <option key={email} value={email}>{email}</option>)}</select></label> : null}
          {newTaskError ? <p className="form-error" role="alert">{newTaskError}</p> : lastAddedTitle ? <p className="modal-form-context" role="status">Added “{lastAddedTitle}”. Add another, or close when done.</p> : null}
          <div className="modal-form-actions"><button type="button" className="btn" disabled={creatingTask} onClick={() => setAddingTask(false)}>{lastAddedTitle ? "Done" : "Cancel"}</button><button type="submit" className="btn btn-primary" disabled={creatingTask || !newTaskTitle.trim() || (!accountId && !filterGoal && accountOptions.length > 1 && !newTaskAccountId)}>{creatingTask ? "Adding…" : "Add Task"}</button></div>
        </form>
      </Modal> : null}
      {goalLinkTask ? <GoalLinkPicker
        task={goalLinkTask}
        goals={goals}
        onLink={(goalId) => updateTask(goalLinkTask.id, { goalId })}
        onCreateAndLink={async (title, period) => {
          // A failed link leaves the goal created; a retry with the same
          // title and period reuses it instead of creating a duplicate.
          const key = JSON.stringify([goalLinkTask.id, title, period]);
          let created = pendingGoalLink.current?.key === key ? pendingGoalLink.current.goal : null;
          if (!created) {
            created = await mailClient.createGoal({ accountId: goalLinkTask.accountId, title, horizon: "quarter", period });
            pendingGoalLink.current = { key, goal: created };
            const goal = created;
            setGoals((current) => [...current, goal]);
          }
          await updateTask(goalLinkTask.id, { goalId: created.id });
          pendingGoalLink.current = null;
        }}
        onClose={() => { pendingGoalLink.current = null; setGoalLinkTaskId(null); }}
      /> : null}
      {goalDialog ? <GoalDialog
        goal={goalDialog.goalId ? goalsById.get(goalDialog.goalId) ?? null : null}
        goals={goals}
        accountOptions={accountOptions}
        defaultAccountId={accountId}
        onCreate={async (request) => {
          const created = await mailClient.createGoal(request);
          setGoals((current) => [...current, created]);
          setGoalDialog(null);
          setGoalFilter({ goalId: created.id });
        }}
        onUpdate={(request) => updateGoal(goalDialog.goalId!, request)}
        onDelete={async () => {
          const goalId = goalDialog.goalId!;
          await mailClient.deleteGoal(goalId);
          setGoalDialog(null);
          await load();
          onTasksChanged?.();
        }}
        onClose={() => setGoalDialog(null)}
      /> : null}
    </section>
  );
});
