import { RecordingContext } from "./recordingContext";
import { recordingController } from "./test/recordingController";
import { useShortcutHandler } from "./useShortcutHandler";
import { commandContext } from "./test/commandContext";
import { readNoteDraft } from "./noteDrafts";
import { replicatedSyncConflicts } from "./replicatedSync";
import { planItemKey } from "./dailyPlan";
import { refreshSyncedData } from "./refreshSyncedData";
import { act, cleanup, fireEvent, render, renderHook, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { clearScheduleCache } from "./calendarScheduleCache";
import { DEFAULT_AI_FEATURES, saveAiFastModel, saveAiFeatures, saveAiModel, saveAiProvider } from "./aiSettings";
import { mailClient } from "./data/client";
import type { PlanCandidate as SourceCandidate, PlanSourceKind, PlanSourcePage } from "./domain";
import type { Account, CalendarAccount, CalendarOption, ContactProfile, DailyPlan, DailyPlanItem, Note, OpenPromise, ScheduleEvent, ThreadTask, TodayMail } from "./domain";
import { HOUR_HEIGHT } from "./calendarTime";
import { ICON_SIZE } from "./iconSizes";
import type { WorkingHours } from "./todayInsights";
import postcss from "postcss";
import { nextMeeting, TodayWorkspace } from "./TodayWorkspace";
import { DAY_VIEW_LABEL_ROOM_PX } from "./TodayDayView";
import { runWorkspaceCommand } from "./workspaceCommands";
import { todayItem, todayThread } from "./test/todayMail";
import { formatClockTime } from "./agendaEvents";
import { readDayChoice, TODAY_DAY_KEY } from "./todayDayChoice";
import { writeTodayBackdrop } from "./backdropPreference";
import type { CreatedScheduleEvent, DoneNote, SentInRange } from "./domain";
import { contactProfile } from "./test/contactProfile";
import { readStylesheet } from "./test/readStylesheet";

vi.mock("./NoteEditor", () => import("./test/NoteEditorStub"));
vi.mock("./refreshSyncedData", () => ({ refreshSyncedData: vi.fn(async () => {}) }));

const openUrl = vi.hoisted(() => vi.fn());
vi.mock("./openExternal", () => ({ openUrl }));

function task(id: string, overrides: Partial<ThreadTask> = {}): ThreadTask {
  return {
    id, accountId: "you@example.com", threadId: null, sourceMessageId: null, subjectSnapshot: null,
    title: `Task ${id}`, notes: null, kind: "action", dueKind: "none", dueValue: null, timeZone: null,
    repeatIntervalDays: null, status: "open", completionSource: null, evidenceText: null, waitAfter: null,
    createdAt: "2026-09-19T10:00:00Z", updatedAt: "2026-09-19T10:00:00Z", completedAt: null, ...overrides,
  };
}

function contact(id: string, name: string | null, dueAt: string | null): ContactProfile {
  return contactProfile({
    id, displayName: name, addresses: [`${id}@example.com`],
    keepInTouch: { intervalDays: 30, startedAt: null, snoozedUntil: null, snoozedAt: null, lastTouchAt: null },
    keepInTouchDueAt: dueAt,
  });
}

function event(id: string, startOffsetMinutes: number, overrides: Partial<ScheduleEvent> = {}): ScheduleEvent {
  const start = new Date(Date.now() + startOffsetMinutes * 60_000);
  return {
    id, accountId: "cal@example.com", calendarId: "primary", title: `Event ${id}`, allDay: false,
    start: start.toISOString(), end: new Date(start.getTime() + 30 * 60_000).toISOString(), ...overrides,
  };
}

const calendars: CalendarOption[] = [{ id: "primary", accountId: "cal@example.com", name: "Work", primary: true, selected: true, writable: true }];
const daysFromNow = (days: number) => new Date(Date.now() + days * 86_400_000).toISOString();
const localDate = (days: number) => {
  const date = new Date(Date.now() + days * 86_400_000);
  return `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, "0")}-${String(date.getDate()).padStart(2, "0")}`;
};

function renderToday(overrides: Partial<Parameters<typeof TodayWorkspace>[0]> = {}) {
  const handlers = {
    onOpenThread: vi.fn(), onOpenEvent: vi.fn(), onEditTask: vi.fn(), onTasksChanged: vi.fn(), onOpenInbox: vi.fn(), onOpenCalendar: vi.fn(),
    onOpenTasks: vi.fn(), onOpenContact: vi.fn(), onOpenKeepInTouch: vi.fn(),
  };
  const page = (next: Partial<Parameters<typeof TodayWorkspace>[0]> = {}) => <TodayWorkspace accountId="you@example.com" refreshKey="" taskRefreshKey={0} calendarConnected={false} calendars={calendars} {...handlers} {...overrides} {...next} />;
  const view = render(page());
  return { ...handlers, rerenderToday: (next: Partial<Parameters<typeof TodayWorkspace>[0]>) => view.rerender(page(next)) };
}

function mockMail(threads: TodayMail[], total = threads.length) {
  return vi.spyOn(mailClient, "listTodayMail").mockResolvedValue({ threads, total });
}

const emptyPlan = (date = localDate(0)): DailyPlan => ({ date, noteId: `daily:${date}`, revision: null, items: [], notToday: [] });

function planItem(key: string, overrides: Partial<DailyPlanItem> = {}): DailyPlanItem {
  return {
    // Keyed as natively: the canonical target.
    key: planItemKey({ version: 1, kind: "task", id: key }), kind: "task", reference: { version: 1, kind: "task", id: key }, title: `Task ${key}`,
    state: "open", marker: null, carryCount: 0, taskId: key, accountId: "you@example.com", goal: null, contactId: null, start: 0, end: 0, ...overrides,
  };
}

function note(id: string, updatedAt = "v1"): Note {
  return { id, title: id, body: "", dailyDate: null, createdAt: updatedAt, updatedAt, trashed: false, trashedAt: null };
}

const calendarAccounts: CalendarAccount[] = [{ email: "cal@example.com", connectedAt: "2026-09-01T00:00:00Z", status: "connected" }];

/** Weekdays nine to five in this machine's zone, as the default availability profile has them. */
const workingHours: WorkingHours = { timeZone: Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC", workingWindows: [1, 2, 3, 4, 5].map((weekday) => ({ weekday, start: "09:00", end: "17:00" })) };

/** A source tab, or a source behind More Sources. */
const chooseSource = (name: string) => {
  const filter = ({ Suggested: "All", "Also Due": "Tasks", "You Said You Would": "Emails", "Keep in Touch": "Contacts", "Starred Mail": "Emails", Notes: "Tasks", Goals: "Tasks" } as Record<string, string>)[name] ?? name;
  fireEvent.click(inbox().getByRole("tab", { name: filter }));
};
const inbox = () => within(screen.getByRole("region", { name: "Planning Inbox" }));
async function cardAction(title: string, action: string) {
  fireEvent.click(await screen.findByRole("button", { name: `Actions for ${title}` }));
  fireEvent.click(screen.getByRole("menuitem", { name: action }));
}


// Calendar cards inside Today also carry an "Agenda" heading, so name the one in the day planning column's title.
const panelHeading = (name: string) => within(document.querySelector<HTMLElement>(".today-panel-title")!).getByRole("heading", { name });
const queryPanelHeading = (name: string) => within(document.querySelector<HTMLElement>(".today-panel-title")!).queryByRole("heading", { name });

describe("TodayWorkspace", () => {
  beforeEach(() => {
    // Mid-morning, so the evening view (which opens by itself after hours) never depends on when the suite runs.
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(new Date(2026, 10, 17, 10, 0));
    clearScheduleCache();
    vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] });
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([]);
    vi.spyOn(mailClient, "listNoteTasks").mockResolvedValue([]);
    vi.spyOn(mailClient, "listKeepInTouch").mockResolvedValue([]);
    vi.spyOn(mailClient, "listOpenPromises").mockResolvedValue([]);
    vi.spyOn(mailClient, "verifyOpenPromises").mockResolvedValue([]);
    vi.spyOn(mailClient, "listCommitmentReplies").mockResolvedValue([]);
    vi.spyOn(mailClient, "listSentBetween").mockResolvedValue([]);
    vi.spyOn(mailClient, "listNotesDoneBetween").mockResolvedValue([]);
    vi.spyOn(mailClient, "listEventsCreatedBetween").mockResolvedValue({ events: [], errors: [] });
    vi.spyOn(mailClient, "dailyPlan").mockImplementation(async (date) => emptyPlan(date));
    // The inbox reads its paged sources as soon as Today opens.
    vi.spyOn(mailClient, "planSources").mockResolvedValue({ next: null, candidates: [] });
    mockMail([]);
  });
  afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.useRealTimers(); openUrl.mockReset(); localStorage.clear(); });

  describe("daily note panel", () => {
    const planning = () => within(screen.getByRole("group", { name: "Day Planning" }));
    const choose = (name: string) => fireEvent.click(planning().getByRole("button", { name: `Switch to ${name}` }));
    const panel = (name: string) => planning().getByLabelText(name, { selector: '[role="region"]' });
    const box = () => screen.getByRole("textbox", { name: "Daily Note Text" });
    const bindShortcuts = () => {
      const context = commandContext({ focusedPane: "today" });
      renderHook(() => useShortcutHandler(context, (command) => { void command.run(context); }));
    };
    beforeEach(() => {
      vi.spyOn(mailClient, "getDailyNote").mockImplementation(async (date) => ({ ...note(`daily:${date}`), dailyDate: date, body: `Notes for ${date}` }));
      vi.spyOn(mailClient, "saveDailyNote").mockImplementation(async (date, body) => ({ saved: true, note: { ...note(`daily:${date}`, "v2"), dailyDate: date, body } }));
    });

    it("opens the shared daily note without focusing the editor or writing, and remembers the selected panel", async () => {
      renderToday();
      expect(panelHeading("Agenda")).toBeInTheDocument();
      expect(panel("Agenda")).toBeVisible();
      expect(panel("Daily Note")).not.toBeVisible();
      expect(mailClient.getDailyNote).not.toHaveBeenCalled();
      const hint = planning().getByRole("button", { name: "Switch to Daily Note" });
      expect(hint).toHaveAttribute("aria-keyshortcuts", "Tab");
      expect(hint).toHaveAttribute("data-mailbox-tab-shortcut");
      expect(hint.querySelector("kbd")).not.toBeNull();
      const dateNavigation = planning().getByRole("group", { name: "Schedule Date" }).parentElement;
      expect(dateNavigation).toContainElement(hint);
      hint.focus(); choose("Daily Note");
      await waitFor(() => expect(box()).toHaveValue(`Notes for ${localDate(0)}`));
      expect(box()).not.toHaveAttribute("readonly");
      expect(panelHeading("Daily Note")).toBeInTheDocument();
      expect(queryPanelHeading("Agenda")).not.toBeInTheDocument();
      expect(panel("Daily Note")).toBeVisible();
      expect(panel("Agenda")).not.toBeVisible();
      expect(box().closest("[data-shortcut-scope]")).toHaveAttribute("data-shortcut-scope", "compose");
      expect(dateNavigation).toContainElement(planning().getByRole("button", { name: "Switch to Agenda" }));
      expect(mailClient.saveDailyNote).not.toHaveBeenCalled();
      cleanup(); renderToday();
      expect(panelHeading("Daily Note")).toBeInTheDocument();
      await waitFor(() => expect(box()).toHaveValue(`Notes for ${localDate(0)}`));
      expect(box()).not.toHaveFocus();
      expect(mailClient.saveDailyNote).not.toHaveBeenCalled();
    });

    it("leaves the date to the page and keeps the save status in the panel heading", async () => {
      renderToday(); choose("Daily Note");
      await waitFor(() => expect(box()).not.toHaveAttribute("readonly"));
      expect(within(panel("Daily Note")).queryByRole("heading")).not.toBeInTheDocument();
      expect(within(panel("Daily Note")).getByText(/Enter or click the note to write/)).toHaveClass("sr-only");
      fireEvent.change(box(), { target: { value: "Changed" } });
      const heading = document.querySelector<HTMLElement>(".today-panel-heading .today-panel-title")!.parentElement!;
      const status = within(heading).getByText("Not saved yet");
      expect(status).toHaveAttribute("role", "status");
      choose("Agenda");
      expect(status).not.toBeVisible();
    });

    it("uses Tab to switch in read mode without focusing a control, Enter to write, and Escape to return to the panel", async () => {
      renderToday(); bindShortcuts();
      fireEvent.keyDown(document.body, { key: "Tab" });
      expect(panelHeading("Daily Note")).toBeInTheDocument();
      expect(panel("Daily Note")).toBeVisible();
      expect(planning().getByRole("button", { name: "Switch to Agenda" })).not.toHaveFocus();
      expect(document.body).toHaveFocus();
      await waitFor(() => expect(box()).not.toHaveAttribute("readonly"));
      fireEvent.keyDown(panel("Daily Note"), { key: "Enter" });
      expect(box()).toHaveFocus();
      fireEvent.change(box(), { target: { value: "Typed 0 - = j k" } });
      const shownDay = readDayChoice(localDate(0));
      for (const key of ["Tab", "0", "-", "=", "j", "k"]) expect(fireEvent.keyDown(box(), { key })).toBe(true);
      expect(readDayChoice(localDate(0))).toEqual(shownDay);
      expect(panelHeading("Daily Note")).toBeInTheDocument();
      fireEvent.keyDown(box(), { key: "Escape" });
      expect(panel("Daily Note")).toHaveFocus();
      expect(panel("Daily Note")).toHaveAttribute("data-mailbox-tab-shortcut");
      fireEvent.keyDown(panel("Daily Note"), { key: "Tab" });
      expect(panelHeading("Agenda")).toBeInTheDocument();
      expect(panel("Agenda")).toBeVisible();
      expect(screen.queryByRole("textbox", { name: "Daily Note Text" })).not.toBeInTheDocument();
      // Focus was inside the hidden note panel, so it moves to the shown agenda panel.
      expect(panel("Agenda")).toHaveFocus();
      fireEvent.keyDown(panel("Agenda"), { key: "Tab", shiftKey: true });
      expect(panelHeading("Daily Note")).toBeInTheDocument();
      expect(planning().getByRole("button", { name: "Switch to Agenda" })).not.toHaveFocus();
      const previous = screen.getByRole("button", { name: "Previous Day" });
      previous.focus();
      expect(fireEvent.keyDown(previous, { key: "Tab" })).toBe(true);
      expect(panelHeading("Daily Note")).toBeInTheDocument();
      expect(previous).toHaveFocus();
    });

    it("keeps the agenda mounted and its scroll position when switching panels", async () => {
      renderToday({ calendarConnected: true });
      await screen.findByRole("group", { name: "Day view" });
      const grid = document.querySelector<HTMLElement>(".today-time .calendar-week-scroll")!;
      grid.scrollTop = 432;
      choose("Daily Note");
      await waitFor(() => expect(box()).not.toHaveAttribute("readonly"));
      expect(grid).not.toBeVisible();
      choose("Agenda");
      expect(document.querySelector(".today-time .calendar-week-scroll")).toBe(grid);
      expect(grid.scrollTop).toBe(432);
    });

    it("keeps unsaved edits across switches and refresh failures, including a failed save", async () => {
      vi.mocked(mailClient.saveDailyNote).mockRejectedValue(new Error("Disk is full"));
      const { rerenderToday } = renderToday();
      choose("Daily Note");
      await waitFor(() => expect(box()).not.toHaveAttribute("readonly"));
      fireEvent.change(box(), { target: { value: "Keep my unfinished thoughts" } });
      choose("Agenda");
      await waitFor(() => expect(mailClient.saveDailyNote).toHaveBeenCalledWith(localDate(0), "Keep my unfinished thoughts", "v1"));
      choose("Daily Note");
      expect(box()).toHaveValue("Keep my unfinished thoughts");
      expect(await screen.findByText("Disk is full")).toBeInTheDocument();
      vi.mocked(mailClient.getDailyNote).mockRejectedValue(new Error("Offline"));
      rerenderToday({ refreshKey: "new-sync" });
      expect(box()).toHaveValue("Keep my unfinished thoughts");
      expect(readNoteDraft(`daily:${localDate(0)}`)?.body).toBe("Keep my unfinished thoughts");
    });

    it("uses the selected date in both panels, flushes when the date changes, and opens that daily note in Notes", async () => {
      const onOpenNote = vi.fn();
      renderToday({ onOpenNote }); bindShortcuts();
      const controls = screen.getByRole("group", { name: "Schedule Date" });
      choose("Daily Note");
      await waitFor(() => expect(box()).not.toHaveAttribute("readonly"));
      fireEvent.change(box(), { target: { value: "Today’s thoughts" } });
      fireEvent.keyDown(panel("Daily Note"), { key: "=" });
      await waitFor(() => expect(box()).toHaveValue(`Notes for ${localDate(1)}`));
      expect(mailClient.saveDailyNote).toHaveBeenCalledWith(localDate(0), "Today’s thoughts", "v1");
      expect(screen.getByRole("group", { name: "Schedule Date" })).toBe(controls);
      fireEvent.click(screen.getByRole("button", { name: "Open in Notes" }));
      await waitFor(() => expect(onOpenNote).toHaveBeenCalledWith(`daily:${localDate(1)}`));
      choose("Agenda");
      expect(readDayChoice(localDate(0))?.day).toBe(localDate(1));
      fireEvent.click(screen.getByRole("button", { name: "Today" }));
      choose("Daily Note");
      await waitFor(() => expect(box()).toHaveValue(`Notes for ${localDate(0)}`));
    });

    it("waits for an in-flight save before opening Notes, and refuses navigation when saving fails", async () => {
      let finish!: (saved: Awaited<ReturnType<typeof mailClient.saveDailyNote>>) => void;
      vi.mocked(mailClient.saveDailyNote).mockImplementation(() => new Promise((resolve) => { finish = resolve; }));
      const onOpenNote = vi.fn();
      renderToday({ onOpenNote });
      choose("Daily Note");
      await waitFor(() => expect(box()).not.toHaveAttribute("readonly"));
      fireEvent.change(box(), { target: { value: "Save before opening" } });
      fireEvent.click(screen.getByRole("button", { name: "Open in Notes" }));
      expect(onOpenNote).not.toHaveBeenCalled();
      choose("Agenda"); choose("Daily Note");
      expect(box()).toHaveValue("Save before opening");
      await act(async () => finish({ saved: true, note: { ...note(`daily:${localDate(0)}`, "v2"), body: "Save before opening" } }));
      await waitFor(() => expect(onOpenNote).toHaveBeenCalledWith(`daily:${localDate(0)}`));
      onOpenNote.mockClear();
      vi.mocked(mailClient.saveDailyNote).mockRejectedValue(new Error("Offline"));
      fireEvent.change(box(), { target: { value: "Unsent thoughts" } });
      fireEvent.click(screen.getByRole("button", { name: "Open in Notes" }));
      await screen.findByText(/Save or resolve this note's changes/);
      expect(onOpenNote).not.toHaveBeenCalled();
      expect(box()).toHaveValue("Unsent thoughts");
    });

    it("keeps a stale note read-only with choices that preserve local text", async () => {
      const other = { ...note(`daily:${localDate(0)}`, "v2"), body: "Changed on another device" };
      vi.mocked(mailClient.saveDailyNote).mockResolvedValue({ saved: false, note: other });
      renderToday(); choose("Daily Note");
      await waitFor(() => expect(box()).not.toHaveAttribute("readonly"));
      fireEvent.change(box(), { target: { value: "My local version" } });
      choose("Agenda"); choose("Daily Note");
      await screen.findByRole("button", { name: "Keep My Version" });
      expect(box()).toHaveAttribute("readonly");
      expect(box()).toHaveValue("My local version");
      fireEvent.click(screen.getByRole("button", { name: "Use Other Version" }));
      expect(box()).toHaveValue(other.body);
      expect(readNoteDraft(`daily:${localDate(0)}`)).toBeNull();
    });

    it("keeps notes changed on two devices read-only and offers the shared comparison", async () => {
      const sync = await import("./replicatedSync");
      vi.spyOn(sync, "replicatedSyncConflicts").mockResolvedValue([{
        entityType: "note", entityId: `daily:${localDate(0)}`, field: "body", candidates: [
          { operationId: "self:1", deviceId: "self", value: `Notes for ${localDate(0)}` },
          { operationId: "laptop:1", deviceId: "laptop", value: "The laptop version" },
        ],
      }]);
      vi.spyOn(sync, "replicatedSyncDeviceRoster").mockResolvedValue([
        { deviceId: "self", status: "active", isSelf: true, label: null },
        { deviceId: "laptop", status: "active", isSelf: false, label: "Work laptop" },
      ]);
      renderToday(); choose("Daily Note");
      const banner = await screen.findByRole("region", { name: "Note conflict" });
      expect(box()).toHaveAttribute("readonly");
      expect(mailClient.saveDailyNote).not.toHaveBeenCalled();
      await within(banner).findByText("The laptop version");
      expect(within(banner).getByRole("button", { name: "Save Other Version as a Copy" })).toBeEnabled();
    });

    it("resolves a star conflict separately from a daily note's text conflict", async () => {
      const sync = await import("./replicatedSync");
      const entityId = `daily:${localDate(0)}`;
      const star = { entityType: "note", entityId, field: "starred", candidates: [
        { operationId: "self:1", deviceId: "self", value: false },
        { operationId: "laptop:1", deviceId: "laptop", value: true },
      ] };
      const text = { entityType: "note", entityId, field: "body", candidates: [
        { operationId: "self:2", deviceId: "self", value: `Notes for ${localDate(0)}` },
        { operationId: "laptop:2", deviceId: "laptop", value: "Bring a book" },
      ] };
      vi.spyOn(sync, "replicatedSyncDeviceRoster").mockResolvedValue([]);
      const listConflicts = vi.spyOn(sync, "replicatedSyncConflicts").mockResolvedValue([star, text]);
      const resolve = vi.spyOn(sync, "replicatedSyncResolveConflict").mockImplementation(async () => {
        listConflicts.mockResolvedValue([text]);
      });

      renderToday(); choose("Daily Note");
      const banner = await screen.findByRole("region", { name: "Note star conflict" });
      fireEvent.click(within(banner).getByRole("button", { name: "Keep Starred" }));
      await waitFor(() => expect(banner).not.toBeInTheDocument());
      expect(resolve.mock.calls).toEqual([[star, star.candidates[1]]]);
      expect(screen.getByRole("region", { name: "Note conflict" })).toHaveTextContent("Bring a book");
      expect(box()).toHaveAttribute("readonly");
    });

    it("does not allow editing a note in Trash or one whose conflict check failed", async () => {
      vi.mocked(mailClient.getDailyNote).mockResolvedValue({ ...note(`daily:${localDate(0)}`), trashed: true });
      renderToday(); choose("Daily Note");
      await screen.findByText(/This daily note is in Trash/);
      expect(box()).toHaveAttribute("readonly");
      cleanup();
      vi.mocked(mailClient.getDailyNote).mockResolvedValue(note(`daily:${localDate(0)}`));
      vi.spyOn(await import("./replicatedSync"), "replicatedSyncConflicts").mockRejectedValue(new Error("Cannot check conflicts"));
      renderToday();
      await screen.findByText("Cannot check conflicts");
      expect(box()).toHaveAttribute("readonly");
      vi.mocked(replicatedSyncConflicts).mockResolvedValue([]);
      fireEvent.click(screen.getByRole("button", { name: "Try Again" }));
      await waitFor(() => expect(box()).not.toHaveAttribute("readonly"));
    });
  });

  it("keeps the gutter tint in the header's sky phase and uses light text only for dusk or night", () => {
    const header = () => document.querySelector(".today-header")!;
    const workspace = () => screen.getByRole("region", { name: "Today" });
    renderToday();
    expect(header()).not.toHaveAttribute("data-sky");
    expect(workspace()).not.toHaveAttribute("data-backdrop");
    expect(header().querySelector(".today-backdrop")).toBeNull();
    cleanup();
    localStorage.setItem("threestrands.today.backdrop", "on");
    renderToday();
    expect(header()).not.toHaveAttribute("data-sky");
    expect(workspace()).toHaveAttribute("data-backdrop", "day");
    cleanup();
    for (const [hours, phase] of [[2, "night"], [19, "dusk"], [5, "dusk"], [12, "day"]] as const) {
      vi.setSystemTime(new Date(2026, 10, 17, hours, 0));
      renderToday();
      if (phase !== "day") expect(header()).toHaveAttribute("data-sky", "dark"); else expect(header()).not.toHaveAttribute("data-sky");
      expect(workspace()).toHaveAttribute("data-backdrop", phase);
      expect(header().querySelector(".today-backdrop")).toHaveAttribute("data-phase", phase);
      cleanup();
    }
    localStorage.clear();
    vi.setSystemTime(new Date(2026, 10, 17, 2, 0));
    renderToday();
    expect(header()).not.toHaveAttribute("data-sky");
    expect(workspace()).not.toHaveAttribute("data-backdrop");
    act(() => writeTodayBackdrop(true));
    expect(workspace()).toHaveAttribute("data-backdrop", "night");
    expect(header()).toHaveAttribute("data-sky", "dark");
    act(() => writeTodayBackdrop(false));
    expect(workspace()).not.toHaveAttribute("data-backdrop");
    expect(header()).not.toHaveAttribute("data-sky");
    expect(header().querySelector(".today-backdrop")).toBeNull();
  });

  it.each(["you@example.com", null])("pulls fresh sources for the current account (%s) without changing agenda choices", async (accountId) => {
    let finish!: (status: Awaited<ReturnType<typeof mailClient.sync>>) => void;
    const status = await mailClient.syncStatus();
    const sync = vi.spyOn(mailClient, "sync").mockImplementation(() => new Promise((resolve) => { finish = resolve; }));
    renderToday({ accountId, calendarConnected: true });
    await screen.findByRole("region", { name: "Planning Inbox" });
    fireEvent.click(screen.getByRole("button", { name: "Today's agenda" }));
    chooseSource("Tasks");
    const tasks = vi.mocked(mailClient.listTasks);
    tasks.mockResolvedValue([task("fresh", { title: "Fresh task" })]);
    fireEvent.wheel(screen.getByRole("region", { name: "Today" }), { deltaY: -100 });
    expect(await screen.findByText("Refreshing…")).toBeInTheDocument();
    await waitFor(() => expect(sync).toHaveBeenCalledWith(accountId ? { accountId, catchUp: false } : { catchUp: false }));
    await act(async () => { finish(status); });
    await screen.findByRole("button", { name: /^Fresh task/ });
    await waitFor(() => expect(screen.queryByText("Refreshing…")).not.toBeInTheDocument());
    expect(refreshSyncedData).toHaveBeenCalled();
    expect(tasks).toHaveBeenLastCalledWith(accountId ?? undefined);
    expect(screen.getByRole("button", { name: "Today's agenda" })).toHaveAttribute("aria-expanded", "false");
    const firstCalendar = calendars[0];
    expect(firstCalendar).toBeDefined();
    if (!firstCalendar) throw new Error("expected a calendar");
    expect(firstCalendar.selected).toBe(true);
    expect(mailClient.listScheduleEvents).toHaveBeenCalledTimes(2);
    // The plan is read again with everything else.
    expect(vi.mocked(mailClient.dailyPlan).mock.calls.length).toBeGreaterThanOrEqual(2);
  });

  it("does not restore the previous account after a slow pull finishes", async () => {
    let finish!: (status: Awaited<ReturnType<typeof mailClient.sync>>) => void;
    const status = await mailClient.syncStatus();
    const sync = vi.spyOn(mailClient, "sync").mockImplementation(() => new Promise((resolve) => { finish = resolve; }));
    vi.mocked(mailClient.listTasks).mockImplementation(async (accountId) => [task(accountId!, { accountId: accountId! })]);
    const { rerenderToday } = renderToday();
    chooseSource("Tasks");
    await screen.findByRole("button", { name: "Task you@example.com" });
    fireEvent.wheel(screen.getByRole("region", { name: "Today" }), { deltaY: -100 });
    await waitFor(() => expect(sync).toHaveBeenCalled());
    rerenderToday({ accountId: "work@example.com" });
    await screen.findByRole("button", { name: "Task work@example.com" });
    await act(async () => { finish(status); });
    expect(screen.queryByRole("button", { name: "Task you@example.com" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Task work@example.com" })).toBeInTheDocument();
    expect(mailClient.listTodayMail).toHaveBeenLastCalledWith("work@example.com");
  });

    it("counts each unread sender on their meetings still ahead in the day view", async () => {
      vi.useFakeTimers({ toFake: ["Date"] });
      vi.setSystemTime(new Date(2026, 9, 28, 10, 0));
      try {
        mockMail([
          todayItem("taylor", { sender: "Taylor <Taylor@example.org>" }, { subject: "Time off today" }),
          todayItem("dana", { sender: "Dana <dana@example.org>" }, { subject: "Q4 budget" }),
        ]);
        vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ errors: [], events: [
          event("ops", 5, { title: "Operations", attendees: ["taylor@example.org"] }),
          event("gone", -60, { title: "Earlier", attendees: ["dana@example.org"] }),
        ] });
        renderToday({ calendarConnected: true });

        const day = within(screen.getByRole("group", { name: "Day view" }));
        const operations = await day.findByRole("button", { name: /^Operations/ });
        await waitFor(() => expect(operations).toHaveAccessibleDescription(/1 unread from attendees/));
        // A meeting that already ended is not counted.
        expect(day.getByRole("button", { name: /^Earlier/ })).not.toHaveAccessibleDescription(/unread/);
      } finally {
        vi.useRealTimers();
      }
    });

  it("keeps the Planning Inbox available after hours and creates a standalone task there", async () => {
    vi.setSystemTime(new Date(2026, 10, 17, 21));
    const created = task("made", { title: "Draft a brief" });
    const create = vi.spyOn(mailClient, "createTask").mockImplementation(async () => {
      vi.mocked(mailClient.listTasks).mockResolvedValue([created]);
      return created;
    });
    renderToday({ mailAccounts: [{ email: "you@example.com" } as Account] });
    expect(screen.queryByRole("button", { name: /Plan Today|Day Details|Review Today/ })).not.toBeInTheDocument();
    await inbox().findByText("Nothing to schedule here.");
    expect(inbox().queryByRole("button", { name: "New Task" })).not.toBeInTheDocument();
    const field = inbox().getByRole("textbox", { name: "Add a task" });
    fireEvent.change(field, { target: { value: "Draft a brief" } });
    fireEvent.keyDown(field, { key: "Enter" });
    expect(await inbox().findByText("Draft a brief")).toBeInTheDocument();
    expect(create).toHaveBeenCalledWith(expect.objectContaining({ title: "Draft a brief", accountId: "you@example.com", threadId: null }));
    expect(screen.queryByRole("dialog", { name: "Add Task" })).not.toBeInTheDocument();
    await waitFor(() => expect(field).toHaveValue(""));
    expect(field).toHaveFocus();
  });

  it("lets the user choose a task account from All Accounts and cancel without saving", async () => {
    const create = vi.spyOn(mailClient, "createTask").mockResolvedValue(task("new", { accountId: "work@example.com", title: "Call Sam" }));
    const mailAccounts = ["you@example.com", "work@example.com"].map((email) => ({ email }) as Account);
    renderToday({ accountId: null, mailAccounts });
    await inbox().findByText("Nothing to schedule here.");
    const field = inbox().getByRole("textbox", { name: "Add a task" });
    fireEvent.change(field, { target: { value: "Call Sam" } });
    fireEvent.keyDown(field, { key: "Enter" });
    const form = within(screen.getByRole("dialog", { name: "Add Task" }));
    expect(form.getByRole("textbox", { name: "Title" })).toHaveValue("Call Sam");
    fireEvent.click(form.getByRole("button", { name: "Cancel" }));
    expect(create).not.toHaveBeenCalled();
    await waitFor(() => expect(field).toHaveValue(""));
    fireEvent.change(field, { target: { value: "Call Sam" } });
    fireEvent.keyDown(field, { key: "Enter" });
    const retry = within(screen.getByRole("dialog", { name: "Add Task" }));
    expect(retry.getByRole("button", { name: "Add Task" })).toBeDisabled();
    fireEvent.change(retry.getByRole("combobox", { name: "Account" }), { target: { value: "work@example.com" } });
    fireEvent.click(retry.getByRole("button", { name: "Add Task" }));
    await waitFor(() => expect(create).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ title: "Call Sam", accountId: "work@example.com", threadId: null })));
  });

  it("creates a standalone task under a calendar account when there is no mail account", async () => {
    const created = task("made", { title: "Book the venue", accountId: "cal@example.com" });
    const create = vi.spyOn(mailClient, "createTask").mockImplementation(async () => {
      vi.mocked(mailClient.listTasks).mockResolvedValue([created]);
      return created;
    });
    renderToday({ accountId: null, mailAccounts: [], mailAccountCount: 0, calendarAccounts });
    await inbox().findByText("Nothing to schedule here.");
    const field = inbox().getByRole("textbox", { name: "Add a task" });
    // The `d` shortcut in Today focuses this same field.
    act(() => { runWorkspaceCommand("today.addTask"); });
    expect(field).toHaveFocus();
    fireEvent.change(field, { target: { value: "Book the venue" } });
    fireEvent.keyDown(field, { key: "Enter" });
    expect(await inbox().findByText("Book the venue")).toBeInTheDocument();
    expect(create).toHaveBeenCalledWith(expect.objectContaining({ title: "Book the venue", accountId: "cal@example.com", threadId: null }));
    expect(screen.queryByRole("dialog", { name: "Add Task" })).not.toBeInTheDocument();
  });

  it("pages the schedule independently and creates an event on the displayed day", async () => {
    const todayEvent = event("today", 30, { title: "Today's briefing" });
    const tomorrowEvent = event("tomorrow", 24 * 60 + 30, { title: "Tomorrow's briefing" });
    const created = event("created", 24 * 60, { title: "New booking" });
    let saved = false;
    vi.mocked(mailClient.listScheduleEvents).mockImplementation(async (start) => ({
      events: start === new Date(2026, 10, 18).toISOString() ? [tomorrowEvent, ...(saved ? [created] : [])] : [todayEvent],
      errors: [],
    }));
    const create = vi.spyOn(mailClient, "createCalendarEvent").mockImplementation(async () => { saved = true; return created; });
    vi.mocked(mailClient.listTasks).mockResolvedValue([task("today")]);
    renderToday({ calendarConnected: true, calendarAccounts: [{ email: "cal@example.com", status: "connected", connectedAt: "" }] });
    const grid = within(await screen.findByRole("group", { name: "Day view" }));
    expect(await grid.findByRole("button", { name: /^Today's briefing/ })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Next Day" }));
    expect(await grid.findByRole("button", { name: /^Tomorrow's briefing/ })).toBeInTheDocument();
    expect(grid.queryByRole("button", { name: /^Today's briefing/ })).not.toBeInTheDocument();
    expect(inbox().getByText("Task today")).toBeInTheDocument();

    expect(screen.getAllByRole("button", { name: "New Event" })).toHaveLength(1);
    expect(screen.getByRole("button", { name: "New Event" }).closest(".today-schedule-navigation")).not.toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "New Event" }));
    const dialog = within(screen.getByRole("dialog", { name: "New Event" }));
    fireEvent.change(dialog.getByRole("textbox", { name: "Title" }), { target: { value: "New booking" } });
    fireEvent.submit(dialog.getByRole("textbox", { name: "Title" }).closest("form")!);
    expect(await grid.findByRole("button", { name: /^New booking/ })).toBeInTheDocument();
    expect(create).toHaveBeenCalledWith(expect.objectContaining({ title: "New booking", start: new Date(2026, 10, 18, 9).toISOString() }));
    fireEvent.click(screen.getByRole("button", { name: "Previous Day" }));
    expect(await grid.findByRole("button", { name: /^Today's briefing/ })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Previous Day" }));
    expect(grid.queryByRole("button", { name: /^Today's briefing/ })).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Today" }));
    expect(await grid.findByRole("button", { name: /^Today's briefing/ })).toBeInTheDocument();
  });

  it("opens the new event dialog for a dragged range on the schedule, only with a connected calendar", async () => {
    vi.mocked(mailClient.listScheduleEvents).mockResolvedValue({ events: [], errors: [] });
    renderToday({ calendarConnected: true, calendarAccounts: [{ email: "cal@example.com", status: "connected", connectedAt: "" }] });
    const column = (await screen.findByRole("group", { name: "Day view" })).querySelector<HTMLElement>(".calendar-week-column")!;
    fireEvent.pointerDown(column, { button: 0, pointerId: 1, clientY: 14 * HOUR_HEIGHT });
    fireEvent.pointerMove(column, { pointerId: 1, clientY: 15 * HOUR_HEIGHT });
    fireEvent.pointerUp(column, { pointerId: 1, clientY: 15 * HOUR_HEIGHT });
    const dialog = within(screen.getByRole("dialog", { name: "New Event" }));
    const create = vi.spyOn(mailClient, "createCalendarEvent").mockResolvedValue(event("made", 14 * 60));
    fireEvent.change(dialog.getByRole("textbox", { name: "Title" }), { target: { value: "Review" } });
    fireEvent.submit(dialog.getByRole("textbox", { name: "Title" }).closest("form")!);
    await waitFor(() => expect(create).toHaveBeenCalledWith(expect.objectContaining({ title: "Review", start: new Date(2026, 10, 17, 14).toISOString(), end: new Date(2026, 10, 17, 15, 15).toISOString() })));
    cleanup();
    renderToday({ calendarConnected: true, calendarAccounts: [] });
    expect(screen.queryByRole("button", { name: "New Event" })).not.toBeInTheDocument();
  });

  describe("tasks", () => {
    it("lists open tasks in one list with due metadata and opens their editor", async () => {
      const listTasks = vi.mocked(mailClient.listTasks).mockResolvedValue([
        task("later", { dueKind: "date", dueValue: "2099-01-01" }), task("done", { status: "completed" }),
        task("soon", { dueKind: "date", dueValue: "2098-01-01" }), task("late", { dueKind: "date", dueValue: localDate(-2) }), task("now", { dueKind: "date", dueValue: localDate(0) }),
      ]);
      const { onEditTask } = renderToday();
      await screen.findByText("Task late");
      expect(listTasks).toHaveBeenCalledWith("you@example.com");
      expect(inbox().getByText("Task now")).toBeInTheDocument();
      expect(inbox().getByText("Task soon")).toBeInTheDocument();
      expect(document.querySelector(".today-header")).not.toHaveTextContent(/due/);
      chooseSource("Tasks");
      const titles = inbox().getAllByRole("button", { name: /^Task / }).map((button) => button.textContent);
      expect(titles.findIndex((title) => title?.includes("Task soon"))).toBeLessThan(titles.findIndex((title) => title?.includes("Task later")));
      expect(screen.queryByText("Task done")).not.toBeInTheDocument();
      fireEvent.click(inbox().getByRole("button", { name: /^Task soon/ }));
      expect(onEditTask).toHaveBeenCalledWith(expect.objectContaining({ id: "soon" }));
      expect(inbox().queryByRole("heading", { name: /Overdue|Due Today|Open Tasks/ })).not.toBeInTheDocument();
    });

    it("checks a task off into Completed and reopens it from there", async () => {
      vi.mocked(mailClient.listTasks).mockResolvedValue([task("now", { dueKind: "date", dueValue: localDate(0) })]);
      const setTaskStatus = vi.spyOn(mailClient, "setTaskStatus").mockImplementation(async (_id, status) => task("now", { status, completedAt: status === "completed" ? new Date().toISOString() : null }));
      const { onTasksChanged } = renderToday();
      fireEvent.click(await screen.findByRole("checkbox", { name: "Mark Task now Done" }));
      await waitFor(() => expect(setTaskStatus).toHaveBeenCalledWith("now", "completed"));
      expect(screen.queryByRole("checkbox", { name: "Mark Task now Done" })).not.toBeInTheDocument();
      const completed = within(screen.getByRole("region", { name: "Done Today" }));
      expect(completed.getByRole("checkbox", { name: "Mark Task now Not Done" })).toBeChecked();
      expect(inbox().getByLabelText("0 unscheduled items")).toHaveTextContent("0");
      fireEvent.click(completed.getByRole("checkbox", { name: "Mark Task now Not Done" }));
      await waitFor(() => expect(setTaskStatus).toHaveBeenLastCalledWith("now", "open"));
      expect(await screen.findByRole("checkbox", { name: "Mark Task now Done" })).not.toBeChecked();
      expect(onTasksChanged).toHaveBeenCalled();
    });

    it("retains today's saved completions after refreshing and reopening Today, with ordinary tasks scoped to the account", async () => {
      vi.mocked(mailClient.listTasks).mockResolvedValue([
        task("finished", { status: "completed", completedAt: new Date().toISOString() }),
        task("old", { status: "completed", completedAt: daysFromNow(-1) }),
        task("other-account", { accountId: "other@example.com", status: "completed", completedAt: new Date().toISOString() }),
        task("cancelled", { status: "cancelled", completedAt: new Date().toISOString() }),
      ]);
      vi.mocked(mailClient.listNoteTasks).mockResolvedValue([{ id: "note:n:m1", markerId: "m1", noteId: "n", noteTitle: "Project Notes", title: "Finished note task", checked: true, completedAt: new Date().toISOString(), updatedAt: "r1", conflicted: false }]);
      const onOpenNote = vi.fn();
      const { rerenderToday, onEditTask } = renderToday({ onOpenNote });
      const completed = within(await screen.findByRole("region", { name: "Done Today" }));
      expect(await completed.findByRole("checkbox", { name: "Mark Task finished Not Done" })).toBeChecked();
      expect(completed.getByRole("checkbox", { name: "Mark Finished note task Not Done" })).toBeChecked();
      expect(completed.queryByText(/Task old|Task other-account|Task cancelled/)).not.toBeInTheDocument();
      expect(inbox().getByLabelText("0 unscheduled items")).toHaveTextContent("0");
      fireEvent.click(completed.getByRole("button", { name: /^Task finished/ }));
      expect(onEditTask).toHaveBeenCalledWith(expect.objectContaining({ id: "finished", status: "completed" }));
      fireEvent.click(completed.getByRole("button", { name: /^Finished note task/ }));
      expect(onOpenNote).toHaveBeenCalledWith("n");
      rerenderToday({ taskRefreshKey: 1 });
      expect(completed.getByRole("checkbox", { name: "Mark Task finished Not Done" })).toBeChecked();
      cleanup(); renderToday();
      expect(await screen.findByRole("checkbox", { name: "Mark Task finished Not Done" })).toBeChecked();
      expect(await screen.findByRole("checkbox", { name: "Mark Finished note task Not Done" })).toBeChecked();
    });

    it("moves a note task into Completed and back with guarded note writes", async () => {
      let checked = false;
      let revision = "r1";
      const reference = { version: 1 as const, kind: "task" as const, id: "m1", note: "n" };
      vi.mocked(mailClient.listNoteTasks).mockImplementation(async (completed) => completed && !checked ? [] : [{ id: "note:n:m1", markerId: "m1", noteId: "n", noteTitle: "Project Notes", title: "Prepare proposal", checked, completedAt: checked ? new Date().toISOString() : null, updatedAt: revision, conflicted: false }]);
      vi.mocked(mailClient.planSources).mockImplementation(async (_date, source) => ({ next: null, candidates: source === "notes" && !checked ? [{
        key: planItemKey(reference), title: "Prepare proposal", reason: "noteTask", detail: "Project Notes", accountId: null, due: null, taskId: "note:n:m1", threadId: null,
        contactId: null, goal: null, plannedDays: [], openTasks: null, planned: false, action: { kind: "link", addition: { kind: "link", reference, label: "Prepare proposal" } },
      }] : [] }));
      vi.spyOn(mailClient, "getNote").mockImplementation(async () => note("n", revision));
      const patch = vi.spyOn(mailClient, "patchNoteItem").mockImplementation(async (_note, _marker, _version, next) => {
        checked = next!; revision = checked ? "r2" : "r3"; return note("n", revision);
      });
      renderToday();
      const complete = await screen.findByRole("checkbox", { name: "Mark Prepare proposal Done" }); complete.focus(); fireEvent.click(complete);
      const reopen = await screen.findByRole("checkbox", { name: "Mark Prepare proposal Not Done" });
      expect(reopen).toBeChecked();
      // The row left the inbox for the Done card, so focus falls back to the inbox's selected tab.
      expect(inbox().getByRole("tab", { name: "All" })).toHaveFocus();
      expect(patch).toHaveBeenLastCalledWith("n", "m1", "r1", true, undefined);
      expect(screen.queryByRole("checkbox", { name: "Mark Prepare proposal Done" })).not.toBeInTheDocument();
      fireEvent.click(reopen);
      expect(await screen.findByRole("checkbox", { name: "Mark Prepare proposal Done" })).not.toBeChecked();
      expect(patch).toHaveBeenLastCalledWith("n", "m1", "r2", false, undefined);
    });

    it("keeps a task active when completing it fails", async () => {
      vi.mocked(mailClient.listTasks).mockResolvedValue([task("keep")]);
      vi.spyOn(mailClient, "setTaskStatus").mockRejectedValue(new Error("Could not save completion"));
      renderToday();
      fireEvent.click(await screen.findByRole("checkbox", { name: "Mark Task keep Done" }));
      await screen.findByText("Could not save completion");
      expect(screen.getByRole("checkbox", { name: "Mark Task keep Done" })).not.toBeChecked();
      expect(within(screen.getByRole("region", { name: "Done Today" })).queryByRole("checkbox")).not.toBeInTheDocument();
    });

    it("lists only people who are due or overdue, and opens their contact", async () => {
      vi.mocked(mailClient.listKeepInTouch).mockResolvedValue([contact("future", "Future Friend", daysFromNow(20)), contact("overdue", "Ada Lovelace", daysFromNow(-3)), contact("off", "No Reminder", null)]);
      const { onOpenContact } = renderToday(); chooseSource("Contacts");
      await screen.findByText("Ada Lovelace");
      expect(inbox().getByText(/^Overdue since /)).toBeInTheDocument();
      expect(inbox().queryByText("Future Friend")).not.toBeInTheDocument();
      expect(inbox().queryByText("No Reminder")).not.toBeInTheDocument();
      fireEvent.click(inbox().getByRole("button", { name: /^Ada Lovelace/ }));
      expect(onOpenContact).toHaveBeenCalledWith("overdue");
      expect(inbox().queryByRole("button", { name: "Open Keep in Touch" })).not.toBeInTheDocument();
    });

    it("says there are no open tasks only once they have been read", async () => {
      let resolve: (tasks: ThreadTask[]) => void = () => {};
      vi.spyOn(mailClient, "listTasks").mockReturnValue(new Promise((done) => { resolve = done; }));
      renderToday();
      chooseSource("Tasks");
      await waitFor(() => expect(mailClient.listTasks).toHaveBeenCalled());
      expect(screen.queryByText("Nothing to schedule here.")).not.toBeInTheDocument();

      resolve([]);
      expect(await within(inbox().getByRole("tabpanel")).findByText("Nothing to schedule here.")).toBeInTheDocument();
    });

    it("leaves sections out when their data cannot be read", async () => {
      vi.spyOn(mailClient, "listTasks").mockRejectedValue(new Error("locked"));
      vi.spyOn(mailClient, "listKeepInTouch").mockRejectedValue(new Error("locked"));
      renderToday();

      await waitFor(() => expect(mailClient.listKeepInTouch).toHaveBeenCalled());
      chooseSource("Keep in Touch");
      expect(screen.queryByRole("region", { name: "Keep in touch" })).not.toBeInTheDocument();
      chooseSource("Tasks");
      expect(screen.queryByRole("region", { name: "Open tasks" })).not.toBeInTheDocument();
    });
  });

  describe("promises", () => {
    const promise = (id: string, overrides: Partial<OpenPromise> = {}): OpenPromise => ({
      thread: todayThread(`thread-${id}`, { subject: "ArtBrew report", accountId: "you@example.com" }),
      messageId: id, sentAt: "2026-10-22T10:00:00Z", recipients: ["Jill Hart <jill@example.org>"],
      excerpt: "I'll reconnect your server, run the report and send it over", ...overrides,
    });

    it("marks a promise done as a linked completed action task without opening the editor", async () => {
      const suggestion = promise("p1", { excerpt: "Send the report" });
      vi.mocked(mailClient.listOpenPromises).mockResolvedValue([suggestion]);
      const created = task("promise-task", { threadId: suggestion.thread.id, sourceMessageId: "p1", title: suggestion.excerpt });
      const create = vi.spyOn(mailClient, "createTask").mockResolvedValue(created);
      const complete = vi.spyOn(mailClient, "setTaskStatus").mockResolvedValue({ ...created, status: "completed", completedAt: new Date().toISOString() });
      const { onEditTask } = renderToday(); chooseSource("Emails");
      const checkbox = await screen.findByRole("checkbox", { name: "Mark Send the report Done" }); checkbox.focus(); fireEvent.click(checkbox); fireEvent.click(checkbox);
      expect(await screen.findByRole("checkbox", { name: "Mark Send the report Not Done" })).toBeChecked();
      expect(create).toHaveBeenCalledOnce();
      expect(create).toHaveBeenCalledWith(expect.objectContaining({ sourceMessageId: "p1", threadId: suggestion.thread.id, kind: "action" }));
      expect(complete).toHaveBeenCalledExactlyOnceWith(created.id, "completed");
      expect(onEditTask).not.toHaveBeenCalled();
      expect(screen.getByRole("region", { name: "Done Today" })).toHaveTextContent("Send the report");
      expect(screen.queryByRole("checkbox", { name: "Mark Send the report Done" })).not.toBeInTheDocument();
    });

    it("lists promises still waiting on you and opens the conversation", async () => {
      const listOpenPromises = vi.spyOn(mailClient, "listOpenPromises").mockResolvedValue([promise("p1")]);
      const { onOpenThread } = renderToday();
      chooseSource("You Said You Would");

      await screen.findByText(/^I.ll reconnect your server/);
      const section = inbox().getByRole("tabpanel");
      expect(listOpenPromises).toHaveBeenCalledWith("you@example.com");
      expect(within(section).getByText("To Jill Hart · Nothing sent to them since")).toBeInTheDocument();
      fireEvent.click(within(section).getByRole("button", { name: /^I.ll reconnect your server/ }));
      expect(onOpenThread).toHaveBeenCalledWith("thread-p1");
    });

    it("writes when a promise was sent the way event times are written", async () => {
      const today = new Date();
      today.setHours(11, 8, 0, 0);
      vi.spyOn(mailClient, "listOpenPromises").mockResolvedValue([promise("p1", { sentAt: today.toISOString() })]);
      renderToday();
      chooseSource("You Said You Would");
      await screen.findByText(/^I.ll reconnect your server/);
      const section = inbox().getByRole("tabpanel");
      expect(within(section).getByText(/^\d{1,2}:08/).textContent).not.toMatch(/[AP]M/);
    });

    it("makes an action task from a promise and opens it for editing", async () => {
      vi.spyOn(mailClient, "listOpenPromises").mockResolvedValue([promise("p1")]);
      const created = task("new", { title: "I'll reconnect your server, run the report and send it over", kind: "action" });
      const createTask = vi.spyOn(mailClient, "createTask").mockResolvedValue(created);
      const { onEditTask, onTasksChanged } = renderToday();
      chooseSource("You Said You Would");

      await cardAction("I'll reconnect your server, run the report and send it over", "Make a Task");
      await waitFor(() => expect(createTask).toHaveBeenCalledWith({
        accountId: "you@example.com", threadId: "thread-p1", sourceMessageId: "p1", subjectSnapshot: "ArtBrew report",
        title: "I'll reconnect your server, run the report and send it over", kind: "action",
        evidenceText: "I'll reconnect your server, run the report and send it over",
      }));
      expect(onEditTask).toHaveBeenCalledWith(created);
      expect(onTasksChanged).toHaveBeenCalled();
      await waitFor(() => expect(screen.queryByRole("region", { name: "You said you would" })).not.toBeInTheDocument());
    });

    it("dismisses a promise on this device", async () => {
      vi.spyOn(mailClient, "listOpenPromises").mockResolvedValue([promise("p1"), promise("p2", { excerpt: "Let me check with Pete" })]);
      renderToday();
      chooseSource("You Said You Would");

      await cardAction("Let me check with Pete", "Dismiss");
      const section = inbox().getByRole("tabpanel");
      expect(within(section).queryByText("Let me check with Pete")).not.toBeInTheDocument();
      cleanup();

      renderToday();
      // The chosen source is remembered too.
      expect(await screen.findByText(/^I'll reconnect your server/)).toBeInTheDocument();
      expect(screen.queryByText("Let me check with Pete")).not.toBeInTheDocument();
    });

    it("leaves the section out when promises cannot be read", async () => {
      vi.spyOn(mailClient, "listOpenPromises").mockRejectedValue(new Error("locked"));
      renderToday();
      chooseSource("You Said You Would");
      await waitFor(() => expect(mailClient.listOpenPromises).toHaveBeenCalled());
      expect(mailClient.verifyOpenPromises).not.toHaveBeenCalled();
      expect(screen.queryByRole("region", { name: "You said you would" })).not.toBeInTheDocument();
    });

    it("uses verifyOpenPromises with the fast model when AI commitment verification is enabled", async () => {
      saveAiProvider("openai");
      saveAiModel("gpt-4o");
      saveAiFastModel("gpt-4o-mini");
      saveAiFeatures({ ...DEFAULT_AI_FEATURES, commitmentVerification: true });
      vi.mocked(mailClient.verifyOpenPromises).mockResolvedValue([
        promise("verified-1", { excerpt: "I'll handle the migration tomorrow" }),
      ]);
      renderToday();
      chooseSource("You Said You Would");

      expect(await screen.findByText("I'll handle the migration tomorrow")).toBeInTheDocument();
      expect(mailClient.verifyOpenPromises).toHaveBeenCalledWith("you@example.com", {
        provider: "openai",
        model: "gpt-4o-mini",
        endpoint: null,
        reasoning: "off",
      });
      expect(mailClient.listOpenPromises).not.toHaveBeenCalled();
    });

    it("falls back to listOpenPromises when AI commitment verification fails", async () => {
      saveAiProvider("openai");
      saveAiModel("gpt-4o");
      saveAiFeatures({ ...DEFAULT_AI_FEATURES, commitmentVerification: true });
      vi.mocked(mailClient.verifyOpenPromises).mockRejectedValue(new Error("provider offline"));
      vi.mocked(mailClient.listOpenPromises).mockResolvedValue([promise("fallback-1")]);
      renderToday();
      chooseSource("You Said You Would");

      expect(await screen.findByText(/^I'll reconnect your server/)).toBeInTheDocument();
      expect(mailClient.verifyOpenPromises).toHaveBeenCalledTimes(1);
      expect(mailClient.listOpenPromises).toHaveBeenCalledWith("you@example.com");
    });
  });

  describe("commitments", () => {
    const reply = {
      threadId: "estimate", accountId: "you@example.com", messageId: "question", sender: "Mira <mira@example.test>",
      sentAt: "2026-11-16T12:00:00Z", subject: "the estimate", excerpt: "Could you confirm the estimate?", suggestedTitle: null,
    };

    it("opens the source, offers the right actions, and skips a tracked duplicate and a future follow-up", async () => {
      vi.mocked(mailClient.listCommitmentReplies).mockResolvedValue([reply, { ...reply, threadId: "tracked", messageId: "already-tracked" }]);
      vi.mocked(mailClient.listOpenPromises).mockResolvedValue([{
        thread: todayThread("promise-thread", { accountId: "you@example.com" }), messageId: "promise",
        sentAt: reply.sentAt, recipients: ["ann@example.test"], excerpt: "I'll send the price list",
      }]);
      const due = task("waiting", { threadId: "tracked", kind: "waiting_for", title: "Approval from Imani", dueKind: "date", dueValue: localDate(0) });
      vi.mocked(mailClient.listTasks).mockResolvedValue([due, task("future", { threadId: "future", kind: "follow_up", title: "Follow up next week", dueKind: "date", dueValue: localDate(7) })]);
      const onOpenMessage = vi.fn(), onDraftCommitmentReply = vi.fn(), onDraftCommitmentFollowUp = vi.fn();
      const { onEditTask } = renderToday({ cachedCommitmentAi: true, onOpenMessage, onDraftCommitmentReply, onDraftCommitmentFollowUp });
      expect(mailClient.listCommitmentReplies).not.toHaveBeenCalled();
      chooseSource("Commitments");
      fireEvent.click(await screen.findByRole("button", { name: /^Reply to Mira about the estimate/ }));
      expect(onOpenMessage).toHaveBeenCalledWith("estimate", "question");
      expect(mailClient.listCommitmentReplies).toHaveBeenCalledWith("you@example.com", true);
      expect(screen.getByText(/Possible reply · .*Could you confirm the estimate/)).toBeInTheDocument();
      expect(inbox().getAllByRole("article")).toHaveLength(3);
      expect(screen.queryByText("Follow up next week")).not.toBeInTheDocument();
      fireEvent.click(screen.getByRole("button", { name: /^Approval from Imani/ }));
      expect(onEditTask).toHaveBeenCalledWith(due);
      await cardAction("Approval from Imani", "Draft Follow-up");
      expect(onDraftCommitmentFollowUp).toHaveBeenCalledWith(due);
      await cardAction("Reply to Mira about the estimate", "Draft Reply");
      expect(onDraftCommitmentReply).toHaveBeenCalledWith(reply);
    });

    it("dismisses a reply by source message, undoes it, and keeps later requests visible after reopening", async () => {
      vi.mocked(mailClient.listCommitmentReplies).mockResolvedValue([reply]);
      const onNotice = vi.fn();
      renderToday({ onNotice });
      chooseSource("Commitments");
      await cardAction("Reply to Mira about the estimate", "Dismiss");
      expect(screen.queryByText("Reply to Mira about the estimate")).not.toBeInTheDocument();
      await act(async () => onNotice.mock.lastCall?.[0].undo?.());
      expect(await screen.findByText("Reply to Mira about the estimate")).toBeInTheDocument();
      await cardAction("Reply to Mira about the estimate", "Dismiss");

      cleanup();
      renderToday();
      await screen.findByText("No commitments to review.");
      cleanup();
      vi.mocked(mailClient.listCommitmentReplies).mockResolvedValue([{ ...reply, messageId: "new-question" }]);
      renderToday();
      expect(await screen.findByText("Reply to Mira about the estimate")).toBeInTheDocument();
    });
  });

  describe("plan", () => {
    beforeEach(() => { vi.useFakeTimers({ toFake: ["Date"] }); vi.setSystemTime(new Date(2026, 9, 28, 10, 0)); });
    afterEach(() => { vi.useRealTimers(); });

    const at = (hours: number, minutes = 0) => new Date(2026, 9, 28, hours, minutes).toISOString();
    const items = () => [
      planItem("done", { title: "Send the deck", state: "done" }),
      planItem("focus", { title: "Review the contract", goal: { id: "g1", title: "Close Q4 deals" } }),
      { ...planItem("memo", { title: "Draft the memo", kind: "noteTask", taskId: "note:note-7:m1", accountId: null }), key: "memo" },
      { ...planItem("sam", { title: "Sam Ortiz", kind: "contact", taskId: null, accountId: null, contactId: "c-sam" }), key: "sam" },
    ];
    const withPlan = (planItems: DailyPlanItem[] = items()) => vi.mocked(mailClient.dailyPlan).mockImplementation(async (date) => ({ ...emptyPlan(date), revision: "r1", items: planItems }));

    it("says how often an item was carried, without reordering it", async () => {
      withPlan([
        planItem("a", { title: "First", carryCount: 3 }),
        planItem("b", { title: "Second", carryCount: 1 }),
        planItem("c", { title: "Third" }),
      ]);
      renderToday();
      const plan = within(await screen.findByRole("region", { name: "Planning Inbox" }));
      const cards = await plan.findAllByRole("article");
      const [firstCard, secondCard, thirdCard] = cards;
      if (!firstCard || !secondCard || !thirdCard) throw new Error("expected plan cards");
      expect(within(firstCard).getByText("Carried 3 times")).toBeInTheDocument();
      expect(within(secondCard).getByText("Carried 1 time")).toBeInTheDocument();
      expect(within(thirdCard).queryByText("you@example.com")).not.toBeInTheDocument();
      expect(firstCard).toHaveClass("today-plan-card");
    });

    it("shows scheduled task and note-task blocks only on the calendar", async () => {
      withPlan();
      vi.mocked(mailClient.listScheduleEvents).mockResolvedValue({ errors: [], events: [
        event("block", 0, { title: "Review the contract", start: at(14), end: at(14, 30), sourceTaskId: "focus" }),
        event("memo-block", 0, { title: "Draft the memo", start: at(15), end: at(15, 30), sourceTaskId: "note:note-7:m1" }),
      ] });
      renderToday({ calendarConnected: true });
      const day = within(screen.getByRole("group", { name: "Day view" }));
      await day.findByRole("button", { name: /^Review the contract/ });
      expect(inbox().queryByText("Review the contract")).not.toBeInTheDocument();
      expect(inbox().queryByText("Draft the memo")).not.toBeInTheDocument();
      expect(day.getByRole("button", { name: /^Draft the memo/ })).toBeInTheDocument();
      expect(inbox().getByText("Sam Ortiz")).toBeInTheDocument();
    });

    it("offers a task button on a booked block in the agenda, only when its task is loaded, and opens the event from the row", async () => {
      vi.mocked(mailClient.listTasks).mockResolvedValue([task("focus", { title: "Review the contract" }), task("note:note-7:m1", { title: "Draft the memo", source: "note", noteSource: { noteId: "note-7", markerId: "m1", noteTitle: "Notes", conflicted: false } } as Partial<ThreadTask>)]);
      vi.mocked(mailClient.listScheduleEvents).mockResolvedValue({ errors: [], events: [
        event("block", 0, { title: "Block for contract", start: at(14), end: at(14, 30), sourceTaskId: "focus" }),
        event("memo-block", 0, { title: "Block for memo", start: at(15), end: at(15, 30), sourceTaskId: "note:note-7:m1" }),
        event("orphan", 0, { title: "Block for deleted", start: at(16), end: at(16, 30), sourceTaskId: "gone" }),
        event("plain", 0, { title: "Plain meeting", start: at(17), end: at(17, 30) }),
      ] });
      const { onEditTask, onOpenEvent } = renderToday({ calendarConnected: true });
      const agenda = within(await screen.findByRole("region", { name: "Today's agenda" }));
      fireEvent.click(await agenda.findByRole("button", { name: "Open task Review the contract" }));
      expect(onEditTask).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ id: "focus" }));
      fireEvent.click(agenda.getByRole("button", { name: "Open task Draft the memo" }));
      expect(onEditTask).toHaveBeenLastCalledWith(expect.objectContaining({ id: "note:note-7:m1" }));
      expect(agenda.getAllByRole("button", { name: /^Open task/ })).toHaveLength(2);
      expect(onOpenEvent).not.toHaveBeenCalled();
      fireEvent.click(agenda.getByRole("button", { name: /^Block for contract/ }));
      expect(onOpenEvent).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ id: "block" }));
    });

    it("shows active unscheduled plan items in order", async () => {
      withPlan();
      vi.mocked(mailClient.listScheduleEvents).mockResolvedValue({ errors: [], events: [event("block", 0, { title: "Review the contract", start: at(10, 30), end: at(11), sourceTaskId: "focus" })] });
      renderToday({ calendarConnected: true });
      await within(screen.getByRole("group", { name: "Day view" })).findByText(/Review the contract/);
      const cards = inbox().getAllByRole("article");
      expect(cards.map((card) => within(card).getByRole("button", { name: /^(Draft|Sam)/ }).textContent)).toEqual([expect.stringContaining("Draft the memo"), expect.stringContaining("Sam Ortiz")]);
      expect(within(screen.getByRole("region", { name: "Done Today" })).getByText("Send the deck")).toBeInTheDocument();
      expect(inbox().queryByText("Review the contract")).not.toBeInTheDocument();
      const [firstCard, secondCard] = cards;
      if (!firstCard || !secondCard) throw new Error("expected inbox cards");
      expect(within(firstCard).getByText("Note")).toBeInTheDocument();
      expect(within(secondCard).queryByRole("checkbox")).not.toBeInTheDocument();
    });

    it("deduplicates a completed planned task against its completion history and never treats cancelled work as completed", async () => {
      withPlan([planItem("done", { state: "done", title: "Finished once" }), planItem("cancelled", { state: "cancelled", title: "Cancelled work" })]);
      vi.mocked(mailClient.listTasks).mockResolvedValue([task("done", { title: "Finished once", status: "completed", completedAt: new Date().toISOString() })]);
      renderToday();
      const completed = within(await screen.findByRole("region", { name: "Done Today" }));
      expect(completed.getAllByRole("checkbox")).toHaveLength(1);
      expect(completed.getByRole("checkbox", { name: "Mark Finished once Not Done" })).toBeChecked();
      expect(inbox().queryByText("Cancelled work")).not.toBeInTheDocument();
    });


    it("checks off a mail task and a note task", async () => {
      withPlan();
      const setTaskStatus = vi.spyOn(mailClient, "setTaskStatus").mockResolvedValue(task("focus", { status: "completed" }));
      vi.spyOn(mailClient, "getNote").mockResolvedValue(note("note-7", "v7"));
      const patch = vi.spyOn(mailClient, "patchNoteItem").mockResolvedValue(note("note-7", "v8"));
      const { onTasksChanged } = renderToday();

      fireEvent.click(await screen.findByRole("checkbox", { name: "Mark Review the contract Done" }));
      await waitFor(() => expect(setTaskStatus).toHaveBeenCalledWith("focus", "completed"));
      fireEvent.click(screen.getByRole("checkbox", { name: "Mark Draft the memo Done" }));
      await waitFor(() => expect(patch).toHaveBeenCalledWith("note-7", "m1", "v7", true, undefined));
      expect(onTasksChanged).toHaveBeenCalledTimes(2);
      expect(screen.getByRole("checkbox", { name: "Mark Send the deck Not Done" })).toBeChecked();
    });

    it("opens a note task's note, a check-in's contact, and a task for editing", async () => {
      withPlan();
      vi.mocked(mailClient.listTasks).mockResolvedValue([task("focus", { title: "Review the contract" })]);
      const onOpenNote = vi.fn();
      const { onOpenContact, onEditTask } = renderToday({ onOpenNote });
      const plan = within(await screen.findByRole("region", { name: "Planning Inbox" }));
      fireEvent.click(plan.getByRole("button", { name: /^Draft the memo/ }));
      expect(onOpenNote).toHaveBeenCalledWith("note-7");
      fireEvent.click(plan.getByRole("button", { name: /^Sam Ortiz/ }));
      expect(onOpenContact).toHaveBeenCalledWith("c-sam");
      fireEvent.click(plan.getByRole("button", { name: /^Review the contract/ }));
      await waitFor(() => expect(onEditTask).toHaveBeenCalledWith(expect.objectContaining({ id: "focus" })));
    });

    it("removes an item from the plan with Undo", async () => {
      withPlan();
      const saved = note("daily:2026-10-28", "r2");
      vi.spyOn(mailClient, "getDailyNote").mockResolvedValue(note("daily:2026-10-28", "r1"));
      const remove = vi.spyOn(mailClient, "removeFromDailyPlan").mockResolvedValue({ note: saved, changed: ["memo"], already: [], previousBody: "## Plan\n\n- old\n" });
      const save = vi.spyOn(mailClient, "saveDailyNote").mockResolvedValue({ saved: true, note: saved } as Awaited<ReturnType<typeof mailClient.saveDailyNote>>);
      const onNotice = vi.fn();
      renderToday({ onNotice });

      await cardAction("Draft the memo", "Remove from Today's Plan");
      await waitFor(() => expect(remove).toHaveBeenCalledWith("2026-10-28", "r1", "memo"));
      await waitFor(() => expect(onNotice).toHaveBeenCalledWith(expect.objectContaining({ message: "Removed “Draft the memo” from today's plan" })));
      await act(async () => { await onNotice.mock.calls.at(-1)![0].undo(); });
      await waitFor(() => expect(save).toHaveBeenCalledWith("2026-10-28", "## Plan\n\n- old\n", "r2"));
    });

    it("offers Open Note when the plan write is refused", async () => {
      withPlan();
      vi.spyOn(mailClient, "getDailyNote").mockResolvedValue(note("daily:2026-10-28", "r1"));
      vi.spyOn(mailClient, "removeFromDailyPlan").mockRejectedValue(new Error("That day's note changed. Open it before changing the plan."));
      const onNotice = vi.fn();
      const onOpenNote = vi.fn();
      renderToday({ onNotice, onOpenNote });
      await cardAction("Draft the memo", "Remove from Today's Plan");
      await waitFor(() => expect(onNotice).toHaveBeenCalledWith(expect.objectContaining({ message: "That day's note changed. Open it before changing the plan." })));
      onNotice.mock.calls.at(-1)![0].action.run();
      expect(onOpenNote).toHaveBeenCalledWith("daily:2026-10-28");
    });
  });

  describe("source switcher", () => {
    it("moves through inbox filters with arrows, Home, and End and remembers the choice", async () => {
      renderToday();
      const tabs = inbox().getAllByRole("tab");
      expect(tabs.map((tab) => tab.textContent)).toEqual(["All", "Tasks", "Emails", "From Meetings", "Contacts", "Commitments"]);
      expect(tabs[0]).toHaveAttribute("aria-selected", "true");
      expect(inbox().getByRole("tabpanel")).toHaveAccessibleName("All");
      expect(screen.queryByRole("button", { name: "More Sources" })).not.toBeInTheDocument();
      const firstTab = tabs[0];
      expect(firstTab).toBeDefined();
      if (!firstTab) throw new Error("expected a tab");
      firstTab.focus(); fireEvent.keyDown(firstTab, { key: "ArrowRight" });
      expect(inbox().getByRole("tab", { name: "Tasks" })).toHaveFocus();
      fireEvent.keyDown(document.activeElement!, { key: "ArrowRight" });
      expect(inbox().getByRole("tab", { name: "Emails" })).toHaveAttribute("aria-selected", "true");
      expect(inbox().getByRole("tab", { name: "Emails" })).toHaveFocus();
      fireEvent.keyDown(document.activeElement!, { key: "ArrowRight" });
      expect(inbox().getByRole("tab", { name: "From Meetings" })).toHaveAttribute("aria-selected", "true");
      expect(inbox().getByRole("tab", { name: "From Meetings" })).toHaveFocus();
      fireEvent.keyDown(document.activeElement!, { key: "End" });
      expect(inbox().getByRole("tab", { name: "Commitments" })).toHaveFocus();
      fireEvent.keyDown(document.activeElement!, { key: "ArrowRight" });
      expect(inbox().getByRole("tab", { name: "All" })).toHaveFocus();
      fireEvent.keyDown(document.activeElement!, { key: "ArrowLeft" });
      expect(inbox().getByRole("tab", { name: "Commitments" })).toHaveFocus();
      fireEvent.keyDown(document.activeElement!, { key: "Home" });
      expect(inbox().getByRole("tab", { name: "All" })).toHaveAttribute("aria-selected", "true");
      chooseSource("Emails"); cleanup(); renderToday();
      expect(inbox().getByRole("tab", { name: "Emails" })).toHaveAttribute("aria-selected", "true");
      expect(screen.queryByRole("textbox")).not.toBeInTheDocument();
    });

    it("deduplicates planned tasks and keeps plan decisions in the card menu", async () => {
      vi.mocked(mailClient.listTasks).mockResolvedValue([task("planned", { title: "Planned task", dueKind: "date", dueValue: localDate(-1) }), task("other", { title: "Other task", dueKind: "date", dueValue: localDate(-1) })]);
      vi.mocked(mailClient.dailyPlan).mockImplementation(async (date) => ({ ...emptyPlan(date), revision: "r1", items: [planItem("planned", { title: "Planned task" })] }));
      vi.spyOn(mailClient, "getDailyNote").mockResolvedValue(note("daily", "r1"));
      const add = vi.spyOn(mailClient, "addToDailyPlan").mockResolvedValue({ note: note("daily", "r2"), changed: ["k"], already: [], previousBody: "" });
      const onNotice = vi.fn(); renderToday({ onNotice });
      await screen.findByText("Other task"); chooseSource("Tasks");
      expect(inbox().getAllByText("Planned task")).toHaveLength(1);
      expect(inbox().queryByText("In plan")).not.toBeInTheDocument();
      fireEvent.click(screen.getByRole("button", { name: "Actions for Planned task" }));
      expect(screen.queryByRole("menuitem", { name: "Add to Today's Plan" })).not.toBeInTheDocument();
      fireEvent.keyDown(document.activeElement!, { key: "Escape" });
      await cardAction("Other task", "Add to Today's Plan");
      await waitFor(() => expect(add).toHaveBeenCalledWith(localDate(0), "r1", [{ kind: "link", reference: { version: 1, kind: "task", id: "other" }, label: "Other task" }]));
      await waitFor(() => expect(onNotice).toHaveBeenCalledWith(expect.objectContaining({ message: "Added “Other task” to today's plan", undo: expect.any(Function) })));
    });

    it("turns a promise into a task before adding it", async () => {
      vi.spyOn(mailClient, "listOpenPromises").mockResolvedValue([{
        thread: todayThread("thread-p1", { subject: "Report", accountId: "you@example.com" }), messageId: "p1", sentAt: "2026-10-22T10:00:00Z",
        recipients: ["Jill <jill@example.org>"], excerpt: "I'll send the report",
      }]);
      const created = task("made", { title: "I'll send the report" });
      const createTask = vi.spyOn(mailClient, "createTask").mockResolvedValue(created);
      vi.spyOn(mailClient, "getDailyNote").mockResolvedValue(null);
      const add = vi.spyOn(mailClient, "addToDailyPlan").mockResolvedValue({ note: note("daily", "r2"), changed: ["k"], already: [], previousBody: "" });
      const { onEditTask } = renderToday({ onNotice: vi.fn() });
      chooseSource("You Said You Would");

      await cardAction("I'll send the report", "Add to Today's Plan");
      await waitFor(() => expect(add).toHaveBeenCalledWith(localDate(0), null, [{ kind: "link", reference: { version: 1, kind: "task", id: "made" }, label: "I'll send the report" }]));
      const createOrder = createTask.mock.invocationCallOrder[0];
      const addOrder = add.mock.invocationCallOrder[0];
      if (createOrder === undefined || addOrder === undefined) throw new Error("expected call order");
      expect(createOrder).toBeLessThan(addOrder);
      expect(onEditTask).toHaveBeenCalledWith(created);
    });

    it("adds a check-in as a link to the contact", async () => {
      vi.spyOn(mailClient, "listKeepInTouch").mockResolvedValue([contact("ada", "Ada Lovelace", daysFromNow(-3))]);
      vi.spyOn(mailClient, "getDailyNote").mockResolvedValue(null);
      const add = vi.spyOn(mailClient, "addToDailyPlan").mockResolvedValue({ note: note("daily", "r2"), changed: ["k"], already: [], previousBody: "" });
      renderToday({ onNotice: vi.fn() });
      chooseSource("Keep in Touch");
      await cardAction("Ada Lovelace", "Add to Today's Plan");
      await waitFor(() => expect(add).toHaveBeenCalledWith(localDate(0), null, [{ kind: "link", reference: { version: 1, kind: "contact", id: "ada@example.com", contact: "ada" }, label: "Ada Lovelace" }]));
    });
  });

  describe("Write Email", () => {
    const noteTask = task("note:n:m1", { title: "Note chore", source: "note", noteSource: { noteId: "n", markerId: "m1", noteTitle: "Notes", conflicted: false } } as Partial<ThreadTask>);
    const openMenu = async (title: string) => { fireEvent.click(await screen.findByRole("button", { name: `Actions for ${title}` })); return screen.getByRole("menu"); };

    it("offers it on mail and standalone tasks, hands over the task, and leaves note tasks out", async () => {
      const standalone = task("memo", { title: "Send the contract" });
      const mail = task("mail", { title: "Answer Sam", threadId: "thread-1", sourceMessageId: "m-1", subjectSnapshot: "Budget" });
      vi.mocked(mailClient.listTasks).mockResolvedValue([standalone, mail, noteTask]);
      const onWriteEmail = vi.fn();
      renderToday({ onWriteEmail });
      await cardAction("Send the contract", "Write Email");
      expect(onWriteEmail).toHaveBeenLastCalledWith({ kind: "task", task: standalone });
      await cardAction("Answer Sam", "Write Email");
      expect(onWriteEmail).toHaveBeenLastCalledWith({ kind: "task", task: mail });
      expect(within(await openMenu("Note chore")).queryByRole("menuitem", { name: "Write Email" })).not.toBeInTheDocument();
    });

    it("offers it on a planned task and on a due commitment that is a task", async () => {
      const focus = task("focus", { title: "Review the contract" });
      const waiting = task("waiting", { threadId: "tracked", kind: "waiting_for", title: "Approval from Imani", dueKind: "date", dueValue: localDate(0) });
      vi.mocked(mailClient.listTasks).mockResolvedValue([focus, waiting]);
      vi.mocked(mailClient.dailyPlan).mockImplementation(async (date) => ({ ...emptyPlan(date), revision: "r1", items: [planItem("focus", { title: "Review the contract" })] }));
      const onWriteEmail = vi.fn();
      renderToday({ onWriteEmail });
      await cardAction("Review the contract", "Write Email");
      expect(onWriteEmail).toHaveBeenLastCalledWith({ kind: "task", task: focus });
      chooseSource("Commitments");
      await cardAction("Approval from Imani", "Write Email");
      expect(onWriteEmail).toHaveBeenLastCalledWith({ kind: "task", task: waiting });
    });

    it("offers it on a check-in with the contact's address and nothing to link", async () => {
      vi.mocked(mailClient.listKeepInTouch).mockResolvedValue([contact("ada", "Ada Lovelace", daysFromNow(-3))]);
      const onWriteEmail = vi.fn();
      renderToday({ onWriteEmail });
      chooseSource("Keep in Touch");
      await cardAction("Ada Lovelace", "Write Email");
      expect(onWriteEmail).toHaveBeenCalledExactlyOnceWith({ kind: "contact", address: "ada@example.com" });
    });

    it("is not offered when the host cannot write mail", async () => {
      vi.mocked(mailClient.listTasks).mockResolvedValue([task("open", { title: "Open one" })]);
      renderToday();
      expect(within(await openMenu("Open one")).queryByRole("menuitem", { name: "Write Email" })).not.toBeInTheDocument();
    });
  });

  describe("Done by email", () => {
    const finished = (overrides: Partial<ThreadTask> = {}) => task("sent", {
      title: "Send the contract", status: "completed", completionSource: "user", completedAt: new Date().toISOString(),
      completedByEmail: { accountId: "you@example.com", subject: "The contract", sentAt: Date.now(), messageId: "m-sent" }, ...overrides,
    });

    it("names the email on a completed task's row and opens it when it is on this device", async () => {
      vi.mocked(mailClient.listTasks).mockResolvedValue([finished()]);
      const lookup = vi.spyOn(mailClient, "findCompletedMessage").mockResolvedValue({ threadId: "thread-9", messageId: "m-sent" });
      const onOpenMessage = vi.fn();
      renderToday({ onOpenMessage });
      const completed = within(await screen.findByRole("region", { name: "Done Today" }));
      expect(await completed.findByText("Done by email")).toBeInTheDocument();
      fireEvent.click(completed.getByRole("button", { name: "The contract" }));
      await waitFor(() => expect(onOpenMessage).toHaveBeenCalledWith("thread-9", "m-sent"));
      expect(lookup).toHaveBeenCalledWith(expect.objectContaining({ accountId: "you@example.com", messageId: "m-sent" }));
    });
  });

  describe("planSources tabs", () => {
    const candidate = (key: string, overrides: Partial<SourceCandidate> = {}): SourceCandidate => ({
      key, title: `Candidate ${key}`, reason: "starred", detail: null, accountId: "you@example.com", due: null, taskId: null, threadId: null,
      contactId: null, goal: null, plannedDays: [], openTasks: null, planned: false,
      action: { kind: "link", addition: { kind: "link", reference: { version: 1, kind: "task", id: key }, label: `Candidate ${key}` } }, ...overrides,
    });
    const saved = () => ({ note: note("daily", "r2"), changed: ["k"], already: [], previousBody: "" });
    beforeEach(() => { vi.spyOn(mailClient, "getDailyNote").mockResolvedValue(null); });
    /** Pages for one source, in order (the last repeats), and nothing for the others, such as Suggested. */
    const serve = (kind: PlanSourceKind, pages: PlanSourcePage[] | Error) => {
      const queue = Array.isArray(pages) ? [...pages] : null;
      return vi.mocked(mailClient.planSources).mockImplementation(async (_date, source) => {
        if (source !== kind) return { next: null, candidates: [] };
        if (!queue) throw pages;
        const page = queue.length > 1 ? queue.shift() : queue[0];
        if (!page) throw new Error("expected a plan source page");
        return page;
      });
    };

    const starredEmail = () => candidate("conversation", {
      title: "Review proposal", threadId: "thread",
      action: { kind: "taskForm", threadId: "thread", accountId: "you@example.com", messageId: "message" },
    });
    const completedEmail = () => task("email-task", {
      title: "Review proposal", threadId: "thread", sourceMessageId: "message",
      status: "completed", completedAt: new Date().toISOString(),
    });

    it("checks off starred mail directly into Done Today", async () => {
      serve("starredMail", [{ next: null, candidates: [starredEmail()] }, { next: null, candidates: [] }]);
      const onCreateTask = vi.fn();
      const create = vi.spyOn(mailClient, "createTask").mockResolvedValue(completedEmail());
      const changeStatus = vi.spyOn(mailClient, "setTaskStatus");
      const add = vi.spyOn(mailClient, "addToDailyPlan");
      const book = vi.spyOn(mailClient, "createCalendarEvent");
      const mutate = vi.spyOn(mailClient, "mutateThread");
      renderToday({ onCreateTask }); chooseSource("Emails");

      fireEvent.click(await screen.findByRole("checkbox", { name: "Mark Review proposal Done" }));
      const done = within(screen.getByRole("region", { name: "Done Today" }));
      expect(await done.findByRole("checkbox", { name: "Mark Review proposal Not Done" })).toBeChecked();
      expect(create).toHaveBeenCalledExactlyOnceWith({
        accountId: "you@example.com", threadId: "thread", sourceMessageId: "message",
        title: "Review proposal", subjectSnapshot: "Review proposal", kind: "action",
      }, { completed: true });
      expect(onCreateTask).not.toHaveBeenCalled();
      expect(changeStatus).not.toHaveBeenCalled();
      expect(add).not.toHaveBeenCalled();
      expect(book).not.toHaveBeenCalled();
      expect(mutate).not.toHaveBeenCalled();
      expect(inbox().queryByRole("checkbox", { name: "Mark Review proposal Done" })).not.toBeInTheDocument();
    });

    it("keeps a starred email available to retry if its completion fails", async () => {
      serve("starredMail", [{ next: null, candidates: [starredEmail()] }, { next: null, candidates: [] }]);
      let fail!: (error: Error) => void;
      const create = vi.spyOn(mailClient, "createTask")
        .mockImplementationOnce(() => new Promise<ThreadTask>((_resolve, reject) => { fail = reject; }))
        .mockResolvedValueOnce(completedEmail());
      const onNotice = vi.fn();
      renderToday({ onNotice }); chooseSource("Emails");

      const checkbox = await screen.findByRole("checkbox", { name: "Mark Review proposal Done" });
      fireEvent.click(checkbox);
      fireEvent.click(checkbox);
      expect(create).toHaveBeenCalledOnce();
      expect(checkbox).toBeDisabled();
      expect(screen.getByRole("button", { name: "Schedule: Review proposal" })).toBeDisabled();

      await act(async () => fail(new Error("Completion failed")));
      expect(onNotice).toHaveBeenCalledWith({ message: "Completion failed" });
      expect(checkbox).toBeEnabled();
      expect(checkbox).not.toBeChecked();
      const done = within(screen.getByRole("region", { name: "Done Today" }));
      expect(done.queryByRole("checkbox")).not.toBeInTheDocument();

      fireEvent.click(checkbox);
      expect(await done.findByRole("checkbox", { name: "Mark Review proposal Not Done" })).toBeChecked();
      expect(create).toHaveBeenCalledTimes(2);
    });

    it("reads starred mail for All and places conversations with existing tasks under Tasks", async () => {
      const sources = serve("starredMail", [{ next: null, candidates: [candidate("with-task", { title: "Contract review", taskId: "t1", threadId: "th1", detail: "Contract thread" }), candidate("planned", { title: "Already planned", planned: true, threadId: "th2" })] }]);
      const { onEditTask, onOpenThread } = renderToday();
      await screen.findByText("Contract review");
      expect(sources).toHaveBeenCalledWith(localDate(0), "starredMail", "you@example.com", null);
      expect(inbox().getByText("Contract thread")).toBeInTheDocument();
      expect(inbox().queryByText("In plan")).not.toBeInTheDocument();
      chooseSource("Emails");
      expect(inbox().queryByText("Contract review")).not.toBeInTheDocument();
      fireEvent.click(inbox().getByRole("button", { name: /^Already planned/ })); expect(onOpenThread).toHaveBeenCalledWith("th2");
      chooseSource("Tasks");
      vi.mocked(mailClient.listTasks).mockResolvedValue([task("t1", { title: "Contract review" })]);
      fireEvent.click(inbox().getByRole("button", { name: /^Contract review/ }));
      await waitFor(() => expect(onEditTask).toHaveBeenCalledWith(expect.objectContaining({ id: "t1" })));
    });

    it("adds a starred conversation's task only after the task form saves, and Cancel writes nothing", async () => {
      serve("starredMail", [{ next: null, candidates: [
        candidate("conv", { title: "Board deck", threadId: "th9", action: { kind: "taskForm", threadId: "th9", accountId: "you@example.com" } }),
      ] }]);
      const add = vi.spyOn(mailClient, "addToDailyPlan").mockResolvedValue(saved());
      const mutate = vi.spyOn(mailClient, "mutateThread");
      const mutateMany = vi.spyOn(mailClient, "mutateThreads");
      const onCreateTask = vi.fn().mockResolvedValueOnce(null).mockResolvedValueOnce(task("made", { title: "Send the board deck" }));
      const { onTasksChanged } = renderToday({ onCreateTask, onNotice: vi.fn() });
      chooseSource("Starred Mail");

      await cardAction("Board deck", "Add to Today's Plan");
      await waitFor(() => expect(onCreateTask).toHaveBeenCalledWith({ kind: "conversation", threadId: "th9", accountId: "you@example.com" }));
      await act(async () => {});
      expect(add).not.toHaveBeenCalled();
      expect(onTasksChanged).not.toHaveBeenCalled();

      await cardAction("Board deck", "Add to Today's Plan");
      await waitFor(() => expect(add).toHaveBeenCalledWith(localDate(0), null, [{ kind: "link", reference: { version: 1, kind: "task", id: "made" }, label: "Send the board deck" }]));
      expect(onTasksChanged).toHaveBeenCalled();
      // Adding never unstars or archives the conversation.
      expect(mutate).not.toHaveBeenCalled();
      expect(mutateMany).not.toHaveBeenCalled();
    });

    it("books a dropped starred conversation only after its task saves", async () => {
      vi.useFakeTimers({ toFake: ["Date"] });
      vi.setSystemTime(new Date(2026, 9, 28, 10, 7));
      try {
        serve("starredMail", [{ next: null, candidates: [
          candidate("conv", { title: "Board deck", threadId: "th9", action: { kind: "taskForm", threadId: "th9", accountId: "you@example.com" } }),
        ] }]);
        const create = vi.spyOn(mailClient, "createCalendarEvent").mockImplementation(async (request) => ({ id: "booked", accountId: request.accountId, calendarId: request.calendarId, title: request.title, allDay: false, start: request.start, end: request.end }));
        vi.spyOn(mailClient, "addToDailyPlan").mockResolvedValue(saved());
        const onCreateTask = vi.fn().mockResolvedValueOnce(null).mockResolvedValueOnce(task("made", { title: "Send the board deck" }));
        renderToday({ calendarConnected: true, calendarAccounts, workingHours, onCreateTask, onNotice: vi.fn() });
        chooseSource("Starred Mail");
        const card = (await screen.findByText("Board deck")).closest("article") as HTMLElement;
        const column = screen.getByRole("group", { name: "Day view" }).querySelector<HTMLElement>(".calendar-week-column")!;
        const drop = () => {
          document.elementFromPoint = vi.fn(() => column);
          fireEvent.pointerDown(card, { button: 0, pointerId: 4, clientX: 900, clientY: 10 });
          fireEvent.pointerMove(document.body, { pointerId: 4, clientX: 900, clientY: 14 * HOUR_HEIGHT });
          fireEvent.pointerUp(document.body, { pointerId: 4, clientX: 900, clientY: 14 * HOUR_HEIGHT });
        };
        drop();
        await waitFor(() => expect(onCreateTask).toHaveBeenCalledTimes(1));
        await act(async () => {});
        expect(create).not.toHaveBeenCalled();
        drop();
        await waitFor(() => expect(create).toHaveBeenCalledWith(expect.objectContaining({ title: "Send the board deck", sourceTaskId: "made", start: new Date(2026, 9, 28, 14).toISOString() })));
      } finally {
        vi.useRealTimers();
        Reflect.deleteProperty(document, "elementFromPoint");
      }
    });

    it("pages with Show More", async () => {
      const sources = serve("starredMail", [
        { next: "50", candidates: [candidate("one", { title: "First page" })] },
        { next: null, candidates: [candidate("two", { title: "Second page" })] },
      ]);
      renderToday();
      chooseSource("Starred Mail");
      fireEvent.click(await screen.findByRole("button", { name: "Show More" }));
      expect(await screen.findByText("Second page")).toBeInTheDocument();
      expect(screen.getByText("First page")).toBeInTheDocument();
      expect(sources).toHaveBeenLastCalledWith(localDate(0), "starredMail", "you@example.com", "50");
      expect(screen.queryByRole("button", { name: "Show More" })).not.toBeInTheDocument();
    });

    it("rereads every expanded email page on pull-to-refresh without changing the filter", async () => {
      let refreshed = false;
      const sources = vi.mocked(mailClient.planSources).mockImplementation(async (_date, source, _account, cursor) => {
        if (source !== "starredMail") return { candidates: [], next: null };
        return { candidates: [candidate(cursor ? "second" : "first", { title: `${cursor ? "Second" : "First"} ${refreshed ? "fresh" : "original"}` })], next: cursor ? null : "50" };
      });
      renderToday(); chooseSource("Emails");
      await screen.findByText("First original");
      fireEvent.click(screen.getByRole("button", { name: "Show More" }));
      await screen.findByText("Second original");
      refreshed = true;
      fireEvent.wheel(screen.getByRole("region", { name: "Today" }), { deltaY: -100 });
      await screen.findByText("Second fresh");
      expect(screen.getByText("First fresh")).toBeInTheDocument();
      expect(inbox().getByRole("tab", { name: "Emails" })).toHaveAttribute("aria-selected", "true");
      expect(sources.mock.calls.filter(([, source, , cursor]) => source === "starredMail" && cursor === "50")).toHaveLength(2);
      expect(screen.queryByRole("button", { name: "Show More" })).not.toBeInTheDocument();
    });

    it("shows existing goal tasks under Tasks", async () => {
      vi.mocked(mailClient.listTasks).mockResolvedValue([task("gt", { title: "Call Acme", goalId: "g1" })]);
      renderToday();
      chooseSource("Tasks");
      expect(await inbox().findByText("Call Acme")).toBeInTheDocument();
    });

    it("lists open note tasks from other notes for every account and opens their note", async () => {
      const addition = { kind: "link" as const, reference: { version: 1 as const, kind: "task" as const, id: "m1", note: "note-7" }, label: "Write the agenda" };
      const sources = serve("notes", [{ next: null, candidates: [
        candidate("nt", { title: "Write the agenda", reason: "noteTask", detail: "Team notes", accountId: null, taskId: "note:note-7:m1", action: { kind: "link", addition } }),
      ] }]);
      const add = vi.spyOn(mailClient, "addToDailyPlan").mockResolvedValue(saved());
      const onOpenNote = vi.fn();
      renderToday({ onOpenNote, onNotice: vi.fn() });
      chooseSource("Notes");
      await screen.findByText("Write the agenda");
      const region = within(inbox().getByRole("tabpanel"));
      expect(sources).toHaveBeenCalledWith(localDate(0), "notes", null, null);
      expect(region.getByText("Team notes")).toBeInTheDocument();
      fireEvent.click(region.getByRole("button", { name: /^Write the agenda/ }));
      expect(onOpenNote).toHaveBeenCalledWith("note-7");
      await cardAction("Write the agenda", "Add to Today's Plan");
      await waitFor(() => expect(add).toHaveBeenCalledWith(localDate(0), null, [addition]));
    });

    it("shows AI-origin note tasks only under From Meetings, and user note tasks under Tasks", async () => {
      const mineRef = { version: 1 as const, kind: "task" as const, id: "m1", note: "note-7" };
      const aiRef = { version: 1 as const, kind: "task" as const, id: "m-ai", note: "note-7" };
      serve("notes", [{ next: null, candidates: [
        candidate("mine", { key: planItemKey(mineRef), title: "Write the agenda", reason: "noteTask", detail: "Team notes", accountId: null, taskId: "note:note-7:m1", action: { kind: "link", addition: { kind: "link", reference: mineRef, label: "Write the agenda" } } }),
        candidate("ai", { key: planItemKey(aiRef), title: "Send the deck", reason: "noteTask", detail: "Team notes", accountId: null, taskId: "note:note-7:m-ai", origin: "ai", action: { kind: "link", addition: { kind: "link", reference: aiRef, label: "Send the deck" } } }),
      ] }]);
      renderToday();
      // All (the opening filter) and Tasks carry the user's task, never the AI one.
      expect(await inbox().findByText("Write the agenda")).toBeInTheDocument();
      expect(inbox().queryByText("Send the deck")).not.toBeInTheDocument();
      fireEvent.click(inbox().getByRole("tab", { name: "Tasks" }));
      expect(inbox().getByText("Write the agenda")).toBeInTheDocument();
      expect(inbox().queryByText("Send the deck")).not.toBeInTheDocument();
      fireEvent.click(inbox().getByRole("tab", { name: "From Meetings" }));
      expect(inbox().getByText("Send the deck")).toBeInTheDocument();
      expect(inbox().queryByText("Write the agenda")).not.toBeInTheDocument();
    });

    it("keeps a planned AI-origin note task on All and Tasks, out of From Meetings", async () => {
      const aiRef = { version: 1 as const, kind: "task" as const, id: "m-ai", note: "note-7" };
      const key = planItemKey(aiRef);
      serve("notes", [{ next: null, candidates: [
        candidate("ai", { key, title: "Send the deck", reason: "noteTask", detail: "Team notes", accountId: null, taskId: "note:note-7:m-ai", origin: "ai", planned: true, action: { kind: "link", addition: { kind: "link", reference: aiRef, label: "Send the deck" } } }),
      ] }]);
      vi.mocked(mailClient.dailyPlan).mockImplementation(async (date) => ({
        ...emptyPlan(date),
        items: [{ ...planItem("ai", { title: "Send the deck", kind: "noteTask", taskId: "note:note-7:m-ai", reference: aiRef, accountId: null }), key }],
      }));
      renderToday();
      expect(await inbox().findByText("Send the deck")).toBeInTheDocument();
      fireEvent.click(inbox().getByRole("tab", { name: "Tasks" }));
      expect(inbox().getByText("Send the deck")).toBeInTheDocument();
      fireEvent.click(inbox().getByRole("tab", { name: "From Meetings" }));
      expect(inbox().queryByText("Send the deck")).not.toBeInTheDocument();
    });

    it("says when a source can't be read", async () => {
      serve("notes", new Error("Database is locked"));
      renderToday();
      chooseSource("Goals");
      expect(await within(inbox().getByRole("tabpanel")).findByRole("alert")).toHaveTextContent("Database is locked");
    });
  });

  describe("Suggested and the empty-source fallback", () => {
    const saved = () => ({ note: note("daily", "r2"), changed: ["k"], already: [], previousBody: "" });
    beforeEach(() => { vi.spyOn(mailClient, "getDailyNote").mockResolvedValue(null); });

    it("opens on All with real task and contact sources rather than a Suggested proxy", async () => {
      vi.mocked(mailClient.listTasks).mockResolvedValue([task("late", { title: "Send the invoice", dueKind: "date", dueValue: localDate(-1) })]);
      vi.mocked(mailClient.listKeepInTouch).mockResolvedValue([contact("c-ada", "Ada Lovelace", daysFromNow(-2))]);
      const add = vi.spyOn(mailClient, "addToDailyPlan").mockResolvedValue(saved());
      const { onOpenContact } = renderToday({ onNotice: vi.fn() });
      expect(inbox().getByRole("tab", { name: "All" })).toHaveAttribute("aria-selected", "true");
      await screen.findByText("Ada Lovelace");
      expect(inbox().getByText("Send the invoice")).toBeInTheDocument();
      fireEvent.click(inbox().getByRole("button", { name: /^Ada Lovelace/ })); expect(onOpenContact).toHaveBeenCalledWith("c-ada");
      await cardAction("Send the invoice", "Add to Today's Plan");
      await waitFor(() => expect(add).toHaveBeenCalledWith(localDate(0), null, [{ kind: "link", reference: { version: 1, kind: "task", id: "late" }, label: "Send the invoice" }]));
    });

    it("turns a suggested promise into a task first, and leaves out promises dismissed on this device", async () => {
      const promise = (id: string, excerpt: string): OpenPromise => ({ thread: todayThread(`thread-${id}`, { subject: "Report", accountId: "you@example.com" }), messageId: id,
        sentAt: "2026-10-22T10:00:00Z", recipients: ["Jill <jill@example.org>"], excerpt });
      vi.spyOn(mailClient, "listOpenPromises").mockResolvedValue([promise("p1", "I'll send the report"), promise("p2", "Let me check")]);
      localStorage.clear();
      const created = task("made", { title: "I'll send the report" });
      vi.spyOn(mailClient, "createTask").mockResolvedValue(created);
      const add = vi.spyOn(mailClient, "addToDailyPlan").mockResolvedValue(saved());
      const { onEditTask } = renderToday({ onNotice: vi.fn() });
      chooseSource("You Said You Would");
      await cardAction("Let me check", "Dismiss");
      chooseSource("Suggested");
      const region = inbox();
      expect(region.queryByText("Let me check")).not.toBeInTheDocument();
      await cardAction("I'll send the report", "Add to Today's Plan");
      await waitFor(() => expect(add).toHaveBeenCalledWith(localDate(0), null, [{ kind: "link", reference: { version: 1, kind: "task", id: "made" }, label: "I'll send the report" }]));
      expect(onEditTask).toHaveBeenCalledWith(created);
    });

    it.each([null, "you@example.com"])("leaves the account out of sources with one mail account (%s)", async (accountId) => {
      mockMail([]);
      renderToday({ accountId });
      await screen.findByRole("region", { name: "Planning Inbox" });
      expect(document.querySelector(".today-source-scope")).not.toBeInTheDocument();
    });

    it("names the account beside the sources with several mail accounts", async () => {
      mockMail([]);
      renderToday({ accountId: "you@example.com", mailAccountCount: 2 });
      await screen.findByRole("region", { name: "Planning Inbox" });
      expect(document.querySelector(".today-source-scope")).toHaveTextContent("you@example.com");
    });

    it.each([3, 4])("lends all %i cards from the next source with no link", async (count) => {
      vi.mocked(mailClient.listTasks).mockResolvedValue(["a", "b", "c", "d"].slice(0, count).map((id) => task(id, { dueKind: "date", dueValue: localDate(-1) })));
      renderToday();
      const panel = within(inbox().getByRole("tabpanel"));
      await panel.findByText("Task a");
      expect(panel.getAllByRole("article")).toHaveLength(count);
      expect(panel.queryByRole("button", { name: "Show More" })).not.toBeInTheDocument();
    });

    it("shows all five items without borrowed sections and keeps category empty states honest", async () => {
      vi.mocked(mailClient.listTasks).mockResolvedValue(["a", "b", "c", "d", "e"].map((id) => task(id, { dueKind: "date", dueValue: localDate(-1) })));
      renderToday(); await screen.findByText("Task a");
      expect(inbox().getAllByRole("article")).toHaveLength(5);
      expect(inbox().getByLabelText("5 unscheduled items")).toHaveTextContent("5");
      expect(inbox().queryByText(/^Meanwhile, from/)).not.toBeInTheDocument();
      expect(inbox().queryByText("Nothing to suggest right now.")).not.toBeInTheDocument();
      chooseSource("Tasks"); expect(inbox().getAllByRole("article")).toHaveLength(5);
      chooseSource("Emails"); await inbox().findByText("Nothing to schedule here.");
      expect(inbox().queryByText("Task a")).not.toBeInTheDocument();
      expect(inbox().queryByRole("heading", { name: "Overdue" })).not.toBeInTheDocument();
    });

    it("migrates a remembered source without lending items from another category", async () => {
      localStorage.setItem("threestrands.today.planSource", "promises");
      vi.mocked(mailClient.listKeepInTouch).mockResolvedValue([contact("ada", "Ada Lovelace", daysFromNow(-3))]);
      renderToday();
      expect(inbox().getByRole("tab", { name: "Emails" })).toHaveAttribute("aria-selected", "true");
      await inbox().findByText("Nothing to schedule here.");
      expect(inbox().queryByText("Ada Lovelace")).not.toBeInTheDocument();
      chooseSource("Contacts"); expect(inbox().getByText("Ada Lovelace")).toBeInTheDocument();
      cleanup(); vi.mocked(mailClient.listKeepInTouch).mockResolvedValue([]); renderToday();
      await inbox().findByText("No contacts with Keep in Touch reminders yet.");
      expect(inbox().queryByRole("article")).not.toBeInTheDocument();
      cleanup(); vi.mocked(mailClient.listKeepInTouch).mockResolvedValue([contact("grace", "Grace Hopper", daysFromNow(14))]); renderToday();
      await inbox().findByText("You're up to date with all keep in touch contact goals");
      expect(inbox().queryByRole("article")).not.toBeInTheDocument();
    });

    it("keeps every inbox filter directly reachable from the keyboard row", async () => {
      renderToday();
      const tabs = within(screen.getByRole("tablist", { name: "Planning Inbox Filters" })).getAllByRole("tab");
      const firstTab = tabs[0];
      expect(firstTab).toBeDefined();
      if (!firstTab) throw new Error("expected a tab");
      firstTab.focus(); fireEvent.keyDown(firstTab, { key: "End" });
      expect(inbox().getByRole("tab", { name: "Commitments" })).toHaveFocus();
      fireEvent.keyDown(document.activeElement!, { key: "ArrowLeft" });
      expect(inbox().getByRole("tab", { name: "Contacts" })).toHaveFocus();
      expect(screen.queryByRole("button", { name: "More Sources" })).not.toBeInTheDocument();
      expect(tabs).toHaveLength(6);
    });
  });

  describe("day view", () => {
    beforeEach(() => { vi.useFakeTimers({ toFake: ["Date"] }); vi.setSystemTime(new Date(2026, 9, 28, 10, 0)); });
    afterEach(() => { vi.useRealTimers(); });

    it("offers Record only on a meeting that is under way or starts within ten minutes", async () => {
      vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [
        event("soon", 8, { title: "Design sync" }),
        event("later", 120, { title: "Planning" }),
      ], errors: [] });
      const controller = recordingController();
      const onAddNote = vi.fn();
      render(<RecordingContext.Provider value={controller}><TodayWorkspace accountId="you@example.com" refreshKey="" taskRefreshKey={0} calendarConnected calendars={calendars}
        onOpenThread={vi.fn()} onOpenEvent={vi.fn()} onEditTask={vi.fn()} onTasksChanged={vi.fn()} onOpenCalendar={vi.fn()} onOpenContact={vi.fn()} onAddNote={onAddNote} /></RecordingContext.Provider>);
      const day = within(await screen.findByRole("group", { name: "Day view" }));
      fireEvent.click(await day.findByRole("button", { name: "Record: Design sync" }));
      expect(controller.start).toHaveBeenCalledWith({ eventRef: expect.objectContaining({ kind: "event", id: "soon", calendar: "primary" }), title: "Design sync" });
      expect(day.getByRole("button", { name: "Add Note: Design sync" })).toBeInTheDocument();
      expect(day.getByRole("button", { name: "Add Note: Planning" })).toBeInTheDocument();
      expect(day.queryByRole("button", { name: "Record: Planning" })).not.toBeInTheDocument();
    });

    it("opens events in Calendar and meeting notes from separate controls while keeping the planning inbox", async () => {
      vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [
        event("home", 0, { title: "Home", allDay: true, start: localDate(0), end: localDate(1), eventType: "workingLocation" }),
        event("next", 20, { title: "Design sync" }),
        event("later", 120, { title: "Planning" }),
      ], errors: [] });
      vi.spyOn(mailClient, "meetingReadiness").mockImplementation(async (references) => references.map((reference) => ({
        reference, eventAvailable: true, hasOccurrenceNote: reference.id === "next", priorOccurrencesWithNotes: 0, seriesNotes: 0, openCommitments: 0,
        candidateCommitments: 0, latestCorrespondenceAt: null, scopeRequired: false, followThrough: "notReviewed", unavailableSections: [], error: null })));
      const onAddNote = vi.fn();
      const { onOpenEvent } = renderToday({ calendarConnected: true, onAddNote });
      const day = within(await screen.findByRole("group", { name: "Day view" }));
      const sync = await day.findByRole("button", { name: /^Design sync/ });
      await waitFor(() => expect(sync).toHaveAccessibleDescription("Has notes"));
      expect(day.getByRole("button", { name: /^Planning/ })).toHaveAccessibleDescription("No notes yet");
      expect(day.queryByRole("button", { name: "Home, working location" })).not.toBeInTheDocument();
      fireEvent.click(sync);
      expect(onOpenEvent).toHaveBeenCalledWith(expect.objectContaining({ id: "next" }));
      fireEvent.click(day.getByRole("button", { name: "Add Note: Design sync" }));
      expect(onAddNote).toHaveBeenCalledExactlyOnceWith(expect.objectContaining({ id: "next" }));
      expect(screen.getByRole("region", { name: "Planning Inbox" })).toBeInTheDocument();
      expect(screen.queryByRole("group", { name: "Preparation" })).not.toBeInTheDocument();
      expect(sync).toHaveAttribute("aria-expanded", "false");
      expect(day.getByRole("button", { name: "Add Note: Design sync" }).closest("[data-calendar-event-trigger]")).toBeNull();

    });

    it("dims finished meetings and keeps invitations distinct without selecting a preparation panel", async () => {
      vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [
        event("benefits", -120, { title: "Benefits Review", responseStatus: "needsAction" }),
        event("skip", 60, { title: "Optional talk", responseStatus: "declined" }),
        event("next", 20, { title: "Design sync" }),
      ], errors: [] });
      vi.spyOn(mailClient, "meetingReadiness").mockResolvedValue([]);
      renderToday({ calendarConnected: true });
      const day = within(await screen.findByRole("group", { name: "Day view" }));
      const benefits = await day.findByRole("button", { name: /^Benefits Review/ });
      expect(benefits).toHaveAttribute("data-past", "true");
      expect(benefits).not.toHaveAttribute("data-selected");
      expect(benefits).toHaveAttribute("aria-expanded", "false");
      expect(day.getByRole("button", { name: /^Design sync/ })).not.toHaveAttribute("data-past");
      expect(day.getByRole("button", { name: /^Optional talk/ })).toHaveAttribute("data-response-status", "declined");

      const sync = within(screen.getByRole("group", { name: "Day view" })).getByRole("button", { name: /^Design sync/ });
      fireEvent.click(sync);
      expect(sync).not.toHaveAttribute("data-selected");
      // In Today, an unanswered invitation is filled, and only data-selected rings a block.
      const css = postcss.parse(readStylesheet("src/styles.css"));
      const rules = new Map<string, string>();
      css.walkRules(/^\.today-day-view \.calendar-schedule-event\[/, (rule) => { rules.set(rule.selector, rule.toString()); });
      expect(rules.get(".today-day-view .calendar-schedule-event[data-past=\"true\"]")).toContain("opacity: var(--opacity-dimmed)");
      expect(rules.get(".today-day-view .calendar-schedule-event[data-response-status=\"needsAction\"]")).toContain("color-mix");
      expect(rules.get(".today-day-view .calendar-schedule-event[data-selected=\"true\"]")).toContain("box-shadow");
    });

    it("shows a short meeting's time and its readiness marks at a glance", async () => {
      vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [event("ops", 30, { title: "Operations Team Meeting" })], errors: [] });
      vi.spyOn(mailClient, "meetingReadiness").mockImplementation(async (references) => references.map((reference) => ({
        reference, eventAvailable: true, hasOccurrenceNote: true, priorOccurrencesWithNotes: 0, seriesNotes: 0, openCommitments: 2,
        candidateCommitments: 0, latestCorrespondenceAt: null, scopeRequired: false, followThrough: "notReviewed", unavailableSections: [], error: null })));
      renderToday({ calendarConnected: true });
      const ops = await within(await screen.findByRole("group", { name: "Day view" })).findByRole("button", { name: /^Operations Team Meeting/ });
      expect(ops).toHaveTextContent(/Operations Team Meeting, 10:30\s?AM/i);
      await waitFor(() => expect(ops.querySelector(".calendar-event-mark")).not.toBeNull());
      expect(ops.querySelector(".calendar-event-mark")).toHaveTextContent("2");
      expect(ops.querySelector(".calendar-event-mark svg.lucide-notebook-pen")).not.toBeNull();
      expect(ops).toHaveAccessibleDescription(/Has notes · 2 open commitments/);
    });

    it("leaves mail out of meeting rows when there is no mail account, instead of asking to choose accounts", async () => {
      vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [event("next", 20, { title: "Design sync" })], errors: [] });
      vi.spyOn(mailClient, "meetingReadiness").mockImplementation(async (references) => references.map((reference) => ({
        reference, eventAvailable: true, hasOccurrenceNote: false, priorOccurrencesWithNotes: 0, seriesNotes: 0, openCommitments: 0,
        candidateCommitments: 0, latestCorrespondenceAt: null, scopeRequired: true, followThrough: "notReviewed", unavailableSections: [], error: null })));
      renderToday({ calendarConnected: true, accountId: null, mailAccounts: [], mailAccountCount: 0 });
      const day = within(await screen.findByRole("group", { name: "Day view" }));
      const sync = await day.findByRole("button", { name: /^Design sync/ });
      await waitFor(() => expect(sync).toHaveAccessibleDescription("No notes yet"));
      expect(sync).not.toHaveAccessibleDescription(/Choose mail accounts/);
      const agenda = within(screen.getByRole("region", { name: "Today's agenda" }));
      expect(await agenda.findByText(/No notes yet/)).toBeInTheDocument();
      expect(agenda.queryByText(/Choose mail accounts/)).not.toBeInTheDocument();
    });

    it("opens on the working day and sizes the grid to fit without shading time outside it", async () => {
      vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] });
      renderToday({ calendarConnected: true, workingHours });
      const day = await screen.findByRole("group", { name: "Day view" });
      expect(day).toHaveClass("today-day-view-working");
      expect(day.style.getPropertyValue("--today-day-view-grid-h")).toBe(`${8.5 * HOUR_HEIGHT}px`);
      // Ten o'clock is inside working hours, so the top is half an hour before now.
      expect(day.querySelector<HTMLElement>(".calendar-week-scroll")!.scrollTop).toBe(9.5 * HOUR_HEIGHT - DAY_VIEW_LABEL_ROOM_PX);
      expect(day.querySelector(".calendar-outside-hours")).toBeNull();
    });

    it("keeps its old opening and height without working hours", async () => {
      vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] });
      renderToday({ calendarConnected: true });
      const day = await screen.findByRole("group", { name: "Day view" });
      expect(day).not.toHaveClass("today-day-view-working");
      expect(day.querySelector(".calendar-outside-hours")).toBeNull();
    });

    it("prepares the day-view meeting in focus with p", async () => {
      vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [event("next", 20, { title: "Design sync" }), event("later", 120, { title: "Planning" })], errors: [] });
      vi.spyOn(mailClient, "meetingReadiness").mockResolvedValue([]);
      const prepareMeeting = vi.fn();
      renderToday({ calendarConnected: true, onAddNote: prepareMeeting });
      const planning = await within(screen.getByRole("group", { name: "Day view" })).findByRole("button", { name: /^Planning/ });
      planning.focus();
      act(() => runWorkspaceCommand("meetings.prepare"));
      expect(prepareMeeting).toHaveBeenLastCalledWith(expect.objectContaining({ id: "later" }));
    });

    it("keeps the agenda list in the page as the narrow-width fallback, and hides one or the other with a container query", async () => {
      vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [event("next", 20, { title: "Design sync" })], errors: [] });
      renderToday({ calendarConnected: true });
      const day = await screen.findByRole("group", { name: "Day view" });
      const agenda = screen.getByRole("region", { name: "Today's agenda" });
      expect(agenda.closest(".today-agenda-fallback")).not.toBeNull();
      expect(day.closest(".today-agenda-fallback")).toBeNull();
      // The fallback agenda's rows can't be dragged; its meetings keep Prepare and Add Note.
      expect(await within(agenda).findByText("Design sync")).toBeInTheDocument();

      const css = postcss.parse(readStylesheet("src/styles.css"));
      const hidden: string[] = [];
      const clipping: string[] = [];
      css.walkRules((rule) => rule.walkDecls("overflow", (declaration) => {
        if (rule.selectors.includes(".today-time") || rule.selectors.includes(".today-work")) clipping.push(`${rule.selector}:${declaration.value}`);
      }));
      expect(clipping).toEqual([".today-time:hidden"]);
      css.walkAtRules("container", (rule) => {
        if (!rule.params.startsWith("today ")) return;
        rule.walkRules((inner) => inner.walkDecls("display", (declaration) => { hidden.push(`${inner.selector}:${declaration.value}`); }));
      });
      expect(hidden).toEqual(expect.arrayContaining([".today-day-view:none", ".today-agenda-fallback:block"]));
      css.walkRules(".today-agenda-fallback", (rule) => rule.walkDecls("display", (declaration) => { if (rule.parent?.type === "root") expect(declaration.value).toBe("none"); }));
    });

    it("says when today's schedule can't be read and offers Try Again", async () => {
      const diagnostics = vi.spyOn(console, "error").mockImplementation(() => {});
      vi.spyOn(mailClient, "listScheduleEvents").mockRejectedValue(new Error("offline"));
      vi.spyOn(console, "warn").mockImplementation(() => {});
      renderToday({ calendarConnected: true });
      const day = within(await screen.findByRole("group", { name: "Day view" }));
      expect(await day.findByRole("alert")).toHaveTextContent("free time is unknown");
      expect(day.getByRole("button", { name: "Try Again" })).toBeInTheDocument();
      expect(diagnostics).toHaveBeenCalledWith("Calendar schedule load failed:", expect.objectContaining({ message: "offline" }));
    });
  });

  describe("booking", () => {
    beforeEach(() => { vi.useFakeTimers({ toFake: ["Date"] }); vi.setSystemTime(new Date(2026, 9, 28, 10, 7)); });
    afterEach(() => { vi.useRealTimers(); Reflect.deleteProperty(document, "elementFromPoint"); });

    const at = (hours: number, minutes = 0) => new Date(2026, 9, 28, hours, minutes);
    const created = (request: Parameters<typeof mailClient.createCalendarEvent>[0]): ScheduleEvent => ({
      id: "booked", accountId: request.accountId, calendarId: request.calendarId, title: request.title, allDay: false, start: request.start, end: request.end, sourceTaskId: request.sourceTaskId ?? null,
    });
    const withPlan = () => vi.mocked(mailClient.dailyPlan).mockImplementation(async (date) => ({ ...emptyPlan(date), revision: "r1", items: [
      planItem("focus", { title: "Review the contract" }),
      { ...planItem("memo", { title: "Draft the memo", kind: "newTask", taskId: "note:daily:2026-10-28:m1", accountId: null }), key: "memo" },
    ] }));

    async function dragOnto(card: HTMLElement, hours: number) {
      const column = screen.getByRole("group", { name: "Day view" }).querySelector<HTMLElement>(".calendar-week-column")!;
      document.elementFromPoint = vi.fn(() => column);
      fireEvent.pointerDown(card, { button: 0, pointerId: 3, clientX: 900, clientY: 10 });
      fireEvent.pointerMove(document.body, { pointerId: 3, clientX: 900, clientY: hours * HOUR_HEIGHT });
      fireEvent.pointerUp(document.body, { pointerId: 3, clientX: 900, clientY: hours * HOUR_HEIGHT });
    }

    it("books the next free half hour after now with Book, skipping busy time but not declined events", async () => {
      withPlan();
      vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ errors: [], events: [
        event("busy", 0, { title: "Standup", start: at(10, 0).toISOString(), end: at(10, 45).toISOString() }),
        event("no", 0, { title: "Skipped", start: at(10, 45).toISOString(), end: at(11, 30).toISOString(), responseStatus: "declined" }),
      ] });
      const create = vi.spyOn(mailClient, "createCalendarEvent").mockImplementation(async (request) => created(request));
      const remove = vi.spyOn(mailClient, "deleteCalendarEvent").mockResolvedValue();
      const onNotice = vi.fn();
      renderToday({ calendarConnected: true, calendarAccounts, workingHours, onNotice });
      await within(screen.getByRole("group", { name: "Day view" })).findByRole("button", { name: /^Standup/ });

      fireEvent.click(await screen.findByRole("button", { name: "Schedule: Draft the memo" }));
      await waitFor(() => expect(create).toHaveBeenCalledWith(expect.objectContaining({
        accountId: "cal@example.com", calendarId: "primary", title: "Draft the memo", start: at(10, 45).toISOString(), end: at(11, 15).toISOString(), sourceTaskId: "note:daily:2026-10-28:m1",
      })));
      await waitFor(() => expect(onNotice).toHaveBeenCalledWith(expect.objectContaining({ message: expect.stringMatching(/^Booked 10:45\s?am for “Draft the memo”$/) })));
      await act(async () => { await onNotice.mock.calls.at(-1)![0].undo(); });
      await waitFor(() => expect(remove).toHaveBeenCalledWith(expect.objectContaining({ id: "booked" })));
    });

    it("says free time is unknown without working hours rather than guessing", async () => {
      withPlan();
      const create = vi.spyOn(mailClient, "createCalendarEvent");
      const onNotice = vi.fn();
      renderToday({ calendarConnected: true, calendarAccounts, onNotice });
      await screen.findByRole("group", { name: "Day view" });
      await waitFor(() => expect(mailClient.listScheduleEvents).toHaveBeenCalled());
      fireEvent.click(await screen.findByRole("button", { name: "Schedule: Review the contract" }));
      await waitFor(() => expect(onNotice).toHaveBeenCalledWith({ message: "Today's calendar or working hours couldn't be read, so free time is unknown" }));
      expect(create).not.toHaveBeenCalled();
    });

    it("books a drop outside working hours where it lands, and says so", async () => {
      withPlan();
      vi.spyOn(mailClient, "createCalendarEvent").mockImplementation(async (request) => created(request));
      const onNotice = vi.fn();
      renderToday({ calendarConnected: true, calendarAccounts, workingHours, onNotice });
      const card = (await screen.findByText("Review the contract")).closest("article")!;
      await dragOnto(card as HTMLElement, 19);
      await waitFor(() => expect(onNotice).toHaveBeenCalledWith(expect.objectContaining({ message: expect.stringMatching(/^Booked 7:00\s?pm \(outside working hours\) for “Review the contract”$/) })));
    });

    it("says so when no free half hour is left today", async () => {
      withPlan();
      vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ errors: [], events: [
        event("all", 0, { title: "Offsite", start: at(10, 0).toISOString(), end: at(23, 59).toISOString() }),
      ] });
      const create = vi.spyOn(mailClient, "createCalendarEvent");
      const onNotice = vi.fn();
      renderToday({ calendarConnected: true, calendarAccounts, workingHours, onNotice });
      await within(screen.getByRole("group", { name: "Day view" })).findByRole("button", { name: /^Offsite/ });
      fireEvent.click(await screen.findByRole("button", { name: "Schedule: Review the contract" }));
      await waitFor(() => expect(onNotice).toHaveBeenCalledWith({ message: "No free half hour is left in today's working hours" }));
      expect(create).not.toHaveBeenCalled();
    });

    it("books a plan card dropped on the day view at the drop", async () => {
      withPlan();
      const create = vi.spyOn(mailClient, "createCalendarEvent").mockImplementation(async (request) => created(request));
      const add = vi.spyOn(mailClient, "addToDailyPlan");
      const onNotice = vi.fn();
      renderToday({ calendarConnected: true, calendarAccounts, workingHours, onNotice });
      const card = (await screen.findByText("Review the contract")).closest("article")!;
      await dragOnto(card as HTMLElement, 14);
      await waitFor(() => expect(create).toHaveBeenCalledWith(expect.objectContaining({ title: "Review the contract", start: at(14).toISOString(), sourceTaskId: "focus" })));
      expect(add).not.toHaveBeenCalled();
      await waitFor(() => expect(onNotice).toHaveBeenCalledWith(expect.objectContaining({ message: expect.stringMatching(/^Booked 2:00\s?pm for “Review the contract”$/) })));
    });

    it("books a source card dropped on the day view and adds it to the plan", async () => {
      vi.mocked(mailClient.listTasks).mockResolvedValue([task("late", { title: "Late task", dueKind: "date", dueValue: localDate(-1) })]);
      const create = vi.spyOn(mailClient, "createCalendarEvent").mockImplementation(async (request) => created(request));
      vi.spyOn(mailClient, "getDailyNote").mockResolvedValue(null);
      const add = vi.spyOn(mailClient, "addToDailyPlan").mockResolvedValue({ note: note("daily", "r2"), changed: ["k"], already: [], previousBody: "" });
      const onNotice = vi.fn();
      renderToday({ calendarConnected: true, calendarAccounts, workingHours, onNotice });
      const card = (await screen.findByText("Late task")).closest("article")!;
      await dragOnto(card as HTMLElement, 15);
      await waitFor(() => expect(add).toHaveBeenCalledWith("2026-10-28", null, [{ kind: "link", reference: { version: 1, kind: "task", id: "late" }, label: "Late task" }]));
      const createOrder = create.mock.invocationCallOrder[0];
      const addOrder = add.mock.invocationCallOrder[0];
      if (createOrder === undefined || addOrder === undefined) throw new Error("expected call order");
      expect(createOrder).toBeLessThan(addOrder);
      expect(create).toHaveBeenCalledWith(expect.objectContaining({ start: at(15).toISOString(), sourceTaskId: "late" }));
      await waitFor(() => expect(onNotice).toHaveBeenCalledWith(expect.objectContaining({ message: expect.stringMatching(/^Booked 3:00\s?pm for “Late task” and added it to today's plan$/) })));
    });

    describe("dragging onto the schedule", () => {
      const chip = () => document.querySelector<HTMLElement>(".task-drag-chip");
      const move = (x: number, y: number) => fireEvent.pointerMove(document.body, { pointerId: 3, clientX: x, clientY: y });
      const cardFor = async (title: string) => (await screen.findByText(title)).closest("article")!;
      const columnPoint = () => { const column = screen.getByRole("group", { name: "Day view" }).querySelector<HTMLElement>(".calendar-week-column")!; document.elementFromPoint = vi.fn(() => column); };

      it("keeps the press from selecting text or dragging natively, except on a row's own controls", async () => {
        withPlan();
        renderToday({ calendarConnected: true, calendarAccounts, workingHours, onNotice: vi.fn() });
        const card = await cardFor("Review the contract");
        expect(card).toHaveClass("today-inbox-card-draggable");
        // fireEvent returns false when the event's default was prevented.
        expect(fireEvent.pointerDown(card.querySelector(".context-row-main")!, { button: 0, pointerId: 3 })).toBe(false);
        fireEvent.pointerUp(document.body, { pointerId: 3 });
        const schedule = within(card).getByRole("button", { name: "Schedule: Review the contract" });
        expect(fireEvent.pointerDown(schedule, { button: 0, pointerId: 4, clientX: 900, clientY: 10 })).toBe(true);
        move(900, 300);
        expect(chip()).toBeNull();
      });

      it("shows a chip with the item's title that follows the pointer, dims the row, and goes away on drop", async () => {
        withPlan();
        vi.spyOn(mailClient, "createCalendarEvent").mockImplementation(async (request) => created(request));
        renderToday({ calendarConnected: true, calendarAccounts, workingHours, onNotice: vi.fn() });
        const card = await cardFor("Review the contract");
        columnPoint();
        fireEvent.pointerDown(card, { button: 0, pointerId: 3, clientX: 900, clientY: 10 });
        expect(chip()).toBeNull();
        move(900, 200);
        expect(chip()).toHaveTextContent("Review the contract");
        expect(chip()!.style.transform).toBe("translate(900px, 200px)");
        expect(card).toHaveClass("today-inbox-card-dragging");
        expect(document.body).toHaveClass("task-block-dragging");
        move(950, 260);
        expect(chip()!.style.transform).toBe("translate(950px, 260px)");
        fireEvent.pointerUp(document.body, { pointerId: 3, clientX: 950, clientY: 260 });
        expect(chip()).toBeNull();
        expect(card).not.toHaveClass("today-inbox-card-dragging");
        expect(document.body).not.toHaveClass("task-block-dragging");
      });

      it("cancels with Escape: nothing is booked and the chip goes away", async () => {
        withPlan();
        const create = vi.spyOn(mailClient, "createCalendarEvent");
        renderToday({ calendarConnected: true, calendarAccounts, workingHours, onNotice: vi.fn() });
        const card = await cardFor("Review the contract");
        columnPoint();
        fireEvent.pointerDown(card, { button: 0, pointerId: 3, clientX: 900, clientY: 10 });
        move(900, 200);
        expect(chip()).not.toBeNull();
        fireEvent.keyDown(document.body, { key: "Escape" });
        expect(chip()).toBeNull();
        fireEvent.pointerUp(document.body, { pointerId: 3, clientX: 900, clientY: 200 });
        expect(create).not.toHaveBeenCalled();
      });

      it("books on a future day the schedule shows, naming the day, without adding to today's plan", async () => {
        vi.mocked(mailClient.listTasks).mockResolvedValue([task("late", { title: "Late task", dueKind: "date", dueValue: localDate(-1) })]);
        const create = vi.spyOn(mailClient, "createCalendarEvent").mockImplementation(async (request) => created(request));
        vi.spyOn(mailClient, "getDailyNote").mockResolvedValue(null);
        const add = vi.spyOn(mailClient, "addToDailyPlan");
        const onNotice = vi.fn();
        renderToday({ calendarConnected: true, calendarAccounts, workingHours, onNotice });
        fireEvent.click(await screen.findByRole("button", { name: "Next Day" }));
        const card = await cardFor("Late task");
        expect(card).toHaveClass("today-inbox-card-draggable");
        await dragOnto(card as HTMLElement, 15);
        await waitFor(() => expect(create).toHaveBeenCalledWith(expect.objectContaining({ title: "Late task", start: new Date(2026, 9, 29, 15).toISOString(), sourceTaskId: "late" })));
        await waitFor(() => expect(onNotice).toHaveBeenCalledWith(expect.objectContaining({ message: expect.stringMatching(/^Booked 3:00\s?pm on Thu, Oct 29 for “Late task”$/) })));
        expect(add).not.toHaveBeenCalled();
      });

      it("books a plan item on a future day with the day named", async () => {
        withPlan();
        const create = vi.spyOn(mailClient, "createCalendarEvent").mockImplementation(async (request) => created(request));
        const onNotice = vi.fn();
        renderToday({ calendarConnected: true, calendarAccounts, workingHours, onNotice });
        fireEvent.click(await screen.findByRole("button", { name: "Next Day" }));
        await dragOnto(await cardFor("Review the contract") as HTMLElement, 9);
        await waitFor(() => expect(create).toHaveBeenCalledWith(expect.objectContaining({ start: new Date(2026, 9, 29, 9).toISOString() })));
        await waitFor(() => expect(onNotice).toHaveBeenCalledWith(expect.objectContaining({ message: expect.stringMatching(/^Booked 9:00\s?am on Thu, Oct 29 for “Review the contract”$/) })));
      });

      it("does not drag while the schedule shows a past day, and shows no grab cursor there", async () => {
        withPlan();
        const create = vi.spyOn(mailClient, "createCalendarEvent");
        renderToday({ calendarConnected: true, calendarAccounts, workingHours, onNotice: vi.fn() });
        fireEvent.click(await screen.findByRole("button", { name: "Previous Day" }));
        const card = await cardFor("Review the contract");
        expect(card).not.toHaveClass("today-inbox-card-draggable");
        columnPoint();
        expect(fireEvent.pointerDown(card.querySelector(".context-row-main")!, { button: 0, pointerId: 3, clientX: 900, clientY: 10 })).toBe(true);
        move(900, 300);
        expect(chip()).toBeNull();
        fireEvent.pointerUp(document.body, { pointerId: 3, clientX: 900, clientY: 300 });
        expect(create).not.toHaveBeenCalled();
      });
    });

    it("keeps the booking and says so with Open Note when the plan refuses the item", async () => {
      vi.mocked(mailClient.listTasks).mockResolvedValue([task("late", { title: "Late task", dueKind: "date", dueValue: localDate(-1) })]);
      vi.spyOn(mailClient, "createCalendarEvent").mockImplementation(async (request) => created(request));
      const remove = vi.spyOn(mailClient, "deleteCalendarEvent").mockResolvedValue();
      vi.spyOn(mailClient, "getDailyNote").mockResolvedValue(null);
      vi.spyOn(mailClient, "addToDailyPlan").mockRejectedValue(new Error("That day's note changed. Open it before changing the plan."));
      const onNotice = vi.fn();
      const onOpenNote = vi.fn();
      renderToday({ calendarConnected: true, calendarAccounts, onNotice, onOpenNote });
      const card = (await screen.findByText("Late task")).closest("article")!;
      await dragOnto(card as HTMLElement, 15);
      await waitFor(() => expect(onNotice).toHaveBeenCalledWith(expect.objectContaining({ message: expect.stringMatching(/^Booked 3:00\s?pm for “Late task”, but it couldn't be added to today's plan/) })));
      expect(remove).not.toHaveBeenCalled();
      onNotice.mock.calls.at(-1)![0].action.run();
      expect(onOpenNote).toHaveBeenCalledWith("daily:2026-10-28");
    });

    it("keeps scheduled contacts on the calendar after reopening and returns one inbox card on Undo", async () => {
      const reference = { version: 1 as const, kind: "contact" as const, id: "ada@example.com", contact: "ada" };
      const key = planItemKey(reference);
      vi.mocked(mailClient.dailyPlan).mockImplementation(async (date) => ({ ...emptyPlan(date), revision: "r1", items: [planItem("ada", { key, reference, title: "Ada Lovelace", kind: "contact", contactId: "ada", taskId: null, accountId: null })] }));
      vi.mocked(mailClient.listKeepInTouch).mockResolvedValue([contact("ada", "Ada Lovelace", daysFromNow(-3))]);
      let stored: ScheduleEvent[] = [event("unrelated", 120, { title: "Check in with Ada Lovelace" })];
      vi.mocked(mailClient.listScheduleEvents).mockImplementation(async () => ({ events: [...stored], errors: [] }));
      const create = vi.spyOn(mailClient, "createCalendarEvent").mockImplementation(async (request) => {
        const result = { ...created(request), sourcePlanKey: request.sourcePlanKey };
        stored.push(result); return result;
      });
      vi.spyOn(mailClient, "deleteCalendarEvent").mockImplementation(async (event) => { stored = stored.filter((candidate) => candidate.id !== event.id); });
      const onNotice = vi.fn();
      renderToday({ calendarConnected: true, calendarAccounts, workingHours, onNotice });
      await within(screen.getByRole("group", { name: "Day view" })).findByRole("button", { name: /^Check in with Ada/ });
      // An unrelated event with the same name is not a source identity.
      expect(inbox().getAllByText("Ada Lovelace")).toHaveLength(1);
      fireEvent.click(inbox().getByRole("button", { name: "Schedule: Ada Lovelace" }));
      await waitFor(() => expect(create).toHaveBeenCalledWith(expect.objectContaining({ sourcePlanKey: key })));
      await waitFor(() => expect(inbox().queryByText("Ada Lovelace")).not.toBeInTheDocument());
      const undo = onNotice.mock.calls.find(([notice]) => notice.undo)?.[0].undo;
      expect(undo).toBeTypeOf("function");
      cleanup(); clearScheduleCache();
      renderToday({ calendarConnected: true, calendarAccounts, workingHours, onNotice });
      await waitFor(() => expect(within(screen.getByRole("group", { name: "Day view" })).getAllByRole("button", { name: /^Check in with Ada/ })).toHaveLength(2));
      expect(inbox().queryByText("Ada Lovelace")).not.toBeInTheDocument();
      await act(async () => { await undo(); });
      await waitFor(() => expect(inbox().getAllByText("Ada Lovelace")).toHaveLength(1));
      const firstCreate = create.mock.calls[0];
      expect(firstCreate).toBeDefined();
      if (!firstCreate) throw new Error("expected create call");
      expect(firstCreate[0]).not.toHaveProperty("sourceTaskId");
    });

    it("books a dropped check-in as an event of its own, with no task", async () => {
      vi.spyOn(mailClient, "listKeepInTouch").mockResolvedValue([contact("ada", "Ada Lovelace", daysFromNow(-3))]);
      const create = vi.spyOn(mailClient, "createCalendarEvent").mockImplementation(async (request) => created(request));
      vi.spyOn(mailClient, "getDailyNote").mockResolvedValue(null);
      vi.spyOn(mailClient, "addToDailyPlan").mockResolvedValue({ note: note("daily", "r2"), changed: ["k"], already: [], previousBody: "" });
      renderToday({ calendarConnected: true, calendarAccounts, onNotice: vi.fn() });
      chooseSource("Keep in Touch");
      const card = (await screen.findByText("Ada Lovelace")).closest(".context-row")!;
      await dragOnto(card as HTMLElement, 16);
      await waitFor(() => expect(create).toHaveBeenCalledWith(expect.objectContaining({ title: "Check in with Ada Lovelace", start: at(16).toISOString() })));
      const firstCreate = create.mock.calls[0];
      expect(firstCreate).toBeDefined();
      if (!firstCreate) throw new Error("expected create call");
      expect(firstCreate[0]).not.toHaveProperty("sourceTaskId");
    });
  });

  describe("Done card", () => {
    const local = (day: number, hours: number, minutes = 0) => new Date(2026, 10, day, hours, minutes).toISOString();
    const done = () => within(screen.getByRole("region", { name: /^Done/ }));
    const sentIn = (id: string, lastSentAt: string, overrides: Partial<SentInRange> = {}): SentInRange => ({ thread: todayThread(id, { subject: `Sent ${id}`, accountId: "you@example.com" }), lastSentAt, sentCount: 1, recipients: ["Jill <jill@example.org>"], ...overrides });
    const created = (id: string, at: string): DoneNote => ({ id, title: `Note ${id}`, preview: `About ${id}`, at, edited: false });

    it("sits under the Planning Inbox and lists today's tasks, sent mail and new notes newest first with their times", async () => {
      vi.mocked(mailClient.listTasks).mockResolvedValue([
        task("early", { status: "completed", completedAt: local(17, 8, 5) }),
        task("mail-task", { status: "completed", completedAt: local(17, 9, 40), threadId: "t1" }),
        task("yesterday", { status: "completed", completedAt: local(16, 23, 59) }),
        task("elsewhere", { accountId: "other@example.com", status: "completed", completedAt: local(17, 9) }),
      ]);
      vi.mocked(mailClient.listSentBetween).mockResolvedValue([sentIn("m1", local(17, 9, 55))]);
      vi.mocked(mailClient.listNotesDoneBetween).mockResolvedValue([created("n1", local(17, 7, 30))]);
      const onOpenNote = vi.fn();
      const { onOpenThread, onEditTask } = renderToday({ onOpenNote });
      const card = screen.getByRole("region", { name: "Done Today" });
      expect(screen.getByRole("region", { name: "Planning Inbox" }).compareDocumentPosition(card) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
      expect(await within(card).findByRole("button", { name: /^Sent m1/ })).toHaveTextContent("Jill");
      // Order, times, the summary line and the filters' rules belong to DoneCard.test.tsx; this is which rows reach it.
      const titles = within(card).getAllByRole("button").filter((button) => button.classList.contains("context-row-main")).map((button) => button.querySelector("strong")?.textContent);
      expect([...titles].sort()).toEqual(["Note n1", "Sent m1", "Task early", "Task mail-task"]);
      expect(mailClient.listSentBetween).toHaveBeenCalledWith("you@example.com", local(17, 0), local(18, 0));
      expect(mailClient.listNotesDoneBetween).toHaveBeenCalledWith(local(17, 0), local(18, 0), expect.any(Number));
      fireEvent.click(within(card).getByRole("button", { name: /^Sent m1/ }));
      expect(onOpenThread).toHaveBeenCalledWith("m1");
      fireEvent.click(within(card).getByRole("button", { name: /^Note n1/ }));
      expect(onOpenNote).toHaveBeenCalledWith("n1");
      fireEvent.click(within(card).getByRole("button", { name: /^Task early/ }));
      expect(onEditTask).toHaveBeenCalledWith(expect.objectContaining({ id: "early" }));
      // A task that came from mail is still a task; Emails means mail the user sent.
      fireEvent.click(within(card).getByRole("tab", { name: "Tasks" }));
      expect(within(card).getByRole("button", { name: /^Task mail-task/ })).toBeInTheDocument();
      expect(within(card).queryByRole("button", { name: /^Sent m1/ })).not.toBeInTheDocument();
      fireEvent.click(within(card).getByRole("tab", { name: "Emails" }));
      expect(within(card).queryByRole("button", { name: /^Task mail-task/ })).not.toBeInTheDocument();
      expect(within(card).getByRole("button", { name: /^Sent m1/ })).toBeInTheDocument();
    });

    it("lists meetings set up today, whatever day they are on, and opens the event", async () => {
      const meeting = (id: string, overrides: Partial<CreatedScheduleEvent> = {}): CreatedScheduleEvent => ({
        id: `primary:${id}`, uid: `${id}@google.com`, accountId: "you@example.com", calendarId: "primary", title: `Meeting ${id}`,
        start: local(24, 10), end: local(24, 11), allDay: false, attendees: ["ana@example.org", "ben@example.org"], attendeeNames: { "ana@example.org": "Ana Diaz" }, created: local(17, 9, 15), ...overrides,
      });
      vi.mocked(mailClient.listEventsCreatedBetween).mockResolvedValue({ events: [
        meeting("later"),
        meeting("trip", { allDay: true, start: "2026-12-02", end: "2026-12-03", attendees: ["cy@example.org"], created: local(17, 8) }),
        meeting("other-calendar", { accountId: "other@example.com" }),
      ], errors: [] });
      const onOpenEvent = vi.fn();
      renderToday({ onOpenEvent });
      const card = screen.getByRole("region", { name: "Done Today" });
      const row = await within(card).findByRole("button", { name: /^Meeting later/ });
      const expectedDate = new Intl.DateTimeFormat(undefined, { weekday: "short", month: "short", day: "numeric" }).format(new Date(local(24, 10)));
      expect(row).toHaveTextContent(`${expectedDate} · ${formatClockTime(new Date(local(24, 10))).replace(/\s/g, " ")} · Ana Diaz, ben@example.org`);
      expect(row).toHaveTextContent(formatClockTime(new Date(local(17, 9, 15))).replace(/\s/g, " "));
      const trip = within(card).getByRole("button", { name: /^Meeting trip/ });
      expect(trip).toHaveTextContent("Dec 2 · cy@example.org");
      expect(mailClient.listEventsCreatedBetween).toHaveBeenCalledWith(local(17, 0), local(18, 0), expect.any(String));
      expect(within(card).getByText("2 meetings")).toBeInTheDocument();
      fireEvent.click(within(card).getByRole("tab", { name: "Meetings" }));
      expect(within(card).getByRole("button", { name: /^Meeting later/ })).toBeInTheDocument();
      fireEvent.click(within(card).getByRole("button", { name: /^Meeting later/ }));
      expect(onOpenEvent).toHaveBeenCalledWith(expect.objectContaining({ id: "primary:later" }));
    });

    it("keeps the other sources when the calendar fails, with the error on Meetings", async () => {
      vi.mocked(mailClient.listEventsCreatedBetween).mockRejectedValue(new Error("Calendar is offline"));
      vi.mocked(mailClient.listNotesDoneBetween).mockResolvedValue([created("n1", local(17, 7))]);
      renderToday();
      expect(await done().findByRole("alert")).toHaveTextContent("Meetings: Calendar is offline");
      expect(done().getByRole("button", { name: /^Note n1/ })).toBeInTheDocument();
      fireEvent.click(done().getByRole("tab", { name: "Emails" }));
      expect(done().queryByRole("alert")).not.toBeInTheDocument();
    });

    it("labels a starred note edit with its saved time and opens the note", async () => {
      vi.mocked(mailClient.listNotesDoneBetween).mockResolvedValue([
        { ...created("star", local(17, 9, 45)), edited: true },
      ]);
      const onOpenNote = vi.fn();
      renderToday({ onOpenNote });
      const row = await done().findByRole("button", { name: /^Note star/ });
      expect(row).toHaveTextContent("Edited · About star");
      expect(row).toHaveTextContent(formatClockTime(new Date(local(17, 9, 45))).replace(/\s/g, " "));
      expect(done().getByText("1 note")).toBeInTheDocument();
      fireEvent.click(row);
      expect(onOpenNote).toHaveBeenCalledWith("star");
    });

    it("follows the schedule's day arrows: past days are named Done and load that day, future days have no card", async () => {
      vi.mocked(mailClient.listTasks).mockResolvedValue([
        task("today", { status: "completed", completedAt: local(17, 9) }),
        task("before", { status: "completed", completedAt: local(16, 15, 20) }),
      ]);
      vi.mocked(mailClient.listSentBetween).mockImplementation(async (_account, start) => start === local(16, 0) ? [sentIn("old", local(16, 16))] : []);
      vi.mocked(mailClient.listNotesDoneBetween).mockImplementation(async (start) => start === local(16, 0) ? [created("old", local(16, 12))] : []);
      renderToday({ calendarConnected: true });
      await screen.findByRole("checkbox", { name: "Mark Task today Not Done" });
      fireEvent.click(screen.getByRole("button", { name: "Previous Day" }));
      const card = await screen.findByRole("region", { name: "Done" });
      expect(screen.queryByRole("region", { name: "Done Today" })).not.toBeInTheDocument();
      expect(await within(card).findByRole("button", { name: /^Sent old/ })).toBeInTheDocument();
      expect(within(card).getByRole("checkbox", { name: "Mark Task before Not Done" })).toBeChecked();
      expect(within(card).getByRole("button", { name: /^Note old/ })).toBeInTheDocument();
      expect(within(card).queryByText("Task today")).not.toBeInTheDocument();
      fireEvent.click(screen.getByRole("button", { name: "Today" }));
      expect(await screen.findByRole("region", { name: "Done Today" })).toBeInTheDocument();
      expect(screen.getByRole("checkbox", { name: "Mark Task today Not Done" })).toBeChecked();
      fireEvent.click(screen.getByRole("button", { name: "Next Day" }));
      await waitFor(() => panelHeading("Agenda"));
      expect(screen.queryByRole("region", { name: /^Done/ })).not.toBeInTheDocument();
      const calls = vi.mocked(mailClient.listSentBetween).mock.calls.length;
      expect(vi.mocked(mailClient.listSentBetween).mock.calls.some(([, start]) => start === local(18, 0))).toBe(false);
      expect(vi.mocked(mailClient.listSentBetween)).toHaveBeenCalledTimes(calls);
    });

    it("reopens a past day's task from the card, and never lists today's plan items on another day", async () => {
      vi.mocked(mailClient.listTasks).mockResolvedValue([task("before", { status: "completed", completedAt: local(16, 15, 20) })]);
      vi.mocked(mailClient.dailyPlan).mockImplementation(async (date) => ({ ...emptyPlan(date), items: [planItem("planned", { state: "done" })] }));
      const setTaskStatus = vi.spyOn(mailClient, "setTaskStatus").mockResolvedValue(task("before", { status: "open" }));
      renderToday({ calendarConnected: true });
      expect(await screen.findByRole("button", { name: /^Task planned/ })).toBeInTheDocument();
      fireEvent.click(screen.getByRole("button", { name: "Previous Day" }));
      const card = await screen.findByRole("region", { name: "Done" });
      expect(within(card).queryByText("Task planned")).not.toBeInTheDocument();
      fireEvent.click(await within(card).findByRole("checkbox", { name: "Mark Task before Not Done" }));
      await waitFor(() => expect(setTaskStatus).toHaveBeenCalledWith("before", "open"));
      expect(await within(screen.getByRole("region", { name: "Done" })).findByText("Nothing recorded")).toBeInTheDocument();
    });

    it("lists today's plan items marked done after the timed rows, once", async () => {
      vi.mocked(mailClient.listTasks).mockResolvedValue([task("both", { status: "completed", completedAt: local(17, 9) })]);
      vi.mocked(mailClient.dailyPlan).mockImplementation(async (date) => ({ ...emptyPlan(date), items: [planItem("both", { state: "done" }), planItem("solo", { state: "done", title: "Solo plan item", taskId: null })] }));
      renderToday();
      await screen.findByRole("button", { name: /^Solo plan item/ });
      const titles = done().getAllByRole("button").map((button) => button.querySelector("strong")?.textContent).filter(Boolean);
      expect(titles).toEqual(["Task both", "Solo plan item"]);
    });

    it("keeps the other sources when one fails, and names the failed one", async () => {
      vi.mocked(mailClient.listTasks).mockResolvedValue([task("fine", { status: "completed", completedAt: local(17, 9) })]);
      vi.mocked(mailClient.listSentBetween).mockRejectedValue(new Error("Mail is offline"));
      vi.mocked(mailClient.listNotesDoneBetween).mockResolvedValue([created("n1", local(17, 7))]);
      renderToday();
      const alert = await within(screen.getByRole("region", { name: "Done Today" })).findByRole("alert");
      expect(alert).toHaveTextContent("Sent mail: Mail is offline");
      expect(done().getByRole("button", { name: /^Task fine/ })).toBeInTheDocument();
      expect(done().getByRole("button", { name: /^Note n1/ })).toBeInTheDocument();
    });

    it("ignores a slow answer for a day the schedule has left", async () => {
      let answerPast!: (items: SentInRange[]) => void;
      vi.mocked(mailClient.listSentBetween).mockImplementation((_account, start) => start === local(16, 0)
        ? new Promise((resolve) => { answerPast = resolve; }) : Promise.resolve([sentIn("today-mail", local(17, 9))]));
      renderToday({ calendarConnected: true });
      await screen.findByRole("button", { name: /^Sent today-mail/ });
      fireEvent.click(screen.getByRole("button", { name: "Previous Day" }));
      await waitFor(() => expect(answerPast).toBeDefined());
      fireEvent.click(screen.getByRole("button", { name: "Today" }));
      await screen.findByRole("button", { name: /^Sent today-mail/ });
      await act(async () => { answerPast([sentIn("stale", local(16, 10))]); });
      expect(screen.queryByRole("button", { name: /^Sent stale/ })).not.toBeInTheDocument();
      expect(screen.getByRole("button", { name: /^Sent today-mail/ })).toBeInTheDocument();
    });

    it("reads sent mail for every account when none is selected, and again when mail syncs", async () => {
      const { rerenderToday } = renderToday({ accountId: null });
      await waitFor(() => expect(mailClient.listSentBetween).toHaveBeenCalledWith(undefined, local(17, 0), local(18, 0)));
      const before = vi.mocked(mailClient.listSentBetween).mock.calls.length;
      rerenderToday({ accountId: null, refreshKey: "synced" });
      await waitFor(() => expect(vi.mocked(mailClient.listSentBetween).mock.calls.length).toBeGreaterThan(before));
    });
  });

  describe("remembered day", () => {
    it("keeps the Agenda heading and navigation controls in place on every day", async () => {
      renderToday({ calendarConnected: true, calendarAccounts });
      const heading = panelHeading("Agenda");
      expect(heading.querySelector("svg")).toHaveAttribute("aria-hidden", "true");
      expect(heading.querySelector("svg")).toHaveAttribute("width", String(ICON_SIZE.md));
      const controls = screen.getByRole("group", { name: "Schedule Date" });
      const navigation = controls.parentElement!;
      const buttons = within(controls).getAllByRole("button");
      expect(buttons.map((button) => button.getAttribute("aria-label") ?? button.textContent)).toEqual(["Previous Day", "Today", "Next Day", "New Event"]);
      for (const [action, date, isToday] of [
        [null, "Tuesday, November 17, 2026", true],
        ["Next Day", "Wednesday, November 18, 2026", false],
        ["Today", "Tuesday, November 17, 2026", true],
        ["Previous Day", "Monday, November 16, 2026", false],
      ] as const) {
        if (action) fireEvent.click(within(controls).getByRole("button", { name: action }));
        expect(panelHeading("Agenda")).toBe(heading);
        expect(navigation.firstElementChild).toBe(controls);
        expect(within(controls).getAllByRole("button")).toEqual(buttons);
        const dateLabel = screen.getByText(date);
        expect(controls.nextElementSibling).toBe(dateLabel);
        expect(navigation.lastElementChild).toBe(screen.getByRole("button", { name: "Switch to Daily Note" }));
        expect(dateLabel.classList.contains("sr-only")).toBe(isToday);
      }
      await waitFor(() => expect(mailClient.listScheduleEvents).toHaveBeenCalled());
    });

    it("stores the picked day on this device, restores it when Today reopens, and forgets it when Today is chosen", async () => {
      renderToday({ calendarConnected: true });
      fireEvent.click(await screen.findByRole("button", { name: "Next Day" }));
      await waitFor(() => expect(panelHeading("Agenda")).toBeInTheDocument());
      expect(readDayChoice("2026-11-17")).toEqual({ chosenOn: "2026-11-17", day: "2026-11-18" });
      cleanup(); renderToday({ calendarConnected: true });
      await waitFor(() => expect(panelHeading("Agenda")).toBeInTheDocument());
      expect(screen.getByText("Wednesday, November 18, 2026")).toBeInTheDocument();
      fireEvent.click(screen.getByRole("button", { name: "Today" }));
      await waitFor(() => expect(panelHeading("Agenda")).toBeInTheDocument());
      expect(screen.getByText("Tuesday, November 17, 2026")).toHaveClass("sr-only");
      expect(localStorage.getItem(TODAY_DAY_KEY)).toBeNull();
    });

    it("ignores a choice made on an earlier day and a choice that cannot be read", async () => {
      localStorage.setItem(TODAY_DAY_KEY, JSON.stringify({ chosenOn: "2026-11-16", day: "2026-11-20" }));
      renderToday({ calendarConnected: true });
      await waitFor(() => expect(panelHeading("Agenda")).toBeInTheDocument());
      expect(screen.getByText("Tuesday, November 17, 2026")).toHaveClass("sr-only");
      cleanup();
      localStorage.setItem(TODAY_DAY_KEY, "{broken");
      renderToday({ calendarConnected: true });
      await waitFor(() => expect(panelHeading("Agenda")).toBeInTheDocument());
      expect(screen.getByText("Tuesday, November 17, 2026")).toHaveClass("sr-only");
    });

    it("shows the new today when the app stays open past midnight", async () => {
      vi.useFakeTimers({ toFake: ["Date", "setInterval", "clearInterval"] });
      vi.setSystemTime(new Date(2026, 10, 17, 23, 59));
      renderToday({ calendarConnected: true });
      fireEvent.click(await screen.findByRole("button", { name: "Previous Day" }));
      await waitFor(() => expect(panelHeading("Agenda")).toBeInTheDocument());
      expect(screen.getByText("Monday, November 16, 2026")).toBeInTheDocument();
      await act(async () => { vi.setSystemTime(new Date(2026, 10, 18, 0, 1)); vi.advanceTimersByTime(60_000); });
      await waitFor(() => expect(panelHeading("Agenda")).toBeInTheDocument());
      expect(screen.getByText("Wednesday, November 18, 2026")).toHaveClass("sr-only");
      expect(localStorage.getItem(TODAY_DAY_KEY)).toBeNull();
    });
  });

  describe("agenda", () => {
    // Events are placed minutes from now; near midnight they would spill into tomorrow.
    beforeEach(() => { vi.useFakeTimers({ toFake: ["Date"] }); vi.setSystemTime(new Date(2026, 9, 28, 10, 0)); });
    afterEach(() => { vi.useRealTimers(); });

    it("points to Settings instead of loading a schedule when no calendar is connected", async () => {
      renderToday({ calendarConnected: false, mailAccountCount: 2 });
      expect(within(screen.getByRole("region", { name: "Today's agenda" })).getByText(/Connect a calendar in Settings/)).toBeInTheDocument();
      expect(mailClient.listScheduleEvents).not.toHaveBeenCalled();
      // Without a calendar the header has nothing to say about the day beyond its date.
      await waitFor(() => expect(mailClient.listTasks).toHaveBeenCalled());
      expect(document.querySelector(".today-day-shape")).toBeNull();
    });

    it("names the account beside the sources it scopes", async () => {
      renderToday({ calendarConnected: true, mailAccountCount: 2 });
      await screen.findByRole("group", { name: "Day view" });
      // The plan and the day view cover every account.
      expect(document.querySelector(".today-header .eyebrow")).toHaveTextContent(/Wednesday, October 28/);
      for (const name of ["Suggested", "Also Due", "Tasks", "You Said You Would", "Starred Mail", "Goals"]) {
        chooseSource(name);
        expect(document.querySelector(".today-source-scope"), name).toHaveTextContent("you@example.com");
      }
      chooseSource("Contacts");
      expect(document.querySelector(".today-source-scope")).toBeNull();
      chooseSource("Tasks");
      expect(document.querySelector(".today-source-scope")).toHaveTextContent("you@example.com");
    });


    it("deduplicates calendar copies and dims declined events in the agenda", async () => {
      // The copy reuses the first event's times; two Date.now() reads can land a millisecond apart.
      const sync = event("work", 30, { title: "Sync", accountId: "cal@example.com" });
      vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ errors: [], events: [
        sync,
        { ...sync, id: "copy", responseStatus: "declined" },
        event("skip", 10, { title: "Optional talk", responseStatus: "declined" }),
      ] });
      renderToday({ calendarConnected: true });

      const agenda = screen.getByRole("region", { name: "Today's agenda" });
      expect(await within(agenda).findAllByText("Sync")).toHaveLength(1);
      expect(within(agenda).getByText("Optional talk").closest(".context-row")).toHaveClass("agenda-event-declined");
    });

    it("marks overlapping meetings, notes which is recorded", async () => {
      vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ errors: [], events: [
        event("cs", 5, { title: "CS Updates", description: "This session will be recorded." }),
        event("ramp", 5, { title: "Ramp AI deep dive" }),
        event("later", 40, { title: "Elder meeting" }),
      ] });
      renderToday({ calendarConnected: true });

      const agenda = await screen.findByRole("region", { name: "Today's agenda" });
      const cs = (await within(agenda).findByText("CS Updates")).closest(".context-row")!;
      expect(cs).toHaveClass("agenda-event-conflict");
      expect(within(cs as HTMLElement).getByText(/Overlaps Ramp AI deep dive · Recorded/)).toBeInTheDocument();
      expect(within(agenda).getByText("Elder meeting").closest(".context-row")).not.toHaveClass("agenda-event-conflict");
    });

    it("offers Add Note in the day grid and agenda", async () => {
      const next = event("next", 5, { title: "Design sync" });
      vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ errors: [], events: [next] });
      const onAddNote = vi.fn();
      renderToday({ calendarConnected: true, onAddNote });
      fireEvent.click(await within(screen.getByRole("group", { name: "Day view" })).findByRole("button", { name: "Add Note: Design sync" }));
      expect(onAddNote).toHaveBeenLastCalledWith(next);
      fireEvent.click(within(screen.getByRole("region", { name: "Today's agenda" })).getByRole("button", { name: "Add Note for Design sync" }));
      expect(onAddNote).toHaveBeenCalledTimes(2);
    });



    it("opens meeting notes from the agenda and keyboard without replacing the planning inbox", async () => {
      vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ errors: [], events: [
        event("past", -60, { title: "Done already" }),
        event("home", 0, { title: "Home", allDay: true, start: localDate(0), end: localDate(1), eventType: "workingLocation" }),
        event("next", 20, { title: "Design sync" }),
        event("later", 120, { title: "Planning" }),
      ] });
      const readiness = vi.spyOn(mailClient, "meetingReadiness").mockImplementation(async (references) => references.map((reference) => ({
        reference, eventAvailable: true, hasOccurrenceNote: false, priorOccurrencesWithNotes: reference.id === "later" ? 1 : 0, seriesNotes: 0, openCommitments: 0,
        candidateCommitments: 0, latestCorrespondenceAt: null, scopeRequired: false, followThrough: "notReviewed", unavailableSections: [], error: null })));
      const onAddNote = vi.fn();
      const { onOpenEvent } = renderToday({ calendarConnected: true, onAddNote });
      const agenda = within(await screen.findByRole("region", { name: "Today's agenda" }));
      expect(await agenda.findByText(/No notes yet · 1 earlier meeting with notes/)).toBeInTheDocument();
      await waitFor(() => expect(readiness).toHaveBeenCalled());
      expect(readiness.mock.calls.at(-1)![0].map((reference) => reference.id)).toEqual(["next", "later"]);
      expect(agenda.queryByRole("button", { name: "Prepare for Home" })).not.toBeInTheDocument();
      expect(agenda.queryByRole("button", { name: "Add Note for Home" })).not.toBeInTheDocument();
      expect(agenda.queryByRole("button", { name: /^Home/ })).not.toBeInTheDocument();
      fireEvent.click(agenda.getByRole("button", { name: /^Planning/ }));
      expect(onOpenEvent).toHaveBeenCalledWith(expect.objectContaining({ id: "later" }));
      fireEvent.click(agenda.getByRole("button", { name: "Prepare for Design sync" }));
      expect(onAddNote).toHaveBeenLastCalledWith(expect.objectContaining({ id: "next" }));
      act(() => runWorkspaceCommand("meetings.prepare"));
      expect(onAddNote).toHaveBeenCalledTimes(2);
      expect(screen.getByRole("region", { name: "Planning Inbox" })).toBeInTheDocument();
      expect(screen.getByRole("group", { name: "Day Planning" })).toBeInTheDocument();
      expect(screen.queryByRole("group", { name: "Preparation" })).not.toBeInTheDocument();
    });
  });

  describe("Today keyboard shortcuts", () => {
    const bindToday = (overrides: Partial<Parameters<typeof commandContext>[0]> = {}) => {
      const context = commandContext({ focusedPane: "today", ...overrides });
      renderHook(() => useShortcutHandler(context, (command) => { void command.run(context); }));
      return context;
    };

    it("returns to today on t without toggling Mail's schedule, and opens New Event on b and Shift+N", async () => {
      const toggleSchedule = vi.fn();
      renderToday({
        calendarConnected: true,
        calendarAccounts,
      });
      bindToday({ toggleSchedule });
      await screen.findByRole("group", { name: "Day view" });

      fireEvent.keyDown(document.body, { key: "=" });
      expect(readDayChoice(localDate(0))?.day).toBe(localDate(1));
      fireEvent.keyDown(document.body, { key: "t" });
      expect(readDayChoice(localDate(0))).toBeNull();
      expect(toggleSchedule).not.toHaveBeenCalled();
      expect(screen.getByRole("button", { name: "Today" })).toHaveAttribute("aria-keyshortcuts", "t");

      const newEventButton = screen.getByRole("button", { name: "New Event" });
      expect(newEventButton).toHaveAttribute("aria-keyshortcuts", "b");
      fireEvent.keyDown(document.body, { key: "b" });
      expect(await screen.findByRole("dialog", { name: "New Event" })).toBeInTheDocument();
      fireEvent.keyDown(screen.getByRole("dialog", { name: "New Event" }), { key: "Escape" });
      expect(screen.queryByRole("dialog", { name: "New Event" })).not.toBeInTheDocument();

      fireEvent.keyDown(document.body, { key: "N", shiftKey: true });
      expect(await screen.findByRole("dialog", { name: "New Event" })).toBeInTheDocument();
    });

    it("coordinates Planning Inbox selection with Tab to Daily Note, Enter, o, e, a, #, and d quick-add", async () => {
      vi.spyOn(mailClient, "getDailyNote").mockImplementation(async (date) => ({ ...note(`daily:${date}`), dailyDate: date, body: "Daily body" }));
      vi.spyOn(mailClient, "saveDailyNote").mockImplementation(async (date, body) => ({ saved: true, note: { ...note(`daily:${date}`, "v2"), dailyDate: date, body } }));
      vi.mocked(mailClient.listTasks).mockResolvedValue([
        task("t1", { title: "Review deck", threadId: "thread-1", sourceMessageId: "msg-1" }),
      ]);
      vi.spyOn(mailClient, "addToDailyPlan").mockResolvedValue({ note: note(`daily:${localDate(0)}`, "r2"), changed: ["k"], already: [], previousBody: "" });
      vi.spyOn(mailClient, "setTaskStatus").mockImplementation(async (id, status) => task(id, { title: "Review deck", status, completedAt: status === "completed" ? new Date().toISOString() : null }));

      const onOpenMessage = vi.fn();
      const onEditTask = vi.fn();
      const onNotice = vi.fn();
      renderToday({
        onOpenMessage,
        onEditTask,
        onNotice,
        mailAccounts: [{ email: "you@example.com" } as Account],
      });
      bindToday();

      await screen.findByText("Review deck");
      // j selects the first card; Enter opens the task editor and o opens its source message.
      fireEvent.keyDown(document.body, { key: "j" });
      const selectedCard = inbox().getByRole("article", { current: true });
      fireEvent.keyDown(selectedCard, { key: "Enter" });
      expect(onEditTask).toHaveBeenCalledWith(expect.objectContaining({ id: "t1" }));
      fireEvent.keyDown(selectedCard, { key: "o" });
      expect(onOpenMessage).toHaveBeenCalledWith("thread-1", "msg-1");

      // a adds the candidate to today's plan.
      await act(async () => { fireEvent.keyDown(selectedCard, { key: "a" }); });
      await waitFor(() => expect(mailClient.addToDailyPlan).toHaveBeenCalledOnce());

      // Tab to Daily Note clears Planning Inbox selection so Enter enters the Daily Note editor.
      fireEvent.keyDown(selectedCard, { key: "Tab" });
      expect(panelHeading("Daily Note")).toBeInTheDocument();
      expect(inbox().queryByRole("article", { current: true })).not.toBeInTheDocument();
      await waitFor(() => expect(screen.getByRole("textbox", { name: "Daily Note Text" })).not.toHaveAttribute("readonly"));
      fireEvent.keyDown(document.body, { key: "Enter" });
      expect(screen.getByRole("textbox", { name: "Daily Note Text" })).toHaveFocus();
      fireEvent.keyDown(screen.getByRole("textbox", { name: "Daily Note Text" }), { key: "Escape" });

      // While Daily Note is open, selecting a Planning Inbox item routes Enter to that item until Escape clears it.
      fireEvent.keyDown(document.activeElement!, { key: "j" });
      expect(inbox().getByRole("article", { current: true })).toHaveFocus();
      fireEvent.keyDown(document.activeElement!, { key: "Enter" });
      expect(onEditTask).toHaveBeenCalledTimes(2);
      fireEvent.keyDown(document.activeElement!, { key: "Escape" });
      expect(inbox().queryByRole("article", { current: true })).not.toBeInTheDocument();
      fireEvent.keyDown(document.body, { key: "Enter" });
      expect(screen.getByRole("textbox", { name: "Daily Note Text" })).toHaveFocus();
      fireEvent.keyDown(screen.getByRole("textbox", { name: "Daily Note Text" }), { key: "Escape" });

      // d focuses the inline quick-add input.
      fireEvent.keyDown(document.activeElement!, { key: "d" });
      expect(screen.getByRole("textbox", { name: "Add a task" })).toHaveFocus();
      fireEvent.keyDown(screen.getByRole("textbox", { name: "Add a task" }), { key: "Escape" });

      // e completes the selected item.
      fireEvent.keyDown(document.body, { key: "j" });
      await act(async () => { fireEvent.keyDown(document.activeElement!, { key: "e" }); });
      await waitFor(() => expect(mailClient.setTaskStatus).toHaveBeenCalledWith("t1", "completed"));
    });
  });
});

describe("nextMeeting", () => {
  const now = new Date("2026-10-23T12:00:00Z");
  const at = (id: string, start: string, end: string, allDay = false): ScheduleEvent =>
    ({ id, accountId: "a", title: id, start, end, allDay });

  it("prefers a meeting under way, then the soonest to start, and skips all-day and finished events", () => {
    expect(nextMeeting([
      at("later", "2026-10-23T15:00:00Z", "2026-10-23T16:00:00Z"),
      at("allDay", "2026-10-23", "2026-10-24", true),
      at("done", "2026-10-23T09:00:00Z", "2026-10-23T10:00:00Z"),
      at("now", "2026-10-23T11:30:00Z", "2026-10-23T12:30:00Z"),
    ], now)?.id).toBe("now");
    expect(nextMeeting([at("done", "2026-10-23T09:00:00Z", "2026-10-23T10:00:00Z")], now)).toBeNull();
  });
});
