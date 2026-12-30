import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { mailClient } from "./data/client";
import type { ContactProfile } from "./domain";
import { KeepInTouchSection } from "./KeepInTouchSection";
import { contactProfile } from "./test/contactProfile";

afterEach(() => { cleanup(); vi.restoreAllMocks(); });

const day = (offset: number) => { const now = new Date(); return new Date(now.getFullYear(), now.getMonth(), now.getDate() + offset, 12).toISOString(); };
const jane: ContactProfile = contactProfile({ id: "contact:jane@example.com", displayName: "Jane Doe", addresses: ["jane@example.com"] });
const withReminder = (days: number, dueAt: string): ContactProfile => ({ ...jane, keepInTouch: { ...jane.keepInTouch, intervalDays: days, startedAt: day(-30) }, keepInTouchDueAt: dueAt });

describe("KeepInTouchSection errors", () => {
  it("shows the error when setting a frequency fails, reports no change, and recovers on a second try", async () => {
    const set = vi.spyOn(mailClient, "setKeepInTouch").mockRejectedValueOnce(new Error("Could not save the reminder")).mockResolvedValue([withReminder(30, day(30))]);
    const onChanged = vi.fn();
    render(<KeepInTouchSection profile={jane} onChanged={onChanged} />);
    fireEvent.click(screen.getByRole("button", { name: "Frequency: Off" }));
    fireEvent.click(screen.getByRole("menuitemradio", { name: "Monthly" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Could not save the reminder");
    expect(onChanged).not.toHaveBeenCalled();
    expect(screen.queryByText("Saved")).not.toBeInTheDocument();
    await waitFor(() => expect(screen.getByRole("button", { name: "Frequency: Off" })).toBeEnabled());
    fireEvent.click(screen.getByRole("button", { name: "Frequency: Off" }));
    fireEvent.click(screen.getByRole("menuitemradio", { name: "Weekly" }));
    await waitFor(() => expect(onChanged).toHaveBeenCalledTimes(1));
    expect(set).toHaveBeenLastCalledWith([jane.id], 7);
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(screen.getByText("Saved")).toBeInTheDocument();
  });

  it.each([
    ["Mark Contacted", "markContacted"],
    ["1 Week", "snoozeKeepInTouch"],
  ] as const)("shows the error and keeps the reminder when %s fails", async (label, method) => {
    const failing = vi.spyOn(mailClient, method).mockRejectedValue(new Error("Database busy"));
    const onChanged = vi.fn();
    render(<KeepInTouchSection profile={withReminder(14, day(-2))} onChanged={onChanged} />);
    if (label === "1 Week") fireEvent.click(screen.getByText("Snooze"));
    fireEvent.click(screen.getByRole("button", { name: label }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Database busy");
    expect(failing).toHaveBeenCalledTimes(1);
    expect(onChanged).not.toHaveBeenCalled();
    expect(screen.getByRole("status")).toHaveTextContent(/Overdue since/);
    expect(screen.getByRole("button", { name: label })).toBeEnabled();
  });

  it("sets a custom frequency from the dialog and shows the choice in the menu button", async () => {
    const set = vi.spyOn(mailClient, "setKeepInTouch").mockResolvedValue([withReminder(45, day(45))]);
    const onChanged = vi.fn();
    const { rerender } = render(<KeepInTouchSection profile={jane} onChanged={onChanged} />);
    fireEvent.click(screen.getByRole("button", { name: "Frequency: Off" }));
    expect(screen.getByRole("menuitemradio", { name: "Off" })).toHaveAttribute("aria-checked", "true");
    fireEvent.click(screen.getByRole("menuitemradio", { name: "Custom…" }));
    const dialog = await screen.findByRole("dialog", { name: "Custom Frequency" });
    const days = within(dialog).getByRole("spinbutton", { name: "Every N Days" });
    expect(days).toHaveFocus();
    fireEvent.change(days, { target: { value: "45" } });
    fireEvent.submit(within(dialog).getByRole("spinbutton", { name: "Every N Days" }).closest("form")!);
    await waitFor(() => expect(set).toHaveBeenCalledWith([jane.id], 45));
    expect(screen.queryByRole("dialog", { name: "Custom Frequency" })).not.toBeInTheDocument();
    rerender(<KeepInTouchSection profile={withReminder(45, day(45))} onChanged={onChanged} />);
    expect(screen.getByRole("button", { name: "Frequency: Every 45 Days" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Frequency: Every 45 Days" }));
    expect(screen.getByRole("menuitemradio", { name: "Custom…" })).toHaveAttribute("aria-checked", "true");
  });

  it("cancelling the custom frequency dialog writes nothing", async () => {
    const set = vi.spyOn(mailClient, "setKeepInTouch").mockResolvedValue([withReminder(45, day(45))]);
    render(<KeepInTouchSection profile={jane} onChanged={vi.fn()} />);
    fireEvent.click(screen.getByRole("button", { name: "Frequency: Off" }));
    fireEvent.click(screen.getByRole("menuitemradio", { name: "Custom…" }));
    const dialog = await screen.findByRole("dialog", { name: "Custom Frequency" });
    fireEvent.change(within(dialog).getByRole("spinbutton", { name: "Every N Days" }), { target: { value: "45" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("dialog", { name: "Custom Frequency" })).not.toBeInTheDocument();
    expect(set).not.toHaveBeenCalled();
  });

  it("snoozes until a date chosen in the dialog", async () => {
    const snooze = vi.spyOn(mailClient, "snoozeKeepInTouch").mockResolvedValue(withReminder(14, day(10)));
    render(<KeepInTouchSection profile={withReminder(14, day(-2))} onChanged={vi.fn()} />);
    fireEvent.click(screen.getByText("Snooze"));
    fireEvent.click(screen.getByRole("button", { name: "Until Date…" }));
    const dialog = await screen.findByRole("dialog", { name: "Snooze Until Date" });
    const pad = (value: number) => String(value).padStart(2, "0");
    const future = new Date();
    future.setDate(future.getDate() + 10);
    const until = `${future.getFullYear()}-${pad(future.getMonth() + 1)}-${pad(future.getDate())}`;
    fireEvent.change(within(dialog).getByLabelText("Until Date"), { target: { value: until } });
    fireEvent.submit(dialog.querySelector("form")!);
    await waitFor(() => expect(snooze).toHaveBeenCalledTimes(1));
    const firstCall = snooze.mock.calls[0];
    if (!firstCall) throw new Error("expected a snooze call");
    expect(firstCall[1]).toContain(until);
    expect(screen.queryByRole("dialog", { name: "Snooze Until Date" })).not.toBeInTheDocument();
  });

  it("shows the error when ending a snooze fails", async () => {
    const until = day(7);
    const snoozed: ContactProfile = { ...withReminder(14, until), keepInTouch: { ...withReminder(14, until).keepInTouch, snoozedUntil: until, snoozedAt: day(0) } };
    vi.spyOn(mailClient, "snoozeKeepInTouch").mockRejectedValue(new Error("Could not end snooze"));
    const onChanged = vi.fn();
    render(<KeepInTouchSection profile={snoozed} onChanged={onChanged} />);
    fireEvent.click(screen.getByRole("button", { name: "End Snooze" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Could not end snooze");
    expect(onChanged).not.toHaveBeenCalled();
    expect(within(screen.getByRole("region", { name: "Keep in Touch" })).getByRole("status")).toHaveTextContent(/Snoozed until/);
  });
});
