import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { mailClient } from "./data/client";
import type { GmailImapSwitchPreview } from "./domain";
import { SwitchGmailToImap } from "./SwitchGmailToImap";

const preview: GmailImapSwitchPreview = {
  taskCount: 1,
  goalCount: 0,
  unverifiedTaskLinks: [],
  splitInboxes: [
    { id: "orchard", name: "Orchard", oldLabelId: "Label_1", oldLabelName: "Projects/Orchard", suggestedLabelId: "folder:Projects/Orchard" },
  ],
  labels: [{ id: "folder:Projects/Orchard", name: "Projects/Orchard", kind: "user" }],
};

async function reachReview(onCancel = vi.fn(), onSwitched = vi.fn().mockResolvedValue(undefined)) {
  vi.spyOn(mailClient, "previewGmailImapSwitch").mockResolvedValue(preview);
  render(<SwitchGmailToImap email="me@example.com" onCancel={onCancel} onSwitched={onSwitched} />);
  fireEvent.change(screen.getByLabelText("App Password"), { target: { value: "abcd efgh ijkl mnop" } });
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Test Connection" })); });
  await screen.findByRole("heading", { name: "Review Gmail switch" });
  return { onCancel, onSwitched };
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("SwitchGmailToImap review step", () => {
  it("shows the error and lets the user retry or cancel when the switch fails, without finishing the switch", async () => {
    const commit = vi.spyOn(mailClient, "switchGmailToImap")
      .mockRejectedValueOnce(new Error("The server closed the connection."))
      .mockResolvedValueOnce({} as never);
    const { onCancel, onSwitched } = await reachReview();

    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Switch to Gmail via IMAP" })); });
    expect(screen.getByRole("alert")).toHaveTextContent("The server closed the connection.");
    // Nothing is reported as switched, so the caller does not refresh or clear local state.
    expect(onSwitched).not.toHaveBeenCalled();
    expect(onCancel).not.toHaveBeenCalled();
    // Still on the review step, with every control usable again.
    expect(screen.getByRole("heading", { name: "Review Gmail switch" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Switch to Gmail via IMAP" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Back" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Cancel" })).toBeEnabled();

    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Switch to Gmail via IMAP" })); });
    expect(commit).toHaveBeenCalledTimes(2);
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(onSwitched).toHaveBeenCalledOnce();
  });

  it("can cancel after a failed switch", async () => {
    vi.spyOn(mailClient, "switchGmailToImap").mockRejectedValue(new Error("nope"));
    const { onCancel, onSwitched } = await reachReview();
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Switch to Gmail via IMAP" })); });
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(onCancel).toHaveBeenCalledOnce();
    expect(onSwitched).not.toHaveBeenCalled();
  });

  it("clears the error when going back to the password step", async () => {
    vi.spyOn(mailClient, "switchGmailToImap").mockRejectedValue(new Error("nope"));
    await reachReview();
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Switch to Gmail via IMAP" })); });
    fireEvent.click(screen.getByRole("button", { name: "Back" }));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(screen.getByLabelText("App Password")).toBeInTheDocument();
  });

  it("sends a null label for a Split Inbox kept without an IMAP label", async () => {
    const commit = vi.spyOn(mailClient, "switchGmailToImap").mockResolvedValue({} as never);
    await reachReview();
    fireEvent.change(screen.getByRole("combobox", { name: "Orchard · Projects/Orchard" }), { target: { value: "" } });
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Switch to Gmail via IMAP" })); });
    expect(commit).toHaveBeenCalledWith("me@example.com", "abcdefghijklmnop", [
      { id: "orchard", oldLabelId: "Label_1", labelId: null },
    ]);
  });
});
