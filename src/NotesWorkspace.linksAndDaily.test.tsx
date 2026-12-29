import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { mailClient } from "./data/client";
import { NotesWorkspace, relinkMessage } from "./NotesWorkspace";
import { lastEditorProps } from "./test/NoteEditorStub";
import { formatNoteDate } from "./noteDates";
import { noteTitleKey as noteTitleKeyOf } from "./noteWikiLinks";
import type { CalendarOption, ContactProfile, ScheduleEvent } from "./domain";
import { clearScheduleCache } from "./calendarScheduleCache";
import { todayTarget, writeLastNoteTarget } from "./noteDrafts";
import { markdownEntityLink } from "./noteEntities";
import { replicatedSyncConflicts } from "./replicatedSync";
import { restoreClipboard, shortcuts, uniqueTitle } from "./test/notesWorkspaceHarness";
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
