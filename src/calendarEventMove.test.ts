import { describe, expect, it } from "vitest";
import {
  buildRescheduleRequest,
  canDragCalendarEvent,
  computeDroppedEventRange,
  isFutureEventStart,
  isUnchangedEventStart,
  needsMoveConfirmation,
} from "./calendarEventMove";
import type { ScheduleEvent } from "./domain";

const baseEvent = (overrides: Partial<ScheduleEvent> = {}): ScheduleEvent => ({
  id: "primary:ev-1",
  accountId: "jody@example.com",
  calendarId: "primary",
  title: "Planning",
  start: new Date(2026, 8, 22, 10, 0).toISOString(),
  end: new Date(2026, 8, 22, 11, 0).toISOString(),
  allDay: false,
  canEdit: true,
  ...overrides,
});

describe("calendarEventMove", () => {
  describe("canDragCalendarEvent", () => {
    it("allows owned timed events with a calendarId", () => {
      expect(canDragCalendarEvent(baseEvent())).toBe(true);
    });

    it("rejects read-only, missing-calendarId, all-day, and working location events", () => {
      expect(canDragCalendarEvent(baseEvent({ canEdit: false }))).toBe(false);
      expect(canDragCalendarEvent(baseEvent({ canEdit: undefined }))).toBe(false);
      expect(canDragCalendarEvent(baseEvent({ calendarId: undefined }))).toBe(false);
      expect(canDragCalendarEvent(baseEvent({ allDay: true, start: "2026-09-22", end: "2026-09-23" }))).toBe(false);
      expect(canDragCalendarEvent(baseEvent({ eventType: "workingLocation" }))).toBe(false);
    });
  });

  describe("needsMoveConfirmation", () => {
    it("skips confirmation only for solo non-recurring events", () => {
      expect(needsMoveConfirmation(baseEvent())).toBe(false);
      expect(needsMoveConfirmation(baseEvent({ attendees: [] }))).toBe(false);
      expect(needsMoveConfirmation(baseEvent({ attendees: ["alex@example.com"] }))).toBe(true);
      expect(needsMoveConfirmation(baseEvent({ seriesId: "primary:series-1" }))).toBe(true);
    });
  });

  describe("time predicates", () => {
    const now = new Date(2026, 8, 22, 14, 30, 0, 0);

    it("requires the new start to be strictly in the future", () => {
      expect(isFutureEventStart(new Date(now.getTime() + 1), now)).toBe(true);
      expect(isFutureEventStart(now, now)).toBe(false);
      expect(isFutureEventStart(new Date(now.getTime() - 60_000), now)).toBe(false);
      expect(isFutureEventStart(new Date(NaN), now)).toBe(false);
    });

    it("detects when the drop lands on the event's unchanged start time", () => {
      const ev = baseEvent();
      expect(isUnchangedEventStart(ev, new Date(ev.start))).toBe(true);
      expect(isUnchangedEventStart(ev, new Date(Date.parse(ev.start) + 15 * 60_000))).toBe(false);
    });
  });

  describe("computeDroppedEventRange", () => {
    it("preserves grab offset, snaps to 15 minutes, and keeps exact duration", () => {
      const twoHour = baseEvent({
        start: new Date(2026, 8, 22, 9, 0).toISOString(),
        end: new Date(2026, 8, 22, 11, 0).toISOString(),
      });
      const wed = new Date(2026, 8, 23);
      // Pointer is at 14:38 with grab offset 60 min (grabbed halfway through) -> raw start 13:38 -> snaps to 13:45.
      const result = computeDroppedEventRange(twoHour, wed, 14 * 60 + 38, 60);
      expect(result.startMinutes).toBe(13 * 60 + 45);
      expect(result.endMinutes).toBe(15 * 60 + 45);
      expect(result.start).toEqual(new Date(2026, 8, 23, 13, 45));
      expect(result.end).toEqual(new Date(2026, 8, 23, 15, 45));
    });

    it("clamps drops within the day boundaries", () => {
      const oneHour = baseEvent();
      const day = new Date(2026, 8, 23);
      const early = computeDroppedEventRange(oneHour, day, 10, 45);
      expect(early.startMinutes).toBe(0);
      expect(early.endMinutes).toBe(60);

      const late = computeDroppedEventRange(oneHour, day, 24 * 60, 0);
      expect(late.startMinutes).toBe(23 * 60);
      expect(late.endMinutes).toBe(24 * 60);
    });

    it("handles events longer than 24 hours without producing negative start bounds", () => {
      const marathon = baseEvent({
        start: new Date(2026, 8, 22, 9, 0).toISOString(),
        end: new Date(2026, 8, 23, 12, 0).toISOString(),
      });
      const result = computeDroppedEventRange(marathon, new Date(2026, 8, 24), 25 * 60, 0);
      expect(result.startMinutes).toBe(23 * 60 + 45);
      expect(result.endMinutes).toBe(24 * 60);
      expect(result.end.getTime() - result.start.getTime()).toBe(27 * 60 * 60_000);
    });
  });

  describe("buildRescheduleRequest", () => {
    it("preserves HTML description, location, and attendees verbatim and omits scope for instances", () => {
      const ev = baseEvent({
        location: "Room 4B",
        description: "Agenda <b>bold</b>",
        attendees: ["jane@example.com"],
        seriesId: "primary:series-1",
      });
      const start = new Date(2026, 8, 24, 15, 0);
      const end = new Date(2026, 8, 24, 16, 0);
      const instance = buildRescheduleRequest(ev, start, end);
      expect(instance).toEqual({
        accountId: "jody@example.com",
        calendarId: "primary",
        eventId: "primary:ev-1",
        title: "Planning",
        start: start.toISOString(),
        end: end.toISOString(),
        allDay: false,
        location: "Room 4B",
        description: "Agenda <b>bold</b>",
        attendees: ["jane@example.com"],
      });
      expect(instance).not.toHaveProperty("scope");

      const series = buildRescheduleRequest(ev, start, end, "series");
      expect(series.scope).toBe("series");
    });

    it("throws if calendarId is missing", () => {
      expect(() => buildRescheduleRequest(baseEvent({ calendarId: undefined }), new Date(), new Date()))
        .toThrow(/calendar is unknown/i);
    });
  });
});
