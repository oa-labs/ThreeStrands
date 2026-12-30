import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

import { invoke } from "@tauri-apps/api/core";
import {
  AI_MODEL_PLACEHOLDERS,
  readAiCustomEndpointId,
  readAiCustomEndpoints,
  readAiEndpoint,
  readAiFastModel,
  readAiFeatures,
  readAiModel,
  readAiProvider,
  saveAiCustomEndpointId,
  saveAiCustomEndpoints,
  saveAiEndpoint,
  saveAiProvider,
} from "./aiSettings";
import { AiActivitySettings } from "./AiActivitySettings";
import { AiModelsSettings } from "./AiModelsSettings";
import { AiProvidersSettings } from "./AiProvidersSettings";
import { queuePortablePreferences } from "./syncedPreferences";

describe("AI Providers settings tab", () => {
  beforeEach(() => {
    localStorage.clear();
    vi.clearAllMocks();
    Object.defineProperty(window, "__TAURI_INTERNALS__", { value: {}, configurable: true });
    vi.mocked(invoke).mockImplementation(async (command) => {
      if (command === "ai_configured_providers") return [];
      if (command === "ai_migrate_legacy_api_key") return false;
      return undefined;
    });
  });
  afterEach(cleanup);

  it("connects multiple providers independently with their own API keys", async () => {
    const savedKeys = new Set<string>();
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === "ai_migrate_legacy_api_key") return false;
      if (command === "set_ai_api_key") {
        const { provider, key } = args as { provider: string; key: string };
        if (key) savedKeys.add(provider);
        else savedKeys.delete(provider);
        return undefined;
      }
      if (command === "ai_configured_providers") return [...savedKeys];
      return undefined;
    });

    const onChange = vi.fn();
    render(<AiProvidersSettings onChange={onChange} />);

    // Configure Straitly
    fireEvent.click(screen.getByRole("button", { name: "Configure Straitly" }));
    const straitlyItem = screen.getByText("Straitly").closest("[role='listitem']") as HTMLElement;
    fireEvent.change(within(straitlyItem).getByLabelText("API Key"), { target: { value: "straitly-secret" } });
    fireEvent.click(within(straitlyItem).getByRole("button", { name: "Save Key" }));
    await waitFor(() => expect(within(straitlyItem).getByRole("status")).toHaveTextContent("API key saved"));

    // Configure OpenRouter alongside Straitly
    fireEvent.click(screen.getByRole("button", { name: "Configure OpenRouter" }));
    const openRouterItem = screen.getByText("OpenRouter").closest("[role='listitem']") as HTMLElement;
    fireEvent.change(within(openRouterItem).getByLabelText("API Key"), { target: { value: "or-secret" } });
    fireEvent.click(within(openRouterItem).getByRole("button", { name: "Save Key" }));
    await waitFor(() => expect(within(openRouterItem).getByRole("status")).toHaveTextContent("API key saved"));

    // Both stay saved simultaneously; the first saved provider is activated automatically.
    expect(within(straitlyItem).getByRole("status")).toHaveTextContent("API key saved");
    expect(within(openRouterItem).getByRole("status")).toHaveTextContent("API key saved");
    expect(readAiProvider()).toBe("straitly");
    expect(onChange).toHaveBeenCalledTimes(2);
  });

  it("activates the first saved custom endpoint without an API key and preserves an active provider", async () => {
    const savedKeys = new Set<string>();
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === "ai_migrate_legacy_api_key") return false;
      if (command === "set_ai_api_key") {
        const { provider, customEndpointId, key } = args as { provider: string; customEndpointId?: string | null; key: string };
        const slot = customEndpointId ? `${provider}:${customEndpointId}` : provider;
        if (key) savedKeys.add(slot);
        else savedKeys.delete(slot);
        return undefined;
      }
      if (command === "ai_configured_providers") return [...savedKeys];
      return undefined;
    });

    render(<AiProvidersSettings />);
    fireEvent.click(screen.getByRole("button", { name: "Add Custom Endpoint" }));
    const form = screen.getByRole("region", { name: "Add custom endpoint" });
    fireEvent.change(within(form).getByLabelText("Name"), { target: { value: "Local Ollama" } });
    fireEvent.change(within(form).getByLabelText("Endpoint URL"), { target: { value: "http://localhost:11434/v1" } });
    fireEvent.click(within(form).getByRole("button", { name: "Save Endpoint" }));

    await waitFor(() => expect(readAiProvider()).toBe("custom"));
    expect(readAiCustomEndpointId()).toBe("local-ollama");
    expect(readAiEndpoint()).toBe("http://localhost:11434/v1");
  });

  it("reflects connection test failures and successes in the provider header status", async () => {
    const savedKeys = new Set<string>(["fireworks", "straitly"]);
    let fireworksShouldFail = true;
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === "ai_migrate_legacy_api_key") return false;
      if (command === "ai_configured_providers") return [...savedKeys];
      if (command === "set_ai_api_key") {
        const { provider, key } = args as { provider: string; key: string };
        if (key) savedKeys.add(provider);
        else savedKeys.delete(provider);
        return undefined;
      }
      if (command === "ai_test_connection") {
        const { provider } = (args as { config: { provider: string } }).config;
        if (provider === "fireworks" && fireworksShouldFail) {
          throw new Error("AI provider returned 404 Not Found");
        }
        return undefined;
      }
      return undefined;
    });

    render(<AiProvidersSettings />);

    const fireworksItem = screen.getByText("Fireworks").closest("[role='listitem']") as HTMLElement;
    const straitlyItem = screen.getByText("Straitly").closest("[role='listitem']") as HTMLElement;
    await waitFor(() => expect(within(fireworksItem).getByRole("status")).toHaveTextContent("API key saved"));
    expect(within(straitlyItem).getByRole("status")).toHaveTextContent("API key saved");

    // Failed connection test replaces the neutral saved state with Connection failed
    fireEvent.click(screen.getByRole("button", { name: "Manage Fireworks" }));
    fireEvent.click(within(fireworksItem).getByRole("button", { name: "Test Connection" }));
    await waitFor(() => expect(within(fireworksItem).getByRole("status")).toHaveTextContent("Connection failed"));
    expect(within(fireworksItem).getByRole("alert")).toHaveTextContent("AI provider returned 404 Not Found");

    // Verifying another provider keeps Fireworks's failed status intact
    fireEvent.click(screen.getByRole("button", { name: "Manage Straitly" }));
    fireEvent.click(within(straitlyItem).getByRole("button", { name: "Test Connection" }));
    await waitFor(() => expect(within(straitlyItem).getByRole("status")).toHaveTextContent("Connection verified"));
    expect(within(fireworksItem).getByRole("status")).toHaveTextContent("Connection failed");

    // Saving a new key clears the failed status back to API key saved until re-tested
    fireEvent.click(screen.getByRole("button", { name: "Manage Fireworks" }));
    fireEvent.change(within(fireworksItem).getByLabelText("API Key"), { target: { value: "fw-new-key" } });
    fireEvent.click(within(fireworksItem).getByRole("button", { name: "Save Key" }));
    await waitFor(() => expect(within(fireworksItem).getByRole("status")).toHaveTextContent("API key saved"));
    expect(within(fireworksItem).queryByRole("alert")).not.toBeInTheDocument();

    // Re-testing with a working key marks it verified
    fireworksShouldFail = false;
    fireEvent.click(within(fireworksItem).getByRole("button", { name: "Test Connection" }));
    await waitFor(() => expect(within(fireworksItem).getByRole("status")).toHaveTextContent("Connection verified"));

    // Keyed-catalog providers (Fireworks) test without a chat model ID, while
    // public-catalog providers (Straitly) pass a model ID.
    const testCalls = vi.mocked(invoke).mock.calls
      .filter(([command]) => command === "ai_test_connection")
      .map(([, args]) => (args as { config: { provider: string; model: string | null } }).config);
    expect(testCalls).toContainEqual(expect.objectContaining({ provider: "fireworks", model: null }));
    expect(testCalls).toContainEqual(expect.objectContaining({ provider: "straitly", model: AI_MODEL_PLACEHOLDERS.straitly }));
  });

  it("supports adding and removing multiple custom endpoints", async () => {
    const savedKeys = new Set<string>();
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === "ai_migrate_legacy_api_key") return false;
      if (command === "set_ai_api_key") {
        const { provider, customEndpointId, key } = args as { provider: string; customEndpointId?: string | null; key: string };
        const slot = customEndpointId ? `${provider}:${customEndpointId}` : provider;
        if (key) savedKeys.add(slot);
        else savedKeys.delete(slot);
        return undefined;
      }
      if (command === "ai_configured_providers") return [...savedKeys];
      return undefined;
    });

    render(<AiProvidersSettings onChange={queuePortablePreferences} />);

    // Add first custom endpoint
    fireEvent.click(screen.getByRole("button", { name: "Add Custom Endpoint" }));
    const form = screen.getByRole("region", { name: "Add custom endpoint" });
    fireEvent.change(within(form).getByLabelText("Name"), { target: { value: "Local Ollama" } });
    fireEvent.change(within(form).getByLabelText("Endpoint URL"), { target: { value: "http://localhost:11434/v1" } });
    fireEvent.change(within(form).getByLabelText("API Key"), { target: { value: "ollama-key" } });
    fireEvent.click(within(form).getByRole("button", { name: "Save Endpoint" }));

    await waitFor(() => expect(screen.getByText("Local Ollama")).toBeInTheDocument());

    // Add second custom endpoint
    fireEvent.click(screen.getByRole("button", { name: "Add Custom Endpoint" }));
    const form2 = screen.getByRole("region", { name: "Add custom endpoint" });
    fireEvent.change(within(form2).getByLabelText("Name"), { target: { value: "Company Gateway" } });
    fireEvent.change(within(form2).getByLabelText("Endpoint URL"), { target: { value: "https://llm.corp.example/v1" } });
    fireEvent.click(within(form2).getByRole("button", { name: "Save Endpoint" }));

    await waitFor(() => expect(screen.getByText("Company Gateway")).toBeInTheDocument());
    expect(readAiCustomEndpoints()).toEqual([
      { id: "local-ollama", name: "Local Ollama", endpoint: "http://localhost:11434/v1" },
      { id: "company-gateway", name: "Company Gateway", endpoint: "https://llm.corp.example/v1" },
    ]);

    // Remove the first custom endpoint
    fireEvent.click(screen.getByRole("button", { name: "Manage Local Ollama" }));
    fireEvent.click(screen.getByRole("button", { name: "Remove Endpoint" }));
    await waitFor(() => expect(screen.queryByText("Local Ollama")).not.toBeInTheDocument());
    expect(readAiCustomEndpoints()).toEqual([
      { id: "company-gateway", name: "Company Gateway", endpoint: "https://llm.corp.example/v1" },
    ]);
  });

  it("shows an error instead of Not configured when the configured-providers check fails initially", async () => {
    vi.mocked(invoke).mockImplementation(async (command) => {
      if (command === "ai_migrate_legacy_api_key") return false;
      if (command === "ai_configured_providers") throw new Error("Could not access the macOS Keychain. Unlock your login keychain");
      return undefined;
    });
    render(<AiProvidersSettings />);
    expect(await screen.findByRole("alert")).toHaveTextContent("Could not access the macOS Keychain. Unlock your login keychain");
    expect(screen.queryAllByText("Not configured")).toHaveLength(0);
  });

  it("keeps a known configured slot when the refresh after a save fails, without blaming the save", async () => {
    const savedKeys = new Set<string>(["straitly"]);
    let failConfigured = false;
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === "ai_migrate_legacy_api_key") return false;
      if (command === "set_ai_api_key") {
        const { provider, key } = args as { provider: string; key: string };
        if (key) savedKeys.add(provider);
        return undefined;
      }
      if (command === "ai_configured_providers") {
        if (failConfigured) throw new Error("Could not access the macOS Keychain. Unlock your login keychain");
        return [...savedKeys];
      }
      return undefined;
    });
    render(<AiProvidersSettings />);
    const straitlyItem = screen.getByText("Straitly").closest("[role='listitem']") as HTMLElement;
    await waitFor(() => expect(within(straitlyItem).getByRole("status")).toHaveTextContent("API key saved"));

    fireEvent.click(screen.getByRole("button", { name: "Manage Straitly" }));
    fireEvent.change(within(straitlyItem).getByLabelText("API Key"), { target: { value: "straitly-secret" } });
    failConfigured = true;
    fireEvent.click(within(straitlyItem).getByRole("button", { name: "Save Key" }));

    await waitFor(() => expect(screen.getByRole("alert")).toHaveTextContent("Unlock your login keychain"));
    expect(within(straitlyItem).getByRole("status")).toHaveTextContent("API key saved");
    expect(within(straitlyItem).queryByRole("alert")).not.toBeInTheDocument();
  });
});

describe("AI Settings & Models tab", () => {
  beforeEach(() => {
    localStorage.clear();
    vi.clearAllMocks();
    Object.defineProperty(window, "__TAURI_INTERNALS__", { value: {}, configurable: true });
    vi.mocked(invoke).mockImplementation(async (command) => {
      if (command === "ai_request_snapshot") {
        return { policy: { dailyBudgetUsd: null }, day: "", chargedUsd: 0, active: [], records: [], maxConcurrent: 2, maxPending: 8 };
      }
      return false;
    });
    saveAiProvider("openai");
  });
  afterEach(cleanup);

  it("saves the latest flags before queueing them for sync", async () => {
    render(<AiModelsSettings onChange={queuePortablePreferences} />);
    expect(screen.queryByRole("textbox", { name: "About You" })).not.toBeInTheDocument();

    act(() => {
      fireEvent.click(screen.getByRole("checkbox", { name: "Writing" }));
      fireEvent.click(screen.getByRole("checkbox", { name: "Contacts" }));
    });

    await waitFor(() => expect(vi.mocked(invoke).mock.calls
      .filter(([command]) => command === "update_synced_preferences")).toHaveLength(2));
    const queued = vi.mocked(invoke).mock.calls
      .filter(([command]) => command === "update_synced_preferences");
    expect(queued).toHaveLength(2);
    const secondQueued = queued[1];
    if (!secondQueued) throw new Error("expected second queued preferences call");
    expect(secondQueued[1]).toEqual({
      preferences: expect.objectContaining({
        aiFeatures: expect.objectContaining({ draftAssist: false, contactEnrichment: false }),
      }),
    });
    expect(readAiFeatures()).toMatchObject({ draftAssist: false, contactEnrichment: false });
  });

  it("queues every model edit and custom endpoint selection for sync", async () => {
    saveAiCustomEndpoints([
      { id: "local-ollama", name: "Local Ollama", endpoint: "https://api.example.com/v1" },
    ]);
    render(<AiModelsSettings onChange={queuePortablePreferences} />);

    fireEvent.change(screen.getByRole("combobox", { name: "Provider" }), { target: { value: "custom:local-ollama" } });
    expect(readAiProvider()).toBe("custom");
    expect(readAiCustomEndpointId()).toBe("local-ollama");
    expect(readAiEndpoint()).toBe("https://api.example.com/v1");

    const fast = screen.getByRole("combobox", { name: "Fast model" });
    const reasoning = screen.getByRole("combobox", { name: "Reasoning model" });
    fireEvent.change(fast, { target: { value: "example/fast" } });
    fireEvent.blur(fast);
    fireEvent.change(reasoning, { target: { value: "example/reasoning" } });
    fireEvent.blur(reasoning);

    await waitFor(() => expect(vi.mocked(invoke).mock.calls
      .filter(([command]) => command === "update_synced_preferences")).toHaveLength(3));
    const queued = vi.mocked(invoke).mock.calls
      .filter(([command]) => command === "update_synced_preferences");
    const thirdQueued = queued[2];
    if (!thirdQueued) throw new Error("expected third queued preferences call");
    expect(thirdQueued[1]).toEqual({
      preferences: expect.objectContaining({
        aiProvider: "custom",
        aiCustomEndpointId: "local-ollama",
        aiFastModel: "example/fast",
        aiModel: "example/reasoning",
        aiEndpoint: "https://api.example.com/v1",
      }),
    });
  });

  function mockCatalog(
    configuredProviders: Record<string, boolean>,
    lists: Record<string, unknown> = {},
  ) {
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === "ai_request_snapshot") {
        return { policy: { dailyBudgetUsd: null }, day: "", chargedUsd: 0, active: [], records: [], maxConcurrent: 2, maxPending: 8 };
      }
      if (command === "ai_api_key_configured") {
        const provider = (args as { provider?: string } | undefined)?.provider ?? "openai";
        return configuredProviders[provider] ?? false;
      }
      if (command === "ai_list_models") {
        const provider = (args as { provider: string }).provider;
        return lists[provider] ?? [];
      }
      return false;
    });
  }
  const listCalls = () => vi.mocked(invoke).mock.calls
    .filter(([command]) => command === "ai_list_models")
    .map(([, args]) => (args as { provider: string }).provider);

  it("loads the saved provider's models once, after the key check answers", async () => {
    mockCatalog({ openai: true }, { openai: [{ id: "gpt-4.1", label: null }] });
    render(<AiModelsSettings />);

    await waitFor(() => expect(listCalls()).toEqual(["openai"]));
    await act(async () => {});
    expect(listCalls()).toEqual(["openai"]);
  });

  it("checks the newly selected provider's own key before loading its catalog", async () => {
    mockCatalog({ openai: true, anthropic: false, openrouter: false });
    render(<AiModelsSettings />);
    await waitFor(() => expect(listCalls()).toEqual(["openai"]));
    const providerSelect = screen.getByRole("combobox", { name: "Provider" });

    // Anthropic has no key saved, so its catalog is not fetched.
    fireEvent.change(providerSelect, { target: { value: "anthropic" } });
    await act(async () => {});
    expect(listCalls()).toEqual(["openai"]);

    // OpenRouter's catalog is public and fetched without a key.
    fireEvent.change(providerSelect, { target: { value: "openrouter" } });
    await waitFor(() => expect(listCalls()).toEqual(["openai", "openrouter"]));
  });

  it("ignores a model list that arrives after the user switched providers", async () => {
    saveAiProvider("openrouter");
    let resolveOpenRouter: (models: unknown) => void = () => {};
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === "ai_request_snapshot") {
        return { policy: { dailyBudgetUsd: null }, day: "", chargedUsd: 0, active: [], records: [], maxConcurrent: 2, maxPending: 8 };
      }
      if (command === "ai_api_key_configured") return true;
      if (command === "ai_list_models") {
        const provider = (args as { provider: string }).provider;
        if (provider === "openrouter") return new Promise((resolve) => { resolveOpenRouter = resolve; });
        return [{ id: "gpt-4o", label: null }, { id: "gpt-4.1", label: null }];
      }
      return false;
    });
    render(<AiModelsSettings />);
    await waitFor(() => expect(listCalls()).toEqual(["openrouter"]));

    fireEvent.change(screen.getByRole("combobox", { name: "Provider" }), { target: { value: "openai" } });
    await waitFor(() => expect(listCalls()).toEqual(["openrouter", "openai"]));
    await act(async () => resolveOpenRouter([{ id: "openai/gpt-4o", label: null }]));

    // The restored explicit default (gpt-4o) filters the list; clearing the
    // field shows the whole current catalog.
    fireEvent.change(screen.getByRole("combobox", { name: "Reasoning model" }), { target: { value: "" } });
    const options = screen.getAllByRole("option").map((option) => option.textContent);
    expect(options).toContain("gpt-4.1");
    expect(options).not.toContain("openai/gpt-4o");
  });

  it("loads a custom endpoint catalog best-effort and refreshes it on demand", async () => {
    saveAiCustomEndpoints([{ id: "gw", name: "Gateway", endpoint: "https://gw.example/v1" }]);
    saveAiProvider("custom");
    saveAiCustomEndpointId("gw");
    saveAiEndpoint("https://gw.example/v1");
    mockCatalog({ custom: true }, {
      custom: [{ id: "gw-model", label: null, price: { inputPerMillion: 1, outputPerMillion: 2 } }],
    });
    render(<AiModelsSettings />);
    await waitFor(() => expect(listCalls()).toEqual(["custom"]));

    const refresh = await screen.findByRole("button", { name: "Refresh Model List" });
    expect(refresh).toBeEnabled();
    fireEvent.focus(screen.getByRole("combobox", { name: "Reasoning model" }));
    const optionTexts = screen.getAllByRole("option").map((option) => option.textContent ?? "");
    expect(optionTexts.some((text) => text.includes("gw-model"))).toBe(true);
    expect(optionTexts.some((text) => text.includes("$1 / $2 per 1M"))).toBe(true);

    fireEvent.click(refresh);
    await waitFor(() => expect(listCalls()).toEqual(["custom", "custom"]));
  });

  it("keeps automatic custom catalog failures quiet until a manual refresh", async () => {
    saveAiCustomEndpoints([{ id: "gw", name: "Gateway", endpoint: "https://gw.example/v1" }]);
    saveAiProvider("custom");
    saveAiCustomEndpointId("gw");
    saveAiEndpoint("https://gw.example/v1");
    vi.mocked(invoke).mockImplementation(async (command) => {
      if (command === "ai_request_snapshot") {
        return { policy: { dailyBudgetUsd: null }, day: "", chargedUsd: 0, active: [], records: [], maxConcurrent: 2, maxPending: 8 };
      }
      if (command === "ai_api_key_configured") return true;
      if (command === "ai_list_models") throw new Error("offline");
      return false;
    });
    render(<AiModelsSettings />);
    await waitFor(() => expect(listCalls()).toEqual(["custom"]));
    await act(async () => {});
    expect(screen.queryByText(/Couldn’t load the model list/)).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Refresh Model List" }));
    expect(await screen.findByText(/Couldn’t load the model list \(offline\)/)).toBeInTheDocument();
  });

  it("clears the previous custom endpoint's models immediately when switching endpoints", async () => {
    saveAiCustomEndpoints([
      { id: "ep-a", name: "Endpoint A", endpoint: "https://a.example/v1" },
      { id: "ep-b", name: "Endpoint B", endpoint: "https://b.example/v1" },
    ]);
    saveAiProvider("custom");
    saveAiCustomEndpointId("ep-a");
    saveAiEndpoint("https://a.example/v1");
    let resolveB: (models: unknown) => void = () => {};
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === "ai_request_snapshot") {
        return { policy: { dailyBudgetUsd: null }, day: "", chargedUsd: 0, active: [], records: [], maxConcurrent: 2, maxPending: 8 };
      }
      if (command === "ai_api_key_configured") return true;
      if (command === "ai_list_models") {
        const id = (args as { customEndpointId?: string | null }).customEndpointId;
        if (id === "ep-a") return [{ id: "model-from-a", label: null, price: { inputPerMillion: 1, outputPerMillion: 2 } }];
        return new Promise((resolve) => { resolveB = resolve; });
      }
      return false;
    });
    render(<AiModelsSettings />);
    const reasoning = screen.getByRole("combobox", { name: "Reasoning model" });
    await waitFor(() => expect(listCalls()).toEqual(["custom"]));
    fireEvent.focus(reasoning);
    expect(await screen.findByRole("option", { name: /model-from-a/ })).toBeInTheDocument();

    fireEvent.change(screen.getByRole("combobox", { name: "Provider" }), { target: { value: "custom:ep-b" } });
    fireEvent.focus(reasoning);
    expect(screen.queryByRole("option", { name: /model-from-a/ })).not.toBeInTheDocument();

    await waitFor(() => expect(listCalls()).toEqual(["custom", "custom"]));
    await act(async () => resolveB([{ id: "model-from-b", label: null }]));
    fireEvent.focus(reasoning);
    expect(await screen.findByRole("option", { name: /model-from-b/ })).toBeInTheDocument();
  });

  it("shows reasoning model, fast model, daily budget, and model prices on Settings & Models", async () => {
    const onOpenProviders = vi.fn();
    render(<AiModelsSettings onOpenProvidersSettings={onOpenProviders} />);
    for (const name of ["Default Provider & Models", "Show AI In", "Automatic Briefs", "Request Controls"]) {
      expect(screen.getByRole("heading", { name })).toBeInTheDocument();
    }
    const fast = screen.getByRole("combobox", { name: "Fast model" });
    expect(fast).toHaveValue("");
    expect(fast).toHaveAttribute("placeholder", "Same as reasoning model");

    const reasoning = screen.getByRole("combobox", { name: "Reasoning model" });
    fireEvent.change(reasoning, { target: { value: "example/reasoning" } });
    fireEvent.blur(reasoning);
    fireEvent.change(fast, { target: { value: "example/fast" } });
    fireEvent.blur(fast);

    expect(readAiModel()).toBe("example/reasoning");
    expect(readAiFastModel()).toBe("example/fast");
    expect(screen.getByRole("group", { name: "Prices for example/fast" })).toBeInTheDocument();
    expect(screen.getByRole("group", { name: "Prices for example/reasoning" })).toBeInTheDocument();
    expect(screen.getByLabelText("Daily AI Budget (USD)")).toBeInTheDocument();
    // Usage totals and Recent Calls live on the Activity tab, not Settings & Models.
    expect(screen.queryByRole("heading", { name: "Usage" })).not.toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Recent Calls" })).not.toBeInTheDocument();

    // Missing key note links back to Providers tab.
    fireEvent.click(await screen.findByRole("button", { name: "Manage Providers" }));
    expect(onOpenProviders).toHaveBeenCalledOnce();
  });

  it("remembers models per provider and restores the explicit default on a new provider", () => {
    render(<AiModelsSettings onChange={queuePortablePreferences} />);
    const setModel = (name: string, value: string) => {
      const field = screen.getByRole("combobox", { name });
      fireEvent.change(field, { target: { value } });
      fireEvent.blur(field);
    };
    setModel("Reasoning model", "gpt-4.1");
    setModel("Fast model", "gpt-4.1-mini");
    expect(readAiModel()).toBe("gpt-4.1");
    expect(readAiFastModel()).toBe("gpt-4.1-mini");

    fireEvent.change(screen.getByRole("combobox", { name: "Provider" }), { target: { value: "anthropic" } });
    expect(readAiModel()).toBe(AI_MODEL_PLACEHOLDERS.anthropic);
    expect(readAiFastModel()).toBe("");
    const reasoning = screen.getByRole("combobox", { name: "Reasoning model" });
    expect(reasoning).toHaveValue(AI_MODEL_PLACEHOLDERS.anthropic);
    expect(reasoning).toHaveAttribute("placeholder", AI_MODEL_PLACEHOLDERS.anthropic);

    setModel("Reasoning model", "claude-example");
    setModel("Fast model", "claude-fast");

    fireEvent.change(screen.getByRole("combobox", { name: "Provider" }), { target: { value: "openai" } });
    expect(readAiModel()).toBe("gpt-4.1");
    expect(readAiFastModel()).toBe("gpt-4.1-mini");
    expect(screen.getByRole("combobox", { name: "Reasoning model" })).toHaveValue("gpt-4.1");
    expect(screen.getByRole("combobox", { name: "Fast model" })).toHaveValue("gpt-4.1-mini");

    fireEvent.change(screen.getByRole("combobox", { name: "Provider" }), { target: { value: "anthropic" } });
    expect(readAiModel()).toBe("claude-example");
    expect(readAiFastModel()).toBe("claude-fast");

    fireEvent.change(screen.getByRole("combobox", { name: "Provider" }), { target: { value: "anthropic" } });
    expect(readAiModel()).toBe("claude-example");
  });

  it("names the fallback when the reasoning model is cleared on a built-in provider", () => {
    render(<AiModelsSettings />);
    const reasoning = screen.getByRole("combobox", { name: "Reasoning model" });
    expect(reasoning).toHaveValue(AI_MODEL_PLACEHOLDERS.openai);
    fireEvent.change(reasoning, { target: { value: "" } });
    fireEvent.blur(reasoning);
    expect(screen.getByText(/falls back to gpt-4o when this field is blank/)).toBeInTheDocument();
  });

  it("offers every on-demand area once a provider is chosen, and keeps automatic briefs off", () => {
    render(<AiModelsSettings />);
    for (const name of ["Reading", "Writing", "Contacts"]) {
      expect(screen.getByRole("checkbox", { name })).toBeChecked();
    }
    expect(screen.getByRole("radio", { name: "Never" })).toBeChecked();
    expect(readAiFeatures()).toMatchObject({ proactiveBriefs: false, proactiveKnownSendersOnly: false });
  });

  it("turns the whole Reading area off together and saves automatic briefs as one choice", () => {
    render(<AiModelsSettings />);
    const group = screen.getByRole("radiogroup", { name: "Automatic briefs" });
    expect(group).toHaveAccessibleDescription();

    fireEvent.click(screen.getByRole("radio", { name: "People I’ve Emailed" }));
    expect(readAiFeatures()).toMatchObject({ proactiveBriefs: true, proactiveKnownSendersOnly: true });
    fireEvent.click(screen.getByRole("radio", { name: "All Conversations" }));
    expect(readAiFeatures()).toMatchObject({ proactiveBriefs: true, proactiveKnownSendersOnly: false });

    fireEvent.click(screen.getByRole("checkbox", { name: "Reading" }));
    expect(screen.getByRole("radio", { name: "Never" })).toBeChecked();
    expect(screen.getByRole("radio", { name: "All Conversations" })).toBeDisabled();
    expect(readAiFeatures()).toMatchObject({ summarize: false, actionExtraction: false, threadChat: false, proactiveBriefs: false, proactiveKnownSendersOnly: false });
  });

  it("toggles commitment verification off by default with an accessible description", () => {
    render(<AiModelsSettings />);
    const toggle = screen.getByRole("checkbox", { name: "Verify commitments with AI" });
    expect(toggle).not.toBeChecked();
    expect(toggle).toHaveAccessibleDescription();
    expect(readAiFeatures().commitmentVerification).toBe(false);

    fireEvent.click(toggle);
    expect(toggle).toBeChecked();
    expect(readAiFeatures().commitmentVerification).toBe(true);
  });

  it("shows an error with Retry instead of a missing key when the key check fails", async () => {
    let configured: boolean | Error = new Error("Could not access the macOS Keychain. Unlock your login keychain");
    vi.mocked(invoke).mockImplementation(async (command) => {
      if (command === "ai_request_snapshot") {
        return { policy: { dailyBudgetUsd: null }, day: "", chargedUsd: 0, active: [], records: [], maxConcurrent: 2, maxPending: 8 };
      }
      if (command === "ai_api_key_configured") {
        if (configured instanceof Error) throw configured;
        return configured;
      }
      if (command === "ai_list_models") return [];
      return false;
    });
    render(<AiModelsSettings onOpenProvidersSettings={vi.fn()} />);
    expect(await screen.findByRole("alert")).toHaveTextContent("Couldn’t check whether an API key is saved for OpenAI");
    expect(screen.getByRole("alert")).toHaveTextContent("Unlock your login keychain");
    expect(screen.queryByText(/No API key saved/)).not.toBeInTheDocument();
    expect(screen.queryByText(/Save an API key in Providers/)).not.toBeInTheDocument();

    configured = false;
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByText(/No API key saved for OpenAI/)).toBeInTheDocument();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("loads models after Retry recovers a failed key check to a saved key", async () => {
    let failConfigured = true;
    vi.mocked(invoke).mockImplementation(async (command) => {
      if (command === "ai_request_snapshot") {
        return { policy: { dailyBudgetUsd: null }, day: "", chargedUsd: 0, active: [], records: [], maxConcurrent: 2, maxPending: 8 };
      }
      if (command === "ai_api_key_configured") {
        if (failConfigured) throw new Error("Could not access the macOS Keychain. Unlock your login keychain");
        return true;
      }
      if (command === "ai_list_models") return [{ id: "gpt-4.1", label: null }];
      return false;
    });
    render(<AiModelsSettings />);
    expect(await screen.findByRole("alert")).toHaveTextContent("Unlock your login keychain");

    failConfigured = false;
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(listCalls()).toEqual(["openai"]));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(screen.queryByText(/No API key saved/)).not.toBeInTheDocument();
  });

  it("clears a stale key-check error when switching providers", async () => {
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === "ai_request_snapshot") {
        return { policy: { dailyBudgetUsd: null }, day: "", chargedUsd: 0, active: [], records: [], maxConcurrent: 2, maxPending: 8 };
      }
      if (command === "ai_api_key_configured") {
        const provider = (args as { provider?: string } | undefined)?.provider ?? "openai";
        if (provider === "openai") throw new Error("Could not access the macOS Keychain. Unlock your login keychain");
        return false;
      }
      if (command === "ai_list_models") return [];
      return false;
    });
    render(<AiModelsSettings />);
    expect(await screen.findByRole("alert")).toHaveTextContent("Unlock your login keychain");

    fireEvent.change(screen.getByRole("combobox", { name: "Provider" }), { target: { value: "anthropic" } });
    expect(await screen.findByText(/No API key saved for Anthropic/)).toBeInTheDocument();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });
});

describe("AI Activity settings tab", () => {
  beforeEach(() => {
    localStorage.clear();
    vi.clearAllMocks();
    Object.defineProperty(window, "__TAURI_INTERNALS__", { value: {}, configurable: true });
    vi.mocked(invoke).mockImplementation(async (command) => {
      if (command === "ai_usage_summary") return [];
      if (command === "ai_activity") return [];
      if (command === "ai_request_snapshot") {
        return { policy: { dailyBudgetUsd: null }, day: "", chargedUsd: 0, active: [], records: [], maxConcurrent: 2, maxPending: 8 };
      }
      return undefined;
    });
  });
  afterEach(cleanup);

  it("shows Usage totals, Recent Calls, and Request Provenance without budget controls", async () => {
    render(<AiActivitySettings />);
    expect(screen.getByRole("heading", { name: "Usage" })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Recent Calls" })).toBeInTheDocument();
    expect(await screen.findByText("Request Provenance")).toBeInTheDocument();
    expect(screen.queryByLabelText("Daily AI Budget (USD)")).not.toBeInTheDocument();
  });
});
