import { afterEach, describe, expect, it } from "vitest";
import {
  clearScheduleCache,
  readScheduleCache,
  refreshScheduleCache,
  removeFollowingFromScheduleCache,
  removeSeriesFromScheduleCache,
  revalidateScheduleCache,
  type ScheduleRequest,
} from "./calendarScheduleCache";
import type { ScheduleEvent } from "./domain";

const request: ScheduleRequest = {
  timeMin: "2026-10-01T00:00:00.000Z",
  timeMax: "2026-10-02T00:00:00.000Z",
  timeZone: "UTC",
};

const occurrence = (id: string, seriesId: string | null, accountId = "you@example.com"): ScheduleEvent => ({
  id,
  seriesId,
  accountId,
  calendarId: "primary",
  title: `Event ${id}`,
  start: "2026-10-01T09:00:00.000Z",
  end: "2026-10-01T10:00:00.000Z",
  allDay: false,
});

describe("removeSeriesFromScheduleCache", () => {
  afterEach(() => clearScheduleCache());

  it("drops every cached occurrence of the series on the same account only", async () => {
    const events = [
      occurrence("w1", "series-1"),
      occurrence("w2", "series-1"),
      occurrence("w3", "series-1", "other@example.com"),
      occurrence("daily", "series-2"),
      occurrence("solo", null),
    ];
    await refreshScheduleCache(request, async () => ({ events, errors: [] }));
    removeSeriesFromScheduleCache(occurrence("w2", "series-1"));
    expect(readScheduleCache(request)?.events.map((event) => event.id)).toEqual(["w3", "daily", "solo"]);
  });

  it("leaves the cache alone when the removed event has no series", async () => {
    const events = [occurrence("w1", "series-1"), occurrence("solo", null)];
    await refreshScheduleCache(request, async () => ({ events, errors: [] }));
    removeSeriesFromScheduleCache(occurrence("solo", null));
    expect(readScheduleCache(request)?.events.map((event) => event.id)).toEqual(["w1", "solo"]);
  });
});

describe("removeFollowingFromScheduleCache", () => {
  afterEach(() => clearScheduleCache());

  it("drops the chosen occurrence and later occurrences of the same series on the same account", async () => {
    const timed = (id: string, start: string, seriesId: string | null, accountId = "you@example.com"): ScheduleEvent => ({
      ...occurrence(id, seriesId, accountId),
      start,
      end: start,
    });
    const events = [
      timed("w1", "2026-10-01T09:00:00.000Z", "series-1"),
      timed("w2", "2026-10-08T09:00:00.000Z", "series-1"),
      // Different UTC offset representing a later instant than w2 (10:00Z).
      timed("w3", "2026-10-08T04:00:00-06:00", "series-1"),
      // Different UTC offset representing an earlier instant than w2 (08:00Z).
      timed("w0", "2026-10-08T02:00:00-06:00", "series-1"),
      timed("other-account", "2026-10-15T09:00:00.000Z", "series-1", "other@example.com"),
      timed("other-series", "2026-10-15T09:00:00.000Z", "series-2"),
      timed("solo", "2026-10-15T09:00:00.000Z", null),
    ];
    await refreshScheduleCache(request, async () => ({ events, errors: [] }));
    const secondEvent = events[1];
    if (!secondEvent) throw new Error("expected a second event");
    removeFollowingFromScheduleCache(secondEvent);
    expect(readScheduleCache(request)?.events.map((event) => event.id)).toEqual([
      "w1",
      "w0",
      "other-account",
      "other-series",
      "solo",
    ]);
  });

  it("handles all-day occurrences and leaves the cache alone without a series", async () => {
    const allDay = (id: string, start: string, seriesId: string | null): ScheduleEvent => ({
      ...occurrence(id, seriesId),
      start,
      end: start,
      allDay: true,
    });
    const events = [
      allDay("d1", "2026-10-01", "series-1"),
      allDay("d2", "2026-10-08", "series-1"),
      allDay("d3", "2026-10-15", "series-1"),
      allDay("solo", "2026-10-08", null),
    ];
    await refreshScheduleCache(request, async () => ({ events, errors: [] }));
    const solo = events[3];
    const second = events[1];
    if (!solo || !second) throw new Error("expected all-day events");
    removeFollowingFromScheduleCache(solo);
    expect(readScheduleCache(request)?.events.map((event) => event.id)).toEqual(["d1", "d2", "d3", "solo"]);
    removeFollowingFromScheduleCache(second);
    expect(readScheduleCache(request)?.events.map((event) => event.id)).toEqual(["d1", "solo"]);
  });
});

describe("revalidateScheduleCache", () => {
  afterEach(() => clearScheduleCache());

  it("moves a timed event out of its old cached range and into the new overlapping range", async () => {
    const week1: ScheduleRequest = {
      timeMin: "2026-10-04T00:00:00.000Z",
      timeMax: "2026-10-11T00:00:00.000Z",
      timeZone: "UTC",
    };
    const week2: ScheduleRequest = {
      timeMin: "2026-10-11T00:00:00.000Z",
      timeMax: "2026-10-18T00:00:00.000Z",
      timeZone: "UTC",
    };
    const original = {
      ...occurrence("solo", null),
      start: "2026-10-06T10:00:00.000Z",
      end: "2026-10-06T11:00:00.000Z",
    };
    const existing = {
      ...occurrence("existing", null),
      start: "2026-10-13T15:00:00.000Z",
      end: "2026-10-13T16:00:00.000Z",
    };
    await refreshScheduleCache(week1, async () => ({ events: [original], errors: [] }));
    await refreshScheduleCache(week2, async () => ({ events: [existing], errors: [] }));

    const moved = {
      ...original,
      start: "2026-10-13T09:00:00.000Z",
      end: "2026-10-13T10:00:00.000Z",
    };
    revalidateScheduleCache(moved);

    expect(readScheduleCache(week1)?.events).toEqual([]);
    expect(readScheduleCache(week2)?.events.map((event) => event.id)).toEqual(["solo", "existing"]);
  });
});
