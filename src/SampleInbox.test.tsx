import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { SampleInbox } from "./SampleInbox";

afterEach(cleanup);

describe("SampleInbox", () => {
  it("renders 3 sample threads without placeholder account labels or Set Up AI", () => {
    render(<SampleInbox onConnectMail={vi.fn()} onArchive={vi.fn()} />);

    const list = screen.getByRole("listbox", { name: "Inbox" });
    expect(within(list).getAllByRole("option")).toHaveLength(3);
    expect(screen.getByRole("heading", { name: "Welcome to ThreeStrands" })).toBeInTheDocument();
    expect(screen.queryByText("All accounts")).not.toBeInTheDocument();
    expect(screen.queryByText("default")).not.toBeInTheDocument();
    expect(screen.queryByText(/hello@threestrands\.local/i)).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Set Up AI" })).not.toBeInTheDocument();
  });

  it("supports j/k navigation, e archiving, Shift+E undo, and empty-state restore", () => {
    const onArchive = vi.fn();
    const onConnectMail = vi.fn();
    render(<SampleInbox onConnectMail={onConnectMail} onArchive={onArchive} />);

    fireEvent.keyDown(window, { key: "j" });
    expect(screen.getByRole("heading", { name: "Try keyboard triage" })).toBeInTheDocument();

    fireEvent.keyDown(window, { key: "k" });
    expect(screen.getByRole("heading", { name: "Welcome to ThreeStrands" })).toBeInTheDocument();

    fireEvent.keyDown(window, { key: "e" });
    expect(onArchive).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("heading", { name: "Try keyboard triage" })).toBeInTheDocument();

    fireEvent.keyDown(window, { key: "E", shiftKey: true });
    expect(screen.getByRole("heading", { name: "Welcome to ThreeStrands" })).toBeInTheDocument();

    fireEvent.keyDown(window, { key: "e" });
    fireEvent.keyDown(window, { key: "e" });
    fireEvent.keyDown(window, { key: "e" });

    expect(screen.getByText("You’ve triaged the sample inbox.")).toBeInTheDocument();
    const emptyConnectButtons = screen.getAllByRole("button", { name: "Connect Mail Account" });
    fireEvent.click(emptyConnectButtons[0]!);
    expect(onConnectMail).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByRole("button", { name: "Restore Sample Inbox" }));
    expect(screen.getByRole("heading", { name: "Welcome to ThreeStrands" })).toBeInTheDocument();
  });
});
