import { getStorageItem, setStorageItem } from "./clientStorage";
import type { SettingsSection } from "./settingsPanelTypes";

const SETTINGS_SECTION_KEY = "threestrands.settings.lastSection";
const sections: Record<SettingsSection, true> = {
  appearance: true,
  reading: true,
  defaultApps: true,
  downloads: true,
  accounts: true,
  organizations: true,
  calendarAccounts: true,
  availability: true,
  availabilityAccounts: true,
  meetingTypes: true,
  splitInboxes: true,
  mutedSenders: true,
  snippets: true,
  signatures: true,
  writingProfile: true,
  notes: true,
  meetingRecording: true,
  meetingTranscription: true,
  meetingSummaries: true,
  ai: true,
  aiSettings: true,
  aiActivity: true,
  connectedAssistants: true,
  connectedAssistantsSetup: true,
  connectedAssistantsTokens: true,
  replicatedSync: true,
  privacy: true,
  diagnostics: true,
  appProfiles: true,
  data: true,
};

/** Navigation stays on this device, outside the portable settings format. */
export function readSettingsSection(): SettingsSection {
  try {
    const saved = getStorageItem(SETTINGS_SECTION_KEY);
    if (saved && Object.hasOwn(sections, saved)) return saved as SettingsSection;
  } catch {
    // Settings must remain reachable if local storage is unavailable.
  }
  return "appearance";
}

export function saveSettingsSection(section: SettingsSection): void {
  try {
    setStorageItem(SETTINGS_SECTION_KEY, section);
  } catch {
    // In-memory navigation still works when storage is unavailable.
  }
}
