import { openDocs, SETTINGS_HELP } from "./helpDocs";
import { useSettingsOperation } from "./settingsOperations";
import { SignaturesSettings, SignatureDefaultsDialog } from "./SignaturesSettings";
import type { SignatureState } from "./signatures";
import {
  Activity,
  AppWindow,
  ArrowLeftRight,
  BellOff,
  Bot,
  Building2,
  CalendarDays,
  Captions,
  Coffee,
  Check,
  Clock,
  Download,
  History,
  Inbox,
  KeyRound,
  Layers,
  ListChecks,
  Mail,
  Mic,
  Network,
  NotebookPen,
  Palette,
  Search,
  ShieldCheck,
  Sparkles,
  Signature,
  Terminal,
  TextQuote,
  UserCog,
  UserPen,
  type LucideIcon,
} from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { Modal } from "./AppChrome";
import { DefaultAppsSettings } from "./DefaultAppsSettings";
import { DownloadsSettings } from "./DownloadsSettings";
import type { Label, RecoveryStatus, SyncStatus } from "./domain";
import type { SettingsImportResult } from "./userPreferences";
import { queuePortablePreferences } from "./syncedPreferences";
import { ReplicatedSyncSettings } from "./ReplicatedSyncSettings";
import { PendingRecoveryPhraseDialog } from "./RecoveryPhraseDialog";
import { ICON_SIZE } from "./iconSizes";
import { DiagnosticsSettings } from "./DiagnosticsSettings";
import { AppearanceSettings, StartupSettings, TodayBackdropSettings } from "./AppearanceSettings";
import { ReadingSettings } from "./ReadingSettings";
import { NotesSettings } from "./NotesSettings";
import { MeetingRecordingSettings, MeetingSummarySettings, MeetingTranscriptionSettings } from "./MeetingRecordingSettings";
import { ConnectedAssistantsSettings } from "./ConnectedAssistantsSettings";
import { useRecording } from "./recordingContext";
import { AccountsSettings } from "./AccountsSettings";
import { OrganizationsSettings } from "./OrganizationsSettings";
import { AvailabilityProfilesSettings } from "./AvailabilitySettings";
import { AvailabilityAccountDefaultsSettings, MeetingTypeProfilesSettings } from "./AvailabilityChoiceSettings";
import { CalendarAccountsSettings } from "./CalendarAccountsSettings";
import { SplitInboxesSettings } from "./SplitInboxesSettings";
import { MutedSendersSettings } from "./MutedSendersSettings";
import { BlockedSendersSettings } from "./BlockedSendersSettings";
import { SnippetsSettings } from "./SnippetsSettings";
import { AiProvidersSettings } from "./AiProvidersSettings";
import { AiModelsSettings } from "./AiModelsSettings";
import { AiActivitySettings } from "./AiActivitySettings";
import { WritingProfileSettings } from "./WritingProfileSettings";
import { aiAreaEnabled, readAiFeatures, readAiProvider } from "./aiSettings";
import { PrivacySettings } from "./PrivacySettings";
import { ProfilesSettings } from "./ProfilesSettings";
import { DataTransferSettings } from "./DataTransferSettings";
import type {
  SettingsSection,
  SyncDiagnosticsActions,
  SettingsPreferences,
  GoogleOAuthClientsState,
  OrganizationSettingsState,
  MailAccountSettings,
  CalendarAccountSettingsState,
  SplitInboxSettingsState,
  MutedSenderSettingsState,
  SnippetSettingsState,
} from "./settingsPanelTypes";
import { SEARCH_INPUT_ATTRIBUTES } from "./searchInputAttributes";

type SettingsGroup = "General" | "Accounts" | "Workflow" | "Availability" | "Meeting Recording" | "AI Features" | "Connected Assistants" | "Integrations" | "System";

type SettingsSectionDefinition = {
  id: SettingsSection;
  label: string;
  group: SettingsGroup;
  description: string;
  keywords: string;
  icon: LucideIcon;
  /** Every control on the page saves as it changes, with no Save button. */
  autosaves?: boolean;
};

const SETTINGS_GROUPS: SettingsGroup[] = ["General", "Accounts", "Workflow", "Availability", "Meeting Recording", "AI Features", "Connected Assistants", "Integrations", "System"];

export const SETTINGS_SECTIONS: SettingsSectionDefinition[] = [
  { id: "appearance", label: "Appearance", group: "General", description: "Choose how ThreeStrands looks and what it opens to.", keywords: "theme light dark accent color font size family email zoom magnification minimum email font size accessibility start startup launch open today backdrop sky sun moon evening", icon: Palette, autosaves: true },
  { id: "defaultApps", label: "Default Apps", group: "General", description: "Open email links and calendar invitations in ThreeStrands.", keywords: "mailto default email reader mail client ics calendar invitation handler macos windows linux", icon: AppWindow },
  { id: "downloads", label: "Downloads", group: "General", description: "Choose where attachments are saved and whether to ask each time.", keywords: "downloads folder attachment save prompt ask directory path", icon: Download, autosaves: true },
  { id: "accounts", label: "Mail Accounts", group: "Accounts", description: "Connect mail accounts and manage their identity and order.", keywords: "gmail imap smtp sender name color reconnect disconnect", icon: Mail },
  { id: "calendarAccounts", label: "Calendar Accounts", group: "Accounts", description: "Connect calendars and choose which ones appear in the sidebar.", keywords: "google microsoft outlook office 365 calendar connect selection", icon: CalendarDays },
  { id: "organizations", label: "Organizations", group: "Accounts", description: "Join an organization, link work accounts, and manage team setup and logos.", keywords: "workspace google oauth setup join code updates brand logo", icon: Building2 },
  { id: "reading", label: "Reading & Triage", group: "Workflow", description: "Choose when conversations are marked read and what opens next as you triage.", keywords: "mark read unread delay timer never manually archive archiving trash delete snooze return next older newer advance conversation inbox count account rail badge", icon: Inbox, autosaves: true },
  { id: "splitInboxes", label: "Split Inboxes", group: "Workflow", description: "Create focused inbox views for the messages that matter.", keywords: "filtered inbox domain label address pattern saved search views query", icon: Inbox },
  { id: "mutedSenders", label: "Muted Senders", group: "Workflow", description: "Review senders whose new mail skips the Inbox.", keywords: "mute muted sender newsletter archive automatically skip inbox unmute rule block blocked unblock spam junk", icon: BellOff },
  { id: "signatures", label: "Signatures", group: "Workflow", description: "Create signatures and choose defaults for each sending address.", keywords: "signature sign-off logo alias footer compose", icon: Signature },
  { id: "snippets", label: "Snippets", group: "Workflow", description: "Manage reusable text for faster replies.", keywords: "canned text reply templates compose", icon: TextQuote },
  { id: "writingProfile", label: "Writing Profile", group: "Workflow", description: "Tell Draft Review who you are and how to review your email, for each account.", keywords: "about you review instructions draft review feedback ai sales tone role company", icon: UserPen, autosaves: true },
  { id: "notes", label: "Notes", group: "Workflow", description: "Choose how the note editor shows Markdown, and import or export your notes.", keywords: "notes markdown syntax editor formatting hide hybrid show wysiwyg import export folder files backup reflect obsidian sync space storage meeting date title format occurrence", icon: NotebookPen, autosaves: true },
  // Profiles define hours; accounts and meeting types choose profiles.
  { id: "availability", label: "Profiles", group: "Availability", description: "Set when you’re willing to meet, with a profile for each part of your life.", keywords: "availability profiles available working hours timezone duration slot increment drive time buffer minimum notice lead time break between meetings daily meeting limit max meetings per day default meetings", icon: Clock, autosaves: true },
  { id: "availabilityAccounts", label: "Account Defaults", group: "Availability", description: "Choose the profile each email account normally uses.", keywords: "availability profile mail account usual hours default", icon: UserCog, autosaves: true },
  { id: "meetingTypes", label: "Meeting Types", group: "Availability", description: "Choose the profile lunch, coffee, and other invitations use.", keywords: "availability profile breakfast lunch dinner coffee invitation meeting type hours", icon: Coffee, autosaves: true },
  { id: "meetingRecording", label: "Recording & Menu Bar", group: "Meeting Recording", description: "Record meetings on this Mac, choose your microphone, and manage menu bar controls.", keywords: "record recording meeting microphone audio system sound consent keep delete retention participants remind menu bar tray countdown offer", icon: Mic, autosaves: true },
  { id: "meetingTranscription", label: "Transcription & Vocabulary", group: "Meeting Recording", description: "Choose on-device or cloud transcription, custom vocabulary, and Sent-mail suggestions.", keywords: "transcribe transcription model whisper apple speech language vocabulary custom suggest sent mail cloud openrouter mai diarize", icon: Captions, autosaves: true },
  { id: "meetingSummaries", label: "Summaries", group: "Meeting Recording", description: "Turn on AI meeting recaps and customize summary instructions across devices.", keywords: "summarize summary recap ai instructions formatting topics bullets presets sync", icon: ListChecks, autosaves: true },
  { id: "ai", label: "Providers", group: "AI Features", description: "Connect AI providers, save API keys, and add custom endpoints.", keywords: "ai provider api key keychain openrouter straitly openai anthropic fireworks custom endpoint", icon: KeyRound },
  { id: "aiSettings", label: "Settings & Models", group: "AI Features", description: "Choose default models, turn AI features on or off, and set a daily budget.", keywords: "ai model reasoning fast draft summary actions briefs budget prices", icon: Sparkles },
  { id: "aiActivity", label: "Activity", group: "AI Features", description: "Review AI usage totals, recent calls, active requests, and request provenance.", keywords: "ai usage tokens cost recent calls activity history provenance", icon: History },
  { id: "connectedAssistants", label: "Access & Permissions", group: "Connected Assistants", description: "Control whether local assistants can connect, what they can do, and which data they can see.", keywords: "connected assistants mcp ai assistant access permissions accounts calendar tasks notes contacts", icon: Bot },
  { id: "connectedAssistantsSetup", label: "Client Setup & Remote", group: "Connected Assistants", description: "Connect Claude, Codex, Cursor, VS Code, the CLI, or a remote assistant like Grok Bot.", keywords: "connected assistants mcp setup claude desktop claude code codex cursor vscode cli skill streamable http grok bot tunnel", icon: Terminal },
  { id: "connectedAssistantsTokens", label: "Tokens & Activity", group: "Connected Assistants", description: "Manage headless access tokens, connected clients, and recent assistant activity.", keywords: "connected assistants access tokens revoke headless clients disconnect forget audit activity log", icon: KeyRound },
  { id: "replicatedSync", label: "Replicated Sync", group: "Integrations", description: "Keep your accounts, notes, tasks, and settings synced across your devices with end-to-end encryption.", keywords: "folder s3 encrypted", icon: Network },
  { id: "privacy", label: "Privacy", group: "System", description: "Control local retention and remote message content.", keywords: "storage retention remote images cache", icon: ShieldCheck, autosaves: true },
  { id: "diagnostics", label: "Diagnostics", group: "System", description: "Inspect sync health, AI failures, application logs, and crash-reporting controls.", keywords: "sync status errors crash reports troubleshooting AI suggestions logs capture", icon: Activity, autosaves: true },
  { id: "appProfiles", label: "App Profiles", group: "System", description: "Switch between isolated profiles with separate accounts, settings, and local data.", keywords: "profile demo account workspace directory isolated switch", icon: Layers },
  { id: "data", label: "Data Transfer", group: "System", description: "Move encrypted settings and account metadata between devices.", keywords: "import export backup password", icon: ArrowLeftRight },
];

export function Settings({
  section,
  onSectionChange,
  onClose,
  preferences,
  mailAccounts,
  oauthClients,
  organizationSettings,
  onManageFolders,
  calendarAccounts,
  splitInboxes,
  mutedSenders,
  labelsByAccount,
  signatures,
  snippets,
  syncStatus,
  recoveryStatus,
  syncDiagnostics,
  onAiConfigChange,
  onCheckForUpdates,
  onSettingsImported,
  onOpenNote,
}: {
  section: SettingsSection;
  onSectionChange(section: SettingsSection): void;
  onClose(): void;
  preferences: SettingsPreferences;
  mailAccounts: MailAccountSettings;
  oauthClients?: GoogleOAuthClientsState;
  organizationSettings?: OrganizationSettingsState;
  onManageFolders?(account: string): void;
  calendarAccounts: CalendarAccountSettingsState;
  splitInboxes: SplitInboxSettingsState;
  mutedSenders: MutedSenderSettingsState;
  labelsByAccount: Record<string, Label[]>;
  signatures?: SignatureState;
  snippets: SnippetSettingsState;
  syncStatus: SyncStatus | null;
  recoveryStatus: RecoveryStatus | null;
  syncDiagnostics?: SyncDiagnosticsActions;
  onAiConfigChange(): void;
  onCheckForUpdates?(): void;
  onSettingsImported(result: SettingsImportResult): Promise<void>;
  /** Closes Settings and opens a note in Notes. */
  onOpenNote?(noteId: string): void;
}) {
  const [signatureAccount, setSignatureAccount] = useState<string | undefined>(undefined);
  // Kept here so Meeting Types' Edit Profile can open Profiles on that profile.
  const [availabilityProfileId, setAvailabilityProfileId] = useState<string | undefined>(undefined);
  const [settingsQuery, setSettingsQuery] = useState("");
  const helpOperation = useSettingsOperation();
  const settingsPanelRef = useRef<HTMLDivElement>(null);
  const selectedSectionButtonRef = useRef<HTMLButtonElement>(null);
  // Replicated Sync's own section handles its "not enabled yet" state
  // itself (it shows the "enable replicated sync" toggle there) — the nav
  // entry must stay visible even before that toggle is on, or there would
  // be no way to reach the toggle at all.
  const recording = useRecording();
  const isRecordingSection = (id: SettingsSection) =>
    id === "meetingRecording" || id === "meetingTranscription" || id === "meetingSummaries";
  const availableSections = SETTINGS_SECTIONS.filter((item) => !isRecordingSection(item.id) || recording.supported);
  const normalizedSettingsQuery = settingsQuery.trim().toLocaleLowerCase();
  const visibleSections = availableSections.filter((item) =>
    !normalizedSettingsQuery
    || `${item.label} ${item.group} ${item.description} ${item.keywords}`.toLocaleLowerCase().includes(normalizedSettingsQuery)
  );
  const selectedSection = availableSections.find((item) => item.id === section) ?? availableSections[0]!;

  useEffect(() => {
    if (settingsPanelRef.current) settingsPanelRef.current.scrollTop = 0;
  }, [section]);

  return (
    <>
    <Modal title="Settings" className="settings-modal" initialFocusRef={selectedSectionButtonRef} onClose={onClose}>
      <div className="settings-body">
        <nav
          className="settings-nav"
          aria-label="Settings sections"
          onKeyDown={(event) => {
            if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
            if (event.target instanceof HTMLInputElement) return;
            event.preventDefault();
            if (visibleSections.length === 0) return;
            const currentIndex = visibleSections.findIndex((item) => item.id === section);
            const delta = event.key === "ArrowDown" ? 1 : -1;
            const startIndex = currentIndex < 0 ? (delta === 1 ? -1 : 0) : currentIndex;
            const next = visibleSections[(startIndex + delta + visibleSections.length) % visibleSections.length]!;
            onSectionChange(next.id);
            event.currentTarget.querySelector<HTMLButtonElement>(`[data-section-id="${next.id}"]`)?.focus();
          }}
        >
          <label className="settings-search">
            <Search size={ICON_SIZE.sm} aria-hidden="true" />
            <input
              type="search"
              {...SEARCH_INPUT_ATTRIBUTES}
              value={settingsQuery}
              aria-label="Search Settings"
              placeholder="Search settings"
              onChange={(event) => {
                const nextQuery = event.target.value;
                setSettingsQuery(nextQuery);
                const normalized = nextQuery.trim().toLocaleLowerCase();
                if (!normalized) return;
                const matches = availableSections.filter((item) =>
                  `${item.label} ${item.group} ${item.description} ${item.keywords}`.toLocaleLowerCase().includes(normalized)
                );
                const [firstMatch] = matches;
                if (firstMatch && !matches.some((item) => item.id === section)) {
                  onSectionChange(firstMatch.id);
                }
              }}
            />
          </label>
          <div className="settings-nav-sections">
            {SETTINGS_GROUPS.map((group) => {
              const groupSections = visibleSections.filter((item) => item.group === group);
              if (groupSections.length === 0) return null;
              return (
                <div className="settings-nav-group" key={group}>
                  <span className="settings-nav-group-label">{group}</span>
                  {groupSections.map((item) => (
                    <button
                      key={item.id}
                      type="button"
                      data-section-id={item.id}
                      className={`settings-nav-item${item.id === section ? " active" : ""}`}
                      aria-current={item.id === section ? "true" : undefined}
                      ref={item.id === section ? selectedSectionButtonRef : undefined}
                      onClick={(event) => {
                        event.currentTarget.focus();
                        onSectionChange(item.id);
                      }}
                    >
                      <item.icon size={ICON_SIZE.sm} aria-hidden="true" />
                      {item.label}
                    </button>
                  ))}
                </div>
              );
            })}
            {visibleSections.length === 0 ? <p className="settings-nav-empty">No settings found</p> : null}
          </div>
        </nav>
        <div className="settings-panel" ref={settingsPanelRef}>
          <header className="settings-page-header">
            <span className="settings-page-icon" aria-hidden="true">
              {visibleSections.length === 0 ? <Search size={ICON_SIZE.lg} /> : <selectedSection.icon size={ICON_SIZE.lg} />}
            </span>
            <div className="settings-page-title">
              <h2>{visibleSections.length === 0 ? "Search settings" : selectedSection.label}</h2>
              <p>{visibleSections.length === 0 ? "No matching controls or sections are currently visible." : selectedSection.description}</p>
            </div>
            {visibleSections.length > 0 ? (
              <div className="settings-page-actions">
                {selectedSection.autosaves ? (
                  <span className="settings-save-note"><Check size={ICON_SIZE.xs} aria-hidden="true" /> Changes save automatically</span>
                ) : null}
                <button type="button" className="btn-link" disabled={helpOperation.busy} onClick={() => {
                  const help = SETTINGS_HELP[section];
                  helpOperation.runFor(section, () => openDocs(help.slug, help.section));
                }} aria-label={`Help with ${selectedSection.label}`}>{helpOperation.busy ? "Opening Help…" : "Help"}</button>
              </div>
            ) : null}
          </header>
          {helpOperation.pending === section ? (
            <p className="settings-hint" role="status">Opening help in your browser…</p>
          ) : null}
          {helpOperation.errorKey === section ? (
            <p className="form-error" role="alert">Could not open help. {helpOperation.error}</p>
          ) : null}
          {visibleSections.length === 0 ? (
            <div className="settings-search-empty">
              <strong>No settings match “{settingsQuery.trim()}”</strong>
              <p>Try a feature name, account, privacy, or sync.</p>
              <button className="btn" type="button" onClick={() => setSettingsQuery("")}>Clear search</button>
            </div>
          ) : (
            <>
          {section === "replicatedSync" ? <ReplicatedSyncSettings onOpenNote={onOpenNote} /> : null}
          {section === "appearance" ? (
            <AppearanceSettings
              theme={preferences.theme}
              onThemeChange={preferences.setTheme}
              accent={preferences.accent}
              onAccentChange={preferences.setAccent}
              fontScale={preferences.fontScale}
              onFontScaleChange={preferences.setFontScale}
              emailZoom={preferences.emailZoom}
              onEmailZoomChange={preferences.setEmailZoom}
              emailMinimumFontSize={preferences.emailMinimumFontSize}
              onEmailMinimumFontSizeChange={preferences.setEmailMinimumFontSize}
              emailTextColors={preferences.emailTextColors}
              onEmailTextColorsChange={preferences.setEmailTextColors}
              fontFamily={preferences.fontFamily}
              onFontFamilyChange={preferences.setFontFamily}
            />
          ) : null}
          {section === "reading" ? (
            <ReadingSettings
              showTotalInboxCount={preferences.showTotalInboxCount}
              onShowTotalInboxCountChange={preferences.setShowTotalInboxCount}
              markReadOnArchive={preferences.markReadOnArchive}
              onMarkReadOnArchiveChange={preferences.setMarkReadOnArchive}
              markReadOnOpen={preferences.markReadOnOpen}
              onMarkReadOnOpenChange={preferences.setMarkReadOnOpen}
              markReadOnTrash={preferences.markReadOnTrash}
              onMarkReadOnTrashChange={preferences.setMarkReadOnTrash}
              markReadOnSnooze={preferences.markReadOnSnooze}
              onMarkReadOnSnoozeChange={preferences.setMarkReadOnSnooze}
              snoozeReturnsUnread={preferences.snoozeReturnsUnread}
              onSnoozeReturnsUnreadChange={preferences.setSnoozeReturnsUnread}
              afterTriage={preferences.afterTriage}
              onAfterTriageChange={preferences.setAfterTriage}
              autoReadDelaySeconds={preferences.autoReadDelaySeconds}
              onAutoReadDelayChange={preferences.setAutoReadDelaySeconds}
            />
          ) : null}
          {section === "appearance" ? <><StartupSettings /><TodayBackdropSettings /></> : null}
          {section === "defaultApps" ? <DefaultAppsSettings /> : null}
          {section === "downloads" ? <DownloadsSettings /> : null}
          {section === "accounts" ? (
            <AccountsSettings
              authStatus={mailAccounts.authStatus}
              accounts={mailAccounts.accounts}
              availableAccounts={mailAccounts.availableAccounts}
              accountLogos={organizationSettings?.accountLogos}
              onManageOrganizations={organizationSettings ? () => onSectionChange("organizations") : undefined}
              oauthClients={oauthClients}
              onSignatureDefaults={signatures ? setSignatureAccount : undefined}
              onManageFolders={onManageFolders}
              onAdd={mailAccounts.add}
              onImapConnected={mailAccounts.refresh}
              onGmailImapSwitched={mailAccounts.refreshAfterGmailSwitch}
              onRemove={mailAccounts.remove}
              onRemoveEverywhere={mailAccounts.removeEverywhere}
              onReconnect={mailAccounts.reconnect}
              onSetDisplayName={mailAccounts.setDisplayName}
              onSetNickname={mailAccounts.setNickname}
              onSetColor={mailAccounts.setColor}
              onReorder={mailAccounts.reorder}
            />
          ) : null}
          {section === "calendarAccounts" ? (
            <CalendarAccountsSettings
              authStatus={mailAccounts.authStatus}
              oauthClients={oauthClients}
              mailAccounts={mailAccounts.accounts}
              accountLogos={organizationSettings?.accountLogos}
              accounts={calendarAccounts.accounts}
              calendars={calendarAccounts.calendars}
              calendarsError={calendarAccounts.calendarsError}
              calendarFailures={calendarAccounts.calendarFailures}
              calendarsLoaded={calendarAccounts.calendarsLoaded}
              onAdd={calendarAccounts.add}
              onReconnect={calendarAccounts.reconnect}
              onRemove={calendarAccounts.remove}
              onRemoveEverywhere={calendarAccounts.removeEverywhere}
              onReorder={calendarAccounts.reorder}
              onSetSelection={calendarAccounts.setSelection}
              onSetAvailabilitySelection={calendarAccounts.setAvailabilitySelection}
            />
          ) : null}
          {section === "organizations" && organizationSettings ? (
            <OrganizationsSettings accounts={mailAccounts.accounts} settings={organizationSettings} googleSetup={oauthClients} />
          ) : null}
          {section === "availability" ? (
            <AvailabilityProfilesSettings
              preferences={preferences.availabilityPreferences}
              onChange={preferences.setAvailabilityPreferences}
              profiles={preferences.availabilityProfiles}
              onProfilesChange={preferences.setAvailabilityProfiles}
              accounts={mailAccounts.accounts}
              selectedProfileId={availabilityProfileId}
              onSelectProfile={setAvailabilityProfileId}
            />
          ) : null}
          {section === "availabilityAccounts" ? (
            <AvailabilityAccountDefaultsSettings
              profiles={preferences.availabilityProfiles}
              onProfilesChange={preferences.setAvailabilityProfiles}
              accounts={mailAccounts.accounts}
              onOpenProfiles={() => onSectionChange("availability")}
            />
          ) : null}
          {section === "meetingTypes" ? (
            <MeetingTypeProfilesSettings
              profiles={preferences.availabilityProfiles}
              onProfilesChange={preferences.setAvailabilityProfiles}
              onEditProfile={(id) => {
                setAvailabilityProfileId(id);
                onSectionChange("availability");
              }}
              onOpenProfiles={() => onSectionChange("availability")}
            />
          ) : null}
          {section === "splitInboxes" ? (
            <SplitInboxesSettings
              splitInboxes={splitInboxes.views ?? splitInboxes.splitInboxes}
              catalogError={splitInboxes.error}
              onCreateSearch={splitInboxes.createSearch}
              onUpdateSearch={splitInboxes.updateSearch}
              accounts={mailAccounts.accounts}
              activeAccountId={mailAccounts.activeAccountId}
              labelsByAccount={labelsByAccount}
              showStarredInbox={preferences.showStarredInbox}
              onShowStarredInboxChange={preferences.setShowStarredInbox}
              onCreate={splitInboxes.create}
              onRename={splitInboxes.rename}
              onRelinkLabel={splitInboxes.relinkLabel}
              onDelete={splitInboxes.remove}
              onReorder={splitInboxes.reorder}
            />
          ) : null}
          {section === "mutedSenders" ? (
            <>
              <MutedSendersSettings rules={mutedSenders.senderRules} onUnmute={mutedSenders.unmute} />
              <BlockedSendersSettings rules={mutedSenders.senderRules} onUnblock={mutedSenders.unmute} />
            </>
          ) : null}
          {section === "signatures" && signatures ? <SignaturesSettings library={signatures} accounts={mailAccounts.accounts} /> : null}
          {section === "writingProfile" ? (
            <WritingProfileSettings
              accounts={mailAccounts.accounts}
              draftReviewOn={readAiProvider() !== "none" && aiAreaEnabled(readAiFeatures(), "writing")}
              onOpenAiSettings={() => onSectionChange("ai")}
              onChange={queuePortablePreferences}
            />
          ) : null}
          {section === "snippets" ? (
            <SnippetsSettings
              snippets={snippets.snippets}
              onCreate={snippets.create}
              onUpdate={snippets.update}
              onDelete={snippets.remove}
            />
          ) : null}
          {section === "notes" ? <NotesSettings /> : null}
          {section === "meetingRecording" && recording.capabilities?.supported ? <MeetingRecordingSettings capabilities={recording.capabilities} /> : null}
          {section === "meetingTranscription" && recording.capabilities?.supported ? (
            <MeetingTranscriptionSettings
              capabilities={recording.capabilities}
              onOpenAiSettings={() => onSectionChange("ai")}
            />
          ) : null}
          {section === "meetingSummaries" && recording.capabilities?.supported ? (
            <MeetingSummarySettings
              aiConfigured={readAiProvider() !== "none"}
              onOpenAiSettings={() => onSectionChange("ai")}
              onChange={queuePortablePreferences}
            />
          ) : null}
          {section === "ai" ? (
            <AiProvidersSettings
              onChange={() => { onAiConfigChange(); queuePortablePreferences(); }}
              onOpenModelsSettings={() => onSectionChange("aiSettings")}
            />
          ) : null}
          {section === "aiSettings" ? (
            <AiModelsSettings
              onChange={() => { onAiConfigChange(); queuePortablePreferences(); }}
              onOpenProvidersSettings={() => onSectionChange("ai")}
            />
          ) : null}
          {section === "aiActivity" ? <AiActivitySettings /> : null}
          {section === "connectedAssistants" ? <ConnectedAssistantsSettings page="access" accounts={mailAccounts.accounts} calendarAccounts={calendarAccounts.accounts} /> : null}
          {section === "connectedAssistantsSetup" ? <ConnectedAssistantsSettings page="setup" accounts={mailAccounts.accounts} calendarAccounts={calendarAccounts.accounts} /> : null}
          {section === "connectedAssistantsTokens" ? <ConnectedAssistantsSettings page="tokens" accounts={mailAccounts.accounts} calendarAccounts={calendarAccounts.accounts} /> : null}
          {section === "privacy" ? (
            <PrivacySettings
              loadRemoteImages={preferences.loadRemoteImages}
              onLoadRemoteImagesChange={preferences.setLoadRemoteImages}
            />
          ) : null}
          {section === "diagnostics" ? (
            <DiagnosticsSettings
              status={syncStatus}
              recovery={recoveryStatus}
              accountCount={mailAccounts.accounts.length}
              actions={syncDiagnostics}
              onCheckForUpdates={onCheckForUpdates}
            />
          ) : null}
          {section === "appProfiles" ? <ProfilesSettings /> : null}
          {section === "data" ? (
            <DataTransferSettings onImported={onSettingsImported} importFirst={mailAccounts.accounts.length === 0} />
          ) : null}
            </>
          )}
        </div>
      </div>
    </Modal>
    {signatureAccount && signatures ? <SignatureDefaultsDialog account={signatureAccount} library={signatures} onClose={() => setSignatureAccount(undefined)} /> : null}
    {/* A sibling after Settings, not a child: effects run children-first, so
        nesting it would let Settings mark it inert and take the Escape stack
        above it whenever Settings reopens with a phrase still pending. */}
    <PendingRecoveryPhraseDialog />
    </>
  );
}
