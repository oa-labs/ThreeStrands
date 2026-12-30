import { act, renderHook } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { AvailabilityCandidate, ScheduleEvent, ThreadDetail } from "./domain";
import { formatConfirmationText } from "./actionDrafting";
import { useMeetingActions } from "./useMeetingActions";

const preferences = {
  timeZone: "America/New_York",
  workingWindows: [],
  defaultDurationMinutes: 60,
  slotIncrementMinutes: 30,
  driveTimeBufferMinutes: 0,
};

const detail = {
  thread: { id: "me@example.com:stan-thread", accountId: "me@example.com", subject: "Lunch" },
  messages: [{ id: "stan-message", sender: "Stan <stan@example.com>" }],
} as unknown as ThreadDetail;

function setup(activeDraft: boolean) {
  const correspondence = {
    activeDraft: activeDraft ? { id: "draft-1" } : null,
    liveDraft: null,
    insertIntoDraft: vi.fn(),
    replyWithAvailability: vi.fn(),
    replyWithText: vi.fn(),
  };
  const { result } = renderHook(() => useMeetingActions({
    workspaces: { setRightWorkspace: vi.fn(), refreshCalendarOptions: vi.fn(async () => undefined), calendarConnected: true, openCalendarView: vi.fn() },
    correspondence: correspondence as unknown as Parameters<typeof useMeetingActions>[0]["correspondence"],
    visibleDetail: detail,
    availabilityPreferences: preferences,
    openSettingsAt: vi.fn(),
    setNotice: vi.fn(),
    ownAddresses: new Set<string>(),
    removeActionProposal: vi.fn(),
  } as unknown as Parameters<typeof useMeetingActions>[0]));
  return { result, correspondence };
}

const lunch: AvailabilityCandidate = {
  start: "2099-12-03T18:00:00Z", end: "2099-12-03T19:00:00Z", status: "verified",
  heldBy: [{ threadId: "me@example.com:ana-thread", recipients: [{ email: "ana@example.com", name: "Ana" }] }],
};

describe("useMeetingActions offered times", () => {
  it("starts a reply that records the times it offers", () => {
    const { result, correspondence } = setup(false);
    act(() => result.current.draftAvailabilityReply([lunch]));
    expect(correspondence.replyWithAvailability).toHaveBeenCalledWith(
      expect.stringContaining("December 3"), "stan-message", [{ start: lunch.start, end: lunch.end }],
    );
    expect(correspondence.insertIntoDraft).not.toHaveBeenCalled();
  });

  it("adds the inserted times to the open draft's offered times", () => {
    const { result, correspondence } = setup(true);
    act(() => result.current.draftAvailabilityReply([lunch]));
    expect(correspondence.insertIntoDraft).toHaveBeenCalledWith(expect.stringContaining("December 3"), [{ start: lunch.start, end: lunch.end }]);
    expect(correspondence.replyWithAvailability).not.toHaveBeenCalled();
  });

  it("tags an accepted offered time's event with the email that offered it, so booking releases the conversation's holds", () => {
    const { result } = setup(false);
    act(() => result.current.acceptOfferedTime({ start: lunch.start, end: lunch.end }, null, null, "stan-message"));
    expect(result.current.meetingEventDraft?.sourceMessageId).toBe("stan-message");
    expect(result.current.meetingEventDraft?.sourceSender).toBe("stan@example.com");
  });

  it("tags announced events with the external sender even when the message has unsubscribe headers", () => {
    const announcement = {
      thread: { id: "me@example.com:nw", accountId: "me@example.com", subject: "Save the Date" },
      messages: [
        {
          id: "nw-message",
          sender: "North Way Christian Community <Info@NorthWay.org>",
          unsubscribe: { methods: ["https://northway.org/unsub"] },
        },
        {
          id: "own-message",
          sender: "Me <me@example.com>",
        },
      ],
    } as unknown as ThreadDetail;
    const { result } = renderHook(() => useMeetingActions({
      workspaces: { setRightWorkspace: vi.fn(), refreshCalendarOptions: vi.fn(async () => undefined), calendarConnected: true, openCalendarView: vi.fn() },
      correspondence: { activeDraft: null, liveDraft: null, insertIntoDraft: vi.fn(), replyWithAvailability: vi.fn(), replyWithText: vi.fn() } as unknown as Parameters<typeof useMeetingActions>[0]["correspondence"],
      visibleDetail: announcement,
      availabilityPreferences: preferences,
      openSettingsAt: vi.fn(),
      setNotice: vi.fn(),
      ownAddresses: new Set(["me@example.com"]),
      removeActionProposal: vi.fn(),
    } as unknown as Parameters<typeof useMeetingActions>[0]));

    act(() => result.current.addMeetingToCalendar(
      { start: "2027-01-23T13:30:00Z", end: "2027-01-23T14:00:00Z" },
      { title: "All Elders and Wives Gathering", participants: [], excerpt: "Saturday, January 23rd at 8:30 a.m.", location: "North Way Wexford", announced: true },
      null,
      undefined,
      "own-message",
    ));
    expect(result.current.meetingEventDraft?.invitees).toEqual([]);
    expect(result.current.meetingEventDraft?.sourceSender).toBe("info@northway.org");
  });

  const savedEvent = (patch: Partial<ScheduleEvent>): ScheduleEvent => ({
    id: "event-1", accountId: "me@example.com", title: "Lunch", allDay: false,
    start: lunch.start, end: lunch.end, ...patch,
  });

  it("confirms the saved time when the user edits it in the event dialog", () => {
    const { result, correspondence } = setup(false);
    act(() => result.current.acceptOfferedTime({ start: lunch.start, end: lunch.end }, null, null, "stan-message"));
    act(() => result.current.meetingCreated(savedEvent({ start: "2099-12-03T20:00:00Z", end: "2099-12-03T21:00:00Z" })));
    expect(correspondence.replyWithText).toHaveBeenCalledWith(
      formatConfirmationText({ start: "2099-12-03T20:00:00Z", end: "2099-12-03T21:00:00Z" }, "America/New_York"),
      "stan-message",
    );
    const firstCall = correspondence.replyWithText.mock.calls[0];
    expect(firstCall).toBeDefined();
    if (!firstCall) throw new Error("expected a confirmation reply");
    const text = firstCall[0] as string;
    expect(text).toContain("December 3, 2099");
    expect(text).not.toContain(formatConfirmationText({ start: lunch.start, end: lunch.end }, "America/New_York"));
  });

  it("confirms the proposed time when the user saves it unchanged", () => {
    const { result, correspondence } = setup(false);
    act(() => result.current.acceptOfferedTime({ start: lunch.start, end: lunch.end }, null, null, "stan-message"));
    act(() => result.current.meetingCreated(savedEvent({})));
    expect(correspondence.replyWithText).toHaveBeenCalledWith(
      formatConfirmationText({ start: lunch.start, end: lunch.end }, "America/New_York"),
      "stan-message",
    );
  });

  it("confirms an all-day save by date only", () => {
    const { result, correspondence } = setup(false);
    act(() => result.current.acceptOfferedTime({ start: lunch.start, end: lunch.end }, null, null, "stan-message"));
    act(() => result.current.meetingCreated(savedEvent({ start: "2099-12-03", end: "2099-12-04", allDay: true })));
    const firstCall = correspondence.replyWithText.mock.calls[0];
    expect(firstCall).toBeDefined();
    if (!firstCall) throw new Error("expected a confirmation reply");
    const text = firstCall[0] as string;
    expect(text).toMatch(/^That time works for me: \w+, December 3, 2099\.$/);
    expect(text).not.toMatch(/\d:\d\d/);
  });

  it("drafts nothing when the event dialog is cancelled", () => {
    const { result, correspondence } = setup(false);
    act(() => result.current.acceptOfferedTime({ start: lunch.start, end: lunch.end }, null, null, "stan-message"));
    expect(result.current.meetingEventDraft).not.toBeNull();
    act(() => result.current.setMeetingEventDraft(null));
    expect(correspondence.replyWithText).not.toHaveBeenCalled();
  });
});
