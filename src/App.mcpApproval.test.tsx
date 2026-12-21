import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "./App";
import { APPROVAL_ARMING_DELAY_MS } from "./McpApprovalSheet";
import { installTauriInternals } from "./test/tauriInternals";
import { findOpenConversation } from "./test/appHarness";

// Isolated in its own file (like App.unreadCountEvent.test.tsx) because it
// puts the app in "real Tauri" mode via `__TAURI_INTERNALS__`, which would
// otherwise leak between tests sharing App.test.tsx's demo-mode module
// instance.
describe("MCP client approval sheet", () => {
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

  // The same fake Tauri event-plugin handshake the other Tauri-mode App
  // tests use, mapping approvals onto the pending/resolve commands.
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
      if (cmd === "mcp_list_pending_approvals") return Promise.resolve([]);
      if (cmd === "mcp_resolve_approval") return Promise.resolve(true);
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

    return { fire: (event: string, payload: unknown) => fire(event, payload) };
  }

  it("raises the approval sheet when a new client asks for approval", async () => {
    const bridge = setupEventBridge();
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    expect(
      screen.queryByRole("dialog", { name: "Claude Desktop wants to use ThreeStrands" }),
    ).not.toBeInTheDocument();

    await bridge.fire("mcp-approval-requested", {
      id: "approval-1",
      kind: "new_client",
      clientName: "Claude Desktop",
      clientVersion: "1.0",
      sessionId: "session-1",
      toolName: "list_accounts",
      title: "Claude Desktop wants to use ThreeStrands",
      description: "Access level: read_organize. Visible accounts: you@example.com.",
      createdAt: "2026-12-04T12:00:00Z",
      metadata: { accessLevel: "read_organize", visibleAccounts: ["you@example.com"] },
    });

    const dialog = await screen.findByRole("dialog", { name: "Claude Desktop wants to use ThreeStrands" });
    expect(within(dialog).getByRole("button", { name: "Allow" })).toBeInTheDocument();
    expect(within(dialog).getByRole("button", { name: "Don't Allow" })).toBeInTheDocument();

    // Allow arms after APPROVAL_ARMING_DELAY_MS; the sheet's own test covers the delay.
    const allow = within(dialog).getByRole("button", { name: "Allow" });
    await waitFor(() => expect(allow).toBeEnabled(), { timeout: APPROVAL_ARMING_DELAY_MS * 3 });
    fireEvent.click(allow);
    // Tauri's invoke forwards a trailing undefined options argument.
    await waitFor(() =>
      expect(invoke).toHaveBeenCalledWith(
        "mcp_resolve_approval",
        expect.objectContaining({ id: "approval-1", decision: "approved" }),
        undefined,
      ),
    );
    await waitFor(() =>
      expect(
        screen.queryByRole("dialog", { name: "Claude Desktop wants to use ThreeStrands" }),
      ).not.toBeInTheDocument(),
    );
  });

  it("raises the approval sheet when a send is requested", async () => {
    const bridge = setupEventBridge();
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");

    await bridge.fire("mcp-approval-requested", {
      id: "approval-send",
      kind: "send",
      clientName: "Claude Desktop",
      clientVersion: "1.0",
      sessionId: "session-1",
      toolName: "send_draft",
      title: "Send approval",
      description: "From you@example.com to ops@example.com.",
      createdAt: "2026-12-04T12:00:00Z",
      metadata: {
        draftId: "draft-1",
        revision: 1,
        from: "you@example.com",
        to: "ops@example.com",
        cc: "",
        bcc: "",
        subject: "Launch",
        bodyText: "See you there.",
        bodyTruncated: false,
        attachmentNames: [],
        scheduleSummary: null,
        archiveOnSend: false,
        newRecipients: ["ops@example.com"],
        threadId: null,
        schedule: null,
      },
    });

    const dialog = await screen.findByRole("dialog", { name: "Send approval" });
    expect(within(dialog).getByRole("button", { name: "Send" })).toBeInTheDocument();
    expect(within(dialog).getByRole("button", { name: "Don't Send" })).toBeInTheDocument();
    expect(within(dialog).getByRole("button", { name: "Edit in Composer" })).toBeInTheDocument();
    expect(dialog).toHaveTextContent("Send approval");
  });
});
