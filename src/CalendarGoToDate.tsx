import { ChevronLeft, ChevronRight } from "lucide-react";
import { useEffect, useId, useRef, useState, type RefObject } from "react";
import { dateInputValue, startOfLocalDay } from "./calendarTime";
import { formatCalendarDate, parseCalendarDate, parseGoToDate } from "./DatePickerField";
import { ICON_SIZE } from "./iconSizes";
import { MonthGrid, shiftMonth } from "./MonthGrid";
import { useEscapeDismiss } from "./useEscapeDismiss";

/**
 * The Go to Date popover under the calendar's month title: type a date and
 * press Enter, or pick a day in the month grid. Nothing navigates until
 * Enter or a grid pick submits.
 */
export function CalendarGoToDate({ id, anchor, weekStart = 0, onSelect, onClose, triggerRef }: {
  id?: string;
  /** The day currently shown; the grid starts on its month with it selected. */
  anchor: Date;
  /** First weekday of the grid, as the Calendars drawer's mini month counts. */
  weekStart?: number;
  onSelect(date: Date): void;
  onClose(): void;
  /**
   * The title button that opened the popover. Pointer and focus moving onto
   * it don't dismiss (its own click toggles), and Escape or a pick returns
   * focus to it.
   */
  triggerRef?: RefObject<HTMLElement | null>;
}) {
  const generatedId = useId();
  const popoverId = id ?? generatedId;
  const monthId = `${popoverId}-month`;
  const [cursor, setCursor] = useState(() => startOfLocalDay(anchor));
  const [text, setText] = useState("");
  const rootRef = useRef<HTMLDivElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const onCloseRef = useRef(onClose);
  onCloseRef.current = onClose;
  const example = formatCalendarDate(dateInputValue(new Date()));
  const selected = dateInputValue(startOfLocalDay(anchor));

  const close = (returnFocus: boolean) => {
    onClose();
    if (returnFocus) triggerRef?.current?.focus();
  };
  useEscapeDismiss(() => close(true));

  useEffect(() => { inputRef.current?.focus(); }, []);
  useEffect(() => {
    const outside = (event: PointerEvent) => {
      const target = event.target as Node;
      if (rootRef.current?.contains(target) || triggerRef?.current?.contains(target)) return;
      onCloseRef.current();
    };
    document.addEventListener("pointerdown", outside);
    return () => document.removeEventListener("pointerdown", outside);
  }, [triggerRef]);

  const navigate = (day: Date) => {
    onSelect(startOfLocalDay(day));
    close(true);
  };
  const title = new Intl.DateTimeFormat(undefined, { month: "long", year: "numeric" }).format(cursor);

  return <div id={popoverId} ref={rootRef} className="calendar-go-to-date" role="dialog" aria-label="Go to Date" data-shortcut-scope="modal"
    onBlur={(event) => {
      // Focus going nowhere is a click on something unfocusable: WebKit doesn't
      // focus a clicked button, so the month arrows would otherwise close the
      // popover. A click outside is the pointerdown listener's to handle.
      const related = event.relatedTarget as Node | null;
      if (!related || event.currentTarget.contains(related) || triggerRef?.current?.contains(related)) return;
      onClose();
    }}>
    <label className="calendar-go-to-date-field"><span className="sr-only">Date</span><input
      ref={inputRef} type="text" value={text} placeholder={example} autoComplete="off"
      onChange={(event) => { setText(event.target.value); event.currentTarget.setCustomValidity(""); }}
      onKeyDown={(event) => {
        if (event.key === "ArrowDown") {
          event.preventDefault();
          rootRef.current?.querySelector<HTMLElement>('[tabindex="0"]')?.focus();
        } else if (event.key === "Enter") {
          event.preventDefault();
          const parsed = parseGoToDate(event.currentTarget.value, new Date());
          const day = parsed ? parseCalendarDate(parsed) : null;
          if (day) navigate(day);
          else {
            event.currentTarget.setCustomValidity(`Enter a date such as ${example}.`);
            event.currentTarget.reportValidity();
          }
        }
      }}
    /></label>
    <div className="date-picker-heading">
      <button type="button" className="btn-icon btn-icon-sm" aria-label="Previous Month" onClick={() => setCursor((current) => shiftMonth(current, -1))}><ChevronLeft size={ICON_SIZE.sm} aria-hidden="true" /></button>
      <span id={monthId} aria-live="polite">{title}</span>
      <button type="button" className="btn-icon btn-icon-sm" aria-label="Next Month" onClick={() => setCursor((current) => shiftMonth(current, 1))}><ChevronRight size={ICON_SIZE.sm} aria-hidden="true" /></button>
    </div>
    <MonthGrid labelledBy={monthId} cursor={cursor} onCursorChange={setCursor} selected={selected}
      onSelect={(value) => { const day = parseCalendarDate(value); if (day) navigate(day); }}
      weekStart={weekStart} weekdays="narrow" />
  </div>;
}
