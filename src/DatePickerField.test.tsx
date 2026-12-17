import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { useState } from "react";
import { DatePickerField, formatCalendarDate, parseCalendarDate, parseEventDate } from "./DatePickerField";
import { Modal } from "./AppChrome";
import axe from "axe-core";

function Field({ value = "2026-01-31" }: { value?: string }) {
  const [date, setDate] = useState(value);
  return <DatePickerField label="Start date" value={date} onChange={setDate} />;
}

function todayIso() {
  const now = new Date();
  return `${now.getFullYear()}-${String(now.getMonth() + 1).padStart(2, "0")}-${String(now.getDate()).padStart(2, "0")}`;
}

const open = () => {
  fireEvent.click(screen.getByRole("button", { name: "Choose start date" }));
  return screen.getByRole("dialog", { name: "Choose start date" });
};

afterEach(() => { cleanup(); vi.restoreAllMocks(); });

describe("DatePickerField", () => {
  it("exposes labelled controls and an accessible calendar grid", async () => {
    render(<Field />);
    const picker = open();
    const result = await axe.run(picker, { runOnly: { type: "tag", values: ["wcag2a", "wcag2aa", "wcag21aa"] } });
    expect(result.violations).toEqual([]);
  });
  it("opens on the selected day, moves between months, and chooses a day without submitting", () => {
    const submit = vi.fn((event) => event.preventDefault());
    render(<form onSubmit={submit}><Field /></form>);
    const picker = open();
    expect(within(picker).getByRole("grid", { name: "January 2026" })).toBeInTheDocument();
    expect(within(picker).getByRole("button", { name: "Saturday, January 31, 2026" })).toHaveFocus();
    expect(within(picker).getByRole("gridcell", { selected: true })).toHaveTextContent("31");
    fireEvent.click(within(picker).getByRole("button", { name: "Next Month" }));
    expect(within(picker).getByRole("grid", { name: "February 2026" })).toBeInTheDocument();
    fireEvent.click(within(picker).getByRole("button", { name: "Saturday, February 28, 2026" }));
    expect(screen.getByLabelText("Start date")).toHaveValue(formatCalendarDate("2026-02-28"));
    expect(screen.getByLabelText("Start date")).toHaveFocus();
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(submit).not.toHaveBeenCalled();
    open();
    fireEvent.click(screen.getByRole("button", { name: "Previous Month" }));
    expect(screen.getByRole("grid", { name: "January 2026" })).toBeInTheDocument();
  });

  it("supports keyboard navigation across month and year boundaries and clamps month jumps", () => {
    render(<Field />);
    fireEvent.keyDown(screen.getByLabelText("Start date"), { key: "ArrowDown" });
    const grid = screen.getByRole("grid");
    const move = (key: string, day: string, shiftKey = false) => {
      fireEvent.keyDown(grid, { key, shiftKey });
      expect(screen.getByRole("button", { name: day })).toHaveFocus();
    };
    move("PageDown", "Saturday, February 28, 2026");
    move("ArrowRight", "Sunday, March 1, 2026");
    move("ArrowUp", "Sunday, February 22, 2026");
    move("End", "Saturday, February 28, 2026");
    move("Home", "Sunday, February 22, 2026");
    move("ArrowDown", "Sunday, March 1, 2026");
    move("ArrowLeft", "Saturday, February 28, 2026");
    move("PageUp", "Friday, February 28, 2025", true);
    fireEvent.click(document.activeElement!);
    expect(screen.getByLabelText("Start date")).toHaveValue(formatCalendarDate("2025-02-28"));
  });

  it("dismisses with outside clicks and focus leaving the field", () => {
    render(<><Field /><button>Elsewhere</button></>);
    open();
    fireEvent.pointerDown(screen.getByRole("button", { name: "Elsewhere" }));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    open();
    act(() => screen.getByRole("button", { name: "Elsewhere" }).focus());
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });

  it("takes Escape before the event dialog and returns focus to the date", () => {
    const close = vi.fn();
    render(<Modal title="New Event" onClose={close}><Field /></Modal>);
    open();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("dialog", { name: "Choose start date" })).not.toBeInTheDocument();
    expect(close).not.toHaveBeenCalled();
    expect(screen.getByLabelText("Start date")).toHaveFocus();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(close).toHaveBeenCalledOnce();
  });

  it("allows typed dates and rejects impossible dates without rolling into the next month", () => {
    render(<Field />);
    const input = screen.getByLabelText("Start date");
    fireEvent.change(input, { target: { value: "2024-02-29" } });
    expect(input).toBeValid();
    fireEvent.change(input, { target: { value: "2026-02-29" } });
    expect(input).toBeInvalid();
    fireEvent.change(input, { target: { value: "2026-04-31" } });
    expect(input).toBeInvalid();
    fireEvent.change(input, { target: { value: "2026-12-31" } });
    expect(input).toBeValid();
    open();
    fireEvent.click(screen.getByRole("button", { name: "Today" }));
    expect(input).toHaveValue(formatCalendarDate(todayIso()));
  });

  it("shows a formatted date with a formatted placeholder and no ISO pattern", () => {
    render(<Field />);
    const input = screen.getByLabelText("Start date");
    expect(input).toHaveValue(formatCalendarDate("2026-01-31"));
    expect(input).toHaveAttribute("placeholder", formatCalendarDate(todayIso()));
    expect(input.getAttribute("pattern")).toBeNull();
  });

  it("commits a typed month-name date and normalizes it on blur", () => {
    render(<Field />);
    const input = screen.getByLabelText("Start date");
    fireEvent.change(input, { target: { value: "Dec 23" } });
    expect(input).toHaveValue("Dec 23");
    fireEvent.blur(input);
    expect(input).toHaveValue(formatCalendarDate("2026-12-23"));
    expect(input).toBeValid();
  });

  it("keeps the field's year for a date typed without one, even after typing cleared the value", () => {
    render(<Field value="2028-06-10" />);
    const input = screen.getByLabelText("Start date");
    // Typing over the selected date passes through text that is not yet a date.
    fireEvent.change(input, { target: { value: "M" } });
    fireEvent.change(input, { target: { value: "Mar 3" } });
    fireEvent.blur(input);
    expect(input).toHaveValue(formatCalendarDate("2028-03-03"));
  });

  it("keeps unparsable text on blur and sets the custom validity message", () => {
    render(<Field />);
    const input = screen.getByLabelText("Start date");
    fireEvent.change(input, { target: { value: "garbage" } });
    expect(input).toHaveValue("garbage");
    expect(input).toBeInvalid();
    expect((input as HTMLInputElement).validationMessage).toBe(`Enter a date such as ${formatCalendarDate(todayIso())}.`);
    fireEvent.blur(input);
    expect(input).toHaveValue("garbage");
    expect(input).toBeInvalid();
  });

  it("opens the popup on the typed date and clears the draft on a calendar pick", () => {
    render(<Field />);
    const input = screen.getByLabelText("Start date");
    fireEvent.change(input, { target: { value: "Dec 23" } });
    const picker = open();
    expect(within(picker).getByRole("grid", { name: "December 2026" })).toBeInTheDocument();
    fireEvent.click(within(picker).getByRole("button", { name: "Friday, December 25, 2026" }));
    expect(input).toHaveValue(formatCalendarDate("2026-12-25"));
  });
});

describe("parseCalendarDate", () => {
  it.each(["", "0000-01-01", "2026-2-01", "2026-02-30", "2026-13-01", "2026-00-01", "2026-01-00", "not a date"])("rejects %s", (value) => {
    expect(parseCalendarDate(value)).toBeNull();
  });
  it("keeps dates local through DST and year changes", () => {
    for (const value of ["2024-02-29", "2026-03-08", "2026-11-01", "2026-12-31", "2027-01-01"]) {
      const date = parseCalendarDate(value)!;
      expect([date.getFullYear(), date.getMonth() + 1, date.getDate()]).toEqual(value.split("-").map(Number));
    }
  });
});

describe("formatCalendarDate", () => {
  it("formats a valid ISO day with the short month, day, and year", () => {
    const expected = new Intl.DateTimeFormat(undefined, { month: "short", day: "numeric", year: "numeric" })
      .format(new Date(2026, 11, 22, 12));
    expect(formatCalendarDate("2026-12-22")).toBe(expected);
    expect(parseEventDate(formatCalendarDate("2026-12-22"), 1999)).toBe("2026-12-22");
  });
  it.each(["", "2026-02-30", "2026-2-01", "0000-01-01", "not a date"])("returns %s unchanged", (value) => {
    expect(formatCalendarDate(value)).toBe(value);
  });
});

/** A numeric date in this locale's day/month/year order, joined by `separator`. */
function localeNumeric(month: string, day: string, year: string | undefined, separator: string) {
  const byField: Record<string, string> = { month, day, ...(year === undefined ? {} : { year }) };
  const fields: string[] = [];
  for (const part of new Intl.DateTimeFormat(undefined).formatToParts(new Date(2026, 11, 22))) {
    if ((part.type === "day" || part.type === "month" || part.type === "year") && !fields.includes(part.type)) {
      fields.push(part.type);
    }
  }
  return fields.filter((field) => field in byField).map((field) => byField[field]).join(separator);
}

describe("parseEventDate", () => {
  it.each([
    ["2026-12-22", 1999, "2026-12-22"],
    ["2024-02-29", 1999, "2024-02-29"],
    ["Dec 22, 2026", 1999, "2026-12-22"],
    ["December 22 2026", 1999, "2026-12-22"],
    ["22 Dec 2026", 1999, "2026-12-22"],
    ["22 December 2026", 1999, "2026-12-22"],
    ["dEcEmBeR 22, 2026", 1999, "2026-12-22"],
    ["Sept 5, 2026", 1999, "2026-09-05"],
    ["Tue, Dec 22, 2026", 1999, "2026-12-22"],
    ["Tuesday, December 22, 2026", 1999, "2026-12-22"],
    ["Dec 22", 2031, "2031-12-22"],
    ["Dec 22, 26", 2031, "2026-12-22"],
    ["Feb 29, 2024", 1999, "2024-02-29"],
  ])("parses %s with reference year %s", (text: string, referenceYear: number, expected: string) => {
    expect(parseEventDate(text, referenceYear)).toBe(expected);
  });

  it.each(["/", ".", "-"])("parses a numeric date joined by %s in locale order", (separator) => {
    expect(parseEventDate(localeNumeric("12", "22", "2026", separator), 1999)).toBe("2026-12-22");
  });

  it("parses a numeric date without a year using the reference year", () => {
    expect(parseEventDate(localeNumeric("12", "22", undefined, "/"), 2031)).toBe("2031-12-22");
  });

  it("parses a 2-digit numeric year as 20YY", () => {
    expect(parseEventDate(localeNumeric("12", "22", "26", "/"), 2031)).toBe("2026-12-22");
  });

  it.each([
    "",
    "   ",
    "garbage",
    "Feb 30, 2026",
    "Feb 29, 2026",
    "Dec 0, 2026",
    "Dec 32, 2026",
    "2026-02-30",
    "2026-13-01",
    "De 22, 2026",
    "Dec 22, 2026 extra",
    "12/22/2026/extra",
    "2026/12/22",
    "x".repeat(5000),
    `Dec 22, 2026 ${"x".repeat(200)}`,
  ])("rejects %s", (text) => {
    expect(parseEventDate(text, 2026)).toBeNull();
  });

  it("rejects month 13 and month 0 in locale numeric order", () => {
    expect(parseEventDate(localeNumeric("13", "22", "2026", "/"), 2026)).toBeNull();
    expect(parseEventDate(localeNumeric("0", "22", "2026", "/"), 2026)).toBeNull();
  });

  it("rejects a missing year when the reference year is not a year, and never throws on non-strings", () => {
    expect(parseEventDate("Dec 22", Number.NaN)).toBeNull();
    expect(parseEventDate(null as unknown as string, 2026)).toBeNull();
  });
});
