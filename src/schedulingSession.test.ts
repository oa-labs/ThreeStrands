import { renderHook, act } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MeetingProposal, OfferedTimes } from "./domain";
import { ANY_TIME, meetingProposalKey, MORNINGS, SCHEDULE_LOOKAHEAD_DAYS } from "./scheduling";
import {
  adjustSchedulingSession, clearSchedulingSession, clearSchedulingSessions, draftSessionKey, ensureMeetingSession,
  MAX_SCHEDULING_SESSIONS, OFFER_FORMAT_KEY, readOfferFormat, readSchedulingSession, replaceSchedulingSearch, saveOfferFormat,
  seedComingWeek, seedFromChat, seedFromInvitation, seedFromMeeting, seedFromOfferedTimes, seedFromTimeSearch,
  selectInSchedulingSession, setSchedulingCoworkers, setSchedulingReadFrom, startSchedulingSession, threadSessionKey, useOfferFormat,
  useSchedulingSession,
} from "./schedulingSession";

const now = new Date("2026-12-07T15:00:00Z");
const day = 86_400_000;
const key = threadSessionKey("t1");

function meeting(overrides: Partial<MeetingProposal> = {}): MeetingProposal {
  return {
    type: "meeting", intent: "schedule", title: "Planning", participants: ["ann@partner.com"], location: null, rawTimeLanguage: "early January",
    normalizedStart: null, normalizedEnd: null, searchRangeStart: "2027-01-04T05:00:00Z", searchRangeEnd: "2027-01-09T05:00:00Z", weekdays: [2, 4],
    durationMinutes: 45, timeZone: "America/New_York", confidence: 0.9, evidence: { sourceMessageId: "m1", excerpt: "early January" }, ...overrides,
  };
}

const identity = { title: "Planning", sourceMessageId: "m1", people: ["ann@partner.com"] };

beforeEach(() => clearSchedulingSessions());
afterEach(() => localStorage.removeItem(OFFER_FORMAT_KEY));

describe("meeting suggestion identity", () => {
  it("keys a suggestion by the message, title, and range it came from", () => {
    expect(meetingProposalKey(meeting())).toBe(JSON.stringify(["m1", "Planning", "2027-01-04T05:00:00Z", "2027-01-09T05:00:00Z"]));
    // A retitled or reranged suggestion is a different meeting, a rerun of the same one is not.
    expect(meetingProposalKey(meeting({ title: "Planning review" }))).not.toBe(meetingProposalKey(meeting()));
    expect(meetingProposalKey(meeting({ searchRangeEnd: "2027-01-10T05:00:00Z" }))).not.toBe(meetingProposalKey(meeting()));
    expect(meetingProposalKey({ ...meeting(), rawTimeLanguage: "different words" })).toBe(meetingProposalKey(meeting()));
  });
});

describe("scheduling sessions", () => {
  it("keeps the session when the same meeting is asked for again, and lets another meeting take it over", () => {
    const first = ensureMeetingSession(key, meeting(), identity, now, 30);
    expect(first).toMatchObject({ revision: 1, source: { kind: "suggestion", proposalKey: meetingProposalKey(meeting()) }, meeting: { identity, proposalKey: meetingProposalKey(meeting()) } });
    adjustSchedulingSession(key, { shift: 2 });
    // The user's adjustments stay: asking again changes nothing.
    const again = ensureMeetingSession(key, meeting(), identity, now, 30);
    expect(again.revision).toBe(1);
    expect(readSchedulingSession(key)?.adjustments.shift).toBe(2);
    // An AI adjustment keeps the meeting, so asking again keeps the adjusted search too.
    replaceSchedulingSearch(key, { plan: seedComingWeek(now, 30).plan, reason: "First week of January.", source: { kind: "findTimes" } });
    expect(ensureMeetingSession(key, meeting(), identity, now, 30)).toMatchObject({ revision: 2, reason: "First week of January." });
    // A different meeting replaces the search and bumps the revision.
    const second = meeting({ title: "Planning review", searchRangeStart: "2027-01-11T05:00:00Z", searchRangeEnd: "2027-01-16T05:00:00Z" });
    const takeover = ensureMeetingSession(key, second, { ...identity, title: second.title }, now, 30);
    expect(takeover).toMatchObject({ revision: 3, source: { kind: "suggestion", proposalKey: meetingProposalKey(second) }, meeting: { proposalKey: meetingProposalKey(second) } });
    // Starting from elsewhere replaces the meeting's search.
    startSchedulingSession(key, seedComingWeek(now, 30));
    expect(ensureMeetingSession(key, meeting(), identity, now, 30).revision).toBe(5);
  });

  it("keys conversations and new messages apart", () => {
    expect(threadSessionKey("abc")).toBe("thread:abc");
    expect(draftSessionKey("abc")).toBe("draft:abc");
  });

  it("starts a session from a seed with the plan's own bounds and no choices yet", () => {
    const session = startSchedulingSession(key, seedFromMeeting(meeting(), "p1", identity, now, 30));
    expect(session).toMatchObject({
      key, revision: 1, reason: "From the suggested meeting: “early January”.", fallback: null,
      source: { kind: "suggestion", proposalKey: "p1" }, meeting: { identity, proposalKey: "p1" }, readFrom: null,
      adjustments: { bounds: { ...ANY_TIME, weekdays: [2, 4] }, shift: 0, chosenLength: null, override: null },
      coworkers: [], selection: null,
    });
    expect(session.plan.query).toEqual({ kind: "range", start: "2027-01-04T05:00:00.000Z", end: "2027-01-09T05:00:00.000Z" });
    expect(session.plan.durationMinutes).toBe(45);
    expect(readSchedulingSession(key)).toBe(session);
  });

  it("starting again replaces the search and the choices but keeps the coworkers opted in", () => {
    startSchedulingSession(key, seedFromMeeting(meeting(), "p1", identity, now, 30));
    adjustSchedulingSession(key, { shift: 2, chosenLength: 60 });
    selectInSchedulingSession(key, { selected: ["a/b"], previewing: "a/b", visibleCount: 6 });
    setSchedulingCoworkers(key, ["bo@example.com"]);

    const next = startSchedulingSession(key, seedFromChat({ rangeStart: "2027-01-11T05:00:00Z", rangeEnd: "2027-01-16T05:00:00Z", durationMinutes: null, weekdays: [], dayStart: "12:00", dayEnd: null }, "c1", now, 30));
    expect(next).toMatchObject({
      revision: 2, source: { kind: "chat", entryId: "c1" }, meeting: null, reason: "From your question in Chat.",
      adjustments: { bounds: { weekdays: [], dayStart: "12:00", dayEnd: null }, shift: 0, chosenLength: null, override: null },
      coworkers: ["bo@example.com"], selection: null,
    });
    expect(next.plan.durationIsDefault).toBe(true);
  });

  it("a replaced search keeps the meeting and source but starts the adjustments over", () => {
    startSchedulingSession(key, seedFromMeeting(meeting(), "p1", identity, now, 30));
    adjustSchedulingSession(key, { bounds: { ...ANY_TIME, ...MORNINGS } });
    selectInSchedulingSession(key, { selected: ["a/b"], previewing: null, visibleCount: 3 });
    const plan = { query: { kind: "range" as const, start: "2027-01-05T05:00:00.000Z", end: "2027-01-06T05:00:00.000Z" }, durationMinutes: 30, timeZoneAssumed: false };

    replaceSchedulingSearch(key, { plan, reason: "Only Tuesday." });
    expect(readSchedulingSession(key)).toMatchObject({
      revision: 2, plan, reason: "Only Tuesday.", source: { kind: "suggestion" }, meeting: { proposalKey: "p1" },
      adjustments: { bounds: ANY_TIME, shift: 0 }, selection: null,
    });
    replaceSchedulingSearch(key, { plan, reason: null, source: { kind: "findTimes" }, readFrom: "read-2" });
    expect(readSchedulingSession(key)).toMatchObject({ revision: 3, source: { kind: "findTimes" }, readFrom: "read-2" });
  });

  it("keeps the AI search's dates and excluded times until cleared, and reads older adjustments without them", () => {
    const excludedTimes = [{ start: "2027-01-05T18:00:00Z", end: "2027-01-05T19:00:00Z" }];
    const session = startSchedulingSession(key, seedFromTimeSearch({
      rangeStart: "2027-01-04T05:00:00Z", rangeEnd: "2027-01-11T05:00:00Z", durationMinutes: null,
      weekdays: [], dayStart: null, dayEnd: null, reason: "Early January.",
      dates: ["2027-01-05", "2027-01-07"], excludedTimes,
    }, null, now, 30));
    expect(session.adjustments.dates).toEqual(["2027-01-05", "2027-01-07"]);
    expect(session.adjustments.excludedTimes).toEqual(excludedTimes);
    expect(session.adjustments.excludedTimes).not.toBe(excludedTimes);

    adjustSchedulingSession(key, { dates: [], excludedTimes: [] });
    expect(readSchedulingSession(key)?.adjustments).toMatchObject({ dates: [], excludedTimes: [] });

    // A session written before these fields existed still adjusts.
    const stored = readSchedulingSession(key)!;
    delete stored.adjustments.dates;
    delete stored.adjustments.excludedTimes;
    adjustSchedulingSession(key, { shift: 1 });
    expect(readSchedulingSession(key)?.adjustments.shift).toBe(1);
    expect(readSchedulingSession(key)?.adjustments.dates).toBeUndefined();
  });

  it("changes nothing for a session that hasn't started", () => {
    adjustSchedulingSession(key, { shift: 1 });
    selectInSchedulingSession(key, { selected: [], previewing: null, visibleCount: 3 });
    setSchedulingCoworkers(key, ["bo@example.com"]);
    setSchedulingReadFrom(key, "x");
    replaceSchedulingSearch(key, { plan: seedComingWeek(now, 30).plan, reason: null });
    expect(readSchedulingSession(key)).toBeNull();
  });

  it("records what was read without a new revision", () => {
    startSchedulingSession(key, seedComingWeek(now, 30));
    setSchedulingReadFrom(key, "read-1");
    expect(readSchedulingSession(key)).toMatchObject({ revision: 1, readFrom: "read-1" });
  });

  it("keeps at most the limit, dropping the least recently used", () => {
    const keyAt = (index: number) => threadSessionKey(`t${index}`);
    for (let index = 0; index < MAX_SCHEDULING_SESSIONS - 1; index++) startSchedulingSession(keyAt(index), seedComingWeek(now, 30));
    expect(readSchedulingSession(keyAt(0))).not.toBeNull();
    // At the limit, every session stays.
    startSchedulingSession(keyAt(MAX_SCHEDULING_SESSIONS - 1), seedComingWeek(now, 30));
    expect(readSchedulingSession(keyAt(0))).not.toBeNull();
    // Using the oldest keeps it; the next oldest goes once the limit is passed.
    adjustSchedulingSession(keyAt(0), { shift: 1 });
    startSchedulingSession(keyAt(MAX_SCHEDULING_SESSIONS), seedComingWeek(now, 30));
    expect(readSchedulingSession(keyAt(0))).not.toBeNull();
    expect(readSchedulingSession(keyAt(1))).toBeNull();
  });

  it("is followed by the hook, and a cleared session reads as none", () => {
    const { result } = renderHook(() => useSchedulingSession(key));
    expect(result.current).toBeNull();
    act(() => { startSchedulingSession(key, seedComingWeek(now, 30)); });
    expect(result.current?.revision).toBe(1);
    act(() => adjustSchedulingSession(key, { shift: 1 }));
    expect(result.current?.adjustments.shift).toBe(1);
    act(() => clearSchedulingSession(key));
    expect(result.current).toBeNull();
    const { result: none } = renderHook(() => useSchedulingSession(null));
    expect(none.current).toBeNull();
  });
});

describe("scheduling seeds", () => {
  it("names a suggestion without usable words generically", () => {
    expect(seedFromMeeting(meeting({ rawTimeLanguage: " — " }), "p1", identity, now, 30).reason).toBe("From the suggested meeting.");
  });

  it("keeps what Find Times read and why", () => {
    const seed = seedFromTimeSearch({ rangeStart: "2027-01-04T05:00:00Z", rangeEnd: "2027-01-09T05:00:00Z", durationMinutes: 30, weekdays: [], dayStart: null, dayEnd: null, reason: "Ann asked for early January." }, "read-1", now, 30);
    expect(seed).toMatchObject({ reason: "Ann asked for early January.", source: { kind: "findTimes" }, readFrom: "read-1" });
    expect(seed.plan.query?.kind).toBe("range");
  });

  it("checks offered times directly, keeping a length only when they all share it", () => {
    const offered = (durations: (number | null)[]): OfferedTimes => ({
      sourceMessageId: "m2",
      meetingType: "dinner",
      times: durations.map((durationMinutes, index) => ({ sourceText: `Option ${index + 1}`, localStart: `2027-01-0${index + 4}T10:00`, durationMinutes, timeZone: null })),
    });
    expect(seedFromOfferedTimes(offered([45, 45]), 30)).toMatchObject({
      plan: { query: null, durationMinutes: 45, meetingType: "dinner", timeZoneAssumed: false }, reason: "Times offered in this conversation.", source: { kind: "offered", sourceMessageId: "m2" },
    });
    const untyped = offered([45]);
    delete untyped.meetingType;
    expect(seedFromOfferedTimes(untyped, 30).plan.meetingType).toBeUndefined();
    const mixed = seedFromOfferedTimes(offered([45, 60]), 30, "read-1");
    expect(mixed.plan).toMatchObject({ durationMinutes: 30, durationIsDefault: true });
    expect(mixed.plan.proposedTimes).toHaveLength(2);
    expect(mixed.readFrom).toBe("read-1");
  });

  it("searches the coming week for an invitation, as long as its event", () => {
    const seed = seedFromInvitation(90, now, 30);
    expect(seed).toMatchObject({ reason: null, source: { kind: "invitation" }, plan: { durationMinutes: 90, timeZoneAssumed: false } });
    expect(seed.plan.durationIsDefault).toBeUndefined();
    expect(Date.parse(seed.plan.query!.end) - Date.parse(seed.plan.query!.start)).toBe(SCHEDULE_LOOKAHEAD_DAYS * day);
    expect(seedFromInvitation(null, now, 30).plan).toMatchObject({ durationMinutes: 30, durationIsDefault: true });
  });

  it("falls back to the coming week with the reason it is shown", () => {
    expect(seedComingWeek(now, 30, "AI is unavailable.", "read-1")).toMatchObject({
      reason: null, fallback: "AI is unavailable.", readFrom: "read-1", source: { kind: "comingWeek" },
      plan: { durationMinutes: 30, durationIsDefault: true, query: { kind: "range", start: now.toISOString() } },
    });
  });
});

describe("offer format preference", () => {
  it("starts with Flexible Windows and remembers the last choice", () => {
    expect(readOfferFormat()).toBe("windows");
    saveOfferFormat("times");
    expect(localStorage.getItem(OFFER_FORMAT_KEY)).toBe("times");
    expect(readOfferFormat()).toBe("times");
    saveOfferFormat("windows");
    expect(readOfferFormat()).toBe("windows");
  });

  it("reads anything unexpected, or blocked storage, as Flexible Windows", () => {
    localStorage.setItem(OFFER_FORMAT_KEY, "sometimes");
    expect(readOfferFormat()).toBe("windows");
    const blocked = vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => { throw new Error("blocked"); });
    try {
      expect(readOfferFormat()).toBe("windows");
    } finally {
      blocked.mockRestore();
    }
  });

  it("lets every card follow a change made in one", () => {
    const first = renderHook(() => useOfferFormat());
    const second = renderHook(() => useOfferFormat());
    act(() => first.result.current[1]("times"));
    expect(second.result.current[0]).toBe("times");
  });
});
