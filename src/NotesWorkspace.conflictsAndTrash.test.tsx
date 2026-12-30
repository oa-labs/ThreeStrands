import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { mailClient } from "./data/client";
import { NotesWorkspace } from "./NotesWorkspace";
import type { Note } from "./domain";
import { todayTarget, writeLastNoteTarget } from "./noteDrafts";
import { replicatedSyncConflicts, replicatedSyncDeviceRoster, replicatedSyncResolveConflict, type FrontierConflict } from "./replicatedSync";
import { noteList, restoreClipboard, shortcuts, uniqueTitle } from "./test/notesWorkspaceHarness";
import { runWorkspaceCommand, workspaceCommandAvailable } from "./workspaceCommands";
import { CommandPalette } from "./AppChrome";
import { commandContext } from "./test/commandContext";

vi.mock("./refreshSyncedData", () => ({ refreshSyncedData: vi.fn(async () => {}) }));

// The editor has its own tests; here a text box stands in for it.
vi.mock("./NoteEditor", () => import("./test/NoteEditorStub"));
vi.mock("./replicatedSync", async (original) => ({
  ...await original<typeof import("./replicatedSync")>(),
  replicatedSyncConflicts: vi.fn(async () => []),
  replicatedSyncDeviceRoster: vi.fn(async () => []),
  replicatedSyncResolveConflict: vi.fn(async () => {}),
}));

describe("Notes workspace", () => {
  afterEach(() => { cleanup(); vi.restoreAllMocks(); restoreClipboard(); vi.mocked(replicatedSyncConflicts).mockResolvedValue([]); localStorage.clear(); sessionStorage.clear(); });

  describe("Trash", () => {
    it("moves the open note to Trash with # and opens the next note", async () => {
      const kept = await mailClient.createNote(uniqueTitle("Kept"), "stays");
      const doomed = await mailClient.createNote(uniqueTitle("Doomed"), "goes");
      await mailClient.recordNoteVisit(kept.id);
      await mailClient.recordNoteVisit(doomed.id);
      writeLastNoteTarget({ kind: "note", id: doomed.id });
      shortcuts();
      render(<NotesWorkspace />);
      expect(await screen.findByRole("textbox", { name: "Title" })).toHaveValue(doomed.title);
      fireEvent.keyDown(document.body, { key: "#", shiftKey: true, code: "Digit3" });
      await waitFor(() => expect(noteList().queryByRole("button", { name: new RegExp(doomed.title) })).not.toBeInTheDocument());
      await waitFor(() => expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue(kept.title));
      expect((await mailClient.getNote(doomed.id))?.trashed).toBe(true);
      expect(screen.getByRole("button", { name: /^Trash/ })).toHaveTextContent(/\d/);
    });

    it("keeps Today open when its note goes to Trash, and leaves the day empty once deleted", async () => {
      const today = todayTarget();
      await mailClient.saveDailyNote(today.date, "written today", (await mailClient.getDailyNote(today.date))?.updatedAt ?? null);
      shortcuts();
      render(<NotesWorkspace />);
      await waitFor(() => expect(screen.getByRole("textbox", { name: "Note text" })).toHaveValue("written today"));
      fireEvent.click(screen.getByRole("button", { name: /Move to Trash/ }));
      const banner = within(await screen.findByRole("region", { name: "Note in Trash" }));
      expect(screen.getByRole("button", { name: /^Today/ })).toHaveAttribute("aria-current", "true");
      fireEvent.click(banner.getByRole("button", { name: "Delete Permanently" }));
      fireEvent.click(within(banner.getByRole("group", { name: "Delete note permanently" })).getByRole("button", { name: "Delete Permanently" }));
      await waitFor(() => expect(screen.getByRole("textbox", { name: "Note text" })).toHaveValue(""));
      expect(screen.queryByRole("region", { name: "Note in Trash" })).not.toBeInTheDocument();
      expect(screen.getByRole("textbox", { name: "Note text" })).not.toHaveAttribute("readonly");
    });

    it("lists trashed notes, opens them read-only, and restores them", async () => {
      const note = await mailClient.createNote(uniqueTitle("Restorable"), "kept text");
      await mailClient.trashNote(note.id);
      render(<NotesWorkspace />);
      fireEvent.click(await screen.findByRole("button", { name: /^Trash/ }));
      const trash = within(await screen.findByRole("list", { name: "Trash" }));
      fireEvent.click(await trash.findByRole("button", { name: new RegExp(note.title) }));
      const banner = await screen.findByRole("region", { name: "Note in Trash" });
      expect(screen.getByRole("textbox", { name: "Note text" })).toHaveAttribute("readonly");
      expect(screen.getByRole("textbox", { name: "Title" })).toHaveAttribute("readonly");
      expect(screen.queryByRole("button", { name: /Move to Trash/ })).not.toBeInTheDocument();
      expect(screen.queryByRole("button", { name: "Link to…" })).not.toBeInTheDocument();
      expect(workspaceCommandAvailable("notes.star", "notes")).toBe(false);
      expect(workspaceCommandAvailable("notes.trash", "notes")).toBe(false);
      expect(workspaceCommandAvailable("notes.link", "notes")).toBe(false);
      expect(workspaceCommandAvailable("notes.write", "notes")).toBe(false);
      const palette = render(<CommandPalette context={commandContext({ focusedPane: "notes" })} execute={vi.fn()} onClose={vi.fn()} />);
      expect(palette.getByRole("button", { name: /Star or Unstar Note/ })).toBeDisabled();
      expect(palette.getByRole("button", { name: /Move Note to Trash/ })).toBeDisabled();
      expect(palette.getByRole("button", { name: /Link to Conversation, Task, or Event/ })).toBeDisabled();
      palette.unmount();
      act(() => runWorkspaceCommand("notes.write", "notes"));
      await act(() => new Promise(requestAnimationFrame));
      expect(screen.getByRole("textbox", { name: "Note text" })).not.toHaveFocus();

      fireEvent.click(within(banner).getByRole("button", { name: "Restore" }));
      await waitFor(() => expect(screen.queryByRole("region", { name: "Note in Trash" })).not.toBeInTheDocument());
      await waitFor(() => expect(workspaceCommandAvailable("notes.star", "notes")).toBe(true));
      expect(workspaceCommandAvailable("notes.trash", "notes")).toBe(true);
      expect(workspaceCommandAvailable("notes.link", "notes")).toBe(true);
      expect(workspaceCommandAvailable("notes.write", "notes")).toBe(true);
      expect(screen.getByRole("textbox", { name: "Note text" })).not.toHaveAttribute("readonly");
      expect((await mailClient.getNote(note.id))?.trashed).toBe(false);
      expect(trash.queryByRole("button", { name: new RegExp(note.title) })).not.toBeInTheDocument();
      fireEvent.click(screen.getByRole("button", { name: "Back to Notes" }));
      expect(noteList().getByRole("button", { name: new RegExp(note.title) })).toBeInTheDocument();
    });

    it("explains a refused restore", async () => {
      const note = await mailClient.createNote(uniqueTitle("Twice"), "");
      await mailClient.trashNote(note.id);
      await mailClient.createNote(note.title, "");
      writeLastNoteTarget({ kind: "note", id: note.id });
      render(<NotesWorkspace />);
      fireEvent.click(within(await screen.findByRole("region", { name: "Note in Trash" })).getByRole("button", { name: "Restore" }));
      expect(await screen.findByRole("alert")).toHaveTextContent("Rename that note");
      expect((await mailClient.getNote(note.id))?.trashed).toBe(true);
    });

    it("deletes permanently only after confirming, starting on Cancel", async () => {
      const note = await mailClient.createNote(uniqueTitle("Forever"), "");
      await mailClient.trashNote(note.id);
      writeLastNoteTarget({ kind: "note", id: note.id });
      const remove = vi.spyOn(mailClient, "deleteNote");
      render(<NotesWorkspace />);
      const banner = await screen.findByRole("region", { name: "Note in Trash" });
      fireEvent.click(within(banner).getByRole("button", { name: "Delete Permanently" }));
      const confirm = within(banner).getByRole("group", { name: "Delete note permanently" });
      expect(within(confirm).getByRole("button", { name: "Cancel" })).toHaveFocus();
      fireEvent.click(within(confirm).getByRole("button", { name: "Cancel" }));
      expect(remove).not.toHaveBeenCalled();

      fireEvent.click(within(banner).getByRole("button", { name: "Delete Permanently" }));
      fireEvent.click(within(within(banner).getByRole("group", { name: "Delete note permanently" })).getByRole("button", { name: "Delete Permanently" }));
      await waitFor(() => expect(remove).toHaveBeenCalledWith(note.id));
      expect(await mailClient.getNote(note.id)).toBeNull();
      await waitFor(() => expect(screen.getByRole("button", { name: /^Today/ })).toHaveAttribute("aria-current", "true"));
    });
  });

  describe("conflicts", () => {
    const candidates = (values: [string, unknown][]) => values.map(([deviceId, value], index) => ({ operationId: `${deviceId}:${index + 1}`, deviceId, value }));
    const conflictOn = (id: string, field: string, values: [string, unknown][]): FrontierConflict => ({ entityType: "note", entityId: id, field, candidates: candidates(values) });

    async function conflictedNote() {
      return conflictedNoteFor(await mailClient.createNote(uniqueTitle("Shared plan"), "line one\nmine"));
    }

    async function conflictedNoteFor(note: Note) {
      await mailClient.recordNoteVisit(note.id);
      const conflicts = [conflictOn(note.id, "body", [["self", "line one\nmine"], ["laptop", "line one\ntheirs"]])];
      vi.mocked(replicatedSyncConflicts).mockResolvedValue(conflicts);
      vi.mocked(replicatedSyncDeviceRoster).mockResolvedValue([
        { deviceId: "self", status: "active", isSelf: true, label: null },
        { deviceId: "laptop", status: "active", isSelf: false, label: "Work laptop" },
      ]);
      writeLastNoteTarget({ kind: "note", id: note.id });
      render(<NotesWorkspace />);
      const banner = await screen.findByRole("region", { name: "Note conflict" });
      return { note, conflicts, banner: within(banner) };
    }

    it("names the other device, marks the note, compares, and keeps the note read-only", async () => {
      const { note, banner } = await conflictedNote();
      await waitFor(() => expect(screen.getByRole("region", { name: "Note conflict" })).toHaveTextContent("Work laptop"));
      expect(noteList().getByRole("button", { name: new RegExp(note.title) })).toHaveTextContent("Changed on two devices");
      expect(screen.getByRole("textbox", { name: "Note text" })).toHaveAttribute("readonly");
      expect(screen.getByRole("textbox", { name: "Title" })).toHaveAttribute("readonly");

      expect(banner.getByRole("region", { name: "Changed passages in the shown version" })).toHaveTextContent("mine");
      expect(banner.getByRole("region", { name: "Changed passages from Work laptop" })).toHaveTextContent("theirs");
      expect(banner.getByRole("button", { name: "Hide Comparison" })).toHaveAttribute("aria-expanded", "true");
      expect(workspaceCommandAvailable("notes.star", "notes")).toBe(false);
      expect(workspaceCommandAvailable("notes.trash", "notes")).toBe(false);
      expect(workspaceCommandAvailable("notes.link", "notes")).toBe(false);
      expect(workspaceCommandAvailable("notes.write", "notes")).toBe(false);
      expect(screen.getByRole("button", { name: /Move to Trash/ })).toBeDisabled();
    });

    it("offers star choices when unstar discovers a conflict, and keeps the note open and editable", async () => {
      const note = await mailClient.createNote(uniqueTitle("Garden plan"), "Plant peas");
      await mailClient.setNoteStarred(note.id, true);
      const starConflict = conflictOn(note.id, "starred", [["self", true], ["laptop", false]]);
      const setStarred = vi.spyOn(mailClient, "setNoteStarred").mockImplementationOnce(async () => {
        vi.mocked(replicatedSyncConflicts).mockResolvedValue([starConflict]);
        throw new Error("This note was also changed on another device. Choose which version to keep before editing it.");
      });
      const resolve = vi.mocked(replicatedSyncResolveConflict);
      resolve.mockImplementationOnce(async () => {
        await mailClient.setNoteStarred(note.id, false);
        vi.mocked(replicatedSyncConflicts).mockResolvedValue([]);
      });

      render(<NotesWorkspace request={{ kind: "note", id: 1, noteId: note.id }} />);
      fireEvent.click(await screen.findByRole("button", { name: "Unstar Note" }));

      const banner = within(await screen.findByRole("region", { name: "Note star conflict" }));
      expect(setStarred).toHaveBeenCalledWith(note.id, false);
      expect(banner.getByRole("button", { name: "Keep Starred" })).toBeEnabled();
      expect(screen.getByRole("textbox", { name: "Title" })).not.toHaveAttribute("readonly");
      expect(screen.getByRole("textbox", { name: "Note text" })).not.toHaveAttribute("readonly");
      expect(screen.queryByText(/Choose which version to keep before editing it/)).not.toBeInTheDocument();
      expect(workspaceCommandAvailable("notes.star", "notes")).toBe(false);
      expect(workspaceCommandAvailable("notes.trash", "notes")).toBe(true);
      expect(workspaceCommandAvailable("notes.link", "notes")).toBe(true);
      fireEvent.click(banner.getByRole("button", { name: "Keep Unstarred" }));

      await waitFor(() => expect(screen.getByRole("button", { name: "Star Note" })).toBeEnabled());
      await waitFor(() => expect(workspaceCommandAvailable("notes.star", "notes")).toBe(true));
      expect(resolve).toHaveBeenCalledWith(starConflict, starConflict.candidates[1]);
      expect(screen.queryByRole("region", { name: "Note star conflict" })).not.toBeInTheDocument();
      expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue(note.title);
      expect(screen.getByRole("textbox", { name: "Note text" })).toHaveValue(note.body);
    });

    it("disables Star and Trash on an unwritten daily note while keeping Link and Edit available", async () => {
      writeLastNoteTarget({ kind: "daily", date: "2031-12-30" });
      render(<NotesWorkspace />);
      const body = await screen.findByRole("textbox", { name: "Note text" });
      await waitFor(() => expect(workspaceCommandAvailable("notes.link", "notes")).toBe(true));
      expect(workspaceCommandAvailable("notes.write", "notes")).toBe(true);
      expect(workspaceCommandAvailable("notes.star", "notes")).toBe(false);
      expect(workspaceCommandAvailable("notes.trash", "notes")).toBe(false);
      fireEvent.change(body, { target: { value: "Started writing" } });
      await waitFor(() => expect(workspaceCommandAvailable("notes.star", "notes")).toBe(true));
      expect(workspaceCommandAvailable("notes.trash", "notes")).toBe(true);
    });

    it("keeps the other version by choosing its value for each field", async () => {
      const { conflicts, banner } = await conflictedNote();
      fireEvent.click(banner.getByRole("button", { name: "Use Other Version" }));
      await waitFor(() => expect(replicatedSyncResolveConflict).toHaveBeenCalledWith(conflicts[0], conflicts[0]!.candidates[1]));
    });

    it("keeps both by saving the other version as its own note first", async () => {
      const { note, conflicts, banner } = await conflictedNote();
      await waitFor(() => expect(screen.getByRole("region", { name: "Note conflict" })).toHaveTextContent("Work laptop"));
      const create = vi.spyOn(mailClient, "createNote");
      fireEvent.click(banner.getByRole("button", { name: "Save Other Version as a Copy" }));
      await waitFor(() => expect(replicatedSyncResolveConflict).toHaveBeenCalledWith(conflicts[0], conflicts[0]!.candidates[0]));
      expect(create).toHaveBeenCalledWith(`${note.title} (from Work laptop)`, "line one\ntheirs");
      expect(create.mock.invocationCallOrder[0]).toBeLessThan(vi.mocked(replicatedSyncResolveConflict).mock.invocationCallOrder.at(-1)!);
    });

    it("keeps both with a long title shortened to fit, and a name in use numbered", async () => {
      const long = "Quarterly planning ".repeat(11).trim().slice(0, 200);
      const note = await mailClient.createNote(long, "line one\nmine");
      const { conflicts } = await conflictedNoteFor(note);
      await waitFor(() => expect(screen.getByRole("region", { name: "Note conflict" })).toHaveTextContent("Work laptop"));
      const taken = await mailClient.createNote(`${long.slice(0, 200 - " (from Work laptop)".length).trimEnd()} (from Work laptop)`, "");
      const create = vi.spyOn(mailClient, "createNote");
      fireEvent.click(within(screen.getByRole("region", { name: "Note conflict" })).getByRole("button", { name: "Save Other Version as a Copy" }));
      await waitFor(() => expect(replicatedSyncResolveConflict).toHaveBeenCalledWith(conflicts[0], conflicts[0]!.candidates[0]));
      expect(create).toHaveBeenCalledTimes(1);
      const [name] = create.mock.calls[0]!;
      expect(name).not.toBe(taken.title);
      expect([...name]).toHaveLength(200);
      expect(name.endsWith(" (from Work laptop) 2")).toBe(true);
    });

    it("finishes Keep Both on a second try without making another copy", async () => {
      const { conflicts, banner } = await conflictedNote();
      await waitFor(() => expect(screen.getByRole("region", { name: "Note conflict" })).toHaveTextContent("Work laptop"));
      const create = vi.spyOn(mailClient, "createNote");
      vi.mocked(replicatedSyncResolveConflict).mockRejectedValueOnce(new Error("Sync is busy"));
      fireEvent.click(banner.getByRole("button", { name: "Save Other Version as a Copy" }));
      expect(await banner.findByRole("alert")).toHaveTextContent("Sync is busy");
      fireEvent.click(banner.getByRole("button", { name: "Save Other Version as a Copy" }));
      await waitFor(() => expect(vi.mocked(replicatedSyncResolveConflict).mock.calls.filter(([conflict]) => conflict === conflicts[0])).toHaveLength(2));
      expect(create).toHaveBeenCalledTimes(1);
      expect(banner.queryByRole("alert")).not.toBeInTheDocument();
    });

    it("shows a transient Conflicts tab including notes absent from recent and hides it once cleared", async () => {
      const first = await mailClient.createNote(uniqueTitle("First conflict"), "mine one");
      const second = await mailClient.createNote(uniqueTitle("Second conflict"), "mine two");
      vi.spyOn(mailClient, "listRecentNotes").mockResolvedValue([
        { id: first.id, title: first.title, dailyDate: null, preview: "mine one", updatedAt: first.updatedAt, visitedAt: null, trashedAt: null },
      ]);
      const c1 = conflictOn(first.id, "body", [["self", "mine one"], ["laptop", "theirs one"]]);
      const c2 = conflictOn(second.id, "body", [["self", "mine two"], ["laptop", "theirs two"]]);
      vi.mocked(replicatedSyncConflicts).mockResolvedValue([c1, c2]);
      vi.mocked(replicatedSyncDeviceRoster).mockResolvedValue([
        { deviceId: "self", status: "active", isSelf: true, label: null },
        { deviceId: "laptop", status: "active", isSelf: false, label: "Work laptop" },
      ]);

      render(<NotesWorkspace request={{ kind: "note", noteId: first.id, view: "conflicts", returnToSyncSettings: true, id: 1 }} />);

      const tab = await screen.findByRole("tab", { name: "Conflicts (2)" });
      expect(tab).toHaveAttribute("aria-selected", "true");
      const conflictList = within(screen.getByRole("list", { name: "Conflicted notes" }));
      expect(await conflictList.findByRole("button", { name: new RegExp(first.title) })).toBeInTheDocument();
      expect(await conflictList.findByRole("button", { name: new RegExp(second.title) })).toBeInTheDocument();

      vi.mocked(replicatedSyncConflicts).mockResolvedValue([]);
      fireEvent.click(within(await screen.findByRole("region", { name: "Note conflict" })).getByRole("button", { name: "Keep Shown Version" }));
      await waitFor(() => expect(screen.queryByRole("tab", { name: /Conflicts/ })).not.toBeInTheDocument());
    });

    it("auto-advances to the next conflicted note and offers Back to Replicated Sync on notice", async () => {
      const first = await mailClient.createNote(uniqueTitle("Queue one"), "one mine");
      const second = await mailClient.createNote(uniqueTitle("Queue two"), "two mine");
      const c1 = conflictOn(first.id, "body", [["self", "one mine"], ["laptop", "one theirs"]]);
      const c2 = conflictOn(second.id, "body", [["self", "two mine"], ["laptop", "two theirs"]]);
      vi.mocked(replicatedSyncConflicts).mockResolvedValue([c1, c2]);
      vi.mocked(replicatedSyncDeviceRoster).mockResolvedValue([
        { deviceId: "self", status: "active", isSelf: true, label: null },
        { deviceId: "laptop", status: "active", isSelf: false, label: "Work laptop" },
      ]);
      const onNotice = vi.fn();
      const onOpenSyncSettings = vi.fn();

      render(<NotesWorkspace
        request={{ kind: "note", noteId: first.id, view: "conflicts", returnToSyncSettings: true, id: 1 }}
        onNotice={onNotice}
        onOpenSyncSettings={onOpenSyncSettings}
      />);

      const banner = await screen.findByRole("region", { name: "Note conflict" });
      expect(within(banner).getByText("1 of 2 conflicted notes")).toBeInTheDocument();

      vi.mocked(replicatedSyncConflicts).mockResolvedValue([c2]);
      fireEvent.click(within(banner).getByRole("button", { name: "Keep Shown Version" }));

      await waitFor(() => expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue(second.title));
      expect(onNotice).toHaveBeenCalledWith(expect.objectContaining({
        message: `Resolved “${first.title}” — 1 note conflict remaining`,
        action: { label: "Back to Replicated Sync", run: onOpenSyncSettings },
      }));
      expect(screen.getByRole("tab", { name: "Conflicts (1)" })).toHaveAttribute("aria-selected", "true");
    });

    it("stays on the last resolved note and reports remaining non-note conflicts", async () => {
      const only = await mailClient.createNote(uniqueTitle("Last note"), "mine");
      const noteConflict = conflictOn(only.id, "body", [["self", "mine"], ["laptop", "theirs"]]);
      const otherConflict: FrontierConflict = {
        entityType: "calendar_account",
        entityId: "work@example.com",
        field: "sortOrder",
        candidates: [{ operationId: "a:1", deviceId: "self", value: 0 }, { operationId: "b:1", deviceId: "laptop", value: 1 }],
      };
      vi.mocked(replicatedSyncConflicts).mockResolvedValue([noteConflict, otherConflict]);
      vi.mocked(replicatedSyncDeviceRoster).mockResolvedValue([
        { deviceId: "self", status: "active", isSelf: true, label: null },
        { deviceId: "laptop", status: "active", isSelf: false, label: "Work laptop" },
      ]);
      const onNotice = vi.fn();
      const onOpenSyncSettings = vi.fn();

      render(<NotesWorkspace
        request={{ kind: "note", noteId: only.id, view: "conflicts", returnToSyncSettings: true, id: 1 }}
        onNotice={onNotice}
        onOpenSyncSettings={onOpenSyncSettings}
      />);

      vi.mocked(replicatedSyncConflicts).mockResolvedValue([otherConflict]);
      fireEvent.click(within(await screen.findByRole("region", { name: "Note conflict" })).getByRole("button", { name: "Keep Shown Version" }));

      await waitFor(() => expect(onNotice).toHaveBeenCalledWith(expect.objectContaining({
        message: "All note conflicts resolved — 1 other conflict remaining",
        action: { label: "Back to Replicated Sync", run: onOpenSyncSettings },
      })));
      expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue(only.title);
      expect(screen.getByRole("list", { name: "Notes" })).toBeInTheDocument();
      expect(screen.queryByRole("tab", { name: /Conflicts/ })).not.toBeInTheDocument();
    });

    it("keeps the same note open when resolving its body leaves a star conflict on that note", async () => {
      const first = await mailClient.createNote(uniqueTitle("Two conflicts"), "mine");
      const second = await mailClient.createNote(uniqueTitle("Other note"), "other");
      const bodyC = conflictOn(first.id, "body", [["self", "mine"], ["laptop", "theirs"]]);
      const starC = conflictOn(first.id, "starred", [["self", true], ["laptop", false]]);
      const otherC = conflictOn(second.id, "body", [["self", "other"], ["laptop", "alt"]]);
      vi.mocked(replicatedSyncConflicts).mockResolvedValue([bodyC, starC, otherC]);
      vi.mocked(replicatedSyncDeviceRoster).mockResolvedValue([
        { deviceId: "self", status: "active", isSelf: true, label: null },
        { deviceId: "laptop", status: "active", isSelf: false, label: "Work laptop" },
      ]);
      const onNotice = vi.fn();

      render(<NotesWorkspace
        request={{ kind: "note", noteId: first.id, view: "conflicts", returnToSyncSettings: true, id: 1 }}
        onNotice={onNotice}
      />);

      vi.mocked(replicatedSyncConflicts).mockResolvedValue([starC, otherC]);
      fireEvent.click(within(await screen.findByRole("region", { name: "Note conflict" })).getByRole("button", { name: "Keep Shown Version" }));

      await waitFor(() => expect(screen.queryByRole("region", { name: "Note conflict" })).not.toBeInTheDocument());
      expect(screen.getByRole("region", { name: "Note star conflict" })).toBeInTheDocument();
      expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue(first.title);
      expect(onNotice).not.toHaveBeenCalled();
    });
  });

  it("opens a note asked for from elsewhere, even from Trash view", async () => {
    const note = await mailClient.createNote(uniqueTitle("Linked"), "");
    const { rerender } = render(<NotesWorkspace request={null} />);
    fireEvent.click(await screen.findByRole("button", { name: /^Trash/ }));
    rerender(<NotesWorkspace request={{ kind: "note", noteId: note.id, id: 1 }} />);
    expect(await screen.findByRole("textbox", { name: "Title" })).toHaveValue(note.title);
    expect(screen.getByRole("list", { name: "Notes" })).toBeInTheDocument();
  });
});
