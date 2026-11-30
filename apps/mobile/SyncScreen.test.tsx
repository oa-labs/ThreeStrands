import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { mobile, type JoinPreview, type SyncStatus } from "./api";
import { SyncScreen } from "./SyncScreen";

const idle: SyncStatus = { enrolled: false, revoked: false, awaitingAdmissionFrom: null, lastSuccessAt: null, lastError: null };
const enrolled: SyncStatus = { ...idle, enrolled: true };
const preview = (needsCredentials: boolean): JoinPreview => ({
  inviterName: "Desk", expiresAt: "2026-12-01T00:00:00Z",
  connectors: [{ location: "https://s3.example/bucket", needsCredentials }],
});

function renderScreen(status: SyncStatus | undefined, extra: Partial<{ running: boolean; issue: string }> = {}) {
  const sync = vi.fn().mockResolvedValue(undefined);
  const setStatus = vi.fn();
  const state = { status, issue: extra.issue, running: extra.running ?? false, sync, setStatus };
  render(<SyncScreen state={state} />);
  return { sync, setStatus };
}
const enterCode = (value: string) => fireEvent.change(screen.getByLabelText("Join code"), { target: { value } });

afterEach(() => vi.restoreAllMocks());

describe("mobile sync join", () => {
  it("reviews the code first and joins only on the second step", async () => {
    const previewJoin = vi.spyOn(mobile, "previewJoin").mockResolvedValue(preview(false));
    const join = vi.spyOn(mobile, "join").mockResolvedValue(enrolled);
    const { sync, setStatus } = renderScreen(idle);
    enterCode("code-1");
    fireEvent.click(screen.getByRole("button", { name: "Review Join Code" }));
    expect(await screen.findByRole("button", { name: "Join Sync Group" })).toBeEnabled();
    expect(previewJoin).toHaveBeenCalledWith("code-1");
    expect(join).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Join Sync Group" }));
    await waitFor(() => expect(sync).toHaveBeenCalled());
    expect(join).toHaveBeenCalledWith("code-1", null);
    expect(setStatus).toHaveBeenCalledWith(enrolled);
    expect(screen.getByLabelText("Join code")).toHaveValue("");
  });

  it("sends credentials only when the connector needs them", async () => {
    vi.spyOn(mobile, "previewJoin").mockResolvedValue(preview(true));
    const join = vi.spyOn(mobile, "join").mockResolvedValue(enrolled);
    renderScreen(idle);
    enterCode("code-2");
    fireEvent.click(screen.getByRole("button", { name: "Review Join Code" }));
    fireEvent.change(await screen.findByLabelText("Access key ID"), { target: { value: "AKIA" } });
    fireEvent.change(screen.getByLabelText("Secret access key"), { target: { value: "shh" } });
    fireEvent.click(screen.getByRole("button", { name: "Join Sync Group" }));
    await waitFor(() => expect(join).toHaveBeenCalled());
    expect(join).toHaveBeenCalledWith("code-2", { accessKeyId: "AKIA", secretAccessKey: "shh", sessionToken: undefined });
  });

  it("shows no credential fields when none are needed", async () => {
    vi.spyOn(mobile, "previewJoin").mockResolvedValue(preview(false));
    renderScreen(idle);
    enterCode("code-3");
    fireEvent.click(screen.getByRole("button", { name: "Review Join Code" }));
    await screen.findByRole("button", { name: "Join Sync Group" });
    expect(screen.queryByLabelText("Access key ID")).toBeNull();
    expect(screen.queryByLabelText("Secret access key")).toBeNull();
  });

  it("drops the preview and typed secrets when the join code changes", async () => {
    vi.spyOn(mobile, "previewJoin").mockResolvedValue(preview(true));
    const join = vi.spyOn(mobile, "join").mockResolvedValue(enrolled);
    renderScreen(idle);
    enterCode("old");
    fireEvent.click(screen.getByRole("button", { name: "Review Join Code" }));
    fireEvent.change(await screen.findByLabelText("Secret access key"), { target: { value: "old-secret" } });
    enterCode("new");
    expect(screen.queryByLabelText("Secret access key")).toBeNull();
    expect(screen.getByRole("button", { name: "Review Join Code" })).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "Review Join Code" }));
    expect(await screen.findByLabelText("Secret access key")).toHaveValue("");
    expect(screen.getByLabelText("Access key ID")).toHaveValue("");
    expect(join).not.toHaveBeenCalled();
  });

  it("shows a failed review as an alert and stays on the first step", async () => {
    vi.spyOn(mobile, "previewJoin").mockRejectedValue(new Error("Join code expired"));
    renderScreen(idle);
    enterCode("stale");
    fireEvent.click(screen.getByRole("button", { name: "Review Join Code" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Join code expired");
    expect(screen.getByRole("button", { name: "Review Join Code" })).toBeVisible();
  });
});

describe("mobile sync status", () => {
  it("promises that a revoked phone keeps its notes and tasks", () => {
    renderScreen({ ...enrolled, revoked: true });
    expect(screen.getByRole("status")).toHaveTextContent("Your notes and tasks are still on this device.");
    expect(screen.queryByRole("button", { name: "Sync Now" })).toBeNull();
  });

  it("asks for confirmation before disconnecting and promises to keep data", async () => {
    const disconnect = vi.spyOn(mobile, "disconnect").mockResolvedValue(idle);
    const { sync, setStatus } = renderScreen(enrolled);
    fireEvent.click(screen.getByRole("button", { name: "Disconnect" }));
    expect(disconnect).not.toHaveBeenCalled();
    expect(screen.getByText("Your notes and tasks will stay on this phone.")).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.getByRole("button", { name: "Disconnect" })).toBeVisible();
    expect(disconnect).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Disconnect" }));
    fireEvent.click(screen.getByRole("button", { name: "Disconnect and Keep Data" }));
    await waitFor(() => expect(sync).toHaveBeenCalled());
    expect(setStatus).toHaveBeenCalledWith(idle);
  });

  it("disables Sync Now and Disconnect while a sync is running", () => {
    renderScreen(enrolled, { running: true });
    expect(screen.getByRole("button", { name: "Syncing…" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Disconnect" })).toBeDisabled();
  });
});

describe("mobile export", () => {
  it("confirms a saved export", async () => {
    const exported = vi.spyOn(mobile, "export").mockResolvedValue(true);
    renderScreen(enrolled);
    fireEvent.click(screen.getByRole("button", { name: "Export Notes and Tasks" }));
    expect(await screen.findByRole("status")).toHaveTextContent("Export saved.");
    expect(exported).toHaveBeenCalledOnce();
  });

  it("says nothing when the export is cancelled and alerts on failure", async () => {
    const exported = vi.spyOn(mobile, "export").mockResolvedValueOnce(false);
    renderScreen(enrolled);
    fireEvent.click(screen.getByRole("button", { name: "Export Notes and Tasks" }));
    await waitFor(() => expect(exported).toHaveBeenCalled());
    await waitFor(() => expect(screen.getByRole("button", { name: "Export Notes and Tasks" })).toBeEnabled());
    expect(screen.queryByText("Export saved.")).toBeNull();
    exported.mockRejectedValueOnce(new Error("Disk full"));
    fireEvent.click(screen.getByRole("button", { name: "Export Notes and Tasks" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Disk full");
  });
});
