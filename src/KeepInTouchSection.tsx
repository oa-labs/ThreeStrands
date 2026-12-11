import { useEffect, useRef, useState } from "react";
import { AlarmClock, Check, CircleCheck, LoaderCircle } from "lucide-react";
import { Modal } from "./AppChrome";
import { mailClient } from "./data/client";
import type { ContactProfile } from "./domain";
import { errorMessage } from "./errors";
import {
  KEEP_IN_TOUCH_FREQUENCIES, KEEP_IN_TOUCH_SNOOZES, MAX_KEEP_IN_TOUCH_DAYS, dateInputValue, describeDue, formatKeepInTouchDate, frequencyLabel,
  isSnoozeActive, lastTouchAt, parseIntervalDays, snoozeUntilDate, snoozeUntilDays,
} from "./keepInTouch";
import { ICON_SIZE } from "./iconSizes";
import { MoreActionsMenu } from "./MoreActionsMenu";

/**
 * Keep-in-touch reminders for one contact. Every control applies at once
 * through its own command, separately from the profile form's Save, so an
 * unsaved form edit never travels with a reminder change or the reverse.
 * The frequency choice is a menu and the custom interval and snooze date are
 * small modals, so no select or date input sits on the read surface.
 */
export function KeepInTouchSection({ profile, onChanged }: { profile: ContactProfile; onChanged(profile: ContactProfile): void }) {
  const interval = profile.keepInTouch.intervalDays;
  const isCustom = interval !== null && !KEEP_IN_TOUCH_FREQUENCIES.some((item) => item.days === interval);
  const [customOpen, setCustomOpen] = useState(false);
  const [customDays, setCustomDays] = useState(interval === null ? "" : String(interval));
  const [snoozeOpen, setSnoozeOpen] = useState(false);
  const [snoozeDate, setSnoozeDate] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // Confirms the immediate save, since the profile form above saves separately.
  const [saved, setSaved] = useState(false);
  const customDaysRef = useRef<HTMLInputElement>(null);
  const snoozeDateRef = useRef<HTMLInputElement>(null);
  useEffect(() => {
    if (!saved) return;
    const timer = setTimeout(() => setSaved(false), 2000);
    return () => clearTimeout(timer);
  }, [saved]);
  // Re-sync the controls when the backend value changes (a different contact,
  // or a reminder saved elsewhere). Skip the first run: state is already
  // initialized from these same props above, so running it would be a no-op —
  // except that effects flush asynchronously, so on a slow render it can land
  // AFTER the user has already opened the custom dialog, silently resetting it.
  const syncedKey = useRef(`${profile.id}:${interval}`);
  useEffect(() => {
    const key = `${profile.id}:${interval}`;
    if (syncedKey.current === key) return;
    syncedKey.current = key;
    setCustomDays(interval === null ? "" : String(interval));
    setError(null);
    setCustomOpen(false);
    setSnoozeOpen(false);
    setSnoozeDate("");
  }, [profile.id, interval]);

  const run = async (action: () => Promise<ContactProfile>): Promise<boolean> => {
    setBusy(true);
    setError(null);
    setSaved(false);
    try {
      onChanged(await action());
      setSaved(true);
      return true;
    } catch (reason) {
      setError(errorMessage(reason));
      return false;
    } finally {
      setBusy(false);
    }
  };
  const applyInterval = (days: number | null) => run(async () => (await mailClient.setKeepInTouch([profile.id], days))[0]);
  const openCustom = () => {
    setCustomDays(interval === null ? "" : String(interval));
    setError(null);
    setCustomOpen(true);
  };
  const applyCustom = async () => {
    const days = parseIntervalDays(customDays);
    if (days === null) {
      setError(`Enter a whole number of days from 1 to ${MAX_KEEP_IN_TOUCH_DAYS}`);
      return;
    }
    if (await applyInterval(days)) setCustomOpen(false);
  };
  const openSnoozeDate = () => {
    setSnoozeDate("");
    setError(null);
    setSnoozeOpen(true);
  };
  const snoozeToDate = async () => {
    const until = snoozeUntilDate(snoozeDate);
    if (!until) {
      setError("Choose a date after today");
      return;
    }
    if (await run(() => mailClient.snoozeKeepInTouch(profile.id, until))) setSnoozeOpen(false);
  };
  const closeModalError = () => setError(null);

  const touched = lastTouchAt(profile);
  const tomorrow = new Date();
  tomorrow.setDate(tomorrow.getDate() + 1);
  const frequencyName = interval === null ? "Off" : frequencyLabel(interval);
  const modalError = (customOpen || snoozeOpen) && error ? <p className="contacts-error" role="alert">{error}</p> : null;
  return <section className="contact-keep-in-touch" aria-label="Keep in Touch">
    <header><h2>Keep in Touch</h2>
      <MoreActionsMenu
        triggerClassName="contact-kit-frequency"
        label={`Frequency: ${frequencyName}`}
        icon={<span>Frequency: {frequencyName}</span>}
        disabled={busy}
        actions={[
          { label: "Off", checked: interval === null, disabled: busy, onSelect: () => void applyInterval(null) },
          ...KEEP_IN_TOUCH_FREQUENCIES.map((item) => ({
            label: item.label,
            checked: item.days === interval,
            disabled: busy,
            onSelect: () => void applyInterval(item.days),
          })),
          { label: "Custom…", checked: isCustom, disabled: busy, onSelect: openCustom },
        ]}
      />
      {busy ? <LoaderCircle className="spin" size={ICON_SIZE.sm} aria-label="Saving" /> : saved ? <span className="contact-kit-saved" aria-live="polite"><Check size={ICON_SIZE.xs} />Saved</span> : null}</header>
    {interval !== null && profile.keepInTouchDueAt ? <>
      <p className="contact-kit-status" role="status">
        {isSnoozeActive(profile) ? `Snoozed until ${formatKeepInTouchDate(profile.keepInTouchDueAt)}` : describeDue(profile.keepInTouchDueAt)}
        {" · "}{touched ? `Last contact ${formatKeepInTouchDate(touched)}` : "No contact yet"}
      </p>
      <div className="contact-kit-actions">
        <button type="button" className="btn" disabled={busy} title="Log a call, meeting, or message outside email" onClick={() => void run(() => mailClient.markContacted(profile.id))}><CircleCheck size={ICON_SIZE.md} />Mark Contacted</button>
        <details className="contact-kit-snooze">
          <summary><AlarmClock size={ICON_SIZE.sm} />Snooze</summary>
          <div className="contact-kit-snooze-menu">
            {KEEP_IN_TOUCH_SNOOZES.map((item) => <button key={item.days} type="button" className="btn" disabled={busy} onClick={() => void run(() => mailClient.snoozeKeepInTouch(profile.id, snoozeUntilDays(item.days)))}>{item.label}</button>)}
            <button type="button" className="btn" disabled={busy} onClick={openSnoozeDate}>Until Date…</button>
          </div>
        </details>
        {isSnoozeActive(profile) ? <button type="button" className="btn" disabled={busy} onClick={() => void run(() => mailClient.snoozeKeepInTouch(profile.id, null))}>End Snooze</button> : null}
      </div>
    </> : <p className="contact-kit-hint">Choose how often you want to be in touch. Changes save right away, and email either way counts as contact.</p>}
    {customOpen ? <Modal title="Custom Frequency" onClose={() => { setCustomOpen(false); closeModalError(); }} dismissible={!busy} initialFocusRef={customDaysRef}>
      <form className="modal-form" onSubmit={(event) => { event.preventDefault(); void applyCustom(); }} onKeyDown={(event) => {
        if ((event.metaKey || event.ctrlKey) && event.key === "Enter") { event.preventDefault(); event.currentTarget.requestSubmit(); }
      }}>
        <label>Every N Days
          <input ref={customDaysRef} type="number" inputMode="numeric" min={1} max={MAX_KEEP_IN_TOUCH_DAYS} value={customDays} disabled={busy}
            onChange={(event) => setCustomDays(event.target.value)} />
        </label>
        {modalError}
        <div className="modal-form-actions">
          <button type="button" className="btn" disabled={busy} onClick={() => { setCustomOpen(false); closeModalError(); }}>Cancel</button>
          <button type="submit" className="btn btn-primary" disabled={busy}>Set Frequency</button>
        </div>
      </form>
    </Modal> : null}
    {snoozeOpen ? <Modal title="Snooze Until Date" onClose={() => { setSnoozeOpen(false); closeModalError(); }} dismissible={!busy} initialFocusRef={snoozeDateRef}>
      <form className="modal-form" onSubmit={(event) => { event.preventDefault(); void snoozeToDate(); }} onKeyDown={(event) => {
        if ((event.metaKey || event.ctrlKey) && event.key === "Enter") { event.preventDefault(); event.currentTarget.requestSubmit(); }
      }}>
        <label>Until Date<input ref={snoozeDateRef} type="date" min={dateInputValue(tomorrow)} value={snoozeDate} disabled={busy} onChange={(event) => setSnoozeDate(event.target.value)} /></label>
        {modalError}
        <div className="modal-form-actions">
          <button type="button" className="btn" disabled={busy} onClick={() => { setSnoozeOpen(false); closeModalError(); }}>Cancel</button>
          <button type="submit" className="btn btn-primary" disabled={busy}>Snooze Until Date</button>
        </div>
      </form>
    </Modal> : null}
    {!customOpen && !snoozeOpen && error ? <p className="contacts-error" role="alert">{error}</p> : null}
  </section>;
}
