import { listen } from "@tauri-apps/api/event";
import { useEffect, useEffectEvent, useId, useMemo, useState } from "react";
import { ChevronDown, ChevronRight, Eye, Globe, Link2, Mail, Reply, Shield, ShieldAlert, ShieldCheck, TriangleAlert, UserCheck, UserRound } from "lucide-react";
import type { Message, MessageTrust, SenderFamiliarity, SenderHistory, SenderRule, SplitInbox } from "./domain";
import { parseAddress } from "./emailAddress";
import { mailClient } from "./data/client";
import { ContextRow, ContextSection, RecentEmailsSection, type RecentEmailItem } from "./ContextSections";
import { MoreActionsMenu, type MoreAction } from "./MoreActionsMenu";
import { HoverTooltip } from "./AppChrome";
import { ICON_SIZE } from "./iconSizes";
import type { PriorThreadText } from "./quotedHistory";
import { errorMessage, logBackgroundFailure } from "./errors";
import { analyzeLinks, matchingRule, matchingSplit, SENDER_HISTORY_LIMIT, smimeFinding, trustReport, type TrustFinding, type TrustLink, type TrustReport } from "./senderSignals";
import { SmimeCertificateDialog } from "./SmimeCertificateDialog";

/** The bulk sender a Sender section is about. */
export type SenderTarget = { accountId: string; email: string; name: string };

/** The one-click decisions the Sender section offers, supplied by the app. */
export type SenderActions = {
  /** Split inboxes across accounts; one that already takes the sender's mail replaces New Split. */
  splits: SplitInbox[];
  /** Opens the unsubscribe confirmation; absent when the message offers no unsubscribe option. */
  onUnsubscribe?(): void;
  /** Archives the conversations, with Undo. */
  onArchiveThreads(ids: string[]): void;
  /** Opens the New Split dialog for the sender. */
  onNewSplit(target: SenderTarget): void;
  /** Muted senders across accounts; one that covers the sender replaces Mute with Unmute. */
  rules: SenderRule[];
  /** Opens the Mute dialog, offering to archive the conversations still in the Inbox. */
  onMute(target: SenderTarget, inboxThreadIds: string[]): void;
  onUnmute(rule: SenderRule): void;
};

/**
 * What the user has received from a bulk sender in this account, reloaded
 * when the open conversation changes. `settled` turns true once the read
 * finishes, so the panel can wait for it rather than reorder rows; a failed
 * read leaves `history` null.
 */
export function useSenderHistory(target: SenderTarget | null, threadId: string) {
  const accountId = target?.accountId ?? "";
  const email = target?.email ?? "";
  const [state, setState] = useState<{ key: string; history: SenderHistory | null } | null>(null);
  const key = `${accountId}\n${email}\n${threadId}`;
  useEffect(() => {
    if (!email) return;
    let active = true;
    mailClient.senderHistory(accountId, email, SENDER_HISTORY_LIMIT)
      .then((loaded) => { if (active) setState({ key, history: loaded }); })
      .catch((reason: unknown) => {
        // The history is supplementary; a failed read leaves its rows out.
        if (active) setState({ key, history: null });
        logBackgroundFailure("Sender history")(reason);
      });
    return () => { active = false; };
  }, [accountId, email, key]);
  const settled = Boolean(email) && state?.key === key;
  return { history: settled ? state.history : null, settled };
}

/** Recent emails with account-scoped actions and current status for a bulk sender. */
export function SenderRecentEmails({ target, history, actions, items, onOpenThread }: {
  target: SenderTarget;
  history: SenderHistory | null;
  actions: SenderActions;
  items: RecentEmailItem[];
  onOpenThread(id: string): void;
}) {
  const { accountId, email } = target;
  // Hides Archive once used; the panel remounts this for the next conversation.
  const [archived, setArchived] = useState(false);
  const split = matchingSplit(actions.splits, accountId, email);
  const rule = matchingRule(actions.rules, accountId, email);
  const inbox = archived || !history ? [] : history.inboxThreadIds;
  const menuActions: MoreAction[] = [];
  // A single conversation can be archived from the reader.
  if (inbox.length > 1) {
    menuActions.push({
      label: `Archive ${inbox.length} conversations in Inbox`,
      onSelect: () => { setArchived(true); actions.onArchiveThreads(inbox); },
    });
  }
  menuActions.push(rule
    ? { label: "Unmute", onSelect: () => actions.onUnmute(rule) }
    : { label: "Mute…", onSelect: () => actions.onMute(target, inbox) });
  if (!split) menuActions.push({ label: "New Split…", onSelect: () => actions.onNewSplit(target) });
  if (actions.onUnsubscribe) menuActions.push({ label: "Unsubscribe", onSelect: actions.onUnsubscribe });

  return (
    <RecentEmailsSection
      items={items}
      onOpenThread={onOpenThread}
      showMoreInFooter
      actions={<MoreActionsMenu label="Sender actions" actions={menuActions} compact />}
      note={rule || split ? <>
        {rule ? <span title={rule.matchKind === "domain" ? `Muted, with everyone at ${rule.matchValue}` : undefined}>Muted</span> : null}
        {split ? <span>Sorted into {split.name}</span> : null}
      </> : null}
    />
  );
}

const FINDING_ICONS: Record<TrustFinding["kind"], typeof Shield> = {
  authentication: Shield,
  smime: Shield,
  replyTo: Reply,
  mismatch: Link2,
  link: Link2,
  sites: Link2,
  tracking: Eye,
  impersonation: UserRound,
  lookalike: Globe,
  subject: Mail,
  attachment: Shield,
  history: UserRound,
  delivery: UserCheck,
};

function findingIcon(finding: TrustFinding) {
  if (finding.tone === "warning") return <TriangleAlert size={ICON_SIZE.sm} />;
  const Icon = finding.tone !== "verified" ? FINDING_ICONS[finding.kind]
    : finding.kind === "history" ? UserCheck : ShieldCheck;
  return <Icon size={ICON_SIZE.sm} />;
}

/**
 * One Trust finding as a context row: link findings offer Show link, and an
 * S/MIME finding with a certificate offers View certificate, which owns the
 * dialog's open state so every surface showing the row can open it.
 */
function TrustRow({ finding, onShowLink }: { finding: TrustFinding; onShowLink?: (link: TrustLink) => void }) {
  const [certificateOpen, setCertificateOpen] = useState(false);
  const link = finding.link;
  const verdict = finding.smime;
  const trailing = verdict?.certificate
    ? <button type="button" className="btn-link" onClick={() => setCertificateOpen(true)}>View certificate</button>
    : link && onShowLink ? <button type="button" className="btn-link" onClick={() => onShowLink(link)}>Show link</button> : undefined;
  return (
    <>
      <ContextRow
        className={finding.tone === "warning" ? "context-row-warning" : finding.tone === "verified" ? "context-row-verified" : undefined}
        icon={findingIcon(finding)}
        title={finding.title}
        detail={finding.detail}
        trailing={trailing}
      />
      {certificateOpen && verdict ? <SmimeCertificateDialog verdict={verdict} onClose={() => setCertificateOpen(false)} /> : null}
    </>
  );
}

/** One Trust finding as a context row; link findings offer Show link. */
export function trustRow(finding: TrustFinding, onShowLink?: (link: TrustLink) => void) {
  return <TrustRow key={finding.key} finding={finding} onShowLink={onShowLink} />;
}

/** The one-line summary of what Details holds, such as "Sender checks · 3 sites · 1 tracking image". */
function detailsSummary(details: TrustFinding[]): string {
  return details.map((finding) => {
    if (finding.kind === "authentication") return "Sender checks";
    if (finding.kind === "smime") return "S/MIME";
    if (finding.kind === "replyTo") return "Reply-To";
    if (finding.kind === "sites") return finding.title.replace(/^Links open /, "");
    return finding.title;
  }).join(" · ");
}

/**
 * Explicitly checks a message's sender signatures when the Verify
 * Sender Signatures setting skipped the automatic check. The
 * refreshed trust read (automatic, now returning the stored verdict)
 * replaces the report through the same refresh the sender-feedback
 * actions use.
 */
function CheckSenderSignatures({ messageId }: { messageId: string }) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const check = async () => {
    setBusy(true);
    setError(null);
    try {
      await mailClient.checkMessageTrust(messageId);
      window.dispatchEvent(new Event(SENDER_FEEDBACK_CHANGED));
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="context-sender-actions">
      <button type="button" className="btn btn-sm" disabled={busy} onClick={() => { void check(); }}>
        {busy ? "Checking…" : "Check Sender Signatures"}
      </button>
      {error ? <p role="alert">Couldn’t check sender signatures: {error}</p> : null}
    </div>
  );
}

/** The folded Details under a trust report: sender checks, sites, and tracking. */
export function TrustDetails({ details, messageId, unchecked = false }: { details: TrustFinding[]; messageId?: string; unchecked?: boolean }) {
  const [open, setOpen] = useState(false);
  const id = useId();
  const showCheck = unchecked && Boolean(messageId);
  // With nothing left to fold (the not-checked row moved up into the
  // section's rows), the explicit-check button still belongs here.
  if (details.length === 0 && !showCheck) return null;
  return (
    <div className="context-trust-details">
      {details.length > 0 ? <>
        <button type="button" className="context-trust-details-toggle" aria-expanded={open} aria-controls={id} onClick={() => setOpen(!open)}>
          <span className="context-row-glyph" aria-hidden="true">{open ? <ChevronDown size={ICON_SIZE.xs} /> : <ChevronRight size={ICON_SIZE.xs} />}</span>
          <span className="context-trust-details-label">Details</span>
          <span className="context-trust-details-summary">{detailsSummary(details)}</span>
        </button>
        <div id={id} hidden={!open}>{details.map((finding) => trustRow(finding))}</div>
      </> : null}
      {showCheck && messageId ? <CheckSenderSignatures key={`check-${messageId}`} messageId={messageId} /> : null}
    </div>
  );
}

type TrustReads = { key: string; trust: MessageTrust | null; familiarity: SenderFamiliarity | null };

/**
 * Reads still in flight, shared so the reader header and the Trust section
 * opening the same message ask once. Settled reads are not kept, so a later
 * look sees current history.
 */
const pendingTrustReads = new Map<string, Promise<TrustReads>>();
const SENDER_FEEDBACK_CHANGED = "threestrands:sender-feedback-changed";

function readTrust(message: Message, key: string): Promise<TrustReads> {
  const pending = pendingTrustReads.get(key);
  if (pending) return pending;
  const from = parseAddress(message.sender);
  const failed = (what: string) => (reason: unknown) => {
    logBackgroundFailure(what)(reason);
    return null;
  };
  const read = Promise.all([
    mailClient.messageTrust(message.id).catch(failed("Message trust")),
    mailClient.senderFamiliarity(message.id, from.email, from.name).catch(failed("Sender familiarity")),
  ]).then(([trust, familiarity]) => ({ key, trust, familiarity }))
    .finally(() => pendingTrustReads.delete(key));
  pendingTrustReads.set(key, read);
  return read;
}

/**
 * The trust report (only cached S/MIME for a connected sender), or null until both of
 * its reads finish (so nothing appears and then reorders) or while
 * `enabled` is false. The reader header and the Trust section both use it,
 * so they always agree.
 */
export function useTrustReport({ message, subject, bulk, prior, enabled = true, signatureOnly = false }: {
  signatureOnly?: boolean;
  message: Message;
  subject: string;
  bulk: boolean;
  prior?: PriorThreadText;
  enabled?: boolean;
}): TrustReport | null {
  const [reads, setReads] = useState<TrustReads | null>(null);
  const [revision, setRevision] = useState(0);
  const key = `${signatureOnly ? "signature" : "all"}\n${message.id}\n${message.sender}`;
  useEffect(() => {
    const refresh = () => { pendingTrustReads.clear(); setRevision((value) => value + 1); };
    let active = true;
    let stop: (() => void) | undefined;
    window.addEventListener(SENDER_FEEDBACK_CHANGED, refresh);
    if ("__TAURI_INTERNALS__" in window) {
      void listen("replicated-sync-status", refresh).then((unlisten) => {
        if (active) stop = unlisten;
        else unlisten();
      }).catch(logBackgroundFailure("Sender confirmation sync listener"));
    }
    return () => { active = false; stop?.(); window.removeEventListener(SENDER_FEEDBACK_CHANGED, refresh); };
  }, []);
  // `key` covers the message fields the reads use, so the message itself is not a trigger.
  const loadTrust = useEffectEvent(async (): Promise<TrustReads> => {
    if (!signatureOnly) return readTrust(message, key);
    // A connected From address skips automatic sender checks. Read only
    // local evidence, including the root MIME shape for an unchecked signature.
    const trust = await mailClient.cachedMessageTrust(message.id).catch(logBackgroundFailure("Cached signature"));
    return { key, trust: trust ?? null, familiarity: null };
  });
  useEffect(() => {
    if (!enabled) return;
    let active = true;
    void loadTrust().then((loaded) => { if (active) setReads(loaded); });
    return () => { active = false; };
  }, [enabled, key, revision]);
  const links = useMemo(() => enabled && !signatureOnly ? analyzeLinks(message.bodyHtml, prior) : null, [enabled, signatureOnly, message.bodyHtml, prior]);
  return useMemo(() => {
    if (!enabled || reads?.key !== key) return null;
    if (signatureOnly) {
      const verdict = reads.trust?.smime;
      if (!verdict) return null;
      const finding = smimeFinding(verdict, parseAddress(message.sender).email.toLocaleLowerCase());
      return {
        summary: finding.tone === "warning" ? "careful" as const : null,
        rows: [finding], details: [], unchecked: verdict.status === "notChecked",
      };
    }
    if (!links) return null;
    return trustReport({ messageId: message.id, trust: reads.trust, links, familiarity: reads.familiarity, sender: message.sender, subject, attachments: message.attachments ?? [], bulk, sentAt: message.sentAt });
  }, [enabled, signatureOnly, links, reads, key, message.id, message.sender, message.sentAt, message.attachments, subject, bulk]);
}

/**
 * A user assertion about this request, with an explicit scope and reversible
 * storage. `compact` leaves out the list of remembered senders, for the
 * warning above the message body.
 */
export function SenderFeedback({ messageId, feedback, compact = false, inSpam, onMarkSpam, onNotSpam }: { messageId: string; feedback: NonNullable<TrustReport["feedback"]>; compact?: boolean } & SpamActions) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const save = async (forgetId?: string) => {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      if (forgetId) await mailClient.forgetSenderDelivery(forgetId);
      else await mailClient.confirmSenderDelivery(messageId, feedback.linkOrigins);
      window.dispatchEvent(new Event(SENDER_FEEDBACK_CHANGED));
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setBusy(false);
    }
  };
  const matchingId = feedback.matching?.id;
  const scopeId = useId();
  const scope = feedback.authenticated ? `Trust ${matchingId || feedback.covered ? "applies" : "will apply"} to this sending address and its current link destinations for this mail account for a year.${feedback.replyTo ? ` Includes replies to ${feedback.replyTo}.` : ""} Authentication failures and suspicious links still warn.`
    : "Confirmation applies to this email only. Authentication failures and suspicious links still warn.";
  const actionLabel = !feedback.authenticated ? "Confirm This Email" : compact ? "Trust This Sender" : "Trust This Address for This Account";
  const trustLabel = busy ? "Saving…" : actionLabel;
  const trustButton = <button type="button" className={`btn btn-sm${compact ? "" : " btn-wrap"}`} aria-describedby={scopeId} disabled={busy} onClick={() => { void save(); }}>{trustLabel}</button>;
  const hasActions = Boolean((inSpam ? onNotSpam : onMarkSpam) || matchingId || !feedback.covered);
  return (
    <div className="context-sender-feedback">
      {hasActions ? (
        <div className="context-sender-actions">
          <SpamActionButton inSpam={inSpam} onMarkSpam={onMarkSpam} onNotSpam={onNotSpam} />
          {matchingId
            ? <button type="button" className="btn btn-sm" disabled={busy} onClick={() => { void save(matchingId); }}>Forget Confirmation</button>
            : feedback.covered ? null
            : compact ? <HoverTooltip label={actionLabel} hint={scope} hintId={scopeId} placement="bottom">{trustButton}</HoverTooltip> : trustButton}
        </div>
      ) : null}
      {compact ? null : <p id={scopeId} className="context-sender-feedback-scope">{scope}</p>}
      {!compact && !matchingId && feedback.patterns.length > 0 ? (
        <details>
          <summary>Remembered Senders</summary>
          {feedback.patterns.map((pattern) => <div className="context-sender-actions" key={pattern.id}><span>{pattern.senderEmail}</span><button type="button" className="btn btn-sm" disabled={busy} aria-label={`Forget Confirmation for ${pattern.senderEmail}`} onClick={() => { void save(pattern.id); }}>Forget</button></div>)}
        </details>
      ) : null}
      {error ? <p role="alert">Couldn’t save sender feedback: {error}</p> : null}
    </div>
  );
}

/**
 * Sender checks for the latest message from someone else when nothing warns:
 * a remembered confirmation to forget, a request whose Reply-To may need a
 * confirmation, or bulk mail from anyone but a known sender. Warnings live
 * in the reader, where the badge beside the sender and the banner above the
 * body name them and the badge's details offer the trust action; a known
 * sender's shield offers its details the same way. Rows give the sender's
 * history with the user; sender checks, the sites links open, and tracking
 * images fold under Details. Links are read only from the part shown before
 * folded quoted history; `prior` is the conversation text before the
 * message, as the reader folds it.
 */
export function TrustSection({ message, subject, bulk, prior, onShowLink }: {
  message: Message;
  subject: string;
  bulk: boolean;
  prior?: PriorThreadText;
  onShowLink?(link: TrustLink): void;
}) {
  const report = useTrustReport({ message, subject, bulk, prior });
  if (!report || report.summary === "careful") return null;
  // An unchecked message keeps the section, so the check can always be asked for.
  if (!report.unchecked) {
    if (report.rows.length === 0 && report.details.length === 0) return null;
    if (!report.feedback?.relevant && (report.summary === "known" || (!bulk && !report.summary))) return null;
  }
  return (
    // The id keeps the collapse state the section had under its earlier Trust title.
    <ContextSection
      id="trust"
      className="context-trust"
      title="Sender checks"
      label="Sender checks"
      limit={report.rows.length}
      rows={report.rows.map((finding) => trustRow(finding, onShowLink))}
      closing={<><TrustDetails key={`details-${message.id}`} details={report.details} messageId={message.id} unchecked={report.unchecked} />{report.feedback?.relevant ? <SenderFeedback key={`feedback-${message.id}`} messageId={message.id} feedback={report.feedback} /> : null}</>}
    />
  );
}

/** Marks the conversation the warning sits in as spam, through the same command as the toolbar. */
export function MarkSpamButton({ onClick }: { onClick(): void }) {
  return <button type="button" className="btn btn-sm btn-danger" onClick={onClick}><ShieldAlert size={ICON_SIZE.sm} aria-hidden="true" />Mark Spam</button>;
}

/** Moves a conversation that is in Spam back to the Inbox and unblocks its sender, through the same command as the toolbar. */
export function NotSpamButton({ onClick }: { onClick(): void }) {
  return <button type="button" className="btn btn-sm" onClick={onClick}><ShieldCheck size={ICON_SIZE.sm} aria-hidden="true" />Not spam</button>;
}

/** The spam action the warning offers: Not spam in a conversation that is already in Spam, otherwise Mark Spam. */
export type SpamActions = { inSpam?: boolean; onMarkSpam?(): void; onNotSpam?(): void };

export function SpamActionButton({ inSpam, onMarkSpam, onNotSpam }: SpamActions) {
  if (inSpam) return onNotSpam ? <NotSpamButton onClick={onNotSpam} /> : null;
  return onMarkSpam ? <MarkSpamButton onClick={onMarkSpam} /> : null;
}
