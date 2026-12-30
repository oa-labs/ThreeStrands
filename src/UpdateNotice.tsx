import { useCallback, useEffect, useRef, useState } from "react";
import { Download, RefreshCw, X } from "lucide-react";
import { openUrl } from "./openExternal";
import { checkForAppUpdate, installAppUpdate, type AvailableUpdate } from "./appUpdate";
import { logBackgroundFailure } from "./errors";
import { ICON_SIZE } from "./iconSizes";

/** How often a running app looks for a newer release after the launch check. */
export const UPDATE_CHECK_INTERVAL_MS = 6 * 60 * 60 * 1000;

const reportCheckFailure = logBackgroundFailure("Checking for app updates");
const reportOpenFailure = logBackgroundFailure("Opening the release page");

const APP_UPDATE_FOUND_EVENT = "threestrands:app-update-found";

/** Shows the update prompt for a release found by a manual check, even one dismissed earlier. */
export function announceAppUpdate(update: AvailableUpdate) {
  window.dispatchEvent(new CustomEvent<AvailableUpdate>(APP_UPDATE_FOUND_EVENT, { detail: update }));
}

type InstallState = "idle" | "installing" | "failed";

/**
 * An app-wide prompt when a newer ThreeStrands is published. Nothing installs
 * until the user chooses to; installs that cannot replace themselves (deb and
 * rpm packages, or a Mac app still on its disk image) get a download link
 * instead. Dismissing hides that version until the app next launches.
 */
export function UpdateNotice() {
  const [update, setUpdate] = useState<AvailableUpdate | null>(null);
  const [dismissedVersion, setDismissedVersion] = useState<string | null>(null);
  const [installState, setInstallState] = useState<InstallState>("idle");
  const installing = useRef(false);

  const check = useCallback(async () => {
    // A check finding nothing must not clear a prompt mid-install.
    if (installing.current) return;
    const found = await checkForAppUpdate();
    if (found && typeof found.version === "string") setUpdate(found);
  }, []);

  useEffect(() => {
    check().catch(reportCheckFailure);
    const interval = window.setInterval(() => { void check().catch(reportCheckFailure); }, UPDATE_CHECK_INTERVAL_MS);
    return () => window.clearInterval(interval);
  }, [check]);

  useEffect(() => {
    const onFound = (event: Event) => {
      setUpdate((event as CustomEvent<AvailableUpdate>).detail);
      setDismissedVersion(null);
    };
    window.addEventListener(APP_UPDATE_FOUND_EVENT, onFound);
    return () => window.removeEventListener(APP_UPDATE_FOUND_EVENT, onFound);
  }, []);

  if (!update || update.version === dismissedVersion) return null;

  const openRelease = () => { void openUrl(update.releaseUrl).catch(reportOpenFailure); };
  const install = async () => {
    installing.current = true;
    setInstallState("installing");
    try {
      // Resolves only on failure; success relaunches the app.
      await installAppUpdate();
    } catch (error) {
      console.warn("Installing the app update failed:", error);
      setInstallState("failed");
    } finally {
      installing.current = false;
    }
  };

  if (installState === "installing") {
    return (
      <div className="toast update-toast" role="status" aria-live="polite">
        <RefreshCw className="spin update-toast-icon" size={ICON_SIZE.md} aria-hidden="true" />
        <span className="update-toast-message">Installing ThreeStrands {update.version}. The app will restart when it's done.</span>
      </div>
    );
  }

  const dismiss = (
    <button className="btn-icon btn-icon-sm" aria-label="Dismiss Update" onClick={() => { setDismissedVersion(update.version); setInstallState("idle"); }}>
      <X size={ICON_SIZE.sm} />
    </button>
  );

  if (installState === "failed") {
    return (
      <div className="toast update-toast" role="alert">
        <Download className="update-toast-icon" size={ICON_SIZE.lg} aria-hidden="true" />
        <span className="update-toast-message">ThreeStrands {update.version} couldn't be installed.</span>
        <button className="btn-link" onClick={() => { void install(); }}>Try again</button>
        <button className="btn-link" onClick={openRelease}>Download</button>
        {dismiss}
      </div>
    );
  }

  return (
    <div className="toast update-toast" role="status" aria-live="polite">
      <Download className="update-toast-icon" size={ICON_SIZE.lg} aria-hidden="true" />
      <span className="update-toast-message">
        ThreeStrands {update.version} is available.
        {update.installMode === "moveToApplications"
          ? " Move ThreeStrands to your Applications folder to install updates automatically."
          : null}
      </span>
      {update.installMode === "inPlace" ? (
        <>
          <button className="btn-link" onClick={openRelease}>What's new</button>
          <button className="btn-link" onClick={() => { void install(); }}>Install and restart</button>
        </>
      ) : (
        <button className="btn-link" onClick={openRelease}>Download</button>
      )}
      {dismiss}
    </div>
  );
}
