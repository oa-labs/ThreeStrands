import { openUrl } from "@tauri-apps/plugin-opener";
import { act, cleanup, fireEvent, render, renderHook, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { GettingStartedPanel, useGettingStarted } from "./GettingStarted";
import {
  CORE_GETTING_STARTED_STEPS,
  GETTING_STARTED_STORAGE_KEY,
  readGettingStarted,
  saveGettingStarted,
} from "./gettingStartedSteps";

vi.mock("@tauri-apps/plugin-opener", () => ({ openUrl: vi.fn(() => Promise.resolve()) }));

const noFacts = { mailConnected: false, calendarConnected: false, aiReady: false };

beforeEach(() => localStorage.removeItem(GETTING_STARTED_STORAGE_KEY));
afterEach(() => {
  cleanup();
  vi.mocked(openUrl).mockClear();
});

describe("GettingStartedPanel", () => {
  it("shows core progress out of 3, highlights the next core step, and lists optional steps separately", () => {
    const onAction = vi.fn();
    render(
      <GettingStartedPanel
        state={{ completed: ["connectMail"], dismissed: false }}
        coreDone={false}
        onAction={onAction}
        onToggle={vi.fn()}
        onDismiss={vi.fn()}
      />,
    );
    const panel = screen.getByRole("region", { name: "Getting Started" });
    expect(within(panel).getByText(`1 of ${CORE_GETTING_STARTED_STEPS.length}`)).toHaveClass("context-count");
    const progress = within(panel).getByRole("progressbar", { name: "Getting Started progress" });
    expect(progress).toHaveAttribute("value", "1");
    expect(progress).toHaveAttribute("max", String(CORE_GETTING_STARTED_STEPS.length));

    const connect = within(panel).getByRole("listitem", { name: "Connect a mail account, done" });
    expect(within(connect).queryByRole("button", { name: "Add Account" })).toBeNull();

    const archive = within(panel).getByRole("listitem", { name: "Archive a conversation" });
    expect(within(archive).getByRole("button", { name: "Go to Inbox" })).toHaveClass("btn-primary");

    const calendar = within(panel).getByRole("listitem", { name: "Connect a calendar" });
    fireEvent.click(within(calendar).getByRole("button", { name: "Connect Calendar" }));
    expect(onAction).toHaveBeenCalledWith("connectCalendar");
  });

  it("counts the calendar step as core and mail steps as optional for a calendar-only user", () => {
    const onAction = vi.fn();
    render(
      <GettingStartedPanel
        calendarOnly
        state={{ completed: ["connectCalendar"], dismissed: false }}
        coreDone={false}
        onAction={onAction}
        onToggle={vi.fn()}
        onDismiss={vi.fn()}
      />,
    );
    const panel = screen.getByRole("region", { name: "Getting Started" });
    expect(within(panel).getByText("1 of 2")).toHaveClass("context-count");
    const progress = within(panel).getByRole("progressbar", { name: "Getting Started progress" });
    expect(progress).toHaveAttribute("max", "2");

    const calendar = within(panel).getByRole("listitem", { name: "Connect a calendar, done" });
    expect(within(calendar).queryByRole("button", { name: "Connect Calendar" })).toBeNull();

    const palette = within(panel).getByRole("listitem", { name: "Open the command palette" });
    expect(within(palette).getByRole("button", { name: "Open Command Palette" })).toBeInTheDocument();

    const mail = within(panel).getByRole("listitem", { name: "Connect a mail account" });
    fireEvent.click(within(mail).getByRole("button", { name: "Add Account" }));
    expect(onAction).toHaveBeenCalledWith("connectMail");
    expect(within(panel).getByRole("listitem", { name: "Archive a conversation" })).toBeInTheDocument();
  });

  it("opens step docs and the docs home in the system browser", () => {
    render(
      <GettingStartedPanel
        state={{ completed: [], dismissed: false }}
        coreDone={false}
        onAction={vi.fn()}
        onToggle={vi.fn()}
        onDismiss={vi.fn()}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Learn More: Set up AI assistance" }));
    expect(openUrl).toHaveBeenLastCalledWith("https://www.threestrands.app/docs/ai.html");
    fireEvent.click(screen.getByRole("button", { name: "Read the Docs" }));
    expect(openUrl).toHaveBeenLastCalledWith("https://www.threestrands.app/docs/index.html");
  });

  it("collapses and dismisses on request", () => {
    const onToggle = vi.fn();
    const onDismiss = vi.fn();
    render(
      <GettingStartedPanel
        state={{ completed: [], dismissed: false }}
        coreDone={false}
        onAction={vi.fn()}
        onToggle={onToggle}
        onDismiss={onDismiss}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Getting Started" }));
    expect(onToggle).toHaveBeenCalledTimes(1);
    fireEvent.click(screen.getByRole("button", { name: "Hide Getting Started" }));
    expect(onDismiss).toHaveBeenCalledTimes(1);
  });

  it("shows the completion state with remaining optional links and Done button", () => {
    const onAction = vi.fn();
    const onDismiss = vi.fn();
    render(
      <GettingStartedPanel
        state={{ completed: ["connectMail", "archive", "commandPalette"], dismissed: false }}
        coreDone={true}
        onAction={onAction}
        onToggle={vi.fn()}
        onDismiss={onDismiss}
      />,
    );
    const panel = screen.getByRole("region", { name: "Getting Started" });
    expect(within(panel).getByRole("heading", { name: "You’re All Set" })).toBeInTheDocument();
    expect(within(panel).getByText("You’ve got the basics down.")).toBeInTheDocument();
    fireEvent.click(within(panel).getByRole("button", { name: "Set Up AI" }));
    expect(onAction).toHaveBeenCalledWith("setUpAi");
    fireEvent.click(within(panel).getByRole("button", { name: "Done" }));
    expect(onDismiss).toHaveBeenCalledTimes(1);
  });
});

describe("useGettingStarted", () => {
  it("counts only core steps in remaining and checks off fact-backed steps as they become true", () => {
    const { result, rerender } = renderHook((facts) => useGettingStarted(facts), { initialProps: noFacts });
    expect(result.current.remaining).toBe(CORE_GETTING_STARTED_STEPS.length);
    rerender({ ...noFacts, mailConnected: true });
    expect(result.current.state.completed).toEqual(["connectMail"]);
    expect(result.current.remaining).toBe(CORE_GETTING_STARTED_STEPS.length - 1);
    rerender(noFacts);
    expect(result.current.state.completed).toEqual(["connectMail"]);
    expect(readGettingStarted().completed).toEqual(["connectMail"]);
  });

  it("counts only the calendar core steps in remaining for a calendar-only user", () => {
    const calendarFacts = { ...noFacts, calendarConnected: true, calendarOnly: true };
    const { result, rerender } = renderHook((facts) => useGettingStarted(facts), { initialProps: calendarFacts });
    expect(result.current.state.completed).toEqual(["connectCalendar"]);
    expect(result.current.remaining).toBe(1);
    expect(result.current.visible).toBe(true);
    act(() => result.current.complete("commandPalette"));
    expect(result.current.coreDone).toBe(true);
    expect(result.current.remaining).toBe(0);
    // Adding a mail account flips the split back to the mail core steps:
    // connectMail checks off by fact, leaving only Archive open.
    rerender({ ...noFacts, mailConnected: true, calendarConnected: true, calendarOnly: false });
    expect(result.current.coreDone).toBe(false);
    expect(result.current.remaining).toBe(1);
  });

  it("surfaces justCompletedCore when the last core step completes live, but not when already complete on mount", () => {
    const { result } = renderHook(() => useGettingStarted({ ...noFacts, mailConnected: true }));
    expect(result.current.justCompletedCore).toBe(false);
    act(() => result.current.complete("archive"));
    expect(result.current.coreDone).toBe(false);
    act(() => result.current.complete("commandPalette"));
    expect(result.current.coreDone).toBe(true);
    expect(result.current.justCompletedCore).toBe(true);
    expect(result.current.visible).toBe(false);
    expect(result.current.showPanel).toBe(true);
    act(() => result.current.dismiss());
    expect(result.current.showPanel).toBe(false);

    cleanup();
    saveGettingStarted({ completed: ["connectMail", "archive", "commandPalette"], dismissed: false });
    const mountedDone = renderHook(() => useGettingStarted({ ...noFacts, mailConnected: true }));
    expect(mountedDone.result.current.coreDone).toBe(true);
    expect(mountedDone.result.current.justCompletedCore).toBe(false);
    expect(mountedDone.result.current.showPanel).toBe(false);
  });
});
