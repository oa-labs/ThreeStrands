import { useEffect } from "react";
import { listen } from "@tauri-apps/api/event";
import { logBackgroundFailure } from "./errors";
import { CALENDAR_SCHEDULE_CHANGED_EVENT, type CalendarScheduleChangedPayload } from "./mcpSettings";
import { revalidateScheduleCache } from "./calendarScheduleCache";

/**
 * Refreshes the schedule cache when an MCP calendar write lands. An
 * event an assistant creates, updates, or RSVPs to appears in the
 * schedule views without switching windows. No-op outside Tauri
 * (tests, web build).
 */
export function useCalendarScheduleChanged(): void {
  useEffect(() => {
    if (!("__TAURI_INTERNALS__" in window)) return;
    let active = true;
    let stop: (() => void) | undefined;
    void listen<CalendarScheduleChangedPayload>(CALENDAR_SCHEDULE_CHANGED_EVENT, () => {
      revalidateScheduleCache();
    })
      .then((unlisten) => {
        if (active) stop = unlisten;
        else unlisten();
      })
      .catch(logBackgroundFailure("Calendar schedule listener"));
    return () => {
      active = false;
      stop?.();
    };
  }, []);
}
