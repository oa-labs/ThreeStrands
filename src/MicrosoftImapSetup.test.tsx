import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { MicrosoftEntraClientPicker, MicrosoftImapSetup } from "./MicrosoftImapSetup";
import { mailClient } from "./data/client";
import type { Account, ImapMailboxMapping, MicrosoftOAuthClientSummary } from "./domain";

const orgClient: MicrosoftOAuthClientSummary = {
  clientId: "11111111-2222-3333-4444-555555555555",
  tenantId: "common",
  displayName: "Contoso Entra",
  createdAt: "2026-10-08T12:00:00Z",
  orgId: null,
  mailAccounts: [],
  calendarAccounts: [],
};

const microsoftAccount: Account = {
  email: "me@outlook.com",
  displayName: null,
  color: "#00A4EF",
  status: "connected",
  provider: "imap",
  labelModel: "imapKeywords",
  sortOrder: 0,
  connectedAt: "2026-10-08T12:00:00Z",
  lastSyncedAt: null,
  onThisDevice: true,
  oauthClientId: null,
  oauthClientName: null,
  oauthClientMissing: false,
  imapAuthMethod: "microsoft_oauth",
};

const mapping: ImapMailboxMapping = {
  proposals: [
    { role: "sent", mailbox: "Sent Items", source: "special_use" },
    { role: "archive", mailbox: "Archive", source: "special_use" },
    { role: "drafts", mailbox: "Drafts", source: "special_use" },
    { role: "trash", mailbox: "Deleted Items", source: "special_use" },
    { role: "junk", mailbox: "Junk Email", source: "special_use" },
  ],
  selectable: [
    { name: "INBOX", delimiter: "/", specialUse: null },
    { name: "Sent Items", delimiter: "/", specialUse: "\\Sent" },
    { name: "Archive", delimiter: "/", specialUse: "\\Archive" },
    { name: "Drafts", delimiter: "/", specialUse: "\\Drafts" },
    { name: "Deleted Items", delimiter: "/", specialUse: "\\Trash" },
    { name: "Junk Email", delimiter: "/", specialUse: "\\Junk" },
  ],
  labelContainers: [],
};

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

function mockEntraClients(clients: MicrosoftOAuthClientSummary[], bundled: boolean) {
  vi.spyOn(mailClient, "listMicrosoftOAuthClients").mockResolvedValue(clients);
  vi.spyOn(mailClient, "googleAuthStatus").mockResolvedValue({
    configured: false,
    connected: false,
    microsoftOAuthConfigured: bundled || clients.length > 0,
    bundledMicrosoft: bundled,
  });
}

function mockConnectFlow() {
  const connect = vi.spyOn(mailClient, "connectMicrosoftImapAccount").mockResolvedValue(microsoftAccount);
  vi.spyOn(mailClient, "discoverImapMailboxes").mockResolvedValue(mapping);
  const commit = vi.spyOn(mailClient, "commitImapMailboxMapping").mockResolvedValue(undefined);
  const finish = vi.spyOn(mailClient, "finishImapAccountSetup").mockResolvedValue(undefined);
  return { connect, commit, finish };
}

async function clickConnect() {
  await act(async () => {
    fireEvent.click(screen.getByRole("button", { name: "Connect with Microsoft" }));
  });
}

describe("MicrosoftImapSetup", () => {
  it("guides the user to add a client and disables Connect when nothing is configured", async () => {
    mockEntraClients([], false);
    render(<MicrosoftImapSetup onConnected={vi.fn()} />);
    expect(await screen.findByText(/No Microsoft sign-in is configured/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Connect with Microsoft" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Add Microsoft Entra Client…" })).toBeEnabled();
  });

  it("connects with the built-in client using the Outlook defaults, then confirms the mailbox mapping", async () => {
    mockEntraClients([], true);
    const { connect, commit, finish } = mockConnectFlow();
    const onConnected = vi.fn();
    render(<MicrosoftImapSetup onConnected={onConnected} onCancel={vi.fn()} />);
    expect(await screen.findByRole("radio", { name: /Built-in Microsoft Sign-In/ })).toBeChecked();

    await clickConnect();
    const request = connect.mock.calls[0]![0];
    expect(request).not.toHaveProperty("oauthClientId");
    expect(request).toEqual(expect.objectContaining({
      imapHost: "outlook.office365.com", imapPort: 993, imapSecurity: "implicit_tls",
      smtpHost: "smtp.office365.com", smtpPort: 587, smtpSecurity: "start_tls",
      imapPinnedFingerprint: null, smtpPinnedFingerprint: null,
    }));

    expect(await screen.findByRole("heading", { name: "Map Your Mailboxes" })).toBeInTheDocument();
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Confirm Mapping" }));
    });
    await waitFor(() => expect(commit).toHaveBeenCalledWith(expect.objectContaining({
      email: "me@outlook.com",
      archive: "Archive",
    })));
    expect(finish).toHaveBeenCalledWith("me@outlook.com");
    await waitFor(() => expect(onConnected).toHaveBeenCalledWith(microsoftAccount));
  });

  it("connects with the saved organization client and passes initialEmail as expectedEmail", async () => {
    mockEntraClients([orgClient], false);
    const { connect } = mockConnectFlow();
    render(<MicrosoftImapSetup onConnected={vi.fn()} initialEmail="me@outlook.com" />);
    expect(await screen.findByRole("radio", { name: /Contoso Entra/ })).toBeChecked();

    await clickConnect();
    expect(await screen.findByRole("heading", { name: "Map Your Mailboxes" })).toBeInTheDocument();
    expect(connect.mock.calls[0]![0]).toEqual(expect.objectContaining({
      oauthClientId: orgClient.clientId,
      expectedEmail: "me@outlook.com",
    }));
  });

  it("skips the mailbox mapping and still finishes setup", async () => {
    mockEntraClients([], true);
    const { commit, finish } = mockConnectFlow();
    const onConnected = vi.fn();
    render(<MicrosoftImapSetup onConnected={onConnected} />);
    await screen.findByRole("radio", { name: /Built-in Microsoft Sign-In/ });
    await clickConnect();
    expect(await screen.findByRole("heading", { name: "Map Your Mailboxes" })).toBeInTheDocument();
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Skip for Now" }));
    });
    expect(commit).not.toHaveBeenCalled();
    expect(finish).toHaveBeenCalledWith("me@outlook.com");
    await waitFor(() => expect(onConnected).toHaveBeenCalledWith(microsoftAccount));
  });

  it("adds an organization client with the tenant defaulting to common and selects it", async () => {
    let clients: MicrosoftOAuthClientSummary[] = [];
    vi.spyOn(mailClient, "listMicrosoftOAuthClients").mockImplementation(async () => clients);
    vi.spyOn(mailClient, "googleAuthStatus").mockResolvedValue({
      configured: false, connected: false, microsoftOAuthConfigured: false, bundledMicrosoft: false,
    });
    const save = vi.spyOn(mailClient, "saveMicrosoftOAuthClient").mockImplementation(
      async (clientId, tenantId, displayName) => {
        const saved = { ...orgClient, clientId, tenantId, displayName };
        clients = [saved];
        return saved;
      },
    );
    render(<MicrosoftImapSetup onConnected={vi.fn()} />);
    await screen.findByText(/No Microsoft sign-in is configured/);
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Add Microsoft Entra Client…" }));
    });
    fireEvent.change(screen.getByLabelText("Client ID"), { target: { value: orgClient.clientId } });
    expect(screen.getByLabelText("Tenant ID")).toHaveValue("common");
    fireEvent.change(screen.getByLabelText("Display Name"), { target: { value: "Contoso Entra" } });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Save Client" }));
    });
    expect(save).toHaveBeenCalledWith(orgClient.clientId, "common", "Contoso Entra");
    expect(await screen.findByRole("radio", { name: /Contoso Entra/ })).toBeChecked();
  });

  it("renames a saved client", async () => {
    mockEntraClients([orgClient], false);
    const rename = vi.spyOn(mailClient, "renameMicrosoftOAuthClient").mockResolvedValue({
      ...orgClient, displayName: "Contoso Europe",
    });
    render(<MicrosoftImapSetup onConnected={vi.fn()} />);
    await screen.findByRole("radio", { name: /Contoso Entra/ });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Rename" }));
    });
    const input = screen.getByLabelText("Name for Contoso Entra");
    fireEvent.change(input, { target: { value: "Contoso Europe" } });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Save" }));
    });
    expect(rename).toHaveBeenCalledWith(orgClient.clientId, "Contoso Europe");
  });

  it("confirms removal and surfaces the in-use error without closing the confirmation", async () => {
    mockEntraClients([{ ...orgClient, mailAccounts: ["me@outlook.com"] }], false);
    vi.spyOn(mailClient, "deleteMicrosoftOAuthClient").mockRejectedValue(
      new Error("This Microsoft Entra client is still in use."),
    );
    render(<MicrosoftImapSetup onConnected={vi.fn()} />);
    expect(await screen.findByText("Used by me@outlook.com")).toBeInTheDocument();
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Remove…" }));
    });
    expect(screen.getByText(`Remove ${orgClient.displayName} from this device?`)).toBeInTheDocument();
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Remove Client" }));
    });
    expect(await screen.findByRole("alert")).toHaveTextContent("still in use");
    expect(screen.getByText(`Remove ${orgClient.displayName} from this device?`)).toBeInTheDocument();
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    });
    expect(screen.queryByText(`Remove ${orgClient.displayName} from this device?`)).not.toBeInTheDocument();
  });

  it("defaults Custom Server Settings to Outlook.com IMAP and SMTP endpoints", async () => {
    mockEntraClients([], true);
    render(<MicrosoftImapSetup onConnected={vi.fn()} />);
    await screen.findByRole("radio", { name: /Built-in Microsoft Sign-In/ });
    const incoming = screen.getByRole("group", { name: "Incoming Mail (IMAP)" });
    expect(within(incoming).getByLabelText("Host")).toHaveValue("outlook.office365.com");
    expect(within(incoming).getByLabelText("Port")).toHaveValue(993);
    expect(within(incoming).getByLabelText("Security")).toHaveValue("implicit_tls");
    const outgoing = screen.getByRole("group", { name: "Outgoing Mail (SMTP)" });
    expect(within(outgoing).getByLabelText("Host")).toHaveValue("smtp.office365.com");
    expect(within(outgoing).getByLabelText("Port")).toHaveValue(587);
    expect(within(outgoing).getByLabelText("Security")).toHaveValue("start_tls");
    expect(screen.getByText("Custom Server Settings")).toBeInTheDocument();
  });

  it("pins a probed IMAP certificate and sends the pin with Connect", async () => {
    mockEntraClients([], true);
    const { connect } = mockConnectFlow();
    vi.spyOn(mailClient, "probeImapCertificate").mockResolvedValue({
      certificate: { subject: "CN=outlook.office365.com", issuer: "CN=Test CA", sha256Fingerprint: "AA:BB" },
      trustedByPlatform: false,
    });
    render(<MicrosoftImapSetup onConnected={vi.fn()} />);
    await screen.findByRole("radio", { name: /Built-in Microsoft Sign-In/ });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Check IMAP Certificate" }));
    });
    const connectButton = screen.getByRole("button", { name: "Connect with Microsoft" });
    expect(await screen.findByText("AA:BB")).toBeInTheDocument();
    expect(connectButton).toBeDisabled();
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: /Trust This IMAP Certificate/ }));
    });
    expect(connectButton).toBeEnabled();
    await clickConnect();
    expect(await screen.findByRole("heading", { name: "Map Your Mailboxes" })).toBeInTheDocument();
    expect(connect.mock.calls[0]![0].imapPinnedFingerprint).toBe("AA:BB");
  });

  it("labels calendar-only usage with (Calendar) in the picker", async () => {
    mockEntraClients([{ ...orgClient, calendarAccounts: ["cal@outlook.com"] }], false);
    render(<MicrosoftImapSetup onConnected={vi.fn()} />);
    expect(await screen.findByText("Used by cal@outlook.com (Calendar)")).toBeInTheDocument();
  });

  it("labels combined mail and calendar usage with (Mail) and (Calendar)", async () => {
    mockEntraClients([{ ...orgClient, mailAccounts: ["me@outlook.com"], calendarAccounts: ["cal@outlook.com"] }], false);
    render(<MicrosoftImapSetup onConnected={vi.fn()} />);
    expect(await screen.findByText("Used by me@outlook.com (Mail), cal@outlook.com (Calendar)")).toBeInTheDocument();
  });

  it("picker submits empty string for the built-in client and the client ID for a saved one", async () => {
    mockEntraClients([orgClient], true);
    const onSubmit = vi.fn().mockResolvedValue(undefined);
    render(
      <MicrosoftEntraClientPicker
        submitLabel="Reconnect with This Client"
        onSubmit={onSubmit}
        onCancel={vi.fn()}
      />,
    );
    await screen.findByRole("radio", { name: /Built-in Microsoft Sign-In/ });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Reconnect with This Client" }));
    });
    expect(onSubmit).toHaveBeenCalledWith("");

    await act(async () => {
      fireEvent.click(screen.getByRole("radio", { name: /Contoso Entra/ }));
    });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Reconnect with This Client" }));
    });
    expect(onSubmit).toHaveBeenLastCalledWith(orgClient.clientId);
  });

  it("preselects initialClientId over the built-in client when bundledMicrosoft is true and allows switching to built-in", async () => {
    mockEntraClients([orgClient], true);
    const onSubmit = vi.fn().mockResolvedValue(undefined);
    render(
      <MicrosoftEntraClientPicker
        initialClientId={orgClient.clientId}
        submitLabel="Reconnect with This Client"
        onSubmit={onSubmit}
        onCancel={vi.fn()}
      />,
    );
    expect(await screen.findByRole("radio", { name: /Contoso Entra/ })).toBeChecked();
    expect(screen.getByRole("radio", { name: /Built-in Microsoft Sign-In/ })).not.toBeChecked();

    await act(async () => {
      fireEvent.click(screen.getByRole("radio", { name: /Built-in Microsoft Sign-In/ }));
    });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Reconnect with This Client" }));
    });
    expect(onSubmit).toHaveBeenCalledWith("");
  });

  it("validates custom IMAP and SMTP ports before connecting", async () => {
    mockEntraClients([], true);
    const { connect } = mockConnectFlow();
    render(<MicrosoftImapSetup onConnected={vi.fn()} />);
    await screen.findByRole("radio", { name: /Built-in Microsoft Sign-In/ });
    const incoming = screen.getByRole("group", { name: "Incoming Mail (IMAP)" });
    const outgoing = screen.getByRole("group", { name: "Outgoing Mail (SMTP)" });
    const connectButton = screen.getByRole("button", { name: "Connect with Microsoft" });

    fireEvent.change(within(incoming).getByLabelText("Port"), { target: { value: "0" } });
    expect(screen.getByRole("alert")).toHaveTextContent("IMAP port must be a whole number between 1 and 65535.");
    expect(connectButton).toBeDisabled();

    fireEvent.change(within(incoming).getByLabelText("Port"), { target: { value: "993" } });
    expect(connectButton).toBeEnabled();

    fireEvent.change(within(outgoing).getByLabelText("Port"), { target: { value: "70000" } });
    expect(screen.getByRole("alert")).toHaveTextContent("SMTP port must be a whole number between 1 and 65535.");
    expect(connectButton).toBeDisabled();

    fireEvent.change(within(outgoing).getByLabelText("Port"), { target: { value: "" } });
    expect(screen.getByRole("alert")).toHaveTextContent("SMTP port must be a whole number between 1 and 65535.");
    expect(connectButton).toBeDisabled();
    expect(connect).not.toHaveBeenCalled();
  });

  it("shows Microsoft 365 protocol guidance when IMAP or Authenticated SMTP is disabled", async () => {
    mockEntraClients([], true);
    vi.spyOn(mailClient, "connectMicrosoftImapAccount").mockRejectedValueOnce(
      new Error(
        "Microsoft sign-in and IMAP connected, but Authenticated SMTP is disabled for this mailbox or organization (535 5.7.139).",
      ),
    );
    render(<MicrosoftImapSetup initialEmail="alice@contoso.com" onConnected={vi.fn()} />);
    await screen.findByRole("radio", { name: /Built-in Microsoft Sign-In/ });
    await clickConnect();
    expect(await screen.findByRole("alert")).toHaveTextContent("535 5.7.139");
    expect(
      screen.getByText("How to enable IMAP and Authenticated SMTP in Microsoft 365"),
    ).toBeInTheDocument();
    expect(screen.getByText(/Set-CASMailbox -Identity alice@contoso\.com -ImapEnabled \$true/)).toBeInTheDocument();
    expect(
      screen.getByText(/Set-CASMailbox -Identity alice@contoso\.com -SmtpClientAuthenticationDisabled \$false/),
    ).toBeInTheDocument();
  });

  it("hides Microsoft 365 protocol guidance for unrelated errors", async () => {
    mockEntraClients([], true);
    vi.spyOn(mailClient, "connectMicrosoftImapAccount").mockRejectedValueOnce(
      new Error("Could not reach the server. Check the host, port, and that the port is not blocked."),
    );
    render(<MicrosoftImapSetup onConnected={vi.fn()} />);
    await screen.findByRole("radio", { name: /Built-in Microsoft Sign-In/ });
    await clickConnect();
    expect(await screen.findByRole("alert")).toHaveTextContent("Could not reach the server");
    expect(
      screen.queryByText("How to enable IMAP and Authenticated SMTP in Microsoft 365"),
    ).not.toBeInTheDocument();
  });
});
