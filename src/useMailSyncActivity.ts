import { useEffect, useRef, useState } from "react";
import { mailClient } from "./data/client";
import { listenNativeEvent } from "./nativeEvents";

/** Payload of the backend's `mail-sync-activity` event. */
export type MailSyncActivityEvent = { accountId: string; active: boolean };

/**
 * Whether any account is checking its provider for mail, whether its polling
 * loop, the launch sync, or a manual refresh started it. `onFinished` hears
 * each account's sync ending so the caller can pick up its new status.
 */
export function useMailSyncActivity(onFinished?: (accountId: string) => void): boolean {
  const [activeAccounts, setActiveAccounts] = useState<ReadonlySet<string>>(() => new Set());
  const onFinishedRef = useRef(onFinished);
  onFinishedRef.current = onFinished;

  useEffect(() => {
    if (!("__TAURI_INTERNALS__" in window)) return;
    let disposed = false;
    // Accounts with an event since the snapshot request below went out; the
    // event is newer than whatever the snapshot says about them.
    const reported = new Set<string>();
    const unlisten = listenNativeEvent<unknown>("mail-sync-activity", ({ payload }) => {
      if (typeof payload !== "object" || payload === null) return;
      const candidate = payload as { accountId?: unknown; active?: unknown };
      if (typeof candidate.accountId !== "string" || !candidate.accountId || typeof candidate.active !== "boolean") return;
      const { accountId, active } = candidate as MailSyncActivityEvent;
      reported.add(accountId);
      setActiveAccounts((current) => {
        if (current.has(accountId) === active) return current;
        const next = new Set(current);
        if (active) next.add(accountId);
        else next.delete(accountId);
        return next;
      });
      if (!active) onFinishedRef.current?.(accountId);
    }, {
      task: "Mail sync activity",
      // The launch sync may have started before this listener existed.
      onReady: () => mailClient.mailSyncActivity().then((accountIds) => {
        if (disposed) return;
        const missed = accountIds.filter((accountId) => !reported.has(accountId));
        if (missed.length) setActiveAccounts((current) => new Set([...current, ...missed]));
      }),
    });
    return () => {
      disposed = true;
      unlisten();
    };
  }, []);

  return activeAccounts.size > 0;
}
