import { useId, useState } from "react";
import type { GoogleOAuthClientSummary, ParsedGoogleOAuthFile } from "./domain";
import type { GoogleOAuthClientsState } from "./settingsPanelTypes";
import { useSettingsOperation } from "./settingsOperations";

type SetupSource = "code" | "file";
type ImportStep =
  | { source: "code"; step: "enter" }
  | { source: SetupSource; step: "review"; setup: ParsedGoogleOAuthFile };

export function useGoogleSetupImport(settings?: GoogleOAuthClientsState) {
  const { busy, error, errorKey, pending, runFor, setError } = useSettingsOperation();
  const [flow, setFlow] = useState<ImportStep | null>(null);
  const [fileTarget, setFileTarget] = useState<string | null>(null);
  const [joined, setJoined] = useState(false);

  function review(source: SetupSource, setup: ParsedGoogleOAuthFile) {
    setFlow({ source, step: "review", setup });
  }

  return {
    busy,
    pickingFile: pending === "pick-file",
    fileTarget,
    fileImportActive(target: string) {
      return fileTarget === target && (pending === "pick-file" || flow?.source === "file");
    },
    flow,
    error,
    errorKey,
    joined,
    openCode() {
      setJoined(false);
      setError(null);
      setFlow((current) => current?.step === "enter" ? null : { source: "code", step: "enter" });
    },
    pickFile(target: string | null = null) {
      if (!settings || busy || flow?.step === "review") return;
      setJoined(false);
      setFileTarget(target);
      runFor("pick-file", async () => {
        const setup = await settings.pickFile();
        if (setup) review("file", setup);
      });
    },
    enterCode(code: string) {
      if (!settings) return;
      runFor("code", async () => review("code", await settings.stageOrgCode(code)));
    },
    save(name: string, setup: ParsedGoogleOAuthFile, source: SetupSource, onSaved?: (client: GoogleOAuthClientSummary) => void) {
      if (!settings) return;
      runFor(source, async () => {
        const saved = await settings.saveStaged(name);
        if (saved) onSaved?.(saved);
        setFlow(null);
        setJoined(Boolean(setup.isLiveChannel));
      });
    },
    cancel() {
      setError(null);
      if (flow?.step === "review" && settings) {
        runFor(flow.source, async () => {
          await settings.cancelStaged();
          setFlow(null);
        });
      } else {
        setFlow(null);
      }
    },
  };
}

export type GoogleSetupImport = ReturnType<typeof useGoogleSetupImport>;

export function GoogleSetupImportForm({ source, setupImport, target = null, onSaved }: {
  source: SetupSource;
  setupImport: GoogleSetupImport;
  target?: string | null;
  onSaved?: (client: GoogleOAuthClientSummary) => void;
}) {
  const { flow, busy, error, errorKey, enterCode, save, cancel } = setupImport;
  if (source === "file" && target !== setupImport.fileTarget) return null;
  const message = errorKey === source || (source === "file" && errorKey === "pick-file") ? error : null;
  return (
    <>
      {source === "file" && setupImport.pickingFile ? <GoogleSetupFileStatus /> : null}
      {flow?.source === source ? (
        flow.step === "enter" ? (
          <EnterCode busy={busy} error={message} onSubmit={enterCode} onCancel={cancel} />
        ) : (
          <ReviewSetup setup={flow.setup} busy={busy} forTeam={target !== null}
            onSubmit={(name) => save(name, flow.setup, source, onSaved)} onCancel={cancel} />
        )
      ) : null}
      {message ? <p className="form-error" role="alert">{message}</p> : null}
    </>
  );
}

export function GoogleSetupFileStatus() {
  return <p className="settings-hint" role="status">Waiting for the file chooser. Select a Google setup file or cancel in the chooser.</p>;
}

function EnterCode({ busy, error, onSubmit, onCancel }: {
  busy: boolean;
  error: string | null;
  onSubmit(code: string): void;
  onCancel(): void;
}) {
  const [code, setCode] = useState("");
  const [revealed, setRevealed] = useState(false);
  const fieldId = useId();
  const hintId = useId();
  return (
    <form className="oauth-client-picker oauth-client-stage" onSubmit={(event) => {
      event.preventDefault();
      if (code.trim()) onSubmit(code);
    }}>
      <div className="settings-field">
        <label htmlFor={fieldId}>Organization Join Code</label>
        <div className="sync-join-code-row">
          <input
            id={fieldId}
            type={revealed ? "text" : "password"}
            className="sync-join-code"
            placeholder="TSORG1-…"
            autoFocus
            autoComplete="off"
            autoCapitalize="none"
            spellCheck={false}
            value={code}
            disabled={busy}
            aria-describedby={hintId}
            aria-invalid={error ? true : undefined}
            onChange={(event) => setCode(event.target.value)}
          />
          <button type="button" className="btn btn-sm" disabled={busy} onClick={() => setRevealed(!revealed)}>
            {revealed ? "Hide" : "Show"}
          </button>
        </div>
        <span id={hintId} className="settings-hint">Paste the organization join code your administrator shared.</span>
      </div>
      <div className="oauth-client-picker-actions">
        <button type="submit" className="btn btn-primary btn-sm" disabled={busy || !code.trim()}>Continue</button>
        <button type="button" className="btn btn-sm" disabled={busy} onClick={onCancel}>Cancel</button>
      </div>
    </form>
  );
}

function ReviewSetup({ setup, busy, forTeam, onSubmit, onCancel }: {
  setup: ParsedGoogleOAuthFile;
  busy: boolean;
  forTeam: boolean;
  onSubmit(name: string): void;
  onCancel(): void;
}) {
  const [name, setName] = useState(setup.suggestedName);
  const fieldId = useId();
  return (
    <form className="oauth-client-picker oauth-client-stage" onSubmit={(event) => {
      event.preventDefault();
      if (name.trim()) onSubmit(name);
    }}>
      <p className="settings-hint">
        {setup.isLiveChannel
          ? setup.hasInlineOAuth
            ? "ThreeStrands will check for team updates and save the Google sign-in setup included in this code."
            : "ThreeStrands will check for team updates from this organization."
          : forTeam
            ? "Save this Google sign-in setup on this device and select it for the team. It will be shared when you publish a team update."
            : "Save this Google sign-in setup for Gmail or Google Calendar. Sign-in credentials are stored on this device."}
      </p>
      {setup.sourceSummary ? (
        <p className="settings-hint" role="status">Update location <code>{setup.sourceSummary}</code></p>
      ) : null}
      {setup.channelNotice ? <p className="settings-hint" role="status">{setup.channelNotice}</p> : null}
      {setup.hasInlineOAuth !== false && setup.clientId ? (
        <details className="oauth-client-row-meta"><summary>Client ID</summary><code>{setup.clientId}</code></details>
      ) : null}
      <div className="oauth-client-name-field">
        <label htmlFor={fieldId}>{setup.isLiveChannel ? "Organization Name" : "Setup Name"}</label>
        <input
          id={fieldId}
          value={name}
          autoFocus
          maxLength={setup.isLiveChannel ? 80 : 200}
          disabled={busy}
          onChange={(event) => setName(event.target.value)}
        />
      </div>
      <div className="oauth-client-picker-actions">
        <button type="submit" className="btn btn-primary btn-sm" disabled={busy || !name.trim()}>
          {setup.isLiveChannel ? "Enable Team Updates" : forTeam ? "Use This Google Setup" : "Save Google Setup"}
        </button>
        <button type="button" className="btn btn-sm" disabled={busy} onClick={onCancel}>Cancel</button>
      </div>
    </form>
  );
}
