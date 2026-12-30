import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { formatDateTime } from "./dateFormatting";
import { APPROVAL_ARMING_DELAY_MS } from "./McpApprovalSheet";
import { McpProposalDetail } from "./McpProposalDetail";
import type { McpProposal } from "./mcpSettings";

function sendProposal(overrides: Partial<McpProposal> = {}): McpProposal {
  return {
    id: "mcp-1",
    kind: "send_draft",
    state: "pending",
    accountId: "you@example.com",
    clientName: "Claude Desktop",
    clientVersion: "1.0",
    tokenId: "tok-1",
    tokenLabel: "Headless laptop",
    title: "Send draft: Hello",
    summary: "A staged send",
    reason: "Weekly update for the team",
    payloadJson: {
      draftId: "draft-1",
      revision: 3,
      from: "you@example.com",
      to: "Alex <alex@example.com>, new@example.com",
      cc: "Cc Person <cc@example.com>",
      bcc: "",
      subject: "Hello",
      bodyText: "Hi Alex,\nSee attached.",
      bodyTruncated: false,
      attachmentNames: ["a.pdf", "b.pdf"],
      scheduleSummary: "Scheduled for 2026-12-28 09:00 (America/New_York)",
      archiveOnSend: true,
      newRecipients: ["new@example.com"],
    },
    resultJson: null,
    error: null,
    createdAt: "2026-12-20T12:00:00Z",
    updatedAt: "2026-12-20T12:00:00Z",
    expiresAt: "2026-12-27T12:00:00Z",
    resolvedAt: null,
    ...overrides,
  };
}

function calendarProposal(overrides: Partial<McpProposal> = {}): McpProposal {
  return {
    ...sendProposal(),
    id: "mcp-cal-1",
    kind: "calendar_create",
    tokenId: null,
    tokenLabel: null,
    title: "Send invitation: Planning",
    reason: "Kickoff for the new plan",
    payloadJson: {
      tool: "create_event",
      accountId: "you@example.com",
      calendarId: "calendar-1",
      title: "Planning",
      start: "2026-12-28T15:00:00Z",
      end: "2026-12-28T16:00:00Z",
      allDay: false,
      location: "Room 4",
      descriptionText: "Bring the roadmap.",
      descriptionTruncated: false,
      attendees: ["alex@example.com", "bea@example.com"],
    },
    ...overrides,
  };
}

describe("McpProposalDetail", () => {
  afterEach(() => {
    cleanup();
    vi.useRealTimers();
  });

  it("shows the send header, recipients, attachments, delivery, and body", () => {
    const { container } = render(
      <McpProposalDetail proposal={sendProposal()} busy={false} showAccount onResolve={vi.fn()} />,
    );
    const card = screen.getByRole("article", { name: "Send draft: Hello" });
    expect(within(card).getByText("Send Draft")).toBeInTheDocument();
    expect(within(card).getByText("Claude Desktop")).toBeInTheDocument();
    expect(within(card).getByText("Headless laptop")).toBeInTheDocument();
    expect(within(card).getAllByText("you@example.com").length).toBeGreaterThan(0);
    expect(card.querySelector(".assistant-account-label")).toHaveTextContent("you@example.com");
    expect(within(card).getByRole("heading", { name: "Send draft: Hello" })).toBeInTheDocument();
    expect(within(card).getByText("Weekly update for the team")).toBeInTheDocument();
    expect(within(card).getByText("Alex <alex@example.com>")).toBeInTheDocument();
    expect(within(card).getByText("Cc Person <cc@example.com>")).toBeInTheDocument();
    expect(within(card).getByText("Hello")).toBeInTheDocument();
    expect(within(card).getByText(/2 attachments/)).toBeInTheDocument();
    expect(within(card).getByText(/Scheduled for 2026-12-28 09:00/)).toBeInTheDocument();
    expect(within(card).getByText(/Archive on send/)).toBeInTheDocument();
    const body = container.querySelector(".mcp-approval-body pre");
    expect(body).not.toBeNull();
    expect(body).toHaveTextContent("Hi Alex");
  });

  it("highlights (new) recipients with the approval chip class", () => {
    const { container } = render(
      <McpProposalDetail proposal={sendProposal()} busy={false} showAccount={false} onResolve={vi.fn()} />,
    );
    const chip = container.querySelector(".mcp-approval-new-recipient");
    expect(chip).not.toBeNull();
    expect(chip).toHaveTextContent("new@example.com (new)");
    expect(container.querySelector(".assistant-account-label")).toBeNull();
  });

  it("arms Send only after the delay and re-arms when the proposal changes", () => {
    vi.useFakeTimers();
    const onResolve = vi.fn().mockResolvedValue(true);
    const { rerender } = render(
      <McpProposalDetail proposal={sendProposal()} busy={false} showAccount={false} onResolve={onResolve} />,
    );
    const send = screen.getByRole("button", { name: "Send" });
    expect(send).toBeDisabled();
    fireEvent.click(send);
    act(() => { vi.advanceTimersByTime(APPROVAL_ARMING_DELAY_MS - 1); });
    expect(send).toBeDisabled();
    act(() => { vi.advanceTimersByTime(1); });
    expect(send).toBeEnabled();
    expect(onResolve).not.toHaveBeenCalled();

    rerender(
      <McpProposalDetail
        proposal={sendProposal({ id: "mcp-2" })}
        busy={false}
        showAccount={false}
        onResolve={onResolve}
      />,
    );
    expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
  });

  it("sends with the primary button once armed", async () => {
    vi.useFakeTimers();
    const onResolve = vi.fn().mockResolvedValue(true);
    render(<McpProposalDetail proposal={sendProposal()} busy={false} showAccount={false} onResolve={onResolve} />);
    act(() => { vi.advanceTimersByTime(APPROVAL_ARMING_DELAY_MS); });
    vi.useRealTimers();
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    await waitFor(() => expect(onResolve).toHaveBeenCalledWith("mcp-1", "approved"));
  });

  it("Edit in Composer resolves edit_in_composer and opens the draft", async () => {
    const onResolve = vi.fn().mockResolvedValue(true);
    const onOpenDraft = vi.fn();
    render(
      <McpProposalDetail
        proposal={sendProposal()}
        busy={false}
        showAccount={false}
        onResolve={onResolve}
        onOpenDraft={onOpenDraft}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Edit in Composer" }));
    await waitFor(() => expect(onResolve).toHaveBeenCalledWith("mcp-1", "edit_in_composer"));
    await waitFor(() => expect(onOpenDraft).toHaveBeenCalledWith("draft-1"));
  });

  it("Edit in Composer does not open a draft or add a duplicate alert when onResolve returns false", async () => {
    const onResolve = vi.fn().mockResolvedValue(false);
    const onOpenDraft = vi.fn();
    render(
      <McpProposalDetail
        proposal={sendProposal()}
        busy={false}
        showAccount={false}
        onResolve={onResolve}
        onOpenDraft={onOpenDraft}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Edit in Composer" }));
    await waitFor(() => expect(onResolve).toHaveBeenCalledWith("mcp-1", "edit_in_composer"));
    expect(onOpenDraft).not.toHaveBeenCalled();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("disables Edit in Composer when draftId or onOpenDraft is missing", () => {
    const onResolve = vi.fn().mockResolvedValue(true);
    const { rerender } = render(
      <McpProposalDetail
        proposal={sendProposal({ payloadJson: { subject: "No draft" } })}
        busy={false}
        showAccount={false}
        onResolve={onResolve}
        onOpenDraft={vi.fn()}
      />,
    );
    const editMissingDraft = screen.getByRole("button", { name: "Edit in Composer" });
    expect(editMissingDraft).toBeDisabled();
    fireEvent.click(editMissingDraft);
    expect(onResolve).not.toHaveBeenCalled();

    rerender(
      <McpProposalDetail
        proposal={sendProposal()}
        busy={false}
        showAccount={false}
        onResolve={onResolve}
      />,
    );
    const editMissingHandler = screen.getByRole("button", { name: "Edit in Composer" });
    expect(editMissingHandler).toBeDisabled();
    fireEvent.click(editMissingHandler);
    expect(onResolve).not.toHaveBeenCalled();
  });

  it.each([
    ["null", null],
    ["invalid JSON", "{not valid json"],
    ["array", ["a", "b"]],
    [
      "wrong-typed fields",
      {
        draftId: 123,
        from: 42,
        to: ["alex@example.com"],
        subject: false,
        bodyText: { nested: true },
        attachmentNames: [1, null, "ok.pdf"],
        newRecipients: "bad",
      },
    ],
  ])("handles malformed payloadJson (%s) without crashing", (_label, payloadJson) => {
    const onResolve = vi.fn().mockResolvedValue(true);
    render(
      <McpProposalDetail
        proposal={sendProposal({ payloadJson })}
        busy={false}
        showAccount={false}
        onResolve={onResolve}
        onOpenDraft={vi.fn()}
      />,
    );
    expect(screen.getByRole("article", { name: "Send draft: Hello" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Edit in Composer" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Don't Send" })).toBeEnabled();
  });

  it("Don't Send resolves declined without arming", async () => {
    const onResolve = vi.fn().mockResolvedValue(true);
    render(<McpProposalDetail proposal={sendProposal()} busy={false} showAccount={false} onResolve={onResolve} />);
    fireEvent.click(screen.getByRole("button", { name: "Don't Send" }));
    await waitFor(() => expect(onResolve).toHaveBeenCalledWith("mcp-1", "declined"));
  });

  it("shows an inline error when resolution fails and clears it on proposal change", async () => {
    const onResolve = vi.fn().mockRejectedValue(new Error("this proposal has expired"));
    const { rerender } = render(
      <McpProposalDetail proposal={sendProposal()} busy={false} showAccount={false} onResolve={onResolve} />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Don't Send" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("this proposal has expired");
    rerender(
      <McpProposalDetail
        proposal={sendProposal({ id: "mcp-2" })}
        busy={false}
        showAccount={false}
        onResolve={onResolve}
      />,
    );
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("renders a calendar_create proposal and arms Send Invitation", async () => {
    vi.useFakeTimers();
    const onResolve = vi.fn().mockResolvedValue(true);
    const { container } = render(
      <McpProposalDetail proposal={calendarProposal()} busy={false} showAccount={false} onResolve={onResolve} />,
    );
    const card = screen.getByRole("article", { name: "Send invitation: Planning" });
    expect(within(card).getByText("Calendar Invite")).toBeInTheDocument();
    expect(within(card).getByText(/calendar-1/)).toBeInTheDocument();
    expect(within(card).getByText("Planning")).toBeInTheDocument();
    expect(within(card).getByText(formatDateTime(new Date("2026-12-28T15:00:00Z")))).toBeInTheDocument();
    expect(within(card).getByText(formatDateTime(new Date("2026-12-28T16:00:00Z")))).toBeInTheDocument();
    expect(within(card).getByText("Room 4")).toBeInTheDocument();
    expect(within(card).getByText("alex@example.com, bea@example.com")).toBeInTheDocument();
    expect(container.querySelector(".mcp-approval-body pre")).toHaveTextContent("Bring the roadmap.");
    expect(screen.queryByRole("button", { name: "Edit in Composer" })).not.toBeInTheDocument();

    const send = screen.getByRole("button", { name: "Send Invitation" });
    expect(send).toBeDisabled();
    act(() => { vi.advanceTimersByTime(APPROVAL_ARMING_DELAY_MS); });
    expect(send).toBeEnabled();
    vi.useRealTimers();
    fireEvent.click(send);
    await waitFor(() => expect(onResolve).toHaveBeenCalledWith("mcp-cal-1", "approved"));
  });

  it("renders a calendar_update proposal with Send Invitation and Don't Send", () => {
    render(
      <McpProposalDetail
        proposal={calendarProposal({
          id: "mcp-cal-2",
          kind: "calendar_update",
          payloadJson: {
            tool: "update_event",
            accountId: "you@example.com",
            calendarId: "calendar-9",
            title: "Planning v2",
            start: "2026-12-29T15:00:00Z",
            end: "2026-12-29T16:30:00Z",
            location: "Room 9",
            descriptionText: "Updated agenda.",
            attendees: ["alex@example.com"],
            eventId: "event-1",
          },
        })}
        busy={false}
        showAccount={false}
        onResolve={vi.fn()}
      />,
    );
    expect(screen.getByText("Calendar Invite")).toBeInTheDocument();
    expect(screen.getByText("Planning v2")).toBeInTheDocument();
    expect(screen.getByText(/calendar-9/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Send Invitation" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Don't Send" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Edit in Composer" })).not.toBeInTheDocument();
  });
});
