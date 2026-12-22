import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { invoke } from "@tauri-apps/api/core";
import { PrivacySettings } from "./PrivacySettings";
import { installTauriInternals } from "./test/tauriInternals";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

describe("local mail retention settings", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    installTauriInternals();
  });

  it.each([30, 90, 365, null])("displays the saved retention choice %s", async (days) => {
    vi.mocked(invoke).mockImplementation(async (command: string) =>
      command === "get_retention_days" ? days : "known");
    render(<PrivacySettings loadRemoteImages={false} onLoadRemoteImagesChange={vi.fn()} />);
    await waitFor(() => expect(screen.getByRole("combobox", { name: "Keep Mail on This Device For" }))
      .toHaveValue(days === null ? "forever" : String(days)));
    expect(invoke).toHaveBeenCalledWith("get_retention_days");
  });

  it("can switch a new installation from 90 days to Forever", async () => {
    vi.mocked(invoke).mockImplementation(async (command: string) =>
      command === "get_retention_days" ? 90 : "known");
    render(<PrivacySettings loadRemoteImages={false} onLoadRemoteImagesChange={vi.fn()} />);
    const retention = screen.getByRole("combobox", { name: "Keep Mail on This Device For" });
    await waitFor(() => expect(retention).toHaveValue("90"));
    fireEvent.change(retention, { target: { value: "forever" } });
    expect(invoke).toHaveBeenCalledWith("set_retention_days", { days: null });
    expect(retention).toHaveValue("forever");
  });

  it("explains Trash's starred exception to retention", async () => {
    vi.mocked(invoke).mockImplementation(async (command: string) =>
      command === "get_retention_days" ? 90 : "known");
    render(<PrivacySettings loadRemoteImages={false} onLoadRemoteImagesChange={vi.fn()} />);
    await waitFor(() => expect(screen.getByRole("combobox", { name: "Keep Mail on This Device For" })).toHaveValue("90"));
    const hint = screen.getByText(/Conversations whose newest message/);
    expect(hint).toHaveTextContent("Starred conversations are kept unless they are in Trash");
  });
});

describe("sender signature verification settings", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    installTauriInternals();
  });

  it.each(["known", "all", "manual"])("displays the saved choice %s", async (value) => {
    vi.mocked(invoke).mockImplementation(async (command: string) =>
      command === "get_signature_verification" ? value : 90);
    render(<PrivacySettings loadRemoteImages={false} onLoadRemoteImagesChange={vi.fn()} />);
    await waitFor(() => expect(screen.getByRole("combobox", { name: "Verify Sender Signatures" }))
      .toHaveValue(value));
    expect(invoke).toHaveBeenCalledWith("get_signature_verification");
  });

  it("saves a new choice on this device", async () => {
    vi.mocked(invoke).mockImplementation(async (command: string) =>
      command === "get_signature_verification" ? "known" : 90);
    render(<PrivacySettings loadRemoteImages={false} onLoadRemoteImagesChange={vi.fn()} />);
    const verification = screen.getByRole("combobox", { name: "Verify Sender Signatures" });
    await waitFor(() => expect(verification).toHaveValue("known"));
    fireEvent.change(verification, { target: { value: "manual" } });
    expect(invoke).toHaveBeenCalledWith("set_signature_verification", { value: "manual" });
    expect(verification).toHaveValue("manual");
  });

  it("explains what checking can reveal and who is checked by default", async () => {
    vi.mocked(invoke).mockImplementation(async (command: string) =>
      command === "get_signature_verification" ? "known" : 90);
    render(<PrivacySettings loadRemoteImages={false} onLoadRemoteImagesChange={vi.fn()} />);
    const hint = await screen.findByText(/could learn you opened/);
    expect(hint).toHaveTextContent("only senders you've written to or saved as a contact");
    expect(hint).toHaveTextContent("This choice stays on this device");
  });
});
