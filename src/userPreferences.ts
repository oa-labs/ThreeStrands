import { EMAIL_TEXT_COLORS, EMAIL_ZOOM, type EmailTextColors } from "./emailRenderingPolicy";
import { invoke } from "@tauri-apps/api/core";
import {
  readAiCustomEndpointId,
  readAiCustomEndpoints,
  readAiEndpoint,
  readAiFastModel,
  readAiFeatures,
  readAiModel,
  readAiProvider,
  saveAiCustomEndpointId,
  saveAiCustomEndpoints,
  saveAiEndpoint,
  saveAiFastModel,
  saveAiFeatures,
  saveAiModel,
  saveAiProvider,
  refreshAiCatalogPricesIfStale,
  type AiCustomEndpoint,
  type AiFeatureFlags,
  type AiProvider,
} from "./aiSettings";
import { readAccent, saveAccent, type Accent } from "./accent";
import { readCalendarColors, saveCalendarColors, type CalendarColorMap } from "./calendarColors";
import { readFontScale, saveFontScale } from "./fontScale";
import {
  readShowStarredInbox, saveShowStarredInbox,
  readMarkReadOnArchive, saveMarkReadOnArchive,
  readMarkReadOnOpen, saveMarkReadOnOpen,
  readMarkReadOnTrash, saveMarkReadOnTrash,
  readShowTotalInboxCount, saveShowTotalInboxCount,
  readMarkReadOnSnooze, saveMarkReadOnSnooze,
  readSnoozeReturnsUnread, saveSnoozeReturnsUnread,
  readAfterTriage, saveAfterTriage, DEFAULT_AFTER_TRIAGE, type AfterTriage,
  readAutoReadDelaySeconds,
  readAvailabilityPreferences,
  readAvailabilityProfiles,
  readFontFamily,
  readEmailMinimumFontSize,
  readEmailTextColors,
  readEmailZoom,
  readLoadRemoteImages,
  readSelectedAccountId,
  saveAutoReadDelaySeconds,
  saveAvailabilityPreferences,
  saveAvailabilityProfiles,
  sharedDriveTimeBuffer,
  DEFAULT_AVAILABILITY_PROFILES,
  saveFontFamily,
  saveEmailMinimumFontSize,
  saveEmailTextColors,
  saveEmailZoom,
  saveLoadRemoteImages,
  saveSelectedAccountId,
} from "./settings";
import { readTheme, saveTheme, type Theme } from "./theme";
import { readMeetingSummaryInstructions, saveMeetingSummaryInstructions } from "./meetingSummaryInstructions";
import { readWritingProfiles, saveWritingProfiles, type WritingProfileMap } from "./writingProfiles";
import type { AvailabilityPreferences, AvailabilityProfiles, MailProvider } from "./domain";

/**
 * The complete allowlist of webview-owned preferences that may cross devices.
 * Secrets, diagnostics, cached mail, window geometry, and transient UI layout
 * are intentionally absent. Native-owned account metadata, Split Inboxes, and
 * retention are added by the trusted layer when it creates the bundle.
 */
export type ExportablePreferences = {
  /** Earlier exports default to showing the automatic Starred tab. */
  showStarredInbox?: boolean;
  theme: Theme;
  accent: Accent;
  fontScale: number;
  fontFamily: string;
  /** Absent in exports made before email zoom; defaults to 100%. */
  emailZoom?: number;
  emailMinimumFontSize: number;
  /** Absent in exports made before email text colors; defaults to the contrast floor. */
  emailTextColors?: EmailTextColors;
  /** Earlier exports preserve unread status when archiving. */
  markReadOnArchive?: boolean;
  /** Earlier exports always mark opened conversations read. */
  markReadOnOpen?: boolean;
  /** Earlier exports preserve unread status when moving to Trash. */
  markReadOnTrash?: boolean;
  showTotalInboxCount?: boolean;
  /** Earlier exports preserve unread status when snoozing. */
  markReadOnSnooze?: boolean;
  /** Earlier exports return snoozed conversations with their read status unchanged. */
  snoozeReturnsUnread?: boolean;
  /** Earlier exports open the next older conversation. */
  afterTriage?: AfterTriage;
  autoReadDelaySeconds: number;
  loadRemoteImages: boolean;
  selectedAccountId: string | null;
  aiProvider: AiProvider;
  aiModel: string;
  /** Blank means every feature uses `aiModel`. */
  aiFastModel: string;
  aiEndpoint: string;
  /** Optional on the wire: omitted when no custom endpoints are configured. */
  aiCustomEndpoints?: AiCustomEndpoint[];
  /** Optional on the wire: omitted when no named custom endpoint is selected. */
  aiCustomEndpointId?: string | null;
  aiFeatures: AiFeatureFlags;
  /** The shared timezone and slot increment, with the default profile's hours. */
  availabilityPreferences: AvailabilityPreferences;
  /** Optional on the wire: exports with only the default profile omit it. */
  availabilityProfiles?: AvailabilityProfilesOnTheWire;
  /** Optional on the wire: exports without colors omit it. */
  calendarColors?: CalendarColorMap;
  /** Optional on the wire: exports without writing profiles omit it. */
  writingProfiles?: WritingProfileMap;
  /** Optional on the wire: exports without custom meeting summary instructions omit it. */
  meetingSummaryInstructions?: string;
};

/**
 * Every exported profile still carries `driveTimeBufferMinutes`, equal to the
 * shared buffer, so older versions that read it per profile see the right
 * value. Newer versions fold any larger legacy value into the shared one.
 */
export type AvailabilityProfilesOnTheWire = Omit<AvailabilityProfiles, "otherProfiles"> & {
  otherProfiles: (AvailabilityProfiles["otherProfiles"][number] & { driveTimeBufferMinutes: number })[];
};

export type SettingsImportResult = {
  preferences: ExportablePreferences;
  accountCount: number;
  splitInboxCount: number;
  contactCount: number;
  contactGroupCount: number;
  senderRuleCount: number;
  calendarAccountCount: number;
};

export function readExportablePreferences(): ExportablePreferences {
  const availabilityPreferences = readAvailabilityPreferences();
  const availabilityProfiles = readAvailabilityProfiles();
  const aiCustomEndpoints = readAiCustomEndpoints();
  const aiCustomEndpointId = readAiCustomEndpointId();
  return {
    showStarredInbox: readShowStarredInbox(),
    theme: readTheme(),
    accent: readAccent(),
    fontScale: readFontScale(),
    fontFamily: readFontFamily(),
    emailZoom: readEmailZoom(),
    emailMinimumFontSize: readEmailMinimumFontSize(),
    emailTextColors: readEmailTextColors(),
    markReadOnArchive: readMarkReadOnArchive(),
    markReadOnOpen: readMarkReadOnOpen(),
    markReadOnTrash: readMarkReadOnTrash(),
    showTotalInboxCount: readShowTotalInboxCount(),
    markReadOnSnooze: readMarkReadOnSnooze(),
    snoozeReturnsUnread: readSnoozeReturnsUnread(),
    afterTriage: readAfterTriage(),
    autoReadDelaySeconds: readAutoReadDelaySeconds(),
    loadRemoteImages: readLoadRemoteImages(),
    selectedAccountId: readSelectedAccountId(),
    aiProvider: readAiProvider(),
    aiModel: readAiModel(),
    aiFastModel: readAiFastModel(),
    aiEndpoint: readAiEndpoint(),
    ...(aiCustomEndpoints.length > 0 ? { aiCustomEndpoints } : {}),
    ...(aiCustomEndpointId ? { aiCustomEndpointId } : {}),
    aiFeatures: readAiFeatures(),
    availabilityPreferences,
    availabilityProfiles: {
      ...availabilityProfiles,
      otherProfiles: availabilityProfiles.otherProfiles.map((profile) => ({ ...profile, driveTimeBufferMinutes: availabilityPreferences.driveTimeBufferMinutes })),
    },
    calendarColors: readCalendarColors(),
    writingProfiles: readWritingProfiles(),
    meetingSummaryInstructions: readMeetingSummaryInstructions(),
  };
}

export function applyExportablePreferences(
  preferences: ExportablePreferences,
  { explicitMeetingSummaryDefault = false } = {},
): void {
  saveShowStarredInbox(preferences.showStarredInbox ?? true);
  saveTheme(preferences.theme);
  saveAccent(preferences.accent);
  saveFontScale(preferences.fontScale);
  saveFontFamily(preferences.fontFamily);
  saveEmailZoom(preferences.emailZoom ?? EMAIL_ZOOM.defaultPercent);
  saveEmailMinimumFontSize(preferences.emailMinimumFontSize ?? 0);
  saveEmailTextColors(preferences.emailTextColors ?? EMAIL_TEXT_COLORS.defaultMode);
  saveMarkReadOnArchive(preferences.markReadOnArchive ?? false);
  saveMarkReadOnOpen(preferences.markReadOnOpen ?? true);
  saveMarkReadOnTrash(preferences.markReadOnTrash ?? false);
  saveShowTotalInboxCount(preferences.showTotalInboxCount ?? false);
  saveMarkReadOnSnooze(preferences.markReadOnSnooze ?? false);
  saveSnoozeReturnsUnread(preferences.snoozeReturnsUnread ?? false);
  saveAfterTriage(preferences.afterTriage ?? DEFAULT_AFTER_TRIAGE);
  saveAutoReadDelaySeconds(preferences.autoReadDelaySeconds);
  saveLoadRemoteImages(preferences.loadRemoteImages);
  saveSelectedAccountId(preferences.selectedAccountId);
  saveAiProvider(preferences.aiProvider);
  saveAiModel(preferences.aiModel);
  saveAiFastModel(preferences.aiFastModel ?? "");
  saveAiEndpoint(preferences.aiEndpoint);
  saveAiCustomEndpoints(preferences.aiCustomEndpoints ?? []);
  saveAiCustomEndpointId(preferences.aiCustomEndpointId ?? null);
  saveAiFeatures(preferences.aiFeatures);
  // Exports from before the buffer was shared hold one per profile; keep the largest.
  if (typeof preferences.availabilityPreferences === "object" && preferences.availabilityPreferences !== null && !Array.isArray(preferences.availabilityPreferences)) {
    saveAvailabilityPreferences({
      ...preferences.availabilityPreferences,
      driveTimeBufferMinutes: sharedDriveTimeBuffer(preferences.availabilityPreferences.driveTimeBufferMinutes, preferences.availabilityProfiles),
    });
  }
  // Absent from exports made before profiles, or with only the default profile.
  saveAvailabilityProfiles(preferences.availabilityProfiles ?? DEFAULT_AVAILABILITY_PROFILES);
  // Absent from exports made before calendar colors, or with none set.
  saveCalendarColors(preferences.calendarColors ?? {});
  // Absent from exports made before writing profiles, or with none written.
  saveWritingProfiles(preferences.writingProfiles ?? {});
  // Absent from exports made before custom meeting summary instructions, or when empty.
  saveMeetingSummaryInstructions(preferences.meetingSummaryInstructions, { explicitDefault: explicitMeetingSummaryDefault });
}

export async function exportSettings(password: string): Promise<string | null> {
  return invoke("export_settings", {
    preferences: readExportablePreferences(),
    password,
  });
}

/** One account in a settings file, before the user picks where to set it up. */
export type SettingsImportAccount = {
  email: string;
  displayName: string | null;
  nickname: string | null;
  provider: MailProvider;
  /** Already connected on this device; importing never changes that. */
  setUpHere: boolean;
};

export type SettingsImportPreview = { accounts: SettingsImportAccount[] };

/** Chooses and decrypts a settings file without applying it. Resolves with
 * null when the file dialog is cancelled. */
export async function previewSettingsImport(password: string): Promise<SettingsImportPreview | null> {
  return invoke<SettingsImportPreview | null>("preview_settings_import", { password });
}

/** Applies the previewed file. Accounts in `notHere` are listed as set up on
 * other devices instead of waiting to be reconnected on this one. */
export async function applySettingsImport(notHere: string[]): Promise<SettingsImportResult> {
  const result = await invoke<SettingsImportResult>("apply_settings_import", { notHere });
  applyExportablePreferences(result.preferences);
  void refreshAiCatalogPricesIfStale().catch(() => {});
  return result;
}

export async function cancelSettingsImport(): Promise<void> {
  await invoke("cancel_settings_import");
}
