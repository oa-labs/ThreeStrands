import { useEffect } from "react";
import { listen } from "@tauri-apps/api/event";
import { logBackgroundFailure } from "./errors";
import { WORKSPACE_DATA_CHANGED_EVENT, type WorkspaceDataChangedPayload, type WorkspaceDataKind } from "./mcpSettings";

/**
 * Refreshes workspace data changed behind the views. Listens for
 * `workspace-data-changed` and calls `onChange` only when the payload's
 * `kind` matches, so a task an assistant creates appears in the task
 * views (and likewise for notes) without switching windows. No-op
 * outside Tauri (tests, web build).
 */
export function useWorkspaceDataChanged(kind: WorkspaceDataKind, onChange: () => void): void {
  useEffect(() => {
    if (!("__TAURI_INTERNALS__" in window)) return;
    let active = true;
    let stop: (() => void) | undefined;
    void listen<WorkspaceDataChangedPayload>(WORKSPACE_DATA_CHANGED_EVENT, (event) => {
      if (event.payload?.kind === kind) onChange();
    })
      .then((unlisten) => {
        if (active) stop = unlisten;
        else unlisten();
      })
      .catch(logBackgroundFailure("Workspace data listener"));
    return () => {
      active = false;
      stop?.();
    };
  }, [kind, onChange]);
}
