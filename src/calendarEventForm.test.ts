import { describe, expect, it } from "vitest";
import { toggleAllDayValues, validateAllDayRange, validateEventInvitees, validateEventTitle } from "./calendarEventForm";

describe("validateEventTitle", () => {
  it("accepts a non-empty title", () => {
    expect(validateEventTitle("Team lunch")).toBeNull();
    expect(validateEventTitle("  Team lunch  ")).toBeNull();
  });

  it("rejects an empty or whitespace-only title", () => {
    expect(validateEventTitle("")).toBe("Enter an event title.");
    expect(validateEventTitle("   \t\n  ")).toBe("Enter an event title.");
  });
});

describe("validateAllDayRange", () => {
  it("accepts a single day and returns the exclusive end date", () => {
    expect(validateAllDayRange("2026-11-12", "2026-11-12")).toEqual({ ok: true, start: "2026-11-12", end: "2026-11-13" });
  });

  it("accepts a multi-day range", () => {
    expect(validateAllDayRange("2026-11-12", "2026-11-14")).toEqual({ ok: true, start: "2026-11-12", end: "2026-11-15" });
  });

  it("rolls the exclusive end over month and year boundaries", () => {
    expect(validateAllDayRange("2026-01-31", "2026-01-31")).toEqual({ ok: true, start: "2026-01-31", end: "2026-02-01" });
    expect(validateAllDayRange("2026-12-31", "2026-12-31")).toEqual({ ok: true, start: "2026-12-31", end: "2027-01-01" });
  });

  it("reads only the date part of a datetime value", () => {
    expect(validateAllDayRange("2026-11-12T09:00", "2026-11-12T10:00")).toEqual({ ok: true, start: "2026-11-12", end: "2026-11-13" });
  });

  it("rejects a reversed range", () => {
    expect(validateAllDayRange("2026-11-14", "2026-11-12")).toEqual({ ok: false, error: "The end date must be on or after the start date." });
  });

  it("rejects invalid start or end dates", () => {
    const error = "The end date must be on or after the start date.";
    expect(validateAllDayRange("", "2026-11-12")).toEqual({ ok: false, error });
    expect(validateAllDayRange("2026-11-12", "")).toEqual({ ok: false, error });
    expect(validateAllDayRange("not-a-date", "2026-11-12")).toEqual({ ok: false, error });
    expect(validateAllDayRange("2026-02-30", "2026-11-12")).toEqual({ ok: false, error });
    expect(validateAllDayRange("2026-11-12", "2026-13-01")).toEqual({ ok: false, error });
  });
});

describe("validateEventInvitees", () => {
  it("accepts no invitees", () => {
    expect(validateEventInvitees([])).toEqual({ ok: true, attendees: [] });
  });

  it("lowercases and deduplicates valid invitees in order", () => {
    expect(validateEventInvitees(["Jane@Example.COM", "jane@example.com", "Bob@Example.com"])).toEqual({
      ok: true,
      attendees: ["jane@example.com", "bob@example.com"],
    });
  });

  it("rejects a single invalid invitee", () => {
    expect(validateEventInvitees(["not-an-email"])).toEqual({
      ok: false,
      error: "Check these invitee email addresses: not-an-email.",
    });
  });

  it("lists only the invalid invitees", () => {
    expect(validateEventInvitees(["bad", "ok@example.com", "also bad@"])).toEqual({
      ok: false,
      error: "Check these invitee email addresses: bad, also bad@.",
    });
  });
});

describe("toggleAllDayValues", () => {
  it("switching to all day keeps the dates and drops the times", () => {
    expect(toggleAllDayValues(true, "2026-11-12T09:00", "2026-11-12T10:00")).toEqual({
      startValue: "2026-11-12",
      endValue: "2026-11-12",
    });
    expect(toggleAllDayValues(true, "2026-11-12T09:00", "2026-11-14T10:00")).toEqual({
      startValue: "2026-11-12",
      endValue: "2026-11-14",
    });
  });

  it("switching to all day clamps an end date before the start date", () => {
    expect(toggleAllDayValues(true, "2026-11-14T09:00", "2026-11-12T10:00")).toEqual({
      startValue: "2026-11-14",
      endValue: "2026-11-14",
    });
  });

  it("switching back to timed gives a 9-10 slot on the start date", () => {
    expect(toggleAllDayValues(false, "2026-11-12", "2026-11-14")).toEqual({
      startValue: "2026-11-12T09:00",
      endValue: "2026-11-12T10:00",
    });
    expect(toggleAllDayValues(false, "2026-11-12T15:00", "2026-11-12T16:00")).toEqual({
      startValue: "2026-11-12T09:00",
      endValue: "2026-11-12T10:00",
    });
    expect(toggleAllDayValues(false, "2026-11-12", "2026-11-14", false)).toEqual({
      startValue: "2026-11-12T09:00",
      endValue: "2026-11-12T10:00",
    });
  });

  it("switching back with keepTimeUnspecified keeps date-only values", () => {
    expect(toggleAllDayValues(false, "2026-11-12", "2026-11-14", true)).toEqual({
      startValue: "2026-11-12",
      endValue: "2026-11-14",
    });
    expect(toggleAllDayValues(false, "2026-11-12T09:00", "2026-11-14T10:00", true)).toEqual({
      startValue: "2026-11-12",
      endValue: "2026-11-14",
    });
  });
});
