import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ImapLabelEditorSettings } from "./ImapLabelEditorSettings";
import * as replicatedSync from "./replicatedSync";

const roster: replicatedSync.DeviceRosterEntry[] = [
  { deviceId: "current", label: "Desktop", status: "active", isSelf: true },
  { deviceId: "other", label: "Laptop", status: "active", isSelf: false },
];
const editorStatus: replicatedSync.ImapLabelEditorStatus = {
  hasPeers: true, designated: "current", isEditor: true, ready: true, canEdit: true, eligibleDevices: ["current", "other"],
};

async function open(status: replicatedSync.ImapLabelEditorStatus, onClose = vi.fn()) {
  vi.spyOn(replicatedSync, "imapLabelEditor").mockResolvedValue(status);
  vi.spyOn(replicatedSync, "replicatedSyncDeviceRoster").mockResolvedValue(roster);
  await act(async () => { render(<ImapLabelEditorSettings accountId="me@example.com" onClose={onClose} />); });
  return onClose;
}

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("ImapLabelEditorSettings", () => {
  it("offers no handoff on a device that is not the editor", async () => {
    await open({ ...editorStatus, designated: "other", isEditor: false });
    expect(screen.queryByRole("combobox", { name: "New editing device" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Change Editing Device" })).not.toBeInTheDocument();
  });

  it("offers no handoff until every enrolled device is ready", async () => {
    await open({ ...editorStatus, ready: false });
    expect(screen.queryByRole("combobox", { name: "New editing device" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Change Editing Device" })).not.toBeInTheDocument();
  });

  it("insets the assignment text even when no handoff controls are shown", async () => {
    await open({ ...editorStatus, eligibleDevices: ["current"] });
    const dialog = screen.getByRole("dialog", { name: "IMAP Editing Device" });
    const assignment = within(dialog).getByText(/Desktop.*me@example\.com/);
    expect(assignment.closest(".modal-form")?.parentElement).toBe(dialog);
    expect(within(dialog).queryByRole("combobox", { name: "New editing device" })).not.toBeInTheDocument();
  });

  it("shows the failure and keeps the dialog open when the handoff fails, then allows a retry", async () => {
    const onClose = await open(editorStatus);
    const handoff = vi.spyOn(replicatedSync, "handoffImapLabelEditor")
      .mockRejectedValueOnce(new Error("The other device is offline."))
      .mockResolvedValueOnce(undefined);
    const picker = screen.getByRole("combobox", { name: "New editing device" });
    const change = screen.getByRole("button", { name: "Change Editing Device" });
    const form = picker.closest(".modal-form");
    expect(change.closest(".modal-form-actions")?.parentElement).toBe(form);
    fireEvent.change(picker, { target: { value: "other" } });
    await act(async () => { fireEvent.click(change); });
    const alert = screen.getByRole("alert");
    expect(alert).toHaveTextContent("The other device is offline.");
    expect(form).toContainElement(alert);
    expect(onClose).not.toHaveBeenCalled();
    expect(picker).toBeEnabled();

    await act(async () => { fireEvent.click(change); });
    expect(handoff).toHaveBeenCalledTimes(2);
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(onClose).toHaveBeenCalledOnce();
  });

  it("shows the error, not an endless loading state, when the status cannot be loaded", async () => {
    vi.spyOn(replicatedSync, "imapLabelEditor").mockRejectedValue(new Error("Sync is unavailable."));
    vi.spyOn(replicatedSync, "replicatedSyncDeviceRoster").mockResolvedValue(roster);
    await act(async () => { render(<ImapLabelEditorSettings accountId="me@example.com" onClose={vi.fn()} />); });
    const dialog = screen.getByRole("dialog", { name: "IMAP Editing Device" });
    expect(within(dialog).getByRole("alert")).toHaveTextContent("Sync is unavailable.");
    expect(within(dialog).queryByRole("status")).not.toBeInTheDocument();
    expect(within(dialog).queryByRole("combobox")).not.toBeInTheDocument();
  });
});
