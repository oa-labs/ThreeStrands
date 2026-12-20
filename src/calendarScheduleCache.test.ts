import { afterEach, describe, expect, it } from "vitest";
import {
  clearScheduleCache,
  readScheduleCache,
  refreshScheduleCache,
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
