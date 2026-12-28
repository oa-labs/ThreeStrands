import { formatDiagnosticDateTime } from "./dateFormatting";
import { AiDiagnosticsSettings } from "./AiDiagnosticsSettings";
import { CircleAlert, CircleCheck } from "lucide-react";
import { useState, type ReactNode } from "react";
import {
  appVersionString,
  clearLocalCrashReports,
  crashReportingEnabled,
  formatLocalCrashReports,
  localCrashReports,
  setCrashReportingEnabled,
} from "./crashReporting";
import { openDocs } from "./helpDocs";
import type { RecoveryStatus, SyncStatus } from "./domain";
import { useSettingsOperation } from "./settingsOperations";
import { plural } from "./plural";
import { ICON_SIZE } from "./iconSizes";
import type { SyncDiagnosticsActions } from "./settingsPanelTypes";

function recoveryStatusMessage(recovery: RecoveryStatus): string {
  switch (recovery.kind) {
    case "restoredFromBackup":
      return "Your mail cache was damaged and has been restored from its most recent local backup. " +
        "A few of the most recent changes may be missing until the next sync.";
    case "freshDatabase":
      return "Your mail cache was damaged and could not be restored from a backup, so it was rebuilt " +
        "from scratch. Your mail is safe on the server; ThreeStrands is resyncing it now.";
  }
}

/** Lines of the merged sync error that are not just a failed mutation's
 * error repeated: the native status falls back to the newest failed
 * mutation's error, and the merged status prefixes each line with its
 * account, so both shapes are recognised. */
function independentSyncErrors(status: SyncStatus | null): string[] {
  if (!status?.error) return [];
  const failedErrors = status.failedMutations.map((mutation) => mutation.error);
  return status.error
    .split("\n")
    .map((line) => line.trim())
    .filter((line) => line && !failedErrors.some((error) => line === error || line.endsWith(`: ${error}`)));
}

function DiagnosticsIssue({
  title,
  description,
  children,
  actions,
}: {
  title: string;
  description: string;
  children?: ReactNode;
  actions?: ReactNode;
}) {
  return (
    <div className="diagnostics-issue" role="group" aria-label={title}>
      <div className="diagnostics-issue-header">
        <CircleAlert size={ICON_SIZE.sm} aria-hidden="true" />
        <strong>{title}</strong>
        {actions ? <span className="diagnostics-issue-actions">{actions}</span> : null}
      </div>
      <p>{description}</p>
      {children ? <ul className="failed-mutations">{children}</ul> : null}
    </div>
  );
}

function SyncDiagnosticsDetails({
  status,
  accountCount,
}: {
  status: SyncStatus | null;
  /** Connected mail accounts. The merged status only carries a cursor when
   * there is exactly one, so the row is meaningless beyond that. */
  accountCount: number;
}) {
  return (
    <dl className="diagnostics">
      <dt>State</dt><dd>{status?.state ?? "unknown"}</dd>
      <dt>Last successful sync</dt>
      <dd>{status?.lastSuccessfulSync ? formatDiagnosticDateTime(new Date(status.lastSuccessfulSync)) : "Never"}</dd>
      {accountCount <= 1 ? (
        <>
          <dt>History cursor</dt>
          <dd>{status?.cursor ?? "Not initialized"}</dd>
        </>
      ) : null}
      <dt>Pending mutations</dt><dd>{status?.pendingMutations ?? 0}</dd>
      <dt>Last error</dt><dd>{status?.error ?? "None"}</dd>
    </dl>
  );
}

export function DiagnosticsSettings({
  status,
  recovery,
  accountCount,
  actions,
  onCheckForUpdates,
}: {
  status: SyncStatus | null;
  recovery?: RecoveryStatus | null;
  accountCount: number;
  actions?: SyncDiagnosticsActions;
  onCheckForUpdates?(): void;
}) {
  const [reporting, setReporting] = useState(crashReportingEnabled);
  const [reportCount, setReportCount] = useState(() => localCrashReports().length);
  const [copyStatus, setCopyStatus] = useState<string | null>(null);
  const { pending, error, runFor } = useSettingsOperation();
  const failed = status?.failedMutations ?? [];
  const quarantined = status?.quarantinedMessages ?? [];
  const quarantinedCount = quarantined.reduce((total, entry) => total + entry.messageCount, 0);
  const syncErrors = independentSyncErrors(status);
  // Only what the user can act on counts as an item to review; a failed
  // sync attempt clears by itself when the next one succeeds.
  const reviewCount = (recovery ? 1 : 0) + (failed.length ? 1 : 0) + (quarantined.length ? 1 : 0);
  const attention = reviewCount > 0 || syncErrors.length > 0;
  const summary = reviewCount
    ? `${plural(reviewCount, "item")} to review`
    : syncErrors.length ? "Sync will retry automatically" : "Sync is healthy";
  const pendingCount = status?.pendingMutations ?? 0;

  return (
    <section className="settings-section" aria-label="Diagnostics">
      <h3>Sync Health</h3>
      <div className={`diagnostics-summary${attention ? " attention" : ""}`} role="status">
        {attention ? <CircleAlert size={ICON_SIZE.lg} aria-hidden="true" /> : <CircleCheck size={ICON_SIZE.lg} aria-hidden="true" />}
        <div>
          <strong>{summary}</strong>
          <span>
            {status?.lastSuccessfulSync
              ? `Last synced ${formatDiagnosticDateTime(new Date(status.lastSuccessfulSync))}`
              : "Not synced yet"}
            {pendingCount ? ` · ${plural(pendingCount, "change")} waiting to sync` : ""}
          </span>
        </div>
      </div>

      {recovery ? (
        <DiagnosticsIssue
          title="Mail cache was recovered"
          description={recoveryStatusMessage(recovery)}
          actions={actions ? <button className="btn btn-sm" type="button" onClick={actions.dismissRecovery}>Dismiss</button> : null}
        />
      ) : null}

      {syncErrors.length ? (
        <DiagnosticsIssue
          title="Last sync attempt failed"
          description="This clears automatically after the next successful sync."
        >
          {syncErrors.map((line) => <li key={line}>{line}</li>)}
        </DiagnosticsIssue>
      ) : null}

      {failed.length ? (
        <DiagnosticsIssue
          title={`${plural(failed.length, "change")} couldn’t be applied on the server`}
          description="The mail server rejected these, so they only took effect in ThreeStrands. Each change shows why below. Try again once the cause is fixed, such as after reconnecting an account, or dismiss them."
          actions={actions ? (
            <>
              <button className="btn btn-sm" type="button" disabled={pending !== null} onClick={() => runFor("retry", actions.retryFailed)}>
                {pending === "retry" ? "Trying Again…" : "Try Again"}
              </button>
              <button className="btn btn-sm" type="button" disabled={pending !== null} onClick={() => runFor("dismiss-failed", actions.dismissProblems)}>
                Dismiss
              </button>
            </>
          ) : null}
        >
          {failed.map((mutation) => (
            <li key={mutation.id}>
              <strong>{mutation.kind}</strong>
              {" · "}
              {mutation.error}
              <small>
                {plural(mutation.attempts, "attempt")}
                {" · "}
                {formatDiagnosticDateTime(new Date(mutation.createdAt))}
              </small>
            </li>
          ))}
        </DiagnosticsIssue>
      ) : null}

      {quarantined.length ? (
        <DiagnosticsIssue
          title={`${plural(quarantinedCount, "message")} couldn’t be read`}
          description="These messages were skipped so the rest of their conversations could sync. They are retried whenever their conversation changes."
          actions={actions ? (
            <button className="btn btn-sm" type="button" disabled={pending !== null} onClick={() => runFor("dismiss-quarantine", actions.dismissProblems)}>
              Dismiss
            </button>
          ) : null}
        >
          {quarantined.map((entry) => (
            <li key={`${entry.threadId}:${entry.error}`}>
              <strong>{entry.messageCount === 1 ? `Message ${entry.messageId}` : plural(entry.messageCount, "message")}</strong>
              {" · "}
              {entry.error}
              <small>
                Thread {entry.threadId}
                {" · "}
                {formatDiagnosticDateTime(new Date(entry.createdAt))}
              </small>
            </li>
          ))}
        </DiagnosticsIssue>
      ) : null}
      {error ? <p className="form-error" role="alert">{error}</p> : null}

      <details className="settings-disclosure diagnostics-details">
        <summary>Technical details</summary>
        <SyncDiagnosticsDetails status={status} accountCount={accountCount} />
      </details>

      <AiDiagnosticsSettings />

      <h3>Crash Reports</h3>
      <label className="settings-switch">
        <span>Save Local Crash Reports</span>
        <input
          type="checkbox"
          checked={reporting}
          onChange={(event) => {
            setReporting(event.target.checked);
            setCrashReportingEnabled(event.target.checked);
          }}
        />
      </label>
      <span className="settings-hint">
        Disabled by default. Reports stay saved on this computer so you can
        review or copy them when reporting an issue — nothing is sent
        automatically. A report holds the error message, stack trace, app
        version, and browser engine. Email addresses, URLs, quoted text, and
        message headers are redacted, and nothing from your mail is included.
      </span>
      <div className="settings-section-heading-actions">
        <button
          type="button"
          className="btn"
          disabled={reportCount === 0}
          onClick={() => {
            void navigator.clipboard.writeText(formatLocalCrashReports()).then(
              () => setCopyStatus("Copied"),
              () => setCopyStatus("Could not copy reports."),
            );
          }}
        >
          Copy Reports
        </button>
        <button
          type="button"
          className="btn"
          disabled={reportCount === 0}
          onClick={() => {
            clearLocalCrashReports();
            setReportCount(0);
            setCopyStatus(null);
          }}
        >
          Clear {plural(reportCount, "local report")}
        </button>
        {copyStatus ? <span className="settings-hint" role="status">{copyStatus}</span> : null}
      </div>

      <h3>About &amp; Support</h3>
      <p className="settings-hint">ThreeStrands {appVersionString()}</p>
      <div className="settings-section-heading-actions">
        {onCheckForUpdates ? (
          <button type="button" className="btn" onClick={onCheckForUpdates}>
            Check for Updates…
          </button>
        ) : null}
        <button
          type="button"
          className="btn"
          onClick={() => { void openDocs("get-help"); }}
        >
          Get Help or Report a Problem
        </button>
      </div>
    </section>
  );
}
