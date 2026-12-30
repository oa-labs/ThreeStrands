import { act, cleanup, renderHook } from "@testing-library/react";
import { useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MailboxKind } from "./commands";
import { mailClient } from "./data/client";
import type { SearchReport, Thread } from "./domain";
import { MAIL_EVENT_COALESCE_MS, MAIL_EVENT_MAX_WAIT_MS, type MailChangedEvent } from "./mailChange";
import { STARRED_INBOX_ID } from "./starredInbox";
import { REMOTE_SEARCH_DELAY_MS, REMOTE_SEARCH_POLL_MS, useMailboxThreads } from "./useMailboxThreads";
import { installTauriInternals } from "./test/tauriInternals";

const listenMock = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/event", () => ({ listen: listenMock }));

const completeReport: SearchReport = { status: { kind: "complete" }, unsyncedMailboxes: 0, skippedOverCap: 0, serverSearchedAccounts: 1 };

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((done) => { resolve = done; });
  return { promise, resolve };
}

async function flushReload() {
  await act(async () => { await vi.advanceTimersByTimeAsync(0); });
}

describe("useMailboxThreads", () => {
  let threads: Thread[];

  beforeEach(async () => {
    threads = await mailClient.listThreads();
    vi.useFakeTimers();
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
    vi.useRealTimers();
  });

  function setup(initialSelection: string | null = null, mailboxKind: MailboxKind = "inbox", splitInboxId: string | null = null) {
    const refreshUnreadCounts = vi.fn();
    const refreshMailboxUnreadCounts = vi.fn();
    const hook = renderHook(({ accountId }: { accountId: string }) => {
      const [selectedId, setSelectedId] = useState(initialSelection);
      const mailbox = useMailboxThreads({
        activeAccountId: accountId,
        mailbox: mailboxKind,
        activeSplitInboxId: splitInboxId,
        setSelectedId,
        refreshUnreadCounts,
        refreshMailboxUnreadCounts,
      });
      return { ...mailbox, selectedId };
    }, { initialProps: { accountId: "first@example.com" } });
    return { ...hook, refreshUnreadCounts, refreshMailboxUnreadCounts };
  }

  it("uses saved search criteria for cached pages and server backfill without querying a routing split", async () => {
    const firstThread = threads[0];
    if (!firstThread) throw new Error("expected a thread");
    const cached = vi.spyOn(mailClient, "searchThreads").mockResolvedValue(Array.from({ length: 51 }, (_, index) => ({ ...firstThread, id: `saved-${index}`, archived: true })));
    const routed = vi.spyOn(mailClient, "listSplitInboxPage");
    const backfill = vi.spyOn(mailClient, "backfillSearchThreads").mockResolvedValue(completeReport);
    const noop = vi.fn();
    const { result } = renderHook(() => useMailboxThreads({
      activeAccountId: null, mailbox: "split", activeSplitInboxId: "saved-search:legacy",
      savedSearch: { id: "legacy", name: "Files", query: "has:attachment", accountId: null, inboxOnly: false, messageFilters: [] },
      setSelectedId: noop, refreshUnreadCounts: noop, refreshMailboxUnreadCounts: noop,
    }));
    await flushReload();
    expect(cached).toHaveBeenCalledWith({ query: "has:attachment", limit: 51, includeArchived: true }, undefined);
    expect(result.current.threads[0]?.archived).toBe(true);
    await act(async () => { await result.current.loadMoreResults(); });
    expect(cached).toHaveBeenCalledWith({ query: "has:attachment", limit: 51, offset: 50, includeArchived: true }, undefined);
    await act(async () => { await vi.advanceTimersByTimeAsync(REMOTE_SEARCH_DELAY_MS); });
    expect(backfill).toHaveBeenCalledWith("has:attachment", undefined);
    expect(routed).not.toHaveBeenCalled();
    cached.mockClear();
    backfill.mockClear();
    const inbox = vi.spyOn(mailClient, "listThreadsPage").mockResolvedValue({ threads: [], hasMore: false });
    await act(async () => { await result.current.loadThreads("has:attachment", "other@example.com", "inbox"); });
    expect(inbox).toHaveBeenCalledWith("other@example.com", 0, 50);
    expect(cached).not.toHaveBeenCalled();
    expect(backfill).not.toHaveBeenCalled();
  });

  it("paginates Starred through its account-scoped source", async () => {
    const page = vi.spyOn(mailClient, "listStarredPage")
      .mockResolvedValueOnce({ threads: threads.slice(0, 1), hasMore: true })
      .mockResolvedValueOnce({ threads: threads.slice(1, 2), hasMore: false });
    const noop = vi.fn();
    const { result } = renderHook(() => useMailboxThreads({
      activeAccountId: "first@example.com", mailbox: "split", activeSplitInboxId: "builtin:starred",
      setSelectedId: noop, refreshUnreadCounts: noop, refreshMailboxUnreadCounts: noop,
    }));
    await flushReload();
    expect(page).toHaveBeenCalledWith("first@example.com", 0, 50);
    expect(result.current.hasMoreResults).toBe(true);
    await act(async () => result.current.loadMoreResults());
    expect(page).toHaveBeenLastCalledWith("first@example.com", 1, 50);
    expect(result.current.threads).toEqual(threads.slice(0, 2));
    expect(result.current.hasMoreResults).toBe(false);
  });

  it.each([
    ["inbox", null, "listThreadsPage"],
    ["allMail", null, "listAllMailPage"],
    ["sent", null, "listSentPage"],
    ["trash", null, "listTrashPage"],
    ["split", "work-split", "listSplitInboxPage"],
  ] as const)("uses the same page source for initial and subsequent %s results", async (mailbox, splitId, method) => {
    const fetchPage = vi.spyOn(mailClient, method)
      .mockResolvedValueOnce({ threads: threads.slice(0, 2), hasMore: true })
      .mockResolvedValueOnce({ threads: threads.slice(2, 3), hasMore: false });
    const noop = vi.fn();
    const { result } = renderHook(() => useMailboxThreads({
      activeAccountId: "demo@example.com", mailbox, activeSplitInboxId: splitId,
      setSelectedId: noop, refreshUnreadCounts: noop, refreshMailboxUnreadCounts: noop,
    }));
    await flushReload();
    const sourceId = splitId ?? "demo@example.com";
    expect(fetchPage).toHaveBeenCalledWith(sourceId, 0, 50);
    expect(result.current.threads).toEqual(threads.slice(0, 2));
    expect(result.current.hasMoreResults).toBe(true);

    await act(async () => result.current.loadMoreResults());

    expect(fetchPage).toHaveBeenLastCalledWith(sourceId, 2, 50);
    expect(result.current.threads).toEqual(threads.slice(0, 3));
    expect(result.current.hasMoreResults).toBe(false);
  });

  it("keeps search controls open while a nonempty query filters the mailbox", async () => {
    const { result } = setup();
    await flushReload();
    expect(result.current.searchOpen).toBe(false);
    act(() => result.current.setQuery("Welcome"));
    expect(result.current.searchOpen).toBe(true);
    act(() => result.current.setSearchOpen(false));
    expect(result.current.searchOpen).toBe(true);
    act(() => result.current.setQuery(""));
    expect(result.current.searchOpen).toBe(false);
    act(() => result.current.setSearchOpen(true));
    expect(result.current.searchOpen).toBe(true);
  });

  it("invalidates an old account's response before the replacement reload starts", async () => {
    const oldPage = deferred<{ threads: Thread[]; hasMore: boolean }>();
    vi.spyOn(mailClient, "listThreadsPage")
      .mockReturnValueOnce(oldPage.promise)
      .mockResolvedValueOnce({ threads: [threads[1]!], hasMore: false });
    const { result, rerender, refreshUnreadCounts } = setup();
    await flushReload();

    rerender({ accountId: "second@example.com" });
    await act(async () => { oldPage.resolve({ threads: [threads[0]!], hasMore: true }); });
    expect(result.current.threads).toEqual([]);
    expect(result.current.selectedId).toBeNull();
    expect(refreshUnreadCounts).not.toHaveBeenCalled();

    await flushReload();
    expect(result.current.threads).toEqual([threads[1]]);
    expect(result.current.selectedId).toBe(threads[1]!.id);
    expect(result.current.hasMoreResults).toBe(false);
  });

  it("does not append an old page after switching accounts", async () => {
    const more = deferred<{ threads: Thread[]; hasMore: boolean }>();
    vi.spyOn(mailClient, "listThreadsPage")
      .mockResolvedValueOnce({ threads: [threads[0]!], hasMore: true })
      .mockReturnValueOnce(more.promise)
      .mockResolvedValueOnce({ threads: [threads[2]!], hasMore: false });
    const { result, rerender } = setup();
    await flushReload();
    let loading!: Promise<void>;
    act(() => { loading = result.current.loadMoreResults(); });

    rerender({ accountId: "second@example.com" });
    await flushReload();
    await act(async () => {
      more.resolve({ threads: [threads[1]!], hasMore: true });
      await loading;
    });
    expect(result.current.threads).toEqual([threads[2]]);
    expect(result.current.hasMoreResults).toBe(false);
    expect(result.current.loadingMoreState).toBe(false);
  });

  describe("topping up after triage removes rows", () => {
    const page = (from: number, count: number) =>
      Array.from({ length: count }, (_, index) => ({ ...threads[0]!, id: `row-${from + index}` }));

    it("fetches only the slice after the loaded rows when the list falls below a page with more behind it", async () => {
      const listPage = vi.spyOn(mailClient, "listThreadsPage")
        .mockResolvedValueOnce({ threads: page(0, 50), hasMore: true })
        .mockResolvedValueOnce({ threads: page(49, 3), hasMore: false });
      const { result, refreshUnreadCounts, refreshMailboxUnreadCounts } = setup();
      await flushReload();
      refreshUnreadCounts.mockClear();
      refreshMailboxUnreadCounts.mockClear();

      act(() => result.current.setThreads((current) => current.slice(1)));
      await act(async () => { await result.current.topUpThreads(); });

      expect(listPage).toHaveBeenCalledTimes(2);
      expect(listPage).toHaveBeenLastCalledWith("first@example.com", 49, 50);
      // The row already loaded in the overlap is not shown twice.
      expect(result.current.threads.map((thread) => thread.id)).toEqual(page(1, 51).map((thread) => thread.id));
      expect(result.current.hasMoreResults).toBe(false);
      expect(refreshUnreadCounts).not.toHaveBeenCalled();
      expect(refreshMailboxUnreadCounts).not.toHaveBeenCalled();
    });

    it("fetches nothing while the list still fills a page", async () => {
      const listPage = vi.spyOn(mailClient, "listThreadsPage").mockResolvedValue({ threads: page(0, 50), hasMore: true });
      const { result } = setup();
      await flushReload();
      await act(async () => { await result.current.topUpThreads(); });
      expect(listPage).toHaveBeenCalledTimes(1);
    });

    it("fetches nothing when the short list is everything there is", async () => {
      const listPage = vi.spyOn(mailClient, "listThreadsPage").mockResolvedValue({ threads: page(0, 10), hasMore: false });
      const { result } = setup();
      await flushReload();
      act(() => result.current.setThreads((current) => current.slice(1)));
      await act(async () => { await result.current.topUpThreads(); });
      expect(listPage).toHaveBeenCalledTimes(1);
    });
  });

  it("applies attachments to cached, paginated, and server search without changing the typed query", async () => {
    const firstThread = threads[0];
    if (!firstThread) throw new Error("expected a thread");
    const matches = Array.from({ length: 51 }, (_, i) => ({ ...firstThread, id: `file-${i}`, hasAttachments: true }));
    const search = vi.spyOn(mailClient, "searchThreads").mockImplementation(async ({ offset = 0, limit = 50 }, _account, filters) =>
      filters?.includes("hasAttachments") ? matches.slice(offset, offset + limit) : []);
    const backfill = vi.spyOn(mailClient, "backfillSearchThreads").mockResolvedValue(completeReport);
    const noop = vi.fn();
    const activeMessageFilters = new Set(["hasAttachments"] as const);
    const { result } = renderHook(() => useMailboxThreads({
      activeAccountId: "demo@example.com", mailbox: "inbox", activeSplitInboxId: null,
      activeMessageFilters, setSelectedId: noop, refreshUnreadCounts: noop, refreshMailboxUnreadCounts: noop,
    }));
    await flushReload();
    act(() => result.current.setQuery("field report"));
    await flushReload();

    expect(search).toHaveBeenLastCalledWith(
      { query: "field report", includeArchived: true, limit: 51 }, "demo@example.com", ["hasAttachments"],
    );
    expect(result.current.threads).toEqual(matches.slice(0, 50));
    expect(result.current.hasMoreResults).toBe(true);
    await act(async () => { await vi.advanceTimersByTimeAsync(REMOTE_SEARCH_DELAY_MS); });
    expect(backfill).toHaveBeenCalledWith("has:attachment field report", "demo@example.com");
    expect(result.current.query).toBe("field report");
    await act(async () => { await result.current.loadMoreResults(); });
    expect(search).toHaveBeenLastCalledWith(
      { query: "field report", includeArchived: true, offset: 50, limit: 51 }, "demo@example.com", ["hasAttachments"],
    );
    expect(result.current.threads).toEqual(matches);
    expect(result.current.hasMoreResults).toBe(false);
  });

  it("searches all mail by default and only the inbox when narrowed", async () => {
    const searchThreads = vi.spyOn(mailClient, "searchThreads").mockResolvedValue([]);
    const backfill = vi.spyOn(mailClient, "backfillSearchThreads").mockResolvedValue(completeReport);
    const { result } = setup();
    await flushReload();

    act(() => result.current.setQuery("roadmap"));
    await flushReload();
    expect(result.current.includeArchived).toBe(true);
    expect(searchThreads).toHaveBeenLastCalledWith(
      expect.objectContaining({ query: "roadmap", includeArchived: true }),
      "first@example.com",
    );
    await act(async () => { await vi.advanceTimersByTimeAsync(REMOTE_SEARCH_DELAY_MS); });
    expect(backfill).toHaveBeenCalledWith("roadmap", "first@example.com");

    searchThreads.mockClear();
    backfill.mockClear();
    act(() => result.current.setInboxOnly(true));
    await flushReload();
    expect(searchThreads).toHaveBeenLastCalledWith(
      expect.objectContaining({ query: "roadmap", includeArchived: false }),
      "first@example.com",
    );
    await act(async () => { await vi.advanceTimersByTimeAsync(REMOTE_SEARCH_DELAY_MS + 100); });
    expect(backfill).not.toHaveBeenCalled();
  });

  it("waits for the query to hold still before searching the server", async () => {
    const searchThreads = vi.spyOn(mailClient, "searchThreads").mockResolvedValue([]);
    const backfill = vi.spyOn(mailClient, "backfillSearchThreads").mockResolvedValue(completeReport);
    const { result } = setup();
    await flushReload();

    act(() => result.current.setQuery("road"));
    await flushReload();
    // The local search for the first query lands right away...
    expect(searchThreads).toHaveBeenLastCalledWith(expect.objectContaining({ query: "road" }), "first@example.com");
    expect(backfill).not.toHaveBeenCalled();

    // ...but the user keeps typing before the pause ends, so only the final
    // query reaches the server.
    await act(async () => { await vi.advanceTimersByTimeAsync(REMOTE_SEARCH_DELAY_MS - 100); });
    act(() => result.current.setQuery("roadmap"));
    await flushReload();
    await act(async () => { await vi.advanceTimersByTimeAsync(REMOTE_SEARCH_DELAY_MS); });
    expect(backfill).toHaveBeenCalledTimes(1);
    expect(backfill).toHaveBeenCalledWith("roadmap", "first@example.com");
  });

  describe("server search status", () => {
    const skipped: SearchReport = { status: { kind: "skipped", reasons: [{ code: "unsupported" }] }, unsyncedMailboxes: 0, skippedOverCap: 0, serverSearchedAccounts: 0 };
    const partialDeadline: SearchReport = { status: { kind: "partial", reasons: [{ code: "deadline" }] }, unsyncedMailboxes: 0, skippedOverCap: 0, serverSearchedAccounts: 1 };
    const DEADLINE_COPY = "Some folders took too long to search. Showing what was found.";

    async function search(result: { current: { setQuery(query: string): void } }, query: string) {
      act(() => result.current.setQuery(query));
      await flushReload();
      await act(async () => { await vi.advanceTimersByTimeAsync(REMOTE_SEARCH_DELAY_MS); });
    }

    beforeEach(() => {
      vi.spyOn(mailClient, "searchThreads").mockResolvedValue([]);
    });

    it("searches while the server request runs, then words the outcome", async () => {
      const report = deferred<SearchReport>();
      vi.spyOn(mailClient, "backfillSearchThreads").mockReturnValue(report.promise);
      const { result } = setup();
      await flushReload();

      await search(result, "roadmap");
      expect(result.current.remoteSearchState).toBe("searching");
      await act(async () => { report.resolve(skipped); });
      await flushReload();
      expect(result.current.remoteSearchState).toBe("idle");
      expect(result.current.searchStatus).toMatch(/only mail already on this device is shown/);
    });

    it("shows the deadline partial copy and nothing for a complete search", async () => {
      vi.spyOn(mailClient, "backfillSearchThreads")
        .mockResolvedValueOnce(partialDeadline)
        .mockResolvedValueOnce(completeReport);
      const { result } = setup();
      await flushReload();

      await search(result, "roadmap");
      expect(result.current.searchStatus).toBe(DEADLINE_COPY);
      await search(result, "budget");
      expect(result.current.remoteSearchState).toBe("idle");
      expect(result.current.searchStatus).toBeNull();
    });

    it("reports when server search cannot be reached", async () => {
      vi.spyOn(mailClient, "backfillSearchThreads").mockRejectedValue(new Error("offline"));
      const { result } = setup();
      await flushReload();

      await search(result, "126");
      expect(result.current.remoteSearchState).toBe("error");
      expect(result.current.searchStatus).toBeNull();
    });

    it("clears the status line when the query changes", async () => {
      // The first query comes back skipped and a different query comes back
      // complete, so the skipped line must clear and not reappear.
      vi.spyOn(mailClient, "backfillSearchThreads")
        .mockResolvedValueOnce(skipped)
        .mockResolvedValue(completeReport);
      const { result } = setup();
      await flushReload();

      await search(result, "roadmap");
      expect(result.current.searchStatus).not.toBeNull();
      await search(result, "something else");
      expect(result.current.searchStatus).toBeNull();
    });

    it("clears the status line when the search is narrowed to the inbox", async () => {
      const backfill = vi.spyOn(mailClient, "backfillSearchThreads").mockResolvedValue(skipped);
      const { result } = setup();
      await flushReload();

      await search(result, "roadmap");
      expect(result.current.searchStatus).not.toBeNull();
      act(() => result.current.setInboxOnly(true));
      await flushReload();
      expect(result.current.searchStatus).toBeNull();
      await act(async () => { await vi.advanceTimersByTimeAsync(REMOTE_SEARCH_DELAY_MS + 100); });
      expect(backfill).toHaveBeenCalledTimes(1);
    });

    it("never shows a stale earlier query's report for the current one", async () => {
      const first = deferred<SearchReport>();
      const backfill = vi.spyOn(mailClient, "backfillSearchThreads")
        .mockReturnValueOnce(first.promise)
        .mockResolvedValueOnce(partialDeadline);
      const { result } = setup();
      await flushReload();

      await search(result, "first");
      await search(result, "second");
      expect(backfill).toHaveBeenCalledWith("second", "first@example.com");
      expect(result.current.searchStatus).toBe(DEADLINE_COPY);

      await act(async () => { first.resolve(skipped); });
      await flushReload();
      expect(result.current.searchStatus).toBe(DEADLINE_COPY);
    });

    it("stops polling when the search is cancelled after the backfill starts", async () => {
      const searchThreads = vi.spyOn(mailClient, "searchThreads").mockResolvedValue([]);
      const report = deferred<SearchReport>();
      vi.spyOn(mailClient, "backfillSearchThreads").mockReturnValue(report.promise);
      const { result } = setup();
      await flushReload();

      await search(result, "roadmap");
      expect(result.current.remoteSearchState).toBe("searching");
      expect(vi.getTimerCount()).toBe(1);
      act(() => result.current.setQuery(""));
      await flushReload();
      expect(result.current.remoteSearchState).toBe("idle");
      expect(vi.getTimerCount()).toBe(0);

      await act(async () => { await vi.advanceTimersByTimeAsync(REMOTE_SEARCH_POLL_MS * 3); });
      expect(searchThreads).toHaveBeenCalledTimes(1);
      await act(async () => { report.resolve(skipped); });
      expect(result.current.searchStatus).toBeNull();
    });

    it("stops polling on unmount", async () => {
      const searchThreads = vi.spyOn(mailClient, "searchThreads").mockResolvedValue([]);
      const report = deferred<SearchReport>();
      const backfill = vi.spyOn(mailClient, "backfillSearchThreads").mockReturnValue(report.promise);
      const { result, unmount } = setup();
      await flushReload();

      await search(result, "roadmap");
      expect(vi.getTimerCount()).toBe(1);
      unmount();
      expect(vi.getTimerCount()).toBe(0);

      await act(async () => { await vi.advanceTimersByTimeAsync(REMOTE_SEARCH_POLL_MS * 3); });
      expect(backfill).toHaveBeenCalledTimes(1);
      expect(searchThreads).toHaveBeenCalledTimes(1);
      await act(async () => { report.resolve(skipped); });
    });

    it("settles a published backfill promise when cancelled before the delay", async () => {
      const searchThreads = vi.spyOn(mailClient, "searchThreads").mockResolvedValue([]);
      const backfill = vi.spyOn(mailClient, "backfillSearchThreads").mockResolvedValue(completeReport);
      const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
      const { result } = setup();
      await flushReload();

      act(() => result.current.setQuery("roadmap"));
      await flushReload();
      // A reload during the pause attaches to the published promise.
      await act(async () => { await result.current.loadThreads("roadmap"); });
      act(() => result.current.setQuery(""));
      await flushReload();
      expect(vi.getTimerCount()).toBe(0);

      await act(async () => { await vi.advanceTimersByTimeAsync(REMOTE_SEARCH_DELAY_MS + REMOTE_SEARCH_POLL_MS); });
      expect(backfill).not.toHaveBeenCalled();
      expect(searchThreads).toHaveBeenCalledTimes(2);
      expect(result.current.remoteSearchState).toBe("idle");
      expect(result.current.searchStatus).toBeNull();
      expect(warn).not.toHaveBeenCalled();
    });

    it("ignores an out-of-order poll result when polls overlap", async () => {
      const base = threads[0];
      if (!base) throw new Error("expected a thread");
      const older = deferred<Thread[]>();
      const newer = deferred<Thread[]>();
      const searchThreads = vi.spyOn(mailClient, "searchThreads")
        .mockResolvedValueOnce([])
        .mockReturnValueOnce(older.promise)
        .mockReturnValueOnce(newer.promise)
        .mockResolvedValue([]);
      const report = deferred<SearchReport>();
      vi.spyOn(mailClient, "backfillSearchThreads").mockReturnValue(report.promise);
      const { result } = setup();
      await flushReload();

      await search(result, "roadmap");
      await act(async () => { await vi.advanceTimersByTimeAsync(REMOTE_SEARCH_POLL_MS); });
      expect(searchThreads).toHaveBeenCalledTimes(2);
      await act(async () => { await vi.advanceTimersByTimeAsync(REMOTE_SEARCH_POLL_MS); });
      expect(searchThreads).toHaveBeenCalledTimes(3);

      await act(async () => { newer.resolve([{ ...base, id: "newer" }]); });
      expect(result.current.threads.map((thread) => thread.id)).toEqual(["newer"]);
      await act(async () => { older.resolve([{ ...base, id: "older" }]); });
      expect(result.current.threads.map((thread) => thread.id)).toEqual(["newer"]);
      await act(async () => { report.resolve(completeReport); });
    });
  });

  it("refreshes unread counts after a reload unless the caller opts out", async () => {
    vi.spyOn(mailClient, "listThreadsPage").mockResolvedValue({ threads, hasMore: false });
    const { result, refreshUnreadCounts, refreshMailboxUnreadCounts } = setup();
    await flushReload();
    refreshUnreadCounts.mockClear();
    refreshMailboxUnreadCounts.mockClear();

    await act(async () => { await result.current.loadThreads(""); });
    expect(refreshUnreadCounts).toHaveBeenCalledTimes(1);
    expect(refreshMailboxUnreadCounts).toHaveBeenCalledTimes(1);

    await act(async () => { await result.current.loadThreads("", undefined, undefined, { refreshCounts: false }); });
    expect(refreshUnreadCounts).toHaveBeenCalledTimes(1);
    expect(refreshMailboxUnreadCounts).toHaveBeenCalledTimes(1);
  });

  it("keeps a conversation opened by a context jump selected outside the current page", async () => {
    vi.spyOn(mailClient, "listThreadsPage").mockResolvedValue({ threads: [threads[0]!], hasMore: false });
    const { result } = setup("context-thread");
    result.current.contextOpenedThreadRef.current = "context-thread";
    await flushReload();
    expect(result.current.selectedId).toBe("context-thread");

    result.current.contextOpenedThreadRef.current = null;
    await act(async () => { await result.current.loadThreads(""); });
    expect(result.current.selectedId).toBe(threads[0]!.id);
  });

  describe("background unread count updates", () => {
    let emitUnreadCountsChanged: (payload: unknown) => void;

    beforeEach(() => {
      emitUnreadCountsChanged = () => {};
      installTauriInternals();
      listenMock.mockImplementation(async (event: string, handler: (event: { payload: unknown }) => void) => {
        if (event === "unread-counts-changed") emitUnreadCountsChanged = (payload) => handler({ payload });
        return vi.fn();
      });
    });

    afterEach(() => {
      Reflect.deleteProperty(window, "__TAURI_INTERNALS__");
      listenMock.mockReset();
    });

    const sentBackfill: MailChangedEvent = {
      accountId: "first@example.com",
      inbox: false,
      sent: true,
      trash: false,
      allMail: true,
      snoozed: false,
    };

    async function flushMailEvents() {
      await act(async () => { await vi.advanceTimersByTimeAsync(MAIL_EVENT_COALESCE_MS); });
    }

    it("refreshes the sidebar unread badges when a background account reports a sync", async () => {
      vi.spyOn(mailClient, "listThreadsPage").mockResolvedValue({ threads, hasMore: false });
      const { refreshUnreadCounts, refreshMailboxUnreadCounts } = setup();
      await flushReload();
      refreshUnreadCounts.mockClear();
      refreshMailboxUnreadCounts.mockClear();

      act(() => emitUnreadCountsChanged("other@example.com"));
      expect(refreshUnreadCounts).not.toHaveBeenCalled();
      await flushMailEvents();
      expect(refreshUnreadCounts).toHaveBeenCalledTimes(1);
      expect(refreshMailboxUnreadCounts).toHaveBeenCalledTimes(1);
    });

    it("refreshes badges once for an event that also reloads the open list", async () => {
      const listThreadsPage = vi.spyOn(mailClient, "listThreadsPage").mockResolvedValue({ threads, hasMore: false });
      const { refreshUnreadCounts, refreshMailboxUnreadCounts } = setup();
      await flushReload();
      listThreadsPage.mockClear();
      refreshUnreadCounts.mockClear();
      refreshMailboxUnreadCounts.mockClear();

      act(() => emitUnreadCountsChanged({ ...sentBackfill, inbox: true }));
      await flushMailEvents();
      await flushReload();
      expect(listThreadsPage).toHaveBeenCalledTimes(1);
      expect(refreshUnreadCounts).toHaveBeenCalledTimes(1);
      expect(refreshMailboxUnreadCounts).toHaveBeenCalledTimes(1);
    });

    it("refreshes the Starred badge for archived mail without touching the Inbox badge", async () => {
      vi.spyOn(mailClient, "listThreadsPage").mockResolvedValue({ threads, hasMore: false });
      const { refreshUnreadCounts, refreshMailboxUnreadCounts } = setup();
      await flushReload();
      refreshUnreadCounts.mockClear();
      refreshMailboxUnreadCounts.mockClear();

      act(() => emitUnreadCountsChanged(sentBackfill));
      await flushMailEvents();
      expect(refreshUnreadCounts).not.toHaveBeenCalled();
      expect(refreshMailboxUnreadCounts).toHaveBeenCalledTimes(1);

      act(() => emitUnreadCountsChanged({ ...sentBackfill, allMail: false, trash: true }));
      await flushMailEvents();
      expect(refreshMailboxUnreadCounts).toHaveBeenCalledTimes(2);
    });

    it("reloads views that list archived mail when only All Mail changed", async () => {
      const starred = vi.spyOn(mailClient, "listStarredPage").mockResolvedValue({ threads, hasMore: false });
      setup(null, "split", STARRED_INBOX_ID);
      await flushReload();
      starred.mockClear();
      act(() => emitUnreadCountsChanged({ ...sentBackfill, sent: false }));
      await flushMailEvents();
      expect(starred).toHaveBeenCalledTimes(1);
    });

    it("reloads an all-mail Inbox search for archived changes, but not an inbox-only one", async () => {
      vi.spyOn(mailClient, "listThreadsPage").mockResolvedValue({ threads, hasMore: false });
      const search = vi.spyOn(mailClient, "searchThreads").mockResolvedValue([]);
      vi.spyOn(mailClient, "backfillSearchThreads").mockResolvedValue(completeReport);
      const { result } = setup();
      await flushReload();
      act(() => result.current.setQuery("invoice"));
      await flushReload();
      search.mockClear();

      act(() => emitUnreadCountsChanged(sentBackfill));
      await flushMailEvents();
      expect(search).toHaveBeenCalledTimes(1);

      act(() => result.current.setInboxOnly(true));
      await flushReload();
      search.mockClear();
      act(() => emitUnreadCountsChanged(sentBackfill));
      await flushMailEvents();
      expect(search).not.toHaveBeenCalled();
    });

    it("flushes a steady stream of events by the max wait instead of postponing forever", async () => {
      vi.spyOn(mailClient, "listThreadsPage").mockResolvedValue({ threads, hasMore: false });
      const { refreshUnreadCounts } = setup();
      await flushReload();
      refreshUnreadCounts.mockClear();

      for (let elapsed = 0; elapsed < MAIL_EVENT_MAX_WAIT_MS - 300; elapsed += 300) {
        act(() => emitUnreadCountsChanged("first@example.com"));
        await act(async () => { await vi.advanceTimersByTimeAsync(300); });
      }
      expect(refreshUnreadCounts).not.toHaveBeenCalled();
      act(() => emitUnreadCountsChanged("first@example.com"));
      await act(async () => { await vi.advanceTimersByTimeAsync(300); });
      expect(refreshUnreadCounts).toHaveBeenCalledTimes(1);
    });

    it("does not refetch the thread list for a different account's sync while a single account is active", async () => {
      const listThreadsPage = vi.spyOn(mailClient, "listThreadsPage").mockResolvedValue({ threads, hasMore: false });
      setup();
      await flushReload();
      listThreadsPage.mockClear();

      // The badge is account-agnostic to refresh (cheap, and background
      // accounts' sidebar totals still need to catch up), but the open thread
      // list belongs to the active account and shouldn't reload for mail that
      // landed in an account the user isn't looking at.
      act(() => emitUnreadCountsChanged("other@example.com"));
      await flushMailEvents();
      expect(listThreadsPage).not.toHaveBeenCalled();

      act(() => emitUnreadCountsChanged("first@example.com"));
      await flushMailEvents();
      expect(listThreadsPage).toHaveBeenCalledTimes(1);
    });

    it("coalesces a burst of unread events into one count refresh", async () => {
      vi.spyOn(mailClient, "listThreadsPage").mockResolvedValue({ threads, hasMore: false });
      const { refreshUnreadCounts, refreshMailboxUnreadCounts } = setup();
      await flushReload();
      refreshUnreadCounts.mockClear();
      refreshMailboxUnreadCounts.mockClear();

      act(() => {
        emitUnreadCountsChanged("first@example.com");
        emitUnreadCountsChanged("other@example.com");
      });
      expect(refreshUnreadCounts).not.toHaveBeenCalled();
      await flushMailEvents();
      expect(refreshUnreadCounts).toHaveBeenCalledTimes(1);
      expect(refreshMailboxUnreadCounts).toHaveBeenCalledTimes(1);
    });

    it("leaves the open Inbox alone when a Sent backfill commits", async () => {
      const listThreadsPage = vi.spyOn(mailClient, "listThreadsPage").mockResolvedValue({ threads, hasMore: false });
      const { refreshUnreadCounts, refreshMailboxUnreadCounts } = setup();
      await flushReload();
      listThreadsPage.mockClear();
      refreshUnreadCounts.mockClear();
      refreshMailboxUnreadCounts.mockClear();

      act(() => emitUnreadCountsChanged(sentBackfill));
      await flushMailEvents();
      expect(listThreadsPage).not.toHaveBeenCalled();
      expect(refreshUnreadCounts).not.toHaveBeenCalled();
      // Starred counts archived mail, so All Mail changes still move its badge.
      expect(refreshMailboxUnreadCounts).toHaveBeenCalledTimes(1);
    });

    it.each([null, {}, { accountId: 1 }, { accountId: "" }, []])("ignores invalid unread-counts payload %j without refreshing", async (payload) => {
      const listThreadsPage = vi.spyOn(mailClient, "listThreadsPage").mockResolvedValue({ threads, hasMore: false });
      const { refreshUnreadCounts, refreshMailboxUnreadCounts } = setup();
      await flushReload();
      listThreadsPage.mockClear();
      refreshUnreadCounts.mockClear();
      refreshMailboxUnreadCounts.mockClear();

      expect(() => emitUnreadCountsChanged(payload)).not.toThrow();
      await flushMailEvents();
      expect(refreshUnreadCounts).not.toHaveBeenCalled();
      expect(refreshMailboxUnreadCounts).not.toHaveBeenCalled();
      expect(listThreadsPage).not.toHaveBeenCalled();

      // A later valid event still refreshes exactly once, proving no bogus
      // pending entry (e.g. under "undefined") poisoned the batch.
      act(() => emitUnreadCountsChanged("first@example.com"));
      await flushMailEvents();
      expect(refreshUnreadCounts).toHaveBeenCalledTimes(1);
    });

    it("does not surface an unhandled rejection when the unread-counts listener fails to register", async () => {
      const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
      const reason = new Error("listen failed");
      listenMock.mockRejectedValue(reason);
      vi.spyOn(mailClient, "listThreadsPage").mockResolvedValue({ threads, hasMore: false });
      const { unmount } = setup();
      await flushReload();
      await act(async () => { await Promise.resolve(); });

      expect(warn).toHaveBeenCalledWith("unread-counts-changed listener failed:", reason);
      expect(() => unmount()).not.toThrow();
    });

    it("reloads Sent when a Sent backfill commits and leaves the Inbox badge alone", async () => {
      const listSentPage = vi.spyOn(mailClient, "listSentPage").mockResolvedValue({ threads, hasMore: false });
      const { refreshUnreadCounts, refreshMailboxUnreadCounts } = setup(null, "sent");
      await flushReload();
      expect(listSentPage).toHaveBeenCalled();
      listSentPage.mockClear();
      refreshUnreadCounts.mockClear();
      refreshMailboxUnreadCounts.mockClear();

      act(() => emitUnreadCountsChanged(sentBackfill));
      await flushMailEvents();
      expect(listSentPage).toHaveBeenCalledTimes(1);
      expect(refreshUnreadCounts).not.toHaveBeenCalled();
      expect(refreshMailboxUnreadCounts).toHaveBeenCalledTimes(1);
    });
  });
});
