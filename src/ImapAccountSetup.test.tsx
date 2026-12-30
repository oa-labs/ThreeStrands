import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ImapAccountSetup } from "./ImapAccountSetup";
import { AccountsSettings } from "./AccountsSettings";
import { mailClient } from "./data/client";
import type { Account, ImapCertificateProbe, ImapMailboxMapping } from "./domain";

vi.mock("./data/client", () => ({ mailClient: {
  discoverImapSettings: vi.fn(), probeImapCertificate: vi.fn(),
  probeSmtpCertificate: vi.fn(), testAndSaveImapAccount: vi.fn(),
  discoverImapMailboxes: vi.fn(), commitImapMailboxMapping: vi.fn(),
  finishImapAccountSetup: vi.fn(),
} }));

const account: Account = { email: "me@example.com", provider: "imap", labelModel: "imapLabelFolders", displayName: null,
  color: "#112233", status: "connected", sortOrder: 0, connectedAt: "2026-10-10", lastSyncedAt: null, onThisDevice: true };
const probe = (fingerprint: string, trusted = false): ImapCertificateProbe => ({
  certificate: { subject: "test server", issuer: "test issuer", sha256Fingerprint: fingerprint },
  trustedByPlatform: trusted,
});
const incoming = () => within(screen.getByRole("group", { name: "Incoming Mail (IMAP)" }));
const outgoing = () => within(screen.getByRole("group", { name: "Outgoing Mail (SMTP)" }));
function openServerSettings() {
  const details = screen.getByText("Server Settings").closest("details");
  if (details && !details.open) {
    fireEvent.click(screen.getByText("Server Settings"));
  }
}
function fillManualSettings() {
  openServerSettings();
  fireEvent.change(screen.getByLabelText("Email Address"), { target: { value: "me@example.com" } });
  fireEvent.change(incoming().getByLabelText("Host"), { target: { value: "incoming.example.com" } });
  fireEvent.change(outgoing().getByLabelText("Host"), { target: { value: "outgoing.example.com" } });
  fireEvent.change(screen.getByLabelText("Password"), { target: { value: "secret" } });
}
async function check(kind: "IMAP" | "SMTP") {
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: `Check ${kind} Certificate` })); });
}
function trust(kind: "IMAP" | "SMTP") {
  fireEvent.click(screen.getByRole("button", { name: `Trust This ${kind} Certificate for This Server` }));
}
async function save() {
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Test and Save" })); });
}
async function confirmMapping() {
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Confirm Mapping" })); });
}
async function skipMapping() {
  await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Skip for Now" })); });
}

describe("IMAP account setup", () => {
  beforeEach(() => {
    vi.resetAllMocks();
    vi.mocked(mailClient.discoverImapSettings).mockResolvedValue(null);
    vi.mocked(mailClient.probeImapCertificate).mockResolvedValue(probe("incoming-pin"));
    vi.mocked(mailClient.probeSmtpCertificate).mockResolvedValue(probe("outgoing-pin"));
    vi.mocked(mailClient.testAndSaveImapAccount).mockResolvedValue(account);
    vi.mocked(mailClient.discoverImapMailboxes).mockResolvedValue({ proposals: [], selectable: [], labelContainers: [] });
    vi.mocked(mailClient.commitImapMailboxMapping).mockResolvedValue(undefined);
    vi.mocked(mailClient.finishImapAccountSetup).mockResolvedValue(undefined);
  });
  afterEach(cleanup);

  it("uses aligned settings fields with separate username help and intentional initial focus", () => {
    const { container } = render(<ImapAccountSetup onConnected={vi.fn()} onCancel={vi.fn()} />);
    expect(screen.getByLabelText("Email Address")).toHaveFocus();
    const disclosure = screen.getByText("Server Settings").closest("details");
    expect(disclosure).not.toHaveAttribute("open");
    openServerSettings();
    expect(disclosure).toHaveAttribute("open");
    const submit = screen.getByRole("button", { name: "Test and Save" });
    const cancel = screen.getByRole("button", { name: "Cancel" });
    expect(submit.compareDocumentPosition(cancel) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(incoming().getByLabelText("Username")).toHaveAccessibleDescription();
    expect(outgoing().getByLabelText("Username")).toHaveAccessibleDescription();
    for (const control of container.querySelectorAll("input, select")) {
      expect(control.closest("label")).toHaveClass("settings-field", "settings-field-row");
    }
    expect(mailClient.testAndSaveImapAccount).not.toHaveBeenCalled();
  });

  it("fills server details and explains disabled submit for IMAP quick presets", () => {
    render(<ImapAccountSetup onConnected={vi.fn()} onCancel={vi.fn()} />);
    expect(screen.getByText(/Find Settings Automatically, pick a preset above, or open Server Settings/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Test and Save" })).toBeDisabled();

    fireEvent.click(screen.getByRole("button", { name: "Fastmail" }));
    expect(screen.getByText("Server Settings").closest("details")).toHaveAttribute("open");
    expect(incoming().getByLabelText("Host")).toHaveValue("imap.fastmail.com");
    expect(incoming().getByLabelText("Port")).toHaveValue(993);
    expect(incoming().getByLabelText("Security")).toHaveValue("implicit_tls");
    expect(outgoing().getByLabelText("Host")).toHaveValue("smtp.fastmail.com");
    expect(outgoing().getByLabelText("Port")).toHaveValue(465);
    expect(screen.queryByText(/Find Settings Automatically, pick a preset above/)).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "iCloud" }));
    expect(incoming().getByLabelText("Host")).toHaveValue("imap.mail.me.com");
    expect(outgoing().getByLabelText("Host")).toHaveValue("smtp.mail.me.com");
    expect(outgoing().getByLabelText("Port")).toHaveValue(587);

    fireEvent.click(screen.getByRole("button", { name: "Proton Mail Bridge" }));
    expect(incoming().getByLabelText("Host")).toHaveValue("127.0.0.1");
    expect(incoming().getByLabelText("Port")).toHaveValue(1143);
    expect(outgoing().getByLabelText("Host")).toHaveValue("127.0.0.1");
    expect(outgoing().getByLabelText("Port")).toHaveValue(1025);
  });

  it("connects Gmail with an app password and auto-confirms clean special-use mailboxes", async () => {
    const refresh = vi.fn();
    const onAdd = vi.fn();
    render(<AccountsSettings authStatus={null} accounts={[]} onAdd={onAdd} onImapConnected={refresh}
      onRemove={vi.fn()} onRemoveEverywhere={vi.fn()} onReconnect={vi.fn()}
      onSetDisplayName={vi.fn()} onSetNickname={vi.fn()} onSetColor={vi.fn()} onReorder={vi.fn()} />);
    fireEvent.click(screen.getByRole("button", { name: "Add Account" }));
    fireEvent.click(screen.getByRole("button", { name: "Personal Gmail" }));
    const address = screen.getByLabelText("Email Address");
    expect(address).toHaveFocus();
    expect(screen.getByText("ThreeStrands connects directly to Gmail.")).toBeInTheDocument();
    expect(screen.getByText("Turn on 2-Step Verification in your Google Account.")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: /Google’s app password instructions/ })).toHaveAttribute("href", "https://support.google.com/accounts/answer/185833");
    expect(screen.queryByRole("group", { name: "Incoming Mail (IMAP)" })).not.toBeInTheDocument();
    fireEvent.change(address, { target: { value: account.email } });
    const password = screen.getByLabelText("App Password");
    expect(password).toHaveAccessibleDescription();
    fireEvent.change(password, { target: { value: "abcd efgh ijkl mnop" } });
    vi.mocked(mailClient.discoverImapMailboxes).mockResolvedValue({
      proposals: [{ role: "all", mailbox: "All Mail", source: "special_use" }],
      selectable: [{ name: "All Mail", delimiter: "/", specialUse: "\\All" }],
      labelContainers: [],
      labelArchive: true,
    });
    await save();
    expect(onAdd).not.toHaveBeenCalled();
    expect(mailClient.discoverImapSettings).not.toHaveBeenCalled();
    expect(mailClient.testAndSaveImapAccount).toHaveBeenCalledWith(expect.objectContaining({
      email: account.email,
      imapHost: "imap.gmail.com", imapPort: 993, imapSecurity: "implicit_tls",
      imapUsername: account.email, imapPassword: "abcdefghijklmnop", imapPinnedFingerprint: null,
      smtpHost: "smtp.gmail.com", smtpPort: 587, smtpSecurity: "start_tls",
      smtpUsername: account.email, smtpPassword: null, smtpPinnedFingerprint: null,
    }));
    expect(screen.queryByRole("heading", { name: "Map Your Mailboxes" })).not.toBeInTheDocument();
    expect(mailClient.commitImapMailboxMapping).toHaveBeenCalledWith({
      email: account.email,
      archive: null,
      createArchive: null,
      mailboxOverrides: { all: "All Mail" },
      labelContainer: null,
    });
    expect(mailClient.finishImapAccountSetup).toHaveBeenCalledWith(account.email);
    expect(refresh).toHaveBeenCalledTimes(1);
  });

  it("reviews Gmail mailboxes when discovery includes a name guess", async () => {
    const onConnected = vi.fn();
    render(<ImapAccountSetup gmailAppPassword onConnected={onConnected} />);
    fireEvent.change(screen.getByLabelText("Email Address"), { target: { value: account.email } });
    fireEvent.change(screen.getByLabelText("App Password"), { target: { value: "abcd efgh ijkl mnop" } });
    vi.mocked(mailClient.discoverImapMailboxes).mockResolvedValue({
      proposals: [{ role: "all", mailbox: "All Mail", source: "name_match" }],
      selectable: [{ name: "All Mail", delimiter: "/", specialUse: null }],
      labelContainers: [],
      labelArchive: true,
    });
    await save();
    expect(screen.getByRole("heading", { name: "Map Your Mailboxes" })).toBeInTheDocument();
    expect(screen.getByRole("combobox", { name: "All Mail Mailbox" })).toHaveValue("All Mail");
    expect(screen.queryByRole("checkbox", { name: "Create a New Archive Mailbox" })).not.toBeInTheDocument();
    await confirmMapping();
    expect(mailClient.finishImapAccountSetup).toHaveBeenCalledWith(account.email);
    expect(onConnected).toHaveBeenCalledWith(account);
  });

  it("opens manual IMAP setup from accounts settings and refreshes saved accounts while preserving Gmail sign-in", async () => {
    const onAdd = vi.fn().mockResolvedValue(undefined);
    const refresh = vi.fn().mockResolvedValue(undefined);
    render(<AccountsSettings authStatus={null} accounts={[]} onAdd={onAdd} onImapConnected={refresh}
      onRemove={vi.fn()} onRemoveEverywhere={vi.fn()} onReconnect={vi.fn()}
      onSetDisplayName={vi.fn()} onSetNickname={vi.fn()} onSetColor={vi.fn()} onReorder={vi.fn()} />);
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Add Account" })); });
    expect(onAdd).not.toHaveBeenCalled();
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Work Gmail" })); });
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Sign in with Google" })); });
    expect(onAdd).toHaveBeenCalledTimes(1);
    fireEvent.click(screen.getByRole("button", { name: "Add Account" }));
    fireEvent.click(screen.getByRole("button", { name: "IMAP Account" }));
    expect(screen.getByRole("heading", { name: "Add an IMAP Account" })).toBeInTheDocument();
    fillManualSettings();
    await save();
    expect(mailClient.discoverImapSettings).not.toHaveBeenCalled();
    // New contract (Slice 3): a successful test-and-save does NOT finish setup
    // immediately — it discovers mailboxes and presents the mapping review.
    // The saved-account refresh fires only once the user confirms or skips.
    expect(mailClient.discoverImapMailboxes).toHaveBeenCalledWith("me@example.com");
    expect(screen.getByRole("heading", { name: "Map Your Mailboxes" })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Map Your Mailboxes" })).toHaveFocus();
    expect(refresh).not.toHaveBeenCalled();
    expect(mailClient.finishImapAccountSetup).not.toHaveBeenCalled();
    await skipMapping();
    expect(mailClient.finishImapAccountSetup).toHaveBeenCalledWith(account.email);
    expect(refresh).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("heading", { name: "Add an IMAP Account" })).not.toBeInTheDocument();
    expect(screen.queryByRole("heading", { name: "Map Your Mailboxes" })).not.toBeInTheDocument();
    expect(onAdd).toHaveBeenCalledTimes(1);
  });

  it("requires separate trust decisions and sends distinct pins for IMAP and SMTP", async () => {
    const onConnected = vi.fn();
    render(<ImapAccountSetup onConnected={onConnected} />);
    fillManualSettings();
    await check("IMAP");
    expect(screen.getByRole("button", { name: "Test and Save" })).toBeDisabled();
    trust("IMAP");
    await check("SMTP");
    expect(mailClient.probeImapCertificate).toHaveBeenCalledWith("incoming.example.com", 143, "start_tls");
    expect(mailClient.probeSmtpCertificate).toHaveBeenCalledWith("outgoing.example.com", 587, "start_tls");
    expect(screen.getByRole("button", { name: "Test and Save" })).toBeDisabled();
    expect(mailClient.testAndSaveImapAccount).not.toHaveBeenCalled();
    trust("SMTP");
    await save();
    expect(mailClient.testAndSaveImapAccount).toHaveBeenCalledWith(expect.objectContaining({
      imapPinnedFingerprint: "incoming-pin", smtpPinnedFingerprint: "outgoing-pin",
      imapUsername: "me@example.com", smtpUsername: "me@example.com", imapPassword: "secret",
    }));
    // New contract (Slice 3): the account is saved but onConnected is deferred
    // until the user confirms the mailbox mapping.
    expect(onConnected).not.toHaveBeenCalled();
    await confirmMapping();
    expect(mailClient.commitImapMailboxMapping).toHaveBeenCalled();
    expect(mailClient.finishImapAccountSetup).toHaveBeenCalledWith(account.email);
    const commitOrder = vi.mocked(mailClient.commitImapMailboxMapping).mock.invocationCallOrder[0];
    const finishOrder = vi.mocked(mailClient.finishImapAccountSetup).mock.invocationCallOrder[0];
    if (commitOrder === undefined || finishOrder === undefined) throw new Error("expected both setup calls");
    expect(commitOrder).toBeLessThan(finishOrder);
    expect(onConnected).toHaveBeenCalledWith(account);
  });

  it.each(["confirm", "skip"])("waits for activation before completing %s and lets a failure retry", async (path) => {
    const onConnected = vi.fn();
    let finish!: () => void;
    vi.mocked(mailClient.finishImapAccountSetup).mockImplementationOnce(() => new Promise<void>((resolve) => {
      finish = resolve;
    }));
    render(<ImapAccountSetup onConnected={onConnected} />);
    fillManualSettings();
    await save();
    if (path === "confirm") await confirmMapping();
    else await skipMapping();
    expect(onConnected).not.toHaveBeenCalled();
    expect(screen.getByRole("button", { name: "Skip for Now" })).toBeDisabled();
    await act(async () => finish());
    expect(onConnected).toHaveBeenCalledWith(account);

    onConnected.mockClear();
    vi.mocked(mailClient.finishImapAccountSetup).mockRejectedValueOnce(new Error("activation failed"));
    if (path === "confirm") await confirmMapping();
    else await skipMapping();
    expect(onConnected).not.toHaveBeenCalled();
    expect(screen.getByText("Error: activation failed")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Skip for Now" })).toBeEnabled();
    if (path === "confirm") await confirmMapping();
    else await skipMapping();
    expect(onConnected).toHaveBeenCalledWith(account);
  });

  it("defaults to creating Archive when discovery finds no Archive Mailbox", async () => {
    render(<ImapAccountSetup onConnected={vi.fn()} />);
    fillManualSettings();
    await save();
    expect(screen.getByLabelText("Create a New Archive Mailbox")).toBeChecked();
    await confirmMapping();
    expect(mailClient.commitImapMailboxMapping).toHaveBeenCalledWith({
      email: account.email, archive: null, createArchive: "Archive",
      mailboxOverrides: {}, labelContainer: null,
    });
  });

  it("confirms label-based accounts without creating an unused Archive mailbox", async () => {
    vi.mocked(mailClient.discoverImapMailboxes).mockResolvedValue({
      labelArchive: true, proposals: [{ role: "all", mailbox: "Everything", source: "special_use" }],
      selectable: [{ name: "Everything", delimiter: "/", specialUse: "\\All" }], labelContainers: [],
    });
    render(<ImapAccountSetup onConnected={vi.fn()} />);
    fillManualSettings();
    await save();
    expect(screen.queryByLabelText("Create a New Archive Mailbox")).not.toBeInTheDocument();
    expect(screen.getByText("Archiving keeps your mail and its other labels.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Confirm Mapping" })).toBeEnabled();
    await confirmMapping();
    expect(mailClient.commitImapMailboxMapping).toHaveBeenCalledWith({
      email: account.email, archive: null, createArchive: null, mailboxOverrides: { all: "Everything" }, labelContainer: null,
    });
  });

  it.each(["special_use", "name_match"] as const)("keeps an existing %s Archive proposal", async (source) => {
    vi.mocked(mailClient.discoverImapMailboxes).mockResolvedValue({
      proposals: [{ role: "archive", mailbox: "Storage", source }],
      selectable: [{ name: "Storage", delimiter: "/", specialUse: null }],
      labelContainers: [],
    });
    render(<ImapAccountSetup onConnected={vi.fn()} />);
    fillManualSettings();
    await save();
    expect(screen.getByLabelText("Create a New Archive Mailbox")).not.toBeChecked();
    expect(screen.getByRole("combobox", { name: "Archive Mailbox" })).toHaveValue("Storage");
    await confirmMapping();
    expect(mailClient.commitImapMailboxMapping).toHaveBeenCalledWith(expect.objectContaining({
      archive: "Storage", createArchive: null,
    }));
  });

  it("says drafts stay on this computer only while no Drafts mailbox is mapped", async () => {
    vi.mocked(mailClient.discoverImapMailboxes).mockResolvedValue({
      proposals: [], selectable: [{ name: "Drafts", delimiter: "/", specialUse: null }], labelContainers: [],
    });
    render(<ImapAccountSetup onConnected={vi.fn()} />);
    fillManualSettings();
    await save();
    const note = "Without a Drafts mailbox, drafts stay on this computer.";
    expect(screen.getByText(note)).toBeInTheDocument();
    fireEvent.change(screen.getByRole("combobox", { name: "Drafts Mailbox" }), { target: { value: "Drafts" } });
    expect(screen.queryByText(note)).not.toBeInTheDocument();
  });

  it("requires an Archive choice when the user turns off creation", async () => {
    vi.mocked(mailClient.discoverImapMailboxes).mockResolvedValue({
      proposals: [], selectable: [{ name: "Storage", delimiter: "/", specialUse: null }], labelContainers: [],
    });
    render(<ImapAccountSetup onConnected={vi.fn()} />);
    fillManualSettings();
    await save();
    fireEvent.click(screen.getByLabelText("Create a New Archive Mailbox"));
    expect(screen.getByRole("button", { name: "Confirm Mapping" })).toBeDisabled();
    fireEvent.change(screen.getByRole("combobox", { name: "Archive Mailbox" }), { target: { value: "Storage" } });
    await confirmMapping();
    expect(mailClient.commitImapMailboxMapping).toHaveBeenCalledWith(expect.objectContaining({
      archive: "Storage", createArchive: null,
    }));
  });

  it("offers non-selectable label containers separately from system mailboxes", async () => {
    vi.mocked(mailClient.discoverImapMailboxes).mockResolvedValue({
      proposals: [], selectable: [{ name: "Work", delimiter: "/", specialUse: null }],
      labelContainers: [
        { name: "Labels", delimiter: "/", specialUse: null },
        { name: "Work", delimiter: "/", specialUse: null },
      ],
    });
    render(<ImapAccountSetup onConnected={vi.fn()} />);
    fillManualSettings();
    await save();
    const container = screen.getByRole("combobox", { name: "Label Container Mailbox" });
    expect(within(container).getByRole("option", { name: "Labels" })).toBeInTheDocument();
    expect(within(container).getByRole("option", { name: "Work" })).toBeInTheDocument();
    expect(within(screen.getByRole("combobox", { name: "Sent Mailbox" }))
      .queryByRole("option", { name: "Labels" })).not.toBeInTheDocument();
    fireEvent.change(container, { target: { value: "Labels" } });
    await confirmMapping();
    expect(mailClient.commitImapMailboxMapping).toHaveBeenCalledWith(expect.objectContaining({ labelContainer: "Labels" }));
  });

  it.each(["keywords", "none"])("hides label-container selection in %s mode", async (mode) => {
    render(<ImapAccountSetup onConnected={vi.fn()} />);
    fillManualSettings();
    fireEvent.change(screen.getByLabelText("Label Storage"), { target: { value: mode } });
    await save();
    expect(screen.queryByRole("combobox", { name: "Label Container Mailbox" })).not.toBeInTheDocument();
    await confirmMapping();
    expect(mailClient.commitImapMailboxMapping).toHaveBeenCalledWith(expect.objectContaining({ labelContainer: null }));
  });

  it("preserves selected mailbox identifiers including surrounding whitespace", async () => {
    const mapping: ImapMailboxMapping = {
      proposals: [
        { role: "archive", mailbox: " Archive ", source: "special_use" },
        { role: "sent", mailbox: "Sent ", source: "special_use" },
      ],
      selectable: [" Archive ", "Sent ", " Junk"].map((name) => ({ name, delimiter: "/", specialUse: null })),
      labelContainers: [{ name: " Labels ", delimiter: "/", specialUse: null }],
    };
    vi.mocked(mailClient.discoverImapMailboxes).mockResolvedValue(mapping);
    render(<ImapAccountSetup onConnected={vi.fn()} />);
    fillManualSettings();
    fireEvent.change(screen.getByLabelText("Container Mailbox"), { target: { value: " Labels " } });
    await save();
    expect(mailClient.testAndSaveImapAccount).toHaveBeenCalledWith(expect.objectContaining({ labelContainer: " Labels " }));
    fireEvent.change(screen.getByRole("combobox", { name: "Junk / Spam Mailbox" }), { target: { value: " Junk" } });
    await confirmMapping();
    expect(mailClient.commitImapMailboxMapping).toHaveBeenCalledWith({
      email: account.email, archive: " Archive ", createArchive: null,
      mailboxOverrides: { sent: "Sent ", junk: " Junk" }, labelContainer: " Labels ",
    });
  });

  it("preserves a manually entered container and lets the user clear it after discovery", async () => {
    render(<ImapAccountSetup onConnected={vi.fn()} />);
    fillManualSettings();
    fireEvent.change(screen.getByLabelText("Container Mailbox"), { target: { value: "Custom" } });
    await save();
    const container = screen.getByRole("combobox", { name: "Label Container Mailbox" });
    expect(container).toHaveValue("Custom");
    fireEvent.change(container, { target: { value: "" } });
    await confirmMapping();
    expect(mailClient.commitImapMailboxMapping).toHaveBeenCalledWith(expect.objectContaining({ labelContainer: null }));
  });

  it("preserves the exact name requested for Archive creation", async () => {
    render(<ImapAccountSetup onConnected={vi.fn()} />);
    fillManualSettings();
    await save();
    fireEvent.change(screen.getByLabelText("New Archive Mailbox Name"), { target: { value: " Archive " } });
    await confirmMapping();
    expect(mailClient.commitImapMailboxMapping).toHaveBeenCalledWith(expect.objectContaining({ createArchive: " Archive " }));
  });

  it("lets the user finish without creating anything when discovery fails and mapping is skipped", async () => {
    vi.mocked(mailClient.discoverImapMailboxes).mockRejectedValue("Unavailable");
    const onConnected = vi.fn();
    render(<ImapAccountSetup onConnected={onConnected} />);
    fillManualSettings();
    await save();
    expect(screen.getByRole("alert")).toHaveTextContent("mailbox discovery failed");
    await skipMapping();
    expect(mailClient.commitImapMailboxMapping).not.toHaveBeenCalled();
    expect(onConnected).toHaveBeenCalledWith(account);
  });

  it("requires a fresh trust decision when a new probe presents a changed certificate", async () => {
    render(<ImapAccountSetup onConnected={vi.fn()} />);
    fillManualSettings();
    await check("IMAP"); trust("IMAP");
    vi.mocked(mailClient.probeImapCertificate).mockResolvedValue(probe("changed-pin"));
    await check("IMAP");
    expect(screen.getByRole("button", { name: "Test and Save" })).toBeDisabled();
    expect(screen.getByText("changed-pin")).toBeInTheDocument();
    trust("IMAP");
    await save();
    expect(mailClient.testAndSaveImapAccount).toHaveBeenCalledWith(expect.objectContaining({
      imapPinnedFingerprint: "changed-pin", smtpPinnedFingerprint: null,
    }));
  });

  it("leaves CA-trusted SMTP unpinned when IMAP requires a pin", async () => {
    vi.mocked(mailClient.probeSmtpCertificate).mockResolvedValue(probe("public-ca", true));
    render(<ImapAccountSetup onConnected={vi.fn()} />);
    fillManualSettings();
    await check("IMAP"); trust("IMAP");
    await check("SMTP");
    expect(screen.queryByRole("button", { name: /Trust This SMTP/ })).not.toBeInTheDocument();
    await save();
    expect(mailClient.testAndSaveImapAccount).toHaveBeenCalledWith(expect.objectContaining({
      imapPinnedFingerprint: "incoming-pin", smtpPinnedFingerprint: null,
    }));
  });

  it.each([
    ["IMAP", "Host", "changed.example.com"], ["IMAP", "Port", "1993"], ["IMAP", "Security", "implicit_tls"],
    ["SMTP", "Host", "changed.example.com"], ["SMTP", "Port", "2465"], ["SMTP", "Security", "implicit_tls"],
  ] as const)("invalidates the %s pin when %s changes", async (kind, label, value) => {
    render(<ImapAccountSetup onConnected={vi.fn()} />);
    fillManualSettings();
    await check("IMAP"); trust("IMAP");
    await check("SMTP"); trust("SMTP");
    fireEvent.change((kind === "IMAP" ? incoming() : outgoing()).getByLabelText(label), { target: { value } });
    expect(screen.queryByRole("heading", { name: `Review the ${kind} Server's Certificate` })).not.toBeInTheDocument();
    await save();
    expect(mailClient.testAndSaveImapAccount).toHaveBeenCalledWith(expect.objectContaining({
      imapPinnedFingerprint: kind === "IMAP" ? null : "incoming-pin",
      smtpPinnedFingerprint: kind === "SMTP" ? null : "outgoing-pin",
    }));
  });

  it("uses both discovered usernames and allows editing the discovered settings", async () => {
    vi.mocked(mailClient.discoverImapSettings).mockResolvedValue({ source: "isp-autoconfig",
      imap: { host: "imap.example.com", port: 993, security: "implicit_tls", username: "incoming-user" },
      smtp: { host: "smtp.example.com", port: 465, security: "implicit_tls", username: "outgoing-user" },
    });
    render(<ImapAccountSetup onConnected={vi.fn()} />);
    fillManualSettings();
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Find Settings Automatically" })); });
    expect(incoming().getByLabelText("Host")).toHaveValue("imap.example.com");
    expect(outgoing().getByLabelText("Port")).toHaveValue(465);
    fireEvent.change(outgoing().getByLabelText("Host"), { target: { value: "manual.example.com" } });
    await save();
    expect(mailClient.testAndSaveImapAccount).toHaveBeenCalledWith(expect.objectContaining({
      imapUsername: "incoming-user", smtpUsername: "outgoing-user", smtpHost: "manual.example.com",
    }));
  });

  it("disables endpoint editing while a certificate probe is pending", async () => {
    let resolve!: (value: ImapCertificateProbe) => void;
    vi.mocked(mailClient.probeImapCertificate).mockReturnValue(new Promise((done) => { resolve = done; }));
    render(<ImapAccountSetup onConnected={vi.fn()} />);
    fillManualSettings();
    fireEvent.click(screen.getByRole("button", { name: "Check IMAP Certificate" }));
    expect(incoming().getByLabelText("Host")).toBeDisabled();
    expect(outgoing().getByLabelText("Security")).toBeDisabled();
    await act(async () => { resolve(probe("incoming-pin")); });
    expect(incoming().getByLabelText("Host")).toBeEnabled();
  });

  it("shows a failed test without reporting a saved account", async () => {
    vi.mocked(mailClient.testAndSaveImapAccount).mockRejectedValue(new Error("Wrong password"));
    const onConnected = vi.fn();
    render(<ImapAccountSetup onConnected={onConnected} />);
    fillManualSettings();
    await save();
    expect(screen.getByRole("alert")).toHaveTextContent("Wrong password");
    expect(screen.getByLabelText("Email Address")).toHaveValue("me@example.com");
    expect(incoming().getByLabelText("Host")).toHaveValue("incoming.example.com");
    expect(outgoing().getByLabelText("Host")).toHaveValue("outgoing.example.com");
    expect(screen.getByLabelText("Password")).toHaveValue("secret");
    expect(onConnected).not.toHaveBeenCalled();
  });

  it("expands Server Settings automatically when auto-discovery finds nothing, and keeps it collapsed when discovery succeeds", async () => {
    vi.mocked(mailClient.discoverImapSettings).mockResolvedValueOnce({
      source: "isp-autoconfig",
      imap: { host: "imap.example.com", port: 993, security: "implicit_tls", username: "me@example.com" },
      smtp: { host: "smtp.example.com", port: 465, security: "implicit_tls", username: "me@example.com" },
    });
    render(<ImapAccountSetup onConnected={vi.fn()} />);
    fireEvent.change(screen.getByLabelText("Email Address"), { target: { value: "me@example.com" } });
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Find Settings Automatically" })); });
    const disclosure = screen.getByText("Server Settings").closest("details");
    expect(disclosure).not.toHaveAttribute("open");
    fireEvent.change(screen.getByLabelText("Password"), { target: { value: "secret" } });
    await save();
    expect(mailClient.testAndSaveImapAccount).toHaveBeenCalledWith(expect.objectContaining({
      imapHost: "imap.example.com",
      smtpHost: "smtp.example.com",
    }));

    cleanup();
    vi.mocked(mailClient.discoverImapSettings).mockResolvedValueOnce(null);
    render(<ImapAccountSetup onConnected={vi.fn()} />);
    fireEvent.change(screen.getByLabelText("Email Address"), { target: { value: "me@example.com" } });
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Find Settings Automatically" })); });
    expect(screen.getByText("Server Settings").closest("details")).toHaveAttribute("open");
  });
});
