import { act } from "@testing-library/react";
import { CALENDAR_AVAILABILITY_CHANGED } from "./calendarAvailability";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AvailabilityProfileChoiceContext } from "./AvailabilityProfileChoice";
import { availabilityWithProfile, meetingAvailabilityProfileId } from "./settings";
import { MeetingScheduler, uncheckedNote } from "./MeetingScheduler";
import { clearScheduleCache } from "./calendarScheduleCache";
import { mailClient } from "./data/client";
import type { AvailabilityCandidate, AvailabilityPreferences, OfferedTimeHold } from "./domain";
import { OFFERED_HOLDS_CHANGED } from "./offeredHolds";
import { searchedRange, shiftedRange, SLOTS_PER_DAY, TIGHT_BREAK_MINUTES, type SchedulePlan } from "./scheduling";

function callArgs<A extends unknown[]>(mock: { mock: { calls: readonly A[] } }, index = 0): A {
  const call = mock.mock.calls[index];
  if (!call) throw new Error(`expected call ${index}`);
  return call;
}

const preferences: AvailabilityPreferences = {
  timeZone: "America/New_York",
  workingWindows: [1, 2, 3, 4, 5].map((weekday) => ({ weekday, start: "09:00", end: "17:00" })),
  defaultDurationMinutes: 30,
  slotIncrementMinutes: 30,
  driveTimeBufferMinutes: 0,
  minimumNoticeMinutes: 60,
  meetingBreakMinutes: 0,
  maxMeetingsPerDay: 0,
};
const later = (hours: number) => new Date(Date.now() + hours * 3_600_000).toISOString();
const specific: SchedulePlan = { query: { kind: "specific", start: later(26), end: later(26.5) }, durationMinutes: 30, timeZoneAssumed: false };
const range: SchedulePlan = { query: { kind: "range", start: later(1), end: later(7 * 24) }, durationMinutes: 45, timeZoneAssumed: true };
const candidate = (hours: number): AvailabilityCandidate => ({ start: later(hours), end: later(hours + 0.75), status: "verified" });

function renderScheduler(plan: SchedulePlan, overrides: Partial<Parameters<typeof MeetingScheduler>[0]> = {}) {
  const handlers = {
    onAddToCalendar: vi.fn(), onReplyWithTimes: vi.fn(), onConfirmTime: vi.fn(), onOpenCalendarSettings: vi.fn(),
  };
  render(<MeetingScheduler plan={plan} preferences={preferences} calendarConnected {...handlers} {...overrides} />);
  return handlers;
}

describe("MeetingScheduler", () => {
  beforeEach(clearScheduleCache);
  afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.useRealTimers(); });

  // Pins only Date so range math is deterministic while findBy/waitFor keep real timeouts.
  // Tests run with TZ=America/New_York (vite.config.ts), so 14:00Z is 10:00 local.
  const NOW = "2026-09-29T14:00:00.000Z";
  const pinClock = () => { vi.useFakeTimers({ toFake: ["Date"] }); vi.setSystemTime(new Date(NOW)); };
  const at = (iso: string, hours: number) => new Date(Date.parse(iso) + hours * 3_600_000).toISOString();

  it("checks stale selections before inserting and hides them when restoring the search", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    const clock = "2026-12-09T14:55:00Z";
    vi.setSystemTime(new Date(clock));
    const plan: SchedulePlan = {
      query: { kind: "range", start: clock, end: at(clock, 24) },
      durationMinutes: 30, timeZoneAssumed: false,
    };
    const opening = (start: string): AvailabilityCandidate => ({ start, end: at(start, 0.5), status: "verified" });
    const near = opening("2026-12-09T15:00:00Z");
    const next = opening("2026-12-09T16:00:00Z");
    const later = opening("2026-12-09T17:00:00Z");
    const find = vi.spyOn(mailClient, "findAvailability").mockResolvedValue({
      candidates: [near, next, later], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [],
    });
    vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] });
    const handlers = renderScheduler(plan, { intoDraft: true, preferences: { ...preferences, minimumNoticeMinutes: 60 } });

    const insert = await screen.findByRole("button", { name: "Insert 2 Times" });
    expect(find).toHaveBeenCalledWith(expect.objectContaining({ preferences: expect.objectContaining({ minimumNoticeMinutes: 60 }) }));
    expect(screen.queryByRole("checkbox", { name: /10:00/ })).not.toBeInTheDocument();

    vi.setSystemTime(new Date("2026-12-09T15:01:00Z"));
    fireEvent.click(insert);
    expect(handlers.onReplyWithTimes).not.toHaveBeenCalled();
    await waitFor(() => expect(find).toHaveBeenCalledTimes(2));
    expect(await screen.findByRole("button", { name: "Insert 1 Time" })).toBeEnabled();
    expect(screen.queryByRole("checkbox", { name: /11:00/ })).not.toBeInTheDocument();

    cleanup();
    // The cached backend response still contains the stale times.
    find.mockImplementationOnce(() => new Promise(() => {}));
    renderScheduler(plan);
    expect(await screen.findAllByRole("checkbox", { name: /Include/ })).toHaveLength(1);
    expect(screen.getByRole("checkbox", { name: /12:00/ })).toBeChecked();
  });

  it("uses the drive time setting for exact checks and alternative time suggestions", async () => {
    const check = vi.spyOn(mailClient, "checkProposedTime").mockResolvedValue({ status: "conflicting", conflicts: [], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
    vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] });
    const find = vi.spyOn(mailClient, "findAvailability").mockResolvedValue({ candidates: [], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
    renderScheduler(specific, { preferences: { ...preferences, driveTimeBufferMinutes: 30 } });
    await waitFor(() => expect(check).toHaveBeenCalledWith(expect.objectContaining({ driveTimeBufferMinutes: 30 })));
    fireEvent.click(await screen.findByRole("button", { name: "Find Other Times" }));
    await waitFor(() => expect(find).toHaveBeenCalledWith(expect.objectContaining({ preferences: expect.objectContaining({ driveTimeBufferMinutes: 30 }) })));
  });

  it("confirms a free exact time and offers to add it, reply that it works, or find other times in place", async () => {
    const check = vi.spyOn(mailClient, "checkProposedTime").mockResolvedValue({ status: "free", conflicts: [], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
    vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] });
    const find = vi.spyOn(mailClient, "findAvailability").mockResolvedValue({ candidates: [candidate(50)], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
    const handlers = renderScheduler(specific);

    expect(await screen.findByText("You’re free")).toBeInTheDocument();
    expect(check).toHaveBeenCalledWith({ start: specific.query!.start, end: specific.query!.end, timeZone: "America/New_York", driveTimeBufferMinutes: 0 });
    // A single exact time opens its day so neighbors are visible without an extra click.
    expect(await screen.findByText("This time")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Add to Calendar" }));
    expect(handlers.onAddToCalendar).toHaveBeenCalledWith(specific.query);
    fireEvent.click(screen.getByRole("button", { name: "Reply “That Works”" }));
    expect(handlers.onConfirmTime).toHaveBeenCalledWith(specific.query);
    expect(screen.queryByRole("button", { name: "More Times" })).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Find Other Times" }));
    expect(await screen.findByRole("group", { name: "Open times" })).toBeInTheDocument();
    expect(find).toHaveBeenCalledTimes(1);
  });

  it("flags a tight break on an exact time and keeps the day open when it conflicts", async () => {
    pinClock();
    const start = at(NOW, 26);
    const end = at(start, 0.5);
    vi.spyOn(mailClient, "checkProposedTime").mockResolvedValue({
      status: "conflicting", conflicts: [{ start, end }], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [],
    });
    const list = vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({
      events: [
        { id: "overlap", accountId: "you@example.com", title: "Design crit", allDay: false, start, end },
        // Ten minutes after the slot ends — short enough to flag beside the conflict.
        { id: "after", accountId: "you@example.com", title: "Interview", allDay: false, start: at(end, 10 / 60), end: at(end, 1) },
      ],
      errors: [],
    });
    renderScheduler({ query: { kind: "specific", start, end }, durationMinutes: 30, timeZoneAssumed: false });
    expect(await screen.findByText("Conflicts with Design crit")).toBeInTheDocument();
    expect(screen.getByText("Tight")).toBeInTheDocument();
    expect(screen.getByText("This time")).toBeInTheDocument();
    expect(screen.getByText("Interview")).toBeInTheDocument();
    // The day agrees with the status line, and the check's read of it is reused.
    expect(screen.getByText("Conflicts with this time")).toBeInTheDocument();
    expect(screen.queryByText("Overlaps, but doesn’t block this time")).not.toBeInTheDocument();
    expect(list).toHaveBeenCalledTimes(1);
  });

  it.each([
    { when: "on a later day", start: at(NOW, 26), rangeStart: "2026-09-30T04:00:00.000Z", rangeEnd: "2026-10-14T04:00:00.000Z" },
    { when: "later today", start: at(NOW, 2), rangeStart: NOW, rangeEnd: "2026-10-13T14:00:00.000Z" },
  ])("names the conflicting events and switches to a search for other times $when", async ({ start, rangeStart, rangeEnd }) => {
    pinClock();
    const conflicting: SchedulePlan = { query: { kind: "specific", start, end: at(start, 0.5) }, durationMinutes: 30, timeZoneAssumed: false };
    vi.spyOn(mailClient, "checkProposedTime").mockResolvedValue({ status: "conflicting", conflicts: [{ start, end: at(start, 0.5) }], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
    vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({
      events: [
        { id: "crit", accountId: "you@example.com", title: "Design crit", allDay: false, start, end: at(start, 0.5) },
        { id: "holiday", accountId: "you@example.com", title: "Offsite", allDay: true, start: "2026-01-01", end: "2026-01-02" },
      ],
      errors: [],
    });
    const find = vi.spyOn(mailClient, "findAvailability").mockResolvedValue({ candidates: [{ start: at(NOW, 30), end: at(NOW, 30.75), status: "verified" }], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
    renderScheduler(conflicting);

    expect(await screen.findByText("Conflicts with Design crit")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Reply “That Works”" })).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Find Other Times" }));
    expect(await screen.findByRole("group", { name: "Open times" })).toBeInTheDocument();
    // The search starts at the conflict's local midnight, but never in the past.
    expect(find).toHaveBeenCalledWith(expect.objectContaining({ rangeStart, rangeEnd, maxPerDay: SLOTS_PER_DAY }));
  });

  it("searches a range the email asked for alone, and past it again after moving to later days", async () => {
    const find = vi.spyOn(mailClient, "findAvailability").mockResolvedValue({
      candidates: [candidate(20)], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [],
    });
    renderScheduler({ ...range, rangeStated: true });
    await screen.findByRole("group", { name: "Open times" });
    // Show More never offers days after the ones asked for.
    const stated = find.mock.lastCall![0];
    expect(stated).toMatchObject({ rangeStart: range.query!.start, rangeEnd: range.query!.end });
    expect(stated.shownRangeEnd).toBeUndefined();
    // Later days are the user's own range, searched one span further like any other.
    fireEvent.click(screen.getByRole("button", { name: "Later" }));
    await waitFor(() => expect(find).toHaveBeenCalledTimes(2));
    const shifted = shiftedRange(range.query!, 1);
    expect(find.mock.lastCall![0]).toMatchObject({ rangeStart: shifted.start, rangeEnd: searchedRange(shifted).end, shownRangeEnd: shifted.end });
  });

  it("moves on to the days after a stated range once its times run out, and says how much of the list is shown", async () => {
    const find = vi.spyOn(mailClient, "findAvailability").mockResolvedValue({
      candidates: [candidate(20), candidate(44), candidate(68), candidate(92)], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [],
    });
    renderScheduler({ ...range, rangeStated: true });
    const group = await screen.findByRole("group", { name: "Open times" });
    expect(screen.getByText(/^Showing 3 of 4 times through /)).toBeInTheDocument();
    // Show More still has times of this range to add, so it does not offer the next one yet.
    expect(screen.getByRole("button", { name: "Show 1 More" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Show 1 More" }));
    expect(within(group).getAllByRole("checkbox")).toHaveLength(4);
    expect(screen.getByText(/^Showing 4 of 4 times through /)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /^Show \d+ More$/ })).not.toBeInTheDocument();

    // With every time shown, the button names the next days instead and searches them, as the Later arrow does.
    const next = shiftedRange(range.query!, 1);
    const label = new Intl.DateTimeFormat(undefined, { month: "short", day: "numeric", timeZone: "America/New_York" }).formatRange(new Date(next.start), new Date(Date.parse(next.end) - 1));
    fireEvent.click(screen.getByRole("button", { name: `Show ${label}` }));
    await waitFor(() => expect(find).toHaveBeenCalledTimes(2));
    expect(find.mock.lastCall![0]).toMatchObject({ rangeStart: next.start, rangeEnd: searchedRange(next).end, shownRangeEnd: next.end });
    expect(screen.getByRole("button", { name: "Earlier" })).toBeEnabled();
  });

  it("skips the days it already offered past an unstated range when the times run out", async () => {
    const find = vi.spyOn(mailClient, "findAvailability").mockResolvedValue({
      candidates: [candidate(20)], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [],
    });
    renderScheduler(range);
    await screen.findByRole("group", { name: "Open times" });
    // The search reached one span past the range, so that is where the search resumes.
    const resumed = shiftedRange(range.query!, 2);
    expect(screen.getByRole("button", { name: /^Show \D{3} \d+/ })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: /^Show \D{3} \d+/ }));
    await waitFor(() => expect(find).toHaveBeenCalledTimes(2));
    expect(find.mock.lastCall![0]).toMatchObject({ rangeStart: resumed.start, shownRangeEnd: resumed.end });
  });

  it("shows each offered time's date and time in separate columns that still read as one phrase", async () => {
    vi.spyOn(mailClient, "findAvailability").mockResolvedValue({
      candidates: [candidate(20)], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [],
    });
    renderScheduler(range);
    const group = await screen.findByRole("group", { name: "Open times" });
    const row = within(group).getByRole("button");
    const date = row.querySelector(".meeting-slot-date")!;
    const time = row.querySelector(".meeting-slot-time")!;
    expect(date.textContent).toMatch(/^\w{3}, \w{3} \d+$/);
    expect(time.textContent).toMatch(/\d:\d\d/);
    expect(date.parentElement).toBe(time.parentElement);
    // Assistive technology and copying still get "Day · Time".
    expect(row).toHaveTextContent(`${date.textContent} · ${time.textContent}`);
    expect(within(group).getByRole("checkbox")).toHaveAccessibleName(`Include ${date.textContent} · ${time.textContent}`);
  });

  it("offers open times spread across the range, each with a checkbox to include it, without booking any", async () => {
    const days = [candidate(20), candidate(44), candidate(68), candidate(92)];
    const find = vi.spyOn(mailClient, "findAvailability").mockResolvedValue({
      candidates: days, checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [],
    });
    const handlers = renderScheduler(range);

    const slots = within(await screen.findByRole("group", { name: "Open times" })).getAllByRole("checkbox");
    expect(slots).toHaveLength(3);
    expect(find).toHaveBeenCalledWith({
      // One more span is searched for Show More, and the cap keeps the shown range's times first.
      rangeStart: range.query!.start, rangeEnd: searchedRange(range.query!).end, shownRangeEnd: range.query!.end, maxPerDay: SLOTS_PER_DAY,
      preferences: { ...preferences, defaultDurationMinutes: 45 },
    });
    expect(screen.queryByText(/assumed/i)).not.toBeInTheDocument();
    expect(screen.getByRole("combobox", { name: "Meeting Length" })).toHaveValue("45");
    // The ways to narrow the times come before the times; the reply is the main action.
    const hours = screen.getByRole("group", { name: "Part of the day" });
    expect(hours.compareDocumentPosition(screen.getByRole("group", { name: "Open times" })) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(within(hours).getByRole("button", { name: "Any Time" })).toHaveAttribute("aria-pressed", "true");
    // The main action counts the chosen times, so toggling one visibly changes what it will send.
    expect(screen.getByRole("button", { name: "Draft Reply With 3 Times" })).toHaveClass("btn-primary");
    // Every calendar answered, so nothing warns that a time may conflict.
    expect(screen.queryByRole("note")).not.toBeInTheDocument();
    expect(slots.every((slot) => (slot as HTMLInputElement).checked)).toBe(true);
    // Offered times are proposals; nothing is booked until the other side picks one.
    expect(screen.queryByRole("button", { name: "Add to Calendar" })).not.toBeInTheDocument();

    const firstSlot = slots[0];
    const secondSlot = slots[1];
    const thirdSlot = slots[2];
    if (!firstSlot || !secondSlot || !thirdSlot) throw new Error("expected three slots");
    fireEvent.click(secondSlot);
    fireEvent.click(thirdSlot);
    expect(slots[0]).toBeChecked();
    expect(slots[1]).not.toBeChecked();
    fireEvent.click(screen.getByRole("button", { name: "Draft Reply With 1 Time" }));
    expect(handlers.onReplyWithTimes).toHaveBeenCalledWith([days[0]]);
    expect(handlers.onAddToCalendar).not.toHaveBeenCalled();

    fireEvent.click(firstSlot);
    expect(screen.getByRole("button", { name: "Draft Reply With Times" })).toBeDisabled();

    // A different length searches again at that length.
    fireEvent.change(screen.getByRole("combobox", { name: "Meeting Length" }), { target: { value: "60" } });
    await waitFor(() => expect(find).toHaveBeenLastCalledWith(expect.objectContaining({ preferences: { ...preferences, defaultDurationMinutes: 60 } })));
    expect(screen.getByRole("combobox", { name: "Meeting Length" })).toHaveValue("60");
  });

  it("does not show an assumed time zone line on a specific-time suggestion", async () => {
    vi.spyOn(mailClient, "checkProposedTime").mockResolvedValue({ status: "free", conflicts: [], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
    vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] });
    renderScheduler({ ...specific, timeZoneAssumed: true });
    expect(await screen.findByText("You’re free")).toBeInTheDocument();
    expect(screen.queryByText(/assumed/i)).not.toBeInTheDocument();
  });

  it("does not check anything without a connected calendar", () => {
    const check = vi.spyOn(mailClient, "checkProposedTime");
    const handlers = renderScheduler(specific, { calendarConnected: false });
    expect(screen.getByText("Connect a calendar to check times for this meeting.")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Calendar Settings" }));
    expect(handlers.onOpenCalendarSettings).toHaveBeenCalled();
    expect(check).not.toHaveBeenCalled();
  });

  it("explains a passed time and can search new times instead", async () => {
    pinClock();
    const find = vi.spyOn(mailClient, "findAvailability").mockResolvedValue({ candidates: [], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
    renderScheduler({ query: null, durationMinutes: 30, timeZoneAssumed: false });
    expect(screen.getByText("That time has already passed.")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Find New Times" }));
    expect(await screen.findByText("No open times within the selected hours for this range.")).toBeInTheDocument();
    expect(find).toHaveBeenCalledTimes(1);
    expect(find).toHaveBeenCalledWith(expect.objectContaining({ rangeStart: NOW, rangeEnd: "2026-10-13T14:00:00.000Z" }));
  });

  it("names the calendars it could not check once for the whole list, not on each time", async () => {
    const partial = (hours: number): AvailabilityCandidate => ({ ...candidate(hours), status: "partiallyChecked" });
    vi.spyOn(mailClient, "findAvailability").mockResolvedValue({
      candidates: [partial(20), partial(44), partial(68)], checkedCalendarCount: 1, totalCalendarCount: 2, uncheckedCalendars: ["Team Shared"], errors: [],
    });
    const handlers = renderScheduler(range);
    const slots = within(await screen.findByRole("group", { name: "Open times" })).getAllByRole("button");
    expect(slots.some((slot) => /calendar/i.test(slot.textContent ?? ""))).toBe(false);
    const note = screen.getByRole("note");
    expect(note).toHaveTextContent("Couldn’t check Team Shared, so these times may conflict with it.");
    fireEvent.click(within(note).getByRole("button", { name: "Calendar Settings" }));
    expect(handlers.onOpenCalendarSettings).toHaveBeenCalled();
  });

  it("identifies accounts and shows failure details, then refreshes when availability settings change", async () => {
    const first = "Personal (work@example.com)";
    const second = "Personal (home@example.com)";
    const find = vi.spyOn(mailClient, "findAvailability").mockResolvedValue({
      candidates: [{ ...candidate(20), status: "partiallyChecked" }], checkedCalendarCount: 1, totalCalendarCount: 3,
      uncheckedCalendars: [first, second], errors: [`${first}: notFound`, `${second}: internalError`],
    });
    renderScheduler(range);
    const note = await screen.findByRole("note");
    expect(note).toHaveTextContent(first);
    expect(note).toHaveTextContent(second);
    fireEvent.click(screen.getByText("Calendar check details"));
    expect(screen.getByText(`${first}: notFound`)).toBeVisible();
    expect(screen.getByText(`${second}: internalError`)).toBeVisible();
    find.mockResolvedValue({ candidates: [candidate(20)], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
    act(() => { window.dispatchEvent(new Event(CALENDAR_AVAILABILITY_CHANGED)); });
    await waitFor(() => expect(screen.queryByRole("note")).not.toBeInTheDocument());
    expect(screen.queryByText("Calendar check details")).not.toBeInTheDocument();
  });

  it("identifies inaccessible calendars even when there are no open times", async () => {
    vi.spyOn(mailClient, "findAvailability").mockResolvedValue({
      candidates: [], checkedCalendarCount: 1, totalCalendarCount: 2, uncheckedCalendars: ["alex@example.com"], errors: [],
    });
    renderScheduler(range, { coworkers: { accountId: "me@example.com", emails: ["alex@example.com"] } });
    expect(await screen.findByText("No open times within the selected hours for this range.")).toBeInTheDocument();
    expect(screen.getByRole("note")).toHaveTextContent("Couldn’t check alex@example.com");
  });

  it("says when no calendar could be checked for a range", async () => {
    vi.spyOn(mailClient, "findAvailability").mockResolvedValue({
      candidates: [{ ...candidate(20), status: "unverified" }], checkedCalendarCount: 0, totalCalendarCount: 0, uncheckedCalendars: [], errors: [],
    });
    renderScheduler(range);
    expect(await screen.findByRole("note")).toHaveTextContent("No calendar could be checked, so these times may conflict.");
  });

  it("names the calendars an exact time could not be checked against", async () => {
    vi.spyOn(mailClient, "checkProposedTime").mockResolvedValue({
      status: "partiallyChecked", conflicts: [], checkedCalendarCount: 1, totalCalendarCount: 3, uncheckedCalendars: ["Team Shared", "work@example.com"], errors: [],
    });
    vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] });
    renderScheduler(specific);
    expect(await screen.findByText("Free on the calendars that could be checked")).toBeInTheDocument();
    expect(screen.getByRole("note")).toHaveTextContent("Couldn’t check Team Shared and work@example.com, so this time may conflict with them.");
  });

  it("describes unchecked calendars even when their names are unknown", () => {
    expect(uncheckedNote([], "these times")).toBe("Some calendars couldn’t be checked, so these times may conflict with them.");
  });

  it("keeps a failed check retryable", async () => {
    const check = vi.spyOn(mailClient, "checkProposedTime")
      .mockRejectedValueOnce(new Error("Google Calendar request failed (503)."))
      .mockResolvedValueOnce({ status: "partiallyChecked", conflicts: [], checkedCalendarCount: 1, totalCalendarCount: 2, uncheckedCalendars: [], errors: [] });
    vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] });
    renderScheduler(specific);
    expect(await screen.findByRole("alert")).toHaveTextContent("Google Calendar request failed (503).");
    fireEvent.click(screen.getByRole("button", { name: "Try Again" }));
    expect(await screen.findByText("Free on the calendars that could be checked")).toBeInTheDocument();
    await waitFor(() => expect(check).toHaveBeenCalledTimes(2));
  });
  it("adds an announced event as given, without offering other times or a reply", async () => {
    vi.spyOn(mailClient, "checkProposedTime").mockResolvedValue({ status: "conflicting", conflicts: [], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
    vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] } as never);
    const handlers = renderScheduler({ ...specific, announced: true });

    expect(await screen.findByText(/Conflicts with/)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Add to Calendar" }));
    expect(handlers.onAddToCalendar).toHaveBeenCalledWith(specific.query);
    expect(screen.queryByRole("button", { name: "Find Other Times" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Reply “That Works”" })).not.toBeInTheDocument();
  });

  it("requires times for a date-only event without checking availability", () => {
    const check = vi.spyOn(mailClient, "checkProposedTime");
    const search = vi.spyOn(mailClient, "findAvailability");
    const handlers = renderScheduler({ query: null, day: "2026-11-07", durationMinutes: 30, timeZoneAssumed: false, announced: true });

    expect(screen.getByText("Sat, Nov 7 · Time not set")).toBeInTheDocument();
    expect(screen.queryByText("Checking your calendar…")).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Add to Calendar" }));
    expect(handlers.onAddToCalendar).toHaveBeenCalledWith({ start: "2026-11-07", end: "2026-11-07", allDay: false, timeUnspecified: true });
    expect(check).not.toHaveBeenCalled();
    expect(search).not.toHaveBeenCalled();
  });

  it("asks for a date for an announced event that has none, and never offers new times once it has passed", () => {
    const search = vi.spyOn(mailClient, "findAvailability");
    renderScheduler({ query: null, undated: true, durationMinutes: 30, timeZoneAssumed: false, announced: true });
    expect(screen.getByText("No date yet. Use Edit to set one.")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Add to Calendar" })).not.toBeInTheDocument();
    cleanup();
    renderScheduler({ query: null, durationMinutes: 30, timeZoneAssumed: false, announced: true });
    expect(screen.getByText("This event has already happened.")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Find New Times" })).not.toBeInTheDocument();
    expect(search).not.toHaveBeenCalled();
  });

  describe("choosing another availability profile", () => {
    function MealHarness({ associated = true }: { associated?: boolean }) {
      const [chosenId, setChosenId] = useState<string>();
      const profiles = {
        defaultProfile: { id: "work", name: "Meetings" },
        otherProfiles: [{ id: "lunch", name: "Lunch", workingWindows: [{ weekday: 2, start: "12:00", end: "13:30" }], defaultDurationMinutes: 60 }],
        accountDefaults: {}, meetingTypeProfiles: associated ? { lunch: "lunch" } : {},
      };
      return <AvailabilityProfileChoiceContext.Provider value={{ profiles: [profiles.defaultProfile, ...profiles.otherProfiles],
        selectedId: chosenId ?? "work", scope: "message", onSelect: setChosenId, manual: Boolean(chosenId), onReset: () => setChosenId(undefined),
        forMeetingType: (type) => {
          const id = meetingAvailabilityProfileId(profiles, null, chosenId, type);
          return { selectedId: id, preferences: availabilityWithProfile({ ...preferences, driveTimeBufferMinutes: 15 }, profiles, id ?? "work") };
        },
      }}>
        <MeetingScheduler plan={{ ...range, meetingType: "lunch", durationIsDefault: true }} preferences={preferences} calendarConnected
          onAddToCalendar={vi.fn()} onReplyWithTimes={vi.fn()} onConfirmTime={vi.fn()} onOpenCalendarSettings={vi.fn()} />
      </AvailabilityProfileChoiceContext.Provider>;
    }

    it("replaces meeting hours with lunch hours and retains buffers, with an explicit override and reset", async () => {
      const find = findOpenTimes();
      render(<MealHarness />);
      await waitFor(() => expect(find).toHaveBeenLastCalledWith(expect.objectContaining({ preferences: expect.objectContaining({
        workingWindows: [{ weekday: 2, start: "12:00", end: "13:30" }], defaultDurationMinutes: 60, driveTimeBufferMinutes: 15,
      }) })));
      expect(screen.getByRole("combobox", { name: "Hours" })).toHaveValue("lunch");
      fireEvent.change(screen.getByRole("combobox", { name: "Hours" }), { target: { value: "work" } });
      await waitFor(() => expect(find).toHaveBeenLastCalledWith(expect.objectContaining({ preferences: expect.objectContaining({ workingWindows: preferences.workingWindows }) })));
      const resetButton = screen.getByRole("button", { name: "Use Automatic Hours" });
      expect(resetButton).toHaveAccessibleDescription(/Clears your manual choice for this message/);
      const tooltipAnchor = resetButton.closest(".tooltip-anchor");
      expect(tooltipAnchor).toHaveClass("tooltip-bottom-start");
      expect(within(tooltipAnchor as HTMLElement).getByRole("tooltip")).toHaveTextContent("Return to automatic hours");
      fireEvent.click(resetButton);
      await waitFor(() => expect(find).toHaveBeenLastCalledWith(expect.objectContaining({ preferences: expect.objectContaining({ defaultDurationMinutes: 60 }) })));
      expect(screen.getByRole("combobox", { name: "Hours" })).toHaveValue("lunch");
    });

    it("requires a profile for an unconfigured meal rather than searching general hours", async () => {
      const find = findOpenTimes();
      render(<MealHarness associated={false} />);
      expect(screen.getByRole("status")).toHaveTextContent("Choose hours for this lunch invitation");
      expect(find).not.toHaveBeenCalled();
      expect(screen.queryByRole("button", { name: /Insert|Reply with/ })).not.toBeInTheDocument();
      fireEvent.change(screen.getByRole("combobox", { name: "Hours" }), { target: { value: "lunch" } });
      await waitFor(() => expect(find).toHaveBeenCalledTimes(1));
    });

    const church: AvailabilityPreferences = {
      ...preferences,
      workingWindows: [{ weekday: 2, start: "18:30", end: "21:00" }, { weekday: 6, start: "08:00", end: "12:00" }],
      defaultDurationMinutes: 60,
    };
    function ProfileHarness({ plan, profiles = [{ id: "work", name: "Work" }, { id: "church", name: "Church" }] }: { plan: SchedulePlan; profiles?: { id: string; name: string }[] }) {
      const [selectedId, setSelectedId] = useState("work");
      return <AvailabilityProfileChoiceContext.Provider value={{ profiles, selectedId, scope: "conversation", onSelect: setSelectedId }}>
        <MeetingScheduler plan={plan} preferences={selectedId === "church" ? church : preferences} calendarConnected
          onAddToCalendar={vi.fn()} onReplyWithTimes={vi.fn()} onConfirmTime={vi.fn()} onOpenCalendarSettings={vi.fn()} />
      </AvailabilityProfileChoiceContext.Provider>;
    }
    const findOpenTimes = () => vi.spyOn(mailClient, "findAvailability").mockResolvedValue({ candidates: [candidate(50)], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });

    it("searches again with the profile's hours and length, keeping the part of the day", async () => {
      const find = findOpenTimes();
      render(<ProfileHarness plan={{ ...range, durationMinutes: 30, durationIsDefault: true }} />);
      fireEvent.click(await screen.findByRole("button", { name: "Afternoons" }));
      const profile = await screen.findByRole("combobox", { name: "Hours" });
      expect(profile).toHaveAccessibleDescription();

      fireEvent.change(profile, { target: { value: "church" } });

      await waitFor(() => expect(find).toHaveBeenLastCalledWith(expect.objectContaining({
        preferences: expect.objectContaining({ workingWindows: [{ weekday: 2, start: "18:30", end: "21:00" }], defaultDurationMinutes: 60 }),
      })));
      expect(await screen.findByRole("button", { name: "Afternoons" })).toHaveAttribute("aria-pressed", "true");
      expect(screen.getByRole("combobox", { name: "Meeting Length" })).toHaveValue("60");
    });

    it("keeps a length the email stated", async () => {
      const find = findOpenTimes();
      render(<ProfileHarness plan={range} />);
      fireEvent.change(await screen.findByRole("combobox", { name: "Hours" }), { target: { value: "church" } });
      await waitFor(() => expect(find).toHaveBeenLastCalledWith(expect.objectContaining({
        preferences: expect.objectContaining({ workingWindows: church.workingWindows, defaultDurationMinutes: 45 }),
      })));
    });

    it("shows the selected hours even with only one profile", async () => {
      findOpenTimes();
      render(<ProfileHarness plan={range} profiles={[{ id: "work", name: "Work" }]} />);
      expect(await screen.findByRole("button", { name: "Afternoons" })).toBeInTheDocument();
      expect(screen.getByRole("combobox", { name: "Hours" })).toHaveValue("work");
    });
  });

  it("keeps its result when re-rendered with equal preferences", async () => {
    const check = vi.spyOn(mailClient, "checkProposedTime").mockResolvedValue({ status: "free", conflicts: [], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
    const handlers = { onAddToCalendar: vi.fn(), onReplyWithTimes: vi.fn(), onConfirmTime: vi.fn(), onOpenCalendarSettings: vi.fn() };
    const { rerender } = render(<MeetingScheduler plan={specific} preferences={preferences} calendarConnected {...handlers} />);
    expect(await screen.findByText("You’re free")).toBeInTheDocument();
    // A synced copy with the same values must not re-check (and flash) the card.
    rerender(<MeetingScheduler plan={specific} preferences={{ ...preferences, workingWindows: preferences.workingWindows.map((window) => ({ ...window })) }} calendarConnected {...handlers} />);
    expect(screen.getByText("You’re free")).toBeInTheDocument();
    expect(screen.queryByText("Checking your calendar…")).not.toBeInTheDocument();
    expect(check).toHaveBeenCalledTimes(1);
    // A real change still re-checks.
    rerender(<MeetingScheduler plan={specific} preferences={{ ...preferences, timeZone: "America/Chicago" }} calendarConnected {...handlers} />);
    await waitFor(() => expect(check).toHaveBeenCalledTimes(2));
  });
  describe("recognizing an event already on the calendar", () => {
    const START = "2026-11-17T21:00:00.000Z";
    const announcedPlan: SchedulePlan = { query: { kind: "specific", start: START, end: at(START, 2) }, durationMinutes: 120, timeZoneAssumed: false, announced: true };
    const identity = { title: "Entrepreneur Day 2026", location: "Energy Innovation Center - 1435 Bedford Ave, Pittsburgh, PA 15219, USA" };
    const standing = { id: "standing", accountId: "you@example.com", title: "Premier Labs Bi-Weekly Member Meeting", allDay: false, start: at(START, -0.5), end: at(START, 0.5) };
    const added = { id: "added", accountId: "you@example.com", title: "Entrepreneur Day 2026", allDay: false, start: START, end: at(START, 2), location: "1435 Bedford Ave, Pittsburgh, PA 15219" };
    const conflicting = () => vi.spyOn(mailClient, "checkProposedTime").mockResolvedValue({ status: "conflicting", conflicts: [{ start: START, end: at(START, 2) }], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });

    it("says the event is already added, names only the other overlaps, and makes adding it again deliberate", async () => {
      conflicting();
      vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [standing, added], errors: [] });
      const onOpenCalendarEvent = vi.fn();
      const handlers = renderScheduler(announcedPlan, { identity, onOpenCalendarEvent });

      expect(await screen.findByText("Already on your calendar")).toBeInTheDocument();
      expect(screen.getByText("Also overlaps Premier Labs Bi-Weekly Member Meeting")).toBeInTheDocument();
      // No status line calls it a conflict; the day still marks the other meeting as one.
      expect(screen.queryByText(/^Conflicts with (?!this time)/)).not.toBeInTheDocument();
      // In the day, the added event is this time; only the other meeting overlaps it.
      const day = screen.getByRole("region", { name: /November 17/ });
      expect(within(day).queryByText("Entrepreneur Day 2026")).not.toBeInTheDocument();
      expect(within(day).getByText("Premier Labs Bi-Weekly Member Meeting")).toBeInTheDocument();
      expect(within(day).getByText("Conflicts with this time")).toBeInTheDocument();
      expect(screen.queryByRole("button", { name: "Add to Calendar" })).not.toBeInTheDocument();
      expect(screen.queryByRole("button", { name: "Add Again" })).not.toBeInTheDocument();
      const open = screen.getByRole("button", { name: "Open in Calendar" });
      expect(open).toHaveClass("btn-primary");
      fireEvent.click(open);
      expect(onOpenCalendarEvent).toHaveBeenCalledWith(added);
      fireEvent.click(screen.getByRole("button", { name: "More actions" }));
      fireEvent.click(screen.getByRole("menuitem", { name: "Add Again" }));
      expect(handlers.onAddToCalendar).toHaveBeenCalledWith(announcedPlan.query);
      expect(screen.queryByRole("menu")).not.toBeInTheDocument();
    });

    it("lets a proposed meeting already on the calendar be confirmed when nothing else overlaps", async () => {
      conflicting();
      vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [{ ...added, title: "Invitation: Entrepreneur Day" }], errors: [] });
      renderScheduler({ ...announcedPlan, announced: false }, { identity });

      expect(await screen.findByText("Already on your calendar")).toBeInTheDocument();
      expect(screen.queryByText(/Also overlaps/)).not.toBeInTheDocument();
      expect(screen.getByRole("button", { name: "Reply “That Works”" })).toBeInTheDocument();
      // Without a way to open the calendar, there is no button for it.
      expect(screen.queryByRole("button", { name: "Open in Calendar" })).not.toBeInTheDocument();
    });

    it("only suggests a match when the place and time agree but the title does not", async () => {
      conflicting();
      const venue = { ...added, id: "venue", title: "Pitch practice" };
      vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [standing, venue], errors: [] });
      renderScheduler(announcedPlan, { identity });

      expect(await screen.findByText("May already be on your calendar as Pitch practice")).toBeInTheDocument();
      expect(screen.getByText("Also overlaps Premier Labs Bi-Weekly Member Meeting")).toBeInTheDocument();
      expect(screen.getByRole("button", { name: "Add to Calendar" })).toBeInTheDocument();
    });

    it("keeps an ordinary conflict when the overlapping event is a different one, or nothing names the suggestion", async () => {
      conflicting();
      vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [standing, { ...added, start: at(START, 1) }], errors: [] });
      renderScheduler(announcedPlan, { identity });
      expect(await screen.findByText("Conflicts with Premier Labs Bi-Weekly Member Meeting, Entrepreneur Day 2026")).toBeInTheDocument();
      cleanup();
      clearScheduleCache();
      vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [standing, added], errors: [] });
      renderScheduler(announcedPlan);
      expect(await screen.findByText("Conflicts with Premier Labs Bi-Weekly Member Meeting, Entrepreneur Day 2026")).toBeInTheDocument();
    });

    it("finds a date-only event already on its day, and adds as usual when it is not", async () => {
      const dayPlan: SchedulePlan = { query: null, day: "2026-11-07", durationMinutes: 30, timeZoneAssumed: false, announced: true };
      const check = vi.spyOn(mailClient, "checkProposedTime");
      const list = vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({
        events: [{ id: "race", accountId: "you@example.com", title: "Pittsburgh Marathon", allDay: true, start: "2026-11-07", end: "2026-11-08" }],
        errors: [],
      });
      const handlers = renderScheduler(dayPlan, { identity: { title: "Pittsburgh Marathon 2026" } });
      expect(await screen.findByText("Already on your calendar")).toBeInTheDocument();
      expect(screen.getByText("Sat, Nov 7 · All day")).toBeInTheDocument();
      fireEvent.click(screen.getByRole("button", { name: "More actions" }));
      fireEvent.click(screen.getByRole("menuitem", { name: "Add Again" }));
      expect(handlers.onAddToCalendar).toHaveBeenCalledWith({ start: "2026-11-07", end: "2026-11-07", allDay: false, timeUnspecified: true });
      expect(check).not.toHaveBeenCalled();
      cleanup();

      renderScheduler(dayPlan, { identity: { title: "Fall Gala" } });
      await waitFor(() => expect(list).toHaveBeenCalled());
      expect(screen.getByRole("button", { name: "Add to Calendar" })).toBeInTheDocument();
      expect(screen.queryByText("Already on your calendar")).not.toBeInTheDocument();
    });

    it.each(["date", "meeting"])("clears an earlier calendar match when the %s changes and retries a failed lookup", async (change) => {
      const fromDay = "2026-11-07";
      const toDay = change === "date" ? "2026-11-08" : fromDay;
      const title = change === "meeting" ? "Fall Gala" : "Pittsburgh Marathon";
      const dayPlan: SchedulePlan = { query: null, day: fromDay, durationMinutes: 30, timeZoneAssumed: false, announced: true };
      const first = { id: "race", accountId: "you@example.com", title: "Pittsburgh Marathon", allDay: true, start: fromDay, end: "2026-11-08" };
      const next = { ...first, id: "current", title, start: toDay, end: "2026-11-09" };
      let reject!: (reason: Error) => void;
      const list = vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValueOnce({ events: [first], errors: [] })
        .mockImplementationOnce(() => new Promise((_, fail) => { reject = fail; }))
        .mockResolvedValueOnce({ events: [next], errors: [] });
      const onMatchChange = vi.fn();
      const onOpenCalendarEvent = vi.fn();
      const handlers = {
        onMatchChange, onOpenCalendarEvent,
        onAddToCalendar: vi.fn(), onReplyWithTimes: vi.fn(), onConfirmTime: vi.fn(), onOpenCalendarSettings: vi.fn(),
      };
      const view = render(<MeetingScheduler plan={dayPlan} identity={{ title: first.title }} preferences={preferences} calendarConnected {...handlers} />);
      expect(await screen.findByRole("button", { name: "Open in Calendar" })).toBeInTheDocument();
      await waitFor(() => expect(onMatchChange).toHaveBeenLastCalledWith(first));

      view.rerender(<MeetingScheduler plan={{ ...dayPlan, day: toDay }} identity={{ title }} preferences={preferences} calendarConnected {...handlers} />);
      expect(screen.queryByRole("button", { name: "Open in Calendar" })).not.toBeInTheDocument();
      await waitFor(() => expect(onMatchChange).toHaveBeenLastCalledWith(null));
      await waitFor(() => expect(list).toHaveBeenCalledTimes(2));
      await act(async () => reject(new Error("Calendar temporarily unavailable")));
      expect(await screen.findByRole("alert")).toHaveTextContent("Calendar temporarily unavailable");
      expect(screen.queryByText("Already on your calendar")).not.toBeInTheDocument();
      fireEvent.click(screen.getByRole("button", { name: "Try Again" }));
      fireEvent.click(await screen.findByRole("button", { name: "Open in Calendar" }));
      expect(screen.queryByRole("alert")).not.toBeInTheDocument();
      expect(list).toHaveBeenCalledTimes(3);
      expect(onOpenCalendarEvent).toHaveBeenCalledExactlyOnceWith(next);
    });

    it("finds an event added from this email at another time that day, even when the suggested time is free", async () => {
      vi.spyOn(mailClient, "checkProposedTime").mockResolvedValue({ status: "free", conflicts: [], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
      // 23:00Z is 6:00 PM in America/New_York, an hour after the suggested 4:00 PM ends.
      const moved = { ...added, start: "2026-11-17T23:00:00.000Z", end: "2026-11-18T01:00:00.000Z", sourceMessageId: "message-1" };
      vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [moved], errors: [] });
      renderScheduler(announcedPlan, { identity: { ...identity, sourceMessageId: "message-1" } });
      expect(await screen.findByText("Already on your calendar at 6:00 PM")).toBeInTheDocument();
      expect(screen.queryByText("You’re free")).not.toBeInTheDocument();
      fireEvent.click(screen.getByRole("button", { name: "More actions" }));
      expect(screen.getByRole("menuitem", { name: "Add Again" })).toBeInTheDocument();
    });

    it("gives a date-only event the time of the calendar copy it matched", async () => {
      // 15:00Z is 10:00 AM in America/New_York.
      vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({
        events: [{ id: "council", accountId: "you@example.com", title: "Finance Council Meeting", allDay: false, start: "2026-11-07T15:00:00.000Z", end: "2026-11-07T16:00:00.000Z" }],
        errors: [],
      });
      renderScheduler({ query: null, day: "2026-11-07", durationMinutes: 30, timeZoneAssumed: false, announced: true }, { identity: { title: "Finance Council Meeting" } });
      expect(await screen.findByText("Sat, Nov 7 · 10:00 AM")).toBeInTheDocument();
      expect(screen.queryByText(/Time not set/)).not.toBeInTheDocument();
    });

    it("tells its caller about a match and puts the caller's actions in its row and menu", async () => {
      conflicting();
      vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [added], errors: [] });
      const onMatchChange = vi.fn();
      const onEdit = vi.fn();
      renderScheduler(announcedPlan, {
        identity,
        onMatchChange,
        matchedActions: <button type="button" className="btn btn-sm">Dismiss</button>,
        moreActions: [{ label: "Edit", onSelect: onEdit }],
      });
      expect(await screen.findByRole("button", { name: "Dismiss" })).toBeInTheDocument();
      await waitFor(() => expect(onMatchChange).toHaveBeenLastCalledWith(added));
      fireEvent.click(screen.getByRole("button", { name: "More actions" }));
      expect(screen.getAllByRole("menuitem").map((item) => item.textContent)).toEqual(["Add Again", "Edit"]);
      fireEvent.click(screen.getByRole("menuitem", { name: "Edit" }));
      expect(onEdit).toHaveBeenCalledTimes(1);
    });

    it("keeps the caller's actions out of its row while the event is not on the calendar", async () => {
      vi.spyOn(mailClient, "checkProposedTime").mockResolvedValue({ status: "free", conflicts: [], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
      vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] });
      const onMatchChange = vi.fn();
      renderScheduler(announcedPlan, { identity, onMatchChange, matchedActions: <button type="button" className="btn btn-sm">Dismiss</button> });
      expect(await screen.findByText("You’re free")).toBeInTheDocument();
      expect(screen.getByRole("button", { name: "Add to Calendar" })).toHaveClass("btn-primary");
      expect(screen.queryByRole("button", { name: "Dismiss" })).not.toBeInTheDocument();
      expect(screen.queryByRole("button", { name: "More actions" })).not.toBeInTheDocument();
      expect(onMatchChange).not.toHaveBeenCalledWith(expect.objectContaining({ id: "added" }));
    });

    it("reads the day for a free time so the day preview and break warnings can show", async () => {
      vi.spyOn(mailClient, "checkProposedTime").mockResolvedValue({ status: "free", conflicts: [], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
      const list = vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] });
      renderScheduler(announcedPlan, { identity });
      expect(await screen.findByText("You’re free")).toBeInTheDocument();
      expect(list).toHaveBeenCalled();
      expect(screen.getByText("This time")).toBeInTheDocument();
    });

    it("checks once when re-rendered with an equal identity", async () => {
      const check = conflicting();
      vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [added], errors: [] });
      const handlers = { onAddToCalendar: vi.fn(), onReplyWithTimes: vi.fn(), onConfirmTime: vi.fn(), onOpenCalendarSettings: vi.fn() };
      const { rerender } = render(<MeetingScheduler plan={announcedPlan} preferences={preferences} calendarConnected identity={{ ...identity }} {...handlers} />);
      expect(await screen.findByText("Already on your calendar")).toBeInTheDocument();
      rerender(<MeetingScheduler plan={announcedPlan} preferences={preferences} calendarConnected identity={{ ...identity }} {...handlers} />);
      expect(screen.getByText("Already on your calendar")).toBeInTheDocument();
      expect(check).toHaveBeenCalledTimes(1);
    });

    it("tells its caller about a match once, even when the caller passes a new callback", async () => {
      conflicting();
      vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [added], errors: [] });
      const handlers = { onAddToCalendar: vi.fn(), onReplyWithTimes: vi.fn(), onConfirmTime: vi.fn(), onOpenCalendarSettings: vi.fn() };
      const first = vi.fn();
      const { rerender } = render(<MeetingScheduler plan={announcedPlan} preferences={preferences} calendarConnected identity={identity} onMatchChange={first} {...handlers} />);
      await waitFor(() => expect(first).toHaveBeenLastCalledWith(added));
      const second = vi.fn();
      rerender(<MeetingScheduler plan={announcedPlan} preferences={preferences} calendarConnected identity={{ ...identity }} onMatchChange={second} {...handlers} />);
      expect(screen.getByText("Already on your calendar")).toBeInTheDocument();
      expect(first.mock.calls.filter(([event]) => event !== null)).toHaveLength(1);
      expect(second).not.toHaveBeenCalled();
    });
  });

  describe("re-rendered by its caller", () => {
    const handlers = () => ({ onAddToCalendar: vi.fn(), onReplyWithTimes: vi.fn(), onConfirmTime: vi.fn(), onOpenCalendarSettings: vi.fn() });
    const coworkers = { accountId: "me@example.com", emails: ["alex@example.com"] };

    it("searches and reports a range once while the caller passes equal values and new callbacks", async () => {
      const find = vi.spyOn(mailClient, "findAvailability").mockResolvedValue({ candidates: [candidate(50)], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
      vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] });
      const first = vi.fn();
      const { rerender } = render(<MeetingScheduler plan={range} preferences={preferences} calendarConnected coworkers={{ ...coworkers }} onSearchChange={first} {...handlers()} />);
      expect(await screen.findByRole("group", { name: "Open times" })).toBeInTheDocument();
      const second = vi.fn();
      rerender(<MeetingScheduler plan={range} preferences={{ ...preferences }} calendarConnected coworkers={{ ...coworkers, emails: [...coworkers.emails] }} onSearchChange={second} {...handlers()} />);
      expect(screen.getByRole("group", { name: "Open times" })).toBeInTheDocument();
      expect(find).toHaveBeenCalledTimes(1);
      expect(first).toHaveBeenCalledTimes(1);
      expect(first).toHaveBeenCalledWith(expect.objectContaining({ query: range.query, durationMinutes: 45 }));
      expect(second).not.toHaveBeenCalled();

      // Moving to later days is a new search, reported to the latest callback.
      fireEvent.click(screen.getByRole("button", { name: "Later" }));
      await waitFor(() => expect(find).toHaveBeenCalledTimes(2));
      expect(second).toHaveBeenCalledTimes(1);
      expect(callArgs(second)[0].query.start).not.toBe(range.query!.start);
      expect(first).toHaveBeenCalledTimes(1);
    });

    it("searches again when the coworkers' calendars really change", async () => {
      const find = vi.spyOn(mailClient, "findAvailability").mockResolvedValue({ candidates: [candidate(50)], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
      vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] });
      const callbacks = handlers();
      const { rerender } = render(<MeetingScheduler plan={range} preferences={preferences} calendarConnected coworkers={coworkers} {...callbacks} />);
      await waitFor(() => expect(find).toHaveBeenCalledTimes(1));
      rerender(<MeetingScheduler plan={range} preferences={preferences} calendarConnected coworkers={{ ...coworkers, emails: ["sam@example.com"] }} {...callbacks} />);
      await waitFor(() => expect(find).toHaveBeenCalledTimes(2));
      expect(find).toHaveBeenLastCalledWith(expect.objectContaining({ coworkers: { accountId: "me@example.com", emails: ["sam@example.com"] } }));
    });
  });

  describe("adjusting a range search", () => {
    // Pinned Tuesday 2026-09-29 10:00 New York; slots are in local hours on later days.
    const slotAt = (day: number, hour: number): AvailabilityCandidate => {
      const start = new Date(2026, 8, day, hour);
      return { start: start.toISOString(), end: new Date(start.getTime() + 30 * 60_000).toISOString(), status: "verified" };
    };
    const week: SchedulePlan = { query: { kind: "range", start: "2026-09-30T04:00:00.000Z", end: "2026-10-07T04:00:00.000Z" }, durationMinutes: 30, timeZoneAssumed: false };
    const label = (hour: number) => new Intl.DateTimeFormat(undefined, { hour: "numeric", minute: "2-digit", timeZone: "America/New_York" }).format(new Date(2026, 8, 1, hour));
    // A slot's start, such as "9:00": a period its end shares is named once, after the end.
    const startLabel = (hour: number) => new Intl.DateTimeFormat(undefined, { hour: "numeric", minute: "2-digit", timeZone: "America/New_York" })
      .formatToParts(new Date(2026, 8, 1, hour)).filter((part) => part.type !== "dayPeriod").map((part) => part.value).join("").trim();

    it("spreads the first times across days, then shows each day's later times on request", async () => {
      pinClock();
      vi.spyOn(mailClient, "findAvailability").mockResolvedValue({
        // Earliest first, as the calendar search returns them; day 31 is Oct 1.
        candidates: [slotAt(30, 9), slotAt(30, 10), slotAt(30, 11), slotAt(31, 9)],
        checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [],
      });
      renderScheduler(week);

      const group = await screen.findByRole("group", { name: "Open times" });
      // Sep 30's first slot, then Oct 1's first, before Sep 30's second.
      expect(within(group).getAllByRole("button").map((slot) => slot.textContent)).toEqual([
        expect.stringContaining(startLabel(9)), expect.stringContaining(startLabel(10)), expect.stringContaining(startLabel(9)),
      ]);
      expect(within(group).getAllByRole("button")[0]).toHaveTextContent("Sep 30");
      expect(within(group).getAllByRole("button")[2]).toHaveTextContent("Oct 1");
      const firstButton = within(group).getAllByRole("button")[0];
      if (!firstButton) throw new Error("expected a time button");
      expect(firstButton.textContent?.match(/[AP]M/g)).toHaveLength(1);
      // Picked times are checked, so a full list still reads as chosen.
      expect(within(group).getAllByRole("checkbox").every((box) => (box as HTMLInputElement).checked)).toBe(true);
      // The button says how many more it adds, so it reads as more of these times rather than a new search.
      fireEvent.click(screen.getByRole("button", { name: "Show 1 More" }));
      const all = within(group).getAllByRole("checkbox");
      expect(all).toHaveLength(4);
      // Newly shown times start unselected; the first three stay selected.
      expect(all.map((box) => (box as HTMLInputElement).checked)).toEqual([true, true, false, true]);
      expect(screen.queryByRole("button", { name: /^Show \d+ More$/ })).not.toBeInTheDocument();
    });

    it("searches past the range and shows a later day before a same-day alternate", async () => {
      pinClock();
      const find = vi.spyOn(mailClient, "findAvailability").mockResolvedValue({
        // Week is Sep 30 - Oct 7; Oct 8 is past it.
        candidates: [slotAt(30, 9), slotAt(30, 10), slotAt(30, 11), slotAt(31, 9), slotAt(31, 10), slotAt(38, 9)],
        checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [],
      });
      renderScheduler(week);

      const group = await screen.findByRole("group", { name: "Open times" });
      expect(find).toHaveBeenCalledWith(expect.objectContaining({ rangeStart: week.query!.start, rangeEnd: "2026-10-14T04:00:00.000Z" }));
      // Only two days are open in the range, so the third time shown is the later day's first, not a same-day alternate; it is not preselected.
      expect(within(group).getAllByRole("button").map((slot) => slot.textContent)).toEqual([
        expect.stringContaining("Sep 30"), expect.stringContaining("Oct 1"), expect.stringContaining("Oct 8"),
      ]);
      expect(within(group).getAllByRole("checkbox").map((box) => (box as HTMLInputElement).checked)).toEqual([true, true, false]);
      fireEvent.click(screen.getByRole("button", { name: "Show 3 More" }));
      const shown = within(group).getAllByRole("button").map((slot) => slot.textContent ?? "");
      // Oct 8's first time came before any second time on Sep 30 or Oct 1.
      expect(shown.filter((text) => text.includes("Oct 8"))).toHaveLength(1);
      expect(shown.filter((text) => text.includes("Sep 30"))).toHaveLength(3);
      expect(shown.filter((text) => text.includes("Oct 1"))).toHaveLength(2);
    });

    it("asks for drive time around every event only for an in-person meeting type", async () => {
      pinClock();
      const find = vi.spyOn(mailClient, "findAvailability").mockResolvedValue({
        candidates: [slotAt(30, 9)], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [],
      });
      renderScheduler({ ...week, meetingType: "lunch" });
      await screen.findByRole("group", { name: "Open times" });
      expect(find).toHaveBeenLastCalledWith(expect.objectContaining({ inPerson: true }));
      cleanup();
      find.mockClear();
      renderScheduler(week);
      await screen.findByRole("group", { name: "Open times" });
      expect(callArgs(find)[0]).not.toHaveProperty("inPerson");
      cleanup();
      find.mockClear();
      // A plan that names no meeting type is not in person either.
      renderScheduler({ ...week, meetingType: null });
      await screen.findByRole("group", { name: "Open times" });
      expect(callArgs(find)[0]).not.toHaveProperty("inPerson");
    });

    it("keeps the empty state when only days after the range are open", async () => {
      pinClock();
      vi.spyOn(mailClient, "findAvailability").mockResolvedValue({
        candidates: [slotAt(38, 9)], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [],
      });
      renderScheduler(week);
      expect(await screen.findByText("No open times within the selected hours for this range.")).toBeInTheDocument();
    });

    it("opens a time's day below it without changing whether the time is included, one day at a time", async () => {
      pinClock();
      vi.spyOn(mailClient, "findAvailability").mockResolvedValue({
        candidates: [slotAt(30, 10), slotAt(31, 14)], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [],
      });
      const events = vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [
        { id: "standup", accountId: "you@example.com", title: "Standup", allDay: false, start: new Date(2026, 8, 30, 9).toISOString(), end: new Date(2026, 8, 30, 9, 30).toISOString() },
        { id: "review", accountId: "you@example.com", title: "Design review", allDay: false, start: new Date(2026, 9, 1, 15).toISOString(), end: new Date(2026, 9, 1, 16).toISOString() },
      ], errors: [] });
      renderScheduler(week);

      const group = await screen.findByRole("group", { name: "Open times" });
      // The range is read once, to flag tight breaks, before any day is asked for.
      await waitFor(() => expect(events).toHaveBeenCalledTimes(1));
      // It covers the later days Show More can offer too.
      expect(callArgs(events).slice(0, 2)).toEqual([week.query!.start, "2026-10-14T04:00:00.000Z"]);
      const [first, second] = within(group).getAllByRole("button");
      if (!first || !second) throw new Error("expected two time buttons");
      expect(first).toHaveAttribute("aria-expanded", "false");
      expect(first).toHaveAccessibleDescription();
      fireEvent.click(first);
      expect(first).toHaveAttribute("aria-expanded", "true");
      const day = await screen.findByRole("region", { name: /September 30/ });
      expect(first).toHaveAttribute("aria-controls", day.id);
      expect(await within(day).findByText("Standup")).toBeInTheDocument();
      // Looking at a day leaves the time included.
      expect(within(group).getAllByRole("checkbox").every((box) => (box as HTMLInputElement).checked)).toBe(true);

      fireEvent.click(second);
      expect(first).toHaveAttribute("aria-expanded", "false");
      expect(screen.queryByRole("region", { name: /September 30/ })).not.toBeInTheDocument();
      expect(await within(await screen.findByRole("region", { name: /October 1/ })).findByText("Design review")).toBeInTheDocument();

      // And including a time leaves its day open.
      const secondBox = within(group).getAllByRole("checkbox")[1];
      if (!secondBox) throw new Error("expected a second checkbox");
      fireEvent.click(secondBox);
      expect(second).toHaveAttribute("aria-expanded", "true");
      fireEvent.click(second);
      expect(screen.queryByRole("region", { name: /October 1/ })).not.toBeInTheDocument();
      expect(screen.getByRole("button", { name: "Draft Reply With 1 Time" })).toBeEnabled();
    });

    it("narrows the search to mornings or afternoons of the working hours, and back", async () => {
      pinClock();
      const find = vi.spyOn(mailClient, "findAvailability").mockResolvedValue({ candidates: [slotAt(30, 9)], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
      renderScheduler(week);
      await screen.findByRole("group", { name: "Open times" });
      const windowsOf = (call: number) => callArgs(find, call)[0].preferences.workingWindows;
      expect(windowsOf(0)[0]).toEqual({ weekday: 1, start: "09:00", end: "17:00" });

      fireEvent.click(screen.getByRole("button", { name: "Afternoons" }));
      await waitFor(() => expect(find).toHaveBeenCalledTimes(2));
      expect(windowsOf(1)[0]).toEqual({ weekday: 1, start: "12:00", end: "17:00" });
      expect(screen.getByRole("button", { name: "Afternoons" })).toHaveAttribute("aria-pressed", "true");

      fireEvent.click(screen.getByRole("button", { name: "Mornings" }));
      await waitFor(() => expect(find).toHaveBeenCalledTimes(3));
      expect(windowsOf(2)[0]).toEqual({ weekday: 1, start: "09:00", end: "12:00" });
      expect(screen.getByRole("button", { name: "Afternoons" })).toHaveAttribute("aria-pressed", "false");

      fireEvent.click(screen.getByRole("button", { name: "Mornings" }));
      await waitFor(() => expect(find).toHaveBeenCalledTimes(4));
      expect(windowsOf(3)[0]).toEqual({ weekday: 1, start: "09:00", end: "17:00" });
    });

    it("starts from the days and hours it was given, names them, and keeps the days when the hours change", async () => {
      pinClock();
      const find = vi.spyOn(mailClient, "findAvailability").mockResolvedValue({ candidates: [], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
      const onSearchChange = vi.fn();
      renderScheduler({ ...week, bounds: { weekdays: [4, 5], dayStart: "15:00", dayEnd: null } }, { onSearchChange });

      expect(await screen.findByText(`Wed, Sep 30 – Tue, Oct 6 · from ${label(15)}`)).toBeInTheDocument();
      expect(screen.getByText(/^Only Thu and Fri/)).toBeInTheDocument();
      // Thursday and Friday from 3 PM: other days' windows are left out.
      expect(callArgs(find)[0].preferences.workingWindows).toEqual([
        { weekday: 4, start: "15:00", end: "17:00" },
        { weekday: 5, start: "15:00", end: "17:00" },
      ]);
      expect(screen.getByRole("button", { name: "Mornings" })).toHaveAttribute("aria-pressed", "false");
      expect(screen.getByRole("button", { name: "Afternoons" })).toHaveAttribute("aria-pressed", "false");
      expect(onSearchChange).toHaveBeenLastCalledWith({ query: week.query, durationMinutes: 30, bounds: { weekdays: [4, 5], dayStart: "15:00", dayEnd: null } });

      fireEvent.click(screen.getByRole("button", { name: "Mornings" }));
      expect(await screen.findByText(`Wed, Sep 30 – Tue, Oct 6 · until ${label(12)}`)).toBeInTheDocument();
      expect(callArgs(find, 1)[0].preferences.workingWindows).toEqual([
        { weekday: 4, start: "09:00", end: "12:00" },
        { weekday: 5, start: "09:00", end: "12:00" },
      ]);
      expect(onSearchChange).toHaveBeenLastCalledWith(expect.objectContaining({ bounds: { weekdays: [4, 5], dayStart: null, dayEnd: "12:00" } }));

      fireEvent.click(screen.getByRole("button", { name: "Mornings" }));
      expect(await screen.findByText("Wed, Sep 30 – Tue, Oct 6")).toBeInTheDocument();
      expect(screen.getByText(/^Only Thu and Fri/)).toBeInTheDocument();
      fireEvent.click(screen.getByRole("button", { name: "Later" }));
      await waitFor(() => expect(onSearchChange).toHaveBeenLastCalledWith(expect.objectContaining({
        query: { kind: "range", start: "2026-10-07T04:00:00.000Z", end: "2026-10-14T04:00:00.000Z" },
      })));
    });

    it("names the days it keeps to apart from the range, and can widen them to every day", async () => {
      pinClock();
      const find = vi.spyOn(mailClient, "findAvailability").mockResolvedValue({ candidates: [], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
      renderScheduler({ ...week, bounds: { weekdays: [2, 4], dayStart: null, dayEnd: null } });
      expect(await screen.findByText("Wed, Sep 30 – Tue, Oct 6")).toBeInTheDocument();
      expect(screen.getByText(/^Only Tue and Thu/)).toBeInTheDocument();
      expect(callArgs(find)[0].preferences.workingWindows.map((window) => window.weekday)).toEqual([2, 4]);

      fireEvent.click(screen.getByRole("button", { name: "Show All Days" }));
      await waitFor(() => expect(find).toHaveBeenCalledTimes(2));
      expect(callArgs(find, 1)[0].preferences.workingWindows.map((window) => window.weekday)).toEqual([1, 2, 3, 4, 5]);
      expect(screen.queryByText(/^Only /)).not.toBeInTheDocument();
      expect(screen.queryByRole("button", { name: "Show All Days" })).not.toBeInTheDocument();
    });

    it("names the AI search's dates and excluded times, limits only the stated range, and can clear both", async () => {
      pinClock();
      const find = vi.spyOn(mailClient, "findAvailability").mockResolvedValue({ candidates: [], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
      const dates = ["2026-10-01", "2026-10-02", "2026-10-05"];
      const excludedTimes = [{ start: "2026-10-01T17:00:00Z", end: "2026-10-01T18:00:00Z" }];
      renderScheduler({ ...week, rangeStated: true, dates, excludedTimes });
      expect(await screen.findByText(/Only Thu, Oct 1 – Fri, Oct 2 and Mon, Oct 5/)).toBeInTheDocument();
      expect(screen.getByText(/Excluding Thu, Oct 1 · 1:00 – 2:00 PM/)).toBeInTheDocument();
      await waitFor(() => expect(find).toHaveBeenCalledWith(expect.objectContaining({ dates, excludedTimes })));

      // Moving past the stated range drops the dates but never the exclusions.
      fireEvent.click(screen.getByRole("button", { name: "Later" }));
      await waitFor(() => expect(find).toHaveBeenCalledTimes(2));
      expect(find.mock.lastCall![0]).toMatchObject({ excludedTimes });
      expect(find.mock.lastCall![0].dates).toBeUndefined();
      expect(screen.queryByText(/^Only /)).not.toBeInTheDocument();
      fireEvent.click(screen.getByRole("button", { name: "Earlier" }));
      await waitFor(() => expect(find).toHaveBeenCalledTimes(3));
      expect(find.mock.lastCall![0]).toMatchObject({ dates, excludedTimes });

      fireEvent.click(screen.getByRole("button", { name: "Show All Days" }));
      await waitFor(() => expect(find).toHaveBeenCalledTimes(4));
      expect(find.mock.lastCall![0].dates).toBeUndefined();
      expect(find.mock.lastCall![0]).toMatchObject({ excludedTimes });
      expect(screen.queryByRole("button", { name: "Show All Days" })).not.toBeInTheDocument();

      fireEvent.click(screen.getByRole("button", { name: "Include These Times" }));
      await waitFor(() => expect(find).toHaveBeenCalledTimes(5));
      expect(find.mock.lastCall![0].excludedTimes).toBeUndefined();
      expect(screen.queryByRole("button", { name: "Include These Times" })).not.toBeInTheDocument();
    });

    it("names only the named dates its weekdays still allow", async () => {
      pinClock();
      vi.spyOn(mailClient, "findAvailability").mockResolvedValue({ candidates: [], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
      // Thursday and Friday only: Monday the 5th is named but not searched.
      renderScheduler({ ...week, rangeStated: true, dates: ["2026-10-01", "2026-10-02", "2026-10-05"], bounds: { weekdays: [4, 5], dayStart: null, dayEnd: null } });
      expect(await screen.findByText(/^Only Thu, Oct 1 – Fri, Oct 2$/)).toBeInTheDocument();
    });

    it("keeps the meeting length beside the part of the day rather than in the range row", async () => {
      pinClock();
      vi.spyOn(mailClient, "findAvailability").mockResolvedValue({ candidates: [], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
      renderScheduler(week);
      const length = await screen.findByRole("combobox", { name: "Meeting Length" });
      expect(screen.getByText("Wed, Sep 30 – Tue, Oct 6")).not.toContainElement(length);
      expect(length.parentElement).toContainElement(screen.getByRole("group", { name: "Part of the day" }));
    });

    it("flags a time with no break or a short one beside another meeting before its day is opened", async () => {
      pinClock();
      vi.spyOn(mailClient, "findAvailability").mockResolvedValue({
        candidates: [slotAt(30, 10), slotAt(31, 10), slotAt(32, 10)], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [],
      });
      const meeting = (id: string, start: Date, end: Date) => ({ id, accountId: "you@example.com", title: id, allDay: false, start: start.toISOString(), end: end.toISOString() });
      vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [
        // Ends as the first time starts; starts 10 minutes after the second ends; 15 after the third.
        meeting("Standup", new Date(2026, 8, 30, 9, 30), new Date(2026, 8, 30, 10)),
        meeting("Interview", new Date(2026, 9, 1, 10, 40), new Date(2026, 9, 1, 11)),
        meeting("Lunch", new Date(2026, 9, 2, 10, 30 + TIGHT_BREAK_MINUTES), new Date(2026, 9, 2, 12)),
      ], errors: [] });
      renderScheduler(week);
      const group = await screen.findByRole("group", { name: "Open times" });
      await within(group).findAllByText("Tight");
      const [first, second, third] = within(group).getAllByRole("button");
      // No break and a short one read the same; the day preview says which.
      expect(first).toHaveTextContent("Tight");
      expect(second).toHaveTextContent("Tight");
      expect(third).not.toHaveTextContent("Tight");

      // Coming back, the flags show with the kept times rather than after the range is read again.
      cleanup();
      vi.mocked(mailClient.listScheduleEvents).mockImplementation(() => new Promise(() => undefined));
      renderScheduler(week);
      expect(within(screen.getByRole("group", { name: "Open times" })).getAllByRole("button")[0]).toHaveTextContent("Tight");
    });

    it("flags a flexible window only when the meeting can't fit in it with a break", async () => {
      pinClock();
      // Both windows start as Standup ends: one has room to spare, the other just fits a 30 minute meeting.
      const roomy = { ...slotAt(30, 10), end: new Date(2026, 8, 30, 12).toISOString() };
      const snug = { ...slotAt(31, 10) };
      vi.spyOn(mailClient, "findAvailability").mockResolvedValue({ candidates: [roomy, snug], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
      const meeting = (id: string, start: Date, end: Date) => ({ id, accountId: "you@example.com", title: id, allDay: false, start: start.toISOString(), end: end.toISOString() });
      vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [
        meeting("Standup", new Date(2026, 8, 30, 9, 30), new Date(2026, 8, 30, 10)),
        meeting("Standup", new Date(2026, 9, 1, 9, 30), new Date(2026, 9, 1, 10)),
      ], errors: [] });
      renderScheduler(week, { offerFormat: { flexibleWindows: true, onChange: vi.fn() } });
      const group = await screen.findByRole("group", { name: "Open times" });
      await within(group).findByText("Tight");
      const [first, second] = within(group).getAllByRole("button");
      expect(first).not.toHaveTextContent("Tight");
      expect(second).toHaveTextContent("Tight");
    });

    describe("coming back to a card", () => {
      const found = (candidates: AvailabilityCandidate[]) => ({ candidates, checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });

      it("shows the times found moments ago at once, with the choices made, while it checks again", async () => {
        pinClock();
        const find = vi.spyOn(mailClient, "findAvailability").mockResolvedValue(found([slotAt(30, 10), slotAt(31, 10), slotAt(32, 10)]));
        vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] });
        renderScheduler(week);
        let group = await screen.findByRole("group", { name: "Open times" });
        const secondBox = within(group).getAllByRole("checkbox")[1];
        const firstButton = within(group).getAllByRole("button")[0];
        if (!secondBox || !firstButton) throw new Error("expected a time and a day button");
        fireEvent.click(secondBox);
        fireEvent.click(firstButton);
        cleanup();

        // The check again is still on its way; the kept times show without waiting for it.
        let finish!: (value: ReturnType<typeof found>) => void;
        find.mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
        renderScheduler(week);
        group = screen.getByRole("group", { name: "Open times" });
        expect(screen.queryByText("Checking your calendar…")).not.toBeInTheDocument();
        expect(within(group).getAllByRole("checkbox").map((box) => (box as HTMLInputElement).checked)).toEqual([true, false, true]);
        expect(within(group).getAllByRole("button")[0]).toHaveAttribute("aria-expanded", "true");
        expect(find).toHaveBeenCalledTimes(2);

        // A time taken since drops out; the choices among the rest stay.
        await act(async () => finish(found([slotAt(30, 10), slotAt(31, 10)])));
        expect(within(group).getAllByRole("checkbox").map((box) => (box as HTMLInputElement).checked)).toEqual([true, false]);
        expect(within(group).getAllByRole("button")[0]).toHaveAttribute("aria-expanded", "true");
      });

      it("checks again from the start after the calendar changes, rather than showing what it kept", async () => {
        pinClock();
        vi.spyOn(mailClient, "findAvailability").mockResolvedValue(found([slotAt(30, 10)]));
        renderScheduler(week);
        await screen.findByRole("group", { name: "Open times" });
        cleanup();
        window.dispatchEvent(new Event(CALENDAR_AVAILABILITY_CHANGED));
        renderScheduler(week);
        expect(screen.getByText("Checking your calendar…")).toBeInTheDocument();
        expect(await screen.findByRole("group", { name: "Open times" })).toBeInTheDocument();
      });

      it("finds times afresh for a different search", async () => {
        pinClock();
        vi.spyOn(mailClient, "findAvailability").mockResolvedValue(found([slotAt(30, 10)]));
        renderScheduler(week);
        await screen.findByRole("group", { name: "Open times" });
        cleanup();
        renderScheduler({ ...week, durationMinutes: 60 });
        expect(screen.getByText("Checking your calendar…")).toBeInTheDocument();
      });
    });

    it("shows what it is given beside the adjustment chips", async () => {
      vi.spyOn(mailClient, "findAvailability").mockResolvedValue({ candidates: [], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
      renderScheduler(range, { adjustInput: <input aria-label="Adjust times" /> });
      await screen.findByText("No open times within the selected hours for this range.");
      expect(screen.getByRole("textbox", { name: "Adjust times" })).toBeInTheDocument();
    });

    it("moves to the following range and back, naming the days searched", async () => {
      pinClock();
      const find = vi.spyOn(mailClient, "findAvailability").mockResolvedValue({ candidates: [], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
      renderScheduler(week);
      expect(await screen.findByText("Wed, Sep 30 – Tue, Oct 6")).toBeInTheDocument();
      // An empty range can still be adjusted; Earlier stays in place, unavailable before the first range.
      expect(screen.getByRole("button", { name: "Earlier" })).toBeDisabled();

      fireEvent.click(screen.getByRole("button", { name: "Later" }));
      expect(await screen.findByText("Wed, Oct 7 – Tue, Oct 13")).toBeInTheDocument();
      expect(find).toHaveBeenLastCalledWith(expect.objectContaining({ rangeStart: "2026-10-07T04:00:00.000Z", rangeEnd: "2026-10-21T04:00:00.000Z" }));

      fireEvent.click(screen.getByRole("button", { name: "Earlier" }));
      expect(await screen.findByText("Wed, Sep 30 – Tue, Oct 6")).toBeInTheDocument();
      expect(screen.getByRole("button", { name: "Earlier" })).toBeDisabled();
    });
  });
});

describe("MeetingScheduler offered-time holds", () => {
  beforeEach(clearScheduleCache);
  afterEach(() => { cleanup(); vi.restoreAllMocks(); });

  const found = (candidates: AvailabilityCandidate[]) => ({ candidates, checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
  const stan = { email: "stan@example.com", name: "Stan" };
  const ana = { email: "ana@example.com", name: "Ana" };
  const hold = (id: string, hours: number, recipients = [stan], extra: Partial<OfferedTimeHold> = {}): OfferedTimeHold => ({
    id, accountId: "me@example.com", threadId: "stan-thread", recipients, start: later(hours), end: later(hours + 1),
    offeredAt: later(-24), expiresAt: later(6 * 24), ...extra,
  });

  it("leads with times nobody holds and marks a held time with who it was offered to", async () => {
    const held = { ...candidate(20), heldBy: [{ threadId: "me@example.com:stan", recipients: [stan] }] };
    const find = vi.spyOn(mailClient, "findAvailability").mockResolvedValue(found([held, candidate(44), candidate(68), candidate(92)]));
    vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] });
    const handlers = renderScheduler(range, { threadId: "me@example.com:ana" });
    const times = await screen.findByRole("group", { name: "Open times" });
    // The search leaves this conversation's own offered times unmarked.
    expect(find).toHaveBeenCalledWith(expect.objectContaining({ threadId: "me@example.com:ana" }));
    // The three suggested times are the unheld ones; the held time waits behind Show More.
    expect(within(times).getAllByRole("checkbox")).toHaveLength(3);
    expect(within(times).queryByText("Offered to Stan")).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Show 1 More" }));
    const chip = await within(times).findByText("Offered to Stan");
    const row = chip.closest("button")!;
    expect(row).toHaveAccessibleDescription(/stan@example\.com/);
    // Still offered: it can be checked and sent on purpose.
    const boxes = within(times).getAllByRole("checkbox") as HTMLInputElement[];
    const heldBox = boxes.find((box) => !box.checked)!;
    fireEvent.click(heldBox);
    fireEvent.click(screen.getByRole("button", { name: "Draft Reply With 4 Times" }));
    expect(handlers.onReplyWithTimes).toHaveBeenCalledWith(expect.arrayContaining([held]));
  });

  it("says what this conversation holds and releases one time or all of them", async () => {
    vi.spyOn(mailClient, "findAvailability").mockResolvedValue(found([candidate(44)]));
    vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] });
    const holds = [hold("one", 30), hold("two", 54)];
    const list = vi.spyOn(mailClient, "listOfferedHolds").mockResolvedValue(holds);
    const release = vi.spyOn(mailClient, "releaseOfferedHolds").mockResolvedValue([]);
    const changed = vi.fn();
    window.addEventListener(OFFERED_HOLDS_CHANGED, changed);
    renderScheduler(range, { threadId: "me@example.com:stan" });
    expect(await screen.findByText(/^Holding 2 times for Stan until /)).toBeInTheDocument();
    expect(list).toHaveBeenCalledWith("me@example.com:stan");

    fireEvent.click(screen.getByRole("button", { name: "Release Held Times" }));
    await waitFor(() => expect(release).toHaveBeenCalledWith({ threadId: "me@example.com:stan", reason: "manual" }));
    await waitFor(() => expect(changed).toHaveBeenCalled());

    fireEvent.click(await screen.findByRole("button", { name: "More actions" }));
    const items = within(screen.getByRole("menu", { name: "More actions" })).getAllByRole("menuitem");
    expect(items).toHaveLength(2);
    const secondItem = items[1];
    if (!secondItem) throw new Error("expected a second menu item");
    fireEvent.click(secondItem);
    await waitFor(() => expect(release).toHaveBeenLastCalledWith({ threadId: "me@example.com:stan", reason: "manual", holdIds: ["two"] }));
    window.removeEventListener(OFFERED_HOLDS_CHANGED, changed);
  });

  it("warns when a held time is now booked, from another conversation's booking or the calendar, and offers to release it", async () => {
    vi.spyOn(mailClient, "findAvailability").mockResolvedValue(found([candidate(44)]));
    const lunch = hold("lunch", 30, [ana], { conflict: { title: "Lunch with Stan", start: later(30), end: later(31) } });
    const dentist = hold("dentist", 54, [ana]);
    const unaffected = hold("free", 78, [ana]);
    vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({
      events: [
        { id: "dentist", accountId: "me@example.com", title: "Dentist", allDay: false, start: later(54.5), end: later(55.5) },
        { id: "holiday", accountId: "me@example.com", title: "Holiday", allDay: true, start: later(78).slice(0, 10), end: later(102).slice(0, 10) },
      ],
      errors: [],
    });
    vi.spyOn(mailClient, "listOfferedHolds").mockResolvedValue([lunch, dentist, unaffected]);
    const release = vi.spyOn(mailClient, "releaseOfferedHolds").mockResolvedValue([]);
    renderScheduler(range, { threadId: "me@example.com:ana" });
    const booked = await screen.findByText(/which you offered Ana, is now booked: Lunch with Stan\./);
    expect(await screen.findByText(/which you offered Ana, is now booked: Dentist\./)).toBeInTheDocument();
    expect(screen.queryByText(/is now booked: Holiday/)).not.toBeInTheDocument();
    fireEvent.click(within(booked).getByRole("button", { name: /^Release / }));
    await waitFor(() => expect(release).toHaveBeenCalledWith({ threadId: "me@example.com:ana", reason: "manual", holdIds: ["lunch"] }));
  });

  it("releases the conversation's held times as booked once its event is on the calendar", async () => {
    const start = later(26);
    const end = later(26.5);
    const check = vi.spyOn(mailClient, "checkProposedTime").mockResolvedValue({ status: "conflicting", conflicts: [{ start, end }], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [] });
    const event = { id: "lunch", accountId: "me@example.com", title: "Lunch with Stan", allDay: false, start, end };
    vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [event], errors: [] });
    vi.spyOn(mailClient, "listOfferedHolds").mockResolvedValue([hold("one", 26), hold("two", 50)]);
    const release = vi.spyOn(mailClient, "releaseOfferedHolds").mockResolvedValue([]);
    renderScheduler({ query: { kind: "specific", start, end }, durationMinutes: 30, timeZoneAssumed: false }, { identity: { title: "Lunch with Stan" }, threadId: "me@example.com:stan" });
    await waitFor(() => expect(release).toHaveBeenCalledWith({
      threadId: "me@example.com:stan", reason: "booked", event: { title: "Lunch with Stan", start, end },
    }));
    // Its own event never reads as a booking over its held time.
    expect(screen.queryByText(/is now booked/)).not.toBeInTheDocument();
    // Checking again after the release finds the same event and asks nothing more.
    await act(async () => { window.dispatchEvent(new Event(OFFERED_HOLDS_CHANGED)); });
    await waitFor(() => expect(check.mock.calls.length).toBeGreaterThanOrEqual(3));
    expect(await screen.findByText("Already on your calendar")).toBeInTheDocument();
    expect(release).toHaveBeenCalledTimes(1);
  });

  it("shows and releases nothing without a conversation", async () => {
    vi.spyOn(mailClient, "findAvailability").mockResolvedValue(found([candidate(44)]));
    vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] });
    const list = vi.spyOn(mailClient, "listOfferedHolds");
    renderScheduler(range);
    await screen.findByRole("group", { name: "Open times" });
    expect(list).not.toHaveBeenCalled();
    expect(screen.queryByText(/^Holding /)).not.toBeInTheDocument();
  });
});
