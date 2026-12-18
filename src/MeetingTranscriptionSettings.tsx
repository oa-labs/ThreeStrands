import type { RecordingCapabilities } from "./domain";
import { CloudTranscriptionSection } from "./CloudTranscriptionSection";
import { CustomVocabularySection } from "./CustomVocabularySection";
import { TranscriptionModelSection } from "./TranscriptionModelSection";
import { useRecordingSettingsState } from "./useRecordingSettingsState";

/** Settings → Meeting Recording → Transcription & Vocabulary. */
export function MeetingTranscriptionSettings({ capabilities, onOpenAiSettings }: {
  capabilities: RecordingCapabilities;
  onOpenAiSettings?(): void;
}) {
  const { settings, error, setError, change } = useRecordingSettingsState();

  return (
    <section className="settings-section transcription-settings" aria-label="Transcription & Vocabulary">
      <TranscriptionModelSection capabilities={capabilities} settings={settings} setError={setError} change={change} />
      <CustomVocabularySection speechAnalyzerAvailable={capabilities.speechAnalyzer} settings={settings} setError={setError} change={change} />
      <CloudTranscriptionSection settings={settings} setError={setError} change={change} onOpenAiSettings={onOpenAiSettings} />
      {error ? <p className="form-error" role="alert">{error}</p> : null}
    </section>
  );
}
