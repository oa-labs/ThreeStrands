import { act, cleanup, fireEvent, render, renderHook, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { attachmentSharingClient, type SharedLinkSummary } from "./attachmentSharingClient";
import { notePublishingClient } from "./notePublishingClient";
import { mailClient } from "./data/client";
import { SettingsHarness } from "./test/settingsHarness";
import { readNoteSyntaxMode, useNoteSyntaxMode, writeNoteSyntaxMode } from "./noteSyntaxMode";
import { readMeetingNoteDateFormat, useMeetingNoteDateFormat, writeMeetingNoteDateFormat } from "./meetingNoteDateFormat";
import { meetingNoteTitle } from "./noteMeetings";
import { dateInputValue } from "./keepInTouch";

describe("Notes settings", () => {
  beforeEach(() => localStorage.clear());
  afterEach(() => { cleanup(); vi.restoreAllMocks(); });

  it("starts on Hide and keeps the Markdown Syntax choice on this device", async () => {
    render(<SettingsHarness initialSection="notes" />);
    const dialog = await screen.findByRole("dialog", { name: "Settings" });
    const group = within(dialog).getByRole("radiogroup", { name: "Markdown syntax" });
    expect(within(group).getByRole("radio", { name: "Hide" })).toBeChecked();
    expect(group).toHaveAccessibleDescription();
    fireEvent.click(within(group).getByRole("radio", { name: "Hybrid" }));
    expect(within(group).getByRole("radio", { name: "Hybrid" })).toBeChecked();
    expect(readNoteSyntaxMode()).toBe("hybrid");
  });

  it("tells an open editor when the choice changes, and ignores an unknown stored value", () => {
    localStorage.setItem("threestrands.notes.syntax", "sideways");
    const { result } = renderHook(() => useNoteSyntaxMode());
    expect(result.current).toBe("hide");
    act(() => writeNoteSyntaxMode("show"));
    expect(result.current).toBe("show");
  });

  it("shows each meeting note title format as today's example and keeps the choice on this device", async () => {
    render(<SettingsHarness initialSection="notes" />);
    const dialog = await screen.findByRole("dialog", { name: "Settings" });
    const group = within(dialog).getByRole("radiogroup", { name: "Meeting note titles" });
    const today = dateInputValue(new Date());
    expect(within(group).getByRole("radio", { name: meetingNoteTitle("Weekly sync", today, "long") })).toBeChecked();
    expect(within(group).getByRole("radio", { name: meetingNoteTitle("Weekly sync", today, "iso") })).not.toBeChecked();
    expect(group).toHaveAccessibleDescription();
    fireEvent.click(within(group).getByRole("radio", { name: meetingNoteTitle("Weekly sync", today, "iso") }));
    expect(within(group).getByRole("radio", { name: meetingNoteTitle("Weekly sync", today, "iso") })).toBeChecked();
    expect(readMeetingNoteDateFormat()).toBe("iso");
  });

  it("follows meeting note title changes, and ignores an unknown stored value", () => {
    localStorage.setItem("threestrands.notes.meetingDateFormat", "sideways");
    const { result } = renderHook(() => useMeetingNoteDateFormat());
    expect(result.current).toBe("long");
    act(() => writeMeetingNoteDateFormat("us"));
    expect(result.current).toBe("us");
  });

  describe("Publishing", () => {
    it("saves a dedicated destination and keeps the access key out of the saved form", async () => {
      vi.spyOn(notePublishingClient, "available").mockReturnValue(true);
      vi.spyOn(notePublishingClient, "settings").mockResolvedValue({ destination: null, publications: [] });
      const save = vi.spyOn(notePublishingClient, "saveDestination").mockImplementation(async (destination) => ({
        destination, publications: [],
      }));
      render(<SettingsHarness initialSection="notes" />);
      const section = within(await screen.findByRole("region", { name: "Note publishing" }));
      fireEvent.click(await section.findByRole("button", { name: "Set Up Publishing" }));
      const fields = {
        "S3 Endpoint URL": "https://storage.example.org",
        "Region": "auto",
        "Bucket": "sample-bucket",
        "Folder in the Bucket": "pages",
        "Public Folder URL": "https://notes.example.org/pages",
        "Access Key ID": "sample-key",
        "Secret Access Key": "sample-secret",
      };
      for (const [label, value] of Object.entries(fields)) {
        fireEvent.change(section.getByLabelText(label), { target: { value } });
      }
      expect(save).not.toHaveBeenCalled();
      fireEvent.click(section.getByRole("button", { name: "Save Publishing Destination" }));
      expect(await section.findByRole("status")).toHaveTextContent("Publishing destination saved.");
      expect(save).toHaveBeenCalledWith({
        storage: { endpoint: fields["S3 Endpoint URL"], region: "auto", bucket: "sample-bucket", prefix: "pages", pathStyle: false },
        publicBaseUrl: fields["Public Folder URL"],
      }, { accessKeyId: "sample-key", secretAccessKey: "sample-secret", sessionToken: null }, false);
      fireEvent.click(section.getByRole("button", { name: "Edit Destination" }));
      expect(section.getByLabelText("Secret Access Key")).toHaveValue("");
      expect(section.getByLabelText("Public Folder URL")).toHaveValue(fields["Public Folder URL"]);
    });

    it("lets the user unpublish a managed page from settings", async () => {
      vi.spyOn(notePublishingClient, "available").mockReturnValue(true);
      vi.spyOn(notePublishingClient, "settings").mockResolvedValue({ destination: {
        storage: { endpoint: "https://storage.example.org", region: "auto", bucket: "sample-bucket", prefix: "pages", pathStyle: false },
        publicBaseUrl: "https://notes.example.org/pages",
      }, publications: [{
        title: "Shared notes", noteId: "deleted-note", url: "https://notes.example.org/pages/test.html", publishedAt: "2030-01-01",
      }] });
      const unpublish = vi.spyOn(notePublishingClient, "unpublish").mockResolvedValue(undefined);
      render(<SettingsHarness initialSection="notes" />);
      const section = within(await screen.findByRole("region", { name: "Note publishing" }));
      expect(await section.findByText("sample-bucket/pages · storage.example.org")).toBeInTheDocument();
      const pubList = within(section.getByRole("list", { name: "Managed public notes" }));
      expect(pubList.getByText(/notes\.example\.org\/pages\/test\.html/)).toBeInTheDocument();
      expect(pubList.getByRole("button", { name: "Open Public Link for Shared notes" })).toBeEnabled();
      fireEvent.click(pubList.getByRole("button", { name: "Unpublish Shared notes" }));
      const confirm = within(section.getByRole("group", { name: "Unpublish note" }));
      expect(unpublish).not.toHaveBeenCalled();
      fireEvent.click(confirm.getByRole("button", { name: "Unpublish" }));
      await section.findByRole("status");
      expect(unpublish).toHaveBeenCalledWith("deleted-note");
      expect(section.queryByRole("list", { name: "Managed public notes" })).not.toBeInTheDocument();
      expect(section.getByRole("button", { name: "Edit Destination" })).toBeEnabled();
    });

    it("marks a publication without a confirmed timestamp and omits Open Public Link", async () => {
      vi.spyOn(notePublishingClient, "available").mockReturnValue(true);
      vi.spyOn(notePublishingClient, "settings").mockResolvedValue({ destination: {
        storage: { endpoint: "https://storage.example.org", region: "auto", bucket: "sample-bucket", prefix: "pages", pathStyle: false },
        publicBaseUrl: "https://notes.example.org/pages",
      }, publications: [{
        title: "Draft upload", noteId: "pending-note", url: "https://notes.example.org/pages/draft.html", publishedAt: null,
      }] });
      render(<SettingsHarness initialSection="notes" />);
      const section = within(await screen.findByRole("region", { name: "Note publishing" }));
      const pubList = within(await section.findByRole("list", { name: "Managed public notes" }));
      expect(pubList.getByText("Draft upload")).toBeInTheDocument();
      expect(pubList.getByText("Upload unconfirmed")).toBeInTheDocument();
      expect(pubList.queryByRole("button", { name: "Open Public Link for Draft upload" })).not.toBeInTheDocument();
    });

    describe("Shared Links", () => {
      const DAY_MS = 86_400_000;
      const iso = (offsetMs: number) => new Date(Date.now() + offsetMs).toISOString();
      const liveRow: SharedLinkSummary = {
        id: "share-live", filename: "report.pdf", size: 90_000,
        createdAt: iso(-DAY_MS), storedUntil: iso(3 * DAY_MS), deletedAt: null,
      };
      const expiredUncleanedRow: SharedLinkSummary = {
        id: "share-expired", filename: "old-photo.png", size: 12_000,
        createdAt: iso(-4 * DAY_MS), storedUntil: iso(-3_600_000), deletedAt: null,
      };
      const stoppedRow: SharedLinkSummary = {
        id: "share-stopped", filename: "contract.docx", size: 40_000,
        createdAt: iso(-2 * DAY_MS), storedUntil: iso(2 * DAY_MS), deletedAt: iso(-3_600_000),
      };
      const previousClipboard = Object.getOwnPropertyDescriptor(navigator, "clipboard");
      const writeText = vi.fn(async () => undefined);
      beforeEach(() => {
        Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
        vi.spyOn(notePublishingClient, "available").mockReturnValue(true);
        vi.spyOn(notePublishingClient, "settings").mockResolvedValue({ destination: null, publications: [] });
      });
      afterEach(() => {
        writeText.mockClear();
        if (previousClipboard) Object.defineProperty(navigator, "clipboard", previousClipboard);
        else Reflect.deleteProperty(navigator, "clipboard");
      });

      async function openPublishing() {
        render(<SettingsHarness initialSection="notes" />);
        return within(await screen.findByRole("region", { name: "Note publishing" }));
      }

      it("shows the sharing status and groups active and past links with the right actions", async () => {
        vi.spyOn(attachmentSharingClient, "status").mockResolvedValue({ state: "ready", message: null });
        vi.spyOn(attachmentSharingClient, "list").mockResolvedValue([liveRow, expiredUncleanedRow, stoppedRow]);
        const section = await openPublishing();

        expect(await section.findByText(/Share links are ready/)).toBeInTheDocument();
        expect(section.getByText("Ready")).toBeInTheDocument();
        const list = within(await section.findByRole("list", { name: "Shared Links" }));
        const items = list.getAllByRole("listitem");
        expect(items).toHaveLength(2);
        const liveItem = within(items[0]!);
        expect(liveItem.getByText("report.pdf")).toBeInTheDocument();
        expect(liveItem.getByText(/Expires /)).toBeInTheDocument();
        expect(liveItem.getByRole("button", { name: "Copy Link for report.pdf" })).toBeEnabled();
        expect(liveItem.getByRole("button", { name: "Stop Sharing report.pdf" })).toBeEnabled();
        // Expired but not yet cleaned up: stays in active list as stoppable, with no new link.
        const expiredItem = within(items[1]!);
        expect(expiredItem.getByText("old-photo.png")).toBeInTheDocument();
        expect(expiredItem.getByText("Expired")).toBeInTheDocument();
        expect(expiredItem.queryByRole("button", { name: "Copy Link for old-photo.png" })).not.toBeInTheDocument();
        expect(expiredItem.getByRole("button", { name: "Stop Sharing old-photo.png" })).toBeEnabled();

        // Stopped/cleaned-up links are grouped in the Past links disclosure with no actions.
        fireEvent.click(section.getByText("Past links (1)"));
        const pastList = within(section.getByRole("list", { name: "Past shared links" }));
        const pastItem = within(pastList.getByRole("listitem"));
        expect(pastItem.getByText("contract.docx")).toBeInTheDocument();
        expect(pastItem.getByText("Stopped")).toBeInTheDocument();
        expect(pastItem.queryByRole("button")).not.toBeInTheDocument();
      });

      it("shows the failed privacy-check message and badge as the sharing status", async () => {
        vi.spyOn(attachmentSharingClient, "status").mockResolvedValue({
          state: "failed",
          message: "Privacy check failed while checking that the test file is not public at the storage endpoint: the folder is public.",
        });
        vi.spyOn(attachmentSharingClient, "list").mockResolvedValue([]);
        const section = await openPublishing();
        expect(await section.findByText(/Privacy check failed while checking/)).toBeInTheDocument();
        expect(section.getByText("Check failed")).toBeInTheDocument();
        expect(section.queryByRole("list", { name: "Shared Links" })).not.toBeInTheDocument();
      });

      it("copies a fresh link for a live row and shows inline copied feedback", async () => {
        vi.spyOn(attachmentSharingClient, "status").mockResolvedValue({ state: "ready", message: null });
        vi.spyOn(attachmentSharingClient, "list").mockResolvedValue([liveRow]);
        const reissue = vi.spyOn(attachmentSharingClient, "reissue").mockResolvedValue({
          id: liveRow.id, filename: liveRow.filename, size: liveRow.size,
          url: "https://storage.example/shared/abc?expires=259200",
          linkExpiresAt: liveRow.storedUntil, storedUntil: liveRow.storedUntil,
        });
        const section = await openPublishing();

        const copyButton = await section.findByRole("button", { name: "Copy Link for report.pdf" });
        fireEvent.click(copyButton);

        await waitFor(() => expect(reissue).toHaveBeenCalledWith("share-live", null));
        expect(writeText).toHaveBeenCalledWith("https://storage.example/shared/abc?expires=259200");
        expect(await section.findByRole("status")).toHaveTextContent(/Link copied · expires/);
        expect(copyButton).toHaveTextContent("Copied");
      });

      it("stops sharing only after confirmation, then moves the row into Past links as stopped", async () => {
        vi.spyOn(attachmentSharingClient, "status").mockResolvedValue({ state: "ready", message: null });
        const list = vi.spyOn(attachmentSharingClient, "list")
          .mockResolvedValueOnce([liveRow])
          .mockResolvedValue([{ ...liveRow, deletedAt: iso(0) }]);
        const stop = vi.spyOn(attachmentSharingClient, "stop").mockResolvedValue(undefined);
        const section = await openPublishing();

        fireEvent.click(await section.findByRole("button", { name: "Stop Sharing report.pdf" }));
        const confirm = within(await section.findByRole("group", { name: "Stop sharing" }));
        expect(stop).not.toHaveBeenCalled();
        fireEvent.click(confirm.getByRole("button", { name: "Stop Sharing" }));

        await waitFor(() => expect(stop).toHaveBeenCalledWith("share-live"));
        await waitFor(() => expect(list).toHaveBeenCalledTimes(2));
        expect(section.queryByRole("list", { name: "Shared Links" })).not.toBeInTheDocument();
        expect(section.queryByRole("button", { name: "Copy Link for report.pdf" })).not.toBeInTheDocument();
        fireEvent.click(await section.findByText("Past links (1)"));
        const pastItem = within(within(section.getByRole("list", { name: "Past shared links" })).getByRole("listitem"));
        expect(pastItem.getByText("report.pdf")).toBeInTheDocument();
        expect(pastItem.getByText("Stopped")).toBeInTheDocument();
        expect(await section.findByRole("status")).toHaveTextContent("Stopped sharing report.pdf.");
      });

      it("shows the refusal when a destination change is blocked by stored shared copies", async () => {
        vi.spyOn(attachmentSharingClient, "status").mockResolvedValue({ state: "ready", message: null });
        vi.spyOn(attachmentSharingClient, "list").mockResolvedValue([liveRow]);
        vi.spyOn(notePublishingClient, "settings").mockResolvedValue({ destination: {
          storage: { endpoint: "https://storage.example.org", region: "auto", bucket: "sample-bucket", prefix: "pages", pathStyle: false },
          publicBaseUrl: "https://notes.example.org/pages",
        }, publications: [] });
        vi.spyOn(notePublishingClient, "saveDestination").mockRejectedValue(
          new Error("Stop sharing every shared file in Shared Links before changing the publishing destination."),
        );
        const section = await openPublishing();

        fireEvent.click(await section.findByRole("button", { name: "Edit Destination" }));
        fireEvent.change(section.getByLabelText("Access Key ID"), { target: { value: "sample-key" } });
        fireEvent.change(section.getByLabelText("Secret Access Key"), { target: { value: "sample-secret" } });
        fireEvent.click(section.getByRole("button", { name: "Save Publishing Destination" }));

        expect(await section.findByRole("alert")).toHaveTextContent(
          "Stop sharing every shared file in Shared Links before changing the publishing destination.",
        );
      });

      const savedDestination = {
        storage: { endpoint: "https://storage.example.org", region: "auto", bucket: "sample-bucket", prefix: "pages", pathStyle: false },
        publicBaseUrl: "https://notes.example.org/pages",
      };

      it("asks before changing the destination while shared copies are stored, and Cancel keeps the form", async () => {
        vi.spyOn(attachmentSharingClient, "status").mockResolvedValue({ state: "ready", message: null });
        const list = vi.spyOn(attachmentSharingClient, "list")
          .mockResolvedValueOnce([liveRow, expiredUncleanedRow])
          .mockResolvedValue([
            { ...liveRow, deletedAt: iso(0) },
            { ...expiredUncleanedRow, deletedAt: iso(0) },
          ]);
        vi.spyOn(notePublishingClient, "settings").mockResolvedValue({ destination: savedDestination, publications: [] });
        const changedDestination = {
          storage: { ...savedDestination.storage, bucket: "other-bucket" },
          publicBaseUrl: savedDestination.publicBaseUrl,
        };
        const save = vi.spyOn(notePublishingClient, "saveDestination").mockResolvedValue({ destination: changedDestination, publications: [] });
        const section = await openPublishing();

        fireEvent.click(await section.findByRole("button", { name: "Edit Destination" }));
        fireEvent.change(section.getByLabelText("Bucket"), { target: { value: "other-bucket" } });
        fireEvent.change(section.getByLabelText("Access Key ID"), { target: { value: "sample-key" } });
        fireEvent.change(section.getByLabelText("Secret Access Key"), { target: { value: "sample-secret" } });
        fireEvent.click(section.getByRole("button", { name: "Save Publishing Destination" }));

        const confirm = within(await section.findByRole("group", { name: "Change publishing destination" }));
        expect(confirm.getByText("Changing the destination stops 2 shared links.")).toBeInTheDocument();
        expect(confirm.getByText(/Anyone with those links can no longer download the files/)).toBeInTheDocument();
        expect(save).not.toHaveBeenCalled();

        fireEvent.click(confirm.getByRole("button", { name: "Cancel" }));
        expect(section.queryByRole("group", { name: "Change publishing destination" })).not.toBeInTheDocument();
        expect(section.getByLabelText("Bucket")).toHaveValue("other-bucket");
        expect(save).not.toHaveBeenCalled();

        fireEvent.click(section.getByRole("button", { name: "Save Publishing Destination" }));
        const confirmAgain = within(await section.findByRole("group", { name: "Change publishing destination" }));
        fireEvent.click(confirmAgain.getByRole("button", { name: "Stop Sharing and Change" }));

        await waitFor(() => expect(save).toHaveBeenCalledWith(changedDestination, { accessKeyId: "sample-key", secretAccessKey: "sample-secret", sessionToken: null }, true));
        expect(await section.findByRole("status")).toHaveTextContent("Publishing destination saved.");
        await waitFor(() => expect(list).toHaveBeenCalledTimes(2));
        expect(section.getByText("other-bucket/pages · storage.example.org")).toBeInTheDocument();
        fireEvent.click(await section.findByText("Past links (2)"));
        const pastItems = within(section.getByRole("list", { name: "Past shared links" })).getAllByRole("listitem");
        expect(within(pastItems[0]!).getByText("report.pdf")).toBeInTheDocument();
        expect(within(pastItems[0]!).getByText("Stopped")).toBeInTheDocument();
        expect(section.queryByRole("group", { name: "Change publishing destination" })).not.toBeInTheDocument();
      });

      it("saves a credential-only change without asking to stop shared links", async () => {
        vi.spyOn(attachmentSharingClient, "status").mockResolvedValue({ state: "ready", message: null });
        vi.spyOn(attachmentSharingClient, "list").mockResolvedValue([liveRow]);
        vi.spyOn(notePublishingClient, "settings").mockResolvedValue({ destination: savedDestination, publications: [] });
        const save = vi.spyOn(notePublishingClient, "saveDestination").mockResolvedValue({ destination: savedDestination, publications: [] });
        const section = await openPublishing();

        fireEvent.click(await section.findByRole("button", { name: "Edit Destination" }));
        fireEvent.change(section.getByLabelText("Access Key ID"), { target: { value: "sample-key" } });
        fireEvent.change(section.getByLabelText("Secret Access Key"), { target: { value: "sample-secret" } });
        fireEvent.click(section.getByRole("button", { name: "Save Publishing Destination" }));

        expect(await section.findByRole("status")).toHaveTextContent("Publishing destination saved.");
        expect(save).toHaveBeenCalledWith(savedDestination, { accessKeyId: "sample-key", secretAccessKey: "sample-secret", sessionToken: null }, false);
        expect(section.queryByRole("group", { name: "Change publishing destination" })).not.toBeInTheDocument();
      });

      it("changes the destination without asking when no shared copy is stored", async () => {
        vi.spyOn(attachmentSharingClient, "status").mockResolvedValue({ state: "ready", message: null });
        vi.spyOn(attachmentSharingClient, "list").mockResolvedValue([stoppedRow]);
        vi.spyOn(notePublishingClient, "settings").mockResolvedValue({ destination: savedDestination, publications: [] });
        const changedDestination = {
          storage: { ...savedDestination.storage, bucket: "other-bucket" },
          publicBaseUrl: savedDestination.publicBaseUrl,
        };
        const save = vi.spyOn(notePublishingClient, "saveDestination").mockResolvedValue({ destination: changedDestination, publications: [] });
        const section = await openPublishing();

        fireEvent.click(await section.findByRole("button", { name: "Edit Destination" }));
        fireEvent.change(section.getByLabelText("Bucket"), { target: { value: "other-bucket" } });
        fireEvent.change(section.getByLabelText("Access Key ID"), { target: { value: "sample-key" } });
        fireEvent.change(section.getByLabelText("Secret Access Key"), { target: { value: "sample-secret" } });
        fireEvent.click(section.getByRole("button", { name: "Save Publishing Destination" }));

        expect(await section.findByRole("status")).toHaveTextContent("Publishing destination saved.");
        expect(save).toHaveBeenCalledWith(changedDestination, { accessKeyId: "sample-key", secretAccessKey: "sample-secret", sessionToken: null }, false);
        expect(section.queryByRole("group", { name: "Change publishing destination" })).not.toBeInTheDocument();
      });
    });
  });

  describe("Import Markdown Folder", () => {
    async function openImport() {
      render(<SettingsHarness initialSection="notes" />);
      const dialog = await screen.findByRole("dialog", { name: "Settings" });
      return within(within(dialog).getByRole("region", { name: "Import notes" }));
    }
    const summary = { path: "/Users/me/Reflect", notes: 406, dailyNotes: 67, files: 44, alreadyHere: 2, problems: [{ file: "person/bethany.md~other device", reason: "A copy Reflect kept of conflicting edits." }] };

    // First in the file: React warns about invalid nesting once per page, so an earlier test would hide a regression here.
    it("lists unimportable files without nesting block elements inside a paragraph", async () => {
      const error = vi.spyOn(console, "error").mockImplementation(() => {});
      vi.spyOn(mailClient, "chooseNotesImportFolder").mockResolvedValue(summary);
      const section = await openImport();
      fireEvent.click(section.getByRole("button", { name: "Import Markdown Folder…" }));
      const confirm = within(await section.findByRole("group", { name: "Import notes" }));
      expect(confirm.getByText("person/bethany.md~other device")).toBeInTheDocument();
      expect(error.mock.calls.filter((call) => /descendant of <p>|cannot contain a nested/.test(String(call[0]) + String(call[1]) + String(call[2])))).toEqual([]);
    });

    it("shows what a folder holds and imports only after confirming, starting on Cancel", async () => {
      vi.spyOn(mailClient, "chooseNotesImportFolder").mockResolvedValue(summary);
      const run = vi.spyOn(mailClient, "importNotes").mockResolvedValue({ notes: 473, files: 44, problems: [] });
      const section = await openImport();
      const button = section.getByRole("button", { name: "Import Markdown Folder…" });
      expect(button).toHaveAccessibleDescription();
      fireEvent.click(button);
      const confirm = within(await section.findByRole("group", { name: "Import notes" }));
      expect(confirm.getByText("Import 473 notes from /Users/me/Reflect?")).toBeInTheDocument();
      expect(confirm.getByText(/406 notes, 67 daily notes, and 44 files\. 2 notes are already here/)).toBeInTheDocument();
      expect(confirm.getByText("1 file won’t be imported")).toBeInTheDocument();
      expect(confirm.getByText("person/bethany.md~other device")).toBeInTheDocument();
      await waitFor(() => expect(confirm.getByRole("button", { name: "Cancel" })).toHaveFocus());
      fireEvent.click(confirm.getByRole("button", { name: "Cancel" }));
      expect(run).not.toHaveBeenCalled();

      fireEvent.click(button);
      fireEvent.click(within(await section.findByRole("group", { name: "Import notes" })).getByRole("button", { name: "Import Notes" }));
      expect(await section.findByRole("status")).toHaveTextContent("Imported 473 notes and 44 files.");
      expect(run).toHaveBeenCalledTimes(1);
    });

    it("says when a folder has nothing new, and lists notes that couldn't be saved", async () => {
      const choose = vi.spyOn(mailClient, "chooseNotesImportFolder").mockResolvedValue({ ...summary, notes: 0, dailyNotes: 0, files: 0, alreadyHere: 473, problems: [] });
      vi.spyOn(mailClient, "importNotes").mockResolvedValue({ notes: 1, files: 0, problems: [{ file: "notes/Big.md", reason: "Notes have used all of their sync space." }] });
      const section = await openImport();
      fireEvent.click(section.getByRole("button", { name: "Import Markdown Folder…" }));
      expect(await section.findByRole("status")).toHaveTextContent("Every note in /Users/me/Reflect is already in Notes.");
      expect(section.queryByRole("group", { name: "Import notes" })).not.toBeInTheDocument();

      choose.mockResolvedValue({ ...summary, notes: 2, dailyNotes: 0, problems: [] });
      fireEvent.click(section.getByRole("button", { name: "Import Markdown Folder…" }));
      fireEvent.click(within(await section.findByRole("group", { name: "Import notes" })).getByRole("button", { name: "Import Notes" }));
      await waitFor(() => expect(section.getByRole("status")).toHaveTextContent("Imported 1 note."));
      expect(section.getByText("1 file wasn’t imported")).toBeInTheDocument();
      expect(section.getByText("notes/Big.md")).toBeInTheDocument();
    });

    it("does nothing when the picker is cancelled, and shows why a folder couldn't be read", async () => {
      const choose = vi.spyOn(mailClient, "chooseNotesImportFolder").mockResolvedValue(null);
      const section = await openImport();
      fireEvent.click(section.getByRole("button", { name: "Import Markdown Folder…" }));
      await waitFor(() => expect(choose).toHaveBeenCalled());
      expect(section.queryByRole("group")).not.toBeInTheDocument();
      expect(section.queryByRole("status")).not.toBeInTheDocument();
      choose.mockRejectedValue(new Error("This folder holds more than 20000 files. Choose the folder that holds your notes."));
      fireEvent.click(section.getByRole("button", { name: "Import Markdown Folder…" }));
      expect(await section.findByRole("alert")).toHaveTextContent("more than 20000 files");
    });
  });

  describe("Export to Markdown Folder", () => {
    async function openNotes() {
      render(<SettingsHarness initialSection="notes" />);
      const dialog = await screen.findByRole("dialog", { name: "Settings" });
      return within(within(dialog).getByRole("region", { name: "Export notes" }));
    }

    it("exports straight away to an empty folder and says where", async () => {
      vi.spyOn(mailClient, "chooseNotesExportFolder").mockResolvedValue({ path: "/Users/me/Notes", state: "empty" });
      const exportNotes = vi.spyOn(mailClient, "exportNotes").mockResolvedValue({ path: "/Users/me/Notes", notes: 12, attachments: 0, missingAttachments: 0 });
      const section = await openNotes();
      const button = section.getByRole("button", { name: "Export to Markdown Folder…" });
      expect(button).toHaveAccessibleDescription();
      fireEvent.click(button);
      expect(await section.findByRole("status")).toHaveTextContent("Exported 12 notes to /Users/me/Notes.");
      expect(exportNotes).toHaveBeenCalledWith(false);
    });

    it("asks before replacing an earlier export, starting on Cancel", async () => {
      vi.spyOn(mailClient, "chooseNotesExportFolder").mockResolvedValue({ path: "/Users/me/Notes", state: "earlierExport" });
      const exportNotes = vi.spyOn(mailClient, "exportNotes").mockResolvedValue({ path: "/Users/me/Notes", notes: 1, attachments: 0, missingAttachments: 0 });
      const section = await openNotes();
      fireEvent.click(section.getByRole("button", { name: "Export to Markdown Folder…" }));
      const confirm = within(await section.findByRole("group", { name: "Replace earlier export" }));
      expect(confirm.getByText("Replace the earlier export in /Users/me/Notes?")).toBeInTheDocument();
      await waitFor(() => expect(confirm.getByRole("button", { name: "Cancel" })).toHaveFocus());
      fireEvent.click(confirm.getByRole("button", { name: "Cancel" }));
      expect(exportNotes).not.toHaveBeenCalled();

      fireEvent.click(section.getByRole("button", { name: "Export to Markdown Folder…" }));
      fireEvent.click(within(await section.findByRole("group", { name: "Replace earlier export" })).getByRole("button", { name: "Replace Export" }));
      await waitFor(() => expect(exportNotes).toHaveBeenCalledWith(true));
      expect(await section.findByRole("status")).toHaveTextContent("Exported 1 note to");
    });

    it("refuses a folder holding other files, and does nothing when the picker is cancelled", async () => {
      const choose = vi.spyOn(mailClient, "chooseNotesExportFolder").mockResolvedValue({ path: "/Users/me/Documents", state: "inUse" });
      const exportNotes = vi.spyOn(mailClient, "exportNotes");
      const section = await openNotes();
      fireEvent.click(section.getByRole("button", { name: "Export to Markdown Folder…" }));
      expect(await section.findByRole("alert")).toHaveTextContent("already holds other files");
      choose.mockResolvedValue(null);
      fireEvent.click(section.getByRole("button", { name: "Export to Markdown Folder…" }));
      await waitFor(() => expect(section.queryByRole("alert")).not.toBeInTheDocument());
      expect(exportNotes).not.toHaveBeenCalled();
    });

    it("counts the files it wrote and the ones this device doesn't have yet", async () => {
      vi.spyOn(mailClient, "chooseNotesExportFolder").mockResolvedValue({ path: "/Users/me/Notes", state: "empty" });
      const exportNotes = vi.spyOn(mailClient, "exportNotes").mockResolvedValue({ path: "/Users/me/Notes", notes: 3, attachments: 2, missingAttachments: 1 });
      const section = await openNotes();
      fireEvent.click(section.getByRole("button", { name: "Export to Markdown Folder…" }));
      expect(await section.findByRole("status")).toHaveTextContent("Exported 3 notes and 2 files to /Users/me/Notes. 1 file hasn't reached this device yet, so it was left out.");
      exportNotes.mockResolvedValue({ path: "/Users/me/Notes", notes: 1, attachments: 0, missingAttachments: 2 });
      fireEvent.click(section.getByRole("button", { name: "Export to Markdown Folder…" }));
      await waitFor(() => expect(section.getByRole("status")).toHaveTextContent("Exported 1 note to /Users/me/Notes. 2 files haven't reached this device yet, so they were left out."));
    });

    it("shows a failed export's reason", async () => {
      vi.spyOn(mailClient, "chooseNotesExportFolder").mockResolvedValue({ path: "/x", state: "empty" });
      vi.spyOn(mailClient, "exportNotes").mockRejectedValue(new Error("The folder's “notes” is a link or a file, so the export won't write there."));
      const section = await openNotes();
      fireEvent.click(section.getByRole("button", { name: "Export to Markdown Folder…" }));
      expect(await section.findByRole("alert")).toHaveTextContent("is a link or a file");
    });
  });

  it("shows how much of their sync space notes use", async () => {
    vi.spyOn(mailClient, "notesStorage").mockResolvedValue({ usedBytes: 1536, limitBytes: 3 * 1024 * 1024, attachmentCount: 0, attachmentBytes: 0 });
    render(<SettingsHarness initialSection="notes" />);
    const dialog = await screen.findByRole("dialog", { name: "Settings" });
    const region = await within(dialog).findByRole("region", { name: "Notes storage" });
    expect(region).toHaveTextContent("Notes use 2 KB of the 3.0 MB");
    expect(region).not.toHaveTextContent("files");
  });

  it("counts attached files apart from the notes' sync space", async () => {
    vi.spyOn(mailClient, "notesStorage").mockResolvedValue({ usedBytes: 1536, limitBytes: 3 * 1024 * 1024, attachmentCount: 4, attachmentBytes: 5 * 1024 * 1024 });
    render(<SettingsHarness initialSection="notes" />);
    const dialog = await screen.findByRole("dialog", { name: "Settings" });
    expect(await within(dialog).findByRole("region", { name: "Notes storage" })).toHaveTextContent("Their 4 files take 5.0 MB more.");
  });
});
