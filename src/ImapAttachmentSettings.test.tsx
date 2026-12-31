import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ImapAttachmentSettings } from "./ImapAttachmentSettings";
import { mailClient } from "./data/client";

afterEach(() => {
  vi.restoreAllMocks();
});

describe("ImapAttachmentSettings", () => {
  it("shows loading state, then renders the loaded mode with accessible descriptions", async () => {
    vi.spyOn(mailClient, "getImapAttachmentDownloadMode").mockResolvedValue("automatic");
    render(<ImapAttachmentSettings account="me@proton.me" />);

    expect(screen.getByRole("status")).toHaveTextContent("Loading…");
    const automatic = await screen.findByRole("radio", { name: "Automatic (Recommended)" });
    const all = screen.getByRole("radio", { name: "All" });
    const onDemand = screen.getByRole("radio", { name: "On Demand" });

    expect(automatic).toBeChecked();
    expect(all).not.toBeChecked();
    expect(onDemand).not.toBeChecked();

    expect(automatic).toHaveAccessibleDescription(
      "Download messages up to 2 MB in full; download larger attachments when you open them.",
    );
    expect(all).toHaveAccessibleDescription(
      "Download attachments automatically so they are available offline.",
    );
    expect(onDemand).toHaveAccessibleDescription(
      "Download message text only, and fetch attachments when you open them.",
    );
    expect(screen.getByRole("group", { name: "Download Attachments" })).toHaveAccessibleDescription(
      "Choose when ThreeStrands downloads attachments for this account.",
    );
  });

  it("saves when switching between All and On Demand", async () => {
    vi.spyOn(mailClient, "getImapAttachmentDownloadMode").mockResolvedValue("automatic");
    const set = vi.spyOn(mailClient, "setImapAttachmentDownloadMode").mockResolvedValue();
    render(<ImapAttachmentSettings account="me@proton.me" />);

    await screen.findByRole("radio", { name: "Automatic (Recommended)" });
    await act(async () => {
      fireEvent.click(screen.getByRole("radio", { name: "On Demand" }));
    });
    expect(set).toHaveBeenCalledWith("me@proton.me", "on_demand");
    expect(screen.getByRole("radio", { name: "On Demand" })).toBeChecked();
    expect(screen.getByRole("status")).toHaveTextContent("Attachment settings saved.");

    await act(async () => {
      fireEvent.click(screen.getByRole("radio", { name: "All" }));
    });
    expect(set).toHaveBeenCalledWith("me@proton.me", "all");
    expect(screen.getByRole("radio", { name: "All" })).toBeChecked();
  });

  it("preserves prior selection and shows an alert when saving fails", async () => {
    vi.spyOn(mailClient, "getImapAttachmentDownloadMode").mockResolvedValue("automatic");
    vi.spyOn(mailClient, "setImapAttachmentDownloadMode").mockRejectedValue(
      new Error("Could not save attachment settings."),
    );
    render(<ImapAttachmentSettings account="me@proton.me" />);

    const automatic = await screen.findByRole("radio", { name: "Automatic (Recommended)" });
    await act(async () => {
      fireEvent.click(screen.getByRole("radio", { name: "On Demand" }));
    });
    expect(await screen.findByRole("alert")).toHaveTextContent("Could not save attachment settings.");
    expect(automatic).toBeChecked();
    expect(screen.getByRole("radio", { name: "On Demand" })).not.toBeChecked();
  });

  it("shows an alert when loading fails", async () => {
    vi.spyOn(mailClient, "getImapAttachmentDownloadMode").mockRejectedValue(
      new Error("not an IMAP account"),
    );
    render(<ImapAttachmentSettings account="me@gmail.com" />);
    expect(await screen.findByRole("alert")).toHaveTextContent("not an IMAP account");
  });
});
