import { afterEach, describe, expect, it, vi } from "vitest";
import { SIDE_BY_SIDE_START_MINUTES, STACK_INSET, addDays, dateTimeInputValue, eventColumnBox, eventDayBounds, formatEventDuration, formatUpcomingDate, friendlyZoneName, layOutDayEvents, localDay, localDayStart, occursOnDay, rangesOverlap, startOfWeek, timeZoneChoices } from "./calendarTime";
import type { ScheduleEvent } from "./domain";

function timedEvent(id: string, start: string, end: string): ScheduleEvent {
  return { id, accountId: "a@example.com", title: id, start, end, allDay: false };
}

/** Runs `run` with a formatter that reports the given name for each `timeZoneName` style. */
function withZoneNames(names: Partial<Record<string, string>>, run: () => void): void {
  const original = Intl.DateTimeFormat;
  class FakeDateTimeFormat {
    readonly options?: Intl.DateTimeFormatOptions;
    constructor(...args: [string?, Intl.DateTimeFormatOptions?]) { this.options = args[1]; }
    formatToParts() {
      const value = this.options?.timeZoneName ? names[this.options.timeZoneName] : undefined;
      return value === undefined ? [] : [{ type: "timeZoneName", value }];
    }
  }
  Intl.DateTimeFormat = FakeDateTimeFormat as unknown as typeof Intl.DateTimeFormat;
  try { run(); } finally { Intl.DateTimeFormat = original; }
}

describe("formatUpcomingDate", () => {
  // Wednesday, 2026-10-14, mid-morning.
  const now = new Date(2026, 9, 14, 10, 0);
  const on = (year: number, month: number, day: number, hour = 15) => timedEvent("e", new Date(year, month, day, hour).toISOString(), new Date(year, month, day, hour + 1).toISOString());
  const weekday = (date: Date) => new Intl.DateTimeFormat(undefined, { weekday: "short" }).format(date);

  it("says Today and Tomorrow, including for a meeting already under way", () => {
    expect(formatUpcomingDate(on(2026, 9, 14), now)).toBe("Today");
    expect(formatUpcomingDate(on(2026, 9, 14, 8), now)).toBe("Today");
    expect(formatUpcomingDate(on(2026, 9, 15), now)).toBe("Tomorrow");
    expect(formatUpcomingDate({ id: "a", accountId: "a@example.com", title: "a", allDay: true, start: "2026-10-15", end: "2026-10-16" }, now)).toBe("Tomorrow");
  });

  it("names the weekday within the coming week, then the month and day", () => {
    expect(formatUpcomingDate(on(2026, 9, 16), now)).toBe(weekday(new Date(2026, 9, 16)));
    expect(formatUpcomingDate(on(2026, 9, 20), now)).toBe(weekday(new Date(2026, 9, 20)));
    expect(formatUpcomingDate(on(2026, 9, 21), now)).toBe(new Intl.DateTimeFormat(undefined, { month: "short", day: "numeric" }).format(new Date(2026, 9, 21)));
  });

  it("adds the year only for another year", () => {
    expect(formatUpcomingDate(on(2027, 0, 5), now)).toBe(new Intl.DateTimeFormat(undefined, { month: "short", day: "numeric", year: "numeric" }).format(new Date(2027, 0, 5)));
  });
});

describe("formatEventDuration", () => {
  const minutes = (value: number) => value * 60_000;

  it("formats minutes and hours with hr and min", () => {
    expect(formatEventDuration(0)).toBe("0 min");
    expect(formatEventDuration(minutes(45))).toBe("45 min");
    expect(formatEventDuration(minutes(60))).toBe("1 hr");
    expect(formatEventDuration(minutes(90))).toBe("1 hr 30 min");
    expect(formatEventDuration(minutes(125))).toBe("2 hr 5 min");
    expect(formatEventDuration(minutes(23 * 60 + 59))).toBe("23 hr 59 min");
  });

  it("uses days and hours at 24 hours, dropping minutes", () => {
    expect(formatEventDuration(minutes(24 * 60))).toBe("1 day");
    expect(formatEventDuration(minutes(24 * 60 + 30))).toBe("1 day");
    expect(formatEventDuration(minutes(48 * 60))).toBe("2 days");
    expect(formatEventDuration(minutes(51 * 60))).toBe("2 days 3 hr");
  });
});

describe("calendar time helpers", () => {
  it("anchors weeks on Sunday regardless of the day passed in", () => {
    // 2026-09-22 is a Tuesday; its week starts Sunday 2026-09-20.
    for (let offset = 0; offset < 7; offset += 1) {
      const start = startOfWeek(new Date(2026, 8, 20 + offset));
      expect(start.getDay()).toBe(0);
      expect(start.getDate()).toBe(20);
    }
  });

  it("clamps events that spill outside the day to the day's own minutes", () => {
    const day = new Date(2026, 8, 22);
    const overnight = timedEvent("overnight", "2026-09-21T22:00:00", "2026-09-22T02:00:00");
    expect(eventDayBounds(overnight, day)).toEqual({ start: 0, end: 120 });

    const trailing = timedEvent("trailing", "2026-09-22T23:00:00", "2026-09-23T01:00:00");
    expect(eventDayBounds(trailing, day)).toEqual({ start: 23 * 60, end: 24 * 60 });
  });

  it("includes multi-day events on every day they span", () => {
    const event = timedEvent("span", "2026-09-21T22:00:00", "2026-09-23T02:00:00");
    expect(occursOnDay(event, new Date(2026, 8, 21))).toBe(true);
    expect(occursOnDay(event, new Date(2026, 8, 22))).toBe(true);
    expect(occursOnDay(event, new Date(2026, 8, 23))).toBe(true);
    expect(occursOnDay(event, new Date(2026, 8, 24))).toBe(false);
  });

  it("matches all-day events to their own local date only", () => {
    const allDay: ScheduleEvent = {
      id: "holiday", accountId: "a@example.com", title: "Holiday",
      start: "2026-09-22", end: "2026-09-23", allDay: true,
    };
    expect(occursOnDay(allDay, new Date(2026, 8, 22))).toBe(true);
    expect(occursOnDay(allDay, new Date(2026, 8, 23))).toBe(false);
  });

  it("includes every local date of a multi-day all-day event, excluding its end date", () => {
    const allDay: ScheduleEvent = {
      id: "offsite", accountId: "a@example.com", title: "Offsite",
      start: "2026-09-21", end: "2026-09-24", allDay: true,
    };
    expect(occursOnDay(allDay, new Date(2026, 8, 20))).toBe(false);
    for (const date of [21, 22, 23]) expect(occursOnDay(allDay, new Date(2026, 8, date))).toBe(true);
    expect(occursOnDay(allDay, new Date(2026, 8, 24))).toBe(false);
  });

  it("gives overlapping events side-by-side lanes and sequential events the full width", () => {
    const day = new Date(2026, 8, 22);
    const overlapping = layOutDayEvents([
      timedEvent("a", "2026-09-22T09:00:00", "2026-09-22T10:00:00"),
      timedEvent("b", "2026-09-22T09:30:00", "2026-09-22T10:30:00"),
      timedEvent("c", "2026-09-22T09:45:00", "2026-09-22T10:15:00"),
    ], day);
    expect(overlapping.map((entry) => entry.lane)).toEqual([0, 1, 2]);
    expect(overlapping.every((entry) => entry.lanes === 3)).toBe(true);
    expect(overlapping.map((entry) => entry.span)).toEqual([1, 1, 1]);

    const sequential = layOutDayEvents([
      timedEvent("a", "2026-09-22T09:00:00", "2026-09-22T10:00:00"),
      timedEvent("b", "2026-09-22T11:00:00", "2026-09-22T12:00:00"),
    ], day);
    expect(sequential.map((entry) => ({ lane: entry.lane, lanes: entry.lanes, span: entry.span }))).toEqual([
      { lane: 0, lanes: 1, span: 1 },
      { lane: 0, lanes: 1, span: 1 },
    ]);
  });

  it("lets an event fill lanes that are free throughout its time range", () => {
    const day = new Date(2026, 8, 22);
    const placed = layOutDayEvents([
      timedEvent("long", "2026-09-22T09:00:00", "2026-09-22T11:00:00"),
      timedEvent("early", "2026-09-22T09:00:00", "2026-09-22T09:30:00"),
      timedEvent("middle", "2026-09-22T09:30:00", "2026-09-22T10:30:00"),
      timedEvent("third", "2026-09-22T10:00:00", "2026-09-22T10:15:00"),
      timedEvent("late", "2026-09-22T10:30:00", "2026-09-22T11:00:00"),
    ], day);
    expect(placed.map(({ event, lane, lanes, span }) => ({ id: event.id, lane, lanes, span }))).toEqual([
      { id: "long", lane: 0, lanes: 3, span: 1 },
      { id: "early", lane: 1, lanes: 3, span: 2 },
      { id: "middle", lane: 1, lanes: 3, span: 1 },
      { id: "third", lane: 2, lanes: 3, span: 1 },
      { id: "late", lane: 1, lanes: 3, span: 2 },
    ]);
  });

  describe("stacking events that start well inside another", () => {
    const day = new Date(2026, 8, 22);
    const shape = (events: ScheduleEvent[]) => layOutDayEvents(events, day).map(({ event, lane, lanes, span, layer }) => ({ id: event.id, lane, lanes, span, layer }));

    it("keeps a long event full width and stacks two later starters side by side on top", () => {
      expect(shape([
        timedEvent("cs", "2026-09-22T09:30:00", "2026-09-22T11:35:00"),
        timedEvent("jblc", "2026-09-22T11:30:00", "2026-09-22T12:00:00"),
        timedEvent("josh", "2026-09-22T11:30:00", "2026-09-22T12:30:00"),
      ])).toEqual([
        { id: "cs", lane: 0, lanes: 1, span: 1, layer: 0 },
        { id: "josh", lane: 0, lanes: 2, span: 1, layer: 1 },
        { id: "jblc", lane: 1, lanes: 2, span: 1, layer: 1 },
      ]);
      expect(eventColumnBox({ lane: 0, lanes: 1, span: 1, layer: 0 })).toEqual({ left: 0, width: 1 });
      const box = eventColumnBox({ lane: 1, lanes: 2, span: 1, layer: 1 });
      expect(box.left).toBeCloseTo(STACK_INSET + (1 - STACK_INSET) / 2);
      expect(box.left + box.width).toBeCloseTo(1);
    });

    it("still puts a long and a short event that start together side by side", () => {
      expect(shape([
        timedEvent("long", "2026-09-22T16:00:00", "2026-09-22T20:00:00"),
        timedEvent("short", "2026-09-22T16:00:00", "2026-09-22T16:30:00"),
      ])).toEqual([
        { id: "long", lane: 0, lanes: 2, span: 1, layer: 0 },
        { id: "short", lane: 1, lanes: 2, span: 1, layer: 0 },
      ]);
    });

    it("treats a start exactly at the threshold as side by side and one minute later as stacked", () => {
      const base = timedEvent("base", "2026-09-22T09:00:00", "2026-09-22T12:00:00");
      const at = (minutes: number) => `2026-09-22T09:${String(minutes).padStart(2, "0")}:00`;
      expect(SIDE_BY_SIDE_START_MINUTES).toBe(30);
      expect(shape([base, timedEvent("e", at(30), "2026-09-22T10:00:00")]).map((entry) => entry.layer)).toEqual([0, 0]);
      expect(shape([base, timedEvent("e", at(31), "2026-09-22T10:00:00")]).map((entry) => entry.layer)).toEqual([0, 1]);
    });

    it("places three events starting within the threshold in three lanes", () => {
      expect(shape([
        timedEvent("a", "2026-09-22T09:00:00", "2026-09-22T10:00:00"),
        timedEvent("b", "2026-09-22T09:10:00", "2026-09-22T10:00:00"),
        timedEvent("c", "2026-09-22T09:20:00", "2026-09-22T10:00:00"),
      ]).map(({ lane, lanes, layer }) => [lane, lanes, layer])).toEqual([[0, 3, 0], [1, 3, 0], [2, 3, 0]]);
    });

    it("cascades a chain of later starters one layer at a time", () => {
      expect(shape([
        timedEvent("a", "2026-09-22T09:00:00", "2026-09-22T13:00:00"),
        timedEvent("b", "2026-09-22T10:00:00", "2026-09-22T13:00:00"),
        timedEvent("c", "2026-09-22T11:00:00", "2026-09-22T13:00:00"),
      ]).map(({ id, lanes, layer }) => [id, lanes, layer])).toEqual([["a", 1, 0], ["b", 1, 1], ["c", 1, 2]]);
    });

    it("lays out what follows a stack from the base again", () => {
      expect(shape([
        timedEvent("a", "2026-09-22T09:00:00", "2026-09-22T11:00:00"),
        timedEvent("b", "2026-09-22T10:00:00", "2026-09-22T10:30:00"),
        timedEvent("later", "2026-09-22T11:00:00", "2026-09-22T12:00:00"),
      ]).map(({ id, lanes, layer }) => [id, lanes, layer])).toEqual([["a", 1, 0], ["b", 1, 1], ["later", 1, 0]]);
    });
  });

  it("gives the instant local midnight begins a date, in summer and winter", () => {
    // Tests run in America/New_York.
    expect(localDayStart("2026-11-16")).toBe("2026-11-16T05:00:00.000Z");
    expect(localDayStart("2026-07-01")).toBe("2026-07-01T04:00:00.000Z");
    // Clocks change at 2am, after that day's midnight.
    expect(localDayStart("2026-03-08")).toBe("2026-03-08T05:00:00.000Z");
  });

  it("adds days across month boundaries", () => {
    const next = addDays(new Date(2026, 8, 30), 1);
    expect(next.getMonth()).toBe(9);
    expect(next.getDate()).toBe(1);
  });

  it("shifts a local day start by whole days, across months", () => {
    expect(localDayStart("2026-11-16", 1)).toBe("2026-11-17T05:00:00.000Z");
    expect(localDayStart("2026-01-31", 1)).toBe("2026-02-01T05:00:00.000Z");
    expect(localDayStart("2026-07-01", -1)).toBe("2026-06-30T04:00:00.000Z");
  });

  it("formats a date as its local calendar day", () => {
    expect(localDay(new Date(2026, 0, 5, 23, 59))).toBe("2026-01-05");
    expect(localDay(new Date(2026, 11, 25, 0, 1))).toBe("2026-12-25");
    // Just after UTC midnight is still the previous local day in New York.
    expect(localDay(new Date("2026-07-01T02:00:00.000Z"))).toBe("2026-06-30");
  });

  it("formats a stored instant as a local datetime-local value", () => {
    expect(dateTimeInputValue(null)).toBe("");
    expect(dateTimeInputValue(undefined)).toBe("");
    expect(dateTimeInputValue("")).toBe("");
    expect(dateTimeInputValue("not a date at all")).toBe("not a date at al");
    expect(dateTimeInputValue("2026-07-01T14:30:00.000Z")).toBe("2026-07-01T10:30");
    expect(dateTimeInputValue("2026-01-15T14:30:00.000Z")).toBe("2026-01-15T09:30");
  });

  it("overlaps ranges that share an instant, but not ones that only touch", () => {
    const range = (start: string, end: string) => ({ start, end });
    const tenToEleven = range("2026-07-01T10:00:00.000Z", "2026-07-01T11:00:00.000Z");
    expect(rangesOverlap(tenToEleven, range("2026-07-01T10:30:00.000Z", "2026-07-01T11:30:00.000Z"))).toBe(true);
    expect(rangesOverlap(tenToEleven, range("2026-07-01T11:00:00.000Z", "2026-07-01T12:00:00.000Z"))).toBe(false);
    expect(rangesOverlap(tenToEleven, range("2026-07-01T09:00:00.000Z", "2026-07-01T10:00:00.000Z"))).toBe(false);
    expect(rangesOverlap(tenToEleven, range("2026-07-01T10:15:00.000Z", "2026-07-01T10:45:00.000Z"))).toBe(true);
    expect(rangesOverlap(
      { start: new Date("2026-07-01T10:30:00.000Z"), end: new Date("2026-07-01T12:00:00.000Z") },
      tenToEleven,
    )).toBe(true);
  });
});

describe("timezone names", () => {
  it("uses names people recognize, the same in summer and winter, without bare offsets", () => {
    for (const at of [new Date("2026-07-01T12:00:00Z"), new Date("2026-12-01T12:00:00Z")]) {
      expect(friendlyZoneName("America/New_York", at)).toBe("Eastern Time (ET)");
      expect(friendlyZoneName("America/Los_Angeles", at)).toBe("Pacific Time (PT)");
    }
    expect(friendlyZoneName("Europe/Paris")).not.toMatch(/GMT[+-]/);
    expect(friendlyZoneName("Not/AZone")).toBe("Not/AZone");
  });

  it("names UTC in full, whatever the engine calls it", () => {
    withZoneNames({ longGeneric: "GMT", shortGeneric: "GMT", shortOffset: "GMT" }, () => {
      expect(friendlyZoneName("UTC")).toBe("Coordinated Universal Time (UTC)");
      expect(friendlyZoneName("Etc/UTC")).toBe("Coordinated Universal Time (UTC)");
    });
    expect(friendlyZoneName("UTC")).toBe("Coordinated Universal Time (UTC)");
    expect(friendlyZoneName("Etc/UTC")).toBe("Coordinated Universal Time (UTC)");
  });

  it("labels offset-only generic names with the city and a short offset, however spelled", () => {
    // V8 and WebKit spell the same offset-only generic name differently.
    for (const [longGeneric, shortOffset] of [
      ["GMT+00:00", "GMT"],
      ["GMT", "GMT+00:00"],
      ["GMT+0", "GMT+0"],
    ] as const) {
      withZoneNames({ longGeneric, shortGeneric: longGeneric, shortOffset, longOffset: longGeneric }, () => {
        expect(friendlyZoneName("Atlantic/Reykjavik")).toBe("Reykjavik (GMT+0)");
      });
    }
    withZoneNames({ longGeneric: "GMT-03:00", shortGeneric: "GMT-3", shortOffset: "GMT-03:00", longOffset: "GMT-03:00" }, () => {
      expect(friendlyZoneName("America/Santiago")).toBe("Santiago (GMT-3)");
    });
    withZoneNames({ longGeneric: "GMT+05:30", shortGeneric: "GMT+5:30", shortOffset: "GMT+05:30", longOffset: "GMT+05:30" }, () => {
      expect(friendlyZoneName("Asia/Kolkata")).toBe("Kolkata (GMT+5:30)");
    });
  });

  it("keeps recognizable names unchanged and drops offset abbreviations", () => {
    withZoneNames({ longGeneric: "Eastern Time", shortGeneric: "ET", shortOffset: "GMT-4" }, () => {
      expect(friendlyZoneName("America/New_York")).toBe("Eastern Time (ET)");
    });
    withZoneNames({ longGeneric: "Eastern Time", shortGeneric: "GMT-4", shortOffset: "GMT-4" }, () => {
      expect(friendlyZoneName("America/New_York")).toBe("Eastern Time");
    });
  });

  it("never shows a bare offset for a real zone an engine may name only by its offset", () => {
    const at = new Date("2026-07-01T12:00:00Z");
    const reykjavik = friendlyZoneName("Atlantic/Reykjavik", at);
    expect(reykjavik).not.toMatch(/^(GMT|UTC)([+-]\d{1,2}(:\d{2})?)?$/i);
    expect(reykjavik).toMatch(/Reykjavik|Greenwich/);
    expect(friendlyZoneName("Etc/GMT+5", at)).toBe("GMT-5");
  });

  it("does not repeat the city in choices whose label already names it", () => {
    withZoneNames({ longGeneric: "GMT+00:00", shortGeneric: "GMT", shortOffset: "GMT", longOffset: "GMT+00:00" }, () => {
      const { all } = timeZoneChoices("Atlantic/Reykjavik");
      expect(all.find((choice) => choice.value === "Atlantic/Reykjavik")?.label).toBe("Reykjavik (GMT+0)");
    });
  });

  afterEach(() => { vi.useRealTimers(); });

  it("lists common zones first and every other zone once by city, keeping an unlisted current zone", () => {
    // The zone label is read at the real date, which is ambiguous in the repeated hour when clocks go back, so pin a plain autumn day.
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(new Date(2026, 10, 17, 10, 0));
    const { common, all } = timeZoneChoices("Etc/GMT+5");
    expect(common[0]).toEqual({ value: "America/New_York", label: "Eastern Time (ET)" });
    expect(all.some((choice) => choice.value === "America/New_York")).toBe(false);
    expect(all.find((choice) => choice.value === "America/Detroit")?.label).toBe("Detroit — Eastern Time (ET)");
    expect(all.some((choice) => choice.value === "Etc/GMT+5")).toBe(true);
    const values = [...common, ...all].map((choice) => choice.value);
    expect(new Set(values).size).toBe(values.length);
  });
});
