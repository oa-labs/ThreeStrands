import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ContactAddressField, EmailBadgeField, ContactLinksField } from "./ContactAddressField";
import { mailClient } from "./data/client";

afterEach(cleanup);
describe("email address paste cleanup", () => {
  it("cleans invitee addresses and ignores additional recipients in link headers", () => {
    const change = vi.fn();
    render(<EmailBadgeField label="Invitees" values={[]} onChange={change} />);
    fireEvent.paste(screen.getByRole("textbox", { name: "Invitees" }), { clipboardData: { getData: () => "mailto:jane+news@example.com?cc=hidden@example.com" } });
    expect(change).toHaveBeenCalledWith(["jane+news@example.com"]);
  });

  it("leaves pasted links to the link field", () => {
    const change = vi.fn();
    render(<ContactLinksField links={[]} onChange={change} />);
    const paste = new Event("paste", { bubbles: true, cancelable: true });
    Object.defineProperty(paste, "clipboardData", { value: { getData: () => "mailto:jane@example.com?subject=Hello" } });
    fireEvent(screen.getByRole("textbox"), paste);
    expect(paste.defaultPrevented).toBe(false);
    expect(change).not.toHaveBeenCalled();
  });

  it("cleans a copied link in contact addresses", () => {
    const change = vi.fn();
    render(<ContactAddressField addresses={[]} onChange={change} />);
    fireEvent.paste(screen.getByRole("textbox", { name: "Email Addresses" }), { clipboardData: { getData: () => "mailto:jane@example.com?subject=Hello" } });
    expect(change).toHaveBeenCalledWith(["jane@example.com"]);
  });
});

describe("names on email badges", () => {
  it("shows names given from outside and reports names the user adds", () => {
    const onNamesChange = vi.fn();
    const change = vi.fn();
    const { rerender } = render(<EmailBadgeField label="Attendees" values={["pete@example.com"]} knownNames={new Map([["pete@example.com", "Pete B"]])} onChange={change} onNamesChange={onNamesChange} />);
    expect(screen.getByText("Pete B")).toBeInTheDocument();
    fireEvent.paste(screen.getByRole("textbox", { name: "Attendees" }), { clipboardData: { getData: () => "Ann Lee <ann@example.com>" } });
    expect(change).toHaveBeenCalledWith(["pete@example.com", "ann@example.com"]);
    expect(onNamesChange).toHaveBeenLastCalledWith(new Map([["ann@example.com", "Ann Lee"]]));
    rerender(<EmailBadgeField label="Attendees" values={["pete@example.com", "ann@example.com"]} knownNames={new Map([["pete@example.com", "Pete B"]])} onChange={change} onNamesChange={onNamesChange} />);
    expect(screen.getByText("Ann Lee")).toBeInTheDocument();
  });
});

describe("group suggestions in the address field", () => {
  afterEach(() => { vi.restoreAllMocks(); });

  it("shows a group's chosen icon and color in its suggestion", async () => {
    vi.spyOn(mailClient, "listInviteeSuggestions").mockResolvedValue([]);
    vi.spyOn(mailClient, "listContactGroupRecipients").mockResolvedValue([{
      id: "group-board", name: "Board", color: "teal", icon: "briefcase",
      members: [{ contactId: "contact:ada", displayName: "Ada Park", email: "ada@example.com", addresses: ["ada@example.com"] }],
    }]);
    render(<EmailBadgeField label="Invitees" values={[]} onChange={() => {}} />);
    const input = screen.getByRole("textbox", { name: "Invitees" });
    fireEvent.focus(input);
    fireEvent.change(input, { target: { value: "board" } });
    const option = await screen.findByRole("option", { name: /Board/ });
    expect(option.querySelector("svg.lucide-briefcase")).not.toBeNull();
    expect((option.querySelector(".group-icon") as HTMLElement | null)?.style.color).not.toBe("");
  });
});

describe("address field layout", () => {
  it("sizes the entry field to its whole prompt so it wraps rather than cutting the prompt off", () => {
    render(<ContactAddressField addresses={["carolyn@example.com", "carolyn.long.name@example.com"]} onChange={() => {}} />);
    const input = screen.getByRole("textbox", { name: "Email Addresses" }) as HTMLInputElement;
    expect(Number(input.style.getPropertyValue("--placeholder-length"))).toBeGreaterThanOrEqual(input.placeholder.length);
  });
});
