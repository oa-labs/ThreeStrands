import { act, renderHook, waitFor, render, screen, fireEvent, cleanup, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { onBeforeExit } from "./beforeExit";
import { __resetClientStorageForTest, setStorageItem } from "./clientStorage";
import { summarizeDraft, summarizeOutbox, type DraftSummary, type Draft, type OutboxItem, type ScheduledSendReport } from "./correspondence";
import { mailClient } from "./data/client";
import type { Snippet } from "./domain";
import { OutboxDetail, OutboxList, outboxStateLabel, useCorrespondence } from "./useCorrespondence";
import { outboxEntries, type OutboxEntry } from "./outboxView";
import { installTauriInternals } from "./test/tauriInternals";

const listenMock = vi.hoisted(() => vi.fn(async (_event: string, _handler: () => void) => () => {}));
vi.mock("@tauri-apps/api/event", () => ({ listen: listenMock }));

const draft: Draft = {
  id: "draft-1",
  revision: 2,
  account: "me@example.com",
  mode: "new",
  sourceId: null,
  threadId: null,
  replyId: null,
  references: [],
  to: "",
  cc: "",
  bcc: "",
  subject: "",
  body: "",
  attachments: [],
  updatedAt: 0,
};

const outbox: OutboxItem = {
  id: "outbox-1",
  draft,
  state: "undo_pending",
  deadline: Date.now() + 10_000,
  error: null,
};

const noSnippets: Snippet[] = [];
const noopCreateSnippet = vi.fn();
const noopUpdateSnippet = vi.fn();
const noopDeleteSnippet = vi.fn();
const snippetArgs = [noSnippets, noopCreateSnippet, noopUpdateSnippet, noopDeleteSnippet] as const;

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

describe("useCorrespondence", () => {
  it("warns when the final preference flush fails and lets the user keep open or quit anyway", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    const invoke = vi.fn(async (command: string, _args?: unknown) => {
      if (command === "client_storage_update") throw new Error("database unavailable");
    });
    const removeTauri = installTauriInternals({ invoke });
    __resetClientStorageForTest({ entries: {}, migrated: true, allowLegacyMigration: true });
    const stopSave = onBeforeExit(async () => {
      await Promise.resolve();
      setStorageItem("threestrands.test.layout", "compact");
    });
    listenMock.mockClear();
    vi.spyOn(mailClient, "listDraftSummaries").mockResolvedValue([]);
    vi.spyOn(mailClient, "listOutboxSummaries").mockResolvedValue([]);
    vi.spyOn(mailClient, "listScheduledSummaries").mockResolvedValue([]);
    vi.spyOn(mailClient, "createDraft").mockResolvedValue(draft);
    vi.spyOn(mailClient, "saveDraft").mockImplementation(async (next) => ({ ...next, revision: next.revision + 1 }));
    try {
      function Harness() {
        const state = useCorrespondence([], undefined, undefined, ...snippetArgs, null);
        return <>
          <button onClick={state.context.compose}>New Draft</button>
          {state.renderComposer()}
          {state.overlay}
        </>;
      }
      render(<Harness />);
      fireEvent.click(screen.getByRole("button", { name: "New Draft" }));
      const subject = await screen.findByRole("textbox", { name: "Subject" });
      const requestQuit = () => act(async () => {
        const entry = listenMock.mock.calls.find(([event]) => event === "compose-before-exit");
        expect(entry).toBeDefined();
        await entry?.[1]();
      });

      await requestQuit();

      const dialog = await screen.findByRole("dialog", { name: "Some Preferences Couldn’t Be Saved" });
      expect(invoke.mock.calls.some(([command, args]) => (
        command === "client_storage_update"
        && JSON.stringify(args) === JSON.stringify({
          updates: [{ key: "threestrands.test.layout", value: "compact" }],
        })
      ))).toBe(true);
      expect(invoke.mock.calls.some(([command]) => command === "finish_exit")).toBe(false);

      fireEvent.click(within(dialog).getByRole("button", { name: "Keep Open" }));
      expect(screen.queryByRole("dialog", { name: "Some Preferences Couldn’t Be Saved" })).not.toBeInTheDocument();
      expect(subject).not.toBeDisabled();

      await requestQuit();
      const retryDialog = await screen.findByRole("dialog", { name: "Some Preferences Couldn’t Be Saved" });
      fireEvent.click(within(retryDialog).getByRole("button", { name: "Quit Anyway" }));
      await waitFor(() => expect(invoke.mock.calls.some(([command]) => command === "finish_exit")).toBe(true));
    } finally {
      stopSave();
      __resetClientStorageForTest();
      removeTauri();
      cleanup();
      warn.mockRestore();
    }
  });
  it("keeps list state body-free and fetches a draft only when opened", async () => {
    const written = { ...draft, subject: "Plans", body: "Large body ".repeat(10000), bodyHtml: "<p>Private body</p>", forwardedContent: { html: "<p>Original</p>", text: "Original" } };
    vi.spyOn(mailClient, "listDraftSummaries").mockResolvedValue([summarizeDraft(written)]);
    vi.spyOn(mailClient, "listOutboxSummaries").mockResolvedValue([]);
    vi.spyOn(mailClient, "listScheduledSummaries").mockResolvedValue([]);
    const fullDrafts = vi.spyOn(mailClient, "listDrafts");
    const fullOutbox = vi.spyOn(mailClient, "listOutbox");
    const get = vi.spyOn(mailClient, "getDraft").mockResolvedValue(written);
    const { result } = renderHook(() => useCorrespondence([], undefined, undefined, ...snippetArgs, null));
    await waitFor(() => expect(result.current.draftCount).toBe(1));
    const firstDraft = result.current.drafts[0];
    if (!firstDraft) throw new Error("expected a draft");
    expect(firstDraft).not.toHaveProperty("body");
    expect(firstDraft).not.toHaveProperty("forwardedContent");
    expect(firstDraft.preview).toHaveLength(200);
    expect(fullDrafts).not.toHaveBeenCalled();
    expect(fullOutbox).not.toHaveBeenCalled();
    expect(get).not.toHaveBeenCalled();
    await act(async () => { result.current.openDraft(firstDraft); });
    expect(get).toHaveBeenCalledExactlyOnceWith(written.id);
    expect(result.current.activeDraft?.body).toBe(written.body);
    expect(result.current.activeDraft?.forwardedContent).toEqual(written.forwardedContent);
  });

  it("does not reopen a draft whose detail arrives after leaving", async () => {
    vi.spyOn(mailClient, "listDraftSummaries").mockResolvedValue([summarizeDraft(draft)]);
    vi.spyOn(mailClient, "listOutboxSummaries").mockResolvedValue([]);
    vi.spyOn(mailClient, "listScheduledSummaries").mockResolvedValue([]);
    let finish!: (draft: Draft) => void;
    vi.spyOn(mailClient, "getDraft").mockImplementation(() => new Promise((resolve) => { finish = resolve; }));
    const { result } = renderHook(() => useCorrespondence([], undefined, undefined, ...snippetArgs, null));
    await act(async () => { result.current.openDraft(draft); });
    await act(async () => { await result.current.closeDraft(); });
    await act(async () => { finish(draft); });
    expect(result.current.activeDraft).toBeNull();
  });

  it("skips an outbox poll while the previous one is still in flight", async () => {
    vi.useFakeTimers();
    vi.spyOn(mailClient, "listDrafts").mockResolvedValue([]);
    vi.spyOn(mailClient, "listScheduledSummaries").mockResolvedValue([]);
    let release: (items: OutboxItem[]) => void = () => {};
    let stall = false;
    const listOutbox = vi.spyOn(mailClient, "listOutbox").mockImplementation(
      () => stall ? new Promise<OutboxItem[]>((resolve) => { release = resolve; }) : Promise.resolve([]),
    );
    renderHook(() => useCorrespondence([], undefined, undefined, ...snippetArgs, null));
    await act(async () => { await vi.advanceTimersByTimeAsync(0); });
    stall = true;
    await act(async () => { await vi.advanceTimersByTimeAsync(5_000); });
    const stalled = listOutbox.mock.calls.length;
    await act(async () => { await vi.advanceTimersByTimeAsync(30_000); });
    expect(listOutbox).toHaveBeenCalledTimes(stalled);

    stall = false;
    await act(async () => { release([]); await vi.advanceTimersByTimeAsync(5_000); });
    expect(listOutbox.mock.calls.length).toBeGreaterThan(stalled);
  });

  it.each(["idle", "scheduled"])("polls %s mail without reloading drafts or re-rendering unchanged state", async (state) => {
    vi.useFakeTimers();
    const listDrafts = vi.spyOn(mailClient, "listDrafts").mockResolvedValue([draft]);
    const items: OutboxItem[] = state === "idle" ? [] : [{ ...outbox, state: "scheduled", deadline: Date.now() + 60_000 }];
    const listOutbox = vi.spyOn(mailClient, "listOutbox").mockImplementation(async () => structuredClone(items));
    vi.spyOn(mailClient, "listScheduledSummaries").mockResolvedValue([]);
    let renders = 0;
    const { result } = renderHook(() => {
      renders++;
      return useCorrespondence([], undefined, undefined, ...snippetArgs, null);
    });
    await act(async () => { await vi.advanceTimersByTimeAsync(0); });
    const stableOutbox = result.current.outbox;
    const clock = result.current.clock;
    const initialRenders = renders;
    await act(async () => { await vi.advanceTimersByTimeAsync(15_000); });
    expect(listDrafts).toHaveBeenCalledTimes(1);
    expect(listOutbox).toHaveBeenCalledTimes(4);
    expect(result.current.outbox).toBe(stableOutbox);
    expect(result.current.clock).toBe(clock);
    expect(renders).toBe(initialRenders);
  });

  it("keeps older pending sends in their original undo order when a newer send leaves the queue", async () => {
    vi.useFakeTimers();
    let items: OutboxItem[] = [{ ...outbox, id: "new-send" }, { ...outbox, id: "old-send" }];
    vi.spyOn(mailClient, "listDrafts").mockResolvedValue([]);
    vi.spyOn(mailClient, "listOutbox").mockImplementation(async () => items);
    vi.spyOn(mailClient, "listScheduledSummaries").mockResolvedValue([]);
    const { result } = renderHook(() => useCorrespondence([], undefined, undefined, ...snippetArgs, null));
    await act(async () => { await vi.advanceTimersByTimeAsync(0); });
    const newerOrder = result.current.pendingUndoOrder;
    expect(newerOrder).toBeGreaterThan(0);
    items = [{ ...outbox, id: "old-send" }];
    await act(async () => { await vi.advanceTimersByTimeAsync(1000); });
    expect(result.current.pendingUndoOrder).toBeGreaterThan(0);
    expect(result.current.pendingUndoOrder).toBeLessThan(newerOrder);
  });

  it("coalesces repeated Undo Send requests until cancellation finishes", async () => {
    vi.spyOn(mailClient, "listDrafts").mockResolvedValue([]);
    const listOutbox = vi.spyOn(mailClient, "listOutbox").mockResolvedValue([outbox]);
    vi.spyOn(mailClient, "listScheduledSummaries").mockResolvedValue([]);
    let finish!: (draft: Draft) => void;
    const cancel = vi.spyOn(mailClient, "cancelSend").mockImplementation(() => new Promise<Draft>((resolve) => { finish = resolve; }));
    const { result } = renderHook(() => useCorrespondence([], undefined, undefined, ...snippetArgs, null));
    await waitFor(() => expect(result.current.context.canUndoSend).toBe(true));
    act(() => { result.current.context.undoSend(); result.current.context.undoSend(); });
    await waitFor(() => expect(cancel).toHaveBeenCalledExactlyOnceWith(outbox.id));
    listOutbox.mockResolvedValue([]);
    await act(async () => { finish(draft); });
    expect(result.current.activeDraft?.id).toBe(draft.id);
    expect(result.current.context.canUndoSend).toBe(false);
  });

  it("keeps countdowns live and publishes delivery changes without polling draft bodies", async () => {
    vi.useFakeTimers();
    const listDrafts = vi.spyOn(mailClient, "listDrafts").mockResolvedValue([]);
    let current: OutboxItem = { ...outbox, deadline: Date.now() + 10_000 };
    vi.spyOn(mailClient, "listOutbox").mockImplementation(async () => [structuredClone(current)]);
    vi.spyOn(mailClient, "listScheduledSummaries").mockResolvedValue([]);
    const { result } = renderHook(() => useCorrespondence([], undefined, undefined, ...snippetArgs, null));
    await act(async () => { await vi.advanceTimersByTimeAsync(0); });
    const clock = result.current.clock;
    await act(async () => { await vi.advanceTimersByTimeAsync(1000); });
    expect(result.current.clock).toBe(clock + 1000);
    current = { ...current, state: "sent", providerId: "delivered" };
    await act(async () => { await vi.advanceTimersByTimeAsync(1000); });
    expect(result.current.sentCount).toBe(1);
    expect(result.current.context.canUndoSend).toBe(false);
    expect(listDrafts).toHaveBeenCalledTimes(1);
  });

  it("publishes ownership and peer status changes even when message revisions are unchanged", async () => {
    vi.useFakeTimers();
    const report: ScheduledSendReport = {
      operationId: outbox.id, ownerInstallationId: "self", ownerSyncDeviceId: null,
      ownerNameAtCreation: "Desktop", account: draft.account, subject: draft.subject,
      scheduledAt: Date.now() + 60_000, timeZone: "UTC", state: "scheduled",
      blockedReason: null, reportRevision: 1, statusChangedAt: Date.now(),
    };
    let item: OutboxItem = { ...outbox, state: "scheduled", schedule: { report, canManage: true, visibility: "local" } };
    let peer: ScheduledSendReport = { ...report, operationId: "remote", ownerInstallationId: "peer", ownerName: "Laptop", lastContactAt: 1 };
    vi.spyOn(mailClient, "listDrafts").mockResolvedValue([]);
    vi.spyOn(mailClient, "listOutbox").mockImplementation(async () => [structuredClone(item)]);
    vi.spyOn(mailClient, "listScheduledSummaries").mockImplementation(async () => [structuredClone(peer)]);
    const { result } = renderHook(() => useCorrespondence([], undefined, undefined, ...snippetArgs, null));
    await act(async () => { await vi.advanceTimersByTimeAsync(0); });
    item = { ...item, schedule: { report: { ...report, blockedReason: "owner_unavailable" }, canManage: false, visibility: "pending" } };
    peer = { ...peer, ownerName: "Renamed laptop", lastContactAt: 2 };
    await act(async () => { await vi.advanceTimersByTimeAsync(5000); });
    expect(result.current.outbox[0]?.schedule).toMatchObject({ canManage: false, visibility: "pending", report: { blockedReason: "owner_unavailable" } });
    expect(result.current.summaries[0]).toMatchObject({ ownerName: "Renamed laptop", lastContactAt: 2 });
  });

  it.each([false, true])("refreshes edited drafts after an outstanding poll (poll fails: %s)", async (fails) => {
    vi.useFakeTimers();
    const listDrafts = vi.spyOn(mailClient, "listDrafts").mockResolvedValue([]);
    const listOutbox = vi.spyOn(mailClient, "listOutbox").mockResolvedValue([]);
    vi.spyOn(mailClient, "listScheduledSummaries").mockResolvedValue([]);
    const { result } = renderHook(() => useCorrespondence([], undefined, undefined, ...snippetArgs, null));
    await act(async () => { await vi.advanceTimersByTimeAsync(0); });
    let release!: (items: OutboxItem[]) => void;
    let reject!: (reason: Error) => void;
    listOutbox.mockReturnValueOnce(new Promise((resolve, fail) => { release = resolve; reject = fail; }));
    await act(async () => { await vi.advanceTimersByTimeAsync(5000); });
    listDrafts.mockResolvedValue([{ ...draft, revision: draft.revision + 1, body: "New edits" }]);
    const refreshed = result.current.refresh();
    await act(async () => {
      if (fails) reject(new Error("Temporary outbox read failure"));
      else release([]);
      await refreshed;
    });
    expect(listDrafts).toHaveBeenCalledTimes(2);
    expect(result.current.drafts[0]?.preview).toBe("New edits");
    expect(result.current.drafts[0]?.revision).toBe(draft.revision + 1);
  });

  it("loads drafts and outbox and starts each compose mode through the client", async () => {
    vi.spyOn(mailClient, "listDrafts").mockResolvedValue([draft]);
    vi.spyOn(mailClient, "listOutbox").mockResolvedValue([]);
    const createDraft = vi.spyOn(mailClient, "createDraft").mockImplementation(async (mode, sourceId) => ({
      ...draft,
      mode,
      sourceId: sourceId ?? null,
    }));
    const { result } = renderHook(() => useCorrespondence([], "message-1", "account@example.com", ...snippetArgs, "thread-1"));

    await waitFor(() => expect(result.current.draftCount).toBe(1));
    act(() => result.current.context.compose());
    await waitFor(() => expect(result.current.activeDraft?.mode).toBe("new"));
    expect(createDraft).toHaveBeenCalledWith("new", undefined, undefined);

    act(() => result.current.context.openInbox());
    // Leaving the composer saves pending edits first, so it closes once that save settles.
    await waitFor(() => expect(result.current.activeDraft).toBeNull());
    act(() => result.current.context.reply());
    await waitFor(() => expect(createDraft).toHaveBeenLastCalledWith("reply", "message-1", "account@example.com"));
  });

  it("parks a draft left for another conversation until it is reopened or leaves Drafts", async () => {
    const written = { ...draft, subject: "Budget" };
    const listDrafts = vi.spyOn(mailClient, "listDrafts").mockResolvedValue([written]);
    vi.spyOn(mailClient, "listOutbox").mockResolvedValue([]);
    vi.spyOn(mailClient, "listScheduledSummaries").mockResolvedValue([]);
    const { result } = renderHook(() => useCorrespondence([], undefined, undefined, ...snippetArgs, null));
    await waitFor(() => expect(result.current.draftCount).toBe(1));
    expect(result.current.parkedDraft).toBeNull();

    await act(async () => result.current.openDraft(written));
    expect(result.current.parkedDraft).toBeNull();
    act(() => result.current.context.openInbox());
    await waitFor(() => expect(result.current.activeDraft).toBeNull());
    expect(result.current.parkedDraft?.subject).toBe("Budget");

    await act(async () => result.current.openDraft(written));
    expect(result.current.activeDraft?.id).toBe(written.id);
    expect(result.current.parkedDraft).toBeNull();
    act(() => result.current.context.openInbox());
    await waitFor(() => expect(result.current.parkedDraft?.id).toBe(written.id));

    // Discarded or sent elsewhere: no longer offered.
    listDrafts.mockResolvedValue([]);
    await act(async () => { await result.current.refresh(); });
    expect(result.current.parkedDraft).toBeNull();
  });

  it("publishes pending edits when parking a draft and retains the editor if saving fails", async () => {
    const written = { ...draft, subject: "Plans", body: "Started here" };
    vi.spyOn(mailClient, "listDrafts").mockResolvedValue([written]);
    vi.spyOn(mailClient, "listOutbox").mockResolvedValue([]);
    vi.spyOn(mailClient, "listScheduledSummaries").mockResolvedValue([]);
    vi.spyOn(mailClient, "listIdentities").mockResolvedValue([]);
    const save = vi.spyOn(mailClient, "saveDraft").mockRejectedValue(new Error("Storage unavailable"));
    let state: ReturnType<typeof useCorrespondence>;
    function Harness() {
      state = useCorrespondence([], undefined, undefined, ...snippetArgs, null);
      return <>
        <button onClick={() => state.openDraft(written)}>Open</button>
        {state.renderComposer()}
      </>;
    }
    try {
      render(<Harness />);
      await waitFor(() => expect(state.drafts).toEqual([summarizeDraft(written)]));
      await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Open" })); });
      fireEvent.change(screen.getByRole("textbox", { name: "Subject" }), { target: { value: "Updated plans" } });
      await act(async () => { await expect(state.closeDraft()).rejects.toThrow("Storage unavailable"); });
      expect(screen.getByRole("textbox", { name: "Subject" })).toHaveValue("Updated plans");
      expect(state!.activeDraft?.id).toBe(written.id);
      save.mockImplementation(async (next) => ({ ...next, revision: next.revision + 1 }));
      await act(async () => { await state.closeDraft(); });
      expect(screen.queryByRole("textbox", { name: "Subject" })).not.toBeInTheDocument();
      expect(state!.drafts).toEqual([expect.objectContaining({ id: written.id, subject: "Updated plans" })]);
      expect(state!.parkedDraft?.subject).toBe("Updated plans");
    } finally {
      cleanup();
    }
  });

  it("discards untouched new and reply drafts on folder navigation just like X", async () => {
    const emptyNew: Draft = { ...draft, id: "new-empty", revision: 0, mode: "new" };
    const untouchedReply: Draft = {
      ...draft,
      id: "reply-untouched",
      revision: 0,
      mode: "reply",
      to: "sender@example.com",
      subject: "Re: Hello",
      body: "\n\nOn Monday, Sender wrote:\n> Original message",
    };
    vi.spyOn(mailClient, "listDrafts").mockResolvedValue([emptyNew, untouchedReply]);
    vi.spyOn(mailClient, "listOutbox").mockResolvedValue([]);
    vi.spyOn(mailClient, "listScheduledSummaries").mockResolvedValue([]);
    vi.spyOn(mailClient, "listIdentities").mockResolvedValue([]);
    const discardDraft = vi.spyOn(mailClient, "discardDraft").mockResolvedValue();
    const pushDraft = vi.spyOn(mailClient, "pushDraft").mockResolvedValue();
    let state!: ReturnType<typeof useCorrespondence>;
    function Harness() {
      state = useCorrespondence([], undefined, undefined, ...snippetArgs, "thread-1");
      return <>
        <button onClick={() => state.openDraft(emptyNew)}>Open New</button>
        <button onClick={() => state.openDraft(untouchedReply)}>Open Reply</button>
        {state.renderComposer()}
      </>;
    }
    try {
      render(<Harness />);
      await waitFor(() => expect(state.drafts).toHaveLength(2));

      await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Open New" })); });
      await screen.findByRole("dialog", { name: "New Message" });
      await act(async () => { await state.closeDraft(); });
      expect(discardDraft).toHaveBeenCalledWith("new-empty");
      expect(pushDraft).not.toHaveBeenCalled();
      expect(state.activeDraft).toBeNull();
      expect(state.parkedDraft).toBeNull();
      expect(state.drafts.map((entry) => entry.id)).toEqual(["reply-untouched"]);

      await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Open Reply" })); });
      await screen.findByRole("dialog", { name: "Reply Message" });
      await act(async () => { state.context.openInbox(); });
      await waitFor(() => expect(state.activeDraft).toBeNull());
      expect(discardDraft).toHaveBeenCalledWith("reply-untouched");
      expect(pushDraft).not.toHaveBeenCalled();
      expect(state.parkedDraft).toBeNull();
      expect(state.drafts).toEqual([]);
    } finally {
      cleanup();
    }
  });

  it.each(["closeDraft", "button"] as const)("saves, pushes, and immediately parks an authored draft when closed via %s", async (trigger) => {
    const written: Draft = { ...draft, id: "authored-1", subject: "Initial", body: "Hello" };
    vi.spyOn(mailClient, "listDrafts").mockResolvedValue([written]);
    vi.spyOn(mailClient, "listOutbox").mockResolvedValue([]);
    vi.spyOn(mailClient, "listScheduledSummaries").mockResolvedValue([]);
    vi.spyOn(mailClient, "listIdentities").mockResolvedValue([]);
    const saveDraft = vi.spyOn(mailClient, "saveDraft").mockImplementation(async (next) => ({ ...next, revision: next.revision + 1 }));
    const discardDraft = vi.spyOn(mailClient, "discardDraft").mockResolvedValue();
    const pushDraft = vi.spyOn(mailClient, "pushDraft").mockResolvedValue();
    let state!: ReturnType<typeof useCorrespondence>;
    function Harness() {
      state = useCorrespondence([], undefined, undefined, ...snippetArgs, null);
      return <>
        <button onClick={() => state.openDraft(written)}>Open</button>
        {state.renderComposer()}
      </>;
    }
    try {
      render(<Harness />);
      await waitFor(() => expect(state.drafts).toEqual([summarizeDraft(written)]));
      await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Open" })); });
      fireEvent.change(screen.getByRole("textbox", { name: "Subject" }), { target: { value: "Edited" } });
      if (trigger === "closeDraft") {
        await act(async () => { await state.closeDraft(); });
      } else {
        fireEvent.click(screen.getByRole("button", { name: "Save and Close Draft" }));
        await waitFor(() => expect(state.activeDraft).toBeNull());
      }
      expect(saveDraft).toHaveBeenCalledWith(expect.objectContaining({ id: "authored-1", subject: "Edited" }));
      expect(discardDraft).not.toHaveBeenCalled();
      expect(pushDraft).toHaveBeenCalledExactlyOnceWith("authored-1");
      expect(state.drafts).toEqual([expect.objectContaining({ id: "authored-1", subject: "Edited" })]);
      expect(state.parkedDraft?.subject).toBe("Edited");
    } finally {
      cleanup();
    }
  });

  it("deduplicates concurrent openInbox and selectedThreadId changes for an authored reply", async () => {
    const replyDraft: Draft = {
      ...draft,
      id: "reply-authored",
      revision: 0,
      mode: "reply",
      to: "sender@example.com",
      subject: "Re: Hello",
      body: "\n\nOn Monday, Sender wrote:\n> Original message",
    };
    vi.spyOn(mailClient, "listDrafts").mockResolvedValue([]);
    vi.spyOn(mailClient, "listOutbox").mockResolvedValue([]);
    vi.spyOn(mailClient, "listScheduledSummaries").mockResolvedValue([]);
    vi.spyOn(mailClient, "listIdentities").mockResolvedValue([]);
    vi.spyOn(mailClient, "createDraft").mockResolvedValue(replyDraft);
    let resolveSave!: (saved: Draft) => void;
    const saveDraft = vi.spyOn(mailClient, "saveDraft").mockImplementation(() => new Promise<Draft>((resolve) => { resolveSave = resolve; }));
    const discardDraft = vi.spyOn(mailClient, "discardDraft").mockResolvedValue();
    const pushDraft = vi.spyOn(mailClient, "pushDraft").mockResolvedValue();
    let state!: ReturnType<typeof useCorrespondence>;
    function Harness({ threadId }: { threadId: string }) {
      state = useCorrespondence([], "msg-1", "me@example.com", ...snippetArgs, threadId);
      return <>{state.renderComposer()}{state.overlay}</>;
    }
    try {
      const view = render(<Harness threadId="thread-1" />);
      await act(async () => { state.context.reply("msg-1"); });
      const subject = await screen.findByRole("textbox", { name: "Subject" });
      fireEvent.change(subject, { target: { value: "Re: Updated" } });

      act(() => {
        state.context.openInbox();
        view.rerender(<Harness threadId="thread-2" />);
      });
      await waitFor(() => expect(saveDraft).toHaveBeenCalledTimes(1));
      expect(saveDraft).toHaveBeenCalledTimes(1);

      await act(async () => {
        resolveSave({ ...replyDraft, subject: "Re: Updated", revision: 1 });
      });
      await waitFor(() => expect(state.activeDraft).toBeNull());
      expect(saveDraft).toHaveBeenCalledTimes(1);
      expect(pushDraft).toHaveBeenCalledExactlyOnceWith("reply-authored");
      expect(discardDraft).not.toHaveBeenCalled();
      expect(state.parkedDraft?.subject).toBe("Re: Updated");
      expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    } finally {
      cleanup();
    }
  });

  it("deduplicates concurrent openInbox and selectedThreadId changes for an untouched reply", async () => {
    const replyDraft: Draft = {
      ...draft,
      id: "reply-empty",
      revision: 0,
      mode: "reply",
      to: "sender@example.com",
      subject: "Re: Hello",
      body: "\n\nOn Monday, Sender wrote:\n> Original message",
    };
    vi.spyOn(mailClient, "listDrafts").mockResolvedValue([]);
    vi.spyOn(mailClient, "listOutbox").mockResolvedValue([]);
    vi.spyOn(mailClient, "listScheduledSummaries").mockResolvedValue([]);
    vi.spyOn(mailClient, "listIdentities").mockResolvedValue([]);
    vi.spyOn(mailClient, "createDraft").mockResolvedValue(replyDraft);
    let resolveDiscard!: () => void;
    const discardDraft = vi.spyOn(mailClient, "discardDraft").mockImplementation(() => new Promise<void>((resolve) => { resolveDiscard = resolve; }));
    const pushDraft = vi.spyOn(mailClient, "pushDraft").mockResolvedValue();
    let state!: ReturnType<typeof useCorrespondence>;
    function Harness({ threadId }: { threadId: string }) {
      state = useCorrespondence([], "msg-1", "me@example.com", ...snippetArgs, threadId);
      return <>{state.renderComposer()}{state.overlay}</>;
    }
    try {
      const view = render(<Harness threadId="thread-1" />);
      await act(async () => { state.context.reply("msg-1"); });
      await screen.findByRole("dialog", { name: "Reply Message" });

      act(() => {
        state.context.openInbox();
        view.rerender(<Harness threadId="thread-2" />);
      });
      await waitFor(() => expect(discardDraft).toHaveBeenCalledTimes(1));

      await act(async () => { resolveDiscard(); });
      await waitFor(() => expect(state.activeDraft).toBeNull());
      expect(discardDraft).toHaveBeenCalledExactlyOnceWith("reply-empty");
      expect(pushDraft).not.toHaveBeenCalled();
      expect(state.parkedDraft).toBeNull();
    } finally {
      cleanup();
    }
  });

  it("delegates standalone selectedThreadId changes to closeComposer", async () => {
    const untouchedReply: Draft = {
      ...draft,
      id: "reply-nav-untouched",
      revision: 0,
      mode: "reply",
      to: "sender@example.com",
      subject: "Re: First",
      body: "\n\nOn Monday, Sender wrote:\n> First message",
    };
    const authoredReply: Draft = {
      ...untouchedReply,
      id: "reply-nav-authored",
      subject: "Re: Second",
    };
    vi.spyOn(mailClient, "listDrafts").mockResolvedValue([]);
    vi.spyOn(mailClient, "listOutbox").mockResolvedValue([]);
    vi.spyOn(mailClient, "listScheduledSummaries").mockResolvedValue([]);
    vi.spyOn(mailClient, "listIdentities").mockResolvedValue([]);
    const createDraft = vi.spyOn(mailClient, "createDraft")
      .mockResolvedValueOnce(untouchedReply)
      .mockResolvedValueOnce(authoredReply);
    const saveDraft = vi.spyOn(mailClient, "saveDraft").mockImplementation(async (next) => ({ ...next, revision: next.revision + 1 }));
    const discardDraft = vi.spyOn(mailClient, "discardDraft").mockResolvedValue();
    const pushDraft = vi.spyOn(mailClient, "pushDraft").mockResolvedValue();
    let state!: ReturnType<typeof useCorrespondence>;
    function Harness({ threadId }: { threadId: string }) {
      state = useCorrespondence([], "msg-1", "me@example.com", ...snippetArgs, threadId);
      return <>{state.renderComposer()}</>;
    }
    try {
      const view = render(<Harness threadId="thread-1" />);
      await act(async () => { state.context.reply("msg-1"); });
      await screen.findByRole("dialog", { name: "Reply Message" });
      view.rerender(<Harness threadId="thread-2" />);
      await waitFor(() => expect(state.activeDraft).toBeNull());
      expect(discardDraft).toHaveBeenCalledExactlyOnceWith("reply-nav-untouched");
      expect(pushDraft).not.toHaveBeenCalled();
      expect(state.parkedDraft).toBeNull();

      await act(async () => { state.context.reply("msg-2"); });
      const subject = await screen.findByRole("textbox", { name: "Subject" });
      fireEvent.change(subject, { target: { value: "Re: Edited reply" } });
      view.rerender(<Harness threadId="thread-3" />);
      await waitFor(() => expect(state.activeDraft).toBeNull());
      expect(createDraft).toHaveBeenCalledTimes(2);
      expect(saveDraft).toHaveBeenCalledWith(expect.objectContaining({ id: "reply-nav-authored", subject: "Re: Edited reply" }));
      expect(pushDraft).toHaveBeenCalledExactlyOnceWith("reply-nav-authored");
      expect(state.parkedDraft?.subject).toBe("Re: Edited reply");
    } finally {
      cleanup();
    }
  });

  it("opens a follow-up handoff only after saving the open draft, and keeps everything if that save fails", async () => {
    const written = { ...draft, subject: "Plans", body: "Started here" };
    const followUp: Draft = { ...draft, id: "follow-up", to: "ann@example.org", subject: "Follow-up: Sync", body: "Decisions:\n- Ship" };
    vi.spyOn(mailClient, "listDrafts").mockResolvedValue([written]);
    vi.spyOn(mailClient, "listOutbox").mockResolvedValue([]);
    vi.spyOn(mailClient, "listScheduledSummaries").mockResolvedValue([]);
    vi.spyOn(mailClient, "listIdentities").mockResolvedValue([]);
    const queue = vi.spyOn(mailClient, "queueDraft");
    const save = vi.spyOn(mailClient, "saveDraft").mockRejectedValue(new Error("Storage unavailable"));
    const handoff = vi.spyOn(mailClient, "draftHandoff").mockResolvedValue({ handoffId: "h", draftId: followUp.id, state: "open", draft: followUp, created: true });
    const request = { handoffId: "h", account: "me@example.com", mode: "new" as const, sourceId: null, to: "ann@example.org", cc: "", subject: "Follow-up: Sync", body: "Decisions:\n- Ship" };
    let state: ReturnType<typeof useCorrespondence>;
    function Harness() {
      state = useCorrespondence([], undefined, undefined, ...snippetArgs, null);
      return <>
        <button onClick={() => state.openDraft(written)}>Open</button>
        {state.renderComposer()}
      </>;
    }
    try {
      render(<Harness />);
      await waitFor(() => expect(state.drafts).toEqual([summarizeDraft(written)]));
      await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Open" })); });
      fireEvent.change(screen.getByRole("textbox", { name: "Subject" }), { target: { value: "Updated plans" } });
      await act(async () => { await expect(state.openDraftHandoff(request)).rejects.toThrow("Storage unavailable"); });
      expect(handoff).not.toHaveBeenCalled();
      expect(screen.getByRole("textbox", { name: "Subject" })).toHaveValue("Updated plans");

      save.mockImplementation(async (next) => ({ ...next, revision: next.revision + 1 }));
      let result: Awaited<ReturnType<typeof state.openDraftHandoff>> | undefined;
      await act(async () => { result = await state.openDraftHandoff(request); });
      expect(result?.state).toBe("open");
      expect(handoff).toHaveBeenCalledWith(request);
      expect(state!.activeDraft?.id).toBe("follow-up");
      expect(state!.drafts).toEqual(expect.arrayContaining([expect.objectContaining({ id: written.id, subject: "Updated plans" })]));
      expect(queue).not.toHaveBeenCalled();

      // A sent handoff reports its state and opens nothing.
      handoff.mockResolvedValue({ handoffId: "h", draftId: followUp.id, state: "sent", draft: null, created: false });
      await act(async () => { result = await state.openDraftHandoff(request); });
      expect(result?.state).toBe("sent");
      expect(state!.activeDraft?.id).toBe("follow-up");
    } finally {
      cleanup();
    }
  });

  it("never offers back a draft its composer discarded", async () => {
    const written = { ...draft, subject: "Throwaway", body: "Not needed" };
    const listDrafts = vi.spyOn(mailClient, "listDrafts").mockResolvedValue([written]);
    vi.spyOn(mailClient, "listOutbox").mockResolvedValue([]);
    vi.spyOn(mailClient, "listScheduledSummaries").mockResolvedValue([]);
    vi.spyOn(mailClient, "listIdentities").mockResolvedValue([]);
    vi.spyOn(mailClient, "saveDraft").mockImplementation(async (next) => next);
    vi.spyOn(mailClient, "discardDraft").mockImplementation(async () => { listDrafts.mockResolvedValue([]); });
    const parked: (DraftSummary | null)[] = [];
    function Harness() {
      const state = useCorrespondence([], undefined, undefined, ...snippetArgs, null);
      parked.push(state.parkedDraft);
      return <>
        <button onClick={() => state.openDraft(written)}>Open</button>
        {state.renderComposer()}
      </>;
    }
    try {
      render(<Harness />);
      await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Open" })); });
      fireEvent.click(screen.getByRole("button", { name: "Discard Draft" }));
      await waitFor(() => expect(screen.queryByRole("textbox", { name: "Subject" })).toBeNull());
      await waitFor(() => expect(listDrafts.mock.calls.length).toBeGreaterThan(1));
      expect(parked.every((entry) => entry === null)).toBe(true);
    } finally {
      cleanup();
    }
  });

  it.each(["personal@example.com", null])("uses the active mailbox for new messages (%s), independently of the selected conversation", async (activeAccount) => {
    vi.spyOn(mailClient, "listDrafts").mockResolvedValue([]);
    vi.spyOn(mailClient, "listOutbox").mockResolvedValue([]);
    const create = vi.spyOn(mailClient, "createDraft").mockResolvedValue(draft);
    const { result } = renderHook(() => useCorrespondence([], "work-message", "work@example.com", ...snippetArgs, "work-thread", undefined, undefined, activeAccount));
    await act(async () => { result.current.context.compose(); });
    expect(create).toHaveBeenCalledWith("new", undefined, activeAccount ?? undefined);
  });

  it("opens a reply from Today through the source account even when a different mailbox is selected", async () => {
    vi.spyOn(mailClient, "listDrafts").mockResolvedValue([]);
    vi.spyOn(mailClient, "listOutbox").mockResolvedValue([]);
    const reply = { ...draft, account: "customer@example.test", sourceId: "customer-message", mode: "reply" as const };
    const create = vi.spyOn(mailClient, "createDraft").mockResolvedValue(reply);
    const { result } = renderHook(() => useCorrespondence([], "work-message", "work@example.com", ...snippetArgs, "work-thread"));
    await act(async () => { await result.current.replyFromOutside("customer-message", "customer@example.test"); });
    expect(create).toHaveBeenCalledWith("reply", "customer-message", "customer@example.test");
    expect(result.current.activeDraft?.sourceId).toBe("customer-message");
  });

  it("opens a new message for a task from its account, titled and linked, and a reply linked the same way", async () => {
    vi.spyOn(mailClient, "listDrafts").mockResolvedValue([]);
    vi.spyOn(mailClient, "listOutbox").mockResolvedValue([]);
    const create = vi.spyOn(mailClient, "createDraft").mockImplementation(async (mode, sourceId) => ({ ...draft, id: `d-${mode}`, mode, sourceId: sourceId ?? null, account: "tasks@example.com" }));
    const save = vi.spyOn(mailClient, "saveDraft").mockImplementation(async (value) => ({ ...value, revision: value.revision + 1 }));
    const { result } = renderHook(() => useCorrespondence([], "work-message", "work@example.com", ...snippetArgs, "work-thread", undefined, undefined, "work@example.com"));

    await act(async () => { await result.current.composeNew({ subject: "Send the contract" }, { account: "tasks@example.com", completesTaskId: "task-1" }); });
    expect(create).toHaveBeenCalledWith("new", undefined, "tasks@example.com");
    expect(result.current.activeDraft).toMatchObject({ subject: "Send the contract", completesTaskId: "task-1" });
    expect(save.mock.calls.at(-1)![0]).not.toHaveProperty("followUpTaskId");

    await act(async () => { await result.current.replyFromOutside("their-message", "tasks@example.com", undefined, undefined, "task-2"); });
    expect(create).toHaveBeenLastCalledWith("reply", "their-message", "tasks@example.com");
    expect(result.current.activeDraft).toMatchObject({ mode: "reply", completesTaskId: "task-2" });
    expect(result.current.activeDraft?.followUpTaskId).toBeUndefined();
  });

  it("opens a new message to a contact with nothing linked", async () => {
    vi.spyOn(mailClient, "listDrafts").mockResolvedValue([]);
    vi.spyOn(mailClient, "listOutbox").mockResolvedValue([]);
    vi.spyOn(mailClient, "createDraft").mockResolvedValue(draft);
    const save = vi.spyOn(mailClient, "saveDraft").mockImplementation(async (value) => ({ ...value, revision: value.revision + 1 }));
    const { result } = renderHook(() => useCorrespondence([], undefined, undefined, ...snippetArgs, null));
    await act(async () => { await result.current.composeNew({ to: "ada@example.com" }); });
    expect(result.current.activeDraft?.to).toBe("ada@example.com");
    expect(save.mock.calls.every(([value]) => !value.completesTaskId && !value.followUpTaskId)).toBe(true);
  });

  it("leaves following up to the native send: queueing a linked draft records nothing", async () => {
    const written = { ...draft, to: "ann@example.org", subject: "Plans", body: "Hello", followUpTaskId: "follow-1", completesTaskId: "task-1" };
    vi.spyOn(mailClient, "listDrafts").mockResolvedValue([written]);
    vi.spyOn(mailClient, "listOutbox").mockResolvedValue([]);
    vi.spyOn(mailClient, "listScheduledSummaries").mockResolvedValue([]);
    vi.spyOn(mailClient, "listIdentities").mockResolvedValue([]);
    vi.spyOn(mailClient, "saveDraft").mockImplementation(async (value) => ({ ...value, revision: value.revision + 1 }));
    const queue = vi.spyOn(mailClient, "queueDraft").mockResolvedValue({ ...outbox, draft: written });
    const record = vi.spyOn(mailClient, "recordFollowUp");
    let state: ReturnType<typeof useCorrespondence>;
    function Harness() {
      state = useCorrespondence([], undefined, undefined, ...snippetArgs, null);
      return <>
        <button onClick={() => state.openDraft(written)}>Open</button>
        {state.renderComposer()}
      </>;
    }
    try {
      render(<Harness />);
      await waitFor(() => expect(state.drafts).toHaveLength(1));
      await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Open" })); });
      await act(async () => { fireEvent.click(await screen.findByRole("button", { name: "Send" })); });
      await waitFor(() => expect(queue).toHaveBeenCalled());
      await waitFor(() => expect(state.activeDraft).toBeNull());
      expect(record).not.toHaveBeenCalled();
    } finally {
      cleanup();
    }
  });

  it("records the times a reply offers on its draft, for a new reply and for the open draft", async () => {
    const lunch = { start: "2099-12-03T18:00:00Z", end: "2099-12-03T19:00:00Z" };
    const dinner = { start: "2099-12-04T23:00:00Z", end: "2099-12-05T00:00:00Z" };
    vi.spyOn(mailClient, "listDrafts").mockResolvedValue([]);
    vi.spyOn(mailClient, "listOutbox").mockResolvedValue([]);
    vi.spyOn(mailClient, "listScheduledSummaries").mockResolvedValue([]);
    vi.spyOn(mailClient, "listIdentities").mockResolvedValue([]);
    vi.spyOn(mailClient, "createDraft").mockResolvedValue({ ...draft, mode: "reply", sourceId: "stan-message", to: "stan@example.com" });
    const save = vi.spyOn(mailClient, "saveDraft").mockImplementation(async (value) => ({ ...value, revision: value.revision + 1 }));
    let state: ReturnType<typeof useCorrespondence>;
    function Harness() {
      state = useCorrespondence([], "stan-message", "me@example.com", ...snippetArgs, "stan-thread");
      return <>{state.renderComposer()}</>;
    }
    try {
      render(<Harness />);
      await act(async () => { state.replyWithAvailability("Thu, Dec 3 · 1:00 – 2:00 PM", "stan-message", [lunch]); });
      await waitFor(() => expect(state.activeDraft?.offeredTimes).toEqual([lunch]));
      expect(save).toHaveBeenCalledWith(expect.objectContaining({ offeredTimes: [lunch] }));
      // Inserting more times into the open draft adds them, without repeating the first.
      await screen.findByRole("textbox", { name: "Message Body" });
      act(() => state.insertIntoDraft("Fri, Dec 4 · 6:00 – 7:00 PM", [lunch, dinner]));
      await act(async () => { await state.flushDraft(); });
      expect(save).toHaveBeenLastCalledWith(expect.objectContaining({ offeredTimes: [lunch, dinner] }));
    } finally {
      cleanup();
    }
  });

  it("hands each message the composer queues to the send suggestion", async () => {
    const written = { ...draft, to: "ann@example.org", subject: "Plans", body: "Hello" };
    const queued = { ...outbox, draft: written };
    vi.spyOn(mailClient, "listDrafts").mockResolvedValue([written]);
    vi.spyOn(mailClient, "listOutbox").mockResolvedValue([]);
    vi.spyOn(mailClient, "listScheduledSummaries").mockResolvedValue([]);
    vi.spyOn(mailClient, "listIdentities").mockResolvedValue([]);
    vi.spyOn(mailClient, "saveDraft").mockImplementation(async (value) => ({ ...value, revision: value.revision + 1 }));
    vi.spyOn(mailClient, "queueDraft").mockResolvedValue(queued);
    const onQueuedSend = vi.fn();
    let state: ReturnType<typeof useCorrespondence>;
    function Harness() {
      state = useCorrespondence([], undefined, undefined, ...snippetArgs, null, undefined, undefined, undefined, onQueuedSend);
      return <>
        <button onClick={() => state.openDraft(written)}>Open</button>
        {state.renderComposer()}
      </>;
    }
    try {
      render(<Harness />);
      await waitFor(() => expect(state.drafts).toHaveLength(1));
      await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Open" })); });
      await act(async () => { fireEvent.click(await screen.findByRole("button", { name: "Send" })); });
      await waitFor(() => expect(onQueuedSend).toHaveBeenCalledExactlyOnceWith(queued));
    } finally {
      cleanup();
    }
  });

  it("reports a linked send leaving once, only after it was seen waiting", async () => {
    vi.spyOn(mailClient, "listDraftSummaries").mockResolvedValue([]);
    vi.spyOn(mailClient, "listScheduledSummaries").mockResolvedValue([]);
    const linked = (id: string, state: OutboxItem["state"], link: Partial<Draft>) => summarizeOutbox({ ...outbox, id, state, draft: { ...draft, id: `draft-${id}`, ...link } });
    const list = vi.spyOn(mailClient, "listOutboxSummaries").mockResolvedValue([
      linked("already-sent", "sent", { completesTaskId: "t0" }), linked("waiting", "undo_pending", { completesTaskId: "t1" }), linked("plain", "undo_pending", {}),
    ]);
    const { result } = renderHook(() => useCorrespondence([], undefined, undefined, ...snippetArgs, null));
    await waitFor(() => expect(result.current.outbox).toHaveLength(3));
    expect(result.current.linkedSendRevision).toBe(0);

    list.mockResolvedValue([linked("already-sent", "sent", { completesTaskId: "t0" }), linked("waiting", "sent", { completesTaskId: "t1" }), linked("plain", "sent", {})]);
    await act(async () => { await result.current.refresh(); });
    expect(result.current.linkedSendRevision).toBe(1);
    await act(async () => { await result.current.refresh(); });
    expect(result.current.linkedSendRevision).toBe(1);

    // An undone send never reports.
    list.mockResolvedValue([linked("undone", "undo_pending", { followUpTaskId: "t2" })]);
    await act(async () => { await result.current.refresh(); });
    list.mockResolvedValue([linked("undone", "canceled", { followUpTaskId: "t2" })]);
    await act(async () => { await result.current.refresh(); });
    expect(result.current.linkedSendRevision).toBe(1);
  });

  it("reloads drafts after each pull and reopens the open draft on a version saved elsewhere", async () => {
    let onSync: () => void = () => {};
    listenMock.mockImplementation(async (event: string, handler: () => void) => { if (event === "drafts-changed") onSync = handler; return () => {}; });
    installTauriInternals();
    try {
      const opened = { ...draft, subject: "Plans", body: "Started here" };
      const listDrafts = vi.spyOn(mailClient, "listDrafts").mockResolvedValue([opened]);
      vi.spyOn(mailClient, "listOutbox").mockResolvedValue([]);
      vi.spyOn(mailClient, "listScheduledSummaries").mockResolvedValue([]);
      vi.spyOn(mailClient, "listIdentities").mockResolvedValue([]);
      function Harness() {
        const state = useCorrespondence([], undefined, undefined, ...snippetArgs, null);
        return <>
          <button onClick={() => state.openDraft(opened)}>Open</button>
          {state.renderComposer()}
        </>;
      }
      render(<Harness />);
      await waitFor(() => expect(listenMock).toHaveBeenCalledWith("drafts-changed", expect.any(Function)));
      await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Open" })); });
      expect(screen.getByRole("textbox", { name: "Subject" })).toHaveValue("Plans");

      listDrafts.mockResolvedValue([{ ...opened, revision: opened.revision + 1, subject: "Plans from the laptop", updatedAt: 5 }]);
      await act(async () => { onSync(); });
      await waitFor(() => expect(screen.getByRole("textbox", { name: "Subject" })).toHaveValue("Plans from the laptop"));
    } finally {
      Reflect.deleteProperty(window, "__TAURI_INTERNALS__");
      cleanup();
    }
  });

  it.each([
    ["drafts-changed", "Draft sync listener"],
    ["compose-before-exit", "compose-before-exit listener"],
  ] as const)("reports a rejected %s listener without an unhandled rejection on unmount", async (eventName, task) => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    const reason = new Error("listen failed");
    listenMock.mockImplementation(async (event: string, _handler: () => void) => {
      if (event === eventName) throw reason;
      return () => {};
    });
    installTauriInternals();
    try {
      vi.spyOn(mailClient, "listDrafts").mockResolvedValue([]);
      vi.spyOn(mailClient, "listOutbox").mockResolvedValue([]);
      function Harness() {
        useCorrespondence([], undefined, undefined, ...snippetArgs, null);
        return null;
      }
      const { unmount } = render(<Harness />);
      await waitFor(() => expect(warn).toHaveBeenCalledWith(`${task} failed:`, reason));
      expect(() => unmount()).not.toThrow();
    } finally {
      Reflect.deleteProperty(window, "__TAURI_INTERNALS__");
      warn.mockRestore();
      listenMock.mockImplementation(async (_event: string, _handler: () => void) => () => {});
    }
  });

  it.each(["reply", "replyAll"] as const)("starts a %s to the selected message with only the selected quote", async (mode) => {
    vi.spyOn(mailClient, "listDrafts").mockResolvedValue([]);
    vi.spyOn(mailClient, "listOutbox").mockResolvedValue([]);
    const createDraft = vi.spyOn(mailClient, "createDraft").mockResolvedValue({
      ...draft, revision: 0, mode, body: "\n\nOn Tuesday, Sender wrote:\n> Full message", bodyHtml: "",
    });
    const saveDraft = vi.spyOn(mailClient, "saveDraft").mockImplementation(async (next) => ({ ...next, revision: 1 }));
    const { result } = renderHook(() => useCorrespondence([], "latest", "account@example.com", ...snippetArgs, "thread-1"));

    act(() => result.current.context[mode]("older", "One line\nAnother line"));
    await waitFor(() => expect(result.current.activeDraft?.revision).toBe(1));
    expect(createDraft).toHaveBeenCalledWith(mode, "older", "account@example.com");
    expect(saveDraft.mock.calls[0]?.[0]?.body).toBe("\n\nOn Tuesday, Sender wrote:\n> One line\n> Another line");
  });

  it("starts a forward to the selected message with only the selected quote", async () => {
    vi.spyOn(mailClient, "listDrafts").mockResolvedValue([]);
    vi.spyOn(mailClient, "listOutbox").mockResolvedValue([]);
    const header = "---------- Forwarded message ----------\nFrom: Sender\nDate: Tuesday\nSubject: Subject\nTo: Me\n\n";
    const createDraft = vi.spyOn(mailClient, "createDraft").mockResolvedValue({
      ...draft, revision: 0, mode: "forward", body: "", forwardedContent: { html: "<p>Full message</p>", text: header + "Full message" },
    });
    const saveDraft = vi.spyOn(mailClient, "saveDraft").mockImplementation(async (next) => ({ ...next, revision: 1 }));
    const { result } = renderHook(() => useCorrespondence([], "latest", "account@example.com", ...snippetArgs, "thread-1"));

    act(() => result.current.context.forward("older", "One line\nAnother line"));
    await waitFor(() => expect(result.current.activeDraft?.revision).toBe(1));
    expect(createDraft).toHaveBeenCalledWith("forward", "older", "account@example.com");
    expect(saveDraft.mock.calls[0]?.[0]?.forwardedContent?.text).toBe(header + "> One line\n> Another line");
  });

  it("edits a sent message as new: saves only sanitized HTML and fetches its inline images first", async () => {
    vi.spyOn(mailClient, "listDrafts").mockResolvedValue([]);
    vi.spyOn(mailClient, "listOutbox").mockResolvedValue([]);
    const inline = { id: "map", name: "map.png", size: 3, mime: "image/png", ready: false, messageId: "sent", providerId: null, inline: true, contentId: "map@example.com" };
    const file = { ...inline, id: "menu", name: "menu.pdf", mime: "application/pdf", inline: false, contentId: null };
    const createDraftFromSent = vi.spyOn(mailClient, "createDraftFromSent").mockResolvedValue({
      ...draft, revision: 0, subject: "Dinner on Saturday", body: "Join us Saturday",
      bodyHtml: "<p onclick=\"steal()\">Join us <strong>Saturday</strong></p><script>steal()</script><img src=\"https://tracker.example/pixel.gif\"><img src=\"cid:map@example.com\"><a href=\"javascript:steal()\">RSVP</a>",
      attachments: [inline, file],
    });
    const saveDraft = vi.spyOn(mailClient, "saveDraft").mockImplementation(async (next) => ({ ...next, revision: next.revision + 1 }));
    const fetchAttachment = vi.spyOn(mailClient, "fetchAttachment").mockImplementation(async (_id, attachmentId) => ({
      ...draft, revision: 2, attachments: [{ ...inline, ready: attachmentId === "map" }, file],
    }));
    const createDraft = vi.spyOn(mailClient, "createDraft");
    const { result } = renderHook(() => useCorrespondence([], "latest", "account@example.com", ...snippetArgs, "thread-1"));

    act(() => result.current.context.editAsNew("sent"));
    await waitFor(() => expect(result.current.activeDraft?.revision).toBe(2));
    expect(createDraftFromSent).toHaveBeenCalledWith("sent", "account@example.com");
    expect(createDraft).not.toHaveBeenCalled();
    const saved = saveDraft.mock.calls[0]?.[0]?.bodyHtml ?? "";
    expect(saved).toContain("Join us <strong>Saturday</strong>");
    expect(saved).toContain('src="cid:map@example.com"');
    expect(saved).not.toMatch(/script|onclick|tracker\.example|javascript:/);
    // Only the inline image the body shows downloads before opening; the
    // composer downloads ordinary attachments once it is open.
    expect(fetchAttachment.mock.calls.map(([, attachmentId]) => attachmentId)).toEqual(["map"]);
    expect(result.current.activeDraft?.to).toBe("");
  });

  it("copies an Outbox send from the account that sent it when no conversation is selected", async () => {
    vi.spyOn(mailClient, "listDrafts").mockResolvedValue([]);
    vi.spyOn(mailClient, "listOutbox").mockResolvedValue([]);
    const createDraftFromSent = vi.spyOn(mailClient, "createDraftFromSent").mockResolvedValue({ ...draft, subject: "Dinner" });
    const { result } = renderHook(() => useCorrespondence([], undefined, undefined, ...snippetArgs, null));

    act(() => result.current.context.editAsNew("provider-sent", "me@example.com"));
    await waitFor(() => expect(result.current.activeDraft?.subject).toBe("Dinner"));
    expect(createDraftFromSent).toHaveBeenCalledWith("provider-sent", "me@example.com");
  });

  it("still opens an Edit as New copy when its inline image cannot download", async () => {
    vi.spyOn(mailClient, "listDrafts").mockResolvedValue([]);
    vi.spyOn(mailClient, "listOutbox").mockResolvedValue([]);
    vi.spyOn(console, "warn").mockImplementation(() => {});
    const inline = { id: "map", name: "map.png", size: 3, mime: "image/png", ready: false, messageId: "sent", providerId: null, inline: true, contentId: "map@example.com" };
    vi.spyOn(mailClient, "createDraftFromSent").mockResolvedValue({ ...draft, revision: 0, subject: "Picnic", body: "Hi", bodyHtml: "", attachments: [inline] });
    const saveDraft = vi.spyOn(mailClient, "saveDraft");
    vi.spyOn(mailClient, "fetchAttachment").mockRejectedValue(new Error("offline"));
    const { result } = renderHook(() => useCorrespondence([], "latest", "account@example.com", ...snippetArgs, "thread-1"));

    act(() => result.current.context.editAsNew("sent"));
    await waitFor(() => expect(result.current.activeDraft?.subject).toBe("Picnic"));
    // A plain-text copy has no HTML to sanitize, so nothing extra is saved.
    expect(saveDraft).not.toHaveBeenCalled();
  });

  it("cancels the pending outbox send and refreshes the lists", async () => {
    // Fake timers keep the one-second outbox poll from firing on its own, so
    // every listOutbox call below comes from a load or an explicit refresh.
    vi.useFakeTimers();
    const flush = () => act(async () => { await vi.advanceTimersByTimeAsync(0); });
    vi.spyOn(mailClient, "listDrafts").mockResolvedValue([]);
    const listOutbox = vi.spyOn(mailClient, "listOutbox").mockResolvedValue([outbox]);
    const cancelSend = vi.spyOn(mailClient, "cancelSend").mockResolvedValue(draft);
    const { result } = renderHook(() => useCorrespondence([], undefined, undefined, ...snippetArgs, null));
    await flush();
    expect(result.current.context.canUndoSend).toBe(true);
    expect(listOutbox).toHaveBeenCalledTimes(1);

    act(() => result.current.context.undoSend());
    await flush();
    expect(cancelSend).toHaveBeenCalledTimes(1);
    expect(cancelSend).toHaveBeenCalledWith("outbox-1");
    expect(listOutbox).toHaveBeenCalledTimes(2);
    expect(result.current.activeDraft).toEqual(draft);

    // Control: the poll is what would otherwise have added calls.
    await act(async () => { await vi.advanceTimersByTimeAsync(1000); });
    expect(listOutbox).toHaveBeenCalledTimes(3);
  });

  it("guards duplicate recovery actions until the first request settles", async () => {
    vi.spyOn(mailClient, "listDrafts").mockResolvedValue([]);
    vi.spyOn(mailClient, "listOutbox").mockResolvedValue([]);
    let resolveRecovery!: (value: Draft) => void;
    const recoverSend = vi.spyOn(mailClient, "recoverSend").mockReturnValue(new Promise((resolve) => { resolveRecovery = resolve; }));
    const { result } = renderHook(() => useCorrespondence([], undefined, undefined, ...snippetArgs, null));

    act(() => {
      result.current.restoreFailedSend("outbox-1");
      result.current.restoreFailedSend("outbox-1");
    });
    expect(recoverSend).toHaveBeenCalledTimes(1);
    expect(result.current.pendingOutboxActions.has("outbox-1")).toBe(true);

    await act(async () => resolveRecovery(draft));
    await waitFor(() => expect(result.current.pendingOutboxActions.has("outbox-1")).toBe(false));
  });
  it("shows peer schedules read-only without recipients or invented delivery outcomes", () => {
    const report: ScheduledSendReport={operationId:"remote",ownerInstallationId:"peer",ownerSyncDeviceId:null,ownerNameAtCreation:"MacBook",account:"me@example.com",subject:"Remote schedule",scheduledAt:10,timeZone:"UTC",state:"scheduled",blockedReason:null,reportRevision:1,statusChangedAt:1};
    const undo=vi.fn(),restore=vi.fn(),reconcile=vi.fn(),editAsNew=vi.fn();
    const [entry] = outboxEntries([], [report]);
    if (!entry) throw new Error("expected a peer entry");
    render(<OutboxList entries={[entry]} selectedKey={null} clock={20} onSelect={vi.fn()} />);
    expect(screen.getByRole("option", { name: /Remote schedule/ })).toHaveTextContent("Awaiting an update from MacBook");
    expect(screen.getByRole("option")).not.toHaveTextContent(/To /);
    cleanup();
    const { container } = render(<OutboxDetail entry={entry} clock={20} onUndo={undo} onRestore={restore} onReconcile={reconcile} onEditAsNew={editAsNew} />);
    expect(screen.getByText("Scheduled time passed; awaiting an update from MacBook")).toBeInTheDocument();
    expect(screen.getByText("Manage on MacBook")).toBeInTheDocument();
    expect(screen.queryAllByRole("button")).toHaveLength(0);
    expect(container.querySelector(".message-stack")).toBeNull();
    expect(undo).not.toHaveBeenCalled();expect(restore).not.toHaveBeenCalled();expect(reconcile).not.toHaveBeenCalled();expect(editAsNew).not.toHaveBeenCalled();
    cleanup();
  });

  it("keeps every Outbox row's checkbox column and checks only rows a batch action can use", () => {
    const report: ScheduledSendReport = {operationId:"remote",ownerInstallationId:"peer",ownerSyncDeviceId:null,ownerNameAtCreation:"MacBook",account:"me@example.com",subject:"Remote schedule",scheduledAt:10,timeZone:"UTC",state:"scheduled",blockedReason:null,reportRevision:1,statusChangedAt:1};
    const entries = outboxEntries([{ ...outbox, id: "failed", state: "failed" }, { ...outbox, id: "sending", state: "sending" }], [report]);
    const toggle = vi.fn(), gesture = vi.fn(), select = vi.fn();
    render(<OutboxList entries={entries} selectedKey={null} clock={20} onSelect={select} checkedKeys={new Set(["local:failed"])} onToggleCheck={toggle} onSelectionGesture={gesture} />);
    const rows = screen.getAllByRole("option");
    for (const row of rows) expect(row.querySelector(".row-leading")).not.toBeNull();
    expect(rows.map((row) => Boolean(row.querySelector(".row-check")))).toEqual([true, false, false]);
    const firstRow = rows[0];
    const secondRow = rows[1];
    if (!firstRow || !secondRow) throw new Error("expected two outbox rows");
    expect(firstRow).toHaveTextContent("Selected for batch actions");
    fireEvent.click(firstRow.querySelector(".row-check")!);
    expect(toggle).toHaveBeenCalledWith("local:failed");
    fireEvent.click(firstRow, { metaKey: true });
    expect(gesture).toHaveBeenCalledWith("local:failed", "toggle");
    fireEvent.click(secondRow, { metaKey: true });
    expect(gesture).toHaveBeenCalledTimes(1);
    expect(select).toHaveBeenCalledWith("local:sending");
    cleanup();
  });

  it("returns several sends to Drafts without opening them, and discards failed ones", async () => {
    vi.spyOn(mailClient, "listDrafts").mockResolvedValue([]);
    vi.spyOn(mailClient, "listOutbox").mockResolvedValue([]);
    vi.spyOn(mailClient, "listScheduledSummaries").mockResolvedValue([]);
    const cancel = vi.spyOn(mailClient, "cancelSend").mockImplementation(async (id) => ({ ...draft, id: `draft-${id}` }));
    const recover = vi.spyOn(mailClient, "recoverSend").mockImplementation(async (id) => ({ ...draft, id: `draft-${id}` }));
    const discard = vi.spyOn(mailClient, "discardDraft").mockResolvedValue();
    const { result } = renderHook(() => useCorrespondence([], undefined, undefined, ...snippetArgs, null));
    await act(async () => { await result.current.returnSendsToDrafts(["a", "b"]); });
    expect(cancel.mock.calls.map(([id]) => id)).toEqual(["a", "b"]);
    expect(result.current.activeDraft).toBeNull();
    await act(async () => { await result.current.discardFailedSends(["c"]); });
    expect(recover).toHaveBeenCalledWith("c");
    expect(discard).toHaveBeenCalledWith("draft-c");

    cancel.mockRejectedValueOnce(new Error("Delivery has already started"));
    await act(async () => { await result.current.returnSendsToDrafts(["d", "e"]); });
    expect(cancel).toHaveBeenCalledTimes(4);
  });

  it("keeps local schedules out of the undo banner and deduplicates owner summaries", async () => {
    const report:ScheduledSendReport={operationId:outbox.id,ownerInstallationId:"self",ownerSyncDeviceId:null,ownerNameAtCreation:"Desktop",account:draft.account,subject:draft.subject,scheduledAt:Date.now()+60000,timeZone:"UTC",state:"scheduled",blockedReason:null,reportRevision:1,statusChangedAt:Date.now()};
    vi.spyOn(mailClient,"listDrafts").mockResolvedValue([]);
    vi.spyOn(mailClient,"listOutbox").mockResolvedValue([{...outbox,state:"scheduled",schedule:{report,canManage:true,visibility:"pending"}}]);
    vi.spyOn(mailClient,"listScheduledSummaries").mockResolvedValue([report]);
    const {result}=renderHook(() => useCorrespondence([],undefined,undefined,...snippetArgs,null));
    await waitFor(() => expect(result.current.outboxCount).toBe(1));
    expect(result.current.summaries).toHaveLength(0);expect(result.current.context.canUndoSend).toBe(false);
  });

  it("requires overdue confirmation on its owner and guards duplicate Send now", async () => {
    const report:ScheduledSendReport={operationId:outbox.id,ownerInstallationId:"self",ownerSyncDeviceId:null,ownerNameAtCreation:"Desktop",account:draft.account,subject:draft.subject,scheduledAt:10,timeZone:"UTC",state:"overdue",blockedReason:null,reportRevision:3,statusChangedAt:11};
    const sendNow=vi.spyOn(mailClient,"sendScheduledNow").mockResolvedValue();
    const changed=vi.fn().mockResolvedValue(undefined);
    const [entry] = outboxEntries([{...outbox,state:"overdue",schedule:{report,canManage:true,visibility:"local"}}], []);
    if (!entry) throw new Error("expected a local entry");
    render(<OutboxDetail entry={entry} clock={20} onUndo={vi.fn()} onRestore={vi.fn()} onReconcile={vi.fn()} onChanged={changed} />);
    fireEvent.click(screen.getByRole("button",{name:"Send now"}));fireEvent.click(screen.getByRole("button",{name:"Send now"}));
    await waitFor(() => expect(changed).toHaveBeenCalledTimes(1));expect(sendNow).toHaveBeenCalledTimes(1);expect(sendNow).toHaveBeenCalledWith(outbox.id,3);
    cleanup();
  });

});

describe("outboxStateLabel", () => {
  it.each([
    ["unverifiable", "May have been sent"],
    ["uncertain", "Checking delivery"],
    ["failed", "Not sent"],
  ] as const)("maps %s to a plain label", (state, label) => {
    expect(outboxStateLabel(state)).toBe(label);
  });

  it.each(["scheduled", "overdue", "ready", "sending", "sent", "canceled"] as const)(
    "leaves %s unchanged so existing copy is unaffected",
    (state) => {
      expect(outboxStateLabel(state)).toBe(state);
    },
  );
});

const localEntry = (item: OutboxItem): OutboxEntry => ({ key: `local:${item.id}`, kind: "local", item });
const renderDetail = (item: OutboxItem, props: Partial<Parameters<typeof OutboxDetail>[0]> = {}) =>
  render(<OutboxDetail entry={localEntry(item)} clock={0} onUndo={vi.fn()} onRestore={vi.fn()} onReconcile={vi.fn()} {...props} />);

describe("Outbox send-state labels and Sent-copy notice", () => {
  afterEach(cleanup);

  it("shows the plain unverifiable label and keeps the explanatory error paragraph", () => {
    const item: OutboxItem = {
      ...outbox,
      state: "unverifiable",
      error: "This message may have been sent, but delivery could not be confirmed.",
    };
    render(<OutboxList entries={[localEntry(item)]} selectedKey={null} clock={0} onSelect={vi.fn()} />);
    expect(screen.getByRole("option")).toHaveTextContent("May have been sent");
    cleanup();
    renderDetail(item);
    expect(screen.getByText("May have been sent")).toBeInTheDocument();
    expect(screen.getByText(/delivery could not be confirmed/)).toBeInTheDocument();
    expect(screen.queryByText("unverifiable")).not.toBeInTheDocument();
  });

  it("labels uncertain and failed in plain language", () => {
    render(<OutboxList entries={outboxEntries([{ ...outbox, id: "a", state: "uncertain" }, { ...outbox, id: "b", state: "failed" }], [])} selectedKey={null} clock={0} onSelect={vi.fn()} />);
    expect(screen.getByText("Checking delivery")).toBeInTheDocument();
    expect(screen.getByText("Not sent")).toBeInTheDocument();
  });

  it("shows a one-line notice for an abandoned Sent copy using its plain error", () => {
    const item: OutboxItem = {
      ...outbox,
      state: "sent",
      sentCopy: { state: "abandoned", error: "Your message was sent, but a copy couldn't be saved to your Sent folder because no Sent folder is set up for this account." },
    };
    renderDetail(item);
    expect(screen.getByText(/no Sent folder is set up/)).toBeInTheDocument();
  });

  it.each(["pending", "verify", "done"] as const)("shows nothing for a %s Sent-copy state", (state) => {
    const item: OutboxItem = { ...outbox, state: "sent", sentCopy: { state, error: "should not appear" } };
    renderDetail(item);
    expect(screen.queryByText("should not appear")).not.toBeInTheDocument();
  });
});

describe("Outbox list and reader", () => {
  afterEach(cleanup);
  const sent: OutboxItem = { ...outbox, id: "sent", state: "sent", providerId: "provider-sent", draft: { ...draft, subject: "Dinner", to: "Ana Lima <ana@example.com>, bo@example.com" } };
  const failed: OutboxItem = { ...outbox, id: "failed", state: "failed", draft: { ...draft, subject: "Report" } };
  const canceled: OutboxItem = { ...outbox, id: "canceled", state: "canceled", draft: { ...draft, subject: "Never mind" } };

  it("lists outgoing sends as selectable rows with recipients, subject, and status", () => {
    const onSelect = vi.fn();
    const queued: OutboxItem = { ...sent, id: "queued", state: "undo_pending", deadline: 5_000, providerId: null };
    const entries = outboxEntries([queued, failed, canceled, sent], []);
    render(<OutboxList entries={entries} selectedKey={null} clock={0} onSelect={onSelect} />);
    const rows = screen.getAllByRole("option");
    expect(rows).toHaveLength(2);
    const firstRow = rows[0];
    const secondRow = rows[1];
    if (!firstRow || !secondRow) throw new Error("expected two outbox rows");
    expect(firstRow).toHaveAttribute("aria-selected", "true");
    expect(firstRow).toHaveTextContent("To Ana Lima, bo@example.com");
    expect(firstRow).toHaveTextContent("Dinner");
    expect(firstRow).toHaveTextContent("Undo available · 5s");
    expect(secondRow).toHaveAttribute("aria-selected", "false");
    expect(secondRow.querySelector(".outbox-row-status.problem")).toHaveTextContent("Not sent");
    expect(screen.queryByText("Never mind")).not.toBeInTheDocument();
    expect(screen.queryByText("sent")).not.toBeInTheDocument();
    const secondEntry = entries[1];
    if (!secondEntry) throw new Error("expected a second outbox entry");
    fireEvent.click(secondRow);
    expect(onSelect).toHaveBeenCalledWith(secondEntry.key);
  });

  it("shows the selected send's message and offers Edit as New for a delivered send", () => {
    const editAsNew = vi.fn();
    renderDetail(sent, { onEditAsNew: editAsNew, children: <p>Message body</p> });
    expect(screen.getByRole("heading", { name: "Dinner" })).toBeInTheDocument();
    expect(screen.getByText("Message body")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Edit as New" }));
    expect(editAsNew).toHaveBeenCalledWith("provider-sent", "me@example.com");
  });

  it("offers recovery, not Edit as New, for a send that did not go out", () => {
    const restore = vi.fn();
    renderDetail(failed, { onRestore: restore, onEditAsNew: vi.fn() });
    expect(screen.queryByRole("button", { name: "Edit as New" })).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Restore Draft" }));
    expect(restore).toHaveBeenCalledWith("failed");
  });

  it("keeps Edit as New hidden until the provider's message id is known", () => {
    renderDetail({ ...sent, providerId: null }, { onEditAsNew: vi.fn() });
    expect(screen.queryByRole("button", { name: "Edit as New" })).not.toBeInTheDocument();
  });

  it("shows the account color dot in OutboxDetail for local (even with an alias) and peer entries", () => {
    const colors = new Map([["me@example.com", "#34a853"]]);
    const aliased: OutboxItem = { ...sent, draft: { ...sent.draft, account: "me@example.com", from: "alias@example.org" } };
    const { container, rerender } = render(
      <OutboxDetail entry={localEntry(aliased)} clock={0} onUndo={vi.fn()} onRestore={vi.fn()} onReconcile={vi.fn()} accountColors={colors} />,
    );
    expect(container.querySelector(".reader-account-scope")).toHaveTextContent("From alias@example.org");
    expect(container.querySelector(".reader-account-scope .account-dot")).toHaveStyle({ background: "#34a853" });

    const report: ScheduledSendReport = {
      operationId: "remote", ownerInstallationId: "peer", ownerSyncDeviceId: null, ownerNameAtCreation: "MacBook",
      account: "me@example.com", subject: "Remote schedule", scheduledAt: 10, timeZone: "UTC",
      state: "scheduled", blockedReason: null, reportRevision: 1, statusChangedAt: 1,
    };
    const [peer] = outboxEntries([], [report]);
    if (!peer) throw new Error("expected a peer entry");
    rerender(<OutboxDetail entry={peer} clock={20} onUndo={vi.fn()} onRestore={vi.fn()} onReconcile={vi.fn()} accountColors={colors} />);
    expect(container.querySelector(".reader-account-scope")).toHaveTextContent("From me@example.com");
    expect(container.querySelector(".reader-account-scope .account-dot")).toHaveStyle({ background: "#34a853" });

    rerender(<OutboxDetail entry={localEntry(aliased)} clock={0} onUndo={vi.fn()} onRestore={vi.fn()} onReconcile={vi.fn()} />);
    expect(container.querySelector(".reader-account-scope .account-dot")).toBeNull();

    rerender(<OutboxDetail entry={localEntry(aliased)} clock={0} onUndo={vi.fn()} onRestore={vi.fn()} onReconcile={vi.fn()} accountColors={new Map()} />);
    expect(container.querySelector(".reader-account-scope .account-dot")).toBeNull();
  });
});
