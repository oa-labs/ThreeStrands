export type ConversationSnooze = {
  id: string;
  accountId: string;
  providerThreadId: string;
  until: string;
  state: "active" | "returned" | "cancelled";
  messageIds: string[];
  references?: string[];
};

export type Thread = {
  id: string;
  providerThreadId: string;
  subject: string;
  snippet: string;
  participants: string[];
  lastMessageAt: string;
  /** Newest *inbound* message's timestamp; sending a reply doesn't change this. Drives inbox sort order. */
  lastReceivedAt: string;
  unread: boolean;
  starred: boolean;
  archived: boolean;
  trashed: boolean;
  labels: string[];
  accountId: string;
  /** FTS5 match excerpt with hits wrapped in MATCH_START/MATCH_END markers. Only set on search results. */
  matchSnippet?: string | null;
  summary: string | null;
  summaryGeneratedAt: string | null;
  /** The `lastMessageAt` the summary was written from; null for summaries saved before it was recorded. */
  summaryRevision: string | null;
  /**
   * When the summary's new messages start; earlier ones were background.
   * Null or absent when the summary read the whole conversation.
   */
  summaryFocusFrom?: string | null;
  summaryEvidence?: BriefEvidence[];
  hasAttachments: boolean;
  snoozedUntil?: string | null;
};

export type MessageAttachment = {
  id: string;
  filename: string;
  mimeType: string;
  size: number;
  contentId?: string | null;
  inline?: boolean;
};

export type CalendarEventPreview = {
  uid: string | null;
  title: string;
  start: string | null;
  end: string | null;
  allDay: boolean;
  /**
   * A time zone the native parser could not resolve. `start` and `end` are
   * then wall-clock times in it rather than exact moments. Null when the
   * times carry a UTC offset (or are floating or all-day).
   */
  timeZone: string | null;
  location: string | null;
  description: string | null;
  organizer: string | null;
  attendeeCount: number;
  recurring: boolean;
  status: string | null;
};

export type CalendarPreview = {
  events: CalendarEventPreview[];
  truncated: boolean;
};

/** A `.ics` file macOS opened with ThreeStrands, parsed natively. */
export type OpenedCalendarFile = {
  name: string;
  preview: CalendarPreview | null;
  /** Why the file could not be shown, when `preview` is null. */
  error: string | null;
};

export type DefaultAppRole = "mail" | "calendar";

/** Whether ThreeStrands is the system default for each role. */
export type DefaultAppStatus = {
  /** False outside an installed copy, where defaults cannot be set. */
  supported: boolean;
  mail: boolean;
  calendar: boolean;
  /** True on Windows, where the user makes the change in Windows Settings. */
  opensSystemSettings: boolean;
};

/** Attachment download folder and prompt behavior on this device. */
export type DownloadSettings = {
  /** Custom folder chosen by the user, or null when using the system default. */
  customDirectory: string | null;
  /** Folder that will be used (custom folder or OS Downloads folder). */
  effectiveDirectory: string | null;
  /** True to show a Save dialog each time; false to save directly. */
  promptEachTime: boolean;
};

export type CalendarAccount = {
  email: string;
  connectedAt: string;
  status: "connected" | "needs_reauth";
  provider?: string;
  oauthClientId?: string | null;
  oauthClientName?: string | null;
  oauthClientMissing?: boolean;
};

export type CalendarOption = {
  id: string;
  accountId: string;
  name: string;
  primary: boolean;
  selected: boolean;
  /** Defaults to primary for older calendar lists. Independent of visibility. */
  availabilitySelected?: boolean;
  writable: boolean;
};

/** All-day events carry `YYYY-MM-DD` dates with an exclusive end; timed events carry ISO times. */
export type CreateCalendarEventRequest = {
  accountId: string;
  calendarId: string;
  title: string;
  start: string;
  end: string;
  /** Absent for a timed event. */
  allDay?: boolean;
  location?: string;
  description: string;
  attendees: string[];
  /** The email the event is added from, kept privately on the event to recognize it later. */
  sourceMessageId?: string;
  /** The task the event books time for, kept privately on the event the same way. */
  sourceTaskId?: string;
  /** Stable plan source identity, including contacts without a task. Kept privately on the event. */
  sourcePlanKey?: string;
};

/** Whether an edit or delete applies to one occurrence or the whole series. */
export type EventChangeScope = "instance" | "series";

/** All-day events carry `YYYY-MM-DD` dates with an exclusive end; timed events carry ISO times. */
export type UpdateCalendarEventRequest = {
  accountId: string;
  calendarId: string;
  eventId: string;
  title: string;
  start: string;
  end: string;
  allDay: boolean;
  location: string;
  description: string;
  attendees: string[];
  /** Omitted means a single occurrence, for callers that predate series edits. */
  scope?: EventChangeScope;
};

export type AttendeeResponseStatus = "accepted" | "declined" | "tentative" | "needsAction";

export type ScheduleEvent = {
  seriesId?: string | null;
  id: string;
  /** iCalendar identity shared by calendar copies and recurring instances. */
  uid?: string | null;
  accountId: string;
  calendarId?: string;
  responseStatus?: AttendeeResponseStatus | null;
  canRespond?: boolean;
  /** The user organizes this event on a calendar they can write to. */
  canEdit?: boolean;
  title: string;
  start: string;
  end: string;
  allDay: boolean;
  location?: string | null;
  description?: string | null;
  conferenceUrl?: string | null;
  /** Lowercased addresses of the other people on the event, when known. */
  attendees?: string[];
  /** Each attendee's RSVP keyed by address, when their calendar reports one. */
  attendeeResponses?: Record<string, AttendeeResponseStatus>;
  /** Display names for attendees, keyed by lowercased address, when their calendar reports them. */
  attendeeNames?: Record<string, string>;
  /** Lowercased organizer address, set even when the user organizes the event. */
  organizer?: string | null;
  /** The email ThreeStrands added this event from, when it did. */
  sourceMessageId?: string | null;
  /** The task ThreeStrands booked this event for, when it did. */
  sourceTaskId?: string | null;
  /** The planning item this block schedules, when created from Today. */
  sourcePlanKey?: string | null;
  /**
   * The provider's kind of entry when it is not an ordinary event, such as
   * Google's `workingLocation`, `outOfOffice`, or `focusTime`.
   */
  eventType?: string | null;
  /** For a working location, the kind of place, when the provider says. */
  workingLocationType?: "home" | "office" | "custom" | null;
};

/** A meeting the user set up, with when they created it (ISO). */
export type CreatedScheduleEvent = ScheduleEvent & {
  created: string;
  /** Names for guests, by lowercased address; only guests with a known name appear. */
  attendeeNames?: Record<string, string>;
};

export type CreatedEventsResult = {
  events: CreatedScheduleEvent[];
  errors: string[];
};

export type ScheduleResult = {
  events: ScheduleEvent[];
  errors: string[];
};

export type AvailabilityWindow = {
  weekday: number;
  start: string;
  end: string;
};

export type AvailabilityPreferences = {
  timeZone: string;
  workingWindows: AvailabilityWindow[];
  defaultDurationMinutes: number;
  slotIncrementMinutes: number;
  driveTimeBufferMinutes: number;
  minimumNoticeMinutes: number;
  meetingBreakMinutes: number;
  maxMeetingsPerDay: number;
};

/** Meeting purposes that can select explicitly configured hours. */
export const MEETING_TYPES = ["breakfast", "lunch", "dinner", "coffee"] as const;
export type MeetingType = typeof MEETING_TYPES[number];
/**
 * Whether each meeting type means meeting somewhere in person, so a time for it
 * keeps the shared drive time buffer free on both sides. Every type states it,
 * so a new, possibly virtual type is never padded for travel by default.
 */
export const IN_PERSON_MEETING_TYPES: Readonly<Record<MeetingType, boolean>> = { breakfast: true, lunch: true, dinner: true, coffee: true };

/** A named set of hours, such as Work or Church, that shares the timezone and slot increment. */
export type AvailabilityProfile = {
  id: string;
  name: string;
  workingWindows: AvailabilityWindow[];
  defaultDurationMinutes: number;
};

/**
 * Profiles beyond the default one. The default profile's hours, length, and
 * buffer are `AvailabilityPreferences` itself, so devices and exports that
 * predate profiles keep reading and writing the user's default hours.
 */
export type AvailabilityProfiles = {
  defaultProfile: { id: string; name: string };
  otherProfiles: AvailabilityProfile[];
  /** Profile id by lowercased mail account email; absent means the default profile. */
  accountDefaults: Record<string, string>;
  /** Profile used for each recognized meeting type; omitted by older exports. */
  meetingTypeProfiles?: Partial<Record<MeetingType, string>>;
};

export type MeetingAvailabilityRequest = {
  eventId: string;
  accountId: string;
  calendarId: string;
  attendees: string[];
  rangeStart: string;
  rangeEnd: string;
  preferences: AvailabilityPreferences;
};

export type BusyInterval = { start: string; end: string };

export type AttendeeAvailability = {
  email: string;
  busy: BusyInterval[];
  checked: boolean;
};

export type MeetingAvailabilityResult = {
  own: AttendeeAvailability;
  guests: AttendeeAvailability[];
  candidates: AvailabilityCandidate[];
};

export type AvailabilityCandidate = {
  start: string;
  end: string;
  status: "verified" | "partiallyChecked" | "unverified";
  /** Flexible offer wording, assigned when the user selects windows to share. */
  window?: "local" | "zoned";
  /** The meeting's length, so a window no longer than it reads as a plain time range. */
  meetingMinutes?: number;
  /** Other conversations this time was already offered in, while the offer is held. */
  heldBy?: HeldBy[];
};

/** A time a draft offers; held once the message is sent. */
export type OfferedSlot = { start: string; end: string };

/** Someone a held time went to. */
export type HoldRecipient = { email: string; name?: string | null };

/** The conversation a held time was offered in, and to whom. */
export type HeldBy = {
  /** The local conversation, when it is known on this device. */
  threadId?: string | null;
  recipients: HoldRecipient[];
};

/**
 * A time a sent reply offered, held in ThreeStrands only (never on a
 * calendar) until it is booked, released, or lapses after seven days.
 */
export type OfferedTimeHold = {
  id: string;
  accountId: string;
  threadId?: string | null;
  sentMessageId?: string | null;
  recipients: HoldRecipient[];
  start: string;
  end: string;
  offeredAt: string;
  expiresAt: string;
  releasedAt?: string | null;
  releaseReason?: "booked" | "manual" | null;
  /** An event booked in another conversation over this time. */
  conflict?: { title: string; start: string; end: string } | null;
};

export type ReleaseOfferedHoldsRequest = {
  /** The local conversation whose holds to release. */
  threadId: string;
  /** Only these; all of the conversation's when absent. */
  holdIds?: string[] | null;
  reason: "booked" | "manual";
  /** For a booking, the event now on the calendar. */
  event?: { title: string; start: string; end: string } | null;
};

/** Explicitly selected recipients, checked using the sending account's calendar connection. */
export type CoworkerCalendars = { accountId: string; emails: string[] };

export type FindAvailabilityRequest = {
  rangeStart: string;
  rangeEnd: string;
  preferences: AvailabilityPreferences;
  maxPerDay?: number;
  flexibleWindows?: boolean;
  /** The end of the range shown, when `rangeEnd` runs past it for Show More: the result cap keeps times before it first. */
  shownRangeEnd?: string;
  coworkers?: CoworkerCalendars;
  /** An in-person meeting, whose time needs the drive time buffer free beside every other event. */
  inPerson?: boolean;
  /** The conversation the search is for; its own held times are not marked. */
  threadId?: string;
  /** Local `YYYY-MM-DD` days to search; absent allows every day. */
  dates?: string[];
  /** Times that do not work, avoided without padding. */
  excludedTimes?: BusyInterval[];
};

export type AvailabilityResult = {
  candidates: AvailabilityCandidate[];
  checkedCalendarCount: number;
  totalCalendarCount: number;
  /** Names of the selected calendars, or whole accounts, that could not be checked. */
  uncheckedCalendars: string[];
  errors: string[];
};

export type ProposedTimeCheck = {
  status: "free" | "conflicting" | "partiallyChecked" | "unverified";
  conflicts: { start: string; end: string }[];
  checkedCalendarCount: number;
  totalCalendarCount: number;
  /** Names of the selected calendars, or whole accounts, that could not be checked. */
  uncheckedCalendars: string[];
  errors: string[];
};

export type TaskKind = "action" | "follow_up" | "waiting_for";
export type TaskStatus = "open" | "in_progress" | "completed" | "cancelled";
/** The task board columns a task can be placed in by hand: To Do and In Progress. Done is never ordered by hand. */
export type BoardColumnStatus = Extract<TaskStatus, "open" | "in_progress">;
export type TaskDueKind = "none" | "date" | "datetime";

export type ThreadTask = {
  source?: "mail" | "standalone" | "note";
  /** A note task has no account; accountId is empty in this legacy presentation shape. */
  noteSource?: import("./noteEntities").NoteTaskRecord;
  id: string;
  accountId: string;
  threadId: string | null;
  sourceMessageId?: string | null;
  subjectSnapshot: string | null;
  title: string;
  notes?: string | null;
  kind: TaskKind;
  dueKind: TaskDueKind;
  dueValue?: string | null;
  timeZone?: string | null;
  repeatIntervalDays?: number | null;
  status: TaskStatus;
  completionSource?: "user" | "reply" | "external" | null;
  evidenceText?: string | null;
  waitAfter?: string | null;
  createdAt: string;
  updatedAt: string;
  completedAt?: string | null;
  /** The goal this task supports, in the same account. */
  goalId?: string | null;
  /** The message that finished this task, when sending a draft linked to it did. Shown only while the task is completed. */
  completedByEmail?: CompletedByEmail | null;
  /**
   * Where the user placed the task in its task board column (To Do or In Progress); ascending ranks read top to bottom.
   * `null` or absent is unplaced: the board shows unplaced tasks first, in their automatic order, then placed tasks by rank.
   * The Done column ignores it. A status change that moves the task to another column clears it.
   */
  boardRank?: number | null;
};

/** `messageId` is the key a conversation uses to match its optimistic copy of a send to the synced one; `null` until the provider reports one. */
export type CompletedByEmail = { accountId: string; subject: string; sentAt: number; messageId?: string | null; threadId?: string | null; recipients?: string[] };
/** Where a completed task's message is on this device. `messageId` can differ from the record's when the synced copy has another id. */
export type MessageLocation = { threadId: string; messageId: string };
/** The one open task a message just queued probably finishes. */
export type TaskSuggestion = { taskId: string; title: string };
/** Whether a message had already left when it was linked to a task. */
export type LinkedSend = "sent" | "queued";

export type CreateTaskRequest = {
  accountId: string;
  threadId: string | null;
  sourceMessageId?: string | null;
  subjectSnapshot: string | null;
  title: string;
  notes?: string | null;
  kind: TaskKind;
  dueKind?: TaskDueKind;
  dueValue?: string | null;
  timeZone?: string | null;
  repeatIntervalDays?: number | null;
  evidenceText?: string | null;
  goalId?: string | null;
};

export type UpdateTaskRequest = {
  id: string;
  title?: string;
  notes?: string | null;
  kind?: TaskKind;
  dueKind?: TaskDueKind;
  dueValue?: string | null;
  timeZone?: string | null;
  repeatIntervalDays?: number | null;
  goalId?: string | null;
};

export type GoalHorizon = "year" | "half" | "quarter";
export type GoalStatus = "active" | "achieved" | "dropped";

/** A long-term goal for one account. `period` is one period of its horizon: `2026`, `2026-H2`, or `2026-Q4`. */
export type Goal = {
  id: string;
  accountId: string;
  title: string;
  notes: string | null;
  horizon: GoalHorizon;
  period: string;
  status: GoalStatus;
  /** A goal of a longer horizon, in an enclosing period, that this one supports. */
  parentGoalId: string | null;
  createdAt: string;
  updatedAt: string;
  closedAt: string | null;
};

export type CreateGoalRequest = {
  accountId: string;
  title: string;
  notes?: string | null;
  horizon: GoalHorizon;
  period: string;
  parentGoalId?: string | null;
};

export type UpdateGoalRequest = {
  id: string;
  title?: string;
  notes?: string | null;
  horizon?: GoalHorizon;
  period?: string;
  status?: GoalStatus;
  parentGoalId?: string | null;
};

export type Message = {
  /** Native ownership relative to the thread account, including sending aliases. */
  sentByAccount?: string | null;
  id: string;
  threadId: string;
  sender: string;
  /** The To addresses. */
  recipients: string[];
  /** The Cc addresses; Bcc is never shown. Absent from older stored data. */
  cc?: string[];
  sentAt: string;
  bodyHtml: string;
  bodyText: string;
  /** Present on reader headers until this message's body has been read. */
  bodyPending?: boolean;
  readerPreview?: string | null;
  unread: boolean;
  unsubscribe?: UnsubscribeInfo | null;
  attachments: MessageAttachment[];
};

export type UnsubscribeMethod = "oneClick" | "mailto" | "web";

export type UnsubscribeInfo = {
  methods: UnsubscribeMethod[];
  listId: string | null;
  /** Host of the unsubscribe link found in the message body; set only when that link is the option that would be used. */
  bodyLinkHost?: string | null;
};

export type UnsubscribeResult = {
  method: UnsubscribeMethod;
  outcome: "requested" | "opened";
  httpStatus: number | null;
};

export type ThreadDetail = {
  thread: Thread;
  messages: Message[];
};

export type ReaderMessageBody = Pick<Message, "bodyHtml" | "bodyText">;

export type TriageEvent = {
  threadId: string;
  kind: "open" | "close" | "disposition" | "restore" | "response";
  context: "inbox" | "other";
  action?: "archive" | "trash";
  opened?: boolean;
  dwellMs?: number | null;
  scrolled?: boolean;
  batch?: boolean;
};

export type TriageSenderStats = {
  accountId: string;
  senderEmail: string;
  senderDomain: string;
  exposureCount: number;
  engagedViewCount: number;
  dispositionCount: number;
  archiveCount: number;
  trashCount: number;
  quickDispositionCount: number;
  batchDispositionCount: number;
  restoreCount: number;
  responseCount: number;
  quickDispositionRate: number;
  lastSeenAt: string;
};

/** A past correspondent ranked for compose autocomplete, mined from local send/receive history plus anything pinned. */
export type ContactSuggestion = {
  email: string;
  displayName: string | null;
  sentCount: number;
  receivedCount: number;
  lastInteractedAt: string;
  pinned: boolean;
  relatedTo?: string[];
};

export type ContactGroupSuggestion = { id: string; relatedTo: string[] };
export type RecipientContext = { seeds: string[]; excluded: string[] };

export type ContactProfile = {
  id: string;
  displayName: string | null;
  role: string | null;
  company: string | null;
  phone?: string | null;
  location: string | null;
  bio: string | null;
  notes: string | null;
  links: string[];
  photoData: string | null;
  favorite: boolean;
  addresses: string[];
  sentCount: number;
  receivedCount: number;
  lastInteractedAt: string | null;
  /** `MM-DD`, or `YYYY-MM-DD` when the year is known. */
  birthday: string | null;
  keepInTouch: KeepInTouch;
  /** When the next keep-in-touch reminder falls due; derived on every read. */
  keepInTouchDueAt: string | null;
  /** The timezone this person's proposed times are assumed to be in; absent or null means the same as yours. */
  timeZone?: string | null;
};

/** A group member as a compose recipient: `email` is the primary address; `addresses` lists every one. */
export type GroupRecipient = { contactId: string; displayName: string | null; email: string; addresses: string[] };
/** A group with its members resolved for compose. */
export type ContactGroupRecipients = { id: string; name: string; members: GroupRecipient[] } & ContactGroupStyle;

/**
 * A group's look: ids from `src/contactGroupStyles.json`. Null or absent
 * means the default (accent tint, people icon); an id this build doesn't
 * know is shown as the default too.
 */
export type ContactGroupStyle = { color?: string | null; icon?: string | null };

/** A named set of saved contacts, shared by every account. */
export type ContactGroup = {
  id: string;
  name: string;
  /** Members whose contact is on this device, by name. */
  memberIds: string[];
  createdAt: string;
  updatedAt: string;
} & ContactGroupStyle;

/** Keep-in-touch reminder settings stored on a saved contact. */
export type KeepInTouch = {
  /** Days between touches; null turns reminders off. */
  intervalDays: number | null;
  startedAt: string | null;
  snoozedUntil: string | null;
  snoozedAt: string | null;
  /** Latest touch logged by hand rather than by email. */
  lastTouchAt: string | null;
};

export type ContactTimelineItem = {
  threadId: string;
  accountId: string;
  /** The matching contact address on this conversation's latest interaction. */
  contactEmail: string;
  subject: string;
  snippet: string;
  sentAt: string;
  labels: string[];
};

/** Local correspondence history with one person; automated mail is excluded. */
export type ContactActivity = {
  sentCount: number;
  receivedCount: number;
  threadCount: number;
  firstAt: string | null;
  lastSentAt: string | null;
  /** Newest first, one entry per received message. */
  recentReceivedAt: string[];
};

/**
 * A muted or blocked sender in one account. Sync marks a muted sender's new
 * mail read and archives it, and moves a blocked sender's to Spam. `address`
 * matches one address exactly; `domain` matches anyone at it. Mark Spam
 * blocks, always one address.
 */
export type SenderRule = {
  id: string;
  accountId: string;
  matchKind: "address" | "domain";
  matchValue: string;
  action: "mute" | "block";
  createdAt: string;
  /** When this device last saw new mail from the sender, if ever since the rule. */
  lastMatchedAt?: string;
};

/** What a batch of conversation changes did to blocked senders. */
export type ThreadMutationsResult = {
  /** Blocks Mark Spam added (not ones it refreshed), for Undo to remove. */
  createdBlockIds: string[];
  /** Whether any block was added, refreshed, or removed. */
  blocksChanged: boolean;
  /** The blocks Not spam removed, in full, for Undo to put back exactly. */
  removedBlocks?: SenderRule[];
};

/** A new mute, and the Inbox conversations it archived, for Undo. */
export type MuteResult = {
  rule: SenderRule;
  archivedThreadIds: string[];
  /** Those of them that were unread before. */
  unreadThreadIds: string[];
};

/** Everything stored from one sender address in one account, including the automated mail contact history leaves out. */
export type SenderHistory = {
  receivedCount: number;
  /** Received messages no longer marked unread. */
  readCount: number;
  firstAt: string | null;
  /** The user's latest message to the address, from this account. */
  lastSentAt: string | null;
  /** Newest first, one entry per received message. */
  recentReceivedAt: string[];
  /** Conversations from the sender still in the Inbox, newest first. */
  inboxThreadIds: string[];
  /** Conversations from the sender outside Trash, newest first. */
  threads: SenderThread[];
};

/** One conversation in a sender's history, dated by the sender's newest message in it. */
export type SenderThread = { threadId: string; subject: string; snippet: string; sentAt: string };

/**
 * Verdicts the user's receiving server recorded in the topmost
 * Authentication-Results header: "pass" when any result for a method passed,
 * otherwise the first one reported ("fail", "softfail", "none", ...).
 */
export type AuthenticationVerdicts = {
  spf: string | null;
  dkim: string | null;
  dmarc: string | null;
  /** Signing domains of the DKIM signatures that passed. */
  dkimDomains: string[];
  /** Envelope sender (smtp.mailfrom) domains of the SPF checks that passed. */
  spfDomains: string[];
};

/** Trust signals read from a message's stored headers. */
export type MessageTrust = {
  /** The From address's domain; empty when From has no address. */
  fromDomain: string;
  /** Null when the receiving server reported no authentication results. */
  authentication: AuthenticationVerdicts | null;
  /** The Reply-To address, only when it belongs to another organization than From. */
  replyTo: string | null;
};

/** How well the user knows a message's sender, read from the local cache and contacts. */
export type SenderFamiliarity = {
  /** Messages the user sent to the address, from any account. */
  sentCount: number;
  firstSentAt: string | null;
  /** Whether mail from the address arrived before this message. */
  receivedBefore: boolean;
  /** When the earliest earlier message from the exact address was sent; null when none arrived before. */
  firstReceivedAt: string | null;
  /** The saved contact's name, when the address belongs to a saved contact. */
  contactName: string | null;
  /** Other addresses the user knows under the same display name. */
  nameMatches: string[];
  /** Domains of saved contacts' addresses and of addresses the user has written to. */
  knownDomains: string[];
  /** Explicit confirmations on this device, scoped to this account and exact requester. */
  deliveryPatterns?: SenderDeliveryPattern[];
};

export type SenderDeliveryPattern = {
  id: string;
  senderEmail: string;
  replyTo: string | null;
  linkOrigins: string[];
  authenticated: boolean;
  sourceMessageId: string;
  confirmedAt: string;
};

/** One attachment a person sent, with the message it arrived on. */
export type ContactFile = {
  messageId: string;
  threadId: string;
  subject: string;
  sentAt: string;
  attachment: MessageAttachment;
};

export type ContactFiles = { files: ContactFile[]; total: number };

/** The note a file in Files is attached to. */
export type NoteFileSource = { id: string; title: string; dailyDate: string | null };

/**
 * One attachment occurrence, never identified by filename or size. A file
 * attached to a note has `note` set and empty mail fields; its `sentAt` is
 * when it was added, and `syncing` means another device's file hasn't
 * downloaded yet.
 */
export type WorkspaceFile = ContactFile & {
  accountId: string;
  sender: string;
  direction: "received" | "sent";
  starred: boolean;
  availability: "offline" | "download" | "syncing" | "unknown";
  note?: NoteFileSource;
  reason?: string;
};
export type FileQuery = {
  accountIds: string[];
  threadId?: string;
  threadIds?: string[];
  priorityMessageId?: string;
  prioritizeStarred?: boolean;
  search?: string;
  sender?: string;
  after?: string;
  before?: string;
  type?: string;
  direction?: "received" | "sent";
  starred?: boolean;
  /** Leave calendar invitations out; the page reports how many in `hiddenCalendar`. */
  excludeCalendar?: boolean;
  /** List notes' files too, unless a mail-only filter (conversation, sender, direction, calendar type) is set. */
  includeNotes?: boolean;
  offset?: number;
  limit?: number;
};
export type FilePage = { files: WorkspaceFile[]; total: number; hiddenCalendar?: number };
export type WorkspaceContextTarget = { kind: "task"; task: ThreadTask } | { kind: "meeting"; event: ScheduleEvent };
export type ContextQuery = { accountIds: string[]; threadId?: string; /** The email a meeting was added from; its conversation is always a candidate. */ sourceMessageId?: string; terms: string[]; attendees: string[]; after?: string; before?: string };
export type WorkspaceConversation = { threadId: string; accountId: string; subject: string; sentAt: string; participants: string[]; reason?: string; /** The conversation the query's `sourceMessageId` resolved to. */ source?: boolean };


/** Keep-in-touch settings change only through their own commands, never through the profile form. */
export type SaveContactRequest = Omit<ContactProfile, "sentCount" | "receivedCount" | "lastInteractedAt" | "id" | "keepInTouch" | "keepInTouchDueAt" | "timeZone"> & { id: string | null };
export type ContactFieldSuggestion = { field: "displayName" | "role" | "company" | "phone" | "location" | "bio" | "link"; value: string; sourceMessageId: string; sourceThreadId: string; excerpt: string };
export type ContactEnrichmentResult = { suggestions: ContactFieldSuggestion[]; messagesReviewed: number; hasMore: boolean };

export type ThreadPage = {
  threads: Thread[];
  hasMore: boolean;
};

/** An unread conversation for the Today view, with signals read from the newest message someone else sent. */
export type TodayMail = {
  thread: Thread;
  /** That message's From header, or null when only the user wrote. */
  sender: string | null;
  /** It carries a List-Unsubscribe option. */
  listUnsubscribe: boolean;
  /** One of the account's own addresses is on its To line. */
  addressedToMe: boolean;
  /** How many addresses its To line has. */
  toCount: number;
  /** It carries a calendar invitation (a text/calendar part or .ics file). */
  hasInvitation: boolean;
  /** The user has written in this conversation or to that sender before. */
  corresponded: boolean;
};

export type CommitmentReply = {
  threadId: string;
  accountId: string;
  messageId: string;
  sender: string;
  sentAt: string;
  subject: string;
  excerpt: string;
  suggestedTitle: string | null;
};

/** A promise in the user's sent mail that nothing sent since appears to keep. */
export type OpenPromise = {
  thread: Thread;
  /** The sent message that makes the promise. */
  messageId: string;
  sentAt: string;
  /** Its To line, minus the user's own addresses. */
  recipients: string[];
  /** The sentence that makes the promise, as the user wrote it. */
  excerpt: string;
};

/** A conversation the user sent mail in during a range; see `listSentBetween`. */
export type SentInRange = {
  thread: Thread;
  /** When the user's newest own message in the range was sent. */
  lastSentAt: string;
  /** How many messages the user sent in the conversation within the range. */
  sentCount: number;
  /** Its To line, minus the user's own addresses. */
  recipients: string[];
};

export type TodayMailPage = {
  threads: TodayMail[];
  /** Every unread conversation in scope, including any past the listed ones. */
  total: number;
};

export type BriefEvidence = { claim: string; source: ProposalEvidence };

export type SummaryResult = {
  evidence?: BriefEvidence[];
  summary: string;
  generatedAt: string;
  /** The thread's `lastMessageAt` the summary was written from. */
  revision: string;
  /** See `Thread.summaryFocusFrom`. */
  focusFrom?: string | null;
};

/** One AI provider request, as Settings → AI lists it; never email text. */
export type AiActivity = {
  at: string;
  /** What the request was for, such as "brief"; see `aiActivityFeatureLabel`. */
  feature: string;
  provider: string;
  model: string;
  subject: string | null;
  messageCount: number | null;
  inputTokens: number;
  outputTokens: number;
};

/** One local day's provider usage for one provider and model. */
export type AiUsageDay = {
  day: string;
  provider: string;
  model: string;
  requests: number;
  inputTokens: number;
  outputTokens: number;
  /** Requests whose provider reported a price; their total is `reportedCostUsd`. */
  reportedCostRequests: number;
  reportedCostUsd: number;
};

/** One earlier exchange in a thread chat. */
export type ChatTurn = { role: "user" | "assistant"; content: string };

/** A question about the open conversation; mailbox search applies to it alone. */
export type ThreadChatRequest = {
  threadId: string;
  question: string;
  history: ChatTurn[];
  searchMailbox: boolean;
  searchCurrentAccountOnly?: boolean;
  includeProposals: boolean;
  contactId: string | null;
  userTimeZone: string;
  /** Attachments in this conversation the user chose to share for the question. */
  attachments: ChatAttachmentRef[];
};

/** An attachment in the open conversation, by message and attachment id. */
export type ChatAttachmentRef = { messageId: string; attachmentId: string };

/** An attachment whose text was shared with the provider; `truncated` means only its start was. */
export type ChatAttachmentSource = ChatAttachmentRef & { filename: string; truncated: boolean };

/** A range the chat asked the app to search; times always come from the calendar. */
/** A search Thread Chat asked the app to run, limited like Find Times to some weekdays and hours. */
export type ChatAvailability = {
  rangeStart: string; rangeEnd: string; durationMinutes: number | null;
  weekdays: number[]; dayStart: string | null; dayEnd: string | null;
};

/** Another conversation shared with the provider while answering. */
export type ChatSource = { threadId: string; accountId: string; subject: string; lastMessageAt: string };

export type ChatEvidence = {
  claim: string;
  excerpt: string;
  messageId: string;
  threadId: string | null;
  filename: string | null;
};

export type ThreadChatReply = {
  answer: string;
  analysis: ActionAnalysis;
  replyDraft: string | null;
  /** Conversations the answer says it relied on. */
  sources: ChatSource[];
  evidence?: ChatEvidence[];
  /** Every other conversation shared because the question searched all mail. */
  searched: ChatSource[];
  /** Every attachment whose text was shared for this question. */
  attachments: ChatAttachmentSource[];
  availability: ChatAvailability | null;
};

/** One combined request: the persisted summary and the verified suggestions. */
export type ThreadBriefResult = {
  offeredTimes?: OfferedTimes | null;
  offeredTimesError?: string | null;
  summary: SummaryResult;
  analysis: ActionAnalysis;
};

export type ProposalEvidence = {
  sourceMessageId: string;
  excerpt: string;
};

export type MeetingProposal = {
  type: "meeting";
  intent: string;
  title: string;
  participants: string[];
  location: string | null;
  rawTimeLanguage: string;
  normalizedStart: string | null;
  normalizedEnd: string | null;
  /** A `YYYY-MM-DD` day for an event with a date but no time; absent from earlier suggestions. */
  eventDate?: string | null;
  searchRangeStart: string | null;
  searchRangeEnd: string | null;
  /** Weekdays (0 for Sunday) the email named within the search range; empty or absent allows every day. */
  weekdays?: number[];
  durationMinutes: number | null;
  timeZone: string | null;
  confidence: number;
  /** The detail most likely wrong, such as "Duration not stated"; absent from earlier suggestions. */
  uncertain?: string | null;
  evidence: ProposalEvidence;
};

export type TaskProposal = {
  type: "task";
  kind: TaskKind;
  title: string;
  notes: string | null;
  dueKind: TaskDueKind;
  dueValue: string | null;
  timeZone: string | null;
  repeatIntervalDays: number | null;
  /** A goal the suggested task would support; only a goal of the thread's account that the app listed. */
  goalId?: string | null;
  confidence: number;
  /** The detail most likely wrong; absent from earlier suggestions. */
  uncertain?: string | null;
  evidence: ProposalEvidence;
};

export type ActionProposal = MeetingProposal | TaskProposal;

/**
 * Verified proposals plus how many the provider returned that failed
 * validation, and how many valid ones fell past the per-analysis limit.
 */
export type ActionAnalysis = {
  proposals: ActionProposal[];
  hiddenCount: number;
  extraCount?: number;
};

export type ReplyAssistMessage = {
  id: string;
  sender: string;
  sentAt: string;
  bodyText: string;
};

/** The exact, bounded mailbox content that will be sent to the selected AI provider. */
export type ReplyAssistContext = {
  subject: string;
  sourceMessageId?: string;
  messages: ReplyAssistMessage[];
};

export type ReplyAssistResult = {
  body: string;
};

/**
 * The days and hours Find Times searches, read from a conversation by AI.
 * The times themselves always come from the user's calendar.
 */
export type ProposedTime = {
  sourceText: string;
  /** Local wall clock; null when the email needs clarification. */
  localStart: string | null;
  durationMinutes: number | null;
  /** Explicit sender timezone; null means use the visibly assumed timezone. */
  timeZone: string | null;
};
export type OfferedTimes = { sourceMessageId: string; times: ProposedTime[] };
export type CheckProposedTimesRequest = { times: ProposedTime[]; assumedTimeZone: string; preferences: AvailabilityPreferences };
export type CheckedProposedTime = {
  start: string | null;
  end: string | null;
  issue: string | null;
  outsideWorkingHours: boolean;
  check: ProposedTimeCheck | null;
};

export type TimeSearch = {
  meetingType?: MeetingType | null;
  proposedTimes?: ProposedTime[];
  rangeStart: string;
  rangeEnd: string;
  durationMinutes: number | null;
  /** Allowed weekdays, 0 for Sunday; empty allows every day. */
  weekdays: number[];
  /** Earliest local start, `HH:MM`. */
  dayStart: string | null;
  /** Latest local end, `HH:MM`. */
  dayEnd: string | null;
  /** One line telling the user what the search is based on. */
  reason: string;
  /** Local `YYYY-MM-DD` days to search; absent allows every day. */
  dates?: string[];
  /** Times a participant said do not work. */
  excludedTimes?: BusyInterval[];
};

export type FindTimesRequest = {
  /** The message the draft replies to or forwards, whose conversation is read. */
  sourceMessageId: string | null;
  draftSubject: string;
  draftText: string;
  /** The user's change to `current`; both are set or neither. */
  instruction: string | null;
  current: TimeSearch | null;
  userTimeZone: string;
};

export type DraftReviewRequest = {
  subject: string;
  body: string;
  goal: string;
  /** The sending account's writing profile from AI settings; blank when none. */
  aboutYou: string;
  reviewInstructions: string;
};

export type DraftReviewResult = {
  assessment: string;
  suggestions: {
    title: string;
    field: "subject" | "body";
    excerpt: string;
    reason: string;
    replacement: string;
  }[];
  revisedSubject: string;
  revisedBody: string;
};

export type SearchThreadsRequest = {
  query: string;
  limit?: number;
  offset?: number;
  includeArchived?: boolean;
};

// Phase 5 run 5: what a server search was able to do, carried out of the
// backend as typed CODES (never developer strings, mailbox wire names, or the
// user's query). The UI maps these codes to copy in `searchStatusCopy.ts`, so
// the exact wording is testable in vitest. Mirrors the Rust `SearchReport`
// serde shape (camelCase; `status` is internally tagged on `kind`, each reason
// tagged on `code`).
export type PartialSearchReason =
  | { code: "deadline" }
  | { code: "budget" }
  | { code: "folderError" };

export type SkipSearchReason = { code: "unsupported" };

export type NoMatchSearchReason = { code: "unknownName" };

export type SearchReportStatus =
  | { kind: "complete" }
  | { kind: "partial"; reasons: PartialSearchReason[] }
  | { kind: "skipped"; reasons: SkipSearchReason[] }
  | { kind: "noServerMatches"; reason: NoMatchSearchReason };

export type SearchReport = {
  status: SearchReportStatus;
  /** Planned folders skipped because they are not synced (summed across accounts). */
  unsyncedMailboxes: number;
  /** Hits refused because keeping them would exceed the search-pin cap (summed). */
  skippedOverCap: number;
  /** Accounts that actually ran a server search (summed). Zero means none did. */
  serverSearchedAccounts: number;
};

export type ThreadMutation =
  | { kind: "archive"; threadId: string; value: boolean }
  | { kind: "trash"; threadId: string; value: boolean }
  | { kind: "spam"; threadId: string; value: boolean }
  | { kind: "read"; threadId: string; value: boolean }
  | { kind: "star"; threadId: string; value: boolean }
  | { kind: "label"; threadId: string; labelId: string; value: boolean };

export type Label = {
  id: string;
  name: string;
  kind: "system" | "user" | string;
  color?: string | null;
};

export type SplitInboxMatchKind = "domain" | "label" | "pattern";

/** Scoped to one account — a split inbox never pulls mail out of a different account's inbox, even when viewing every account merged together. */
export type SplitInbox = {
  id: string;
  name: string;
  matchKind: SplitInboxMatchKind;
  matchValue: string;
  sortOrder: number;
  createdAt: string;
  accountId: string;
};

/** Global (not per-account) — unlike a `SplitInbox`, a snippet has no owning account. */
export type Snippet = {
  id: string;
  name: string;
  body: string;
  createdAt: string;
};

/** A Markdown note. A daily note's title is its date. `updatedAt` is when
 * this device saw the latest change, and is the version a save checks. */
export type Note = {
  id: string;
  title: string;
  /** Authored title when the displayed name has a sync collision suffix. */
  authoredTitle?: string;
  body: string;
  dailyDate: string | null;
  createdAt: string;
  updatedAt: string;
  trashed: boolean;
  starred?: boolean;
  excludeFromAi?: boolean;
  trashedAt: string | null;
};

/** A creation or latest saved edit within a range, for the Today Done card. */
export type DoneNote = {
  id: string;
  title: string;
  preview: string;
  at: string;
  edited: boolean;
};

/** A note as the note list shows it. */
export type NoteSummary = {
  id: string;
  title: string;
  dailyDate: string | null;
  preview: string;
  updatedAt: string;
  visitedAt: string | null;
  starred?: boolean;
  trashedAt: string | null;
};

/** A save's outcome: `saved` is false when the note changed or was deleted
 * after the edit began, and `note` is then the note as it is now. */
export type NoteSave = { saved: boolean; note: Note | null; relink?: NoteRelink };

/** What renaming a note did to links in other notes: how many now use the
 * new title, and which notes keep the old link (too long to sync, or in
 * conflict). */
export type NoteRelink = { updated: number; keptOldLink: string[] };

/** A note named in a link or offered by the link picker. */
export type NoteTitle = { id: string; title: string; dailyDate: string | null };

/** Another note's link to this one, with the line it sits on. */
export type NoteBacklink = { reference?: import("./noteEntities").NoteReference; noteId: string; title: string; dailyDate: string | null; context: string };

/** How much of a meeting section was read. `limited` lists up to the limit
 * and says how many were left out; `scopeRequired` waits for the user to
 * choose mail accounts; `unavailable` explains itself in `message`. */
export type MeetingSectionStatus = "ready" | "limited" | "scopeRequired" | "unavailable";
export type MeetingSection<T> = { status: MeetingSectionStatus; items: T[]; omitted: number; message: string | null };
/** A meeting event as this device last cached it, without the user's own addresses. */
export type MeetingEventSnapshot = { title: string; start: string; end: string; allDay: boolean; seriesId: string | null; attendees: string[]; attendeesOmitted: number; sourceMessageId: string | null; responseStatus: string | null; description?: string | null };
/** `excerpt` is a meeting block; `reference` only the line linking it; `linkedNote` a preview of a reusable note the block links. */
export type MeetingSourceKind = "excerpt" | "reference" | "linkedNote";
export type MeetingNoteSource = { noteId: string; title: string; dailyDate: string | null; revision: string; kind: MeetingSourceKind; text: string; truncated: boolean; start: number; end: number };
export type MeetingOccurrence = { reference: import("./noteEntities").NoteReference; start: string | null; date: string | null; sources: MeetingNoteSource[] };
export type MeetingConversation = { threadId: string; accountId: string; subject: string; lastMessageAt: string; reason: "origin" | "title" | "attendees"; attendees: string[];
  /** Likely about this meeting: its origin, a subject naming it or sharing a distinctive title word, mail with all its attendees, or 2+ attendees of a group meeting. */
  related: boolean;
  snippet?: string | null;
  unread?: boolean };
export type MeetingCommitment = { id: string; title: string; status: string; kind?: string; noteId: string | null; threadId: string | null; accountId: string | null; origin: "meetingNote" | "previousMeetingNote" | "originConversation" | "titleConversation" | "attendeeConversation"; candidate: boolean };
/** An open promise the user made in a recent sent email to an attendee. */
export type MeetingPromise = { messageId: string; threadId: string; accountId: string; subject: string; recipients: string[]; excerpt: string; sentAt: string };
/** A file attached to a meeting-related email or note. */
export type MeetingFile = { source: "mail" | "note"; accountId: string | null; threadId: string | null; messageId: string | null; noteId: string | null; attachmentId: string; filename: string; mimeType: string; size: number; sentAt: string; starred: boolean; contextLabel: string };
/** The limits a meeting context was read under (`src-tauri/src/meeting_policy.rs`). */
export type MeetingLimits = { noteSources: number; priorOccurrences: number; excerptBytes: number; linkedNotePreviewBytes: number; attendees: number; conversations: number; mailLookbackDays: number; commitments: number; files?: number; promises?: number; relatedNotes?: number };
/** Local, read-only context for preparing one meeting occurrence. */
export type MeetingContext = {
  reference: import("./noteEntities").NoteReference;
  event: MeetingEventSnapshot | null;
  mailScope: string[];
  thisMeeting: MeetingSection<MeetingNoteSource>;
  previousMeetings: MeetingSection<MeetingOccurrence>;
  seriesNotes: MeetingSection<MeetingNoteSource>;
  relatedNotes?: MeetingSection<MeetingNoteSource>;
  conversations: MeetingSection<MeetingConversation>;
  commitments: MeetingSection<MeetingCommitment>;
  promises?: MeetingSection<MeetingPromise>;
  files?: MeetingSection<MeetingFile>;
  /** Follow-through sections saved for this occurrence, in any note. */
  followThrough: MeetingSection<FollowThroughRecord>;
  limits: MeetingLimits;
};
/** Explicit user selection of sources for one AI meeting preparation request. */
export type MeetingPrepSelection = {
  noteIds?: string[];
  threadIds?: string[];
  includeInviteDescription?: boolean;
  includeCommitments?: boolean;
  includePromises?: boolean;
  includeFiles?: boolean;
};
/** One candidate source in a meeting AI source preview manifest. */
export type MeetingPrepSourceItem = {
  sourceId: string;
  kind: "event" | "note" | "conversation" | "promise" | "commitment" | "file";
  id: string;
  title: string;
  detail: string | null;
  revision: string;
  characters: number;
  truncated: boolean;
  selected: boolean;
  excludedByNoteSetting: boolean;
};
/** Native source preview returned before any AI request is sent. */
export type MeetingSourcePreview = {
  payloadRevision: string;
  sources: MeetingPrepSourceItem[];
  excludedNoteTitles: string[];
  totalSelectedCharacters: number;
  budgetCharacters: number;
  overBudget: boolean;
};
/** A source citation attached to an AI meeting preparation brief item. */
export type MeetingEvidenceCitation = {
  sourceId: string;
  kind: "event" | "note" | "conversation" | "promise" | "commitment" | "file" | string;
  id: string;
  title: string;
};
export type MeetingAgendaItem = {
  topic: string;
  detail: string;
  citations: MeetingEvidenceCitation[];
};
export type MeetingFollowUpItem = {
  text: string;
  owner: "you" | "attendee" | "unclear" | string;
  citations: MeetingEvidenceCitation[];
};
export type MeetingContextBullet = {
  summary: string;
  citations: MeetingEvidenceCitation[];
};
/** Source-cited AI preparation brief generated from user-approved local sources. */
export type MeetingPrepBrief = {
  payloadRevision: string;
  agendaItems: MeetingAgendaItem[];
  followUps: MeetingFollowUpItem[];
  recentContext: MeetingContextBullet[];
  withheldCount: number;
};
/** Result of inserting accepted agenda items into a note (`src-tauri/src/db/meeting_agenda.rs`). */
export type MeetingAgendaSave = {
  operationId: string;
  note: Note;
  inserted: string;
  start: number;
  end: number;
  replayed: boolean;
};
export type MeetingAgendaUndo = { note: Note };
/** A follow-through section saved for an occurrence (`src-tauri/src/db/meetings.rs`). */
export type FollowThroughRecord = { noteId: string; title: string; dailyDate: string | null; revision: string; date: string | null; text: string; truncated: boolean; start: number; end: number };
/** Whether a meeting has been reviewed, derived from saved note content; `unknown` when its notes couldn't be read. */
export type FollowThroughState = "reviewed" | "notReviewed" | "unknown";
/** One reviewed decision or action (`src-tauri/src/meeting_follow_through.rs`). */
export type FollowThroughItem =
  | { kind: "task"; text: string; origin?: "ai" }
  | { kind: "decision" | "checklist" | "action" | "question"; text: string }
  | { kind: "link"; task: import("./noteEntities").NoteReference; title: string }
  | { kind: "waiting"; text: string; followUp: string; accountId: string };
/** What the user accepted: the review's date, the meeting's name for the section's link, and the items. */
export type AcceptedFollowThrough = {
  date: string;
  /** How the review day is spelled in a linked note's title; "long" when absent. */
  dateFormat?: import("./meetingNoteDateFormat").MeetingNoteDateFormat;
  meeting: string;
  summary?: string | null;
  items: FollowThroughItem[];
  recordingId?: string | null;
  attachTranscript?: boolean;
};
/** A saved follow-through as first committed; `replayed` when a retry returned it without writing. Offsets are the native note body's. */
export type FollowThroughSave = {
  operationId: string;
  note: Note;
  section: string;
  start: number;
  end: number;
  taskIds: string[];
  checklistIds: string[];
  waitingTaskIds?: string[];
  attachmentId?: string | null;
  recordingId?: string | null;
  replayed: boolean;
};
export type FollowThroughUndo = { note: Note };
/** Where a follow-up handoff's one draft stands (`src-tauri/src/db/drafts.rs`). */
export type DraftHandoffState = "open" | "outbox" | "sent" | "missing";
export type DraftHandoff = { handoffId: string; draftId: string; state: DraftHandoffState; draft: import("./correspondence").Draft | null; created: boolean };
/** The reviewed values a follow-up draft starts with. A reply keeps its own recipients and subject. */
export type DraftHandoffRequest = { handoffId: string; account: string; mode: "new" | "replyAll"; sourceId: string | null; to: string; cc: string; subject: string; body: string };
/** What Reserve Prep Time did: `added` is false when the meeting already had a prep task. */
export type PrepReservation = { note: Note; added: boolean; addedMeetingLine: boolean; previousBody: string; taskId: string | null };
/** One item of a day's plan with its current state (`src-tauri/src/db/daily_plan.rs`). */
export type DailyPlanItem = {
  /** The canonical target it names, or `line:<offset>` for free text. */
  key: string;
  kind: import("./dailyPlan").PlanItemKind;
  reference: import("./noteEntities").NoteReference | null;
  title: string;
  state: "open" | "inProgress" | "done" | "cancelled" | "text" | "unavailable";
  marker: import("./dailyPlan").PlanMarker | null;
  /** The task's id as Tasks lists it (`note:<note>:<marker>` for a note task). */
  taskId: string | null;
  accountId: string | null;
  goal: { id: string; title: string } | null;
  contactId: string | null;
  /** Plan days within `PLAN_HISTORY_DAYS` up to the plan's date on which this target was carried. */
  carryCount: number;
  start: number;
  end: number;
};
/** The plan in a day's daily note. `revision` is the note's version, or null without a note. */
export type DailyPlan = { date: string; noteId: string; revision: string | null; items: DailyPlanItem[]; notToday: DailyPlanItem[] };
export type PlanSave = { note: Note; changed: string[]; already: string[]; previousBody: string };
/** One place in a saved plan, in order: an item already there, or a new one (`carried` from that plan date). */
export type PlanEntry = { kind: "existing"; key: string } | { kind: "add"; addition: import("./dailyPlan").PlanAddition; carried?: string | null };
/** A decision about earlier unfinished work, written under `### Not today`. */
export type NotTodayEntry = { reference: import("./noteEntities").NoteReference; label: string; decision: { kind: "deferred"; date: string } | { kind: "dropped" } };
/** Everything Plan Today saves at once (`src-tauri/src/db/plan_save.rs`). Unnamed existing items stay where they are. */
export type PlanChanges = {
  items: PlanEntry[];
  remove: string[];
  notToday: NotTodayEntry[];
};
/** What a plan save did; retrying its `operationId` returns the same result. */
export type PlanSaveResult = { operationId: string; note: Note; added: string[]; removed: string[]; notToday: string[]; already: string[]; changed: boolean };
/** Carry count and planned days (oldest first) of one plan item key over a range. */
export type PlanHistory = { target: string; carryCount: number; plannedDays: string[] };
export type PlanSourceKind = "suggested" | "tasks" | "starredMail" | "promises" | "keepInTouch" | "goals" | "notes";
export type PlanCandidateReason = "overdue" | "dueToday" | "inProgress" | "waiting" | "open" | "promise" | "keepInTouch" | "starred" | "goal" | "goalTask" | "noteTask";
/** What adding a candidate takes: the item itself, or a task made first. */
export type PlanCandidateAction =
  | { kind: "link"; addition: import("./dailyPlan").PlanAddition }
  | { kind: "makeTask"; threadId: string; messageId: string }
  | { kind: "taskForm"; threadId: string; accountId: string; messageId?: string | null }
  | { kind: "newTaskForGoal"; goalId: string; accountId: string };
export type PlanCandidate = {
  /** The plan item key adding it produces; a conversation's target before its task exists; `goal:<id>` for a goal. */
  key: string;
  title: string;
  reason: PlanCandidateReason;
  detail: string | null;
  accountId: string | null;
  due: string | null;
  taskId: string | null;
  threadId: string | null;
  contactId: string | null;
  goal: { id: string; title: string } | null;
  /** A goal's task: the days it was planned in the goal's period. */
  plannedDays: string[];
  /** A goal: its open tasks. */
  openTasks: number | null;
  /** Already a plan item on the plan's date. */
  planned: boolean;
  /** A note task's origin (`"ai"` for a meeting follow-through task); absent for other sources and the user's own note tasks. */
  origin?: string | null;
  action: PlanCandidateAction;
};
export type PlanSourcePage = { candidates: PlanCandidate[]; next: string | null };
/** Counts for one meeting in a day's list; they agree with its full context. */
export type MeetingReadiness = {
  reference: import("./noteEntities").NoteReference;
  eventAvailable: boolean;
  hasOccurrenceNote: boolean;
  priorOccurrencesWithNotes: number;
  seriesNotes: number;
  openCommitments: number;
  candidateCommitments: number;
  latestCorrespondenceAt: string | null;
  scopeRequired: boolean;
  followThrough: FollowThroughState;
  unavailableSections: string[];
  error: string | null;
};

/** A note's links: notes that link here, titles it links to that no note
 * has yet, and every title it links to. */
export type NoteLinks = { backlinks: NoteBacklink[]; unlinked: string[]; links: string[] };

/** How much of the sync space set aside for notes they use, and the files
 * attached to them, which sync separately and don't count toward it. */
export type NotesStorage = { usedBytes: number; limitBytes: number; attachmentCount: number; attachmentBytes: number };

/** A file attached to a note. `available` is false until sync downloads
 * another device's file; `image` marks a picture the note shows in place. */
export type NoteAttachment = { id: string; noteId: string; name: string; mimeType: string; size: number; image: boolean; available: boolean };

/** The folder chosen for Export to Markdown Folder: empty, holding an
 * earlier export (which exporting again replaces), or holding other files
 * (which the export refuses). */
export type NotesExportFolder = { path: string; state: "empty" | "earlierExport" | "inUse" };

/** Something in a folder being imported that won't become a note, and why. */
export type NotesImportProblem = { file: string; reason: string };

/** What importing a folder would do, read before anything is written. */
export type NotesImportSummary = { path: string; notes: number; dailyNotes: number; files: number; alreadyHere: number; problems: NotesImportProblem[] };

/** What an import did; `problems` are notes that couldn't be saved after all. */
export type NotesImportOutcome = { notes: number; files: number; problems: NotesImportProblem[] };

/** What an export wrote. Files this device hasn't downloaded yet are left out. */
export type NotesExportOutcome = { path: string; notes: number; attachments: number; missingAttachments: number };

/** The lifecycle states included in a note search; omitted scopes mean active notes. */
export type NoteSearchScope = "active" | "all" | "trash" | "starred" | "published";
/** A note matching a search; U+0001 and U+0002 mark the matching text. */
export type NoteSearchHit = { id: string; title: string; dailyDate: string | null; matchSnippet: string; trashed: boolean; starred?: boolean };

export type SyncStatus = {
  state: "idle" | "syncing" | "offline" | "error";
  lastSuccessfulSync: string | null;
  cursor: string | null;
  pendingMutations: number;
  failedMutations: FailedMutation[];
  quarantinedMessages: QuarantinedMessage[];
  error: string | null;
  /** Accounts whose latest check for new mail failed. Failed queued actions are not included. */
  fetchErrors?: AccountSyncError[];
};

export type AccountSyncError = {
  accountId: string;
  error: string;
};

/** Messages of one conversation set aside for the same reason. */
export type QuarantinedMessage = {
  /** One of the messages, named when it is the only one. */
  messageId: string;
  threadId: string;
  error: string;
  /** When the most recent of these messages was first set aside. */
  createdAt: string;
  messageCount: number;
};

/// Reported once at startup only when the local cache had to be recovered
/// (restored from a backup, or recreated fresh) — see `db::open_with_recovery`
/// on the Rust side. `null` (from `recoveryStatus()`) means the database
/// opened normally and no recovery happened.
export type RecoveryStatus =
  | { kind: "restoredFromBackup"; corruptPath: string | null; backupPath: string }
  | { kind: "freshDatabase"; corruptPath: string | null };

export type FailedMutation = {
  id: string;
  kind: ThreadMutation["kind"];
  threadId: string;
  attempts: number;
  error: string;
  createdAt: string;
};

export type OrganizationSummary = {
  orgId: string;
  orgName: string;
  logoDataUrl: string | null;
  managesUpdates: boolean;
  receivesUpdates: boolean;
  mailAccounts: string[];
};

export type GoogleOAuthClientSummary = {
  clientId: string;
  displayName: string;
  projectId: string | null;
  createdAt: string;
  secretAvailable: boolean;
  orgId?: string | null;
  mailAccounts: string[];
  calendarAccounts: string[];
};

export type ParsedGoogleOAuthFile = {
  clientId: string;
  suggestedName: string;
  projectId: string | null;
  alreadyExists: boolean;
  channelNotice?: string | null;
  isLiveChannel?: boolean;
  hasInlineOAuth?: boolean;
  sourceSummary?: string | null;
};

export type OrgSubscriptionSummary = {
  orgId: string;
  orgName: string;
  verifyKeyHex: string;
  hasReadKey: boolean;
  sourceSummary: string;
  pollIntervalSecs: number;
  lastRevision: number;
  lastPolledAt: string | null;
  lastAppliedAt: string | null;
  lastError: string | null;
  createdAt: string;
};

export type ManagedOrgChannelSummary = {
  orgId: string;
  orgName: string;
  verifyKeyHex: string;
  hasReadKey: boolean;
  sourceKind: string;
  sourceSummary: string;
  pollIntervalSecs: number;
  publishedRevision: number;
  lastPublishedAt: string | null;
  clientIds: string[];
  createdAt: string;
};

export type CreateManagedOrgChannelRequest = {
  orgId?: string;
  orgName: string;
  logoPngBase64?: string;
  clientIds: string[];
  encrypted: boolean;
  sourceKind: "https" | "folder" | "s3";
  httpsUrl?: string;
  httpsBearerToken?: string;
  folderPath?: string;
  s3Endpoint?: string;
  s3Region?: string;
  s3Bucket?: string;
  s3Prefix?: string;
  s3PathStyle?: boolean;
  s3ObjectKey?: string;
  s3AccessKeyId?: string;
  s3SecretAccessKey?: string;
  s3SessionToken?: string;
  pollIntervalSecs?: number;
};

export type PublishOrgManifestResult = {
  channel: ManagedOrgChannelSummary;
  outputPath: string;
};

export type AuthStatus = {
  configured: boolean;
  /** The primary mail account's Google credentials are usable. */
  connected: boolean;
  /** At least one calendar account is signed in. */
  calendarConnected?: boolean;
  gmailConfigured?: boolean;
  calendarConfigured?: boolean;
  bundledCalendar?: boolean;
  envOverride?: boolean;
};

/** A mail backend an account can authenticate and sync through. */
export type MailProvider = "gmail" | "imap";

/**
 * How an account models the labels a user can see and act on. Drives which
 * label actions the UI offers, so it never presents one the provider can only
 * reject (see `labelCapabilities`). Mirrors the Rust `LabelModel`.
 * - `gmailLabels`: Gmail's many-to-many labels — create, rename, delete, toggle.
 * - `imapKeywords`: IMAP keyword user labels.
 * - `imapLabelFolders`: IMAP label-folder user labels — create, delete, toggle,
 *   but NOT rename (the folder id is derived from the name, so a rename can
 *   only fail and roll back).
 * - `imapNoUserLabels`: an IMAP account with no user-label storage — no label
 *   actions at all.
 */
export type LabelModel = "gmailLabels" | "imapKeywords" | "imapLabelFolders" | "imapNoUserLabels" | "imapNativeLabels";

/** How a mail connection reaches TLS. Mirrors the Rust `SecurityMode`. */
export type ImapSecurityMode = "implicit_tls" | "start_tls";

/** How an IMAP account stores user labels. */
export type ImapLabelStorage = "keywords" | "folders" | "none";

/** One discovered server endpoint. */
export type DiscoveredServer = {
  host: string;
  port: number;
  security: ImapSecurityMode;
  username: string;
};

/** Autodiscovery result: proposed IMAP + SMTP settings for confirmation. */
export type ImapDiscoveryResult = {
  imap: DiscoveredServer;
  smtp: DiscoveredServer;
  source: string;
};

/** What the cert-trust step shows about an untrusted certificate. */
export type ImapCertificateInfo = {
  subject: string;
  issuer: string;
  sha256Fingerprint: string;
};

/** The certificate probe outcome for the cert-trust step. */
export type ImapCertificateProbe = {
  certificate: ImapCertificateInfo;
  /** True when the cert already chains to a public root (no pin needed). */
  trustedByPlatform: boolean;
};

/** For each pinned server whose certificate changed since it was trusted, the certificate it presents now. */
export type ImapCertificateChanges = {
  imap: ImapCertificateProbe | null;
  smtp: ImapCertificateProbe | null;
};

/** One of the app's system mailbox roles discovery maps a server mailbox onto. Mirrors the Rust `MailboxRole`. */
export type ImapMailboxRole = "sent" | "archive" | "drafts" | "trash" | "junk" | "all";

/** How a role's mailbox was chosen: an authoritative attribute, or a name guess to confirm. */
export type ImapMappingSource = "special_use" | "name_match";

/** One role's proposed mailbox and how it was chosen. */
export type ImapRoleProposal = {
  role: ImapMailboxRole;
  mailbox: string;
  source: ImapMappingSource;
};

/** One selectable mailbox, for the mapping screen's override pickers. */
export type ImapDiscoveredMailbox = {
  name: string;
  delimiter: string | null;
  specialUse: string | null;
};

/** The proposed role mapping plus the selectable-mailbox list the mapping screen renders. */
export type ImapMailboxMapping = {
  /** Negotiated label archive with an All Mail mailbox; no separate Archive needed. */
  labelArchive?: boolean;
  proposals: ImapRoleProposal[];
  selectable: ImapDiscoveredMailbox[];
  /** Potential label containers, including non-selectable hierarchy nodes. */
  labelContainers: ImapDiscoveredMailbox[];
};

/** The confirmed/edited mapping the user commits on the mapping screen. */
export type ImapMailboxMappingCommit = {
  email: string;
  /** The chosen Archive mailbox name, if an existing one was selected. */
  archive: string | null;
  /** Create a new Archive mailbox with this name instead of choosing one. */
  createArchive: string | null;
  /** Confirmed role → mailbox-name choices, keyed by role (`sent`, `trash`, …). */
  mailboxOverrides: Record<string, string>;
  /** Updated label-folder container mailbox, if changed. */
  labelContainer: string | null;
};

/** One address an account may send as, with an optional display name. The first in an account's list is its primary (login) address. */
export type SendingIdentity = { address: string; displayName?: string; replyTo?: string; isDefault?: boolean };

/** An account's sending options for the Settings "Sending" panel (IMAP only). */
export type ImapSendingOptions = {
  /** Ordered send-as identities (login/sign-in address first), with display names. */
  identities: SendingIdentity[];
  /** The user override: true = the server saves its own sent mail, so don't save a copy. */
  serverSavesSentOverride: boolean;
  /** This device's local Sent-copy detection: true server saves its own, false it does not, null not yet decided. */
  sentCopyDetected: boolean | null;
};

/** An IMAP account's non-secret server settings for the Settings panel. */
export type ImapConnectionSettings = {
  imapHost: string;
  imapPort: number;
  imapSecurity: ImapSecurityMode;
  imapUsername: string;
  smtpHost: string;
  smtpPort: number;
  smtpSecurity: ImapSecurityMode;
  smtpUsername: string;
  /** Whether a self-signed certificate is pinned for the current endpoint. */
  imapCertificatePinned: boolean;
  smtpCertificatePinned: boolean;
};

/** Edited server settings for an existing IMAP account. */
export type ImapConnectionUpdate = {
  email: string;
  imapHost: string;
  imapPort: number;
  imapSecurity: ImapSecurityMode;
  imapUsername: string;
  smtpHost: string;
  smtpPort: number;
  smtpSecurity: ImapSecurityMode;
  smtpUsername: string;
  /** A new password; null keeps the stored one. */
  password: string | null;
  /** A newly trusted certificate fingerprint; null keeps any existing pin for the same host and port. */
  imapPinnedFingerprint: string | null;
  smtpPinnedFingerprint: string | null;
};

/** One submitted sending-identity row from the Settings edit form. */
export type SendingIdentityInput = {
  address: string;
  displayName?: string | null;
  replyTo?: string;
  isDefault?: boolean;
};

export type GmailImapSwitchPreview = {
  taskCount: number;
  goalCount: number;
  unverifiedTaskLinks: string[];
  splitInboxes: {
    id: string;
    name: string;
    oldLabelId: string;
    oldLabelName: string | null;
    suggestedLabelId: string | null;
  }[];
  labels: Label[];
};

export type GmailImapSplitLabelChoice = {
  id: string;
  oldLabelId: string;
  labelId: string | null;
};

/** The payload the IMAP setup form sends for "test and save". */
export type ImapSetupRequest = {
  email: string;
  imapHost: string;
  imapPort: number;
  imapSecurity: ImapSecurityMode;
  imapUsername: string;
  imapPassword: string;
  smtpHost: string;
  smtpPort: number;
  smtpSecurity: ImapSecurityMode;
  smtpUsername: string;
  smtpPassword: string | null;
  imapPinnedFingerprint: string | null;
  smtpPinnedFingerprint: string | null;
  labelStorage: ImapLabelStorage;
  labelContainer: string | null;
};

export type Account = {
  email: string;
  displayName: string | null;
  /** Private label for this account; independent of the outgoing sender name. */
  nickname?: string | null;
  color: string;
  status: "connected" | "needs_reauth";
  /** Which backend this account authenticates and syncs through. */
  provider: MailProvider;
  /** How this account models user-visible labels. The UI reads this (via
   * `labelCapabilities`) to hide label actions the provider can only reject,
   * rather than branching on provider names or label ids in components. */
  labelModel: LabelModel;
  sortOrder: number;
  connectedAt: string;
  lastSyncedAt: string | null;
  /** Whether the account is set up on THIS device. False for an account
   * another device synchronized in (or one disconnected here): it is listed
   * as available to set up, and stays out of the switcher and mail views. */
  onThisDevice: boolean;
  oauthClientId?: string | null;
  oauthClientName?: string | null;
  oauthClientMissing?: boolean;
};

export type InboxCount = { total: number; unread: number };
/** Inbox conversation counts keyed by account email. Empty inboxes may be omitted. */
export type AccountInboxCounts = Record<string, InboxCount>;

/**
 * Conversation counts scoped to one account or merged across all accounts.
 * Main excludes conversations claimed by a rule-based split.
 */
export type MailboxUnreadCounts = {
  inbox: number;
  splits: Record<string, number>;
  inboxTotal: number;
  splitTotals: Record<string, number>;
  /** Total starred conversations, including read and archived mail. */
  starred?: number;
};

export type CrashReport = {
  id: string;
  occurredAt: string;
  kind: "error" | "unhandledrejection";
  message: string;
  stack: string | null;
  appVersion: string;
  userAgent: string;
};

export type ContactFormat = "csv" | "vcard";
export interface ContactImportPreview {
  contacts: SaveContactRequest[];
  warnings: string[];
  skipped: number;
}
export interface ContactImportResult { imported: number; skipped: number }

/** Device-local validation failures; scheduling details require temporary consent. */
export type AiDiagnosticSnapshot = {
  captureUntil: string | null;
  entries: {
    at: string;
    requestId: string;
    feature: string;
    provider: string;
    model: string;
    reason: string;
    details: Record<string, string | number | boolean | null> | null;
  }[];
};

/** Device-local read-only connection to the macOS address book. */
export type SystemContactsStatus = {
  supported: boolean;
  permission: "unsupported" | "notDetermined" | "denied" | "restricted" | "authorized" | "limited";
  connection: { sources: { id: string; name: string }[]; selectedSources: string[]; refreshedAt: string | null };
  contactCount: number;
};

/** Standing, configurable Inbox Assistants backed by local SQLite state. */
export type InboxAgentId = "stale_reads" | "resolved_and_expired" | "aging_replies" | "sender_hygiene" | "stale_reads_digest";
export type InboxAgentRunState = "queued" | "running" | "paused" | "completed" | "failed" | "cancelled";
export type ProposalKind = "archive_with_summary" | "archive_as_resolved" | "archive_as_expired" | "draft_reply" | "sender_hygiene" | "digest_item";
export type ProposalState = "pending" | "accepted" | "dismissed" | "superseded" | "expired";

export type InboxAgentConfig = {
  agentId: InboxAgentId;
  name: string;
  description: string;
  enabled: boolean;
  ageDays: number;
  maxThreadsPerRun: number;
  includeStarred: boolean;
  accountId: string | null;
  scheduleHours: number | null;
  lastRun: InboxAgentLastRun | null;
  /** Up to 10 recent completed runs with measured AI usage, newest first; for projecting what a schedule costs. */
  recentRuns: InboxAgentRunCost[];
  updatedAt: number;
};

/** A finished run. `accountId` null means the run covered all accounts. */
export type InboxAgentLastRun = {
  accountId: string | null;
  state: "completed" | "failed";
  error: string | null;
  scanned: number;
  proposed: number;
  /** Unix seconds. */
  finishedAt: number;
  /** False for runs that finished before usage was tracked; `usage` is then empty and unknown. */
  usageRecorded: boolean;
  /** What the run asked of each AI model; empty with `usageRecorded` means it made no AI calls. */
  usage: InboxAgentRunUsage[];
};

/** One run's requests to one AI model. Same shape as the priced fields of `AiUsageDay`. */
export type InboxAgentRunUsage = {
  provider: string;
  model: string;
  requests: number;
  inputTokens: number;
  outputTokens: number;
  reportedCostRequests: number;
  reportedCostUsd: number;
};

export type InboxAgentRunCost = {
  runId: string;
  /** Unix seconds. */
  finishedAt: number;
  accountId: string | null;
  usage: InboxAgentRunUsage[];
};

export type UpdateInboxAgentConfig = {
  agentId: InboxAgentId;
  enabled: boolean;
  ageDays: number;
  maxThreadsPerRun: number;
  includeStarred: boolean;
  accountId: string | null;
  scheduleHours: number | null;
};

export type AiRunConfig = {
  provider: "none" | "openai" | "anthropic" | "openrouter" | "fireworks" | "straitly" | "custom";
  model: string;
  fastModel: string | null;
  endpoint: string | null;
  customEndpointId?: string | null;
  reasoning: "default" | "off";
};

export type InboxAgentRun = {
  id: string;
  agentId: InboxAgentId;
  accountId: string | null;
  state: InboxAgentRunState;
  reason: string | null;
  scannedCount: number;
  proposedCount: number;
  createdAt: number;
  startedAt: number | null;
  finishedAt: number | null;
};

export type AssistantProposalEvidence = {
  kind: string;
  id: string;
  label: string;
  excerpt: string | null;
};

export type ProposalPayload = {
  summary?: string;
  takeaways?: string[];
  deadline?: string | null;
  noteTitle?: string;
  suggestSaveToNote?: boolean;
  resolvedByKind?: string;
  resolvedById?: string;
  taskCompletionSource?: "user" | "reply" | "external";
  expiredDate?: string;
  messageId?: string;
  replyDraft?: string;
  gentleOutDraft?: string;
  /** Sender Hygiene: the sender's normalized address and display name. */
  senderEmail?: string;
  senderName?: string;
  agingUnreadCount?: number;
  quickDismissCount?: number;
  dismissCount?: number;
  /** The sender's conversations still in the Inbox. */
  inboxThreadIds?: string[];
  recommendation?: "unsubscribe" | "mute";
};

export type InboxAgentProposal = {
  id: string;
  agentId: InboxAgentId;
  accountId: string;
  threadId: string;
  threadRevision: string;
  threadSubject: string;
  threadSender: string;
  threadLastReceivedAt: string;
  threadSnippet: string;
  threadUnread: boolean;
  threadStarred: boolean;
  kind: ProposalKind;
  state: ProposalState;
  headline: string;
  reason: string;
  payload: ProposalPayload;
  evidence: AssistantProposalEvidence[];
  createdAt: number;
  updatedAt: number;
};

export type InboxAgentsSnapshot = {
  runnerEnabled: boolean;
  agents: InboxAgentConfig[];
  activeRuns: InboxAgentRun[];
  proposals: InboxAgentProposal[];
};

/** Meeting Recording settings. Device-local: never synced or exported. */
export type TranscriptionEngineChoice = "auto" | "speechAnalyzer" | "whisper";
export type TranscriptionModelChoice = "fast" | "accurate";
export type KeepAudio = "days7" | "days30" | "untilDeleted" | "untilTranscribed";
export type TrayNextMeetingTitle = "titleAndTime" | "timeOnly" | "off";
export type AudioInputDevice = { uid: string; name: string; isDefault: boolean; isBluetooth: boolean };
export type RecordingSettings = {
  recordMeetings: boolean;
  microphoneDeviceUid: string | null;
  transcriptionEngine: TranscriptionEngineChoice;
  transcriptionModel: TranscriptionModelChoice;
  transcriptionLanguage: string | null;
  /** Transcribe in batches while the meeting is recorded; off waits for Stop. */
  transcribeDuringMeetings: boolean;
  keepAudio: KeepAudio;
  offerToRecord: boolean;
  showUpcomingMeetingsInTray: boolean;
  trayNextMeetingTitle: TrayNextMeetingTitle;
  remindToTell: boolean;
  summarizeWithAi: boolean;
  includeMyNotes: boolean;
  attachTranscript: boolean;
  consentAcknowledged: boolean;
  customVocabulary: string[];
  cloudTranscriptionEnabled: boolean;
  cloudTranscriptionDisclosureAcknowledged: boolean;
  cloudTranscriptionDefault: boolean;
  cloudTranscriptionProvider: import("./aiSettings").AiProvider | null;
  cloudTranscriptionModel: string;
  cloudTranscriptionEndpoint: string | null;
  cloudTranscriptionCustomEndpointId?: string | null;
  cloudTranscriptionDiarize: boolean;
};

export type VocabularySuggestion = {
  term: string;
  threadCount: number;
};

export type RecordingTrackName = "mic" | "system";
export type RecordingTrackStatus = { track: RecordingTrackName; state: "active" | "restarting" | "failed" | "unavailable"; signalActive: boolean };
export type RecordingStopReason = "lengthLimit" | "lowDisk" | "allTracksFailed" | "systemSleep";
export type SystemAudioSupport = { kind: "available" } | { kind: "needsMacos"; major: number; minor: number } | { kind: "unsupported" };
export type RecordingStatus = {
  state: "idle" | "recording" | "paused";
  recordingId: string | null;
  title: string | null;
  eventRef: import("./noteEntities").NoteReference | null;
  elapsedMs: number;
  tracks: RecordingTrackStatus[];
  systemAudio: SystemAudioSupport;
  systemAudioSilentWarning: boolean;
  lastStopReason: RecordingStopReason | null;
  stillRecordingNudge?: boolean;
};

export type MeetingRecordingState = "recording" | "interrupted" | "recorded" | "transcribing" | "transcribed" | "failed";
/** A recording as listed under its meeting. */
export type MeetingRecording = {
  id: string;
  eventRef: import("./noteEntities").NoteReference | null;
  title: string;
  startedAt: string;
  endedAt: string | null;
  durationMs: number;
  state: MeetingRecordingState;
  error: string | null;
  /** True once the audio files were deleted (retention or Delete Audio). */
  audioDeleted: boolean;
  /** Whole percent 0-100 while state is "transcribing"; null otherwise. */
  transcriptionPercent: number | null;
  transcriptionWaitReason?: string;
  hasRecap?: boolean;
  reviewedOperationId?: string | null;
  /** True when this recording can be continued (see the backend eligibility rules). */
  continuable?: boolean;
  tracks: { track: RecordingTrackName; state: "active" | "failed" | "unavailable"; deviceName: string | null; firstFrameOffsetMs: number | null; error: string | null }[];
};

export type RecapTimeRange = { startMs: number; endMs: number };
export type RecapEvidence = { segmentId: number; startMs: number; speaker: TranscriptSpeaker | null; speakerLabel: string; text: string };
export type RecapDecision = { text: string; evidence: RecapEvidence[] };
export type RecapAction = { text: string; owner: "you" | "attendee" | "unclear"; assignee?: string | null; evidence: RecapEvidence[] };
export type RecapQuestion = { text: string; evidence: RecapEvidence[] };
export type MeetingRecap = {
  summary: string;
  decisions: RecapDecision[];
  actions: RecapAction[];
  openQuestions: RecapQuestion[];
  withheldCount: number;
  includedNotes: boolean;
  range: RecapTimeRange | null;
};
export type RecordingReviewContext = {
  recording: MeetingRecording;
  recap: MeetingRecap | null;
  transcriptBytes: number;
  overBudget: boolean;
  durationMs: number;
  hasUserNotes: boolean;
  notesExcludedFromAi: boolean;
};

export type TranscriptionModelName = TranscriptionModelChoice;
export type TranscriptionModelStatus = {
  model: TranscriptionModelName;
  /** Pinned size of the model file, for size labels and progress. */
  bytes: number;
  state: "absent" | "downloading" | "verifying" | "ready" | "failed";
  /** Bytes on disk so far. Above 0 while absent or failed means a partial download that Download resumes. */
  receivedBytes: number;
  /** Why the last download or load failed, in plain words; null otherwise. */
  error: string | null;
};
export type TranscriptSpeaker = "you" | "others";
export type RecordingTranscript = {
  recordingId: string;
  /** False when only the microphone was recorded; every line's speaker is then null. */
  speakerLabels: boolean;
  lines: { startMs: number; endMs: number; speaker: TranscriptSpeaker | null; speakerLabel?: string | null; text: string }[];
};

/** What this device can record, from `recording_capabilities`. `supported` is false off macOS, where all recording UI is hidden. */
export type RecordingCapabilities = { supported: boolean; systemAudio: SystemAudioSupport; speechAnalyzer: boolean };
export type MicrophonePermission = "granted" | "denied" | "restricted";
export type RecordingPermissions = { microphone: MicrophonePermission };
/** Recordings kept on this Mac. */
export type RecordingsUsage = { recordings: number; audioBytes: number };
export type RecordingStartRequest = { eventRef: import("./noteEntities").NoteReference | null; title: string; attendees?: string[] };
