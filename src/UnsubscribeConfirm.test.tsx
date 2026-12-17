import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Message } from "./domain";
import { UnsubscribeConfirm } from "./UnsubscribeConfirm";

const message: Message = {
  id: "m1",
  threadId: "t1",
  sender: "Acme Deals <deals@acme.example>",
  recipients: ["me@example.com"],
  sentAt: "2026-09-01T10:00:00Z",
  bodyHtml: "<p>Deals</p>",
  bodyText: "Deals",
  unread: false,
  attachments: [],
  unsubscribe: {
    methods: ["web"],
    listId: null,
    bodyLinkHost: "lists.example.com",
  },
};

describe("UnsubscribeConfirm", () => {
  afterEach(cleanup);

  it("explains a body-link unsubscribe and shows the host it will open", () => {
    const onConfirm = vi.fn().mockResolvedValue(undefined);
    render(<UnsubscribeConfirm message={message} onClose={vi.fn()} onConfirm={onConfirm} />);

    const dialog = screen.getByRole("dialog", { name: "Unsubscribe" });
    expect(within(dialog).getByText("lists.example.com")).toBeInTheDocument();
    expect(within(dialog).getByText(/no usable unsubscribe header/)).toBeInTheDocument();
    expect(within(dialog).getByText(/found an unsubscribe link in the message/)).toBeInTheDocument();
    expect(within(dialog).getByText(/will open/)).toBeInTheDocument();
    expect(
      within(dialog).queryByText(/open the sender's unsubscribe page/),
    ).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Open Unsubscribe Page" }));
    expect(onConfirm).toHaveBeenCalledOnce();
  });

  it("keeps the header wording when there is no body link", () => {
    render(
      <UnsubscribeConfirm
        message={{ ...message, unsubscribe: { methods: ["web"], listId: null, bodyLinkHost: null } }}
        onClose={vi.fn()}
        onConfirm={vi.fn().mockResolvedValue(undefined)}
      />,
    );
    const dialog = screen.getByRole("dialog", { name: "Unsubscribe" });
    expect(
      within(dialog).getByText(/open the sender's unsubscribe page in your default browser/),
    ).toBeInTheDocument();
    expect(within(dialog).queryByText(/no usable unsubscribe header/)).not.toBeInTheDocument();
  });

  it("focuses the unsubscribe action so Enter confirms it", () => {
    render(<UnsubscribeConfirm message={message} onClose={vi.fn()} onConfirm={vi.fn().mockResolvedValue(undefined)} />);
    expect(screen.getByRole("button", { name: "Open Unsubscribe Page" })).toHaveFocus();
  });

  it("does not focus a disabled action when the message has no unsubscribe method", () => {
    render(
      <UnsubscribeConfirm
        message={{ ...message, unsubscribe: { methods: [], listId: null, bodyLinkHost: null } }}
        onClose={vi.fn()}
        onConfirm={vi.fn().mockResolvedValue(undefined)}
      />,
    );
    expect(screen.getByRole("button", { name: "Open Unsubscribe Page" })).not.toHaveFocus();
  });
});
