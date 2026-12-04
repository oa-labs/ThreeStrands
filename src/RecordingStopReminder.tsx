import { useLayoutEffect, useRef } from "react";
import { useRecording } from "./recordingContext";

export function RecordingStopReminder() {
  const { status, stop, stopError, stopping } = useRecording();
  if (status.state !== "recording" || !(status.stillRecordingNudge || stopping || stopError)) return null;
  return <StopReminderAction stop={() => void stop({ inlineError: true })} error={stopError} stopping={stopping} />;
}

function StopReminderAction({ stop, error, stopping }: { stop(): void; error: string | null; stopping: boolean }) {
  const buttonRef = useRef<HTMLButtonElement>(null);
  useLayoutEffect(() => {
    const button = buttonRef.current;
    const dialog = button?.closest<HTMLElement>('[role="dialog"]');
    return () => {
      // A keyboard user can still be on Stop when the recorder reaches idle.
      if (document.activeElement === button) dialog?.focus({ preventScroll: true });
    };
  }, []);

  return (
    <div className="modal-recording-reminder">
      <span role="status">Still recording?</span>
      <button
        ref={buttonRef}
        type="button"
        className="btn btn-sm btn-danger"
        aria-disabled={stopping}
        data-recording-reminder-action
        onMouseDown={(event) => event.preventDefault()}
        onClick={() => { if (!stopping) stop(); }}
      >{stopping ? "Stopping Recording…" : "Stop Recording"}</button>
      {error ? <p className="form-error" role="alert">{error}</p> : null}
    </div>
  );
}
