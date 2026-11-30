import { describe, expect, it } from "vitest";
import type { OutboxItem } from "./correspondence";
import { mailClient } from "./data/client";
import { messagesWithQueuedReplies } from "./queuedReplies";

describe("messagesWithQueuedReplies", () => {
  it("adds a queued reply to its conversation and drops it once the provider copy is present", async () => {
    const detail = await mailClient.getThread("welcome");
    const source = detail.messages.at(-1)!;
    const queued: OutboxItem = {
      id: "queued-reply",
      state: "undo_pending",
      deadline: Date.now() + 10_000,
      error: null,
      draft: {
        id: "reply-draft",
        revision: 2,
        account: "demo@example.com",
        mode: "reply",
        sourceId: source.id,
        threadId: detail.thread.providerThreadId,
        replyId: "source@example.com",
        references: [],
        to: '"Doe, Jane" <jane@example.com>, brian@example.com',
        cc: "team@example.com",
        bcc: "",
        subject: detail.thread.subject,
        body: "Immediate reply",
        bodyHtml: "<p>Immediate reply</p>",
        attachments: [{
          id: "inline-1",
          name: "image.png",
          mime: "image/png",
          size: 4,
          ready: true,
          messageId: null,
          providerId: null,
          inline: true,
          contentId: "inline-1@threestrands.local",
        }],
        updatedAt: Date.now(),
      },
    };

    const optimistic = messagesWithQueuedReplies(detail, [queued]);
    expect(optimistic).toHaveLength(detail.messages.length + 1);
    expect(optimistic.at(-1)).toMatchObject({
      id: "outbox-queued-reply",
      bodyText: "Immediate reply",
      recipients: ['"Doe, Jane" <jane@example.com>', "brian@example.com", "team@example.com"],
      attachments: [{
        id: "inline-1",
        filename: "image.png",
        mimeType: "image/png",
        inline: true,
        contentId: "inline-1@threestrands.local",
      }],
    });

    const followUp: OutboxItem = {
      ...queued, id: "follow-up", draft: { ...queued.draft, id: "follow-up-draft", sourceId: "outbox-queued-reply" },
    };
    expect(messagesWithQueuedReplies(detail, [{ ...queued, state: "sent" }, followUp]).map((m) => m.id))
      .toContain("outbox-follow-up");
    expect(messagesWithQueuedReplies(detail, [{ ...followUp, draft: { ...followUp.draft, account: "other@example.com" } }]))
      .toEqual(detail.messages);

    const providerDetail = {
      ...detail,
      messages: [...detail.messages, {
        ...optimistic.at(-1)!,
        id: "gmail-sent-reply",
        sentAt: new Date().toISOString(),
      }],
    };
    const pendingProviderDetail = {
      ...providerDetail,
      messages: providerDetail.messages.map((message) => message.id === "gmail-sent-reply"
        ? { ...message, bodyPending: true, bodyText: "", bodyHtml: "" }
        : message),
    };
    expect(messagesWithQueuedReplies(pendingProviderDetail, [{ ...queued, state: "sent" }]).at(-1)?.id)
      .toBe("outbox-queued-reply");
    expect(messagesWithQueuedReplies(providerDetail, [{ ...queued, state: "sent" }]))
      .toHaveLength(providerDetail.messages.length);
    expect(messagesWithQueuedReplies(providerDetail, [{ ...queued, state: "sent", providerId: "gmail-sent-reply" }]))
      .toHaveLength(providerDetail.messages.length);
    expect(messagesWithQueuedReplies(detail, [{ ...queued, state: "canceled" }]))
      .toHaveLength(detail.messages.length);
  });

  it("adds a queued forward to its source conversation until the provider copy is present", async () => {
    const detail = await mailClient.getThread("welcome");
    const source = detail.messages.at(-1)!;
    const queued: OutboxItem = {
      id: "queued-forward",
      state: "undo_pending",
      deadline: Date.now() + 10_000,
      error: null,
      draft: {
        id: "forward-draft",
        revision: 1,
        account: "demo@example.com",
        mode: "forward",
        sourceId: source.id,
        threadId: detail.thread.providerThreadId,
        replyId: "source@example.com",
        references: ["source@example.com"],
        to: "colleague@example.com, Me Elsewhere <me@example.org>, ",
        cc: "",
        bcc: "",
        subject: `Fwd: ${detail.thread.subject}`,
        body: "Passing this along",
        bodyHtml: "<p>Passing this along</p>",
        attachments: [],
        updatedAt: Date.now(),
      },
    };

    const optimistic = messagesWithQueuedReplies(detail, [queued]);
    expect(optimistic).toHaveLength(detail.messages.length + 1);
    expect(optimistic.at(-1)).toMatchObject({
      id: "outbox-queued-forward",
      bodyText: "Passing this along",
      recipients: ["colleague@example.com", "Me Elsewhere <me@example.org>"],
    });

    const providerDetail = {
      ...detail,
      messages: [...detail.messages, { ...optimistic.at(-1)!, id: "gmail-sent-forward" }],
    };
    expect(messagesWithQueuedReplies(providerDetail, [{ ...queued, state: "sent", providerId: "gmail-sent-forward" }]))
      .toHaveLength(providerDetail.messages.length);

    // A source without a Message-ID forwards as a new conversation, so its copy stays out of this one.
    expect(messagesWithQueuedReplies(detail, [{ ...queued, draft: { ...queued.draft, replyId: null, threadId: null, references: [] } }]))
      .toHaveLength(detail.messages.length);
  });

  it("lists a queued reply only while it can still send: undo pending, then canceled, then failed", async () => {
    const detail = await mailClient.getThread("welcome");
    const source = detail.messages.at(-1)!;
    const queued: OutboxItem = {
      id: "queued-reply",
      state: "undo_pending",
      deadline: Date.now() + 10_000,
      error: null,
      draft: {
        id: "reply-draft", revision: 1, account: "demo@example.com", mode: "reply", sourceId: source.id,
        threadId: detail.thread.providerThreadId, replyId: "source@example.com", references: [],
        to: "jane@example.com", cc: "", bcc: "", subject: detail.thread.subject, body: "Reply",
        bodyHtml: "<p>Reply</p>", attachments: [], updatedAt: Date.now(),
      },
    };

    expect(messagesWithQueuedReplies(detail, [queued]).map((message) => message.id)).toContain("outbox-queued-reply");
    // Undo cancels the send, and the reply leaves the conversation.
    expect(messagesWithQueuedReplies(detail, [{ ...queued, state: "canceled" }])).toEqual(detail.messages);
    // A failed send is not shown as if it had gone out.
    expect(messagesWithQueuedReplies(detail, [{ ...queued, state: "failed", error: "Connection lost" }])).toEqual(detail.messages);
  });
});
