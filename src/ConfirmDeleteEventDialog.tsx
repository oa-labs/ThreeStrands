import { useId, useRef, useState, type FormEvent } from "react";
import { Modal } from "./AppChrome";
import type { EventDeleteScope, ScheduleEvent } from "./domain";
import { errorMessage } from "./errors";

const DELETE_SCOPE_OPTIONS: ReadonlyArray<{ value: EventDeleteScope; label: string }> = [
  { value: "instance", label: "This Event" },
  { value: "following", label: "This and Following Events" },
  { value: "series", label: "All Events" },
];

const DELETE_SCOPE_EXPLANATIONS: Record<EventDeleteScope, string> = {
  instance: "Only this occurrence will be removed from your calendar.",
  following: "This and all later occurrences will be removed from your calendar. Earlier occurrences stay.",
  series: "Every occurrence in this series, including past ones, will be removed from your calendar.",
};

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
  const hintId = useId();
  const cancelRef = useRef<HTMLButtonElement>(null);
  const [scope, setScope] = useState<EventDeleteScope>("instance");
  const [deleting, setDeleting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const explanation = `${DELETE_SCOPE_EXPLANATIONS[scope]}${event.attendees?.length ? " Guests will be notified." : ""}`;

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
        <p className="calendar-delete-confirm-title"><strong>{event.title}</strong></p>
        <div className="calendar-delete-scope" role="radiogroup" aria-label="Delete scope" aria-describedby={hintId}>
          {DELETE_SCOPE_OPTIONS.map((option) => (
            <label key={option.value} className="calendar-delete-scope-option">
              <input
                type="radio"
                name={radioGroupName}
                value={option.value}
                checked={scope === option.value}
                disabled={deleting}
                onChange={() => setScope(option.value)}
              />
              <span>{option.label}</span>
            </label>
          ))}
        </div>
        <p id={hintId} className="modal-form-hint">{explanation}</p>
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
