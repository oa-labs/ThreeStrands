import type { Label } from "./organize";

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

export type MicrosoftOAuthClientSummary = {
  clientId: string;
  tenantId: string;
  displayName: string;
  createdAt: string;
  orgId: string | null;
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
  /** A Microsoft Entra client (bundled or saved) can sign in to Outlook.com / Microsoft 365 mail and calendar. */
  microsoftOAuthConfigured?: boolean;
  /** The built-in default Microsoft Entra client is present in this build. */
  bundledMicrosoft?: boolean;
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

/** How an IMAP account authenticates. Mirrors the Rust `ImapAuthMethod`. */
export type ImapAuthMethod = "password" | "microsoft_oauth";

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

/** Per-account IMAP attachment download policy. */
export type ImapAttachmentDownloadMode = "automatic" | "all" | "on_demand";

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
  authMethod: ImapAuthMethod;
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

/** The payload the Microsoft IMAP setup sends to sign in and test both servers. Omitted servers default to Outlook.com / Microsoft 365. */
export type MicrosoftImapConnectRequest = {
  oauthClientId?: string;
  expectedEmail?: string;
  imapHost?: string;
  imapPort?: number;
  imapSecurity?: ImapSecurityMode;
  smtpHost?: string;
  smtpPort?: number;
  smtpSecurity?: ImapSecurityMode;
  imapPinnedFingerprint?: string | null;
  smtpPinnedFingerprint?: string | null;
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
  /** How an IMAP account authenticates, populated on read; absent for Gmail. */
  imapAuthMethod?: ImapAuthMethod | null;
};

export type InboxCount = { total: number; unread: number };

/** Inbox conversation counts keyed by account email. Empty inboxes may be omitted. */
export type AccountInboxCounts = Record<string, InboxCount>;
