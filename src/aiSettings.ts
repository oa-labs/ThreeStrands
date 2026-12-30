import { useSyncExternalStore } from "react";
import { isTauri } from "./runtime";
import { getStorageItem, removeStorageItem, setStorageItem } from "./clientStorage";
import { invoke } from "@tauri-apps/api/core";
import { errorMessage } from "./errors";

export const AI_PROVIDERS = [
  { id: "none", label: "None", modelPlaceholder: "", modelSuggestions: [] },
  { id: "openai", label: "OpenAI", modelPlaceholder: "gpt-4o", modelSuggestions: ["gpt-4o", "gpt-4o-mini", "gpt-4.1", "gpt-4.1-mini", "o4-mini"] },
  { id: "anthropic", label: "Anthropic", modelPlaceholder: "claude-sonnet-5", modelSuggestions: ["claude-sonnet-5", "claude-sonnet-4-6", "claude-haiku-4-5"] },
  { id: "openrouter", label: "OpenRouter", modelPlaceholder: "openai/gpt-4o", modelSuggestions: ["openai/gpt-4o", "anthropic/claude-sonnet-4.6", "google/gemini-2.5-flash"] },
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
    const saved = getStorageItem(PROVIDER_KEY);
    if (isAiProvider(saved)) return saved;
  } catch {
    // A blocked storage backend should not prevent the app from opening.
  }
  return "none";
}

export function saveAiProvider(value: AiProvider): void {
  try {
    setStorageItem(PROVIDER_KEY, value);
  } catch {
    // The choice still applies for this session when storage is unavailable.
  }
}

export function readAiModel(): string {
  try {
    return getStorageItem(MODEL_KEY) ?? "";
  } catch {
    return "";
  }
}

export function saveAiModel(value: string): void {
  try {
    setStorageItem(MODEL_KEY, value);
  } catch {
    // Ignored; see readAiModel.
  }
}

/** The optional fast model; blank means every feature uses the main model. */
export function readAiFastModel(): string {
  try {
    return getStorageItem(FAST_MODEL_KEY) ?? "";
  } catch {
    return "";
  }
}

export function saveAiFastModel(value: string): void {
  try {
    setStorageItem(FAST_MODEL_KEY, value);
  } catch {
    // Ignored; see readAiFastModel.
  }
}

export function readAiEndpoint(): string {
  try {
    return getStorageItem(ENDPOINT_KEY) ?? "";
  } catch {
    return "";
  }
}

export function saveAiEndpoint(value: string): void {
  try {
    setStorageItem(ENDPOINT_KEY, value);
  } catch {
    // Ignored; see readAiEndpoint.
  }
}

const VALID_CUSTOM_ID = /^[A-Za-z0-9_-]{1,64}$/;

export function readAiCustomEndpoints(): AiCustomEndpoint[] {
  try {
    const saved = JSON.parse(getStorageItem(CUSTOM_ENDPOINTS_KEY) ?? "null") as unknown;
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
  if (!Array.isArray(endpoints)) return;
  try {
    if (endpoints.length === 0) removeStorageItem(CUSTOM_ENDPOINTS_KEY);
    else setStorageItem(CUSTOM_ENDPOINTS_KEY, JSON.stringify(endpoints));
  } catch {
    // Ignored; see readAiEndpoint.
  }
}

export function readAiCustomEndpointId(): string | null {
  try {
    const saved = getStorageItem(CUSTOM_ENDPOINT_ID_KEY)?.trim() ?? "";
    return VALID_CUSTOM_ID.test(saved) ? saved : null;
  } catch {
    return null;
  }
}

export function saveAiCustomEndpointId(id: string | null): void {
  try {
    const trimmed = typeof id === "string" ? id.trim() : "";
    if (!trimmed) removeStorageItem(CUSTOM_ENDPOINT_ID_KEY);
    else setStorageItem(CUSTOM_ENDPOINT_ID_KEY, trimmed);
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
    const saved = JSON.parse(getStorageItem(FEATURES_KEY) ?? "null") as Partial<AiFeatureFlags> | null;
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
    setStorageItem(FEATURES_KEY, JSON.stringify(value));
  } catch {
    // Ignored; see readAiFeatures.
  }
}

/** A model's price in US dollars per million tokens, as the user entered it. */
export type AiModelPrice = {
  inputPerMillion: number;
  outputPerMillion: number;
  /** Prompt-cache read rate, when the catalog lists one. */
  cacheReadPerMillion?: number;
  /** Prompt-cache write rate, when the catalog lists one. */
  cacheWritePerMillion?: number;
};

/**
 * The storage key for a model's price. A named custom endpoint scopes its
 * prices as `custom:<id>:<model>`; anything else keys by provider alone.
 * Mirrors `price_key` natively.
 */
export function aiPriceKey(provider: AiProvider, model: string, customEndpointId?: string | null): string {
  const id = provider === "custom" ? customEndpointId?.trim() : "";
  return id ? `custom:${id}:${model}` : `${provider}:${model}`;
}

/** The catalog slot a provider's prices live under (`custom:<id>` for a named endpoint). */
export function aiPriceSlot(provider: AiProvider, customEndpointId?: string | null): string {
  const id = provider === "custom" ? customEndpointId?.trim() : "";
  return id ? `custom:${id}` : provider;
}

/** Whether a stored key belongs to a catalog slot, mirroring `slot_contains_key` natively. */
function slotContainsKey(slot: string, key: string): boolean {
  if (slot === "custom") {
    // Bare custom keys are `custom:<model>`; `custom:<id>:<model>` keys belong
    // to a named endpoint and survive a bare replacement. A bare model id
    // carrying a colon (such as `llama3:8b`) therefore also survives, exactly
    // as natively.
    const rest = key.startsWith("custom:") ? key.slice("custom:".length) : null;
    return rest !== null && !rest.includes(":");
  }
  return key.startsWith(`${slot}:`);
}

function validRate(value: unknown): value is number {
  return typeof value === "number" && Number.isFinite(value) && value >= 0;
}

/** A price rate in native bounds (`ModelPrice::valid`): finite, >= 0, <= 1_000_000. */
function validPriceRate(value: unknown): value is number {
  return typeof value === "number" && Number.isFinite(value) && value >= 0 && value <= 1_000_000;
}

function validPrices(saved: Record<string, Partial<AiModelPrice>>): Record<string, AiModelPrice> {
  return Object.fromEntries(Object.entries(saved).flatMap(([key, price]) => {
    if (!price || !validPriceRate(price.inputPerMillion) || !validPriceRate(price.outputPerMillion)) return [];
    if (price.cacheReadPerMillion !== undefined && !validPriceRate(price.cacheReadPerMillion)) return [];
    if (price.cacheWritePerMillion !== undefined && !validPriceRate(price.cacheWritePerMillion)) return [];
    return [[key, {
      inputPerMillion: price.inputPerMillion,
      outputPerMillion: price.outputPerMillion,
      ...(price.cacheReadPerMillion !== undefined ? { cacheReadPerMillion: price.cacheReadPerMillion } : {}),
      ...(price.cacheWritePerMillion !== undefined ? { cacheWritePerMillion: price.cacheWritePerMillion } : {}),
    }]];
  }));
}

function validRefreshedAt(saved: unknown): Record<string, number> {
  if (!saved || typeof saved !== "object" || Array.isArray(saved)) return {};
  return Object.fromEntries(Object.entries(saved as Record<string, unknown>)
    .flatMap(([key, value]) => (validRate(value) ? [[key, value]] : [])));
}

/**
 * User-entered prices keyed by `aiPriceKey`. They stay on this device: they
 * are an estimate aid, not part of the portable preference allowlist.
 */
export function readAiPrices(): Record<string, AiModelPrice> {
  try {
    const saved = JSON.parse(getStorageItem(PRICES_KEY) ?? "null") as Record<string, Partial<AiModelPrice>> | null;
    if (!saved || typeof saved !== "object") return {};
    return validPrices(saved);
  } catch {
    return {};
  }
}

/** Providers whose model list needs no API key. Mirrors `catalog_is_public` natively. */
const PUBLIC_CATALOG_PROVIDERS: readonly AiProvider[] = ["openrouter", "straitly"];

const CATALOG_PRICES_KEY = "threestrands.settings.ai.catalogPrices";
const CATALOG_REFRESHED_AT_KEY = "threestrands.settings.ai.catalogRefreshedAt";

/**
 * Prices listed by providers' model lists, keyed by `aiPriceKey`. Refreshed
 * whenever a list loads and kept on this device only: they are not part of
 * the settings export, which carries nothing a provider can re-supply.
 */
export function readAiCatalogPrices(): Record<string, AiModelPrice> {
  try {
    const saved = JSON.parse(getStorageItem(CATALOG_PRICES_KEY) ?? "null") as Record<string, Partial<AiModelPrice>> | null;
    return saved && typeof saved === "object" ? validPrices(saved) : {};
  } catch {
    return {};
  }
}

/** When each catalog slot was last refreshed, in Unix seconds, keyed by `aiPriceSlot`. */
export function readAiCatalogRefreshedAt(): Record<string, number> {
  try {
    return validRefreshedAt(JSON.parse(getStorageItem(CATALOG_REFRESHED_AT_KEY) ?? "null") as unknown);
  } catch {
    return {};
  }
}

/** The native price tables, as the price commands return them. */
export type AiModelPricesSnapshot = {
  userPrices: Record<string, AiModelPrice>;
  catalogPrices: Record<string, AiModelPrice>;
  catalogRefreshedAt: Record<string, number>;
};

const priceListeners = new Set<() => void>();
let pricesVersion = 0;
let cachedPricesSnapshot: AiPricesSnapshot | null = null;
let cachedPricesKey = "";

/** The reactive price store snapshot `useAiPrices` hands to React. */
export type AiPricesSnapshot = {
  userPrices: Record<string, AiModelPrice>;
  catalogPrices: Record<string, AiModelPrice>;
  effectivePrices: Record<string, AiModelPrice>;
  catalogRefreshedAt: Record<string, number>;
  version: number;
  /** Last native price-sync failure, or null once a write confirms. */
  syncError: string | null;
  /** Bumped on every newly reported sync failure, so identical repeats still re-render. */
  syncErrorSeq: number;
};

let priceSyncError: string | null = null;
let priceSyncErrorSeq = 0;

function notifyAiPriceListeners(): void {
  pricesVersion += 1;
  for (const listener of [...priceListeners]) listener();
}

/** Subscribes to price changes; the listener runs after every local save and native sync. */
export function subscribeAiPrices(listener: () => void): () => void {
  priceListeners.add(listener);
  return () => { priceListeners.delete(listener); };
}

function aiPricesSnapshot(): AiPricesSnapshot {
  const userPrices = readAiPrices();
  const catalogPrices = readAiCatalogPrices();
  const catalogRefreshedAt = readAiCatalogRefreshedAt();
  const key = `${pricesVersion}|${priceSyncErrorSeq}|${priceSyncError ?? ""}|${JSON.stringify(userPrices)}|${JSON.stringify(catalogPrices)}|${JSON.stringify(catalogRefreshedAt)}`;
  if (cachedPricesSnapshot && cachedPricesKey === key) return cachedPricesSnapshot;
  cachedPricesSnapshot = {
    userPrices,
    catalogPrices,
    effectivePrices: { ...catalogPrices, ...userPrices },
    catalogRefreshedAt,
    version: pricesVersion,
    syncError: priceSyncError,
    syncErrorSeq: priceSyncErrorSeq,
  };
  cachedPricesKey = key;
  return cachedPricesSnapshot;
}

/** The current prices, updating whenever they change. The snapshot is
 * referentially stable until the next change, as `useSyncExternalStore`
 * requires. */
export function useAiPrices(): AiPricesSnapshot {
  return useSyncExternalStore(subscribeAiPrices, aiPricesSnapshot);
}

function writeAiPrices(
  userPrices: Record<string, AiModelPrice>,
  catalogPrices: Record<string, AiModelPrice>,
  catalogRefreshedAt: Record<string, number>,
): void {
  try {
    setStorageItem(PRICES_KEY, JSON.stringify(userPrices));
  } catch {
    // Ignored; see readAiFeatures.
  }
  try {
    setStorageItem(CATALOG_PRICES_KEY, JSON.stringify(catalogPrices));
  } catch {
    // Ignored; see readAiFeatures.
  }
  try {
    setStorageItem(CATALOG_REFRESHED_AT_KEY, JSON.stringify(catalogRefreshedAt));
  } catch {
    // Ignored; see readAiFeatures.
  }
}

/**
 * Adopts a native price snapshot as the local store. Returns false without
 * changing anything when the value is not a well-formed snapshot, so a
 * failed or mocked command never wipes local prices.
 */
function isAiPricesSnapshotShape(snapshot: unknown): snapshot is {
  userPrices: Record<string, Partial<AiModelPrice>>;
  catalogPrices: Record<string, Partial<AiModelPrice>>;
  catalogRefreshedAt?: unknown;
} {
  if (!snapshot || typeof snapshot !== "object" || Array.isArray(snapshot)) return false;
  const candidate = snapshot as { userPrices?: unknown; catalogPrices?: unknown };
  const isTable = (value: unknown): value is Record<string, Partial<AiModelPrice>> =>
    !!value && typeof value === "object" && !Array.isArray(value);
  return isTable(candidate.userPrices) && isTable(candidate.catalogPrices);
}

function applyAiPricesSnapshot(snapshot: unknown): boolean {
  if (!isAiPricesSnapshotShape(snapshot)) return false;
  const catalogRefreshedAt = snapshot.catalogRefreshedAt === undefined
    ? readAiCatalogRefreshedAt()
    : validRefreshedAt(snapshot.catalogRefreshedAt);
  writeAiPrices(validPrices(snapshot.userPrices), validPrices(snapshot.catalogPrices), catalogRefreshedAt);
  notifyAiPriceListeners();
  return true;
}

/**
 * Mirrors a price change to native storage through a single serialized queue
 * so native commits always follow JS issue order, and adopts the returned
 * snapshot only when no newer local mutation was issued since it started.
 * The queue never rejects or poisons later writes. User overrides (`reportError`)
 * report failures as `syncError` and run per-key `onFailure` rollback (guarded
 * per key so a newer unrelated edit never suppresses it); background catalog
 * mirrors and startup hydrate are best-effort and never raise a user-price
 * alert. A confirmed current write clears any prior syncError.
 */
let priceMutationSeq = 0;
let priceSyncQueue: Promise<void> = Promise.resolve();
/** Latest `saveAiPrice` mutation seq per price key, for exact rollback. */
const priceKeyMutationSeq = new Map<string, number>();

function enqueueNativePriceSync(
  run: () => Promise<unknown>,
  options: { reportError?: boolean; onFailure?: () => void } = {},
): Promise<void> {
  const seq = priceMutationSeq;
  const reportError = options.reportError === true || options.onFailure !== undefined;
  const fail = (reason: unknown): void => {
    if (!reportError) return;
    priceSyncError = errorMessage(reason);
    priceSyncErrorSeq += 1;
    try {
      options.onFailure?.();
    } catch {
      // Rollback is best-effort; it must not reject the queue.
    }
    try {
      notifyAiPriceListeners();
    } catch {
      // A throwing listener must not reject the queue.
    }
  };
  const next = priceSyncQueue.then(async () => {
    try {
      const snapshot = await run();
      if (!isAiPricesSnapshotShape(snapshot)) {
        fail(new Error("Native price storage returned an unexpected response."));
        return;
      }
      if (seq !== priceMutationSeq) return;
      priceSyncError = null;
      applyAiPricesSnapshot(snapshot);
    } catch (reason) {
      fail(reason);
    }
  });
  priceSyncQueue = next;
  return next;
}

function nativeCustomEndpointId(provider: AiProvider, customEndpointId?: string | null): string | null {
  if (provider !== "custom") return null;
  const id = customEndpointId?.trim() ?? "";
  return id ? id : null;
}

/**
 * Replaces one catalog slot's cached prices with those of a fresh list,
 * stamps the slot's refresh time, notifies subscribers, and mirrors the
 * replacement natively. Replacing the bare `custom` slot never wipes a
 * named endpoint's `custom:<id>:` keys.
 */
export function saveAiCatalogPrices(
  provider: AiProvider,
  models: AiModelInfo[],
  customEndpointId?: string | null,
  refreshedAt?: number,
): void {
  const slot = aiPriceSlot(provider, customEndpointId);
  const kept = Object.fromEntries(Object.entries(readAiCatalogPrices())
    .filter(([key]) => !slotContainsKey(slot, key)));
  const fresh = validPrices(Object.fromEntries(models.flatMap((entry) =>
    entry.price ? [[aiPriceKey(provider, entry.id, customEndpointId), entry.price]] : [])));
  const catalogRefreshedAt = {
    ...readAiCatalogRefreshedAt(),
    [slot]: refreshedAt ?? Math.floor(Date.now() / 1000),
  };
  priceMutationSeq += 1;
  writeAiPrices(readAiPrices(), { ...kept, ...fresh }, catalogRefreshedAt);
  notifyAiPriceListeners();
  if (isTauri()) {
    const args = {
      provider,
      customEndpointId: nativeCustomEndpointId(provider, customEndpointId),
      prices: fresh,
    };
    void enqueueNativePriceSync(() => invoke<unknown>("set_ai_catalog_prices", args));
  }
}

/**
 * The user's own price for a model: the endpoint-scoped entry where one
 * exists, otherwise the legacy bare-custom entry, exactly as natively.
 */
export function readAiUserPrice(
  provider: AiProvider,
  model: string,
  customEndpointId?: string | null,
): AiModelPrice | undefined {
  const userPrices = readAiPrices();
  const scoped = userPrices[aiPriceKey(provider, model, customEndpointId)];
  if (scoped !== undefined) return scoped;
  if (provider === "custom" && nativeCustomEndpointId(provider, customEndpointId) !== null) {
    return userPrices[aiPriceKey(provider, model)];
  }
  return undefined;
}

/** The catalog's price for a model, if its provider's list gave one, with the legacy bare-custom fallback. */
export function catalogAiPrice(
  provider: AiProvider,
  model: string,
  customEndpointId?: string | null,
): AiModelPrice | undefined {
  const catalogPrices = readAiCatalogPrices();
  const scoped = catalogPrices[aiPriceKey(provider, model, customEndpointId)];
  if (scoped !== undefined) return scoped;
  if (provider === "custom" && nativeCustomEndpointId(provider, customEndpointId) !== null) {
    return catalogPrices[aiPriceKey(provider, model)];
  }
  return undefined;
}

/**
 * Prices in force: the user's own where entered, otherwise the catalog's.
 * Requests and usage estimates use this and nothing else.
 */
export function effectiveAiPrices(): Record<string, AiModelPrice> {
  return { ...readAiCatalogPrices(), ...readAiPrices() };
}

/**
 * The price in force for one model, in native resolution order: the user's
 * endpoint-scoped entry, the user's legacy bare-custom entry, the catalog's
 * scoped entry, then the catalog's legacy entry.
 */
export function resolveAiPrice(
  provider: AiProvider,
  model: string,
  customEndpointId?: string | null,
): AiModelPrice | undefined {
  const userPrice = readAiUserPrice(provider, model, customEndpointId);
  if (userPrice !== undefined) return userPrice;
  return catalogAiPrice(provider, model, customEndpointId);
}

/**
 * Saves or, with `null`, clears the price for one provider and model. The
 * local write is synchronous; the returned promise always resolves (never
 * rejects) once the native write settles. On native failure the local entry
 * rolls back to its previous value — unless a newer save already touched the
 * same key — and the failure is reported as `syncError` on the snapshot.
 */
export function saveAiPrice(
  provider: AiProvider,
  model: string,
  price: AiModelPrice | null,
  customEndpointId?: string | null,
): Promise<void> {
  const prices = readAiPrices();
  const key = aiPriceKey(provider, model, customEndpointId);
  const hadPreviousPrice = Object.prototype.hasOwnProperty.call(prices, key);
  const previousPrice = prices[key];
  if (price) prices[key] = price;
  else delete prices[key];
  priceMutationSeq += 1;
  const seq = priceMutationSeq;
  priceKeyMutationSeq.set(key, seq);
  priceSyncError = null;
  try {
    setStorageItem(PRICES_KEY, JSON.stringify(prices));
  } catch {
    // Ignored; see readAiFeatures.
  }
  notifyAiPriceListeners();
  if (!isTauri()) return Promise.resolve();
  const args = {
    provider,
    customEndpointId: nativeCustomEndpointId(provider, customEndpointId),
    model,
    price,
  };
  return enqueueNativePriceSync(() => invoke<unknown>("set_ai_model_price", args), {
    reportError: true,
    onFailure: () => {
      if (priceKeyMutationSeq.get(key) !== seq) return;
      const current = readAiPrices();
      if (hadPreviousPrice && previousPrice !== undefined) current[key] = previousPrice;
      else delete current[key];
      try {
        setStorageItem(PRICES_KEY, JSON.stringify(current));
      } catch {
        // Ignored; see readAiFeatures.
      }
    },
  });
}

/** How long a refreshed catalog stays fresh before the startup refresh runs again. */
export const AI_CATALOG_REFRESH_TTL_SECONDS = 86_400;

/**
 * Reconciles the local price tables with native storage: entries the legacy
 * webview store still holds are imported without clobbering native ones, and
 * the authoritative snapshot replaces the local tables. Outside Tauri this
 * is a no-op.
 */
export async function hydrateAiModelPrices(): Promise<void> {
  if (!isTauri()) return;
  const userPrices = readAiPrices();
  const catalogPrices = readAiCatalogPrices();
  await enqueueNativePriceSync(() => invoke<unknown>("sync_ai_model_prices", {
    userPrices,
    catalogPrices,
  }));
}

const catalogRefreshInFlight = new Map<string, Promise<void>>();

/**
 * Refreshes the active provider's catalog outside Settings when it is a
 * public catalog (OpenRouter, Straitly) or a custom endpoint with a URL.
 * Never contacts providers the user has not selected. A slot is stale when
 * `force` is set, it was never refreshed, or its last refresh is at least
 * {@link AI_CATALOG_REFRESH_TTL_SECONDS} old. Concurrent refreshes of a slot
 * share one fetch, and failures are swallowed so startup never breaks.
 */
export async function refreshAiCatalogPricesIfStale({ force = false }: { force?: boolean } = {}): Promise<void> {
  if (!isTauri()) return;
  const provider = readAiProvider();
  let customEndpointId: string | null = null;
  let endpoint: string | null = null;
  if (provider === "custom") {
    endpoint = resolveActiveCustomEndpointUrl();
    if (!endpoint) return;
    customEndpointId = readAiCustomEndpointId();
  } else if (!PUBLIC_CATALOG_PROVIDERS.includes(provider)) {
    return;
  }
  const now = Math.floor(Date.now() / 1000);
  const slot = aiPriceSlot(provider, customEndpointId);
  const last = readAiCatalogRefreshedAt()[slot];
  if (!force && last !== undefined && now - last < AI_CATALOG_REFRESH_TTL_SECONDS) return;
  const inFlight = catalogRefreshInFlight.get(slot);
  if (inFlight) {
    await inFlight;
    return;
  }
  const job = (async () => {
    try {
      const models = await listAiModels(provider, customEndpointId, endpoint);
      saveAiCatalogPrices(provider, models, customEndpointId);
    } catch {
      // Best-effort background refresh; the cached prices stay in force.
    }
  })();
  catalogRefreshInFlight.set(slot, job);
  void job.finally(() => { catalogRefreshInFlight.delete(slot); });
  await job;
}

const PROVIDER_MODELS_KEY = "threestrands.settings.ai.providerModels";

/** The last models selected for one provider slot; blank means none remembered. */
export type AiProviderModels = { model: string; fastModel: string };

function readProviderModelsTable(): Record<string, AiProviderModels> {
  try {
    const saved = JSON.parse(getStorageItem(PROVIDER_MODELS_KEY) ?? "null") as unknown;
    if (!saved || typeof saved !== "object" || Array.isArray(saved)) return {};
    return Object.fromEntries(Object.entries(saved as Record<string, unknown>).flatMap(([slot, value]) => {
      if (!value || typeof value !== "object") return [];
      const candidate = value as Partial<AiProviderModels>;
      const model = typeof candidate.model === "string" ? candidate.model : "";
      const fastModel = typeof candidate.fastModel === "string" ? candidate.fastModel : "";
      return [[slot, { model, fastModel }]];
    }));
  } catch {
    return {};
  }
}

/**
 * The last models selected for a provider (or custom endpoint), kept on this
 * device only: device-local memory, deliberately absent from the portable
 * settings export.
 */
export function readAiModelsForProvider(
  provider: AiProvider,
  customEndpointId?: string | null,
): AiProviderModels {
  return readProviderModelsTable()[aiProviderKeySlot(provider, customEndpointId)] ?? { model: "", fastModel: "" };
}

/** Remembers the models last selected for a provider (or custom endpoint) on this device. */
export function saveAiModelsForProvider(
  provider: AiProvider,
  model: string,
  fastModel: string,
  customEndpointId?: string | null,
): void {
  const table = readProviderModelsTable();
  table[aiProviderKeySlot(provider, customEndpointId)] = { model, fastModel };
  try {
    setStorageItem(PROVIDER_MODELS_KEY, JSON.stringify(table));
  } catch {
    // Ignored; see readAiModel.
  }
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
  const result: unknown = !provider
    ? await invoke<unknown>("ai_api_key_configured")
    : await invoke<unknown>("ai_api_key_configured", {
      provider,
      customEndpointId: provider === "custom" ? (customEndpointId ?? null) : null,
    });
  if (typeof result !== "boolean") {
    throw new Error("Could not check whether an API key is saved. Unexpected response from the app.");
  }
  return result;
}

export async function listConfiguredAiProviders(
  customEndpointIds: readonly string[] = readAiCustomEndpoints().map((entry) => entry.id),
): Promise<Set<string>> {
  if (!isTauri()) return new Set(demoConfiguredKeys);
  const result = await invoke<unknown>("ai_configured_providers", {
    customEndpointIds: [...customEndpointIds],
  });
  if (!Array.isArray(result) || !result.every((item) => typeof item === "string")) {
    throw new Error("Could not check which API keys are saved. Unexpected response from the app.");
  }
  return new Set(result as string[]);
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
 * and for `custom` without an endpoint URL, whose endpoint offers no known
 * catalog to read. Errors (missing key, offline, rate limit) propagate so
 * the panel can fall back to free text with the reason shown.
 */
export async function listAiModels(
  provider: AiProvider,
  customEndpointId?: string | null,
  endpoint?: string | null,
): Promise<AiModelInfo[]> {
  if (!isTauri() || provider === "none") return [];
  const resolvedEndpoint = endpoint === undefined && provider === "custom"
    ? resolveActiveCustomEndpointUrl() || null
    : endpoint ?? null;
  if (provider === "custom" && !resolvedEndpoint?.trim()) return [];
  const effectiveCustomEndpointId = provider === "custom" && customEndpointId === undefined && endpoint === undefined
    ? readAiCustomEndpointId()
    : customEndpointId;
  const result = await invoke<unknown>("ai_list_models", {
    provider,
    endpoint: resolvedEndpoint?.trim() ? resolvedEndpoint.trim() : null,
    customEndpointId: nativeCustomEndpointId(provider, effectiveCustomEndpointId),
  });
  return Array.isArray(result) ? (result as AiModelInfo[]) : [];
}

/**
 * Whether the settings panel may fetch a provider's catalog. OpenRouter's and
 * Straitly's are public and fetched without the key; the other listed
 * providers need a saved key; a custom endpoint needs its URL (its key is
 * best-effort) and `none` has no catalog. `hasKey` is `null` while the
 * keychain check is still pending, which never permits a keyed fetch.
 */
export function canListAiModels(
  provider: AiProvider,
  hasKey: boolean | null,
  hasEndpoint = false,
): boolean {
  if (provider === "none") return false;
  if (provider === "custom") return hasEndpoint;
  return PUBLIC_CATALOG_PROVIDERS.includes(provider) || hasKey === true;
}
