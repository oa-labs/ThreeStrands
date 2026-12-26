import type { ComponentProps, ReactNode } from "react";
import { AddToNoteDialog } from "./AddToNoteDialog";
import { CreateCalendarEventDialog } from "./CreateCalendarEventDialog";
import { MeetingNoteDialog } from "./MeetingNoteDialog";
import { MeetingProposalDialog } from "./MeetingProposalDialog";
import { MuteSenderDialog } from "./MuteSenderDialog";
import { OpenedCalendarDialog } from "./OpenedCalendarDialog";
import { SenderSplitDialog } from "./SenderSplitDialog";
import { TaskEditorDialog } from "./TaskEditorDialog";
import { UnsubscribeConfirm } from "./UnsubscribeConfirm";
import type { AvailabilityPreferences, CalendarAccount, CalendarOption, ThreadTask } from "./domain";
import { formatDisplayName, parseAddress } from "./emailAddress";
import { threadTaskAttachments } from "./taskAttachments";
import type { useMeetingActions } from "./useMeetingActions";
import type { useTaskActions } from "./useTaskActions";
import type { useThreadIntelligence } from "./useThreadIntelligence";

type Props = {
  correspondence: ReactNode;
  calendar: { accounts: CalendarAccount[]; calendars: CalendarOption[] };
  calendarConnected: boolean;
  timeZone: AvailabilityPreferences["timeZone"];
  meetings: Pick<ReturnType<typeof useMeetingActions>,
    "meetingEventDraft" | "setMeetingEventDraft" | "meetingCreated" |
    "openedCalendarFiles" | "dismissOpenedCalendarFile" | "addOpenedInvitationToCalendar" |
    "meetingEditor" | "setMeetingEditor">;
  updateActionProposal: ReturnType<typeof useThreadIntelligence>["updateActionProposal"];
  tasks: Pick<ReturnType<typeof useTaskActions>,
    "taskEditor" | "taskEditorGoals" | "taskEditorAccountId" | "closeTaskEditor" | "submitTaskEditor">;
  addTaskNote: (task: ThreadTask) => Promise<void>;
  unsubscribe: ComponentProps<typeof UnsubscribeConfirm> | null;
  mute: ComponentProps<typeof MuteSenderDialog> | null;
  split: ComponentProps<typeof SenderSplitDialog> | null;
  meetingNote: ComponentProps<typeof MeetingNoteDialog> | null;
  addToNote: ComponentProps<typeof AddToNoteDialog> | null;
};

export function AppWorkspaceDialogs({
  correspondence, calendar, calendarConnected, timeZone, meetings, updateActionProposal,
  tasks, addTaskNote, unsubscribe, mute, split, meetingNote, addToNote,
}: Props) {
  const {
    meetingEventDraft, setMeetingEventDraft, meetingCreated, openedCalendarFiles,
    dismissOpenedCalendarFile, addOpenedInvitationToCalendar, meetingEditor, setMeetingEditor,
  } = meetings;
  const { taskEditor, taskEditorGoals, taskEditorAccountId, closeTaskEditor, submitTaskEditor } = tasks;
  const taskSourceMessage = taskEditor?.kind === "proposal"
    ? taskEditor.thread.messages.find((message) => message.id === taskEditor.proposal.evidence.sourceMessageId) ?? taskEditor.thread.messages.at(-1)
    : taskEditor?.kind === "new"
      ? taskEditor.thread.messages.at(-1)
      : undefined;
  const taskSourceParsed = taskSourceMessage?.sender ? parseAddress(taskSourceMessage.sender) : null;
  const taskSourceSender = taskSourceParsed ? formatDisplayName(taskSourceParsed.name || taskSourceParsed.email) || null : null;
  const taskMailSourceId = taskEditor?.kind === "proposal" ? taskEditor.proposal.evidence.sourceMessageId : taskEditor?.kind === "new" ? taskEditor.thread.messages.at(-1)?.id ?? null : null;
  return <>
    {correspondence}
    {meetingEventDraft ? (
      <CreateCalendarEventDialog
        start={meetingEventDraft.start}
        end={meetingEventDraft.end}
        accounts={calendar.accounts}
        calendars={calendar.calendars}
        initialTitle={meetingEventDraft.title}
        initialInvitees={meetingEventDraft.invitees}
        initialDescription={meetingEventDraft.description}
        initialLocation={meetingEventDraft.location}
        initialAllDay={meetingEventDraft.allDay}
        initialTimeUnspecified={meetingEventDraft.timeUnspecified}
        sourceMessageId={meetingEventDraft.sourceMessageId}
        sourceSender={meetingEventDraft.sourceSender}
        preferredAccountId={meetingEventDraft.accountId}
        onClose={() => setMeetingEventDraft(null)}
        onCreated={(event) => {
          if (meetingEventDraft.fromOpenedFile) dismissOpenedCalendarFile();
          meetingCreated(event);
        }}
      />
    ) : null}
    {openedCalendarFiles[0] && !meetingEventDraft ? (
      <OpenedCalendarDialog
        key={openedCalendarFiles[0].id}
        file={openedCalendarFiles[0].file}
        waiting={openedCalendarFiles.length - 1}
        calendarConnected={calendarConnected}
        onAddToCalendar={addOpenedInvitationToCalendar}
        onClose={dismissOpenedCalendarFile}
      />
    ) : null}
    {taskEditor ? (
      <TaskEditorDialog
        goals={taskEditorGoals?.accountId === taskEditorAccountId ? taskEditorGoals.goals : null}
        accountId={taskEditorAccountId ?? undefined}
        goalSuggested={taskEditor.kind === "proposal" && Boolean(taskEditor.proposal.goalId)}
        initial={taskEditor.kind === "proposal" ? taskEditor.proposal : taskEditor.kind === "edit" ? taskEditor.task : taskEditor.kind === "goal" ? {
          title: "",
          kind: "action",
          dueKind: "none",
          timeZone,
          goalId: taskEditor.goalId,
        } : {
          title: taskEditor.initial?.title ?? taskEditor.thread.thread.subject,
          notes: taskEditor.initial?.notes ?? null,
          kind: taskEditor.initial?.kind ?? "action",
          dueKind: "none",
          timeZone,
        }}
        mailAttachments={taskEditor.kind === "new" || (taskEditor.kind === "proposal" && taskEditor.intent !== "edit") ? threadTaskAttachments(taskEditor.thread, taskMailSourceId) : null}
        taskId={taskEditor.kind === "edit" ? taskEditor.task.id : null}
        sourceSubject={taskEditor.kind === "edit" ? taskEditor.task.subjectSnapshot : taskEditor.kind === "goal" ? null : taskEditor.thread.thread.subject}
        sourceSender={taskSourceSender}
        evidence={taskEditor.kind === "proposal" ? taskEditor.proposal.evidence.excerpt : taskEditor.kind === "edit" ? taskEditor.task.evidenceText : null}
        submitLabel={taskEditor.kind === "proposal" && taskEditor.intent === "edit" ? "Save Proposal" : taskEditor.kind === "edit" ? "Save Task" : "Add Task"}
        onClose={closeTaskEditor}
        onSubmit={submitTaskEditor}
        onAddNote={taskEditor.kind === "edit" && !taskEditor.task.noteSource ? (title) => { const task = taskEditor.task; closeTaskEditor(); void addTaskNote({ ...task, title }); } : undefined}
      />
    ) : null}
    {meetingEditor ? (
      <MeetingProposalDialog
        proposal={meetingEditor.proposal}
        onClose={() => setMeetingEditor(null)}
        onSave={(proposal) => {
          updateActionProposal(meetingEditor.index, proposal);
          setMeetingEditor(null);
        }}
      />
    ) : null}
    {unsubscribe ? <UnsubscribeConfirm {...unsubscribe} /> : null}
    {mute ? <MuteSenderDialog {...mute} /> : null}
    {split ? <SenderSplitDialog {...split} /> : null}
    {meetingNote ? <MeetingNoteDialog {...meetingNote} /> : null}
    {addToNote ? <AddToNoteDialog {...addToNote} /> : null}
  </>;
}
