import { isTauri } from "./runtime";
import { invoke } from "@tauri-apps/api/core";
import { applyExportablePreferences, readExportablePreferences, type ExportablePreferences } from "./userPreferences";
import { refreshAiCatalogPricesIfStale } from "./aiSettings";
import {
  isDefaultMeetingSummaryInstructions,
  readStoredMeetingSummaryInstructions,
  sanitizeMeetingSummaryInstructions,
  USE_DEFAULT_MEETING_SUMMARY_INSTRUCTIONS,
} from "./meetingSummaryInstructions";

type SyncedPreferences = Omit<Partial<ExportablePreferences>, "meetingSummaryInstructions"> & {
  meetingSummaryInstructions?: unknown;
};

const pendingWrites = new Set<Promise<void>>();

/**
 * Records this device's portable preferences for cross-device sync. The
 * backend ignores the call unless replicated sync is active. Appearance and
 * device navigation stay on this device: text size and fonts depend on the
 * display and the fonts installed on it.
 */
export function queuePortablePreferences(): void {
  if (!isTauri()) return;
  void queuePortablePreferencesAndWait();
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
  const synced = await invoke<SyncedPreferences | null>("synced_preferences");
  if (!synced) return false;
  const { meetingSummaryInstructions: syncedInstructions, ...preferences } = synced;
  const local = readExportablePreferences();
  const localInstructions = readStoredMeetingSummaryInstructions();
  // A settings edit can happen while the native read is in flight. Preserve
  // those newer local values instead of applying the snapshot that started
  // before the edit (for example, turning Contact Enrichment back off).
  const changedDuringPull = (Object.keys(beforePull) as (keyof ExportablePreferences)[])
    .filter((key) => JSON.stringify(beforePull[key]) !== JSON.stringify(local[key]));
  const merged: ExportablePreferences = {
    ...local,
    ...preferences,
    theme: local.theme,
    accent: local.accent,
    fontScale: local.fontScale,
    fontFamily: local.fontFamily,
    emailMinimumFontSize: local.emailMinimumFontSize,
    emailZoom: local.emailZoom,
    emailTextColors: local.emailTextColors,
    selectedAccountId: local.selectedAccountId,
  };
  // Older devices may send an aiFeatures object without newer flags. An
  // omitted flag carries no change, so retain its value on this device.
  if (preferences.aiFeatures) {
    merged.aiFeatures = { ...local.aiFeatures, ...preferences.aiFeatures };
  }
  for (const key of changedDuringPull) Object.assign(merged, { [key]: local[key] });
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
