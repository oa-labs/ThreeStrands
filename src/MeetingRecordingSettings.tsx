import { useCallback, useEffect, useId, useState } from "react";
import { mailClient } from "./data/client";
import type { AudioInputDevice, KeepAudio, RecordingCapabilities, RecordingsUsage, TrayNextMeetingTitle } from "./domain";
import { errorMessage } from "./errors";
import { InlineConfirm } from "./InlineConfirm";
import { formatAttachmentSize } from "./threadPresentation";
import { useRecordingSettingsState } from "./useRecordingSettingsState";

export { MeetingSummarySettings } from "./MeetingSummarySettings";
export { MeetingTranscriptionSettings } from "./MeetingTranscriptionSettings";

const KEEP_AUDIO: { value: KeepAudio; label: string }[] = [
  { value: "days7", label: "7 Days" },
  { value: "days30", label: "30 Days" },
  { value: "untilDeleted", label: "Until Deleted" },
  { value: "untilTranscribed", label: "Until Transcribed" },
];

const TRAY_COUNTDOWN_OPTIONS: { value: TrayNextMeetingTitle; label: string }[] = [
  { value: "titleAndTime", label: "Title & time" },
  { value: "timeOnly", label: "Time only" },
  { value: "off", label: "Icon only" },
];

const MICROPHONE_DENIED = "Microphone access is off for ThreeStrands. Turn it on in System Settings → Privacy & Security → Microphone, then try again.";
const MICROPHONE_RESTRICTED = "Microphone access is restricted on this Mac, so ThreeStrands can't record. Ask whoever manages this Mac to allow it in System Settings → Privacy & Security → Microphone.";

type Confirming = "audio" | "recordings" | null;

/** Settings → Meeting Recording → Recording & Menu Bar. Everything saves as it changes. */
export function MeetingRecordingSettings({ capabilities }: { capabilities: RecordingCapabilities }) {
  const { settings, error, setError, save, change } = useRecordingSettingsState();
  const [usage, setUsage] = useState<RecordingsUsage | null>(null);
  const [devices, setDevices] = useState<AudioInputDevice[]>([]);
  const [busy, setBusy] = useState(false);
  const [permissionNote, setPermissionNote] = useState<string | null>(null);
  const [confirming, setConfirming] = useState<Confirming>(null);
  const [message, setMessage] = useState<string | null>(null);
  const ids = {
    record: useId(), microphone: useId(), keep: useId(), offer: useId(),
    upcomingTray: useId(), trayTitle: useId(), remind: useId(), usage: useId(),
  };

  const loadUsage = useCallback(async () => setUsage(await mailClient.recordingsUsage()), []);
  useEffect(() => {
    let active = true;
    void Promise.all([mailClient.recordingsUsage(), mailClient.recordingInputDevices()]).then(
      ([used, inputs]) => {
        if (!active) return;
        setUsage(used);
        setDevices(inputs);
      },
      (reason: unknown) => { if (active) setError(errorMessage(reason)); },
    );
    return () => { active = false; };
  }, [setError]);

  const toggleRecording = async (on: boolean) => {
    if (!settings) return;
    setError(null);
    setPermissionNote(null);
    if (!on) { await change({ recordMeetings: false }); return; }
    setBusy(true);
    try {
      const { microphone } = await mailClient.requestRecordingPermissions();
      if (microphone === "granted") await save({ ...settings, recordMeetings: true });
      else setPermissionNote(microphone === "restricted" ? MICROPHONE_RESTRICTED : MICROPHONE_DENIED);
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setBusy(false);
    }
  };

  const deleteAll = async (kind: Exclude<Confirming, null>) => {
    setBusy(true);
    setError(null);
    try {
      if (kind === "audio") await mailClient.deleteAllRecordingAudio();
      else await mailClient.deleteAllRecordings();
      await loadUsage();
      setMessage(kind === "audio" ? "Deleted all recording audio from this Mac." : "Deleted all recordings from this Mac.");
    } catch (reason) {
      setError(errorMessage(reason));
    } finally {
      setBusy(false);
      setConfirming(null);
    }
  };

  const confirm = (kind: Confirming) => { setMessage(null); setConfirming(kind); };
  const system = capabilities.systemAudio;
  const activeDevice = settings?.microphoneDeviceUid
    ? devices.find((device) => device.uid === settings.microphoneDeviceUid)
    : devices.find((device) => device.isDefault);

  return (
    <section className="settings-section wide-label-settings" aria-label="Recording & Menu Bar">
      <h3>Capture & Audio</h3>
      {system.kind === "needsMacos" ? (
        <p className="settings-hint" role="note">
          System audio needs macOS 14.4 or later; this Mac has macOS {system.major}.{system.minor}. Recordings will have the microphone only.
        </p>
      ) : null}
      <label className="settings-switch">
        <span>Record Meetings</span>
        <input type="checkbox" checked={settings?.recordMeetings ?? false} disabled={!settings || busy} aria-describedby={ids.record}
          onChange={(event) => void toggleRecording(event.target.checked)} />
      </label>
      <p className="settings-hint" id={ids.record}>
        Records your microphone and your Mac's audio from the menu bar, a meeting's details, or Today. Turning this on asks for microphone access. Audio stays on this Mac.
      </p>
      {permissionNote ? <p className="form-error" role="alert">{permissionNote}</p> : null}

      <label className="settings-field settings-field-row">
        <span>Microphone</span>
        <select value={settings?.microphoneDeviceUid ?? ""} disabled={!settings} aria-describedby={ids.microphone}
          onChange={(event) => void change({ microphoneDeviceUid: event.target.value || null })}>
          <option value="">System Default</option>
          {devices.map((device) => (
            <option key={device.uid} value={device.uid}>
              {device.isDefault ? `${device.name} (Default)` : device.name}
            </option>
          ))}
          {settings?.microphoneDeviceUid && !devices.some((device) => device.uid === settings.microphoneDeviceUid) ? (
            <option value={settings.microphoneDeviceUid}>{settings.microphoneDeviceUid} (Unavailable)</option>
          ) : null}
        </select>
      </label>
      <p className="settings-hint settings-field-detail" id={ids.microphone}>
        Choose a specific microphone to avoid switching audio devices mid-call, or follow your Mac's default input.
      </p>
      {activeDevice?.isBluetooth ? (
        <p className="settings-hint settings-field-detail" role="note">
          Bluetooth headsets can drop audio quality into headset mode when recorded as a microphone; using your Mac's built-in mic keeps speaker audio crisp.
        </p>
      ) : null}

      <label className="settings-field settings-field-row">
        <span>Keep Audio</span>
        <select value={settings?.keepAudio ?? "days7"} disabled={!settings} aria-describedby={ids.keep}
          onChange={(event) => void change({ keepAudio: event.target.value as KeepAudio })}>
          {KEEP_AUDIO.map((option) => <option key={option.value} value={option.value}>{option.label}</option>)}
        </select>
      </label>
      <p className="settings-hint settings-field-detail" id={ids.keep}>
        How long a recording's audio stays on this Mac before ThreeStrands deletes it. Until Transcribed deletes it once its transcript exists.
      </p>

      <h3>Menu Bar & Reminders</h3>
      <label className="settings-switch">
        <span>Show Upcoming Meetings in Menu Bar</span>
        <input type="checkbox" checked={settings?.showUpcomingMeetingsInTray ?? true} disabled={!settings} aria-describedby={ids.upcomingTray}
          onChange={(event) => void change({ showUpcomingMeetingsInTray: event.target.checked })} />
      </label>
      <p className="settings-hint" id={ids.upcomingTray}>
        Lists today&apos;s remaining meetings (or tomorrow&apos;s first when today is free) in the menu bar so you can click to join in one click, and keeps the menu bar icon visible while meetings remain.
      </p>

      <label className="settings-field settings-field-row">
        <span>Menu Bar Countdown</span>
        <select value={settings?.trayNextMeetingTitle ?? "titleAndTime"} disabled={!settings || !(settings.showUpcomingMeetingsInTray)} aria-describedby={ids.trayTitle}
          onChange={(event) => void change({ trayNextMeetingTitle: event.target.value as TrayNextMeetingTitle })}>
          {TRAY_COUNTDOWN_OPTIONS.map((option) => <option key={option.value} value={option.value}>{option.label}</option>)}
        </select>
      </label>
      <p className="settings-hint settings-field-detail" id={ids.trayTitle}>
        Shows the next meeting beside the menu bar icon while it is live or starting within two hours. While recording, the next meeting appears once it starts within 15 minutes.
      </p>

      <label className="settings-switch">
        <span>Offer to Record Meetings</span>
        <input type="checkbox" checked={settings?.offerToRecord ?? true} disabled={!settings} aria-describedby={ids.offer}
          onChange={(event) => void change({ offerToRecord: event.target.checked })} />
      </label>
      <p className="settings-hint" id={ids.offer}>
        Offers to start recording in the menu bar and via macOS notifications when a scheduled meeting begins or a conferencing app uses your microphone, and prompts you to stop when a call ends or goes silent past its scheduled end. Never starts or stops a recording on its own.
      </p>

      <label className="settings-switch">
        <span>Remind Me to Tell Participants</span>
        <input type="checkbox" checked={settings?.remindToTell ?? true} disabled={!settings} aria-describedby={ids.remind}
          onChange={(event) => void change({ remindToTell: event.target.checked })} />
      </label>
      <p className="settings-hint" id={ids.remind}>
        Shows a notice each time a recording starts. ThreeStrands never posts to a meeting's chat or invitation for you.
      </p>

      <h3>Recordings on This Mac</h3>
      <p className="settings-hint" id={ids.usage} role="status">
        {usage === null ? "Checking…"
          : usage.recordings === 0 ? "No recordings."
            : `${usage.recordings} ${usage.recordings === 1 ? "recording" : "recordings"}, ${formatAttachmentSize(usage.audioBytes)} of audio.`}
      </p>
      <div className="settings-section-heading-actions">
        <button type="button" className="btn" disabled={busy || !usage?.audioBytes} aria-describedby={ids.usage} onClick={() => confirm("audio")}>Delete All Audio</button>
        <button type="button" className="btn" disabled={busy || !usage?.recordings} aria-describedby={ids.usage} onClick={() => confirm("recordings")}>Delete All Recordings</button>
      </div>
      {confirming ? (
        <InlineConfirm
          ariaLabel={confirming === "audio" ? "Confirm Delete All Audio" : "Confirm Delete All Recordings"}
          title={confirming === "audio" ? "Delete all recording audio?" : "Delete all recordings?"}
          cancelLabel="Cancel"
          onCancel={() => setConfirming(null)}
          disabled={busy}
          focusCancel
          actions={[{ label: confirming === "audio" ? "Delete All Audio" : "Delete All Recordings", className: "btn-danger", onClick: () => void deleteAll(confirming) }]}
        >
          {confirming === "audio"
            ? "The audio files are removed from this Mac. The recordings stay listed, and this can't be undone."
            : "Every recording and its audio is removed from this Mac. This can't be undone."}
        </InlineConfirm>
      ) : null}
      {message ? <p role="status" className="settings-hint">{message}</p> : null}
      {error ? <p className="form-error" role="alert">{error}</p> : null}
    </section>
  );
}
