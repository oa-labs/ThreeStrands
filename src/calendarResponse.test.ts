import { describe, expect, it } from "vitest";
import { eventAttendeeRows, responseSummaryFor } from "./calendarResponse";
import type { ScheduleEvent } from "./domain";

const event = (overrides: Partial<ScheduleEvent>): ScheduleEvent => ({
  id: "meeting",
  accountId: "you@example.com",
  title: "Planning",
  start: "2026-10-01T09:00:00",
  end: "2026-10-01T10:00:00",
  allDay: false,
  ...overrides,
});

describe("responseSummaryFor", () => {
  it("counts each answer in going, not going, maybe, awaiting order", () => {
    expect(responseSummaryFor(["needsAction", "tentative", "declined", "accepted", "accepted"])).toBe("2 going, 1 not going, 1 maybe, 1 awaiting");
  });

  it("includes the owner's own answer when it is in the list", () => {
    // The guest column lists every person's status, the owner's included.
    expect(responseSummaryFor(["accepted", "accepted", "declined"])).toBe("2 going, 1 not going");
  });

  it("says All going when two or more people all accepted", () => {
    expect(responseSummaryFor(["accepted", "accepted", "accepted"])).toBe("All going");
    // One person going is a count, and someone yet to answer means not all.
    expect(responseSummaryFor(["accepted"])).toBe("1 going");
    expect(responseSummaryFor(["accepted", "accepted", undefined])).toBe("2 going");
  });

  it("does not count people who have not answered", () => {
    expect(responseSummaryFor(["accepted", undefined, null])).toBe("1 going");
    expect(responseSummaryFor([undefined, null])).toBeNull();
    expect(responseSummaryFor([])).toBeNull();
  });
});

describe("eventAttendeeRows", () => {
  it("shows the account once when it is both the organizer and a listed guest", () => {
    const rows = eventAttendeeRows(event({
      organizer: "you@example.com",
      attendees: ["YOU@example.com", "ana@example.com"],
      attendeeResponses: { "you@example.com": "declined", "ana@example.com": "accepted" },
      responseStatus: "accepted",
    }));
    expect(rows).toMatchObject([
      { email: "you@example.com", isOrganizer: true, isSelf: true, status: "accepted" },
      { email: "ana@example.com", isOrganizer: false, isSelf: false, status: "accepted" },
    ]);
  });

  it("includes a known organizer without assuming the connected account is on a shared event", () => {
    const rows = eventAttendeeRows(event({
      organizer: "ana@example.com",
      attendees: ["ben@example.com"],
    }));
    expect(rows).toMatchObject([
      { email: "ana@example.com", isOrganizer: true, isSelf: false, status: undefined },
      { email: "ben@example.com", isOrganizer: false, isSelf: false, status: undefined },
    ]);
    expect(eventAttendeeRows(event({}))).toEqual([]);
  });
});
