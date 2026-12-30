import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
import { invoke } from "@tauri-apps/api/core";
import { installTauriInternals } from "./test/tauriInternals";
import { AiUsageSummary } from "./AiUsageSummary";
import { localDay } from "./calendarTime";
import { readAiPrices, saveAiCatalogPrices, saveAiPrice } from "./aiSettings";
import { mailClient } from "./data/client";
import type { AiUsageDay } from "./domain";

const now = new Date();
const today = localDay(now);
// Step back a calendar day, not 24 hours: on a 25-hour DST day, now − 24h
// can still be today.
const yesterday = localDay(new Date(now.getFullYear(), now.getMonth(), now.getDate() - 1, 12));

function row(overrides: Partial<AiUsageDay>): AiUsageDay {
  return { day: today, provider: "openai", model: "gpt-4o", requests: 1, inputTokens: 0, outputTokens: 0, reportedCostRequests: 0, reportedCostUsd: 0, ...overrides };
}

describe("AiUsageSummary", () => {
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
    vi.mocked(invoke).mockReset();
    delete (window as unknown as { __TAURI_INTERNALS__?: unknown }).__TAURI_INTERNALS__;
    localStorage.clear();
  });

  it("shows today and the week, and estimates cost once prices are entered", async () => {
    const summary = vi.spyOn(mailClient, "aiUsageSummary").mockResolvedValue([
      row({ requests: 3, inputTokens: 1_500_000, outputTokens: 100_000 }),
      row({ day: yesterday, requests: 2, inputTokens: 500_000, outputTokens: 0 }),
    ]);
    render(<AiUsageSummary provider="openai" model="gpt-4o" />);

    const usage = screen.getByRole("region", { name: "AI usage" });
    expect(await within(usage).findByText(/^3 requests · 1\.6M tokens · \$0\.00\+$/)).toBeInTheDocument();
    expect(within(usage).getByText(/^5 requests · 2\.1M tokens · \$0\.00\+$/)).toBeInTheDocument();
    expect(within(usage).getByText(/5 requests have no price yet/)).toBeInTheDocument();
    expect(summary).toHaveBeenCalledWith(7);

    fireEvent.change(within(usage).getByLabelText("Input Price"), { target: { value: "2" } });
    fireEvent.change(within(usage).getByLabelText("Output Price"), { target: { value: "10" } });

    expect(within(usage).getByText("3 requests · 1.6M tokens · $4.00")).toBeInTheDocument();
    expect(within(usage).getByText("5 requests · 2.1M tokens · $5.00")).toBeInTheDocument();
    expect(within(usage).queryByText(/no price yet/)).not.toBeInTheDocument();
    expect(readAiPrices()).toEqual({ "openai:gpt-4o": { inputPerMillion: 2, outputPerMillion: 10 } });

    fireEvent.change(within(usage).getByLabelText("Input Price"), { target: { value: "" } });
    fireEvent.change(within(usage).getByLabelText("Output Price"), { target: { value: "" } });
    expect(readAiPrices()).toEqual({});
  });

  it("prices the fast model's requests separately from the main model's", async () => {
    vi.spyOn(mailClient, "aiUsageSummary").mockResolvedValue([
      row({ requests: 1, inputTokens: 1_000_000, outputTokens: 0 }),
      row({ model: "gpt-4o-mini", requests: 1, inputTokens: 1_000_000, outputTokens: 0 }),
    ]);
    render(<AiUsageSummary provider="openai" model="gpt-4o" fastModel=" gpt-4o-mini " />);
    const usage = screen.getByRole("region", { name: "AI usage" });
    expect(await within(usage).findByText(/2 requests have no price yet/)).toBeInTheDocument();

    const main = within(usage).getByRole("group", { name: "Prices for gpt-4o" });
    fireEvent.change(within(main).getByLabelText("Input Price"), { target: { value: "2" } });
    expect(within(usage).getByText(/1 request has no price yet/)).toBeInTheDocument();

    const fast = within(usage).getByRole("group", { name: "Prices for gpt-4o-mini" });
    fireEvent.change(within(fast).getByLabelText("Input Price"), { target: { value: "0.5" } });
    expect(within(usage).queryByText(/no price yet/)).not.toBeInTheDocument();
    expect(within(usage).getAllByText("2 requests · 2M tokens · $2.50")).toHaveLength(2);
    expect(readAiPrices()).toEqual({
      "openai:gpt-4o": { inputPerMillion: 2, outputPerMillion: 0 },
      "openai:gpt-4o-mini": { inputPerMillion: 0.5, outputPerMillion: 0 },
    });
  });

  it("asks for one model's prices when the fast model is blank or the same", async () => {
    vi.spyOn(mailClient, "aiUsageSummary").mockResolvedValue([]);
    render(<AiUsageSummary provider="openai" model="gpt-4o" fastModel="gpt-4o" />);
    await screen.findByText("Today");
    expect(screen.getAllByRole("group", { name: /^Prices for/ })).toHaveLength(1);
  });

  it("ignores an invalid price instead of saving it", async () => {
    vi.spyOn(mailClient, "aiUsageSummary").mockResolvedValue([]);
    render(<AiUsageSummary provider="anthropic" model="claude-sonnet-5" />);
    await screen.findByText("Today");
    fireEvent.change(screen.getByLabelText("Input Price"), { target: { value: "-3" } });
    expect(readAiPrices()).toEqual({});
  });

  it("uses OpenRouter's reported cost and still offers prices to hold room under the daily limit", async () => {
    vi.spyOn(mailClient, "aiUsageSummary").mockResolvedValue([
      row({ provider: "openrouter", model: "openai/gpt-4o", requests: 2, inputTokens: 900, outputTokens: 100, reportedCostRequests: 2, reportedCostUsd: 0.25 }),
    ]);
    render(<AiUsageSummary provider="openrouter" model="openai/gpt-4o" />);

    expect(await screen.findAllByText("2 requests · 1K tokens · $0.25")).toHaveLength(2);
    expect(screen.getByText(/OpenRouter reports the exact cost of each request/)).toBeInTheDocument();
    expect(screen.getByLabelText("Input Price")).toHaveValue(null);
  });

  it.each([
    ["openrouter", "openai/gpt-4o"],
    ["straitly", "claude-sonnet-5"],
  ] as const)("prefills %s prices from its model list and falls back to them when the override is cleared", async (provider, model) => {
    saveAiCatalogPrices(provider, [{ id: model, label: null, price: { inputPerMillion: 2.4, outputPerMillion: 12 } }]);
    vi.spyOn(mailClient, "aiUsageSummary").mockResolvedValue([
      row({ provider, model, requests: 1, inputTokens: 1_000_000, outputTokens: 0 }),
    ]);
    render(<AiUsageSummary provider={provider} model={model} />);

    const group = screen.getByRole("group", { name: `Prices for ${model}` });
    expect(within(group).getByLabelText("Input Price")).toHaveValue(2.4);
    expect(within(group).getByLabelText("Output Price")).toHaveValue(12);
    expect(group).toHaveAccessibleDescription(/model list/);
    // The catalog price already estimates the cost; nothing is saved as an override.
    expect((await screen.findAllByText("1 request · 1M tokens · $2.40")).length).toBe(2);
    expect(readAiPrices()).toEqual({});

    fireEvent.change(within(group).getByLabelText("Input Price"), { target: { value: "5" } });
    expect(readAiPrices()).toEqual({ [`${provider}:${model}`]: { inputPerMillion: 5, outputPerMillion: 12 } });
    expect(screen.getAllByText("1 request · 1M tokens · $5.00").length).toBe(2);

    fireEvent.change(within(group).getByLabelText("Input Price"), { target: { value: "" } });
    fireEvent.change(within(group).getByLabelText("Output Price"), { target: { value: "" } });
    expect(readAiPrices()).toEqual({});
    expect(screen.getAllByText("1 request · 1M tokens · $2.40").length).toBe(2);
  });

  it("asks for manual prices when the catalog lists none for a model", async () => {
    saveAiCatalogPrices("straitly", [{ id: "other", label: null, price: { inputPerMillion: 1, outputPerMillion: 1 } }]);
    vi.spyOn(mailClient, "aiUsageSummary").mockResolvedValue([]);
    render(<AiUsageSummary provider="straitly" model="claude-sonnet-5" />);
    await screen.findByText("Today");
    expect(screen.getByLabelText("Input Price")).toHaveValue(null);
    expect(screen.getByRole("group", { name: "Prices for claude-sonnet-5" })).not.toHaveAccessibleDescription(/model list/);
  });

  it("syncs the price fields when the catalog price arrives asynchronously", async () => {
    vi.spyOn(mailClient, "aiUsageSummary").mockResolvedValue([]);
    render(<AiUsageSummary provider="openai" model="gpt-4o" />);
    await screen.findByText("Today");
    const group = screen.getByRole("group", { name: "Prices for gpt-4o" });
    expect(within(group).getByLabelText("Input Price")).toHaveValue(null);

    act(() => {
      saveAiCatalogPrices("openai", [{ id: "gpt-4o", label: null, price: { inputPerMillion: 2.4, outputPerMillion: 12 } }]);
    });
    expect(within(group).getByLabelText("Input Price")).toHaveValue(2.4);
    expect(within(group).getByLabelText("Output Price")).toHaveValue(12);
  });

  it("does not clobber an active user override when the catalog arrives", async () => {
    vi.spyOn(mailClient, "aiUsageSummary").mockResolvedValue([]);
    render(<AiUsageSummary provider="openai" model="gpt-4o" />);
    await screen.findByText("Today");
    const group = screen.getByRole("group", { name: "Prices for gpt-4o" });
    fireEvent.change(within(group).getByLabelText("Input Price"), { target: { value: "5" } });
    expect(within(group).getByLabelText("Input Price")).toHaveValue(5);

    act(() => {
      saveAiCatalogPrices("openai", [{ id: "gpt-4o", label: null, price: { inputPerMillion: 2.4, outputPerMillion: 12 } }]);
    });
    expect(within(group).getByLabelText("Input Price")).toHaveValue(5);
    expect(readAiPrices()).toEqual({ "openai:gpt-4o": { inputPerMillion: 5, outputPerMillion: 0 } });
  });

  it("offers Reset to Provider Price while an override differs from the listed price", async () => {
    saveAiCatalogPrices("openai", [{ id: "gpt-4o", label: null, price: { inputPerMillion: 2.4, outputPerMillion: 12 } }]);
    await saveAiPrice("openai", "gpt-4o", { inputPerMillion: 5, outputPerMillion: 10 });
    vi.spyOn(mailClient, "aiUsageSummary").mockResolvedValue([]);
    render(<AiUsageSummary provider="openai" model="gpt-4o" />);
    await screen.findByText("Today");

    const status = screen.getByRole("status");
    expect(status).toHaveTextContent(/provider listed price of \$2\.4 \/ \$12 per 1M/);
    const group = screen.getByRole("group", { name: "Prices for gpt-4o" });
    expect(within(group).getByLabelText("Input Price")).toHaveValue(5);

    fireEvent.click(within(status).getByRole("button", { name: "Reset to Provider Price" }));
    expect(readAiPrices()).toEqual({});
    expect(screen.queryByRole("button", { name: "Reset to Provider Price" })).not.toBeInTheDocument();
    expect(within(group).getByLabelText("Input Price")).toHaveValue(2.4);
    expect(within(group).getByLabelText("Output Price")).toHaveValue(12);
  });

  it("mentions cached input pricing when the catalog lists cache rates", async () => {
    saveAiCatalogPrices("anthropic", [{
      id: "claude-sonnet-5", label: null,
      price: { inputPerMillion: 3, outputPerMillion: 15, cacheReadPerMillion: 0.3, cacheWritePerMillion: 3.75 },
    }]);
    vi.spyOn(mailClient, "aiUsageSummary").mockResolvedValue([]);
    render(<AiUsageSummary provider="anthropic" model="claude-sonnet-5" />);
    await screen.findByText("Today");
    expect(screen.getByRole("group", { name: "Prices for claude-sonnet-5" }))
      .toHaveAccessibleDescription(/cached input pricing/i);
  });

  it("prices custom-endpoint usage and overrides with the endpoint-scoped keys", async () => {
    saveAiCatalogPrices("custom", [{ id: "local", label: null, price: { inputPerMillion: 2, outputPerMillion: 4 } }], "gw");
    vi.spyOn(mailClient, "aiUsageSummary").mockResolvedValue([
      row({ provider: "custom", model: "local", requests: 1, inputTokens: 1_000_000, outputTokens: 0 }),
    ]);
    render(<AiUsageSummary provider="custom" model="local" customEndpointId="gw" />);
    expect((await screen.findAllByText("1 request · 1M tokens · $2.00")).length).toBe(2);

    const group = screen.getByRole("group", { name: "Prices for local" });
    fireEvent.change(within(group).getByLabelText("Input Price"), { target: { value: "9" } });
    expect(readAiPrices()).toEqual({ "custom:gw:local": { inputPerMillion: 9, outputPerMillion: 4 } });
    expect(screen.getAllByText("1 request · 1M tokens · $9.00").length).toBe(2);
  });

  it("clears both scoped and legacy bare overrides when resetting a custom endpoint price", async () => {
    saveAiCatalogPrices("custom", [{ id: "local", label: null, price: { inputPerMillion: 0, outputPerMillion: 0 } }], "gw");
    await saveAiPrice("custom", "local", { inputPerMillion: 3, outputPerMillion: 6 });
    await saveAiPrice("custom", "local", { inputPerMillion: 5, outputPerMillion: 10 }, "gw");
    vi.spyOn(mailClient, "aiUsageSummary").mockResolvedValue([]);
    render(<AiUsageSummary provider="custom" model="local" customEndpointId="gw" />);
    await screen.findByText("Today");

    const status = screen.getByRole("status");
    expect(status).toHaveTextContent("Your price overrides the provider’s free listed price.");
    fireEvent.click(within(status).getByRole("button", { name: "Reset to Provider Price" }));
    expect(readAiPrices()).toEqual({});
    const group = screen.getByRole("group", { name: "Prices for local" });
    expect(within(group).getByLabelText("Input Price")).toHaveValue(0);
    expect(within(group).getByLabelText("Output Price")).toHaveValue(0);
  });

  it("reports a failure to load usage", async () => {
    vi.spyOn(mailClient, "aiUsageSummary").mockRejectedValue(new Error("Database is locked"));
    render(<AiUsageSummary provider="openai" model="gpt-4o" />);
    expect(await screen.findByRole("alert")).toHaveTextContent("Database is locked");
  });

  it("reverts the field and estimate to the previous override when the native save fails", async () => {
    saveAiCatalogPrices("openai", [{ id: "gpt-4o", label: null, price: { inputPerMillion: 2.4, outputPerMillion: 12 } }]);
    await saveAiPrice("openai", "gpt-4o", { inputPerMillion: 2, outputPerMillion: 10 });
    vi.spyOn(mailClient, "aiUsageSummary").mockResolvedValue([
      row({ requests: 1, inputTokens: 1_000_000, outputTokens: 0 }),
    ]);
    installTauriInternals();
    vi.mocked(invoke).mockRejectedValue(new Error("keychain locked"));
    render(<AiUsageSummary provider="openai" model="gpt-4o" />);

    const usage = screen.getByRole("region", { name: "AI usage" });
    expect(await within(usage).findAllByText("1 request · 1M tokens · $2.00")).toHaveLength(2);
    const group = within(usage).getByRole("group", { name: "Prices for gpt-4o" });
    expect(within(group).getByLabelText("Input Price")).toHaveValue(2);

    fireEvent.change(within(group).getByLabelText("Input Price"), { target: { value: "5" } });
    expect(await within(usage).findByText("keychain locked")).toBeInTheDocument();
    expect(within(usage).getAllByRole("alert")).toHaveLength(1);
    expect(within(group).getByLabelText("Input Price")).toHaveValue(2);
    expect(readAiPrices()).toEqual({ "openai:gpt-4o": { inputPerMillion: 2, outputPerMillion: 10 } });
    expect(within(usage).getAllByText("1 request · 1M tokens · $2.00")).toHaveLength(2);
  });

  it("reverts the field and estimate to the catalog price when a failed save had no previous override", async () => {
    saveAiCatalogPrices("openai", [{ id: "gpt-4o", label: null, price: { inputPerMillion: 2.4, outputPerMillion: 12 } }]);
    vi.spyOn(mailClient, "aiUsageSummary").mockResolvedValue([
      row({ requests: 1, inputTokens: 1_000_000, outputTokens: 0 }),
    ]);
    installTauriInternals();
    vi.mocked(invoke).mockRejectedValue(new Error("disk full"));
    render(<AiUsageSummary provider="openai" model="gpt-4o" />);

    const usage = screen.getByRole("region", { name: "AI usage" });
    expect(await within(usage).findAllByText("1 request · 1M tokens · $2.40")).toHaveLength(2);
    const group = within(usage).getByRole("group", { name: "Prices for gpt-4o" });
    expect(within(group).getByLabelText("Input Price")).toHaveValue(2.4);

    fireEvent.change(within(group).getByLabelText("Input Price"), { target: { value: "5" } });
    expect(await within(usage).findByText("disk full")).toBeInTheDocument();
    expect(within(group).getByLabelText("Input Price")).toHaveValue(2.4);
    expect(readAiPrices()).toEqual({});
    expect(within(usage).getAllByText("1 request · 1M tokens · $2.40")).toHaveLength(2);
  });

  it("does not call native storage for a price over the native cap", async () => {
    vi.spyOn(mailClient, "aiUsageSummary").mockResolvedValue([]);
    installTauriInternals();
    vi.mocked(invoke).mockResolvedValue({
      userPrices: {},
      catalogPrices: {},
      catalogRefreshedAt: {},
    });
    render(<AiUsageSummary provider="openai" model="gpt-4o" />);
    await screen.findByText("Today");

    fireEvent.change(screen.getByLabelText("Input Price"), { target: { value: "1000001" } });
    expect(readAiPrices()).toEqual({});
    expect(vi.mocked(invoke)).not.toHaveBeenCalled();
  });
});
