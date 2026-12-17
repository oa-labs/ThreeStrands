import { useState } from "react";
import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ContactGroupDetail, ContactGroupList, ContactMemberPicker } from "./ContactGroupViews";
import { mailClient } from "./data/client";
import type { ContactProfile, ContactGroup, ContactGroupSuggestion } from "./domain";
import { contactProfile } from "./test/contactProfile";

const profile = (id: string, name: string): ContactProfile => contactProfile({ id, displayName: name, addresses: [`${id}@example.com`] });
const profiles = [profile("alice", "Alice"), profile("carol", "Carol"), { ...profile("bob", "Bob"), addresses: ["bob@example.com", "bob-work@example.com"] }];
const group: ContactGroup = { id: "team", name: "Team", memberIds: ["alice"], createdAt: "", updatedAt: "" };
const tick = () => act(async () => { await vi.advanceTimersByTimeAsync(150); });
function deferred<T>() { let resolve!: (value: T) => void; const promise = new Promise<T>((done) => { resolve = done; }); return { promise, resolve }; }

describe("group edit dialog", () => {
  const detail = (update: (changes: { name: string; color: string | null; icon: string | null }) => Promise<boolean>, error?: string, styled?: ContactGroup) => <ContactGroupDetail group={styled ?? group} profiles={profiles} busy={false} error={error}
    onOpenContact={vi.fn()} onUpdate={update} onDelete={vi.fn()}
    onAddMembers={vi.fn()} onRemoveMember={vi.fn()} />;
  const openEdit = () => {
    const trigger = screen.getByRole("button", { name: "Edit…" });
    act(() => trigger.focus());
    fireEvent.click(trigger);
    return screen.getByRole("dialog", { name: "Edit Group" });
  };

  it("shows the name as a heading and saves an edited name exactly once", async () => {
    const update = vi.fn().mockResolvedValue(true);
    render(detail(update));
    expect(screen.getByRole("heading", { name: "Team" })).toBeInTheDocument();
    expect(screen.queryByRole("textbox", { name: "Group Name" })).not.toBeInTheDocument();

    const dialog = openEdit();
    const name = within(dialog).getByRole("textbox", { name: "Group Name" });
    expect(name).toHaveValue("Team");
    expect(name).toHaveFocus();
    expect((name as HTMLInputElement).selectionStart).toBe(0);
    expect((name as HTMLInputElement).selectionEnd).toBe("Team".length);
    fireEvent.change(name, { target: { value: "Directors" } });
    expect(name).toHaveValue("Directors");
    expect(update).not.toHaveBeenCalled();

    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await act(async () => {});

    expect(update).toHaveBeenCalledExactlyOnceWith({ name: "Directors", color: null, icon: null });
    expect(screen.queryByRole("dialog", { name: "Edit Group" })).not.toBeInTheDocument();
  });

  it("saves a picked color and icon with the name", async () => {
    const update = vi.fn().mockResolvedValue(true);
    render(detail(update));
    const dialog = openEdit();
    fireEvent.click(within(dialog).getByRole("radio", { name: "Teal" }));
    fireEvent.click(within(dialog).getByRole("radio", { name: "Briefcase" }));
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await act(async () => {});

    expect(update).toHaveBeenCalledExactlyOnceWith({ name: "Team", color: "teal", icon: "briefcase" });
    expect(screen.queryByRole("dialog", { name: "Edit Group" })).not.toBeInTheDocument();
  });

  it("opens on the group's current color and icon", () => {
    render(detail(vi.fn(), undefined, { ...group, color: "teal", icon: "briefcase" }));
    const dialog = openEdit();
    expect(within(dialog).getByRole("radio", { name: "Teal" })).toHaveAttribute("aria-checked", "true");
    expect(within(dialog).getByRole("radio", { name: "Briefcase" })).toHaveAttribute("aria-checked", "true");
    expect(within(within(dialog).getByRole("radiogroup", { name: "Color" })).getByRole("radio", { name: "Default" })).toHaveAttribute("aria-checked", "false");
  });

  it("writes nothing on Cancel or Escape and returns focus to the Edit button", async () => {
    const update = vi.fn().mockResolvedValue(true);
    render(detail(update));
    const dialog = openEdit();
    fireEvent.change(within(dialog).getByRole("textbox", { name: "Group Name" }), { target: { value: "Directors" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(update).not.toHaveBeenCalled();
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Edit…" })).toHaveFocus();

    const reopened = openEdit();
    fireEvent.change(within(reopened).getByRole("textbox", { name: "Group Name" }), { target: { value: "Directors" } });
    fireEvent.keyDown(window, { key: "Escape" });
    await act(async () => {});
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Edit…" })).toHaveFocus();
    expect(update).not.toHaveBeenCalled();
  });

  it("keeps the dialog open with the typed name and shows the error when the edit fails", async () => {
    const update = vi.fn().mockResolvedValue(false);
    const view = render(detail(update));
    const dialog = openEdit();
    const name = within(dialog).getByRole("textbox", { name: "Group Name" });
    fireEvent.change(name, { target: { value: "Directors" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await act(async () => {});
    // The workspace reports the failure through its error state after the call.
    view.rerender(detail(update, "A group named “Directors” already exists"));

    expect(update).toHaveBeenCalledExactlyOnceWith({ name: "Directors", color: null, icon: null });
    expect(screen.getByRole("dialog", { name: "Edit Group" })).toBeInTheDocument();
    expect(within(dialog).getByRole("textbox", { name: "Group Name" })).toHaveValue("Directors");
    expect(screen.getByRole("alert")).toHaveTextContent("already exists");
  });

  it("does not show an earlier action's error when the dialog opens", () => {
    render(detail(vi.fn(), "Could not delete the group"));
    openEdit();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("closes without saving when nothing changed and disables Save for a blank name", async () => {
    const update = vi.fn().mockResolvedValue(true);
    render(detail(update));
    let dialog = openEdit();
    fireEvent.click(within(dialog).getByRole("button", { name: "Save" }));
    await act(async () => {});
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(update).not.toHaveBeenCalled();

    dialog = openEdit();
    fireEvent.change(within(dialog).getByRole("textbox", { name: "Group Name" }), { target: { value: "  " } });
    expect(within(dialog).getByRole("button", { name: "Save" })).toBeDisabled();
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(update).not.toHaveBeenCalled();
  });
});

describe("new group dialog", () => {
  afterEach(() => { cleanup(); });

  it("focuses the name field, keeps the typed name on failure, and returns focus on Cancel", async () => {
    const create = vi.fn().mockResolvedValue(false);
    function Harness() {
      const [creating, setCreating] = useState(false);
      return <>
        <button type="button" onClick={() => setCreating(true)}>New Group</button>
        <ContactGroupList groups={[]} selectedId={null} busy={false} searching={false} creating={creating}
          onCreatingChange={setCreating} onSelect={vi.fn()} onCreate={create} />
      </>;
    }
    render(<Harness />);
    const trigger = screen.getByRole("button", { name: "New Group" });
    act(() => trigger.focus());
    fireEvent.click(trigger);

    const dialog = screen.getByRole("dialog", { name: "New Group" });
    const name = within(dialog).getByRole("textbox", { name: "Group Name" });
    expect(name).toHaveFocus();
    expect(within(dialog).getByRole("button", { name: "Create Group" })).toBeDisabled();
    fireEvent.change(name, { target: { value: "Family" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Create Group" }));
    await act(async () => {});

    expect(create).toHaveBeenCalledExactlyOnceWith("Family", { color: null, icon: null });
    expect(within(dialog).getByRole("textbox", { name: "Group Name" })).toHaveValue("Family");

    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(trigger).toHaveFocus();
    expect(create).toHaveBeenCalledTimes(1);
  });

  it("shows the workspace error only after this dialog submits", async () => {
    const create = vi.fn().mockResolvedValue(false);
    const list = (error: string | null) => <ContactGroupList groups={[]} selectedId={null} busy={false} searching={false} creating
      error={error} onCreatingChange={vi.fn()} onSelect={vi.fn()} onCreate={create} />;
    const view = render(list("Could not load groups"));
    const dialog = screen.getByRole("dialog", { name: "New Group" });
    expect(within(dialog).queryByRole("alert")).not.toBeInTheDocument();
    fireEvent.change(within(dialog).getByRole("textbox", { name: "Group Name" }), { target: { value: "Family" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Create Group" }));
    await act(async () => {});
    view.rerender(list("A group named “Family” already exists"));
    expect(within(dialog).getByRole("alert")).toHaveTextContent("already exists");
  });

  it("passes a picked color and icon to create", async () => {
    const create = vi.fn().mockResolvedValue(true);
    render(<ContactGroupList groups={[]} selectedId={null} busy={false} searching={false} creating
      onCreatingChange={vi.fn()} onSelect={vi.fn()} onCreate={create} />);
    const dialog = screen.getByRole("dialog", { name: "New Group" });
    fireEvent.change(within(dialog).getByRole("textbox", { name: "Group Name" }), { target: { value: "Family" } });
    fireEvent.click(within(dialog).getByRole("radio", { name: "Teal" }));
    fireEvent.click(within(dialog).getByRole("radio", { name: "Briefcase" }));
    fireEvent.click(within(dialog).getByRole("button", { name: "Create Group" }));
    await act(async () => {});

    expect(create).toHaveBeenCalledExactlyOnceWith("Family", { color: "teal", icon: "briefcase" });
  });
});

describe("group avatars", () => {
  afterEach(() => { cleanup(); });
  const styled: ContactGroup = { ...group, color: "teal", icon: "briefcase" };

  it("shows the chosen icon and color in the list avatar", () => {
    const { container } = render(<ContactGroupList groups={[styled]} selectedId={null} busy={false} searching={false} creating={false}
      onCreatingChange={vi.fn()} onSelect={vi.fn()} onCreate={vi.fn()} />);
    const avatar = container.querySelector(".contact-group-avatar") as HTMLElement | null;
    expect(avatar?.querySelector("svg.lucide-briefcase")).not.toBeNull();
    expect(avatar?.style.getPropertyValue("--group-color")).toBe("#1f9a8f");
  });

  it("shows the chosen icon and color in the detail avatar, and the defaults when unstyled", () => {
    const view = render(<ContactGroupDetail group={styled} profiles={profiles} busy={false}
      onOpenContact={vi.fn()} onUpdate={vi.fn()} onDelete={vi.fn()} onAddMembers={vi.fn()} onRemoveMember={vi.fn()} />);
    let avatar = view.container.querySelector(".contact-group-avatar.large") as HTMLElement | null;
    expect(avatar?.querySelector("svg.lucide-briefcase")).not.toBeNull();
    expect(avatar?.style.getPropertyValue("--group-color")).toBe("#1f9a8f");

    view.rerender(<ContactGroupDetail group={group} profiles={profiles} busy={false}
      onOpenContact={vi.fn()} onUpdate={vi.fn()} onDelete={vi.fn()} onAddMembers={vi.fn()} onRemoveMember={vi.fn()} />);
    avatar = view.container.querySelector(".contact-group-avatar.large") as HTMLElement | null;
    expect(avatar?.querySelector("svg.lucide-users")).not.toBeNull();
    expect(avatar?.style.getPropertyValue("--group-color")).toBe("");
  });
});

describe("group member recommendations", () => {
  beforeEach(() => vi.useFakeTimers({ shouldAdvanceTime: true }));
  afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.useRealTimers(); });
  const list = () => within(screen.getByRole("listbox", { name: "Contacts" }));

  it("ranks recommendations without selecting them or changing primary addresses", async () => {
    const rank = vi.spyOn(mailClient, "rankContactGroupCandidates").mockResolvedValue([{ id: "bob", relatedTo: ["alice@example.com"] }]);
    const add = vi.fn().mockResolvedValue(undefined);
    render(<ContactMemberPicker group={group} profiles={profiles} onAdd={add} onClose={() => {}} />);
    await tick();
    expect(screen.getByRole("combobox", { name: "Find Contacts to Add" })).toHaveAccessibleDescription();
    expect(rank).toHaveBeenLastCalledWith("team", [], []);
    expect(list().getAllByRole("option")[0]).toHaveAccessibleName("Bob");
    expect(list().getByRole("option", { name: "Bob" })).toHaveTextContent("bob@example.com");
    expect(screen.getByRole("button", { name: "Add Members" })).toBeDisabled();
    expect(add).not.toHaveBeenCalled();
    fireEvent.click(list().getByRole("option", { name: "Bob" }));
    await tick(); expect(rank).toHaveBeenLastCalledWith("team", ["bob"], []);
    fireEvent.click(screen.getByRole("button", { name: "Add 1 Member" }));
    expect(add).toHaveBeenCalledWith(["bob"], []);
  });

  it("ignores old responses after selection and retains the highlighted person on reorder", async () => {
    const old = deferred<ContactGroupSuggestion[]>();
    const rank = vi.spyOn(mailClient, "rankContactGroupCandidates").mockReturnValueOnce(old.promise).mockResolvedValue([]);
    render(<ContactMemberPicker group={group} profiles={profiles} onAdd={vi.fn()} onClose={() => {}} />);
    await tick();
    fireEvent.click(list().getByRole("option", { name: "Carol" }));
    await act(async () => old.resolve([{ id: "bob", relatedTo: ["alice@example.com"] }]));
    expect(list().getAllByRole("option")[0]).toHaveAccessibleName("Carol, selected");
    await tick(); expect(rank).toHaveBeenLastCalledWith("team", ["carol"], []);
    fireEvent.click(screen.getByRole("button", { name: "Unselect Carol" }));
    await tick(); expect(rank).toHaveBeenLastCalledWith("team", [], []);
  });

  it("keeps ordinary search and typed addresses when ranking fails", async () => {
    vi.spyOn(mailClient, "rankContactGroupCandidates").mockRejectedValue(new Error("offline index"));
    vi.spyOn(console, "error").mockImplementation(() => {});
    const add = vi.fn();
    render(<ContactMemberPicker group={group} profiles={profiles} onAdd={add} onClose={() => {}} />);
    await tick();
    const input=screen.getByRole("combobox", { name: "Find Contacts to Add" });
    fireEvent.change(input,{target:{value:"new@example.com"}});
    fireEvent.keyDown(input,{key:"Enter"}); await tick();
    expect(mailClient.rankContactGroupCandidates).toHaveBeenLastCalledWith("team", [], ["new@example.com"]);
    fireEvent.click(screen.getByRole("button", { name: "Add 1 Member" }));
    expect(add).toHaveBeenCalledWith([], ["new@example.com"]);
  });
});

describe("Add Members layout and interaction", () => {
  beforeEach(() => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    vi.spyOn(mailClient, "rankContactGroupCandidates").mockResolvedValue([]);
  });
  afterEach(() => { cleanup(); vi.restoreAllMocks(); vi.useRealTimers(); });

  it("keeps keyboard highlight distinct from selection and reports the pending count", () => {
    const add = vi.fn();
    render(<ContactMemberPicker group={group} profiles={profiles} onAdd={add} onClose={() => {}} />);
    const input = screen.getByRole("combobox", { name: "Find Contacts to Add" });
    expect(input).toHaveFocus();
    const list = screen.getByRole("listbox", { name: "Contacts" });
    expect(list).toHaveAttribute("aria-multiselectable", "true");
    const carol = within(list).getByRole("option", { name: "Carol" });
    expect(input).toHaveAttribute("aria-activedescendant", carol.id);
    expect(carol).toHaveAttribute("aria-selected", "false");
    fireEvent.keyDown(input, { key: "Enter" });
    expect(screen.getByRole("combobox", { name: "Find Contacts to Add" })).toBe(input);
    expect(input).toHaveFocus();
    expect(within(list).getByRole("option", { name: "Carol, selected" })).toHaveAttribute("aria-selected", "true");
    fireEvent.keyDown(input, { key: "ArrowDown" });
    const bob = within(list).getByRole("option", { name: "Bob" });
    expect(input).toHaveAttribute("aria-activedescendant", bob.id);
    expect(bob).toHaveAttribute("aria-selected", "false");
    fireEvent.keyDown(input, { key: "Enter" });
    expect(screen.getByRole("button", { name: "Add 2 Members" })).toBeEnabled();
    expect(add).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Unselect Bob" }));
    expect(screen.getByRole("button", { name: "Add 1 Member" })).toBeEnabled();
  });

  it("keeps reasons short and makes full named evidence visible for keyboard, hover, and touch selection", async () => {
    vi.mocked(mailClient.rankContactGroupCandidates).mockResolvedValue([{ id: "bob", relatedTo: ["alice@example.com", "carol@example.com", "unknown@example.net"] }]);
    render(<ContactMemberPicker group={group} profiles={profiles} onAdd={vi.fn()} onClose={() => {}} />);
    await tick();
    const input = screen.getByRole("combobox", { name: "Find Contacts to Add" });
    const bob = screen.getByRole("option", { name: "Bob" });
    expect(bob).toHaveTextContent("Often emailed with Alice and 2 others");
    expect(bob).not.toHaveTextContent("unknown@example.net");
    // Ranking preserves Carol's keyboard highlight; moving up exposes Bob's details.
    fireEvent.keyDown(input, { key: "ArrowUp" });
    expect(input).toHaveAccessibleDescription(/Alice \(alice@example.com\), Carol \(carol@example.com\), unknown@example.net/);
    const detailsId = input.getAttribute("aria-describedby")!.split(" ").at(-1)!;
    expect(document.getElementById(detailsId)).toBeVisible();
    fireEvent.keyDown(input, { key: "ArrowDown" });
    expect(input).not.toHaveAccessibleDescription(/unknown@example.net/);
    fireEvent.mouseEnter(bob);
    expect(input).toHaveAccessibleDescription(/unknown@example.net/);
    fireEvent.keyDown(input, { key: "ArrowDown" });
    fireEvent.click(bob); // Touch does not require a hover first.
    await tick();
    expect(input).toHaveAccessibleDescription(/unknown@example.net/);
    expect(screen.getByRole("button", { name: "Add 1 Member" })).toBeEnabled();
  });

  it("keeps the modal focus boundary, Escape dismissal, and focus restoration", () => {
    const add = vi.fn();
    function Harness() {
      const [open, setOpen] = useState(false);
      return <><button type="button" onClick={() => setOpen(true)}>Add Members</button>
        {open ? <ContactMemberPicker group={group} profiles={profiles} onAdd={add} onClose={() => setOpen(false)} /> : null}</>;
    }
    const { container } = render(<Harness />);
    const trigger = screen.getByRole("button", { name: "Add Members" });
    act(() => trigger.focus()); fireEvent.click(trigger);
    const modal = screen.getByRole("dialog", { name: "Add Members to Team" });
    expect(modal).toHaveAttribute("data-shortcut-scope", "modal");
    expect(container).toHaveAttribute("aria-hidden", "true");
    expect(container.inert).toBe(true);
    const input = screen.getByRole("combobox", { name: "Find Contacts to Add" });
    expect(input).toHaveFocus();
    fireEvent.keyDown(input, { key: "Enter" });
    const last = screen.getByRole("button", { name: "Add 1 Member" });
    act(() => last.focus()); fireEvent.keyDown(last, { key: "Tab" });
    const close = screen.getByRole("button", { name: "Close" });
    expect(close).toHaveFocus();
    fireEvent.keyDown(close, { key: "Tab", shiftKey: true });
    expect(last).toHaveFocus();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(trigger).toHaveFocus();
    expect(container).not.toHaveAttribute("aria-hidden");
    expect(add).not.toHaveBeenCalled();
  });

  it("preserves the selected badges after a failed add and keeps Cancel available", async () => {
    const add = vi.fn().mockRejectedValue(new Error("Could not save members"));
    const close = vi.fn();
    render(<ContactMemberPicker group={group} profiles={profiles} onAdd={add} onClose={close} />);
    fireEvent.click(screen.getByRole("option", { name: "Bob" }));
    fireEvent.click(screen.getByRole("button", { name: "Add 1 Member" }));
    await act(async () => {});
    expect(screen.getByRole("alert")).toHaveTextContent("Could not save members");
    expect(screen.getByRole("button", { name: "Unselect Bob" })).toBeVisible();
    expect(close).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(close).toHaveBeenCalledOnce();
  });
});
