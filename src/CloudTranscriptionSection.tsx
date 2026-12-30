import { useCallback, useEffect, useId, useRef, useState, type Dispatch, type SetStateAction } from "react";
import {
  aiProviderKeySlot,
  listConfiguredAiProviders,
  readAiCustomEndpointId,
  readAiCustomEndpointsWithLegacy,
  readAiEndpoint,
  readAiProvider,
  type AiProvider,
} from "./aiSettings";
import type { RecordingSettings } from "./domain";
import { InlineConfirm } from "./InlineConfirm";
import {
  defaultCloudTranscriptionModel,
  isCloudTranscriptionProvider,
} from "./recordingPolicy";

/** The Cloud Transcription section of Settings → Meeting Recording → Transcription & Vocabulary. */
export function CloudTranscriptionSection({ settings, setError, change, onOpenAiSettings }: {
  settings: RecordingSettings | null;
  setError: Dispatch<SetStateAction<string | null>>;
  change(update: Partial<RecordingSettings>): Promise<void>;
  onOpenAiSettings?(): void;
}) {
  const [savingCloud, setSavingCloud] = useState(false);
  const [confirmingCloud, setConfirmingCloud] = useState(false);
  const [cloudModelDraft, setCloudModelDraft] = useState("");
  const [configuredAiProviders, setConfiguredAiProviders] = useState<Set<string> | null>(null);
  const customEndpoints = readAiCustomEndpointsWithLegacy();
  const cloudModelPendingRef = useRef<string | null>(null);
  const changeRef = useRef(change);
  changeRef.current = change;
  const ids = {
    cloud: useId(), cloudProvider: useId(), cloudProviderControl: useId(), cloudModel: useId(), cloudModelControl: useId(), cloudDiarize: useId(), cloudDefault: useId(),
  };

  useEffect(() => {
    let active = true;
    const idsList = readAiCustomEndpointsWithLegacy().map((entry) => entry.id);
    void listConfiguredAiProviders(idsList)
      .then((found) => {
        if (active) setConfiguredAiProviders(found);
      })
      .catch(() => {
        // Keep configuredAiProviders null: unknown, not missing, so the
        // provider is not reported as having no saved key.
      });
    return () => { active = false; };
  }, []);

  const storedCloudModel = settings?.cloudTranscriptionModel ?? "";
  useEffect(() => {
    if (cloudModelPendingRef.current === null) setCloudModelDraft(storedCloudModel);
  }, [storedCloudModel]);

  const commitCloudModel = useCallback(() => {
    const edit = cloudModelPendingRef.current;
    if (edit === null) return;
    cloudModelPendingRef.current = null;
    void changeRef.current({ cloudTranscriptionModel: edit });
  }, []);

  useEffect(() => commitCloudModel, [commitCloudModel]);

  const runCloudSave = async (run: () => Promise<void>) => {
    setSavingCloud(true);
    try {
      await run();
    } finally {
      setSavingCloud(false);
    }
  };

  const toggleCloudTranscription = async (on: boolean) => {
    if (!settings) return;
    setError(null);
    if (!on) {
      setConfirmingCloud(false);
      cloudModelPendingRef.current = null;
      await runCloudSave(() => change({ cloudTranscriptionEnabled: false, cloudTranscriptionDefault: false }));
      return;
    }
    setConfirmingCloud(true);
  };

  const confirmEnableCloud = async () => {
    if (!settings) return;
    const activeProvider = readAiProvider();
    const provider = settings.cloudTranscriptionProvider ?? (isCloudTranscriptionProvider(activeProvider) ? activeProvider : null);
    const model = settings.cloudTranscriptionModel.trim() || defaultCloudTranscriptionModel(provider ?? "openrouter") || "microsoft/mai-transcribe-2";
    const customId = settings.cloudTranscriptionCustomEndpointId
      ?? (provider === "custom" ? readAiCustomEndpointId() : null);
    const endpoint = settings.cloudTranscriptionEndpoint ?? (provider === "custom" ? readAiEndpoint().trim() || null : null);
    setConfirmingCloud(false);
    cloudModelPendingRef.current = null;
    await runCloudSave(() => change({
      cloudTranscriptionEnabled: true,
      cloudTranscriptionDisclosureAcknowledged: true,
      cloudTranscriptionProvider: provider,
      cloudTranscriptionModel: model,
      cloudTranscriptionEndpoint: endpoint,
      ...(customId ? { cloudTranscriptionCustomEndpointId: customId } : {}),
    }));
  };

  const cloudEnabled = Boolean(settings?.cloudTranscriptionEnabled);
  const effectiveCloudProvider: AiProvider | null =
    (settings?.cloudTranscriptionProvider && isCloudTranscriptionProvider(settings.cloudTranscriptionProvider))
      ? settings.cloudTranscriptionProvider
      : (isCloudTranscriptionProvider(readAiProvider()) ? readAiProvider() : null);
  const effectiveCloudCustomId = effectiveCloudProvider === "custom"
    ? (settings?.cloudTranscriptionCustomEndpointId ?? readAiCustomEndpointId() ?? customEndpoints[0]?.id ?? null)
    : null;
  const cloudProviderSelectValue = effectiveCloudProvider === "custom" && effectiveCloudCustomId
    ? `custom:${effectiveCloudCustomId}`
    : (effectiveCloudProvider ?? "");
  const providerConfigured = Boolean(effectiveCloudProvider);
  const cloudProviderHasKey = effectiveCloudProvider && configuredAiProviders
    ? configuredAiProviders.has(aiProviderKeySlot(effectiveCloudProvider, effectiveCloudCustomId))
      || (effectiveCloudProvider === "custom" && effectiveCloudCustomId === "default" && configuredAiProviders.has("custom"))
    : true;

  return (
    <>
      <h3>Cloud Transcription</h3>
      <div className="settings-item">
        <label className="settings-switch">
          <span>Enable Cloud Transcription</span>
          <input type="checkbox" checked={cloudEnabled} disabled={!settings || savingCloud} aria-describedby={ids.cloud}
            onChange={(event) => void toggleCloudTranscription(event.target.checked)} />
        </label>
        <p className="settings-hint" id={ids.cloud}>
          Lets you transcribe or re-transcribe recordings using OpenRouter (Microsoft MAI-Transcribe-2) or an OpenAI-compatible audio provider, sending separate audio tracks and your reviewed Custom Vocabulary within your daily AI budget.
        </p>
      </div>
      {confirmingCloud ? (
        <InlineConfirm
          ariaLabel="Confirm Cloud Transcription"
          title="Enable cloud transcription?"
          cancelLabel="Cancel"
          onCancel={() => setConfirmingCloud(false)}
          disabled={savingCloud}
          focusCancel
          actions={[{ label: "Enable Cloud Transcription", className: "btn-primary", onClick: () => void confirmEnableCloud() }]}
        >
          When you use Cloud Transcription, separate microphone and system audio tracks and your reviewed Custom Vocabulary are sent to your configured AI provider and counted toward your daily AI budget.
        </InlineConfirm>
      ) : null}
      {settings?.cloudTranscriptionEnabled ? (
        <>
          {!providerConfigured ? (
            <p className="settings-inline-note" role="note">
              Configure OpenRouter, OpenAI, Fireworks, or Custom Endpoint in AI settings to use Cloud Transcription.
              {onOpenAiSettings ? <> <button type="button" className="btn-link" onClick={onOpenAiSettings}>AI Providers</button></> : null}
            </p>
          ) : !cloudProviderHasKey ? (
            <p className="settings-inline-note" role="status">
              Save an API key for the selected Cloud Transcription provider in AI → Providers.
              {onOpenAiSettings ? <> <button type="button" className="btn-link" onClick={onOpenAiSettings}>AI Providers</button></> : null}
            </p>
          ) : null}
          <div className="settings-item">
            <div className="settings-item-control">
              <label htmlFor={ids.cloudProviderControl}>Cloud Transcription Provider</label>
              <select
                id={ids.cloudProviderControl}
                value={cloudProviderSelectValue}
                disabled={savingCloud}
                aria-describedby={ids.cloudProvider}
                onChange={(event) => {
                  const raw = event.target.value;
                  if (!raw) return;
                  const nextProvider: AiProvider = raw.startsWith("custom:") ? "custom" : (raw as AiProvider);
                  const nextCustomId = raw.startsWith("custom:") ? raw.slice("custom:".length) : null;
                  const matchedCustom = nextCustomId ? customEndpoints.find((entry) => entry.id === nextCustomId) : null;
                  const nextEndpoint = nextProvider === "custom" ? ((matchedCustom?.endpoint ?? readAiEndpoint().trim()) || null) : null;
                  const previousDefault = effectiveCloudProvider ? defaultCloudTranscriptionModel(effectiveCloudProvider) : "";
                  const currentModel = cloudModelDraft.trim();
                  const nextDefaultModel = defaultCloudTranscriptionModel(nextProvider);
                  const shouldUpdateModel = (!currentModel || currentModel === previousDefault) && Boolean(nextDefaultModel);
                  const nextModel = shouldUpdateModel ? nextDefaultModel : settings.cloudTranscriptionModel;
                  if (shouldUpdateModel) {
                    setCloudModelDraft(nextModel);
                    cloudModelPendingRef.current = null;
                  }
                  void runCloudSave(() => change({
                    cloudTranscriptionProvider: nextProvider,
                    cloudTranscriptionCustomEndpointId: nextCustomId,
                    cloudTranscriptionEndpoint: nextEndpoint,
                    cloudTranscriptionModel: nextModel,
                  }));
                }}
              >
                {!cloudProviderSelectValue ? <option value="">Choose a provider…</option> : null}
                <option value="openrouter">OpenRouter</option>
                <option value="openai">OpenAI</option>
                <option value="fireworks">Fireworks</option>
                {customEndpoints.map((entry) => (
                  <option key={entry.id} value={`custom:${entry.id}`}>{entry.name}</option>
                ))}
              </select>
            </div>
            <p className="settings-hint" id={ids.cloudProvider}>
              Independent of your default chat provider—for example, keep Straitly for email while using OpenRouter for MAI-Transcribe-2.
            </p>
          </div>
          <div className="settings-item">
            <div className="settings-item-control">
              <label htmlFor={ids.cloudModelControl}>Cloud Transcription Model</label>
              <input
                id={ids.cloudModelControl}
                className="transcription-cloud-model-input"
                type="text"
                value={cloudModelDraft}
                placeholder="microsoft/mai-transcribe-2"
                aria-describedby={ids.cloudModel}
                onChange={(event) => {
                  const value = event.target.value;
                  setCloudModelDraft(value);
                  cloudModelPendingRef.current = value;
                }}
                onBlur={commitCloudModel}
                onKeyDown={(event) => {
                  if (event.key === "Enter") {
                    event.preventDefault();
                    commitCloudModel();
                  }
                }}
              />
            </div>
            <p className="settings-hint" id={ids.cloudModel}>
              Recommended on OpenRouter: microsoft/mai-transcribe-2 (low cost, custom vocabulary biasing, and remote speaker diarization).
            </p>
          </div>
          <div className="settings-item">
            <label className="settings-switch">
              <span>Diarize Remote Speakers</span>
              <input type="checkbox" checked={settings.cloudTranscriptionDiarize} disabled={savingCloud} aria-describedby={ids.cloudDiarize}
                onChange={(event) => void runCloudSave(() => change({ cloudTranscriptionDiarize: event.target.checked }))} />
            </label>
            <p className="settings-hint" id={ids.cloudDiarize}>
              Separates remote voices on the computer-audio track (Others (Speaker 1), Others (Speaker 2)) while keeping your microphone track as You.
            </p>
          </div>
          <div className="settings-item">
            <label className="settings-switch">
              <span>Use Cloud by Default</span>
              <input type="checkbox" checked={settings.cloudTranscriptionDefault} disabled={savingCloud} aria-describedby={ids.cloudDefault}
                onChange={(event) => {
                  const activeProvider = readAiProvider();
                  const provider = settings.cloudTranscriptionProvider ?? (isCloudTranscriptionProvider(activeProvider) ? activeProvider : null);
                  const endpoint = settings.cloudTranscriptionEndpoint ?? (activeProvider === "custom" ? readAiEndpoint().trim() || null : null);
                  void runCloudSave(() => change({ cloudTranscriptionDefault: event.target.checked, cloudTranscriptionProvider: provider, cloudTranscriptionEndpoint: endpoint }));
                }} />
            </label>
            <p className="settings-hint" id={ids.cloudDefault}>
              Automatically uploads finished recordings after you stop recording. Leave off to keep transcription on this Mac and only re-transcribe selected calls from Show Transcript.
            </p>
          </div>
        </>
      ) : null}
    </>
  );
}
