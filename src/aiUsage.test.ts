import { describe, expect, it } from "vitest";
import { aiUsageTotals, formatUsd } from "./aiUsage";
import { localDay } from "./calendarTime";
import type { AiUsageDay } from "./domain";

function row(overrides: Partial<AiUsageDay>): AiUsageDay {
  return {
    day: "2026-09-29", provider: "openai", model: "gpt-4o", requests: 1, inputTokens: 0, outputTokens: 0,
    reportedCostRequests: 0, reportedCostUsd: 0, ...overrides,
  };
}

describe("AI usage totals", () => {
  it("uses reported cost, then entered prices, and counts what has neither", () => {
    const totals = aiUsageTotals([
      row({ provider: "openrouter", model: "openai/gpt-4o", requests: 3, inputTokens: 900, outputTokens: 90, reportedCostRequests: 3, reportedCostUsd: 0.02 }),
      row({ requests: 2, inputTokens: 1_000_000, outputTokens: 500_000 }),
      row({ provider: "anthropic", model: "claude-sonnet-5", requests: 4, inputTokens: 10, outputTokens: 10 }),
      row({ provider: "openrouter", model: "other/model", requests: 2, reportedCostRequests: 1, reportedCostUsd: 0.5 }),
    ], { "openai:gpt-4o": { inputPerMillion: 2.5, outputPerMillion: 10 } });

    expect(totals.requests).toBe(11);
    expect(totals.inputTokens).toBe(1_000_910);
    expect(totals.outputTokens).toBe(500_100);
    expect(totals.costUsd).toBeCloseTo(0.02 + 2.5 + 5 + 0.5);
    expect(totals.unpricedRequests).toBe(5);
  });

  it("adds the reported part and the estimated share of the rest for a partly reported row", () => {
    const totals = aiUsageTotals([row({ provider: "openrouter", model: "m", requests: 2, inputTokens: 1_000_000, reportedCostRequests: 1, reportedCostUsd: 9 })],
      { "openrouter:m": { inputPerMillion: 1, outputPerMillion: 1 } });
    expect(totals.costUsd).toBeCloseTo(9.5);
    expect(totals.unpricedRequests).toBe(0);
  });

  it("prices cache tokens at the listed rates and counts them as input tokens", () => {
    const totals = aiUsageTotals([
      row({ provider: "anthropic", model: "claude", requests: 1, inputTokens: 1_000_000, outputTokens: 1_000_000, cacheReadInputTokens: 1_000_000, cacheCreationInputTokens: 1_000_000 }),
    ], { "anthropic:claude": { inputPerMillion: 3, outputPerMillion: 15, cacheReadPerMillion: 0.3, cacheWritePerMillion: 3.75 } });
    expect(totals.inputTokens).toBe(3_000_000);
    expect(totals.costUsd).toBeCloseTo(3 + 15 + 0.3 + 3.75);
  });

  it("falls back to provider cache discounts when no cache rates are listed", () => {
    // Anthropic: reads at 10% of input, writes at 125%.
    expect(aiUsageTotals([
      row({ provider: "anthropic", model: "claude", cacheReadInputTokens: 1_000_000, cacheCreationInputTokens: 1_000_000 }),
    ], { "anthropic:claude": { inputPerMillion: 10, outputPerMillion: 0 } }).costUsd).toBeCloseTo(1 + 12.5);
    // OpenAI: reads at 50%, writes at the input rate.
    expect(aiUsageTotals([
      row({ provider: "openai", model: "gpt", cacheReadInputTokens: 1_000_000, cacheCreationInputTokens: 1_000_000 }),
    ], { "openai:gpt": { inputPerMillion: 10, outputPerMillion: 0 } }).costUsd).toBeCloseTo(5 + 10);
    // Every other provider bills cache tokens at the input rate.
    expect(aiUsageTotals([
      row({ provider: "openrouter", model: "m", cacheReadInputTokens: 1_000_000, cacheCreationInputTokens: 1_000_000 }),
    ], { "openrouter:m": { inputPerMillion: 10, outputPerMillion: 0 } }).costUsd).toBeCloseTo(20);
  });

  it("looks up the endpoint-scoped custom price before the bare one", () => {
    const rowFor = row({ provider: "custom", model: "m", inputTokens: 1_000_000 });
    const prices = {
      "custom:m": { inputPerMillion: 1, outputPerMillion: 0 },
      "custom:ep1:m": { inputPerMillion: 4, outputPerMillion: 0 },
    };
    expect(aiUsageTotals([rowFor], prices, "ep1").costUsd).toBeCloseTo(4);
    expect(aiUsageTotals([rowFor], prices).costUsd).toBeCloseTo(1);
    expect(aiUsageTotals([rowFor], { "custom:m": prices["custom:m"] }, "ep1").costUsd).toBeCloseTo(1);
  });

  it("formats small costs and local days", () => {
    expect(formatUsd(0)).toBe("$0.00");
    expect(formatUsd(0.004)).toBe("<$0.01");
    expect(formatUsd(0.01)).toBe("$0.01");
    expect(formatUsd(12.345)).toBe("$12.35");
    expect(localDay(new Date(2026, 0, 5, 23, 59))).toBe("2026-01-05");
  });
});
