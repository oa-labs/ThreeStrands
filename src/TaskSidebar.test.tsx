import { refreshSyncedData } from "./refreshSyncedData";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { createRef } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { TaskSidebar, type TaskWorkspaceHandle } from "./TaskSidebar";
import { mailClient } from "./data/client";
import { expectPrimaryActionLast, expectSharedButtons } from "./test/sharedButtons";
import type { Goal, TaskAttachment, ThreadTask, WorkspaceFile } from "./domain";
import { formatPeriod, periodFor, shiftPeriod } from "./goals";
import { runWorkspaceCommand, workspaceCommandAvailable } from "./workspaceCommands";

vi.mock("./refreshSyncedData", () => ({ refreshSyncedData: vi.fn(async () => {}) }));

function workspaceTask(id: string, overrides: Partial<ThreadTask> = {}): ThreadTask {
  return {
    id, accountId: "you@example.com", threadId: null, sourceMessageId: null, subjectSnapshot: null,
    title: id, notes: null, kind: "action", dueKind: "none", dueValue: null, timeZone: null,
    repeatIntervalDays: null, status: "open", completionSource: null, evidenceText: null, waitAfter: null,
    createdAt: "2026-09-19T10:00:00Z", updatedAt: "2026-09-19T10:00:00Z", completedAt: null,
    ...overrides,
  };
}

function localDate(offsetDays: number): string {
  const date = new Date();
  date.setDate(date.getDate() + offsetDays);
  return `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, "0")}-${String(date.getDate()).padStart(2, "0")}`;
}

async function openTask(title: string) {
  fireEvent.click(await screen.findByText(title, { selector: "strong" }));
  return within(await screen.findByRole("complementary", { name: "Task context" }));
}

describe("TaskSidebar", () => {
  beforeEach(() => {
    vi.spyOn(mailClient, "listNoteTasks").mockResolvedValue([]);
    vi.spyOn(mailClient, "noteTaskWarnings").mockResolvedValue([]);
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
    localStorage.clear();
  });

  it("pulls device changes while preserving account, task view, search, selection, and unsaved details", async () => {
    let finish!: () => void;
    vi.mocked(refreshSyncedData).mockImplementationOnce(() => new Promise<void>((resolve) => { finish = resolve; }));
    const first = workspaceTask("first", { title: "First", notes: "Original notes" });
    const second = workspaceTask("second", { title: "Second" });
    const list = vi.spyOn(mailClient, "listTasks").mockResolvedValue([first, second]);
    const update = vi.spyOn(mailClient, "updateTask");
    render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);
    fireEvent.click(await screen.findByRole("button", { name: "List" }));
    await screen.findByText("First", { selector: "strong" });
    fireEvent.change(screen.getByRole("searchbox", { name: "Search tasks" }), { target: { value: "First" } });
    fireEvent.click(screen.getByRole("button", { name: /^All/ }));
    const description = screen.getByRole("textbox", { name: "Description" });
    fireEvent.change(description, { target: { value: "Unfinished local detail" } });
    list.mockResolvedValue([{ ...first, notes: "Peer detail" }, second]);
    fireEvent.wheel(screen.getByLabelText("Task list"), { deltaY: -100 });
    expect(screen.getByText("Refreshing…")).toBeInTheDocument();
    await waitFor(() => expect(refreshSyncedData).toHaveBeenCalled());
    await act(async () => { finish(); });
    await waitFor(() => expect(screen.queryByText("Refreshing…")).not.toBeInTheDocument());
    expect(list).toHaveBeenLastCalledWith("you@example.com");
    expect(screen.getByRole("searchbox", { name: "Search tasks" })).toHaveValue("First");
    expect(screen.getByRole("button", { name: /^All/ })).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue("First");
    expect(description).toHaveValue("Unfinished local detail");
    expect(update).not.toHaveBeenCalled();
  });

  it("leaves task board scrolling free of refresh gestures", async () => {
    const refresh = vi.mocked(refreshSyncedData);
    refresh.mockClear();
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([workspaceTask("first")]);
    const view = render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);
    fireEvent.click(screen.getByRole("button", { name: "Board" }));
    await screen.findByText("first", { selector: "strong" });
    fireEvent.wheel(view.container.querySelector(".task-board-cards")!, { deltaY: -100 });
    expect(refresh).not.toHaveBeenCalled();
  });

  it("includes note tasks without inventing an account or due date, and writes completion to the note", async () => {
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([]);
    vi.spyOn(mailClient, "listGoals").mockResolvedValue([]);
    vi.spyOn(mailClient, "noteTaskWarnings").mockResolvedValue([]);
    const record = { id: "note:daily:2026-11-10:marker", markerId: "marker", noteId: "daily:2026-11-10", noteTitle: "2026-11-10", title: "Send proposal", checked: false, updatedAt: "v1", completedAt: null as string | null, conflicted: false };
    vi.spyOn(mailClient, "listNoteTasks").mockImplementation(async () => [{ ...record }]);
    const ordinary = vi.spyOn(mailClient, "setTaskStatus");
    const patch = vi.spyOn(mailClient, "patchNoteItem").mockImplementation(async (_id, _marker, _expected, checked) => {
      record.checked = checked!; record.updatedAt = "v2"; record.completedAt = checked ? new Date().toISOString() : null;
      return { id: record.noteId, title: record.noteTitle, dailyDate: "2026-11-10", body: "- (x) Send proposal", updatedAt: "v2", createdAt: "v1", trashed: false, trashedAt: null };
    });
    const open = vi.fn();
    render(<TaskSidebar accountId={null} onOpenThread={vi.fn()} onOpenNote={open} />);
    expect(await screen.findByText("Send proposal", { selector: "strong" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Note · 2026-11-10" }));
    expect(open).toHaveBeenCalledWith(record.noteId, record.markerId);
    fireEvent.click(screen.getByRole("button", { name: "Complete Send proposal" }));
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    const reopened = await within(screen.getByRole("region", { name: "Done" })).findByRole("button", { name: "Reopen Send proposal" });
    expect(reopened.closest("article")).toHaveAttribute("data-column-arrival", "right");
    expect(patch).toHaveBeenCalledWith(record.noteId, "marker", "v1", true, undefined);
    expect(ordinary).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "List" }));
    fireEvent.click(screen.getByRole("button", { name: /^Completed/ }));
    expect(await screen.findByRole("button", { name: "Reopen Send proposal" })).toBeInTheDocument();
    expect(screen.queryByRole("textbox", { name: "Due date" })).not.toBeInTheDocument();
  });

  it("Added by Me leaves out tasks the AI wrote from a meeting summary, on the board and in the list", async () => {
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([workspaceTask("mine", { title: "Call the landlord" })]);
    vi.spyOn(mailClient, "listGoals").mockResolvedValue([]);
    vi.spyOn(mailClient, "noteTaskWarnings").mockResolvedValue([]);
    const note = { noteId: "meeting", noteTitle: "Marketing Review", checked: false, updatedAt: "v1", completedAt: null, conflicted: false };
    vi.spyOn(mailClient, "listNoteTasks").mockResolvedValue([
      { ...note, id: "note:meeting:ai", markerId: "ai", title: "Modify the budget", origin: "ai" },
      { ...note, id: "note:meeting:typed", markerId: "typed", title: "Book the venue" },
    ]);
    render(<TaskSidebar accountId={null} onOpenThread={vi.fn()} />);
    const views = await screen.findByRole("navigation", { name: "Task views" });
    const todo = await screen.findByRole("region", { name: "To Do" });
    await waitFor(() => expect(todo).toHaveTextContent("Modify the budget"));
    fireEvent.click(within(views).getByRole("button", { name: /^Added by Me/ }));
    expect(within(views).getByRole("button", { name: /^Added by Me/ })).toHaveAttribute("aria-pressed", "true");
    expect(todo).not.toHaveTextContent("Modify the budget");
    expect(todo).toHaveTextContent("Book the venue");
    expect(todo).toHaveTextContent("Call the landlord");
    expect(screen.getByRole("region", { name: "Done" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "List" }));
    expect(screen.queryByText("Modify the budget", { selector: "strong" })).not.toBeInTheDocument();
    expect(screen.getByText("Book the venue", { selector: "strong" })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Anytime" })).toBeInTheDocument();
  });

  it("includes note tasks and their warnings under an explicit account scope", async () => {
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([]);
    vi.spyOn(mailClient, "listGoals").mockResolvedValue([]);
    const record = { id: "note:daily:2026-11-10:marker", markerId: "marker", noteId: "daily:2026-11-10", noteTitle: "2026-11-10", title: "Send proposal", checked: false, updatedAt: "v1", completedAt: null as string | null, conflicted: false };
    const notes = vi.spyOn(mailClient, "listNoteTasks").mockResolvedValue([record]);
    const warnings = vi.spyOn(mailClient, "noteTaskWarnings").mockResolvedValue([["n-warn", "Drafts", "Could not index"]]);
    const open = vi.fn();
    render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} onOpenNote={open} />);
    expect(await screen.findByText("Send proposal", { selector: "strong" })).toBeInTheDocument();
    expect(screen.getByRole("alert")).toHaveTextContent("Drafts: Could not index.");
    expect(notes).toHaveBeenCalled();
    expect(warnings).toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Note · 2026-11-10" }));
    expect(open).toHaveBeenCalledWith(record.noteId, record.markerId);
  });

  it("stays read-only until Add Task opens the quick-add dialog", async () => {
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([]);
    const onCreateTask = vi.fn();
    render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} onCreateTask={onCreateTask} />);

    await screen.findByText("No open tasks");
    const workspace = screen.getByRole("region", { name: "Tasks" });
    expect(within(workspace).queryByRole("textbox")).not.toBeInTheDocument();
    expect(within(workspace).queryByRole("combobox")).not.toBeInTheDocument();
    const addTask = screen.getByRole("button", { name: "Add Task…" });
    addTask.focus();
    fireEvent.click(addTask);

    const dialog = screen.getByRole("dialog", { name: "Add Task" });
    expect(dialog).toHaveAttribute("data-shortcut-scope", "modal");
    expect(workspace.querySelector("input:not([type=search]), select, textarea")).toBeNull();
    expect(within(dialog).getByRole("textbox", { name: "Task Title" })).toHaveFocus();
    expect(within(dialog).getByRole("textbox", { name: "Task Title" })).toHaveAttribute("writingsuggestions", "false");
    expect(workspace.closest('[aria-hidden="true"]')).not.toBeNull();
    expectPrimaryActionLast(within(dialog).getByRole("button", { name: "Add Task" }).parentElement!);

    fireEvent.change(within(dialog).getByRole("textbox", { name: "Task Title" }), { target: { value: "Unsent" } });
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("dialog", { name: "Add Task" })).not.toBeInTheDocument();
    expect(addTask).toHaveFocus();
    expect(onCreateTask).not.toHaveBeenCalled();
  });

  it("keeps the typed title and shows the error in the dialog when adding fails", async () => {
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([]);
    const onCreateTask = vi.fn()
      .mockRejectedValueOnce(new Error("Database is locked"))
      .mockResolvedValueOnce(workspaceTask("task-1", { title: "Retry me" }));
    render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} onCreateTask={onCreateTask} />);

    fireEvent.click(await screen.findByRole("button", { name: "Add Task…" }));
    const dialog = screen.getByRole("dialog", { name: "Add Task" });
    const input = within(dialog).getByRole("textbox", { name: "Task Title" });
    fireEvent.change(input, { target: { value: "Retry me" } });
    fireEvent.keyDown(input, { key: "Enter", metaKey: true });

    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Database is locked");
    expect(input).toHaveValue("Retry me");
    fireEvent.click(within(dialog).getByRole("button", { name: "Add Task" }));
    await waitFor(() => expect(onCreateTask).toHaveBeenCalledTimes(2));
    expect(await within(dialog).findByRole("status")).toHaveTextContent("Added “Retry me”");
    expect(within(dialog).queryByRole("alert")).not.toBeInTheDocument();
  });

  it("renders tasks and lets the user complete them", async () => {
    const task: ThreadTask = {
      id: "task-1",
      accountId: "you@example.com",
      threadId: "thread-1",
      sourceMessageId: null,
      subjectSnapshot: "Website setup",
      title: "Set up the website",
      notes: null,
      kind: "action",
      dueKind: "none",
      dueValue: null,
      timeZone: null,
      repeatIntervalDays: null,
      status: "open",
      completionSource: null,
      evidenceText: null,
      waitAfter: null,
      createdAt: "2026-09-19T10:01:00Z",
      updatedAt: "2026-09-19T10:01:00Z",
      completedAt: null,
    };
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([task]);
    const setStatus = vi.spyOn(mailClient, "setTaskStatus").mockResolvedValue({ ...task, status: "completed", completionSource: "user" });
    localStorage.setItem("threestrands.tasks.layout", "list");
    render(<TaskSidebar accountId={null} onOpenThread={vi.fn()} />);

    const card = (await screen.findByText("Set up the website", { selector: "strong" })).closest("article")!;
    fireEvent.click(within(card).getByRole("button", { name: "Complete Set up the website" }));
    await waitFor(() => expect(setStatus).toHaveBeenCalledWith("task-1", "completed"));
  });

  it("offers an undo toast and an aria-live announcement when completing a task", async () => {
    const task = workspaceTask("task-1", { title: "Set up the website" });
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([task]);
    const setTaskStatus = vi.spyOn(mailClient, "setTaskStatus")
      .mockResolvedValueOnce({ ...task, status: "completed" })
      .mockResolvedValueOnce({ ...task, status: "open" });
    localStorage.setItem("threestrands.tasks.layout", "list");
    render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);

    const card = (await screen.findByText("Set up the website", { selector: "strong" })).closest("article")!;
    fireEvent.click(within(card).getByRole("button", { name: "Complete Set up the website" }));
    const undo = await screen.findByRole("button", { name: "Undo" });
    expect(screen.getByText("Completed: Set up the website")).toBeInTheDocument();

    fireEvent.click(undo);
    await waitFor(() => expect(setTaskStatus).toHaveBeenLastCalledWith("task-1", "open"));
    expect(screen.queryByRole("button", { name: "Undo" })).not.toBeInTheDocument();
    expect(screen.getByText("Reopened: Set up the website")).toBeInTheDocument();
  });

  it("groups an overdue task separately from Today in the list layout and colors its due label", async () => {
    const tasks = [
      workspaceTask("overdue", { dueKind: "date", dueValue: localDate(-14) }),
      workspaceTask("today", { dueKind: "date", dueValue: localDate(0) }),
    ];
    vi.spyOn(mailClient, "listTasks").mockResolvedValue(tasks);
    localStorage.setItem("threestrands.tasks.layout", "list");
    const { container } = render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);

    await screen.findByRole("heading", { name: "Overdue" });
    const overdueSection = screen.getByRole("heading", { name: "Overdue" }).closest("section");
    const todaySection = screen.getByRole("heading", { name: "Today" }).closest("section");
    expect(overdueSection?.querySelector("#task-overdue")).not.toBeNull();
    expect(overdueSection?.querySelector("#task-today")).toBeNull();
    expect(todaySection?.querySelector("#task-today")).not.toBeNull();
    expect(container.querySelector("#task-overdue .task-due-overdue")).not.toBeNull();
    expect(container.querySelector("#task-today .task-due-overdue")).toBeNull();
  });

  it("labels due dates relative to today", async () => {
    const tasks = [
      workspaceTask("today", { dueKind: "date", dueValue: localDate(0) }),
      workspaceTask("tomorrow", { dueKind: "date", dueValue: localDate(1) }),
      workspaceTask("yesterday", { dueKind: "date", dueValue: localDate(-1) }),
    ];
    vi.spyOn(mailClient, "listTasks").mockResolvedValue(tasks);
    localStorage.setItem("threestrands.tasks.layout", "list");
    render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);

    const todayCard = (await screen.findByText("today", { selector: "strong" })).closest("article")!;
    expect(within(todayCard).getByText("Today")).toBeInTheDocument();
    const tomorrowCard = screen.getByText("tomorrow", { selector: "strong" }).closest("article")!;
    expect(within(tomorrowCard).getByText("Tomorrow")).toBeInTheDocument();
    const yesterdayCard = screen.getByText("yesterday", { selector: "strong" }).closest("article")!;
    expect(within(yesterdayCard).getByText("Yesterday")).toBeInTheDocument();
  });

  it("saves a due date and timezone from the dialog and holds back an invalid timezone", async () => {
    let saved = workspaceTask("plan", { title: "Plan launch" });
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([saved]);
    const updateTask = vi.spyOn(mailClient, "updateTask").mockImplementation(async (request) => {
      saved = { ...saved, ...request };
      return saved;
    });
    render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);

    const dialog = await openTask("Plan launch");
    fireEvent.change(dialog.getByRole("combobox", { name: "Due" }), { target: { value: "datetime" } });
    fireEvent.change(dialog.getByLabelText("Due Date and Time"), { target: { value: "2030-10-02T14:30" } });
    fireEvent.change(dialog.getByRole("combobox", { name: "Timezone" }), { target: { value: "America/New Yok" } });
    fireEvent.blur(dialog.getByRole("combobox", { name: "Timezone" }));

    expect(await dialog.findByRole("alert")).toHaveTextContent("Choose a valid timezone");
    expect(updateTask).not.toHaveBeenCalled();

    fireEvent.change(dialog.getByRole("combobox", { name: "Timezone" }), { target: { value: "Asia/Tokyo" } });
    fireEvent.blur(dialog.getByRole("combobox", { name: "Timezone" }));
    await waitFor(() => expect(updateTask).toHaveBeenCalledWith({
      id: "plan", dueKind: "datetime", dueValue: new Date("2030-10-02T14:30").toISOString(), timeZone: "Asia/Tokyo",
    }));
    expect(dialog.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("preserves the entered date when switching the dialog's due type between date and date-and-time", async () => {
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([workspaceTask("plan", { title: "Plan launch" })]);
    vi.spyOn(mailClient, "updateTask").mockImplementation(async (request) => ({ ...workspaceTask("plan", { title: "Plan launch" }), ...request }));
    render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);

    const dialog = await openTask("Plan launch");
    fireEvent.change(dialog.getByRole("combobox", { name: "Due" }), { target: { value: "date" } });
    fireEvent.change(dialog.getByLabelText("Due Date"), { target: { value: "2030-10-01" } });
    fireEvent.change(dialog.getByRole("combobox", { name: "Due" }), { target: { value: "datetime" } });
    expect(dialog.getByLabelText("Due Date and Time")).toHaveValue("2030-10-01T09:00");

    fireEvent.change(dialog.getByRole("combobox", { name: "Due" }), { target: { value: "date" } });
    expect(dialog.getByLabelText("Due Date")).toHaveValue("2030-10-01");
  });

  it("hides completed tasks older than a few days from the board's Done column", async () => {
    const stale = new Date(Date.now() - 10 * 24 * 60 * 60 * 1000).toISOString();
    const recent = new Date(Date.now() - 1 * 24 * 60 * 60 * 1000).toISOString();
    const tasks = [
      workspaceTask("stale", { status: "completed", completedAt: stale }),
      workspaceTask("recent", { status: "completed", completedAt: recent }),
    ];
    vi.spyOn(mailClient, "listTasks").mockResolvedValue(tasks);
    render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);

    await screen.findByRole("heading", { name: "Done" });
    expect(await screen.findByText("recent", { selector: "strong" })).toBeInTheDocument();
    expect(screen.queryByText("stale", { selector: "strong" })).not.toBeInTheDocument();

    const done = screen.getByRole("region", { name: "Done" });
    const showOlder = within(done).getByRole("button", { name: "Show 1 older completed" });
    expect(showOlder).toHaveAttribute("aria-expanded", "false");
    fireEvent.click(showOlder);
    expect(within(done).getByText("stale", { selector: "strong" })).toBeInTheDocument();
    fireEvent.click(within(done).getByRole("button", { name: "Hide older completed" }));
    expect(within(done).queryByText("stale", { selector: "strong" })).not.toBeInTheDocument();
  });

  it("explains an empty Done column when only older completed tasks exist", async () => {
    const stale = new Date(Date.now() - 10 * 24 * 60 * 60 * 1000).toISOString();
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([workspaceTask("stale", { status: "completed", completedAt: stale })]);
    render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);

    const done = await screen.findByRole("region", { name: "Done" });
    expect(await within(done).findByRole("button", { name: "Show 1 older completed" })).toBeInTheDocument();
    expect(done).not.toHaveTextContent("No tasks");
    expect(screen.getByRole("region", { name: "To Do" })).toHaveTextContent("No tasks");
  });

  it("shows the full title, task kind, and email source on board cards without repeating the subject", async () => {
    const longTitle = "Email Crunchtime Sync Errors to management before the Thursday review";
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([
      workspaceTask("follow", { title: longTitle, kind: "follow_up", threadId: "thread-1", subjectSnapshot: "Re: Data quality" }),
      workspaceTask("wait", { title: "Hear back from venue", kind: "waiting_for" }),
      workspaceTask("plain", { title: "Standalone errand" }),
    ]);
    const { container } = render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);

    const follow = await waitFor(() => {
      const card = container.querySelector("#task-follow") as HTMLElement;
      expect(card).not.toBeNull();
      return card;
    });
    expect(within(follow).getByText(longTitle, { selector: "strong" })).toBeInTheDocument();
    expect(within(follow).getByText("Follow up")).toBeInTheDocument();
    // The indicator names the conversation to tooltips and screen readers, but the subject is never visible text.
    expect(within(follow).getByText("From email: Re: Data quality")).toHaveClass("sr-only");
    expect(follow.querySelector(".task-card-source")).toHaveAttribute("title", "From email: Re: Data quality");
    expect(container.querySelector("#task-wait")).toHaveTextContent("Waiting");
    expect(container.querySelector("#task-wait")).not.toHaveTextContent("From an email");
    expect(container.querySelector("#task-plain .task-card-meta")).toBeNull();
  });

  it("shows the selected task visually in the list layout", async () => {
    const tasks = [workspaceTask("task-1", { title: "First" }), workspaceTask("task-2", { title: "Second" })];
    vi.spyOn(mailClient, "listTasks").mockResolvedValue(tasks);
    localStorage.setItem("threestrands.tasks.layout", "list");
    const { container } = render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);

    fireEvent.click(await screen.findByText("Second", { selector: "strong" }));
    expect(container.querySelector("#task-task-2")).toHaveClass("selected");
    expect(container.querySelector("#task-task-2")).toHaveAttribute("aria-current", "true");
    expect(container.querySelector("#task-task-1")).not.toHaveClass("selected");
  });

  it("lets the user dismiss the error banner", async () => {
    vi.spyOn(mailClient, "listTasks").mockRejectedValue(new Error("Could not load tasks"));
    render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);

    expect(await screen.findByRole("alert")).toHaveTextContent("Could not load tasks");
    fireEvent.click(screen.getByRole("button", { name: "Dismiss Error" }));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("keeps the quick-add dialog open after creating a task for batch entry", async () => {
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([]);
    const onCreateTask = vi.fn()
      .mockResolvedValueOnce(workspaceTask("task-1", { title: "First" }))
      .mockResolvedValueOnce(workspaceTask("task-2", { title: "Second" }));
    render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} onCreateTask={onCreateTask} />);

    fireEvent.click(await screen.findByRole("button", { name: "Add Task…" }));
    const dialog = screen.getByRole("dialog", { name: "Add Task" });
    const input = within(dialog).getByRole("textbox", { name: "Task Title" });
    fireEvent.change(input, { target: { value: "First" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Add Task" }));
    await waitFor(() => expect(onCreateTask).toHaveBeenCalledWith("First"));

    await waitFor(() => expect(input).toHaveValue(""));
    expect(input).toHaveFocus();
    fireEvent.change(input, { target: { value: "Second" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Add Task" }));
    await waitFor(() => expect(onCreateTask).toHaveBeenCalledWith("Second"));
    fireEvent.click(within(dialog).getByRole("button", { name: "Done" }));
    expect(screen.queryByRole("dialog", { name: "Add Task" })).not.toBeInTheDocument();
  });

  it("requires an account for a task added from All accounts", async () => {
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([]);
    const onCreateTask = vi.fn().mockResolvedValue(workspaceTask("work-task", { accountId: "work@example.com" }));
    render(<TaskSidebar accountId={null} accountOptions={["you@example.com", "work@example.com"]} onOpenThread={vi.fn()} onCreateTask={onCreateTask} />);
    expect(screen.getByText("All accounts")).toBeInTheDocument();
    fireEvent.click(await screen.findByRole("button", { name: "Add Task…" }));
    const form = screen.getByRole("dialog", { name: "Add Task" });
    fireEvent.change(within(form).getByRole("textbox", { name: "Task Title" }), { target: { value: "Review proposal" } });
    expect(within(form).getByRole("button", { name: "Add Task" })).toBeDisabled();
    expect(onCreateTask).not.toHaveBeenCalled();
    fireEvent.change(within(form).getByRole("combobox", { name: "Account" }), { target: { value: "work@example.com" } });
    fireEvent.click(within(form).getByRole("button", { name: "Add Task" }));
    await waitFor(() => expect(onCreateTask).toHaveBeenCalledWith("Review proposal", "work@example.com"));
  });

  it("adds a task under the only calendar account when there is no mail account", async () => {
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([]);
    vi.spyOn(mailClient, "listGoals").mockResolvedValue([]);
    const onCreateTask = vi.fn().mockResolvedValue(workspaceTask("cal-task", { accountId: "cal@example.com", title: "Book the venue" }));
    render(<TaskSidebar accountId={null} accountOptions={["cal@example.com"]} onOpenThread={vi.fn()} onCreateTask={onCreateTask} />);
    fireEvent.click(await screen.findByRole("button", { name: "Add Task…" }));
    const form = screen.getByRole("dialog", { name: "Add Task" });
    expect(within(form).queryByRole("combobox", { name: "Account" })).not.toBeInTheDocument();
    fireEvent.change(within(form).getByRole("textbox", { name: "Task Title" }), { target: { value: "Book the venue" } });
    fireEvent.click(within(form).getByRole("button", { name: "Add Task" }));
    await waitFor(() => expect(onCreateTask).toHaveBeenCalledWith("Book the venue", "cal@example.com"));
    expect(await within(form).findByRole("status")).toHaveTextContent("Added “Book the venue”");
  });

  it("offers a follow-up draft for a due follow-up task", async () => {
    const task: ThreadTask = {
      id: "follow-up-1",
      accountId: "you@example.com",
      threadId: "thread-1",
      sourceMessageId: "message-1",
      subjectSnapshot: "Website setup",
      title: "Check in with the client",
      notes: "Ask whether the launch date is still on track.",
      kind: "follow_up",
      dueKind: "date",
      dueValue: "2020-01-01",
      timeZone: "America/New_York",
      repeatIntervalDays: null,
      status: "open",
      completionSource: null,
      evidenceText: null,
      waitAfter: null,
      createdAt: "2020-01-01T10:00:00Z",
      updatedAt: "2020-01-01T10:00:00Z",
      completedAt: null,
    };
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([task]);
    const draftFollowUp = vi.fn();
    render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} onDraftFollowUp={draftFollowUp} />);

    fireEvent.click(await screen.findByRole("button", { name: "Draft Follow-Up" }));
    expect(draftFollowUp).toHaveBeenCalledWith(task);
  });

  it("shows the account email and a task count in the header, like the mail inbox header", async () => {
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([]);
    render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} onCreateTask={vi.fn(async (title) => workspaceTask("created", { title }))} />);

    await waitFor(() => expect(screen.getByText("No open tasks")).toBeInTheDocument());
    const header = screen.getByRole("region", { name: "Tasks" }).querySelector<HTMLElement>(".tasks-sidebar-header")!;
    expect(within(header).getByText("you@example.com", { exact: false })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Check schedule" })).not.toBeInTheDocument();
    const addTask = screen.getByRole("button", { name: "Add Task…" });
    expect(addTask).toHaveClass("btn", "task-add-button");
    expect(addTask).toHaveTextContent("Add Task");
    expect(addTask.querySelector("svg")).not.toBeNull();
    expectSharedButtons(screen.getByRole("region", { name: "Tasks" }).querySelector(".tasks-sidebar-header-actions")!);
    expect(screen.getByRole("group", { name: "Task layout" })).toHaveClass("segmented");
    expect(screen.queryByRole("tooltip")).not.toBeInTheDocument();
  });

  it("creates a task from its title and selects it without opening the task details, so batch entry continues", async () => {
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([]);
    const created = workspaceTask("new-task", { title: "Call the contractor" });
    const onCreateTask = vi.fn().mockResolvedValue(created);
    const { container } = render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} onCreateTask={onCreateTask} />);

    fireEvent.click(await screen.findByRole("button", { name: "Add Task…" }));
    const form = screen.getByRole("dialog", { name: "Add Task" });
    fireEvent.change(within(form).getByRole("textbox", { name: "Task Title" }), { target: { value: "  Call the contractor  " } });
    fireEvent.click(within(form).getByRole("button", { name: "Add Task" }));

    await waitFor(() => expect(onCreateTask).toHaveBeenCalledWith("Call the contractor"));
    await waitFor(() => expect(container.querySelector("#task-new-task")).toHaveAttribute("aria-current", "true"));
    // Only the quick-add dialog is open; the new task's details stay closed.
    expect(screen.getAllByRole("dialog").map((dialog) => dialog.getAttribute("aria-label"))).toEqual(["Add Task"]);
    expect(within(form).getByRole("textbox", { name: "Task Title" })).toHaveFocus();
  });

  it("filters the task list by date, waiting status, and completion without repeating email subjects", async () => {
    const tasks = [
      workspaceTask("overdue", { dueKind: "date", dueValue: localDate(-1), threadId: "thread-1", subjectSnapshot: "Old email subject" }),
      workspaceTask("today", { dueKind: "date", dueValue: localDate(0) }),
      workspaceTask("upcoming", { dueKind: "date", dueValue: localDate(1) }),
      workspaceTask("anytime"),
      workspaceTask("waiting", { kind: "waiting_for" }),
      workspaceTask("completed", { status: "completed" }),
    ];
    vi.spyOn(mailClient, "listTasks").mockResolvedValue(tasks);
    const { container } = render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);

    const views = await screen.findByRole("navigation", { name: "Task views" });
    fireEvent.click(screen.getByRole("button", { name: "List" }));
    await waitFor(() => expect(container.querySelectorAll(".task-card")).toHaveLength(5));
    expect(container.querySelector(".task-card-source")).toHaveAttribute("title", "From email: Old email subject");
    expect(container.querySelector(".task-card-source .sr-only")).toHaveTextContent("From email: Old email subject");
    expect(screen.getByRole("button", { name: "All" })).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByRole("heading", { name: "Overdue" })).toBeInTheDocument();

    for (const [name, expected] of [["Today", "today"], ["Upcoming", "upcoming"], ["Anytime", "anytime"], ["Waiting", "waiting"], ["Completed", "completed"]] as const) {
      fireEvent.click(within(views).getByRole("button", { name }));
      expect(container.querySelectorAll(".task-card")).toHaveLength(1);
      expect(container.querySelector(".task-card")).toHaveAttribute("id", `task-${expected}`);
      if (name === "Waiting") expect(container.querySelector(".task-card .task-card-kind")).toHaveTextContent("Waiting");
    }
    fireEvent.click(within(views).getByRole("button", { name: "Overdue" }));
    expect(container.querySelector(".task-card")).toHaveAttribute("id", "task-overdue");
  });

  it("opens the workspace as a three-column board by status and remembers the list layout", async () => {
    const tasks = [
      workspaceTask("todo", { title: "Draft agenda" }),
      workspaceTask("doing", { title: "Write proposal", status: "in_progress" }),
      workspaceTask("done", { title: "Book venue", status: "completed", completedAt: new Date().toISOString() }),
      workspaceTask("stale", { title: "Old errand", status: "completed", completedAt: "2020-01-01T00:00:00Z" }),
    ];
    vi.spyOn(mailClient, "listTasks").mockResolvedValue(tasks);
    render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);

    const todo = await screen.findByRole("region", { name: "To Do" });
    const doing = screen.getByRole("region", { name: "In Progress" });
    const done = screen.getByRole("region", { name: "Done" });
    await waitFor(() => expect(todo).toHaveTextContent("Draft agenda"));
    expect(doing).toHaveTextContent("Write proposal");
    expect(done).toHaveTextContent("Book venue");
    expect(done).not.toHaveTextContent("Old errand");
    expect(screen.getByRole("button", { name: "Board" })).toHaveAttribute("aria-pressed", "true");
    expect(within(todo).queryByRole("button", { name: /Move Draft agenda to To Do/ })).not.toBeInTheDocument();
    expect(within(done).queryByRole("button", { name: /Move Book venue to Done/ })).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "List" }));
    expect(screen.queryByRole("region", { name: "To Do" })).not.toBeInTheDocument();
    expect(screen.getByText("In progress")).toBeInTheDocument();
    expect(localStorage.getItem("threestrands.tasks.layout")).toBe("list");

    cleanup();
    render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);
    expect(await screen.findByRole("button", { name: "List" })).toHaveAttribute("aria-pressed", "true");
  });

  it("registers task commands for the selected task and layout", async () => {
    const tasks = [
      workspaceTask("todo", { title: "Draft agenda", threadId: "thread-1" }),
      workspaceTask("doing", { title: "Write proposal", status: "in_progress" }),
      workspaceTask("done", { title: "Book venue", status: "completed", completedAt: new Date().toISOString() }),
    ];
    vi.spyOn(mailClient, "listTasks").mockResolvedValue(tasks);
    const onOpenThread = vi.fn();
    render(<TaskSidebar accountId="you@example.com" onOpenThread={onOpenThread} />);
    await screen.findByRole("region", { name: "To Do" });

    // The first board task is selected: open, with a conversation.
    await waitFor(() => expect(workspaceCommandAvailable("tasks.openSelected")).toBe(true));
    expect(workspaceCommandAvailable("tasks.new")).toBe(true);
    expect(workspaceCommandAvailable("tasks.next")).toBe(true);
    expect(workspaceCommandAvailable("tasks.previous")).toBe(true);
    expect(workspaceCommandAvailable("tasks.openDetails")).toBe(true);
    expect(workspaceCommandAvailable("tasks.openSelected")).toBe(true);
    expect(workspaceCommandAvailable("tasks.completeSelected")).toBe(true);
    expect(workspaceCommandAvailable("tasks.reopenSelected")).toBe(false);
    expect(workspaceCommandAvailable("tasks.moveForward")).toBe(true);
    expect(workspaceCommandAvailable("tasks.moveBack")).toBe(false);
    expect(workspaceCommandAvailable("tasks.moveUpInColumn")).toBe(true);
    expect(workspaceCommandAvailable("tasks.moveDownInColumn")).toBe(true);
    expect(workspaceCommandAvailable("tasks.nextColumn")).toBe(true);
    expect(workspaceCommandAvailable("tasks.previousColumn")).toBe(true);
    expect(workspaceCommandAvailable("tasks.toggleLayout")).toBe(true);
    expect(workspaceCommandAvailable("tasks.nextView")).toBe(true);
    expect(workspaceCommandAvailable("tasks.previousView")).toBe(true);
    expect(workspaceCommandAvailable("tasks.focusGoals")).toBe(true);
    expect(workspaceCommandAvailable("tasks.linkGoal")).toBe(true);

    act(() => { runWorkspaceCommand("tasks.openSelected"); });
    expect(onOpenThread).toHaveBeenCalledWith("thread-1");

    // Selecting the completed task (no conversation) swaps the conditional set.
    fireEvent.click(await screen.findByText("Book venue", { selector: "strong" }));
    await waitFor(() => expect(workspaceCommandAvailable("tasks.reopenSelected")).toBe(true));
    expect(workspaceCommandAvailable("tasks.completeSelected")).toBe(false);
    expect(workspaceCommandAvailable("tasks.openSelected")).toBe(false);
    expect(workspaceCommandAvailable("tasks.moveForward")).toBe(false);
    expect(workspaceCommandAvailable("tasks.moveBack")).toBe(true);
    expect(workspaceCommandAvailable("tasks.moveUpInColumn")).toBe(false);
    expect(workspaceCommandAvailable("tasks.linkGoal")).toBe(true);

    // The list layout drops the board-only registrations.
    act(() => { runWorkspaceCommand("tasks.toggleLayout"); });
    await waitFor(() => expect(screen.queryByRole("region", { name: "To Do" })).not.toBeInTheDocument());
    expect(workspaceCommandAvailable("tasks.nextColumn")).toBe(false);
    expect(workspaceCommandAvailable("tasks.previousColumn")).toBe(false);
    expect(workspaceCommandAvailable("tasks.moveUpInColumn")).toBe(false);
    expect(workspaceCommandAvailable("tasks.next")).toBe(true);
    // All in list layout holds only active tasks, so selection lands back on
    // the first open task and its conditional set returns with it.
    expect(workspaceCommandAvailable("tasks.reopenSelected")).toBe(false);
    expect(workspaceCommandAvailable("tasks.completeSelected")).toBe(true);
  });

  it("shows task details beside the board using the shared context rail", async () => {
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([workspaceTask("todo", { title: "Draft agenda" })]);
    render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);

    await screen.findByRole("region", { name: "To Do" });
    expect(screen.queryByRole("region", { name: "Task Details" })).not.toBeInTheDocument();
    expect(screen.queryByRole("separator", { name: "Resize task detail" })).not.toBeInTheDocument();
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();

    const dialog = await openTask("Draft agenda");
    expect(dialog.getByRole("textbox", { name: "Title" })).toHaveValue("Draft agenda");
    const rail = screen.getByRole("complementary", { name: "Task context" });
    expect(rail).toHaveClass("context-panel");
    expect(within(rail).getByRole("heading", { name: "Task Details" }).querySelector(".context-row-glyph[aria-hidden='true'] svg")).toBeInTheDocument();
  });

  it("moves cards between columns with the status menu and keyboard handles, and undo restores the prior column", async () => {
    let current = workspaceTask("plan", { title: "Plan launch" });
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([current]);
    const setTaskStatus = vi.spyOn(mailClient, "setTaskStatus").mockImplementation(async (_id, status) => {
      current = { ...current, status };
      return current;
    });
    const ref = createRef<TaskWorkspaceHandle>();
    render(<TaskSidebar ref={ref} accountId="you@example.com" onOpenThread={vi.fn()} />);

    const trigger = await screen.findByRole("button", { name: "Change status of Plan launch" });
    expect(trigger).toHaveAccessibleDescription("Status: To Do");
    fireEvent.click(trigger);
    const menu = screen.getByRole("menu", { name: "Change status of Plan launch" });
    expect(within(menu).getAllByRole("menuitemradio").map((item) => item.textContent)).toEqual(["To Do", "In Progress", "Done"]);
    expect(within(menu).getByRole("menuitemradio", { name: "To Do" })).toHaveAttribute("aria-checked", "true");
    fireEvent.click(within(menu).getByRole("menuitemradio", { name: "In Progress" }));
    await waitFor(() => expect(setTaskStatus).toHaveBeenLastCalledWith("plan", "in_progress"));
    expect(await within(screen.getByRole("region", { name: "In Progress" })).findByText("Plan launch")).toBeInTheDocument();
    expect(screen.getByText("Started: Plan launch")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Change status of Plan launch" })).toHaveAccessibleDescription("Status: In Progress");

    act(() => ref.current?.moveSelected(1));
    await waitFor(() => expect(setTaskStatus).toHaveBeenLastCalledWith("plan", "completed"));
    fireEvent.click(await screen.findByRole("button", { name: "Undo" }));
    await waitFor(() => expect(setTaskStatus).toHaveBeenLastCalledWith("plan", "in_progress"));

    act(() => ref.current?.moveSelected(-1));
    await waitFor(() => expect(setTaskStatus).toHaveBeenLastCalledWith("plan", "open"));
    expect(await screen.findByText("Moved to To Do: Plan launch")).toBeInTheDocument();
    const calls = setTaskStatus.mock.calls.length;
    act(() => ref.current?.moveSelected(-1));
    expect(setTaskStatus).toHaveBeenCalledTimes(calls);
  });

  it("jumps between non-empty board columns while keeping the row position", async () => {
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([
      workspaceTask("todo-1"), workspaceTask("todo-2"),
      workspaceTask("done-1", { status: "completed", completedAt: new Date().toISOString() }),
    ]);
    const ref = createRef<TaskWorkspaceHandle>();
    const { container } = render(<TaskSidebar ref={ref} accountId="you@example.com" onOpenThread={vi.fn()} />);
    const selected = () => container.querySelector(".task-card.selected")?.id;

    await waitFor(() => expect(selected()).toBe("task-todo-1"));
    act(() => ref.current?.selectNext());
    expect(selected()).toBe("task-todo-2");
    // Up and down stay inside the column and stop at its ends instead of wrapping into the next column.
    act(() => ref.current?.selectNext());
    expect(selected()).toBe("task-todo-2");
    act(() => ref.current?.selectPrevious());
    act(() => ref.current?.selectPrevious());
    expect(selected()).toBe("task-todo-1");
    act(() => ref.current?.selectNext());
    act(() => ref.current?.selectAdjacentColumn(1));
    expect(selected()).toBe("task-done-1");
    act(() => ref.current?.selectAdjacentColumn(1));
    expect(selected()).toBe("task-done-1");
    act(() => ref.current?.selectAdjacentColumn(-1));
    expect(selected()).toBe("task-todo-1");
    act(() => ref.current?.toggleLayout());
    expect(screen.getByRole("button", { name: "List" })).toHaveAttribute("aria-pressed", "true");
  });

  it("cycles task views in both directions, wrapping and skipping Completed on the board, and restores the last view", async () => {
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([workspaceTask("todo-1")]);
    const ref = createRef<TaskWorkspaceHandle>();
    const { unmount } = render(<TaskSidebar ref={ref} accountId="you@example.com" onOpenThread={vi.fn()} />);
    const views = () => within(screen.getByRole("navigation", { name: "Task views" }));
    const active = () => views().getAllByRole("button").find((button) => button.getAttribute("aria-pressed") === "true")?.textContent;

    await screen.findByText("todo-1");
    expect(active()).toBe("All1");
    act(() => ref.current?.cycleView(1));
    expect(active()).toBe("Added by Me1");
    act(() => ref.current?.cycleView(1));
    expect(views().getByRole("button", { name: "Overdue" })).toHaveAttribute("aria-pressed", "true");
    act(() => ref.current?.cycleView(-1));
    act(() => ref.current?.cycleView(-1));
    act(() => ref.current?.cycleView(-1));
    // The board has no Completed view, so cycling back from All wraps to Waiting.
    expect(views().getByRole("button", { name: "Waiting" })).toHaveAttribute("aria-pressed", "true");
    act(() => ref.current?.cycleView(1));
    expect(active()).toBe("All1");
    act(() => ref.current?.toggleLayout());
    act(() => ref.current?.cycleView(-1));
    expect(views().getByRole("button", { name: "Completed" })).toHaveAttribute("aria-pressed", "true");
    act(() => ref.current?.cycleView(-1));
    expect(views().getByRole("button", { name: "Waiting" })).toHaveAttribute("aria-pressed", "true");
    expect(localStorage.getItem("threestrands.tasks.view")).toBe("Waiting");
    unmount();

    render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);
    await waitFor(() => expect(views().getByRole("button", { name: "Waiting" })).toHaveAttribute("aria-pressed", "true"));
  });

  it("falls back to All when the stored task view is unknown", async () => {
    localStorage.setItem("threestrands.tasks.view", "Someday");
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([]);
    render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);
    await screen.findByText("No open tasks");
    expect(within(screen.getByRole("navigation", { name: "Task views" })).getByRole("button", { name: "All" })).toHaveAttribute("aria-pressed", "true");
  });

  it("drops the Completed view and the Done column on the board when a date filter narrows open work", async () => {
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([
      workspaceTask("overdue", { title: "Pay invoice", dueKind: "date", dueValue: localDate(-1) }),
      workspaceTask("doing", { title: "Draft memo", status: "in_progress" }),
      workspaceTask("done", { title: "Book venue", status: "completed", completedAt: new Date().toISOString() }),
    ]);
    render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);

    const views = await screen.findByRole("navigation", { name: "Task views" });
    await screen.findByText("Book venue", { selector: "strong" });
    expect(within(views).queryByRole("button", { name: /Completed/ })).not.toBeInTheDocument();
    expect(within(views).getByRole("button", { name: "Overdue" })).toHaveTextContent("Overdue1");
    expect(within(views).getByRole("button", { name: "Today" })).toHaveTextContent(/^Today$/);
    expect(screen.getByRole("region", { name: "Done" })).toBeInTheDocument();

    fireEvent.click(within(views).getByRole("button", { name: "Overdue" }));
    expect(screen.queryByRole("region", { name: "Done" })).not.toBeInTheDocument();
    expect(screen.getByRole("region", { name: "To Do" })).toHaveTextContent("Pay invoice");
    expect(screen.getByRole("region", { name: "In Progress" })).toHaveTextContent("No tasks");

    fireEvent.click(screen.getByRole("button", { name: "List" }));
    fireEvent.click(within(screen.getByRole("navigation", { name: "Task views" })).getByRole("button", { name: "Completed" }));
    fireEvent.click(screen.getByRole("button", { name: "Board" }));
    expect(within(screen.getByRole("navigation", { name: "Task views" })).getByRole("button", { name: "All" })).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByRole("region", { name: "Done" })).toHaveTextContent("Book venue");
  });

  it("orders board cards by soonest due with overdue first and marks overdue and cancelled cards", async () => {
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([
      workspaceTask("undated", { title: "Undated" }),
      workspaceTask("later", { title: "Later", dueKind: "date", dueValue: localDate(5) }),
      workspaceTask("overdue", { title: "Overdue", dueKind: "date", dueValue: localDate(-2) }),
      workspaceTask("cancelled", { title: "Dropped", status: "cancelled", updatedAt: new Date().toISOString() }),
    ]);
    const { container } = render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);

    const todo = await screen.findByRole("region", { name: "To Do" });
    await waitFor(() => expect(within(todo).getAllByRole("article")).toHaveLength(3));
    expect(within(todo).getAllByRole("article").map((card) => card.id)).toEqual(["task-overdue", "task-later", "task-undated"]);
    expect(container.querySelector("#task-overdue")).toHaveClass("task-card-overdue");
    expect(container.querySelector("#task-later")).not.toHaveClass("task-card-overdue");
    expect(container.querySelector("#task-cancelled")).toHaveTextContent("Cancelled");
  });

  describe("dragging board cards", () => {
    const originalElementFromPoint = document.elementFromPoint;
    afterEach(() => {
      document.elementFromPoint = originalElementFromPoint;
    });

    async function renderDraggableBoard() {
      let current = workspaceTask("plan", { title: "Plan launch" });
      vi.spyOn(mailClient, "listTasks").mockResolvedValue([current, workspaceTask("other", { title: "Other", status: "in_progress" })]);
      const setTaskStatus = vi.spyOn(mailClient, "setTaskStatus").mockImplementation(async (_id, status) => {
        current = { ...current, status, completedAt: status === "completed" ? new Date().toISOString() : null };
        return current;
      });
      const view = render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);
      const card = await screen.findByText("Plan launch", { selector: "strong" });
      const main = card.closest("button") as HTMLButtonElement;
      main.setPointerCapture = vi.fn();
      main.releasePointerCapture = vi.fn();
      const point = (column: string) => {
        document.elementFromPoint = vi.fn(() => screen.getByRole("region", { name: column }));
      };
      return { ...view, main, point, setTaskStatus };
    }

    it("moves a card to the column it is dropped on and highlights the target while dragging", async () => {
      const { container, main, point, setTaskStatus } = await renderDraggableBoard();

      point("Done");
      fireEvent.pointerDown(main, { button: 0, pointerId: 1, clientX: 10, clientY: 10 });
      fireEvent.pointerMove(main, { pointerId: 1, clientX: 400, clientY: 20 });
      expect(screen.getByRole("region", { name: "Done" })).toHaveClass("drop-target");
      expect(container.querySelector("#task-plan")).toHaveClass("dragging");
      expect(container.querySelector(".task-drag-preview")).toHaveTextContent("Plan launch");

      fireEvent.pointerUp(main, { pointerId: 1, clientX: 400, clientY: 20 });
      fireEvent.click(main);
      await waitFor(() => expect(setTaskStatus).toHaveBeenCalledWith("plan", "completed"));
      expect(container.querySelector(".task-drag-preview")).toBeNull();
      expect(await within(screen.getByRole("region", { name: "Done" })).findByText("Plan launch")).toBeInTheDocument();
      expect(screen.getByRole("button", { name: "Undo" })).toBeInTheDocument();
    });

    it("treats a short press as a click and ignores drops on the card's own column or after Escape", async () => {
      const { container, main, point, setTaskStatus } = await renderDraggableBoard();
      fireEvent.click(screen.getByText("Other", { selector: "strong" }));
      expect(container.querySelector("#task-other")).toHaveClass("selected");
      expect(screen.getByRole("complementary", { name: "Task context" })).toBeInTheDocument();
      fireEvent.keyDown(window, { key: "Escape" });

      point("Done");
      fireEvent.pointerDown(main, { button: 0, pointerId: 1, clientX: 10, clientY: 10 });
      fireEvent.pointerMove(main, { pointerId: 1, clientX: 12, clientY: 11 });
      expect(container.querySelector(".task-drag-preview")).toBeNull();
      fireEvent.pointerUp(main, { pointerId: 1, clientX: 12, clientY: 11 });
      fireEvent.click(main);
      expect(container.querySelector("#task-plan")).toHaveClass("selected");
      expect(within(screen.getByRole("complementary", { name: "Task context" })).getByRole("textbox", { name: "Title" })).toHaveValue("Plan launch");
      fireEvent.keyDown(window, { key: "Escape" });

      point("To Do");
      fireEvent.pointerDown(main, { button: 0, pointerId: 2, clientX: 10, clientY: 10 });
      fireEvent.pointerMove(main, { pointerId: 2, clientX: 10, clientY: 80 });
      expect(screen.getByRole("region", { name: "To Do" })).not.toHaveClass("drop-target");
      fireEvent.pointerUp(main, { pointerId: 2, clientX: 10, clientY: 80 });

      point("In Progress");
      fireEvent.pointerDown(main, { button: 0, pointerId: 3, clientX: 10, clientY: 10 });
      fireEvent.pointerMove(main, { pointerId: 3, clientX: 300, clientY: 10 });
      fireEvent.keyDown(window, { key: "Escape" });
      expect(container.querySelector(".task-drag-preview")).toBeNull();
      fireEvent.pointerUp(main, { pointerId: 3, clientX: 300, clientY: 10 });
      expect(setTaskStatus).not.toHaveBeenCalled();
    });
  });

  describe("ordering board cards", () => {
    const originalElementFromPoint = document.elementFromPoint;
    afterEach(() => { document.elementFromPoint = originalElementFromPoint; });

    const stamp = (day: number) => `2026-09-${String(day).padStart(2, "0")}T10:00:00Z`;
    const noteRecord = { id: "note:daily:m1", markerId: "m1", noteId: "daily", noteTitle: "Daily", title: "Note task", checked: false, updatedAt: "v1", completedAt: null as string | null, conflicted: false };

    /** To Do holds Alpha, a task hidden by the search filter, Beta and Gamma; In Progress holds Delta. */
    async function renderOrderedBoard(options: { fail?: boolean; withNote?: boolean } = {}) {
      const stored = new Map([
        workspaceTask("alpha", { title: "Alpha task", createdAt: stamp(1) }),
        workspaceTask("hidden", { title: "Hidden thing", createdAt: stamp(2) }),
        workspaceTask("beta", { title: "Beta task", createdAt: stamp(3) }),
        workspaceTask("gamma", { title: "Gamma task", createdAt: stamp(4) }),
        workspaceTask("delta", { title: "Delta task", status: "in_progress", createdAt: stamp(5) }),
      ].map((task) => [task.id, task]));
      vi.spyOn(mailClient, "listTasks").mockResolvedValue([...stored.values()]);
      if (options.withNote) vi.mocked(mailClient.listNoteTasks).mockResolvedValue([noteRecord]);
      const place = vi.spyOn(mailClient, "placeTaskOnBoard").mockImplementation(async (id, status, ids) => {
        if (options.fail) throw new Error("Could not save the order");
        return ids.map((taskId, position) => ({ ...stored.get(taskId)!, status: taskId === id ? status : stored.get(taskId)!.status, boardRank: (position + 1) * 1024 }));
      });
      const setTaskStatus = vi.spyOn(mailClient, "setTaskStatus").mockImplementation(async (id, status) => ({ ...stored.get(id)!, status }));
      const ref = createRef<TaskWorkspaceHandle>();
      const view = render(<TaskSidebar ref={ref} accountId="you@example.com" onOpenThread={vi.fn()} />);
      await screen.findByText("Alpha task", { selector: "strong" });
      fireEvent.change(screen.getByRole("searchbox", { name: "Search tasks" }), { target: { value: "task" } });
      await waitFor(() => expect(view.container.querySelector("#task-hidden")).toBeNull());
      const columnIds = (name: string) => within(screen.getByRole("region", { name })).getAllByRole("article").map((card) => card.id.replace("task-", ""));
      // Cards are 50px tall and 100px apart within a column, so midpoints fall at 25, 125, 225...
      const layout = () => {
        for (const name of ["To Do", "In Progress", "Done"]) {
          within(screen.getByRole("region", { name })).queryAllByRole("article").forEach((card, position) => {
            card.getBoundingClientRect = () => ({ top: position * 100, height: 50, bottom: position * 100 + 50, left: 0, right: 100, width: 100, x: 0, y: position * 100, toJSON: () => ({}) });
          });
        }
      };
      const point = (column: string) => { document.elementFromPoint = vi.fn(() => screen.getByRole("region", { name: column })); };
      const grab = (id: string) => {
        layout();
        const main = view.container.querySelector(`[id="task-${id}"] .task-card-main`) as HTMLButtonElement;
        main.setPointerCapture = vi.fn();
        main.releasePointerCapture = vi.fn();
        fireEvent.pointerDown(main, { button: 0, pointerId: 1, clientX: 10, clientY: 10 });
        return main;
      };
      const dragTo = (main: HTMLElement, column: string, y: number) => {
        point(column);
        fireEvent.pointerMove(main, { pointerId: 1, clientX: 300, clientY: y });
      };
      const drop = (main: HTMLElement, y: number) => {
        fireEvent.pointerUp(main, { pointerId: 1, clientX: 300, clientY: y });
        fireEvent.click(main);
      };
      return { ...view, ref, place, setTaskStatus, columnIds, grab, dragTo, drop, layout };
    }

    it("reorders within a column, saving the whole column including a task the filter hides", async () => {
      const { columnIds, grab, dragTo, drop, place, container } = await renderOrderedBoard();
      expect(columnIds("To Do")).toEqual(["alpha", "beta", "gamma"]);
      const main = grab("alpha");
      dragTo(main, "To Do", 500);
      expect(screen.getByRole("region", { name: "To Do" })).not.toHaveClass("drop-target");
      expect(container.querySelectorAll(".task-insertion-line")).toHaveLength(1);
      drop(main, 500);
      await waitFor(() => expect(place).toHaveBeenCalledWith("alpha", "open", ["hidden", "beta", "gamma", "alpha"]));
      await waitFor(() => expect(columnIds("To Do")).toEqual(["beta", "gamma", "alpha"]));
      expect(container.querySelector(".task-insertion-line")).toBeNull();
      expect(container.querySelector("p.sr-only[role=status]")).toHaveTextContent("Moved Alpha task to position 3 in To Do");
    });

    it("drops above the first visible card by placing the task before it", async () => {
      const { columnIds, grab, dragTo, drop, place } = await renderOrderedBoard();
      const main = grab("gamma");
      dragTo(main, "To Do", 5);
      drop(main, 5);
      await waitFor(() => expect(place).toHaveBeenCalledWith("gamma", "open", ["gamma", "alpha", "hidden", "beta"]));
      await waitFor(() => expect(columnIds("To Do")).toEqual(["gamma", "alpha", "beta"]));
    });

    it("places a card between two visible cards right after the one above", async () => {
      const { grab, dragTo, drop, place } = await renderOrderedBoard();
      const main = grab("gamma");
      dragTo(main, "To Do", 75);
      drop(main, 75);
      await waitFor(() => expect(place).toHaveBeenCalledWith("gamma", "open", ["alpha", "gamma", "hidden", "beta"]));
    });

    it("changes status and position in one call when dropped at a spot in another column", async () => {
      const { columnIds, grab, dragTo, drop, place, setTaskStatus } = await renderOrderedBoard();
      const main = grab("beta");
      dragTo(main, "In Progress", 5);
      expect(screen.getByRole("region", { name: "In Progress" })).toHaveClass("drop-target");
      drop(main, 5);
      await waitFor(() => expect(place).toHaveBeenCalledWith("beta", "in_progress", ["beta", "delta"]));
      expect(setTaskStatus).not.toHaveBeenCalled();
      await waitFor(() => expect(columnIds("In Progress")).toEqual(["beta", "delta"]));
      expect(columnIds("To Do")).toEqual(["alpha", "gamma"]);
    });

    it("still sets only the status when dropped on Done, with no insertion line", async () => {
      const { grab, dragTo, drop, place, setTaskStatus, container } = await renderOrderedBoard();
      const main = grab("beta");
      dragTo(main, "Done", 40);
      expect(screen.getByRole("region", { name: "Done" })).toHaveClass("drop-target");
      expect(container.querySelector(".task-insertion-line")).toBeNull();
      drop(main, 40);
      await waitFor(() => expect(setTaskStatus).toHaveBeenCalledWith("beta", "completed"));
      expect(place).not.toHaveBeenCalled();
    });

    it("makes no call when a card is dropped where it already is", async () => {
      const { grab, dragTo, drop, place, container } = await renderOrderedBoard();
      const main = grab("beta");
      dragTo(main, "To Do", 75);
      drop(main, 75);
      expect(container.querySelector(".task-drag-preview")).toBeNull();
      expect(place).not.toHaveBeenCalled();
    });

    it("shows the insertion line while dragging and removes it on Escape", async () => {
      const { grab, dragTo, container, place } = await renderOrderedBoard();
      const main = grab("alpha");
      dragTo(main, "To Do", 75);
      expect(container.querySelectorAll(".task-insertion-line")).toHaveLength(1);
      const secondCard = within(screen.getByRole("region", { name: "To Do" })).getAllByRole("article")[1];
      if (!secondCard) throw new Error("expected a second task card");
      expect(secondCard.previousElementSibling).toHaveClass("task-insertion-line");
      fireEvent.keyDown(window, { key: "Escape" });
      expect(container.querySelector(".task-insertion-line")).toBeNull();
      fireEvent.pointerUp(main, { pointerId: 1, clientX: 300, clientY: 75 });
      expect(place).not.toHaveBeenCalled();
    });

    it("cannot reorder a note task, which is never placed", async () => {
      const { container, grab, dragTo, drop, place, layout } = await renderOrderedBoard({ withNote: true });
      await screen.findByText("Note task", { selector: "strong" });
      layout();
      const main = grab("note:daily:m1");
      dragTo(main, "To Do", 500);
      expect(container.querySelector(".task-insertion-line")).toBeNull();
      drop(main, 500);
      expect(place).not.toHaveBeenCalled();
    });

    it("restores the previous order and shows the error when saving fails", async () => {
      const { columnIds, grab, dragTo, drop, place } = await renderOrderedBoard({ fail: true });
      const main = grab("alpha");
      dragTo(main, "To Do", 500);
      drop(main, 500);
      await waitFor(() => expect(place).toHaveBeenCalled());
      expect(await screen.findByRole("alert")).toHaveTextContent("Could not save the order");
      expect(columnIds("To Do")).toEqual(["alpha", "beta", "gamma"]);
    });

    it("moves the selected card up or down one visible place and keeps it selected", async () => {
      const { ref, columnIds, place, container } = await renderOrderedBoard();
      fireEvent.click(screen.getByText("Beta task", { selector: "strong" }));
      act(() => ref.current?.moveSelectedInColumn(-1));
      await waitFor(() => expect(place).toHaveBeenCalledWith("beta", "open", ["beta", "alpha", "hidden", "gamma"]));
      await waitFor(() => expect(columnIds("To Do")).toEqual(["beta", "alpha", "gamma"]));
      expect(container.querySelector("#task-beta")).toHaveClass("selected");
      act(() => ref.current?.moveSelectedInColumn(-1));
      expect(place).toHaveBeenCalledTimes(1);
      act(() => ref.current?.moveSelectedInColumn(1));
      await waitFor(() => expect(place).toHaveBeenCalledTimes(2));
      expect(place).toHaveBeenLastCalledWith("beta", "open", ["alpha", "beta", "hidden", "gamma"]);
    });
  });

  it("steps between tasks with j and k outside a field, saving the edit in progress first", async () => {
    let tasks = [workspaceTask("task-1", { title: "First" }), workspaceTask("task-2", { title: "Second" }), workspaceTask("task-3", { title: "Third" })];
    vi.spyOn(mailClient, "listTasks").mockResolvedValue(tasks);
    const updateTask = vi.spyOn(mailClient, "updateTask").mockImplementation(async (request) => {
      tasks = tasks.map((task) => task.id === request.id ? { ...task, ...request } : task);
      return tasks.find((task) => task.id === request.id)!;
    });
    localStorage.setItem("threestrands.tasks.layout", "list");
    const { container } = render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);

    const dialog = await openTask("First");
    const body = screen.getByRole("complementary", { name: "Task context" }).querySelector(".task-detail-form") as HTMLElement;
    expect(body).not.toHaveFocus();
    body.focus();
    // The keyboard hint row is gone; j and k remain registered commands.
    expect(screen.getByRole("complementary", { name: "Task context" }).querySelector(".task-detail-hints")).toBeNull();

    // Letters typed into a field are text, not navigation.
    fireEvent.keyDown(dialog.getByRole("textbox", { name: "Title" }), { key: "j" });
    expect(dialog.getByRole("textbox", { name: "Title" })).toHaveValue("First");

    fireEvent.change(dialog.getByRole("textbox", { name: "Description" }), { target: { value: "Notes for first" } });
    fireEvent.keyDown(body, { key: "j" });
    await waitFor(() => expect(updateTask).toHaveBeenCalledWith({ id: "task-1", notes: "Notes for first" }));
    expect(dialog.getByRole("textbox", { name: "Title" })).toHaveValue("Second");
    expect(dialog.getByRole("textbox", { name: "Description" })).toHaveValue("");
    expect(container.querySelector("#task-task-2")).toHaveAttribute("aria-current", "true");

    fireEvent.keyDown(body, { key: "ArrowDown" });
    expect(dialog.getByRole("textbox", { name: "Title" })).toHaveValue("Third");
    fireEvent.keyDown(body, { key: "k" });
    fireEvent.keyDown(body, { key: "ArrowUp" });
    expect(dialog.getByRole("textbox", { name: "Title" })).toHaveValue("First");
    expect(dialog.getByRole("textbox", { name: "Description" })).toHaveValue("Notes for first");
    expect(updateTask).toHaveBeenCalledTimes(1);
  });

  it("saves each field as the user leaves it, without a Save button", async () => {
    let saved = workspaceTask("plan", { title: "Plan launch", notes: "Draft outline" });
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([saved]);
    const updateTask = vi.spyOn(mailClient, "updateTask").mockImplementation(async (request) => {
      saved = { ...saved, ...request };
      return saved;
    });
    const onTasksChanged = vi.fn();
    render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} onTasksChanged={onTasksChanged} />);

    const dialog = await openTask("Plan launch");
    expect(dialog.queryByRole("button", { name: "Save" })).not.toBeInTheDocument();
    const title = dialog.getByRole("textbox", { name: "Title" });
    fireEvent.change(title, { target: { value: "Plan product launch" } });
    fireEvent.blur(title);
    await waitFor(() => expect(updateTask).toHaveBeenCalledWith({ id: "plan", title: "Plan product launch" }));
    expect(await screen.findByText("Plan product launch", { selector: "strong" })).toBeInTheDocument();

    const description = dialog.getByRole("textbox", { name: "Description" });
    fireEvent.change(description, { target: { value: "Prepare launch checklist" } });
    fireEvent.blur(description);
    await waitFor(() => expect(updateTask).toHaveBeenCalledWith({ id: "plan", notes: "Prepare launch checklist" }));
    await waitFor(() => expect(onTasksChanged).toHaveBeenCalledTimes(2));

    fireEvent.change(dialog.getByRole("combobox", { name: "Due" }), { target: { value: "date" } });
    expect(updateTask).toHaveBeenCalledTimes(2);
    fireEvent.change(dialog.getByLabelText("Due Date"), { target: { value: "2030-10-01" } });
    // Enter in an input saves it in place.
    fireEvent.keyDown(dialog.getByLabelText("Due Date"), { key: "Enter" });
    await waitFor(() => expect(updateTask).toHaveBeenCalledWith({ id: "plan", dueKind: "date", dueValue: "2030-10-01", timeZone: null }));
    await waitFor(() => expect(onTasksChanged).toHaveBeenCalledTimes(3));

    fireEvent.change(dialog.getByRole("combobox", { name: "Due" }), { target: { value: "none" } });
    await waitFor(() => expect(updateTask).toHaveBeenCalledWith({ id: "plan", dueKind: "none", dueValue: null, timeZone: null }));
    await waitFor(() => expect(onTasksChanged).toHaveBeenCalledTimes(4));

    fireEvent.change(dialog.getByRole("combobox", { name: "Type" }), { target: { value: "follow_up" } });
    await waitFor(() => expect(updateTask).toHaveBeenCalledWith({ id: "plan", kind: "follow_up" }));
    await waitFor(() => expect(onTasksChanged).toHaveBeenCalledTimes(5));
    const repeatChoice = dialog.getByRole("combobox", { name: "Repeat" });
    expect(repeatChoice).toHaveValue("");
    fireEvent.change(repeatChoice, { target: { value: "custom" } });
    const repeat = dialog.getByRole("spinbutton", { name: "Every N days" });
    fireEvent.change(repeat, { target: { value: "0" } });
    fireEvent.blur(repeat);
    expect(await dialog.findByRole("alert")).toHaveTextContent("Repeat every 1 to 365 days.");
    fireEvent.change(repeat, { target: { value: "7" } });
    fireEvent.blur(repeat);
    await waitFor(() => expect(updateTask).toHaveBeenCalledWith({ id: "plan", repeatIntervalDays: 7 }));
    await waitFor(() => expect(onTasksChanged).toHaveBeenCalledTimes(6));

    // An emptied title is never saved; the last good title stays.
    fireEvent.change(title, { target: { value: "  " } });
    fireEvent.blur(title);
    expect(await dialog.findByRole("alert")).toHaveTextContent("A task needs a title.");
    expect(updateTask).toHaveBeenCalledTimes(6);
  });

  it("saves the field being edited when Escape or Cmd+Enter closes the dialog", async () => {
    let saved = workspaceTask("plan", { title: "Plan launch" });
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([saved]);
    const updateTask = vi.spyOn(mailClient, "updateTask").mockImplementation(async (request) => {
      saved = { ...saved, ...request };
      return saved;
    });
    render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);

    let dialog = await openTask("Plan launch");
    const description = dialog.getByRole("textbox", { name: "Description" });
    description.focus();
    fireEvent.change(description, { target: { value: "Typed then escaped" } });
    fireEvent.keyDown(description, { key: "Escape" });
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    await waitFor(() => expect(updateTask).toHaveBeenCalledWith({ id: "plan", notes: "Typed then escaped" }));

    dialog = await openTask("Plan launch");
    expect(dialog.getByRole("textbox", { name: "Description" })).toHaveValue("Typed then escaped");
    fireEvent.change(dialog.getByRole("textbox", { name: "Title" }), { target: { value: "Plan the launch" } });
    fireEvent.keyDown(dialog.getByRole("textbox", { name: "Title" }), { key: "Enter", metaKey: true });
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    await waitFor(() => expect(updateTask).toHaveBeenCalledWith({ id: "plan", title: "Plan the launch" }));

    // Closing with nothing changed saves nothing.
    await openTask("Plan the launch");
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(updateTask).toHaveBeenCalledTimes(2);
  });

  it("sends saves one at a time so a slow earlier save cannot overwrite a later one", async () => {
    let saved = workspaceTask("plan", { title: "Plan launch" });
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([saved]);
    const pending: Array<() => void> = [];
    const updateTask = vi.spyOn(mailClient, "updateTask").mockImplementation((request) => new Promise((resolve) => {
      pending.push(() => {
        saved = { ...saved, ...request };
        resolve(saved);
      });
    }));
    render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);

    const dialog = await openTask("Plan launch");
    fireEvent.change(dialog.getByRole("textbox", { name: "Title" }), { target: { value: "Plan launch v2" } });
    fireEvent.blur(dialog.getByRole("textbox", { name: "Title" }));
    fireEvent.change(dialog.getByRole("combobox", { name: "Type" }), { target: { value: "waiting_for" } });
    await waitFor(() => expect(updateTask).toHaveBeenCalledTimes(1));
    // The type change waits for the title save to finish before it is sent.
    await act(async () => { await Promise.resolve(); });
    expect(updateTask).toHaveBeenCalledTimes(1);
    const firstSave = pending[0];
    if (!firstSave) throw new Error("expected a pending save");
    await act(async () => firstSave());
    await waitFor(() => expect(updateTask).toHaveBeenCalledTimes(2));
    expect(updateTask).toHaveBeenLastCalledWith(expect.objectContaining({ id: "plan", kind: "waiting_for" }));
    const secondSave = pending[1];
    if (!secondSave) throw new Error("expected a second pending save");
    await act(async () => secondSave());
    expect(dialog.getByRole("textbox", { name: "Title" })).toHaveValue("Plan launch v2");
    expect(dialog.getByRole("combobox", { name: "Type" })).toHaveValue("waiting_for");
  });

  it("keeps the typed value and reports the error when a save fails, then shows it in the banner once closed", async () => {
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([workspaceTask("plan", { title: "Plan launch" })]);
    vi.spyOn(mailClient, "updateTask").mockRejectedValue(new Error("Could not save task"));
    render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);

    const dialog = await openTask("Plan launch");
    fireEvent.change(dialog.getByRole("textbox", { name: "Title" }), { target: { value: "Prepare launch" } });
    fireEvent.blur(dialog.getByRole("textbox", { name: "Title" }));

    expect(await dialog.findByRole("alert")).toHaveTextContent("Could not save task");
    expect(dialog.getByRole("textbox", { name: "Title" })).toHaveValue("Prepare launch");
    // The detail reports it; the workspace banner does not repeat it.
    expect(screen.getAllByText("Could not save task")).toHaveLength(1);

    fireEvent.keyDown(window, { key: "Escape" });
    expect((await screen.findAllByRole("alert"))[0]).toHaveTextContent("Could not save task");
  });

  it("reports a save that fails after the detail has moved to another task in the banner", async () => {
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([workspaceTask("plan", { title: "Plan launch" }), workspaceTask("ship", { title: "Ship launch" })]);
    let reject!: (reason: Error) => void;
    vi.spyOn(mailClient, "updateTask").mockImplementation(() => new Promise((_, fail) => { reject = fail; }));
    render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);

    const dialog = await openTask("Plan launch");
    fireEvent.change(dialog.getByRole("textbox", { name: "Title" }), { target: { value: "Prepare launch" } });
    fireEvent.blur(dialog.getByRole("textbox", { name: "Title" }));
    await waitFor(() => expect(mailClient.updateTask).toHaveBeenCalled());
    const next = await openTask("Ship launch");
    await waitFor(() => expect(next.getByRole("textbox", { name: "Title" })).toHaveValue("Ship launch"));
    await act(async () => reject(new Error("Could not save task")));

    expect(await screen.findByRole("alert")).toHaveTextContent("Could not save task");
    expect(screen.getAllByText("Could not save task")).toHaveLength(1);
  });

  it("has no close control, like the contacts manager", async () => {
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([]);
    render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);

    await waitFor(() => expect(screen.getByText("No open tasks")).toBeInTheDocument());
    expect(screen.queryByRole("button", { name: "Close Tasks" })).not.toBeInTheDocument();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.getByRole("region", { name: "Tasks" })).toBeInTheDocument();
  });

  it("keeps the linked email below task details with its excerpt collapsed", async () => {
    const task = workspaceTask("task-1", {
      threadId: "thread-1", sourceMessageId: "message-1", subjectSnapshot: "Website setup",
      title: "Set up the website", evidenceText: "Please set up the website by Friday.",
    });
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([task]);
    const onOpenThread = vi.fn();
    render(<TaskSidebar accountId="you@example.com" onOpenThread={onOpenThread} />);

    const dialog = await openTask("Set up the website");
    const conversations = await dialog.findByRole("region", { name: "Conversations" });
    expect(conversations.querySelector("details")).not.toHaveAttribute("open");
    expect(within(conversations).getAllByText("Website setup")).toHaveLength(1);
    expect(conversations).toHaveTextContent("Source conversation");
    fireEvent.click(dialog.getByText("Source excerpt"));
    expect(conversations).toHaveTextContent("Please set up the website by Friday.");
    fireEvent.click(within(conversations).getByRole("button", { name: /Website setup/ }));
    expect(onOpenThread).toHaveBeenCalledWith("thread-1");
  });

  it("opens the source conversation with o from outside a field", async () => {
    const task = workspaceTask("task-1", { threadId: "thread-1", subjectSnapshot: "Website setup", title: "Set up the website" });
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([task]);
    const onOpenThread = vi.fn();
    render(<TaskSidebar accountId="you@example.com" onOpenThread={onOpenThread} />);

    const dialog = await openTask("Set up the website");
    fireEvent.keyDown(dialog.getByRole("textbox", { name: "Description" }), { key: "o" });
    expect(onOpenThread).not.toHaveBeenCalled();
    fireEvent.keyDown(screen.getByRole("complementary", { name: "Task context" }).querySelector(".task-detail-form")!, { key: "o" });
    expect(onOpenThread).toHaveBeenCalledWith("thread-1");
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });

  it("changes status from the dialog and keeps the dialog on the task after it moves to Done", async () => {
    let task = workspaceTask("task-1", { threadId: "thread-1", subjectSnapshot: "Website setup", title: "Set up the website" });
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([task]);
    const setTaskStatus = vi.spyOn(mailClient, "setTaskStatus").mockImplementation(async (_id, status) => {
      task = { ...task, status, completedAt: status === "completed" ? new Date().toISOString() : null };
      return task;
    });
    render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);

    const dialog = await openTask("Set up the website");
    const status = dialog.getByRole("combobox", { name: "Status" });
    expect(status).toHaveValue("open");
    expect(dialog.queryByRole("option", { name: "Cancelled" })).not.toBeInTheDocument();
    fireEvent.change(status, { target: { value: "in_progress" } });
    await waitFor(() => expect(setTaskStatus).toHaveBeenCalledWith("task-1", "in_progress"));
    expect(await within(screen.getByRole("region", { name: "In Progress", hidden: true })).findByText("Set up the website")).toBeInTheDocument();
    fireEvent.change(status, { target: { value: "completed" } });
    await waitFor(() => expect(setTaskStatus).toHaveBeenCalledWith("task-1", "completed"));
    expect(await within(screen.getByRole("region", { name: "Done", hidden: true })).findByText("Set up the website")).toBeInTheDocument();
    expect(dialog.getByRole("combobox", { name: "Status" })).toHaveValue("completed");
    expect(dialog.getByRole("textbox", { name: "Title" })).toHaveValue("Set up the website");
  });

  it("shows a cancelled task's status without offering Cancelled for other tasks", async () => {
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([workspaceTask("task-1", { title: "Dropped", status: "cancelled", completedAt: new Date().toISOString() })]);
    render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);

    const dialog = await openTask("Dropped");
    expect(dialog.getByRole("combobox", { name: "Status" })).toHaveValue("cancelled");
  });

  it("shows no conversation controls for a standalone task", async () => {
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([workspaceTask("standalone-1", { title: "Buy printer paper" })]);
    const onOpenThread = vi.fn();
    render(<TaskSidebar accountId="you@example.com" onOpenThread={onOpenThread} />);

    const dialog = await openTask("Buy printer paper");
    expect(dialog.queryByRole("region", { name: "Conversations" })).not.toBeInTheDocument();
    expect(dialog.queryByRole("button", { name: "Open conversation" })).not.toBeInTheDocument();
    fireEvent.keyDown(screen.getByRole("complementary", { name: "Task context" }).querySelector(".task-detail-form")!, { key: "o" });
    expect(onOpenThread).not.toHaveBeenCalled();
  });

  it("offers Add Note on a regular task's details with the task, and not on a note task", async () => {
    vi.spyOn(mailClient, "listGoals").mockResolvedValue([]);
    vi.spyOn(mailClient, "noteTaskWarnings").mockResolvedValue([]);
    const task = workspaceTask("task-1", { title: "Plan launch" });
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([task]);
    vi.spyOn(mailClient, "listNoteTasks").mockResolvedValue([{ id: "note:n1:m1", markerId: "m1", noteId: "n1", noteTitle: "Plans", title: "Inside a note", checked: false, updatedAt: "v1", completedAt: null, conflicted: false }]);
    const onAddNote = vi.fn();
    render(<TaskSidebar accountId={null} onOpenThread={vi.fn()} onAddNote={onAddNote} />);
    fireEvent.click(await screen.findByText("Plan launch", { selector: "strong" }));
    fireEvent.click(await screen.findByRole("button", { name: "Add Note" }));
    expect(onAddNote).toHaveBeenCalledWith(expect.objectContaining({ id: "task-1", title: "Plan launch" }));
    fireEvent.click(screen.getByText("Inside a note", { selector: "strong" }));
    await screen.findByRole("button", { name: "Open Note" });
    expect(screen.queryByRole("button", { name: "Add Note" })).not.toBeInTheDocument();
  });

  it("opens the selected task's details through the workspace handle", async () => {
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([workspaceTask("task-1", { title: "First" }), workspaceTask("task-2", { title: "Second" })]);
    localStorage.setItem("threestrands.tasks.layout", "list");
    const ref = createRef<TaskWorkspaceHandle>();
    render(<TaskSidebar ref={ref} accountId="you@example.com" onOpenThread={vi.fn()} />);

    await screen.findByText("Second", { selector: "strong" });
    act(() => ref.current!.selectNext());
    act(() => ref.current!.openDetails());
    const dialog = within(await screen.findByRole("complementary", { name: "Task context" }));
    expect(dialog.getByRole("textbox", { name: "Title" })).toHaveValue("Second");
  });

  it("restores selection, layout and unsaved per-task drafts after a source jump", async () => {
    vi.spyOn(mailClient,"listTasks").mockResolvedValue([workspaceTask("first",{title:"First"}),workspaceTask("second",{title:"Second"})]);
    const sessions={current:new Map<string,import("./TaskSidebar").TaskWorkspaceSnapshot>()};
    const props={accountId:"you@example.com",onOpenThread:vi.fn(),sessions};
    const first=render(<TaskSidebar {...props} />);
    fireEvent.click(await screen.findByText("Second",{selector:"strong"}));
    const rail=within(screen.getByRole("complementary",{name:"Task context"}));
    fireEvent.change(rail.getByRole("textbox",{name:"Description"}),{target:{value:"Unfinished notes"}});
    first.unmount();
    render(<TaskSidebar {...props} />);
    await waitFor(()=>expect(within(screen.getByRole("complementary",{name:"Task context"})).getByRole("textbox",{name:"Title"})).toHaveValue("Second"));
    expect(within(screen.getByRole("complementary",{name:"Task context"})).getByRole("textbox",{name:"Description"})).toHaveValue("Unfinished notes");
  });

  it("refreshes untouched detail fields while preserving unsaved edits", async () => {
    const initial=workspaceTask("first",{title:"First",notes:"Original notes"});
    const list=vi.spyOn(mailClient,"listTasks").mockResolvedValue([initial]);
    const props={accountId:"you@example.com",onOpenThread:vi.fn()};
    const view=render(<TaskSidebar {...props} refreshKey={0} />);
    await waitFor(()=>expect(screen.getByRole("textbox",{name:"Title"})).toHaveValue("First"));
    fireEvent.change(screen.getByRole("textbox",{name:"Description"}),{target:{value:"Local unsaved notes"}});
    list.mockResolvedValue([{...initial,title:"Remote title",notes:"Remote notes"}]);
    view.rerender(<TaskSidebar {...props} refreshKey={1} />);
    await waitFor(()=>expect(screen.getByRole("textbox",{name:"Title"})).toHaveValue("Remote title"));
    expect(screen.getByRole("textbox",{name:"Description"})).toHaveValue("Local unsaved notes");
  });

});

function renderGoals(element: React.ReactElement) {
  const result = render(element);
  fireEvent.click(screen.getByRole("button", { name: "Goals" }));
  return result;
}

describe("TaskSidebar goals", () => {
  const quarter = periodFor("quarter");
  const year = periodFor("year");

  function workspaceGoal(id: string, overrides: Partial<Goal> = {}): Goal {
    return {
      id, accountId: "you@example.com", title: id, notes: null, horizon: "quarter", period: quarter, status: "active",
      parentGoalId: null, createdAt: "2026-09-19T10:00:00Z", updatedAt: "2026-09-19T10:00:00Z", closedAt: null,
      ...overrides,
    };
  }

  function setup(tasks: ThreadTask[], goals: Goal[]) {
    let taskStore = [...tasks];
    let goalStore = [...goals];
    vi.spyOn(mailClient, "listTasks").mockImplementation(async () => taskStore);
    vi.spyOn(mailClient, "listGoals").mockImplementation(async () => goalStore);
    const updateTask = vi.spyOn(mailClient, "updateTask").mockImplementation(async (request) => {
      taskStore = taskStore.map((task) => task.id === request.id ? { ...task, ...request } : task);
      return taskStore.find((task) => task.id === request.id)!;
    });
    const createGoal = vi.spyOn(mailClient, "createGoal").mockImplementation(async (request) => {
      const created = workspaceGoal("created-goal", { ...request, notes: request.notes ?? null, parentGoalId: request.parentGoalId ?? null });
      goalStore = [...goalStore, created];
      return created;
    });
    const updateGoal = vi.spyOn(mailClient, "updateGoal").mockImplementation(async (request) => {
      goalStore = goalStore.map((goal) => goal.id === request.id ? { ...goal, ...request } : goal);
      return goalStore.find((goal) => goal.id === request.id)!;
    });
    const deleteGoal = vi.spyOn(mailClient, "deleteGoal").mockImplementation(async (id) => {
      goalStore = goalStore.filter((goal) => goal.id !== id);
      taskStore = taskStore.map((task) => task.goalId === id ? { ...task, goalId: null } : task);
    });
    return { updateTask, createGoal, updateGoal, deleteGoal };
  }

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
    localStorage.clear();
  });

  describe("drawer dismissal", () => {
    const drawer = () => screen.queryByRole("complementary", { name: "Goals" });
    const open = async () => {
      vi.spyOn(mailClient, "listGoals").mockResolvedValue([]);
      renderGoals(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);
      await screen.findByRole("complementary", { name: "Goals" });
    };

    it("closes from the corner X and returns focus to the toggle", async () => {
      await open();
      const close = screen.getByRole("button", { name: "Close Goals" });
      close.focus();
      fireEvent.click(close);
      expect(drawer()).not.toBeInTheDocument();
      expect(screen.getByRole("button", { name: "Goals" })).toHaveFocus();
    });

    it("closes on a pointerdown outside but not inside", async () => {
      await open();
      fireEvent.pointerDown(drawer()!);
      expect(drawer()).toBeInTheDocument();
      fireEvent.pointerDown(document.body);
      expect(drawer()).not.toBeInTheDocument();
    });

    it("leaves the toggle to toggle", async () => {
      await open();
      const toggle = screen.getByRole("button", { name: "Goals" });
      fireEvent.pointerDown(toggle);
      expect(drawer()).toBeInTheDocument();
      fireEvent.click(toggle);
      expect(drawer()).not.toBeInTheDocument();
    });

    it("closes on Escape from inside", async () => {
      await open();
      const close = screen.getByRole("button", { name: "Close Goals" });
      close.focus();
      fireEvent.keyDown(close, { key: "Escape" });
      expect(drawer()).not.toBeInTheDocument();
      expect(screen.getByRole("button", { name: "Goals" })).toHaveFocus();
    });
  });

  it("lists the current quarter's and year's goals with linked task counts, hiding an empty half and older periods", async () => {
    setup([
      workspaceTask("a", { goalId: "ship" }), workspaceTask("b", { goalId: "ship", status: "completed", completedAt: new Date().toISOString() }),
      workspaceTask("c"),
    ], [
      workspaceGoal("ship", { title: "Ship IMAP", parentGoalId: "grow" }),
      workspaceGoal("grow", { title: "Grow the practice", horizon: "year", period: year }),
      workspaceGoal("old", { title: "Old quarter", period: "2020-Q1", status: "achieved" }),
    ]);
    renderGoals(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);

    const pane = await screen.findByRole("complementary", { name: "Goals" });
    const quarterGoals = within(pane).getByRole("region", { name: "Quarter goals" });
    expect(await within(quarterGoals).findByRole("button", { name: /^Ship IMAP/ })).toHaveTextContent("1 open · 1 done");
    expect(within(quarterGoals).getByRole("button", { name: /^Ship IMAP/ })).toHaveTextContent("↳ Grow the practice");
    expect(within(within(pane).getByRole("region", { name: "Year goals" })).getByRole("button", { name: /^Grow the practice/ })).toHaveTextContent("0 open · 0 done");
    expect(within(pane).queryByRole("region", { name: "Half goals" })).not.toBeInTheDocument();
    const other = within(pane).getByText("Other periods (1)").closest("details")!;
    expect(other).not.toHaveAttribute("open");
    expect(other).toHaveTextContent("Achieved");
    expect(within(pane).getByRole("button", { name: /No goal/ })).toHaveTextContent("1 open");
  });

  it("explains an empty pane belongs to the current account and names other accounts with goals", async () => {
    setup([workspaceTask("a")], [
      workspaceGoal("work-1", { title: "Work goal", accountId: "work@example.com" }),
      workspaceGoal("work-2", { title: "Work year", accountId: "work@example.com", horizon: "year", period: year }),
      workspaceGoal("home-1", { title: "Home goal", accountId: "home@example.com" }),
    ]);
    renderGoals(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);

    const pane = await screen.findByRole("complementary", { name: "Goals" });
    const note = await within(pane).findByRole("note");
    expect(note).toHaveTextContent("Goals belong to each account. you@example.com has no goals yet.");
    expect(note).toHaveTextContent("Goals on other accounts: home@example.com (1), work@example.com (2).");
    // Other accounts' goals are named, never listed or offered as filters.
    expect(within(pane).queryByRole("button", { name: /Work goal|Home goal/ })).not.toBeInTheDocument();
  });

  it("names no other accounts when none have goals, and shows no note once the account has goals or for all accounts", async () => {
    setup([workspaceTask("a")], []);
    const { unmount } = renderGoals(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);
    const note = await within(await screen.findByRole("complementary", { name: "Goals" })).findByRole("note");
    expect(note).toHaveTextContent("you@example.com has no goals yet.");
    expect(note).not.toHaveTextContent("other accounts");
    unmount();
    vi.restoreAllMocks();

    setup([workspaceTask("a")], [workspaceGoal("mine", { title: "Mine" }), workspaceGoal("theirs", { title: "Theirs", accountId: "work@example.com" })]);
    const { unmount: unmountMine } = renderGoals(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);
    const pane = await screen.findByRole("complementary", { name: "Goals" });
    expect(await within(pane).findByRole("button", { name: /^Mine/ })).toBeInTheDocument();
    expect(within(pane).queryByRole("button", { name: /^Theirs/ })).not.toBeInTheDocument();
    expect(within(pane).queryByRole("note")).not.toBeInTheDocument();
    unmountMine();

    renderGoals(<TaskSidebar accountId={null} onOpenThread={vi.fn()} />);
    const allPane = await screen.findByRole("complementary", { name: "Goals" });
    expect(await within(allPane).findByRole("button", { name: /^Theirs/ })).toBeInTheDocument();
    expect(within(allPane).queryByRole("note")).not.toBeInTheDocument();
  });

  it("filters tasks to a goal and the goals supporting it, to tasks with no goal, and clears from the header chip", async () => {
    setup([
      workspaceTask("direct", { title: "Direct", goalId: "grow" }),
      workspaceTask("through", { title: "Through quarter", goalId: "ship" }),
      workspaceTask("loose", { title: "Loose" }),
    ], [
      workspaceGoal("grow", { title: "Grow", horizon: "year", period: year }),
      workspaceGoal("ship", { title: "Ship", parentGoalId: "grow" }),
    ]);
    const { container } = renderGoals(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);
    const titles = () => [...container.querySelectorAll(".task-card strong")].map((node) => node.textContent);
    await waitFor(() => expect(titles()).toHaveLength(3));
    const pane = screen.getByRole("complementary", { name: "Goals" });

    fireEvent.click(within(pane).getByRole("button", { name: /^Grow/ }));
    expect(titles()).toEqual(expect.arrayContaining(["Direct", "Through quarter"]));
    expect(titles()).toHaveLength(2);
    expect(screen.getByRole("heading", { level: 1 })).toHaveTextContent("2 open tasks");
    expect(within(pane).getByRole("button", { name: /^Grow/ })).toHaveAttribute("aria-pressed", "true");

    fireEvent.click(within(pane).getByRole("button", { name: /^Ship/ }));
    expect(titles()).toEqual(["Through quarter"]);
    // Choosing the selected goal again shows every task.
    fireEvent.click(within(pane).getByRole("button", { name: /^Ship/ }));
    expect(titles()).toHaveLength(3);

    fireEvent.click(within(pane).getByRole("button", { name: /No goal/ }));
    expect(titles()).toEqual(["Loose"]);
    // The chip shares the heading row so toggling the filter never adds a header line.
    const chip = screen.getByRole("button", { name: "Show all tasks, not only those with no goal" });
    expect(chip.parentElement).toHaveClass("tasks-title-row");
    expect(chip.parentElement).toContainElement(screen.getByRole("heading", { level: 1 }));
    fireEvent.click(chip);
    expect(titles()).toHaveLength(3);
    expect(within(pane).getByRole("button", { name: /All tasks/ })).toHaveAttribute("aria-pressed", "true");
  });

  it("shows the supported goal on cards and links a task added while one goal is in view", async () => {
    setup([workspaceTask("linked", { title: "Linked", goalId: "ship" })], [workspaceGoal("ship", { title: "Ship IMAP", accountId: "work@example.com" })]);
    const onCreateTask = vi.fn().mockResolvedValue(workspaceTask("new", { title: "Write tests", goalId: "ship" }));
    renderGoals(<TaskSidebar accountId={null} accountOptions={["you@example.com", "work@example.com"]} onOpenThread={vi.fn()} onCreateTask={onCreateTask} />);

    const card = (await screen.findByText("Linked", { selector: "strong" })).closest("article")!;
    await waitFor(() => expect(card.querySelector(".task-card-goal")).toHaveTextContent("Supports Ship IMAP"));

    fireEvent.click(within(screen.getByRole("complementary", { name: "Goals" })).getByRole("button", { name: /^Ship IMAP/ }));
    fireEvent.click(screen.getByRole("button", { name: "Add Task…" }));
    const form = screen.getByRole("dialog", { name: "Add Task" });
    expect(form).toHaveTextContent("Supports Ship IMAP");
    expect(within(form).queryByRole("combobox", { name: "Account" })).not.toBeInTheDocument();
    fireEvent.change(within(form).getByRole("textbox", { name: "Task Title" }), { target: { value: "Write tests" } });
    fireEvent.click(within(form).getByRole("button", { name: "Add Task" }));
    await waitFor(() => expect(onCreateTask).toHaveBeenCalledWith("Write tests", "work@example.com", "ship"));
  });

  it("links a task to one of its account's active goals from the task dialog", async () => {
    const { updateTask } = setup([workspaceTask("plan", { title: "Plan launch" })], [
      workspaceGoal("ship", { title: "Ship IMAP" }),
      workspaceGoal("grow", { title: "Grow", horizon: "year", period: year }),
      workspaceGoal("done", { title: "Finished goal", status: "achieved" }),
      workspaceGoal("theirs", { title: "Other account goal", accountId: "other@example.com" }),
    ]);
    renderGoals(<TaskSidebar accountId={null} onOpenThread={vi.fn()} />);

    const dialog = await openTask("Plan launch");
    const select = dialog.getByRole("combobox", { name: "Goal" });
    expect(within(select).getAllByRole("option").map((option) => option.textContent)).toEqual([
      "No Goal", `Ship IMAP (${formatPeriod(quarter)})`, `Grow (${year})`,
    ]);
    fireEvent.change(select, { target: { value: "ship" } });
    await waitFor(() => expect(updateTask).toHaveBeenCalledWith({ id: "plan", goalId: "ship" }));
    fireEvent.change(select, { target: { value: "" } });
    await waitFor(() => expect(updateTask).toHaveBeenLastCalledWith({ id: "plan", goalId: null }));
  });

  it("adds a goal that supports a longer one and shows its tasks", async () => {
    const { createGoal } = setup([], [workspaceGoal("grow", { title: "Grow", horizon: "year", period: year })]);
    renderGoals(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);

    fireEvent.click(await within(await screen.findByRole("complementary", { name: "Goals" })).findByRole("button", { name: "Add goal" }));
    const dialog = within(screen.getByRole("dialog", { name: "Add goal" }));
    expect(dialog.getByRole("combobox", { name: "Horizon" })).toHaveValue("quarter");
    expect(dialog.getByRole("combobox", { name: "Period" })).toHaveValue(quarter);
    expect(dialog.getByRole("button", { name: "Add goal" })).toBeDisabled();
    fireEvent.change(dialog.getByRole("textbox", { name: "Goal" }), { target: { value: "  Ship IMAP  " } });
    fireEvent.change(dialog.getByRole("combobox", { name: "Supports" }), { target: { value: "grow" } });
    fireEvent.click(dialog.getByRole("button", { name: "Add goal" }));

    await waitFor(() => expect(createGoal).toHaveBeenCalledWith({
      accountId: "you@example.com", title: "Ship IMAP", notes: null, horizon: "quarter", period: quarter, parentGoalId: "grow",
    }));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(await screen.findByRole("button", { name: /Show all tasks, not only those supporting/ })).toBeInTheDocument();
  });

  it("adds a goal under the only calendar account when there is no mail account", async () => {
    const { createGoal } = setup([], []);
    renderGoals(<TaskSidebar accountId={null} accountOptions={["cal@example.com"]} onOpenThread={vi.fn()} />);

    fireEvent.click(await within(await screen.findByRole("complementary", { name: "Goals" })).findByRole("button", { name: "Add goal" }));
    const dialog = within(screen.getByRole("dialog", { name: "Add goal" }));
    expect(dialog.queryByRole("combobox", { name: "Account" })).not.toBeInTheDocument();
    fireEvent.change(dialog.getByRole("textbox", { name: "Goal" }), { target: { value: "Plan the offsite" } });
    fireEvent.click(dialog.getByRole("button", { name: "Add goal" }));

    await waitFor(() => expect(createGoal).toHaveBeenCalledWith({
      accountId: "cal@example.com", title: "Plan the offsite", notes: null, horizon: "quarter", period: quarter, parentGoalId: null,
    }));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });

  it("discards a new goal on Escape", async () => {
    const { createGoal } = setup([], []);
    renderGoals(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);
    fireEvent.click(await within(await screen.findByRole("complementary", { name: "Goals" })).findByRole("button", { name: "Add goal" }));
    fireEvent.change(within(screen.getByRole("dialog", { name: "Add goal" })).getByRole("textbox", { name: "Goal" }), { target: { value: "Half typed" } });
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(createGoal).not.toHaveBeenCalled();
  });

  it("saves goal edits as the user leaves each field and unlinks a supported goal the new horizon cannot support", async () => {
    const { updateGoal } = setup([], [
      workspaceGoal("grow", { title: "Grow", horizon: "year", period: year }),
      workspaceGoal("ship", { title: "Ship", parentGoalId: "grow" }),
    ]);
    renderGoals(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);

    fireEvent.click(await screen.findByRole("button", { name: "Edit goal Ship" }));
    const dialog = within(screen.getByRole("dialog", { name: "Goal" }));
    expect(dialog.queryByRole("button", { name: "Save" })).not.toBeInTheDocument();
    const title = dialog.getByRole("textbox", { name: "Goal" });
    fireEvent.change(title, { target: { value: "Ship the IMAP provider" } });
    fireEvent.blur(title);
    await waitFor(() => expect(updateGoal).toHaveBeenCalledWith({ id: "ship", title: "Ship the IMAP provider" }));

    fireEvent.change(dialog.getByRole("combobox", { name: "Status" }), { target: { value: "achieved" } });
    await waitFor(() => expect(updateGoal).toHaveBeenLastCalledWith({ id: "ship", status: "achieved" }));

    // A year goal cannot support another year goal, so the link goes with the move.
    fireEvent.change(dialog.getByRole("combobox", { name: "Horizon" }), { target: { value: "year" } });
    await waitFor(() => expect(updateGoal).toHaveBeenLastCalledWith({ id: "ship", horizon: "year", period: year, parentGoalId: null }));
    expect(dialog.queryByRole("combobox", { name: "Supports" })).not.toBeInTheDocument();

    fireEvent.change(dialog.getByRole("textbox", { name: "Notes" }), { target: { value: "Escape keeps this" } });
    fireEvent.keyDown(dialog.getByRole("textbox", { name: "Notes" }), { key: "Escape" });
    await waitFor(() => expect(updateGoal).toHaveBeenLastCalledWith({ id: "ship", notes: "Escape keeps this" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  });

  it.each(["close", "blur then close"])("keeps a rejected goal edit available to retry on %s", async (action) => {
    const { updateGoal } = setup([], [workspaceGoal("ship", { title: "Ship" })]);
    let reject!: (reason: Error) => void;
    updateGoal.mockImplementationOnce(() => new Promise((_, fail) => { reject = fail; }));
    renderGoals(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);

    fireEvent.click(await screen.findByRole("button", { name: "Edit goal Ship" }));
    const dialog = within(screen.getByRole("dialog", { name: "Goal" }));
    const notes = dialog.getByRole("textbox", { name: "Notes" });
    fireEvent.change(notes, { target: { value: "Keep this note" } });
    if (action === "blur then close") fireEvent.blur(notes);
    fireEvent.keyDown(notes, { key: "Escape" });
    await waitFor(() => expect(updateGoal).toHaveBeenCalledExactlyOnceWith({ id: "ship", notes: "Keep this note" }));
    expect(screen.getByRole("dialog", { name: "Goal" })).toBeInTheDocument();

    await act(async () => reject(new Error("Could not save goal")));
    expect(await dialog.findByRole("alert")).toHaveTextContent("Could not save goal");
    expect(notes).toHaveValue("Keep this note");
    expect(updateGoal).toHaveBeenCalledTimes(1);

    fireEvent.click(dialog.getByRole("button", { name: "Close" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(updateGoal).toHaveBeenCalledTimes(2);
    fireEvent.click(await screen.findByRole("button", { name: "Edit goal Ship" }));
    expect(screen.getByRole("textbox", { name: "Notes" })).toHaveValue("Keep this note");
  });

  it("saves a goal field reverted while its earlier edit is still being written", async () => {
    const goal = workspaceGoal("ship", { title: "Ship" });
    const { updateGoal } = setup([], [goal]);
    let complete!: (goal: Goal) => void;
    updateGoal.mockImplementationOnce(() => new Promise((resolve) => { complete = resolve; }));
    renderGoals(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);

    fireEvent.click(await screen.findByRole("button", { name: "Edit goal Ship" }));
    const title = screen.getByRole("textbox", { name: "Goal" });
    fireEvent.change(title, { target: { value: "Ship updates" } });
    fireEvent.blur(title);
    await waitFor(() => expect(updateGoal).toHaveBeenCalledExactlyOnceWith({ id: "ship", title: "Ship updates" }));
    fireEvent.change(title, { target: { value: "Ship" } });
    fireEvent.keyDown(title, { key: "Escape" });
    await act(async () => complete({ ...goal, title: "Ship updates" }));

    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(updateGoal).toHaveBeenLastCalledWith({ id: "ship", title: "Ship" });
    expect(screen.getByRole("button", { name: "Edit goal Ship" })).toBeInTheDocument();
  });

  it("deletes a goal only after confirmation and unlinks its tasks", async () => {
    const { deleteGoal } = setup([workspaceTask("linked", { title: "Linked", goalId: "ship" })], [workspaceGoal("ship", { title: "Ship" })]);
    const onTasksChanged = vi.fn();
    const { container } = renderGoals(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} onTasksChanged={onTasksChanged} />);

    await waitFor(() => expect(container.querySelector(".task-card-goal")).toHaveTextContent("Ship"));
    fireEvent.click(screen.getByRole("button", { name: /^Ship/ }));
    fireEvent.click(screen.getByRole("button", { name: "Edit goal Ship" }));
    const dialog = within(screen.getByRole("dialog", { name: "Goal" }));
    fireEvent.click(dialog.getByRole("button", { name: "Delete goal" }));
    expect(deleteGoal).not.toHaveBeenCalled();
    expect(dialog.getByText(/Its tasks stay and are unlinked/)).toBeInTheDocument();
    fireEvent.click(dialog.getByRole("button", { name: "Delete" }));

    await waitFor(() => expect(deleteGoal).toHaveBeenCalledWith("ship"));
    await waitFor(() => expect(container.querySelector(".task-card-goal")).toBeNull());
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /Show all tasks/ })).not.toBeInTheDocument();
    expect(onTasksChanged).toHaveBeenCalled();
  });

  it("keeps a new goal's dialog and text open when adding it fails, and adds it on a second try", async () => {
    const { createGoal } = setup([], []);
    createGoal.mockRejectedValueOnce(new Error("Could not add goal"));
    renderGoals(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);
    fireEvent.click(await within(await screen.findByRole("complementary", { name: "Goals" })).findByRole("button", { name: "Add goal" }));
    const dialog = within(screen.getByRole("dialog", { name: "Add goal" }));
    fireEvent.change(dialog.getByRole("textbox", { name: "Goal" }), { target: { value: "Ship IMAP" } });
    fireEvent.click(dialog.getByRole("button", { name: "Add goal" }));

    expect(await dialog.findByRole("alert")).toHaveTextContent("Could not add goal");
    expect(dialog.getByRole("textbox", { name: "Goal" })).toHaveValue("Ship IMAP");
    expect(dialog.getByRole("button", { name: "Add goal" })).toBeEnabled();
    fireEvent.click(dialog.getByRole("button", { name: "Add goal" }));
    await waitFor(() => expect(createGoal).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
  });

  it("keeps the goal and its dialog when deleting fails", async () => {
    const { deleteGoal } = setup([], [workspaceGoal("ship", { title: "Ship" })]);
    deleteGoal.mockRejectedValueOnce(new Error("Could not delete goal"));
    renderGoals(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);
    fireEvent.click(await screen.findByRole("button", { name: "Edit goal Ship" }));
    const dialog = within(screen.getByRole("dialog", { name: "Goal" }));
    fireEvent.click(dialog.getByRole("button", { name: "Delete goal" }));
    fireEvent.click(dialog.getByRole("button", { name: "Delete" }));

    expect(await dialog.findByRole("alert")).toHaveTextContent("Could not delete goal");
    expect(screen.getByRole("dialog", { name: "Goal" })).toBeInTheDocument();
    expect(dialog.getByRole("textbox", { name: "Goal" })).toHaveValue("Ship");
    expect(screen.getByRole("button", { name: "Edit goal Ship", hidden: true })).toBeInTheDocument();
  });

  it.each(["link to a goal", "create a goal and link"])("shows an alert and keeps the picker open when the picker fails to %s, so it can be retried", async (action) => {
    const { updateTask, createGoal } = setup([workspaceTask("plan", { title: "Plan launch" })], [workspaceGoal("ship", { title: "Ship IMAP" })]);
    if (action === "link to a goal") updateTask.mockRejectedValueOnce(new Error("Could not link task"));
    else createGoal.mockRejectedValueOnce(new Error("Could not link task"));
    const ref = createRef<TaskWorkspaceHandle>();
    renderGoals(<TaskSidebar ref={ref} accountId="you@example.com" onOpenThread={vi.fn()} />);
    await screen.findByRole("button", { name: /^Ship IMAP/ });
    await waitFor(() => expect(screen.getByText("Plan launch", { selector: "strong" }).closest("article")).toHaveAttribute("aria-current", "true"));

    act(() => ref.current!.linkSelectedToGoal());
    const picker = within(screen.getByRole("dialog", { name: "Link “Plan launch” to a goal" }));
    const input = picker.getByRole("combobox", { name: "Find or create a goal" });
    if (action === "link to a goal") {
      fireEvent.change(input, { target: { value: "ship" } });
      fireEvent.keyDown(input, { key: "Enter" });
    } else {
      fireEvent.change(input, { target: { value: "Hire a designer" } });
      fireEvent.click(picker.getByText(`Create ${formatPeriod(quarter)} goal “Hire a designer”`));
    }
    expect(await picker.findByRole("alert")).toHaveTextContent("Could not link task");
    expect(screen.getByRole("dialog", { name: "Link “Plan launch” to a goal" })).toBeInTheDocument();

    // Trying again works and closes the picker.
    if (action === "link to a goal") fireEvent.keyDown(input, { key: "Enter" });
    else fireEvent.click(picker.getByText(`Create ${formatPeriod(quarter)} goal “Hire a designer”`));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(updateTask).toHaveBeenLastCalledWith({ id: "plan", goalId: action === "link to a goal" ? "ship" : "created-goal" });
  });

  it("resizes the shared task context rail and remembers the width", async () => {
    setup([workspaceTask("todo", { title: "Draft agenda" })], []);
    const originalInnerWidth = Object.getOwnPropertyDescriptor(window, "innerWidth");
    Object.defineProperty(window, "innerWidth", { value: 1600, configurable: true });
    try {
      const { container } = renderGoals(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);
      const handle = await screen.findByRole("separator", { name: "Resize Task context" });
      expect(handle).toHaveAttribute("aria-controls", "workspace-Task-context");
      expect(container.querySelector("#workspace-Task-context")).toBeInTheDocument();
      const body = container.querySelector(".workspace-context-container") as HTMLElement;
      expect(body.style.getPropertyValue("--workspace-context-width")).toBe("340px");
      // The pane sits right of the divider, so ArrowLeft widens it.
      fireEvent.keyDown(handle, { key: "ArrowLeft" });
      expect(body.style.getPropertyValue("--workspace-context-width")).toBe("350px");
      await waitFor(() => expect(localStorage.getItem("threestrands.workspaceContextWidth")).toBe("350"));
      fireEvent.dblClick(handle);
      expect(body.style.getPropertyValue("--workspace-context-width")).toBe("340px");
    } finally {
      if (originalInnerWidth) Object.defineProperty(window, "innerWidth", originalInnerWidth);
    }
  });

  it("moves focus into the goals with the handle, steps with j and k without moving the task selection, and returns on Escape", async () => {
    setup([workspaceTask("first", { title: "First" }), workspaceTask("second", { title: "Second" })], [workspaceGoal("ship", { title: "Ship" })]);
    localStorage.setItem("threestrands.tasks.layout", "list");
    const ref = createRef<TaskWorkspaceHandle>();
    const { container } = renderGoals(<TaskSidebar ref={ref} accountId="you@example.com" onOpenThread={vi.fn()} />);
    await screen.findByRole("button", { name: /^Ship/ });
    await waitFor(() => expect(container.querySelector("#task-first")).toHaveAttribute("aria-current", "true"));

    act(() => ref.current!.focusGoals());
    const allTasks = screen.getByRole("button", { name: /All tasks/ });
    await waitFor(() => expect(allTasks).toHaveFocus());
    const down = new KeyboardEvent("keydown", { key: "j", bubbles: true, cancelable: true });
    act(() => { allTasks.dispatchEvent(down); });
    expect(down.defaultPrevented).toBe(true);
    expect(screen.getByRole("button", { name: /No goal/ })).toHaveFocus();
    fireEvent.keyDown(document.activeElement!, { key: "ArrowDown" });
    expect(screen.getByRole("button", { name: /^Ship/ })).toHaveFocus();
    fireEvent.keyDown(document.activeElement!, { key: "k" });
    expect(screen.getByRole("button", { name: /No goal/ })).toHaveFocus();

    fireEvent.keyDown(document.activeElement!, { key: "Escape" });
    expect(container.querySelector("#task-first .task-card-main")).toHaveFocus();
  });
  it("flags a current goal stale after three weeks without task activity", async () => {
    const old = new Date(Date.now() - 30 * 24 * 60 * 60 * 1000).toISOString();
    setup([workspaceTask("quiet", { goalId: "quiet-goal", updatedAt: old })], [
      workspaceGoal("quiet-goal", { title: "Quiet", createdAt: old }),
      workspaceGoal("fresh", { title: "Fresh" , createdAt: new Date().toISOString() }),
    ]);
    renderGoals(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);

    const quiet = await screen.findByRole("button", { name: /^Quiet/ });
    expect(within(quiet).getByText("Stale")).toHaveAttribute("title", "No task activity in 21 days");
    expect(within(screen.getByRole("button", { name: /^Fresh/ })).queryByText("Stale")).not.toBeInTheDocument();
  });

  it("prompts to review ended goals and settles each as achieved, dropped, or carried forward", async () => {
    const lastQuarter = shiftPeriod("quarter", quarter, -1);
    const { updateGoal } = setup([workspaceTask("linked", { goalId: "carry" })], [
      workspaceGoal("win", { title: "Win", period: lastQuarter }),
      workspaceGoal("drop", { title: "Drop", period: lastQuarter }),
      workspaceGoal("carry", { title: "Carry", period: lastQuarter }),
      workspaceGoal("current", { title: "Current" }),
    ]);
    renderGoals(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);

    const prompt = await screen.findByText("3 goals from a past period need review.");
    fireEvent.click(within(prompt.closest(".goal-review-prompt") as HTMLElement).getByRole("button", { name: "Review" }));
    const dialog = within(screen.getByRole("dialog", { name: "Review Goals" }));
    expect(dialog.getAllByRole("listitem").map((item) => item.getAttribute("aria-label"))).toEqual(["Carry", "Drop", "Win"]);

    fireEvent.click(within(dialog.getByRole("listitem", { name: "Win" })).getByRole("button", { name: "Achieved" }));
    await waitFor(() => expect(updateGoal).toHaveBeenCalledWith({ id: "win", status: "achieved" }));
    fireEvent.click(within(await dialog.findByRole("listitem", { name: "Drop" })).getByRole("button", { name: "Dropped" }));
    await waitFor(() => expect(updateGoal).toHaveBeenCalledWith({ id: "drop", status: "dropped" }));
    fireEvent.click(within(await dialog.findByRole("listitem", { name: "Carry" })).getByRole("button", { name: `Carry to ${formatPeriod(quarter)}` }));
    await waitFor(() => expect(updateGoal).toHaveBeenCalledWith({ id: "carry", period: quarter }));

    expect(await dialog.findByText(/All caught up/)).toBeInTheDocument();
    fireEvent.click(dialog.getByRole("button", { name: "Done" }));
    expect(screen.queryByText(/need review/)).not.toBeInTheDocument();
    expect(within(screen.getByRole("region", { name: "Quarter goals" })).getByRole("button", { name: /^Carry/ })).toHaveTextContent("1 open");
  });

  it("shows a failed settle on its row and defers the prompt for the quarter with Later", async () => {
    const lastQuarter = shiftPeriod("quarter", quarter, -1);
    const { updateGoal } = setup([], [workspaceGoal("stuck", { title: "Stuck", period: lastQuarter })]);
    updateGoal.mockRejectedValueOnce(new Error("Some goals that support this one fall outside its new period. Unlink them first."));
    const view = renderGoals(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);

    fireEvent.click(await screen.findByRole("button", { name: "Review" }));
    const row = within(screen.getByRole("dialog", { name: "Review Goals" }).querySelector("li")!);
    fireEvent.click(row.getByRole("button", { name: `Carry to ${formatPeriod(quarter)}` }));
    expect(await row.findByRole("alert")).toHaveTextContent("Unlink them first");
    fireEvent.click(screen.getByRole("button", { name: "Finish later" }));

    fireEvent.click(screen.getByRole("button", { name: "Later" }));
    expect(screen.queryByText(/needs review/)).not.toBeInTheDocument();
    expect(localStorage.getItem("threestrands.goals.reviewDeferredUntil")).toBe(quarter);
    view.unmount();
    renderGoals(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);
    await screen.findByRole("button", { name: /^Stuck/ });
    expect(screen.queryByText(/needs review/)).not.toBeInTheDocument();
  });

  it("reuses the goal created by a failed create-and-link on retry", async () => {
    const { updateTask, createGoal } = setup([workspaceTask("plan", { title: "Plan launch" })], []);
    updateTask.mockRejectedValueOnce(new Error("Could not link task"));
    // The stored title can differ from what was typed, so the picker still offers "Create" on retry.
    const stored = createGoal.getMockImplementation()!;
    createGoal.mockImplementationOnce((request) => stored({ ...request, title: `${request.title} (hiring)` }));
    const ref = createRef<TaskWorkspaceHandle>();
    renderGoals(<TaskSidebar ref={ref} accountId="you@example.com" onOpenThread={vi.fn()} />);
    await waitFor(() => expect(screen.getByText("Plan launch", { selector: "strong" }).closest("article")).toHaveAttribute("aria-current", "true"));

    act(() => ref.current!.linkSelectedToGoal());
    const picker = within(screen.getByRole("dialog", { name: "Link “Plan launch” to a goal" }));
    const input = picker.getByRole("combobox", { name: "Find or create a goal" });
    fireEvent.change(input, { target: { value: "Hire a designer" } });
    fireEvent.click(picker.getByText(`Create ${formatPeriod(quarter)} goal “Hire a designer”`));
    expect(await picker.findByRole("alert")).toHaveTextContent("Could not link task");

    fireEvent.click(picker.getByText(`Create ${formatPeriod(quarter)} goal “Hire a designer”`));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(createGoal).toHaveBeenCalledTimes(1);
    expect(updateTask).toHaveBeenCalledTimes(2);
    expect(updateTask).toHaveBeenLastCalledWith({ id: "plan", goalId: "created-goal" });
    expect(await screen.findAllByRole("button", { name: /^Hire a designer/ })).toHaveLength(1);
  });

  it("creates a new goal when the title changes after a failed create-and-link", async () => {
    const { updateTask, createGoal } = setup([workspaceTask("plan", { title: "Plan launch" })], []);
    updateTask.mockRejectedValueOnce(new Error("Could not link task"));
    const ref = createRef<TaskWorkspaceHandle>();
    renderGoals(<TaskSidebar ref={ref} accountId="you@example.com" onOpenThread={vi.fn()} />);
    await waitFor(() => expect(screen.getByText("Plan launch", { selector: "strong" }).closest("article")).toHaveAttribute("aria-current", "true"));

    act(() => ref.current!.linkSelectedToGoal());
    const picker = within(screen.getByRole("dialog", { name: "Link “Plan launch” to a goal" }));
    const input = picker.getByRole("combobox", { name: "Find or create a goal" });
    fireEvent.change(input, { target: { value: "Hire a designer" } });
    fireEvent.click(picker.getByText(`Create ${formatPeriod(quarter)} goal “Hire a designer”`));
    expect(await picker.findByRole("alert")).toHaveTextContent("Could not link task");

    fireEvent.change(input, { target: { value: "Hire two designers" } });
    fireEvent.click(picker.getByText(`Create ${formatPeriod(quarter)} goal “Hire two designers”`));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    expect(createGoal).toHaveBeenCalledTimes(2);
    expect(createGoal).toHaveBeenLastCalledWith(expect.objectContaining({ title: "Hire two designers" }));
  });

  it("links the selected task to a goal from the picker, creates a quarter goal from a new name, and unlinks", async () => {
    const { updateTask, createGoal } = setup([workspaceTask("plan", { title: "Plan launch" })], [
      workspaceGoal("ship", { title: "Ship IMAP" }),
      workspaceGoal("closed", { title: "Closed goal", status: "achieved" }),
    ]);
    const ref = createRef<TaskWorkspaceHandle>();
    renderGoals(<TaskSidebar ref={ref} accountId="you@example.com" onOpenThread={vi.fn()} />);
    await screen.findByRole("button", { name: /^Ship IMAP/ });
    await waitFor(() => expect(screen.getByText("Plan launch", { selector: "strong" }).closest("article")).toHaveAttribute("aria-current", "true"));

    act(() => ref.current!.linkSelectedToGoal());
    let picker = within(screen.getByRole("dialog", { name: "Link “Plan launch” to a goal" }));
    expect(picker.getAllByRole("option").map((option) => option.getAttribute("aria-label"))).toEqual(["No Goal, current", "Ship IMAP"]);
    fireEvent.change(picker.getByRole("combobox", { name: "Find or create a goal" }), { target: { value: "ship" } });
    fireEvent.keyDown(picker.getByRole("combobox", { name: "Find or create a goal" }), { key: "Enter" });
    await waitFor(() => expect(updateTask).toHaveBeenCalledWith({ id: "plan", goalId: "ship" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());

    act(() => ref.current!.linkSelectedToGoal());
    picker = within(screen.getByRole("dialog", { name: "Link “Plan launch” to a goal" }));
    fireEvent.change(picker.getByRole("combobox", { name: "Find or create a goal" }), { target: { value: "Hire a designer" } });
    fireEvent.click(picker.getByText(`Create ${formatPeriod(quarter)} goal “Hire a designer”`));
    await waitFor(() => expect(createGoal).toHaveBeenCalledWith({ accountId: "you@example.com", title: "Hire a designer", horizon: "quarter", period: quarter }));
    await waitFor(() => expect(updateTask).toHaveBeenLastCalledWith({ id: "plan", goalId: "created-goal" }));

    act(() => ref.current!.linkSelectedToGoal());
    picker = within(screen.getByRole("dialog", { name: "Link “Plan launch” to a goal" }));
    fireEvent.click(picker.getByRole("option", { name: "No Goal" }));
    await waitFor(() => expect(updateTask).toHaveBeenLastCalledWith({ id: "plan", goalId: null }));
  });
});

describe("TaskSidebar board status menu", () => {
  beforeEach(() => {
    vi.spyOn(mailClient, "listNoteTasks").mockResolvedValue([]);
    vi.spyOn(mailClient, "noteTaskWarnings").mockResolvedValue([]);
  });
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
    localStorage.clear();
  });

  it("completes and reopens directly from the status circle and marks the arriving card", async () => {
    const task = workspaceTask("plan", { title: "Plan launch" });
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([task]);
    const setTaskStatus = vi.spyOn(mailClient, "setTaskStatus").mockImplementation(async (_id, status) => ({ ...task, status }));
    render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);

    const complete = await screen.findByRole("button", { name: "Complete Plan launch" });
    expect(complete.closest("article")).not.toHaveAttribute("data-column-arrival");
    fireEvent.click(complete);
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    const reopen = await within(screen.getByRole("region", { name: "Done" })).findByRole("button", { name: "Reopen Plan launch" });
    expect(setTaskStatus).toHaveBeenCalledWith("plan", "completed");
    expect(reopen.closest("article")).toHaveAttribute("data-column-arrival", "right");

    fireEvent.click(reopen);
    const reopened = await within(screen.getByRole("region", { name: "To Do" })).findByRole("button", { name: "Complete Plan launch" });
    expect(setTaskStatus).toHaveBeenCalledWith("plan", "open");
    expect(reopened.closest("article")).toHaveAttribute("data-column-arrival", "left");
  });

  it("offers every column from the three-dot menu and selects the card", async () => {
    let current = workspaceTask("plan", { title: "Plan launch", status: "in_progress" });
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([current, workspaceTask("other", { title: "Other" })]);
    const setTaskStatus = vi.spyOn(mailClient, "setTaskStatus").mockImplementation(async (_id, status) => {
      current = { ...current, status };
      return current;
    });
    const { container } = render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);

    const trigger = await screen.findByRole("button", { name: "Change status of Plan launch" });
    expect(screen.queryByRole("button", { name: /^Move / })).not.toBeInTheDocument();
    expect(container.querySelector(".task-board-moves")).toBeNull();
    expect(trigger).toHaveAccessibleDescription("Status: In Progress");
    expect(trigger.closest("article")!.querySelector(".task-card-main")).not.toContainElement(trigger);
    fireEvent.click(trigger);
    expect(container.querySelector("#task-plan")).toHaveClass("selected");
    const menu = screen.getByRole("menu", { name: "Change status of Plan launch" });
    expect(within(menu).getByRole("menuitemradio", { name: "In Progress" })).toHaveAttribute("aria-checked", "true");
    expect(within(menu).getByRole("menuitemradio", { name: "Done" })).toHaveAttribute("aria-checked", "false");

    // Choosing the current column does nothing.
    fireEvent.click(within(menu).getByRole("menuitemradio", { name: "In Progress" }));
    expect(setTaskStatus).not.toHaveBeenCalled();
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Change status of Plan launch" }));
    fireEvent.click(screen.getByRole("menuitemradio", { name: "Done" }));
    await waitFor(() => expect(setTaskStatus).toHaveBeenCalledWith("plan", "completed"));
    expect(await within(screen.getByRole("region", { name: "Done" })).findByText("Plan launch")).toBeInTheDocument();
  });

  it("moves with the arrow keys and Enter, and Escape returns focus to the menu button", async () => {
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([workspaceTask("plan", { title: "Plan launch" })]);
    const setTaskStatus = vi.spyOn(mailClient, "setTaskStatus").mockImplementation(async (_id, status) => workspaceTask("plan", { title: "Plan launch", status }));
    render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);

    const trigger = await screen.findByRole("button", { name: "Change status of Plan launch" });
    trigger.focus();
    fireEvent.keyDown(trigger, { key: "ArrowDown" });
    const menu = screen.getByRole("menu");
    expect(within(menu).getByRole("menuitemradio", { name: "To Do" })).toHaveFocus();
    fireEvent.keyDown(menu, { key: "Escape" });
    expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    expect(trigger).toHaveFocus();

    fireEvent.keyDown(trigger, { key: "ArrowDown" });
    fireEvent.keyDown(screen.getByRole("menu"), { key: "ArrowDown" });
    expect(screen.getByRole("menuitemradio", { name: "In Progress" })).toHaveFocus();
    fireEvent.click(screen.getByRole("menuitemradio", { name: "In Progress" }));
    await waitFor(() => expect(setTaskStatus).toHaveBeenCalledWith("plan", "in_progress"));
  });

  it("opens the same menu from a right-click on the card without the native menu", async () => {
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([workspaceTask("plan", { title: "Plan launch" })]);
    render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);

    const card = (await screen.findByText("Plan launch", { selector: "strong" })).closest("article")!;
    expect(fireEvent.contextMenu(card)).toBe(false);
    expect(screen.getByRole("menu", { name: "Change status of Plan launch" })).toBeInTheDocument();
  });

  it("starts no drag from the status circle", async () => {
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([workspaceTask("plan", { title: "Plan launch" })]);
    const { container } = render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);

    const trigger = await screen.findByRole("button", { name: "Complete Plan launch" });
    fireEvent.pointerDown(trigger, { button: 0, clientX: 10, clientY: 10, pointerId: 1 });
    fireEvent.pointerMove(trigger, { clientX: 80, clientY: 10, pointerId: 1 });
    expect(container.querySelector(".task-card.dragging")).toBeNull();
    expect(container.querySelector(".task-drag-preview")).toBeNull();
  });

  it("keeps In Progress out of a note task's menu and disables the menu for a conflicted note", async () => {
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([]);
    vi.spyOn(mailClient, "listNoteTasks").mockResolvedValue([
      { id: "note:n1:m1", markerId: "m1", noteId: "n1", noteTitle: "Plans", title: "Inside a note", checked: false, updatedAt: "v1", completedAt: null, conflicted: false },
      { id: "note:n2:m2", markerId: "m2", noteId: "n2", noteTitle: "Clash", title: "Conflicted note task", checked: false, updatedAt: "v1", completedAt: null, conflicted: true },
    ]);
    render(<TaskSidebar accountId={null} onOpenThread={vi.fn()} />);

    fireEvent.click(await screen.findByRole("button", { name: "Change status of Inside a note" }));
    expect(within(screen.getByRole("menu")).getAllByRole("menuitemradio").map((item) => item.textContent)).toEqual(["To Do", "Done"]);
    expect(screen.getByRole("button", { name: "Change status of Conflicted note task" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Complete Conflicted note task" })).toBeDisabled();
    fireEvent.contextMenu(screen.getByText("Conflicted note task", { selector: "strong" }).closest("article")!);
    expect(screen.queryByRole("menu", { name: "Change status of Conflicted note task" })).not.toBeInTheDocument();
  });

  it("keeps Draft Follow-Up on its own row, only when it applies", async () => {
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([
      workspaceTask("due", { title: "Chase reply", kind: "follow_up", threadId: "t1", dueKind: "date", dueValue: localDate(-1) }),
      workspaceTask("plain", { title: "Plain" }),
    ]);
    const { container } = render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} onDraftFollowUp={vi.fn()} />);

    expect(await within((await screen.findByText("Chase reply", { selector: "strong" })).closest("article")!).findByRole("button", { name: "Draft Follow-Up" })).toBeInTheDocument();
    expect(container.querySelectorAll(".task-board-footer")).toHaveLength(1);
  });

  it("counts open tasks in the heading, always matching the All chip, and hides due dates on finished cards", async () => {
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([
      workspaceTask("a", { title: "Alpha", dueKind: "date", dueValue: localDate(1) }),
      workspaceTask("b", { title: "Beta" }),
      workspaceTask("done", { title: "Finished", status: "completed", completedAt: new Date().toISOString(), dueKind: "date", dueValue: localDate(-3) }),
      workspaceTask("gone", { title: "Dropped", status: "cancelled", completedAt: new Date().toISOString(), dueKind: "date", dueValue: localDate(-3) }),
    ]);
    const { container } = render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);

    expect(await screen.findByRole("heading", { level: 1, name: "2 open tasks" })).toBeInTheDocument();
    expect(within(screen.getByRole("navigation", { name: "Task views" })).getByRole("button", { name: /^All/ })).toHaveTextContent("All2");
    expect(container.querySelector("#task-a")).toHaveTextContent(/Tomorrow/);
    expect(container.querySelector("#task-done .task-card-meta")).toBeNull();
    expect(container.querySelector("#task-gone")).not.toHaveClass("task-card-overdue");
    expect(container.querySelector("#task-gone")).not.toHaveTextContent(/Yesterday|ago|\d{4}/);

    fireEvent.change(screen.getByRole("searchbox", { name: "Search tasks" }), { target: { value: "alp" } });
    expect(screen.getByRole("heading", { level: 1, name: "1 open task" })).toBeInTheDocument();
    fireEvent.change(screen.getByRole("searchbox", { name: "Search tasks" }), { target: { value: "zzz" } });
    expect(screen.getByRole("heading", { level: 1, name: "No open tasks" })).toBeInTheDocument();
  });

  it("puts the search field and view chips in one toolbar", async () => {
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([workspaceTask("a")]);
    const { container } = render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);

    const toolbar = await waitFor(() => {
      const found = container.querySelector(".task-toolbar");
      expect(found).not.toBeNull();
      return found as HTMLElement;
    });
    expect(within(toolbar).getByRole("searchbox", { name: "Search tasks" })).toBeInTheDocument();
    expect(within(toolbar).getByRole("navigation", { name: "Task views" })).toBeInTheDocument();
  });

  it("shows a Notes section with Add Note, and lists the source conversation once in Conversations", async () => {
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([workspaceTask("t", { title: "Reply to Sam", threadId: "thread-1", subjectSnapshot: "Budget", evidenceText: "Can you reply by Friday?" })]);
    vi.spyOn(mailClient, "contextCandidates").mockResolvedValue([]);
    const onAddNote = vi.fn();
    render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} onAddNote={onAddNote} />);

    const dialog = await openTask("Reply to Sam");
    const notes = await dialog.findByRole("region", { name: "Notes" });
    fireEvent.click(within(notes).getByRole("button", { name: "Add Note" }));
    expect(onAddNote).toHaveBeenCalledOnce();
    expect(dialog.queryByRole("region", { name: "Source conversation" })).not.toBeInTheDocument();
    expect(dialog.getAllByRole("region", { name: "Conversations" })).toHaveLength(1);
    expect(dialog.getAllByText("Budget")).toHaveLength(1);
    expect(dialog.getByRole("textbox", { name: "Title" })).toHaveAccessibleDescription("Changes save automatically");
  });

  it("shows a paperclip count on cards whose tasks have pinned files", async () => {
    const pinned = (id: string, taskId: string): TaskAttachment => ({
      id, taskId, name: `${id}.pdf`, mimeType: "application/pdf", size: 10, image: false, available: true, createdAt: "2026-10-01T10:00:00Z",
    });
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([workspaceTask("with-files", { title: "With files" }), workspaceTask("plain", { title: "Plain" })]);
    vi.spyOn(mailClient, "listTaskAttachments").mockResolvedValue([pinned("a", "with-files"), pinned("b", "with-files")]);
    render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);

    const card = (await screen.findByText("With files", { selector: "strong" })).closest("article")!;
    await waitFor(() => expect(within(card).getByText("2 attachments")).toBeInTheDocument());
    expect(card.querySelector(".task-card-attachments svg")).not.toBeNull();
    const plain = screen.getByText("Plain", { selector: "strong" }).closest("article")!;
    expect(plain.querySelector(".task-card-attachments")).toBeNull();
  });

  it("leaves mail files already pinned to the selected task out of its related Files", async () => {
    const pinned: TaskAttachment = {
      id: "pin-1", taskId: "t", name: "pinned.pdf", mimeType: "application/pdf", size: 10, image: false, available: true,
      createdAt: "2026-10-01T10:00:00Z", sourceMessageId: "m1", sourceAttachmentId: "part:0.1",
    };
    const file = (messageId: string, filename: string): WorkspaceFile => ({
      accountId: "you@example.com", messageId, threadId: "thread-1", subject: "Budget", sentAt: "2026-10-01T10:00:00Z",
      sender: "sam@example.com", direction: "received", attachment: { id: "part:0.1", filename, mimeType: "application/pdf", size: 10 }, starred: false, availability: "unknown",
    });
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([workspaceTask("t", { title: "Reply to Sam", threadId: "thread-1", subjectSnapshot: "Budget" })]);
    vi.spyOn(mailClient, "listTaskAttachments").mockResolvedValue([pinned]);
    vi.spyOn(mailClient, "contextCandidates").mockResolvedValue([]);
    vi.spyOn(mailClient, "listFiles").mockResolvedValue({ files: [file("m1", "pinned.pdf"), file("m2", "other.pdf")], total: 2 });
    render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);

    const dialog = await openTask("Reply to Sam");
    const files = await dialog.findByRole("region", { name: "Files" });
    await waitFor(() => expect(within(files).getAllByRole("button", { name: /other\.pdf/ }).length).toBeGreaterThan(0));
    await waitFor(() => expect(within(files).queryByRole("button", { name: /pinned\.pdf/ })).not.toBeInTheDocument());
    expect(files.querySelector(".context-count")).toHaveTextContent("1");
  });

  it("renders a task with an unknown runtime status in To Do without crashing", async () => {
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([
      workspaceTask("future", { title: "Future task", status: "future_status" as ThreadTask["status"] }),
    ]);
    vi.spyOn(mailClient, "listGoals").mockResolvedValue([]);
    render(<TaskSidebar accountId="you@example.com" onOpenThread={vi.fn()} />);

    const toDo = await screen.findByRole("region", { name: "To Do" });
    expect(await within(toDo).findByText("Future task", { selector: "strong" })).toBeInTheDocument();
    const statusButton = within(toDo).getByRole("button", { name: "Complete Future task" });
    expect(statusButton).toHaveAccessibleDescription("Status: To Do");
  });
});
