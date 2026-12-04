import { useEffect, useRef, useState, type FormEvent } from "react";
import { Modal } from "./AppChrome";
import { errorMessage } from "./errors";
import {
  accessLevelLabel,
  type McpAccessLevel,
  type McpApprovalDecision,
  type McpApprovalRequest,
} from "./mcpSettings";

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

function isAccessLevel(value: string): value is McpAccessLevel {
  return value === "read_only" || value === "read_organize" || value === "read_organize_send";
}

/**
 * The shared MCP approval sheet. One mechanism for `new_client`, `send`,
 * and `calendar_invitation` (see `src-tauri/src/mcp/approval.rs`): the
 * host raises the window and emits the request, this sheet shows it,
 * and the decision answers every waiting tool call. There is no way
 * out except the two decisions, so Escape and backdrop clicks do
 * nothing and a failed save keeps the sheet open. Nothing approves by
 * keyboard default: focus starts on the declining button, Enter does not
 * submit, and the approving button arms after a short delay.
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
              Allow records this assistant so it can use ThreeStrands on this computer. Don’t
              Allow refuses its tool calls until you use Forget in Settings → Connected
              Assistants.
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
