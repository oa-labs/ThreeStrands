import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { useState, type ComponentProps } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { EventGuestColumn } from "./EventGuestColumn";
import { mailClient } from "./data/client";

type ColumnProps = ComponentProps<typeof EventGuestColumn>;

function renderColumn(props: Partial<ColumnProps> = {}) {
  return render(<EventGuestColumn invitees={[]} ownerAddress="you@example.com" onChange={vi.fn()} {...props} />);
}

function guestSection() {
  return screen.getByRole("region", { name: /guests?/ });
}

function guestRows() {
  return within(guestSection()).getAllByRole("listitem");
}

function guestRowAt(rows: HTMLElement[], index: number) {
  const row = rows[index];
  if (!row) throw new Error(`expected guest row ${index}`);
  return row;
}

describe("EventGuestColumn", () => {
  afterEach(() => { cleanup(); vi.restoreAllMocks(); });

  it("counts the owner as a guest and includes their answer in the summary", () => {
    renderColumn({
      invitees: ["ana@example.com", "ben@example.com", "cy@example.com", "dee@example.com"],
      attendeeResponses: {
        "ana@example.com": "accepted",
        "ben@example.com": "declined",
        "cy@example.com": "needsAction",
        // Dee has not answered, so she is not counted as awaiting.
      },
      ownerResponseStatus: "accepted",
    });
    expect(screen.getByRole("heading", { name: "5 guests" })).toBeInTheDocument();
    expect(guestSection()).toHaveTextContent("2 going, 1 not going, 1 awaiting");
    const rows = guestRows();
    expect(rows).toHaveLength(5);
    expect(within(guestRowAt(rows, 0)).getByText("You")).toBeInTheDocument();
    expect(within(guestRowAt(rows, 0)).getByText("Going")).toBeInTheDocument();
  });

  it("shows a lone owner as one guest with no summary", () => {
    renderColumn();
    expect(screen.getByRole("heading", { name: "1 guest" })).toBeInTheDocument();
    expect(guestSection()).not.toHaveTextContent(/going|awaiting/);
    expect(guestRows()).toHaveLength(1);
    expect(screen.getByRole("textbox", { name: "Invite People" })).toBeInTheDocument();
  });

  it("puts the owner first, then another organizer, then the rest in order", () => {
    renderColumn({
      invitees: ["ana@example.com", "boss@example.com", "cy@example.com"],
      attendeeNames: { "boss@example.com": "Boss Lady" },
      organizer: "BOSS@example.com",
    });
    const rows = guestRows();
    expect(rows).toHaveLength(4);
    expect(within(guestRowAt(rows, 0)).getByText("You")).toBeInTheDocument();
    expect(within(guestRowAt(rows, 0)).queryByText("Organizer")).not.toBeInTheDocument();
    expect(within(guestRowAt(rows, 1)).getByText("Boss Lady")).toBeInTheDocument();
    expect(within(guestRowAt(rows, 1)).getByText("Organizer")).toBeInTheDocument();
    expect(within(guestRowAt(rows, 2)).getByText("ana@example.com")).toBeInTheDocument();
    expect(within(guestRowAt(rows, 3)).getByText("cy@example.com")).toBeInTheDocument();
    // Neither the owner nor the organizer can be removed from their row.
    expect(within(guestRowAt(rows, 0)).queryByRole("button", { name: /^Remove/ })).not.toBeInTheDocument();
    expect(within(guestRowAt(rows, 1)).queryByRole("button", { name: /^Remove/ })).not.toBeInTheDocument();
    expect(within(guestRowAt(rows, 2)).getByRole("button", { name: "Remove ana@example.com" })).toBeInTheDocument();
  });

  it("labels the owner as organizer when they organize the event", () => {
    renderColumn({
      invitees: ["ana@example.com"],
      organizer: "You@Example.com",
    });
    const rows = guestRows();
    expect(rows).toHaveLength(2);
    expect(within(guestRowAt(rows, 0)).getByText("You")).toBeInTheDocument();
    expect(within(guestRowAt(rows, 0)).getByText("Organizer")).toBeInTheDocument();
    expect(within(guestSection()).getAllByText("Organizer")).toHaveLength(1);
    expect(screen.getByRole("heading", { name: "2 guests" })).toBeInTheDocument();
  });

  it("does not list the owner twice when the invitee list contains them", () => {
    renderColumn({ invitees: ["ana@example.com", "YOU@example.com", "you@example.com"] });
    const rows = guestRows();
    expect(rows).toHaveLength(2);
    expect(screen.getByRole("heading", { name: "2 guests" })).toBeInTheDocument();
    expect(within(guestRowAt(rows, 0)).queryByRole("button", { name: /^Remove/ })).not.toBeInTheDocument();
  });

  it("shows an organizer who is not in the invitee list", () => {
    renderColumn({
      invitees: ["ana@example.com"],
      attendeeNames: { "boss@example.com": "Boss Lady" },
      attendeeResponses: { "boss@example.com": "accepted" },
      organizer: "boss@example.com",
    });
    const rows = guestRows();
    expect(rows).toHaveLength(3);
    expect(screen.getByRole("heading", { name: "3 guests" })).toBeInTheDocument();
    expect(within(guestRowAt(rows, 1)).getByText("Boss Lady")).toBeInTheDocument();
    expect(within(guestRowAt(rows, 1)).getByText("Organizer")).toBeInTheDocument();
    expect(within(guestRowAt(rows, 1)).getByText("Going")).toBeInTheDocument();
    expect(within(guestRowAt(rows, 1)).queryByRole("button", { name: /^Remove/ })).not.toBeInTheDocument();
    expect(guestSection()).toHaveTextContent("1 going");
  });

  it("gives each RSVP badge its label as its accessible name", () => {
    renderColumn({
      invitees: ["ana@example.com", "ben@example.com", "cy@example.com", "dee@example.com", "eve@example.com"],
      attendeeResponses: {
        "ana@example.com": "accepted",
        "ben@example.com": "declined",
        "cy@example.com": "tentative",
        "dee@example.com": "needsAction",
      },
    });
    const rows = guestRows();
    const expected: [number, string, string][] = [
      [1, "Going", "accepted"],
      [2, "Not going", "declined"],
      [3, "Maybe", "tentative"],
      [4, "Awaiting", "needsAction"],
    ];
    for (const [index, label, status] of expected) {
      const badge = within(guestRowAt(rows, index)).getByText(label);
      expect(badge).toHaveAccessibleName(label);
      expect(badge).toHaveAttribute("data-response-status", status);
    }
    // Eve has not answered, so her row shows no badge.
    expect(guestRowAt(rows, 5).querySelector(".event-guest-response")).toBeNull();
    expect(within(guestRowAt(rows, 5)).queryByText(/going|maybe|awaiting/i)).not.toBeInTheDocument();
  });

  it("shows the address under a name only when another row shares it", () => {
    renderColumn({
      invitees: ["sam.one@example.com", "sam.two@example.com", "ana@example.com", "ben@example.com"],
      attendeeNames: {
        "sam.one@example.com": "Sam Smith",
        "sam.two@example.com": "Sam Smith",
        "ana@example.com": "Ana Diaz",
      },
    });
    const rows = guestRows();
    expect(within(guestRowAt(rows, 1)).getByText("Sam Smith")).toBeInTheDocument();
    expect(within(guestRowAt(rows, 1)).getByText("sam.one@example.com")).toBeInTheDocument();
    expect(within(guestRowAt(rows, 2)).getByText("sam.two@example.com")).toBeInTheDocument();
    // A unique name stands alone; no name falls back to the address.
    expect(within(guestRowAt(rows, 3)).getByText("Ana Diaz")).toBeInTheDocument();
    expect(within(guestRowAt(rows, 3)).queryByText("ana@example.com")).not.toBeInTheDocument();
    expect(within(guestRowAt(rows, 4)).getByText("ben@example.com")).toBeInTheDocument();
  });

  it("removes a guest by the name on their row", () => {
    const onChange = vi.fn();
    renderColumn({
      invitees: ["ana@example.com", "ben@example.com"],
      attendeeNames: { "ana@example.com": "Ana Diaz" },
      onChange,
    });
    fireEvent.click(within(guestRowAt(guestRows(), 1)).getByRole("button", { name: "Remove Ana Diaz" }));
    expect(onChange).toHaveBeenCalledWith(["ben@example.com"]);
  });

  it("keeps the remove button's space on your row so every response lines up", () => {
    renderColumn({ invitees: ["ana@example.com"], attendeeResponses: { "ana@example.com": "accepted" }, ownerResponseStatus: "accepted" });
    const rows = guestRows();
    const you = guestRowAt(rows, 0);
    const ana = guestRowAt(rows, 1);
    expect(within(you).queryByRole("button")).not.toBeInTheDocument();
    expect(you.lastElementChild).toHaveClass("event-guest-remove-slot");
    expect(you.lastElementChild).toHaveAttribute("aria-hidden", "true");
    expect(within(ana).getByRole("button", { name: /^Remove/ })).toBe(ana.lastElementChild);
    cleanup();
    // With no one to remove, no row reserves the space.
    renderColumn({ ownerResponseStatus: "accepted" });
    expect(guestRowAt(guestRows(), 0).querySelector(".event-guest-remove-slot")).toBeNull();
  });

  it("disables the add field and row remove buttons while disabled", () => {
    renderColumn({ invitees: ["ana@example.com"], disabled: true });
    expect(screen.getByRole("textbox", { name: "Invite People" })).toBeDisabled();
    expect(within(guestRowAt(guestRows(), 1)).getByRole("button", { name: "Remove ana@example.com" })).toBeDisabled();
  });

  it("adds a typed invitee as a row with no badge and removes it again", async () => {
    vi.spyOn(mailClient, "listInviteeSuggestions").mockResolvedValue([]);
    vi.spyOn(mailClient, "listContactGroupRecipients").mockResolvedValue([]);
    function StatefulColumn() {
      const [invitees, setInvitees] = useState<string[]>(["ana@example.com"]);
      return <EventGuestColumn invitees={invitees} ownerAddress="you@example.com" onChange={setInvitees} />;
    }
    render(<StatefulColumn />);
    expect(screen.getByRole("heading", { name: "2 guests" })).toBeInTheDocument();

    const input = screen.getByRole("textbox", { name: "Invite People" });
    fireEvent.change(input, { target: { value: "new@example.com" } });
    fireEvent.keyDown(input, { key: "Enter" });

    const matches = await within(guestSection()).findAllByText("new@example.com");
    const added = matches.find((match) => match.closest("li"));
    expect(added).toBeDefined();
    expect(screen.getByRole("heading", { name: "3 guests" })).toBeInTheDocument();
    const addedRow = added!.closest("li") as HTMLElement;
    expect(addedRow.querySelector(".event-guest-response")).toBeNull();

    fireEvent.click(within(addedRow).getByRole("button", { name: "Remove new@example.com" }));
    await vi.waitFor(() => expect(screen.getByRole("heading", { name: "2 guests" })).toBeInTheDocument());
    expect(guestRows().map((row) => row.textContent)).not.toContain("new@example.com");
  });

  it("lists each guest once, with one Remove, and Backspace in the empty field removes no one", () => {
    const onChange = vi.fn();
    renderColumn({ invitees: ["ana@example.com", "Bob"], onChange });
    expect(guestSection().querySelector(".recipient-chip")).toBeNull();
    expect(within(guestSection()).getAllByRole("button", { name: "Remove ana@example.com" })).toHaveLength(1);
    expect(screen.getByText("Bob").closest(".event-guest-row")).toHaveClass("invalid");
    expect(screen.getByText("ana@example.com").closest(".event-guest-row")).not.toHaveClass("invalid");

    fireEvent.keyDown(screen.getByRole("textbox", { name: "Invite People" }), { key: "Backspace" });
    expect(onChange).not.toHaveBeenCalled();
  });
});
