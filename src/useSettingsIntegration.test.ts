import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { mailClient } from "./data/client";
import type { AvailabilityProfiles } from "./domain";
import { readAvailabilityPreferences, readAvailabilityProfiles } from "./settings";
import type { SettingsImportResult } from "./userPreferences";
import { applyExportablePreferences, readExportablePreferences, type ExportablePreferences } from "./userPreferences";
import { useAppPreferences } from "./useAppPreferences";
import { useSettingsIntegration } from "./useSettingsIntegration";

vi.mock("./syncedPreferences", () => ({ pullSyncedPreferences: vi.fn(async () => false), queuePortablePreferences: vi.fn() }));

function setup(overrides: { reconnectAccount?: () => Promise<void>; removeAccount?: () => Promise<{ wasActive: boolean }> } = {}) {
  const loadThreads = vi.fn(async () => {});
  const refreshAccounts = vi.fn(async () => {});
  const refreshSplitInboxes = vi.fn(async () => {});
  const refreshAiAvailability = vi.fn();
  const setSettingsSection = vi.fn();
  const setActiveAccountId = vi.fn();
  const setAuthStatus = vi.fn();
  const rendered = renderHook(() => {
    const preferences = useAppPreferences();
    const integration = useSettingsIntegration({
      mailAccounts: {
        accounts: [], availableAccounts: [], activeAccountId: "me@example.com", authStatus: { configured: true, connected: true },
        addAccount: vi.fn(), removeAccount: overrides.removeAccount ?? vi.fn(async () => ({ wasActive: false })),
        removeAccountEverywhere: vi.fn(),
        reconnectAccount: overrides.reconnectAccount ?? vi.fn(async () => {}),
        setAccountDisplayName: vi.fn(), setAccountNickname: vi.fn(), setAccountColor: vi.fn(), reorderAccounts: vi.fn(),
        setActiveAccountId, refreshAccounts, setAuthStatus,
      } as never,
      preferences,
      mailboxThreads: { loadThreads, query: { mailbox: "inbox" } } as never,
      refreshSplitInboxes, refreshAiAvailability, setSettingsSection,
    });
    return { preferences, integration };
  });
  return { ...rendered, loadThreads, refreshAccounts, refreshSplitInboxes, refreshAiAvailability, setSettingsSection, setActiveAccountId, setAuthStatus };
}

/** An export made before the optional preferences existed. */
function olderExport(): ExportablePreferences {
  const current = readExportablePreferences();
  const {
    showStarredInbox: _a, emailZoom: _b, emailMinimumFontSize: _c, emailTextColors: _d, markReadOnArchive: _e, markReadOnOpen: _f,
    showTotalInboxCount: _total, markReadOnTrash: _g, markReadOnSnooze: _h, snoozeReturnsUnread: _i, afterTriage: _j, availabilityProfiles: _k,
    ...required
  } = current;
  return required as ExportablePreferences;
}

function result(preferences: ExportablePreferences): SettingsImportResult {
  return { preferences, accountCount: 0, splitInboxCount: 0, contactCount: 0, contactGroupCount: 0, senderRuleCount: 0, calendarAccountCount: 0 };
}

beforeEach(() => {
  vi.spyOn(mailClient, "googleAuthStatus").mockResolvedValue({ configured: true, connected: true });
});

afterEach(() => {
  vi.restoreAllMocks();
  localStorage.clear();
});

describe("useSettingsIntegration applyImportedSettings", () => {
  it("applies the same defaults to live state as storage does for an older export", async () => {
    // Start from non-default state so a missing default is visibly applied.
    localStorage.setItem("threestrands.settings.markReadOnOpen", "false");
    localStorage.setItem("threestrands.settings.markReadOnArchive", "true");
    localStorage.setItem("threestrands.settings.showTotalInboxCount", "true");
    const { result: hook } = setup();
    const older = olderExport();
    // What applySettingsImport does before handing the result to the UI.
    applyExportablePreferences(older);
    const stored = readExportablePreferences();
    await act(async () => { await hook.current.integration.applyImportedSettings(result(older)); });

    const p = hook.current.preferences;
    expect({
      showStarredInbox: p.showStarredInbox,
      emailZoom: p.emailZoom,
      emailMinimumFontSize: p.emailMinimumFontSize,
      emailTextColors: p.emailTextColors,
      markReadOnArchive: p.markReadOnArchive,
      markReadOnOpen: p.markReadOnOpen,
      markReadOnTrash: p.markReadOnTrash,
      showTotalInboxCount: p.showTotalInboxCount,
      markReadOnSnooze: p.markReadOnSnooze,
      snoozeReturnsUnread: p.snoozeReturnsUnread,
      afterTriage: p.afterTriage,
      availabilityProfiles: p.availabilityProfiles,
    }).toEqual({
      showStarredInbox: stored.showStarredInbox,
      emailZoom: stored.emailZoom,
      emailMinimumFontSize: stored.emailMinimumFontSize,
      emailTextColors: stored.emailTextColors,
      markReadOnArchive: stored.markReadOnArchive,
      markReadOnOpen: stored.markReadOnOpen,
      markReadOnTrash: stored.markReadOnTrash,
      showTotalInboxCount: stored.showTotalInboxCount,
      markReadOnSnooze: stored.markReadOnSnooze,
      snoozeReturnsUnread: stored.snoozeReturnsUnread,
      afterTriage: stored.afterTriage,
      availabilityProfiles: readAvailabilityProfiles(),
    });
    // A fresh read of storage after the import agrees with live state too.
    expect(readExportablePreferences()).toEqual(stored);
    expect(p.markReadOnOpen).toBe(true);
    expect(p.showTotalInboxCount).toBe(false);
  });

  it("keeps the shared drive-time buffer an older export stored per profile", async () => {
    const base = readExportablePreferences();
    const legacyProfiles = {
      defaultProfile: { id: "default", name: "Default" },
      otherProfiles: [{
        id: "p1", name: "Travel", workingWindows: [{ weekday: 1, start: "09:00", end: "17:00" }],
        defaultDurationMinutes: 30, driveTimeBufferMinutes: 45,
      }],
      accountDefaults: {},
    } as unknown as AvailabilityProfiles;
    // Exports from before the buffer was shared have no such field.
    const { driveTimeBufferMinutes: _buffer, ...withoutBuffer } = base.availabilityPreferences;
    const older: ExportablePreferences = {
      ...base,
      availabilityPreferences: withoutBuffer as ExportablePreferences["availabilityPreferences"],
      availabilityProfiles: legacyProfiles as ExportablePreferences["availabilityProfiles"],
    };
    applyExportablePreferences(older);
    const storedBuffer = readAvailabilityPreferences().driveTimeBufferMinutes;
    expect(storedBuffer).toBe(45);
    const { result: hook } = setup();
    await act(async () => { await hook.current.integration.applyImportedSettings(result(older)); });
    expect(hook.current.preferences.availabilityPreferences.driveTimeBufferMinutes).toBe(storedBuffer);
    expect(readAvailabilityPreferences().driveTimeBufferMinutes).toBe(storedBuffer);
  });

  it("selects the imported account and refreshes accounts, split inboxes, auth and AI", async () => {
    const { result: hook, refreshAccounts, refreshSplitInboxes, refreshAiAvailability, setSettingsSection, setActiveAccountId, setAuthStatus } = setup();
    const imported = { ...readExportablePreferences(), selectedAccountId: "work@example.com" };
    await act(async () => { await hook.current.integration.applyImportedSettings(result(imported)); });
    expect(setActiveAccountId).toHaveBeenCalledWith("work@example.com");
    expect(refreshAccounts).toHaveBeenCalled();
    expect(refreshSplitInboxes).toHaveBeenCalled();
    expect(setAuthStatus).toHaveBeenCalledWith({ configured: true, connected: true });
    expect(refreshAiAvailability).toHaveBeenCalled();
    expect(setSettingsSection).toHaveBeenCalledWith("accounts");
  });
});

describe("useSettingsIntegration account actions", () => {
  it("reloads the mailbox after removing the active account, selecting no thread", async () => {
    const { result: hook, loadThreads } = setup({ removeAccount: async () => ({ wasActive: true }) });
    await act(async () => { await hook.current.integration.mailAccountSettings.remove("me@example.com"); });
    expect(loadThreads).toHaveBeenCalledWith({ mailbox: "inbox" }, null);
  });

  it("keeps the current thread when removing an account that is not active", async () => {
    const { result: hook, loadThreads } = setup();
    await act(async () => { await hook.current.integration.mailAccountSettings.remove("other@example.com"); });
    expect(loadThreads).toHaveBeenCalledWith({ mailbox: "inbox" }, undefined);
  });

  it("reloads the mailbox even when reconnecting fails, and still reports the failure", async () => {
    const { result: hook, loadThreads } = setup({ reconnectAccount: async () => { throw new Error("denied"); } });
    await act(async () => {
      await expect(hook.current.integration.mailAccountSettings.reconnect("me@example.com")).rejects.toThrow("denied");
    });
    expect(loadThreads).toHaveBeenCalledWith({ mailbox: "inbox" });
  });

  it("reloads the mailbox after a successful reconnect", async () => {
    const { result: hook, loadThreads } = setup();
    await act(async () => { await hook.current.integration.mailAccountSettings.reconnect("me@example.com"); });
    expect(loadThreads).toHaveBeenCalledTimes(1);
  });
});
