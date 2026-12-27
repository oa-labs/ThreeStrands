import { refreshSyncedData } from "./refreshSyncedData";
import { StrictMode } from "react";
import { useWorkspaces } from "./useWorkspaces";
import { useCalendarAccounts } from "./useCalendarAccounts";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { installTestShortcuts } from "./test/commandContext";
import { runWorkspaceCommand } from "./workspaceCommands";
import { mailClient } from "./data/client";
import { notePublishingClient } from "./notePublishingClient";
import { NOTE_VISIT_DELAY_MS, NotesWorkspace, relinkMessage } from "./NotesWorkspace";
import { lastEditorProps } from "./test/NoteEditorStub";
import { saveAiProvider } from "./aiSettings";
import { formatDateTime, formatTimeOrDate } from "./dateFormatting";
import { formatNoteDate } from "./noteDates";
import { noteTitleKey as noteTitleKeyOf } from "./noteWikiLinks";
import type { CalendarOption, ContactProfile, Note, ScheduleEvent } from "./domain";
import { clearScheduleCache } from "./calendarScheduleCache";
import { todayTarget, writeLastNoteTarget } from "./noteDrafts";
import { markdownEntityLink } from "./noteEntities";
import { replicatedSyncConflicts, replicatedSyncDeviceRoster, replicatedSyncResolveConflict, type FrontierConflict } from "./replicatedSync";

vi.mock("./refreshSyncedData", () => ({ refreshSyncedData: vi.fn(async () => {}) }));

// The editor has its own tests; here a text box stands in for it.
vi.mock("./NoteEditor", () => import("./test/NoteEditorStub"));
vi.mock("./replicatedSync", async (original) => ({
  ...await original<typeof import("./replicatedSync")>(),
  replicatedSyncConflicts: vi.fn(async () => []),
  replicatedSyncDeviceRoster: vi.fn(async () => []),
  replicatedSyncResolveConflict: vi.fn(async () => {}),
}));

let counter = 0;
const uniqueTitle = (label: string) => `${label} ${++counter}`;

function shortcuts(overrides = {}) {
  return installTestShortcuts({ focusedPane: "notes", focusSearch: () => runWorkspaceCommand("notes.search"), ...overrides });
}

function searchInput() {
  if (!screen.queryByRole("searchbox", { name: "Search Notes" })) act(() => runWorkspaceCommand("notes.search"));
  return screen.getByRole("searchbox", { name: "Search Notes" });
}

const noteList = () => within(screen.getByRole("list", { name: "Notes" }));

const previousClipboard = Object.getOwnPropertyDescriptor(navigator, "clipboard");
const previousClipboardItem = Object.getOwnPropertyDescriptor(globalThis, "ClipboardItem");

class FakeClipboardItem {
  constructor(readonly data: Record<string, Blob>) {}
}

function restoreClipboard() {
  if (previousClipboard) Object.defineProperty(navigator, "clipboard", previousClipboard);
  else Reflect.deleteProperty(navigator, "clipboard");
  if (previousClipboardItem) Object.defineProperty(globalThis, "ClipboardItem", previousClipboardItem);
  else Reflect.deleteProperty(globalThis, "ClipboardItem");
}

function stubClipboard(write: (items: FakeClipboardItem[]) => Promise<void>, writeText: (text: string) => Promise<void>) {
  Object.defineProperty(globalThis, "ClipboardItem", { configurable: true, value: FakeClipboardItem });
  Object.defineProperty(navigator, "clipboard", { configurable: true, value: { write, writeText } });
}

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
      act(() => runWorkspaceCommand("notes.write"));
      await act(() => new Promise(requestAnimationFrame));
      expect(screen.getByRole("textbox", { name: "Note text" })).not.toHaveFocus();

      fireEvent.click(within(banner).getByRole("button", { name: "Restore" }));
      await waitFor(() => expect(screen.queryByRole("region", { name: "Note in Trash" })).not.toBeInTheDocument());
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
      fireEvent.click(banner.getByRole("button", { name: "Keep Unstarred" }));

      await waitFor(() => expect(screen.getByRole("button", { name: "Star Note" })).toBeEnabled());
      expect(resolve).toHaveBeenCalledWith(starConflict, starConflict.candidates[1]);
      expect(screen.queryByRole("region", { name: "Note star conflict" })).not.toBeInTheDocument();
      expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue(note.title);
      expect(screen.getByRole("textbox", { name: "Note text" })).toHaveValue(note.body);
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
  describe("links", () => {
    const rail = () => within(screen.getByRole("complementary", { name: "Note context" }));
    const openNote = async (id: string, props: Partial<Parameters<typeof NotesWorkspace>[0]> = {}) => {
      writeLastNoteTarget({ kind: "note", id });
      render(<NotesWorkspace {...props} />);
      const note = await mailClient.getNote(id);
      await waitFor(() => expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue(note!.title));
    };

    it("lists backlinks with their line as text and opens the linking note", async () => {
      const target = await mailClient.createNote(uniqueTitle("Hub"), "");
      const linking = await mailClient.createNote(uniqueTitle("Spoke"), `Intro\nTalked about [[${target.title.toUpperCase()}]] today`);
      const meeting = await mailClient.createNote(uniqueTitle("Meeting line"), `- [3:00 pm](threestrands:event/%7B%22id%22%3A%22e%22%7D) met with [Dana](threestrands:contact/%7B%7D) for [[${target.title}|the hub]]`);
      await openNote(target.id);
      const backlinks = await rail().findByRole("region", { name: /Backlinks/ });
      const links = rail().getByRole("region", { name: "Links" });
      const toggle = within(links).getByRole("button", { name: "Links" });
      expect(links.nextElementSibling).toBe(backlinks);
      expect(toggle).toHaveAttribute("aria-expanded", "true");
      fireEvent.click(toggle);
      expect(links.querySelector(":scope > div[hidden]")).toBeInTheDocument();
      expect(backlinks).toBeVisible();
      const section = within(backlinks);
      expect(await section.findByRole("button", { name: new RegExp(meeting.title) })).toHaveTextContent(/3:00 pm met with Dana for the hub$/);
      const row = section.getByRole("button", { name: new RegExp(linking.title) });
      expect(row).toHaveTextContent(`Talked about ${target.title.toUpperCase()} today`);
      fireEvent.click(row);
      await waitFor(() => expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue(linking.title));
    });

    it("creates an unlinked note when chosen, and opens a day for a date link", async () => {
      const missing = uniqueTitle("Someday");
      const note = await mailClient.createNote(uniqueTitle("Ideas"), `Next: [[${missing}]] and [[2026-11-10]]`);
      await openNote(note.id);
      const section = within(await rail().findByRole("region", { name: /Unlinked/ }));
      expect(section.getByRole("button", { name: new RegExp(formatNoteDate("2026-11-10")) })).toBeInTheDocument();
      fireEvent.click(section.getByRole("button", { name: new RegExp(missing) }));
      await waitFor(() => expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue(missing));
      expect(await mailClient.findNoteByTitle(missing)).not.toBeNull();

      act(() => lastEditorProps.current!.onOpenLink!("2026-11-10"));
      await waitFor(() => expect(screen.getByRole("heading", { level: 2, name: formatNoteDate("2026-11-10") })).toBeInTheDocument());
      expect(await mailClient.getDailyNote("2026-11-10")).toBeNull();
    });

    it("follows a link to an existing note by title, ignoring case and spacing", async () => {
      const target = await mailClient.createNote(uniqueTitle("Existing target"), "");
      const note = await mailClient.createNote(uniqueTitle("Source"), "");
      const create = vi.spyOn(mailClient, "createNote");
      await openNote(note.id);
      act(() => lastEditorProps.current!.onOpenLink!(`  ${target.title.toLowerCase().replace(" ", "   ")} `));
      await waitFor(() => expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue(target.title));
      expect(create).not.toHaveBeenCalled();
    });

    it("offers other notes in the link picker", async () => {
      const other = await mailClient.createNote(uniqueTitle("Pickable"), "");
      const note = await mailClient.createNote(uniqueTitle("Pickable self"), "");
      await openNote(note.id);
      // The workspace learns which note is open in an effect after the title
      // shows, so search again until it has.
      await waitFor(async () => {
        const found = (await lastEditorProps.current!.onSearchLinks!("pickable")).map((item) => item.title);
        expect(found).toContain(other.title);
        expect(found).not.toContain(note.title);
      });
    });

    it("searches contacts, conversations, and tasks for @, with a bounded preview for each", async () => {
      const note = await mailClient.createNote(uniqueTitle("Mention search"), "");
      const choices = vi.spyOn(mailClient, "noteLinkChoices").mockImplementation(async (kind) => Array.from({ length: 12 }, (_, index) => ({
        label: `${kind} ${index}`, detail: "me@example.com", reference: kind === "contact"
          ? { version: 1, kind, id: `person${index}@example.com` }
          : { version: 1, kind, id: `thread-${index}`, account: "me@example.com" },
      })));
      await openNote(note.id);
      const found = await lastEditorProps.current!.onSearchEntities!("Ada");
      expect(choices.mock.calls).toEqual([["contact", "Ada"], ["conversation", "Ada"], ["task", "Ada"]]);
      expect(found.filter((item) => item.reference.kind === "contact")).toHaveLength(8);
      expect(found.filter((item) => item.reference.kind === "conversation")).toHaveLength(8);
      expect(found.filter((item) => item.reference.kind === "task")).toHaveLength(8);
    });

    it("inserts a contact from Link to… as a Markdown reference and lists it under People", async () => {
      const note = await mailClient.createNote(uniqueTitle("Mention picker"), "Lunch with ");
      const reference = { version: 1 as const, kind: "contact" as const, id: "ada.picker@example.com", contact: "ada-picker" };
      vi.spyOn(mailClient, "noteLinkChoices").mockImplementation(async (kind) => kind === "contact" ? [{ label: "Ada Picker", detail: reference.id, reference }] : []);
      vi.spyOn(mailClient, "resolveNoteContact").mockResolvedValue("ada-picker");
      vi.spyOn(mailClient, "getContactProfile").mockResolvedValue({ id: "ada-picker", displayName: "Ada Picker", addresses: [reference.id] } as ContactProfile);
      await openNote(note.id, { onOpenContact: vi.fn() });
      fireEvent.click(rail().getByRole("button", { name: "Add link" }));
      const picker = within(await screen.findByRole("dialog", { name: "Link to…" }));
      fireEvent.change(picker.getByRole("combobox", { name: "Kind" }), { target: { value: "contact" } });
      fireEvent.click(await picker.findByRole("button", { name: /Ada Picker/ }));
      await waitFor(() => expect(screen.queryByRole("dialog", { name: "Link to…" })).not.toBeInTheDocument());
      expect(screen.getByRole("textbox", { name: "Note text" })).toHaveValue(`Lunch with ${markdownEntityLink("Ada Picker", reference)}`);
      fireEvent.keyDown(screen.getByRole("textbox", { name: "Note text" }), { key: "Escape" });
      await waitFor(async () => expect((await mailClient.getNote(note.id))?.body).toContain(markdownEntityLink("Ada Picker", reference)));
      expect(await rail().findByRole("region", { name: "People" })).toBeInTheDocument();
    });

    it("lists linked people who are saved contacts and opens them in Contacts", async () => {
      const note = await mailClient.createNote(uniqueTitle("Met"), "Lunch with [[Ada  Lovelace]] and [[Nobody Known]]");
      vi.spyOn(mailClient, "listContactProfiles").mockImplementation(async (query) => noteTitleKeyOf(query ?? "") === "ada lovelace"
        ? [{ id: "c-ada", displayName: "Ada Lovelace", company: "Analytical Engines", addresses: ["ada@example.com"] } as ContactProfile]
        : [{ id: "c-near", displayName: "Nobody Else", company: null, addresses: [] } as unknown as ContactProfile]);
      const onOpenContact = vi.fn();
      await openNote(note.id, { onOpenContact });
      const people = within(await rail().findByRole("region", { name: /People/ }));
      expect(people.queryByRole("button", { name: /Nobody/ })).not.toBeInTheDocument();
      fireEvent.click(people.getByRole("button", { name: /Ada Lovelace/ }));
      expect(onOpenContact).toHaveBeenCalledWith("c-ada");
    });

    it("lists contact links under People rather than Links, once per contact", async () => {
      const pete = markdownEntityLink("Pete B", { version: 1, kind: "contact", id: "pete@example.com", contact: "c-pete" });
      const peteAgain = markdownEntityLink("Pete", { version: 1, kind: "contact", id: "pete@example.com" });
      const frank = markdownEntityLink("Frank", { version: 1, kind: "contact", id: "frank@example.com" });
      const thread = markdownEntityLink("Agenda", { version: 1, kind: "conversation", id: "thread-a", account: "acct-1" });
      const note = await mailClient.createNote(uniqueTitle("Standup"), `- met with ${pete}, ${frank} for ${thread}\n- ${peteAgain}`);
      const resolve = vi.spyOn(mailClient, "resolveNoteContact").mockImplementation(async (reference) => reference.id === "pete@example.com" ? "c-pete" : null);
      vi.spyOn(mailClient, "getContactProfile").mockImplementation(async (id) => id === "c-pete" ? { id: "c-pete", displayName: "Pete Brown", company: null, addresses: ["pete@example.com"] } as unknown as ContactProfile : null);
      const onOpenContact = vi.fn();
      await openNote(note.id, { onOpenContact });
      const people = within(await rail().findByRole("region", { name: /People/ }));
      expect(people.getAllByRole("button", { name: /Pete Brown/ })).toHaveLength(1);
      expect(people.queryByRole("button", { name: /Frank/ })).not.toBeInTheDocument();
      expect(resolve).toHaveBeenCalledTimes(2);
      const links = within(rail().getByRole("region", { name: /Links/ }));
      expect(links.getByRole("button", { name: /Agenda/ })).toBeInTheDocument();
      expect(links.queryByRole("button", { name: /Pete|Frank/ })).not.toBeInTheDocument();
      fireEvent.click(people.getByRole("button", { name: /Pete Brown/ }));
      expect(onOpenContact).toHaveBeenCalledWith("c-pete");
    });

    it("lists what the note links to, and adds a link from the Links section or the command", async () => {
      const href = markdownEntityLink("Quarterly plan", { version: 1, kind: "conversation", id: "thread-q", account: "acct-1" });
      const note = await mailClient.createNote(uniqueTitle("Linked"), `See ${href}`);
      await openNote(note.id);
      // Wait for the saved links before capturing the section: loading replaces
      // the compact empty-state action with the populated Links section.
      expect(await rail().findByRole("button", { name: /Quarterly plan/ })).toBeInTheDocument();
      const links = within(rail().getByRole("region", { name: "Links" }));
      fireEvent.click(links.getByRole("button", { name: "Link to…" }));
      const picker = await screen.findByRole("dialog", { name: "Link to…" });
      fireEvent.keyDown(picker, { key: "Escape" });
      await waitFor(() => expect(screen.queryByRole("dialog", { name: "Link to…" })).not.toBeInTheDocument());
      act(() => runWorkspaceCommand("notes.link"));
      expect(await screen.findByRole("dialog", { name: "Link to…" })).toBeInTheDocument();
    });

    it("saves a renamed title when the field is left and says what happened to links", async () => {
      const target = await mailClient.createNote(uniqueTitle("Before"), "");
      const linking = await mailClient.createNote(uniqueTitle("Mentions"), `See [[${target.title}]]`);
      await openNote(target.id);
      const title = screen.getByRole("textbox", { name: "Title" });
      const renamed = uniqueTitle("After");
      fireEvent.change(title, { target: { value: renamed } });
      fireEvent.blur(title);
      expect(await screen.findByText("Updated links in 1 note.")).toHaveAttribute("role", "status");
      expect((await mailClient.getNote(linking.id))?.body).toBe(`See [[${renamed}]]`);
    });

    it("describes links a rename couldn't update", () => {
      expect(relinkMessage({ updated: 0, keptOldLink: [] })).toBeNull();
      expect(relinkMessage({ updated: 2, keptOldLink: ["Full", "2026-11-09"] })).toBe(
        `Updated links in 2 notes. “Full”, ${formatNoteDate("2026-11-09")} keep the old link, because changing them would make them too long to sync or would settle a conflict.`,
      );
    });
  });

  describe("Daily notes by date", () => {
    const longDate = (date: string) => new Intl.DateTimeFormat(undefined, { weekday: "long", month: "long", day: "numeric", year: "numeric" }).format(new Date(`${date}T12:00:00`));
    const calendar = () => within(screen.getByRole("region", { name: "Calendar" }));
    const dayHeading = (date: string) => screen.findByRole("heading", { level: 2, name: formatNoteDate(date) });
    const calendars: CalendarOption[] = [{ id: "primary", accountId: "cal@example.com", name: "Work", primary: true, selected: true, writable: true }];
    const meeting = (date: string, title: string, hour: number): ScheduleEvent => ({
      id: `${date}-${title}`, accountId: "cal@example.com", calendarId: "primary", title, allDay: false,
      start: new Date(`${date}T${String(hour).padStart(2, "0")}:00:00`).toISOString(), end: new Date(`${date}T${String(hour + 1).padStart(2, "0")}:00:00`).toISOString(),
    });
    afterEach(() => clearScheduleCache());

    it("opens any day's note from the rail's month and marks the days whose note has text", async () => {
      await mailClient.saveDailyNote("2031-03-04", "Standup", null);
      await mailClient.saveDailyNote("2031-03-10", "Moved to Trash", null);
      await mailClient.trashNote("daily:2031-03-10");
      writeLastNoteTarget({ kind: "daily", date: "2031-03-12" });
      const update = vi.spyOn(mailClient, "saveDailyNote");
      render(<NotesWorkspace />);
      await dayHeading("2031-03-12");
      expect(calendar().getByRole("grid", { name: "March 2031" })).toBeInTheDocument();
      expect(calendar().getByRole("gridcell", { selected: true })).toHaveTextContent(/^12$/);
      const marked = await calendar().findByRole("button", { name: `${longDate("2031-03-04")}, has a note` });
      expect(calendar().getByRole("button", { name: longDate("2031-03-10") })).toBeInTheDocument();
      expect(calendar().getByRole("button", { name: longDate("2031-03-12") })).toBeInTheDocument();
      // The month on the page never takes focus on its own.
      expect(document.body).toHaveFocus();

      fireEvent.click(marked);
      await dayHeading("2031-03-04");
      await waitFor(() => expect(screen.getByRole("textbox", { name: "Note text" })).toHaveValue("Standup"));
      expect(calendar().getByRole("gridcell", { selected: true })).toHaveTextContent(/^4$/);
      expect(update).not.toHaveBeenCalled();

      // Paging the month opens nothing.
      fireEvent.click(calendar().getByRole("button", { name: "Next Month" }));
      expect(calendar().getByRole("grid", { name: "April 2031" })).toBeInTheDocument();
      expect(screen.getByRole("heading", { level: 2, name: formatNoteDate("2031-03-04") })).toBeInTheDocument();
      fireEvent.click(calendar().getByRole("button", { name: "Previous Month" }));

      // Writing in a day marks it.
      fireEvent.click(calendar().getByRole("button", { name: longDate("2031-03-12") }));
      await dayHeading("2031-03-12");
      const body = screen.getByRole("textbox", { name: "Note text" });
      fireEvent.change(body, { target: { value: "Written today" } });
      fireEvent.blur(body);
      expect(await calendar().findByRole("button", { name: `${longDate("2031-03-12")}, has a note` })).toBeInTheDocument();
    });

    it("moves the month with the keyboard and opens the day chosen with Enter", async () => {
      writeLastNoteTarget({ kind: "daily", date: "2031-05-30" });
      shortcuts();
      render(<NotesWorkspace />);
      await dayHeading("2031-05-30");
      const grid = calendar().getByRole("grid", { name: "May 2031" });
      calendar().getByRole("button", { name: longDate("2031-05-30") }).focus();
      fireEvent.keyDown(grid, { key: "ArrowRight" });
      fireEvent.keyDown(grid, { key: "ArrowRight" });
      const june = calendar().getByRole("button", { name: longDate("2031-06-01") });
      expect(june).toHaveFocus();
      expect(calendar().getByRole("grid", { name: "June 2031" })).toBeInTheDocument();
      // Arrows in the month move its days, not the note list.
      expect(screen.getByRole("heading", { level: 2, name: formatNoteDate("2031-05-30") })).toBeInTheDocument();
      fireEvent.click(june);
      await dayHeading("2031-06-01");
    });

    it("steps to the previous and next day from the title and with - and =, and goes to today with t", async () => {
      const toggleSchedule = vi.fn();
      shortcuts({ toggleSchedule });
      writeLastNoteTarget({ kind: "daily", date: "2031-01-01" });
      render(<NotesWorkspace />);
      await dayHeading("2031-01-01");
      fireEvent.click(screen.getByRole("button", { name: "Previous Day" }));
      await dayHeading("2030-12-31");
      fireEvent.click(screen.getByRole("button", { name: "Next Day" }));
      await dayHeading("2031-01-01");
      fireEvent.keyDown(window, { key: "=" });
      await dayHeading("2031-01-02");
      fireEvent.keyDown(window, { key: "-" });
      fireEvent.keyDown(window, { key: "-" });
      await dayHeading("2030-12-31");
      expect(calendar().getByRole("grid", { name: "December 2030" })).toBeInTheDocument();
      fireEvent.keyDown(window, { key: "t" });
      await dayHeading(todayTarget().date);
      expect(screen.getByRole("button", { name: /^Today/ })).toHaveAttribute("aria-current", "true");
      expect(toggleSchedule).not.toHaveBeenCalled();
      fireEvent.click(calendar().getByRole("button", { name: "Next Month" }));
      fireEvent.click(calendar().getByRole("button", { name: "Jump to Today" }));
      await waitFor(() => expect(calendar().getByRole("gridcell", { selected: true })).toHaveTextContent(new RegExp(`^${Number(todayTarget().date.slice(8))}$`)));
      fireEvent.click(calendar().getByRole("button", { name: "Previous Month" }));
      fireEvent.keyDown(window, { key: "t" });
      await waitFor(() => expect(calendar().getByRole("gridcell", { selected: true })).toHaveTextContent(new RegExp(`^${Number(todayTarget().date.slice(8))}$`)));
    });

    it("keeps the day arrows and keys to daily notes", async () => {
      const note = await mailClient.createNote(uniqueTitle("Not a day"), "");
      shortcuts();
      render(<NotesWorkspace request={{ kind: "note", id: 1, noteId: note.id }} />);
      await waitFor(() => expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue(note.title));
      expect(screen.queryByRole("button", { name: "Previous Day" })).not.toBeInTheDocument();
      fireEvent.keyDown(window, { key: "-" });
      expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue(note.title);
      expect(calendar().queryByRole("gridcell", { selected: true })).not.toBeInTheDocument();
    });

    it("lists a daily note's agenda and adds a meeting to it from Add Note", async () => {
      const events = [meeting("2031-07-08", "Budget review", 11), meeting("2031-07-08", "Lead gen", 9), meeting("2031-07-09", "Next day", 9)];
      vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events, errors: [] });
      const onAddNote = vi.fn();
      const onOpenEvent = vi.fn();
      writeLastNoteTarget({ kind: "daily", date: "2031-07-08" });
      render(<NotesWorkspace calendars={calendars} onOpenEvent={onOpenEvent} onAddNote={onAddNote} />);
      const agenda = within(await screen.findByRole("region", { name: "Agenda" }));
      await waitFor(() => expect(agenda.getAllByRole("button", { name: /^Add Note for/ })).toHaveLength(2));
      expect(agenda.queryByText("Next day")).not.toBeInTheDocument();
      fireEvent.click(agenda.getByRole("button", { name: "Add Note for Budget review" }));
      expect(onAddNote).toHaveBeenCalledExactlyOnceWith(events[0]);
      fireEvent.click(agenda.getByRole("button", { name: /^Lead gen/ }));
      expect(onOpenEvent).toHaveBeenCalledExactlyOnceWith(events[1]);

      fireEvent.click(screen.getByRole("button", { name: "Next Day" }));
      await dayHeading("2031-07-09");
      expect(await within(screen.getByRole("region", { name: "Agenda" })).findByRole("button", { name: "Add Note for Next day" })).toBeInTheDocument();
    });

    it("leaves the agenda out of regular notes and when there are no calendars", async () => {
      const note = await mailClient.createNote(uniqueTitle("No agenda"), "");
      const { rerender } = render(<NotesWorkspace request={{ kind: "note", id: 1, noteId: note.id }} calendars={calendars} onOpenEvent={vi.fn()} />);
      await waitFor(() => expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue(note.title));
      expect(screen.getByRole("region", { name: "Calendar" })).toBeInTheDocument();
      expect(screen.queryByRole("region", { name: "Agenda" })).not.toBeInTheDocument();
      rerender(<NotesWorkspace request={{ kind: "today", id: 2 }} calendars={[]} onOpenEvent={vi.fn()} />);
      await dayHeading(todayTarget().date);
      expect(screen.queryByRole("region", { name: "Agenda" })).not.toBeInTheDocument();
    });

    it("opens meeting preparation from the daily note agenda and returns focus to that agenda row on close", async () => {
      const sync = meeting("2031-07-10", "Marketing Power Hour", 14);
      vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [sync], errors: [] });
      const preparation = vi.fn((event: ScheduleEvent, close: () => void) => (
        <section aria-label={`Preparation for ${event.title}`}>
          <p>{event.title}</p>
          <button type="button" onClick={close}>Close preparation</button>
        </section>
      ));
      writeLastNoteTarget({ kind: "daily", date: "2031-07-10" });
      render(<NotesWorkspace calendars={calendars} onOpenEvent={vi.fn()} onAddNote={vi.fn()} renderMeetingPreparation={preparation} />);
      const agenda = within(await screen.findByRole("region", { name: "Agenda" }));
      const prepare = await agenda.findByRole("button", { name: "Prepare for Marketing Power Hour" });
      fireEvent.click(prepare);
      const panel = await screen.findByRole("region", { name: "Preparation for Marketing Power Hour" });
      expect(screen.getByRole("group", { name: "Meeting Preparation" })).toHaveFocus();
      fireEvent.click(within(panel).getByRole("button", { name: "Close preparation" }));
      expect(screen.queryByRole("region", { name: "Preparation for Marketing Power Hour" })).not.toBeInTheDocument();
      await waitFor(() => expect(within(screen.getByRole("region", { name: "Agenda" })).getByRole("button", { name: "Prepare for Marketing Power Hour" })).toHaveFocus());
    });

    it("remembers the daily note agenda calendar filter across days", async () => {
      const twoCalendars: CalendarOption[] = [
        { id: "work", accountId: "work@example.com", name: "Work", primary: true, selected: true, writable: true },
        { id: "personal", accountId: "home@example.com", name: "Personal", primary: true, selected: true, writable: true },
      ];
      const workToday = { ...meeting("2031-07-11", "Work sync", 10), accountId: "work@example.com", calendarId: "work" };
      const personalToday = { ...meeting("2031-07-11", "Dentist", 11), accountId: "home@example.com", calendarId: "personal" };
      const workNext = { ...meeting("2031-07-12", "Planning", 10), accountId: "work@example.com", calendarId: "work" };
      const personalNext = { ...meeting("2031-07-12", "Haircut", 11), accountId: "home@example.com", calendarId: "personal" };
      vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [workToday, personalToday, workNext, personalNext], errors: [] });
      writeLastNoteTarget({ kind: "daily", date: "2031-07-11" });
      render(<NotesWorkspace calendars={twoCalendars} onOpenEvent={vi.fn()} />);
      const agenda = within(await screen.findByRole("region", { name: "Agenda" }));
      await agenda.findByRole("button", { name: /^Dentist/ });
      fireEvent.click(agenda.getByRole("button", { name: "Filter calendars" }));
      fireEvent.click(within(screen.getByRole("menu", { name: "Filter calendars" })).getByRole("menuitemcheckbox", { name: /Personal/ }));
      expect(agenda.queryByText("Dentist")).not.toBeInTheDocument();
      expect(agenda.getByText("Work sync")).toBeInTheDocument();

      fireEvent.click(screen.getByRole("button", { name: "Next Day" }));
      await dayHeading("2031-07-12");
      const nextAgenda = within(await screen.findByRole("region", { name: "Agenda" }));
      await nextAgenda.findByText("Planning");
      expect(nextAgenda.queryByText("Haircut")).not.toBeInTheDocument();
    });
    it("shows the resolved meeting title in Links and omits the duplicate Prepare button when that meeting is in the daily agenda", async () => {
      const sync = meeting("2031-07-13", "Marketing Power Hour", 14);
      const ref = { version: 1 as const, kind: "event" as const, id: sync.id, account: sync.accountId, calendar: sync.calendarId! };
      await mailClient.saveDailyNote("2031-07-13", `- ${markdownEntityLink("2:00 pm", ref)} met with team`, null);
      vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [sync], errors: [] });
      const preparation = vi.fn(() => <section aria-label="Prep"><p>Prep</p></section>);
      writeLastNoteTarget({ kind: "daily", date: "2031-07-13" });
      render(<NotesWorkspace calendars={calendars} onOpenEvent={vi.fn()} onAddNote={vi.fn()} renderMeetingPreparation={preparation} />);
      const agenda = within(await screen.findByRole("region", { name: "Agenda" }));
      await agenda.findByRole("button", { name: "Prepare for Marketing Power Hour" });
      const links = within(screen.getByRole("region", { name: "Links" }));
      await waitFor(() => expect(links.getByText("Marketing Power Hour")).toBeInTheDocument());
      expect(links.queryByRole("button", { name: /^Prepare Meeting:/ })).not.toBeInTheDocument();
    });
    it("toggles per-note Exclude from AI in Note context", async () => {
      const note = await mailClient.createNote(uniqueTitle("Private note"), "Sensitive details");
      render(<NotesWorkspace request={{ kind: "note", id: 1, noteId: note.id }} />);
      await waitFor(() => expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue(note.title));
      const toggle = screen.getByRole("checkbox", { name: "Exclude from AI" });
      expect(toggle).not.toBeChecked();
      expect(toggle).toHaveAccessibleDescription();
      fireEvent.click(toggle);
      await waitFor(() => expect(toggle).toBeChecked());
      expect((await mailClient.getNote(note.id))?.excludeFromAi).toBe(true);
    });
  });
});
