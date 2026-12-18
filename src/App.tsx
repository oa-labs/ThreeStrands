import type { MessageFilterKind } from "./messageFilters";
import { outboxBelongsToThread } from "./queuedReplies";
import { addMeetingToDailyNote, addToNote, planningMeetingNote } from "./noteCapture";
import { AddToNoteDialog, type AddToNoteSubmission } from "./AddToNoteDialog";
import { conversationParticipants } from "./conversationParticipants";
import { snapshotMessageSelection } from "./messageSelection";
import type { MessageQuote } from "./selectedMessageQuote";
import { prepareNoteMutation } from "./noteMutations";
import { MeetingNoteDialog } from "./MeetingNoteDialog";
import { McpApprovalSheet } from "./McpApprovalSheet";
import { useMcpApprovals } from "./useMcpApprovals";
import { meetingDate, meetingEventReference, primaryMeetingNote } from "./meetingNoteEntry";
import { preparationKey } from "./meetingPrep";
import { MeetingPrepActions } from "./meetingPrepActions";
import type { MeetingCommitment } from "./domain";
import type { MeetingEntry } from "./noteMeetings";
import { dailyNoteName } from "./noteDates";
import type { ScheduleEvent, ThreadTask } from "./domain";
import { markdownEntityLink, parseNoteReference, noteReferenceHref } from "./noteEntities";
import { useInboxAgents } from "./useInboxAgents";
import { useInboxAssistantActions } from "./useInboxAssistantActions";
import type { Message, Thread } from "./domain";
import { useSignatures } from "./useSignatures";
import type { FilesWorkspaceSnapshot } from "./FilesWorkspace";
import type { CalendarWorkspaceSnapshot } from "./CalendarWeekView";
import {
  Bot,
  CalendarDays,
  Command as CommandIcon,
  ContactRound,
  Files,
  Inbox,
  LayoutDashboard,
  ListChecks,
  Moon,
  NotebookPen,
  Pencil,
  RefreshCw,
  Settings as SettingsIcon,
  SquareCheckBig,
  Sun,
  X,
} from "lucide-react";
import {
  lazy,
  Suspense,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
  type Dispatch,
  type KeyboardEvent as ReactKeyboardEvent,
  type SetStateAction,
} from "react";
import { AccountSwitcher } from "./AccountSwitcher";
import { RecordingIndicator } from "./RecordingIndicator";
import { RecordingDialogs } from "./RecordingDialogs";
import { RecordingContext } from "./recordingContext";
import { useMeetingRecording } from "./useMeetingRecording";
import { AccountScopeProvider } from "./AccountScope";
import { CommandPalette, HoverTooltip, ShortcutHelp } from "./AppChrome";
import { GettingStartedPanel, useGettingStarted } from "./GettingStarted";
import { FirstRunWelcome } from "./FirstRunWelcome";
import { SampleInbox } from "./SampleInbox";
import { inboxCheckedLabel } from "./inboxZero";
import { SearchStatusToast } from "./SearchStatusToast";
import type { GettingStartedStepId } from "./gettingStartedSteps";
import { eventDate, startOfLocalDay } from "./calendarTime";
import { commands, labelCommand, undoResult, type CommandResult, type MailboxKind, type RecordingCommands } from "./commands";
import { FILES_CHANGED } from "./FileStarButton";
import { draftRecipients } from "./composeChecks";
import { meetingAvailabilityProfileId } from "./settings";
import { AvailabilityProfileChoiceContext, type AvailabilityProfileChoice } from "./AvailabilityProfileChoice";
import { SnoozeDialog } from "./SnoozeDialog";
import { useConversationSnooze } from "./useConversationSnooze";
import { focusContextPanel, handleContextPanelKeyDown } from "./contextPanelFocus";
import { useEscapeDismiss } from "./useEscapeDismiss";
import { CreateCalendarEventDialog } from "./CreateCalendarEventDialog";
import { mailClient } from "./data/client";
import type { ActionProposal, MeetingProposal, SenderRule } from "./domain";
import { EnrollmentRequestNotice } from "./EnrollmentRequestNotice";
import { AvailableAccountsNotice } from "./AvailableAccountsNotice";
import { errorMessage, logBackgroundFailure } from "./errors";
import { ICON_SIZE } from "./iconSizes";
import { ImageLightbox } from "./ImageLightbox";
import { LabelManager } from "./LabelManager";
import { conversationLabelGroups, labelCapabilities } from "./labels";
import { MeetingProposalDialog } from "./MeetingProposalDialog";
import { OpenedCalendarDialog } from "./OpenedCalendarDialog";
import { useInboxWidth } from "./PanelResizeHandle";
import { messagesWithQueuedReplies, queuedMessage } from "./queuedReplies";
import { threadSessionKey, useSchedulingSession } from "./schedulingSession";
import { recordRecentSearch } from "./recentSearches";
import { MailSidePanel } from "./MailSidePanel";
import { MailWorkspace } from "./MailWorkspace";
import type { SavedSearch } from "./savedSearches";
import { isSavedSearchView, mailViewMatchesAccount } from "./mailViews";
import { useSavedSearchCounts } from "./useSavedSearchCounts";
import { readSelectedAccountId, readSelectedMailboxForAccount } from "./settings";
import type { SettingsSection } from "./settingsPanelTypes";
import { readSettingsSection, saveSettingsSection } from "./settingsNavigation";
import { TaskEditorDialog } from "./TaskEditorDialog";
import { TaskSidebar, type TaskWorkspaceSnapshot } from "./TaskSidebar";
import { THREAD_ASSIST_ID, THREAD_SUGGESTIONS_ID } from "./ThreadAssist";
import { latestInvitationMessage } from "./calendarInvitations";
import { useInvitationEvent } from "./useInvitationEvent";
import { chatAnswerNoteTitle } from "./chatAnswerNote";
import { threadTextIndex } from "./threadTextIndex";
import { bulkMessage, latestInbound, type TrustLink } from "./senderSignals";
import { UnsubscribeConfirm } from "./UnsubscribeConfirm";
import { SenderSplitDialog } from "./SenderSplitDialog";
import { MuteSenderDialog } from "./MuteSenderDialog";
import { useSenderRules } from "./useSenderRules";
import { describeSenderRule } from "./MutedSendersSettings";
import type { SenderActions, SenderTarget } from "./SenderSections";
import { UpdateNotice, announceAppUpdate } from "./UpdateNotice";
import { useAppMenu } from "./useAppMenu";
import { checkForAppUpdate } from "./appUpdate";
import { useAccounts } from "./useAccounts";
import { useCalendarAccounts } from "./useCalendarAccounts";
import { taskOwnerAccounts } from "./taskAccounts";
import { useGoogleOAuthClients } from "./useGoogleOAuthClients";
import { useAiAvailability } from "./useAiAvailability";
import { useAppCommandContext } from "./useAppCommandContext";
import { useAppPreferences } from "./useAppPreferences";
import { useCommandExecution, useCommandUndo } from "./useCommandExecution";
import { threadDrafts } from "./ThreadDrafts";
import { useCorrespondence } from "./useCorrespondence";
import { useDraftSelection } from "./DraftsList";
import { useCheckedSelection } from "./useCheckedSelection";
import { checkableOutboxKeys, outboxBatchAbility } from "./outboxView";
import { useOutboxSelection } from "./useOutboxSelection";
import { useLabelCatalog } from "./useLabelCatalog";
import { loadSearchContacts } from "./searchContacts";
import { useMailboxThreads } from "./useMailboxThreads";
import { useMailNavigation } from "./useMailNavigation";
import { useMailRefresh, useAccountInboxCounts } from "./useMailRefresh";
import { useMailStateActions } from "./useMailStateActions";
import { useMeetingActions } from "./useMeetingActions";
import { useNativeMailLinks } from "./useNativeMailLinks";
import type { OutboxItem } from "./correspondence";
import { useNotice, type Notice } from "./useNotice";
import { useSendTaskSuggestion } from "./useSendTaskSuggestion";
import { useReaderActions } from "./useReaderActions";
import { useReaderState } from "./useReaderState";
import { useReaderMessageBodies } from "./useReaderMessageBodies";
import { useSettingsIntegration } from "./useSettingsIntegration";
import { useSnippets } from "./useSnippets";
import { useSplitInboxes } from "./useSplitInboxes";
import { useTaskActions } from "./useTaskActions";
import { useTaskIndicators } from "./useTaskIndicators";
import { useThreadDetail } from "./useThreadDetail";
import { useSentReplyRefresh } from "./useSentReplyRefresh";
import { useThreadIntelligence } from "./useThreadIntelligence";
import { useThreadMutations } from "./useThreadMutations";
import { useThreadSelection } from "./useThreadSelection";
import { useTriageSession } from "./useTriageSession";
import { useWorkspaces } from "./useWorkspaces";
import { ErrorBoundary } from "./ErrorBoundary";
import { formatShortcut } from "./shortcutLabels";
export { AccountSwitcher } from "./AccountSwitcher";
export { messagesWithQueuedReplies } from "./queuedReplies";
export { NOTICE_TIMEOUT_MS } from "./useNotice";
export { formatMailTimestamp } from "./threadPresentation";

// Rarely opened workspaces load on demand so they stay off the startup bundle.
const Settings = lazy(() => import("./SettingsPanel").then((m) => ({ default: m.Settings })));
const CalendarWeekView = lazy(() => import("./CalendarWeekView").then((m) => ({ default: m.CalendarWeekView })));
const TodayWorkspace = lazy(() => import("./TodayWorkspace").then((m) => ({ default: m.TodayWorkspace })));
const AgentsWorkspace = lazy(() => import("./AgentsWorkspace").then(m => ({ default: m.AgentsWorkspace })));
const FilesWorkspace = lazy(() => import("./FilesWorkspace").then((m) => ({ default: m.FilesWorkspace })));
const NotesWorkspace = lazy(() => import("./NotesWorkspace").then((m) => ({ default: m.NotesWorkspace })));
const ContactsWorkspace = lazy(() => import("./ContactsWorkspace").then((m) => ({ default: m.ContactsWorkspace })));
const MeetingPreparation = lazy(() => import("./MeetingPreparation").then((m) => ({ default: m.MeetingPreparation })));

export function App() {
  const inboxSize = useInboxWidth();
  const preferences = useAppPreferences();
  const {
    effectiveTheme: effectiveThemeValue,
    toggleTheme,
    fontScale,
    fontFamily,
    adjustFontScale,
    emailZoom,
    emailMinimumFontSize,
    emailTextColors,
    markReadOnArchive,
    markReadOnOpen,
    markReadOnTrash,
    markReadOnSnooze,
    afterTriage,
    autoReadDelaySeconds,
    loadRemoteImages,
    availabilityPreferences,
    availabilityProfiles,
    availabilityProfileFor,
    availabilityFor,
  } = preferences;
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [settingsSection, setSettingsSection] = useState<SettingsSection>(readSettingsSection);
  useEffect(() => saveSettingsSection(settingsSection), [settingsSection]);
  const openSettingsAt = useCallback((section?: SettingsSection) => {
    if (section) setSettingsSection(section);
    setSettingsOpen(true);
  }, []);

  const mailAccounts = useAccounts(settingsOpen);
  const {
    accounts,
    accountsLoaded,
    syncStatus,
    setSyncStatus,
    activeAccountId,
    setActiveAccountId,
    mailboxUnreadCounts,
    mailboxCountsLoaded,
    refreshMailboxUnreadCounts,
    adjustMailboxUnreadCounts,
    reorderAccounts,
    newlyAvailableAccounts,
    acknowledgeAvailableAccounts,
  } = mailAccounts;
  // Calendar accounts live here, before useWorkspaces, so the first-run gate
  // below can wait for both account lists. Removing the last calendar brings
  // the context column back; that callback is registered once the workspace
  // hook below exists.
  const lastCalendarRemovedRef = useRef<() => void>(() => undefined);
  const handleLastCalendarRemoved = useCallback(() => lastCalendarRemovedRef.current(), []);
  const calendar = useCalendarAccounts({ onLastAccountRemoved: handleLastCalendarRemoved });
  const calendarOnly = accountsLoaded && accounts.length === 0
    && calendar.accountsLoaded && calendar.accounts.length > 0;
  // Mail and calendar accounts alike can own tasks and goals, so a
  // calendar-only user can still add them.
  const taskOwnerIds = taskOwnerAccounts(accounts, calendar.accounts);
  const [exploringSample, setExploringSample] = useState(false);
  useEffect(() => {
    if (accounts.length > 0 || calendar.accounts.length > 0) setExploringSample(false);
  }, [accounts.length, calendar.accounts.length]);
  const showWelcomeCanvas = accountsLoaded && calendar.accountsLoaded
    && accounts.length === 0 && calendar.accounts.length === 0 && !exploringSample;
  const showSampleInbox = accountsLoaded && calendar.accountsLoaded
    && accounts.length === 0 && calendar.accounts.length === 0 && exploringSample;
  const googleOAuthClients = useGoogleOAuthClients(settingsOpen || showWelcomeCanvas);
  const refreshGoogleOAuthClients = googleOAuthClients.refresh;
  const viewingAccountSettings = settingsOpen && settingsSection === "accounts";
  // Seeing the account list counts as seeing the accounts offered there.
  useEffect(() => {
    if (viewingAccountSettings && newlyAvailableAccounts.length > 0) acknowledgeAvailableAccounts();
  }, [viewingAccountSettings, newlyAvailableAccounts, acknowledgeAvailableAccounts]);
  const { accountInboxCounts, checkingMail, refreshUnreadCounts, adjustUnreadCounts } = useAccountInboxCounts(syncStatus, setSyncStatus);
  const [activeSplitInboxId, setActiveSplitInboxId] = useState<string | null>(null);
  const [mailbox, setMailbox] = useState<MailboxKind>(() => readSelectedMailboxForAccount(readSelectedAccountId()) ?? "inbox");
  const splitInboxCatalog = useSplitInboxes();
  const soleAccountId = accounts.length === 1 ? accounts[0]!.email : null;
  const savedSearchViews = useMemo(
    () => splitInboxCatalog.views.filter(isSavedSearchView)
      .filter((view) => mailViewMatchesAccount(view, activeAccountId, soleAccountId)),
    [splitInboxCatalog.views, activeAccountId, soleAccountId],
  );
  const activeSavedSearch = mailbox === "split"
    ? savedSearchViews.find((view) => view.id === activeSplitInboxId)?.savedSearch ?? null
    : null;
  const { savedSearchCounts, refreshSavedSearchCounts } = useSavedSearchCounts(savedSearchViews);
  const refreshMailboxCounts = useCallback(() => {
    refreshMailboxUnreadCounts();
    refreshSavedSearchCounts();
  }, [refreshMailboxUnreadCounts, refreshSavedSearchCounts]);
  useEffect(refreshMailboxUnreadCounts, [refreshMailboxUnreadCounts, splitInboxCatalog.splitInboxes]);
  const [activeMessageFilters, setActiveMessageFilters] = useState<Set<MessageFilterKind>>(() => new Set());
  const preserveMailSelection = useRef(false);
  const mailboxThreads = useMailboxThreads({
    preserveSelectionRef: preserveMailSelection, activeMessageFilters,
    savedSearch: activeSavedSearch,
    activeAccountId, mailbox, activeSplitInboxId, setSelectedId, refreshUnreadCounts,
    refreshMailboxUnreadCounts: refreshMailboxCounts,
  });
  const {
    threads, setThreads, query, setQuery, queryRef, searchOpen, setSearchOpen, includeArchived,
    setInboxOnly, remoteSearchState, searchStatus, setSearchStatus, loading,
    mailboxError,
    loadThreads, loadThreadsRef, topUpThreads, contextOpenedThreadRef,
  } = mailboxThreads;
  const selection = useThreadSelection({ threads, selectedId, setSelectedId, query, includeArchived, contextOpenedThreadRef, activeMessageFilters, setActiveMessageFilters });
  const {
    checkedIds, setCheckedIds, selectedThreadRowRef,
    visibleThreads, selected, selectThread,
  } = selection;
  const [notice, setNotice] = useNotice();
  const openRecordingSettings = useCallback(() => openSettingsAt("meetingRecording"), [openSettingsAt]);
  const openTrayMeetingRef = useRef<(event?: ScheduleEvent) => void>(() => {});
  const recording = useMeetingRecording({
    onNotice: setNotice,
    onOpenSettings: openRecordingSettings,
    onOpenMeeting: (event) => openTrayMeetingRef.current(event),
  });
  const recordingCommands = useMemo<RecordingCommands | undefined>(() => recording.supported ? {
    enabled: recording.enabled,
    state: recording.status.state,
    start: () => void recording.startAdHoc(),
    stop: () => void recording.stop(),
    pause: () => void recording.pause(),
    resume: () => void recording.resume(),
    reviewLast: () => void recording.openLatestReview(),
  } : undefined, [recording]);
  const threadDetail = useThreadDetail(selectedId, threads, setNotice);
  const { detail, setDetail, visibleDetail: readerHeaders, detailLoading } = threadDetail;
  const { applyThreadSummary } = useMailStateActions({ mailboxThreads, threadDetail });
  const snippetLibrary = useSnippets();
  const signatureLibrary = useSignatures();
  const suggestAfterSend = useRef<(item: OutboxItem) => void>(() => {});
  const correspondence = useCorrespondence(
    accounts, readerHeaders?.messages.at(-1)?.id, readerHeaders?.thread.accountId,
    snippetLibrary.snippets, snippetLibrary.create, snippetLibrary.update, snippetLibrary.remove,
    selectedId,
    { theme: effectiveThemeValue, fontScale: fontScale / 100, fontFamily, emailZoom, emailMinimumFontSize, emailTextColors, loadImages: loadRemoteImages },
    signatureLibrary,
    activeAccountId,
    (item) => suggestAfterSend.current(item),
  );
  preserveMailSelection.current = Boolean(correspondence.activeDraft);
  const draftSelection = useDraftSelection(correspondence.drafts, correspondence.activeDraft?.id ?? null);
  const composerBelongsToVisibleThread = Boolean(
    correspondence.activeDraft
    && correspondence.activeDraft.mode !== "new"
    && (readerHeaders?.messages.some((message) => message.id === correspondence.activeDraft?.sourceId)
      // A reply written in another app knows its conversation, not its message.
      || (readerHeaders && !correspondence.activeDraft.sourceId && threadDrafts([correspondence.activeDraft], readerHeaders.thread).length > 0)),
  );
  // A new message, a forward, or a draft opened from the list: the reader
  // shows only the composer, so the context panel follows the draft instead.
  const composingApart = Boolean(correspondence.activeDraft && !composerBelongsToVisibleThread);
  // Who a reply in the open conversation goes to; the context panel follows them.
  const replyRecipients = useMemo(
    () => composerBelongsToVisibleThread && correspondence.liveDraft
      ? draftRecipients(correspondence.liveDraft, accounts.map((account) => account.email))
      : [],
    [accounts, composerBelongsToVisibleThread, correspondence.liveDraft],
  );
  const [bodyDemand, setBodyDemand] = useState<{ threadId: string; ids: string[] } | null>(null);
  const { detail: visibleDetail, outcomes: readerBodyOutcomes, retry: retryReaderBody } =
    useReaderMessageBodies(readerHeaders, bodyDemand?.threadId === readerHeaders?.thread.id ? bodyDemand?.ids ?? [] : []);
  const displayedMessages = useMemo(
    () => visibleDetail ? messagesWithQueuedReplies(visibleDetail, correspondence.outboxDetails) : [],
    [visibleDetail, correspondence.outboxDetails],
  );
  useSentReplyRefresh(visibleDetail, displayedMessages, correspondence.outbox, setDetail);
  const displayedThreadText = useMemo(() => threadTextIndex(displayedMessages), [displayedMessages]);
  const outboxSelection = useOutboxSelection(correspondence.outbox, correspondence.summaries);
  const checkableOutbox = useMemo(() => checkableOutboxKeys(outboxSelection.entries), [outboxSelection.entries]);
  const outboxChecks = useCheckedSelection(checkableOutbox, outboxSelection.selectedEntry?.key ?? null);
  const checkedOutboxEntries = outboxSelection.entries.filter((entry) => outboxChecks.checkedIds.has(entry.key));
  const returnableSends = checkedOutboxEntries.filter((entry) => outboxBatchAbility(entry).returnable).flatMap((entry) => entry.kind === "local" ? [entry.item.id] : []);
  const discardableSends = checkedOutboxEntries.filter((entry) => outboxBatchAbility(entry).discardable).flatMap((entry) => entry.kind === "local" ? [entry.item.id] : []);
  const selectedOutboxSummary = mailbox === "outbox" && !correspondence.activeDraft && outboxSelection.selectedEntry?.kind === "local" ? outboxSelection.selectedEntry.item : undefined;
  const selectedOutboxItem = correspondence.outboxDetails.find((item) => item.id === selectedOutboxSummary?.id);
  const selectedOutboxMessage = useMemo(
    () => selectedOutboxItem ? queuedMessage(selectedOutboxItem, `outbox-${selectedOutboxItem.id}`) : null,
    [selectedOutboxItem],
  );
  const reader = useReaderState({
    selectedThreadId: selectedId,
    detail: readerHeaders,
    displayedMessages,
    composerOpen: composerBelongsToVisibleThread,
  });
  const {
    messageExpansionOverrides,
    messageStackRef,
    activeMessageId,
    readingMessageId,
    readingMessageIdRef,
    latestDisplayedMessageId,
  } = reader;
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [shortcutHelpOpen, setShortcutHelpOpen] = useState(false);
  const [gettingStartedCollapsed, setGettingStartedCollapsed] = useState(false);
  const [gettingStartedForcedOpen, setGettingStartedForcedOpen] = useState(false);
  const [unsubscribeMessageId, setUnsubscribeMessageId] = useState<string | null>(null);
  const [splitTarget, setSplitTarget] = useState<SenderTarget | null>(null);
  const [muteTarget, setMuteTarget] = useState<{ target: SenderTarget; inboxThreadIds: string[]; proposalId?: string } | null>(null);
  // The Sender Hygiene suggestion a dialog was opened from; it is accepted when that dialog succeeds.
  const [splitProposalId, setSplitProposalId] = useState<string | null>(null);
  const [unsubscribeProposalId, setUnsubscribeProposalId] = useState<string | null>(null);
  const fileSessions = useRef(new Map<string, FilesWorkspaceSnapshot>());
  const calendarSession = useRef<CalendarWorkspaceSnapshot | null>(null);
  const taskSessions = useRef(new Map<string, TaskWorkspaceSnapshot>());
  // The open conversation's invitation: t opens the schedule on its day, and the context shows that day.
  const invitation = useInvitationEvent(visibleDetail ? latestInvitationMessage(visibleDetail) : null);
  const workspaces = useWorkspaces({ calendar, settingsOpen, settingsSection, visibleDetail, readingMessageId, readingMessageIdRef, openSettingsAt, setNotice, scheduleDay: invitation?.day ?? null });
  const {
    rightWorkspace, setRightWorkspace, calendarWeekAnchor, setCalendarWeekAnchor,
    calendarEventToOpen, openCalendarAt, contactAddressBookTarget, contactsView, setContactsView,
    keepInTouchDueCount, refreshKeepInTouchCount, refreshCalendarOptions,
    calendarConnected, calendarSidebarStart, openContactsView, contactCardActions,
    scheduleShown, setSideColumn, showContextColumn, showMailContext, narrowLayout, sideDrawerOpen, setSideDrawerOpen, mailPanel,
    contextPersonEmail, openCalendarView, openTodayView, notesRequest, consumeNotesRequest, openNote,
  } = workspaces;
  lastCalendarRemovedRef.current = showContextColumn;
  // A calendar-only user lands in Today: when the welcome screen gives way to
  // the shell, and at launch when the restored view is Mail. A restored
  // non-Mail workspace at launch stays as it is.
  const previousCalendarOnlyRef = useRef(false);
  const previousShowWelcomeRef = useRef(false);
  useEffect(() => {
    const becameCalendarOnly = calendarOnly && !previousCalendarOnlyRef.current;
    if (becameCalendarOnly && (previousShowWelcomeRef.current || rightWorkspace === null)) {
      openTodayView();
    }
    previousCalendarOnlyRef.current = calendarOnly;
    previousShowWelcomeRef.current = showWelcomeCanvas;
  }, [calendarOnly, openTodayView, rightWorkspace, showWelcomeCanvas]);
  useEffect(() => {
    if (!visibleDetail || !reader.presentationReady || composingApart || rightWorkspace !== null) {
      setBodyDemand(null);
      return;
    }
    const expanded = displayedMessages.filter((message) => message.bodyPending
      && (messageExpansionOverrides.get(message.id) ?? (message.id === latestDisplayedMessageId || message.unread)));
    // Read the active expanded message first. Sender checks also need the
    // latest inbound body, even when the reader is focused on a sent reply.
    const active = expanded.find((message) => message.id === activeMessageId);
    const inbound = scheduleShown ? null : latestInbound(visibleDetail, new Set(accounts.map(({ email }) => email.toLocaleLowerCase())));
    const ids = [...new Set([
      ...(active ? [active.id] : []),
      ...expanded.reverse().map(({ id }) => id),
      ...(inbound?.bodyPending ? [inbound.id] : []),
    ])];
    setBodyDemand({ threadId: visibleDetail.thread.id, ids });
  }, [
    accounts, activeMessageId, composingApart, displayedMessages, latestDisplayedMessageId,
    messageExpansionOverrides, reader.presentationReady, rightWorkspace, scheduleShown, visibleDetail,
  ]);
  openTrayMeetingRef.current = (event?: ScheduleEvent) => {
    if (event) openCalendarView(new Date(event.start), event);
    else openTodayView();
  };
  const inboxAgents = useInboxAgents(activeAccountId, settingsOpen);
  const mcpApprovals = useMcpApprovals();
  const { resolveProposal: resolveInboxProposal } = inboxAgents;
  const { openTaskThreadIds, taskRevision, setTaskRevision, refreshTaskIndicators } = useTaskIndicators(activeAccountId);
  const senderRuleCatalog = useSenderRules();
  // A linked send finishes its task natively once the message leaves.
  const linkedSendRevision = correspondence.linkedSendRevision;
  useEffect(() => {
    if (linkedSendRevision === 0) return;
    setTaskRevision((current) => current + 1);
    void refreshTaskIndicators();
  }, [linkedSendRevision, refreshTaskIndicators, setTaskRevision]);
  // After a send with no task link, offers to mark the one matching task done.
  const refreshOutbox = correspondence.refresh;
  suggestAfterSend.current = useSendTaskSuggestion(notice, setNotice, (result) => {
    // A queued message's link is read back so the send is watched, and a sent
    // one's task is already finished.
    void refreshOutbox().catch(logBackgroundFailure("Outbox refresh after linking a task"));
    if (result !== "sent") return;
    setTaskRevision((current) => current + 1);
    void refreshTaskIndicators();
  });
  const { refresh: refreshSplitInboxes } = splitInboxCatalog;
  const isThreadMailbox = mailbox === "snoozed" || mailbox === "inbox" || mailbox === "allMail" || mailbox === "sent" || mailbox === "trash" || mailbox === "split";
  const isTabbedMailbox = mailbox === "inbox" || mailbox === "split";
  const navigation = useMailNavigation({
    starredCount: mailboxUnreadCounts.starred ?? 0, showStarredInbox: preferences.showStarredInbox,
    soleAccountId,
    mailboxThreads, threadDetail, reader, workspaces, correspondence, splitInboxCatalog, mailbox,
    setMailbox, activeSplitInboxId, setActiveSplitInboxId, activeAccountId, setActiveAccountId,
    selectedId, setSelectedId, selectedThreadRowRef, setNotice,
  });
  const { accountSplitInboxes, mailboxTitle, returnStep, openTaskThread, jumpToThread } = navigation;
  const { goToInboxTab } = navigation;
  const restoreSavedSearch = useCallback((search: SavedSearch) => {
    setQuery(search.query);
    setInboxOnly(search.inboxOnly);
    setActiveMessageFilters(new Set(search.messageFilters));
    setSearchOpen(true);
  }, [setQuery, setInboxOnly, setActiveMessageFilters, setSearchOpen]);
  const previousSavedView = useRef<string | null>(null);
  useEffect(() => {
    const definition = activeSavedSearch ? JSON.stringify([activeSavedSearch.id, activeSavedSearch.accountId, activeSavedSearch.query, activeSavedSearch.inboxOnly, activeSavedSearch.messageFilters]) : null;
    if (definition === previousSavedView.current) return;
    const previous = previousSavedView.current;
    previousSavedView.current = definition;
    if (activeSavedSearch) {
      restoreSavedSearch(activeSavedSearch);
    } else if (previous) {
      setQuery("");
      setInboxOnly(false);
      setActiveMessageFilters(new Set());
    }
  }, [activeSavedSearch, restoreSavedSearch, setQuery, setInboxOnly, setActiveMessageFilters]);
  // Only a loaded, unfiltered, unsearched Main inbox with no threads is inbox zero;
  // a failed load or an empty split is not.
  const inboxZero = mailbox === "inbox" && !loading && !mailboxError && threads.length === 0 && !query.trim() && activeMessageFilters.size === 0 && accounts.length > 0;
  const inboxChecked = inboxZero
    ? inboxCheckedLabel(syncStatus, activeAccountId ? accounts.filter((account) => account.email === activeAccountId) : accounts)
    : null;
  const { refreshMail, refreshMailbox, recoveryStatus, syncDiagnostics } = useMailRefresh({ activeAccountId, query, loadThreadsRef, setSyncStatus, refreshTaskIndicators, calendarOnly });
  const [createCalendarEventRequested, setCreateCalendarEventRequested] = useState(false);
  const [snoozeTargets, setSnoozeTargets] = useState<Thread[] | null>(null);
  const [labelTargetIds, setLabelTargetIds] = useState<string[] | null>(null);
  const [folderAccountId, setFolderAccountId] = useState<string | null>(null);
  // Label ids belong to an account. Bulk actions target one account, so the
  // first target thread determines which catalog the label manager shows.
  const labelTargetAccountId = folderAccountId ?? (labelTargetIds?.length
    ? threads.find((thread) => thread.id === labelTargetIds[0])?.accountId ?? activeAccountId ?? undefined
    : undefined);
  const [lightboxImageSrc, setLightboxImageSrc] = useState<string | null>(null);
  const {
    aiProviderChosen, aiSummaryAvailable, aiSummaryFeatureEnabled, aiProactive, aiActionFeatureEnabled,
    aiActionAvailable, aiChatFeatureEnabled, aiChatAvailable, aiDraftFeatureEnabled, aiDraftAvailable, refreshAiAvailability,
  } = useAiAvailability(settingsOpen);
  const {
    mailAccountSettings, applyImportedSettings,
  } = useSettingsIntegration({ mailAccounts, preferences, mailboxThreads, refreshSplitInboxes, refreshAiAvailability, setSettingsSection });
  useEffect(() => {
    if (!settingsOpen && !showWelcomeCanvas) return;
    void refreshGoogleOAuthClients().catch(logBackgroundFailure("Google OAuth client listing"));
  }, [settingsOpen, showWelcomeCanvas, accounts, calendar.accounts, refreshGoogleOAuthClients]);
  const {
    labelsByAccount, createLabel, deleteLabel, renameLabel,
  } = useLabelCatalog(accounts, detail?.thread.accountId, labelTargetAccountId, () => loadThreads(query), activeAccountId);
  const undo = useCommandUndo(setNotice);
  const gettingStarted = useGettingStarted({
    mailConnected: accounts.length > 0,
    calendarConnected,
    aiReady: aiSummaryAvailable || aiChatAvailable || aiDraftAvailable || aiActionAvailable,
    calendarOnly,
  });
  const completeGettingStartedStep = gettingStarted.complete;
  useEffect(() => { if (paletteOpen) completeGettingStartedStep("commandPalette"); }, [paletteOpen, completeGettingStartedStep]);
  useEffect(() => { if (shortcutHelpOpen) completeGettingStartedStep("shortcuts"); }, [shortcutHelpOpen, completeGettingStartedStep]);
  useEffect(() => { if (undo.canUndoArchive) completeGettingStartedStep("archive"); }, [undo.canUndoArchive, completeGettingStartedStep]);
  const { rememberUndo } = undo;
  const refreshAfterSnooze = useCallback(async () => {
    setCheckedIds(new Set());
    await loadThreadsRef.current(queryRef.current);
  }, [loadThreadsRef, queryRef, setCheckedIds]);
  const conversationSnooze = useConversationSnooze(refreshAfterSnooze, markReadOnSnooze);
  const openSnooze = useCallback((ids: string[]) => {
    const targets = threads.filter((thread) => ids.includes(thread.id) && !thread.trashed && !thread.labels.includes("SPAM"));
    if (targets.length) setSnoozeTargets(targets);
  }, [threads]);
  /** Discards like the inbox trashes: at once, with Undo in the notice and on z. */
  const discardWithUndo = useCallback(async (discard: () => Promise<string[]>, describe: (count: number) => string) => {
    const discarded = await discard();
    if (discarded.length === 0) return;
    const result: CommandResult = {
      message: describe(discarded.length),
      undoAction: () => correspondence.restoreDiscardedDrafts(discarded),
    };
    rememberUndo({ id: "drafts.discard", title: "Discard", keys: [], group: "Compose", enabled: () => true, run: async () => result, undo: undoResult }, result);
  }, [correspondence, rememberUndo]);
  const searchRef = useRef<HTMLInputElement>(null);
  // Writing email needs a mail account; calendar-only, every write-email
  // entry lands on Mail Accounts with this notice instead of a draft.
  const openMailAccountsForWriteEmail = useCallback(() => {
    setNotice({ message: "Connect a mail account to write email." });
    openSettingsAt("accounts");
  }, [openSettingsAt, setNotice]);
  const guardedComposeMailto = (request: Parameters<typeof correspondence.composeMailto>[0]) => {
    if (calendarOnly) { openMailAccountsForWriteEmail(); return; }
    correspondence.composeMailto(request);
  };
  useNativeMailLinks(guardedComposeMailto, setRightWorkspace);

  // Reload only when a send completes. Outbox history persists, so testing
  // `sentCount > 0` would stay true forever and turn every search keystroke
  // into an undebounced reload.
  const previousSentCountRef = useRef(correspondence.sentCount);
  useEffect(() => {
    const previous = previousSentCountRef.current;
    previousSentCountRef.current = correspondence.sentCount;
    if (correspondence.sentCount > previous) void loadThreadsRef.current(queryRef.current);
  }, [correspondence.sentCount, loadThreadsRef, queryRef]);

  useEffect(() => {
    if (rightWorkspace === null && searchOpen && isTabbedMailbox) searchRef.current?.focus();
  }, [rightWorkspace, isTabbedMailbox, searchOpen]);

  const { triageSessionRef, recordTriageEvent } = useTriageSession({ visibleDetail, mailbox, includeArchived, messageStackRef });
  const mutateIds = useThreadMutations({
    threads, detail, visibleDetail, selectedId, setSelectedId, setDetail, setThreads,
    setCheckedIds, setSyncStatus, setNotice, mailbox, activeAccountId, activeSplitInboxId,
    includeArchived, activeMessageFilters, isThreadMailbox, autoReadDelaySeconds, markReadOnOpen, markReadOnArchive, markReadOnTrash, afterTriage, triageSessionRef, recordTriageEvent,
    loadThreadsRef, queryRef, refreshMailboxUnreadCounts: refreshMailboxCounts, refreshSavedSearchCounts, refreshUnreadCounts, adjustUnreadCounts,
    adjustMailboxUnreadCounts, topUpThreads,
  });

  const accountColors = useMemo(
    () => new Map(accounts.map((account) => [account.email, account.color] as const)),
    [accounts],
  );
  const latestMessage = visibleDetail?.messages.at(-1) ?? null;
  const invitationMessage = visibleDetail ? latestInvitationMessage(visibleDetail) : null;
  const canUnsubscribe = Boolean(latestMessage?.unsubscribe?.methods.length);
  const unsubscribeMessage = visibleDetail?.messages.find((message) => message.id === unsubscribeMessageId) ?? null;
  // Profiles chosen for one conversation or draft, kept until the app quits.
  const [chosenProfiles, setChosenProfiles] = useState<Record<string, string>>({});
  const profileOptions = useMemo(
    () => [availabilityProfiles.defaultProfile, ...availabilityProfiles.otherProfiles].map(({ id, name }) => ({ id, name })),
    [availabilityProfiles],
  );
  const profileChoice = (key: string, scope: AvailabilityProfileChoice["scope"], accountId: string | null | undefined): AvailabilityProfileChoice => ({
    profiles: profileOptions,
    selectedId: availabilityProfileFor(accountId, chosenProfiles[key]),
    scope,
    onOpenAvailabilitySettings: () => openSettingsAt("availability"),
    forMeetingType: (type) => {
      const selectedId = meetingAvailabilityProfileId(availabilityProfiles, accountId, chosenProfiles[key], type);
      return { selectedId, preferences: availabilityFor(accountId, selectedId) };
    },
    manual: Boolean(chosenProfiles[key] && profileOptions.some((profile) => profile.id === chosenProfiles[key])),
    onReset: () => setChosenProfiles((current) => {
      const { [key]: _previous, ...others } = current;
      return others;
    }),
    onSelect: (id) => setChosenProfiles((current) => ({ ...current, [key]: id })),
  });
  // The open conversation's account chooses which availability profile its cards use, unless one was chosen for it.
  const threadProfileKey = `thread:${visibleDetail?.thread.id ?? ""}`;
  const threadAvailability = availabilityFor(visibleDetail?.thread.accountId, chosenProfiles[threadProfileKey]);
  // The open conversation's shared search; once there is one, Availability always shows it.
  const threadSession = useSchedulingSession(visibleDetail ? threadSessionKey(visibleDetail.thread.id) : null);
  const intelligence = useThreadIntelligence({
    accounts, selected, visibleDetail, isThreadMailbox, autoReadDelaySeconds,
    availabilityPreferences, applyThreadSummary, aiProactive, aiSummaryAvailable,
    aiActionAvailable, aiActionFeatureEnabled,
  });
  const {
    runBrief, actionProposals, actionProposalSource, offeredTimes,
    focusThreadChat, updateActionProposal, removeActionProposal,
    ownAddresses,
  } = intelligence;
  const tasks = useTaskActions({
    correspondence, setSelectedId, setDetail, taskAccountIds: taskOwnerIds, activeAccountId, rightWorkspace,
    visibleDetail, selectedId, setNotice, setTaskRevision, refreshTaskIndicators,
    updateActionProposal, removeActionProposal,
  });
  const {
    draftFollowUp, taskWorkspaceRef, setSelectedTaskStatus, setTaskLayout,
    setSelectedTaskHasThread, setSelectedTaskIsNote, taskEditor, setTaskEditor, taskEditorAccountId, taskEditorGoals, closeTaskEditor, createTaskInEditor,
    submitTaskEditor, newTask, createWorkspaceTask,
  } = tasks;
  const {
    meetingEditor, setMeetingEditor, meetingEventDraft, setMeetingEventDraft, openedCalendarFiles,
    dismissOpenedCalendarFile, addOpenedInvitationToCalendar, addMeetingToCalendar,
    meetingCreated, meetingScheduling, draftAvailabilityReply, acceptOfferedTime,
  } = useMeetingActions({ workspaces, correspondence, visibleDetail, availabilityPreferences: threadAvailability, openSettingsAt, setNotice, ownAddresses, removeActionProposal });
  // The meeting the offered times are for: the suggestion read from the same message, or else the one still to be agreed.
  const offeredMeeting = offeredTimes ? (() => {
    const meetings = actionProposals.filter((proposal): proposal is MeetingProposal => proposal.type === "meeting" && proposal.intent === "schedule");
    return meetings.find((meeting) => meeting.evidence.sourceMessageId === offeredTimes.sourceMessageId) ?? (meetings.length === 1 ? meetings[0] : undefined);
  })() : undefined;
  const { systemLabelNames: conversationSystemLabels, userLabels: conversationUserLabels } = visibleDetail
    ? conversationLabelGroups(visibleDetail.thread.labels, labelsByAccount[visibleDetail.thread.accountId])
    : { systemLabelNames: [], userLabels: [] };

  const confirmUnsubscribe = useCallback(async () => {
    if (!unsubscribeMessageId) return;
    try {
      const result = await mailClient.unsubscribe(unsubscribeMessageId);
      setUnsubscribeMessageId(null);
      if (unsubscribeProposalId) {
        void resolveInboxProposal(unsubscribeProposalId, "accepted");
        setUnsubscribeProposalId(null);
      }
      setNotice({
        message: result.outcome === "requested"
          ? "Unsubscribe request sent"
          : "Opened unsubscribe option",
      });
    } catch (reason: unknown) {
      setNotice({
        message: `Unsubscribe failed: ${errorMessage(reason)}`,
      });
    }
  }, [resolveInboxProposal, setNotice, unsubscribeMessageId, unsubscribeProposalId]);

  /** Shows the context panel and moves focus into its question box. */
  const openThreadChat = useCallback(() => {
    showMailContext();
    focusThreadChat();
  }, [focusThreadChat, showMailContext]);

  /** Shows the context panel's AI section and fetches suggestions if missing. */
  const getSuggestions = useCallback(() => {
    showMailContext();
    window.requestAnimationFrame(() => (document.getElementById(THREAD_SUGGESTIONS_ID) ?? document.getElementById(THREAD_ASSIST_ID))?.scrollIntoView?.({ block: "nearest" }));
    void runBrief({ only: "suggestions" });
  }, [runBrief, showMailContext]);

  const reviewActionProposal = useCallback((index: number, proposal: ActionProposal, intent: "edit" | "accept") => {
    if (!visibleDetail || !actionProposalSource) return;
    if (proposal.type === "task") {
      setTaskEditor({ kind: "proposal", thread: visibleDetail, source: actionProposalSource, index, proposal, intent });
    } else {
      setMeetingEditor({ index, proposal });
    }
  }, [actionProposalSource, setMeetingEditor, setTaskEditor, visibleDetail]);

  // Opening a conversation replaces the composer, so save the draft first; it stays in Drafts.
  const openThreadFromDraft = useCallback((threadId: string) => {
    void correspondence.flushDraft()
      .then(() => openTaskThread(threadId))
      .catch((reason: unknown) => setNotice({ message: errorMessage(reason) }));
  }, [correspondence, openTaskThread, setNotice]);
  // Clicking another conversation in the list does the same; a reply stays open over its own conversation.
  const selectThreadFromList = useCallback((threadId: string) => {
    // Record the executed query whose result the user deliberately opens,
    // rather than intermediate typing or automatic first-result selection.
    const searchedQuery = isTabbedMailbox ? queryRef.current : "";
    const openResult = () => {
      if (searchedQuery.trim()) recordRecentSearch(searchedQuery);
      selectThread(threadId);
    };
    if (!correspondence.activeDraft || (!composingApart && threadId === selectedId)) {
      openResult();
      return;
    }
    void correspondence.closeDraft()
      .then(openResult)
      .catch((reason: unknown) => setNotice({ message: errorMessage(reason) }));
  }, [composingApart, correspondence, selectThread, selectedId, setNotice, isTabbedMailbox, queryRef]);
  const readerActions = useReaderActions({ reader, displayedMessages, visibleDetail, selected, correspondence, jumpToThread, mailbox, includeArchived, recordTriageEvent });
  const { selectAdjacentMessage, showMessage, showMessageLink } = readerActions;
  // The reader header judges trust as the Trust section does.
  const visibleBulk = useMemo(() => Boolean(visibleDetail && bulkMessage(
    visibleDetail,
    new Set(accounts.map((account) => account.email.toLocaleLowerCase())),
  )), [accounts, visibleDetail]);
  const visibleThreadId = visibleDetail?.thread.id;
  const showTrustLink = useCallback((messageId: string, link: TrustLink) => {
    if (visibleThreadId) showMessageLink(visibleThreadId, messageId, link);
  }, [showMessageLink, visibleThreadId]);

  const interactionScope = correspondence.activeDraft
    ? "compose"
    : paletteOpen
      ? "palette"
      : showWelcomeCanvas || Boolean(snoozeTargets) || settingsOpen || shortcutHelpOpen || Boolean(unsubscribeMessage) || Boolean(splitTarget) || Boolean(muteTarget) || Boolean(labelTargetIds?.length) || Boolean(folderAccountId) || Boolean(taskEditor) || Boolean(meetingEditor)
        ? "modal"
        : "read";

  // F6 / Mod+Shift+P: from the draft into the context panel, and back to the caret.
  const { focusDraftBody, activeDraft } = correspondence;
  // In a narrow window the panel is a drawer: it opens to take focus and closes on the way back.
  const { collapsed: mailPanelCollapsed, setCollapsed: setMailPanelCollapsed } = mailPanel;
  const toggleContextPanelFocus = useCallback(() => {
    const panel = document.querySelector<HTMLElement>(".context-panel");
    if (!panel) return;
    if (panel.contains(document.activeElement)) {
      setSideDrawerOpen(false);
      focusDraftBody();
    } else if (narrowLayout && !sideDrawerOpen) {
      setSideDrawerOpen(true);
      window.requestAnimationFrame(() => focusContextPanel(panel));
    } else if (!narrowLayout && mailPanelCollapsed) {
      // A hidden column comes back to take focus.
      setMailPanelCollapsed(false);
      window.requestAnimationFrame(() => focusContextPanel(panel));
    } else {
      focusContextPanel(panel);
    }
  }, [focusDraftBody, narrowLayout, setSideDrawerOpen, sideDrawerOpen, mailPanelCollapsed, setMailPanelCollapsed]);
  const contextPanelKeyDown = useCallback((event: ReactKeyboardEvent<HTMLElement>) => {
    if (!activeDraft) return;
    handleContextPanelKeyDown(event, focusDraftBody);
    if (event.key === "Escape" && event.defaultPrevented) setSideDrawerOpen(false);
  }, [activeDraft, focusDraftBody, setSideDrawerOpen]);

  const commitMailSearch = useCallback((next: string) => {
    if (activeSavedSearch && !next.trim()) goToInboxTab();
    setQuery(next);
  }, [activeSavedSearch, goToInboxTab, setQuery]);
  const closeSearch = useCallback(() => {
    if (activeSavedSearch) goToInboxTab();
    setQuery("");
    setSearchOpen(false);
    selectedThreadRowRef.current?.focus();
  }, [selectedThreadRowRef, setQuery, setSearchOpen, activeSavedSearch, goToInboxTab]);
  const [notesReturnMail, setNotesReturnMail] = useState(false);
  const openCapturedNote = (id: string, referenceHref?: string) => { setNotesReturnMail(true); openNote(id, undefined, referenceHref); };
  // Add Note for a calendar event, from an agenda, Today, the event's
  // details, or the palette while those details are open.
  const [meetingNoteEvent, setMeetingNoteEvent] = useState<ScheduleEvent | null>(null);
  const [calendarSelectedEvent, setCalendarSelectedEvent] = useState<ScheduleEvent | null>(null);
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
      setNotice({ message: `Saved to note “${title}”`, action: { label: "Open Note", run: () => openNote(note.id) } });
    } catch (reason) {
      setNotice({ message: errorMessage(reason) });
      throw reason;
    }
  };
  const meetingOwnAddresses = useMemo(() => [...ownAddresses, ...calendar.accounts.map((account) => account.email)], [ownAddresses, calendar.accounts]);
  const ownAddressList = useMemo(() => [...ownAddresses], [ownAddresses]);
  // Add to Note: the message holding the selection, else the one being read.
  // Capture before the button takes focus and clears the message selection.
  const [addToNoteSource, setAddToNoteSource] = useState<{ thread: Thread; message: Message; quote: string | null } | null>(null);
  const captureSelectionRef = useRef<MessageQuote | null | undefined>(undefined);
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
        navigation.switchAccount(null);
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
  // Meeting preparation: the meeting prepared in Calendar's event details, by
  // occurrence, and preparation beside a linked note. Both survive opening a
  // source, so Back to Meeting finds them as they were.
  const [calendarPreparing, setCalendarPreparing] = useState<string | null>(null);
  const [notePreparationVisible, setNotePreparationVisible] = useState(false);
  const [notePreparation, setNotePreparation] = useState<{ noteId: string; event: ScheduleEvent } | null>(null);

  const prepMailAccounts = useMemo(() => accounts.map((account) => ({ email: account.email, label: account.nickname?.trim() || account.displayName?.trim() || account.email })), [accounts]);
  const returnToPreparation = (origin: "calendar" | "today" | "notes", event: ScheduleEvent, noteId?: string) => {
    if (origin === "calendar") { setCalendarPreparing(preparationKey(event)); openCalendarView(eventDate(event), event); }
    else if (noteId) openNote(noteId);
    else { void openPlanningMeetingNote(event); }
  };
  const openFromPreparation = (origin: "calendar" | "today" | "notes", event: ScheduleEvent, open: () => unknown, noteId?: string) => {
    void Promise.resolve().then(async () => {
      if (noteId) await prepareNoteMutation(noteId);
      return open();
    }).then(
      () => setNotice({ message: `Preparing for ${event.title}`, action: { label: "Back to Meeting", run: () => returnToPreparation(origin, event, noteId) } }),
      (reason) => setNotice({ message: errorMessage(reason) }),
    );
  };
  const commitmentHref = (commitment: MeetingCommitment) => {
    const note = /^note:(.+):([^:]+)$/.exec(commitment.id);
    return noteReferenceHref(note ? { version: 1, kind: "task", id: note[2], note: note[1] } : { version: 1, kind: "task", id: commitment.id });
  };
  const renderPreparation = (origin: "calendar" | "today" | "notes", returnNoteId?: string) => (event: ScheduleEvent, close: () => void) => <Suspense fallback={<p className="context-status" role="status">Loading preparation…</p>}><MeetingPreparation
    event={event}
    mailAccounts={prepMailAccounts}
    refreshKey={`${syncStatus?.lastSuccessfulSync ?? ""}:${taskRevision}`}
    onOpenNote={(noteId, href) => openFromPreparation(origin, event, () => openNote(noteId, undefined, href), returnNoteId)}
    onOpenThread={(threadId) => openFromPreparation(origin, event, () => jumpToThread(threadId), returnNoteId)}
    onOpenTask={(commitment) => openFromPreparation(origin, event, () => openEntityReference(commitmentHref(commitment)), returnNoteId)}
    onClose={close}
    onAddNote={() => { void openMeetingNote(event); }}
    ownAddresses={meetingOwnAddresses}
    onFollowThroughSaved={(saved) => {
      const href = meetingEventReference(event) ? noteReferenceHref(meetingEventReference(event)!) : undefined;
      setNotice({
        message: `Follow-through saved to ${saved.note.dailyDate ? dailyNoteName(saved.note.dailyDate) : saved.note.title}`,
        action: { label: "Open Note", run: () => openNote(saved.note.id, undefined, href) },
        undo: () => void saved.undo().catch((reason) => setNotice({ message: errorMessage(reason) })),
      });
    }}
    onAgendaSaved={(saved) => {
      const href = meetingEventReference(event) ? noteReferenceHref(meetingEventReference(event)!) : undefined;
      setNotice({
        message: `Agenda added to ${saved.note.dailyDate ? dailyNoteName(saved.note.dailyDate) : saved.note.title}`,
        action: { label: "Open Note", run: () => openNote(saved.note.id, undefined, href) },
        undo: () => void saved.undo().catch((reason) => setNotice({ message: errorMessage(reason) })),
      });
    }}
    onOpenAiSettings={() => openSettingsAt("ai")}
    onAddMailAccount={() => openSettingsAt("accounts")}
    onOpenFollowUp={async (request) => {
      if (returnNoteId) await prepareNoteMutation(returnNoteId);
      const handoff = await correspondence.openDraftHandoff(request);
      // The composer opens in the mail view, where the user sends as usual.
      if (handoff.state === "open") setRightWorkspace(null);
      return handoff;
    }}
    // Calendar's details already offer Open Note / Add Note and Join beside the event.
    actions={origin === "today" ? <MeetingPrepActions
      event={event}
      onAddNote={() => { void openMeetingNote(event); }}
      onOpenInCalendar={() => openCalendarView(eventDate(event), event)}
      showJoin
    /> : undefined}
  /></Suspense>;
  const openGettingStartedPanel = useCallback(() => {
    setGettingStartedForcedOpen(true);
    setGettingStartedCollapsed(false);
    // A calendar-only user reads the card in Today; opening it must not
    // pull them out of Today into the empty Mail view.
    if (rightWorkspace === "today" && calendarOnly) return;
    setRightWorkspace(null);
    if (narrowLayout) setSideDrawerOpen(true);
    else setMailPanelCollapsed(false);
  }, [calendarOnly, narrowLayout, rightWorkspace, setMailPanelCollapsed, setRightWorkspace, setSideDrawerOpen]);
  const setGettingStartedOpen = useCallback<Dispatch<SetStateAction<boolean>>>((value) => {
    const open = typeof value === "function" ? value(false) : value;
    if (open) openGettingStartedPanel();
    else setGettingStartedForcedOpen(false);
  }, [openGettingStartedPanel]);

  const context = useAppCommandContext({
    correspondence, reader, workspaces, navigation, selection, tasks, undo, mailboxThreads,
    sampleInbox: showSampleInbox && rightWorkspace === null,
    calendarOnly,
    createCalendarEvent: () => { openCalendarView(); setCreateCalendarEventRequested(true); },
    addToNote: () => openAddToNote(),
    addMeetingNote: rightWorkspace === "week" && calendarSelectedEvent && meetingEventReference(calendarSelectedEvent) ? () => { void openMeetingNote(calendarSelectedEvent); } : undefined,
    prepareMeeting: rightWorkspace === "week" && calendarSelectedEvent && meetingEventReference(calendarSelectedEvent)
      ? () => setCalendarPreparing((current) => current === preparationKey(calendarSelectedEvent) ? null : preparationKey(calendarSelectedEvent)) : undefined,
    meetingPrepOpen: rightWorkspace === "notes" ? notePreparationVisible : rightWorkspace === "week" ? Boolean(calendarSelectedEvent && calendarPreparing !== null && preparationKey(calendarSelectedEvent) === calendarPreparing) : false,
    recording: recordingCommands,
    snoozeSelected: openSnooze, returnSnoozedSelected: conversationSnooze.returnToInbox,
    runBrief, recordTriageEvent, displayedMessages, composerBelongsToVisibleThread, outboxSelection, draftSelection, selectAllOutbox: outboxChecks.selectAll, mutateIds,
    view: { mailbox, setMailbox, setActiveSplitInboxId, activeAccountId, selectedId, setSelectedId, isTabbedMailbox },
    ui: { interactionScope, canUnsubscribe, latestMessage, aiSummaryAvailable,
      aiBriefEnabled: aiSummaryFeatureEnabled || aiActionFeatureEnabled, aiChatEnabled: aiChatFeatureEnabled, aiDraftEnabled: aiDraftFeatureEnabled,
      labelTargetIds, setLabelTargetIds, setUnsubscribeMessageId, setPaletteOpen, setShortcutHelpOpen, setGettingStartedOpen, openSettingsAt, adjustFontScale, toggleTheme, toggleContextPanelFocus, selectAdjacentMessage, getSuggestions, openThreadChat, refreshMail, closeSearch },
  });

  const {
    executeCommand, executeById, paletteExtraCommands, runOnSelection,
  } = useCommandExecution({ context, accounts, accountSplitInboxes, checkedIds, mutateIds, rememberUndo, setNotice });
  useAppMenu(context, executeCommand, useCallback(() => {
    checkForAppUpdate()
      .then((found) => {
        if (found && typeof found.version === "string") announceAppUpdate(found);
        else setNotice({ message: "ThreeStrands is up to date." });
      })
      .catch((reason: unknown) => setNotice({ message: `Update check failed: ${errorMessage(reason)}` }));
  }, [setNotice]));
  const senderActions = useMemo<SenderActions>(() => ({
    splits: splitInboxCatalog.splitInboxes,
    onUnsubscribe: canUnsubscribe ? () => executeById("thread.unsubscribe") : undefined,
    // Reaches conversations the list has not paged in, and offers Undo like any archive.
    onArchiveThreads: (ids) => executeCommand({
      id: "sender.archiveInbox",
      title: "Archive",
      keys: [],
      group: "Triage",
      enabled: () => true,
      run: () => mutateIds(ids, { kind: "archive", value: true }, { includeUnloaded: true }),
      undo: undoResult,
    }),
    onNewSplit: (target) => { setSplitProposalId(null); setSplitTarget(target); },
    rules: senderRuleCatalog.senderRules,
    onMute: (target, inboxThreadIds) => setMuteTarget({ target, inboxThreadIds }),
    onUnmute: (rule) => {
      senderRuleCatalog.unmute(rule.id)
        .then(() => setNotice({ message: `Unmuted ${describeSenderRule(rule)}` }))
        .catch((reason: unknown) => setNotice({ message: `Unmute failed: ${errorMessage(reason)}` }));
    },
  }), [splitInboxCatalog.splitInboxes, senderRuleCatalog, canUnsubscribe, executeById, executeCommand, mutateIds, setNotice]);

  const assistantActions = useInboxAssistantActions({
    resolveProposal: resolveInboxProposal,
    resolveProposals: inboxAgents.resolveProposals,
    archiveThreads: async (ids) => {
      const result = await executeCommand({
        id: "agents.archiveProposals",
        title: "Archive",
        keys: [],
        group: "Triage",
        enabled: () => true,
        run: () => mutateIds(ids, { kind: "archive", value: true }, { includeUnloaded: true }),
        undo: undoResult,
      });
      return result?.succeededIds;
    },
    openNote,
    openTaskEditor: (editor) => {
      if (editor.kind === "edit") setRightWorkspace("tasks");
      setTaskEditor(editor);
    },
    tasksChanged: () => {
      setTaskRevision((current) => current + 1);
      return refreshTaskIndicators();
    },
    openReplyDraft: async (messageId, accountId, draftText) => {
      const opened = await correspondence.replyFromOutside(messageId, accountId, undefined, undefined, undefined, draftText);
      if (opened) setRightWorkspace(null);
      return Boolean(opened);
    },
    setNotice,
    splits: splitInboxCatalog.splitInboxes,
    openThread: jumpToThread,
    openUnsubscribe: (messageId, proposalId) => {
      setUnsubscribeProposalId(proposalId);
      setUnsubscribeMessageId(messageId);
    },
    openMute: (target, inboxThreadIds, proposalId) => setMuteTarget({ target, inboxThreadIds, proposalId }),
    openSplit: (target, proposalId) => {
      setSplitProposalId(proposalId);
      setSplitTarget(target);
    },
  });

  // Files lists nothing from spam, so the list re-reads after the change and after Undo.
  const markFileSourceSpam = useCallback((threadId: string) => executeCommand({
    id: "files.markSpam",
    title: "Mark Spam",
    keys: [],
    group: "Triage",
    enabled: () => true,
    run: async () => {
      const result = await mutateIds([threadId], { kind: "spam", value: true }, { includeUnloaded: true });
      window.dispatchEvent(new Event(FILES_CHANGED));
      const undo = result.undoAction;
      return undo ? { ...result, undoAction: async () => { await undo(); window.dispatchEvent(new Event(FILES_CHANGED)); } } : result;
    },
    undo: undoResult,
  }), [executeCommand, mutateIds]);

  // The banner's Mark Spam acts on the conversation it sits in: the toolbar's command when that is
  // the selected one, otherwise the same mutation for the shown thread.
  const markShownThreadSpam = useCallback((threadId: string) => {
    if (selected?.id === threadId) return executeById("thread.spam");
    return executeCommand({
      id: "reader.markSpam", title: "Mark Spam", keys: [], group: "Triage", enabled: () => true,
      run: () => mutateIds([threadId], { kind: "spam", value: true }, { includeUnloaded: true }),
      undo: undoResult,
    });
  }, [executeById, executeCommand, mutateIds, selected?.id]);

  // Not spam in the banner: the toolbar's command when this is the selected conversation.
  const notSpamShownThread = useCallback((threadId: string) => {
    if (selected?.id === threadId) return executeById("thread.notSpam");
    return executeCommand({
      id: "reader.notSpam", title: "Not Spam", keys: [], group: "Triage", enabled: () => true,
      run: () => mutateIds([threadId], { kind: "spam", value: false }, { includeUnloaded: true }),
      undo: undoResult,
    });
  }, [executeById, executeCommand, mutateIds, selected?.id]);

  /**
   * Mutes a sender, archiving the chosen Inbox conversations in the same
   * step. Undo removes the rule and puts those conversations back as they
   * were, unread ones unread.
   */
  const muteSender = useCallback(async (target: SenderTarget, matchKind: SenderRule["matchKind"], matchValue: string, archiveThreadIds: string[], proposalId?: string) => {
    const result = await senderRuleCatalog.mute(target.accountId, matchKind, matchValue, archiveThreadIds);
    setMuteTarget(null);
    if (proposalId) void resolveInboxProposal(proposalId, "accepted");
    if (result.archivedThreadIds.length > 0) void loadThreadsRef.current(queryRef.current);
    const archived = result.archivedThreadIds.length;
    setNotice({
      message: `Muted ${describeSenderRule(result.rule)}${archived === 0 ? "" : archived === 1 ? " and archived 1 conversation" : ` and archived ${archived} conversations`}`,
      undo: () => {
        setNotice(null);
        void (async () => {
          await senderRuleCatalog.unmute(result.rule.id);
          await mailClient.mutateThreads([
            ...result.archivedThreadIds.map((threadId) => ({ kind: "archive" as const, threadId, value: false })),
            ...result.unreadThreadIds.map((threadId) => ({ kind: "read" as const, threadId, value: false })),
          ]);
          await loadThreadsRef.current(queryRef.current);
        })().catch((reason: unknown) => setNotice({ message: `Undo failed: ${errorMessage(reason)}` }));
      },
    });
  }, [senderRuleCatalog, loadThreadsRef, queryRef, setNotice, resolveInboxProposal]);
  const runGettingStartedStep = useCallback((id: GettingStartedStepId) => {
    if (id === "connectMail") {
      if (showSampleInbox) setExploringSample(false);
      else openSettingsAt("accounts");
    } else if (id === "connectCalendar") {
      openSettingsAt("calendarAccounts");
    } else if (id === "setUpAi") {
      openSettingsAt("ai");
    } else if (id === "commandPalette") {
      setPaletteOpen(true);
    } else if (id === "shortcuts") {
      setShortcutHelpOpen(true);
    } else {
      executeById("view.mail");
    }
  }, [executeById, openSettingsAt, showSampleInbox]);

  const reorderNavbarAccounts = useCallback((emails: string[]) => {
    void reorderAccounts(emails).catch(() => {
      setNotice({ message: "Account order could not be saved" });
    });
  }, [reorderAccounts, setNotice]);

  const clearContextOpenedThread = useCallback(() => {
    contextOpenedThreadRef.current = null;
  }, [contextOpenedThreadRef]);
  const toggleInboxOnly = useCallback(() => setInboxOnly((current) => !current), [setInboxOnly]);
  // Shared by the Calendar view's list and the Schedule column's Show All.
  const toggleCalendar = useCallback((accountId: string, calendarId: string, selected: boolean) => {
    const next = calendar.calendars
      .filter((option) => option.accountId === accountId && option.selected && option.id !== calendarId)
      .map((option) => option.id);
    if (selected) next.push(calendarId);
    void calendar.setSelection(accountId, next).catch((reason: unknown) => {
      setNotice({ message: errorMessage(reason) });
    });
  }, [calendar, setNotice]);
  // Search suggestions draw on the account(s) being searched: the active one,
  // or every account in the merged view.
  const searchAccountIds = useMemo(
    () => (activeAccountId ? [activeAccountId] : accounts.map((account) => account.email)),
    [activeAccountId, accounts],
  );
  const searchLabelNames = useMemo(
    () => searchAccountIds.flatMap((accountId) =>
      (labelsByAccount[accountId] ?? []).filter((label) => label.kind === "user").map((label) => label.name)),
    [searchAccountIds, labelsByAccount],
  );
  const loadSearchSuggestionContacts = useCallback(
    (contactQuery: string) => loadSearchContacts(searchAccountIds, contactQuery),
    [searchAccountIds],
  );

  const showNoticeMessage = useCallback((message: string | Notice) => setNotice(typeof message === "string" ? { message } : message), [setNotice]);

  // Sidebar clicks are explicit navigation even while typing a draft. Save
  // before unmounting the editor; keyboard workspace shortcuts stay guarded.
  const navigateFromSidebar = (open: (() => void) | undefined) => {
    if (!open) return;
    if (!correspondence.activeDraft) { open(); return; }
    void correspondence.closeDraft().then(open)
      .catch((reason: unknown) => setNotice({ message: errorMessage(reason) }));
  };
  const composeInView = rightWorkspace === null && Boolean(correspondence.activeDraft);
  const mailInView = rightWorkspace === null;
  const requestedOutboxIds = JSON.stringify(mailInView ? correspondence.outbox.filter((item) => item.id === selectedOutboxSummary?.id || (!composingApart && visibleDetail && outboxBelongsToThread(item, visibleDetail))).map((item) => item.id) : []);
  const { requestOutboxDetails } = correspondence;
  useEffect(() => { requestOutboxDetails(JSON.parse(requestedOutboxIds)); }, [requestedOutboxIds, requestOutboxDetails, correspondence.outbox]);
  const sideDrawerShown = mailInView && sideDrawerOpen;
  useEscapeDismiss(() => setSideDrawerOpen(false), sideDrawerShown);
  // A click or focus back in the inbox or the reader puts the drawer away.
  // Popovers the drawer opens render elsewhere in the document, so they leave
  // it open. A click in a message frame only blurs this window.
  useEffect(() => {
    if (!sideDrawerShown) return;
    const closeFrom = (target: unknown) => {
      if (target instanceof Element && target.closest(".thread-column, .reader") && !target.closest(".reader-actions [aria-expanded]")) setSideDrawerOpen(false);
    };
    const onOutside = (event: Event) => closeFrom(event.target);
    const onWindowBlur = () => window.setTimeout(() => closeFrom(document.activeElement));
    document.addEventListener("pointerdown", onOutside);
    document.addEventListener("focusin", onOutside);
    window.addEventListener("blur", onWindowBlur);
    return () => {
      document.removeEventListener("pointerdown", onOutside);
      document.removeEventListener("focusin", onOutside);
      window.removeEventListener("blur", onWindowBlur);
    };
  }, [setSideDrawerOpen, sideDrawerShown]);
  const openSideDrawer = useCallback(() => {
    setSideDrawerOpen(true);
    window.requestAnimationFrame(() => {
      const drawer = document.querySelector<HTMLElement>(".app-shell > :is(.context-panel, .calendar-sidebar)");
      if (drawer) focusContextPanel(drawer);
    });
  }, [setSideDrawerOpen]);
  const selectedThreads = threads.filter((thread) => checkedIds.has(thread.id));
  const allSelectedThreadsStarred = selectedThreads.length > 0
    && selectedThreads.every((thread) => thread.starred);
  const gettingStartedCardVisible = (gettingStarted.showPanel || gettingStartedForcedOpen) && !gettingStartedCollapsed;
  const gettingStartedInlineInContext = gettingStartedCardVisible && mailInView && !scheduleShown && !composingApart && !showWelcomeCanvas && !showSampleInbox && (!narrowLayout ? !mailPanelCollapsed : sideDrawerOpen);
  const gettingStartedInlineInToday = calendarOnly && rightWorkspace === "today" && gettingStartedCardVisible;
  const renderGettingStartedPanel = (canArchive: boolean, collapsed = false) => (
    <GettingStartedPanel
      state={gettingStarted.state}
      coreDone={gettingStarted.coreDone}
      calendarOnly={calendarOnly}
      canArchive={canArchive}
      onAction={runGettingStartedStep}
      collapsed={collapsed}
      onToggle={() => {
        setGettingStartedCollapsed(!collapsed);
        if (!showSampleInbox) setGettingStartedForcedOpen(false);
      }}
      onDismiss={() => {
        gettingStarted.dismiss();
        setGettingStartedForcedOpen(false);
        setGettingStartedCollapsed(false);
      }}
    />
  );

  return (
    <AvailabilityProfileChoiceContext.Provider value={profileChoice(threadProfileKey, "conversation", visibleDetail?.thread.accountId)}>
    <AccountScopeProvider accounts={accounts} activeAccountId={activeAccountId}>
    <RecordingContext.Provider value={recording}>
    <>
    {showWelcomeCanvas ? (
      <FirstRunWelcome
        authStatus={mailAccounts.authStatus}
        oauthClients={googleOAuthClients}
        theme={effectiveThemeValue}
        onToggleTheme={toggleTheme}
        onOpenSettings={() => openSettingsAt()}
        onAddAccount={mailAccounts.addAccount}
        onAddCalendarAccount={calendar.add}
        onImapConnected={async () => {
          await mailAccounts.refreshAccounts();
        }}
        onImportSettings={() => openSettingsAt("data")}
        onJoinSync={() => openSettingsAt("replicatedSync")}
        onExploreSample={() => setExploringSample(true)}
      />
    ) : (
    <main className={`app-shell${rightWorkspace === "agents" ? " agents-open" : rightWorkspace === "today" ? " today-open" : rightWorkspace === "files" ? " files-open" : rightWorkspace === "notes" ? " notes-open" : rightWorkspace === "tasks" ? " tasks-open" : rightWorkspace === "contacts" ? " contacts-open" : rightWorkspace === "week" ? " week-open" : ""}${sideDrawerShown ? " side-drawer-open" : ""}${mailInView && !narrowLayout && mailPanelCollapsed ? " side-panel-collapsed" : ""}`} style={{ "--inbox-width": `${inboxSize.width}px`, "--side-panel-width": `${mailPanel.size.width}px` } as CSSProperties}>
      <nav className="sidebar" aria-label="Mailboxes">
        <AccountSwitcher
          showAllAccounts={rightWorkspace === "tasks" || splitInboxCatalog.views.some(isSavedSearchView)}
          accounts={accounts}
          accountLogos={googleOAuthClients.organizationSettings.accountLogos}
          inboxCounts={accountInboxCounts}
          showTotalInboxCount={preferences.showTotalInboxCount}
          activeAccountId={activeAccountId}
          mailInView={mailInView}
          onSwitch={context.switchAccount}
          onShowAll={context.showAllAccounts}
          onReselect={() => navigateFromSidebar(context.openMailView)}
          onReorder={reorderNavbarAccounts}
        />
        <div className="sidebar-spacer" />
        <div className="sidebar-nav">
          {!showSampleInbox && !calendarOnly ? (
          <div className="sidebar-compose">
            <HoverTooltip label="New message" shortcut="c"><button className={`nav-button ${composeInView ? "active" : ""}`} aria-label={`New Message (${formatShortcut("c")})`} onClick={() => executeById("draft.new")}><Pencil size={ICON_SIZE.lg} /></button></HoverTooltip>
          </div>
          ) : null}
          <HoverTooltip label="Today" shortcut="0"><button className={`nav-button ${rightWorkspace === "today" ? "active" : ""}`} aria-label="Today (0)" onClick={() => navigateFromSidebar(context.openTodayView)}><LayoutDashboard size={ICON_SIZE.lg} /></button></HoverTooltip>
          <HoverTooltip label="Inbox" shortcut="1">
            <button
              className={`nav-button ${mailInView && !composeInView ? "active" : ""}`}
              aria-label="Inbox (1)"
              onClick={() => navigateFromSidebar(context.openMailView)}
            >
              <Inbox size={ICON_SIZE.lg} />
            </button>
          </HoverTooltip>
          <HoverTooltip label="Calendar" shortcut="2">
            <button
              className={`nav-button ${rightWorkspace === "week" ? "active" : ""}`}
              aria-label="Calendar (2)"
              onClick={() => navigateFromSidebar(context.openCalendarView)}
            >
              <CalendarDays size={ICON_SIZE.lg} />
            </button>
          </HoverTooltip>
          <HoverTooltip label="Tasks" shortcut="3">
            <button
              className={`nav-button ${rightWorkspace === "tasks" ? "active" : ""}`}
              aria-label="Tasks (3)"
              onClick={() => navigateFromSidebar(context.openTasksView)}
            >
              <SquareCheckBig size={ICON_SIZE.lg} />
            </button>
          </HoverTooltip>
          <HoverTooltip label="Notes" shortcut="4"><button className={`nav-button ${rightWorkspace === "notes" ? "active" : ""}`} aria-label="Notes (4)" onClick={() => navigateFromSidebar(context.openNotesView)}><NotebookPen size={ICON_SIZE.lg} /></button></HoverTooltip>
          <HoverTooltip label={keepInTouchDueCount ? `Contacts · ${keepInTouchDueCount} to reconnect with` : "Contacts"} shortcut="5">
            <button
              className={`nav-button ${rightWorkspace === "contacts" ? "active" : ""}`}
              aria-label={keepInTouchDueCount ? `Contacts (5), ${keepInTouchDueCount} Due to Reconnect` : "Contacts (5)"}
              onClick={() => navigateFromSidebar(openContactsView)}
            >
              <ContactRound size={ICON_SIZE.lg} />
              {keepInTouchDueCount ? <span className="nav-button-badge" aria-hidden="true">{keepInTouchDueCount > 99 ? "99+" : keepInTouchDueCount}</span> : null}
            </button>
          </HoverTooltip>
          <div className="sidebar-secondary">
            <HoverTooltip label="Files" shortcut="6"><button className={`nav-button ${rightWorkspace === "files" ? "active" : ""}`} aria-label="Files (6)" onClick={() => navigateFromSidebar(context.openFilesView)}><Files size={ICON_SIZE.lg} /></button></HoverTooltip>
            <HoverTooltip label="Agents" shortcut="7"><button className={`nav-button ${rightWorkspace === "agents" ? "active" : ""}`} aria-label={inboxAgents.pendingCount ? `Agents (7), ${inboxAgents.pendingCount} Pending` : "Agents (7)"} onClick={() => navigateFromSidebar(context.openAgentsView)}><Bot size={ICON_SIZE.lg} />{inboxAgents.pendingCount > 0 ? <span className="nav-button-badge" aria-hidden="true">{inboxAgents.pendingCount > 99 ? "99+" : inboxAgents.pendingCount}</span> : null}</button></HoverTooltip>
          </div>
          <hr className="sidebar-nav-separator" aria-hidden="true" />
          {!showSampleInbox && !calendarOnly ? (
          <HoverTooltip title={checkingMail ? "Checking for mail…" : `Refresh mail (${formatShortcut("Mod+r")})`}><button className="nav-button" aria-label="Refresh Mail" aria-keyshortcuts="Meta+R Control+R" aria-busy={checkingMail} onClick={() => executeById("mail.refresh")}>
            <RefreshCw size={ICON_SIZE.lg} className={checkingMail ? "spin" : ""} />
          </button></HoverTooltip>
          ) : null}
          <HoverTooltip label={`Switch to ${effectiveThemeValue === "dark" ? "light" : "dark"} mode`} shortcut="Mod+d">
            <button className="nav-button" aria-label={`Switch to ${effectiveThemeValue === "dark" ? "Light" : "Dark"} Mode`} aria-keyshortcuts="Meta+D Control+D" onClick={() => executeById("theme.toggle")}>
              {effectiveThemeValue === "dark" ? <Sun size={ICON_SIZE.lg} /> : <Moon size={ICON_SIZE.lg} />}
            </button>
          </HoverTooltip>
          <HoverTooltip label="Command Palette" shortcut="Mod+k">
            <button
              className="nav-button"
              aria-label={`Command Palette (${formatShortcut("Mod+k")})`}
              onClick={() => executeById("palette.open")}
            >
              <CommandIcon size={ICON_SIZE.lg} />
            </button>
          </HoverTooltip>
          {gettingStarted.visible && !gettingStartedInlineInContext && !gettingStartedInlineInToday && !showSampleInbox ? (
            <HoverTooltip title={`Getting started · ${gettingStarted.remaining} left`}>
              <button className="nav-button" aria-label={`Getting Started, ${gettingStarted.remaining} Steps Left`} onClick={openGettingStartedPanel}>
                <ListChecks size={ICON_SIZE.lg} />
                <span className="nav-button-badge" aria-hidden="true">{gettingStarted.remaining}</span>
              </button>
            </HoverTooltip>
          ) : null}
          <HoverTooltip title={`Settings (${formatShortcut("Mod+,")})`}><button className="nav-button" aria-label={`Settings (${formatShortcut("Mod+,")})`} onClick={() => executeById("settings.open")}>
            <SettingsIcon size={ICON_SIZE.lg} />
          </button></HoverTooltip>
          <RecordingIndicator
            status={recording.status}
            onStop={() => void recording.stop()}
            onPause={() => void recording.pause()}
            onResume={() => void recording.resume()}
          />
        </div>
      </nav>

      {mailInView && showSampleInbox ? (
        <SampleInbox
          onConnectMail={() => setExploringSample(false)}
          onArchive={() => completeGettingStartedStep("archive")}
          onboardingPanel={gettingStarted.showPanel || gettingStartedForcedOpen
            ? renderGettingStartedPanel(true, gettingStartedCollapsed)
            : null}
        />
      ) : null}
      {mailInView && !showSampleInbox ? (
        <MailWorkspace
          inboxSize={inboxSize}
          mailbox={mailbox}
          isThreadMailbox={isThreadMailbox}
          isTabbedMailbox={isTabbedMailbox}
          activeAccountId={activeAccountId}
          selectedId={selectedId}
          accounts={accounts}
          accountColors={accountColors}
          mailboxUnreadCounts={mailboxUnreadCounts}
          mailboxCountsLoaded={mailboxCountsLoaded}
          accountSplitInboxes={accountSplitInboxes}
          activeSplitInboxId={activeSplitInboxId}
          savedSearchCounts={savedSearchCounts}
          mailboxTitle={mailboxTitle}
          returnStep={returnStep}
          calendarOnly={calendarOnly}
          narrowLayout={narrowLayout}
          scheduleShown={scheduleShown}
          sideDrawerOpen={sideDrawerOpen}
          mailboxThreads={mailboxThreads}
          selection={selection}
          correspondence={correspondence}
          draftSelection={draftSelection}
          outboxSelection={outboxSelection}
          outboxChecks={outboxChecks}
          reader={reader}
          readerActions={readerActions}
          visibleDetail={visibleDetail}
          detailLoading={detailLoading}
          displayedMessages={displayedMessages}
          readerBodyOutcomes={readerBodyOutcomes}
          onRetryReaderBody={retryReaderBody}
          displayedThreadText={displayedThreadText}
          composerBelongsToVisibleThread={composerBelongsToVisibleThread}
          canUnsubscribe={canUnsubscribe}
          calendarConnected={calendarConnected}
          selectedSpam={context.selectedSpam}
          conversationSystemLabels={conversationSystemLabels}
          conversationUserLabels={conversationUserLabels}
          visibleBulk={visibleBulk}
          invitationMessage={invitationMessage}
          threadAvailability={threadAvailability}
          contactCardActions={contactCardActions}
          captureSelectionRef={captureSelectionRef}
          onAddToNote={openAddToNote}
          checkableOutbox={checkableOutbox}
          returnableSends={returnableSends}
          discardableSends={discardableSends}
          onDiscardWithUndo={discardWithUndo}
          allSelectedThreadsStarred={allSelectedThreadsStarred}
          openTaskThreadIds={openTaskThreadIds}
          ownAddressList={ownAddressList}
          activeMessageFilters={activeMessageFilters}
          searchRef={searchRef}
          onCommitSearch={commitMailSearch}
          onCloseSearch={closeSearch}
          onToggleInboxOnly={toggleInboxOnly}
          onSearchInput={clearContextOpenedThread}
          searchLabelNames={searchLabelNames}
          onLoadSearchContacts={loadSearchSuggestionContacts}
          onCreateSavedSearch={splitInboxCatalog.createSearch}
          onRestoreSavedSearch={restoreSavedSearch}
          onRefreshMailbox={refreshMailbox}
          onSelectThreadFromList={selectThreadFromList}
          onOpenSideDrawer={openSideDrawer}
          onNotice={showNoticeMessage}
          onImageClick={setLightboxImageSrc}
          onShowTrustLink={showTrustLink}
          onMarkShownSpam={markShownThreadSpam}
          onNotSpamShown={notSpamShownThread}
          sendAndMarkDone={context.canSendAndMarkDone ? context.sendAndMarkDone : undefined}
          aiDraftFeatureEnabled={aiDraftFeatureEnabled}
          aiDraftAvailable={aiDraftAvailable}
          inboxZero={inboxZero}
          inboxChecked={inboxChecked}
          selectedOutboxItem={selectedOutboxItem}
          selectedOutboxMessage={selectedOutboxMessage}
          onOpenInbox={context.openInbox}
          onOpenAllMail={context.openAllMail}
          onOpenSent={context.openSent}
          onOpenDrafts={context.openDrafts}
          onOpenOutbox={context.openOutbox}
          onOpenTrash={context.openTrash}
          onOpenSplitInbox={context.openSplitInbox}
          onSelectAllConversations={context.selectAllConversations}
          onSnoozeChecked={() => executeById("thread.snooze")}
          onReturnCheckedToInbox={mailbox === "snoozed" ? () => executeById("thread.returnSnoozed") : undefined}
          onRunSelection={runOnSelection}
          onOpenLabelsForChecked={() => setLabelTargetIds([...checkedIds])}
          onBack={() => executeById("navigation.back")}
          onResumeDraft={() => executeById("draft.resume")}
          onToggleStar={() => executeById("thread.star")}
          onToggleRead={() => executeById("thread.read")}
          onUnsubscribeThread={() => executeById("thread.unsubscribe")}
          onOpenLabels={() => executeById("labels.open")}
          onSnoozeThread={() => executeById("thread.snooze")}
          onReturnThreadToInbox={() => executeById("thread.returnSnoozed")}
          onUnarchiveThread={() => executeById("thread.unarchive")}
          onArchiveThread={() => executeById("thread.archive")}
          onUntrashThread={() => executeById("thread.untrash")}
          onTrashThread={() => executeById("thread.trash")}
          onNotSpamThread={() => executeById("thread.notSpam")}
          onMarkSpamThread={() => executeById("thread.spam")}
          onOpenSplitInboxesSettings={() => openSettingsAt("splitInboxes")}
          onOpenCalendarSettings={() => openSettingsAt("calendarAccounts")}
          onOpenNotesSettings={() => openSettingsAt("notes")}
          onOpenAiSettings={() => openSettingsAt("ai")}
          onOpenWritingProfileSettings={() => openSettingsAt("writingProfile")}
          onOpenAccountsSettings={() => openSettingsAt("accounts")}
          effectiveThemeValue={effectiveThemeValue}
          loadRemoteImages={loadRemoteImages}
          fontScale={fontScale}
          fontFamily={fontFamily}
          emailZoom={emailZoom}
          emailMinimumFontSize={emailMinimumFontSize}
          emailTextColors={emailTextColors}
        />
      ) : null}

      {rightWorkspace === "week" ? (
        <ErrorBoundary area="the calendar" variant="side">
        <Suspense fallback={null}>
          <CalendarWeekView
            createEventRequested={createCalendarEventRequested}
            onCreateEventRequestHandled={() => setCreateCalendarEventRequested(false)}
            session={calendarSession}
            mailAccountIds={activeAccountId ? [activeAccountId] : accounts.map((account) => account.email)}
            taskAccountIds={activeAccountId ? [activeAccountId] : taskOwnerIds}
            onOpenThread={jumpToThread}
            onOpenNote={openNote}
            onAddNote={(event) => { void openMeetingNote(event); }}
            onSelectedEventChange={setCalendarSelectedEvent}
            onEditTask={(task) => setTaskEditor({ kind: "edit", task })}
            preparation={{ key: calendarPreparing, onChange: setCalendarPreparing, render: renderPreparation("calendar") }}
            anchor={calendarWeekAnchor ?? startOfLocalDay(new Date())}
            initialEvent={calendarEventToOpen}
            onAnchorChange={setCalendarWeekAnchor}
            accounts={calendar.accounts}
            calendars={calendar.calendars}
            onToggleCalendar={toggleCalendar}
            onAddCalendarAccount={() => {
              setRightWorkspace(null);
              openSettingsAt("calendarAccounts");
            }}
            onOpenSettings={() => {
              setRightWorkspace(null);
              openSettingsAt("calendarAccounts");
            }}
            onCreated={() => void refreshCalendarOptions().catch(logBackgroundFailure("Calendar listing"))}
            taskRefreshKey={taskRevision}
            onTasksChanged={() => { setTaskRevision((current) => current + 1); void refreshTaskIndicators(); }}
            onNotice={setNotice}
          />
        </Suspense>
        </ErrorBoundary>
      ) : null}
      {mailInView && !showSampleInbox ? (
        <MailSidePanel
          mailPanel={mailPanel}
          scheduleShown={scheduleShown}
          narrowLayout={narrowLayout}
          sideDrawerShown={sideDrawerShown}
          onHideSideDrawer={() => setSideDrawerOpen(false)}
          calendarSidebarStart={calendarSidebarStart}
          onCloseSchedule={() => setSideColumn("context")}
          calendarAccounts={calendar.accounts}
          calendars={calendar.calendars}
          onToggleCalendar={toggleCalendar}
          onOpenCalendarSettingsFromSchedule={() => { setSideColumn("context"); openSettingsAt("calendarAccounts"); }}
          composingApart={composingApart}
          correspondence={correspondence}
          accounts={accounts}
          onContextPanelKeyDown={contextPanelKeyDown}
          calendarConnected={calendarConnected}
          aiDraftAvailable={aiDraftAvailable}
          profileChoice={profileChoice}
          chosenProfiles={chosenProfiles}
          availabilityFor={availabilityFor}
          taskRevision={taskRevision}
          draftAvailabilityReply={draftAvailabilityReply}
          onOpenCalendarAt={openCalendarAt}
          onOpenThreadFromDraft={openThreadFromDraft}
          onEditTask={(task) => setTaskEditor({ kind: "edit", task })}
          onDraftFollowUp={(task) => void draftFollowUp(task)}
          onTasksChanged={() => { setTaskRevision((current) => current + 1); void refreshTaskIndicators(); }}
          visibleDetail={visibleDetail}
          onboarding={gettingStartedInlineInContext ? renderGettingStartedPanel(threads.length > 0) : null}
          gettingStartedInlineInContext={gettingStartedInlineInContext}
          inboxZero={inboxZero}
          onOpenToday={() => executeById("view.today")}
          contextPersonEmail={contextPersonEmail}
          readingMessageId={readingMessageId}
          composerBelongsToVisibleThread={composerBelongsToVisibleThread}
          replyRecipients={replyRecipients}
          senderActions={senderActions}
          onOpenThread={jumpToThread}
          onOpenContact={(id) => navigateFromSidebar(() => contactCardActions.onOpenContact(id))}
          readerActions={readerActions}
          intelligence={intelligence}
          threadSession={threadSession}
          threadAvailability={threadAvailability}
          invitationMessage={invitationMessage}
          invitation={invitation}
          offeredMeeting={offeredMeeting}
          acceptOfferedTime={acceptOfferedTime}
          addMeetingToCalendar={addMeetingToCalendar}
          meetingScheduling={meetingScheduling}
          onReviewActionProposal={reviewActionProposal}
          inboxAgents={inboxAgents}
          assistantActions={assistantActions}
          aiProviderChosen={aiProviderChosen}
          aiSummaryAvailable={aiSummaryAvailable}
          aiSummaryFeatureEnabled={aiSummaryFeatureEnabled}
          aiActionAvailable={aiActionAvailable}
          aiActionFeatureEnabled={aiActionFeatureEnabled}
          aiChatFeatureEnabled={aiChatFeatureEnabled}
          aiChatAvailable={aiChatAvailable}
          onOpenNote={openNote}
          onOpenCalendarView={openCalendarView}
          saveChatAnswerAsNote={saveChatAnswerAsNote}
          onNewTask={newTask}
          timeZone={availabilityPreferences.timeZone}
          mailRefreshKey={syncStatus?.lastSuccessfulSync ?? ""}
          selectedId={selectedId}
          onOpenCalendarSettings={() => openSettingsAt("calendarAccounts")}
          onOpenAiSettings={() => openSettingsAt("ai")}
        />
      ) : null}
      {rightWorkspace === "today" ? <ErrorBoundary area="Today" variant="side" resetKey={activeAccountId}><Suspense fallback={null}><TodayWorkspace
        accountId={activeAccountId}
        mailAccountCount={accounts.length}
        refreshKey={syncStatus?.lastSuccessfulSync ?? ""}
        taskRefreshKey={taskRevision}
        calendarConnected={calendarConnected}
        calendars={calendar.calendars}
        calendarAccounts={calendar.accounts}
        onOpenThread={jumpToThread}
        onOpenMessage={(threadId, messageId) => {
          if (visibleDetail?.thread.id === threadId) jumpToThread(threadId);
          showMessage(threadId, messageId);
        }}
        cachedCommitmentAi={aiActionFeatureEnabled}
        onDraftCommitmentReply={(reply) => {
          void (async () => {
            const detail = await mailClient.getThread(reply.threadId);
            if (detail.thread.accountId !== reply.accountId || detail.messages.at(-1)?.id !== reply.messageId) {
              setNotice({ message: "This conversation has changed. Open it to review the latest message." });
              return;
            }
            if (await correspondence.replyFromOutside(reply.messageId, reply.accountId)) setRightWorkspace(null);
          })().catch((reason: unknown) => setNotice({ message: errorMessage(reason) }));
        }}
        onDraftCommitmentFollowUp={(task) => {
          if (!task.threadId) return;
          void (async () => {
            const detail = await mailClient.getThread(task.threadId!);
            const source = detail.messages.find((message) => message.id === task.sourceMessageId) ?? detail.messages.at(-1);
            if (!source || detail.thread.accountId !== task.accountId) throw new Error("The follow-up conversation is unavailable");
            if (await correspondence.replyFromOutside(source.id, task.accountId, "Draft a brief check-in about the outstanding reply or deliverable in this conversation.", task.kind === "follow_up" && task.repeatIntervalDays ? task.id : undefined)) {
              setRightWorkspace(null);
            }
          })().catch((reason: unknown) => setNotice({ message: errorMessage(reason) }));
        }}
        onWriteEmail={(request) => {
          if (calendarOnly) { openMailAccountsForWriteEmail(); return; }
          void (async () => {
            if (request.kind === "contact") {
              // A check-in is counted by the mail itself; nothing is linked.
              void correspondence.composeNew({ to: request.address });
              setRightWorkspace(null);
              return;
            }
            const { task } = request;
            if (!task.threadId) {
              // A standalone task: a new message titled for the task, which finishes it once sent.
              void correspondence.composeNew({ subject: task.title }, { account: task.accountId, completesTaskId: task.id });
              setRightWorkspace(null);
              return;
            }
            // A task about a conversation: a plain reply to its newest message, no drafting.
            const detail = await mailClient.getThread(task.threadId);
            const newest = detail.messages.at(-1);
            if (!newest || detail.thread.accountId !== task.accountId) throw new Error("The task's conversation is unavailable");
            if (await correspondence.replyFromOutside(newest.id, task.accountId, undefined, undefined, task.id)) setRightWorkspace(null);
          })().catch((reason: unknown) => setNotice({ message: errorMessage(reason) }));
        }}
        onOpenEvent={(event) => openCalendarView(eventDate(event), event)}
        onAddNote={(event) => { void openPlanningMeetingNote(event); }}
        onOpenNote={(noteId) => openNote(noteId)}
        onOpenEntity={openEntityReference}
        onNotice={setNotice}
        workingHours={availabilityPreferences}
        onCreateTask={createTaskInEditor}
        mailAccounts={accounts}
        onEditTask={(task) => setTaskEditor({ kind: "edit", task })}
        onTasksChanged={() => { setTaskRevision((current) => current + 1); void refreshTaskIndicators(); }}
        onOpenCalendar={(day) => openCalendarView(day)}
        onEventCreated={() => void refreshCalendarOptions().catch(logBackgroundFailure("Calendar listing"))}
        onOpenContact={contactCardActions.onOpenContact}
        onboarding={gettingStartedInlineInToday ? renderGettingStartedPanel(false, gettingStartedCollapsed) : null}
      /></Suspense></ErrorBoundary> : null}
      {rightWorkspace === "agents" ? (
        <ErrorBoundary area="Agents" variant="side">
          <Suspense fallback={<p role="status">Loading Inbox Assistants…</p>}>
            <AgentsWorkspace
              controller={inboxAgents}
              accounts={accounts}
              accountId={activeAccountId}
              onOpenThread={jumpToThread}
              onOpenTask={assistantActions.openAssistantTask}
              onArchiveProposal={assistantActions.archiveProposal}
              onArchiveBatch={assistantActions.archiveProposals}
              onSaveToNoteAndArchive={assistantActions.saveProposalToNoteAndArchive}
              onCreateTask={assistantActions.createTaskFromProposal}
              onReopenTask={assistantActions.reopenAssistantTask}
              onReviewDraft={assistantActions.reviewProposalDraft}
              onOpenAiSettings={() => openSettingsAt("ai")}
              senderHygiene={assistantActions.senderHygiene}
            />
          </Suspense>
        </ErrorBoundary>
      ) : null}
      {rightWorkspace === "notes" ? <ErrorBoundary area="Notes" variant="side"><Suspense fallback={null}><NotesWorkspace request={notesRequest} onRequestConsumed={consumeNotesRequest} refreshKey={syncStatus?.lastSuccessfulSync ?? ""} onOpenContact={contactCardActions.onOpenContact} onOpenEntity={openEntityReference} onReturn={notesReturnMail ? () => { setRightWorkspace(null); setNotesReturnMail(false); } : undefined}
        onOpenPublishingSettings={() => openSettingsAt("notes")} onOpenAiSettings={() => openSettingsAt("ai")} noteFormattingAi={aiDraftAvailable}
        meetingPreparation={notePreparation} onMeetingPreparationChange={setNotePreparation} onPreparationVisibilityChange={setNotePreparationVisible}
        renderMeetingPreparation={(event, close, noteId) => renderPreparation("notes", noteId)(event, close)}
        calendars={calendar.calendars} onOpenEvent={(event) => openCalendarView(eventDate(event), event)} onAddNote={(event) => { void openMeetingNote(event); }} /></Suspense></ErrorBoundary> : null}
      {rightWorkspace === "files" ? <ErrorBoundary area="Files" variant="side" resetKey={activeAccountId}><Suspense fallback={null}><FilesWorkspace refreshKey={syncStatus?.lastSuccessfulSync ?? ""} key={activeAccountId ?? "all"} sessions={fileSessions} accountId={activeAccountId} accountIds={accounts.map((account) => account.email)} onOpenThread={jumpToThread} onOpenNote={openNote} onOpenContact={contactCardActions.onOpenContact} onReportSpam={markFileSourceSpam} /></Suspense></ErrorBoundary> : null}
      {rightWorkspace === "contacts" ? <ErrorBoundary area="Contacts" variant="side" resetKey={activeAccountId}><Suspense fallback={null}><ContactsWorkspace key={`${activeAccountId ?? "all"}:${contactAddressBookTarget ?? ""}`} accountId={activeAccountId} onOpenThread={jumpToThread} onOpenNote={openNote} onCompose={(to) => { if (!calendarOnly) setRightWorkspace(null); guardedComposeMailto({ to, cc: "", bcc: "", subject: "", body: "" }); }} onSaved={() => { setNotice({ message: "Contact saved" }); void refreshKeepInTouchCount(); }} initialContactId={contactAddressBookTarget} view={contactsView} onViewChange={setContactsView} onKeepInTouchChanged={() => void refreshKeepInTouchCount()} onOpenAiSettings={() => { setRightWorkspace(null); openSettingsAt("ai"); }} /></Suspense></ErrorBoundary> : null}
      {rightWorkspace === "tasks" ? (
        <ErrorBoundary area="Tasks" variant="side" resetKey={activeAccountId}>
        <TaskSidebar
          key={activeAccountId ?? "all"}
          sessions={taskSessions}
          onAddNote={(task) => { void addTaskNote(task); }}
          ref={taskWorkspaceRef}
          onOpenNote={openNote}
          accountId={activeAccountId}
          accountOptions={taskOwnerIds}
          onOpenThread={jumpToThread}
          onUndoableCompletion={(result) => rememberUndo({
            id: "task.complete", title: "Complete Task", keys: [], group: "Triage",
            enabled: () => true, run: async () => result, undo: undoResult,
          }, result, false)}
          onTasksChanged={() => void refreshTaskIndicators()}
          onDraftFollowUp={(task) => void draftFollowUp(task)}
          refreshKey={taskRevision}
          onCreateTask={createWorkspaceTask}
          onLayoutChange={setTaskLayout}
          onSelectedTaskChange={(task) => {
            setSelectedTaskStatus(task?.status ?? null);
            setSelectedTaskHasThread(Boolean(task?.threadId));
            setSelectedTaskIsNote(Boolean(task?.noteSource));
          }}
        />
        </ErrorBoundary>
      ) : null}

      {correspondence.overlay}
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
            timeZone: availabilityPreferences.timeZone,
            goalId: taskEditor.goalId,
          } : {
            title: taskEditor.initial?.title ?? taskEditor.thread.thread.subject,
            notes: taskEditor.initial?.notes ?? null,
            kind: "action",
            dueKind: "none",
            timeZone: availabilityPreferences.timeZone,
          }}
          sourceSubject={taskEditor.kind === "edit" ? taskEditor.task.subjectSnapshot : taskEditor.kind === "goal" ? null : taskEditor.thread.thread.subject}
          evidence={taskEditor.kind === "proposal" ? taskEditor.proposal.evidence.excerpt : taskEditor.kind === "edit" ? taskEditor.task.evidenceText : taskEditor.kind === "goal" ? null : taskEditor.thread.messages.at(-1)?.bodyText.slice(0, 1000)}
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
      {unsubscribeMessage ? (
        <UnsubscribeConfirm
          message={unsubscribeMessage}
          onClose={() => { setUnsubscribeMessageId(null); setUnsubscribeProposalId(null); }}
          onConfirm={confirmUnsubscribe}
        />
      ) : null}
      {muteTarget ? (
        <MuteSenderDialog
          target={muteTarget.target}
          inboxThreadIds={muteTarget.inboxThreadIds}
          onClose={() => setMuteTarget(null)}
          onMute={(matchKind, matchValue, archiveThreadIds) => muteSender(muteTarget.target, matchKind, matchValue, archiveThreadIds, muteTarget.proposalId)}
        />
      ) : null}
      {splitTarget ? (
        <SenderSplitDialog
          target={splitTarget}
          onClose={() => { setSplitTarget(null); setSplitProposalId(null); }}
          onCreate={async (name, matchKind, matchValue, accountId) => {
            await splitInboxCatalog.create(name, matchKind, matchValue, accountId);
            setSplitTarget(null);
            if (splitProposalId) void resolveInboxProposal(splitProposalId, "accepted");
            setSplitProposalId(null);
            // The new rule takes its matches out of the Inbox now, not at the next sync.
            void loadThreadsRef.current(queryRef.current);
            setNotice({ message: `Created the ${name} split` });
          }}
        />
      ) : null}
      {meetingNoteEvent ? (
        <MeetingNoteDialog event={meetingNoteEvent} ownAddresses={meetingOwnAddresses} onClose={() => setMeetingNoteEvent(null)} onSubmit={addMeeting}
          onOpenNote={(date) => { setMeetingNoteEvent(null); openNote(`daily:${date}`); }} />
      ) : null}
      {addToNoteSource ? (
        <AddToNoteDialog draftAi={aiChatAvailable} thread={addToNoteSource.thread} message={addToNoteSource.message} quote={addToNoteSource.quote} accounts={accounts} ownAddresses={meetingOwnAddresses}
          people={addToNoteParticipants} calendarConnected={calendarConnected} timeZone={availabilityPreferences.timeZone}
          onClose={() => setAddToNoteSource(null)} onSubmit={submitAddToNote} />
      ) : null}
    </main>
    )}
      {paletteOpen ? (
        <CommandPalette
          context={context}
          execute={executeCommand}
          extraCommands={paletteExtraCommands}
          onClose={() => setPaletteOpen(false)}
          searchNotes={mailClient.searchNotes}
          onOpenNote={openNote}
        />
      ) : null}
      {shortcutHelpOpen ? (
        <ShortcutHelp extraCommands={paletteExtraCommands} onClose={() => setShortcutHelpOpen(false)} />
      ) : null}
      {settingsOpen ? (
        <ErrorBoundary area="Settings" variant="floating" onDismiss={() => setSettingsOpen(false)}>
        <Suspense fallback={null}>
          <Settings
            section={settingsSection}
            onSectionChange={setSettingsSection}
            onClose={() => setSettingsOpen(false)}
            preferences={preferences}
            mailAccounts={mailAccountSettings}
            oauthClients={googleOAuthClients}
            organizationSettings={googleOAuthClients.organizationSettings}
            onManageFolders={setFolderAccountId}
            calendarAccounts={calendar}
            splitInboxes={{
              ...splitInboxCatalog,
              relinkLabel: async (id, labelId) => {
                await splitInboxCatalog.relinkLabel(id, labelId);
                await loadThreadsRef.current(queryRef.current);
              },
            }}
            mutedSenders={senderRuleCatalog}
            labelsByAccount={labelsByAccount}
            signatures={signatureLibrary}
            snippets={snippetLibrary}
            syncStatus={syncStatus}
            recoveryStatus={recoveryStatus}
            syncDiagnostics={syncDiagnostics}
            onAiConfigChange={refreshAiAvailability}
            onSettingsImported={async (result) => { await applyImportedSettings(result); await signatureLibrary.refresh(); }}
            onOpenNote={(noteId) => { setSettingsOpen(false); openNote(noteId); }}
          />
        </Suspense>
        </ErrorBoundary>
      ) : null}
      {folderAccountId || labelTargetIds?.length ? (
        <LabelManager
          key={folderAccountId ?? labelTargetAccountId}
          foldersOnly={folderAccountId !== null}
          labels={labelTargetAccountId ? labelsByAccount[labelTargetAccountId] ?? [] : []}
          accountId={labelTargetAccountId}
          nativeLabels={accounts.some((account) => account.email === labelTargetAccountId && account.labelModel === "imapNativeLabels")}
          capabilities={labelCapabilities(
            accounts.find((account) => account.email === labelTargetAccountId)?.labelModel,
          )}
          checkedLabelIds={new Set(
            (labelTargetAccountId ? labelsByAccount[labelTargetAccountId] ?? [] : [])
              .filter((label) =>
                Boolean(labelTargetIds?.length) && labelTargetIds?.every((id) => threads.find((thread) => thread.id === id)?.labels.includes(label.id)),
              )
              .map((label) => label.id),
          )}
          onClose={() => { setLabelTargetIds(null); setFolderAccountId(null); }}
          onCreate={createLabel}
          onDelete={deleteLabel}
          onRename={renameLabel}
          onToggle={(label, value) => {
            executeCommand(labelCommand(label.id, label.name, value));
          }}
        />
      ) : null}
      <EnrollmentRequestNotice
        suppressed={settingsOpen && settingsSection === "replicatedSync"}
        onReview={() => openSettingsAt("replicatedSync")}
      />
      <div className="toast-stack-bottom-left">
        <AvailableAccountsNotice
          accounts={newlyAvailableAccounts}
          suppressed={viewingAccountSettings}
          onReview={() => openSettingsAt("accounts")}
          onDismiss={acknowledgeAvailableAccounts}
        />
        <UpdateNotice />
      </div>
      {notice ? (
        <div className="toast" role="status">
          {notice.message}
          {notice.action ? <button className="btn-link" onClick={notice.action.run}>{notice.action.label}</button> : null}
          {notice.actions?.map((action) => <button key={action.label} type="button" className="btn-link" onClick={action.run}>{action.label}</button>)}
          {notice.undo ? <button className="btn-link" onClick={notice.undo}>Undo</button> : null}
          <button className="btn-icon btn-icon-sm" aria-label="Dismiss" onClick={() => setNotice(null)}><X size={ICON_SIZE.sm} /></button>
        </div>
      ) : null}
      {mcpApprovals.pending[0] ? (
        <McpApprovalSheet
          request={mcpApprovals.pending[0]}
          onDecide={(decision) => {
            const request = mcpApprovals.pending[0];
            const decided = mcpApprovals.decide(request.id, decision);
            if (decision === "edit_in_composer" && request.kind === "send") {
              const draftId = request.metadata?.["draftId"];
              if (typeof draftId === "string" && draftId) {
                void decided.then(() => {
                  draftSelection.open(draftId);
                  correspondence.openDraft({ id: draftId });
                }).catch(() => undefined);
              }
            }
            return decided;
          }}
        />
      ) : null}
      {snoozeTargets ? <SnoozeDialog
        count={snoozeTargets.length}
        initialUntil={snoozeTargets.length === 1 ? snoozeTargets[0].snoozedUntil : undefined}
        onClose={() => setSnoozeTargets(null)}
        onSave={async (until) => {
          const result = await conversationSnooze.snooze(snoozeTargets, until);
          rememberUndo({ id: "thread.snooze", title: "Snooze", keys: [], group: "Triage", enabled: () => true, run: async () => result, undo: undoResult }, result);
        }}
      /> : null}
      {isTabbedMailbox && searchOpen && query.trim() && includeArchived && (remoteSearchState !== "searching" || (!loading && visibleThreads.length > 0)) ? (
        <SearchStatusToast remoteSearchState={remoteSearchState} status={searchStatus} onDismiss={() => setSearchStatus(null)} />
      ) : null}
      {lightboxImageSrc ? (
        <ImageLightbox src={lightboxImageSrc} onClose={() => setLightboxImageSrc(null)} />
      ) : null}
      <RecordingDialogs
        ownAddresses={meetingOwnAddresses}
        onOpenNote={openCapturedNote}
        onAddMeetingNote={(ev) => { void openMeetingNote(ev); }}
        onNotice={setNotice}
      />
    </>
    </RecordingContext.Provider>
    </AccountScopeProvider>
    </AvailabilityProfileChoiceContext.Provider>
  );
}
