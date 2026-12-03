import { invokeAi } from "./aiRequests";
import { invoke } from "@tauri-apps/api/core";

export const AI_PROVIDERS = [
  { id: "none", label: "None", modelPlaceholder: "", modelSuggestions: [] },
  { id: "openai", label: "OpenAI", modelPlaceholder: "gpt-4o", modelSuggestions: ["gpt-4o", "gpt-4o-mini", "gpt-4.1-mini", "o3-mini"] },
  { id: "anthropic", label: "Anthropic", modelPlaceholder: "claude-sonnet-5", modelSuggestions: ["claude-sonnet-5", "claude-3-7-sonnet-latest", "claude-3-5-haiku-latest"] },
  { id: "openrouter", label: "OpenRouter", modelPlaceholder: "openai/gpt-4o", modelSuggestions: ["openai/gpt-4o", "anthropic/claude-3.5-sonnet", "google/gemini-2.0-flash-001"] },
  { id: "fireworks", label: "Fireworks", modelPlaceholder: "accounts/fireworks/models/glm-5p3-flash", modelSuggestions: ["accounts/fireworks/models/glm-5p3-flash", "accounts/fireworks/models/deepseek-v4p1-flash"] },
  { id: "straitly", label: "Straitly", modelPlaceholder: "claude-sonnet-5", modelSuggestions: ["claude-sonnet-5", "gpt-5.6-terra", "deepseek/deepseek-v4-flash"] },
  { id: "custom", label: "Custom Endpoint", modelPlaceholder: "model name", modelSuggestions: [] },
] as const;

export type AiProvider = (typeof AI_PROVIDERS)[number]["id"];

/** A user-defined OpenAI-compatible endpoint with its own OS keychain API key. */
export type AiCustomEndpoint = {
  id: string;
  name: string;
  endpoint: string;
};

/** Built-in providers that can be configured independently in Settings → AI → Providers. */
export const CONFIGURABLE_AI_PROVIDERS = AI_PROVIDERS.filter(
  (entry): entry is Exclude<(typeof AI_PROVIDERS)[number], { id: "none" } | { id: "custom" }> =>
    entry.id !== "none" && entry.id !== "custom",
);

/** Stable identifier for a provider's keychain slot (`openrouter`, `straitly`, `custom:<id>`). */
export function aiProviderKeySlot(provider: AiProvider, customEndpointId?: string | null): string {
  if (provider === "custom" && customEndpointId?.trim()) return `custom:${customEndpointId.trim()}`;
  return provider;
}

/** Human-readable provider label, resolving a named custom endpoint when present. */
export function aiProviderLabel(
  provider: AiProvider,
  customEndpointId?: string | null,
  customEndpoints: readonly AiCustomEndpoint[] = readAiCustomEndpoints(),
): string {
  if (provider === "custom" && customEndpointId) {
    const match = customEndpoints.find((entry) => entry.id === customEndpointId);
    if (match?.name.trim()) return match.name.trim();
  }
  return AI_PROVIDERS.find((entry) => entry.id === provider)?.label ?? provider;
}

/** A model offered by a provider's catalog, from the `ai_list_models` command. */
export type AiModelInfo = { id: string; label: string | null; price?: AiModelPrice | null };

export type AiFeatureFlags = {
  draftAssist: boolean;
  summarize: boolean;
  actionExtraction: boolean;
  contactEnrichment: boolean;
  /** Prepares the brief after the reader stays on a conversation. */
  proactiveBriefs: boolean;
  /** Limits proactive briefs to senders the user has emailed. */
  proactiveKnownSendersOnly: boolean;
  /** Lets the reader ask questions about the open conversation. */
  threadChat: boolean;
  /** On-demand meeting preparation agenda synthesis in Notes and Calendar. */
  meetingAssistance: boolean;
  /** Optional Stage 2 AI confirmation for sent-mail commitments in Today. */
  commitmentVerification: boolean;
};

export const AI_PROVIDER_OPTIONS: { value: AiProvider; label: string }[] =
  AI_PROVIDERS.map(({ id, label }) => ({ value: id, label }));

/**
 * On-demand features only send mail when the user clicks a sparkle button, so
 * choosing a provider is enough to offer them. Automatic briefs and meeting
 * assistance (which can include notes) stay off until the user turns them on.
 */
export const DEFAULT_AI_FEATURES: AiFeatureFlags = {
  draftAssist: true,
  summarize: true,
  actionExtraction: true,
  contactEnrichment: true,
  proactiveBriefs: false,
  proactiveKnownSendersOnly: false,
  threadChat: true,
  meetingAssistance: false,
  commitmentVerification: false,
};

/**
 * The parts of the app the settings page lets the user show AI in. Each area
 * owns some feature flags; the flags stay the stored and exported shape.
 */
export type AiArea = "reading" | "writing" | "contacts" | "meetings";

const AI_AREA_FLAGS: Record<AiArea, readonly (keyof AiFeatureFlags)[]> = {
  reading: ["summarize", "actionExtraction", "threadChat"],
  writing: ["draftAssist"],
  contacts: ["contactEnrichment"],
  meetings: ["meetingAssistance"],
};

/** When the app prepares a brief without being asked. */
export type AiAutomaticBriefs = "never" | "knownSenders" | "all";

/**
 * An area shows as on when any of its flags is. Settings saved before the
 * areas existed may turn on only part of one, such as summaries without chat;
 * those keep exactly what the user chose until they switch the area itself.
 */
export function aiAreaEnabled(flags: AiFeatureFlags, area: AiArea): boolean {
  return AI_AREA_FLAGS[area].some((flag) => flags[flag]);
}

/** Turns an area on or off; turning Reading off also stops automatic briefs. */
export function withAiArea(flags: AiFeatureFlags, area: AiArea, on: boolean): AiFeatureFlags {
  const next = { ...flags };
  for (const flag of AI_AREA_FLAGS[area]) next[flag] = on;
  if (area === "reading" && !on) {
    next.proactiveBriefs = false;
    next.proactiveKnownSendersOnly = false;
  }
  return next;
}

export function aiAutomaticBriefs(flags: AiFeatureFlags): AiAutomaticBriefs {
  if (!flags.proactiveBriefs) return "never";
  return flags.proactiveKnownSendersOnly ? "knownSenders" : "all";
}

export function withAiAutomaticBriefs(flags: AiFeatureFlags, choice: AiAutomaticBriefs): AiFeatureFlags {
  return { ...flags, proactiveBriefs: choice !== "never", proactiveKnownSendersOnly: choice === "knownSenders" };
}

export const AI_MODEL_PLACEHOLDERS = Object.fromEntries(
  AI_PROVIDERS.map(({ id, modelPlaceholder }) => [id, modelPlaceholder]),
) as Record<AiProvider, string>;

export const AI_MODEL_SUGGESTIONS = Object.fromEntries(
  AI_PROVIDERS.map(({ id, modelSuggestions }) => [id, modelSuggestions]),
) as unknown as Record<AiProvider, readonly string[]>;

function isAiProvider(value: string | null): value is AiProvider {
  return AI_PROVIDERS.some(({ id }) => id === value);
}

/**
 * A blank model field falls back to a sensible default for every provider
 * except `custom`, where there's no way to guess a real model name — the
 * placeholder there ("model name") is just a hint, not a usable value.
 */
export function resolveAiModel(provider: AiProvider, model: string): string {
  const trimmed = model.trim();
  if (trimmed) return trimmed;
  return provider === "custom" ? "" : AI_MODEL_PLACEHOLDERS[provider];
}

export type AiRequestConfig = {
  provider: Exclude<AiProvider, "none">;
  model: string;
  /** Only set for the `custom` provider, where it is required. */
  endpoint: string | null;
  /**
   * `off` asks the model to skip reasoning. Sent only when the work goes to a
   * fast model the user configured; the native layer applies it where the
   * provider documents a switch and retries without it if the model refuses.
   */
  reasoning: AiReasoning;
};

export type AiReasoning = "default" | "off";

/** The AI work the app sends to a provider, each served by one model tier. */
export type AiModelUse = "summary" | "replyDraft" | "draftReview" | "contactEnrichment" | "actionExtraction" | "brief" | "threadChat" | "findTimes" | "meetingPrep" | "meetingRecap" | "noteCleanup" | "emailNoteDraft" | "commitmentVerification";

/**
 * Which model serves each use. Reading and copying (summaries, reply drafts,
 * pulling facts out of a signature) gains little from reasoning and pays for
 * it in latency, so it goes to the fast model. Resolving dates and time zones,
 * choosing between a meeting and a task, and multi-step questions do benefit,
 * so they keep the main reasoning model.
 */
export const AI_MODEL_TIERS: Record<AiModelUse, "fast" | "reasoning"> = {
  summary: "fast",
  replyDraft: "fast",
  draftReview: "reasoning",
  contactEnrichment: "fast",
  actionExtraction: "reasoning",
  brief: "reasoning",
  threadChat: "reasoning",
  findTimes: "reasoning",
  meetingPrep: "reasoning",
  meetingRecap: "reasoning",
  noteCleanup: "fast",
  emailNoteDraft: "fast",
  commitmentVerification: "fast",
};

/**
 * The model for `use`. A blank fast model falls back to the reasoning model,
 * so a single configured model keeps serving every feature.
 */
export function resolveAiModelFor(provider: AiProvider, use: AiModelUse, model: string, fastModel: string): string {
  const reasoning = resolveAiModel(provider, model);
  return AI_MODEL_TIERS[use] === "fast" ? fastModel.trim() || reasoning : reasoning;
}

/**
 * Reasoning is turned off only for fast-tier work that actually runs on a
 * fast model. With no fast model, that work uses the reasoning model as
 * configured, so its behavior does not change.
 */
export function aiReasoningFor(use: AiModelUse, fastModel: string): AiReasoning {
  return AI_MODEL_TIERS[use] === "fast" && fastModel.trim() ? "off" : "default";
}

/**
 * Reads the saved provider settings for an AI request, throwing a message
 * that names `action` (e.g. "summarizing") when they are incomplete. `use`
 * picks the fast or reasoning model.
 */
export function readAiRequestConfig(action: string, use: AiModelUse): AiRequestConfig {
  const provider = readAiProvider();
  if (provider === "none") throw new Error(`Choose an AI provider in AI settings before ${action}.`);
  const model = resolveAiModelFor(provider, use, readAiModel(), readAiFastModel());
  if (!model) throw new Error(`Set a model in AI settings before ${action}.`);
  const endpoint = provider === "custom" ? resolveActiveCustomEndpointUrl() : null;
  if (provider === "custom" && !endpoint) throw new Error(`Set an endpoint URL in AI settings before ${action}.`);
  return { provider, model, endpoint, reasoning: aiReasoningFor(use, readAiFastModel()) };
}

const PROVIDER_KEY = "threestrands.settings.ai.provider";
const MODEL_KEY = "threestrands.settings.ai.model";
const FAST_MODEL_KEY = "threestrands.settings.ai.fastModel";
const ENDPOINT_KEY = "threestrands.settings.ai.endpoint";
const CUSTOM_ENDPOINTS_KEY = "threestrands.settings.ai.customEndpoints";
const CUSTOM_ENDPOINT_ID_KEY = "threestrands.settings.ai.customEndpointId";
const FEATURES_KEY = "threestrands.settings.ai.features";
const PRICES_KEY = "threestrands.settings.ai.prices";

export function readAiProvider(): AiProvider {
  try {
    const saved = localStorage.getItem(PROVIDER_KEY);
    if (isAiProvider(saved)) return saved;
  } catch {
    // A blocked storage backend should not prevent the app from opening.
  }
  return "none";
}

export function saveAiProvider(value: AiProvider): void {
  try {
    localStorage.setItem(PROVIDER_KEY, value);
  } catch {
    // The choice still applies for this session when storage is unavailable.
  }
}

export function readAiModel(): string {
  try {
    return localStorage.getItem(MODEL_KEY) ?? "";
  } catch {
    return "";
  }
}

export function saveAiModel(value: string): void {
  try {
    localStorage.setItem(MODEL_KEY, value);
  } catch {
    // Ignored; see readAiModel.
  }
}

/** The optional fast model; blank means every feature uses the main model. */
export function readAiFastModel(): string {
  try {
    return localStorage.getItem(FAST_MODEL_KEY) ?? "";
  } catch {
    return "";
  }
}

export function saveAiFastModel(value: string): void {
  try {
    localStorage.setItem(FAST_MODEL_KEY, value);
  } catch {
    // Ignored; see readAiFastModel.
  }
}

export function readAiEndpoint(): string {
  try {
    return localStorage.getItem(ENDPOINT_KEY) ?? "";
  } catch {
    return "";
  }
}

export function saveAiEndpoint(value: string): void {
  try {
    localStorage.setItem(ENDPOINT_KEY, value);
  } catch {
    // Ignored; see readAiEndpoint.
  }
}

const VALID_CUSTOM_ID = /^[A-Za-z0-9_-]{1,64}$/;

export function readAiCustomEndpoints(): AiCustomEndpoint[] {
  try {
    const saved = JSON.parse(localStorage.getItem(CUSTOM_ENDPOINTS_KEY) ?? "null") as unknown;
    if (!Array.isArray(saved)) return [];
    const seen = new Set<string>();
    const result: AiCustomEndpoint[] = [];
    for (const item of saved) {
      if (!item || typeof item !== "object") continue;
      const candidate = item as Partial<AiCustomEndpoint>;
      const id = typeof candidate.id === "string" ? candidate.id.trim() : "";
      const name = typeof candidate.name === "string" ? candidate.name.trim() : "";
      const endpoint = typeof candidate.endpoint === "string" ? candidate.endpoint.trim() : "";
      if (!VALID_CUSTOM_ID.test(id) || seen.has(id) || !endpoint) continue;
      seen.add(id);
      result.push({ id, name: name || "Custom Endpoint", endpoint });
    }
    return result;
  } catch {
    return [];
  }
}

export function saveAiCustomEndpoints(endpoints: readonly AiCustomEndpoint[]): void {
  try {
    if (endpoints.length === 0) localStorage.removeItem(CUSTOM_ENDPOINTS_KEY);
    else localStorage.setItem(CUSTOM_ENDPOINTS_KEY, JSON.stringify(endpoints));
  } catch {
    // Ignored; see readAiEndpoint.
  }
}

export function readAiCustomEndpointId(): string | null {
  try {
    const saved = localStorage.getItem(CUSTOM_ENDPOINT_ID_KEY)?.trim() ?? "";
    return VALID_CUSTOM_ID.test(saved) ? saved : null;
  } catch {
    return null;
  }
}

export function saveAiCustomEndpointId(id: string | null): void {
  try {
    const trimmed = id?.trim() ?? "";
    if (!trimmed) localStorage.removeItem(CUSTOM_ENDPOINT_ID_KEY);
    else localStorage.setItem(CUSTOM_ENDPOINT_ID_KEY, trimmed);
  } catch {
    // Ignored; see readAiEndpoint.
  }
}

/**
 * Resolves the active custom endpoint URL from the selected custom endpoint
 * record, falling back to the legacy single `aiEndpoint` value.
 */
export function resolveActiveCustomEndpointUrl(): string {
  const id = readAiCustomEndpointId();
  if (id) {
    const found = readAiCustomEndpoints().find((entry) => entry.id === id);
    if (found?.endpoint.trim()) return found.endpoint.trim();
  }
  return readAiEndpoint().trim();
}

/**
 * Generates a unique, keychain-safe id for a new custom endpoint from its name.
 */
export function createAiCustomEndpointId(name: string, existing: readonly AiCustomEndpoint[]): string {
  const base = name
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 32) || "endpoint";
  const taken = new Set(existing.map((entry) => entry.id));
  if (!taken.has(base)) return base;
  for (let i = 2; i < 1000; i += 1) {
    const candidate = `${base}-${i}`;
    if (!taken.has(candidate)) return candidate;
  }
  return `${base}-${Date.now()}`;
}

/**
 * Returns saved custom endpoints, synthesizing a legacy entry if the user
 * previously configured a single custom endpoint URL before multiple endpoints
 * were supported.
 */
export function readAiCustomEndpointsWithLegacy(): AiCustomEndpoint[] {
  const saved = readAiCustomEndpoints();
  if (saved.length > 0) return saved;
  const legacyUrl = readAiEndpoint().trim();
  if (!legacyUrl) return [];
  return [{ id: "default", name: "Custom Endpoint", endpoint: legacyUrl }];
}

export function readAiFeatures(): AiFeatureFlags {
  try {
    const saved = JSON.parse(localStorage.getItem(FEATURES_KEY) ?? "null") as Partial<AiFeatureFlags> | null;
    if (saved && typeof saved === "object") {
      // A flag missing from a saved value stays off: it predates that feature,
      // and the user never chose it.
      return {
        draftAssist: saved.draftAssist === true,
        summarize: saved.summarize === true,
        actionExtraction: saved.actionExtraction === true,
        contactEnrichment: saved.contactEnrichment === true,
        proactiveBriefs: saved.proactiveBriefs === true,
        proactiveKnownSendersOnly: saved.proactiveKnownSendersOnly === true,
        threadChat: saved.threadChat === true,
        meetingAssistance: saved.meetingAssistance === true,
        commitmentVerification: saved.commitmentVerification === true,
      };
    }
  } catch {
    // Ignored; fall through to the default below.
  }
  return { ...DEFAULT_AI_FEATURES };
}

export function saveAiFeatures(value: AiFeatureFlags): void {
  try {
    localStorage.setItem(FEATURES_KEY, JSON.stringify(value));
  } catch {
    // Ignored; see readAiFeatures.
  }
}

/** A model's price in US dollars per million tokens, as the user entered it. */
export type AiModelPrice = { inputPerMillion: number; outputPerMillion: number };

export const aiPriceKey = (provider: AiProvider, model: string) => `${provider}:${model}`;

function validPrices(saved: Record<string, Partial<AiModelPrice>>): Record<string, AiModelPrice> {
  const valid = (value: unknown): value is number => typeof value === "number" && Number.isFinite(value) && value >= 0;
  return Object.fromEntries(Object.entries(saved).flatMap(([key, price]) =>
    price && valid(price.inputPerMillion) && valid(price.outputPerMillion)
      ? [[key, { inputPerMillion: price.inputPerMillion, outputPerMillion: price.outputPerMillion }]]
      : []));
}

/**
 * User-entered prices keyed by `aiPriceKey`. They stay on this device: they
 * are an estimate aid, not part of the portable preference allowlist.
 */
export function readAiPrices(): Record<string, AiModelPrice> {
  try {
    const saved = JSON.parse(localStorage.getItem(PRICES_KEY) ?? "null") as Record<string, Partial<AiModelPrice>> | null;
    if (!saved || typeof saved !== "object") return {};
    return validPrices(saved);
  } catch {
    return {};
  }
}

/** Providers whose model list needs no API key. Mirrors `catalog_is_public` natively. */
const PUBLIC_CATALOG_PROVIDERS: readonly AiProvider[] = ["openrouter", "straitly"];

const CATALOG_PRICES_KEY = "threestrands.settings.ai.catalogPrices";

/**
 * Prices listed by providers' model lists, keyed by `aiPriceKey`. Refreshed
 * whenever a list loads and kept on this device only: they are not part of
 * the settings export, which carries nothing a provider can re-supply.
 */
export function readAiCatalogPrices(): Record<string, AiModelPrice> {
  try {
    const saved = JSON.parse(localStorage.getItem(CATALOG_PRICES_KEY) ?? "null") as Record<string, Partial<AiModelPrice>> | null;
    return saved && typeof saved === "object" ? validPrices(saved) : {};
  } catch {
    return {};
  }
}

/** Replaces one provider's cached catalog prices with those of a fresh list. */
export function saveAiCatalogPrices(provider: AiProvider, models: AiModelInfo[]): void {
  const prefix = `${provider}:`;
  const kept = Object.fromEntries(Object.entries(readAiCatalogPrices()).filter(([key]) => !key.startsWith(prefix)));
  const fresh = validPrices(Object.fromEntries(models.flatMap((entry) =>
    entry.price ? [[aiPriceKey(provider, entry.id), entry.price]] : [])));
  try {
    localStorage.setItem(CATALOG_PRICES_KEY, JSON.stringify({ ...kept, ...fresh }));
  } catch {
    // Ignored; see readAiFeatures.
  }
}

/** The catalog's price for a model, if its provider's list gave one. */
export function catalogAiPrice(provider: AiProvider, model: string): AiModelPrice | undefined {
  return readAiCatalogPrices()[aiPriceKey(provider, model)];
}

/**
 * Prices in force: the user's own where entered, otherwise the catalog's.
 * Requests and usage estimates use this and nothing else.
 */
export function effectiveAiPrices(): Record<string, AiModelPrice> {
  return { ...readAiCatalogPrices(), ...readAiPrices() };
}

export function resolveAiPrice(provider: AiProvider, model: string): AiModelPrice | undefined {
  return effectiveAiPrices()[aiPriceKey(provider, model)];
}

/** Saves or, with `null`, clears the price for one provider and model. */
export function saveAiPrice(provider: AiProvider, model: string, price: AiModelPrice | null): void {
  const prices = readAiPrices();
  if (price) prices[aiPriceKey(provider, model)] = price;
  else delete prices[aiPriceKey(provider, model)];
  try {
    localStorage.setItem(PRICES_KEY, JSON.stringify(prices));
  } catch {
    // Ignored; see readAiFeatures.
  }
}

function isTauri(): boolean {
  return "__TAURI_INTERNALS__" in window;
}

// API keys are secrets: they must never be written to localStorage or the mail
// SQLite database. The Tauri build stores one key per provider (or custom
// endpoint) in the OS keychain (see src-tauri/src/ai/provider.rs). Outside
// Tauri (browser preview, tests) they only ever live in memory for the session.
const demoConfiguredKeys = new Set<string>();
let legacyKeyMigrated = false;

export async function migrateLegacyAiApiKey(
  provider: AiProvider = readAiProvider(),
  customEndpointId: string | null = readAiCustomEndpointId(),
): Promise<boolean> {
  if (!isTauri() || provider === "none" || legacyKeyMigrated) return false;
  legacyKeyMigrated = true;
  try {
    return await invoke<boolean>("ai_migrate_legacy_api_key", {
      provider,
      customEndpointId: provider === "custom" ? customEndpointId : null,
    });
  } catch {
    legacyKeyMigrated = false;
    return false;
  }
}

export async function isAiApiKeyConfigured(
  provider?: AiProvider,
  customEndpointId?: string | null,
): Promise<boolean> {
  if (!isTauri()) {
    if (!provider) return demoConfiguredKeys.size > 0;
    return demoConfiguredKeys.has(aiProviderKeySlot(provider, customEndpointId))
      || demoConfiguredKeys.has("default");
  }
  if (!provider) return invoke("ai_api_key_configured");
  return invoke("ai_api_key_configured", {
    provider,
    customEndpointId: provider === "custom" ? (customEndpointId ?? null) : null,
  });
}

export async function listConfiguredAiProviders(
  customEndpointIds: readonly string[] = readAiCustomEndpoints().map((entry) => entry.id),
): Promise<Set<string>> {
  if (!isTauri()) return new Set(demoConfiguredKeys);
  const result = await invoke<unknown>("ai_configured_providers", {
    customEndpointIds: [...customEndpointIds],
  });
  return new Set(Array.isArray(result) ? (result as string[]) : []);
}

export async function setAiApiKey(
  key: string,
  provider?: AiProvider,
  customEndpointId?: string | null,
): Promise<void> {
  const slot = provider ? aiProviderKeySlot(provider, customEndpointId) : "default";
  if (!isTauri()) {
    if (key.trim().length > 0) demoConfiguredKeys.add(slot);
    else demoConfiguredKeys.delete(slot);
    return;
  }
  if (!provider) {
    await invoke("set_ai_api_key", { key });
    return;
  }
  await invoke("set_ai_api_key", {
    key,
    provider,
    customEndpointId: provider === "custom" ? (customEndpointId ?? null) : null,
  });
}

export async function clearAiApiKey(
  provider?: AiProvider,
  customEndpointId?: string | null,
): Promise<void> {
  return setAiApiKey("", provider, customEndpointId);
}

/**
 * Whether `GET /models` authenticates the API key for this provider, so a
 * provider-level connection test can verify credentials without depending on a
 * chat model ID.
 */
export function hasKeyedModelsEndpoint(provider: AiProvider): boolean {
  return provider === "openai" || provider === "anthropic" || provider === "fireworks";
}

export async function testAiConnection(
  provider: AiProvider,
  model: string | null,
  endpoint: string,
  customEndpointId?: string | null,
): Promise<void> {
  if (!isTauri()) return;
  const args: Record<string, unknown> = {
    provider,
    model: model?.trim() || null,
    endpoint: endpoint.trim() || null,
  };
  if (provider === "custom" && customEndpointId) args.customEndpointId = customEndpointId;
  await invokeAi("ai_test_connection", args);
}

/**
 * Model ids that are plainly not chat models, so the picker hides them from
 * its default view. OpenAI's catalog in particular lists embeddings, audio,
 * and image models the AI features cannot use. The free-text path still
 * reaches a hidden id, so this narrows the list without removing a choice.
 */
const NON_CHAT_MODEL_PATTERN =
  /(embedding|whisper|tts|audio|dall-e|dalle|moderation|image|realtime|transcribe|rerank|guard)/i;

/** Whether a model id looks like a usable chat/completions model. */
export function isLikelyChatModel(id: string): boolean {
  return !NON_CHAT_MODEL_PATTERN.test(id);
}

/**
 * Fetches the models the provider offers, for the settings model picker.
 * Returns an empty list outside Tauri (browser preview, tests), for `none`,
 * and for `custom`, whose endpoint offers no known catalog to read. Errors
 * (missing key, offline, rate limit) propagate so the panel can fall back to
 * free text with the reason shown.
 */
export async function listAiModels(
  provider: AiProvider,
  customEndpointId?: string | null,
): Promise<AiModelInfo[]> {
  if (!isTauri() || provider === "none" || provider === "custom") return [];
  const args: Record<string, unknown> = { provider };
  if (customEndpointId) args.customEndpointId = customEndpointId;
  const result = await invoke<unknown>("ai_list_models", args);
  return Array.isArray(result) ? (result as AiModelInfo[]) : [];
}

/**
 * Whether the settings panel may fetch a provider's catalog. OpenRouter's and
 * Straitly's are public and fetched without the key; the other listed providers need a saved
 * key; `none` and `custom` have no catalog. `hasKey` is `null` while the
 * keychain check is still pending, which never permits a keyed fetch.
 */
export function canListAiModels(provider: AiProvider, hasKey: boolean | null): boolean {
  if (provider === "none" || provider === "custom") return false;
  return PUBLIC_CATALOG_PROVIDERS.includes(provider) || hasKey === true;
}
