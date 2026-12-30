import { act, cleanup, renderHook, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Account, Label } from "./domain";
import { mailClient } from "./data/client";
import { conversationLabelGroups } from "./labels";
import { LABEL_WARMUP_STAGGER_MS, useLabelCatalog } from "./useLabelCatalog";
import { installTauriInternals } from "./test/tauriInternals";

const listenMock = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/event", () => ({ listen: listenMock }));

const account = "me@example.com";
const otherAccount = "other@example.com";
const accounts: Account[] = [];
const inbox: Label = { id: "INBOX", name: "Inbox", kind: "system" };
const clients: Label = { id: "lf:Clients", name: "Clients", kind: "user" };
const projects: Label = { id: "folder:Folders/Projects", name: "Folders/Projects", kind: "folder" };

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((done) => { resolve = done; });
  return { promise, resolve };
}

describe("useLabelCatalog", () => {
  let emitLabelsChanged: (accountId: string) => void;
  const unlisten = vi.fn();

  beforeEach(() => {
    emitLabelsChanged = () => {};
    installTauriInternals();
    listenMock.mockImplementation(async (event: string, handler: (event: { payload: string }) => void) => {
      if (event === "labels-changed") emitLabelsChanged = (payload) => handler({ payload });
      return unlisten;
    });
    vi.spyOn(mailClient, "listLabels").mockResolvedValue([inbox]);
  });

  afterEach(() => {
    cleanup();
    Reflect.deleteProperty(window, "__TAURI_INTERNALS__");
    vi.restoreAllMocks();
    listenMock.mockReset();
    unlisten.mockReset();
  });

  function renderCatalog(target: string | undefined = undefined, connectedAccounts = accounts) {
    return renderHook(({ targetAccount }) => useLabelCatalog(connectedAccounts, account, targetAccount, async () => {}), {
      initialProps: { targetAccount: target },
    });
  }

  it.each([clients, projects])("resolves newly synced $kind labels after the catalog was cached", async (added) => {
    const { result } = renderCatalog();
    await waitFor(() => expect(result.current.labelsByAccount[account]).toEqual([inbox]));
    expect(conversationLabelGroups([inbox.id, added.id], result.current.labelsByAccount[account]))
      .toEqual({ systemLabelNames: ["Inbox"], userLabels: [] });

    vi.mocked(mailClient.listLabels).mockResolvedValue([inbox, added]);
    expect(listenMock).toHaveBeenCalledWith("labels-changed", expect.any(Function));
    expect(listenMock).not.toHaveBeenCalledWith("mail-sync-activity", expect.any(Function));
    act(() => emitLabelsChanged(account));
    await waitFor(() => expect(result.current.labelsByAccount[account]).toEqual([inbox, added]));

    expect(conversationLabelGroups([inbox.id, added.id], result.current.labelsByAccount[account])).toEqual({
      systemLabelNames: added.kind === "folder" ? ["Inbox", added.name] : ["Inbox"],
      userLabels: added.kind === "user" ? [added] : [],
    });
    expect(mailClient.listLabels).toHaveBeenCalledTimes(2);
  });

  it("refreshes a cached account when Manage Labels opens, including after closing and reopening", async () => {
    const { result, rerender } = renderCatalog();
    await waitFor(() => expect(result.current.labelsByAccount[account]).toEqual([inbox]));

    vi.mocked(mailClient.listLabels).mockResolvedValue([inbox, clients]);
    rerender({ targetAccount: account });
    await waitFor(() => expect(result.current.labelsByAccount[account]).toEqual([inbox, clients]));

    rerender({ targetAccount: undefined });
    vi.mocked(mailClient.listLabels).mockResolvedValue([inbox, clients, projects]);
    rerender({ targetAccount: account });
    await waitFor(() => expect(result.current.labelsByAccount[account]).toEqual([inbox, clients, projects]));
    expect(mailClient.listLabels).toHaveBeenCalledTimes(3);
  });

  it("keeps account catalogs separate when a background account finishes syncing", async () => {
    const { result } = renderCatalog();
    await waitFor(() => expect(result.current.labelsByAccount[account]).toEqual([inbox]));
    vi.mocked(mailClient.listLabels).mockResolvedValue([clients]);
    act(() => emitLabelsChanged(otherAccount));
    await waitFor(() => expect(result.current.labelsByAccount[otherAccount]).toEqual([clients]));
    expect(result.current.labelsByAccount[account]).toEqual([inbox]);
    expect(mailClient.listLabels).toHaveBeenLastCalledWith(otherAccount);
  });

  it("retains cached labels on failure without looping, and retries at the next sync finish", async () => {
    const { result, rerender } = renderCatalog();
    await waitFor(() => expect(result.current.labelsByAccount[account]).toEqual([inbox]));
    vi.mocked(mailClient.listLabels).mockRejectedValue(new Error("offline"));
    await act(async () => emitLabelsChanged(account));
    rerender({ targetAccount: undefined });
    expect(result.current.labelsByAccount[account]).toEqual([inbox]);
    expect(mailClient.listLabels).toHaveBeenCalledTimes(2);

    vi.mocked(mailClient.listLabels).mockResolvedValue([inbox, clients]);
    act(() => emitLabelsChanged(account));
    await waitFor(() => expect(result.current.labelsByAccount[account]).toEqual([inbox, clients]));
  });

  it("ignores an older startup listing that resolves after the post-sync listing", async () => {
    const initial = deferred<Label[]>();
    vi.mocked(mailClient.listLabels).mockReturnValueOnce(initial.promise);
    const { result } = renderCatalog();
    await waitFor(() => expect(mailClient.listLabels).toHaveBeenCalledTimes(1));
    vi.mocked(mailClient.listLabels).mockResolvedValue([inbox, clients]);
    act(() => emitLabelsChanged(account));
    await waitFor(() => expect(result.current.labelsByAccount[account]).toEqual([inbox, clients]));

    await act(async () => initial.resolve([inbox]));
    expect(result.current.labelsByAccount[account]).toEqual([inbox, clients]);
  });

  it.each(["create", "rename", "delete"] as const)("does not let a pending listing undo a successful label %s", async (operation) => {
    vi.mocked(mailClient.listLabels).mockResolvedValue([inbox, clients]);
    vi.spyOn(mailClient, "createLabel").mockResolvedValue(projects);
    vi.spyOn(mailClient, "updateLabel").mockResolvedValue({ ...clients, name: "Customers" });
    vi.spyOn(mailClient, "deleteLabel").mockResolvedValue();
    const { result } = renderCatalog(account);
    await waitFor(() => expect(result.current.labelsByAccount[account]).toEqual([inbox, clients]));

    const stale = deferred<Label[]>();
    vi.mocked(mailClient.listLabels).mockReturnValueOnce(stale.promise);
    act(() => emitLabelsChanged(account));
    await act(async () => {
      if (operation === "create") await result.current.createLabel(projects.name);
      if (operation === "rename") await result.current.renameLabel(clients.id, "Customers");
      if (operation === "delete") await result.current.deleteLabel(clients.id);
    });
    await act(async () => stale.resolve([inbox, clients]));

    const expected = operation === "create" ? [inbox, clients, projects]
      : operation === "rename" ? [inbox, { ...clients, name: "Customers" }] : [inbox];
    expect(result.current.labelsByAccount[account]).toEqual(expected);
  });

  it.each(["renamed", "deleted", "partially renamed"] as const)("refreshes nested labels when a native IMAP parent is %s", async (resultKind) => {
    const nativeAccounts: Account[] = [{
      email: account, displayName: null, color: "#4285F4", status: "connected",
      provider: "imap", labelModel: "imapNativeLabels", sortOrder: 0, connectedAt: "",
      lastSyncedAt: null, onThisDevice: true,
    }];
    const child = { ...clients, id: "lf:Clients/Shared", name: "Clients/Shared" };
    const original = [inbox, clients, child];
    const renamed = { ...clients, name: "Customers" };
    const latest = resultKind === "deleted" ? [inbox, child]
      : [inbox, renamed, resultKind === "renamed" ? { ...child, name: "Customers/Shared" } : child];
    vi.mocked(mailClient.listLabels).mockResolvedValue(original);
    const { result } = renderCatalog(account, nativeAccounts);
    await waitFor(() => expect(result.current.labelsByAccount[account]).toEqual(original));
    const stale = deferred<Label[]>();
    vi.mocked(mailClient.listLabels).mockReturnValueOnce(stale.promise);
    act(() => emitLabelsChanged(account));
    vi.mocked(mailClient.listLabels).mockResolvedValue(latest);
    await act(async () => {
      if (resultKind === "deleted") {
        vi.spyOn(mailClient, "deleteLabel").mockResolvedValue();
        await result.current.deleteLabel(clients.id);
      } else if (resultKind === "partially renamed") {
        vi.spyOn(mailClient, "updateLabel").mockRejectedValue(new Error("Gmail did not confirm the full rename"));
        await expect(result.current.renameLabel(clients.id, renamed.name)).rejects.toThrow("full rename");
      } else {
        vi.spyOn(mailClient, "updateLabel").mockResolvedValue(renamed);
        await result.current.renameLabel(clients.id, renamed.name);
      }
    });
    await act(async () => stale.resolve(original));
    expect(result.current.labelsByAccount[account]).toEqual(latest);
  });

  describe("startup warming", () => {
    const names = ["first@example.com", "second@example.com", "third@example.com"];
    const warmAccounts: Account[] = names.map((email, sortOrder) => ({
      email, displayName: null, color: "#4285F4", status: "connected",
      provider: "gmail", labelModel: "gmailLabels", sortOrder, connectedAt: "",
      lastSyncedAt: null, onThisDevice: true,
    }));
    const listed = () => vi.mocked(mailClient.listLabels).mock.calls.map(([accountId]) => accountId);

    beforeEach(() => { vi.useFakeTimers(); });
    afterEach(() => { vi.useRealTimers(); });

    it("lists the visible account at once and warms the others one at a time", async () => {
      renderHook(() => useLabelCatalog(warmAccounts, undefined, undefined, async () => {}, names[1]));
      await act(async () => {});
      expect(listed()).toEqual([names[1]]);

      await act(async () => { await vi.advanceTimersByTimeAsync(LABEL_WARMUP_STAGGER_MS - 1); });
      expect(listed()).toEqual([names[1]]);
      await act(async () => { await vi.advanceTimersByTimeAsync(1); });
      expect(listed()).toEqual([names[1], names[0]]);

      await act(async () => { await vi.advanceTimersByTimeAsync(LABEL_WARMUP_STAGGER_MS); });
      expect(listed()).toEqual([names[1], names[0], names[2]]);
    });

    it("waits for a slow listing before starting the next account", async () => {
      const slow = deferred<Label[]>();
      vi.mocked(mailClient.listLabels).mockImplementation((accountId) =>
        accountId === names[0] ? slow.promise : Promise.resolve([inbox]));
      renderHook(() => useLabelCatalog(warmAccounts.slice(0, 2), undefined, undefined, async () => {}, null));
      await act(async () => { await vi.advanceTimersByTimeAsync(LABEL_WARMUP_STAGGER_MS * 3); });
      expect(listed()).toEqual([names[0]]);
      await act(async () => { slow.resolve([inbox]); });
      await act(async () => { await vi.advanceTimersByTimeAsync(LABEL_WARMUP_STAGGER_MS); });
      expect(listed()).toEqual([names[0], names[1]]);
    });

    it("keeps warming the remaining accounts after one listing fails", async () => {
      vi.mocked(mailClient.listLabels).mockImplementation((accountId) =>
        accountId === names[0] ? Promise.reject(new Error("offline")) : Promise.resolve([inbox]));
      renderHook(() => useLabelCatalog(warmAccounts, undefined, undefined, async () => {}, null));
      await act(async () => { await vi.advanceTimersByTimeAsync(LABEL_WARMUP_STAGGER_MS * 3); });
      expect(listed()).toEqual(names);
    });

    it("stops warming when the hook unmounts", async () => {
      const { unmount } = renderHook(() => useLabelCatalog(warmAccounts, undefined, undefined, async () => {}, names[0]));
      await act(async () => {});
      unmount();
      await vi.advanceTimersByTimeAsync(LABEL_WARMUP_STAGGER_MS * 3);
      expect(listed()).toEqual([names[0]]);
    });
  });

  it("ignores labels-changed payloads that are not a non-empty string account id", async () => {
    const { result } = renderCatalog();
    await waitFor(() => expect(result.current.labelsByAccount[account]).toEqual([inbox]));
    vi.mocked(mailClient.listLabels).mockClear();
    const emit = emitLabelsChanged as unknown as (payload: unknown) => void;

    act(() => { emit(null); emit({}); emit(123); emit(""); });
    await act(async () => {});

    expect(mailClient.listLabels).not.toHaveBeenCalled();
    expect(result.current.labelsByAccount).toEqual({ [account]: [inbox] });
  });

  it("reports a rejected labels listener instead of an unhandled rejection", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    const reason = new Error("listen failed");
    listenMock.mockRejectedValue(reason);
    const { unmount } = renderCatalog();

    await waitFor(() => expect(warn).toHaveBeenCalledWith("labels-changed listener failed:", reason));
    expect(() => unmount()).not.toThrow();
  });

  it("stops listening and ignores pending listings after unmount", async () => {
    const listing = deferred<Label[]>();
    vi.mocked(mailClient.listLabels).mockReturnValueOnce(listing.promise);
    const { result, unmount } = renderCatalog();
    await waitFor(() => expect(mailClient.listLabels).toHaveBeenCalledTimes(1));
    unmount();
    await act(async () => listing.resolve([inbox]));
    expect(result.current.labelsByAccount).toEqual({});
    expect(unlisten).toHaveBeenCalledTimes(1);
  });
});
