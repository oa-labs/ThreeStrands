import { useId, useRef, useState, type FormEvent } from "react";
import { Modal } from "./AppChrome";
import { formatEventDate, formatEventTime } from "./calendarTime";
import type { EventDeleteScope, ScheduleEvent } from "./domain";
import { errorMessage } from "./errors";

const DELETE_SCOPE_OPTIONS: ReadonlyArray<{ value: EventDeleteScope; label: string; description: string }> = [
  {
    value: "instance",
    label: "This Event",
    description: "Only this occurrence will be removed from your calendar.",
  },
  {
    value: "following",
    label: "This and Following Events",
    description: "This and all later occurrences will be removed from your calendar. Earlier occurrences stay.",
  },
  {
    value: "series",
    label: "All Events",
    description: "Every occurrence in this series, including past ones, will be removed from your calendar.",
  },
];

const CONFIRM_LABELS: Record<EventDeleteScope, string> = {
  instance: "Delete Event",
  following: "Delete Following Events",
  series: "Delete All Events",
};

/**
 * Confirmation dialog for deleting a repeating calendar event. Lets the user
 * pick whether to delete one occurrence, this and following occurrences, or
 * the whole series before notifying guests and issuing the write.
 */
export function ConfirmDeleteEventDialog({
  event,
  onClose,
  onConfirm,
}: {
  event: ScheduleEvent;
  onClose(): void;
  onConfirm(scope: EventDeleteScope): Promise<void>;
}) {
  const radioGroupName = useId();
  const guestsHintId = useId();
  const cancelRef = useRef<HTMLButtonElement>(null);
  const [scope, setScope] = useState<EventDeleteScope>("instance");
  const [deleting, setDeleting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const hasAttendees = Boolean(event.attendees?.length);
  const eventWhen = `${formatEventDate(event)} · ${formatEventTime(event)}`;

  async function submit(formEvent: FormEvent<HTMLFormElement>) {
    formEvent.preventDefault();
    setDeleting(true);
    setError(null);
    try {
      await onConfirm(scope);
    } catch (reason) {
      setError(errorMessage(reason));
      setDeleting(false);
    }
  }

  return (
    <Modal
      title="Delete Repeating Event"
      className="calendar-delete-confirm-modal"
      onClose={onClose}
      dismissible={!deleting}
      initialFocusRef={cancelRef}
    >
      <form className="modal-form" onSubmit={(formEvent) => { void submit(formEvent); }}>
        <div className="calendar-delete-confirm-event">
          <p className="calendar-delete-confirm-title"><strong>{event.title}</strong></p>
          <p className="calendar-delete-confirm-time">{eventWhen}</p>
        </div>
        <div
          className="calendar-delete-scope"
          role="radiogroup"
          aria-label="Delete scope"
          aria-describedby={hasAttendees ? guestsHintId : undefined}
        >
          {DELETE_SCOPE_OPTIONS.map((option) => {
            const selected = scope === option.value;
            const labelId = `${radioGroupName}-${option.value}-label`;
            const descriptionId = `${radioGroupName}-${option.value}-description`;
            return (
              <label
                key={option.value}
                className={`calendar-delete-scope-option${selected ? " is-selected" : ""}`}
              >
                <input
                  type="radio"
                  name={radioGroupName}
                  value={option.value}
                  checked={selected}
                  disabled={deleting}
                  aria-labelledby={labelId}
                  aria-describedby={descriptionId}
                  onChange={() => setScope(option.value)}
                />
                <span className="calendar-delete-scope-text">
                  <span id={labelId} className="calendar-delete-scope-label">{option.label}</span>
                  <span id={descriptionId} className="calendar-delete-scope-description">{option.description}</span>
                </span>
              </label>
            );
          })}
        </div>
        {hasAttendees ? <p id={guestsHintId} className="modal-form-hint">Guests will be notified.</p> : null}
        {error ? <p className="form-error" role="alert">{error}</p> : null}
        <div className="modal-form-actions">
          <button ref={cancelRef} type="button" className="btn" onClick={onClose} disabled={deleting}>Cancel</button>
          <button
            type="submit"
            className={scope === "series" ? "btn btn-danger-strong" : "btn btn-danger"}
            disabled={deleting}
          >
            {deleting ? "Deleting…" : CONFIRM_LABELS[scope]}
          </button>
        </div>
      </form>
    </Modal>
  );
}
