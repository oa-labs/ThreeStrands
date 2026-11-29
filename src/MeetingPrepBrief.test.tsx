import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { DEFAULT_AI_FEATURES, saveAiFeatures, saveAiProvider } from "./aiSettings";
import { mailClient } from "./data/client";
import type {
  MeetingContext,
  MeetingPrepBrief,
  MeetingPrepSelection,
  MeetingPrepSourceItem,
  MeetingSection,
  MeetingSourcePreview,
  ScheduleEvent,
} from "./domain";
import { MeetingPrepBriefCard, MeetingPrepSourcesDialog } from "./MeetingPrepBrief";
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

const emptyBrief: MeetingPrepBrief = { payloadRevision: "rev", agendaItems: [], followUps: [], recentContext: [], withheldCount: 0 };

describe("MeetingPrepSourcesDialog", () => {
  beforeEach(() => {
    saveAiProvider("openai");
    saveAiFeatures({ ...DEFAULT_AI_FEATURES, meetingAssistance: true });
  });

  /** A preview that honours the selection the dialog asks for, as the native side does. */
  function previewFor(sources: MeetingPrepSourceItem[], overrides: Partial<MeetingSourcePreview> = {}) {
    return vi.spyOn(mailClient, "meetingSourcePreview").mockImplementation(async (_ref, _scope, selection) => ({
      payloadRevision: "rev-1",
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

  function renderDialog(initialSelection: MeetingPrepSelection | null = null) {
    const handlers = { onClose: vi.fn(), onGenerated: vi.fn() };
    render(<MeetingPrepSourcesDialog event={event} reference={reference} mailScope={null} initialSelection={initialSelection} {...handlers} />);
    return handlers;
  }

  const generate = () => screen.findByRole("button", { name: "Generate Agenda" });

  it("never sends a note excluded from AI, even when the preview marks it selected", async () => {
    previewFor([
      source("note", "n-ok", "Roadmap"),
      source("note", "n-private", "Private diary", { selected: true, excludedByNoteSetting: true }),
      source("conversation", "t1", "Agenda thread"),
    ]);
    const prepare = vi.spyOn(mailClient, "prepareMeetingBrief").mockResolvedValue(emptyBrief);
    const { onGenerated } = renderDialog();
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
    expect(onGenerated).toHaveBeenCalledWith(emptyBrief, expect.objectContaining({ noteIds: ["n-ok"], threadIds: ["t1"] }));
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
    fireEvent.submit(screen.getByRole("button", { name: "Generate Agenda" }).closest("form")!);
    expect(prepare).not.toHaveBeenCalled();
  });

  it("disables Generate when nothing is selected", async () => {
    previewFor([source("note", "n1", "Roadmap", { selected: false })]);
    const prepare = vi.spyOn(mailClient, "prepareMeetingBrief").mockResolvedValue(emptyBrief);
    renderDialog();
    await screen.findByRole("checkbox", { name: /Roadmap/ });
    expect(screen.getByRole("button", { name: "Generate Agenda" })).toBeDisabled();
    fireEvent.submit(screen.getByRole("button", { name: "Generate Agenda" }).closest("form")!);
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
    const { onGenerated } = renderDialog();
    fireEvent.click(await generate());
    expect(await screen.findByRole("alert")).toHaveTextContent("Provider refused");
    expect(onGenerated).not.toHaveBeenCalled();
    fireEvent.click(await generate());
    await waitFor(() => expect(onGenerated).toHaveBeenCalledTimes(1));
    expect(prepare).toHaveBeenCalledTimes(2);
  });
});

describe("MeetingPrepBriefCard", () => {
  const context = (overrides: Partial<MeetingContext> = {}): MeetingContext => ({
    reference,
    event: null,
    mailScope: ["me@example.com"],
    thisMeeting: section([{ noteId: "daily:2026-11-16", title: "2026-11-16", dailyDate: "2026-11-16", revision: "r1", kind: "excerpt", text: "x", truncated: false, start: 0, end: 1 }]),
    previousMeetings: section([]),
    seriesNotes: section([]),
    conversations: section([]),
    commitments: section([{ id: "task-2", title: "Send Ann numbers", status: "open", noteId: null, threadId: "t1", accountId: "me@example.com", origin: "attendeeConversation", candidate: true }]),
    followThrough: section([]),
    files: section([
      { source: "mail", accountId: "me@example.com", threadId: "t-file", messageId: "m1", noteId: null, attachmentId: "att-mail", filename: "Deck.pdf", mimeType: "application/pdf", size: 1, sentAt: "2026-11-10", starred: false, contextLabel: "" },
      { source: "note", accountId: null, threadId: null, messageId: null, noteId: "n-file", attachmentId: "att-note", filename: "Sketch.png", mimeType: "image/png", size: 1, sentAt: "2026-11-10", starred: false, contextLabel: "" },
    ]),
    limits: { noteSources: 20, priorOccurrences: 8, excerptBytes: 4096, linkedNotePreviewBytes: 1024, attendees: 50, conversations: 10, mailLookbackDays: 90, commitments: 25 },
    ...overrides,
  });

  const brief: MeetingPrepBrief = {
    payloadRevision: "rev",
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
    followUps: [],
    recentContext: [],
    withheldCount: 0,
  };

  function renderCard() {
    const handlers = { onOpenNote: vi.fn(), onOpenThread: vi.fn(), onOpenTask: vi.fn(), onChangeSources: vi.fn(), onDismiss: vi.fn(), onAgendaSaved: vi.fn() };
    render(<MeetingPrepBriefCard event={event} context={context()} brief={brief} ownAddresses={["me@example.com"]} {...handlers} />);
    return handlers;
  }

  it("opens the commitment and the file citations' own items", () => {
    const handlers = renderCard();
    const view = within(screen.getByRole("region", { name: "Suggested agenda brief" }));
    fireEvent.click(view.getByRole("button", { name: "Send Ann numbers" }));
    expect(handlers.onOpenTask).toHaveBeenCalledWith(expect.objectContaining({ id: "task-2", threadId: "t1" }));
    fireEvent.click(view.getByRole("button", { name: "Deck.pdf" }));
    expect(handlers.onOpenThread).toHaveBeenCalledWith("t-file");
    fireEvent.click(view.getByRole("button", { name: "Sketch.png" }));
    expect(handlers.onOpenNote).toHaveBeenCalledWith("n-file");
    // A file the context no longer lists is shown, not clickable.
    expect(view.queryByRole("button", { name: "Missing.pdf" })).not.toBeInTheDocument();
    expect(view.getByText("Missing.pdf")).toBeInTheDocument();
  });

  it("shows an alert when saving to the note fails, and keeps the selection for another try", async () => {
    const save = vi.spyOn(mailClient, "saveMeetingAgenda").mockRejectedValue(new Error("Note changed elsewhere"));
    const handlers = renderCard();
    fireEvent.click(screen.getByRole("button", { name: "Add Selected to Note" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Note changed elsewhere");
    expect(handlers.onAgendaSaved).not.toHaveBeenCalled();
    expect(screen.getByRole("button", { name: "Add Selected to Note" })).toBeEnabled();
    expect(screen.getByRole("checkbox", { name: /Approve creative/ })).toBeChecked();
    fireEvent.click(screen.getByRole("button", { name: "Add Selected to Note" }));
    await waitFor(() => expect(save).toHaveBeenCalledTimes(2));
  });
});
