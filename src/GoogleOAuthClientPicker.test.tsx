import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { GoogleOAuthClientPicker } from "./GoogleOAuthClientPicker";

describe("Google sign-in setup picker", () => {
  afterEach(cleanup);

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
});
