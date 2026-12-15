import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { escapeMarkdownText } from "./noteEntities";
import type { MeetingNoteDateFormat } from "./meetingNoteDateFormat";
import { formatMeetingNoteDate, insertMeetingLine, meetingLine, meetingNoteTitle, type MeetingEntry } from "./noteMeetings";

const fixtures = JSON.parse(readFileSync("fixtures/note-meetings.json", "utf8")) as {
  insert: { name: string; body: string; line?: string; expected: string | null }[];
  titles: { name: string; date: string; format: MeetingNoteDateFormat; expected: string }[];
  lines: { name: string; entry: MeetingEntry; title: string | null; expected: string | null }[];
  escapes: [string, string][];
};
const lineOrNull = (entry: MeetingEntry, title: string | null) => { try { return meetingLine(entry, title); } catch { return null; } };

describe("meeting lines, shared with native", () => {
  it.each(fixtures.insert)("places the line: $name", ({ body, line = "- NEW", expected }) => expect(insertMeetingLine(body, line)).toBe(expected));
  it.each(fixtures.titles)("titles $name on $date ($format) as $expected", ({ name, date, format, expected }) => expect(meetingNoteTitle(name, date, format)).toBe(expected));
  it.each(fixtures.lines)("writes the line: $name", ({ entry, title, expected }) => expect(lineOrNull(entry, title)).toBe(expected));
  it.each(fixtures.escapes)("escapes %j as %j", (text, escaped) => expect(escapeMarkdownText(text)).toBe(escaped));
});

describe("meeting note dates", () => {
  it.each([
    ["2026-01-01", "January 1st, 2026"],
    ["2026-01-02", "January 2nd, 2026"],
    ["2026-01-03", "January 3rd, 2026"],
    ["2026-01-04", "January 4th, 2026"],
    ["2026-01-11", "January 11th, 2026"],
    ["2026-01-12", "January 12th, 2026"],
    ["2026-01-13", "January 13th, 2026"],
    ["2026-01-21", "January 21st, 2026"],
    ["2026-01-22", "January 22nd, 2026"],
    ["2026-01-23", "January 23rd, 2026"],
    ["2026-01-31", "January 31st, 2026"],
    ["2024-02-29", "February 29th, 2024"],
  ])("spells %s in long as %s", (date, expected) => expect(formatMeetingNoteDate(date, "long")).toBe(expected));

  it.each([
    ["2026-12-15", "medium", "Dec 15, 2026"],
    ["2026-01-05", "medium", "Jan 5, 2026"],
    ["2026-12-15", "iso", "2026-12-15"],
    ["2026-12-15", "us", "12/15/2026"],
    ["2026-01-05", "us", "1/5/2026"],
  ] as const)("spells %s in %s as %s", (date, format, expected) => expect(formatMeetingNoteDate(date, format)).toBe(expected));

  it.each(["2026-13-01", "2026-02-30", "2023-02-29", "2026-00-10", "2026-01-00", "15-12-2026", "2026-1-5", ""])("refuses the invalid date %j", (date) => {
    expect(() => formatMeetingNoteDate(date, "long")).toThrow("Invalid date");
    expect(() => meetingNoteTitle("Weekly sync", date, "long")).toThrow("Invalid date");
  });

  it("cuts the name at the title limit and keeps the whole date suffix", () => {
    const title = meetingNoteTitle("a".repeat(300), "2026-12-15", "long");
    expect([...title].length).toBe(200);
    expect(title.endsWith(" - December 15th, 2026")).toBe(true);
  });

  it("trims the cut where it lands on a space", () => {
    const name = `${"a".repeat(177)} b${"c".repeat(50)}`;
    expect(meetingNoteTitle(name, "2026-12-15", "long")).toBe(`${"a".repeat(177)} - December 15th, 2026`);
  });
});
