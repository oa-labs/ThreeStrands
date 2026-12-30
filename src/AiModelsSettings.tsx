import { testAiConnection } from "./aiRequests";
import { CircleCheck, RefreshCw } from "lucide-react";
import { useCallback, useEffect, useId, useRef, useState } from "react";
import { AiRequestControls } from "./AiRequestControls";
import { AiUsageSummary } from "./AiUsageSummary";
import {
  AI_MODEL_PLACEHOLDERS,
  AI_MODEL_SUGGESTIONS,
  CONFIGURABLE_AI_PROVIDERS,
  aiAreaEnabled,
  aiAutomaticBriefs,
  aiProviderLabel,
  canListAiModels,
  isAiApiKeyConfigured,
  isLikelyChatModel,
  listAiModels,
  migrateLegacyAiApiKey,
  readAiCustomEndpointId,
  readAiCustomEndpointsWithLegacy,
  readAiFastModel,
  readAiFeatures,
  readAiModel,
  readAiModelsForProvider,
  readAiProvider,
  resolveActiveCustomEndpointUrl,
  resolveAiModel,
  saveAiCatalogPrices,
  saveAiCustomEndpointId,
  saveAiEndpoint,
  saveAiFastModel,
  saveAiFeatures,
  saveAiModel,
  saveAiModelsForProvider,
  saveAiProvider,
  withAiArea,
  withAiAutomaticBriefs,
  type AiArea,
  type AiAutomaticBriefs,
  type AiFeatureFlags,
  type AiModelInfo,
  type AiProvider,
} from "./aiSettings";
import { errorMessage } from "./errors";
import { ICON_SIZE } from "./iconSizes";
import { ModelCombobox } from "./ModelCombobox";
import { MIN_PROACTIVE_DWELL_SECONDS } from "./proactiveBrief";
import { formatShortcut } from "./shortcutLabels";

const AUTOMATIC_BRIEF_OPTIONS: { value: AiAutomaticBriefs; label: string }[] = [
  { value: "never", label: "Never" },
  { value: "knownSenders", label: "People I’ve Emailed" },
  { value: "all", label: "All Conversations" },
];

function encodeSelection(provider: AiProvider, customEndpointId: string | null): string {
  if (provider === "custom" && customEndpointId) return `custom:${customEndpointId}`;
  return provider;
}

function decodeSelection(value: string): { provider: AiProvider; customEndpointId: string | null } {
  if (value.startsWith("custom:")) {
    return { provider: "custom", customEndpointId: value.slice("custom:".length) || null };
  }
  return { provider: value as AiProvider, customEndpointId: null };
}

/**
 * Settings → AI → Settings & Models.
 * Selects the default LLM provider and models (reasoning + fast), AI feature
 * switches, automatic briefs, and daily budget + model pricing.
 */
export function AiModelsSettings({
  onChange,
  onOpenProvidersSettings,
}: {
  onChange?: () => void;
  onOpenProvidersSettings?: () => void;
}) {
  const [provider, setProvider] = useState(readAiProvider);
  const [customEndpointId, setCustomEndpointId] = useState<string | null>(readAiCustomEndpointId);
  const [customEndpoints] = useState(readAiCustomEndpointsWithLegacy);
  const [model, setModel] = useState(() => resolveAiModel(readAiProvider(), readAiModel()));
  const [fastModel, setFastModel] = useState(readAiFastModel);
  const [features, setFeatures] = useState<AiFeatureFlags>(readAiFeatures);
  const featuresRef = useRef(features);
  const [keyConfigured, setKeyConfigured] = useState<boolean | null>(null);
  const [keyError, setKeyError] = useState<string | null>(null);
  const [keyCheckAttempt, setKeyCheckAttempt] = useState(0);
  const [testingConnection, setTestingConnection] = useState(false);
  const [connectionTested, setConnectionTested] = useState(false);
  const [connectionError, setConnectionError] = useState<string | null>(null);
  const [models, setModels] = useState<AiModelInfo[]>([]);
  const [modelsLoading, setModelsLoading] = useState(false);
  const [modelsError, setModelsError] = useState<string | null>(null);
  const modelRequest = useRef(0);

  const clearModels = useCallback(() => {
    modelRequest.current += 1;
    setModels([]);
    setModelsError(null);
    setModelsLoading(false);
  }, []);

  const loadModels = useCallback((forProvider: AiProvider, hasKey: boolean | null, forCustomId: string | null, manual = false) => {
    const hasEndpoint = forProvider === "custom" ? Boolean(resolveActiveCustomEndpointUrl()) : false;
    if (!canListAiModels(forProvider, hasKey, hasEndpoint)) {
      clearModels();
      return;
    }
    const request = ++modelRequest.current;
    setModelsLoading(true);
    setModelsError(null);
    void listAiModels(forProvider, forCustomId)
      .then((list) => {
        if (request !== modelRequest.current) return;
        saveAiCatalogPrices(forProvider, list, forCustomId);
        setModels(list);
      })
      .catch((reason: unknown) => {
        if (request !== modelRequest.current) return;
        setModels([]);
        // A custom endpoint's catalog is best-effort: an automatic load
        // failing stays quiet; only a manual refresh reports the error.
        if (manual || forProvider !== "custom") setModelsError(errorMessage(reason));
      })
      .finally(() => {
        if (request === modelRequest.current) setModelsLoading(false);
      });
  }, [clearModels]);

  useEffect(() => {
    let active = true;
    clearModels();
    if (provider === "none") {
      setKeyConfigured(false);
      setKeyError(null);
      return;
    }
    setKeyConfigured(null);
    setKeyError(null);
    void migrateLegacyAiApiKey(provider, customEndpointId)
      .then(() => isAiApiKeyConfigured(provider, customEndpointId))
      .then((configured) => {
        if (!active) return;
        setKeyConfigured(configured);
        loadModels(provider, configured, customEndpointId);
      })
      .catch((reason: unknown) => {
        if (!active) return;
        // A failed keychain check is unknown, not "no key saved": keep
        // keyConfigured null so no missing-key note renders.
        setKeyConfigured(null);
        setKeyError(errorMessage(reason));
        clearModels();
      });
    return () => { active = false; };
  }, [provider, customEndpointId, loadModels, clearModels, keyCheckAttempt]);

  const chatModels = models.filter((entry) => isLikelyChatModel(entry.id));
  const pickerModels: AiModelInfo[] =
    chatModels.length > 0
      ? chatModels
      : AI_MODEL_SUGGESTIONS[provider].map((id) => ({ id, label: null }));

  const updateFeatures = (change: (current: AiFeatureFlags) => AiFeatureFlags) => {
    const next = change(featuresRef.current);
    featuresRef.current = next;
    saveAiFeatures(next);
    setFeatures(next);
    onChange?.();
  };
  const updateArea = (area: AiArea, on: boolean) => updateFeatures((current) => withAiArea(current, area, on));
  const reading = aiAreaEnabled(features, "reading");
  const automatic = aiAutomaticBriefs(features);
  const automaticHintId = useId();
  const activeEndpointUrl = provider === "custom" ? resolveActiveCustomEndpointUrl() : "";
  const testDisabled = testingConnection || !keyConfigured || !resolveAiModel(provider, model)
    || (provider === "custom" && !activeEndpointUrl);
  const hasCatalog = provider !== "none" && (provider !== "custom" || Boolean(activeEndpointUrl));
  const selectedValue = encodeSelection(
    provider,
    provider === "custom" ? (customEndpointId ?? customEndpoints[0]?.id ?? null) : null,
  );
  const providerDisplayName = aiProviderLabel(provider, customEndpointId, customEndpoints);

  return (
    <section className="settings-section ai-settings" aria-label="AI settings and models">
      <h3>Default Provider &amp; Models</h3>
      <p className="settings-hint">
        Off until you choose a provider. After that, ThreeStrands sends a conversation to your provider, with your own API key, only when you click a button marked with sparkles, unless you turn on automatic briefs.
      </p>
      <label className="settings-field settings-field-row">
        <span>Provider</span>
        <select
          value={selectedValue}
          onChange={(event) => {
            const { provider: nextProvider, customEndpointId: nextCustomId } = decodeSelection(event.target.value);
            const changed = nextProvider !== provider || nextCustomId !== customEndpointId;
            setProvider(nextProvider);
            setCustomEndpointId(nextCustomId);
            setConnectionTested(false);
            setConnectionError(null);
            saveAiProvider(nextProvider);
            saveAiCustomEndpointId(nextProvider === "custom" ? nextCustomId : null);
            if (nextProvider === "custom") {
              const matched = customEndpoints.find((entry) => entry.id === nextCustomId);
              saveAiEndpoint(matched?.endpoint ?? "");
            }
            if (changed) {
              clearModels();
              // Remember the outgoing provider's models, then restore the
              // incoming provider's remembered pair (or its explicit
              // default on a built-in provider).
              saveAiModelsForProvider(provider, model, fastModel, customEndpointId);
              const remembered = readAiModelsForProvider(nextProvider, nextCustomId);
              const restoredModel = remembered.model
                ? remembered.model
                : nextProvider === "custom" || nextProvider === "none" ? "" : AI_MODEL_PLACEHOLDERS[nextProvider];
              const restoredFastModel = remembered.fastModel;
              setModel(restoredModel);
              saveAiModel(restoredModel);
              setFastModel(restoredFastModel);
              saveAiFastModel(restoredFastModel);
              saveAiModelsForProvider(nextProvider, restoredModel, restoredFastModel, nextCustomId);
            }
            onChange?.();
          }}
        >
          <option value="none">None</option>
          {CONFIGURABLE_AI_PROVIDERS.map((option) => (
            <option key={option.id} value={option.id}>{option.label}</option>
          ))}
          {customEndpoints.map((entry) => (
            <option key={entry.id} value={`custom:${entry.id}`}>{entry.name}</option>
          ))}
        </select>
      </label>

      {provider !== "none" ? (
        <>
          {keyError !== null ? (
            <p className="form-error" role="alert">
              Couldn’t check whether an API key is saved for {providerDisplayName}. {keyError}{" "}
              <button type="button" className="btn-link" onClick={() => setKeyCheckAttempt((attempt) => attempt + 1)}>
                Retry
              </button>
            </p>
          ) : null}
          {keyConfigured === false ? (
            <p className="settings-inline-note" role="note">
              No API key saved for {providerDisplayName}.
              {onOpenProvidersSettings ? (
                <> <button type="button" className="btn-link" onClick={onOpenProvidersSettings}>Manage Providers</button></>
              ) : null}
            </p>
          ) : null}

          <label className="settings-field settings-field-row">
            <span>Reasoning Model</span>
            <ModelCombobox
              value={model}
              models={pickerModels}
              ariaLabel="Reasoning model"
              placeholder={AI_MODEL_PLACEHOLDERS[provider]}
              onCommit={(next) => {
                setModel(next);
                setConnectionTested(false);
                saveAiModel(next);
                saveAiModelsForProvider(provider, next, fastModel, customEndpointId);
                onChange?.();
              }}
            />
          </label>
          <div className="settings-field-detail ai-model-list-status">
            {hasCatalog ? (
              <button
                type="button"
                className="btn-link"
                disabled={modelsLoading || !canListAiModels(provider, keyConfigured, Boolean(activeEndpointUrl))}
                onClick={() => loadModels(provider, keyConfigured, customEndpointId, true)}
              >
                <RefreshCw size={ICON_SIZE.xs} aria-hidden="true" />
                {modelsLoading ? "Loading models…" : "Refresh Model List"}
              </button>
            ) : null}
            {hasCatalog && !canListAiModels(provider, keyConfigured, Boolean(activeEndpointUrl)) && keyConfigured === false ? (
              <span className="settings-hint">Save an API key in Providers to load available models.</span>
            ) : null}
            {modelsError ? (
              <span className="settings-hint">
                Couldn’t load the model list ({modelsError}). You can still type a model name.
              </span>
            ) : null}
            {provider !== "custom" && model.trim() === "" ? (
              <p className="settings-hint">
                The reasoning model falls back to {AI_MODEL_PLACEHOLDERS[provider]} when this field is blank.
              </p>
            ) : null}
            <p className="settings-hint">
              Used for suggestions, briefs, and conversation chat, where working through dates and multi-step questions pays off.
            </p>
          </div>

          <label className="settings-field settings-field-row">
            <span>Fast Model</span>
            <ModelCombobox
              value={fastModel}
              models={pickerModels}
              ariaLabel="Fast model"
              placeholder="Same as reasoning model"
              onCommit={(next) => {
                setFastModel(next);
                saveAiFastModel(next);
                saveAiModelsForProvider(provider, model, next, customEndpointId);
                onChange?.();
              }}
            />
          </label>
          <p className="settings-hint settings-field-detail">
            Optional. Used for summaries, reply drafts, and contact enrichment, which mostly read and copy text. Leave blank to use the reasoning model for everything.
          </p>

          <div className="settings-field-detail ai-connection-actions">
            <button
              className="btn"
              type="button"
              disabled={testDisabled}
              onClick={() => {
                setTestingConnection(true);
                setConnectionError(null);
                setConnectionTested(false);
                void testAiConnection(provider, resolveAiModel(provider, model), activeEndpointUrl, customEndpointId)
                  .then(() => setConnectionTested(true))
                  .catch((reason: unknown) => setConnectionError(errorMessage(reason)))
                  .finally(() => setTestingConnection(false));
              }}
            >
              <RefreshCw size={ICON_SIZE.sm} aria-hidden="true" />
              {testingConnection ? "Testing connection…" : "Test Connection"}
            </button>
            {connectionTested ? (
              <span className="settings-connection-status configured" role="status">
                <CircleCheck size={ICON_SIZE.xs} aria-hidden="true" /> Connection successful
              </span>
            ) : null}
          </div>
          {connectionError ? <p className="form-error settings-field-detail" role="alert">{connectionError}</p> : null}

          <h3>Show AI In</h3>
          <div className="settings-toggle-list">
            <SettingsToggle
              label="Reading"
              description={`Get Brief summarizes the open conversation and suggests tasks and meetings. Ask About This Conversation answers questions. Draft with AI in Add to Note turns one message into an editable note. Press q or ${formatShortcut("Mod+j")} to ask, and Escape returns to shortcuts. Other emails are shared only for a question where you choose Search other mail.`}
              checked={reading}
              onChange={(value) => updateArea("reading", value)}
            />
            <SettingsToggle
              label="Writing"
              description="Draft Reply writes a reply from a short instruction, Draft Review gives feedback on your draft using your Writing Profile, and Find Times reads the conversation for when to meet. In Notes, Suggest Formatting with AI proposes headings, bullets, numbered lists, and quotes for the open note."
              checked={aiAreaEnabled(features, "writing")}
              onChange={(value) => updateArea("writing", value)}
            />
            <SettingsToggle
              label="Contacts"
              description="Enhance With AI suggests profile details from your email for you to accept."
              checked={aiAreaEnabled(features, "contacts")}
              onChange={(value) => updateArea("contacts", value)}
            />
            <SettingsToggle
              label="Meetings"
              description="Prepare Agenda drafts discussion items and follow-ups from the notes, emails, and commitments you approve. Notes marked Exclude from AI are never included."
              checked={aiAreaEnabled(features, "meetings")}
              onChange={(value) => updateArea("meetings", value)}
            />
          </div>

          <h3>Automatic Briefs</h3>
          <p className="settings-hint" id={automaticHintId}>
            {`Prepares a brief without a click once you stay on a conversation for the mark-read delay, at least ${MIN_PROACTIVE_DWELL_SECONDS} seconds. Skips mailing lists and conversations with no one else in them, and reads a conversation again only when a new message arrives.`}
            {reading ? "" : " Turn on Reading to use automatic briefs."}
          </p>
          <div className="settings-radio-row" role="radiogroup" aria-label="Automatic briefs" aria-describedby={automaticHintId}>
            {AUTOMATIC_BRIEF_OPTIONS.map((option) => (
              <label key={option.value}>
                <input
                  type="radio"
                  name="ai-automatic-briefs"
                  checked={automatic === option.value}
                  disabled={!reading && option.value !== "never"}
                  onChange={() => updateFeatures((current) => withAiAutomaticBriefs(current, option.value))}
                />
                {option.label}
              </label>
            ))}
          </div>

          <h3>Commitment Verification</h3>
          <div className="settings-toggle-list">
            <SettingsToggle
              label="Verify commitments with AI"
              description="Uses your fast model to confirm potential commitments in recent sent mail before showing them in Today, and casts a wider net to catch promises phrased in more ways. Each candidate message is checked once."
              checked={features.commitmentVerification}
              onChange={(value) => updateFeatures((current) => ({ ...current, commitmentVerification: value }))}
            />
          </div>

          <p className="settings-hint">Test Connection also uses the daily spending limit. With a limit enabled, enter prices for the selected model below first.</p>
          <AiRequestControls
            showBudget={true}
            showActivity={false}
            provider={provider}
            customEndpointId={customEndpointId}
            model={resolveAiModel(provider, model)}
            fastModel={fastModel}
          />
          <AiUsageSummary
            provider={provider}
            model={resolveAiModel(provider, model)}
            fastModel={fastModel}
            customEndpointId={customEndpointId}
            showTotals={false}
            showPrices={true}
          />
        </>
      ) : null}
    </section>
  );
}

/** A switch whose accessible name stays the short label while its longer
 * explanation is attached as a description, so the row reads as one unit
 * without the explanation floating loose below unrelated switches. */
export function SettingsToggle({
  label,
  description,
  checked,
  disabled,
  onChange,
}: {
  label: string;
  description?: string;
  checked: boolean;
  disabled?: boolean;
  onChange(value: boolean): void;
}) {
  const descriptionId = useId();
  return (
    <label className="settings-switch settings-toggle">
      <span className="settings-toggle-text">
        <span className="settings-toggle-label">{label}</span>
        {description ? <span className="settings-toggle-description" id={descriptionId}>{description}</span> : null}
      </span>
      <input
        type="checkbox"
        aria-label={label}
        aria-describedby={description ? descriptionId : undefined}
        checked={checked}
        disabled={disabled}
        onChange={(event) => onChange(event.target.checked)}
      />
    </label>
  );
}
