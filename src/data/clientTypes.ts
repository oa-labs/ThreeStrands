import type { MessageFilterKind } from "../messageFilters";
import type { AiRequestConfig } from "../aiSettings";
import type { WritingProfile } from "../writingProfiles";
import type { NoteDocument, NoteTaskRecord, NoteReference, NoteBacklink, AddToNoteRequest, NoteAddition, UndoAddToNote } from "../noteEntities";
import type { MeetingCapture, MeetingEntry } from "../noteMeetings";
import type { AiRunConfig, InboxAgentConfig, InboxAgentId, InboxAgentsSnapshot, ProposalState, UpdateInboxAgentConfig } from "../domain";
import type { CheckedProposedTime, CheckProposedTimesRequest, FindAvailabilityRequest } from "../domain";
import type { SentInRange, DoneNote, CompletedByEmail, MessageLocation, TaskSuggestion, LinkedSend, BoardColumnStatus, SigningIdentities, SigningPreference, SigningIdentityFile, ImportedSigningIdentity } from "../domain";
import type { GmailSignature, Signature, SignatureDefaults, SignatureLibrary } from "../signatures";
import type { FileQuery, FilePage, ContextQuery, WorkspaceConversation } from "../domain";
import type { AcceptedFollowThrough, FollowThroughSave, FollowThroughUndo, DailyPlan, MeetingAgendaSave, MeetingAgendaUndo, MeetingContext, MeetingPrepBrief, MeetingPrepSelection, MeetingReadiness, MeetingSourcePreview, PlanChanges, PlanSave, PlanSaveResult, PlanSourceKind, PlanSourcePage, PrepReservation } from "../domain";
import type { PlanAddition } from "../dailyPlan";
import type {
  Account,
  ActionAnalysis,
  ActionProposal,
  AiActivity,
  AiDiagnosticSnapshot,
  AiUsageDay,
  AuthStatus,
  GoogleOAuthClientSummary,
  MicrosoftOAuthClientSummary,
  MicrosoftImapConnectRequest,
  ParsedGoogleOAuthFile,
  OrganizationSummary,
  OrgSubscriptionSummary,
  ManagedOrgChannelSummary,
  CreateManagedOrgChannelRequest,
  PublishOrgManifestResult,
  AvailabilityResult,
  MeetingAvailabilityRequest,
  MeetingAvailabilityResult,
  CalendarAccount,
  CalendarProvider,
  CalendarOption,
  CalendarOptionsListing,
  CalendarPreview,
  CreateCalendarEventRequest,
  DefaultAppRole,
  DefaultAppStatus,
  DownloadSettings,
  EventDeleteScope,
  UpdateCalendarEventRequest,
  ContactSuggestion,
  SystemContactsStatus,
  ContactFormat,
  ContactImportPreview,
  ContactImportResult,
  ContactActivity,
  ContactFiles,
  ContactGroup,
  ContactGroupRecipients,
  ContactGroupStyle,
  ContactProfile,
  CommitmentReply,
  ContactTimelineItem,
  SaveContactRequest,
  ContactEnrichmentResult,
  ContactFieldSuggestion,
  CreateTaskRequest,
  CreateGoalRequest,
  Goal,
  Label,
  MailboxUnreadCounts,
  RecoveryStatus,
  ReplyAssistContext,
  ReplyAssistResult,
  DraftReviewRequest,
  FindTimesRequest,
  TimeSearch,
  DraftReviewResult,
  SearchThreadsRequest,
  SearchReport,
  ScheduleResult,
  CreatedEventsResult,
  ScheduleEvent,
  Snippet,
  Note,
  NoteSave,
  NoteSearchHit,
  NoteSearchScope,
  NoteLinks,
  NoteTitle,
  NoteAttachment,
  NotesExportFolder,
  NotesExportOutcome,
  NotesImportOutcome,
  NotesImportSummary,
  NotesStorage,
  NoteSummary,
  SplitInbox,
  SplitInboxMatchKind,
  SummaryResult,
  ThreadBriefResult,
  ThreadChatReply,
  ThreadChatRequest,
  SyncStatus,
  Thread,
  ThreadDetail,
  ThreadPage,
  OpenPromise,
  TodayMailPage,
  ThreadTask,
  TaskAttachment,
  ThreadMutation,
  TriageEvent,
  TriageSenderStats,
  SenderHistory,
  MessageTrust,
  SenderFamiliarity,
  SenderRule,
  ThreadMutationsResult,
  MuteResult,
  AccountInboxCounts,
  UnsubscribeResult,
  UpdateTaskRequest,
  UpdateGoalRequest,
  ProposedTimeCheck,
  MailProvider,
} from "../domain";
import type {
  ImapDiscoveryResult,
  ImapCertificateChanges,
  ImapCertificateProbe,
  ImapSecurityMode,
  ImapSetupRequest,
  GmailImapSwitchPreview,
  GmailImapSplitLabelChoice,
  ImapMailboxMapping,
  ImapMailboxMappingCommit,
  ImapAttachmentDownloadMode,
  ImapSendingOptions,
  ImapConnectionSettings,
  ImapConnectionUpdate,
  SendingIdentity,
  SendingIdentityInput,
  AudioInputDevice,
  RecordingSettings,
  RecordingCapabilities,
  RecordingPermissions,
  RecordingStartRequest,
  RecordingStatus,
  RecordingsUsage,
  MeetingRecording,
  RecordingTranscript,
  MeetingRecap,
  RecapTimeRange,
  RecordingReviewContext,
  TranscriptionModelName,
  TranscriptionModelStatus,
  VocabularySuggestion,
} from "../domain";
import type { NoteLayoutEdit } from "../noteCleanup";
import type { AiProvider, AiReasoning } from "../aiSettings";
import type { CorrespondenceClient } from "../correspondence";

/**
 * Whether attachment sharing can run against the publishing destination.
 * `unchecked` means the privacy check has not passed for this destination
 * yet; the first share runs it. `message` is set for `unsupported` and
 * `failed` states and names what is needed or which step failed.
 */
export type SharingStatus = {
  state: "unconfigured" | "unsupported" | "unchecked" | "ready" | "failed";
  message: string | null;
};

/** One issued link. `linkExpiresAt` is when this link stops working;
 * `storedUntil` is when the stored copy itself is deleted. */
export type SharedLink = {
  id: string;
  filename: string;
  size: number;
  url: string;
  linkExpiresAt: string;
  storedUntil: string;
};

/** A row in the Shared Links list. Carries no URL: copying from the list
 * reissues a fresh link instead of reviving an old one. */
export type SharedLinkSummary = {
  id: string;
  filename: string;
  size: number;
  createdAt: string;
  storedUntil: string;
  deletedAt: string | null;
};

export type DemoSharingClient = {
  status(): Promise<SharingStatus>;
  shareAttachment(messageId: string, attachmentId: string): Promise<SharedLink>;
  reissueShareLink(id: string, days: number | null): Promise<SharedLink>;
  stopSharing(id: string): Promise<void>;
  listSharedLinks(): Promise<SharedLinkSummary[]>;
};

export interface MailClient extends CorrespondenceClient {
  getInboxAgentsSnapshot(accountId?: string): Promise<InboxAgentsSnapshot>;
  setInboxAgentRunnerEnabled(enabled: boolean): Promise<InboxAgentsSnapshot>;
  updateInboxAgentConfig(config: UpdateInboxAgentConfig): Promise<InboxAgentConfig>;
  runInboxAgent(agentId: InboxAgentId, aiConfig?: AiRunConfig | null, accountId?: string): Promise<InboxAgentsSnapshot>;
  runEnabledInboxAgents(aiConfig?: AiRunConfig | null, accountId?: string): Promise<InboxAgentsSnapshot>;
  resolveInboxAgentProposal(id: string, state: Extract<ProposalState, "accepted" | "dismissed">): Promise<void>;
  syncInboxAgentAiConfig(aiConfig: AiRunConfig | null): Promise<void>;
  refreshGmailAliases(account: string): Promise<import("../domain").SendingIdentity[]>;
  snoozeThreads(ids: string[], until: string): Promise<import("../domain").ConversationSnooze[]>;
  returnSnoozedThreads(ids: string[]): Promise<void>;
  restoreSnoozes(records: import("../domain").ConversationSnooze[], archivedIds: string[]): Promise<void>;
  listSnoozeRecords(accountId?: string): Promise<import("../domain").ConversationSnooze[]>;
  listSnoozedPage(accountId: string | undefined, offset: number, limit: number, filters?: MessageFilterKind[]): Promise<ThreadPage>;
  /** Omitted or `"all"` merges every connected account; a specific email scopes to just it. */
  listThreads(accountId?: string): Promise<Thread[]>;
  /** Everything except Trash — archived and inbox threads both included. */
  listAllMail(accountId?: string): Promise<Thread[]>;
  /** Only trashed threads. */
  listTrash(accountId?: string): Promise<Thread[]>;
  listThreadsPage(accountId: string | undefined, offset: number, limit: number, filters?: MessageFilterKind[]): Promise<ThreadPage>;
  listAllMailPage(accountId: string | undefined, offset: number, limit: number, filters?: MessageFilterKind[]): Promise<ThreadPage>;
  listTrashPage(accountId: string | undefined, offset: number, limit: number, filters?: MessageFilterKind[]): Promise<ThreadPage>;
  /** Starred follow-ups, including archived mail, excluding Trash and Spam. */
  listStarredPage(accountId: string | undefined, offset: number, limit: number, filters?: MessageFilterKind[]): Promise<ThreadPage>;
  /** Conversations holding a message one of the account's addresses sent, newest activity first. */
  listSentPage(accountId: string | undefined, offset: number, limit: number, filters?: MessageFilterKind[]): Promise<ThreadPage>;
  /** Conversations in which one of the account's addresses sent a message from `start` (inclusive) to `end` (exclusive), ISO times, newest own message first. */
  listSentBetween(accountId: string | undefined, start: string, end: string): Promise<SentInRange[]>;
  listAccountInboxCounts(): Promise<AccountInboxCounts>;
  /** Unread totals for the Inbox and each split inbox tab, scoped to `accountId` (merged across all when omitted). */
  mailboxUnreadCounts(accountId?: string): Promise<MailboxUnreadCounts>;
  /** Unread conversations for the Today view, split inbox matches included, newest arrival first. */
  listTodayMail(accountId?: string): Promise<TodayMailPage>;
  /** Promises in the user's sent mail from the last two weeks that nothing sent since appears to keep, newest first. */
  listOpenPromises(accountId?: string): Promise<OpenPromise[]>;
  /** Widened sent-mail promise candidates verified via Stage 2 AI classification. */
  verifyOpenPromises(accountId: string | undefined, config: AiRequestConfig): Promise<OpenPromise[]>;
  listCommitmentReplies(accountId: string | null, cachedAi: boolean): Promise<CommitmentReply[]>;
  getThread(id: string, options?: { headersOnly?: boolean }): Promise<ThreadDetail>;
  getReaderMessageBody(threadId: string, messageId: string): Promise<import("../domain").ReaderMessageBody>;
  openAttachment(messageId: string, attachmentId: string): Promise<void>;
  saveAttachment(messageId: string, attachmentId: string): Promise<void>;
  /** Fetches a remote image on the reader's behalf and resolves to a `data:` URI; see SafeMessage's `resolveImage` prop. */
  fetchRemoteImage(url: string): Promise<string>;
  /** Resolves an embedded MIME image to a `data:` URI without contacting a remote sender host. */
  fetchAttachmentImage(messageId: string, attachmentId: string): Promise<string>;
  fetchAttachmentThumbnail(messageId: string, attachmentId: string): Promise<{ dataUri: string | null; needsResize: boolean }>;
  /** A validated PNG `data:` URI picturing the attachment, or null when it has no preview (risky, too large, or not macOS). */
  filePreview(messageId: string, attachmentId: string): Promise<string | null>;
  /** Parses an iCalendar attachment natively and returns display-safe event metadata. */
  previewCalendarAttachment(messageId: string, attachmentId: string): Promise<CalendarPreview>;
  summarizeThread(
    threadId: string,
    provider: AiProvider,
    model: string,
    endpoint: string | null,
    reasoning?: AiReasoning,
  ): Promise<SummaryResult>;
  analyzeThread(
    threadId: string,
    userTimeZone: string,
    provider: AiProvider,
    model: string,
    endpoint: string | null,
  ): Promise<ActionAnalysis>;
  threadChat(request: ThreadChatRequest, provider: AiProvider, model: string, endpoint: string | null): Promise<ThreadChatReply>;
  /**
   * Drops a handled suggestion from the thread's saved suggestions for
   * `revision` (its newest message time), so it isn't offered again. Resolves
   * false when nothing saved matched, as for a suggestion from chat.
   */
  removeThreadSuggestion(threadId: string, revision: string, proposal: ActionProposal): Promise<boolean>;
  /** AI provider usage for the last `days` local days, including today. */
  aiUsageSummary(days: number): Promise<AiUsageDay[]>;
  /** The most recent AI provider requests, newest first; never email text. */
  aiActivity(limit: number): Promise<AiActivity[]>;
  aiDiagnostics(): Promise<AiDiagnosticSnapshot>;
  setAiDiagnosticCapture(enabled: boolean): Promise<AiDiagnosticSnapshot>;
  clearAiDiagnostics(): Promise<AiDiagnosticSnapshot>;
  openLogsFolder(): Promise<void>;
  briefThread(
    threadId: string,
    userTimeZone: string,
    provider: AiProvider,
    model: string,
    endpoint: string | null,
  ): Promise<ThreadBriefResult>;
  replyAssistContext(draftId: string): Promise<ReplyAssistContext>;
  draftEmailNote(request: import("../emailNoteDraft").EmailNoteDraftRequest, provider: AiProvider, model: string, endpoint: string | null, reasoning: AiReasoning): Promise<import("../emailNoteDraft").EmailNoteDraftResult>;
  suggestNoteLayout(noteId: string, request: { markdown: string; candidateLines: number[] }, provider: AiProvider, model: string, endpoint: string | null, reasoning: AiReasoning): Promise<NoteLayoutEdit[]>;
  reviewDraft(request: DraftReviewRequest, provider: AiProvider, model: string, endpoint: string | null, owner?: string): Promise<DraftReviewResult>;
  /** Reads when to meet from a draft's conversation; the calendar is searched separately. */
  findTimes(request: FindTimesRequest, provider: AiProvider, model: string, endpoint: string | null, owner?: string): Promise<TimeSearch>;
  generateReply(
    context: ReplyAssistContext,
    instruction: string,
    provider: AiProvider,
    model: string,
    endpoint: string | null,
    reasoning?: AiReasoning,
    profile?: WritingProfile,
    owner?: string,
  ): Promise<ReplyAssistResult>;
  searchThreads(request: SearchThreadsRequest, accountId?: string, filters?: MessageFilterKind[]): Promise<Thread[]>;
  countSearchThreads(request: SearchThreadsRequest, filters: MessageFilterKind[], accountId?: string): Promise<number>;
  /** Fetches Gmail search hits missing from the local cache so a subsequent local search can include historical archived mail. Returns a report of what the server search could do, for the UI to word. */
  backfillSearchThreads(query: string, accountId?: string): Promise<SearchReport>;
  mutateThread(mutation: ThreadMutation): Promise<ThreadMutationsResult | void>;
  /**
   * Applies conversation changes. Mark Spam also blocks each conversation's
   * sender and Not spam unblocks it. `undoBlocks` marks Undo of a Mark Spam:
   * the senders stay blocked except the listed blocks, which that Mark Spam
   * created. `restoreBlocks` marks Undo of a Not spam: marking spam adds no
   * new block, and the listed blocks, the ones Not spam removed, come back
   * as they were.
   */
  mutateThreads(mutations: ThreadMutation[], options?: { undoBlocks?: string[]; restoreBlocks?: SenderRule[] }): Promise<ThreadMutationsResult | void>;
  recordTriageEvent(event: TriageEvent): Promise<void>;
  listTriageSenderStats(accountId: string, limit?: number): Promise<TriageSenderStats[]>;
  /** Ranked past correspondents for compose autocomplete, built from local mail history rather than an imported address book. */
  listContactSuggestions(accountId: string, query: string, limit?: number, context?: import("../domain").RecipientContext): Promise<ContactSuggestion[]>;
  rankContactGroupCandidates(groupId: string, selectedIds: string[], emails: string[]): Promise<import("../domain").ContactGroupSuggestion[]>;
  systemContactsStatus(): Promise<SystemContactsStatus>;
  discoverSystemContacts(): Promise<SystemContactsStatus>;
  refreshSystemContacts(selectedSources?: string[]): Promise<SystemContactsStatus>;
  listContactProfiles(query?: string, limit?: number, accountId?: string): Promise<ContactProfile[]>;
  /**
   * People to invite to an event: saved contacts and correspondents, ranked
   * as in compose with `invitees` as context. Mail history comes from
   * `calendarAccount` when it is a mail account, otherwise the primary one.
   */
  listInviteeSuggestions(calendarAccount: string | null, query: string, limit: number, invitees: string[]): Promise<ContactSuggestion[]>;
  /** Resolves saved profiles first, then connected Mac contacts; unknown addresses are omitted. */
  resolveContactIds(emails: string[]): Promise<Record<string, string>>;
  getContactProfile(id: string): Promise<ContactProfile | null>;
  saveContactProfile(request: SaveContactRequest): Promise<ContactProfile>;
  /** The timezone remembered for a saved contact with this address, or null for "same as mine". */
  getContactTimeZone(email: string): Promise<string | null>;
  /** Remembers a timezone for this address, saving a contact when there is none yet; null forgets it. */
  setContactTimeZone(email: string, displayName: string | null, timeZone: string | null): Promise<void>;
  deleteContactProfile(id: string): Promise<void>;
  previewContactImport(): Promise<ContactImportPreview | null>;
  importContacts(contacts: SaveContactRequest[]): Promise<ContactImportResult>;
  exportContacts(format: ContactFormat): Promise<boolean>;
  mergeContacts(targetId: string, sourceIds: string[]): Promise<ContactProfile>;
  listContactSuppressions(): Promise<string[]>;
  setContactSuppressed(email: string, suppressed: boolean): Promise<void>;

  /** Every contact group, by name. */
  listContactGroups(): Promise<ContactGroup[]>;
  /**
   * Creates a group with optional first members. `contactIds` may name
   * `derived:<email>` contacts, which are saved first; each typed address in
   * `emails` joins as its saved contact, or as a new one.
   */
  createContactGroup(name: string, contactIds?: string[], emails?: string[], style?: ContactGroupStyle): Promise<ContactGroup>;
  /** Every group with its present members and each member's primary address, for compose. */
  listContactGroupRecipients(): Promise<ContactGroupRecipients[]>;
  renameContactGroup(id: string, name: string): Promise<ContactGroup>;
  /** Sets the name and style together; a null color or icon restores the default. */
  updateContactGroup(id: string, changes: { name: string; color: string | null; icon: string | null }): Promise<ContactGroup>;
  /** Adds members the same way `createContactGroup` resolves them. */
  addContactGroupMembers(id: string, contactIds: string[], emails?: string[]): Promise<ContactGroup>;
  removeContactGroupMembers(id: string, contactIds: string[]): Promise<ContactGroup>;
  /** Deletes the group; its contacts stay. */
  deleteContactGroup(id: string): Promise<void>;
  /** Saved contacts with keep-in-touch reminders or a birthday, soonest reminder first. */
  listKeepInTouch(): Promise<ContactProfile[]>;
  /** Sets the interval for each contact (saving `derived:<email>` contacts first), or turns reminders off with null. */
  setKeepInTouch(ids: string[], intervalDays: number | null): Promise<ContactProfile[]>;
  /** Pushes the next reminder to `until` (an ISO instant), or clears the snooze with null. */
  snoozeKeepInTouch(id: string, until: string | null): Promise<ContactProfile>;
  /** Logs a touch outside email at the current time, ending any snooze. */
  markContacted(id: string): Promise<ContactProfile>;
  contactGroupTimeline(id: string, offset?: number, limit?: number, accountId?: string): Promise<ContactTimelineItem[]>;
  contactTimeline(id: string, offset?: number, limit?: number, accountId?: string): Promise<ContactTimelineItem[]>;
  /** Counts and timing of local correspondence with a saved id or `derived:<email>`. */
  contactActivity(id: string): Promise<ContactActivity>;
  /** Stored mail from one address in one account, including automated mail. */
  senderHistory(accountId: string, email: string, limit?: number): Promise<SenderHistory>;
  /** Trust signals from a message's stored headers; null when they are not cached. */
  cachedMessageTrust(messageId: string): Promise<MessageTrust | null>;
  messageTrust(messageId: string): Promise<MessageTrust | null>;
  /** Explicitly check a message's sender signatures now, whatever the privacy setting says. */
  checkMessageTrust(messageId: string): Promise<MessageTrust | null>;
  /** How well the user knows `email`, the sender of `messageId`, who goes by `name`. */
  senderFamiliarity(messageId: string, email: string, name: string): Promise<SenderFamiliarity>;
  confirmSenderDelivery(messageId: string, linkOrigins: string[]): Promise<void>;
  forgetSenderDelivery(id: string): Promise<void>;
  listSenderRules(): Promise<SenderRule[]>;
  /** Mutes a sender in one account, marking read and archiving the listed Inbox conversations from them. */
  muteSender(accountId: string, matchKind: SenderRule["matchKind"], matchValue: string, archiveThreadIds: string[]): Promise<MuteResult>;
  deleteSenderRule(id: string): Promise<void>;
  /** Non-inline attachments the person sent, newest first. */
  contextCandidates(query: ContextQuery): Promise<WorkspaceConversation[]>;
  listFiles(query: FileQuery): Promise<FilePage>;
  fileStars(messageIds: string[]): Promise<[string, string][]>;
  /** Without an account, the message's owning account is used. */
  setFileStar(accountId: string | undefined, messageId: string, attachmentId: string, starred: boolean): Promise<void>;
  contactFiles(id: string, limit: number): Promise<ContactFiles>;
  /** Other correspondents at `domain` and their conversations, leaving out `exclude`. */
  /** Open tasks from any conversation with the contact (a saved id or `derived:<email>`). */
  listContactTasks(id: string): Promise<ThreadTask[]>;
  /** Enhances a contact from local email history. `emptyFields` lists the fields holding nothing; only those are ever suggested for, so filled fields are neither revisited nor overwritten. */
  enrichContact(id: string, provider: AiProvider, model: string, endpoint: string | null, emptyFields: ContactFieldSuggestion["field"][], searchMore?: boolean, accountId?: string, reasoning?: AiReasoning): Promise<ContactEnrichmentResult>;
  pinContact(accountId: string, email: string, displayName: string | null): Promise<void>;
  unpinContact(accountId: string, email: string): Promise<void>;
  unsubscribe(messageId: string): Promise<UnsubscribeResult>;
  /**
   * Syncs the named account, or every connected account when omitted.
   * A `catchUp` (the window coming back to the front) skips accounts synced
   * moments ago or backing off after the server refused a sync; without it,
   * every account in the requested scope syncs.
   */
  sync(options?: { catchUp?: boolean; accountId?: string }): Promise<SyncStatus>;
  flushPending(): Promise<SyncStatus>;
  syncStatus(): Promise<SyncStatus>;
  /** Accounts checking their provider for mail right now; `mail-sync-activity` events report changes. */
  mailSyncActivity(): Promise<string[]>;
  /**
   * Tells the app which account is on screen. An account still waiting for
   * its staggered startup turn starts syncing now; otherwise nothing happens.
   */
  prioritizeAccount(accountId: string): Promise<void>;
  /** Requeues every permanently failed mailbox operation for another attempt. */
  retryFailedMutations(): Promise<SyncStatus>;
  /** Clears failed-operation and quarantined-message reports once reviewed. */
  dismissSyncProblems(): Promise<SyncStatus>;
  /** `null` unless this launch had to recover the local database cache. */
  recoveryStatus(): Promise<RecoveryStatus | null>;
  googleAuthStatus(): Promise<AuthStatus>;
  listGoogleOAuthClients(): Promise<GoogleOAuthClientSummary[]>;
  pickGoogleOAuthClientFile(): Promise<ParsedGoogleOAuthFile | null>;
  stageGoogleOAuthOrgCode(code: string): Promise<ParsedGoogleOAuthFile>;
  saveStagedGoogleOAuthClient(displayName: string): Promise<GoogleOAuthClientSummary | null>;
  cancelStagedGoogleOAuthClient(): Promise<void>;
  renameGoogleOAuthClient(clientId: string, displayName: string): Promise<GoogleOAuthClientSummary>;
  deleteGoogleOAuthClient(clientId: string): Promise<void>;
  listMicrosoftOAuthClients(): Promise<MicrosoftOAuthClientSummary[]>;
  saveMicrosoftOAuthClient(clientId: string, tenantId: string, displayName: string): Promise<MicrosoftOAuthClientSummary>;
  renameMicrosoftOAuthClient(clientId: string, displayName: string): Promise<MicrosoftOAuthClientSummary>;
  deleteMicrosoftOAuthClient(clientId: string): Promise<void>;
  /** Sign in to Outlook.com / Microsoft 365 over IMAP with Microsoft OAuth and save the account. */
  connectMicrosoftImapAccount(request: MicrosoftImapConnectRequest): Promise<Account>;
  exportGoogleOAuthOrgCode(clientId: string, orgName?: string): Promise<string>;
  listOrganizations(): Promise<OrganizationSummary[]>;
  addOrganization(name: string): Promise<void>;
  removeOrganization(orgId: string): Promise<void>;
  pickOrganizationLogo(): Promise<string | null>;
  chooseOrganizationLogo(orgId: string): Promise<boolean>;
  removeOrganizationLogo(orgId: string): Promise<void>;
  setMailAccountOrganization(email: string, orgId: string | null): Promise<void>;
  listOrgSubscriptions(): Promise<OrgSubscriptionSummary[]>;
  pollOrgSubscriptionNow(orgId: string): Promise<OrgSubscriptionSummary>;
  unsubscribeOrgChannel(orgId: string): Promise<void>;
  listManagedOrgChannels(): Promise<ManagedOrgChannelSummary[]>;
  createManagedOrgChannel(request: CreateManagedOrgChannelRequest): Promise<ManagedOrgChannelSummary>;
  publishManagedOrgChannel(
    orgId: string,
    clientIds?: string[],
    rotateSigningKey?: boolean,
  ): Promise<PublishOrgManifestResult>;
  exportManagedOrgJoinCode(orgId: string, includeInlineOAuth: boolean): Promise<string>;
  deleteManagedOrgChannel(orgId: string): Promise<void>;
  connectGoogle(): Promise<SyncStatus>;
  disconnectGoogle(): Promise<void>;
  listAccounts(): Promise<Account[]>;
  /** Signs in a new account through `provider`'s OAuth flow. */
  addAccount(provider: MailProvider, oauthClientId?: string): Promise<Account>;
  /** Autodiscover IMAP/SMTP settings for an email; null = use manual setup. */
  discoverImapSettings(email: string): Promise<ImapDiscoveryResult | null>;
  /** Probe a server's TLS certificate for the cert-trust step (no login). */
  probeImapCertificate(
    host: string,
    port: number,
    security: ImapSecurityMode,
  ): Promise<ImapCertificateProbe>;
  /** Probe SMTP independently; it may use a different certificate from IMAP. */
  probeSmtpCertificate(host: string, port: number, security: ImapSecurityMode): Promise<ImapCertificateProbe>;
  /** Test the entered IMAP + SMTP settings and, on success, save the account. */
  testAndSaveImapAccount(request: ImapSetupRequest): Promise<Account>;
  previewGmailImapSwitch(email: string, password: string): Promise<GmailImapSwitchPreview>;
  switchGmailToImap(email: string, password: string, choices: GmailImapSplitLabelChoice[]): Promise<Account>;
  /** Discover a set-up IMAP account's mailboxes and propose a special-use mapping (persists the catalog). */
  discoverImapMailboxes(email: string): Promise<ImapMailboxMapping>;
  /** Persist the user's confirmed mailbox mapping (Archive choice, per-role overrides, label container). */
  commitImapMailboxMapping(commit: ImapMailboxMappingCommit): Promise<void>;
  /** Start syncing a saved IMAP account after confirming or skipping mapping review. */
  finishImapAccountSetup(email: string): Promise<void>;
  /** An IMAP account's sending options for the Settings panel (identities, sent-copy override + detection). Refuses a non-IMAP account. */
  getImapSendingOptions(account: string): Promise<ImapSendingOptions>;
  /** Replace an IMAP account's sending identities (strict validation; login stays first). Returns the saved list. */
  setImapIdentities(account: string, identities: SendingIdentityInput[]): Promise<SendingIdentity[]>;
  /** Set the "my server saves sent mail itself" override (true = don't save a copy). */
  setImapServerSavesSent(account: string, enabled: boolean): Promise<void>;
  /** Clear this device's Sent-copy detection so the next send re-detects. */
  resetImapSentCopyDetection(account: string): Promise<void>;
  /** An IMAP account's attachment download mode (automatic, all, or on_demand). */
  getImapAttachmentDownloadMode(account: string): Promise<ImapAttachmentDownloadMode>;
  /** Update an IMAP account's attachment download mode. */
  setImapAttachmentDownloadMode(account: string, mode: ImapAttachmentDownloadMode): Promise<void>;
  /** An IMAP account's non-secret server settings. Refuses a non-IMAP account. */
  getImapConnectionSettings(account: string): Promise<ImapConnectionSettings>;
  /** Probe an IMAP account's pinned servers (no login) and return any certificate that changed since it was trusted. */
  checkImapCertificateChanges(account: string): Promise<ImapCertificateChanges>;
  /** Test and save edited server settings or a new password; marks the account connected and restarts sync. */
  updateImapConnection(update: ImapConnectionUpdate): Promise<Account>;
  removeAccount(email: string): Promise<void>;
  reconnectAccount(email: string, oauthClientId?: string): Promise<Account>;
  setAccountDisplayName(email: string, displayName: string | null): Promise<void>;
  setAccountNickname(email: string, nickname: string | null): Promise<void>;
  setAccountColor(email: string, color: string): Promise<void>;
  reorderAccounts(emails: string[]): Promise<void>;
  listCalendarAccounts(): Promise<CalendarAccount[]>;
  addCalendarAccount(oauthClientId?: string, provider?: CalendarProvider): Promise<CalendarAccount>;
  reconnectCalendarAccount(
    email: string,
    options?: { oauthClientId?: string; useDefaultClient?: boolean },
  ): Promise<CalendarAccount>;
  removeCalendarAccount(email: string): Promise<void>;
  reorderCalendarAccounts(emails: string[]): Promise<void>;
  listCalendarOptions(): Promise<CalendarOptionsListing>;
  setCalendarSelection(accountId: string, calendarIds: string[]): Promise<CalendarOption[]>;
  setAvailabilityCalendarSelection(accountId: string, calendarIds: string[]): Promise<CalendarOption[]>;
  listScheduleEvents(timeMin: string, timeMax: string, timeZone: string): Promise<ScheduleResult>;
  /**
   * Meetings the user organizes with other people that were created in `[createdMin, createdMax)`, wherever
   * the meeting itself falls. Empty without a connected calendar.
   */
  listEventsCreatedBetween(createdMin: string, createdMax: string, timeZone: string): Promise<CreatedEventsResult>;
  updateCalendarResponse(event: ScheduleEvent, responseStatus: "accepted" | "declined" | "tentative"): Promise<ScheduleEvent>;
  /** Finds an invitation on the connected calendars by its iCalendar UID; null when none has it. */
  findCalendarInvitation(uid: string): Promise<ScheduleEvent | null>;
  /** The recurrence lines of a series master (`seriesId` as the app formats it); empty when none. */
  calendarSeriesRecurrence(accountId: string, calendarId: string, seriesId: string): Promise<string[]>;
  /** Places written on the user's events that contain `query`, most used first; empty for fewer than three characters. */
  searchEventLocations(query: string): Promise<string[]>;
  defaultAppStatus(): Promise<DefaultAppStatus>;
  /** Asks macOS (which confirms with the user) to make ThreeStrands the default for `role`. */
  makeDefaultApp(role: DefaultAppRole): Promise<DefaultAppStatus>;
  getDownloadSettings(): Promise<DownloadSettings>;
  chooseDownloadDirectory(): Promise<DownloadSettings>;
  resetDownloadDirectory(): Promise<DownloadSettings>;
  setDownloadPromptEachTime(prompt: boolean): Promise<DownloadSettings>;
  createCalendarEvent(request: CreateCalendarEventRequest): Promise<ScheduleEvent>;
  /** Changes an event the user organizes and notifies its guests. */
  updateCalendarEvent(request: UpdateCalendarEventRequest): Promise<ScheduleEvent>;
  /** Deletes an event the user organizes and notifies its guests. Omitted scope deletes one occurrence. */
  deleteCalendarEvent(event: ScheduleEvent, scope?: EventDeleteScope): Promise<void>;
  /** `maxPerDay` spreads the candidates across days instead of the earliest slots of one day. */
  findAvailability(request: FindAvailabilityRequest): Promise<AvailabilityResult>;
  /** The conversation's active offered-time holds, earliest first. */
  listOfferedHolds(threadId: string): Promise<import("../domain").OfferedTimeHold[]>;
  /** Releases a conversation's holds; resolves to the ones released. */
  releaseOfferedHolds(request: import("../domain").ReleaseOfferedHoldsRequest): Promise<import("../domain").OfferedTimeHold[]>;
  meetingAvailability(request: MeetingAvailabilityRequest): Promise<MeetingAvailabilityResult>;
  checkProposedTimes(request: CheckProposedTimesRequest): Promise<CheckedProposedTime[]>;
  checkProposedTime(request: { start: string; end: string; timeZone: string; driveTimeBufferMinutes?: number; inPerson?: boolean }): Promise<ProposedTimeCheck>;
  /** Lists labels for the primary account, or for the specified account when provided. */
  listLabels(accountId?: string): Promise<Label[]>;
  /** Mutates the primary account's labels, or the specified account's when provided. */
  createLabel(name: string, accountId?: string, folder?: boolean): Promise<Label>;
  updateLabel(id: string, name: string, accountId?: string): Promise<Label>;
  deleteLabel(id: string, accountId?: string): Promise<void>;
  listSplitInboxes(): Promise<SplitInbox[]>;
  createSplitInbox(name: string, matchKind: SplitInboxMatchKind, matchValue: string, accountId: string): Promise<SplitInbox>;
  updateSplitInbox(id: string, name: string): Promise<SplitInbox>;
  relinkSplitInboxLabel(id: string, labelId: string): Promise<SplitInbox>;
  deleteSplitInbox(id: string): Promise<void>;
  reorderSplitInboxes(ids: string[]): Promise<void>;
  /** Always scoped to the split's own account — see `SplitInbox.accountId`. */
  listSplitInboxPage(splitInboxId: string, offset: number, limit: number, filters?: MessageFilterKind[]): Promise<ThreadPage>;
  listGmailSignatures(account: string): Promise<GmailSignature[]>;
  importGmailSignature(account: string, signature: Signature, useAsDefault: boolean): Promise<void>;
  signatureLibrary(): Promise<SignatureLibrary>;
  /** The OS-store signing certificates for one sending address, and whether this platform has a store at all. May wait on a system prompt natively. */
  signingIdentities(address: string): Promise<SigningIdentities>;
  /** The signing preference for one sending identity (defaults when never set). */
  getSigningPreferences(account: string, address: string): Promise<SigningPreference>;
  /** Stores the signing preference for one sending identity and returns what was stored. */
  setSigningPreferences(account: string, address: string, signByDefault: boolean, certificateFingerprint: string | null): Promise<SigningPreference>;
  /** Opens the PKCS#12 file picker for a signing-certificate import and holds the picked file natively. Resolves null when the user cancels. Only on platforms whose store ThreeStrands manages. */
  chooseSigningIdentityFile(): Promise<SigningIdentityFile | null>;
  /** Imports the picked PKCS#12 file under its token with the file's password, storing the certificate and key in the secret store. A wrong password rejects and keeps the pick so the user can retry. */
  importSigningIdentity(token: string, password: string): Promise<ImportedSigningIdentity>;
  /** Removes one app-held signing certificate (and its key) by fingerprint, clearing any preference pinned to it. */
  removeSigningIdentity(fingerprint: string): Promise<void>;
  saveSignature(signature: Signature): Promise<void>;
  deleteSignature(id: string): Promise<void>;
  saveSignatureDefaults(defaults: SignatureDefaults): Promise<void>;
  deleteSignatureDefaults(account: string, address: string): Promise<void>;
  noteLinkChoices(kind: NoteReference["kind"], query: string): Promise<import("../noteLinkChoices").NoteLinkChoice[]>;
  resolveNoteEvent(reference: NoteReference): Promise<ScheduleEvent | null>;
  noteDocument(id: string): Promise<NoteDocument>;
  noteTaskWarnings(): Promise<[string, string, string][]>;
  listNoteTasks(completed?: { start: string; end: string }): Promise<NoteTaskRecord[]>;
  patchNoteItem(id: string, marker: string, expected: string, checked?: boolean, task?: boolean): Promise<Note>;
  noteBacklinks(reference: NoteReference): Promise<NoteBacklink[]>;
  /** Meeting Recording settings; device-local, so never part of settings transfer. */
  recordingSettings(): Promise<RecordingSettings>;
  setRecordingSettings(settings: RecordingSettings): Promise<void>;
  /** Whether this device can record; `supported` is false off macOS. */
  recordingCapabilities(): Promise<RecordingCapabilities>;
  recordingInputDevices(): Promise<AudioInputDevice[]>;
  openSystemAudioSettings(): Promise<void>;
  recordingStatus(): Promise<RecordingStatus>;
  startRecording(request: RecordingStartRequest): Promise<RecordingStatus>;
  continueRecording(recordingId: string): Promise<RecordingStatus>;
  pauseRecording(): Promise<RecordingStatus>;
  resumeRecording(): Promise<RecordingStatus>;
  stopRecording(): Promise<RecordingStatus>;
  /** The recordings of one event occurrence, newest first. */
  listRecordings(eventRef: NoteReference): Promise<MeetingRecording[]>;
  deleteRecording(id: string): Promise<void>;
  /** Dismisses the recording's review (Don't Review); the recording, its audio, and its transcript stay. */
  dismissRecordingReview(id: string): Promise<void>;
  /** Deletes the audio but keeps the recording and anything made from it. */
  deleteRecordingAudio(id: string): Promise<void>;
  recordingsUsage(): Promise<RecordingsUsage>;
  deleteAllRecordingAudio(): Promise<void>;
  deleteAllRecordings(): Promise<void>;
  transcriptionModels(): Promise<TranscriptionModelStatus[]>;
  /** Starts the download in the background; progress arrives as `transcription-models-changed`. */
  downloadTranscriptionModel(model: TranscriptionModelName): Promise<void>;
  cancelTranscriptionModelDownload(model: TranscriptionModelName): Promise<void>;
  deleteTranscriptionModel(model: TranscriptionModelName): Promise<void>;
  /** Queues a recorded, interrupted, or failed recording whose audio still exists. */
  transcribeRecording(id: string): Promise<void>;
  recordingTranscript(id: string): Promise<RecordingTranscript>;
  suggestRecordingVocabulary(): Promise<VocabularySuggestion[]>;
  cloudTranscribeRecording(
    id: string,
    provider: AiProvider,
    model: string,
    endpoint: string | null,
    diarize: boolean,
    customEndpointId?: string | null,
  ): Promise<RecordingTranscript>;
  latestTranscribedRecording(): Promise<MeetingRecording | null>;
  recordingReviewContext(id: string): Promise<RecordingReviewContext>;
  summarizeRecording(
    id: string,
    provider: AiProvider,
    model: string,
    endpoint: string | null,
    reasoning?: AiReasoning,
    includeMyNotes?: boolean,
    range?: RecapTimeRange | null,
    summaryInstructions?: string | null,
  ): Promise<MeetingRecap>;
  /** Asks the system for microphone access now; resolves with the answer. */
  requestRecordingPermissions(): Promise<RecordingPermissions>;
  /** Stops the recording and lets the app's quit continue. */
  confirmRecordingQuit(): Promise<void>;
  /** Local context for preparing one meeting; `mailScope` overrides the calendar's own mail account. */
  meetingContext(reference: NoteReference, mailScope?: string[] | null): Promise<MeetingContext>;
  /** Native preview of the bounded local sources for an AI meeting preparation brief. */
  meetingSourcePreview(reference: NoteReference, mailScope?: string[] | null, selection?: MeetingPrepSelection | null): Promise<MeetingSourcePreview>;
  /** Generates a source-cited AI meeting brief from the reviewed local sources. */
  prepareMeetingBrief(
    reference: NoteReference,
    mailScope: string[] | null,
    selection: MeetingPrepSelection | null,
    expectedPayloadRevision: string,
    provider: AiProvider,
    model: string,
    endpoint: string | null,
    reasoning?: AiReasoning,
  ): Promise<MeetingPrepBrief>;
  /** Guarded insertion of accepted agenda items into a meeting note or daily note, idempotent per `operationId`. */
  saveMeetingAgenda(
    reference: NoteReference,
    noteId: string | null,
    date: string,
    expectedRevision: string | null,
    operationId: string,
    entry: MeetingEntry,
    items: string[],
  ): Promise<MeetingAgendaSave>;
  /** Removes the exact agenda text `operationId` inserted while the note is unchanged since. */
  undoMeetingAgenda(operationId: string): Promise<MeetingAgendaUndo>;
  /** Counts for up to 50 meetings, such as a day's. */
  meetingReadiness(references: NoteReference[], mailScope?: string[] | null): Promise<MeetingReadiness[]>;
  /** Reserve Prep Time: a prep task under the meeting's line in `date`'s note, adding the line when needed. */
  reserveMeetingPrep(date: string, expected: string | null, entry: MeetingEntry): Promise<PrepReservation>;
  /** Review Follow-through: appends the accepted items to one of the occurrence's notes, if it is still at `expectedRevision`. Retrying with the same `operationId` returns the first result without writing again. */
  saveMeetingFollowThrough(reference: NoteReference, destination: { noteId: string }, expectedRevision: string, operationId: string, accepted: AcceptedFollowThrough): Promise<FollowThroughSave>;
  /** Saves an ad-hoc recording's follow-through section under `## Meetings` in `date`'s daily note (or into a dedicated backlinked meeting note when `linkNote` is true). */
  saveAdhocFollowThrough(date: string, timeLabel: string, expectedRevision: string | null, operationId: string, accepted: AcceptedFollowThrough, linkNote?: boolean): Promise<FollowThroughSave>;
  /** Removes exactly the section `operationId` saved, while its note is unchanged since. */
  undoMeetingFollowThrough(operationId: string): Promise<FollowThroughUndo>;
  /** The plan in `date`'s daily note with each item's state. */
  dailyPlan(date: string): Promise<DailyPlan>;
  /** Adds items after the plan's existing ones; links already there are reported in `already`. */
  addToDailyPlan(date: string, expected: string | null, additions: PlanAddition[]): Promise<PlanSave>;
  removeFromDailyPlan(date: string, expected: string | null, key: string): Promise<PlanSave>;
  /** Plan Today's save: every change in one guarded write, with a local receipt under `operationId` so a retry returns the first result. */
  saveDailyPlan(date: string, expected: string | null, operationId: string, changes: PlanChanges): Promise<PlanSaveResult>;
  /** Restores the body a plan save replaced, while the note is still as that save left it. */
  undoDailyPlanSave(date: string, operationId: string): Promise<Note>;
  /** One page of plan candidates; `accountId` scopes the mail sources. */
  planSources(date: string, source: PlanSourceKind, accountId?: string | null, cursor?: string | null): Promise<PlanSourcePage>;
  resolveNoteConversation(reference: NoteReference): Promise<string | null>;
  /** The contact a contact reference opens, or null when this device has none. */
  resolveNoteContact(reference: NoteReference): Promise<string | null>;
  /** Appends a passage of a message, a link to its conversation, and copies of its files to a note in one guarded write. */
  addToNote(request: AddToNoteRequest): Promise<NoteAddition>;
  /** Takes an addition back while its note is as the addition left it. */
  undoAddToNote(request: UndoAddToNote): Promise<Note>;
  /** Writes a meeting's line into `date`'s daily note, if that note is still at `expected`. */
  addMeetingToDailyNote(date: string, entry: MeetingEntry): Promise<MeetingCapture>;
  listRecentNotes(limit: number): Promise<NoteSummary[]>;
  listStarredNotes(limit: number): Promise<NoteSummary[]>;
  listPublishedNotes(limit: number): Promise<NoteSummary[]>;
  setNoteStarred(id: string, starred: boolean): Promise<Note>;
  setNoteExcludeFromAi(id: string, excluded: boolean): Promise<Note>;
  /** New non-daily notes and starred notes last edited in `[start, end)`, ISO times, newest first, once per note and outside Trash. */
  listNotesDoneBetween(start: string, end: string, limit: number): Promise<DoneNote[]>;
  getNote(id: string): Promise<Note | null>;
  getDailyNote(date: string): Promise<Note | null>;
  createNote(title: string, body: string): Promise<Note>;
  /** Saves only if the note is still at `expectedUpdatedAt`. */
  updateNote(id: string, title: string, body: string, expectedUpdatedAt: string): Promise<NoteSave>;
  /** Saves only if the day is still as the edit found it: its note's `updatedAt`, or null for no note. */
  saveDailyNote(date: string, body: string, expectedUpdatedAt: string | null): Promise<NoteSave>;
  recordNoteVisit(id: string): Promise<void>;
  searchNotes(query: string, limit: number, scope?: NoteSearchScope): Promise<NoteSearchHit[]>;
  /** Regular notes whose titles contain `query`, for the `[[` picker. */
  suggestNoteTitles(query: string, limit: number): Promise<NoteTitle[]>;
  /** The note a `[[link]]` to `title` opens, matched ignoring case and spacing. */
  findNoteByTitle(title: string): Promise<NoteTitle | null>;
  noteLinks(id: string): Promise<NoteLinks>;
  notesStorage(): Promise<NotesStorage>;
  /** Asks for a folder to export notes to; null when the user cancels. The folder stays native-side. */
  chooseNotesExportFolder(): Promise<NotesExportFolder | null>;
  /** Writes every note outside Trash to the chosen folder; `replace` confirms replacing an earlier export. */
  exportNotes(replace: boolean): Promise<NotesExportOutcome>;
  /** Asks for a folder of Markdown notes and reads it without writing; null when the user cancels. The folder stays native-side. */
  chooseNotesImportFolder(): Promise<NotesImportSummary | null>;
  /** Imports the folder last read by `chooseNotesImportFolder`. */
  importNotes(): Promise<NotesImportOutcome>;
  /** Chooses a Markdown file and adds it as a new regular note. Null on cancel. */
  importNoteFile(): Promise<Note | null>;
  /** Notes in Trash, most recently trashed first. */
  listTrashedNotes(limit: number): Promise<NoteSummary[]>;
  /** Days from `from` through `to` (YYYY-MM-DD, inclusive) whose daily note has text and is outside Trash. */
  listDailyNoteDates(from: string, to: string): Promise<string[]>;
  /** Stores a file pasted or dropped into the note `noteId`. */
  addNoteAttachment(noteId: string, file: File): Promise<NoteAttachment>;
  noteAttachment(id: string): Promise<NoteAttachment | null>;
  /** An attached image as a `data:` URL; null for a file that isn't a picture this device has. */
  noteAttachmentImage(id: string): Promise<string | null>;
  /** Opens an attached file in its default app. */
  openNoteAttachment(id: string): Promise<void>;
  /** Saves a copy of an attached file where the user chooses. */
  saveNoteAttachment(id: string): Promise<void>;
  /** A picture of an attached file for Files, like `filePreview`. */
  noteAttachmentPreview(id: string): Promise<string | null>;
  /** Stars a note's file in Files, on this device. */
  setNoteAttachmentStar(id: string, starred: boolean): Promise<void>;
  /** Moves a note to Trash on every device. */
  trashNote(id: string): Promise<Note>;
  /** Takes a note out of Trash; refused while another note has its title. */
  restoreNote(id: string): Promise<Note>;
  /** Deletes a note in Trash on every device. */
  deleteNote(id: string): Promise<void>;
  listSnippets(): Promise<Snippet[]>;
  createSnippet(name: string, body: string): Promise<Snippet>;
  updateSnippet(id: string, name: string, body: string): Promise<Snippet>;
  deleteSnippet(id: string): Promise<void>;
  listTasks(accountId?: string, status?: ThreadTask["status"]): Promise<ThreadTask[]>;
  /** The task with this id on this device, or null when it is missing. */
  getTask(id: string): Promise<ThreadTask | null>;
  createTask(request: CreateTaskRequest, options?: { completed: boolean }): Promise<ThreadTask>;
  /** A task's files, oldest first, or every task's files when `taskId` is omitted. */
  listTaskAttachments(taskId?: string | null): Promise<TaskAttachment[]>;
  /** Copies one mail file onto a task; the message must be in the task's conversation. */
  attachMessageFileToTask(taskId: string, messageId: string, attachmentId: string): Promise<TaskAttachment>;
  /** Stores a file dropped onto a task. */
  addTaskAttachment(taskId: string, file: File): Promise<TaskAttachment>;
  /** Removes a task's file everywhere; false when it wasn't there. */
  removeTaskAttachment(id: string): Promise<boolean>;
  /** Opens a task's file in its default app. */
  openTaskAttachment(id: string): Promise<void>;
  /** Saves a copy of a task's file where the user chooses. */
  saveTaskAttachment(id: string): Promise<void>;
  updateTask(request: UpdateTaskRequest): Promise<ThreadTask>;
  setTaskStatus(id: string, status: ThreadTask["status"], source?: "user" | "reply" | "external"): Promise<ThreadTask>;
  /**
   * Places a task in a task board column, moving it there first when it is in another one.
   * `orderedIds` is the column's full order after the move, top to bottom, including `id` once; ids that are unknown or now in another column are ignored.
   * Resolves to the moved task and every task whose rank changed.
   */
  placeTaskOnBoard(id: string, status: BoardColumnStatus, orderedIds: string[]): Promise<ThreadTask[]>;
  recordFollowUp(id: string): Promise<ThreadTask>;
  /** The one open task a message just queued probably finishes, or null for none or several. Never rejects for a missing match. */
  suggestTaskForOutbox(outboxId: string): Promise<TaskSuggestion | null>;
  /** Links a queued or sent message to a task so the task finishes with it: `sent` when it was already done with the message's record, `queued` when it finishes when the message leaves. Rejects when the message wasn't sent. */
  linkTaskToOutbox(outboxId: string, taskId: string): Promise<LinkedSend>;
  /** Where the message a task's record names is on this device, by its id or else by its sender, subject, recipients and time; null when it hasn't synced here or is ambiguous. */
  findCompletedMessage(record: CompletedByEmail): Promise<MessageLocation | null>;
  reconcileTasks(): Promise<number>;
  listGoals(accountId?: string): Promise<Goal[]>;
  createGoal(request: CreateGoalRequest): Promise<Goal>;
  updateGoal(request: UpdateGoalRequest): Promise<Goal>;
  /** Deletes the goal and unlinks the tasks and goals that supported it. */
  deleteGoal(id: string): Promise<void>;
}
