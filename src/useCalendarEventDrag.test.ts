import { act, fireEvent, renderHook } from "@testing-library/react";
import type { PointerEvent as ReactPointerEvent } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { HOUR_HEIGHT } from "./calendarTime";
import { DAY_COLUMN_CLASS } from "./DayTimeGrid";
import type { ScheduleEvent } from "./domain";
import {
  EVENT_DRAG_BODY_CLASS,
  EVENT_DRAG_INVALID_BODY_CLASS,
  EVENT_DRAG_NAV_DELAY_MS,
  EVENT_DRAG_NAV_REPEAT_MS,
  EVENT_DRAG_SCROLL_STEP,
  EVENT_DRAG_THRESHOLD,
  useCalendarEventDrag,
} from "./useCalendarEventDrag";

const monday = new Date(2026, 8, 21);
const tuesday = new Date(2026, 8, 22);
const wednesday = new Date(2026, 8, 23);
const now = new Date(2026, 8, 22, 12, 0);

const meeting = (overrides: Partial<ScheduleEvent> = {}): ScheduleEvent => ({
  id: "primary:ev-1",
  accountId: "jody@example.com",
  calendarId: "primary",
  title: "Design sync",
  start: new Date(2026, 8, 22, 10, 0).toISOString(),
  end: new Date(2026, 8, 22, 12, 0).toISOString(),
  allDay: false,
  canEdit: true,
  ...overrides,
});

function press(x = 100, y = 10 * HOUR_HEIGHT, top = 10 * HOUR_HEIGHT, height = 2 * HOUR_HEIGHT, pointerId = 1) {
  const button = document.createElement("button");
  vi.spyOn(button, "getBoundingClientRect").mockReturnValue({ top, height, left: 0, right: 100, bottom: top + height } as DOMRect);
  return {
    button: 0,
    pointerId,
    clientX: x,
    clientY: y,
    currentTarget: button,
    preventDefault: vi.fn(),
  } as unknown as ReactPointerEvent<HTMLButtonElement>;
}

describe("useCalendarEventDrag", () => {
  let grid: HTMLDivElement;
  let columns: HTMLDivElement[];

  beforeEach(() => {
    grid = document.createElement("div");
    columns = [0, 1, 2].map((index) => {
      const column = document.createElement("div");
      column.className = DAY_COLUMN_CLASS;
      column.dataset.dayIndex = String(index);
      vi.spyOn(column, "getBoundingClientRect").mockReturnValue({ top: 0, left: index * 100, right: (index + 1) * 100, bottom: 24 * HOUR_HEIGHT } as DOMRect);
      grid.append(column);
      return column;
    });
    vi.spyOn(grid, "getBoundingClientRect").mockReturnValue({ top: 0, bottom: 400, left: 0, right: 300 } as DOMRect);
    document.body.append(grid);
  });

  afterEach(() => {
    grid.remove();
    Reflect.deleteProperty(document, "elementFromPoint");
    document.body.classList.remove(EVENT_DRAG_BODY_CLASS, EVENT_DRAG_INVALID_BODY_CLASS);
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  function column(index: number): Element {
    const element = columns[index];
    if (!element) throw new Error(`expected column ${index}`);
    return element;
  }

  function renderDrag(overrides: Partial<Parameters<typeof useCalendarEventDrag>[0]> = {}) {
    const onDrop = vi.fn();
    const onRejectPast = vi.fn();
    const onNavigate = vi.fn();
    const onRestoreAnchor = vi.fn();
    const hook = renderHook(
      (props: Partial<Parameters<typeof useCalendarEventDrag>[0]>) => useCalendarEventDrag({
        gridRef: { current: grid },
        days: [monday, tuesday, wednesday],
        anchor: tuesday,
        getNow: () => now,
        onDrop,
        onRejectPast,
        onNavigate,
        onRestoreAnchor,
        ...overrides,
        ...props,
      }),
      { initialProps: {} as Partial<Parameters<typeof useCalendarEventDrag>[0]> },
    );
    return { ...hook, onDrop, onRejectPast, onNavigate, onRestoreAnchor };
  }

  it("preserves grab offset, shows preview, drops onto a future slot, and suppresses trailing click", () => {
    const ev = meeting();
    const { result, onDrop } = renderDrag();
    document.elementFromPoint = vi.fn(() => column(2));

    // Grab halfway down the 2-hour block (1 hour offset).
    const pointerDown = press(150, 11 * HOUR_HEIGHT, 10 * HOUR_HEIGHT, 2 * HOUR_HEIGHT);
    act(() => result.current.startDrag(ev, pointerDown));
    expect(pointerDown.preventDefault).toHaveBeenCalled();
    expect(result.current.draggingEvent).toBeNull();

    // Drag pointer to 15:00 on Wednesday -> start should be 14:00–16:00.
    fireEvent.pointerMove(document.body, { pointerId: 1, clientX: 250, clientY: 15 * HOUR_HEIGHT });
    expect(result.current.draggingEvent).toBe(ev);
    expect(document.body).toHaveClass(EVENT_DRAG_BODY_CLASS);
    expect(document.body).not.toHaveClass(EVENT_DRAG_INVALID_BODY_CLASS);
    expect(result.current.preview).toMatchObject({
      dayIndex: 2,
      startMinutes: 14 * 60,
      endMinutes: 16 * 60,
      label: "Design sync",
      invalid: false,
    });

    fireEvent.pointerUp(document.body, { pointerId: 1, clientX: 250, clientY: 15 * HOUR_HEIGHT });
    expect(onDrop).toHaveBeenCalledExactlyOnceWith(ev, {
      start: new Date(2026, 8, 23, 14, 0),
      end: new Date(2026, 8, 23, 16, 0),
    });
    expect(result.current.draggingEvent).toBeNull();
    expect(result.current.preview).toBeNull();
    expect(result.current.clickSuppressed()).toBe(true);
    expect(document.body).not.toHaveClass(EVENT_DRAG_BODY_CLASS);
  });

  it("marks past destinations as invalid and rejects dropping on them", () => {
    const ev = meeting({ start: new Date(2026, 8, 23, 14, 0).toISOString(), end: new Date(2026, 8, 23, 15, 0).toISOString() });
    const { result, onDrop, onRejectPast } = renderDrag();
    document.elementFromPoint = vi.fn(() => column(0));

    act(() => result.current.startDrag(ev, press(250, 14 * HOUR_HEIGHT, 14 * HOUR_HEIGHT, HOUR_HEIGHT)));
    fireEvent.pointerMove(document.body, { pointerId: 1, clientX: 50, clientY: 9 * HOUR_HEIGHT });
    expect(document.body).toHaveClass(EVENT_DRAG_INVALID_BODY_CLASS);
    expect(result.current.preview).toMatchObject({
      dayIndex: 0,
      startMinutes: 9 * 60,
      detail: "Past time",
      invalid: true,
    });

    fireEvent.pointerUp(document.body, { pointerId: 1, clientX: 50, clientY: 9 * HOUR_HEIGHT });
    expect(onDrop).not.toHaveBeenCalled();
    expect(onRejectPast).toHaveBeenCalledExactlyOnceWith(ev);
    expect(document.body).not.toHaveClass(EVENT_DRAG_INVALID_BODY_CLASS);
  });

  it("treats movement below the threshold as a click and unchanged drops as no-ops", () => {
    const ev = meeting({ start: new Date(2026, 8, 23, 14, 0).toISOString(), end: new Date(2026, 8, 23, 15, 0).toISOString() });
    const { result, onDrop, onRejectPast } = renderDrag();
    document.elementFromPoint = vi.fn(() => column(2));

    act(() => result.current.startDrag(ev, press(250, 14 * HOUR_HEIGHT, 14 * HOUR_HEIGHT, HOUR_HEIGHT)));
    fireEvent.pointerMove(document.body, { pointerId: 1, clientX: 250 + EVENT_DRAG_THRESHOLD - 1, clientY: 14 * HOUR_HEIGHT });
    expect(result.current.draggingEvent).toBeNull();
    fireEvent.pointerUp(document.body, { pointerId: 1, clientX: 250 + EVENT_DRAG_THRESHOLD - 1, clientY: 14 * HOUR_HEIGHT });
    expect(result.current.clickSuppressed()).toBe(false);
    expect(onDrop).not.toHaveBeenCalled();

    // Drag far horizontally then release back on the exact original start time.
    act(() => result.current.startDrag(ev, press(250, 14 * HOUR_HEIGHT, 14 * HOUR_HEIGHT, HOUR_HEIGHT)));
    fireEvent.pointerMove(document.body, { pointerId: 1, clientX: 260, clientY: 14 * HOUR_HEIGHT });
    fireEvent.pointerUp(document.body, { pointerId: 1, clientX: 250, clientY: 14 * HOUR_HEIGHT });
    expect(onDrop).not.toHaveBeenCalled();
    expect(onRejectPast).not.toHaveBeenCalled();
  });

  it("ignores non-primary buttons, other pointers, disabled state, and non-draggable events", () => {
    const { result, onDrop } = renderDrag();
    document.elementFromPoint = vi.fn(() => column(2));

    act(() => result.current.startDrag(meeting({ canEdit: false }), press()));
    fireEvent.pointerMove(document.body, { pointerId: 1, clientX: 250, clientY: 15 * HOUR_HEIGHT });
    expect(result.current.draggingEvent).toBeNull();

    act(() => result.current.startDrag(meeting(), { ...press(), button: 2 }));
    fireEvent.pointerMove(document.body, { pointerId: 1, clientX: 250, clientY: 15 * HOUR_HEIGHT });
    expect(result.current.draggingEvent).toBeNull();

    act(() => result.current.startDrag(meeting(), press()));
    fireEvent.pointerMove(document.body, { pointerId: 2, clientX: 250, clientY: 15 * HOUR_HEIGHT });
    expect(result.current.draggingEvent).toBeNull();
    fireEvent.keyDown(document.body, { key: "Escape" });
    expect(onDrop).not.toHaveBeenCalled();
  });

  it("scrolls vertically near the top and bottom edges", () => {
    const { result } = renderDrag();
    document.elementFromPoint = vi.fn(() => column(1));
    grid.scrollTop = 100;

    act(() => result.current.startDrag(meeting(), press()));
    fireEvent.pointerMove(document.body, { pointerId: 1, clientX: 150, clientY: 390 });
    expect(grid.scrollTop).toBe(100 + EVENT_DRAG_SCROLL_STEP);
    fireEvent.pointerMove(document.body, { pointerId: 1, clientX: 150, clientY: 10 });
    expect(grid.scrollTop).toBe(100);
    fireEvent.keyDown(document.body, { key: "Escape" });
  });

  it("auto-pages near horizontal edges after dwell and restores the initial anchor on Escape", () => {
    vi.useFakeTimers();
    const { result, onNavigate, onRestoreAnchor } = renderDrag();
    document.elementFromPoint = vi.fn(() => column(2));

    act(() => result.current.startDrag(meeting(), press()));
    fireEvent.pointerMove(document.body, { pointerId: 1, clientX: 290, clientY: 200 });
    expect(onNavigate).not.toHaveBeenCalled();

    act(() => { vi.advanceTimersByTime(EVENT_DRAG_NAV_DELAY_MS); });
    expect(onNavigate).toHaveBeenCalledTimes(1);
    expect(onNavigate).toHaveBeenLastCalledWith(1);

    act(() => { vi.advanceTimersByTime(EVENT_DRAG_NAV_REPEAT_MS); });
    expect(onNavigate).toHaveBeenCalledTimes(2);

    const windowKeydown = vi.fn();
    window.addEventListener("keydown", windowKeydown);
    fireEvent.keyDown(document.body, { key: "Escape" });
    window.removeEventListener("keydown", windowKeydown);
    expect(windowKeydown).not.toHaveBeenCalled();
    expect(onRestoreAnchor).toHaveBeenCalledExactlyOnceWith(tuesday);
    expect(result.current.draggingEvent).toBeNull();
  });

  it("cleans up listeners and body classes on unmount", () => {
    const { result, unmount } = renderDrag();
    document.elementFromPoint = vi.fn(() => column(2));
    act(() => result.current.startDrag(meeting(), press()));
    fireEvent.pointerMove(document.body, { pointerId: 1, clientX: 250, clientY: 15 * HOUR_HEIGHT });
    expect(document.body).toHaveClass(EVENT_DRAG_BODY_CLASS);
    unmount();
    expect(document.body).not.toHaveClass(EVENT_DRAG_BODY_CLASS);
  });
});
