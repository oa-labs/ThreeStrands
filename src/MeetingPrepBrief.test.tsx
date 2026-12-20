import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { DEFAULT_AI_FEATURES, saveAiFeatures, saveAiProvider } from "./aiSettings";
import { mailClient } from "./data/client";
import type {
  MeetingContext,
  MeetingPrepBrief,
  MeetingPrepSourceItem,
  MeetingSection,
  MeetingSourcePreview,
  ScheduleEvent,
} from "./domain";
import { MeetingPrepAgendaDialog, type MeetingAgendaDraft } from "./MeetingPrepBrief";
import { meetingEventReference } from "./meetingNoteEntry";

afterEach(() => { cleanup(); vi.restoreAllMocks(); localStorage.clear(); });

const event: ScheduleEvent = {
  id: "evt", accountId: "me@example.com", calendarId: "work", title: "Planning sync", allDay: false,
  start: "2026-11-16T15:00:00Z", end: "2026-11-16T15:30:00Z", attendees: ["ann@example.org"],
};
const reference = meetingEventReference(event)!;
const section = <T,>(items: T[]): MeetingSection<T> => ({ status: "ready", items, omitted: 0, message: null });

const source = (kind: MeetingPrepSourceItem["kind"], id: string, title: string, overrides: Partial<MeetingPrepSourceItem> = {}): MeetingPrepSourceItem => ({
  sourceId: `${kind}:${id}`, kind, id, title, detail: null, revision: "r1", characters: 100, truncated: false, selected: true, excludedByNoteSetting: false, ...overrides,
});

const emptyBrief: MeetingPrepBrief = { payloadRevision: "rev-1", agendaItems: [], followUps: [], recentContext: [], withheldCount: 0 };

const baseContext = (overrides: Partial<MeetingContext> = {}): MeetingContext => ({
  reference,
  event: null,
  mailScope: ["me@example.com"],
  thisMeeting: section([
    { noteId: "daily:2026-11-16", title: "2026-11-16", dailyDate: "2026-11-16", revision: "r1", kind: "excerpt", text: "x", truncated: false, start: 0, end: 1 },
    { noteId: "note:roadmap", title: "Roadmap", dailyDate: null, revision: "r2", kind: "linkedNote", text: "y", truncated: false, start: 0, end: 1 },
  ]),
  previousMeetings: section([]),
  seriesNotes: section([]),
  conversations: section([]),
  commitments: section([
    { id: "task-2", title: "Send Ann numbers", status: "open", noteId: null, threadId: "t1", accountId: "me@example.com", origin: "attendeeConversation", candidate: true },
  ]),
  followThrough: section([]),
  files: section([
    { source: "mail", accountId: "me@example.com", threadId: "t-file", messageId: "m1", noteId: null, attachmentId: "att-mail", filename: "Deck.pdf", mimeType: "application/pdf", size: 1, sentAt: "2026-11-10", starred: false, contextLabel: "" },
    { source: "note", accountId: null, threadId: null, messageId: null, noteId: "n-file", attachmentId: "att-note", filename: "Sketch.png", mimeType: "image/png", size: 1, sentAt: "2026-11-10", starred: false, contextLabel: "" },
  ]),
  limits: { noteSources: 20, priorOccurrences: 8, excerptBytes: 4096, linkedNotePreviewBytes: 1024, attendees: 50, conversations: 10, mailLookbackDays: 90, commitments: 25 },
  ...overrides,
});

const richBrief: MeetingPrepBrief = {
  payloadRevision: "rev-1",
  agendaItems: [{
    topic: "Approve creative",
    detail: "Before launch.",
    citations: [
      { sourceId: "commitment:task-2", kind: "commitment", id: "task-2", title: "Send Ann numbers" },
      { sourceId: "file:att-mail", kind: "file", id: "att-mail", title: "Deck.pdf" },
      { sourceId: "file:att-note", kind: "file", id: "att-note", title: "Sketch.png" },
      { sourceId: "file:att-gone", kind: "file", id: "att-gone", title: "Missing.pdf" },
    ],
  }],
  followUps: [{
    text: "Confirm launch budget",
    owner: "you",
    citations: [{ sourceId: "conversation:t1", kind: "conversation", id: "t1", title: "Budget thread" }],
  }],
  recentContext: [{
    summary: "Ann shared the latest creative deck.",
    citations: [{ sourceId: "note:daily:2026-11-16", kind: "note", id: "daily:2026-11-16", title: "2026-11-16" }],
  }],
  withheldCount: 1,
};

describe("MeetingPrepAgendaDialog", () => {
  beforeEach(() => {
    saveAiProvider("openai");
    saveAiFeatures({ ...DEFAULT_AI_FEATURES, meetingAssistance: true });
  });

  /** A preview that honours the selection the dialog asks for, as the native side does. */
  function previewFor(sources: MeetingPrepSourceItem[], overrides: Partial<MeetingSourcePreview> = {}) {
    return vi.spyOn(mailClient, "meetingSourcePreview").mockImplementation(async (_ref, _scope, selection) => ({
      payloadRevision: selection ? "rev-2" : "rev-1",
      sources: sources.map((item) => {
        if (!selection) return item;
        const selected = item.kind === "note" ? (selection.noteIds ?? []).includes(item.id)
          : item.kind === "conversation" ? (selection.threadIds ?? []).includes(item.id)
            : item.kind === "event" ? Boolean(selection.includeInviteDescription) : item.selected;
        return { ...item, selected };
      }),
      excludedNoteTitles: sources.filter((item) => item.excludedByNoteSetting).map((item) => item.title),
      totalSelectedCharacters: 300,
      budgetCharacters: 36_000,
      overBudget: false,
      ...overrides,
    }));
  }

  function renderDialog(options: {
    context?: MeetingContext;
    initialDraft?: MeetingAgendaDraft | null;
  } = {}) {
    const handlers = {
      onDraftChange: vi.fn(),
      onClose: vi.fn(),
      onOpenNote: vi.fn(),
      onOpenThread: vi.fn(),
      onOpenTask: vi.fn(),
      onAgendaSaved: vi.fn(),
    };
    render(
      <MeetingPrepAgendaDialog
        event={event}
        reference={reference}
        context={options.context ?? baseContext()}
        mailScope={null}
        ownAddresses={["me@example.com"]}
        initialDraft={options.initialDraft ?? null}
        {...handlers}
      />,
    );
    return handlers;
  }

  const generate = () => screen.findByRole("button", { name: "Generate Agenda" });

  it("opens straight into the two-column layout with sources on the left, agenda on the right, and Save To in the footer", async () => {
    previewFor([source("note", "n1", "Roadmap")]);
    renderDialog();
    const dialog = screen.getByRole("dialog", { name: "Prepare Meeting Agenda" });
    expect(dialog).toHaveClass("follow-through-review", "follow-through-review-wide", "meeting-agenda-modal");
    const sourcesRegion = within(dialog).getByRole("region", { name: "Sources" });
    const agendaGroup = within(dialog).getByRole("group", { name: "Agenda" });
    expect(sourcesRegion.closest(".follow-through-context-column")).not.toBeNull();
    expect(agendaGroup.closest(".follow-through-items-column")).not.toBeNull();
    const actions = dialog.querySelector(".modal-form-actions");
    expect(within(dialog).getByRole("combobox", { name: "Save To" }).closest(".modal-form-actions")).toBe(actions);
    expect(within(dialog).getByRole("button", { name: "Add to Note" })).toBeDisabled();
    await screen.findByRole("checkbox", { name: /Roadmap/ });
  });

  it("never sends a note excluded from AI, even when the preview marks it selected", async () => {
    previewFor([
      source("note", "n-ok", "Roadmap"),
      source("note", "n-private", "Private diary", { selected: true, excludedByNoteSetting: true }),
      source("conversation", "t1", "Agenda thread"),
    ]);
    const prepare = vi.spyOn(mailClient, "prepareMeetingBrief").mockResolvedValue(emptyBrief);
    const { onDraftChange } = renderDialog();
    const excluded = await screen.findByRole("checkbox", { name: /Private diary/ });
    expect(excluded).toBeDisabled();
    expect(excluded).not.toBeChecked();
    fireEvent.click(await generate());
    await waitFor(() => expect(prepare).toHaveBeenCalledTimes(1));
    const [ref, scope, selection, revision] = prepare.mock.calls[0]!;
    expect(ref).toEqual(reference);
    expect(scope).toBeNull();
    expect(selection?.noteIds).toEqual(["n-ok"]);
    expect(JSON.stringify(selection)).not.toContain("n-private");
    expect(revision).toBe("rev-1");
    expect(onDraftChange).toHaveBeenCalledWith(expect.objectContaining({
      brief: emptyBrief,
      selection: expect.objectContaining({ noteIds: ["n-ok"], threadIds: ["t1"] }),
    }));
  });

  it("does not let an excluded note be checked, and Generate stays off when it is the only selected source", async () => {
    previewFor([source("note", "n-private", "Private diary", { selected: true, excludedByNoteSetting: true })]);
    const prepare = vi.spyOn(mailClient, "prepareMeetingBrief").mockResolvedValue(emptyBrief);
    renderDialog();
    fireEvent.click(await screen.findByRole("checkbox", { name: /Private diary/ }));
    expect(await generate()).toBeDisabled();
    expect(prepare).not.toHaveBeenCalled();
  });

  it("removes a source from the request when it is unchecked", async () => {
    const preview = previewFor([
      source("note", "n1", "Roadmap"),
      source("note", "n2", "Budget"),
      source("conversation", "t1", "Agenda thread"),
    ]);
    const prepare = vi.spyOn(mailClient, "prepareMeetingBrief").mockResolvedValue(emptyBrief);
    renderDialog();
    fireEvent.click(await screen.findByRole("checkbox", { name: /Budget/ }));
    await waitFor(() => expect(preview).toHaveBeenLastCalledWith(reference, null, expect.objectContaining({ noteIds: ["n1"] })));
    await waitFor(() => expect(screen.getByRole("checkbox", { name: /Budget/ })).not.toBeChecked());
    fireEvent.click(screen.getByRole("checkbox", { name: /Agenda thread/ }));
    await waitFor(() => expect(screen.getByRole("checkbox", { name: /Agenda thread/ })).not.toBeChecked());
    fireEvent.click(await generate());
    await waitFor(() => expect(prepare).toHaveBeenCalledTimes(1));
    const selection = prepare.mock.calls[0]![2];
    expect(selection?.noteIds).toEqual(["n1"]);
    expect(selection?.threadIds).toEqual([]);
  });

  it("disables Generate when the selection is over budget", async () => {
    previewFor([source("note", "n1", "Roadmap")], { overBudget: true, totalSelectedCharacters: 40_000 });
    const prepare = vi.spyOn(mailClient, "prepareMeetingBrief").mockResolvedValue(emptyBrief);
    renderDialog();
    await screen.findByRole("checkbox", { name: /Roadmap/ });
    expect(screen.getByRole("button", { name: "Generate Agenda" })).toBeDisabled();
    expect(prepare).not.toHaveBeenCalled();
  });

  it("disables Generate when nothing is selected", async () => {
    previewFor([source("note", "n1", "Roadmap", { selected: false })]);
    const prepare = vi.spyOn(mailClient, "prepareMeetingBrief").mockResolvedValue(emptyBrief);
    renderDialog();
    await screen.findByRole("checkbox", { name: /Roadmap/ });
    expect(screen.getByRole("button", { name: "Generate Agenda" })).toBeDisabled();
    expect(prepare).not.toHaveBeenCalled();
  });

  it("shows an alert when the source preview fails", async () => {
    vi.spyOn(mailClient, "meetingSourcePreview").mockRejectedValue(new Error("Preview unavailable"));
    renderDialog();
    expect(await screen.findByRole("alert")).toHaveTextContent("Preview unavailable");
    expect(screen.getByRole("button", { name: "Generate Agenda" })).toBeDisabled();
  });

  it("shows an alert when generating fails, keeps the dialog open, and allows another try", async () => {
    previewFor([source("note", "n1", "Roadmap")]);
    const prepare = vi.spyOn(mailClient, "prepareMeetingBrief").mockRejectedValueOnce(new Error("Provider refused")).mockResolvedValue(emptyBrief);
    const { onDraftChange } = renderDialog();
    fireEvent.click(await generate());
    expect(await screen.findByRole("alert")).toHaveTextContent("Provider refused");
    expect(onDraftChange).not.toHaveBeenCalled();
    fireEvent.click(await generate());
    await waitFor(() => expect(onDraftChange).toHaveBeenCalledWith(expect.objectContaining({ brief: emptyBrief })));
    expect(prepare).toHaveBeenCalledTimes(2);
  });

  it("places Recent Context in the left column, collapses Sources, detects source changes, and keeps manual topics on Regenerate", async () => {
    previewFor([
      source("note", "n1", "Roadmap"),
      source("note", "n2", "Budget"),
    ]);
    const prepare = vi.spyOn(mailClient, "prepareMeetingBrief")
      .mockResolvedValueOnce(richBrief)
      .mockResolvedValueOnce({
        payloadRevision: "rev-2",
        agendaItems: [{ topic: "Refreshed topic", detail: "", citations: [] }],
        followUps: [],
        recentContext: [],
        withheldCount: 0,
      });

    renderDialog();
    fireEvent.click(await screen.findByRole("button", { name: "Add Topic" }));
    const manualBox = screen.getByRole("textbox", { name: "Agenda item 1" });
    expect(manualBox).toHaveFocus();
    fireEvent.change(manualBox, { target: { value: "My own topic" } });

    await waitFor(() => expect(screen.getByRole("button", { name: "Generate Agenda" })).toBeEnabled());
    fireEvent.click(screen.getByRole("button", { name: "Generate Agenda" }));

    const recentRegion = await screen.findByRole("region", { name: "Recent context" });
    expect(recentRegion.closest(".follow-through-context-column")).not.toBeNull();
    expect(within(recentRegion).getByText("Ann shared the latest creative deck.")).toBeInTheDocument();
    expect(screen.getByText("1 unverified suggestion was withheld.")).toBeInTheDocument();

    // Sources collapsed automatically because Recent Context is shown.
    const sourcesToggle = screen.getByRole("button", { name: /Sources \(2 selected\)/ });
    expect(sourcesToggle).toHaveAttribute("aria-expanded", "false");
    fireEvent.click(sourcesToggle);
    expect(sourcesToggle).toHaveAttribute("aria-expanded", "true");

    // Changing a source marks the generated agenda as stale and lets the user Regenerate.
    fireEvent.click(screen.getByRole("checkbox", { name: /Budget/ }));
    expect(await screen.findByText("Sources changed since this agenda was generated.")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Regenerate" }));

    await waitFor(() => expect(prepare).toHaveBeenCalledTimes(2));
    // Manual topic survived; old AI-suggested items were replaced.
    expect(await screen.findByDisplayValue("My own topic")).toBeInTheDocument();
    expect(screen.getByDisplayValue("Refreshed topic")).toBeInTheDocument();
    expect(screen.queryByDisplayValue(/Approve creative/)).not.toBeInTheDocument();
  });

  it("opens citations directly after closing the dialog, leaving missing files static", async () => {
    previewFor([source("note", "n1", "Roadmap")]);
    vi.spyOn(mailClient, "prepareMeetingBrief").mockResolvedValue(richBrief);
    const handlers = renderDialog();
    fireEvent.click(await generate());
    await screen.findByDisplayValue(/Approve creative/);

    fireEvent.click(screen.getByRole("button", { name: "Send Ann numbers" }));
    expect(handlers.onClose).toHaveBeenCalledTimes(1);
    expect(handlers.onOpenTask).toHaveBeenCalledWith(expect.objectContaining({ id: "task-2", threadId: "t1" }));

    fireEvent.click(screen.getByRole("button", { name: "Deck.pdf" }));
    expect(handlers.onOpenThread).toHaveBeenCalledWith("t-file");

    fireEvent.click(screen.getByRole("button", { name: "Sketch.png" }));
    expect(handlers.onOpenNote).toHaveBeenCalledWith("n-file");

    expect(screen.queryByRole("button", { name: "Missing.pdf" })).not.toBeInTheDocument();
    expect(screen.getByText("Missing.pdf")).toBeInTheDocument();
  });

  it("saves edited and checked items to the selected destination, and keeps edits with the same operationId after failure", async () => {
    previewFor([source("note", "n1", "Roadmap")]);
    vi.spyOn(mailClient, "prepareMeetingBrief").mockResolvedValue(richBrief);
    const save = vi.spyOn(mailClient, "saveMeetingAgenda")
      .mockRejectedValueOnce(new Error("Note changed elsewhere"))
      .mockResolvedValue({
        operationId: "op-1",
        note: { id: "note:roadmap", title: "Roadmap", body: "updated", dailyDate: null, createdAt: "t0", updatedAt: "r3", trashed: false, trashedAt: null },
        inserted: "- Approve creative v2\n",
        start: 0,
        end: 22,
        replayed: false,
      });

    const handlers = renderDialog();
    fireEvent.click(await generate());
    const topicField = await screen.findByDisplayValue("Approve creative — Before launch.");
    fireEvent.change(topicField, { target: { value: "Approve creative v2" } });
    // Uncheck the follow-up item so it is excluded from the save.
    fireEvent.click(screen.getByRole("checkbox", { name: "Include item 2" }));
    // Choose the second destination ("Roadmap").
    fireEvent.change(screen.getByRole("combobox", { name: "Save To" }), { target: { value: "note:roadmap" } });
    expect(screen.getByText(/Appends an Agenda section to “Roadmap”/)).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Add to Note" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Note changed elsewhere");
    expect(handlers.onAgendaSaved).not.toHaveBeenCalled();
    expect(screen.getByDisplayValue("Approve creative v2")).toBeInTheDocument();

    const firstOperationId = save.mock.calls[0]![4];
    fireEvent.click(screen.getByRole("button", { name: "Add to Note" }));
    await waitFor(() => expect(save).toHaveBeenCalledTimes(2));
    expect(save.mock.calls[1]![1]).toBe("note:roadmap");
    expect(save.mock.calls[1]![4]).toBe(firstOperationId);
    expect(save.mock.calls[1]![6]).toEqual(["Approve creative v2"]);
    await waitFor(() => expect(handlers.onAgendaSaved).toHaveBeenCalledTimes(1));
  });

  it("creates a new linked meeting note when no destination exists and chains Undo rollback", async () => {
    previewFor([source("note", "n1", "Roadmap")]);
    vi.spyOn(mailClient, "prepareMeetingBrief").mockResolvedValue({
      payloadRevision: "rev-1",
      agendaItems: [{ topic: "Kickoff", detail: "", citations: [] }],
      followUps: [],
      recentContext: [],
      withheldCount: 0,
    });
    const dailyNote = { id: "daily:2026-11-16", title: "2026-11-16", body: "- meeting", dailyDate: "2026-11-16", createdAt: "t0", updatedAt: "d1", trashed: false, trashedAt: null };
    const linkedNote = { id: "note:linked", title: "Planning sync", body: "", dailyDate: null, createdAt: "t0", updatedAt: "m1", trashed: false, trashedAt: null };
    const addMeeting = vi.spyOn(mailClient, "addMeetingToDailyNote").mockResolvedValue({
      note: dailyNote,
      meetingNote: linkedNote,
      added: true,
      createdMeetingNote: true,
      restoredDailyNote: false,
      previousBody: "",
      line: "- meeting",
    } as never);
    const save = vi.spyOn(mailClient, "saveMeetingAgenda").mockResolvedValue({
      operationId: "op-new",
      note: { ...linkedNote, body: "## Agenda\n\n- Kickoff\n", updatedAt: "m2" },
      inserted: "## Agenda\n\n- Kickoff\n",
      start: 0,
      end: 20,
      replayed: false,
    });
    const undoAgenda = vi.spyOn(mailClient, "undoMeetingAgenda").mockResolvedValue({
      note: { ...linkedNote, body: "", updatedAt: "m3" },
    });
    const saveDaily = vi.spyOn(mailClient, "saveDailyNote").mockResolvedValue({ saved: true, note: { ...dailyNote, body: "", updatedAt: "d2" } } as never);
    vi.spyOn(mailClient, "getNote").mockResolvedValue({ ...linkedNote, body: "", updatedAt: "m3" });
    const trashNote = vi.spyOn(mailClient, "trashNote").mockResolvedValue(undefined as never);

    const handlers = renderDialog({ context: baseContext({ thisMeeting: section([]) }) });
    expect(screen.getByRole("combobox", { name: "Save To" })).toHaveValue("newLinkedNote");
    expect(screen.getByText(/Creates “.*” and links it under Meetings/)).toBeInTheDocument();

    fireEvent.click(await generate());
    await screen.findByDisplayValue("Kickoff");
    fireEvent.click(screen.getByRole("button", { name: "Add to Note" }));

    await waitFor(() => expect(addMeeting).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(save).toHaveBeenCalledTimes(1));
    expect(save.mock.calls[0]![1]).toBe("note:linked");
    expect(save.mock.calls[0]![6]).toEqual(["Kickoff"]);
    await waitFor(() => expect(handlers.onAgendaSaved).toHaveBeenCalledTimes(1));

    await handlers.onAgendaSaved.mock.calls[0]![0].undo();
    expect(undoAgenda).toHaveBeenCalledTimes(1);
    expect(saveDaily).toHaveBeenCalledWith("2026-11-16", "", "d1");
    expect(trashNote).toHaveBeenCalledWith("note:linked");
  });
});
