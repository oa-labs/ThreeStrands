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

  it("keeps the sample reader header in step: eyebrow rows and grouped actions on the subject row", () => {
    const { container } = render(<SampleInbox onConnectMail={vi.fn()} onArchive={vi.fn()} />);
    expect(container.querySelector(".thread-header .mailbox-heading-context")).not.toBeNull();
    expect(container.querySelector(".reader-header .reader-eyebrow")).not.toBeNull();
    const subjectRow = container.querySelector(".reader-header .subject-row");
    expect(subjectRow?.querySelector(".reader-actions")).not.toBeNull();
    expect(subjectRow?.querySelectorAll(".reader-action-group")).toHaveLength(2);
    expect(screen.getByRole("button", { name: "Archive (e)" })).toBeInTheDocument();
  });

  it("archives from the reader and restores the sample inbox from its empty state", () => {
    const onArchive = vi.fn();
    const onConnectMail = vi.fn();
    render(<SampleInbox onConnectMail={onConnectMail} onArchive={onArchive} />);

    for (let i = 0; i < 3; i++) {
      fireEvent.click(screen.getByRole("button", { name: "Archive (e)" }));
    }
    expect(onArchive).toHaveBeenCalledTimes(3);

    expect(screen.getByText("You’ve cleared the sample inbox.")).toBeInTheDocument();
    const emptyConnectButtons = screen.getAllByRole("button", { name: "Connect Mail Account" });
    fireEvent.click(emptyConnectButtons[0]!);
    expect(onConnectMail).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByRole("button", { name: "Restore Sample Inbox" }));
    expect(screen.getByRole("heading", { name: "Welcome to ThreeStrands" })).toBeInTheDocument();
  });

  it("renders a sample Context Panel preview with Brief, interactive Tasks, and Recent Emails", () => {
    render(<SampleInbox onConnectMail={vi.fn()} onArchive={vi.fn()} />);

    const panel = screen.getByRole("complementary", { name: "Conversation Context" });
    expect(within(panel).getByRole("region", { name: "Brief" })).toHaveTextContent(
      "Introduces keyboard navigation and the command palette across your inbox.",
    );
    const taskCheckbox = within(panel).getByRole("checkbox", { name: "Try archiving a sample conversation" });
    expect(taskCheckbox).not.toBeChecked();
    fireEvent.click(taskCheckbox);
    expect(taskCheckbox).toBeChecked();
    expect(within(panel).getByRole("region", { name: "Recent Emails" })).toHaveTextContent("Try keyboard triage");
  });
});
