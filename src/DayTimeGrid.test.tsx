import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { useRef } from "react";
import { DayTimeGrid } from "./DayTimeGrid";
import { useTaskBlockDrag } from "./useTaskBlockDrag";
import { HOUR_HEIGHT } from "./calendarTime";
import type { ScheduleEvent } from "./domain";

const today = new Date(2026, 8, 22);
const now = new Date(2026, 8, 22, 14, 30);

function event(id: string, start: string, end: string, overrides: Partial<ScheduleEvent> = {}): ScheduleEvent {
  return { id, accountId: "jody@example.com", calendarId: "primary", title: id, start, end, allDay: false, ...overrides };
}

const standup = event("Standup", "2026-09-22T09:00:00", "2026-09-22T09:30:00");
const review = event("Review", "2026-09-22T11:00:00", "2026-09-22T12:00:00");
const tomorrow = event("Tomorrow", "2026-09-23T10:00:00", "2026-09-23T11:00:00");
const offsite = event("Offsite", "2026-09-22", "2026-09-23", { allDay: true });

function renderGrid(props: Partial<Parameters<typeof DayTimeGrid>[0]> = {}) {
  const onToggleEvent = vi.fn();
  const view = render(
    <div>
      <DayTimeGrid days={[today]} events={[standup, review, tomorrow]} now={now} selectedEvent={null} onToggleEvent={onToggleEvent} {...props} />
    </div>,
  );
  return { ...view, onToggleEvent };
}

describe("DayTimeGrid", () => {
  afterEach(() => cleanup());

  it("renders one day's timed events and the Now line", () => {
    const { container } = renderGrid();
    const columns = container.querySelectorAll<HTMLElement>(".calendar-week-column");
    expect(columns).toHaveLength(1);
    const firstColumn = columns[0];
    if (!firstColumn) throw new Error("expected a calendar column");
    expect(within(firstColumn).getAllByRole("button").map((button) => button.textContent)).toEqual([expect.stringContaining("Standup"), expect.stringContaining("Review")]);
    expect(within(firstColumn).getByRole("button", { name: /Review/ })).toHaveStyle({ top: `${11 * HOUR_HEIGHT}px`, height: `${HOUR_HEIGHT}px` });
    const nowLine = firstColumn.querySelector<HTMLElement>("[data-testid='calendar-now-indicator']");
    expect(nowLine?.style.top).toBe(`${14.5 * HOUR_HEIGHT}px`);
    expect(container.querySelector(".calendar-week-day-today")).toHaveAttribute("aria-current", "date");
    expect(container.querySelector(".calendar-week-grid")).toHaveStyle({ "--calendar-day-count": "1" });
    expect(container.querySelector(".calendar-week-all-day")).not.toBeInTheDocument();
  });

  it("keeps note actions separate from event buttons for timed, overlapping, short, and all-day events", () => {
    const action = vi.fn();
    const short = event("Brief", "2026-09-22T09:00:00", "2026-09-22T09:15:00");
    const { onToggleEvent } = renderGrid({ events: [offsite, standup, short], eventDecoration: (event) => ({
      action: <button aria-label={`Note: ${event.title}`} onClick={() => action(event.id)}>Note</button>,
    }) });
    for (const event of [offsite, standup, short]) {
      const note = screen.getByRole("button", { name: `Note: ${event.title}` });
      expect(note.closest("[data-calendar-event-trigger]")).toBeNull();
      fireEvent.click(note);
      expect(action).toHaveBeenLastCalledWith(event.id);
    }
    expect(onToggleEvent).not.toHaveBeenCalled();
    const button = screen.getByRole("button", { name: /^Brief/ });
    const control = screen.getByRole("button", { name: "Note: Brief" }).parentElement!;
    expect(control).toHaveStyle({ top: button.style.top, left: button.style.left, width: button.style.width });
    expect(button).toHaveClass("calendar-event-has-action");
  });

  it("writes a compact event's start time the way event times are written", () => {
    const sync = event("JBLC - Virtual", "2026-09-22T11:30:00", "2026-09-22T12:00:00", { location: "Room 4" });
    renderGrid({ events: [sync], shortTimes: true });
    const label = screen.getByRole("button", { name: /JBLC/ }).querySelector("strong")!.textContent!;
    expect(label).toMatch(/, 11:30\s[ap]m, Room 4$/);
    expect(label).not.toMatch(/[AP]M/);
  });

  it("leaves all-day events and working locations out of the lanes, and stacks a late starter over a long event", () => {
    const location = event("Home", "2026-09-22T08:00:00", "2026-09-22T17:00:00", { eventType: "workingLocation" });
    const long = event("Long", "2026-09-22T09:30:00", "2026-09-22T11:35:00");
    const late = event("Late", "2026-09-22T11:30:00", "2026-09-22T12:00:00");
    renderGrid({ events: [offsite, location, long, late] });
    expect(screen.getByRole("button", { name: /Long/ })).toHaveStyle({ left: "0%", width: "100%" });
    expect(screen.getByRole("button", { name: /Long/ })).toHaveAttribute("data-layer", "0");
    const stacked = screen.getByRole("button", { name: /Late/ });
    expect(stacked).toHaveAttribute("data-layer", "1");
    expect(parseFloat(stacked.style.left)).toBeCloseTo(14);
    // Later in the DOM, so it paints on top and follows in focus order.
    expect(screen.getAllByRole("button").map((button) => button.textContent?.slice(0, 4))).toEqual(["Home", "Offs", "Long", "Late"]);
  });

  it("hides the day labels on request and names the day's column instead", () => {
    const { container, rerender } = renderGrid({ showDayLabels: false });
    expect(container.querySelector(".calendar-week-days")).not.toBeInTheDocument();
    expect(screen.getByRole("group", { name: /September 22/ })).toHaveClass("calendar-week-column");
    rerender(<DayTimeGrid days={[today]} events={[]} now={now} selectedEvent={null} onToggleEvent={vi.fn()} />);
    expect(container.querySelector(".calendar-week-days")).toBeInTheDocument();
  });

  it("omits the timezone row on request and retains it by default for Calendar", () => {
    const { container, rerender } = renderGrid();
    expect(container.querySelector(".calendar-week-timezone")).toBeInTheDocument();
    rerender(<DayTimeGrid days={[today]} events={[standup]} now={now} selectedEvent={null} onToggleEvent={vi.fn()} showTimeZone={false} />);
    expect(container.querySelector(".calendar-week-timezone")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: /^Standup/ })).toBeInTheDocument();
  });

  it("shows the Now line only on today's column", () => {
    const { container } = renderGrid({ days: [new Date(2026, 8, 23)] });
    expect(container.querySelector("[data-testid='calendar-now-indicator']")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Tomorrow/ })).toBeInTheDocument();
  });

  it("adds an optional description, mark, and row key to events without changing undecorated ones", () => {
    const { container } = renderGrid({
      events: [offsite, standup, review],
      eventDecoration: (event) => event.id === "Review" ? { description: "Has notes", mark: <b>N</b>, rowKey: "meeting:review" }
        : event.id === "Offsite" ? { description: "All day away" } : null,
    });
    const decorated = screen.getByRole("button", { name: /Review/ });
    expect(decorated).toHaveAccessibleDescription("Has notes");
    expect(decorated).toHaveAttribute("data-row-key", "meeting:review");
    expect(decorated.querySelector(".calendar-event-mark")).toHaveAttribute("aria-hidden", "true");
    expect(screen.getByRole("button", { name: "Offsite" })).toHaveAccessibleDescription("All day away");
    const plain = screen.getByRole("button", { name: /Standup/ });
    expect(plain).not.toHaveAttribute("aria-describedby");
    expect(plain).not.toHaveAttribute("data-row-key");
    expect(container.querySelectorAll(".calendar-event-mark")).toHaveLength(1);
  });

  it("shows a short block's time and marks past and selected events only when asked", () => {
    const short = event("Ops", "2026-09-22T15:00:00", "2026-09-22T15:30:00");
    const { container, unmount } = renderGrid({ events: [short, review] });
    // Calendar passes none of these, so nothing changes there.
    expect(screen.getByRole("button", { name: /Ops/ })).toHaveTextContent(/^Ops$/);
    expect(container.querySelector(".calendar-outside-hours")).toBeNull();
    expect(container.querySelector("[data-past], [data-selected]")).toBeNull();
    unmount();

    const decorated = renderGrid({
      events: [short, review], shortTimes: true,
      eventDecoration: (event) => event.id === "Review" ? { past: true } : { selected: true },
    });
    expect(screen.getByRole("button", { name: /Ops/ })).toHaveTextContent(/^Ops, 3:00\s?PM$/i);
    expect(screen.getByRole("button", { name: /Review/ })).toHaveTextContent(/^Review/);
    expect(screen.getByRole("button", { name: /Review/ })).toHaveAttribute("data-past", "true");
    expect(screen.getByRole("button", { name: /Ops/ })).toHaveAttribute("data-selected", "true");
    expect(decorated.container.querySelector(".calendar-outside-hours")).toBeNull();
  });

  it("lists all-day events above the grid", () => {
    renderGrid({ events: [offsite, standup] });
    expect(within(screen.getByLabelText("All-day events")).getByRole("button", { name: "Offsite" })).toBeInTheDocument();
  });

  it("reports a clicked event with its trigger, marks the selected one, and opens context on Enter", () => {
    const onOpenEventContext = vi.fn();
    const { onToggleEvent } = renderGrid({ selectedEvent: review, onOpenEventContext });
    const standupButton = screen.getByRole("button", { name: /Standup/ });
    expect(screen.getByRole("button", { name: /Review/ })).toHaveAttribute("aria-expanded", "true");
    expect(standupButton).toHaveAttribute("aria-expanded", "false");

    fireEvent.click(standupButton);
    expect(onToggleEvent).toHaveBeenCalledExactlyOnceWith(standup, standupButton);
    fireEvent.keyDown(standupButton, { key: "Enter" });
    expect(onOpenEventContext).toHaveBeenCalledExactlyOnceWith(standup);
  });

  it("shows a drop preview with its label in the previewed column", () => {
    const { container } = renderGrid({ days: [today, new Date(2026, 8, 23)], preview: { dayIndex: 1, startMinutes: 9 * 60, endMinutes: 9 * 60 + 30, label: "Plan launch" } });
    const columns = container.querySelectorAll<HTMLElement>(".calendar-week-column");
    const firstColumn = columns[0];
    const secondColumn = columns[1];
    if (!firstColumn || !secondColumn) throw new Error("expected two calendar columns");
    expect(firstColumn.querySelector(".calendar-create-selection")).not.toBeInTheDocument();
    const preview = secondColumn.querySelector(".calendar-create-selection");
    expect(preview).toHaveStyle({ top: `${9 * HOUR_HEIGHT}px`, height: `${HOUR_HEIGHT / 2}px` });
    expect(preview).toHaveTextContent("Plan launch");
  });

  it("renders event preview detail and invalid state", () => {
    const { container } = renderGrid({
      days: [today],
      preview: { dayIndex: 0, startMinutes: 9 * 60, endMinutes: 10 * 60, label: "Standup", detail: "Past time", invalid: true },
    });
    const preview = container.querySelector(".calendar-create-selection");
    expect(preview).toHaveAttribute("data-invalid", "true");
    expect(preview).toHaveAttribute("data-event-preview", "true");
    expect(preview).toHaveTextContent("Standup");
    expect(preview).toHaveTextContent("Past time");
  });

  it("marks draggable timed events and forwards pointerdown without altering all-day events", () => {
    const onEventPointerDown = vi.fn();
    renderGrid({
      events: [offsite, standup, review],
      isEventDraggable: (item) => item.id === "Standup",
      draggingEvent: standup,
      movingEvent: review,
      onEventPointerDown,
    });
    const standupBtn = screen.getByRole("button", { name: /Standup/ });
    expect(standupBtn).toHaveAttribute("data-draggable", "true");
    expect(standupBtn).toHaveAttribute("data-dragging", "true");
    expect(standupBtn).toHaveAttribute("draggable", "false");
    fireEvent.pointerDown(standupBtn, { button: 0, pointerId: 1 });
    expect(onEventPointerDown).toHaveBeenCalledOnce();
    const firstCall = onEventPointerDown.mock.calls[0];
    if (!firstCall) throw new Error("expected a pointerdown call");
    expect(firstCall[0]).toBe(standup);

    const reviewBtn = screen.getByRole("button", { name: /Review/ });
    expect(reviewBtn).not.toHaveAttribute("data-draggable");
    expect(reviewBtn).toHaveAttribute("data-moving", "true");
    fireEvent.pointerDown(reviewBtn, { button: 0, pointerId: 1 });
    expect(onEventPointerDown).toHaveBeenCalledOnce();

    const allDayBtn = screen.getByRole("button", { name: "Offsite" });
    expect(allDayBtn).not.toHaveAttribute("data-draggable");
  });

  it("gives each column its index and the caller's attributes", () => {
    const onPointerDown = vi.fn();
    const { container } = renderGrid({ days: [today, new Date(2026, 8, 23)], columnProps: (_day, dayIndex) => ({ "aria-label": `Column ${dayIndex}`, onPointerDown }) });
    const column = screen.getByLabelText("Column 1");
    expect(column).toHaveAttribute("data-day-index", "1");
    expect(column).toHaveClass("calendar-week-column");
    fireEvent.pointerDown(column);
    expect(onPointerDown).toHaveBeenCalledOnce();
    expect(container.querySelector(".calendar-grid-status")).not.toBeInTheDocument();
  });

  it("books a dragged card through the shared drag on a one-day grid", () => {
    const onDrop = vi.fn();
    function TodayHarness() {
      const gridRef = useRef<HTMLDivElement>(null);
      const days = [today];
      const drag = useTaskBlockDrag<{ id: string; title: string }>({ gridRef, days, blockMinutes: 30, onDrop });
      const card = { id: "card", title: "Plan launch" };
      return <>
        <button type="button" onPointerDown={(event) => drag.startDrag(card, event)}>Plan launch</button>
        <DayTimeGrid days={days} events={[]} now={now} selectedEvent={null} onToggleEvent={() => {}} preview={drag.preview} scrollRef={gridRef} />
      </>;
    }
    const { container } = render(<TodayHarness />);
    const column = container.querySelector<HTMLElement>(".calendar-week-column")!;
    vi.spyOn(column, "getBoundingClientRect").mockReturnValue({ top: 0 } as DOMRect);
    document.elementFromPoint = vi.fn(() => column);
    try {
      fireEvent.pointerDown(screen.getByRole("button", { name: "Plan launch" }), { button: 0, pointerId: 1, clientX: 900, clientY: 10 });
      fireEvent.pointerMove(document.body, { pointerId: 1, clientX: 50, clientY: 15 * HOUR_HEIGHT });
      expect(column.querySelector(".calendar-create-selection")).toHaveTextContent("Plan launch");
      fireEvent.pointerUp(document.body, { pointerId: 1, clientX: 50, clientY: 15 * HOUR_HEIGHT });
      expect(onDrop).toHaveBeenCalledExactlyOnceWith({ id: "card", title: "Plan launch" }, today, 15 * 60);
      expect(column.querySelector(".calendar-create-selection")).not.toBeInTheDocument();
    } finally {
      Reflect.deleteProperty(document, "elementFromPoint");
    }
  });
});
