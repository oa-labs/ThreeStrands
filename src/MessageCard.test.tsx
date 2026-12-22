import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { listen } from "@tauri-apps/api/event";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ContactCardContext, type ContactCardActions } from "./ContactCard";
import type { OutboxItem } from "./correspondence";
import { mailClient } from "./data/client";
import type { Account, ContactProfile, Message, MessageTrust, SenderDeliveryPattern, SenderFamiliarity, SmimeVerdict } from "./domain";
import * as inlineAttachments from "./inlineAttachments";
import { placeHoverCard } from "./AddressWithCard";
import { queuedMessage } from "./queuedReplies";
import { MessageCard } from "./MessageCard";
import { TrustSection } from "./SenderSections";
import { threadTextIndex } from "./threadTextIndex";
import { emailRenderingFixtures } from "./test/emailRenderingFixtures";

vi.mock("@tauri-apps/api/event", () => ({ listen: vi.fn().mockResolvedValue(vi.fn()) }));

vi.mock("./inlineAttachments", async (importOriginal) => {
  const actual = await importOriginal<typeof import("./inlineAttachments")>();
  return { ...actual, referencedImageContentIds: vi.fn(actual.referencedImageContentIds) };
});

const message: Message = {
  id: "m1",
  threadId: "t1",
  sender: "Ada Lovelace <ada@example.com>",
  recipients: ["me@example.com"],
  sentAt: "2026-09-01T10:00:00Z",
  bodyHtml: "<p>Hello there</p>",
  bodyText: "Hello there",
  unread: false,
  attachments: [],
};

const stableProps = {
  index: 0,
  isLatest: true,
  isActive: false,
  accounts: [],
  queuedItem: undefined,
  loadRemoteImages: false,
  theme: "dark" as const,
  fontScale: 1,
  fontFamily: "system" as const,
  onActivate: vi.fn(),
  onToggle: vi.fn(),
  onRespond: vi.fn(),
  onRegisterNode: vi.fn(),
  onImageClick: vi.fn(),
  onNotice: vi.fn(),
};

async function advanceFakeClock(ms: number) {
  await act(async () => { await vi.advanceTimersByTimeAsync(ms); });
}

describe("MessageCard", () => {
  afterEach(() => {
    cleanup();
    vi.clearAllMocks();
    // Spies from vi.spyOn would otherwise leak into later tests. Restore them
    // before the fake clock goes, so a restored timer is not reinstated.
    vi.restoreAllMocks();
    vi.useRealTimers();
  });

  it("skips re-parsing its message when the parent re-renders for unrelated state", () => {
    let bump: () => void = () => {};
    function Parent() {
      const [count, setCount] = useState(0);
      bump = () => setCount((value) => value + 1);
      return <><span data-testid="count">{count}</span><MessageCard message={message} isExpanded {...stableProps} /></>;
    }
    render(<Parent />);
    const frame = screen.getByTestId("message-body");
    const parses = vi.mocked(inlineAttachments.referencedImageContentIds).mock.calls.length;
    expect(parses).toBeGreaterThan(0);

    act(() => bump());
    act(() => bump());

    expect(screen.getByTestId("count")).toHaveTextContent("2");
    expect(vi.mocked(inlineAttachments.referencedImageContentIds).mock.calls.length).toBe(parses);
    expect(screen.getByTestId("message-body")).toBe(frame);
  });

  it("keeps an expanded card's body frame as it is when the message is marked read", () => {
    const unread = { ...message, unread: true, bodyHtml: "<p>First unread message body</p>" };
    const { rerender } = render(<MessageCard message={unread} isExpanded {...stableProps} isLatest={false} />);
    const frame = screen.getByTestId("message-body") as HTMLIFrameElement;
    const srcdoc = frame.srcdoc;
    expect(srcdoc).toContain("First unread message body");

    rerender(<MessageCard message={{ ...unread, unread: false }} isExpanded {...stableProps} isLatest={false} />);

    expect(screen.getByTestId("message-body")).toBe(frame);
    expect((screen.getByTestId("message-body") as HTMLIFrameElement).srcdoc).toBe(srcdoc);
    expect(screen.queryByRole("button", { name: /Expand message from/ })).not.toBeInTheDocument();
  });

  it("activates the message when pressing down inside its HTML body iframe without reloading it", () => {
    const { rerender } = render(<MessageCard message={message} isExpanded {...stableProps} isActive={false} />);
    const frame = screen.getByTestId("message-body") as HTMLIFrameElement;
    const srcdoc = frame.srcdoc;
    fireEvent.load(frame);

    fireEvent.mouseDown(frame.contentDocument!.body);

    expect(stableProps.onActivate).toHaveBeenCalledWith(message.id);

    rerender(<MessageCard message={message} isExpanded {...stableProps} isActive />);
    expect(screen.getByTestId("message-body")).toBe(frame);
    expect((screen.getByTestId("message-body") as HTMLIFrameElement).srcdoc).toBe(srcdoc);
  });

  it("lists the first 20 recipients of a long list and reveals the rest on request", () => {
    const addresses = (count: number) => Array.from({ length: count }, (_, i) => `Person ${i + 1} <p${i + 1}@example.com>`);
    const { container, rerender } = render(<MessageCard message={{ ...message, recipients: addresses(20) }} isExpanded {...stableProps} />);
    const line = () => container.querySelector(".message-recipients")!;
    // Exactly at the limit, every recipient shows.
    expect(line()).toHaveTextContent(/Person 19p19@example\.com, and Person 20p20@example\.com$/);
    expect(screen.queryByRole("button", { name: /more$/ })).not.toBeInTheDocument();

    rerender(<MessageCard message={{ ...message, id: "m2", recipients: addresses(21) }} isExpanded {...stableProps} />);
    expect(line()).toHaveTextContent(/Person 20p20@example\.com, and 1 more$/);
    expect(line()).not.toHaveTextContent("p21@example.com");
    fireEvent.click(screen.getByRole("button", { name: "1 more" }));
    expect(line()).toHaveTextContent(/Person 20p20@example\.com, and Person 21p21@example\.com$/);
    expect(screen.queryByRole("button", { name: /more$/ })).not.toBeInTheDocument();
    expect(stableProps.onToggle).not.toHaveBeenCalled();
  });

  it("places message actions to the left of the received time", () => {
    const { container } = render(<MessageCard message={message} isExpanded {...stableProps} />);
    const senderRow = container.querySelector<HTMLElement>(".message-sender-row")!;
    const actions = senderRow.querySelector<HTMLElement>(".message-header-actions")!;
    const receivedTime = senderRow.querySelector("time")!;

    expect(Array.from(senderRow.children).indexOf(actions)).toBeLessThan(
      Array.from(senderRow.children).indexOf(receivedTime),
    );
    expect(within(actions).getAllByRole("button").map((button) => button.getAttribute("aria-label")))
      .toEqual(["Reply", "Reply All", "Forward"]);
  });

  describe("recipient line", () => {
    const own = [{ email: "me@example.com" } as Account];
    const names = (container: HTMLElement) =>
      Array.from(container.querySelectorAll(".message-recipients .address-name"), (node) => node.textContent);
    const line = (container: HTMLElement) => container.querySelector(".message-recipients")!;

    it("shows Cc after To and calls the user's own address me", () => {
      const { container } = render(<MessageCard
        message={{ ...message, recipients: ["David Martinez <david@example.com>"], cc: ["Jody <ME@example.com>", "Jane Doe <jane@example.com>"] }}
        isExpanded {...stableProps} accounts={own}
      />);
      expect(names(container)).toEqual(["David Martinez", "me", "Jane Doe"]);
      expect(line(container)).toHaveTextContent(/^to David Martinezdavid@example\.com, cc meME@example\.com and Jane Doejane@example\.com$/);
    });

    it("says to me when the user is a To recipient and omits an empty Cc", () => {
      const { container } = render(<MessageCard message={{ ...message, cc: [] }} isExpanded {...stableProps} accounts={own} />);
      expect(names(container)).toEqual(["me"]);
      expect(line(container)).not.toHaveTextContent("cc");
    });

    it("shows only the Cc group when a message has no To", () => {
      const { container } = render(<MessageCard
        message={{ ...message, recipients: [], cc: ["me@example.com"] }}
        isExpanded {...stableProps} accounts={own}
      />);
      expect(line(container)).toHaveTextContent(/^cc meme@example\.com$/);
    });

    it.each([
      { recipients: [], cc: undefined },
      { recipients: [], cc: [] },
      { recipients: ["  "], cc: [" "] },
    ])("omits the recipient line when no recipients are disclosed: %j", (headers) => {
      const { container } = render(<MessageCard
        message={{ ...message, ...headers }}
        isExpanded {...stableProps} accounts={own}
      />);
      expect(container.querySelector(".message-recipients")).not.toBeInTheDocument();
      expect(screen.getByText("Ada Lovelace")).toBeInTheDocument();
      expect(screen.getByRole("button", { name: "Reply" })).toBeInTheDocument();
    });

    it("puts 'and' before the final recipient and rejoins a display name split at its comma", () => {
      const { container } = render(<MessageCard
        message={{ ...message, recipients: [
          "Sam Rivera <jody@example.com>",
          '"Moss',
          'Dana R" <daniel@example.com>',
          "Cara Fenwick <cara@example.com>",
        ] }}
        isExpanded {...stableProps}
      />);
      expect(names(container)).toEqual(["Sam Rivera", "Moss, Dana R", "Cara Fenwick"]);
      expect(Array.from(line(container).children).map((recipient) =>
        Array.from(recipient.childNodes).find((node) => node.nodeType === Node.TEXT_NODE)?.textContent ?? "",
      )).toEqual(["", ", ", ", and "]);
    });

    it("counts To and Cc together toward the preview limit", () => {
      const people = (prefix: string, count: number) => Array.from({ length: count }, (_, i) => `${prefix} ${i + 1} <${prefix}${i + 1}@example.com>`);
      const { container } = render(<MessageCard
        message={{ ...message, recipients: people("To", 15), cc: people("Cc", 10) }}
        isExpanded {...stableProps}
      />);
      expect(names(container)).toHaveLength(20);
      expect(line(container)).toHaveTextContent(/, cc Cc 1Cc1@example\.com, .*Cc 5Cc5@example\.com, and 5 more$/);
      fireEvent.click(screen.getByRole("button", { name: "5 more" }));
      expect(names(container)).toHaveLength(25);
      expect(line(container)).toHaveTextContent(/Cc 9Cc9@example\.com, and Cc 10Cc10@example\.com$/);
    });
  });

  it("reports toggles and responses by message id", () => {
    render(<MessageCard message={message} isExpanded {...stableProps} />);
    fireEvent.click(screen.getByRole("button", { name: "Reply All" }));
    fireEvent.click(screen.getByRole("button", { name: /Collapse message from/ }));

    expect(stableProps.onRespond).toHaveBeenCalledWith("replyAll", "m1");
    expect(stableProps.onToggle).toHaveBeenCalledWith("m1", true);
  });

  it.each(["undo_pending", "ready", "sending", "uncertain", "unverifiable", "failed", "canceled", "scheduled", "overdue"] as const)("hides response actions for a %s local message", (state) => {
    render(<MessageCard message={message} isExpanded {...stableProps} queuedItem={{ state } as OutboxItem} />);
    expect(screen.queryByRole("button", { name: /^(Reply|Reply All|Forward)$/ })).toBeNull();
  });

  it("omits response actions in an outgoing preview without a response handler", () => {
    render(<MessageCard message={message} isExpanded {...stableProps} queuedItem={{ state: "sent" } as OutboxItem} onRespond={undefined} />);
    expect(screen.queryByRole("button", { name: /^(Reply|Reply All|Forward)$/ })).toBeNull();
  });

  it.each(["reply", "replyAll", "forward"] as const)("offers %s once a local reply is confirmed sent", (kind) => {
    const queuedItem = { id: "sent-reply", state: "sending", draft: { id: "d1" } } as OutboxItem;
    const local = { ...message, id: "outbox-sent-reply" };
    const { rerender } = render(<MessageCard message={local} isExpanded {...stableProps} queuedItem={queuedItem} />);
    expect(screen.queryByRole("button", { name: /^(Reply|Reply All|Forward)$/ })).toBeNull();

    rerender(<MessageCard message={local} isExpanded {...stableProps} queuedItem={{ ...queuedItem, state: "sent" }} />);
    for (const label of ["Reply", "Reply All", "Forward"]) expect(screen.getByRole("button", { name: label })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: { reply: "Reply", replyAll: "Reply All", forward: "Forward" }[kind] }));
    expect(stableProps.onRespond).toHaveBeenCalledWith(kind, local.id);
  });

  it("offers Edit as New only on a message one of the accounts sent", () => {
    const onEditAsNew = vi.fn();
    const accounts = [{ email: "me@example.com" }] as Account[];
    const { unmount } = render(<MessageCard message={message} isExpanded {...stableProps} accounts={accounts} onEditAsNew={onEditAsNew} />);
    expect(screen.queryByRole("button", { name: "Edit as New" })).toBeNull();
    unmount();

    render(<MessageCard message={{ ...message, sender: "Me <ME@example.com>" }} isExpanded {...stableProps} accounts={accounts} onEditAsNew={onEditAsNew} />);
    fireEvent.click(screen.getByRole("button", { name: "Edit as New" }));
    expect(onEditAsNew).toHaveBeenCalledWith("m1");
    expect(stableProps.onRespond).not.toHaveBeenCalled();
  });

  it("folds a signature repeated from an earlier message in the conversation", () => {
    const earlier: Message = { ...message, id: "m0", bodyHtml: "", bodyText: "First question?\n\nAda Lovelace\nAnalytical Engine Society\nLondon office" };
    const latest: Message = {
      ...message,
      bodyHtml: "<p>Answer.</p><p>Ada Lovelace<br>Analytical Engine Society<br>London office</p><div>On Mon, B wrote:</div><blockquote>First question?</blockquote>",
    };
    const threadText = threadTextIndex([earlier, latest]);
    render(<MessageCard message={latest} isExpanded {...stableProps} index={1} threadText={threadText} />);
    const frame = screen.getByTestId("message-body") as HTMLIFrameElement;
    expect(frame.srcdoc).toContain("Answer.");
    expect(frame.srcdoc).not.toContain("Analytical Engine Society");
  });

  it("uses the message sender to fold a signature repeated within quoted replies", () => {
    const latest = { ...message, sender: "Sam Rivera <sam@example.com>", bodyHtml: emailRenderingFixtures.replyWithPaddedSignature };
    render(<MessageCard message={latest} isExpanded {...stableProps} />);
    const frame = screen.getByTestId("message-body") as HTMLIFrameElement;
    expect(frame.srcdoc).toContain("The workshop is booked.");
    expect(frame.srcdoc).not.toContain("Field Operations");
  });

  it("renders a collapsed card with a snippet and no message frame", () => {
    render(<MessageCard message={{ ...message, bodyText: "Hello&nbsp;there   friend" }} isExpanded={false} {...stableProps} />);
    expect(screen.queryByTestId("message-body")).not.toBeInTheDocument();
    expect(screen.getByText("Hello there friend")).toBeInTheDocument();
  });

  describe("attachment chips", () => {
    const photo = { id: "a-photo", filename: "Jody.png", mimeType: "image/png", size: 135_000 };
    const vector = { id: "a-vector", filename: "logo.svg", mimeType: "image/svg+xml", size: 4_000 };
    const report = { id: "a-report", filename: "report.pdf", mimeType: "application/pdf", size: 90_000 };
    const withAttachments = (attachments: Message["attachments"]): Message => ({ ...message, attachments });

    it("names one verb per target, in a tooltip and an accessible name, with the star last", () => {
      vi.spyOn(mailClient, "fileStars").mockResolvedValue([]);
      render(<MessageCard message={withAttachments([report])} isExpanded {...stableProps} />);
      const chip = screen.getByRole("button", { name: "Open report.pdf" }).closest(".message-attachment") as HTMLElement;
      const buttons = within(chip).getAllByRole("button");
      expect(buttons.map((button) => button.getAttribute("aria-label"))).toEqual(["Open report.pdf", "Save report.pdf as…", "Copy share link for report.pdf", "Star report.pdf"]);
      expect(within(chip).getAllByRole("tooltip", { hidden: true }).map((tip) => tip.textContent)).toEqual([
        "Open report.pdf",
        "Save report.pdf as…",
        "Copy share link for report.pdf",
        "Star for later · stored on this device",
      ]);
      // A native title would show a second, unstyled tooltip beside the custom one.
      expect(chip.querySelector("[title]")).toBeNull();
    });

    it("opens from the filename and saves from the save segment", async () => {
      vi.spyOn(mailClient, "fileStars").mockResolvedValue([]);
      const open = vi.spyOn(mailClient, "openAttachment").mockResolvedValue();
      const save = vi.spyOn(mailClient, "saveAttachment").mockResolvedValue();
      render(<MessageCard message={withAttachments([report])} isExpanded {...stableProps} />);
      fireEvent.click(screen.getByRole("button", { name: "Open report.pdf" }));
      fireEvent.click(screen.getByRole("button", { name: "Save report.pdf as…" }));
      expect(open).toHaveBeenCalledWith("m1", "a-report");
      expect(save).toHaveBeenCalledWith("m1", "a-report");
    });

    it("renders badge names with the extension outside the truncating span", () => {
      vi.spyOn(mailClient, "fileStars").mockResolvedValue([]);
      render(<MessageCard message={withAttachments([report])} isExpanded {...stableProps} />);
      const badge = screen.getByRole("button", { name: "Open report.pdf" });
      expect(within(badge).getByText("report")).toHaveClass("attachment-name-base");
      expect(within(badge).getByText(".pdf")).toHaveClass("attachment-name-ext");
    });

    it("shows each attachment's kind instead of a generic paperclip", () => {
      vi.spyOn(mailClient, "fileStars").mockResolvedValue([]);
      const notes = { id: "a-notes", filename: "notes.txt", mimeType: "text/plain", size: 94 };
      render(<MessageCard message={withAttachments([notes])} isExpanded {...stableProps} />);
      const badge = screen.getByRole("button", { name: "Open notes.txt" });
      expect(badge.querySelector("[data-attachment-kind]")).toHaveAttribute("data-attachment-kind", "document");
    });

    it("marks a risky file type on its chip and leaves confirmation to the native open", async () => {
      vi.spyOn(mailClient, "fileStars").mockResolvedValue([]);
      const open = vi.spyOn(mailClient, "openAttachment").mockResolvedValue();
      const risky = { id: "a-risky", filename: "invoice.pdf.exe", mimeType: "application/octet-stream", size: 9_000 };
      render(<MessageCard message={withAttachments([report, risky])} isExpanded {...stableProps} />);
      const badge = screen.getByRole("button", { name: "Open invoice.pdf.exe" });
      expect(badge).toHaveAccessibleDescription(/hides its real type/);
      expect(badge.querySelector(".attachment-risk")).not.toBeNull();
      expect(screen.getByRole("button", { name: "Open report.pdf" }).querySelector(".attachment-risk")).toBeNull();
      // The native open command reads the file and asks before opening it; a
      // second prompt here would make people confirm twice.
      fireEvent.click(badge);
      expect(open).toHaveBeenCalledWith("m1", "a-risky");
      expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    });

    it("shows a supported raster's picture and keeps the kind icon for other files", async () => {
      vi.spyOn(mailClient, "fileStars").mockResolvedValue([]);
      const fetch = vi.spyOn(mailClient, "fetchAttachmentThumbnail").mockResolvedValue({ dataUri: "data:image/png;base64,AAAA", needsResize: false });
      render(<MessageCard message={withAttachments([photo, vector, report])} isExpanded {...stableProps} />);
      const photoButton = screen.getByRole("button", { name: "Open Jody.png" });
      await waitFor(() => expect(photoButton.querySelector("img.attachment-thumbnail")).toHaveAttribute("src", "data:image/png;base64,AAAA"));
      expect(fetch).toHaveBeenCalledTimes(1);
      expect(fetch).toHaveBeenCalledWith("m1", "a-photo");
      // SVG can carry script and remote references, so it never becomes a thumbnail.
      expect(screen.getByRole("button", { name: "Open logo.svg" }).querySelector("img")).toBeNull();
      expect(screen.getByRole("button", { name: "Open logo.svg" }).querySelector("[data-attachment-kind]")).toHaveAttribute("data-attachment-kind", "image");
      expect(screen.getByRole("button", { name: "Open report.pdf" }).querySelector("img")).toBeNull();
    });

    it("keeps the kind icon when the picture is refused or is not an image data URI", async () => {
      vi.spyOn(mailClient, "fileStars").mockResolvedValue([]);
      const second = { ...photo, id: "a-photo-2", filename: "Greg.jpg", mimeType: "image/jpeg" };
      vi.spyOn(mailClient, "fetchAttachmentThumbnail").mockImplementation(async (_message, attachment) => {
        if (attachment === photo.id) throw new Error("Image exceeds the maximum allowed size");
        return { dataUri: "https://tracker.example/pixel.png", needsResize: false };
      });
      render(<MessageCard message={withAttachments([photo, second])} isExpanded {...stableProps} />);
      await waitFor(() => expect(mailClient.fetchAttachmentThumbnail).toHaveBeenCalledTimes(2));
      await act(async () => {});
      for (const name of ["Open Jody.png", "Open Greg.jpg"]) {
        const button = screen.getByRole("button", { name });
        expect(button.querySelector("img")).toBeNull();
        expect(button.querySelector("[data-attachment-kind]")).toHaveAttribute("data-attachment-kind", "image");
      }
    });

    it("resolves a queued reply's inline image from its outbox draft", async () => {
      vi.spyOn(mailClient, "fileStars").mockResolvedValue([]);
      const queued = {
        id: "queued-inline-reply",
        state: "undo_pending",
        deadline: Date.now() + 10_000,
        error: null,
        draft: {
          id: "inline-reply-draft", revision: 2, account: "demo@example.com", mode: "reply", sourceId: "m1",
          threadId: "t1", replyId: "source@example.com", references: [], to: "hello@threestrands.local", cc: "", bcc: "",
          subject: "Hello", body: "Screenshot",
          bodyHtml: '<p>Screenshot</p><img src="cid:inline-1@threestrands.local" alt="image.png">',
          attachments: [{
            id: "inline-1", name: "image.png", mime: "image/png", size: 4, ready: true, messageId: null,
            providerId: null, inline: true, contentId: "inline-1@threestrands.local",
          }],
          updatedAt: Date.now(),
        },
      } as OutboxItem;
      const readInline = vi.spyOn(mailClient, "readInlineImage").mockResolvedValue("data:image/png;base64,iVBORw==");
      const fetchImage = vi.spyOn(mailClient, "fetchAttachmentThumbnail");
      render(<MessageCard message={queuedMessage(queued, "t1")} isExpanded {...stableProps} queuedItem={queued} />);

      // Resolved images are patched into the loaded frame rather than rewritten
      // into srcdoc. jsdom does not load srcdoc, so mirror it and fire load.
      const frame = screen.getByTestId("message-body") as HTMLIFrameElement;
      expect(frame.srcdoc).toContain("cid:inline-1@threestrands.local");
      frame.contentDocument!.body.innerHTML = new DOMParser().parseFromString(frame.srcdoc, "text/html").body.innerHTML;
      fireEvent.load(frame);
      await waitFor(() => expect(readInline).toHaveBeenCalledWith("inline-reply-draft", "inline-1"));
      await waitFor(() => {
        expect(frame.contentDocument!.querySelector("img")?.getAttribute("src")).toBe("data:image/png;base64,iVBORw==");
      });
      expect(fetchImage).not.toHaveBeenCalled();
    });

    it("requests no thumbnails for a reply still in the outbox", () => {
      vi.spyOn(mailClient, "fileStars").mockResolvedValue([]);
      const fetch = vi.spyOn(mailClient, "fetchAttachmentThumbnail");
      const queuedItem = { draft: { id: "d1" } } as unknown as OutboxItem;
      render(<MessageCard message={withAttachments([photo])} isExpanded {...stableProps} queuedItem={queuedItem} />);
      expect(fetch).not.toHaveBeenCalled();
    });
  });

  describe("address contact cards", () => {
    const ada: ContactProfile = {
      id: "contact:ada", displayName: "Ada Lovelace", role: "Analyst", company: "Engines Ltd", location: null, bio: null,
      notes: null, links: [], photoData: null, favorite: false, addresses: ["ada@example.com"], sentCount: 3, receivedCount: 4, lastInteractedAt: null, birthday: null, keepInTouch: { intervalDays: null, startedAt: null, snoozedUntil: null, snoozedAt: null, lastTouchAt: null }, keepInTouchDueAt: null,
    };
    const own = [{ email: "me@example.com" } as Account];
    function renderWithCard(actions: Partial<ContactCardActions> = {}) {
      const value: ContactCardActions = { onOpenContact: vi.fn(), onSelectPerson: vi.fn(), selectedEmail: null, ...actions };
      render(<ContactCardContext.Provider value={value}><MessageCard message={message} isExpanded {...stableProps} accounts={own} /></ContactCardContext.Provider>);
      return value;
    }
    function mockLookup() {
      vi.spyOn(mailClient, "resolveContactIds").mockResolvedValue({ "ada@example.com": ada.id });
      vi.spyOn(mailClient, "getContactProfile").mockResolvedValue(ada);
      vi.spyOn(mailClient, "contactActivity").mockResolvedValue({
        sentCount: 3, receivedCount: 4, threadCount: 2, firstAt: "2026-06-01T00:00:00Z", lastSentAt: null, recentReceivedAt: [],
      });
    }

    it("shows the contact card for a sender on hover, looked up only when opened", async () => {
      mockLookup();
      renderWithCard();
      const sender = screen.getByRole("button", { name: "Ada Lovelace" });
      expect(mailClient.resolveContactIds).not.toHaveBeenCalled();

      fireEvent.mouseEnter(sender.parentElement!);
      const card = screen.getByRole("group", { name: "Contact card for Ada Lovelace" });
      expect(await within(card).findByText("Analyst · Engines Ltd")).toBeInTheDocument();
      expect(within(card).getByText(/7 emails since/)).toBeInTheDocument();
      expect(within(card).getByRole("button", { name: "Copy email address" })).toBeInTheDocument();
      expect(within(card).getByRole("button", { name: "Add Favorite" })).toBeInTheDocument();
      // The card names the person without adding a heading to the reader.
      expect(within(card).queryByRole("heading")).not.toBeInTheDocument();

      // The card renders at the top of the page, outside the reader's scroll area.
      expect(card.parentElement).toBe(document.body);
      expect(sender.closest(".message-card")).not.toContainElement(card);

      // Leaving the name gives the pointer a moment to cross into the card.
      vi.useFakeTimers({ shouldAdvanceTime: true });
      fireEvent.mouseLeave(sender.parentElement!);
      fireEvent.mouseEnter(card);
      await advanceFakeClock(200);
      expect(screen.getByRole("group", { name: "Contact card for Ada Lovelace" })).toBeInTheDocument();
      fireEvent.mouseLeave(card);
      await waitFor(() => expect(screen.queryByRole("group", { name: "Contact card for Ada Lovelace" })).not.toBeInTheDocument());
    });

    it("opens the card on keyboard focus and opens the saved contact from it", async () => {
      mockLookup();
      const actions = renderWithCard();
      fireEvent.focus(screen.getByRole("button", { name: "Ada Lovelace" }));
      const card = screen.getByRole("group", { name: "Contact card for Ada Lovelace" });
      fireEvent.click(await within(card).findByRole("button", { name: "Ada Lovelace" }));
      expect(actions.onOpenContact).toHaveBeenCalledWith(ada.id);
    });

    it("makes a clicked name the subject of the context panel and marks it", () => {
      mockLookup();
      const actions = renderWithCard({ selectedEmail: "ada@example.com" });
      const sender = screen.getByRole("button", { name: "Ada Lovelace" });
      expect(sender).toHaveAccessibleDescription("Shows this person in the context panel");
      expect(sender.parentElement).toHaveClass("address-selected");
      fireEvent.click(sender);
      expect(actions.onSelectPerson).toHaveBeenCalledWith("ada@example.com");
      // Selecting stays inside the header instead of toggling the message.
      expect(stableProps.onToggle).not.toHaveBeenCalled();
    });

    it("keeps the plain address popover for the user's own address and without the panel", () => {
      const lookup = vi.spyOn(mailClient, "resolveContactIds");
      renderWithCard();
      expect(screen.getByRole("button", { name: "Copy me@example.com" })).toBeInTheDocument();
      expect(screen.queryByRole("group", { name: /Contact card for me@example.com/ })).not.toBeInTheDocument();
      cleanup();

      render(<MessageCard message={message} isExpanded {...stableProps} accounts={own} />);
      expect(screen.getByRole("button", { name: "Copy ada@example.com" })).toBeInTheDocument();
      expect(screen.queryByRole("group", { name: /Contact card/ })).not.toBeInTheDocument();
      expect(lookup).not.toHaveBeenCalled();
    });
  });

  describe("trust beside the sender", () => {
    const verified: MessageTrust = { fromDomain: "example.com", authentication: { spf: null, dkim: "pass", dmarc: "pass", dkimDomains: ["example.com"], spfDomains: [], dkimAligned: true }, replyTo: null, smime: null };
    const stranger: SenderFamiliarity = { sentCount: 0, firstSentAt: null, receivedBefore: true, firstReceivedAt: "2026-01-01T00:00:00Z", contactName: null, nameMatches: [], knownDomains: ["partner.example"] };
    const reads = (familiarity: SenderFamiliarity, trust: MessageTrust | null = verified) => ({
      trust: vi.spyOn(mailClient, "messageTrust").mockResolvedValue(trust),
      familiarity: vi.spyOn(mailClient, "senderFamiliarity").mockResolvedValue(familiarity),
    });
    const lookalikeLink = '<p>Please <a href="https://partnr.example/pay">pay the invoice</a>.</p>';
    const smime = (status: SmimeVerdict["status"]): SmimeVerdict => ({
      kind: "detachedSigned", status,
      certificate: { subject: "CN=Ada Lovelace", issuer: "CN=Example CA,O=Example Inc", sanEmails: ["ada@example.com"], notBefore: "2025-01-01T00:00:00Z", notAfter: "2027-06-15T00:00:00Z", sha256Fingerprint: "ab".repeat(32) },
      digestAlgorithm: "SHA-256", signatureAlgorithm: "RSASSA-PKCS1-v1_5",
      signingTime: "2026-08-01T00:00:00Z", verifiedAt: "2026-09-01T00:00:00Z",
    });

    it("updates the reader's warning alongside context-panel feedback without hiding stronger warnings", async () => {
      let patterns: SenderDeliveryPattern[] = [];
      const { familiarity } = reads({ ...stranger, deliveryPatterns: [] }, { ...verified, replyTo: "person@customer.example" });
      familiarity.mockImplementation(async () => ({ ...stranger, deliveryPatterns: patterns }));
      vi.spyOn(mailClient, "confirmSenderDelivery").mockImplementation(async () => {
        patterns = [{ id: "feedback", senderEmail: "ada@example.com", replyTo: "person@customer.example", linkOrigins: [], authenticated: true, sourceMessageId: message.id, confirmedAt: new Date(Date.now() - 86_400_000).toISOString() }];
      });
      render(<><MessageCard message={message} isExpanded {...stableProps} subject="Hello" /><TrustSection message={message} subject="Hello" bulk={false} /></>);
      fireEvent.click(await screen.findByRole("button", { name: /^Be careful: Replies go elsewhere/ }));
      // The side panel leaves the warning to the reader until it is confirmed.
      expect(screen.queryByRole("region", { name: "Sender checks" })).not.toBeInTheDocument();
      const card = screen.getByRole("group", { name: "Sender details: Be careful" });
      expect(card).toHaveTextContent("Trust will apply to this sending address and its current link destinations for this mail account for a year. Includes replies to person@customer.example.");
      fireEvent.click(within(card).getByRole("button", { name: "Trust This Address for This Account" }));
      expect(await screen.findByRole("region", { name: "Sender checks" })).toHaveTextContent("You confirmed this email is legitimate");
      await waitFor(() => expect(screen.queryByRole("button", { name: /^Be careful:/ })).not.toBeInTheDocument());
      expect(screen.queryByRole("button", { name: "Known sender. Show sender details" })).not.toBeInTheDocument();
    });

    it("renders the sender checks' details and feedback side by side without duplicate React keys", async () => {
      const error = vi.spyOn(console, "error").mockImplementation(() => {});
      let patterns: SenderDeliveryPattern[] = [];
      const { familiarity } = reads({ ...stranger, deliveryPatterns: [] }, { ...verified, replyTo: "person@customer.example" });
      familiarity.mockImplementation(async () => ({ ...stranger, deliveryPatterns: patterns }));
      vi.spyOn(mailClient, "confirmSenderDelivery").mockImplementation(async () => {
        patterns = [{ id: "feedback", senderEmail: "ada@example.com", replyTo: "person@customer.example", linkOrigins: [], authenticated: true, sourceMessageId: message.id, confirmedAt: new Date(Date.now() - 86_400_000).toISOString() }];
      });
      render(<><MessageCard message={message} isExpanded {...stableProps} subject="Hello" /><TrustSection message={message} subject="Hello" bulk={false} /></>);
      fireEvent.click(await screen.findByRole("button", { name: /^Be careful: Replies go elsewhere/ }));
      fireEvent.click(within(screen.getByRole("group", { name: "Sender details: Be careful" })).getByRole("button", { name: "Trust This Address for This Account" }));
      expect(await screen.findByRole("region", { name: "Sender checks" })).toHaveTextContent("You confirmed this email is legitimate");
      expect(error.mock.calls.filter((call) => String(call[0]).includes("two children with the same key"))).toEqual([]);
    });

    it("refreshes confirmations and forgetting from another device and removes its sync listener", async () => {
      Object.defineProperty(window, "__TAURI_INTERNALS__", { configurable: true, value: {} });
      const stop = vi.fn(); vi.mocked(listen).mockResolvedValue(stop);
      const { familiarity } = reads({ ...stranger, deliveryPatterns: [] }, { ...verified, replyTo: "person@customer.example" });
      const { unmount } = render(<><MessageCard message={message} isExpanded {...stableProps} subject="Hello" /><TrustSection message={message} subject="Hello" bulk={false} /></>);
      try {
        await screen.findByRole("button", { name: /^Be careful: Replies go elsewhere/ });
        await waitFor(() => expect(listen).toHaveBeenCalledWith("replicated-sync-status", expect.any(Function)));
        const refresh = vi.mocked(listen).mock.calls.at(-1)![1] as () => void;
        familiarity.mockResolvedValue({ ...stranger, deliveryPatterns: [{ id: "feedback", senderEmail: "ada@example.com", replyTo: "person@customer.example", linkOrigins: [], authenticated: true, sourceMessageId: message.id, confirmedAt: new Date(Date.now() - 86_400_000).toISOString() }] });
        await act(async () => { refresh(); });
        await screen.findByRole("button", { name: "Forget Confirmation" });
        familiarity.mockResolvedValue({ ...stranger, deliveryPatterns: [] });
        await act(async () => { refresh(); });
        await screen.findByRole("button", { name: /^Be careful: Replies go elsewhere/ });
        expect(screen.queryByRole("button", { name: "Forget Confirmation" })).not.toBeInTheDocument();
        unmount(); expect(stop).toHaveBeenCalled();
      } finally {
        delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
      }
    });

    it("shows a quiet shield for a known sender that opens the same details as the Trust section", async () => {
      reads({ ...stranger, sentCount: 3, firstSentAt: "2025-02-10T00:00:00Z" });
      render(<MessageCard message={message} isExpanded {...stableProps} subject="Hello" />);
      const shield = await screen.findByRole("button", { name: "Known sender. Show sender details" });
      expect(shield).toHaveClass("message-trust-known");
      expect(shield).toHaveTextContent("");
      expect(screen.queryByRole("note", { name: "Be careful" })).not.toBeInTheDocument();

      fireEvent.mouseEnter(shield.parentElement!);
      const card = screen.getByRole("group", { name: "Sender details: Known sender" });
      expect(card).toHaveTextContent("You've written to Ada 3 times");
      fireEvent.click(within(card).getByRole("button", { name: /^Details/ }));
      expect(within(card).getByText("Sender verified")).toBeVisible();
    });

    it("shows a quiet S/MIME badge beside the sender only for a trusted signature, opening the certificate", async () => {
      reads(stranger, { ...verified, smime: smime("trusted") });
      render(<MessageCard message={message} isExpanded {...stableProps} subject="Hello" />);
      const badge = await screen.findByRole("button", { name: "S/MIME verified. View certificate" });
      expect(badge).toHaveClass("message-trust-known", "message-trust-verified");
      expect(badge.querySelector(".lucide-badge-check")).not.toBeNull();
      expect(screen.queryByRole("button", { name: /not checked|not opened/ })).not.toBeInTheDocument();
      // A stranger with a DMARC pass alone earns no known shield; the S/MIME badge stands on its own.
      expect(screen.queryByRole("button", { name: "Known sender. Show sender details" })).not.toBeInTheDocument();
      fireEvent.click(badge);
      expect(await screen.findByRole("dialog", { name: "Signing Certificate" })).toBeVisible();
    });

    it("shows no S/MIME badge when the certificate has expired", async () => {
      reads(stranger, { ...verified, smime: smime("expired") });
      render(<MessageCard message={message} isExpanded {...stableProps} subject="Hello" />);
      expect(await screen.findByRole("button", { name: /^Be careful: Expired certificate/ })).toBeInTheDocument();
      expect(screen.queryByRole("button", { name: "S/MIME verified. View certificate" })).not.toBeInTheDocument();
      // The warning stays on the careful badge; no award badge softens it.
      expect(screen.queryByRole("button", { name: /not checked|not opened/ })).not.toBeInTheDocument();
      expect(screen.queryByRole("dialog", { name: "Signing Certificate" })).not.toBeInTheDocument();
    });

    it("shows a compact award badge for a detected S/MIME signature that has not been checked, without implying trust", async () => {
      const check = vi.spyOn(mailClient, "checkMessageTrust");
      // The verdict native payload detection returns before any check runs:
      // kind from the root part, no certificate, nothing verified.
      const unchecked: SmimeVerdict = { ...smime("notChecked"), certificate: null, verifiedAt: null, signingTime: null };
      reads(stranger, { ...verified, authentication: null, smime: unchecked });
      render(<MessageCard message={message} isExpanded {...stableProps} subject="Hello" />);
      const badge = await screen.findByRole("button", { name: "S/MIME signed, not checked. Show sender details" });
      expect(badge).toHaveClass("message-trust-smime");
      expect(badge).not.toHaveClass("message-trust-known", "message-trust-careful");
      expect(badge.querySelector(".lucide-award")).not.toBeNull();
      expect(screen.queryByRole("button", { name: "S/MIME verified. View certificate" })).not.toBeInTheDocument();
      expect(screen.queryByRole("button", { name: "Known sender. Show sender details" })).not.toBeInTheDocument();
      // Detection alone spends no explicit check; only the button in the details does.
      expect(check).not.toHaveBeenCalled();

      fireEvent.click(badge);
      const card = screen.getByRole("group", { name: "Sender details: S/MIME not checked" });
      expect(card).toHaveTextContent("ThreeStrands has not checked this S/MIME signature yet");
      expect(within(card).getByRole("button", { name: "Check Sender Signatures" })).toBeInTheDocument();
      expect(check).not.toHaveBeenCalled();
    });

    it.each([
      [{ ...smime("trustUnavailable") }, "S/MIME signed, certificate not checked. Show sender details"] as [SmimeVerdict, string],
      [{ ...smime("unsupportedEncrypted"), kind: "encrypted" as const, certificate: null }, "Encrypted with S/MIME, not opened. Show sender details"] as [SmimeVerdict, string],
    ])("names only the detection on the neutral badge for %s, never verification", async (verdict, name) => {
      reads(stranger, { ...verified, authentication: null, smime: verdict });
      render(<MessageCard message={message} isExpanded {...stableProps} subject="Hello" />);
      const badge = await screen.findByRole("button", { name });
      expect(badge).toHaveClass("message-trust-smime");
      expect(badge).not.toHaveClass("message-trust-known", "message-trust-careful");
      expect(screen.queryByRole("button", { name: "S/MIME verified. View certificate" })).not.toBeInTheDocument();
      expect(screen.queryByRole("button", { name: "Known sender. Show sender details" })).not.toBeInTheDocument();
    });

    it("shows no award badge for a message with no S/MIME detection", async () => {
      const { familiarity } = reads(stranger, { ...verified, smime: null });
      render(<MessageCard message={message} isExpanded {...stableProps} subject="Hello" />);
      await waitFor(() => expect(familiarity).toHaveBeenCalled());
      await act(async () => {});
      expect(screen.queryByRole("button", { name: /S\/MIME/ })).not.toBeInTheDocument();
    });

    it("heads the message with a strong warning when the S/MIME signature is invalid", async () => {
      reads(stranger, { ...verified, smime: smime("invalidSignature") });
      render(<MessageCard message={message} isExpanded {...stableProps} subject="Hello" />);
      const banner = await screen.findByRole("note", { name: "Be careful" });
      expect(banner).toHaveTextContent("S/MIME signature invalid");
      expect(banner).toHaveTextContent("The S/MIME signature on this message didn't verify");
      expect(screen.queryByRole("button", { name: "S/MIME verified. View certificate" })).not.toBeInTheDocument();
    });

    it("names the first warning beside the sender and puts strong warnings above the body", async () => {
      reads(stranger);
      const onShowLink = vi.fn();
      render(<MessageCard message={{ ...message, bodyHtml: lookalikeLink }} isExpanded {...stableProps} subject="COMPLETE REVlEW" onShowLink={onShowLink} />);
      const badge = await screen.findByRole("button", { name: /^Be careful: Subject uses look-alike letters · 1 more/ });
      expect(badge).toHaveClass("message-trust-careful");
      // The banner says it in words, so the badge doesn't repeat it.
      expect(badge).toHaveTextContent("");

      // Only the look-alike link is strong enough for the body; the subject trick stays on the badge.
      const banner = screen.getByRole("note", { name: "Be careful" });
      expect(banner).toHaveTextContent("Link looks like partner.example");
      expect(banner).not.toHaveTextContent("Subject");
      fireEvent.click(within(banner).getByRole("button", { name: "Show link" }));
      expect(onShowLink).toHaveBeenCalledWith("m1", { href: "https://partnr.example/pay", text: "pay the invoice" });
    });

    it("still names a weaker warning beside the sender when nothing is strong enough for the banner", async () => {
      reads(stranger);
      render(<MessageCard message={message} isExpanded {...stableProps} subject="COMPLETE REVlEW" />);
      const badge = await screen.findByRole("button", { name: /^Be careful: Subject uses look-alike letters/ });
      expect(badge).toHaveTextContent("Subject uses look-alike letters");
      expect(screen.queryByRole("note", { name: "Be careful" })).not.toBeInTheDocument();
    });

    it("shows a name that doesn't match the sender in the banner and trusts the exact delivery from it", async () => {
      let patterns: SenderDeliveryPattern[] = [];
      const unmatched = { ...message, sender: "SendGrid <noreply@mailer.example>", bodyHtml: '<p><a href="http://url1106.mailer.example/ls/click?upn=1">Confirm My Industry</a></p>' };
      const trust = { ...verified, fromDomain: "mailer.example" };
      const familiarity = { ...stranger, receivedBefore: false, firstReceivedAt: null };
      reads({ ...familiarity, deliveryPatterns: [] }, trust).familiarity.mockImplementation(async () => ({ ...familiarity, deliveryPatterns: patterns }));
      const confirm = vi.spyOn(mailClient, "confirmSenderDelivery").mockImplementation(async () => {
        patterns = [{ id: "feedback", senderEmail: "noreply@mailer.example", replyTo: null, linkOrigins: ["http://url1106.mailer.example"], authenticated: true, sourceMessageId: message.id, confirmedAt: new Date(Date.now() - 86_400_000).toISOString() }];
      });
      render(<MessageCard message={unmatched} isExpanded {...stableProps} subject="Hello" />);
      const banner = await screen.findByRole("note", { name: "Be careful" });
      expect(banner).toHaveTextContent("Name doesn't match the sender");
      fireEvent.click(within(banner).getByRole("button", { name: "Trust This Sender" }));
      expect(confirm).toHaveBeenCalledWith("m1", ["http://url1106.mailer.example"]);
      await waitFor(() => expect(screen.queryByRole("note", { name: "Be careful" })).not.toBeInTheDocument());
    });

    it.each([
      ["another domain", ["ada@engines.example"]],
      ["the same domain", ["ada@example.com", "a.lovelace@example.com"]],
    ])("compares addresses from %s and trusts the exact delivery from the banner", async (_scenario, previous) => {
      let patterns: SenderDeliveryPattern[] = [];
      const borrowed = { ...message, sender: "Ada Lovelace <hello@example.com>" };
      const { familiarity } = reads({ ...stranger, nameMatches: previous, deliveryPatterns: [] });
      familiarity.mockImplementation(async () => ({ ...stranger, nameMatches: previous, deliveryPatterns: patterns }));
      const confirm = vi.spyOn(mailClient, "confirmSenderDelivery").mockImplementation(async () => {
        patterns = [{ id: "feedback", senderEmail: "hello@example.com", replyTo: null, linkOrigins: [], authenticated: true, sourceMessageId: message.id, confirmedAt: new Date(Date.now() - 86_400_000).toISOString() }];
      });
      render(<MessageCard message={borrowed} isExpanded {...stableProps} subject="Hello" />);
      const banner = await screen.findByRole("note", { name: "Be careful" });
      expect(banner).toHaveTextContent("Familiar name, different email address");
      expect(within(banner).getByText("Ada Lovelace")).toBeVisible();
      const sending = within(banner).getByText("Sending address");
      const seen = within(banner).getByText("Previously seen");
      expect(sending.nextElementSibling).toHaveTextContent("hello@example.com");
      expect(seen.nextElementSibling).toHaveTextContent(previous.join(", "));
      const trustButton = within(banner).getByRole("button", { name: "Trust This Sender" });
      expect(trustButton).toHaveClass("btn");
      expect(trustButton).toHaveAccessibleDescription("Trust will apply to this sending address and its current link destinations for this mail account for a year. Authentication failures and suspicious links still warn.");
      fireEvent.click(trustButton);
      expect(confirm).toHaveBeenCalledWith("m1", []);
      await waitFor(() => expect(screen.queryByRole("note", { name: "Be careful" })).not.toBeInTheDocument());
      expect(screen.queryByRole("button", { name: /^Be careful:/ })).not.toBeInTheDocument();
    });

    it.each([true, false])("lets an email without authentication be confirmed and forgotten independently of an earlier confirmation (authenticated: %s)", async (authenticated) => {
      const senderEmail = "notices@signing.example";
      const original: SenderDeliveryPattern = {
        id: "earlier", senderEmail, replyTo: null, linkOrigins: [], authenticated,
        sourceMessageId: "earlier-message", confirmedAt: new Date().toISOString(),
      };
      const current: SenderDeliveryPattern = { ...original, id: "current", sourceMessageId: message.id, authenticated: false };
      let patterns = [original];
      reads(stranger, { ...verified, fromDomain: "signing.example", authentication: null }).familiarity.mockImplementation(async () => ({
        ...stranger, nameMatches: ["ada@engines.example"], deliveryPatterns: patterns,
      }));
      const confirm = vi.spyOn(mailClient, "confirmSenderDelivery").mockImplementation(async () => { patterns = [original, current]; });
      const forget = vi.spyOn(mailClient, "forgetSenderDelivery").mockImplementation(async () => { patterns = [original]; });
      const signed = { ...message, sender: `Ada Lovelace <${senderEmail}>` };
      render(<><MessageCard message={signed} isExpanded {...stableProps} subject="Please sign" /><TrustSection message={signed} subject="Please sign" bulk={false} /></>);

      const banner = await screen.findByRole("note", { name: "Be careful" });
      expect(banner).toHaveTextContent("Familiar name, different email address");
      const confirmButton = within(banner).getByRole("button", { name: "Confirm This Email" });
      expect(confirmButton).toHaveAccessibleDescription(expect.stringContaining("this email only"));
      expect(within(banner).queryByRole("button", { name: "Forget Confirmation" })).not.toBeInTheDocument();
      fireEvent.click(confirmButton);
      expect(confirm).toHaveBeenCalledWith(message.id, []);

      const checks = await screen.findByRole("region", { name: "Sender checks" });
      expect(checks).toHaveTextContent("You confirmed this email is legitimate");
      expect(screen.queryByRole("note", { name: "Be careful" })).not.toBeInTheDocument();
      const forgetButton = within(checks).getByRole("button", { name: "Forget Confirmation" });
      expect(forgetButton).toHaveClass("btn", "btn-sm");
      fireEvent.click(forgetButton);
      expect(forget).toHaveBeenCalledWith(current.id);
      expect(await within(await screen.findByRole("note", { name: "Be careful" })).findByRole("button", { name: "Confirm This Email" })).toBeEnabled();
    });

    it("offers Mark Spam first in the banner's actions, for the conversation shown, whether or not the warning can be confirmed", async () => {
      const onMarkSpam = vi.fn();
      reads({ ...stranger, deliveryPatterns: [] });
      const { unmount } = render(<MessageCard message={{ ...message, threadId: "t9", bodyHtml: lookalikeLink }} isExpanded {...stableProps} subject="Invoice" onMarkSpam={onMarkSpam} />);
      let banner = await screen.findByRole("note", { name: "Be careful" });
      fireEvent.click(within(banner).getByRole("button", { name: "Mark Spam" }));
      expect(onMarkSpam).toHaveBeenCalledExactlyOnceWith("t9");
      unmount();
      reads({ ...stranger, nameMatches: ["ada@engines.example"], deliveryPatterns: [] });
      render(<MessageCard message={{ ...message, sender: "Ada Lovelace <hello@example.com>" }} isExpanded {...stableProps} subject="Hello" onMarkSpam={onMarkSpam} />);
      banner = await screen.findByRole("note", { name: "Be careful" });
      const buttons = within(banner).getAllByRole("button").map((button) => button.textContent);
      expect(buttons).toEqual(["Mark Spam", "Trust This Sender"]);
    });

    it("offers Not spam in place of Mark Spam in the banner when the conversation is in Spam", async () => {
      const onMarkSpam = vi.fn();
      const onNotSpam = vi.fn();
      reads({ ...stranger, deliveryPatterns: [] });
      render(<MessageCard message={{ ...message, threadId: "t9", bodyHtml: lookalikeLink }} isExpanded {...stableProps} subject="Invoice" inSpam onMarkSpam={onMarkSpam} onNotSpam={onNotSpam} />);
      const banner = await screen.findByRole("note", { name: "Be careful" });
      expect(within(banner).queryByRole("button", { name: "Mark Spam" })).not.toBeInTheDocument();
      fireEvent.click(within(banner).getByRole("button", { name: "Not spam" }));
      expect(onNotSpam).toHaveBeenCalledExactlyOnceWith("t9");
      expect(onMarkSpam).not.toHaveBeenCalled();
    });

    it("shows no Mark Spam in the banner without a handler", async () => {
      reads({ ...stranger, deliveryPatterns: [] });
      render(<MessageCard message={{ ...message, bodyHtml: lookalikeLink }} isExpanded {...stableProps} subject="Invoice" />);
      const banner = await screen.findByRole("note", { name: "Be careful" });
      expect(within(banner).queryByRole("button", { name: "Mark Spam" })).not.toBeInTheDocument();
    });

    it("offers no confirmation in the banner for warnings it would not clear", async () => {
      reads({ ...stranger, deliveryPatterns: [] });
      render(<MessageCard message={{ ...message, bodyHtml: lookalikeLink }} isExpanded {...stableProps} subject="Invoice" />);
      const banner = await screen.findByRole("note", { name: "Be careful" });
      expect(within(banner).queryByRole("button", { name: "Trust This Sender" })).not.toBeInTheDocument();
    });

    it("keeps the details open on click until clicked again or Escape, and shows a link from them", async () => {
      reads(stranger);
      const onShowLink = vi.fn();
      render(<MessageCard message={{ ...message, bodyHtml: lookalikeLink }} isExpanded {...stableProps} subject="Invoice" onShowLink={onShowLink} />);
      const badge = await screen.findByRole("button", { name: /^Be careful: Link looks like partner\.example/ });
      fireEvent.click(badge);
      expect(badge).toHaveAttribute("aria-expanded", "true");
      vi.useFakeTimers({ shouldAdvanceTime: true });
      fireEvent.mouseLeave(badge.parentElement!);
      await advanceFakeClock(200);
      expect(screen.getByRole("group", { name: "Sender details: Be careful" })).toBeInTheDocument();

      fireEvent.keyDown(badge, { key: "Escape" });
      expect(screen.queryByRole("group", { name: "Sender details: Be careful" })).not.toBeInTheDocument();
      expect(badge).toHaveAttribute("aria-expanded", "false");

      fireEvent.click(badge);
      const card = screen.getByRole("group", { name: "Sender details: Be careful" });
      fireEvent.click(within(card).getByRole("button", { name: "Show link" }));
      expect(onShowLink).toHaveBeenCalledWith("m1", { href: "https://partnr.example/pay", text: "pay the invoice" });
      expect(screen.queryByRole("group", { name: "Sender details: Be careful" })).not.toBeInTheDocument();
    });

    it("shows feedback failures in the warning's details, permits retry, and never claims an unsuccessful save worked", async () => {
      reads({ ...stranger, deliveryPatterns: [] }, { ...verified, replyTo: "person@customer.example" });
      let fail!: (reason: Error) => void;
      vi.spyOn(mailClient, "confirmSenderDelivery").mockImplementation(() => new Promise<void>((_resolve, reject) => { fail = reject; }));
      render(<MessageCard message={message} isExpanded {...stableProps} subject="Hello" />);
      fireEvent.click(await screen.findByRole("button", { name: /^Be careful: Replies go elsewhere/ }));
      const card = screen.getByRole("group", { name: "Sender details: Be careful" });
      fireEvent.click(within(card).getByRole("button", { name: "Trust This Address for This Account" }));
      expect(within(card).getByRole("button", { name: "Saving…" })).toBeDisabled();
      await act(async () => { fail(new Error("Database is locked")); });
      expect(await within(card).findByRole("alert")).toHaveTextContent("Database is locked");
      expect(within(card).getByRole("button", { name: "Trust This Address for This Account" })).toBeEnabled();
      expect(screen.queryByText("You confirmed this email is legitimate")).not.toBeInTheDocument();
    });

    it("folds the sender checks under Details in the warning's details", async () => {
      reads(stranger);
      render(<MessageCard message={{ ...message, bodyHtml: lookalikeLink }} isExpanded {...stableProps} subject="Invoice" />);
      fireEvent.click(await screen.findByRole("button", { name: /^Be careful: Link looks like partner\.example/ }));
      const card = screen.getByRole("group", { name: "Sender details: Be careful" });
      const toggle = within(card).getByRole("button", { name: /^Details/ });
      expect(toggle).toHaveAttribute("aria-expanded", "false");
      expect(toggle).toHaveTextContent("Sender checks · 1 site");
      expect(within(card).queryByText("Sender verified")).not.toBeVisible();
      fireEvent.click(toggle);
      expect(within(card).getByText("Sender verified")).toBeVisible();
      // A link warning has nothing to confirm without a requester to remember.
      expect(within(card).queryByRole("button", { name: "Trust This Address for This Account" })).not.toBeInTheDocument();
    });

    it("does not warn about links in the quoted history the reader folds away", async () => {
      const signature = 'Ada Lovelace<br>Partnerships, Example Co<br><a href="https://scan.relay.example/r?u=partner.example">partner.example</a>';
      const reply: Message = { ...message, bodyHtml: `Fixed now.<br><br>${signature}<br><br>On Mon, Jane Doe wrote:<blockquote>Is the feed fixed? <a href="https://scan.relay.example/r?u=feed.example">feed.example</a></blockquote>` };
      const earlier = (bodyHtml: string): Message => ({ ...message, id: "m0", sender: "Jane Doe <jane@partner.example>", bodyHtml, bodyText: "" });
      // The thread showed Ada's signature before, so the reader folds it with the quote.
      const folded = earlier(`<p>Can you check the feed?</p><p>${signature}</p>`);
      const { trust } = reads(stranger);
      render(<MessageCard message={reply} isExpanded {...stableProps} index={1} threadText={threadTextIndex([folded, reply])} subject="Feed" />);
      await waitFor(() => expect(trust).toHaveBeenCalled());
      await act(async () => {});
      expect(screen.queryByRole("button", { name: /Show sender details$/ })).not.toBeInTheDocument();
      cleanup();

      const plain = earlier("<p>Can you check the feed?</p>");
      render(<MessageCard message={reply} isExpanded {...stableProps} index={1} threadText={threadTextIndex([plain, reply])} subject="Feed" />);
      fireEvent.click(await screen.findByRole("button", { name: /^Be careful:/ }));
      const card = screen.getByRole("group", { name: "Sender details: Be careful" });
      expect(card).toHaveTextContent("Shows partner.example, opens relay.example");
      expect(card).not.toHaveTextContent("feed.example");
    });

    it("still reads the headers when the sender's history cannot be read", async () => {
      vi.spyOn(mailClient, "messageTrust").mockResolvedValue({ ...verified, replyTo: "desk@elsewhere.example" });
      vi.spyOn(mailClient, "senderFamiliarity").mockRejectedValue(new Error("locked"));
      render(<MessageCard message={message} isExpanded {...stableProps} subject="Hello" />);
      expect(await screen.findByRole("button", { name: /^Be careful: Replies go elsewhere/ })).toBeInTheDocument();
    });

    it("shows nothing for a stranger with nothing to warn about", async () => {
      const { familiarity } = reads(stranger);
      render(<MessageCard message={message} isExpanded {...stableProps} subject="Hello" />);
      await waitFor(() => expect(familiarity).toHaveBeenCalled());
      await act(async () => {});
      expect(screen.queryByRole("button", { name: /Show sender details$/ })).not.toBeInTheDocument();
      expect(screen.queryByRole("note")).not.toBeInTheDocument();
    });

    it("shows a cached signature from another connected account without automatic checks", async () => {
      const { trust, familiarity } = reads(stranger);
      const cached = vi.spyOn(mailClient, "cachedMessageTrust").mockResolvedValue({ ...verified, smime: smime("notChecked") });
      render(<MessageCard message={{ ...message, sender: "Me <ME@example.com>" }} isExpanded {...stableProps} subject="Hello" accounts={[{ email: "me@example.com" } as Account]} />);
      expect(await screen.findByRole("button", { name: /S\/MIME signed, not checked/ })).toBeInTheDocument();
      expect(cached).toHaveBeenCalledWith(message.id);
      expect(trust).not.toHaveBeenCalled();
      expect(familiarity).not.toHaveBeenCalled();
    });

    it("judges only expanded messages from someone else in a conversation", () => {
      const { trust } = reads(stranger);
      const { rerender } = render(<MessageCard message={message} isExpanded={false} {...stableProps} subject="Hello" />);
      rerender(<MessageCard message={message} isExpanded {...stableProps} />);
      rerender(<MessageCard message={{ ...message, sender: "Me <ME@example.com>" }} isExpanded {...stableProps} subject="Hello" accounts={[{ email: "me@example.com" } as Account]} />);
      expect(trust).not.toHaveBeenCalled();
    });

    it("leaves a warning to the reader and reads the message once for it and the Trust section", async () => {
      const { trust, familiarity } = reads(stranger);
      const suspect = { ...message, bodyHtml: lookalikeLink };
      render(<>
        <MessageCard message={suspect} isExpanded {...stableProps} subject="Invoice" />
        <TrustSection message={suspect} subject="Invoice" bulk={false} />
      </>);
      await screen.findByRole("button", { name: /^Be careful: Link looks like partner\.example/ });
      expect(screen.queryByRole("region", { name: /^(Be careful|Sender checks)$/ })).not.toBeInTheDocument();
      expect(trust).toHaveBeenCalledTimes(1);
      expect(familiarity).toHaveBeenCalledTimes(1);
    });
  });

  describe("placeHoverCard", () => {
    const viewport = { width: 1000, height: 800 };
    const card = { width: 300, height: 120 };

    it("opens below the name, aligned to its left edge", () => {
      expect(placeHoverCard({ top: 100, bottom: 120, left: 200 }, card, viewport)).toEqual({ top: 128, left: 200 });
    });

    it("moves left to stay inside the window instead of running under the next pane", () => {
      expect(placeHoverCard({ top: 100, bottom: 120, left: 900 }, card, viewport)).toEqual({ top: 128, left: 692 });
      expect(placeHoverCard({ top: 100, bottom: 120, left: 0 }, card, viewport).left).toBe(8);
    });

    it("opens above the name near the bottom of the window", () => {
      expect(placeHoverCard({ top: 740, bottom: 760, left: 200 }, card, viewport)).toEqual({ top: 612, left: 200 });
    });
  });
});
