import { useId, useState, type Dispatch, type SetStateAction } from "react";
import { mailClient } from "./data/client";
import type { RecordingCapabilities, RecordingSettings, TranscriptionModelName, TranscriptionModelStatus } from "./domain";
import { errorMessage } from "./errors";
import { InlineConfirm } from "./InlineConfirm";
import { useTranscriptionModels } from "./useTranscriptionModels";

const MODELS: { value: TranscriptionModelName; label: string; note: string }[] = [
  { value: "fast", label: "Whisper Fast", note: "Lighter Whisper for English only" },
  { value: "accurate", label: "Whisper Accurate", note: "Most accurate for accents, noise & auto-detected languages" },
];

const LANGUAGES: { value: string; label: string }[] = [
  { value: "", label: "Auto" },
  { value: "en", label: "English" },
  { value: "es", label: "Spanish" },
  { value: "fr", label: "French" },
  { value: "de", label: "German" },
  { value: "it", label: "Italian" },
  { value: "pt", label: "Portuguese" },
  { value: "nl", label: "Dutch" },
  { value: "pl", label: "Polish" },
  { value: "sv", label: "Swedish" },
  { value: "ja", label: "Japanese" },
  { value: "ko", label: "Korean" },
  { value: "zh", label: "Chinese" },
  { value: "hi", label: "Hindi" },
];

/** Decimal megabytes, the way the model's download size is quoted. */
const modelSize = (bytes: number) => `${Math.round(bytes / 1_000_000)} MB`;
const modelPercent = (model: TranscriptionModelStatus) => (model.bytes > 0 ? Math.min(100, Math.floor((model.receivedBytes / model.bytes) * 100)) : 0);

type ModelStatusTone = "neutral" | "attention" | "ready" | "error";

function whisperModelStatus(model: TranscriptionModelStatus | undefined, selected: boolean): { text: string; tone: ModelStatusTone } {
  if (!model) return { text: "Checking…", tone: "neutral" };
  const percent = modelPercent(model);
  const partial = model.receivedBytes > 0 && model.state !== "ready";
  switch (model.state) {
    case "absent":
      if (partial) return { text: `Partly downloaded, ${percent}%`, tone: selected ? "attention" : "neutral" };
      return { text: selected ? "Needs download" : "Not downloaded", tone: selected ? "attention" : "neutral" };
    case "downloading":
      return { text: `Downloading… ${percent}%`, tone: "neutral" };
    case "verifying":
      return { text: "Checking the download…", tone: "neutral" };
    case "ready":
      return { text: "Downloaded", tone: "ready" };
    case "failed":
      return { text: "Download failed", tone: "error" };
  }
}

/** One selectable transcription engine/model row with inline status and download controls. */
function TranscriptionModelRow({
  radioGroupName,
  value,
  label,
  meta,
  status,
  statusTone,
  selected,
  cloudIsDefault,
  selectDisabled,
  onSelect,
  model,
  onDownload,
  onCancel,
  onDelete,
  busy,
}: {
  radioGroupName: string;
  value: "apple" | TranscriptionModelName;
  label: string;
  meta: string;
  status: string;
  statusTone: ModelStatusTone;
  selected: boolean;
  cloudIsDefault: boolean;
  selectDisabled: boolean;
  onSelect(): void;
  model?: TranscriptionModelStatus;
  onDownload?(): void;
  onCancel?(): void;
  onDelete?(): void;
  busy?: boolean;
}) {
  const nameId = useId();
  const metaId = useId();
  const percent = model ? modelPercent(model) : 0;

  return (
    <div
      className={`transcription-model${selected ? " is-selected" : ""}`}
      role="group"
      aria-label={`${label} model`}
      aria-describedby={metaId}
    >
      <div className="transcription-model-row">
        <label className="transcription-model-choice">
          <input
            type="radio"
            name={radioGroupName}
            value={value}
            checked={selected}
            disabled={selectDisabled}
            aria-labelledby={nameId}
            aria-describedby={metaId}
            onChange={onSelect}
          />
          <span className="transcription-model-text">
            <span className="transcription-model-title">
              <span className="transcription-model-name" id={nameId}>{label}</span>
              {selected ? (
                <span className={`transcription-model-badge${cloudIsDefault ? " is-fallback" : ""}`}>
                  {cloudIsDefault ? "Fallback" : "Active"}
                </span>
              ) : null}
            </span>
            <span className="transcription-model-meta" id={metaId}>
              <span className="settings-hint">{meta}</span>
              <span className="transcription-model-sep" aria-hidden="true">·</span>
              <span className={`settings-hint transcription-model-status is-${statusTone}`} role="status">{status}</span>
            </span>
          </span>
        </label>
        <div className="transcription-model-actions">
          {model?.state === "absent" && onDownload ? (
            <button type="button" className={selected ? "btn btn-primary btn-sm" : "btn btn-sm"} disabled={busy} onClick={onDownload}>Download</button>
          ) : null}
          {model?.state === "failed" && onDownload ? (
            <button type="button" className="btn btn-sm" disabled={busy} onClick={onDownload}>Try Again</button>
          ) : null}
          {model?.state === "downloading" && onCancel ? (
            <button type="button" className="btn btn-sm" disabled={busy} onClick={onCancel}>Cancel</button>
          ) : null}
          {model?.state === "ready" && onDelete ? (
            <button type="button" className="btn btn-sm" disabled={busy} onClick={onDelete}>Delete Model</button>
          ) : null}
        </div>
      </div>
      {model?.state === "downloading" || model?.state === "verifying" ? (
        <progress className="transcription-model-progress" max={100} value={model.state === "downloading" ? percent : undefined} aria-label={`${label} model download`} />
      ) : null}
      {model?.state === "failed" && model.error ? <p className="form-error" role="alert">{model.error}</p> : null}
    </div>
  );
}

/** The On-Device Transcription section of Settings → Meeting Recording → Transcription & Vocabulary. */
export function TranscriptionModelSection({ capabilities, settings, setError, change }: {
  capabilities: RecordingCapabilities;
  settings: RecordingSettings | null;
  setError: Dispatch<SetStateAction<string | null>>;
  change(update: Partial<RecordingSettings>): Promise<void>;
}) {
  const [pendingModel, setPendingModel] = useState<TranscriptionModelName | null>(null);
  const [deletingModel, setDeletingModel] = useState<TranscriptionModelName | null>(null);
  const models = useTranscriptionModels();
  const radioGroupName = useId();
  const ids = {
    model: useId(), language: useId(), languageControl: useId(), during: useId(),
  };

  const modelCommand = async (model: TranscriptionModelName, run: () => Promise<void>) => {
    setPendingModel(model);
    setError(null);
    try { await run(); } catch (reason) { setError(errorMessage(reason)); } finally { setPendingModel(null); }
  };

  const speechAnalyzerAvailable = capabilities.speechAnalyzer;
  const selectedEngineValue: "apple" | TranscriptionModelName = speechAnalyzerAvailable && settings?.transcriptionEngine !== "whisper"
    ? "apple"
    : (settings?.transcriptionModel ?? "fast");
  const cloudEnabled = Boolean(settings?.cloudTranscriptionEnabled);
  const cloudIsDefault = Boolean(cloudEnabled && settings?.cloudTranscriptionDefault);
  const isWhisperFastSelected = selectedEngineValue === "fast";
  const languageLocked = isWhisperFastSelected && !cloudEnabled;
  const displayedLanguage = languageLocked ? "en" : (settings?.transcriptionLanguage ?? "");

  const switchPromptTarget = speechAnalyzerAvailable
    ? "Whisper Accurate or Apple On-Device"
    : "Whisper Accurate";

  return (
    <>
      <h3>On-Device Transcription</h3>
      {cloudIsDefault ? (
        <p className="settings-inline-note" role="note">
          Cloud Transcription is set as default. These on-device settings apply when transcribing locally or if Cloud Transcription is unavailable.
        </p>
      ) : null}
      <div className="settings-item">
        <div
          className="transcription-models"
          role="radiogroup"
          aria-label="Transcription Model"
          aria-describedby={ids.model}
        >
          {speechAnalyzerAvailable ? (
            <TranscriptionModelRow
              radioGroupName={radioGroupName}
              value="apple"
              label="Apple On-Device"
              meta="Fastest & lowest battery · Good for clear speech · Built into macOS"
              status="Ready"
              statusTone="ready"
              selected={selectedEngineValue === "apple"}
              cloudIsDefault={cloudIsDefault}
              selectDisabled={!settings}
              onSelect={() => void change({ transcriptionEngine: "speechAnalyzer" })}
            />
          ) : null}
          {MODELS.map((option) => {
            const selected = selectedEngineValue === option.value;
            const modelStatus = models?.find((item) => item.model === option.value);
            const { text, tone } = whisperModelStatus(modelStatus, selected);
            return (
              <TranscriptionModelRow
                key={option.value}
                radioGroupName={radioGroupName}
                value={option.value}
                label={option.label}
                meta={`${modelStatus ? modelSize(modelStatus.bytes) : "…"} · ${option.note}`}
                status={text}
                statusTone={tone}
                selected={selected}
                cloudIsDefault={cloudIsDefault}
                selectDisabled={!settings}
                onSelect={() => {
                  if (speechAnalyzerAvailable) void change({ transcriptionEngine: "whisper", transcriptionModel: option.value });
                  else void change({ transcriptionModel: option.value });
                }}
                model={modelStatus}
                busy={pendingModel === option.value}
                onDownload={() => void modelCommand(option.value, () => mailClient.downloadTranscriptionModel(option.value))}
                onCancel={() => void modelCommand(option.value, () => mailClient.cancelTranscriptionModelDownload(option.value))}
                onDelete={() => setDeletingModel(option.value)}
              />
            );
          })}
        </div>
        <p className="settings-hint" id={ids.model}>
          {speechAnalyzerAvailable
            ? "Recordings are transcribed on this Mac, never uploaded. Apple On-Device needs no download; Whisper Fast and Accurate are optional downloadable models."
            : "Recordings are transcribed on this Mac, never uploaded, once the chosen model is downloaded. Whisper Fast suits English meetings; Whisper Accurate is larger and slower but handles many languages."}
        </p>
      </div>
      {deletingModel ? (
        <InlineConfirm
          ariaLabel="Confirm Delete Model"
          title={`Delete the ${MODELS.find((option) => option.value === deletingModel)?.label} model?`}
          cancelLabel="Cancel"
          onCancel={() => setDeletingModel(null)}
          disabled={pendingModel === deletingModel}
          focusCancel
          actions={[{ label: "Delete Model", className: "btn-danger", onClick: () => void modelCommand(deletingModel, async () => { await mailClient.deleteTranscriptionModel(deletingModel); setDeletingModel(null); }) }]}
        >
          The model file is removed from this Mac. Recordings wait to be transcribed until a model is downloaded again.
        </InlineConfirm>
      ) : null}

      <div className="settings-item">
        <div className="settings-item-control">
          <label htmlFor={ids.languageControl}>Transcription Language</label>
          <select
            id={ids.languageControl}
            value={displayedLanguage}
            disabled={!settings || languageLocked}
            aria-describedby={ids.language}
            onChange={(event) => void change({ transcriptionLanguage: event.target.value || null })}
          >
            {LANGUAGES.map((option) => <option key={option.value || "auto"} value={option.value}>{option.label}</option>)}
          </select>
        </div>
        <p className="settings-hint" id={ids.language}>
          {selectedEngineValue === "apple"
            ? "Auto uses your Mac's system language for Apple On-Device. Choose a specific language if the meeting is in another language."
            : "Auto detects the spoken language once near the start of each recording."}
        </p>
        {languageLocked ? (
          <p className="settings-inline-note" role="note">
            {settings?.transcriptionLanguage && settings.transcriptionLanguage !== "en"
              ? `Whisper Fast supports English only. Your saved language will apply again if you switch to ${switchPromptTarget}.`
              : `Whisper Fast supports English only. Switch to ${switchPromptTarget} to choose another language.`}
          </p>
        ) : isWhisperFastSelected && cloudEnabled && (settings?.transcriptionLanguage ?? "") !== "en" ? (
          <p className="settings-inline-note" role="note">
            Whisper Fast supports English only; your selected language applies to Cloud Transcription.
          </p>
        ) : null}
      </div>

      <div className="settings-item">
        <label className="settings-switch">
          <span>Transcribe During Meetings</span>
          <input type="checkbox" checked={settings?.transcribeDuringMeetings ?? true} disabled={!settings} aria-describedby={ids.during}
            onChange={(event) => void change({ transcribeDuringMeetings: event.target.checked })} />
        </label>
        <p className="settings-hint" id={ids.during}>
          Transcribes in the background while a meeting is recorded, so the transcript is ready soon after you stop. Turn off to keep your Mac's memory and processor free during meetings.
        </p>
      </div>
    </>
  );
}
