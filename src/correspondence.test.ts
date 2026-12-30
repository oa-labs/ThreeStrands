import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));

import { invoke } from "@tauri-apps/api/core";
import { nativeCorrespondence, type CorrespondenceClient, type Draft, type ScheduleSelection } from "./correspondence";
import { InvokeTimeoutError } from "./invoke";

const draft: Draft = {
  id: "d1", revision: 3, account: "me@example.com", mode: "new",
  sourceId: null, threadId: null, replyId: null, references: [],
  to: "you@example.com", cc: "", bcc: "", subject: "Hi", body: "Hello",
  attachments: [], updatedAt: 1,
};

const selection: ScheduleSelection = { localTime: "2030-01-02T09:00", timeZone: "UTC", offsetSeconds: 0 };
const handoff = {
  handoffId: "h-1", account: "me@example.com", mode: "replyAll" as const, sourceId: "m-1",
  to: "a@example.org", cc: "b@example.org", subject: "Follow-up", body: "Body",
};

type Case = {
  method: keyof CorrespondenceClient;
  command: string;
  args: unknown;
  bounded: boolean;
  call: (client: CorrespondenceClient) => Promise<unknown>;
};

const cases: Case[] = [
  { method: "senderIdentity", command: "sender_identity", args: undefined, bounded: true, call: (c) => c.senderIdentity() },
  { method: "schedulingInfo", command: "scheduling_info", args: undefined, bounded: true, call: (c) => c.schedulingInfo() },
  { method: "scheduleChoices", command: "schedule_choices", args: { localTime: "2030-01-02T09:00", timeZone: "UTC" }, bounded: true, call: (c) => c.scheduleChoices("2030-01-02T09:00", "UTC") },
  { method: "scheduleDraft", command: "schedule_draft", args: { id: "d1", revision: 3, selection }, bounded: false, call: (c) => c.scheduleDraft("d1", 3, selection) },
  { method: "rescheduleSend", command: "reschedule_send", args: { id: "d1", revision: 3, selection }, bounded: false, call: (c) => c.rescheduleSend("d1", 3, selection) },
  { method: "sendScheduledNow", command: "send_scheduled_now", args: { id: "s1", revision: 2 }, bounded: false, call: (c) => c.sendScheduledNow("s1", 2) },
  { method: "listScheduledSummaries", command: "list_scheduled_summaries", args: undefined, bounded: true, call: (c) => c.listScheduledSummaries() },
  { method: "createDraft", command: "create_draft", args: { mode: "reply", sourceId: "m-1", account: "me@example.com" }, bounded: false, call: (c) => c.createDraft("reply", "m-1", "me@example.com") },
  { method: "draftHandoff", command: "draft_handoff", args: { handoff }, bounded: false, call: (c) => c.draftHandoff(handoff) },
  { method: "draftHandoffStatus", command: "draft_handoff_status", args: { handoffId: "h-1" }, bounded: true, call: (c) => c.draftHandoffStatus("h-1") },
  { method: "createDraftFromSent", command: "create_draft_from_sent", args: { sourceId: "m-1", account: "me@example.com" }, bounded: false, call: (c) => c.createDraftFromSent("m-1", "me@example.com") },
  { method: "setDraftAccount", command: "set_draft_account", args: { id: "d1", account: "other@example.com" }, bounded: false, call: (c) => c.setDraftAccount("d1", "other@example.com") },
  { method: "listIdentities", command: "list_identities", args: { account: "me@example.com" }, bounded: true, call: (c) => c.listIdentities("me@example.com") },
  { method: "setDraftFrom", command: "set_draft_from", args: { id: "d1", from: "alias@example.com" }, bounded: false, call: (c) => c.setDraftFrom("d1", "alias@example.com") },
  { method: "saveDraft", command: "save_draft", args: { draft }, bounded: false, call: (c) => c.saveDraft(draft) },
  { method: "listDrafts", command: "list_drafts", args: undefined, bounded: true, call: (c) => c.listDrafts() },
  { method: "listDraftSummaries", command: "list_draft_summaries", args: undefined, bounded: true, call: (c) => c.listDraftSummaries() },
  { method: "getDraft", command: "get_draft", args: { id: "d1" }, bounded: true, call: (c) => c.getDraft("d1") },
  { method: "discardDraft", command: "discard_draft", args: { id: "d1" }, bounded: false, call: (c) => c.discardDraft("d1") },
  { method: "restoreDraft", command: "restore_draft", args: { id: "d1" }, bounded: false, call: (c) => c.restoreDraft("d1") },
  { method: "pushDraft", command: "push_draft", args: { id: "d1" }, bounded: false, call: (c) => c.pushDraft("d1") },
  { method: "resolveDraftConflict", command: "resolve_draft_conflict", args: { id: "d1", keepServer: true }, bounded: false, call: (c) => c.resolveDraftConflict("d1", true) },
  { method: "queueDraft", command: "queue_draft", args: { id: "d1", revision: 3, archiveOnSend: true }, bounded: false, call: (c) => c.queueDraft("d1", 3, true) },
  { method: "listOutbox", command: "list_outbox", args: undefined, bounded: true, call: (c) => c.listOutbox() },
  { method: "listOutboxSummaries", command: "list_outbox_summaries", args: undefined, bounded: true, call: (c) => c.listOutboxSummaries() },
  { method: "getOutboxItem", command: "get_outbox_item", args: { id: "o1" }, bounded: true, call: (c) => c.getOutboxItem("o1") },
  { method: "cancelSend", command: "cancel_send", args: { id: "o1" }, bounded: false, call: (c) => c.cancelSend("o1") },
  { method: "recoverSend", command: "recover_send", args: { id: "o1" }, bounded: false, call: (c) => c.recoverSend("o1") },
  { method: "reconcileSend", command: "reconcile_send", args: { id: "o1" }, bounded: false, call: (c) => c.reconcileSend("o1") },
  { method: "attachFiles", command: "attach_files", args: { id: "d1" }, bounded: false, call: (c) => c.attachFiles("d1") },
  { method: "attachInlineImage", command: "attach_inline_image", args: { id: "d1", name: "pic.png", mime: "image/png", data: "AAAA" }, bounded: false, call: (c) => c.attachInlineImage("d1", "pic.png", "image/png", "AAAA") },
  { method: "readInlineImage", command: "read_inline_image", args: { id: "d1", attachmentId: "a1" }, bounded: true, call: (c) => c.readInlineImage("d1", "a1") },
  { method: "removeAttachment", command: "remove_attachment", args: { id: "d1", attachmentId: "a1" }, bounded: false, call: (c) => c.removeAttachment("d1", "a1") },
  { method: "fetchAttachment", command: "fetch_attachment", args: { id: "d1", attachmentId: "a1" }, bounded: false, call: (c) => c.fetchAttachment("d1", "a1") },
];

describe("nativeCorrespondence commands", () => {
  beforeEach(() => {
    vi.mocked(invoke).mockReset();
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it("covers every CorrespondenceClient method exactly once", () => {
    expect(new Set(cases.map((entry) => entry.method)).size).toBe(cases.length);
    expect(cases.map((entry) => entry.method).sort()).toEqual(Object.keys(nativeCorrespondence).sort());
    expect(new Set(cases.map((entry) => entry.command)).size).toBe(cases.length);
  });

  it.each(cases.map((entry) => [entry.method, entry] as const))("%s invokes its own typed command with exact args and resolves its value", async (_name, entry) => {
    const sentinel = { marker: entry.command };
    vi.mocked(invoke).mockResolvedValueOnce(sentinel);
    const result = await entry.call(nativeCorrespondence);
    expect(result).toBe(sentinel);
    expect(invoke).toHaveBeenCalledTimes(1);
    expect(invoke).toHaveBeenLastCalledWith(entry.command, entry.args);
  });

  it.each(cases.map((entry) => [entry.method, entry] as const))("%s applies its invoke lifecycle policy", async (_name, entry) => {
    vi.useFakeTimers();
    let finish!: (value: unknown) => void;
    vi.mocked(invoke).mockImplementationOnce(() => new Promise((resolve) => { finish = resolve; }));
    const outcome = entry.call(nativeCorrespondence).then(
      (value) => ({ ok: true as const, value }),
      (error: unknown) => ({ ok: false as const, error }),
    );

    await vi.advanceTimersByTimeAsync(30_000);
    if (entry.bounded) {
      const result = await outcome;
      expect(result.ok).toBe(false);
      if (!result.ok) expect(result.error).toBeInstanceOf(InvokeTimeoutError);
    } else {
      await vi.advanceTimersByTimeAsync(60_000);
      let resolved = false;
      void outcome.then(() => { resolved = true; });
      await vi.advanceTimersByTimeAsync(0);
      expect(resolved).toBe(false);
      finish(undefined);
      const result = await outcome;
      expect(result.ok).toBe(true);
    }
  });

  it("createDraft normalizes omitted sourceId and account to null", async () => {
    vi.mocked(invoke).mockResolvedValue(draft);
    await nativeCorrespondence.createDraft("new");
    expect(invoke).toHaveBeenLastCalledWith("create_draft", { mode: "new", sourceId: null, account: null });
  });

  it("queueDraft defaults archiveOnSend to false and setDraftFrom allows null", async () => {
    vi.mocked(invoke).mockResolvedValue({});
    await nativeCorrespondence.queueDraft("d1", 2);
    expect(invoke).toHaveBeenLastCalledWith("queue_draft", { id: "d1", revision: 2, archiveOnSend: false });
    await nativeCorrespondence.setDraftFrom("d1", null);
    expect(invoke).toHaveBeenLastCalledWith("set_draft_from", { id: "d1", from: null });
  });

  it("draftHandoff passes only the eight handoff fields", async () => {
    vi.mocked(invoke).mockResolvedValue({});
    await nativeCorrespondence.draftHandoff({ ...handoff, extra: "ignore me" } as typeof handoff);
    expect(invoke).toHaveBeenLastCalledWith("draft_handoff", { handoff });
  });
});
