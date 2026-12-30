import { useCallback, useEffect, useRef, useState } from "react";
import type {
  ActionProposal,
  AvailabilityCandidate,
  CalendarEventPreview,
  MeetingProposal,
  OpenedCalendarFile,
  ScheduleEvent,
  ThreadDetail,
} from "./domain";
import { formatAvailabilityText, formatConfirmationText, formatSavedConfirmationText } from "./actionDrafting";
import type { CalendarAddition, ScheduleSlot } from "./MeetingScheduler";
import { proactiveBriefSender } from "./proactiveBrief";
import { listenForOpenedCalendarFiles } from "./calendarFiles";
import { calendarEventRange } from "./CalendarAttachment";
import { calendarDescriptionText } from "./calendarDescription";
import { revalidateScheduleCache } from "./calendarScheduleCache";
import { eventDate } from "./calendarTime";
import { parseAddress } from "./emailAddress";
import { logBackgroundFailure } from "./errors";
import { announceOfferedHoldsChanged } from "./offeredHolds";
import type { useWorkspaces } from "./useWorkspaces";
import type { useCorrespondence } from "./useCorrespondence";
import type { useAppPreferences } from "./useAppPreferences";
import type { ProposalSource, useThreadIntelligence } from "./useThreadIntelligence";
import type { SettingsSection } from "./settingsPanelTypes";
import type { Notice } from "./useNotice";

/** Reads a `YYYY-MM-DD` value as a local calendar day, not UTC midnight. */
function localDay(value: string): Date {
  const [year = 0, month = 1, day = 1] = value.slice(0, 10).split("-").map(Number);
  return new Date(year, month - 1, day);
}

/**
 * Finds the sender email of the cited message (or the newest external sender
 * in the thread) for tagging the created calendar event. Unlike
 * `proactiveBriefSender`, keeps senders of mailing lists and announcements.
 */
function sourceMessageSender(
  detail: ThreadDetail,
  sourceMessageId: string | undefined,
  ownAddresses: ReadonlySet<string>,
): string | undefined {
  const parseExternal = (raw: string | null | undefined): string | undefined => {
    if (!raw) return undefined;
    const email = parseAddress(raw).email.trim().toLocaleLowerCase();
    return email.includes("@") && !ownAddresses.has(email) ? email : undefined;
  };
  if (sourceMessageId) {
    const cited = detail.messages.find((message) => message.id === sourceMessageId);
    const sender = parseExternal(cited?.sender);
    if (sender) return sender;
  }
  for (let index = detail.messages.length - 1; index >= 0; index -= 1) {
    const sender = parseExternal(detail.messages[index]?.sender);
    if (sender) return sender;
  }
  return undefined;
}

type MeetingEditorState = { index: number; proposal: MeetingProposal };

type Options = Pick<ReturnType<typeof useThreadIntelligence>, "ownAddresses" | "removeActionProposal"> & {
  workspaces: Pick<ReturnType<typeof useWorkspaces>, "setRightWorkspace" | "refreshCalendarOptions" | "calendarConnected" | "openCalendarView">;
  correspondence: Pick<ReturnType<typeof useCorrespondence>, "activeDraft" | "liveDraft" | "insertIntoDraft" | "replyWithAvailability" | "replyWithText">;
  visibleDetail: ThreadDetail | null;
  availabilityPreferences: ReturnType<typeof useAppPreferences>["availabilityPreferences"];
  openSettingsAt: (section: SettingsSection) => void;
  setNotice: (notice: Notice | null) => void;
};

export function useMeetingActions({
  workspaces, correspondence, visibleDetail, availabilityPreferences, openSettingsAt, setNotice,
  ownAddresses, removeActionProposal,
}: Options) {
  const {
    setRightWorkspace, refreshCalendarOptions, calendarConnected, openCalendarView,
  } = workspaces;
  const [meetingEditor, setMeetingEditor] = useState<MeetingEditorState | null>(null);
  const draftAvailabilityReply = useCallback((candidates: AvailabilityCandidate[], sourceMessageId?: string) => {
    if (candidates.length === 0) return;
    const text = formatAvailabilityText(candidates, availabilityPreferences.timeZone);
    // The draft records the times it offers; they are held only once it is sent.
    const offered = candidates.map(({ start, end }) => ({ start, end }));
    // An open draft, new or a reply, takes the times at the caret.
    if (correspondence.activeDraft) correspondence.insertIntoDraft(text, offered);
    else correspondence.replyWithAvailability(text, sourceMessageId ?? visibleDetail?.messages.at(-1)?.id, offered);
    setRightWorkspace(null);
  }, [availabilityPreferences.timeZone, correspondence, setRightWorkspace, visibleDetail?.messages]);

  // Add to Calendar from a meeting suggestion or a chat answer: the event
  // dialog opens prefilled and nothing is created until the user submits.
  const [meetingEventDraft, setMeetingEventDraft] = useState<{
    /** For all-day or time-unspecified events, the first and last local days. */
    start: Date;
    end: Date;
    allDay?: boolean;
    timeUnspecified?: boolean;
    location?: string;
    title: string;
    invitees: string[];
    description: string;
    /** The suggestion this event comes from; it is removed once the event exists. */
    source: { from: ProposalSource; proposal: ActionProposal } | null;
    /** The email the suggestion was read from, tagged on the event. */
    sourceMessageId?: string;
    /** The external sender email of the source message, tagged privately on the event. */
    sourceSender?: string;
    /** The mail account the conversation is on; its calendar is the default. */
    accountId?: string;
    /** Added from an opened calendar file, which is dismissed once the event exists. */
    fromOpenedFile?: boolean;
    /** Runs once the event exists, with the saved event, such as drafting the reply that accepts its time; never on cancel. */
    afterCreated?: (event: ScheduleEvent) => void;
  } | null>(null);
  // .ics files macOS opened with ThreeStrands, shown one at a time.
  const [openedCalendarFiles, setOpenedCalendarFiles] = useState<{ id: number; file: OpenedCalendarFile }[]>([]);
  const nextOpenedCalendarFileId = useRef(0);
  useEffect(() => listenForOpenedCalendarFiles((files) => {
    const arrived = files.map((file) => ({ id: nextOpenedCalendarFileId.current++, file }));
    setOpenedCalendarFiles((current) => [...current, ...arrived]);
  }), []);
  const dismissOpenedCalendarFile = useCallback(() => setOpenedCalendarFiles((current) => current.slice(1)), []);
  // The invitation is added as the user's own event, without its guests, so
  // nobody on the original invitation is emailed again.
  const addOpenedInvitationToCalendar = useCallback((event: CalendarEventPreview) => {
    const range = calendarEventRange(event);
    if (!range) return;
    const organizerEmail = event.organizer ? parseAddress(event.organizer).email.trim().toLocaleLowerCase() : "";
    const sourceSender = organizerEmail.includes("@") && !ownAddresses.has(organizerEmail) ? organizerEmail : undefined;
    void refreshCalendarOptions().catch(logBackgroundFailure("Calendar listing"));
    setMeetingEventDraft({
      ...range,
      title: event.title,
      invitees: [],
      description: [
        event.location ? `Location: ${event.location}` : null,
        event.organizer ? `Organized by ${event.organizer}` : null,
        event.description ? calendarDescriptionText(event.description) : null,
      ].filter(Boolean).join("\n\n"),
      source: null,
      sourceSender,
      fromOpenedFile: true,
    });
  }, [ownAddresses, refreshCalendarOptions]);
  // An announced event is added for the user alone: its sender is never
  // invited by default, since creating the event would email them.
  const addMeetingToCalendar = useCallback((
    slot: CalendarAddition,
    meeting: { title: string; participants: string[]; excerpt: string | null; location?: string | null; announced?: boolean },
    source: { from: ProposalSource; proposal: ActionProposal } | null,
    afterCreated?: (event: ScheduleEvent) => void,
    /** The email the event comes from, when no suggestion names it. */
    fromMessageId?: string,
  ) => {
    if (!visibleDetail) return;
    const invitees = meeting.participants.filter((participant) => /^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(participant.trim())).map((participant) => participant.trim());
    const sender = meeting.announced ? null : proactiveBriefSender(visibleDetail, ownAddresses);
    const sourceMessageId = source?.proposal.evidence.sourceMessageId ?? fromMessageId;
    const sourceSender = sourceMessageSender(visibleDetail, sourceMessageId, ownAddresses);
    // The dialog lists writable calendars, which load lazily elsewhere.
    void refreshCalendarOptions().catch(logBackgroundFailure("Calendar listing"));
    setMeetingEventDraft({
      start: (slot.allDay || slot.timeUnspecified) ? localDay(slot.start) : new Date(slot.start),
      end: (slot.allDay || slot.timeUnspecified) ? localDay(slot.end) : new Date(slot.end),
      allDay: slot.allDay,
      timeUnspecified: slot.timeUnspecified,
      location: meeting.location ?? undefined,
      title: meeting.title,
      invitees: invitees.length > 0 ? invitees : sender ? [sender] : [],
      description: [`Scheduled from “${visibleDetail.thread.subject}”.`, meeting.excerpt ? `“${meeting.excerpt}”` : null].filter(Boolean).join("\n\n"),
      source,
      sourceMessageId,
      sourceSender,
      accountId: visibleDetail.thread.accountId,
      afterCreated,
    });
  }, [ownAddresses, refreshCalendarOptions, visibleDetail]);
  const meetingCreated = useCallback((event: ScheduleEvent) => {
    const source = meetingEventDraft?.source;
    if (source) removeActionProposal(source.from, source.proposal, event);
    setMeetingEventDraft(null);
    revalidateScheduleCache();
    // An event from a conversation books it, which released its held times.
    if (meetingEventDraft?.sourceMessageId) announceOfferedHoldsChanged();
    if (meetingEventDraft?.afterCreated) {
      // The reply comes next, so stay with the conversation instead of showing the calendar.
      setRightWorkspace(null);
      meetingEventDraft.afterCreated(event);
      void refreshCalendarOptions().catch(logBackgroundFailure("Calendar listing"));
    } else {
      openCalendarView(eventDate(event), event);
    }
    setNotice({ message: "Added to calendar" });
  }, [
    meetingEventDraft, refreshCalendarOptions, removeActionProposal,
    openCalendarView, setNotice, setRightWorkspace,
  ]);
  const confirmMeetingTime = useCallback((slot: ScheduleSlot) => {
    correspondence.replyWithText(formatConfirmationText(slot, availabilityPreferences.timeZone), visibleDetail?.messages.at(-1)?.id);
  }, [availabilityPreferences.timeZone, correspondence, visibleDetail]);
  // Taking one of the times an email offered: the event comes first, and the
  // reply confirming it is drafted only once the event is saved.
  const acceptOfferedTime = useCallback((
    slot: ScheduleSlot,
    meeting: MeetingProposal | null,
    source: { from: ProposalSource; proposal: ActionProposal } | null,
    sourceMessageId: string | undefined,
  ) => {
    if (!visibleDetail) return;
    addMeetingToCalendar(
      slot,
      meeting
        ? { title: meeting.title, participants: meeting.participants, excerpt: meeting.evidence.excerpt, location: meeting.location }
        : { title: visibleDetail.thread.subject, participants: [], excerpt: null },
      source,
      // Confirm the saved event, not the proposed slot: the user may have moved it in the dialog.
      (event) => correspondence.replyWithText(formatSavedConfirmationText(event, availabilityPreferences.timeZone), sourceMessageId ?? visibleDetail.messages.at(-1)?.id),
      // Tagged with the email that offered the time, so booking it releases this conversation's held times.
      sourceMessageId ?? visibleDetail.messages.at(-1)?.id,
    );
  }, [addMeetingToCalendar, availabilityPreferences.timeZone, correspondence, visibleDetail]);
  const meetingScheduling = {
    calendarConnected,
    preferences: availabilityPreferences,
    onReplyWithTimes: draftAvailabilityReply,
    onConfirmTime: confirmMeetingTime,
    onOpenCalendarSettings: () => openSettingsAt("calendarAccounts"),
    threadId: visibleDetail?.thread.id,
  };

  return {
    meetingEditor, setMeetingEditor, meetingEventDraft, setMeetingEventDraft, openedCalendarFiles,
    dismissOpenedCalendarFile, addOpenedInvitationToCalendar, addMeetingToCalendar,
    meetingCreated, meetingScheduling, draftAvailabilityReply, acceptOfferedTime,
  };
}
