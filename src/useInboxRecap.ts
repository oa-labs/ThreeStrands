import { useCallback, useEffect, useState } from "react";
import { localDay } from "./calendarTime";
import { getStorageItem, removeStorageItem, setStorageItem } from "./clientStorage";

type Action = "archive" | "trash" | "spam" | "snooze";
type Counts = Record<Action, number>;
const empty: Counts = { archive: 0, trash: 0, spam: 0, snooze: 0 };

const key = "threestrands.inboxRecap";

function loadToday() {
  const day = localDay(new Date());
  const totals = new Map<string, Counts>();
  try {
    const saved = JSON.parse(getStorageItem(key) ?? "null");
    if (saved?.day === day && Array.isArray(saved.rows)) {
      for (const row of saved.rows) {
        if (!Array.isArray(row) || row.length !== 5) continue;
        const [id, archive, trash, spam, snooze] = row;
        if (typeof id === "string" && row.slice(1).every(n => Number.isSafeInteger(n) && n >= 0)) {
          totals.set(id, { archive, trash, spam, snooze });
        }
      }
    }
  } catch { /* Storage may be unavailable or malformed. */ }
  return { day, totals };
}

/** Only today's account totals survive a restart. The arrival transition stays transient. */
export function useInboxRecap(accounts: { email: string }[], active: string | null) {
  const [{ day, totals }, setRecap] = useState(loadToday);
  useEffect(() => {
    let timer: number;
    function refreshDay() {
      const now = new Date();
      const today = localDay(now);
      const midnight = new Date(now.getFullYear(), now.getMonth(), now.getDate() + 1);
      window.clearTimeout(timer);
      timer = window.setTimeout(refreshDay, midnight.getTime() - now.getTime());
      setRecap(old => old.day === today ? old : { day: today, totals: new Map() });
    }
    refreshDay();
    window.addEventListener("focus", refreshDay);
    return () => {
      window.clearTimeout(timer);
      window.removeEventListener("focus", refreshDay);
    };
  }, []);
  useEffect(() => {
    const rows = Array.from(totals, ([id, c]) => [id, c.archive, c.trash, c.spam, c.snooze]);
    try {
      if (rows.length) setStorageItem(key, JSON.stringify({ day, rows }));
      else removeStorageItem(key);
    } catch { /* Keep the in-memory recap when storage is blocked. */ }
  }, [day, totals]);
  const [arrival, setArrival] = useState(0);
  const arrive = useCallback(() => setArrival((value) => value + 1), []);
  const record = useCallback((ids: string[], action: Action, final: boolean) => {
    const actionDay = localDay(new Date());
    function adjust(delta: number) {
      const today = localDay(new Date());
      setRecap(previous => {
        if (actionDay !== today) return previous;
        const next = new Map(previous.day === today ? previous.totals : []);
        for (const id of ids) {
          const counts = next.get(id) ?? empty;
          next.set(id, { ...counts, [action]: counts[action] + delta });
        }
        return { day: today, totals: next };
      });
    }
    adjust(1);
    if (final) setArrival((value) => value + 1);
    let undone = false;
    return () => {
      if (!undone) adjust(-1);
      undone = true;
    };
  }, []);
  const counts = { ...empty };
  for (const { email } of accounts) {
    if (active && email !== active) continue;
    const row = totals.get(email);
    if (!row) continue;
    counts.archive += row.archive;
    counts.trash += row.trash;
    counts.snooze += row.snooze;
    counts.spam += row.spam;
  }
  const summary = [
    counts.archive && `${counts.archive} archived`,
    counts.trash && `${counts.trash} moved to Trash`,
    counts.snooze && `${counts.snooze} snoozed`,
    counts.spam && `${counts.spam} marked as spam`,
  ].filter(Boolean).join(" · ");
  return { summary, arrival, arrive, record };
}
