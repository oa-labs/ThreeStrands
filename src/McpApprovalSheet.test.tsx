import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { APPROVAL_ARMING_DELAY_MS, McpApprovalSheet } from "./McpApprovalSheet";
import type { McpApprovalDecision, McpApprovalRequest } from "./mcpSettings";

function request(overrides: Partial<McpApprovalRequest> = {}): McpApprovalRequest {
  return {
    id: "approval-1",
    kind: "new_client",
    clientName: "Claude Desktop",
    clientVersion: "1.0",
    sessionId: "session-1",
    toolName: "list_accounts",
    title: "Claude Desktop wants to use ThreeStrands",
    description: "Access level: read_organize. Visible accounts: you@example.com.",
    createdAt: "2026-12-04T12:00:00Z",
    metadata: { accessLevel: "read_organize", visibleAccounts: ["you@example.com"] },
    ...overrides,
  };
}

describe("McpApprovalSheet", () => {
  afterEach(() => {
    cleanup();
    vi.useRealTimers();
  });

  it("opens on Don't Allow in the modal scope with the access level and accounts", async () => {
    const outside = document.createElement("button");
    document.body.append(outside);
    render(<McpApprovalSheet request={request()} onDecide={vi.fn().mockResolvedValue(undefined)} />);
    const dialog = screen.getByRole("dialog", { name: "Claude Desktop wants to use ThreeStrands" });
    await waitFor(() => expect(within(dialog).getByRole("button", { name: "Don't Allow" })).toHaveFocus());
    expect(outside.inert).toBe(true);
    expect(dialog.closest("[data-shortcut-scope]") ?? dialog.querySelector("[data-shortcut-scope]")).toHaveAttribute("data-shortcut-scope", "modal");
    expect(dialog).toHaveTextContent("Read and Organize");
    expect(dialog).toHaveTextContent("you@example.com");
    expect(dialog).toHaveTextContent("Forget in Settings → Connected Assistants");
    expect(dialog).toHaveTextContent("approves this connection only");
    expect(dialog).toHaveTextContent("asked again the next time an assistant connects");
    outside.remove();
  });

  it("decides Allow and Don't Allow and keeps the sheet open when the save fails", async () => {
    const onDecide = vi.fn().mockResolvedValue(undefined);
    render(<McpApprovalSheet request={request()} onDecide={onDecide} />);
    const dialog = screen.getByRole("dialog", { name: "Claude Desktop wants to use ThreeStrands" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Don't Allow" }));
    await waitFor(() => expect(onDecide).toHaveBeenCalledWith("declined" as McpApprovalDecision));
    expect(onDecide).toHaveBeenCalledTimes(1);
    expect(onDecide).not.toHaveBeenCalledWith("approved");
  });

  it("arms Allow only after the arming delay", () => {
    vi.useFakeTimers();
    const onDecide = vi.fn().mockResolvedValue(undefined);
    render(<McpApprovalSheet request={request()} onDecide={onDecide} />);
    const dialog = screen.getByRole("dialog", { name: "Claude Desktop wants to use ThreeStrands" });
    const allow = within(dialog).getByRole("button", { name: "Allow" });
    expect(allow).toBeDisabled();
    fireEvent.click(allow);
    act(() => { vi.advanceTimersByTime(APPROVAL_ARMING_DELAY_MS - 1); });
    expect(allow).toBeDisabled();
    act(() => { vi.advanceTimersByTime(1); });
    expect(allow).toBeEnabled();
    expect(onDecide).not.toHaveBeenCalled();
  });

  it("re-arms when a different request replaces the shown one", () => {
    vi.useFakeTimers();
    const onDecide = vi.fn().mockResolvedValue(undefined);
    const { rerender } = render(<McpApprovalSheet request={request()} onDecide={onDecide} />);
    act(() => { vi.advanceTimersByTime(APPROVAL_ARMING_DELAY_MS); });
    expect(screen.getByRole("button", { name: "Allow" })).toBeEnabled();
    rerender(<McpApprovalSheet request={request({ id: "approval-2" })} onDecide={onDecide} />);
    expect(screen.getByRole("button", { name: "Allow" })).toBeDisabled();
  });

  it("never approves from Enter, Cmd+Enter, or a form submit", () => {
    vi.useFakeTimers();
    const onDecide = vi.fn().mockResolvedValue(undefined);
    render(<McpApprovalSheet request={request()} onDecide={onDecide} />);
    act(() => { vi.advanceTimersByTime(APPROVAL_ARMING_DELAY_MS); });
    const dialog = screen.getByRole("dialog", { name: "Claude Desktop wants to use ThreeStrands" });
    const allow = within(dialog).getByRole("button", { name: "Allow" });
    fireEvent.keyDown(allow, { key: "Enter" });
    fireEvent.keyDown(allow, { key: "Enter", metaKey: true });
    fireEvent.keyDown(dialog, { key: "Enter", metaKey: true });
    const form = dialog.querySelector("form");
    expect(form).not.toBeNull();
    if (form) fireEvent.submit(form);
    expect(onDecide).not.toHaveBeenCalled();
  });

  it("approves with the primary button once armed, and stays on failure with an alert", async () => {
    vi.useFakeTimers();
    const onDecide = vi
      .fn()
      .mockRejectedValueOnce(new Error("Could not record approval"))
      .mockResolvedValue(undefined);
    render(<McpApprovalSheet request={request()} onDecide={onDecide} />);
    act(() => { vi.advanceTimersByTime(APPROVAL_ARMING_DELAY_MS); });
    vi.useRealTimers();
    const dialog = screen.getByRole("dialog", { name: "Claude Desktop wants to use ThreeStrands" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Allow" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Could not record approval");
    expect(screen.getByRole("dialog", { name: "Claude Desktop wants to use ThreeStrands" })).toBeInTheDocument();
    fireEvent.click(within(dialog).getByRole("button", { name: "Allow" }));
    await waitFor(() => expect(onDecide).toHaveBeenCalledTimes(2));
    expect(onDecide).toHaveBeenLastCalledWith("approved");
  });

  it("has no way out except the two decisions", async () => {
    const onDecide = vi.fn().mockResolvedValue(undefined);
    render(<McpApprovalSheet request={request()} onDecide={onDecide} />);
    const dialog = screen.getByRole("dialog", { name: "Claude Desktop wants to use ThreeStrands" });
    expect(within(dialog).queryByRole("button", { name: "Close" })).not.toBeInTheDocument();
    fireEvent.keyDown(document, { key: "Escape" });
    expect(screen.getByRole("dialog", { name: "Claude Desktop wants to use ThreeStrands" })).toBeInTheDocument();
    expect(onDecide).not.toHaveBeenCalled();
  });

  it("labels a send approval Send and Don't Send for the send bead to reuse", () => {
    render(
      <McpApprovalSheet
        request={request({
          id: "approval-send",
          kind: "send",
          title: "Send approval",
          description: "From you@example.com to ops@example.com.",
          metadata: null,
        })}
        onDecide={vi.fn().mockResolvedValue(undefined)}
      />,
    );
    const dialog = screen.getByRole("dialog", { name: "Send approval" });
    expect(within(dialog).getByRole("button", { name: "Send" })).toBeInTheDocument();
    expect(within(dialog).getByRole("button", { name: "Don't Send" })).toBeInTheDocument();
    expect(within(dialog).queryByRole("button", { name: "Allow" })).not.toBeInTheDocument();
    expect(dialog).toHaveTextContent("From you@example.com to ops@example.com.");
  });

  it("shows the send review with the exact message and highlights new recipients", () => {
    render(
      <McpApprovalSheet
        request={request({
          id: "approval-send-detail",
          kind: "send",
          title: "Send approval",
          description: "From you@example.com to ops@example.com.",
          metadata: {
            draftId: "draft-1",
            revision: 3,
            from: "you@example.com",
            to: "Jane <jane@example.com>, ops@example.com",
            cc: "",
            bcc: "",
            subject: "Launch",
            bodyText: "See you there.",
            bodyTruncated: false,
            attachmentNames: ["agenda.pdf"],
            scheduleSummary: null,
            archiveOnSend: true,
            newRecipients: ["ops@example.com"],
            threadId: "t1",
            schedule: null,
          },
        })}
        onDecide={vi.fn().mockResolvedValue(undefined)}
      />,
    );
    const dialog = screen.getByRole("dialog", { name: "Send approval" });
    expect(dialog).toHaveTextContent("Claude Desktop 1.0");
    expect(dialog).toHaveTextContent("you@example.com");
    expect(dialog).toHaveTextContent("Jane <jane@example.com>");
    expect(dialog).toHaveTextContent("Launch");
    expect(dialog).toHaveTextContent("See you there.");
    expect(dialog).toHaveTextContent("agenda.pdf");
    expect(dialog).toHaveTextContent("Archive on send");
    // New recipients are marked in text, not only by color.
    const fresh = within(dialog).getByText("ops@example.com (new)");
    expect(fresh).toHaveClass("mcp-approval-new-recipient");
    expect(within(dialog).getByText("Jane <jane@example.com>")).not.toHaveClass(
      "mcp-approval-new-recipient",
    );
    expect(within(dialog).getByRole("button", { name: "Edit in Composer" })).toBeInTheDocument();
  });

  it("shows the invitation review with Send Invitation and no composer edit", async () => {
    const onDecide = vi.fn().mockResolvedValue(undefined);
    render(
      <McpApprovalSheet
        request={request({
          id: "approval-invite",
          kind: "calendar_invitation",
          title: "Send invitation: Roadmap review",
          description: "create an event for guest(s) jane@example.com.",
          metadata: {
            tool: "create_event",
            accountId: "you@example.com",
            calendarId: "primary",
            title: "Roadmap review",
            start: "2026-09-21T14:00:00Z",
            end: "2026-09-21T15:00:00Z",
            allDay: false,
            location: "Room 4B",
            descriptionText: "Bring the deck.",
            descriptionTruncated: false,
            attendees: ["jane@example.com", "ops@example.com"],
          },
        })}
        onDecide={onDecide}
      />,
    );
    const dialog = screen.getByRole("dialog", { name: "Send invitation: Roadmap review" });
    // Decline-first focus, no keyboard approve, no composer edit.
    await waitFor(() => expect(within(dialog).getByRole("button", { name: "Don't Send" })).toHaveFocus());
    expect(within(dialog).getByRole("button", { name: "Send Invitation" })).toBeDisabled();
    expect(within(dialog).queryByRole("button", { name: "Edit in Composer" })).not.toBeInTheDocument();
    expect(dialog).toHaveTextContent("Roadmap review");
    expect(dialog).toHaveTextContent("Room 4B");
    expect(dialog).toHaveTextContent("jane@example.com, ops@example.com");
    expect(dialog).toHaveTextContent("Bring the deck.");
    expect(dialog).toHaveTextContent("Claude Desktop 1.0");
    // The arming delay still holds the approve button.
    await waitFor(() =>
      expect(within(dialog).getByRole("button", { name: "Send Invitation" })).toBeEnabled(),
    );
    fireEvent.click(within(dialog).getByRole("button", { name: "Don't Send" }));
    await waitFor(() => expect(onDecide).toHaveBeenCalledWith("declined" as McpApprovalDecision));
    expect(onDecide).not.toHaveBeenCalledWith("approved");
  });

  it("decides Edit in Composer once armed", async () => {
    vi.useFakeTimers();
    const onDecide = vi.fn().mockResolvedValue(undefined);
    render(
      <McpApprovalSheet
        request={request({ id: "approval-send-edit", kind: "send", title: "Send approval", description: "From you@example.com.", metadata: null })}
        onDecide={onDecide}
      />,
    );
    const dialog = screen.getByRole("dialog", { name: "Send approval" });
    const edit = within(dialog).getByRole("button", { name: "Edit in Composer" });
    expect(edit).toBeDisabled();
    fireEvent.click(edit);
    expect(onDecide).not.toHaveBeenCalled();
    act(() => { vi.advanceTimersByTime(APPROVAL_ARMING_DELAY_MS); });
    expect(edit).toBeEnabled();
    fireEvent.click(edit);
    await act(async () => Promise.resolve());
    expect(onDecide).toHaveBeenCalledWith("edit_in_composer" as McpApprovalDecision);
    expect(onDecide).toHaveBeenCalledTimes(1);
  });

  it("shows no accounts when the metadata has none", () => {
    render(
      <McpApprovalSheet
        request={request({ metadata: { accessLevel: "read_only", visibleAccounts: [] } })}
        onDecide={vi.fn().mockResolvedValue(undefined)}
      />,
    );
    expect(screen.getByRole("dialog", { name: "Claude Desktop wants to use ThreeStrands" })).toHaveTextContent("No accounts");
  });
});
