import { useState } from "react";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { RecipientField } from "./RecipientField";
import { mailClient } from "./data/client";
import type { ContactGroupRecipients, ContactSuggestion } from "./domain";

const bob: ContactSuggestion = { email: "bob@example.com", displayName: "Bob", sentCount: 2, receivedCount: 0, lastInteractedAt: "", pinned: false, relatedTo: ["alice@example.com"] };
const props = { id: "to" as const, label: "To", value: "", account: "me@example.com", disabled: false, onChange: vi.fn() };
const context = { seeds: ["alice@example.com"], excluded: ["alice@example.com", "secret@example.com"] };
function deferred<T>() { let resolve!: (value: T) => void; const promise = new Promise<T>((done) => { resolve = done; }); return { promise, resolve }; }
const tick = () => act(async () => { await vi.advanceTimersByTimeAsync(150); });

describe("contextual recipient lookup", () => {
  beforeEach(() => { vi.useFakeTimers({ shouldAdvanceTime: true }); vi.spyOn(mailClient, "listContactGroupRecipients").mockResolvedValue([]); });
  afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.useRealTimers(); });

  it("pastes a mailto destination without importing link headers", () => {
    const change = vi.fn();
    render(<RecipientField {...props} onChange={change} />);
    fireEvent.paste(screen.getByRole("textbox", { name: "To" }), { clipboardData: { getData: () => "mailto:jane@example.com?bcc=hidden@example.com&subject=Hello" } });
    expect(change).toHaveBeenCalledWith("jane@example.com, ");
  });

  it("offers empty-input recommendations on focus and adds only the selected person", async () => {
    const lookup = vi.spyOn(mailClient, "listContactSuggestions").mockResolvedValue([bob]);
    const change = vi.fn();
    render(<RecipientField {...props} context={context} onChange={change} />);
    expect(lookup).not.toHaveBeenCalled();
    fireEvent.focus(screen.getByRole("textbox", { name: "To" }));
    await tick();
    expect(lookup).toHaveBeenLastCalledWith("me@example.com", "", 8, context);
    const option = screen.getByRole("option", { name: /Bob/ });
    expect(option).toHaveTextContent("Often emailed with alice@example.com");
    expect(change).not.toHaveBeenCalled();
    fireEvent.mouseDown(option);
    expect(change).toHaveBeenCalledWith("Bob <bob@example.com>, ");
  });

  it("keeps the open suggestions out of the Tab order so Tab leaves the field", async () => {
    vi.spyOn(mailClient, "listContactSuggestions").mockResolvedValue([bob]);
    const togglePin = vi.spyOn(mailClient, "pinContact").mockResolvedValue(undefined as never);
    render(<RecipientField {...props} context={context} />);
    act(() => screen.getByRole("textbox", { name: "To" }).focus()); await tick();
    const pin = screen.getByRole("button", { name: "Pin bob@example.com" });
    expect(pin).toHaveAttribute("tabindex", "-1");
    fireEvent.click(pin);
    expect(togglePin).toHaveBeenCalled();
  });

  it("invalidates old context and account results immediately, including during debounce", async () => {
    const old = deferred<ContactSuggestion[]>();
    const current = deferred<ContactSuggestion[]>();
    const lookup = vi.spyOn(mailClient, "listContactSuggestions").mockReturnValueOnce(old.promise).mockReturnValueOnce(current.promise);
    const view = render(<RecipientField {...props} context={context} />);
    const input = screen.getByRole("textbox", { name: "To" });
    act(() => input.focus()); await tick();
    const next = { seeds: ["carol@example.com"], excluded: ["carol@example.com"] };
    view.rerender(<RecipientField {...props} account="work@example.com" context={next} />);
    await act(async () => old.resolve([bob]));
    expect(screen.queryByRole("option", { name: /Bob/ })).not.toBeInTheDocument();
    await tick();
    expect(lookup).toHaveBeenLastCalledWith("work@example.com", "", 8, next);
    fireEvent.blur(input);
    await act(async () => current.resolve([bob]));
    expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
  });

  it("excludes recipients from every field and keeps Escape dismissal through a requery", async () => {
    vi.spyOn(mailClient, "listContactSuggestions").mockResolvedValue([bob, { ...bob, email: "secret@example.com", displayName: "Secret" }]);
    const view = render(<RecipientField {...props} context={context} />);
    const input = screen.getByRole("textbox", { name: "To" });
    act(() => input.focus()); await tick();
    expect(screen.queryByRole("option", { name: /Secret/ })).not.toBeInTheDocument();
    fireEvent.keyDown(input, { key: "Escape" });
    view.rerender(<RecipientField {...props} context={{ ...context, seeds: [...context.seeds, "dave@example.com"] }} />);
    await tick(); expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
  });

  it("falls back to ordinary search with no relationship reason after a lookup failure", async () => {
    const lookup = vi.spyOn(mailClient, "listContactSuggestions").mockRejectedValueOnce(new Error("index unavailable")).mockResolvedValue([bob]);
    vi.spyOn(console, "error").mockImplementation(() => {});
    render(<RecipientField {...props} context={context} />);
    fireEvent.change(screen.getByRole("textbox", { name: "To" }), { target: { value: "bob" } });
    await tick();
    expect(lookup).toHaveBeenLastCalledWith("me@example.com", "bob", 8);
    expect(screen.getByRole("option", { name: /Bob/ })).not.toHaveTextContent("Often emailed with");
  });
});

/** Keeps the field's text the way a composer does: the field reports each change and gets it back as `value`. */
function Host({ initial = "" }: { initial?: string }) {
  const [value, setValue] = useState(initial);
  return <RecipientField {...props} value={value} onChange={setValue} />;
}

describe("recipient field editing", () => {
  beforeEach(() => { vi.useFakeTimers({ shouldAdvanceTime: true }); vi.spyOn(mailClient, "listContactGroupRecipients").mockResolvedValue([]); });
  afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.useRealTimers(); });

  const jane: ContactSuggestion = { email: "jane@example.com", displayName: "Jane Doe", sentCount: 4, receivedCount: 1, lastInteractedAt: "2026-03-05T00:00:00Z", pinned: false };
  const board: ContactGroupRecipients = {
    id: "group-board", name: "Board", members: [
      { contactId: "contact:ada", displayName: "Ada Park", email: "ada@home.example", addresses: ["ada@home.example", "ada@work.example"] },
    ],
  };

  it("ignores outdated autocomplete responses during debounce and after clearing", async () => {
    const old = deferred<ContactSuggestion[]>();
    const current = deferred<ContactSuggestion[]>();
    const suggest = vi.spyOn(mailClient, "listContactSuggestions")
      .mockReturnValueOnce(old.promise).mockReturnValueOnce(current.promise);
    render(<Host />);
    const to = screen.getByRole("textbox", { name: "To" });
    fireEvent.change(to, { target: { value: "ja" } });
    await tick();
    fireEvent.change(to, { target: { value: "jo" } });
    await act(async () => { old.resolve([jane]); });
    expect(screen.queryByRole("option", { name: /Jane Doe/ })).not.toBeInTheDocument();
    await tick();
    expect(suggest).toHaveBeenCalledTimes(2);
    fireEvent.change(to, { target: { value: "" } });
    await act(async () => { current.resolve([jane]); });
    expect(screen.queryByRole("option", { name: /Jane Doe/ })).not.toBeInTheDocument();
  });

  it("keeps a fully typed address searchable until it is committed as a recipient", async () => {
    const lookup = vi.spyOn(mailClient, "listContactSuggestions").mockResolvedValue([jane]);
    render(<Host />);
    const to = screen.getByRole("textbox", { name: "To" });
    fireEvent.change(to, { target: { value: "jane@example.com" } });
    await tick();
    expect(lookup).toHaveBeenLastCalledWith("me@example.com", "jane@example.com", 8);
    fireEvent.mouseDown(screen.getByRole("option", { name: /Jane Doe/ }));
    await tick();
    expect(lookup).toHaveBeenLastCalledWith("me@example.com", "", 8, { seeds: ["jane@example.com"], excluded: ["jane@example.com"] });
    expect(screen.getByRole("button", { name: "Remove Jane Doe" })).toBeInTheDocument();
  });

  it("suggests a past correspondent from local history and fills the field on selection", async () => {
    const suggest = vi.spyOn(mailClient, "listContactSuggestions").mockResolvedValue([jane]);
    render(<Host />);
    const to = screen.getByRole("textbox", { name: "To" });

    fireEvent.change(to, { target: { value: "ja" } });
    await tick();
    expect(suggest).toHaveBeenCalledWith("me@example.com", "ja", 8);

    fireEvent.mouseDown(await screen.findByRole("option", { name: /Jane Doe/ }));
    expect(screen.getByRole("button", { name: "Remove Jane Doe" })).toBeInTheDocument();
    expect(to).toHaveValue("");
  });

  it("moves through group and contact suggestions with the arrow keys", async () => {
    vi.spyOn(mailClient, "listContactSuggestions").mockResolvedValue([{ ...jane, displayName: "Board Chair", email: "chair@example.com" }]);
    vi.spyOn(mailClient, "listContactGroupRecipients").mockResolvedValue([board]);
    render(<Host />);
    const to = screen.getByRole("textbox", { name: "To" });
    fireEvent.focus(to);
    fireEvent.change(to, { target: { value: "board" } });
    await tick();
    await screen.findByRole("option", { name: /Board Chair/ });
    fireEvent.keyDown(to, { key: "ArrowDown" });
    expect(to).toHaveAttribute("aria-activedescendant", "to-suggestion-0");
    fireEvent.keyDown(to, { key: "Enter" });
    expect(screen.getByRole("button", { name: "Remove Board Chair" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Remove Ada Park" })).not.toBeInTheDocument();
  });

  it("shows a group's chosen icon and color in its suggestion", async () => {
    vi.spyOn(mailClient, "listContactSuggestions").mockResolvedValue([]);
    vi.spyOn(mailClient, "listContactGroupRecipients").mockResolvedValue([{ ...board, color: "teal", icon: "briefcase" }]);
    render(<Host />);
    const to = screen.getByRole("textbox", { name: "To" });
    fireEvent.focus(to);
    fireEvent.change(to, { target: { value: "board" } });
    await tick();
    const option = await screen.findByRole("option", { name: /Board/ });
    expect(option.querySelector("svg.lucide-briefcase")).not.toBeNull();
    expect(option.querySelector(".group-icon")).not.toBeNull();
    expect((option.querySelector(".group-icon") as HTMLElement | null)?.style.color).not.toBe("");
  });

  it("pins a suggested contact without inserting it into the field", async () => {
    vi.spyOn(mailClient, "listContactSuggestions").mockResolvedValue([jane]);
    const pin = vi.spyOn(mailClient, "pinContact").mockResolvedValue();
    render(<Host />);
    const to = screen.getByRole("textbox", { name: "To" });

    fireEvent.change(to, { target: { value: "ja" } });
    await tick();
    await screen.findByRole("option", { name: /Jane Doe/ });

    fireEvent.click(screen.getByRole("button", { name: "Pin jane@example.com" }));
    expect(pin).toHaveBeenCalledWith("me@example.com", "jane@example.com", "Jane Doe");
    expect(to).toHaveValue("ja");
  });

  it("offers to pin a brand-new address that has no mail history at all", async () => {
    vi.spyOn(mailClient, "listContactSuggestions").mockResolvedValue([]);
    const pin = vi.spyOn(mailClient, "pinContact").mockResolvedValue();
    render(<Host />);
    const to = screen.getByRole("textbox", { name: "To" });

    fireEvent.change(to, { target: { value: "wife@example.com" } });
    await tick();

    fireEvent.mouseDown(await screen.findByRole("option", { name: /Pin wife@example.com as a contact/ }));

    expect(pin).toHaveBeenCalledWith("me@example.com", "wife@example.com", null);
    expect(screen.getByRole("button", { name: "Remove wife@example.com" })).toBeInTheDocument();
    expect(to).toHaveValue("");
  });

  it("shows a prefilled recipient as a badge immediately, with no mail history query needed", () => {
    const lookup = vi.spyOn(mailClient, "listContactSuggestions").mockResolvedValue([]);
    render(<Host initial="hello@threestrands.local" />);

    expect(screen.getByRole("button", { name: "Remove hello@threestrands.local" })).toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: "To" })).toHaveValue("");
    expect(lookup).not.toHaveBeenCalled();
  });

  it("removes a recipient badge via its remove button and via Backspace on an empty field", () => {
    render(<Host initial="a@example.com, b@example.com" />);

    fireEvent.click(screen.getByRole("button", { name: "Remove a@example.com" }));
    expect(screen.queryByRole("button", { name: "Remove a@example.com" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Remove b@example.com" })).toBeInTheDocument();

    fireEvent.keyDown(screen.getByRole("textbox", { name: "To" }), { key: "Backspace" });
    expect(screen.queryByRole("button", { name: "Remove b@example.com" })).not.toBeInTheDocument();
  });

  it("removes a newly added recipient without activating the first recipient's remove button", () => {
    render(<Host initial="original@example.com" />);
    const to = screen.getByRole("textbox", { name: "To" });

    fireEvent.change(to, { target: { value: "added@example.com" } });
    fireEvent.keyDown(to, { key: "Enter" });

    // The chip buttons must not be descendants of the input's label. Native
    // label activation would otherwise forward a click to the first button.
    expect(to.closest("label")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Remove added@example.com" }));

    expect(screen.getByRole("button", { name: "Remove original@example.com" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Remove added@example.com" })).not.toBeInTheDocument();
  });

  it("keeps typed text that isn't an address out of the badges, with a hint until it's edited", () => {
    vi.spyOn(mailClient, "listContactSuggestions").mockResolvedValue([]);
    render(<Host />);
    const to = screen.getByRole("textbox", { name: "To" });

    fireEvent.change(to, { target: { value: "Jane Doe" } });
    fireEvent.keyDown(to, { key: "," });
    expect(screen.queryByRole("button", { name: "Remove Jane Doe" })).not.toBeInTheDocument();
    expect(to).toHaveValue("Jane Doe");
    expect(to).toHaveAttribute("aria-invalid", "true");
    expect(screen.getByRole("alert")).toHaveTextContent("“Jane Doe” isn't an email address. Choose a contact or type a full address.");

    fireEvent.change(to, { target: { value: "Jane Doe <jane@example.com>" } });
    expect(to).not.toHaveAttribute("aria-invalid");
    fireEvent.keyDown(to, { key: "Enter" });
    expect(screen.getByRole("button", { name: "Remove Jane Doe" })).toBeInTheDocument();
    expect(to).toHaveValue("");
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();

    // Leaving the field keeps what was typed.
    fireEvent.change(to, { target: { value: "bob" } });
    fireEvent.blur(to);
    expect(to).toHaveValue("bob");
    expect(screen.getByRole("alert")).toHaveTextContent("“bob” isn't an email address.");
  });

  it("adds the addresses in a pasted list and leaves the rest to fix", () => {
    render(<Host />);
    const to = screen.getByRole("textbox", { name: "To" });
    fireEvent.paste(to, { clipboardData: { getData: () => "a@example.com, bob\nc@example.com" } });
    expect(screen.getByRole("button", { name: "Remove a@example.com" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Remove c@example.com" })).toBeInTheDocument();
    expect(to).toHaveValue("bob");
    expect(screen.getByRole("alert")).toHaveTextContent("“bob” isn't an email address.");
  });
});
