import { act, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { ScheduleEvent, ThreadDetail } from "./domain";
import { useWorkspaces } from "./useWorkspaces";
import { useCalendarAccounts } from "./useCalendarAccounts";
import { mailClient } from "./data/client";

function useWorkspacesWithCalendar(options: Omit<Parameters<typeof useWorkspaces>[0], "calendar">) {
  const calendar = useCalendarAccounts();
  return useWorkspaces({ ...options, calendar });
}

vi.mock("./data/client", () => ({ mailClient: {
  listKeepInTouch: vi.fn().mockResolvedValue([]),
  listCalendarAccounts: vi.fn().mockResolvedValue([]),
  listCalendarOptions: vi.fn().mockResolvedValue({ calendars: [], failures: [] }),
} }));

const thread = (id: string) => ({ thread: { id }, messages: [] }) as unknown as ThreadDetail;

describe("the person picked for the context panel", () => {
  function setup() {
    const readingMessageIdRef = { current: "m1" as string | null };
    const hook = renderHook((props: { detail: ThreadDetail; reading: string | null }) => useWorkspacesWithCalendar({
      settingsOpen: false,
      settingsSection: "general" as never,
      visibleDetail: props.detail,
      readingMessageId: props.reading,
      readingMessageIdRef,
      openSettingsAt: vi.fn(),
      setNotice: vi.fn(),
    }), { initialProps: { detail: thread("t1"), reading: "m1" } });
    return { hook, readingMessageIdRef };
  }

  it("holds while the reader stays on the message it was picked from", () => {
    const { hook } = setup();
    act(() => hook.result.current.contactCardActions.onSelectPerson("ana@partner.org"));
    expect(hook.result.current.contextPersonEmail).toBe("ana@partner.org");
    expect(hook.result.current.contactCardActions.selectedEmail).toBe("ana@partner.org");
  });

  it("lets go once the reader moves to another message or conversation, and can be picked again", () => {
    const { hook, readingMessageIdRef } = setup();
    act(() => hook.result.current.contactCardActions.onSelectPerson("ana@partner.org"));
    hook.rerender({ detail: thread("t1"), reading: "m2" });
    expect(hook.result.current.contextPersonEmail).toBeNull();

    readingMessageIdRef.current = "m2";
    act(() => hook.result.current.contactCardActions.onSelectPerson("ana@partner.org"));
    expect(hook.result.current.contextPersonEmail).toBe("ana@partner.org");

    hook.rerender({ detail: thread("t2"), reading: "m2" });
    expect(hook.result.current.contextPersonEmail).toBeNull();
  });
});

describe("calendar accounts", () => {
  it("re-reads them when Settings opens, so an account synced from another device appears", async () => {
    const listCalendarAccounts = vi.mocked(mailClient.listCalendarAccounts);
    const hook = renderHook((props: { settingsOpen: boolean }) => useWorkspacesWithCalendar({
      settingsOpen: props.settingsOpen,
      settingsSection: "calendarAccounts",
      visibleDetail: null,
      readingMessageId: null,
      readingMessageIdRef: { current: null },
      openSettingsAt: vi.fn(),
      setNotice: vi.fn(),
    }), { initialProps: { settingsOpen: false } });
    await waitFor(() => expect(listCalendarAccounts).toHaveBeenCalled());
    const synced = { email: "synced@example.com", connectedAt: "2026-10-19T00:00:00Z", status: "needs_reauth" as const };
    listCalendarAccounts.mockResolvedValueOnce([synced]);

    hook.rerender({ settingsOpen: true });

    await waitFor(() => expect(hook.result.current.calendar.accounts).toEqual([synced]));
  });
});

describe("the remembered workspace", () => {
  const render = () => renderHook(() => useWorkspacesWithCalendar({
    settingsOpen: false,
    settingsSection: "general" as never,
    visibleDetail: null,
    readingMessageId: null,
    readingMessageIdRef: { current: null },
    openSettingsAt: vi.fn(),
    setNotice: vi.fn(),
  }));

  afterEach(() => localStorage.removeItem("threestrands.workspace.last"));

  it("reopens the view that was open when the app last closed", () => {
    const first = render();
    act(() => first.result.current.openFilesView());
    first.unmount();

    expect(render().result.current.rightWorkspace).toBe("files");
  });

  it("reopens Mail once the user has gone back to it", () => {
    const first = render();
    act(() => first.result.current.openTasksView());
    act(() => first.result.current.setRightWorkspace(null));
    first.unmount();

    expect(render().result.current.rightWorkspace).toBeNull();
  });
});

describe("Mail's right column", () => {
  const connected = [{ email: "cal@example.com", connectedAt: "2026-10-19T00:00:00Z", status: "connected" as const }];
  const render = (detail: ThreadDetail | null = null) => renderHook(() => useWorkspacesWithCalendar({
    settingsOpen: false,
    settingsSection: "general" as never,
    visibleDetail: detail,
    readingMessageId: null,
    readingMessageIdRef: { current: null },
    openSettingsAt: vi.fn(),
    setNotice: vi.fn(),
  }));

  afterEach(() => {
    localStorage.removeItem("threestrands.workspace.last");
    localStorage.removeItem("threestrands.workspace.sideColumn");
  });

  it("swaps between the context and the schedule, and returns to Mail from another view", async () => {
    vi.mocked(mailClient.listCalendarAccounts).mockResolvedValue(connected);
    const hook = render();
    await waitFor(() => expect(hook.result.current.calendarConnected).toBe(true));

    act(() => hook.result.current.openTasksView());
    act(() => hook.result.current.toggleSchedule());
    await waitFor(() => expect(hook.result.current.scheduleShown).toBe(true));
    expect(hook.result.current.rightWorkspace).toBeNull();

    act(() => hook.result.current.toggleSchedule());
    expect(hook.result.current.sideColumn).toBe("context");
    vi.mocked(mailClient.listCalendarAccounts).mockResolvedValue([]);
  });

  it("opens Calendar Accounts instead of the schedule until a calendar is connected", async () => {
    vi.mocked(mailClient.listCalendarAccounts).mockResolvedValue([]);
    const openSettingsAt = vi.fn();
    const hook = renderHook(() => useWorkspacesWithCalendar({
      settingsOpen: false, settingsSection: "general" as never, visibleDetail: null, readingMessageId: null,
      readingMessageIdRef: { current: null }, openSettingsAt, setNotice: vi.fn(),
    }));

    await act(async () => { hook.result.current.toggleSchedule(); });

    expect(openSettingsAt).toHaveBeenCalledExactlyOnceWith("calendarAccounts");
    expect(hook.result.current.sideColumn).toBe("context");
    expect(hook.result.current.scheduleShown).toBe(false);
  });

  it("shows the context when a remembered schedule has no connected calendar", async () => {
    localStorage.setItem("threestrands.workspace.sideColumn", "schedule");
    vi.mocked(mailClient.listCalendarAccounts).mockResolvedValue([]);
    const hook = render();
    await waitFor(() => expect(vi.mocked(mailClient.listCalendarAccounts)).toHaveBeenCalled());
    expect(hook.result.current.sideColumn).toBe("schedule");
    expect(hook.result.current.calendarConnected).toBe(false);
    expect(hook.result.current.scheduleShown).toBe(false);
  });

  it("brings the context back for actions that show something in it, such as picking a person", async () => {
    vi.mocked(mailClient.listCalendarAccounts).mockResolvedValue(connected);
    const hook = render(thread("t1"));
    await waitFor(() => expect(hook.result.current.calendarConnected).toBe(true));
    act(() => hook.result.current.setSideColumn("schedule"));
    act(() => hook.result.current.openTodayView());

    act(() => hook.result.current.contactCardActions.onSelectPerson("ana@partner.org"));
    expect(hook.result.current.sideColumn).toBe("context");
    expect(hook.result.current.rightWorkspace).toBeNull();

    act(() => hook.result.current.setSideColumn("schedule"));
    act(() => hook.result.current.showMailContext());
    expect(hook.result.current.sideColumn).toBe("context");
    vi.mocked(mailClient.listCalendarAccounts).mockResolvedValue([]);
  });

  it("shows a hidden right column again for t, actions that fill it, and the schedule on a day", async () => {
    vi.mocked(mailClient.listCalendarAccounts).mockResolvedValue(connected);
    const hook = render(thread("t1"));
    await waitFor(() => expect(hook.result.current.calendarConnected).toBe(true));
    const hide = () => act(() => hook.result.current.mailPanel.setCollapsed(true));

    // t on a hidden context column shows the schedule, rather than swapping it while hidden.
    hide();
    act(() => hook.result.current.toggleSchedule());
    await waitFor(() => expect(hook.result.current.scheduleShown).toBe(true));
    expect(hook.result.current.mailPanel.collapsed).toBe(false);
    // t on a hidden schedule shows the schedule again.
    hide();
    act(() => hook.result.current.toggleSchedule());
    await waitFor(() => expect(hook.result.current.mailPanel.collapsed).toBe(false));
    expect(hook.result.current.scheduleShown).toBe(true);

    hide();
    act(() => hook.result.current.showMailContext());
    expect(hook.result.current.mailPanel.collapsed).toBe(false);
    hide();
    act(() => hook.result.current.openCalendarAt(new Date(2026, 10, 12)));
    expect(hook.result.current.mailPanel.collapsed).toBe(false);
    localStorage.removeItem("threestrands.workspaceContext.collapsed.Mail");
    vi.mocked(mailClient.listCalendarAccounts).mockResolvedValue([]);
  });

  it.each([null, "today", "tasks"] as const)("returns from an event jump to %s", (workspace) => {
    const hook = render(thread("t1"));
    const day = new Date(2026, 10, 6);
    const event = { id: "created", start: day.toISOString() } as ScheduleEvent;
    act(() => hook.result.current.setRightWorkspace(workspace));
    act(() => hook.result.current.openCalendarView(day, event));
    expect(hook.result.current.rightWorkspace).toBe("week");
    expect(hook.result.current.calendarEventToOpen).toBe(event);
    expect(hook.result.current.canReturnFromCalendar).toBe(true);
    act(() => hook.result.current.returnFromCalendar());
    expect(hook.result.current.rightWorkspace).toBe(workspace);
    expect(hook.result.current.canReturnFromCalendar).toBe(false);
  });

  it("clears the return destination when choosing Calendar or leaving it", () => {
    const hook = render(thread("t1"));
    const day = new Date(2026, 10, 6);
    const event = { id: "created", start: day.toISOString() } as ScheduleEvent;
    act(() => hook.result.current.openCalendarView(day, event));
    act(() => hook.result.current.openCalendarView());
    expect(hook.result.current.canReturnFromCalendar).toBe(false);
    act(() => hook.result.current.returnFromCalendar());
    expect(hook.result.current.rightWorkspace).toBe("week");
    act(() => hook.result.current.setRightWorkspace(null));
    act(() => hook.result.current.openCalendarView(day, event));
    act(() => hook.result.current.openTasksView());
    act(() => hook.result.current.openCalendarView());
    expect(hook.result.current.canReturnFromCalendar).toBe(false);
  });

  it("opens the schedule on a requested day", () => {
    const hook = render();
    const day = new Date(2026, 9, 30);
    act(() => hook.result.current.openCalendarAt(day));
    expect(hook.result.current.sideColumn).toBe("schedule");
    expect(hook.result.current.calendarSidebarStart?.date).toBe(day);
  });

  it("opens the schedule with t on the open invitation's day, and on today otherwise", async () => {
    vi.mocked(mailClient.listCalendarAccounts).mockResolvedValue(connected);
    const invitationDay = new Date(2027, 0, 5);
    const hook = renderHook((props: { scheduleDay: Date | null }) => useWorkspacesWithCalendar({
      settingsOpen: false,
      settingsSection: "general" as never,
      visibleDetail: thread("t1"),
      readingMessageId: null,
      readingMessageIdRef: { current: null },
      openSettingsAt: vi.fn(),
      setNotice: vi.fn(),
      scheduleDay: props.scheduleDay,
    }), { initialProps: { scheduleDay: invitationDay as Date | null } });
    await waitFor(() => expect(hook.result.current.calendarConnected).toBe(true));

    act(() => hook.result.current.toggleSchedule());
    await waitFor(() => expect(hook.result.current.scheduleShown).toBe(true));
    expect(hook.result.current.calendarSidebarStart?.date).toEqual(invitationDay);
    const opened = hook.result.current.calendarSidebarStart?.key;

    // Bringing back a hidden schedule keeps the day the reader moved it to.
    act(() => hook.result.current.mailPanel.setCollapsed(true));
    act(() => hook.result.current.toggleSchedule());
    await waitFor(() => expect(hook.result.current.mailPanel.collapsed).toBe(false));
    expect(hook.result.current.calendarSidebarStart?.key).toBe(opened);

    // A conversation without an invitation opens it on today again.
    act(() => hook.result.current.toggleSchedule());
    expect(hook.result.current.sideColumn).toBe("context");
    hook.rerender({ scheduleDay: null });
    act(() => hook.result.current.toggleSchedule());
    await waitFor(() => expect(hook.result.current.scheduleShown).toBe(true));
    expect(hook.result.current.calendarSidebarStart).toBeNull();
    localStorage.removeItem("threestrands.workspaceContext.collapsed.Mail");
    vi.mocked(mailClient.listCalendarAccounts).mockResolvedValue([]);
  });
});

describe("Mail's right column in a narrow window", () => {
  const connected = [{ email: "cal@example.com", connectedAt: "2026-10-19T00:00:00Z", status: "connected" as const }];
  const mediaListeners = new Set<() => void>();
  let narrow = true;
  const render = () => renderHook(() => useWorkspacesWithCalendar({
    settingsOpen: false,
    settingsSection: "general" as never,
    visibleDetail: thread("t1"),
    readingMessageId: null,
    readingMessageIdRef: { current: null },
    openSettingsAt: vi.fn(),
    setNotice: vi.fn(),
  }));

  beforeEach(() => {
    narrow = true;
    vi.stubGlobal("matchMedia", (query: string) => ({
      get matches() { return narrow; },
      media: query,
      addEventListener: (_: string, listener: () => void) => mediaListeners.add(listener),
      removeEventListener: (_: string, listener: () => void) => mediaListeners.delete(listener),
    }));
  });
  afterEach(() => {
    vi.unstubAllGlobals();
    mediaListeners.clear();
    localStorage.removeItem("threestrands.workspace.sideColumn");
  });

  it("starts closed and opens for actions that show something in it", () => {
    const hook = render();
    expect(hook.result.current.narrowLayout).toBe(true);
    expect(hook.result.current.sideDrawerOpen).toBe(false);

    act(() => hook.result.current.contactCardActions.onSelectPerson("ana@partner.org"));
    expect(hook.result.current.sideDrawerOpen).toBe(true);
  });

  it("opens on the schedule with t, then swaps as the wide column does", async () => {
    vi.mocked(mailClient.listCalendarAccounts).mockResolvedValue(connected);
    const hook = render();
    await waitFor(() => expect(hook.result.current.calendarConnected).toBe(true));
    act(() => hook.result.current.setSideColumn("schedule"));

    act(() => hook.result.current.toggleSchedule());
    await waitFor(() => expect(hook.result.current.sideDrawerOpen).toBe(true));
    expect(hook.result.current.sideColumn).toBe("schedule");

    act(() => hook.result.current.toggleSchedule());
    expect(hook.result.current.sideColumn).toBe("context");
    expect(hook.result.current.sideDrawerOpen).toBe(true);
    vi.mocked(mailClient.listCalendarAccounts).mockResolvedValue([]);
  });

  it("is never open in a wide window, and starts closed again when the window narrows", () => {
    const hook = render();
    act(() => hook.result.current.showMailContext());
    expect(hook.result.current.sideDrawerOpen).toBe(true);

    narrow = false;
    act(() => mediaListeners.forEach((listener) => listener()));
    expect(hook.result.current.sideDrawerOpen).toBe(false);

    act(() => hook.result.current.showMailContext());
    narrow = true;
    act(() => mediaListeners.forEach((listener) => listener()));
    expect(hook.result.current.sideDrawerOpen).toBe(false);
  });
});

describe("Notes requests", () => {
  const setup = () => renderHook(() => useWorkspacesWithCalendar({
    settingsOpen: false, settingsSection: "appearance", visibleDetail: null,
    readingMessageId: null, readingMessageIdRef: { current: null },
    openSettingsAt: vi.fn(), setNotice: vi.fn(),
  }));

  afterEach(() => localStorage.removeItem("threestrands.workspace.last"));

  it("consumes each note jump and leaves sidebar navigation without a request", () => {
    const { result } = setup();
    act(() => result.current.openNote("from-files"));
    const first = result.current.notesRequest!;
    expect(first).toMatchObject({ kind: "note", noteId: "from-files" });
    expect(result.current.rightWorkspace).toBe("notes");
    act(() => result.current.consumeNotesRequest(first.id));
    expect(result.current.notesRequest).toBeNull();
    act(() => result.current.setRightWorkspace(null));
    act(() => result.current.openNotesView());
    expect(result.current.notesRequest).toBeNull();

    act(() => result.current.openTodaysNote());
    const today = result.current.notesRequest!;
    expect(today.kind).toBe("today");
    expect(today.id).toBeGreaterThan(first.id);
    act(() => result.current.consumeNotesRequest(today.id));
    expect(result.current.notesRequest).toBeNull();
    act(() => result.current.openTodaysNote());
    expect(result.current.notesRequest!.id).toBeGreaterThan(today.id);
  });

  it("returns from a linked contact without issuing a new note request", () => {
    const { result } = setup();
    act(() => result.current.openNotesView());
    act(() => result.current.contactCardActions.onOpenContact("pete"));
    expect(result.current.rightWorkspace).toBe("contacts");
    expect(result.current.contactAddressBookTarget).toBe("pete");
    expect(result.current.canReturnFromContacts).toBe(true);
    act(() => result.current.contactCardActions.onOpenContact("ana"));
    expect(result.current.canReturnFromContacts).toBe(true);
    act(() => result.current.returnFromContacts());
    expect(result.current.rightWorkspace).toBe("notes");
    expect(result.current.notesRequest).toBeNull();
    expect(result.current.canReturnFromContacts).toBe(false);
  });

  it.each(["openContactsView", "openKeepInTouchView", "openContactGroupsView", "openTasksView"] as const)("clears the contact return destination on %s", (navigate) => {
    const { result } = setup();
    act(() => result.current.openNotesView());
    act(() => result.current.contactCardActions.onOpenContact("pete"));
    act(() => result.current[navigate]());
    expect(result.current.canReturnFromContacts).toBe(false);
    act(() => result.current.openContactsView());
    act(() => result.current.returnFromContacts());
    expect(result.current.rightWorkspace).not.toBe("notes");
  });

  it("does not return to Notes for contacts opened from Mail", () => {
    const { result } = setup();
    act(() => result.current.setRightWorkspace(null));
    act(() => result.current.contactCardActions.onOpenContact("pete"));
    expect(result.current.canReturnFromContacts).toBe(false);
    act(() => result.current.returnFromContacts());
    expect(result.current.rightWorkspace).toBe("contacts");
  });

  it("opens a conflicted note in the Conflicts view marked to return to sync settings", () => {
    const { result } = setup();
    act(() => result.current.openConflictNote("n1"));
    expect(result.current.rightWorkspace).toBe("notes");
    expect(result.current.notesRequest).toMatchObject({
      kind: "note",
      noteId: "n1",
      view: "conflicts",
      returnToSyncSettings: true,
    });
  });

  it("keeps a newer request when an older request is acknowledged", () => {
    const { result } = setup();
    act(() => result.current.openNote("first"));
    const first = result.current.notesRequest!;
    act(() => result.current.openNote("second"));
    const second = result.current.notesRequest;
    act(() => result.current.consumeNotesRequest(first.id));
    expect(result.current.notesRequest).toBe(second);
    act(() => result.current.consumeNotesRequest(second!.id));
    expect(result.current.notesRequest).toBeNull();
  });
});
