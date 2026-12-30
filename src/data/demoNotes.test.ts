import { describe, expect, it } from "vitest";
import { createDemoNotes } from "./demoNotes";
import { createDemoMeetings } from "./demoMeetings";
import { noteReferenceHref } from "../noteEntities";
import type { MeetingEntry } from "../noteMeetings";
import type { ContactProfile, Thread, ThreadTask } from "../domain";

describe("demo notes", () => {
  it("offers contacts by name or address and conversations by participant with stable references", async () => {
    const contacts = [
      { id: "c-ada", displayName: "Ada", addresses: ["ada@example.com", "ada@work.example"] },
      { id: "c-other", displayName: "Ada", addresses: ["other@example.com"] },
    ] as ContactProfile[];
    const threads = [
      { id: "local-personal", providerThreadId: "same-provider", accountId: "personal@example.com", subject: "Review", participants: ["Ada <ada@example.com>"], lastMessageAt: "2026-11-10T15:00:00Z" },
      { id: "local-work", providerThreadId: "same-provider", accountId: "work@example.com", subject: "Review", participants: ["Ada <ada@example.com>"], lastMessageAt: "2026-11-09T15:00:00Z" },
    ] as Thread[];
    const notes = createDemoNotes({ contacts: () => contacts, threads: () => threads, tasks: () => [], events: () => [] });
    expect(await notes.noteLinkChoices("contact", "Ada")).toHaveLength(2);
    const found = await notes.noteLinkChoices("contact", "ada@work.example");
    expect(found).toHaveLength(1);
    const foundContact = found[0];
    if (!foundContact) throw new Error("expected a matched contact");
    expect(foundContact.reference).toEqual({ version: 1, kind: "contact", id: "ada@example.com", contact: "c-ada" });
    expect(await notes.resolveNoteContact(foundContact.reference)).toBe("c-ada");
    const mail = await notes.noteLinkChoices("conversation", "ada@example.com");
    expect(mail.map((choice) => choice.sentAt)).toEqual(threads.map((thread) => thread.lastMessageAt));
    const [personalMail, workMail] = mail;
    if (!personalMail || !workMail) throw new Error("expected two conversation matches");
    expect(await notes.resolveNoteConversation(personalMail.reference)).toBe("local-personal");
    expect(await notes.resolveNoteConversation(workMail.reference)).toBe("local-work");
  });
  it("loads seeded notes by the native rules, the last seed most recently changed", async () => {
    const notes = createDemoNotes(undefined, [
      { title: "Project plan", body: "- ( ) Ship it\n" },
      { dailyDate: "2026-11-09", body: "Linked to [[Project plan]]\n" },
    ]);
    expect((await notes.listRecentNotes(10)).map((note) => note.title)).toEqual(["2026-11-09", "Project plan"]);
    expect((await notes.getDailyNote("2026-11-09"))?.body).toContain("[[Project plan]]");
    expect(await notes.listNoteTasks()).toEqual([expect.objectContaining({ title: "Ship it", checked: false })]);
    expect(() => createDemoNotes(undefined, [{ title: "a|b", body: "" }])).toThrow("can't contain");
    expect(() => createDemoNotes(undefined, [{ title: "Plan", body: "" }, { title: "plan", body: "" }])).toThrow("already exists");
    expect(() => createDemoNotes(undefined, [{ dailyDate: "Nov 9", body: "" }])).toThrow("valid date");
  });

  it.each([
    "- [Meeting](EVENT) for plain title\n- [[Target]]",
    "- [Meeting](EVENT) for plain title\n  - Read [[Target]]",
    "- [Meeting](EVENT) for `[[Target]]`",
    "- [Meeting](EVENT) for \\[[Target]]",
    "- [Meeting](EVENT) for [[Target]] and [[Other]]",
    "> [Meeting](EVENT) for [[Target]]",
    "```\n- [Meeting](EVENT) for [[Target]]\n```",
  ])("does not promote unrelated or ambiguous wiki links: %s", async (body) => {
    const notes = createDemoNotes();
    const reference = { version: 1 as const, kind: "event" as const, id: "occurrence", account: "you@example.com", calendar: "work" };
    const target = await notes.createNote("Target", "");
    await notes.createNote("Other", "");
    await notes.saveDailyNote("2026-11-18", body.replace("EVENT", noteReferenceHref(reference)), null);
    expect((await notes.noteBacklinks(reference)).some((row) => row.noteId === target.id)).toBe(false);
  });

  it("creates one dated note per occurrence day and reuses it the same day", async () => {
    const notes = createDemoNotes();
    const entry = (id: string): MeetingEntry => ({
      event: { version: 1, kind: "event", id, account: "you@example.com", calendar: "work" },
      time: "9:30am",
      attendees: [],
      name: "Operations Team Meeting",
      linkNote: true,
      dateFormat: "iso",
    });
    const first = await notes.addMeetingToDailyNote("2026-11-16", entry("evt-week-1"));
    expect(first.createdMeetingNote).toBe(true);
    expect(first.meetingNote?.title).toBe("Operations Team Meeting - 2026-11-16");

    const sameDay = await notes.addMeetingToDailyNote("2026-11-16", entry("evt-week-1-again"));
    expect(sameDay.createdMeetingNote).toBe(false);
    expect(sameDay.meetingNote?.id).toBe(first.meetingNote?.id);

    const nextWeek = await notes.addMeetingToDailyNote("2026-11-23", entry("evt-week-2"));
    expect(nextWeek.createdMeetingNote).toBe(true);
    expect(nextWeek.meetingNote?.title).toBe("Operations Team Meeting - 2026-11-23");
    expect(nextWeek.meetingNote?.id).not.toBe(first.meetingNote?.id);
  });

  it("saves ad-hoc follow-through into the dated note for the review day", async () => {
    const notes = createDemoNotes();
    const meetings = createDemoMeetings({
      events: () => [],
      threads: () => [],
      tasks: () => [],
      mailAccounts: () => [],
      ownAddresses: () => [],
      threadForMessage: () => null,
      notes,
    });
    const accepted = {
      date: "2026-11-16",
      dateFormat: "iso" as const,
      meeting: "Design Review",
      items: [{ kind: "decision" as const, text: "Ship the palette" }],
    };
    const first = await meetings.saveAdhocFollowThrough("2026-11-16", "2:15 PM", null, "op-dated-1", accepted, true);
    expect(first.note.title).toBe("Design Review - 2026-11-16");

    const daily = await notes.getDailyNote("2026-11-16");
    const second = await meetings.saveAdhocFollowThrough("2026-11-16", "3:00 PM", daily?.updatedAt ?? null, "op-dated-2", accepted, true);
    expect(second.note.id).toBe(first.note.id);
  });

  it("creates a waiting-for task for a waiting item, links it, and cancels it on undo", async () => {
    const notes = createDemoNotes();
    const tasks: ThreadTask[] = [];
    const meetings = createDemoMeetings({
      events: () => [],
      threads: () => [],
      tasks: () => tasks,
      mailAccounts: () => ["me@example.com"],
      ownAddresses: () => [],
      threadForMessage: () => null,
      notes,
    });
    const saved = await meetings.saveAdhocFollowThrough("2026-11-16", "2:15 PM", null, "op-waiting-1", {
      date: "2026-11-16",
      meeting: "Design Review",
      items: [{ kind: "waiting", text: "Dana sends pricing", followUp: "2026-11-20", accountId: "me@example.com" }],
    });
    expect(saved.waitingTaskIds).toHaveLength(1);
    expect(tasks).toHaveLength(1);
    expect(tasks[0]).toMatchObject({ title: "Dana sends pricing", kind: "waiting_for", dueKind: "date", dueValue: "2026-11-20", status: "open", accountId: "me@example.com", threadId: null });
    expect(saved.note.body).toContain("[Dana sends pricing](threestrands:task/");

    const daily = await notes.getDailyNote("2026-11-16");
    await expect(meetings.saveAdhocFollowThrough("2026-11-16", "3:00 PM", daily?.updatedAt ?? null, "op-waiting-2", {
      date: "2026-11-16",
      meeting: "Design Review",
      items: [{ kind: "waiting", text: "Dana sends pricing", followUp: "2026-11-20", accountId: "nobody@example.com" }],
    })).rejects.toThrow("account");
    expect(tasks).toHaveLength(1);

    await meetings.undoMeetingFollowThrough("op-waiting-1");
    const cancelledTask = tasks[0];
    if (!cancelledTask) throw new Error("expected a waiting task");
    expect(cancelledTask.status).toBe("cancelled");
  });

  it("ranks title matches ahead of prose matches ahead of link-only references", async () => {
    const notes = createDemoNotes();
    const dailyStub = await notes.saveDailyNote("2026-12-21", "- 10:00 am met for [[My EO Software Consultancy Forum - Overview]]", null);
    const linkOnly = await notes.createNote("EO", "- [[My EO Software Consultancy Forum - Overview]]");
    const prose = await notes.createNote("Joel/Jill - May 13, 2026", "Spoke with her team and consultant.");
    const titleMatch = await notes.createNote("My EO Software Consultancy Forum - Overview", "Background notes.");

    const ids = (await notes.searchNotes("consultan", 10)).map((hit) => hit.id);
    expect(ids).toEqual([titleMatch.id, prose.id, linkOnly.id, dailyStub.note!.id]);
  });

  it("prefers more matches over shorter notes and favors recently visited notes on equal matches", async () => {
    const notes = createDemoNotes();
    const filler = "Background operations context. ".repeat(40);
    const rich = await notes.createNote("Quarterly Review", `${filler} consultant one, consultant two, consultant three.`);
    const tiny = await notes.createNote("Quick Note", "consultant");
    expect((await notes.searchNotes("consultan", 10)).map((hit) => hit.id)).toEqual([rich.id, tiny.id]);

    const first = await notes.createNote("Consultancy Alpha", "notes");
    const second = await notes.createNote("Consultancy Beta", "notes");
    expect((await notes.searchNotes("consultan", 10)).slice(0, 2).map((hit) => hit.id)).toEqual([second.id, first.id]);
    await notes.recordNoteVisit(first.id);
    expect((await notes.searchNotes("consultan", 10)).slice(0, 2).map((hit) => hit.id)).toEqual([first.id, second.id]);
  });

  it("orders recent and starred lists by edit time while link suggestions keep visit recency", async () => {
    const notes = createDemoNotes();
    const older = await notes.createNote("Older note", "one");
    const newer = await notes.createNote("Newer note", "two");
    await notes.setNoteStarred(older.id, true);
    await notes.setNoteStarred(newer.id, true);

    await notes.recordNoteVisit(older.id);
    expect((await notes.listRecentNotes(10)).map((note) => note.id)).toEqual([newer.id, older.id]);
    expect((await notes.listStarredNotes(10)).map((note) => note.id)).toEqual([newer.id, older.id]);
    expect((await notes.suggestNoteTitles("", 10)).map((note) => note.id)).toEqual([older.id, newer.id]);

    await notes.updateNote(older.id, older.title, "one edited", older.updatedAt);
    expect((await notes.listRecentNotes(10)).map((note) => note.id)).toEqual([older.id, newer.id]);
    expect((await notes.listStarredNotes(10)).map((note) => note.id)).toEqual([older.id, newer.id]);
  });
});
