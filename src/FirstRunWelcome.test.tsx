import { cleanup, fireEvent, render, screen } from "@testing-library/react";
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
    onImapConnected: vi.fn(async () => undefined),
    onImportSettings: vi.fn(),
    onJoinSync: vi.fn(),
    onExploreSample: vi.fn(),
    ...overrides,
  };
  return { ...render(<FirstRunWelcome {...props} />), props };
}

describe("FirstRunWelcome", () => {
  it("offers the three provider choices and secondary setup paths", () => {
    const { props } = renderWelcome();
    expect(screen.getByRole("heading", { name: "Welcome to ThreeStrands" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Work Gmail/ })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Personal Gmail/ })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /IMAP Account/ })).toBeInTheDocument();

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
});
