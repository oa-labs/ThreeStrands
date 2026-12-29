import { markdownEntityLink } from "./noteEntities";
import { NOTE_SCROLL_POSITIONS_KEY } from "./noteScrollPositions";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, onTestFinished, vi } from "vitest";
import { App } from "./App";
import { mailClient } from "./data/client";
import type { ThreadTask } from "./domain";
import { SEARCH_DEBOUNCE_MS } from "./SearchField";
import { clearScheduleCache } from "./calendarScheduleCache";
import { contactProfile } from "./test/contactProfile";
import { openMessageLink } from "./mailtoLink";
import { advance, archiveSelected, findOpenConversation, mockConnectedCalendar, resetDemoThreads, useConversationFixture } from "./test/appHarness";

vi.mock("./openExternal", () => ({ openUrl: vi.fn(() => Promise.resolve()) }));

// Spies on the shared mail client outlive the test that made them unless they
// are restored, and a later test then reads the mocked answer (for example a
// stubbed Keep in Touch list changes the Contacts badge). Restore after every
// test so the file passes in any order.
afterEach(() => {
  vi.restoreAllMocks();
});

describe("keyboard-first task and action workspaces", () => {
  beforeEach(() => resetDemoThreads());

  afterEach(cleanup);

  it("opens keyboard help with ? rather than a toolbar button", async () => {
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    expect(screen.queryByRole("button", { name: /Keyboard Shortcuts/ })).not.toBeInTheDocument();
    fireEvent.keyDown(window, { key: "?" });
    expect(await screen.findByRole("dialog", { name: "Keyboard Shortcuts" })).toBeInTheDocument();
  });

  it("hides Mail's side panel with a backslash or its divider, keeps it mounted, and remembers it apart from other views", async () => {
    localStorage.clear();
    const { container } = render(<App />);
    await screen.findByRole("button", { name: "Archive (e)" });
    const shell = container.querySelector("main.app-shell")!;
    const panel = await screen.findByRole("complementary", { name: "Conversation context" });
    expect(screen.getByRole("separator", { name: "Resize Context" })).toHaveAttribute("aria-controls", panel.id);
    fireEvent.keyDown(window, { key: "\\" });
    expect(shell).toHaveClass("side-panel-collapsed");
    // Hidden by the layout, the panel keeps its state for when it returns.
    expect(panel).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Show Context" }));
    expect(shell).not.toHaveClass("side-panel-collapsed");
    fireEvent.keyDown(window, { key: "\\" });
    expect(shell).toHaveClass("side-panel-collapsed");
    fireEvent.click(screen.getByRole("button", { name: "Notes (4)" }));
    expect(await screen.findByRole("complementary", { name: "Note context" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Inbox (1)" }));
    await waitFor(() => expect(shell).toHaveClass("side-panel-collapsed"));
    fireEvent.keyDown(window, { key: "\\" });
    expect(shell).not.toHaveClass("side-panel-collapsed");
  });

  it("opens task entry as a modal without changing the right workspace", async () => {
    render(<App />);
    await screen.findByRole("button", { name: "Archive (e)" });

    fireEvent.keyDown(window, { key: "d" });
    const dialog = await screen.findByRole("dialog", { name: "Add Task" });
    expect(within(dialog).getByRole("textbox", { name: "Title" })).toHaveFocus();
    expect(screen.queryByRole("complementary", { name: "Actions" })).not.toBeInTheDocument();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("dialog", { name: "Add Task" })).not.toBeInTheDocument();
  });

  it("switches directly between mail and task views, with 0 opening Today", async () => {
    let taskStore: ThreadTask[] = [];
    const listTasks = vi.spyOn(mailClient, "listTasks").mockImplementation(async () => taskStore);
    const createTask = vi.spyOn(mailClient, "createTask").mockImplementation(async (request) => {
      const task = {
      id: "task-title-first", accountId: "demo@example.com", threadId: null, sourceMessageId: null,
      subjectSnapshot: null, title: request.title, notes: null, kind: "action", dueKind: "none",
      dueValue: null, timeZone: null, repeatIntervalDays: null, status: "open", completionSource: null,
      evidenceText: null, waitAfter: null, createdAt: "2026-09-19T10:00:00Z", updatedAt: "2026-09-19T10:00:00Z", completedAt: null,
      } satisfies ThreadTask;
      taskStore = [task];
      return task;
    });
    try {
    render(<App />);
    await screen.findByRole("region", { name: "Inbox" });

    fireEvent.keyDown(window, { key: "3" });
    const workspace = screen.getByRole("region", { name: "Tasks" });
    expect(workspace).toBeInTheDocument();

    fireEvent.keyDown(window, { key: "d" });
    const quickAdd = await screen.findByRole("dialog", { name: "Add Task" });
    const titleField = within(quickAdd).getByRole("textbox", { name: "Task Title" });
    expect(titleField).toHaveValue("");
    expect(titleField).toHaveFocus();
    fireEvent.change(titleField, { target: { value: "Prepare launch notes" } });
    fireEvent.click(within(quickAdd).getByRole("button", { name: "Add Task" }));
    await waitFor(() => expect(createTask).toHaveBeenCalledWith({
      accountId: "demo@example.com", threadId: null, subjectSnapshot: null, title: "Prepare launch notes", kind: "action",
    }));
    await waitFor(() => expect(workspace.querySelector("#task-task-title-first")).toHaveAttribute("aria-current", "true"));
    expect(within(workspace).getByText("Prepare launch notes", { selector: "strong" })).toBeInTheDocument();
    expect(workspace.querySelector(".task-add-button")).not.toHaveAttribute("title");
    // Workspace shortcuts stay suspended while the quick-add dialog is open for batch entry.
    expect(titleField).toHaveFocus();
    fireEvent.keyDown(titleField, { key: "1" });
    expect(screen.getByRole("dialog", { name: "Add Task" })).toBeInTheDocument();
    fireEvent.click(within(quickAdd).getByRole("button", { name: "Done" }));
    expect(screen.queryByRole("dialog", { name: "Add Task" })).not.toBeInTheDocument();

    // 0 opens Today from any view, and 1 returns to Mail.
    fireEvent.keyDown(window, { key: "0" });
    expect(await screen.findByRole("region", { name: "Today" })).toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Tasks" })).not.toBeInTheDocument();

    fireEvent.keyDown(window, { key: "1" });
    expect(screen.getByRole("region", { name: "Inbox" })).toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Today" })).not.toBeInTheDocument();

    fireEvent.keyDown(window, { key: "0" });
    expect(await screen.findByRole("region", { name: "Today" })).toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Inbox" })).not.toBeInTheDocument();
    } finally {
      listTasks.mockRestore();
      createTask.mockRestore();
    }
  });

  it("restores the selected calendar week after switching to mail and back", async () => {
    const { container } = render(<App />);
    await screen.findByRole("region", { name: "Inbox" });

    fireEvent.keyDown(window, { key: "2" });
    const week = await screen.findByRole("region", { name: "Calendar week" });
    expect(container.querySelector("main")).toHaveClass("week-open");
    fireEvent.click(within(week).getByRole("button", { name: "Calendars" }));
    expect(within(week).getByRole("complementary", { name: "Calendars" })).toBeInTheDocument();
    expect(within(within(week).getByRole("complementary", { name: "Calendars" })).queryByRole("grid")).not.toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Inbox" })).not.toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Conversation" })).not.toBeInTheDocument();

    fireEvent.click(within(week).getByRole("button", { name: "Next Week (=)" }));
    const selectedWeekStart = week.querySelector(".calendar-week-day-label")?.textContent;
    expect(selectedWeekStart).toBeTruthy();

    fireEvent.keyDown(window, { key: "1" });
    expect(await screen.findByRole("region", { name: "Inbox" })).toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Calendar week" })).not.toBeInTheDocument();

    fireEvent.keyDown(window, { key: "2" });
    const restoredWeek = await screen.findByRole("region", { name: "Calendar week" });
    expect(restoredWeek.querySelector(".calendar-week-day-label")).toHaveTextContent(selectedWeekStart!);
    expect(within(restoredWeek).getByRole("complementary", { name: "Calendars" })).toBeInTheDocument();
  });

  it("restores the email reading position after visiting Contacts", async () => {
    vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => { callback(0); return 0; });
    try {
      const { container } = render(<App />);
      await findOpenConversation("Welcome to ThreeStrands");
      await waitFor(() => expect(container.querySelector(".message-stack")).not.toBeNull());
      const stack = container.querySelector<HTMLElement>(".message-stack")!;
      const latest = stack.querySelector<HTMLElement>("[data-message-id]:last-child")!;
      Object.defineProperty(stack, "clientHeight", { configurable: true, value: 600 });
      Object.defineProperty(stack, "scrollHeight", { configurable: true, value: 5000 });
      stack.getBoundingClientRect = () => ({ top: 0, bottom: 600 }) as DOMRect;
      latest.getBoundingClientRect = () => ({ top: -1800, bottom: 3200 }) as DOMRect;
      stack.scrollTop = 1800;
      fireEvent.wheel(window);
      fireEvent.scroll(stack);

      fireEvent.click(screen.getByRole("button", { name: "Contacts (5)" }));
      await screen.findByRole("heading", { name: "Contacts" });
      expect(container.querySelector(".message-stack")).toBeNull();
      fireEvent.keyDown(window, { key: "1" });
      await findOpenConversation("Welcome to ThreeStrands");
      const restored = container.querySelector<HTMLElement>(".message-stack")!;
      expect(restored).not.toBe(stack);
      expect(restored.scrollTop).toBe(1800);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("restores the selected contact after switching to Mail and back", async () => {
    const save=(name:string,email:string)=>mailClient.saveContactProfile({id:null,displayName:name,role:null,company:null,location:null,bio:null,notes:null,links:[],photoData:null,favorite:false,addresses:[email],birthday:null});
    const first=await save("A First Contact","first-selection@example.com");
    const selected=await save("Z Remembered Contact","remembered-selection@example.com");
    try {
      render(<App/>);
      await screen.findByRole("region",{name:"Inbox"});
      fireEvent.keyDown(window,{key:"5"});
      fireEvent.click(await screen.findByRole("button",{name:/Z Remembered Contact/}));
      await screen.findByRole("heading",{name:"Z Remembered Contact"});
      fireEvent.keyDown(window,{key:"1"});
      await waitFor(()=>expect(screen.queryByRole("heading",{name:"Contacts"})).not.toBeInTheDocument());
      fireEvent.keyDown(window,{key:"5"});
      expect(await screen.findByRole("heading",{name:"Z Remembered Contact"})).toBeVisible();
      expect(await screen.findByRole("button",{name:/Z Remembered Contact/})).toHaveAttribute("aria-pressed","true");
    } finally {
      cleanup();
      await mailClient.deleteContactProfile(first.id);
      await mailClient.deleteContactProfile(selected.id);
    }
  });

  it("alternates contact views with Tab and remembers the last one when the address book reopens", async () => {
    localStorage.removeItem("threestrands.contacts.view");
    try {
      render(<App />);
      await screen.findByRole("region", { name: "Inbox" });

      fireEvent.keyDown(window, { key: "5" });
      const allTab = await screen.findByRole("tab", { name: "All Contacts" });
      expect(allTab).toHaveAttribute("aria-selected", "true");

      fireEvent.keyDown(document.body, { key: "Tab" });
      expect(await screen.findByRole("tab", { name: /Keep in Touch/ })).toHaveAttribute("aria-selected", "true");
      expect(localStorage.getItem("threestrands.contacts.view")).toBe("keepInTouch");

      // Tab works from the search box too, as it does from mail search.
      fireEvent.keyDown(screen.getByRole("textbox", { name: "Search Contacts" }), { key: "Tab", shiftKey: true });
      expect(await screen.findByRole("tab", { name: "All Contacts" })).toHaveAttribute("aria-selected", "true");
      fireEvent.keyDown(document.body, { key: "Tab" });
      expect(await screen.findByRole("tab", { name: /Keep in Touch/ })).toHaveAttribute("aria-selected", "true");

      fireEvent.keyDown(window, { key: "5" });
      await waitFor(() => expect(screen.queryByRole("heading", { name: "Contacts" })).not.toBeInTheDocument());
      fireEvent.keyDown(window, { key: "5" });
      expect(await screen.findByRole("tab", { name: /Keep in Touch/ })).toHaveAttribute("aria-selected", "true");
    } finally {
      localStorage.removeItem("threestrands.contacts.view");
    }
  });

  it("orders the navbar views by their keys, with Notes on 4, and separates them from utility actions", async () => {
    render(<App />);
    await screen.findByRole("region", { name: "Inbox" });

    const navbar = screen.getByRole("navigation", { name: "Mailboxes" });
    const accountRail = navbar.querySelector(".account-rail");
    expect(accountRail).toBeInTheDocument();
    const accountsSeparator = accountRail?.nextElementSibling;
    expect(accountsSeparator).toHaveClass("sidebar-accounts-separator");
    const navGroup = accountsSeparator?.nextElementSibling;
    expect(navGroup).toHaveClass("sidebar-nav");

    const composeButton = within(navbar).getByRole("button", { name: "New Message (c)" });
    const composeGroup = composeButton.closest(".sidebar-compose");
    expect(navGroup).toContainElement(composeButton);
    expect(composeGroup).toContainElement(composeButton);
    expect(composeGroup?.nextElementSibling).toContainElement(within(navbar).getByRole("button", { name: "Today (0)" }));
    const tasksButton = within(navbar).getByRole("button", { name: "Tasks (3)" });
    const notesButton = within(navbar).getByRole("button", { name: "Notes (4)" });
    expect(tasksButton.parentElement?.nextElementSibling).toContainElement(notesButton);
    const contactsButton = within(navbar).getByRole("button", { name: "Contacts (5)" });
    expect(notesButton.parentElement?.nextElementSibling).toContainElement(contactsButton);

    const filesButton = within(navbar).getByRole("button", { name: "Files (6)" });
    expect(contactsButton.parentElement?.nextElementSibling).toContainElement(filesButton);
    const agentsButton = within(navbar).getByRole("button", { name: "Agents (7)" });
    expect(filesButton.parentElement?.nextElementSibling).toContainElement(agentsButton);
    const secondaryGroup = filesButton.closest(".sidebar-secondary");
    expect(secondaryGroup).toContainElement(agentsButton);
    expect(secondaryGroup?.parentElement).toBe(navGroup);
    expect(secondaryGroup?.nextElementSibling).toBeNull();

    const spacer = navGroup?.nextElementSibling;
    expect(spacer).toHaveClass("sidebar-spacer");
    const separator = spacer?.nextElementSibling;
    expect(separator).toHaveClass("sidebar-nav-separator");
    const utilities = separator?.nextElementSibling;
    expect(utilities).toHaveClass("sidebar-utilities");
    expect(utilities).toContainElement(within(navbar).getByRole("button", { name: "Refresh Mail" }));
    expect(utilities).toContainElement(within(navbar).getByRole("button", { name: /^Settings \(/ }));
  });

  it("badges the navbar Contacts button with reminders that are due and opens on Keep in Touch from the palette", async () => {
    const day = 86_400_000;
    const contact = (id: string, dueInDays: number) => contactProfile({
      id, displayName: id, addresses: [`${id}@example.com`],
      keepInTouch: { intervalDays: 7, startedAt: null, snoozedUntil: null, snoozedAt: null, lastTouchAt: null },
      keepInTouchDueAt: new Date(Date.now() + dueInDays * day).toISOString(),
    });
    vi.spyOn(mailClient, "listKeepInTouch").mockResolvedValue([contact("overdue", -3), contact("today", 0), contact("later", 20)]);
    render(<App />);
    await screen.findByRole("region", { name: "Inbox" });

    const navbar = screen.getByRole("navigation", { name: "Mailboxes" });
    const contactsButton = await within(navbar).findByRole("button", { name: "Contacts (5), 2 Due to Reconnect" });
    expect(contactsButton.querySelector(".nav-button-badge")).toHaveTextContent("2");

    fireEvent.keyDown(window, { key: "k", metaKey: true });
    fireEvent.change(await screen.findByRole("textbox", { name: "Filter Commands" }), { target: { value: "Keep in Touch" } });
    fireEvent.click(await screen.findByRole("button", { name: /Go to Keep in Touch/ }));
    expect(await screen.findByRole("tab", { name: /Keep in Touch/ })).toHaveAttribute("aria-selected", "true");
  });

  it("opens Notes with 4, and on today's note from the palette after another note was open", async () => {
    const note = await mailClient.createNote("Wiring check", "Earlier text");
    localStorage.setItem("threestrands.notes.last", note.id);
    onTestFinished(() => localStorage.removeItem("threestrands.notes.last"));
    render(<App />);
    await screen.findByRole("region", { name: "Inbox" });
    fireEvent.keyDown(window, { key: "4" });
    const notes = await screen.findByRole("region", { name: "Notes" });
    expect(await within(notes).findByRole("textbox", { name: "Title" })).toHaveValue("Wiring check");
    expect(within(screen.getByRole("navigation", { name: "Mailboxes" })).getByRole("button", { name: "Notes (4)" })).toHaveClass("active");

    fireEvent.keyDown(window, { key: "1" });
    await waitFor(() => expect(screen.queryByRole("region", { name: "Notes" })).not.toBeInTheDocument());
    fireEvent.keyDown(window, { key: "k", metaKey: true });
    fireEvent.change(await screen.findByRole("textbox", { name: "Filter Commands" }), { target: { value: "Today's Note" } });
    fireEvent.click(await screen.findByRole("button", { name: /Open Today's Note/ }));
    const reopened = await screen.findByRole("region", { name: "Notes" });
    await waitFor(() => expect(within(reopened).getByRole("button", { name: /^Today/ })).toHaveAttribute("aria-current", "true"));
  });

  it("restores a note's scroll position after switching to Mail and back", async () => {
    const note = await mailClient.createNote("Long scroll note", "Paragraph\n".repeat(120));
    localStorage.setItem("threestrands.notes.last", note.id);
    onTestFinished(() => {
      localStorage.removeItem("threestrands.notes.last");
      localStorage.removeItem(NOTE_SCROLL_POSITIONS_KEY);
    });
    const { container } = render(<App />);
    await screen.findByRole("region", { name: "Inbox" });
    fireEvent.keyDown(window, { key: "4" });
    const notes = await screen.findByRole("region", { name: "Notes" });
    await waitFor(() => expect(within(notes).getByRole("textbox", { name: "Title" })).toHaveValue("Long scroll note"));
    const pane = container.querySelector<HTMLElement>(".notes-editor-pane")!;
    Object.defineProperty(pane, "clientHeight", { configurable: true, value: 600 });
    Object.defineProperty(pane, "scrollHeight", { configurable: true, value: 4000 });
    pane.scrollTop = 1200;
    fireEvent.wheel(window);
    fireEvent.scroll(pane);

    fireEvent.keyDown(window, { key: "1" });
    await waitFor(() => expect(screen.queryByRole("region", { name: "Notes" })).not.toBeInTheDocument());

    fireEvent.keyDown(window, { key: "4" });
    const reopened = await screen.findByRole("region", { name: "Notes" });
    await waitFor(() => expect(within(reopened).getByRole("textbox", { name: "Title" })).toHaveValue("Long scroll note"));
    const restoredPane = container.querySelector<HTMLElement>(".notes-editor-pane")!;
    expect(restoredPane).not.toBe(pane);
    await waitFor(() => expect(restoredPane.scrollTop).toBe(1200));
  });


  it("sends the navbar Calendar button to the week calendar view and the Inbox button back to mail", async () => {
    const { container } = render(<App />);
    await screen.findByRole("region", { name: "Inbox" });
    expect(screen.queryByRole("button", { name: "Today’s Schedule (t)" })).not.toBeInTheDocument();

    const inboxButton = screen.getByRole("button", { name: "Inbox (1)" });
    expect(inboxButton).toHaveClass("active");

    fireEvent.click(screen.getByRole("button", { name: "Calendar (2)" }));
    await screen.findByRole("region", { name: "Calendar week" });
    expect(container.querySelector("main")).toHaveClass("week-open");
    expect(screen.getByRole("button", { name: "Calendar (2)" })).toHaveClass("active");
    expect(screen.queryByRole("region", { name: "Inbox" })).not.toBeInTheDocument();
    expect(inboxButton).not.toHaveClass("active");

    fireEvent.click(inboxButton);
    expect(await screen.findByRole("region", { name: "Inbox" })).toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Calendar week" })).not.toBeInTheDocument();
    expect(inboxButton).toHaveClass("active");
  });

  it("replaces the mail viewport and manages tasks through the focused keyboard commands", async () => {
    const tasks = [
      {
        id: "task-welcome", accountId: "demo@example.com", threadId: "welcome", sourceMessageId: null,
        subjectSnapshot: "Welcome to ThreeStrands", title: "Read the welcome guide", notes: null,
        kind: "action" as const, dueKind: "none" as const, dueValue: null, timeZone: null,
        repeatIntervalDays: null, status: "open" as const, completionSource: null, evidenceText: null,
        waitAfter: null, createdAt: "2026-09-19T10:00:00Z", updatedAt: "2026-09-19T10:00:00Z", completedAt: null,
      },
      {
        id: "task-roadmap", accountId: "demo@example.com", threadId: "roadmap", sourceMessageId: null,
        subjectSnapshot: "Phase 1: read and triage", title: "Review the roadmap", notes: null,
        kind: "action" as const, dueKind: "none" as const, dueValue: null, timeZone: null,
        repeatIntervalDays: null, status: "open" as const, completionSource: null, evidenceText: null,
        waitAfter: null, createdAt: "2026-09-19T11:00:00Z", updatedAt: "2026-09-19T11:00:00Z", completedAt: null,
      },
    ];
    const listTasks = vi.spyOn(mailClient, "listTasks").mockResolvedValue(tasks);
    let taskStore: ThreadTask[] = [...tasks];
    listTasks.mockImplementation(async () => taskStore);
    const setStatus = vi.spyOn(mailClient, "setTaskStatus").mockImplementation(async (id) => {
      const updated = { ...taskStore.find((task) => task.id === id)!, status: "completed" as const, completionSource: "user" as const };
      taskStore = taskStore.map((task) => task.id === id ? updated : task);
      return updated;
    });
    const updateTask = vi.spyOn(mailClient, "updateTask").mockImplementation(async (request) => {
      const updated = { ...taskStore.find((task) => task.id === request.id)!, ...request };
      taskStore = taskStore.map((task) => task.id === request.id ? updated : task);
      return updated;
    });

    try {
      const { container } = render(<App />);
      await findOpenConversation("Welcome to ThreeStrands");

      fireEvent.keyDown(window, { key: "3" });
      const workspace = await screen.findByRole("region", { name: "Tasks" });
      expect(container.querySelector("main")).toHaveClass("tasks-open");
      await waitFor(() => expect(workspace.querySelector("#task-task-welcome")).toHaveAttribute("aria-current", "true"));

      expect(screen.queryByRole("complementary", { name: "Schedule" })).not.toBeInTheDocument();

      fireEvent.keyDown(window, { key: "ArrowDown" });
      await waitFor(() => expect(workspace.querySelector("#task-task-roadmap")).toHaveAttribute("aria-current", "true"));

      fireEvent.keyDown(window, { key: "e" });
      await waitFor(() => expect(setStatus).toHaveBeenCalledWith("task-roadmap", "completed"));

      // The board keeps finished work in its Done column instead of a Completed view.
      fireEvent.click(await within(within(workspace).getByRole("region", { name: "Done" })).findByText("Review the roadmap", { selector: "strong" }));
      await waitFor(() => expect(workspace.querySelector("#task-task-roadmap")).toHaveAttribute("aria-current", "true"));
      // Close the dialog the click opened; Enter reopens it from the keyboard.
      fireEvent.keyDown(window, { key: "Escape" });
      await waitFor(() => expect(screen.queryByRole("dialog", { name: "Task Details" })).not.toBeInTheDocument());
      fireEvent.keyDown(document.body, { key: "Enter" });
      const details = within(await screen.findByRole("complementary", { name: "Task context" }));
      const titleField = details.getByRole("textbox", { name: "Title" });
      // App shortcuts stay out of the dialog's fields: "e" and "v" are text here.
      fireEvent.keyDown(titleField, { key: "e" });
      fireEvent.keyDown(titleField, { key: "v" });
      expect(setStatus).toHaveBeenCalledTimes(1);
      expect(screen.getByRole("button", { name: "Board", hidden: true })).toHaveAttribute("aria-pressed", "true");
      // TaskDetailDialog.test.tsx owns what the form saves; Escape closes it back to the board.
      fireEvent.keyDown(titleField, { key: "Escape" });
      await waitFor(() => expect(screen.queryByRole("dialog", { name: "Task Details" })).not.toBeInTheDocument());
      expect(updateTask).not.toHaveBeenCalled();

      fireEvent.keyDown(document.body, { key: "o" });
      await findOpenConversation("Phase 1: read and triage");
      expect(screen.queryByRole("region", { name: "Tasks" })).not.toBeInTheDocument();
    } finally {
      listTasks.mockRestore();
      setStatus.mockRestore();
      updateTask.mockRestore();
    }
  });

  it("starts a note from Add Note in a task's details, titled and linked to the task, and opens it in Notes", async () => {
    const task = {
      id: "task-note-me", accountId: "demo@example.com", threadId: null, sourceMessageId: null,
      subjectSnapshot: null, title: "Draft the launch plan", notes: null,
      kind: "action" as const, dueKind: "none" as const, dueValue: null, timeZone: null,
      repeatIntervalDays: null, status: "open" as const, completionSource: null, evidenceText: null,
      waitAfter: null, createdAt: "2026-09-19T10:00:00Z", updatedAt: "2026-09-19T10:00:00Z", completedAt: null,
    };
    const listTasks = vi.spyOn(mailClient, "listTasks").mockResolvedValue([task]);
    const createNote = vi.spyOn(mailClient, "createNote");
    try {
      render(<App />);
      await findOpenConversation("Welcome to ThreeStrands");
      fireEvent.keyDown(window, { key: "3" });
      const workspace = await screen.findByRole("region", { name: "Tasks" });
      fireEvent.click(await within(workspace).findByText("Draft the launch plan", { selector: "strong" }));
      fireEvent.click(await screen.findByRole("button", { name: "Add Note" }));
      await waitFor(() => expect(createNote).toHaveBeenCalledWith(
        expect.stringContaining("Draft the launch plan"),
        expect.stringContaining(markdownEntityLink("Draft the launch plan", { version: 1, kind: "task", id: "task-note-me" })),
      ));
      expect(await screen.findByRole("region", { name: "Notes" })).toBeInTheDocument();
    } finally {
      listTasks.mockRestore();
      createNote.mockRestore();
    }
  });
});

describe("returning from a jump", () => {
  useConversationFixture();
  afterEach(clearScheduleCache);

  async function openTodayWithCalendar() {
    localStorage.removeItem("threestrands.today.view");
    clearScheduleCache();
    vi.setSystemTime(new Date(2026, 9, 26, 9));
    vi.spyOn(mailClient, "listCalendarAccounts").mockResolvedValue([
      { email: "calendar@example.com", connectedAt: "2026-10-01T00:00:00Z", status: "connected" },
    ]);
    vi.spyOn(mailClient, "listCalendarOptions").mockResolvedValue({
      calendars: [
        { id: "primary", accountId: "calendar@example.com", name: "Work", primary: true, selected: true, writable: true },
      ],
      failures: [],
    });
    vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [
      { id: "review", calendarId: "primary", accountId: "calendar@example.com", title: "Project review", allDay: false,
        start: new Date(2026, 9, 26, 10).toISOString(), end: new Date(2026, 9, 26, 11).toISOString() },
      { id: "planning", calendarId: "primary", accountId: "calendar@example.com", title: "Planning", allDay: false,
        start: new Date(2026, 9, 27, 10).toISOString(), end: new Date(2026, 9, 27, 11).toISOString() },
    ], errors: [] });
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    fireEvent.keyDown(window, { key: "0" });
    const today = await screen.findByRole("region", { name: "Today" });
    await within(today).findAllByRole("button", { name: /^Project review/ });
    return today;
  }

  it.each(["Day view", "Today's agenda"])("returns to Today with Escape after opening %s", async (entry) => {
    const today = await openTodayWithCalendar();
    const title = "Project review";
    const where = within(today).getByRole(entry === "Day view" ? "group" : "region", { name: entry });
    fireEvent.click(within(where).getByRole("button", { name: /^Project review/ }));
    expect(await screen.findByRole("region", { name: `${title} details` })).toBeInTheDocument();
    expect(screen.getByRole("region", { name: "Calendar week" })).toBeInTheDocument();

    fireEvent.keyDown(document.activeElement!, { key: "Escape" });
    expect(await screen.findByRole("region", { name: "Today" })).toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Calendar week" })).not.toBeInTheDocument();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.getByRole("region", { name: "Today" })).toBeInTheDocument();
  });

  it("keeps the day picked in Today when another workspace is opened and Today is reopened", async () => {
    await openTodayWithCalendar();
    fireEvent.keyDown(window, { key: "=" });
    expect(await within(await screen.findByRole("group", { name: "Day Planning" })).findByRole("button", { name: "Switch to Daily Note" })).toBeInTheDocument();
    expect(screen.getByText("Tuesday, October 27, 2026")).toBeInTheDocument();
    fireEvent.keyDown(window, { key: "1" });
    expect(screen.getByRole("region", { name: "Inbox" })).toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Today" })).not.toBeInTheDocument();
    fireEvent.keyDown(window, { key: "0" });
    await screen.findByRole("region", { name: "Today" });
    expect(await within(await screen.findByRole("group", { name: "Day Planning" })).findByRole("button", { name: "Switch to Daily Note" })).toBeInTheDocument();
    expect(screen.getByText("Tuesday, October 27, 2026")).toBeInTheDocument();
    expect(screen.queryByRole("region", { name: /^Done/ })).not.toBeInTheDocument();
    fireEvent.keyDown(window, { key: "-" });
    expect(screen.getByText("Monday, October 26, 2026")).toHaveClass("sr-only");
    fireEvent.keyDown(window, { key: "=" });
    expect(screen.getByText("Tuesday, October 27, 2026")).not.toHaveClass("sr-only");
    fireEvent.click(screen.getByRole("button", { name: "Today" }));
    expect(await within(await screen.findByRole("group", { name: "Day Planning" })).findByRole("button", { name: "Switch to Daily Note" })).toBeInTheDocument();
    fireEvent.keyDown(window, { key: "1" });
    fireEvent.keyDown(window, { key: "0" });
    expect(await within(await screen.findByRole("group", { name: "Day Planning" })).findByRole("button", { name: "Switch to Daily Note" })).toBeInTheDocument();
  });

  it("books a plan item from Today on a connected calendar and offers Undo in the app's notice", async () => {
    vi.spyOn(mailClient, "dailyPlan").mockImplementation(async (date) => ({ date, noteId: `daily:${date}`, revision: "r1", notToday: [], items: [{
      key: "plan-memo", kind: "newTask", reference: null, title: "Draft the memo", state: "open", marker: null, carryCount: 0,
      taskId: `note:daily:${date}:m1`, accountId: null, goal: null, contactId: null, start: 0, end: 0,
    }] }));
    const create = vi.spyOn(mailClient, "createCalendarEvent").mockImplementation(async (request) => ({
      id: "booked", accountId: request.accountId, calendarId: request.calendarId, title: request.title, allDay: false, start: request.start, end: request.end, sourceTaskId: request.sourceTaskId ?? null,
    }));
    const today = await openTodayWithCalendar();
    fireEvent.click(await within(today).findByRole("button", { name: "Schedule: Draft the memo" }));
    await waitFor(() => expect(create).toHaveBeenCalledWith(expect.objectContaining({
      accountId: "calendar@example.com", title: "Draft the memo", sourceTaskId: "note:daily:2026-10-26:m1",
    })));
    // Which slot is free is todayBooking.test.ts's; this checks the booking reaches the app's notice.
    expect(await screen.findByText(/^Booked .+ for “Draft the memo”$/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Undo" })).toBeInTheDocument();
  });

  it("dismisses a calendar dialog before Escape returns to Today", async () => {
    const today = await openTodayWithCalendar();
    fireEvent.click(within(within(today).getByRole("group", { name: "Day view" })).getByRole("button", { name: /^Project review/ }));
    const week = await screen.findByRole("region", { name: "Calendar week" });
    fireEvent.click(within(week).getByRole("button", { name: "New Event…" }));
    const dialog = await screen.findByRole("dialog", { name: "New Event" });

    fireEvent.keyDown(within(dialog).getByLabelText("Title"), { key: "Escape" });
    expect(screen.queryByRole("dialog", { name: "New Event" })).not.toBeInTheDocument();
    expect(week).toBeInTheDocument();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(await screen.findByRole("region", { name: "Today" })).toBeInTheDocument();
  });

  it.each(["Open Calendar", "switching views"])("does not return to Today after explicit navigation through %s", async (navigation) => {
    const today = await openTodayWithCalendar();
    if (navigation === "Open Calendar") {
      fireEvent.click(within(today).getByRole("button", { name: "Open Calendar" }));
    } else {
      fireEvent.click(within(within(today).getByRole("group", { name: "Day view" })).getByRole("button", { name: /^Project review/ }));
      await screen.findByRole("region", { name: "Calendar week" });
      fireEvent.keyDown(window, { key: "1" });
      await screen.findByRole("region", { name: "Inbox" });
      fireEvent.keyDown(window, { key: "2" });
    }
    const week = await screen.findByRole("region", { name: "Calendar week" });
    fireEvent.keyDown(window, { key: "Escape" });
    expect(week).toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Today" })).not.toBeInTheDocument();
  });

  async function jumpFromRecentEmails() {
    const roadmap = await mailClient.getThread("roadmap");
    vi.spyOn(mailClient, "contactTimeline").mockResolvedValue([{
      threadId: "roadmap",
      accountId: roadmap.thread.accountId,
      contactEmail: "team@example.com",
      subject: roadmap.thread.subject,
      snippet: "",
      sentAt: roadmap.thread.lastMessageAt,
      labels: [],
    }]);
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    const recent = await screen.findByRole("region", { name: "Recent emails" });
    fireEvent.click(within(recent).getByRole("button", { name: new RegExp(roadmap.thread.subject) }));
    await findOpenConversation(roadmap.thread.subject);
    return roadmap;
  }

  it("offers Back to the conversation the jump started from, by link or Escape", async () => {
    await jumpFromRecentEmails();
    const back = screen.getByRole("button", { name: /Back to Welcome to ThreeStrands/ });
    expect(back).toBeInTheDocument();

    fireEvent.keyDown(window, { key: "Escape" });
    await findOpenConversation("Welcome to ThreeStrands");
    // Back is spent once used, so Escape does nothing more.
    expect(screen.queryByRole("button", { name: /Back to/ })).not.toBeInTheDocument();
  });

  it("returns to the origin's search", async () => {
    const roadmap = await mailClient.getThread("roadmap");
    vi.spyOn(mailClient, "contactTimeline").mockResolvedValue([{
      threadId: "roadmap", accountId: roadmap.thread.accountId, contactEmail: "team@example.com",
      subject: roadmap.thread.subject, snippet: "", sentAt: roadmap.thread.lastMessageAt, labels: [],
    }]);
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    fireEvent.keyDown(window, { key: "/" });
    const search = await screen.findByRole("textbox", { name: "Search Mail" });
    fireEvent.change(search, { target: { value: "Welcome" } });
    // The search commits once typing pauses.
    await advance(SEARCH_DEBOUNCE_MS);
    const recent = await screen.findByRole("region", { name: "Recent emails" });
    fireEvent.click(within(recent).getByRole("button", { name: new RegExp(roadmap.thread.subject) }));
    await findOpenConversation(roadmap.thread.subject);
    // The jump clears the search; Back brings it back.
    expect(screen.queryByRole("textbox", { name: "Search Mail" })).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: /Back to Welcome to ThreeStrands/ }));
    await findOpenConversation("Welcome to ThreeStrands");
    expect(await screen.findByRole("textbox", { name: "Search Mail" })).toHaveValue("Welcome");
  });

  it("forgets the jump once the user picks another conversation", async () => {
    await jumpFromRecentEmails();
    fireEvent.keyDown(window, { key: "j" });
    await waitFor(() => expect(screen.queryByRole("button", { name: /Back to/ })).not.toBeInTheDocument());
  });
});

describe("getting started checklist", () => {
  useConversationFixture();
  beforeEach(() => localStorage.removeItem("threestrands.gettingStarted"));
  afterEach(() => localStorage.removeItem("threestrands.gettingStarted"));

  it("renders inline in the context panel and checks off the connected account, palette, and archive live", async () => {
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    const panel = await screen.findByRole("region", { name: "Getting Started" });
    expect(within(panel).getByText("1 of 3")).toBeInTheDocument();
    expect(within(panel).getByRole("listitem", { name: "Connect a mail account, done" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /^Getting Started, / })).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Command Palette (Ctrl+K)" }));
    await screen.findByRole("textbox", { name: "Filter Commands" });
    fireEvent.keyDown(window, { key: "Escape" });
    expect(await within(panel).findByText("2 of 3")).toBeInTheDocument();
    expect(within(panel).getByRole("listitem", { name: "Open the command palette, done" })).toBeInTheDocument();

    await archiveSelected();
    const updatedPanel = await screen.findByRole("region", { name: "Getting Started" });
    expect(await within(updatedPanel).findByRole("heading", { name: "You’re All Set" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /^Getting Started, / })).toBeNull();
  });

  it("collapses to the left rail, hides on request, and reopens from the command palette", async () => {
    render(<App />);
    const panel = await screen.findByRole("region", { name: "Getting Started" });
    fireEvent.click(within(panel).getByRole("button", { name: "Getting Started" }));
    await waitFor(() => expect(screen.queryByRole("region", { name: "Getting Started" })).toBeNull());

    const railButton = await screen.findByRole("button", { name: "Getting Started, 2 Steps Left" });
    fireEvent.click(railButton);
    const reopened = await screen.findByRole("region", { name: "Getting Started" });

    fireEvent.click(within(reopened).getByRole("button", { name: "Show Shortcuts" }));
    expect(await screen.findByRole("dialog", { name: "Keyboard Shortcuts" })).toBeInTheDocument();
    fireEvent.keyDown(window, { key: "Escape" });

    fireEvent.click(within(reopened).getByRole("button", { name: "Hide Getting Started" }));
    await waitFor(() => {
      expect(screen.queryByRole("region", { name: "Getting Started" })).toBeNull();
      expect(screen.queryByRole("button", { name: /^Getting Started, / })).toBeNull();
    });

    fireEvent.click(screen.getByRole("button", { name: "Command Palette (Ctrl+K)" }));
    fireEvent.change(await screen.findByRole("textbox", { name: "Filter Commands" }), { target: { value: "Getting Started" } });
    fireEvent.click(screen.getByRole("button", { name: /Getting Started/ }));
    expect(await screen.findByRole("region", { name: "Getting Started" })).toBeInTheDocument();
  });

  it("shows the welcome canvas with zero accounts and lets users explore sample mode", async () => {
    vi.spyOn(mailClient, "listAccounts").mockResolvedValue([]);
    render(<App />);

    expect(await screen.findByRole("heading", { name: "Welcome to ThreeStrands" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Work Gmail/ })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Import Settings" })).toBeInTheDocument();
    expect(screen.queryByRole("listbox", { name: "Inbox" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Set Up AI" })).toBeNull();

    const trySample = screen.getByRole("button", { name: "Try Sample Inbox" });
    expect(trySample.closest("[data-shortcut-scope]")).toHaveAttribute("data-shortcut-scope", "modal");
    expect(fireEvent.keyDown(window, { key: "c" })).toBe(true);
    expect(fireEvent.keyDown(trySample, { key: "?" })).toBe(true);
    expect(screen.queryByRole("dialog", { name: "Keyboard Shortcuts" })).toBeNull();

    fireEvent.click(trySample);
    const sampleList = await screen.findByRole("listbox", { name: "Inbox" });
    expect(within(sampleList).getAllByRole("option")).toHaveLength(3);
    const panel = await screen.findByRole("region", { name: "Getting Started" });
    expect(within(panel).getByText("0 of 3")).toHaveClass("context-count");
    const checklistToggle = within(panel).getByRole("button", { name: "Getting Started" });
    fireEvent.click(checklistToggle);
    expect(checklistToggle).toHaveAttribute("aria-expanded", "false");
    expect(within(panel).queryByRole("progressbar")).not.toBeInTheDocument();
    fireEvent.click(checklistToggle);
    expect(checklistToggle).toHaveAttribute("aria-expanded", "true");

    fireEvent.keyDown(window, { key: "j" });
    expect(screen.getByRole("heading", { name: "Try keyboard triage" })).toBeInTheDocument();
    fireEvent.keyDown(window, { key: "ArrowUp" });
    expect(screen.getByRole("heading", { name: "Welcome to ThreeStrands" })).toBeInTheDocument();

    fireEvent.keyDown(window, { key: "s" });
    expect(screen.getByRole("button", { name: "Unstar (s)" })).toBeInTheDocument();
    fireEvent.keyDown(window, { key: "u" });
    expect(screen.getByRole("button", { name: "Mark Unread (u)" })).toBeInTheDocument();

    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    const filter = await screen.findByRole("textbox", { name: "Filter Commands" });
    fireEvent.keyDown(filter, { key: "e" });
    expect(within(sampleList).getAllByRole("option", { hidden: true })).toHaveLength(3);
    fireEvent.keyDown(window, { key: "Escape" });
    await waitFor(() => expect(filter).not.toBeInTheDocument());

    fireEvent.keyDown(window, { key: "e" });
    expect(await within(panel).findByText("2 of 3")).toBeInTheDocument();
    expect(within(panel).getByRole("listitem", { name: "Archive a conversation, done" })).toBeInTheDocument();
    expect(within(sampleList).getAllByRole("option")).toHaveLength(2);
    fireEvent.keyDown(window, { key: "E", shiftKey: true });
    expect(within(sampleList).getAllByRole("option")).toHaveLength(3);
    expect(screen.getByRole("heading", { name: "Welcome to ThreeStrands" })).toBeInTheDocument();
  });

  it("lands a calendar-only user in Today instead of the welcome screen", async () => {
    localStorage.removeItem("threestrands.workspace.launch");
    localStorage.setItem("threestrands.workspace.last", "mail");
    vi.spyOn(mailClient, "listAccounts").mockResolvedValue([]);
    mockConnectedCalendar();
    render(<App />);

    expect(await screen.findByRole("region", { name: "Today" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Today (0)" })).toHaveClass("active");
    expect(screen.queryByRole("region", { name: "Connect Your First Account" })).not.toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Connect Your First Account" })).not.toBeInTheDocument();
  });
});

describe("calendar-only shell", () => {
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  async function renderCalendarOnly() {
    localStorage.clear();
    vi.spyOn(mailClient, "listAccounts").mockResolvedValue([]);
    vi.spyOn(mailClient, "listThreadsPage").mockResolvedValue({ threads: [], hasMore: false });
    mockConnectedCalendar();
    render(<App />);
    expect(await screen.findByRole("region", { name: "Today" })).toBeInTheDocument();
  }

  async function expectWriteEmailRedirect() {
    expect(await screen.findByText("Connect a mail account to write email.")).toBeInTheDocument();
    expect(await screen.findByRole("region", { name: "Mail Accounts" })).toBeInTheDocument();
    expect(screen.queryByRole("dialog", { name: "New Message" })).not.toBeInTheDocument();
  }

  it("anchors workspaces at the top of the rail without an account divider", async () => {
    await renderCalendarOnly();
    const navbar = screen.getByRole("navigation", { name: "Mailboxes" });
    expect(navbar.querySelector(".account-rail")).toBeNull();
    expect(navbar.querySelector(".sidebar-accounts-separator")).toBeNull();

    const firstChild = navbar.firstElementChild;
    expect(firstChild).toHaveClass("sidebar-nav");
    expect(firstChild).toContainElement(within(navbar).getByRole("button", { name: "Today (0)" }));
    expect(firstChild).toContainElement(within(navbar).getByRole("button", { name: "Agents (7)" }));

    const spacer = firstChild?.nextElementSibling;
    expect(spacer).toHaveClass("sidebar-spacer");
    const separator = spacer?.nextElementSibling;
    expect(separator).toHaveClass("sidebar-nav-separator");
    const utilities = separator?.nextElementSibling;
    expect(utilities).toHaveClass("sidebar-utilities");
    expect(utilities).toContainElement(within(navbar).getByRole("button", { name: /^Settings \(/ }));
  });

  it("hides compose and Refresh Mail and shows connect-mail empty states in the Mail view", async () => {
    await renderCalendarOnly();
    expect(screen.queryByRole("button", { name: /New Message/ })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Refresh Mail" })).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Inbox (1)" }));
    const list = await screen.findByRole("listbox", { name: "Inbox" });
    expect(list).not.toHaveTextContent(/No conversations|No mail account is configured|Connect a mail account/);

    const reader = await screen.findByRole("region", { name: "Conversation" });
    expect(within(reader).getByText("Connect a mail account to see your mail here.")).toBeInTheDocument();

    fireEvent.click(within(reader).getByRole("button", { name: "Add Mail Account" }));
    expect(await screen.findByRole("region", { name: "Mail Accounts" })).toBeInTheDocument();
  });

  it("does not open a composer from the c shortcut", async () => {
    await renderCalendarOnly();
    fireEvent.keyDown(window, { key: "c" });
    await act(async () => { await new Promise((resolve) => setTimeout(resolve, 30)); });
    expect(screen.queryByRole("dialog", { name: "New Message" })).not.toBeInTheDocument();
  });

  it("shows Getting Started in Today and reopens it there from the sidebar badge", async () => {
    await renderCalendarOnly();
    const panel = await screen.findByRole("region", { name: "Getting Started" });
    // The connected calendar checks its core step off by fact; the palette remains.
    expect(await within(panel).findByText("1 of 2")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /^Getting Started, / })).toBeNull();

    fireEvent.click(within(panel).getByRole("button", { name: "Getting Started" }));
    const badge = await screen.findByRole("button", { name: "Getting Started, 1 Steps Left" });
    fireEvent.click(badge);

    expect(await screen.findByRole("region", { name: "Getting Started" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Today (0)" })).toHaveClass("active");
    expect(screen.getByRole("region", { name: "Today" })).toBeInTheDocument();
  });

  it("routes an OS mailto link to Mail Accounts instead of a draft", async () => {
    await renderCalendarOnly();
    act(() => { openMessageLink("mailto:ada@example.com?subject=Hello"); });
    await expectWriteEmailRedirect();
  });

  it("routes Today's Keep in Touch Write Email to Mail Accounts instead of a draft", async () => {
    vi.spyOn(mailClient, "listKeepInTouch").mockResolvedValue([contactProfile({
      id: "ada", displayName: "Ada Lovelace", addresses: ["ada@example.com"],
      keepInTouch: { intervalDays: 30, startedAt: null, snoozedUntil: null, snoozedAt: null, lastTouchAt: null },
      keepInTouchDueAt: new Date(Date.now() - 3 * 86_400_000).toISOString(),
    })]);
    await renderCalendarOnly();
    const inbox = within(await screen.findByRole("region", { name: "Planning Inbox" }));
    fireEvent.click(inbox.getByRole("tab", { name: "Contacts" }));
    fireEvent.click(await screen.findByRole("button", { name: "Actions for Ada Lovelace" }));
    fireEvent.click(screen.getByRole("menuitem", { name: "Write Email" }));
    await expectWriteEmailRedirect();
  });

  it("routes Contacts Email Group to Mail Accounts instead of a draft", async () => {
    const jane = contactProfile({ id: "contact:jane@example.com", displayName: "Jane Doe", addresses: ["jane@example.com"] });
    vi.spyOn(mailClient, "listKeepInTouch").mockResolvedValue([]);
    vi.spyOn(mailClient, "listContactProfiles").mockResolvedValue([jane]);
    vi.spyOn(mailClient, "getContactProfile").mockResolvedValue(jane);
    vi.spyOn(mailClient, "listContactGroups").mockResolvedValue([
      { id: "board", name: "Board", memberIds: [jane.id], createdAt: "2026-10-01T00:00:00Z", updatedAt: "2026-10-01T00:00:00Z" },
    ]);
    await renderCalendarOnly();
    fireEvent.click(screen.getByRole("button", { name: "Contacts (5)" }));
    fireEvent.click(await screen.findByRole("tab", { name: "Groups" }));
    fireEvent.click(await screen.findByRole("button", { name: "Email Group" }));
    await expectWriteEmailRedirect();
  });
});
