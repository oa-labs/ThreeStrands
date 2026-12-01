import { useCallback, useEffect, useState } from "react";
import { mailClient } from "./data/client";
import type { DownloadSettings } from "./domain";
import { errorMessage } from "./errors";
import { useSettingsOperation } from "./settingsOperations";

/**
 * Configures where attachments are saved on this device and whether saving
 * prompts for a destination each time or writes directly to the folder.
 */
export function DownloadsSettings() {
  const [settings, setSettings] = useState<DownloadSettings | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const { pending, error, errorKey, runFor } = useSettingsOperation();

  const refresh = useCallback(() => mailClient.getDownloadSettings()
    .then((next) => { setSettings(next); setLoadError(null); })
    .catch((reason: unknown) => setLoadError(errorMessage(reason))), []);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  const folderLabel = settings?.effectiveDirectory ?? "System Downloads folder";
  const promptHint = settings?.promptEachTime ?? true
    ? "Opens the Save dialog starting in your downloads folder."
    : "Saves attachments directly to your downloads folder without asking.";

  return (
    <section className="settings-section" aria-label="Downloads">
      <h3>Attachment Downloads</h3>
      {loadError ? <p className="form-error" role="alert">{loadError}</p> : null}
      {settings ? (
        <>
          <div className="settings-item">
            <div className="settings-field settings-field-inline">
              <span>Downloads Folder</span>
              <div className="settings-row">
                <button
                  type="button"
                  className="btn"
                  disabled={pending !== null}
                  onClick={() => runFor("folder", async () => setSettings(await mailClient.chooseDownloadDirectory()))}
                >
                  {pending === "folder" ? "Choosing…" : "Choose Folder…"}
                </button>
                {settings.customDirectory !== null ? (
                  <button
                    type="button"
                    className="btn"
                    disabled={pending !== null}
                    onClick={() => runFor("reset", async () => setSettings(await mailClient.resetDownloadDirectory()))}
                  >
                    Use Default
                  </button>
                ) : null}
              </div>
            </div>
            <p className="settings-hint">
              {settings.customDirectory !== null ? folderLabel : `Default: ${folderLabel}`}
            </p>
            {error && (errorKey === "folder" || errorKey === "reset") ? (
              <p className="form-error" role="alert">{error}</p>
            ) : null}
          </div>

          <div className="settings-item">
            <label className="settings-switch">
              <span>Ask where to save each file</span>
              <input
                type="checkbox"
                checked={settings.promptEachTime}
                disabled={pending !== null}
                onChange={(event) => {
                  const next = event.target.checked;
                  void runFor("prompt", async () => setSettings(await mailClient.setDownloadPromptEachTime(next)));
                }}
                aria-describedby="download-prompt-hint"
              />
            </label>
            <p id="download-prompt-hint" className="settings-hint">{promptHint}</p>
            {error && errorKey === "prompt" ? (
              <p className="form-error" role="alert">{error}</p>
            ) : null}
          </div>
        </>
      ) : null}
    </section>
  );
}
