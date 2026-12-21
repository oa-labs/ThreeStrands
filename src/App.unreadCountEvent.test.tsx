import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "./App";
import { mailClient } from "./data/client";
import { DEMO_ACCOUNT_ID } from "./data/demoClient";
import { installTauriInternals } from "./test/tauriInternals";
import { findOpenConversation } from "./test/appHarness";

// Isolated in its own file (like App.settingsImport.test.tsx) because it puts
// the app in "real Tauri" mode via `__TAURI_INTERNALS__`, which would
// otherwise leak between tests sharing App.test.tsx's demo-mode module
// instance.
describe("background unread count updates", () => {
  const transformCallback = vi.fn();
  const invoke = vi.fn();

  beforeEach(() => {
    localStorage.clear();
    installTauriInternals({ transformCallback, unregisterCallback: vi.fn(), invoke });
    Object.defineProperty(window, "__TAURI_EVENT_PLUGIN_INTERNALS__", {
      configurable: true,
      value: { unregisterListener: vi.fn() },
    });
  });

  afterEach(() => {
    cleanup();
    vi.clearAllMocks();
  });

  // Wires up the same fake Tauri event-plugin handshake each test uses to
  // fire "unread-counts-changed" by hand, and returns a helper to do so.
  function setupEventBridge() {
    const handlersById = new Map<number, (event: unknown) => void>();
    const listenIdsByEvent = new Map<string, number[]>();
    let nextId = 1;

    transformCallback.mockImplementation((callback: (event: unknown) => void) => {
      const id = nextId++;
      handlersById.set(id, callback);
      return id;
    });
    invoke.mockImplementation((cmd: string, args?: Record<string, unknown>) => {
      if (cmd === "plugin:event|listen") {
        const handlerId = args?.handler as number;
        const event = args?.event as string;
        listenIdsByEvent.set(event, [...(listenIdsByEvent.get(event) ?? []), handlerId]);
        return Promise.resolve(handlerId);
      }
      // Queued mail links are a list; any other command may answer with a bare value.
      if (cmd === "take_pending_mail_links") return Promise.resolve([]);
      return Promise.resolve(1);
    });

    async function fire(event: string, payload: unknown) {
      await waitFor(() => expect(listenIdsByEvent.has(event)).toBe(true));
      await act(async () => {
        for (const id of listenIdsByEvent.get(event) ?? []) {
          handlersById.get(id)?.({ event, id, payload });
        }
      });
    }

    return {
      fire,
      fireUnreadCountsChanged: (payload: string) => fire("unread-counts-changed", payload),
    };
  }

  it("refreshes the account rail total and the visible thread list after background mail changes", async () => {
    localStorage.setItem("threestrands.settings.showTotalInboxCount", "true");
    // Default activeAccountId (no stored preference) is the merged "All
    // accounts" view, which shows every account's mail, so any account's
    // sync should refresh what's on screen.
    const bridge = setupEventBridge();
    const listAccountInboxCounts = vi.spyOn(mailClient, "listAccountInboxCounts")
      .mockResolvedValue({ [DEMO_ACCOUNT_ID]: { total: 8, unread: 0 } });
    const mailboxUnreadCounts = vi.spyOn(mailClient, "mailboxUnreadCounts");
    const listThreadsPage = vi.spyOn(mailClient, "listThreadsPage");
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    await screen.findByRole("radio", { name: `${DEMO_ACCOUNT_ID}, 8 Inbox conversations, 0 unread` });
    listAccountInboxCounts.mockClear();
    listAccountInboxCounts.mockResolvedValue({ [DEMO_ACCOUNT_ID]: { total: 9, unread: 1 } });
    mailboxUnreadCounts.mockClear();
    listThreadsPage.mockClear();

    await bridge.fireUnreadCountsChanged(DEMO_ACCOUNT_ID);

    // The sidebar's per-account badges refresh along with the Inbox badge,
    // after the burst of account polls has collapsed into one refresh.
    await waitFor(() => {
      expect(listAccountInboxCounts).toHaveBeenCalled();
      expect(mailboxUnreadCounts).toHaveBeenCalled();
      expect(listThreadsPage).toHaveBeenCalled();
    });
    expect(await screen.findByRole("radio", { name: `${DEMO_ACCOUNT_ID}, 9 Inbox conversations, 1 unread` })).toBeInTheDocument();
    listAccountInboxCounts.mockRestore();
  });

  it("spins Refresh while any account checks for mail and picks up the finished sync's status", async () => {
    const bridge = setupEventBridge();
    const syncStatus = vi.spyOn(mailClient, "syncStatus");
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    const refresh = screen.getByRole("button", { name: "Refresh Mail" });
    expect(refresh).toHaveAttribute("aria-busy", "false");

    await bridge.fire("mail-sync-activity", { accountId: DEMO_ACCOUNT_ID, active: true });
    await bridge.fire("mail-sync-activity", { accountId: "other@example.com", active: true });
    expect(refresh).toHaveAttribute("aria-busy", "true");
    expect(refresh.querySelector("svg")).toHaveClass("spin");

    syncStatus.mockClear();
    await bridge.fire("mail-sync-activity", { accountId: DEMO_ACCOUNT_ID, active: false });
    // Another account is still checking. The spinner updates immediately;
    // the status fetch waits so a burst of finishes is one request.
    expect(refresh).toHaveAttribute("aria-busy", "true");
    expect(syncStatus).not.toHaveBeenCalled();

    await bridge.fire("mail-sync-activity", { accountId: "other@example.com", active: false });
    expect(refresh).toHaveAttribute("aria-busy", "false");
    expect(refresh.querySelector("svg")).not.toHaveClass("spin");
    await waitFor(() => expect(syncStatus).toHaveBeenCalledTimes(1));
  });

  it("shows newly discovered IMAP labels in an open conversation after sync finishes", async () => {
    const bridge = setupEventBridge();
    const originalLabels = await mailClient.listLabels(DEMO_ACCOUNT_ID);
    const listLabels = vi.spyOn(mailClient, "listLabels").mockResolvedValue(originalLabels);
    const originalGetThread = mailClient.getThread;
    vi.spyOn(mailClient, "getThread").mockImplementation(async (id) => {
      const detail = await originalGetThread(id);
      return { ...detail, thread: { ...detail.thread, labels: [...detail.thread.labels, "lf:Clients", "folder:Projects"] } };
    });

    try {
      render(<App />);
      await findOpenConversation("Welcome to ThreeStrands");
      // INBOX is omitted in the inbox view; the heading above is the sync point.
      expect(screen.queryByText("Inbox", { selector: "span.eyebrow" })).not.toBeInTheDocument();
      expect(screen.queryByText("Clients")).not.toBeInTheDocument();
      expect(screen.queryByText(/lf:|folder:/)).not.toBeInTheDocument();

      listLabels.mockResolvedValue([
        ...originalLabels,
        { id: "lf:Clients", name: "Clients", kind: "user" },
        { id: "folder:Projects", name: "Projects", kind: "folder" },
      ]);
      await bridge.fire("labels-changed", DEMO_ACCOUNT_ID);

      expect(await screen.findByText("Clients", { selector: ".user-label-badge" })).toBeInTheDocument();
      expect(await screen.findByText("Projects", { selector: "span.eyebrow" })).toBeInTheDocument();
      expect(screen.queryByText(/lf:|folder:/)).not.toBeInTheDocument();
    } finally {
      vi.restoreAllMocks();
    }
  });
});
