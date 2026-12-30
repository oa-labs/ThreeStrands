import { act, cleanup, fireEvent, render, renderHook, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { saveAiFeatures, saveAiProvider, DEFAULT_AI_FEATURES } from "./aiSettings";
import { mailClient } from "./data/client";
import type { MeetingContext, MeetingReadiness, MeetingSection, ScheduleEvent } from "./domain";
import { MeetingPreparation } from "./MeetingPreparation";
import {  meetingsToPrepare, readinessSummary } from "./meetingPrep";
import { meetingEventReference } from "./meetingNoteEntry";
import { notesChanged } from "./noteMutations";
import { noteReferenceHref, type NoteReference } from "./noteEntities";
import { useMeetingPreparation } from "./useMeetingPreparation";
import { MeetingPrepActions } from "./meetingPrepActions";

afterEach(() => { cleanup(); vi.restoreAllMocks(); localStorage.clear(); });

const ME = "me@example.com";
const start = new Date(Date.now() + 60 * 60_000);
const meeting = (id = "evt", overrides: Partial<ScheduleEvent> = {}): ScheduleEvent => ({
  id, accountId: ME, calendarId: "work", title: `Meeting ${id}`, allDay: false,
  start: start.toISOString(), end: new Date(start.getTime() + 30 * 60_000).toISOString(), attendees: ["ann@example.org"], ...overrides,
});
const reference = (id = "evt") => meetingEventReference(meeting(id))!;
const section = <T,>(items: T[], extra: Partial<MeetingSection<T>> = {}): MeetingSection<T> => ({ status: "ready", items, omitted: 0, message: null, ...extra });
const limits = { noteSources: 20, priorOccurrences: 8, excerptBytes: 4096, linkedNotePreviewBytes: 1024, attendees: 50, conversations: 10, mailLookbackDays: 90, commitments: 25 };

function context(overrides: Partial<MeetingContext> = {}, ref: NoteReference = reference()): MeetingContext {
  return {
    reference: ref,
    event: { title: "Meeting evt", start: start.toISOString(), end: start.toISOString(), allDay: false, seriesId: "series", attendees: ["ann@example.org"], attendeesOmitted: 0, sourceMessageId: null, responseStatus: null },
    mailScope: [ME],
    thisMeeting: section([{ noteId: "daily:2026-11-16", title: "2026-11-16", dailyDate: "2026-11-16", revision: "r1", kind: "excerpt", text: "- [3pm](x) for Sync\n  - Decided to ship <!-- threestrands-task:1 -->", truncated: false, start: 0, end: 10 }]),
    previousMeetings: section([{ reference: { ...ref, id: "earlier" }, start: "2026-11-09T15:00:00Z", date: null, sources: [{ noteId: "daily:2026-11-09", title: "2026-11-09", dailyDate: "2026-11-09", revision: "r0", kind: "excerpt", text: "- Last week's notes", truncated: false, start: 0, end: 5 }] }]),
    seriesNotes: section([]),
    conversations: section([{ threadId: "t1", accountId: ME, subject: "Agenda thread", lastMessageAt: "2026-11-14T09:00:00Z", reason: "attendees", attendees: ["ann@example.org"], related: true }]),
    commitments: section([
      { id: "note:daily:2026-11-16:m1", title: "Send the deck", status: "open", noteId: "daily:2026-11-16", threadId: null, accountId: null, origin: "meetingNote", candidate: false },
      { id: "task-2", title: "Send Ann numbers", status: "open", noteId: null, threadId: "t1", accountId: ME, origin: "attendeeConversation", candidate: true },
    ]),
    followThrough: section([]),
    limits,
    ...overrides,
  };
}

function renderPrep(overrides: Partial<Parameters<typeof MeetingPreparation>[0]> = {}) {
  const handlers = { onOpenNote: vi.fn(), onOpenThread: vi.fn(), onOpenTask: vi.fn(), onClose: vi.fn() };
  render(<MeetingPreparation event={meeting()} mailAccounts={[{ email: ME, label: ME }, { email: "other@example.com", label: "Other" }]} {...handlers} {...overrides} />);
  return handlers;
}

describe("useMeetingPreparation", () => {
  it("ignores a late result for a meeting the view has left, and resets the mail scope per meeting", async () => {
    let resolveA: (value: MeetingContext) => void = () => {};
    const load = vi.spyOn(mailClient, "meetingContext").mockImplementation((ref) => ref.id === "a"
      ? new Promise((resolve) => { resolveA = resolve; })
      : Promise.resolve(context({}, ref)));
    const { result, rerender } = renderHook(({ ref }) => useMeetingPreparation(ref), { initialProps: { ref: reference("a") } });
    act(() => result.current.setMailScope(["other@example.com"]));
    rerender({ ref: reference("b") });
    await waitFor(() => expect(result.current.context?.reference.id).toBe("b"));
    await act(async () => resolveA(context({}, reference("a"))));
    expect(result.current.context?.reference.id).toBe("b");
    expect(load).toHaveBeenLastCalledWith(reference("b"), null);
    expect(result.current.mailScope).toBeNull();
  });

  it("reloads when notes change and when the mail scope changes", async () => {
    const load = vi.spyOn(mailClient, "meetingContext").mockImplementation(async (ref) => context({}, ref));
    const { result } = renderHook(() => useMeetingPreparation(reference()));
    await waitFor(() => expect(result.current.context).not.toBeNull());
    await act(async () => { await notesChanged("daily:2026-11-16"); });
    await waitFor(() => expect(load).toHaveBeenCalledTimes(2));
    act(() => result.current.setMailScope([ME, "other@example.com"]));
    await waitFor(() => expect(load).toHaveBeenLastCalledWith(reference(), [ME, "other@example.com"]));
  });
});

describe("MeetingPreparation", () => {
  it("shows the meeting's follow-through state from its notes and offers review and drafting only when wired", async () => {
    const reviewed = { noteId: "daily:2026-11-16", title: "2026-11-16", dailyDate: "2026-11-16", revision: "r1", date: "2026-11-16", text: "- Follow-through 2026-11-16: [Sync](x) <!-- threestrands-follow-through -->\n  - Decision: Ship", truncated: false, start: 0, end: 10 };
    const load = vi.spyOn(mailClient, "meetingContext").mockResolvedValue(context({ followThrough: section([reviewed]) }));
    const handlers = renderPrep({ onFollowThroughSaved: vi.fn(), onOpenFollowUp: vi.fn() });
    const region = within(await screen.findByRole("region", { name: "Follow-through" }));
    fireEvent.click(region.getByRole("button", { name: /Reviewed Mon, Nov 16/ }));
    expect(handlers.onOpenNote).toHaveBeenCalledWith("daily:2026-11-16", noteReferenceHref(reference()));
    expect(region.getByRole("button", { name: "Review Follow-through" })).toBeInTheDocument();
    expect(region.getByRole("button", { name: "Draft Follow-up" })).toBeInTheDocument();
    cleanup();

    load.mockResolvedValue(context());
    renderPrep();
    await screen.findByRole("region", { name: "This meeting" });
    expect(screen.queryByRole("region", { name: "Follow-through" })).not.toBeInTheDocument();
  });

  it("lists each section and opens its source, without taking focus", async () => {
    vi.spyOn(mailClient, "meetingContext").mockResolvedValue(context());
    const handlers = renderPrep();
    const view = within(await screen.findByRole("region", { name: "Preparation for Meeting evt" }));
    await view.findByText(/Decided to ship/);
    expect(document.activeElement).toBe(document.body);
    expect(view.getByRole("heading", { name: "Meeting evt" })).toBeInTheDocument();
    expect(within(view.getByRole("list", { name: "Attendees" })).getByText("ann@example.org")).toBeInTheDocument();
    expect(view.queryByText(/threestrands-task/)).not.toBeInTheDocument();

    fireEvent.click(view.getByRole("button", { name: /Decided to ship/ }));
    expect(handlers.onOpenNote).toHaveBeenCalledWith("daily:2026-11-16", noteReferenceHref(reference()));
    fireEvent.click(view.getByRole("button", { name: /Last week's notes/ }));
    expect(handlers.onOpenNote).toHaveBeenLastCalledWith("daily:2026-11-09", noteReferenceHref({ ...reference(), id: "earlier" }));
    fireEvent.click(view.getByRole("button", { name: /Agenda thread/ }));
    expect(handlers.onOpenThread).toHaveBeenCalledWith("t1");

    const commitments = within(view.getByRole("region", { name: "Open commitments" }));
    fireEvent.click(commitments.getByRole("button", { name: /Send the deck/ }));
    expect(handlers.onOpenTask).toHaveBeenCalledWith(expect.objectContaining({ id: "note:daily:2026-11-16:m1" }));
    expect(commitments.queryByText("Send Ann numbers")).not.toBeInTheDocument();
    expect(within(view.getByRole("region", { name: "Possibly related" })).getByText("Send Ann numbers")).toBeInTheDocument();

    fireEvent.click(view.getByRole("button", { name: "Close Preparation" }));
    expect(handlers.onClose).toHaveBeenCalled();
  });

  it("asks for mail accounts when the calendar has none, and looks only in the chosen ones", async () => {
    const load = vi.spyOn(mailClient, "meetingContext").mockImplementation(async (ref, scope) => scope
      ? context({ mailScope: scope }, ref)
      : context({ mailScope: [], conversations: section([], { status: "scopeRequired", message: "Choose which mail accounts to look in for related mail." }) }, ref));
    renderPrep();
    const view = within(await screen.findByRole("region", { name: "Preparation for Meeting evt" }));
    expect(await view.findByText("Choose which mail accounts to look in for related mail.")).toBeInTheDocument();
    fireEvent.click(view.getByRole("button", { name: "Choose Accounts…" }));
    const dialog = within(await screen.findByRole("dialog", { name: "Mail Accounts for This Meeting" }));
    expect(dialog.getByRole("button", { name: "Look in These Accounts" })).toBeDisabled();
    fireEvent.click(dialog.getByRole("checkbox", { name: "Other" }));
    fireEvent.click(dialog.getByRole("button", { name: "Look in These Accounts" }));
    await waitFor(() => expect(load).toHaveBeenLastCalledWith(reference(), ["other@example.com"]));
    expect(await view.findByText(/Looking in other@example.com/)).toBeInTheDocument();
  });

  it("asks to connect a mail account when there is none, without offering the account chooser", async () => {
    vi.spyOn(mailClient, "meetingContext").mockResolvedValue(context({
      mailScope: [],
      conversations: section([], { status: "scopeRequired", message: "Choose which mail accounts to look in for related mail." }),
    }));
    const onAddMailAccount = vi.fn();
    renderPrep({ mailAccounts: [], onAddMailAccount });
    const view = within(await screen.findByRole("region", { name: "Preparation for Meeting evt" }));
    expect(await view.findByText("Connect a mail account to see related conversations.")).toBeInTheDocument();
    expect(view.queryByRole("button", { name: "Choose Accounts…" })).not.toBeInTheDocument();
    expect(view.queryByRole("button", { name: "Mail Accounts…" })).not.toBeInTheDocument();
    expect(view.queryByText("Choose which mail accounts to look in for related mail.")).not.toBeInTheDocument();
    // Notes, series and previous-meeting parts are unchanged.
    expect(view.getByText(/Decided to ship/)).toBeInTheDocument();
    expect(within(view.getByRole("region", { name: "Previous meetings" })).getByText(/Last week's notes/)).toBeInTheDocument();
    fireEvent.click(view.getByRole("button", { name: "Add Mail Account" }));
    expect(onAddMailAccount).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("dialog", { name: "Mail Accounts for This Meeting" })).not.toBeInTheDocument();
  });

  it("explains unavailable, empty, and cut sections and keeps notes for a meeting missing from the cache", async () => {
    vi.spyOn(mailClient, "meetingContext").mockResolvedValue(context({
      event: null,
      previousMeetings: section([], { status: "unavailable", message: "Earlier meetings can't be ordered until this meeting's time is on this device." }),
      conversations: section([], { status: "unavailable", message: "Related mail needs this meeting's attendees, which aren't on this device." }),
      commitments: section([], { message: "Only commitments in this meeting's notes are shown." }),
      thisMeeting: section(context().thisMeeting.items, { status: "limited", omitted: 3 }),
    }));
    renderPrep();
    const view = within(await screen.findByRole("region", { name: "Preparation for Meeting evt" }));
    expect(await view.findByText(/only its notes are shown/)).toBeInTheDocument();
    expect(view.getByText(/Decided to ship/)).toBeInTheDocument();
    expect(view.getByText("3 more not shown.")).toBeInTheDocument();
    expect(view.getByText(/Earlier meetings can't be ordered/)).toBeInTheDocument();
    expect(view.getByText(/Related mail needs this meeting's attendees/)).toBeInTheDocument();
  });

  it("leads with mail likely about the meeting, keeps other attendee mail collapsed, and offers Add Note and the actions", async () => {
    const base = context();
    vi.spyOn(mailClient, "meetingContext").mockResolvedValue(context({
      event: { ...base.event!, attendees: ["ann@example.org", "bo@example.org"] },
      thisMeeting: section([]),
      conversations: section([
        { threadId: "inv", accountId: ME, subject: "Invitation: Meeting evt", lastMessageAt: "2026-11-12T09:00:00Z", reason: "title", attendees: [], related: true },
        { threadId: "both", accountId: ME, subject: "Budget for the review", lastMessageAt: "2026-11-13T09:00:00Z", reason: "attendees", attendees: ["ann@example.org", "bo@example.org"], related: true },
        { threadId: "solo", accountId: ME, subject: "Lunch on Friday", lastMessageAt: "2026-11-15T09:00:00Z", reason: "attendees", attendees: ["ann@example.org"], related: false },
      ]),
    }));
    const onAddNote = vi.fn();
    renderPrep({ onAddNote, actions: <button type="button">Reserve Prep Time</button> });
    const view = within(await screen.findByRole("region", { name: "Preparation for Meeting evt" }));
    const related = within(await view.findByRole("region", { name: "Conversations" }));
    expect(related.getByRole("button", { name: /Invitation: Meeting evt/ })).toHaveTextContent("Names this meeting");
    expect(related.getByRole("button", { name: /Budget for the review/ })).toBeInTheDocument();
    expect(related.queryByText("Lunch on Friday")).not.toBeInTheDocument();
    const other = view.getByRole("region", { name: "Other mail with attendees" });
    expect(within(other).getByText("Lunch on Friday")).not.toBeVisible();
    fireEvent.click(within(other).getByRole("button", { name: /Other mail with attendees/ }));
    expect(within(other).getByText("Lunch on Friday")).toBeVisible();

    expect(within(view.getByRole("group", { name: "Meeting actions" })).getByRole("button", { name: "Reserve Prep Time" })).toBeInTheDocument();
    fireEvent.click(within(view.getByRole("region", { name: "This meeting" })).getByRole("button", { name: "Add Note" }));
    expect(onAddNote).toHaveBeenCalled();
  });

  it("collapses long attendee lists behind a toggle and places follow-through actions inside the section body", async () => {
    const base = context();
    const six = ["a@example.org", "b@example.org", "c@example.org", "d@example.org", "e@example.org", "f@example.org"];
    vi.spyOn(mailClient, "meetingContext").mockResolvedValue(context({
      event: { ...base.event!, attendees: six },
    }));
    renderPrep({ onFollowThroughSaved: vi.fn(), onOpenFollowUp: vi.fn() });
    const view = within(await screen.findByRole("region", { name: "Preparation for Meeting evt" }));
    const attendees = within(await view.findByRole("list", { name: "Attendees" }));
    expect(attendees.getByText("a@example.org")).toBeInTheDocument();
    expect(attendees.queryByText("e@example.org")).not.toBeInTheDocument();
    fireEvent.click(attendees.getByRole("button", { name: "+2 more" }));
    expect(attendees.getByText("e@example.org")).toBeInTheDocument();
    expect(attendees.getByText("f@example.org")).toBeInTheDocument();

    const followThrough = view.getByRole("region", { name: "Follow-through" });
    const header = followThrough.querySelector(".context-section-header") as HTMLElement;
    expect(within(header).queryByRole("button", { name: "Review Follow-through" })).not.toBeInTheDocument();
    expect(within(header).queryByRole("button", { name: "Draft Follow-up" })).not.toBeInTheDocument();
    expect(within(followThrough).getByRole("button", { name: "Review Follow-through" })).toBeInTheDocument();
    expect(within(followThrough).getByRole("button", { name: "Draft Follow-up" })).toBeInTheDocument();
  });

  it("shows open promises, files, related notes, attendee names, invite description, and expands other attendee mail when no higher-confidence threads matched", async () => {
    const base = context();
    vi.spyOn(mailClient, "listContactProfiles").mockResolvedValue([
      { id: "c1", displayName: "Ann Lee", addresses: ["ann@example.org"], company: null, role: null, phone: null, notes: null, favorite: false, keepInTouchDays: null, lastContactedAt: null, updatedAt: "" } as never,
    ]);
    vi.spyOn(mailClient, "meetingContext").mockResolvedValue(context({
      event: { ...base.event!, description: "Review Q4 campaign metrics" },
      conversations: section([
        { threadId: "t-other", accountId: ME, subject: "Campaign draft", lastMessageAt: "2026-11-15T09:00:00Z", reason: "attendees", attendees: ["ann@example.org"], related: false, snippet: "Attached the updated slide deck", unread: true },
      ]),
      promises: section([
        { messageId: "m1", threadId: "t-other", accountId: ME, subject: "Campaign draft", recipients: ["ann@example.org"], excerpt: "I'll send the budget sheet Friday.", sentAt: "2026-11-14T10:00:00Z" },
      ]),
      files: section([
        { source: "mail", accountId: ME, threadId: "t-other", messageId: "m1", noteId: null, attachmentId: "att-1", filename: "Q4-Deck.pdf", mimeType: "application/pdf", size: 2048, sentAt: "2026-11-15T09:00:00Z", starred: true, contextLabel: "Campaign draft" },
      ]),
      relatedNotes: section([
        { noteId: "n-rel", title: "Marketing ideas", dailyDate: null, revision: "r1", kind: "linkedNote", text: "Explore partner webinars", truncated: false, start: 0, end: 24 },
      ]),
    }));
    const openAttachment = vi.spyOn(mailClient, "openAttachment").mockResolvedValue(undefined);
    const handlers = renderPrep();
    const view = within(await screen.findByRole("region", { name: "Preparation for Meeting evt" }));
    expect(await view.findByText("Review Q4 campaign metrics")).toBeInTheDocument();
    expect(await within(view.getByRole("list", { name: "Attendees" })).findByText("Ann Lee")).toBeInTheDocument();
    expect(view.queryByRole("region", { name: "Contact notes" })).not.toBeInTheDocument();

    // Open promises and Files render and activate cleanly.
    const promises = within(view.getByRole("region", { name: "Open promises" }));
    fireEvent.click(promises.getByRole("button", { name: /I'll send the budget sheet Friday/ }));
    expect(handlers.onOpenThread).toHaveBeenCalledWith("t-other");

    const files = within(view.getByRole("region", { name: "Files" }));
    fireEvent.click(files.getByRole("button", { name: /^Q4-Deck\.pdf/ }));
    expect(openAttachment).toHaveBeenCalledWith("m1", "att-1");

    const relatedNotes = within(view.getByRole("region", { name: "Related notes" }));
    fireEvent.click(relatedNotes.getByRole("button", { name: /Marketing ideas/ }));
    expect(handlers.onOpenNote).toHaveBeenCalledWith("n-rel", undefined);

    // Because no higher-confidence threads matched, Other mail with attendees starts expanded with its snippet.
    const other = within(view.getByRole("region", { name: "Other mail with attendees" }));
    expect(other.getByText(/Attached the updated slide deck/)).toBeVisible();
  });

  it("shows saved Contact notes for external attendees, deduplicates multi-address contacts, and opens the contact", async () => {
    const base = context();
    const profiles = [
      { id: "c-me", displayName: "Me", addresses: [ME], notes: "My own private note", links: [], photoData: null, favorite: false, sentCount: 0, receivedCount: 0, keepInTouch: {} },
      { id: "c-ann", displayName: "Ann Lee", addresses: ["ann@example.org", "ann.alt@example.org"], notes: "Lunch: my turn\nPrefers quiet tables", links: [], photoData: null, favorite: false, sentCount: 0, receivedCount: 0, keepInTouch: {} },
      { id: "c-bo", displayName: "Bo", addresses: ["bo@example.org"], notes: "   ", links: [], photoData: null, favorite: false, sentCount: 0, receivedCount: 0, keepInTouch: {} },
      { id: "derived:guest@example.org", displayName: "Guest", addresses: ["guest@example.org"], notes: "Should not appear", links: [], photoData: null, favorite: false, sentCount: 0, receivedCount: 0, keepInTouch: {} },
      { id: "c-cy", displayName: null, addresses: ["cy@example.org"], notes: "Always splits the check", links: [], photoData: null, favorite: false, sentCount: 0, receivedCount: 0, keepInTouch: {} },
    ];
    vi.spyOn(mailClient, "listContactProfiles").mockImplementation(async (query = "") =>
      profiles.filter((profile) => profile.addresses.some((address) => address.includes(query))) as never);
    vi.spyOn(mailClient, "meetingContext").mockResolvedValue(context({
      event: { ...base.event!, attendees: [ME, "ann@example.org", "ann.alt@example.org", "bo@example.org", "guest@example.org", "cy@example.org"] },
    }));
    const onOpenContact = vi.fn();
    renderPrep({ ownAddresses: [ME], onOpenContact });
    const view = within(await screen.findByRole("region", { name: "Preparation for Meeting evt" }));
    const notes = within(await view.findByRole("region", { name: "Contact notes" }));
    // Five external addresses auto-collapse the section until expanded.
    fireEvent.click(notes.getByRole("button", { name: /Contact notes/ }));
    expect(notes.getByText("Ann Lee")).toBeVisible();
    expect(notes.getByText(/Lunch: my turn\s+Prefers quiet tables/)).toBeVisible();
    expect(notes.getAllByRole("button", { name: /Ann Lee/ })).toHaveLength(1);
    expect(notes.getByText("cy@example.org")).toBeVisible();
    expect(notes.getByText("Always splits the check")).toBeVisible();
    expect(notes.queryByText("My own private note")).not.toBeInTheDocument();
    expect(notes.queryByText("Should not appear")).not.toBeInTheDocument();
    expect(notes.queryByText("Bo")).not.toBeInTheDocument();

    fireEvent.click(notes.getByRole("button", { name: /Ann Lee/ }));
    expect(onOpenContact).toHaveBeenCalledWith("c-ann");
  });

  it("omits Contact notes when no external attendees have saved notes", async () => {
    const base = context();
    vi.spyOn(mailClient, "listContactProfiles").mockResolvedValue([
      { id: "c-me", displayName: "Me", addresses: [ME], notes: "Own note", links: [], photoData: null, favorite: false, sentCount: 0, receivedCount: 0, keepInTouch: {} },
    ] as never);
    vi.spyOn(mailClient, "meetingContext").mockResolvedValue(context({
      event: { ...base.event!, attendees: [ME, "ann@example.org"] },
    }));
    renderPrep({ ownAddresses: [ME] });
    const view = within(await screen.findByRole("region", { name: "Preparation for Meeting evt" }));
    await view.findByRole("region", { name: "This meeting" });
    await waitFor(() => expect(mailClient.listContactProfiles).toHaveBeenCalled());
    expect(view.queryByRole("region", { name: "Contact notes" })).not.toBeInTheDocument();
  });

  it("auto-collapses Contact notes only when there are more than four external attendees", async () => {
    const base = context();
    const ann = { id: "c-ann", displayName: "Ann Lee", addresses: ["ann@example.org"], notes: "Lunch: her turn", links: [], photoData: null, favorite: false, sentCount: 0, receivedCount: 0, keepInTouch: {} };
    vi.spyOn(mailClient, "listContactProfiles").mockImplementation(async (query = "") =>
      (query === "ann@example.org" ? [ann] : []) as never);

    // 4 external attendees + own address -> expanded.
    const load = vi.spyOn(mailClient, "meetingContext").mockResolvedValue(context({
      event: { ...base.event!, attendees: [ME, "ann@example.org", "b@example.org", "c@example.org", "d@example.org"], attendeesOmitted: 0 },
    }));
    renderPrep({ ownAddresses: [ME] });
    const view = within(await screen.findByRole("region", { name: "Preparation for Meeting evt" }));
    expect(await within(await view.findByRole("region", { name: "Contact notes" })).findByText("Lunch: her turn")).toBeVisible();
    cleanup();

    // 5 listed external attendees -> collapsed until toggled.
    load.mockResolvedValue(context({
      event: { ...base.event!, attendees: ["ann@example.org", "b@example.org", "c@example.org", "d@example.org", "e@example.org"], attendeesOmitted: 0 },
    }));
    renderPrep({ ownAddresses: [ME] });
    const largeView = within(await screen.findByRole("region", { name: "Preparation for Meeting evt" }));
    const largeNotes = await largeView.findByRole("region", { name: "Contact notes" });
    expect(within(largeNotes).getByText("Lunch: her turn")).not.toBeVisible();
    fireEvent.click(within(largeNotes).getByRole("button", { name: /Contact notes/ }));
    expect(within(largeNotes).getByText("Lunch: her turn")).toBeVisible();
    cleanup();
    localStorage.clear();

    // 3 listed external attendees + 2 omitted -> 5 total -> collapsed.
    load.mockResolvedValue(context({
      event: { ...base.event!, attendees: ["ann@example.org", "b@example.org", "c@example.org"], attendeesOmitted: 2 },
    }));
    renderPrep({ ownAddresses: [ME] });
    const omittedView = within(await screen.findByRole("region", { name: "Preparation for Meeting evt" }));
    const omittedNotes = await omittedView.findByRole("region", { name: "Contact notes" });
    expect(within(omittedNotes).getByText("Lunch: her turn")).not.toBeVisible();
    fireEvent.click(within(omittedNotes).getByRole("button", { name: /Contact notes/ }));
    expect(within(omittedNotes).getByText("Lunch: her turn")).toBeVisible();
  });

  it("offers Try Again after a failure", async () => {
    const load = vi.spyOn(mailClient, "meetingContext").mockRejectedValueOnce(new Error("Database busy")).mockResolvedValue(context());
    renderPrep();
    fireEvent.click(await screen.findByRole("button", { name: "Try Again" }));
    await screen.findByText(/Decided to ship/);
    expect(load).toHaveBeenCalledTimes(2);
  });

  it("gates Prepare Agenda on AI provider and Meeting AI opt-in, reviews pre-checked sources, renders cited brief, and adds selected items to note with Undo", async () => {
    vi.spyOn(mailClient, "meetingContext").mockResolvedValue(context());
    const onOpenAiSettings = vi.fn();
    const onAgendaSaved = vi.fn();

    // No provider configured -> neither button nor Settings hint.
    renderPrep({ onOpenAiSettings, onAgendaSaved });
    await screen.findByRole("region", { name: "This meeting" });
    expect(screen.queryByRole("button", { name: /Prepare Agenda/ })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /Enable Meeting AI/ })).not.toBeInTheDocument();
    cleanup();

    // Provider configured, Meeting AI still off -> Settings link shown.
    saveAiProvider("openai");
    saveAiFeatures({ ...DEFAULT_AI_FEATURES, meetingAssistance: false });
    renderPrep({ onOpenAiSettings, onAgendaSaved });
    await screen.findByRole("region", { name: "This meeting" });
    expect(screen.queryByRole("button", { name: /Prepare Agenda/ })).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: /Enable Meeting AI/ }));
    expect(onOpenAiSettings).toHaveBeenCalledTimes(1);
    cleanup();

    // Meeting AI enabled -> Prepare Agenda opens source review modal with pre-checked sources and excluded note banner.
    saveAiFeatures({ ...DEFAULT_AI_FEATURES, meetingAssistance: true });
    vi.spyOn(mailClient, "meetingSourcePreview").mockResolvedValue({
      payloadRevision: "rev-abc",
      sources: [
        { sourceId: "note:daily:2026-11-16", kind: "note", id: "daily:2026-11-16", title: "2026-11-16", detail: "This meeting", revision: "r1", characters: 120, truncated: false, selected: true, excludedByNoteSetting: false },
        { sourceId: "note:private-1", kind: "note", id: "private-1", title: "Private diary", detail: "Related note", revision: "r2", characters: 80, truncated: false, selected: false, excludedByNoteSetting: true },
        { sourceId: "thread:t1", kind: "conversation", id: "t1", title: "Agenda thread", detail: "2026-11-14", revision: "2026-11-14", characters: 240, truncated: false, selected: true, excludedByNoteSetting: false },
      ],
      excludedNoteTitles: ["Private diary"],
      totalSelectedCharacters: 360,
      budgetCharacters: 36_000,
      overBudget: false,
    });
    const prepareBrief = vi.spyOn(mailClient, "prepareMeetingBrief").mockResolvedValue({
      payloadRevision: "rev-abc",
      agendaItems: [
        {
          topic: "Approve Q4 creative",
          detail: "Finalize the deck before launch.",
          citations: [{ sourceId: "thread:t1", kind: "conversation", id: "t1", title: "Agenda thread" }],
        },
      ],
      followUps: [
        {
          text: "Send the deck",
          owner: "you",
          citations: [{ sourceId: "note:daily:2026-11-16", kind: "note", id: "daily:2026-11-16", title: "2026-11-16" }],
        },
      ],
      recentContext: [
        {
          summary: "Ann shared the latest agenda thread.",
          citations: [{ sourceId: "thread:t1", kind: "conversation", id: "t1", title: "Agenda thread" }],
        },
      ],
      withheldCount: 1,
    });
    const saveAgenda = vi.spyOn(mailClient, "saveMeetingAgenda").mockResolvedValue({
      operationId: "op-1",
      note: { id: "daily:2026-11-16", title: "2026-11-16", body: "updated", dailyDate: "2026-11-16", createdAt: "t0", updatedAt: "r2", trashed: false, trashedAt: null },
      inserted: "  - Approve Q4 creative\n",
      start: 10,
      end: 34,
      replayed: false,
    });
    const undoAgenda = vi.spyOn(mailClient, "undoMeetingAgenda").mockResolvedValue({
      note: { id: "daily:2026-11-16", title: "2026-11-16", body: "original", dailyDate: "2026-11-16", createdAt: "t0", updatedAt: "r3", trashed: false, trashedAt: null },
    });

    const handlers = renderPrep({ onOpenAiSettings, onAgendaSaved });
    await screen.findByRole("region", { name: "This meeting" });
    fireEvent.click(screen.getByRole("button", { name: "Prepare Agenda…" }));

    const dialog = within(await screen.findByRole("dialog", { name: "Prepare Meeting Agenda" }));
    expect(await dialog.findByText(/Excluded from AI \(1\): Private diary/)).toBeInTheDocument();
    expect(dialog.getByRole("checkbox", { name: /Private diary/ })).toBeDisabled();
    expect(dialog.getByRole("checkbox", { name: /Agenda thread/ })).toBeChecked();

    fireEvent.click(dialog.getByRole("button", { name: "Generate Agenda" }));
    await waitFor(() => expect(prepareBrief).toHaveBeenCalledTimes(1));

    // Everything stays inside the dialog; nothing is inserted into the sidebar.
    expect(screen.queryByRole("region", { name: "Suggested agenda brief" })).not.toBeInTheDocument();
    expect(await dialog.findByDisplayValue(/Approve Q4 creative/)).toBeInTheDocument();
    expect(dialog.getByText("1 unverified suggestion was withheld.")).toBeInTheDocument();

    // Clicking a citation closes the dialog, navigates, and lets the user resume.
    const agendaThread = dialog.getAllByRole("button", { name: "Agenda thread" })[0];
    expect(agendaThread).toBeDefined();
    if (!agendaThread) throw new Error("expected Agenda thread button");
    fireEvent.click(agendaThread);
    expect(handlers.onOpenThread).toHaveBeenCalledWith("t1");
    expect(screen.queryByRole("dialog", { name: "Prepare Meeting Agenda" })).not.toBeInTheDocument();

    // Reopen via Resume Agenda… and verify the generated draft persisted.
    fireEvent.click(screen.getByRole("button", { name: "Resume Agenda…" }));
    const resumed = within(await screen.findByRole("dialog", { name: "Prepare Meeting Agenda" }));
    expect(await resumed.findByDisplayValue(/Approve Q4 creative/)).toBeInTheDocument();

    // Adding selected items calls saveMeetingAgenda, closes the dialog, and hands Undo to onAgendaSaved.
    fireEvent.click(resumed.getByRole("button", { name: "Add to Note" }));
    await waitFor(() => expect(saveAgenda).toHaveBeenCalledTimes(1));
    const saveCall = saveAgenda.mock.calls[0];
    expect(saveCall).toBeDefined();
    if (!saveCall) throw new Error("expected saveMeetingAgenda call");
    expect(saveCall[6]).toEqual([
      "Approve Q4 creative — Finalize the deck before launch.",
      "Follow-up: Send the deck",
    ]);
    await waitFor(() => expect(onAgendaSaved).toHaveBeenCalledTimes(1));
    expect(screen.queryByRole("dialog", { name: "Prepare Meeting Agenda" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Prepare Agenda…" })).toBeInTheDocument();
    const savedAgenda = onAgendaSaved.mock.calls[0]?.[0];
    expect(savedAgenda).toBeDefined();
    if (!savedAgenda) throw new Error("expected saved agenda");
    await act(async () => { await savedAgenda.undo(); });
    expect(undoAgenda).toHaveBeenCalledTimes(1);
  });
});

describe("MeetingPrepActions", () => {
  it("offers Add Note until the meeting has a note, then Open Note, with Join and Open in Calendar (no Reserve Prep Time)", async () => {
    const handlers = { onAddNote: vi.fn(), onOpenInCalendar: vi.fn() };
    const online = meeting("evt", { conferenceUrl: "https://meet.example.com/x" });
    const { unmount } = render(<MeetingPrepActions event={online} {...handlers} />);
    fireEvent.click(await screen.findByRole("button", { name: "Add Note" }));
    fireEvent.click(screen.getByRole("button", { name: "Open in Calendar" }));
    expect(screen.getByRole("button", { name: "Join" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Reserve Prep Time" })).not.toBeInTheDocument();
    expect(handlers.onAddNote).toHaveBeenCalled();
    expect(handlers.onOpenInCalendar).toHaveBeenCalled();
    unmount();

    await mailClient.createNote("Notes for evt", `- [Meeting](${noteReferenceHref(reference())})`);
    render(<MeetingPrepActions event={meeting()} onAddNote={vi.fn()} showJoin={false} />);
    expect(await screen.findByRole("button", { name: "Open Note" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Join" })).not.toBeInTheDocument();
  });
});

describe("meeting readiness", () => {
  const readiness = (overrides: Partial<MeetingReadiness> = {}): MeetingReadiness => ({
    reference: reference(), eventAvailable: true, hasOccurrenceNote: true, priorOccurrencesWithNotes: 2, seriesNotes: 0,
    openCommitments: 1, candidateCommitments: 0, latestCorrespondenceAt: "2026-11-14T09:00:00Z", scopeRequired: false, followThrough: "notReviewed", unavailableSections: [], error: null, ...overrides,
  });

  it("describes readiness as facts, not a score", () => {
    expect(readinessSummary(readiness())).toMatch(/^Has notes · 2 earlier meetings with notes · 1 open commitment · Last mail /);
    expect(readinessSummary(readiness({ hasOccurrenceNote: false, priorOccurrencesWithNotes: 0, openCommitments: 0, scopeRequired: true }))).toBe("No notes yet · Choose mail accounts");
    expect(readinessSummary(readiness({ hasOccurrenceNote: false, priorOccurrencesWithNotes: 0, openCommitments: 0, scopeRequired: true }), true)).toBe("No notes yet");
    expect(readinessSummary(readiness({ error: "x" }))).toBe("Couldn't check this meeting");
  });

  it("lists meetings still to come that a note can link, without declined ones or working locations", () => {
    const now = new Date();
    const ended = meeting("ended", { start: new Date(now.getTime() - 3_600_000).toISOString(), end: new Date(now.getTime() - 1_800_000).toISOString() });
    const declined = meeting("declined", { responseStatus: "declined" });
    const location = meeting("loc", { eventType: "workingLocation" });
    const noCalendar = { ...meeting("bare"), calendarId: undefined };
    expect(meetingsToPrepare([meeting("a"), ended, declined, location, noCalendar], now).map((event) => event.id)).toEqual(["a"]);
  });

});
