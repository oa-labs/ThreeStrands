import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from "react";
import { addDays } from "./calendarTime";
import { useCalendarScheduleChanged } from "./useCalendarScheduleChanged";
import {
  isScheduleRangeFresh, readScheduleCache, refreshScheduleCache, scheduleCacheGeneration,
  subscribeScheduleCache, type ScheduleRequest,
} from "./calendarScheduleCache";
import { mailClient } from "./data/client";
import type { ScheduleResult } from "./domain";

export const CALENDAR_POLL_INTERVAL_MS = 30_000;
export const CALENDAR_REFRESH_COOLDOWN_MS = 5_000;

const fetchSchedule = (request: ScheduleRequest, cooldownMs = 0) => refreshScheduleCache(request, () =>
  mailClient.listScheduleEvents(request.timeMin, request.timeMax, request.timeZone), cooldownMs);

export function useCalendarSchedule({ timeMin, timeMax, timeZone }: ScheduleRequest, prefetchWeeks: boolean | number = false, enabled = true) {
  // An MCP calendar write behind the views revalidates the cache, so
  // the grid refetches instead of waiting for the next poll.
  useCalendarScheduleChanged();
  const generation = useSyncExternalStore(subscribeScheduleCache, scheduleCacheGeneration);
  const refreshRef = useRef<() => Promise<void>>(() => Promise.resolve());
  const [retry, setRetry] = useState(0);
  const [state, setState] = useState<{
    key: string; result?: ScheduleResult; loading: boolean; error: string | null;
  }>({ key: "", loading: true, error: null });
  const key = JSON.stringify([timeMin, timeMax, timeZone, generation, retry]);
  const cached = readScheduleCache({ timeMin, timeMax, timeZone });

  useEffect(() => {
    if (!enabled) return;
    let active = true;
    const request = { timeMin, timeMax, timeZone };
    const previous = readScheduleCache(request);
    setState({ key, result: previous, loading: !previous, error: null });
    let retainedResult = previous;
    let pending: Promise<void> | null = null;
    let failure: unknown = null;
    let lastRefresh = -Infinity;
    const load = (automatic = false) => {
      if (pending) return pending;
      if (automatic && Date.now() - lastRefresh < CALENDAR_REFRESH_COOLDOWN_MS) return Promise.resolve();
      failure = null;
      lastRefresh = Date.now();
      pending = fetchSchedule(request, automatic ? CALENDAR_REFRESH_COOLDOWN_MS : 0).then((result) => {
        if (!active || generation !== scheduleCacheGeneration()) return;
        const failed = result.errors.length > 0;
        if (failed) failure = new Error("Calendar schedule could not be fully refreshed.");
        if (failed) console.error("Calendar schedule load failed:", result.errors);
        const retained = readScheduleCache(request) ?? retainedResult;
        retainedResult = failed && retained ? retained : result;
        setState({ key, result: retainedResult, loading: false,
          error: failed ? "Calendar schedule load failed" : null });
        if (!automatic && prefetchWeeks && !failed) {
          for (const offset of typeof prefetchWeeks === "number" ? [-prefetchWeeks, prefetchWeeks] : [-7, 7]) {
            const neighbor = { timeMin: addDays(new Date(timeMin), offset).toISOString(),
              timeMax: addDays(new Date(timeMax), offset).toISOString(), timeZone };
            // A speculative fetch failure should not mark the visible week as failed.
            if (!isScheduleRangeFresh(neighbor)) void fetchSchedule(neighbor).catch(() => {});
          }
        }
      }).catch((reason: unknown) => {
        if (!active || generation !== scheduleCacheGeneration()) return;
        failure = reason;
        console.error("Calendar schedule load failed:", reason);
        setState({ key, result: readScheduleCache(request) ?? retainedResult, loading: false, error: "Calendar schedule load failed" });
      }).finally(() => { pending = null; });
      return pending;
    };
    refreshRef.current = async () => { await load(); if (failure) throw failure; };
    void load();
    // Mounted schedule consumers are the visible calendar, agenda, and meeting views.
    // Treat an unfocused desktop window as background even if it is still visible.
    let foreground = document.visibilityState === "visible" && document.hasFocus();
    let timer: number | undefined;
    const stop = () => { window.clearInterval(timer); timer = undefined; };
    const start = () => {
      stop();
      timer = window.setInterval(() => {
        if (document.visibilityState === "visible" && document.hasFocus()) void load(true);
      }, CALENDAR_POLL_INTERVAL_MS);
    };
    const resume = () => {
      if (document.visibilityState !== "visible" || !document.hasFocus()) return;
      if (foreground) return;
      foreground = true;
      void load(true);
      start();
    };
    const pause = () => { foreground = false; stop(); };
    const visibilityChanged = () => {
      if (document.visibilityState === "hidden") pause();
      else resume();
    };
    if (foreground) start();
    window.addEventListener("focus", resume);
    window.addEventListener("blur", pause);
    document.addEventListener("visibilitychange", visibilityChanged);
    return () => {
      active = false;
      stop();
      window.removeEventListener("focus", resume);
      window.removeEventListener("blur", pause);
      document.removeEventListener("visibilitychange", visibilityChanged);
    };
  }, [timeMin, timeMax, timeZone, generation, retry, key, prefetchWeeks, enabled]);

  // Never render the preceding range while the effect for a new range is pending.
  const current = state.key === key ? state : { result: cached, loading: !cached, error: null };
  const reload = useCallback(() => setRetry((value) => value + 1), []);
  const refresh = useCallback(() => refreshRef.current(), []);
  return { refresh, events: current.result?.events ?? [], loading: current.loading, error: current.error, reload };
}
