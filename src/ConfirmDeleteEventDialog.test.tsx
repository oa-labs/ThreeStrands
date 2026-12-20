import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { ConfirmDeleteEventDialog } from "./ConfirmDeleteEventDialog";
import type { ScheduleEvent } from "./domain";

const repeatingEvent: ScheduleEvent = {
  id: "weekly-2",
  seriesId: "series-1",
  accountId: "me@example.com",
  calendarId: "primary",
  canEdit: true,
  title: "Weekly sync",
  attendees: ["jane@example.com"],
  start: "2099-09-28T13:00:00Z",
  end: "2099-09-28T13:30:00Z",
  allDay: false,
};

describe("ConfirmDeleteEventDialog", () => {
  it("opens with This Event selected, focuses Cancel, and updates copy and button style per scope", () => {
    const { rerender } = render(
      <div>
        <button type="button">Background control</button>
        <ConfirmDeleteEventDialog event={repeatingEvent} onClose={vi.fn()} onConfirm={vi.fn().mockResolvedValue(undefined)} />
      </div>,
    );
    const dialog = screen.getByRole("dialog", { name: "Delete Repeating Event" });
    expect(within(dialog).getByText("Weekly sync")).toBeVisible();
    const cancel = within(dialog).getByRole("button", { name: "Cancel" });
    expect(cancel).toHaveFocus();
    expect(screen.getByRole("button", { name: "Background control", hidden: true }).closest("[aria-hidden='true']")).not.toBeNull();

    const scopeGroup = within(dialog).getByRole("radiogroup", { name: "Delete scope" });
    expect(within(scopeGroup).getByRole("radio", { name: "This Event" })).toBeChecked();
    expect(within(scopeGroup).getByRole("radio", { name: "This and Following Events" })).not.toBeChecked();
    expect(within(scopeGroup).getByRole("radio", { name: "All Events" })).not.toBeChecked();

    expect(scopeGroup).toHaveAccessibleDescription("Only this occurrence will be removed from your calendar. Guests will be notified.");
    const instanceButton = within(dialog).getByRole("button", { name: "Delete Event" });
    expect(instanceButton).toHaveClass("btn-danger");
    expect(instanceButton).not.toHaveClass("btn-danger-strong");

    fireEvent.click(within(scopeGroup).getByRole("radio", { name: "This and Following Events" }));
    expect(scopeGroup).toHaveAccessibleDescription("This and all later occurrences will be removed from your calendar. Earlier occurrences stay. Guests will be notified.");
    const followingButton = within(dialog).getByRole("button", { name: "Delete Following Events" });
    expect(followingButton).toHaveClass("btn-danger");
    expect(followingButton).not.toHaveClass("btn-danger-strong");

    fireEvent.click(within(scopeGroup).getByRole("radio", { name: "All Events" }));
    expect(scopeGroup).toHaveAccessibleDescription("Every occurrence in this series, including past ones, will be removed from your calendar. Guests will be notified.");
    expect(within(dialog).getByRole("button", { name: "Delete All Events" })).toHaveClass("btn-danger-strong");

    rerender(
      <div>
        <button type="button">Background control</button>
        <ConfirmDeleteEventDialog event={{ ...repeatingEvent, attendees: [] }} onClose={vi.fn()} onConfirm={vi.fn().mockResolvedValue(undefined)} />
      </div>,
    );
    expect(within(dialog).getByRole("radiogroup", { name: "Delete scope" }))
      .toHaveAccessibleDescription("Every occurrence in this series, including past ones, will be removed from your calendar.");
  });

  it("closes on Escape and restores focus to the trigger", () => {
    const onClose = vi.fn();
    const trigger = document.createElement("button");
    document.body.appendChild(trigger);
    trigger.focus();
    const { unmount } = render(
      <ConfirmDeleteEventDialog event={repeatingEvent} onClose={onClose} onConfirm={vi.fn().mockResolvedValue(undefined)} />,
    );
    fireEvent.keyDown(window, { key: "Escape" });
    expect(onClose).toHaveBeenCalledOnce();
    unmount();
    expect(trigger).toHaveFocus();
    trigger.remove();
  });

  it("submits the chosen scope, disables controls while pending, and preserves scope on error", async () => {
    let rejectDelete: ((reason: Error) => void) | undefined;
    const onConfirm = vi.fn(() => new Promise<void>((_, reject) => { rejectDelete = reject; }));
    const onClose = vi.fn();
    render(
      <ConfirmDeleteEventDialog event={repeatingEvent} onClose={onClose} onConfirm={onConfirm} />,
    );
    const dialog = screen.getByRole("dialog", { name: "Delete Repeating Event" });
    fireEvent.click(within(dialog).getByRole("radio", { name: "This and Following Events" }));
    fireEvent.click(within(dialog).getByRole("button", { name: "Delete Following Events" }));

    expect(onConfirm).toHaveBeenCalledWith("following");
    expect(within(dialog).getByRole("button", { name: "Deleting…" })).toBeDisabled();
    expect(within(dialog).getByRole("button", { name: "Cancel" })).toBeDisabled();
    expect(within(dialog).getByRole("radio", { name: "All Events" })).toBeDisabled();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(onClose).not.toHaveBeenCalled();

    rejectDelete!(new Error("Network offline"));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Network offline");
    await waitFor(() => expect(within(dialog).getByRole("radio", { name: "This and Following Events" })).toBeChecked());
    expect(within(dialog).getByRole("button", { name: "Delete Following Events" })).toBeEnabled();
  });
});
