import { useEffect, useRef, useState, type FormEvent } from "react";
import { Modal } from "./AppChrome";
import { errorMessage } from "./errors";
import { parseAddress, splitAddressList } from "./emailAddress";
import {
  accessLevelLabel,
  type McpAccessLevel,
  type McpApprovalDecision,
  type McpApprovalRequest,
} from "./mcpSettings";

/** Formats the invitation's start and end for the sheet. All-day
 * events carry plain dates; timed events carry RFC 3339, shown in the
 * local time the user sees elsewhere. */
function formatEventTime(metadata: Record<string, unknown> | null, key: string): string | null {
  const value = metadataString(metadata, key);
  if (value === null) return null;
  if (/^\d{4}-\d{2}-\d{2}$/.test(value)) return value;
  const time = new Date(value);
  if (Number.isNaN(time.getTime())) return value;
  return time.toLocaleString(undefined, {
    dateStyle: "medium",
    timeStyle: "short",
  });
}

function metadataBoolean(metadata: Record<string, unknown> | null, key: string): boolean {
  return metadata?.[key] === true;
}

/** The sheet's primary and declining labels per approval kind. The
 * `send` and `calendar_invitation` labels are the ones those beads
 * reuse; `new_client` follows the design doc exactly. */
function approvalLabels(kind: McpApprovalRequest["kind"]): {
  approve: string;
  decline: string;
} {
  switch (kind) {
    case "send":
      return { approve: "Send", decline: "Don't Send" };
    case "calendar_invitation":
      return { approve: "Send Invitation", decline: "Don't Send" };
    default:
      return { approve: "Allow", decline: "Don't Allow" };
  }
}

/** How long the approving button stays disabled after the sheet appears.
 * The sheet raises the window while the user may be typing or clicking
 * elsewhere, so input already under way must not land on it. */
export const APPROVAL_ARMING_DELAY_MS = 700;

function metadataString(metadata: Record<string, unknown> | null, key: string): string | null {
  if (metadata === null) return null;
  const value = metadata[key];
  return typeof value === "string" ? value : null;
}

function metadataVisibleAccounts(metadata: Record<string, unknown> | null): string[] {
  if (metadata === null) return [];
  const value = metadata["visibleAccounts"];
  if (!Array.isArray(value)) return [];
  return value.filter((item): item is string => typeof item === "string");
}

function metadataStringList(metadata: Record<string, unknown> | null, key: string): string[] {
  if (metadata === null) return [];
  const value = metadata[key];
  if (!Array.isArray(value)) return [];
  return value.filter((item): item is string => typeof item === "string");
}

/** The draft's recipients outside the conversation's participants, parsed with the composer's address parser. */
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

function isAccessLevel(value: string): value is McpAccessLevel {
  return value === "read_only" || value === "read_organize" || value === "read_organize_send";
}

/**
 * The shared MCP approval sheet. One mechanism for `new_client`, `send`,
 * and `calendar_invitation` (see `src-tauri/src/mcp/approval.rs`): the
 * host raises the window and emits the request, this sheet shows it,
 * and the decision answers every waiting tool call. There is no way
 * out except the decisions, so Escape and backdrop clicks do
 * nothing and a failed save keeps the sheet open. Nothing approves by
 * keyboard default: focus starts on the declining button, Enter does not
 * submit, and the approving button arms after a short delay. A `send`
 * sheet adds Edit in Composer as a third decision, which opens the draft
 * in the composer instead of sending it. A `calendar_invitation` sheet
 * shows the event the invitation would create or change.
 */
export function McpApprovalSheet({
  request,
  onDecide,
}: {
  request: McpApprovalRequest;
  onDecide(decision: McpApprovalDecision): Promise<void>;
}) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [armed, setArmed] = useState(false);
  const declineRef = useRef<HTMLButtonElement>(null);
  const labels = approvalLabels(request.kind);

  useEffect(() => {
    setArmed(false);
    const timer = window.setTimeout(() => setArmed(true), APPROVAL_ARMING_DELAY_MS);
    return () => window.clearTimeout(timer);
  }, [request.id]);

  const decide = async (decision: McpApprovalDecision) => {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      // The parent removes this sheet once the decision is recorded.
      await onDecide(decision);
    } catch (reason: unknown) {
      setError(errorMessage(reason));
      setBusy(false);
    }
  };

  // Enter in the sheet never approves.
  const submit = (event: FormEvent) => {
    event.preventDefault();
  };

  const accessLevel = metadataString(request.metadata, "accessLevel");
  const visibleAccounts = metadataVisibleAccounts(request.metadata);
  const clientDisplay = request.clientVersion
    ? `${request.clientName} ${request.clientVersion}`
    : request.clientName;
  const fresh = new Set(
    metadataStringList(request.metadata, "newRecipients").map((email) => email.toLocaleLowerCase()),
  );
  const subject = metadataString(request.metadata, "subject");
  const bodyText = metadataString(request.metadata, "bodyText");
  const bodyTruncated = request.metadata?.["bodyTruncated"] === true;
  const attachments = metadataStringList(request.metadata, "attachmentNames");
  const scheduleSummary = metadataString(request.metadata, "scheduleSummary");
  const archiveOnSend = request.metadata?.["archiveOnSend"] === true;
  const eventTitle = metadataString(request.metadata, "title");
  const eventWhen = (() => {
    const start = formatEventTime(request.metadata, "start");
    const end = formatEventTime(request.metadata, "end");
    if (start === null) return null;
    return end ? `${start} – ${end}` : start;
  })();
  const eventAttendees = metadataStringList(request.metadata, "attendees");
  const eventLocation = metadataString(request.metadata, "location");
  const eventDescription = metadataString(request.metadata, "descriptionText");
  const eventDescriptionTruncated = metadataBoolean(request.metadata, "descriptionTruncated");
  const isUpdate = metadataString(request.metadata, "tool") === "update_event";

  return (
    <Modal
      title={request.title}
      className="mcp-approval-modal"
      dismissible={false}
      initialFocusRef={declineRef}
      onClose={() => {}}
    >
      <form className="modal-form" onSubmit={submit}>
        <p className="modal-form-hint">{request.description}</p>
        {request.kind === "new_client" ? (
          <>
            <dl className="mcp-approval-details">
              <div>
                <dt>Client</dt>
                <dd>{clientDisplay}</dd>
              </div>
              {accessLevel && isAccessLevel(accessLevel) ? (
                <div>
                  <dt>Access level</dt>
                  <dd>{accessLevelLabel(accessLevel)}</dd>
                </div>
              ) : null}
              <div>
                <dt>Visible accounts</dt>
                <dd>{visibleAccounts.length > 0 ? visibleAccounts.join(", ") : "No accounts"}</dd>
              </div>
            </dl>
            <p className="settings-hint">
              Allow approves this connection only. You will be asked again the next time an
              assistant connects, even with the same name. Don’t Allow also saves a denial for
              this name until you use Forget in Settings → Connected Assistants.
            </p>
          </>
        ) : null}
        {request.kind === "send" ? (
          <>
            <dl className="mcp-approval-details">
              <div>
                <dt>Requested by</dt>
                <dd>{clientDisplay}</dd>
              </div>
              <div>
                <dt>From</dt>
                <dd>{metadataString(request.metadata, "from") ?? "(unknown)"}</dd>
              </div>
              <RecipientRow label="To" value={metadataString(request.metadata, "to")} fresh={fresh} />
              <RecipientRow label="Cc" value={metadataString(request.metadata, "cc")} fresh={fresh} />
              <RecipientRow label="Bcc" value={metadataString(request.metadata, "bcc")} fresh={fresh} />
              {subject ? (
                <div>
                  <dt>Subject</dt>
                  <dd>{subject}</dd>
                </div>
              ) : null}
              {scheduleSummary ? (
                <div>
                  <dt>Delivery</dt>
                  <dd>
                    {scheduleSummary}
                    {archiveOnSend ? " · Archive on send" : ""}
                  </dd>
                </div>
              ) : archiveOnSend ? (
                <div>
                  <dt>Delivery</dt>
                  <dd>Archive on send</dd>
                </div>
              ) : null}
              {attachments.length > 0 ? (
                <div>
                  <dt>Attachments</dt>
                  <dd>{attachments.join(", ")}</dd>
                </div>
              ) : null}
            </dl>
            {bodyText ? (
              <div className="mcp-approval-body">
                <pre>{bodyText}{bodyTruncated ? "…" : ""}</pre>
                {bodyTruncated ? <p className="settings-hint">Long message: the rest is hidden.</p> : null}
              </div>
            ) : null}
            {fresh.size > 0 ? (
              <p className="settings-hint">
                Recipients marked (new) aren't in this conversation yet.
              </p>
            ) : null}
            <p className="settings-hint">
              Edit in Composer opens this draft so you can change it by hand instead of sending it.
            </p>
          </>
        ) : null}
        {request.kind === "calendar_invitation" ? (
          <>
            <dl className="mcp-approval-details">
              <div>
                <dt>Requested by</dt>
                <dd>{clientDisplay}</dd>
              </div>
              <div>
                <dt>Event</dt>
                <dd>{eventTitle ?? "(Untitled event)"}</dd>
              </div>
              {eventWhen ? (
                <div>
                  <dt>When</dt>
                  <dd>{eventWhen}</dd>
                </div>
              ) : null}
              {eventLocation ? (
                <div>
                  <dt>Location</dt>
                  <dd>{eventLocation}</dd>
                </div>
              ) : null}
              {eventAttendees.length > 0 ? (
                <div>
                  <dt>Guests</dt>
                  <dd>{eventAttendees.join(", ")}</dd>
                </div>
              ) : null}
            </dl>
            {eventDescription ? (
              <div className="mcp-approval-body">
                <pre>{eventDescription}{eventDescriptionTruncated ? "…" : ""}</pre>
                {eventDescriptionTruncated ? <p className="settings-hint">Long note: the rest is hidden.</p> : null}
              </div>
            ) : null}
            <p className="settings-hint">
              {isUpdate
                ? "Sending this invitation updates the event and emails its guests."
                : "Sending this invitation creates the event and emails its guests."}
            </p>
          </>
        ) : null}
        {error ? (
          <p className="form-error" role="alert">
            {error}
          </p>
        ) : null}
        <div className="settings-row">
          <button
            type="button"
            className="btn btn-primary"
            disabled={busy || !armed}
            onClick={() => void decide("approved")}
          >
            {busy ? "Working…" : labels.approve}
          </button>
          {request.kind === "send" ? (
            <button
              type="button"
              className="btn"
              disabled={busy || !armed}
              onClick={() => void decide("edit_in_composer")}
            >
              Edit in Composer
            </button>
          ) : null}
          <button
            ref={declineRef}
            type="button"
            className="btn"
            disabled={busy}
            onClick={() => void decide("declined")}
          >
            {labels.decline}
          </button>
        </div>
      </form>
    </Modal>
  );
}
