import { useCallback, useEffect, useMemo, useRef, useState, type CSSProperties, type RefObject } from "react";
import {
  AlarmClock,
  Archive,
  ArrowLeft,
  Inbox,
  ListPlus,
  Mail,
  MailCheck,
  MailOpen,
  NotebookPen,
  PanelRightOpen,
  Pencil,
  RotateCcw,
  ShieldAlert,
  ShieldCheck,
  Star,
  Tag,
  Trash,
  Unlink,
  X,
} from "lucide-react";
import { useWorkspaceBackdrop } from "./TodayBackdrop";
import { AccountScopeChip } from "./AccountScope";
import { ActionButton, FiltersButton, HoverTooltip } from "./AppChrome";
import type { MailboxKind } from "./commands";
import { ContactCardContext, type ContactCardActions } from "./ContactCard";
import type { OutboxItem } from "./correspondence";
import { ConversationBatchToolbar } from "./ConversationBatchToolbar";
import { DraftsList, useDraftSelection } from "./DraftsList";
import type { Account, AvailabilityPreferences, Label, Message, ThreadDetail } from "./domain";
import { ErrorBoundary } from "./ErrorBoundary";
import { FolderSwitcher } from "./FolderSwitcher";
import { ICON_SIZE } from "./iconSizes";
import { InboxBackdropPicker, useInboxBackdropScene } from "./InboxBackdropPicker";
import { InboxVista } from "./InboxVista";
import type { useInboxRecap } from "./useInboxRecap";
import type { InboxCheckedState } from "./inboxZero";
import { conversationLabelGroups, formatLabelName, openMailboxSystemLabelIds } from "./labels";
import { MailSearch } from "./MailSearch";
import { MessageCard } from "./MessageCard";
import type { MessageFilterKind } from "./messageFilters";
import { snapshotMessageSelection } from "./messageSelection";
import { PanelResizeHandle, useInboxWidth } from "./PanelResizeHandle";
import { plural } from "./plural";
import type { ThreadTextIndex } from "./quotedHistory";
import { useStablePriorThreadTexts } from "./threadTextIndex";
import type { SavedSearch } from "./savedSearches";
import { SERVER_SEARCHING_COPY } from "./searchStatusCopy";
import { loadSearchContacts } from "./searchContacts";
import type { MessageQuote } from "./selectedMessageQuote";
import { formatShortcut } from "./shortcutLabels";
import { splitSubjectPrefix } from "./subjectPrefix";
import { STARRED_INBOX_ID } from "./starredInbox";
import { bulkMessage, type TrustLink } from "./senderSignals";
import { ThreadDrafts, threadDrafts } from "./ThreadDrafts";
import { ThreadList, ThreadRow } from "./ThreadList";
import type { SettingsSection } from "./settingsPanelTypes";
import type { useAppPreferences } from "./useAppPreferences";
import type { useAccounts } from "./useAccounts";
import type { useCheckedSelection } from "./useCheckedSelection";
import type { useCommandExecution } from "./useCommandExecution";
import type { useCorrespondence } from "./useCorrespondence";
import { OutboxDetail, OutboxList } from "./useCorrespondence";
import type { useMailboxThreads } from "./useMailboxThreads";
import type { useMailNavigation } from "./useMailNavigation";
import type { Notice } from "./useNotice";
import type { useOutboxSelection } from "./useOutboxSelection";
import type { useReaderActions } from "./useReaderActions";
import type { useReaderMessageBodies } from "./useReaderMessageBodies";
import type { useReaderState } from "./useReaderState";
import type { useSavedSearchCounts } from "./useSavedSearchCounts";
import type { useSplitInboxes } from "./useSplitInboxes";
import type { useThreadSelection } from "./useThreadSelection";

// An Outbox message is shown alone and expanded: it has no conversation to
// activate, collapse, scroll through, or reply within.
const ignoreOutboxMessageEvent = () => {};

/** How long the reader body stays empty while the next conversation loads
 * before it says so, so a quick switch never flashes loading text. */
export const DETAIL_LOADING_DELAY_MS = 400;

type MailWorkspaceProps = {
  navigation: Pick<ReturnType<typeof useMailNavigation>,
    "accountSplitInboxes" | "mailboxTitle" | "returnStep" | "goToInboxTab" | "goToSplitTab" | "openFolder">;
  preferences: Pick<ReturnType<typeof useAppPreferences>,
    "effectiveTheme" | "loadRemoteImages" | "fontScale" | "fontFamily" | "emailZoom" | "emailMinimumFontSize" | "emailTextColors">;
  labelsByAccount: Record<string, Label[]>;
  executeById: ReturnType<typeof useCommandExecution>["executeById"];
  onOpenSettings(section: SettingsSection): void;
  inboxSize: ReturnType<typeof useInboxWidth>;
  mailbox: MailboxKind;
  isThreadMailbox: boolean;
  isTabbedMailbox: boolean;
  activeAccountId: string | null;
  selectedId: string | null;
  accounts: Account[];
  accountColors: ReadonlyMap<string, string>;
  mailboxUnreadCounts: ReturnType<typeof useAccounts>["mailboxUnreadCounts"];
  mailboxCountsLoaded: boolean;
  activeSplitInboxId: string | null;
  savedSearchCounts: ReturnType<typeof useSavedSearchCounts>["savedSearchCounts"];
  calendarOnly: boolean;
  narrowLayout: boolean;
  scheduleShown: boolean;
  sideDrawerOpen: boolean;
  mailboxThreads: ReturnType<typeof useMailboxThreads>;
  selection: ReturnType<typeof useThreadSelection>;
  correspondence: ReturnType<typeof useCorrespondence>;
  draftSelection: ReturnType<typeof useDraftSelection>;
  outboxSelection: ReturnType<typeof useOutboxSelection>;
  outboxChecks: ReturnType<typeof useCheckedSelection>;
  reader: ReturnType<typeof useReaderState>;
  readerActions: ReturnType<typeof useReaderActions>;
  visibleDetail: ThreadDetail | null;
  detailLoading: boolean;
  displayedMessages: Message[];
  readerBodyOutcomes: ReturnType<typeof useReaderMessageBodies>["outcomes"];
  onRetryReaderBody: ReturnType<typeof useReaderMessageBodies>["retry"];
  displayedThreadText: ThreadTextIndex;
  composerBelongsToVisibleThread: boolean;
  canUnsubscribe: boolean;
  calendarConnected: boolean;
  selectedSpam: boolean;
  invitationMessage: Message | null;
  threadAvailability: AvailabilityPreferences;
  contactCardActions: ContactCardActions;
  onAddToNote(snapshot?: MessageQuote | null): void;
  checkableOutbox: string[];
  returnableSends: string[];
  discardableSends: string[];
  onDiscardWithUndo(discard: () => Promise<string[]>, describe: (count: number) => string): void;
  allSelectedThreadsStarred: boolean;
  openTaskThreadIds: Set<string>;
  ownAddressList: string[];
  activeMessageFilters: Set<MessageFilterKind>;
  searchRef: RefObject<HTMLInputElement | null>;
  onCommitSearch(next: string): void;
  onCloseSearch(): void;
  onNavigateSearchResults?: (direction: 1 | -1) => void;
  onToggleInboxOnly(): void;
  onSearchInput(): void;
  onCreateSavedSearch: ReturnType<typeof useSplitInboxes>["createSearch"];
  onRestoreSavedSearch(search: SavedSearch): void;
  onRefreshMailbox(): Promise<void>;
  onSelectThreadFromList(threadId: string): void;
  onOpenSideDrawer(): void;
  onNotice(message: string | Notice): void;
  onImageClick(src: string): void;
  onShowTrustLink(messageId: string, link: TrustLink): void;
  onMarkShownSpam(threadId: string): void;
  onNotSpamShown(threadId: string): void;
  sendAndMarkDone?: () => void;
  aiDraftFeatureEnabled: boolean;
  aiDraftAvailable: boolean;
  inboxRecap: ReturnType<typeof useInboxRecap>;
  inboxZero: boolean;
  inboxChecked: InboxCheckedState | null;
  selectedOutboxItem: OutboxItem | undefined;
  selectedOutboxMessage: Message | null;
  onSelectAllConversations?: () => void;
  onRunSelection: ReturnType<typeof useCommandExecution>["runOnSelection"];
  onOpenLabelsForChecked(): void;
};

export function MailWorkspace({
  navigation,
  preferences,
  labelsByAccount,
  executeById,
  onOpenSettings,
  inboxSize,
  mailbox,
  isThreadMailbox,
  isTabbedMailbox,
  activeAccountId,
  selectedId,
  accounts,
  accountColors,
  mailboxUnreadCounts,
  mailboxCountsLoaded,
  activeSplitInboxId,
  savedSearchCounts,
  calendarOnly,
  narrowLayout,
  scheduleShown,
  sideDrawerOpen,
  mailboxThreads,
  selection,
  correspondence,
  draftSelection,
  outboxSelection,
  outboxChecks,
  reader,
  readerActions,
  visibleDetail,
  detailLoading,
  displayedMessages,
  readerBodyOutcomes,
  onRetryReaderBody,
  displayedThreadText,
  composerBelongsToVisibleThread,
  canUnsubscribe,
  calendarConnected,
  selectedSpam,
  invitationMessage,
  threadAvailability,
  contactCardActions,
  onAddToNote,
  checkableOutbox,
  returnableSends,
  discardableSends,
  onDiscardWithUndo,
  allSelectedThreadsStarred,
  openTaskThreadIds,
  ownAddressList,
  activeMessageFilters,
  searchRef,
  onCommitSearch,
  onCloseSearch,
  onNavigateSearchResults,
  onToggleInboxOnly,
  onSearchInput,
  onCreateSavedSearch,
  onRestoreSavedSearch,
  onRefreshMailbox,
  onSelectThreadFromList,
  onOpenSideDrawer,
  onNotice,
  onImageClick,
  onShowTrustLink,
  onMarkShownSpam,
  onNotSpamShown,
  sendAndMarkDone,
  aiDraftFeatureEnabled,
  aiDraftAvailable,
  inboxRecap,
  inboxZero,
  inboxChecked,
  selectedOutboxItem,
  selectedOutboxMessage,
  onSelectAllConversations,
  onRunSelection,
  onOpenLabelsForChecked,
}: MailWorkspaceProps) {
  const { checkedIds, setCheckedIds, selectedThreadRowRef, selectAllRef, toggleMessageFilter, clearMessageFilters, visibleThreads, selected, applyThreadSelectionGesture, toggleChecked } = selection;
  const { query, searchOpen, inboxOnly, includeArchived, remoteSearchState, hasMoreResults, loading, mailboxError, loadingMoreState, loadMoreResults } = mailboxThreads;
  const { messageExpansionOverrides, activeMessageId, latestDisplayedMessageId } = reader;
  const { activateMessage, toggleMessage, respondToMessage, editMessageAsNew, registerMessageNode, linkReveal } = readerActions;
  const { accountSplitInboxes, mailboxTitle, returnStep, goToInboxTab, goToSplitTab, openFolder } = navigation;
  const { effectiveTheme: effectiveThemeValue, loadRemoteImages, fontScale, fontFamily, emailZoom, emailMinimumFontSize, emailTextColors } = preferences;
  // Snapshot before the pointer moves focus away from the selected message text.
  // A new successful disposition can arrive after the optimistic list removal.
  // Mounting an already empty account never replays an earlier flight.
  const previousFlight = useRef(inboxRecap.flight);
  const plane = useRef<SVGSVGElement>(null);
  useEffect(() => {
    if (previousFlight.current !== inboxRecap.flight && !window.matchMedia?.("(prefers-reduced-motion: reduce)").matches) {
      plane.current?.classList.add("flying");
    }
    previousFlight.current = inboxRecap.flight;
  }, [inboxRecap.flight]);
  const captureSelectionRef = useRef<MessageQuote | null | undefined>(undefined);
  // While the next conversation loads, the header already shows the selected
  // list row (subject, labels, account, toolbar state), so it never unmounts
  // or shows the previous conversation for the new selection.
  const headerThread = visibleDetail?.thread ?? (detailLoading ? selected : null);
  // The eyebrow omits the system label naming the folder already open (the
  // list title and folder switcher say it) unless a search is active, when the
  // folder is information the results do not otherwise show.
  const { systemLabelNames: conversationSystemLabels, userLabels: conversationUserLabels } = headerThread
    ? conversationLabelGroups(
      headerThread.labels,
      labelsByAccount[headerThread.accountId],
      query.trim() ? [] : openMailboxSystemLabelIds(mailbox),
    )
    : { systemLabelNames: [], userLabels: [] };
  const visibleSubject = headerThread ? splitSubjectPrefix(headerThread.subject) : null;
  // The loading text appears only after a delay, so a load that finishes
  // quickly never flashes it; the body stays quietly empty until then.
  const [showLoadingText, setShowLoadingText] = useState(false);
  useEffect(() => {
    if (!detailLoading || visibleDetail) {
      setShowLoadingText(false);
      return;
    }
    setShowLoadingText(false);
    const timer = window.setTimeout(() => setShowLoadingText(true), DETAIL_LOADING_DELAY_MS);
    return () => window.clearTimeout(timer);
  }, [detailLoading, visibleDetail, selectedId]);
  // The reader header judges trust as the Trust section does.
  const visibleBulk = useMemo(() => Boolean(visibleDetail && bulkMessage(
    visibleDetail,
    new Set(accounts.map((account) => account.email.toLocaleLowerCase())),
  )), [accounts, visibleDetail]);
  const priorThreadTexts = useStablePriorThreadTexts(displayedMessages, displayedThreadText);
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
  const sky = useWorkspaceBackdrop("mail");
  const accountEmails = accounts.map((account) => account.email);
  const { scene: inboxBackdropScene, selectScene: selectInboxBackdrop } = useInboxBackdropScene(accountEmails, activeAccountId);
  const hasReaderHeader = Boolean(
    (headerThread && (!correspondence.activeDraft || composerBelongsToVisibleThread)) ||
    (!correspondence.activeDraft && !headerThread && mailbox === "outbox" && outboxSelection.selectedEntry),
  );

  return (
    <>
      <section id="inbox-panel" className="thread-column" aria-label="Inbox">
        <PanelResizeHandle {...inboxSize} label="Resize Inbox" controlsId="inbox-panel" title="Drag to resize inbox. Use arrow keys to adjust; double-click to reset." />
        <ErrorBoundary area="the inbox" resetKey={`${activeAccountId ?? "all"}:${mailbox}`}>
        <header className="thread-header" data-sky={sky.skyAttr}>
          {sky.backdrop}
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
                    void onDiscardWithUndo(() => correspondence.discardListedDrafts(ids), (count) => count === 1 ? "Draft discarded" : `${count} drafts discarded`);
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
                      void onDiscardWithUndo(() => correspondence.discardFailedSends(ids), (count) => count === 1 ? "Failed message discarded" : `${count} failed messages discarded`);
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
              inSpam={selectedSpam}
              selectedCount={checkedIds.size}
              allVisibleChecked={visibleThreads.length > 0 && visibleThreads.every((thread) => checkedIds.has(thread.id))}
              allStarred={allSelectedThreadsStarred}
              selectAllRef={selectAllRef}
              onSelectAll={() => onSelectAllConversations?.()}
              onClearSelection={() => setCheckedIds(new Set())}
              onSnooze={() => executeById("thread.snooze")}
              onReturnToInbox={mailbox === "snoozed" ? () => executeById("thread.returnSnoozed") : undefined}
              onRun={onRunSelection}
              onLabels={onOpenLabelsForChecked}
            />
          ) : (
            <>
              <div className="thread-header-title">
                <div className="mailbox-heading">
                  <div className="mailbox-heading-context">
                    <FolderSwitcher
                      selected={mailbox === "inbox" || mailbox === "split" ? "inbox" : mailbox}
                      inboxUnreadCount={mailboxUnreadCounts.inbox}
                      draftCount={correspondence.draftCount}
                      outboxCount={correspondence.outboxCount}
                      onSelect={(folder) => {
                        // A pointer choice in the menu is explicit, so it works
                        // while a draft is open; the composer saves on the way out.
                        if (folder === "inbox") goToInboxTab();
                        else openFolder(folder === "snoozed" ? "trash" : folder);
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
                            <button type="button" className="btn-icon" aria-label="Add Split Inbox" onClick={() => onOpenSettings("splitInboxes")}>
                              <ListPlus size={ICON_SIZE.lg} />
                            </button>
                          </HoverTooltip>
                        ) : null}
                        <FiltersButton activeFilters={activeMessageFilters} onToggleFilter={toggleMessageFilter} />
                      </div>
                    ) : null}
                  </div>
                </div>
              </div>
            </>
          )}
        </header>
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
                onClick={goToInboxTab}
              >
                {/* The active tab's count is already the list title's count; its
                    aria-description above still carries it for screen readers. */}
                Main{mailboxCountsLoaded && mailbox !== "inbox" && ` · ${mailboxUnreadCounts.inboxTotal}`}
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
                      if (isSavedSearch) onRestoreSavedSearch(splitInbox.savedSearch);
                      goToSplitTab(splitInbox.id);
                    }}
                  >
                    {isStarred && "★ "}{splitInbox.name}{count !== undefined && !active && ` · ${count}`}
                  </button>
                );
              })}
            </div>
          </div>
        ) : null}
        {isTabbedMailbox && searchOpen ? (
          <div className="list-toolbar">
            <MailSearch
              accounts={accounts}
              accountId={activeAccountId}
              activeFilters={activeMessageFilters}
              onCreateSearch={onCreateSavedSearch}
              inputRef={searchRef}
              query={query}
              onCommit={onCommitSearch}
              onInput={onSearchInput}
              onEscape={onCloseSearch}
              onNavigateResults={onNavigateSearchResults}
              inboxOnly={inboxOnly}
              onToggleInboxOnly={onToggleInboxOnly}
              labels={searchLabelNames}
              loadContacts={loadSearchSuggestionContacts}
            />
          </div>
        ) : null}
        <ThreadList onRefresh={accounts.length ? onRefreshMailbox : undefined} role={isThreadMailbox || mailbox === "outbox" || mailbox === "drafts" ? "listbox" : "list"} aria-label={mailboxTitle}>
          {mailbox === "drafts" ? (<>
            <DraftsList
              drafts={correspondence.drafts}
              openId={correspondence.activeDraft?.id ?? null}
              checkedIds={draftSelection.checkedIds}
              showAccount={accounts.length > 1}
              accountColors={accountColors}
              onOpen={(draft) => { draftSelection.open(draft.id); correspondence.openDraft(draft); }}
              onDiscard={(draft) => void onDiscardWithUndo(() => correspondence.discardListedDraft(draft), () => "Draft discarded")}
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
              onSelect={onSelectThreadFromList}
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
        {sky.enabled && !hasReaderHeader ? (
          <div className="reader-header reader-header-empty" data-sky={sky.skyAttr} aria-hidden="true">
            {sky.backdrop}
          </div>
        ) : null}
        {headerThread && (!correspondence.activeDraft || composerBelongsToVisibleThread) ? (
          <>
            <header className="reader-header" data-sky={sky.skyAttr}>
              {sky.backdrop}
              <div className="reader-heading">
                {/* One fixed-height eyebrow row, kept even when empty so the
                    subject baseline never moves: back links, then the account
                    chip, then the remaining system labels. */}
                <div className="reader-eyebrow">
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
                {accounts.length > 1 && headerThread.accountId !== "default" ? (
                  <AccountScopeChip accountId={headerThread.accountId} suppressPulse />
                ) : null}
                {conversationSystemLabels.length > 0 ? (
                  <span className="eyebrow reader-system-labels">{conversationSystemLabels.join(" · ")}</span>
                ) : null}
                </div>
                <div className="subject-row">
                  <h2 title={headerThread.subject}>{visibleSubject?.prefix ? <span className="subject-prefix">{visibleSubject.prefix}</span> : null}{visibleSubject?.remainder}</h2>
                  {conversationUserLabels.length > 0 ? (
                    <span className="user-label-badges">
                      {conversationUserLabels.map((label) => (
                        <span key={label.id} className="user-label-badge">{formatLabelName(label)}</span>
                      ))}
                    </span>
                  ) : null}
                  {/* Actions share the subject row, grouped by job with a
                      divider between groups; empty groups render nothing. */}
                  <div className="reader-actions">
                    <div className="reader-action-group">
                      <span onPointerDownCapture={() => { captureSelectionRef.current = snapshotMessageSelection(); }}
                        onPointerCancel={() => { captureSelectionRef.current = undefined; }}
                        onKeyDownCapture={() => { captureSelectionRef.current = undefined; }}>
                        <HoverTooltip label="Add to Note…" shortcut="w" placement="bottom">
                          <ActionButton label="Add to Note…" shortcut="w" onClick={() => {
                            const selection = captureSelectionRef.current;
                            captureSelectionRef.current = undefined;
                            onAddToNote(selection);
                          }}>
                            <NotebookPen size={ICON_SIZE.lg} aria-hidden="true" />
                          </ActionButton>
                        </HoverTooltip>
                      </span>
                    </div>
                    <div className="reader-action-group">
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
                      <HoverTooltip label="Manage Labels" shortcut="l" placement="bottom">
                        <ActionButton label="Labels" shortcut="l" onClick={() => executeById("labels.open")}>
                          <Tag size={ICON_SIZE.lg} />
                        </ActionButton>
                      </HoverTooltip>
                    </div>
                    <div className="reader-action-group">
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
                    </div>
                    <div className="reader-action-group">
                      <HoverTooltip label={canUnsubscribe ? "Unsubscribe" : "No unsubscribe link"} shortcut={canUnsubscribe ? "Mod+u" : undefined} placement="bottom">
                        <ActionButton label="Unsubscribe" shortcut="Mod+u" disabled={!canUnsubscribe} onClick={() => executeById("thread.unsubscribe")}>
                          <Unlink size={ICON_SIZE.lg} />
                        </ActionButton>
                      </HoverTooltip>
                      {selectedSpam ? (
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
                    </div>
                    {narrowLayout ? (
                      <div className="reader-action-group">
                        <HoverTooltip label={`Show ${scheduleShown ? "schedule" : "context"}`} placement="bottom">
                          <ActionButton label={`Show ${scheduleShown ? "Schedule" : "Context"}`} expanded={sideDrawerOpen} onClick={onOpenSideDrawer}>
                            <PanelRightOpen size={ICON_SIZE.lg} />
                          </ActionButton>
                        </HoverTooltip>
                      </div>
                    ) : null}
                  </div>
                </div>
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
                    onRetryBody={onRetryReaderBody}
                    invitationActions={message.id === invitationMessage?.id ? {
                      calendarConnected,
                      preferences: threadAvailability,
                      threadId: visibleDetail.thread.id,
                      onOpenCalendarSettings: () => onOpenSettings("calendarAccounts"),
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
                    priorThreadText={priorThreadTexts[index]}
                    onActivate={activateMessage}
                    onToggle={toggleMessage}
                    onRespond={respondToMessage}
                    onEditAsNew={editMessageAsNew}
                    onRegisterNode={registerMessageNode}
                    onImageClick={onImageClick}
                    onNotice={onNotice}
                    onOpenPublishingSettings={() => onOpenSettings("notes")}
                    revealLink={linkReveal?.messageId === message.id ? linkReveal.reveal : null}
                    subject={visibleDetail.thread.subject}
                    bulk={visibleBulk}
                    onShowLink={onShowTrustLink}
                    onMarkSpam={onMarkShownSpam}
                    inSpam={visibleDetail.thread.labels.includes("SPAM")}
                    onNotSpam={onNotSpamShown}
                  />
                );
            }) : null}
            {visibleDetail && !correspondence.activeDraft ? (
              <ThreadDrafts drafts={threadDrafts(correspondence.drafts, visibleDetail.thread)} onOpen={correspondence.openDraft} />
            ) : null}
            {correspondence.renderComposer(sendAndMarkDone, {
              enabled: aiDraftFeatureEnabled, available: aiDraftAvailable, onOpenSettings: () => onOpenSettings("ai"),
              onOpenWritingProfile: () => onOpenSettings("writingProfile"),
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
            accountColors={accounts.length > 1 ? accountColors : undefined}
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
                    onImageClick={onImageClick}
                    onNotice={onNotice}
                    onOpenPublishingSettings={() => onOpenSettings("notes")}
                  />
                </div>
              </ContactCardContext.Provider>
            ) : null}
          </OutboxDetail>
        ) : calendarOnly ? (
          <div className="reader-empty">
            <Mail size={ICON_SIZE.display} />
            <p>Connect a mail account to see your mail here.</p>
            <button type="button" className="btn" onClick={() => onOpenSettings("accounts")}>Add Mail Account</button>
          </div>
        ) : detailLoading ? (
          <div className="reader-empty" role="status">
            {showLoadingText ? <p>Loading conversation…</p> : null}
          </div>
        ) : inboxZero ? (
          <div className="reader-empty inbox-zero">
            <InboxVista scene={inboxBackdropScene} />
            <div className="inbox-zero-copy">
              <MailCheck size={ICON_SIZE.display} aria-hidden="true" />
              <svg className="inbox-plane" ref={plane} onAnimationEnd={event => event.currentTarget.classList.remove("flying")} viewBox="0 0 48 48" aria-hidden="true">
                <path fill="currentColor" d="M2 21 46 4 34 44 21 30 15 39 14 26Z" />
                <path fill="var(--reader)" opacity=".7" d="M14 26 46 4 19 29 15 39Z" />
                <path fill="currentColor" d="M19 29 24 34 15 39Z" />
              </svg>
              <p className="inbox-zero-title">Inbox zero</p>
              {inboxRecap.summary ? <p className="inbox-recap">Today · {inboxRecap.summary}</p> : null}
              {inboxChecked ? <p className="inbox-zero-checked">{inboxChecked.text}</p> : null}
              {inboxChecked?.needsReconnect ? (
                <button type="button" className="btn" onClick={() => onOpenSettings("accounts")}>Open Mail Accounts</button>
              ) : null}
            </div>
            <InboxBackdropPicker scene={inboxBackdropScene} onSelect={selectInboxBackdrop} />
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
    </>
  );
}
