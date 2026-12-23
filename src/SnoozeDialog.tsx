import { useId, useRef, useState, type KeyboardEvent } from "react";
import { Modal } from "./AppChrome";
import { isEditableTarget } from "./commands";
import { errorMessage } from "./errors";
import { formatShortcut } from "./shortcutLabels";
import { snoozePresets, toLocalDateTime } from "./snoozeTimes";
import { submitOnModEnter } from "./submitOnModEnter";

export function SnoozeDialog({ count, initialUntil, onSave, onClose }: {
  count: number;
  initialUntil?: string | null;
  onSave(until: string): Promise<void>;
  onClose(): void;
}) {
  const [value, setValue] = useState(() => toLocalDateTime(initialUntil ? new Date(initialUntil) : snoozePresets(new Date()).find((preset) => preset.label === "Tomorrow")!.at));
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const dateInputId = useId();
  const formRef = useRef<HTMLFormElement>(null);
  const dateInput = useRef<HTMLInputElement>(null);
  const presets = snoozePresets(new Date());
  const save = async (at: Date) => {
    if (busy) return;
    if (!Number.isFinite(at.getTime()) || at.getTime() <= Date.now()) { setError("Choose a future return time."); return; }
    setBusy(true);
    setError("");
    try { await onSave(at.toISOString()); onClose(); }
    catch (reason) { setError(errorMessage(reason)); }
    finally { setBusy(false); }
  };
  const onKeyDown = (event: KeyboardEvent<HTMLFormElement>) => {
    submitOnModEnter(event);
    if (event.defaultPrevented || busy || event.metaKey || event.ctrlKey || event.altKey || event.shiftKey || isEditableTarget(event.target)) return;
    if (event.key === "p") {
      event.preventDefault();
      dateInput.current?.focus();
      return;
    }
    if (presets.some((preset) => preset.shortcut === event.key)) {
      const match = snoozePresets(new Date()).find((preset) => preset.shortcut === event.key);
      if (match) {
        event.preventDefault();
        void save(match.at);
      }
    }
  };
  return <Modal title={initialUntil ? "Reschedule Snooze" : count > 1 ? `Snooze ${count} Conversations` : "Snooze Conversation"} onClose={() => { if (!busy) onClose(); }} initialFocusRef={formRef}>
    <form ref={formRef} className="modal-form snooze-form" tabIndex={-1} onKeyDown={onKeyDown} onSubmit={(event) => { event.preventDefault(); void save(new Date(value)); }}>
      <p id="snooze-description" className="modal-form-hint">Removed from Inbox in all your mail apps. Returns when a new reply arrives or at the chosen time while ThreeStrands is running and online. If closed, it catches up when reopened and connected.</p>
      <div className="snooze-presets">
        {presets.map(({ label, shortcut, at }) => (
          <button
            className="btn snooze-preset"
            type="button"
            key={label}
            disabled={busy}
            aria-keyshortcuts={shortcut}
            onClick={() => { void save(at); }}
          >
            <span>{label}</span>
            <kbd aria-hidden="true">{formatShortcut(shortcut)}</kbd>
          </button>
        ))}
      </div>
      <div className="snooze-date-field">
        <span className="snooze-date-heading">
          <label htmlFor={dateInputId}>Pick Date &amp; Time</label>
          <kbd aria-hidden="true">{formatShortcut("p")}</kbd>
        </span>
        <input id={dateInputId} ref={dateInput} type="datetime-local" value={value} disabled={busy} aria-keyshortcuts="p" aria-describedby="snooze-description snooze-timezone" onChange={(event) => setValue(event.target.value)} required />
      </div>
      <p id="snooze-timezone" className="modal-form-hint">{Intl.DateTimeFormat().resolvedOptions().timeZone}</p>
      {error ? <p role="alert" className="form-error">{error}</p> : null}
      <div className="modal-form-actions">
        <button className="btn" type="button" disabled={busy} onClick={onClose}>Cancel</button>
        <button className="btn btn-primary" type="submit" disabled={busy}>{busy ? "Saving…" : "Snooze"}</button>
      </div>
    </form>
  </Modal>;
}
