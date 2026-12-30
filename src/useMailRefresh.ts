import { useCallback, useEffect, useMemo, useRef, useState, type Dispatch, type SetStateAction } from "react";
import type { AccountInboxCounts, RecoveryStatus, SyncStatus } from "./domain";
import type { SyncDiagnosticsActions } from "./settingsPanelTypes";
import { mailClient } from "./data/client";
import { useMailSyncActivity } from "./useMailSyncActivity";
import { createForegroundRefreshController } from "./foregroundRefresh";
import { logBackgroundFailure } from "./errors";
import type { useMailboxThreads } from "./useMailboxThreads";
import { applyAccountDelta } from "./unreadCountDelta";
import { createMailEventCoalescer } from "./mailChange";

export function useAccountInboxCounts(syncStatus: SyncStatus | null, setSyncStatus: Dispatch<SetStateAction<SyncStatus | null>>) {
  const [accountInboxCounts, setAccountInboxCounts] = useState<AccountInboxCounts>({});
  const countRequest = useRef(0);
  const setSyncStatusRef = useRef(setSyncStatus);
  setSyncStatusRef.current = setSyncStatus;
  const syncStatusCoalescer = useRef<ReturnType<typeof createMailEventCoalescer> | null>(null);
  syncStatusCoalescer.current ??= createMailEventCoalescer(() => {
    void mailClient.syncStatus().then(setSyncStatusRef.current).catch(logBackgroundFailure("Sync status refresh"));
  });
  useEffect(() => () => syncStatusCoalescer.current?.cancel(), []);
  const mailSyncActive = useMailSyncActivity(() => syncStatusCoalescer.current?.schedule());
  const checkingMail = mailSyncActive || syncStatus?.state === "syncing";

  const refreshUnreadCounts = useCallback(() => {
    const request = ++countRequest.current;
    void mailClient.listAccountInboxCounts().then((counts) => {
      if (request === countRequest.current) setAccountInboxCounts(counts);
    }).catch(logBackgroundFailure("Account Inbox count refresh"));
  }, []);
  useEffect(refreshUnreadCounts, [refreshUnreadCounts]);
  /** Moves the per-account Inbox totals without a round trip, for changes already painted. */
  const adjustUnreadCounts = useCallback((delta: AccountInboxCounts) => {
    setAccountInboxCounts((current) => applyAccountDelta(current, delta));
  }, []);
  return { accountInboxCounts, checkingMail, refreshUnreadCounts, adjustUnreadCounts };
}

type Options = Pick<ReturnType<typeof useMailboxThreads>, "query" | "loadThreadsRef"> & {
  activeAccountId?: string | null;
  /** Calendar account connected, no mail account: returning to the window must not sync mail. */
  calendarOnly?: boolean;
  setSyncStatus: Dispatch<SetStateAction<SyncStatus | null>>;
  refreshTaskIndicators: () => Promise<void>;
};

export function useMailRefresh({ activeAccountId, query, loadThreadsRef, setSyncStatus, refreshTaskIndicators, calendarOnly }: Options) {
  const [recoveryStatus, setRecoveryStatus] = useState<RecoveryStatus | null>(null);
  useEffect(() => {
    // One-shot: this only ever reflects what happened during this app
    // launch's database open, so there's nothing to refresh later.
    void mailClient.recoveryStatus().then(setRecoveryStatus).catch(logBackgroundFailure("Recovery status check"));
  }, []);
  const syncDiagnostics = useMemo<SyncDiagnosticsActions>(() => ({
    retryFailed: async () => {
      setSyncStatus(await mailClient.retryFailedMutations());
      void mailClient.flushPending().then(setSyncStatus).catch(logBackgroundFailure("Pending mutation flush"));
    },
    dismissProblems: async () => setSyncStatus(await mailClient.dismissSyncProblems()),
    dismissRecovery: () => setRecoveryStatus(null),
  }), [setSyncStatus]);
  const queryRef = useRef(query);
  queryRef.current = query;
  const runRefresh = useCallback((catchUp: boolean, accountId?: string) => {
    setSyncStatus((current) => current ? { ...current, state: "syncing" } : current);
    return mailClient.sync(accountId ? { catchUp, accountId } : { catchUp })
      .then((status) => {
        setSyncStatus(status);
      })
      .catch(async () => {
        try {
          setSyncStatus(await mailClient.syncStatus());
        } catch {
          setSyncStatus((current) => current ? { ...current, state: "error" } : current);
        }
      })
      // A different account may still have completed when another failed.
      // Always repaint from the local cache after an all-account refresh.
      .finally(() => {
        void loadThreadsRef.current(queryRef.current);
        void mailClient.reconcileTasks().catch(logBackgroundFailure("Task reconciliation"));
        void refreshTaskIndicators();
      });
  }, [loadThreadsRef, refreshTaskIndicators, setSyncStatus]);
  // Refresh is the user asking: every account syncs.
  const refreshMail = useCallback(() => { void runRefresh(false); }, [runRefresh]);
  const refreshMailbox = useCallback(() => runRefresh(false, activeAccountId ?? undefined), [activeAccountId, runRefresh]);

  // Returning to the window only catches up; see `MailClient.sync`.
  const catchUpRef = useRef(runRefresh);
  catchUpRef.current = runRefresh;
  const calendarOnlyRef = useRef(calendarOnly);
  calendarOnlyRef.current = calendarOnly;

  useEffect(() => {
    let timer = 0;
    const flushIfInactive = () => {
      window.clearTimeout(timer);
      timer = window.setTimeout(() => {
        if (document.visibilityState === "visible" && document.hasFocus()) return;
        void mailClient.flushPending().then(setSyncStatus).catch(logBackgroundFailure("Pending mutation flush"));
      }, 150);
    };
    const catchUp = createForegroundRefreshController(() => {
      if (!calendarOnlyRef.current) void catchUpRef.current(true);
    });
    const onVisibility = () => {
      if (document.visibilityState === "hidden") {
        catchUp.onBackground();
        flushIfInactive();
      } else {
        catchUp.onForeground();
      }
    };
    const onBlur = () => {
      catchUp.onBackground();
      flushIfInactive();
    };
    const onFocus = () => catchUp.onForeground();
    document.addEventListener("visibilitychange", onVisibility);
    window.addEventListener("blur", onBlur);
    window.addEventListener("focus", onFocus);
    window.addEventListener("pageshow", onFocus);
    return () => {
      window.clearTimeout(timer);
      catchUp.dispose();
      document.removeEventListener("visibilitychange", onVisibility);
      window.removeEventListener("blur", onBlur);
      window.removeEventListener("focus", onFocus);
      window.removeEventListener("pageshow", onFocus);
    };
  }, [setSyncStatus]);

  return { refreshMail, refreshMailbox, recoveryStatus, syncDiagnostics };
}
