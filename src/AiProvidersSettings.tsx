import { testAiConnection } from "./aiRequests";
import { CircleAlert, CircleCheck, KeyRound, Plus, RefreshCw, Trash2 } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import {
  AI_MODEL_PLACEHOLDERS,
  CONFIGURABLE_AI_PROVIDERS,
  aiProviderKeySlot,
  clearAiApiKey,
  createAiCustomEndpointId,
  hasKeyedModelsEndpoint,
  listConfiguredAiProviders,
  migrateLegacyAiApiKey,
  readAiCustomEndpointId,
  readAiCustomEndpointsWithLegacy,
  readAiModel,
  readAiProvider,
  resolveAiModel,
  saveAiCustomEndpointId,
  saveAiCustomEndpoints,
  saveAiEndpoint,
  saveAiProvider,
  setAiApiKey,
  type AiCustomEndpoint,
  type AiProvider,
} from "./aiSettings";
import { errorMessage } from "./errors";
import { ICON_SIZE } from "./iconSizes";
import { isCloudTranscriptionProvider } from "./recordingPolicy";

type ConnectionTestStatus = "verified" | "failed";

function renderConnectionStatus(configured: boolean | null, testStatus: ConnectionTestStatus | undefined) {
  if (configured === null) {
    // Key status unknown (initial load or a failed load with no prior
    // result): never claim "Not configured" for a key that may be saved.
    return null;
  }
  if (!configured) {
    return (
      <span className="settings-connection-status" role="status">
        <CircleAlert size={ICON_SIZE.xs} aria-hidden="true" />
        Not configured
      </span>
    );
  }
  if (testStatus === "verified") {
    return (
      <span className="settings-connection-status verified" role="status">
        <CircleCheck size={ICON_SIZE.xs} aria-hidden="true" />
        Connection verified
      </span>
    );
  }
  if (testStatus === "failed") {
    return (
      <span className="settings-connection-status" role="status">
        <CircleAlert size={ICON_SIZE.xs} aria-hidden="true" />
        Connection failed
      </span>
    );
  }
  return (
    <span className="settings-connection-status configured" role="status">
      <KeyRound size={ICON_SIZE.xs} aria-hidden="true" />
      API key saved
    </span>
  );
}

/**
 * Settings → AI → Providers.
 * Connects multiple AI providers simultaneously (e.g., Straitly for chat and
 * OpenRouter for cloud transcription) plus any number of named custom
 * OpenAI-compatible endpoints, each with its own OS keychain API key.
 */
export function AiProvidersSettings({
  onChange,
  onOpenModelsSettings,
}: {
  onChange?: () => void;
  onOpenModelsSettings?: () => void;
}) {
  const [configuredSlots, setConfiguredSlots] = useState<Set<string> | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [customEndpoints, setCustomEndpoints] = useState<AiCustomEndpoint[]>(readAiCustomEndpointsWithLegacy);
  const [expandedSlot, setExpandedSlot] = useState<string | null>(null);
  const [keyInputs, setKeyInputs] = useState<Record<string, string>>({});
  const [busySlot, setBusySlot] = useState<string | null>(null);
  const [testingSlot, setTestingSlot] = useState<string | null>(null);
  const [connectionStatus, setConnectionStatus] = useState<Record<string, ConnectionTestStatus>>({});
  const [slotErrors, setSlotErrors] = useState<Record<string, string>>({});

  // Custom endpoint edit state
  const [editDrafts, setEditDrafts] = useState<Record<string, { name: string; endpoint: string; testModel: string }>>({});

  // Add custom endpoint form state
  const [addingCustom, setAddingCustom] = useState(false);
  const [newName, setNewName] = useState("");
  const [newEndpoint, setNewEndpoint] = useState("");
  const [newApiKey, setNewApiKey] = useState("");
  const [addError, setAddError] = useState<string | null>(null);

  const refreshConfigured = useCallback(async (endpoints: readonly AiCustomEndpoint[]) => {
    try {
      const activeProvider = readAiProvider();
      const activeCustomId = readAiCustomEndpointId();
      await migrateLegacyAiApiKey(activeProvider, activeCustomId);
      const configured = await listConfiguredAiProviders(endpoints.map((entry) => entry.id));
      setConfiguredSlots(configured);
      setLoadError(null);
    } catch (reason) {
      // Keep the previous configuredSlots: a failed refresh must not make
      // saved keys look missing, nor report a successful key save as failed.
      setLoadError(errorMessage(reason));
    }
  }, []);

  useEffect(() => {
    void refreshConfigured(customEndpoints);
  }, [customEndpoints, refreshConfigured]);

  const setSlotError = (slot: string, message: string | null) => {
    setSlotErrors((current) => {
      if (!message) {
        const { [slot]: _removed, ...rest } = current;
        return rest;
      }
      return { ...current, [slot]: message };
    });
  };

  const setSlotConnectionStatus = (slot: string, status: ConnectionTestStatus | null) => {
    setConnectionStatus((current) => {
      if (!status) {
        const { [slot]: _removed, ...rest } = current;
        return rest;
      }
      return { ...current, [slot]: status };
    });
  };

  const saveKeyFor = async (provider: AiProvider, customEndpointId: string | null) => {
    const slot = aiProviderKeySlot(provider, customEndpointId);
    const value = (keyInputs[slot] ?? "").trim();
    if (!value) return;
    setBusySlot(slot);
    setSlotError(slot, null);
    setSlotConnectionStatus(slot, null);
    try {
      await setAiApiKey(value, provider, customEndpointId);
      if (readAiProvider() === "none") {
        saveAiProvider(provider);
        if (provider === "custom" && customEndpointId) {
          saveAiCustomEndpointId(customEndpointId);
        }
      }
      setKeyInputs((current) => ({ ...current, [slot]: "" }));
      await refreshConfigured(customEndpoints);
      onChange?.();
    } catch (reason) {
      setSlotError(slot, errorMessage(reason));
    } finally {
      setBusySlot(null);
    }
  };

  const removeKeyFor = async (provider: AiProvider, customEndpointId: string | null) => {
    const slot = aiProviderKeySlot(provider, customEndpointId);
    setBusySlot(slot);
    setSlotError(slot, null);
    setSlotConnectionStatus(slot, null);
    try {
      await clearAiApiKey(provider, customEndpointId);
      await refreshConfigured(customEndpoints);
      onChange?.();
    } catch (reason) {
      setSlotError(slot, errorMessage(reason));
    } finally {
      setBusySlot(null);
    }
  };

  const testProviderSlot = async (
    provider: AiProvider,
    model: string | null,
    endpoint: string,
    customEndpointId: string | null,
  ) => {
    const slot = aiProviderKeySlot(provider, customEndpointId);
    setTestingSlot(slot);
    setSlotError(slot, null);
    setSlotConnectionStatus(slot, null);
    try {
      await testAiConnection(provider, model, endpoint, customEndpointId);
      setSlotConnectionStatus(slot, "verified");
    } catch (reason) {
      setSlotConnectionStatus(slot, "failed");
      setSlotError(slot, errorMessage(reason));
    } finally {
      setTestingSlot(null);
    }
  };

  const addCustomEndpoint = async () => {
    const name = newName.trim();
    const endpoint = newEndpoint.trim();
    if (!name) {
      setAddError("Enter a name for this custom endpoint.");
      return;
    }
    if (!endpoint) {
      setAddError("Enter an endpoint URL (for example, https://api.example.com/v1).");
      return;
    }
    setAddError(null);
    const id = createAiCustomEndpointId(name, customEndpoints);
    const next = [...customEndpoints, { id, name, endpoint }];
    saveAiCustomEndpoints(next);
    setCustomEndpoints(next);
    if (newApiKey.trim()) {
      try {
        await setAiApiKey(newApiKey.trim(), "custom", id);
      } catch (reason) {
        setAddError(errorMessage(reason));
      }
    }
    if (readAiProvider() === "none") {
      saveAiProvider("custom");
      saveAiCustomEndpointId(id);
      saveAiEndpoint(endpoint);
    }
    setNewName("");
    setNewEndpoint("");
    setNewApiKey("");
    setAddingCustom(false);
    await refreshConfigured(next);
    onChange?.();
  };

  const saveCustomEndpointDetails = (entry: AiCustomEndpoint) => {
    const slot = aiProviderKeySlot("custom", entry.id);
    const draft = editDrafts[entry.id];
    if (!draft) return;
    const name = draft.name.trim();
    const endpoint = draft.endpoint.trim();
    if (!name || !endpoint) {
      setSlotError(slot, "Both a name and an endpoint URL are required.");
      return;
    }
    setSlotError(slot, null);
    if (endpoint !== entry.endpoint) setSlotConnectionStatus(slot, null);
    const next = customEndpoints.map((item) => (item.id === entry.id ? { ...item, name, endpoint } : item));
    saveAiCustomEndpoints(next);
    setCustomEndpoints(next);
    if (readAiProvider() === "custom" && readAiCustomEndpointId() === entry.id) {
      saveAiEndpoint(endpoint);
    }
    onChange?.();
  };

  const removeCustomEndpoint = async (entry: AiCustomEndpoint) => {
    const slot = aiProviderKeySlot("custom", entry.id);
    setBusySlot(slot);
    setSlotError(slot, null);
    setSlotConnectionStatus(slot, null);
    try {
      await clearAiApiKey("custom", entry.id);
      const next = customEndpoints.filter((item) => item.id !== entry.id);
      saveAiCustomEndpoints(next);
      setCustomEndpoints(next);
      if (readAiProvider() === "custom" && readAiCustomEndpointId() === entry.id) {
        saveAiCustomEndpointId(null);
        saveAiEndpoint("");
        saveAiProvider("none");
      }
      if (expandedSlot === slot) setExpandedSlot(null);
      await refreshConfigured(next);
      onChange?.();
    } catch (reason) {
      setSlotError(slot, errorMessage(reason));
    } finally {
      setBusySlot(null);
    }
  };

  const activeProvider = readAiProvider();
  const activeModel = readAiModel();

  return (
    <section className="settings-section ai-providers-settings" aria-label="AI providers">
      <h3>Connected Providers</h3>
      <p className="settings-hint">
        Connect one or more AI providers with their own API keys—for example, Straitly for email and chat alongside OpenRouter for cloud meeting transcription. Keys are stored in your OS keychain, never in the mail database.
      </p>
      {loadError ? <p className="form-error" role="alert">{loadError}</p> : null}

      <div className="ai-provider-list" role="list" aria-label="Built-in AI providers">
        {CONFIGURABLE_AI_PROVIDERS.map((entry) => {
          const slot = aiProviderKeySlot(entry.id);
          const configured = configuredSlots === null ? null : configuredSlots.has(slot);
          const expanded = expandedSlot === slot;
          const busy = busySlot === slot;
          const testing = testingSlot === slot;
          const testStatus = connectionStatus[slot];
          const error = slotErrors[slot];
          const keyInput = keyInputs[slot] ?? "";
          const usesKeyedModelsTest = hasKeyedModelsEndpoint(entry.id);
          const testModel = usesKeyedModelsTest
            ? null
            : activeProvider === entry.id
              ? resolveAiModel(entry.id, activeModel)
              : AI_MODEL_PLACEHOLDERS[entry.id];
          const capabilities = isCloudTranscriptionProvider(entry.id)
            ? "Chat & Cloud Transcription"
            : "Chat";

          return (
            <div key={entry.id} className="ai-provider-card" role="listitem">
              <div className="ai-provider-card-header">
                <div className="ai-provider-card-title">
                  <strong>{entry.label}</strong>
                  <span className="settings-hint">{capabilities}</span>
                </div>
                <div className="ai-provider-card-actions">
                  {renderConnectionStatus(configured, testStatus)}
                  <button
                    type="button"
                    className="btn btn-sm"
                    aria-expanded={expanded}
                    aria-label={`${expanded ? "Done" : configured ? "Manage" : "Configure"} ${entry.label}`}
                    onClick={() => setExpandedSlot(expanded ? null : slot)}
                  >
                    {expanded ? "Done" : configured ? "Manage" : "Configure"}
                  </button>
                </div>
              </div>

              {expanded ? (
                <div className="ai-provider-card-body">
                  <div className="settings-field-row ai-key-row">
                    <label className="settings-field settings-field-row">
                      <span>API Key</span>
                      <input
                        type="password"
                        value={keyInput}
                        placeholder={configured ? "Saved to keychain" : `Paste ${entry.label} API key`}
                        onChange={(event) => setKeyInputs((current) => ({ ...current, [slot]: event.target.value }))}
                      />
                    </label>
                    <button
                      type="button"
                      className="btn"
                      disabled={busy || !keyInput.trim()}
                      onClick={() => void saveKeyFor(entry.id, null)}
                    >
                      Save Key
                    </button>
                  </div>
                  <div className="ai-connection-actions">
                    <button
                      type="button"
                      className="btn btn-sm"
                      disabled={busy || testing || !configured || (!usesKeyedModelsTest && !testModel)}
                      onClick={() => void testProviderSlot(entry.id, testModel, "", null)}
                    >
                      <RefreshCw size={ICON_SIZE.xs} aria-hidden="true" />
                      {testing ? "Testing…" : "Test Connection"}
                    </button>
                    {configured ? (
                      <button
                        type="button"
                        className="btn-link"
                        disabled={busy}
                        onClick={() => void removeKeyFor(entry.id, null)}
                      >
                        Remove Key
                      </button>
                    ) : null}
                  </div>
                  {error ? <p className="form-error" role="alert">{error}</p> : null}
                </div>
              ) : null}
            </div>
          );
        })}
      </div>

      <div className="settings-section-heading-row">
        <h3>Custom Endpoints</h3>
        {!addingCustom ? (
          <button type="button" className="btn btn-sm" onClick={() => { setAddingCustom(true); setAddError(null); }}>
            <Plus size={ICON_SIZE.xs} aria-hidden="true" /> Add Custom Endpoint
          </button>
        ) : null}
      </div>
      <p className="settings-hint">
        Add OpenAI-compatible endpoints (such as self-hosted gateways or local models). Each endpoint keeps its own URL and optional API key.
      </p>

      {addingCustom ? (
        <div className="ai-provider-card ai-custom-endpoint-form" role="region" aria-label="Add custom endpoint">
          <label className="settings-field settings-field-row">
            <span>Name</span>
            <input
              type="text"
              value={newName}
              placeholder="e.g. Local Ollama or Company Gateway"
              onChange={(event) => setNewName(event.target.value)}
            />
          </label>
          <label className="settings-field settings-field-row">
            <span>Endpoint URL</span>
            <input
              type="text"
              value={newEndpoint}
              placeholder="https://api.example.com/v1"
              onChange={(event) => setNewEndpoint(event.target.value)}
            />
          </label>
          <label className="settings-field settings-field-row">
            <span>API Key</span>
            <input
              type="password"
              value={newApiKey}
              placeholder="Paste API key (optional)"
              onChange={(event) => setNewApiKey(event.target.value)}
            />
          </label>
          {addError ? <p className="form-error" role="alert">{addError}</p> : null}
          <div className="ai-connection-actions">
            <button type="button" className="btn btn-primary" onClick={() => void addCustomEndpoint()}>
              Save Endpoint
            </button>
            <button type="button" className="btn" onClick={() => { setAddingCustom(false); setAddError(null); }}>
              Cancel
            </button>
          </div>
        </div>
      ) : null}

      {customEndpoints.length === 0 && !addingCustom ? (
        <p className="settings-hint">No custom endpoints added yet.</p>
      ) : null}

      {customEndpoints.length > 0 ? (
        <div className="ai-provider-list" role="list" aria-label="Custom AI endpoints">
          {customEndpoints.map((entry) => {
            const slot = aiProviderKeySlot("custom", entry.id);
            const configured = configuredSlots === null
              ? null
              : configuredSlots.has(slot) || (entry.id === "default" && configuredSlots.has("custom"));
            const expanded = expandedSlot === slot;
            const busy = busySlot === slot;
            const testing = testingSlot === slot;
            const testStatus = connectionStatus[slot];
            const error = slotErrors[slot];
            const keyInput = keyInputs[slot] ?? "";
            const draft = editDrafts[entry.id] ?? { name: entry.name, endpoint: entry.endpoint, testModel: activeProvider === "custom" && readAiCustomEndpointId() === entry.id ? activeModel : "" };

            return (
              <div key={entry.id} className="ai-provider-card" role="listitem">
                <div className="ai-provider-card-header">
                  <div className="ai-provider-card-title">
                    <strong>{entry.name}</strong>
                    <span className="settings-hint">{entry.endpoint}</span>
                  </div>
                  <div className="ai-provider-card-actions">
                    {renderConnectionStatus(configured, testStatus)}
                    <button
                      type="button"
                      className="btn btn-sm"
                      aria-expanded={expanded}
                      aria-label={`${expanded ? "Done" : "Manage"} ${entry.name}`}
                      onClick={() => {
                        if (!expanded) {
                          setEditDrafts((current) => ({
                            ...current,
                            [entry.id]: {
                              name: entry.name,
                              endpoint: entry.endpoint,
                              testModel: current[entry.id]?.testModel ?? (activeProvider === "custom" && readAiCustomEndpointId() === entry.id ? activeModel : ""),
                            },
                          }));
                        }
                        setExpandedSlot(expanded ? null : slot);
                      }}
                    >
                      {expanded ? "Done" : "Manage"}
                    </button>
                  </div>
                </div>

                {expanded ? (
                  <div className="ai-provider-card-body">
                    <label className="settings-field settings-field-row">
                      <span>Name</span>
                      <input
                        type="text"
                        value={draft.name}
                        onChange={(event) => setEditDrafts((current) => ({ ...current, [entry.id]: { ...draft, name: event.target.value } }))}
                      />
                    </label>
                    <label className="settings-field settings-field-row">
                      <span>Endpoint URL</span>
                      <input
                        type="text"
                        value={draft.endpoint}
                        onChange={(event) => setEditDrafts((current) => ({ ...current, [entry.id]: { ...draft, endpoint: event.target.value } }))}
                      />
                    </label>
                    <div className="ai-connection-actions">
                      <button type="button" className="btn btn-sm" onClick={() => saveCustomEndpointDetails(entry)}>
                        Update Endpoint
                      </button>
                    </div>
                    <div className="settings-field-row ai-key-row">
                      <label className="settings-field settings-field-row">
                        <span>API Key</span>
                        <input
                          type="password"
                          value={keyInput}
                          placeholder={configured ? "Saved to keychain" : "Paste API key"}
                          onChange={(event) => setKeyInputs((current) => ({ ...current, [slot]: event.target.value }))}
                        />
                      </label>
                      <button
                        type="button"
                        className="btn"
                        disabled={busy || !keyInput.trim()}
                        onClick={() => void saveKeyFor("custom", entry.id)}
                      >
                        Save Key
                      </button>
                    </div>
                    <label className="settings-field settings-field-row">
                      <span>Test Model</span>
                      <input
                        type="text"
                        value={draft.testModel}
                        placeholder="Model ID for connection test"
                        onChange={(event) => setEditDrafts((current) => ({ ...current, [entry.id]: { ...draft, testModel: event.target.value } }))}
                      />
                    </label>
                    <div className="ai-connection-actions">
                      <button
                        type="button"
                        className="btn btn-sm"
                        disabled={busy || testing || !configured || !draft.testModel.trim() || !draft.endpoint.trim()}
                        onClick={() => void testProviderSlot("custom", draft.testModel.trim(), draft.endpoint.trim(), entry.id)}
                      >
                        <RefreshCw size={ICON_SIZE.xs} aria-hidden="true" />
                        {testing ? "Testing…" : "Test Connection"}
                      </button>
                      {configured ? (
                        <button
                          type="button"
                          className="btn-link"
                          disabled={busy}
                          onClick={() => void removeKeyFor("custom", entry.id)}
                        >
                          Remove Key
                        </button>
                      ) : null}
                      <button
                        type="button"
                        className="btn-link"
                        disabled={busy}
                        onClick={() => void removeCustomEndpoint(entry)}
                      >
                        <Trash2 size={ICON_SIZE.xs} aria-hidden="true" /> Remove Endpoint
                      </button>
                    </div>
                    {error ? <p className="form-error" role="alert">{error}</p> : null}
                  </div>
                ) : null}
              </div>
            );
          })}
        </div>
      ) : null}

      {onOpenModelsSettings ? (
        <p className="settings-hint">
          Your first configured provider is activated automatically. Switch providers or models anytime in{" "}
          <button type="button" className="btn-link" onClick={onOpenModelsSettings}>
            Settings &amp; Models
          </button>.
        </p>
      ) : null}
    </section>
  );
}
