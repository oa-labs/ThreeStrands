import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { AssistantProposalDetail } from "./AssistantProposalDetail";
import { mailClient } from "./data/client";
import type { InboxAgentProposal } from "./domain";

const hygiene = {
  splits: [],
  onUnsubscribe: vi.fn(),
  onMute: vi.fn(),
  onNewSplit: vi.fn(),
  onArchiveAll: vi.fn(),
};

const proposal = (id: string, gentle?: string): InboxAgentProposal => ({
  id,
  agentId: "aging_replies",
  accountId: "you@example.com",
  threadId: `thread-${id}`,
  threadRevision: "1",
  threadSubject: `Subject ${id}`,
  threadSender: "Alice <alice@example.com>",
  threadLastReceivedAt: "2026-11-01T00:00:00Z",
  threadSnippet: "",
  threadUnread: false,
  threadStarred: false,
  kind: "draft_reply",
  state: "pending",
  headline: "",
  reason: "Waiting for a reply",
  payload: { replyDraft: `Full reply ${id}`, ...(gentle ? { gentleOutDraft: gentle } : {}) },
  evidence: [],
  createdAt: 0,
  updatedAt: 0,
} as InboxAgentProposal);

function view(p: InboxAgentProposal, onReviewDraft = vi.fn()) {
  const element = (next: InboxAgentProposal) => (
    <AssistantProposalDetail
      proposal={next}
      busy={false}
      showAccount={false}
      aiConfigured={false}
      onOpenThread={vi.fn()}
      onOpenTask={vi.fn()}
      onArchiveProposal={vi.fn()}
      onSaveToNoteAndArchive={vi.fn()}
      onCreateTask={vi.fn()}
      onReopenTask={vi.fn()}
      onReviewDraft={onReviewDraft}
      onDismiss={vi.fn()}
      senderHygiene={hygiene}
    />
  );
  const result = render(element(p));
  return { ...result, show: (next: InboxAgentProposal) => result.rerender(element(next)) };
}

describe("AssistantProposalDetail draft options", () => {
  beforeEach(() => { vi.spyOn(mailClient, "getThread").mockRejectedValue(new Error("none")); });
  afterEach(() => { cleanup(); vi.restoreAllMocks(); });

  it("reviews the quick check-in text only while that option is chosen", () => {
    const onReviewDraft = vi.fn();
    const p = proposal("a", "Still needed?");
    view(p, onReviewDraft);
    fireEvent.click(screen.getByRole("button", { name: "Review Draft" }));
    expect(onReviewDraft).toHaveBeenLastCalledWith(p, "Full reply a");
    fireEvent.click(screen.getByRole("button", { name: "Quick Check-In" }));
    fireEvent.click(screen.getByRole("button", { name: "Review Quick Check-In" }));
    expect(onReviewDraft).toHaveBeenLastCalledWith(p, "Still needed?");
  });

  it("returns to the full reply when another suggestion is selected", () => {
    const onReviewDraft = vi.fn();
    const first = proposal("a", "Still needed a?");
    const second = proposal("b", "Still needed b?");
    const { show } = view(first, onReviewDraft);
    fireEvent.click(screen.getByRole("button", { name: "Quick Check-In" }));
    expect(screen.getByRole("button", { name: "Quick Check-In" })).toHaveAttribute("aria-pressed", "true");
    show(second);
    expect(screen.getByRole("button", { name: "Full Reply" })).toHaveAttribute("aria-pressed", "true");
    fireEvent.click(screen.getByRole("button", { name: "Review Draft" }));
    expect(onReviewDraft).toHaveBeenLastCalledWith(second, "Full reply b");
  });
});
