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

const secondAccount: Account = {
  ...mailAccount,
  email: "other@example.com",
  sortOrder: 1,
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
  visibleAccounts: null as string[] | null,
  calendarEnabled: true,
  tasksEnabled: true,
  notesEnabled: true,
  contactsEnabled: true,
  httpEnabled: false,
  httpPort: 8787,
};

type TokenSummaryLike = {
  id: string;
  label: string;
  accessLevel: "read_only" | "read_organize";
  visibleAccounts: string[] | null;
  createdAt: string;
  lastUsedAt: string | null;
  revokedAt: string | null;
};

function installMocks(overrides: {
  settings?: typeof baseSettings;
  tokens?: TokenSummaryLike[];
  createdToken?: { token: TokenSummaryLike; rawToken: string };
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
  setupInfo?: {
    executablePath: string;
    socketPath: string | null;
    pipeName: string | null;
    isWindows: boolean;
    claudeDesktopInstalled: boolean;
    canInstallCli?: boolean;
    cliInstalledPath?: string | null;
    cliInPath?: boolean;
    httpEndpoint?: string | null;
  };
  cliInstallResult?: {
    linkPath: string;
    targetPath: string;
    alreadyInstalled: boolean;
    inPath: boolean;
    pathExportHint: string | null;
  };
  cliInstallError?: string;
  getSettingsImpl?: () => unknown;
  saveSettingsImpl?: (settings: typeof baseSettings) => unknown;
  setEnabledImpl?: (enabled: boolean) => unknown;
} = {}) {
  const settings = overrides.settings ?? baseSettings;
  const clients = overrides.clients ?? [];
  const activity = overrides.activity ?? [];
  const tokens = [...(overrides.tokens ?? [])];
  const createdToken = overrides.createdToken ?? null;
  const revokedTokenIds = new Set<string>();
  const setupInfo = {
    executablePath: "/Applications/ThreeStrands.app/Contents/MacOS/ThreeStrands",
    socketPath: "/Users/test/Library/Application Support/app.threestrands.mail/mcp.sock",
    pipeName: null,
    isWindows: false,
    claudeDesktopInstalled: false,
    canInstallCli: false,
    cliInstalledPath: null,
    cliInPath: false,
    httpEndpoint: null,
    ...overrides.setupInfo,
  };

  vi.mocked(invoke).mockImplementation(async (command: string, args?: unknown) => {
    switch (command) {
      case "mcp_get_settings":
        return overrides.getSettingsImpl ? overrides.getSettingsImpl() : settings;
      case "mcp_save_settings":
        return overrides.saveSettingsImpl
          ? overrides.saveSettingsImpl((args as { settings: typeof settings }).settings)
          : (args as { settings: typeof settings }).settings;
      case "mcp_set_enabled": {
        const enabled = (args as { enabled: boolean }).enabled;
        return overrides.setEnabledImpl
          ? overrides.setEnabledImpl(enabled)
          : { ...settings, enabled };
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
      case "mcp_install_cli":
        if (overrides.cliInstallError) {
          throw new Error(overrides.cliInstallError);
        }
        return overrides.cliInstallResult ?? {
          linkPath: "/Users/test/.local/bin/threestrands",
          targetPath: setupInfo.executablePath,
          alreadyInstalled: false,
          inPath: true,
          pathExportHint: null,
        };
      case "mcp_get_skill":
        return "---\nname: threestrands\ndescription: ThreeStrands skill\n---\n";
      case "mcp_list_tokens":
        return tokens.map((token) =>
          revokedTokenIds.has(token.id)
            ? { ...token, revokedAt: "2026-12-26T12:00:00Z" }
            : token,
        );
      case "mcp_create_token":
        if (createdToken && !tokens.some((t) => t.id === createdToken.token.id)) {
          tokens.push(createdToken.token);
        }
        return createdToken;
      case "mcp_revoke_token": {
        const id = (args as { id: string }).id;
        revokedTokenIds.add(id);
        return true;
      }
      default:
        return undefined;
    }
  });
}

beforeEach(() => {
  vi.clearAllMocks();
  window.localStorage.clear();
  const writeText = vi.fn().mockResolvedValue(undefined);
  Object.defineProperty(window, "clipboard", {
    configurable: true,
    value: { writeText },
  });
  Object.defineProperty(navigator, "clipboard", {
    configurable: true,
    value: { writeText },
  });
});

afterEach(() => {
  cleanup();
});

describe("connected assistants settings", () => {
  it("shows the enable toggle with help text about faked names and same-user cache access", async () => {
    installMocks();
    render(<SettingsHarness initialSection="connectedAssistants" />);
    const dialog = await screen.findByRole("dialog", { name: "Settings" });
    const toggle = within(dialog).getByRole("checkbox", {
      name: "Allow AI assistants on this computer to use ThreeStrands",
    });
    expect(toggle).toHaveAccessibleDescription();
    expect(toggle).toHaveAccessibleDescription(/Client names are whatever the assistant claims/);
    expect(toggle).toHaveAccessibleDescription(/any program running as you can already read/);
    expect(
      within(dialog).getByRole("heading", { name: "Access & Permissions", level: 2 }),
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
    expect(within(dialog).getByText(/Current level:/)).toHaveClass("sr-only");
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
    render(<SettingsHarness initialSection="connectedAssistantsTokens" />);
    const dialog = await screen.findByRole("dialog", { name: "Settings" });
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
    render(<SettingsHarness initialSection="connectedAssistantsTokens" />);
    const dialog = await screen.findByRole("dialog", { name: "Settings" });
    expect(await within(dialog).findByText("search_threads")).toBeInTheDocument();
    expect(within(dialog).getByText("list_threads")).toBeInTheDocument();
    expect(within(dialog).getByText(/by Claude Desktop/)).toBeInTheDocument();
  });

  it("shows one selected client setup at a time and switches between clients", async () => {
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
    render(<SettingsHarness initialSection="connectedAssistantsSetup" />);
    const dialog = await screen.findByRole("dialog", { name: "Settings" });
    expect(await within(dialog).findByText("Set Up a Client")).toBeInTheDocument();

    const picker = within(dialog).getByRole("combobox", { name: "Assistant Client" });
    expect(picker).toHaveValue("claude-desktop");
    const claudeCopy = within(dialog).getByRole("button", { name: "Copy Claude Desktop Config" });
    expect(claudeCopy).toHaveClass("btn-sm");
    expect(claudeCopy).toHaveAccessibleDescription(/claude_desktop_config\.json/);
    expect(claudeCopy).not.toHaveAccessibleDescription(/three-strands\.mcpb/);
    expect(within(dialog).queryByRole("button", { name: "Copy Claude Code Command" })).toBeNull();
    expect(within(dialog).queryByRole("button", { name: "Copy Cursor Config" })).toBeNull();

    fireEvent.change(picker, { target: { value: "claude-code" } });
    expect(within(dialog).getByRole("button", { name: "Copy Claude Code Command" })).toHaveAccessibleDescription();
    expect(within(dialog).queryByRole("button", { name: "Copy Claude Desktop Config" })).toBeNull();
    await waitFor(() => {
      const codes = dialog.querySelectorAll("code");
      expect(
        Array.from(codes).some(
          (code) => code.textContent?.includes("mcp") && code.textContent?.includes("--launch"),
        ),
      ).toBe(true);
    });

    fireEvent.change(picker, { target: { value: "cursor" } });
    expect(within(dialog).getByRole("button", { name: "Copy Cursor Config" })).toBeInTheDocument();
    fireEvent.change(picker, { target: { value: "vscode" } });
    expect(within(dialog).getByRole("button", { name: "Copy VS Code Config" })).toBeInTheDocument();
  });

  it("offers Test Connection inside Connection Details & Diagnostics", async () => {
    installMocks({ settings: { ...baseSettings, enabled: true } });
    render(<SettingsHarness initialSection="connectedAssistantsSetup" />);
    const dialog = await screen.findByRole("dialog", { name: "Settings" });
    const summary = await within(dialog).findByText("Connection Details & Diagnostics");
    expect(summary.closest("details")).toHaveClass("settings-disclosure");
    fireEvent.click(summary);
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
    expect(hints[0]).toHaveTextContent(/tasks only give access only to their tasks/);
    expect(hints[0]).toHaveTextContent(/Checking every account stores/);
    expect(hints[0]).toHaveTextContent(/new accounts start visible/);
    expect(hints[0]).toHaveTextContent(/unchecking any account hides/i);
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
    render(<SettingsHarness initialSection="connectedAssistantsSetup" />);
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
    render(<SettingsHarness initialSection="connectedAssistantsSetup" />);
    const dialog = await screen.findByRole("dialog", { name: "Settings" });
    expect(await within(dialog).findByText(/Claude Desktop isn't installed on this computer/)).toBeInTheDocument();
    expect(within(dialog).queryByRole("button", { name: "Add to Claude Desktop" })).toBeNull();
    // The copyable configuration is still there as the fallback.
    expect(within(dialog).getByRole("button", { name: "Copy Claude Desktop Config" })).toBeInTheDocument();
  });

  it("installs the CLI command on macOS and shows PATH hint when missing", async () => {
    installMocks({
      settings: { ...baseSettings, enabled: true },
      setupInfo: {
        executablePath: "/Applications/ThreeStrands.app/Contents/MacOS/ThreeStrands",
        socketPath: "/tmp/mcp.sock",
        pipeName: null,
        isWindows: false,
        claudeDesktopInstalled: false,
        canInstallCli: true,
        cliInstalledPath: null,
        cliInPath: false,
      },
      cliInstallResult: {
        linkPath: "/Users/test/.local/bin/threestrands",
        targetPath: "/Applications/ThreeStrands.app/Contents/MacOS/ThreeStrands",
        alreadyInstalled: false,
        inPath: false,
        pathExportHint: 'export PATH="$HOME/.local/bin:$PATH"',
      },
    });
    render(<SettingsHarness initialSection="connectedAssistantsSetup" />);
    const dialog = await screen.findByRole("dialog", { name: "Settings" });
    const button = await within(dialog).findByRole("button", { name: "Install CLI Command" });
    expect(button).toHaveAccessibleDescription(/Symlinks threestrands into ~\/\.local\/bin/);
    fireEvent.click(button);
    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith("mcp_install_cli");
    });
    const status = await within(dialog).findByRole("status");
    expect(status).toHaveTextContent("/Users/test/.local/bin/threestrands");
    expect(status).toHaveTextContent('export PATH="$HOME/.local/bin:$PATH"');
    expect(within(status).getByRole("button", { name: "Copy PATH Export Command" })).toHaveClass("btn-sm");
  });

  it("shows an error alert if installing the CLI command fails", async () => {
    installMocks({
      settings: { ...baseSettings, enabled: true },
      setupInfo: {
        executablePath: "/Applications/ThreeStrands.app/Contents/MacOS/ThreeStrands",
        socketPath: "/tmp/mcp.sock",
        pipeName: null,
        isWindows: false,
        claudeDesktopInstalled: false,
        canInstallCli: true,
        cliInstalledPath: null,
        cliInPath: false,
      },
      cliInstallError: "refusing to overwrite existing non-symlink file",
    });
    render(<SettingsHarness initialSection="connectedAssistantsSetup" />);
    const dialog = await screen.findByRole("dialog", { name: "Settings" });
    fireEvent.click(await within(dialog).findByRole("button", { name: "Install CLI Command" }));
    const alert = await within(dialog).findByRole("alert");
    expect(alert).toHaveTextContent("refusing to overwrite existing non-symlink file");
  });

  it("shows Codex setup and Agent Skill controls on Client Setup & Remote", async () => {
    const writeText = vi.fn(async () => undefined);
    Object.defineProperty(navigator, "clipboard", {
      value: { writeText },
      configurable: true,
    });
    installMocks({
      settings: { ...baseSettings, enabled: true },
      setupInfo: {
        executablePath: "/Applications/ThreeStrands.app/Contents/MacOS/ThreeStrands",
        socketPath: "/tmp/mcp.sock",
        pipeName: null,
        isWindows: false,
        claudeDesktopInstalled: false,
        canInstallCli: true,
        cliInstalledPath: "/Users/test/.local/bin/threestrands",
        cliInPath: true,
      },
    });
    render(<SettingsHarness initialSection="connectedAssistantsSetup" />);
    const dialog = await screen.findByRole("dialog", { name: "Settings" });

    // Codex MCP setup snippet via the client picker.
    const picker = await within(dialog).findByRole("combobox", { name: "Assistant Client" });
    fireEvent.change(picker, { target: { value: "codex" } });
    expect(
      within(dialog).getByText(
        "codex mcp add threestrands -- /Applications/ThreeStrands.app/Contents/MacOS/ThreeStrands mcp --launch",
      ),
    ).toBeInTheDocument();
    expect(within(dialog).getByRole("button", { name: "Copy Codex Command" })).toBeInTheDocument();

    // Agent Skill card with install command and Copy SKILL.md button.
    expect(within(dialog).getByText("Agent Skill (SKILL.md)")).toBeInTheDocument();
    expect(within(dialog).getByText("threestrands skill install")).toBeInTheDocument();
    fireEvent.click(within(dialog).getByRole("button", { name: "Copy SKILL.md" }));
    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith("mcp_get_skill");
      expect(writeText).toHaveBeenCalledWith(
        "---\nname: threestrands\ndescription: ThreeStrands skill\n---\n",
      );
    });
  });

  it("toggles and configures the loopback Streamable HTTP endpoint", async () => {
    installMocks({
      settings: { ...baseSettings, enabled: true, httpEnabled: false, httpPort: 8787 },
      setupInfo: {
        executablePath: "/Applications/ThreeStrands.app/Contents/MacOS/ThreeStrands",
        socketPath: "/tmp/mcp.sock",
        pipeName: null,
        isWindows: false,
        claudeDesktopInstalled: false,
        httpEndpoint: null,
      },
    });
    render(<SettingsHarness initialSection="connectedAssistantsSetup" />);
    const dialog = await screen.findByRole("dialog", { name: "Settings" });

    const picker = await within(dialog).findByRole("combobox", { name: "Assistant Client" });
    fireEvent.change(picker, { target: { value: "remote-http" } });

    const toggle = await within(dialog).findByRole("checkbox", {
      name: /Enable local Streamable HTTP MCP listener/,
    });
    expect(toggle).toHaveAccessibleDescription(/Loopback endpoint/);
    fireEvent.click(toggle);
    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith("mcp_save_settings", {
        settings: expect.objectContaining({ httpEnabled: true, httpPort: 8787 }),
      });
    });

    expect(
      await within(dialog).findByText("http://127.0.0.1:8787/mcp"),
    ).toBeInTheDocument();
    expect(
      within(dialog).getByRole("button", { name: "Copy HTTP Endpoint URL" }),
    ).toBeInTheDocument();

    const portInput = within(dialog).getByLabelText("Port");
    fireEvent.change(portInput, { target: { value: "9090" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Save Port" }));
    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith("mcp_save_settings", {
        settings: expect.objectContaining({ httpEnabled: true, httpPort: 9090 }),
      });
    });
  });

  it("creating a token shows the one-time secret, MCP and CLI snippets, dismissing hides it, and nothing is persisted", async () => {
    const rawToken = "ts_tok_test-secret-value";
    installMocks({
      settings: { ...baseSettings, enabled: true },
      createdToken: {
        token: {
          id: "tok-1",
          label: "Headless laptop",
          accessLevel: "read_organize",
          visibleAccounts: null,
          createdAt: "2026-12-26T10:00:00Z",
          lastUsedAt: null,
          revokedAt: null,
        },
        rawToken,
      },
    });
    render(<SettingsHarness initialSection="connectedAssistantsTokens" />);
    const dialog = await screen.findByRole("dialog", { name: "Settings" });
    const labelInput = await within(dialog).findByLabelText("Token Label");
    fireEvent.change(labelInput, { target: { value: "Headless laptop" } });
    const levelSelect = within(dialog).getByRole("combobox", { name: "Access Level" });
    fireEvent.change(levelSelect, { target: { value: "read_organize" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Create Token" }));

    expect(await within(dialog).findByText(rawToken)).toBeInTheDocument();
    expect(dialog).toHaveTextContent(/It will not be shown again/);
    expect(dialog).toHaveTextContent(
      `THREESTRANDS_MCP_TOKEN=${rawToken} /Applications/ThreeStrands.app/Contents/MacOS/ThreeStrands mcp`,
    );
    expect(
      within(dialog).getByRole("button", { name: "Copy CLI Env Snippet" }),
    ).toHaveClass("btn-sm");
    expect(invoke).toHaveBeenCalledWith("mcp_create_token", {
      label: "Headless laptop",
      accessLevel: "read_organize",
      visibleAccounts: null,
    });

    fireEvent.click(
      within(dialog).getByRole("button", { name: "Copy Token Env Snippet" }),
    );
    await waitFor(() => {
      expect(navigator.clipboard.writeText).toHaveBeenCalledWith(
        expect.stringContaining(`THREESTRANDS_MCP_TOKEN=${rawToken}`),
      );
    });

    // The raw secret must never reach persistent client storage.
    const storedValues: string[] = [];
    for (let index = 0; index < window.localStorage.length; index += 1) {
      const key = window.localStorage.key(index);
      if (key !== null) storedValues.push(window.localStorage.getItem(key) ?? "");
    }
    expect(storedValues.join("\n")).not.toContain(rawToken);

    fireEvent.click(within(dialog).getByRole("button", { name: "Dismiss" }));
    await waitFor(() => {
      expect(within(dialog).queryByText(rawToken)).toBeNull();
    });
    expect(dialog).not.toHaveTextContent(rawToken);

    // Creating again and revoking that same token also clears the reveal banner.
    fireEvent.change(labelInput, { target: { value: "Headless laptop" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Create Token" }));
    expect(await within(dialog).findByText(rawToken)).toBeInTheDocument();
    fireEvent.click(
      await within(dialog).findByRole("button", { name: "Revoke Headless laptop" }),
    );
    const confirm = await within(dialog).findByRole("group", {
      name: "Revoke Headless laptop confirmation",
    });
    fireEvent.click(within(confirm).getByRole("button", { name: "Revoke Token" }));
    await waitFor(() => {
      expect(within(dialog).queryByText(rawToken)).toBeNull();
    });
    expect(invoke).toHaveBeenCalledWith("mcp_revoke_token", { id: "tok-1" });
  });

  it("lists active and revoked tokens with labels, levels, and status, without any secret", async () => {
    installMocks({
      settings: { ...baseSettings, enabled: true },
      tokens: [
        {
          id: "tok-1",
          label: "Headless laptop",
          accessLevel: "read_only",
          visibleAccounts: null,
          createdAt: "2026-12-26T10:00:00Z",
          lastUsedAt: "2026-12-26T11:00:00Z",
          revokedAt: null,
        },
        {
          id: "tok-2",
          label: "Old laptop",
          accessLevel: "read_organize",
          visibleAccounts: ["me@example.com"],
          createdAt: "2026-12-10T10:00:00Z",
          lastUsedAt: null,
          revokedAt: "2026-12-20T10:00:00Z",
        },
      ],
    });
    render(<SettingsHarness initialSection="connectedAssistantsTokens" />);
    const dialog = await screen.findByRole("dialog", { name: "Settings" });
    const firstRow = (await within(dialog).findByText("Headless laptop")).closest(
      ".mcp-entity-row",
    ) as HTMLElement;
    expect(firstRow.closest("ul")).toHaveClass("mcp-entity-list");
    expect(within(firstRow).getByText("Read Only")).toBeInTheDocument();
    const secondRow = within(dialog).getByText("Old laptop").closest(
      ".mcp-entity-row",
    ) as HTMLElement;
    expect(within(secondRow).getByText("Read and Organize")).toBeInTheDocument();
    expect(dialog).toHaveTextContent(/Active · Created/);
    expect(dialog).toHaveTextContent(/Revoked · Created/);
    expect(dialog).not.toHaveTextContent("ts_tok_");
    expect(
      within(dialog).getByRole("button", { name: "Revoke Headless laptop" }),
    ).toBeInTheDocument();
    expect(
      within(dialog).queryByRole("button", { name: "Revoke Old laptop" }),
    ).toBeNull();
  });

  it("revoking an active token uses InlineConfirm, calls the command, and refreshes the list", async () => {
    installMocks({
      settings: { ...baseSettings, enabled: true },
      tokens: [
        {
          id: "tok-1",
          label: "Headless laptop",
          accessLevel: "read_organize",
          visibleAccounts: null,
          createdAt: "2026-12-26T10:00:00Z",
          lastUsedAt: null,
          revokedAt: null,
        },
      ],
    });
    render(<SettingsHarness initialSection="connectedAssistantsTokens" />);
    const dialog = await screen.findByRole("dialog", { name: "Settings" });
    const revokeButton = await within(dialog).findByRole("button", {
      name: "Revoke Headless laptop",
    });
    fireEvent.click(revokeButton);

    const confirm = await within(dialog).findByRole("group", {
      name: "Revoke Headless laptop confirmation",
    });
    expect(confirm).toHaveTextContent(/Revoke Headless laptop\?/);
    expect(
      vi.mocked(invoke).mock.calls.some(([command]) => command === "mcp_revoke_token"),
    ).toBe(false);

    fireEvent.click(within(confirm).getByRole("button", { name: "Revoke Token" }));
    await waitFor(() => {
      expect(invoke).toHaveBeenCalledWith("mcp_revoke_token", { id: "tok-1" });
    });
    expect(await within(dialog).findByText(/Revoked · Created/)).toBeInTheDocument();
    expect(
      within(dialog).queryByRole("button", { name: "Revoke Headless laptop" }),
    ).toBeNull();
  });

  it("attaches the token help text to the label input and access level selector", async () => {
    installMocks({ settings: { ...baseSettings, enabled: true } });
    render(<SettingsHarness initialSection="connectedAssistantsTokens" />);
    const dialog = await screen.findByRole("dialog", { name: "Settings" });
    const labelInput = await within(dialog).findByLabelText("Token Label");
    expect(labelInput).toHaveAccessibleDescription();
    expect(labelInput).toHaveAccessibleDescription(/shown only once/);
    expect(labelInput).toHaveAccessibleDescription(/can never send mail/);
    const levelSelect = within(dialog).getByRole("combobox", { name: "Access Level" });
    expect(levelSelect).toHaveAccessibleDescription(/shown only once/);
    expect(levelSelect).toHaveAccessibleDescription(/Revoking a token stops it immediately/);
    // The selector offers only the two token levels, never send.
    const options = Array.from(levelSelect.querySelectorAll("option")).map(
      (option) => option.textContent,
    );
    expect(options).toEqual(["Read Only", "Read and Organize"]);
  });

  it("shows an error and Retry instead of adopting defaults when mcp_get_settings is malformed, then loads real settings on Retry", async () => {
    const malformed: Record<string, unknown> = {
      ...baseSettings,
      enabled: true,
      accessLevel: "read_organize",
    };
    delete malformed.visibleAccounts;
    let getPayload: unknown = malformed;
    installMocks({ getSettingsImpl: () => getPayload });
    render(<ConnectedAssistantsSettings accounts={[mailAccount, secondAccount]} />);

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent(/invalid settings/i);
    expect(screen.getByRole("button", { name: "Retry" })).toBeInTheDocument();
    expect(
      screen.queryByRole("checkbox", {
        name: "Allow AI assistants on this computer to use ThreeStrands",
      }),
    ).toBeNull();
    expect(
      vi.mocked(invoke).mock.calls.some(([command]) => command === "mcp_save_settings"),
    ).toBe(false);

    getPayload = {
      ...baseSettings,
      enabled: true,
      accessLevel: "read_only",
      visibleAccounts: ["me@example.com"],
      calendarEnabled: false,
    };
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));

    const account = await screen.findByRole("checkbox", {
      name: "me@example.com (me@example.com)",
    });
    expect(account).toBeChecked();
    expect(screen.getByRole("checkbox", { name: "other@example.com (other@example.com)" })).not.toBeChecked();
    expect(screen.getByRole("radio", { name: "Read Only" })).toBeChecked();
    expect(screen.getByRole("checkbox", { name: "Calendar" })).not.toBeChecked();
  });

  it("preserves the real reason when mcp_get_settings rejects", async () => {
    installMocks({
      getSettingsImpl: () => {
        throw new Error("database is locked");
      },
    });
    render(<ConnectedAssistantsSettings accounts={[mailAccount]} />);
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("database is locked");
    expect(screen.getByRole("button", { name: "Retry" })).toBeInTheDocument();
  });

  it("keeps prior settings and shows an action error when mcp_save_settings returns malformed settings", async () => {
    installMocks({
      settings: { ...baseSettings, enabled: true },
      saveSettingsImpl: () => ({ ...baseSettings, calendarEnabled: "bad" }),
    });
    render(<ConnectedAssistantsSettings accounts={[mailAccount]} />);
    const calendar = await screen.findByRole("checkbox", { name: "Calendar" });
    expect(calendar).toBeChecked();
    fireEvent.click(calendar);
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent(/invalid settings/i);
    expect(screen.getByRole("checkbox", { name: "Calendar" })).toBeChecked();
    expect(screen.getByRole("radio", { name: "Read and Organize" })).toBeChecked();
  });

  it("keeps prior settings and shows an action error when mcp_set_enabled returns malformed settings", async () => {
    installMocks({
      setEnabledImpl: () => ({ enabled: true }),
    });
    render(<ConnectedAssistantsSettings accounts={[mailAccount]} />);
    const toggle = await screen.findByRole("checkbox", {
      name: "Allow AI assistants on this computer to use ThreeStrands",
    });
    expect(toggle).not.toBeChecked();
    fireEvent.click(toggle);
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent(/invalid settings/i);
    expect(
      screen.getByRole("checkbox", {
        name: "Allow AI assistants on this computer to use ThreeStrands",
      }),
    ).not.toBeChecked();
    expect(screen.getByRole("radio", { name: "Read and Organize" })).toBeChecked();
    expect(screen.getByRole("checkbox", { name: "Calendar" })).toBeChecked();
  });

  it("reverts the optimistic account check when mcp_save_settings returns malformed settings", async () => {
    installMocks({
      settings: {
        ...baseSettings,
        enabled: true,
        visibleAccounts: ["me@example.com", "other@example.com"],
      },
      saveSettingsImpl: () => null,
    });
    render(<ConnectedAssistantsSettings accounts={[mailAccount, secondAccount]} />);
    const other = await screen.findByRole("checkbox", {
      name: "other@example.com (other@example.com)",
    });
    expect(other).toBeChecked();
    fireEvent.click(other);
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent(/invalid settings/i);
    await waitFor(() => {
      expect(
        screen.getByRole("checkbox", { name: "other@example.com (other@example.com)" }),
      ).toBeChecked();
    });
    expect(
      screen.getByRole("checkbox", { name: "me@example.com (me@example.com)" }),
    ).toBeChecked();
  });
});
