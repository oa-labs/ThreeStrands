import type { AiUsageDay } from "./domain";
import { type AiModelPrice } from "./aiSettings";

export type AiUsageTotals = {
  requests: number;
  inputTokens: number;
  outputTokens: number;
  /** Reported cost where the provider gave one, otherwise estimated from entered prices. */
  costUsd: number;
  /** Requests with neither a reported cost nor an entered price. */
  unpricedRequests: number;
};

/** The price for a row: its endpoint-scoped custom key where one exists, else the bare key. */
function priceForRow(
  row: AiUsageDay,
  prices: Record<string, AiModelPrice>,
  customEndpointId?: string | null,
): AiModelPrice | undefined {
  const id = row.provider === "custom" ? customEndpointId?.trim() : "";
  if (id) return prices[`custom:${id}:${row.model}`] ?? prices[`custom:${row.model}`];
  return prices[`${row.provider}:${row.model}`];
}

/**
 * Estimates one row's cost from a price, pricing prompt-cache tokens at
 * their listed rates where present and otherwise at the provider's usual
 * discount on the input rate (Anthropic reads at 10% and writes at 125%,
 * OpenAI and Fireworks read at 50%, everything else bills cache tokens at
 * the input rate), mirroring `ModelPrice::cost_for_usage` natively.
 */
function estimatedRowCost(row: AiUsageDay, price: AiModelPrice): number {
  const cacheRead = row.cacheReadInputTokens ?? 0;
  const cacheWrite = row.cacheCreationInputTokens ?? 0;
  const cacheReadRate = price.cacheReadPerMillion ?? (row.provider === "anthropic"
    ? price.inputPerMillion * 0.1
    : row.provider === "openai" || row.provider === "fireworks"
      ? price.inputPerMillion * 0.5
      : price.inputPerMillion);
  const cacheWriteRate = price.cacheWritePerMillion ?? (row.provider === "anthropic"
    ? price.inputPerMillion * 1.25
    : price.inputPerMillion);
  return (row.inputTokens * price.inputPerMillion
    + row.outputTokens * price.outputPerMillion
    + cacheRead * cacheReadRate
    + cacheWrite * cacheWriteRate) / 1_000_000;
}

/**
 * Totals usage rows. A row whose every request reported a cost uses that
 * cost; a partly reported row with a price counts the reported part plus
 * the estimated share of the remaining requests; without a price only the
 * reported part is counted and the rest is unpriced. Cache tokens count
 * toward input tokens and are priced separately from plain input.
 */
export function aiUsageTotals(
  rows: AiUsageDay[],
  prices: Record<string, AiModelPrice>,
  customEndpointId?: string | null,
): AiUsageTotals {
  const totals: AiUsageTotals = { requests: 0, inputTokens: 0, outputTokens: 0, costUsd: 0, unpricedRequests: 0 };
  for (const row of rows) {
    totals.requests += row.requests;
    totals.inputTokens += row.inputTokens + (row.cacheReadInputTokens ?? 0) + (row.cacheCreationInputTokens ?? 0);
    totals.outputTokens += row.outputTokens;
    const price = priceForRow(row, prices, customEndpointId);
    if (row.requests > 0 && row.reportedCostRequests >= row.requests) {
      totals.costUsd += row.reportedCostUsd;
    } else if (price) {
      const estimated = estimatedRowCost(row, price);
      if (row.requests > 0 && row.reportedCostRequests > 0) {
        totals.costUsd += row.reportedCostUsd
          + estimated * ((row.requests - row.reportedCostRequests) / row.requests);
      } else {
        totals.costUsd += estimated;
      }
    } else {
      totals.costUsd += row.reportedCostUsd;
      totals.unpricedRequests += row.requests - row.reportedCostRequests;
    }
  }
  return totals;
}

export function formatUsd(value: number): string {
  if (value > 0 && value < 0.01) return "<$0.01";
  return new Intl.NumberFormat("en-US", { style: "currency", currency: "USD" }).format(value);
}

export function formatTokens(value: number): string {
  return new Intl.NumberFormat(undefined, { notation: "compact", maximumFractionDigits: 1 }).format(value);
}
