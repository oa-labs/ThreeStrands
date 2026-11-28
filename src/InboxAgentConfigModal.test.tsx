import { render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { InboxAgentConfig, InboxAgentRunUsage } from "./domain";
import { InboxAgentConfigModal } from "./InboxAgentConfigModal";

const row = (overrides: Partial<InboxAgentRunUsage> = {}): InboxAgentRunUsage => ({
  provider: "openrouter",
  model: "m",
  requests: 3,
  inputTokens: 3000,
  outputTokens: 300,
  reportedCostRequests: 3,
  reportedCostUsd: 0.03,
  ...overrides,
});

function config(recent: InboxAgentRunUsage[][]): InboxAgentConfig {
  return {
    agentId: "stale_reads",
    name: "Stale Reads Summarizer",
    description: "Summarizes stale mail.",
    enabled: true,
    ageDays: 7,
    maxThreadsPerRun: 10,
    includeStarred: false,
    accountId: null,
    scheduleHours: null,
    lastRun: null,
    recentRuns: recent.map((usage, index) => ({ runId: `r${index}`, finishedAt: 100 - index, accountId: null, usage })),
    updatedAt: 0,
  };
}

function renderModal(next: InboxAgentConfig) {
  render(<InboxAgentConfigModal config={next} accounts={[]} busy={false} onSave={vi.fn()} onClose={vi.fn()} />);
  return screen.getByRole("combobox", { name: "Run Schedule" });
}

describe("InboxAgentConfigModal schedule cost", () => {
  beforeEach(() => localStorage.clear());

  it("describes the per-run and monthly cost on the schedule field", () => {
    const schedule = renderModal(config([[row()], [row()]]));
    expect(schedule).toHaveAccessibleDescription("About $0.03 per run · ≈ $0.90/month daily · ≈ $0.13/month weekly");
  });

  it("says an assistant that made no AI calls runs without AI cost", () => {
    expect(renderModal(config([[]]))).toHaveAccessibleDescription("This assistant runs without AI cost.");
  });

  it("explains that the estimate waits for a first run", () => {
    expect(renderModal(config([]))).toHaveAccessibleDescription("The cost estimate appears after this assistant has run.");
  });

  it("points to where a missing price is entered instead of showing $0.00", () => {
    const schedule = renderModal(config([[row({ reportedCostRequests: 0, reportedCostUsd: 0 })]]));
    expect(schedule).toHaveAccessibleDescription(expect.stringContaining("Settings → AI Provider"));
    expect(schedule).not.toHaveAccessibleDescription(expect.stringContaining("$"));
  });
});
