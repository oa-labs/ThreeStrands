import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { useRef, useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { RecordingContext } from "./recordingContext";
import { RecordingIndicator } from "./RecordingIndicator";
import { recordingController } from "./test/recordingController";
import type { CommandContext } from "./commands";
import { ActionButton, CommandPalette, PALETTE_NOTE_LIMIT, FiltersButton, HoverTooltip, Modal, ShortcutHelp } from "./AppChrome";
import { useWorkspaceCommands } from "./workspaceCommands";

afterEach(cleanup);

const context = {
  mailbox: "inbox",
  selectedId: null,
  selectedArchived: false,
  selectedTrashed: false,
  canUnsubscribe: false,
  canNavigateMessages: false,
  canSendAndMarkDone: false,
  composerActive: false,
  canUndoSend: false,
  splitInboxCount: 0,
  aiSummaryAvailable: false,
  aiBriefEnabled: true,
  aiChatEnabled: true,
  aiReplyAssistEnabled: true,
  canUndoAction: false,
} as unknown as CommandContext;

describe("App chrome", () => {
  it("uses one tooltip label for the custom tooltip and native title fallback", () => {
    render(<HoverTooltip title="Refresh mail"><button aria-label="Refresh mail">Refresh</button></HoverTooltip>);

    expect(screen.getByRole("button", { name: "Refresh mail" })).toBeInTheDocument();
    expect(screen.getByRole("tooltip")).toHaveTextContent("Refresh mail");
    expect(screen.getByTitle("Refresh mail")).toHaveClass("tooltip-anchor");
  });

  it("opens filters, reports the selected filter, and closes on Escape back to the trigger", () => {
    const onToggleFilter = vi.fn();
    render(<FiltersButton activeFilters={new Set(["starred"])} onToggleFilter={onToggleFilter} />);

    // Icon-only so it fits beside Add Split on the title row; the name still carries the count.
    expect(screen.getByRole("button", { name: "Filters, 1 active" })).toHaveClass("btn-icon");
    expect(screen.getByRole("tooltip")).toHaveTextContent("Filters");
    fireEvent.click(screen.getByRole("button", { name: /Filters/ }));
    expect(screen.getByRole("menu", { name: "Filters" })).toBeInTheDocument();
    expect(screen.getByRole("menuitemcheckbox", { name: /Starred/ })).toHaveAttribute("aria-checked", "true");

    fireEvent.click(screen.getByRole("menuitemcheckbox", { name: /Unread/ }));
    expect(onToggleFilter).toHaveBeenCalledWith("unread");

    screen.getByRole("menuitemcheckbox", { name: /Unread/ }).focus();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("menu", { name: "Filters" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Filters/ })).toHaveFocus();
  });

  it("filters the command palette and executes a command", () => {
    const execute = vi.fn();
    const onClose = vi.fn();
    render(<CommandPalette context={context} execute={execute} onClose={onClose} />);

    const input = screen.getByRole("textbox", { name: "Filter Commands" });
    expect(input).toHaveAttribute("writingsuggestions", "false");
    fireEvent.change(input, { target: { value: "new message" } });
    const newMessage = screen.getByRole("button", { name: /New Message/ });
    expect(newMessage).toBeEnabled();

    fireEvent.click(newMessage);
    expect(execute).toHaveBeenCalledWith(expect.objectContaining({ id: "draft.new" }));
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it("lists the calendar shortcut that works while composing above the one that is off", () => {
    render(<CommandPalette context={{ ...context, composerActive: true }} execute={vi.fn()} onClose={vi.fn()} />);
    fireEvent.change(screen.getByRole("textbox", { name: "Filter Commands" }), { target: { value: "toggle" } });

    const working = screen.getByRole("button", { name: /Show \/ Hide Calendar/ });
    const off = screen.getByRole("button", { name: /Toggle Schedule/ });
    expect(working).toBeEnabled();
    expect(within(working).getByText("Ctrl+Shift+T").tagName).toBe("KBD");
    expect(off).toBeDisabled();
    expect(working.compareDocumentPosition(off) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it("finds a command by its extra search terms", () => {
    render(<CommandPalette context={context} execute={vi.fn()} onClose={vi.fn()} />);
    const input = screen.getByRole("textbox", { name: "Filter Commands" });

    for (const query of ["new task", "create task", "task from email"]) {
      fireEvent.change(input, { target: { value: query } });
      expect(screen.getByRole("button", { name: /Add Task From Conversation/ })).toBeInTheDocument();
    }
    fireEvent.change(input, { target: { value: "new widget" } });
    expect(screen.queryByRole("button", { name: /Add Task From Conversation/ })).not.toBeInTheDocument();
  });

  it("lists notes matching the typed text below the commands and opens one", async () => {
    vi.useFakeTimers();
    try {
      const searchNotes = vi.fn(async (_query: string, limit: number) => [
        { trashed: false, id: "n1", title: "Budget review", dailyDate: null, matchSnippet: "the \u0001budget\u0002 for Q3" },
        { trashed: false, id: "daily:2026-11-09", title: "2026-11-09", dailyDate: "2026-11-09", matchSnippet: "\u0001budget\u0002 call" },
      ].slice(0, limit));
      const onOpenNote = vi.fn();
      const onClose = vi.fn();
      render(<CommandPalette context={context} execute={vi.fn()} onClose={onClose} searchNotes={searchNotes} onOpenNote={onOpenNote} />);
      const input = screen.getByRole("textbox", { name: "Filter Commands" });

      fireEvent.change(input, { target: { value: "  budget " } });
      expect(searchNotes).not.toHaveBeenCalled();
      await act(async () => { await vi.advanceTimersByTimeAsync(200); });
      expect(searchNotes).toHaveBeenCalledTimes(1);
      expect(searchNotes).toHaveBeenCalledWith("budget", PALETTE_NOTE_LIMIT);

      const notes = screen.getByRole("region", { name: "Notes" });
      const daily = within(notes).getByRole("button", { name: /Monday, November 9, 2026/ });
      expect(within(notes).getByRole("button", { name: /Budget review/ })).toBeInTheDocument();
      expect(within(daily).getByText("budget").tagName).toBe("MARK");

      fireEvent.click(daily);
      expect(onOpenNote).toHaveBeenCalledWith("daily:2026-11-09");
      expect(onClose).toHaveBeenCalledTimes(1);
    } finally {
      vi.useRealTimers();
    }
  });

  it("drops note results when the text is cleared or the search fails", async () => {
    vi.useFakeTimers();
    try {
      const searchNotes = vi.fn().mockResolvedValueOnce([{ id: "n1", title: "Plan", dailyDate: null, matchSnippet: "plan" }]).mockRejectedValueOnce(new Error("index busy"));
      const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
      render(<CommandPalette context={context} execute={vi.fn()} onClose={vi.fn()} searchNotes={searchNotes} onOpenNote={vi.fn()} />);
      const input = screen.getByRole("textbox", { name: "Filter Commands" });

      fireEvent.change(input, { target: { value: "plan" } });
      await act(async () => { await vi.advanceTimersByTimeAsync(200); });
      expect(screen.getByRole("region", { name: "Notes" })).toBeInTheDocument();

      fireEvent.change(input, { target: { value: "" } });
      expect(screen.queryByRole("region", { name: "Notes" })).not.toBeInTheDocument();

      fireEvent.change(input, { target: { value: "plans" } });
      await act(async () => { await vi.advanceTimersByTimeAsync(200); });
      expect(screen.queryByRole("region", { name: "Notes" })).not.toBeInTheDocument();
      expect(searchNotes).toHaveBeenCalledTimes(2);
      warn.mockRestore();
    } finally {
      vi.useRealTimers();
    }
  });

  it("shows readable shortcut keys in the command palette", () => {
    render(<CommandPalette context={context} execute={vi.fn()} onClose={vi.fn()} />);
    const input = screen.getByRole("textbox", { name: "Filter Commands" });

    fireEvent.change(input, { target: { value: "command palette" } });
    const palette = screen.getByRole("button", { name: /Command Palette/ });
    expect(within(palette).getByText("Ctrl+K").tagName).toBe("KBD");
    expect(palette).not.toHaveTextContent("Mod");

    fireEvent.change(input, { target: { value: "go to inbox" } });
    const inbox = screen.getByRole("button", { name: /Go to Inbox/ });
    expect(within(inbox).getByText("g").tagName).toBe("KBD");
    expect(within(inbox).getByText("then").tagName).toBe("SMALL");
    expect(within(inbox).getByText("i").tagName).toBe("KBD");

    fireEvent.change(input, { target: { value: "font size" } });
    const increase = screen.getByRole("button", { name: /Increase Font Size/ });
    expect(within(increase).getByText("Ctrl+=")).toBeInTheDocument();
    expect(within(increase).getByText("Ctrl++")).toBeInTheDocument();
    expect(within(screen.getByRole("button", { name: /Decrease Font Size/ })).getByText("Ctrl+-")).toBeInTheDocument();
  });

  it("shows a shortcut that repeats a key as two distinct steps", () => {
    const consoleError = vi.spyOn(console, "error").mockImplementation(() => {});
    try {
      render(<CommandPalette context={context} execute={vi.fn()} onClose={vi.fn()} />);
      fireEvent.change(screen.getByRole("textbox", { name: "Filter Commands" }), { target: { value: "go to goals" } });
      const goals = screen.getByRole("button", { name: /Go to Goals/ });
      expect(within(goals).getAllByText("g").map((key) => key.tagName)).toEqual(["KBD", "KBD"]);
      expect(within(goals).getByText("then").tagName).toBe("SMALL");
      expect(consoleError.mock.calls.filter((args) => String(args[0]).includes("same key"))).toEqual([]);
    } finally {
      consoleError.mockRestore();
    }
  });

  it("renders shortcut help and reusable action buttons", () => {
    const action = vi.fn();
    const close = vi.fn();
    const view = render(<ActionButton label="Refresh" shortcut="r" onClick={action}>↻</ActionButton>);

    fireEvent.click(screen.getByRole("button", { name: "Refresh (r)" }));
    expect(action).toHaveBeenCalledTimes(1);
    view.rerender(<ShortcutHelp onClose={close} />);
    const help = screen.getByRole("dialog", { name: "Keyboard Shortcuts" });
    const paletteRow = within(help).getByText("Command Palette", { selector: "dt" }).parentElement!;
    expect(within(paletteRow).getByText("Ctrl+K").tagName).toBe("KBD");

    fireEvent.keyDown(window, { key: "Escape" });
    expect(close).toHaveBeenCalledTimes(1);
  });

  it("includes the t shortcut in keyboard help", () => {
    render(<ShortcutHelp onClose={vi.fn()} />);
    const dialog = screen.getByRole("dialog", { name: "Keyboard Shortcuts" });
    const title = within(dialog).getByText("Go to Today or Toggle Schedule", { selector: "dt" });
    expect(title.nextElementSibling?.querySelector("kbd")?.textContent).toBe("t");
  });

  it("traps modal focus, makes the background inert, and restores the trigger", () => {
    function Harness() {
      const [open, setOpen] = useState(false);
      const inputRef = useRef<HTMLInputElement>(null);
      return <><button type="button" onClick={() => setOpen(true)}>Open editor</button>{open ? <Modal title="Editor" onClose={() => setOpen(false)} initialFocusRef={inputRef}><input ref={inputRef} aria-label="Editor value" /><button type="button">Last action</button></Modal> : null}</>;
    }
    const { container } = render(<Harness />);
    const trigger = screen.getByRole("button", { name: "Open editor" });
    trigger.focus();
    fireEvent.click(trigger);

    expect(screen.getByRole("textbox", { name: "Editor value" })).toHaveFocus();
    expect(container).toHaveAttribute("aria-hidden", "true");
    const last = screen.getByRole("button", { name: "Last action" });
    last.focus();
    fireEvent.keyDown(last, { key: "Tab" });
    expect(screen.getByRole("button", { name: "Close" })).toHaveFocus();

    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("dialog", { name: "Editor" })).not.toBeInTheDocument();
    expect(trigger).toHaveFocus();
    expect(container).not.toHaveAttribute("aria-hidden");
  });

  it("moves the recording reminder between the sidebar and the topmost modal", () => {
    const initial = recordingController();
    const recording = recordingController({
      status: { ...initial.status, state: "recording", recordingId: "rec-1", stillRecordingNudge: true },
    });
    function Harness() {
      const [outerOpen, setOuterOpen] = useState(false);
      const [innerOpen, setInnerOpen] = useState(false);
      return (
        <RecordingContext.Provider value={recording}>
          <RecordingIndicator status={recording.status} onStop={() => void recording.stop()} />
          <button type="button" onClick={() => setOuterOpen(true)}>Open outer</button>
          {outerOpen ? (
            <Modal title="Outer" onClose={() => setOuterOpen(false)}>
              <button type="button" onClick={() => setInnerOpen(true)}>Open inner</button>
            </Modal>
          ) : null}
          {innerOpen ? (
            <Modal title="Inner" dismissible={false} onClose={() => {}}>
              <button type="button" onClick={() => setInnerOpen(false)}>Done</button>
            </Modal>
          ) : null}
        </RecordingContext.Provider>
      );
    }
    render(<Harness />);
    const controls = screen.getByRole("region", { name: "Recording Controls" });
    expect(within(controls).getByRole("button", { name: "Stop Recording" })).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Open outer" }));
    const outer = screen.getByRole("dialog", { name: "Outer" });
    expect(controls).not.toBeInTheDocument();
    expect(within(outer).getByRole("button", { name: "Stop Recording" })).toBeInTheDocument();

    fireEvent.click(within(outer).getByRole("button", { name: "Open inner" }));
    const inner = screen.getByRole("dialog", { name: "Inner" });
    expect(within(outer).queryByText("Still recording?")).not.toBeInTheDocument();
    expect(within(inner).getByRole("button", { name: "Done" })).toHaveFocus();
    expect(within(inner).getByRole("button", { name: "Stop Recording" })).toBeInTheDocument();

    fireEvent.click(within(inner).getByRole("button", { name: "Done" }));
    expect(within(outer).getByRole("button", { name: "Stop Recording" })).toBeInTheDocument();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(screen.getByRole("region", { name: "Recording Controls" })).toBeInTheDocument();
  });

  it("keeps a non-dismissible modal open and stops Escape reaching the modal underneath", () => {
    const closeOuter = vi.fn();
    const closeInner = vi.fn();
    render(
      <>
        <Modal title="Outer" onClose={closeOuter}><button type="button">Outer action</button></Modal>
        <Modal title="Inner" dismissible={false} onClose={closeInner}><button type="button">Only way out</button></Modal>
      </>,
    );
    // Both mounted in one commit, as when Settings reopens with a
    // recovery phrase still pending: the later modal stays reachable.
    const inner = screen.getByRole("dialog", { name: "Inner" });
    expect(inner.parentElement).not.toHaveAttribute("aria-hidden");
    expect((inner.parentElement as HTMLElement).inert).toBeFalsy();

    expect(inner.querySelector("header button")).toBeNull();
    fireEvent.keyDown(window, { key: "Escape" });
    fireEvent.mouseDown(inner.parentElement!);
    expect(closeInner).not.toHaveBeenCalled();
    expect(closeOuter).not.toHaveBeenCalled();
    expect(screen.getByRole("dialog", { name: "Inner" })).toBeInTheDocument();
  });

  it("disables unregistered workspace commands in the palette and updates reactively when registered", () => {
    function NoteRegistrant({ enabled }: { enabled: boolean }) {
      useWorkspaceCommands("notes", enabled ? {
        "notes.star": vi.fn(),
        "notes.trash": vi.fn(),
        "notes.link": vi.fn(),
      } : {});
      return null;
    }
    const notesContext = { ...context, focusedPane: "notes" as const };
    const view = render(<><NoteRegistrant enabled={false} /><CommandPalette context={notesContext} execute={vi.fn()} onClose={vi.fn()} /></>);
    expect(screen.getByRole("button", { name: /Star or Unstar Note/ })).toBeDisabled();
    expect(screen.getByRole("button", { name: /Move Note to Trash/ })).toBeDisabled();
    expect(screen.getByRole("button", { name: /Link to Conversation, Task, or Event/ })).toBeDisabled();

    view.rerender(<><NoteRegistrant enabled /><CommandPalette context={notesContext} execute={vi.fn()} onClose={vi.fn()} /></>);
    expect(screen.getByRole("button", { name: /Star or Unstar Note/ })).toBeEnabled();
    expect(screen.getByRole("button", { name: /Move Note to Trash/ })).toBeEnabled();
    expect(screen.getByRole("button", { name: /Link to Conversation, Task, or Event/ })).toBeEnabled();

    view.rerender(<><NoteRegistrant enabled={false} /><CommandPalette context={notesContext} execute={vi.fn()} onClose={vi.fn()} /></>);
    expect(screen.getByRole("button", { name: /Star or Unstar Note/ })).toBeDisabled();
    expect(screen.getByRole("button", { name: /Move Note to Trash/ })).toBeDisabled();
    expect(screen.getByRole("button", { name: /Link to Conversation, Task, or Event/ })).toBeDisabled();
  });
});
