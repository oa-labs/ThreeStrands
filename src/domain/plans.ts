import type { Note } from "./notes";

/** One item of a day's plan with its current state (`src-tauri/src/db/daily_plan.rs`). */
export type DailyPlanItem = {
  /** The canonical target it names, or `line:<offset>` for free text. */
  key: string;
  kind: import("../dailyPlan").PlanItemKind;
  reference: import("../noteEntities").NoteReference | null;
  title: string;
  state: "open" | "inProgress" | "done" | "cancelled" | "text" | "unavailable";
  marker: import("../dailyPlan").PlanMarker | null;
  /** The task's id as Tasks lists it (`note:<note>:<marker>` for a note task). */
  taskId: string | null;
  accountId: string | null;
  goal: { id: string; title: string } | null;
  contactId: string | null;
  /** Plan days within `PLAN_HISTORY_DAYS` up to the plan's date on which this target was carried. */
  carryCount: number;
  start: number;
  end: number;
};

/** The plan in a day's daily note. `revision` is the note's version, or null without a note. */
export type DailyPlan = { date: string; noteId: string; revision: string | null; items: DailyPlanItem[]; notToday: DailyPlanItem[] };

export type PlanSave = { note: Note; changed: string[]; already: string[]; previousBody: string };

/** One place in a saved plan, in order: an item already there, or a new one (`carried` from that plan date). */
export type PlanEntry = { kind: "existing"; key: string } | { kind: "add"; addition: import("../dailyPlan").PlanAddition; carried?: string | null };

/** A decision about earlier unfinished work, written under `### Not today`. */
export type NotTodayEntry = { reference: import("../noteEntities").NoteReference; label: string; decision: { kind: "deferred"; date: string } | { kind: "dropped" } };

/** Everything Plan Today saves at once (`src-tauri/src/db/plan_save.rs`). Unnamed existing items stay where they are. */
export type PlanChanges = {
  items: PlanEntry[];
  remove: string[];
  notToday: NotTodayEntry[];
};

/** What a plan save did; retrying its `operationId` returns the same result. */
export type PlanSaveResult = { operationId: string; note: Note; added: string[]; removed: string[]; notToday: string[]; already: string[]; changed: boolean };

/** Carry count and planned days (oldest first) of one plan item key over a range. */
export type PlanHistory = { target: string; carryCount: number; plannedDays: string[] };

export type PlanSourceKind = "suggested" | "tasks" | "starredMail" | "promises" | "keepInTouch" | "goals" | "notes";

export type PlanCandidateReason = "overdue" | "dueToday" | "inProgress" | "waiting" | "open" | "promise" | "keepInTouch" | "starred" | "goal" | "goalTask" | "noteTask";

/** What adding a candidate takes: the item itself, or a task made first. */
export type PlanCandidateAction =
  | { kind: "link"; addition: import("../dailyPlan").PlanAddition }
  | { kind: "makeTask"; threadId: string; messageId: string }
  | { kind: "taskForm"; threadId: string; accountId: string; messageId?: string | null }
  | { kind: "newTaskForGoal"; goalId: string; accountId: string };

export type PlanCandidate = {
  /** The plan item key adding it produces; a conversation's target before its task exists; `goal:<id>` for a goal. */
  key: string;
  title: string;
  reason: PlanCandidateReason;
  detail: string | null;
  accountId: string | null;
  due: string | null;
  taskId: string | null;
  threadId: string | null;
  contactId: string | null;
  goal: { id: string; title: string } | null;
  /** A goal's task: the days it was planned in the goal's period. */
  plannedDays: string[];
  /** A goal: its open tasks. */
  openTasks: number | null;
  /** Already a plan item on the plan's date. */
  planned: boolean;
  /** A note task's origin (`"ai"` for a meeting follow-through task); absent for other sources and the user's own note tasks. */
  origin?: string | null;
  action: PlanCandidateAction;
};

export type PlanSourcePage = { candidates: PlanCandidate[]; next: string | null };
