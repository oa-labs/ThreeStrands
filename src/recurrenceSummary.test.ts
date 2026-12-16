import { describe, expect, it } from "vitest";
import { recurrenceSummary } from "./recurrenceSummary";

const NY = "America/New_York";
// Monday Dec 21, 2026, 10:00 in New York.
const start = new Date("2026-12-21T15:00:00Z");
const summary = (...lines: string[]) => recurrenceSummary(lines, start, NY);

describe("recurrenceSummary", () => {
  it("describes daily rules with an interval", () => {
    expect(summary("RRULE:FREQ=DAILY")).toBe("Repeats daily");
    expect(summary("RRULE:FREQ=DAILY;INTERVAL=3")).toBe("Repeats every 3 days");
  });

  it("describes weekly rules by their days, in week order", () => {
    expect(summary("RRULE:FREQ=WEEKLY;BYDAY=WE,MO")).toBe("Repeats weekly on Monday and Wednesday");
    expect(summary("RRULE:FREQ=WEEKLY;BYDAY=MO,WE,FR")).toBe("Repeats weekly on Monday, Wednesday, and Friday");
    expect(summary("RRULE:FREQ=WEEKLY;INTERVAL=2;BYDAY=FR")).toBe("Repeats every 2 weeks on Friday");
    expect(summary("RRULE:FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR")).toBe("Repeats weekly on weekdays");
  });

  it("takes a weekly rule's day from the start in the event's zone", () => {
    expect(summary("RRULE:FREQ=WEEKLY")).toBe("Repeats weekly on Monday");
    // 01:00 UTC Tuesday is still Monday evening in New York.
    expect(recurrenceSummary(["RRULE:FREQ=WEEKLY"], new Date("2026-12-22T01:00:00Z"), NY)).toBe("Repeats weekly on Monday");
  });

  it("describes monthly rules by ordinal weekday or day of month", () => {
    expect(summary("RRULE:FREQ=MONTHLY;BYDAY=3MO")).toBe("Repeats monthly on the third Monday");
    expect(summary("RRULE:FREQ=MONTHLY;BYDAY=+1TU")).toBe("Repeats monthly on the first Tuesday");
    expect(summary("RRULE:FREQ=MONTHLY;BYDAY=-1FR")).toBe("Repeats monthly on the last Friday");
    expect(summary("RRULE:FREQ=MONTHLY;BYMONTHDAY=15")).toBe("Repeats monthly on day 15");
    expect(summary("RRULE:FREQ=MONTHLY;BYMONTHDAY=-1")).toBe("Repeats monthly on the last day");
    expect(summary("RRULE:FREQ=MONTHLY;INTERVAL=2")).toBe("Repeats every 2 months on day 21");
  });

  it("describes yearly rules by date", () => {
    expect(summary("RRULE:FREQ=YEARLY")).toBe("Repeats annually on Dec 21");
    expect(summary("RRULE:FREQ=YEARLY;BYMONTH=3;BYMONTHDAY=4")).toBe("Repeats annually on Mar 4");
  });

  it("adds a count or an end date", () => {
    expect(summary("RRULE:FREQ=MONTHLY;BYDAY=3MO;COUNT=10")).toBe("Repeats monthly on the third Monday, 10 times");
    expect(summary("RRULE:FREQ=DAILY;COUNT=1")).toBe("Repeats daily, once");
    expect(summary("RRULE:FREQ=DAILY;UNTIL=20270105")).toBe("Repeats daily until Jan 5, 2027");
    // 04:59 UTC on Jan 6 is still Jan 5 in New York.
    expect(summary("RRULE:FREQ=DAILY;UNTIL=20270106T045959Z")).toBe("Repeats daily until Jan 5, 2027");
    expect(summary("RRULE:FREQ=DAILY;UNTIL=20270105T235959")).toBe("Repeats daily until Jan 5, 2027");
  });

  it("ignores exception and extra dates and accepts lowercase and WKST", () => {
    expect(summary("EXDATE;TZID=America/New_York:20270118T100000", "rrule:freq=weekly;wkst=su;byday=mo", "RDATE:20270120")).toBe("Repeats weekly on Monday");
  });

  it("returns null for rules it cannot describe exactly", () => {
    for (const lines of [
      [],
      ["EXDATE:20270118"],
      ["RRULE:FREQ=WEEKLY", "RRULE:FREQ=DAILY"],
      ["RRULE:FREQ=DAILY", "EXRULE:FREQ=WEEKLY"],
      ["RRULE:FREQ=HOURLY"],
      ["RRULE:FREQ=MONTHLY;BYSETPOS=-1;BYDAY=MO,TU,WE,TH,FR"],
      ["RRULE:FREQ=MONTHLY;BYDAY=MO"],
      ["RRULE:FREQ=MONTHLY;BYDAY=-2MO"],
      ["RRULE:FREQ=MONTHLY;BYMONTHDAY=1,15"],
      ["RRULE:FREQ=MONTHLY;BYDAY=1MO;BYMONTHDAY=1"],
      ["RRULE:FREQ=WEEKLY;BYDAY=1MO"],
      ["RRULE:FREQ=DAILY;BYDAY=MO"],
      ["RRULE:FREQ=YEARLY;BYDAY=1MO"],
      ["RRULE:FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=30"],
      ["RRULE:FREQ=DAILY;COUNT=5;UNTIL=20270105"],
    ]) {
      expect(recurrenceSummary(lines, start, NY), lines.join(" | ")).toBeNull();
    }
  });

  it("returns null for malformed input without throwing", () => {
    for (const line of [
      "RRULE:",
      "RRULE:FREQ",
      "RRULE:FREQ=",
      "RRULE:=DAILY",
      "RRULE:FREQ=DAILY;FREQ=WEEKLY",
      "RRULE:FREQ=DAILY;INTERVAL=0",
      "RRULE:FREQ=DAILY;INTERVAL=-1",
      "RRULE:FREQ=DAILY;INTERVAL=1000",
      "RRULE:FREQ=DAILY;COUNT=abc",
      "RRULE:FREQ=DAILY;UNTIL=2027-01-05",
      "RRULE:FREQ=DAILY;UNTIL=20270230",
      "RRULE:FREQ=DAILY;UNTIL=20270105T250000Z",
      "RRULE:FREQ=WEEKLY;BYDAY=MO,MO",
      "RRULE:FREQ=WEEKLY;BYDAY=XX",
      "RRULE:FREQ=MONTHLY;BYMONTHDAY=32",
      "RRULE:FREQ=YEARLY;BYMONTH=13",
    ]) {
      expect(summary(line), line).toBeNull();
    }
    expect(recurrenceSummary(["RRULE:FREQ=DAILY"], new Date(Number.NaN), NY)).toBeNull();
    expect(recurrenceSummary(["RRULE:FREQ=WEEKLY"], start, "Not/A_Zone")).toBeNull();
  });
});
