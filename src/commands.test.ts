import { openUrl } from "./openExternal";
import { cleanup, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import {
  accountCommand,
  commandMatchesFilter,
  commands,
  isEditableTarget,
  matchesShortcut,
  shortcutSteps,
  showAllAccountsCommand,
  type CommandContext,
} from "./commands";
import { formattingShortcuts } from "./richText";
import { runWorkspaceCommand, useWorkspaceCommands, workspaceCommandAvailable, type WorkspaceCommandId, type WorkspacePane } from "./workspaceCommands";

vi.mock("./openExternal", () => ({ openUrl: vi.fn(() => Promise.resolve()) }));

afterEach(cleanup);

function noopContext(): CommandContext {
  return {
    interactionScope: "read",
    focusedPane: "mail",
    mailbox: "inbox",
    selectedId: null,
    selectedArchived: false,
    selectedTrashed: false,
    selectedSpam: false,
    canUnsubscribe: false,
    canNavigateMessages: false,
    canSendAndMarkDone: false,
    composerActive: false,
    canUndoSend: false,
    canGoBack: false,
    goBack: () => {},
    compose: () => {},
    reply: () => {},
    replyAll: () => {},
    forward: () => {},
    canEditAsNew: false,
    editAsNew: () => {},
    openInbox: () => {},
    openAllMail: () => {},
    openSent: () => {},
    openTrash: () => {},
    openSplitInbox: () => {},
    splitInboxCount: 0,
    goToNextSplitTab: () => {},
    goToPreviousSplitTab: () => {},
    openDrafts: () => {},
    openOutbox: () => {},
    sendDraft: () => {},
    sendAndMarkDone: () => {},
    attachFiles: () => {},
    discardDraft: () => {},
    draftReplyWithAI: () => {},
    toggleContextPanelFocus: () => {},
    undoSend: () => {},
    selectNext: () => {},
    selectPrevious: () => {},
    calendarWeekActive: false,
    selectNextMessage: () => {},
    selectPreviousMessage: () => {},
    archiveSelected: async () => ({}),
    markNotDoneSelected: async () => ({}),
    unsubscribeSelected: () => {},
    trashSelected: async () => ({}),
    restoreSelected: async () => ({}),
    markSpamSelected: async () => ({}),
    notSpamSelected: async () => ({}),
    setLabelSelected: async () => ({}),
    toggleReadSelected: async () => ({}),
    toggleStarSelected: async () => ({}),
    toggleCheckedSelected: () => {},
    toggleOlderMessagesExpanded: () => {},
    pageMessageDown: () => {},
    pageMessageUp: () => {},
    aiSummaryAvailable: false,
    aiBriefEnabled: true,
    aiChatEnabled: true,
    aiReplyAssistEnabled: true,
    summarizeSelected: async () => ({}),
    focusSearch: () => {},
    refresh: () => {},
    openLabels: () => {},
    openPalette: () => {},
    openShortcutHelp: () => {},
    openGettingStarted: () => {},
    openSettings: () => {},
    toggleSchedule: () => {},
    openTasks: () => {},
    openMailView: () => {},
    openTasksView: () => {},
    openContactsView: () => {},
    openKeepInTouchView: () => {},
    openContactGroupsView: () => {},
    openCalendarView: () => {},
    getSuggestions: () => {},
    openThreadChat: () => {},
    newTask: () => {},
    increaseFontSize: () => {},
    decreaseFontSize: () => {},
    toggleTheme: () => {},
    canUndoAction: false,
    canUndoArchive: false,
    undoLastAction: () => {},
    showAllAccounts: () => {},
    switchAccount: () => {},
    toggleMessageFilter: () => {},
  };
}

/** Mounts mock workspace command handlers for the given pane. */
function mountWorkspaceCommands(pane: WorkspacePane, ids: WorkspaceCommandId[]) {
  const calls: string[] = [];
  const actions: Partial<Record<WorkspaceCommandId, () => void>> = {};
  for (const id of ids) actions[id] = () => calls.push(id);
  const hook = renderHook(() => useWorkspaceCommands(pane, actions));
  return { calls, unmount: hook.unmount };
}

describe("command registry", () => {
  it("names every command in title style, as DESIGN.md requires for menu items", () => {
    const minor = new Set(["a", "an", "and", "as", "at", "but", "by", "for", "in", "of", "on", "or", "the", "to"]);
    const offenders = commands.map((command) => command.title).filter((title) => {
      const words = title.split(/\s+/).filter((word) => /^[A-Za-z]/.test(word));
      return words.some((word, index) => {
        const edge = index === 0 || index === words.length - 1;
        if (!edge && minor.has(word)) return false;
        return word.split("-").some((part) => /^[a-z]/.test(part));
      });
    });
    expect(offenders).toEqual([]);
  });

  it("keeps calendar and contact-group creation findable under the names their workspaces use", () => {
    const event = commands.find((command) => command.id === "calendar.new")!;
    const group = commands.find((command) => command.id === "contacts.newGroup")!;
    expect(event.title).toBe("New Event");
    expect(commandMatchesFilter(event, "calendar event")).toBe(true);
    expect(group.title).toBe("New Group");
  });

  it("uses Superhuman's h for Remind Me and b for creating a calendar event", async () => {
    const snooze = commands.find((command) => command.id === "thread.snooze")!;
    const create = commands.find((command) => command.id === "calendar.new")!;
    const snoozeSelected = vi.fn();
    const createCalendarEvent = vi.fn();
    const context = { ...noopContext(), selectedId: "thread-1", snoozeSelected, createCalendarEvent };
    expect(snooze.keys).toEqual(["h"]);
    const snoozeKey = snooze.keys[0];
    if (!snoozeKey) throw new Error("expected snooze shortcut key");
    expect(commandMatchesFilter(snooze, "remind me")).toBe(true);
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "h" }), snoozeKey)).toBe(true);
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "b" }), snoozeKey)).toBe(false);
    expect(create.keys).toEqual(["b", "Shift+n"]);
    expect(create.enabled(context)).toBe(true);
    await snooze.run(context);
    await create.run(context);
    expect(snoozeSelected).toHaveBeenCalledOnce();
    expect(createCalendarEvent).toHaveBeenCalledOnce();
    expect(snooze.enabled({ ...context, composerActive: true })).toBe(false);
    expect(create.enabled({ ...context, composerActive: true })).toBe(false);
    expect(create.enabled({ ...context, focusedPane: "calendar" })).toBe(false);
    const mounted = mountWorkspaceCommands("calendar", ["calendar.new"]);
    try {
      expect(create.enabled({ ...context, focusedPane: "calendar" })).toBe(true);
    } finally {
      mounted.unmount();
    }
  });

  it("disables New Message and Refresh Mail for a calendar-only user", () => {
    const draftNew = commands.find((command) => command.id === "draft.new")!;
    const refresh = commands.find((command) => command.id === "mail.refresh")!;
    expect(draftNew.enabled(noopContext())).toBe(true);
    expect(draftNew.enabled({ ...noopContext(), calendarOnly: true })).toBe(false);
    expect(refresh.enabled(noopContext())).toBe(true);
    expect(refresh.enabled({ ...noopContext(), calendarOnly: true })).toBe(false);
  });

  it("writes every letter shortcut the way it is typed, so labels match the key that works", () => {
    // matchesShortcut ignores letter case but rejects an unexpected Shift, so an
    // uppercase letter without "Shift+" would be labelled with a key that never fires.
    const keys = [...commands.flatMap((command) => command.keys), ...formattingShortcuts.map((shortcut) => shortcut.key)];
    const mislabelled = keys.flatMap((key) => shortcutSteps(key)).filter((step) => {
      const base = step.replace(/^Mod\+/, "");
      return !base.startsWith("Shift+") && /^[A-Z]$/.test(base);
    });
    expect(mislabelled).toEqual([]);
  });

  it("toggles the Schedule column with a plain t", () => {
    const today = commands.find((command) => command.id === "calendar.today")!;
    expect(today.keys).toEqual(["t"]);
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "t" }), today.keys[0]!)).toBe(true);
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "T", shiftKey: true }), today.keys[0]!)).toBe(false);
  });

  it("opens Go to Date with Shift+T only in the calendar pane", () => {
    const goToDate = commands.find((command) => command.id === "calendar.goToDate")!;
    expect(goToDate.title).toBe("Go to Date…");
    expect(goToDate.keys).toEqual(["Shift+t"]);
    expect(goToDate.group).toBe("Navigation");
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "T", shiftKey: true }), goToDate.keys[0]!)).toBe(true);
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "t" }), goToDate.keys[0]!)).toBe(false);
    expect(goToDate.enabled({ ...noopContext(), focusedPane: "calendar" })).toBe(false);
    const mounted = mountWorkspaceCommands("calendar", ["calendar.goToDate"]);
    try {
      expect(goToDate.enabled({ ...noopContext(), focusedPane: "calendar" })).toBe(true);
      expect(goToDate.enabled({ ...noopContext(), focusedPane: "mail" })).toBe(false);
      expect(goToDate.enabled({ ...noopContext(), focusedPane: "calendar", composerActive: true })).toBe(false);
    } finally {
      mounted.unmount();
    }
  });

  it("toggles the side panel with a plain backslash in the views that have one", () => {
    const toggle = commands.find((command) => command.id === "sidePanel.toggle")!;
    expect(toggle.keys).toEqual(["\\"]);
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "\\" }), toggle.keys[0]!)).toBe(true);
    for (const pane of ["mail", "contacts", "notes", "files", "tasks", "calendar"] as const) {
      expect(toggle.enabled({ ...noopContext(), focusedPane: pane })).toBe(false);
      const mounted = mountWorkspaceCommands(pane, ["sidePanel.toggle"]);
      try {
        expect(toggle.enabled({ ...noopContext(), focusedPane: pane })).toBe(true);
        expect(toggle.enabled({ ...noopContext(), focusedPane: pane, composerActive: true })).toBe(false);
      } finally {
        mounted.unmount();
      }
    }
    for (const pane of ["today", "agents"] as const) {
      const mounted = mountWorkspaceCommands(pane, ["sidePanel.toggle"]);
      try {
        expect(toggle.enabled({ ...noopContext(), focusedPane: pane })).toBe(false);
      } finally {
        mounted.unmount();
      }
    }
  });

  it("dispatches workspace commands only to registrants in the focused pane", () => {
    const notesHandler = vi.fn();
    const filesHandler = vi.fn();
    const notesHook = renderHook(() => useWorkspaceCommands("notes", { "sidePanel.toggle": notesHandler }));
    const filesHook = renderHook(() => useWorkspaceCommands("files", { "sidePanel.toggle": filesHandler }));
    try {
      expect(workspaceCommandAvailable("sidePanel.toggle", "notes")).toBe(true);
      expect(workspaceCommandAvailable("sidePanel.toggle", "files")).toBe(true);
      expect(workspaceCommandAvailable("sidePanel.toggle", "calendar")).toBe(false);
      runWorkspaceCommand("sidePanel.toggle", "notes");
      expect(notesHandler).toHaveBeenCalledOnce();
      expect(filesHandler).not.toHaveBeenCalled();
    } finally {
      notesHook.unmount();
      filesHook.unmount();
    }
  });

  it("toggles the calendar from a draft with Command or Control + Shift + T", async () => {
    const calendar = commands.find((command) => command.id === "draft.calendar")!;
    const toggleSchedule = vi.fn();
    expect(calendar.keys).toEqual(["Mod+Shift+t"]);
    expect(calendar.enabled(noopContext())).toBe(false);
    const composing = { ...noopContext(), composerActive: true, toggleSchedule };
    expect(calendar.enabled(composing)).toBe(true);
    await calendar.run(composing);
    expect(toggleSchedule).toHaveBeenCalledOnce();
    const calendarKey = calendar.keys[0];
    if (!calendarKey) throw new Error("expected calendar shortcut key");
    for (const modifier of [{ metaKey: true }, { ctrlKey: true }]) {
      expect(matchesShortcut(new KeyboardEvent("keydown", { key: "T", shiftKey: true, ...modifier }), calendarKey)).toBe(true);
      expect(matchesShortcut(new KeyboardEvent("keydown", { key: "t", ...modifier }), calendarKey)).toBe(false);
    }
  });

  it("returns to a parked draft with g then c only when one is parked and nothing is being composed", async () => {
    const resume = commands.find((command) => command.id === "draft.resume")!;
    const resumeParkedDraft = vi.fn();
    expect(resume.keys).toEqual(["g then c"]);
    expect(resume.enabled(noopContext())).toBe(false);
    expect(resume.enabled({ ...noopContext(), resumeParkedDraft, composerActive: true })).toBe(false);
    const parked = { ...noopContext(), resumeParkedDraft };
    expect(resume.enabled(parked)).toBe(true);
    await resume.run(parked);
    expect(resumeParkedDraft).toHaveBeenCalledOnce();
  });

  it("opens Send later with Command or Control + Shift + L only while composing", () => {
    const schedule = commands.find((command) => command.id === "draft.schedule")!;
    const scheduleDraft = vi.fn();
    const context = { ...noopContext(), composerActive: true, scheduleDraft };
    expect(schedule.keys).toEqual(["Mod+Shift+L"]);
    expect(schedule.enabled(noopContext())).toBe(false);
    expect(schedule.enabled(context)).toBe(true);
    const scheduleKey = schedule.keys[0];
    if (!scheduleKey) throw new Error("expected schedule shortcut key");
    for (const modifier of [{ metaKey: true }, { ctrlKey: true }]) {
      expect(matchesShortcut(new KeyboardEvent("keydown", { key: "L", shiftKey: true, ...modifier }), scheduleKey)).toBe(true);
      expect(matchesShortcut(new KeyboardEvent("keydown", { key: "l", ...modifier }), scheduleKey)).toBe(false);
    }
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "L", shiftKey: true }), scheduleKey)).toBe(false);
    void schedule.run(context);
    expect(scheduleDraft).toHaveBeenCalledOnce();
  });

  it("keeps diagnostics in Settings instead of exposing a standalone command", () => {
    expect(commands.find((command) => command.id === "diagnostics.open")).toBeUndefined();
  });

  it("adds to a note with a plain w while reading mail, and no other command owns w", () => {
    const add = commands.find((command) => command.id === "notes.add")!;
    expect(add.title).toBe("Add to Note…");
    expect(add.keys).toEqual(["w"]);
    expect(commands.filter((command) => command.keys.some((key) => key.toLowerCase() === "w")).map((command) => command.id)).toEqual(["notes.add"]);
    expect(commands.find((command) => command.id === "notes.capture")).toBeUndefined();
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "w" }), "w")).toBe(true);
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "w", metaKey: true }), "w")).toBe(false);
    const addToNote = vi.fn();
    const reading = { ...noopContext(), selectedId: "thread-1", addToNote };
    expect(add.enabled(reading)).toBe(true);
    expect(add.enabled({ ...reading, composerActive: true })).toBe(false);
    expect(add.enabled({ ...reading, selectedId: null })).toBe(false);
    expect(add.enabled({ ...reading, addToNote: undefined })).toBe(false);
    for (const focusedPane of ["tasks", "notes", "contacts", "files", "calendar", "agents", "today"] as const) expect(add.enabled({ ...reading, focusedPane })).toBe(false);
    for (const mailbox of ["drafts", "outbox"] as const) expect(add.enabled({ ...reading, mailbox })).toBe(false);
    void add.run(reading);
    expect(addToNote).toHaveBeenCalledOnce();
  });

  it("offers the recording commands only where recording is on, and only for the state they act on", () => {
    const byId = (id: string) => commands.find((item) => item.id === id)!;
    const recording = (state: "idle" | "recording" | "paused", enabled = true) => ({ enabled, state, start: vi.fn(), stop: vi.fn(), pause: vi.fn(), resume: vi.fn(), reviewLast: vi.fn() });
    const available = (id: string, context: Partial<CommandContext>) => byId(id).enabled({ ...noopContext(), ...context });
    // Unsupported device: no recording controller at all.
    for (const id of ["recording.start", "recording.stop", "recording.pause", "recording.resume", "recording.reviewLast"]) expect(available(id, {})).toBe(false);
    // Supported but switched off in Settings: nothing to start.
    expect(available("recording.start", { recording: recording("idle", false) })).toBe(false);
    expect(available("recording.reviewLast", { recording: recording("idle", false) })).toBe(true);
    expect(available("recording.reviewLast", { recording: recording("idle", false), composerActive: true })).toBe(false);
    expect(available("recording.start", { recording: recording("idle") })).toBe(true);
    expect(available("recording.start", { recording: recording("recording") })).toBe(false);
    expect(available("recording.stop", { recording: recording("idle") })).toBe(false);
    expect(available("recording.stop", { recording: recording("recording") })).toBe(true);
    expect(available("recording.stop", { recording: recording("paused") })).toBe(true);
    expect(available("recording.pause", { recording: recording("recording") })).toBe(true);
    expect(available("recording.pause", { recording: recording("paused") })).toBe(false);
    expect(available("recording.resume", { recording: recording("paused") })).toBe(true);
    expect(available("recording.resume", { recording: recording("recording") })).toBe(false);
    expect(available("recording.start", { recording: recording("idle"), composerActive: true })).toBe(false);
  });

  it("runs each recording command on the recorder and gives none a key", async () => {
    const controller = { enabled: true, state: "idle" as const, start: vi.fn(), stop: vi.fn(), pause: vi.fn(), resume: vi.fn(), reviewLast: vi.fn() };
    const context = { ...noopContext(), recording: controller };
    for (const [id, action] of [["recording.start", "start"], ["recording.stop", "stop"], ["recording.pause", "pause"], ["recording.resume", "resume"], ["recording.reviewLast", "reviewLast"]] as const) {
      const command = commands.find((item) => item.id === id)!;
      expect(command.keys).toEqual([]);
      await command.run(context);
      expect(controller[action]).toHaveBeenCalledOnce();
    }
    expect(commands.filter((item) => item.id.startsWith("recording.")).map((item) => item.title)).toEqual(["Start Recording", "Stop Recording", "Pause Recording", "Resume Recording", "Review Last Recording"]);
  });

  it("keeps shortcut collisions limited to commands in mutually exclusive focused panes", () => {
    const owners = new Map<string, string[]>();
    for (const command of commands) {
      for (const key of command.keys) {
        const normalized = key.toLowerCase();
        owners.set(normalized, [...(owners.get(normalized) ?? []), command.id]);
      }
    }
    expect(Object.fromEntries([...owners].filter(([, ids]) => ids.length > 1))).toEqual({
      "-": ["calendar.previousWeek", "calendarSidebar.previousDay", "today.previousDay", "notes.previousDay"],
      "=": ["calendar.nextWeek", "calendarSidebar.nextDay", "today.nextDay", "notes.nextDay"],
      j: ["contacts.next", "today.nextItem", "notes.next", "thread.next", "tasks.next"],
      // Meeting preparation moves between meetings only on Today, while preparing.
      arrowdown: ["contacts.next", "today.nextItem", "notes.next", "meetings.next", "thread.next", "tasks.next"],
      k: ["contacts.previous", "today.previousItem", "notes.previous", "thread.previous", "tasks.previous"],
      arrowup: ["contacts.previous", "today.previousItem", "notes.previous", "meetings.previous", "thread.previous", "tasks.previous"],
      e: ["today.completeSelected", "tasks.completeSelected", "thread.archive"],
      "shift+e": ["tasks.reopenSelected", "thread.unarchive"],
      o: ["today.openSource", "files.open", "tasks.openSelected", "thread.toggleOlderMessages"],
      // Previous Message in Mail; Prepare for Meeting on Today and in Calendar.
      p: ["message.previous", "meetings.prepare"],
      s: ["today.scheduleSelected", "notes.star", "files.star", "thread.star"],
      a: ["today.addToPlan", "draft.replyAll"],
      "shift+n": ["calendar.new", "contacts.new", "notes.new"],
      "shift+g": ["contacts.newGroup", "tasks.linkGoal"],
      "mod+enter": ["contacts.save", "draft.send"],
      enter: ["today.write", "today.openSelected", "notes.write", "tasks.openDetails"],
      space: ["notes.pageDown", "thread.pageDown"],
      "shift+space": ["notes.pageUp", "thread.pageUp"],
      "#": ["today.removeOrDismiss", "notes.trash", "draft.discard", "thread.trash"],
      // Mark Spam, or Not Spam when the target conversations are already in Spam.
      "!": ["thread.spam", "thread.notSpam"],
      arrowright: ["today.nextInboxTab", "tasks.nextColumn", "message.next"],
      "]": ["today.nextInboxTab", "tasks.moveForward"],
      arrowleft: ["today.previousInboxTab", "tasks.previousColumn", "message.previous"],
      "[": ["today.previousInboxTab", "tasks.moveBack"],
      "mod+j": ["draft.replyAssist", "chat.open"],
      tab: ["calendar.nextWeek", "today.nextView", "notes.nextView", "mailbox.nextSplit", "tasks.nextView", "contacts.nextView"],
      "shift+tab": ["calendar.previousWeek", "today.previousView", "notes.previousView", "mailbox.previousSplit", "contacts.previousView", "tasks.previousView"],
      // Close Search stands aside while Back is available; closing meeting
      // preparation comes first while it is open.
      escape: ["today.clearSelection", "meetings.closePrepare", "navigation.back", "search.close"],
    });

    // Task selection state no longer lives in the context: conditional task
    // commands are off here because no Tasks workspace is mounted, and the
    // mounted-workspace registration rules are covered in TaskSidebar tests.
    for (const focusedPane of ["mail", "tasks", "notes", "contacts", "files", "calendar", "agents", "today"] as const) {
      for (const selectedArchived of [false, true]) {
        for (const mailbox of ["inbox", "drafts"] as const) {
          for (const composerActive of [false, true]) {
            for (const canNavigateMessages of [false, true]) {
              const context = { ...noopContext(), focusedPane, selectedId: "thread-1", selectedArchived, mailbox, composerActive, canNavigateMessages };
              for (const ids of [...owners.values()].filter((candidateIds) => candidateIds.length > 1)) {
                expect(ids.filter((id) => commands.find((command) => command.id === id)?.enabled(context)).length).toBeLessThanOrEqual(1);
              }
            }
          }
        }
      }
    }
  });

  it("goes back with Escape only after a jump and never while composing", () => {
    const back = commands.find((command) => command.id === "navigation.back")!;
    expect(back.keys).toEqual(["Escape"]);
    expect(back.group).toBe("Navigation");
    expect(back.enabled(noopContext())).toBe(false);
    expect(back.enabled({ ...noopContext(), canGoBack: true })).toBe(true);
    expect(back.enabled({ ...noopContext(), canGoBack: true, composerActive: true })).toBe(false);
  });

  it("closes search with Escape from a result, after Back and never while composing", async () => {
    const close = commands.find((command) => command.id === "search.close")!;
    const closeSearch = vi.fn();
    const searching = { ...noopContext(), searchOpen: true, closeSearch };
    expect(close.keys).toEqual(["Escape"]);
    expect(close.enabled(noopContext())).toBe(false);
    expect(close.enabled(searching)).toBe(true);
    expect(close.enabled({ ...searching, composerActive: true })).toBe(false);
    expect(close.enabled({ ...searching, focusedPane: "tasks" })).toBe(false);
    // A jump out of the results goes back to them first.
    expect(close.enabled({ ...searching, canGoBack: true })).toBe(false);
    const escape = new KeyboardEvent("keydown", { key: "Escape" });
    expect(commands.find((command) => command.enabled(searching) && command.keys.some((key) => matchesShortcut(escape, key)))?.id).toBe("search.close");
    await close.run(searching);
    expect(closeSearch).toHaveBeenCalledOnce();
  });

  it("routes task navigation only while the Tasks pane is focused", () => {
    const taskContext = { ...noopContext(), focusedPane: "tasks" as const };
    expect(commands.find((command) => command.id === "tasks.next")?.enabled(taskContext)).toBe(false);
    expect(commands.find((command) => command.id === "tasks.focusGoals")?.enabled(taskContext)).toBe(false);
    const mounted = mountWorkspaceCommands("tasks", ["tasks.next", "tasks.focusGoals"]);
    try {
      expect(commands.find((command) => command.id === "tasks.next")?.enabled(taskContext)).toBe(true);
      expect(commands.find((command) => command.id === "thread.next")?.enabled(taskContext)).toBe(false);
      expect(commands.find((command) => command.id === "tasks.openDetails")?.keys).toEqual(["Enter"]);
      expect(commands.find((command) => command.id === "tasks.focusGoals")?.keys).toEqual(["g then g"]);
      expect(commands.find((command) => command.id === "tasks.focusGoals")?.enabled(taskContext)).toBe(true);
      expect(commands.find((command) => command.id === "tasks.focusGoals")?.enabled(noopContext())).toBe(false);
    } finally {
      mounted.unmount();
    }
    expect(commands.find((command) => command.id === "tasks.linkGoal")?.keys).toEqual(["Shift+g"]);
    // Conditional task commands stay off until the mounted Tasks workspace
    // registers them for the selected task (covered in TaskSidebar tests).
    expect(commands.find((command) => command.id === "tasks.linkGoal")?.enabled(taskContext)).toBe(false);
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "G", shiftKey: true }), "Shift+g")).toBe(true);
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "G", shiftKey: true }), "g")).toBe(false);
    expect(commands.find((command) => command.id === "tasks.completeSelected")?.keys).toEqual(["e"]);
    expect(commands.find((command) => command.id === "tasks.reopenSelected")?.keys).toEqual(["Shift+e"]);
    expect(commands.find((command) => command.id === "tasks.reopenSelected")?.enabled(taskContext)).toBe(false);
  });

  it("moves the selected task between board columns and only navigates columns on the board", async () => {
    const taskContext = { ...noopContext(), focusedPane: "tasks" as const };
    expect(commands.find((command) => command.id === "tasks.moveForward")?.keys).toEqual(["]", "Shift+ArrowRight"]);
    expect(commands.find((command) => command.id === "tasks.moveBack")?.keys).toEqual(["[", "Shift+ArrowLeft"]);
    // No Tasks workspace is mounted here, so the selection-dependent
    // commands are unregistered and stay off; their registration rules for
    // each selected-task status are covered in TaskSidebar tests.
    for (const id of ["tasks.moveForward", "tasks.moveBack", "tasks.completeSelected", "tasks.reopenSelected", "tasks.nextColumn", "tasks.previousColumn", "tasks.toggleLayout"]) {
      expect(commands.find((command) => command.id === id)?.enabled(taskContext)).toBe(false);
      expect(commands.find((command) => command.id === id)?.enabled(noopContext())).toBe(false);
    }

    const mounted = mountWorkspaceCommands("tasks", ["tasks.moveBack", "tasks.moveForward", "tasks.toggleLayout"]);
    try {
      expect(commands.find((command) => command.id === "tasks.toggleLayout")?.enabled(taskContext)).toBe(true);
      await commands.find((command) => command.id === "tasks.moveBack")?.run(taskContext);
      await commands.find((command) => command.id === "tasks.moveForward")?.run(taskContext);
    } finally {
      mounted.unmount();
    }
    expect(mounted.calls).toEqual(["tasks.moveBack", "tasks.moveForward"]);
  });

  it("moves board cards within a column with Alt+Arrow, only for a selected To Do or In Progress task", async () => {
    const up = commands.find((command) => command.id === "tasks.moveUpInColumn")!;
    const down = commands.find((command) => command.id === "tasks.moveDownInColumn")!;
    expect(up.keys).toEqual(["Alt+ArrowUp"]);
    expect(down.keys).toEqual(["Alt+ArrowDown"]);
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "ArrowUp", altKey: true }), "Alt+ArrowUp")).toBe(true);
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "ArrowUp" }), "Alt+ArrowUp")).toBe(false);
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "ArrowUp", altKey: true }), "ArrowUp")).toBe(false);
    // Registration-gated: off until the mounted board workspace registers
    // them for a selected active non-note task (see TaskSidebar tests).
    const board = { ...noopContext(), focusedPane: "tasks" as const };
    for (const command of [up, down]) {
      expect(command.enabled(board)).toBe(false);
      expect(command.enabled({ ...board, composerActive: true })).toBe(false);
      expect(command.enabled({ ...board, focusedPane: "mail" as const })).toBe(false);
    }
    const mounted = mountWorkspaceCommands("tasks", ["tasks.moveUpInColumn", "tasks.moveDownInColumn"]);
    try {
      await up.run(board);
      await down.run(board);
    } finally {
      mounted.unmount();
    }
    expect(mounted.calls).toEqual(["tasks.moveUpInColumn", "tasks.moveDownInColumn"]);
  });

  it("disables mail and task arrow-key navigation while the Contacts pane is focused", () => {
    const contactsContext = { ...noopContext(), focusedPane: "contacts" as const };
    expect(commands.find((command) => command.id === "thread.next")?.enabled(contactsContext)).toBe(false);
    expect(commands.find((command) => command.id === "thread.previous")?.enabled(contactsContext)).toBe(false);
    expect(commands.find((command) => command.id === "tasks.next")?.enabled(contactsContext)).toBe(false);
    expect(commands.find((command) => command.id === "tasks.previous")?.enabled(contactsContext)).toBe(false);
  });

  it("registers direct primary-view shortcuts in sidebar order, with 0 for Today", () => {
    const keys = ["view.today", "view.mail", "view.calendar", "view.tasks", "view.notes", "view.contacts", "view.files", "view.agents"]
      .map((id) => commands.find((command) => command.id === id)?.keys);
    expect(keys).toEqual([["0"], ["1"], ["2"], ["3"], ["4"], ["5"], ["6"], ["7"]]);
    expect(commands.filter((command) => command.keys.includes("0")).map((command) => command.id)).toEqual(["view.today"]);
  });

  it("routes the Files shortcut and disables it during composition", async () => {
    const context=noopContext(); context.openFilesView=vi.fn();
    const command=commands.find((item)=>item.id==="view.files")!;
    await command.run(context); expect(context.openFilesView).toHaveBeenCalledOnce();
    expect(command.enabled({...context,composerActive:true})).toBe(false);
  });

  it("routes the Notes shortcut and Open Today's Note, and disables them during composition", async () => {
    const openNotesView = vi.fn();
    const openTodaysNote = vi.fn();
    const context = { ...noopContext(), openNotesView, openTodaysNote };
    const view = commands.find((item) => item.id === "view.notes")!;
    const today = commands.find((item) => item.id === "notes.today")!;
    await view.run(context);
    await today.run(context);
    expect(openNotesView).toHaveBeenCalledOnce();
    expect(openTodaysNote).toHaveBeenCalledOnce();
    expect(today.keys).toEqual([]);
    expect(view.enabled({ ...context, composerActive: true })).toBe(false);
    expect(today.enabled({ ...context, composerActive: true })).toBe(false);
  });

  it.each([["notes.star", ["s"]], ["notes.copy", []], ["notes.next", ["j", "ArrowDown"]], ["notes.previous", ["k", "ArrowUp"]], ["notes.new", ["Shift+n"]], ["notes.trash", ["#"]], ["notes.link", []], ["notes.pageDown", ["Space"]], ["notes.pageUp", ["Shift+Space"]], ["notes.write", ["Enter"]]] as const)("offers %s only in Notes, outside text fields, when registered", (id, keys) => {
    const command = commands.find((item) => item.id === id)!;
    expect(command.keys).toEqual(keys);
    expect(command.allowInEditable).toBe(false);
    expect(command.enabled({ ...noopContext(), focusedPane: "notes" })).toBe(false);
    const mounted = mountWorkspaceCommands("notes", [id]);
    try {
      expect(command.enabled({ ...noopContext(), focusedPane: "notes" })).toBe(true);
      expect(command.enabled({ ...noopContext(), focusedPane: "mail" })).toBe(false);
      expect(command.enabled({ ...noopContext(), focusedPane: "notes", composerActive: true })).toBe(false);
    } finally {
      mounted.unmount();
    }
  });

  it("adds the open calendar event to its day's note only when there is one to add", async () => {
    const command = commands.find((item) => item.id === "notes.meeting")!;
    const addMeetingNote = vi.fn();
    expect(command.keys).toEqual([]);
    expect(command.enabled(noopContext())).toBe(false);
    expect(command.enabled({ ...noopContext(), addMeetingNote })).toBe(true);
    expect(command.enabled({ ...noopContext(), addMeetingNote, composerActive: true })).toBe(false);
    await command.run({ ...noopContext(), addMeetingNote });
    expect(addMeetingNote).toHaveBeenCalledOnce();
  });

  it("routes the Contacts shortcut to the address book outside the composer", async () => {
    const command = commands.find((candidate) => candidate.id === "view.contacts");
    const openContactsView = vi.fn();
    expect(command?.enabled(noopContext())).toBe(true);
    expect(command?.enabled({ ...noopContext(), composerActive: true })).toBe(false);
    await command?.run({ ...noopContext(), openContactsView });
    expect(openContactsView).toHaveBeenCalledTimes(1);
  });

  it("opens Keep in Touch from the palette without claiming a shortcut", async () => {
    const command = commands.find((candidate) => candidate.id === "view.keepInTouch");
    const openKeepInTouchView = vi.fn();
    expect(command?.keys).toEqual([]);
    expect(command?.enabled({ ...noopContext(), composerActive: true })).toBe(false);
    await command?.run({ ...noopContext(), openKeepInTouchView });
    expect(openKeepInTouchView).toHaveBeenCalledTimes(1);
  });

  it("opens Contact Groups from the palette without claiming a shortcut", async () => {
    const command = commands.find((candidate) => candidate.id === "view.contactGroups");
    const openContactGroupsView = vi.fn();
    expect(command?.keys).toEqual([]);
    expect(command?.enabled({ ...noopContext(), composerActive: true })).toBe(false);
    await command?.run({ ...noopContext(), openContactGroupsView });
    expect(openContactGroupsView).toHaveBeenCalledTimes(1);
  });

  it("matches palette filters word by word against titles and keywords", () => {
    const command = commands.find((candidate) => candidate.id === "tasks.new")!;
    expect(commandMatchesFilter(command, "")).toBe(true);
    expect(commandMatchesFilter(command, "Add Task")).toBe(true);
    expect(commandMatchesFilter(command, "  task   NEW ")).toBe(true);
    expect(commandMatchesFilter(command, "create todo")).toBe(true);
    expect(commandMatchesFilter(command, "new widget")).toBe(false);
    const untagged = commands.find((candidate) => candidate.id === "shortcuts.open")!;
    expect(untagged.keywords).toBeUndefined();
    expect(commandMatchesFilter(untagged, "keyboard shortcuts")).toBe(true);
    expect(commandMatchesFilter(untagged, "new")).toBe(false);
  });

  it("matches shortcuts case-insensitively", () => {
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "J" }), "j")).toBe(true);
  });

  it("registers message navigation on N/P and the horizontal arrows", () => {
    const next = commands.find((command) => command.id === "message.next");
    const previous = commands.find((command) => command.id === "message.previous");
    expect(next?.keys).toEqual(["n", "ArrowRight"]);
    expect(previous?.keys).toEqual(["p", "ArrowLeft"]);
    expect(next?.enabled({ ...noopContext(), canNavigateMessages: true })).toBe(true);
    expect(previous?.enabled({ ...noopContext(), canNavigateMessages: true, composerActive: true })).toBe(false);
  });

  it("does not trigger inbox shortcuts in editable controls", () => {
    expect(isEditableTarget(document.createElement("input"))).toBe(true);
    expect(isEditableTarget(document.createElement("textarea"))).toBe(true);
    expect(isEditableTarget(document.createElement("button"))).toBe(false);
  });

  it("registers Superhuman folder chords for matching destinations", () => {
    expect(commands.find((command) => command.id === "mailbox.inbox")?.keys).toEqual(["g then i"]);
    expect(commands.find((command) => command.id === "mailbox.allMail")?.keys).toEqual(["g then a"]);
    expect(commands.find((command) => command.id === "mailbox.trash")?.keys).toEqual(["g then t"]);
    expect(commands.find((command) => command.id === "drafts.open")?.keys).toEqual(["g then d"]);
    expect(commands.find((command) => command.id === "outbox.open")?.keys).toEqual(["g then o"]);
    expect(commands.find((command) => command.id === "outbox.open")?.enabled({ ...noopContext(), composerActive: true })).toBe(false);
    expect(commands.find((command) => command.id === "labels.open")?.keys).toEqual(["l"]);
  });

  it("uses d for adding a task from Mail, Tasks, or Today without leaking across workspaces", async () => {
    const openTasks = commands.find((command) => command.id === "tasks.open");
    const newTask = commands.find((command) => command.id === "tasks.new");
    expect(openTasks?.keys).toEqual(["g then k"]);
    expect(newTask?.keys).toEqual(["d"]);
    const start = vi.fn();
    await newTask?.run({ ...noopContext(), selectedId: "thread-1", newTask: start });
    expect(start).toHaveBeenCalledTimes(1);
    expect(newTask?.enabled({ ...noopContext(), focusedPane: "tasks", selectedId: null })).toBe(false);
    const tasksMounted = mountWorkspaceCommands("tasks", ["tasks.new"]);
    const todayMounted = mountWorkspaceCommands("today", ["today.addTask"]);
    try {
      expect(newTask?.enabled({ ...noopContext(), focusedPane: "tasks", selectedId: null })).toBe(true);
      expect(newTask?.enabled({ ...noopContext(), focusedPane: "today", selectedId: null })).toBe(true);
      await newTask?.run({ ...noopContext(), focusedPane: "tasks", newTask: start });
      await newTask?.run({ ...noopContext(), focusedPane: "today", newTask: start });
    } finally {
      tasksMounted.unmount();
      todayMounted.unmount();
    }
    expect(tasksMounted.calls).toEqual(["tasks.new"]);
    expect(todayMounted.calls).toEqual(["today.addTask"]);
    expect(start).toHaveBeenCalledTimes(1);
    // A background Mail selection must not leak d into non-Mail workspaces.
    for (const focusedPane of ["calendar", "notes", "contacts", "files", "agents", "today"] as const) {
      expect(newTask?.enabled({ ...noopContext(), focusedPane, selectedId: "thread-1" })).toBe(false);
    }
  });

  it("scopes Get Suggestions (Shift+A) to Mail threads so it never leaks into Today or other workspaces", () => {
    const suggestions = commands.find((command) => command.id === "actions.open")!;
    expect(suggestions.enabled({ ...noopContext(), focusedPane: "mail", mailbox: "inbox", selectedId: "thread-1" })).toBe(true);
    expect(suggestions.enabled({ ...noopContext(), focusedPane: "mail", mailbox: "drafts", selectedId: "thread-1" })).toBe(false);
    for (const focusedPane of ["today", "tasks", "notes", "contacts", "files", "calendar", "agents"] as const) {
      expect(suggestions.enabled({ ...noopContext(), focusedPane, selectedId: "thread-1" })).toBe(false);
    }
  });

  it("routes Today Planning Inbox navigation and t/b commands only in Today read mode", () => {
    const todayContext = { ...noopContext(), focusedPane: "today" as const };
    const nextTab = commands.find((command) => command.id === "today.nextInboxTab")!;
    const prevTab = commands.find((command) => command.id === "today.previousInboxTab")!;
    const nextItem = commands.find((command) => command.id === "today.nextItem")!;
    const prevItem = commands.find((command) => command.id === "today.previousItem")!;
    expect(nextTab.keys).toEqual(["ArrowRight", "]"]);
    expect(prevTab.keys).toEqual(["ArrowLeft", "["]);
    expect(nextItem.keys).toEqual(["j", "ArrowDown"]);
    expect(prevItem.keys).toEqual(["k", "ArrowUp"]);
    expect(nextItem.repeatable).toBe(true);
    expect(prevItem.repeatable).toBe(true);
    expect(nextTab.enabled(todayContext)).toBe(false);
    expect(prevTab.enabled(todayContext)).toBe(false);
    expect(nextItem.enabled(todayContext)).toBe(false);
    expect(prevItem.enabled(todayContext)).toBe(false);
    const mounted = mountWorkspaceCommands("today", ["today.nextInboxTab", "today.previousInboxTab", "today.nextItem", "today.previousItem"]);
    try {
      expect(nextTab.enabled(todayContext)).toBe(true);
      expect(prevTab.enabled(todayContext)).toBe(true);
      expect(nextItem.enabled(todayContext)).toBe(true);
      expect(prevItem.enabled(todayContext)).toBe(true);
      expect(nextItem.enabled({ ...todayContext, meetingPrepOpen: true })).toBe(false);
      expect(prevItem.enabled({ ...todayContext, meetingPrepOpen: true })).toBe(false);
      expect(nextTab.enabled(noopContext())).toBe(false);
      expect(nextItem.enabled({ ...todayContext, composerActive: true })).toBe(false);
    } finally {
      mounted.unmount();
    }
    for (const id of ["today.completeSelected", "today.scheduleSelected", "today.addToPlan", "today.removeOrDismiss"] as const) {
      expect(commands.find((command) => command.id === id)?.repeatable).toBeFalsy();
    }
  });

  it("opens thread chat with q or Mod+J in read mode while Mod+J keeps drafting in the composer", () => {
    const chat = commands.find((command) => command.id === "chat.open");
    expect(chat?.keys).toEqual(["q", "Mod+j"]);
    const reading = { ...noopContext(), selectedId: "thread-1", focusedPane: "mail" as const, mailbox: "inbox" as const };
    expect(chat?.enabled(reading)).toBe(true);
    expect(chat?.enabled({ ...reading, composerActive: true })).toBe(false);
    expect(chat?.enabled({ ...reading, selectedId: null })).toBe(false);
    expect(chat?.enabled({ ...reading, focusedPane: "tasks" })).toBe(false);
    const draftAssist = commands.find((command) => command.id === "draft.replyAssist");
    expect(draftAssist?.keys).toContain("Mod+j");
    expect(draftAssist?.enabled({ ...reading, composerActive: true })).toBe(true);
    expect(draftAssist?.enabled(reading)).toBe(false);
    expect(commands.filter((command) => command.keys.includes("q"))).toHaveLength(1);
  });

  it("binds reply to r and reply all to a, with Shift+A for Get Suggestions", () => {
    expect(commands.find((command) => command.id === "draft.reply")?.keys).toEqual(["r"]);
    expect(commands.find((command) => command.id === "draft.replyAll")?.keys).toEqual(["a"]);
    expect(commands.find((command) => command.id === "actions.open")?.keys).toContain("Shift+a");
  });

  it("sends and marks done with the shifted send shortcut", () => {
    const command = commands.find((candidate) => candidate.id === "draft.sendAndMarkDone");
    expect(command?.keys).toEqual(["Mod+Shift+Enter"]);
    expect(command?.enabled({ ...noopContext(), composerActive: true, canSendAndMarkDone: true })).toBe(true);
    expect(command?.enabled({ ...noopContext(), composerActive: true })).toBe(false);
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "Enter", metaKey: true, shiftKey: true }), "Mod+Shift+Enter")).toBe(true);
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "Enter", ctrlKey: true, shiftKey: true }), "Mod+Shift+Enter")).toBe(true);
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "Enter", metaKey: true }), "Mod+Shift+Enter")).toBe(false);
  });

  it("moves between the draft and the context panel on F6 or Mod+Shift+P while the composer is open", async () => {
    const command = commands.find((candidate) => candidate.id === "draft.contextPanel");
    expect(command?.keys).toEqual(["Mod+Shift+p", "F6"]);
    expect(command?.enabled({ ...noopContext(), composerActive: true })).toBe(true);
    expect(command?.enabled(noopContext())).toBe(false);
    const toggleContextPanelFocus = vi.fn();
    await command?.run({ ...noopContext(), composerActive: true, toggleContextPanelFocus });
    expect(toggleContextPanelFocus).toHaveBeenCalledTimes(1);
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "F6" }), "F6")).toBe(true);
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "P", metaKey: true, shiftKey: true }), "Mod+Shift+p")).toBe(true);
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "P", ctrlKey: true, shiftKey: true }), "Mod+Shift+p")).toBe(true);
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "p", metaKey: true }), "Mod+Shift+p")).toBe(false);
  });

  it("drafts a reply with AI on Mod+J while the composer is open", async () => {
    const command = commands.find((candidate) => candidate.id === "draft.replyAssist");
    expect(command?.keys).toEqual(["Mod+j"]);
    expect(command?.enabled({ ...noopContext(), composerActive: true })).toBe(true);
    expect(command?.enabled(noopContext())).toBe(false);
    const draftReplyWithAI = vi.fn();
    await command?.run({ ...noopContext(), composerActive: true, draftReplyWithAI });
    expect(draftReplyWithAI).toHaveBeenCalledTimes(1);
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "j", metaKey: true }), "Mod+j")).toBe(true);
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "j", ctrlKey: true }), "Mod+j")).toBe(true);
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "j" }), "Mod+j")).toBe(false);
  });

  it("gates triage and reply commands to thread-based mailboxes", () => {
    const context = noopContext();
    context.selectedId = "thread-1";
    context.mailbox = "drafts";
    expect(commands.find((command) => command.id === "thread.archive")?.enabled(context)).toBe(false);
    expect(commands.find((command) => command.id === "thread.trash")?.enabled(context)).toBe(false);
    expect(commands.find((command) => command.id === "draft.reply")?.enabled(context)).toBe(false);
    context.mailbox = "inbox";
    expect(commands.find((command) => command.id === "thread.archive")?.enabled(context)).toBe(true);
  });

  it("offers Edit as New on Shift+C only for a thread holding a message the account sent", () => {
    const command = commands.find((candidate) => candidate.id === "draft.editAsNew");
    expect(command?.keys).toEqual(["Shift+c"]);
    const context = { ...noopContext(), selectedId: "thread-1" };
    expect(command?.enabled(context)).toBe(false);
    context.canEditAsNew = true;
    expect(command?.enabled(context)).toBe(true);
    expect(command?.enabled({ ...context, composerActive: true })).toBe(false);
    expect(command?.enabled({ ...context, mailbox: "drafts" })).toBe(false);
    expect(command?.enabled({ ...context, selectedId: null })).toBe(false);
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "C", shiftKey: true }), "Shift+c")).toBe(true);
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "c" }), "Shift+c")).toBe(false);
    expect(commandMatchesFilter(command!, "send again")).toBe(true);
  });

  it("goes to Sent with g then s, like the other folders", () => {
    const command = commands.find((candidate) => candidate.id === "mailbox.sent");
    expect(command?.keys).toEqual(["g then s"]);
    expect(command?.enabled(noopContext())).toBe(true);
    expect(command?.enabled({ ...noopContext(), composerActive: true })).toBe(false);
    const openSent = vi.fn();
    void command?.run({ ...noopContext(), openSent });
    expect(openSent).toHaveBeenCalledTimes(1);
  });

  it("offers Edit as New in the Outbox for a delivered send without a conversation selection", () => {
    const command = commands.find((candidate) => candidate.id === "draft.editAsNew");
    const context = { ...noopContext(), mailbox: "outbox" as const, selectedId: null };
    expect(command?.enabled(context)).toBe(false);
    context.canEditAsNew = true;
    expect(command?.enabled(context)).toBe(true);
    expect(command?.enabled({ ...context, composerActive: true })).toBe(false);
    expect(command?.enabled({ ...context, focusedPane: "tasks" })).toBe(false);
  });

  it("offers AI commands only for features switched on, named as their buttons are", () => {
    const find = (id: string) => commands.find((command) => command.id === id)!;
    expect(find("thread.summarize").title).toBe("Get Brief");
    const context = noopContext();
    context.selectedId = "thread-1";
    expect(find("actions.open").enabled(context)).toBe(true);
    expect(find("chat.open").enabled(context)).toBe(true);
    context.aiBriefEnabled = false;
    context.aiChatEnabled = false;
    expect(find("actions.open").enabled(context)).toBe(false);
    expect(find("chat.open").enabled(context)).toBe(false);

    // Draft Reply With AI never runs silently: only for a reply with Draft Assist on.
    context.composerActive = true;
    expect(find("draft.replyAssist").enabled(context)).toBe(true);
    context.aiReplyAssistEnabled = false;
    expect(find("draft.replyAssist").enabled(context)).toBe(false);
  });

  it("gates AI summarize on a thread selection, thread mailbox, and AI availability", () => {
    const context = noopContext();
    expect(commands.find((command) => command.id === "thread.summarize")?.enabled(context)).toBe(false);
    context.selectedId = "thread-1";
    expect(commands.find((command) => command.id === "thread.summarize")?.enabled(context)).toBe(false);
    context.aiSummaryAvailable = true;
    expect(commands.find((command) => command.id === "thread.summarize")?.enabled(context)).toBe(true);
    context.mailbox = "drafts";
    expect(commands.find((command) => command.id === "thread.summarize")?.enabled(context)).toBe(false);
    context.mailbox = "inbox";
    context.composerActive = true;
    expect(commands.find((command) => command.id === "thread.summarize")?.enabled(context)).toBe(false);
  });

  it("discards the open draft on # only in the Drafts folder", async () => {
    const command = commands.find((candidate) => candidate.id === "draft.discard");
    expect(command?.keys).toEqual(["#"]);
    expect(command?.enabled({ ...noopContext(), mailbox: "drafts" })).toBe(false);
    expect(command?.enabled({ ...noopContext(), composerActive: true })).toBe(false);
    expect(command?.enabled({ ...noopContext(), composerActive: true, mailbox: "drafts", focusedPane: "tasks" })).toBe(false);
    expect(command?.enabled({ ...noopContext(), composerActive: true, mailbox: "drafts" })).toBe(true);
    const discardDraft = vi.fn();
    await command?.run({ ...noopContext(), composerActive: true, mailbox: "drafts", discardDraft });
    expect(discardDraft).toHaveBeenCalledTimes(1);
  });

  it("gates the trash/restore toggle on whether the selected thread is already trashed", () => {
    const context = noopContext();
    context.selectedId = "thread-1";
    expect(commands.find((command) => command.id === "thread.trash")?.enabled(context)).toBe(true);
    expect(commands.find((command) => command.id === "thread.untrash")?.enabled(context)).toBe(false);
    context.selectedTrashed = true;
    expect(commands.find((command) => command.id === "thread.trash")?.enabled(context)).toBe(false);
    expect(commands.find((command) => command.id === "thread.untrash")?.enabled(context)).toBe(true);
  });

  it("swaps Mark Spam for Not Spam on conversations in Spam, both on the same key", async () => {
    const spam = commands.find((command) => command.id === "thread.spam")!;
    const notSpam = commands.find((command) => command.id === "thread.notSpam")!;
    expect(notSpam.title).toBe("Not Spam");
    expect(notSpam.group).toBe("Triage");
    expect(notSpam.keys).toEqual(spam.keys);
    const context = noopContext();
    context.selectedId = "t1";
    expect(spam.enabled(context)).toBe(true);
    expect(notSpam.enabled(context)).toBe(false);
    context.selectedSpam = true;
    expect(spam.enabled(context)).toBe(false);
    expect(notSpam.enabled(context)).toBe(true);
    expect(notSpam.enabled({ ...context, selectedId: null })).toBe(false);
    expect(notSpam.enabled({ ...context, composerActive: true })).toBe(false);
    expect(notSpam.enabled({ ...context, mailbox: "drafts" })).toBe(false);
    // The shortcut handler runs the first enabled command bound to "!".
    const bound = commands.filter((command) => command.keys.includes("!"));
    expect(bound.filter((command) => command.enabled(context)).map((command) => command.id)).toEqual(["thread.notSpam"]);
    expect(bound.filter((command) => command.enabled({ ...context, selectedSpam: false })).map((command) => command.id)).toEqual(["thread.spam"]);
    const notSpamSelected = vi.fn(async () => ({}));
    await notSpam.run({ ...context, notSpamSelected });
    expect(notSpamSelected).toHaveBeenCalledOnce();
  });

  it("registers the conversation triage shortcuts", () => {
    expect(commands.find((command) => command.id === "thread.archive")?.keys).toEqual(["e"]);
    expect(commands.find((command) => command.id === "thread.unarchive")?.keys).toEqual(["Shift+e"]);
    expect(commands.find((command) => command.id === "thread.star")?.keys).toEqual(["s"]);
    expect(commands.find((command) => command.id === "thread.read")?.keys).toEqual(["u"]);
    expect(commands.find((command) => command.id === "thread.trash")?.keys).toEqual(["#"]);
    expect(commands.find((command) => command.id === "thread.spam")?.keys).toEqual(["!"]);
    expect(commands.find((command) => command.id === "thread.unsubscribe")?.keys).toEqual(["Mod+u"]);
  });

  it("offers Shift+E for the latest archive even without a selection, only in a mail reading context", async () => {
    const command = commands.find((candidate) => candidate.id === "thread.unarchive")!;
    const undoLastAction = vi.fn();
    const context = { ...noopContext(), canUndoArchive: true, undoLastAction };
    expect(command.enabled(context)).toBe(true);
    await command.run(context);
    expect(undoLastAction).toHaveBeenCalledOnce();
    expect(command.enabled({ ...context, canUndoArchive: false })).toBe(false);
    expect(command.enabled({ ...context, focusedPane: "tasks" })).toBe(false);
    expect(command.enabled({ ...context, focusedPane: "contacts" })).toBe(false);
    expect(command.enabled({ ...context, composerActive: true })).toBe(false);
    expect(command.enabled({ ...context, mailbox: "drafts" })).toBe(false);
    expect(command.enabled({ ...context, mailbox: "outbox" })).toBe(false);
  });

  it("preserves Shift+E for the selected archived conversation", async () => {
    const command = commands.find((candidate) => candidate.id === "thread.unarchive")!;
    const undoLastAction = vi.fn();
    const markNotDoneSelected = vi.fn(async () => ({}));
    await command.run({ ...noopContext(), selectedId: "archived-thread", selectedArchived: true, canUndoArchive: true, undoLastAction, markNotDoneSelected });
    expect(markNotDoneSelected).toHaveBeenCalledOnce();
    expect(undoLastAction).not.toHaveBeenCalled();
  });

  it("matches unsubscribe only with the desktop modifier", () => {
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "u", metaKey: true }), "Mod+u")).toBe(true);
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "u", ctrlKey: true }), "Mod+u")).toBe(true);
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "u" }), "Mod+u")).toBe(false);
  });

  it("matches the displayed hash shortcut on US and symbol-producing keyboards", () => {
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "#", shiftKey: true, code: "Digit3" }), "#")).toBe(true);
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "3", shiftKey: true, code: "Digit3" }), "#")).toBe(true);
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "3", code: "Digit3" }), "#")).toBe(false);
  });

  it("matches the spam shortcut on US and symbol-producing keyboards", () => {
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "!", shiftKey: true, code: "Digit1" }), "!")).toBe(true);
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "1", shiftKey: true, code: "Digit1" }), "!")).toBe(true);
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "1", code: "Digit1" }), "!")).toBe(false);
  });

  it("opens documentation directly from the command catalog", async () => {
    const command = commands.find((candidate) => candidate.id === "help.open")!;
    expect(command.enabled(noopContext())).toBe(true);
    expect(commandMatchesFilter(command, "Help and Documentation")).toBe(true);
    expect(commandMatchesFilter(command, "troubleshooting")).toBe(true);
    await command.run(noopContext());
    expect(openUrl).toHaveBeenCalledWith("https://www.threestrands.app/docs/index.html");
  });

  it("registers the common shortcut-help key", () => {
    expect(commands.find((command) => command.id === "shortcuts.open")?.keys).toEqual(["?"]);
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "?", shiftKey: true }), "?")).toBe(true);
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "/", shiftKey: true }), "?")).toBe(true);
  });

  it("pages the message pane with space, reserving shift+space to page up", () => {
    const pageDown = commands.find((command) => command.id === "thread.pageDown");
    const pageUp = commands.find((command) => command.id === "thread.pageUp");
    expect(pageDown?.keys).toEqual(["Space"]);
    expect(pageUp?.keys).toEqual(["Shift+Space"]);
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: " ", code: "Space" }), "Space")).toBe(true);
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: " ", code: "Space", shiftKey: true }), "Space")).toBe(false);
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: " ", code: "Space", shiftKey: true }), "Shift+Space")).toBe(true);
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: " ", code: "Space" }), "Shift+Space")).toBe(false);
  });

  it("only pages the message pane when a thread is open and the composer is closed", () => {
    const pageDown = commands.find((command) => command.id === "thread.pageDown");
    expect(pageDown?.enabled({ ...noopContext(), selectedId: null })).toBe(false);
    expect(pageDown?.enabled({ ...noopContext(), selectedId: "t1", composerActive: true })).toBe(false);
    expect(pageDown?.enabled({ ...noopContext(), selectedId: "t1" })).toBe(true);
  });

  it("registers both last-action undo shortcuts", () => {
    const undo = commands.find((command) => command.id === "action.undo");
    expect(undo?.keys).toEqual(["z", "Mod+z"]);
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "Z" }), "z")).toBe(true);
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "z", ctrlKey: true }), "Mod+z")).toBe(true);
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "z", metaKey: true }), "Mod+z")).toBe(true);
  });

  it("cycles split inbox tabs with Tab/Shift+Tab, only while viewing the Inbox or a split, with splits to cycle through", () => {
    const next = commands.find((command) => command.id === "mailbox.nextSplit");
    const previous = commands.find((command) => command.id === "mailbox.previousSplit");
    expect(next?.keys).toEqual(["Tab"]);
    expect(previous?.keys).toEqual(["Shift+Tab"]);
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "Tab" }), "Tab")).toBe(true);
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "Tab", shiftKey: true }), "Tab")).toBe(false);
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "Tab", shiftKey: true }), "Shift+Tab")).toBe(true);

    const context = { ...noopContext(), splitInboxCount: 2 };
    expect(next?.enabled(context)).toBe(true);
    expect(previous?.enabled(context)).toBe(true);
    expect(next?.enabled({ ...context, splitInboxCount: 0 })).toBe(false);
    expect(next?.enabled({ ...context, mailbox: "drafts" })).toBe(false);
    expect(next?.enabled({ ...context, mailbox: "trash" })).toBe(false);
    expect(next?.enabled({ ...context, composerActive: true })).toBe(false);
    expect(next?.enabled({ ...context, mailbox: "split" })).toBe(true);
    expect(next?.enabled({ ...context, focusedPane: "tasks" })).toBe(false);
    expect(previous?.enabled({ ...context, focusedPane: "tasks" })).toBe(false);
    // The address book leaves Tab alone, and the calendar week view uses it for week navigation.
    expect(next?.enabled({ ...context, focusedPane: "contacts" })).toBe(false);
    expect(previous?.enabled({ ...context, focusedPane: "contacts" })).toBe(false);
    expect(next?.enabled({ ...context, calendarWeekActive: true })).toBe(false);
    expect(previous?.enabled({ ...context, calendarWeekActive: true })).toBe(false);
  });

  it("cycles task views with Tab/Shift+Tab only while the Tasks pane is focused", async () => {
    const next = commands.find((command) => command.id === "tasks.nextView");
    const previous = commands.find((command) => command.id === "tasks.previousView");
    expect(next?.keys).toEqual(["Tab"]);
    expect(previous?.keys).toEqual(["Shift+Tab"]);

    const taskContext = { ...noopContext(), focusedPane: "tasks" as const, splitInboxCount: 2 };
    expect(next?.enabled(taskContext)).toBe(false);
    expect(previous?.enabled(taskContext)).toBe(false);

    const mounted = mountWorkspaceCommands("tasks", ["tasks.nextView", "tasks.previousView"]);
    try {
      expect(next?.enabled(taskContext)).toBe(true);
      expect(previous?.enabled(taskContext)).toBe(true);
      expect(next?.enabled({ ...taskContext, composerActive: true })).toBe(false);
      expect(next?.enabled({ ...taskContext, focusedPane: "mail" })).toBe(false);
      await next?.run(taskContext);
      await previous?.run(taskContext);
    } finally {
      mounted.unmount();
    }
    expect(mounted.calls).toEqual(["tasks.nextView", "tasks.previousView"]);
  });

  it("alternates contact views with Tab/Shift+Tab only while the Contacts pane is focused", async () => {
    const next = commands.find((command) => command.id === "contacts.nextView");
    const previous = commands.find((command) => command.id === "contacts.previousView");
    expect(next?.keys).toEqual(["Tab"]);
    expect(previous?.keys).toEqual(["Shift+Tab"]);

    const contactsContext = { ...noopContext(), focusedPane: "contacts" as const, splitInboxCount: 2 };
    expect(next?.enabled(contactsContext)).toBe(false);
    expect(previous?.enabled(contactsContext)).toBe(false);

    const mounted = mountWorkspaceCommands("contacts", ["contacts.nextView", "contacts.previousView"]);
    try {
      expect(next?.enabled(contactsContext)).toBe(true);
      expect(previous?.enabled(contactsContext)).toBe(true);
      expect(next?.enabled({ ...contactsContext, composerActive: true })).toBe(false);
      expect(next?.enabled({ ...contactsContext, focusedPane: "mail" })).toBe(false);
      expect(next?.enabled({ ...contactsContext, focusedPane: "tasks" })).toBe(false);
      await next?.run(contactsContext);
      await previous?.run(contactsContext);
    } finally {
      mounted.unmount();
    }
    expect(mounted.calls).toEqual(["contacts.nextView", "contacts.previousView"]);
  });

  it("splits sequential shortcuts into independently matchable steps", () => {
    const [prefix, destination] = shortcutSteps("g then d");
    if (!prefix || !destination) throw new Error("expected both shortcut steps");
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "g" }), prefix)).toBe(true);
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "d" }), destination)).toBe(true);
  });
});

it("distinguishes reply from refresh and matches the send modifier", () => {
  expect(matchesShortcut(new KeyboardEvent("keydown", { key: "r" }), "Shift+r")).toBe(false);
  expect(matchesShortcut(new KeyboardEvent("keydown", { key: "R", shiftKey: true }), "Shift+r")).toBe(true);
  expect(matchesShortcut(new KeyboardEvent("keydown", { key: "R", shiftKey: true }), "r")).toBe(false);
  expect(matchesShortcut(new KeyboardEvent("keydown", { key: "Enter", metaKey: true }), "Mod+Enter")).toBe(true);
  expect(matchesShortcut(new KeyboardEvent("keydown", { key: "Enter" }), "Mod+Enter")).toBe(false);
});

describe("account commands", () => {
  it("binds Mod+1..Mod+9 by sort order and leaves later accounts keyless", () => {
    expect(accountCommand("a@example.com", 0).keys).toEqual(["Mod+1"]);
    expect(accountCommand("b@example.com", 8).keys).toEqual(["Mod+9"]);
    expect(accountCommand("c@example.com", 9).keys).toEqual([]);
  });

  it("switches to the given account when run", async () => {
    const context = noopContext();
    context.switchAccount = vi.fn();
    await accountCommand("you@example.com", 0).run(context);
    expect(context.switchAccount).toHaveBeenCalledWith("you@example.com");
  });

  it("binds Mod+0 to show all accounts and calls showAllAccounts when run", async () => {
    const context = noopContext();
    context.showAllAccounts = vi.fn();
    const command = showAllAccountsCommand();
    expect(command.keys).toEqual(["Mod+0"]);
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "0", metaKey: true }), "Mod+0")).toBe(true);
    expect(matchesShortcut(new KeyboardEvent("keydown", { key: "0", ctrlKey: true }), "Mod+0")).toBe(true);
    await command.run(context);
    expect(context.showAllAccounts).toHaveBeenCalledTimes(1);
  });

  it("does not collide with the static command registry's shortcut keys", () => {
    const staticKeys = new Set(commands.flatMap((command) => command.keys.map((key) => key.toLowerCase())));
    const showAllKey = showAllAccountsCommand().keys[0];
    if (!showAllKey) throw new Error("expected show-all-accounts shortcut key");
    expect(staticKeys.has(showAllKey.toLowerCase())).toBe(false);
    for (let index = 0; index < 9; index++) {
      const [key] = accountCommand(`account-${index}@example.com`, index).keys;
      if (key) expect(staticKeys.has(key.toLowerCase())).toBe(false);
    }
  });
});

it("matches desktop font-size shortcuts", () => {
  expect(matchesShortcut(new KeyboardEvent("keydown", { key: "=", metaKey: true }), "Mod+=")).toBe(true);
  expect(matchesShortcut(new KeyboardEvent("keydown", { key: "=", shiftKey: true, ctrlKey: true }), "Mod+=")).toBe(true);
  expect(matchesShortcut(new KeyboardEvent("keydown", { key: "+", shiftKey: true, ctrlKey: true }), "Mod++")).toBe(true);
  expect(matchesShortcut(new KeyboardEvent("keydown", { key: "-", ctrlKey: true }), "Mod+-")).toBe(true);
  expect(matchesShortcut(new KeyboardEvent("keydown", { key: "=" }), "Mod+=")).toBe(false);
});
