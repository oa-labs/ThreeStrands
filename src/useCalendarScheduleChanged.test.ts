import { act, cleanup, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { installTauriInternals } from "./test/tauriInternals";
import { CALENDAR_SCHEDULE_CHANGED_EVENT } from "./mcpSettings";
import { scheduleCacheGeneration, subscribeScheduleCache } from "./calendarScheduleCache";
import { useCalendarScheduleChanged } from "./useCalendarScheduleChanged";

const listenMock = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/event", () => ({ listen: listenMock }));

describe("useCalendarScheduleChanged", () => {
  let emit: (event: string, payload: unknown) => void;

  beforeEach(() => {
    emit = () => {};
    installTauriInternals();
    listenMock.mockImplementation(async (event: string, handler: (e: { payload: unknown }) => void) => {
      if (event === CALENDAR_SCHEDULE_CHANGED_EVENT) {
        emit = (_event: string, payload: unknown) => handler({ payload });
      }
      return vi.fn();
    });
  });

  afterEach(() => {
    cleanup();
    Reflect.deleteProperty(window, "__TAURI_INTERNALS__");
    listenMock.mockReset();
  });

  it("revalidates the schedule cache when the event arrives", async () => {
    let notifications = 0;
    const stop = subscribeScheduleCache(() => {
      notifications += 1;
    });
    const generation = scheduleCacheGeneration();
    renderHook(useCalendarScheduleChanged);
    await act(async () => Promise.resolve());
    act(() => emit(CALENDAR_SCHEDULE_CHANGED_EVENT, { kind: "calendar" }));
    expect(notifications).toBe(1);
    expect(scheduleCacheGeneration()).not.toBe(generation);
    stop();
  });

  it("does nothing outside Tauri", () => {
    Reflect.deleteProperty(window, "__TAURI_INTERNALS__");
    renderHook(useCalendarScheduleChanged);
    expect(listenMock).not.toHaveBeenCalled();
  });
});
