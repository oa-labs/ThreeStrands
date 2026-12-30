import type { Draft, OutboxItem } from "./correspondence";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "./App";
import { mailClient } from "./data/client";
import type { ThreadDetail } from "./domain";
import { DETAIL_LOADING_DELAY_MS } from "./MailWorkspace";
import { advance, archiveSelected, findOpenConversation, resetDemoThreads, threadTask, useConversationFixture, withWorkAccount } from "./test/appHarness";

vi.mock("./openExternal", () => ({ openUrl: vi.fn(() => Promise.resolve()) }));

// Spies on the shared mail client outlive the test that made them unless they
// are restored, and a later test then reads the mocked answer (for example a
// stubbed Keep in Touch list changes the Contacts badge). Restore after every
// test so the file passes in any order.
afterEach(() => {
  vi.restoreAllMocks();
});

describe("conversation shortcuts", () => {
  useConversationFixture();

  it("pulling the mail list refreshes the selected server account", async () => {
    await withWorkAccount();
    const sync = vi.spyOn(mailClient, "sync");
    render(<App />);
    fireEvent.click(await screen.findByRole("radio", { name: "Work" }));
    await act(async () => { fireEvent.wheel(screen.getByRole("listbox", { name: "Inbox" }), { deltaY: -100 }); });
    expect(sync).toHaveBeenCalledWith({ catchUp: false, accountId: "work@example.com" });
    sync.mockClear();
    fireEvent.click(screen.getByRole("radio", { name: /All accounts/i }));
    await act(async () => { fireEvent.wheel(screen.getByRole("listbox", { name: "Inbox" }), { deltaY: -100 }); });
    expect(sync).toHaveBeenCalledWith({ catchUp: false });
  });

  it("keeps a reply focused when a refreshed inbox drops its conversation", async () => {
    const page = vi.spyOn(mailClient, "listThreadsPage");
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    const inbox = screen.getByRole("listbox", { name: "Inbox" });
    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "r" }));
    });
    const composer = await screen.findByRole("dialog", { name: "Reply Message" });
    const body = within(composer).getByRole("textbox", { name: "Message Body" });
    body.focus();
    body.textContent = "I am still writing this reply.";
    fireEvent.input(body);

    const others = (await mailClient.listThreads()).filter((thread) => thread.id !== "welcome");
    page.mockResolvedValue({ threads: others, hasMore: false });
    await act(async () => { fireEvent.wheel(inbox, { deltaY: -100 }); });

    expect(within(inbox).queryByRole("option", { name: /Welcome to ThreeStrands/ })).not.toBeInTheDocument();
    expect(screen.getByRole("dialog", { name: "Reply Message" })).toBe(composer);
    expect(body).toHaveTextContent("I am still writing this reply.");
    expect(body).toHaveFocus();
  });

  it("switches from pointer hover to keyboard navigation after clicking a conversation", async () => {
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    const list = screen.getByRole("listbox", { name: "Inbox" });
    const rows = within(list).getAllByRole("option");
    fireEvent.pointerDown(rows[0]!);
    fireEvent.click(rows[0]!);
    expect(list).toHaveAttribute("data-input-mode", "pointer");

    fireEvent.keyDown(window, { key: "j" });
    expect(list).toHaveAttribute("data-input-mode", "keyboard");
    expect(rows[0]).toHaveAttribute("aria-selected", "false");
    expect(rows[1]).toHaveAttribute("aria-selected", "true");

    fireEvent.pointerMove(rows[0]!);
    expect(list).toHaveAttribute("data-input-mode", "pointer");
    expect(rows[1]).toHaveAttribute("aria-selected", "true");
  });

  it("brings the selected inbox row back into view after visiting another workspace", async () => {
    const scrollIntoView = vi.fn();
    const originalScrollIntoView = HTMLElement.prototype.scrollIntoView;
    HTMLElement.prototype.scrollIntoView = scrollIntoView;
    try {
      render(<App />);
      const inbox = await screen.findByRole("listbox", { name: "Inbox" });
      const subject = "Your inbox stays local";
      const row = await within(inbox).findByRole("option", { name: new RegExp(subject) });
      fireEvent.click(row);
      await screen.findByRole("heading", { name: subject });

      for (const workspace of [/^Agents \(7\)/, /^Contacts \(5\)/]) {
        fireEvent.click(screen.getByRole("button", { name: workspace }));
        expect(screen.queryByRole("listbox", { name: "Inbox" })).not.toBeInTheDocument();
        scrollIntoView.mockClear();

        fireEvent.click(screen.getByRole("button", { name: "Inbox (1)" }));
        const restoredInbox = screen.getByRole("listbox", { name: "Inbox" });
        const selectedRow = within(restoredInbox).getByRole("option", { selected: true });
        expect(selectedRow).toHaveAccessibleName(new RegExp(subject));
        expect(screen.getByRole("heading", { name: subject })).toBeInTheDocument();
        expect(scrollIntoView.mock.contexts).toContain(selectedRow);
      }
    } finally {
      if (originalScrollIntoView) HTMLElement.prototype.scrollIntoView = originalScrollIntoView;
      else delete (HTMLElement.prototype as Partial<HTMLElement>).scrollIntoView;
    }
  });

  it("keeps an archived result in an all-mail search but drops a trashed one", async () => {
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "/" }));
    });
    const search = await screen.findByRole("textbox", { name: "Search Mail" });
    fireEvent.change(search, { target: { value: "Welcome" } });
    const list = screen.getByRole("listbox");
    const welcomeRow = () => within(list).queryByRole("option", { name: /Welcome to ThreeStrands/ });
    await waitFor(() => expect(within(welcomeRow()!).getByText("Inbox")).toBeInTheDocument());

    await archiveSelected();
    expect(welcomeRow()).toBeInTheDocument();
    await waitFor(() => expect(within(welcomeRow()!).queryByText("Inbox")).not.toBeInTheDocument());

    await act(async () => {
      screen.getByRole("button", { name: "Trash (#)" }).click();
    });
    await waitFor(() => expect(welcomeRow()).not.toBeInTheDocument());
  });

  it("marks an archived conversation not done with Shift+e", async () => {
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");

    await archiveSelected();
    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "/" }));
    });
    const search = await screen.findByRole("textbox", { name: "Search Mail" });
    fireEvent.change(search, { target: { value: "Welcome" } });
    // Search covers all mail by default, so the archived thread is found
    // without narrowing or widening anything.
    const inboxOnly = await screen.findByRole("button", { name: "Search Only the Inbox" });
    expect(inboxOnly).toHaveAttribute("aria-pressed", "false");
    await findOpenConversation("Welcome to ThreeStrands");

    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "E", shiftKey: true }));
    });

    expect(await screen.findByRole("status")).toHaveTextContent("Conversation marked as not done");
  });

  it("confirms and sends unsubscribe with Cmd+u", async () => {
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    expect(await screen.findByRole("button", { name: "Unsubscribe (Ctrl+U)" })).toBeVisible();

    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "u", metaKey: true }));
    });

    const dialog = await screen.findByRole("dialog", { name: "Unsubscribe" });
    expect(dialog).toHaveTextContent("threestrands.example");
    expect(dialog).toHaveTextContent("One-Click Request");
    await act(async () => {
      screen.getByRole("button", { name: "Send One-Click Request" }).click();
    });

    expect(await screen.findByRole("status")).toHaveTextContent("Unsubscribe request sent");
    expect(screen.queryByRole("dialog", { name: "Unsubscribe" })).not.toBeInTheDocument();
  });
});

describe("steady reader header while the next conversation loads", () => {
  useConversationFixture();

  it("keeps the reader header mounted on the selected row, delays the loading text, and holds the rail header", async () => {
    const originalGetThread = mailClient.getThread.bind(mailClient);
    const roadmapDetail = await originalGetThread("roadmap", { headersOnly: true });
    let resolveRoadmap!: (detail: ThreadDetail) => void;
    const roadmapPromise = new Promise<ThreadDetail>((resolve) => { resolveRoadmap = resolve; });
    vi.spyOn(mailClient, "getThread").mockImplementation((id, options) =>
      id === "roadmap" && options?.headersOnly ? roadmapPromise : originalGetThread(id, options));

    const { container } = render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    const panel = await screen.findByRole("complementary", { name: "Conversation context" });
    await waitFor(() => expect(panel.querySelector(".context-ai-row")).not.toBeNull());
    const headerNode = container.querySelector(".reader-header");
    expect(headerNode).not.toBeNull();

    fireEvent.click(screen.getByRole("option", { name: /Phase 1: read and triage/ }));

    // The same header element now shows the newly selected row, not the
    // previous conversation, while its messages are still loading.
    expect(container.querySelector(".reader-header")).toBe(headerNode);
    expect(screen.getByRole("heading", { name: /Phase 1: read and triage/ })).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Welcome to ThreeStrands" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Unsubscribe (Ctrl+U)" })).toBeDisabled();
    // The rail holds an empty sky-cap header and shows no idle content.
    expect(panel.querySelector(".context-panel-sky-cap")).not.toBeNull();
    expect(panel.querySelector(".context-ai-row")).toBeNull();
    // The body is quietly empty until the loading delay passes.
    const reader = await screen.findByRole("region", { name: "Conversation" });
    expect(within(reader).getByRole("status").textContent).toBe("");
    expect(screen.queryByText("Loading conversation…")).not.toBeInTheDocument();

    await advance(DETAIL_LOADING_DELAY_MS);
    expect(screen.getByText("Loading conversation…")).toBeInTheDocument();

    await act(async () => { resolveRoadmap(roadmapDetail); });
    await waitFor(() => expect(panel.querySelector(".context-ai-row")).not.toBeNull());
    expect(panel.querySelector(".context-panel-sky-cap")).toBeNull();
    expect(screen.queryByText("Loading conversation…")).not.toBeInTheDocument();
    expect(container.querySelector(".reader-header")).toBe(headerNode);
  });

  it("shows Unsubscribe disabled with a No unsubscribe link tooltip when there is no link, enabled otherwise", async () => {
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    const enabledButton = screen.getByRole("button", { name: "Unsubscribe (Ctrl+U)" });
    expect(enabledButton).toBeEnabled();
    const enabledTooltip = enabledButton.closest(".tooltip-anchor")?.querySelector('[role="tooltip"]');
    expect(enabledTooltip).toHaveTextContent("Unsubscribe");
    expect(enabledTooltip).not.toHaveTextContent("No unsubscribe link");

    fireEvent.click(screen.getByRole("option", { name: /Phase 1: read and triage/ }));
    await findOpenConversation(/Phase 1: read and triage/);
    const panel = await screen.findByRole("complementary", { name: "Conversation context" });
    await waitFor(() => expect(panel.querySelector(".context-ai-row")).not.toBeNull());

    const disabledButton = screen.getByRole("button", { name: "Unsubscribe (Ctrl+U)" });
    expect(disabledButton).toBeDisabled();
    const disabledTooltip = disabledButton.closest(".tooltip-anchor")?.querySelector('[role="tooltip"]');
    expect(disabledTooltip).toHaveTextContent("No unsubscribe link");

    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "u", metaKey: true }));
    });
    expect(screen.queryByRole("dialog", { name: "Unsubscribe" })).not.toBeInTheDocument();
  });
});

describe("bulk sender decisions in the context panel", () => {
  useConversationFixture();

  it("archives every Inbox conversation from the sender, including ones the list has not loaded, with Undo", async () => {
    vi.spyOn(mailClient, "senderHistory").mockResolvedValue({
      receivedCount: 3, readCount: 1, firstAt: "2026-06-01T00:00:00Z", lastSentAt: null, recentReceivedAt: [],
      inboxThreadIds: ["welcome", "roadmap", "not-loaded"], threads: [],
    });
    const mutateThreads = vi.spyOn(mailClient, "mutateThreads").mockResolvedValue();
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    const panel = await screen.findByRole("complementary", { name: "Conversation context" });
    const sender = await within(panel).findByRole("region", { name: "Recent emails" });
    expect(within(panel).getByRole("region", { name: "Sender checks" })).toBeInTheDocument();

    fireEvent.click(within(sender).getByRole("button", { name: "Sender actions" }));
    await act(async () => {
      within(sender).getByRole("menuitem", { name: "Archive 3 conversations in Inbox" }).click();
    });
    await waitFor(() => expect(mutateThreads).toHaveBeenCalledWith([
      { kind: "archive", threadId: "welcome", value: true },
      { kind: "archive", threadId: "roadmap", value: true },
      { kind: "archive", threadId: "not-loaded", value: true },
    ]));
    expect(await screen.findByRole("status")).toHaveTextContent("Archived 3 conversations");

    await act(async () => {
      screen.getByRole("button", { name: "Undo" }).click();
    });
    await waitFor(() => expect(mutateThreads).toHaveBeenLastCalledWith([
      { kind: "archive", threadId: "welcome", value: false },
      { kind: "archive", threadId: "roadmap", value: false },
      { kind: "archive", threadId: "not-loaded", value: false },
    ]));
  });

  it("marks a file's source conversation as spam from Files, re-reads the list, and Undo restores it", async () => {
    const file = { accountId: "you@example.com", messageId: "files-spam", threadId: "not-loaded", subject: "Invoice", sentAt: "2026-10-01T12:00:00Z", sender: "Mallory <mallory@example.net>", direction: "received" as const, attachment: { id: "bad", filename: "invoice.pdf.exe", mimeType: "application/octet-stream", size: 9000 }, starred: false, availability: "download" as const };
    const listFiles = vi.spyOn(mailClient, "listFiles").mockResolvedValue({ files: [file], total: 1 });
    const mutateThreads = vi.spyOn(mailClient, "mutateThreads").mockResolvedValue();
    render(<App />);
    await screen.findByRole("region", { name: "Inbox" });
    fireEvent.click(within(screen.getByRole("navigation", { name: "Mailboxes" })).getByRole("button", { name: "Files (6)" }));
    const details = await screen.findByRole("complementary", { name: "File context" });
    const markSpam = await within(details).findByRole("button", { name: "Mark Spam" });
    const readsBefore = listFiles.mock.calls.length;
    listFiles.mockResolvedValue({ files: [], total: 0 });

    await act(async () => { markSpam.click(); });
    await waitFor(() => expect(mutateThreads).toHaveBeenCalledWith([{ kind: "spam", threadId: "not-loaded", value: true }]));
    expect(await screen.findByRole("status")).toHaveTextContent("Conversation marked as spam");
    await waitFor(() => expect(listFiles.mock.calls.length).toBeGreaterThan(readsBefore));
    await waitFor(() => expect(within(details).queryByRole("button", { name: "Mark Spam" })).not.toBeInTheDocument());

    const readsAfterSpam = listFiles.mock.calls.length;
    await act(async () => { screen.getByRole("button", { name: "Undo" }).click(); });
    await waitFor(() => expect(mutateThreads).toHaveBeenLastCalledWith([{ kind: "spam", threadId: "not-loaded", value: false }], { undoBlocks: [] }));
    await waitFor(() => expect(listFiles.mock.calls.length).toBeGreaterThan(readsAfterSpam));
  });

  it("mutes the sender from a dialog, archiving their Inbox mail, and Undo puts everything back", async () => {
    vi.spyOn(mailClient, "senderHistory").mockResolvedValue({
      receivedCount: 2, readCount: 0, firstAt: "2026-06-01T00:00:00Z", lastSentAt: null, recentReceivedAt: [],
      inboxThreadIds: ["welcome", "roadmap"], threads: [],
    });
    const mute = vi.spyOn(mailClient, "muteSender");
    const remove = vi.spyOn(mailClient, "deleteSenderRule");
    const mutateThreads = vi.spyOn(mailClient, "mutateThreads");
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    const sender = await screen.findByRole("region", { name: "Recent emails" });
    fireEvent.click(within(sender).getByRole("button", { name: "Sender actions" }));
    await act(async () => {
      within(sender).getByRole("menuitem", { name: "Mute…" }).click();
    });
    const dialog = await screen.findByRole("dialog", { name: "Mute Sender" });
    const email = within(dialog).getByRole("option", { name: /^Address / }).textContent!.replace(/^Address /, "");
    expect(mute).not.toHaveBeenCalled();
    await act(async () => {
      within(dialog).getByRole("button", { name: "Mute Sender" }).click();
    });
    await waitFor(() => expect(mute).toHaveBeenCalledWith(expect.any(String), "address", email, ["welcome", "roadmap"]));
    const muteResult = mute.mock.results[0];
    if (!muteResult) throw new Error("expected mute result");
    const result = await muteResult.value;
    expect(result.archivedThreadIds).toEqual(["welcome", "roadmap"]);
    expect(await screen.findByRole("status")).toHaveTextContent(`Muted ${email} and archived 2 conversations`);
    expect(screen.queryByRole("dialog", { name: "Mute Sender" })).not.toBeInTheDocument();

    mutateThreads.mockClear();
    await act(async () => {
      screen.getByRole("button", { name: "Undo" }).click();
    });
    await waitFor(() => expect(remove).toHaveBeenCalledWith(result.rule.id));
    await waitFor(() => expect(mutateThreads).toHaveBeenCalledWith(expect.arrayContaining([
      { kind: "archive", threadId: "welcome", value: false },
      { kind: "archive", threadId: "roadmap", value: false },
      ...result.unreadThreadIds.map((threadId: string) => ({ kind: "read", threadId, value: false })),
    ])));
    expect(await mailClient.listSenderRules()).toEqual([]);
  });

  it("unmutes a muted sender from the panel", async () => {
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    const sender = await screen.findByRole("region", { name: "Recent emails" });
    fireEvent.click(within(sender).getByRole("button", { name: "Sender actions" }));
    await act(async () => {
      within(sender).getByRole("menuitem", { name: "Mute…" }).click();
    });
    const dialog = await screen.findByRole("dialog", { name: "Mute Sender" });
    // Keep this conversation open by leaving the Inbox as it is.
    const archive = within(dialog).queryByRole("checkbox");
    if (archive) fireEvent.click(archive);
    await act(async () => {
      within(dialog).getByRole("button", { name: "Mute Sender" }).click();
    });
    const muted = await screen.findByRole("region", { name: "Recent emails" });
    expect(await within(muted).findByText("Muted", { exact: true })).toBeInTheDocument();
    fireEvent.click(within(muted).getByRole("button", { name: "Sender actions" }));
    const unmute = within(muted).getByRole("menuitem", { name: "Unmute" });
    await act(async () => {
      unmute.click();
    });
    expect(await screen.findByRole("status")).toHaveTextContent(/^Unmuted /);
    expect(await mailClient.listSenderRules()).toEqual([]);
  });

  it("creates a split for the sender from a dialog and reports it", async () => {
    const create = vi.spyOn(mailClient, "createSplitInbox");
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    const sender = await screen.findByRole("region", { name: "Recent emails" });
    fireEvent.click(within(sender).getByRole("button", { name: "Sender actions" }));
    await act(async () => {
      within(sender).getByRole("menuitem", { name: "New Split…" }).click();
    });
    const dialog = await screen.findByRole("dialog", { name: "New Split" });
    expect(create).not.toHaveBeenCalled();
    await act(async () => {
      within(dialog).getByRole("button", { name: "Create Split" }).click();
    });
    await waitFor(() => expect(create).toHaveBeenCalledWith(expect.any(String), "pattern", expect.stringContaining("@"), expect.any(String)));
    expect(await screen.findByRole("status")).toHaveTextContent(/^Created the .+ split$/);
    expect(screen.queryByRole("dialog", { name: "New Split" })).not.toBeInTheDocument();
    const createResult = create.mock.results[0];
    if (!createResult) throw new Error("expected createSplitInbox result");
    const created = await createResult.value;
    await mailClient.deleteSplitInbox(created.id);
  });
});

describe("contextual undo shortcuts", () => {
  useConversationFixture();

  it("undoes a newer mail action before an older pending send, then cancels that send", async () => {
    const draft: Draft = { id: "undo-draft", revision: 1, account: "you@example.com", mode: "new", sourceId: null, threadId: null, replyId: null, references: [], to: "jane@example.com", cc: "", bcc: "", subject: "Queued message", body: "Hello", attachments: [], updatedAt: Date.now() };
    let pending: OutboxItem[] = [{ id: "undo-send", draft, state: "undo_pending", deadline: Date.now() + 60000, error: null }];
    vi.spyOn(mailClient, "listOutbox").mockImplementation(async () => pending);
    const cancel = vi.spyOn(mailClient, "cancelSend").mockImplementation(async () => { pending = []; return draft; });
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    await screen.findByRole("button", { name: "Undo Send" });
    await archiveSelected();
    fireEvent.keyDown(document.body, { key: "z" });
    await screen.findByRole("option", { name: /Welcome to ThreeStrands/ });
    expect(cancel).not.toHaveBeenCalled();
    fireEvent.keyDown(document.body, { key: "z", ctrlKey: true });
    const composer = await screen.findByRole("dialog", { name: "New Message" });
    expect(cancel).toHaveBeenCalledExactlyOnceWith("undo-send");
    const subject = within(composer).getByRole("textbox", { name: "Subject" });
    expect(subject).toHaveValue("Queued message");
    fireEvent.keyDown(subject, { key: "z", metaKey: true });
    expect(cancel).toHaveBeenCalledTimes(1);
  });

  it.each(["keyboard", "toast"])("undoes task completion through %s and consumes the shared undo once", async (method) => {
    localStorage.setItem("threestrands.tasks.view", "All");
    localStorage.setItem("threestrands.tasks.layout", "board");
    const task = threadTask({ id: "undo-task", accountId: "you@example.com", title: "Undo task", status: "in_progress", createdAt: "2026-09-01T00:00:00Z", updatedAt: "2026-09-01T00:00:00Z" });
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([task]);
    const status = vi.spyOn(mailClient, "setTaskStatus").mockImplementation(async (_id, state) => ({ ...task, status: state }));
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    fireEvent.keyDown(document.body, { key: "3" });
    await screen.findByText("Undo task", { selector: "strong" });
    fireEvent.click(screen.getByRole("button", { name: "Change status of Undo task" }));
    fireEvent.click(screen.getByRole("menuitemradio", { name: "Done" }));
    const undo = await screen.findByRole("button", { name: "Undo" });
    if (method === "toast") fireEvent.click(undo);
    else fireEvent.keyDown(document.body, { key: "z" });
    await waitFor(() => expect(status).toHaveBeenLastCalledWith(task.id, "in_progress"));
    expect(status).toHaveBeenCalledTimes(2);
    expect(screen.queryByRole("button", { name: "Undo" })).not.toBeInTheDocument();
    fireEvent.keyDown(document.body, { key: "z" });
    expect(status).toHaveBeenCalledTimes(2);
  });
});

describe("Escape dismissal", () => {
  beforeEach(() => resetDemoThreads());

  afterEach(cleanup);

  it("leaves a task search intact on Escape and restores workspace shortcuts", async () => {
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    const tasks = screen.getByRole("button", { name: "Tasks (3)" });
    fireEvent.click(tasks);
    const search = await screen.findByRole("searchbox", { name: "Search tasks" });
    fireEvent.change(search, { target: { value: "Unfinished" } });
    search.focus();
    fireEvent.keyDown(search, { key: "1" });
    expect(tasks).toHaveClass("active");
    fireEvent.keyDown(search, { key: "Escape" });
    expect(search).not.toHaveFocus();
    expect(search).toHaveValue("Unfinished");
    expect(tasks).toHaveClass("active");
    fireEvent.keyDown(document.activeElement!, { key: "1" });
    await waitFor(() => expect(screen.getByRole("button", { name: "Inbox (1)" })).toHaveClass("active"));
  });

  // The sidebar buttons share one navigation handler; a mail view, a calendar view and a task view cover its paths.
  it.each(["Inbox (1)", "Calendar (2)", "Tasks (3)"])("saves a new message before sidebar navigation to %s", async (destination) => {
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    const compose = screen.getByRole("button", { name: "New Message (c)" });
    const inbox = screen.getByRole("button", { name: "Inbox (1)" });
    fireEvent.click(compose);
    const subject = await screen.findByRole("textbox", { name: "Subject" });
    expect(compose).toHaveClass("active");
    expect(inbox).not.toHaveClass("active");
    fireEvent.change(subject, { target: { value: "Keep this draft" } });

    const target = screen.getByRole("button", { name: destination });
    fireEvent.click(target);
    await waitFor(() => expect(target).toHaveClass("active"));
    expect(compose).not.toHaveClass("active");
    expect(screen.queryByRole("textbox", { name: "Subject" })).not.toBeInTheDocument();
    expect(await mailClient.listDrafts()).toEqual(expect.arrayContaining([expect.objectContaining({ subject: "Keep this draft" })]));

    fireEvent.click(inbox);
    await waitFor(() => expect(inbox).toHaveClass("active"));
    fireEvent.click(screen.getByRole("button", { name: "Notes (4)" }));
    await waitFor(() => expect(screen.getByRole("button", { name: "Notes (4)" })).toHaveClass("active"));
  });

  it("keeps the draft open when saving before sidebar navigation fails", async () => {
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    fireEvent.click(screen.getByRole("button", { name: "New Message (c)" }));
    const subject = await screen.findByRole("textbox", { name: "Subject" });
    fireEvent.change(subject, { target: { value: "Unsaved draft" } });
    const save = vi.spyOn(mailClient, "saveDraft").mockRejectedValue(new Error("Draft save unavailable"));
    try {
      const notes = screen.getByRole("button", { name: "Notes (4)" });
      fireEvent.click(notes);
      await screen.findAllByText(/Draft save unavailable/);
      expect(notes).not.toHaveClass("active");
      expect(screen.getByRole("button", { name: "New Message (c)" })).toHaveClass("active");
      expect(subject).toHaveValue("Unsaved draft");
    } finally {
      save.mockRestore();
    }
    fireEvent.click(screen.getByRole("button", { name: "Inbox (1)" }));
    await waitFor(() => expect(screen.getByRole("button", { name: "Inbox (1)" })).toHaveClass("active"));
    expect(await mailClient.listDrafts()).toEqual(expect.arrayContaining([expect.objectContaining({ subject: "Unsaved draft" })]));
  });

  it("closes the composer when focus is in a field", async () => {
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    fireEvent.click(screen.getByRole("button", { name: "New Message (c)" }));

    const recipient = await screen.findByRole("textbox", { name: "To" });
    recipient.focus();
    fireEvent.keyDown(recipient, { key: "Escape" });

    await waitFor(() =>
      expect(screen.queryByRole("dialog", { name: "New Message" })).not.toBeInTheDocument(),
    );
    expect(screen.getByRole("region", { name: "Conversation" })).toBeInTheDocument();
  });

  it("closes only the topmost popup when overlays are stacked", async () => {
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    fireEvent.click(screen.getByRole("button", { name: "New Message (c)" }));
    const composer = await screen.findByRole("dialog", { name: "New Message" });
    fireEvent.click(screen.getByRole("button", { name: "Command Palette (Ctrl+K)" }));

    const filter = await screen.findByRole("textbox", { name: "Filter Commands" });
    fireEvent.keyDown(filter, { key: "Escape" });

    await waitFor(() =>
      expect(screen.queryByRole("dialog", { name: "Command Palette" })).not.toBeInTheDocument(),
    );
    expect(composer).toBeInTheDocument();
  });
});
