import { isHolidayCalendar } from "./calendarAvailability";
import { CircleAlert, CalendarDays, ChevronDown, ChevronUp, Plus } from "lucide-react";
import { CalendarColorRow } from "./CalendarColorMenu";
import { useState } from "react";
import type { AuthStatus, CalendarAccount, CalendarOption } from "./domain";
import type { GoogleOAuthClientsState } from "./settingsPanelTypes";
import { GoogleOAuthClientPicker } from "./GoogleOAuthClientPicker";
import { moveItem, useSettingsOperation } from "./settingsOperations";
import { ICON_SIZE } from "./iconSizes";
import { AccountStatusBadge, AccountDisconnectConfirm } from "./accountSettingsParts";

export function CalendarAccountsSettings({
  authStatus,
  oauthClients,
  accounts,
  calendars,
  calendarsError,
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
  accounts: CalendarAccount[];
  calendars: CalendarOption[];
  calendarsError: string | null;
  calendarsLoaded: boolean;
  onAdd(oauthClientId?: string): Promise<void>;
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
  const { pending: busyEmail, error, runFor } = useSettingsOperation();
  const [confirmEmail, setConfirmEmail] = useState<string | null>(null);
  const [addingWithPicker, setAddingWithPicker] = useState(false);
  const [changingClientEmail, setChangingClientEmail] = useState<string | null>(null);

  const hasImportedClients = (oauthClients?.clients.length ?? 0) > 0;
  const hasDefaultClient = Boolean(authStatus?.bundledCalendar || authStatus?.envOverride);
  const connectWithDefault = Boolean(authStatus?.bundledCalendar) || (hasDefaultClient && !hasImportedClients);
  const defaultClientLabel = authStatus?.bundledCalendar
    ? "Google Calendar (built-in)"
    : "Custom Google sign-in";

  const move = (index: number, direction: -1 | 1) => {
    const account = accounts[index];
    const next = moveItem(accounts, index, direction);
    if (account && next) runFor(account.email, () => onReorder(next.map((item) => item.email)));
  };

  return (
    <section className="settings-section accounts-manager" aria-label="Calendar Accounts">
      <div className="accounts-manager-header">
        <div>
          <h3>Google Calendar</h3>
          <p className="settings-hint">
            Calendar access is connected separately from mail and can create events.
            Each account gets its own Calendar consent and keychain credential.
          </p>
        </div>
        <div className="calendar-connect-actions">
          <button
            type="button"
            className="btn btn-primary settings-add-account"
            disabled={busyEmail !== null}
            aria-expanded={oauthClients && !connectWithDefault ? addingWithPicker : undefined}
            onClick={() => {
              if (!oauthClients || connectWithDefault) {
                setAddingWithPicker(false);
                void runFor("__add__", () => onAdd());
              } else {
                setAddingWithPicker((current) => !current);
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
              aria-expanded={addingWithPicker}
              onClick={() => setAddingWithPicker((current) => !current)}
            >
              Use Workspace Setup…
            </button>
          ) : null}
        </div>
      </div>
      {addingWithPicker && oauthClients ? (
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
            onCancel={() => setAddingWithPicker(false)}
            onSubmit={async ({ oauthClientId }) => {
              await runFor("__add__", async () => {
                await onAdd(oauthClientId);
                setAddingWithPicker(false);
              });
            }}
          />
        </div>
      ) : null}
      {accounts.length === 0 && authStatus && !authStatus.calendarConfigured && !hasImportedClients ? (
        <div className="notice accounts-config-notice">
          <CircleAlert size={ICON_SIZE.md} />
          <div>
            <strong>Google Calendar setup is needed</strong>
            <p>Use the join code or Google setup file from your administrator to connect a work calendar.</p>
          </div>
        </div>
      ) : null}
      {accounts.length === 0 ? (
        <div className="accounts-empty">
          <span className="accounts-empty-icon"><CalendarDays size={ICON_SIZE.lg} /></span>
          <strong>No calendars connected</strong>
          <p>Connect Google Calendar to use the T shortcut and see your live schedule.</p>
        </div>
      ) : (
        <ul className="accounts-list">
          {accounts.map((account, index) => {
            const accountCalendars = calendars
              .filter((calendar) => calendar.accountId === account.email)
              .sort((a, b) =>
                Number(Boolean(b.primary)) - Number(Boolean(a.primary))
                || a.name.localeCompare(b.name, undefined, { sensitivity: "base", numeric: true }));
            return (
            <li className="account-card" key={account.email}>
              <div className="account-card-row">
                <span className="account-card-avatar calendar-account-avatar" aria-hidden="true">
                  <CalendarDays size={ICON_SIZE.lg} />
                </span>
                <div className="account-card-identity">
                  <div className="account-card-heading">
                    <strong title={account.email}>{account.email}</strong>
                    <AccountStatusBadge status={account.status} />
                  </div>
                  <span className="account-card-email">
                    {[
                      "Calendar events and availability",
                      account.oauthClientMissing
                        ? "Google setup missing"
                        : account.oauthClientName
                          ? `Uses ${account.oauthClientName}`
                          : null,
                    ].filter(Boolean).join(" · ")}
                  </span>
                </div>
                {account.status === "needs_reauth" ? (
                  <button
                    type="button"
                    className="btn btn-sm btn-primary account-reconnect"
                    disabled={busyEmail !== null}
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
              </div>
              <div className="account-card-controls">
                <span className="accounts-list-actions">
                  {oauthClients ? (
                    <button
                      type="button"
                      className="btn btn-sm"
                      disabled={busyEmail !== null}
                      onClick={() =>
                        setChangingClientEmail((current) => current === account.email ? null : account.email)
                      }
                    >
                      Change Google Sign-in Setup…
                    </button>
                  ) : null}
                  {accounts.length > 1 ? (
                    <span className="account-reorder" role="group" aria-label={`Order for ${account.email}`}>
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
                  <button
                    type="button"
                    className="btn btn-sm btn-danger"
                    disabled={busyEmail !== null}
                    aria-expanded={confirmEmail === account.email}
                    onClick={() => setConfirmEmail(account.email)}
                  >
                    Disconnect…
                  </button>
                </span>
              </div>
              {changingClientEmail === account.email && oauthClients ? (
                <GoogleOAuthClientPicker
                  clients={oauthClients.clients}
                  authStatus={authStatus}
                  mode="calendar"
                  allowDefaultOption={hasDefaultClient}
                  defaultOptionLabel={defaultClientLabel}
                  initialClientId={account.oauthClientId}
                  submitLabel={busyEmail === `reconnect:${account.email}` ? "Waiting for Google…" : "Connect Calendar"}
                  busy={busyEmail !== null}
                  onPickFile={oauthClients.pickFile}
                  onStageOrgCode={oauthClients.stageOrgCode}
                  onSaveStaged={oauthClients.saveStaged}
                  onCancelStaged={oauthClients.cancelStaged}
                  onCancel={() => setChangingClientEmail(null)}
                  onSubmit={async ({ oauthClientId, useDefaultClient }) => {
                    await runFor(`reconnect:${account.email}`, async () => {
                      await onReconnect(account.email, { oauthClientId, useDefaultClient });
                      setChangingClientEmail(null);
                    });
                  }}
                />
              ) : null}
              {confirmEmail === account.email ? (
                <AccountDisconnectConfirm
                  kind="calendar"
                  email={account.email}
                  disabled={busyEmail !== null}
                  onCancel={() => setConfirmEmail(null)}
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
              {account.status === "connected" ? (
                <fieldset className="calendar-picker">
                  <legend>Calendars shown in the sidebar</legend>
                  {accountCalendars.length === 0 ? (
                    <p>
                      {calendarsError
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
              {account.status === "connected" && accountCalendars.length > 0 ? <fieldset className="calendar-picker">
                <legend>Calendars used for availability</legend>
                <p>Primary calendars are used by default. Holiday calendars are always included when available. These choices do not change which calendars are shown. Coworkers are checked using their primary calendar only.</p>
                {accountCalendars.map((calendar) => <label key={calendar.id}>
                  <input type="checkbox" checked={isHolidayCalendar(calendar.id) || (calendar.availabilitySelected ?? calendar.primary)} disabled={busyEmail !== null || isHolidayCalendar(calendar.id)} onChange={(event) => {
                    const ids = accountCalendars.filter((candidate) => candidate.id !== calendar.id && (candidate.availabilitySelected ?? candidate.primary)).map((candidate) => candidate.id);
                    if (event.target.checked) ids.push(calendar.id);
                    runFor(account.email, () => onSetAvailabilitySelection(account.email, ids));
                  }} />
                  <span>{calendar.name}{calendar.primary ? " (Primary)" : isHolidayCalendar(calendar.id) ? " (Included when available)" : ""}</span>
                </label>)}
              </fieldset> : null}
            </li>
            );
          })}
        </ul>
      )}
      {calendarsError ? <p className="form-error" role="alert">{calendarsError}</p> : null}
      {error ? <p className="form-error" role="alert">{error}</p> : null}
    </section>
  );
}
