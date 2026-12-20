import { useCallback, useEffect, useLayoutEffect, useRef, useState, type PointerEvent as ReactPointerEvent, type RefObject } from "react";
import { canDragCalendarEvent, computeDroppedEventRange, eventDurationMs, isFutureEventStart, isUnchangedEventStart } from "./calendarEventMove";
import { formatEventTime, HOUR_HEIGHT } from "./calendarTime";
import { DAY_COLUMN_CLASS, SLOT_MINUTES, type DayGridPreview } from "./DayTimeGrid";
import type { ScheduleEvent } from "./domain";

/** How far, in pixels, an event moves before it counts as dragged rather than clicked. */
export const EVENT_DRAG_THRESHOLD = 4;
/** Distance from the grid's top or bottom edge, in pixels, that scrolls it during a drag. */
export const EVENT_DRAG_SCROLL_EDGE = 40;
export const EVENT_DRAG_SCROLL_STEP = 16;
/** Distance from the grid's left or right edge, in pixels, that pages to the adjacent range during a drag. */
export const EVENT_DRAG_NAV_EDGE = 36;
export const EVENT_DRAG_NAV_DELAY_MS = 650;
export const EVENT_DRAG_NAV_REPEAT_MS = 800;

/** Set on the body while an event drag is under way, so the whole page shows the right cursor and nothing selects. */
export const EVENT_DRAG_BODY_CLASS = "calendar-event-dragging";
export const EVENT_DRAG_INVALID_BODY_CLASS = "calendar-event-dragging-invalid";

type DragState = {
  event: ScheduleEvent;
  pointerId: number;
  x: number;
  y: number;
  grabOffsetMinutes: number;
  initialAnchor: Date;
  navigated: boolean;
  moved: boolean;
};

/**
 * Dragging a timed event inside a `DayTimeGrid` to reschedule it to a future
 * day and time. Owns pointer mechanics only: movement threshold, grab-offset
 * preservation, future-only preview validation, vertical edge scrolling,
 * horizontal edge auto-paging, Escape cancel (restoring the initial range),
 * and suppressing the trailing click after a drag.
 */
export function useCalendarEventDrag({
  gridRef,
  days,
  anchor,
  disabled = false,
  getNow = () => new Date(),
  onNavigate,
  onRestoreAnchor,
  onDrop,
  onRejectPast,
}: {
  gridRef: RefObject<HTMLElement | null>;
  days: Date[];
  anchor: Date;
  disabled?: boolean;
  getNow?: () => Date;
  onNavigate?(offset: -1 | 1): void;
  onRestoreAnchor?(anchor: Date): void;
  onDrop(event: ScheduleEvent, target: { start: Date; end: Date }): void;
  onRejectPast?(event: ScheduleEvent): void;
}): {
  draggingEvent: ScheduleEvent | null;
  draggingTitle: string | null;
  pointerRef: RefObject<{ x: number; y: number } | null>;
  onPointer: RefObject<((point: { x: number; y: number }) => void) | null>;
  preview: DayGridPreview | null;
  startDrag(event: ScheduleEvent, pointerEvent: ReactPointerEvent<HTMLButtonElement>): void;
  clickSuppressed(): boolean;
} {
  const [draggingEvent, setDraggingEvent] = useState<ScheduleEvent | null>(null);
  const [preview, setPreview] = useState<DayGridPreview | null>(null);
  const pointerRef = useRef<{ x: number; y: number } | null>(null);
  const onPointer = useRef<((point: { x: number; y: number }) => void) | null>(null);
  const dragRef = useRef<DragState | null>(null);
  const endRef = useRef<(() => void) | null>(null);
  const suppressClick = useRef(false);
  const suppressTimer = useRef<number | null>(null);
  const navTimer = useRef<number | null>(null);
  const navDirectionRef = useRef<-1 | 0 | 1>(0);
  const latest = useRef({ days, anchor, disabled, getNow, onNavigate, onRestoreAnchor, onDrop, onRejectPast });
  useLayoutEffect(() => {
    latest.current = { days, anchor, disabled, getNow, onNavigate, onRestoreAnchor, onDrop, onRejectPast };
  });

  const clearNavTimer = useCallback(() => {
    if (navTimer.current !== null) {
      window.clearTimeout(navTimer.current);
      navTimer.current = null;
    }
    navDirectionRef.current = 0;
  }, []);

  const targetAt = useCallback((clientX: number, clientY: number, event: ScheduleEvent, grabOffsetMinutes: number) => {
    const element = document.elementFromPoint(clientX, clientY);
    const column = element instanceof Element ? element.closest<HTMLElement>(`.${DAY_COLUMN_CLASS}`) : null;
    if (!column || !gridRef.current?.contains(column)) return null;
    const dayIndex = Number(column.dataset.dayIndex);
    const day = latest.current.days[dayIndex];
    if (!day) return null;
    const rawPointerMinutes = ((clientY - column.getBoundingClientRect().top) / HOUR_HEIGHT) * 60;
    const range = computeDroppedEventRange(event, day, rawPointerMinutes, grabOffsetMinutes);
    const valid = isFutureEventStart(range.start, latest.current.getNow());
    return { dayIndex, day, ...range, valid };
  }, [gridRef]);

  const startDrag = useCallback((event: ScheduleEvent, pointerEvent: ReactPointerEvent<HTMLButtonElement>) => {
    if (pointerEvent.button !== 0 || dragRef.current || latest.current.disabled || !canDragCalendarEvent(event)) return;
    // Prevent WebKit from starting text selection or a native drag that cancels pointer events.
    pointerEvent.preventDefault();
    const rect = pointerEvent.currentTarget.getBoundingClientRect();
    const offsetPx = Math.max(0, Math.min(rect.height, pointerEvent.clientY - rect.top));
    const durationMinutes = Math.max(SLOT_MINUTES, Math.round(eventDurationMs(event) / 60_000));
    const grabOffsetMinutes = Math.min(Math.max(0, durationMinutes - SLOT_MINUTES), (offsetPx / HOUR_HEIGHT) * 60);
    dragRef.current = {
      event,
      pointerId: pointerEvent.pointerId,
      x: pointerEvent.clientX,
      y: pointerEvent.clientY,
      grabOffsetMinutes,
      initialAnchor: latest.current.anchor,
      navigated: false,
      moved: false,
    };

    const scheduleNav = (direction: -1 | 0 | 1) => {
      if (!latest.current.onNavigate || direction === 0) {
        clearNavTimer();
        return;
      }
      if (navDirectionRef.current === direction) return;
      clearNavTimer();
      navDirectionRef.current = direction;
      const fire = () => {
        const drag = dragRef.current;
        if (!drag || !drag.moved || navDirectionRef.current !== direction) return;
        drag.navigated = true;
        latest.current.onNavigate?.(direction);
        navTimer.current = window.setTimeout(fire, EVENT_DRAG_NAV_REPEAT_MS);
      };
      navTimer.current = window.setTimeout(fire, EVENT_DRAG_NAV_DELAY_MS);
    };

    const move = (pointer: PointerEvent) => {
      const drag = dragRef.current;
      if (!drag || pointer.pointerId !== drag.pointerId) return;
      if (!drag.moved) {
        if (Math.hypot(pointer.clientX - drag.x, pointer.clientY - drag.y) < EVENT_DRAG_THRESHOLD) return;
        drag.moved = true;
        setDraggingEvent(drag.event);
        document.body.classList.add(EVENT_DRAG_BODY_CLASS);
        window.getSelection()?.removeAllRanges();
      }
      pointer.preventDefault();
      pointerRef.current = { x: pointer.clientX, y: pointer.clientY };
      onPointer.current?.(pointerRef.current);

      const grid = gridRef.current;
      const bounds = grid?.getBoundingClientRect();
      let navDirection: -1 | 0 | 1 = 0;
      const element = document.elementFromPoint(pointer.clientX, pointer.clientY);
      const navButton = element instanceof Element ? element.closest<HTMLElement>("[data-calendar-nav]") : null;
      if (navButton?.dataset.calendarNav === "prev") navDirection = -1;
      else if (navButton?.dataset.calendarNav === "next") navDirection = 1;
      else if (grid && bounds && pointer.clientY >= bounds.top && pointer.clientY <= bounds.bottom) {
        if (pointer.clientX >= bounds.left && pointer.clientX <= bounds.right) {
          if (pointer.clientY < bounds.top + EVENT_DRAG_SCROLL_EDGE) grid.scrollTop -= EVENT_DRAG_SCROLL_STEP;
          else if (pointer.clientY > bounds.bottom - EVENT_DRAG_SCROLL_EDGE) grid.scrollTop += EVENT_DRAG_SCROLL_STEP;
        }
        if (pointer.clientX >= bounds.left - EVENT_DRAG_NAV_EDGE && pointer.clientX < bounds.left + EVENT_DRAG_NAV_EDGE) {
          navDirection = -1;
        } else if (pointer.clientX > bounds.right - EVENT_DRAG_NAV_EDGE && pointer.clientX <= bounds.right + EVENT_DRAG_NAV_EDGE) {
          navDirection = 1;
        }
      }
      scheduleNav(navDirection);

      const hit = targetAt(pointer.clientX, pointer.clientY, drag.event, drag.grabOffsetMinutes);
      document.body.classList.toggle(EVENT_DRAG_INVALID_BODY_CLASS, Boolean(hit && !hit.valid));
      const next: DayGridPreview | null = hit ? {
        dayIndex: hit.dayIndex,
        startMinutes: hit.startMinutes,
        endMinutes: hit.endMinutes,
        label: drag.event.title,
        detail: hit.valid
          ? formatEventTime({ ...drag.event, start: hit.start.toISOString(), end: hit.end.toISOString(), allDay: false })
          : "Past time",
        invalid: !hit.valid,
      } : null;
      setPreview((previous) => previous && next
        && previous.dayIndex === next.dayIndex
        && previous.startMinutes === next.startMinutes
        && previous.endMinutes === next.endMinutes
        && previous.label === next.label
        && previous.detail === next.detail
        && previous.invalid === next.invalid
        ? previous
        : next);
    };

    const end = () => {
      clearNavTimer();
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", finish);
      window.removeEventListener("pointercancel", cancel);
      window.removeEventListener("keydown", escape, true);
      dragRef.current = null;
      endRef.current = null;
      pointerRef.current = null;
      document.body.classList.remove(EVENT_DRAG_BODY_CLASS);
      document.body.classList.remove(EVENT_DRAG_INVALID_BODY_CLASS);
      setDraggingEvent(null);
      setPreview(null);
    };

    const finish = (pointer: PointerEvent) => {
      const drag = dragRef.current;
      if (!drag || pointer.pointerId !== drag.pointerId) return;
      end();
      if (!drag.moved) return;
      suppressClick.current = true;
      if (suppressTimer.current !== null) window.clearTimeout(suppressTimer.current);
      suppressTimer.current = window.setTimeout(() => {
        suppressClick.current = false;
        suppressTimer.current = null;
      }, 0);
      const hit = targetAt(pointer.clientX, pointer.clientY, drag.event, drag.grabOffsetMinutes);
      if (!hit) {
        if (drag.navigated) latest.current.onRestoreAnchor?.(drag.initialAnchor);
        return;
      }
      if (isUnchangedEventStart(drag.event, hit.start)) return;
      if (!hit.valid) {
        latest.current.onRejectPast?.(drag.event);
        if (drag.navigated) latest.current.onRestoreAnchor?.(drag.initialAnchor);
        return;
      }
      latest.current.onDrop(drag.event, { start: hit.start, end: hit.end });
    };

    const cancel = (pointer: PointerEvent) => {
      const drag = dragRef.current;
      if (!drag || pointer.pointerId !== drag.pointerId) return;
      end();
      if (drag.navigated) latest.current.onRestoreAnchor?.(drag.initialAnchor);
    };

    const escape = (key: KeyboardEvent) => {
      if (key.key !== "Escape") return;
      const drag = dragRef.current;
      key.preventDefault();
      key.stopPropagation();
      end();
      if (drag?.navigated) latest.current.onRestoreAnchor?.(drag.initialAnchor);
    };

    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", finish);
    window.addEventListener("pointercancel", cancel);
    window.addEventListener("keydown", escape, true);
    endRef.current = end;
  }, [clearNavTimer, gridRef, targetAt]);

  useEffect(() => () => {
    endRef.current?.();
    if (suppressTimer.current !== null) {
      window.clearTimeout(suppressTimer.current);
      suppressTimer.current = null;
    }
  }, []);

  const clickSuppressed = useCallback(() => suppressClick.current, []);

  return {
    draggingEvent,
    draggingTitle: draggingEvent?.title ?? null,
    pointerRef,
    onPointer,
    preview,
    startDrag,
    clickSuppressed,
  };
}
