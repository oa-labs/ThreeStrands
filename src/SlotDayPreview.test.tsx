import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { breakWarning, SlotDayPreview } from "./SlotDayPreview";
import { clearScheduleCache } from "./calendarScheduleCache";
import { mailClient } from "./data/client";
import type { ScheduleEvent } from "./domain";
import { TIGHT_BREAK_MINUTES } from "./scheduling";

// Tests run with TZ=America/New_York (vite.config.ts), matching the zone below.
const timeZone = "America/New_York";
const at = (hour: number, minute = 0) => new Date(2026, 9, 1, hour, minute).toISOString();
const event = (id: string, title: string, start: string, end: string, extra: Partial<ScheduleEvent> = {}): ScheduleEvent =>
  ({ id, accountId: "you@example.com", calendarId: "primary", title, allDay: false, start, end, ...extra });
const slot = { start: at(13), end: at(13, 30) };

function renderDay(events: ScheduleEvent[], target = slot) {
  const list = vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events, errors: [] });
  render(<SlotDayPreview id="day" slot={target} timeZone={timeZone} />);
  return list;
}
const rows = async () => {
  const day = await screen.findByRole("region", { name: /October 1/ });
  await within(day).findByRole("list");
  return within(day).getAllByRole("listitem").map((item) => item.textContent);
};

describe("SlotDayPreview", () => {
  beforeEach(clearScheduleCache);
  afterEach(() => { cleanup(); vi.restoreAllMocks(); });

  it("shows the meetings on either side of the time, where they are, and the free time between", async () => {
    renderDay([
      event("early", "Breakfast", at(8), at(8, 30)),
      event("before", "Design review", at(11), at(12, 30), { location: "Room 4B" }),
      event("after", "1:1 with Sam", at(14), at(14, 30), { location: "Zoom" }),
      event("late", "Gym", at(18), at(19)),
    ]);
    const shown = await rows();
    expect(shown).toEqual([
      expect.stringContaining("Design review"),
      "30 min after Design review",
      expect.stringContaining("This time"),
      "30 min before 1:1 with Sam",
      expect.stringContaining("1:1 with Sam"),
    ]);
    expect(shown[0]).toContain("Room 4B");
    expect(shown[4]).toContain("Zoom");
    // Only the neighbors show until the whole day is asked for.
    expect(screen.queryByText("Breakfast")).not.toBeInTheDocument();
  });

  it("marks a break shorter than the tight limit, but not one at the limit", async () => {
    renderDay([
      event("before", "Planning", at(12, 30), at(13)),
      event("after", "Interview", at(13, 30 + TIGHT_BREAK_MINUTES), at(14, 30)),
    ]);
    await rows();
    const tight = screen.getByText("Right after Planning");
    expect(tight).toHaveClass("slot-day-break-tight");
    expect(screen.getByText(`${TIGHT_BREAK_MINUTES} min before Interview`)).not.toHaveClass("slot-day-break-tight");
  });

  it("names events that overlap without blocking the time, and gives no break beside them", async () => {
    renderDay([
      event("before", "Planning", at(11), at(12)),
      event("hold", "Focus time", at(12, 45), at(13, 15)),
    ]);
    const shown = await rows();
    expect(shown).toEqual([expect.stringContaining("Planning"), expect.stringContaining("Focus time"), expect.stringContaining("This time")]);
    expect(shown[1]).toContain("Overlaps, but doesn’t block this time");
  });

  it("calls an overlap inside a checked time's busy interval a conflict, and leaves others overlapping", async () => {
    vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({
      events: [event("crit", "Design crit", at(12, 45), at(13, 15)), event("hold", "Focus time", at(13, 20), at(14))],
      errors: [],
    });
    render(<SlotDayPreview id="day" slot={slot} timeZone={timeZone} context={{ conflicts: [{ start: at(13), end: at(13, 15) }] }} />);
    const shown = await rows();
    expect(shown).toEqual([expect.stringContaining("Design crit"), expect.stringContaining("This time"), expect.stringContaining("Focus time")]);
    expect(shown[0]).toContain("Conflicts with this time");
    expect(shown[0]).not.toContain("doesn’t block");
    expect(screen.getByText("Conflicts with this time")).toHaveClass("slot-day-detail-conflict");
    expect(shown[2]).toContain("Overlaps, but doesn’t block this time");
  });

  it("shows a meeting already added at this time as the time itself, with the breaks around it", async () => {
    const added = event("added", "Entrepreneur Day", at(13), at(13, 30));
    vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [event("before", "Planning", at(12, 30), at(12, 50)), added], errors: [] });
    const context = { conflicts: [slot], matched: { kind: "same" as const, event: added } };
    render(<SlotDayPreview id="day" slot={slot} timeZone={timeZone} context={context} />);
    const shown = await rows();
    expect(shown).toEqual([expect.stringContaining("Planning"), "10 min after Planning", expect.stringContaining("This time")]);
    expect(screen.queryByText("Entrepreneur Day")).not.toBeInTheDocument();
    expect(breakWarning([added], slot, context)).toBeNull();
  });

  it("names a possible match as possibly this meeting rather than a conflict", async () => {
    const venue = event("venue", "Pitch practice", at(13), at(13, 30));
    vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [venue], errors: [] });
    render(<SlotDayPreview id="day" slot={slot} timeZone={timeZone} context={{ conflicts: [slot], matched: { kind: "maybe", event: venue } }} />);
    const shown = await rows();
    expect(shown[0]).toContain("Pitch practice");
    expect(shown[0]).toContain("May already be this meeting");
    expect(screen.queryByText("Conflicts with this time")).not.toBeInTheDocument();
  });

  it("shows a day its caller has just read without reading it again", async () => {
    const list = vi.spyOn(mailClient, "listScheduleEvents");
    render(<SlotDayPreview id="day" slot={slot} timeZone={timeZone} events={[event("before", "Planning", at(11), at(12))]} />);
    expect(await rows()).toEqual([expect.stringContaining("Planning"), "1 hr after Planning", expect.stringContaining("This time")]);
    expect(screen.queryByRole("status")).not.toBeInTheDocument();
    expect(list).not.toHaveBeenCalled();
  });

  it("leaves out declined meetings and copies of one meeting on two calendars", async () => {
    renderDay([
      event("declined", "Skipped sync", at(12), at(12, 45), { responseStatus: "declined" }),
      event("copy-1", "All hands", at(14), at(15)),
      event("copy-2", "All hands", at(14), at(15), { calendarId: "team" }),
    ]);
    const shown = await rows();
    expect(shown).toEqual([expect.stringContaining("This time"), "30 min before All hands", expect.stringContaining("All hands")]);
  });

  it("shows the full day, all-day events first, and back", async () => {
    renderDay([
      { ...event("offsite", "Offsite", "2026-10-01", "2026-10-02"), allDay: true },
      event("early", "Breakfast", at(8), at(8, 30)),
      event("before", "Design review", at(11), at(12, 30)),
      event("late", "Gym", at(18), at(19)),
    ]);
    await rows();
    fireEvent.click(screen.getByRole("button", { name: "Show Full Day" }));
    expect(await rows()).toEqual([
      expect.stringContaining("Offsite"),
      expect.stringContaining("Breakfast"),
      expect.stringContaining("Design review"),
      "30 min after Design review",
      expect.stringContaining("This time"),
      "4 hr 30 min before Gym",
      expect.stringContaining("Gym"),
    ]);
    fireEvent.click(screen.getByRole("button", { name: "Show Less" }));
    expect(screen.queryByText("Breakfast")).not.toBeInTheDocument();
  });

  it("shows each meeting as its own card, with a long place kept to one line and given in full on hover", async () => {
    const address = "Aladdin's Eatery Cranberry Twp, 20424 Rte 19 #400, Cranberry Township, PA 16066, USA";
    renderDay([event("before", "Lunch", at(12), at(12, 30), { location: address }), event("after", "1:1", at(14), at(14, 30))]);
    await rows();
    const lunch = screen.getByText("Lunch").closest("li")!;
    expect(lunch).toHaveClass("slot-day-event");
    expect(within(lunch).getByTitle(address)).toHaveClass("slot-day-meta");
    // The free time between meetings is a connector, not another card.
    expect(screen.getByText("30 min after Lunch")).not.toHaveClass("slot-day-event");
    expect(screen.getByText("This time").closest("li")).toHaveClass("slot-day-proposed");
  });

  it("shows a day read before at once, without saying it is loading, while it reads it again", async () => {
    const list = renderDay([event("before", "Planning", at(11), at(12))]);
    await rows();
    cleanup();
    list.mockImplementation(() => new Promise(() => undefined));
    render(<SlotDayPreview id="day" slot={slot} timeZone={timeZone} />);
    expect(screen.getByText("Planning")).toBeInTheDocument();
    expect(screen.queryByRole("status")).not.toBeInTheDocument();
    expect(list).toHaveBeenCalledTimes(2);
  });

  it("flags a time back-to-back with a meeting or with a break under the tight limit, but not one at it", () => {
    expect(breakWarning([event("before", "Planning", at(12, 30), at(13))], slot)).toBe("Tight");
    expect(breakWarning([event("after", "Interview", at(13, 30), at(14))], slot)).toBe("Tight");
    expect(breakWarning([event("before", "Planning", at(12, 30), at(12, 60 - TIGHT_BREAK_MINUTES + 1))], slot)).toBe("Tight");
    expect(breakWarning([event("before", "Planning", at(12, 0), at(12, 60 - TIGHT_BREAK_MINUTES))], slot)).toBeNull();
    expect(breakWarning([], slot)).toBeNull();
  });

  it("flags a break shorter than the drive time buffer when that is longer than a tight break", () => {
    // The slot starts at 13:00; a 30 minute break is fine for a call but short for a 45 minute drive.
    const before = [event("before", "Planning", at(12, 0), at(12, 30))];
    expect(breakWarning(before, slot)).toBeNull();
    expect(breakWarning(before, slot, {}, 45)).toBe("Tight");
    expect(breakWarning(before, slot, {}, 30)).toBeNull();
    // A buffer under the tight limit changes nothing.
    expect(breakWarning(before, slot, {}, 5)).toBeNull();
  });

  it("flags a flexible window only when the meeting can't fit in it with a break from its neighbors", () => {
    // The window runs 13:00 – 14:00 between two meetings, so it touches both.
    const window = { start: at(13), end: at(14) };
    const between = [event("before", "Planning", at(12), at(13)), event("after", "Interview", at(14), at(15))];
    // A 30 minute meeting leaves 30 minutes, enough for the tight limit on each side.
    expect(breakWarning(between, window, {}, 0, 60 - 2 * TIGHT_BREAK_MINUTES)).toBeNull();
    expect(breakWarning(between, window, {}, 0, 60 - 2 * TIGHT_BREAK_MINUTES + 1)).toBe("Tight");
    // With a meeting on one side only, only that side needs the break.
    expect(breakWarning(between.slice(0, 1), window, {}, 0, 60 - TIGHT_BREAK_MINUTES)).toBeNull();
    expect(breakWarning(between.slice(0, 1), window, {}, 0, 60)).toBe("Tight");
    // A break already outside the window counts toward the limit.
    expect(breakWarning([event("before", "Planning", at(12), at(12, 50))], window, {}, 0, 60 - (TIGHT_BREAK_MINUTES - 10))).toBeNull();
    // An in-person meeting needs its drive time instead, when that is longer.
    expect(breakWarning(between.slice(0, 1), window, {}, 45, 30)).toBe("Tight");
    expect(breakWarning(between.slice(0, 1), window, {}, 30, 30)).toBeNull();
    expect(breakWarning([], window, {}, 0, 60)).toBeNull();
  });

  it("says when nothing else is on the calendar that day", async () => {
    renderDay([]);
    await rows();
    expect(screen.getByText("Nothing else on your calendar that day.")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Show Full Day" })).not.toBeInTheDocument();
  });

  it("says why the day could not be read and can try again", async () => {
    const list = vi.spyOn(mailClient, "listScheduleEvents").mockRejectedValueOnce(new Error("Calendar is offline."))
      .mockResolvedValueOnce({ events: [event("before", "Planning", at(11), at(12))], errors: [] });
    render(<SlotDayPreview id="day" slot={slot} timeZone={timeZone} />);
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Calendar is offline.");
    fireEvent.click(within(alert).getByRole("button", { name: "Try Again" }));
    expect(await screen.findByText("Planning")).toBeInTheDocument();
    expect(list).toHaveBeenCalledTimes(2);
  });
});
