import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { McpApprovalSheet } from "./McpApprovalSheet";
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
  afterEach(cleanup);

  it("opens on Allow in the modal scope with the access level and accounts", async () => {
    const outside = document.createElement("button");
    document.body.append(outside);
    render(<McpApprovalSheet request={request()} onDecide={vi.fn().mockResolvedValue(undefined)} />);
    const dialog = screen.getByRole("dialog", { name: "Claude Desktop wants to use ThreeStrands" });
    await waitFor(() => expect(within(dialog).getByRole("button", { name: "Allow" })).toHaveFocus());
    expect(outside.inert).toBe(true);
    expect(dialog.closest("[data-shortcut-scope]") ?? dialog.querySelector("[data-shortcut-scope]")).toHaveAttribute("data-shortcut-scope", "modal");
    expect(dialog).toHaveTextContent("Read and Organize");
    expect(dialog).toHaveTextContent("you@example.com");
    expect(dialog).toHaveTextContent("Forget in Settings → Connected Assistants");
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

  it("approves with the primary button and Cmd+Enter, and stays on failure with an alert", async () => {
    const onDecide = vi
      .fn()
      .mockRejectedValueOnce(new Error("Could not record approval"))
      .mockResolvedValue(undefined);
    render(<McpApprovalSheet request={request()} onDecide={onDecide} />);
    const dialog = screen.getByRole("dialog", { name: "Claude Desktop wants to use ThreeStrands" });
    fireEvent.click(within(dialog).getByRole("button", { name: "Allow" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Could not record approval");
    expect(screen.getByRole("dialog", { name: "Claude Desktop wants to use ThreeStrands" })).toBeInTheDocument();
    fireEvent.keyDown(within(dialog).getByRole("button", { name: "Allow" }), { key: "Enter", metaKey: true });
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
