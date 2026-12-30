import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AttachmentChip } from "./AttachmentChip";
import { attachmentSharingClient, type SharedLink } from "./attachmentSharingClient";
import type { MessageAttachment } from "./domain";
import type { Notice } from "./useNotice";

const report: MessageAttachment = { id: "a-report", filename: "report.pdf", mimeType: "application/pdf", size: 90_000 };

function sharedLink(overrides: Partial<SharedLink> = {}): SharedLink {
  return {
    id: "share-1",
    filename: "report.pdf",
    size: 90_000,
    url: "https://storage.example/shared/abc?expires=259200",
    linkExpiresAt: "2026-12-17T15:00:00Z",
    storedUntil: "2026-12-17T15:00:00Z",
    ...overrides,
  };
}

describe("AttachmentChip share link", () => {
  const previousClipboard = Object.getOwnPropertyDescriptor(navigator, "clipboard");
  const writeText = vi.fn(async () => undefined);
  const onNotice = vi.fn<(notice: Notice) => void>();
  const onOpenPublishingSettings = vi.fn();

  function renderChip(attachment: MessageAttachment = report) {
    return render(<AttachmentChip
      messageId="m1"
      attachment={attachment}
      icon={<span data-testid="kind-icon" />}
      starrable={false}
      sharable
      onOpen={vi.fn()}
      onSave={vi.fn()}
      onNotice={onNotice}
      onOpenPublishingSettings={onOpenPublishingSettings}
    />);
  }

  const lastNotice = () => onNotice.mock.calls.at(-1)![0];
  const noticeAction = (index: number) => {
    const actions = lastNotice().actions;
    const action = actions?.[index];
    if (!action) throw new Error(`expected notice action ${index}`);
    return action;
  };

  beforeEach(() => {
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
    writeText.mockClear();
    onNotice.mockClear();
    onOpenPublishingSettings.mockClear();
    if (previousClipboard) Object.defineProperty(navigator, "clipboard", previousClipboard);
    else Reflect.deleteProperty(navigator, "clipboard");
  });

  it("copies the three-day link and offers 1 day, 7 days, and Stop Sharing in the notice", async () => {
    vi.spyOn(attachmentSharingClient, "status").mockResolvedValue({ state: "ready", message: null });
    const share = vi.spyOn(attachmentSharingClient, "share").mockResolvedValue(sharedLink());
    renderChip();

    fireEvent.click(screen.getByRole("button", { name: "Copy share link for report.pdf" }));

    await waitFor(() => expect(share).toHaveBeenCalledWith("m1", "a-report"));
    expect(writeText).toHaveBeenCalledWith("https://storage.example/shared/abc?expires=259200");
    expect(lastNotice().message).toMatch(/^Link copied · expires /);
    expect(lastNotice().actions?.map((action) => action.label)).toEqual(["1 day", "7 days", "Stop Sharing"]);

    const reissue = vi.spyOn(attachmentSharingClient, "reissue").mockResolvedValue(sharedLink({
      url: "https://storage.example/shared/abc?expires=86400",
      linkExpiresAt: "2026-12-15T15:00:00Z",
    }));
    noticeAction(0).run();

    await waitFor(() => expect(reissue).toHaveBeenCalledWith("share-1", 1));
    await waitFor(() => expect(writeText).toHaveBeenLastCalledWith("https://storage.example/shared/abc?expires=86400"));
    expect(lastNotice().message).toMatch(/^Link copied · expires /);
    expect(lastNotice().actions?.map((action) => action.label)).toEqual(["1 day", "7 days", "Stop Sharing"]);
  });

  it("stops sharing from the notice and says its links no longer work", async () => {
    vi.spyOn(attachmentSharingClient, "status").mockResolvedValue({ state: "ready", message: null });
    vi.spyOn(attachmentSharingClient, "share").mockResolvedValue(sharedLink());
    const stop = vi.spyOn(attachmentSharingClient, "stop").mockResolvedValue(undefined);
    renderChip();

    fireEvent.click(screen.getByRole("button", { name: "Copy share link for report.pdf" }));
    await waitFor(() => expect(lastNotice().actions?.map((action) => action.label)).toEqual(["1 day", "7 days", "Stop Sharing"]));
    noticeAction(2).run();

    await waitFor(() => expect(stop).toHaveBeenCalledWith("share-1"));
    expect(lastNotice().message).toBe("Stopped sharing report.pdf. Its links no longer work.");
    expect(lastNotice().actions).toBeUndefined();
  });

  it("shows the stop-sharing error in the notice", async () => {
    vi.spyOn(attachmentSharingClient, "status").mockResolvedValue({ state: "ready", message: null });
    vi.spyOn(attachmentSharingClient, "share").mockResolvedValue(sharedLink());
    vi.spyOn(attachmentSharingClient, "stop").mockRejectedValue(new Error("Couldn't delete the stored copy: denied"));
    renderChip();

    fireEvent.click(screen.getByRole("button", { name: "Copy share link for report.pdf" }));
    await waitFor(() => expect(lastNotice().actions?.map((action) => action.label)).toEqual(["1 day", "7 days", "Stop Sharing"]));
    noticeAction(2).run();

    await waitFor(() => expect(lastNotice().message).toBe("Couldn't delete the stored copy: denied"));
  });

  it("disables the button with the reason for a blocked file, and leaves macro and web files enabled", () => {
    const status = vi.spyOn(attachmentSharingClient, "status");
    const { rerender } = renderChip({ ...report, id: "a-exe", filename: "invoice.pdf.exe", mimeType: "application/octet-stream" });
    const button = screen.getByRole("button", { name: "Copy share link for invoice.pdf.exe" });
    expect(button).toBeDisabled();
    expect(button).toHaveAccessibleDescription(".exe files can run code or install software, so they can't be shared as links");
    fireEvent.click(button);
    expect(status).not.toHaveBeenCalled();

    for (const filename of ["budget.xlsm", "page.html", "drawing.svg", "photos.zip"]) {
      rerender(<AttachmentChip
        messageId="m1"
        attachment={{ ...report, filename }}
        icon={<span data-testid="kind-icon" />}
        starrable={false}
        sharable
        onOpen={vi.fn()}
        onSave={vi.fn()}
        onNotice={onNotice}
        onOpenPublishingSettings={onOpenPublishingSettings}
      />);
      expect(screen.getByRole("button", { name: `Copy share link for ${filename}` }), filename).toBeEnabled();
    }
  });

  it.each([
    ["unconfigured", null, "Set up a publishing destination in Settings → Notes → Publishing before sharing files."],
    ["unsupported", "Share links need a long-lived access key. Temporary credentials would stop working when the session ends.", "Share links need a long-lived access key. Temporary credentials would stop working when the session ends."],
    ["failed", "Privacy check failed while checking that the test file is not public at the storage endpoint.", "Privacy check failed while checking that the test file is not public at the storage endpoint."],
  ] as const)("opens Publishing settings and explains the %s state instead of sharing", async (state, message, expected) => {
    vi.spyOn(attachmentSharingClient, "status").mockResolvedValue({ state, message });
    const share = vi.spyOn(attachmentSharingClient, "share");
    renderChip();

    fireEvent.click(screen.getByRole("button", { name: "Copy share link for report.pdf" }));

    await waitFor(() => expect(onOpenPublishingSettings).toHaveBeenCalledTimes(1));
    expect(share).not.toHaveBeenCalled();
    expect(writeText).not.toHaveBeenCalled();
    expect(lastNotice().message).toBe(expected);
  });

  it("shows the share error in the notice and copies nothing", async () => {
    vi.spyOn(attachmentSharingClient, "status").mockResolvedValue({ state: "ready", message: null });
    vi.spyOn(attachmentSharingClient, "share").mockRejectedValue(new Error("Privacy check failed while uploading the privacy-check test file: denied"));
    renderChip();

    fireEvent.click(screen.getByRole("button", { name: "Copy share link for report.pdf" }));

    await waitFor(() => expect(lastNotice().message).toContain("Privacy check failed"));
    expect(writeText).not.toHaveBeenCalled();
  });

  it("shows no share button unless the chip is sharable", () => {
    render(<AttachmentChip
      messageId="m1"
      attachment={report}
      icon={<span data-testid="kind-icon" />}
      starrable={false}
      onOpen={vi.fn()}
      onSave={vi.fn()}
    />);
    expect(screen.queryByRole("button", { name: "Copy share link for report.pdf" })).not.toBeInTheDocument();
  });
});
