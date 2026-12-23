import { createRoot } from "react-dom/client";
import { McpApprovalSheet } from "../../src/McpApprovalSheet";

// The browser preview has no desktop assistant connection.
export function showApproval() {
  const from = "maya@harborlight.example";
  const to = "Marcus Webb <marcus@brightwater.example>";
  createRoot(document.body.appendChild(document.createElement("div"))).render(
    <McpApprovalSheet onDecide={async () => {}} request={{
      id: "showcase", kind: "send", clientName: "Claude Desktop", clientVersion: "1.0",
      sessionId: "preview", toolName: "send_draft", title: "Send approval",
      description: `From ${from} to ${to}.`, createdAt: new Date().toISOString(),
      metadata: {
        draftId: "renewal", revision: 1, from, to, cc: "", bcc: "",
        subject: "Brightwater renewal", bodyText: "Hi Marcus,\n\nWould Wednesday at 10 work for a quick call to review the annual plan for 35 seats?\n\nMaya",
        bodyTruncated: false, attachmentNames: [], scheduleSummary: null,
        archiveOnSend: false, newRecipients: [], threadId: null, schedule: null,
      },
    }} />,
  );
}
