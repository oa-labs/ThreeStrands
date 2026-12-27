import { useEffect, useState } from "react";
import { formatDateTime } from "./dateFormatting";
import { parseAddress, splitAddressList } from "./emailAddress";
import { errorMessage } from "./errors";
import { APPROVAL_ARMING_DELAY_MS } from "./McpApprovalSheet";
import type { McpApprovalDecision, McpProposal } from "./mcpSettings";

/** The staged payload as a plain record; nested `fields`/`metadata` shapes merge over the top level. */
function payloadRecord(proposal: McpProposal): Record<string, unknown> {
  let value: unknown = proposal.payloadJson;
  if (typeof value === "string") {
    try {
      value = JSON.parse(value) as unknown;
    } catch {
      return {};
    }
  }
  if (typeof value !== "object" || value === null || Array.isArray(value)) return {};
  const record = value as Record<string, unknown>;
  const merged: Record<string, unknown> = { ...record };
  for (const key of ["fields", "metadata"] as const) {
    const nested = record[key];
    if (typeof nested === "object" && nested !== null && !Array.isArray(nested)) {
      Object.assign(merged, nested as Record<string, unknown>);
    }
  }
  return merged;
}

function payloadString(payload: Record<string, unknown>, key: string): string | null {
  const value = payload[key];
  return typeof value === "string" && value.length > 0 ? value : null;
}

function payloadStringList(payload: Record<string, unknown>, key: string): string[] {
  const value = payload[key];
  if (!Array.isArray(value)) return [];
  return value.filter((item): item is string => typeof item === "string");
}

/** Mirrors the approval sheet: plain dates stay plain, timestamps show in local time. */
function formatTimestamp(value: string | null): string | null {
  if (!value) return null;
  if (/^\d{4}-\d{2}-\d{2}$/.test(value)) return value;
  const time = new Date(value);
  return Number.isNaN(time.getTime()) ? value : formatDateTime(time);
}

function kindLabel(kind: McpProposal["kind"]): string {
  return kind === "send_draft" ? "Send Draft" : "Calendar Invite";
}

function RecipientRow({
  label,
  value,
  fresh,
}: {
  label: string;
  value: string | null;
  fresh: Set<string>;
}) {
  const segments = splitAddressList(value ?? "");
  if (segments.length === 0) return null;
  return (
    <div>
      <dt>{label}</dt>
      <dd>
        {segments.map((segment, index) => {
          const parsed = parseAddress(segment);
          const email = parsed.email.trim().toLocaleLowerCase();
          const display =
            parsed.name && parsed.name !== parsed.email
              ? `${parsed.name} <${parsed.email}>`
              : parsed.email || segment.trim();
          const chip = fresh.has(email) ? (
            <span key={`${index}-${email}`} className="mcp-approval-new-recipient">
              {display} (new)
            </span>
          ) : (
            <span key={`${index}-${email}`}>{display}</span>
          );
          return (
            <span key={`wrap-${index}`}>
              {index > 0 ? ", " : null}
              {chip}
            </span>
          );
        })}
      </dd>
    </div>
  );
}

/**
 * Center detail for one staged connected-assistant proposal. Send and
 * Send Invitation stay disabled until the arming delay passes for this
 * proposal id, so input already under way cannot land on them. Nothing
 * here approves by keyboard default: the workspace binds only `x`
 * (decline) for these proposals.
 */
export function McpProposalDetail({
  proposal,
  busy,
  showAccount,
  onResolve,
  onOpenDraft,
}: {
  proposal: McpProposal;
  busy: boolean;
  showAccount: boolean;
  onResolve(id: string, decision: McpApprovalDecision): Promise<boolean | void> | boolean | void;
  onOpenDraft?(draftId: string): void;
}) {
  const [armed, setArmed] = useState(false);
  const [resolving, setResolving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    setArmed(false);
    setError(null);
    setResolving(false);
    const timer = window.setTimeout(() => setArmed(true), APPROVAL_ARMING_DELAY_MS);
    return () => window.clearTimeout(timer);
  }, [proposal.id]);

  const payload = payloadRecord(proposal);
  const isSend = proposal.kind === "send_draft";
  const effectiveBusy = busy || resolving;
  const draftId = payloadString(payload, "draftId");
  const canEditInComposer = Boolean(draftId && onOpenDraft);

  const runResolve = async (decision: McpApprovalDecision): Promise<boolean> => {
    if (resolving) return false;
    setResolving(true);
    setError(null);
    try {
      const result = await onResolve(proposal.id, decision);
      if (result === false) {
        setResolving(false);
        return false;
      }
      return true;
    } catch (reason: unknown) {
      setError(errorMessage(reason));
      setResolving(false);
      return false;
    }
  };

  const editInComposer = async () => {
    if (!draftId || !onOpenDraft) return;
    const ok = await runResolve("edit_in_composer");
    if (ok) onOpenDraft(draftId);
  };

  const fresh = new Set(
    payloadStringList(payload, "newRecipients").map((email) => email.toLocaleLowerCase()),
  );
  const from = payloadString(payload, "from");
  const subject = payloadString(payload, "subject");
  const bodyText = payloadString(payload, "bodyText");
  const bodyTruncated = payload["bodyTruncated"] === true;
  const attachmentNames = payloadStringList(payload, "attachmentNames");
  const scheduleSummary = payloadString(payload, "scheduleSummary");
  const schedule = payload["schedule"];
  const scheduleText =
    scheduleSummary ??
    (typeof schedule === "object" && schedule !== null && !Array.isArray(schedule)
      ? (() => {
          const record = schedule as Record<string, unknown>;
          const localTime = typeof record["localTime"] === "string" ? record["localTime"] : null;
          const timeZone = typeof record["timeZone"] === "string" ? record["timeZone"] : null;
          return localTime ? `Scheduled for ${localTime}${timeZone ? ` (${timeZone})` : ""}` : null;
        })()
      : null);
  const archiveOnSend = payload["archiveOnSend"] === true;

  const calendarTitle = payloadString(payload, "title") ?? proposal.title;
  const calendarId = payloadString(payload, "calendarId");
  const calendarAccount = payloadString(payload, "accountId") ?? proposal.accountId;
  const start = formatTimestamp(payloadString(payload, "start"));
  const end = formatTimestamp(payloadString(payload, "end"));
  const location = payloadString(payload, "location");
  const guests = payloadStringList(payload, "attendees");
  const descriptionText = payloadString(payload, "descriptionText");
  const descriptionTruncated = payload["descriptionTruncated"] === true;

  const created = formatTimestamp(proposal.createdAt);
  const expires = formatTimestamp(proposal.expiresAt);

  return (
    <article className="assistant-proposal-card selected" aria-label={proposal.title}>
      <header className="assistant-proposal-header">
        <span className="assistant-kind-badge">{kindLabel(proposal.kind)}</span>
        <span className="assistant-meta-sep" aria-hidden="true">·</span>
        <span className="assistant-sender-label">{proposal.clientName}</span>
        {proposal.clientVersion ? (
          <>
            <span className="assistant-meta-sep" aria-hidden="true">·</span>
            <span>{proposal.clientVersion}</span>
          </>
        ) : null}
        {proposal.tokenLabel ? (
          <>
            <span className="assistant-meta-sep" aria-hidden="true">·</span>
            <span>{proposal.tokenLabel}</span>
          </>
        ) : null}
        {showAccount ? (
          <>
            <span className="assistant-meta-sep" aria-hidden="true">·</span>
            <span className="assistant-account-label">{proposal.accountId}</span>
          </>
        ) : null}
        {created ? (
          <>
            <span className="assistant-meta-sep" aria-hidden="true">·</span>
            <span>Created {created}</span>
          </>
        ) : null}
        {expires ? (
          <>
            <span className="assistant-meta-sep" aria-hidden="true">·</span>
            <span>Expires {expires}</span>
          </>
        ) : null}
      </header>

      <h3 className="assistant-proposal-subject">{proposal.title}</h3>
      {proposal.reason ? <p className="assistant-card-reason">{proposal.reason}</p> : null}

      {isSend ? (
        <>
          <dl className="mcp-approval-details">
            <div>
              <dt>From</dt>
              <dd>{from ?? proposal.accountId}</dd>
            </div>
            <RecipientRow label="To" value={payloadString(payload, "to")} fresh={fresh} />
            <RecipientRow label="Cc" value={payloadString(payload, "cc")} fresh={fresh} />
            <RecipientRow label="Bcc" value={payloadString(payload, "bcc")} fresh={fresh} />
            {subject ? (
              <div>
                <dt>Subject</dt>
                <dd>{subject}</dd>
              </div>
            ) : null}
            {attachmentNames.length > 0 ? (
              <div>
                <dt>Attachments</dt>
                <dd>
                  {attachmentNames.length} {attachmentNames.length === 1 ? "attachment" : "attachments"}
                  {": "}
                  {attachmentNames.join(", ")}
                </dd>
              </div>
            ) : null}
            {scheduleText || archiveOnSend ? (
              <div>
                <dt>Delivery</dt>
                <dd>
                  {scheduleText ?? ""}
                  {scheduleText && archiveOnSend ? " · Archive on send" : ""}
                  {!scheduleText && archiveOnSend ? "Archive on send" : ""}
                </dd>
              </div>
            ) : null}
          </dl>
          {bodyText ? (
            <div className="mcp-approval-body">
              <pre>
                {bodyText}
                {bodyTruncated ? "…" : ""}
              </pre>
              {bodyTruncated ? <p className="settings-hint">Long message: the rest is hidden.</p> : null}
            </div>
          ) : null}
          {fresh.size > 0 ? (
            <p className="settings-hint">Recipients marked (new) aren’t in this conversation yet.</p>
          ) : null}
        </>
      ) : (
        <>
          <dl className="mcp-approval-details">
            <div>
              <dt>Calendar</dt>
              <dd>{calendarId ? `${calendarAccount} · ${calendarId}` : calendarAccount}</dd>
            </div>
            <div>
              <dt>Title</dt>
              <dd>{calendarTitle}</dd>
            </div>
            {start ? (
              <div>
                <dt>Start</dt>
                <dd>{start}</dd>
              </div>
            ) : null}
            {end ? (
              <div>
                <dt>End</dt>
                <dd>{end}</dd>
              </div>
            ) : null}
            {location ? (
              <div>
                <dt>Location</dt>
                <dd>{location}</dd>
              </div>
            ) : null}
            {guests.length > 0 ? (
              <div>
                <dt>Guests</dt>
                <dd>{guests.join(", ")}</dd>
              </div>
            ) : null}
          </dl>
          {descriptionText ? (
            <div className="mcp-approval-body">
              <pre>
                {descriptionText}
                {descriptionTruncated ? "…" : ""}
              </pre>
              {descriptionTruncated ? <p className="settings-hint">Long note: the rest is hidden.</p> : null}
            </div>
          ) : null}
        </>
      )}

      {error ? (
        <p className="form-error" role="alert">
          {error}
        </p>
      ) : null}

      <div className="assistant-card-actions">
        <button
          type="button"
          className="btn btn-primary"
          disabled={effectiveBusy || !armed}
          onClick={() => void runResolve("approved")}
        >
          {resolving ? "Working…" : isSend ? "Send" : "Send Invitation"}
        </button>
        {isSend ? (
          <button
            type="button"
            className="btn"
            disabled={effectiveBusy || !canEditInComposer}
            onClick={() => void editInComposer()}
          >
            Edit in Composer
          </button>
        ) : null}
        <button type="button" className="btn" disabled={effectiveBusy} onClick={() => void runResolve("declined")}>
          Don't Send
        </button>
      </div>
    </article>
  );
}
