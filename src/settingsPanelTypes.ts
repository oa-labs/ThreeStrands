import type { TeamSetupDraft } from "./useTeamSetupDraft";
import type { MailView } from "./mailViews";
import type { SavedSearch } from "./savedSearches";
import type { EmailTextColors } from "./emailRenderingPolicy";
import type {
  Account,
  AuthStatus,
  AvailabilityPreferences,
  AvailabilityProfiles,
  CalendarAccount,
  CalendarOption,
  CreateManagedOrgChannelRequest,
  GoogleOAuthClientSummary,
  ManagedOrgChannelSummary,
  OrganizationSummary,
  OrgSubscriptionSummary,
  ParsedGoogleOAuthFile,
  PublishOrgManifestResult,
  SenderRule,
  Snippet,
  SplitInbox,
  SplitInboxMatchKind,
} from "./domain";
import type { Accent } from "./accent";
import type { Theme } from "./theme";
import type { AfterTriage, FontFamily } from "./settings";

export type SettingsSection = "reading" | "replicatedSync" | "appearance" | "defaultApps" | "downloads" | "accounts" | "organizations" | "calendarAccounts" | "availability" | "availabilityAccounts" | "meetingTypes" | "splitInboxes" | "mutedSenders" | "snippets" | "signatures" | "writingProfile" | "notes" | "meetingRecording" | "meetingTranscription" | "meetingSummaries" | "ai" | "aiSettings" | "aiActivity" | "connectedAssistants" | "connectedAssistantsSetup" | "connectedAssistantsTokens" | "privacy" | "diagnostics" | "appProfiles" | "data";

export type SyncDiagnosticsActions = {
  retryFailed(): Promise<void>;
  dismissProblems(): Promise<void>;
  dismissRecovery(): void;
};

/**
 * Settings takes one object per domain rather than one prop per field. Each
 * object is structurally satisfied by the hook that owns that domain's state
 * (`useAppPreferences`, `useAccounts`, `useCalendarAccounts`,
 * `useSplitInboxes`, `useSnippets`), so App can hand them through unchanged.
 */
export type SettingsPreferences = {
  showStarredInbox: boolean;
  setShowStarredInbox(value: boolean): void;
  theme: Theme;
  setTheme(theme: Theme): void;
  accent: Accent;
  setAccent(accent: Accent): void;
  fontScale: number;
  setFontScale(value: number): void;
  emailZoom: number;
  setEmailZoom(value: number): void;
  emailMinimumFontSize: number;
  setEmailMinimumFontSize(value: number): void;
  emailTextColors: EmailTextColors;
  setEmailTextColors(value: EmailTextColors): void;
  fontFamily: FontFamily;
  setFontFamily(value: FontFamily): void;
  markReadOnArchive: boolean;
  setMarkReadOnArchive(value: boolean): void;
  markReadOnOpen: boolean;
  showTotalInboxCount: boolean;
  setShowTotalInboxCount(value: boolean): void;
  markReadOnTrash: boolean;
  setMarkReadOnTrash(value: boolean): void;
  markReadOnSnooze: boolean;
  setMarkReadOnSnooze(value: boolean): void;
  snoozeReturnsUnread: boolean;
  setSnoozeReturnsUnread(value: boolean): void;
  afterTriage: AfterTriage;
  setAfterTriage(value: AfterTriage): void;
  setMarkReadOnOpen(value: boolean): void;
  autoReadDelaySeconds: number;
  setAutoReadDelaySeconds(value: number): void;
  loadRemoteImages: boolean;
  setLoadRemoteImages(value: boolean): void;
  availabilityPreferences: AvailabilityPreferences;
  setAvailabilityPreferences(value: AvailabilityPreferences): void;
  availabilityProfiles: AvailabilityProfiles;
  setAvailabilityProfiles(value: AvailabilityProfiles, preferences?: AvailabilityPreferences): void;
};

export type GoogleOAuthClientsState = {
  clients: GoogleOAuthClientSummary[];
  subscriptions?: OrgSubscriptionSummary[];
  managedChannels?: ManagedOrgChannelSummary[];
  refresh(): Promise<GoogleOAuthClientSummary[]>;
  pickFile(): Promise<ParsedGoogleOAuthFile | null>;
  stageOrgCode(code: string): Promise<ParsedGoogleOAuthFile>;
  saveStaged(displayName: string): Promise<GoogleOAuthClientSummary | null>;
  cancelStaged(): Promise<void>;
  rename(clientId: string, displayName: string): Promise<GoogleOAuthClientSummary>;
  remove(clientId: string): Promise<void>;
  exportOrgCode(clientId: string, orgName?: string): Promise<string>;
  pollSubscription?(orgId: string): Promise<OrgSubscriptionSummary>;
  unsubscribe?(orgId: string): Promise<void>;
  teamSetup?: TeamSetupDraft;
  pickOrganizationLogo?(): Promise<string | null>;
  createManagedChannel?(request: CreateManagedOrgChannelRequest): Promise<ManagedOrgChannelSummary>;
  publishManagedChannel?(
    orgId: string,
    clientIds?: string[],
    rotateSigningKey?: boolean,
  ): Promise<PublishOrgManifestResult>;
  exportManagedJoinCode?(orgId: string, includeInlineOAuth: boolean): Promise<string>;
  deleteManagedChannel?(orgId: string): Promise<void>;
};

export type OrganizationSettingsState = {
  organizations: OrganizationSummary[];
  accountLogos: ReadonlyMap<string, string>;
  add(name: string): Promise<void>;
  remove(orgId: string): Promise<void>;
  chooseLogo(orgId: string): Promise<void>;
  removeLogo(orgId: string): Promise<void>;
  setMailAccountOrganization(email: string, orgId: string | null): Promise<void>;
};

export type MailAccountSettings = {
  authStatus: AuthStatus | null;
  accounts: Account[];
  /** Accounts set up on other devices but not this one. */
  availableAccounts?: Account[];
  activeAccountId: string | null;
  refresh?(): Promise<void>;
  refreshAfterGmailSwitch?(): Promise<void>;
  add(oauthClientId?: string): Promise<void>;
  remove(email: string): Promise<void>;
  removeEverywhere(email: string): Promise<void>;
  reconnect(email: string, oauthClientId?: string): Promise<void>;
  setDisplayName(email: string, displayName: string | null): Promise<void>;
  setNickname(email: string, nickname: string | null): Promise<void>;
  setColor(email: string, color: string): Promise<void>;
  reorder(emails: string[]): Promise<void>;
};

export type CalendarAccountSettingsState = {
  accounts: CalendarAccount[];
  calendars: CalendarOption[];
  calendarsError: string | null;
  /** Per-account listing failures, keyed by account email. */
  calendarFailures: Record<string, string>;
  /** True once the calendar list has loaded at least once. */
  calendarsLoaded: boolean;
  add(oauthClientId?: string): Promise<void>;
  reconnect(
    email: string,
    options?: { oauthClientId?: string; useDefaultClient?: boolean },
  ): Promise<void>;
  remove(email: string): Promise<void>;
  removeEverywhere(email: string): Promise<void>;
  reorder(emails: string[]): Promise<void>;
  setSelection(accountId: string, calendarIds: string[]): Promise<void>;
  setAvailabilitySelection(accountId: string, calendarIds: string[]): Promise<void>;
};

export type SplitInboxSettingsState = {
  views?: MailView[];
  error?: string | null;
  createSearch?(search: Omit<SavedSearch, "id">): Promise<void>;
  updateSearch?(id: string, search: Omit<SavedSearch, "id">): Promise<void>;
  splitInboxes: SplitInbox[];
  create(name: string, matchKind: SplitInboxMatchKind, matchValue: string, accountId: string): Promise<void>;
  rename(id: string, name: string): Promise<void>;
  relinkLabel?(id: string, labelId: string): Promise<void>;
  remove(id: string): Promise<void>;
  reorder(ids: string[]): Promise<void>;
};

export type MutedSenderSettingsState = {
  senderRules: SenderRule[];
  unmute(id: string): Promise<void>;
};

export type SnippetSettingsState = {
  snippets: Snippet[];
  create(name: string, body: string): Promise<Snippet>;
  update(id: string, name: string, body: string): Promise<Snippet>;
  remove(id: string): Promise<void>;
};
