import { openUrl } from "./openExternal";
import { docsUrl } from "./gettingStartedSteps";
import type { SettingsSection } from "./settingsPanelTypes";

/** Context links are shared with docs validation; credentials never enter URLs. */
export const SETTINGS_HELP: Record<SettingsSection, { slug: string; section?: string }> = {
  accounts: { slug: "mail-accounts" },
  organizations: { slug: "mail-accounts", section: "organizations" },
  calendarAccounts: { slug: "calendar", section: "connect-google-calendar" },
  availability: { slug: "calendar", section: "schedule" },
  availabilityAccounts: { slug: "calendar", section: "availability-profiles" },
  meetingTypes: { slug: "calendar", section: "availability-profiles" },
  replicatedSync: { slug: "sync" },
  appearance: { slug: "appearance" },
  reading: { slug: "triage", section: "mark-as-read" },
  defaultApps: { slug: "getting-started", section: "settings-worth-a-look" },
  downloads: { slug: "getting-started", section: "settings-worth-a-look" },
  splitInboxes: { slug: "triage", section: "split-inboxes" },
  mutedSenders: { slug: "triage", section: "newsletter-controls" },
  snippets: { slug: "compose", section: "snippets" },
  signatures: { slug: "compose", section: "signatures" },
  writingProfile: { slug: "ai", section: "writing" },
  notes: { slug: "notes", section: "markdown-syntax" },
  meetingRecording: { slug: "meeting-recording" },
  meetingTranscription: { slug: "meeting-recording", section: "transcription" },
  meetingSummaries: { slug: "meeting-recording", section: "review-a-recording" },
  ai: { slug: "ai", section: "set-up-a-provider" },
  aiSettings: { slug: "ai", section: "set-up-a-provider" },
  aiActivity: { slug: "ai", section: "usage-and-cost" },
  connectedAssistants: { slug: "ai", section: "connected-assistants" },
  connectedAssistantsSetup: { slug: "ai", section: "connect-via-mcp" },
  connectedAssistantsTokens: { slug: "ai", section: "use-the-cli-and-headless-daemon" },
  privacy: { slug: "privacy" },
  diagnostics: { slug: "troubleshooting" },
  appProfiles: { slug: "getting-started", section: "app-profiles" },
  data: { slug: "settings-and-sync" },
};

/** Opens help in the system browser, keeping the application webview in place. */
export function openDocs(slug = "index", section?: string): Promise<void> {
  return openUrl(docsUrl(slug, section));
}
