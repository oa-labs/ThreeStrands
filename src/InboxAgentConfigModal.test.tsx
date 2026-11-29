import { act, fireEvent, render, screen } from "@testing-library/react";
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

describe("InboxAgentConfigModal limits", () => {
  function renderForSave(onSave: (next: unknown) => Promise<boolean>, onClose = vi.fn()) {
    render(<InboxAgentConfigModal config={config([])} accounts={[]} busy={false} onSave={onSave as never} onClose={onClose} />);
    return {
      age: screen.getByRole("spinbutton", { name: "Only Review Emails Older Than (Days)" }),
      max: screen.getByRole("spinbutton", { name: /Max Emails per Run/ }),
      onClose,
    };
  }
  const save = async () => { await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Save" })); }); };

  it.each([
    ["age", "365", true], ["age", "366", false], ["age", "1", true], ["age", "0", false],
    ["max", "30", true], ["max", "31", false], ["max", "1", true], ["max", "0", false],
    ["age", "", false], ["max", "abc", false],
  ])("%s of %j is %s", async (field, value, accepted) => {
    const onSave = vi.fn().mockResolvedValue(true);
    const inputs = renderForSave(onSave);
    fireEvent.change(field === "age" ? inputs.age : inputs.max, { target: { value } });
    await save();
    if (accepted) {
      expect(onSave).toHaveBeenCalledOnce();
      expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    } else {
      expect(onSave).not.toHaveBeenCalled();
      expect(screen.getByRole("alert")).toBeInTheDocument();
      expect(inputs.onClose).not.toHaveBeenCalled();
    }
  });

  it("sends the accepted boundary values", async () => {
    const onSave = vi.fn().mockResolvedValue(true);
    const { age, max, onClose } = renderForSave(onSave);
    fireEvent.change(age, { target: { value: "365" } });
    fireEvent.change(max, { target: { value: "30" } });
    await save();
    expect(onSave).toHaveBeenCalledWith(expect.objectContaining({ ageDays: 365, maxThreadsPerRun: 30 }));
    expect(onClose).toHaveBeenCalledOnce();
  });

  it("clears an earlier validation error once the values are valid", async () => {
    const onSave = vi.fn().mockResolvedValue(true);
    const { age } = renderForSave(onSave);
    fireEvent.change(age, { target: { value: "366" } });
    await save();
    expect(screen.getByRole("alert")).toBeInTheDocument();
    fireEvent.change(age, { target: { value: "365" } });
    await save();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(onSave).toHaveBeenCalledOnce();
  });

  it("stays open with the entered values when saving does not succeed", async () => {
    const onSave = vi.fn().mockResolvedValue(false);
    const { age, onClose } = renderForSave(onSave);
    fireEvent.change(age, { target: { value: "42" } });
    await save();
    expect(onSave).toHaveBeenCalledOnce();
    expect(onClose).not.toHaveBeenCalled();
    expect(age).toHaveValue(42);
    expect(screen.getByRole("dialog")).toBeInTheDocument();
  });
});
