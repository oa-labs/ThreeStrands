import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "./App";
import { attachmentSharingClient } from "./attachmentSharingClient";
import { mailClient } from "./data/client";
import type { ThreadTask } from "./domain";
import { SEARCH_DEBOUNCE_MS } from "./SearchField";
import { contactProfile } from "./test/contactProfile";
import { advance, findOpenConversation, resetDemoThreads, selectFolder, useConversationFixture, withWorkAccount } from "./test/appHarness";

vi.mock("./openExternal", () => ({ openUrl: vi.fn(() => Promise.resolve()) }));

// Spies on the shared mail client outlive the test that made them unless they
// are restored, and a later test then reads the mocked answer (for example a
// stubbed Keep in Touch list changes the Contacts badge). Restore after every
// test so the file passes in any order.
afterEach(() => {
  vi.restoreAllMocks();
});

describe("trash and batch actions", () => {
  beforeEach(() => resetDemoThreads({ labels: true, stars: true }));

  afterEach(cleanup);

  // One key stands for the batch path; archive, read and star batches have their own tests below.
  it("applies trash to checked conversations rather than the highlighted conversation", async () => {
    const key = "#";
    const kind = "trash";
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    fireEvent.keyDown(document.body, { key: "x" });
    fireEvent.keyDown(document.body, { key: "j" });
    fireEvent.keyDown(document.body, { key: "x" });
    fireEvent.keyDown(document.body, { key: "j" });
    expect(screen.getByText("2 selected")).toBeInTheDocument();
    const mutate = vi.spyOn(mailClient, "mutateThreads");
    try {
      fireEvent.keyDown(document.body, { key });
      await waitFor(() => expect(mutate).toHaveBeenCalledWith(expect.arrayContaining([
        expect.objectContaining({ threadId: "welcome", kind }),
        expect.objectContaining({ threadId: "roadmap", kind }),
      ])));
      expect(mutate.mock.calls.find(([items]) => items.some((item) => item.kind === kind))![0]).toHaveLength(2);
    } finally { mutate.mockRestore(); }
  });

  // batchReadValue and batchStarValue (commandContextRules.test.ts) pick the value; the App
  // only has to route u and s from a checked batch to the mutation.
  it("sends a mixed batch's u and s keys to one consistent read and starred value", async () => {
    localStorage.setItem("threestrands.settings.autoReadDelaySeconds", "60");
    await mailClient.mutateThread({ kind: "read", threadId: "welcome", value: false });
    await mailClient.mutateThread({ kind: "read", threadId: "roadmap", value: true });
    await mailClient.mutateThread({ kind: "star", threadId: "welcome", value: true });
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    fireEvent.keyDown(document.body, { key: "x" });
    fireEvent.keyDown(document.body, { key: "j" });
    fireEvent.keyDown(document.body, { key: "x" });
    const mutate = vi.spyOn(mailClient, "mutateThreads");
    try {
      for (const [key, kind, value] of [["u", "read", true], ["s", "star", true]] as const) {
        mutate.mockClear();
        fireEvent.keyDown(document.body, { key });
        await waitFor(() => expect(mutate).toHaveBeenCalledWith([
          { kind, threadId: "welcome", value }, { kind, threadId: "roadmap", value },
        ]));
        await waitFor(async () => {
          const thread = await mailClient.getThread("roadmap");
          expect(kind === "read" ? !thread.thread.unread : thread.thread.starred).toBe(value);
        });
      }
    } finally { mutate.mockRestore(); localStorage.removeItem("threestrands.settings.autoReadDelaySeconds"); }
  });

  it("labels checked conversations, selects all visible conversations, and clears selection with Escape", async () => {
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    fireEvent.keyDown(document.body, { key: "x" });
    fireEvent.keyDown(document.body, { key: "j" });
    fireEvent.keyDown(document.body, { key: "x" });
    fireEvent.keyDown(document.body, { key: "j" });
    fireEvent.keyDown(document.body, { key: "l" });
    const labels = await screen.findByRole("dialog", { name: "Manage Labels" });
    const mutate = vi.spyOn(mailClient, "mutateThreads");
    try {
      fireEvent.click(within(labels).getByRole("option", { name: "Work" }));
      await waitFor(() => expect(mutate).toHaveBeenCalledWith(expect.arrayContaining([
        expect.objectContaining({ threadId: "welcome", kind: "label", labelId: "work" }),
        expect.objectContaining({ threadId: "roadmap", kind: "label", labelId: "work" }),
      ])));
      fireEvent.keyDown(within(labels).getByRole("button", { name: "Close" }), { key: "Escape" });
      expect(screen.getByText("2 selected")).toBeInTheDocument();
      fireEvent.keyDown(document.body, { key: "a", metaKey: true });
      expect(screen.getByText("3 selected")).toBeInTheDocument();
      fireEvent.keyDown(document.body, { key: "Escape" });
      expect(screen.queryByRole("toolbar", { name: "Batch actions" })).not.toBeInTheDocument();
    } finally { mutate.mockRestore(); }
  });

  it("selects only the conversations visible through the active filters", async () => {
    await mailClient.mutateThread({ kind: "star", threadId: "roadmap", value: true });
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    fireEvent.keyDown(document.body, { key: "S", shiftKey: true });
    fireEvent.keyDown(document.body, { key: "a", ctrlKey: true });
    expect(screen.getByText("1 selected")).toBeInTheDocument();
    expect(screen.getByRole("checkbox", { name: "Select All Conversations" })).toBeChecked();
    expect(screen.getByRole("checkbox", { name: "Select All Conversations" })).not.toBePartiallyChecked();
  });

  it("moves the open conversation to trash and can undo it", async () => {
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");

    await act(async () => {
      screen.getByRole("button", { name: "Trash (#)" }).click();
    });
    expect(await screen.findByRole("status")).toHaveTextContent("Conversation moved to trash");
    expect(screen.queryByRole("heading", { name: "Welcome to ThreeStrands" })).not.toBeInTheDocument();

    await act(async () => {
      screen.getByRole("button", { name: "Undo" }).click();
    });
    expect(await findOpenConversation("Welcome to ThreeStrands")).toBeInTheDocument();
  });

  it("marks the open conversation as spam with ! and can undo it", async () => {
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");

    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", {
        key: "!",
        code: "Digit1",
        shiftKey: true,
      }));
    });
    expect(await screen.findByRole("status")).toHaveTextContent("Conversation marked as spam");
    expect(screen.queryByRole("heading", { name: "Welcome to ThreeStrands" })).not.toBeInTheDocument();

    await act(async () => {
      screen.getByRole("button", { name: "Undo" }).click();
    });
    expect(await findOpenConversation("Welcome to ThreeStrands")).toBeInTheDocument();
  });

  it("offers Not Spam in place of Mark Spam for a conversation in Spam, runs it with !, and Undo restores it", async () => {
    const listThreadsPage = mailClient.listThreadsPage.bind(mailClient);
    vi.spyOn(mailClient, "listThreadsPage").mockImplementation(async (...args) => {
      const page = await listThreadsPage(...args);
      return { ...page, threads: page.threads.map((thread) => ({ ...thread, labels: [...thread.labels.filter((label) => label !== "INBOX"), "SPAM"] })) };
    });
    const mutateThreads = vi.spyOn(mailClient, "mutateThreads");
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    expect(screen.queryByRole("button", { name: "Mark Spam (!)" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Not Spam (!)" })).toBeInTheDocument();

    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "!", code: "Digit1", shiftKey: true }));
    });
    await waitFor(() => expect(mutateThreads).toHaveBeenCalledWith([expect.objectContaining({ kind: "spam", value: false })]));
    expect(await screen.findByRole("status")).toHaveTextContent("Moved to Inbox");

    await act(async () => {
      screen.getByRole("button", { name: "Undo" }).click();
    });
    await waitFor(() => expect(mutateThreads).toHaveBeenLastCalledWith([expect.objectContaining({ kind: "spam", value: true })], { restoreBlocks: [] }));
  });

  it("archives every conversation checked for batch actions", async () => {
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");

    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "x" }));
    });
    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "j" }));
    });
    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "x" }));
    });
    expect(await screen.findByText("2 selected")).toBeInTheDocument();

    await act(async () => {
      screen.getByRole("button", { name: "Archive" }).click();
    });

    expect(await screen.findByRole("status")).toHaveTextContent("Archived 2 conversations");
    expect(screen.queryByText("2 selected")).not.toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Welcome to ThreeStrands" })).not.toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Phase 1: read and triage" })).not.toBeInTheDocument();
    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "E", shiftKey: true }));
    });
    expect(await screen.findByRole("option", { name: /Welcome to ThreeStrands/ })).toBeInTheDocument();
    expect(await screen.findByRole("option", { name: /Phase 1: read and triage/ })).toBeInTheDocument();
  });

  it("flips the batch star action once every checked conversation is starred", async () => {
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");

    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "x" }));
    });

    const toolbar = screen.getByRole("toolbar", { name: "Batch actions" });
    expect(within(toolbar).getByText("1 selected")).toBeInTheDocument();
    await act(async () => {
      within(toolbar).getByRole("button", { name: "Star" }).click();
    });
    const starredToolbar = screen.getByRole("toolbar", { name: "Batch actions" });
    expect(within(starredToolbar).getByText("1 selected")).toBeInTheDocument();
    expect(within(starredToolbar).getByRole("button", { name: "Unstar" })).toBeInTheDocument();
  });
});

describe("Drafts folder", () => {
  beforeEach(() => resetDemoThreads());

  afterEach(cleanup);

  it("discards drafts with # from the Drafts list and from the open draft", async () => {
    await mailClient.createDraft("new");
    await mailClient.createDraft("new");
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    selectFolder("Drafts");
    expect(await screen.findByRole("heading", { name: "2 drafts" })).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Welcome to ThreeStrands" })).not.toBeInTheDocument();

    const [first] = screen.getAllByRole("option", { name: /\(no subject\)/ });
    if (!first) throw new Error("expected draft option");
    first.focus();
    fireEvent.keyDown(first, { key: "#", code: "Digit3", shiftKey: true });
    expect(await screen.findByRole("heading", { name: "1 draft" })).toBeInTheDocument();

    fireEvent.click(screen.getByRole("option", { name: /\(no subject\)/ }));
    const discard = await screen.findByRole("button", { name: "Discard Draft" });
    discard.focus();
    fireEvent.keyDown(discard, { key: "#", code: "Digit3", shiftKey: true });
    await waitFor(() => expect(screen.queryByRole("button", { name: "Discard Draft" })).not.toBeInTheDocument());
    expect(await screen.findByRole("heading", { name: "0 drafts" })).toBeInTheDocument();

    selectFolder("Inbox");
    expect(await findOpenConversation("Welcome to ThreeStrands")).toBeInTheDocument();
  });

  it("lists drafts like conversations and discards several at once with Undo", async () => {
    for (const subject of ["First", "Second", "Third"]) {
      const draft = await mailClient.createDraft("new");
      await mailClient.saveDraft({ ...draft, subject, to: "Jane <jane@example.com>", body: `${subject} body` });
    }
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    selectFolder("Drafts");
    expect(await screen.findByRole("heading", { name: "3 drafts" })).toBeInTheDocument();
    const list = screen.getByRole("listbox", { name: /Drafts/ });
    const rows = within(list).getAllByRole("option");
    expect(rows).toHaveLength(3);
    for (const row of rows) expect(row).toHaveClass("thread-row");
    expect(rows[0]).toHaveTextContent("To Jane");
    const firstRow = rows[0];
    const thirdRow = rows[2];
    if (!firstRow || !thirdRow) throw new Error("expected draft rows");

    fireEvent.click(firstRow, { metaKey: true });
    fireEvent.click(thirdRow, { shiftKey: true });
    const toolbar = screen.getByRole("toolbar", { name: "Batch actions" });
    expect(toolbar).toHaveTextContent("3 selected");
    expect(screen.queryByRole("textbox", { name: "Subject" })).not.toBeInTheDocument();

    // Discards at once, like the inbox's Trash, and offers Undo instead of asking first.
    fireEvent.click(within(toolbar).getByRole("button", { name: "Discard" }));
    expect(await screen.findByRole("heading", { name: "0 drafts" })).toBeInTheDocument();
    expect(screen.getByText("3 drafts discarded")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    expect(await screen.findByRole("heading", { name: "3 drafts" })).toBeInTheDocument();
    expect(within(screen.getByRole("listbox", { name: /Drafts/ })).getAllByRole("option").map((row) => row.textContent)).toEqual(
      expect.arrayContaining([expect.stringContaining("First"), expect.stringContaining("Second"), expect.stringContaining("Third")]),
    );

    for (const row of within(screen.getByRole("listbox", { name: /Drafts/ })).getAllByRole("option")) fireEvent.click(row, { metaKey: true });
    fireEvent.click(within(screen.getByRole("toolbar", { name: "Batch actions" })).getByRole("button", { name: "Discard" }));
    expect(await screen.findByRole("heading", { name: "0 drafts" })).toBeInTheDocument();
    expect(screen.queryByRole("toolbar", { name: "Batch actions" })).not.toBeInTheDocument();
    selectFolder("Inbox");
    expect(await findOpenConversation("Welcome to ThreeStrands")).toBeInTheDocument();
  });

  it("selects every draft with the checkbox and clears the selection with Escape", async () => {
    await mailClient.createDraft("new");
    await mailClient.createDraft("new");
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    selectFolder("Drafts");
    expect(await screen.findByRole("heading", { name: "2 drafts" })).toBeInTheDocument();
    const firstDraft = screen.getAllByRole("option")[0];
    if (!firstDraft) throw new Error("expected draft option");
    fireEvent.click(firstDraft, { metaKey: true });
    const selectAll = screen.getByRole("checkbox", { name: "Select All Drafts" });
    expect(selectAll).toBePartiallyChecked();
    fireEvent.click(selectAll);
    expect(screen.getByRole("toolbar", { name: "Batch actions" })).toHaveTextContent("2 selected");
    fireEvent.keyDown(window, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("toolbar", { name: "Batch actions" })).not.toBeInTheDocument());
    for (const draft of await mailClient.listDrafts()) await mailClient.discardDraft(draft.id);
    selectFolder("Inbox");
    expect(await findOpenConversation("Welcome to ThreeStrands")).toBeInTheDocument();
  });

  it("selects several Outbox messages and returns or discards the ones each action fits", async () => {
    const base = await mailClient.createDraft("new");
    const draft = { ...base, to: "Jane <jane@example.com>", subject: "Quarterly notes" };
    const report = { operationId: "scheduled", ownerInstallationId: "self", ownerSyncDeviceId: null, ownerNameAtCreation: "Desktop", account: draft.account, subject: "Later", scheduledAt: Date.now() + 3_600_000, timeZone: "UTC", state: "scheduled" as const, blockedReason: null, reportRevision: 1, statusChangedAt: 1 };
    const items = [
      { id: "failed", draft: { ...draft, subject: "Bounced" }, state: "failed" as const, deadline: 0, error: "Rejected" },
      { id: "scheduled", draft: { ...draft, subject: "Later" }, state: "scheduled" as const, deadline: Date.now() + 3_600_000, error: null, schedule: { report, canManage: true, visibility: "local" } },
    ];
    vi.spyOn(mailClient, "listOutbox").mockResolvedValue(items);
    const cancel = vi.spyOn(mailClient, "cancelSend").mockResolvedValue(draft);
    const recover = vi.spyOn(mailClient, "recoverSend").mockResolvedValue(draft);
    const discard = vi.spyOn(mailClient, "discardDraft").mockResolvedValue();
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    selectFolder("Outbox");
    const bounced = await screen.findByRole("option", { name: /Bounced/ });
    fireEvent.click(bounced, { metaKey: true });
    fireEvent.click(screen.getByRole("option", { name: /Later/ }), { shiftKey: true });
    const toolbar = screen.getByRole("toolbar", { name: "Batch actions" });
    expect(toolbar).toHaveTextContent("2 selected");

    const restore = vi.spyOn(mailClient, "restoreDraft").mockResolvedValue(draft);
    fireEvent.click(within(toolbar).getByRole("button", { name: "Discard 1 Failed Messages" }));
    await waitFor(() => expect(discard).toHaveBeenCalledWith(draft.id));
    expect(recover).toHaveBeenCalledWith("failed");
    expect(cancel).not.toHaveBeenCalled();
    expect(await screen.findByText("Failed message discarded")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(restore).toHaveBeenCalledWith(draft.id));
    restore.mockRestore();

    fireEvent.click(screen.getByRole("option", { name: /Later/ }), { metaKey: true });
    cancel.mockRejectedValueOnce(new Error("Delivery has already started"));
    fireEvent.click(within(screen.getByRole("toolbar", { name: "Batch actions" })).getByRole("button", { name: "Return 1 to Drafts" }));
    expect(await screen.findByText(/1 message couldn't be returned to Drafts: Error: Delivery has already started/)).toBeInTheDocument();
    expect(cancel).toHaveBeenCalledWith("scheduled");
    expect(screen.queryByRole("textbox", { name: "Subject" })).not.toBeInTheDocument();

    vi.mocked(mailClient.listOutbox).mockRestore();
    discard.mockRestore();
    await mailClient.discardDraft(base.id);
    selectFolder("Inbox");
    expect(await findOpenConversation("Welcome to ThreeStrands")).toBeInTheDocument();
  });

  it("brings back a draft discarded with # when z is pressed", async () => {
    const draft = await mailClient.createDraft("new");
    await mailClient.saveDraft({ ...draft, subject: "Keep me after all" });
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    selectFolder("Drafts");
    const row = await screen.findByRole("option", { name: /Keep me after all/ });
    row.focus();
    fireEvent.keyDown(row, { key: "#", code: "Digit3", shiftKey: true });
    expect(await screen.findByRole("heading", { name: "0 drafts" })).toBeInTheDocument();
    expect(screen.getByText("Draft discarded")).toBeInTheDocument();
    fireEvent.keyDown(document.body, { key: "z" });
    expect(await screen.findByRole("option", { name: /Keep me after all/ })).toBeInTheDocument();
    for (const listed of await mailClient.listDrafts()) await mailClient.discardDraft(listed.id);
    selectFolder("Inbox");
    expect(await findOpenConversation("Welcome to ThreeStrands")).toBeInTheDocument();
  });

  it("releases a newly queued standalone body until its Outbox row is opened", async () => {
    const draft = await mailClient.createDraft("new");
    await mailClient.saveDraft({ ...draft, subject: "Body loaded on demand", to: "jane@example.com", body: "Keep the full message on disk" });
    const get = vi.spyOn(mailClient, "getOutboxItem");
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    selectFolder("Drafts");
    fireEvent.click(await screen.findByRole("option", { name: /Body loaded on demand/ }));
    const composer = await screen.findByRole("dialog", { name: "New Message" });
    fireEvent.click(within(composer).getByRole("button", { name: "Send" }));
    await screen.findByRole("button", { name: "Undo Send" });
    expect(get).not.toHaveBeenCalled();
    selectFolder("Outbox");
    await waitFor(() => expect(get).toHaveBeenCalledTimes(1));
    const [queued] = await mailClient.listOutbox();
    if (!queued) throw new Error("expected queued outbox item");
    expect(get).toHaveBeenCalledWith(queued.id);
    selectFolder("Inbox");
    await findOpenConversation("Welcome to ThreeStrands");
    selectFolder("Outbox");
    await waitFor(() => expect(get).toHaveBeenCalledTimes(2));
    selectFolder("Inbox");
    await findOpenConversation("Welcome to ThreeStrands");
    get.mockRestore();
  });

  it("switches folders from the menu while a draft is open and keeps unsaved edits", async () => {
    await mailClient.createDraft("new");
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    selectFolder("Drafts");
    fireEvent.click(await screen.findByRole("option", { name: /\(no subject\)/ }));
    const subject = await screen.findByRole("textbox", { name: "Subject" });
    fireEvent.click(subject);
    fireEvent.change(subject, { target: { value: "Unsaved plans" } });

    selectFolder("Outbox");
    expect(await screen.findByRole("heading", { name: /outgoing$/ })).toBeInTheDocument();
    expect(screen.queryByRole("textbox", { name: "Subject" })).not.toBeInTheDocument();

    selectFolder("Drafts");
    expect(await screen.findByRole("option", { name: /Unsaved plans/ })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("option", { name: /Unsaved plans/ }));
    await screen.findByRole("textbox", { name: "Subject" });

    selectFolder("Inbox");
    expect(await findOpenConversation("Welcome to ThreeStrands")).toBeInTheDocument();
    await waitFor(() => expect(screen.queryByRole("textbox", { name: "Subject" })).not.toBeInTheDocument());
  });

  it("opens a conversation clicked in the list while a new message is open and keeps the draft", async () => {
    const roadmap = await mailClient.getThread("roadmap");
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    fireEvent.click(screen.getByRole("button", { name: "New Message (c)" }));
    const subject = await screen.findByRole("textbox", { name: "Subject" });
    fireEvent.click(subject);
    fireEvent.change(subject, { target: { value: "Half-written note" } });

    const inbox = screen.getByRole("listbox", { name: /Inbox/ });
    fireEvent.click(within(inbox).getByRole("option", { name: new RegExp(roadmap.thread.subject) }));

    expect(await findOpenConversation(roadmap.thread.subject)).toBeInTheDocument();
    await waitFor(() => expect(screen.queryByRole("textbox", { name: "Subject" })).not.toBeInTheDocument());
    selectFolder("Drafts");
    expect(await screen.findByRole("option", { name: /Half-written note/ })).toBeInTheDocument();
    for (const draft of await mailClient.listDrafts()) await mailClient.discardDraft(draft.id);
    selectFolder("Inbox");
    expect(await screen.findByRole("listbox", { name: /Inbox/ })).toBeInTheDocument();
  });
});

describe("search debounce", () => {
  useConversationFixture();

  afterEach(() => {
    localStorage.removeItem("threestrands.demoCorrespondence");
  });

  it("stays debounced once the outbox holds delivered history", async () => {
    const sentDraft = {
      id: "sent-draft", revision: 1, account: "demo@example.com", mode: "new", sourceId: null, threadId: null,
      replyId: null, references: [], to: "a@example.com", cc: "", bcc: "", subject: "Sent", body: "Hi",
      followUpTaskId: null, attachments: [], updatedAt: 0,
    };
    localStorage.setItem("threestrands.demoCorrespondence", JSON.stringify({
      drafts: [],
      outbox: [{ id: "sent-1", draft: sentDraft, state: "sent", deadline: 0, error: null }],
    }));
    const searchThreads = vi.spyOn(mailClient, "searchThreads");
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    await advance(50);

    fireEvent.keyDown(window, { key: "/" });
    const search = await screen.findByRole("textbox", { name: "Search Mail" });
    searchThreads.mockClear();
    await act(async () => {
      fireEvent.change(search, { target: { value: "r" } });
      fireEvent.change(search, { target: { value: "ro" } });
      fireEvent.change(search, { target: { value: "roa" } });
    });
    expect(searchThreads).not.toHaveBeenCalled();

    await advance(200);
    await waitFor(() => expect(searchThreads).toHaveBeenCalledTimes(1));
    expect(searchThreads).toHaveBeenCalledWith(expect.objectContaining({ query: "roa" }), undefined);
  });

  it("moves through matching conversations with Up and Down without leaving Search Mail", async () => {
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");

    fireEvent.keyDown(window, { key: "/" });
    const search = await screen.findByRole("textbox", { name: "Search Mail" });
    expect(search).toHaveFocus();

    fireEvent.change(search, { target: { value: "local" } });
    await advance(SEARCH_DEBOUNCE_MS);
    const list = within(screen.getByRole("listbox"));
    const first = await list.findByRole("option", { name: /Phase 1: read and triage/ });
    const second = await list.findByRole("option", { name: /Your inbox stays local/ });
    await waitFor(() => expect(first).toHaveAttribute("aria-selected", "true"));
    expect(screen.getByRole("heading", { name: "Phase 1: read and triage" })).toBeInTheDocument();

    fireEvent.keyDown(search, { key: "ArrowDown" });
    await waitFor(() => expect(second).toHaveAttribute("aria-selected", "true"));
    expect(await screen.findByRole("heading", { name: "Your inbox stays local" })).toBeInTheDocument();
    expect(search).toHaveFocus();

    fireEvent.keyDown(search, { key: "ArrowUp" });
    await waitFor(() => expect(first).toHaveAttribute("aria-selected", "true"));
    expect(await findOpenConversation("Phase 1: read and triage")).toBeInTheDocument();
    expect(search).toHaveFocus();
  });
});

describe("account selection persistence", () => {
  beforeEach(() => resetDemoThreads());

  afterEach(() => {
    cleanup();
    localStorage.removeItem("threestrands.settings.selectedAccountId");
    vi.restoreAllMocks();
  });

  it("restores both a selected account and All accounts after a restart", async () => {
    await withWorkAccount({ color: "#34A853" });

    const firstRun = render(<App />);
    const workAccount = await screen.findByRole("radio", { name: "Work" });
    fireEvent.click(workAccount);
    expect(localStorage.getItem("threestrands.settings.selectedAccountId")).toBe("work@example.com");
    expect(firstRun.container.querySelector(".mailbox-heading-context")).toHaveTextContent("Work");
    // Each workspace loads on first use, so wait for its header.
    fireEvent.click(screen.getByRole("button", { name: "Tasks (3)" }));
    await waitFor(() => expect(firstRun.container.querySelector(".tasks-sidebar-header")).toHaveTextContent("Work"));
    fireEvent.click(screen.getByRole("button", { name: "Contacts (5)" }));
    await waitFor(() => expect(firstRun.container.querySelector(".contacts-header")).toHaveTextContent("Work"));
    firstRun.unmount();

    const secondRun = render(<App />);
    await waitFor(() => expect(screen.getByRole("radio", { name: "Work" })).toHaveAttribute("aria-checked", "true"));
    // The restart reopens the workspace that was open, Contacts.
    await waitFor(() => expect(secondRun.container.querySelector(".contacts-header")).toHaveTextContent("Work"));
    fireEvent.click(screen.getByRole("button", { name: "Inbox (1)" }));
    fireEvent.click(screen.getByRole("radio", { name: /All accounts/i }));
    expect(localStorage.getItem("threestrands.settings.selectedAccountId")).toBe("all");
    expect(secondRun.container.querySelector(".mailbox-heading-context")).toHaveTextContent("All accounts");
    secondRun.unmount();

    render(<App />);
    await waitFor(() => expect(screen.getByRole("radio", { name: /All accounts/i })).toHaveAttribute("aria-checked", "true"));
  });

  it("creates a task for the chosen account from the combined task view", async () => {
    await withWorkAccount();
    const createTask = vi.spyOn(mailClient, "createTask").mockResolvedValue({
      id: "chosen-account-task", accountId: "work@example.com", threadId: null, sourceMessageId: null,
      subjectSnapshot: null, title: "Review plan", notes: null, kind: "action", dueKind: "none",
      dueValue: null, timeZone: null, repeatIntervalDays: null, status: "open", completionSource: null,
      evidenceText: null, waitAfter: null, createdAt: "2026-09-19T10:00:00Z", updatedAt: "2026-09-19T10:00:00Z", completedAt: null,
    } satisfies ThreadTask);
    localStorage.setItem("threestrands.settings.selectedAccountId", "all");
    render(<App />);
    expect(await screen.findByRole("region", { name: "Inbox" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Tasks (3)" }));
    const workspace = screen.getByRole("region", { name: "Tasks" });
    expect(workspace.querySelector(".tasks-sidebar-header")).toHaveTextContent("All accounts");
    fireEvent.click(within(workspace).getByRole("button", { name: "Add Task…" }));
    const form = screen.getByRole("dialog", { name: "Add Task" });
    // TaskEditorDialog.test.tsx owns the picker's rules; this checks the App passes its accounts and the choice on.
    fireEvent.change(within(form).getByRole("textbox", { name: "Task Title" }), { target: { value: "Review plan" } });
    fireEvent.change(within(form).getByRole("combobox", { name: "Account" }), { target: { value: "work@example.com" } });
    fireEvent.click(within(form).getByRole("button", { name: "Add Task" }));
    await waitFor(() => expect(createTask).toHaveBeenCalledWith({ accountId: "work@example.com", threadId: null, subjectSnapshot: null, title: "Review plan", kind: "action" }));
  });

  it("shows the account scope chip in the conversation reader header when multiple accounts exist", async () => {
    const [primary] = await withWorkAccount({ color: "#34A853" });
    localStorage.setItem("threestrands.settings.selectedAccountId", "all");
    const { container } = render(<App />);
    await waitFor(() => {
      const chip = container.querySelector<HTMLElement>(".reader-header .account-scope-chip");
      expect(chip).toHaveTextContent(primary!.email);
      expect(chip?.style.getPropertyValue("--scope-color")).toBe(primary!.color);
      expect(chip).not.toHaveClass("pulse");
    });
  });

  it("renders a gradient-only backdrop strip across all Mail columns when Header Backdrop is set to All Workspaces and places split tabs below the header", async () => {
    localStorage.setItem("threestrands.today.backdrop", "all");
    vi.spyOn(mailClient, "listSplitInboxes").mockResolvedValue([{
      id: "work-split", name: "Work", matchKind: "label", matchValue: "work", sortOrder: 0,
      createdAt: "2026-03-01T00:00:00Z", accountId: "demo@example.com",
    }]);
    vi.spyOn(mailClient, "listCalendarAccounts").mockResolvedValue([
      { email: "calendar@example.com", connectedAt: "2026-10-01T00:00:00Z", status: "connected" },
    ]);
    vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] });
    const { container } = render(<App />);
    await waitFor(() => {
      for (const selector of [".thread-header", ".reader-header", ".context-ai-row"]) {
        const backdrop = container.querySelector(`${selector} > .today-backdrop`);
        expect(backdrop, selector).toHaveClass("today-backdrop-gradient");
        expect(backdrop?.querySelector("svg"), selector).toBeNull();
      }
      const subjectHeading = container.querySelector(".reader-header h2");
      expect(subjectHeading).toHaveAttribute("title", subjectHeading?.textContent ?? "");
    });

    // Split tabs sit outside .thread-header so the left sky band stays aligned with the reader.
    const tabs = container.querySelector(".mailbox-tabs");
    expect(tabs).not.toBeNull();
    expect(container.querySelector(".thread-header .mailbox-tabs")).toBeNull();
    fireEvent.click(within(tabs as HTMLElement).getByRole("tab", { name: "Work" }));
    await waitFor(() => expect(within(tabs as HTMLElement).getByRole("tab", { name: "Work" })).toHaveAttribute("aria-selected", "true"));

    // Schedule sidebar keeps the Mail gradient backdrop when toggled open.
    fireEvent.keyDown(window, { key: "t" });
    await waitFor(() => {
      const scheduleBackdrop = container.querySelector(".calendar-sidebar-header > .today-backdrop");
      expect(scheduleBackdrop).toHaveClass("today-backdrop-gradient");
      expect(scheduleBackdrop?.querySelector("svg")).toBeNull();
    });

    // Collapsed right-panel strip keeps the sky band across the 36px column.
    fireEvent.keyDown(window, { key: "\\" });
    await waitFor(() => {
      const stripBackdrop = container.querySelector(".side-panel-strip-header > .today-backdrop");
      expect(stripBackdrop).toHaveClass("today-backdrop-gradient");
      expect(stripBackdrop?.querySelector("svg")).toBeNull();
    });
  });

});

describe("empty mail states", () => {
  beforeEach(() => resetDemoThreads());

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  const syncedAt = new Date().toISOString();
  /** Gives every account its own last check, optionally needing reconnection. */
  const mockAccounts = async (status: "connected" | "needs_reauth" = "connected") => {
    const accounts = (await mailClient.listAccounts()).map((account) => ({ ...account, status, lastSyncedAt: syncedAt }));
    vi.spyOn(mailClient, "listAccounts").mockResolvedValue(accounts);
    return accounts;
  };
  const mockSyncStatus = (fetchErrors: { accountId: string; error: string }[] = [], extra: { failedMutations?: number } = {}) =>
    vi.spyOn(mailClient, "syncStatus").mockResolvedValue({
      state: fetchErrors.length || extra.failedMutations ? "error" : "idle", lastSuccessfulSync: syncedAt, cursor: null, pendingMutations: 0,
      failedMutations: Array.from({ length: extra.failedMutations ?? 0 }, (_, index) => ({
        id: `m${index}`, kind: "archive", threadId: "t", attempts: 3, error: "rejected", createdAt: syncedAt,
      })),
      quarantinedMessages: [], error: fetchErrors.length ? "failed" : null, fetchErrors,
    });

  it("announces inbox zero once, in the reader, with when mail was last checked", async () => {
    vi.spyOn(mailClient, "listThreadsPage").mockResolvedValue({ threads: [], hasMore: false });
    await mockAccounts();
    mockSyncStatus();
    render(<App />);

    const reader = await screen.findByRole("region", { name: "Conversation" });
    expect(await within(reader).findByText("Inbox zero")).toBeInTheDocument();
    expect(reader.querySelector(".inbox-landscape")).toBeInTheDocument();
    expect(reader.querySelector(".inbox-plane")).not.toBeInTheDocument();
    expect(reader.querySelector(".inbox-zero")).not.toHaveClass("entering");
    expect(reader.querySelector(".inbox-recap")).not.toBeInTheDocument();
    expect(await within(reader).findByText(/^Last checked /)).toBeInTheDocument();
    expect(within(reader).queryByText("Select a conversation")).not.toBeInTheDocument();
    const list = screen.getByRole("listbox", { name: "Inbox" });
    expect(list).not.toHaveTextContent(/Inbox zero|No conversations/);
  });

  it("points the context panel to Today at inbox zero, and not while a conversation is open", async () => {
    const dueContact = contactProfile({
      id: "ada", displayName: "Ada Lovelace", addresses: ["ada@example.com"],
      keepInTouch: { intervalDays: 30, startedAt: null, snoozedUntil: null, snoozedAt: null, lastTouchAt: null },
      keepInTouchDueAt: new Date(Date.now() - 3 * 86_400_000).toISOString(),
    });
    vi.spyOn(mailClient, "listKeepInTouch").mockResolvedValue([dueContact]);
    const listPage = vi.spyOn(mailClient, "listThreadsPage").mockResolvedValue({ threads: [], hasMore: false });
    const first = render(<App />);
    const panel = await screen.findByRole("complementary", { name: "Conversation context" });
    const next = await within(panel).findByRole("region", { name: "What's next" });
    // The sections themselves live in Today, not beside the empty inbox.
    expect(within(panel).queryByRole("region", { name: "Keep in touch" })).not.toBeInTheDocument();
    fireEvent.click(within(next).getByRole("button", { name: "Open Today" }));
    const today = await screen.findByRole("region", { name: "Today" });
    fireEvent.click(within(today).getByRole("tab", { name: "Contacts" }));
    expect(await within(today).findByRole("region", { name: "Planning Inbox" })).toBeInTheDocument();
    // Launch reopens the last view, so return to Mail before relaunching.
    fireEvent.keyDown(window, { key: "1" });
    first.unmount();

    listPage.mockRestore();
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    expect(within(screen.getByRole("complementary", { name: "Conversation context" })).queryByRole("region", { name: "What's next" })).not.toBeInTheDocument();
  });

  it("asks to reconnect an account that needs signing in again", async () => {
    vi.spyOn(mailClient, "listThreadsPage").mockResolvedValue({ threads: [], hasMore: false });
    await mockAccounts("needs_reauth");
    mockSyncStatus();
    render(<App />);

    const reader = await screen.findByRole("region", { name: "Conversation" });
    expect(await within(reader).findByText(/^Reconnect .* to check for new mail$/)).toBeInTheDocument();
    fireEvent.click(within(reader).getByRole("button", { name: "Open Mail Accounts" }));
    expect(await screen.findByRole("heading", { name: "Mail Accounts" })).toBeInTheDocument();
  });

  it("shows the load error instead of inbox zero when the inbox cannot be read", async () => {
    vi.spyOn(mailClient, "listThreadsPage").mockRejectedValue(new Error("database is locked"));
    render(<App />);

    expect(await screen.findByRole("alert")).toBeInTheDocument();
    expect(screen.queryByText(/Inbox zero/)).not.toBeInTheDocument();
  });

  it("offers Clear Filters when filters hide every conversation, and the reader asks for nothing", async () => {
    const [thread] = await mailClient.listThreads();
    if (!thread) throw new Error("expected a thread");
    vi.spyOn(mailClient, "listThreadsPage").mockImplementation(async (_accountId, _offset, _limit, filters) => ({
      threads: filters?.includes("starred") ? [] : [{ ...thread, starred: false }],
      hasMore: false,
    }));
    render(<App />);
    await screen.findByRole("option");

    fireEvent.click(screen.getByRole("button", { name: "Filters" }));
    fireEvent.click(screen.getByRole("menuitemcheckbox", { name: /Starred/ }));
    expect(await screen.findByText("No conversations match the selected filters.")).toBeInTheDocument();
    expect(screen.queryByText(/Inbox zero/)).not.toBeInTheDocument();
    expect(screen.queryByText("Select a conversation")).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Clear Filters" }));
    expect(await screen.findByRole("option")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Filters" })).toBeInTheDocument();
  });
  it("keeps a workspace open when switching accounts, and opens mail when the selected account is clicked again", async () => {
    await withWorkAccount();
    localStorage.setItem("threestrands.settings.selectedAccountId", "all");
    render(<App />);
    expect(await screen.findByRole("region", { name: "Inbox" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Files (6)" }));
    expect(await screen.findByRole("region", { name: "Files" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("radio", { name: "Work" }));
    expect(screen.getByRole("radio", { name: "Work" })).toHaveAttribute("aria-checked", "true");
    expect(screen.getByRole("region", { name: "Files" })).toBeInTheDocument();
    expect(screen.getByRole("radio", { name: "Work" })).toHaveAccessibleDescription();
    fireEvent.click(screen.getByRole("radio", { name: "Work" }));
    expect(await screen.findByRole("region", { name: "Inbox" })).toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Files" })).not.toBeInTheDocument();
    expect(screen.getByRole("radio", { name: "Work" })).not.toHaveAccessibleDescription();
  });

});

describe("attachment share links", () => {
  it("reaches the share command from the message attachment chip and offers other lifetimes in the notice", async () => {
    const writeText = vi.fn(async () => undefined);
    const previousClipboard = Object.getOwnPropertyDescriptor(navigator, "clipboard");
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
    try {
      const status = vi.spyOn(attachmentSharingClient, "status").mockResolvedValue({ state: "ready", message: null });
      const share = vi.spyOn(attachmentSharingClient, "share").mockResolvedValue({
        id: "share-1", filename: "threestrands-shortcuts.txt", size: 94,
        url: "https://storage.example/shared/abc?expires=259200",
        linkExpiresAt: "2026-12-17T15:00:00Z", storedUntil: "2026-12-17T15:00:00Z",
      });
      const reissue = vi.spyOn(attachmentSharingClient, "reissue").mockResolvedValue({
        id: "share-1", filename: "threestrands-shortcuts.txt", size: 94,
        url: "https://storage.example/shared/abc?expires=86400",
        linkExpiresAt: "2026-12-15T15:00:00Z", storedUntil: "2026-12-17T15:00:00Z",
      });
      const { container } = render(<App />);
      await findOpenConversation("Welcome to ThreeStrands");

      fireEvent.click(await screen.findByRole("button", { name: "Copy share link for threestrands-shortcuts.txt" }));

      await waitFor(() => expect(share).toHaveBeenCalledWith("welcome-message", "demo-guide"));
      expect(status).toHaveBeenCalledTimes(1);
      await waitFor(() => expect(container.querySelector(".toast")).toHaveTextContent(/Link copied · expires/));
      const toast = container.querySelector(".toast")!;
      fireEvent.click(within(toast as HTMLElement).getByRole("button", { name: "1 day" }));

      await waitFor(() => expect(reissue).toHaveBeenCalledWith("share-1", 1));
      await waitFor(() => expect(writeText).toHaveBeenCalledTimes(2));
      expect(writeText).toHaveBeenLastCalledWith("https://storage.example/shared/abc?expires=86400");
    } finally {
      cleanup();
      if (previousClipboard) Object.defineProperty(navigator, "clipboard", previousClipboard);
      else Reflect.deleteProperty(navigator, "clipboard");
    }
  });
});
