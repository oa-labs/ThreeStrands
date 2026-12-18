import { useCallback, useEffect, useId, useRef, useState } from "react";
import {
  MAX_MEETING_SUMMARY_INSTRUCTIONS_CHARS,
  MEETING_SUMMARY_PRESETS,
  normalizeMeetingSummaryInstructions,
  saveMeetingSummaryInstructions,
  useMeetingSummaryInstructions,
} from "./meetingSummaryInstructions";
import { useRecordingSettingsState } from "./useRecordingSettingsState";

/** Settings → Meeting Recording → Summaries. */
export function MeetingSummarySettings({ aiConfigured = true, onOpenAiSettings, onChange }: {
  aiConfigured?: boolean;
  onOpenAiSettings?(): void;
  onChange?(): void;
}) {
  const { settings, error, change } = useRecordingSettingsState();
  const storedInstructions = useMeetingSummaryInstructions();
  const [draft, setDraft] = useState(storedInstructions);
  const pendingRef = useRef<string | null>(null);
  const onChangeRef = useRef(onChange);
  onChangeRef.current = onChange;
  const ids = { summarize: useId(), instructions: useId() };

  const commit = useCallback(() => {
    const edit = pendingRef.current;
    if (edit === null) return;
    pendingRef.current = null;
    saveMeetingSummaryInstructions(edit, { explicitDefault: true });
    onChangeRef.current?.();
  }, []);

  useEffect(() => commit, [commit]);

  useEffect(() => {
    if (pendingRef.current === null) setDraft(storedInstructions);
  }, [storedInstructions]);

  const applyPreset = (instructions: string) => {
    pendingRef.current = null;
    setDraft(instructions);
    saveMeetingSummaryInstructions(instructions, { explicitDefault: true });
    onChangeRef.current?.();
  };

  return (
    <section className="settings-section wide-label-settings writing-profile-settings" aria-label="Summaries">
      <h3>Meeting Recaps</h3>
      {aiConfigured ? null : (
        <p className="settings-hint" role="note">
          Configure an AI provider to summarize recorded meetings.
          {onOpenAiSettings ? <> <button type="button" className="btn-link" onClick={onOpenAiSettings}>AI Providers</button></> : null}
        </p>
      )}
      <label className="settings-switch">
        <span>Summarize with AI</span>
        <input type="checkbox" checked={settings?.summarizeWithAi ?? false} disabled={!settings} aria-describedby={ids.summarize}
          onChange={(event) => void change({ summarizeWithAi: event.target.checked })} />
      </label>
      <p className="settings-hint" id={ids.summarize}>
        Uses your configured AI provider to draft structured meeting notes, decisions, actions, and open questions when a transcription finishes. When off, recordings stop at the transcript.
      </p>

      <h3>Summary Instructions</h3>
      <p className="settings-hint" id={ids.instructions}>
        Customize what AI meeting summaries emphasize and how they are organized. Leave blank for the built-in overview with bold topic headings and bullet takeaways. Instructions sync across your devices, and every fact stays grounded in the transcript.
      </p>
      <div className="recording-summary-presets" role="group" aria-label="Summary instruction presets">
        {MEETING_SUMMARY_PRESETS.map((preset) => (
          <button
            key={preset.id}
            type="button"
            className="btn btn-sm"
            onClick={() => applyPreset(preset.instructions)}
          >{preset.label}</button>
        ))}
      </div>
      <label className="settings-field">
        <span>Custom Summary Instructions</span>
        <textarea
          rows={8}
          value={draft}
          maxLength={MAX_MEETING_SUMMARY_INSTRUCTIONS_CHARS}
          aria-describedby={ids.instructions}
          placeholder="e.g. Lead with key decisions and risks, then group discussion points by topic with concise bullet takeaways."
          onChange={(event) => {
            const value = normalizeMeetingSummaryInstructions(event.target.value);
            setDraft(value);
            pendingRef.current = value;
          }}
          onBlur={commit}
        />
      </label>
      <small className="settings-hint writing-profile-count">{`${[...draft].length.toLocaleString()} / ${MAX_MEETING_SUMMARY_INSTRUCTIONS_CHARS.toLocaleString()}`}</small>
      {error ? <p className="form-error" role="alert">{error}</p> : null}
    </section>
  );
}
