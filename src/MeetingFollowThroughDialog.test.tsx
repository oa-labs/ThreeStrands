import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { invoke } from "@tauri-apps/api/core";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { invokeAi } from "./aiRequests";
import { mailClient } from "./data/client";
import { saveAiModel, saveAiProvider } from "./aiSettings";
import type { DraftHandoff, FollowThroughSave, MeetingContext, MeetingRecap, MeetingRecording, MeetingSection, RecordingReviewContext, RecordingSettings, ScheduleEvent } from "./domain";
import { MeetingFollowThroughDialog, MeetingFollowUpDialog } from "./MeetingFollowThroughDialog";
import { readFollowThroughRecovery, readFollowUpHandoff, rememberFollowUpHandoff, saveFollowThroughRecovery } from "./meetingFollowThrough";
import { resetMeetingSummaryInstructionsForTests, saveMeetingSummaryInstructions } from "./meetingSummaryInstructions";
import { meetingEventReference } from "./meetingNoteEntry";
import postcss from "postcss";
import { readStylesheet } from "./test/readStylesheet";
import { expectPrimaryActionLast } from "./test/sharedButtons";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

const ME = "me@example.com";
const event: ScheduleEvent = {
  id: "evt-1", accountId: ME, calendarId: "work", title: "Sync", allDay: false,
  start: "2026-11-16T09:00:00", end: "2026-11-16T09:30:00", attendees: ["ann@example.org", ME, "cal@example.com"],
};
const reference = meetingEventReference(event)!;
const section = <T,>(items: T[], extra: Partial<MeetingSection<T>> = {}): MeetingSection<T> => ({ status: "ready", items, omitted: 0, message: null, ...extra });
const DAILY = { noteId: "daily:2026-11-16", title: "2026-11-16", dailyDate: "2026-11-16", revision: "r1", kind: "excerpt" as const, text: "- [9am](x) for Sync\n  - Ship on Friday\n  - ( ) Send the deck <!-- threestrands-task:abc -->", truncated: false, start: 0, end: 10 };
const REUSABLE = { noteId: "n-sync", title: "Sync notes", dailyDate: null, revision: "r9", kind: "linkedNote" as const, text: "Running notes", truncated: false, start: 0, end: 13 };

function context(overrides: Partial<MeetingContext> = {}): MeetingContext {
  return {
    reference,
    event: { title: "Sync", start: event.start, end: event.end, allDay: false, seriesId: null, attendees: ["ann@example.org", "cal@example.com"], attendeesOmitted: 0, sourceMessageId: null, responseStatus: null },
    mailScope: [ME],
    thisMeeting: section([DAILY, REUSABLE]),
    previousMeetings: section([]), seriesNotes: section([]),
    conversations: section([{ threadId: "t1", accountId: ME, subject: "Sync agenda", lastMessageAt: "2026-11-14T09:00:00Z", reason: "title", attendees: [], related: true }]),
    commitments: section([{ id: "task-9", title: "Review the contract", status: "open", noteId: null, threadId: "t9", accountId: ME, origin: "originConversation", candidate: false }]),
    followThrough: section([]),
    limits: { noteSources: 20, priorOccurrences: 8, excerptBytes: 4096, linkedNotePreviewBytes: 1024, attendees: 50, conversations: 10, mailLookbackDays: 90, commitments: 25 },
    ...overrides,
  };
}

const saved = (operationId: string): FollowThroughSave => ({
  operationId, note: { id: DAILY.noteId, title: DAILY.title, body: "", dailyDate: DAILY.dailyDate, createdAt: "", updatedAt: "r2", trashed: false, trashedAt: null },
  section: "- Follow-through", start: 0, end: 10, taskIds: ["note:daily:2026-11-16:m"], checklistIds: [], replayed: false,
});

afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.unstubAllGlobals(); localStorage.clear(); resetMeetingSummaryInstructionsForTests(); });

function renderReview(overrides: Partial<Parameters<typeof MeetingFollowThroughDialog>[0]> = {}) {
  const handlers = { onClose: vi.fn(), onSaved: vi.fn(), onAddNote: vi.fn() };
  render(<MeetingFollowThroughDialog event={event} context={context()} today="2026-11-16" {...handlers} {...overrides} />);
  return { ...handlers, dialog: within(screen.getByRole("dialog", { name: "Review Follow-through" })) };
}

describe("MeetingFollowThroughDialog", () => {
  it("records typed and picked items, says where they go, and saves once to the chosen note", async () => {
    const save = vi.spyOn(mailClient, "saveMeetingFollowThrough").mockImplementation(async (_ref, _dest, _rev, operationId) => saved(operationId));
    const { dialog, onSaved } = renderReview();
    expect(screen.getByRole("dialog", { name: "Review Follow-through" }).parentElement).toHaveClass("modal-backdrop", "follow-through-backdrop");
    expect(dialog.getByRole("button", { name: "Add Decision" })).toHaveFocus();
    expect(dialog.getByLabelText("Source excerpt")).toHaveTextContent("Ship on Friday");
    expect(dialog.getByRole("button", { name: "Save Follow-through" })).toBeDisabled();
    expectPrimaryActionLast(dialog.getByRole("button", { name: "Save Follow-through" }).parentElement!);
    // Cancel and Save sit on the Save To row.
    expect(dialog.getByRole("button", { name: "Save Follow-through" }).parentElement).toContainElement(dialog.getByRole("combobox", { name: "Save To" }));

    const addDecision = within(dialog.getByRole("list", { name: "Lines in the source" })).getAllByRole("button", { name: "Add as Decision" })[0];
    expect(addDecision).toBeDefined();
    if (!addDecision) throw new Error("expected Add as Decision button");
    fireEvent.click(addDecision);
    fireEvent.click(dialog.getByRole("button", { name: "Add Action" }));
    expect(dialog.getByRole("textbox", { name: "Item 2" })).toHaveFocus();
    // An empty item asks for its text, which also keeps its field look (see the stylesheet test below).
    expect(dialog.getByRole("textbox", { name: "Item 2" })).toHaveAttribute("placeholder", "What needs doing?");
    fireEvent.change(dialog.getByRole("textbox", { name: "Item 2" }), { target: { value: "Book the room" } });
    fireEvent.change(dialog.getByRole("combobox", { name: "Kind of Item 2" }), { target: { value: "checklist" } });
    expect(dialog.queryByRole("list", { name: "Tasks" })).not.toBeInTheDocument();
    const checklist = within(dialog.getByRole("list", { name: "Checklist Items" }));
    expect(checklist.getByRole("textbox", { name: "Item 2" })).toHaveValue("Book the room");
    expect(checklist.getByRole("combobox", { name: "Kind of Item 2" })).toHaveFocus();
    fireEvent.click(dialog.getByRole("button", { name: "Link Task" }));
    expect(dialog.getByRole("combobox", { name: "Save To" })).toHaveAccessibleDescription("Adds after this meeting's line in Daily note, Mon, Nov 16.");
    // The dialog shows the items themselves, not the markdown the save writes
    // (that format is covered in meetingFollowThrough.test.ts and the Rust tests).
    expect(dialog.queryByLabelText("Insertion preview")).not.toBeInTheDocument();
    expect(save).not.toHaveBeenCalled();

    fireEvent.change(dialog.getByRole("combobox", { name: "Save To" }), { target: { value: "n-sync" } });
    expect(dialog.getByRole("combobox", { name: "Save To" })).toHaveAccessibleDescription("Adds at the end of “Sync notes”, linking this meeting.");
    // A task the user types carries no AI origin into the save.
    fireEvent.click(dialog.getByRole("button", { name: "Add Action" }));
    fireEvent.change(dialog.getByRole("textbox", { name: "Item 4" }), { target: { value: "Book travel" } });
    fireEvent.click(dialog.getByRole("button", { name: "Save Follow-through" }));
    await waitFor(() => expect(onSaved).toHaveBeenCalledOnce());
    expect(save).toHaveBeenCalledWith(reference, { noteId: "n-sync" }, "r9", expect.any(String), {
      date: "2026-11-16", dateFormat: "long", meeting: "Sync",
      items: [{ kind: "decision", text: "Ship on Friday" }, { kind: "checklist", text: "Book the room" }, { kind: "link", title: "Review the contract", task: { version: 1, kind: "task", id: "task-9" } }, { kind: "task", text: "Book travel" }],
    });
    expect(readFollowThroughRecovery(reference)).toBeNull();
  });

  it("keeps the review after a failed save and retries with the same operation, even after a restart", async () => {
    const save = vi.spyOn(mailClient, "saveMeetingFollowThrough").mockRejectedValueOnce(new Error("That note changed"));
    const first = renderReview();
    fireEvent.click(first.dialog.getByRole("button", { name: "Add Action" }));
    fireEvent.change(first.dialog.getByRole("textbox", { name: "Item 1" }), { target: { value: "Send the deck" } });
    fireEvent.click(first.dialog.getByRole("button", { name: "Save Follow-through" }));
    expect(await first.dialog.findByRole("alert")).toHaveTextContent("That note changed");
    expect(first.dialog.getByRole("textbox", { name: "Item 1" })).toHaveValue("Send the deck");
    const operation = save.mock.calls[0]![3];
    cleanup();

    // A restart restores the edits and the operation, without saving anything.
    save.mockImplementation(async (_ref, _dest, _rev, operationId) => saved(operationId));
    const second = renderReview();
    expect(second.dialog.getByRole("status")).toHaveTextContent("Restored the review you hadn't saved.");
    expect(second.dialog.getByRole("textbox", { name: "Item 1" })).toHaveValue("Send the deck");
    expect(save).toHaveBeenCalledTimes(1);
    fireEvent.click(second.dialog.getByRole("button", { name: "Save Follow-through" }));
    await waitFor(() => expect(second.onSaved).toHaveBeenCalledOnce());
    expect(save.mock.calls[1]![3]).toBe(operation);
  });

  it("discards a restored review on request, and keeps none for an empty one", () => {
    saveFollowThroughRecovery({ reference, reviewId: "r", operationId: "o", destinationNoteId: DAILY.noteId, items: [{ id: "i", kind: "task", text: "Old" }], updatedAt: 0 });
    const { dialog, onClose } = renderReview();
    expect(dialog.getByRole("textbox", { name: "Item 1" })).toHaveValue("Old");
    fireEvent.click(dialog.getByRole("button", { name: "Discard" }));
    expect(dialog.queryByRole("textbox", { name: "Item 1" })).not.toBeInTheDocument();
    expect(readFollowThroughRecovery(reference)).toBeNull();
    fireEvent.keyDown(document.activeElement ?? document.body, { key: "Escape" });
    expect(onClose).toHaveBeenCalled();
  });

  it("defaults to creating a backlinked meeting note when no note exists yet, and also keeps Add Note", async () => {
    const meetingNote = { id: "n-created", title: "Sync", body: "", dailyDate: null, createdAt: "", updatedAt: "m1", trashed: false, trashedAt: null };
    const dailyNote = { id: "daily:2026-11-16", title: "2026-11-16", body: "", dailyDate: "2026-11-16", createdAt: "", updatedAt: "d1", trashed: false, trashedAt: null };
    const addMeeting = vi.spyOn(mailClient, "addMeetingToDailyNote").mockResolvedValue({
      note: dailyNote,
      added: true,
      previousBody: "",
      meetingNote,
      restoredDailyNote: false,
      createdMeetingNote: true,
    });
    const save = vi.spyOn(mailClient, "saveMeetingFollowThrough").mockImplementation(async (_ref, _dest, _rev, operationId) => saved(operationId));

    const { dialog, onAddNote, onClose, onSaved } = renderReview({ context: context({ thisMeeting: section([]) }) });
    const saveTo = dialog.getByRole("combobox", { name: "Save To" });
    expect(saveTo).toHaveValue("newLinkedNote");
    // The option stays short; the description names the note it creates and where it's linked.
    expect(within(saveTo).getByRole("option", { name: "New meeting note" })).toBeInTheDocument();
    expect(saveTo).toHaveAccessibleDescription("Creates “Sync - November 16th, 2026” and links it under Meetings in the daily note for Mon, Nov 16.");
    fireEvent.change(saveTo, { target: { value: "dailyNote" } });
    expect(saveTo).toHaveAccessibleDescription("Adds under Meetings in the daily note for Mon, Nov 16.");
    fireEvent.change(saveTo, { target: { value: "newLinkedNote" } });
    fireEvent.change(dialog.getByRole("textbox", { name: "Summary" }), { target: { value: "Aligned on scope." } });
    fireEvent.click(dialog.getByRole("button", { name: "Save Follow-through" }));

    await waitFor(() => expect(onSaved).toHaveBeenCalledOnce());
    expect(addMeeting).toHaveBeenCalledWith("2026-11-16", expect.objectContaining({ linkNote: true, name: "Sync", dateFormat: "long" }));
    expect(save).toHaveBeenCalledWith(reference, { noteId: "n-created" }, "m1", expect.any(String), expect.objectContaining({ summary: "Aligned on scope." }));
    cleanup();

    const manual = renderReview({ context: context({ thisMeeting: section([]) }) });
    fireEvent.click(manual.dialog.getByRole("button", { name: "Add Note" }));
    expect(manual.onClose).toHaveBeenCalled();
    expect(manual.onAddNote).toHaveBeenCalled();
    expect(onClose).not.toHaveBeenCalled();
    expect(onAddNote).not.toHaveBeenCalled();
  });

  it("returns a restored daily note to Trash after undoing follow-through saved there", async () => {
    const dailyNote = { ...saved("operation").note, body: "Earlier text\n\n## Meetings\n\n- Sync\n", updatedAt: "restored" };
    vi.spyOn(mailClient, "addMeetingToDailyNote").mockResolvedValue({
      note: dailyNote, added: true, previousBody: "Earlier text\n", restoredDailyNote: true, meetingNote: null, createdMeetingNote: false,
    });
    vi.spyOn(mailClient, "saveMeetingFollowThrough").mockImplementation(async (_ref, _dest, _rev, operationId) => saved(operationId));
    vi.spyOn(mailClient, "undoMeetingFollowThrough").mockResolvedValue({ note: { ...dailyNote, updatedAt: "undone" } });
    const undo = vi.spyOn(mailClient, "undoAddToNote").mockResolvedValue({ ...dailyNote, trashed: true });

    const { dialog, onSaved } = renderReview({ context: context({ thisMeeting: section([]) }) });
    fireEvent.change(dialog.getByRole("combobox", { name: "Save To" }), { target: { value: "dailyNote" } });
    fireEvent.change(dialog.getByRole("textbox", { name: "Summary" }), { target: { value: "Aligned on scope." } });
    fireEvent.click(dialog.getByRole("button", { name: "Save Follow-through" }));

    await waitFor(() => expect(onSaved).toHaveBeenCalledOnce());
    await onSaved.mock.calls[0]![0].undo();
    expect(undo).toHaveBeenCalledExactlyOnceWith({
      noteId: dailyNote.id, expected: "undone", previousBody: "Earlier text\n", moveToTrash: true, attachments: [],
    });
  });

  const recSettings = (overrides: Partial<RecordingSettings> = {}): RecordingSettings => ({
    recordMeetings: true, microphoneDeviceUid: null, transcriptionEngine: "auto", transcriptionModel: "fast",
    transcriptionLanguage: null, transcribeDuringMeetings: true, keepAudio: "days7", offerToRecord: true,
    showUpcomingMeetingsInTray: true, trayNextMeetingTitle: "titleAndTime",
    remindToTell: true, summarizeWithAi: false, includeMyNotes: false, attachTranscript: false, consentAcknowledged: true,
    customVocabulary: [], cloudTranscriptionEnabled: false, cloudTranscriptionDisclosureAcknowledged: false, cloudTranscriptionDefault: false,
    cloudTranscriptionProvider: null, cloudTranscriptionModel: "microsoft/mai-transcribe-2", cloudTranscriptionEndpoint: null, cloudTranscriptionDiarize: true,
    ...overrides,
  });

  const recording = (overrides: Partial<MeetingRecording> = {}): MeetingRecording => ({
    id: "rec-1", eventRef: reference, title: "Sync", startedAt: "2026-11-16T09:00:00Z", endedAt: "2026-11-16T09:30:00Z",
    durationMs: 30 * 60_000, state: "transcribed", error: null, audioDeleted: false, transcriptionPercent: null,
    tracks: [
      { track: "mic", state: "active", deviceName: "Mic", firstFrameOffsetMs: 0, error: null },
      { track: "system", state: "active", deviceName: null, firstFrameOffsetMs: 0, error: null },
    ],
    hasRecap: false, reviewedOperationId: null, ...overrides,
  });

  const reviewContext = (overrides: Partial<RecordingReviewContext> = {}): RecordingReviewContext => ({
    recording: recording(),
    recap: null,
    transcriptBytes: 2400,
    overBudget: false,
    durationMs: 30 * 60_000,
    hasUserNotes: true,
    notesExcludedFromAi: false,
    ...overrides,
  });

  it("summarizes a recording with Include My Notes off by default, shows evidence, maps owners, persists Attach Transcript, and submits", async () => {
    saveAiProvider("openai");
    saveAiModel("gpt-4o");
    vi.spyOn(mailClient, "recordingReviewContext").mockResolvedValue(reviewContext());
    vi.spyOn(mailClient, "recordingSettings").mockResolvedValue(recSettings());
    const setRecSettings = vi.spyOn(mailClient, "setRecordingSettings").mockResolvedValue(undefined);
    const recap: MeetingRecap = {
      summary: "Confirmed Friday launch and assigned deck follow-up.",
      decisions: [{ text: "Ship on Friday", evidence: [{ segmentId: 1, startMs: 12_000, speaker: "others", speakerLabel: "Ann", text: "Let's ship on Friday." }] }],
      actions: [
        { text: "Send the deck", owner: "you", assignee: null, evidence: [{ segmentId: 2, startMs: 25_000, speaker: "you", speakerLabel: "You", text: "I'll send the deck." }] },
        { text: "Dana: Check pricing", owner: "attendee", assignee: "Dana", evidence: [{ segmentId: 3, startMs: 40_000, speaker: "others", speakerLabel: "Dana", text: "I will check pricing." }] },
      ],
      openQuestions: [{ text: "Does legal approve?", evidence: [{ segmentId: 4, startMs: 55_000, speaker: "others", speakerLabel: "Ann", text: "Does legal approve?" }] }],
      withheldCount: 1,
      includedNotes: false,
      range: null,
    };
    const summarize = vi.spyOn(mailClient, "summarizeRecording").mockResolvedValue(recap);
    const save = vi.spyOn(mailClient, "saveMeetingFollowThrough").mockImplementation(async (_ref, _dest, _rev, operationId) => saved(operationId));

    const { dialog, onSaved } = renderReview({ recording: recording() });
    const includeNotes = await dialog.findByRole("checkbox", { name: "Include My Notes" });
    expect(includeNotes).not.toBeChecked();
    expect(dialog.getByRole("textbox", { name: "Summary" })).toHaveValue("");
    // An empty summary points at Summarize rather than looking like there is nothing to summarize.
    expect(dialog.getByRole("textbox", { name: "Summary" })).toHaveAttribute("placeholder", expect.stringContaining("Summarize"));

    fireEvent.click(dialog.getByRole("button", { name: "Summarize" }));
    await waitFor(() => expect(summarize).toHaveBeenCalledWith("rec-1", "openai", "gpt-4o", null, "default", false, null, null));

    // A drafted summary shows rendered, not as a text box.
    expect(await dialog.findByRole("button", { name: "Edit Summary" })).toBeInTheDocument();
    expect(await dialog.findByRole("textbox", { name: "Summary" })).toHaveTextContent("Confirmed Friday launch and assigned deck follow-up.");
    expect(dialog.getByRole("textbox", { name: "Summary" }).tagName).not.toBe("TEXTAREA");
    expect(dialog.getByText(/1 suggestion was withheld/)).toBeInTheDocument();
    expect(dialog.getByText(/Suggested from the transcript/)).toBeInTheDocument();
    // Decisions, user's own tasks, and open questions are pre-selected; others' actions are opt-in.
    // Only the user's own task is tagged; "Suggested" is left to the column hint and Source toggles.
    expect(dialog.getAllByText("Yours")).toHaveLength(1);
    expect(within(dialog.getByRole("list", { name: "Tasks" })).getByText("Yours")).toBeInTheDocument();
    expect(dialog.queryByText("Suggested")).not.toBeInTheDocument();
    expect(dialog.getByRole("textbox", { name: "Item 1" }).tagName).toBe("TEXTAREA");
    // Evidence is collapsed by default behind a source disclosure toggle.
    expect(dialog.queryByText("[0:12] Ann: “Let's ship on Friday.”")).not.toBeInTheDocument();
    const decisions = dialog.getByRole("list", { name: "Decisions" });
    const decision = within(within(decisions).getByRole("listitem"));
    expect(decision.getByRole("textbox", { name: "Item 1" })).toHaveValue("Ship on Friday");
    expect(within(dialog.getByRole("list", { name: "Tasks" })).getByRole("textbox", { name: "Item 2" })).toHaveValue("Send the deck");
    expect(within(dialog.getByRole("list", { name: "Open Questions" })).getByRole("textbox", { name: "Item 3" })).toHaveValue("Does legal approve?");
    const sourceToggle = decision.getByRole("button", { name: "Source · 0:12 (1 line)" });
    expect(sourceToggle).toHaveAttribute("aria-expanded", "false");
    fireEvent.click(sourceToggle);
    expect(sourceToggle).toHaveAttribute("aria-expanded", "true");
    expect(dialog.getByText("[0:12] Ann: “Let's ship on Friday.”")).toBeInTheDocument();
    fireEvent.click(sourceToggle);
    expect(dialog.queryByText("[0:12] Ann: “Let's ship on Friday.”")).not.toBeInTheDocument();
    expect(dialog.getByRole("combobox", { name: "Kind of Item 2" })).toHaveValue("task");
    expect(dialog.getByRole("combobox", { name: "Kind of Item 3" })).toHaveValue("question");
    expect(dialog.queryByDisplayValue("Dana: Check pricing")).not.toBeInTheDocument();

    // Others' actions are collapsed by default and can be opted in as Not Tracked or My Task.
    const othersToggle = dialog.getByRole("button", { name: "Others' Actions (1)" });
    expect(othersToggle).toHaveAttribute("aria-expanded", "false");
    fireEvent.click(othersToggle);
    expect(othersToggle).toHaveAttribute("aria-expanded", "true");
    expect(dialog.getByText("Dana: Check pricing")).toBeInTheDocument();
    expect(dialog.getByText("Other · Dana")).toBeInTheDocument();
    fireEvent.click(dialog.getByRole("button", { name: "Include" }));
    expect(dialog.queryByRole("button", { name: /Others' Actions/ })).not.toBeInTheDocument();
    expect(dialog.getByRole("combobox", { name: "Kind of Item 4" })).toHaveValue("action");
    expect(dialog.getByRole("textbox", { name: "Item 4" })).toHaveValue("Dana: Check pricing");

    // Re-summarize with Include My Notes checked and custom synced instructions forwards both.
    saveMeetingSummaryInstructions("Lead with decisions.");
    fireEvent.click(includeNotes);
    expect(includeNotes).toBeChecked();
    fireEvent.click(dialog.getByRole("button", { name: "Re-summarize" }));
    await waitFor(() => expect(summarize).toHaveBeenLastCalledWith("rec-1", "openai", "gpt-4o", null, "default", true, null, "Lead with decisions."));

    const attach = dialog.getByRole("checkbox", { name: "Attach Transcript" });
    expect(attach).not.toBeChecked();
    fireEvent.click(attach);
    await waitFor(() => expect(setRecSettings).toHaveBeenCalledWith(expect.objectContaining({ attachTranscript: true })));

    fireEvent.click(dialog.getByRole("button", { name: "Save Follow-through" }));
    await waitFor(() => expect(onSaved).toHaveBeenCalledOnce());
    expect(save).toHaveBeenCalledWith(reference, { noteId: DAILY.noteId }, "r1", expect.any(String), expect.objectContaining({
      summary: "Confirmed Friday launch and assigned deck follow-up.",
      recordingId: "rec-1",
      attachTranscript: true,
    }));
    // Only the suggested task carries the AI origin into the save.
    const submitted = save.mock.calls.at(-1)![4];
    expect(submitted.items).toContainEqual({ kind: "task", text: "Send the deck", origin: "ai" });
    expect(submitted.items).toContainEqual({ kind: "decision", text: "Ship on Friday" });
  });

  it("shows the summary as the note will, and edits it as text with Edit Summary", async () => {
    const save = vi.spyOn(mailClient, "saveMeetingFollowThrough").mockImplementation(async (_ref, _dest, _rev, operationId) => saved(operationId));
    const summary = "Aligned on launch.\n\n**Year-end**\n- Dec 31 is a *hard* cutoff";
    saveFollowThroughRecovery({ reference, reviewId: "r-summary", operationId: "op-summary", destinationNoteId: DAILY.noteId, items: [], summary, updatedAt: 0 });
    const { dialog, onSaved } = renderReview();

    // Topic lines read as headings and bullets as a list; emphasis the save
    // escapes shows escaped, exactly as the note will show it.
    const view = await dialog.findByRole("textbox", { name: "Summary" });
    expect(within(view).getByRole("heading", { name: "Year-end" })).toBeInTheDocument();
    expect(within(view).getByRole("heading", { name: "Year-end" }).nextElementSibling).toHaveTextContent("Dec 31 is a \\*hard\\* cutoff");
    expect(view).not.toHaveTextContent("**");

    fireEvent.click(dialog.getByRole("button", { name: "Edit Summary" }));
    const box = dialog.getByRole("textbox", { name: "Summary" });
    expect(box).toHaveValue(summary);
    expect(box).toHaveFocus();
    fireEvent.change(box, { target: { value: `${summary}\n- Pete confirms the paperwork` } });
    const done = dialog.getByRole("button", { name: "Done Editing Summary" });
    fireEvent.click(done);
    expect(await dialog.findByRole("textbox", { name: "Summary" })).toHaveTextContent("Pete confirms the paperwork");
    expect(dialog.getByRole("button", { name: "Edit Summary" })).toBe(done);

    // A summary the save would refuse stays editable, with the reason attached.
    fireEvent.click(dialog.getByRole("button", { name: "Edit Summary" }));
    fireEvent.change(dialog.getByRole("textbox", { name: "Summary" }), { target: { value: Array.from({ length: 401 }, () => "word").join(" ") } });
    expect(dialog.getByRole("textbox", { name: "Summary" })).toHaveAccessibleDescription("Shorten the summary to 400 words or fewer.");
    expect(dialog.queryByRole("button", { name: /Done Editing Summary|Edit Summary/ })).not.toBeInTheDocument();
    fireEvent.change(dialog.getByRole("textbox", { name: "Summary" }), { target: { value: `${summary}\n- Pete confirms the paperwork` } });

    fireEvent.click(dialog.getByRole("button", { name: "Save Follow-through" }));
    await waitFor(() => expect(onSaved).toHaveBeenCalledOnce());
    expect(save.mock.calls.at(-1)![4]).toEqual(expect.objectContaining({ summary: `${summary}\n- Pete confirms the paperwork` }));
  });

  it("promotes another attendee's action to Waiting On with the assignee prefix, the review date plus three days, and the meeting event's account", async () => {
    saveFollowThroughRecovery({
      reference, reviewId: "r-waiting", operationId: "op-waiting", destinationNoteId: DAILY.noteId,
      items: [], otherActions: [{ id: "other-1", kind: "action", text: "Check pricing", owner: "attendee", assignee: "Dana" }], updatedAt: 0,
    });
    const save = vi.spyOn(mailClient, "saveMeetingFollowThrough").mockImplementation(async (_ref, _dest, _rev, operationId) => saved(operationId));
    const { dialog, onSaved } = renderReview({ taskAccounts: ["other@example.com", ME] });
    fireEvent.click(dialog.getByRole("button", { name: "Others' Actions (1)" }));
    const waitingOn = dialog.getByRole("button", { name: "Waiting On" });
    expect(waitingOn).toBeEnabled();
    fireEvent.click(waitingOn);

    expect(dialog.queryByRole("button", { name: /Others' Actions/ })).not.toBeInTheDocument();
    const waiting = within(dialog.getByRole("list", { name: "Waiting On" }));
    expect(waiting.getByRole("textbox", { name: "Item 1" })).toHaveValue("Dana: Check pricing");
    expect(waiting.getByRole("combobox", { name: "Kind of Item 1" })).toHaveValue("waiting");
    const followUp = waiting.getByLabelText("Follow-up date for Item 1");
    expect(followUp).toHaveValue("2026-11-19");
    fireEvent.change(followUp, { target: { value: "2026-11-25" } });

    fireEvent.click(dialog.getByRole("button", { name: "Save Follow-through" }));
    await waitFor(() => expect(onSaved).toHaveBeenCalledOnce());
    const submitted = save.mock.calls.at(-1)![4];
    expect(submitted.items).toContainEqual({ kind: "waiting", text: "Dana: Check pricing", followUp: "2026-11-25", accountId: ME });
  });

  it("does not repeat the assignee prefix, leaves an unassigned action bare, and falls back to the first task account", async () => {
    saveFollowThroughRecovery({
      reference, reviewId: "r-waiting-2", operationId: "op-waiting-2", destinationNoteId: DAILY.noteId,
      items: [],
      otherActions: [
        { id: "other-1", kind: "action", text: "Dana: Check pricing", owner: "attendee", assignee: "Dana" },
        { id: "other-2", kind: "action", text: "Send the invoice", owner: "unclear", assignee: null },
      ],
      updatedAt: 0,
    });
    const save = vi.spyOn(mailClient, "saveMeetingFollowThrough").mockImplementation(async (_ref, _dest, _rev, operationId) => saved(operationId));
    const { dialog, onSaved } = renderReview({ taskAccounts: ["other@example.com"] });
    fireEvent.click(dialog.getByRole("button", { name: "Others' Actions (2)" }));
    const waitingOn = () => {
      const button = dialog.getAllByRole("button", { name: "Waiting On" })[0];
      expect(button).toBeDefined();
      if (!button) throw new Error("expected Waiting On button");
      return button;
    };
    fireEvent.click(waitingOn());
    fireEvent.click(waitingOn());
    expect(dialog.getByRole("textbox", { name: "Item 1" })).toHaveValue("Dana: Check pricing");
    expect(dialog.getByRole("textbox", { name: "Item 2" })).toHaveValue("Send the invoice");

    fireEvent.click(dialog.getByRole("button", { name: "Save Follow-through" }));
    await waitFor(() => expect(onSaved).toHaveBeenCalledOnce());
    const submitted = save.mock.calls.at(-1)![4];
    expect(submitted.items).toContainEqual({ kind: "waiting", text: "Dana: Check pricing", followUp: "2026-11-19", accountId: "other@example.com" });
    expect(submitted.items).toContainEqual({ kind: "waiting", text: "Send the invoice", followUp: "2026-11-19", accountId: "other@example.com" });
  });

  it("disables Waiting On with an explanation when no account can own tasks", () => {
    saveFollowThroughRecovery({
      reference, reviewId: "r-waiting-3", operationId: "op-waiting-3", destinationNoteId: DAILY.noteId,
      items: [], otherActions: [{ id: "other-1", kind: "action", text: "Check pricing", owner: "attendee", assignee: "Dana" }], updatedAt: 0,
    });
    const { dialog } = renderReview({ taskAccounts: [] });
    fireEvent.click(dialog.getByRole("button", { name: "Others' Actions (1)" }));
    expect(dialog.getByRole("button", { name: "Waiting On" })).toBeDisabled();
    expect(dialog.getByRole("button", { name: "My Task" })).toBeEnabled();
    expect(dialog.getByRole("button", { name: "Include" })).toBeEnabled();
    expect(dialog.getByText(/No mail or calendar account is connected on this device, so an action can’t be saved as Waiting On/)).toBeInTheDocument();

    fireEvent.click(dialog.getByRole("button", { name: "Add Action" }));
    const kindSelect = dialog.getByRole("combobox", { name: "Kind of Item 1" });
    expect(within(kindSelect).getByRole("option", { name: "Waiting On" })).toBeDisabled();
  });

  it("loads this device's task accounts and uses the calendar account when there is no mail account", async () => {
    saveFollowThroughRecovery({
      reference, reviewId: "r-waiting-cal", operationId: "op-waiting-cal", destinationNoteId: DAILY.noteId,
      items: [], otherActions: [{ id: "other-1", kind: "action", text: "Check pricing", owner: "attendee", assignee: null }], updatedAt: 0,
    });
    vi.spyOn(mailClient, "listAccounts").mockResolvedValue([]);
    vi.spyOn(mailClient, "listCalendarAccounts").mockResolvedValue([
      { email: "lapsed@example.com", connectedAt: "2026-11-01T00:00:00Z", status: "needs_reauth" },
      { email: "cal@example.com", connectedAt: "2026-11-01T00:00:00Z", status: "connected" },
    ]);
    const save = vi.spyOn(mailClient, "saveMeetingFollowThrough").mockImplementation(async (_ref, _dest, _rev, operationId) => saved(operationId));
    const { dialog, onSaved } = renderReview();
    fireEvent.click(dialog.getByRole("button", { name: "Others' Actions (1)" }));
    await waitFor(() => expect(dialog.getByRole("button", { name: "Waiting On" })).toBeEnabled());
    fireEvent.click(dialog.getByRole("button", { name: "Waiting On" }));
    fireEvent.click(dialog.getByRole("button", { name: "Save Follow-through" }));
    await waitFor(() => expect(onSaved).toHaveBeenCalledOnce());
    expect(save.mock.calls.at(-1)![4].items).toContainEqual({ kind: "waiting", text: "Check pricing", followUp: "2026-11-19", accountId: "cal@example.com" });
  });

  it("switches a typed item to Waiting On with a default follow-up date, and back without its waiting fields", async () => {
    const save = vi.spyOn(mailClient, "saveMeetingFollowThrough").mockImplementation(async (_ref, _dest, _rev, operationId) => saved(operationId));
    const { dialog, onSaved } = renderReview({ taskAccounts: [ME] });
    fireEvent.click(dialog.getByRole("button", { name: "Add Action" }));
    fireEvent.change(dialog.getByRole("textbox", { name: "Item 1" }), { target: { value: "Chase the contract" } });
    fireEvent.change(dialog.getByRole("combobox", { name: "Kind of Item 1" }), { target: { value: "waiting" } });
    expect(dialog.getByLabelText("Follow-up date for Item 1")).toHaveValue("2026-11-19");
    expect(dialog.getByRole("textbox", { name: "Item 1" })).toHaveValue("Chase the contract");
    fireEvent.change(dialog.getByRole("combobox", { name: "Kind of Item 1" }), { target: { value: "task" } });
    expect(dialog.queryByLabelText("Follow-up date for Item 1")).not.toBeInTheDocument();

    fireEvent.click(dialog.getByRole("button", { name: "Save Follow-through" }));
    await waitFor(() => expect(onSaved).toHaveBeenCalledOnce());
    const submitted = save.mock.calls.at(-1)![4];
    expect(submitted.items).toContainEqual({ kind: "task", text: "Chase the contract" });
  });

  it("restores a waiting item from the recovery store", async () => {
    saveFollowThroughRecovery({
      reference, reviewId: "r-waiting-4", operationId: "op-waiting-4", destinationNoteId: DAILY.noteId,
      items: [{ id: "w1", kind: "waiting", text: "Dana: Check pricing", followUp: "2026-11-21", accountId: ME }], updatedAt: 0,
    });
    const save = vi.spyOn(mailClient, "saveMeetingFollowThrough").mockImplementation(async (_ref, _dest, _rev, operationId) => saved(operationId));
    const { dialog, onSaved } = renderReview({ taskAccounts: [ME] });
    expect(dialog.getByRole("status")).toHaveTextContent("Restored the review you hadn't saved.");
    expect(dialog.getByRole("textbox", { name: "Item 1" })).toHaveValue("Dana: Check pricing");
    expect(dialog.getByRole("combobox", { name: "Kind of Item 1" })).toHaveValue("waiting");
    expect(dialog.getByLabelText("Follow-up date for Item 1")).toHaveValue("2026-11-21");

    fireEvent.click(dialog.getByRole("button", { name: "Save Follow-through" }));
    await waitFor(() => expect(onSaved).toHaveBeenCalledOnce());
    const submitted = save.mock.calls.at(-1)![4];
    expect(submitted.items).toContainEqual({ kind: "waiting", text: "Dana: Check pricing", followUp: "2026-11-21", accountId: ME });
  });

  it("never offers Include My Notes when the meeting's notes are excluded from AI", async () => {
    vi.spyOn(mailClient, "recordingReviewContext").mockResolvedValue(reviewContext({ hasUserNotes: false, notesExcludedFromAi: true }));
    vi.spyOn(mailClient, "recordingSettings").mockResolvedValue(recSettings());
    const { dialog } = renderReview({ recording: recording() });
    expect(await dialog.findByText("This meeting's note is excluded from AI.")).toBeInTheDocument();
    expect(dialog.queryByRole("checkbox", { name: "Include My Notes" })).not.toBeInTheDocument();
  });

  /** Starts a recap request outside the dialog, as Summarize with AI does when
   * a transcription finishes, and returns a function that lets it finish. */
  const openRecapRequests: (() => Promise<void>)[] = [];
  const recapRequestedElsewhere = () => {
    let release = () => {};
    vi.mocked(invoke).mockImplementation((command) => command === "summarize_recording"
      ? new Promise((resolve) => { release = () => resolve(undefined); }) : Promise.resolve());
    const request = invokeAi("summarize_recording", { id: "rec-1" }, "rec-1");
    const finish = () => act(async () => { release(); await request; });
    openRecapRequests.push(finish);
    return finish;
  };
  // A request left pending would show as in progress in every later test.
  afterEach(async () => { await Promise.all(openRecapRequests.splice(0).map((finish) => finish())); });
  const quickRecap: MeetingRecap = {
    summary: "Agreed on the launch plan.",
    decisions: [{ text: "Launch in March", evidence: [] }],
    actions: [], openQuestions: [], withheldCount: 0, includedNotes: false, range: null,
  };

  it("shows Summarizing… while a recap requested elsewhere runs, then fills the review with it", async () => {
    const finish = recapRequestedElsewhere();
    const reviewCtx = vi.spyOn(mailClient, "recordingReviewContext").mockResolvedValue(reviewContext());
    vi.spyOn(mailClient, "recordingSettings").mockResolvedValue(recSettings());
    const { dialog } = renderReview({ recording: recording() });

    const progress = dialog.getByRole("status");
    expect(progress).toHaveTextContent("Summarizing…");
    expect(dialog.queryByRole("button", { name: "Summarize" })).not.toBeInTheDocument();
    expect(within(progress.parentElement!).getByRole("button", { name: "Cancel" })).toBeInTheDocument();
    expect(dialog.getByRole("textbox", { name: "Summary" })).not.toHaveAttribute("placeholder");

    reviewCtx.mockResolvedValue(reviewContext({ recap: quickRecap, recording: recording({ hasRecap: true }) }));
    await finish();

    await waitFor(() => expect(dialog.getByRole("textbox", { name: "Summary" })).toHaveTextContent("Agreed on the launch plan."));
    expect(dialog.getByRole("textbox", { name: "Item 1" })).toHaveValue("Launch in March");
    expect(dialog.getByRole("button", { name: "Re-summarize" })).toBeInTheDocument();
    expect(dialog.queryByRole("status")).not.toBeInTheDocument();
  });

  it("keeps what the user typed while a recap requested elsewhere was running", async () => {
    const finish = recapRequestedElsewhere();
    const reviewCtx = vi.spyOn(mailClient, "recordingReviewContext").mockResolvedValue(reviewContext());
    vi.spyOn(mailClient, "recordingSettings").mockResolvedValue(recSettings());
    const { dialog } = renderReview({ recording: recording() });
    await waitFor(() => expect(reviewCtx).toHaveBeenCalledOnce());
    fireEvent.change(dialog.getByRole("textbox", { name: "Summary" }), { target: { value: "My own notes." } });

    reviewCtx.mockResolvedValue(reviewContext({ recap: quickRecap }));
    await finish();

    await waitFor(() => expect(reviewCtx).toHaveBeenCalledTimes(2));
    expect(dialog.getByRole("textbox", { name: "Summary" })).toHaveValue("My own notes.");
    expect(dialog.queryByRole("textbox", { name: "Item 1" })).not.toBeInTheDocument();
  });

  it("offers Summarize again when a recap requested elsewhere ends without one", async () => {
    const finish = recapRequestedElsewhere();
    vi.spyOn(mailClient, "recordingReviewContext").mockResolvedValue(reviewContext());
    vi.spyOn(mailClient, "recordingSettings").mockResolvedValue(recSettings());
    const { dialog } = renderReview({ recording: recording() });
    expect(dialog.getByRole("status")).toHaveTextContent("Summarizing…");

    await finish();

    expect(await dialog.findByRole("alert")).toHaveTextContent("Summarize");
    expect(dialog.getByRole("button", { name: "Summarize" })).toBeEnabled();
  });

  it("defaults an ad-hoc recording to creating a backlinked meeting note, supports daily-note mode, and lets the user match to today's meetings", async () => {
    const adhocRec = recording({ id: "rec-adhoc", eventRef: null, title: "Ad-hoc Chat" });
    vi.spyOn(mailClient, "recordingReviewContext").mockResolvedValue(reviewContext({ recording: adhocRec, hasUserNotes: false }));
    vi.spyOn(mailClient, "recordingSettings").mockResolvedValue(recSettings());
    vi.spyOn(mailClient, "getDailyNote").mockResolvedValue(null);
    const saveAdhoc = vi.spyOn(mailClient, "saveAdhocFollowThrough").mockImplementation(async (_date, _time, _rev, opId) => saved(opId));
    const onSelectEvent = vi.fn();

    const { dialog, onSaved } = renderReview({
      recording: adhocRec,
      event: null,
      context: null,
      todaysEvents: [event],
      onSelectEvent,
    });
    const meetingPicker = dialog.getByRole("combobox", { name: "Meeting" });
    expect(meetingPicker).toHaveValue("");
    const saveTo = dialog.getByRole("combobox", { name: "Save To" });
    expect(saveTo).toHaveValue("newLinkedNote");
    const titleInput = dialog.getByRole("textbox", { name: "Title" });
    expect(titleInput).toHaveValue("Ad-hoc Chat");
    fireEvent.change(titleInput, { target: { value: "Design Review" } });
    fireEvent.change(dialog.getByRole("textbox", { name: "Summary" }), { target: { value: "Finalized color palette." } });
    fireEvent.click(dialog.getByRole("button", { name: "Save Follow-through" }));
    await waitFor(() => expect(onSaved).toHaveBeenCalledOnce());
    expect(saveAdhoc).toHaveBeenCalledWith("2026-11-16", expect.any(String), null, expect.any(String), expect.objectContaining({
      meeting: "Design Review",
      dateFormat: "long",
      summary: "Finalized color palette.",
      recordingId: "rec-adhoc",
    }), true);

    fireEvent.change(meetingPicker, { target: { value: event.id } });
    expect(onSelectEvent).toHaveBeenCalledWith(event);
  });

  it("lays out a recording review in two columns with the save options in the footer", async () => {
    vi.spyOn(mailClient, "recordingReviewContext").mockResolvedValue(reviewContext());
    vi.spyOn(mailClient, "recordingSettings").mockResolvedValue(recSettings());
    const { dialog } = renderReview({ recording: recording() });

    const dialogElement = screen.getByRole("dialog", { name: "Review Follow-through" });
    expect(dialogElement).toHaveClass("follow-through-review", "follow-through-review-wide");
    const summary = dialog.getByRole("textbox", { name: "Summary" });
    const items = dialog.getByRole("group", { name: "Decisions and Actions" });
    expect(summary.closest(".follow-through-context-column")).not.toBeNull();
    expect(items.closest(".follow-through-items-column")).not.toBeNull();
    expect(summary.compareDocumentPosition(items) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();

    const actions = dialogElement.querySelector(".modal-form-actions");
    expect(actions).not.toBeNull();
    expect(dialog.getByRole("combobox", { name: "Save To" }).closest(".modal-form-actions")).toBe(actions);
    expect((await dialog.findByRole("checkbox", { name: "Attach Transcript" })).closest(".modal-form-actions")).toBe(actions);
  });

  it("widens for a source excerpt without a recording, with the excerpt in the context column", () => {
    const { dialog } = renderReview();
    expect(screen.getByRole("dialog", { name: "Review Follow-through" })).toHaveClass("follow-through-review", "follow-through-review-wide");
    expect(dialog.getByLabelText("Source excerpt").closest(".follow-through-context-column")).not.toBeNull();
    expect(dialog.getByRole("textbox", { name: "Summary" }).closest(".follow-through-context-column")).not.toBeNull();
  });

  // jsdom has no layout, so these guard the rules themselves.
  it("shows an item's text as text until it is pointed at or edited, and an empty item as a field", () => {
    const css = postcss.parse(readStylesheet("src/styles.css"));
    const rules = new Map<string, string>();
    css.walkRules((rule) => { rules.set(rule.selector, rule.toString()); });
    expect(rules.get(".modal-form .follow-through-item-text")).toMatch(/border-color: transparent;[^}]*background: transparent/);
    expect(rules.get(".modal-form .follow-through-item-text:hover")).toContain("border-color: var(--border)");
    expect(rules.get(".modal-form .follow-through-item-text:is(:focus, :placeholder-shown)")).toMatch(/border-color: var\(--border-strong\);[^}]*background: var\(--raised\)/);
  });

  it("lays the save bar across the full width and insets the rendered summary only by its own padding", () => {
    const css = postcss.parse(readStylesheet("src/styles.css"));
    const rules = new Map<string, string>();
    css.walkRules((rule) => { rules.set(rule.selector, rule.toString()); });
    // The shared action bar packs to the end, which would push a grid's only column right.
    expect(rules.get(".follow-through-modal .follow-through-save-actions")).toMatch(/grid-template-columns: minmax\(0, 1fr\);[^}]*justify-content: stretch/);
    // The note editor's gutter and block padding would add to the box's padding.
    expect(rules.get(".follow-through-summary-view .note-editor-surface")).toContain("--meowdown-gutter: 0px");
    expect(rules.get(".follow-through-summary-view .note-editor-surface .meowdown-content")).toContain("padding-block: 0");
  });

  it("keeps today's width without a recording or source, still with Save To in the footer", () => {
    const { dialog } = renderReview({ context: context({ thisMeeting: section([]) }) });
    const dialogElement = screen.getByRole("dialog", { name: "Review Follow-through" });
    expect(dialogElement).toHaveClass("follow-through-review");
    expect(dialogElement).not.toHaveClass("follow-through-review-wide");
    expect(dialog.getByRole("combobox", { name: "Save To" }).closest(".modal-form-actions")).not.toBeNull();
    expect(dialog.getByRole("textbox", { name: "Summary" }).closest(".follow-through-context-column")).not.toBeNull();
  });

  // Side-by-side source panel: jsdom has no layout, so the tests stub
  // ResizeObserver to call back on observe and stub each column's rect; the
  // dialog compares the columns' left edges to decide.
  let notifyColumnsResize: (() => void) | null = null;
  const stubResizeObserver = () => {
    notifyColumnsResize = null;
    vi.stubGlobal("ResizeObserver", class {
      callback: () => void;
      constructor(callback: () => void) { this.callback = callback; notifyColumnsResize = callback; }
      observe() { this.callback(); }
      disconnect() {}
    });
  };
  const rectAt = (left: number): DOMRect => ({
    x: left, y: 0, left, top: 0, right: left + 200, bottom: 40, width: 200, height: 40,
    toJSON: () => ({}),
  }) as unknown as DOMRect;
  const stubColumnRects = (dialogElement: HTMLElement, itemsLeft: number) => {
    const contextColumn = dialogElement.querySelector(".follow-through-context-column") as HTMLElement;
    const itemsColumn = dialogElement.querySelector(".follow-through-items-column") as HTMLElement;
    vi.spyOn(contextColumn, "getBoundingClientRect").mockReturnValue(rectAt(0));
    const itemsRect = vi.spyOn(itemsColumn, "getBoundingClientRect").mockReturnValue(rectAt(itemsLeft));
    return { contextColumn, itemsColumn, itemsRect };
  };
  const resizeColumns = () => act(() => { notifyColumnsResize?.(); });
  const seedSources = () => saveFollowThroughRecovery({
    reference, reviewId: "r-src", operationId: "op-src", destinationNoteId: DAILY.noteId,
    items: [
      { id: "i1", kind: "decision", text: "Ship on Friday", suggested: true, evidence: [{ segmentId: 1, startMs: 12_000, speaker: "others", speakerLabel: "Ann", text: "Let's ship on Friday." }] },
      { id: "i2", kind: "task", text: "Send the deck", suggested: true, owner: "you", evidence: [{ segmentId: 2, startMs: 25_000, speaker: "you", speakerLabel: "You", text: "I'll send the deck." }] },
    ],
    otherActions: [
      { id: "o1", kind: "action", text: "Dana: Check pricing", owner: "attendee", assignee: "Dana", evidence: [{ segmentId: 3, startMs: 40_000, speaker: "others", speakerLabel: "Dana", text: "I will check pricing." }] },
    ],
    updatedAt: 0,
  });
  const renderSideBySide = () => {
    stubResizeObserver();
    seedSources();
    const rendered = renderReview();
    const dialogElement = screen.getByRole("dialog", { name: "Review Follow-through" });
    const columns = stubColumnRects(dialogElement, 400);
    resizeColumns();
    return { ...rendered, dialogElement, columns };
  };

  it("shows an item's source in a labelled panel at the top of the left column when side by side, with no inline evidence", () => {
    const { dialog } = renderSideBySide();
    const toggle = dialog.getByRole("button", { name: "Source · 0:12 (1 line)" });
    fireEvent.click(toggle);

    const panel = dialog.getByRole("region", { name: "Source for Item 1" });
    expect(panel.closest(".follow-through-context-column")).not.toBeNull();
    expect(panel.parentElement?.firstElementChild).toBe(panel);
    expect(panel.id).toBeTruthy();
    expect(panel).toHaveTextContent("[0:12] Ann: “Let's ship on Friday.”");
    expect(within(panel).getByText(/Let's ship on Friday/)).toBeInTheDocument();
    expect(panel).toHaveTextContent("Source · 0:12");
    expect(panel).toHaveTextContent("Ship on Friday");
    expect(toggle).toHaveAttribute("aria-expanded", "true");
    expect(toggle).toHaveAttribute("aria-controls", panel.id);
    const item = toggle.closest(".follow-through-item")!;
    expect(item).toHaveClass("follow-through-item-sourced");
    expect(item.querySelector(".follow-through-evidence")).toBeNull();
  });

  it("replaces the panel source when a second item is opened side by side, and closes it from the shown toggle", () => {
    const { dialog } = renderSideBySide();
    const first = dialog.getByRole("button", { name: "Source · 0:12 (1 line)" });
    fireEvent.click(first);
    expect(dialog.getByRole("region", { name: "Source for Item 1" })).toBeInTheDocument();

    const second = dialog.getByRole("button", { name: "Source · 0:25 (1 line)" });
    fireEvent.click(second);
    expect(dialog.queryByRole("region", { name: "Source for Item 1" })).not.toBeInTheDocument();
    expect(dialog.getByRole("region", { name: "Source for Item 2" })).toBeInTheDocument();
    expect(dialog.getAllByRole("region", { name: /Source for/ })).toHaveLength(1);
    expect(first).toHaveAttribute("aria-expanded", "false");
    expect(second).toHaveAttribute("aria-expanded", "true");

    fireEvent.click(second);
    expect(dialog.queryByRole("region", { name: /Source for/ })).not.toBeInTheDocument();
    expect(second).toHaveAttribute("aria-expanded", "false");
  });

  it("closes the side-by-side panel from Close Source and returns focus to its toggle", () => {
    const { dialog } = renderSideBySide();
    const toggle = dialog.getByRole("button", { name: "Source · 0:12 (1 line)" });
    fireEvent.click(toggle);
    expect(dialog.getByRole("region", { name: "Source for Item 1" })).toBeInTheDocument();

    fireEvent.click(dialog.getByRole("button", { name: "Close Source" }));
    expect(dialog.queryByRole("region", { name: /Source for/ })).not.toBeInTheDocument();
    expect(toggle).toHaveFocus();
    expect(toggle).toHaveAttribute("aria-expanded", "false");
  });

  it("removes the side-by-side panel when the item whose source it shows is removed", () => {
    const { dialog } = renderSideBySide();
    fireEvent.click(dialog.getByRole("button", { name: "Source · 0:12 (1 line)" }));
    expect(dialog.getByRole("region", { name: "Source for Item 1" })).toBeInTheDocument();

    fireEvent.click(dialog.getByRole("button", { name: "Remove Item 1" }));
    expect(dialog.queryByRole("region", { name: /Source for/ })).not.toBeInTheDocument();
    expect(dialog.queryByText("[0:12] Ann: “Let's ship on Friday.”")).not.toBeInTheDocument();
  });

  it("opens an Others' Action source in the same left-column panel", () => {
    const { dialog } = renderSideBySide();
    fireEvent.click(dialog.getByRole("button", { name: "Others' Actions (1)" }));
    const toggle = dialog.getByRole("button", { name: /Source · 0:40 \(1 line\)/ });
    fireEvent.click(toggle);

    const panel = dialog.getByRole("region", { name: "Source for Dana: Check pricing" });
    expect(panel.closest(".follow-through-context-column")).not.toBeNull();
    expect(panel).toHaveTextContent("[0:40] Dana: “I will check pricing.”");
    expect(within(panel).getByText(/I will check pricing/)).toBeInTheDocument();
    expect(toggle).toHaveAttribute("aria-expanded", "true");
    expect(toggle).toHaveAttribute("aria-controls", panel.id);
    const card = toggle.closest(".follow-through-other-card")!;
    expect(card).toHaveClass("follow-through-item-sourced");
    expect(card.querySelector(".follow-through-evidence")).toBeNull();
  });

  it("moves an open source back inline when a resize reports the columns stacked", () => {
    const { dialog, columns } = renderSideBySide();
    const toggle = dialog.getByRole("button", { name: "Source · 0:12 (1 line)" });
    fireEvent.click(toggle);
    expect(dialog.getByRole("region", { name: "Source for Item 1" })).toBeInTheDocument();

    columns.itemsRect.mockReturnValue(rectAt(0));
    resizeColumns();

    expect(dialog.queryByRole("region", { name: "Source for Item 1" })).not.toBeInTheDocument();
    expect(dialog.getByText("[0:12] Ann: “Let's ship on Friday.”")).toBeInTheDocument();
    expect(toggle.closest(".follow-through-item")!.querySelector(".follow-through-evidence")).not.toBeNull();
    expect(toggle).toHaveAttribute("aria-expanded", "true");
    expect(toggle).not.toHaveAttribute("aria-controls");
    expect(toggle.closest(".follow-through-item")).not.toHaveClass("follow-through-item-sourced");
  });

  it("shows the last opened source in the panel after switching from stacked multi-open to side by side", () => {
    stubResizeObserver();
    seedSources();
    const { dialog } = renderReview();
    const first = dialog.getByRole("button", { name: "Source · 0:12 (1 line)" });
    const second = dialog.getByRole("button", { name: "Source · 0:25 (1 line)" });
    fireEvent.click(first);
    fireEvent.click(second);
    expect(dialog.getByText("[0:12] Ann: “Let's ship on Friday.”")).toBeInTheDocument();
    expect(dialog.getByText("[0:25] You: “I'll send the deck.”")).toBeInTheDocument();

    const dialogElement = screen.getByRole("dialog", { name: "Review Follow-through" });
    stubColumnRects(dialogElement, 400);
    resizeColumns();

    expect(dialog.getByRole("region", { name: "Source for Item 2" })).toBeInTheDocument();
    expect(dialog.queryByRole("region", { name: "Source for Item 1" })).not.toBeInTheDocument();
    expect(dialog.queryByText("[0:12] Ann: “Let's ship on Friday.”")).not.toBeInTheDocument();
    expect(dialogElement.querySelector(".follow-through-item .follow-through-evidence")).toBeNull();
    expect(first).toHaveAttribute("aria-expanded", "false");
    expect(second).toHaveAttribute("aria-expanded", "true");
  });

  const mockRecordingReads = () => {
    vi.spyOn(mailClient, "recordingReviewContext").mockResolvedValue(reviewContext());
    vi.spyOn(mailClient, "recordingSettings").mockResolvedValue(recSettings());
  };

  it("shows Delete Recording and Don't Review on the Attach Transcript line, and neither without a recording", () => {
    mockRecordingReads();
    const { dialog } = renderReview({ recording: recording() });
    const deleteRecording = dialog.getByRole("button", { name: "Delete Recording" });
    const dontReview = dialog.getByRole("button", { name: "Don't Review" });
    expect(deleteRecording).toHaveClass("btn", "btn-danger");
    expect(dontReview).toHaveClass("btn");
    expect(dontReview).not.toHaveClass("btn-danger");
    const row = deleteRecording.closest(".follow-through-recording-row")!;
    expect(row).toContainElement(dialog.getByRole("checkbox", { name: "Attach Transcript" }));
    expect([...row.querySelectorAll(":scope > .follow-through-recording-actions > button")].map((button) => button.textContent))
      .toEqual(["Delete Recording", "Don't Review"]);
    cleanup();

    const bare = renderReview();
    expect(bare.dialog.queryByRole("button", { name: "Don't Review" })).not.toBeInTheDocument();
    expect(bare.dialog.queryByRole("button", { name: "Delete Recording" })).not.toBeInTheDocument();
    expect(bare.dialog.queryByRole("checkbox", { name: "Attach Transcript" })).not.toBeInTheDocument();
  });

  it("hides Don't Review when the recording is already dismissed or reviewed, but still offers Delete Recording", () => {
    mockRecordingReads();
    const dismissed = renderReview({ recording: recording({ reviewDismissed: true }) });
    expect(dismissed.dialog.queryByRole("button", { name: "Don't Review" })).not.toBeInTheDocument();
    expect(dismissed.dialog.getByRole("button", { name: "Delete Recording" })).toBeInTheDocument();
    cleanup();

    const reviewed = renderReview({ recording: recording({ reviewedOperationId: "op-1" }) });
    expect(reviewed.dialog.queryByRole("button", { name: "Don't Review" })).not.toBeInTheDocument();
    expect(reviewed.dialog.getByRole("button", { name: "Delete Recording" })).toBeInTheDocument();
  });

  it("Don't Review dismisses the recording and closes the dialog", async () => {
    mockRecordingReads();
    const dismiss = vi.spyOn(mailClient, "dismissRecordingReview").mockResolvedValue(undefined);
    const remove = vi.spyOn(mailClient, "deleteRecording").mockResolvedValue(undefined);
    const { dialog, onClose } = renderReview({ recording: recording() });
    fireEvent.click(dialog.getByRole("button", { name: "Don't Review" }));
    await waitFor(() => expect(dismiss).toHaveBeenCalledExactlyOnceWith("rec-1"));
    await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
    expect(remove).not.toHaveBeenCalled();
  });

  it("keeps the dialog open and says why when dismissing fails", async () => {
    mockRecordingReads();
    vi.spyOn(mailClient, "dismissRecordingReview").mockRejectedValue(new Error("Recording not found"));
    const { dialog, onClose } = renderReview({ recording: recording() });
    fireEvent.click(dialog.getByRole("button", { name: "Don't Review" }));
    expect(await dialog.findByRole("alert")).toHaveTextContent("Recording not found");
    expect(onClose).not.toHaveBeenCalled();
    expect(dialog.getByRole("button", { name: "Don't Review" })).toBeEnabled();
  });

  it("asks before deleting, locks Cancel and Save while confirming, and deletes only when confirmed", async () => {
    mockRecordingReads();
    const dismiss = vi.spyOn(mailClient, "dismissRecordingReview").mockResolvedValue(undefined);
    const remove = vi.spyOn(mailClient, "deleteRecording").mockResolvedValue(undefined);
    saveFollowThroughRecovery({
      reference, reviewId: "r-del", operationId: "op-del", destinationNoteId: DAILY.noteId,
      items: [{ id: "i", kind: "task", text: "Old" }], recordingId: "rec-1", updatedAt: 0,
    });
    const { dialog, onClose } = renderReview({ recording: recording() });
    expect(dialog.getByRole("textbox", { name: "Item 1" })).toHaveValue("Old");
    const saveRow = within(dialog.getByRole("button", { name: "Save Follow-through" }).parentElement!);
    const footerCancel = saveRow.getByRole("button", { name: "Cancel" });
    const save = dialog.getByRole("button", { name: "Save Follow-through" });
    expect(save).toBeEnabled();
    expect(footerCancel).toBeEnabled();

    fireEvent.click(dialog.getByRole("button", { name: "Delete Recording" }));
    const confirm = dialog.getByRole("group", { name: "Confirm Delete Recording" });
    expect(within(confirm).getByText("Delete this recording?")).toBeInTheDocument();
    expect(confirm).toHaveTextContent("The recording, its audio, and its transcript are removed from this Mac. This can't be undone.");
    await waitFor(() => expect(within(confirm).getByRole("button", { name: "Cancel" })).toHaveFocus());
    expect(remove).not.toHaveBeenCalled();
    expect(dialog.getByRole("button", { name: "Don't Review" })).toBeDisabled();
    expect(footerCancel).toBeDisabled();
    expect(save).toBeDisabled();
    // A save that started would relabel the button at once.
    fireEvent.keyDown(dialog.getByRole("textbox", { name: "Item 1" }), { key: "Enter", metaKey: true });
    expect(save).toHaveTextContent("Save Follow-through");

    fireEvent.click(within(confirm).getByRole("button", { name: "Cancel" }));
    expect(remove).not.toHaveBeenCalled();
    expect(onClose).not.toHaveBeenCalled();
    await waitFor(() => expect(dialog.queryByRole("group", { name: "Confirm Delete Recording" })).not.toBeInTheDocument());
    expect(dialog.getByRole("button", { name: "Don't Review" })).toBeEnabled();
    expect(footerCancel).toBeEnabled();
    expect(save).toBeEnabled();

    fireEvent.click(dialog.getByRole("button", { name: "Delete Recording" }));
    fireEvent.click(within(dialog.getByRole("group", { name: "Confirm Delete Recording" })).getByRole("button", { name: "Delete Recording" }));
    await waitFor(() => expect(remove).toHaveBeenCalledExactlyOnceWith("rec-1"));
    await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
    expect(dismiss).not.toHaveBeenCalled();
    expect(readFollowThroughRecovery(reference)).toBeNull();
  });

  it("disables the confirmation while the delete is running", async () => {
    mockRecordingReads();
    let finish!: () => void;
    vi.spyOn(mailClient, "deleteRecording").mockImplementation(() => new Promise<void>((resolve) => { finish = resolve; }));
    const { dialog, onClose } = renderReview({ recording: recording() });
    fireEvent.click(dialog.getByRole("button", { name: "Delete Recording" }));
    fireEvent.click(within(dialog.getByRole("group", { name: "Confirm Delete Recording" })).getByRole("button", { name: "Delete Recording" }));
    const confirm = dialog.getByRole("group", { name: "Confirm Delete Recording" });
    expect(within(confirm).getByRole("button", { name: "Delete Recording" })).toBeDisabled();
    expect(within(confirm).getByRole("button", { name: "Cancel" })).toBeDisabled();
    expect(dialog.getByRole("button", { name: "Don't Review" })).toBeDisabled();
    await act(async () => { finish(); });
    await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
  });

  it("stays open and says why when deleting fails", async () => {
    mockRecordingReads();
    vi.spyOn(mailClient, "deleteRecording").mockRejectedValue(new Error("Recording is in use"));
    const { dialog, onClose } = renderReview({ recording: recording() });
    fireEvent.click(dialog.getByRole("button", { name: "Delete Recording" }));
    fireEvent.click(within(dialog.getByRole("group", { name: "Confirm Delete Recording" })).getByRole("button", { name: "Delete Recording" }));
    expect(await dialog.findByRole("alert")).toHaveTextContent("Recording is in use");
    expect(onClose).not.toHaveBeenCalled();
    const confirm = dialog.getByRole("group", { name: "Confirm Delete Recording" });
    expect(within(confirm).getByRole("button", { name: "Delete Recording" })).toBeEnabled();
    expect(within(confirm).getByRole("button", { name: "Cancel" })).toBeEnabled();
  });
});

describe("MeetingFollowUpDialog", () => {
  const items = [{ kind: "decision" as const, text: "Ship" }, { kind: "task" as const, text: "Send the deck" }];
  const open = (overrides: Partial<DraftHandoff> = {}): DraftHandoff => ({ handoffId: "h", draftId: "d", state: "open", draft: null, created: true, ...overrides });
  function renderFollowUp(onOpen = vi.fn(async (request: { handoffId: string }) => open({ handoffId: request.handoffId })), mailAccounts = [{ email: ME, label: "Work" }]) {
    const onClose = vi.fn();
    render(<MeetingFollowUpDialog event={event} context={context()} items={items} mailAccounts={mailAccounts} ownAddresses={[ME, "cal@example.com"]} onClose={onClose} onOpen={onOpen} />);
    return { onOpen, onClose };
  }
  beforeEach(() => { vi.spyOn(mailClient, "draftHandoffStatus").mockResolvedValue(null); });

  it("reviews account, external recipients, subject, and body, then opens one durable draft", async () => {
    const { onOpen, onClose } = renderFollowUp();
    const dialog = within(screen.getByRole("dialog", { name: "Draft Follow-up" }));
    expect(dialog.getByRole("combobox", { name: "Reply To" })).toHaveFocus();
    expect(dialog.getByRole("combobox", { name: "From" })).toHaveValue(ME);
    expect(dialog.getByText("ann@example.org")).toBeInTheDocument();
    expect(dialog.queryByText("cal@example.com")).not.toBeInTheDocument();
    expect(dialog.queryByRole("textbox", { name: /Bcc/ })).not.toBeInTheDocument();
    expect(dialog.getByRole("textbox", { name: "Message" })).toHaveValue("Thanks for joining Sync. A quick summary:\n\nDecisions:\n- Ship\n\nNext steps:\n- Send the deck\n");
    fireEvent.change(dialog.getByRole("textbox", { name: "Subject" }), { target: { value: "Notes from Sync" } });
    fireEvent.click(dialog.getByRole("button", { name: "Open Draft" }));
    await waitFor(() => expect(onClose).toHaveBeenCalled());
    const request = onOpen.mock.calls[0]![0];
    expect(request).toMatchObject({ account: ME, mode: "new", sourceId: null, to: "ann@example.org", cc: "", subject: "Notes from Sync" });
    expect(readFollowUpHandoff(reference)).toBe(request.handoffId);
  });

  it("replies only in a conversation the user chooses, from its own account and message", async () => {
    vi.spyOn(mailClient, "getThread").mockResolvedValue({ thread: {} as never, messages: [{ id: "m1" }, { id: "m2" }] as never });
    const { onOpen } = renderFollowUp();
    const dialog = within(screen.getByRole("dialog", { name: "Draft Follow-up" }));
    fireEvent.change(dialog.getByRole("combobox", { name: "Reply To" }), { target: { value: "t1" } });
    expect(dialog.queryByRole("textbox", { name: "Subject" })).not.toBeInTheDocument();
    fireEvent.click(dialog.getByRole("button", { name: "Open Draft" }));
    await waitFor(() => expect(onOpen).toHaveBeenCalled());
    expect(onOpen.mock.calls[0]![0]).toMatchObject({ mode: "replyAll", sourceId: "m2", account: ME });
  });

  it("resumes an earlier handoff instead of making another, and offers a new draft once it was sent", async () => {
    rememberFollowUpHandoff(reference, "h-old");
    const status = vi.spyOn(mailClient, "draftHandoffStatus").mockResolvedValue(open({ handoffId: "h-old" }));
    const { onOpen } = renderFollowUp();
    const dialog = within(await screen.findByRole("dialog", { name: "Draft Follow-up" }));
    expect(await dialog.findByText("A follow-up draft for this meeting is in Drafts.")).toBeInTheDocument();
    fireEvent.click(dialog.getByRole("button", { name: "Open Draft" }));
    await waitFor(() => expect(onOpen).toHaveBeenCalled());
    expect(onOpen.mock.calls[0]![0].handoffId).toBe("h-old");
    expect(status).toHaveBeenCalledWith("h-old");
    cleanup();

    status.mockResolvedValue(open({ handoffId: "h-old", state: "sent" }));
    renderFollowUp();
    const sent = within(await screen.findByRole("dialog", { name: "Draft Follow-up" }));
    expect(await sent.findByText("The follow-up for this meeting was sent.")).toBeInTheDocument();
    expect(sent.queryByRole("button", { name: "Open Draft" })).not.toBeInTheDocument();
    fireEvent.click(sent.getByRole("button", { name: "New Draft" }));
    expect(await sent.findByRole("textbox", { name: "Message" })).toBeInTheDocument();
    expect(readFollowUpHandoff(reference)).toBeNull();
  });

  it("keeps the review when opening the draft fails", async () => {
    const onOpen = vi.fn(async () => { throw new Error("Couldn't save the open draft"); });
    renderFollowUp(onOpen);
    const dialogElement = screen.getByRole("dialog", { name: "Draft Follow-up" });
    expect(dialogElement.parentElement).toHaveClass("modal-backdrop", "follow-through-backdrop");
    const dialog = within(dialogElement);
    fireEvent.change(dialog.getByRole("textbox", { name: "Message" }), { target: { value: "Edited" } });
    fireEvent.click(dialog.getByRole("button", { name: "Open Draft" }));
    expect(await dialog.findByRole("alert")).toHaveTextContent("Couldn't save the open draft");
    expect(dialog.getByRole("textbox", { name: "Message" })).toHaveValue("Edited");
  });

  it("lets a calendar-only setup copy the text but not open a draft", async () => {
    const writeText = vi.fn(async () => undefined);
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
    const { onOpen } = renderFollowUp(undefined, []);
    const dialog = within(screen.getByRole("dialog", { name: "Draft Follow-up" }));
    expect(dialog.queryByRole("button", { name: "Open Draft" })).not.toBeInTheDocument();
    await act(async () => { fireEvent.click(dialog.getByRole("button", { name: "Copy Text" })); });
    expect(writeText).toHaveBeenCalledWith(expect.stringContaining("Decisions:\n- Ship"));
    expect(onOpen).not.toHaveBeenCalled();
  });

  it("leaves Draft Follow-up without the review layout classes", async () => {
    renderFollowUp();
    const dialogElement = await screen.findByRole("dialog", { name: "Draft Follow-up" });
    expect(dialogElement).toHaveClass("follow-through-modal");
    expect(dialogElement).not.toHaveClass("follow-through-review");
    expect(dialogElement).not.toHaveClass("follow-through-review-wide");
    expect(dialogElement.querySelector(".follow-through-columns")).toBeNull();
  });
});
