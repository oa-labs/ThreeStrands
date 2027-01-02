import {
  Check,
  ChevronDown,
  ChevronUp,
  Mail,
  Plus,
} from "lucide-react";
import { useEffect, useId, useRef, useState, type CSSProperties } from "react";
import type { Account, AuthStatus } from "./domain";
import type { GoogleOAuthClientsState } from "./settingsPanelTypes";
import { GoogleOAuthClientPicker } from "./GoogleOAuthClientPicker";
import { AccountMark } from "./AccountMark";
import { formatTimeOnly } from "./threadPresentation";
import { moveItem, useSettingsOperation } from "./settingsOperations";
import { errorMessage, logBackgroundFailure } from "./errors";
import { ICON_SIZE } from "./iconSizes";
import { ImapAccountSetup } from "./ImapAccountSetup";
import { MicrosoftEntraClientPicker } from "./MicrosoftOAuthClientPicker";
import { MicrosoftImapSetup } from "./MicrosoftImapSetup";

/** A Microsoft OAuth IMAP account reconnects through Microsoft sign-in, never the password editor. */
function isMicrosoftOAuthImap(account: Account): boolean {
  return account.provider === "imap" && account.imapAuthMethod === "microsoft_oauth";
}
import { GmailSendingSettings } from "./GmailSendingSettings";
import { MoreActionsMenu, type MoreAction } from "./MoreActionsMenu";
import { SwitchGmailToImap } from "./SwitchGmailToImap";
import { ImapAttachmentSettings } from "./ImapAttachmentSettings";
import { ImapSendingAddressesDialog, ImapSendingSettings } from "./ImapSendingSettings";
import { ImapServerSettings } from "./ImapServerSettings";
import { ImapLabelEditorSettings } from "./ImapLabelEditorSettings";
import { AccountStatusBadge, AccountDisconnectConfirm, useActiveAccountSyncGroup } from "./accountSettingsParts";
import { mailClient } from "./data/client";
import { labelCapabilities } from "./labels";

/** How long a field's "Saved" confirmation stays visible after autosave. */
const SAVED_STATUS_MS = 2000;

export function AccountsSettings({
  authStatus,
  accounts,
  availableAccounts = [],
  oauthClients,
  accountLogos,
  onManageOrganizations,
  onAdd,
  onRemove,
  onRemoveEverywhere,
  onReconnect,
  onSetDisplayName,
  onSetNickname,
  onSetColor,
  onReorder,
  onImapConnected,
  onGmailImapSwitched,
  onSignatureDefaults,
  onManageFolders,
}: {
  authStatus: AuthStatus | null;
  accounts: Account[];
  /** Accounts listed for setup through replicated sync or a settings import. */
  availableAccounts?: Account[];
  oauthClients?: GoogleOAuthClientsState;
  accountLogos?: ReadonlyMap<string, string>;
  onManageOrganizations?(): void;
  onAdd(oauthClientId?: string): Promise<void>;
  onRemove(email: string): Promise<void>;
  onRemoveEverywhere(email: string): Promise<void>;
  onReconnect(email: string, oauthClientId?: string): Promise<void>;
  onSetDisplayName(email: string, displayName: string | null): Promise<void>;
  onSetNickname(email: string, nickname: string | null): Promise<void>;
  onSetColor(email: string, color: string): Promise<void>;
  onReorder(emails: string[]): Promise<void>;
  onImapConnected?(): Promise<void>;
  onGmailImapSwitched?(): Promise<void>;
  onSignatureDefaults?(email: string): void;
  onManageFolders?(email: string): void;
}) {
  const { pending: busyEmail, error, setError, runFor } = useSettingsOperation();
  const [accountSetup, setAccountSetup] = useState<
    "provider" | "gmail-oauth" | "microsoft-imap" | "imap" | "gmail-app-password" | null
  >(null);
  const accountSetupId = useId();
  const addButton = useRef<HTMLButtonElement>(null);
  const restoreAddFocus = useRef(false);
  const [imapSaved, setImapSaved] = useState(false);
  const [confirmEmail, setConfirmEmail] = useState<string | null>(null);
  const disconnectTrigger = useRef<HTMLElement | null>(null);
  const [advancedAccounts, setAdvancedAccounts] = useState<string[]>([]);
  const [sendingAddressesEmail, setSendingAddressesEmail] = useState<string | null>(null);
  const [editingDeviceEmail, setEditingDeviceEmail] = useState<string | null>(null);
  const inSyncGroup = useActiveAccountSyncGroup();
  const [switchingEmail, setSwitchingEmail] = useState<string | null>(null);
  const [changingClientEmail, setChangingClientEmail] = useState<string | null>(null);
  // IMAP reconnects happen in the account's Server editor (a password, not a
  // browser sign-in); the header button bumps this to open and focus it.
  const [imapReconnect, setImapReconnect] = useState<{ email: string; request: number } | null>(null);
  const [settingUpImap, setSettingUpImap] = useState<string | null>(null);
  const [settingUpMicrosoft, setSettingUpMicrosoft] = useState<string | null>(null);
  const [changingMicrosoftClientEmail, setChangingMicrosoftClientEmail] = useState<string | null>(null);

  useEffect(() => {
    if (restoreAddFocus.current && busyEmail === null) {
      restoreAddFocus.current = false;
      addButton.current?.focus();
    }
  }, [busyEmail]);

  const move = (index: number, direction: -1 | 1) => {
    const account = accounts[index];
    const next = moveItem(accounts, index, direction);
    if (account && next) runFor(account.email, () => onReorder(next.map((item) => item.email)));
  };

  return (
    <section className="settings-section accounts-manager" aria-label="Mail Accounts">
      <div className="accounts-manager-header">
        <div>
          <h3>Connected Accounts</h3>
          <p className="settings-hint">
            ThreeStrands keeps accounts separate and merges their inboxes by default.
            Use the sidebar or command palette to filter to one account.
          </p>
        </div>
        <button
          ref={addButton}
          type="button"
          className="btn btn-primary settings-add-account"
          disabled={busyEmail !== null}
          aria-expanded={accountSetup !== null}
          aria-controls={accountSetupId}
          onClick={() => {
            setAccountSetup(accountSetup === null ? "provider" : null);
            setImapSaved(false);
          }}
        >
          <Plus size={ICON_SIZE.md} />
          {busyEmail === "__add__" ? "Waiting for Google…" : "Add Account"}
        </button>
      </div>
      <div id={accountSetupId} className="account-setup-panel" hidden={accountSetup === null}>
        {accountSetup === "provider" && (
          <div className="account-provider-picker" role="group" aria-label="Choose an account type">
            <span>Choose an account type:</span>
            <button type="button" className="btn" disabled={busyEmail !== null}
              onClick={() => setAccountSetup("gmail-oauth")}>
              Work Gmail
            </button>
            <button type="button" className="btn" disabled={busyEmail !== null}
              onClick={() => setAccountSetup("gmail-app-password")}>
              Personal Gmail
            </button>
            <button type="button" className="btn" disabled={busyEmail !== null}
              onClick={() => setAccountSetup("microsoft-imap")}>
              Outlook.com / Microsoft 365
            </button>
            <button type="button" className="btn" disabled={busyEmail !== null}
              onClick={() => setAccountSetup("imap")}>
              IMAP Account
            </button>
          </div>
        )}
        {accountSetup === "gmail-oauth" && oauthClients && (
          <GoogleOAuthClientPicker
            clients={oauthClients.clients}
            authStatus={authStatus}
            mode="mail"
            allowDefaultOption={Boolean(authStatus?.envOverride)}
            defaultOptionLabel="Custom Google sign-in"
            submitLabel={busyEmail === "__add__" ? "Waiting for Google…" : "Sign in with Google"}
            busy={busyEmail !== null}
            onPickFile={oauthClients.pickFile}
            onStageOrgCode={oauthClients.stageOrgCode}
            onSaveStaged={oauthClients.saveStaged}
            onCancelStaged={oauthClients.cancelStaged}
            onChoosePersonalGmail={() => setAccountSetup("gmail-app-password")}
            onCancel={() => {
              setAccountSetup(null);
              addButton.current?.focus();
            }}
            onSubmit={async ({ oauthClientId }) => {
              await runFor("__add__", async () => {
                await onAdd(oauthClientId);
                restoreAddFocus.current = true;
                setAccountSetup(null);
              });
            }}
          />
        )}
        {accountSetup === "gmail-oauth" && !oauthClients && (
          <div className="oauth-client-picker">
            <div className="oauth-client-picker-actions">
              <button
                type="button"
                className="btn btn-primary"
                disabled={busyEmail !== null}
                onClick={() => runFor("__add__", async () => {
                  await onAdd();
                  restoreAddFocus.current = true;
                  setAccountSetup(null);
                })}
              >
                {busyEmail === "__add__" ? "Waiting for Google…" : "Sign in with Google"}
              </button>
              <button
                type="button"
                className="btn"
                disabled={busyEmail !== null}
                onClick={() => {
                  setAccountSetup(null);
                  addButton.current?.focus();
                }}
              >
                Cancel
              </button>
            </div>
          </div>
        )}
        {accountSetup === "microsoft-imap" && <div>
          <MicrosoftImapSetup onCancel={() => {
            setAccountSetup(null);
            addButton.current?.focus();
          }} onConnected={async () => {
            await onImapConnected?.();
            setImapSaved(true);
            setAccountSetup(null);
            addButton.current?.focus();
          }} />
        </div>}
        {(accountSetup === "imap" || accountSetup === "gmail-app-password") && <div>
          <ImapAccountSetup gmailAppPassword={accountSetup === "gmail-app-password"} onCancel={() => {
            setAccountSetup(null);
            addButton.current?.focus();
          }} onConnected={async () => {
            await onImapConnected?.();
            setImapSaved(true);
            setAccountSetup(null);
            addButton.current?.focus();
          }} />
        </div>}
      </div>
      {imapSaved && <p role="status">Account connected. Syncing mail…</p>}
      {accounts.length === 0 ? (
        <div className="accounts-empty">
          <span className="accounts-empty-icon"><Mail size={ICON_SIZE.lg} /></span>
          <strong>No accounts connected</strong>
          <p>Add a Work Gmail, Personal Gmail, Outlook.com / Microsoft 365, or IMAP account to start syncing mail.</p>
        </div>
      ) : (
        <ul className="accounts-list">
          {accounts.map((account, index) => {
            const name = account.nickname?.trim() || account.displayName || account.email;
            const microsoftOAuth = isMicrosoftOAuthImap(account);
            const clientLabel = account.oauthClientMissing
              ? (microsoftOAuth ? "Microsoft setup missing" : "Google setup missing")
              : account.oauthClientName && `Uses ${account.oauthClientName}`;
            const secondaryLine = [
              name !== account.email ? account.email : null,
              account.provider === "gmail" || microsoftOAuth ? clientLabel : null,
              account.lastSyncedAt ? `Last synced ${formatTimeOnly(account.lastSyncedAt)}` : "Not synced yet",
            ].filter(Boolean).join(" · ");
            const actions: MoreAction[] = [];
            if (inSyncGroup) {
              actions.push({ label: "IMAP Editing Device…", onSelect: () => setEditingDeviceEmail(account.email) });
            }
            if (onSignatureDefaults) {
              actions.push({ label: "Signature Defaults…", onSelect: () => onSignatureDefaults(account.email) });
            }
            if (account.provider === "imap") {
              actions.push({ label: "Sending Addresses…", onSelect: () => setSendingAddressesEmail(account.email) });
            }
            if (microsoftOAuth) {
              actions.push({
                label: "Change Microsoft Entra client…",
                disabled: busyEmail !== null,
                onSelect: () => {
                  setConfirmEmail(null);
                  setChangingMicrosoftClientEmail((current) => current === account.email ? null : account.email);
                },
              });
            }
            if (account.provider === "gmail") {
              actions.push(
                { label: "Aliases…", onSelect: () => setSendingAddressesEmail(account.email) },
                ...(oauthClients ? [{
                  label: "Change Google Sign-in Setup…",
                  disabled: busyEmail !== null || switchingEmail !== null,
                  onSelect: () => {
                    setConfirmEmail(null);
                    setChangingClientEmail((current) => current === account.email ? null : account.email);
                  },
                }] : []),
                {
                  label: "Switch to Gmail via IMAP…",
                  disabled: busyEmail !== null || switchingEmail !== null,
                  onSelect: () => {
                    setConfirmEmail(null);
                    setChangingClientEmail(null);
                    setSwitchingEmail(account.email);
                  },
                },
              );
            }
            actions.push({
              label: "Disconnect…",
              disabled: busyEmail !== null || switchingEmail === account.email,
              onSelect: () => {
                disconnectTrigger.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
                setConfirmEmail(account.email);
              },
            });
            const advancedOpen = advancedAccounts.includes(account.email);
            const advancedId = `${accountSetupId}-advanced-${index}`;
            const canManageFolders = onManageFolders && account.onThisDevice && account.provider === "imap" &&
              labelCapabilities(account.labelModel).canManageFolders;
            return (
            <li className="account-card" key={account.email}>
              <div className="account-card-row">
                <AccountColorInput
                  email={account.email}
                  color={account.color}
                  name={name}
                  logo={accountLogos?.get(account.email)}
                  onCommit={(color) =>
                    onSetColor(account.email, color).catch((reason: unknown) => {
                      setError(errorMessage(reason));
                      throw reason;
                    })
                  }
                />
                <div className="account-card-identity">
                  <div className="account-card-heading">
                    <strong title={name}>{name}</strong>
                    {/* The sync time already says a healthy account is
                        connected; the badge only appears when it needs action. */}
                    {account.status === "connected" ? null : <AccountStatusBadge status={account.status} />}
                  </div>
                  <span className="account-card-email" title={secondaryLine}>{secondaryLine}</span>
                </div>
                {account.status === "needs_reauth" && microsoftOAuth ? (
                  <button
                    type="button"
                    className="btn btn-sm btn-primary account-reconnect"
                    disabled={busyEmail !== null}
                    onClick={() => {
                      if (account.oauthClientMissing) {
                        setChangingMicrosoftClientEmail(account.email);
                      } else {
                        void runFor(`reconnect:${account.email}`, () => onReconnect(account.email, account.oauthClientId ?? undefined));
                      }
                    }}
                  >
                    {busyEmail === `reconnect:${account.email}` ? "Waiting for Microsoft…" : "Reconnect"}
                  </button>
                ) : account.status === "needs_reauth" && account.provider === "imap" ? (
                  <button
                    type="button"
                    className="btn btn-sm btn-primary account-reconnect"
                    disabled={busyEmail !== null}
                    onClick={() => {
                      if (!advancedOpen) setAdvancedAccounts([...advancedAccounts, account.email]);
                      setImapReconnect((current) => ({ email: account.email, request: (current?.request ?? 0) + 1 }));
                    }}
                  >
                    Reconnect
                  </button>
                ) : account.status === "needs_reauth" ? (
                  <button
                    type="button"
                    className="btn btn-sm btn-primary account-reconnect"
                    disabled={busyEmail !== null || switchingEmail === account.email}
                    onClick={() => {
                      if (account.oauthClientMissing && oauthClients) {
                        setChangingClientEmail(account.email);
                      } else {
                        void runFor(`reconnect:${account.email}`, () => onReconnect(account.email));
                      }
                    }}
                  >
                    {busyEmail === `reconnect:${account.email}` ? "Waiting for Google…" : "Reconnect"}
                  </button>
                ) : null}
                <div className="account-card-heading-actions">
                  <span className="account-provider-badge">
                    {account.provider === "imap" ? "IMAP" : "Gmail"}
                  </span>
                  <MoreActionsMenu compact label={`More actions for ${account.email}`} actions={actions} />
                </div>
              </div>
              <div className="account-card-fields">
                <AccountNameInput
                  email={account.email}
                  name={account.nickname ?? null}
                  label="Account Nickname"
                  placeholder="Work, Personal…"
                  hint="Used for account icons. Only visible in ThreeStrands."
                  onCommit={(nickname) => onSetNickname(account.email, nickname).catch((reason: unknown) => {
                    setError(errorMessage(reason));
                    throw reason;
                  })}
                />
                <AccountNameInput
                  email={account.email}
                  name={account.displayName}
                  label="Sender Name"
                  placeholder="Your name"
                  hint="Shown to recipients in the From line."
                  onCommit={(name) =>
                    onSetDisplayName(account.email, name ?? "").catch((reason: unknown) => {
                      setError(errorMessage(reason));
                      throw reason;
                    })
                  }
                />
              </div>
              {(accounts.length > 1 || canManageFolders) && <div className="account-card-footer">
                {accounts.length > 1 ? (
                  <span className="account-reorder" role="group" aria-label={`Reorder accounts for ${account.email}`}>
                    <span className="account-reorder-label">Reorder accounts</span>
                    <button className="btn-icon btn-icon-sm"
                      type="button"
                      title="Move up"
                      aria-label={`Move ${account.email} up`}
                      disabled={index === 0 || busyEmail !== null}
                      onClick={() => move(index, -1)}
                    >
                      <ChevronUp size={ICON_SIZE.sm} />
                    </button>
                    <button className="btn-icon btn-icon-sm"
                      type="button"
                      title="Move down"
                      aria-label={`Move ${account.email} down`}
                      disabled={index === accounts.length - 1 || busyEmail !== null}
                      onClick={() => move(index, 1)}
                    >
                      <ChevronDown size={ICON_SIZE.sm} />
                    </button>
                  </span>
                ) : null}
                {canManageFolders && (
                  <button type="button" className="btn btn-sm" disabled={busyEmail !== null}
                    onClick={() => onManageFolders(account.email)}>Manage Folders…</button>
                )}
              </div>}
              {account.provider === "imap" && sendingAddressesEmail === account.email && (
                <ImapSendingAddressesDialog account={account.email} onClose={() => setSendingAddressesEmail(null)} />
              )}
              {account.provider === "gmail" && sendingAddressesEmail === account.email && (
                <GmailSendingSettings account={account.email} onClose={() => setSendingAddressesEmail(null)} />
              )}
              {switchingEmail === account.email && <SwitchGmailToImap
                email={account.email}
                inSyncGroup={inSyncGroup}
                onCancel={() => setSwitchingEmail(null)}
                onSwitched={async () => {
                  setSwitchingEmail(null);
                  setImapSaved(true);
                  try {
                    await (onGmailImapSwitched ?? onImapConnected)?.();
                  } catch (reason) {
                    setError(errorMessage(reason));
                  }
                }}
              />}
              {changingClientEmail === account.email && oauthClients ? (
                <GoogleOAuthClientPicker
                  clients={oauthClients.clients}
                  authStatus={authStatus}
                  mode="mail"
                  allowDefaultOption={Boolean(authStatus?.envOverride)}
                  defaultOptionLabel="Custom Google sign-in"
                  initialClientId={account.oauthClientId}
                  submitLabel={busyEmail === `reconnect:${account.email}` ? "Waiting for Google…" : "Sign in with Google"}
                  busy={busyEmail !== null}
                  onPickFile={oauthClients.pickFile}
                  onStageOrgCode={oauthClients.stageOrgCode}
                  onSaveStaged={oauthClients.saveStaged}
                  onCancelStaged={oauthClients.cancelStaged}
                  onCancel={() => setChangingClientEmail(null)}
                  onSubmit={async ({ oauthClientId }) => {
                    await runFor(`reconnect:${account.email}`, async () => {
                      await onReconnect(account.email, oauthClientId);
                      setChangingClientEmail(null);
                    });
                  }}
                />
              ) : null}
              {changingMicrosoftClientEmail === account.email ? (
                <MicrosoftEntraClientPicker
                  initialClientId={account.oauthClientId}
                  submitLabel={busyEmail === `reconnect:${account.email}` ? "Waiting for Microsoft…" : "Reconnect with This Client"}
                  busy={busyEmail !== null}
                  onCancel={() => setChangingMicrosoftClientEmail(null)}
                  onSubmit={async (oauthClientId) => {
                    await runFor(`reconnect:${account.email}`, async () => {
                      await onReconnect(account.email, oauthClientId);
                      setChangingMicrosoftClientEmail(null);
                    });
                  }}
                />
              ) : null}
              {confirmEmail === account.email ? (
                <AccountDisconnectConfirm
                  kind="mail"
                  inSyncGroup={inSyncGroup}
                  email={account.email}
                  disabled={busyEmail !== null}
                  onCancel={() => {
                    setConfirmEmail(null);
                    disconnectTrigger.current?.focus();
                  }}
                  onDisconnect={() => {
                    runFor(account.email, () => onRemove(account.email));
                    setConfirmEmail(null);
                  }}
                  onRemoveEverywhere={() => {
                    runFor(account.email, () => onRemoveEverywhere(account.email));
                    setConfirmEmail(null);
                  }}
                />
              ) : null}
              {account.provider === "imap" && (
                <div className="account-advanced">
                  <button
                    type="button"
                    className="account-advanced-toggle"
                    aria-label="Advanced settings"
                    aria-expanded={advancedOpen}
                    aria-controls={advancedId}
                    aria-describedby={`${advancedId}-hint`}
                    onClick={() => setAdvancedAccounts(advancedOpen
                      ? advancedAccounts.filter((email) => email !== account.email)
                      : [...advancedAccounts, account.email])}
                  >
                    <ChevronDown size={ICON_SIZE.sm} aria-hidden="true" />
                    <span>
                      <strong>Advanced settings</strong>
                      <small id={`${advancedId}-hint`}>Attachments, sent folder, and server settings</small>
                    </span>
                  </button>
                  <div id={advancedId} className="account-advanced-body" hidden={!advancedOpen}>
                    <ImapAttachmentSettings account={account.email} />
                    <ImapSendingSettings account={account.email} />
                    <ImapServerSettings
                      account={account.email}
                      needsReconnect={account.status === "needs_reauth"}
                      reconnectRequest={imapReconnect?.email === account.email ? imapReconnect.request : 0}
                      onConnected={() => onImapConnected?.()}
                    />
                  </div>
                </div>
              )}
            </li>
            );
          })}
        </ul>
      )}
      {availableAccounts.length > 0 ? (
        <section className="available-accounts" aria-labelledby={`${accountSetupId}-available`}>
          <h4 id={`${accountSetupId}-available`}>{inSyncGroup ? "On Your Other Devices" : "Ready to Set Up"}</h4>
          <p className="settings-hint">
            {inSyncGroup
              ? "These accounts are set up on another device. Set one up here to sync its mail on this device too."
              : "Finish setting up these accounts to start syncing mail."}
          </p>
          <ul className="accounts-list">
            {availableAccounts.map((account) => {
              const name = account.nickname?.trim() || account.displayName || account.email;
              return (
                <li className="account-card available-account" key={account.email}>
                  <div className="account-card-row">
                    <span className="account-card-avatar" style={{ background: account.color }} aria-hidden="true">
                      {name.charAt(0).toUpperCase()}
                    </span>
                    <div className="account-card-identity">
                      <strong title={name}>{name}</strong>
                      {name !== account.email ? <span className="account-card-email" title={account.email}>{account.email}</span> : null}
                    </div>
                    <button
                      type="button"
                      className="btn btn-sm account-set-up-here"
                      disabled={busyEmail !== null}
                      aria-expanded={account.provider === "imap" ? (isMicrosoftOAuthImap(account) ? settingUpMicrosoft === account.email : settingUpImap === account.email) : undefined}
                      aria-label={`Set up ${account.email}${inSyncGroup ? " on this device" : ""}`}
                      onClick={() => {
                        if (isMicrosoftOAuthImap(account)) {
                          setSettingUpMicrosoft((current) => current === account.email ? null : account.email);
                        } else if (account.provider === "imap") {
                          setSettingUpImap((current) => current === account.email ? null : account.email);
                        } else if (oauthClients && (oauthClients.clients.length > 0 || !authStatus?.envOverride)) {
                          setChangingClientEmail((current) => current === account.email ? null : account.email);
                        } else {
                          void runFor(`reconnect:${account.email}`, () => onReconnect(account.email));
                        }
                      }}
                    >
                      {busyEmail === `reconnect:${account.email}` ? "Waiting for Google…" : inSyncGroup ? "Set Up Here" : "Set Up"}
                    </button>
                    {inSyncGroup ? (
                      <MoreActionsMenu
                        label={`More actions for ${account.email}`}
                        actions={[{ label: "IMAP Editing Device…", onSelect: () => setEditingDeviceEmail(account.email) }]}
                      />
                    ) : null}
                    <span className="account-provider-badge">
                      {account.provider === "imap" ? "IMAP" : "Gmail"}
                    </span>
                  </div>
                  {settingUpMicrosoft === account.email ? (
                    <MicrosoftImapSetup
                      initialEmail={account.email}
                      initialClientId={account.oauthClientId}
                      onCancel={() => setSettingUpMicrosoft(null)}
                      onConnected={async () => {
                        setSettingUpMicrosoft(null);
                        await onImapConnected?.();
                      }}
                    />
                  ) : null}
                  {settingUpImap === account.email ? (
                    <ImapSetUpHere
                      email={account.email}
                      onCancel={() => setSettingUpImap(null)}
                      onConnected={async () => {
                        setSettingUpImap(null);
                        await onImapConnected?.();
                      }}
                    />
                  ) : null}
                  {changingClientEmail === account.email && oauthClients ? (
                    <GoogleOAuthClientPicker
                      clients={oauthClients.clients}
                      authStatus={authStatus}
                      mode="mail"
                      allowDefaultOption={Boolean(authStatus?.envOverride)}
                      defaultOptionLabel="Custom Google sign-in"
                      initialClientId={account.oauthClientId}
                      submitLabel={busyEmail === `reconnect:${account.email}` ? "Waiting for Google…" : "Sign in with Google"}
                      busy={busyEmail !== null}
                      onPickFile={oauthClients.pickFile}
                      onStageOrgCode={oauthClients.stageOrgCode}
                      onSaveStaged={oauthClients.saveStaged}
                      onCancelStaged={oauthClients.cancelStaged}
                      onCancel={() => setChangingClientEmail(null)}
                      onSubmit={async ({ oauthClientId }) => {
                        await runFor(`reconnect:${account.email}`, async () => {
                          await onReconnect(account.email, oauthClientId);
                          setChangingClientEmail(null);
                        });
                      }}
                    />
                  ) : null}
                </li>
              );
            })}
          </ul>
        </section>
      ) : null}
      {editingDeviceEmail ? <ImapLabelEditorSettings accountId={editingDeviceEmail} onClose={() => setEditingDeviceEmail(null)} /> : null}
      {onManageOrganizations ? (
        <div className="oauth-clients-section">
          <button type="button" className="btn btn-sm" onClick={onManageOrganizations}>Manage Organizations…</button>
        </div>
      ) : null}
      {error ? <p className="form-error" role="alert">{error}</p> : null}
    </section>
  );
}

/**
 * Sets up an IMAP account listed from another device. An account whose
 * server settings arrived with a settings import only needs this device's
 * password (and any per-install username or certificate); one that arrived
 * by replicated sync has no server settings here yet, so it gets full setup.
 */
function ImapSetUpHere({ email, onConnected, onCancel }: {
  email: string;
  onConnected(): Promise<void>;
  onCancel(): void;
}) {
  const [hasSettings, setHasSettings] = useState<boolean | null>(null);
  useEffect(() => {
    let current = true;
    mailClient.getImapConnectionSettings(email).then(
      () => { if (current) setHasSettings(true); },
      () => { if (current) setHasSettings(false); },
    );
    return () => { current = false; };
  }, [email]);
  if (hasSettings === null) return <p role="status">Loading…</p>;
  return hasSettings
    ? <ImapServerSettings account={email} needsReconnect onConnected={onConnected} />
    : <ImapAccountSetup initialEmail={email} onCancel={onCancel} onConnected={onConnected} />;
}

/**
 * A settings text field that saves itself on Enter or blur, with an inline
 * Saving/Saved status in place of a per-field button. The input stays
 * focusable while saving (read-only, not disabled) so Enter doesn't drop
 * focus; a failed save keeps the edit for another try.
 */
function AccountNameInput({
  email,
  name,
  label,
  placeholder,
  hint,
  onCommit,
}: {
  email: string;
  name: string | null;
  label: string;
  placeholder: string;
  hint: string;
  onCommit(name: string | null): Promise<void>;
}) {
  const [value, setValue] = useState(name ?? "");
  const [state, setState] = useState<"idle" | "saving" | "saved">("idle");
  const savedTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const inputId = useId();
  const hintId = useId();
  const normalized = value.trim();
  const saved = name?.trim() ?? "";

  useEffect(() => setValue(name ?? ""), [name]);
  useEffect(() => () => {
    if (savedTimer.current) clearTimeout(savedTimer.current);
  }, []);

  const commit = () => {
    if (state === "saving" || normalized === saved) return;
    if (savedTimer.current) clearTimeout(savedTimer.current);
    setState("saving");
    void onCommit(normalized || null)
      .then(() => {
        setState("saved");
        savedTimer.current = setTimeout(() => setState("idle"), SAVED_STATUS_MS);
      }, (reason: unknown) => {
        setState("idle");
        logBackgroundFailure("Account name save")(reason);
      });
  };

  return (
    <form
      className="account-name-field"
      onSubmit={(event) => {
        event.preventDefault();
        commit();
      }}
    >
      <span className="account-name-field-label">
        <label htmlFor={inputId}>{label}</label>
        <span className="account-name-field-status" role="status">
          {state === "saving" ? "Saving…" : state === "saved" ? <><Check size={ICON_SIZE.xs} aria-hidden="true" />Saved</> : null}
        </span>
      </span>
      <input
        id={inputId}
        aria-label={`${label} for ${email}`}
        aria-describedby={hintId}
        aria-busy={state === "saving"}
        value={value}
        maxLength={200}
        placeholder={placeholder}
        readOnly={state === "saving"}
        onChange={(event) => setValue(event.target.value)}
        onBlur={commit}
      />
      <small id={hintId}>{hint}</small>
    </form>
  );
}

/**
 * A color swatch that saves on its own debounced schedule instead of on
 * every drag tick. `<input type="color">` fires `onChange` continuously
 * while the native picker is open, not just once on commit — driving that
 * straight into a save-and-disable cycle (the previous implementation) could
 * disable the input mid-drag and drop the rest of the gesture, so only the
 * first flicker of color ever got saved. Local `value` gives smooth
 * dragging; `color` (the saved value) is only adopted once no locally
 * committed save is still in flight, so a slow save can't snap the swatch
 * back to a stale color out from under the user. A pick still waiting on
 * the debounce when the swatch unmounts (Settings closed) is saved at once
 * rather than dropped.
 */
function AccountColorInput({
  email,
  color,
  name,
  logo,
  onCommit,
}: {
  email: string;
  color: string;
  name: string;
  logo?: string;
  onCommit(color: string): Promise<void>;
}) {
  const [value, setValue] = useState(color);
  const pendingCount = useRef(0);
  const timer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const unsaved = useRef<string | null>(null);
  const commit = useRef(onCommit);
  commit.current = onCommit;

  const save = () => {
    timer.current = null;
    const next = unsaved.current;
    unsaved.current = null;
    if (next === null) return;
    pendingCount.current++;
    commit.current(next)
      .catch(logBackgroundFailure("Account color save"))
      .finally(() => { pendingCount.current--; });
  };

  useEffect(() => {
    if (pendingCount.current === 0) setValue(color);
  }, [color]);

  useEffect(() => () => {
    if (!timer.current) return;
    clearTimeout(timer.current);
    save();
  }, []);

  // The avatar is the swatch: the picker input covers it invisibly, so the
  // account's color is changed where it is shown.
  return (
    <span className="account-card-avatar account-avatar-color" style={{ "--account-mark-background": value } as CSSProperties} title="Change account color">
      <AccountMark name={name} logo={logo} />
      <input
        type="color"
        aria-label={`Color for ${email}`}
        value={value}
        onChange={(event) => {
          const next = event.target.value;
          setValue(next);
          unsaved.current = next;
          if (timer.current) clearTimeout(timer.current);
          timer.current = setTimeout(save, 200);
        }}
      />
    </span>
  );
}
