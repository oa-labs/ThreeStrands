import type { MessageAttachment } from "./mail";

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
 * Verdicts from ThreeStrands' own client-side DKIM verification of the
 * message (raw Authentication-Results headers are never trusted): "pass"
 * when a check passed, otherwise its result ("fail", "neutral", "none").
 * ThreeStrands does not check SPF, so `spf` is always null and
 * `spfDomains` empty.
 */
export type AuthenticationVerdicts = {
  spf: string | null;
  dkim: string | null;
  dmarc: string | null;
  /** Signing domains of the DKIM signatures that passed. */
  dkimDomains: string[];
  /** Envelope sender (smtp.mailfrom) domains of the SPF checks that passed. */
  spfDomains: string[];
  /** Whether a passing DKIM signature aligns with the From domain. */
  dkimAligned: boolean;
};

/** Trust signals read from a message's stored headers. */
export type MessageTrust = {
  /** The From address's domain; empty when From has no address. */
  fromDomain: string;
  /** Null when ThreeStrands has not checked this sender yet. */
  authentication: AuthenticationVerdicts | null;
  /** The Reply-To address, only when it belongs to another organization than From. */
  replyTo: string | null;
  /**
   * ThreeStrands' own S/MIME verdict; null unless the message's outermost
   * MIME layer is S/MIME (a nested signed part never counts).
   */
  smime: SmimeVerdict | null;
};

/** Where a message's S/MIME verification stands. */
export type SmimeStatus =
  | "notChecked"
  | "trusted"
  | "expired"
  | "untrustedIssuer"
  | "revoked"
  | "trustUnavailable"
  | "emailMismatch"
  | "wrongUsage"
  | "invalidSignature"
  | "weakAlgorithm"
  | "malformed"
  | "certificateMissing"
  | "unsupportedEncrypted";

/** ThreeStrands' own verdict on a message's outermost S/MIME layer. */
export type SmimeVerdict = {
  kind: "detachedSigned" | "opaqueSigned" | "encrypted";
  status: SmimeStatus;
  /** The signer certificate the status is about, when one was found (failures included). */
  certificate: SmimeCertificate | null;
  /** e.g. "SHA-256". */
  digestAlgorithm: string | null;
  /** e.g. "RSASSA-PKCS1-v1_5", "ECDSA". */
  signatureAlgorithm: string | null;
  /** The sender-claimed signing time (ISO 8601); informational, never used for validity. */
  signingTime: string | null;
  /** When ThreeStrands verified the signature (ISO 8601). */
  verifiedAt: string | null;
  /** Shown once but not stored, so an explicit check can still reach a final result. */
  provisional?: boolean;
};

/** Display metadata for an S/MIME signer certificate. */
export type SmimeCertificate = {
  /** Subject distinguished name. */
  subject: string;
  /** Issuer distinguished name. */
  issuer: string;
  /** Email addresses the certificate names (subjectAltName rfc822Name). */
  sanEmails: string[];
  /** ISO 8601. */
  notBefore: string;
  /** ISO 8601. */
  notAfter: string;
  /** Lower-case hex SHA-256 of the certificate. */
  sha256Fingerprint: string;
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

/** Keep-in-touch settings change only through their own commands, never through the profile form. */
export type SaveContactRequest = Omit<ContactProfile, "sentCount" | "receivedCount" | "lastInteractedAt" | "id" | "keepInTouch" | "keepInTouchDueAt" | "timeZone"> & { id: string | null };

export type ContactFieldSuggestion = { field: "displayName" | "role" | "company" | "phone" | "location" | "bio" | "link"; value: string; sourceMessageId: string; sourceThreadId: string; excerpt: string };

export type ContactEnrichmentResult = { suggestions: ContactFieldSuggestion[]; messagesReviewed: number; hasMore: boolean };

export type ContactFormat = "csv" | "vcard";

export interface ContactImportPreview {
  contacts: SaveContactRequest[];
  warnings: string[];
  skipped: number;
}

export interface ContactImportResult { imported: number; skipped: number }

/** Device-local read-only connection to the macOS address book. */
export type SystemContactsStatus = {
  supported: boolean;
  permission: "unsupported" | "notDetermined" | "denied" | "restricted" | "authorized" | "limited";
  connection: { sources: { id: string; name: string }[]; selectedSources: string[]; refreshedAt: string | null };
  contactCount: number;
};
