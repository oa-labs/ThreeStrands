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
import { parseAddress } from "./emailAddress";
import type { MeetingEntry } from "./noteMeetings";
import { dailyNoteName } from "./noteDates";
import type { ScheduleEvent, ThreadTask } from "./domain";
import { markdownEntityLink, parseNoteReference, noteReferenceHref } from "./noteEntities";
import { NoteBacklinks } from "./NoteEntityContext";
import { useInboxAgents } from "./useInboxAgents";
import { useInboxAssistantActions } from "./useInboxAssistantActions";
import { InboxAssistantBanner } from "./InboxAssistantBanner";
import type { Message, Thread } from "./domain";
import { useSignatures } from "./useSignatures";
import type { FilesWorkspaceSnapshot } from "./FilesWorkspace";
import type { CalendarWorkspaceSnapshot } from "./CalendarWeekView";
import {
  Bot,
  Archive,
  AlarmClock,
  ArrowLeft,
  CalendarDays,
  Command as CommandIcon,
  ContactRound,
  Files,
  Inbox,
  LayoutDashboard,
  ListChecks,
  ListPlus,
  Mail,
  MailCheck,
  MailOpen,
  Moon,
  NotebookPen,
  PanelRightClose,
  PanelRightOpen,
  Pencil,
  RefreshCw,
  RotateCcw,
  Settings as SettingsIcon,
  ShieldAlert,
  ShieldCheck,
  SquareCheckBig,
  Star,
  Sun,
  Tag,
  Trash,
  Unlink,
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
import { AccountScopeChip, AccountScopeProvider } from "./AccountScope";
import { ActionButton, CommandPalette, FiltersButton, HoverTooltip, ShortcutHelp } from "./AppChrome";
import { GettingStartedPanel, useGettingStarted } from "./GettingStarted";
import { FirstRunWelcome } from "./FirstRunWelcome";
import { SampleInbox } from "./SampleInbox";
import { inboxCheckedLabel } from "./inboxZero";
import { InboxZeroSections } from "./InboxZeroSections";
import { SERVER_SEARCHING_COPY } from "./searchStatusCopy";
import { SearchStatusToast } from "./SearchStatusToast";
import type { GettingStartedStepId } from "./gettingStartedSteps";
import { CalendarSidebar } from "./CalendarSidebar";
import { eventDate, startOfLocalDay } from "./calendarTime";
import { chatAttachmentOptions } from "./chatAttachments";
import { STARRED_INBOX_ID } from "./starredInbox";
import { commands, labelCommand, undoResult, type CommandResult, type MailboxKind, type RecordingCommands } from "./commands";
import { FILES_CHANGED } from "./FileStarButton";
import { draftRecipients } from "./composeChecks";
import { ComposeContext, ReplyChecks } from "./ComposeContext";
import { ContactCardContext } from "./ContactCard";
import { meetingAvailabilityProfileId } from "./settings";
import { AvailabilityProfileChoiceContext, type AvailabilityProfileChoice } from "./AvailabilityProfileChoice";
import { SnoozeDialog } from "./SnoozeDialog";
import { useConversationSnooze } from "./useConversationSnooze";
import { ConversationBatchToolbar } from "./ConversationBatchToolbar";
import { ContactMeetings } from "./ContactMeetings";
import { ContextPanel } from "./ContextPanel";
import { focusContextPanel, handleContextPanelKeyDown } from "./contextPanelFocus";
import { SidePanelControls } from "./SidePanel";
import { useEscapeDismiss } from "./useEscapeDismiss";
import { CreateCalendarEventDialog } from "./CreateCalendarEventDialog";
import { mailClient } from "./data/client";
import type { ActionProposal, MeetingProposal, SenderRule } from "./domain";
import { EnrollmentRequestNotice } from "./EnrollmentRequestNotice";
import { AvailableAccountsNotice } from "./AvailableAccountsNotice";
import { errorMessage, logBackgroundFailure } from "./errors";
import { FolderSwitcher } from "./FolderSwitcher";
import { ICON_SIZE } from "./iconSizes";
import { ImageLightbox } from "./ImageLightbox";
import { LabelManager } from "./LabelManager";
import { conversationLabelGroups, formatLabelName, labelCapabilities } from "./labels";
import { MeetingProposalDialog } from "./MeetingProposalDialog";
import { MessageCard } from "./MessageCard";
import { OpenedCalendarDialog } from "./OpenedCalendarDialog";
import { PanelResizeHandle, useInboxWidth } from "./PanelResizeHandle";
import { messagesWithQueuedReplies, queuedMessage } from "./queuedReplies";
import { AvailabilitySection, focusAvailabilitySection } from "./RecipientSections";
import { ensureMeetingSession, readSchedulingSession, seedFromChat, startSchedulingSession, threadSessionKey, useSchedulingSession } from "./schedulingSession";
import { offersFindTimes, suggestedSearch } from "./scheduling";
import { recordRecentSearch } from "./recentSearches";
import { MailSearch } from "./MailSearch";
import type { SavedSearch } from "./savedSearches";
import { isSavedSearchView, mailViewMatchesAccount } from "./mailViews";
import { useSavedSearchCounts } from "./useSavedSearchCounts";
import { readSelectedAccountId, readSelectedMailboxForAccount } from "./settings";
import type { SettingsSection } from "./settingsPanelTypes";
import { readSettingsSection, saveSettingsSection } from "./settingsNavigation";
import { TaskEditorDialog } from "./TaskEditorDialog";
import { TaskSidebar, type TaskWorkspaceSnapshot } from "./TaskSidebar";
import { conversationPeople, THREAD_ASSIST_ID, THREAD_SUGGESTIONS_ID, ThreadAssist } from "./ThreadAssist";
import { latestInvitationMessage } from "./calendarInvitations";
import { useInvitationEvent } from "./useInvitationEvent";
import { InvitationDay } from "./InvitationDay";
import { sharedChatAttachments, ThreadChat } from "./ThreadChat";
import { chatAnswerNoteTitle } from "./chatAnswerNote";
import { ThreadList, ThreadRow } from "./ThreadList";
import { ThreadTasks } from "./ThreadTasks";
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
import { ThreadDrafts, threadDrafts } from "./ThreadDrafts";
import { OutboxDetail, OutboxList, useCorrespondence } from "./useCorrespondence";
import { DraftsList, useDraftSelection } from "./DraftsList";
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
import { MAIL_SIDE_PANEL_ID, useWorkspaces } from "./useWorkspaces";
import { ErrorBoundary } from "./ErrorBoundary";
import { formatShortcut } from "./shortcutLabels";
import { plural } from "./plural";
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

// An Outbox message is shown alone and expanded: it has no conversation to
// activate, collapse, scroll through, or reply within.
const ignoreOutboxMessageEvent = () => {};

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
    inboxOnly, setInboxOnly, remoteSearchState, searchStatus, setSearchStatus, hasMoreResults, loading,
    mailboxError, loadingMoreState,
    loadThreads, loadThreadsRef, loadMoreResults, topUpThreads, contextOpenedThreadRef,
  } = mailboxThreads;
  const selection = useThreadSelection({ threads, selectedId, setSelectedId, query, includeArchived, contextOpenedThreadRef, activeMessageFilters, setActiveMessageFilters });
  const {
    checkedIds, setCheckedIds, selectedThreadRowRef, selectAllRef,
    toggleMessageFilter, clearMessageFilters, visibleThreads, selected, selectThread, applyThreadSelectionGesture,
    toggleChecked,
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
    summaryPending, summaryError, runBrief, actionProposals, actionProposalSource,
    actionAnalysisLoading, actionAnalysisError, actionAnalysisRequested, offeredTimes, offeredTimesError, proactivePending,
    actionHiddenCount, actionExtraCount, chatByThread, chatPendingThreads, chatFailures, chatFocusRequest, askThread,
    focusThreadChat, updateActionProposal, removeActionProposal, discardActionProposal,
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
  const {
    selectAdjacentMessage, activateMessage, toggleMessage, showMessage, showMessageLink, linkReveal, registerMessageNode,
    respondToMessage,
    editMessageAsNew,
  } = useReaderActions({ reader, displayedMessages, visibleDetail, selected, correspondence, jumpToThread, mailbox, includeArchived, recordTriageEvent });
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
      {mailInView && !showSampleInbox ? <>
      <section id="inbox-panel" className="thread-column" aria-label="Inbox">
        <PanelResizeHandle {...inboxSize} label="Resize Inbox" controlsId="inbox-panel" title="Drag to resize inbox. Use arrow keys to adjust; double-click to reset." />
        <ErrorBoundary area="the inbox" resetKey={`${activeAccountId ?? "all"}:${mailbox}`}>
        <header className="thread-header">
          {mailbox === "drafts" && draftSelection.checkedIds.size > 0 ? (
            <div className="batch-toolbar" role="toolbar" aria-label="Batch actions">
              <label className="select-all">
                <input
                  type="checkbox"
                  ref={(input) => {
                    if (input) input.indeterminate = draftSelection.checkedIds.size < correspondence.drafts.length;
                  }}
                  checked={draftSelection.checkedIds.size === correspondence.drafts.length}
                  aria-label="Select All Drafts" title={`Select all drafts (${formatShortcut("Mod+a")})`} aria-keyshortcuts="Meta+A Control+A"
                  onChange={(event) => event.target.checked ? draftSelection.selectAll() : draftSelection.clear()}
                />
              </label>
              <span className="batch-count">{draftSelection.checkedIds.size} selected</span>
              <div className="batch-actions" style={{ "--batch-columns": 2 } as CSSProperties}>
                <HoverTooltip label="Discard" placement="bottom">
                  <ActionButton label="Discard" onClick={() => {
                    const ids = [...draftSelection.checkedIds];
                    draftSelection.clear();
                    void discardWithUndo(() => correspondence.discardListedDrafts(ids), (count) => count === 1 ? "Draft discarded" : `${count} drafts discarded`);
                  }}>
                    <Trash size={ICON_SIZE.md} />
                  </ActionButton>
                </HoverTooltip>
                <HoverTooltip label="Clear selection" placement="bottom" shortcut="Escape">
                  <button
                    className="btn-icon"
                    aria-label={`Clear Selection (${formatShortcut("Escape")})`} title={`Clear selection (${formatShortcut("Escape")})`} aria-keyshortcuts="Escape"
                    onClick={draftSelection.clear}
                  >
                    <X size={ICON_SIZE.lg} />
                  </button>
                </HoverTooltip>
              </div>
            </div>
          ) : mailbox === "outbox" && outboxChecks.checkedIds.size > 0 ? (
            <div className="batch-toolbar" role="toolbar" aria-label="Batch actions">
              <label className="select-all">
                <input
                  type="checkbox"
                  ref={(input) => {
                    if (input) input.indeterminate = outboxChecks.checkedIds.size < checkableOutbox.length;
                  }}
                  checked={outboxChecks.checkedIds.size === checkableOutbox.length}
                  aria-label="Select All Messages" title={`Select all messages you can act on (${formatShortcut("Mod+a")})`} aria-keyshortcuts="Meta+A Control+A"
                  onChange={(event) => event.target.checked ? outboxChecks.selectAll() : outboxChecks.clear()}
                />
              </label>
              <span className="batch-count">{outboxChecks.checkedIds.size} selected</span>
              <div className="batch-actions" style={{ "--batch-columns": 3 } as CSSProperties}>
                <HoverTooltip label={returnableSends.length ? `Return ${returnableSends.length} to Drafts` : "Nothing selected can return to Drafts"} placement="bottom">
                  <ActionButton
                    label={`Return ${returnableSends.length} to Drafts`}
                    disabled={returnableSends.length === 0}
                    onClick={() => {
                      const ids = returnableSends;
                      outboxChecks.clear();
                      void correspondence.returnSendsToDrafts(ids);
                    }}
                  >
                    <RotateCcw size={ICON_SIZE.md} />
                  </ActionButton>
                </HoverTooltip>
                <HoverTooltip label={discardableSends.length ? `Discard ${discardableSends.length} failed messages` : "Only failed messages can be discarded"} placement="bottom">
                  <ActionButton
                    label={`Discard ${discardableSends.length} Failed Messages`}
                    disabled={discardableSends.length === 0}
                    onClick={() => {
                      const ids = discardableSends;
                      outboxChecks.clear();
                      void discardWithUndo(() => correspondence.discardFailedSends(ids), (count) => count === 1 ? "Failed message discarded" : `${count} failed messages discarded`);
                    }}
                  >
                    <Trash size={ICON_SIZE.md} />
                  </ActionButton>
                </HoverTooltip>
                <HoverTooltip label="Clear selection" placement="bottom" shortcut="Escape">
                  <button
                    className="btn-icon"
                    aria-label={`Clear Selection (${formatShortcut("Escape")})`} title={`Clear selection (${formatShortcut("Escape")})`} aria-keyshortcuts="Escape"
                    onClick={outboxChecks.clear}
                  >
                    <X size={ICON_SIZE.lg} />
                  </button>
                </HoverTooltip>
              </div>
            </div>
          ) : isThreadMailbox && checkedIds.size > 0 ? (
            <ConversationBatchToolbar
              inTrash={mailbox === "trash"}
              inSpam={context.selectedSpam}
              selectedCount={checkedIds.size}
              allVisibleChecked={visibleThreads.length > 0 && visibleThreads.every((thread) => checkedIds.has(thread.id))}
              allStarred={allSelectedThreadsStarred}
              selectAllRef={selectAllRef}
              onSelectAll={() => context.selectAllConversations?.()}
              onClearSelection={() => setCheckedIds(new Set())}
              onSnooze={() => executeById("thread.snooze")}
              onReturnToInbox={mailbox === "snoozed" ? () => executeById("thread.returnSnoozed") : undefined}
              onRun={runOnSelection}
              onLabels={() => setLabelTargetIds([...checkedIds])}
            />
          ) : (
            <>
              <div className="thread-header-title">
                <div className="mailbox-heading">
                  <div className="mailbox-heading-context">
                    <FolderSwitcher
                      selected={isTabbedMailbox ? "inbox" : mailbox}
                      inboxUnreadCount={mailboxUnreadCounts.inbox}
                      draftCount={correspondence.draftCount}
                      outboxCount={correspondence.outboxCount}
                      onSelect={(folder) => {
                        // A pointer choice in the menu is explicit, so it works
                        // while a draft is open; the composer saves on the way out.
                        if (folder === "inbox") context.openInbox();
                        else if (folder === "allMail") context.openAllMail();
                        else if (folder === "sent") context.openSent();
                        else if (folder === "drafts") context.openDrafts();
                        else if (folder === "outbox") context.openOutbox();
                        else context.openTrash();
                      }}
                    />
                    {accounts.length > 1 ? <AccountScopeChip accountId={activeAccountId} /> : null}
                  </div>
                  <div className="mailbox-title-row">
                    <h1>
                      {mailbox === "drafts"
                        ? plural(correspondence.drafts.length, "draft")
                        : mailbox === "outbox"
                          ? `${outboxSelection.entries.length} outgoing`
                          : plural(visibleThreads.length, "conversation")}
                    </h1>
                    {isThreadMailbox ? (
                      <div className="mailbox-header-actions">
                        {isTabbedMailbox ? (
                          <HoverTooltip label="Add split inbox" placement="bottom">
                            <button type="button" className="btn-icon" aria-label="Add Split Inbox" onClick={() => openSettingsAt("splitInboxes")}>
                              <ListPlus size={ICON_SIZE.lg} />
                            </button>
                          </HoverTooltip>
                        ) : null}
                        <FiltersButton activeFilters={activeMessageFilters} onToggleFilter={toggleMessageFilter} />
                      </div>
                    ) : null}
                  </div>
                  {/* One tab is not a choice, so Main appears only beside at least one split. */}
                  {isTabbedMailbox && accountSplitInboxes.length > 0 ? (
                    <div className="mailbox-tabs">
                      <div className="mailbox-tab-list" role="tablist" aria-label="Mailbox views">
                        <button
                          type="button"
                          role="tab"
                          aria-label="Main"
                          aria-description={mailboxCountsLoaded ? plural(mailboxUnreadCounts.inboxTotal, "conversation") : undefined}
                          aria-selected={mailbox === "inbox"}
                          className={`mailbox-tab ${mailbox === "inbox" ? "active" : ""}`}
                          onClick={() => context.openInbox()}
                        >
                          Main{mailboxCountsLoaded && ` · ${mailboxUnreadCounts.inboxTotal}`}
                        </button>
                        {accountSplitInboxes.map((splitInbox) => {
                          const isStarred = splitInbox.id === STARRED_INBOX_ID;
                          const isSavedSearch = "savedSearch" in splitInbox;
                          const count = isSavedSearch
                            ? savedSearchCounts?.[splitInbox.id]
                            : mailboxCountsLoaded
                              ? isStarred ? mailboxUnreadCounts.starred ?? 0 : mailboxUnreadCounts.splitTotals[splitInbox.id] ?? 0
                              : undefined;
                          const active = mailbox === "split" && activeSplitInboxId === splitInbox.id;
                          return (
                            <button
                              key={splitInbox.id}
                              type="button"
                              role="tab"
                              aria-label={splitInbox.name}
                              aria-description={count === undefined ? undefined : plural(count, "conversation")}
                              title={isSavedSearch ? "Saved Search — does not route mail out of Main" : undefined}
                              aria-selected={active}
                              className={`mailbox-tab ${active ? "active" : ""}`}
                              onClick={() => {
                                if (isSavedSearch) restoreSavedSearch(splitInbox.savedSearch);
                                context.openSplitInbox(splitInbox.id);
                              }}
                            >
                              {isStarred && "★ "}{splitInbox.name}{count !== undefined && ` · ${count}`}
                            </button>
                          );
                        })}
                      </div>
                    </div>
                  ) : null}
                </div>
              </div>
            </>
          )}
        </header>
        {isTabbedMailbox && searchOpen ? (
          <div className="list-toolbar">
            <MailSearch
              accounts={accounts}
              accountId={activeAccountId}
              activeFilters={activeMessageFilters}
              onCreateSearch={splitInboxCatalog.createSearch}
              inputRef={searchRef}
              query={query}
              onCommit={commitMailSearch}
              onInput={clearContextOpenedThread}
              onEscape={closeSearch}
              inboxOnly={inboxOnly}
              onToggleInboxOnly={toggleInboxOnly}
              labels={searchLabelNames}
              loadContacts={loadSearchSuggestionContacts}
            />
          </div>
        ) : null}
        <ThreadList onRefresh={accounts.length ? refreshMailbox : undefined} role={isThreadMailbox || mailbox === "outbox" || mailbox === "drafts" ? "listbox" : "list"} aria-label={mailboxTitle}>
          {mailbox === "drafts" ? (<>
            <DraftsList
              drafts={correspondence.drafts}
              openId={correspondence.activeDraft?.id ?? null}
              checkedIds={draftSelection.checkedIds}
              showAccount={accounts.length > 1}
              accountColors={accountColors}
              onOpen={(draft) => { draftSelection.open(draft.id); correspondence.openDraft(draft); }}
              onDiscard={(draft) => void discardWithUndo(() => correspondence.discardListedDraft(draft), () => "Draft discarded")}
              onToggleCheck={draftSelection.toggle}
              onSelectionGesture={draftSelection.applyGesture}
            />
          </>
          ) : mailbox === "outbox" ? (<>
            <OutboxList
              entries={outboxSelection.entries}
              selectedKey={outboxSelection.selectedEntry?.key ?? null}
              clock={correspondence.clock}
              onSelect={(key) => { outboxChecks.open(key); outboxSelection.select(key); }}
              selectedRowRef={outboxSelection.selectedRowRef}
              checkedKeys={outboxChecks.checkedIds}
              onToggleCheck={outboxChecks.toggle}
              onSelectionGesture={outboxChecks.applyGesture}
            />
          </>
          ) : (
            <>
          {/* Calendar-only: the reader asks for a mail account, once, as it announces inbox zero. */}
          {!calendarOnly && loading ? <p className="empty" role="status">{query.trim() ? "Searching mail…" : "Loading inbox…"}</p> : null}
          {!calendarOnly && mailboxError ? <p className="empty mailbox-error" role="alert">{mailboxError}</p> : null}
          {!calendarOnly && !loading && !mailboxError && !inboxZero && visibleThreads.length === 0 ? (
            remoteSearchState === "searching" && query.trim() ? (
              <p className="empty" role="status">{SERVER_SEARCHING_COPY}</p>
            ) : activeMessageFilters.size > 0 ? (
              <div className="empty">
                <p>{query.trim() ? "No conversations match your search and filters." : "No conversations match the selected filters."}</p>
                <button type="button" className="btn" onClick={clearMessageFilters}>Clear Filters</button>
              </div>
            ) : (
              <p className="empty">{query.trim() ? "No conversations match your search." : mailbox === "trash" ? "No trashed messages." : mailbox === "sent" ? "No sent messages." : mailbox === "split" ? `No conversations in ${mailboxTitle}.` : "No conversations."}</p>
            )
          ) : null}
          {visibleThreads.map((thread) => (
            <ThreadRow
              key={thread.id}
              thread={thread}
              selected={thread.id === selectedId}
              checked={checkedIds.has(thread.id)}
              showAccount={accounts.length > 1}
              accountColor={accountColors.get(thread.accountId)}
              onSelect={selectThreadFromList}
              onToggleCheck={toggleChecked}
              onSelectionGesture={applyThreadSelectionGesture}
              rowRef={thread.id === selectedId ? selectedThreadRowRef : undefined}
              hasTask={openTaskThreadIds.has(thread.id)}
              showLocation={isTabbedMailbox && includeArchived}
              ownAddresses={ownAddressList}
            />
          ))}
          {!loading && hasMoreResults && visibleThreads.length > 0 ? (
            <button className="btn load-more" onClick={() => void loadMoreResults()} disabled={loadingMoreState}>
              {loadingMoreState ? "Loading…" : "Load More Results"}
            </button>
          ) : null}
            </>
          )}
        </ThreadList>
        </ErrorBoundary>
      </section>

      <section className="reader" aria-label="Conversation">
        <ErrorBoundary area="this conversation" resetKey={`${mailbox}:${selectedId ?? ""}:${correspondence.activeDraft?.id ?? ""}`}>
        {visibleDetail && (!correspondence.activeDraft || composerBelongsToVisibleThread) ? (
          <>
            <header className="reader-header">
              <div>
                {returnStep ? (
                  <HoverTooltip label={`Back to ${returnStep.origin.label}`} shortcut="Escape" placement="bottom">
                    <button type="button" className="btn-link reader-back" onClick={() => executeById("navigation.back")}>
                      <ArrowLeft size={ICON_SIZE.sm} aria-hidden="true" />
                      <span className="reader-back-label">Back to {returnStep.origin.label}</span>
                    </button>
                  </HoverTooltip>
                ) : null}
                {correspondence.parkedDraft ? (
                  <HoverTooltip label="Return to Draft" shortcut="g then c" placement="bottom">
                    <button type="button" className="btn-link reader-back" onClick={() => executeById("draft.resume")}>
                      <Pencil size={ICON_SIZE.sm} aria-hidden="true" />
                      <span className="reader-back-label">Return to Draft: {correspondence.parkedDraft.subject || "(no subject)"}</span>
                    </button>
                  </HoverTooltip>
                ) : null}
                {accounts.length > 1 && visibleDetail.thread.accountId !== "default" ? (
                  <span className="reader-account-scope">{visibleDetail.thread.accountId}</span>
                ) : null}
                {conversationSystemLabels.length > 0 ? (
                  <span className="eyebrow">{conversationSystemLabels.join(" · ")}</span>
                ) : null}
                <div className="subject-row">
                  <h2>{visibleDetail.thread.subject}</h2>
                  {conversationUserLabels.length > 0 ? (
                    <span className="user-label-badges">
                      {conversationUserLabels.map((label) => (
                        <span key={label.id} className="user-label-badge">{formatLabelName(label)}</span>
                      ))}
                    </span>
                  ) : null}
                </div>
              </div>
              <div className="reader-actions">
                <span onPointerDownCapture={() => { captureSelectionRef.current = snapshotMessageSelection(); }}
                  onPointerCancel={() => { captureSelectionRef.current = undefined; }}
                  onKeyDownCapture={() => { captureSelectionRef.current = undefined; }}>
                  <HoverTooltip label="Add to Note…" shortcut="w" placement="bottom">
                    <ActionButton label="Add to Note…" shortcut="w" onClick={() => {
                      const selection = captureSelectionRef.current;
                      captureSelectionRef.current = undefined;
                      openAddToNote(selection);
                    }}>
                      <NotebookPen size={ICON_SIZE.lg} aria-hidden="true" />
                    </ActionButton>
                  </HoverTooltip>
                </span>
                <HoverTooltip label={selected?.starred ? "Unstar" : "Star"} shortcut="s" placement="bottom">
                  <ActionButton
                    label={selected?.starred ? "Unstar" : "Star"}
                    shortcut="s"
                    onClick={() => executeById("thread.star")}
                  >
                    <Star size={ICON_SIZE.lg} fill={selected?.starred ? "currentColor" : "none"} />
                  </ActionButton>
                </HoverTooltip>
                <HoverTooltip
                  label={selected?.unread ? "Mark read" : "Mark unread"}
                  shortcut="u"
                  placement="bottom"
                >
                  <ActionButton
                    label={selected?.unread ? "Mark Read" : "Mark Unread"}
                    shortcut="u"
                    onClick={() => executeById("thread.read")}
                  >
                    {selected?.unread ? <MailOpen size={ICON_SIZE.lg} /> : <Mail size={ICON_SIZE.lg} />}
                  </ActionButton>
                </HoverTooltip>
                {canUnsubscribe ? (
                  <HoverTooltip label="Unsubscribe" shortcut="Mod+u" placement="bottom">
                    <ActionButton label="Unsubscribe" shortcut="Mod+u" onClick={() => executeById("thread.unsubscribe")}>
                      <Unlink size={ICON_SIZE.lg} />
                    </ActionButton>
                  </HoverTooltip>
                ) : null}
                <HoverTooltip label="Manage Labels" shortcut="l" placement="bottom">
                  <ActionButton label="Labels" shortcut="l" onClick={() => executeById("labels.open")}>
                    <Tag size={ICON_SIZE.lg} />
                  </ActionButton>
                </HoverTooltip>
                {mailbox !== "trash" ? <HoverTooltip label={selected?.snoozedUntil ? "Reschedule Snooze" : "Snooze"} shortcut="h" placement="bottom">
                  <ActionButton label={selected?.snoozedUntil ? "Reschedule Snooze" : "Snooze"} shortcut="h" onClick={() => executeById("thread.snooze")}><AlarmClock size={ICON_SIZE.lg} /></ActionButton>
                </HoverTooltip> : null}
                {mailbox === "snoozed" ? <HoverTooltip label="Return to Inbox" placement="bottom"><ActionButton label="Return to Inbox" onClick={() => executeById("thread.returnSnoozed")}><Inbox size={ICON_SIZE.lg} /></ActionButton></HoverTooltip> : null}
                {mailbox === "trash" || mailbox === "snoozed" ? null : selected?.archived ? (
                  <HoverTooltip label="Mark not done" shortcut="Shift+e" placement="bottom">
                    <ActionButton label="Mark Not Done" shortcut="Shift+e" onClick={() => executeById("thread.unarchive")}>
                      <Inbox size={ICON_SIZE.lg} />
                    </ActionButton>
                  </HoverTooltip>
                ) : (
                  <HoverTooltip label="Archive" shortcut="e" placement="bottom">
                    <ActionButton label="Archive" shortcut="e" onClick={() => executeById("thread.archive")}>
                      <Archive size={ICON_SIZE.lg} />
                    </ActionButton>
                  </HoverTooltip>
                )}
                {mailbox === "trash" ? (
                  <HoverTooltip label="Restore" placement="bottom">
                    <ActionButton label="Restore" onClick={() => executeById("thread.untrash")}>
                      <RotateCcw size={ICON_SIZE.lg} />
                    </ActionButton>
                  </HoverTooltip>
                ) : (
                  <HoverTooltip label="Trash" shortcut="#" placement="bottom">
                    <ActionButton label="Trash" shortcut="#" onClick={() => executeById("thread.trash")}>
                      <Trash size={ICON_SIZE.lg} />
                    </ActionButton>
                  </HoverTooltip>
                )}
                {context.selectedSpam ? (
                  <HoverTooltip label="Not spam" shortcut="!" placement="bottom">
                    <ActionButton label="Not Spam" shortcut="!" onClick={() => executeById("thread.notSpam")}>
                      <ShieldCheck size={ICON_SIZE.lg} />
                    </ActionButton>
                  </HoverTooltip>
                ) : (
                  <HoverTooltip label="Mark spam" shortcut="!" placement="bottom">
                    <ActionButton label="Mark Spam" shortcut="!" onClick={() => executeById("thread.spam")}>
                      <ShieldAlert size={ICON_SIZE.lg} />
                    </ActionButton>
                  </HoverTooltip>
                )}
                {narrowLayout ? (
                  <HoverTooltip label={`Show ${scheduleShown ? "schedule" : "context"}`} placement="bottom">
                    <ActionButton label={`Show ${scheduleShown ? "Schedule" : "Context"}`} expanded={sideDrawerOpen} onClick={openSideDrawer}>
                      <PanelRightOpen size={ICON_SIZE.lg} />
                    </ActionButton>
                  </HoverTooltip>
                ) : null}
              </div>
            </header>
          </>
        ) : null}
        {/* Keep one message-stack host while a draft is active. A sync can
            change whether a reply still belongs to the visible conversation;
            moving the composer between separate branches would remount its
            browser-owned contenteditable DOM and erase unsaved keystrokes. */}
        {correspondence.activeDraft || visibleDetail ? (
          <ContactCardContext.Provider value={contactCardActions}>
          <div
            className={`message-stack${correspondence.activeDraft && !composerBelongsToVisibleThread ? " draft-message-stack" : ""}`}
            ref={visibleDetail && (!correspondence.activeDraft || composerBelongsToVisibleThread) ? reader.attachMessageStack : undefined}
          >
            {visibleDetail && (!correspondence.activeDraft || composerBelongsToVisibleThread) ? displayedMessages.map((message, index) => {
                const isLatest = index === displayedMessages.length - 1;
                const outcome = readerBodyOutcomes.get(message.id);
                return (
                  <MessageCard
                    key={message.id}
                    message={message}
                    bodyError={outcome && "error" in outcome ? outcome.error : undefined}
                    onRetryBody={retryReaderBody}
                    invitationActions={message.id === invitationMessage?.id ? {
                      calendarConnected,
                      preferences: threadAvailability,
                      threadId: visibleDetail.thread.id,
                      onOpenCalendarSettings: () => openSettingsAt("calendarAccounts"),
                    } : undefined}
                    index={index}
                    isLatest={isLatest}
                    isExpanded={messageExpansionOverrides.get(message.id) ?? (isLatest || message.unread)}
                    quoteExpanded={reader.presentationReady && reader.expandedQuoteMessageIds.has(message.id)}
                    onQuoteExpandedChange={reader.setQuoteExpanded}
                    isActive={(activeMessageId ?? latestDisplayedMessageId) === message.id}
                    accounts={accounts}
                    queuedItem={message.id.startsWith("outbox-")
                      ? correspondence.outbox.find((item) => `outbox-${item.id}` === message.id)
                      : undefined}
                    loadRemoteImages={loadRemoteImages}
                    theme={effectiveThemeValue}
                    fontScale={fontScale / 100}
                    fontFamily={fontFamily}
                    emailZoom={emailZoom}
                    emailMinimumFontSize={emailMinimumFontSize}
                    emailTextColors={emailTextColors}
                    threadText={displayedThreadText}
                    onActivate={activateMessage}
                    onToggle={toggleMessage}
                    onRespond={respondToMessage}
                    onEditAsNew={editMessageAsNew}
                    onRegisterNode={registerMessageNode}
                    onImageClick={setLightboxImageSrc}
                    onNotice={showNoticeMessage}
                    onOpenPublishingSettings={() => openSettingsAt("notes")}
                    revealLink={linkReveal?.messageId === message.id ? linkReveal.reveal : null}
                    subject={visibleDetail.thread.subject}
                    bulk={visibleBulk}
                    onShowLink={showTrustLink}
                    onMarkSpam={markShownThreadSpam}
                    inSpam={visibleDetail.thread.labels.includes("SPAM")}
                    onNotSpam={notSpamShownThread}
                  />
                );
            }) : null}
            {visibleDetail && !correspondence.activeDraft ? (
              <ThreadDrafts drafts={threadDrafts(correspondence.drafts, visibleDetail.thread)} onOpen={correspondence.openDraft} />
            ) : null}
            {correspondence.renderComposer(context.canSendAndMarkDone ? context.sendAndMarkDone : undefined, {
              enabled: aiDraftFeatureEnabled, available: aiDraftAvailable, onOpenSettings: () => openSettingsAt("ai"),
              onOpenWritingProfile: () => openSettingsAt("writingProfile"),
            })}
          </div>
          </ContactCardContext.Provider>
        ) : mailbox === "outbox" && outboxSelection.selectedEntry ? (
          <OutboxDetail
            key={outboxSelection.selectedEntry.key}
            entry={outboxSelection.selectedEntry}
            clock={correspondence.clock}
            onUndo={correspondence.undoSendItem}
            onRestore={correspondence.restoreFailedSend}
            onReconcile={correspondence.reconcileSend}
            onEditAsNew={correspondence.context.editAsNew}
            pendingActions={correspondence.pendingOutboxActions}
            onChanged={correspondence.refresh}
          >
            {correspondence.outboxDetailError ? <p role="alert">{correspondence.outboxDetailError} <button type="button" className="btn btn-sm" onClick={correspondence.retryOutboxDetails}>Try Again</button></p> : correspondence.outboxDetailsLoading ? <p role="status">Loading outgoing message…</p> : null}
            {selectedOutboxItem && selectedOutboxMessage ? (
              <ContactCardContext.Provider value={contactCardActions}>
                <div className="message-stack">
                  <MessageCard
                    message={selectedOutboxMessage}
                    index={0}
                    isLatest
                    isExpanded
                    isActive
                    accounts={accounts}
                    queuedItem={selectedOutboxItem}
                    loadRemoteImages={loadRemoteImages}
                    theme={effectiveThemeValue}
                    fontScale={fontScale / 100}
                    fontFamily={fontFamily}
                    emailZoom={emailZoom}
                    emailMinimumFontSize={emailMinimumFontSize}
                    emailTextColors={emailTextColors}
                    onActivate={ignoreOutboxMessageEvent}
                    onToggle={ignoreOutboxMessageEvent}
                    onRegisterNode={ignoreOutboxMessageEvent}
                    onImageClick={setLightboxImageSrc}
                    onNotice={showNoticeMessage}
                    onOpenPublishingSettings={() => openSettingsAt("notes")}
                  />
                </div>
              </ContactCardContext.Provider>
            ) : null}
          </OutboxDetail>
        ) : calendarOnly ? (
          <div className="reader-empty">
            <Mail size={ICON_SIZE.display} />
            <p>Connect a mail account to see your mail here.</p>
            <button type="button" className="btn" onClick={() => openSettingsAt("accounts")}>Add Mail Account</button>
          </div>
        ) : detailLoading ? (
          <div className="reader-empty" role="status">
            <p>Loading conversation…</p>
          </div>
        ) : inboxZero ? (
          <div className="reader-empty inbox-zero">
            <MailCheck size={ICON_SIZE.display} />
            <p className="inbox-zero-title">Inbox zero</p>
            {inboxChecked ? <p className="inbox-zero-checked">{inboxChecked.text}</p> : null}
            {inboxChecked?.needsReconnect ? (
              <button type="button" className="btn" onClick={() => openSettingsAt("accounts")}>Open Mail Accounts</button>
            ) : null}
          </div>
        ) : isThreadMailbox && !loading && visibleThreads.length === 0 ? (
          // Nothing to select, so the reader gives no instruction to select.
          <div className="reader-empty" />
        ) : (
          <div className="reader-empty">
            <Mail size={ICON_SIZE.display} />
            <p>
              {mailbox === "drafts"
                ? "Select a draft to open it for editing"
                : mailbox === "outbox"
                  ? "No outgoing messages"
                  : "Select a conversation"}
            </p>
          </div>
        )}
        </ErrorBoundary>
      </section>
      </> : null}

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
      {mailInView && !showSampleInbox && !narrowLayout ? <SidePanelControls panel={mailPanel} label={scheduleShown ? "Schedule" : "Context"} controlsId={MAIL_SIDE_PANEL_ID} /> : null}
      {sideDrawerShown && !showSampleInbox ? (
        <HoverTooltip label={`Hide ${scheduleShown ? "schedule" : "context"}`} shortcut="Escape" placement="bottom">
          <button type="button" className="btn-icon side-drawer-close" aria-label={`Hide ${scheduleShown ? "Schedule" : "Context"}`} onClick={() => setSideDrawerOpen(false)}>
            <PanelRightClose size={ICON_SIZE.lg} />
          </button>
        </HoverTooltip>
      ) : null}
      {mailInView && !showSampleInbox && scheduleShown ? (
        <ErrorBoundary area="the calendar" variant="side">
        <CalendarSidebar
          key={calendarSidebarStart?.key ?? 0}
          initialDate={calendarSidebarStart?.date}
          onClose={() => setSideColumn("context")}
          calendarScope={{ accounts: calendar.accounts, calendars: calendar.calendars, onToggle: toggleCalendar }}
          onOpenSettings={() => {
            setSideColumn("context");
            openSettingsAt("calendarAccounts");
          }}
        />
        </ErrorBoundary>
      ) : null}
      {mailInView && !showSampleInbox && !scheduleShown && composingApart && correspondence.liveDraft ? (
        <ErrorBoundary area="this draft's context" variant="side" resetKey={correspondence.liveDraft.id}>
        <AvailabilityProfileChoiceContext.Provider value={profileChoice(`draft:${correspondence.liveDraft.id}`, "message", correspondence.liveDraft.account)}>
        <ComposeContext
          key={correspondence.liveDraft.id}
          draft={correspondence.liveDraft}
          accounts={accounts}
          onKeyDown={contextPanelKeyDown}
          calendarConnected={calendarConnected}
          findTimesAi={aiDraftAvailable}
          preferences={availabilityFor(correspondence.liveDraft.account, chosenProfiles[`draft:${correspondence.liveDraft.id}`])}
          taskRefreshKey={taskRevision}
          onAttach={correspondence.context.attachFiles}
          onReplaceRecipient={correspondence.replaceDraftRecipient}
          onSwitchAccount={correspondence.switchDraftAccount}
          onMoveToBcc={correspondence.moveDraftRecipientsToBcc}
          onInsertTimes={draftAvailabilityReply}
          onOpenCalendarSettings={() => openSettingsAt("calendarAccounts")}
          onOpenEvent={(event) => openCalendarAt(eventDate(event))}
          onOpenThread={openThreadFromDraft}
          onShowMessage={(threadId) => openThreadFromDraft(threadId)}
          onEditTask={(task) => setTaskEditor({ kind: "edit", task })}
          onDraftFollowUp={(task) => void draftFollowUp(task)}
          onTasksChanged={() => { setTaskRevision((current) => current + 1); void refreshTaskIndicators(); }}
        />
        </AvailabilityProfileChoiceContext.Provider>
        </ErrorBoundary>
      ) : null}
      {mailInView && !showSampleInbox && !scheduleShown && !composingApart ? (
        <ErrorBoundary area="the context panel" variant="side" resetKey={selectedId}>
        <ContextPanel
          hasProposedTimes={Boolean(offeredTimes?.times.length || offeredTimesError || threadSession)}
          detail={visibleDetail}
          onboarding={gettingStartedInlineInContext ? renderGettingStartedPanel(threads.length > 0) : null}
          idle={inboxZero ? (
            <InboxZeroSections onOpenToday={() => executeById("view.today")} />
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
          onKeyDown={contextPanelKeyDown}
          sender={senderActions}
          onOpenThread={jumpToThread}
          onOpenContact={(id) => navigateFromSidebar(() => contactCardActions.onOpenContact(id))}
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
              onOpenCalendarSettings={() => openSettingsAt("calendarAccounts")}
            />
          ) : null}
          actions={visibleDetail && inboxAgents.proposalsForThread(visibleDetail.thread.id).length > 0 ? (
            <InboxAssistantBanner
              proposals={inboxAgents.proposalsForThread(visibleDetail.thread.id)}
              busy={inboxAgents.busy}
              onArchive={assistantActions.archiveProposal}
              onSaveToNoteAndArchive={assistantActions.saveProposalToNoteAndArchive}
              onCreateTask={assistantActions.createTaskFromProposal}
              onReopenTask={assistantActions.reopenAssistantTask}
              onReviewDraft={assistantActions.reviewProposalDraft}
              onOpenEvidenceThread={jumpToThread}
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
                onReview: reviewActionProposal,
              }}
              scheduling={{
                ...meetingScheduling,
                // Availability holds the sender's times, so a meeting to be agreed points there instead of searching again.
                offeredTimesShown: Boolean(offeredTimes?.times.length && calendarConnected && !invitationMessage),
                onOpenCalendarEvent: (event) => openCalendarView(eventDate(event), event),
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
              onOpenSettings={() => openSettingsAt("ai")}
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
              onOpenThread={jumpToThread}
              onOpenMessage={showMessage}
              onShowSuggestions={() => (document.getElementById(THREAD_SUGGESTIONS_ID) ?? document.getElementById(THREAD_ASSIST_ID))?.scrollIntoView?.({ block: "nearest" })}
              onOpenCalendarEvent={(event) => openCalendarView(eventDate(event), event)}
              onOpenSettings={() => openSettingsAt("ai")}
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
                timeZone={availabilityPreferences.timeZone}
                onShowDay={openCalendarAt}
                onOpenEvent={(event) => openCalendarView(eventDate(event), event)}
              />
            ) : null}
            <NoteBacklinks reference={{ version: 1, kind: "conversation", id: visibleDetail.thread.providerThreadId, account: visibleDetail.thread.accountId }} refreshKey={syncStatus?.lastSuccessfulSync ?? ""} onOpenNote={openNote} />
            <ThreadTasks
              thread={visibleDetail.thread}
              contactId={person?.contactId ?? null}
              refreshKey={taskRevision}
              onAddTask={newTask}
              onEditTask={(task) => setTaskEditor({ kind: "edit", task })}
              onDraftFollowUp={(task) => void draftFollowUp(task)}
              onTasksChanged={() => { setTaskRevision((current) => current + 1); void refreshTaskIndicators(); }}
            />
            {calendarConnected && meetingPeople.length > 0 ? (
              <ContactMeetings
                people={meetingPeople}
                timeZone={availabilityPreferences.timeZone}
                onOpenEvent={(event) => openCalendarView(eventDate(event), event)}
              />
            ) : null}
          </> : null}
        />
        </ErrorBoundary>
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
