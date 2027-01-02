import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, onTestFinished, vi } from "vitest";
import { AccountsSettings } from "./AccountsSettings";
import { OrganizationsSettings } from "./OrganizationsSettings";
import { OrganizationSubscription } from "./OrganizationTeamUpdates";
import type { GoogleOAuthClientsState } from "./settingsPanelTypes";
import * as replicatedSync from "./replicatedSync";
import { mailClient } from "./data/client";
import type { Account, OrgSubscriptionSummary } from "./domain";
import type { ComponentProps } from "react";

const account: Account = {
  email: "me@example.com",
  displayName: null,
  color: "#112233",
  status: "connected",
  provider: "gmail",
  labelModel: "gmailLabels",
  sortOrder: 0,
  connectedAt: "2026-10-08T12:00:00Z",
  lastSyncedAt: null,
  onThisDevice: true,
};

const teamSubscription: OrgSubscriptionSummary = {
  orgId: "aa".repeat(16),
  orgName: "Northwind Org",
  verifyKeyHex: "11".repeat(32),
  hasReadKey: true,
  sourceSummary: "HTTPS · https://config.northwind.example/org.cbor",
  pollIntervalSecs: 3600,
  lastRevision: 2,
  lastPolledAt: "2026-11-30T00:10:00Z",
  lastAppliedAt: "2026-11-30T00:10:00Z",
  lastError: null,
  createdAt: "2026-11-30T00:00:00Z",
};

function renderAccounts(
  onSetColor: (email: string, color: string) => Promise<void>,
  overrides: Partial<ComponentProps<typeof AccountsSettings>> = {},
) {
  return render(<AccountsSettings
    authStatus={null}
    accounts={[account]}
    onAdd={vi.fn()}
    onRemove={vi.fn()}
    onRemoveEverywhere={vi.fn()}
    onReconnect={vi.fn()}
    onSetDisplayName={vi.fn()} onSetNickname={vi.fn()}
    onSetColor={onSetColor}
    onReorder={vi.fn()}
    {...overrides}
  />);
}

function renderOrganizationSetup(googleSetup: GoogleOAuthClientsState) {
  const organizations = [
    ...(googleSetup.subscriptions ?? []).map((sub) => ({ ...sub, receivesUpdates: true, managesUpdates: false })),
    ...(googleSetup.managedChannels ?? []).map((channel) => ({ ...channel, receivesUpdates: false, managesUpdates: true })),
  ].map(({ orgId, orgName, receivesUpdates, managesUpdates }) => ({
    orgId, orgName, receivesUpdates, managesUpdates, logoDataUrl: null, mailAccounts: [],
  }));
  return render(<OrganizationsSettings accounts={[]} googleSetup={googleSetup} settings={{
    organizations,
    accountLogos: new Map(),
    add: vi.fn(), remove: vi.fn(), chooseLogo: vi.fn(), removeLogo: vi.fn(),
    setMailAccountOrganization: vi.fn(),
  }} />);
}

describe("mail account settings", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => {
    cleanup();
    vi.useRealTimers();
  });

  it("saves a trimmed nickname separately from the outgoing sender name", async () => {
    const onSetNickname = vi.fn().mockResolvedValue(undefined);
    const onSetDisplayName = vi.fn();
    renderAccounts(vi.fn(), { onSetNickname, onSetDisplayName, accounts: [{ ...account, displayName: "Sam Rivera" }] });
    const input = screen.getByRole("textbox", { name: `Account Nickname for ${account.email}` });
    expect(input).toHaveAccessibleDescription();
    expect(input).toHaveAttribute("placeholder", "Work, Personal…");
    expect(screen.getByRole("textbox", { name: `Sender Name for ${account.email}` }))
      .toHaveAccessibleDescription();
    expect(screen.queryByRole("button", { name: /^Save/ })).not.toBeInTheDocument();
    fireEvent.change(input, { target: { value: "  Work  " } });
    await act(async () => { fireEvent.submit(input.closest("form")!); });
    expect(onSetNickname).toHaveBeenCalledWith(account.email, "Work");
    expect(onSetDisplayName).not.toHaveBeenCalled();
    expect(screen.getByRole("textbox", { name: `Sender Name for ${account.email}` })).toHaveValue("Sam Rivera");
  });

  it("autosaves a changed field on blur, confirms inline, and skips unchanged fields", async () => {
    const onSetDisplayName = vi.fn().mockResolvedValue(undefined);
    renderAccounts(vi.fn(), { onSetDisplayName, accounts: [{ ...account, displayName: "Sam Rivera" }] });
    const input = screen.getByRole("textbox", { name: `Sender Name for ${account.email}` });
    const status = within(input.closest("form")!).getByRole("status");

    fireEvent.blur(input);
    expect(onSetDisplayName).not.toHaveBeenCalled();

    fireEvent.change(input, { target: { value: "Jody at Work" } });
    await act(async () => { fireEvent.blur(input); });
    expect(onSetDisplayName).toHaveBeenCalledWith(account.email, "Jody at Work");
    expect(status).toHaveTextContent("Saved");

    act(() => { vi.advanceTimersByTime(2000); });
    expect(status).toBeEmptyDOMElement();
  });

  it("saves a cleared sender name as an empty string", async () => {
    const onSetDisplayName = vi.fn().mockResolvedValue(undefined);
    renderAccounts(vi.fn(), { onSetDisplayName, accounts: [{ ...account, displayName: "Sam Rivera" }] });
    const input = screen.getByRole("textbox", { name: `Sender Name for ${account.email}` });
    fireEvent.change(input, { target: { value: "" } });
    await act(async () => { fireEvent.blur(input); });
    expect(onSetDisplayName).toHaveBeenCalledWith(account.email, "");
  });

  it("shows the nickname and its initial while retaining the email and allows clearing it", async () => {
    const onSetNickname = vi.fn().mockResolvedValue(undefined);
    const { container } = renderAccounts(vi.fn(), {
      onSetNickname, accounts: [{ ...account, nickname: "Personal", displayName: "Sam Rivera" }],
    });
    expect(screen.getByText("Personal", { selector: "strong" })).toBeVisible();
    expect(container.querySelector(".account-card-avatar")).toHaveTextContent("P");
    expect(container.querySelector(".account-card-email")).toHaveTextContent(account.email);
    const input = screen.getByRole("textbox", { name: `Account Nickname for ${account.email}` });
    fireEvent.change(input, { target: { value: "   " } });
    await act(async () => { fireEvent.submit(input.closest("form")!); });
    expect(onSetNickname).toHaveBeenCalledWith(account.email, null);
  });

  it("shows the organization logo on its linked account card", () => {
    const logo = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGOQMsn6D8QMDCACiBsAKJQEYMc9KqoAAAAASUVORK5CYII=";
    const { container } = renderAccounts(vi.fn(), { accountLogos: new Map([[account.email, logo]]) });
    const avatar = container.querySelector(".account-card-avatar");
    expect(avatar?.querySelector("img")).toHaveAttribute("src", logo);
    expect(avatar).not.toHaveTextContent("M");
    expect(avatar?.matches(":has(> .account-logo)")).toBe(true);

    fireEvent.error(avatar!.querySelector("img")!);
    expect(avatar?.matches(":has(> .account-logo)")).toBe(false);
    expect(avatar).toHaveTextContent("M");
  });

  it("keeps nickname edits available after a failed save and prevents duplicate saves", async () => {
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    onTestFinished(() => warn.mockRestore());
    let reject!: (reason: Error) => void;
    const onSetNickname = vi.fn(() => new Promise<void>((_resolve, fail) => { reject = fail; }));
    renderAccounts(vi.fn(), { onSetNickname });
    const input = screen.getByRole("textbox", { name: `Account Nickname for ${account.email}` });
    fireEvent.change(input, { target: { value: "Work" } });
    input.focus();
    fireEvent.submit(input.closest("form")!);
    // Read-only rather than disabled, so pressing Enter keeps focus in the field.
    expect(input).toHaveAttribute("readonly");
    expect(input).toHaveFocus();
    expect(within(input.closest("form")!).getByRole("status")).toHaveTextContent("Saving…");
    fireEvent.submit(input.closest("form")!);
    fireEvent.blur(input);
    expect(onSetNickname).toHaveBeenCalledTimes(1);
    await act(async () => reject(new Error("Could not save nickname")));
    expect(warn).toHaveBeenCalledWith("Account name save failed:", expect.any(Error));
    expect(screen.getByRole("alert")).toHaveTextContent("Could not save nickname");
    expect(input).not.toHaveAttribute("readonly");
    expect(input).toHaveValue("Work");
    expect(within(input.closest("form")!).getByRole("status")).toBeEmptyDOMElement();
  });

  it.each<Account["status"]>(["connected", "needs_reauth"])("labels each card with its account provider when %s", (status) => {
    renderAccounts(vi.fn(), {
      accounts: [
        { ...account, status },
        { ...account, email: "imap@gmail.com", provider: "imap", status },
      ],
    });

    const cards = screen.getAllByRole("listitem");
    expect(within(cards[0]!).getByText("Gmail")).toBeVisible();
    expect(within(cards[0]!).queryByText("IMAP")).not.toBeInTheDocument();
    expect(within(cards[1]!).getByText("IMAP")).toBeVisible();
    expect(within(cards[1]!).queryByText("Gmail")).not.toBeInTheDocument();
    for (const card of cards) {
      // Healthy accounts rely on the sync time; only a problem earns a badge.
      expect(within(card).queryByText("Connected")).not.toBeInTheDocument();
      expect(within(card).queryByText("Needs reconnect") !== null).toBe(status === "needs_reauth");
      expect(within(card).queryByRole("button", { name: "Reconnect" }) !== null).toBe(status === "needs_reauth");
    }
  });

  it("offers Gmail and IMAP from one Add Account button without starting sign-in", () => {
    const onAdd = vi.fn();
    renderAccounts(vi.fn(), { onAdd });
    const add = screen.getByRole("button", { name: "Add Account" });
    expect(add).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByRole("button", { name: "Work Gmail" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /Add IMAP/ })).not.toBeInTheDocument();
    fireEvent.click(add);
    expect(add).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByRole("button", { name: "Work Gmail" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "IMAP Account" })).toBeInTheDocument();
    expect(onAdd).not.toHaveBeenCalled();
    fireEvent.click(add);
    expect(add).toHaveAttribute("aria-expanded", "false");
    expect(screen.queryByRole("group", { name: "Choose an account type" })).not.toBeInTheDocument();
  });

  it("prevents duplicate sign-in and provider switching while Gmail sign-in is pending", async () => {
    let finish!: () => void;
    const onAdd = vi.fn(() => new Promise<void>((resolve) => { finish = resolve; }));
    renderAccounts(vi.fn(), { onAdd });
    fireEvent.click(screen.getByRole("button", { name: "Add Account" }));
    fireEvent.click(screen.getByRole("button", { name: "Work Gmail" }));
    const signIn = screen.getByRole("button", { name: "Sign in with Google" });
    fireEvent.click(signIn);
    expect(screen.getAllByRole("button", { name: "Waiting for Google…" })[0]).toBeDisabled();
    expect(signIn).toBeDisabled();
    fireEvent.click(signIn);
    expect(onAdd).toHaveBeenCalledTimes(1);
    await act(async () => finish());
    expect(screen.getByRole("button", { name: "Add Account" })).toHaveAttribute("aria-expanded", "false");
    expect(screen.getByRole("button", { name: "Add Account" })).toHaveFocus();
    expect(screen.queryByRole("group", { name: "Choose an account type" })).not.toBeInTheDocument();
  });

  it("keeps the OAuth picker available after failed Gmail sign-in", async () => {
    const onAdd = vi.fn().mockRejectedValue(new Error("Sign-in cancelled"));
    renderAccounts(vi.fn(), { onAdd });
    fireEvent.click(screen.getByRole("button", { name: "Add Account" }));
    fireEvent.click(screen.getByRole("button", { name: "Work Gmail" }));
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Sign in with Google" })); });
    expect(screen.getByRole("alert")).toHaveTextContent("Sign-in cancelled");
    expect(screen.getByRole("button", { name: "Sign in with Google" })).toBeEnabled();
  });

  it("focuses IMAP setup and returns focus to Add Account on cancellation", () => {
    const onAdd = vi.fn();
    renderAccounts(vi.fn(), { onAdd });
    const add = screen.getByRole("button", { name: "Add Account" });
    fireEvent.click(add);
    fireEvent.click(screen.getByRole("button", { name: "IMAP Account" }));
    expect(screen.getByLabelText("Email Address")).toHaveFocus();
    expect(onAdd).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.queryByLabelText("Email Address")).not.toBeInTheDocument();
    expect(add).toHaveAttribute("aria-expanded", "false");
    expect(add).toHaveFocus();
  });

  it("aligns both name fields in one grid and labels the reorder controls", () => {
    const { container } = renderAccounts(vi.fn(), {
      accounts: [account, { ...account, email: "work@example.com", sortOrder: 1 }],
    });
    const card = screen.getAllByRole("listitem")[0]!;
    const fields = card.querySelector(".account-card-fields")!;
    expect(fields.querySelectorAll(":scope > .account-name-field")).toHaveLength(2);
    for (const field of fields.querySelectorAll(".account-name-field")) {
      expect(Array.from(field.children, (child) => child.tagName)).toEqual(["SPAN", "INPUT", "SMALL"]);
    }
    const footer = card.querySelector(".account-card-footer")!;
    expect(within(footer as HTMLElement).getByRole("group", { name: `Reorder accounts for ${account.email}` })).toBeVisible();
    expect(within(footer as HTMLElement).getByRole("button", { name: `Move ${account.email} down` })).toHaveAttribute("title", "Move down");
    expect(within(footer as HTMLElement).getByText("Reorder accounts")).toBeVisible();
    // The color is picked from the avatar itself, not a separate swatch.
    expect(card.querySelector(".account-card-avatar input[type=\"color\"]")).toBe(screen.getAllByLabelText(`Color for ${account.email}`)[0]);

    expect(container.querySelector(".account-color-swatch")).toBeNull();
  });

  it("hides reorder controls when there is only one account", () => {
    renderAccounts(vi.fn());
    expect(screen.queryByRole("button", { name: `Move ${account.email} up` })).not.toBeInTheDocument();
  });

  it("keeps secondary actions in each account menu and opens the corresponding settings", () => {
    const work = { ...account, email: "work@example.com", sortOrder: 1 };
    const onSignatureDefaults = vi.fn();
    renderAccounts(vi.fn(), { accounts: [account, work], onSignatureDefaults });
    const workMenu = screen.getByRole("button", { name: `More actions for ${work.email}` });
    expect(screen.queryByRole("menuitem")).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /Signature Defaults|Aliases|Switch to Gmail/ })).not.toBeInTheDocument();
    expect(screen.queryByRole("dialog", { name: "Sending Addresses" })).not.toBeInTheDocument();
    fireEvent.keyDown(workMenu, { key: "ArrowDown" });
    const signatureDefaults = screen.getByRole("menuitem", { name: "Signature Defaults…" });
    expect(signatureDefaults).toHaveFocus();
    fireEvent.click(signatureDefaults);
    expect(onSignatureDefaults).toHaveBeenCalledWith(work.email);
    expect(workMenu).toHaveFocus();

    fireEvent.click(workMenu);
    fireEvent.click(screen.getByRole("menuitem", { name: "Aliases…" }));
    const aliases = screen.getByRole("dialog", { name: "Sending Addresses" });
    expect(within(aliases).getByText(work.email)).toBeVisible();
    fireEvent.keyDown(aliases, { key: "Escape" });
    expect(aliases).not.toBeInTheDocument();
    expect(workMenu).toHaveFocus();
  });

  it("offers Signature Defaults and Sending Addresses for IMAP without the Gmail actions", async () => {
    vi.spyOn(mailClient, "getImapAttachmentDownloadMode").mockResolvedValue("automatic");
    const sendingOptions = vi.spyOn(mailClient, "getImapSendingOptions").mockResolvedValue({
      identities: [{ address: account.email }],
      serverSavesSentOverride: false,
      sentCopyDetected: null,
    });
    const onSignatureDefaults = vi.fn();
    try {
      await act(async () => {
        renderAccounts(vi.fn(), { accounts: [{ ...account, provider: "imap" }], onSignatureDefaults });
      });
      expect(screen.queryByRole("dialog", { name: "Sending Addresses" })).not.toBeInTheDocument();
      expect(screen.queryByRole("heading", { name: "Sending addresses" })).not.toBeInTheDocument();

      const menu = screen.getByRole("button", { name: `More actions for ${account.email}` });
      fireEvent.click(menu);
      expect(screen.getAllByRole("menuitem").map((item) => item.textContent)).toEqual([
        "Signature Defaults…",
        "Sending Addresses…",
        "Disconnect…",
      ]);
      fireEvent.click(screen.getByRole("menuitem", { name: "Signature Defaults…" }));
      expect(onSignatureDefaults).toHaveBeenCalledWith(account.email);
      expect(menu).toHaveFocus();

      fireEvent.click(menu);
      await act(async () => {
        fireEvent.click(screen.getByRole("menuitem", { name: "Sending Addresses…" }));
      });
      const dialog = screen.getByRole("dialog", { name: "Sending Addresses" });
      expect(within(dialog).getByText(account.email)).toBeVisible();
      fireEvent.keyDown(dialog, { key: "Escape" });
      expect(dialog).not.toBeInTheDocument();
      expect(menu).toHaveFocus();
    } finally {
      sendingOptions.mockRestore();
    }
  });

  it("saves only the latest color after continuous picker changes", async () => {
    const onSetColor = vi.fn().mockResolvedValue(undefined);
    renderAccounts(onSetColor);
    const picker = screen.getByLabelText(`Color for ${account.email}`);
    fireEvent.change(picker, { target: { value: "#223344" } });
    act(() => { vi.advanceTimersByTime(150); });
    fireEvent.change(picker, { target: { value: "#334455" } });
    act(() => { vi.advanceTimersByTime(150); });
    expect(picker).toHaveValue("#334455");
    expect(onSetColor).not.toHaveBeenCalled();

    await act(async () => { vi.advanceTimersByTime(50); });
    expect(onSetColor).toHaveBeenCalledTimes(1);
    expect(onSetColor).toHaveBeenCalledWith(account.email, "#334455");
  });

  it("saves a pending color right away when the section unmounts", async () => {
    const onSetColor = vi.fn().mockResolvedValue(undefined);
    const { unmount } = renderAccounts(onSetColor);
    const picker = screen.getByLabelText(`Color for ${account.email}`);
    fireEvent.change(picker, { target: { value: "#223344" } });
    fireEvent.change(picker, { target: { value: "#334455" } });
    unmount();
    expect(onSetColor).toHaveBeenCalledTimes(1);
    expect(onSetColor).toHaveBeenCalledWith(account.email, "#334455");

    await act(async () => { vi.advanceTimersByTime(200); });
    expect(onSetColor).toHaveBeenCalledTimes(1);
  });

  it("does not save again on unmount once the color is saved", async () => {
    const onSetColor = vi.fn().mockResolvedValue(undefined);
    const { unmount } = renderAccounts(onSetColor);
    fireEvent.change(screen.getByLabelText(`Color for ${account.email}`), { target: { value: "#223344" } });
    await act(async () => { vi.advanceTimersByTime(200); });
    unmount();
    expect(onSetColor).toHaveBeenCalledTimes(1);
  });
});

function mockActiveSyncGroup() {
  vi.spyOn(replicatedSync, "replicatedSyncEnabled").mockResolvedValue(true);
  vi.spyOn(replicatedSync, "replicatedSyncEnrollmentStatus").mockResolvedValue({ state: "enrolled", deviceCount: 2 });
}

describe("accounts on other devices", () => {
  const personal: Account = { ...account, email: "personal@example.com", nickname: "Personal", provider: "imap", labelModel: "imapLabelFolders", status: "needs_reauth", onThisDevice: false };
  const side: Account = { ...account, email: "side@example.com", status: "needs_reauth", onThisDevice: false };

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
  });

  it("lists accounts set up elsewhere apart from this device's accounts, without reconnect warnings", async () => {
    mockActiveSyncGroup();
    await act(async () => { renderAccounts(vi.fn(), { availableAccounts: [personal, side] }); });
    const section = screen.getByRole("region", { name: "On Your Other Devices" });
    expect(within(section).getByText("Personal")).toBeInTheDocument();
    expect(within(section).getByText("personal@example.com")).toBeInTheDocument();
    expect(within(section).queryByText("Needs reconnect")).not.toBeInTheDocument();
    expect(within(section).queryByRole("button", { name: /Disconnect/ })).not.toBeInTheDocument();
    expect(within(section).getByRole("button", { name: "Set up side@example.com on this device" })).toBeInTheDocument();
  });

  it("shows the provider badge in the Set Up Here row", async () => {
    mockActiveSyncGroup();
    await act(async () => { renderAccounts(vi.fn(), { availableAccounts: [side] }); });
    const section = screen.getByRole("region", { name: "On Your Other Devices" });
    const row = within(section).getByRole("button", { name: "Set up side@example.com on this device" }).parentElement!;
    expect(row).toHaveClass("account-card-row");
    expect(row.querySelector(".account-provider-badge")).toHaveTextContent("Gmail");
  });

  it("omits the section when every account is set up here", () => {
    renderAccounts(vi.fn());
    expect(screen.queryByRole("region", { name: "On Your Other Devices" })).not.toBeInTheDocument();
  });

  it("sets up a Gmail account here through the normal sign-in", async () => {
    const onReconnect = vi.fn().mockResolvedValue(undefined);
    mockActiveSyncGroup();
    await act(async () => { renderAccounts(vi.fn(), { availableAccounts: [side], onReconnect }); });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Set up side@example.com on this device" }));
    });
    expect(onReconnect).toHaveBeenCalledWith("side@example.com");
  });

  it("finishes IMAP setup from an imported account without device-specific wording", async () => {
    vi.spyOn(mailClient, "getImapConnectionSettings").mockResolvedValue({
      imapHost: "127.0.0.1", imapPort: 1143, imapSecurity: "start_tls", imapUsername: "personal@example.com",
      smtpHost: "127.0.0.1", smtpPort: 1025, smtpSecurity: "start_tls", smtpUsername: "personal@example.com",
      imapCertificatePinned: true, smtpCertificatePinned: true, authMethod: "password",
    });
    renderAccounts(vi.fn(), { availableAccounts: [personal] });
    expect(screen.queryByRole("region", { name: "On Your Other Devices" })).not.toBeInTheDocument();
    const setup = screen.getByRole("region", { name: "Ready to Set Up" });
    expect(setup).not.toHaveTextContent(/device/i);
    const setUp = within(setup).getByRole("button", { name: "Set up personal@example.com" });
    fireEvent.click(setUp);
    expect(setUp).toHaveAttribute("aria-expanded", "true");
    expect(await screen.findByLabelText("Password")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Test and Save" })).toBeInTheDocument();
  });

  it("runs full IMAP setup for the same address when this device has no server settings for it", async () => {
    vi.spyOn(mailClient, "getImapConnectionSettings").mockRejectedValue(new Error("IMAP settings not found"));
    renderAccounts(vi.fn(), { availableAccounts: [personal] });
    fireEvent.click(screen.getByRole("button", { name: "Set up personal@example.com" }));
    expect(await screen.findByRole("heading", { name: "Set Up IMAP Account" })).toBeInTheDocument();
    const email = screen.getByLabelText("Email Address");
    expect(email).toHaveValue("personal@example.com");
    expect(email).toHaveAttribute("readonly");
  });
});

describe("IMAP editing device", () => {
  afterEach(() => vi.restoreAllMocks());

  it("hands off the account from Mail Accounts to an active enrolled peer", async () => {
    mockActiveSyncGroup();
    vi.spyOn(replicatedSync, "imapLabelEditor").mockResolvedValue({
      hasPeers: true, designated: "current", isEditor: true, ready: true, canEdit: true,
      eligibleDevices: ["current", "other"],
    });
    vi.spyOn(replicatedSync, "replicatedSyncDeviceRoster").mockResolvedValue([
      { deviceId: "current", label: "Desktop", status: "active", isSelf: true },
      { deviceId: "other", label: "Laptop", status: "active", isSelf: false },
      { deviceId: "revoked", label: "Retired", status: "revoked", isSelf: false },
      { deviceId: "phone", label: "Phone", status: "active", isSelf: false },
    ]);
    const handoff = vi.spyOn(replicatedSync, "handoffImapLabelEditor").mockResolvedValue(undefined);
    await act(async () => { renderAccounts(vi.fn()); });

    fireEvent.click(screen.getByRole("button", { name: `More actions for ${account.email}` }));
    fireEvent.click(await screen.findByRole("menuitem", { name: "IMAP Editing Device…" }));
    const dialog = screen.getByRole("dialog", { name: "IMAP Editing Device" });
    const select = await within(dialog).findByRole("combobox", { name: "New editing device" });
    expect(within(select).queryByRole("option", { name: "Retired" })).not.toBeInTheDocument();
    expect(within(select).queryByRole("option", { name: "Phone" })).not.toBeInTheDocument();
    const save = within(dialog).getByRole("button", { name: "Change Editing Device" });
    expect(save).toBeDisabled();
    fireEvent.change(select, { target: { value: "other" } });
    await act(async () => { fireEvent.click(save); });
    expect(handoff).toHaveBeenCalledWith(account.email, "other");
    expect(dialog).not.toBeInTheDocument();
  });
});

describe("switching Gmail to IMAP", () => {
  afterEach(() => vi.restoreAllMocks());

  it.each([false, true])("tests and reviews the Gmail switch with sync group active: %s", async (inSyncGroup) => {
    if (inSyncGroup) mockActiveSyncGroup();
    const preview = vi.spyOn(mailClient, "previewGmailImapSwitch").mockResolvedValue({
      taskCount: 2,
      goalCount: 1,
      unverifiedTaskLinks: ["Call the nursery"],
      splitInboxes: [
        { id: "orchard", name: "Orchard", oldLabelId: "Label_1", oldLabelName: "Projects/Orchard", suggestedLabelId: "folder:Projects/Orchard" },
        { id: "vendors", name: "Vendors", oldLabelId: "Label_2", oldLabelName: null, suggestedLabelId: null },
      ],
      labels: [
        { id: "folder:Projects/Orchard", name: "Projects/Orchard", kind: "user" },
        { id: "folder:Vendors", name: "Vendors", kind: "user" },
      ],
    });
    const commit = vi.spyOn(mailClient, "switchGmailToImap").mockResolvedValue({ ...account, provider: "imap" });
    const onGmailImapSwitched = vi.fn().mockResolvedValue(undefined);
    const onRemove = vi.fn();
    renderAccounts(vi.fn(), { onGmailImapSwitched, onRemove });
    fireEvent.click(screen.getByRole("button", { name: `More actions for ${account.email}` }));
    fireEvent.click(screen.getByRole("menuitem", { name: "Switch to Gmail via IMAP…" }));
    const password = screen.getByLabelText("App Password");
    expect(password).toHaveFocus();
    fireEvent.change(password, { target: { value: "abcd efgh ijkl mnop" } });
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Test Connection" })); });
    expect(preview).toHaveBeenCalledWith(account.email, "abcdefghijklmnop");
    expect(commit).not.toHaveBeenCalled();
    expect(screen.getByRole("heading", { name: "Review Gmail switch" })).toHaveFocus();
    expect(screen.getByText("Call the nursery")).toBeVisible();
    if (inSyncGroup) {
      expect(screen.getByText(/Your other devices stay connected and can switch separately/)).toBeVisible();
      expect(screen.getByText(/Shared snoozes and other devices’ scheduled sends are kept/)).toBeVisible();
    } else {
      expect(screen.getByRole("dialog")).not.toHaveTextContent(/device/i);
    }
    expect(screen.getByRole("combobox", { name: "Orchard · Projects/Orchard" })).toHaveValue("folder:Projects/Orchard");
    fireEvent.change(screen.getByRole("combobox", { name: "Vendors" }), { target: { value: "folder:Vendors" } });
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Switch to Gmail via IMAP" })); });
    expect(commit).toHaveBeenCalledWith(account.email, "abcdefghijklmnop", [
      { id: "orchard", oldLabelId: "Label_1", labelId: "folder:Projects/Orchard" },
      { id: "vendors", oldLabelId: "Label_2", labelId: "folder:Vendors" },
    ]);
    expect(onGmailImapSwitched).toHaveBeenCalledOnce();
    expect(onRemove).not.toHaveBeenCalled();
  });

  it("leaves the Gmail connection in place when the connection test fails or is canceled", async () => {
    let rejectPreview!: (error: Error) => void;
    vi.spyOn(mailClient, "previewGmailImapSwitch").mockImplementation(() => new Promise((_, reject) => {
      rejectPreview = reject;
    }));
    const commit = vi.spyOn(mailClient, "switchGmailToImap");
    renderAccounts(vi.fn());
    const menu = screen.getByRole("button", { name: `More actions for ${account.email}` });
    fireEvent.click(menu);
    fireEvent.click(screen.getByRole("menuitem", { name: "Switch to Gmail via IMAP…" }));
    const dialog = screen.getByRole("dialog", { name: "Switch to Gmail via IMAP" });
    fireEvent.change(within(dialog).getByLabelText("App Password"), { target: { value: "abcd efgh ijkl mnop" } });
    fireEvent.click(within(dialog).getByRole("button", { name: "Test Connection" }));
    const cancel = within(dialog).getByRole("button", { name: "Cancel" });
    expect(cancel).toBeDisabled();
    fireEvent.keyDown(window, { key: "Escape" });
    expect(dialog).toBeVisible();
    await act(async () => rejectPreview(new Error("The app password was rejected.")));
    expect(within(dialog).getByRole("alert")).toHaveTextContent("The app password was rejected.");
    expect(within(dialog).queryByRole("heading", { name: "Review Gmail switch" })).not.toBeInTheDocument();
    fireEvent.click(cancel);
    expect(menu).toHaveFocus();
    fireEvent.click(menu);
    expect(screen.getByRole("menuitem", { name: "Switch to Gmail via IMAP…" })).toBeEnabled();
    expect(commit).not.toHaveBeenCalled();
  });

  it("imports an OAuth JSON client with an editable name and connects Gmail with it", async () => {
    const savedClient = {
      clientId: "acme.apps.googleusercontent.com",
      displayName: "Acme Mail",
      projectId: "acme-project",
      createdAt: "2026-11-29T00:00:00Z",
      secretAvailable: true,
      mailAccounts: [],
      calendarAccounts: [],
    };
    const pickFile = vi.fn().mockResolvedValue({
      clientId: savedClient.clientId,
      suggestedName: "acme-project",
      projectId: "acme-project",
      alreadyExists: false,
    });
    const saveStaged = vi.fn().mockResolvedValue(savedClient);
    const onAdd = vi.fn().mockResolvedValue(undefined);

    const { rerender } = renderAccounts(vi.fn(), {
      accounts: [],
      authStatus: {
        configured: false,
        connected: false,
        gmailConfigured: false,
        calendarConfigured: false,
        bundledCalendar: false,
        envOverride: false,
      },
      oauthClients: {
        clients: [],
        refresh: vi.fn().mockResolvedValue([]),
        pickFile,
        stageOrgCode: vi.fn(),
        saveStaged,
        cancelStaged: vi.fn().mockResolvedValue(undefined),
        rename: vi.fn(),
        remove: vi.fn().mockResolvedValue(undefined),
        exportOrgCode: vi.fn(),
      },
      onAdd,
    });

    fireEvent.click(screen.getByRole("button", { name: "Add Account" }));
    fireEvent.click(screen.getByRole("button", { name: "Work Gmail" }));
    expect(screen.queryByRole("button", { name: "Sign in with Google" })).not.toBeInTheDocument();
    expect(within(screen.getByRole("region", { name: "Mail Accounts" }).querySelector(".account-setup-panel")!).getByRole("button", { name: "Use a Join Code…" })).toHaveClass("btn-primary");

    await act(async () => {
      fireEvent.click(within(screen.getByRole("region", { name: "Mail Accounts" }).querySelector(".account-setup-panel")!).getByRole("button", { name: "Import Setup File…" }));
    });
    expect(pickFile).toHaveBeenCalledOnce();
    const nameInput = screen.getByLabelText("Setup Name");
    expect(nameInput).toHaveValue("acme-project");
    fireEvent.change(nameInput, { target: { value: "Acme Mail" } });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Save Setup" }));
    });
    expect(saveStaged).toHaveBeenCalledWith("Acme Mail");

    // Parent hook updates clients list after saveStaged.
    rerender(
      <AccountsSettings
        authStatus={{
          configured: true,
          connected: false,
          gmailConfigured: true,
          calendarConfigured: true,
          bundledCalendar: false,
          envOverride: false,
        }}
        accounts={[]}
        oauthClients={{
          clients: [savedClient],
          refresh: vi.fn().mockResolvedValue([savedClient]),
          pickFile,
          stageOrgCode: vi.fn(),
          saveStaged,
          cancelStaged: vi.fn().mockResolvedValue(undefined),
          rename: vi.fn(),
          remove: vi.fn().mockResolvedValue(undefined),
          exportOrgCode: vi.fn(),
        }}
        onAdd={onAdd}
        onRemove={vi.fn()}
        onRemoveEverywhere={vi.fn()}
        onReconnect={vi.fn()}
        onSetDisplayName={vi.fn()}
        onSetNickname={vi.fn()}
        onSetColor={vi.fn()}
        onReorder={vi.fn()}
      />,
    );

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Sign in with Google" }));
    });
    expect(onAdd).toHaveBeenCalledWith("acme.apps.googleusercontent.com");
  });

  it("changes a Gmail account's OAuth client and routes missing-client Reconnect to the picker", async () => {
    const clientA = {
      clientId: "client-a.apps.googleusercontent.com",
      displayName: "Org A",
      projectId: "org-a",
      createdAt: "2026-11-29T00:00:00Z",
      secretAvailable: true,
      mailAccounts: [account.email],
      calendarAccounts: [],
    };
    const clientB = {
      clientId: "client-b.apps.googleusercontent.com",
      displayName: "Org B",
      projectId: "org-b",
      createdAt: "2026-11-29T00:00:00Z",
      secretAvailable: true,
      mailAccounts: [],
      calendarAccounts: [],
    };
    const onReconnect = vi.fn().mockResolvedValue(undefined);
    const rename = vi.fn().mockResolvedValue({ ...clientA, displayName: "Org A Renamed" });
    const remove = vi.fn().mockResolvedValue(undefined);

    const oauthClients: GoogleOAuthClientsState = {
      clients: [clientA, clientB],
      refresh: vi.fn().mockResolvedValue([clientA, clientB]),
      pickFile: vi.fn().mockResolvedValue(null),
      stageOrgCode: vi.fn(),
      saveStaged: vi.fn(),
      cancelStaged: vi.fn().mockResolvedValue(undefined),
      rename,
      remove,
      exportOrgCode: vi.fn(),
    };
    const { unmount } = renderOrganizationSetup(oauthClients);

    const blockedRemove = screen.getByRole("button", { name: "Remove" });
    expect(blockedRemove).toHaveAttribute("aria-disabled", "true");
    expect(blockedRemove).toHaveAccessibleDescription(/Google sign-in setup or disconnect them/i);
    fireEvent.click(blockedRemove);
    expect(remove).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Remove…" }));
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Remove Setup" })); });
    expect(remove).toHaveBeenCalledWith(clientB.clientId);

    // Inline rename works.
    fireEvent.click(screen.getAllByRole("button", { name: "Rename" })[0]!);
    fireEvent.change(screen.getByLabelText("Name for Org A"), { target: { value: "Org A Renamed" } });
    await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Save" })); });
    expect(rename).toHaveBeenCalledWith(clientA.clientId, "Org A Renamed");

    unmount();
    const { rerender } = renderAccounts(vi.fn(), {
      accounts: [{
        ...account,
        oauthClientId: clientA.clientId,
        oauthClientName: clientA.displayName,
        oauthClientMissing: false,
      }],
      oauthClients,
      onReconnect,
    });

    // Change Google Sign-in Setup… menu item opens picker and passes selected clientId to onReconnect.
    fireEvent.click(screen.getByRole("button", { name: `More actions for ${account.email}` }));
    fireEvent.click(screen.getByRole("menuitem", { name: "Change Google Sign-in Setup…" }));
    fireEvent.click(screen.getByRole("radio", { name: /Org B/ }));
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Sign in with Google" }));
    });
    expect(onReconnect).toHaveBeenCalledWith(account.email, clientB.clientId);

    // When oauthClientMissing is true, clicking Reconnect opens the picker instead of calling onReconnect directly.
    onReconnect.mockClear();
    rerender(
      <AccountsSettings
        authStatus={null}
        accounts={[{
          ...account,
          status: "needs_reauth",
          oauthClientId: "gone.apps.googleusercontent.com",
          oauthClientMissing: true,
        }]}
        oauthClients={{
          clients: [clientB],
          refresh: vi.fn().mockResolvedValue([clientB]),
          pickFile: vi.fn().mockResolvedValue(null),
          stageOrgCode: vi.fn(),
          saveStaged: vi.fn(),
          cancelStaged: vi.fn().mockResolvedValue(undefined),
          rename,
          remove,
          exportOrgCode: vi.fn(),
        }}
        onAdd={vi.fn()}
        onRemove={vi.fn()}
        onRemoveEverywhere={vi.fn()}
        onReconnect={onReconnect}
        onSetDisplayName={vi.fn()}
        onSetNickname={vi.fn()}
        onSetColor={vi.fn()}
        onReorder={vi.fn()}
      />,
    );
    fireEvent.click(screen.getByRole("button", { name: "Reconnect" }));
    expect(onReconnect).not.toHaveBeenCalled();
    expect(screen.getByRole("button", { name: "Sign in with Google" })).toBeVisible();
  });

  it("exports and imports TSORG1- organization join codes from Organizations and the Gmail picker", async () => {
    const clientWithSecret = {
      clientId: "acme.apps.googleusercontent.com",
      displayName: "Acme Workspace",
      projectId: "acme-proj",
      createdAt: "2026-11-30T00:00:00Z",
      secretAvailable: true,
      mailAccounts: [],
      calendarAccounts: [],
    };
    const clientWithoutSecret = {
      clientId: "missing.apps.googleusercontent.com",
      displayName: "Missing Secret Org",
      projectId: null,
      createdAt: "2026-11-30T00:00:00Z",
      secretAvailable: false,
      mailAccounts: [],
      calendarAccounts: [],
    };
    let resolveExport!: (code: string) => void;
    const exportOrgCode = vi.fn(() => new Promise<string>((resolve) => { resolveExport = resolve; }));
    const stageOrgCode = vi
      .fn()
      .mockRejectedValueOnce(new Error("This isn't a ThreeStrands organization join code."))
      .mockResolvedValue({
        clientId: "northwind.apps.googleusercontent.com",
        suggestedName: "Northwind Org",
        projectId: "northwind-proj",
        alreadyExists: false,
        channelNotice: "Imported Google OAuth client. Update ThreeStrands to enable automatic organization updates.",
      });
    const savedNorthwind = {
      clientId: "northwind.apps.googleusercontent.com",
      displayName: "Northwind Org",
      projectId: "northwind-proj",
      createdAt: "2026-11-30T00:00:00Z",
      secretAvailable: true,
      mailAccounts: [],
      calendarAccounts: [],
    };
    const saveStaged = vi.fn().mockResolvedValue(savedNorthwind);
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", {
      value: { writeText },
      configurable: true,
    });

    const googleSetup: GoogleOAuthClientsState = {
      clients: [clientWithSecret, clientWithoutSecret],
      refresh: vi.fn().mockResolvedValue([clientWithSecret, clientWithoutSecret]),
      pickFile: vi.fn().mockResolvedValue(null),
      stageOrgCode,
      saveStaged,
      cancelStaged: vi.fn().mockResolvedValue(undefined),
      rename: vi.fn(),
      remove: vi.fn().mockResolvedValue(undefined),
      exportOrgCode,
    };
    const { unmount } = renderOrganizationSetup(googleSetup);

    const clientId = screen.getByText(clientWithSecret.clientId);
    expect(clientId).not.toBeVisible();
    fireEvent.click(clientId.closest("details")!.querySelector("summary")!);
    expect(clientId).toBeVisible();

    // Sharing is disabled when the credentials are missing on this device.
    const exportButtons = screen.getAllByRole("button", { name: "Share Google Setup…" });
    expect(exportButtons[0]).toBeEnabled();
    expect(exportButtons[1]).toBeDisabled();

    // Export, toggle Show/Hide, QR display, copy, and close.
    fireEvent.click(exportButtons[0]!);
    expect(screen.getByRole("button", { name: "Preparing Join Code…" })).toBeDisabled();
    expect(screen.getByRole("status")).toHaveTextContent("Preparing a join code");
    await act(async () => resolveExport("TSORG1-acme-encoded"));
    expect(exportOrgCode).toHaveBeenCalledWith("acme.apps.googleusercontent.com");
    expect(screen.getByRole("img", { name: "QR code for Acme Workspace" })).toBeInTheDocument();
    const exportedInput = screen.getByLabelText("Organization Join Code");
    expect(exportedInput).toHaveAttribute("type", "password");
    expect(exportedInput).toHaveValue("TSORG1-acme-encoded");
    fireEvent.click(screen.getByRole("button", { name: "Show" }));
    expect(exportedInput).toHaveAttribute("type", "text");
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Copy" }));
    });
    expect(writeText).toHaveBeenCalledWith("TSORG1-acme-encoded");
    fireEvent.click(screen.getByRole("button", { name: "Done" }));
    expect(screen.queryByLabelText("Organization Join Code")).not.toBeInTheDocument();

    // The Organizations entry point surfaces errors, then stages cleanly.
    const section = screen.getByRole("region", { name: "Organizations" });
    fireEvent.click(within(section).getByRole("button", { name: "Enter Join Code…" }));
    fireEvent.change(within(section as HTMLElement).getByLabelText("Organization Join Code"), {
      target: { value: "not-a-code" },
    });
    await act(async () => {
      fireEvent.click(within(section as HTMLElement).getByRole("button", { name: "Continue" }));
    });
    expect(screen.getByRole("alert")).toHaveTextContent("This isn't a ThreeStrands organization join code.");

    fireEvent.change(within(section as HTMLElement).getByLabelText("Organization Join Code"), {
      target: { value: "TSORG1-northwind" },
    });
    await act(async () => {
      fireEvent.click(within(section as HTMLElement).getByRole("button", { name: "Continue" }));
    });
    expect(stageOrgCode).toHaveBeenCalledWith("TSORG1-northwind");
    expect(screen.getByRole("status")).toHaveTextContent("Update ThreeStrands to enable automatic organization updates.");
    expect(screen.getByLabelText("Setup Name")).toHaveValue("Northwind Org");
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Save Google Setup" }));
    });
    expect(saveStaged).toHaveBeenCalledWith("Northwind Org");

    // Importing via TSORG1- inside the Gmail picker works as well.
    unmount();
    renderAccounts(vi.fn(), { accounts: [], oauthClients: googleSetup });
    fireEvent.click(screen.getByRole("button", { name: "Add Account" }));
    fireEvent.click(screen.getByRole("button", { name: "Work Gmail" }));
    const picker = screen.getByRole("region", { name: "Mail Accounts" }).querySelector(".account-setup-panel")!;
    fireEvent.click(within(picker as HTMLElement).getByRole("button", { name: "Use a Join Code…" }));
    fireEvent.change(within(picker as HTMLElement).getByLabelText("Organization Join Code"), {
      target: { value: "TSORG1-picker" },
    });
    await act(async () => {
      fireEvent.click(within(picker as HTMLElement).getByRole("button", { name: "Continue" }));
    });
    expect(stageOrgCode).toHaveBeenCalledWith("TSORG1-picker");
    await act(async () => {
      fireEvent.click(within(picker as HTMLElement).getByRole("button", { name: "Save Setup" }));
    });
    expect(saveStaged).toHaveBeenCalledTimes(2);
  });

});

describe("team updates", () => {
  it("reports progress, a newly applied revision, and manual check errors in the team update card", async () => {
    const initial = { ...teamSubscription, lastRevision: 0, lastPolledAt: null, lastAppliedAt: null };
    const updated = { ...teamSubscription, lastRevision: 1 };
    let resolveCheck!: (result: OrgSubscriptionSummary) => void;
    const pollSubscription = vi.fn()
      .mockImplementationOnce(() => new Promise<OrgSubscriptionSummary>((resolve) => { resolveCheck = resolve; }))
      .mockRejectedValueOnce(new Error("The update source is unavailable."));
    const settings = { pollSubscription };
    const { rerender } = render(<OrganizationSubscription subscription={initial} settings={settings} />);
    const status = screen.getByRole("status", { name: "Team update status" });
    const check = screen.getByRole("button", { name: "Check for Updates" });
    expect(status).toHaveTextContent("Waiting for the first team update");
    expect(screen.queryByText(/Last checked|Version/)).not.toBeInTheDocument();
    fireEvent.click(check);
    expect(check).toBeDisabled();
    expect(status).toHaveTextContent("Checking for updates…");
    await act(async () => {
      rerender(<OrganizationSubscription subscription={updated} settings={settings} />);
      resolveCheck(updated);
    });
    expect(status).toHaveTextContent("Team update applied");
    expect(screen.getByText(/Last checked/).querySelector("time")).toHaveAttribute("datetime", updated.lastPolledAt);
    expect(screen.getByText(/Version 1/)).toBeVisible();

    await act(async () => { fireEvent.click(check); });
    expect(status).toHaveTextContent("Update check failed");
    expect(screen.getByRole("alert")).toHaveTextContent("The update source is unavailable.");
    expect(screen.getByText(/Last checked/)).toBeVisible();
  });

  it("subscribes to and manages Tier-2 live organization channels", async () => {
    const savedClient = {
      clientId: "acme.apps.googleusercontent.com",
      displayName: "Acme Workspace",
      projectId: "acme-proj",
      createdAt: "2026-11-30T00:00:00Z",
      secretAvailable: true,
      mailAccounts: [],
      calendarAccounts: [],
    };
    const subscription = teamSubscription;
    const managed = {
      orgId: "bb".repeat(16),
      orgName: "Acme Managed",
      verifyKeyHex: "22".repeat(32),
      hasReadKey: true,
      sourceKind: "folder",
      sourceSummary: "Folder · /tmp/acme",
      pollIntervalSecs: 3600,
      publishedRevision: 1,
      lastPublishedAt: "2026-11-30T00:05:00Z",
      clientIds: [savedClient.clientId],
      createdAt: "2026-11-30T00:00:00Z",
    };
    const pollSubscription = vi.fn().mockResolvedValue(subscription);
    const unsubscribe = vi.fn().mockResolvedValue(undefined);
    const createManagedChannel = vi.fn().mockResolvedValue(managed);
    const publishManagedChannel = vi.fn().mockResolvedValue({
      channel: { ...managed, publishedRevision: 2 },
      outputPath: "/tmp/acme/org-manifest.cbor",
    });
    const exportManagedJoinCode = vi.fn().mockResolvedValue("TSORG1-live-acme");
    const deleteManagedChannel = vi.fn().mockResolvedValue(undefined);
    const stageOrgCode = vi.fn().mockResolvedValue({
      clientId: "",
      suggestedName: "Channel Only Org",
      projectId: null,
      alreadyExists: false,
      isLiveChannel: true,
      hasInlineOAuth: false,
      sourceSummary: "HTTPS · https://config.channel.example/org.cbor",
    });
    const saveStaged = vi.fn().mockResolvedValue(null);

    renderOrganizationSetup({
      clients: [savedClient],
      subscriptions: [subscription],
      managedChannels: [managed],
      refresh: vi.fn().mockResolvedValue([savedClient]),
      pickFile: vi.fn().mockResolvedValue(null),
      stageOrgCode,
      saveStaged,
      cancelStaged: vi.fn().mockResolvedValue(undefined),
      rename: vi.fn(),
      remove: vi.fn().mockResolvedValue(undefined),
      exportOrgCode: vi.fn(),
      pollSubscription,
      unsubscribe,
      createManagedChannel,
      publishManagedChannel,
      exportManagedJoinCode,
      deleteManagedChannel,
    });

    const joinedCard = within(screen.getByText(subscription.orgName).closest("li")!);
    expect(joinedCard.getByRole("status", { name: "Team update status" })).toHaveTextContent("Up to date");
    const address = "https://config.northwind.example/org.cbor";
    expect(joinedCard.getByText(address, { exact: true })).not.toBeVisible();
    const sourceDisclosure = joinedCard.getByText("Update Source");
    fireEvent.click(sourceDisclosure);
    expect(joinedCard.getByText(address, { exact: true })).toBeVisible();
    const clipboard = Object.getOwnPropertyDescriptor(navigator, "clipboard");
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });
    try {
      await act(async () => { fireEvent.click(joinedCard.getByRole("button", { name: "Copy Source" })); });
      expect(writeText).toHaveBeenCalledWith(address);
      expect(joinedCard.getByText("Source copied.")).toBeVisible();
    } finally {
      if (clipboard) Object.defineProperty(navigator, "clipboard", clipboard);
      else Reflect.deleteProperty(navigator, "clipboard");
    }
    fireEvent.click(sourceDisclosure);
    await act(async () => {
      fireEvent.click(joinedCard.getByRole("button", { name: "Check for Updates" }));
    });
    expect(pollSubscription).toHaveBeenCalledWith(subscription.orgId);
    const stop = joinedCard.getByRole("button", { name: "Stop Team Updates…" });
    fireEvent.click(stop);
    const confirm = within(joinedCard.getByRole("group", { name: "Confirm stopping team updates" }));
    expect(confirm.getByText(/need a team join code/)).toBeVisible();
    const cancel = confirm.getByRole("button", { name: "Cancel" });
    expect(cancel).toHaveFocus();
    fireEvent.click(cancel);
    expect(unsubscribe).not.toHaveBeenCalled();
    expect(stop).toHaveFocus();
    fireEvent.click(stop);
    const confirmStop = within(joinedCard.getByRole("group", { name: "Confirm stopping team updates" }));
    await act(async () => {
      fireEvent.click(confirmStop.getByRole("button", { name: "Stop Team Updates" }));
    });
    expect(unsubscribe).toHaveBeenCalledWith(subscription.orgId);

    // Manage sharing and publish an update with key rotation.
    const managedCard = within(screen.getByText(managed.orgName).closest("li")!);
    fireEvent.click(managedCard.getByRole("button", { name: "Prepare Update…" }));
    fireEvent.click(screen.getByRole("checkbox", { name: "Rotate the signing key with this update" }));
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Save to Shared Folder" }));
    });
    expect(publishManagedChannel).toHaveBeenCalledWith(managed.orgId, [savedClient.clientId], true);
    expect(managedCard.getByRole("status")).toHaveTextContent("Update saved to /tmp/acme/org-manifest.cbor.");

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Share Team Join Code…" }));
    });
    expect(exportManagedJoinCode).toHaveBeenCalledWith(managed.orgId, true);
    expect(screen.getByRole("img", { name: "QR code for Acme Managed" })).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Done" }));

    await act(async () => {
      fireEvent.click(managedCard.getByRole("button", { name: "Delete Team Setup" }));
    });
    expect(deleteManagedChannel).toHaveBeenCalledWith(managed.orgId);

    // Create a managed organization directly.
    fireEvent.click(screen.getByRole("button", { name: "Set Up a New Team…" }));
    fireEvent.change(screen.getByLabelText("Organization Name"), { target: { value: "New Org" } });
    fireEvent.click(screen.getByRole("checkbox", { name: "Acme Workspace" }));
    fireEvent.change(screen.getByLabelText("Update File URL"), {
      target: { value: "https://config.neworg.example/org.cbor" },
    });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Save Team Setup" }));
    });
    expect(createManagedChannel).toHaveBeenCalledWith(
      expect.objectContaining({
        orgName: "New Org",
        sourceKind: "https",
        httpsUrl: "https://config.neworg.example/org.cbor",
        clientIds: [savedClient.clientId],
        encrypted: true,
      }),
    );

    // Staging a channel-only TSORG1- code shows "Enable Team Updates" without an empty Client ID.
    const section = screen.getByRole("region", { name: "Organizations" });
    fireEvent.click(within(section).getByRole("button", { name: "Enter Join Code…" }));
    fireEvent.change(within(section as HTMLElement).getByLabelText("Organization Join Code"), {
      target: { value: "TSORG1-channel-only" },
    });
    await act(async () => {
      fireEvent.click(within(section as HTMLElement).getByRole("button", { name: "Continue" }));
    });
    expect(screen.queryByText(/Client ID:/)).not.toBeInTheDocument();
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Enable Team Updates" }));
    });
    expect(saveStaged).toHaveBeenCalledWith("Channel Only Org");
    expect(screen.getByText(/^Team updates are on\./, { selector: '[role="status"]' })).toBeVisible();
  });
});

describe("Microsoft 365 mail accounts", () => {
  beforeEach(() => vi.useFakeTimers());
  afterEach(() => {
    cleanup();
    vi.useRealTimers();
    vi.restoreAllMocks();
  });

  const microsoftAccount: Account = {
    email: "me@outlook.com",
    displayName: null,
    color: "#00A4EF",
    status: "needs_reauth",
    provider: "imap",
    labelModel: "imapKeywords",
    sortOrder: 0,
    connectedAt: "2026-10-08T12:00:00Z",
    lastSyncedAt: null,
    onThisDevice: true,
    oauthClientId: "org-client-id",
    oauthClientName: "Contoso Entra",
    oauthClientMissing: false,
    imapAuthMethod: "microsoft_oauth",
  };

  const orgClient = {
    clientId: "org-client-id",
    tenantId: "common",
    displayName: "Contoso Entra",
    createdAt: "2026-10-08T12:00:00Z",
    orgId: null,
    mailAccounts: ["me@outlook.com"],
    calendarAccounts: [],
  };

  function mockMicrosoftClients(clients: typeof orgClient[], bundled: boolean) {
    vi.spyOn(mailClient, "listMicrosoftOAuthClients").mockResolvedValue(clients);
    vi.spyOn(mailClient, "googleAuthStatus").mockResolvedValue({
      configured: false,
      connected: false,
      microsoftOAuthConfigured: bundled || clients.length > 0,
      bundledMicrosoft: bundled,
    });
  }

  async function flushClients() {
    // Fake timers freeze findBy/waitFor polling; flush microtasks instead.
    for (let tick = 0; tick < 5; tick += 1) await act(async () => {});
  }

  it("offers Outlook.com / Microsoft 365 in the account-type picker and opens its setup", async () => {
    mockMicrosoftClients([], false);
    renderAccounts(vi.fn(), { accounts: [] });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Add Account" }));
    });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Outlook.com / Microsoft 365" }));
    });
    expect(screen.getByRole("heading", { name: "Add an Outlook.com / Microsoft 365 Account" })).toBeInTheDocument();
    await flushClients();
    expect(screen.getByText(/No Microsoft sign-in is configured/)).toBeInTheDocument();
  });

  it("routes Microsoft OAuth Reconnect through onReconnect with the Entra client, not the password editor", async () => {
    vi.spyOn(mailClient, "getImapConnectionSettings").mockResolvedValue({
      imapHost: "outlook.office365.com", imapPort: 993, imapSecurity: "implicit_tls", imapUsername: "me@outlook.com",
      smtpHost: "smtp.office365.com", smtpPort: 587, smtpSecurity: "start_tls", smtpUsername: "me@outlook.com",
      imapCertificatePinned: false, smtpCertificatePinned: false, authMethod: "microsoft_oauth",
    });
    vi.spyOn(mailClient, "getImapAttachmentDownloadMode").mockResolvedValue("automatic");
    vi.spyOn(mailClient, "getImapSendingOptions").mockResolvedValue({
      identities: [{ address: "me@outlook.com" }], serverSavesSentOverride: false, sentCopyDetected: true,
    });
    const onReconnect = vi.fn().mockResolvedValue(undefined);
    renderAccounts(vi.fn(), { accounts: [microsoftAccount], onReconnect });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Reconnect" }));
    });
    expect(onReconnect).toHaveBeenCalledWith("me@outlook.com", "org-client-id");
    await flushClients();
    expect(screen.queryByLabelText("Password")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Advanced settings" })).toHaveAttribute("aria-expanded", "false");
  });

  it("changes the Entra client from More actions and reconnects with the chosen client", async () => {
    mockMicrosoftClients([orgClient], false);
    const onReconnect = vi.fn().mockResolvedValue(undefined);
    renderAccounts(vi.fn(), {
      accounts: [{ ...microsoftAccount, status: "connected" }],
      onReconnect,
    });
    fireEvent.click(screen.getByRole("button", { name: "More actions for me@outlook.com" }));
    fireEvent.click(screen.getByRole("menuitem", { name: "Change Microsoft Entra client…" }));
    await flushClients();
    expect(screen.getByRole("radio", { name: /Contoso Entra/ })).toBeChecked();
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Reconnect with This Client" }));
    });
    expect(onReconnect).toHaveBeenCalledWith("me@outlook.com", "org-client-id");
  });

  it("does not offer Entra client changes for a password IMAP account", async () => {
    renderAccounts(vi.fn(), {
      accounts: [{ ...microsoftAccount, status: "connected", imapAuthMethod: "password", oauthClientId: null, oauthClientName: null }],
    });
    fireEvent.click(screen.getByRole("button", { name: "More actions for me@outlook.com" }));
    expect(screen.queryByRole("menuitem", { name: "Change Microsoft Entra client…" })).not.toBeInTheDocument();
  });

  it("warns about a missing Entra client and routes Reconnect to the client picker", async () => {
    mockMicrosoftClients([orgClient], false);
    const onReconnect = vi.fn().mockResolvedValue(undefined);
    const missing: Account = {
      ...microsoftAccount,
      oauthClientId: "gone-client-id",
      oauthClientName: null,
      oauthClientMissing: true,
    };
    renderAccounts(vi.fn(), { accounts: [missing], onReconnect });
    expect(screen.getByText(/Microsoft setup missing/)).toBeInTheDocument();
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Reconnect" }));
    });
    expect(onReconnect).not.toHaveBeenCalled();
    await flushClients();
    expect(screen.getByRole("radio", { name: /Contoso Entra/ })).toBeChecked();
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Reconnect with This Client" }));
    });
    expect(onReconnect).toHaveBeenCalledWith("me@outlook.com", "org-client-id");
  });

  it("opens Microsoft setup with the account address for other-device Microsoft accounts", async () => {
    mockMicrosoftClients([], true);
    const connectedAccount: Account = { ...microsoftAccount, status: "connected", oauthClientId: null, oauthClientName: null };
    const connect = vi.spyOn(mailClient, "connectMicrosoftImapAccount").mockResolvedValue(connectedAccount);
    vi.spyOn(mailClient, "discoverImapMailboxes").mockResolvedValue({
      proposals: [{ role: "archive", mailbox: "Archive", source: "special_use" }],
      selectable: [{ name: "Archive", delimiter: "/", specialUse: "\\Archive" }],
      labelContainers: [],
    });
    renderAccounts(vi.fn(), {
      accounts: [],
      availableAccounts: [{ ...microsoftAccount, onThisDevice: false }],
    });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: /Set up me@outlook\.com/ }));
    });
    expect(screen.getByRole("heading", { name: "Set Up Outlook.com / Microsoft 365 Account" })).toBeInTheDocument();
    await flushClients();
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Connect with Microsoft" }));
    });
    expect(connect).toHaveBeenCalledWith(expect.objectContaining({ expectedEmail: "me@outlook.com" }));
    await flushClients();
    expect(screen.getByRole("heading", { name: "Map Your Mailboxes" })).toBeInTheDocument();
  });

  it("preselects the saved org client for other-device Set Up Here when bundledMicrosoft is true", async () => {
    mockMicrosoftClients([orgClient], true);
    renderAccounts(vi.fn(), {
      accounts: [],
      availableAccounts: [{ ...microsoftAccount, onThisDevice: false, oauthClientId: orgClient.clientId }],
    });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: /Set up me@outlook\.com/ }));
    });
    await flushClients();
    expect(screen.getByRole("radio", { name: /Contoso Entra/ })).toBeChecked();
    expect(screen.getByRole("radio", { name: /Built-in Microsoft Sign-In/ })).not.toBeChecked();
  });

  it("allows reconnecting a missing-client Microsoft account with the built-in client when bundledMicrosoft is true", async () => {
    mockMicrosoftClients([orgClient], true);
    const onReconnect = vi.fn().mockResolvedValue(undefined);
    const missing: Account = {
      ...microsoftAccount,
      oauthClientId: "gone-client-id",
      oauthClientName: null,
      oauthClientMissing: true,
    };
    renderAccounts(vi.fn(), { accounts: [missing], onReconnect });
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Reconnect" }));
    });
    await flushClients();
    expect(screen.getByRole("radio", { name: /Built-in Microsoft Sign-In/ })).toBeChecked();
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Reconnect with This Client" }));
    });
    expect(onReconnect).toHaveBeenCalledWith("me@outlook.com", "");
  });
});
