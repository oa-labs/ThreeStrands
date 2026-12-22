import type { BriefEvidence } from "./ai";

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

/** The key algorithm of an S/MIME signing certificate the OS store offers. Mirrors the Rust `SigningKeyKind` serde names. */
export type SigningKeyKind = "rsa" | "ecdsaP256" | "ecdsaP384";

/** One signable certificate for a sending address: display metadata only, never key material. Mirrors the Rust candidate view. */
export type SigningCandidate = {
  fingerprint: string;
  subject: string;
  issuer: string;
  /** RFC 3339 instants the certificate is valid from/until. */
  notBefore: string;
  notAfter: string;
  keyKind: SigningKeyKind;
};

/**
 * The signing identities available for one address. `storeAvailable`
 * is false where this platform has no OS identity store yet (an
 * empty `candidates` with a store means "no certificate for this
 * address" instead).
 */
export type SigningIdentities = {
  storeAvailable: boolean;
  /**
   * Whether the store is managed by ThreeStrands itself (currently
   * the Linux PKCS#12 store), so the UI offers import and remove.
   * False for OS stores, whose certificates the user manages in the
   * OS UI instead.
   */
  managesIdentities: boolean;
  candidates: SigningCandidate[];
};

/** A PKCS#12 file picked for import, held natively under an opaque token until the password is submitted. */
export type SigningIdentityFile = {
  token: string;
  fileName: string;
};

/** The certificate an import stored, with every address it can sign for. */
export type ImportedSigningIdentity = SigningCandidate & {
  addresses: string[];
};

/**
 * The per-sending-identity signing preference: sign by default, and
 * optionally the pinned certificate fingerprint. This non-secret
 * preference is all that settings transfer carries — keys stay in
 * the OS store. Mirrors the Rust `SigningPreference` (sender address
 * normalized, fingerprint lower-case hex or null).
 */
export type SigningPreference = {
  /** Local outgoing server assessment. Never part of transferred settings. */
  signingRoute?: "other" | "possibleBridge" | "protonBridge";
  accountId: string;
  address: string;
  signByDefault: boolean;
  certificateFingerprint: string | null;
};

/** A creation or latest saved edit within a range, for the Today Done card. */
export type DoneNote = {
  id: string;
  title: string;
  preview: string;
  at: string;
  edited: boolean;
};
