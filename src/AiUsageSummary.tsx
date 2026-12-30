import { useEffect, useId, useRef, useState } from "react";
import type { AiUsageDay } from "./domain";
import { mailClient } from "./data/client";
import { aiPriceKey, catalogAiPrice, readAiPrices, readAiUserPrice, saveAiPrice, useAiPrices, type AiProvider } from "./aiSettings";
import { aiUsageTotals, formatTokens, formatUsd } from "./aiUsage";
import { localDay } from "./calendarTime";
import { errorMessage } from "./errors";
import { plural } from "./plural";
import { formatModelPriceTag } from "./ModelCombobox";

/** Days of usage shown alongside today's total. */
export const AI_USAGE_WINDOW_DAYS = 7;

function priceInputValue(value: number | undefined): string {
  return value === undefined ? "" : String(value);
}

/**
 * Today's and the last week's provider usage, with an estimated cost so the
 * user can judge features such as proactive suggestions. Prices for each
 * configured model (the main model and, when set, the fast model) come from
 * the provider's model list when it gives them, and can be entered here.
 */
export function AiUsageSummary({
  provider,
  model,
  fastModel = "",
  customEndpointId,
  showTotals = true,
  showPrices = true,
}: {
  provider: AiProvider;
  model: string;
  fastModel?: string;
  customEndpointId?: string | null;
  showTotals?: boolean;
  showPrices?: boolean;
}) {
  const [rows, setRows] = useState<AiUsageDay[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const { effectivePrices: prices, syncError } = useAiPrices();
  const models = [...new Set([model, fastModel.trim()].filter(Boolean))];

  useEffect(() => {
    if (!showTotals) return;
    let active = true;
    mailClient.aiUsageSummary(AI_USAGE_WINDOW_DAYS)
      .then((result) => { if (active) setRows(result); })
      .catch((reason: unknown) => { if (active) setError(errorMessage(reason)); });
    return () => { active = false; };
  }, [showTotals]);

  const today = localDay(new Date());
  const todayTotals = rows ? aiUsageTotals(rows.filter((row) => row.day === today), prices, customEndpointId) : null;
  const weekTotals = rows ? aiUsageTotals(rows, prices, customEndpointId) : null;
  const describe = (totals: NonNullable<typeof todayTotals>) =>
    `${plural(totals.requests, "request")} · ${formatTokens(totals.inputTokens + totals.outputTokens)} tokens · ${formatUsd(totals.costUsd)}${totals.unpricedRequests > 0 ? "+" : ""}`;

  return <section className="ai-usage" aria-label={showTotals ? "AI usage" : "AI model prices"}>
    {syncError ? <p className="form-error" role="alert">{syncError}</p> : null}
    {showTotals ? <>
      <h3>Usage</h3>
      {error ? <p className="form-error" role="alert">{error}</p> : null}
      {todayTotals && weekTotals ? <dl className="ai-usage-totals">
        <div><dt>Today</dt><dd>{describe(todayTotals)}</dd></div>
        <div><dt>Last {AI_USAGE_WINDOW_DAYS} days</dt><dd>{describe(weekTotals)}</dd></div>
      </dl> : !error ? <p className="settings-hint">Loading usage…</p> : null}
      {weekTotals && weekTotals.unpricedRequests > 0 ? <p className="settings-hint">
        {plural(weekTotals.unpricedRequests, "request has", "requests have")} no price yet, so the cost shown is a lower bound. Enter your model&rsquo;s prices to estimate it.
      </p> : null}
    </> : null}
    {showPrices ? <>
      {!showTotals && provider !== "none" && models.length > 0 ? <h3>Model Prices</h3> : null}
      {provider === "openrouter" ? <p className="settings-hint">OpenRouter reports the exact cost of each request. The prices below only hold room under your daily limit.</p> : null}
      {provider !== "none" ? models.map((name) =>
        <ModelPrices key={`${provider}:${customEndpointId ?? ""}:${name}`} provider={provider} model={name} customEndpointId={customEndpointId} />) : null}
    </> : null}
  </section>;
}

/** Per-million-token price inputs for one model, saved as they are typed. */
function ModelPrices({ provider, model, customEndpointId }: { provider: AiProvider; model: string; customEndpointId?: string | null }) {
  const hintId = useId();
  // Subscribe so a catalog arriving asynchronously (or a saved override)
  // re-renders this group; the read helpers below then see fresh tables.
  const { syncErrorSeq } = useAiPrices();
  const userPrice = readAiUserPrice(provider, model, customEndpointId);
  const catalogPrice = catalogAiPrice(provider, model, customEndpointId);
  const fromCatalog = catalogPrice !== undefined;
  const hasCachePricing = catalogPrice?.cacheReadPerMillion !== undefined || catalogPrice?.cacheWritePerMillion !== undefined;
  // The fields show the user's own price, else the catalog's; clearing both
  // removes the override and the catalog price applies again.
  const [inputPrice, setInputPrice] = useState(() => priceInputValue((userPrice ?? catalogPrice)?.inputPerMillion));
  const [outputPrice, setOutputPrice] = useState(() => priceInputValue((userPrice ?? catalogPrice)?.outputPerMillion));

  const identity = `${provider}:${customEndpointId ?? ""}:${model}`;
  const catalogRateKey = catalogPrice
    ? `${catalogPrice.inputPerMillion}|${catalogPrice.outputPerMillion}|${catalogPrice.cacheReadPerMillion ?? ""}|${catalogPrice.cacheWritePerMillion ?? ""}`
    : "";
  const hasUserPrice = userPrice !== undefined;
  const syncRef = useRef<{ identity: string; catalogRateKey: string; hasUserPrice: boolean } | null>(null);

  useEffect(() => {
    const previous = syncRef.current;
    syncRef.current = { identity, catalogRateKey, hasUserPrice };
    if (!previous) return;
    if (previous.identity !== identity) {
      const shownNow = readAiUserPrice(provider, model, customEndpointId) ?? catalogAiPrice(provider, model, customEndpointId);
      setInputPrice(priceInputValue(shownNow?.inputPerMillion));
      setOutputPrice(priceInputValue(shownNow?.outputPerMillion));
      return;
    }
    if (previous.hasUserPrice && !hasUserPrice) {
      // The override was cleared (Reset to Provider Price or clearing both
      // fields): fall back to the catalog price now in force.
      const catalogNow = catalogAiPrice(provider, model, customEndpointId);
      setInputPrice(priceInputValue(catalogNow?.inputPerMillion));
      setOutputPrice(priceInputValue(catalogNow?.outputPerMillion));
      return;
    }
    if (previous.catalogRateKey !== catalogRateKey && !hasUserPrice) {
      // The catalog arrived or changed asynchronously; an active user
      // override is never clobbered by it.
      const catalogNow = catalogAiPrice(provider, model, customEndpointId);
      setInputPrice(priceInputValue(catalogNow?.inputPerMillion));
      setOutputPrice(priceInputValue(catalogNow?.outputPerMillion));
    }
  }, [identity, catalogRateKey, hasUserPrice, provider, model, customEndpointId]);

  // A failed native save rolls the stored price back; resync the fields to
  // the authoritative value whenever a new sync failure is reported (the
  // effect above cannot see a 5 -> 2 rollback while an override stays set).
  const lastSyncErrorSeqRef = useRef(syncErrorSeq);
  useEffect(() => {
    if (lastSyncErrorSeqRef.current === syncErrorSeq) return;
    lastSyncErrorSeqRef.current = syncErrorSeq;
    const shownNow = readAiUserPrice(provider, model, customEndpointId) ?? catalogAiPrice(provider, model, customEndpointId);
    setInputPrice(priceInputValue(shownNow?.inputPerMillion));
    setOutputPrice(priceInputValue(shownNow?.outputPerMillion));
  }, [syncErrorSeq, provider, model, customEndpointId]);

  const clearOverride = () => {
    void saveAiPrice(provider, model, null, customEndpointId);
    if (provider === "custom" && customEndpointId?.trim() && readAiPrices()[aiPriceKey("custom", model)] !== undefined) {
      void saveAiPrice("custom", model, null);
    }
  };

  const commitPrice = (nextInput: string, nextOutput: string) => {
    const parse = (value: string) => value.trim() === "" ? null : Number(value);
    const input = parse(nextInput);
    const output = parse(nextOutput);
    const valid = (value: number | null) => value === null || (Number.isFinite(value) && value >= 0 && value <= 1_000_000);
    if (!valid(input) || !valid(output)) return;
    if (input === null && output === null) clearOverride();
    else void saveAiPrice(provider, model, { inputPerMillion: input ?? 0, outputPerMillion: output ?? 0 }, customEndpointId);
  };

  const catalogTag = formatModelPriceTag(catalogPrice);

  return <div role="group" aria-label={`Prices for ${model}`} aria-describedby={hintId}>
    <p id={hintId} className="settings-hint">{fromCatalog
      ? <>Prices for {model}, in US dollars per million tokens, come from the provider&rsquo;s model list. You can change them; changes stay on this device.{hasCachePricing ? " Cached input pricing at the listed cache rates also applies to cached tokens." : ""}</>
      : <>Prices for {model}, in US dollars per million tokens. Check your provider&rsquo;s pricing page; they stay on this device.</>}</p>
    {catalogPrice && userPrice ? <p className="ai-usage-price-status" role="status">
      <span>{catalogTag === "Free"
        ? "Your price overrides the provider’s free listed price."
        : `Your price overrides the provider listed price of ${catalogTag}.`}</span>
      <button type="button" className="btn-link" onClick={clearOverride}>Reset to Provider Price</button>
    </p> : null}
    <div className="ai-usage-prices">
      <label>Input Price
        <input type="number" inputMode="decimal" min={0} step="any" value={inputPrice} onChange={(event) => { setInputPrice(event.target.value); commitPrice(event.target.value, outputPrice); }} />
      </label>
      <label>Output Price
        <input type="number" inputMode="decimal" min={0} step="any" value={outputPrice} onChange={(event) => { setOutputPrice(event.target.value); commitPrice(inputPrice, event.target.value); }} />
      </label>
    </div>
  </div>;
}
