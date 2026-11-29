import { act, renderHook } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { AvailabilityCandidate, ThreadDetail } from "./domain";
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
  });
});
