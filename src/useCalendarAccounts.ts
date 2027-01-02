import { CALENDAR_AVAILABILITY_CHANGED } from "./calendarAvailability";
import { useCallback, useEffect, useRef, useState } from "react";
import { clearScheduleCache } from "./calendarScheduleCache";
import { removeSyncedCalendarAccount } from "./replicatedSync";
import { mailClient } from "./data/client";
import type { CalendarAccount, CalendarOption, CalendarProvider } from "./domain";
import { errorMessage, logBackgroundFailure } from "./errors";

/**
 * Owns connected calendar accounts and the per-account calendar selection.
 *
 * `onLastAccountRemoved` lets the caller close calendar-dependent surfaces
 * once no calendar account remains; it should be a stable callback.
 */
export function useCalendarAccounts({ onLastAccountRemoved }: { onLastAccountRemoved?(): void } = {}) {
  const [accounts, setAccounts] = useState<CalendarAccount[]>([]);
  const [accountsLoaded, setAccountsLoaded] = useState(false);
  const [calendars, setCalendars] = useState<CalendarOption[]>([]);
  const [calendarsError, setCalendarsError] = useState<string | null>(null);
  const [calendarFailures, setCalendarFailures] = useState<Record<string, string>>({});
  const [calendarsLoaded, setCalendarsLoaded] = useState(false);

  const accountScope = useRef<string | null>(null);
  const accountsRequest = useRef(0);
  const selectionScope = useRef<string | null>(null);

  const refreshAccounts = useCallback(async () => {
    // Ignore stale responses when account edits trigger overlapping refreshes,
    // mirroring useAccounts: only the latest listing marks accounts loaded.
    const requestId = ++accountsRequest.current;
    try {
      const next = await mailClient.listCalendarAccounts();
      if (requestId === accountsRequest.current) {
        const scope = JSON.stringify(next);
        if (accountScope.current !== scope) clearScheduleCache();
        accountScope.current = scope;
        setAccounts(next);
      }
      return next;
    } finally {
      if (requestId === accountsRequest.current) setAccountsLoaded(true);
    }
  }, []);

  useEffect(() => {
    void refreshAccounts().catch(logBackgroundFailure("Calendar account listing"));
  }, [refreshAccounts]);

  const refreshCalendars = useCallback(async () => {
    try {
      const listing = await mailClient.listCalendarOptions();
      const failures = listing.failures ?? [];
      const failedAccountIds = new Set(failures.map((failure) => failure.accountId));
      const scope = JSON.stringify(listing);
      if (selectionScope.current !== scope) {
        clearScheduleCache();
        window.dispatchEvent(new Event(CALENDAR_AVAILABILITY_CHANGED));
      }
      selectionScope.current = scope;
      // A failed account keeps the calendars it loaded before, so a transient
      // blip does not drop them from the sidebar; successful accounts replace
      // theirs outright.
      setCalendars((current) => failedAccountIds.size === 0
        ? listing.calendars
        : [
          ...current.filter((calendar) => failedAccountIds.has(calendar.accountId)),
          ...listing.calendars.filter((calendar) => !failedAccountIds.has(calendar.accountId)),
        ]);
      setCalendarFailures(Object.fromEntries(failures.map((failure) => [failure.accountId, failure.message])));
      setCalendarsError(null);
      setCalendarsLoaded(true);
      if (failures.some((failure) => failure.needsReconnect)) {
        // The backend marked that account needs_reauth; reload its status so
        // its card offers Reconnect.
        await refreshAccounts().catch(logBackgroundFailure("Calendar account listing"));
      }
      return listing;
    } catch (reason) {
      setCalendarsError(errorMessage(reason));
      throw reason;
    }
  }, [refreshAccounts]);

  // Surfaces outside the Calendar view, such as the inbox-zero agenda, read
  // the selection too, so load it as soon as a calendar is connected rather
  // than waiting for the Calendar view or Settings to ask.
  const hasConnectedAccount = accounts.some((account) => account.status === "connected");
  useEffect(() => {
    if (hasConnectedAccount && !calendarsLoaded) void refreshCalendars().catch(logBackgroundFailure("Calendar listing"));
  }, [hasConnectedAccount, calendarsLoaded, refreshCalendars]);

  const add = useCallback(async (oauthClientId?: string, provider?: CalendarProvider) => {
    await (provider !== undefined
      ? mailClient.addCalendarAccount(oauthClientId, provider)
      : mailClient.addCalendarAccount(oauthClientId));
    clearScheduleCache();
    await refreshAccounts();
    await refreshCalendars();
  }, [refreshAccounts, refreshCalendars]);

  const reconnect = useCallback(async (
    email: string,
    options?: { oauthClientId?: string; useDefaultClient?: boolean },
  ) => {
    await mailClient.reconnectCalendarAccount(email, options);
    clearScheduleCache();
    await refreshAccounts();
    await refreshCalendars();
  }, [refreshAccounts, refreshCalendars]);

  const remove = useCallback(async (email: string) => {
    await mailClient.removeCalendarAccount(email);
    clearScheduleCache();
    const remaining = await refreshAccounts();
    setCalendars((current) => current.filter((calendar) => calendar.accountId !== email));
    setCalendarFailures((current) => {
      if (!(email in current)) return current;
      const next = { ...current };
      delete next[email];
      return next;
    });
    if (remaining.length === 0) onLastAccountRemoved?.();
  }, [onLastAccountRemoved, refreshAccounts]);

  const removeEverywhere = useCallback(async (email: string) => {
    await removeSyncedCalendarAccount(email);
    clearScheduleCache();
    await refreshAccounts();
  }, [refreshAccounts]);

  const reorder = useCallback(async (emails: string[]) => {
    const accountsByEmail = new Map(accounts.map((account) => [account.email, account]));
    const reordered = emails
      .map((email) => accountsByEmail.get(email))
      .filter((account): account is CalendarAccount => account !== undefined);
    if (reordered.length !== accounts.length) return;

    const previous = accounts;
    setAccounts(reordered);
    try {
      await mailClient.reorderCalendarAccounts(emails);
      await refreshAccounts();
    } catch (error) {
      setAccounts(previous);
      throw error;
    }
  }, [accounts, refreshAccounts]);

  const setSelection = useCallback(async (accountId: string, calendarIds: string[]) => {
    const updated = await mailClient.setCalendarSelection(accountId, calendarIds);
    clearScheduleCache();
    setCalendars((current) => [
      ...current.filter((calendar) => calendar.accountId !== accountId),
      ...updated,
    ]);
  }, []);

  const setAvailabilitySelection = useCallback(async (accountId: string, calendarIds: string[]) => {
    const updated = await mailClient.setAvailabilityCalendarSelection(accountId, calendarIds);
    window.dispatchEvent(new Event(CALENDAR_AVAILABILITY_CHANGED));
    setCalendars((current) => [...current.filter((calendar) => calendar.accountId !== accountId), ...updated]);
  }, []);

  return {
    accounts,
    accountsLoaded,
    calendars,
    calendarsError,
    calendarFailures,
    calendarsLoaded,
    refreshAccounts,
    refreshCalendars,
    add,
    reconnect,
    remove,
    removeEverywhere,
    reorder,
    setSelection,
    setAvailabilitySelection,
  };
}
