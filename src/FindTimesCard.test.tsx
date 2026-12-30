import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { saveAiProvider } from "./aiSettings";
import { clearAvailabilityCache } from "./availabilityCache";
import { clearScheduleCache } from "./calendarScheduleCache";
import { mailClient } from "./data/client";
import type { AvailabilityCandidate, AvailabilityPreferences, TimeSearch } from "./domain";
import { FindTimesCard } from "./FindTimesCard";
import {
  clearSchedulingSessions, OFFER_FORMAT_KEY, readSchedulingSession, saveOfferFormat, seedComingWeek, startSchedulingSession, threadSessionKey,
} from "./schedulingSession";

const preferences: AvailabilityPreferences = {
  timeZone: "America/New_York",
  workingWindows: [0, 1, 2, 3, 4, 5, 6].map((weekday) => ({ weekday, start: "00:00", end: "23:30" })),
  defaultDurationMinutes: 30,
  slotIncrementMinutes: 30,
  driveTimeBufferMinutes: 0,
  minimumNoticeMinutes: 60,
  meetingBreakMinutes: 0,
  maxMeetingsPerDay: 0,
};
const key = threadSessionKey("t1");
const later = (hours: number) => new Date(Math.floor(Date.now() / 3_600_000) * 3_600_000 + hours * 3_600_000).toISOString();
const slot = (hours: number): AvailabilityCandidate => ({ start: later(hours), end: later(hours + 0.5), status: "verified" });
const handlers = () => ({ onAddToCalendar: vi.fn(), onReplyWithTimes: vi.fn(), onConfirmTime: vi.fn(), onOpenCalendarSettings: vi.fn() });

function card(overrides: Partial<Parameters<typeof FindTimesCard>[0]> = {}) {
  return <FindTimesCard sessionKey={key} preferences={preferences} calendarConnected ai={null} flexibleOffers threadId="t1" {...handlers()} {...overrides} />;
}

describe("FindTimesCard with a scheduling session", () => {
  beforeEach(() => {
    clearScheduleCache();
    clearAvailabilityCache();
    clearSchedulingSessions();
    vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] });
    vi.spyOn(mailClient, "listOfferedHolds").mockResolvedValue([]);
    vi.spyOn(mailClient, "findAvailability").mockResolvedValue({
      candidates: [slot(26), slot(28), slot(50), slot(52), slot(74)], checkedCalendarCount: 1, totalCalendarCount: 1, uncheckedCalendars: [], errors: [],
    });
  });
  afterEach(() => { cleanup(); vi.restoreAllMocks(); localStorage.removeItem(OFFER_FORMAT_KEY); });

  it("shows nothing before the session starts", () => {
    const { container } = render(card());
    expect(container).toBeEmptyDOMElement();
  });

  it("shows the session's search and reason, and follows a new search", async () => {
    startSchedulingSession(key, { ...seedComingWeek(new Date(), 30), reason: "Ann asked for next week." });
    render(card());
    expect(screen.getByText("Ann asked for next week.")).toBeInTheDocument();
    await screen.findByRole("group", { name: "Open times" });
    act(() => { startSchedulingSession(key, { ...seedComingWeek(new Date(), 30), reason: "From your question in Chat." }); });
    expect(await screen.findByText("From your question in Chat.")).toBeInTheDocument();
  });

  it("keeps adjustments and ticked times when the card is shown again", async () => {
    startSchedulingSession(key, seedComingWeek(new Date(), 30));
    const view = render(card());
    await screen.findByRole("group", { name: "Open times" });
    fireEvent.click(screen.getByRole("button", { name: "Afternoons" }));
    await waitFor(() => expect(readSchedulingSession(key)?.adjustments.bounds).toMatchObject({ dayStart: "12:00", dayEnd: null }));
    const boxes = within(await screen.findByRole("group", { name: "Open times" })).getAllByRole("checkbox");
    // The first three are ticked by default; untick the first.
    const firstBox = boxes[0];
    if (!firstBox) throw new Error("expected a checkbox");
    fireEvent.click(firstBox);
    await waitFor(() => expect(readSchedulingSession(key)?.selection?.selected).toHaveLength(2));
    view.unmount();
    clearAvailabilityCache();

    render(card());
    expect(await screen.findByRole("button", { name: "Afternoons" })).toHaveAttribute("aria-pressed", "true");
    const again = within(await screen.findByRole("group", { name: "Open times" })).getAllByRole("checkbox");
    await waitFor(() => expect(again[0]).not.toBeChecked());
    expect(again[1]).toBeChecked();
    expect(vi.mocked(mailClient.findAvailability).mock.lastCall?.[0].preferences.workingWindows[0]).toMatchObject({ start: "12:00" });
  });

  it("follows the remembered offer format and remembers a change", async () => {
    saveOfferFormat("times");
    startSchedulingSession(key, seedComingWeek(new Date(), 30));
    render(card());
    expect(await screen.findByRole("button", { name: "Specific Times" })).toHaveAttribute("aria-pressed", "true");
    await waitFor(() => expect(mailClient.findAvailability).toHaveBeenCalled());
    expect(vi.mocked(mailClient.findAvailability).mock.lastCall?.[0].flexibleWindows).toBeUndefined();
    fireEvent.click(screen.getByRole("button", { name: "Flexible Windows" }));
    expect(localStorage.getItem(OFFER_FORMAT_KEY)).toBe("windows");
    await waitFor(() => expect(vi.mocked(mailClient.findAvailability).mock.lastCall?.[0].flexibleWindows).toBe(true));
  });

  it("replaces the session's search when adjusted in words, keeping its meeting", async () => {
    saveAiProvider("openai");
    const search: TimeSearch = {
      rangeStart: later(24 * 3), rangeEnd: later(24 * 5), durationMinutes: 60, weekdays: [], dayStart: null, dayEnd: null, reason: "First week of January.",
    };
    const findTimes = vi.spyOn(mailClient, "findTimes").mockResolvedValue(search);
    startSchedulingSession(key, { ...seedComingWeek(new Date(), 30), meeting: { identity: { title: "Planning" }, proposalKey: "p1" } });
    render(card({ ai: () => ({ sourceMessageId: "m1", draftSubject: "Planning", draftText: "" }) }));
    await screen.findByRole("group", { name: "Open times" });
    fireEvent.change(screen.getByRole("textbox", { name: "Adjust times" }), { target: { value: "first week of January" } });
    fireEvent.click(screen.getByRole("button", { name: "Adjust" }));
    expect(await screen.findByText("First week of January.")).toBeInTheDocument();
    expect(findTimes).toHaveBeenCalledWith(expect.objectContaining({ instruction: "first week of January", current: expect.objectContaining({ durationMinutes: 30 }) }), "openai", expect.anything(), null, undefined);
    expect(readSchedulingSession(key)).toMatchObject({
      revision: 2, reason: "First week of January.", source: { kind: "findTimes" }, meeting: { proposalKey: "p1" }, plan: { durationMinutes: 60 },
    });
  });
});
