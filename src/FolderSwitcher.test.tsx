import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { FolderSwitcher } from "./FolderSwitcher";

function setup(onSelect = vi.fn()) {
  render(
    <div>
      <button type="button">Elsewhere</button>
      <FolderSwitcher selected="inbox" inboxUnreadCount={0} draftCount={0} outboxCount={0} onSelect={onSelect} />
    </div>,
  );
  const trigger = screen.getByRole("button", { name: /Choose folder, current folder/ });
  return { trigger, onSelect };
}

describe("FolderSwitcher", () => {
  afterEach(cleanup);

  it("opens, selects a folder and closes", () => {
    const { trigger, onSelect } = setup();
    fireEvent.click(trigger);
    expect(trigger).toHaveAttribute("aria-expanded", "true");
    fireEvent.click(screen.getByRole("button", { name: /Sent/ }));
    expect(onSelect).toHaveBeenCalledWith("sent");
    expect(screen.queryByRole("group", { name: "Folders" })).not.toBeInTheDocument();
  });

  it("closes on Escape and returns focus to the trigger", () => {
    const { trigger, onSelect } = setup();
    fireEvent.click(trigger);
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("group", { name: "Folders" })).not.toBeInTheDocument();
    expect(trigger).toHaveFocus();
    expect(onSelect).not.toHaveBeenCalled();
  });

  it("closes on an outside click but not on a click inside", () => {
    const { trigger, onSelect } = setup();
    fireEvent.click(trigger);
    fireEvent.mouseDown(screen.getByRole("group", { name: "Folders" }));
    expect(screen.getByRole("group", { name: "Folders" })).toBeInTheDocument();
    fireEvent.mouseDown(screen.getByRole("button", { name: "Elsewhere" }));
    expect(screen.queryByRole("group", { name: "Folders" })).not.toBeInTheDocument();
    expect(onSelect).not.toHaveBeenCalled();
  });
});
