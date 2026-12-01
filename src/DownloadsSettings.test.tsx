import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { mailClient } from "./data/client";
import { DownloadsSettings } from "./DownloadsSettings";

describe("DownloadsSettings", () => {
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it("shows the default downloads folder and lets the user choose a custom folder or reset", async () => {
    vi.spyOn(mailClient, "getDownloadSettings").mockResolvedValue({
      customDirectory: null,
      effectiveDirectory: "/Users/alice/Downloads",
      promptEachTime: true,
    });
    const choose = vi.spyOn(mailClient, "chooseDownloadDirectory").mockResolvedValue({
      customDirectory: "/Users/alice/Work/Attachments",
      effectiveDirectory: "/Users/alice/Work/Attachments",
      promptEachTime: true,
    });
    const reset = vi.spyOn(mailClient, "resetDownloadDirectory").mockResolvedValue({
      customDirectory: null,
      effectiveDirectory: "/Users/alice/Downloads",
      promptEachTime: true,
    });

    render(<DownloadsSettings />);

    expect(await screen.findByText("Default: /Users/alice/Downloads")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Use Default" })).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Choose Folder…" }));
    await waitFor(() => {
      expect(choose).toHaveBeenCalledTimes(1);
    });
    expect(await screen.findByText("/Users/alice/Work/Attachments")).toBeVisible();
    expect(screen.getByRole("button", { name: "Use Default" })).toBeVisible();

    fireEvent.click(screen.getByRole("button", { name: "Use Default" }));
    await waitFor(() => {
      expect(reset).toHaveBeenCalledTimes(1);
    });
    expect(await screen.findByText("Default: /Users/alice/Downloads")).toBeVisible();
  });

  it("toggles whether to ask where to save each file", async () => {
    vi.spyOn(mailClient, "getDownloadSettings").mockResolvedValue({
      customDirectory: null,
      effectiveDirectory: "/Users/alice/Downloads",
      promptEachTime: true,
    });
    const setPrompt = vi.spyOn(mailClient, "setDownloadPromptEachTime").mockResolvedValue({
      customDirectory: null,
      effectiveDirectory: "/Users/alice/Downloads",
      promptEachTime: false,
    });

    render(<DownloadsSettings />);

    const toggle = await screen.findByRole("checkbox", { name: "Ask where to save each file" });
    expect(toggle).toBeChecked();
    expect(toggle).toHaveAccessibleDescription("Opens the Save dialog starting in your downloads folder.");

    fireEvent.click(toggle);
    await waitFor(() => {
      expect(setPrompt).toHaveBeenCalledWith(false);
    });
    expect(toggle).not.toBeChecked();
    expect(toggle).toHaveAccessibleDescription("Saves attachments directly to your downloads folder without asking.");
  });

  it("surfaces errors when loading or updating fails", async () => {
    vi.spyOn(mailClient, "getDownloadSettings").mockRejectedValue(new Error("Could not read settings"));

    render(<DownloadsSettings />);

    expect(await screen.findByRole("alert")).toHaveTextContent("Could not read settings");
  });
});
