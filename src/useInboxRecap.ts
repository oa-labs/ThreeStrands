import { useCallback, useState } from "react";

type Action = "archive" | "trash" | "spam" | "snooze";
type Counts = Record<Action, number>;
const empty: Counts = { archive: 0, trash: 0, spam: 0, snooze: 0 };

/** Keep only session totals, never message content or a persistent activity log. */
export function useInboxRecap(accounts: { email: string }[], active: string | null) {
  const [totals, setTotals] = useState(new Map<string, Counts>());
  const [flight, setFlight] = useState(0);
  const record = useCallback((ids: string[], action: Action, final: boolean) => {
    function adjust(delta: number) {
      setTotals(previous => {
        const next = new Map(previous);
        for (const id of ids) {
          const counts = next.get(id) ?? empty;
          next.set(id, { ...counts, [action]: counts[action] + delta });
        }
        return next;
      });
    }
    adjust(1);
    if (final) setFlight(value => value + 1);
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
  return { summary, flight, record };
}
