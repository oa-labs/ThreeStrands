import { describe, expect, it } from "vitest";
import { snoozePresets, toLocalDateTime } from "./snoozeTimes";

function choiceAt(choices: ReturnType<typeof snoozePresets>, index: number) {
  const choice = choices[index];
  if (!choice) throw new Error(`expected snooze choice ${index}`);
  return choice.at;
}

describe("snooze time choices", () => {
  it("offers future local morning times, next Monday, and next month", () => {
    const now = new Date(2026, 9, 31, 14, 20);
    const choices = snoozePresets(now);
    expect(choices.map((choice) => choice.label)).toEqual(["Later Today", "Tomorrow", "Next Week", "Next Month"]);
    expect(choices.map((choice) => choice.shortcut)).toEqual(["l", "t", "w", "m"]);
    expect(choices.every((choice) => choice.at > now)).toBe(true);
    expect(choiceAt(choices, 1).getDate()).toBe(1);
    expect(choiceAt(choices, 1).getHours()).toBe(9);
    expect(choiceAt(choices, 2).getDay()).toBe(1);
    expect(choiceAt(choices, 2).getHours()).toBe(9);
    expect(toLocalDateTime(choiceAt(choices, 1))).toBe("2026-11-01T09:00");
    expect(toLocalDateTime(choiceAt(choices, 3))).toBe("2026-11-30T09:00");
  });
  it("never labels tomorrow as Later Today, and Monday's next week is seven days away", () => {
    const now = new Date(2026, 10, 2, 23, 45);
    const choices = snoozePresets(now);
    expect(choices.map((choice) => choice.label)).toEqual(["Tomorrow", "Next Week", "Next Month"]);
    expect(choices.map((choice) => choice.shortcut)).toEqual(["t", "w", "m"]);
    expect(choiceAt(choices, 1).getDate()).toBe(9);
    expect(toLocalDateTime(choiceAt(choices, 2))).toBe("2026-12-02T09:00");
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
