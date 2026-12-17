import { openDocs } from "./helpDocs";
import { runWorkspaceCommand, workspaceCommandAvailable, type WorkspaceCommandId } from "./workspaceCommands";
import type { MessageFilterKind } from "./messageFilters";
import type { SplitInbox, TaskStatus } from "./domain";
import { adjacentTaskStatus, isActiveTaskStatus } from "./taskViews";

export type MailboxKind = "inbox" | "allMail" | "sent" | "trash" | "drafts" | "outbox" | "split" | "snoozed";
export type InteractionScope = "read" | "compose" | "search" | "modal" | "palette";
export type FocusedPane = "mail" | "tasks" | "notes" | "contacts" | "files" | "calendar" | "today" | "agents";

/** What the palette's recording commands act on; absent where the device cannot record. */
export type RecordingCommands = {
  /** Recording is supported and switched on in Settings. */
  enabled: boolean;
  state: "idle" | "recording" | "paused";
  start(): void;
  stop(): void;
  pause(): void;
  resume(): void;
  reviewLast?(): void;
};

export type CommandContext = {
  interactionScope: InteractionScope;
  sampleInbox?: boolean;
  /** Calendar account connected, no mail account: compose and mail refresh are dead ends. */
  calendarOnly?: boolean;
  focusedPane: FocusedPane;
  mailbox: MailboxKind;
  selectedId: string | null;
  checkedCount?: number;
  selectAllConversations?(): void;
  selectAllDrafts?(): void;
  selectAllOutbox?(): void;
  selectedArchived: boolean;
  selectedTrashed: boolean;
  /** Every conversation Mark Spam / Not Spam would act on is in Spam. */
  selectedSpam: boolean;
  canUnsubscribe: boolean;
  canNavigateMessages: boolean;
  canSendAndMarkDone: boolean;
  composerActive: boolean;
  closing?: boolean;
  canUndoSend: boolean;
  /** A jump to another conversation can be undone. */
  canGoBack: boolean;
  compose(): void;
  reply(): void;
  replyAll(): void;
  forward(): void;
  /** The selected thread holds a message its account sent. */
  canEditAsNew: boolean;
  /** Starts an unaddressed new message from a message the account sent. */
  editAsNew(): void;
  openInbox(): void;
  openSnoozed?(): void;
  createCalendarEvent?(): void;
  snoozeSelected?(): void;
  returnSnoozedSelected?(): Promise<CommandResult>;
  openAllMail(): void;
  openSent(): void;
  openTrash(): void;
  openDrafts(): void;
  openOutbox(): void;
  openSplitInbox(id: string): void;
  /** Count of user-defined split inboxes, for gating Tab/Shift+Tab cycling. */
  splitInboxCount: number;
  goToNextSplitTab(): void;
  goToPreviousSplitTab(): void;
  scheduleDraft?(): void;
  sendDraft(): void;
  sendAndMarkDone(): void;
  attachFiles(): void;
  discardDraft(): void;
  draftReplyWithAI(): void;
  /** Moves focus between the open draft and the context panel beside it. */
  toggleContextPanelFocus(): void;
  undoSend(): void;
  /** Returns to where the latest jump to another conversation started. */
  goBack(): void;
  /** The mail list is showing the search box or its results. */
  searchOpen?: boolean;
  /** Clears the search and returns to the full mailbox. */
  closeSearch?(): void;
  selectNext(): void;
  selectPrevious(): void;
  selectNextTask(): void;
  selectPreviousTask(): void;
  openSelectedTask(): void;
  openTaskDetails(): void;
  completeSelectedTask(): void;
  reopenSelectedTask(): void;
  moveSelectedTask(direction: -1 | 1): void;
  /** Swaps the selected board card with its neighbour above (-1) or below (1) in its column. */
  moveSelectedTaskInColumn(direction: -1 | 1): void;
  selectAdjacentTaskColumn(direction: -1 | 1): void;
  toggleTaskLayout(): void;
  cycleTaskView(direction: -1 | 1): void;
  /** Alternates the address book between All Contacts and Keep in Touch. */
  cycleContactsView(direction: -1 | 1): void;
  focusGoals(): void;
  linkTaskToGoal(): void;
  taskBoardActive: boolean;
  /** The full-width calendar week view owns Tab for week navigation. */
  calendarWeekActive: boolean;
  selectedTaskStatus: TaskStatus | null;
  selectedTaskHasThread: boolean;
  selectedTaskIsNote?: boolean;
  selectNextMessage(): void;
  selectPreviousMessage(): void;
  archiveSelected(): Promise<CommandResult>;
  markNotDoneSelected(): Promise<CommandResult>;
  unsubscribeSelected(): void;
  trashSelected(): Promise<CommandResult>;
  restoreSelected(): Promise<CommandResult>;
  markSpamSelected(): Promise<CommandResult>;
  notSpamSelected(): Promise<CommandResult>;
  setLabelSelected(labelId: string, labelName: string, value: boolean): Promise<CommandResult>;
  toggleReadSelected(): Promise<CommandResult>;
  toggleStarSelected(): Promise<CommandResult>;
  toggleCheckedSelected(): void;
  toggleOlderMessagesExpanded(): void;
  pageMessageDown(): void;
  pageMessageUp(): void;
  aiSummaryAvailable: boolean;
  /** AI commands are offered only for features switched on with a provider chosen. */
  aiBriefEnabled: boolean;
  aiChatEnabled: boolean;
  /** Draft Assist is on and the open draft is a reply. */
  aiReplyAssistEnabled: boolean;
  summarizeSelected(): Promise<CommandResult>;
  focusSearch(): void;
  refresh(): void;
  openLabels(): void;
  openPalette(): void;
  openShortcutHelp(): void;
  openGettingStarted(): void;
  openSettings(): void;
  toggleSchedule(): void;
  /** Reopens the last draft left without sending; absent when there is none. */
  resumeParkedDraft?(): void;
  openTasks(): void;
  openMailView(): void;
  openTasksView(): void;
  openFilesView?(): void;
  openNotesView?(): void;
  /** Opens Notes on today's daily note. */
  openTodaysNote?(): void;
  /** Opens Add to Note for the message being read. */
  addToNote?(): void;
  /** Opens Add Note for the calendar event whose details are open. */
  addMeetingNote?(): void;
  /** Toggles preparation for the meeting whose details are open in Calendar. */
  prepareMeeting?(): void;
  /** Whether meeting preparation is open in the workspace in view. */
  meetingPrepOpen?: boolean;
  recording?: RecordingCommands;
  openAgentsView?(): void;
  openTodayView?(): void;
  openContactsView(): void;
  openKeepInTouchView(): void;
  openContactGroupsView(): void;
  openCalendarView(): void;
  /** Shows the conversation's AI brief and fetches suggestions if missing. */
  getSuggestions(): void;
  /** Shows the context panel and focuses its question box. */
  openThreadChat(): void;
  newTask(): void;
  increaseFontSize(): void;
  decreaseFontSize(): void;
  /** Switches between light and dark appearance. */
  toggleTheme(): void;
  canUndoAction: boolean;
  canUndoArchive: boolean;
  undoLastAction(): void;
  showAllAccounts(): void;
  switchAccount(email: string): void;
  toggleMessageFilter(kind: MessageFilterKind): void;
};

export type CommandResult = {
  message?: string;
  action?: { label: string; run(): void };
  undoAction?: () => Promise<void>;
  /** Identifies an archive undo, including archives made through batch actions. */
  undoKind?: "archive";
};

export type Command<Result extends CommandResult = CommandResult> = {
  id: string;
  title: string;
  keys: string[];
  group: "Navigation" | "Triage" | "Application" | "Compose";
  /** Extra palette search terms for words people reach for that the title doesn't use. */
  keywords?: string[];
  enabled(context: CommandContext): boolean;
  run(context: CommandContext): Promise<Result>;
  undo?: (result: CommandResult) => Promise<void>;
  /**
   * Whether holding the key repeats the command. Off by default: a one-shot
   * action like Archive moves selection on, so a key repeat would act on the
   * next thread the user never chose.
   */
  repeatable?: boolean;
  /** A modified shortcut that also works in this view’s editing fields. */
  allowInEditable?: boolean;
};

/** Palette search: every query word must appear in the title or keywords, in any order. */
export function commandMatchesFilter(command: Command, filter: string): boolean {
  const haystack = [command.title, ...(command.keywords ?? [])].join(" ").toLocaleLowerCase();
  return filter.toLocaleLowerCase().split(/\s+/).filter(Boolean).every((word) => haystack.includes(word));
}

const complete = async (action: () => void): Promise<CommandResult> => {
  action();
  return {};
};

export const undoResult = async (result: CommandResult): Promise<void> => {
  await result.undoAction?.();
};

/** Triage/reply commands only make sense against a real thread selection. */
const isThreadMailbox = (context: CommandContext): boolean =>
  !context.sampleInbox && context.focusedPane === "mail" && context.mailbox !== "drafts" && context.mailbox !== "outbox";

const hasThreadTarget = (c: CommandContext) => c.selectedId !== null || (c.checkedCount ?? 0) > 0;
const workspaceCommand = (id: WorkspaceCommandId, title: string, keys: string[], pane: FocusedPane, allowInEditable = false): Command => ({
  id, title, keys, group: "Application", allowInEditable,
  enabled: (c) => c.focusedPane === pane && !c.composerActive,
  run: () => complete(() => runWorkspaceCommand(id)),
});

/** The views whose side panel Toggle Side Panel hides and shows. */
const SIDE_PANEL_PANES: readonly FocusedPane[] = ["mail", "contacts", "notes", "files", "tasks", "calendar"];

export const commands: Command[] = [
  {
    id: "calendar.new", title: "New Event", keywords: ["calendar"], keys: ["b", "Shift+n"], group: "Application",
    enabled: (c) => !c.composerActive && (c.focusedPane === "calendar" || (c.focusedPane === "today" && workspaceCommandAvailable("today.newEvent")) || (c.focusedPane === "mail" && Boolean(c.createCalendarEvent))),
    run: (c) => complete(() => c.focusedPane === "calendar" ? runWorkspaceCommand("calendar.new") : c.focusedPane === "today" ? runWorkspaceCommand("today.newEvent") : c.createCalendarEvent?.()),
  },
  { ...workspaceCommand("calendar.nextWeek", "Next Calendar Week", ["Tab", "="], "calendar"), group: "Navigation", repeatable: true, enabled: (c) => !c.composerActive && c.focusedPane === "calendar" && workspaceCommandAvailable("calendar.nextWeek") },
  { ...workspaceCommand("calendar.previousWeek", "Previous Calendar Week", ["Shift+Tab", "-"], "calendar"), group: "Navigation", repeatable: true, enabled: (c) => !c.composerActive && c.focusedPane === "calendar" && workspaceCommandAvailable("calendar.previousWeek") },
  {
    id: "calendar.goToDate", title: "Go to Date…", keywords: ["calendar", "jump", "date", "month"], keys: ["Shift+t"], group: "Navigation",
    enabled: (c) => c.focusedPane === "calendar" && !c.composerActive,
    run: () => complete(() => runWorkspaceCommand("calendar.goToDate")),
  },
  { ...workspaceCommand("calendarSidebar.nextDay", "Next Day in Schedule", ["="], "mail"), group: "Navigation", repeatable: true, enabled: (c) => !c.composerActive && c.focusedPane === "mail" && workspaceCommandAvailable("calendarSidebar.nextDay") },
  { ...workspaceCommand("calendarSidebar.previousDay", "Previous Day in Schedule", ["-"], "mail"), group: "Navigation", repeatable: true, enabled: (c) => !c.composerActive && c.focusedPane === "mail" && workspaceCommandAvailable("calendarSidebar.previousDay") },
  workspaceCommand("contacts.new", "New Contact", ["Shift+n"], "contacts"),
  workspaceCommand("contacts.newGroup", "New Group", ["Shift+g"], "contacts"),
  { ...workspaceCommand("contacts.save", "Save Contact", ["Mod+Enter"], "contacts", true), enabled: (c) => c.focusedPane === "contacts" && !c.composerActive && workspaceCommandAvailable("contacts.save") },
  { ...workspaceCommand("contacts.next", "Next Contact", ["j", "ArrowDown"], "contacts"), group: "Navigation", repeatable: true, enabled: (c) => !c.composerActive && c.focusedPane === "contacts" && workspaceCommandAvailable("contacts.next") },
  { ...workspaceCommand("contacts.previous", "Previous Contact", ["k", "ArrowUp"], "contacts"), group: "Navigation", repeatable: true, enabled: (c) => !c.composerActive && c.focusedPane === "contacts" && workspaceCommandAvailable("contacts.previous") },
  workspaceCommand("agents.runAll", "Run Enabled Inbox Assistants", [], "agents"),
  { ...workspaceCommand("today.nextView", "Next Today View", ["Tab"], "today"), group: "Navigation" },
  { ...workspaceCommand("today.previousView", "Previous Today View", ["Shift+Tab"], "today"), group: "Navigation" },
  { ...workspaceCommand("today.write", "Write Daily Note", ["Enter"], "today"), enabled: (c) => c.focusedPane === "today" && !c.composerActive && workspaceCommandAvailable("today.write") },
  { ...workspaceCommand("today.previousDay", "Previous Day in Today", ["-"], "today"), group: "Navigation", repeatable: true },
  { ...workspaceCommand("today.nextDay", "Next Day in Today", ["="], "today"), group: "Navigation", repeatable: true },
  { ...workspaceCommand("today.nextInboxTab", "Next Planning Inbox Tab", ["ArrowRight", "]"], "today"), group: "Navigation", repeatable: true },
  { ...workspaceCommand("today.previousInboxTab", "Previous Planning Inbox Tab", ["ArrowLeft", "["], "today"), group: "Navigation", repeatable: true },
  { ...workspaceCommand("today.nextItem", "Next Planning Item", ["j", "ArrowDown"], "today"), group: "Navigation", repeatable: true, enabled: (c) => c.focusedPane === "today" && !c.meetingPrepOpen && !c.composerActive },
  { ...workspaceCommand("today.previousItem", "Previous Planning Item", ["k", "ArrowUp"], "today"), group: "Navigation", repeatable: true, enabled: (c) => c.focusedPane === "today" && !c.meetingPrepOpen && !c.composerActive },
  { ...workspaceCommand("today.clearSelection", "Clear Planning Selection", ["Escape"], "today"), group: "Navigation", enabled: (c) => c.focusedPane === "today" && !c.meetingPrepOpen && !c.canGoBack && !c.composerActive && workspaceCommandAvailable("today.clearSelection") },
  { ...workspaceCommand("today.openSelected", "Open Selected Planning Item", ["Enter"], "today"), group: "Navigation", enabled: (c) => c.focusedPane === "today" && !c.composerActive && workspaceCommandAvailable("today.openSelected") },
  { ...workspaceCommand("today.openSource", "Open Planning Item Source", ["o"], "today"), group: "Navigation", enabled: (c) => c.focusedPane === "today" && !c.composerActive && workspaceCommandAvailable("today.openSource") },
  { ...workspaceCommand("today.completeSelected", "Complete Selected Planning Item", ["e"], "today"), group: "Triage", enabled: (c) => c.focusedPane === "today" && !c.composerActive && workspaceCommandAvailable("today.completeSelected") },
  { ...workspaceCommand("today.scheduleSelected", "Schedule Selected Planning Item", ["s"], "today"), group: "Triage", enabled: (c) => c.focusedPane === "today" && !c.composerActive && workspaceCommandAvailable("today.scheduleSelected") },
  { ...workspaceCommand("today.addToPlan", "Add Selected Item to Today's Plan", ["a"], "today"), group: "Triage", enabled: (c) => c.focusedPane === "today" && !c.composerActive && workspaceCommandAvailable("today.addToPlan") },
  { ...workspaceCommand("today.removeOrDismiss", "Remove From Plan or Dismiss", ["#"], "today"), group: "Triage", enabled: (c) => c.focusedPane === "today" && !c.composerActive && workspaceCommandAvailable("today.removeOrDismiss") },
  { ...workspaceCommand("notes.next", "Next Note", ["j", "ArrowDown"], "notes"), group: "Navigation", repeatable: true },
  { ...workspaceCommand("notes.previous", "Previous Note", ["k", "ArrowUp"], "notes"), group: "Navigation", repeatable: true },
  workspaceCommand("notes.new", "New Note", ["Shift+n"], "notes"),
  workspaceCommand("notes.star", "Star or Unstar Note", ["s"], "notes"),
  workspaceCommand("notes.copy", "Copy Note", [], "notes"),
  { ...workspaceCommand("notes.nextView", "Next Notes View", ["Tab"], "notes"), group: "Navigation", enabled: (c) => c.focusedPane === "notes" && !c.composerActive && workspaceCommandAvailable("notes.nextView") },
  { ...workspaceCommand("notes.previousView", "Previous Notes View", ["Shift+Tab"], "notes"), group: "Navigation", enabled: (c) => c.focusedPane === "notes" && !c.composerActive && workspaceCommandAvailable("notes.previousView") },
  workspaceCommand("notes.trash", "Move Note to Trash", ["#"], "notes"),
  workspaceCommand("notes.link", "Link to Conversation, Task, or Event…", [], "notes"),
  // Reading a note works as reading a message: Space pages it, and Enter starts writing in it.
  { ...workspaceCommand("notes.pageDown", "Scroll Note Down", ["Space"], "notes"), group: "Navigation", repeatable: true },
  { ...workspaceCommand("notes.pageUp", "Scroll Note Up", ["Shift+Space"], "notes"), group: "Navigation", repeatable: true },
  { ...workspaceCommand("notes.write", "Edit Note", ["Enter"], "notes"), group: "Navigation" },
  // The same keys page Calendar's days.
  { ...workspaceCommand("notes.previousDay", "Previous Day's Note", ["-"], "notes"), group: "Navigation", repeatable: true },
  { ...workspaceCommand("notes.nextDay", "Next Day's Note", ["="], "notes"), group: "Navigation", repeatable: true },
  {
    // Every view with a side panel.
    id: "sidePanel.toggle", title: "Toggle Side Panel", keywords: ["context", "sidebar", "hide", "show", "collapse"], keys: ["\\"], group: "Application",
    enabled: (c) => !c.composerActive && SIDE_PANEL_PANES.includes(c.focusedPane),
    run: () => complete(() => runWorkspaceCommand("sidePanel.toggle")),
  },
  workspaceCommand("files.open", "Open Selected File", ["o"], "files"),
  workspaceCommand("files.save", "Save Selected File As…", ["Mod+Shift+s"], "files"),
  workspaceCommand("files.star", "Toggle File Star", ["s"], "files"),
  { id: "selection.all", title: "Select All Conversations", keys: ["Mod+a"], group: "Triage",
    enabled: (c) => (isThreadMailbox(c) || (c.focusedPane === "mail" && (c.mailbox === "drafts" || c.mailbox === "outbox"))) && !c.composerActive,
    run: (c) => complete(() => (c.mailbox === "drafts" ? c.selectAllDrafts : c.mailbox === "outbox" ? c.selectAllOutbox : c.selectAllConversations)?.()) },
  { id: "draft.new", title: "New Message", keys: ["c"], group: "Compose", enabled: (c) => !c.calendarOnly, run: (c) => complete(c.compose) },
  { id: "draft.reply", title: "Reply", keys: ["r"], group: "Compose", enabled: (c) => c.selectedId !== null && isThreadMailbox(c) && !c.composerActive, run: (c) => complete(c.reply) },
  { id: "draft.replyAll", title: "Reply All", keys: ["a"], group: "Compose", enabled: (c) => c.selectedId !== null && isThreadMailbox(c) && !c.composerActive, run: (c) => complete(c.replyAll) },
  { id: "draft.forward", title: "Forward", keys: ["f"], group: "Compose", enabled: (c) => c.selectedId !== null && isThreadMailbox(c) && !c.composerActive, run: (c) => complete(c.forward) },
  { id: "draft.editAsNew", title: "Edit as New", keys: ["Shift+c"], keywords: ["send again", "resend", "copy", "duplicate", "use as draft"], group: "Compose", enabled: (c) => (c.mailbox === "outbox" ? c.focusedPane === "mail" : c.selectedId !== null && isThreadMailbox(c)) && !c.composerActive && c.canEditAsNew, run: (c) => complete(c.editAsNew) },
  // Before Go Back, so Escape leaves preparation first.
  { id: "meetings.closePrepare", title: "Close Meeting Preparation", keys: ["Escape"], group: "Navigation", enabled: (c) => Boolean(c.meetingPrepOpen) && (c.focusedPane === "today" || c.focusedPane === "calendar" || c.focusedPane === "notes") && !c.composerActive, run: () => complete(() => runWorkspaceCommand("meetings.closePrepare")) },
  { id: "meetings.next", title: "Prepare Next Meeting", keys: ["ArrowDown"], group: "Navigation", enabled: (c) => Boolean(c.meetingPrepOpen) && c.focusedPane === "today" && !c.composerActive, run: () => complete(() => runWorkspaceCommand("meetings.next")) },
  { id: "meetings.previous", title: "Prepare Previous Meeting", keys: ["ArrowUp"], group: "Navigation", enabled: (c) => Boolean(c.meetingPrepOpen) && c.focusedPane === "today" && !c.composerActive, run: () => complete(() => runWorkspaceCommand("meetings.previous")) },
  { id: "navigation.back", title: "Go Back", keys: ["Escape"], group: "Navigation", enabled: (c) => c.canGoBack && !c.composerActive, run: (c) => complete(c.goBack) },
  // Escape inside the search box closes it there; this covers focus on a result or the reader.
  { id: "search.close", title: "Close Search", keys: ["Escape"], group: "Navigation", enabled: (c) => Boolean(c.searchOpen) && c.focusedPane === "mail" && !c.canGoBack && !c.composerActive, run: (c) => complete(() => c.closeSearch?.()) },
  { id: "mailbox.inbox", title: "Go to Inbox", keys: ["g then i"], group: "Navigation", enabled: (c) => !c.composerActive, run: (c) => complete(c.openInbox) },
  { id: "mailbox.allMail", title: "Go to All Mail", keys: ["g then a"], group: "Navigation", enabled: (c) => !c.composerActive, run: (c) => complete(c.openAllMail) },
  { id: "mailbox.sent", title: "Go to Sent", keys: ["g then s"], group: "Navigation", enabled: (c) => !c.composerActive, run: (c) => complete(c.openSent) },
  { id: "mailbox.trash", title: "Go to Trash", keys: ["g then t"], group: "Navigation", enabled: (c) => !c.composerActive, run: (c) => complete(c.openTrash) },
  { id: "drafts.open", title: "Go to Drafts", keys: ["g then d"], group: "Navigation", enabled: (c) => !c.composerActive, run: (c) => complete(c.openDrafts) },
  { id: "draft.resume", title: "Return to Draft", keywords: ["resume", "back", "continue", "composer"], keys: ["g then c"], group: "Navigation", enabled: (c) => !c.composerActive && Boolean(c.resumeParkedDraft), run: (c) => complete(() => c.resumeParkedDraft?.()) },
  { id: "snoozed.open", title: "Open Snoozed", keys: ["g then z"], group: "Navigation", enabled: (c) => !c.composerActive && Boolean(c.openSnoozed), run: (c) => complete(() => c.openSnoozed?.()) },
  { id: "thread.snooze", title: "Snooze Conversation", keys: ["h"], keywords: ["later", "remind me", "reschedule"], group: "Triage", enabled: (c) => c.focusedPane === "mail" && hasThreadTarget(c) && isThreadMailbox(c) && !c.selectedTrashed && !c.composerActive && Boolean(c.snoozeSelected), run: (c) => complete(() => c.snoozeSelected?.()) },
  { id: "thread.returnSnoozed", title: "Return to Inbox", keys: [], group: "Triage", enabled: (c) => c.focusedPane === "mail" && c.mailbox === "snoozed" && hasThreadTarget(c) && !c.composerActive && Boolean(c.returnSnoozedSelected), run: (c) => c.returnSnoozedSelected?.() ?? Promise.resolve({}), undo: undoResult },
  { id: "outbox.open", title: "Open Outbox", keys: ["g then o"], group: "Navigation", enabled: (c) => !c.composerActive, run: (c) => complete(c.openOutbox) },
  {
    id: "mailbox.nextSplit",
    title: "Next Split Inbox",
    keys: ["Tab"],
    group: "Navigation",
    enabled: (c) => !c.composerActive && c.focusedPane === "mail" && !c.calendarWeekActive && (c.mailbox === "inbox" || c.mailbox === "split") && c.splitInboxCount > 0,
    run: (c) => complete(c.goToNextSplitTab),
  },
  {
    id: "mailbox.previousSplit",
    title: "Previous Split Inbox",
    keys: ["Shift+Tab"],
    group: "Navigation",
    enabled: (c) => !c.composerActive && c.focusedPane === "mail" && !c.calendarWeekActive && (c.mailbox === "inbox" || c.mailbox === "split") && c.splitInboxCount > 0,
    run: (c) => complete(c.goToPreviousSplitTab),
  },
  { id: "draft.schedule", title: "Send Later", keys: ["Mod+Shift+L"], group: "Compose", enabled: (c) => c.composerActive, run: (c) => complete(() => c.scheduleDraft?.()) },
  // Plain t is text in a draft, so the composer toggles the calendar with a modifier.
  { id: "draft.calendar", title: "Show / Hide Calendar", keywords: ["toggle", "schedule", "availability", "sidebar"], keys: ["Mod+Shift+t"], group: "Compose", enabled: (c) => c.composerActive, run: (c) => complete(c.toggleSchedule) },
  { id: "draft.send", title: "Send Draft", keys: ["Mod+Enter"], group: "Compose", enabled: (c) => c.composerActive, run: (c) => complete(c.sendDraft) },
  { id: "draft.sendAndMarkDone", title: "Send & Archive", keywords: ["mark done"], keys: ["Mod+Shift+Enter"], group: "Compose", enabled: (c) => c.composerActive && c.canSendAndMarkDone, run: (c) => complete(c.sendAndMarkDone) },
  // The open draft in the Drafts folder is what "#" deletes there, matching
  // the composer's trash button. Typing "#" in a composer field still types.
  { id: "draft.discard", title: "Discard Draft", keys: ["#"], group: "Compose", enabled: (c) => c.composerActive && c.focusedPane === "mail" && c.mailbox === "drafts", run: (c) => complete(c.discardDraft) },
  { id: "draft.attach", title: "Attach Files", keys: ["Mod+Shift+a"], group: "Compose", enabled: (c) => c.composerActive, run: (c) => complete(c.attachFiles) },
  { id: "draft.replyAssist", title: "Draft Reply", keywords: ["AI", "write", "generate"], keys: ["Mod+j"], group: "Compose", enabled: (c) => c.composerActive && c.aiReplyAssistEnabled, run: (c) => complete(c.draftReplyWithAI) },
  { id: "draft.contextPanel", title: "Switch Between Draft and Context Panel", keywords: ["brief", "sidebar", "focus"], keys: ["Mod+Shift+p", "F6"], group: "Compose", enabled: (c) => c.composerActive, run: (c) => complete(c.toggleContextPanelFocus) },
  { id: "send.undo", title: "Undo Send", keys: [], group: "Compose", enabled: (c) => c.canUndoSend, run: (c) => complete(c.undoSend) },
  {
    id: "thread.next",
    title: "Next Conversation",
    keys: ["j", "ArrowDown"],
    group: "Navigation",
    repeatable: true,
    enabled: (context) => context.focusedPane === "mail" && !context.composerActive,
    run: (context) => complete(context.sampleInbox ? () => runWorkspaceCommand("thread.next") : context.selectNext),
  },
  {
    id: "thread.previous",
    title: "Previous Conversation",
    keys: ["k", "ArrowUp"],
    group: "Navigation",
    repeatable: true,
    enabled: (context) => context.focusedPane === "mail" && !context.composerActive,
    run: (context) => complete(context.sampleInbox ? () => runWorkspaceCommand("thread.previous") : context.selectPrevious),
  },
  {
    id: "tasks.next",
    title: "Next Task",
    keys: ["j", "ArrowDown"],
    group: "Navigation",
    repeatable: true,
    enabled: (context) => context.focusedPane === "tasks" && !context.composerActive,
    run: (context) => complete(context.selectNextTask),
  },
  {
    id: "tasks.previous",
    title: "Previous Task",
    keys: ["k", "ArrowUp"],
    group: "Navigation",
    repeatable: true,
    enabled: (context) => context.focusedPane === "tasks" && !context.composerActive,
    run: (context) => complete(context.selectPreviousTask),
  },
  {
    id: "tasks.openDetails",
    title: "Open Task Details",
    keys: ["Enter"],
    group: "Navigation",
    enabled: (context) => context.focusedPane === "tasks" && !context.composerActive,
    run: (context) => complete(context.openTaskDetails),
  },
  {
    id: "tasks.openSelected",
    title: "Open Task Conversation",
    keys: ["o"],
    group: "Navigation",
    enabled: (context) => context.focusedPane === "tasks" && context.selectedTaskHasThread && !context.composerActive,
    run: (context) => complete(context.openSelectedTask),
  },
  {
    id: "tasks.completeSelected",
    title: "Complete Selected Task",
    keys: ["e"],
    group: "Triage",
    enabled: (context) => context.focusedPane === "tasks" && context.selectedTaskStatus !== null && isActiveTaskStatus(context.selectedTaskStatus) && !context.composerActive,
    run: (context) => complete(context.completeSelectedTask),
  },
  {
    id: "tasks.reopenSelected",
    title: "Reopen Selected Task",
    keys: ["Shift+e"],
    group: "Triage",
    enabled: (context) => context.focusedPane === "tasks" && (context.selectedTaskStatus === "completed" || context.selectedTaskStatus === "cancelled") && !context.composerActive,
    run: (context) => complete(context.reopenSelectedTask),
  },
  {
    id: "tasks.moveForward",
    title: "Move Task to Next Column",
    keys: ["]", "Shift+ArrowRight"],
    group: "Triage",
    enabled: (context) => context.focusedPane === "tasks" && context.selectedTaskStatus !== null && adjacentTaskStatus(context.selectedTaskStatus, 1) !== null && !context.composerActive,
    run: (context) => complete(() => context.moveSelectedTask(1)),
  },
  {
    id: "tasks.moveBack",
    title: "Move Task to Previous Column",
    keys: ["[", "Shift+ArrowLeft"],
    group: "Triage",
    enabled: (context) => context.focusedPane === "tasks" && context.selectedTaskStatus !== null && adjacentTaskStatus(context.selectedTaskStatus, -1) !== null && !context.composerActive,
    run: (context) => complete(() => context.moveSelectedTask(-1)),
  },
  {
    id: "tasks.moveUpInColumn",
    title: "Move Task Up in Column",
    keys: ["Alt+ArrowUp"],
    group: "Triage",
    enabled: (context) => context.focusedPane === "tasks" && context.taskBoardActive && (context.selectedTaskStatus === "open" || context.selectedTaskStatus === "in_progress") && !context.selectedTaskIsNote && !context.composerActive,
    run: (context) => complete(() => context.moveSelectedTaskInColumn(-1)),
  },
  {
    id: "tasks.moveDownInColumn",
    title: "Move Task Down in Column",
    keys: ["Alt+ArrowDown"],
    group: "Triage",
    enabled: (context) => context.focusedPane === "tasks" && context.taskBoardActive && (context.selectedTaskStatus === "open" || context.selectedTaskStatus === "in_progress") && !context.selectedTaskIsNote && !context.composerActive,
    run: (context) => complete(() => context.moveSelectedTaskInColumn(1)),
  },
  {
    id: "tasks.nextColumn",
    title: "Next Board Column",
    keys: ["ArrowRight"],
    group: "Navigation",
    repeatable: true,
    enabled: (context) => context.focusedPane === "tasks" && context.taskBoardActive && !context.composerActive,
    run: (context) => complete(() => context.selectAdjacentTaskColumn(1)),
  },
  {
    id: "tasks.previousColumn",
    title: "Previous Board Column",
    keys: ["ArrowLeft"],
    group: "Navigation",
    repeatable: true,
    enabled: (context) => context.focusedPane === "tasks" && context.taskBoardActive && !context.composerActive,
    run: (context) => complete(() => context.selectAdjacentTaskColumn(-1)),
  },
  {
    id: "tasks.toggleLayout",
    title: "Toggle Task Board",
    keys: ["v"],
    group: "Navigation",
    enabled: (context) => context.focusedPane === "tasks" && !context.composerActive,
    run: (context) => complete(context.toggleTaskLayout),
  },
  {
    id: "tasks.nextView",
    title: "Next Task View",
    keys: ["Tab"],
    group: "Navigation",
    enabled: (context) => context.focusedPane === "tasks" && !context.composerActive,
    run: (context) => complete(() => context.cycleTaskView(1)),
  },
  {
    id: "contacts.nextView",
    title: "Next Contacts View",
    keys: ["Tab"],
    group: "Navigation",
    enabled: (context) => context.focusedPane === "contacts" && !context.composerActive,
    run: (context) => complete(() => context.cycleContactsView(1)),
  },
  {
    id: "contacts.previousView",
    title: "Previous Contacts View",
    keys: ["Shift+Tab"],
    group: "Navigation",
    enabled: (context) => context.focusedPane === "contacts" && !context.composerActive,
    run: (context) => complete(() => context.cycleContactsView(-1)),
  },
  {
    id: "tasks.focusGoals",
    title: "Go to Goals",
    keys: ["g then g"],
    group: "Navigation",
    enabled: (context) => context.focusedPane === "tasks" && !context.composerActive,
    run: (context) => complete(context.focusGoals),
  },
  {
    id: "tasks.linkGoal",
    title: "Link Task to a Goal",
    keys: ["Shift+g"],
    group: "Triage",
    enabled: (context) => context.focusedPane === "tasks" && context.selectedTaskStatus !== null && !context.selectedTaskIsNote && !context.composerActive,
    run: (context) => complete(context.linkTaskToGoal),
  },
  {
    id: "tasks.previousView",
    title: "Previous Task View",
    keys: ["Shift+Tab"],
    group: "Navigation",
    enabled: (context) => context.focusedPane === "tasks" && !context.composerActive,
    run: (context) => complete(() => context.cycleTaskView(-1)),
  },
  {
    id: "message.next",
    title: "Next Message",
    keys: ["n", "ArrowRight"],
    group: "Navigation",
    repeatable: true,
    enabled: (context) => context.focusedPane === "mail" && context.canNavigateMessages && !context.composerActive,
    run: (context) => complete(context.selectNextMessage),
  },
  {
    id: "message.previous",
    title: "Previous Message",
    keys: ["p", "ArrowLeft"],
    group: "Navigation",
    repeatable: true,
    enabled: (context) => context.focusedPane === "mail" && context.canNavigateMessages && !context.composerActive,
    run: (context) => complete(context.selectPreviousMessage),
  },
  {
    id: "thread.archive",
    title: "Archive",
    keys: ["e"],
    group: "Triage",
    enabled: (context) => !context.composerActive && (context.sampleInbox
      ? workspaceCommandAvailable("thread.archive")
      : isThreadMailbox(context) && hasThreadTarget(context)),
    run: (context) => context.sampleInbox
      ? complete(() => runWorkspaceCommand("thread.archive"))
      : context.archiveSelected(),
    undo: undoResult,
  },
  {
    id: "thread.unarchive",
    title: "Mark Not Done",
    keywords: ["unarchive", "undo archive"],
    keys: ["Shift+e"],
    group: "Triage",
    enabled: (context) =>
      !context.composerActive && (context.sampleInbox
        ? workspaceCommandAvailable("thread.unarchive")
        : isThreadMailbox(context) && ((context.selectedId !== null && context.selectedArchived) || context.canUndoArchive)),
    run: (context) => {
      if (context.sampleInbox) return complete(() => runWorkspaceCommand("thread.unarchive"));
      return context.selectedId !== null && context.selectedArchived
        ? context.markNotDoneSelected()
        : complete(context.undoLastAction);
    },
    undo: undoResult,
  },
  {
    id: "thread.check",
    title: "Select for Batch Actions",
    keys: ["x"],
    group: "Triage",
    enabled: (context) => context.focusedPane === "mail" && context.selectedId !== null && isThreadMailbox(context) && !context.composerActive,
    run: (context) => complete(context.toggleCheckedSelected),
  },
  {
    id: "thread.trash",
    title: "Trash",
    keys: ["#"],
    group: "Triage",
    enabled: (context) =>
      hasThreadTarget(context) && !context.selectedTrashed && isThreadMailbox(context) && !context.composerActive,
    run: (context) => context.trashSelected(),
    undo: undoResult,
  },
  {
    id: "thread.untrash",
    title: "Restore",
    keys: [],
    group: "Triage",
    enabled: (context) =>
      context.selectedId !== null && context.selectedTrashed && isThreadMailbox(context) && !context.composerActive,
    run: (context) => context.restoreSelected(),
    undo: undoResult,
  },
  {
    id: "thread.spam",
    title: "Mark Spam",
    keys: ["!"],
    group: "Triage",
    enabled: (context) => hasThreadTarget(context) && isThreadMailbox(context) && !context.composerActive && !context.selectedSpam,
    run: (context) => context.markSpamSelected(),
    undo: undoResult,
  },
  {
    // Shares "!" with Mark Spam: only one of the two is enabled at a time.
    id: "thread.notSpam",
    title: "Not Spam",
    keys: ["!"],
    keywords: ["unblock", "restore", "inbox"],
    group: "Triage",
    enabled: (context) => hasThreadTarget(context) && isThreadMailbox(context) && !context.composerActive && context.selectedSpam,
    run: (context) => context.notSpamSelected(),
    undo: undoResult,
  },
  {
    id: "thread.read",
    title: "Toggle Read",
    keys: ["u"],
    group: "Triage",
    enabled: (context) => !context.composerActive && (context.sampleInbox
      ? workspaceCommandAvailable("thread.read")
      : isThreadMailbox(context) && hasThreadTarget(context)),
    run: (context) => context.sampleInbox
      ? complete(() => runWorkspaceCommand("thread.read"))
      : context.toggleReadSelected(),
    undo: undoResult,
  },
  {
    id: "thread.unsubscribe",
    title: "Unsubscribe",
    keys: ["Mod+u"],
    group: "Triage",
    enabled: (context) => context.canUnsubscribe && isThreadMailbox(context) && !context.composerActive,
    run: (context) => complete(context.unsubscribeSelected),
  },
  {
    id: "thread.star",
    title: "Toggle Star",
    keys: ["s"],
    group: "Triage",
    enabled: (context) => !context.composerActive && (context.sampleInbox
      ? workspaceCommandAvailable("thread.star")
      : isThreadMailbox(context) && hasThreadTarget(context)),
    run: (context) => context.sampleInbox
      ? complete(() => runWorkspaceCommand("thread.star"))
      : context.toggleStarSelected(),
    undo: undoResult,
  },
  {
    id: "thread.toggleOlderMessages",
    title: "Expand Message",
    keys: ["o"],
    group: "Triage",
    enabled: (context) => context.selectedId !== null && isThreadMailbox(context) && !context.composerActive,
    run: (context) => complete(context.toggleOlderMessagesExpanded),
  },
  {
    id: "thread.pageDown",
    title: "Scroll Message Down",
    keys: ["Space"],
    group: "Navigation",
    repeatable: true,
    enabled: (context) => context.focusedPane === "mail" && context.selectedId !== null && !context.composerActive,
    run: (context) => complete(context.pageMessageDown),
  },
  {
    id: "thread.pageUp",
    title: "Scroll Message Up",
    keys: ["Shift+Space"],
    group: "Navigation",
    repeatable: true,
    enabled: (context) => context.focusedPane === "mail" && context.selectedId !== null && !context.composerActive,
    run: (context) => complete(context.pageMessageUp),
  },
  {
    id: "thread.summarize",
    title: "Get Brief",
    keys: ["i"],
    group: "Triage",
    enabled: (context) =>
      context.selectedId !== null && isThreadMailbox(context) && !context.composerActive && context.aiSummaryAvailable,
    run: (context) => context.summarizeSelected(),
  },
  {
    id: "labels.open",
    title: "Manage Labels",
    keys: ["l"],
    group: "Triage",
    enabled: (context) => hasThreadTarget(context) && isThreadMailbox(context) && !context.composerActive,
    run: (context) => complete(context.openLabels),
  },
  {
    id: "search.focus",
    title: "Search Current View", keywords: ["mail", "notes", "contacts", "files"],
    keys: ["/"],
    group: "Application",
    enabled: () => true,
    run: (context) => complete(context.focusSearch),
  },
  {
    id: "palette.open",
    title: "Command Palette",
    keys: ["Mod+k"],
    group: "Application",
    enabled: () => true,
    run: (context) => complete(context.openPalette),
  },
  {
    id: "shortcuts.open",
    title: "Keyboard Shortcuts",
    keys: ["?"],
    group: "Application",
    enabled: () => true,
    run: (context) => complete(context.openShortcutHelp),
  },
  {
    id: "help.open",
    title: "Help and Documentation",
    keywords: ["help", "docs", "support", "troubleshooting", "guide"],
    keys: [],
    group: "Application",
    enabled: () => true,
    run: () => complete(() => { void openDocs(); }),
  },
  {
    id: "gettingStarted.open",
    title: "Getting Started",
    keywords: ["onboarding", "setup", "checklist", "help", "docs"],
    keys: [],
    group: "Application",
    enabled: () => true,
    run: (context) => complete(context.openGettingStarted),
  },
  {
    id: "calendar.today",
    title: "Go to Today or Toggle Schedule",
    keywords: ["calendar", "notes", "today", "schedule"],
    keys: ["t"],
    group: "Application",
    enabled: (context) => !context.composerActive,
    run: (context) => complete(() => context.focusedPane === "calendar" ? runWorkspaceCommand("calendar.goToday")
      : context.focusedPane === "notes" ? runWorkspaceCommand("notes.goToday")
      : context.focusedPane === "today" ? runWorkspaceCommand("today.goToday")
      : context.toggleSchedule()),
  },
  {
    id: "view.today",
    title: "Go to Today View",
    keywords: ["overview", "agenda", "dashboard", "home"],
    keys: ["0"],
    group: "Navigation",
    enabled: (context) => !context.composerActive,
    run: (context) => complete(() => context.openTodayView?.()),
  },
  {
    id: "view.mail",
    title: "Go to Mail View",
    keys: ["1"],
    group: "Navigation",
    enabled: (context) => !context.composerActive,
    run: (context) => complete(context.openMailView),
  },
  {
    id: "view.calendar",
    title: "Go to Calendar View",
    keys: ["2"],
    group: "Navigation",
    enabled: (context) => !context.composerActive,
    run: (context) => complete(context.openCalendarView),
  },
  {
    id: "view.tasks",
    title: "Go to Tasks View",
    keys: ["3"],
    group: "Navigation",
    enabled: (context) => !context.composerActive,
    run: (context) => complete(context.openTasksView),
  },
  {
    id: "view.notes", title: "Go to Notes View", keys: ["4"], group: "Navigation",
    enabled: (c) => !c.composerActive, run: (c) => complete(() => c.openNotesView?.()),
  },
  {
    id: "notes.add", title: "Add to Note…", keys: ["w"], group: "Application",
    keywords: ["quote", "passage", "selection", "attachment", "image", "file", "capture", "link", "today's note", "meeting note"],
    // Opens a dialog for the message being read; the write happens when the dialog is submitted.
    enabled: (c) => c.focusedPane === "mail" && c.selectedId !== null && isThreadMailbox(c) && !c.composerActive && Boolean(c.addToNote),
    run: (c) => complete(() => c.addToNote?.()), undo: undoResult,
  },
  {
    id: "notes.meeting", title: "Add Meeting to Daily Note", keywords: ["add note", "meeting notes", "calendar", "event"], keys: [], group: "Application",
    enabled: (c) => !c.composerActive && Boolean(c.addMeetingNote), run: (c) => complete(() => c.addMeetingNote?.()),
  },
  {
    id: "meetings.prepare", title: "Prepare for Meeting", keywords: ["meeting prep", "agenda", "previous notes", "calendar", "event"], keys: ["p"], group: "Application",
    // On Today: the meeting in focus, else the next one. In Calendar: the event whose details are open.
    enabled: (c) => !c.composerActive && (c.focusedPane === "today" || (c.focusedPane === "calendar" && Boolean(c.prepareMeeting))),
    run: (c) => complete(() => c.focusedPane === "today" ? runWorkspaceCommand("meetings.prepare") : c.prepareMeeting?.()),
  },
  // No single-key shortcuts: these stay in the palette.
  {
    id: "recording.start", title: "Start Recording", keywords: ["record", "meeting", "microphone", "audio"], keys: [], group: "Application",
    enabled: (c) => !c.composerActive && Boolean(c.recording?.enabled) && c.recording?.state === "idle", run: (c) => complete(() => c.recording?.start()),
  },
  {
    id: "recording.stop", title: "Stop Recording", keywords: ["record", "meeting", "end"], keys: [], group: "Application",
    enabled: (c) => !c.composerActive && Boolean(c.recording) && c.recording?.state !== "idle", run: (c) => complete(() => c.recording?.stop()),
  },
  {
    id: "recording.pause", title: "Pause Recording", keywords: ["record", "meeting"], keys: [], group: "Application",
    enabled: (c) => !c.composerActive && c.recording?.state === "recording", run: (c) => complete(() => c.recording?.pause()),
  },
  {
    id: "recording.resume", title: "Resume Recording", keywords: ["record", "meeting", "continue"], keys: [], group: "Application",
    enabled: (c) => !c.composerActive && c.recording?.state === "paused", run: (c) => complete(() => c.recording?.resume()),
  },
  {
    id: "recording.reviewLast", title: "Review Last Recording", keywords: ["record", "meeting", "review", "transcript", "recap"], keys: [], group: "Application",
    enabled: (c) => !c.composerActive && Boolean(c.recording?.reviewLast), run: (c) => complete(() => c.recording?.reviewLast?.()),
  },
  {
    id: "notes.today", title: "Open Today's Note", keywords: ["daily", "journal", "notes"], keys: [], group: "Navigation",
    enabled: (c) => !c.composerActive && Boolean(c.openTodaysNote), run: (c) => complete(() => c.openTodaysNote?.()),
  },
  {
    id: "view.contacts",
    title: "Go to Contacts Address Book",
    keys: ["5"],
    group: "Navigation",
    enabled: (context) => !context.composerActive,
    run: (context) => complete(context.openContactsView),
  },
  {
    id: "view.files", title: "Go to Files View", keys: ["6"], group: "Navigation",
    enabled: (context) => !context.composerActive,
    run: (context) => complete(() => context.openFilesView?.()),
  },
  {
    id: "view.agents", title: "Go to Agents View", keys: ["7"], group: "Navigation",
    enabled: (c) => !c.composerActive, run: (c) => complete(() => c.openAgentsView?.()),
  },
  {
    id: "view.keepInTouch",
    title: "Go to Keep in Touch",
    keys: [],
    group: "Navigation",
    enabled: (context) => !context.composerActive,
    run: (context) => complete(context.openKeepInTouchView),
  },
  {
    id: "view.contactGroups",
    title: "Go to Contact Groups",
    keys: [],
    group: "Navigation",
    enabled: (context) => !context.composerActive,
    run: (context) => complete(context.openContactGroupsView),
  },
  {
    id: "tasks.open",
    title: "Open Tasks",
    keys: ["g then k"],
    group: "Navigation",
    enabled: (context) => !context.composerActive,
    run: (context) => complete(context.openTasks),
  },
  {
    id: "tasks.new",
    title: "Add Task From Conversation",
    keys: ["d"],
    group: "Application",
    keywords: ["new", "create", "todo", "email", "message", "thread", "today"],
    enabled: (context) => (context.focusedPane === "tasks" || (context.focusedPane === "today" && workspaceCommandAvailable("today.addTask")) || (context.focusedPane === "mail" && context.selectedId !== null)) && !context.composerActive,
    run: (context) => complete(() => context.focusedPane === "today" ? runWorkspaceCommand("today.addTask") : context.newTask()),
  },
  {
    id: "actions.open",
    title: "Get Suggestions",
    keys: ["Shift+a", "Mod+Shift+j"],
    group: "Application",
    enabled: (context) => context.focusedPane === "mail" && isThreadMailbox(context) && context.selectedId !== null && !context.composerActive && context.aiBriefEnabled,
    run: (context) => complete(context.getSuggestions),
  },
  {
    id: "chat.open",
    title: "Ask About This Conversation",
    keys: ["q", "Mod+j"],
    group: "Application",
    enabled: (context) => context.selectedId !== null && !context.composerActive && context.focusedPane === "mail" && isThreadMailbox(context) && context.aiChatEnabled,
    run: (context) => complete(context.openThreadChat),
  },
  {
    id: "mail.refresh",
    title: "Refresh Mail",
    keys: ["Mod+r"],
    group: "Application",
    enabled: (context) => !context.calendarOnly,
    run: (context) => complete(context.refresh),
  },
  {
    id: "filter.unread",
    title: "Toggle Unread Filter",
    keys: ["Shift+u"],
    group: "Application",
    enabled: (context) => isThreadMailbox(context) && !context.composerActive,
    run: (context) => complete(() => context.toggleMessageFilter("unread")),
  },
  {
    id: "filter.starred",
    title: "Toggle Starred Filter",
    keys: ["Shift+s"],
    group: "Application",
    enabled: (context) => isThreadMailbox(context) && !context.composerActive,
    run: (context) => complete(() => context.toggleMessageFilter("starred")),
  },
  {
    id: "filter.important",
    title: "Toggle Important Filter",
    keys: ["Shift+i"],
    group: "Application",
    enabled: (context) => isThreadMailbox(context) && !context.composerActive,
    run: (context) => complete(() => context.toggleMessageFilter("important")),
  },
  {
    id: "filter.noReply",
    title: "Toggle No Reply Filter",
    keys: ["Shift+r"],
    group: "Application",
    enabled: (context) => isThreadMailbox(context) && !context.composerActive,
    run: (context) => complete(() => context.toggleMessageFilter("noReply")),
  },
  {
    id: "settings.open",
    title: "Open Settings",
    keys: ["Mod+,"],
    group: "Application",
    enabled: () => true,
    run: (context) => complete(context.openSettings),
  },
  {
    id: "font.increase",
    title: "Increase Font Size",
    keys: ["Mod+=", "Mod++"],
    group: "Application",
    repeatable: true,
    enabled: () => true,
    run: (context) => complete(context.increaseFontSize),
  },
  {
    id: "font.decrease",
    title: "Decrease Font Size",
    keys: ["Mod+-"],
    group: "Application",
    repeatable: true,
    enabled: () => true,
    run: (context) => complete(context.decreaseFontSize),
  },
  {
    id: "theme.toggle",
    title: "Toggle Light/Dark Mode",
    keywords: ["theme", "appearance", "dark mode", "light mode"],
    keys: ["Mod+d"],
    group: "Application",
    enabled: () => true,
    run: (context) => complete(context.toggleTheme),
  },
  {
    id: "action.undo",
    title: "Undo Last Action",
    keys: ["z", "Mod+z"],
    group: "Application",
    enabled: (context) => (context.canUndoAction || context.canUndoSend) && !context.composerActive,
    run: (context) => complete(context.undoLastAction),
  },
];

export function labelCommand(labelId: string, labelName: string, value: boolean): Command {
  return {
    id: value ? "thread.label.add" : "thread.label.remove",
    title: `${value ? "Add" : "Remove"} Label ${labelName}`,
    keys: [],
    group: "Triage",
    enabled: (context) => context.selectedId !== null && isThreadMailbox(context) && !context.composerActive,
    run: (context) => context.setLabelSelected(labelId, labelName, value),
    undo: undoResult,
  };
}

/** One entry per connected account, `Mod+1`..`Mod+9` bound by sort order. */
export function accountCommand(email: string, index: number): Command {
  return {
    id: `account.switch.${email}`,
    title: `Switch to ${email}`,
    keys: index < 9 ? [`Mod+${index + 1}`] : [],
    group: "Application",
    enabled: () => true,
    run: (context) => complete(() => context.switchAccount(email)),
  };
}

/** One entry per user-defined split inbox, reachable from the command palette alongside the sidebar. */
export function splitInboxCommand(splitInbox: Pick<SplitInbox, "id" | "name">): Command {
  return {
    id: `mailbox.split.${splitInbox.id}`,
    title: `Go to ${splitInbox.name}`,
    keys: [],
    group: "Navigation",
    enabled: (context) => !context.composerActive,
    run: (context) => complete(() => context.openSplitInbox(splitInbox.id)),
  };
}

export function showAllAccountsCommand(): Command {
  return {
    id: "account.showAll",
    title: "Show All Accounts",
    keys: ["Mod+0"],
    group: "Application",
    enabled: () => true,
    run: (context) => complete(context.showAllAccounts),
  };
}

export function matchesShortcut(event: KeyboardEvent, key: string): boolean {
  let base = key;
  const expectsAlt = base.startsWith("Alt+");
  if (expectsAlt) base = base.slice(4);
  const expectsMod = base.startsWith("Mod+");
  if (expectsMod) base = base.slice(4);
  const expectsShift = base.startsWith("Shift+");
  if (expectsShift) base = base.slice(6);
  const shiftedSymbolCode = base === "#"
    ? "Digit3"
    : base === "!"
      ? "Digit1"
      : null;
  const implicitSymbolShift = event.shiftKey && (
    (base === "+" && event.key === "+") ||
    (base === "=" && event.key === "=") ||
    (shiftedSymbolCode !== null && (event.key === base || event.code === shiftedSymbolCode))
  );
  const questionMark = base === "?" && (
    event.key === "?" || (event.key === "/" && event.shiftKey)
  );
  const spaceKey = base === "Space" && event.code === "Space";
  const shiftedDigit = expectsShift && /^\d$/.test(base) && event.code === `Digit${base}`;
  const shiftMatches = expectsShift
    ? event.shiftKey
    : base === "?" || implicitSymbolShift || !event.shiftKey;
  const shiftedSymbol = shiftedSymbolCode !== null && (
    event.key === base || (event.shiftKey && event.code === shiftedSymbolCode)
  );
  const baseMatches = questionMark || spaceKey || shiftedDigit || shiftedSymbol || event.key.toLocaleLowerCase() === base.toLocaleLowerCase();
  return baseMatches
    && shiftMatches
    && (event.ctrlKey || event.metaKey) === expectsMod
    && event.altKey === expectsAlt;
}

export function shortcutSteps(key: string): string[] {
  return key.split(/\s+then\s+/i);
}

export function isEditableTarget(target: EventTarget | null): boolean {
  if (!(target instanceof HTMLElement)) return false;
  return (
    target.isContentEditable ||
    target.tagName === "INPUT" ||
    target.tagName === "TEXTAREA" ||
    target.tagName === "SELECT"
  );
}
