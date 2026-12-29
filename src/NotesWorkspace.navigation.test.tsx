import { StrictMode } from "react";
import { useWorkspaces } from "./useWorkspaces";
import { useCalendarAccounts } from "./useCalendarAccounts";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { mailClient } from "./data/client";
import { NOTE_VISIT_DELAY_MS, NotesWorkspace } from "./NotesWorkspace";
import { lastEditorProps } from "./test/NoteEditorStub";
import { formatDateTime, formatTimeOrDate } from "./dateFormatting";
import type { ScheduleEvent } from "./domain";
import { todayTarget, writeLastNoteTarget } from "./noteDrafts";
import { readNoteScrollPositions, saveNoteScrollPosition } from "./noteScrollPositions";
import { markdownEntityLink } from "./noteEntities";
import { replicatedSyncConflicts } from "./replicatedSync";
import { noteList, restoreClipboard, searchInput, shortcuts, uniqueTitle } from "./test/notesWorkspaceHarness";
import { runWorkspaceCommand } from "./workspaceCommands";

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

  it("opens meeting preparation beside the editor after saving typing, and closes back to note details", async () => {
    const reference = { version: 1 as const, kind: "event" as const, id: "prep-event", account: "calendar@example.org", calendar: "work" };
    const note = await mailClient.createNote(uniqueTitle("Meeting preparation"), markdownEntityLink("Team sync", reference));
    const event: ScheduleEvent = { id: "prep-event", accountId: "calendar@example.org", calendarId: "work", title: "Team sync", allDay: false, start: "2026-11-17T09:00:00Z", end: "2026-11-17T10:00:00Z" };
    const resolve = vi.spyOn(mailClient, "resolveNoteEvent").mockResolvedValue(event);
    const preparation = vi.fn((event: ScheduleEvent, close: () => void) => <section aria-label="Meeting preparation"><p>{event.title}</p><button onClick={close}>Close preparation</button></section>);
    const visibility = vi.fn();
    render(<NotesWorkspace request={{ kind: "note", id: 1, noteId: note.id }} renderMeetingPreparation={preparation} onPreparationVisibilityChange={visibility} />);
    const prepare = await screen.findByRole("button", { name: "Prepare Meeting: Team sync" });
    prepare.focus();
    fireEvent.change(screen.getByRole("textbox", { name: "Note text" }), { target: { value: `${note.body}\nMy preparation notes` } });
    fireEvent.click(prepare);
    const panel = await screen.findByRole("region", { name: "Meeting preparation" });
    expect(screen.getByRole("group", { name: "Meeting Preparation" })).toHaveFocus();
    expect(visibility).toHaveBeenLastCalledWith(true);
    expect(resolve).toHaveBeenCalledWith(reference);
    expect((await mailClient.getNote(note.id))?.body).toContain("My preparation notes");
    expect(screen.getByRole("textbox", { name: "Note text" })).toHaveValue(`${note.body}\nMy preparation notes`);
    expect(within(panel).getByText("Team sync")).toBeInTheDocument();
    fireEvent.click(within(panel).getByRole("button", { name: "Close preparation" }));
    expect(screen.getByRole("heading", { name: "Links" })).toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Meeting preparation" })).not.toBeInTheDocument();
    await waitFor(() => expect(screen.getByRole("button", { name: "Prepare Meeting: Team sync" })).toHaveFocus());

    fireEvent.click(screen.getByRole("button", { name: "Prepare Meeting: Team sync" }));
    fireEvent.keyDown(await screen.findByRole("group", { name: "Meeting Preparation" }), { key: "Escape" });
    expect(screen.queryByRole("region", { name: "Meeting preparation" })).not.toBeInTheDocument();
    expect(screen.getByRole("complementary", { name: "Note context" })).toBeVisible();
    await waitFor(() => expect(screen.getByRole("button", { name: "Prepare Meeting: Team sync" })).toHaveFocus());

    fireEvent.click(screen.getByRole("button", { name: "Prepare Meeting: Team sync" }));
    await screen.findByRole("group", { name: "Meeting Preparation" });
    const hide = screen.getByRole("button", { name: "Hide Note context" }); hide.focus(); fireEvent.click(hide);
    expect(visibility).toHaveBeenLastCalledWith(false);
    // A saved session in a hidden rail must not consume Close Preparation.
    act(() => runWorkspaceCommand("meetings.closePrepare"));
    fireEvent.click(screen.getByRole("button", { name: "Show Note context" }));
    expect(screen.getByRole("group", { name: "Meeting Preparation" })).toBeVisible();
    expect(visibility).toHaveBeenLastCalledWith(true);
  });

  it("keeps the editor visible when a meeting is unavailable", async () => {
    const reference = { version: 1 as const, kind: "event" as const, id: "missing-event", account: "calendar@example.org", calendar: "work" };
    const note = await mailClient.createNote(uniqueTitle("Unavailable preparation"), markdownEntityLink("Missing sync", reference));
    vi.spyOn(mailClient, "resolveNoteEvent").mockResolvedValue(null);
    const preparation = vi.fn(() => <p>Preparation</p>);
    render(<NotesWorkspace request={{ kind: "note", id: 1, noteId: note.id }} renderMeetingPreparation={preparation} />);
    fireEvent.click(await screen.findByRole("button", { name: "Prepare Meeting: Missing sync" }));
    await screen.findByText("Unavailable on this device");
    expect(preparation).not.toHaveBeenCalled();
    expect(screen.getByRole("textbox", { name: "Note text" })).toHaveValue(note.body);
  });

  it("shows a single action to link an empty note without an umbrella heading", async () => {
    render(<NotesWorkspace />);
    await screen.findByRole("button", { name: /^Today/ });
    const rail = within(screen.getByRole("complementary", { name: "Note context" }));
    expect(rail.queryByRole("heading", { name: "Note Details" })).not.toBeInTheDocument();
    const links = within(rail.getByRole("region", { name: "Links" }));
    expect(links.getByRole("heading", { name: "Links" })).toBeInTheDocument();
    const add = links.getByRole("button", { name: "Add link" });
    expect(add).toHaveAccessibleDescription("Link to a contact, conversation, task, or event");
    fireEvent.click(add);
    expect(await screen.findByRole("dialog", { name: "Link to…" })).toBeInTheDocument();
  });

  it("shows no link controls for a read-only note without links", async () => {
    const note = await mailClient.createNote(uniqueTitle("Read-only links"), "Some text");
    vi.spyOn(mailClient, "getNote").mockResolvedValue({ ...note, trashed: true, trashedAt: "2026-11-01T20:33:00Z" });
    render(<NotesWorkspace request={{ kind: "note", id: 1, noteId: note.id }} />);
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue(note.title));
    const rail = within(screen.getByRole("complementary", { name: "Note context" }));
    expect(rail.queryByRole("region", { name: "Links" })).not.toBeInTheDocument();
    expect(rail.queryByRole("button", { name: "Add link" })).not.toBeInTheDocument();
    expect(rail.getByText("Trashed").closest("footer")).toBe(rail.getByText("Created").closest("footer"));
    expect(rail.getByText("Trashed").nextElementSibling?.querySelector("time")).toHaveAttribute("datetime", "2026-11-01T20:33:00Z");
  });

  it.each([false, true])("keeps timestamps in the footer and shows Updated only for a changed note (%s)", async (changed) => {
    const note = await mailClient.createNote(uniqueTitle("Metadata"), "Some text");
    const createdAt = "2026-11-01T20:33:00Z";
    const updatedAt = changed ? "2026-11-02T21:34:00Z" : createdAt;
    vi.spyOn(mailClient, "getNote").mockResolvedValue({ ...note, createdAt, updatedAt });
    render(<NotesWorkspace request={{ kind: "note", id: 1, noteId: note.id }} />);
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue(note.title));
    const rail = screen.getByRole("complementary", { name: "Note context" });
    const footer = rail.querySelector("footer")!;
    expect(rail.lastElementChild).toBe(footer);
    expect(footer).not.toContainElement(within(rail).getByRole("checkbox", { name: "Exclude from AI" }));
    expect(within(footer).queryByText("Trashed")).not.toBeInTheDocument();
    expect(footer.querySelector("time")).toHaveAttribute("datetime", createdAt);
    expect(footer.querySelector("time")).toHaveAttribute("title", formatDateTime(new Date(createdAt)));
    expect(footer.querySelector("time")).toHaveTextContent(formatTimeOrDate(new Date(createdAt)));
    expect(within(footer as HTMLElement).queryByText("Updated") !== null).toBe(changed);
    if (changed) expect(footer.querySelectorAll("time")[1]).toHaveAttribute("datetime", updatedAt);
  });

  it("moves through the list with j and k, writes after Enter, and returns with Escape", async () => {
    const first = await mailClient.createNote(uniqueTitle("Alpha"), "first body");
    const second = await mailClient.createNote(uniqueTitle("Beta"), "second body");
    const openNotes = vi.fn();
    shortcuts({ openNotesView: openNotes, openContactsView: vi.fn() });
    render(<NotesWorkspace />);
    const today = await screen.findByRole("button", { name: /^Today/ });
    await waitFor(() => expect(noteList().getByRole("button", { name: new RegExp(second.title) })).toBeInTheDocument());
    today.focus();
    fireEvent.keyDown(today, { key: "j" });
    const secondRow = noteList().getByRole("button", { name: new RegExp(second.title) });
    expect(secondRow).toHaveFocus();
    expect(secondRow).toHaveAttribute("aria-current", "true");
    expect(await screen.findByRole("textbox", { name: "Note text" })).toHaveValue("second body");
    fireEvent.keyDown(secondRow, { key: "ArrowDown" });
    const firstRow = noteList().getByRole("button", { name: new RegExp(first.title) });
    expect(firstRow).toHaveFocus();
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Note text" })).toHaveValue("first body"));
    fireEvent.keyDown(firstRow, { key: "k" });
    expect(secondRow).toHaveFocus();

    // "Saved" confirms a save; it doesn't greet every note opened.
    expect(screen.queryByText("Saved")).not.toBeInTheDocument();
    fireEvent.keyDown(secondRow, { key: "Enter" });
    const body = screen.getByRole("textbox", { name: "Note text" });
    await waitFor(() => expect(body).toHaveFocus());
    // Printable keys belong to the note while writing.
    fireEvent.keyDown(body, { key: "4" });
    fireEvent.keyDown(body, { key: "N", shiftKey: true });
    expect(openNotes).not.toHaveBeenCalled();
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    fireEvent.change(body, { target: { value: "second body, edited" } });
    fireEvent.keyDown(body, { key: "Escape" });
    expect(secondRow).toHaveFocus();
    await waitFor(async () => expect((await mailClient.getNote(second.id))?.body).toBe("second body, edited"));
    await waitFor(() => expect(screen.getByText("Saved")).toHaveAttribute("role", "status"));
  });

  it("navigates from outside the list, stops at its ends, and repeats held arrows", async () => {
    const note = await mailClient.createNote(uniqueTitle("Arrow navigation"), "body");
    vi.spyOn(mailClient, "listRecentNotes").mockResolvedValue([{ ...note, preview: "body", visitedAt: null }]);
    shortcuts();
    render(<NotesWorkspace />);
    const row = await noteList().findByRole("button", { name: new RegExp(note.title) });
    const today = screen.getByRole("button", { name: /^Today/ });
    expect(document.body).toHaveFocus();
    fireEvent.keyDown(window, { key: "ArrowUp" });
    expect(today).toHaveAttribute("aria-current", "true");
    fireEvent.keyDown(window, { key: "ArrowDown" });
    expect(row).toHaveFocus();
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Note text" })).toHaveValue("body"));
    fireEvent.keyDown(row, { key: "ArrowDown" });
    expect(row).toHaveAttribute("aria-current", "true");
    fireEvent.keyDown(window, { key: "ArrowUp", repeat: true });
    expect(today).toHaveFocus();
    fireEvent.keyDown(window, { key: "j" });
    expect(row).toHaveFocus();
    fireEvent.keyDown(window, { key: "k" });
    expect(today).toHaveFocus();
  });

  it("leaves arrows to the note editor, title, search, and dialogs", async () => {
    const note = await mailClient.createNote(uniqueTitle("Keep editing"), "body");
    shortcuts();
    render(<NotesWorkspace request={{ kind: "note", id: 1, noteId: note.id }} />);
    const row = await noteList().findByRole("button", { name: new RegExp(note.title) });
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue(note.title));
    for (const control of [screen.getByRole("textbox", { name: "Note text" }), screen.getByRole("textbox", { name: "Title" }), searchInput()]) {
      control.focus();
      for (const key of ["ArrowUp", "ArrowDown"]) {
        expect(fireEvent.keyDown(control, { key })).toBe(true);
        expect(row).toHaveAttribute("aria-current", "true");
        expect(control).toHaveFocus();
      }
    }
    fireEvent.click(screen.getByRole("button", { name: "New Note" }));
    const dialog = await screen.findByRole("dialog");
    fireEvent.keyDown(dialog, { key: "ArrowUp" });
    expect(row).toHaveAttribute("aria-current", "true");
    fireEvent.keyDown(window, { key: "ArrowUp", ctrlKey: true });
    expect(row).toHaveAttribute("aria-current", "true");
  });

  it.each(["search", "trash"])("navigates only the visible %s list from outside it", async (view) => {
    const first = await mailClient.createNote(uniqueTitle("Visible first"), "first body");
    const second = await mailClient.createNote(uniqueTitle("Visible second"), "second body");
    const visible = [first, second].map((note) => ({ ...note, preview: note.body, visitedAt: null, matchSnippet: note.body }));
    if (view === "search") vi.spyOn(mailClient, "searchNotes").mockResolvedValue(visible);
    else vi.spyOn(mailClient, "listTrashedNotes").mockResolvedValue(visible);
    shortcuts();
    render(<NotesWorkspace />);
    await screen.findByRole("button", { name: /^Today/ });
    if (view === "search") fireEvent.change(searchInput(), { target: { value: "Visible" } });
    else fireEvent.click(screen.getByRole("button", { name: /^Trash/ }));
    const list = within(await screen.findByRole("list", { name: view === "search" ? "Matching notes" : "Trash" }));
    const firstRow = await list.findByRole("button", { name: new RegExp(first.title) });
    const secondRow = list.getByRole("button", { name: new RegExp(second.title) });
    fireEvent.keyDown(window, { key: "ArrowDown" });
    expect(firstRow).toHaveFocus();
    fireEvent.keyDown(window, { key: "ArrowDown" });
    expect(secondRow).toHaveFocus();
    fireEvent.keyDown(window, { key: "ArrowDown" });
    expect(secondRow).toHaveAttribute("aria-current", "true");
    fireEvent.keyDown(window, { key: "ArrowUp" });
    expect(firstRow).toHaveFocus();
  });

  it("moves through matching notes with Up and Down without leaving Search Notes", async () => {
    const first = await mailClient.createNote(uniqueTitle("Arrow search first"), "arrownavneedle one");
    const second = await mailClient.createNote(uniqueTitle("Arrow search second"), "arrownavneedle two");
    const visible = [first, second].map((note) => ({ ...note, preview: note.body, visitedAt: null, matchSnippet: note.body }));
    vi.spyOn(mailClient, "searchNotes").mockResolvedValue(visible);
    shortcuts();
    render(<NotesWorkspace />);
    await screen.findByRole("button", { name: /^Today/ });
    fireEvent.keyDown(document.body, { key: "/" });
    const search = screen.getByRole("searchbox", { name: "Search Notes" });
    expect(search).toHaveFocus();
    fireEvent.change(search, { target: { value: "arrownavneedle" } });
    const list = within(await screen.findByRole("list", { name: "Matching notes" }));
    const firstRow = await list.findByRole("button", { name: new RegExp(first.title) });
    const secondRow = list.getByRole("button", { name: new RegExp(second.title) });
    const scrollIntoView = vi.fn();
    const originalScrollIntoView = HTMLElement.prototype.scrollIntoView;
    HTMLElement.prototype.scrollIntoView = scrollIntoView;
    try {
      fireEvent.keyDown(search, { key: "ArrowDown" });
      expect(firstRow).toHaveAttribute("aria-current", "true");
      expect(search).toHaveFocus();
      expect(scrollIntoView).toHaveBeenCalledWith({ block: "nearest" });
      expect(scrollIntoView.mock.contexts).toContain(firstRow);
      await waitFor(() => expect(screen.getByRole("textbox", { name: "Note text" })).toHaveValue("arrownavneedle one"));

      fireEvent.keyDown(search, { key: "ArrowDown" });
      expect(secondRow).toHaveAttribute("aria-current", "true");
      expect(search).toHaveFocus();
      await waitFor(() => expect(screen.getByRole("textbox", { name: "Note text" })).toHaveValue("arrownavneedle two"));

      // Clamps at the bottom.
      fireEvent.keyDown(search, { key: "ArrowDown" });
      expect(secondRow).toHaveAttribute("aria-current", "true");
      expect(search).toHaveFocus();

      // Modified arrows do not move selection.
      fireEvent.keyDown(search, { key: "ArrowUp", shiftKey: true });
      expect(secondRow).toHaveAttribute("aria-current", "true");

      fireEvent.keyDown(search, { key: "ArrowUp" });
      expect(firstRow).toHaveAttribute("aria-current", "true");
      expect(search).toHaveFocus();
      await waitFor(() => expect(screen.getByRole("textbox", { name: "Note text" })).toHaveValue("arrownavneedle one"));

      fireEvent.keyDown(search, { key: "Enter" });
      expect(search).not.toHaveFocus();
      expect(firstRow).toHaveFocus();
    } finally {
      if (originalScrollIntoView) HTMLElement.prototype.scrollIntoView = originalScrollIntoView;
      else delete (HTMLElement.prototype as Partial<HTMLElement>).scrollIntoView;
    }
  });

  it("says Saved after a save, then clears it", async () => {
    const note = await mailClient.createNote(uniqueTitle("Quiet"), "");
    render(<NotesWorkspace request={{ kind: "note", id: 1, noteId: note.id }} />);
    const body = await screen.findByRole("textbox", { name: "Note text" });
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue(note.title));
    // The clock moves only when the test moves it, so a busy machine can't clear "Saved" early.
    vi.useFakeTimers();
    try {
      fireEvent.change(body, { target: { value: "typed" } });
      fireEvent.blur(body);
      await act(() => vi.advanceTimersByTimeAsync(0));
      expect(screen.getByText("Saved")).toHaveAttribute("role", "status");
      await act(() => vi.advanceTimersByTimeAsync(1999));
      expect(screen.getByText("Saved")).toBeInTheDocument();
      await act(() => vi.advanceTimersByTimeAsync(1));
      expect(screen.queryByText("Saved")).not.toBeInTheDocument();
    } finally {
      vi.useRealTimers();
    }
  });

  it("records a note visit only after staying on the note for the dwell delay", async () => {
    const first = await mailClient.createNote(uniqueTitle("Skimmed"), "one");
    const second = await mailClient.createNote(uniqueTitle("Stayed"), "two");
    writeLastNoteTarget({ kind: "note", id: first.id });
    const recordVisit = vi.spyOn(mailClient, "recordNoteVisit");
    vi.useFakeTimers();
    try {
      render(<NotesWorkspace />);
      await act(async () => { await vi.advanceTimersByTimeAsync(0); });
      await act(async () => { await vi.advanceTimersByTimeAsync(NOTE_VISIT_DELAY_MS - 1); });
      expect(recordVisit).not.toHaveBeenCalled();

      fireEvent.click(noteList().getByRole("button", { name: new RegExp(second.title) }));
      await act(async () => { await vi.advanceTimersByTimeAsync(0); });
      await act(async () => { await vi.advanceTimersByTimeAsync(NOTE_VISIT_DELAY_MS - 1); });
      expect(recordVisit).not.toHaveBeenCalled();

      await act(async () => { await vi.advanceTimersByTimeAsync(1); });
      expect(recordVisit).toHaveBeenCalledExactlyOnceWith(second.id);
    } finally {
      vi.useRealTimers();
    }
  });

  it("pages the open note with Space and starts writing with Enter, as reading a message does", async () => {
    const note = await mailClient.createNote(uniqueTitle("Long read"), "many lines");
    const { container } = render(<NotesWorkspace request={{ kind: "note", id: 1, noteId: note.id }} />);
    const row = await noteList().findByRole("button", { name: new RegExp(note.title) });
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue(note.title));
    const pane = container.querySelector<HTMLElement>(".notes-editor-pane")!;
    Object.defineProperty(pane, "clientHeight", { value: 500 });
    const scrollBy = vi.fn();
    pane.scrollBy = scrollBy as typeof pane.scrollBy;

    row.focus();
    fireEvent.keyDown(row, { key: " ", code: "Space" });
    expect(scrollBy).toHaveBeenLastCalledWith(expect.objectContaining({ top: 450 }));
    fireEvent.keyDown(row, { key: " ", code: "Space", shiftKey: true });
    expect(scrollBy).toHaveBeenLastCalledWith(expect.objectContaining({ top: -450 }));
    expect(row).toHaveFocus();
    // With nothing focused, the app's shortcuts run the same commands.
    act(() => runWorkspaceCommand("notes.pageDown"));
    expect(scrollBy).toHaveBeenLastCalledWith(expect.objectContaining({ top: 450 }));
    act(() => runWorkspaceCommand("notes.write"));
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Note text" })).toHaveFocus());
  });

  it("creates a note from the New Note dialog and opens it for writing", async () => {
    const taken = await mailClient.createNote(uniqueTitle("Taken"), "");
    shortcuts();
    render(<NotesWorkspace />);
    await screen.findByRole("button", { name: /^Today/ });
    fireEvent.keyDown(document.body, { key: "N", shiftKey: true });
    const dialog = await screen.findByRole("dialog", { name: "New Note" });
    const title = within(dialog).getByRole("textbox", { name: "Title" });
    expect(title).toHaveFocus();
    expect(within(dialog).getByRole("button", { name: "Create Note" })).toBeDisabled();

    fireEvent.change(title, { target: { value: taken.title.toUpperCase() } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Create Note" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("already exists");
    expect(title).toHaveValue(taken.title.toUpperCase());
    expect(title).toHaveAccessibleDescription(/already exists/);

    const name = uniqueTitle("Fresh");
    fireEvent.change(title, { target: { value: name } });
    fireEvent.keyDown(title, { key: "Enter", metaKey: true });
    await waitFor(() => expect(screen.queryByRole("dialog")).not.toBeInTheDocument());
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue(name));
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Note text" })).toHaveFocus());
    expect(noteList().getByRole("button", { name: new RegExp(name) })).toHaveAttribute("aria-current", "true");
  });

  it("closes the New Note dialog without creating anything", async () => {
    const create = vi.spyOn(mailClient, "createNote");
    render(<NotesWorkspace />);
    const newNote = await screen.findByRole("button", { name: "New Note" });
    newNote.focus();
    fireEvent.click(newNote);
    const dialog = await screen.findByRole("dialog", { name: "New Note" });
    fireEvent.change(within(dialog).getByRole("textbox", { name: "Title" }), { target: { value: "Never" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(newNote).toHaveFocus();
    expect(create).not.toHaveBeenCalled();
  });

  it("searches note text from / and returns to the list with Escape", async () => {
    const note = await mailClient.createNote(uniqueTitle("Budget"), "Quarterly forecast numbers");
    shortcuts();
    render(<NotesWorkspace />);
    await screen.findByRole("button", { name: /^Today/ });
    expect(screen.queryByRole("searchbox", { name: "Search Notes" })).not.toBeInTheDocument();
    fireEvent.keyDown(document.body, { key: "/" });
    const search = screen.getByRole("searchbox", { name: "Search Notes" });
    expect(search.closest("label")).toHaveClass("search-box");
    expect(search).toHaveFocus();
    fireEvent.change(search, { target: { value: "forecast" } });
    const results = within(await screen.findByRole("list", { name: "Matching notes" }));
    expect(await results.findByRole("button", { name: new RegExp(note.title) })).toBeInTheDocument();
    expect(results.queryByRole("button", { name: /^Today/ })).not.toBeInTheDocument();
    fireEvent.keyDown(search, { key: "Enter" });
    const result = results.getByRole("button", { name: new RegExp(note.title) });
    expect(result).toHaveFocus();
    fireEvent.keyDown(result, { key: "/" });
    expect(search).toHaveFocus();
    expect(search).toHaveValue("forecast");
    fireEvent.keyDown(search, { key: "Escape" });
    expect(screen.queryByRole("searchbox", { name: "Search Notes" })).not.toBeInTheDocument();
    await waitFor(() => expect(screen.getByRole("button", { name: /^Today/ })).toHaveFocus());
  });

  it("closes search with Escape from its results before returning to Mail", async () => {
    const onReturn = vi.fn();
    const note = await mailClient.createNote(uniqueTitle("Result escape"), "escapeneedle");
    render(<NotesWorkspace onReturn={onReturn} />);
    const search = searchInput();
    fireEvent.change(search, { target: { value: "escapeneedle" } });
    await within(await screen.findByRole("list", { name: "Matching notes" })).findByRole("button", { name: new RegExp(`^${note.title}`) });
    fireEvent.keyDown(search, { key: "Enter" });
    const result = screen.getByRole("button", { name: new RegExp(`^${note.title}`) });
    await waitFor(() => expect(result).toHaveFocus());
    fireEvent.keyDown(result, { key: "Escape" });
    expect(screen.queryByRole("searchbox", { name: "Search Notes" })).not.toBeInTheDocument();
    expect(onReturn).not.toHaveBeenCalled();
  });

  it("retains the search, scope and selected note across unmounts without focusing search", async () => {
    const active = await mailClient.createNote(uniqueTitle("Session search"), "sessionneedle");
    const trashed = await mailClient.createNote(uniqueTitle("Deleted session search"), "sessionneedle");
    await mailClient.trashNote(trashed.id);
    const first = render(<NotesWorkspace />);
    await screen.findByRole("button", { name: /^Today/ });
    fireEvent.change(searchInput(), { target: { value: "sessionneedle" } });
    fireEvent.click(screen.getByRole("button", { name: "Include Trash" }));
    const results = within(await screen.findByRole("list", { name: "Matching notes" }));
    fireEvent.click(await results.findByRole("button", { name: new RegExp(active.title) }));
    first.unmount();
    const second = render(<NotesWorkspace />);
    const search = screen.getByRole("searchbox", { name: "Search Notes" });
    expect(search).toHaveValue("sessionneedle");
    expect(search).not.toHaveFocus();
    expect(screen.getByRole("button", { name: "Include Trash" })).toHaveAttribute("aria-pressed", "true");
    const restored = within(await screen.findByRole("list", { name: "Matching notes" }));
    expect(await restored.findByRole("button", { name: new RegExp(active.title) })).toHaveAttribute("aria-current", "true");
    expect(await restored.findByRole("button", { name: new RegExp(trashed.title) })).toHaveTextContent("Trash");
    fireEvent.click(screen.getByRole("button", { name: /^Trash/ }));
    expect(screen.queryByRole("button", { name: "Include Trash" })).not.toBeInTheDocument();
    await waitFor(() => expect(within(screen.getByRole("list", { name: "Matching notes" })).queryByRole("button", { name: new RegExp(active.title) })).not.toBeInTheDocument());
    const trashResult = await within(screen.getByRole("list", { name: "Matching notes" })).findByRole("button", { name: new RegExp(trashed.title) });
    fireEvent.click(trashResult);
    await screen.findByRole("region", { name: "Note in Trash" });
    expect(screen.getByRole("textbox", { name: "Note text" })).toHaveAttribute("readonly");
    second.unmount();
    render(<NotesWorkspace />);
    expect(screen.getByRole("searchbox", { name: "Search Notes" })).toHaveValue("sessionneedle");
    expect(screen.getByPlaceholderText("Search Trash")).not.toHaveFocus();
    await screen.findByRole("region", { name: "Note in Trash" });
    fireEvent.click(screen.getByRole("button", { name: "Back to Notes" }));
    expect(screen.getByRole("searchbox", { name: "Search Notes" })).toHaveValue("sessionneedle");
    expect(screen.getByRole("button", { name: "Include Trash" })).toHaveAttribute("aria-pressed", "true");
  });

  it("excludes Trash by default, supports including it and leaves search mode with Enter", async () => {
    const active = await mailClient.createNote(uniqueTitle("Active scope"), "scopeneedle");
    const trashed = await mailClient.createNote(uniqueTitle("Trashed scope"), "scopeneedle");
    await mailClient.trashNote(trashed.id);
    shortcuts();
    render(<NotesWorkspace />);
    await screen.findByRole("button", { name: /^Today/ });
    const search = searchInput();
    expect(search.closest("label")).toHaveClass("search-box");
    expect(search.closest("label")?.querySelector("svg")).not.toBeNull();
    expect(screen.queryByRole("checkbox", { name: "Include Trash" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Include Trash" })).not.toBeInTheDocument();
    fireEvent.keyDown(document.body, { key: "/" });
    await waitFor(() => expect(search).toHaveFocus());
    fireEvent.change(search, { target: { value: "scopeneedle" } });
    const scope = within(search.closest("label")!).getByRole("button", { name: "Include Trash", pressed: false });
    expect(scope).toHaveClass("search-toggle");
    expect(scope.closest(".search-input-actions")).not.toBeNull();
    expect(scope).toHaveAttribute("title", "Searching notes only. Click to include Trash.");
    // Changing scope keeps keyboard input in the search field.
    fireEvent.mouseDown(scope);
    fireEvent.click(scope);
    expect(scope).toHaveAttribute("aria-pressed", "true");
    expect(scope).toHaveClass("active");
    expect(scope).toHaveAttribute("title", "Searching notes and Trash. Click to exclude Trash.");
    expect(search).toHaveFocus();
    fireEvent.click(scope);
    expect(scope).toHaveAttribute("aria-pressed", "false");
    expect(scope).not.toHaveClass("active");
    const results = within(await screen.findByRole("list", { name: "Matching notes" }));
    await results.findByRole("button", { name: new RegExp(active.title) });
    expect(results.queryByRole("button", { name: new RegExp(trashed.title) })).not.toBeInTheDocument();
    fireEvent.keyDown(search, { key: "Enter" });
    expect(search).not.toHaveFocus();
    expect(search).toHaveValue("scopeneedle");
    fireEvent.click(screen.getByRole("button", { name: "Include Trash" }));
    await results.findByRole("button", { name: new RegExp(trashed.title) });
    fireEvent.click(screen.getByRole("button", { name: "Include Trash" }));
    await waitFor(() => expect(results.queryByRole("button", { name: new RegExp(trashed.title) })).not.toBeInTheDocument());
    await results.findByRole("button", { name: new RegExp(active.title) });
    fireEvent.click(screen.getByRole("button", { name: /Close Search/ }));
    expect(screen.queryByRole("searchbox", { name: "Search Notes" })).not.toBeInTheDocument();
    await screen.findByRole("list", { name: "Notes" });
    expect(screen.queryByRole("button", { name: "Include Trash" })).not.toBeInTheDocument();
  });

  it("ignores a search response from an earlier scope", async () => {
    const note = await mailClient.createNote(uniqueTitle("Delayed scope"), "delayedneedle");
    let finishAll!: (hits: Awaited<ReturnType<typeof mailClient.searchNotes>>) => void;
    const lookup = vi.spyOn(mailClient, "searchNotes").mockImplementation(async (_query, _limit, scope) => {
      if (scope === "all") return new Promise((resolve) => { finishAll = resolve; });
      return [];
    });
    render(<NotesWorkspace />);
    await screen.findByRole("button", { name: /^Today/ });
    fireEvent.change(searchInput(), { target: { value: "delayedneedle" } });
    fireEvent.click(screen.getByRole("button", { name: "Include Trash" }));
    await waitFor(() => expect(lookup).toHaveBeenCalledWith("delayedneedle", expect.any(Number), "all"));
    fireEvent.click(screen.getByRole("button", { name: "Include Trash" }));
    await waitFor(() => expect(lookup).toHaveBeenCalledWith("delayedneedle", expect.any(Number), "active"));
    await act(async () => finishAll([{ ...note, trashed: true, matchSnippet: "delayedneedle" }]));
    expect(within(screen.getByRole("list", { name: "Matching notes" })).queryByRole("button", { name: new RegExp(note.title) })).not.toBeInTheDocument();
  });

  it.each(["today", "note"] as const)("restores the last selected note after consuming a %s request and remounting", async (kind) => {
    const requested = await mailClient.createNote(uniqueTitle("Requested"), "requested body");
    const last = await mailClient.createNote(uniqueTitle("Last selected"), "last body");
    function Harness() {
      const calendar = useCalendarAccounts();
      const workspaces = useWorkspaces({ calendar, settingsOpen: false, settingsSection: "appearance", visibleDetail: null,
        readingMessageId: null, readingMessageIdRef: { current: null }, openSettingsAt: vi.fn(), setNotice: vi.fn() });
      return <>
        <button onClick={() => kind === "today" ? workspaces.openTodaysNote() : workspaces.openNote(requested.id)}>Request note</button>
        <button onClick={() => workspaces.setRightWorkspace(null)}>Leave Notes</button>
        <button onClick={workspaces.openNotesView}>Return to Notes</button>
        {workspaces.rightWorkspace === "notes" ? <NotesWorkspace request={workspaces.notesRequest} onRequestConsumed={workspaces.consumeNotesRequest} /> : null}
      </>;
    }
    render(<StrictMode><Harness /></StrictMode>);
    fireEvent.click(screen.getByRole("button", { name: "Request note" }));
    if (kind === "today") {
      await waitFor(() => expect(screen.getByRole("button", { name: /^Today/ })).toHaveAttribute("aria-current", "true"));
    } else {
      await waitFor(() => expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue(requested.title));
    }
    fireEvent.click(await noteList().findByRole("button", { name: new RegExp(last.title) }));
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue(last.title));
    fireEvent.click(screen.getByRole("button", { name: "Leave Notes" }));
    expect(screen.queryByRole("textbox", { name: "Note text" })).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Return to Notes" }));
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue(last.title));
    expect(screen.getByRole("textbox", { name: "Note text" })).toHaveValue("last body");
    // A new explicit request still works while Notes is already mounted.
    fireEvent.click(screen.getByRole("button", { name: "Request note" }));
    await waitFor(() => kind === "today"
      ? expect(screen.getByRole("button", { name: /^Today/ })).toHaveAttribute("aria-current", "true")
      : expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue(requested.title));
  });

  it("goes to today's note when asked from elsewhere", async () => {
    const note = await mailClient.createNote(uniqueTitle("Elsewhere"), "");
    writeLastNoteTarget({ kind: "note", id: note.id });
    const { rerender } = render(<NotesWorkspace request={null} />);
    expect(await screen.findByRole("textbox", { name: "Title" })).toHaveValue(note.title);
    rerender(<NotesWorkspace request={{ kind: "today", id: 1 }} />);
    expect(await screen.findByRole("textbox", { name: "Note text" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /^Today/ })).toHaveAttribute("aria-current", "true");
  });

  it("adds pasted files to the open note, today's included, and says why one couldn't be added", async () => {
    const note = await mailClient.createNote(uniqueTitle("With files"), "");
    const add = vi.spyOn(mailClient, "addNoteAttachment").mockResolvedValue({ id: "0123456789abcdef0123456789abcdef", noteId: note.id, name: "a.png", mimeType: "image/png", size: 3, image: true, available: true });
    render(<NotesWorkspace />);
    await screen.findByRole("textbox", { name: "Note text" });
    const file = new File(["x"], "a.png", { type: "image/png" });
    // Today's note takes a file before it is first saved.
    expect(await lastEditorProps.current!.files!.save(file)).toBe("attachment:0123456789abcdef0123456789abcdef");
    expect(add).toHaveBeenLastCalledWith(`daily:${todayTarget().date}`, file);

    fireEvent.click(await screen.findByRole("button", { name: new RegExp(note.title) }));
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue(note.title));
    await lastEditorProps.current!.files!.save(file);
    expect(add).toHaveBeenLastCalledWith(note.id, file);

    add.mockRejectedValue(new Error("Adding files to notes needs the ThreeStrands app"));
    expect(await lastEditorProps.current!.files!.save(file)).toBeUndefined();
    expect(await screen.findByRole("alert")).toHaveTextContent("needs the ThreeStrands app");
  });

  it("asks before replacing a version saved on another device", async () => {
    const note = await mailClient.createNote(uniqueTitle("Shared"), "v1");
    writeLastNoteTarget({ kind: "note", id: note.id });
    render(<NotesWorkspace />);
    const body = await screen.findByRole("textbox", { name: "Note text" });
    await waitFor(() => expect(body).toHaveValue("v1"));
    fireEvent.change(body, { target: { value: "mine" } });
    await mailClient.updateNote(note.id, note.title, "theirs", note.updatedAt);
    act(() => { body.blur(); });
    const banner = await screen.findByRole("alert");
    expect(banner).toHaveTextContent("changed on another device");
    expect(body).toHaveAttribute("readonly");
    expect(body).toHaveValue("mine");
    fireEvent.click(within(banner).getByRole("button", { name: "Keep My Version" }));
    await waitFor(async () => expect((await mailClient.getNote(note.id))?.body).toBe("mine"));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(body).not.toHaveAttribute("readonly");
  });
  it("offers to restore a note moved to Trash on another device while typing", async () => {
    const note = await mailClient.createNote(uniqueTitle("Removed there"), "v1");
    writeLastNoteTarget({ kind: "note", id: note.id });
    render(<NotesWorkspace />);
    const body = await screen.findByRole("textbox", { name: "Note text" });
    await waitFor(() => expect(body).toHaveValue("v1"));
    fireEvent.change(body, { target: { value: "mine" } });
    await mailClient.trashNote(note.id);
    act(() => { body.blur(); });
    const banner = await screen.findByRole("alert");
    expect(banner).toHaveTextContent("moved to Trash on another device");
    expect(within(banner).getByRole("button", { name: "Discard My Text" })).toBeInTheDocument();
    fireEvent.click(within(banner).getByRole("button", { name: "Restore and Keep My Text" }));
    await waitFor(async () => expect(await mailClient.getNote(note.id)).toMatchObject({ trashed: false, body: "mine" }));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(body).not.toHaveAttribute("readonly");
  });

  it("restores a note's scroll position after remounting and switching notes, and forgets it at the top", async () => {
    const first = await mailClient.createNote(uniqueTitle("Long first"), "first body");
    const second = await mailClient.createNote(uniqueTitle("Short second"), "second body");
    writeLastNoteTarget({ kind: "note", id: first.id });
    const configurePane = (pane: HTMLElement) => {
      Object.defineProperty(pane, "clientHeight", { configurable: true, value: 600 });
      Object.defineProperty(pane, "scrollHeight", { configurable: true, value: 4000 });
    };

    const view = render(<NotesWorkspace />);
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue(first.title));
    const pane = view.container.querySelector<HTMLElement>(".notes-editor-pane")!;
    configurePane(pane);

    pane.scrollTop = 1350;
    fireEvent.scroll(pane);

    // Switching to another note saves the first note and resets the unscrolled second note to top.
    fireEvent.click(await noteList().findByRole("button", { name: new RegExp(second.title) }));
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue(second.title));
    await waitFor(() => expect(pane.scrollTop).toBe(0));
    expect(readNoteScrollPositions()).toEqual([expect.objectContaining({ noteKey: first.id, scrollTop: 1350 })]);

    // Switching back restores the first note's scroll offset.
    fireEvent.click(await noteList().findByRole("button", { name: new RegExp(first.title) }));
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue(first.title));
    await waitFor(() => expect(pane.scrollTop).toBe(1350));

    // Unmounting and remounting restores the last note's saved position.
    view.unmount();
    const remounted = render(<NotesWorkspace />);
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue(first.title));
    const restoredPane = remounted.container.querySelector<HTMLElement>(".notes-editor-pane")!;
    configurePane(restoredPane);
    await waitFor(() => expect(restoredPane.scrollTop).toBe(1350));

    // Scrolling back to the top forgets the saved position.
    fireEvent.wheel(window);
    restoredPane.scrollTop = 0;
    fireEvent.scroll(restoredPane);
    remounted.unmount();
    expect(readNoteScrollPositions()).toEqual([]);
  });

  it("does not restore a saved scroll position when revealing a task or reference", async () => {
    const note = await mailClient.createNote(uniqueTitle("Linked target"), "body");
    saveNoteScrollPosition(note.id, 1400);
    const { container } = render(<NotesWorkspace request={{ kind: "note", id: 1, noteId: note.id, markerId: "task-1" }} />);
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue(note.title));
    const pane = container.querySelector<HTMLElement>(".notes-editor-pane")!;
    expect(pane.scrollTop).toBe(0);
  });
});
