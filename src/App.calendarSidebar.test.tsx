import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { App } from "./App";
import { clearScheduleCache } from "./calendarScheduleCache";
import { mailClient } from "./data/client";
import { dayRequests } from "./test/scheduleRequests";
import { mockConnectedCalendar } from "./test/appHarness";

vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: vi.fn() }));

// The schedule sidebar's own rules are CalendarSidebar.test.tsx's, and the
// workspace rules (T, remembered column, no calendar) are useWorkspaces.test.ts's.
// These check the wiring between the sidebar, the workspaces and the app.
describe("the schedule sidebar in the app", () => {
  afterEach(() => {
    cleanup();
    clearScheduleCache();
    vi.restoreAllMocks();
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
    const today = new Date();
    const listEvents = vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({
      events: [
        {
          id: "planning",
          accountId: "calendar@example.com",
          title: "Product planning",
          start: new Date(today.getFullYear(), today.getMonth(), today.getDate(), 10).toISOString(),
          end: new Date(today.getFullYear(), today.getMonth(), today.getDate(), 10, 30).toISOString(),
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

  it("remembers the schedule column across view changes and launches", async () => {
    mockConnectedCalendar()
    vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] });
    const first = render(<App />);
    await screen.findByRole("region", { name: "Inbox" });
    fireEvent.keyDown(window, { key: "t" });
    await screen.findByRole("complementary", { name: "Schedule" });
    // Mail keeps one right column: no extra grid column is added for the schedule.
    expect(first.container.querySelector("main")?.className).not.toMatch(/calendar-open|mail-context-open/);

    fireEvent.keyDown(window, { key: "3" });
    expect(screen.queryByRole("complementary", { name: "Schedule" })).not.toBeInTheDocument();
    // T in Tasks returns to Mail with the schedule in place of the conversation context.
    fireEvent.keyDown(window, { key: "T" });
    expect(await screen.findByRole("complementary", { name: "Schedule" })).toBeInTheDocument();
    expect(screen.getByRole("region", { name: "Inbox" })).toBeInTheDocument();
    expect(screen.getByRole("region", { name: "Conversation" })).toBeInTheDocument();
    expect(screen.queryByRole("complementary", { name: "Conversation context" })).not.toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Tasks" })).not.toBeInTheDocument();
    expect(first.container.querySelector("main")?.className).not.toMatch(/calendar-open|mail-context-open/);

    fireEvent.keyDown(window, { key: "3" });
    expect(screen.queryByRole("complementary", { name: "Schedule" })).not.toBeInTheDocument();
    fireEvent.keyDown(window, { key: "1" });
    expect(await screen.findByRole("complementary", { name: "Schedule" })).toBeInTheDocument();
    first.unmount();

    render(<App />);
    expect(await screen.findByRole("complementary", { name: "Schedule" })).toBeInTheDocument();
    expect(screen.queryByRole("complementary", { name: "Conversation context" })).not.toBeInTheDocument();
  });
});
