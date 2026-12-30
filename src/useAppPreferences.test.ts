import { act, renderHook, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { readAvailabilityPreferences, saveAvailabilityPreferences, SYSTEM_FONT_STACK } from "./settings";
import { useAppPreferences } from "./useAppPreferences";

const { listenMock, pullMock, invokeMock } = vi.hoisted(() => ({
  listenMock: vi.fn(async () => () => {}),
  pullMock: vi.fn(async () => true),
  invokeMock: vi.fn(async () => undefined),
}));
vi.mock("@tauri-apps/api/event", () => ({ listen: listenMock }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: invokeMock }));
vi.mock("./syncedPreferences", () => ({ pullSyncedPreferences: pullMock, queuePortablePreferences: vi.fn() }));

afterEach(() => {
  delete (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
  listenMock.mockClear();
  pullMock.mockClear();
  invokeMock.mockClear();
  localStorage.clear();
  document.documentElement.removeAttribute("data-theme");
  document.documentElement.removeAttribute("data-accent");
  document.documentElement.style.removeProperty("--font-scale");
  document.documentElement.style.removeProperty("--font-family");
});

describe("useAppPreferences", () => {
  it("persists and applies preference updates", () => {
    const { result } = renderHook(() => useAppPreferences());
    expect(result.current.fontFamily).toBe("system");

    act(() => result.current.setTheme("dark"));
    act(() => result.current.setAccent("green"));
    act(() => result.current.setFontScale(140));
    act(() => result.current.setFontFamily("Georgia"));
    act(() => result.current.setEmailMinimumFontSize(18));
    act(() => result.current.setEmailZoom(125));
    act(() => result.current.setAutoReadDelaySeconds(10));
    act(() => result.current.setMarkReadOnArchive(true));
    expect(result.current.markReadOnOpen).toBe(true);
    act(() => result.current.setMarkReadOnOpen(false));
    act(() => result.current.setMarkReadOnTrash(true));
    act(() => result.current.setMarkReadOnSnooze(true));
    act(() => result.current.setAfterTriage("newer"));
    act(() => result.current.setLoadRemoteImages(true));

    expect(result.current.theme).toBe("dark");
    expect(result.current.accent).toBe("green");
    expect(result.current.fontScale).toBe(140);
    expect(result.current.fontFamily).toBe("Georgia");
    expect(result.current.emailMinimumFontSize).toBe(18);
    expect(result.current.emailZoom).toBe(125);
    expect(localStorage.getItem("threestrands.settings.emailZoom")).toBe("125");
    expect(localStorage.getItem("threestrands.settings.emailMinimumFontSize")).toBe("18");
    expect(result.current.autoReadDelaySeconds).toBe(10);
    expect(result.current.markReadOnArchive).toBe(true);
    expect(localStorage.getItem("threestrands.settings.markReadOnArchive")).toBe("true");
    expect(result.current.markReadOnOpen).toBe(false);
    expect(localStorage.getItem("threestrands.settings.markReadOnOpen")).toBe("false");
    expect(result.current.markReadOnTrash).toBe(true);
    expect(result.current.markReadOnSnooze).toBe(true);
    expect(result.current.afterTriage).toBe("newer");
    expect(localStorage.getItem("threestrands.settings.afterTriage")).toBe("newer");
    expect(result.current.loadRemoteImages).toBe(true);
    expect(document.documentElement.dataset.theme).toBe("dark");
    expect(document.documentElement.dataset.accent).toBe("green");
    expect(document.documentElement.style.getPropertyValue("--font-scale")).toBe("1.4");
    expect(document.documentElement.style.getPropertyValue("--font-family")).toBe(`"Georgia", ${SYSTEM_FONT_STACK}`);
    expect(localStorage.getItem("threestrands.accent")).toBe("green");
    expect(localStorage.getItem("threestrands.settings.fontFamily")).toBe("Georgia");
  });

  it("keeps availability preferences stable across syncs that leave them unchanged", async () => {
    (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = {};
    const { result } = renderHook(() => useAppPreferences());
    await waitFor(() => expect(listenMock).toHaveBeenCalled());
    const onSyncStatus = (listenMock.mock.calls[0] as unknown as [string, () => void])[1];
    await waitFor(() => expect(pullMock).toHaveBeenCalledTimes(1));
    const before = result.current.availabilityPreferences;

    // Another preference changed: meeting cards must not see a new object.
    await act(async () => { onSyncStatus(); await Promise.resolve(); });
    expect(pullMock).toHaveBeenCalledTimes(2);
    expect(result.current.availabilityPreferences).toBe(before);

    saveAvailabilityPreferences({ ...readAvailabilityPreferences(), defaultDurationMinutes: before.defaultDurationMinutes + 15 });
    await act(async () => { onSyncStatus(); await Promise.resolve(); });
    expect(result.current.availabilityPreferences).not.toBe(before);
    expect(result.current.availabilityPreferences.defaultDurationMinutes).toBe(before.defaultDurationMinutes + 15);
  });

  it("mirrors the snooze return choice to the native snooze loop on start and on change", async () => {
    (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = {};
    localStorage.setItem("threestrands.settings.snoozeReturnsUnread", "true");
    const { result } = renderHook(() => useAppPreferences());
    await waitFor(() => expect(invokeMock).toHaveBeenCalledWith("set_snooze_returns_unread", { value: true }));
    act(() => result.current.setSnoozeReturnsUnread(false));
    await waitFor(() => expect(invokeMock).toHaveBeenLastCalledWith("set_snooze_returns_unread", { value: false }));
    expect(localStorage.getItem("threestrands.settings.snoozeReturnsUnread")).toBe("false");
  });

  it("reports a rejected sync-status listener instead of an unhandled rejection", async () => {
    (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = {};
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    const reason = new Error("listen failed");
    listenMock.mockRejectedValueOnce(reason);
    const { unmount } = renderHook(() => useAppPreferences());

    await waitFor(() => expect(warn).toHaveBeenCalledWith("replicated-sync-status listener failed:", reason));
    expect(() => unmount()).not.toThrow();
    warn.mockRestore();
  });

  it("does not call native commands outside the desktop app", () => {
    const { result } = renderHook(() => useAppPreferences());
    act(() => result.current.setSnoozeReturnsUnread(true));
    expect(invokeMock).not.toHaveBeenCalled();
  });

  it("gives each account its profile's preferences, the same object until settings change", () => {
    const { result } = renderHook(() => useAppPreferences());
    const church = { id: "church", name: "Church", workingWindows: [{ weekday: 2, start: "18:30", end: "21:00" }], defaultDurationMinutes: 60 };
    act(() => result.current.setAvailabilityProfiles({ ...result.current.availabilityProfiles, otherProfiles: [church], accountDefaults: { "home@example.com": "church" } }));

    const home = result.current.availabilityFor("Home@example.com");
    const shared = result.current.availabilityPreferences;
    expect(home).toEqual({
      timeZone: shared.timeZone,
      slotIncrementMinutes: shared.slotIncrementMinutes,
      workingWindows: church.workingWindows,
      defaultDurationMinutes: 60,
      driveTimeBufferMinutes: shared.driveTimeBufferMinutes,
      minimumNoticeMinutes: shared.minimumNoticeMinutes,
      meetingBreakMinutes: shared.meetingBreakMinutes,
      maxMeetingsPerDay: shared.maxMeetingsPerDay,
    });
    expect(result.current.availabilityFor("work@example.com")).toBe(result.current.availabilityPreferences);
    expect(result.current.availabilityFor(null)).toBe(result.current.availabilityPreferences);

    // An unrelated preference change keeps the object, so meeting cards don't re-check the calendar.
    act(() => result.current.setAutoReadDelaySeconds(5));
    expect(result.current.availabilityFor("home@example.com")).toBe(home);

    // The shared timezone reaches every profile.
    act(() => result.current.setAvailabilityPreferences({ ...result.current.availabilityPreferences, timeZone: "Asia/Tokyo" }));
    expect(result.current.availabilityFor("home@example.com").timeZone).toBe("Asia/Tokyo");
  });

  it("uses a profile chosen for one conversation until that profile is deleted", () => {
    const { result } = renderHook(() => useAppPreferences());
    const church = { id: "church", name: "Church", workingWindows: [{ weekday: 2, start: "18:30", end: "21:00" }], defaultDurationMinutes: 60 };
    act(() => result.current.setAvailabilityProfiles({ ...result.current.availabilityProfiles, otherProfiles: [church] }));

    expect(result.current.availabilityProfileFor("work@example.com", "church")).toBe("church");
    expect(result.current.availabilityFor("work@example.com", "church").workingWindows).toEqual(church.workingWindows);
    // A missing choice, or one naming a deleted profile, falls back to the account's profile.
    expect(result.current.availabilityFor("work@example.com", null)).toBe(result.current.availabilityPreferences);
    act(() => result.current.setAvailabilityProfiles({ ...result.current.availabilityProfiles, otherProfiles: [] }));
    expect(result.current.availabilityProfileFor("work@example.com", "church")).toBe("default");
    expect(result.current.availabilityFor("work@example.com", "church")).toBe(result.current.availabilityPreferences);
  });

  it("adjusts font scale through the shared bounds", () => {
    const { result } = renderHook(() => useAppPreferences());

    act(() => result.current.setFontScale(140));
    act(() => result.current.adjustFontScale(1));
    expect(result.current.fontScale).toBe(140);
    act(() => result.current.adjustFontScale(-1));
    expect(result.current.fontScale).toBe(130);
  });

  it("handles preference sync rejections on mount and status events without unhandled rejections", async () => {
    (window as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__ = {};
    const unhandled = vi.fn();
    window.addEventListener("unhandledrejection", unhandled);
    const warnSpy = vi.spyOn(console, "warn").mockImplementation(() => {});
    pullMock.mockRejectedValueOnce(new Error("bad payload"));
    renderHook(() => useAppPreferences());
    await waitFor(() => expect(listenMock).toHaveBeenCalled());
    const onSyncStatus = (listenMock.mock.calls[0] as unknown as [string, () => void])[1];
    pullMock.mockRejectedValueOnce(new Error("bad payload again"));
    await act(async () => {
      onSyncStatus();
      await new Promise((resolve) => setTimeout(resolve, 0));
    });
    window.removeEventListener("unhandledrejection", unhandled);
    warnSpy.mockRestore();
    expect(unhandled).not.toHaveBeenCalled();
    expect(pullMock).toHaveBeenCalledTimes(2);
  });
});
