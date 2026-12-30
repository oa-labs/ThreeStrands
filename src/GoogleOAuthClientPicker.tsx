import { useEffect, useId, useRef, useState } from "react";
import type { AuthStatus, GoogleOAuthClientSummary, ParsedGoogleOAuthFile } from "./domain";
import { errorMessage, logBackgroundFailure } from "./errors";
import { GoogleSetupFileStatus } from "./GoogleSetupImport";
import { openDocs } from "./helpDocs";
import { useEscapeDismiss } from "./useEscapeDismiss";

export const DEFAULT_OAUTH_CHOICE = "__default__";

export function GoogleOAuthClientPicker({
  clients,
  authStatus,
  mode,
  heading,
  allowDefaultOption = false,
  defaultOptionLabel = "Built-in Google sign-in",
  defaultConnectLabel = "Connect Calendar",
  initialClientId,
  submitLabel,
  busy = false,
  onPickFile,
  onStageOrgCode,
  onSaveStaged,
  onCancelStaged,
  onChoosePersonalGmail,
  onSubmit,
  onCancel,
}: {
  clients: GoogleOAuthClientSummary[];
  authStatus: AuthStatus | null;
  mode: "mail" | "calendar";
  heading?: string;
  allowDefaultOption?: boolean;
  defaultOptionLabel?: string;
  defaultConnectLabel?: string;
  initialClientId?: string | null;
  submitLabel: string;
  busy?: boolean;
  onPickFile(): Promise<ParsedGoogleOAuthFile | null>;
  onStageOrgCode?(code: string): Promise<ParsedGoogleOAuthFile>;
  onSaveStaged(displayName: string): Promise<GoogleOAuthClientSummary | null>;
  onCancelStaged(): Promise<void>;
  onChoosePersonalGmail?(): void;
  onSubmit(choice: { oauthClientId?: string; useDefaultClient?: boolean }): Promise<void>;
  onCancel(): void;
}) {
  const usableClients = clients.filter((client) => client.secretAvailable);
  const computeInitialSelection = () => {
    if (initialClientId && usableClients.some((client) => client.clientId === initialClientId)) {
      return initialClientId;
    }
    if (allowDefaultOption && (mode === "calendar" || initialClientId == null)) {
      return DEFAULT_OAUTH_CHOICE;
    }
    return usableClients[0]?.clientId ?? (allowDefaultOption ? DEFAULT_OAUTH_CHOICE : "");
  };

  const [selected, setSelected] = useState<string>(computeInitialSelection);
  const [statusMessage, setStatusMessage] = useState<string | null>(null);
  const [staged, setStaged] = useState<ParsedGoogleOAuthFile | null>(null);
  const [displayName, setDisplayName] = useState("");
  const [pastingOrgCode, setPastingOrgCode] = useState(false);
  const [orgCodeInput, setOrgCodeInput] = useState("");
  const [orgCodeRevealed, setOrgCodeRevealed] = useState(false);
  const [pending, setPending] = useState<"file" | "code" | "save" | "connect" | null>(null);
  const [error, setError] = useState<string | null>(null);
  const nameInputRef = useRef<HTMLInputElement>(null);
  const orgCodeInputRef = useRef<HTMLInputElement>(null);
  const joinCodeTriggerRef = useRef<HTMLButtonElement>(null);
  const pendingRestoreJoinCodeFocus = useRef(false);
  const submitRef = useRef<HTMLButtonElement>(null);
  const nameId = useId();
  const orgCodeFieldId = useId();
  const orgCodeHintId = useId();

  useEffect(() => {
    setSelected((current) => {
      if (current === DEFAULT_OAUTH_CHOICE && allowDefaultOption) return current;
      if (current && usableClients.some((client) => client.clientId === current)) return current;
      return computeInitialSelection();
    });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [clients.length, allowDefaultOption, initialClientId]);

  useEffect(() => {
    if (staged) {
      nameInputRef.current?.focus();
    }
  }, [staged]);

  useEffect(() => {
    if (pastingOrgCode) {
      orgCodeInputRef.current?.focus();
    } else if (!staged && pendingRestoreJoinCodeFocus.current) {
      pendingRestoreJoinCodeFocus.current = false;
      joinCodeTriggerRef.current?.focus();
    }
  }, [pastingOrgCode, staged]);

  const handlePickFile = async () => {
    setError(null);
    setPending("file");
    try {
      const picked = await onPickFile();
      if (picked) {
        setPastingOrgCode(false);
        setStaged(picked);
        setDisplayName(picked.suggestedName);
      }
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setPending(null);
    }
  };

  const handleStageOrgCode = async (event: React.FormEvent) => {
    event.preventDefault();
    if (!onStageOrgCode || !orgCodeInput.trim()) return;
    setError(null);
    setPending("code");
    try {
      const parsed = await onStageOrgCode(orgCodeInput);
      setPastingOrgCode(false);
      setOrgCodeInput("");
      setOrgCodeRevealed(false);
      setStaged(parsed);
      setDisplayName(parsed.suggestedName);
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setPending(null);
    }
  };

  const handleSaveStaged = async (event: React.FormEvent) => {
    event.preventDefault();
    setError(null);
    setPending("save");
    try {
      const saved = await onSaveStaged(displayName);
      setStaged(null);
      setDisplayName("");
      if (saved) {
        setSelected(saved.clientId);
        setTimeout(() => submitRef.current?.focus(), 0);
      } else {
        setStatusMessage("Team updates are on. Ask your administrator for a Google setup file to connect this account.");
      }
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setPending(null);
    }
  };

  const handleCancelStaged = async () => {
    setError(null);
    setStaged(null);
    setDisplayName("");
    try {
      await onCancelStaged();
    } catch {
      // Best-effort clear of staged native state.
    }
  };

  const handleSubmit = async () => {
    if (!selected) return;
    setError(null);
    setPending("connect");
    try {
      if (selected === DEFAULT_OAUTH_CHOICE) {
        await onSubmit({ useDefaultClient: true });
      } else {
        await onSubmit({ oauthClientId: selected });
      }
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setPending(null);
    }
  };

  const cancelOrgCodeEntry = () => {
    setError(null);
    pendingRestoreJoinCodeFocus.current = true;
    setPastingOrgCode(false);
    setOrgCodeInput("");
    setOrgCodeRevealed(false);
  };

  const isDisabled = busy || pending !== null;
  useEscapeDismiss(() => { void handleCancelStaged(); }, Boolean(staged) && !isDisabled);
  useEscapeDismiss(cancelOrgCodeEntry, Boolean(pastingOrgCode && onStageOrgCode) && !isDisabled);
  const needsSetup = clients.length === 0 && !allowDefaultOption;
  const hasSelection =
    (selected === DEFAULT_OAUTH_CHOICE && allowDefaultOption) ||
    usableClients.some((client) => client.clientId === selected);

  if (staged) {
    return (
      <form className="oauth-client-picker oauth-client-stage" data-shortcut-scope="modal" onSubmit={(event) => { void handleSaveStaged(event); }}>
        {heading ? <h4 className="oauth-client-picker-heading">{heading}</h4> : null}
        <p className="settings-hint">
          {staged.isLiveChannel
            ? "ThreeStrands will stay up to date with your organization’s Google sign-in settings."
            : staged.alreadyExists
              ? "This setup is already saved. Saving again updates the Google sign-in setup."
              : "Give this Google sign-in setup a name."}
        </p>
        {staged.sourceSummary ? (
          <p className="settings-hint" role="status">
            Update location <code>{staged.sourceSummary}</code>
          </p>
        ) : null}
        {staged.channelNotice ? (
          <p className="settings-hint" role="status">{staged.channelNotice}</p>
        ) : null}
        {staged.hasInlineOAuth !== false && staged.clientId ? (
          <details className="oauth-client-row-meta">
            <summary>Client ID</summary>
            <code>{staged.clientId}</code>
          </details>
        ) : null}
        <div className="oauth-client-name-field">
          <label htmlFor={nameId}>
            {staged.isLiveChannel ? "Organization Name" : "Setup Name"}
          </label>
          <input
            ref={nameInputRef}
            id={nameId}
            type="text"
            value={displayName}
            maxLength={staged.isLiveChannel ? 80 : 200}
            disabled={isDisabled}
            placeholder="Acme Workspace"
            onChange={(event) => setDisplayName(event.target.value)}
          />
        </div>
        {error ? <p className="form-error" role="alert">{error}</p> : null}
        <div className="oauth-client-picker-actions">
          <button type="submit" className="btn btn-primary" disabled={isDisabled || !displayName.trim()}>
            {staged.isLiveChannel ? "Enable Team Updates" : "Save Setup"}
          </button>
          <button type="button" className="btn" disabled={isDisabled} onClick={() => { void handleCancelStaged(); }}>
            Cancel
          </button>
        </div>
      </form>
    );
  }

  if (pastingOrgCode && onStageOrgCode) {
    return (
      <form className="oauth-client-picker oauth-client-stage" data-shortcut-scope="modal" onSubmit={(event) => { void handleStageOrgCode(event); }}>
        {heading ? <h4 className="oauth-client-picker-heading">{heading}</h4> : null}
        <div className="settings-field">
          <label htmlFor={orgCodeFieldId}>Organization Join Code</label>
          <div className="sync-join-code-row">
            <input
              ref={orgCodeInputRef}
              id={orgCodeFieldId}
              type={orgCodeRevealed ? "text" : "password"}
              className="sync-join-code"
              placeholder="TSORG1-…"
              autoComplete="off"
              autoCapitalize="none"
              spellCheck={false}
              value={orgCodeInput}
              disabled={isDisabled}
              aria-describedby={orgCodeHintId}
              aria-invalid={error ? true : undefined}
              onChange={(event) => setOrgCodeInput(event.target.value)}
            />
            <button
              type="button"
              className="btn"
              disabled={isDisabled}
              onClick={() => setOrgCodeRevealed((current) => !current)}
            >
              {orgCodeRevealed ? "Hide" : "Show"}
            </button>
          </div>
          <span id={orgCodeHintId} className="settings-hint">
            Paste the join code your administrator shared for Google Workspace setup.
          </span>
        </div>
        {error ? <p className="form-error" role="alert">{error}</p> : null}
        <div className="oauth-client-picker-actions">
          <button type="submit" className="btn btn-primary" disabled={isDisabled || !orgCodeInput.trim()}>
            Continue
          </button>
          <button
            type="button"
            className="btn"
            disabled={isDisabled}
            onClick={cancelOrgCodeEntry}
          >
            Cancel
          </button>
        </div>
      </form>
    );
  }

  return (
    <div className="oauth-client-picker" data-shortcut-scope="modal">
      {heading ? <h4 className="oauth-client-picker-heading">{heading}</h4> : null}
      {pending === "file" ? <GoogleSetupFileStatus /> : null}
      {statusMessage ? <p className="settings-hint" role="status">{statusMessage}</p> : null}
      {needsSetup ? (
        <>
          <p className="settings-hint">
            {mode === "mail" ? (
              <>
                Work Gmail uses a join code or setup file from your organization’s administrator to connect directly to Gmail.
                {onChoosePersonalGmail ? (
                  <>
                    {" "}Using a personal @gmail.com address?{" "}
                    <button type="button" className="btn-link" onClick={onChoosePersonalGmail}>
                      Use Personal Gmail
                    </button>
                  </>
                ) : null}
              </>
            ) : authStatus?.bundledCalendar
              ? "Only needed if your organization requires its own Google Calendar setup. Use a join code or setup file from your administrator for a Google Workspace account."
              : authStatus !== null && !authStatus.bundledCalendar && !authStatus.envOverride
                ? "Use a join code or Google setup file from your administrator to connect a Google Workspace calendar. Personal @gmail.com calendars require ThreeStrands’ default Google Calendar sign-in."
                : "Use a join code or Google setup file from your administrator to connect Google Calendar."}
          </p>
          <button
            type="button"
            className="btn-link oauth-client-help-link"
            onClick={() => void openDocs("getting-started", "google-workspace-gmail").catch(logBackgroundFailure("Opening help"))}
          >
            Learn How Google Setup Works
          </button>
        </>
      ) : (
        <>
          {mode === "calendar" && !allowDefaultOption && authStatus?.bundledCalendar ? (
            <p className="settings-hint">
              Optional for Google Workspace accounts. Personal @gmail.com calendars use ThreeStrands’ default sign-in via {defaultConnectLabel}.
            </p>
          ) : mode === "calendar" && !allowDefaultOption && authStatus !== null && !authStatus.bundledCalendar && !authStatus.envOverride ? (
            <p className="settings-hint">
              Organization setups are for Google Workspace accounts. Personal @gmail.com calendars require ThreeStrands’ default sign-in, which isn’t configured in this build.
            </p>
          ) : null}
          <fieldset className="oauth-client-choices">
            <legend>Choose a Google Sign-In Setup</legend>
            {allowDefaultOption ? (
              <label className="oauth-client-choice">
                <input
                  type="radio"
                  name={`oauth-client-${mode}`}
                  value={DEFAULT_OAUTH_CHOICE}
                  checked={selected === DEFAULT_OAUTH_CHOICE}
                  disabled={isDisabled}
                  onChange={() => setSelected(DEFAULT_OAUTH_CHOICE)}
                />
                <span>
                  <strong>{defaultOptionLabel}</strong>
                  {authStatus?.envOverride && !authStatus?.bundledCalendar ? (
                    <small>Configured from runtime environment</small>
                  ) : (
                    <small>Works for personal and work Google accounts</small>
                  )}
                </span>
              </label>
            ) : null}
            {clients.map((client) => (
              <label className="oauth-client-choice" key={client.clientId}>
                <input
                  type="radio"
                  name={`oauth-client-${mode}`}
                  value={client.clientId}
                  checked={selected === client.clientId}
                  disabled={isDisabled || !client.secretAvailable}
                  onChange={() => setSelected(client.clientId)}
                />
                <span>
                  <strong>{client.displayName}</strong>
                  <small title={client.clientId}>
                    {client.secretAvailable
                      ? client.projectId ?? client.clientId
                      : "Re-import the setup file to use this sign-in setup"}
                  </small>
                </span>
              </label>
            ))}
          </fieldset>
        </>
      )}
      {error ? <p className="form-error" role="alert">{error}</p> : null}
      <div className="oauth-client-picker-actions">
        {!needsSetup ? (
          <button
            ref={submitRef}
            type="button"
            className="btn btn-primary"
            disabled={isDisabled || !hasSelection}
            onClick={() => { void handleSubmit(); }}
          >
            {submitLabel}
          </button>
        ) : null}
        {onStageOrgCode ? (
          <button
            ref={joinCodeTriggerRef}
            type="button"
            className={needsSetup ? "btn btn-primary" : "btn"}
            disabled={isDisabled}
            onClick={() => {
              setError(null);
              setPastingOrgCode(true);
            }}
          >
            Use a Join Code…
          </button>
        ) : null}
        <button
          type="button"
          className={needsSetup && !onStageOrgCode ? "btn btn-primary" : "btn"}
          disabled={isDisabled}
          onClick={() => { void handlePickFile(); }}
        >
          Import Setup File…
        </button>
        <button type="button" className="btn" disabled={isDisabled} onClick={onCancel}>
          Cancel
        </button>
      </div>
    </div>
  );
}
