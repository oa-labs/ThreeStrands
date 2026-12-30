import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { ChatAttachmentOption } from "./chatAttachments";
import { openUrl } from "./openExternal";
import { QUICK_QUESTIONS, sharedChatAttachments, ThreadChat, type ChatEntry } from "./ThreadChat";

vi.mock("./openExternal", () => ({ openUrl: vi.fn(() => Promise.resolve()) }));

type Props = Parameters<typeof ThreadChat>[0];

function props(overrides: Partial<Props> = {}): Props {
  return {
    enabled: true,
    available: true,
    entries: [],
    pending: false,
    error: null,
    focusRequest: 0,
    onAsk: vi.fn(),
    onRetry: vi.fn(),
    onUseReply: vi.fn(),
    onOpenThread: vi.fn(),
    onShowSuggestions: vi.fn(),
    onOpenSettings: vi.fn(),
    ...overrides,
  };
}

const answer = (overrides: Partial<Extract<ChatEntry, { role: "assistant" }>> = {}): ChatEntry => ({
  id: "a1", role: "assistant", content: "They need the deck by Friday.", replyDraft: null,
  addedSuggestions: 0, hiddenSuggestions: 0, sources: [], searched: [], attachments: [], availability: null, ...overrides,
});

describe("ThreadChat", () => {
  afterEach(cleanup);

  it("offers saved events in the schedule while counting only suggestions still awaiting review", () => {
    const saved = { id: "saved", accountId: "you@example.com", title: "Class", start: "2026-10-12T18:00:00Z", end: "2026-10-12T19:30:00Z", allDay: false };
    const onOpenCalendarEvent = vi.fn();
    const { rerender } = render(<ThreadChat {...props({ onOpenCalendarEvent,
      entries: [answer({ addedSuggestions: 1, handledSuggestions: 1, calendarEvents: [saved] })],
    })} />);
    expect(screen.getByRole("button", { name: "Added 1 suggestion to review" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "View Class in schedule" }));
    expect(onOpenCalendarEvent).toHaveBeenCalledWith(saved);
    rerender(<ThreadChat {...props({ entries: [answer({ handledSuggestions: 2 })] })} />);
    expect(screen.queryByRole("button", { name: /suggestion.*to review/ })).not.toBeInTheDocument();
    expect(screen.getByText("Suggestions reviewed")).toBeInTheDocument();
  });

  it("turns links in an answer into real links, without the sentence's punctuation, and opens them outside the app", () => {
    const sheet = "https://docs.google.com/spreadsheets/d/1G65/edit?usp=sharing";
    render(<ThreadChat {...props({ entries: [answer({ content: `The tracker is ${sheet}. Ask jo@example.com too.` })] })} />);
    const link = screen.getByRole("link", { name: sheet });
    expect(link).toHaveAttribute("href", sheet);
    fireEvent.click(link);
    expect(openUrl).toHaveBeenCalledWith(sheet);
    expect(screen.getByRole("link", { name: "jo@example.com" })).toHaveAttribute("href", "mailto:jo@example.com");
    expect(screen.getByText(/^The tracker is/).textContent).toBe(`The tracker is ${sheet}. Ask jo@example.com too.`);
  });

  it("copies an answer, including any reply draft it offered", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
    render(<ThreadChat {...props({ entries: [answer({ content: "Here is a draft.", replyDraft: "Hi Sam,\nFriday works." })] })} />);
    fireEvent.click(screen.getByRole("button", { name: "Copy" }));
    await vi.waitFor(() => expect(screen.getByRole("status")).toHaveTextContent("Copied"));
    expect(writeText).toHaveBeenCalledWith("Here is a draft.\n\nHi Sam,\nFriday works.");
  });

  it("says when an answer could not be copied", async () => {
    Object.defineProperty(navigator, "clipboard", { value: { writeText: vi.fn().mockRejectedValue(new Error("denied")) }, configurable: true });
    render(<ThreadChat {...props({ entries: [answer()] })} />);
    fireEvent.click(screen.getByRole("button", { name: "Copy" }));
    expect(await screen.findByText("Could not copy")).toBeInTheDocument();
  });

  it("saves an answer as a note with the question that prompted it, and offers it only when the app can", async () => {
    const onSaveAsNote = vi.fn().mockResolvedValue(undefined);
    const entries: ChatEntry[] = [
      { id: "q1", role: "user", content: "Create a project brief", searchMailbox: false, attachments: [] },
      answer({ content: "Scope: the redesign." }),
    ];
    const { rerender } = render(<ThreadChat {...props({ entries, onSaveAsNote })} />);
    fireEvent.click(screen.getByRole("button", { name: "Save as Note" }));
    await vi.waitFor(() => expect(screen.getByRole("status")).toHaveTextContent("Saved to Notes"));
    expect(onSaveAsNote).toHaveBeenCalledWith("Scope: the redesign.", "Create a project brief");

    rerender(<ThreadChat {...props({ entries })} />);
    expect(screen.queryByRole("button", { name: "Save as Note" })).not.toBeInTheDocument();
  });

  it("lets Save as Note be tried again after it fails", async () => {
    const onSaveAsNote = vi.fn().mockRejectedValue(new Error("disk full"));
    render(<ThreadChat {...props({ entries: [answer()], onSaveAsNote })} />);
    fireEvent.click(screen.getByRole("button", { name: "Save as Note" }));
    await vi.waitFor(() => expect(screen.getByRole("button", { name: "Save as Note" })).toBeEnabled());
    expect(screen.queryByText("Saved to Notes")).not.toBeInTheDocument();
  });

  it("publishes the log's content height so it only grows into free panel space", () => {
    const rect = (top: number, bottom: number) => ({ top, bottom, left: 0, right: 0, width: 0, height: bottom - top, x: 0, y: top, toJSON: () => ({}) });
    const spy = vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      return this.classList.contains("thread-chat-question") ? rect(100, 140) : rect(150, 230.4);
    });
    try {
      render(<ThreadChat {...props({ entries: [{ id: "q1", role: "user", content: "When?", searchMailbox: false, attachments: [] }, answer()] })} />);
      expect(screen.getByRole("log").style.getPropertyValue("--thread-chat-log-content")).toBe("131px");
    } finally {
      spy.mockRestore();
    }
  });

  it("stays a read-only prompt until activated, so single-key shortcuts keep working", () => {
    render(<ThreadChat {...props()} />);
    const prompt = screen.getByRole("button", { name: /Ask about this conversation/ });
    expect(prompt).toHaveAttribute("aria-keyshortcuts", "q");
    expect(screen.queryByRole("textbox")).not.toBeInTheDocument();

    fireEvent.click(prompt);
    const input = screen.getByRole("textbox", { name: "Ask About This Conversation" });
    expect(input).toHaveFocus();
    expect(input.closest("[data-shortcut-scope]")).toHaveAttribute("data-shortcut-scope", "modal");
  });

  it("activates for a new shortcut request but not for one made before it mounted", () => {
    const { rerender } = render(<ThreadChat {...props({ focusRequest: 3 })} />);
    expect(screen.queryByRole("textbox")).not.toBeInTheDocument();
    rerender(<ThreadChat {...props({ focusRequest: 4 })} />);
    expect(screen.getByRole("textbox", { name: "Ask About This Conversation" })).toHaveFocus();
  });

  it("returns to read mode and the previous focus on Escape, keeping unsent text", () => {
    const { rerender } = render(<>
      <button type="button">Reader</button>
      <ThreadChat {...props()} />
    </>);
    screen.getByRole("button", { name: "Reader" }).focus();
    rerender(<>
      <button type="button">Reader</button>
      <ThreadChat {...props({ focusRequest: 1 })} />
    </>);
    const input = screen.getByRole("textbox", { name: "Ask About This Conversation" });
    fireEvent.change(input, { target: { value: "When is the deadline?" } });
    const escape = new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true });
    const windowListener = vi.fn();
    window.addEventListener("keydown", windowListener);
    act(() => { input.dispatchEvent(escape); });
    window.removeEventListener("keydown", windowListener);

    expect(windowListener).not.toHaveBeenCalled();
    expect(screen.queryByRole("textbox")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Reader" })).toHaveFocus();
    fireEvent.click(screen.getByRole("button", { name: /When is the deadline\?/ }));
    expect(screen.getByRole("textbox", { name: "Ask About This Conversation" })).toHaveValue("When is the deadline?");
  });

  it("asks on Enter, keeps Shift+Enter for new lines, and resets the mailbox search after each question", () => {
    const onAsk = vi.fn();
    render(<ThreadChat {...props({ onAsk })} />);
    fireEvent.click(screen.getByRole("button", { name: /Ask about this conversation/ }));
    const input = screen.getByRole("textbox", { name: "Ask About This Conversation" });

    fireEvent.change(input, { target: { value: "Line one" } });
    fireEvent.keyDown(input, { key: "Enter", shiftKey: true });
    expect(onAsk).not.toHaveBeenCalled();

    const search = screen.getByRole("checkbox", { name: "Search other mail" });
    fireEvent.click(search);
    fireEvent.keyDown(input, { key: "Enter" });
    expect(onAsk).toHaveBeenCalledWith("Line one", true, [], true);
    expect(input).toHaveValue("");
    expect(search).not.toBeChecked();
    expect(input).toHaveFocus();

    fireEvent.keyDown(input, { key: "Enter" });
    expect(onAsk).toHaveBeenCalledTimes(1);
  });

  it("can search all accounts for one question and follows an exact cited message", () => {
    const onAsk = vi.fn(), onOpenMessage = vi.fn();
    render(<ThreadChat {...props({ onAsk, onOpenMessage, entries: [answer({
      evidence: [{ claim: "The reference was 782.", excerpt: "The Bluefern reference is 782.", threadId: "source-thread", messageId: "source-message", filename: null }],
    })] })} />);
    fireEvent.click(screen.getByText("The reference was 782."));
    expect(screen.getByText("The Bluefern reference is 782.")).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "Show source message" }));
    expect(onOpenMessage).toHaveBeenCalledWith("source-thread", "source-message");
    fireEvent.click(screen.getByRole("button", { name: /Ask about this conversation/ }));
    fireEvent.click(screen.getByRole("checkbox", { name: "Search other mail" }));
    fireEvent.change(screen.getByRole("combobox", { name: "Mail search scope" }), { target: { value: "all" } });
    const input = screen.getByRole("textbox", { name: "Ask About This Conversation" });
    fireEvent.change(input, { target: { value: "Where did it change?" } });
    fireEvent.keyDown(input, { key: "Enter" });
    expect(onAsk).toHaveBeenCalledWith("Where did it change?", true, []);
  });

  it("offers quick questions before the first exchange and restores the prompt when left empty", () => {
    const onAsk = vi.fn();
    render(<><button type="button">Elsewhere</button><ThreadChat {...props({ onAsk })} /></>);
    fireEvent.click(screen.getByRole("button", { name: /Ask about this conversation/ }));
    const quick = screen.getByRole("group", { name: "Suggested questions" });
    fireEvent.click(within(quick).getByRole("button", { name: QUICK_QUESTIONS[0] }));
    expect(onAsk).toHaveBeenCalledWith(QUICK_QUESTIONS[0], false, []);

    fireEvent.blur(screen.getByRole("textbox"), { relatedTarget: screen.getByRole("button", { name: "Elsewhere" }) });
    expect(screen.queryByRole("textbox")).not.toBeInTheDocument();
  });

  it("renders answers as plain text with reply, suggestion, and source actions", () => {
    const onUseReply = vi.fn();
    const onOpenThread = vi.fn();
    const onShowSuggestions = vi.fn();
    render(<ThreadChat {...props({
      onUseReply, onOpenThread, onShowSuggestions,
      entries: [
        { id: "q1", role: "user", content: "Draft a reply", searchMailbox: true, attachments: [] },
        answer({
          content: "<img src=x onerror=alert(1)> Sure.",
          replyDraft: "Thanks, Friday works.",
          addedSuggestions: 2,
          hiddenSuggestions: 1,
          extraSuggestions: 4,
          sources: [{ threadId: "t2", accountId: "you@example.com", subject: "Pricing", lastMessageAt: "2026-09-01T00:00:00Z" }],
          searched: [
            { threadId: "t2", accountId: "you@example.com", subject: "Pricing", lastMessageAt: "2026-09-01T00:00:00Z" },
            { threadId: "t3", accountId: "you@example.com", subject: "Invoice", lastMessageAt: "2026-08-01T00:00:00Z" },
          ],
        }),
      ],
    })} />);

    const log = screen.getByRole("log", { name: "Conversation with AI" });
    expect(within(log).getByText("Searched all mail (cached on this device)")).toBeInTheDocument();
    expect(within(log).getByText("<img src=x onerror=alert(1)> Sure.")).toBeInTheDocument();
    expect(log.querySelector("img")).toBeNull();
    fireEvent.click(within(log).getByRole("button", { name: "Use as Reply" }));
    expect(onUseReply).toHaveBeenCalledWith("Thanks, Friday works.");
    fireEvent.click(within(log).getByRole("button", { name: "Added 2 suggestions to review" }));
    expect(onShowSuggestions).toHaveBeenCalled();
    expect(within(log).getByText(/1 suggestion couldn’t be verified/)).toBeInTheDocument();
    expect(within(log).getByText("4 more suggestions weren’t shown. Ask about one by name to add it.")).toBeInTheDocument();
    fireEvent.click(within(within(log).getByRole("navigation", { name: "Sources" })).getByRole("button", { name: "Pricing" }));
    expect(onOpenThread).toHaveBeenCalledWith("t2");
    expect(within(log).getByText("Shared passages from 2 other conversations")).toBeInTheDocument();
    expect(screen.queryByRole("group", { name: "Suggested questions" })).not.toBeInTheDocument();
  });

  describe("sharing attachments with @", () => {
    const attachment = (filename: string, attachmentId = filename): ChatAttachmentOption => ({
      messageId: "m1", attachmentId, filename, sender: "Avery <avery@example.com>", sentAt: "2026-09-01T00:00:00Z",
    });
    const report = attachment("Q3 report.pdf");
    const budget = attachment("budget.xlsx");
    const notes = attachment("notes.txt");

    function openChat(overrides: Partial<Props> = {}) {
      const onAsk = vi.fn();
      render(<ThreadChat {...props({ onAsk, attachments: [report, budget, notes], ...overrides })} />);
      fireEvent.click(screen.getByRole("button", { name: /Ask about this conversation/ }));
      return { onAsk, input: screen.getByRole("textbox", { name: "Ask About This Conversation" }) };
    }

    it("lists matching attachments after @ and shares only the chosen one with the question", () => {
      const { onAsk, input } = openChat();
      expect(input).toHaveAttribute("placeholder", expect.stringContaining("Type @ to add an attachment"));
      expect(screen.queryByRole("listbox")).not.toBeInTheDocument();

      fireEvent.change(input, { target: { value: "Summarize @bud" } });
      const menu = screen.getByRole("listbox", { name: "Attachments" });
      expect(within(menu).getAllByRole("option").map((option) => option.textContent)).toEqual(["budget.xlsxAvery <avery@example.com>"]);
      expect(input).toHaveAttribute("aria-expanded", "true");
      expect(input).toHaveAttribute("aria-activedescendant", within(menu).getByRole("option").id);

      fireEvent.keyDown(input, { key: "Enter" });
      expect(onAsk).not.toHaveBeenCalled();
      expect(input).toHaveValue("Summarize @budget.xlsx ");
      expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
      expect(within(screen.getByRole("list", { name: "Attachments shared with AI" })).getByText("budget.xlsx")).toBeInTheDocument();

      fireEvent.keyDown(input, { key: "Enter" });
      expect(onAsk).toHaveBeenCalledWith("Summarize @budget.xlsx", false, [budget]);
      expect(input).toHaveValue("");
      expect(screen.queryByRole("list", { name: "Attachments shared with AI" })).not.toBeInTheDocument();
    });

    it("moves through matches with the arrow keys, chooses with Tab or a click, and closes the menu on Escape", () => {
      const { onAsk, input } = openChat();
      fireEvent.change(input, { target: { value: "@" } });
      const options = () => within(screen.getByRole("listbox")).getAllByRole("option");
      expect(options()).toHaveLength(3);
      expect(options()[0]).toHaveAttribute("aria-selected", "true");
      fireEvent.keyDown(input, { key: "ArrowDown" });
      expect(options()[1]).toHaveAttribute("aria-selected", "true");
      fireEvent.keyDown(input, { key: "ArrowUp" });
      fireEvent.keyDown(input, { key: "ArrowUp" });
      expect(options()[2]).toHaveAttribute("aria-selected", "true");
      fireEvent.keyDown(input, { key: "Tab" });
      expect(input).toHaveValue("@notes.txt ");

      fireEvent.change(input, { target: { value: "@notes.txt and @" } });
      // Already-chosen files are not offered again.
      expect(options().map((option) => option.querySelector("span")?.textContent)).toEqual(["Q3 report.pdf", "budget.xlsx"]);
      const firstOption = options()[0];
      if (!firstOption) throw new Error("expected an attachment option");
      fireEvent.click(firstOption);
      expect(input).toHaveValue("@notes.txt and @Q3 report.pdf ");

      fireEvent.change(input, { target: { value: "@notes.txt and @Q3 report.pdf vs @b" } });
      const escape = new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true });
      act(() => { input.dispatchEvent(escape); });
      expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
      expect(input).toBeInTheDocument();
      fireEvent.keyDown(input, { key: "Enter" });
      expect(onAsk).toHaveBeenCalledWith("@notes.txt and @Q3 report.pdf vs @b", false, [notes, report]);
    });

    it("ignores @ inside addresses and words, and needs a match to open", () => {
      const { input } = openChat();
      fireEvent.change(input, { target: { value: "Ask sam@bud" } });
      expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
      fireEvent.change(input, { target: { value: "Ask @zzz" } });
      expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
      fireEvent.change(input, { target: { value: "Line\n@" } });
      expect(screen.getByRole("listbox")).toBeInTheDocument();
    });

    it("lets a chosen attachment be removed before asking", () => {
      const { onAsk, input } = openChat();
      fireEvent.change(input, { target: { value: "@Q3" } });
      fireEvent.keyDown(input, { key: "Enter" });
      fireEvent.click(screen.getByRole("button", { name: "Don’t share Q3 report.pdf" }));
      expect(screen.queryByRole("list", { name: "Attachments shared with AI" })).not.toBeInTheDocument();
      fireEvent.keyDown(input, { key: "Enter" });
      expect(onAsk).toHaveBeenCalledWith("@Q3 report.pdf", false, []);
    });

    it("keeps earlier shares visible, offers only the rest, and stops at the per-chat limit", () => {
      const extra = [attachment("a.txt"), attachment("b.txt"), attachment("c.txt")];
      const { input } = openChat({ attachments: [report, budget, ...extra], sharedAttachments: [report] });
      const shared = screen.getByRole("list", { name: "Attachments shared with AI" });
      expect(within(shared).getByText("Q3 report.pdf")).toBeInTheDocument();
      expect(within(shared).queryByRole("button")).not.toBeInTheDocument();

      fireEvent.change(input, { target: { value: "@" } });
      expect(within(screen.getByRole("listbox")).getAllByRole("option")).toHaveLength(4);
      for (const name of ["budget", "a.txt", "b.txt"]) {
        fireEvent.change(input, { target: { value: `@${name}` } });
        fireEvent.keyDown(input, { key: "Enter" });
      }
      fireEvent.change(input, { target: { value: "@c" } });
      const menu = screen.getByRole("listbox");
      expect(within(menu).getByText("You can share up to 4 attachments in one chat.")).toBeInTheDocument();
      expect(within(menu).queryByRole("option")).not.toBeInTheDocument();
    });

    it("offers no @ menu when the conversation has no readable attachments", () => {
      const { input } = openChat({ attachments: [] });
      expect(input).toHaveAttribute("placeholder", "Ask about this conversation…");
      expect(input).not.toHaveAttribute("aria-expanded");
      fireEvent.change(input, { target: { value: "@" } });
      expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
    });

    it("shows which files each question shared and when only part of one was read", () => {
      render(<ThreadChat {...props({
        entries: [
          { id: "q1", role: "user", content: "Summarize @Q3 report.pdf", searchMailbox: false, attachments: [report] },
          answer({ attachments: [{ messageId: "m1", attachmentId: report.attachmentId, filename: report.filename, truncated: true }] }),
          { id: "q2", role: "user", content: "And the budget?", searchMailbox: false, attachments: [] },
          answer({ id: "a2", attachments: [{ messageId: "m1", attachmentId: report.attachmentId, filename: report.filename, truncated: false }] }),
        ],
      })} />);
      const log = screen.getByRole("log", { name: "Conversation with AI" });
      expect(within(log).getAllByText("Shared Q3 report.pdf")).toHaveLength(1);
      expect(within(log).getAllByText("Q3 report.pdf is long, so only its first part was shared.")).toHaveLength(1);
    });

    it("collects each shared attachment once from the chat's questions", () => {
      expect(sharedChatAttachments([
        { id: "q1", role: "user", content: "One", searchMailbox: false, attachments: [report, budget] },
        answer(),
        { id: "q2", role: "user", content: "Two", searchMailbox: false, attachments: [budget, notes] },
      ])).toEqual([report, budget, notes]);
    });
  });

  it("is absent when switched off, and explains an unconfigured chat instead of offering the box", () => {
    const onOpenSettings = vi.fn();
    const { container, rerender } = render(<ThreadChat {...props({ enabled: false, available: false, onOpenSettings, focusRequest: 0 })} />);
    expect(container).toBeEmptyDOMElement();
    rerender(<ThreadChat {...props({ enabled: false, available: false, onOpenSettings, focusRequest: 1 })} />);
    expect(container).toBeEmptyDOMElement();

    rerender(<ThreadChat {...props({ enabled: true, available: false, onOpenSettings, focusRequest: 1 })} />);
    expect(screen.getByText("Set up an AI provider and API key in AI settings to ask questions.")).toBeInTheDocument();
    expect(screen.queryByRole("textbox")).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "AI Settings" }));
    expect(onOpenSettings).toHaveBeenCalled();
  });

  it("shows progress and a retryable failure", () => {
    const onRetry = vi.fn();
    const { rerender } = render(<ThreadChat {...props({ pending: true })} />);
    expect(screen.getByRole("status")).toHaveTextContent("Thinking…");
    rerender(<ThreadChat {...props({ error: "Couldn't reach the AI provider.", onRetry })} />);
    expect(screen.getByRole("alert")).toHaveTextContent("Couldn't reach the AI provider.");
    fireEvent.click(screen.getByRole("button", { name: "Try Again" }));
    expect(onRetry).toHaveBeenCalled();
  });

  it("shows a Show in Availability action for an answer that asked for times", () => {
    const onShow = vi.fn();
    const renderAvailability = vi.fn((availability: unknown, entryId: string) => (
      <div>
        <p>Times are shown in Availability above.</p>
        <button type="button" onClick={() => onShow(entryId)}>Show in Availability</button>
      </div>
    ));
    const availability = { rangeStart: "2027-01-11T05:00:00Z", rangeEnd: "2027-01-16T05:00:00Z", durationMinutes: null, weekdays: [1], dayStart: "09:00", dayEnd: "17:00" };
    render(<ThreadChat {...props({ entries: [answer({ id: "a1", availability })], renderAvailability })} />);
    expect(renderAvailability).toHaveBeenCalledWith(availability, "a1");
    expect(screen.getByText(/shown in.*Availability/)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Show in Availability" }));
    expect(onShow).toHaveBeenCalledWith("a1");
  });

  it("does not show the action for an answer without availability", () => {
    const renderAvailability = vi.fn(() => <div>should not show</div>);
    render(<ThreadChat {...props({ entries: [answer()], renderAvailability })} />);
    expect(renderAvailability).not.toHaveBeenCalled();
    expect(screen.queryByRole("button", { name: "Show in Availability" })).not.toBeInTheDocument();
  });
});
