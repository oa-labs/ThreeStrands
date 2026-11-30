import { useEffect, useState } from "react";
import { Modal } from "./AppChrome";
import { errorMessage } from "./errors";
import {
  handoffImapLabelEditor,
  imapLabelEditor,
  replicatedSyncDeviceRoster,
  type DeviceRosterEntry,
  type ImapLabelEditorStatus,
} from "./replicatedSync";

function deviceName(device: DeviceRosterEntry): string {
  return device.label || (device.isSelf ? "This device" : `Device ${device.deviceId.slice(0, 8)}`);
}

export function ImapLabelEditorSettings({ accountId, onClose }: {
  accountId: string;
  onClose(): void;
}) {
  const [status, setStatus] = useState<ImapLabelEditorStatus | null>(null);
  const [roster, setRoster] = useState<DeviceRosterEntry[]>([]);
  const [recipient, setRecipient] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let current = true;
    void Promise.all([imapLabelEditor(accountId), replicatedSyncDeviceRoster()]).then(
      ([nextStatus, nextRoster]) => {
        if (current) {
          setStatus(nextStatus);
          setRoster(nextRoster);
        }
      },
      (reason: unknown) => { if (current) setError(errorMessage(reason)); },
    );
    return () => { current = false; };
  }, [accountId]);

  const editor = roster.find((device) => device.deviceId === status?.designated);
  const peers = roster.filter((device) =>
    !device.isSelf && device.status === "active" && status?.eligibleDevices.includes(device.deviceId),
  );
  const canHandoff = status?.isEditor && status.ready && peers.length > 0;

  const changeDevice = async () => {
    if (!canHandoff || !recipient || busy) return;
    setBusy(true);
    setError(null);
    try {
      await handoffImapLabelEditor(accountId, recipient);
      onClose();
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Modal title="IMAP Editing Device" className="imap-editing-device-modal" onClose={onClose}>
      <form className="modal-form" onSubmit={(event) => { event.preventDefault(); void changeDevice(); }}>
        {status ? (
          <p className="modal-form-hint">
            {editor
              ? `${deviceName(editor)} is designated to rename and delete IMAP labels and folders for ${accountId}.`
              : "The editing device is unavailable. Sync your enrolled devices to check the assignment."}
          </p>
        ) : error === null ? <p className="modal-form-hint" role="status">Loading…</p> : null}
        {status?.hasPeers && !status.ready ? (
          <p className="modal-form-hint">Update and sync every enrolled device before editing.</p>
        ) : null}
        {canHandoff ? (
          <label>
            New editing device
            <select required value={recipient} disabled={busy} onChange={(event) => setRecipient(event.target.value)}>
              <option value="">Choose a device</option>
              {peers.map((device) => <option key={device.deviceId} value={device.deviceId}>{deviceName(device)}</option>)}
            </select>
          </label>
        ) : null}
        {error ? <p className="form-error" role="alert">{error}</p> : null}
        {canHandoff ? (
          <div className="modal-form-actions">
            <button type="submit" className="btn btn-primary" disabled={!recipient || busy}>Change Editing Device</button>
          </div>
        ) : null}
      </form>
    </Modal>
  );
}
