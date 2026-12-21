import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { FirstRunWelcome } from "./FirstRunWelcome";

afterEach(cleanup);

function renderWelcome(overrides: Partial<Parameters<typeof FirstRunWelcome>[0]> = {}) {
  const props: Parameters<typeof FirstRunWelcome>[0] = {
    authStatus: null,
    theme: "light",
    onToggleTheme: vi.fn(),
    onOpenSettings: vi.fn(),
    onAddAccount: vi.fn(async () => undefined),
    onAddCalendarAccount: vi.fn(async () => undefined),
    onImapConnected: vi.fn(async () => undefined),
    onImportSettings: vi.fn(),
    onJoinSync: vi.fn(),
    onExploreSample: vi.fn(),
    ...overrides,
  };
  return { ...render(<FirstRunWelcome {...props} />), props };
}

describe("FirstRunWelcome", () => {
  it("offers the four provider choices and secondary setup paths", () => {
    const { props } = renderWelcome();
    expect(screen.getByRole("heading", { name: "Welcome to ThreeStrands" })).toBeInTheDocument();
    expect(screen.getByText("Fast, private mail, notes, and calendar stored on this device — built for the keyboard.")).toBeInTheDocument();
    expect(screen.getByRole("region", { name: "Connect Your First Account" })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Connect Your First Account" })).toBeInTheDocument();
    expect(screen.getByRole("group", { name: "Account Providers" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Work Gmail/ })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Personal Gmail/ })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /IMAP Account/ })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Google Calendar/ })).toBeInTheDocument();
    expect(screen.getByText("Personal or work Google account · add mail later")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Import Settings" }));
    expect(props.onImportSettings).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByRole("button", { name: "Sync from Another Device" }));
    expect(props.onJoinSync).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByRole("button", { name: "Try Sample Inbox" }));
    expect(props.onExploreSample).toHaveBeenCalledTimes(1);
  });

  it("opens inline Personal Gmail app-password and IMAP setups and allows going back", () => {
    renderWelcome();
    fireEvent.click(screen.getByRole("button", { name: /Personal Gmail/ }));
    expect(screen.getByLabelText(/Email/i)).toBeInTheDocument();
    expect(screen.getByLabelText(/App password/i)).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Choose Another Provider" }));
    expect(screen.getByRole("button", { name: /IMAP Account/ })).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: /IMAP Account/ }));
    expect(screen.getByRole("group", { name: "Incoming Mail (IMAP)", hidden: true })).not.toBeVisible();
    fireEvent.click(screen.getByText("Server Settings"));
    expect(screen.getByRole("group", { name: "Incoming Mail (IMAP)" })).toBeVisible();
  });

  it("reports Google sign-in errors inline and supports theme/settings controls", async () => {
    const onAddAccount = vi.fn(async () => {
      throw new Error("Sign-in cancelled");
    });
    const { props } = renderWelcome({ onAddAccount });

    const theme = screen.getByRole("button", { name: "Switch to Dark Mode" });
    expect(theme).toHaveAttribute("title", "Switch to dark mode");
    fireEvent.click(theme);
    expect(props.onToggleTheme).toHaveBeenCalledTimes(1);
    const settings = screen.getByRole("button", { name: "Settings" });
    expect(settings).toHaveAttribute("title", "Settings");
    fireEvent.click(settings);
    expect(props.onOpenSettings).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByRole("button", { name: /Work Gmail/ }));
    fireEvent.click(screen.getByRole("button", { name: "Sign In with Google" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Sign-in cancelled");
  });

  const calendarAuthStatus = {
    configured: true,
    connected: false,
    gmailConfigured: false,
    calendarConfigured: true,
    bundledCalendar: true,
    envOverride: false,
  };

  it("connects Google Calendar with the built-in client when calendar is configured", async () => {
    const onAddCalendarAccount = vi.fn(async () => undefined);
    renderWelcome({ authStatus: calendarAuthStatus, onAddCalendarAccount });

    fireEvent.click(screen.getByRole("button", { name: /Google Calendar/ }));
    fireEvent.click(screen.getByRole("button", { name: "Connect Google Calendar" }));

    await waitFor(() => expect(onAddCalendarAccount).toHaveBeenCalledTimes(1));
    expect(onAddCalendarAccount).toHaveBeenCalledWith(undefined);
  });

  it("opens the workspace picker for Google Calendar and connects with the picked client", async () => {
    const onAddCalendarAccount = vi.fn(async () => undefined);
    const orgClient = {
      clientId: "org.apps.googleusercontent.com",
      displayName: "Acme Org",
      projectId: "acme-cal",
      createdAt: "2026-11-29T00:00:00Z",
      secretAvailable: true,
      mailAccounts: [],
      calendarAccounts: [],
    };
    const oauthClients = {
      clients: [orgClient],
      refresh: vi.fn().mockResolvedValue([orgClient]),
      pickFile: vi.fn().mockResolvedValue(null),
      stageOrgCode: vi.fn(),
      saveStaged: vi.fn(),
      cancelStaged: vi.fn().mockResolvedValue(undefined),
      rename: vi.fn(),
      remove: vi.fn().mockResolvedValue(undefined),
      exportOrgCode: vi.fn(),
    };
    renderWelcome({ authStatus: calendarAuthStatus, oauthClients, onAddCalendarAccount });

    fireEvent.click(screen.getByRole("button", { name: /Google Calendar/ }));
    fireEvent.click(screen.getByRole("button", { name: "Use Workspace Setup…" }));

    expect(screen.getByRole("group", { name: "Choose a Google Sign-In Setup" })).toBeInTheDocument();
    expect(screen.getByText("Acme Org")).toBeInTheDocument();
    // The picker's submit is the last "Connect Google Calendar" button.
    const connectButtons = screen.getAllByRole("button", { name: "Connect Google Calendar" });
    fireEvent.click(connectButtons.at(-1)!);

    await waitFor(() => expect(onAddCalendarAccount).toHaveBeenCalledWith(orgClient.clientId));
  });

  it("reports Google Calendar sign-in errors inline", async () => {
    const onAddCalendarAccount = vi.fn(async () => {
      throw new Error("Calendar sign-in cancelled");
    });
    renderWelcome({ authStatus: calendarAuthStatus, onAddCalendarAccount });

    fireEvent.click(screen.getByRole("button", { name: /Google Calendar/ }));
    fireEvent.click(screen.getByRole("button", { name: "Connect Google Calendar" }));

    expect(await screen.findByRole("alert")).toHaveTextContent("Calendar sign-in cancelled");
    expect(screen.getByRole("button", { name: "Connect Google Calendar" })).toBeInTheDocument();
  });

  it("hides built-in Calendar connect and promotes Workspace setup when no default client is configured", () => {
    const oauthClients = {
      clients: [{
        clientId: "org.apps.googleusercontent.com",
        displayName: "Acme Org",
        projectId: "acme-cal",
        createdAt: "2026-12-20T00:00:00Z",
        secretAvailable: true,
        mailAccounts: [],
        calendarAccounts: [],
      }],
      refresh: vi.fn().mockResolvedValue([]),
      pickFile: vi.fn().mockResolvedValue(null),
      stageOrgCode: vi.fn(),
      saveStaged: vi.fn(),
      cancelStaged: vi.fn().mockResolvedValue(undefined),
      rename: vi.fn(),
      remove: vi.fn().mockResolvedValue(undefined),
      exportOrgCode: vi.fn(),
    };
    renderWelcome({
      authStatus: {
        configured: true,
        connected: false,
        gmailConfigured: true,
        calendarConfigured: true,
        bundledCalendar: false,
        envOverride: false,
      },
      oauthClients,
    });

    fireEvent.click(screen.getByRole("button", { name: /Google Calendar/ }));
    expect(screen.queryByRole("button", { name: "Connect Google Calendar" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Use Workspace Setup…" })).toHaveClass("btn-primary");
  });
});
