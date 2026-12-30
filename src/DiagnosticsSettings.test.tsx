import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { DiagnosticsSettings } from "./DiagnosticsSettings";
import type { SyncDiagnosticsActions } from "./settingsPanelTypes";
import type { SyncStatus } from "./domain";

afterEach(cleanup);

const healthy: SyncStatus = {
  state: "idle",
  lastSuccessfulSync: "2026-01-02T03:04:05Z",
  cursor: null,
  pendingMutations: 0,
  failedMutations: [],
  quarantinedMessages: [],
  error: null,
};

const rejected: SyncStatus = {
  ...healthy,
  state: "error",
  cursor: "cursor",
  failedMutations: [{
    id: "mutation-1",
    kind: "label",
    threadId: "thread-1",
    attempts: 1,
    error: "Gmail permanently rejected the request: invalid label",
    createdAt: "2026-01-02T03:04:05Z",
  }],
  error: "Gmail permanently rejected the request: invalid label",
};

function actions(): SyncDiagnosticsActions {
  return {
    retryFailed: vi.fn().mockResolvedValue(undefined),
    dismissProblems: vi.fn().mockResolvedValue(undefined),
    dismissRecovery: vi.fn(),
  };
}

describe("DiagnosticsSettings", () => {
  it("keeps each issue's description and list in its own card when all categories coexist", () => {
    render(<DiagnosticsSettings
      status={{
        ...rejected,
        error: "network unreachable\nauthentication expired",
        quarantinedMessages: [{
          messageId: "bad-message", threadId: "provider-thread", error: "Invalid message body",
          createdAt: "2026-01-02T03:04:05Z", messageCount: 1,
        }],
      }}
      recovery={{ kind: "restoredFromBackup", corruptPath: null, backupPath: "/cache/mail.backup.db" }}
      accountCount={1}
    />);

    // The failed sync attempt clears by itself, so it isn't counted.
    expect(screen.getByText("3 items to review")).toBeInTheDocument();
    const recovery = screen.getByRole("group", { name: "Mail cache was recovered" });
    expect(within(recovery).getByText(/restored from its most recent local backup/)).toBeInTheDocument();
    expect(within(recovery).queryByRole("list")).not.toBeInTheDocument();
    for (const [title, entries] of [
      ["Last sync attempt failed", ["network unreachable", "authentication expired"]],
      ["1 change couldn’t be applied on the server", ["invalid label"]],
      ["1 message couldn’t be read", ["Invalid message body"]],
    ] as const) {
      const issue = screen.getByRole("group", { name: title });
      expect(issue.querySelector("p")).not.toBeEmptyDOMElement();
      const list = within(issue).getByRole("list");
      expect(list).toHaveClass("failed-mutations");
      const items = within(list).getAllByRole("listitem");
      expect(items).toHaveLength(entries.length);
      entries.forEach((entry, index) => expect(items[index]).toHaveTextContent(entry));
    }
  });

  it("keeps crash-report controls in the diagnostics section", () => {
    render(<DiagnosticsSettings status={null} accountCount={1} />);

    expect(screen.getByRole("heading", { name: "AI Diagnostics" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Open Logs Folder" })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Crash Reports" })).toBeInTheDocument();
    expect(screen.getByRole("checkbox", { name: "Save Local Crash Reports" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Copy Reports" })).toBeDisabled();
    expect(screen.getByRole("heading", { name: "About & Support" })).toBeInTheDocument();
    expect(screen.getByText(/ThreeStrands (\d+\.\d+\.\d+|development)/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Get Help or Report a Problem" })).toBeInTheDocument();
    // The policy is described in plain language, not as a repository path.
    expect(screen.getByText(/nothing from your mail is included/)).toBeInTheDocument();
    expect(screen.queryByText(/docs\//)).not.toBeInTheDocument();
  });

  it("copies saved local crash reports to the clipboard", async () => {
    localStorage.setItem("threestrands.crash-reports", JSON.stringify([{
      id: "r1",
      occurredAt: "2026-01-02T03:04:05Z",
      kind: "error",
      message: "boom",
      stack: null,
      appVersion: "0.220.4",
      userAgent: "test",
    }]));
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
    const onCheckForUpdates = vi.fn();

    render(<DiagnosticsSettings status={null} accountCount={1} onCheckForUpdates={onCheckForUpdates} />);

    const copyButton = screen.getByRole("button", { name: "Copy Reports" });
    expect(copyButton).toBeEnabled();
    fireEvent.click(copyButton);
    await waitFor(() => expect(writeText).toHaveBeenCalledWith(expect.stringContaining('"message": "boom"')));
    expect(await screen.findByText("Copied")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "Check for Updates…" }));
    expect(onCheckForUpdates).toHaveBeenCalledTimes(1);
    localStorage.clear();
  });

  it("reports a healthy sync without any issue cards", () => {
    render(<DiagnosticsSettings status={{ ...healthy, pendingMutations: 2 }} accountCount={1} />);

    expect(screen.getByText("Sync is healthy")).toBeInTheDocument();
    expect(screen.getByText(/2 changes waiting to sync/)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Dismiss" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Try Again" })).not.toBeInTheDocument();
  });

  it("shows permanently rejected mailbox operations with their reason once", () => {
    render(<DiagnosticsSettings status={rejected} accountCount={1} />);

    expect(screen.getByText("1 item to review")).toBeInTheDocument();
    const issue = screen.getByRole("group", { name: "1 change couldn’t be applied on the server" });
    expect(within(issue).getByText("label")).toBeInTheDocument();
    expect(within(issue).getByText(/1 attempt/)).toBeInTheDocument();
    // The native status repeats the newest failed mutation's error as the
    // sync error; that echo must not appear as a separate sync failure.
    expect(screen.queryByRole("group", { name: "Last sync attempt failed" })).not.toBeInTheDocument();
  });

  it("surfaces the provider's own plain-language reason, with provider-neutral framing", () => {
    // An IMAP account's permanent-rejection reason must reach the user as the
    // provider wrote it — not be swallowed or replaced by generic Gmail text.
    const imapReason =
      "This account stores labels as folders, so renaming a label is not supported.";
    const imapRejected: SyncStatus = {
      ...rejected,
      failedMutations: [{ ...rejected.failedMutations[0]!, error: imapReason }],
      error: imapReason,
    };
    render(<DiagnosticsSettings status={imapRejected} accountCount={1} />);

    const issue = screen.getByRole("group", { name: "1 change couldn’t be applied on the server" });
    // The provider's reason is shown verbatim on the failed-change row.
    const item = within(issue).getByRole("listitem");
    expect(item).toHaveTextContent(imapReason);
    // The heading and description are provider-neutral (no "Gmail" brand).
    expect(issue).not.toHaveTextContent(/Gmail/i);
  });

  it("retries or dismisses failed operations through the supplied actions", async () => {
    const handlers = actions();
    render(<DiagnosticsSettings status={rejected} accountCount={1} actions={handlers} />);
    const issue = screen.getByRole("group", { name: "1 change couldn’t be applied on the server" });

    fireEvent.click(within(issue).getByRole("button", { name: "Try Again" }));
    await waitFor(() => expect(handlers.retryFailed).toHaveBeenCalledTimes(1));
    await waitFor(() => expect(within(issue).getByRole("button", { name: "Dismiss" })).toBeEnabled());

    fireEvent.click(within(issue).getByRole("button", { name: "Dismiss" }));
    await waitFor(() => expect(handlers.dismissProblems).toHaveBeenCalledTimes(1));
  });

  it("shows a failed action's error instead of swallowing it", async () => {
    const handlers = actions();
    vi.mocked(handlers.dismissProblems).mockRejectedValue(new Error("database is locked"));
    render(<DiagnosticsSettings status={rejected} accountCount={1} actions={handlers} />);

    fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));

    expect(await screen.findByRole("alert")).toHaveTextContent("database is locked");
  });

  it("keeps a sync error that is not a failed operation's echo", () => {
    render(<DiagnosticsSettings
      status={{
        ...rejected,
        error: "work@example.com: Gmail permanently rejected the request: invalid label\nhome@example.com: network unreachable",
      }}
      accountCount={2}
    />);

    const issue = screen.getByRole("group", { name: "Last sync attempt failed" });
    expect(within(issue).getByText("home@example.com: network unreachable")).toBeInTheDocument();
    expect(within(issue).queryByText(/invalid label/)).not.toBeInTheDocument();
    expect(screen.getByText("1 item to review")).toBeInTheDocument();
  });

  it("doesn't ask the user to review a failed sync attempt that will retry by itself", () => {
    render(<DiagnosticsSettings
      status={{ ...healthy, state: "error", error: "you@example.com: 403 Forbidden: Quota exceeded (rateLimitExceeded)" }}
      accountCount={1}
    />);

    expect(screen.getByText("Sync will retry automatically")).toBeInTheDocument();
    expect(screen.queryByText(/to review/)).not.toBeInTheDocument();
    const issue = screen.getByRole("group", { name: "Last sync attempt failed" });
    expect(within(issue).getAllByRole("listitem")).toHaveLength(1);
  });

  it("shows quarantined message identifiers and normalization errors with a dismiss action", async () => {
    const handlers = actions();
    const status: SyncStatus = {
      ...healthy,
      cursor: "advanced-cursor",
      quarantinedMessages: [{
        messageId: "bad-message",
        threadId: "provider-thread",
        error: "Invalid Gmail base64url body",
        createdAt: "2026-01-02T03:04:05Z",
        messageCount: 1,
      }],
    };

    render(<DiagnosticsSettings status={status} accountCount={1} actions={handlers} />);

    const issue = screen.getByRole("group", { name: "1 message couldn’t be read" });
    expect(within(issue).getByText("Message bad-message")).toBeInTheDocument();
    expect(within(issue).getByText((_, element) => (
      element?.tagName === "LI"
      && element.textContent?.includes("Invalid Gmail base64url body")
      && element.textContent.includes("Thread provider-thread")
    ))).toBeInTheDocument();
    fireEvent.click(within(issue).getByRole("button", { name: "Dismiss" }));
    await waitFor(() => expect(handlers.dismissProblems).toHaveBeenCalledTimes(1));
  });

  it("reports a conversation's set-aside messages as one entry with their count", () => {
    const status: SyncStatus = {
      ...healthy,
      quarantinedMessages: [{
        messageId: "old-1",
        threadId: "long-thread",
        error: "Conversation is larger than 16 MB, so its oldest messages aren’t shown",
        createdAt: "2026-01-02T03:04:05Z",
        messageCount: 7,
      }, {
        messageId: "bad-message",
        threadId: "other-thread",
        error: "Invalid Gmail base64url body",
        createdAt: "2026-01-01T03:04:05Z",
        messageCount: 1,
      }],
    };

    render(<DiagnosticsSettings status={status} accountCount={1} />);

    const issue = screen.getByRole("group", { name: "8 messages couldn’t be read" });
    const entries = within(issue).getAllByRole("listitem");
    expect(entries).toHaveLength(2);
    const firstEntry = entries[0];
    const secondEntry = entries[1];
    if (!firstEntry || !secondEntry) throw new Error("expected two quarantine entries");
    expect(within(firstEntry).getByText("7 messages")).toBeInTheDocument();
    expect(firstEntry).toHaveTextContent("Thread long-thread");
    expect(within(firstEntry).queryByText(/old-1/)).not.toBeInTheDocument();
    expect(within(secondEntry).getByText("Message bad-message")).toBeInTheDocument();
  });

  it("lets a database recovery notice be dismissed", () => {
    const handlers = actions();
    render(<DiagnosticsSettings
      status={healthy}
      recovery={{ kind: "freshDatabase", corruptPath: null }}
      accountCount={1}
      actions={handlers}
    />);

    const issue = screen.getByRole("group", { name: "Mail cache was recovered" });
    expect(within(issue).getByText(/rebuilt from scratch/)).toBeInTheDocument();
    fireEvent.click(within(issue).getByRole("button", { name: "Dismiss" }));
    expect(handlers.dismissRecovery).toHaveBeenCalledTimes(1);
  });

  it("shows the history cursor while a single account is connected", () => {
    render(<DiagnosticsSettings status={healthy} accountCount={1} />);

    expect(screen.getByText("Technical details")).toBeInTheDocument();
    expect(screen.getByText("History cursor")).toBeInTheDocument();
    expect(screen.getByText("Not initialized")).toBeInTheDocument();
  });

  it("hides the history cursor once several accounts are connected", () => {
    // The merged status deliberately carries no cursor across accounts —
    // one position cannot describe several mailboxes — so showing
    // "Not initialized" here would misreport every healthy account.
    render(<DiagnosticsSettings status={healthy} accountCount={3} />);

    expect(screen.queryByText("History cursor")).not.toBeInTheDocument();
    expect(screen.queryByText("Not initialized")).not.toBeInTheDocument();
    expect(screen.getByText("Last successful sync")).toBeInTheDocument();
  });
});
