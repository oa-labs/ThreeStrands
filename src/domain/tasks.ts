export type TaskKind = "action" | "follow_up" | "waiting_for";

export type TaskStatus = "open" | "in_progress" | "completed" | "cancelled";

/** The task board columns a task can be placed in by hand: To Do and In Progress. Done is never ordered by hand. */
export type BoardColumnStatus = Extract<TaskStatus, "open" | "in_progress">;

export type TaskDueKind = "none" | "date" | "datetime";

export type ThreadTask = {
  source?: "mail" | "standalone" | "note";
  /** A note task has no account; accountId is empty in this legacy presentation shape. */
  noteSource?: import("../noteEntities").NoteTaskRecord;
  id: string;
  accountId: string;
  threadId: string | null;
  sourceMessageId?: string | null;
  subjectSnapshot: string | null;
  title: string;
  notes?: string | null;
  kind: TaskKind;
  dueKind: TaskDueKind;
  dueValue?: string | null;
  timeZone?: string | null;
  repeatIntervalDays?: number | null;
  status: TaskStatus;
  completionSource?: "user" | "reply" | "external" | null;
  evidenceText?: string | null;
  waitAfter?: string | null;
  createdAt: string;
  updatedAt: string;
  completedAt?: string | null;
  /** The goal this task supports, in the same account. */
  goalId?: string | null;
  /** The message that finished this task, when sending a draft linked to it did. Shown only while the task is completed. */
  completedByEmail?: CompletedByEmail | null;
  /**
   * Where the user placed the task in its task board column (To Do or In Progress); ascending ranks read top to bottom.
   * `null` or absent is unplaced: the board shows unplaced tasks first, in their automatic order, then placed tasks by rank.
   * The Done column ignores it. A status change that moves the task to another column clears it.
   */
  boardRank?: number | null;
};

/** `messageId` is the key a conversation uses to match its optimistic copy of a send to the synced one; `null` until the provider reports one. */
export type CompletedByEmail = { accountId: string; subject: string; sentAt: number; messageId?: string | null; threadId?: string | null; recipients?: string[] };

/** Where a completed task's message is on this device. `messageId` can differ from the record's when the synced copy has another id. */
export type MessageLocation = { threadId: string; messageId: string };

/** The one open task a message just queued probably finishes. */
export type TaskSuggestion = { taskId: string; title: string };

/** Whether a message had already left when it was linked to a task. */
export type LinkedSend = "sent" | "queued";

export type CreateTaskRequest = {
  accountId: string;
  threadId: string | null;
  sourceMessageId?: string | null;
  subjectSnapshot: string | null;
  title: string;
  notes?: string | null;
  kind: TaskKind;
  dueKind?: TaskDueKind;
  dueValue?: string | null;
  timeZone?: string | null;
  repeatIntervalDays?: number | null;
  evidenceText?: string | null;
  goalId?: string | null;
  /** Mail files to copy onto the new task; the bytes are loaded natively, never through this page. */
  attachments?: TaskMailAttachmentRef[];
};

/** A file attached to a task. The description replicates; the bytes travel separately and may not be on this device yet (`available`). */
export type TaskAttachment = {
  id: string;
  taskId: string;
  name: string;
  mimeType: string;
  size: number;
  /** Whether the file is a raster image, identified by its bytes. */
  image: boolean;
  /** Whether this device has the file. */
  available: boolean;
  createdAt: string;
  /** The mail attachment this file was copied from, when it was. Absent otherwise. */
  sourceMessageId?: string;
  sourceAttachmentId?: string;
};

/** A mail attachment to copy onto a task, named by its message and part ids. */
export type TaskMailAttachmentRef = {
  messageId: string;
  attachmentId: string;
};

export type UpdateTaskRequest = {
  id: string;
  title?: string;
  notes?: string | null;
  kind?: TaskKind;
  dueKind?: TaskDueKind;
  dueValue?: string | null;
  timeZone?: string | null;
  repeatIntervalDays?: number | null;
  goalId?: string | null;
};

export type GoalHorizon = "year" | "half" | "quarter";

export type GoalStatus = "active" | "achieved" | "dropped";

/** A long-term goal for one account. `period` is one period of its horizon: `2026`, `2026-H2`, or `2026-Q4`. */
export type Goal = {
  id: string;
  accountId: string;
  title: string;
  notes: string | null;
  horizon: GoalHorizon;
  period: string;
  status: GoalStatus;
  /** A goal of a longer horizon, in an enclosing period, that this one supports. */
  parentGoalId: string | null;
  createdAt: string;
  updatedAt: string;
  closedAt: string | null;
};

export type CreateGoalRequest = {
  accountId: string;
  title: string;
  notes?: string | null;
  horizon: GoalHorizon;
  period: string;
  parentGoalId?: string | null;
};

export type UpdateGoalRequest = {
  id: string;
  title?: string;
  notes?: string | null;
  horizon?: GoalHorizon;
  period?: string;
  status?: GoalStatus;
  parentGoalId?: string | null;
};
