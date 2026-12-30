import { notesChanged } from "./noteMutations";
import { useMemo, useState } from "react";
import type { Message, ScheduleEvent, Thread, ThreadDetail, ThreadTask } from "./domain";
import { addMeetingToDailyNote, addToNote, planningMeetingNote } from "./noteCapture";
import type { AddToNoteSubmission } from "./AddToNoteDialog";
import { conversationParticipants } from "./conversationParticipants";
import { snapshotMessageSelection } from "./messageSelection";
import type { MessageQuote } from "./selectedMessageQuote";
import { meetingDate, meetingEventReference, primaryMeetingNote } from "./meetingNoteEntry";
import type { MeetingEntry } from "./noteMeetings";
import { dailyNoteName } from "./noteDates";
import { markdownEntityLink, parseNoteReference, noteReferenceHref } from "./noteEntities";
import { chatAnswerNoteTitle } from "./chatAnswerNote";
import { commands, type CommandResult } from "./commands";
import { mailClient } from "./data/client";
import { errorMessage } from "./errors";
import { eventDate } from "./calendarTime";
import type { useAccounts } from "./useAccounts";
import type { useCalendarAccounts } from "./useCalendarAccounts";
import type { useCommandUndo } from "./useCommandExecution";
import type { useMailNavigation } from "./useMailNavigation";
import type { useTaskActions } from "./useTaskActions";
import type { useThreadIntelligence } from "./useThreadIntelligence";
import type { useWorkspaces } from "./useWorkspaces";
import type { Notice } from "./useNotice";

type Options = Pick<ReturnType<typeof useThreadIntelligence>, "ownAddresses"> & {
  workspaces: Pick<ReturnType<typeof useWorkspaces>, "openNote" | "setRightWorkspace" | "openCalendarView" | "contactCardActions">;
  navigation: Pick<ReturnType<typeof useMailNavigation>, "jumpToThread" | "switchAccount">;
  taskWorkspaceRef: ReturnType<typeof useTaskActions>["taskWorkspaceRef"];
  rememberUndo: ReturnType<typeof useCommandUndo>["rememberUndo"];
  accounts: ReturnType<typeof useAccounts>["accounts"];
  calendarAccounts: ReturnType<typeof useCalendarAccounts>["accounts"];
  visibleDetail: ThreadDetail | null;
  displayedMessages: Message[];
  activeMessageId: string | null;
  latestDisplayedMessageId: string | undefined;
  setNotice: (notice: Notice | null) => void;
};

/** Cross-workspace note workflows: capturing into a note and opening note entity references. */
export function useNoteWorkflows({
  workspaces, navigation, taskWorkspaceRef, rememberUndo,
  accounts, calendarAccounts, ownAddresses, visibleDetail, displayedMessages,
  activeMessageId, latestDisplayedMessageId, setNotice,
}: Options) {
  const { openNote, setRightWorkspace, openCalendarView, contactCardActions } = workspaces;
  const { jumpToThread, switchAccount } = navigation;
  const [notesReturnMail, setNotesReturnMail] = useState(false);
  const openCapturedNote = (id: string, referenceHref?: string) => { setNotesReturnMail(true); openNote(id, undefined, referenceHref); };
  // Add Note for a calendar event, from an agenda, Today, the event's
  // details, or the palette while those details are open.
  const [meetingNoteEvent, setMeetingNoteEvent] = useState<ScheduleEvent | null>(null);
  const openMeetingNote = async (event: ScheduleEvent) => {
    const reference = meetingEventReference(event);
    if (!reference) return;
    try {
      // Recheck on activation so changes since the rail loaded cannot create
      // another entry through Today, the agenda, or the command palette.
      const existing = primaryMeetingNote(await mailClient.noteBacklinks(reference));
      if (existing) openNote(existing.noteId, undefined, noteReferenceHref(reference));
      else setMeetingNoteEvent(event);
    } catch (reason) {
      setNotice({ message: errorMessage(reason) });
    }
  };
  // Add Note for a task: a new note titled for the task that begins with a link to it.
  const addTaskNote = async (task: ThreadTask) => {
    try {
      let title = task.title, copy = 1;
      while (await mailClient.findNoteByTitle(title)) title = `${task.title} (${++copy})`;
      const link = markdownEntityLink(task.title, { version: 1, kind: "task", id: task.id });
      const note = await mailClient.createNote(title, `${link}\n\n`);
      void notesChanged(note.id, { kind: "saved", note, previous: null });
      openNote(note.id);
    } catch (reason) {
      setNotice({ message: errorMessage(reason) });
    }
  };
  // Save as Note for a chat answer: a new note with the answer, ending with a link back to the conversation.
  const saveChatAnswerAsNote = async (thread: Thread, answer: string, question: string | undefined) => {
    try {
      const base = chatAnswerNoteTitle(answer, question);
      let title = base, copy = 1;
      while (await mailClient.findNoteByTitle(title)) title = `${base} (${++copy})`;
      const link = markdownEntityLink(thread.subject || "(no subject)", { version: 1, kind: "conversation", id: thread.providerThreadId, account: thread.accountId });
      const note = await mailClient.createNote(title, `${answer}\n\nFrom ${link}\n`);
      void notesChanged(note.id, { kind: "saved", note, previous: null });
      setNotice({ message: `Saved to note “${title}”`, action: { label: "Open Note", run: () => openNote(note.id) } });
    } catch (reason) {
      setNotice({ message: errorMessage(reason) });
      throw reason;
    }
  };
  const meetingOwnAddresses = useMemo(() => [...ownAddresses, ...calendarAccounts.map((account) => account.email)], [ownAddresses, calendarAccounts]);
  const ownAddressList = useMemo(() => [...ownAddresses], [ownAddresses]);
  // Add to Note: the message holding the selection, else the one being read.
  const [addToNoteSource, setAddToNoteSource] = useState<{ thread: Thread; message: Message; quote: string | null } | null>(null);
  const openAddToNote = (snapshot?: MessageQuote | null) => {
    if (!visibleDetail) return;
    const quote = snapshot === undefined ? snapshotMessageSelection() : snapshot;
    const quoted = quote ? displayedMessages.find((item) => item.id === quote.messageId) : undefined;
    const message = quoted ?? displayedMessages.find((item) => item.id === (activeMessageId ?? latestDisplayedMessageId));
    if (!message || message.id.startsWith("outbox-")) { setNotice({ message: "That message hasn't been sent yet." }); return; }
    setAddToNoteSource({ thread: visibleDetail.thread, message, quote: quoted ? quote!.text : null });
  };
  const addToNoteParticipants = useMemo(
    () => addToNoteSource ? conversationParticipants(visibleDetail, new Set(accounts.map((account) => account.email.toLocaleLowerCase()))) : [],
    [addToNoteSource, visibleDetail, accounts],
  );
  const submitAddToNote = async (input: AddToNoteSubmission) => {
    if (!addToNoteSource) return;
    const { thread } = addToNoteSource;
    const added = await addToNote({ ...input, thread: thread.id, message: addToNoteSource.message.id });
    setAddToNoteSource(null);
    const name = added.note.dailyDate ? dailyNoteName(added.note.dailyDate) : added.note.title;
    const href = noteReferenceHref({ version: 1, kind: "conversation", id: thread.providerThreadId, account: thread.accountId });
    const action = { label: "Open Note", run: () => openCapturedNote(added.note.id, added.added && (!input.draft || input.draft.includeSource) ? href : undefined) };
    if (!added.added) { setNotice({ message: `Already in ${name}`, action }); return; }
    const result: CommandResult = {
      message: `Added to ${name}`, action,
      undoAction: async () => {
        try { await added.undo(); }
        catch (e) { setNotice({ message: errorMessage(e), action }); }
      },
    };
    rememberUndo(commands.find((command) => command.id === "notes.add")!, result);
  };
  const openPlanningMeetingNote = async (event: ScheduleEvent) => {
    try {
      const target = await planningMeetingNote(event, meetingOwnAddresses);
      openNote(target.noteId, undefined, target.href);
      const undo = target.undo;
      if (undo) setNotice({ message: `Added to ${dailyNoteName(meetingDate(event))}`, undo: () => void undo().catch((reason) => setNotice({ message: errorMessage(reason) })) });
    } catch (reason) { setNotice({ message: errorMessage(reason) }); }
  };
  const addMeeting = async (date: string, entry: MeetingEntry) => {
    const added = await addMeetingToDailyNote(date, entry);
    setMeetingNoteEvent(null);
    const action = { label: "Open Note", run: () => openNote(added.meetingNote?.id ?? added.note.id, undefined, added.meetingNote ? undefined : noteReferenceHref(entry.event)) };
    if (!added.changed) { setNotice({ message: "Already in the note", action }); return; }
    setNotice({
      message: added.added ? `Added to ${dailyNoteName(date)}` : `Restored ${dailyNoteName(date)}`, action,
      undo: () => void added.undo().catch((e) => setNotice({ message: errorMessage(e), action })),
    });
  };
  const openEntityReference = async (href: string) => {
    const ref = parseNoteReference(href);
    if (!ref) throw new Error("Invalid note reference");
    if (ref.kind === "conversation") {
      const thread = await mailClient.resolveNoteConversation(ref);
      if (!thread) throw new Error("Unavailable on this device");
      jumpToThread(thread);
    } else if (ref.kind === "task") {
      if (ref.note) {
        const note = await mailClient.getNote(ref.note);
        if (!note || note.trashed) throw new Error("Unavailable on this device");
        const doc = await mailClient.noteDocument(ref.note);
        if (!doc.items.some((item) => item.id === ref.id)) throw new Error("Unavailable on this device");
        openNote(ref.note, ref.id);
      }
      else {
        const task = await mailClient.getTask(ref.id);
        if (!task) throw new Error("Unavailable on this device");
        switchAccount(null);
        setRightWorkspace("tasks");
        requestAnimationFrame(() => taskWorkspaceRef.current?.openTask(task.id));
      }
    } else if (ref.kind === "contact") {
      const contact = await mailClient.resolveNoteContact(ref);
      if (!contact) throw new Error(`No contact for ${ref.id} on this device`);
      contactCardActions.onOpenContact(contact);
    } else {
      const event = await mailClient.resolveNoteEvent(ref);
      if (!event) throw new Error("Unavailable on this device");
      openCalendarView(eventDate(event), event);
    }
  };

  return {
    notesReturnMail, setNotesReturnMail, openCapturedNote,
    meetingNoteEvent, setMeetingNoteEvent, openMeetingNote,
    addTaskNote, saveChatAnswerAsNote, meetingOwnAddresses, ownAddressList,
    addToNoteSource, setAddToNoteSource, openAddToNote,
    addToNoteParticipants, submitAddToNote, openPlanningMeetingNote, addMeeting,
    openEntityReference,
  };
}
