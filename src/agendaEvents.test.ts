import { describe, expect, it } from "vitest";
import { eventDays, formatClockTime, isDeclined, mergeCalendarCopies } from "./agendaEvents";
import type { ScheduleEvent } from "./domain";

const at = (id: string, start: string, end: string, overrides: Partial<ScheduleEvent> = {}): ScheduleEvent =>
  ({ id, accountId: "a@example.com", title: "Sync", start, end, allDay: false, ...overrides });

describe("mergeCalendarCopies", () => {
  it("keeps one copy of the same meeting, preferring one not declined, in its first place", () => {
    const merged = mergeCalendarCopies([
      at("early", "2026-10-23T08:00:00Z", "2026-10-23T08:30:00Z", { title: "Breakfast" }),
      at("declined", "2026-10-23T16:00:00Z", "2026-10-23T17:00:00Z", { responseStatus: "declined", accountId: "b@example.com" }),
      at("going", "2026-10-23T12:00:00-04:00", "2026-10-23T13:00:00-04:00", { title: " sync " }),
    ]);
    expect(merged.map((event) => event.id)).toEqual(["early", "going"]);
  });

  it("keeps events that differ in title, start, or end", () => {
    const merged = mergeCalendarCopies([
      at("one", "2026-10-23T16:00:00Z", "2026-10-23T17:00:00Z"),
      at("later", "2026-10-23T16:30:00Z", "2026-10-23T17:00:00Z"),
      at("longer", "2026-10-23T16:00:00Z", "2026-10-23T18:00:00Z"),
      at("other", "2026-10-23T16:00:00Z", "2026-10-23T17:00:00Z", { title: "Review" }),
    ]);
    expect(merged).toHaveLength(4);
  });

  it("keeps a declined meeting when it is the only copy", () => {
    const merged = mergeCalendarCopies([at("only", "2026-10-23T16:00:00Z", "2026-10-23T17:00:00Z", { responseStatus: "declined" })]);
    expect(merged.map(isDeclined)).toEqual([true]);
  });
});

describe("eventDays", () => {
  const from = "2026-10-19";
  const to = "2026-10-25";
  const local = (day: number, hour = 12, minute = 0) => new Date(2026, 9, day, hour, minute).toISOString();
  const allDay = (id: string, start: string, end: string, overrides: Partial<ScheduleEvent> = {}): ScheduleEvent =>
    at(id, start, end, { allDay: true, ...overrides });

  it("marks the day of a timed event", () => {
    expect([...eventDays([at("a", local(23, 9), local(23, 10))], from, to)]).toEqual(["2026-10-23"]);
  });

  it("marks every day of a multi-day all-day event, its end day excluded", () => {
    expect([...eventDays([allDay("a", "2026-10-22", "2026-10-25")], from, to)].sort())
      .toEqual(["2026-10-22", "2026-10-23", "2026-10-24"]);
    expect([...eventDays([allDay("a", "2026-10-23", "2026-10-24")], from, to)]).toEqual(["2026-10-23"]);
  });

  it("marks both days of an event crossing midnight", () => {
    expect([...eventDays([at("a", local(23, 23), local(24, 1))], from, to)].sort())
      .toEqual(["2026-10-23", "2026-10-24"]);
  });

  it("does not count working locations or declined events", () => {
    expect(eventDays([
      allDay("home", "2026-10-23", "2026-10-24", { eventType: "workingLocation" }),
      at("declined", local(24, 9), local(24, 10), { responseStatus: "declined" }),
    ], from, to)).toEqual(new Set());
  });

  it("ignores out-of-range events and clips an event that spans the range", () => {
    expect(eventDays([
      at("before", local(18, 9), local(18, 10)),
      at("after", local(26, 9), local(26, 10)),
    ], from, to)).toEqual(new Set());
    expect([...eventDays([allDay("span", "2026-10-17", "2026-10-20")], from, to)]).toEqual(["2026-10-19"]);
  });

  it("is empty for no events and for an inverted range", () => {
    expect(eventDays([], from, to)).toEqual(new Set());
    expect(eventDays([at("a", local(23, 9), local(23, 10))], to, from)).toEqual(new Set());
  });
});

describe("formatClockTime", () => {
  it("lowercases the day period, as event times do", () => {
    expect(formatClockTime(new Date(2026, 9, 23, 16, 51))).not.toMatch(/[AP]M/);
  });
});
