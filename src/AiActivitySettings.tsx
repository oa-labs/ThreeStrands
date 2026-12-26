import { AiActivityList } from "./AiActivityList";
import { AiRequestControls } from "./AiRequestControls";
import { AiUsageSummary } from "./AiUsageSummary";
import { readAiCustomEndpointId, readAiFastModel, readAiModel, readAiProvider, resolveAiModel } from "./aiSettings";

/**
 * Settings → AI → Activity.
 * Shows AI usage totals (today & 7 days), recent AI calls across all providers,
 * active in-flight requests, and request provenance history.
 */
export function AiActivitySettings() {
  const provider = readAiProvider();
  const model = resolveAiModel(provider, readAiModel());
  const fastModel = readAiFastModel();

  return (
    <section className="settings-section ai-activity-settings" aria-label="AI activity and usage">
      <AiUsageSummary
        provider={provider}
        model={model}
        fastModel={fastModel}
        customEndpointId={readAiCustomEndpointId()}
        showTotals={true}
        showPrices={false}
      />
      <AiActivityList initialShown={25} />
      <AiRequestControls showBudget={false} showActivity={true} />
    </section>
  );
}
