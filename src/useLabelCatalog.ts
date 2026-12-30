import { useCallback, useEffect, useRef, useState } from "react";
import { listenNativeEvent } from "./nativeEvents";
import type { Account, Label } from "./domain";
import { mailClient } from "./data/client";

/**
 * Pause before each background account's catalog is warmed. Accounts are
 * warmed one at a time, so this is also the gap between consecutive listings.
 */
export const LABEL_WARMUP_STAGGER_MS = 1500;

export function useLabelCatalog(
  accounts: Account[],
  detailAccountId: string | undefined,
  labelTargetAccountId: string | undefined,
  reloadThreads: () => Promise<void>,
  activeAccountId?: string | null,
) {
  // Gmail user-label ids (for example `Label_18`) are only meaningful within
  // an account. Keep the catalogs separate so the same id in two accounts
  // cannot be displayed with the wrong account's label name.
  const [labelsByAccount, setLabelsByAccount] = useState<Record<string, Label[]>>({});
  const requests = useRef(new Map<string, object>());
  useEffect(() => {
    const pending = requests.current;
    return () => { pending.clear(); };
  }, []);

  const refreshLabels = useCallback(async (accountId: string) => {
    const request = {};
    requests.current.set(accountId, request);
    try {
      const accountLabels = await mailClient.listLabels(accountId);
      if (requests.current.get(accountId) !== request) return;
      setLabelsByAccount((catalogs) => ({ ...catalogs, [accountId]: accountLabels }));
    } catch {
      // Keep the last catalog while offline; the next sync or manager open
      // retries without turning a failed listing into a render/fetch loop.
    } finally {
      if (requests.current.get(accountId) === request) requests.current.delete(accountId);
    }
  }, []);

  // Mailbox discovery and label edits emit this. A quiet poll does not.
  useEffect(() => {
    if (!("__TAURI_INTERNALS__" in window)) return;
    return listenNativeEvent<unknown>("labels-changed", (event) => {
      if (typeof event.payload === "string" && event.payload) void refreshLabels(event.payload);
    });
  }, [refreshLabels]);
  useEffect(() => {
    if (labelTargetAccountId) void refreshLabels(labelTargetAccountId);
  }, [labelTargetAccountId, refreshLabels]);

  // The account on screen (and any account a thread or the label manager is
  // using) loads right away, so what the user is looking at never waits
  // behind the others.
  useEffect(() => {
    const priorityAccountIds = new Set(
      [activeAccountId, detailAccountId, labelTargetAccountId].filter(
        (accountId): accountId is string => Boolean(accountId)
          && !labelsByAccount[accountId as string] && !requests.current.has(accountId as string),
      ),
    );
    for (const accountId of priorityAccountIds) void refreshLabels(accountId);
  }, [activeAccountId, detailAccountId, labelTargetAccountId, labelsByAccount, refreshLabels]);

  // Warm every other connected account's label catalog, not just ones whose
  // threads happen to have been opened — otherwise a screen that lists labels
  // across accounts (e.g. the Split Inboxes label picker) can look incomplete
  // simply because that account hasn't been visited yet. They load one at a
  // time, spaced out, so startup does not fire a listing for every account at
  // once while the accounts themselves are still running their first sync.
  const labelsRef = useRef(labelsByAccount);
  useEffect(() => { labelsRef.current = labelsByAccount; }, [labelsByAccount]);
  const accountKey = accounts.map((account) => account.email).join("\n");
  useEffect(() => {
    const pending = requests.current;
    const accountIds = accountKey ? accountKey.split("\n") : [];
    let cancelled = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const needsWarming = (accountId: string) => !labelsRef.current[accountId] && !pending.has(accountId);
    void (async () => {
      for (const accountId of accountIds) {
        if (cancelled) return;
        if (!needsWarming(accountId)) continue;
        await new Promise<void>((resolve) => { timer = setTimeout(resolve, LABEL_WARMUP_STAGGER_MS); });
        // A priority load, or a sync finishing meanwhile, may have done it.
        if (cancelled || !needsWarming(accountId)) continue;
        await refreshLabels(accountId);
      }
    })();
    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  }, [accountKey, refreshLabels]);

  const createLabel = useCallback(async (name: string, folder?: boolean) => {
    if (!labelTargetAccountId) throw new Error("No account selected for this label");
    const label = folder
      ? await mailClient.createLabel(name, labelTargetAccountId, true)
      : await mailClient.createLabel(name, labelTargetAccountId);
    requests.current.delete(labelTargetAccountId);
    setLabelsByAccount((current) => ({ ...current, [labelTargetAccountId]: [...(current[labelTargetAccountId] ?? []).filter((item) => item.id !== label.id), label] }));
    return label;
  }, [labelTargetAccountId]);
  // A native IMAP edit can publish several labels in one transaction. Even
  // an error can carry verified changes from a partial server operation.
  const editAffectsHierarchy = accounts.some((account) =>
    account.email === labelTargetAccountId && account.labelModel === "imapNativeLabels");

  const deleteLabel = useCallback(async (id: string) => {
    if (!labelTargetAccountId) return;
    try {
      await mailClient.deleteLabel(id, labelTargetAccountId);
      requests.current.delete(labelTargetAccountId);
      setLabelsByAccount((current) => ({ ...current, [labelTargetAccountId]: (current[labelTargetAccountId] ?? []).filter((label) => label.id !== id) }));
      await reloadThreads();
    } finally {
      if (editAffectsHierarchy) await refreshLabels(labelTargetAccountId);
    }
  }, [labelTargetAccountId, editAffectsHierarchy, refreshLabels, reloadThreads]);

  const renameLabel = useCallback(async (id: string, name: string) => {
    if (!labelTargetAccountId) return;
    try {
      const updated = await mailClient.updateLabel(id, name, labelTargetAccountId);
      requests.current.delete(labelTargetAccountId);
      setLabelsByAccount((current) => ({ ...current, [labelTargetAccountId]: (current[labelTargetAccountId] ?? []).map((label) => label.id === id ? { ...label, ...updated } : label) }));
    } finally {
      if (editAffectsHierarchy) await refreshLabels(labelTargetAccountId);
    }
  }, [labelTargetAccountId, editAffectsHierarchy, refreshLabels]);
  return { labelsByAccount, createLabel, deleteLabel, renameLabel };
}
