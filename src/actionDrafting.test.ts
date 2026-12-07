import { describe, expect, it } from "vitest";
import { formatAvailabilityText, formatConfirmationText } from "./actionDrafting";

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
