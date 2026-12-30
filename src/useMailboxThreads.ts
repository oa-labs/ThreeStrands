import type { SavedSearch } from "./savedSearches";
import { SAVED_VIEW_PREFIX } from "./mailViews";
import { useCallback, useEffect, useMemo, useRef, useState, type Dispatch, type SetStateAction } from "react";
import { listenNativeEvent } from "./nativeEvents";
import type { MailboxKind } from "./commands";
import {
  mailChangeAffectsMailbox,
  mailChangeAffectsMailboxUnreadCounts,
  mailChangeAffectsUnreadCounts,
  createMailEventCoalescer,
  mergeMailChanged,
  normalizeMailChanged,
  type MailChangedEvent,
} from "./mailChange";
import type { SearchReport, Thread } from "./domain";
import { mailClient } from "./data/client";
import { searchStatusMessage } from "./searchStatusCopy";
import { errorMessage, logBackgroundFailure } from "./errors";
import { STARRED_INBOX_ID } from "./starredInbox";
import { filterThreadsByMessageFilters, type MessageFilterKind } from "./messageFilters";

/** Rows per page of a mailbox or search; a loaded list shorter than this with more behind it is short. */
export const SEARCH_PAGE_SIZE = 50;
// While a Gmail backfill scan is running, matches land in the local cache
// incrementally (see sync.rs's flushed ingest_threads batches), so poll
// local search at this cadence rather than waiting for the whole scan to
// finish before a match becomes visible.
export const REMOTE_SEARCH_POLL_MS = 1200;
/** Rejection reason for a cancelled remote search; never surfaced as an error. */
const REMOTE_SEARCH_CANCELLED = Symbol("remote search cancelled");

function toSearchPage(threads: Thread[]) {
  return { threads: threads.slice(0, SEARCH_PAGE_SIZE), hasMore: threads.length > SEARCH_PAGE_SIZE };
}
// Local search already runs on SearchField's short typing debounce. A server
// search costs a provider round trip per query, so it waits for a longer
// pause after the local results land instead of firing on every word.
export const REMOTE_SEARCH_DELAY_MS = 600;

type Options = {
  savedSearch?: SavedSearch | null;
  activeMessageFilters?: ReadonlySet<MessageFilterKind>;
  activeAccountId: string | null;
  mailbox: MailboxKind;
  activeSplitInboxId: string | null;
  preserveSelectionRef?: { current: boolean };
  setSelectedId: Dispatch<SetStateAction<string | null>>;
  refreshUnreadCounts: () => void;
  refreshMailboxUnreadCounts: () => void;
};

/** Owns mailbox pages and local/remote search, including stale-response guards. */
export function useMailboxThreads({
  activeAccountId, mailbox, activeSplitInboxId, setSelectedId, refreshUnreadCounts,
  refreshMailboxUnreadCounts, savedSearch, preserveSelectionRef, activeMessageFilters,
}: Options) {
  const savedQuery = savedSearch?.query ?? "";
  const savedInboxOnly = savedSearch?.inboxOnly ?? false;
  const filterArgs = useMemo<[MessageFilterKind[]] | []>(() =>
    activeMessageFilters?.size ? [[...activeMessageFilters]] : [], [activeMessageFilters]);
  const [threads, setThreads] = useState<Thread[]>([]);
  const [query, setQuery] = useState("");
  const queryRef = useRef(query);
  queryRef.current = query;
  const [searchOpen, setSearchOpen] = useState(false);
  // Search covers all mail (minus Trash and Spam) unless the user narrows it
  // to the inbox. `includeArchived` is derived so an empty search box still
  // reads as the plain inbox to triage and mutation code.
  const [inboxOnly, setInboxOnly] = useState(false);
  const includeArchived = Boolean(query.trim() || savedQuery) && !(query.trim() ? inboxOnly : savedInboxOnly);
  const [remoteSearchState, setRemoteSearchState] = useState<"idle" | "searching" | "error">("idle");
  // Phase 5 run 5: the ONE quiet status line for the current search (a partial,
  // skipped, or no-matches outcome worded in `searchStatusCopy`), or null when
  // there is nothing to say. Cleared whenever the query, account, or "include
  // archived" changes — never carried from an earlier search.
  const [searchStatus, setSearchStatus] = useState<string | null>(null);
  const [hasMoreResults, setHasMoreResults] = useState(false);
  // The latest list and paging flag, for work that outlives the render that
  // started it (a triage action's round trip, then a tail top-up).
  const threadsRef = useRef(threads);
  // Optimistic read/star changes can hide a row before the backend confirms
  // it. Page offsets count rows that still match the current criteria.
  threadsRef.current = activeMessageFilters
    ? filterThreadsByMessageFilters(threads, activeMessageFilters)
    : threads;
  const hasMoreResultsRef = useRef(hasMoreResults);
  hasMoreResultsRef.current = hasMoreResults;
  const [loading, setLoading] = useState(true);
  const [mailboxError, setMailboxError] = useState("");
  const threadsRequest = useRef(0);
  const contextOpenedThreadRef = useRef<string | null>(null);
  const loadingMore = useRef(false);
  const [loadingMoreState, setLoadingMoreState] = useState(false);
  const remoteSearchKeyRef = useRef<string | null>(null);
  const remoteSearchRequestRef = useRef(0);
  const remoteSearchPromiseRef = useRef<Promise<SearchReport> | null>(null);
  const remoteSearchInFlightRef = useRef(false);
  const remoteSearchTimerRef = useRef<number | null>(null);
  const remoteSearchPollRef = useRef<number | null>(null);
  const remoteSearchRejectRef = useRef<((reason: unknown) => void) | null>(null);
  const stopRemoteSearch = useCallback(() => {
    if (remoteSearchTimerRef.current !== null) {
      window.clearTimeout(remoteSearchTimerRef.current);
      remoteSearchTimerRef.current = null;
    }
    if (remoteSearchPollRef.current !== null) {
      window.clearInterval(remoteSearchPollRef.current);
      remoteSearchPollRef.current = null;
    }
    // Invalidate in-flight polls and attached refreshes before settling the
    // promise, so none of them can repaint a cancelled or unmounted search.
    remoteSearchKeyRef.current = null;
    remoteSearchRequestRef.current += 1;
    remoteSearchPromiseRef.current = null;
    remoteSearchInFlightRef.current = false;
    const rejectPending = remoteSearchRejectRef.current;
    remoteSearchRejectRef.current = null;
    rejectPending?.(REMOTE_SEARCH_CANCELLED);
  }, []);
  const cancelRemoteSearch = useCallback(() => {
    stopRemoteSearch();
    setRemoteSearchState("idle");
    setSearchStatus(null);
  }, [stopRemoteSearch]);
  const fetchMailboxPage = useCallback((box: MailboxKind, accountId: string | undefined, offset: number, filters: readonly [MessageFilterKind[]] | readonly [] = filterArgs) => {
    if (box === "snoozed") return mailClient.listSnoozedPage(accountId, offset, SEARCH_PAGE_SIZE, ...filters);
    if (box === "allMail") return mailClient.listAllMailPage(accountId, offset, SEARCH_PAGE_SIZE, ...filters);
    if (box === "sent") return mailClient.listSentPage(accountId, offset, SEARCH_PAGE_SIZE, ...filters);
    if (box === "trash") return mailClient.listTrashPage(accountId, offset, SEARCH_PAGE_SIZE, ...filters);
    if (box === "split" && activeSplitInboxId) {
      if (activeSplitInboxId.startsWith(SAVED_VIEW_PREFIX)) return Promise.resolve({ threads: [], hasMore: false });
      if (activeSplitInboxId === STARRED_INBOX_ID) return mailClient.listStarredPage(accountId, offset, SEARCH_PAGE_SIZE, ...filters);
      return mailClient.listSplitInboxPage(activeSplitInboxId, offset, SEARCH_PAGE_SIZE, ...filters);
    }
    return mailClient.listThreadsPage(accountId, offset, SEARCH_PAGE_SIZE, ...filters);
  }, [activeSplitInboxId, filterArgs]);

  /**
   * Reloads the visible page and, by default, the unread badges, since most
   * callers changed mail themselves. The background-event flush passes
   * `refreshCounts: false` because it refreshes only the badges its event
   * touched.
   */
  const loadThreads = useCallback(async (
    search: string,
    accountOverride?: string | null,
    mailboxOverride?: MailboxKind,
    { refreshCounts = true }: { refreshCounts?: boolean } = {},
  ) => {
    const requestId = ++threadsRequest.current;
    const box = mailboxOverride ?? mailbox;
    if (box === "drafts" || box === "outbox" || (box === "split" && !activeSplitInboxId)) {
      setThreads([]);
      setSelectedId(null);
      setHasMoreResults(false);
      setMailboxError("");
      return;
    }
    setMailboxError("");
    // A reload that explicitly leaves this tab/account must not carry its
    // saved criteria into a broader scope (for example after account removal).
    const withinSavedScope = box === "split" && (accountOverride === undefined || accountOverride === activeAccountId);
    const effectiveSearch = savedQuery && !withinSavedScope ? "" : search;
    const trimmed = (effectiveSearch || (withinSavedScope ? savedQuery : "")).trim();
    const accountId = (accountOverride !== undefined ? accountOverride : activeAccountId) ?? undefined;
    const searchableMailbox = box === "inbox" || box === "split";
    const searchAllMail = effectiveSearch.trim() ? !inboxOnly : !(withinSavedScope && savedInboxOnly);
    const filters = savedQuery && !withinSavedScope ? [] as const : filterArgs;
    if (!searchableMailbox || !trimmed || !searchAllMail) cancelRemoteSearch();
    const commitPage = (page: { threads: Thread[]; hasMore: boolean }) => {
      if (requestId !== threadsRequest.current) return false;
      setMailboxError("");
      setThreads(page.threads);
      setHasMoreResults(page.hasMore);
      if (refreshCounts) {
        refreshUnreadCounts();
        refreshMailboxUnreadCounts();
      }
      // An automatic selection change closes an inline reply. The list can
      // still refresh while the user keeps editing the current conversation.
      if (!preserveSelectionRef?.current) {
        setSelectedId((current) =>
          current && (page.threads.some((thread) => thread.id === current) || contextOpenedThreadRef.current === current)
            ? current
            : (page.threads[0]?.id ?? null),
        );
      }
      return true;
    };
    try {
      if ((box === "inbox" || box === "split") && trimmed) {
        const searchRequest = {
          query: trimmed,
          limit: SEARCH_PAGE_SIZE + 1,
          includeArchived: searchAllMail,
        };
        const searchPage = () => mailClient.searchThreads(searchRequest, accountId, ...filters).then(toSearchPage);
        const localPage = await searchPage();
        if (!commitPage(localPage)) return;

        // Use the existing provider attachment operator. Put it first so an
        // unfinished quote in the user's text cannot consume the operator.
        const remoteQuery = filters[0]?.includes("hasAttachments") ? `has:attachment ${trimmed}` : trimmed;
        const remoteSearchKey = JSON.stringify([accountId, remoteQuery]);
        if (searchAllMail && remoteSearchKeyRef.current !== remoteSearchKey) {
          stopRemoteSearch();
          remoteSearchKeyRef.current = remoteSearchKey;
          const remoteRequestId = ++remoteSearchRequestRef.current;
          remoteSearchInFlightRef.current = true;
          setRemoteSearchState("searching");
          let pollSequence = 0;
          const clearPoll = () => {
            if (remoteRequestId !== remoteSearchRequestRef.current) return;
            if (remoteSearchPollRef.current !== null) {
              window.clearInterval(remoteSearchPollRef.current);
              remoteSearchPollRef.current = null;
            }
          };
          const pollForRemoteMatches = () => {
            if (remoteRequestId !== remoteSearchRequestRef.current) return;
            const pollId = ++pollSequence;
            void searchPage().then((polled) => {
              // Only the newest poll may commit: a slower earlier poll must
              // not overwrite fresher matches when polls overlap.
              if (pollId !== pollSequence || remoteRequestId !== remoteSearchRequestRef.current || requestId !== threadsRequest.current) return;
              commitPage(polled);
            }).catch((reason) => {
              if (remoteRequestId === remoteSearchRequestRef.current) logBackgroundFailure("Remote search polling")(reason);
            });
          };
          // The promise is published now so a reload during the pause (a sync
          // landing, say) attaches to it below; the provider request itself
          // starts only once the query has held still. Cancelling settles it
          // with REMOTE_SEARCH_CANCELLED so attached refreshes never hang.
          const backfillPromise = new Promise<SearchReport>((resolve, reject) => {
            remoteSearchRejectRef.current = reject;
            remoteSearchTimerRef.current = window.setTimeout(() => {
              remoteSearchTimerRef.current = null;
              if (remoteRequestId !== remoteSearchRequestRef.current) {
                reject(REMOTE_SEARCH_CANCELLED);
                return;
              }
              remoteSearchPollRef.current = window.setInterval(pollForRemoteMatches, REMOTE_SEARCH_POLL_MS);
              mailClient.backfillSearchThreads(remoteQuery, accountId).then(resolve, reject);
            }, REMOTE_SEARCH_DELAY_MS);
          });
          remoteSearchPromiseRef.current = backfillPromise;
          void backfillPromise
            .then(async (report) => {
              clearPoll();
              if (remoteSearchPromiseRef.current === backfillPromise) remoteSearchRejectRef.current = null;
              if (remoteRequestId !== remoteSearchRequestRef.current) return;
              const refreshed = await searchPage();
              // The remoteRequestId guard also covers the REPORT: a stale
              // result from an earlier query (its id already superseded) never
              // sets the status line for the current one.
              if (remoteRequestId !== remoteSearchRequestRef.current) return;
              remoteSearchInFlightRef.current = false;
              if (requestId === threadsRequest.current) {
                commitPage(refreshed);
                setRemoteSearchState("idle");
                setSearchStatus(searchStatusMessage(report, refreshed.threads.length === 0));
              }
            })
            .catch((reason) => {
              clearPoll();
              if (remoteSearchPromiseRef.current === backfillPromise) remoteSearchRejectRef.current = null;
              if (reason === REMOTE_SEARCH_CANCELLED) return;
              // Gmail-backed search is an enhancement to the local result,
              // not a reason to make search fail while offline.
              if (remoteSearchKeyRef.current === remoteSearchKey && remoteRequestId === remoteSearchRequestRef.current) {
                remoteSearchInFlightRef.current = false;
                remoteSearchKeyRef.current = null;
                setRemoteSearchState("error");
                setSearchStatus(null);
              }
            });
        } else if (searchAllMail && remoteSearchKeyRef.current === remoteSearchKey && remoteSearchInFlightRef.current) {
          const remoteRequestId = remoteSearchRequestRef.current;
          const remotePromise = remoteSearchPromiseRef.current;
          if (remotePromise) {
            void remotePromise.then(async (report) => {
              if (requestId !== threadsRequest.current || remoteRequestId !== remoteSearchRequestRef.current) return;
              const refreshed = await searchPage();
              if (requestId !== threadsRequest.current || remoteRequestId !== remoteSearchRequestRef.current) return;
              commitPage(refreshed);
              remoteSearchInFlightRef.current = false;
              setRemoteSearchState("idle");
              setSearchStatus(searchStatusMessage(report, refreshed.threads.length === 0));
            }).catch((reason) => {
              if (reason !== REMOTE_SEARCH_CANCELLED) logBackgroundFailure("Remote search refresh")(reason);
            });
          }
        }
        return;
      }

      const page = await fetchMailboxPage(box, accountId, 0, filters);
      commitPage(page);
    } catch (error) {
      if (requestId !== threadsRequest.current) return;
      setMailboxError(errorMessage(error));
    }
  }, [
    mailbox, activeSplitInboxId, activeAccountId, inboxOnly, savedQuery, savedInboxOnly, setSelectedId,
    refreshUnreadCounts, refreshMailboxUnreadCounts, fetchMailboxPage, cancelRemoteSearch, stopRemoteSearch, preserveSelectionRef, filterArgs,
  ]);

  // Sync round trips can outlive a mailbox/split-inbox switch. Reading
  // loadThreads through a ref at resolution time (rather than closing over
  // whichever instance existed when the sync started) keeps a slow sync from
  // repainting the thread list for a view the user has since navigated away
  // from, even though the header already reflects the new view.
  const loadThreadsRef = useRef(loadThreads);
  loadThreadsRef.current = loadThreads;
  const mailboxRef = useRef(mailbox);
  mailboxRef.current = mailbox;
  const activeAccountIdRef = useRef(activeAccountId);
  activeAccountIdRef.current = activeAccountId;
  const refreshUnreadCountsRef = useRef(refreshUnreadCounts);
  refreshUnreadCountsRef.current = refreshUnreadCounts;
  const refreshMailboxUnreadCountsRef = useRef(refreshMailboxUnreadCounts);
  refreshMailboxUnreadCountsRef.current = refreshMailboxUnreadCounts;
  // Views that list archived threads: Starred, and an Inbox or split search
  // over all mail. Mirrors how loadThreads picks its scope.
  const searchTerm = query.trim() || (mailbox === "split" ? savedQuery.trim() : "");
  const searchesAllMail = query.trim() ? !inboxOnly : !(mailbox === "split" && savedInboxOnly);
  const includesArchivedRef = useRef(false);
  includesArchivedRef.current =
    (mailbox === "split" && activeSplitInboxId === STARRED_INBOX_ID)
    || ((mailbox === "inbox" || mailbox === "split") && Boolean(searchTerm) && searchesAllMail);
  // Background accounts keep polling while a different account is on screen.
  // A burst of folder batches collapses into one refresh, and a Sent or All
  // Mail commit does not reload the Inbox the user is reading.
  useEffect(() => {
    if (!("__TAURI_INTERNALS__" in window)) return;
    const pending = new Map<string, MailChangedEvent>();
    const flush = () => {
      const batch = [...pending.values()];
      pending.clear();
      if (batch.some(mailChangeAffectsUnreadCounts)) refreshUnreadCountsRef.current();
      if (batch.some(mailChangeAffectsMailboxUnreadCounts)) refreshMailboxUnreadCountsRef.current();
      const active = activeAccountIdRef.current;
      const box = mailboxRef.current;
      const includesArchived = includesArchivedRef.current;
      if (batch.some((change) => (active === null || change.accountId === active) && mailChangeAffectsMailbox(change, box, { includesArchived }))) {
        void loadThreadsRef.current(queryRef.current, undefined, undefined, { refreshCounts: false });
      }
    };
    const coalescer = createMailEventCoalescer(flush);
    const unlisten = listenNativeEvent<unknown>("unread-counts-changed", (event) => {
      const change = normalizeMailChanged(event.payload);
      if (!change) return;
      const previous = pending.get(change.accountId);
      pending.set(change.accountId, previous ? mergeMailChanged(previous, change) : change);
      coalescer.schedule();
    });
    return () => {
      coalescer.cancel();
      unlisten();
    };
  }, []);

  const loadMoreResults = useCallback(async () => {
    const trimmed = (mailbox === "inbox" || mailbox === "split") ? (query || savedQuery).trim() : "";
    if ((mailbox === "drafts" || mailbox === "outbox") || loadingMore.current) return;
    if (mailbox === "split" && !activeSplitInboxId) return;
    loadingMore.current = true;
    setLoadingMoreState(true);
    const requestId = threadsRequest.current;
    try {
      const accountId = activeAccountId ?? undefined;
      const page = trimmed
        ? await mailClient.searchThreads({
            query: trimmed,
            limit: SEARCH_PAGE_SIZE + 1,
            offset: threadsRef.current.length,
            includeArchived,
          }, accountId, ...filterArgs).then(toSearchPage)
        : await fetchMailboxPage(mailbox, accountId, threadsRef.current.length);
      if (requestId !== threadsRequest.current) return;
      setThreads((current) => {
        const loaded = new Set(current.map((thread) => thread.id));
        return [...current, ...page.threads.filter((thread) => !loaded.has(thread.id))];
      });
      setHasMoreResults(page.hasMore);
    } catch (error) {
      if (requestId === threadsRequest.current) {
        setMailboxError(errorMessage(error));
      }
    } finally {
      loadingMore.current = false;
      setLoadingMoreState(false);
    }
  }, [query, includeArchived, activeAccountId, mailbox, activeSplitInboxId, savedQuery, fetchMailboxPage, filterArgs]);

  // After triage removes rows, the list stays as painted unless it fell below
  // one page with more behind it. Then only the slice after the loaded rows
  // is fetched, so the list neither jumps nor re-reads what is already there.
  const loadMoreResultsRef = useRef(loadMoreResults);
  loadMoreResultsRef.current = loadMoreResults;
  const topUpThreads = useCallback(async () => {
    if (threadsRef.current.length >= SEARCH_PAGE_SIZE || !hasMoreResultsRef.current) return;
    await loadMoreResultsRef.current();
  }, []);

  useEffect(() => {
    // Invalidate an in-flight request as soon as the view inputs change. The
    // debounce below is intentionally only for starting the replacement
    // request; it must not leave an older search eligible to paint.
    ++threadsRequest.current;
    setLoading(true);
    let current = true;
    // SearchField already debounces typing before committing `query`.
    const timeout = window.setTimeout(() => {
      void loadThreads(query).finally(() => { if (current) setLoading(false); });
    }, 0);
    return () => {
      current = false;
      window.clearTimeout(timeout);
    };
  }, [query, loadThreads]);

  useEffect(() => {
    // The toggle itself is only reachable while searching; reset it with the
    // search box so the next search starts from all mail again.
    if (!query.trim()) setInboxOnly(false);
  }, [query]);

  useEffect(() => {
    if (!includeArchived) cancelRemoteSearch();
  }, [includeArchived, cancelRemoteSearch]);

  useEffect(() => () => stopRemoteSearch(), [stopRemoteSearch]);

  return {
    threads, setThreads, query, setQuery, queryRef,
    // An active filter must always expose the controls that can clear it.
    searchOpen: searchOpen || Boolean(query.trim()), setSearchOpen, includeArchived,
    inboxOnly, setInboxOnly, remoteSearchState, searchStatus, setSearchStatus, hasMoreResults, loading,
    mailboxError, loadingMoreState,
    loadThreads, loadThreadsRef, loadMoreResults, topUpThreads, contextOpenedThreadRef,
  };
}
