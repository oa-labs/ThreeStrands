import { act, renderHook, waitFor } from "@testing-library/react";
import { testAiConnection } from "./aiRequests";
import { afterEach, describe, expect, it, vi } from "vitest";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
import { invoke } from "@tauri-apps/api/core";
import { installTauriInternals } from "./test/tauriInternals";
import {
  clearAiApiKey,
  DEFAULT_AI_FEATURES,
  aiAreaEnabled,
  aiAutomaticBriefs,
  withAiArea,
  withAiAutomaticBriefs,
  AI_MODEL_SUGGESTIONS,
  canListAiModels,
  catalogAiPrice,
  readAiCatalogPrices,
  readAiPrices,
  resolveAiPrice,
  saveAiCatalogPrices,
  saveAiCustomEndpointId,
  saveAiCustomEndpoints,
  saveAiPrice,
  isAiApiKeyConfigured,
  listAiModels,
  readAiFeatures,
  readAiProvider,
  readAiRequestConfig,
  AI_MODEL_TIERS,
  AI_CATALOG_REFRESH_TTL_SECONDS,
  aiPriceKey,
  hydrateAiModelPrices,
  readAiCatalogRefreshedAt,
  readAiModelsForProvider,
  readAiUserPrice,
  refreshAiCatalogPricesIfStale,
  saveAiModelsForProvider,
  subscribeAiPrices,
  useAiPrices,
  saveAiEndpoint,
  saveAiFastModel,
  saveAiFeatures,
  saveAiModel,
  saveAiProvider,
  setAiApiKey,
} from "./aiSettings";
import { readExportablePreferences } from "./userPreferences";

describe("AI provider preferences", () => {
  afterEach(() => {
    localStorage.clear();
  });

  it("defaults to no provider and restores a saved choice", () => {
    expect(readAiProvider()).toBe("none");
    saveAiProvider("openai");
    expect(readAiProvider()).toBe("openai");
  });

  it("restores OpenRouter and Fireworks as first-class providers", () => {
    saveAiProvider("openrouter");
    expect(readAiProvider()).toBe("openrouter");
    saveAiProvider("fireworks");
    expect(readAiProvider()).toBe("fireworks");
  });

  it("offers provider-specific model suggestions", () => {
    expect(AI_MODEL_SUGGESTIONS.openai).toEqual(["gpt-4o", "gpt-4o-mini", "gpt-4.1", "gpt-4.1-mini", "o4-mini"]);
    expect(AI_MODEL_SUGGESTIONS.anthropic).toEqual(["claude-sonnet-5", "claude-sonnet-4-6", "claude-haiku-4-5"]);
    expect(AI_MODEL_SUGGESTIONS.openrouter).toEqual(["openai/gpt-4o", "anthropic/claude-sonnet-4.6", "google/gemini-2.5-flash"]);
    expect(AI_MODEL_SUGGESTIONS.custom).toEqual([]);
  });

  it("ignores an invalid stored provider", () => {
    localStorage.setItem("threestrands.settings.ai.provider", "not-a-provider");
    expect(readAiProvider()).toBe("none");
  });

  it("requires a provider before building an AI request", () => {
    expect(() => readAiRequestConfig("summarizing", "summary")).toThrow("Choose an AI provider in AI settings before summarizing.");
  });

  it("falls back to the provider's default model and omits the endpoint for hosted providers", () => {
    saveAiProvider("openai");
    saveAiEndpoint("https://ignored.example.com");
    expect(readAiRequestConfig("summarizing", "summary")).toEqual({ provider: "openai", model: "gpt-4o", endpoint: null, reasoning: "default" });

    saveAiModel("  gpt-4o-mini  ");
    expect(readAiRequestConfig("summarizing", "summary").model).toBe("gpt-4o-mini");
  });

  it("requires both a model and an endpoint for a custom provider", () => {
    saveAiProvider("custom");
    expect(() => readAiRequestConfig("drafting a reply", "replyDraft")).toThrow("Set a model in AI settings before drafting a reply.");

    saveAiModel("local-llama");
    saveAiEndpoint("   ");
    expect(() => readAiRequestConfig("drafting a reply", "replyDraft")).toThrow("Set an endpoint URL in AI settings before drafting a reply.");

    saveAiEndpoint(" http://localhost:8080/v1 ");
    expect(readAiRequestConfig("drafting a reply", "replyDraft")).toEqual({
      provider: "custom",
      model: "local-llama",
      endpoint: "http://localhost:8080/v1",
      reasoning: "default",
    });
  });

  it("returns an empty model list outside Tauri and for providers without a catalog", async () => {
    // The browser preview has no provider to query; the picker falls back to
    // its static suggestions rather than erroring.
    await expect(listAiModels("none")).resolves.toEqual([]);
    await expect(listAiModels("custom")).resolves.toEqual([]);
    await expect(listAiModels("openai")).resolves.toEqual([]);
  });

  it("lists the public catalogs of OpenRouter and Straitly without a key and keyed providers only with one", () => {
    for (const provider of ["openrouter", "straitly"] as const) {
      expect(canListAiModels(provider, null)).toBe(true);
      expect(canListAiModels(provider, false)).toBe(true);
    }
    for (const provider of ["openai", "anthropic", "fireworks"] as const) {
      // `null` is the pending keychain check, which must not trigger a fetch.
      expect(canListAiModels(provider, null)).toBe(false);
      expect(canListAiModels(provider, false)).toBe(false);
      expect(canListAiModels(provider, true)).toBe(true);
    }
    expect(canListAiModels("none", true)).toBe(false);
    expect(canListAiModels("custom", true)).toBe(false);
    // A custom endpoint lists best-effort with a URL and no key.
    expect(canListAiModels("custom", true, true)).toBe(true);
    expect(canListAiModels("custom", false, true)).toBe(true);
    expect(canListAiModels("custom", null, true)).toBe(true);
    expect(canListAiModels("custom", true, false)).toBe(false);
  });

  it("sends reading and copying work to the fast model and reasoning work to the main model", () => {
    expect(AI_MODEL_TIERS).toEqual({
      summary: "fast",
      replyDraft: "fast",
      draftReview: "reasoning",
      contactEnrichment: "fast",
      actionExtraction: "reasoning",
      brief: "reasoning",
      threadChat: "reasoning",
      // Resolving "next week" and stated hours into dates benefits from reasoning.
      findTimes: "reasoning",
      meetingPrep: "reasoning",
      meetingRecap: "reasoning",
      noteCleanup: "fast",
      emailNoteDraft: "fast",
      commitmentVerification: "fast",
    });
    saveAiProvider("fireworks");
    saveAiModel("example/reasoning");
    saveAiFastModel("  example/fast  ");
    const modelFor = (use: keyof typeof AI_MODEL_TIERS) => readAiRequestConfig("testing", use).model;
    expect(["summary", "replyDraft", "contactEnrichment", "noteCleanup", "emailNoteDraft", "commitmentVerification"].map((use) => modelFor(use as keyof typeof AI_MODEL_TIERS)))
      .toEqual(Array(6).fill("example/fast"));
    expect(["actionExtraction", "brief", "threadChat", "draftReview"].map((use) => modelFor(use as keyof typeof AI_MODEL_TIERS)))
      .toEqual(["example/reasoning", "example/reasoning", "example/reasoning", "example/reasoning"]);
  });

  it("turns reasoning off only for fast-tier work running on a configured fast model", () => {
    saveAiProvider("fireworks");
    saveAiModel("example/reasoning");
    const reasoningFor = (use: keyof typeof AI_MODEL_TIERS) => readAiRequestConfig("testing", use).reasoning;
    const fastUses = ["summary", "replyDraft", "contactEnrichment", "noteCleanup", "emailNoteDraft", "commitmentVerification"] as const;
    const reasoningUses = ["actionExtraction", "brief", "threadChat", "draftReview"] as const;

    expect([...fastUses, ...reasoningUses].map(reasoningFor)).toEqual(Array(10).fill("default"));
    saveAiFastModel("example/fast");
    expect(fastUses.map(reasoningFor)).toEqual(Array(6).fill("off"));
    expect(reasoningUses.map(reasoningFor)).toEqual(["default", "default", "default", "default"]);
    saveAiFastModel("  ");
    expect(fastUses.map(reasoningFor)).toEqual(Array(6).fill("default"));
  });

  it("uses the main model for every feature while the fast model is blank", () => {
    saveAiProvider("openai");
    saveAiFastModel("   ");
    expect(readAiRequestConfig("summarizing", "summary").model).toBe("gpt-4o");
    saveAiModel("gpt-4.1-mini");
    expect(readAiRequestConfig("summarizing", "summary").model).toBe("gpt-4.1-mini");
    expect(readAiRequestConfig("getting a brief", "brief").model).toBe("gpt-4.1-mini");
  });

  it("still requires a main model for a custom provider when only the fast model is set", () => {
    saveAiProvider("custom");
    saveAiEndpoint("http://localhost:8080/v1");
    saveAiFastModel("local-fast");
    expect(readAiRequestConfig("summarizing", "summary").model).toBe("local-fast");
    expect(() => readAiRequestConfig("getting a brief", "brief")).toThrow("Set a model in AI settings before getting a brief.");
  });

  it("defaults on-demand features on and automatic briefs off", () => {
    expect(readAiFeatures()).toEqual(DEFAULT_AI_FEATURES);
    expect(DEFAULT_AI_FEATURES).toMatchObject({
      draftAssist: true, summarize: true, actionExtraction: true, threadChat: true, contactEnrichment: true,
      proactiveBriefs: false, proactiveKnownSendersOnly: false, meetingAssistance: false, commitmentVerification: false,
    });
  });

  it("keeps older per-feature settings exactly as saved and shows a partly-on area as on", () => {
    // Summaries without suggestions or chat, from before the areas existed.
    const legacy = {
      draftAssist: false, summarize: true, actionExtraction: false, contactEnrichment: false,
      proactiveBriefs: true, proactiveKnownSendersOnly: true, threadChat: false,
    };
    localStorage.setItem("threestrands.settings.ai.features", JSON.stringify(legacy));
    const features = readAiFeatures();
    expect(features).toEqual({ ...legacy, meetingAssistance: false, commitmentVerification: false });
    expect(aiAreaEnabled(features, "reading")).toBe(true);
    expect(aiAreaEnabled(features, "writing")).toBe(false);
    expect(aiAreaEnabled(features, "meetings")).toBe(false);
    expect(aiAutomaticBriefs(features)).toBe("knownSenders");
    // Switching the area sets every feature in it together.
    expect(withAiArea(features, "reading", true)).toMatchObject({ summarize: true, actionExtraction: true, threadChat: true });
    expect(withAiArea(features, "meetings", true)).toMatchObject({ meetingAssistance: true });
  });

  it("switches an area's flags together and maps the automatic brief choice to its flags", () => {
    const off = withAiArea(DEFAULT_AI_FEATURES, "writing", false);
    expect(off.draftAssist).toBe(false);
    expect(aiAreaEnabled(off, "reading")).toBe(true);
    const known = withAiAutomaticBriefs(DEFAULT_AI_FEATURES, "knownSenders");
    expect(known).toMatchObject({ proactiveBriefs: true, proactiveKnownSendersOnly: true });
    expect(withAiAutomaticBriefs(known, "all")).toMatchObject({ proactiveBriefs: true, proactiveKnownSendersOnly: false });
    expect(withAiArea(known, "reading", false)).toMatchObject({
      summarize: false, actionExtraction: false, threadChat: false, proactiveBriefs: false, proactiveKnownSendersOnly: false,
    });
    saveAiFeatures(withAiArea(DEFAULT_AI_FEATURES, "contacts", false));
    expect(readAiFeatures().contactEnrichment).toBe(false);
  });

  it("keeps contact enrichment disabled when restoring older feature settings",()=>{
    localStorage.setItem("threestrands.settings.ai.features",JSON.stringify({draftAssist:true,summarize:false,actionExtraction:true}));
    expect(readAiFeatures().contactEnrichment).toBe(false);
  });
});

describe("AI API key storage (non-Tauri fallback)", () => {
  afterEach(async () => {
    await clearAiApiKey();
    vi.restoreAllMocks();
    localStorage.clear();
    sessionStorage.clear();
  });

  it("tracks whether a key is configured for the session without writing the key to web storage", async () => {
    const secret = "sk-demo-key-7f3a";
    const setItem = vi.spyOn(Storage.prototype, "setItem");
    expect(await isAiApiKeyConfigured()).toBe(false);
    await setAiApiKey(secret);
    expect(await isAiApiKeyConfigured()).toBe(true);

    const stored = [localStorage, sessionStorage].flatMap((storage) =>
      Array.from({ length: storage.length }, (_, index) => {
        const key = storage.key(index) ?? "";
        return `${key}=${storage.getItem(key) ?? ""}`;
      }));
    expect(stored.some((entry) => entry.includes(secret))).toBe(false);
    expect(setItem.mock.calls.some((args) => args.some((value) => String(value).includes(secret)))).toBe(false);

    await clearAiApiKey();
    expect(await isAiApiKeyConfigured()).toBe(false);
  });

  it("treats a blank key the same as clearing it", async () => {
    await setAiApiKey("sk-demo-key");
    await setAiApiKey("   ");
    expect(await isAiApiKeyConfigured()).toBe(false);
  });

  it("keeps connection testing a no-op in the browser preview", async () => {
    await expect(testAiConnection("openai", "gpt-4o", "")).resolves.toBeUndefined();
  });

  describe("catalog prices", () => {
    const model = (id: string, price?: { inputPerMillion: number; outputPerMillion: number; cacheReadPerMillion?: number; cacheWritePerMillion?: number } | null) => ({ id, label: null, price });

    it("resolves the user's price over the catalog's, and falls back when it is cleared", async () => {
      saveAiCatalogPrices("straitly", [model("a", { inputPerMillion: 3, outputPerMillion: 15 })]);
      expect(resolveAiPrice("straitly", "a")).toEqual({ inputPerMillion: 3, outputPerMillion: 15 });
      await saveAiPrice("straitly", "a", { inputPerMillion: 1, outputPerMillion: 2 });
      expect(resolveAiPrice("straitly", "a")).toEqual({ inputPerMillion: 1, outputPerMillion: 2 });
      expect(catalogAiPrice("straitly", "a")).toEqual({ inputPerMillion: 3, outputPerMillion: 15 });
      await saveAiPrice("straitly", "a", null);
      expect(resolveAiPrice("straitly", "a")).toEqual({ inputPerMillion: 3, outputPerMillion: 15 });
    });

    it("has no price for an unknown model or one the catalog lists without a price", () => {
      saveAiCatalogPrices("openrouter", [model("priced", { inputPerMillion: 1, outputPerMillion: 2 }), model("router", null), model("bare")]);
      expect(resolveAiPrice("openrouter", "router")).toBeUndefined();
      expect(resolveAiPrice("openrouter", "bare")).toBeUndefined();
      expect(resolveAiPrice("openrouter", "missing")).toBeUndefined();
      expect(resolveAiPrice("straitly", "priced")).toBeUndefined();
    });

    it("replaces only the loaded provider's entries when a fresh list arrives", () => {
      saveAiCatalogPrices("openrouter", [model("old", { inputPerMillion: 1, outputPerMillion: 2 })]);
      saveAiCatalogPrices("straitly", [model("keep", { inputPerMillion: 3, outputPerMillion: 4 })]);
      saveAiCatalogPrices("openrouter", [model("new", { inputPerMillion: 5, outputPerMillion: 6 })]);
      expect(readAiCatalogPrices()).toEqual({
        "straitly:keep": { inputPerMillion: 3, outputPerMillion: 4 },
        "openrouter:new": { inputPerMillion: 5, outputPerMillion: 6 },
      });
    });

    it("ignores invalid cached prices and never mixes them into the user's own", () => {
      saveAiCatalogPrices("straitly", [model("bad", { inputPerMillion: -1, outputPerMillion: 2 })]);
      expect(readAiCatalogPrices()).toEqual({});
      saveAiCatalogPrices("straitly", [model("ok", { inputPerMillion: 1, outputPerMillion: 2 })]);
      expect(readAiPrices()).toEqual({});
    });

    it("enforces the native 1,000,000 rate cap without capping refresh timestamps", () => {
      saveAiCatalogPrices("openai", [
        model("over", { inputPerMillion: 1_000_001, outputPerMillion: 2 }),
        model("over-cache", { inputPerMillion: 1, outputPerMillion: 2, cacheReadPerMillion: 1_000_001 }),
        model("edge", { inputPerMillion: 1_000_000, outputPerMillion: 2 }),
      ]);
      expect(catalogAiPrice("openai", "over")).toBeUndefined();
      expect(catalogAiPrice("openai", "over-cache")).toBeUndefined();
      expect(catalogAiPrice("openai", "edge")).toEqual({ inputPerMillion: 1_000_000, outputPerMillion: 2 });
      saveAiCatalogPrices("openrouter", [model("m", { inputPerMillion: 1, outputPerMillion: 2 })], null, 1_800_000_000);
      expect(readAiCatalogRefreshedAt().openrouter).toBe(1_800_000_000);
    });

    it("keeps valid cache rates and drops prices with invalid cache rates", () => {
      saveAiCatalogPrices("anthropic", [
        model("claude", { inputPerMillion: 3, outputPerMillion: 15, cacheReadPerMillion: 0.3, cacheWritePerMillion: 3.75 }),
        model("bad-cache", { inputPerMillion: 1, outputPerMillion: 2, cacheReadPerMillion: -1 }),
      ]);
      expect(catalogAiPrice("anthropic", "claude")).toEqual({ inputPerMillion: 3, outputPerMillion: 15, cacheReadPerMillion: 0.3, cacheWritePerMillion: 3.75 });
      expect(catalogAiPrice("anthropic", "bad-cache")).toBeUndefined();
    });

    it("scopes custom prices by endpoint id with the legacy bare fallback in native order", async () => {
      expect(aiPriceKey("custom", "m", "ep1")).toBe("custom:ep1:m");
      expect(aiPriceKey("custom", "m")).toBe("custom:m");
      expect(aiPriceKey("custom", "m", "  ")).toBe("custom:m");
      expect(aiPriceKey("openai", "m", "ep1")).toBe("openai:m");
      saveAiCatalogPrices("custom", [model("m", { inputPerMillion: 9, outputPerMillion: 9 })], "ep1");
      saveAiCatalogPrices("custom", [model("m", { inputPerMillion: 8, outputPerMillion: 8 })]);
      // The user's legacy bare entry beats the endpoint-scoped catalog entry.
      await saveAiPrice("custom", "m", { inputPerMillion: 7, outputPerMillion: 7 });
      expect(readAiUserPrice("custom", "m", "ep1")).toEqual({ inputPerMillion: 7, outputPerMillion: 7 });
      expect(resolveAiPrice("custom", "m", "ep1")).toEqual({ inputPerMillion: 7, outputPerMillion: 7 });
      expect(catalogAiPrice("custom", "m", "ep1")).toEqual({ inputPerMillion: 9, outputPerMillion: 9 });
      // The endpoint-scoped user entry beats the legacy one.
      await saveAiPrice("custom", "m", { inputPerMillion: 6, outputPerMillion: 6 }, "ep1");
      expect(resolveAiPrice("custom", "m", "ep1")).toEqual({ inputPerMillion: 6, outputPerMillion: 6 });
      expect(resolveAiPrice("custom", "m")).toEqual({ inputPerMillion: 7, outputPerMillion: 7 });
      // Clearing both user entries falls back to the scoped catalog entry.
      await saveAiPrice("custom", "m", null, "ep1");
      await saveAiPrice("custom", "m", null);
      expect(resolveAiPrice("custom", "m", "ep1")).toEqual({ inputPerMillion: 9, outputPerMillion: 9 });
    });

    it("keeps named-endpoint keys when replacing bare custom prices and stores colon model ids", () => {
      saveAiCatalogPrices("custom", [model("model", { inputPerMillion: 1, outputPerMillion: 2 })], "ep1");
      saveAiCatalogPrices("custom", [model("bare", { inputPerMillion: 3, outputPerMillion: 4 })]);
      saveAiCatalogPrices("custom", [model("llama3:8b", { inputPerMillion: 0.5, outputPerMillion: 1.5 })]);
      expect(readAiCatalogPrices()).toEqual({
        "custom:ep1:model": { inputPerMillion: 1, outputPerMillion: 2 },
        "custom:llama3:8b": { inputPerMillion: 0.5, outputPerMillion: 1.5 },
      });
      expect(readAiCatalogRefreshedAt()["custom:ep1"]).toBeTypeOf("number");
      expect(readAiCatalogRefreshedAt().custom).toBeTypeOf("number");
    });

    it("stamps the refreshed slot time when one is given", () => {
      saveAiCatalogPrices("openrouter", [model("m", { inputPerMillion: 1, outputPerMillion: 2 })], null, 123);
      expect(readAiCatalogRefreshedAt()).toEqual({ openrouter: 123 });
    });

    it("notifies subscribers and keeps the hook snapshot referentially stable", async () => {
      const listener = vi.fn();
      const unsubscribe = subscribeAiPrices(listener);
      const { result, rerender } = renderHook(() => useAiPrices());
      const first = result.current;
      rerender();
      expect(result.current).toBe(first);
      await act(async () => { await saveAiPrice("openai", "gpt", { inputPerMillion: 1, outputPerMillion: 2 }); });
      expect(listener).toHaveBeenCalledTimes(1);
      expect(result.current).not.toBe(first);
      expect(result.current.effectivePrices["openai:gpt"]).toEqual({ inputPerMillion: 1, outputPerMillion: 2 });
      const second = result.current;
      rerender();
      expect(result.current).toBe(second);
      unsubscribe();
      await act(async () => { await saveAiPrice("openai", "gpt", null); });
      expect(listener).toHaveBeenCalledTimes(1);
    });

    it("remembers the last models per provider on this device only", () => {
      expect(readAiModelsForProvider("openai")).toEqual({ model: "", fastModel: "" });
      saveAiModelsForProvider("openai", "gpt-4o", "gpt-4o-mini");
      saveAiModelsForProvider("custom", "local", "local-fast", "ep1");
      expect(readAiModelsForProvider("openai")).toEqual({ model: "gpt-4o", fastModel: "gpt-4o-mini" });
      expect(readAiModelsForProvider("custom", "ep1")).toEqual({ model: "local", fastModel: "local-fast" });
      expect(readAiModelsForProvider("custom")).toEqual({ model: "", fastModel: "" });
      expect(readExportablePreferences().aiModel).not.toBe("gpt-4o");
    });

    it("hydrates and refreshes as no-ops outside Tauri", async () => {
      expect(AI_CATALOG_REFRESH_TTL_SECONDS).toBe(86_400);
      await expect(hydrateAiModelPrices()).resolves.toBeUndefined();
      await expect(refreshAiCatalogPricesIfStale()).resolves.toBeUndefined();
      await expect(refreshAiCatalogPricesIfStale({ force: true })).resolves.toBeUndefined();
    });
  });

  describe("native price sync and catalog refresh (Tauri)", () => {
    afterEach(() => {
      vi.mocked(invoke).mockReset();
      delete (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
      localStorage.clear();
    });

    it("hydrates authoritative snapshots from sync_ai_model_prices and ignores malformed responses", async () => {
      installTauriInternals();
      void saveAiPrice("openai", "gpt-4o", { inputPerMillion: 2, outputPerMillion: 8 });
      const invokeMock = vi.mocked(invoke);
      invokeMock.mockResolvedValueOnce({
        userPrices: { "openai:gpt-4o": { inputPerMillion: 5, outputPerMillion: 15 } },
        catalogPrices: { "openrouter:m": { inputPerMillion: 1, outputPerMillion: 2 } },
        catalogRefreshedAt: { openrouter: 999 },
      });

      await hydrateAiModelPrices();
      expect(invokeMock).toHaveBeenCalledWith("sync_ai_model_prices", {
        userPrices: { "openai:gpt-4o": { inputPerMillion: 2, outputPerMillion: 8 } },
        catalogPrices: {},
      });
      expect(readAiPrices()).toEqual({ "openai:gpt-4o": { inputPerMillion: 5, outputPerMillion: 15 } });
      expect(readAiCatalogPrices()).toEqual({ "openrouter:m": { inputPerMillion: 1, outputPerMillion: 2 } });
      expect(readAiCatalogRefreshedAt()).toEqual({ openrouter: 999 });

      invokeMock.mockResolvedValueOnce("not-a-snapshot");
      await hydrateAiModelPrices();
      expect(readAiPrices()).toEqual({ "openai:gpt-4o": { inputPerMillion: 5, outputPerMillion: 15 } });
    });

    it("serializes native price writes and ignores stale snapshots after a newer local edit", async () => {
      installTauriInternals();
      const order: string[] = [];
      let resolveFirst!: (snapshot: unknown) => void;
      vi.mocked(invoke).mockImplementation((command, args) => {
        const model = (args as { model?: string } | undefined)?.model ?? command;
        order.push(`start:${model}`);
        if (model === "first") {
          return new Promise((resolve) => { resolveFirst = resolve; });
        }
        return Promise.resolve({
          userPrices: { "openai:second": { inputPerMillion: 3, outputPerMillion: 6 } },
          catalogPrices: {},
          catalogRefreshedAt: {},
        });
      });

      void saveAiPrice("openai", "first", { inputPerMillion: 1, outputPerMillion: 2 });
      void saveAiPrice("openai", "second", { inputPerMillion: 3, outputPerMillion: 6 });

      await Promise.resolve();
      expect(order).toEqual(["start:first"]);

      resolveFirst({
        userPrices: { "openai:first": { inputPerMillion: 1, outputPerMillion: 2 } },
        catalogPrices: {},
        catalogRefreshedAt: {},
      });
      await new Promise((resolve) => setTimeout(resolve, 0));

      expect(order).toEqual(["start:first", "start:second"]);
      expect(readAiPrices()).toEqual({ "openai:second": { inputPerMillion: 3, outputPerMillion: 6 } });
    });

    it("rolls back a failed native price save to the previous override and reports syncError", async () => {
      installTauriInternals();
      const invokeMock = vi.mocked(invoke);
      invokeMock.mockResolvedValueOnce({
        userPrices: { "openai:gpt-4o": { inputPerMillion: 2, outputPerMillion: 8 } },
        catalogPrices: {},
        catalogRefreshedAt: {},
      });
      await saveAiPrice("openai", "gpt-4o", { inputPerMillion: 2, outputPerMillion: 8 });
      expect(readAiPrices()).toEqual({ "openai:gpt-4o": { inputPerMillion: 2, outputPerMillion: 8 } });

      const listener = vi.fn();
      const unsubscribe = subscribeAiPrices(listener);
      const { result } = renderHook(() => useAiPrices());
      const seqBefore = result.current.syncErrorSeq;

      invokeMock.mockRejectedValueOnce(new Error("keychain locked"));
      await act(async () => {
        await saveAiPrice("openai", "gpt-4o", { inputPerMillion: 5, outputPerMillion: 15 });
      });
      expect(readAiPrices()).toEqual({ "openai:gpt-4o": { inputPerMillion: 2, outputPerMillion: 8 } });
      expect(listener).toHaveBeenCalled();
      expect(result.current.syncError).toBe("keychain locked");
      expect(result.current.syncErrorSeq).toBe(seqBefore + 1);
      unsubscribe();

      // The rolled-back table is what the next startup sync sends natively,
      // so hydrate cannot silently revert a price native never accepted.
      invokeMock.mockResolvedValueOnce({
        userPrices: { "openai:gpt-4o": { inputPerMillion: 2, outputPerMillion: 8 } },
        catalogPrices: {},
        catalogRefreshedAt: {},
      });
      await hydrateAiModelPrices();
      expect(invokeMock).toHaveBeenCalledWith("sync_ai_model_prices", {
        userPrices: { "openai:gpt-4o": { inputPerMillion: 2, outputPerMillion: 8 } },
        catalogPrices: {},
      });
      expect(readAiPrices()).toEqual({ "openai:gpt-4o": { inputPerMillion: 2, outputPerMillion: 8 } });
    });

    it("rolls back a failed native price save to no override when none existed", async () => {
      installTauriInternals();
      vi.mocked(invoke).mockRejectedValueOnce("disk full");
      await expect(saveAiPrice("openai", "gpt-4o", { inputPerMillion: 5, outputPerMillion: 15 })).resolves.toBeUndefined();
      expect(readAiPrices()).toEqual({});
      const { result } = renderHook(() => useAiPrices());
      expect(result.current.syncError).toBe("disk full");
    });

    it("treats a malformed native snapshot as a failed save and rolls back", async () => {
      installTauriInternals();
      vi.mocked(invoke).mockResolvedValueOnce("not-a-snapshot");
      await expect(saveAiPrice("openai", "gpt-4o", { inputPerMillion: 5, outputPerMillion: 15 })).resolves.toBeUndefined();
      expect(readAiPrices()).toEqual({});
      const { result } = renderHook(() => useAiPrices());
      expect(result.current.syncError).not.toBeNull();
      expect(result.current.syncErrorSeq).toBeGreaterThan(0);
    });

    it("rolls back a malformed snapshot even after an unrelated newer edit bumped the mutation sequence", async () => {
      installTauriInternals();
      const invokeMock = vi.mocked(invoke);
      let resolveFirst!: (snapshot: unknown) => void;
      const firstNative = new Promise<unknown>((resolve) => { resolveFirst = resolve; });
      invokeMock.mockImplementationOnce(() => firstNative);
      invokeMock.mockRejectedValueOnce(new Error("second failed"));

      const first = saveAiPrice("openai", "first", { inputPerMillion: 5, outputPerMillion: 10 });
      const second = saveAiPrice("openai", "second", { inputPerMillion: 3, outputPerMillion: 6 });
      expect(readAiPrices()).toEqual({
        "openai:first": { inputPerMillion: 5, outputPerMillion: 10 },
        "openai:second": { inputPerMillion: 3, outputPerMillion: 6 },
      });

      await waitFor(() => expect(invokeMock).toHaveBeenCalledTimes(1));
      resolveFirst("not-a-snapshot");
      await expect(first).resolves.toBeUndefined();
      await expect(second).resolves.toBeUndefined();

      expect(readAiPrices()).toEqual({});
      const { result } = renderHook(() => useAiPrices());
      expect(result.current.syncError).toBe("second failed");
      expect(result.current.syncErrorSeq).toBeGreaterThan(0);
    });

    it("does not roll back a newer same-key edit when the older native write fails", async () => {
      installTauriInternals();
      const invokeMock = vi.mocked(invoke);
      let rejectFirst!: (reason: unknown) => void;
      const firstNative = new Promise<unknown>((_resolve, reject) => { rejectFirst = reject; });
      invokeMock.mockImplementationOnce(() => firstNative);
      invokeMock.mockResolvedValueOnce({
        userPrices: { "openai:gpt-4o": { inputPerMillion: 7, outputPerMillion: 21 } },
        catalogPrices: {},
        catalogRefreshedAt: {},
      });
      const first = saveAiPrice("openai", "gpt-4o", { inputPerMillion: 5, outputPerMillion: 15 });
      const second = saveAiPrice("openai", "gpt-4o", { inputPerMillion: 7, outputPerMillion: 21 });
      expect(readAiPrices()).toEqual({ "openai:gpt-4o": { inputPerMillion: 7, outputPerMillion: 21 } });

      await waitFor(() => expect(invokeMock).toHaveBeenCalledTimes(1));
      rejectFirst(new Error("write failed"));
      await expect(first).resolves.toBeUndefined();
      expect(readAiPrices()).toEqual({ "openai:gpt-4o": { inputPerMillion: 7, outputPerMillion: 21 } });

      await expect(second).resolves.toBeUndefined();
      expect(readAiPrices()).toEqual({ "openai:gpt-4o": { inputPerMillion: 7, outputPerMillion: 21 } });
      const { result } = renderHook(() => useAiPrices());
      expect(result.current.syncError).toBeNull();
    });

    it("keeps later native writes running after a failure and keeps background catalog errors from raising user-price alerts", async () => {
      installTauriInternals();
      const invokeMock = vi.mocked(invoke);
      invokeMock.mockRejectedValueOnce(new Error("first failed"));
      invokeMock.mockResolvedValueOnce({
        userPrices: { "openai:second": { inputPerMillion: 3, outputPerMillion: 6 } },
        catalogPrices: {},
        catalogRefreshedAt: {},
      });
      await expect(saveAiPrice("openai", "first", { inputPerMillion: 1, outputPerMillion: 2 })).resolves.toBeUndefined();
      await expect(saveAiPrice("openai", "second", { inputPerMillion: 3, outputPerMillion: 6 })).resolves.toBeUndefined();
      expect(invokeMock).toHaveBeenCalledWith("set_ai_model_price", expect.objectContaining({ model: "second" }));
      expect(readAiPrices()).toEqual({ "openai:second": { inputPerMillion: 3, outputPerMillion: 6 } });
      expect(renderHook(() => useAiPrices()).result.current.syncError).toBeNull();

      invokeMock.mockRejectedValueOnce(new Error("catalog failed"));
      saveAiCatalogPrices("openrouter", [{ id: "m", label: null, price: { inputPerMillion: 1, outputPerMillion: 2 } }]);
      invokeMock.mockImplementationOnce(async () => ({
        userPrices: readAiPrices(),
        catalogPrices: readAiCatalogPrices(),
        catalogRefreshedAt: readAiCatalogRefreshedAt(),
      }));
      await hydrateAiModelPrices();

      expect(catalogAiPrice("openrouter", "m")).toEqual({ inputPerMillion: 1, outputPerMillion: 2 });
      expect(renderHook(() => useAiPrices()).result.current.syncError).toBeNull();

      invokeMock.mockResolvedValueOnce({
        userPrices: { "openai:second": { inputPerMillion: 3, outputPerMillion: 6 }, "openai:third": { inputPerMillion: 4, outputPerMillion: 8 } },
        catalogPrices: readAiCatalogPrices(),
        catalogRefreshedAt: {},
      });
      await expect(saveAiPrice("openai", "third", { inputPerMillion: 4, outputPerMillion: 8 })).resolves.toBeUndefined();
      expect(invokeMock).toHaveBeenCalledWith("set_ai_model_price", expect.objectContaining({ model: "third" }));
      expect(readAiPrices()["openai:third"]).toEqual({ inputPerMillion: 4, outputPerMillion: 8 });
      expect(renderHook(() => useAiPrices()).result.current.syncError).toBeNull();
    });

    it("refreshes only the active provider with dedup, TTL checks, and error swallowing", async () => {
      installTauriInternals();
      const calls: { command: string; args: unknown }[] = [];
      let failOpenRouter = false;
      vi.mocked(invoke).mockImplementation(async (command, args) => {
        calls.push({ command, args });
        if (command === "ai_list_models") {
          const provider = (args as { provider: string }).provider;
          if (provider === "openrouter" && failOpenRouter) throw new Error("offline");
          if (provider === "custom") return [{ id: "gw/m", label: null, price: { inputPerMillion: 0.5, outputPerMillion: 1.5 } }];
          return [{ id: "or/new", label: null, price: { inputPerMillion: 2, outputPerMillion: 4 } }];
        }
        return {
          userPrices: readAiPrices(),
          catalogPrices: readAiCatalogPrices(),
          catalogRefreshedAt: readAiCatalogRefreshedAt(),
        };
      });

      // Inactive/non-public providers never make network calls, even with force.
      for (const provider of ["none", "openai", "anthropic", "fireworks"] as const) {
        saveAiProvider(provider);
        await refreshAiCatalogPricesIfStale({ force: true });
      }
      expect(calls.filter((c) => c.command === "ai_list_models")).toEqual([]);

      // Fresh OpenRouter slot is skipped; concurrent stale calls deduplicate; force refreshes.
      saveAiProvider("openrouter");
      const now = Math.floor(Date.now() / 1000);
      saveAiCatalogPrices("openrouter", [{ id: "or/m", label: null, price: { inputPerMillion: 1, outputPerMillion: 2 } }], null, now);
      await refreshAiCatalogPricesIfStale();
      expect(calls.filter((c) => c.command === "ai_list_models")).toEqual([]);

      saveAiCatalogPrices("openrouter", [{ id: "or/m", label: null, price: { inputPerMillion: 1, outputPerMillion: 2 } }], null, now - AI_CATALOG_REFRESH_TTL_SECONDS - 1);
      await Promise.all([refreshAiCatalogPricesIfStale(), refreshAiCatalogPricesIfStale()]);
      expect(calls.filter((c) => c.command === "ai_list_models").map((c) => c.args)).toEqual([
        { provider: "openrouter", endpoint: null, customEndpointId: null },
      ]);
      expect(catalogAiPrice("openrouter", "or/new")).toEqual({ inputPerMillion: 2, outputPerMillion: 4 });

      failOpenRouter = true;
      await expect(refreshAiCatalogPricesIfStale({ force: true })).resolves.toBeUndefined();

      // Active custom endpoint fetches with its endpoint URL and scoped id.
      calls.length = 0;
      saveAiProvider("custom");
      saveAiCustomEndpoints([{ id: "gw", name: "Gateway", endpoint: "https://gw.example/v1" }]);
      saveAiCustomEndpointId("gw");
      await refreshAiCatalogPricesIfStale();
      expect(calls.filter((c) => c.command === "ai_list_models").map((c) => c.args)).toEqual([
        { provider: "custom", endpoint: "https://gw.example/v1", customEndpointId: "gw" },
      ]);
      expect(catalogAiPrice("custom", "gw/m", "gw")).toEqual({ inputPerMillion: 0.5, outputPerMillion: 1.5 });
    });

    it("defaults customEndpointId from the active endpoint when listAiModels('custom') omits both args", async () => {
      installTauriInternals();
      saveAiCustomEndpoints([{ id: "local", name: "Local", endpoint: "http://localhost:11434/v1" }]);
      saveAiCustomEndpointId("local");
      vi.mocked(invoke).mockResolvedValueOnce([]);
      await listAiModels("custom");
      expect(invoke).toHaveBeenCalledWith("ai_list_models", {
        provider: "custom",
        endpoint: "http://localhost:11434/v1",
        customEndpointId: "local",
      });
    });
  });
});
