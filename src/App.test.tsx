import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { App, NOTICE_TIMEOUT_MS } from "./App";
import { mailClient } from "./data/client";
import type { ReaderMessageBody } from "./domain";
import { advance, archiveSelected, demoThreadIds, findOpenConversation, useConversationFixture, withMessages } from "./test/appHarness";

vi.mock("./openExternal", () => ({ openUrl: vi.fn(() => Promise.resolve()) }));

// Spies on the shared mail client outlive the test that made them unless they
// are restored, and a later test then reads the mocked answer (for example a
// stubbed Keep in Touch list changes the Contacts badge). Restore after every
// test so the file passes in any order.
afterEach(() => {
  vi.restoreAllMocks();
});

describe("undo", () => {
  useConversationFixture();

  // The undo stack's rules (archive vs generic undo, replacement, retry, in-flight)
  // live in useCommandExecution.test.ts and useThreadMutations.test.ts, and the
  // Shift+E gating in commands.test.ts. Each entry point below is one wiring check.
  it("unarchives the last email with Shift+E after the notice expired, even from an empty inbox", async () => {
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    for (let index = 0; index < demoThreadIds.length; index++) {
      await archiveSelected();
      await screen.findByRole("status");
    }
    expect(screen.queryAllByRole("option")).toHaveLength(0);
    await advance(NOTICE_TIMEOUT_MS);
    expect(screen.queryByRole("status")).not.toBeInTheDocument();

    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "E", shiftKey: true }));
    });

    expect(await screen.findByRole("heading", { name: "Your inbox stays local" })).toBeInTheDocument();
    expect(screen.getAllByRole("option")).toHaveLength(1);
    expect((await mailClient.listThreads()).find((thread) => thread.id === "privacy")?.archived).toBe(false);
  });

  it("undoes an archive from the notice's Undo button and optimistically restores the conversation", async () => {
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");

    await archiveSelected();
    const undo = await screen.findByRole("button", { name: "Undo" });
    await act(async () => {
      undo.click();
    });

    expect(await findOpenConversation("Welcome to ThreeStrands")).toBeInTheDocument();
    expect(screen.queryByRole("status")).not.toBeInTheDocument();
  });

  it("undoes the last action with the Superhuman Z shortcut, after the notice's Dismiss button was used", async () => {
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");

    await archiveSelected();
    await screen.findByRole("status");
    // The notice's close button reaches the notice state, and Z does not depend on the notice.
    await act(async () => {
      screen.getByRole("button", { name: "Dismiss" }).click();
    });
    expect(screen.queryByRole("status")).not.toBeInTheDocument();
    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "z" }));
    });

    expect(await findOpenConversation("Welcome to ThreeStrands")).toBeInTheDocument();
  });

  it("undoes adding and removing a label", async () => {
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");

    await act(async () => {
      screen.getByRole("button", { name: "Labels (l)" }).click();
    });
    await act(async () => {
      (await screen.findByRole("option", { name: "Work" })).click();
    });
    expect(await screen.findByRole("status")).toHaveTextContent("Work added");
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Manage Labels" })).not.toBeInTheDocument());

    await act(async () => {
      screen.getByRole("button", { name: "Undo" }).click();
    });

    await act(async () => {
      screen.getByRole("button", { name: "Labels (l)" }).click();
    });
    await screen.findByRole("option", { name: "Work" });

    await act(async () => {
      screen.getByRole("option", { name: "Work" }).click();
    });
    await screen.findByText("Work added");

    await act(async () => {
      screen.getByRole("button", { name: "Labels (l)" }).click();
    });
    await act(async () => {
      (await screen.findByRole("option", { name: "Work, added" })).click();
    });
    expect(await screen.findByRole("status")).toHaveTextContent("Work removed");

    await act(async () => {
      screen.getByRole("button", { name: "Undo" }).click();
    });

    await act(async () => {
      screen.getByRole("button", { name: "Labels (l)" }).click();
    });
    await screen.findByRole("option", { name: "Work, added" });
  });
});

describe("conversation labels", () => {
  useConversationFixture();

  it("resolves opaque Gmail label ids with the conversation account's label catalog", async () => {
    const originalLabels = await mailClient.listLabels();
    const listLabels = vi.spyOn(mailClient, "listLabels").mockResolvedValue([
      ...originalLabels,
      { id: "Label_18", name: "Projects", kind: "user" },
    ]);
    await mailClient.mutateThread({
      kind: "label",
      threadId: "welcome",
      labelId: "Label_18",
      value: true,
    });

    try {
      render(<App />);
      await findOpenConversation("Welcome to ThreeStrands");

      expect(screen.queryByText(/Label_18/i)).not.toBeInTheDocument();
      // The INBOX system label is omitted in the inbox view, where the folder
      // is already named; the reader still renders its (empty) eyebrow row.
      expect(screen.queryByText("Inbox", { selector: "span.eyebrow" })).not.toBeInTheDocument();
      expect(await screen.findByText("Projects", { selector: ".user-label-badge" })).toBeInTheDocument();
      expect(listLabels).toHaveBeenCalledWith("demo@example.com");
    } finally {
      await mailClient.mutateThread({
        kind: "label",
        threadId: "welcome",
        labelId: "Label_18",
        value: false,
      });
      listLabels.mockRestore();
    }
  });

  it("offers a freshly created label, sorted alphabetically, as a split inbox match", async () => {
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    try {
      await act(async () => {
        screen.getByRole("button", { name: "Labels (l)" }).click();
      });
      const input = await screen.findByRole("combobox", { name: "Find or Create a Label" });
      fireEvent.change(input, { target: { value: "Aardvark" } });
      await act(async () => {
        fireEvent.keyDown(input, { key: "Enter" });
      });
      await screen.findByRole("status");
      await waitFor(() => expect(screen.queryByRole("dialog", { name: "Manage Labels" })).not.toBeInTheDocument());

      fireEvent.click(screen.getByRole("button", { name: "Settings (Ctrl+,)" }));
      const settings = await screen.findByRole("dialog", { name: "Settings" });
      fireEvent.click(within(settings).getByRole("button", { name: "Split Inboxes" }));
      fireEvent.change(within(settings).getByRole("combobox", { name: "Match By" }), {
        target: { value: "label" },
      });

      const labelSelect = within(settings).getByRole("combobox", { name: "Label" });
      expect(within(labelSelect).getAllByRole("option").map((option) => option.textContent))
        .toEqual(["Choose a label", "Aardvark", "Work"]);
    } finally {
      const aardvark = (await mailClient.listLabels()).find((label) => label.name === "Aardvark");
      if (aardvark) await mailClient.deleteLabel(aardvark.id);
    }
  });
});

describe("message cards", () => {
  useConversationFixture();

  it("shows headers while the latest body is pending and reads an older body only when expanded", async () => {
    const original = await mailClient.getThread("welcome");
    const latest = { ...original.messages.at(-1)!, unread: false, bodyPending: true, bodyText: "", bodyHtml: "" };
    const older = { ...latest, id: "earlier-message", sender: "Earlier Sender <earlier@example.com>", readerPreview: "Earlier preview" };
    const getThread = mailClient.getThread.bind(mailClient);
    vi.spyOn(mailClient, "getThread").mockImplementation((id, options) => id === "welcome" && options?.headersOnly
      ? Promise.resolve({ ...original, messages: [older, latest] })
      : getThread(id, options));
    let resolveActiveBody!: (body: ReaderMessageBody) => void;
    const activeBody = new Promise<ReaderMessageBody>((resolve) => { resolveActiveBody = resolve; });
    const getBody = vi.spyOn(mailClient, "getReaderMessageBody")
      .mockReturnValueOnce(activeBody)
      .mockResolvedValueOnce({ bodyText: "Earlier body", bodyHtml: "" });

    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    const earlier = screen.getByRole("button", { name: /Earlier Sender.*Earlier preview/ });
    expect(earlier).toHaveAttribute("aria-expanded", "false");
    expect(await screen.findByText("Loading message…")).toHaveAttribute("role", "status");
    await waitFor(() => expect(getBody.mock.calls).toEqual([["welcome", latest.id]]));

    await act(async () => { resolveActiveBody({ bodyText: "Latest body", bodyHtml: "" }); });
    expect(await screen.findByText("Latest body")).toBeInTheDocument();
    fireEvent.click(earlier);
    expect(await screen.findByText("Earlier body")).toBeInTheDocument();
    expect(getBody.mock.calls).toEqual([["welcome", latest.id], ["welcome", older.id]]);
  });

  // Plain versus HTML selections are read by selectedMessageQuote.test.ts; these rows only
  // check that each mode and both entry points (key, button) carry a selection into a draft.
  it.each([
    ["plain", "r", "Reply", "reply"],
    ["plain", "a", "Reply All", "replyAll"],
    ["HTML", "f", "Forward", "forward"],
    ["HTML", null, "Reply All", "replyAll"],
  ] as const)("quotes selected %s message text using %s / %s", async (kind, key, label, mode) => {
    const html = kind === "HTML";
    const original = await mailClient.getThread("welcome");
    const originalMessage = original.messages[0];
    if (!originalMessage) throw new Error("expected welcome thread message");
    const selected = "Selected <img> & passage";
    vi.spyOn(mailClient, "getThread").mockResolvedValue({
      ...original,
      messages: [{ ...originalMessage, bodyHtml: html ? "<p>Selected &lt;img&gt; &amp; passage</p>" : "", bodyText: selected }],
    });
    const createDraft = vi.spyOn(mailClient, "createDraft");
    const saveDraft = vi.spyOn(mailClient, "saveDraft");
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    const body = screen.getByTestId("message-body");
    const frame = html ? body as HTMLIFrameElement : null;
    const doc = frame?.contentDocument ?? document;
    // jsdom does not load srcdoc; install the selected text in its frame document.
    if (frame) doc.body.textContent = selected;
    const range = doc.createRange();
    range.selectNodeContents(frame ? doc.body : body);
    const selection = frame ? frame.contentWindow!.getSelection()! : window.getSelection()!;
    selection.removeAllRanges();
    selection.addRange(range);
    if (frame) frame.focus();

    if (key) fireEvent.keyDown(window, { key });
    else {
      const button = screen.getByRole("button", { name: label });
      expect(fireEvent.mouseDown(button, { button: 0 })).toBe(false);
      fireEvent.click(button);
    }

    const composer = await screen.findByRole("dialog", { name: mode === "forward" ? "Forward Message" : "Reply Message" });
    expect(createDraft).toHaveBeenCalledWith(mode, originalMessage.id, original.thread.accountId);
    await waitFor(() => expect(saveDraft).toHaveBeenCalled());
    const firstSave = saveDraft.mock.calls[0];
    if (!firstSave) throw new Error("expected saveDraft call");
    const saved = firstSave[0];
    if (mode === "forward") {
      expect(saved.forwardedContent?.text).toContain(`> ${selected}`);
      expect(saved.forwardedContent?.html).toContain('blockquote type="cite"');
      expect(within(composer).getByRole("region", { name: "Forwarded message" })).toBeInTheDocument();
    } else {
      expect(within(composer).getByRole("textbox", { name: "Quoted Text" })).toBeVisible();
      expect(within(composer).getByRole("textbox", { name: "Quoted Text" }).querySelector("blockquote")).toHaveTextContent(selected);
      expect(within(composer).getByRole("textbox", { name: "Message Body" })).toHaveFocus();
      expect(saved.body).toContain(`> ${selected}`);
    }
    expect(JSON.stringify(saved)).not.toContain("A keyboard-first inbox");
    selection.removeAllRanges();
  });

  it("expands, activates, and scrolls to a message picked from the context panel's thread outline", async () => {
    const { getThread } = await withMessages((template) => [
      ...Array.from({ length: 5 }, (_, index) => ({
        ...template,
        id: `outline-${index}`,
        sentAt: `2026-03-0${index + 1}T16:30:00Z`,
        bodyHtml: `<p>Outline body ${index}</p>`,
        bodyText: `Outline snippet ${index}`,
        unread: false,
      })),
      { ...template, unread: false },
    ]);
    const scrollIntoView = vi.fn();
    const originalScroll = HTMLElement.prototype.scrollIntoView;
    HTMLElement.prototype.scrollIntoView = scrollIntoView;

    try {
      const { container } = render(<App />);
      await findOpenConversation("Welcome to ThreeStrands");
      const outline = await screen.findByRole("region", { name: "This thread" });
      // DESIGN: 3 rows before Show more — oldest needs one expansion.
      fireEvent.click(within(outline).getByRole("button", { name: "Show 3 more" }));
      const target = container.querySelector<HTMLElement>('[data-message-id="outline-0"]')!;
      expect(target).toHaveClass("message-card-collapsed");
      scrollIntoView.mockClear();

      fireEvent.click(within(outline).getByRole("button", { name: /Outline snippet 0/ }));

      await waitFor(() => expect(container.querySelector('[data-message-id="outline-0"]')).toHaveClass("message-card-expanded", "message-active"));
      await waitFor(() => expect(scrollIntoView.mock.contexts).toContain(container.querySelector('[data-message-id="outline-0"]')));
    } finally {
      HTMLElement.prototype.scrollIntoView = originalScroll;
      getThread.mockRestore();
    }
  });

  it("restores the quoted text after collapsing a message or reopening Mail", async () => {
    await withMessages((template) => [{
      ...template,
      bodyHtml: "",
      bodyText: "The room is booked.\n\n------ Original Message ------\nFrom A. Sender\nCan we reserve Cedar Room?",
    }]);

    const quote = "Can we reserve Cedar Room?";
    const first = render(<App />);
    const show = await screen.findByRole("button", { name: "Show quoted content" });
    expect(screen.getByTestId("message-body")).not.toHaveTextContent(quote);
    fireEvent.click(show);
    expect(screen.getByTestId("message-body")).toHaveTextContent(quote);

    fireEvent.click(screen.getByRole("button", { name: /^Collapse message from/ }));
    expect(screen.queryByTestId("message-body")).not.toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: /The room is booked/ }));
    expect(screen.getByTestId("message-body")).toHaveTextContent(quote);
    first.unmount();

    const reopened = render(<App />);
    fireEvent.click(await screen.findByRole("button", { name: "Hide quoted content" }));
    expect(screen.getByTestId("message-body")).not.toHaveTextContent(quote);
    reopened.unmount();

    render(<App />);
    expect(await screen.findByRole("button", { name: "Show quoted content" })).toBeInTheDocument();
    expect(screen.getByTestId("message-body")).not.toHaveTextContent(quote);
  });

  it("toggles only the prior message card whose header was clicked", async () => {
    const { getThread, latest } = await withMessages((template) => [
      {
        ...template,
        id: "welcome-first",
        sentAt: "2026-03-03T16:30:00Z",
        bodyHtml: "<p>First message body</p>",
        bodyText: "First message snippet",
        unread: false,
      },
      {
        ...template,
        id: "welcome-second",
        sentAt: "2026-03-04T16:30:00Z",
        bodyHtml: "<p>Second message body</p>",
        bodyText: "Second message snippet",
        unread: false,
      },
      { ...template, unread: false },
    ]);

    try {
      const { container } = render(<App />);
      await findOpenConversation("Welcome to ThreeStrands");

      expect(container.querySelectorAll("article.message-card")).toHaveLength(3);
      expect(container.querySelectorAll("button.message-card-toggle[aria-expanded='false']")).toHaveLength(2);
      expect(screen.getAllByTestId("message-body")).toHaveLength(1);

      const firstArticle = container.querySelector<HTMLElement>('[data-message-id="welcome-first"]')!;
      const secondArticle = container.querySelector<HTMLElement>('[data-message-id="welcome-second"]')!;
      const latestArticle = container.querySelector<HTMLElement>(`[data-message-id="${latest.id}"]`)!;
      expect(latestArticle).toHaveClass("message-card-expanded", "message-active");

      let firstHeader = within(firstArticle).getByRole("button", { name: /First message snippet/ });
      expect(firstHeader).toHaveAttribute("aria-expanded", "false");
      expect(firstHeader).toHaveAttribute("aria-controls", "message-body-0");
      firstHeader.focus();
      fireEvent.keyDown(firstHeader, { key: "Enter" });

      // Expanding swaps the condensed snippet header for the full sender/recipient header.
      firstHeader = within(firstArticle).getByRole("button", { name: /Collapse message from/ });
      expect(firstHeader).toHaveClass("message-expanded-toggle");
      expect(firstArticle.querySelector("header")).toHaveClass("message-expanded-header");
      expect(firstHeader).toHaveAttribute("aria-expanded", "true");
      expect(firstArticle).toHaveClass("message-card-expanded", "message-active");
      expect(latestArticle).not.toHaveClass("message-active");
      expect(firstHeader).toHaveFocus();
      expect(screen.getAllByTestId("message-body")).toHaveLength(2);
      expect(within(secondArticle).getByRole("button", { name: /Second message snippet/ })).toBeInTheDocument();

      fireEvent.keyDown(firstHeader, { key: "Enter" });

      firstHeader = within(firstArticle).getByRole("button", { name: /First message snippet/ });
      expect(firstHeader).toHaveAttribute("aria-expanded", "false");
      expect(firstHeader).toHaveFocus();
      expect(screen.getAllByTestId("message-body")).toHaveLength(1);

      const secondHeader = within(secondArticle).getByRole("button", { name: /Second message snippet/ });
      const latestHeader = within(latestArticle).getByRole("button", { name: /Collapse message from/ });
      await act(async () => {
        window.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight" }));
      });
      expect(secondHeader).toHaveFocus();
      await act(async () => {
        window.dispatchEvent(new KeyboardEvent("keydown", { key: "n" }));
      });
      expect(latestHeader).toHaveFocus();
      await act(async () => {
        window.dispatchEvent(new KeyboardEvent("keydown", { key: "p" }));
      });
      expect(secondHeader).toHaveFocus();
      await act(async () => {
        window.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowLeft" }));
      });
      expect(firstHeader).toHaveFocus();

      fireEvent.click(latestHeader);
      expect(latestArticle).toHaveClass("message-card-collapsed", "message-active");
      expect(within(latestArticle).getByRole("button")).toHaveAttribute("aria-expanded", "false");
    } finally {
      getThread.mockRestore();
    }
  });
});

describe("read state and auto-read", () => {
  useConversationFixture();

  // The timer and its explicit-unread rule live in useThreadMutations.test.ts; this keeps
  // the Settings field's wiring to the hook.
  it("reschedules auto-read when its delay changes without reverting an explicit unread action", async () => {
    await mailClient.mutateThread({ kind: "read", threadId: "welcome", value: false });
    localStorage.setItem("threestrands.settings.autoReadDelaySeconds", "60");
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    expect(screen.getByRole("button", { name: "Mark Read (u)" })).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Settings (Ctrl+,)" }));
    const settings = await screen.findByRole("dialog", { name: "Settings" });
    // Settings remembers its last section; mark-read timing lives on Reading & Triage.
    fireEvent.click(within(settings).getByRole("button", { name: "Reading & Triage" }));
    fireEvent.change(within(settings).getByRole("spinbutton", { name: "Mark Read Delay in Seconds" }), {
      target: { value: "1" },
    });
    fireEvent.keyDown(window, { key: "Escape" });

    await advance(1000);
    await screen.findByRole("button", { name: "Mark Unread (u)" });

    fireEvent.click(screen.getByRole("button", { name: "Mark Unread (u)" }));
    await screen.findByRole("button", { name: "Mark Read (u)" });
    await advance(2000);
    expect(screen.getByRole("button", { name: "Mark Read (u)" })).toBeInTheDocument();
  });

  it("does not scroll when the delayed auto-read update runs while a reply is open", async () => {
    await mailClient.mutateThread({ kind: "read", threadId: "welcome", value: false });
    const scrollIntoView = vi.fn();
    const originalScrollIntoView = HTMLElement.prototype.scrollIntoView;
    HTMLElement.prototype.scrollIntoView = scrollIntoView;

    try {
      render(<App />);
      await findOpenConversation("Welcome to ThreeStrands");
      await waitFor(() => expect(scrollIntoView).toHaveBeenCalled());
      scrollIntoView.mockClear();

      await act(async () => {
        window.dispatchEvent(new KeyboardEvent("keydown", { key: "r" }));
      });
      await screen.findByRole("dialog", { name: "Reply Message" });

      await advance(3000);
      await screen.findByRole("button", { name: "Mark Unread (u)" });
      expect(scrollIntoView).not.toHaveBeenCalled();
    } finally {
      if (originalScrollIntoView) HTMLElement.prototype.scrollIntoView = originalScrollIntoView;
      else delete (HTMLElement.prototype as Partial<HTMLElement>).scrollIntoView;
    }
  });
});
