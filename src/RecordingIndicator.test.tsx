import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { mailClient } from "./data/client";
import type { RecordingStatus } from "./domain";
import { RecordingIndicator } from "./RecordingIndicator";

const status = (overrides: Partial<RecordingStatus> = {}): RecordingStatus => ({
  state: "recording", recordingId: "r1", title: "Weekly Sync", eventRef: null, elapsedMs: 65_000, tracks: [],
  systemAudio: { kind: "available" }, systemAudioSilentWarning: false, lastStopReason: null, ...overrides,
});

function openPopover() {
  fireEvent.click(screen.getByRole("button", { name: /^Recording/ }));
}

describe("RecordingIndicator", () => {
  beforeEach(() => { vi.useFakeTimers(); vi.setSystemTime(new Date("2026-11-27T15:00:00Z")); });
  afterEach(() => { cleanup(); vi.useRealTimers(); });

  it("renders nothing while idle", () => {
    const { container } = render(<RecordingIndicator status={status({ state: "idle", recordingId: null })} onStop={vi.fn()} />);
    expect(container).toBeEmptyDOMElement();
  });

  it("shows the elapsed time inside the popover and advances it locally while recording", () => {
    render(<RecordingIndicator status={status()} onStop={vi.fn()} />);
    expect(screen.queryByRole("region", { name: "Recording Controls" })).not.toBeInTheDocument();
    openPopover();
    expect(screen.getByText("Weekly Sync")).toBeInTheDocument();
    expect(screen.getByRole("timer")).toHaveTextContent("1:05");
    act(() => { vi.advanceTimersByTime(3000); });
    expect(screen.getByRole("timer")).toHaveTextContent("1:08");
  });

  it("starts again from a newer state emitted by the recorder", () => {
    const { rerender } = render(<RecordingIndicator status={status()} onStop={vi.fn()} />);
    openPopover();
    act(() => { vi.advanceTimersByTime(5000); });
    rerender(<RecordingIndicator status={status({ elapsedMs: 120_000 })} onStop={vi.fn()} />);
    expect(screen.getByRole("timer")).toHaveTextContent("2:00");
    act(() => { vi.advanceTimersByTime(1000); });
    expect(screen.getByRole("timer")).toHaveTextContent("2:01");
  });

  it("keeps the paused elapsed time visible, omits live monitors, and offers Resume", () => {
    const onPause = vi.fn();
    const onResume = vi.fn();
    const { rerender } = render(
      <RecordingIndicator
        status={status({
          tracks: [
            { track: "mic", state: "active", signalActive: true },
            { track: "system", state: "active", signalActive: true },
          ],
        })}
        onStop={vi.fn()}
        onPause={onPause}
        onResume={onResume}
      />,
    );
    openPopover();
    expect(screen.getByLabelText("Microphone signal active")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Pause Recording" }));
    expect(onPause).toHaveBeenCalledOnce();

    rerender(
      <RecordingIndicator
        status={status({
          state: "paused",
          tracks: [
            { track: "mic", state: "active", signalActive: true },
            { track: "system", state: "active", signalActive: true },
          ],
        })}
        onStop={vi.fn()}
        onPause={onPause}
        onResume={onResume}
      />,
    );
    expect(screen.getByRole("timer")).toHaveTextContent("1:05 · Paused");
    act(() => { vi.advanceTimersByTime(10_000); });
    expect(screen.getByRole("timer")).toHaveTextContent("1:05 · Paused");
    expect(screen.queryByLabelText("Audio track signals")).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Resume Recording" }));
    expect(onResume).toHaveBeenCalledOnce();
  });

  it("stops the recording from Stop inside the popover", () => {
    const onStop = vi.fn();
    render(<RecordingIndicator status={status()} onStop={onStop} />);
    openPopover();
    screen.getByRole("button", { name: "Stop Recording" }).click();
    expect(onStop).toHaveBeenCalledOnce();
  });

  it("never takes focus when it appears", () => {
    const outside = document.createElement("button");
    document.body.append(outside);
    outside.focus();
    const { rerender } = render(<RecordingIndicator status={status({ state: "idle" })} onStop={vi.fn()} />);
    rerender(<RecordingIndicator status={status()} onStop={vi.fn()} />);
    expect(screen.getByRole("group", { name: "Recording" })).toBeInTheDocument();
    expect(outside).toHaveFocus();
    outside.remove();
  });

  it("closes the popover on Escape (returning focus to the trigger) and on outside mousedown", () => {
    render(<RecordingIndicator status={status()} onStop={vi.fn()} />);
    const trigger = screen.getByRole("button", { name: "Recording: Weekly Sync" });
    fireEvent.click(trigger);
    expect(screen.getByRole("region", { name: "Recording Controls" })).toBeInTheDocument();

    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("region", { name: "Recording Controls" })).not.toBeInTheDocument();
    expect(trigger).toHaveFocus();

    fireEvent.click(trigger);
    expect(screen.getByRole("region", { name: "Recording Controls" })).toBeInTheDocument();
    fireEvent.mouseDown(document.body);
    expect(screen.queryByRole("region", { name: "Recording Controls" })).not.toBeInTheDocument();
  });

  it("auto-opens on silent system audio without stealing focus and links to System Settings", () => {
    const outside = document.createElement("button");
    document.body.append(outside);
    outside.focus();
    const openSettings = vi.spyOn(mailClient, "openSystemAudioSettings").mockResolvedValue(undefined);
    render(
      <RecordingIndicator
        status={status({
          tracks: [
            { track: "mic", state: "active", signalActive: true },
            { track: "system", state: "active", signalActive: false },
          ],
          systemAudioSilentWarning: true,
        })}
        onStop={vi.fn()}
      />,
    );
    expect(screen.getByRole("region", { name: "Recording Controls" })).toBeInTheDocument();
    expect(outside).toHaveFocus();
    expect(screen.getByLabelText("Microphone signal active")).toBeInTheDocument();
    expect(screen.getByLabelText("System audio silent")).toBeInTheDocument();
    expect(screen.getByText("System audio is silent")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Check Permission" }));
    expect(openSettings).toHaveBeenCalledOnce();
    openSettings.mockRestore();
    outside.remove();
  });

  it("auto-opens on a Still recording nudge without taking focus, and hides it when paused", () => {
    const outside = document.createElement("button");
    document.body.append(outside);
    outside.focus();
    const { rerender } = render(<RecordingIndicator status={status({ stillRecordingNudge: true })} onStop={vi.fn()} />);
    expect(screen.getByRole("region", { name: "Recording Controls" })).toBeInTheDocument();
    expect(screen.getByRole("status")).toHaveTextContent("Still recording?");
    expect(outside).toHaveFocus();
    rerender(<RecordingIndicator status={status({ state: "paused", stillRecordingNudge: true })} onStop={vi.fn()} />);
    expect(screen.queryByText("Still recording?")).not.toBeInTheDocument();
    outside.remove();
  });
});
