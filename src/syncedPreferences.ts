import { isTauri } from "./runtime";
import { invoke } from "@tauri-apps/api/core";
import { applyExportablePreferences, readExportablePreferences, type ExportablePreferences } from "./userPreferences";
import {
  AI_PROVIDERS,
  DEFAULT_AI_FEATURES,
  refreshAiCatalogPricesIfStale,
  type AiCustomEndpoint,
  type AiFeatureFlags,
  type AiProvider,
} from "./aiSettings";
import { logBackgroundFailure } from "./errors";
import { AFTER_TRIAGE_CHOICES, type AfterTriage } from "./settings";
import {
  isDefaultMeetingSummaryInstructions,
  readStoredMeetingSummaryInstructions,
  sanitizeMeetingSummaryInstructions,
  USE_DEFAULT_MEETING_SUMMARY_INSTRUCTIONS,
} from "./meetingSummaryInstructions";

const pendingWrites = new Set<Promise<void>>();

const BOOLEAN_PREFERENCE_KEYS = [
  "showStarredInbox",
  "markReadOnArchive",
  "markReadOnOpen",
  "markReadOnTrash",
  "showTotalInboxCount",
  "markReadOnSnooze",
  "snoozeReturnsUnread",
  "loadRemoteImages",
] as const;

function isPlainObject(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/**
 * Records this device's portable preferences for cross-device sync. The
 * backend ignores the call unless replicated sync is active. Appearance and
 * device navigation stay on this device: text size and fonts depend on the
 * display and the fonts installed on it.
 */
export function queuePortablePreferences(): void {
  if (!isTauri()) return;
  void queuePortablePreferencesAndWait().catch(logBackgroundFailure("Saving synced preferences"));
}

/** Queues the current portable preference record and waits for native storage. */
export async function queuePortablePreferencesAndWait(): Promise<void> {
  if (!isTauri()) return;
  const {
    selectedAccountId: _deviceNavigation,
    theme: _deviceTheme,
    accent: _deviceAccent,
    fontScale: _deviceFontScale,
    fontFamily: _deviceFontFamily,
    emailMinimumFontSize: _deviceEmailMinimumFontSize,
    emailZoom: _deviceEmailZoom,
    emailTextColors: _deviceEmailTextColors,
    meetingSummaryInstructions: _exportedMeetingSummaryInstructions,
    ...preferences
  } = readExportablePreferences();
  const instructions = readStoredMeetingSummaryInstructions();
  const replicatedInstructions = instructions === "" ? USE_DEFAULT_MEETING_SUMMARY_INSTRUCTIONS : instructions;
  const payload = replicatedInstructions === undefined
    ? preferences
    : { ...preferences, meetingSummaryInstructions: replicatedInstructions };
  const earlierWrites = [...pendingWrites];
  const write = (async () => {
    // Keep rapid setting changes in the order the user made them.
    if (earlierWrites.length) await Promise.allSettled(earlierWrites);
    await invoke<void>("update_synced_preferences", { preferences: payload });
  })();
  pendingWrites.add(write);
  try {
    await write;
  } finally {
    pendingWrites.delete(write);
  }
}

/** Applies portable preferences synchronized from another device, if any. */
export async function pullSyncedPreferences(): Promise<boolean> {
  if (!isTauri()) return false;
  // A status event can arrive while a settings change is still being written.
  // Read after that write, so the pull cannot restore the previous value.
  while (pendingWrites.size) await Promise.allSettled([...pendingWrites]);
  const beforePull = readExportablePreferences();
  const instructionsBeforePull = readStoredMeetingSummaryInstructions();
  // Older replicas may still contain appearance fields and selectedAccountId.
  // Keep them local even when reading a preference record produced by an
  // earlier version.
  const synced: unknown = await invoke<unknown>("synced_preferences");
  if (!isPlainObject(synced)) return false;
  const local = readExportablePreferences();
  const localInstructions = readStoredMeetingSummaryInstructions();
  // A settings edit can happen while the native read is in flight. Preserve
  // those newer local values instead of applying the snapshot that started
  // before the edit (for example, turning Contact Enrichment back off).
  const changedDuringPull = (Object.keys(beforePull) as (keyof ExportablePreferences)[])
    .filter((key) => JSON.stringify(beforePull[key]) !== JSON.stringify(local[key]));
  const merged: ExportablePreferences = {
    ...local,
    theme: local.theme,
    accent: local.accent,
    fontScale: local.fontScale,
    fontFamily: local.fontFamily,
    emailMinimumFontSize: local.emailMinimumFontSize,
    emailZoom: local.emailZoom,
    emailTextColors: local.emailTextColors,
    selectedAccountId: local.selectedAccountId,
  };
  for (const key of BOOLEAN_PREFERENCE_KEYS) {
    if (typeof synced[key] === "boolean") merged[key] = synced[key];
  }
  if (typeof synced.afterTriage === "string" && (AFTER_TRIAGE_CHOICES as readonly string[]).includes(synced.afterTriage)) {
    merged.afterTriage = synced.afterTriage as AfterTriage;
  }
  if (typeof synced.autoReadDelaySeconds === "number" && Number.isFinite(synced.autoReadDelaySeconds)) {
    merged.autoReadDelaySeconds = synced.autoReadDelaySeconds;
  }
  if (typeof synced.aiProvider === "string" && AI_PROVIDERS.some((provider) => provider.id === synced.aiProvider)) {
    merged.aiProvider = synced.aiProvider as AiProvider;
  }
  if (typeof synced.aiModel === "string") merged.aiModel = synced.aiModel;
  if (typeof synced.aiFastModel === "string") merged.aiFastModel = synced.aiFastModel;
  if (typeof synced.aiEndpoint === "string") merged.aiEndpoint = synced.aiEndpoint;
  if (Array.isArray(synced.aiCustomEndpoints)) {
    merged.aiCustomEndpoints = synced.aiCustomEndpoints.filter((entry): entry is AiCustomEndpoint =>
      isPlainObject(entry)
      && typeof entry.id === "string"
      && typeof entry.name === "string"
      && typeof entry.endpoint === "string",
    );
  }
  if (synced.aiCustomEndpointId === null || typeof synced.aiCustomEndpointId === "string") {
    merged.aiCustomEndpointId = synced.aiCustomEndpointId;
  }
  // Older devices may send an aiFeatures object without newer flags. An
  // omitted flag carries no change, so retain its value on this device.
  if (isPlainObject(synced.aiFeatures)) {
    const nextFeatures: AiFeatureFlags = { ...local.aiFeatures };
    for (const key of Object.keys(DEFAULT_AI_FEATURES) as (keyof AiFeatureFlags)[]) {
      if (typeof synced.aiFeatures[key] === "boolean") {
        nextFeatures[key] = synced.aiFeatures[key];
      }
    }
    merged.aiFeatures = nextFeatures;
  }
  if (isPlainObject(synced.availabilityPreferences)) {
    merged.availabilityPreferences = synced.availabilityPreferences as ExportablePreferences["availabilityPreferences"];
  }
  if (isPlainObject(synced.availabilityProfiles)) {
    merged.availabilityProfiles = synced.availabilityProfiles as ExportablePreferences["availabilityProfiles"];
  }
  if (isPlainObject(synced.calendarColors)) {
    merged.calendarColors = synced.calendarColors as ExportablePreferences["calendarColors"];
  }
  if (isPlainObject(synced.writingProfiles)) {
    merged.writingProfiles = synced.writingProfiles as ExportablePreferences["writingProfiles"];
  }
  for (const key of changedDuringPull) Object.assign(merged, { [key]: local[key] });
  const syncedInstructions = synced.meetingSummaryInstructions;
  const instructions = isDefaultMeetingSummaryInstructions(syncedInstructions)
    ? ""
    : sanitizeMeetingSummaryInstructions(syncedInstructions) || undefined;
  // The exported text reads as empty for both unset and explicitly cleared.
  merged.meetingSummaryInstructions = localInstructions === instructionsBeforePull
    ? instructions ?? localInstructions
    : localInstructions;
  applyExportablePreferences(merged, { explicitMeetingSummaryDefault: true });
  void refreshAiCatalogPricesIfStale().catch(() => {});
  return true;
}
