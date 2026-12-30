import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { App } from "./App";
import { mailClient } from "./data/client";
import type { SearchReport } from "./domain";
import { RECENT_SEARCHES_KEY } from "./recentSearches";
import { saveSearch, SAVED_SEARCHES_KEY } from "./savedSearches";
import { REMOTE_SEARCH_DELAY_MS } from "./useMailboxThreads";
import { announceAppUpdate } from "./UpdateNotice";
import { selectFolder, withWorkAccount } from "./test/appHarness";

// Server search starts only after the query holds still. Tests that wait for it
// run on advanceable fake timers and move the clock past that pause.
function startAdvanceableTimers() {
  vi.useFakeTimers({ shouldAdvanceTime: true });
}

async function advancePastServerSearchDelay() {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(REMOTE_SEARCH_DELAY_MS + 200);
  });
}

describe("split inbox search shortcuts", () => {
  afterEach(() => {
    cleanup();
    localStorage.removeItem("threestrands.settings.selectedAccountId");
    localStorage.removeItem("threestrands.settings.selectedMailboxByAccount");
    localStorage.removeItem("threestrands.settings.selectedTabByAccount");
    localStorage.removeItem(SAVED_SEARCHES_KEY);
    localStorage.removeItem(RECENT_SEARCHES_KEY);
    vi.restoreAllMocks();
    vi.useRealTimers();
  });

  it("shows a split inbox's tab for the only account before any account is selected", async () => {
    vi.spyOn(mailClient, "listSplitInboxes").mockResolvedValue([{
      id: "work-split", name: "Work", matchKind: "label", matchValue: "work", sortOrder: 0,
      createdAt: "2026-03-01T00:00:00Z", accountId: "demo@example.com",
    }]);
    render(<App />);
    expect(await screen.findByRole("tab", { name: "Work" })).toBeInTheDocument();
  });

  it("shows conversation totals for Main, Starred, a routed split, and a saved search", async () => {
    saveSearch({
      name: "Invoices", query: "invoice", accountId: "demo@example.com", inboxOnly: false,
      messageFilters: ["starred"],
    });
    vi.spyOn(mailClient, "listSplitInboxes").mockResolvedValue([{
      id: "work-split", name: "Work", matchKind: "label", matchValue: "work", sortOrder: 0,
      createdAt: "2026-03-01T00:00:00Z", accountId: "demo@example.com",
    }]);
    vi.spyOn(mailClient, "mailboxUnreadCounts").mockResolvedValue({
      inbox: 1, splits: {}, inboxTotal: 17, splitTotals: { "work-split": 4 }, starred: 2,
    });
    const countSearch = vi.spyOn(mailClient, "countSearchThreads").mockResolvedValue(84);
    render(<App />);
    const tabs = await screen.findByRole("tablist", { name: "Mailbox views" });
    // Main is the active tab, so it drops its visible count (the list title
    // carries it); inactive tabs keep theirs, and every tab keeps its count
    // in aria-description for screen readers.
    await waitFor(() => expect(within(tabs).getAllByRole("tab").map((tab) => tab.textContent)).toEqual(
      ["Main", "★ Starred · 2", "Work · 4", "Invoices · 84"],
    ));
    expect(within(tabs).getByRole("tab", { name: "Main" })).toHaveAttribute("aria-description", "17 conversations");
    expect(countSearch).toHaveBeenCalledWith(
      { query: "invoice", includeArchived: true }, ["starred"], "demo@example.com",
    );
    expect(within(tabs).getByRole("tab", { name: "Invoices" })).toHaveAttribute("aria-description", "84 conversations");
  });

  it("parks a reply all in a split, shows it on return, and opens Drafts with g then d", async () => {
    localStorage.setItem("threestrands.settings.selectedAccountId", "demo@example.com");
    const threads = await mailClient.listThreads();
    const [first, second] = threads;
    if (!first || !second) throw new Error("expected at least two threads");
    vi.spyOn(mailClient, "listSplitInboxes").mockResolvedValue([{
      id: "work-split", name: "Work", matchKind: "label", matchValue: "work", sortOrder: 0,
      createdAt: "2026-03-01T00:00:00Z", accountId: "demo@example.com",
    }]);
    vi.spyOn(mailClient, "listSplitInboxPage").mockResolvedValue({ threads, hasMore: false });
    render(<App />);
    fireEvent.click(await screen.findByRole("tab", { name: "Work" }));
    const list = await screen.findByRole("listbox", { name: "Work" });
    fireEvent.click(await within(list).findByRole("option", { name: new RegExp(first.subject) }));
    await screen.findByRole("heading", { name: first.subject });
    fireEvent.keyDown(document.body, { key: "a" });
    const body = await screen.findByRole("textbox", { name: "Message Body" });
    body.textContent = "Keep my reply all edits";
    fireEvent.input(body);
    fireEvent.click(within(list).getByRole("option", { name: new RegExp(second.subject) }));
    await screen.findByRole("heading", { name: second.subject });
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Reply Message" })).not.toBeInTheDocument());
    fireEvent.click(within(list).getByRole("option", { name: new RegExp(first.subject) }));
    fireEvent.click(await screen.findByRole("button", { name: "Resume Draft" }));
    expect(await screen.findByRole("textbox", { name: "Message Body" })).toHaveTextContent("Keep my reply all edits");
    fireEvent.click(within(list).getByRole("option", { name: new RegExp(second.subject) }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Reply Message" })).not.toBeInTheDocument());
    fireEvent.keyDown(document.body, { key: "g" });
    fireEvent.keyDown(document.body, { key: "d" });
    const drafts = await screen.findByRole("listbox", { name: "Drafts" });
    fireEvent.click(within(drafts).getByRole("option", { name: new RegExp(first.subject) }));
    expect(await screen.findByRole("textbox", { name: "Message Body" })).toHaveTextContent("Keep my reply all edits");
    fireEvent.click(screen.getByRole("button", { name: "Discard Draft" }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Reply Message" })).not.toBeInTheDocument());
  });

  it("reveals Starred after starring without switching", async () => {
    localStorage.setItem("threestrands.settings.selectedAccountId", "demo@example.com");
    let followUp = { ...(await mailClient.listThreads())[0]!, starred: false };
    vi.spyOn(mailClient, "listSplitInboxes").mockResolvedValue([]);
    vi.spyOn(mailClient, "listThreadsPage").mockImplementation(async () => ({ threads: [followUp], hasMore: false }));
    vi.spyOn(mailClient, "listStarredPage").mockImplementation(async () => ({ threads: followUp.starred ? [followUp] : [], hasMore: false }));
    vi.spyOn(mailClient, "mailboxUnreadCounts").mockImplementation(async () => ({ inbox: 1, splits: {}, inboxTotal: 1, splitTotals: {}, starred: followUp.starred ? 1 : 0 }));
    vi.spyOn(mailClient, "mutateThreads").mockImplementation(async (mutations) => {
      for (const mutation of mutations) {
        if (mutation.kind === "star") followUp = { ...followUp, starred: mutation.value };
        if (mutation.kind === "archive") followUp = { ...followUp, archived: mutation.value };
      }
    });
    render(<App />);
    fireEvent.click(await screen.findByRole("button", { name: "Star (s)" }));
    const starred = await screen.findByRole("tab", { name: "Starred" });
    expect(starred).toHaveTextContent("★ Starred · 1");
    expect(starred).toHaveAttribute("aria-selected", "false");
    // Staying in the tab once emptied, and hiding it after leaving, are useMailNavigation.test.ts's.
    fireEvent.click(starred);
    expect(await screen.findByRole("listbox", { name: "Starred" })).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: "Starred" })).toHaveAttribute("aria-selected", "true");
  });

  // Each folder's page source and offsets are useMailboxThreads.test.ts's; one row
  // checks that the Load More Results button reaches the hook.
  it("loads the next page of results from the Load More Results button", async () => {
    localStorage.setItem("threestrands.settings.selectedAccountId", "demo@example.com");
    const threads = await mailClient.listThreads();
    expect(threads.length).toBeGreaterThanOrEqual(3);
    const fetchPage = vi.spyOn(mailClient, "listThreadsPage")
      .mockResolvedValueOnce({ threads: threads.slice(0, 2), hasMore: true })
      .mockResolvedValueOnce({ threads: threads.slice(2, 3), hasMore: false });

    render(<App />);
    const list = await screen.findByRole("listbox", { name: "Inbox" });
    await waitFor(() => expect(within(list).getAllByRole("option")).toHaveLength(2));
    fireEvent.click(screen.getByRole("button", { name: "Load More Results" }));

    await waitFor(() => expect(fetchPage).toHaveBeenCalledWith("demo@example.com", 2, 50));
    await waitFor(() => expect(within(list).getAllByRole("option")).toHaveLength(3));
    expect(screen.queryByRole("button", { name: "Load More Results" })).not.toBeInTheDocument();
  });

  it.each([
    ["work@example.com", true],
    [null, false],
  ] as const)("reopens a saved search in scope %s after account navigation restores its tab", async (accountId, inboxOnly) => {
    await withWorkAccount();
    vi.spyOn(mailClient, "listSplitInboxes").mockResolvedValue([{
      id: "work-split", name: "Work split", matchKind: "pattern", matchValue: "sender@example.com", sortOrder: 0,
      createdAt: "2026-03-01T00:00:00Z", accountId: "work@example.com",
    }]);
    localStorage.setItem("threestrands.settings.selectedAccountId", "demo@example.com");
    localStorage.setItem("threestrands.settings.selectedTabByAccount", JSON.stringify({ "work@example.com": "work-split" }));
    saveSearch({ name: "Invoices", query: "subject:invoice", accountId, inboxOnly, messageFilters: ["starred"] });
    const searchThreads = vi.spyOn(mailClient, "searchThreads");
    render(<App />);
    await screen.findByRole("region", { name: "Inbox" });
    if (accountId) fireEvent.click(await screen.findByRole("radio", { name: "Work" }));
    else fireEvent.click(await screen.findByRole("radio", { name: /^All accounts/i }));
    fireEvent.click(await screen.findByRole("tab", { name: "Invoices" }));
    await waitFor(() => expect(searchThreads).toHaveBeenCalledWith(
      expect.objectContaining({ query: "subject:invoice", includeArchived: !inboxOnly }), accountId ?? undefined, ["starred"],
    ));
    expect(screen.getByRole("textbox", { name: "Search Mail" })).toHaveValue("subject:invoice");
    expect(screen.getByRole("button", { name: "Search Only the Inbox" })).toHaveAttribute("aria-pressed", String(inboxOnly));
    expect(screen.getByRole("button", { name: "Filters, 1 active" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Choose folder, current folder Inbox" })).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: "Invoices" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByRole("listbox", { name: "Invoices" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("tab", { name: /^Main/ }));
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Search Mail" })).toHaveValue(""));
    expect(screen.getByRole("button", { name: "Filters" })).toBeInTheDocument();
  });

  it("records a search only when the user opens a result, not when it is automatically selected", async () => {
    const results = await mailClient.listThreads();
    vi.spyOn(mailClient, "searchThreads").mockResolvedValue(results);
    render(<App />);
    await screen.findByRole("region", { name: "Inbox" });
    fireEvent.keyDown(window, { key: "/" });
    const input = await screen.findByRole("textbox", { name: "Search Mail" });
    fireEvent.change(input, { target: { value: "Welcome" } });
    await waitFor(() => expect(mailClient.searchThreads).toHaveBeenCalledWith(expect.objectContaining({ query: "Welcome" }), undefined));
    expect(localStorage.getItem(RECENT_SEARCHES_KEY)).toBeNull();
    fireEvent.blur(input);
    expect(localStorage.getItem(RECENT_SEARCHES_KEY)).toBeNull();
    const list = screen.getByRole("listbox", { name: "Inbox" });
    const firstResult = within(list).getAllByRole("option")[0];
    if (!firstResult) throw new Error("expected search result");
    fireEvent.click(firstResult);
    expect(JSON.parse(localStorage.getItem(RECENT_SEARCHES_KEY) ?? "[]")).toEqual(["Welcome"]);
  });

  it("shows Inbox as the folder and Main as the default tab, with a dismissible folder menu", async () => {
    vi.spyOn(mailClient, "listSplitInboxes").mockResolvedValue([{
      id: "work-split", name: "Work", matchKind: "label", matchValue: "work", sortOrder: 0,
      createdAt: "2026-03-01T00:00:00Z", accountId: "demo@example.com",
    }]);
    localStorage.setItem("threestrands.settings.selectedAccountId", "demo@example.com");
    render(<App />);
    expect(await screen.findByRole("tab", { name: /^Main/ })).toHaveAttribute("aria-selected", "true");
    const trigger = screen.getByRole("button", { name: "Choose folder, current folder Inbox" });
    expect(trigger).toHaveAttribute("aria-expanded", "false");
    expect(screen.getByRole("navigation", { name: "Mailboxes" }).querySelectorAll(".sidebar-nav")).toHaveLength(1);
    expect(screen.getByRole("button", { name: "New Message (c)" }).closest(".sidebar-nav")).toBeInTheDocument();

    fireEvent.click(trigger);
    const folders = screen.getByRole("group", { name: "Folders" });
    expect(within(folders).getByRole("button", { name: "Inbox" })).toHaveAttribute("aria-current", "page");
    expect(within(folders).getAllByRole("button").map((button) => button.textContent)).toEqual(
      expect.arrayContaining([expect.stringContaining("All Mail"), expect.stringContaining("Drafts"), expect.stringContaining("Outbox"), expect.stringContaining("Trash")]),
    );
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("group", { name: "Folders" })).not.toBeInTheDocument();
    expect(trigger).toHaveFocus();
  });

  it("hides the lone Main tab until a split exists, keeping Add Split and Filters on the title row", async () => {
    localStorage.setItem("threestrands.settings.selectedAccountId", "demo@example.com");
    vi.spyOn(mailClient, "mailboxUnreadCounts").mockResolvedValue({ inbox: 0, splits: {}, inboxTotal: 0, splitTotals: {}, starred: 0 });
    const listSplits = vi.spyOn(mailClient, "listSplitInboxes").mockResolvedValue([]);
    const first = render(<App />);
    const addSplit = await screen.findByRole("button", { name: "Add Split Inbox" });
    expect(screen.queryByRole("tablist", { name: "Mailbox views" })).not.toBeInTheDocument();
    const titleRow = addSplit.closest(".mailbox-title-row") as HTMLElement;
    expect(within(titleRow).getByRole("heading", { level: 1 })).toBeInTheDocument();
    expect(within(titleRow).getByRole("button", { name: "Filters" })).toBeInTheDocument();
    first.unmount();

    listSplits.mockResolvedValue([{
      id: "work-split", name: "Work", matchKind: "label", matchValue: "work", sortOrder: 0,
      createdAt: "2026-03-01T00:00:00Z", accountId: "demo@example.com",
    }]);
    render(<App />);
    const tabs = await screen.findByRole("tablist", { name: "Mailbox views" });
    expect(within(tabs).getAllByRole("tab").map((tab) => tab.textContent)).toEqual(["Main", "Work · 0"]);
    expect(within(tabs).queryByRole("button", { name: "Add Split Inbox" })).not.toBeInTheDocument();
  });

  it("keeps the search query while cycling or clicking between mailbox tabs", async () => {
    startAdvanceableTimers();
    localStorage.setItem("threestrands.settings.selectedAccountId", "demo@example.com");
    const searchThreads = vi.spyOn(mailClient, "searchThreads");
    const backfillSearchThreads = vi.spyOn(mailClient, "backfillSearchThreads");
    vi.spyOn(mailClient, "listSplitInboxes").mockResolvedValue([
      {
        id: "work-split",
        name: "Work",
        matchKind: "label",
        matchValue: "work",
        sortOrder: 0,
        createdAt: "2026-03-01T00:00:00Z",
        accountId: "demo@example.com",
      },
    ]);

    render(<App />);
    const splitTab = await screen.findByRole("tab", { name: "Work" });
    fireEvent.click(splitTab);
    await waitFor(() => expect(splitTab).toHaveAttribute("aria-selected", "true"));
    expect(screen.getByRole("button", { name: "Choose folder, current folder Inbox" })).toBeInTheDocument();

    fireEvent.keyDown(window, { key: "/" });
    const search = await screen.findByRole("textbox", { name: "Search Mail" });
    expect(search).toHaveFocus();
    expect(splitTab).toHaveAttribute("aria-selected", "true");
    fireEvent.change(search, { target: { value: "roadmap" } });
    await waitFor(() => expect(searchThreads).toHaveBeenCalledWith(
      expect.objectContaining({ query: "roadmap" }),
      "demo@example.com",
    ));
    await advancePastServerSearchDelay();
    await waitFor(() => expect(backfillSearchThreads).toHaveBeenCalledWith("roadmap", "demo@example.com"));

    fireEvent.keyDown(search, { key: "Tab" });
    await waitFor(() => expect(screen.getByRole("tab", { name: /^Main/ })).toHaveAttribute("aria-selected", "true"));
    expect(screen.getByRole("textbox", { name: "Search Mail" })).toHaveValue("roadmap");
    expect(screen.getByRole("textbox", { name: "Search Mail" })).toHaveFocus();

    fireEvent.click(splitTab);
    await waitFor(() => expect(splitTab).toHaveAttribute("aria-selected", "true"));
    expect(screen.getByRole("textbox", { name: "Search Mail" })).toHaveValue("roadmap");

    fireEvent.keyDown(screen.getByRole("textbox", { name: "Search Mail" }), { key: "Tab", shiftKey: true });
    await waitFor(() => expect(screen.getByRole("tab", { name: /Starred/ })).toHaveAttribute("aria-selected", "true"));
    expect(screen.getByRole("textbox", { name: "Search Mail" })).toHaveValue("roadmap");
  });

  it("restores each account's last folder after keyboard and mouse account switches", async () => {
    await withWorkAccount({ color: "#34A853" });
    localStorage.setItem("threestrands.settings.selectedAccountId", "demo@example.com");

    render(<App />);
    await screen.findByRole("region", { name: "Inbox" });

    selectFolder("Outbox");
    expect(screen.getByRole("button", { name: "Choose folder, current folder Outbox" })).toBeInTheDocument();

    fireEvent.keyDown(window, { key: "2", ctrlKey: true });
    await waitFor(() => expect(screen.getByRole("radio", { name: "Work" })).toHaveAttribute("aria-checked", "true"));
    selectFolder("All Mail");
    expect(screen.getByRole("button", { name: "Choose folder, current folder All Mail" })).toBeInTheDocument();

    fireEvent.click(screen.getByRole("radio", { name: /^demo@example\.com/ }));
    await waitFor(() => expect(screen.getByRole("button", { name: "Choose folder, current folder Outbox" })).toBeInTheDocument());

    fireEvent.keyDown(window, { key: "2", ctrlKey: true });
    await waitFor(() => expect(screen.getByRole("button", { name: "Choose folder, current folder All Mail" })).toBeInTheDocument());
  });

  it("keeps Today and the selected calendar week open when switching accounts", async () => {
    const [primary] = await mailClient.listAccounts();
    vi.spyOn(mailClient, "listAccounts").mockResolvedValue([
      primary!,
      { ...primary!, email: "work@example.com", displayName: "Work", sortOrder: 1 },
      { ...primary!, email: "other@example.com", displayName: "Other", sortOrder: 2 },
    ]);
    localStorage.setItem("threestrands.settings.selectedAccountId", "demo@example.com");
    render(<App />);
    await screen.findByRole("region", { name: "Inbox" });

    fireEvent.keyDown(window, { key: "0" });
    const today = await screen.findByRole("region", { name: "Today" });
    for (const [key, name] of [["2", "Work"], ["2", "Work"], ["3", "Other"]]) {
      fireEvent.keyDown(window, { key, metaKey: true });
      await waitFor(() => expect(screen.getByRole("radio", { name })).toHaveAttribute("aria-checked", "true"));
      expect(screen.getByRole("region", { name: "Today" })).toBe(today);
      expect(screen.queryByRole("region", { name: "Inbox" })).not.toBeInTheDocument();
    }
    fireEvent.click(screen.getByRole("radio", { name: "Work" }));
    expect(screen.getByRole("region", { name: "Today" })).toBe(today);
    expect(screen.getByRole("radio", { name: "Work" })).toHaveAttribute("aria-checked", "true");

    fireEvent.keyDown(window, { key: "2" });
    const week = await screen.findByRole("region", { name: "Calendar week" });
    fireEvent.click(within(week).getByRole("button", { name: "Next Week (=)" }));
    const selectedDay = week.querySelector(".calendar-week-day-label")?.textContent;
    expect(selectedDay).toBeTruthy();
    fireEvent.keyDown(window, { key: "1", ctrlKey: true });
    await waitFor(() => expect(screen.getByRole("radio", { name: /^demo@example\.com/ })).toHaveAttribute("aria-checked", "true"));
    expect(screen.getByRole("region", { name: "Calendar week" })).toBe(week);
    expect(week.querySelector(".calendar-week-day-label")).toHaveTextContent(selectedDay!);

    fireEvent.keyDown(window, { key: "0", metaKey: true });
    await waitFor(() => expect(localStorage.getItem("threestrands.settings.selectedAccountId")).toBe("all"));
    expect(screen.getByRole("region", { name: "Calendar week" })).toBe(week);
    expect(week.querySelector(".calendar-week-day-label")).toHaveTextContent(selectedDay!);
  });

  it("closes the search box when switching accounts", async () => {
    localStorage.setItem("threestrands.settings.selectedAccountId", "demo@example.com");
    const [primary] = await mailClient.listAccounts();
    vi.spyOn(mailClient, "listAccounts").mockResolvedValue([
      primary!,
      {
        ...primary!,
        email: "work@example.com",
        displayName: "Work",
        color: "#34A853",
        sortOrder: 1,
      },
    ]);
    vi.spyOn(mailClient, "listSplitInboxes").mockResolvedValue([
      {
        id: "work-split",
        name: "Work",
        matchKind: "label",
        matchValue: "work",
        sortOrder: 0,
        createdAt: "2026-03-01T00:00:00Z",
        accountId: "demo@example.com",
      },
    ]);

    render(<App />);
    await screen.findByRole("tab", { name: "Work" });
    fireEvent.keyDown(window, { key: "/" });
    const search = await screen.findByRole("textbox", { name: "Search Mail" });
    fireEvent.change(search, { target: { value: "roadmap" } });
    expect(search).toHaveValue("roadmap");

    fireEvent.click(screen.getByRole("radio", { name: "Work" }));
    await waitFor(() => expect(screen.getByRole("radio", { name: "Work" })).toHaveAttribute("aria-checked", "true"));
    expect(screen.queryByRole("textbox", { name: "Search Mail" })).not.toBeInTheDocument();
  });

  it("starts every folder outside the tab bar with a closed, empty search", async () => {
    localStorage.setItem("threestrands.settings.selectedAccountId", "demo@example.com");
    render(<App />);
    await screen.findByRole("button", { name: "Choose folder, current folder Inbox" });

    for (const folder of ["Snoozed", "All Mail", "Sent", "Trash", "Drafts", "Outbox"]) {
      fireEvent.keyDown(window, { key: "/" });
      fireEvent.change(await screen.findByRole("textbox", { name: "Search Mail" }), { target: { value: "roadmap" } });

      selectFolder(folder);
      await waitFor(() => expect(screen.getByRole("button", { name: `Choose folder, current folder ${folder}` })).toBeInTheDocument());
      expect(screen.queryByRole("textbox", { name: "Search Mail" })).not.toBeInTheDocument();

      selectFolder("Inbox");
      await screen.findByRole("button", { name: "Choose folder, current folder Inbox" });
    }
  });

  it("remembers the chosen Inbox or split tab for the account", async () => {
    localStorage.setItem("threestrands.settings.selectedAccountId", "demo@example.com");
    vi.spyOn(mailClient, "listSplitInboxes").mockResolvedValue([
      {
        id: "work-split",
        name: "Work",
        matchKind: "label",
        matchValue: "work",
        sortOrder: 0,
        createdAt: "2026-03-01T00:00:00Z",
        accountId: "demo@example.com",
      },
    ]);
    const first = render(<App />);
    const splitTab = await screen.findByRole("tab", { name: "Work" });
    fireEvent.click(splitTab);
    await waitFor(() => expect(splitTab).toHaveAttribute("aria-selected", "true"));
    first.unmount();

    const second = render(<App />);
    await waitFor(() => expect(screen.getByRole("tab", { name: "Work" })).toHaveAttribute("aria-selected", "true"));
    expect(screen.getByRole("tab", { name: /^Main/ })).toHaveAttribute("aria-selected", "false");

    fireEvent.click(screen.getByRole("tab", { name: /^Main/ }));
    await waitFor(() => expect(screen.getByRole("tab", { name: /^Main/ })).toHaveAttribute("aria-selected", "true"));
    second.unmount();

    render(<App />);
    await screen.findByRole("tab", { name: "Work" });
    await waitFor(() => expect(screen.getByRole("tab", { name: /^Main/ })).toHaveAttribute("aria-selected", "true"));
    expect(screen.getByRole("tab", { name: "Work" })).toHaveAttribute("aria-selected", "false");
  });

  it("keeps the active split when returning from calendar, tasks, and contacts", async () => {
    localStorage.setItem("threestrands.settings.selectedAccountId", "demo@example.com");
    vi.spyOn(mailClient, "listSplitInboxes").mockResolvedValue([
      {
        id: "work-split",
        name: "Work",
        matchKind: "label",
        matchValue: "work",
        sortOrder: 0,
        createdAt: "2026-03-01T00:00:00Z",
        accountId: "demo@example.com",
      },
    ]);

    render(<App />);
    const splitTab = await screen.findByRole("tab", { name: "Work" });
    fireEvent.click(splitTab);
    await waitFor(() => expect(splitTab).toHaveAttribute("aria-selected", "true"));

    for (const view of ["Calendar (2)", "Tasks (3)", "Contacts (5)"]) {
      fireEvent.click(screen.getByRole("button", { name: view }));
      expect(screen.getByRole("button", { name: view })).toHaveClass("active");
      fireEvent.click(screen.getByRole("button", { name: "Inbox (1)" }));
      expect(screen.getByRole("tab", { name: "Work" })).toHaveAttribute("aria-selected", "true");
      expect(screen.getByRole("button", { name: "Choose folder, current folder Inbox" })).toBeInTheDocument();
    }
  });

  it("keeps mail search visible and dismissible after visiting Contacts", async () => {
    const searchThreads = vi.spyOn(mailClient, "searchThreads");
    render(<App />);
    await screen.findByRole("button", { name: "Choose folder, current folder Inbox" });
    fireEvent.keyDown(window, { key: "/" });
    const search = await screen.findByRole("textbox", { name: "Search Mail" });
    fireEvent.change(search, { target: { value: "Welcome" } });
    await waitFor(() => expect(searchThreads).toHaveBeenCalledWith(
      expect.objectContaining({ query: "Welcome" }), undefined,
    ));

    fireEvent.click(screen.getByRole("button", { name: "Contacts (5)" }));
    expect(screen.queryByRole("textbox", { name: "Search Mail" })).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Inbox (1)" }));
    const restoredSearch = screen.getByRole("textbox", { name: "Search Mail" });
    expect(restoredSearch).toBeVisible();
    expect(restoredSearch).toHaveValue("Welcome");
    expect(restoredSearch).toHaveFocus();
    fireEvent.click(screen.getByRole("button", { name: /Close Search/ }));
    expect(screen.queryByRole("textbox", { name: "Search Mail" })).not.toBeInTheDocument();
    await waitFor(() => expect(screen.getAllByRole("option").length).toBeGreaterThan(1));
  });

  it("autocompletes contacts and labels from the account being searched", async () => {
    localStorage.setItem("threestrands.settings.selectedAccountId", "demo@example.com");
    vi.spyOn(mailClient, "listLabels").mockResolvedValue([
      { id: "INBOX", name: "INBOX", kind: "system" },
      { id: "Label_9", name: "Receipts", kind: "user" },
    ]);
    const contacts = vi.spyOn(mailClient, "listContactSuggestions").mockResolvedValue([
      { email: "ana@example.com", displayName: "Ana Diaz", sentCount: 4, receivedCount: 2, lastInteractedAt: "", pinned: false },
    ]);
    const searchThreads = vi.spyOn(mailClient, "searchThreads");
    render(<App />);
    fireEvent.keyDown(window, { key: "/" });
    const search = await screen.findByRole("textbox", { name: "Search Mail" });

    fireEvent.change(search, { target: { value: "from:an" } });
    fireEvent.click(await screen.findByRole("option", { name: /Ana Diaz/ }));
    expect(contacts).toHaveBeenCalledWith("demo@example.com", "an", 8);
    expect(search).toHaveValue("from:ana@example.com ");

    fireEvent.change(search, { target: { value: "from:ana@example.com label:" } });
    // System labels are not offered; the account's own labels are.
    expect(await screen.findByRole("option", { name: "Receipts" })).toBeInTheDocument();
    expect(screen.queryByRole("option", { name: "INBOX" })).not.toBeInTheDocument();
    fireEvent.keyDown(search, { key: "Enter" });
    expect(search).toHaveValue("from:ana@example.com label:Receipts ");
    await waitFor(() => expect(searchThreads).toHaveBeenCalledWith(
      expect.objectContaining({ query: "from:ana@example.com label:Receipts" }),
      "demo@example.com",
    ));
  });

  it("shows when the Gmail backfill is still running", async () => {
    startAdvanceableTimers();
    localStorage.setItem("threestrands.settings.selectedAccountId", "demo@example.com");
    let finishBackfill!: () => void;
    const backfillSearchThreads = vi.spyOn(mailClient, "backfillSearchThreads").mockImplementation(
      () => new Promise<SearchReport>((resolve) => {
        finishBackfill = () => resolve({ status: { kind: "partial", reasons: [{ code: "deadline" }] }, unsyncedMailboxes: 0, skippedOverCap: 0, serverSearchedAccounts: 1 });
      }),
    );

    render(<App />);
    fireEvent.keyDown(window, { key: "/" });
    const search = await screen.findByRole("textbox", { name: "Search Mail" });
    fireEvent.change(search, { target: { value: "126" } });

    await advancePastServerSearchDelay();
    await waitFor(() => expect(backfillSearchThreads).toHaveBeenCalledWith("126", "demo@example.com"));
    expect(await screen.findByText("Searching mail on the server…")).toBeVisible();
    finishBackfill();
    await waitFor(() => expect(screen.queryByText("Searching mail on the server…")).not.toBeInTheDocument());

    // The outcome is reported once the search ends, and its close button reaches the app's state.
    fireEvent.click(await screen.findByRole("button", { name: "Dismiss" }));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Dismiss" })).not.toBeInTheDocument());
  });

});

describe("bottom-left toast stack", () => {
  afterEach(() => {
    cleanup();
    localStorage.removeItem("threestrands.settings.seenAvailableAccounts");
    vi.restoreAllMocks();
  });

  it("stacks the other-devices account notice and the app update notice in one container", async () => {
    const original = await mailClient.listAccounts();
    vi.spyOn(mailClient, "listAccounts").mockResolvedValue([
      ...original,
      { ...original[0]!, email: "side@example.com", displayName: "Side", nickname: null, onThisDevice: false },
    ]);
    render(<App />);
    const accounts = await screen.findByText(/side@example.com|Side is set up on another device/);
    act(() => { announceAppUpdate({ version: "9.9.9", currentVersion: "0.0.1", releaseUrl: "https://example.invalid/r", installMode: "inPlace" }); });
    const update = await screen.findByText("ThreeStrands 9.9.9 is available.");
    // Placement exists only in App's JSX: both toasts must share one stack so they cannot overlap.
    expect(accounts.closest(".toast-stack-bottom-left")).not.toBeNull();
    expect(accounts.closest(".toast-stack-bottom-left")).toBe(update.closest(".toast-stack-bottom-left"));
  });
});
