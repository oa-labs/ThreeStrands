import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { SnoozeDialog } from "./SnoozeDialog";
import { snoozePresets } from "./snoozeTimes";

describe("SnoozeDialog", () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  it("rejects past dates, explains background behavior, and saves a future date", async () => {
    const save = vi.fn().mockResolvedValue(undefined);
    const close = vi.fn();
    render(<SnoozeDialog count={2} onSave={save} onClose={close} />);
    const input = screen.getByLabelText("Pick Date & Time");
    expect(input).toHaveAccessibleDescription(/ThreeStrands is running and online/);
    fireEvent.change(input, { target: { value: "2000-01-01T09:00" } });
    fireEvent.click(screen.getByRole("button", { name: "Snooze" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Choose a future return time");
    expect(save).not.toHaveBeenCalled();
    fireEvent.change(input, { target: { value: "2099-01-01T09:00" } });
    fireEvent.click(screen.getByRole("button", { name: "Snooze" }));
    await waitFor(() => expect(save).toHaveBeenCalledWith(new Date(2099, 0, 1, 9).toISOString()));
    await waitFor(() => expect(close).toHaveBeenCalled());
  });

  it("preserves a failed save for retry and preloads an existing snooze", async () => {
    const close = vi.fn();
    const save = vi.fn().mockRejectedValue(new Error("Storage unavailable"));
    render(<SnoozeDialog count={1} initialUntil="2099-01-01T09:00:00Z" onSave={save} onClose={close} />);
    expect(screen.getByRole("dialog", { name: "Reschedule Snooze" })).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "Tomorrow" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Storage unavailable");
    expect(close).not.toHaveBeenCalled();
  });

  it("focuses the form on open, exposes shortcut metadata, and triggers presets with l/t/w/m", async () => {
    const now = new Date(2026, 9, 15, 14, 0, 0, 0);
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(now);
    const expected = snoozePresets(now);

    for (const preset of expected) {
      const save = vi.fn().mockResolvedValue(undefined);
      const close = vi.fn();
      const { unmount } = render(<SnoozeDialog count={1} onSave={save} onClose={close} />);

      const input = screen.getByLabelText("Pick Date & Time");
      expect(input).toHaveAttribute("aria-keyshortcuts", "p");
      expect(input).not.toHaveFocus();
      expect(document.activeElement).toHaveClass("snooze-form");

      for (const item of expected) {
        expect(screen.getByRole("button", { name: item.label })).toHaveAttribute("aria-keyshortcuts", item.shortcut);
      }

      fireEvent.keyDown(document.activeElement!, { key: preset.shortcut });
      await waitFor(() => expect(save).toHaveBeenCalledWith(preset.at.toISOString()));
      await waitFor(() => expect(close).toHaveBeenCalledTimes(1));
      unmount();
    }
  });

  it("omits Later Today late at night and ignores l while keeping t/w/m active", async () => {
    const now = new Date(2026, 10, 2, 23, 45, 0, 0);
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(now);
    const save = vi.fn().mockResolvedValue(undefined);
    const close = vi.fn();
    render(<SnoozeDialog count={1} onSave={save} onClose={close} />);

    expect(screen.queryByRole("button", { name: "Later Today" })).not.toBeInTheDocument();
    fireEvent.keyDown(document.activeElement!, { key: "l" });
    expect(save).not.toHaveBeenCalled();

    const nextMonth = snoozePresets(now).find((preset) => preset.shortcut === "m")!;
    fireEvent.keyDown(document.activeElement!, { key: "m" });
    await waitFor(() => expect(save).toHaveBeenCalledWith(nextMonth.at.toISOString()));
    await waitFor(() => expect(close).toHaveBeenCalledTimes(1));
  });

  it("focuses Pick Date & Time with p and suspends single-key shortcuts inside the input", () => {
    const save = vi.fn().mockResolvedValue(undefined);
    const close = vi.fn();
    render(<SnoozeDialog count={1} onSave={save} onClose={close} />);

    const input = screen.getByLabelText("Pick Date & Time");
    expect(input).not.toHaveFocus();
    fireEvent.keyDown(document.activeElement!, { key: "p" });
    expect(input).toHaveFocus();

    for (const key of ["l", "t", "w", "m", "p"]) {
      fireEvent.keyDown(input, { key });
    }
    expect(save).not.toHaveBeenCalled();
    expect(close).not.toHaveBeenCalled();
  });

  it("ignores modified keys and ignores shortcuts while a save is in flight", async () => {
    let resolveSave!: () => void;
    const save = vi.fn(() => new Promise<void>((resolve) => { resolveSave = resolve; }));
    const close = vi.fn();
    render(<SnoozeDialog count={1} onSave={save} onClose={close} />);

    const target = document.activeElement!;
    fireEvent.keyDown(target, { key: "t", shiftKey: true });
    fireEvent.keyDown(target, { key: "t", ctrlKey: true });
    fireEvent.keyDown(target, { key: "t", metaKey: true });
    fireEvent.keyDown(target, { key: "t", altKey: true });
    expect(save).not.toHaveBeenCalled();

    fireEvent.keyDown(target, { key: "t" });
    expect(save).toHaveBeenCalledTimes(1);

    fireEvent.keyDown(target, { key: "w" });
    fireEvent.keyDown(target, { key: "m" });
    fireEvent.keyDown(target, { key: "p" });
    expect(save).toHaveBeenCalledTimes(1);

    await act(async () => { resolveSave(); });
    await waitFor(() => expect(close).toHaveBeenCalledTimes(1));
  });
});
