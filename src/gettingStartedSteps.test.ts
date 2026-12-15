import { readdirSync } from "node:fs";
import path from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import {
  completeSteps,
  CORE_GETTING_STARTED_STEPS,
  coreComplete,
  coreStepsFor,
  docsUrl,
  GETTING_STARTED_STEPS,
  GETTING_STARTED_STORAGE_KEY,
  INITIAL_GETTING_STARTED,
  OPTIONAL_GETTING_STARTED_STEPS,
  optionalStepsFor,
  parseGettingStarted,
  readGettingStarted,
  remainingCoreSteps,
  satisfiedFactSteps,
  saveGettingStarted,
  showGettingStarted,
} from "./gettingStartedSteps";
import { readExportablePreferences } from "./userPreferences";

describe("getting started checklist", () => {
  afterEach(() => localStorage.removeItem(GETTING_STARTED_STORAGE_KEY));

  it("starts with 3 core steps open, 3 optional steps, and the checklist shown", () => {
    expect(CORE_GETTING_STARTED_STEPS).toHaveLength(3);
    expect(OPTIONAL_GETTING_STARTED_STEPS).toHaveLength(3);
    expect(readGettingStarted()).toEqual(INITIAL_GETTING_STARTED);
    expect(remainingCoreSteps(INITIAL_GETTING_STARTED)).toHaveLength(3);
    expect(coreComplete(INITIAL_GETTING_STARTED)).toBe(false);
    expect(showGettingStarted(INITIAL_GETTING_STARTED)).toBe(true);
  });

  it("completes steps once and returns the same state when nothing changes", () => {
    const once = completeSteps(INITIAL_GETTING_STARTED, ["archive", "archive"]);
    expect(once.completed).toEqual(["archive"]);
    expect(completeSteps(once, ["archive"])).toBe(once);
  });

  it("derives fact-backed steps only from facts that hold", () => {
    expect(satisfiedFactSteps({ mailConnected: false, calendarConnected: false, aiReady: false })).toEqual([]);
    expect(satisfiedFactSteps({ mailConnected: true, calendarConnected: false, aiReady: true })).toEqual(["connectMail", "setUpAi"]);
  });

  it("retires as soon as the 3 core steps are done even when optional steps are open, or when dismissed", () => {
    const allCore = completeSteps(
      INITIAL_GETTING_STARTED,
      CORE_GETTING_STARTED_STEPS.map((step) => step.id),
    );
    expect(coreComplete(allCore)).toBe(true);
    expect(remainingCoreSteps(allCore)).toHaveLength(0);
    expect(showGettingStarted(allCore)).toBe(false);
    expect(showGettingStarted({ ...INITIAL_GETTING_STARTED, dismissed: true })).toBe(false);
  });

  it("splits core and optional for a calendar-only user while mail behaviour is unchanged", () => {
    expect(coreStepsFor().map((step) => step.id)).toEqual(["connectMail", "archive", "commandPalette"]);
    expect(optionalStepsFor().map((step) => step.id)).toEqual(["connectCalendar", "setUpAi", "shortcuts"]);
    expect(coreStepsFor(true).map((step) => step.id)).toEqual(["commandPalette", "connectCalendar"]);
    expect(optionalStepsFor(true).map((step) => step.id)).toEqual(["connectMail", "archive", "setUpAi", "shortcuts"]);
    const split = [...coreStepsFor(true).map((step) => step.id), ...optionalStepsFor(true).map((step) => step.id)].sort();
    expect(split).toEqual(GETTING_STARTED_STEPS.map((step) => step.id).sort());
  });

  it("retires for a calendar-only user on the calendar core steps, not on the mail ones", () => {
    const calendarCoreDone = completeSteps(INITIAL_GETTING_STARTED, ["connectCalendar", "commandPalette"]);
    expect(coreComplete(calendarCoreDone, true)).toBe(true);
    expect(remainingCoreSteps(calendarCoreDone, true)).toHaveLength(0);
    expect(showGettingStarted(calendarCoreDone, true)).toBe(false);
    // The same saved progress is still incomplete for a mail user.
    expect(coreComplete(calendarCoreDone)).toBe(false);
    expect(showGettingStarted(calendarCoreDone)).toBe(true);
    expect(showGettingStarted({ ...calendarCoreDone, dismissed: true }, true)).toBe(false);
  });

  it("still parses localStorage state saved under the mail split", () => {
    saveGettingStarted({ completed: ["connectMail", "archive"], dismissed: false });
    expect(readGettingStarted()).toEqual({ completed: ["connectMail", "archive"], dismissed: false });
    expect(parseGettingStarted('{"completed":["connectCalendar"],"dismissed":true}'))
      .toEqual({ completed: ["connectCalendar"], dismissed: true });
  });

  it("round-trips through storage and ignores unknown or malformed values", () => {
    saveGettingStarted({ completed: ["connectMail", "shortcuts"], dismissed: true });
    expect(readGettingStarted()).toEqual({ completed: ["connectMail", "shortcuts"], dismissed: true });
    expect(parseGettingStarted('{"completed":["connectMail","retired",3,"connectMail"],"dismissed":"yes"}'))
      .toEqual({ completed: ["connectMail"], dismissed: false });
    expect(parseGettingStarted("not json")).toEqual(INITIAL_GETTING_STARTED);
    expect(parseGettingStarted("null")).toEqual(INITIAL_GETTING_STARTED);
  });

  it("stays on this device: progress is never part of settings export", () => {
    saveGettingStarted({ completed: ["setUpAi"], dismissed: true });
    const exported = JSON.stringify(readExportablePreferences());
    expect(exported).not.toMatch(/gettingStarted|setUpAi|dismissed/);
  });

  it("links every step to a docs page that the site publishes", () => {
    const published = new Set(readdirSync(path.resolve("site/docs")).filter((file) => file.endsWith(".md")).map((file) => file.slice(0, -3)));
    expect(published.has("index")).toBe(true);
    for (const step of GETTING_STARTED_STEPS) expect(published, step.id).toContain(step.docSlug);
    expect(docsUrl("ai")).toBe("https://www.threestrands.app/docs/ai.html");
    expect(docsUrl("triage", "undo")).toBe("https://www.threestrands.app/docs/triage.html#undo");
  });
});
