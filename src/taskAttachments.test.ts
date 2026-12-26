import { describe, expect, it } from "vitest";
import type { MessageAttachment, ThreadDetail } from "./domain";
import {
  MAX_TASK_ADDITION_FILES,
  MAX_TASK_ATTACHMENT_BYTES,
  TASK_ATTACHMENTS_CHANGED,
  threadTaskAttachments,
} from "./taskAttachments";

const attachment = (id: string, overrides: Partial<MessageAttachment> = {}): MessageAttachment => ({
  id, filename: `${id}.pdf`, mimeType: "application/pdf", size: 10, ...overrides,
});

const thread = (messages: ThreadDetail["messages"]): ThreadDetail => ({
  thread: { id: "t1" } as ThreadDetail["thread"],
  messages,
});

const message = (id: string, attachments: MessageAttachment[]) => ({
  id, threadId: "t1", sender: "a@example.com", recipients: [], sentAt: "2026-10-01T10:00:00Z",
  bodyHtml: "", bodyText: "", unread: false, attachments,
});

describe("threadTaskAttachments", () => {
  it("exports the shared limits and change event", () => {
    expect(MAX_TASK_ATTACHMENT_BYTES).toBe(20 * 1024 * 1024);
    expect(MAX_TASK_ADDITION_FILES).toBe(20);
    expect(TASK_ATTACHMENTS_CHANGED).toBe("threestrands:task-attachments-changed");
  });

  it("splits the source message's files from earlier messages', newest first", () => {
    const detail = thread([
      message("m1", [attachment("old")]),
      message("m2", [attachment("mid")]),
      message("m3", [attachment("new")]),
    ]);
    const { primary, earlier } = threadTaskAttachments(detail, "m2");
    expect(primary.map((candidate) => [candidate.messageId, candidate.attachment.id])).toEqual([["m2", "mid"]]);
    expect(earlier.map((candidate) => candidate.attachment.id)).toEqual(["new", "old"]);
  });

  it("falls back to the latest message when no source is named", () => {
    const detail = thread([
      message("m1", [attachment("old")]),
      message("m2", [attachment("new")]),
    ]);
    expect(threadTaskAttachments(detail).primary.map((candidate) => candidate.attachment.id)).toEqual(["new"]);
    expect(threadTaskAttachments(detail, null).earlier.map((candidate) => candidate.attachment.id)).toEqual(["old"]);
    expect(threadTaskAttachments(detail, "missing").primary.map((candidate) => candidate.messageId)).toEqual(["m2"]);
  });

  it("leaves inline cid: attachments out everywhere", () => {
    const detail = thread([
      message("m1", [attachment("logo", { inline: true }), attachment("deck")]),
      message("m2", [attachment("photo", { inline: true })]),
    ]);
    const { primary, earlier } = threadTaskAttachments(detail, "m1");
    expect(primary.map((candidate) => candidate.attachment.id)).toEqual(["deck"]);
    expect(earlier).toEqual([]);
  });

  it("tags only files within the size limit as fitting", () => {
    const detail = thread([message("m1", [
      attachment("exact", { size: MAX_TASK_ATTACHMENT_BYTES }),
      attachment("over", { size: MAX_TASK_ATTACHMENT_BYTES + 1 }),
    ])]);
    const { primary } = threadTaskAttachments(detail);
    expect(primary.map((candidate) => candidate.fits)).toEqual([true, false]);
  });

  it("returns nothing for a conversation with no messages", () => {
    expect(threadTaskAttachments(thread([]))).toEqual({ primary: [], earlier: [] });
  });
});
