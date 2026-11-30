import { useEffect, useId, useRef, useState } from "react";
import type { AuthStatus, GoogleOAuthClientSummary, ParsedGoogleOAuthFile } from "./domain";
import { errorMessage } from "./errors";

export const DEFAULT_OAUTH_CHOICE = "__default__";

export function GoogleOAuthClientPicker({
  clients,
  authStatus,
  mode,
  allowDefaultOption = false,
  defaultOptionLabel = "Built-in Google OAuth client",
  initialClientId,
  submitLabel,
  busy = false,
  onPickFile,
  onStageOrgCode,
  onSaveStaged,
  onCancelStaged,
  onSubmit,
  onCancel,
}: {
  clients: GoogleOAuthClientSummary[];
  authStatus: AuthStatus | null;
  mode: "mail" | "calendar";
  allowDefaultOption?: boolean;
  defaultOptionLabel?: string;
  initialClientId?: string | null;
  submitLabel: string;
  busy?: boolean;
  onPickFile(): Promise<ParsedGoogleOAuthFile | null>;
  onStageOrgCode?(code: string): Promise<ParsedGoogleOAuthFile>;
  onSaveStaged(displayName: string): Promise<GoogleOAuthClientSummary>;
  onCancelStaged(): Promise<void>;
  onSubmit(choice: { oauthClientId?: string; useDefaultClient?: boolean }): Promise<void>;
  onCancel(): void;
}) {
  const usableClients = clients.filter((client) => client.secretAvailable);
  const computeInitialSelection = () => {
    if (initialClientId && usableClients.some((client) => client.clientId === initialClientId)) {
      return initialClientId;
    }
    if (allowDefaultOption && initialClientId == null) {
      return DEFAULT_OAUTH_CHOICE;
    }
    return usableClients[0]?.clientId ?? (allowDefaultOption ? DEFAULT_OAUTH_CHOICE : "");
  };

  const [selected, setSelected] = useState<string>(computeInitialSelection);
  const [staged, setStaged] = useState<ParsedGoogleOAuthFile | null>(null);
  const [displayName, setDisplayName] = useState("");
  const [pastingOrgCode, setPastingOrgCode] = useState(false);
  const [orgCodeInput, setOrgCodeInput] = useState("");
  const [orgCodeRevealed, setOrgCodeRevealed] = useState(false);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const nameInputRef = useRef<HTMLInputElement>(null);
  const orgCodeInputRef = useRef<HTMLInputElement>(null);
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
    }
  }, [pastingOrgCode]);

  const handlePickFile = async () => {
    setError(null);
    setPending(true);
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
      setPending(false);
    }
  };

  const handleStageOrgCode = async (event: React.FormEvent) => {
    event.preventDefault();
    if (!onStageOrgCode || !orgCodeInput.trim()) return;
    setError(null);
    setPending(true);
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
      setPending(false);
    }
  };

  const handleSaveStaged = async (event: React.FormEvent) => {
    event.preventDefault();
    setError(null);
    setPending(true);
    try {
      const saved = await onSaveStaged(displayName);
      setStaged(null);
      setDisplayName("");
      setSelected(saved.clientId);
      setTimeout(() => submitRef.current?.focus(), 0);
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setPending(false);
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
    setPending(true);
    try {
      if (selected === DEFAULT_OAUTH_CHOICE) {
        await onSubmit({ useDefaultClient: true });
      } else {
        await onSubmit({ oauthClientId: selected });
      }
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setPending(false);
    }
  };

  const isDisabled = busy || pending;
  const hasSelection =
    (selected === DEFAULT_OAUTH_CHOICE && allowDefaultOption) ||
    usableClients.some((client) => client.clientId === selected);

  if (staged) {
    return (
      <form className="oauth-client-picker oauth-client-stage" onSubmit={handleSaveStaged}>
        <p className="settings-hint">
          {staged.isLiveChannel
            ? "Subscribe to this live organization channel to automatically receive Google OAuth updates."
            : staged.alreadyExists
              ? "This OAuth client ID is already saved. Saving updates its secret on this device."
              : "Name this Google Cloud Desktop OAuth client for this device."}
        </p>
        {staged.sourceSummary ? (
          <p className="settings-hint" role="status">
            Source: <code>{staged.sourceSummary}</code>
          </p>
        ) : null}
        {staged.channelNotice ? (
          <p className="settings-hint" role="status">{staged.channelNotice}</p>
        ) : null}
        {staged.hasInlineOAuth !== false && staged.clientId ? (
          <p className="oauth-client-id-preview" title={staged.clientId}>
            Client ID: <code>{staged.clientId}</code>
          </p>
        ) : null}
        <div className="oauth-client-name-field">
          <label htmlFor={nameId}>
            {staged.isLiveChannel ? "Organization Name" : "OAuth Client Name"}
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
            {staged.isLiveChannel ? "Subscribe & Save" : "Save OAuth Client"}
          </button>
          <button type="button" className="btn" disabled={isDisabled} onClick={handleCancelStaged}>
            Cancel
          </button>
        </div>
      </form>
    );
  }

  if (pastingOrgCode && onStageOrgCode) {
    return (
      <form className="oauth-client-picker oauth-client-stage" onSubmit={handleStageOrgCode}>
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
            Paste the TSORG1- code from your administrator to import their Google Workspace OAuth client.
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
            onClick={() => {
              setError(null);
              setPastingOrgCode(false);
              setOrgCodeInput("");
              setOrgCodeRevealed(false);
            }}
          >
            Cancel
          </button>
        </div>
      </form>
    );
  }

  return (
    <div className="oauth-client-picker">
      {clients.length === 0 && !allowDefaultOption ? (
        <p className="settings-hint">
          {mode === "mail"
            ? "Google Workspace accounts require your organization’s Internal Desktop OAuth JSON file or organization join code. For a personal @gmail.com mailbox, choose Gmail with an app password instead."
            : "Import a Google Cloud Desktop OAuth JSON file or organization join code to connect Google Calendar."}
        </p>
      ) : (
        <fieldset className="oauth-client-choices">
          <legend>Choose a Google OAuth client</legend>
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
                  <small>Personal @gmail.com Calendar access</small>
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
                    : "Secret missing on this device — re-import its JSON to use"}
                </small>
              </span>
            </label>
          ))}
        </fieldset>
      )}
      {error ? <p className="form-error" role="alert">{error}</p> : null}
      <div className="oauth-client-picker-actions">
        <button
          ref={submitRef}
          type="button"
          className="btn btn-primary"
          disabled={isDisabled || !hasSelection}
          onClick={handleSubmit}
        >
          {submitLabel}
        </button>
        {onStageOrgCode ? (
          <button
            type="button"
            className="btn"
            disabled={isDisabled}
            onClick={() => {
              setError(null);
              setPastingOrgCode(true);
            }}
          >
            Import Org Join Code…
          </button>
        ) : null}
        <button type="button" className="btn" disabled={isDisabled} onClick={handlePickFile}>
          Import OAuth JSON…
        </button>
        <button type="button" className="btn" disabled={isDisabled} onClick={onCancel}>
          Cancel
        </button>
      </div>
    </div>
  );
}
