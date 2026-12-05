import { openUrl } from "@tauri-apps/plugin-opener";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { GoogleOAuthClientPicker } from "./GoogleOAuthClientPicker";

vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: vi.fn(() => Promise.resolve()) }));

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
    expect(openUrl).toHaveBeenCalledWith("https://www.threestrands.app/docs/getting-started.html");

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
});
