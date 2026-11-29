import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { mailClient } from "./data/client";
import type { ContactProfile } from "./domain";
import { KeepInTouchSection } from "./KeepInTouchSection";

afterEach(() => { cleanup(); vi.restoreAllMocks(); });

const day = (offset: number) => { const now = new Date(); return new Date(now.getFullYear(), now.getMonth(), now.getDate() + offset, 12).toISOString(); };
const jane: ContactProfile = {
  id: "contact:jane@example.com", displayName: "Jane Doe", role: null, company: null, location: null, bio: null, notes: null, links: [], photoData: null,
  favorite: false, addresses: ["jane@example.com"], sentCount: 0, receivedCount: 0, lastInteractedAt: null, birthday: null,
  keepInTouch: { intervalDays: null, startedAt: null, snoozedUntil: null, snoozedAt: null, lastTouchAt: null }, keepInTouchDueAt: null,
};
const withReminder = (days: number, dueAt: string): ContactProfile => ({ ...jane, keepInTouch: { ...jane.keepInTouch, intervalDays: days, startedAt: day(-30) }, keepInTouchDueAt: dueAt });

describe("KeepInTouchSection errors", () => {
  it("shows the error when setting a frequency fails, reports no change, and recovers on a second try", async () => {
    const set = vi.spyOn(mailClient, "setKeepInTouch").mockRejectedValueOnce(new Error("Could not save the reminder")).mockResolvedValue([withReminder(30, day(30))]);
    const onChanged = vi.fn();
    render(<KeepInTouchSection profile={jane} onChanged={onChanged} />);
    const frequency = screen.getByRole("combobox", { name: "Frequency" });
    fireEvent.change(frequency, { target: { value: "30" } });
    expect(await screen.findByRole("alert")).toHaveTextContent("Could not save the reminder");
    expect(onChanged).not.toHaveBeenCalled();
    expect(screen.queryByText("Saved")).not.toBeInTheDocument();
    await waitFor(() => expect(frequency).toBeEnabled());
    fireEvent.change(frequency, { target: { value: "7" } });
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
