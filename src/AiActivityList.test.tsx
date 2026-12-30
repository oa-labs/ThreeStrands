import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AI_ACTIVITY_LIMIT, AiActivityList, aiActivityFeatureLabel } from "./AiActivityList";
import { mailClient } from "./data/client";
import type { AiActivity } from "./domain";
import { formatDateTime } from "./dateFormatting";

function entry(overrides: Partial<AiActivity>): AiActivity {
  return {
    at: "2026-10-22T14:05:00Z",
    feature: "brief",
    provider: "anthropic",
    model: "claude-sonnet-5",
    subject: "Website setup",
    messageCount: 3,
    inputTokens: 1_200,
    outputTokens: 80,
    ...overrides,
  };
}

describe("AiActivityList", () => {
  afterEach(() => { cleanup(); vi.restoreAllMocks(); });

  it("lists what each request was for in the app's own words, never the email text", async () => {
    const activity = vi.spyOn(mailClient, "aiActivity").mockResolvedValue([
      entry({}),
      entry({ feature: "draft_review", provider: "custom", model: "local", subject: "Proposal", messageCount: null, inputTokens: 900, outputTokens: 100 }),
    ]);
    render(<AiActivityList />);
    const section = screen.getByRole("region", { name: "AI activity" });
    expect(await within(section).findByText("Brief")).toBeInTheDocument();
    expect(activity).toHaveBeenCalledWith(AI_ACTIVITY_LIMIT);
    expect(within(section).getByText("Website setup")).toBeInTheDocument();
    const table = within(section).getByRole("table", { name: "Recent AI requests" });
    expect(within(table).getAllByRole("columnheader").map((header) => header.textContent)).toEqual([
      "Activity / Conversation", "When", "Provider / Model", "Messages", "Tokens",
    ]);
    const rows = within(table).getAllByRole("row").slice(1);
    const firstRow = rows[0];
    const secondRow = rows[1];
    if (!firstRow || !secondRow) throw new Error("expected two activity rows");
    expect(within(firstRow).getAllByRole("cell").map((cell) => cell.textContent)).toEqual([
      "BriefWebsite setup", formatDateTime(new Date("2026-10-22T14:05:00Z")), "Anthropicclaude-sonnet-5", "3", "1.3K",
    ]);
    expect(within(firstRow).getByLabelText("3 messages")).toBeInTheDocument();
    expect(within(firstRow).getByLabelText("1.3K tokens")).toBeInTheDocument();
    // A request that sent no messages doesn't claim a count.
    expect(within(section).getByText("Draft Review")).toBeInTheDocument();
    expect(within(secondRow).getByText("Custom Endpoint")).toBeInTheDocument();
    expect(within(secondRow).getByText("local")).toBeInTheDocument();
    expect(within(secondRow).getByLabelText("Not applicable")).toHaveTextContent("—");
    expect(within(secondRow).getByLabelText("1K tokens")).toBeInTheDocument();
    expect(section.querySelector("pre")).toBeNull();
  });

  it("keeps long subjects and model paths intact and handles requests without a conversation", async () => {
    const subject = "A long conversation subject ".repeat(12);
    const model = "accounts/fireworks/models/" + "long-model-name-".repeat(12);
    vi.spyOn(mailClient, "aiActivity").mockResolvedValue([
      entry({ subject, provider: "fireworks", model }),
      entry({ feature: "contact", subject: null, messageCount: 0, inputTokens: 0, outputTokens: 0 }),
    ]);
    render(<AiActivityList />);
    const table = await screen.findByRole("table", { name: "Recent AI requests" });
    const rows = within(table).getAllByRole("row").slice(1);
    const firstRow = rows[0];
    const secondRow = rows[1];
    if (!firstRow || !secondRow) throw new Error("expected two activity rows");
    expect(within(firstRow).getByText(subject.trim())).toHaveTextContent(subject.trim());
    expect(within(firstRow).getByText(model)).toBeInTheDocument();
    expect(within(secondRow).getAllByRole("cell")[0]).toHaveTextContent(/^Enhance With AI$/);
    expect(within(secondRow).getByLabelText("0 messages")).toHaveTextContent("0");
    expect(within(secondRow).getByLabelText("0 tokens")).toHaveTextContent("0");
    expect(screen.getByRole("region", { name: "Activity table" })).toHaveAttribute("tabindex", "0");
  });

  it("names every feature the native side tags, and unknown ones as Other", () => {
    const cases: [string, string][] = [
      ["brief", "Brief"], ["summary", "Brief"], ["suggestions", "Suggestions"], ["chat", "Ask About This Conversation"],
      ["contact", "Enhance With AI"], ["reply", "Draft Reply"], ["draft_review", "Draft Review"], ["find_times", "Find Times"],
      ["other", "Other"], ["something-new", "Other"],
    ];
    for (const [feature, label] of cases) expect(aiActivityFeatureLabel(feature)).toBe(label);
  });

  it("shows the latest few until asked for more, and says when nothing was sent", async () => {
    vi.spyOn(mailClient, "aiActivity").mockResolvedValue(Array.from({ length: 12 }, (_, index) => entry({ subject: `Thread ${index}` })));
    const { unmount } = render(<AiActivityList />);
    expect(await screen.findByText("Thread 9")).toBeInTheDocument();
    expect(screen.queryByText("Thread 10")).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Show 2 More" }));
    expect(screen.getByText("Thread 11")).toBeInTheDocument();
    unmount();

    vi.spyOn(mailClient, "aiActivity").mockResolvedValue([]);
    render(<AiActivityList />);
    expect(await screen.findByText("Nothing has been sent yet.")).toBeInTheDocument();
  });
});
