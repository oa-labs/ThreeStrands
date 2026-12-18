import { isActiveTaskStatus } from "../taskViews";
import { planBoardRanks } from "../taskBoardRank";
import { goalPeriodMatches, parentCandidates } from "../goals";
import type {
  CreateGoalRequest,
  CreateTaskRequest,
  Goal,
  Message,
  Thread,
  ThreadTask,
  UpdateGoalRequest,
  UpdateTaskRequest,
} from "../domain";
import type { MailClient } from "./clientTypes";

type TasksSources = {
  threads(): Thread[];
  messagesFor(thread: Thread): Message[];
  findMessage(messageId: string): Message | undefined;
  tasks(): ThreadTask[];
  setTasks(next: ThreadTask[]): void;
  goals(): Goal[];
  setGoals(next: Goal[]): void;
};

/** In-memory tasks and goals for the browser demo. */
export function createDemoTasks(sources: TasksSources): Pick<MailClient,
  | "listTasks" | "getTask" | "createTask" | "updateTask" | "setTaskStatus" | "placeTaskOnBoard"
  | "findCompletedMessage" | "suggestTaskForOutbox" | "linkTaskToOutbox" | "recordFollowUp"
  | "reconcileTasks" | "listGoals" | "createGoal" | "updateGoal" | "deleteGoal"> {
  const ensureGoalLink = (accountId: string, goalId: string | null | undefined) => {
    if (!goalId) return;
    const goal = sources.goals().find((candidate) => candidate.id === goalId);
    if (!goal) throw new Error("Goal not found");
    if (goal.accountId !== accountId) throw new Error("A task can only support a goal in its own account");
  };
  const validateGoal = (goal: Goal) => {
    if (!goal.title.trim() || goal.title.trim().length > 240) throw new Error("Goal title must be between 1 and 240 characters");
    if (!goalPeriodMatches(goal.horizon, goal.period)) throw new Error("Choose a period that matches the goal's horizon, such as 2026, 2026-H2, or 2026-Q4");
    if (goal.parentGoalId && !parentCandidates(sources.goals(), goal).some((candidate) => candidate.id === goal.parentGoalId)) {
      throw new Error("A goal can only support a longer-term goal whose period includes it");
    }
  };
  return {
    async listTasks(accountId, status) {
      return structuredClone(sources.tasks()
        .filter((task) => !accountId || accountId === "all" || task.accountId === accountId)
        .filter((task) => !status || task.status === status)
        .sort((left, right) => (left.dueValue ?? "9999").localeCompare(right.dueValue ?? "9999")));
    },
    async getTask(id) {
      return structuredClone(sources.tasks().find((task) => task.id === id) ?? null);
    },
    async createTask(request: CreateTaskRequest, { completed } = { completed: false }) {
      const thread = request.threadId
        ? sources.threads().find((candidate) => candidate.id === request.threadId)
        : null;
      if (request.threadId && !thread) throw new Error("Source thread not found");
      if (!request.title.trim()) throw new Error("Task title is required");
      ensureGoalLink(request.accountId, request.goalId);
      if (completed) {
        if (!thread || thread.accountId !== request.accountId || !sources.messagesFor(thread).some((message) => message.id === request.sourceMessageId)) {
          throw new Error("Source message not found");
        }
        const existing = sources.tasks().find((task) => task.threadId === thread.id && task.sourceMessageId === request.sourceMessageId && task.status === "completed");
        if (existing) return structuredClone(existing);
      }
      const now = new Date().toISOString();
      const task: ThreadTask = {
        id: `demo-task-${crypto.randomUUID()}`,
        accountId: request.accountId,
        threadId: request.threadId,
        sourceMessageId: request.sourceMessageId ?? null,
        subjectSnapshot: request.subjectSnapshot,
        title: completed ? Array.from(request.title.trim()).slice(0, 240).join("").trimEnd() : request.title.trim(),
        notes: request.notes?.trim() || null,
        kind: request.kind,
        dueKind: request.dueKind ?? "none",
        dueValue: request.dueValue ?? null,
        timeZone: request.timeZone ?? null,
        repeatIntervalDays: request.repeatIntervalDays ?? null,
        status: completed ? "completed" : "open",
        completionSource: completed ? "user" : null,
        evidenceText: request.evidenceText ?? null,
        waitAfter: thread?.lastReceivedAt ?? null,
        createdAt: now,
        updatedAt: now,
        completedAt: completed ? now : null,
        goalId: request.goalId ?? null,
      };
      sources.setTasks([...sources.tasks(), task]);
      return structuredClone(task);
    },
    async updateTask(request: UpdateTaskRequest) {
      const index = sources.tasks().findIndex((task) => task.id === request.id);
      if (index === -1) throw new Error("Task not found");
      const current = sources.tasks()[index];
      if (request.goalId !== undefined) ensureGoalLink(current.accountId, request.goalId);
      const next: ThreadTask = {
        ...current,
        title: request.title?.trim() || current.title,
        notes: request.notes === undefined ? current.notes : request.notes?.trim() || null,
        kind: request.kind ?? current.kind,
        dueKind: request.dueKind ?? current.dueKind,
        dueValue: request.dueValue === undefined ? current.dueValue : request.dueValue,
        timeZone: request.timeZone === undefined ? current.timeZone : request.timeZone,
        repeatIntervalDays: request.repeatIntervalDays === undefined ? current.repeatIntervalDays : request.repeatIntervalDays,
        goalId: request.goalId === undefined ? current.goalId ?? null : request.goalId,
        updatedAt: new Date().toISOString(),
      };
      sources.setTasks(sources.tasks().map((task, candidateIndex) => candidateIndex === index ? next : task));
      return structuredClone(next);
    },
    async setTaskStatus(id, status, source = "user") {
      const current = sources.tasks().find((task) => task.id === id);
      if (!current) throw new Error("Task not found");
      const next = {
        ...current,
        status,
        completionSource: isActiveTaskStatus(status) ? null : source,
        completedAt: status === "completed" ? new Date().toISOString() : null,
        updatedAt: new Date().toISOString(),
        // Another column leaves the task unplaced at the top of it.
        boardRank: status === current.status ? current.boardRank ?? null : null,
      } satisfies ThreadTask;
      sources.setTasks(sources.tasks().map((task) => task.id === id ? next : task));
      return structuredClone(next);
    },
    async placeTaskOnBoard(id, status, orderedIds) {
      if (!isActiveTaskStatus(status)) throw new Error("A task can only be placed in To Do or In Progress");
      if (new Set(orderedIds).size !== orderedIds.length) throw new Error("A task board order lists a task more than once");
      if (!orderedIds.includes(id)) throw new Error("A task board order must include the task being placed");
      const moved = sources.tasks().find((task) => task.id === id);
      if (!moved) throw new Error("Task not found");
      const column = orderedIds
        .map((listed) => sources.tasks().find((task) => task.id === listed))
        .filter((task): task is ThreadTask => task !== undefined && (task.id === id || task.status === status));
      const ranks = planBoardRanks(column, id);
      const now = new Date().toISOString();
      const moves = moved.status !== status;
      const changed = new Map<string, ThreadTask>();
      for (const task of column) {
        const rank = ranks.get(task.id);
        if (task.id === id && moves) {
          changed.set(id, {
            ...task,
            status,
            completionSource: null,
            completedAt: null,
            completedByEmail: null,
            boardRank: rank ?? task.boardRank ?? null,
            updatedAt: now,
          });
        } else if (rank !== undefined) {
          changed.set(task.id, { ...task, boardRank: rank, updatedAt: now });
        }
      }
      sources.setTasks(sources.tasks().map((task) => changed.get(task.id) ?? task));
      return structuredClone(column
        .filter((task) => task.id === id || changed.has(task.id))
        .map((task) => changed.get(task.id) ?? task));
    },
    async findCompletedMessage(record) {
      const message = record.messageId ? sources.findMessage(record.messageId) : undefined;
      const thread = message ? sources.threads().find((candidate) => candidate.id === message.threadId) : undefined;
      return message && thread && thread.accountId === record.accountId ? { threadId: thread.id, messageId: message.id } : null;
    },
    async suggestTaskForOutbox() { return null; },
    async linkTaskToOutbox() { throw new Error("That message wasn't sent"); },
    async recordFollowUp(id) {
      const current = sources.tasks().find((task) => task.id === id);
      if (!current) throw new Error("Task not found");
      if (!isActiveTaskStatus(current.status) || current.kind !== "follow_up" || !current.repeatIntervalDays) {
        throw new Error("Only active repeating follow-up tasks can be recorded");
      }
      const nextDue = current.dueValue ? new Date(current.dueValue) : new Date();
      if (current.dueKind === "date") {
        const [year, month, day] = (current.dueValue ?? "").split("-").map(Number);
        nextDue.setFullYear(year, month - 1, day);
        nextDue.setHours(12, 0, 0, 0);
      }
      nextDue.setDate(nextDue.getDate() + current.repeatIntervalDays);
      const next = {
        ...current,
        dueValue: current.dueKind === "date"
          ? nextDue.toISOString().slice(0, 10)
          : nextDue.toISOString(),
        updatedAt: new Date().toISOString(),
      } satisfies ThreadTask;
      sources.setTasks(sources.tasks().map((task) => task.id === id ? next : task));
      return structuredClone(next);
    },
    async reconcileTasks() {
      return 0;
    },
    async listGoals(accountId) {
      return structuredClone(sources.goals().filter((goal) => !accountId || accountId === "all" || goal.accountId === accountId));
    },
    async createGoal(request: CreateGoalRequest) {
      const now = new Date().toISOString();
      const goal: Goal = {
        id: `demo-goal-${crypto.randomUUID()}`,
        accountId: request.accountId,
        title: request.title.trim(),
        notes: request.notes?.trim() || null,
        horizon: request.horizon,
        period: request.period,
        status: "active",
        parentGoalId: request.parentGoalId ?? null,
        createdAt: now,
        updatedAt: now,
        closedAt: null,
      };
      validateGoal(goal);
      sources.setGoals([...sources.goals(), goal]);
      return structuredClone(goal);
    },
    async updateGoal(request: UpdateGoalRequest) {
      const current = sources.goals().find((goal) => goal.id === request.id);
      if (!current) throw new Error("Goal not found");
      const status = request.status ?? current.status;
      const next: Goal = {
        ...current,
        title: request.title?.trim() ?? current.title,
        notes: request.notes === undefined ? current.notes : request.notes?.trim() || null,
        horizon: request.horizon ?? current.horizon,
        period: request.period ?? current.period,
        status,
        parentGoalId: request.parentGoalId === undefined ? current.parentGoalId : request.parentGoalId,
        closedAt: status === "active" ? null : status === current.status ? current.closedAt : new Date().toISOString(),
        updatedAt: new Date().toISOString(),
      };
      validateGoal(next);
      sources.setGoals(sources.goals().map((goal) => goal.id === next.id ? next : goal));
      return structuredClone(next);
    },
    async deleteGoal(id) {
      const now = new Date().toISOString();
      sources.setGoals(sources.goals().filter((goal) => goal.id !== id)
        .map((goal) => goal.parentGoalId === id ? { ...goal, parentGoalId: null, updatedAt: now } : goal));
      sources.setTasks(sources.tasks().map((task) => task.goalId === id ? { ...task, goalId: null, updatedAt: now } : task));
    },
  };
}
