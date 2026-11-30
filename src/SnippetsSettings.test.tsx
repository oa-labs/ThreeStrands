import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { Snippet } from "./domain";
import { SnippetsSettings } from "./SnippetsSettings";

afterEach(cleanup);

describe("snippet settings cards", () => {
  it("starts the name and preview at the same card edge as the actions", () => {
    const snippet: Snippet = {
      id: "meet",
      name: "Meet",
      body: "<p>https://calendar.example/sam-rivera/meet</p>",
      createdAt: "2026-09-30T12:00:00Z",
    };
    render(
      <SnippetsSettings
        snippets={[snippet]}
        onCreate={vi.fn()}
        onUpdate={vi.fn()}
        onDelete={vi.fn()}
      />,
    );

    const card = screen.getByRole("listitem");
    const content = card.querySelector(".account-card-row");
    expect(content?.firstElementChild).toHaveClass("account-card-identity");
    expect(card.querySelector(".account-card-avatar")).toBeNull();
    expect(within(card).getByText("Meet")).toBeInTheDocument();
    expect(within(card).getByText("https://calendar.example/sam-rivera/meet")).toBeInTheDocument();
    expect(within(card).getByRole("button", { name: "Edit" })).toBeInTheDocument();
  });
});

describe("snippet settings delete confirmation", () => {
  const snippet: Snippet = { id: "meet", name: "Meet", body: "<p>Hello</p>", createdAt: "2026-09-30T12:00:00Z" };
  const setup = (onDelete = vi.fn().mockResolvedValue(undefined)) => {
    render(<SnippetsSettings snippets={[snippet]} onCreate={vi.fn()} onUpdate={vi.fn()} onDelete={onDelete} />);
    fireEvent.click(screen.getByRole("button", { name: "Delete" }));
    return onDelete;
  };

  it("asks first without deleting", () => {
    const onDelete = setup();
    const group = screen.getByRole("group", { name: "Confirm Delete Meet" });
    expect(group).toHaveTextContent("Delete this snippet?");
    expect(group).toHaveTextContent('"Meet" is removed from your snippets. This can\'t be undone.');
    expect(screen.getByRole("button", { name: "Cancel" })).toHaveFocus();
    expect(onDelete).not.toHaveBeenCalled();
  });

  it("keeps the snippet on Cancel and on Escape", () => {
    const onDelete = setup();
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("group", { name: "Confirm Delete Meet" })).toBeNull();
    expect(screen.getByRole("button", { name: "Delete" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Delete" }));
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("group", { name: "Confirm Delete Meet" })).toBeNull();
    expect(screen.getByText("Meet")).toBeInTheDocument();
    expect(onDelete).not.toHaveBeenCalled();
  });

  it("deletes once when confirmed", async () => {
    const onDelete = setup();
    fireEvent.click(screen.getByRole("button", { name: "Delete Snippet" }));
    await waitFor(() => expect(screen.queryByRole("group", { name: "Confirm Delete Meet" })).toBeNull());
    expect(onDelete).toHaveBeenCalledTimes(1);
    expect(onDelete).toHaveBeenCalledWith("meet");
  });

  it("shows an alert and keeps the snippet when deleting fails", async () => {
    const onDelete = setup(vi.fn().mockRejectedValue(new Error("Disk is full")));
    fireEvent.click(screen.getByRole("button", { name: "Delete Snippet" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Disk is full");
    expect(screen.getByText("Meet")).toBeInTheDocument();
    expect(onDelete).toHaveBeenCalledTimes(1);
  });
});
