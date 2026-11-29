import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { openUrl } from "@tauri-apps/plugin-opener";
import postcss from "postcss";
import { afterEach, describe, expect, it, vi } from "vitest";
import { App } from "./App";
import { CALENDAR_SCROLL_TOP_KEY, CalendarSidebar, EventViewer, eventCalendarLabel, scheduleRequestFor } from "./CalendarSidebar";
import { mailClient } from "./data/client";
import { clearScheduleCache } from "./calendarScheduleCache";
import { UPCOMING_MEETING_DAYS } from "./ContactMeetings";
import { readStylesheet } from "./test/readStylesheet";

/**
 * Schedule requests for a single day, excluding the context panel's
 * upcoming-meetings range, which also loads once a calendar is connected.
 */
function dayRequests(listEvents: { mock: { calls: [string, string, string][] } }) {
  // Count whole calendar days, so a window crossing a clock change (23 or 25 hours long) still counts as its full days.
  return listEvents.mock.calls.filter(([timeMin, timeMax]) => Math.round((Date.parse(timeMax) - Date.parse(timeMin)) / 86_400_000) < UPCOMING_MEETING_DAYS);
}

/** Declarations of the stylesheet rules that list exactly this selector. */
function declarations(selector: string) {
  const found: Record<string, string> = {};
  postcss.parse(readStylesheet("src/styles.css")).walkRules((rule) => {
    if (rule.selectors.includes(selector)) rule.walkDecls((declaration) => { found[declaration.prop] = declaration.value; });
  });
  return found;
}

vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: vi.fn() }));

describe("calendar sidebar", () => {
  afterEach(() => {
    cleanup();
    clearScheduleCache();
    vi.restoreAllMocks();
    vi.mocked(openUrl).mockClear();
    localStorage.removeItem(CALENDAR_SCROLL_TOP_KEY);
    localStorage.removeItem("threestrands.settings.availabilityPreferences");
  });

  it.each([false, true])("stacks the delete question, explanation, and actions with space below the title (embedded: %s)", (embedded) => {
    const event = { id: "meeting", accountId: "me@example.com", canEdit: true,
      title: "FO Relentless Meeting - Federal Galley then Alloy26", attendees: ["jane@example.com"],
      start: "2099-09-21T13:00:00Z", end: "2099-09-21T13:30:00Z", allDay: false };
    const remove = vi.spyOn(mailClient, "deleteCalendarEvent").mockResolvedValue();
    const onDismiss = vi.fn();
    const { rerender } = render(<EventViewer event={event} embedded={embedded} onDismiss={onDismiss} onUpdated={vi.fn()} />);
    fireEvent.click(screen.getByRole("button", { name: "Delete Event" }));
    const confirmation = screen.getByRole("group", { name: "Delete event confirmation" });
    expect(confirmation).toHaveClass("settings-inline-confirm--stacked");
    const title = within(confirmation).getByText("Delete this event?");
    const detail = within(confirmation).getByText("Guests will be notified.");
    expect(title).toHaveClass("settings-inline-confirm-title");
    expect(detail).toHaveClass("settings-inline-confirm-detail");
    expect(title.nextElementSibling).toBe(detail);
    expect(title.parentElement?.nextElementSibling).toContainElement(within(confirmation).getByRole("button", { name: "Delete event" }));
    expect(declarations(".settings-inline-confirm--stacked")).toMatchObject({
      "flex-direction": "column", "align-items": "stretch", gap: "var(--space-3)", padding: "var(--space-3)",
    });
    expect(declarations(".settings-inline-confirm--stacked .settings-inline-confirm-actions")).toMatchObject({
      "flex-wrap": "wrap", "justify-content": "flex-end",
    });
    expect(declarations(":is(.calendar-event-viewer, .calendar-event-details) > .settings-inline-confirm")).toMatchObject({ "margin-top": "var(--space-4)" });
    fireEvent.click(within(confirmation).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("group", { name: "Delete event confirmation" })).not.toBeInTheDocument();
    expect(remove).not.toHaveBeenCalled();
    expect(onDismiss).not.toHaveBeenCalled();

    rerender(<EventViewer event={{ ...event, attendees: [] }} embedded={embedded} onDismiss={onDismiss} onUpdated={vi.fn()} />);
    fireEvent.click(screen.getByRole("button", { name: "Delete Event" }));
    expect(screen.getByRole("group", { name: "Delete event confirmation" })).not.toHaveTextContent("Guests will be notified");
    expect(screen.getByText("This event will be removed from your calendar.")).toBeVisible();
  });

  it("opens guest scheduling directly from an owned event's Reschedule action", async () => {
    vi.spyOn(mailClient, "meetingAvailability").mockResolvedValue({ own: { email: "me@example.com", busy: [], checked: true }, guests: [], candidates: [] });
    const event = { id: "meeting", accountId: "me@example.com", calendarId: "primary", canEdit: true,
      title: "Planning", start: "2099-09-21T13:00:00Z", end: "2099-09-21T13:30:00Z", allDay: false };
    const view = render(<EventViewer event={event} onDismiss={vi.fn()} onUpdated={vi.fn()} />);
    const reschedule = screen.getByRole("button", { name: "Reschedule" });
    expect(reschedule.matches(".calendar-event-viewer-details + .btn")).toBe(true);
    expect(declarations(".calendar-event-viewer-details + .btn")).toMatchObject({ "margin-top": "var(--space-3)" });
    fireEvent.click(screen.getByRole("button", { name: "Reschedule" }));
    expect(await screen.findByRole("complementary", { name: "Suggested times" })).toBeVisible();
    expect(screen.getByRole("dialog", { name: "Edit Event" })).toBeVisible();
    view.unmount();
    render(<EventViewer event={{ ...event, canEdit: false }} onDismiss={vi.fn()} onUpdated={vi.fn()} />);
    expect(screen.queryByRole("button", { name: "Reschedule" })).not.toBeInTheDocument();
  });

  it.each([false, true])("keeps event action tooltips inside the right edge (embedded: %s)", (embedded) => {
    const event = { id: "meeting", accountId: "me@example.com", canEdit: true,
      title: "Planning", start: "2099-09-21T13:00:00Z", end: "2099-09-21T13:30:00Z", allDay: false };
    render(<EventViewer event={event} embedded={embedded} onDismiss={vi.fn()} onUpdated={vi.fn()} />);
    for (const name of ["Edit Event", "Delete Event"]) {
      const anchor = screen.getByRole("button", { name }).closest(".tooltip-anchor");
      expect(anchor).toHaveClass("tooltip-bottom");
      expect(within(anchor as HTMLElement).getByRole("tooltip")).toBeInTheDocument();
    }
    expect(declarations(".tooltip-bottom .hover-tooltip")).toMatchObject({
      top: "calc(100% + 8px)",
      right: "0",
    });
  });

  it("opens http(s) URLs in an event location in the system browser", () => {
    const event = {
      id: "prep",
      accountId: "calendar@example.com",
      title: "Prep call",
      start: "2026-10-05T14:00:00-04:00",
      end: "2026-10-05T14:45:00-04:00",
      allDay: false,
    };
    const { rerender } = render(<EventViewer event={{ ...event, location: "https://example.zoom.us/j/926?from=addon" }} onDismiss={() => {}} onUpdated={() => {}} />);
    // A location that is only a link shows its host, with the full URL on hover.
    const hostLink = screen.getByRole("link", { name: "example.zoom.us" });
    expect(hostLink).toHaveAttribute("title", "https://example.zoom.us/j/926?from=addon");
    fireEvent.click(hostLink);
    expect(openUrl).toHaveBeenCalledWith("https://example.zoom.us/j/926?from=addon");

    // The join button already covers a location that repeats the conference link.
    rerender(<EventViewer event={{ ...event, location: " https://example.zoom.us/j/926 ", conferenceUrl: "https://example.zoom.us/j/926" }} onDismiss={() => {}} onUpdated={() => {}} />);
    expect(screen.getAllByRole("link").map((link) => link.textContent)).toEqual(["Join video meeting"]);

    rerender(<EventViewer event={{ ...event, location: "Room 4B (https://example.com/rooms/4b), floor 2" }} onDismiss={() => {}} onUpdated={() => {}} />);
    const viewer = screen.getByRole("dialog", { name: "Prep call details" });
    expect(viewer).toHaveTextContent("Room 4B (https://example.com/rooms/4b), floor 2");
    expect(screen.getByRole("link", { name: "https://example.com/rooms/4b" })).toHaveAttribute("href", "https://example.com/rooms/4b");

    rerender(<EventViewer event={{ ...event, location: "javascript:alert(1) or Room 4B" }} onDismiss={() => {}} onUpdated={() => {}} />);
    expect(screen.queryByRole("link")).not.toBeInTheDocument();
    expect(screen.getByRole("dialog", { name: "Prep call details" })).toHaveTextContent("javascript:alert(1) or Room 4B");
  });

  it("opens a street address location in Google Maps", () => {
    render(<EventViewer event={{
      id: "lunch",
      accountId: "calendar@example.com",
      title: "Lunch",
      start: "2026-10-05T12:00:00-04:00",
      end: "2026-10-05T13:00:00-04:00",
      allDay: false,
      location: "100 Main St, Springfield",
    }} onDismiss={() => {}} onUpdated={() => {}} />);
    const link = screen.getByRole("link", { name: "100 Main St, Springfield" });
    fireEvent.click(link);
    expect(openUrl).toHaveBeenCalledWith("https://www.google.com/maps/search/?api=1&query=100%20Main%20St%2C%20Springfield");
  });

  it("shows each attendee's RSVP and a count of responses", () => {
    const event = {
      id: "planning",
      accountId: "calendar@example.com",
      title: "Product planning",
      start: "2026-10-05T14:00:00-04:00",
      end: "2026-10-05T14:45:00-04:00",
      allDay: false,
      attendees: ["jane@example.com", "bob@example.com", "kim@example.com", "lee@example.com", "sam@example.com"],
      attendeeResponses: { "jane@example.com": "accepted", "bob@example.com": "declined", "kim@example.com": "tentative", "lee@example.com": "accepted" } as const,
    };
    const { rerender } = render(<EventViewer event={event} onDismiss={() => {}} onUpdated={() => {}} />);
    const attendees = screen.getByRole("group");
    expect(attendees.querySelector("summary")).toHaveTextContent("5 attendees · 2 going, 1 not going, 1 maybe");
    const rows = within(attendees).getAllByRole("listitem");
    expect(rows.map((row) => row.textContent)).toEqual([
      "jane@example.com · Going",
      "bob@example.com · Not going",
      "kim@example.com · Maybe",
      "lee@example.com · Going",
      "sam@example.com",
    ]);
    expect(within(rows[1]).getByText("· Not going")).toHaveAttribute("data-response-status", "declined");

    // A response for someone not listed is not counted.
    rerender(<EventViewer event={{ ...event, attendees: ["sam@example.com"], attendeeResponses: { "jane@example.com": "accepted", "sam@example.com": "needsAction" } }} onDismiss={() => {}} onUpdated={() => {}} />);
    expect(screen.getByRole("group").querySelector("summary")).toHaveTextContent(/^1 attendee · 1 awaiting$/);

    rerender(<EventViewer event={{ ...event, attendeeResponses: undefined }} onDismiss={() => {}} onUpdated={() => {}} />);
    expect(screen.getByRole("group").querySelector("summary")).toHaveTextContent(/^5 attendees$/);
  });

  it("shows attendees and description as icon rows with a small disclosure chevron", () => {
    const event = {
      id: "planning",
      accountId: "calendar@example.com",
      title: "Product planning",
      start: "2026-10-05T14:00:00-04:00",
      end: "2026-10-05T14:45:00-04:00",
      allDay: false,
      attendees: ["jane@example.com"],
      description: "Agenda",
    };
    render(<EventViewer embedded event={event} onDismiss={() => {}} onUpdated={() => {}} />);
    const summaries = [...screen.getByRole("region", { name: "Product planning details" }).querySelectorAll("summary")];
    expect(summaries.map((summary) => summary.textContent)).toEqual(["1 attendee", "Description"]);
    for (const summary of summaries) {
      // The leading icon fills the rows' icon column.
      expect(summary.firstElementChild?.tagName.toLowerCase()).toBe("svg");
      expect(summary.querySelector(".calendar-event-disclosure")).not.toBeNull();
    }
    const summary = declarations(".calendar-event-viewer-details > details > summary");
    expect(summary).toMatchObject({ display: "grid", "list-style": "none" });
    expect(summary["font-weight"]).toBeUndefined();
    expect(declarations(".calendar-event-viewer-details > details > summary::-webkit-details-marker")).toMatchObject({ display: "none" });
  });

  it("reserves a separate first-row column for the attendee chevron when the response summary wraps", () => {
    const attendees = Array.from({ length: 15 }, (_, index) => `guest${index}@example.com`);
    const attendeeResponses = Object.fromEntries(attendees.map((email, index) => [email, index < 7 ? "accepted" : index < 10 ? "declined" : "needsAction"] as const));
    const event = { id: "planning", accountId: "calendar@example.com", title: "Product planning",
      start: "2026-10-05T14:00:00-04:00", end: "2026-10-05T14:45:00-04:00", allDay: false,
      attendees, attendeeResponses };
    render(<EventViewer embedded event={event} onDismiss={() => {}} onUpdated={() => {}} />);
    const details = screen.getByRole("group");
    const toggle = details.querySelector("summary")!;
    expect(toggle).toHaveTextContent("15 attendees · 7 going, 3 not going, 5 awaiting");
    expect(toggle).toHaveClass("calendar-event-attendees-toggle");
    expect([...toggle.children].map((child) => child.tagName.toLowerCase())).toEqual(["svg", "span", "svg"]);
    expect(toggle.lastElementChild).toHaveClass("calendar-event-disclosure");
    expect(toggle.children[1].querySelector("svg")).toBeNull();
    expect(declarations(".calendar-event-attendees > .calendar-event-attendees-toggle")).toMatchObject({
      "grid-template-columns": "var(--event-detail-icon-column) minmax(0, 1fr) auto",
    });
    expect(declarations(".calendar-event-viewer-details > details > summary")).toMatchObject({ display: "grid", "align-items": "start" });
    expect(declarations(".calendar-event-attendees-toggle > .calendar-event-disclosure")).toMatchObject({ "margin-left": "0" });
    expect(details).not.toHaveAttribute("open");
    fireEvent.click(toggle);
    expect(details).toHaveAttribute("open");
    expect(within(details).getAllByRole("listitem")).toHaveLength(15);
    expect(declarations(".calendar-event-viewer-details > details[open] > summary .calendar-event-disclosure")).toMatchObject({ transform: "rotate(90deg)" });
    fireEvent.click(toggle);
    expect(details).not.toHaveAttribute("open");
  });

  it("keeps embedded event details at their own height with the actions beside the title", () => {
    // The rail is a flex column; a growing event block would push related context down.
    expect(declarations(".workspace-context-rail .calendar-event-details")).toMatchObject({ flex: "none" });
    const header = declarations(".workspace-context-rail .calendar-event-details > header");
    expect(header).toMatchObject({ display: "grid", "grid-template-columns": "auto minmax(0, 1fr) auto", "align-items": "start" });
    expect(header["flex-wrap"]).toBeUndefined();
  });

  it("names the event's calendar only when it says something the view does not", () => {
    const event = { id: "sync", accountId: "work@example.com", calendarId: "team", title: "Sync", start: "2026-10-05T14:00:00-04:00", end: "2026-10-05T14:30:00-04:00", allDay: false };
    const calendar = { id: "primary", accountId: "work@example.com", name: "work@example.com", primary: true, selected: true, writable: true };
    const team = { ...calendar, id: "team", name: "Team", primary: false };
    const other = { ...calendar, accountId: "home@example.com", name: "home@example.com" };
    // One account: the primary calendar repeats the account, a named calendar does not.
    expect(eventCalendarLabel({ ...event, calendarId: "primary" }, [calendar, team])).toBeNull();
    expect(eventCalendarLabel(event, [calendar, team])).toBe("Team");
    // Several accounts: the account tells events apart.
    expect(eventCalendarLabel({ ...event, calendarId: "primary" }, [calendar, team, other])).toBe("work@example.com");
    expect(eventCalendarLabel(event, [calendar, team, other])).toBe("Team · work@example.com");
    expect(eventCalendarLabel({ ...event, calendarId: "missing" }, [calendar, other])).toBe("work@example.com");

    const { rerender } = render(<EventViewer event={event} calendarLabel={null} onDismiss={() => {}} onUpdated={() => {}} />);
    expect(screen.getByRole("dialog", { name: "Sync details" })).not.toHaveTextContent("work@example.com");
    rerender(<EventViewer event={event} calendarLabel="Team" onDismiss={() => {}} onUpdated={() => {}} />);
    expect(screen.getByRole("dialog", { name: "Sync details" })).toHaveTextContent("Team");
    // Without a label from the view, the row falls back to the account.
    rerender(<EventViewer event={event} onDismiss={() => {}} onUpdated={() => {}} />);
    expect(screen.getByRole("dialog", { name: "Sync details" })).toHaveTextContent("work@example.com");
  });

  it("states the response only when it cannot be changed here", () => {
    const event = { id: "sync", accountId: "work@example.com", title: "Sync", start: "2026-10-05T14:00:00-04:00", end: "2026-10-05T14:30:00-04:00", allDay: false, responseStatus: "accepted" as const };
    const { rerender } = render(<EventViewer event={{ ...event, canRespond: false }} onDismiss={() => {}} onUpdated={() => {}} />);
    expect(screen.getByRole("dialog", { name: "Sync details" })).toHaveTextContent("Your response: Going");
    expect(screen.queryByRole("group", { name: "Going?" })).not.toBeInTheDocument();
    rerender(<EventViewer event={{ ...event, canRespond: true }} onDismiss={() => {}} onUpdated={() => {}} />);
    expect(screen.getByRole("dialog", { name: "Sync details" })).not.toHaveTextContent("Your response");
    expect(within(screen.getByRole("group", { name: "Going?" })).getByRole("button", { name: "Yes" })).toHaveAttribute("aria-pressed", "true");
  });

  it("routes T to Calendar Accounts until a calendar is connected", async () => {
    vi.spyOn(mailClient, "listCalendarAccounts").mockResolvedValue([]);
    render(<App />);
    await screen.findByRole("heading", { name: "Welcome to ThreeStrands" });

    fireEvent.keyDown(window, { key: "t" });

    expect(await screen.findByRole("region", { name: "Calendar Accounts" })).toBeInTheDocument();
    expect(screen.getByText("No calendars connected")).toBeInTheDocument();
    expect(screen.queryByRole("complementary", { name: "Schedule" })).not.toBeInTheDocument();
  });

  it("loads live events in the right sidebar and closes it with Escape", async () => {
    vi.spyOn(mailClient, "listCalendarAccounts").mockResolvedValue([
      {
        email: "calendar@example.com",
        connectedAt: "2026-09-18T00:00:00Z",
        status: "connected",
      },
    ]);
    const listEvents = vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({
      events: [
        {
          id: "planning",
          accountId: "calendar@example.com",
          title: "Product planning",
          start: "2026-09-18T10:00:00-07:00",
          end: "2026-09-18T10:30:00-07:00",
          allDay: false,
        },
      ],
      errors: [],
    });
    render(<App />);
    await screen.findByRole("heading", { name: "Welcome to ThreeStrands" });

    fireEvent.keyDown(window, { key: "T" });

    const sidebar = await screen.findByRole("complementary", { name: "Schedule" });
    await waitFor(() => expect(sidebar).toHaveTextContent("Product planning"));
    expect(dayRequests(listEvents)).toHaveLength(1);

    fireEvent.keyDown(window, { key: "Escape" });
    await waitFor(() =>
      expect(screen.queryByRole("complementary", { name: "Schedule" })).not.toBeInTheDocument(),
    );
  });

  it("returns to Mail with the schedule in place of the conversation context when T is pressed in Tasks", async () => {
    vi.spyOn(mailClient, "listCalendarAccounts").mockResolvedValue([
      { email: "calendar@example.com", connectedAt: "2026-09-18T00:00:00Z", status: "connected" },
    ]);
    const { container } = render(<App />);
    await screen.findByRole("region", { name: "Inbox" });

    fireEvent.keyDown(window, { key: "3" });
    expect(screen.getByRole("region", { name: "Tasks" })).toBeInTheDocument();
    fireEvent.keyDown(window, { key: "T" });

    expect(await screen.findByRole("complementary", { name: "Schedule" })).toBeInTheDocument();
    expect(screen.getByRole("region", { name: "Inbox" })).toBeInTheDocument();
    expect(screen.getByRole("region", { name: "Conversation" })).toBeInTheDocument();
    expect(screen.queryByRole("complementary", { name: "Conversation context" })).not.toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Tasks" })).not.toBeInTheDocument();
    // Mail keeps one right column: no extra grid column is added for the schedule.
    expect(container.querySelector("main")?.className).not.toMatch(/calendar-open|mail-context-open/);
  });

  it("remembers the schedule column across view changes and launches", async () => {
    vi.spyOn(mailClient, "listCalendarAccounts").mockResolvedValue([
      { email: "calendar@example.com", connectedAt: "2026-09-18T00:00:00Z", status: "connected" },
    ]);
    vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] });
    const first = render(<App />);
    await screen.findByRole("region", { name: "Inbox" });
    fireEvent.keyDown(window, { key: "t" });
    await screen.findByRole("complementary", { name: "Schedule" });

    fireEvent.keyDown(window, { key: "3" });
    expect(screen.queryByRole("complementary", { name: "Schedule" })).not.toBeInTheDocument();
    fireEvent.keyDown(window, { key: "1" });
    expect(await screen.findByRole("complementary", { name: "Schedule" })).toBeInTheDocument();
    first.unmount();

    render(<App />);
    expect(await screen.findByRole("complementary", { name: "Schedule" })).toBeInTheDocument();
    expect(screen.queryByRole("complementary", { name: "Conversation context" })).not.toBeInTheDocument();
  });

  it("shows the conversation context when a remembered schedule has no connected calendar", async () => {
    localStorage.setItem("threestrands.workspace.sideColumn", "schedule");
    vi.spyOn(mailClient, "listCalendarAccounts").mockResolvedValue([]);
    render(<App />);
    expect(await screen.findByRole("complementary", { name: "Conversation context" })).toBeInTheDocument();
    expect(screen.queryByRole("complementary", { name: "Schedule" })).not.toBeInTheDocument();
  });

  it("toggles the schedule sidebar closed when T is pressed again", async () => {
    vi.spyOn(mailClient, "listCalendarAccounts").mockResolvedValue([
      {
        email: "calendar@example.com",
        connectedAt: "2026-09-18T00:00:00Z",
        status: "connected",
      },
    ]);
    vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] });
    render(<App />);
    await screen.findByRole("heading", { name: "Welcome to ThreeStrands" });

    fireEvent.keyDown(window, { key: "T" });
    await screen.findByRole("complementary", { name: "Schedule" });

    fireEvent.keyDown(window, { key: "T" });
    await waitFor(() =>
      expect(screen.queryByRole("complementary", { name: "Schedule" })).not.toBeInTheDocument(),
    );
    expect(screen.getByRole("complementary", { name: "Conversation context" })).toBeInTheDocument();
  });

  it.each([false, true])("keeps day navigation tooltips inside the right edge (embedded: %s)", async (embedded) => {
    vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] });
    render(<CalendarSidebar onClose={vi.fn()} onOpenSettings={vi.fn()} embedded={embedded} />);
    await screen.findByText("No events scheduled.");

    for (const name of ["Previous Day (-)", "Next Day (=)"]) {
      const button = screen.getByRole("button", { name });
      expect(button.closest(".tooltip-anchor")).toHaveClass("tooltip-bottom");
      expect(within(button.closest(".tooltip-anchor") as HTMLElement).getByRole("tooltip")).toBeInTheDocument();
    }
    // Below the trigger, with the tooltip's right edge aligned to the button:
    // its width extends inward rather than beyond the window's right edge.
    expect(declarations(".tooltip-bottom .hover-tooltip")).toMatchObject({
      top: "calc(100% + 8px)",
      right: "0",
    });
  });

  it("moves the schedule day with - and = shortcuts", async () => {
    const listEvents = vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] });
    render(<CalendarSidebar onClose={vi.fn()} onOpenSettings={vi.fn()} />);
    await screen.findByRole("complementary", { name: "Schedule" });
    await waitFor(() => expect(dayRequests(listEvents)).toHaveLength(1));
    const initialTimeMin = dayRequests(listEvents)[0][0];

    fireEvent.keyDown(window, { key: "-" });
    await waitFor(() => expect(dayRequests(listEvents)).toHaveLength(2));
    const previousTimeMin = dayRequests(listEvents)[1][0];
    expect(new Date(previousTimeMin).getTime()).toBeLessThan(new Date(initialTimeMin).getTime());

    fireEvent.keyDown(window, { key: "=" });
    await waitFor(() => expect(dayRequests(listEvents)).toHaveLength(3));
    expect(dayRequests(listEvents)[2][0]).toBe(initialTimeMin);
  });

  function renderSwipeSidebar() {
    const listEvents = vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] });
    render(
      <CalendarSidebar
        onClose={vi.fn()}
        onOpenSettings={vi.fn()}
      />,
    );
    const sidebar = screen.getByRole("complementary", { name: "Schedule" });
    const dayOf = (call: number) => new Date(listEvents.mock.calls[call][0]).getTime();
    return { listEvents, sidebar, dayOf };
  }

  it("shows the contributing calendar accounts in the schedule header", () => {
    const { sidebar } = renderSwipeSidebar();
    // Standalone callers may omit scope details; App supplies them from the
    // selected calendar list.
    expect(within(sidebar).queryByText(/Calendar/)).not.toBeInTheDocument();
    cleanup();
    const scopeAccounts = ["personal@example.com", "work@example.com", "shared@example.com"].map((email) => ({ email, connectedAt: "2026-01-01T00:00:00Z", status: "connected" as const }));
    const scopeCalendars = [
      { id: "personal", accountId: "personal@example.com", name: "Personal", primary: true, selected: true, writable: true },
      { id: "work", accountId: "work@example.com", name: "Work", primary: true, selected: true, writable: true },
      { id: "shared-team", accountId: "shared@example.com", name: "Team", primary: false, selected: false, writable: true },
      { id: "shared", accountId: "shared@example.com", name: "Shared", primary: true, selected: false, writable: true },
    ];
    const onToggle = vi.fn();
    const { rerender } = render(<CalendarSidebar onClose={vi.fn()} onOpenSettings={vi.fn()} calendarScope={{ accounts: scopeAccounts, calendars: scopeCalendars, onToggle }} />);
    const header = screen.getByRole("complementary", { name: "Schedule" }).querySelector<HTMLElement>(".calendar-sidebar-header")!;
    expect(header).toHaveTextContent("Calendar · 2 of 3 accounts");
    expect(header.querySelector(".eyebrow-account")).toHaveAttribute("title", "personal@example.com, work@example.com");
    // Show All turns on only the hidden account's primary calendar.
    fireEvent.click(within(header).getByRole("button", { name: "Show All" }));
    expect(onToggle.mock.calls).toEqual([["shared@example.com", "shared", true]]);

    rerender(<CalendarSidebar onClose={vi.fn()} onOpenSettings={vi.fn()} calendarScope={{ accounts: scopeAccounts, calendars: scopeCalendars.map((calendar) => ({ ...calendar, selected: calendar.primary })), onToggle }} />);
    expect(header).toHaveTextContent("Calendar · All calendar accounts");
    expect(within(header).queryByRole("button", { name: "Show All" })).not.toBeInTheDocument();
  });

  it("sets working locations apart from all-day events, once per place, and keeps them out of the day's hours", async () => {
    const day = new Date(2027, 0, 5);
    const at = (hour: number) => new Date(2027, 0, 5, hour).toISOString();
    const base = { accountId: "you@example.com", calendarId: "primary", eventType: "workingLocation" };
    vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [
      { ...base, id: "office", title: "Office", start: "2027-01-05", end: "2027-01-06", allDay: true, workingLocationType: "office" },
      { ...base, id: "office-shared", calendarId: "shared", title: "Office", start: "2027-01-05", end: "2027-01-06", allDay: true, workingLocationType: "office" },
      { ...base, id: "cafe", title: "Cafe", start: at(13), end: at(17), allDay: false, workingLocationType: "custom" },
      { id: "offsite", accountId: "you@example.com", title: "Offsite", start: "2027-01-05", end: "2027-01-06", allDay: true },
    ], errors: [] });
    render(<CalendarSidebar onClose={vi.fn()} onOpenSettings={vi.fn()} initialDate={day} />);

    const allDay = await screen.findByLabelText("All-day events");
    const office = await within(allDay).findByRole("button", { name: "Office, working location" });
    expect(within(allDay).getAllByRole("button", { name: /^Office/ })).toHaveLength(1);
    expect(office).toHaveClass("calendar-working-location");
    expect(within(allDay).getByRole("button", { name: /^Cafe, working location, 1:00/ })).toHaveAttribute("data-working-location", "custom");
    expect(within(allDay).getByRole("button", { name: "Offsite" })).toHaveClass("calendar-all-day-event");
    expect(document.querySelectorAll(".calendar-schedule-event")).toHaveLength(0);
  });

  it("moves one day per horizontal trackpad swipe", async () => {
    const { listEvents, sidebar, dayOf } = renderSwipeSidebar();
    await waitFor(() => expect(listEvents).toHaveBeenCalledTimes(1));

    // One gesture, including its momentum tail, advances exactly one day.
    for (let step = 0; step < 6; step += 1) fireEvent.wheel(sidebar, { deltaX: 30, deltaY: 2 });
    await waitFor(() => expect(listEvents).toHaveBeenCalledTimes(2));
    expect(dayOf(1)).toBeGreaterThan(dayOf(0));

    await new Promise((resolve) => setTimeout(resolve, 300));
    fireEvent.wheel(sidebar, { deltaX: -40 });
    fireEvent.wheel(sidebar, { deltaX: -40 });
    await waitFor(() => expect(listEvents).toHaveBeenCalledTimes(3));
    expect(dayOf(2)).toBe(dayOf(0));
  });

  it("ignores vertical scrolling, short horizontal nudges, and pinch zoom", async () => {
    const { listEvents, sidebar } = renderSwipeSidebar();
    await waitFor(() => expect(listEvents).toHaveBeenCalledTimes(1));

    fireEvent.wheel(sidebar, { deltaX: 80, deltaY: 120 });
    fireEvent.wheel(sidebar, { deltaX: 200, ctrlKey: true });
    fireEvent.wheel(sidebar, { deltaX: 20 });
    fireEvent.wheel(sidebar, { deltaX: 20 });
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(listEvents).toHaveBeenCalledTimes(1);
  });

  it("moves the day with horizontal touch swipes but not taps or vertical drags", async () => {
    const { listEvents, sidebar, dayOf } = renderSwipeSidebar();
    await waitFor(() => expect(listEvents).toHaveBeenCalledTimes(1));
    const swipe = (fromX: number, toX: number, fromY = 200, toY = 200, pointerType = "touch") => {
      fireEvent.pointerDown(sidebar, { pointerId: 1, pointerType, isPrimary: true, clientX: fromX, clientY: fromY });
      fireEvent.pointerUp(sidebar, { pointerId: 1, pointerType, isPrimary: true, clientX: toX, clientY: toY });
    };

    swipe(200, 195);
    swipe(200, 150, 100, 300);
    swipe(300, 100, 200, 200, "mouse");
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(listEvents).toHaveBeenCalledTimes(1);

    swipe(300, 150);
    await waitFor(() => expect(listEvents).toHaveBeenCalledTimes(2));
    expect(dayOf(1)).toBeGreaterThan(dayOf(0));

    swipe(150, 300);
    await waitFor(() => expect(listEvents).toHaveBeenCalledTimes(3));
    expect(dayOf(2)).toBe(dayOf(0));
  });

  it("renders short meetings compactly with title and time on one line", async () => {
    vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({
      events: [
        {
          id: "standup",
          accountId: "calendar@example.com",
          title: "Standup",
          start: "2026-09-18T09:00:00-07:00",
          end: "2026-09-18T09:15:00-07:00",
          allDay: false,
        },
        {
          id: "sync",
          accountId: "calendar@example.com",
          title: "Sync",
          start: "2026-09-18T10:00:00-07:00",
          end: "2026-09-18T10:30:00-07:00",
          allDay: false,
        },
        {
          id: "review",
          accountId: "calendar@example.com",
          title: "Review",
          start: "2026-09-18T11:00:00-07:00",
          end: "2026-09-18T12:00:00-07:00",
          allDay: false,
        },
      ],
      errors: [],
    });
    render(<CalendarSidebar onClose={vi.fn()} onOpenSettings={vi.fn()} />);
    await screen.findByRole("complementary", { name: "Schedule" });
    await waitFor(() => expect(screen.getByText("Standup")).toBeInTheDocument());

    const standup = screen.getByText("Standup").closest("button");
    const sync = screen.getByText("Sync").closest("button");
    const review = screen.getByText("Review").closest("button");

    expect(standup).toHaveClass("calendar-schedule-event-compact", "calendar-schedule-event-tight");
    expect(sync).toHaveClass("calendar-schedule-event-compact");
    expect(sync).not.toHaveClass("calendar-schedule-event-tight");
    expect(review).not.toHaveClass("calendar-schedule-event-compact");
    const standupTime = standup?.querySelector("span")?.textContent ?? "";
    expect(standupTime.match(/\b(?:am|pm)\b/gi)).toHaveLength(1);
    expect(standupTime).toMatch(/\b(?:am|pm)$/i);
  });

  it("shows event details and dismisses the viewer before the sidebar", async () => {
    const onClose = vi.fn();
    const onOpenSettings = vi.fn();
    vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({
      events: [
        {
          id: "planning",
          accountId: "calendar@example.com",
          title: "Product planning",
          start: "2026-09-18T10:00:00-07:00",
          end: "2026-09-18T11:00:00-07:00",
          allDay: false,
          location: "Room 4B",
          attendees: ["jane@example.com"],
          description: "Review the fall roadmap.<br/>Phone: +1 262-735-5488, PIN: 812868058",
          conferenceUrl: "https://meet.google.com/abc-defg-hij",
        },
      ],
      errors: [],
    });
    render(<CalendarSidebar onClose={onClose} onOpenSettings={onOpenSettings} />);

    fireEvent.click(await screen.findByRole("button", { name: /Product planning/ }));
    const viewer = await screen.findByRole("dialog", { name: "Product planning details" });
    expect(viewer).toHaveTextContent("Room 4B");
    expect(within(viewer).getByText("1 attendee")).toBeInTheDocument();
    expect(viewer).toHaveTextContent("Review the fall roadmap.");
    expect(viewer).toHaveTextContent("Phone: +1 262-735-5488, PIN: 812868058");
    expect(viewer).not.toHaveTextContent("<br");
    expect(viewer).toHaveTextContent("calendar@example.com");

    fireEvent.click(screen.getByRole("link", { name: "Join video meeting" }));
    expect(openUrl).toHaveBeenCalledWith("https://meet.google.com/abc-defg-hij");

    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("dialog", { name: "Product planning details" })).not.toBeInTheDocument();
    expect(screen.getByRole("complementary", { name: "Schedule" })).toBeInTheDocument();
    expect(onClose).not.toHaveBeenCalled();

    fireEvent.click(screen.getByRole("button", { name: /Product planning/ }));
    expect(screen.getByRole("dialog", { name: "Product planning details" })).toBeInTheDocument();
    fireEvent.pointerDown(document.body);
    expect(screen.queryByRole("dialog", { name: "Product planning details" })).not.toBeInTheDocument();
  });

  it("restores the saved calendar scroll position after a remount", async () => {
    vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] });

    const firstRender = render(<CalendarSidebar onClose={vi.fn()} onOpenSettings={vi.fn()} />);
    const firstSidebar = await screen.findByRole("complementary", { name: "Schedule" });
    const firstGrid = firstSidebar.querySelector<HTMLElement>(".calendar-grid-scroll");
    expect(firstGrid).not.toBeNull();
    await waitFor(() => expect(firstGrid?.scrollTop).toBe(7 * 64));

    if (firstGrid) {
      firstGrid.scrollTop = 9 * 64;
      fireEvent.scroll(firstGrid);
    }
    expect(localStorage.getItem(CALENDAR_SCROLL_TOP_KEY)).toBe(String(9 * 64));
    firstRender.unmount();

    render(<CalendarSidebar onClose={vi.fn()} onOpenSettings={vi.fn()} />);
    const restoredSidebar = await screen.findByRole("complementary", { name: "Schedule" });
    const restoredGrid = restoredSidebar.querySelector<HTMLElement>(".calendar-grid-scroll");
    await waitFor(() => expect(restoredGrid?.scrollTop).toBe(9 * 64));
  });

  it("shows a short Calendar API error without rendering the provider response", async () => {
    const onClose = vi.fn();
    const onOpenSettings = vi.fn();
    const diagnostics = vi.spyOn(console, "error").mockImplementation(() => {});
    vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({
      events: [],
      errors: [
        "calendar@example.com: Google Calendar returned 404 Not Found: <html><body>Provider error</body></html>",
      ],
    });
    render(<CalendarSidebar onClose={onClose} onOpenSettings={onOpenSettings} />);

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent(
      "Calendar couldn’t be loaded. Try again or reconnect in Calendar Accounts.",
    );
    expect(alert).not.toHaveTextContent("404 Not Found");
    expect(alert).not.toHaveTextContent("Provider error");
    expect(diagnostics).toHaveBeenCalledWith(
      "Calendar schedule load failed:",
      expect.arrayContaining([expect.stringContaining("<html>")]),
    );
    expect(alert.closest(".calendar-grid")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Calendar Accounts" }));
    expect(onOpenSettings).toHaveBeenCalled();
  });

  it("hides the close control and ignores Escape when embedded", async () => {
    vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] });
    const onClose = vi.fn();
    render(
      <CalendarSidebar
        embedded
        onClose={onClose}
        onOpenSettings={vi.fn()}
      />,
    );

    await screen.findByRole("complementary", { name: "Schedule" });
    expect(screen.queryByRole("button", { name: "Close calendar" })).not.toBeInTheDocument();

    fireEvent.keyDown(window, { key: "Escape" });
    expect(onClose).not.toHaveBeenCalled();
  });

  it("builds an exact local-day request", () => {
    const request = scheduleRequestFor(new Date(2026, 8, 18, 15, 30));
    const start = new Date(request.timeMin);
    const end = new Date(request.timeMax);

    expect(start.getHours()).toBe(0);
    expect(start.getMinutes()).toBe(0);
    expect(end.getTime() - start.getTime()).toBeGreaterThanOrEqual(23 * 60 * 60 * 1000);
    expect(end.getTime() - start.getTime()).toBeLessThanOrEqual(25 * 60 * 60 * 1000);
    expect(request.timeZone).toBeTruthy();
  });

describe("calendar sidebar opened on a day", () => {
  afterEach(cleanup);

  it("starts on the requested day and leaves finding times to the scheduling cards", async () => {
    const find = vi.spyOn(mailClient, "findAvailability");
    vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] });
    const day = new Date(2099, 8, 23, 12);
    render(<CalendarSidebar onClose={vi.fn()} onOpenSettings={vi.fn()} initialDate={day} />);

    const sidebar = screen.getByRole("complementary", { name: "Schedule" });
    expect(within(sidebar).getByRole("heading", { level: 2 })).toHaveTextContent(new Intl.DateTimeFormat(undefined, { weekday: "short", month: "short", day: "numeric" }).format(day));
    await waitFor(() => expect(within(sidebar).getByText("No events scheduled.")).toBeInTheDocument());
    expect(within(sidebar).queryByText("Find a time")).not.toBeInTheDocument();
    expect(within(sidebar).queryByRole("button", { name: "Check Schedule" })).not.toBeInTheDocument();
    expect(find).not.toHaveBeenCalled();
  });
});

});
