import { markdownEntityLink } from "./noteEntities";
import type { Draft, OutboxItem } from "./correspondence";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, onTestFinished, vi } from "vitest";
import { App, NOTICE_TIMEOUT_MS } from "./App";
import { attachmentSharingClient } from "./attachmentSharingClient";
import { mailClient } from "./data/client";
import type { ReaderMessageBody, ThreadDetail, ThreadTask } from "./domain";
import { DETAIL_LOADING_DELAY_MS } from "./MailWorkspace";
import { SEARCH_DEBOUNCE_MS } from "./SearchField";
import { clearScheduleCache } from "./calendarScheduleCache";
import { contactProfile } from "./test/contactProfile";
import { openMessageLink } from "./mailtoLink";
import { mockConnectedCalendar, selectFolder, threadTask, withMessages, withWorkAccount, findOpenConversation } from "./test/appHarness";

vi.mock("./openExternal", () => ({ openUrl: vi.fn(() => Promise.resolve()) }));

// Spies on the shared mail client outlive the test that made them unless they
// are restored, and a later test then reads the mocked answer (for example a
// stubbed Keep in Touch list changes the Contacts badge). Restore after every
// test so the file passes in any order.
afterEach(() => {
  vi.restoreAllMocks();
});

const demoThreadIds = ["welcome", "roadmap", "privacy"];

async function archiveSelected() {
  const button = await screen.findByRole("button", { name: "Archive (e)" });
  await act(async () => {
    button.click();
  });
}

async function advance(ms: number) {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(ms);
  });
}

async function resetDemoThreads({ labels = false, stars = false }: { labels?: boolean; stars?: boolean } = {}) {
  localStorage.removeItem("threestrands.demoCorrespondence");
  for (const threadId of demoThreadIds) {
    await mailClient.mutateThread({ kind: "archive", threadId, value: false });
    await mailClient.mutateThread({ kind: "spam", threadId, value: false });
    await mailClient.mutateThread({ kind: "trash", threadId, value: false });
    if (stars) await mailClient.mutateThread({ kind: "star", threadId, value: false });
    if (labels) await mailClient.mutateThread({ kind: "label", threadId, labelId: "work", value: false });
  }
}

/** Resets demo threads and reading settings, and runs each test on advanceable fake timers. */
function useConversationFixture() {
  beforeEach(async () => {
    await resetDemoThreads({ labels: true });
    localStorage.removeItem("threestrands.settings.autoReadDelaySeconds");
    localStorage.removeItem("threestrands.settings.labelUsageByAccount");
    vi.useFakeTimers({ shouldAdvanceTime: true });
  });

  afterEach(() => {
    cleanup();
    // Restore spies (including any on timer functions) while the fake clock is
    // still installed, so a later restoreAllMocks cannot reinstate a fake timer.
    vi.restoreAllMocks();
    vi.useRealTimers();
  });
}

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
    const selected = "Selected <img> & passage";
    vi.spyOn(mailClient, "getThread").mockResolvedValue({
      ...original,
      messages: [{ ...original.messages[0], bodyHtml: html ? "<p>Selected &lt;img&gt; &amp; passage</p>" : "", bodyText: selected }],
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
    expect(createDraft).toHaveBeenCalledWith(mode, original.messages[0].id, original.thread.accountId);
    await waitFor(() => expect(saveDraft).toHaveBeenCalled());
    const saved = saveDraft.mock.calls[0][0];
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

describe("conversation shortcuts", () => {
  useConversationFixture();

  it("pulling the mail list refreshes the selected server account", async () => {
    await withWorkAccount();
    const sync = vi.spyOn(mailClient, "sync");
    render(<App />);
    fireEvent.click(await screen.findByRole("radio", { name: "Work" }));
    await act(async () => { fireEvent.wheel(screen.getByRole("listbox", { name: "Inbox" }), { deltaY: -100 }); });
    expect(sync).toHaveBeenCalledWith({ catchUp: false, accountId: "work@example.com" });
    sync.mockClear();
    fireEvent.click(screen.getByRole("radio", { name: /All accounts/i }));
    await act(async () => { fireEvent.wheel(screen.getByRole("listbox", { name: "Inbox" }), { deltaY: -100 }); });
    expect(sync).toHaveBeenCalledWith({ catchUp: false });
  });

  it("keeps a reply focused when a refreshed inbox drops its conversation", async () => {
    const page = vi.spyOn(mailClient, "listThreadsPage");
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    const inbox = screen.getByRole("listbox", { name: "Inbox" });
    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "r" }));
    });
    const composer = await screen.findByRole("dialog", { name: "Reply Message" });
    const body = within(composer).getByRole("textbox", { name: "Message Body" });
    body.focus();
    body.textContent = "I am still writing this reply.";
    fireEvent.input(body);

    const others = (await mailClient.listThreads()).filter((thread) => thread.id !== "welcome");
    page.mockResolvedValue({ threads: others, hasMore: false });
    await act(async () => { fireEvent.wheel(inbox, { deltaY: -100 }); });

    expect(within(inbox).queryByRole("option", { name: /Welcome to ThreeStrands/ })).not.toBeInTheDocument();
    expect(screen.getByRole("dialog", { name: "Reply Message" })).toBe(composer);
    expect(body).toHaveTextContent("I am still writing this reply.");
    expect(body).toHaveFocus();
  });

  it("switches from pointer hover to keyboard navigation after clicking a conversation", async () => {
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    const list = screen.getByRole("listbox", { name: "Inbox" });
    const rows = within(list).getAllByRole("option");
    fireEvent.pointerDown(rows[0]!);
    fireEvent.click(rows[0]!);
    expect(list).toHaveAttribute("data-input-mode", "pointer");

    fireEvent.keyDown(window, { key: "j" });
    expect(list).toHaveAttribute("data-input-mode", "keyboard");
    expect(rows[0]).toHaveAttribute("aria-selected", "false");
    expect(rows[1]).toHaveAttribute("aria-selected", "true");

    fireEvent.pointerMove(rows[0]!);
    expect(list).toHaveAttribute("data-input-mode", "pointer");
    expect(rows[1]).toHaveAttribute("aria-selected", "true");
  });

  it("brings the selected inbox row back into view after visiting another workspace", async () => {
    const scrollIntoView = vi.fn();
    const originalScrollIntoView = HTMLElement.prototype.scrollIntoView;
    HTMLElement.prototype.scrollIntoView = scrollIntoView;
    try {
      render(<App />);
      const inbox = await screen.findByRole("listbox", { name: "Inbox" });
      const subject = "Your inbox stays local";
      const row = await within(inbox).findByRole("option", { name: new RegExp(subject) });
      fireEvent.click(row);
      await screen.findByRole("heading", { name: subject });

      for (const workspace of [/^Agents \(7\)/, /^Contacts \(5\)/]) {
        fireEvent.click(screen.getByRole("button", { name: workspace }));
        expect(screen.queryByRole("listbox", { name: "Inbox" })).not.toBeInTheDocument();
        scrollIntoView.mockClear();

        fireEvent.click(screen.getByRole("button", { name: "Inbox (1)" }));
        const restoredInbox = screen.getByRole("listbox", { name: "Inbox" });
        const selectedRow = within(restoredInbox).getByRole("option", { selected: true });
        expect(selectedRow).toHaveAccessibleName(new RegExp(subject));
        expect(screen.getByRole("heading", { name: subject })).toBeInTheDocument();
        expect(scrollIntoView.mock.contexts).toContain(selectedRow);
      }
    } finally {
      if (originalScrollIntoView) HTMLElement.prototype.scrollIntoView = originalScrollIntoView;
      else delete (HTMLElement.prototype as Partial<HTMLElement>).scrollIntoView;
    }
  });

  it("keeps an archived result in an all-mail search but drops a trashed one", async () => {
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "/" }));
    });
    const search = await screen.findByRole("textbox", { name: "Search Mail" });
    fireEvent.change(search, { target: { value: "Welcome" } });
    const list = screen.getByRole("listbox");
    const welcomeRow = () => within(list).queryByRole("option", { name: /Welcome to ThreeStrands/ });
    await waitFor(() => expect(within(welcomeRow()!).getByText("Inbox")).toBeInTheDocument());

    await archiveSelected();
    expect(welcomeRow()).toBeInTheDocument();
    await waitFor(() => expect(within(welcomeRow()!).queryByText("Inbox")).not.toBeInTheDocument());

    await act(async () => {
      screen.getByRole("button", { name: "Trash (#)" }).click();
    });
    await waitFor(() => expect(welcomeRow()).not.toBeInTheDocument());
  });

  it("marks an archived conversation not done with Shift+e", async () => {
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");

    await archiveSelected();
    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "/" }));
    });
    const search = await screen.findByRole("textbox", { name: "Search Mail" });
    fireEvent.change(search, { target: { value: "Welcome" } });
    // Search covers all mail by default, so the archived thread is found
    // without narrowing or widening anything.
    const inboxOnly = await screen.findByRole("button", { name: "Search Only the Inbox" });
    expect(inboxOnly).toHaveAttribute("aria-pressed", "false");
    await findOpenConversation("Welcome to ThreeStrands");

    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "E", shiftKey: true }));
    });

    expect(await screen.findByRole("status")).toHaveTextContent("Conversation marked as not done");
  });

  it("confirms and sends unsubscribe with Cmd+u", async () => {
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    expect(await screen.findByRole("button", { name: "Unsubscribe (Ctrl+U)" })).toBeVisible();

    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "u", metaKey: true }));
    });

    const dialog = await screen.findByRole("dialog", { name: "Unsubscribe" });
    expect(dialog).toHaveTextContent("threestrands.example");
    expect(dialog).toHaveTextContent("One-Click Request");
    await act(async () => {
      screen.getByRole("button", { name: "Send One-Click Request" }).click();
    });

    expect(await screen.findByRole("status")).toHaveTextContent("Unsubscribe request sent");
    expect(screen.queryByRole("dialog", { name: "Unsubscribe" })).not.toBeInTheDocument();
  });
});

describe("steady reader header while the next conversation loads", () => {
  useConversationFixture();

  it("keeps the reader header mounted on the selected row, delays the loading text, and holds the rail header", async () => {
    const originalGetThread = mailClient.getThread.bind(mailClient);
    const roadmapDetail = await originalGetThread("roadmap", { headersOnly: true });
    let resolveRoadmap!: (detail: ThreadDetail) => void;
    const roadmapPromise = new Promise<ThreadDetail>((resolve) => { resolveRoadmap = resolve; });
    vi.spyOn(mailClient, "getThread").mockImplementation((id, options) =>
      id === "roadmap" && options?.headersOnly ? roadmapPromise : originalGetThread(id, options));

    const { container } = render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    const panel = await screen.findByRole("complementary", { name: "Conversation context" });
    await waitFor(() => expect(panel.querySelector(".context-ai-row")).not.toBeNull());
    const headerNode = container.querySelector(".reader-header");
    expect(headerNode).not.toBeNull();

    fireEvent.click(screen.getByRole("option", { name: /Phase 1: read and triage/ }));

    // The same header element now shows the newly selected row, not the
    // previous conversation, while its messages are still loading.
    expect(container.querySelector(".reader-header")).toBe(headerNode);
    expect(screen.getByRole("heading", { name: /Phase 1: read and triage/ })).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Welcome to ThreeStrands" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Unsubscribe (Ctrl+U)" })).toBeDisabled();
    // The rail holds an empty sky-cap header and shows no idle content.
    expect(panel.querySelector(".context-panel-sky-cap")).not.toBeNull();
    expect(panel.querySelector(".context-ai-row")).toBeNull();
    // The body is quietly empty until the loading delay passes.
    const reader = await screen.findByRole("region", { name: "Conversation" });
    expect(within(reader).getByRole("status").textContent).toBe("");
    expect(screen.queryByText("Loading conversation…")).not.toBeInTheDocument();

    await advance(DETAIL_LOADING_DELAY_MS);
    expect(screen.getByText("Loading conversation…")).toBeInTheDocument();

    await act(async () => { resolveRoadmap(roadmapDetail); });
    await waitFor(() => expect(panel.querySelector(".context-ai-row")).not.toBeNull());
    expect(panel.querySelector(".context-panel-sky-cap")).toBeNull();
    expect(screen.queryByText("Loading conversation…")).not.toBeInTheDocument();
    expect(container.querySelector(".reader-header")).toBe(headerNode);
  });

  it("shows Unsubscribe disabled with a No unsubscribe link tooltip when there is no link, enabled otherwise", async () => {
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    const enabledButton = screen.getByRole("button", { name: "Unsubscribe (Ctrl+U)" });
    expect(enabledButton).toBeEnabled();
    const enabledTooltip = enabledButton.closest(".tooltip-anchor")?.querySelector('[role="tooltip"]');
    expect(enabledTooltip).toHaveTextContent("Unsubscribe");
    expect(enabledTooltip).not.toHaveTextContent("No unsubscribe link");

    fireEvent.click(screen.getByRole("option", { name: /Phase 1: read and triage/ }));
    await findOpenConversation(/Phase 1: read and triage/);
    const panel = await screen.findByRole("complementary", { name: "Conversation context" });
    await waitFor(() => expect(panel.querySelector(".context-ai-row")).not.toBeNull());

    const disabledButton = screen.getByRole("button", { name: "Unsubscribe (Ctrl+U)" });
    expect(disabledButton).toBeDisabled();
    const disabledTooltip = disabledButton.closest(".tooltip-anchor")?.querySelector('[role="tooltip"]');
    expect(disabledTooltip).toHaveTextContent("No unsubscribe link");

    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "u", metaKey: true }));
    });
    expect(screen.queryByRole("dialog", { name: "Unsubscribe" })).not.toBeInTheDocument();
  });
});

describe("bulk sender decisions in the context panel", () => {
  useConversationFixture();

  it("archives every Inbox conversation from the sender, including ones the list has not loaded, with Undo", async () => {
    vi.spyOn(mailClient, "senderHistory").mockResolvedValue({
      receivedCount: 3, readCount: 1, firstAt: "2026-06-01T00:00:00Z", lastSentAt: null, recentReceivedAt: [],
      inboxThreadIds: ["welcome", "roadmap", "not-loaded"], threads: [],
    });
    const mutateThreads = vi.spyOn(mailClient, "mutateThreads").mockResolvedValue();
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    const panel = await screen.findByRole("complementary", { name: "Conversation context" });
    const sender = await within(panel).findByRole("region", { name: "Recent emails" });
    expect(within(panel).getByRole("region", { name: "Sender checks" })).toBeInTheDocument();

    fireEvent.click(within(sender).getByRole("button", { name: "Sender actions" }));
    await act(async () => {
      within(sender).getByRole("menuitem", { name: "Archive 3 conversations in Inbox" }).click();
    });
    await waitFor(() => expect(mutateThreads).toHaveBeenCalledWith([
      { kind: "archive", threadId: "welcome", value: true },
      { kind: "archive", threadId: "roadmap", value: true },
      { kind: "archive", threadId: "not-loaded", value: true },
    ]));
    expect(await screen.findByRole("status")).toHaveTextContent("Archived 3 conversations");

    await act(async () => {
      screen.getByRole("button", { name: "Undo" }).click();
    });
    await waitFor(() => expect(mutateThreads).toHaveBeenLastCalledWith([
      { kind: "archive", threadId: "welcome", value: false },
      { kind: "archive", threadId: "roadmap", value: false },
      { kind: "archive", threadId: "not-loaded", value: false },
    ]));
  });

  it("marks a file's source conversation as spam from Files, re-reads the list, and Undo restores it", async () => {
    const file = { accountId: "you@example.com", messageId: "files-spam", threadId: "not-loaded", subject: "Invoice", sentAt: "2026-10-01T12:00:00Z", sender: "Mallory <mallory@example.net>", direction: "received" as const, attachment: { id: "bad", filename: "invoice.pdf.exe", mimeType: "application/octet-stream", size: 9000 }, starred: false, availability: "download" as const };
    const listFiles = vi.spyOn(mailClient, "listFiles").mockResolvedValue({ files: [file], total: 1 });
    const mutateThreads = vi.spyOn(mailClient, "mutateThreads").mockResolvedValue();
    render(<App />);
    await screen.findByRole("region", { name: "Inbox" });
    fireEvent.click(within(screen.getByRole("navigation", { name: "Mailboxes" })).getByRole("button", { name: "Files (6)" }));
    const details = await screen.findByRole("complementary", { name: "File context" });
    const markSpam = await within(details).findByRole("button", { name: "Mark Spam" });
    const readsBefore = listFiles.mock.calls.length;
    listFiles.mockResolvedValue({ files: [], total: 0 });

    await act(async () => { markSpam.click(); });
    await waitFor(() => expect(mutateThreads).toHaveBeenCalledWith([{ kind: "spam", threadId: "not-loaded", value: true }]));
    expect(await screen.findByRole("status")).toHaveTextContent("Conversation marked as spam");
    await waitFor(() => expect(listFiles.mock.calls.length).toBeGreaterThan(readsBefore));
    await waitFor(() => expect(within(details).queryByRole("button", { name: "Mark Spam" })).not.toBeInTheDocument());

    const readsAfterSpam = listFiles.mock.calls.length;
    await act(async () => { screen.getByRole("button", { name: "Undo" }).click(); });
    await waitFor(() => expect(mutateThreads).toHaveBeenLastCalledWith([{ kind: "spam", threadId: "not-loaded", value: false }], { undoBlocks: [] }));
    await waitFor(() => expect(listFiles.mock.calls.length).toBeGreaterThan(readsAfterSpam));
  });

  it("mutes the sender from a dialog, archiving their Inbox mail, and Undo puts everything back", async () => {
    vi.spyOn(mailClient, "senderHistory").mockResolvedValue({
      receivedCount: 2, readCount: 0, firstAt: "2026-06-01T00:00:00Z", lastSentAt: null, recentReceivedAt: [],
      inboxThreadIds: ["welcome", "roadmap"], threads: [],
    });
    const mute = vi.spyOn(mailClient, "muteSender");
    const remove = vi.spyOn(mailClient, "deleteSenderRule");
    const mutateThreads = vi.spyOn(mailClient, "mutateThreads");
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    const sender = await screen.findByRole("region", { name: "Recent emails" });
    fireEvent.click(within(sender).getByRole("button", { name: "Sender actions" }));
    await act(async () => {
      within(sender).getByRole("menuitem", { name: "Mute…" }).click();
    });
    const dialog = await screen.findByRole("dialog", { name: "Mute Sender" });
    const email = within(dialog).getByRole("option", { name: /^Address / }).textContent!.replace(/^Address /, "");
    expect(mute).not.toHaveBeenCalled();
    await act(async () => {
      within(dialog).getByRole("button", { name: "Mute Sender" }).click();
    });
    await waitFor(() => expect(mute).toHaveBeenCalledWith(expect.any(String), "address", email, ["welcome", "roadmap"]));
    const result = await mute.mock.results[0].value;
    expect(result.archivedThreadIds).toEqual(["welcome", "roadmap"]);
    expect(await screen.findByRole("status")).toHaveTextContent(`Muted ${email} and archived 2 conversations`);
    expect(screen.queryByRole("dialog", { name: "Mute Sender" })).not.toBeInTheDocument();

    mutateThreads.mockClear();
    await act(async () => {
      screen.getByRole("button", { name: "Undo" }).click();
    });
    await waitFor(() => expect(remove).toHaveBeenCalledWith(result.rule.id));
    await waitFor(() => expect(mutateThreads).toHaveBeenCalledWith(expect.arrayContaining([
      { kind: "archive", threadId: "welcome", value: false },
      { kind: "archive", threadId: "roadmap", value: false },
      ...result.unreadThreadIds.map((threadId: string) => ({ kind: "read", threadId, value: false })),
    ])));
    expect(await mailClient.listSenderRules()).toEqual([]);
  });

  it("unmutes a muted sender from the panel", async () => {
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    const sender = await screen.findByRole("region", { name: "Recent emails" });
    fireEvent.click(within(sender).getByRole("button", { name: "Sender actions" }));
    await act(async () => {
      within(sender).getByRole("menuitem", { name: "Mute…" }).click();
    });
    const dialog = await screen.findByRole("dialog", { name: "Mute Sender" });
    // Keep this conversation open by leaving the Inbox as it is.
    const archive = within(dialog).queryByRole("checkbox");
    if (archive) fireEvent.click(archive);
    await act(async () => {
      within(dialog).getByRole("button", { name: "Mute Sender" }).click();
    });
    const muted = await screen.findByRole("region", { name: "Recent emails" });
    expect(await within(muted).findByText("Muted", { exact: true })).toBeInTheDocument();
    fireEvent.click(within(muted).getByRole("button", { name: "Sender actions" }));
    const unmute = within(muted).getByRole("menuitem", { name: "Unmute" });
    await act(async () => {
      unmute.click();
    });
    expect(await screen.findByRole("status")).toHaveTextContent(/^Unmuted /);
    expect(await mailClient.listSenderRules()).toEqual([]);
  });

  it("creates a split for the sender from a dialog and reports it", async () => {
    const create = vi.spyOn(mailClient, "createSplitInbox");
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    const sender = await screen.findByRole("region", { name: "Recent emails" });
    fireEvent.click(within(sender).getByRole("button", { name: "Sender actions" }));
    await act(async () => {
      within(sender).getByRole("menuitem", { name: "New Split…" }).click();
    });
    const dialog = await screen.findByRole("dialog", { name: "New Split" });
    expect(create).not.toHaveBeenCalled();
    await act(async () => {
      within(dialog).getByRole("button", { name: "Create Split" }).click();
    });
    await waitFor(() => expect(create).toHaveBeenCalledWith(expect.any(String), "pattern", expect.stringContaining("@"), expect.any(String)));
    expect(await screen.findByRole("status")).toHaveTextContent(/^Created the .+ split$/);
    expect(screen.queryByRole("dialog", { name: "New Split" })).not.toBeInTheDocument();
    const created = await create.mock.results[0].value;
    await mailClient.deleteSplitInbox(created.id);
  });
});

describe("keyboard-first task and action workspaces", () => {
  beforeEach(() => resetDemoThreads());

  afterEach(cleanup);

  it("opens keyboard help with ? rather than a toolbar button", async () => {
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    expect(screen.queryByRole("button", { name: /Keyboard Shortcuts/ })).not.toBeInTheDocument();
    fireEvent.keyDown(window, { key: "?" });
    expect(await screen.findByRole("dialog", { name: "Keyboard Shortcuts" })).toBeInTheDocument();
  });

  it("hides Mail's side panel with a backslash or its divider, keeps it mounted, and remembers it apart from other views", async () => {
    localStorage.clear();
    const { container } = render(<App />);
    await screen.findByRole("button", { name: "Archive (e)" });
    const shell = container.querySelector("main.app-shell")!;
    const panel = await screen.findByRole("complementary", { name: "Conversation context" });
    expect(screen.getByRole("separator", { name: "Resize Context" })).toHaveAttribute("aria-controls", panel.id);
    fireEvent.keyDown(window, { key: "\\" });
    expect(shell).toHaveClass("side-panel-collapsed");
    // Hidden by the layout, the panel keeps its state for when it returns.
    expect(panel).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Show Context" }));
    expect(shell).not.toHaveClass("side-panel-collapsed");
    fireEvent.keyDown(window, { key: "\\" });
    expect(shell).toHaveClass("side-panel-collapsed");
    fireEvent.click(screen.getByRole("button", { name: "Notes (4)" }));
    expect(await screen.findByRole("complementary", { name: "Note context" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Inbox (1)" }));
    await waitFor(() => expect(shell).toHaveClass("side-panel-collapsed"));
    fireEvent.keyDown(window, { key: "\\" });
    expect(shell).not.toHaveClass("side-panel-collapsed");
  });

  it("opens task entry as a modal without changing the right workspace", async () => {
    render(<App />);
    await screen.findByRole("button", { name: "Archive (e)" });

    fireEvent.keyDown(window, { key: "d" });
    const dialog = await screen.findByRole("dialog", { name: "Add Task" });
    expect(within(dialog).getByRole("textbox", { name: "Title" })).toHaveFocus();
    expect(screen.queryByRole("complementary", { name: "Actions" })).not.toBeInTheDocument();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.queryByRole("dialog", { name: "Add Task" })).not.toBeInTheDocument();
  });

  it("switches directly between mail and task views, with 0 opening Today", async () => {
    let taskStore: ThreadTask[] = [];
    const listTasks = vi.spyOn(mailClient, "listTasks").mockImplementation(async () => taskStore);
    const createTask = vi.spyOn(mailClient, "createTask").mockImplementation(async (request) => {
      const task = {
      id: "task-title-first", accountId: "demo@example.com", threadId: null, sourceMessageId: null,
      subjectSnapshot: null, title: request.title, notes: null, kind: "action", dueKind: "none",
      dueValue: null, timeZone: null, repeatIntervalDays: null, status: "open", completionSource: null,
      evidenceText: null, waitAfter: null, createdAt: "2026-09-19T10:00:00Z", updatedAt: "2026-09-19T10:00:00Z", completedAt: null,
      } satisfies ThreadTask;
      taskStore = [task];
      return task;
    });
    try {
    render(<App />);
    await screen.findByRole("region", { name: "Inbox" });

    fireEvent.keyDown(window, { key: "3" });
    const workspace = screen.getByRole("region", { name: "Tasks" });
    expect(workspace).toBeInTheDocument();

    fireEvent.keyDown(window, { key: "d" });
    const quickAdd = await screen.findByRole("dialog", { name: "Add Task" });
    const titleField = within(quickAdd).getByRole("textbox", { name: "Task Title" });
    expect(titleField).toHaveValue("");
    expect(titleField).toHaveFocus();
    fireEvent.change(titleField, { target: { value: "Prepare launch notes" } });
    fireEvent.click(within(quickAdd).getByRole("button", { name: "Add Task" }));
    await waitFor(() => expect(createTask).toHaveBeenCalledWith({
      accountId: "demo@example.com", threadId: null, subjectSnapshot: null, title: "Prepare launch notes", kind: "action",
    }));
    await waitFor(() => expect(workspace.querySelector("#task-task-title-first")).toHaveAttribute("aria-current", "true"));
    expect(within(workspace).getByText("Prepare launch notes", { selector: "strong" })).toBeInTheDocument();
    expect(workspace.querySelector(".task-add-button")).not.toHaveAttribute("title");
    // Workspace shortcuts stay suspended while the quick-add dialog is open for batch entry.
    expect(titleField).toHaveFocus();
    fireEvent.keyDown(titleField, { key: "1" });
    expect(screen.getByRole("dialog", { name: "Add Task" })).toBeInTheDocument();
    fireEvent.click(within(quickAdd).getByRole("button", { name: "Done" }));
    expect(screen.queryByRole("dialog", { name: "Add Task" })).not.toBeInTheDocument();

    // 0 opens Today from any view, and 1 returns to Mail.
    fireEvent.keyDown(window, { key: "0" });
    expect(await screen.findByRole("region", { name: "Today" })).toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Tasks" })).not.toBeInTheDocument();

    fireEvent.keyDown(window, { key: "1" });
    expect(screen.getByRole("region", { name: "Inbox" })).toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Today" })).not.toBeInTheDocument();

    fireEvent.keyDown(window, { key: "0" });
    expect(await screen.findByRole("region", { name: "Today" })).toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Inbox" })).not.toBeInTheDocument();
    } finally {
      listTasks.mockRestore();
      createTask.mockRestore();
    }
  });

  it("restores the selected calendar week after switching to mail and back", async () => {
    const { container } = render(<App />);
    await screen.findByRole("region", { name: "Inbox" });

    fireEvent.keyDown(window, { key: "2" });
    const week = await screen.findByRole("region", { name: "Calendar week" });
    expect(container.querySelector("main")).toHaveClass("week-open");
    fireEvent.click(within(week).getByRole("button", { name: "Calendars" }));
    expect(within(week).getByRole("complementary", { name: "Calendars" })).toBeInTheDocument();
    expect(within(within(week).getByRole("complementary", { name: "Calendars" })).queryByRole("grid")).not.toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Inbox" })).not.toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Conversation" })).not.toBeInTheDocument();

    fireEvent.click(within(week).getByRole("button", { name: "Next Week (=)" }));
    const selectedWeekStart = week.querySelector(".calendar-week-day-label")?.textContent;
    expect(selectedWeekStart).toBeTruthy();

    fireEvent.keyDown(window, { key: "1" });
    expect(await screen.findByRole("region", { name: "Inbox" })).toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Calendar week" })).not.toBeInTheDocument();

    fireEvent.keyDown(window, { key: "2" });
    const restoredWeek = await screen.findByRole("region", { name: "Calendar week" });
    expect(restoredWeek.querySelector(".calendar-week-day-label")).toHaveTextContent(selectedWeekStart!);
    expect(within(restoredWeek).getByRole("complementary", { name: "Calendars" })).toBeInTheDocument();
  });

  it("restores the email reading position after visiting Contacts", async () => {
    vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => { callback(0); return 0; });
    try {
      const { container } = render(<App />);
      await findOpenConversation("Welcome to ThreeStrands");
      await waitFor(() => expect(container.querySelector(".message-stack")).not.toBeNull());
      const stack = container.querySelector<HTMLElement>(".message-stack")!;
      const latest = stack.querySelector<HTMLElement>("[data-message-id]:last-child")!;
      Object.defineProperty(stack, "clientHeight", { configurable: true, value: 600 });
      Object.defineProperty(stack, "scrollHeight", { configurable: true, value: 5000 });
      stack.getBoundingClientRect = () => ({ top: 0, bottom: 600 }) as DOMRect;
      latest.getBoundingClientRect = () => ({ top: -1800, bottom: 3200 }) as DOMRect;
      stack.scrollTop = 1800;
      fireEvent.wheel(window);
      fireEvent.scroll(stack);

      fireEvent.click(screen.getByRole("button", { name: "Contacts (5)" }));
      await screen.findByRole("heading", { name: "Contacts" });
      expect(container.querySelector(".message-stack")).toBeNull();
      fireEvent.keyDown(window, { key: "1" });
      await findOpenConversation("Welcome to ThreeStrands");
      const restored = container.querySelector<HTMLElement>(".message-stack")!;
      expect(restored).not.toBe(stack);
      expect(restored.scrollTop).toBe(1800);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("restores the selected contact after switching to Mail and back", async () => {
    const save=(name:string,email:string)=>mailClient.saveContactProfile({id:null,displayName:name,role:null,company:null,location:null,bio:null,notes:null,links:[],photoData:null,favorite:false,addresses:[email],birthday:null});
    const first=await save("A First Contact","first-selection@example.com");
    const selected=await save("Z Remembered Contact","remembered-selection@example.com");
    try {
      render(<App/>);
      await screen.findByRole("region",{name:"Inbox"});
      fireEvent.keyDown(window,{key:"5"});
      fireEvent.click(await screen.findByRole("button",{name:/Z Remembered Contact/}));
      await screen.findByRole("heading",{name:"Z Remembered Contact"});
      fireEvent.keyDown(window,{key:"1"});
      await waitFor(()=>expect(screen.queryByRole("heading",{name:"Contacts"})).not.toBeInTheDocument());
      fireEvent.keyDown(window,{key:"5"});
      expect(await screen.findByRole("heading",{name:"Z Remembered Contact"})).toBeVisible();
      expect(await screen.findByRole("button",{name:/Z Remembered Contact/})).toHaveAttribute("aria-pressed","true");
    } finally {
      cleanup();
      await mailClient.deleteContactProfile(first.id);
      await mailClient.deleteContactProfile(selected.id);
    }
  });

  it("alternates contact views with Tab and remembers the last one when the address book reopens", async () => {
    localStorage.removeItem("threestrands.contacts.view");
    try {
      render(<App />);
      await screen.findByRole("region", { name: "Inbox" });

      fireEvent.keyDown(window, { key: "5" });
      const allTab = await screen.findByRole("tab", { name: "All Contacts" });
      expect(allTab).toHaveAttribute("aria-selected", "true");

      fireEvent.keyDown(document.body, { key: "Tab" });
      expect(await screen.findByRole("tab", { name: /Keep in Touch/ })).toHaveAttribute("aria-selected", "true");
      expect(localStorage.getItem("threestrands.contacts.view")).toBe("keepInTouch");

      // Tab works from the search box too, as it does from mail search.
      fireEvent.keyDown(screen.getByRole("textbox", { name: "Search Contacts" }), { key: "Tab", shiftKey: true });
      expect(await screen.findByRole("tab", { name: "All Contacts" })).toHaveAttribute("aria-selected", "true");
      fireEvent.keyDown(document.body, { key: "Tab" });
      expect(await screen.findByRole("tab", { name: /Keep in Touch/ })).toHaveAttribute("aria-selected", "true");

      fireEvent.keyDown(window, { key: "5" });
      await waitFor(() => expect(screen.queryByRole("heading", { name: "Contacts" })).not.toBeInTheDocument());
      fireEvent.keyDown(window, { key: "5" });
      expect(await screen.findByRole("tab", { name: /Keep in Touch/ })).toHaveAttribute("aria-selected", "true");
    } finally {
      localStorage.removeItem("threestrands.contacts.view");
    }
  });

  it("orders the navbar views by their keys, with Notes on 4, and separates them from utility actions", async () => {
    render(<App />);
    await screen.findByRole("region", { name: "Inbox" });

    const navbar = screen.getByRole("navigation", { name: "Mailboxes" });
    const accountRail = navbar.querySelector(".account-rail");
    expect(accountRail).toBeInTheDocument();
    const accountsSeparator = accountRail?.nextElementSibling;
    expect(accountsSeparator).toHaveClass("sidebar-accounts-separator");
    const navGroup = accountsSeparator?.nextElementSibling;
    expect(navGroup).toHaveClass("sidebar-nav");

    const composeButton = within(navbar).getByRole("button", { name: "New Message (c)" });
    const composeGroup = composeButton.closest(".sidebar-compose");
    expect(navGroup).toContainElement(composeButton);
    expect(composeGroup).toContainElement(composeButton);
    expect(composeGroup?.nextElementSibling).toContainElement(within(navbar).getByRole("button", { name: "Today (0)" }));
    const tasksButton = within(navbar).getByRole("button", { name: "Tasks (3)" });
    const notesButton = within(navbar).getByRole("button", { name: "Notes (4)" });
    expect(tasksButton.parentElement?.nextElementSibling).toContainElement(notesButton);
    const contactsButton = within(navbar).getByRole("button", { name: "Contacts (5)" });
    expect(notesButton.parentElement?.nextElementSibling).toContainElement(contactsButton);

    const filesButton = within(navbar).getByRole("button", { name: "Files (6)" });
    expect(contactsButton.parentElement?.nextElementSibling).toContainElement(filesButton);
    const agentsButton = within(navbar).getByRole("button", { name: "Agents (7)" });
    expect(filesButton.parentElement?.nextElementSibling).toContainElement(agentsButton);
    const secondaryGroup = filesButton.closest(".sidebar-secondary");
    expect(secondaryGroup).toContainElement(agentsButton);
    expect(secondaryGroup?.parentElement).toBe(navGroup);
    expect(secondaryGroup?.nextElementSibling).toBeNull();

    const spacer = navGroup?.nextElementSibling;
    expect(spacer).toHaveClass("sidebar-spacer");
    const separator = spacer?.nextElementSibling;
    expect(separator).toHaveClass("sidebar-nav-separator");
    const utilities = separator?.nextElementSibling;
    expect(utilities).toHaveClass("sidebar-utilities");
    expect(utilities).toContainElement(within(navbar).getByRole("button", { name: "Refresh Mail" }));
    expect(utilities).toContainElement(within(navbar).getByRole("button", { name: /^Settings \(/ }));
  });

  it("badges the navbar Contacts button with reminders that are due and opens on Keep in Touch from the palette", async () => {
    const day = 86_400_000;
    const contact = (id: string, dueInDays: number) => contactProfile({
      id, displayName: id, addresses: [`${id}@example.com`],
      keepInTouch: { intervalDays: 7, startedAt: null, snoozedUntil: null, snoozedAt: null, lastTouchAt: null },
      keepInTouchDueAt: new Date(Date.now() + dueInDays * day).toISOString(),
    });
    vi.spyOn(mailClient, "listKeepInTouch").mockResolvedValue([contact("overdue", -3), contact("today", 0), contact("later", 20)]);
    render(<App />);
    await screen.findByRole("region", { name: "Inbox" });

    const navbar = screen.getByRole("navigation", { name: "Mailboxes" });
    const contactsButton = await within(navbar).findByRole("button", { name: "Contacts (5), 2 Due to Reconnect" });
    expect(contactsButton.querySelector(".nav-button-badge")).toHaveTextContent("2");

    fireEvent.keyDown(window, { key: "k", metaKey: true });
    fireEvent.change(await screen.findByRole("textbox", { name: "Filter Commands" }), { target: { value: "Keep in Touch" } });
    fireEvent.click(await screen.findByRole("button", { name: /Go to Keep in Touch/ }));
    expect(await screen.findByRole("tab", { name: /Keep in Touch/ })).toHaveAttribute("aria-selected", "true");
  });

  it("opens Notes with 4, and on today's note from the palette after another note was open", async () => {
    const note = await mailClient.createNote("Wiring check", "Earlier text");
    localStorage.setItem("threestrands.notes.last", note.id);
    onTestFinished(() => localStorage.removeItem("threestrands.notes.last"));
    render(<App />);
    await screen.findByRole("region", { name: "Inbox" });
    fireEvent.keyDown(window, { key: "4" });
    const notes = await screen.findByRole("region", { name: "Notes" });
    expect(await within(notes).findByRole("textbox", { name: "Title" })).toHaveValue("Wiring check");
    expect(within(screen.getByRole("navigation", { name: "Mailboxes" })).getByRole("button", { name: "Notes (4)" })).toHaveClass("active");

    fireEvent.keyDown(window, { key: "1" });
    await waitFor(() => expect(screen.queryByRole("region", { name: "Notes" })).not.toBeInTheDocument());
    fireEvent.keyDown(window, { key: "k", metaKey: true });
    fireEvent.change(await screen.findByRole("textbox", { name: "Filter Commands" }), { target: { value: "Today's Note" } });
    fireEvent.click(await screen.findByRole("button", { name: /Open Today's Note/ }));
    const reopened = await screen.findByRole("region", { name: "Notes" });
    await waitFor(() => expect(within(reopened).getByRole("button", { name: /^Today/ })).toHaveAttribute("aria-current", "true"));
  });


  it("sends the navbar Calendar button to the week calendar view and the Inbox button back to mail", async () => {
    const { container } = render(<App />);
    await screen.findByRole("region", { name: "Inbox" });
    expect(screen.queryByRole("button", { name: "Today’s Schedule (t)" })).not.toBeInTheDocument();

    const inboxButton = screen.getByRole("button", { name: "Inbox (1)" });
    expect(inboxButton).toHaveClass("active");

    fireEvent.click(screen.getByRole("button", { name: "Calendar (2)" }));
    await screen.findByRole("region", { name: "Calendar week" });
    expect(container.querySelector("main")).toHaveClass("week-open");
    expect(screen.getByRole("button", { name: "Calendar (2)" })).toHaveClass("active");
    expect(screen.queryByRole("region", { name: "Inbox" })).not.toBeInTheDocument();
    expect(inboxButton).not.toHaveClass("active");

    fireEvent.click(inboxButton);
    expect(await screen.findByRole("region", { name: "Inbox" })).toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Calendar week" })).not.toBeInTheDocument();
    expect(inboxButton).toHaveClass("active");
  });

  it("replaces the mail viewport and manages tasks through the focused keyboard commands", async () => {
    const tasks = [
      {
        id: "task-welcome", accountId: "demo@example.com", threadId: "welcome", sourceMessageId: null,
        subjectSnapshot: "Welcome to ThreeStrands", title: "Read the welcome guide", notes: null,
        kind: "action" as const, dueKind: "none" as const, dueValue: null, timeZone: null,
        repeatIntervalDays: null, status: "open" as const, completionSource: null, evidenceText: null,
        waitAfter: null, createdAt: "2026-09-19T10:00:00Z", updatedAt: "2026-09-19T10:00:00Z", completedAt: null,
      },
      {
        id: "task-roadmap", accountId: "demo@example.com", threadId: "roadmap", sourceMessageId: null,
        subjectSnapshot: "Phase 1: read and triage", title: "Review the roadmap", notes: null,
        kind: "action" as const, dueKind: "none" as const, dueValue: null, timeZone: null,
        repeatIntervalDays: null, status: "open" as const, completionSource: null, evidenceText: null,
        waitAfter: null, createdAt: "2026-09-19T11:00:00Z", updatedAt: "2026-09-19T11:00:00Z", completedAt: null,
      },
    ];
    const listTasks = vi.spyOn(mailClient, "listTasks").mockResolvedValue(tasks);
    let taskStore: ThreadTask[] = [...tasks];
    listTasks.mockImplementation(async () => taskStore);
    const setStatus = vi.spyOn(mailClient, "setTaskStatus").mockImplementation(async (id) => {
      const updated = { ...taskStore.find((task) => task.id === id)!, status: "completed" as const, completionSource: "user" as const };
      taskStore = taskStore.map((task) => task.id === id ? updated : task);
      return updated;
    });
    const updateTask = vi.spyOn(mailClient, "updateTask").mockImplementation(async (request) => {
      const updated = { ...taskStore.find((task) => task.id === request.id)!, ...request };
      taskStore = taskStore.map((task) => task.id === request.id ? updated : task);
      return updated;
    });

    try {
      const { container } = render(<App />);
      await findOpenConversation("Welcome to ThreeStrands");

      fireEvent.keyDown(window, { key: "3" });
      const workspace = await screen.findByRole("region", { name: "Tasks" });
      expect(container.querySelector("main")).toHaveClass("tasks-open");
      await waitFor(() => expect(workspace.querySelector("#task-task-welcome")).toHaveAttribute("aria-current", "true"));

      expect(screen.queryByRole("complementary", { name: "Schedule" })).not.toBeInTheDocument();

      fireEvent.keyDown(window, { key: "ArrowDown" });
      await waitFor(() => expect(workspace.querySelector("#task-task-roadmap")).toHaveAttribute("aria-current", "true"));

      fireEvent.keyDown(window, { key: "e" });
      await waitFor(() => expect(setStatus).toHaveBeenCalledWith("task-roadmap", "completed"));

      // The board keeps finished work in its Done column instead of a Completed view.
      fireEvent.click(await within(within(workspace).getByRole("region", { name: "Done" })).findByText("Review the roadmap", { selector: "strong" }));
      await waitFor(() => expect(workspace.querySelector("#task-task-roadmap")).toHaveAttribute("aria-current", "true"));
      // Close the dialog the click opened; Enter reopens it from the keyboard.
      fireEvent.keyDown(window, { key: "Escape" });
      await waitFor(() => expect(screen.queryByRole("dialog", { name: "Task Details" })).not.toBeInTheDocument());
      fireEvent.keyDown(document.body, { key: "Enter" });
      const details = within(await screen.findByRole("complementary", { name: "Task context" }));
      const titleField = details.getByRole("textbox", { name: "Title" });
      // App shortcuts stay out of the dialog's fields: "e" and "v" are text here.
      fireEvent.keyDown(titleField, { key: "e" });
      fireEvent.keyDown(titleField, { key: "v" });
      expect(setStatus).toHaveBeenCalledTimes(1);
      expect(screen.getByRole("button", { name: "Board", hidden: true })).toHaveAttribute("aria-pressed", "true");
      // TaskDetailDialog.test.tsx owns what the form saves; Escape closes it back to the board.
      fireEvent.keyDown(titleField, { key: "Escape" });
      await waitFor(() => expect(screen.queryByRole("dialog", { name: "Task Details" })).not.toBeInTheDocument());
      expect(updateTask).not.toHaveBeenCalled();

      fireEvent.keyDown(document.body, { key: "o" });
      await findOpenConversation("Phase 1: read and triage");
      expect(screen.queryByRole("region", { name: "Tasks" })).not.toBeInTheDocument();
    } finally {
      listTasks.mockRestore();
      setStatus.mockRestore();
      updateTask.mockRestore();
    }
  });

  it("starts a note from Add Note in a task's details, titled and linked to the task, and opens it in Notes", async () => {
    const task = {
      id: "task-note-me", accountId: "demo@example.com", threadId: null, sourceMessageId: null,
      subjectSnapshot: null, title: "Draft the launch plan", notes: null,
      kind: "action" as const, dueKind: "none" as const, dueValue: null, timeZone: null,
      repeatIntervalDays: null, status: "open" as const, completionSource: null, evidenceText: null,
      waitAfter: null, createdAt: "2026-09-19T10:00:00Z", updatedAt: "2026-09-19T10:00:00Z", completedAt: null,
    };
    const listTasks = vi.spyOn(mailClient, "listTasks").mockResolvedValue([task]);
    const createNote = vi.spyOn(mailClient, "createNote");
    try {
      render(<App />);
      await findOpenConversation("Welcome to ThreeStrands");
      fireEvent.keyDown(window, { key: "3" });
      const workspace = await screen.findByRole("region", { name: "Tasks" });
      fireEvent.click(await within(workspace).findByText("Draft the launch plan", { selector: "strong" }));
      fireEvent.click(await screen.findByRole("button", { name: "Add Note" }));
      await waitFor(() => expect(createNote).toHaveBeenCalledWith(
        expect.stringContaining("Draft the launch plan"),
        expect.stringContaining(markdownEntityLink("Draft the launch plan", { version: 1, kind: "task", id: "task-note-me" })),
      ));
      expect(await screen.findByRole("region", { name: "Notes" })).toBeInTheDocument();
    } finally {
      listTasks.mockRestore();
      createNote.mockRestore();
    }
  });
});

describe("trash and batch actions", () => {
  beforeEach(() => resetDemoThreads({ labels: true, stars: true }));

  afterEach(cleanup);

  // One key stands for the batch path; archive, read and star batches have their own tests below.
  it("applies trash to checked conversations rather than the highlighted conversation", async () => {
    const key = "#";
    const kind = "trash";
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    fireEvent.keyDown(document.body, { key: "x" });
    fireEvent.keyDown(document.body, { key: "j" });
    fireEvent.keyDown(document.body, { key: "x" });
    fireEvent.keyDown(document.body, { key: "j" });
    expect(screen.getByText("2 selected")).toBeInTheDocument();
    const mutate = vi.spyOn(mailClient, "mutateThreads");
    try {
      fireEvent.keyDown(document.body, { key });
      await waitFor(() => expect(mutate).toHaveBeenCalledWith(expect.arrayContaining([
        expect.objectContaining({ threadId: "welcome", kind }),
        expect.objectContaining({ threadId: "roadmap", kind }),
      ])));
      expect(mutate.mock.calls.find(([items]) => items.some((item) => item.kind === kind))![0]).toHaveLength(2);
    } finally { mutate.mockRestore(); }
  });

  // batchReadValue and batchStarValue (commandContextRules.test.ts) pick the value; the App
  // only has to route u and s from a checked batch to the mutation.
  it("sends a mixed batch's u and s keys to one consistent read and starred value", async () => {
    localStorage.setItem("threestrands.settings.autoReadDelaySeconds", "60");
    await mailClient.mutateThread({ kind: "read", threadId: "welcome", value: false });
    await mailClient.mutateThread({ kind: "read", threadId: "roadmap", value: true });
    await mailClient.mutateThread({ kind: "star", threadId: "welcome", value: true });
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    fireEvent.keyDown(document.body, { key: "x" });
    fireEvent.keyDown(document.body, { key: "j" });
    fireEvent.keyDown(document.body, { key: "x" });
    const mutate = vi.spyOn(mailClient, "mutateThreads");
    try {
      for (const [key, kind, value] of [["u", "read", true], ["s", "star", true]] as const) {
        mutate.mockClear();
        fireEvent.keyDown(document.body, { key });
        await waitFor(() => expect(mutate).toHaveBeenCalledWith([
          { kind, threadId: "welcome", value }, { kind, threadId: "roadmap", value },
        ]));
        await waitFor(async () => {
          const thread = await mailClient.getThread("roadmap");
          expect(kind === "read" ? !thread.thread.unread : thread.thread.starred).toBe(value);
        });
      }
    } finally { mutate.mockRestore(); localStorage.removeItem("threestrands.settings.autoReadDelaySeconds"); }
  });

  it("labels checked conversations, selects all visible conversations, and clears selection with Escape", async () => {
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    fireEvent.keyDown(document.body, { key: "x" });
    fireEvent.keyDown(document.body, { key: "j" });
    fireEvent.keyDown(document.body, { key: "x" });
    fireEvent.keyDown(document.body, { key: "j" });
    fireEvent.keyDown(document.body, { key: "l" });
    const labels = await screen.findByRole("dialog", { name: "Manage Labels" });
    const mutate = vi.spyOn(mailClient, "mutateThreads");
    try {
      fireEvent.click(within(labels).getByRole("option", { name: "Work" }));
      await waitFor(() => expect(mutate).toHaveBeenCalledWith(expect.arrayContaining([
        expect.objectContaining({ threadId: "welcome", kind: "label", labelId: "work" }),
        expect.objectContaining({ threadId: "roadmap", kind: "label", labelId: "work" }),
      ])));
      fireEvent.keyDown(within(labels).getByRole("button", { name: "Close" }), { key: "Escape" });
      expect(screen.getByText("2 selected")).toBeInTheDocument();
      fireEvent.keyDown(document.body, { key: "a", metaKey: true });
      expect(screen.getByText("3 selected")).toBeInTheDocument();
      fireEvent.keyDown(document.body, { key: "Escape" });
      expect(screen.queryByRole("toolbar", { name: "Batch actions" })).not.toBeInTheDocument();
    } finally { mutate.mockRestore(); }
  });

  it("selects only the conversations visible through the active filters", async () => {
    await mailClient.mutateThread({ kind: "star", threadId: "roadmap", value: true });
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    fireEvent.keyDown(document.body, { key: "S", shiftKey: true });
    fireEvent.keyDown(document.body, { key: "a", ctrlKey: true });
    expect(screen.getByText("1 selected")).toBeInTheDocument();
    expect(screen.getByRole("checkbox", { name: "Select All Conversations" })).toBeChecked();
    expect(screen.getByRole("checkbox", { name: "Select All Conversations" })).not.toBePartiallyChecked();
  });

  it("moves the open conversation to trash and can undo it", async () => {
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");

    await act(async () => {
      screen.getByRole("button", { name: "Trash (#)" }).click();
    });
    expect(await screen.findByRole("status")).toHaveTextContent("Conversation moved to trash");
    expect(screen.queryByRole("heading", { name: "Welcome to ThreeStrands" })).not.toBeInTheDocument();

    await act(async () => {
      screen.getByRole("button", { name: "Undo" }).click();
    });
    expect(await findOpenConversation("Welcome to ThreeStrands")).toBeInTheDocument();
  });

  it("marks the open conversation as spam with ! and can undo it", async () => {
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");

    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", {
        key: "!",
        code: "Digit1",
        shiftKey: true,
      }));
    });
    expect(await screen.findByRole("status")).toHaveTextContent("Conversation marked as spam");
    expect(screen.queryByRole("heading", { name: "Welcome to ThreeStrands" })).not.toBeInTheDocument();

    await act(async () => {
      screen.getByRole("button", { name: "Undo" }).click();
    });
    expect(await findOpenConversation("Welcome to ThreeStrands")).toBeInTheDocument();
  });

  it("offers Not Spam in place of Mark Spam for a conversation in Spam, runs it with !, and Undo restores it", async () => {
    const listThreadsPage = mailClient.listThreadsPage.bind(mailClient);
    vi.spyOn(mailClient, "listThreadsPage").mockImplementation(async (...args) => {
      const page = await listThreadsPage(...args);
      return { ...page, threads: page.threads.map((thread) => ({ ...thread, labels: [...thread.labels.filter((label) => label !== "INBOX"), "SPAM"] })) };
    });
    const mutateThreads = vi.spyOn(mailClient, "mutateThreads");
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    expect(screen.queryByRole("button", { name: "Mark Spam (!)" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Not Spam (!)" })).toBeInTheDocument();

    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "!", code: "Digit1", shiftKey: true }));
    });
    await waitFor(() => expect(mutateThreads).toHaveBeenCalledWith([expect.objectContaining({ kind: "spam", value: false })]));
    expect(await screen.findByRole("status")).toHaveTextContent("Moved to Inbox");

    await act(async () => {
      screen.getByRole("button", { name: "Undo" }).click();
    });
    await waitFor(() => expect(mutateThreads).toHaveBeenLastCalledWith([expect.objectContaining({ kind: "spam", value: true })], { restoreBlocks: [] }));
  });

  it("archives every conversation checked for batch actions", async () => {
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");

    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "x" }));
    });
    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "j" }));
    });
    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "x" }));
    });
    expect(await screen.findByText("2 selected")).toBeInTheDocument();

    await act(async () => {
      screen.getByRole("button", { name: "Archive" }).click();
    });

    expect(await screen.findByRole("status")).toHaveTextContent("Archived 2 conversations");
    expect(screen.queryByText("2 selected")).not.toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Welcome to ThreeStrands" })).not.toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Phase 1: read and triage" })).not.toBeInTheDocument();
    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "E", shiftKey: true }));
    });
    expect(await screen.findByRole("option", { name: /Welcome to ThreeStrands/ })).toBeInTheDocument();
    expect(await screen.findByRole("option", { name: /Phase 1: read and triage/ })).toBeInTheDocument();
  });

  it("flips the batch star action once every checked conversation is starred", async () => {
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");

    await act(async () => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "x" }));
    });

    const toolbar = screen.getByRole("toolbar", { name: "Batch actions" });
    expect(within(toolbar).getByText("1 selected")).toBeInTheDocument();
    await act(async () => {
      within(toolbar).getByRole("button", { name: "Star" }).click();
    });
    const starredToolbar = screen.getByRole("toolbar", { name: "Batch actions" });
    expect(within(starredToolbar).getByText("1 selected")).toBeInTheDocument();
    expect(within(starredToolbar).getByRole("button", { name: "Unstar" })).toBeInTheDocument();
  });
});

describe("contextual undo shortcuts", () => {
  useConversationFixture();

  it("undoes a newer mail action before an older pending send, then cancels that send", async () => {
    const draft: Draft = { id: "undo-draft", revision: 1, account: "you@example.com", mode: "new", sourceId: null, threadId: null, replyId: null, references: [], to: "jane@example.com", cc: "", bcc: "", subject: "Queued message", body: "Hello", attachments: [], updatedAt: Date.now() };
    let pending: OutboxItem[] = [{ id: "undo-send", draft, state: "undo_pending", deadline: Date.now() + 60000, error: null }];
    vi.spyOn(mailClient, "listOutbox").mockImplementation(async () => pending);
    const cancel = vi.spyOn(mailClient, "cancelSend").mockImplementation(async () => { pending = []; return draft; });
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    await screen.findByRole("button", { name: "Undo Send" });
    await archiveSelected();
    fireEvent.keyDown(document.body, { key: "z" });
    await screen.findByRole("option", { name: /Welcome to ThreeStrands/ });
    expect(cancel).not.toHaveBeenCalled();
    fireEvent.keyDown(document.body, { key: "z", ctrlKey: true });
    const composer = await screen.findByRole("dialog", { name: "New Message" });
    expect(cancel).toHaveBeenCalledExactlyOnceWith("undo-send");
    const subject = within(composer).getByRole("textbox", { name: "Subject" });
    expect(subject).toHaveValue("Queued message");
    fireEvent.keyDown(subject, { key: "z", metaKey: true });
    expect(cancel).toHaveBeenCalledTimes(1);
  });

  it.each(["keyboard", "toast"])("undoes task completion through %s and consumes the shared undo once", async (method) => {
    localStorage.setItem("threestrands.tasks.view", "All");
    localStorage.setItem("threestrands.tasks.layout", "board");
    const task = threadTask({ id: "undo-task", accountId: "you@example.com", title: "Undo task", status: "in_progress", createdAt: "2026-09-01T00:00:00Z", updatedAt: "2026-09-01T00:00:00Z" });
    vi.spyOn(mailClient, "listTasks").mockResolvedValue([task]);
    const status = vi.spyOn(mailClient, "setTaskStatus").mockImplementation(async (_id, state) => ({ ...task, status: state }));
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    fireEvent.keyDown(document.body, { key: "3" });
    await screen.findByText("Undo task", { selector: "strong" });
    fireEvent.click(screen.getByRole("button", { name: "Change status of Undo task" }));
    fireEvent.click(screen.getByRole("menuitemradio", { name: "Done" }));
    const undo = await screen.findByRole("button", { name: "Undo" });
    if (method === "toast") fireEvent.click(undo);
    else fireEvent.keyDown(document.body, { key: "z" });
    await waitFor(() => expect(status).toHaveBeenLastCalledWith(task.id, "in_progress"));
    expect(status).toHaveBeenCalledTimes(2);
    expect(screen.queryByRole("button", { name: "Undo" })).not.toBeInTheDocument();
    fireEvent.keyDown(document.body, { key: "z" });
    expect(status).toHaveBeenCalledTimes(2);
  });
});

describe("Escape dismissal", () => {
  beforeEach(() => resetDemoThreads());

  afterEach(cleanup);

  it("leaves a task search intact on Escape and restores workspace shortcuts", async () => {
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    const tasks = screen.getByRole("button", { name: "Tasks (3)" });
    fireEvent.click(tasks);
    const search = await screen.findByRole("searchbox", { name: "Search tasks" });
    fireEvent.change(search, { target: { value: "Unfinished" } });
    search.focus();
    fireEvent.keyDown(search, { key: "1" });
    expect(tasks).toHaveClass("active");
    fireEvent.keyDown(search, { key: "Escape" });
    expect(search).not.toHaveFocus();
    expect(search).toHaveValue("Unfinished");
    expect(tasks).toHaveClass("active");
    fireEvent.keyDown(document.activeElement!, { key: "1" });
    await waitFor(() => expect(screen.getByRole("button", { name: "Inbox (1)" })).toHaveClass("active"));
  });

  // The sidebar buttons share one navigation handler; a mail view, a calendar view and a task view cover its paths.
  it.each(["Inbox (1)", "Calendar (2)", "Tasks (3)"])("saves a new message before sidebar navigation to %s", async (destination) => {
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    const compose = screen.getByRole("button", { name: "New Message (c)" });
    const inbox = screen.getByRole("button", { name: "Inbox (1)" });
    fireEvent.click(compose);
    const subject = await screen.findByRole("textbox", { name: "Subject" });
    expect(compose).toHaveClass("active");
    expect(inbox).not.toHaveClass("active");
    fireEvent.change(subject, { target: { value: "Keep this draft" } });

    const target = screen.getByRole("button", { name: destination });
    fireEvent.click(target);
    await waitFor(() => expect(target).toHaveClass("active"));
    expect(compose).not.toHaveClass("active");
    expect(screen.queryByRole("textbox", { name: "Subject" })).not.toBeInTheDocument();
    expect(await mailClient.listDrafts()).toEqual(expect.arrayContaining([expect.objectContaining({ subject: "Keep this draft" })]));

    fireEvent.click(inbox);
    await waitFor(() => expect(inbox).toHaveClass("active"));
    fireEvent.click(screen.getByRole("button", { name: "Notes (4)" }));
    await waitFor(() => expect(screen.getByRole("button", { name: "Notes (4)" })).toHaveClass("active"));
  });

  it("keeps the draft open when saving before sidebar navigation fails", async () => {
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    fireEvent.click(screen.getByRole("button", { name: "New Message (c)" }));
    const subject = await screen.findByRole("textbox", { name: "Subject" });
    fireEvent.change(subject, { target: { value: "Unsaved draft" } });
    const save = vi.spyOn(mailClient, "saveDraft").mockRejectedValue(new Error("Draft save unavailable"));
    try {
      const notes = screen.getByRole("button", { name: "Notes (4)" });
      fireEvent.click(notes);
      await screen.findAllByText(/Draft save unavailable/);
      expect(notes).not.toHaveClass("active");
      expect(screen.getByRole("button", { name: "New Message (c)" })).toHaveClass("active");
      expect(subject).toHaveValue("Unsaved draft");
    } finally {
      save.mockRestore();
    }
    fireEvent.click(screen.getByRole("button", { name: "Inbox (1)" }));
    await waitFor(() => expect(screen.getByRole("button", { name: "Inbox (1)" })).toHaveClass("active"));
    expect(await mailClient.listDrafts()).toEqual(expect.arrayContaining([expect.objectContaining({ subject: "Unsaved draft" })]));
  });

  it("closes the composer when focus is in a field", async () => {
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    fireEvent.click(screen.getByRole("button", { name: "New Message (c)" }));

    const recipient = await screen.findByRole("textbox", { name: "To" });
    recipient.focus();
    fireEvent.keyDown(recipient, { key: "Escape" });

    await waitFor(() =>
      expect(screen.queryByRole("dialog", { name: "New Message" })).not.toBeInTheDocument(),
    );
    expect(screen.getByRole("region", { name: "Conversation" })).toBeInTheDocument();
  });

  it("closes only the topmost popup when overlays are stacked", async () => {
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    fireEvent.click(screen.getByRole("button", { name: "New Message (c)" }));
    const composer = await screen.findByRole("dialog", { name: "New Message" });
    fireEvent.click(screen.getByRole("button", { name: "Command Palette (Ctrl+K)" }));

    const filter = await screen.findByRole("textbox", { name: "Filter Commands" });
    fireEvent.keyDown(filter, { key: "Escape" });

    await waitFor(() =>
      expect(screen.queryByRole("dialog", { name: "Command Palette" })).not.toBeInTheDocument(),
    );
    expect(composer).toBeInTheDocument();
  });
});

describe("Drafts folder", () => {
  beforeEach(() => resetDemoThreads());

  afterEach(cleanup);

  it("discards drafts with # from the Drafts list and from the open draft", async () => {
    await mailClient.createDraft("new");
    await mailClient.createDraft("new");
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    selectFolder("Drafts");
    expect(await screen.findByRole("heading", { name: "2 drafts" })).toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Welcome to ThreeStrands" })).not.toBeInTheDocument();

    const [first] = screen.getAllByRole("option", { name: /\(no subject\)/ });
    first.focus();
    fireEvent.keyDown(first, { key: "#", code: "Digit3", shiftKey: true });
    expect(await screen.findByRole("heading", { name: "1 draft" })).toBeInTheDocument();

    fireEvent.click(screen.getByRole("option", { name: /\(no subject\)/ }));
    const discard = await screen.findByRole("button", { name: "Discard Draft" });
    discard.focus();
    fireEvent.keyDown(discard, { key: "#", code: "Digit3", shiftKey: true });
    await waitFor(() => expect(screen.queryByRole("button", { name: "Discard Draft" })).not.toBeInTheDocument());
    expect(await screen.findByRole("heading", { name: "0 drafts" })).toBeInTheDocument();

    selectFolder("Inbox");
    expect(await findOpenConversation("Welcome to ThreeStrands")).toBeInTheDocument();
  });

  it("lists drafts like conversations and discards several at once with Undo", async () => {
    for (const subject of ["First", "Second", "Third"]) {
      const draft = await mailClient.createDraft("new");
      await mailClient.saveDraft({ ...draft, subject, to: "Jane <jane@example.com>", body: `${subject} body` });
    }
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    selectFolder("Drafts");
    expect(await screen.findByRole("heading", { name: "3 drafts" })).toBeInTheDocument();
    const list = screen.getByRole("listbox", { name: /Drafts/ });
    const rows = within(list).getAllByRole("option");
    expect(rows).toHaveLength(3);
    for (const row of rows) expect(row).toHaveClass("thread-row");
    expect(rows[0]).toHaveTextContent("To Jane");

    fireEvent.click(rows[0], { metaKey: true });
    fireEvent.click(rows[2], { shiftKey: true });
    const toolbar = screen.getByRole("toolbar", { name: "Batch actions" });
    expect(toolbar).toHaveTextContent("3 selected");
    expect(screen.queryByRole("textbox", { name: "Subject" })).not.toBeInTheDocument();

    // Discards at once, like the inbox's Trash, and offers Undo instead of asking first.
    fireEvent.click(within(toolbar).getByRole("button", { name: "Discard" }));
    expect(await screen.findByRole("heading", { name: "0 drafts" })).toBeInTheDocument();
    expect(screen.getByText("3 drafts discarded")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    expect(await screen.findByRole("heading", { name: "3 drafts" })).toBeInTheDocument();
    expect(within(screen.getByRole("listbox", { name: /Drafts/ })).getAllByRole("option").map((row) => row.textContent)).toEqual(
      expect.arrayContaining([expect.stringContaining("First"), expect.stringContaining("Second"), expect.stringContaining("Third")]),
    );

    for (const row of within(screen.getByRole("listbox", { name: /Drafts/ })).getAllByRole("option")) fireEvent.click(row, { metaKey: true });
    fireEvent.click(within(screen.getByRole("toolbar", { name: "Batch actions" })).getByRole("button", { name: "Discard" }));
    expect(await screen.findByRole("heading", { name: "0 drafts" })).toBeInTheDocument();
    expect(screen.queryByRole("toolbar", { name: "Batch actions" })).not.toBeInTheDocument();
    selectFolder("Inbox");
    expect(await findOpenConversation("Welcome to ThreeStrands")).toBeInTheDocument();
  });

  it("selects every draft with the checkbox and clears the selection with Escape", async () => {
    await mailClient.createDraft("new");
    await mailClient.createDraft("new");
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    selectFolder("Drafts");
    expect(await screen.findByRole("heading", { name: "2 drafts" })).toBeInTheDocument();
    fireEvent.click(screen.getAllByRole("option")[0], { metaKey: true });
    const selectAll = screen.getByRole("checkbox", { name: "Select All Drafts" });
    expect(selectAll).toBePartiallyChecked();
    fireEvent.click(selectAll);
    expect(screen.getByRole("toolbar", { name: "Batch actions" })).toHaveTextContent("2 selected");
    fireEvent.keyDown(window, { key: "Escape" });
    await waitFor(() => expect(screen.queryByRole("toolbar", { name: "Batch actions" })).not.toBeInTheDocument());
    for (const draft of await mailClient.listDrafts()) await mailClient.discardDraft(draft.id);
    selectFolder("Inbox");
    expect(await findOpenConversation("Welcome to ThreeStrands")).toBeInTheDocument();
  });

  it("selects several Outbox messages and returns or discards the ones each action fits", async () => {
    const base = await mailClient.createDraft("new");
    const draft = { ...base, to: "Jane <jane@example.com>", subject: "Quarterly notes" };
    const report = { operationId: "scheduled", ownerInstallationId: "self", ownerSyncDeviceId: null, ownerNameAtCreation: "Desktop", account: draft.account, subject: "Later", scheduledAt: Date.now() + 3_600_000, timeZone: "UTC", state: "scheduled" as const, blockedReason: null, reportRevision: 1, statusChangedAt: 1 };
    const items = [
      { id: "failed", draft: { ...draft, subject: "Bounced" }, state: "failed" as const, deadline: 0, error: "Rejected" },
      { id: "scheduled", draft: { ...draft, subject: "Later" }, state: "scheduled" as const, deadline: Date.now() + 3_600_000, error: null, schedule: { report, canManage: true, visibility: "local" } },
    ];
    vi.spyOn(mailClient, "listOutbox").mockResolvedValue(items);
    const cancel = vi.spyOn(mailClient, "cancelSend").mockResolvedValue(draft);
    const recover = vi.spyOn(mailClient, "recoverSend").mockResolvedValue(draft);
    const discard = vi.spyOn(mailClient, "discardDraft").mockResolvedValue();
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    selectFolder("Outbox");
    const bounced = await screen.findByRole("option", { name: /Bounced/ });
    fireEvent.click(bounced, { metaKey: true });
    fireEvent.click(screen.getByRole("option", { name: /Later/ }), { shiftKey: true });
    const toolbar = screen.getByRole("toolbar", { name: "Batch actions" });
    expect(toolbar).toHaveTextContent("2 selected");

    const restore = vi.spyOn(mailClient, "restoreDraft").mockResolvedValue(draft);
    fireEvent.click(within(toolbar).getByRole("button", { name: "Discard 1 Failed Messages" }));
    await waitFor(() => expect(discard).toHaveBeenCalledWith(draft.id));
    expect(recover).toHaveBeenCalledWith("failed");
    expect(cancel).not.toHaveBeenCalled();
    expect(await screen.findByText("Failed message discarded")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    await waitFor(() => expect(restore).toHaveBeenCalledWith(draft.id));
    restore.mockRestore();

    fireEvent.click(screen.getByRole("option", { name: /Later/ }), { metaKey: true });
    cancel.mockRejectedValueOnce(new Error("Delivery has already started"));
    fireEvent.click(within(screen.getByRole("toolbar", { name: "Batch actions" })).getByRole("button", { name: "Return 1 to Drafts" }));
    expect(await screen.findByText(/1 message couldn't be returned to Drafts: Error: Delivery has already started/)).toBeInTheDocument();
    expect(cancel).toHaveBeenCalledWith("scheduled");
    expect(screen.queryByRole("textbox", { name: "Subject" })).not.toBeInTheDocument();

    vi.mocked(mailClient.listOutbox).mockRestore();
    discard.mockRestore();
    await mailClient.discardDraft(base.id);
    selectFolder("Inbox");
    expect(await findOpenConversation("Welcome to ThreeStrands")).toBeInTheDocument();
  });

  it("brings back a draft discarded with # when z is pressed", async () => {
    const draft = await mailClient.createDraft("new");
    await mailClient.saveDraft({ ...draft, subject: "Keep me after all" });
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    selectFolder("Drafts");
    const row = await screen.findByRole("option", { name: /Keep me after all/ });
    row.focus();
    fireEvent.keyDown(row, { key: "#", code: "Digit3", shiftKey: true });
    expect(await screen.findByRole("heading", { name: "0 drafts" })).toBeInTheDocument();
    expect(screen.getByText("Draft discarded")).toBeInTheDocument();
    fireEvent.keyDown(document.body, { key: "z" });
    expect(await screen.findByRole("option", { name: /Keep me after all/ })).toBeInTheDocument();
    for (const listed of await mailClient.listDrafts()) await mailClient.discardDraft(listed.id);
    selectFolder("Inbox");
    expect(await findOpenConversation("Welcome to ThreeStrands")).toBeInTheDocument();
  });

  it("releases a newly queued standalone body until its Outbox row is opened", async () => {
    const draft = await mailClient.createDraft("new");
    await mailClient.saveDraft({ ...draft, subject: "Body loaded on demand", to: "jane@example.com", body: "Keep the full message on disk" });
    const get = vi.spyOn(mailClient, "getOutboxItem");
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    selectFolder("Drafts");
    fireEvent.click(await screen.findByRole("option", { name: /Body loaded on demand/ }));
    const composer = await screen.findByRole("dialog", { name: "New Message" });
    fireEvent.click(within(composer).getByRole("button", { name: "Send" }));
    await screen.findByRole("button", { name: "Undo Send" });
    expect(get).not.toHaveBeenCalled();
    selectFolder("Outbox");
    await waitFor(() => expect(get).toHaveBeenCalledTimes(1));
    const [queued] = await mailClient.listOutbox();
    expect(get).toHaveBeenCalledWith(queued.id);
    selectFolder("Inbox");
    await findOpenConversation("Welcome to ThreeStrands");
    selectFolder("Outbox");
    await waitFor(() => expect(get).toHaveBeenCalledTimes(2));
    selectFolder("Inbox");
    await findOpenConversation("Welcome to ThreeStrands");
    get.mockRestore();
  });

  it("switches folders from the menu while a draft is open and keeps unsaved edits", async () => {
    await mailClient.createDraft("new");
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    selectFolder("Drafts");
    fireEvent.click(await screen.findByRole("option", { name: /\(no subject\)/ }));
    const subject = await screen.findByRole("textbox", { name: "Subject" });
    fireEvent.click(subject);
    fireEvent.change(subject, { target: { value: "Unsaved plans" } });

    selectFolder("Outbox");
    expect(await screen.findByRole("heading", { name: /outgoing$/ })).toBeInTheDocument();
    expect(screen.queryByRole("textbox", { name: "Subject" })).not.toBeInTheDocument();

    selectFolder("Drafts");
    expect(await screen.findByRole("option", { name: /Unsaved plans/ })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("option", { name: /Unsaved plans/ }));
    await screen.findByRole("textbox", { name: "Subject" });

    selectFolder("Inbox");
    expect(await findOpenConversation("Welcome to ThreeStrands")).toBeInTheDocument();
    await waitFor(() => expect(screen.queryByRole("textbox", { name: "Subject" })).not.toBeInTheDocument());
  });

  it("opens a conversation clicked in the list while a new message is open and keeps the draft", async () => {
    const roadmap = await mailClient.getThread("roadmap");
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    fireEvent.click(screen.getByRole("button", { name: "New Message (c)" }));
    const subject = await screen.findByRole("textbox", { name: "Subject" });
    fireEvent.click(subject);
    fireEvent.change(subject, { target: { value: "Half-written note" } });

    const inbox = screen.getByRole("listbox", { name: /Inbox/ });
    fireEvent.click(within(inbox).getByRole("option", { name: new RegExp(roadmap.thread.subject) }));

    expect(await findOpenConversation(roadmap.thread.subject)).toBeInTheDocument();
    await waitFor(() => expect(screen.queryByRole("textbox", { name: "Subject" })).not.toBeInTheDocument());
    selectFolder("Drafts");
    expect(await screen.findByRole("option", { name: /Half-written note/ })).toBeInTheDocument();
    for (const draft of await mailClient.listDrafts()) await mailClient.discardDraft(draft.id);
    selectFolder("Inbox");
    expect(await screen.findByRole("listbox", { name: /Inbox/ })).toBeInTheDocument();
  });
});

describe("search debounce", () => {
  useConversationFixture();

  afterEach(() => {
    localStorage.removeItem("threestrands.demoCorrespondence");
  });

  it("stays debounced once the outbox holds delivered history", async () => {
    const sentDraft = {
      id: "sent-draft", revision: 1, account: "demo@example.com", mode: "new", sourceId: null, threadId: null,
      replyId: null, references: [], to: "a@example.com", cc: "", bcc: "", subject: "Sent", body: "Hi",
      followUpTaskId: null, attachments: [], updatedAt: 0,
    };
    localStorage.setItem("threestrands.demoCorrespondence", JSON.stringify({
      drafts: [],
      outbox: [{ id: "sent-1", draft: sentDraft, state: "sent", deadline: 0, error: null }],
    }));
    const searchThreads = vi.spyOn(mailClient, "searchThreads");
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    await advance(50);

    fireEvent.keyDown(window, { key: "/" });
    const search = await screen.findByRole("textbox", { name: "Search Mail" });
    searchThreads.mockClear();
    await act(async () => {
      fireEvent.change(search, { target: { value: "r" } });
      fireEvent.change(search, { target: { value: "ro" } });
      fireEvent.change(search, { target: { value: "roa" } });
    });
    expect(searchThreads).not.toHaveBeenCalled();

    await advance(200);
    await waitFor(() => expect(searchThreads).toHaveBeenCalledTimes(1));
    expect(searchThreads).toHaveBeenCalledWith(expect.objectContaining({ query: "roa" }), undefined);
  });

  it("moves through matching conversations with Up and Down without leaving Search Mail", async () => {
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");

    fireEvent.keyDown(window, { key: "/" });
    const search = await screen.findByRole("textbox", { name: "Search Mail" });
    expect(search).toHaveFocus();

    fireEvent.change(search, { target: { value: "local" } });
    await advance(SEARCH_DEBOUNCE_MS);
    const list = within(screen.getByRole("listbox"));
    const first = await list.findByRole("option", { name: /Phase 1: read and triage/ });
    const second = await list.findByRole("option", { name: /Your inbox stays local/ });
    await waitFor(() => expect(first).toHaveAttribute("aria-selected", "true"));
    expect(screen.getByRole("heading", { name: "Phase 1: read and triage" })).toBeInTheDocument();

    fireEvent.keyDown(search, { key: "ArrowDown" });
    await waitFor(() => expect(second).toHaveAttribute("aria-selected", "true"));
    expect(await screen.findByRole("heading", { name: "Your inbox stays local" })).toBeInTheDocument();
    expect(search).toHaveFocus();

    fireEvent.keyDown(search, { key: "ArrowUp" });
    await waitFor(() => expect(first).toHaveAttribute("aria-selected", "true"));
    expect(await findOpenConversation("Phase 1: read and triage")).toBeInTheDocument();
    expect(search).toHaveFocus();
  });
});

describe("account selection persistence", () => {
  beforeEach(() => resetDemoThreads());

  afterEach(() => {
    cleanup();
    localStorage.removeItem("threestrands.settings.selectedAccountId");
    vi.restoreAllMocks();
  });

  it("restores both a selected account and All accounts after a restart", async () => {
    await withWorkAccount({ color: "#34A853" });

    const firstRun = render(<App />);
    const workAccount = await screen.findByRole("radio", { name: "Work" });
    fireEvent.click(workAccount);
    expect(localStorage.getItem("threestrands.settings.selectedAccountId")).toBe("work@example.com");
    expect(firstRun.container.querySelector(".mailbox-heading-context")).toHaveTextContent("Work");
    // Each workspace loads on first use, so wait for its header.
    fireEvent.click(screen.getByRole("button", { name: "Tasks (3)" }));
    await waitFor(() => expect(firstRun.container.querySelector(".tasks-sidebar-header")).toHaveTextContent("Work"));
    fireEvent.click(screen.getByRole("button", { name: "Contacts (5)" }));
    await waitFor(() => expect(firstRun.container.querySelector(".contacts-header")).toHaveTextContent("Work"));
    firstRun.unmount();

    const secondRun = render(<App />);
    await waitFor(() => expect(screen.getByRole("radio", { name: "Work" })).toHaveAttribute("aria-checked", "true"));
    // The restart reopens the workspace that was open, Contacts.
    await waitFor(() => expect(secondRun.container.querySelector(".contacts-header")).toHaveTextContent("Work"));
    fireEvent.click(screen.getByRole("button", { name: "Inbox (1)" }));
    fireEvent.click(screen.getByRole("radio", { name: /All accounts/i }));
    expect(localStorage.getItem("threestrands.settings.selectedAccountId")).toBe("all");
    expect(secondRun.container.querySelector(".mailbox-heading-context")).toHaveTextContent("All accounts");
    secondRun.unmount();

    render(<App />);
    await waitFor(() => expect(screen.getByRole("radio", { name: /All accounts/i })).toHaveAttribute("aria-checked", "true"));
  });

  it("creates a task for the chosen account from the combined task view", async () => {
    await withWorkAccount();
    const createTask = vi.spyOn(mailClient, "createTask").mockResolvedValue({
      id: "chosen-account-task", accountId: "work@example.com", threadId: null, sourceMessageId: null,
      subjectSnapshot: null, title: "Review plan", notes: null, kind: "action", dueKind: "none",
      dueValue: null, timeZone: null, repeatIntervalDays: null, status: "open", completionSource: null,
      evidenceText: null, waitAfter: null, createdAt: "2026-09-19T10:00:00Z", updatedAt: "2026-09-19T10:00:00Z", completedAt: null,
    } satisfies ThreadTask);
    localStorage.setItem("threestrands.settings.selectedAccountId", "all");
    render(<App />);
    expect(await screen.findByRole("region", { name: "Inbox" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Tasks (3)" }));
    const workspace = screen.getByRole("region", { name: "Tasks" });
    expect(workspace.querySelector(".tasks-sidebar-header")).toHaveTextContent("All accounts");
    fireEvent.click(within(workspace).getByRole("button", { name: "Add Task…" }));
    const form = screen.getByRole("dialog", { name: "Add Task" });
    // TaskEditorDialog.test.tsx owns the picker's rules; this checks the App passes its accounts and the choice on.
    fireEvent.change(within(form).getByRole("textbox", { name: "Task Title" }), { target: { value: "Review plan" } });
    fireEvent.change(within(form).getByRole("combobox", { name: "Account" }), { target: { value: "work@example.com" } });
    fireEvent.click(within(form).getByRole("button", { name: "Add Task" }));
    await waitFor(() => expect(createTask).toHaveBeenCalledWith({ accountId: "work@example.com", threadId: null, subjectSnapshot: null, title: "Review plan", kind: "action" }));
  });

  it("shows the account scope chip in the conversation reader header when multiple accounts exist", async () => {
    const [primary] = await withWorkAccount({ color: "#34A853" });
    localStorage.setItem("threestrands.settings.selectedAccountId", "all");
    const { container } = render(<App />);
    await waitFor(() => {
      const chip = container.querySelector<HTMLElement>(".reader-header .account-scope-chip");
      expect(chip).toHaveTextContent(primary!.email);
      expect(chip?.style.getPropertyValue("--scope-color")).toBe(primary!.color);
      expect(chip).not.toHaveClass("pulse");
    });
  });

  it("renders a gradient-only backdrop strip across all Mail columns when Header Backdrop is set to All Workspaces and places split tabs below the header", async () => {
    localStorage.setItem("threestrands.today.backdrop", "all");
    vi.spyOn(mailClient, "listSplitInboxes").mockResolvedValue([{
      id: "work-split", name: "Work", matchKind: "label", matchValue: "work", sortOrder: 0,
      createdAt: "2026-03-01T00:00:00Z", accountId: "demo@example.com",
    }]);
    vi.spyOn(mailClient, "listCalendarAccounts").mockResolvedValue([
      { email: "calendar@example.com", connectedAt: "2026-10-01T00:00:00Z", status: "connected" },
    ]);
    vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [], errors: [] });
    const { container } = render(<App />);
    await waitFor(() => {
      for (const selector of [".thread-header", ".reader-header", ".context-ai-row"]) {
        const backdrop = container.querySelector(`${selector} > .today-backdrop`);
        expect(backdrop, selector).toHaveClass("today-backdrop-gradient");
        expect(backdrop?.querySelector("svg"), selector).toBeNull();
      }
      const subjectHeading = container.querySelector(".reader-header h2");
      expect(subjectHeading).toHaveAttribute("title", subjectHeading?.textContent ?? "");
    });

    // Split tabs sit outside .thread-header so the left sky band stays aligned with the reader.
    const tabs = container.querySelector(".mailbox-tabs");
    expect(tabs).not.toBeNull();
    expect(container.querySelector(".thread-header .mailbox-tabs")).toBeNull();
    fireEvent.click(within(tabs as HTMLElement).getByRole("tab", { name: "Work" }));
    await waitFor(() => expect(within(tabs as HTMLElement).getByRole("tab", { name: "Work" })).toHaveAttribute("aria-selected", "true"));

    // Schedule sidebar keeps the Mail gradient backdrop when toggled open.
    fireEvent.keyDown(window, { key: "t" });
    await waitFor(() => {
      const scheduleBackdrop = container.querySelector(".calendar-sidebar-header > .today-backdrop");
      expect(scheduleBackdrop).toHaveClass("today-backdrop-gradient");
      expect(scheduleBackdrop?.querySelector("svg")).toBeNull();
    });

    // Collapsed right-panel strip keeps the sky band across the 36px column.
    fireEvent.keyDown(window, { key: "\\" });
    await waitFor(() => {
      const stripBackdrop = container.querySelector(".side-panel-strip-header > .today-backdrop");
      expect(stripBackdrop).toHaveClass("today-backdrop-gradient");
      expect(stripBackdrop?.querySelector("svg")).toBeNull();
    });
  });

});

describe("returning from a jump", () => {
  useConversationFixture();
  afterEach(clearScheduleCache);

  async function openTodayWithCalendar() {
    localStorage.removeItem("threestrands.today.view");
    clearScheduleCache();
    vi.setSystemTime(new Date(2026, 9, 26, 9));
    vi.spyOn(mailClient, "listCalendarAccounts").mockResolvedValue([
      { email: "calendar@example.com", connectedAt: "2026-10-01T00:00:00Z", status: "connected" },
    ]);
    vi.spyOn(mailClient, "listCalendarOptions").mockResolvedValue({
      calendars: [
        { id: "primary", accountId: "calendar@example.com", name: "Work", primary: true, selected: true, writable: true },
      ],
      failures: [],
    });
    vi.spyOn(mailClient, "listScheduleEvents").mockResolvedValue({ events: [
      { id: "review", calendarId: "primary", accountId: "calendar@example.com", title: "Project review", allDay: false,
        start: new Date(2026, 9, 26, 10).toISOString(), end: new Date(2026, 9, 26, 11).toISOString() },
      { id: "planning", calendarId: "primary", accountId: "calendar@example.com", title: "Planning", allDay: false,
        start: new Date(2026, 9, 27, 10).toISOString(), end: new Date(2026, 9, 27, 11).toISOString() },
    ], errors: [] });
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    fireEvent.keyDown(window, { key: "0" });
    const today = await screen.findByRole("region", { name: "Today" });
    await within(today).findAllByRole("button", { name: /^Project review/ });
    return today;
  }

  it.each(["Day view", "Today's agenda"])("returns to Today with Escape after opening %s", async (entry) => {
    const today = await openTodayWithCalendar();
    const title = "Project review";
    const where = within(today).getByRole(entry === "Day view" ? "group" : "region", { name: entry });
    fireEvent.click(within(where).getByRole("button", { name: /^Project review/ }));
    expect(await screen.findByRole("region", { name: `${title} details` })).toBeInTheDocument();
    expect(screen.getByRole("region", { name: "Calendar week" })).toBeInTheDocument();

    fireEvent.keyDown(document.activeElement!, { key: "Escape" });
    expect(await screen.findByRole("region", { name: "Today" })).toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Calendar week" })).not.toBeInTheDocument();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(screen.getByRole("region", { name: "Today" })).toBeInTheDocument();
  });

  it("keeps the day picked in Today when another workspace is opened and Today is reopened", async () => {
    await openTodayWithCalendar();
    fireEvent.keyDown(window, { key: "=" });
    expect(await within(await screen.findByRole("group", { name: "Day Planning" })).findByRole("button", { name: "Switch to Daily Note" })).toBeInTheDocument();
    expect(screen.getByText("Tuesday, October 27, 2026")).toBeInTheDocument();
    fireEvent.keyDown(window, { key: "1" });
    expect(screen.getByRole("region", { name: "Inbox" })).toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Today" })).not.toBeInTheDocument();
    fireEvent.keyDown(window, { key: "0" });
    await screen.findByRole("region", { name: "Today" });
    expect(await within(await screen.findByRole("group", { name: "Day Planning" })).findByRole("button", { name: "Switch to Daily Note" })).toBeInTheDocument();
    expect(screen.getByText("Tuesday, October 27, 2026")).toBeInTheDocument();
    expect(screen.queryByRole("region", { name: /^Done/ })).not.toBeInTheDocument();
    fireEvent.keyDown(window, { key: "-" });
    expect(screen.getByText("Monday, October 26, 2026")).toHaveClass("sr-only");
    fireEvent.keyDown(window, { key: "=" });
    expect(screen.getByText("Tuesday, October 27, 2026")).not.toHaveClass("sr-only");
    fireEvent.click(screen.getByRole("button", { name: "Today" }));
    expect(await within(await screen.findByRole("group", { name: "Day Planning" })).findByRole("button", { name: "Switch to Daily Note" })).toBeInTheDocument();
    fireEvent.keyDown(window, { key: "1" });
    fireEvent.keyDown(window, { key: "0" });
    expect(await within(await screen.findByRole("group", { name: "Day Planning" })).findByRole("button", { name: "Switch to Daily Note" })).toBeInTheDocument();
  });

  it("books a plan item from Today on a connected calendar and offers Undo in the app's notice", async () => {
    vi.spyOn(mailClient, "dailyPlan").mockImplementation(async (date) => ({ date, noteId: `daily:${date}`, revision: "r1", notToday: [], items: [{
      key: "plan-memo", kind: "newTask", reference: null, title: "Draft the memo", state: "open", marker: null, carryCount: 0,
      taskId: `note:daily:${date}:m1`, accountId: null, goal: null, contactId: null, start: 0, end: 0,
    }] }));
    const create = vi.spyOn(mailClient, "createCalendarEvent").mockImplementation(async (request) => ({
      id: "booked", accountId: request.accountId, calendarId: request.calendarId, title: request.title, allDay: false, start: request.start, end: request.end, sourceTaskId: request.sourceTaskId ?? null,
    }));
    const today = await openTodayWithCalendar();
    fireEvent.click(await within(today).findByRole("button", { name: "Schedule: Draft the memo" }));
    await waitFor(() => expect(create).toHaveBeenCalledWith(expect.objectContaining({
      accountId: "calendar@example.com", title: "Draft the memo", sourceTaskId: "note:daily:2026-10-26:m1",
    })));
    // Which slot is free is todayBooking.test.ts's; this checks the booking reaches the app's notice.
    expect(await screen.findByText(/^Booked .+ for “Draft the memo”$/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Undo" })).toBeInTheDocument();
  });

  it("dismisses a calendar dialog before Escape returns to Today", async () => {
    const today = await openTodayWithCalendar();
    fireEvent.click(within(within(today).getByRole("group", { name: "Day view" })).getByRole("button", { name: /^Project review/ }));
    const week = await screen.findByRole("region", { name: "Calendar week" });
    fireEvent.click(within(week).getByRole("button", { name: "New Event…" }));
    const dialog = await screen.findByRole("dialog", { name: "New Event" });

    fireEvent.keyDown(within(dialog).getByLabelText("Title"), { key: "Escape" });
    expect(screen.queryByRole("dialog", { name: "New Event" })).not.toBeInTheDocument();
    expect(week).toBeInTheDocument();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(await screen.findByRole("region", { name: "Today" })).toBeInTheDocument();
  });

  it.each(["Open Calendar", "switching views"])("does not return to Today after explicit navigation through %s", async (navigation) => {
    const today = await openTodayWithCalendar();
    if (navigation === "Open Calendar") {
      fireEvent.click(within(today).getByRole("button", { name: "Open Calendar" }));
    } else {
      fireEvent.click(within(within(today).getByRole("group", { name: "Day view" })).getByRole("button", { name: /^Project review/ }));
      await screen.findByRole("region", { name: "Calendar week" });
      fireEvent.keyDown(window, { key: "1" });
      await screen.findByRole("region", { name: "Inbox" });
      fireEvent.keyDown(window, { key: "2" });
    }
    const week = await screen.findByRole("region", { name: "Calendar week" });
    fireEvent.keyDown(window, { key: "Escape" });
    expect(week).toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Today" })).not.toBeInTheDocument();
  });

  async function jumpFromRecentEmails() {
    const roadmap = await mailClient.getThread("roadmap");
    vi.spyOn(mailClient, "contactTimeline").mockResolvedValue([{
      threadId: "roadmap",
      accountId: roadmap.thread.accountId,
      contactEmail: "team@example.com",
      subject: roadmap.thread.subject,
      snippet: "",
      sentAt: roadmap.thread.lastMessageAt,
      labels: [],
    }]);
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    const recent = await screen.findByRole("region", { name: "Recent emails" });
    fireEvent.click(within(recent).getByRole("button", { name: new RegExp(roadmap.thread.subject) }));
    await findOpenConversation(roadmap.thread.subject);
    return roadmap;
  }

  it("offers Back to the conversation the jump started from, by link or Escape", async () => {
    await jumpFromRecentEmails();
    const back = screen.getByRole("button", { name: /Back to Welcome to ThreeStrands/ });
    expect(back).toBeInTheDocument();

    fireEvent.keyDown(window, { key: "Escape" });
    await findOpenConversation("Welcome to ThreeStrands");
    // Back is spent once used, so Escape does nothing more.
    expect(screen.queryByRole("button", { name: /Back to/ })).not.toBeInTheDocument();
  });

  it("returns to the origin's search", async () => {
    const roadmap = await mailClient.getThread("roadmap");
    vi.spyOn(mailClient, "contactTimeline").mockResolvedValue([{
      threadId: "roadmap", accountId: roadmap.thread.accountId, contactEmail: "team@example.com",
      subject: roadmap.thread.subject, snippet: "", sentAt: roadmap.thread.lastMessageAt, labels: [],
    }]);
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    fireEvent.keyDown(window, { key: "/" });
    const search = await screen.findByRole("textbox", { name: "Search Mail" });
    fireEvent.change(search, { target: { value: "Welcome" } });
    // The search commits once typing pauses.
    await advance(SEARCH_DEBOUNCE_MS);
    const recent = await screen.findByRole("region", { name: "Recent emails" });
    fireEvent.click(within(recent).getByRole("button", { name: new RegExp(roadmap.thread.subject) }));
    await findOpenConversation(roadmap.thread.subject);
    // The jump clears the search; Back brings it back.
    expect(screen.queryByRole("textbox", { name: "Search Mail" })).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: /Back to Welcome to ThreeStrands/ }));
    await findOpenConversation("Welcome to ThreeStrands");
    expect(await screen.findByRole("textbox", { name: "Search Mail" })).toHaveValue("Welcome");
  });

  it("forgets the jump once the user picks another conversation", async () => {
    await jumpFromRecentEmails();
    fireEvent.keyDown(window, { key: "j" });
    await waitFor(() => expect(screen.queryByRole("button", { name: /Back to/ })).not.toBeInTheDocument());
  });
});

describe("getting started checklist", () => {
  useConversationFixture();
  beforeEach(() => localStorage.removeItem("threestrands.gettingStarted"));
  afterEach(() => localStorage.removeItem("threestrands.gettingStarted"));

  it("renders inline in the context panel and checks off the connected account, palette, and archive live", async () => {
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    const panel = await screen.findByRole("region", { name: "Getting Started" });
    expect(within(panel).getByText("1 of 3")).toBeInTheDocument();
    expect(within(panel).getByRole("listitem", { name: "Connect a mail account, done" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /^Getting Started, / })).toBeNull();

    fireEvent.click(screen.getByRole("button", { name: "Command Palette (Ctrl+K)" }));
    await screen.findByRole("textbox", { name: "Filter Commands" });
    fireEvent.keyDown(window, { key: "Escape" });
    expect(await within(panel).findByText("2 of 3")).toBeInTheDocument();
    expect(within(panel).getByRole("listitem", { name: "Open the command palette, done" })).toBeInTheDocument();

    await archiveSelected();
    const updatedPanel = await screen.findByRole("region", { name: "Getting Started" });
    expect(await within(updatedPanel).findByRole("heading", { name: "You’re All Set" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /^Getting Started, / })).toBeNull();
  });

  it("collapses to the left rail, hides on request, and reopens from the command palette", async () => {
    render(<App />);
    const panel = await screen.findByRole("region", { name: "Getting Started" });
    fireEvent.click(within(panel).getByRole("button", { name: "Getting Started" }));
    await waitFor(() => expect(screen.queryByRole("region", { name: "Getting Started" })).toBeNull());

    const railButton = await screen.findByRole("button", { name: "Getting Started, 2 Steps Left" });
    fireEvent.click(railButton);
    const reopened = await screen.findByRole("region", { name: "Getting Started" });

    fireEvent.click(within(reopened).getByRole("button", { name: "Show Shortcuts" }));
    expect(await screen.findByRole("dialog", { name: "Keyboard Shortcuts" })).toBeInTheDocument();
    fireEvent.keyDown(window, { key: "Escape" });

    fireEvent.click(within(reopened).getByRole("button", { name: "Hide Getting Started" }));
    await waitFor(() => {
      expect(screen.queryByRole("region", { name: "Getting Started" })).toBeNull();
      expect(screen.queryByRole("button", { name: /^Getting Started, / })).toBeNull();
    });

    fireEvent.click(screen.getByRole("button", { name: "Command Palette (Ctrl+K)" }));
    fireEvent.change(await screen.findByRole("textbox", { name: "Filter Commands" }), { target: { value: "Getting Started" } });
    fireEvent.click(screen.getByRole("button", { name: /Getting Started/ }));
    expect(await screen.findByRole("region", { name: "Getting Started" })).toBeInTheDocument();
  });

  it("shows the welcome canvas with zero accounts and lets users explore sample mode", async () => {
    vi.spyOn(mailClient, "listAccounts").mockResolvedValue([]);
    render(<App />);

    expect(await screen.findByRole("heading", { name: "Welcome to ThreeStrands" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Work Gmail/ })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Import Settings" })).toBeInTheDocument();
    expect(screen.queryByRole("listbox", { name: "Inbox" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Set Up AI" })).toBeNull();

    const trySample = screen.getByRole("button", { name: "Try Sample Inbox" });
    expect(trySample.closest("[data-shortcut-scope]")).toHaveAttribute("data-shortcut-scope", "modal");
    expect(fireEvent.keyDown(window, { key: "c" })).toBe(true);
    expect(fireEvent.keyDown(trySample, { key: "?" })).toBe(true);
    expect(screen.queryByRole("dialog", { name: "Keyboard Shortcuts" })).toBeNull();

    fireEvent.click(trySample);
    const sampleList = await screen.findByRole("listbox", { name: "Inbox" });
    expect(within(sampleList).getAllByRole("option")).toHaveLength(3);
    const panel = await screen.findByRole("region", { name: "Getting Started" });
    expect(within(panel).getByText("0 of 3")).toHaveClass("context-count");
    const checklistToggle = within(panel).getByRole("button", { name: "Getting Started" });
    fireEvent.click(checklistToggle);
    expect(checklistToggle).toHaveAttribute("aria-expanded", "false");
    expect(within(panel).queryByRole("progressbar")).not.toBeInTheDocument();
    fireEvent.click(checklistToggle);
    expect(checklistToggle).toHaveAttribute("aria-expanded", "true");

    fireEvent.keyDown(window, { key: "j" });
    expect(screen.getByRole("heading", { name: "Try keyboard triage" })).toBeInTheDocument();
    fireEvent.keyDown(window, { key: "ArrowUp" });
    expect(screen.getByRole("heading", { name: "Welcome to ThreeStrands" })).toBeInTheDocument();

    fireEvent.keyDown(window, { key: "s" });
    expect(screen.getByRole("button", { name: "Unstar (s)" })).toBeInTheDocument();
    fireEvent.keyDown(window, { key: "u" });
    expect(screen.getByRole("button", { name: "Mark Unread (u)" })).toBeInTheDocument();

    fireEvent.keyDown(window, { key: "k", ctrlKey: true });
    const filter = await screen.findByRole("textbox", { name: "Filter Commands" });
    fireEvent.keyDown(filter, { key: "e" });
    expect(within(sampleList).getAllByRole("option", { hidden: true })).toHaveLength(3);
    fireEvent.keyDown(window, { key: "Escape" });
    await waitFor(() => expect(filter).not.toBeInTheDocument());

    fireEvent.keyDown(window, { key: "e" });
    expect(await within(panel).findByText("2 of 3")).toBeInTheDocument();
    expect(within(panel).getByRole("listitem", { name: "Archive a conversation, done" })).toBeInTheDocument();
    expect(within(sampleList).getAllByRole("option")).toHaveLength(2);
    fireEvent.keyDown(window, { key: "E", shiftKey: true });
    expect(within(sampleList).getAllByRole("option")).toHaveLength(3);
    expect(screen.getByRole("heading", { name: "Welcome to ThreeStrands" })).toBeInTheDocument();
  });

  it("lands a calendar-only user in Today instead of the welcome screen", async () => {
    localStorage.removeItem("threestrands.workspace.launch");
    localStorage.setItem("threestrands.workspace.last", "mail");
    vi.spyOn(mailClient, "listAccounts").mockResolvedValue([]);
    mockConnectedCalendar();
    render(<App />);

    expect(await screen.findByRole("region", { name: "Today" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Today (0)" })).toHaveClass("active");
    expect(screen.queryByRole("region", { name: "Connect Your First Account" })).not.toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Connect Your First Account" })).not.toBeInTheDocument();
  });
});

describe("calendar-only shell", () => {
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  async function renderCalendarOnly() {
    localStorage.clear();
    vi.spyOn(mailClient, "listAccounts").mockResolvedValue([]);
    vi.spyOn(mailClient, "listThreadsPage").mockResolvedValue({ threads: [], hasMore: false });
    mockConnectedCalendar();
    render(<App />);
    expect(await screen.findByRole("region", { name: "Today" })).toBeInTheDocument();
  }

  async function expectWriteEmailRedirect() {
    expect(await screen.findByText("Connect a mail account to write email.")).toBeInTheDocument();
    expect(await screen.findByRole("region", { name: "Mail Accounts" })).toBeInTheDocument();
    expect(screen.queryByRole("dialog", { name: "New Message" })).not.toBeInTheDocument();
  }

  it("anchors workspaces at the top of the rail without an account divider", async () => {
    await renderCalendarOnly();
    const navbar = screen.getByRole("navigation", { name: "Mailboxes" });
    expect(navbar.querySelector(".account-rail")).toBeNull();
    expect(navbar.querySelector(".sidebar-accounts-separator")).toBeNull();

    const firstChild = navbar.firstElementChild;
    expect(firstChild).toHaveClass("sidebar-nav");
    expect(firstChild).toContainElement(within(navbar).getByRole("button", { name: "Today (0)" }));
    expect(firstChild).toContainElement(within(navbar).getByRole("button", { name: "Agents (7)" }));

    const spacer = firstChild?.nextElementSibling;
    expect(spacer).toHaveClass("sidebar-spacer");
    const separator = spacer?.nextElementSibling;
    expect(separator).toHaveClass("sidebar-nav-separator");
    const utilities = separator?.nextElementSibling;
    expect(utilities).toHaveClass("sidebar-utilities");
    expect(utilities).toContainElement(within(navbar).getByRole("button", { name: /^Settings \(/ }));
  });

  it("hides compose and Refresh Mail and shows connect-mail empty states in the Mail view", async () => {
    await renderCalendarOnly();
    expect(screen.queryByRole("button", { name: /New Message/ })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Refresh Mail" })).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Inbox (1)" }));
    const list = await screen.findByRole("listbox", { name: "Inbox" });
    expect(list).not.toHaveTextContent(/No conversations|No mail account is configured|Connect a mail account/);

    const reader = await screen.findByRole("region", { name: "Conversation" });
    expect(within(reader).getByText("Connect a mail account to see your mail here.")).toBeInTheDocument();

    fireEvent.click(within(reader).getByRole("button", { name: "Add Mail Account" }));
    expect(await screen.findByRole("region", { name: "Mail Accounts" })).toBeInTheDocument();
  });

  it("does not open a composer from the c shortcut", async () => {
    await renderCalendarOnly();
    fireEvent.keyDown(window, { key: "c" });
    await act(async () => { await new Promise((resolve) => setTimeout(resolve, 30)); });
    expect(screen.queryByRole("dialog", { name: "New Message" })).not.toBeInTheDocument();
  });

  it("shows Getting Started in Today and reopens it there from the sidebar badge", async () => {
    await renderCalendarOnly();
    const panel = await screen.findByRole("region", { name: "Getting Started" });
    // The connected calendar checks its core step off by fact; the palette remains.
    expect(await within(panel).findByText("1 of 2")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /^Getting Started, / })).toBeNull();

    fireEvent.click(within(panel).getByRole("button", { name: "Getting Started" }));
    const badge = await screen.findByRole("button", { name: "Getting Started, 1 Steps Left" });
    fireEvent.click(badge);

    expect(await screen.findByRole("region", { name: "Getting Started" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Today (0)" })).toHaveClass("active");
    expect(screen.getByRole("region", { name: "Today" })).toBeInTheDocument();
  });

  it("routes an OS mailto link to Mail Accounts instead of a draft", async () => {
    await renderCalendarOnly();
    act(() => { openMessageLink("mailto:ada@example.com?subject=Hello"); });
    await expectWriteEmailRedirect();
  });

  it("routes Today's Keep in Touch Write Email to Mail Accounts instead of a draft", async () => {
    vi.spyOn(mailClient, "listKeepInTouch").mockResolvedValue([contactProfile({
      id: "ada", displayName: "Ada Lovelace", addresses: ["ada@example.com"],
      keepInTouch: { intervalDays: 30, startedAt: null, snoozedUntil: null, snoozedAt: null, lastTouchAt: null },
      keepInTouchDueAt: new Date(Date.now() - 3 * 86_400_000).toISOString(),
    })]);
    await renderCalendarOnly();
    const inbox = within(await screen.findByRole("region", { name: "Planning Inbox" }));
    fireEvent.click(inbox.getByRole("tab", { name: "Contacts" }));
    fireEvent.click(await screen.findByRole("button", { name: "Actions for Ada Lovelace" }));
    fireEvent.click(screen.getByRole("menuitem", { name: "Write Email" }));
    await expectWriteEmailRedirect();
  });

  it("routes Contacts Email Group to Mail Accounts instead of a draft", async () => {
    const jane = contactProfile({ id: "contact:jane@example.com", displayName: "Jane Doe", addresses: ["jane@example.com"] });
    vi.spyOn(mailClient, "listKeepInTouch").mockResolvedValue([]);
    vi.spyOn(mailClient, "listContactProfiles").mockResolvedValue([jane]);
    vi.spyOn(mailClient, "getContactProfile").mockResolvedValue(jane);
    vi.spyOn(mailClient, "listContactGroups").mockResolvedValue([
      { id: "board", name: "Board", memberIds: [jane.id], createdAt: "2026-10-01T00:00:00Z", updatedAt: "2026-10-01T00:00:00Z" },
    ]);
    await renderCalendarOnly();
    fireEvent.click(screen.getByRole("button", { name: "Contacts (5)" }));
    fireEvent.click(await screen.findByRole("tab", { name: "Groups" }));
    fireEvent.click(await screen.findByRole("button", { name: "Email Group" }));
    await expectWriteEmailRedirect();
  });
});

describe("empty mail states", () => {
  beforeEach(() => resetDemoThreads());

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  const syncedAt = new Date().toISOString();
  /** Gives every account its own last check, optionally needing reconnection. */
  const mockAccounts = async (status: "connected" | "needs_reauth" = "connected") => {
    const accounts = (await mailClient.listAccounts()).map((account) => ({ ...account, status, lastSyncedAt: syncedAt }));
    vi.spyOn(mailClient, "listAccounts").mockResolvedValue(accounts);
    return accounts;
  };
  const mockSyncStatus = (fetchErrors: { accountId: string; error: string }[] = [], extra: { failedMutations?: number } = {}) =>
    vi.spyOn(mailClient, "syncStatus").mockResolvedValue({
      state: fetchErrors.length || extra.failedMutations ? "error" : "idle", lastSuccessfulSync: syncedAt, cursor: null, pendingMutations: 0,
      failedMutations: Array.from({ length: extra.failedMutations ?? 0 }, (_, index) => ({
        id: `m${index}`, kind: "archive", threadId: "t", attempts: 3, error: "rejected", createdAt: syncedAt,
      })),
      quarantinedMessages: [], error: fetchErrors.length ? "failed" : null, fetchErrors,
    });

  it("announces inbox zero once, in the reader, with when mail was last checked", async () => {
    vi.spyOn(mailClient, "listThreadsPage").mockResolvedValue({ threads: [], hasMore: false });
    await mockAccounts();
    mockSyncStatus();
    render(<App />);

    const reader = await screen.findByRole("region", { name: "Conversation" });
    expect(await within(reader).findByText("Inbox zero")).toBeInTheDocument();
    expect(reader.querySelector(".inbox-landscape")).toBeInTheDocument();
    expect(reader.querySelector(".inbox-plane")).not.toBeInTheDocument();
    expect(reader.querySelector(".inbox-zero")).not.toHaveClass("entering");
    expect(reader.querySelector(".inbox-recap")).not.toBeInTheDocument();
    expect(await within(reader).findByText(/^Last checked /)).toBeInTheDocument();
    expect(within(reader).queryByText("Select a conversation")).not.toBeInTheDocument();
    const list = screen.getByRole("listbox", { name: "Inbox" });
    expect(list).not.toHaveTextContent(/Inbox zero|No conversations/);
  });

  it("points the context panel to Today at inbox zero, and not while a conversation is open", async () => {
    const dueContact = contactProfile({
      id: "ada", displayName: "Ada Lovelace", addresses: ["ada@example.com"],
      keepInTouch: { intervalDays: 30, startedAt: null, snoozedUntil: null, snoozedAt: null, lastTouchAt: null },
      keepInTouchDueAt: new Date(Date.now() - 3 * 86_400_000).toISOString(),
    });
    vi.spyOn(mailClient, "listKeepInTouch").mockResolvedValue([dueContact]);
    const listPage = vi.spyOn(mailClient, "listThreadsPage").mockResolvedValue({ threads: [], hasMore: false });
    const first = render(<App />);
    const panel = await screen.findByRole("complementary", { name: "Conversation context" });
    const next = await within(panel).findByRole("region", { name: "What's next" });
    // The sections themselves live in Today, not beside the empty inbox.
    expect(within(panel).queryByRole("region", { name: "Keep in touch" })).not.toBeInTheDocument();
    fireEvent.click(within(next).getByRole("button", { name: "Open Today" }));
    const today = await screen.findByRole("region", { name: "Today" });
    fireEvent.click(within(today).getByRole("tab", { name: "Contacts" }));
    expect(await within(today).findByRole("region", { name: "Planning Inbox" })).toBeInTheDocument();
    // Launch reopens the last view, so return to Mail before relaunching.
    fireEvent.keyDown(window, { key: "1" });
    first.unmount();

    listPage.mockRestore();
    render(<App />);
    await findOpenConversation("Welcome to ThreeStrands");
    expect(within(screen.getByRole("complementary", { name: "Conversation context" })).queryByRole("region", { name: "What's next" })).not.toBeInTheDocument();
  });

  it("asks to reconnect an account that needs signing in again", async () => {
    vi.spyOn(mailClient, "listThreadsPage").mockResolvedValue({ threads: [], hasMore: false });
    await mockAccounts("needs_reauth");
    mockSyncStatus();
    render(<App />);

    const reader = await screen.findByRole("region", { name: "Conversation" });
    expect(await within(reader).findByText(/^Reconnect .* to check for new mail$/)).toBeInTheDocument();
    fireEvent.click(within(reader).getByRole("button", { name: "Open Mail Accounts" }));
    expect(await screen.findByRole("heading", { name: "Mail Accounts" })).toBeInTheDocument();
  });

  it("shows the load error instead of inbox zero when the inbox cannot be read", async () => {
    vi.spyOn(mailClient, "listThreadsPage").mockRejectedValue(new Error("database is locked"));
    render(<App />);

    expect(await screen.findByRole("alert")).toBeInTheDocument();
    expect(screen.queryByText(/Inbox zero/)).not.toBeInTheDocument();
  });

  it("offers Clear Filters when filters hide every conversation, and the reader asks for nothing", async () => {
    const [thread] = await mailClient.listThreads();
    vi.spyOn(mailClient, "listThreadsPage").mockImplementation(async (_accountId, _offset, _limit, filters) => ({
      threads: filters?.includes("starred") ? [] : [{ ...thread, starred: false }],
      hasMore: false,
    }));
    render(<App />);
    await screen.findByRole("option");

    fireEvent.click(screen.getByRole("button", { name: "Filters" }));
    fireEvent.click(screen.getByRole("menuitemcheckbox", { name: /Starred/ }));
    expect(await screen.findByText("No conversations match the selected filters.")).toBeInTheDocument();
    expect(screen.queryByText(/Inbox zero/)).not.toBeInTheDocument();
    expect(screen.queryByText("Select a conversation")).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Clear Filters" }));
    expect(await screen.findByRole("option")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Filters" })).toBeInTheDocument();
  });
  it("keeps a workspace open when switching accounts, and opens mail when the selected account is clicked again", async () => {
    await withWorkAccount();
    localStorage.setItem("threestrands.settings.selectedAccountId", "all");
    render(<App />);
    expect(await screen.findByRole("region", { name: "Inbox" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Files (6)" }));
    expect(await screen.findByRole("region", { name: "Files" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("radio", { name: "Work" }));
    expect(screen.getByRole("radio", { name: "Work" })).toHaveAttribute("aria-checked", "true");
    expect(screen.getByRole("region", { name: "Files" })).toBeInTheDocument();
    expect(screen.getByRole("radio", { name: "Work" })).toHaveAccessibleDescription();
    fireEvent.click(screen.getByRole("radio", { name: "Work" }));
    expect(await screen.findByRole("region", { name: "Inbox" })).toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "Files" })).not.toBeInTheDocument();
    expect(screen.getByRole("radio", { name: "Work" })).not.toHaveAccessibleDescription();
  });

});

describe("attachment share links", () => {
  it("reaches the share command from the message attachment chip and offers other lifetimes in the notice", async () => {
    const writeText = vi.fn(async () => undefined);
    const previousClipboard = Object.getOwnPropertyDescriptor(navigator, "clipboard");
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
    try {
      const status = vi.spyOn(attachmentSharingClient, "status").mockResolvedValue({ state: "ready", message: null });
      const share = vi.spyOn(attachmentSharingClient, "share").mockResolvedValue({
        id: "share-1", filename: "threestrands-shortcuts.txt", size: 94,
        url: "https://storage.example/shared/abc?expires=259200",
        linkExpiresAt: "2026-12-17T15:00:00Z", storedUntil: "2026-12-17T15:00:00Z",
      });
      const reissue = vi.spyOn(attachmentSharingClient, "reissue").mockResolvedValue({
        id: "share-1", filename: "threestrands-shortcuts.txt", size: 94,
        url: "https://storage.example/shared/abc?expires=86400",
        linkExpiresAt: "2026-12-15T15:00:00Z", storedUntil: "2026-12-17T15:00:00Z",
      });
      const { container } = render(<App />);
      await findOpenConversation("Welcome to ThreeStrands");

      fireEvent.click(await screen.findByRole("button", { name: "Copy share link for threestrands-shortcuts.txt" }));

      await waitFor(() => expect(share).toHaveBeenCalledWith("welcome-message", "demo-guide"));
      expect(status).toHaveBeenCalledTimes(1);
      await waitFor(() => expect(container.querySelector(".toast")).toHaveTextContent(/Link copied · expires/));
      const toast = container.querySelector(".toast")!;
      fireEvent.click(within(toast as HTMLElement).getByRole("button", { name: "1 day" }));

      await waitFor(() => expect(reissue).toHaveBeenCalledWith("share-1", 1));
      await waitFor(() => expect(writeText).toHaveBeenCalledTimes(2));
      expect(writeText).toHaveBeenLastCalledWith("https://storage.example/shared/abc?expires=86400");
    } finally {
      cleanup();
      if (previousClipboard) Object.defineProperty(navigator, "clipboard", previousClipboard);
      else Reflect.deleteProperty(navigator, "clipboard");
    }
  });
});
