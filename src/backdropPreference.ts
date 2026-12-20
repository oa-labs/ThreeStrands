import { useSyncExternalStore } from "react";
import { subscribeStorageKey } from "./clientStorage";
import { readLocalStorage, writeLocalStorage } from "./useLocalStorageState";

/**
 * Settings → Appearance → Header Backdrop: an optional decorative band behind
 * workspace headers. Like Start With, it is a device-only preference kept in
 * local storage; it is not part of the user preferences that sync or go into a
 * settings export.
 */
export const TODAY_BACKDROP_KEY = "threestrands.today.backdrop";

export type BackdropScope = "off" | "today" | "all";
export type BackdropScene = "today" | "mail" | "calendar" | "tasks" | "notes" | "contacts" | "files" | "agents";

const listeners = new Set<() => void>();

/** Off unless the user turned it on; legacy "on" reads as "today"; unreadable storage reads as off. */
export function readBackdropScope(): BackdropScope {
  return readLocalStorage<BackdropScope>(
    TODAY_BACKDROP_KEY,
    (raw) => (raw === "all" ? "all" : raw === "today" || raw === "on" ? "today" : "off"),
    "off",
  );
}

export function writeBackdropScope(scope: BackdropScope): void {
  writeLocalStorage(TODAY_BACKDROP_KEY, scope);
  for (const listener of listeners) listener();
}

function subscribe(listener: () => void): () => void {
  listeners.add(listener);
  const unsubscribeStorage = subscribeStorageKey(TODAY_BACKDROP_KEY, listener);
  return () => { listeners.delete(listener); unsubscribeStorage(); };
}

/** The scope preference, read again when Settings changes it. */
export function useBackdropScope(): BackdropScope {
  return useSyncExternalStore(subscribe, readBackdropScope, () => "off");
}

/** Whether the backdrop shows for `scene` under `scope`. */
export function backdropShowsIn(scope: BackdropScope, scene: BackdropScene): boolean {
  return scope === "all" || (scope === "today" && scene === "today");
}

/** Off unless the user turned it on; unreadable storage reads as off. */
export function readTodayBackdrop(): boolean {
  return readBackdropScope() !== "off";
}

export function writeTodayBackdrop(on: boolean): void {
  writeBackdropScope(on ? "today" : "off");
}

/** The preference, read again when Settings changes it. */
export function useTodayBackdrop(): boolean {
  return useBackdropScope() !== "off";
}

/** The hours the sky turns to twilight before sunrise, and to full night after sunset. */
export const DAWN_HOUR = 5;
export const NIGHT_HOUR = 21;

export type SkyPhase = "day" | "dusk" | "night";

/** The sky at `now`: day from sunrise to sunset, dusk in the hour before sunrise and the three after sunset, night otherwise. */
export function skyPhase(now: Date): SkyPhase {
  const hour = now.getHours() + now.getMinutes() / 60;
  if (hour >= SUNRISE_HOUR && hour < SUNSET_HOUR) return "day";
  if ((hour >= DAWN_HOUR && hour < SUNRISE_HOUR) || (hour >= SUNSET_HOUR && hour < NIGHT_HOUR)) return "dusk";
  return "night";
}

/** The hour the sun rises and sets in the daytime scene. */
export const SUNRISE_HOUR = 6;
export const SUNSET_HOUR = 18;

/** Whether `now` falls between sunrise and sunset, so the backdrop draws the day sky. */
export function isDaytime(now: Date): boolean {
  return skyPhase(now) === "day";
}

/**
 * How high the sun stands at `now`, from 0 (on the horizon, or below it
 * before sunrise and after sunset) to 1 (noon): a half sine over the day.
 */
export function sunHeight(now: Date): number {
  const hour = now.getHours() + now.getMinutes() / 60;
  if (hour <= SUNRISE_HOUR || hour >= SUNSET_HOUR) return 0;
  return Math.sin(Math.PI * (hour - SUNRISE_HOUR) / (SUNSET_HOUR - SUNRISE_HOUR));
}
