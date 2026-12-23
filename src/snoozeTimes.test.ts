import { describe, expect, it } from "vitest";
import { snoozePresets, toLocalDateTime } from "./snoozeTimes";

describe("snooze time choices", () => {
  it("offers future local morning times, next Monday, and next month", () => {
    const now = new Date(2026, 9, 31, 14, 20);
    const choices = snoozePresets(now);
    expect(choices.map((choice) => choice.label)).toEqual(["Later Today", "Tomorrow", "Next Week", "Next Month"]);
    expect(choices.map((choice) => choice.shortcut)).toEqual(["l", "t", "w", "m"]);
    expect(choices.every((choice) => choice.at > now)).toBe(true);
    expect(choices[1].at.getDate()).toBe(1);
    expect(choices[1].at.getHours()).toBe(9);
    expect(choices[2].at.getDay()).toBe(1);
    expect(choices[2].at.getHours()).toBe(9);
    expect(toLocalDateTime(choices[1].at)).toBe("2026-11-01T09:00");
    expect(toLocalDateTime(choices[3].at)).toBe("2026-11-30T09:00");
  });
  it("never labels tomorrow as Later Today, and Monday's next week is seven days away", () => {
    const now = new Date(2026, 10, 2, 23, 45);
    const choices = snoozePresets(now);
    expect(choices.map((choice) => choice.label)).toEqual(["Tomorrow", "Next Week", "Next Month"]);
    expect(choices.map((choice) => choice.shortcut)).toEqual(["t", "w", "m"]);
    expect(choices[1].at.getDate()).toBe(9);
    expect(toLocalDateTime(choices[2].at)).toBe("2026-12-02T09:00");
  });
  it("calculates Next Month on the same day at 9 AM with month-end clamping and year rollover", () => {
    const normal = snoozePresets(new Date(2026, 9, 15, 10, 0)).find((c) => c.label === "Next Month")!;
    expect(toLocalDateTime(normal.at)).toBe("2026-11-15T09:00");

    const octEnd = snoozePresets(new Date(2026, 9, 31, 10, 0)).find((c) => c.label === "Next Month")!;
    expect(toLocalDateTime(octEnd.at)).toBe("2026-11-30T09:00");

    const nonLeapJanEnd = snoozePresets(new Date(2026, 0, 31, 10, 0)).find((c) => c.label === "Next Month")!;
    expect(toLocalDateTime(nonLeapJanEnd.at)).toBe("2026-02-28T09:00");

    const leapJanEnd = snoozePresets(new Date(2028, 0, 31, 10, 0)).find((c) => c.label === "Next Month")!;
    expect(toLocalDateTime(leapJanEnd.at)).toBe("2028-02-29T09:00");

    const decRollover = snoozePresets(new Date(2026, 11, 23, 14, 0)).find((c) => c.label === "Next Month")!;
    expect(toLocalDateTime(decRollover.at)).toBe("2027-01-23T09:00");
  });
});
