import { useCallback, useEffect, useRef, useState } from "react";
import { mailClient } from "./data/client";
import { errorMessage } from "./errors";
import { localDayStart } from "./calendarTime";
import { affectsNoteTasks, useNoteChanges } from "./noteMutations";
import type { NoteTaskRecord } from "./noteEntities";

/** Completion history comes from saved tasks, so it survives refresh and reopening Today. */
export function useTodayCompletedNotes(date: string, refreshKey: string, enabled = true) {
  const [state, setState] = useState<{ date: string; tasks: NoteTaskRecord[]; error: string | null }>({ date, tasks: [], error: null });
  const version = useRef(0);
  const reload = useCallback(async () => {
    const request = ++version.current;
    if (!enabled) return;
    try {
      const tasks = await mailClient.listNoteTasks({ start: localDayStart(date), end: localDayStart(date, 1) });
      if (request === version.current) setState({ date, tasks, error: null });
    } catch (reason) {
      if (request === version.current) setState((previous) => ({ date, tasks: previous.date === date ? previous.tasks : [], error: errorMessage(reason) }));
    }
  }, [date, enabled]);
  const cancel = useCallback(() => { version.current++; }, []);
  useEffect(() => {
    void reload();
    return cancel;
  }, [reload, refreshKey, cancel]);
  useNoteChanges(enabled ? (change) => { if (affectsNoteTasks(change)) return reload(); return undefined; } : null);
  return state.date === date ? state : { date, tasks: [], error: null };
}
