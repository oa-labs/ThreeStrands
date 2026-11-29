import { summarizeDraft, summarizeOutbox } from "../correspondence";
import { readDemoSignatures } from "./demoSignatures";
import { defaultSignature } from "../signatures";
import { previewScheduleChoices } from "../scheduleTimes";
import type { CorrespondenceClient, Draft, OutboxItem, ScheduledSendReport, ScheduleSelection } from "../correspondence";
import { plainTextToHtml } from "../richText";
import type { DraftHandoff, OfferedTimeHold, ReleaseOfferedHoldsRequest, SendingIdentity, ThreadDetail } from "../domain";
import { queuedMessage } from "../queuedReplies";
import { parseAddress, splitAddressList } from "../emailAddress";

const key = "threestrands.demoCorrespondence";
const inlineImages = new Map<string, string>();
type Store = { drafts: Draft[]; outbox: OutboxItem[]; summaries?: ScheduledSendReport[]; discarded?: Draft[]; handoffs?: Record<string, string>; holds?: OfferedTimeHold[] };
const previewOwner = "00000000-0000-4000-8000-000000000001";
function read(): Store {
  const saved = localStorage.getItem(key);
  return saved ? JSON.parse(saved) as Store : { drafts: [], outbox: [] };
}
/** Same readable shape the native draft builder writes ("Mon, Oct 5, 2026 at 9:32 AM"). */
function attributionDate(sentAt: string): string {
  const date = new Date(sentAt);
  if (Number.isNaN(date.getTime())) return sentAt;
  const day = date.toLocaleDateString("en-US", { weekday: "short", month: "short", day: "numeric", year: "numeric" });
  const time = date.toLocaleTimeString("en-US", { hour: "numeric", minute: "2-digit" });
  return `${day} at ${time}`;
}
function write(store: Store) { localStorage.setItem(key, JSON.stringify(store)); }
function draft(store: Store, id: string) {
  const result = store.drafts.find((d) => d.id === id);
  if (!result) throw new Error("Draft no longer exists");
  return result;
}
/** How long a sent reply's offered times stay held, as natively. */
const HOLD_DAYS = 7;
/** Holds a sent message's offered times, as the native send does. */
function recordHolds(store: Store, item: OutboxItem) {
  const times = item.draft.offeredTimes ?? [];
  const conversation = item.draft.threadId ?? `outbox-${item.id}`;
  const recipients = splitAddressList(item.draft.to).map(parseAddress)
    .filter((person) => person.email)
    .map((person) => ({ email: person.email.toLowerCase(), name: person.name && person.name !== person.email ? person.name : null }));
  const offeredAt = Date.now();
  for (const time of times) {
    const id = `${item.id}|${time.start}|${time.end}`;
    if (!recipients.length || Date.parse(time.end) <= offeredAt || store.holds?.some((hold) => hold.id === id)) continue;
    store.holds = [...(store.holds ?? []), {
      id, accountId: item.draft.account, threadId: conversation, recipients, start: time.start, end: time.end,
      offeredAt: new Date(offeredAt).toISOString(), expiresAt: new Date(offeredAt + HOLD_DAYS * 86_400_000).toISOString(),
    }];
  }
}
function leaves(store: Store, item: OutboxItem) {
  item.state = "sent";
  recordHolds(store, item);
}
function tick(store: Store) {
  store.outbox.forEach((item) => {
    if (item.state === "scheduled" && item.deadline < Date.now() - 60_000) item.state = "overdue";
    if (item.state === "scheduled" && item.deadline <= Date.now() && navigator.onLine) leaves(store, item);
    if (item.schedule && item.schedule.report.state !== item.state) {
      item.schedule.report.state = item.state; item.schedule.report.reportRevision++; item.schedule.report.statusChangedAt = Date.now();
    }
  });
  if (navigator.onLine) store.outbox.forEach((item) => {
    if (item.state === "undo_pending" && item.deadline <= Date.now()) leaves(store, item);
  });
  write(store);
}

const activeHold = (hold: OfferedTimeHold, now = Date.now()) =>
  !hold.releasedAt && Date.parse(hold.expiresAt) > now && Date.parse(hold.end) > now;

/** The preview's active offered-time holds, earliest first. */
export function demoActiveHolds(): OfferedTimeHold[] {
  const store = read(); tick(store);
  return (store.holds ?? []).filter((hold) => activeHold(hold)).sort((left, right) => left.start.localeCompare(right.start));
}

/** Releases a conversation's holds, marking overlaps elsewhere on a booking, as natively. */
export function demoReleaseHolds(request: ReleaseOfferedHoldsRequest): OfferedTimeHold[] {
  const store = read();
  const now = Date.now();
  const released: OfferedTimeHold[] = [];
  for (const hold of store.holds ?? []) {
    if (!activeHold(hold, now)) continue;
    if (hold.threadId === request.threadId) {
      if (request.holdIds && !request.holdIds.includes(hold.id)) continue;
      hold.releasedAt = new Date(now).toISOString();
      hold.releaseReason = request.reason;
      released.push(structuredClone(hold));
    } else if (request.reason === "booked" && request.event
      && Date.parse(hold.start) < Date.parse(request.event.end) && Date.parse(hold.end) > Date.parse(request.event.start)) {
      hold.conflict = { ...request.event };
    }
  }
  write(store);
  return released;
}
function cancel(id: string, recover = false) {
  const store = read(); tick(store);
  const item = store.outbox.find((o) => o.id === id);
  if (!item || !(recover ? item.state === "failed" : ["undo_pending", "ready", "scheduled", "overdue"].includes(item.state))) throw new Error("Delivery has already started");
  if (item.schedule && item.schedule.report.ownerInstallationId !== previewOwner) throw new Error("This message belongs to another sending computer");
  item.state = "canceled";
  if (item.schedule) { item.schedule.report.state = "canceled"; item.schedule.report.reportRevision++; }
  const restored = { ...item.draft, revision: item.draft.revision + 1 };
  store.drafts.push(restored); write(store); return restored;
}
function resolveSelection(selection: ScheduleSelection) {
  const choices = previewScheduleChoices(selection.localTime,selection.timeZone);
  const selected = choices.length === 1 && selection.offsetSeconds == null ? choices[0] : choices.find((v) => v.offsetSeconds === selection.offsetSeconds);
  if (!selected) throw new Error("This time occurs twice. Choose its UTC offset.");
  if (selected.scheduledAt <= Date.now()) throw new Error("Choose a time in the future");
  return selected.scheduledAt;
}
export function demoCorrespondence(getSourceThread: (messageId: string) => Promise<ThreadDetail>, defaultAccount: () => string, identitiesFor: (account: string) => SendingIdentity[] = (account) => [{ address: account }]): CorrespondenceClient {
  const recovered = read();
  recovered.outbox.forEach((item) => { if (item.state === "scheduled" && item.deadline < Date.now()) item.state = "overdue"; });
  write(recovered);
  async function sourceThread(sourceId: string): Promise<ThreadDetail> {
    if (!sourceId.startsWith("outbox-")) return getSourceThread(sourceId);
    const item = read().outbox.find((o) => `outbox-${o.id}` === sourceId && o.state === "sent");
    if (!item?.draft.sourceId) throw new Error("Sent message not found");
    const detail = await sourceThread(item.draft.sourceId);
    return { ...detail, messages: [...detail.messages, {
      ...queuedMessage(item, detail.thread.id),
      sender: item.draft.from ?? item.draft.account,
      recipients: splitAddressList(item.draft.to), cc: splitAddressList(item.draft.cc),
    }] };
  }
  /** As natively (`draft_handoff_status`): where a handoff's one draft stands. */
  function handoffStatus(handoffId: string): DraftHandoff | null {
    const store = read();
    const draftId = store.handoffs?.[handoffId];
    if (!draftId) return null;
    const open = store.drafts.find((d) => d.id === draftId) ?? null;
    const queued = store.outbox.find((item) => item.draft.id === draftId);
    const state = open ? "open" : queued ? (queued.state === "sent" ? "sent" : "outbox") : "missing";
    return { handoffId, draftId, state, draft: open, created: false };
  }
  const client: CorrespondenceClient = {
    async draftHandoffStatus(handoffId) { return handoffStatus(handoffId); },
    async draftHandoff(request) {
      const existing = handoffStatus(request.handoffId);
      if (existing) return existing;
      if (request.mode !== "new") {
        if (!request.sourceId) throw new Error("Choose the conversation to reply to");
        if (read().drafts.some((d) => d.account === request.account && (d.mode === "reply" || d.mode === "replyAll") && d.sourceId === request.sourceId)) {
          throw new Error("A reply to this conversation is already in Drafts. Open it there, or choose New Message.");
        }
      }
      const created = await client.createDraft(request.mode, request.sourceId ?? undefined, request.account);
      const store = read();
      const d = draft(store, created.id);
      if (d.mode === "new") { d.to = request.to; d.cc = request.cc; d.subject = request.subject; }
      d.bcc = "";
      d.body = `${request.body}${d.body}`;
      if (d.signature) d.signature = { ...d.signature, textOffset: request.body.length };
      d.revision++;
      store.handoffs = { ...store.handoffs, [request.handoffId]: d.id };
      write(store);
      return { ...handoffStatus(request.handoffId)!, created: true };
    },
    async schedulingInfo() { return { deviceName: "This computer", sharing: false }; },
    async scheduleChoices(localTime,timeZone) { return previewScheduleChoices(localTime,timeZone); },
    async listScheduledSummaries() { return read().summaries ?? []; },
    async scheduleDraft(id,revision,selection) {
      const store=read();
      const queued=store.outbox.find((o) => o.draft.id===id && o.draft.revision===revision);
      if (queued) return queued;
      const d=draft(store,id);
      if (d.revision!==revision) throw new Error("Draft is still saving");
      if (![d.to,d.cc,d.bcc].some((v) => v.trim())) throw new Error("Add at least one recipient");
      if ([d.to,d.cc,d.bcc].some((v) => v.trim() && !v.includes("@"))) throw new Error("Enter a complete email address");
      if (d.attachments.some((a) => !a.ready)) throw new Error("Download or remove unavailable attachments");
      const scheduledAt=resolveSelection(selection), operationId=crypto.randomUUID();
      const item: OutboxItem={id:operationId,draft:d,state:"scheduled",deadline:scheduledAt,error:null,schedule:{canManage:true,visibility:"local",report:{operationId,ownerInstallationId:previewOwner,ownerSyncDeviceId:null,ownerNameAtCreation:"This computer",account:d.account,subject:d.subject,scheduledAt,timeZone:selection.timeZone,state:"scheduled",blockedReason:null,reportRevision:1,statusChangedAt:Date.now()}}};
      store.outbox.push(item); store.drafts=store.drafts.filter((v) => v.id!==id); write(store); return item;
    },
    async rescheduleSend(id,revision,selection) {
      const store=read(); tick(store); const item=store.outbox.find((o) => o.id===id);
      if (!item?.schedule || item.schedule.report.ownerInstallationId!==previewOwner || item.schedule.report.reportRevision!==revision || !["scheduled","overdue"].includes(item.state)) throw new Error("Schedule changed or belongs to another computer");
      const at=resolveSelection(selection); item.state="scheduled";item.deadline=at;item.schedule.report.scheduledAt=at;item.schedule.report.timeZone=selection.timeZone;item.schedule.report.state="scheduled";item.schedule.report.reportRevision++;item.schedule.report.statusChangedAt=Date.now(); write(store);
    },
    async sendScheduledNow(id,revision) {
      const store=read(); const item=store.outbox.find((o) => o.id===id);
      if (!item?.schedule || item.schedule.report.ownerInstallationId!==previewOwner || item.schedule.report.reportRevision!==revision || item.state!=="overdue") throw new Error("Schedule changed or belongs to another computer");
      item.state="undo_pending";item.deadline=Date.now()+10_000;item.schedule.report.state="undo_pending";item.schedule.report.reportRevision++; write(store);
    },
    async senderIdentity() { return defaultAccount(); },
    async createDraft(mode, sourceId, account) {
      const store = read();
      const existing = mode !== "new" && store.drafts.find((d) => d.mode === mode && d.sourceId === sourceId);
      if (existing) return existing;
      const d: Draft = { id: crypto.randomUUID(), revision: 0, account: account ?? defaultAccount(), mode, sourceId: sourceId ?? null, threadId: null, replyId: null, references: [], to: "", cc: "", bcc: "", subject: "", body: "", followUpTaskId: null, attachments: [], updatedAt: Date.now() };
      if (mode === "new") d.from = identitiesFor(d.account).slice(1).find((identity) => identity.isDefault)?.address ?? null;
      if (sourceId) {
        const detail = await sourceThread(sourceId);
        // Reply/replyAll/forward always send from the thread's owning account, never the "new message" default.
        if (mode !== "new") d.account = account ?? detail.thread.accountId;
        const message = detail.messages.find((m) => m.id === sourceId)!;
        const identities = identitiesFor(d.account);
        const addressed = [...message.recipients, ...(message.cc ?? [])].map((address) => parseAddress(address).email.toLowerCase());
        const ownSender = identities.find((identity) => identity.address.toLowerCase() === parseAddress(message.sender).email.toLowerCase());
        const chosen = ownSender ?? addressed.map((address) => identities.find((identity) => identity.address.toLowerCase() === address)).find(Boolean);
        d.from = chosen && chosen.address.toLowerCase() !== d.account.toLowerCase() ? chosen.address : null;
        d.subject = detail.thread.subject;
        d.body = `\n\nOn ${attributionDate(message.sentAt)}, ${message.sender} wrote:\n${message.bodyText.split("\n").map((line) => `> ${line}`).join("\n")}`;
        if (mode === "forward") {
          d.subject = `Fwd: ${d.subject}`;
          const attribution = `---------- Forwarded message ----------\nFrom: ${message.sender}\nDate: ${attributionDate(message.sentAt)}\nSubject: ${detail.thread.subject}\nTo: ${message.recipients.join(", ")}\n\n`;
          if (message.bodyHtml.trim()) {
            d.body = "";
            d.forwardedContent = { html: `<div>${plainTextToHtml(attribution)}</div>${message.bodyHtml}`, text: attribution + message.bodyText };
          } else {
            d.body = `\n\n${attribution}${message.bodyText}`;
          }
        } else {
          const mine = new Set(identities.map((identity) => identity.address.toLowerCase()));
          const own = mine.has(parseAddress(message.sender).email.toLowerCase());
          d.to = own ? message.recipients.join(", ") : message.sender;
          if (mode === "replyAll") {
            if (!own) d.to = [d.to, ...message.recipients.filter((address) => !mine.has(parseAddress(address).email.toLowerCase()))].join(", ");
            d.cc = (message.cc ?? []).filter((address) => !mine.has(parseAddress(address).email.toLowerCase())).join(", ");
          }
        }
        // Replies and forwards both join the source conversation; a forward just addresses nobody.
        d.threadId = detail.thread.providerThreadId;
        d.replyId = `${sourceId}@threestrands.local`;
        d.references = [d.replyId];
      }
      d.signature = defaultSignature(readDemoSignatures(), d.account, d.from ?? d.account, d.mode);
      store.drafts.push(d); write(store); return d;
    },
    async createDraftFromSent(sourceId, account) {
      const detail = await sourceThread(sourceId);
      const message = detail.messages.find((m) => m.id === sourceId);
      if (!message || parseAddress(message.sender).email.toLowerCase() !== account.toLowerCase()) {
        throw new Error("Edit as New works only on messages you sent");
      }
      const store = read();
      const d: Draft = { id: crypto.randomUUID(), revision: 0, account, mode: "new", sourceId: null, threadId: null, replyId: null, references: [], to: "", cc: "", bcc: "", subject: detail.thread.subject, body: message.bodyText, bodyHtml: message.bodyHtml, followUpTaskId: null, attachments: [], updatedAt: Date.now() };
      store.drafts.push(d); write(store); return d;
    },
    async setDraftAccount(id, account) {
      const store = read(); const d = draft(store, id);
      if (d.mode !== "new") throw new Error("Only new messages can change the sending account");
      d.account = account; d.from = identitiesFor(account).slice(1).find((identity) => identity.isDefault)?.address ?? null;
      if (!d.signature || d.signature.automatic) {
        const previous = d.signature;
        d.signature = defaultSignature(readDemoSignatures(), account, d.from ?? account, d.mode);
        if (d.signature && previous) { d.signature.htmlOffset = previous.htmlOffset; d.signature.textOffset = previous.textOffset; }
      }
      d.revision++; d.updatedAt = Date.now(); write(store); return d;
    },
    // Fixtures can supply verified identities without a connected provider.
    async listIdentities(account) { return identitiesFor(account); },
    async setDraftFrom(id, from) {
      const store = read(); const d = draft(store, id);
      // Apply the same per-account allowlist as native compose.
      if (from && !identitiesFor(d.account).some((identity) => identity.address.toLowerCase() === from.toLowerCase())) {
        throw new Error(`${from} is not one of this account's sending addresses.`);
      }
      d.from = from && from.toLowerCase() !== d.account.toLowerCase() ? from : null;
      if (!d.signature || d.signature.automatic) d.signature = defaultSignature(readDemoSignatures(), d.account, d.from ?? d.account, d.mode);
      d.revision++; d.updatedAt = Date.now(); write(store); return d;
    },
    async saveDraft(next) {
      const store = read(); const previous = draft(store, next.id);
      if (previous.revision !== next.revision) throw new Error("Draft changed elsewhere. Reopen it.");
      Object.assign(previous, next, { revision: next.revision + 1, updatedAt: Date.now() }); write(store); return previous;
    },
    async listDrafts() { return read().drafts; },
    async listDraftSummaries() { return (await this.listDrafts()).map(summarizeDraft); },
    async getDraft(id) {
      const found = (await this.listDrafts()).find((candidate) => candidate.id === id);
      if (!found) throw new Error("Draft no longer exists");
      return found;
    },
    async discardDraft(id) {
      const store = read();
      const discarded = store.drafts.find((d) => d.id === id);
      store.drafts = store.drafts.filter((d) => d.id !== id);
      if (discarded) store.discarded = [...(store.discarded ?? []).filter((d) => d.id !== id), discarded];
      write(store);
    },
    async restoreDraft(id) {
      const store = read();
      const held = store.discarded?.find((d) => d.id === id);
      if (!held) throw new Error("This draft can no longer be restored");
      const restored = { ...held, revision: held.revision + 1, updatedAt: Date.now() };
      store.discarded = store.discarded!.filter((d) => d.id !== id);
      store.drafts = [restored, ...store.drafts];
      write(store);
      return restored;
    },
    // The preview has no mail server; drafts stay in the browser.
    async pushDraft() {},
    async resolveDraftConflict(id) { return draft(read(), id); },
    async queueDraft(id, revision, _archiveOnSend) {
      const store = read(); const queued = store.outbox.find((o) => o.draft.id === id && o.draft.revision === revision);
      if (queued) return queued;
      const d = draft(store, id);
      if (d.revision !== revision) throw new Error("Draft is still saving");
      if (!d.to.trim() && !d.cc.trim() && !d.bcc.trim()) throw new Error("Add at least one recipient");
      if ([d.to, d.cc, d.bcc].some((v) => v.trim() && !v.includes("@"))) throw new Error("Enter a complete email address");
      if (d.attachments.some((a) => !a.ready)) throw new Error("Download or remove unavailable attachments");
      const item: OutboxItem = { id: crypto.randomUUID(), draft: d, state: "undo_pending", deadline: Date.now() + 10000, error: null };
      store.outbox.unshift(item); store.drafts = store.drafts.filter((d) => d.id !== id); write(store); return item;
    },
    async listOutbox() { const store = read(); tick(store); return store.outbox; },
    async listOutboxSummaries() { return (await this.listOutbox()).map(summarizeOutbox); },
    async getOutboxItem(id) {
      const item = (await this.listOutbox()).find((item) => item.id === id);
      if (!item) throw new Error("Outbox item no longer exists");
      return item;
    },
    async cancelSend(id) { return cancel(id); },
    async recoverSend(id) { return cancel(id, true); },
    async reconcileSend() { throw new Error("No Gmail connection in browser preview"); },
    async attachFiles(id) {
      const files = await new Promise<File[]>((resolve) => {
        const input = document.createElement("input"); input.type = "file"; input.multiple = true; input.setAttribute("aria-label", "Choose attachments"); input.hidden = true; document.body.append(input);
        input.onchange = () => { resolve(Array.from(input.files ?? [])); input.remove(); };
        input.oncancel = () => { resolve([]); input.remove(); };
        input.click();
      });
      const store = read(); const d = draft(store, id);
      if (files.reduce((sum, f) => sum + f.size, d.attachments.reduce((sum, a) => sum + a.size, 0)) > 18 * 1024 * 1024) throw new Error("Attachments exceed the 18 MB local limit");
      d.attachments.push(...files.map((f) => ({ id: crypto.randomUUID(), name: f.name, mime: f.type || "application/octet-stream", size: f.size, ready: true, messageId: null, providerId: null, inline: false, contentId: null })));
      d.revision++; write(store); return d;
    },
    async attachInlineImage(id, name, mime, data) {
      const store = read(); const d = draft(store, id);
      if (!/^image\/(?:avif|gif|jpeg|png|webp)$/i.test(mime)) throw new Error("Paste a supported image format");
      const size = Math.floor(data.length * 3 / 4);
      if (size + d.attachments.reduce((sum, attachment) => sum + attachment.size, 0) > 18 * 1024 * 1024) throw new Error("Attachments exceed the 18 MB local limit");
      const attachmentId = crypto.randomUUID();
      const contentId = `${attachmentId}@threestrands.local`;
      d.attachments.push({ id: attachmentId, name: name || "pasted-image", mime, size, ready: true, messageId: null, providerId: null, inline: true, contentId });
      inlineImages.set(attachmentId, `data:${mime};base64,${data}`);
      d.revision++; write(store); return d;
    },
    async readInlineImage(id, attachmentId) {
      const store = read();
      const owner = store.drafts.find((candidate) => candidate.id === id)
        ?? store.outbox.find((candidate) => candidate.draft.id === id && candidate.state !== "canceled")?.draft;
      const attachment = owner?.attachments.find((candidate) => candidate.id === attachmentId && candidate.inline);
      const data = attachment && inlineImages.get(attachmentId);
      if (!data) throw new Error("Pasted image data is unavailable");
      return data;
    },
    async removeAttachment(id, attachmentId) { const store = read(); const d = draft(store, id); d.attachments = d.attachments.filter((a) => a.id !== attachmentId); inlineImages.delete(attachmentId); d.revision++; write(store); return d; },
    async fetchAttachment() { throw new Error("Attachments are simulated in browser preview"); },
  };
  return client;
}
