import { useId, useState, type FormEvent } from "react";
import { Modal } from "./AppChrome";
import { formatMovedWhen } from "./calendarEventMove";
import { formatEventDate, formatEventTime } from "./calendarTime";
import type { EventChangeScope, ScheduleEvent } from "./domain";
import { errorMessage } from "./errors";
import { submitOnModEnter } from "./submitOnModEnter";

/**
 * Confirmation dialog shown before a drag-and-drop move notifies guests or
 * changes a recurring meeting. No write happens until the user confirms.
 */
export function ConfirmMoveEventDialog({
  event,
  start,
  end,
  onClose,
  onConfirm,
}: {
  event: ScheduleEvent;
  start: Date;
  end: Date;
  onClose(): void;
  onConfirm(scope: EventChangeScope): Promise<void>;
}) {
  const scopeLabelId = useId();
  const scopeHintId = useId();
  const [scope, setScope] = useState<EventChangeScope>("instance");
  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const currentWhen = `${formatEventDate(event)} ${formatEventTime(event)}`;
  const nextWhen = formatMovedWhen(event, start, end);
  const hasAttendees = Boolean(event.attendees?.length);

  async function submit(formEvent: FormEvent<HTMLFormElement>) {
    formEvent.preventDefault();
    setSaving(true);
    setError(null);
    try {
      await onConfirm(scope);
    } catch (reason) {
      setError(errorMessage(reason));
      setSaving(false);
    }
  }

  return (
    <Modal title="Move Event" className="calendar-move-confirm-modal" onClose={onClose} dismissible={!saving}>
      <form className="modal-form" onSubmit={(formEvent) => { void submit(formEvent); }} onKeyDown={submitOnModEnter}>
        <p className="calendar-move-confirm-title"><strong>{event.title}</strong></p>
        <p className="calendar-move-confirm-time">From {currentWhen} to {nextWhen}</p>
        {event.seriesId ? (
          <>
            <div className="calendar-event-scope-row">
              <span id={scopeLabelId}>Apply To</span>
              <div className="segmented" role="group" aria-labelledby={scopeLabelId} aria-describedby={scope === "series" ? scopeHintId : undefined}>
                <button type="button" className="segment" aria-pressed={scope === "instance"} disabled={saving} onClick={() => setScope("instance")}>This Event</button>
                <button type="button" className="segment" aria-pressed={scope === "series"} disabled={saving} onClick={() => setScope("series")}>All Events</button>
              </div>
            </div>
            {scope === "series" ? <p id={scopeHintId} className="calendar-event-scope">Changes apply to every event in the series. Events you changed one at a time keep those changes.</p> : null}
          </>
        ) : null}
        {hasAttendees ? <p className="modal-form-hint">Guests will be notified of the new time.</p> : null}
        {error ? <p className="form-error" role="alert">{error}</p> : null}
        <div className="modal-form-actions">
          <button type="button" className="btn" onClick={onClose} disabled={saving}>Cancel</button>
          <button type="submit" className="btn btn-primary" disabled={saving}>{saving ? "Moving…" : "Move Event"}</button>
        </div>
      </form>
    </Modal>
  );
}
