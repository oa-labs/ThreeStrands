import { openUrl } from "./openExternal";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { GoogleOAuthClientPicker } from "./GoogleOAuthClientPicker";

vi.mock("./openExternal", () => ({ openUrl: vi.fn(() => Promise.resolve()) }));

describe("Google sign-in setup picker", () => {
  afterEach(() => {
    cleanup();
    vi.mocked(openUrl).mockClear();
  });

  it.each(["mail", "calendar"] as const)("shows the pending file chooser in %s settings and recovers after cancellation", async (mode) => {
    let finish!: (value: null) => void;
    const pickFile = vi.fn(() => new Promise<null>((resolve) => { finish = resolve; }));
    render(<GoogleOAuthClientPicker clients={[]} authStatus={null} mode={mode} submitLabel="Sign in"
      onPickFile={pickFile} onSaveStaged={vi.fn()} onCancelStaged={vi.fn()} onSubmit={vi.fn()} onCancel={vi.fn()} />);
    const button = screen.getByRole("button", { name: "Import Setup File…" });
    expect(button.closest("[data-shortcut-scope]")).toHaveAttribute("data-shortcut-scope", "modal");
    fireEvent.click(button);
    expect(screen.getByRole("status")).toHaveTextContent("Waiting for the file chooser");
    expect(button).toBeDisabled();
    await act(async () => finish(null));
    expect(screen.queryByRole("status")).not.toBeInTheDocument();
    expect(button).toBeEnabled();
    expect(pickFile).toHaveBeenCalledTimes(1);
  });

  it("promotes setup actions and links to docs when no setup exists yet", () => {
    const { rerender } = render(
      <GoogleOAuthClientPicker
        clients={[]}
        authStatus={null}
        mode="mail"
        submitLabel="Sign In with Google"
        onPickFile={vi.fn(async () => null)}
        onStageOrgCode={vi.fn()}
        onSaveStaged={vi.fn()}
        onCancelStaged={vi.fn()}
        onSubmit={vi.fn()}
        onCancel={vi.fn()}
      />,
    );

    expect(screen.queryByRole("button", { name: "Sign In with Google" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Use a Join Code…" })).toHaveClass("btn-primary");
    expect(screen.getByRole("button", { name: "Import Setup File…" })).not.toHaveClass("btn-primary");

    fireEvent.click(screen.getByRole("button", { name: "Learn How Google Setup Works" }));
    expect(openUrl).toHaveBeenCalledWith("https://www.threestrands.app/docs/getting-started.html#google-workspace-gmail");

    rerender(
      <GoogleOAuthClientPicker
        clients={[]}
        authStatus={null}
        mode="calendar"
        submitLabel="Sign In with Google"
        onPickFile={vi.fn(async () => null)}
        onSaveStaged={vi.fn()}
        onCancelStaged={vi.fn()}
        onSubmit={vi.fn()}
        onCancel={vi.fn()}
      />,
    );

    expect(screen.queryByRole("button", { name: "Sign In with Google" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Import Setup File…" })).toHaveClass("btn-primary");
  });

  it("tucks the Client ID inside a collapsed disclosure when reviewing a staged setup", async () => {
    const pickFile = vi.fn(async () => ({
      clientId: "123456.apps.googleusercontent.com",
      projectId: "acme-mail",
      suggestedName: "Acme Mail",
      alreadyExists: false,
      isLiveChannel: false,
      hasInlineOAuth: true,
    }));
    render(
      <GoogleOAuthClientPicker
        clients={[]}
        authStatus={null}
        mode="mail"
        submitLabel="Sign In with Google"
        onPickFile={pickFile}
        onSaveStaged={vi.fn()}
        onCancelStaged={vi.fn()}
        onSubmit={vi.fn()}
        onCancel={vi.fn()}
      />,
    );

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Import Setup File…" }));
    });
    const summary = screen.getByText("Client ID");
    const details = summary.closest("details");
    expect(details).toBeInTheDocument();
    expect(details).not.toHaveAttribute("open");
    expect(screen.getByText("123456.apps.googleusercontent.com")).not.toBeVisible();
  });

  it("pre-selects ThreeStrands default in calendar mode when the previous org client is missing", () => {
    const orgClient = {
      clientId: "org.apps.googleusercontent.com",
      displayName: "Acme Org",
      projectId: "acme-cal",
      createdAt: "2026-12-20T00:00:00Z",
      secretAvailable: true,
      mailAccounts: [],
      calendarAccounts: [],
    };
    render(
      <GoogleOAuthClientPicker
        clients={[orgClient]}
        authStatus={{
          configured: true,
          connected: false,
          gmailConfigured: false,
          calendarConfigured: true,
          bundledCalendar: true,
          envOverride: false,
        }}
        mode="calendar"
        allowDefaultOption
        defaultOptionLabel="ThreeStrands (default)"
        initialClientId="missing-org.apps.googleusercontent.com"
        submitLabel="Reconnect Calendar"
        onPickFile={vi.fn(async () => null)}
        onSaveStaged={vi.fn()}
        onCancelStaged={vi.fn()}
        onSubmit={vi.fn()}
        onCancel={vi.fn()}
      />,
    );

    expect(screen.getByRole("radio", { name: /ThreeStrands \(default\)/ })).toBeChecked();
    expect(screen.getByText("Works for personal and work Google accounts")).toBeInTheDocument();
    expect(screen.getByRole("radio", { name: /Acme Org/ })).not.toBeChecked();
  });

  it("clarifies Workspace-only organization setups in calendar mode", () => {
    const orgClient = {
      clientId: "org.apps.googleusercontent.com",
      displayName: "Acme Org",
      projectId: "acme-cal",
      createdAt: "2026-12-20T00:00:00Z",
      secretAvailable: true,
      mailAccounts: [],
      calendarAccounts: [],
    };
    const { rerender } = render(
      <GoogleOAuthClientPicker
        clients={[]}
        authStatus={{
          configured: true,
          connected: false,
          gmailConfigured: false,
          calendarConfigured: true,
          bundledCalendar: true,
          envOverride: false,
        }}
        mode="calendar"
        submitLabel="Connect Calendar"
        onPickFile={vi.fn(async () => null)}
        onSaveStaged={vi.fn()}
        onCancelStaged={vi.fn()}
        onSubmit={vi.fn()}
        onCancel={vi.fn()}
      />,
    );

    expect(screen.getByText(/Only needed if your organization requires its own Google Calendar setup/i)).toBeInTheDocument();

    rerender(
      <GoogleOAuthClientPicker
        clients={[orgClient]}
        authStatus={{
          configured: true,
          connected: false,
          gmailConfigured: false,
          calendarConfigured: true,
          bundledCalendar: true,
          envOverride: false,
        }}
        mode="calendar"
        submitLabel="Connect Calendar"
        onPickFile={vi.fn(async () => null)}
        onSaveStaged={vi.fn()}
        onCancelStaged={vi.fn()}
        onSubmit={vi.fn()}
        onCancel={vi.fn()}
      />,
    );

    expect(screen.getByText(/Personal @gmail.com calendars use ThreeStrands’ default sign-in via Connect Calendar/i)).toBeInTheDocument();

    rerender(
      <GoogleOAuthClientPicker
        clients={[orgClient]}
        authStatus={{
          configured: true,
          connected: false,
          gmailConfigured: true,
          calendarConfigured: true,
          bundledCalendar: false,
          envOverride: false,
        }}
        mode="calendar"
        submitLabel="Connect Calendar"
        onPickFile={vi.fn(async () => null)}
        onSaveStaged={vi.fn()}
        onCancelStaged={vi.fn()}
        onSubmit={vi.fn()}
        onCancel={vi.fn()}
      />,
    );

    expect(screen.getByText(/Personal @gmail.com calendars require ThreeStrands’ default sign-in, which isn’t configured in this build/i)).toBeInTheDocument();

    rerender(
      <GoogleOAuthClientPicker
        clients={[]}
        authStatus={{
          configured: false,
          connected: false,
          gmailConfigured: false,
          calendarConfigured: false,
          bundledCalendar: false,
          envOverride: false,
        }}
        mode="calendar"
        submitLabel="Connect Calendar"
        onPickFile={vi.fn(async () => null)}
        onSaveStaged={vi.fn()}
        onCancelStaged={vi.fn()}
        onSubmit={vi.fn()}
        onCancel={vi.fn()}
      />,
    );

    expect(screen.getByText(/Personal @gmail.com calendars require ThreeStrands’ default Google Calendar sign-in/i)).toBeInTheDocument();
  });

  it("renders a custom heading and default connect button label", () => {
    const orgClient = {
      clientId: "org.apps.googleusercontent.com",
      displayName: "Acme Org",
      projectId: "acme-cal",
      createdAt: "2026-12-20T00:00:00Z",
      secretAvailable: true,
      mailAccounts: [],
      calendarAccounts: [],
    };
    render(
      <GoogleOAuthClientPicker
        clients={[orgClient]}
        authStatus={{
          configured: true,
          connected: false,
          gmailConfigured: false,
          calendarConfigured: true,
          bundledCalendar: true,
          envOverride: false,
        }}
        mode="calendar"
        heading="Workspace Setup"
        defaultConnectLabel="Connect Google Calendar"
        submitLabel="Connect with Workspace Setup"
        onPickFile={vi.fn(async () => null)}
        onSaveStaged={vi.fn()}
        onCancelStaged={vi.fn()}
        onSubmit={vi.fn()}
        onCancel={vi.fn()}
      />,
    );

    expect(screen.getByRole("heading", { name: "Workspace Setup" })).toBeInTheDocument();
    expect(screen.getByText(/via Connect Google Calendar\./i)).toBeInTheDocument();
  });

  it("cancels join-code entry on Escape and restores focus to the trigger", () => {
    render(
      <GoogleOAuthClientPicker
        clients={[]}
        authStatus={null}
        mode="calendar"
        heading="Workspace Setup"
        submitLabel="Connect Google Calendar"
        onPickFile={vi.fn(async () => null)}
        onStageOrgCode={vi.fn()}
        onSaveStaged={vi.fn()}
        onCancelStaged={vi.fn()}
        onSubmit={vi.fn()}
        onCancel={vi.fn()}
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: "Use a Join Code…" }));
    expect(screen.getByRole("heading", { name: "Workspace Setup" })).toBeInTheDocument();
    expect(screen.getByLabelText("Organization Join Code")).toHaveFocus();

    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByLabelText("Organization Join Code")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Use a Join Code…" })).toHaveFocus();
  });
});
