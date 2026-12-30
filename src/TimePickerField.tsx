import { useId, useLayoutEffect, useRef, useState } from "react";
import { useEscapeDismiss } from "./useEscapeDismiss";

/** Accept exact 24-hour times and familiar inputs such as 8am or 8:50 pm. */
export function parseEventTime(text: string): string | null {
  const match = /^(\d{1,2})(?::(\d{2}))?\s*(am|pm)?$/i.exec(text.trim());
  if (!match) return null;
  let hour = Number(match[1]);
  const minute = Number(match[2] ?? 0);
  const period = match[3]?.toLowerCase();
  if (minute > 59 || hour > (period ? 12 : 23) || (period && hour < 1)) return null;
  if (period) hour = hour % 12 + (period === "pm" ? 12 : 0);
  return `${String(hour).padStart(2, "0")}:${String(minute).padStart(2, "0")}`;
}

/** Show a canonical HH:MM value as a 12-hour time, such as 2:30 PM. */
export function formatEventTime(value: string): string {
  const match = /^(\d{2}):(\d{2})$/.exec(value);
  if (!match) return value;
  const hour = Number(match[1]);
  return `${hour % 12 || 12}:${match[2]} ${hour < 12 ? "AM" : "PM"}`;
}

const times = Array.from({ length: 96 }, (_, index) => {
  const value = `${String(Math.floor(index / 4)).padStart(2, "0")}:${String((index % 4) * 15).padStart(2, "0")}`;
  return { value, label: formatEventTime(value) };
});

export function TimePickerField({ label, value, onChange, commitOnBlur = false, errorId }: {
  label: string;
  value: string;
  onChange(value: string): void;
  /** Keep typing local until blur, Enter, or a suggestion is picked. Open suggestions on demand. */
  commitOnBlur?: boolean;
  errorId?: string;
}) {
  const id = useId();
  const input = useRef<HTMLInputElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(0);
  const [draft, setDraft] = useState<{ text: string; value: string } | null>(null);
  const text = draft?.value === value ? draft.text : formatEventTime(value);
  useEscapeDismiss(() => setOpen(false), open);
  useLayoutEffect(() => {
    const [hour = 0, minute = 0] = (parseEventTime(text) ?? "09:00").split(":").map(Number);
    const nearest = Math.min(times.length - 1, Math.ceil((hour * 60 + minute) / 15));
    if (open) list.current?.children[active >= 0 ? active : nearest]?.scrollIntoView?.({ block: "nearest" });
  }, [open, active, text]);
  useLayoutEffect(() => {
    input.current?.setCustomValidity(text && !parseEventTime(text) ? "Enter a time such as 8:50 AM or 14:30." : "");
  }, [text]);
  function show() {
    const canonical = parseEventTime(text);
    const index = canonical ? times.findIndex((time) => commitOnBlur ? time.value >= canonical : time.value === canonical) : 36;
    setActive(commitOnBlur && index < 0 ? times.length - 1 : index);
    setOpen(true);
  }
  function commitText() {
    if (!draft || draft.value !== value) return;
    const parsed = parseEventTime(text);
    setDraft(parsed ? null : { text, value: "" });
    onChange(parsed ?? "");
  }
  function choose(index: number) {
    if (input.current?.matches(":disabled")) return;
    const option = times[index];
    if (!option) return;
    onChange(option.value);
    setDraft(null);
    input.current?.setCustomValidity("");
    setOpen(false);
  }
  return <div className="time-picker-field">
    <input ref={input} aria-label={label} role="combobox" aria-autocomplete="list" aria-expanded={open}
      aria-controls={open ? id : undefined} aria-activedescendant={open && active >= 0 ? `${id}-${active}` : undefined}
      aria-invalid={errorId ? true : undefined} aria-describedby={errorId}
      type="text" autoComplete="off" placeholder="9:00 AM" required value={text}
      onFocus={(event) => { event.currentTarget.select(); if (!commitOnBlur) show(); }} onClick={() => { if (!open) show(); }}
      onChange={(event) => {
        const next = event.target.value;
        const parsed = parseEventTime(next);
        setDraft({ text: next, value: commitOnBlur ? value : parsed ?? "" });
        input.current?.setCustomValidity(next && !parsed ? "Enter a time such as 8:50 AM or 14:30." : "");
        if (commitOnBlur) {
          setActive(-1);
        } else {
          onChange(parsed ?? "");
          setActive(parsed ? times.findIndex((time) => time.value === parsed) : -1);
          setOpen(true);
        }
      }}
      onBlur={() => {
        if (commitOnBlur) commitText();
        else if (parseEventTime(text) || !text) setDraft(null);
        setOpen(false);
      }}
      onKeyDown={(event) => {
        if (event.key === "ArrowDown" || event.key === "ArrowUp") {
          event.preventDefault();
          if (!open) show();
          else setActive((previous) => previous < 0
            ? Math.max(0, times.findIndex((time) => time.value >= (parseEventTime(text) ?? "09:00")))
            : (previous + (event.key === "ArrowDown" ? 1 : -1) + times.length) % times.length);
        } else if (event.key === "Enter" && (open || commitOnBlur) && !event.metaKey && !event.ctrlKey) {
          event.preventDefault();
          if (open && active >= 0) choose(active);
          else {
            setOpen(false);
            if (commitOnBlur) commitText();
            else if (parseEventTime(text)) setDraft(null);
          }
        } else if (event.key === "Escape" && open) {
          event.preventDefault(); event.stopPropagation(); setOpen(false);
        }
      }} />
    {open ? <div ref={list} id={id} role="listbox" aria-label={`${label} suggestions`} className="time-picker-options">
      {times.map((time, index) => <div key={time.value} id={`${id}-${index}`} role="option" aria-selected={value === time.value}
        data-active={active === index} onMouseDown={(event) => { event.preventDefault(); choose(index); }} onClick={() => choose(index)}>
        {time.label}
      </div>)}
    </div> : null}
  </div>;
}
