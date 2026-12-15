import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { SettingsHarness } from "./test/settingsHarness";
import { ConnectedAssistantsSettings } from "./ConnectedAssistantsSettings";
import type { Account, CalendarAccount } from "./domain";

const mailAccount: Account = {
  email: "me@example.com",
  displayName: null,
  color: "#112233",
  status: "connected",
  provider: "gmail",
  labelModel: "gmailLabels",
  sortOrder: 0,
  connectedAt: "2026-10-08T12:00:00Z",
  lastSyncedAt: null,
  onThisDevice: true,
};

const calendarAccount: CalendarAccount = {
  email: "cal@example.com",
  connectedAt: "2026-10-08T12:00:00Z",
  status: "connected",
};

function savedVisibleAccounts(): unknown {
  const call = vi
    .mocked(invoke)
    .mock.calls.find(([command]) => command === "mcp_save_settings");
  if (!call) return undefined;
  return (call[1] as { settings: { visibleAccounts: unknown } }).settings
    .visibleAccounts;
}

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
import { invoke } from "@tauri-apps/api/core";

const baseSettings = {
  enabled: false,
  accessLevel: "read_organize",
  visibleAccounts: null,
  calendarEnabled: true,
  tasksEnabled: true,
  notesEnabled: true,
  contactsEnabled: true,
};

function installMocks(overrides: {
  settings?: typeof baseSettings;
  clients?: Array<{ name: string; decision: "allowed" | "denied" | null; firstSeenAt: string; lastSeenAt: string }>;
  activity?: Array<{
    at: string;
    sessionId: string;
    clientName: string;
    toolName: string;
    accountId: string | null;
    threadId: string | null;
    draftId: string | null;
    taskId: string | null;
    outcome: string;
    resultCount: number | null;
  }>;
  setupInfo?: { executablePath: string; socketPath: string | null; pipeName: string | null; isWindows: boolean; claudeDesktopInstalled: boolean };
} = {}) {
  const settings = overrides.settings ?? baseSettings;
  const clients = overrides.clients ?? [];
  const activity = overrides.activity ?? [];
  const setupInfo = overrides.setupInfo ?? {
    executablePath: "/Applications/ThreeStrands.app/Contents/MacOS/ThreeStrands",
    socketPath: "/Users/test/Library/Application Support/app.threestrands.mail/mcp.sock",
    pipeName: null,
    isWindows: false,
    claudeDesktopInstalled: false,
  };

  vi.mocked(invoke).mockImplementation(async (command: string, args?: unknown) => {
    switch (command) {
      case "mcp_get_settings":
        return settings;
      case "mcp_save_settings":
        return (args as { settings: typeof settings }).settings;
      case "mcp_set_enabled": {
        const enabled = (args as { enabled: boolean }).enabled;
        return { ...settings, enabled };
      }
      case "mcp_list_clients":
        return clients;
      case "mcp_list_activity":
        return activity;
      case "mcp_setup_info":
        return setupInfo;
      case "mcp_test_connection":
        return {
          enabled: settings.enabled,
          activeSessions: settings.enabled ? 1 : 0,
          lastSeenClient: clients[0] ?? null,
        };
      case "mcp_disconnect_client":
        return 1;
      case "mcp_forget_client":
        return undefined;
      case "mcp_add_to_claude_desktop":
        return { installed: setupInfo.claudeDesktopInstalled, opened: setupInfo.claudeDesktopInstalled };
      default:
        return undefined;
    }
  });
}

beforeEach(() => {
  vi.clearAllMocks();
  Object.defineProperty(window, "clipboard", {
    configurable: true,
    value: { writeText: vi.fn().mockResolvedValue(undefined) },
  });
});

afterEach(() => {
  cleanup();
});

describe("connected assistants settings", () => {
  it("shows the enable toggle with help text about faked names and same-user cache access", async () => {
    installMocks();
    render(<SettingsHarness initialSection="connectedAssistants" />);
    // Find the dialog
    const dialog = await screen.findByRole("dialog", { name: "Settings" });
    const toggle = within(dialog).getByRole("checkbox", {
      name: "Allow AI assistants on this computer to use ThreeStrands",
    });
    expect(toggle).toHaveAccessibleDescription();
    expect(toggle).toHaveAccessibleDescription(/Client names are whatever the assistant claims/);
    expect(toggle).toHaveAccessibleDescription(/any program running as you can already read/);
    // The heading for the section
    expect(
      within(dialog).getByRole("heading", { name: "Connected Assistants", level: 2 }),
    ).toBeInTheDocument();
  });

  it("labels the access level group and describes each option separately", async () => {
    installMocks({ settings: { ...baseSettings, enabled: true } });
    render(<SettingsHarness initialSection="connectedAssistants" />);
    const dialog = await screen.findByRole("dialog", { name: "Settings" });
    const group = within(dialog).getByRole("radiogroup", { name: "Access Level" });
    expect(group).toHaveAccessibleDescription(/Choose what assistants may do/);
    expect(within(group).getByRole("radio", { name: "Read Only" })).toHaveAccessibleDescription();
    expect(within(group).getByRole("radio", { name: "Read and Organize" })).toHaveAccessibleDescription();
    expect(within(group).getByRole("radio", { name: "Read, Organize, and Send with Approval" }))
      .toHaveAccessibleDescription(/always opens the approval sheet in ThreeStrands/);
  });

  it("shows connected clients with decision and Disconnect and Forget buttons", async () => {
    installMocks({
      settings: { ...baseSettings, enabled: true },
      clients: [
        {
          name: "Claude Desktop",
          decision: "allowed",
          firstSeenAt: "2026-12-04T10:00:00Z",
          lastSeenAt: "2026-12-04T11:00:00Z",
        },
        {
          name: "Cursor",
          decision: "denied",
          firstSeenAt: "2026-12-03T10:00:00Z",
          lastSeenAt: "2026-12-03T11:00:00Z",
        },
      ],
    });
    render(<SettingsHarness initialSection="connectedAssistants" />);
    const dialog = await screen.findByRole("dialog", { name: "Settings" });
    // Two elements with Claude Desktop: one for the client list, one for the setup snippet.
    const claudeMatches = await within(dialog).findAllByText("Claude Desktop");
    expect(claudeMatches.length).toBeGreaterThan(0);
    // A remembered "allowed" is shown as asking each connection: the
    // claimed name grants nothing, so the label must not promise it.
    expect(within(dialog).getByText("Asks each connection")).toBeInTheDocument();
    expect(within(dialog).queryByText("Allowed")).toBeNull();
    expect(within(dialog).getByText("Denied")).toBeInTheDocument();
    expect(dialog).toHaveTextContent(/approval applies only to that live connection/);
    expect(dialog).toHaveTextContent(/asked again on every new connection/);
    expect(
      within(dialog).getByRole("button", { name: "Disconnect Claude Desktop" }),
    ).toHaveAccessibleDescription(/next connection asks for approval again/);
    expect(
      within(dialog).getByRole("button", { name: "Forget Claude Desktop" }),
    ).toHaveAccessibleDescription();
    expect(
      within(dialog).getByRole("button", { name: "Disconnect Cursor" }),
    ).toBeInTheDocument();
    expect(
      within(dialog).getByRole("button", { name: "Forget Cursor" }),
    ).toBeInTheDocument();
  });

  it("lists recent activity newest first", async () => {
    installMocks({
      settings: { ...baseSettings, enabled: true },
      activity: [
        {
          at: "2026-12-04T11:00:00Z",
          sessionId: "session-2",
          clientName: "Claude Desktop",
          toolName: "search_threads",
          accountId: "me@example.com",
          threadId: "me@example.com:thread-1",
          draftId: null,
          taskId: null,
          outcome: "ok",
          resultCount: 3,
        },
        {
          at: "2026-12-04T10:00:00Z",
          sessionId: "session-1",
          clientName: "Cursor",
          toolName: "list_threads",
          accountId: null,
          threadId: null,
          draftId: null,
          taskId: null,
          outcome: "refused",
          resultCount: null,
        },
      ],
    });
    render(<SettingsHarness initialSection="connectedAssistants" />);
    const dialog = await screen.findByRole("dialog", { name: "Settings" });
    expect(await within(dialog).findByText("search_threads")).toBeInTheDocument();
    expect(within(dialog).getByText("list_threads")).toBeInTheDocument();
    expect(within(dialog).getByText(/by Claude Desktop/)).toBeInTheDocument();
  });

  it("shows copyable setup for all four clients with the installed path and --launch", async () => {
    installMocks({
      settings: { ...baseSettings, enabled: true },
      setupInfo: {
        executablePath: "/Applications/ThreeStrands.app/Contents/MacOS/ThreeStrands",
        socketPath: "/tmp/mcp.sock",
        pipeName: null,
        isWindows: false,
        claudeDesktopInstalled: false,
      },
    });
    render(<SettingsHarness initialSection="connectedAssistants" />);
    const dialog = await screen.findByRole("dialog", { name: "Settings" });
    expect(await within(dialog).findByText("Set Up a Client")).toBeInTheDocument();
    // Search for snippet headings via their visible titles (each appears once in this empty-clients state)
    expect(within(dialog).getByText("Claude Desktop")).toBeInTheDocument();
    expect(within(dialog).getByText("Claude Code")).toBeInTheDocument();
    expect(within(dialog).getByText("Cursor")).toBeInTheDocument();
    expect(within(dialog).getByText("VS Code")).toBeInTheDocument();
    expect(
      within(dialog).getByRole("button", { name: "Copy Claude Code Command" }),
    ).toHaveAccessibleDescription();
    // The executable path appears in the header line and in code blocks
    const pathMatches = within(dialog).getAllByText(/\/Applications\/ThreeStrands\.app/);
    expect(pathMatches.length).toBeGreaterThan(0);
    // The setup text contains mcp --launch
    await waitFor(() => {
      const codes = dialog.querySelectorAll("code");
      let found = false;
      codes.forEach((code) => {
        if (code.textContent?.includes("mcp") && code.textContent?.includes("--launch")) {
          found = true;
        }
      });
      expect(found).toBe(true);
    });
  });

  it("offers Test Connection", async () => {
    installMocks({ settings: { ...baseSettings, enabled: true } });
    render(<SettingsHarness initialSection="connectedAssistants" />);
    const dialog = await screen.findByRole("dialog", { name: "Settings" });
    const button = await within(dialog).findByRole("button", { name: "Test Connection" });
    expect(button).toHaveAccessibleDescription(/Last session seen/);
    fireEvent.click(button);
    expect(invoke).toHaveBeenCalledWith("mcp_test_connection");
  });

  it("explains account visibility: checking all stores all-visible, unchecking stores the set", async () => {
    // The component uses visibleAccountsForSave: all checked -> null, any unchecked -> array.
    // We verify the help text describes this.
    installMocks({ settings: { ...baseSettings, enabled: true } });
    render(<SettingsHarness initialSection="connectedAssistants" />);
    const dialog = await screen.findByRole("dialog", { name: "Settings" });
    const hints = await within(dialog).findAllByText(/Which accounts assistants can see/);
    expect(hints.length).toBeGreaterThan(0);
    expect(hints[0]).toHaveTextContent(/tasks only gives access only to tasks/);
    expect(hints[0]).toHaveTextContent(/Checking every account stores/);
    expect(hints[0]).toHaveTextContent(/new accounts start visible/);
    expect(hints[0]).toHaveTextContent(/Unchecking any account hides/);
  });

  it("lists a connected calendar owner as tasks only, checked when all are visible", async () => {
    installMocks({ settings: { ...baseSettings, enabled: true } });
    render(
      <ConnectedAssistantsSettings
        accounts={[mailAccount]}
        calendarAccounts={[calendarAccount]}
      />,
    );
    const calendar = await screen.findByRole("checkbox", {
      name: "cal@example.com (tasks only)",
    });
    expect(calendar).toBeChecked();
    const mail = screen.getByRole("checkbox", { name: "me@example.com (me@example.com)" });
    expect(mail).toBeChecked();
  });

  it("keeps the calendar owner in the saved set when a mail account is unchecked", async () => {
    installMocks({ settings: { ...baseSettings, enabled: true } });
    render(
      <ConnectedAssistantsSettings
        accounts={[mailAccount]}
        calendarAccounts={[calendarAccount]}
      />,
    );
    const mail = await screen.findByRole("checkbox", {
      name: "me@example.com (me@example.com)",
    });
    fireEvent.click(mail);
    await waitFor(() => {
      expect(savedVisibleAccounts()).toEqual(["cal@example.com"]);
    });
  });

  it("saves only the mail account when the calendar owner is unchecked", async () => {
    installMocks({ settings: { ...baseSettings, enabled: true } });
    render(
      <ConnectedAssistantsSettings
        accounts={[mailAccount]}
        calendarAccounts={[calendarAccount]}
      />,
    );
    const calendar = await screen.findByRole("checkbox", {
      name: "cal@example.com (tasks only)",
    });
    fireEvent.click(calendar);
    await waitFor(() => {
      expect(savedVisibleAccounts()).toEqual(["me@example.com"]);
    });
  });

  it("does not list a calendar account that needs reconnecting", async () => {
    installMocks({ settings: { ...baseSettings, enabled: true } });
    render(
      <ConnectedAssistantsSettings
        accounts={[mailAccount]}
        calendarAccounts={[{ ...calendarAccount, status: "needs_reauth" }]}
      />,
    );
    await screen.findByRole("checkbox", { name: "me@example.com (me@example.com)" });
    expect(
      screen.queryByRole("checkbox", { name: "cal@example.com (tasks only)" }),
    ).toBeNull();
  });

  it("shows data toggles with help about Exclude from AI", async () => {
    installMocks({ settings: { ...baseSettings, enabled: true } });
    render(<SettingsHarness initialSection="connectedAssistants" />);
    const dialog = await screen.findByRole("dialog", { name: "Settings" });
    expect(
      within(dialog).getByRole("checkbox", { name: "Calendar" }),
    ).toHaveAccessibleDescription(/Notes marked Exclude from AI/);
    expect(within(dialog).getByRole("checkbox", { name: "Tasks" })).toBeInTheDocument();
    expect(within(dialog).getByRole("checkbox", { name: "Notes" })).toBeInTheDocument();
    expect(within(dialog).getByRole("checkbox", { name: "Contacts" })).toBeInTheDocument();
  });

  it("offers Add to Claude Desktop when installed and calls the command", async () => {
    installMocks({
      settings: { ...baseSettings, enabled: true },
      setupInfo: {
        executablePath: "/Applications/ThreeStrands.app/Contents/MacOS/ThreeStrands",
        socketPath: "/tmp/mcp.sock",
        pipeName: null,
        isWindows: false,
        claudeDesktopInstalled: true,
      },
    });
    render(<SettingsHarness initialSection="connectedAssistants" />);
    const dialog = await screen.findByRole("dialog", { name: "Settings" });
    const button = await within(dialog).findByRole("button", { name: "Add to Claude Desktop" });
    expect(button).toHaveAccessibleDescription(/Builds a three-strands\.mcpb bundle/);
    fireEvent.click(button);
    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith("mcp_add_to_claude_desktop");
    });
    expect(await within(dialog).findByText(/Opened in Claude Desktop/)).toBeInTheDocument();
  });

  it("falls back to the copyable configuration when Claude Desktop isn't installed", async () => {
    installMocks({
      settings: { ...baseSettings, enabled: true },
      setupInfo: {
        executablePath: "/Applications/ThreeStrands.app/Contents/MacOS/ThreeStrands",
        socketPath: "/tmp/mcp.sock",
        pipeName: null,
        isWindows: false,
        claudeDesktopInstalled: false,
      },
    });
    render(<SettingsHarness initialSection="connectedAssistants" />);
    const dialog = await screen.findByRole("dialog", { name: "Settings" });
    expect(await within(dialog).findByText(/Claude Desktop isn't installed on this computer/)).toBeInTheDocument();
    expect(within(dialog).queryByRole("button", { name: "Add to Claude Desktop" })).toBeNull();
    // The copyable configuration is still there as the fallback.
    expect(within(dialog).getByRole("button", { name: "Copy Claude Desktop Config" })).toBeInTheDocument();
  });
});
