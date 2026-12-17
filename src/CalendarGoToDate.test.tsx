import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useRef } from "react";
import { CalendarGoToDate } from "./CalendarGoToDate";
import { clearScheduleCache } from "./calendarScheduleCache";
import { mailClient } from "./data/client";
import type { ScheduleEvent } from "./domain";
import { formatCalendarDate, parseGoToDate } from "./DatePickerField";
import axe from "axe-core";

const long = new Intl.DateTimeFormat(undefined, { weekday: "long", month: "long", day: "numeric", year: "numeric" });
const dayName = (date: string) => long.format(new Date(`${date}T12:00:00`));

function Popover({ anchor = new Date(2026, 8, 22), onSelect, onClose }: {
  anchor?: Date;
  onSelect?(date: Date): void;
  onClose?(): void;
}) {
  const trigger = useRef<HTMLButtonElement>(null);
  return <>
    <button ref={trigger} type="button">September 2026</button>
    <CalendarGoToDate anchor={anchor} triggerRef={trigger} onSelect={onSelect ?? (() => {})} onClose={onClose ?? (() => {})} />
  </>;
}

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

const today = new Date(2026, 11, 17);

afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.useRealTimers(); });

describe("parseGoToDate", () => {
  it("rolls a year-less date more than 60 days past forward to next year", () => {
    expect(parseGoToDate("feb 12", today)).toBe("2027-02-12");
    expect(parseGoToDate("oct 17", today)).toBe("2027-10-17");
    expect(parseGoToDate("12 Feb", today)).toBe("2027-02-12");
  });

  it("keeps a year-less date within the 60-day lookback in this year", () => {
    expect(parseGoToDate("dec 3", today)).toBe("2026-12-03");
    expect(parseGoToDate("oct 18", today)).toBe("2026-10-18");
    expect(parseGoToDate("dec 17", today)).toBe("2026-12-17");
  });

  it("honours a typed year, ISO dates, and two-digit years without rolling", () => {
    expect(parseGoToDate("Mar 4 2027", today)).toBe("2027-03-04");
    expect(parseGoToDate("12 Feb 2020", today)).toBe("2020-02-12");
    expect(parseGoToDate("2027-03-04", today)).toBe("2027-03-04");
    expect(parseGoToDate("Dec 22, 26", today)).toBe("2026-12-22");
    expect(parseGoToDate("Tuesday, Feb 12", today)).toBe("2027-02-12");
  });

  it("parses numeric dates in locale order, with and without a year", () => {
    expect(parseGoToDate(localeNumeric("2", "12", undefined, "/"), today)).toBe("2027-02-12");
    expect(parseGoToDate(localeNumeric("2", "12", "2028", "/"), today)).toBe("2028-02-12");
  });

  it("falls back to the following year for Feb 29, once", () => {
    expect(parseGoToDate("Feb 29", new Date(2027, 5, 1))).toBe("2028-02-29");
    expect(parseGoToDate("Feb 29", today)).toBeNull();
  });

  it.each(["", "   ", "garbage", "Feb 30", "2026-02-29", "x".repeat(5000)])("rejects %s", (text) => {
    expect(parseGoToDate(text, today)).toBeNull();
  });

  it("never throws on odd inputs", () => {
    expect(parseGoToDate(null as unknown as string, today)).toBeNull();
    expect(parseGoToDate(undefined as unknown as string, today)).toBeNull();
    expect(parseGoToDate("garbage", new Date(Number.NaN))).toBeNull();
    expect(parseGoToDate("2027-03-04", new Date(Number.NaN))).toBe("2027-03-04");
  });
});

const local = (month: number, day: number, hour = 12, minute = 0) => new Date(2026, month, day, hour, minute).toISOString();
const scheduleEvent = (id: string, start: string, end: string, overrides: Partial<ScheduleEvent> = {}): ScheduleEvent =>
  ({ id, accountId: "a@example.com", title: id, start, end, allDay: false, ...overrides });

describe("CalendarGoToDate", () => {
  beforeEach(() => {
    vi.setSystemTime(new Date(2026, 11, 17, 12, 0));
    clearScheduleCache();
    vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] });
  });

  it("exposes an accessible dialog with the anchor month selected", async () => {
    render(<Popover />);
    const dialog = screen.getByRole("dialog", { name: "Go to Date" });
    const result = await axe.run(dialog, { runOnly: { type: "tag", values: ["wcag2a", "wcag2aa", "wcag21aa"] } });
    expect(result.violations).toEqual([]);
    expect(within(dialog).getByRole("grid", { name: "September 2026" })).toBeInTheDocument();
    expect(within(dialog).getByRole("gridcell", { selected: true })).toHaveTextContent("22");
  });

  it("starts focus in the date field with a readable example as its placeholder", () => {
    render(<Popover />);
    const field = screen.getByLabelText("Date");
    expect(field).toHaveFocus();
    expect(field).toHaveAttribute("placeholder", formatCalendarDate("2026-12-17"));
  });

  it("navigates only on Enter, to the parsed date, and returns focus to the trigger", () => {
    const onSelect = vi.fn(), onClose = vi.fn();
    render(<Popover onSelect={onSelect} onClose={onClose} />);
    const field = screen.getByLabelText("Date");
    fireEvent.change(field, { target: { value: "feb 12" } });
    expect(onSelect).not.toHaveBeenCalled();
    fireEvent.keyDown(field, { key: "Enter" });
    expect(onSelect).toHaveBeenCalledOnce();
    expect(onSelect).toHaveBeenCalledWith(new Date(2027, 1, 12));
    expect(onClose).toHaveBeenCalledOnce();
    expect(screen.getByRole("button", { name: "September 2026" })).toHaveFocus();
  });

  it("keeps the popover open and marks the field invalid on an unparsable Enter", () => {
    const onSelect = vi.fn(), onClose = vi.fn();
    render(<Popover onSelect={onSelect} onClose={onClose} />);
    const field = screen.getByLabelText("Date");
    const report = vi.spyOn(field as HTMLInputElement, "reportValidity");
    fireEvent.change(field, { target: { value: "garbage" } });
    fireEvent.keyDown(field, { key: "Enter" });
    expect(screen.getByRole("dialog", { name: "Go to Date" })).toBeInTheDocument();
    expect(onSelect).not.toHaveBeenCalled();
    expect(onClose).not.toHaveBeenCalled();
    expect(field).toHaveValue("garbage");
    expect(field).toBeInvalid();
    expect((field as HTMLInputElement).validationMessage).toBe(`Enter a date such as ${formatCalendarDate("2026-12-17")}.`);
    // The message is shown, not only stored.
    expect(report).toHaveBeenCalled();
  });

  it("moves focus into the grid on ArrowDown and chooses a day from the grid", () => {
    const onSelect = vi.fn(), onClose = vi.fn();
    render(<Popover onSelect={onSelect} onClose={onClose} />);
    fireEvent.keyDown(screen.getByLabelText("Date"), { key: "ArrowDown" });
    const day = screen.getByRole("button", { name: dayName("2026-09-22") });
    expect(day).toHaveFocus();
    fireEvent.click(screen.getByRole("button", { name: dayName("2026-09-25") }));
    expect(onSelect).toHaveBeenCalledOnce();
    expect(onSelect).toHaveBeenCalledWith(new Date(2026, 8, 25));
    expect(onClose).toHaveBeenCalledOnce();
    expect(screen.getByRole("button", { name: "September 2026" })).toHaveFocus();
  });

  it("pages months with the heading arrows without selecting", () => {
    const onSelect = vi.fn();
    render(<Popover onSelect={onSelect} />);
    fireEvent.click(screen.getByRole("button", { name: "Next Month" }));
    expect(screen.getByRole("grid", { name: "October 2026" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Previous Month" }));
    fireEvent.click(screen.getByRole("button", { name: "Previous Month" }));
    expect(screen.getByRole("grid", { name: "August 2026" })).toBeInTheDocument();
    expect(onSelect).not.toHaveBeenCalled();
  });

  it("closes on Escape and returns focus to the trigger", () => {
    const onClose = vi.fn();
    render(<Popover onClose={onClose} />);
    fireEvent.keyDown(window, { key: "Escape" });
    expect(onClose).toHaveBeenCalledOnce();
    expect(screen.getByRole("button", { name: "September 2026" })).toHaveFocus();
  });

  it("closes on a pointerdown outside and when focus leaves", () => {
    const onClose = vi.fn();
    render(<><Popover onClose={onClose} /><button type="button">Elsewhere</button></>);
    fireEvent.pointerDown(screen.getByRole("button", { name: "Elsewhere" }));
    expect(onClose).toHaveBeenCalledOnce();
    act(() => screen.getByRole("button", { name: "Elsewhere" }).focus());
    expect(onClose).toHaveBeenCalledTimes(2);
  });

  it("stays open when focus goes nowhere, as a click on a month arrow does in WebKit", () => {
    const onClose = vi.fn();
    render(<Popover onClose={onClose} />);
    fireEvent.blur(screen.getByLabelText("Date"), { relatedTarget: null });
    expect(onClose).not.toHaveBeenCalled();
  });

  it("names days with counted events as has events, and others not", async () => {
    vi.mocked(mailClient.listScheduleEvents).mockResolvedValue({ events: [
      scheduleEvent("declined", local(8, 23, 9), local(8, 23, 10), { responseStatus: "declined" }),
      scheduleEvent("home", "2026-09-24", "2026-09-25", { allDay: true, eventType: "workingLocation" }),
      scheduleEvent("timed", local(8, 25, 9), local(8, 25, 10)),
      scheduleEvent("all-day", "2026-09-26", "2026-09-27", { allDay: true }),
      scheduleEvent("trip", "2026-09-27", "2026-09-30", { allDay: true }),
      scheduleEvent("overnight", local(8, 29, 23), local(8, 30, 1)),
    ], errors: [] });
    render(<Popover />);
    for (const date of ["2026-09-25", "2026-09-26", "2026-09-27", "2026-09-28", "2026-09-29", "2026-09-30"]) {
      expect(await screen.findByRole("button", { name: `${dayName(date)}, has events` })).toBeInTheDocument();
    }
    for (const date of ["2026-09-23", "2026-09-24"]) {
      expect(screen.queryByRole("button", { name: `${dayName(date)}, has events` })).not.toBeInTheDocument();
      expect(screen.getByRole("button", { name: dayName(date) })).toBeInTheDocument();
    }
  });

  it("loads dots for a paged month without flashing the previous month's", async () => {
    let finishOctober: (result: { events: ScheduleEvent[]; errors: [] }) => void = () => {};
    const october = new Promise<{ events: ScheduleEvent[]; errors: [] }>((resolve) => { finishOctober = resolve; });
    let calls = 0;
    vi.mocked(mailClient.listScheduleEvents).mockImplementation(() => {
      calls += 1;
      return calls === 1
        ? Promise.resolve({ events: [scheduleEvent("september", local(8, 25, 9), local(8, 25, 10))], errors: [] })
        : october;
    });
    render(<Popover />);
    expect(await screen.findByRole("button", { name: `${dayName("2026-09-25")}, has events` })).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Next Month" }));
    expect(screen.getByRole("grid", { name: "October 2026" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /has events/ })).not.toBeInTheDocument();

    await act(async () => { finishOctober({ events: [scheduleEvent("october", local(9, 10, 9), local(9, 10, 10))], errors: [] }); });
    expect(await screen.findByRole("button", { name: `${dayName("2026-10-10")}, has events` })).toBeInTheDocument();
  });

  it("leaves the grid usable with no marks when the schedule fails to load", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    vi.mocked(mailClient.listScheduleEvents).mockRejectedValue(new Error("offline"));
    const onSelect = vi.fn();
    render(<Popover onSelect={onSelect} />);
    await waitFor(() => expect(mailClient.listScheduleEvents).toHaveBeenCalled());
    expect(screen.queryByRole("button", { name: /has events/ })).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: dayName("2026-09-25") }));
    expect(onSelect).toHaveBeenCalledWith(new Date(2026, 8, 25));
    expect(screen.queryByRole("button", { name: /has events/ })).not.toBeInTheDocument();
  });
});
