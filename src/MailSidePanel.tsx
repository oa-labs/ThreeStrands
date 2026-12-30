import type { KeyboardEvent as ReactKeyboardEvent, ReactNode } from "react";
import { PanelRightClose } from "lucide-react";
import { HoverTooltip } from "./AppChrome";
import { AvailabilityProfileChoiceContext, type AvailabilityProfileChoice } from "./AvailabilityProfileChoice";
import { CalendarSidebar } from "./CalendarSidebar";
import { eventDate } from "./calendarTime";
import { chatAttachmentOptions } from "./chatAttachments";
import { ComposeContext, ReplyChecks } from "./ComposeContext";
import { ContactMeetings } from "./ContactMeetings";
import { ContextPanel } from "./ContextPanel";
import type { Account, ActionProposal, AvailabilityPreferences, CalendarAccount, CalendarOption, MeetingProposal, Message, ScheduleEvent, Thread, ThreadDetail, ThreadTask } from "./domain";
import { parseAddress } from "./emailAddress";
import { ErrorBoundary } from "./ErrorBoundary";
import { ICON_SIZE } from "./iconSizes";
import { InboxAssistantBanner } from "./InboxAssistantBanner";
import { InboxZeroSections } from "./InboxZeroSections";
import { InvitationDay } from "./InvitationDay";
import { NoteBacklinks } from "./NoteEntityContext";
import { AvailabilitySection, focusAvailabilitySection } from "./RecipientSections";
import { offersFindTimes, suggestedSearch } from "./scheduling";
import { ensureMeetingSession, readSchedulingSession, seedFromChat, startSchedulingSession, threadSessionKey } from "./schedulingSession";
import type { SenderActions } from "./SenderSections";
import { SidePanelControls, type SidePanel } from "./SidePanel";
import { conversationPeople, THREAD_ASSIST_ID, THREAD_SUGGESTIONS_ID, ThreadAssist } from "./ThreadAssist";
import { sharedChatAttachments, ThreadChat } from "./ThreadChat";
import { ThreadTasks } from "./ThreadTasks";
import type { useAiAvailability } from "./useAiAvailability";
import type { useAppPreferences } from "./useAppPreferences";
import type { useCorrespondence } from "./useCorrespondence";
import type { useInboxAgents } from "./useInboxAgents";
import type { useInboxAssistantActions } from "./useInboxAssistantActions";
import type { useInvitationEvent } from "./useInvitationEvent";
import type { useMeetingActions } from "./useMeetingActions";
import type { useReaderActions } from "./useReaderActions";
import type { useSchedulingSession } from "./schedulingSession";
import type { useTaskActions } from "./useTaskActions";
import type { useThreadIntelligence } from "./useThreadIntelligence";
import { MAIL_SIDE_PANEL_ID } from "./useWorkspaces";
import { useWorkspaceBackdrop } from "./TodayBackdrop";

type MailSidePanelProps = {
  calendar: { accounts: CalendarAccount[]; calendars: CalendarOption[] };
  meetings: Pick<ReturnType<typeof useMeetingActions>,
    "draftAvailabilityReply" | "acceptOfferedTime" | "addMeetingToCalendar" | "meetingScheduling">;
  ai: Pick<ReturnType<typeof useAiAvailability>,
    "aiProviderChosen" | "aiSummaryAvailable" | "aiSummaryFeatureEnabled" | "aiActionAvailable" |
    "aiActionFeatureEnabled" | "aiChatFeatureEnabled" | "aiChatAvailable" | "aiDraftAvailable">;
  mailPanel: SidePanel;
  scheduleShown: boolean;
  narrowLayout: boolean;
  sideDrawerShown: boolean;
  onHideSideDrawer(): void;
  calendarSidebarStart: { key: number; date: Date } | null;
  onCloseSchedule(): void;
  onToggleCalendar(accountId: string, calendarId: string, selected: boolean): void;
  onOpenCalendarSettingsFromSchedule(): void;
  composingApart: boolean;
  correspondence: ReturnType<typeof useCorrespondence>;
  accounts: Account[];
  onContextPanelKeyDown(event: ReactKeyboardEvent<HTMLElement>): void;
  calendarConnected: boolean;
  profileChoice(key: string, scope: AvailabilityProfileChoice["scope"], accountId: string | null | undefined): AvailabilityProfileChoice;
  chosenProfiles: Record<string, string>;
  availabilityFor: ReturnType<typeof useAppPreferences>["availabilityFor"];
  taskRevision: number;
  onOpenCalendarAt(date: Date): void;
  onOpenThreadFromDraft(threadId: string): void;
  onEditTask(task: ThreadTask): void;
  onDraftFollowUp(task: ThreadTask): void;
  onTasksChanged(): void;
  visibleDetail: ThreadDetail | null;
  detailLoading: boolean;
  onboarding: ReactNode;
  gettingStartedInlineInContext: boolean;
  inboxZero: boolean;
  onOpenToday(): void;
  contextPersonEmail: string | null;
  readingMessageId: string | null;
  composerBelongsToVisibleThread: boolean;
  replyRecipients: { email: string; name: string | null }[];
  senderActions: SenderActions;
  onOpenThread(threadId: string): void;
  onOpenContact(id: string): void;
  readerActions: ReturnType<typeof useReaderActions>;
  intelligence: ReturnType<typeof useThreadIntelligence>;
  threadSession: ReturnType<typeof useSchedulingSession>;
  threadAvailability: AvailabilityPreferences;
  invitationMessage: Message | null;
  invitation: ReturnType<typeof useInvitationEvent>;
  offeredMeeting: MeetingProposal | undefined;
  onReviewActionProposal(index: number, proposal: ActionProposal, intent: "edit" | "accept"): void;
  inboxAgents: ReturnType<typeof useInboxAgents>;
  assistantActions: ReturnType<typeof useInboxAssistantActions>;
  onOpenNote(noteId: string, markerId?: string, referenceHref?: string): void;
  onOpenCalendarView(day?: Date, event?: ScheduleEvent): void;
  saveChatAnswerAsNote(thread: Thread, answer: string, question: string | undefined): Promise<void>;
  onNewTask: ReturnType<typeof useTaskActions>["newTask"];
  timeZone: string;
  mailRefreshKey: string;
  selectedId: string | null;
  onOpenCalendarSettings(): void;
  onOpenAiSettings(): void;
};

export function MailSidePanel({
  calendar,
  meetings,
  ai,
  mailPanel,
  scheduleShown,
  narrowLayout,
  sideDrawerShown,
  onHideSideDrawer,
  calendarSidebarStart,
  onCloseSchedule,
  onToggleCalendar,
  onOpenCalendarSettingsFromSchedule,
  composingApart,
  correspondence,
  accounts,
  onContextPanelKeyDown,
  calendarConnected,
  profileChoice,
  chosenProfiles,
  availabilityFor,
  taskRevision,
  onOpenCalendarAt,
  onOpenThreadFromDraft,
  onEditTask,
  onDraftFollowUp,
  onTasksChanged,
  visibleDetail,
  detailLoading,
  onboarding,
  gettingStartedInlineInContext,
  inboxZero,
  onOpenToday,
  contextPersonEmail,
  readingMessageId,
  composerBelongsToVisibleThread,
  replyRecipients,
  senderActions,
  onOpenThread,
  onOpenContact,
  readerActions,
  intelligence,
  threadSession,
  threadAvailability,
  invitationMessage,
  invitation,
  offeredMeeting,
  onReviewActionProposal,
  inboxAgents,
  assistantActions,
  onOpenNote,
  onOpenCalendarView,
  saveChatAnswerAsNote,
  onNewTask,
  timeZone,
  mailRefreshKey,
  selectedId,
  onOpenCalendarSettings,
  onOpenAiSettings,
}: MailSidePanelProps) {
  const { accounts: calendarAccounts, calendars } = calendar;
  const { draftAvailabilityReply, acceptOfferedTime, addMeetingToCalendar, meetingScheduling } = meetings;
  const {
    aiProviderChosen, aiSummaryAvailable, aiSummaryFeatureEnabled, aiActionAvailable,
    aiActionFeatureEnabled, aiChatFeatureEnabled, aiChatAvailable, aiDraftAvailable,
  } = ai;
  const { showMessage, showMessageLink } = readerActions;
  const {
    offeredTimes, offeredTimesError, summaryPending, summaryError, runBrief, actionProposals,
    actionProposalSource, actionAnalysisLoading, actionAnalysisError, actionAnalysisRequested,
    actionHiddenCount, actionExtraCount, chatByThread, chatPendingThreads, chatFailures,
    chatFocusRequest, askThread, discardActionProposal, proactivePending,
  } = intelligence;
  const sky = useWorkspaceBackdrop("mail");
  return (
    <>
      {!narrowLayout ? <SidePanelControls panel={mailPanel} label={scheduleShown ? "Schedule" : "Context"} controlsId={MAIL_SIDE_PANEL_ID} stripBackdrop={sky.enabled ? { skyAttr: sky.skyAttr, backdrop: sky.backdrop } : undefined} /> : null}
      {sideDrawerShown ? (
        <HoverTooltip label={`Hide ${scheduleShown ? "schedule" : "context"}`} shortcut="Escape" placement="bottom">
          <button type="button" className="btn-icon side-drawer-close" aria-label={`Hide ${scheduleShown ? "Schedule" : "Context"}`} onClick={onHideSideDrawer}>
            <PanelRightClose size={ICON_SIZE.lg} />
          </button>
        </HoverTooltip>
      ) : null}
      {scheduleShown ? (
        <ErrorBoundary area="the calendar" variant="side">
        <CalendarSidebar
          key={calendarSidebarStart?.key ?? 0}
          initialDate={calendarSidebarStart?.date}
          onClose={onCloseSchedule}
          calendarScope={{ accounts: calendarAccounts, calendars, onToggle: onToggleCalendar }}
          onOpenSettings={onOpenCalendarSettingsFromSchedule}
        />
        </ErrorBoundary>
      ) : null}
      {!scheduleShown && composingApart && correspondence.liveDraft ? (
        <ErrorBoundary area="this draft's context" variant="side" resetKey={correspondence.liveDraft.id}>
        <AvailabilityProfileChoiceContext.Provider value={profileChoice(`draft:${correspondence.liveDraft.id}`, "message", correspondence.liveDraft.account)}>
        <ComposeContext
          key={correspondence.liveDraft.id}
          draft={correspondence.liveDraft}
          accounts={accounts}
          onKeyDown={onContextPanelKeyDown}
          calendarConnected={calendarConnected}
          findTimesAi={aiDraftAvailable}
          preferences={availabilityFor(correspondence.liveDraft.account, chosenProfiles[`draft:${correspondence.liveDraft.id}`])}
          taskRefreshKey={taskRevision}
          onAttach={correspondence.context.attachFiles}
          onReplaceRecipient={correspondence.replaceDraftRecipient}
          onSwitchAccount={correspondence.switchDraftAccount}
          onMoveToBcc={correspondence.moveDraftRecipientsToBcc}
          onInsertTimes={draftAvailabilityReply}
          onOpenCalendarSettings={onOpenCalendarSettings}
          onOpenEvent={(event) => onOpenCalendarAt(eventDate(event))}
          onOpenThread={onOpenThreadFromDraft}
          onShowMessage={onOpenThreadFromDraft}
          onEditTask={onEditTask}
          onDraftFollowUp={onDraftFollowUp}
          onTasksChanged={onTasksChanged}
        />
        </AvailabilityProfileChoiceContext.Provider>
        </ErrorBoundary>
      ) : null}
      {!scheduleShown && !composingApart ? (
        <ErrorBoundary area="the context panel" variant="side" resetKey={selectedId}>
        <ContextPanel
          hasProposedTimes={Boolean(offeredTimes?.times.length || offeredTimesError || threadSession)}
          detail={visibleDetail}
          loading={Boolean(selectedId && detailLoading)}
          onboarding={onboarding}
          idle={inboxZero ? (
            <InboxZeroSections onOpenToday={onOpenToday} />
          ) : null}
          accounts={accounts}
          selectedEmail={contextPersonEmail}
          readingMessageId={readingMessageId}
          reply={composerBelongsToVisibleThread && correspondence.liveDraft ? {
            recipients: replyRecipients,
            checks: (
              <ReplyChecks
                draft={correspondence.liveDraft}
                accounts={accounts}
                onAttach={correspondence.context.attachFiles}
                onReplaceRecipient={correspondence.replaceDraftRecipient}
                onSwitchAccount={correspondence.switchDraftAccount}
          onMoveToBcc={correspondence.moveDraftRecipientsToBcc}
              />
            ),
          } : null}
          onKeyDown={onContextPanelKeyDown}
          sender={senderActions}
          onOpenThread={onOpenThread}
          onOpenContact={onOpenContact}
          onShowMessage={showMessage}
          onShowLink={showMessageLink}
          availability={calendarConnected && visibleDetail && (!invitationMessage || threadSession) ? (
            // While reading, Find Times reads the conversation, and choosing times starts a reply.
            <AvailabilitySection
              // A new message offers Re-read rather than starting the conversation's search over.
              key={visibleDetail.thread.id}
              threadId={visibleDetail.thread.id}
              sessionKey={threadSessionKey(visibleDetail.thread.id)}
              compact
              offeredTimes={offeredTimes}
              offeredSender={(() => {
                const message = visibleDetail.messages.find((item) => item.id === offeredTimes?.sourceMessageId);
                if (!message) return null;
                const parsed = parseAddress(message.sender);
                return parsed.email ? { email: parsed.email.toLowerCase(), name: parsed.name && parsed.name !== parsed.email ? parsed.name : null } : null;
              })()}
              offeredTimesError={offeredTimesError}
              onRetryOfferedTimes={aiSummaryAvailable && aiActionAvailable ? () => runBrief({ force: true }) : undefined}
              ownEmails={accounts.map((account) => account.email)}
              preferences={threadAvailability}
              ai={aiDraftAvailable}
              draft={composerBelongsToVisibleThread && correspondence.liveDraft
                ? correspondence.liveDraft
                : { sourceId: visibleDetail.messages.at(-1)?.id ?? null, subject: visibleDetail.thread.subject, body: "" }}
              intoDraft={Boolean(composerBelongsToVisibleThread && correspondence.liveDraft)}
              offered={offersFindTimes({
                replying: Boolean(composerBelongsToVisibleThread && correspondence.liveDraft),
                suggestionsAvailable: aiActionAvailable,
                // A proactive brief on its way counts as reading, so Find Times doesn't show and then vanish.
                loading: actionAnalysisLoading || proactivePending,
              })}
              suggest={() => suggestedSearch(actionProposals, new Date(), threadAvailability.defaultDurationMinutes)}
              onInsertTimes={(candidates) => draftAvailabilityReply(candidates, offeredTimes?.sourceMessageId)}
              onAcceptTime={(slot) => acceptOfferedTime(
                slot,
                offeredMeeting ?? null,
                offeredMeeting && actionProposalSource ? { from: actionProposalSource, proposal: offeredMeeting } : null,
                offeredTimes?.sourceMessageId,
              )}
              onOpenCalendarSettings={onOpenCalendarSettings}
            />
          ) : null}
          actions={visibleDetail && inboxAgents.proposalsForThread(visibleDetail.thread.id).length > 0 ? (
            <InboxAssistantBanner
              proposals={inboxAgents.proposalsForThread(visibleDetail.thread.id)}
              busy={inboxAgents.busy}
              onArchive={(proposal) => { void assistantActions.archiveProposal(proposal); }}
              onSaveToNoteAndArchive={(proposal) => { void assistantActions.saveProposalToNoteAndArchive(proposal); }}
              onCreateTask={(proposal) => { void assistantActions.createTaskFromProposal(proposal); }}
              onReopenTask={(proposal, taskId) => { void assistantActions.reopenAssistantTask(proposal, taskId); }}
              onReviewDraft={(proposal, text) => { void assistantActions.reviewProposalDraft(proposal, text); }}
              onOpenEvidenceThread={onOpenThread}
              onOpenEvidenceTask={assistantActions.openAssistantTask}
              onDismiss={(p) => { void inboxAgents.resolveProposal(p.id, "dismissed"); }}
              senderHygiene={assistantActions.senderHygiene}
            />
          ) : null}
          assist={visibleDetail && (aiProviderChosen || !gettingStartedInlineInContext) ? (
            <ThreadAssist
              detail={visibleDetail}
              providerChosen={aiProviderChosen}
              summary={{ enabled: aiSummaryFeatureEnabled, available: aiSummaryAvailable, pending: summaryPending }}
              suggestions={{
                enabled: aiActionFeatureEnabled,
                available: aiActionAvailable,
                requested: actionAnalysisRequested,
                proposals: actionProposals,
                hiddenCount: actionHiddenCount,
                extraCount: actionExtraCount,
                onDiscard: discardActionProposal,
                onReview: onReviewActionProposal,
              }}
              scheduling={{
                ...meetingScheduling,
                // Availability holds the sender's times, so a meeting to be agreed points there instead of searching again.
                offeredTimesShown: Boolean(offeredTimes?.times.length && calendarConnected && !invitationMessage),
                onOpenCalendarEvent: (event) => onOpenCalendarView(eventDate(event), event),
                onAddToCalendar: (_index, proposal, slot) => addMeetingToCalendar(
                  slot,
                  {
                    title: proposal.title,
                    participants: proposal.participants,
                    excerpt: proposal.evidence.excerpt,
                    location: proposal.location,
                    announced: proposal.intent === "attend",
                  },
                  actionProposalSource ? { from: actionProposalSource, proposal } : null,
                ),
                onFindTimes: (proposal) => {
                  if (!visibleDetail) return;
                  ensureMeetingSession(
                    threadSessionKey(visibleDetail.thread.id),
                    proposal,
                    { title: proposal.title, location: proposal.location, sourceMessageId: proposal.evidence.sourceMessageId, people: conversationPeople(visibleDetail.messages, accounts.map((account) => account.email)) },
                    new Date(),
                    threadAvailability.defaultDurationMinutes,
                  );
                },
              }}
              loading={actionAnalysisLoading}
              upcoming={proactivePending}
              ownEmails={accounts.map((account) => account.email)}
              error={summaryError ?? actionAnalysisError}
              onRun={(force) => void runBrief({ force })}
              onShowSource={showMessage}
              onOpenSettings={onOpenAiSettings}
            />
          ) : null}
          chat={(person) => visibleDetail ? (
            <ThreadChat threadId={visibleDetail.thread.id}
              key={visibleDetail.thread.id}
              enabled={aiChatFeatureEnabled}
              available={aiChatAvailable}
              entries={chatByThread[visibleDetail.thread.id] ?? []}
              pending={chatPendingThreads.has(visibleDetail.thread.id)}
              error={chatFailures[visibleDetail.thread.id]?.message ?? null}
              focusRequest={chatFocusRequest}
              attachments={chatAttachmentOptions(visibleDetail.messages)}
              sharedAttachments={sharedChatAttachments(chatByThread[visibleDetail.thread.id] ?? [])}
              onAsk={(question, searchMailbox, attachments, searchCurrentAccountOnly) => void askThread(question, searchMailbox, person?.contactId ?? null, attachments, searchCurrentAccountOnly)}
              onRetry={() => {
                const failure = chatFailures[visibleDetail.thread.id];
                if (failure) void askThread(failure.question, failure.searchMailbox, person?.contactId ?? null, failure.attachments, failure.searchCurrentAccountOnly);
              }}
              onUseReply={(text) => correspondence.replyWithText(text, visibleDetail.messages.at(-1)?.id)}
              onOpenThread={onOpenThread}
              onOpenMessage={showMessage}
              onShowSuggestions={() => (document.getElementById(THREAD_SUGGESTIONS_ID) ?? document.getElementById(THREAD_ASSIST_ID))?.scrollIntoView?.({ block: "nearest" })}
              onOpenCalendarEvent={(event) => onOpenCalendarView(eventDate(event), event)}
              onOpenSettings={onOpenAiSettings}
              onSaveAsNote={(answer, question) => saveChatAnswerAsNote(visibleDetail.thread, answer, question)}
              renderAvailability={(availability, entryId) => {
                const handleShow = () => {
                  const key = threadSessionKey(visibleDetail.thread.id);
                  const current = readSchedulingSession(key);
                  const alreadyShown = current?.source.kind === "chat" && current.source.entryId === entryId;
                  if (!alreadyShown) {
                    startSchedulingSession(key, seedFromChat(availability, entryId, new Date(), threadAvailability.defaultDurationMinutes));
                  }
                  focusAvailabilitySection();
                };
                return (
                  <div className="thread-chat-availability-note">
                    <p className="context-status">Times for this question are shown in <strong>Availability</strong> above.</p>
                    <button type="button" className="btn-link context-link-button" onClick={handleShow}>Show in Availability</button>
                  </div>
                );
              }}
            />
          ) : null}
          related={(person, meetingPeople) => visibleDetail ? <>
            {calendarConnected && invitation ? (
              <InvitationDay
                key={`${visibleDetail.thread.id}:${invitation.day.getTime()}`}
                invitation={invitation.event}
                day={invitation.day}
                timeZone={timeZone}
                onShowDay={onOpenCalendarAt}
                onOpenEvent={(event) => onOpenCalendarView(eventDate(event), event)}
              />
            ) : null}
            <NoteBacklinks reference={{ version: 1, kind: "conversation", id: visibleDetail.thread.providerThreadId, account: visibleDetail.thread.accountId }} refreshKey={mailRefreshKey} onOpenNote={onOpenNote} />
            <ThreadTasks
              thread={visibleDetail.thread}
              contactId={person?.contactId ?? null}
              refreshKey={taskRevision}
              onAddTask={onNewTask}
              onEditTask={onEditTask}
              onDraftFollowUp={onDraftFollowUp}
              onTasksChanged={onTasksChanged}
            />
            {calendarConnected && meetingPeople.length > 0 ? (
              <ContactMeetings
                people={meetingPeople}
                timeZone={timeZone}
                onOpenEvent={(event) => onOpenCalendarView(eventDate(event), event)}
              />
            ) : null}
          </> : null}
        />
        </ErrorBoundary>
      ) : null}
    </>
  );
}
