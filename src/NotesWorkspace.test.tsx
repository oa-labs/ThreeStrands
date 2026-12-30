import { refreshSyncedData } from "./refreshSyncedData";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { mailClient } from "./data/client";
import { notePublishingClient } from "./notePublishingClient";
import { NoteBacklinks } from "./NoteEntityContext";
import { markdownEntityLink, type NoteReference } from "./noteEntities";
import { NotesWorkspace } from "./NotesWorkspace";
import { lastEditorProps } from "./test/NoteEditorStub";
import { saveAiProvider } from "./aiSettings";
import { formatNoteDate } from "./noteDates";
import type { Note } from "./domain";
import { todayTarget, writeLastNoteTarget } from "./noteDrafts";
import { replicatedSyncConflicts } from "./replicatedSync";
import { FakeClipboardItem, noteList, restoreClipboard, searchInput, shortcuts, stubClipboard, uniqueTitle } from "./test/notesWorkspaceHarness";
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

  it("renders the Notebook eyebrow and shows the panoramic backdrop when enabled for all workspaces", () => {
    localStorage.setItem("threestrands.today.backdrop", "all");
    const { container } = render(<NotesWorkspace />);
    const header = container.querySelector(".notes-header")!;
    expect(header.querySelector(".eyebrow")).toHaveTextContent("Notebook");
    expect(header.querySelector(".today-backdrop")).toHaveAttribute("data-scene", "notes");
  });

  it("saves an unfinished note before confirmation and publishes only the confirmed snapshot", async () => {
    const note = await mailClient.createNote(uniqueTitle("Public recipe"), "Original draft");
    const destination = {
      storage: { endpoint: "https://objects.example.org", region: "auto", bucket: "test-bucket", prefix: "notes", pathStyle: true },
      publicBaseUrl: "https://notes.example.org",
    };
    const firstPage = { noteId: note.id, title: note.title, url: "https://notes.example.org/test.html", publishedAt: note.updatedAt };
    const file = { id: "chosen", noteId: note.id, name: "recipe.txt", size: 42, mimeType: "text/plain", image: false, available: true };
    let published = false;
    vi.spyOn(notePublishingClient, "available").mockReturnValue(true);
    const preview = vi.spyOn(notePublishingClient, "preview").mockImplementation(async () => ({
      note: (await mailClient.getNote(note.id))!, destination, publication: published ? firstPage : null, attachments: [file],
      maxAttachmentBytes: 1024, maxAttachments: 5,
    }));
    const summary = { ...note, preview: note.body, visitedAt: null };
    vi.spyOn(mailClient, "listPublishedNotes").mockImplementation(async () => published ? [summary] : []);
    const searchNotes = vi.spyOn(mailClient, "searchNotes").mockImplementation(async () => published ? [{
      id: note.id, title: note.title, dailyDate: note.dailyDate, matchSnippet: "New revision", trashed: false, starred: false,
    }] : []);
    const publish = vi.spyOn(notePublishingClient, "publish").mockImplementation(async () => {
      published = true;
      return firstPage;
    });
    const unpublish = vi.spyOn(notePublishingClient, "unpublish").mockImplementation(async () => { published = false; });
    const view = render(<NotesWorkspace request={{ kind: "note", id: 1, noteId: note.id }} />);
    expect(screen.queryByRole("tab", { name: "Published" })).not.toBeInTheDocument();
    const action = await screen.findByRole("button", { name: "Publish Note" });
    const body = screen.getByRole("textbox", { name: "Note text" });
    fireEvent.change(body, { target: { value: "**New revision** [[Private note|reference]]" } });
    fireEvent.click(action);

    const dialog = within(await screen.findByRole("dialog", { name: "Publish Note" }));
    expect(preview).toHaveBeenCalledWith(note.id);
    expect(dialog.getByText(note.title)).toBeInTheDocument();
    expect(dialog.queryByText("New revision")).not.toBeInTheDocument();
    expect(publish).not.toHaveBeenCalled();
    const attachment = dialog.getByRole("checkbox", { name: /recipe.txt/ });
    expect(attachment).not.toBeChecked();
    fireEvent.click(attachment);
    fireEvent.click(dialog.getByRole("button", { name: /^Publish$/ }));

    expect(await dialog.findByRole("textbox", { name: "Public Link" })).toHaveValue(firstPage.url);
    expect(publish).toHaveBeenCalledWith({
      noteId: note.id, expectedUpdatedAt: (await mailClient.getNote(note.id))?.updatedAt, destination,
      bodyHtml: expect.stringContaining("<strong>New revision</strong> reference"), attachmentIds: [file.id],
    });
    expect(dialog.getByRole("button", { name: "Update Published Copy" })).toBeEnabled();
    fireEvent.click(dialog.getByText("Close", { selector: "button" }));
    fireEvent.click(await screen.findByRole("tab", { name: "Published" }));
    const list = within(screen.getByRole("list", { name: "Published notes" }));
    expect(list.getByRole("button", { name: new RegExp(note.title) })).toHaveAttribute("aria-current", "true");

    fireEvent.change(searchInput(), { target: { value: "revision" } });
    await waitFor(() => expect(searchNotes).toHaveBeenCalledWith("revision", expect.any(Number), "published"));
    view.unmount();
    render(<NotesWorkspace />);
    expect(await screen.findByRole("tab", { name: "Published" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByRole("searchbox", { name: "Search Notes" })).toHaveValue("revision");

    fireEvent.click(await screen.findByRole("button", { name: "Publish Note" }));
    const reopened = within(await screen.findByRole("dialog", { name: "Publish Note" }));
    fireEvent.click(reopened.getByRole("button", { name: "Unpublish…" }));
    expect(unpublish).not.toHaveBeenCalled();
    const confirmation = within(reopened.getByRole("group", { name: "Unpublish note" }));
    fireEvent.click(confirmation.getByRole("button", { name: "Unpublish" }));
    await waitFor(() => expect(reopened.queryByRole("textbox", { name: "Public Link" })).toBeNull());
    expect(unpublish).toHaveBeenCalledWith(note.id);
    fireEvent.click(reopened.getByText("Close", { selector: "button" }));
    expect(await screen.findByRole("tab", { name: "All Notes" })).toHaveAttribute("aria-selected", "true");
    expect(screen.queryByRole("tab", { name: "Published" })).not.toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: "Note text" })).toHaveValue("**New revision** [[Private note|reference]]");
    expect(screen.getByRole("searchbox", { name: "Search Notes" })).toHaveValue("revision");
  });

  it("updates mounted backlinks after a save without rereading the editor or note lists", async () => {
    const note = await mailClient.createNote(uniqueTitle("Meeting notes"), "Draft");
    const reference: NoteReference = { version: 1, kind: "event", id: "meeting-a", account: "demo@example.com", calendar: "work" };
    const unrelated = { ...reference, id: "meeting-b" };
    const backlinks = vi.spyOn(mailClient, "noteBacklinks");
    const reads = [
      vi.spyOn(mailClient, "getNote"),
      vi.spyOn(mailClient, "listRecentNotes"),
      vi.spyOn(mailClient, "listStarredNotes"),
      vi.spyOn(mailClient, "listPublishedNotes"),
      vi.spyOn(mailClient, "listTrashedNotes"),
    ];
    render(<>
      <NotesWorkspace request={{ kind: "note", id: 1, noteId: note.id }} />
      <div data-testid="mounted-backlinks">
        <NoteBacklinks reference={reference} />
        <NoteBacklinks reference={reference} />
        <NoteBacklinks reference={unrelated} />
      </div>
    </>);
    const body = await screen.findByRole("textbox", { name: "Note text" });
    expect(body).toHaveValue("Draft");
    expect(backlinks.mock.calls).toEqual([[reference], [unrelated]]);
    for (const read of reads) read.mockClear();
    backlinks.mockClear();

    fireEvent.change(body, { target: { value: markdownEntityLink("Project sync", reference) } });
    fireEvent.blur(body);
    await waitFor(() => expect(within(screen.getByTestId("mounted-backlinks")).getAllByRole("region", { name: "Notes" })).toHaveLength(2));
    expect(backlinks).toHaveBeenCalledExactlyOnceWith(reference);
    for (const read of reads) expect(read).not.toHaveBeenCalled();
  });

  it("shows the shared formatting hints for selected note text", async () => {
    const note = await mailClient.createNote(uniqueTitle("Formatting hints"), "Select this");
    render(<NotesWorkspace request={{ kind: "note", id: 1, noteId: note.id }} />);
    await screen.findByRole("textbox", { name: "Note text" });
    expect(screen.queryByLabelText("Formatting shortcuts")).toBeNull();
    act(() => lastEditorProps.current!.onSelectionChange!(true));
    const hints = screen.getByLabelText("Formatting shortcuts");
    expect(hints).toHaveTextContent("Clear Formatting");
    expect(hints).toHaveTextContent("Normal Text");
    expect(hints.textContent!.indexOf("Clear Formatting")).toBeLessThan(hints.textContent!.indexOf("Strikethrough"));
    act(() => lastEditorProps.current!.onSelectionChange!(false));
    expect(screen.queryByLabelText("Formatting shortcuts")).toBeNull();
  });

  it("previews local formatting, saves only after apply, and keeps excluded notes local", async () => {
    const source = "## Supplies\n\n\n\\- Mulch\n\n- Spare tray\n\nOptional materials";
    const cleaned = "## Supplies\n\n- Mulch\n- Spare tray\n\nOptional materials";
    const note = await mailClient.createNote(uniqueTitle("Imported format"), source);
    await mailClient.setNoteExcludeFromAi(note.id, true);
    const suggest = vi.spyOn(mailClient, "suggestNoteLayout");
    const save = vi.spyOn(mailClient, "updateNote");
    render(<NotesWorkspace request={{ kind: "note", id: 1, noteId: note.id }} noteFormattingAi />);
    const open = await screen.findByRole("button", { name: "Cleanup formatting" });
    await waitFor(() => expect(open).toBeEnabled());
    expect(open).toHaveAttribute("title", "Cleanup formatting");
    fireEvent.click(open);
    const dialog = within(screen.getByRole("dialog", { name: "Cleanup formatting" }));
    expect(dialog.getByRole("region", { name: "Formatting changes" })).toBeVisible();
    expect(within(dialog.getByRole("region", { name: "Formatting after cleanup" })).getAllByRole("listitem").map((item) => item.textContent))
      .toEqual(["Mulch", "Spare tray"]);
    expect(dialog.queryByRole("textbox", { name: "Markdown after cleanup" })).toBeNull();
    fireEvent.click(dialog.getByRole("button", { name: "Show Markdown" }));
    expect(dialog.getByRole("textbox", { name: "Markdown after cleanup" })).toHaveValue(cleaned);
    expect(dialog.queryByRole("button", { name: "Suggest Formatting with AI" })).toBeNull();
    fireEvent.click(dialog.getByRole("button", { name: "Cancel" }));
    expect(screen.getByRole("textbox", { name: "Note text" })).toHaveValue(source);
    expect(save).not.toHaveBeenCalled();
    fireEvent.click(open);
    fireEvent.click(screen.getByRole("button", { name: "Apply Cleanup" }));
    const body = screen.getByRole("textbox", { name: "Note text" });
    expect(body).toHaveValue(cleaned);
    fireEvent.blur(body, { relatedTarget: document.body });
    await waitFor(async () => expect((await mailClient.getNote(note.id))?.body).toBe(cleaned));
    expect(suggest).not.toHaveBeenCalled();
  });

  it("requests AI layout only on click and blocks applying a stale preview", async () => {
    const source = "## Supplies\n\nOptional materials\n\nMulch";
    const note = await mailClient.createNote(uniqueTitle("Rough format"), source);
    saveAiProvider("openai");
    const suggest = vi.spyOn(mailClient, "suggestNoteLayout").mockResolvedValue([
      { line: 3, style: "subheading" }, { line: 5, style: "bullet" },
    ]);
    render(<NotesWorkspace request={{ kind: "note", id: 1, noteId: note.id }} noteFormattingAi />);
    const open = await screen.findByRole("button", { name: "Cleanup formatting" });
    await waitFor(() => expect(open).toBeEnabled());
    fireEvent.click(open);
    const dialog = within(screen.getByRole("dialog", { name: "Cleanup formatting" }));
    const ai = dialog.getByRole("button", { name: "Suggest Formatting with AI" });
    expect(ai).toHaveAccessibleDescription("Sends this note’s text to OpenAI to suggest headings, bullets, numbered lists, and quotes.");
    expect(suggest).not.toHaveBeenCalled();
    expect(dialog.getByRole("button", { name: "Apply Cleanup" })).toBeDisabled();
    fireEvent.click(ai);
    const suggestion = await dialog.findByRole("region", { name: "Formatting with AI suggestions" });
    expect(within(suggestion).getByRole("heading", { name: "Optional materials", level: 3 })).toBeVisible();
    expect(within(suggestion).getByRole("listitem")).toHaveTextContent("Mulch");
    expect(within(dialog.getByRole("region", { name: "Current formatting" })).queryByRole("heading", { level: 3 })).toBeNull();
    expect(dialog.getByRole("region", { name: "Formatting changes" })).toHaveFocus();
    fireEvent.click(dialog.getByRole("button", { name: "Show Markdown" }));
    expect(dialog.getByRole("textbox", { name: "Markdown after cleanup" })).toHaveValue("## Supplies\n\n### Optional materials\n\n- Mulch");
    expect(suggest).toHaveBeenCalledWith(note.id, { markdown: source, candidateLines: [3, 5] }, "openai", expect.any(String), null, "default");
    act(() => lastEditorProps.current!.onChange(source + "\n\nDesk lamp"));
    expect(dialog.getByRole("button", { name: "Apply Cleanup" })).toBeDisabled();
    fireEvent.click(dialog.getByRole("button", { name: "Cancel" }));
    expect(screen.getByRole("textbox", { name: "Note text" })).toHaveValue(source + "\n\nDesk lamp");
  });

  it("explains why AI formatting is unavailable when local cleanup finds nothing", async () => {
    const open = async (body: string, props: { noteFormattingAi?: boolean; onOpenAiSettings?(): void }, exclude = false) => {
      const note = await mailClient.createNote(uniqueTitle("Hint"), body);
      if (exclude) await mailClient.setNoteExcludeFromAi(note.id, true);
      const view = render(<NotesWorkspace request={{ kind: "note", id: 1, noteId: note.id }} {...props} />);
      const button = await screen.findByRole("button", { name: "Cleanup formatting" });
      await waitFor(() => expect(button).toBeEnabled());
      fireEvent.click(button);
      return { view, dialog: within(screen.getByRole("dialog", { name: "Cleanup formatting" })) };
    };
    const onOpenAiSettings = vi.fn();
    const setup = await open("Garden supplies", { onOpenAiSettings });
    expect(setup.dialog.getByRole("status")).toHaveTextContent("No local formatting changes found.");
    expect(setup.dialog.getByText(/AI formatting isn’t set up/)).toBeVisible();
    fireEvent.click(setup.dialog.getByRole("button", { name: "Open AI Settings" }));
    expect(onOpenAiSettings).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("dialog", { name: "Cleanup formatting" })).toBeNull();
    setup.view.unmount();

    const excluded = await open("Garden supplies", { noteFormattingAi: true, onOpenAiSettings }, true);
    expect(excluded.dialog.getByText("This note is excluded from AI, so only local cleanup is available.")).toBeVisible();
    expect(excluded.dialog.queryByRole("button", { name: /AI/ })).toBeNull();
    excluded.view.unmount();

    const structured = await open("## Supplies\n\n- Mulch", { noteFormattingAi: true });
    expect(structured.dialog.getByText("This note has no plain paragraphs for AI to turn into headings or lists.")).toBeVisible();
    expect(structured.dialog.queryByRole("button", { name: "Suggest Formatting with AI" })).toBeNull();
  });

  it("copies the open note as Markdown and HTML, then shows Copied", async () => {
    const note = await mailClient.createNote(uniqueTitle("Copy target"), "Buy **milk**");
    const write = vi.fn(async (_items: FakeClipboardItem[]) => undefined);
    stubClipboard(write, vi.fn(async (_text: string) => undefined));
    render(<NotesWorkspace request={{ kind: "note", id: 1, noteId: note.id }} />);
    const copy = await screen.findByRole("button", { name: "Copy Note" });
    expect(copy).toHaveAttribute("title", "Copy note as Markdown and formatted text");
    const cleanupButton = screen.getByRole("button", { name: "Cleanup formatting" });
    expect(cleanupButton.compareDocumentPosition(copy) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    fireEvent.click(copy);
    await waitFor(() => expect(write).toHaveBeenCalledTimes(1));
    const [item] = write.mock.calls[0]![0];
    await expect(item!.data["text/plain"]!.text()).resolves.toBe(`# ${note.title}\n\nBuy **milk**\n`);
    await expect(item!.data["text/html"]!.text()).resolves.toContain(`<h1>${note.title}</h1>`);
    await expect(item!.data["text/html"]!.text()).resolves.toContain("<strong>milk</strong>");
    expect(await screen.findByRole("button", { name: "Copied" })).toBeInTheDocument();
  });

  it("returns the Copy button to its icon after the check clears", async () => {
    const note = await mailClient.createNote(uniqueTitle("Copy revert"), "Text");
    const write = vi.fn(async (_items: FakeClipboardItem[]) => undefined);
    stubClipboard(write, vi.fn(async (_text: string) => undefined));
    render(<NotesWorkspace request={{ kind: "note", id: 1, noteId: note.id }} />);
    const copy = await screen.findByRole("button", { name: "Copy Note" });
    vi.useFakeTimers();
    try {
      fireEvent.click(copy);
      await act(async () => { await vi.advanceTimersByTimeAsync(0); });
      expect(screen.getByRole("button", { name: "Copied" })).toBeInTheDocument();
      await act(async () => { await vi.advanceTimersByTimeAsync(1500); });
      expect(screen.getByRole("button", { name: "Copy Note" })).toBeInTheDocument();
    } finally {
      vi.useRealTimers();
    }
    expect(write).toHaveBeenCalledTimes(1);
  });

  it("copies a daily note under its formatted date, including unsaved text", async () => {
    const write = vi.fn(async (_items: FakeClipboardItem[]) => undefined);
    stubClipboard(write, vi.fn(async (_text: string) => undefined));
    render(<NotesWorkspace />);
    const body = await screen.findByRole("textbox", { name: "Note text" });
    fireEvent.change(body, { target: { value: "Today's plans" } });
    fireEvent.click(screen.getByRole("button", { name: "Copy Note" }));
    await waitFor(() => expect(write).toHaveBeenCalledTimes(1));
    const [item] = write.mock.calls[0]![0];
    await expect(item!.data["text/plain"]!.text()).resolves.toBe(`# ${formatNoteDate(todayTarget().date)}\n\nToday's plans\n`);
    // Leave today's note as it was found; the shared store backs every test.
    fireEvent.change(body, { target: { value: "" } });
    fireEvent.blur(body, { relatedTarget: document.body });
    await waitFor(async () => expect((await mailClient.getDailyNote(todayTarget().date))?.body ?? "").toBe(""));
  });

  it("falls back to plain text when ClipboardItem is unavailable", async () => {
    const note = await mailClient.createNote(uniqueTitle("Copy fallback"), "Buy milk");
    const writeText = vi.fn(async (_text: string) => undefined);
    Reflect.deleteProperty(globalThis, "ClipboardItem");
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
    render(<NotesWorkspace request={{ kind: "note", id: 1, noteId: note.id }} />);
    fireEvent.click(await screen.findByRole("button", { name: "Copy Note" }));
    await waitFor(() => expect(writeText).toHaveBeenCalledWith(`# ${note.title}\n\nBuy milk\n`));
    expect(await screen.findByRole("button", { name: "Copied" })).toBeInTheDocument();
  });

  it("shows the clipboard error and no checkmark when the write is rejected", async () => {
    const note = await mailClient.createNote(uniqueTitle("Copy refused"), "Buy milk");
    const write = vi.fn(async (_items: FakeClipboardItem[]) => { throw new Error("Clipboard denied"); });
    stubClipboard(write, vi.fn(async (_text: string) => undefined));
    render(<NotesWorkspace request={{ kind: "note", id: 1, noteId: note.id }} />);
    fireEvent.click(await screen.findByRole("button", { name: "Copy Note" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Clipboard denied");
    expect(screen.queryByRole("button", { name: "Copied" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Copy Note" })).toBeInTheDocument();
  });

  it("copies a trashed note without offering Cleanup", async () => {
    const note = await mailClient.createNote(uniqueTitle("Copy trash"), "kept text");
    await mailClient.trashNote(note.id);
    const write = vi.fn(async (_items: FakeClipboardItem[]) => undefined);
    stubClipboard(write, vi.fn(async (_text: string) => undefined));
    render(<NotesWorkspace />);
    fireEvent.click(await screen.findByRole("button", { name: /^Trash/ }));
    const trash = within(await screen.findByRole("list", { name: "Trash" }));
    fireEvent.click(await trash.findByRole("button", { name: new RegExp(note.title) }));
    await screen.findByRole("region", { name: "Note in Trash" });
    expect(screen.queryByRole("button", { name: "Cleanup formatting" })).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Copy Note" }));
    await waitFor(() => expect(write).toHaveBeenCalledTimes(1));
  });

  it("copies through the Copy Note workspace command", async () => {
    const note = await mailClient.createNote(uniqueTitle("Copy command"), "Buy milk");
    const write = vi.fn(async (_items: FakeClipboardItem[]) => undefined);
    stubClipboard(write, vi.fn(async (_text: string) => undefined));
    shortcuts();
    render(<NotesWorkspace request={{ kind: "note", id: 1, noteId: note.id }} />);
    await screen.findByRole("button", { name: "Copy Note" });
    act(() => runWorkspaceCommand("notes.copy"));
    await waitFor(() => expect(write).toHaveBeenCalledTimes(1));
    expect(await screen.findByRole("button", { name: "Copied" })).toBeInTheDocument();
  });

  it("hides Copy when there is no title and the body is blank", async () => {
    const note = await mailClient.createNote(uniqueTitle("Copy empty"), "Text");
    render(<NotesWorkspace request={{ kind: "note", id: 1, noteId: note.id }} />);
    await screen.findByRole("button", { name: "Copy Note" });
    fireEvent.change(screen.getByRole("textbox", { name: "Title" }), { target: { value: "" } });
    fireEvent.change(screen.getByRole("textbox", { name: "Note text" }), { target: { value: "" } });
    await waitFor(() => expect(screen.queryByRole("button", { name: "Copy Note" })).not.toBeInTheDocument());
  });

  it("hides Copy for a daily note with nothing written yet", async () => {
    writeLastNoteTarget({ kind: "daily", date: "2031-09-14" });
    render(<NotesWorkspace />);
    const body = await screen.findByRole("textbox", { name: "Note text" });
    expect(screen.queryByRole("button", { name: "Copy Note" })).not.toBeInTheDocument();
    fireEvent.change(body, { target: { value: "Plans" } });
    expect(await screen.findByRole("button", { name: "Copy Note" })).toBeInTheDocument();
    fireEvent.change(body, { target: { value: "" } });
    fireEvent.blur(body, { relatedTarget: document.body });
    await waitFor(async () => expect((await mailClient.getDailyNote("2031-09-14"))?.body ?? "").toBe(""));
  });

  it("stars the open note without saving an unfinished title, and cycles its split with Tab", async () => {
    const note = await mailClient.createNote(uniqueTitle("Star target"), "Keep this body");
    vi.spyOn(mailClient, "listStarredNotes").mockImplementation(async () => {
      const current = await mailClient.getNote(note.id);
      return current?.starred && !current.trashed ? [{ ...current, preview: current.body, visitedAt: null }] : [];
    });
    shortcuts();
    const view = render(<NotesWorkspace request={{ kind: "note", id: 1, noteId: note.id }} />);
    const title = await screen.findByRole("textbox", { name: "Title" });
    await waitFor(() => expect(title).toHaveValue(note.title));
    expect(screen.queryByRole("tab", { name: "Starred" })).not.toBeInTheDocument();
    fireEvent.change(title, { target: { value: "Unfinished title" } });
    const save = vi.spyOn(mailClient, "updateNote");
    fireEvent.click(screen.getByRole("button", { name: "Star Note" }));
    const starred = await screen.findByRole("tab", { name: "Starred" });
    expect(screen.getByRole("tab", { name: "All Notes" })).toHaveAttribute("aria-selected", "true");
    expect(title).toHaveValue("Unfinished title");
    expect(save).not.toHaveBeenCalled();
    expect((await mailClient.getNote(note.id))?.title).toBe(note.title);
    const selectedRow = noteList().getByRole("button", { name: new RegExp(`^${note.title}`) });
    selectedRow.focus();
    fireEvent.keyDown(selectedRow, { key: "Tab" });
    expect(starred).toHaveAttribute("aria-selected", "true");
    expect(within(screen.getByRole("list", { name: "Starred notes" })).getByRole("button", { name: new RegExp(`^${note.title}`) })).toHaveAttribute("aria-current", "true");
    fireEvent.keyDown(starred, { key: "Tab", shiftKey: true });
    expect(screen.getByRole("tab", { name: "All Notes" })).toHaveAttribute("aria-selected", "true");
    title.focus();
    fireEvent.keyDown(title, { key: "Tab" });
    expect(screen.getByRole("tab", { name: "All Notes" })).toHaveAttribute("aria-selected", "true");
    fireEvent.click(starred);
    fireEvent.click(screen.getByRole("button", { name: "Unstar Note" }));
    await waitFor(() => expect(starred).not.toBeInTheDocument());
    expect(screen.getByRole("tab", { name: "All Notes" })).toHaveAttribute("aria-selected", "true");
    expect(title).toHaveValue("Unfinished title");
    expect(fireEvent.keyDown(document.body, { key: "Tab" })).toBe(true);
    view.unmount();
  });

  it("stars a list note without changing the open note and supports the focused-note shortcut", async () => {
    const open = await mailClient.createNote(uniqueTitle("Open while starring"), "Current text");
    const other = await mailClient.createNote(uniqueTitle("Star from list"), "Other text");
    shortcuts();
    render(<NotesWorkspace request={{ kind: "note", id: 1, noteId: open.id }} />);
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue(open.title));
    const row = await noteList().findByRole("button", { name: new RegExp(`^${other.title}`) });
    const actions = within(row.closest('[role="listitem"]')! as HTMLElement);
    fireEvent.click(actions.getByRole("button", { name: "Star", pressed: false }));
    await actions.findByRole("button", { name: "Unstar", pressed: true });
    expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue(open.title);
    expect(await screen.findByRole("tab", { name: "All Notes" })).toHaveAttribute("aria-selected", "true");
    fireEvent.keyDown(document.body, { key: "s" });
    await screen.findByRole("button", { name: "Unstar Note", pressed: true });
    expect((await mailClient.getNote(open.id))?.starred).toBe(true);
    await mailClient.setNoteStarred(open.id, false);
    await mailClient.setNoteStarred(other.id, false);
  });

  it("searches within Starred and restores that tab without focusing search", async () => {
    const note = await mailClient.createNote(uniqueTitle("Star search"), "starneedle");
    const other = await mailClient.createNote(uniqueTitle("Other star search"), "starneedle");
    await mailClient.setNoteStarred(note.id, true);
    const first = render(<NotesWorkspace />);
    fireEvent.click(await screen.findByRole("tab", { name: "Starred" }));
    fireEvent.change(searchInput(), { target: { value: "starneedle" } });
    const results = within(await screen.findByRole("list", { name: "Matching notes" }));
    await results.findByRole("button", { name: new RegExp(`^${note.title}`) });
    expect(results.queryByRole("button", { name: new RegExp(`^${other.title}`) })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Include Trash" })).not.toBeInTheDocument();
    first.unmount();
    render(<NotesWorkspace />);
    expect(await screen.findByRole("tab", { name: "Starred" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByRole("searchbox", { name: "Search Notes" })).toHaveValue("starneedle");
    expect(screen.getByRole("searchbox", { name: "Search Notes" })).not.toHaveFocus();
    fireEvent.click(screen.getByRole("button", { name: /Close Search/ }));
    expect(screen.queryByRole("searchbox", { name: "Search Notes" })).not.toBeInTheDocument();
    await screen.findByRole("list", { name: "Starred notes" });
    await mailClient.setNoteStarred(note.id, false);
  });

  it("pulls peer notes without replacing an unfinished title or body, selection, or search scope", async () => {
    let finish!: () => void;
    vi.mocked(refreshSyncedData).mockImplementationOnce(() => new Promise<void>((resolve) => { finish = resolve; }));
    const note = await mailClient.createNote(uniqueTitle("Refresh target"), "Original body");
    const update = vi.spyOn(mailClient, "updateNote");
    const searchNotes = vi.spyOn(mailClient, "searchNotes");
    const view = render(<NotesWorkspace request={{ kind: "note", id: 1, noteId: note.id }} />);
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue(note.title));
    fireEvent.change(searchInput(), { target: { value: note.title } });
    fireEvent.click(screen.getByRole("button", { name: "Include Trash" }));
    await screen.findByRole("list", { name: "Matching notes" });
    fireEvent.change(screen.getByRole("textbox", { name: "Title" }), { target: { value: "Unfinished rename" } });
    fireEvent.change(screen.getByRole("textbox", { name: "Note text" }), { target: { value: "Unfinished local body" } });
    fireEvent.wheel(view.container.querySelector(".notes-list-pane")!, { deltaY: -100 });
    expect(screen.getByText("Refreshing…")).toBeInTheDocument();
    await act(async () => { finish(); });
    await waitFor(() => expect(screen.queryByText("Refreshing…")).not.toBeInTheDocument());
    expect(searchInput()).toHaveValue(note.title);
    expect(screen.getByRole("button", { name: "Include Trash" })).toHaveAttribute("aria-pressed", "true");
    expect(searchNotes).toHaveBeenLastCalledWith(note.title, expect.any(Number), "all");
    expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue("Unfinished rename");
    expect(screen.getByRole("textbox", { name: "Note text" })).toHaveValue("Unfinished local body");
    expect(view.container.querySelector(".notes-list-select[aria-current='true']")).toHaveTextContent(note.title);
    expect(update).not.toHaveBeenCalled();
  });

  it("refreshes the current Notes search when it changes while device sync is pending", async () => {
    let finish!: () => void;
    vi.mocked(refreshSyncedData).mockImplementationOnce(() => new Promise<void>((resolve) => { finish = resolve; }));
    const note = await mailClient.createNote(uniqueTitle("Search refresh"), "Keep my note");
    const search = vi.spyOn(mailClient, "searchNotes");
    const view = render(<NotesWorkspace request={{ kind: "note", id: 1, noteId: note.id }} />);
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue(note.title));
    fireEvent.change(searchInput(), { target: { value: "old search" } });
    fireEvent.wheel(view.container.querySelector(".notes-list-pane")!, { deltaY: -100 });
    fireEvent.change(searchInput(), { target: { value: note.title } });
    await act(async () => { finish(); });
    await waitFor(() => expect(screen.queryByText("Refreshing…")).not.toBeInTheDocument());
    expect(search).toHaveBeenLastCalledWith(note.title, expect.any(Number), "active");
    expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue(note.title);
  });

  it("converts checklists and tasks explicitly while retaining item identity", async () => {
    const note = await mailClient.createNote(uniqueTitle("Mixed items"), "- [ ] Local only\n- (x) Shared task\n");
    const original = (await mailClient.listNoteTasks()).find((task) => task.noteId === note.id)!;
    render(<NotesWorkspace request={{ kind: "note", id: 1, noteId: note.id }} />);
    await screen.findByRole("region", { name: "Checklists and tasks" });
    const context = () => within(screen.getByRole("region", { name: "Checklists and tasks" }));
    const convert = async (label: string) => {
      await waitFor(() => expect(context().getByRole("checkbox", { name: /: Local only$/ })).toBeEnabled());
      fireEvent.click(context().getByRole("button", { name: "Actions for Local only" }));
      const action = screen.getByRole("menuitem", { name: label });
      expect(action).toBeEnabled();
      fireEvent.click(action);
    };
    fireEvent.click(context().getByRole("checkbox", { name: "Checklist: Local only" }));
    await waitFor(async () => expect((await mailClient.getNote(note.id))?.body).toContain("- [x] Local only"));
    expect((await mailClient.listNoteTasks()).filter((task) => task.noteId === note.id)).toHaveLength(1);
    fireEvent.click(await context().findByRole("button", { name: "Completed · 2" }));
    await convert("Convert to Task");
    await waitFor(async () => expect((await mailClient.listNoteTasks()).filter((task) => task.noteId === note.id)).toHaveLength(2));
    const promoted = (await mailClient.listNoteTasks()).find((task) => task.noteId === note.id && task.title === "Local only")!;
    expect(promoted.checked).toBe(true);
    await convert("Convert to Checklist");
    await waitFor(async () => expect((await mailClient.listNoteTasks()).filter((task) => task.noteId === note.id)).toHaveLength(1));
    expect((await mailClient.listNoteTasks()).find((task) => task.noteId === note.id)?.markerId).toBe(original.markerId);
    await convert("Convert to Task");
    await waitFor(async () => expect((await mailClient.listNoteTasks()).find((task) => task.noteId === note.id && task.title === "Local only")?.markerId).toBe(promoted.markerId));
  });

  it("resizes the note list from its divider, keeps the width, and leaves the list's arrows alone", async () => {
    const innerWidth = Object.getOwnPropertyDescriptor(window, "innerWidth");
    Object.defineProperty(window, "innerWidth", { value: 1600, configurable: true });
    try {
      shortcuts();
      const { container } = render(<NotesWorkspace />);
      const today = await screen.findByRole("button", { name: /^Today/ });
      const handle = screen.getByRole("separator", { name: "Resize note list" });
      expect(handle).toHaveAttribute("aria-controls", "notes-list-pane");
      expect(handle).toHaveAttribute("aria-valuemin", "200");
      expect(handle).toHaveAttribute("aria-valuemax", "480");
      const body = container.querySelector<HTMLElement>(".notes-workspace-body")!;
      const width = () => body.style.getPropertyValue("--notes-list-width");
      expect(width()).toBe("280px");
      fireEvent.keyDown(handle, { key: "ArrowRight", shiftKey: true });
      expect(width()).toBe("320px");
      expect(today).toHaveAttribute("aria-current", "true");
      fireEvent.keyDown(handle, { key: "End" });
      expect(width()).toBe("480px");
      handle.setPointerCapture = vi.fn();
      handle.releasePointerCapture = vi.fn();
      fireEvent.pointerDown(handle, { button: 0, pointerId: 1, clientX: 480 });
      fireEvent.pointerMove(handle, { pointerId: 1, clientX: 380 });
      fireEvent.pointerUp(handle, { pointerId: 1, clientX: 380 });
      expect(width()).toBe("380px");
      await waitFor(() => expect(localStorage.getItem("threestrands.noteListWidth")).toBe("380"));
      cleanup();
      const again = render(<NotesWorkspace />);
      await screen.findByRole("button", { name: /^Today/ });
      expect(again.container.querySelector<HTMLElement>(".notes-workspace-body")!.style.getPropertyValue("--notes-list-width")).toBe("380px");
      fireEvent.dblClick(screen.getByRole("separator", { name: "Resize note list" }));
      expect(again.container.querySelector<HTMLElement>(".notes-workspace-body")!.style.getPropertyValue("--notes-list-width")).toBe("280px");
    } finally {
      if (innerWidth) Object.defineProperty(window, "innerWidth", innerWidth);
    }
  });

  it("opens on today's note without taking focus or writing anything", async () => {
    const update = vi.spyOn(mailClient, "updateNote");
    const daily = vi.spyOn(mailClient, "saveDailyNote");
    const create = vi.spyOn(mailClient, "createNote");
    render(<NotesWorkspace />);
    const today = await screen.findByRole("button", { name: /^Today/ });
    expect(today).toHaveTextContent(formatNoteDate(todayTarget().date));
    expect(today).toHaveAttribute("aria-current", "true");
    expect(await screen.findByRole("textbox", { name: "Note text" })).toHaveValue("");
    expect(screen.getByRole("heading", { level: 2, name: formatNoteDate(todayTarget().date) })).toBeInTheDocument();
    expect(document.body).toHaveFocus();
    expect(update).not.toHaveBeenCalled();
    expect(daily).not.toHaveBeenCalled();
    expect(create).not.toHaveBeenCalled();
  });

  it("imports a Markdown file beside New Note, saves current edits, and opens the new note", async () => {
    const current = await mailClient.createNote(uniqueTitle("Before import"), "Original");
    const imported = await mailClient.createNote(uniqueTitle("Imported file"), "**Imported Markdown**\n");
    const choose = vi.spyOn(mailClient, "importNoteFile").mockImplementation(async () => {
      expect((await mailClient.getNote(current.id))?.body).toBe("Keep these edits");
      return imported;
    });
    render(<NotesWorkspace request={{ kind: "note", id: 1, noteId: current.id }} />);
    const text = await screen.findByRole("textbox", { name: "Note text" });
    await waitFor(() => expect(text).toHaveValue("Original"));
    fireEvent.change(text, { target: { value: "Keep these edits" } });
    fireEvent.change(searchInput(), { target: { value: "No matching imported title" } });
    const button = screen.getByRole("button", { name: "Import Note" });
    expect(screen.getByRole("button", { name: "New Note" }).nextElementSibling).toBe(button);
    fireEvent.click(button);
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue(imported.title));
    expect(screen.getByRole("textbox", { name: "Note text" })).toHaveValue(imported.body);
    expect(searchInput()).toHaveValue("");
    expect(noteList().getByRole("button", { name: new RegExp(imported.title) })).toHaveAttribute("aria-current", "true");
    expect(choose).toHaveBeenCalledTimes(1);
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Note text" })).toHaveFocus());
  });

  it.each(["cancel", "error"])("keeps the open note when file import ends with %s", async (result) => {
    const current = await mailClient.createNote(uniqueTitle("Import stays here"), "Current body");
    const choose = vi.spyOn(mailClient, "importNoteFile");
    if (result === "cancel") choose.mockResolvedValue(null);
    else choose.mockRejectedValue(new Error("Not readable as text."));
    render(<NotesWorkspace request={{ kind: "note", id: 1, noteId: current.id }} />);
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Note text" })).toHaveValue(current.body));
    fireEvent.click(screen.getByRole("button", { name: "Import Note" }));
    await waitFor(() => expect(choose).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(screen.getByRole("button", { name: "Import Note" })).toBeEnabled());
    expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue(current.title);
    expect(screen.getByRole("textbox", { name: "Note text" })).toHaveValue(current.body);
    if (result === "error") expect(screen.getByRole("alert")).toHaveTextContent("Not readable as text.");
    else expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("refuses to start import when the current note cannot save", async () => {
    const current = await mailClient.createNote(uniqueTitle("Unsaved before import"), "Original");
    const choose = vi.spyOn(mailClient, "importNoteFile").mockResolvedValue(null);
    vi.spyOn(mailClient, "updateNote").mockRejectedValue(new Error("Save unavailable"));
    render(<NotesWorkspace request={{ kind: "note", id: 1, noteId: current.id }} />);
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Note text" })).toHaveValue("Original"));
    fireEvent.change(screen.getByRole("textbox", { name: "Note text" }), { target: { value: "Unsaved draft" } });
    fireEvent.click(screen.getByRole("button", { name: "Import Note" }));
    await screen.findByText("This note has changes that weren't saved. Resolve them before importing a note.");
    expect(choose).not.toHaveBeenCalled();
    expect(screen.getByRole("textbox", { name: "Note text" })).toHaveValue("Unsaved draft");
  });

  it("prevents duplicate imports and saves typing made while the picker was open", async () => {
    const current = await mailClient.createNote(uniqueTitle("Typing during import"), "Original");
    const imported = await mailClient.createNote(uniqueTitle("Chosen file"), "Imported");
    let finish!: (note: Note) => void;
    const choose = vi.spyOn(mailClient, "importNoteFile").mockImplementation(() => new Promise((resolve) => { finish = resolve; }));
    render(<NotesWorkspace request={{ kind: "note", id: 1, noteId: current.id }} />);
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Note text" })).toHaveValue("Original"));
    const button = screen.getByRole("button", { name: "Import Note" });
    fireEvent.click(button);
    await waitFor(() => expect(choose).toHaveBeenCalledTimes(1));
    expect(button).toBeDisabled();
    fireEvent.click(button);
    fireEvent.change(screen.getByRole("textbox", { name: "Note text" }), { target: { value: "Typed during import" } });
    await act(async () => finish(imported));
    await waitFor(() => expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue(imported.title));
    expect((await mailClient.getNote(current.id))?.body).toBe("Typed during import");
    expect(choose).toHaveBeenCalledTimes(1);
  });
});
