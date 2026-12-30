import { AiCancelButton } from "./AiRequestControls";
import { hasWritingProfile, useWritingProfiles, writingProfileFor, type WritingProfile } from "./writingProfiles";
import { createMailEventCoalescer, normalizeMailChanged } from "./mailChange";
import { listenNativeEvent } from "./nativeEvents";
import { useAiAvailability } from "./useAiAvailability";
import { draftSignatureSnapshot, type SignatureState } from "./signatures";
import { SignaturesSettings } from "./SignaturesSettings";
import { forwardRef, useCallback, useEffect, useId, useImperativeHandle, useLayoutEffect, useRef, useState } from "react";
import { Lock, Paperclip, Sparkles, Trash, X } from "lucide-react";
import { mailClient } from "./data/client";
import type { Draft, OutboxItem, SendingIdentity } from "./correspondence";
import type { Account, OfferedSlot, ReplyAssistContext, Snippet, ThreadTask } from "./domain";
import { mergeOfferedTimes } from "./offeredHolds";
import { isActiveTaskStatus } from "./taskViews";
import {
  readAiProvider,
  readAiRequestConfig,
} from "./aiSettings";
import type { MessageAppearance } from "./SafeMessage";
import { invalidRecipients } from "./emailAddress";
import { completeRecipientEmails, RecipientField } from "./RecipientField";
import { Modal } from "./AppChrome";
import { DraftReviewSection, type DraftReviewAvailability } from "./DraftReviewSection";
import { ComposeBodyEditor, type ComposeBodyEditorHandle } from "./ComposeBodyEditor";
import { useDraftAutosave } from "./useDraftAutosave";
import { moveAddressesToBcc, replaceAddress } from "./composeChecks";
import { useEscapeDismiss } from "./useEscapeDismiss";
import { errorMessage, logBackgroundFailure } from "./errors";
import { ICON_SIZE } from "./iconSizes";
import type { DraftReviewActions, DraftReviewSnapshot } from "./draftReview";
import { plainTextToHtml } from "./richText";
import { ComposeShortcutHints, FormattingHints } from "./FormattingHints";
import { ScheduleSendPicker } from "./ScheduleSendPicker";
import { ComposeSendActions } from "./ComposeSendActions";
import { signingWarning, useSigningInfo } from "./SigningSettings";
import { formatShortcut } from "./shortcutLabels";

export type ComposerCloseResult = { draft: Draft; discarded: boolean };

/**
 * True when a draft has no authored content and can be discarded on close
 * rather than kept in Drafts.
 */
export function isEmptyOrUntouchedDraft(initial: Draft, saved: Draft, bodyUntouchedEmpty: boolean): boolean {
  const isEmpty = !saved.to.trim()
    && !saved.cc.trim()
    && !saved.bcc.trim()
    && !saved.subject.trim()
    && !saved.body.trim()
    && !saved.bodyHtml?.trim()
    && saved.attachments.length === 0
    && (!saved.signature?.html.trim() || saved.signature.automatic);
  // A newly created reply/forward already has headers, history, and
  // possibly inherited attachments. Those alone are not authored work.
  // Keep reopened saved drafts: their headers may be intentional edits.
  const untouchedResponse = initial.mode !== "new" && initial.revision === 0
    && bodyUntouchedEmpty
    && (["account", "from", "sign", "to", "cc", "bcc", "subject"] as const).every((field) => saved[field] === initial[field])
    && saved.attachments.length === initial.attachments.length
    && saved.attachments.every((attachment, index) => attachment.id === initial.attachments[index]?.id)
    && (!saved.signature?.html.trim() || saved.signature.automatic);
  return isEmpty || untouchedResponse;
}

/**
 * Discards an empty/untouched draft or pushes an authored draft in the
 * background after its edits have been flushed on close.
 */
export async function finalizeDraftClose(
  initial: Draft,
  saved: Draft,
  bodyUntouchedEmpty: boolean,
): Promise<ComposerCloseResult> {
  const discarded = isEmptyOrUntouchedDraft(initial, saved, bodyUntouchedEmpty);
  if (discarded) await mailClient.discardDraft(saved.id);
  else void mailClient.pushDraft(saved.id).catch(logBackgroundFailure("Draft push on close"));
  return { draft: saved, discarded };
}

export type ComposerHandle = {
  draftReview: DraftReviewActions;
  schedule(): void; flush(): Promise<Draft>; prepareExit(): Promise<() => void>; finishClose(): Promise<ComposerCloseResult>; send(afterQueued?: () => void, archiveOnSend?: boolean): void; attach(): void; discard(): void; draftReplyWithAI(): void;
  /** Inserts plain text where the caret last was in the body, or at the top when it never was. */
  insertText(text: string): void;
  /** Adds meeting times the draft offers, held once it is sent. Not parsed from the body: times later deleted from it stay held. */
  offerTimes(times: OfferedSlot[]): void;
  /** Swaps one recipient address for another, in whichever field holds it. */
  replaceRecipient(from: string, to: string): void;
  /** Changes a new message's sending account. */
  switchAccount(email: string): void;
  /** Moves these addresses from To and Cc to Bcc. */
  moveRecipientsToBcc(emails: string[]): void;
  /** Focuses the body with the caret back where it was before the body lost focus. */
  focusBody(): void;
  /** Reports this draft as the native store now has it after sync, or `null` once it is gone. */
  remoteChanged(stored: Pick<Draft, "id" | "revision"> | null): void;
};

export const Composer = forwardRef<ComposerHandle, {
  draft: Draft;
  accounts: Account[];
  messageAppearance?: MessageAppearance;
  signatures?: SignatureState;
  snippets: Snippet[];
  onCreateSnippet(name: string, body: string): Promise<Snippet>;
  onUpdateSnippet(id: string, name: string, body: string): Promise<Snippet>;
  onDeleteSnippet(id: string): Promise<void>;
  onClose(): void;
  /** Requests closing through the owner's unified close path (X button and Escape). */
  onRequestClose?(): void;
  onQueued(item: OutboxItem): void;
  onSendAndArchive?: () => void;
  availabilityText?: string | null;
  expandQuotedText?: boolean;
  replyAssistInstruction?: string | null;
  /** Called with the draft as edits are made; body text arrives at each autosave. */
  onDraftChange?(draft: Draft): void;
  /** Reopens the composer on the version another device saved. */
  onRemoteVersion?(draft: Draft): void;
  /**
   * Draft Review, offered for anything but a forward: shown once Draft Assist
   * is on with a provider chosen, and able to send once an API key is set.
   * Follows AI settings while the draft is open.
   */
  review?: DraftReviewAvailability;
}>(function Composer({ draft: initial, accounts, messageAppearance, signatures, snippets, onCreateSnippet, onUpdateSnippet, onDeleteSnippet, onClose, onRequestClose, onQueued, onSendAndArchive, availabilityText = null, expandQuotedText = false, replyAssistInstruction = null, onDraftChange, onRemoteVersion, review }, ref) {
  const bodyEditor = useRef<ComposeBodyEditorHandle>(null);
  const captureChanges = useCallback(() => bodyEditor.current?.captureChanges() ?? null, []);
  const [error, setError] = useState("");
  const { draft, latest, status, edit, markChanged, captureBody, flush, replaceDraft, adopt, settled, hasUnsavedChanges, overwrite } = useDraftAutosave(initial, captureChanges, setError);
  const [committedRecipients, setCommittedRecipients] = useState(() => ({
    to: completeRecipientEmails(initial.to), cc: completeRecipientEmails(initial.cc), bcc: completeRecipientEmails(initial.bcc),
  }));
  const reportCommittedRecipients = useCallback((field: "to" | "cc" | "bcc", emails: string[]) => {
    setCommittedRecipients((current) => current[field].join("\n") === emails.join("\n") ? current : { ...current, [field]: emails });
  }, []);
  const [remote, setRemote] = useState<{ kind: "edited"; draft: Draft } | { kind: "removed" } | null>(null);
  const showSignaturePicker = Boolean(signatures && (draft.mode !== "reply" && draft.mode !== "replyAll" || draft.signature?.html));
  const [signaturesOpen, setSignaturesOpen] = useState(false);
  const [scheduleOpen, setScheduleOpen] = useState(false);
  // While body text is selected, the footer note shows formatting shortcuts.
  const [textSelected, setTextSelected] = useState(false);
  const [busy, setBusy] = useState(false);
  const busyRef = useRef(false);
  // The draft account's ordered sending identities, for the From picker.
  // Fetched when the account changes; cached per account. A failed fetch
  // leaves aliases out of the picker and never blocks sending.
  const [identities, setIdentities] = useState<SendingIdentity[]>([]);
  const identityCache = useRef(new Map<string, SendingIdentity[]>());
  // S/MIME signing for the chosen From address: candidates from the OS
  // store plus that identity's sign-by-default preference. The toggle
  // shows only when a certificate matches this From address, or signing
  // is already on for this draft, so the user can always turn it off.
  const signing = useSigningInfo(draft.account, draft.from ?? draft.account);
  const hasSigningCandidate = (signing.identities?.candidates.length ?? 0) > 0;
  const effectiveSign = draft.sign ?? signing.preference?.signByDefault ?? false;
  const route = signing.preference?.signingRoute;
  const blocked = route === "protonBridge";
  const showSigningToggle = hasSigningCandidate || effectiveSign || blocked;
  const warning = signingWarning(route);
  const signingHint = warning || (effectiveSign && !hasSigningCandidate ? "No signing certificate for this address." : "");
  const signingHintId = useId();
  const [showBlankCopies, setShowBlankCopies] = useState(false);
  // The task this message finishes once sent, shown while it is still open.
  const completesTaskId = draft.completesTaskId ?? null;
  const [completing, setCompleting] = useState<ThreadTask | null>(null);
  useEffect(() => {
    setCompleting(null);
    if (!completesTaskId) return;
    let live = true;
    mailClient.listTasks().then(
      (tasks) => { if (live) setCompleting(tasks.find((task) => task.id === completesTaskId && isActiveTaskStatus(task.status)) ?? null); },
      logBackgroundFailure("Task lookup for a linked draft"),
    );
    return () => { live = false; };
  }, [completesTaskId]);
  // Reply Assist shows for replies once Draft Assist is on with a provider
  // chosen; it can generate once an API key is configured too.
  const { aiDraftFeatureEnabled, aiDraftAvailable } = useAiAvailability(false);
  const replyAssistEnabled = ["reply", "replyAll"].includes(initial.mode) && aiDraftFeatureEnabled;
  const replyAssistAvailable = replyAssistEnabled && aiDraftAvailable;
  const [replyAssistOpen, setReplyAssistOpen] = useState(false);
  const [replyAssistContext, setReplyAssistContext] = useState<ReplyAssistContext | null>(null);
  const writingProfiles = useWritingProfiles();
  const [replyProfile, setReplyProfile] = useState<WritingProfile | undefined>();
  const [replyInstruction, setReplyInstruction] = useState("");
  const [replyAssistBusy, setReplyAssistBusy] = useState(false);
  const [replyAssistError, setReplyAssistError] = useState("");
  const replyInstructionInput = useRef<HTMLInputElement>(null);
  const automaticallyOpenedInstruction = useRef<string | null>(null);
  const [confirmAddToExisting, setConfirmAddToExisting] = useState(false);
  const reviewEnabled = Boolean(review?.enabled) && initial.mode !== "forward";
  const [reviewOpen, setReviewOpen] = useState(false);
  const [reviewGoal, setReviewGoal] = useState("");
  const panel = useRef<HTMLDivElement>(null);
  const pendingRecipientFocus = useRef<"cc" | "bcc" | null>(null);
  const mounted = useRef(true);
  const readInlineImage = useCallback((attachmentId: string) => mailClient.readInlineImage(initial.id, attachmentId), [initial.id]);

  async function run<T>(action: () => Promise<T>) {
    if (busyRef.current) return undefined;
    busyRef.current = true; setBusy(true); setError("");
    try { return await action(); } catch (e) { setError(String(e)); return undefined; }
    finally { busyRef.current = false; if (mounted.current) setBusy(false); }
  }
  async function finishClose(): Promise<ComposerCloseResult> {
    if (busyRef.current) throw new Error("Finish the current composer action before closing.");
    busyRef.current = true; setBusy(true); setError("");
    try {
      const saved = await flush();
      return await finalizeDraftClose(initial, saved, Boolean(bodyEditor.current?.isUntouchedEmpty()));
    } catch (e) {
      if (mounted.current) setError(String(e));
      throw e;
    } finally {
      busyRef.current = false;
      if (mounted.current) setBusy(false);
    }
  }
  function requestClose() {
    if (busyRef.current) return;
    if (onRequestClose) {
      onRequestClose();
      return;
    }
    void finishClose().then(() => onClose(), () => {});
  }
  function discard() { void run(async () => { await flush(); await mailClient.discardDraft(draft.id); onClose(); }); }
  // A recipient that isn't an address stops sending at its field, which says why.
  function blockedByInvalidRecipient(): boolean {
    const field = (["to", "cc", "bcc"] as const).find((name) => invalidRecipients(latest.current[name]).length > 0);
    if (field) focusRecipient(field);
    return Boolean(field);
  }
  function openSchedule() {
    if (!blockedByInvalidRecipient()) setScheduleOpen(true);
  }
  function send(afterQueued?: () => void, archiveOnSend?: boolean) {
    if (scheduleOpen || blockedByInvalidRecipient()) return;
    void run(async () => {
      const saved = await flush();
      const item = archiveOnSend
        ? await mailClient.queueDraft(saved.id, saved.revision, true)
        : await mailClient.queueDraft(saved.id, saved.revision);
      onQueued(item);
      afterQueued?.();
    });
  }
  function attach() { void run(async () => { await flush(); const next = await mailClient.attachFiles(latest.current.id); replaceDraft(next); }); }
  function focusRecipient(field: "to" | "cc" | "bcc") {
    const input = panel.current?.querySelector<HTMLInputElement>(`[name="${field}"]`);
    if (input) {
      input.focus();
      return;
    }
    pendingRecipientFocus.current = field === "to" ? null : field;
    setShowBlankCopies(true);
  }
  function changeAccount(email: string) {
    if (email === latest.current.account) return;
    // Switching the account resets its aliases: the new account's
    // identities are refetched by the effect below, and the backend clears
    // any stale `from` on the moved draft.
    setIdentities([]);
    void run(async () => { await flush(); const next = await mailClient.setDraftAccount(latest.current.id, email); replaceDraft(next); bodyEditor.current?.replaceSignature(next.signature); });
  }
  function changeFrom(address: string) {
    const primary = identities[0]?.address;
    const value = !address || address === primary ? null : address;
    if ((latest.current.from ?? null) === value) return;
    void run(async () => { await flush(); const next = await mailClient.setDraftFrom(latest.current.id, value); replaceDraft(next); bodyEditor.current?.replaceSignature(next.signature); });
  }
  function toggleSign() {
    void run(async () => {
      replaceDraft({ ...latest.current, sign: !effectiveSign });
      markChanged();
      await flush();
    });
  }
  function changeSignature(id: string) {
    void run(async () => {
      await flush();
      const signature = draftSignatureSnapshot(signatures?.signatures.find((s) => s.id === id) ?? null);
      replaceDraft({ ...latest.current, signature });
      bodyEditor.current?.replaceSignature(signature);
    });
  }
  function unlinkTask() {
    void run(async () => {
      replaceDraft({ ...latest.current, completesTaskId: null });
      markChanged();
      await flush();
    });
  }
  function insertText(text: string) {
    if (!busyRef.current) bodyEditor.current?.insertText(text);
  }
  function offerTimes(times: OfferedSlot[]) {
    if (busyRef.current || times.length === 0) return;
    const current = latest.current.offeredTimes ?? [];
    const merged = mergeOfferedTimes(current, times);
    if (merged.length === current.length) return;
    replaceDraft({ ...latest.current, offeredTimes: merged });
    markChanged();
  }
  function focusBody() { bodyEditor.current?.focusBody(); }
  useLayoutEffect(() => {
    const composer = panel.current;
    const stack = composer?.closest<HTMLElement>(".message-stack");
    if (!composer || !stack) return;
    const resize = () => {
      const style = getComputedStyle(stack);
      const height = stack.clientHeight - parseFloat(style.paddingTop) - parseFloat(style.paddingBottom);
      composer.style.setProperty("--compose-available-height", `${height}px`);
      // While the user works in the draft, a taller draft or a shorter pane
      // scrolls the conversation so the draft's foot, with Send, stays in view.
      if (!composer.contains(document.activeElement)) return;
      const overflow = composer.getBoundingClientRect().bottom - (stack.getBoundingClientRect().bottom - parseFloat(style.paddingBottom));
      if (overflow > 0) stack.scrollTop += overflow;
    };
    resize();
    // Apply pane resizes in the next frame, outside ResizeObserver's delivery cycle.
    let frame = 0;
    const observer = typeof ResizeObserver === "undefined" ? null : new ResizeObserver(() => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(resize);
    });
    observer?.observe(stack);
    observer?.observe(composer);
    return () => { observer?.disconnect(); cancelAnimationFrame(frame); };
  }, []);
  const revealReviewedDraft = useCallback(() => {
    const subject = panel.current?.querySelector<HTMLInputElement>('[aria-label="Subject"]');
    const body = panel.current?.querySelector<HTMLElement>('[aria-label="Message Body"]');
    if (body) body.scrollTop = 0;
    subject?.focus({ preventScroll: true });
    subject?.closest("label")?.scrollIntoView?.({ block: "start" });
  }, []);

  function replaceRecipient(from: string, to: string) {
    for (const field of ["to", "cc", "bcc"] as const) {
      const next = replaceAddress(latest.current[field], from, to);
      if (next !== latest.current[field]) { edit(field, next); return; }
    }
  }
  function moveRecipientsToBcc(emails: string[]) {
    const changes = moveAddressesToBcc(latest.current, emails);
    for (const field of ["to", "cc", "bcc"] as const) {
      const value = changes[field];
      if (value !== undefined) edit(field, value);
    }
  }
  function draftReplyWithAI() {
    if (!replyAssistEnabled || replyAssistOpen) return;
    if (!replyAssistAvailable) {
      setReplyAssistContext(null);
      setReplyAssistBusy(false);
      setReplyAssistError("Set up an AI provider and API key in AI settings to draft replies with AI.");
      setReplyAssistOpen(true);
      return;
    }
    void openReplyAssist();
  }
  const openReplyAssist = useCallback(async () => {
    setReplyAssistOpen(true);
    setReplyAssistBusy(true);
    setReplyAssistError("");
    setReplyAssistContext(null);
    const profile = writingProfileFor(writingProfiles, latest.current.account);
    setReplyProfile(hasWritingProfile(profile) ? profile : undefined);
    try {
      setReplyAssistContext(await mailClient.replyAssistContext(latest.current.id));
    } catch (reason) {
      setReplyAssistError(errorMessage(reason));
    } finally {
      if (mounted.current) setReplyAssistBusy(false);
    }
  }, [latest, writingProfiles]);
  async function generateReply(confirmed = false) {
    if (!replyAssistContext || !bodyEditor.current) return;
    captureBody();
    if (replyBodyHasAuthoredContent(latest.current.body) && !confirmed) {
      setConfirmAddToExisting(true);
      return;
    }
    setConfirmAddToExisting(false);
    setReplyAssistBusy(true);
    setReplyAssistError("");
    try {
      const { provider, model, endpoint, reasoning } = readAiRequestConfig("drafting a reply", "replyDraft");
      const result = await mailClient.generateReply(
        replyAssistContext,
        replyInstruction,
        provider,
        model,
        endpoint,
        reasoning,
        replyProfile,
        latest.current.id,
      );
      if (!bodyEditor.current) return;
      bodyEditor.current.prependText(`${result.body.trim()}\n\n`);
      setReplyAssistOpen(false);
      setReplyInstruction("");
    } catch (reason) {
      setReplyAssistError(errorMessage(reason));
    } finally {
      if (mounted.current) setReplyAssistBusy(false);
    }
  }
  function attachInlineImage(file: File, data: string) {
    return run(async () => {
      await flush();
      const next = await mailClient.attachInlineImage(latest.current.id, file.name || "pasted-image", file.type, data);
      const attachment = next.attachments.find((candidate) => candidate.inline && !latest.current.attachments.some((existing) => existing.id === candidate.id));
      if (!attachment?.contentId) throw new Error("Could not prepare the pasted image");
      replaceDraft(next);
      return attachment;
    });
  }
  function removeInlineImage(attachmentId: string) {
    void run(async () => {
      await flush();
      replaceDraft(await mailClient.removeAttachment(latest.current.id, attachmentId));
    });
  }
  function readReviewDraft() {
    if (busyRef.current || !bodyEditor.current) throw new Error("Finish the current composer action first");
    captureBody();
    const authored = bodyEditor.current.reviewBody();
    const current = latest.current;
    return {
      id: current.id, account: current.account, subject: current.subject, body: authored.text, bodyHtml: authored.html,
      hasInlineImages: authored.hasInlineImages,
      hasInlineQuotes: authored.hasInlineQuotes,
      fingerprint: JSON.stringify([current.id, current.account, current.from ?? null, current.to, current.cc, current.bcc,
        current.subject, current.body, current.bodyHtml, current.signature, current.attachments]),
    };
  }
  function unchangedReviewDraft(expected: DraftReviewSnapshot) {
    const current = readReviewDraft();
    if (current.id !== expected.id || current.fingerprint !== expected.fingerprint) {
      throw new Error("Your draft changed. Review it again before applying or undoing this edit.");
    }
    return current;
  }
  const draftReview: DraftReviewActions = {
    readDraft: readReviewDraft,
    applySuggestion: (expected, suggestion) => {
      const current = unchangedReviewDraft(expected);
      const { excerpt, replacement } = suggestion;
      let undoEdit: () => void;
      if (suggestion.field === "subject") {
        const start = current.subject.indexOf(excerpt);
        const unique = excerpt ? start >= 0 && current.subject.indexOf(excerpt, start + 1) < 0 : !current.subject;
        if (!unique || /[\r\n]/.test(replacement)) throw new Error("This edit needs a single matching passage in the subject.");
        edit("subject", current.subject.slice(0, start) + replacement + current.subject.slice(start + excerpt.length));
        undoEdit = () => edit("subject", current.subject);
      } else {
        undoEdit = bodyEditor.current!.editAuthoredExcerpt(excerpt, replacement);
      }
      const snapshot = readReviewDraft();
      return { snapshot, undo: () => {
        unchangedReviewDraft(snapshot);
        undoEdit();
        return readReviewDraft();
      } };
    },
    replaceDraft: (expected, replacement) => {
      const current = readReviewDraft();
      if (current.id !== expected.id || current.fingerprint !== expected.fingerprint) {
        throw new Error("Your draft changed. Review it again before replacing any text.");
      }
      const html = "bodyHtml" in replacement ? replacement.bodyHtml
        : replacement.body === current.body ? current.bodyHtml : plainTextToHtml(replacement.body);
      if (html !== current.bodyHtml) {
        if (current.hasInlineImages || current.hasInlineQuotes) {
          throw new Error("Apply body suggestions manually to preserve inline images and quoted text.");
        }
        bodyEditor.current!.replaceAuthoredHtml(html);
      }
      edit("subject", replacement.subject);
      return readReviewDraft();
    },
  };
  // Another device's save moves the stored revision past this composer's.
  // Untouched drafts follow it; local edits ask first. A removal is checked
  // against a fresh list, since a list read just before this draft was
  // created would not hold it yet.
  function remoteChanged(stored: Pick<Draft, "id" | "revision"> | null) {
    void (async () => {
      if (busyRef.current) return;
      await settled();
      if (!mounted.current || busyRef.current) return;
      if (!stored) {
        // Only existence is read here: a save started since could make this
        // list's revision look like another device's.
        const exists = (await mailClient.listDraftSummaries()).some((candidate) => candidate.id === latest.current.id);
        if (mounted.current && !busyRef.current && !exists) setRemote({ kind: "removed" });
        return;
      }
      if (stored.revision <= latest.current.revision) return;
      const next = await mailClient.getDraft(stored.id);
      if (!mounted.current || busyRef.current || next.revision <= latest.current.revision) return;
      if (hasUnsavedChanges() || !onRemoteVersion) setRemote({ kind: "edited", draft: next });
      else onRemoteVersion(next);
    })().catch(logBackgroundFailure("Draft sync check"));
  }
  useImperativeHandle(ref, () => ({ draftReview, flush, finishClose, send, remoteChanged, schedule: openSchedule, attach, discard, draftReplyWithAI, insertText, offerTimes, replaceRecipient, moveRecipientsToBcc, switchAccount: changeAccount, focusBody, prepareExit: async () => {
    if (busyRef.current) throw new Error("Finish the current composer action before closing.");
    busyRef.current = true; setBusy(true);
    const resume = () => {
      busyRef.current = false;
      if (mounted.current) setBusy(false);
    };
    try { await flush(); }
    catch (e) { resume(); throw e; }
    return resume;
  } }));
  useEffect(() => {
    mounted.current = true;
    const previous = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    panel.current?.querySelector<HTMLElement>(initial.mode === "new" || initial.mode === "forward" ? '[name="to"]' : '[contenteditable="true"]')?.focus();
    // Forwards and Edit as New copies carry the source message's files.
    // A file attached on another device has no source here to download from.
    if (initial.attachments.some((attachment) => !attachment.ready && attachment.messageId)) {
      void run(async () => {
        let next = await flush();
        for (const attachment of next.attachments.filter((candidate) => !candidate.ready && candidate.messageId)) {
          next = await mailClient.fetchAttachment(next.id, attachment.id);
          if (mounted.current) replaceDraft(next);
        }
      });
    }
    return () => { mounted.current = false; previous?.focus(); };
  }, [flush, initial.attachments, initial.mode, replaceDraft]);
  useEffect(() => {
    if (!replyAssistInstruction || !replyAssistAvailable || automaticallyOpenedInstruction.current === replyAssistInstruction) return;
    automaticallyOpenedInstruction.current = replyAssistInstruction;
    setReplyInstruction(replyAssistInstruction);
    if (!replyAssistOpen) void openReplyAssist();
  }, [replyAssistAvailable, replyAssistInstruction, replyAssistOpen, openReplyAssist]);
  useEffect(() => {
    const field = pendingRecipientFocus.current;
    if (!field || !showBlankCopies) return;
    pendingRecipientFocus.current = null;
    panel.current?.querySelector<HTMLInputElement>(`[name="${field}"]`)?.focus();
  }, [showBlankCopies]);
  useEffect(() => { onDraftChange?.(draft); }, [draft, onDraftChange]);
  useEffect(() => {
    const account = draft.account;
    const cached = identityCache.current.get(account);
    let active = true;
    let generation = 0;
    const load = () => {
      const request = ++generation;
      void mailClient.listIdentities(account).then((list) => {
        if (!active || request !== generation) return;
        identityCache.current.set(account, list);
        setIdentities(list);
      }).catch((reason) => {
        if (active && request === generation) setIdentities([]);
        logBackgroundFailure("Sending identities")(reason);
      });
    };
    if (cached) setIdentities(cached);
    load();
    const onRefresh = (event: Event) => { if (event instanceof CustomEvent && event.detail === account) load(); };
    window.addEventListener("threestrands:sending-identities-changed", onRefresh);
    const coalescer = createMailEventCoalescer(load);
    const unlisten = "__TAURI_INTERNALS__" in window ? listenNativeEvent<unknown>("unread-counts-changed", (event) => {
      const change = normalizeMailChanged(event.payload);
      if (!change || change.accountId !== account || (!change.inbox && !change.snoozed)) return;
      coalescer.schedule();
    }, { task: "Sending identity listener" }) : null;
    return () => {
      active = false;
      coalescer.cancel();
      window.removeEventListener("threestrands:sending-identities-changed", onRefresh);
      unlisten?.();
    };
  }, [draft.account]);
  useEscapeDismiss(requestClose, !scheduleOpen);
  const isReply = initial.mode === "reply" || initial.mode === "replyAll";
  const writingTools = showSignaturePicker || replyAssistEnabled || reviewEnabled ? <div className="compose-writing-actions" role="group" aria-label="Writing tools">
    {showSignaturePicker && signatures ? <label className="compose-signature-picker"><span>Signature:</span><select aria-label="Signature" value={draft.signature?.id ?? ""} disabled={busy} onChange={(event) => {
      if (event.target.selectedOptions[0]?.dataset.action === "manage") setSignaturesOpen(true);
      else changeSignature(event.target.value);
    }}>
      <option value="">None</option>
      {draft.signature?.id && !signatures.signatures.some((s) => s.id === draft.signature?.id) ? <option value={draft.signature.id}>{draft.signature.name} (Saved in Draft)</option> : null}
      {signatures.signatures.map((signature) => <option key={signature.id} value={signature.id}>{signature.name}</option>)}
      <option value="__manage_signatures__" data-action="manage">Manage signatures…</option>
    </select></label> : null}
    {replyAssistEnabled ? <button type="button" className="btn btn-sm reply-assist-trigger" title={`Draft a reply with AI (${formatShortcut("Mod+j")})`} aria-keyshortcuts="Meta+J Control+J" disabled={busy} onClick={draftReplyWithAI}>
      <Sparkles size={ICON_SIZE.md} /> Draft Reply
    </button> : null}
    {reviewEnabled ? <button type="button" className="btn btn-sm draft-review-trigger" title="Get feedback on this draft from AI" aria-expanded={reviewOpen} disabled={busy} onClick={() => setReviewOpen((open) => !open)}>
      <Sparkles size={ICON_SIZE.md} /> Review
    </button> : null}
  </div> : null;
  const fromAccountColor = accounts.length > 1
    ? accounts.find((account) => account.email === draft.account)?.color
    : undefined;
  const recipientContext = {
    seeds: [...(draft.to ? committedRecipients.to : []), ...(draft.cc ? committedRecipients.cc : [])],
    excluded: [...(draft.to ? committedRecipients.to : []), ...(draft.cc ? committedRecipients.cc : []), ...(draft.bcc ? committedRecipients.bcc : [])],
  };
  return <div ref={panel} className={initial.mode === "new" ? "composer composer-inline composer-new" : "composer composer-inline"} role="dialog" data-shortcut-scope="compose" aria-label={initial.mode === "new" ? "New Message" : initial.mode === "forward" ? "Forward Message" : "Reply Message"}
      onKeyDown={(event) => {
        if (event.nativeEvent.isComposing || replyAssistOpen || scheduleOpen) return;
        if ((event.metaKey || event.ctrlKey) && event.shiftKey && ["o", "c", "b"].includes(event.key.toLowerCase())) {
          const field = event.key.toLowerCase() === "o" ? "to" : event.key.toLowerCase() === "c" ? "cc" : "bcc";
          event.preventDefault();
          focusRecipient(field);
          return;
        }
        if (event.key === "Tab") {
          const controls = Array.from(panel.current?.querySelectorAll<HTMLElement>('button:not(:disabled), input:not(:disabled), select:not(:disabled), [contenteditable="true"], [tabindex="0"]') ?? []);
          const first = controls[0], last = controls.at(-1);
          if (event.shiftKey && document.activeElement === first) { event.preventDefault(); last?.focus(); }
          if (!event.shiftKey && document.activeElement === last) { event.preventDefault(); first?.focus(); }
        }
      }}>
      <header className="composer-header"><div><h2>{initial.mode === "new" ? "New Message" : initial.mode === "forward" ? "Forward" : initial.mode === "replyAll" ? "Reply All" : "Reply"}</h2>{(initial.mode === "new" && accounts.length > 1) || identities.length > 1 || (identities.length > 0 && draft.from) ? (
        <label className="compose-from"><span>From</span>{fromAccountColor ? <span className="account-dot" aria-hidden="true" style={{ background: fromAccountColor }} /> : null}
          <select aria-label="Send From" value={draft.from ? `identity:${draft.from}` : draft.account} disabled={busy} onChange={(e) => {
            const value = e.target.value;
            if (value.startsWith("identity:")) changeFrom(value.slice("identity:".length));
            else if (value === draft.account) changeFrom(value);
            else changeAccount(value);
          }}>
            {draft.from && !identities.some((identity) => identity.address.toLowerCase() === draft.from?.toLowerCase()) ? <option value={`identity:${draft.from}`} disabled>{draft.from} (unavailable)</option> : null}
            <option value={draft.account}>{draft.account}</option>
            {identities.filter((identity) => identity.address.toLowerCase() !== draft.account.toLowerCase()).map((identity) => <option key={identity.address} value={`identity:${identity.address}`}>{identity.displayName ? `${identity.displayName} <${identity.address}>` : identity.address}</option>)}
            {initial.mode === "new" ? accounts.filter((account) => account.email !== draft.account).map((account) => <option key={account.email} value={account.email}>{account.email}</option>) : null}
          </select>
        </label>
      ) : (
        <span className="compose-from">
          From
          {fromAccountColor ? <span className="account-dot" aria-hidden="true" style={{ background: fromAccountColor }} /> : null}
          {" "}{draft.from ?? draft.account}
        </span>
      )}</div><button className="btn-icon" aria-label="Save and Close Draft" onClick={requestClose} disabled={busy}><X size={ICON_SIZE.lg} /></button></header>
      {completing ? <p className="composer-completes">Completes: <strong>{completing.title}</strong> <button type="button" className="btn-link" aria-label={`Unlink ${completing.title}`} onClick={unlinkTask} disabled={busy}>Unlink</button></p> : null}
      <div className="composer-content">
        <RecipientField id="to" label="To" value={draft.to} context={recipientContext} onCommittedChange={reportCommittedRecipients} account={draft.account} disabled={busy} labelExpanded={showBlankCopies} onLabelClick={() => setShowBlankCopies((visible) => !visible)} onChange={(value) => edit("to", value)} />
        {(["cc", "bcc"] as const).map((field) => (
          (showBlankCopies || Boolean(draft[field].trim())) && (
            <RecipientField key={field} id={field} label={field === "cc" ? "Cc" : "Bcc"} value={draft[field]} context={recipientContext} onCommittedChange={reportCommittedRecipients} account={draft.account} disabled={busy} onChange={(value) => edit(field, value)} />
          )
        ))}
        <label className="compose-field"><span>Subject</span><input aria-label="Subject" value={draft.subject} onChange={(e) => edit("subject", e.target.value)} disabled={busy} /></label>
        <ComposeBodyEditor
          ref={bodyEditor}
          initial={initial}
          attachments={draft.attachments}
          messageAppearance={messageAppearance}
          busy={busy}
          recipientTo={draft.to}
          availabilityText={availabilityText}
          expandQuotedText={expandQuotedText}
          snippets={snippets}
          onCreateSnippet={onCreateSnippet}
          onUpdateSnippet={onUpdateSnippet}
          onDeleteSnippet={onDeleteSnippet}
          onChange={markChanged}
          onSelectionChange={setTextSelected}
          onError={setError}
          onAttachImage={attachInlineImage}
          onRemoveImage={removeInlineImage}
          readInlineImage={readInlineImage}
          writingTools={isReply ? writingTools : null}
        />
        {replyAssistInstruction && !replyAssistAvailable ? (
          <p className="reply-assist-task-context"><strong>Task-derived instruction:</strong> {replyAssistInstruction}{replyAssistEnabled ? " Set up an AI provider and API key in AI settings to generate a suggestion." : null}</p>
        ) : null}
        {remote?.kind === "edited" ? (
          <div className="notice compose-remote" role="alert">
            <span>This draft was edited on another device or in another app.</span>
            <button className="btn btn-sm" onClick={() => { setRemote(null); onRemoteVersion?.(remote.draft); }}>Use Other Version</button>
            <button className="btn btn-sm" onClick={() => { setRemote(null); setError(""); overwrite(remote.draft.revision); }}>Keep This Version</button>
          </div>
        ) : status.conflict ? (
          <div className="notice compose-remote" role="alert">
            <span>This draft was also changed in another app.</span>
            <button className="btn btn-sm" disabled={busy} onClick={() => void run(async () => {
              await settled();
              const other = await mailClient.resolveDraftConflict(draft.id, true);
              if (onRemoteVersion) onRemoteVersion(other); else adopt(other);
            })}>Use Other Version</button>
            <button className="btn btn-sm" disabled={busy} onClick={() => void run(async () => {
              await flush();
              adopt(await mailClient.resolveDraftConflict(draft.id, false));
            })}>Keep This Version</button>
          </div>
        ) : remote?.kind === "removed" ? (
          <div className="notice compose-remote" role="alert">
            <span>This draft was sent or discarded on another device or in another app. Changes here can't be saved.</span>
            <button className="btn btn-sm" onClick={onClose}>Close</button>
          </div>
        ) : null}
        {error && !remote && <div className="notice compose-error" role="alert">{error} <button className="btn btn-sm" onClick={() => void run(async () => { await flush(); })}>Try Again</button></div>}
        {reviewEnabled && reviewOpen ? (
          <DraftReviewSection actions={draftReview} account={draft.account} goal={reviewGoal} onGoalChange={setReviewGoal} enabled available={Boolean(review?.available)} onOpenSettings={review?.onOpenSettings} onOpenWritingProfile={review?.onOpenWritingProfile} onClose={() => setReviewOpen(false)} onApplied={revealReviewedDraft} />
        ) : null}
      </div>
      {!isReply ? writingTools : null}
      {/* Outside the scrolling body so a new attachment shows beside the Attach button, not below the signature. */}
      {draft.attachments.some((attachment) => !attachment.inline) && <ul className="attachment-list" aria-label="Attachments">{draft.attachments.filter((attachment) => !attachment.inline).map((a) => <li key={a.id}><span>{a.name} <small>{Math.ceil(a.size / 1024)} KB · {a.ready ? "Ready" : a.messageId ? "Download required" : "Attached on another device · Attach it again here"}</small></span>{!a.ready && a.messageId && <button className="btn btn-sm" disabled={busy} onClick={() => void run(async () => { await flush(); const next = await mailClient.fetchAttachment(draft.id, a.id); replaceDraft(next); })}>Download</button>}<button className="btn-icon btn-icon-sm" aria-label={`Remove ${a.name}`} disabled={busy} onClick={() => void run(async () => { await flush(); const next = await mailClient.removeAttachment(draft.id, a.id); replaceDraft(next); })}><X size={ICON_SIZE.sm} /></button></li>)}</ul>}
      {showSigningToggle && signingHint && <div className="compose-signing-hint" id={signingHintId}>
        {signingHint}
        {blocked && effectiveSign && <> <button type="button" className="btn btn-sm" disabled={busy} onClick={toggleSign}>Turn Off Signing for This Message</button></>}
      </div>}
      <footer>
        <ComposeSendActions busy={busy} onSend={() => send()} onSchedule={openSchedule} onSendAndArchive={onSendAndArchive} />
        <button className="btn-icon" onClick={attach} disabled={busy} aria-label="Attach Files" title={`Attach Files (${formatShortcut("Mod+Shift+a")})`} aria-keyshortcuts="Meta+Shift+A Control+Shift+A"><Paperclip size={ICON_SIZE.lg} /></button>
        {showSigningToggle ? <>
          <button type="button" className="btn btn-sm compose-signing-toggle" aria-pressed={effectiveSign} aria-label="Sign Message" aria-describedby={signingHint ? signingHintId : undefined} title={warning || "Sign this message with S/MIME"} disabled={busy || blocked} onClick={toggleSign}>
            <Lock size={ICON_SIZE.md} aria-hidden="true" /> Sign
          </button>
        </> : null}
        <div className="compose-draft-status">
          <span className="save-status" role="status" title={status.detail}>{status.text}</span>
          <button className="btn-icon" disabled={busy} aria-label="Discard Draft" onClick={discard}><Trash size={ICON_SIZE.lg} /></button>
        </div>
      </footer>
      <p className="compose-note">
        {textSelected
          ? <FormattingHints />
          : <span className="compose-idle-note">Send has a 10-second undo window. <ComposeShortcutHints /></span>}
        {!("__TAURI_INTERNALS__" in window) && " Browser preview: delivery and attachments are simulated."}
      </p>
      {signaturesOpen && signatures ? <Modal title="Manage Signatures" className="signature-dialog" onClose={() => setSignaturesOpen(false)}><div className="signature-form"><SignaturesSettings library={signatures} accounts={accounts} /></div></Modal> : null}
      {scheduleOpen && <ScheduleSendPicker onClose={() => setScheduleOpen(false)} onSchedule={async (selection) => {
        if (busyRef.current) throw new Error("Finish the current composer action first");
        busyRef.current = true; setBusy(true);
        try { const saved = await flush(); const item = await mailClient.scheduleDraft(saved.id, saved.revision, selection); setScheduleOpen(false); onQueued(item); }
        finally { busyRef.current = false; if (mounted.current) setBusy(false); }
      }} />}
      {replyAssistOpen ? (
        <Modal title="Reply Assist" className="reply-assist-modal" backdropClassName="reply-assist-backdrop" initialFocusRef={replyInstructionInput} onClose={() => { setReplyAssistOpen(false); setConfirmAddToExisting(false); }}>
          <div className="reply-assist-panel">
            <label>
              <span>Optional Short Instruction</span>
              <input
                ref={replyInstructionInput}
                value={replyInstruction}
                placeholder="e.g. Accept and ask for available times"
                onChange={(event) => setReplyInstruction(event.target.value)}
              />
            </label>
            <div className="reply-assist-intents" role="group" aria-label="Reply intent">
              {([
                ["Answer questions", "Answer the sender's questions with facts from the conversation. Flag any question I still need to answer."],
                ["Decline", "Decline the request politely and briefly. Avoid inventing a reason."],
                ["Ask for clarification", "Ask a concise question about the information needed before I can respond."],
              ] as const).map(([label, instruction]) => <button className="btn btn-sm" type="button" key={label} onClick={() => setReplyInstruction(instruction)}>{label}</button>)}
            </div>
            {replyAssistInstruction ? <p className="reply-assist-task-context"><strong>Task-derived instruction:</strong> {replyAssistInstruction}</p> : null}
            {replyAssistContext ? (
              <details open className="reply-assist-context">
                <summary>Exact context sent to {readAiProvider()}</summary>
                <div className="reply-assist-context-body">
                  {replyProfile ? <section aria-label="Writing Profile sent with reply">
                    <p><strong>Writing Profile</strong></p>
                    {replyProfile.aboutYou ? <><p>About You</p><pre>{replyProfile.aboutYou}</pre></> : null}
                    {replyProfile.reviewInstructions ? <><p>Review Instructions</p><pre>{replyProfile.reviewInstructions}</pre></> : null}
                  </section> : null}
                  <p><strong>Subject:</strong> {replyAssistContext.subject}</p>
                  {replyAssistContext.messages.map((message) => (
                    <article key={message.id}>
                      {replyAssistContext.sourceMessageId === message.id ? <p><strong>Replying to this message</strong></p> : null}
                      <p><strong>From:</strong> {message.sender}</p>
                      <p><strong>Date:</strong> {message.sentAt}</p>
                      <pre>{message.bodyText}</pre>
                    </article>
                  ))}
                </div>
              </details>
            ) : null}
            {confirmAddToExisting ? (
              <div className="reply-assist-confirm" role="alert">
                <span>Your reply already contains text. The suggestion will be added above it without replacing anything.</span>
                <button type="button" className="btn" onClick={() => setConfirmAddToExisting(false)}>Cancel</button>
                <button type="button" className="btn btn-primary" onClick={() => void generateReply(true)}>Add Anyway</button>
              </div>
            ) : null}
            {replyAssistError ? <div className="notice compose-error" role="alert">{replyAssistError}</div> : null}
            <div className="reply-assist-actions">
      <AiCancelButton owner={draft.id} command="ai_generate_reply" />
              <button
                type="button"
                className="btn btn-primary"
                disabled={replyAssistBusy || !replyAssistContext || confirmAddToExisting}
                onClick={() => void generateReply()}
              >
                <Sparkles size={ICON_SIZE.md} />{replyAssistBusy ? "Preparing…" : "Generate Draft"}
              </button>
              <span>The suggestion is never sent automatically.</span>
            </div>
          </div>
        </Modal>
      ) : null}
  </div>;
});

function replyBodyHasAuthoredContent(body: string): boolean {
  const quoteStart = body.search(/\n\nOn [\s\S]*? wrote:\n/);
  return (quoteStart >= 0 ? body.slice(0, quoteStart) : body).trim().length > 0;
}
