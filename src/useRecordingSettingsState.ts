import { useCallback, useEffect, useState } from "react";
import { mailClient } from "./data/client";
import type { RecordingSettings } from "./domain";
import { errorMessage } from "./errors";
import { announceRecordingSettingsChanged } from "./recordingEvents";

/** Shared recording-settings state for the Meeting Recording settings tabs. Everything saves as it changes. */
export function useRecordingSettingsState() {
  const [settings, setSettings] = useState<RecordingSettings | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let active = true;
    void mailClient.recordingSettings().then(
      (saved) => { if (active) setSettings(saved); },
      (reason: unknown) => { if (active) setError(errorMessage(reason)); },
    );
    return () => { active = false; };
  }, []);

  const save = useCallback(async (next: RecordingSettings) => {
    await mailClient.setRecordingSettings(next);
    setSettings(next);
    announceRecordingSettingsChanged();
  }, []);

  const change = useCallback(async (update: Partial<RecordingSettings>) => {
    if (!settings) return;
    setError(null);
    try { await save({ ...settings, ...update }); } catch (reason) { setError(errorMessage(reason)); }
  }, [settings, save]);

  return { settings, error, setError, save, change };
}
