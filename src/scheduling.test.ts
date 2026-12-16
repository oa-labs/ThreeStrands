import { describe, expect, it } from "vitest";
import type { MeetingProposal } from "./domain";
import {
  boundedRange, clampMeetingMinutes, MAX_MEETING_MINUTES, MAX_SCHEDULE_RANGE_DAYS, MIN_MEETING_MINUTES,
  AFTERNOONS, ANY_TIME, MIDDAY, MORNINGS, planChatAvailability, planMeeting, planTimeSearch, SCHEDULE_LOOKAHEAD_DAYS, shiftedRange,
  offersFindTimes, searchedRange, spreadAcrossDays, suggestedSearch, windowsWithin,
} from "./scheduling";

const now = new Date("2026-09-29T12:00:00Z");
const day = 86_400_000;

function meeting(overrides: Partial<MeetingProposal> = {}): MeetingProposal {
  return {
    type: "meeting", intent: "schedule", title: "Kickoff", participants: [], location: null, rawTimeLanguage: "soon",
    normalizedStart: null, normalizedEnd: null, searchRangeStart: null, searchRangeEnd: null, durationMinutes: null,
    timeZone: "America/New_York", confidence: 0.9, evidence: { sourceMessageId: "m1", excerpt: "soon" }, ...overrides,
  };
}

describe("meeting scheduling plans", () => {
  it("checks an exact future time and takes its duration from the time itself", () => {
    const plan = planMeeting(meeting({ normalizedStart: "2026-10-01T19:00:00Z", normalizedEnd: "2026-10-01T19:45:00Z", durationMinutes: 30 }), now, 30);
    expect(plan).toEqual({ query: { kind: "specific", start: "2026-10-01T19:00:00.000Z", end: "2026-10-01T19:45:00.000Z" }, durationMinutes: 45, timeZoneAssumed: false });
  });

  it("reports an exact time that has already passed", () => {
    expect(planMeeting(meeting({ normalizedStart: "2026-09-28T19:00:00Z", normalizedEnd: "2026-09-28T19:30:00Z" }), now, 30).query).toBeNull();
  });

  it("searches a proposed range from now at the earliest and for at most the maximum span", () => {
    const plan = planMeeting(meeting({ searchRangeStart: "2026-09-20T00:00:00Z", searchRangeEnd: "2026-12-01T00:00:00Z", durationMinutes: 60 }), now, 30);
    expect(plan.query).toEqual({ kind: "range", start: now.toISOString(), end: new Date(now.getTime() + MAX_SCHEDULE_RANGE_DAYS * day).toISOString() });
    expect(plan.durationMinutes).toBe(60);
    expect(planMeeting(meeting({ searchRangeStart: "2026-09-01T00:00:00Z", searchRangeEnd: "2026-09-02T00:00:00Z" }), now, 30).query).toBeNull();
  });

  it("keeps a range to the weekdays the email named, and allows every day without them", () => {
    const range = { searchRangeStart: "2026-09-30T04:00:00Z", searchRangeEnd: "2026-10-07T04:00:00Z" };
    expect(planMeeting(meeting({ ...range, weekdays: [4, 2, 4] }), now, 30).bounds).toEqual({ ...ANY_TIME, weekdays: [2, 4] });
    // Saved before weekdays existed, empty, or holding no real weekday: every day.
    expect(planMeeting(meeting(range), now, 30).bounds).toBeUndefined();
    expect(planMeeting(meeting({ ...range, weekdays: [] }), now, 30).bounds).toBeUndefined();
    expect(planMeeting(meeting({ ...range, weekdays: [7, -1, 2.5] }), now, 30).bounds).toBeUndefined();
    // Only a range is narrowed; an exact time is checked as it is.
    expect(planMeeting(meeting({ normalizedStart: "2026-10-01T19:00:00Z", weekdays: [2] }), now, 30).bounds).toBeUndefined();
  });

  it("falls back to the next week and the user's timezone for a vague meeting", () => {
    const plan = planMeeting(meeting({ timeZone: null }), now, 25);
    expect(plan.query).toEqual({ kind: "range", start: now.toISOString(), end: new Date(now.getTime() + SCHEDULE_LOOKAHEAD_DAYS * day).toISOString() });
    expect(plan.durationMinutes).toBe(25);
    expect(plan.timeZoneAssumed).toBe(true);
  });

  it("bounds meeting length and search spans at, below, and above the limits", () => {
    expect(clampMeetingMinutes(MIN_MEETING_MINUTES - 1, 30)).toBe(MIN_MEETING_MINUTES);
    expect(clampMeetingMinutes(MIN_MEETING_MINUTES, 30)).toBe(MIN_MEETING_MINUTES);
    expect(clampMeetingMinutes(MAX_MEETING_MINUTES, 30)).toBe(MAX_MEETING_MINUTES);
    expect(clampMeetingMinutes(MAX_MEETING_MINUTES + 1, 30)).toBe(MAX_MEETING_MINUTES);
    expect(clampMeetingMinutes(null, 30)).toBe(30);
    const span = (days: number) => boundedRange(now, new Date(now.getTime() + days * day), now)!;
    const length = (query: { start: string; end: string }) => (Date.parse(query.end) - Date.parse(query.start)) / day;
    expect(length(span(MAX_SCHEDULE_RANGE_DAYS - 1))).toBe(MAX_SCHEDULE_RANGE_DAYS - 1);
    expect(length(span(MAX_SCHEDULE_RANGE_DAYS))).toBe(MAX_SCHEDULE_RANGE_DAYS);
    expect(length(span(MAX_SCHEDULE_RANGE_DAYS + 1))).toBe(MAX_SCHEDULE_RANGE_DAYS);
  });

  it("checks a stated start with no end for its stated or default length", () => {
    const plan = planMeeting(meeting({ normalizedStart: "2026-10-17T22:45:00Z", durationMinutes: 120 }), now, 30);
    expect(plan.query).toEqual({ kind: "specific", start: "2026-10-17T22:45:00.000Z", end: "2026-10-18T00:45:00.000Z" });
    expect(plan.durationMinutes).toBe(120);
    const fallback = planMeeting(meeting({ normalizedStart: "2026-10-17T22:45:00Z" }), now, 30);
    expect(fallback.query).toEqual({ kind: "specific", start: "2026-10-17T22:45:00.000Z", end: "2026-10-17T23:15:00.000Z" });
    expect(planMeeting(meeting({ normalizedStart: "2026-09-28T22:45:00Z" }), now, 30).query).toBeNull();
  });

  it("plans a date-only event as its day, not as a search for open times", () => {
    const plan = planMeeting(meeting({ intent: "attend", eventDate: "2026-11-07" }), now, 30);
    expect(plan).toEqual({ query: null, day: "2026-11-07", durationMinutes: 30, timeZoneAssumed: false, announced: true });
    // Today still counts; yesterday has passed.
    expect(planMeeting(meeting({ eventDate: "2026-09-29" }), now, 30).day).toBe("2026-09-29");
    const past = planMeeting(meeting({ eventDate: "2026-09-28" }), now, 30);
    expect(past.query).toBeNull();
    expect(past.day).toBeUndefined();
    // A start time is more specific than a day.
    expect(planMeeting(meeting({ normalizedStart: "2026-11-07T23:00:00Z", eventDate: "2026-11-07" }), now, 30).query?.kind).toBe("specific");
  });

  it("never searches the next week for an announced event with no date", () => {
    const plan = planMeeting(meeting({ intent: "attend" }), now, 30);
    expect(plan.query).toBeNull();
    expect(plan.undated).toBe(true);
    expect(plan.announced).toBe(true);
    // A meeting still to be arranged keeps the next-week search.
    expect(planMeeting(meeting(), now, 30).query?.kind).toBe("range");
  });

  it("plans a chat availability request from the calendar rather than the model's words", () => {
    const plan = planChatAvailability({ rangeStart: "2026-10-05T13:00:00Z", rangeEnd: "2026-10-09T21:00:00Z", durationMinutes: null, weekdays: [], dayStart: null, dayEnd: null }, now, 30);
    expect(plan).toEqual({
      query: { kind: "range", start: "2026-10-05T13:00:00.000Z", end: "2026-10-09T21:00:00.000Z" }, rangeStated: true, durationMinutes: 30, durationIsDefault: true, timeZoneAssumed: false,
      bounds: { weekdays: [], dayStart: null, dayEnd: null },
    });
    // "Thursday afternoon" arrives already narrowed, the same way Find Times narrows a search.
    expect(planChatAvailability({ rangeStart: "2026-10-05T13:00:00Z", rangeEnd: "2026-10-09T21:00:00Z", durationMinutes: 45, weekdays: [4], dayStart: "12:00", dayEnd: null }, now, 30).bounds)
      .toEqual({ weekdays: [4], dayStart: "12:00", dayEnd: null });
  });
});

describe("meeting length from the availability profile", () => {
  const search = { rangeStart: "2026-10-05T13:00:00Z", rangeEnd: "2026-10-09T21:00:00Z", weekdays: [], dayStart: null, dayEnd: null, reason: "" };

  it("marks a length only when nothing stated one, so a change of profile can replace it", () => {
    expect(planTimeSearch({ ...search, durationMinutes: null }, now, 30)).toMatchObject({ durationMinutes: 30, durationIsDefault: true });
    expect(planTimeSearch({ ...search, durationMinutes: 45 }, now, 30)).not.toHaveProperty("durationIsDefault");
    expect(planChatAvailability({ ...search, durationMinutes: 45 }, now, 30)).not.toHaveProperty("durationIsDefault");
    expect(planMeeting(meeting({ searchRangeStart: search.rangeStart, searchRangeEnd: search.rangeEnd }), now, 30))
      .toMatchObject({ durationMinutes: 30, durationIsDefault: true });
    expect(planMeeting(meeting({ searchRangeStart: search.rangeStart, searchRangeEnd: search.rangeEnd, durationMinutes: 45 }), now, 30))
      .not.toHaveProperty("durationIsDefault");
  });

  it("keeps the length a specific time was checked with", () => {
    expect(planMeeting(meeting({ normalizedStart: "2026-10-06T15:00:00Z" }), now, 30)).not.toHaveProperty("durationIsDefault");
  });
});

describe("reusing a meeting suggestion's search", () => {
  const nextWeek = { searchRangeStart: "2026-10-05T04:00:00Z", searchRangeEnd: "2026-10-12T04:00:00Z", rawTimeLanguage: "next week" };
  const task = {
    type: "task" as const, kind: "action" as const, title: "Send deck", notes: null, dueKind: "none" as const, dueValue: null,
    timeZone: null, repeatIntervalDays: null, confidence: 0.9, evidence: { sourceMessageId: "m1", excerpt: "deck" },
  };

  it("offers the first meeting still to be arranged over a range, saying where it came from", () => {
    const found = suggestedSearch([task, meeting({ ...nextWeek, durationMinutes: 45 }), meeting({ searchRangeStart: "2026-11-01T00:00:00Z", searchRangeEnd: "2026-11-02T00:00:00Z" })], now, 30);
    expect(found).toEqual({
      plan: { query: { kind: "range", start: "2026-10-05T04:00:00.000Z", end: "2026-10-12T04:00:00.000Z" }, rangeStated: true, durationMinutes: 45, timeZoneAssumed: false },
      reason: "From the suggested meeting: “next week”.",
      // The same key the suggestion's own Find Times starts its session with.
      proposalKey: JSON.stringify(["m1", "Kickoff", "2026-10-05T04:00:00Z", "2026-10-12T04:00:00Z"]),
    });
    expect(suggestedSearch([meeting({ ...nextWeek, rawTimeLanguage: "  " })], now, 30)?.reason).toBe("From the suggested meeting.");
  });

  it("leaves out events to attend, exact times, dated events, vague meetings, and ranges that have passed", () => {
    expect(suggestedSearch([], now, 30)).toBeNull();
    expect(suggestedSearch([task], now, 30)).toBeNull();
    expect(suggestedSearch([meeting({ ...nextWeek, intent: "attend" })], now, 30)).toBeNull();
    expect(suggestedSearch([meeting({ ...nextWeek, normalizedStart: "2026-10-06T19:00:00Z" })], now, 30)).toBeNull();
    expect(suggestedSearch([meeting({ eventDate: "2026-10-06" })], now, 30)).toBeNull();
    // Without a range of its own, a meeting is no better than Find Times reading the conversation.
    expect(suggestedSearch([meeting()], now, 30)).toBeNull();
    expect(suggestedSearch([meeting({ searchRangeStart: "2026-09-01T00:00:00Z", searchRangeEnd: "2026-09-02T00:00:00Z" })], now, 30)).toBeNull();
  });
});

describe("adjusting open-time searches", () => {
  const windows = [
    { weekday: 1, start: "09:00", end: "17:00" },
    { weekday: 2, start: "07:30", end: "11:00" },
    { weekday: 3, start: "13:00", end: "18:00" },
    { weekday: 4, start: "12:00", end: "12:30" },
  ];

  it("keeps working windows as set for any time", () => {
    expect(windowsWithin(windows, ANY_TIME)).toEqual(windows);
  });

  it("clips working windows to the morning, dropping windows that start at or after midday", () => {
    expect(windowsWithin(windows, { ...ANY_TIME, ...MORNINGS })).toEqual([
      { weekday: 1, start: "09:00", end: MIDDAY },
      { weekday: 2, start: "07:30", end: "11:00" },
    ]);
  });

  it("clips working windows to the afternoon, dropping windows that end by midday", () => {
    expect(windowsWithin(windows, { ...ANY_TIME, ...AFTERNOONS })).toEqual([
      { weekday: 1, start: MIDDAY, end: "17:00" },
      { weekday: 3, start: "13:00", end: "18:00" },
      { weekday: 4, start: "12:00", end: "12:30" },
    ]);
  });

  it("keeps only the allowed weekdays, within any hours set", () => {
    expect(windowsWithin(windows, { weekdays: [1, 3], dayStart: "15:00", dayEnd: "17:30" })).toEqual([
      { weekday: 1, start: "15:00", end: "17:00" },
      { weekday: 3, start: "15:00", end: "17:30" },
    ]);
    // Hours that miss every window leave nothing to search.
    expect(windowsWithin(windows, { weekdays: [2], dayStart: "11:00", dayEnd: null })).toEqual([]);
  });

  it("plans the search Find Times read from a conversation", () => {
    const search = {
      rangeStart: "2026-10-19T00:00:00-04:00", rangeEnd: "2026-10-26T00:00:00-04:00", durationMinutes: 45,
      weekdays: [4, 5], dayStart: "13:00", dayEnd: null, reason: "Matt asked for Thursday or Friday afternoon.",
    };
    expect(planTimeSearch(search, now, 30)).toEqual({
      query: { kind: "range", start: "2026-10-19T04:00:00.000Z", end: "2026-10-26T04:00:00.000Z" },
      // The conversation asked for this range, so Show More stays inside it.
      rangeStated: true,
      durationMinutes: 45,
      timeZoneAssumed: false,
      bounds: { weekdays: [4, 5], dayStart: "13:00", dayEnd: null },
    });
    // No stated length uses the default; a range already under way starts now.
    const underway = planTimeSearch({ ...search, durationMinutes: null, rangeStart: "2026-09-28T00:00:00Z", rangeEnd: "2026-10-02T00:00:00Z" }, now, 30);
    expect(underway.durationMinutes).toBe(30);
    expect(underway.query).toEqual({ kind: "range", start: now.toISOString(), end: "2026-10-02T00:00:00.000Z" });
    // A range that has since passed falls back to the coming week.
    const passed = planTimeSearch({ ...search, rangeStart: "2026-09-01T00:00:00Z", rangeEnd: "2026-09-02T00:00:00Z" }, now, 30);
    expect(passed.query).toEqual({ kind: "range", start: now.toISOString(), end: new Date(now.getTime() + SCHEDULE_LOOKAHEAD_DAYS * 86_400_000).toISOString() });
    // Named days and excluded times ride along, copied rather than shared.
    const excludedTimes = [{ start: "2026-10-20T17:00:00Z", end: "2026-10-20T18:00:00Z" }];
    const limited = planTimeSearch({ ...search, dates: ["2026-10-19", "2026-10-22"], excludedTimes }, now, 30);
    expect(limited.dates).toEqual(["2026-10-19", "2026-10-22"]);
    expect(limited.excludedTimes).toEqual(excludedTimes);
    expect(limited.excludedTimes).not.toBe(excludedTimes);
  });

  it("shifts a range by its own length, and caps the step at the longest range", () => {
    const week = { kind: "range" as const, start: "2026-10-19T04:00:00.000Z", end: "2026-10-26T04:00:00.000Z" };
    expect(shiftedRange(week, 1)).toEqual({ kind: "range", start: "2026-10-26T04:00:00.000Z", end: "2026-11-02T04:00:00.000Z" });
    expect(shiftedRange(week, -1)).toEqual({ kind: "range", start: "2026-10-12T04:00:00.000Z", end: "2026-10-19T04:00:00.000Z" });
    const long = { kind: "range" as const, start: "2026-10-01T00:00:00.000Z", end: "2026-12-01T00:00:00.000Z" };
    const next = shiftedRange(long, 1);
    expect(Date.parse(next.end) - Date.parse(next.start)).toBe(MAX_SCHEDULE_RANGE_DAYS * 86_400_000);
  });

  it("puts each day's first open time before any day's second, by day in the given time zone", () => {
    const slot = (start: string) => ({ start });
    // 03:00Z on the 20th is still the 19th in New York.
    const candidates = [slot("2026-10-19T13:00:00Z"), slot("2026-10-19T14:00:00Z"), slot("2026-10-20T03:00:00Z"), slot("2026-10-20T13:00:00Z")];
    expect(spreadAcrossDays(candidates, "America/New_York").map((candidate) => candidate.start)).toEqual([
      "2026-10-19T13:00:00Z", "2026-10-20T13:00:00Z", "2026-10-19T14:00:00Z", "2026-10-20T03:00:00Z",
    ]);
    // In UTC the second offered day has an afternoon time, which is offered over its earlier one;
    // that earlier one, still its day's first, then comes before the 19th's second.
    expect(spreadAcrossDays(candidates, "UTC").map((candidate) => candidate.start)).toEqual([
      "2026-10-19T13:00:00Z", "2026-10-20T13:00:00Z", "2026-10-20T03:00:00Z", "2026-10-19T14:00:00Z",
    ]);
  });

  it("spreads the offered times across the whole range and mixes mornings and afternoons", () => {
    // Two weeks of weekdays, each with a 9:00 and a 14:00 opening in UTC.
    const days = ["01", "02", "03", "04", "07", "08", "09", "10", "11", "14"];
    const candidates = days.flatMap((day) => [{ start: `2026-12-${day}T09:00:00Z` }, { start: `2026-12-${day}T14:00:00Z` }]);
    const offered = spreadAcrossDays(candidates, "UTC").slice(0, 3).map((candidate) => candidate.start);
    // First day's morning, a middle day's afternoon, last day's morning: not Dec 1, 2 and 3.
    expect(offered).toEqual(["2026-12-01T09:00:00Z", "2026-12-08T14:00:00Z", "2026-12-14T09:00:00Z"]);
    // Every slot is still there for Show More, and none twice.
    expect(new Set(spreadAcrossDays(candidates, "UTC")).size).toBe(candidates.length);
    // A day without an afternoon opening offers its morning instead.
    expect(spreadAcrossDays([{ start: "2026-12-01T09:00:00Z" }, { start: "2026-12-02T09:00:00Z" }], "UTC").map((candidate) => candidate.start))
      .toEqual(["2026-12-01T09:00:00Z", "2026-12-02T09:00:00Z"]);
  });

  it("offers days after the shown range before a second time on a day already shown", () => {
    const slot = (start: string) => ({ start });
    // Range Jan 1-14: only the 4th, 6th and 8th are open, with three times each; the 15th and 18th are past it.
    const candidates = [
      ...["11:00", "11:30", "11:45"].flatMap((time) => ["04", "06", "08"].map((day) => slot(`2027-01-${day}T${time}:00Z`))),
      slot("2027-01-15T11:00:00Z"), slot("2027-01-15T11:30:00Z"), slot("2027-01-18T11:00:00Z"),
    ];
    const ordered = spreadAcrossDays(candidates, "UTC", 3, "2027-01-15T00:00:00Z").map((candidate) => candidate.start);
    // The defaults stay inside the range, spread from its first open day to its last.
    expect(ordered.slice(0, 3)).toEqual(["2027-01-04T11:00:00Z", "2027-01-06T11:00:00Z", "2027-01-08T11:00:00Z"]);
    // Show More: the later days' first times, not the 4th's second time.
    expect(ordered.slice(3, 5)).toEqual(["2027-01-15T11:00:00Z", "2027-01-18T11:00:00Z"]);
    expect(ordered.slice(5, 8)).toEqual(["2027-01-04T11:30:00Z", "2027-01-06T11:30:00Z", "2027-01-08T11:30:00Z"]);
    expect(ordered).toHaveLength(candidates.length);
    // Without a range end, nothing is held back from the leading times.
    expect(spreadAcrossDays(candidates, "UTC").slice(0, 3).map((candidate) => candidate.start)).toContain("2027-01-18T11:00:00Z");
  });

  it("leads with unheld times and falls back to held ones only when there aren't enough", () => {
    const stan = [{ threadId: "stan", recipients: [{ email: "stan@example.com", name: "Stan" }] }];
    const slot = (start: string, held = false) => ({ start, ...(held ? { heldBy: stan } : {}) });
    // Three days; the 1st's morning and all of the 3rd are already offered to Stan.
    const candidates = [
      slot("2026-12-01T09:00:00Z", true), slot("2026-12-01T14:00:00Z"),
      slot("2026-12-02T09:00:00Z"), slot("2026-12-02T14:00:00Z"),
      slot("2026-12-03T09:00:00Z", true), slot("2026-12-03T14:00:00Z", true),
    ];
    const ordered = spreadAcrossDays(candidates, "UTC", 3).map((candidate) => candidate.start);
    // Two days have unheld times, so two lead unheld and one held time fills the third place.
    expect(ordered.slice(0, 2)).toEqual(["2026-12-01T14:00:00Z", "2026-12-02T14:00:00Z"]);
    expect(candidates.find((candidate) => candidate.start === ordered[2])?.heldBy).toBe(stan);
    // After the leading times, every unheld one comes before any held one, and none is dropped.
    expect(ordered.slice(3, 4)).toEqual(["2026-12-02T09:00:00Z"]);
    expect(ordered.slice(4).every((start) => candidates.find((candidate) => candidate.start === start)?.heldBy)).toBe(true);
    expect(new Set(ordered).size).toBe(candidates.length);
    // With enough unheld times, no held one leads.
    expect(spreadAcrossDays(candidates, "UTC", 2).slice(0, 2).map((candidate) => candidate.start))
      .toEqual(["2026-12-01T14:00:00Z", "2026-12-02T14:00:00Z"]);
  });

  it("leads each day with its longest flexible window", () => {
    const window = (start: string, end: string) => ({ start, end });
    // Monday has short morning gaps and an open afternoon; Tuesday two equal hours; Wednesday a short gap and a long morning.
    const candidates = [
      window("2026-12-21T09:00:00Z", "2026-12-21T09:30:00Z"), window("2026-12-21T10:00:00Z", "2026-12-21T10:30:00Z"),
      window("2026-12-21T13:00:00Z", "2026-12-21T17:00:00Z"),
      window("2026-12-22T09:00:00Z", "2026-12-22T10:00:00Z"), window("2026-12-22T14:00:00Z", "2026-12-22T15:00:00Z"),
      window("2026-12-23T08:00:00Z", "2026-12-23T08:30:00Z"), window("2026-12-23T09:30:00Z", "2026-12-23T11:45:00Z"),
    ];
    const ordered = spreadAcrossDays(candidates, "UTC", 3, undefined, { longestFirst: true }).map((candidate) => candidate.start);
    // Each day's longest leads, and the middle day's equal lengths keep the earlier one rather than switching to its afternoon.
    expect(ordered.slice(0, 3)).toEqual(["2026-12-21T13:00:00Z", "2026-12-22T09:00:00Z", "2026-12-23T09:30:00Z"]);
    // Show More: every day's second longest, then Monday's last.
    expect(ordered.slice(3)).toEqual(["2026-12-21T09:00:00Z", "2026-12-22T14:00:00Z", "2026-12-23T08:00:00Z", "2026-12-21T10:00:00Z"]);
    // Specific Times keep the earliest-first order.
    expect(spreadAcrossDays(candidates, "UTC", 3).slice(0, 3).map((candidate) => candidate.start))
      .toEqual(["2026-12-21T09:00:00Z", "2026-12-22T14:00:00Z", "2026-12-23T08:00:00Z"]);
  });

  it("searches one more span past the shown range", () => {
    const week = { kind: "range" as const, start: "2026-10-12T04:00:00.000Z", end: "2026-10-19T04:00:00.000Z" };
    expect(searchedRange(week)).toEqual({ kind: "range", start: week.start, end: "2026-10-26T04:00:00.000Z" });
  });
});

describe("offering Find Times while reading", () => {
  const read = { replying: false, suggestionsAvailable: true, loading: false };

  it("is offered when replying or when suggestions can't run, otherwise it stays offered (contract change: meeting proposals no longer hide it)", () => {
    expect(offersFindTimes({ ...read, replying: true })).toBe(true);
    expect(offersFindTimes({ ...read, suggestionsAvailable: false })).toBe(true);
    // Contract change: before, a meeting still to be arranged hid Find Times because its card already offered times.
    expect(offersFindTimes({ ...read })).toBe(true);
  });

  it("holds it back while suggestions are read (no-flash guard), unless replying", () => {
    expect(offersFindTimes({ ...read, loading: true })).toBe(false);
    expect(offersFindTimes({ ...read, replying: true, loading: true })).toBe(true);
    expect(offersFindTimes({ ...read, suggestionsAvailable: false, loading: true })).toBe(true);
  });
});
