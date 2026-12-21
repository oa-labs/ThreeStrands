import { ArrowLeft, ChevronRight, Mail, Moon, Settings, Sun } from "lucide-react";
import { useState } from "react";
import type { AuthStatus } from "./domain";
import { errorMessage } from "./errors";
import { GoogleOAuthClientPicker } from "./GoogleOAuthClientPicker";
import { ICON_SIZE } from "./iconSizes";
import { ImapAccountSetup } from "./ImapAccountSetup";
import type { GoogleOAuthClientsState } from "./settingsPanelTypes";

type ProviderChoice = "gmail-oauth" | "gmail-app-password" | "imap" | "google-calendar";

export function FirstRunWelcome({
  authStatus,
  oauthClients,
  theme,
  onToggleTheme,
  onOpenSettings,
  onAddAccount,
  onAddCalendarAccount,
  onImapConnected,
  onImportSettings,
  onJoinSync,
  onExploreSample,
}: {
  authStatus: AuthStatus | null;
  oauthClients?: GoogleOAuthClientsState;
  theme: "light" | "dark";
  onToggleTheme(): void;
  onOpenSettings(): void;
  onAddAccount(oauthClientId?: string): Promise<void>;
  onAddCalendarAccount(oauthClientId?: string): Promise<void>;
  onImapConnected(): Promise<void>;
  onImportSettings(): void;
  onJoinSync(): void;
  onExploreSample(): void;
}) {
  const [provider, setProvider] = useState<ProviderChoice | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [addingCalendarWithPicker, setAddingCalendarWithPicker] = useState(false);

  // The built-in calendar client is offered when authStatus says calendar is
  // configured, as in Settings → Calendar Accounts. Without imported-client
  // state the direct button stays as the fallback, like the mail path.
  const hasImportedClients = (oauthClients?.clients.length ?? 0) > 0;
  const hasDefaultClient = Boolean(authStatus?.bundledCalendar || authStatus?.envOverride);
  const connectCalendarWithDefault = Boolean(authStatus?.bundledCalendar)
    || (hasDefaultClient && !hasImportedClients);
  const defaultCalendarClientLabel = authStatus?.bundledCalendar
    ? "ThreeStrands (default)"
    : "Custom Google sign-in";
  const showBuiltInCalendarConnect = hasDefaultClient || !oauthClients;

  const connectGoogle = async (oauthClientId?: string) => {
    setError(null);
    setBusy(true);
    try {
      await onAddAccount(oauthClientId);
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setBusy(false);
    }
  };

  const connectCalendar = async (oauthClientId?: string): Promise<boolean> => {
    setError(null);
    setBusy(true);
    try {
      await onAddCalendarAccount(oauthClientId);
      return true;
    } catch (reason) {
      setError(errorMessage(reason));
      return false;
    } finally {
      setBusy(false);
    }
  };

  const clearSetup = () => {
    setProvider(null);
    setError(null);
    setAddingCalendarWithPicker(false);
  };

  return (
    <main className="first-run-welcome" data-shortcut-scope="modal">
      <div className="welcome-utilities">
        <button
          type="button"
          className="btn-icon"
          aria-label={`Switch to ${theme === "dark" ? "Light" : "Dark"} Mode`}
          title={`Switch to ${theme === "dark" ? "light" : "dark"} mode`}
          onClick={onToggleTheme}
        >
          {theme === "dark" ? <Sun size={ICON_SIZE.lg} /> : <Moon size={ICON_SIZE.lg} />}
        </button>
        <button type="button" className="btn-icon" aria-label="Settings" title="Settings" onClick={onOpenSettings}>
          <Settings size={ICON_SIZE.lg} />
        </button>
      </div>
      <div className="welcome-container">
        <header className="welcome-hero">
          <div className="welcome-mark" aria-hidden="true">
            <Mail size={ICON_SIZE.display} />
          </div>
          <h1>Welcome to ThreeStrands</h1>
          <p className="welcome-subtitle">Fast, private mail, notes, and calendar stored on this device — built for the keyboard.</p>
        </header>

        <section className="welcome-card" aria-label="Connect Your First Account">
          <h2>Connect Your First Account</h2>
          {provider === null ? (
            <div className="welcome-provider-list" role="group" aria-label="Account Providers">
              <button type="button" className="welcome-provider-button" onClick={() => setProvider("gmail-oauth")}>
                <div>
                  <strong>Work Gmail</strong>
                  <span>Google Workspace via your team’s setup</span>
                </div>
                <ChevronRight size={ICON_SIZE.md} aria-hidden="true" />
              </button>
              <button type="button" className="welcome-provider-button" onClick={() => setProvider("gmail-app-password")}>
                <div>
                  <strong>Personal Gmail</strong>
                  <span>@gmail.com using a Google App Password</span>
                </div>
                <ChevronRight size={ICON_SIZE.md} aria-hidden="true" />
              </button>
              <button type="button" className="welcome-provider-button" onClick={() => setProvider("imap")}>
                <div>
                  <strong>IMAP Account</strong>
                  <span>Fastmail, iCloud, Proton Mail Bridge, or custom server</span>
                </div>
                <ChevronRight size={ICON_SIZE.md} aria-hidden="true" />
              </button>
              <button type="button" className="welcome-provider-button" onClick={() => setProvider("google-calendar")}>
                <div>
                  <strong>Google Calendar</strong>
                  <span>Personal or work Google account · add mail later</span>
                </div>
                <ChevronRight size={ICON_SIZE.md} aria-hidden="true" />
              </button>
            </div>
          ) : (
            <div className="welcome-provider-setup">
              <button
                type="button"
                className="btn-link welcome-back"
                disabled={busy}
                onClick={clearSetup}
              >
                <ArrowLeft size={ICON_SIZE.sm} aria-hidden="true" />
                Choose Another Provider
              </button>
              {error ? <p className="welcome-error" role="alert">{error}</p> : null}
              {provider === "gmail-oauth" && oauthClients ? (
                <GoogleOAuthClientPicker
                  clients={oauthClients.clients}
                  authStatus={authStatus}
                  mode="mail"
                  allowDefaultOption={Boolean(authStatus?.envOverride)}
                  defaultOptionLabel="Custom Google Sign-In"
                  submitLabel={busy ? "Waiting for Google…" : "Sign In with Google"}
                  busy={busy}
                  onPickFile={oauthClients.pickFile}
                  onStageOrgCode={oauthClients.stageOrgCode}
                  onSaveStaged={oauthClients.saveStaged}
                  onCancelStaged={oauthClients.cancelStaged}
                  onCancel={() => {
                    setProvider(null);
                    setError(null);
                  }}
                  onSubmit={({ oauthClientId }) => connectGoogle(oauthClientId)}
                />
              ) : null}
              {provider === "gmail-oauth" && !oauthClients ? (
                <div className="oauth-client-picker">
                  <div className="oauth-client-picker-actions">
                    <button
                      type="button"
                      className="btn btn-primary"
                      disabled={busy}
                      onClick={() => void connectGoogle()}
                    >
                      {busy ? "Waiting for Google…" : "Sign In with Google"}
                    </button>
                    <button
                      type="button"
                      className="btn"
                      disabled={busy}
                      onClick={() => {
                        setProvider(null);
                        setError(null);
                      }}
                    >
                      Cancel
                    </button>
                  </div>
                </div>
              ) : null}
              {provider === "gmail-app-password" || provider === "imap" ? (
                <ImapAccountSetup
                  gmailAppPassword={provider === "gmail-app-password"}
                  onCancel={() => {
                    setProvider(null);
                    setError(null);
                  }}
                  onConnected={async () => {
                    await onImapConnected();
                  }}
                />
              ) : null}
              {provider === "google-calendar" ? (
                <div className="welcome-calendar-setup">
                  <div className="oauth-client-picker-actions">
                    {showBuiltInCalendarConnect ? (
                      <button
                        type="button"
                        className="btn btn-primary"
                        disabled={busy}
                        onClick={() => void connectCalendar()}
                      >
                        {busy ? "Waiting for Google…" : "Connect Google Calendar"}
                      </button>
                    ) : null}
                    {oauthClients ? (
                      <button
                        type="button"
                        className={showBuiltInCalendarConnect ? "btn" : "btn btn-primary"}
                        disabled={busy}
                        aria-expanded={addingCalendarWithPicker}
                        onClick={() => setAddingCalendarWithPicker((current) => !current)}
                      >
                        Use Workspace Setup…
                      </button>
                    ) : null}
                  </div>
                  {addingCalendarWithPicker && oauthClients ? (
                    <GoogleOAuthClientPicker
                      clients={oauthClients.clients}
                      authStatus={authStatus}
                      mode="calendar"
                      allowDefaultOption={hasDefaultClient && !connectCalendarWithDefault}
                      defaultOptionLabel={defaultCalendarClientLabel}
                      submitLabel={busy ? "Waiting for Google…" : "Connect Google Calendar"}
                      busy={busy}
                      onPickFile={oauthClients.pickFile}
                      onStageOrgCode={oauthClients.stageOrgCode}
                      onSaveStaged={oauthClients.saveStaged}
                      onCancelStaged={oauthClients.cancelStaged}
                      onCancel={() => setAddingCalendarWithPicker(false)}
                      onSubmit={async ({ oauthClientId }) => {
                        if (await connectCalendar(oauthClientId)) setAddingCalendarWithPicker(false);
                      }}
                    />
                  ) : null}
                </div>
              ) : null}
            </div>
          )}
        </section>

        <footer className="welcome-secondary">
          <p>
            <span>Already use ThreeStrands?</span>{" "}
            <button type="button" className="btn-link" onClick={onImportSettings}>Import Settings</button>
            {" · "}
            <button type="button" className="btn-link" onClick={onJoinSync}>Sync from Another Device</button>
          </p>
          <p>
            <span>Want to look around first?</span>{" "}
            <button type="button" className="btn-link" onClick={onExploreSample}>Try Sample Inbox</button>
          </p>
        </footer>
      </div>
    </main>
  );
}
