import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

import { invoke } from "@tauri-apps/api/core";
import { isAiApiKeyConfigured, listConfiguredAiProviders } from "./aiSettings";
import { installTauriInternals } from "./test/tauriInternals";

describe("AI API key status helpers (Tauri)", () => {
  beforeEach(() => {
    vi.mocked(invoke).mockReset();
    installTauriInternals();
  });
  afterEach(() => {
    Reflect.deleteProperty(window, "__TAURI_INTERNALS__");
    vi.mocked(invoke).mockReset();
    localStorage.clear();
  });

  const respondWith = (value: unknown) => {
    vi.mocked(invoke).mockImplementation(async () => value);
  };

  it("resolves the configured flag from the native boolean answer", async () => {
    respondWith(true);
    await expect(isAiApiKeyConfigured("openai")).resolves.toBe(true);
    expect(invoke).toHaveBeenCalledWith("ai_api_key_configured", {
      provider: "openai",
      customEndpointId: null,
    });

    respondWith(false);
    await expect(isAiApiKeyConfigured("anthropic")).resolves.toBe(false);
  });

  it("propagates a rejected key check instead of resolving as not configured", async () => {
    vi.mocked(invoke).mockRejectedValue(new Error("Could not access the macOS Keychain"));
    await expect(isAiApiKeyConfigured("openai")).rejects.toThrow("Could not access the macOS Keychain");
  });

  it.each([undefined, "yes", null, 1])(
    "rejects a non-boolean key-check response (%s) instead of treating it as falsy",
    async (value) => {
      respondWith(value);
      await expect(isAiApiKeyConfigured("openai")).rejects.toThrow(
        "Could not check whether an API key is saved",
      );
    },
  );

  it("returns the configured provider slots from a native string array", async () => {
    respondWith(["openai", "custom:gw"]);
    await expect(listConfiguredAiProviders(["gw"])).resolves.toEqual(new Set(["openai", "custom:gw"]));
    expect(invoke).toHaveBeenCalledWith("ai_configured_providers", { customEndpointIds: ["gw"] });

    respondWith([]);
    await expect(listConfiguredAiProviders([])).resolves.toEqual(new Set());
  });

  it("propagates a rejected configured-providers check instead of returning an empty set", async () => {
    vi.mocked(invoke).mockRejectedValue(new Error("Could not access the macOS Keychain"));
    await expect(listConfiguredAiProviders([])).rejects.toThrow("Could not access the macOS Keychain");
  });

  it.each([null, undefined, {}, ["openai", 42], [1, 2]])(
    "rejects a malformed configured-providers response (%s) instead of wiping known slots",
    async (value) => {
      respondWith(value);
      await expect(listConfiguredAiProviders([])).rejects.toThrow(
        "Could not check which API keys are saved",
      );
    },
  );
});
