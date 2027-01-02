import { isHolidayCalendar } from "./calendarAvailability";
import { calendarsForAccount } from "./calendarVisibility";
import { CircleAlert, CalendarDays, ChevronDown, ChevronUp, Plus } from "lucide-react";
import { CalendarColorRow } from "./CalendarColorMenu";
import { useEffect, useId, useRef, useState } from "react";
import type { Account, AuthStatus, CalendarAccount, CalendarOption, CalendarProvider } from "./domain";
import type { GoogleOAuthClientsState } from "./settingsPanelTypes";
import { GoogleOAuthClientPicker } from "./GoogleOAuthClientPicker";
import { MicrosoftOAuthClientPicker } from "./MicrosoftOAuthClientPicker";
import { isPublicGmailAddress } from "./emailAddress";
import { AccountMark } from "./AccountMark";
import { MoreActionsMenu, type MoreAction } from "./MoreActionsMenu";
import { moveItem, useSettingsOperation } from "./settingsOperations";
import { ICON_SIZE } from "./iconSizes";
import { formatShortcut } from "./shortcutLabels";
import { AccountStatusBadge, AccountDisconnectConfirm, useActiveAccountSyncGroup } from "./accountSettingsParts";

type FocusReturnTarget =
  | { kind: "element"; element: HTMLElement | null }
  | { kind: "reconnect"; email: string };

function describeAvailabilitySummary(accountCalendars: CalendarOption[]): string {
  const hasHolidays = accountCalendars.some((calendar) => isHolidayCalendar(calendar.id));
  const selected = accountCalendars.filter(
    (calendar) => !isHolidayCalendar(calendar.id) && (calendar.availabilitySelected ?? calendar.primary),
  );
  const base = selected.length === 0
    ? "None selected"
    : selected.length === 1 && selected[0]!.primary
      ? "Primary calendar only"
      : selected.length === 1
        ? selected[0]!.name
        : `${selected.length} calendars selected`;
  return hasHolidays ? `${base} · Holidays included` : base;
}

export function CalendarAccountsSettings({
  authStatus,
  oauthClients,
  mailAccounts,
  accountLogos,
  accounts,
  calendars,
  calendarsError,
  calendarFailures,
  calendarsLoaded,
  onAdd,
  onReconnect,
  onRemove,
  onRemoveEverywhere,
  onReorder,
  onSetSelection,
  onSetAvailabilitySelection,
}: {
  authStatus: AuthStatus | null;
  oauthClients?: GoogleOAuthClientsState;
  mailAccounts?: ReadonlyArray<Pick<Account, "email" | "color" | "displayName" | "nickname">>;
  accountLogos?: ReadonlyMap<string, string>;
  accounts: CalendarAccount[];
  calendars: CalendarOption[];
  calendarsError: string | null;
  /** Per-account listing failures, keyed by account email. Whole-call failures stay in `calendarsError`. */
  calendarFailures?: Record<string, string>;
  calendarsLoaded: boolean;
  onAdd(oauthClientId?: string, provider?: CalendarProvider): Promise<void>;
  onReconnect(
    email: string,
    options?: { oauthClientId?: string; useDefaultClient?: boolean },
  ): Promise<void>;
  onRemove(email: string): Promise<void>;
  onRemoveEverywhere(email: string): Promise<void>;
  onReorder(emails: string[]): Promise<void>;
  onSetSelection(accountId: string, calendarIds: string[]): Promise<void>;
  onSetAvailabilitySelection(accountId: string, calendarIds: string[]): Promise<void>;
}) {
  const { pending: busyEmail, error, errorKey, runFor } = useSettingsOperation();
  const sectionId = useId();
  const inSyncGroup = useActiveAccountSyncGroup();
  const [confirmEmail, setConfirmEmail] = useState<string | null>(null);
  const [addingMode, setAddingMode] = useState<"google" | "microsoft" | null>(null);
  const [changingClientEmail, setChangingClientEmail] = useState<string | null>(null);
  const [availabilityAccounts, setAvailabilityAccounts] = useState<string[]>([]);

  const actionReturnTarget = useRef<FocusReturnTarget | null>(null);
  const pendingRestoreFocus = useRef<FocusReturnTarget | null>(null);
  const reconnectButtonRefs = useRef(new Map<string, HTMLButtonElement | null>());
  const addTriggerRef = useRef<HTMLElement | null>(null);
  const pendingRestoreAddFocus = useRef(false);

  useEffect(() => {
    const target = pendingRestoreFocus.current;
    if (!target) return;
    pendingRestoreFocus.current = null;
    if (target.kind === "reconnect") {
      reconnectButtonRefs.current.get(target.email)?.focus();
    } else {
      target.element?.focus();
    }
  }, [changingClientEmail, confirmEmail]);

  useEffect(() => {
    if (addingMode === null && pendingRestoreAddFocus.current) {
      pendingRestoreAddFocus.current = false;
      addTriggerRef.current?.focus();
    }
  }, [addingMode]);

  const hasImportedClients = (oauthClients?.clients.length ?? 0) > 0;
  const hasDefaultClient = Boolean(authStatus?.bundledCalendar || authStatus?.envOverride);
  const connectWithDefault = Boolean(authStatus?.bundledCalendar) || (hasDefaultClient && !hasImportedClients);
  const defaultClientLabel = authStatus?.bundledCalendar
    ? "ThreeStrands (default)"
    : "Custom Google sign-in";

  const errorForAccount = (email: string) =>
    error && (errorKey === email || errorKey === `reconnect:${email}`) ? error : null;
  const hasAccountError = Boolean(
    error && accounts.some((account) => errorKey === account.email || errorKey === `reconnect:${account.email}`),
  );

  const toggleAddPicker = (mode: "google" | "microsoft") => {
    if (addingMode !== mode) {
      addTriggerRef.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    }
    setAddingMode((current) => current === mode ? null : mode);
  };

  const move = (index: number, direction: -1 | 1) => {
    const account = accounts[index];
    const next = moveItem(accounts, index, direction);
    if (account && next) runFor(account.email, () => onReorder(next.map((item) => item.email)));
  };

  return (
    <section className="settings-section accounts-manager" aria-label="Calendar Accounts">
      <div className="accounts-manager-header">
        <div>
          <h3>Connected Calendars</h3>
          <p className="settings-hint">
            Google Calendar and Outlook.com / Microsoft 365 calendars are connected separately from mail.
            Each account gets its own Calendar consent and keychain credential.
            {authStatus?.bundledCalendar
              ? " ThreeStrands’ default sign-in works for personal and work Google accounts; organization setups are optional for Google Workspace."
              : ""}
          </p>
        </div>
        <div className="calendar-connect-actions">
          <button
            type="button"
            className="btn btn-primary settings-add-account"
            disabled={busyEmail !== null}
            aria-expanded={oauthClients && !connectWithDefault ? addingMode === "google" : undefined}
            onClick={() => {
              if (!oauthClients || connectWithDefault) {
                setAddingMode(null);
                void runFor("__add__", () => onAdd());
              } else {
                toggleAddPicker("google");
              }
            }}
          >
            <Plus size={ICON_SIZE.md} />
            {busyEmail === "__add__" ? "Waiting for Google…" : "Connect Calendar"}
          </button>
          {oauthClients && connectWithDefault ? (
            <button
              type="button"
              className="btn"
              disabled={busyEmail !== null}
              aria-expanded={addingMode === "google"}
              onClick={() => toggleAddPicker("google")}
            >
              Use Workspace Setup…
            </button>
          ) : null}
          <button
            type="button"
            className="btn"
            disabled={busyEmail !== null}
            aria-expanded={addingMode === "microsoft"}
            onClick={() => toggleAddPicker("microsoft")}
          >
            Connect Microsoft Calendar
          </button>
        </div>
      </div>
      {addingMode === "google" && oauthClients ? (
        <div className="account-setup-panel">
          <GoogleOAuthClientPicker
            clients={oauthClients.clients}
            authStatus={authStatus}
            mode="calendar"
            allowDefaultOption={hasDefaultClient && !connectWithDefault}
            defaultOptionLabel={defaultClientLabel}
            submitLabel={busyEmail === "__add__" ? "Waiting for Google…" : "Connect Calendar"}
            busy={busyEmail !== null}
            onPickFile={oauthClients.pickFile}
            onStageOrgCode={oauthClients.stageOrgCode}
            onSaveStaged={oauthClients.saveStaged}
            onCancelStaged={oauthClients.cancelStaged}
            onCancel={() => {
              pendingRestoreAddFocus.current = true;
              setAddingMode(null);
            }}
            onSubmit={async ({ oauthClientId }) => {
              await runFor("__add__", async () => {
                await onAdd(oauthClientId);
                setAddingMode(null);
              });
            }}
          />
        </div>
      ) : null}
      {addingMode === "microsoft" ? (
        <div className="account-setup-panel">
          <MicrosoftOAuthClientPicker
            submitLabel={busyEmail === "__add_microsoft__" ? "Waiting for Microsoft…" : "Connect Microsoft Calendar"}
            busy={busyEmail !== null}
            onCancel={() => {
              pendingRestoreAddFocus.current = true;
              setAddingMode(null);
            }}
            onSubmit={async (oauthClientId) => {
              await runFor("__add_microsoft__", async () => {
                await onAdd(oauthClientId || undefined, "microsoft");
                pendingRestoreAddFocus.current = true;
                setAddingMode(null);
              });
            }}
          />
        </div>
      ) : null}
      {calendarsError ? <p className="form-error" role="alert">{calendarsError}</p> : null}
      {error && !hasAccountError ? <p className="form-error" role="alert">{error}</p> : null}
      {accounts.length === 0 && authStatus && !authStatus.calendarConfigured && !hasImportedClients && !authStatus.microsoftOAuthConfigured ? (
        <div className="notice accounts-config-notice">
          <CircleAlert size={ICON_SIZE.md} />
          <div>
            <strong>Calendar setup is needed</strong>
            <p>Use a Google setup file or join code from your administrator, or add a Microsoft Entra client to connect a calendar.</p>
          </div>
        </div>
      ) : null}
      {accounts.length === 0 ? (
        <div className="accounts-empty">
          <span className="accounts-empty-icon"><CalendarDays size={ICON_SIZE.lg} /></span>
          <strong>No calendars connected</strong>
          <p>Connect Google Calendar or Microsoft Calendar to use the {formatShortcut("t")} shortcut and see your live schedule.</p>
        </div>
      ) : (
        <ul className="accounts-list">
          {accounts.map((account, index) => {
            const accountCalendars = calendarsForAccount(account.email, calendars);
            const matchedMail = mailAccounts?.find(
              (item) => item.email.toLowerCase() === account.email.toLowerCase(),
            );
            const logo = accountLogos?.get(account.email)
              ?? (matchedMail ? accountLogos?.get(matchedMail.email) : undefined);
            const markName = matchedMail?.nickname?.trim() || matchedMail?.displayName || account.email;
            const shownCount = accountCalendars.filter((calendar) => calendar.selected).length;
            const isMicrosoft = account.provider === "microsoft";
            const subtitle = [
              isMicrosoft ? "Microsoft Calendar" : null,
              account.oauthClientName ? `Uses ${account.oauthClientName}` : null,
              account.status === "connected" && calendarsLoaded && !calendarsError && accountCalendars.length > 0
                ? `${shownCount} of ${accountCalendars.length} ${accountCalendars.length === 1 ? "calendar" : "calendars"} shown`
                : null,
            ].filter(Boolean).join(" · ");
            const cardError = errorForAccount(account.email);
            const accountFailure = calendarFailures?.[account.email] ?? null;
            const availabilityOpen = availabilityAccounts.includes(account.email);
            const availabilityId = `${sectionId}-availability-${index}`;
            const isPublicGmail = !isMicrosoft && isPublicGmailAddress(account.email);
            const defaultUnavailableForGmail = isPublicGmail && (
              Boolean(account.oauthClientMissing) || (authStatus !== null && !hasDefaultClient)
            );
            const missingHintId = `${sectionId}-missing-${index}`;
            const actions: MoreAction[] = [];
            if (isMicrosoft) {
              actions.push({
                label: "Change Microsoft Entra Client…",
                disabled: busyEmail !== null,
                onSelect: () => {
                  actionReturnTarget.current = {
                    kind: "element",
                    element: document.activeElement instanceof HTMLElement ? document.activeElement : null,
                  };
                  setConfirmEmail(null);
                  setChangingClientEmail((current) => current === account.email ? null : account.email);
                },
              });
            }
            if (!isMicrosoft && oauthClients && !isPublicGmail) {
              actions.push({
                label: "Change Google Sign-in Setup…",
                disabled: busyEmail !== null,
                onSelect: () => {
                  actionReturnTarget.current = {
                    kind: "element",
                    element: document.activeElement instanceof HTMLElement ? document.activeElement : null,
                  };
                  setConfirmEmail(null);
                  setChangingClientEmail((current) => current === account.email ? null : account.email);
                },
              });
            }
            actions.push({
              label: "Disconnect…",
              disabled: busyEmail !== null,
              onSelect: () => {
                actionReturnTarget.current = {
                  kind: "element",
                  element: document.activeElement instanceof HTMLElement ? document.activeElement : null,
                };
                setChangingClientEmail(null);
                setConfirmEmail(account.email);
              },
            });
            return (
            <li className="account-card" key={account.email}>
              <div className="account-card-row">
                <span
                  className="account-card-avatar calendar-account-avatar"
                  style={matchedMail?.color ? { background: matchedMail.color } : undefined}
                  aria-hidden="true"
                >
                  {logo ? <AccountMark name={markName} logo={logo} /> : <CalendarDays size={ICON_SIZE.lg} />}
                </span>
                <div className="account-card-identity">
                  <div className="account-card-heading">
                    <strong title={account.email}>{account.email}</strong>
                    <AccountStatusBadge status={account.status} />
                  </div>
                  {defaultUnavailableForGmail ? (
                    <span id={missingHintId} className="account-card-email account-card-email--attention">
                      ThreeStrands Calendar sign-in unavailable in this build
                    </span>
                  ) : account.oauthClientMissing ? (
                    <span className="account-card-email account-card-email--attention">{isMicrosoft ? "Microsoft Entra setup missing" : "Google setup missing"}</span>
                  ) : subtitle ? (
                    <span className="account-card-email">{subtitle}</span>
                  ) : null}
                </div>
                {account.status === "needs_reauth" && (isPublicGmail || changingClientEmail !== account.email) ? (
                  <button
                    ref={(element) => {
                      if (element) reconnectButtonRefs.current.set(account.email, element);
                      else reconnectButtonRefs.current.delete(account.email);
                    }}
                    type="button"
                    className="btn btn-sm btn-primary account-reconnect"
                    disabled={busyEmail !== null || defaultUnavailableForGmail}
                    aria-describedby={defaultUnavailableForGmail ? missingHintId : undefined}
                    onClick={() => {
                      if (isMicrosoft) {
                        if (account.oauthClientMissing) {
                          actionReturnTarget.current = { kind: "reconnect", email: account.email };
                          setConfirmEmail(null);
                          setChangingClientEmail(account.email);
                        } else {
                          void runFor(`reconnect:${account.email}`, () => onReconnect(account.email));
                        }
                      } else if (isPublicGmail) {
                        void runFor(
                          `reconnect:${account.email}`,
                          () => onReconnect(account.email, account.oauthClientId ? { useDefaultClient: true } : undefined),
                        );
                      } else if (account.oauthClientMissing && oauthClients) {
                        actionReturnTarget.current = { kind: "reconnect", email: account.email };
                        setConfirmEmail(null);
                        setChangingClientEmail(account.email);
                      } else {
                        void runFor(`reconnect:${account.email}`, () => onReconnect(account.email));
                      }
                    }}
                  >
                    {busyEmail === `reconnect:${account.email}` ? (isMicrosoft ? "Waiting for Microsoft…" : "Waiting for Google…") : "Reconnect"}
                  </button>
                ) : null}
                <div className="account-card-heading-actions">
                  <MoreActionsMenu compact label={`More actions for ${account.email}`} actions={actions} />
                </div>
              </div>
              {cardError ? <p className="form-error" role="alert">{cardError}</p> : null}
              {accountFailure ? <p className="form-error" role="alert">{accountFailure}</p> : null}
              {!isMicrosoft && !isPublicGmail && changingClientEmail === account.email && oauthClients ? (
                <GoogleOAuthClientPicker
                  clients={oauthClients.clients}
                  authStatus={authStatus}
                  mode="calendar"
                  allowDefaultOption={hasDefaultClient}
                  defaultOptionLabel={defaultClientLabel}
                  initialClientId={account.oauthClientId}
                  submitLabel={busyEmail === `reconnect:${account.email}` ? "Waiting for Google…" : "Reconnect Calendar"}
                  busy={busyEmail !== null}
                  onPickFile={oauthClients.pickFile}
                  onStageOrgCode={oauthClients.stageOrgCode}
                  onSaveStaged={oauthClients.saveStaged}
                  onCancelStaged={oauthClients.cancelStaged}
                  onCancel={() => {
                    pendingRestoreFocus.current = actionReturnTarget.current;
                    actionReturnTarget.current = null;
                    setChangingClientEmail(null);
                  }}
                  onSubmit={async ({ oauthClientId, useDefaultClient }) => {
                    await runFor(`reconnect:${account.email}`, async () => {
                      await onReconnect(account.email, { oauthClientId, useDefaultClient });
                      actionReturnTarget.current = null;
                      setChangingClientEmail(null);
                    });
                  }}
                />
              ) : null}
              {isMicrosoft && changingClientEmail === account.email ? (
                <MicrosoftOAuthClientPicker
                  initialClientId={account.oauthClientId}
                  submitLabel={busyEmail === `reconnect:${account.email}` ? "Waiting for Microsoft…" : "Reconnect Calendar"}
                  busy={busyEmail !== null}
                  onCancel={() => {
                    pendingRestoreFocus.current = actionReturnTarget.current;
                    actionReturnTarget.current = null;
                    setChangingClientEmail(null);
                  }}
                  onSubmit={async (oauthClientId) => {
                    await runFor(`reconnect:${account.email}`, async () => {
                      await onReconnect(account.email, oauthClientId ? { oauthClientId } : { useDefaultClient: true });
                      actionReturnTarget.current = null;
                      setChangingClientEmail(null);
                    });
                  }}
                />
              ) : null}
              {confirmEmail === account.email ? (
                <AccountDisconnectConfirm
                  kind="calendar"
                  provider={account.provider}
                  inSyncGroup={inSyncGroup}
                  email={account.email}
                  disabled={busyEmail !== null}
                  onCancel={() => {
                    pendingRestoreFocus.current = actionReturnTarget.current;
                    actionReturnTarget.current = null;
                    setConfirmEmail(null);
                  }}
                  onDisconnect={() => {
                    actionReturnTarget.current = null;
                    runFor(account.email, () => onRemove(account.email));
                    setConfirmEmail(null);
                  }}
                  onRemoveEverywhere={() => {
                    actionReturnTarget.current = null;
                    runFor(account.email, () => onRemoveEverywhere(account.email));
                    setConfirmEmail(null);
                  }}
                />
              ) : null}
              {account.status === "connected" ? (
                <fieldset className="calendar-picker">
                  <legend>Calendars shown in the sidebar</legend>
                  {accountCalendars.length === 0 ? (
                    <p>
                      {calendarsError || accountFailure
                        ? "Calendars couldn’t be loaded."
                        : calendarsLoaded
                          ? "No calendars found for this account."
                          : "Loading calendars…"}
                    </p>
                  ) : accountCalendars.map((calendar) => (
                      <CalendarColorRow key={calendar.id} accountId={account.email} calendarId={calendar.id} calendarName={calendar.name}>
                        <label>
                          <input
                            type="checkbox"
                            checked={calendar.selected}
                            disabled={busyEmail !== null}
                            onChange={(event) => {
                              const selected = calendars
                                .filter((candidate) =>
                                  candidate.accountId === account.email
                                  && candidate.selected
                                  && candidate.id !== calendar.id
                                )
                                .map((candidate) => candidate.id);
                              if (event.target.checked) selected.push(calendar.id);
                              runFor(account.email, () => onSetSelection(account.email, selected));
                            }}
                          />
                          <span>{calendar.name}{calendar.primary ? " (Primary)" : ""}</span>
                        </label>
                      </CalendarColorRow>
                    ))}
                </fieldset>
              ) : null}
              {account.status === "connected" && accountCalendars.length > 0 ? (
                <div className="account-advanced">
                  <button
                    type="button"
                    className="account-advanced-toggle"
                    aria-label="Calendars used for availability"
                    aria-expanded={availabilityOpen}
                    aria-controls={availabilityId}
                    aria-describedby={`${availabilityId}-summary`}
                    onClick={() => setAvailabilityAccounts((current) =>
                      availabilityOpen
                        ? current.filter((email) => email !== account.email)
                        : [...current, account.email],
                    )}
                  >
                    <ChevronDown size={ICON_SIZE.sm} aria-hidden="true" />
                    <span>
                      <strong>Calendars used for availability</strong>
                      <small id={`${availabilityId}-summary`}>{describeAvailabilitySummary(accountCalendars)}</small>
                    </span>
                  </button>
                  <div id={availabilityId} className="account-advanced-body" hidden={!availabilityOpen}>
                    <fieldset className="calendar-picker calendar-picker--nested">
                      <legend className="sr-only">Calendars used for availability</legend>
                      <p>Primary calendars are used by default. Holiday calendars are always included when available. These choices do not change which calendars are shown. Coworkers are checked using their primary calendar only.</p>
                      {accountCalendars.map((calendar) => <label key={calendar.id}>
                        <input type="checkbox" checked={isHolidayCalendar(calendar.id) || (calendar.availabilitySelected ?? calendar.primary)} disabled={busyEmail !== null || isHolidayCalendar(calendar.id)} onChange={(event) => {
                          const ids = accountCalendars.filter((candidate) => candidate.id !== calendar.id && (candidate.availabilitySelected ?? candidate.primary)).map((candidate) => candidate.id);
                          if (event.target.checked) ids.push(calendar.id);
                          runFor(account.email, () => onSetAvailabilitySelection(account.email, ids));
                        }} />
                        <span>{calendar.name}{calendar.primary ? " (Primary)" : isHolidayCalendar(calendar.id) ? " (Included when available)" : ""}</span>
                      </label>)}
                    </fieldset>
                  </div>
                </div>
              ) : null}
              {accounts.length > 1 ? (
                <div className="account-card-footer">
                  <span className="account-reorder" role="group" aria-label={`Reorder accounts for ${account.email}`}>
                    <span className="account-reorder-label">Reorder accounts</span>
                    <button
                      className="btn-icon btn-icon-sm"
                      type="button"
                      title="Move up"
                      aria-label={`Move ${account.email} up`}
                      disabled={index === 0 || busyEmail !== null}
                      onClick={() => move(index, -1)}
                    >
                      <ChevronUp size={ICON_SIZE.sm} />
                    </button>
                    <button
                      className="btn-icon btn-icon-sm"
                      type="button"
                      title="Move down"
                      aria-label={`Move ${account.email} down`}
                      disabled={index === accounts.length - 1 || busyEmail !== null}
                      onClick={() => move(index, 1)}
                    >
                      <ChevronDown size={ICON_SIZE.sm} />
                    </button>
                  </span>
                </div>
              ) : null}
            </li>
            );
          })}
        </ul>
      )}
    </section>
  );
}
