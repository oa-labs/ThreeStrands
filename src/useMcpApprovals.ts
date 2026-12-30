import { useCallback, useEffect, useState } from "react";
import { errorMessage } from "./errors";
import { listenNativeEvent } from "./nativeEvents";
import {
  MCP_APPROVAL_REQUESTED_EVENT,
  mcpListPendingApprovals,
  mcpResolveApproval,
  type McpApprovalDecision,
  type McpApprovalRequest,
} from "./mcpSettings";

function isApprovalRequest(value: unknown): value is McpApprovalRequest {
  return (
    typeof value === "object" &&
    value !== null &&
    typeof (value as { id?: unknown }).id === "string" &&
    (value as { id: string }).id.length > 0
  );
}

/**
 * Pending MCP approvals for the shared sheet, oldest first. The host
 * raises the window and emits `mcp-approval-requested`; the hook also
 * drains the pending list once its listener is live (the same drain as
 * opened calendar files), so a prompt created before the window
 * loaded — for example under `--launch` — still surfaces. Deciding
 * resolves the approval and removes the top of the queue; the next
 * pending approval takes its place.
 */
export function useMcpApprovals() {
  const [pending, setPending] = useState<McpApprovalRequest[]>([]);

  const merge = useCallback((incoming: McpApprovalRequest[]) => {
    setPending((current) => {
      const seen = new Set(current.map((entry) => entry.id));
      const fresh = incoming.filter((entry) => !seen.has(entry.id));
      return fresh.length > 0 ? [...current, ...fresh] : current;
    });
  }, []);

  useEffect(() => {
    if (!("__TAURI_INTERNALS__" in window)) return;
    return listenNativeEvent<McpApprovalRequest>(MCP_APPROVAL_REQUESTED_EVENT, (event) => {
      if (isApprovalRequest(event.payload)) merge([event.payload]);
    }, {
      task: "MCP approval listener",
      readyTask: "MCP approval drain",
      onReady: () => mcpListPendingApprovals().then(merge),
    });
  }, [merge]);

  const decide = useCallback(async (id: string, decision: McpApprovalDecision) => {
    try {
      await mcpResolveApproval(id, decision);
    } catch (reason: unknown) {
      // The sheet stays open and shows the error; nothing was decided.
      throw new Error(errorMessage(reason), { cause: reason });
    }
    setPending((current) => current.filter((entry) => entry.id !== id));
  }, []);

  return { pending, decide };
}
