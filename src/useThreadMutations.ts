import { useCallback, useEffect, useRef, type Dispatch, type SetStateAction } from "react";
import type { CommandResult, MailboxKind } from "./commands";
import { mailClient } from "./data/client";
import type { ConversationSnooze, SenderRule, SyncStatus, Thread, ThreadDetail, TriageEvent } from "./domain";
import { logBackgroundFailure } from "./errors";
import {
  applyMutationTemplate,
  buildThreadMutation,
  describeMutation,
  invertMutationTemplate,
  type MutationTemplate,
} from "./threadMutations";
import type { AfterTriage } from "./settings";
import { SAVED_VIEW_PREFIX } from "./mailViews";
import { STARRED_INBOX_ID } from "./starredInbox";
import { sortByRecency, triageNow } from "./threadPresentation";
import { mailboxDelta, unreadChange, type MailboxUnreadDelta, type UnreadBucket, type UnreadChange } from "./unreadCountDelta";
import { buildTriageDispositionEvent } from "./triage";
import type { useMailboxThreads } from "./useMailboxThreads";
import type { Notice } from "./useNotice";
import type { useTriageSession } from "./useTriageSession";
import { SENDER_RULES_CHANGED } from "./useSenderRules";
import { threadMatchesMessageFilters, type MessageFilterKind } from "./messageFilters";

type ThreadMutationResult = CommandResult & { succeededIds: string[] };

type Options = ReturnType<typeof useTriageSession> & Pick<ReturnType<typeof useMailboxThreads>, "loadThreadsRef" | "queryRef" | "setThreads" | "topUpThreads"> & {
  recordInboxAction?: ReturnType<typeof import("./useInboxRecap").useInboxRecap>["record"];
  onInboxZeroArrival?: () => void;
  threads: Thread[];
  detail: ThreadDetail | null;
  visibleDetail: ThreadDetail | null;
  selectedId: string | null;
  setSelectedId: Dispatch<SetStateAction<string | null>>;
  setDetail: Dispatch<SetStateAction<ThreadDetail | null>>;
  setCheckedIds: Dispatch<SetStateAction<Set<string>>>;
  setSyncStatus: Dispatch<SetStateAction<SyncStatus | null>>;
  setNotice: (notice: Notice | null) => void;
  refreshMailboxUnreadCounts(): void;
  refreshSavedSearchCounts(): void;
  /** Re-reads the per-account Inbox totals; only for changes that cannot be adjusted in place. */
  refreshUnreadCounts(): void;
  /** Moves the per-account Inbox totals by a change the list has already painted. */
  adjustUnreadCounts(delta: UnreadChange["accounts"]): void;
  /** Moves the mailbox tab badges by a change the list has already painted. */
  adjustMailboxUnreadCounts(delta: MailboxUnreadDelta): void;
  mailbox: MailboxKind;
  activeAccountId: string | null;
  activeSplitInboxId: string | null;
  includeArchived: boolean;
  activeMessageFilters?: ReadonlySet<MessageFilterKind>;
  isThreadMailbox: boolean;
  autoReadDelaySeconds: number;
  /** False leaves opened conversations unread until the user marks them. */
  markReadOnOpen?: boolean;
  markReadOnArchive: boolean;
  /** Moving to Trash also marks the conversations read. */
  markReadOnTrash?: boolean;
  /** Which conversation opens after the open one leaves the list. */
  afterTriage?: AfterTriage;
};

/** Applies optimistic mail changes, rollback and undo within the originating view. */
export function useThreadMutations({
  recordInboxAction, onInboxZeroArrival, threads, detail, visibleDetail, selectedId, setSelectedId, setDetail, setThreads, setCheckedIds,
  setSyncStatus, setNotice, mailbox, activeAccountId, activeSplitInboxId, includeArchived, activeMessageFilters,
  isThreadMailbox, autoReadDelaySeconds, markReadOnOpen = true, markReadOnArchive, markReadOnTrash = false, afterTriage = "older", triageSessionRef, recordTriageEvent, loadThreadsRef,
  queryRef, refreshMailboxUnreadCounts, refreshSavedSearchCounts, refreshUnreadCounts, adjustUnreadCounts, adjustMailboxUnreadCounts, topUpThreads,
}: Options) {
  const autoReadSuppressedForId = useRef<string | null>(null);
  // Identifies the thread list on screen, so work that outlives a view switch
  // (a mutation's round trip, a later Undo) can tell whether to touch it.
  const viewKey = JSON.stringify([mailbox, activeAccountId, activeSplitInboxId, includeArchived, queryRef.current, [...(activeMessageFilters ?? [])]]);
  const viewKeyRef = useRef(viewKey);
  viewKeyRef.current = viewKey;

  /**
   * Applies `template` to the conversations. By default only conversations in
   * the loaded list count; `includeUnloaded` also reaches ones the list has
   * not paged in, such as every Inbox conversation from one sender.
   */
  const mutateIds = useCallback(async (ids: string[], template: MutationTemplate, options?: { includeUnloaded?: boolean }): Promise<ThreadMutationResult> => {
    const targetIds = options?.includeUnloaded
      ? [...new Set(ids)]
      : ids.filter((id) => threads.some((thread) => thread.id === id));
    if (targetIds.length === 0) return { succeededIds: [] };
    if (template.kind === "read" && !template.value && selectedId && targetIds.includes(selectedId)) {
      autoReadSuppressedForId.current = selectedId;
    }
    const triageContext: TriageEvent["context"] = mailbox === "inbox" && !includeArchived ? "inbox" : "other";
    const triageEvents = template.kind === "archive" || template.kind === "trash"
      ? new Map(targetIds.map((threadId) => {
          const event = template.value
            ? buildTriageDispositionEvent({
                threadId,
                action: template.kind,
                context: triageContext,
                session: triageSessionRef.current,
                now: triageNow(),
                batch: targetIds.length > 1,
              })
            : {
                threadId,
                kind: "restore" as const,
                context: triageSessionRef.current?.threadId === threadId
                  ? triageSessionRef.current.context
                  : triageContext,
                action: template.kind,
                batch: targetIds.length > 1,
              } satisfies TriageEvent;
          return [threadId, event] as const;
        }))
      : null;
    const previous = new Map(
      threads.filter((thread) => targetIds.includes(thread.id)).map((thread) => [thread.id, thread] as const),
    );
    const markRemovedRead = template.value
      && ((template.kind === "archive" && markReadOnArchive) || (template.kind === "trash" && markReadOnTrash));
    const applyChange = (thread: Thread) => {
      const changed = applyMutationTemplate(thread, template);
      return markRemovedRead ? { ...changed, unread: false } : changed;
    };
    const unreadBefore = new Map([...previous].map(([id, thread]) => [id, thread.unread]));
    const previousDetail = detail && targetIds.includes(detail.thread.id) ? detail : null;
    // The list rows captured above belong to this view; they are only put
    // back while it is still the one on screen.
    const mutationView = viewKey;
    const stillInView = () => viewKeyRef.current === mutationView;
    // Custom splits use the Inbox scope. Starred follows the star across
    // reading and archiving until the user unstars, trashes, or spams it.
    const starredView = mailbox === "split" && activeSplitInboxId === STARRED_INBOX_ID && !queryRef.current.trim();
    const removesFromView = starredView
      ? (template.kind === "star" && !template.value) || ((template.kind === "trash" || template.kind === "spam") && template.value)
      : mailbox === "snoozed"
      ? template.kind === "archive" || template.kind === "trash" || template.kind === "spam"
      : mailbox === "trash"
      ? template.kind === "trash" && !template.value
      : mailbox === "allMail" || mailbox === "sent"
        ? template.kind === "trash" && template.value
        // An all-mail search keeps archived results but, like the backend,
        // never shows Trash or Spam.
        : template.value
            && (template.kind === "trash" || template.kind === "spam"
              || (template.kind === "archive" && !includeArchived));

    // Account counts and unread tab totals follow the rows already painted. Only changes whose effect
    // the client cannot tell (rows not loaded, a snoozed row, a list whose rows
    // belong to no single tab) ask the backend for fresh totals afterwards.
    const query = queryRef.current.trim();
    const bucket: UnreadBucket | null = query ? null
      : mailbox === "inbox" ? { kind: "inbox" }
      : mailbox === "split" && activeSplitInboxId && activeSplitInboxId !== STARRED_INBOX_ID && !activeSplitInboxId.startsWith(SAVED_VIEW_PREFIX)
        ? { kind: "split", splitId: activeSplitInboxId }
        : null;
    const unreadRows = (ids: string[], reverse: boolean) => ids.flatMap((id) => {
      const before = previous.get(id);
      if (!before) return [];
      const after = applyChange(before);
      return [reverse ? [after, before] as const : [before, after] as const];
    });
    const unreadEffect = unreadChange(unreadRows(targetIds, false));
    const tabDelta = mailboxDelta(unreadEffect, bucket);
    const unreadIsExact = unreadEffect.certain && tabDelta !== null && targetIds.every((id) => previous.has(id));
    if (unreadIsExact) {
      adjustUnreadCounts(unreadEffect.accounts);
      adjustMailboxUnreadCounts(tabDelta);
    }

    const clearsInboxOptimistically = mailbox === "inbox" && removesFromView && !query
      && (template.kind === "archive" || template.kind === "trash" || template.kind === "spam")
      && !activeMessageFilters?.size && threads.length > 0 && threads.every((row) => targetIds.includes(row.id));
    if (clearsInboxOptimistically) onInboxZeroArrival?.();

    setThreads((current) => {
      const mapped = current.map((thread) =>
        previous.has(thread.id) ? applyChange(thread) : thread,
      );
      return removesFromView ? mapped.filter((thread) => !targetIds.includes(thread.id)) : mapped;
    });
    setDetail((current) => {
      if (!current || !targetIds.includes(current.thread.id)) return current;
      const messages = template.kind === "read" || markRemovedRead
        ? current.messages.map((message, index) => ({
            ...message,
            unread: markRemovedRead || template.value ? false : index === current.messages.length - 1,
          }))
        : current.messages;
      return { ...current, thread: applyChange(current.thread), messages };
    });

    if (removesFromView && selectedId && targetIds.includes(selectedId)) {
      const currentIndex = threads.findIndex((thread) => thread.id === selectedId);
      const remaining = threads.filter((thread) => !targetIds.includes(thread.id));
      // The list runs newest first: the conversation that slides into the
      // removed row is the next older one, and the row above is newer. At
      // either end, fall back to the neighbor that exists.
      const nextIndex = afterTriage === "newer"
        ? (currentIndex > 0 ? currentIndex - 1 : 0)
        : Math.min(currentIndex, remaining.length - 1);
      setSelectedId(afterTriage === "list" ? null : remaining[nextIndex]?.id ?? null);
    }

    if (removesFromView) {
      setCheckedIds((current) => {
        if (current.size === 0) return current;
        const next = new Set(current);
        targetIds.forEach((id) => next.delete(id));
        return next.size === current.size ? current : next;
      });
    }

    let failedIds: string[] = [];
    let snoozesBefore: ConversationSnooze[] = [];
    // Mark Spam blocks the senders; Undo removes the blocks it added.
    let createdBlockIds: string[] = [];
    // Not spam unblocks the senders; Undo puts those exact blocks back.
    let removedBlocks: SenderRule[] = [];
    try {
      const changesLocation = template.kind === "archive" || template.kind === "trash" || template.kind === "spam"
        || (template.kind === "label" && ["INBOX", "TRASH", "SPAM"].includes(template.labelId));
      if (changesLocation && [...previous.values()].some((thread) => thread.snoozedUntil)) {
        snoozesBefore = (await mailClient.listSnoozeRecords()).filter((record) => targetIds.includes(record.id) && record.state === "active");
      }
      if (markRemovedRead && options?.includeUnloaded) {
        await Promise.all(targetIds.filter((id) => !previous.has(id)).map(async (id) => {
          const snapshot = await mailClient.getThread(id);
          unreadBefore.set(id, snapshot.thread.unread);
        }));
      }
      const outcome = await mailClient.mutateThreads(targetIds.flatMap((id) => [
        ...(markRemovedRead ? [buildThreadMutation(id, { kind: "read", value: true })] : []),
        buildThreadMutation(id, template),
      ]));
      createdBlockIds = outcome?.createdBlockIds ?? [];
      removedBlocks = outcome?.removedBlocks ?? [];
      if (outcome?.blocksChanged) window.dispatchEvent(new Event(SENDER_RULES_CHANGED));
    } catch {
      failedIds = targetIds;
    }
    if (!unreadIsExact) {
      refreshUnreadCounts();
      refreshMailboxUnreadCounts();
    } else if (failedIds.length > 0) {
      const undone = unreadChange(unreadRows(failedIds, true));
      const undoneTabs = mailboxDelta(undone, bucket);
      adjustUnreadCounts(undone.accounts);
      if (undoneTabs && stillInView()) adjustMailboxUnreadCounts(undoneTabs);
    } else if (template.kind === "read" || template.kind === "star") {
      refreshSavedSearchCounts();
    } else {
      // Leaving the inbox may also change other rule-based splits that
      // include the same conversation. Recount after the mutation commits.
      refreshMailboxUnreadCounts();
    }
    const succeededIds = targetIds.filter((id) => !failedIds.includes(id));

    if (triageEvents) {
      succeededIds.forEach((id) => {
        const event = triageEvents.get(id);
        if (event) recordTriageEvent(event);
      });
    }

    if (failedIds.length > 0 && stillInView()) {
      setThreads((current) => {
        const restored = failedIds
          .map((id) => previous.get(id))
          .filter((thread): thread is Thread => Boolean(thread));
        return sortByRecency([...current.filter((thread) => !failedIds.includes(thread.id)), ...restored]);
      });
    }
    if (failedIds.length > 0 && previousDetail && failedIds.includes(previousDetail.thread.id)) setDetail(previousDetail);

    // In the same view, keep the optimistic removal and only fetch the tail
    // slice if the list fell below one page while more results remain. If the
    // user switched mailbox or account during the round trip, reload the view
    // now on screen.
    const removesFromFilters = activeMessageFilters?.size && succeededIds.some((id) => {
      const thread = previous.get(id);
      return thread && threadMatchesMessageFilters(thread, activeMessageFilters)
        && !threadMatchesMessageFilters(applyChange(thread), activeMessageFilters);
    });
    if ((removesFromView || removesFromFilters) && succeededIds.length > 0) {
      if (stillInView()) {
        void topUpThreads().catch(logBackgroundFailure("Thread list top-up"));
      } else {
        await loadThreadsRef.current(queryRef.current);
      }
    }
    if (document.visibilityState !== "visible" || !document.hasFocus()) {
      void mailClient.flushPending().then(setSyncStatus).catch(logBackgroundFailure("Pending mutation flush"));
    }

    if (succeededIds.length === 0) {
      setNotice({ message: "Change could not be saved" });
      return { succeededIds };
    }

    const undoRecap = mailbox === "inbox" && removesFromView && !query
      && (template.kind === "archive" || template.kind === "trash" || template.kind === "spam")
      ? recordInboxAction?.(
          succeededIds.flatMap(id => previous.get(id)?.accountId ?? []),
          template.kind,
          !clearsInboxOptimistically && stillInView() && !activeMessageFilters?.size && threads.length > 0 && threads.every(row => succeededIds.includes(row.id)),
        )
      : undefined;
    const labelName = template.kind === "label" ? template.labelName : undefined;
    const unblocked = [...new Set(removedBlocks.map((rule) => rule.matchValue))];
    const definite = describeMutation(template, succeededIds.length, labelName)
      + (template.kind === "spam" && !template.value && unblocked.length > 0
        ? ` · Unblocked ${unblocked.length === 1 ? unblocked[0] : `${unblocked.length} senders`}`
        : "");
    const singleToggle = (template.kind === "star" || template.kind === "read")
      && succeededIds.length === 1 && failedIds.length === 0;
    const message = singleToggle
      ? undefined
      : failedIds.length > 0
        ? `${definite} — ${failedIds.length} could not be saved`
        : definite;
    const undoTemplate = invertMutationTemplate(template);
    let restoreEventsRecorded = false;

    return {
      succeededIds,
      message,
      undoKind: template.kind === "archive" && template.value ? "archive" : undefined,
      undoAction: async () => {
        // Undo can be retried after a partial failure: every step below
        // is safe to repeat, and restore events are recorded only once.
        // Undo can come long after the change, from another mailbox or
        // account. The server-side undo always runs, but the optimistic
        // restore and reselection only apply to the view it was made in.
        if (stillInView()) {
          setThreads((current) => {
            const restored = succeededIds
              .map((id) => previous.get(id))
              .filter((thread): thread is Thread => Boolean(thread));
            return sortByRecency([...current.filter((thread) => !succeededIds.includes(thread.id)), ...restored]);
          });
          const onlySucceeded = succeededIds[0];
          if (removesFromView && succeededIds.length === 1 && onlySucceeded !== undefined) setSelectedId(onlySucceeded);
        }
        const undoMutations = succeededIds.flatMap((id) => [
          buildThreadMutation(id, undoTemplate),
          ...(markRemovedRead && unreadBefore.get(id)
            ? [buildThreadMutation(id, { kind: "read", value: false })] : []),
        ]);
        if (template.kind === "spam" && template.value) {
          // Senders blocked before this Mark Spam stay blocked.
          const outcome = await mailClient.mutateThreads(undoMutations, { undoBlocks: createdBlockIds });
          if (outcome?.blocksChanged) window.dispatchEvent(new Event(SENDER_RULES_CHANGED));
        } else if (template.kind === "spam") {
          // Not spam: marking spam again must not add a fresh block.
          const outcome = await mailClient.mutateThreads(undoMutations, { restoreBlocks: removedBlocks });
          if (outcome?.blocksChanged) window.dispatchEvent(new Event(SENDER_RULES_CHANGED));
        } else {
          await mailClient.mutateThreads(undoMutations);
        }
        undoRecap?.();
        const restore = snoozesBefore.filter((record) => succeededIds.includes(record.id));
        if (restore.length) await mailClient.restoreSnoozes(restore, [...previous.values()].filter((thread) => thread.archived).map((thread) => thread.id));
        if (triageEvents && !restoreEventsRecorded) {
          restoreEventsRecorded = true;
          succeededIds.forEach((id) => {
            const event = triageEvents.get(id);
            if (!event || event.kind !== "disposition") return;
            recordTriageEvent({
              threadId: id,
              kind: "restore",
              context: event.context,
              action: event.action,
              batch: event.batch,
            });
          });
        }
        await loadThreadsRef.current(queryRef.current);
      },
    };
  }, [
    selectedId, mailbox, activeSplitInboxId, includeArchived, activeMessageFilters, threads, detail, viewKey, setThreads, setDetail,
    triageSessionRef, setSelectedId, setCheckedIds, recordTriageEvent, loadThreadsRef, queryRef,
    setSyncStatus, setNotice, refreshMailboxUnreadCounts, refreshSavedSearchCounts, refreshUnreadCounts, adjustUnreadCounts,
    recordInboxAction, onInboxZeroArrival, adjustMailboxUnreadCounts, topUpThreads, markReadOnArchive, markReadOnTrash, afterTriage,
  ]);

  const selected = threads.find((thread) => thread.id === selectedId);
  const mutateIdsRef = useRef(mutateIds);
  mutateIdsRef.current = mutateIds;

  // Explicitly marking the open thread unread suppresses auto-read until the
  // selection changes. The timer itself is not recorded here, so changing the
  // configured delay can cancel and reschedule it with the new duration.
  useEffect(() => {
    autoReadSuppressedForId.current = null;
  }, [selectedId]);

  useEffect(() => {
    if (
      !markReadOnOpen
      || !selectedId
      || visibleDetail?.thread.id !== selectedId
      || !isThreadMailbox
      || autoReadSuppressedForId.current === selectedId
    ) return;
    if (!selected?.unread) return;

    const timer = window.setTimeout(() => {
      void mutateIdsRef.current([selectedId], { kind: "read", value: true });
    }, autoReadDelaySeconds * 1000);
    return () => window.clearTimeout(timer);
  }, [autoReadDelaySeconds, isThreadMailbox, markReadOnOpen, selected?.unread, selectedId, visibleDetail?.thread.id]);

  return mutateIds;
}
