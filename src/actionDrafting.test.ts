import { describe, expect, it } from "vitest";
import { formatAvailabilityText, formatConfirmationText, formatSavedConfirmationText } from "./actionDrafting";

describe("formatAvailabilityText", () => {
  it("lists all local lunch windows in conversational wording without a duration or timezone", () => {
    const text = formatAvailabilityText([
      { start: "2099-01-12T16:30:00Z", end: "2099-01-12T19:00:00Z", status: "verified", window: "local" },
      { start: "2099-01-20T17:00:00Z", end: "2099-01-20T18:15:00Z", status: "verified", window: "local" },
    ], "America/New_York");

    expect(text).toBe([
      "Here are a few days that work for me:",
      "",
      "- Monday, January 12 · anytime from 11:30am to 2pm",
      "- Tuesday, January 20 · anytime from 12pm to 1:15pm",
    ].join("\n"));
  });

  it("says anytime only for windows longer than the meeting", () => {
    const text = formatAvailabilityText([
      { start: "2099-01-20T16:30:00Z", end: "2099-01-20T19:00:00Z", status: "verified", window: "local", meetingMinutes: 60 },
      { start: "2099-01-21T17:00:00Z", end: "2099-01-21T18:00:00Z", status: "verified", window: "local", meetingMinutes: 60 },
      { start: "2099-01-22T17:00:00Z", end: "2099-01-22T18:05:00Z", status: "verified", window: "local", meetingMinutes: 60 },
    ], "America/New_York");

    expect(text.split("\n").slice(2)).toEqual([
      "- Tuesday, January 20 · anytime from 11:30am to 2pm",
      "- Wednesday, January 21 · 12pm to 1pm",
      "- Thursday, January 22 · anytime from 12pm to 1:05pm",
    ]);
    expect(formatAvailabilityText([
      { start: "2099-01-21T17:00:00Z", end: "2099-01-21T18:00:00Z", status: "verified", window: "zoned", meetingMinutes: 60 },
    ], "America/New_York")).toContain("· 12pm to 1pm EST");
  });

  it("includes the timezone when shared local time is uncertain", () => {
    expect(formatAvailabilityText([
      { start: "2099-01-12T16:30:00Z", end: "2099-01-12T19:00:00Z", status: "verified", window: "zoned" },
    ], "America/New_York")).toContain("anytime from 11:30am to 2pm EST");
  });

  it("preserves every selected instant and includes the timezone label", () => {
    const text = formatAvailabilityText([
      { start: "2026-09-22T13:00:00Z", end: "2026-09-22T13:30:00Z", status: "verified" },
      { start: "2026-09-23T14:00:00Z", end: "2026-09-23T14:45:00Z", status: "partiallyChecked" },
    ], "America/New_York");

    expect(text).toContain("Here are some times that work for me:");
    expect(text).toContain("September 22, 2026");
    expect(text).toContain("September 23, 2026");
    expect(text).toMatch(/9:00.*9:30/);
    expect(text).toMatch(/9:00\sAM–9:30\sAM EDT$/m);
    expect(text).not.toContain("America/New_York");
    expect(text.split("\n").filter((line) => line.startsWith("- "))).toHaveLength(2);
  });

  const dayCandidate = (start: string, end: string, date: string, whole: boolean, meetingType: "dinner" | null = "dinner") => ({
    start, end, status: "verified" as const, day: { date, whole, meetingType },
  });

  it("names one whole offered day without times", () => {
    expect(formatAvailabilityText([
      dayCandidate("2027-01-09T17:00:00-05:00", "2027-01-09T21:00:00-05:00", "2027-01-09", true),
    ], "America/New_York")).toBe("Saturday, January 9 works for me for dinner.");
  });

  it("lists several whole offered days as bullets", () => {
    expect(formatAvailabilityText([
      dayCandidate("2027-01-09T17:00:00-05:00", "2027-01-09T21:00:00-05:00", "2027-01-09", true),
      dayCandidate("2027-01-16T17:00:00-05:00", "2027-01-16T21:00:00-05:00", "2027-01-16", true),
    ], "America/New_York")).toBe([
      "These days work for me for dinner:",
      "",
      "- Saturday, January 9",
      "- Saturday, January 16",
    ].join("\n"));
  });

  it("adds the openings and zone for a partly free day", () => {
    const text = formatAvailabilityText([
      dayCandidate("2027-01-15T19:00:00-05:00", "2027-01-15T21:00:00-05:00", "2027-01-15", false),
    ], "America/New_York");
    expect(text).toBe("This day works for me for dinner:\n\n- Friday, January 15 · 7:00 PM–9:00 PM EST");
  });

  it("shares one bullet between several openings of a day", () => {
    const text = formatAvailabilityText([
      dayCandidate("2027-01-15T17:00:00-05:00", "2027-01-15T19:00:00-05:00", "2027-01-15", false),
      dayCandidate("2027-01-15T19:00:00-05:00", "2027-01-15T21:00:00-05:00", "2027-01-15", false),
    ], "America/New_York");
    expect(text).toBe("This day works for me for dinner:\n\n- Friday, January 15 · 5:00 PM–7:00 PM EST, 7:00 PM–9:00 PM EST");
    expect(text.split("\n").filter((line) => line.startsWith("- "))).toHaveLength(1);
  });

  it("mixes day bullets into the times list in the order given", () => {
    const text = formatAvailabilityText([
      dayCandidate("2027-01-09T17:00:00-05:00", "2027-01-09T21:00:00-05:00", "2027-01-09", true),
      { start: "2026-09-22T13:00:00Z", end: "2026-09-22T13:30:00Z", status: "verified" },
    ], "America/New_York");
    expect(text.split("\n")[0]).toBe("Here are some times that work for me:");
    expect(text.split("\n").filter((line) => line.startsWith("- "))).toEqual([
      "- Saturday, January 9",
      "- Tuesday, September 22, 2026 · 9:00 AM–9:30 AM EDT",
    ]);
  });

  it("leaves out the meal when the email names none", () => {
    expect(formatAvailabilityText([
      dayCandidate("2027-01-09T17:00:00-05:00", "2027-01-09T21:00:00-05:00", "2027-01-09", true, null),
    ], "America/New_York")).toBe("Saturday, January 9 works for me.");
    expect(formatAvailabilityText([
      dayCandidate("2027-01-09T17:00:00-05:00", "2027-01-09T21:00:00-05:00", "2027-01-09", true, null),
      dayCandidate("2027-01-16T17:00:00-05:00", "2027-01-16T21:00:00-05:00", "2027-01-16", true, null),
    ], "America/New_York")).toBe("These days work for me:\n\n- Saturday, January 9\n- Saturday, January 16");
  });

  it("reads the offered date as a calendar day in a timezone west of UTC", () => {
    // 05:00Z is still the evening of January 8 in Los Angeles; the offered
    // date is January 9 and must not slip back a day.
    const text = formatAvailabilityText([
      dayCandidate("2027-01-09T05:00:00Z", "2027-01-09T07:00:00Z", "2027-01-09", false, null),
    ], "America/Los_Angeles");
    expect(text).toContain("- Saturday, January 9 · 9:00 PM–11:00 PM PST");
    expect(text).not.toContain("January 8");
  });
});

describe("formatConfirmationText", () => {
  it("confirms one instant in the reader's timezone", () => {
    const text = formatConfirmationText({ start: "2026-10-01T19:00:00Z", end: "2026-10-01T19:30:00Z" }, "America/New_York");
    expect(text).toMatch(/^That time works for me: Thursday, October 1, 2026 · 3:00.*3:30\sPM EDT\.$/);
  });

  it("uses standard-time and offset abbreviations where they apply", () => {
    expect(formatConfirmationText({ start: "2026-12-01T18:00:00Z", end: "2026-12-01T18:30:00Z" }, "America/Los_Angeles")).toMatch(/10:00\sAM–10:30\sAM PST\.$/);
    expect(formatConfirmationText({ start: "2026-12-01T18:00:00Z", end: "2026-12-01T18:30:00Z" }, "Asia/Kolkata")).toMatch(/GMT\+5:30\.$/);
  });

  it("labels each end when a slot crosses a daylight-saving change", () => {
    const text = formatConfirmationText({ start: "2026-11-01T05:30:00Z", end: "2026-11-01T06:30:00Z" }, "America/New_York");
    expect(text).toMatch(/1:30\sAM EDT–1:30\sAM EST\.$/);
  });
});

describe("formatSavedConfirmationText", () => {
  it("confirms a timed saved event like a proposed time", () => {
    expect(formatSavedConfirmationText(
      { start: "2026-10-01T19:00:00Z", end: "2026-10-01T19:30:00Z", allDay: false },
      "America/New_York",
    )).toBe(formatConfirmationText({ start: "2026-10-01T19:00:00Z", end: "2026-10-01T19:30:00Z" }, "America/New_York"));
  });

  it("confirms an all-day saved event by date only", () => {
    expect(formatSavedConfirmationText(
      { start: "2027-01-09", end: "2027-01-10", allDay: true },
      "America/New_York",
    )).toBe("That time works for me: Saturday, January 9, 2027.");
  });

  it("confirms a time-unspecified saved event by date only", () => {
    expect(formatSavedConfirmationText(
      { start: "2027-01-09", end: "2027-01-10", allDay: false },
      "America/New_York",
    )).toBe("That time works for me: Saturday, January 9, 2027.");
  });

  it("names both dates of a saved multi-day all-day event without times", () => {
    expect(formatSavedConfirmationText(
      { start: "2027-01-09", end: "2027-01-11", allDay: true },
      "America/New_York",
    )).toBe("That time works for me: Saturday, January 9, 2027 – Sunday, January 10, 2027.");
  });
});
