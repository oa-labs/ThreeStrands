import { useLayoutEffect, useRef, useSyncExternalStore } from "react";

export type WorkspacePane = "mail" | "tasks" | "notes" | "contacts" | "files" | "calendar" | "today" | "agents";

export type WorkspaceCommandId =
  | "thread.next" | "thread.previous" | "thread.archive" | "thread.unarchive" | "thread.star"
  | "thread.read"
  | "agents.runAll"
  | "calendar.new" | "calendar.goToday" | "calendar.goToDate" | "calendar.nextWeek"
  | "calendar.previousWeek"
  | "calendarSidebar.nextDay" | "calendarSidebar.previousDay"
  | "tasks.new" | "tasks.next" | "tasks.previous" | "tasks.openDetails" | "tasks.openSelected"
  | "tasks.completeSelected" | "tasks.reopenSelected" | "tasks.moveForward" | "tasks.moveBack"
  | "tasks.moveUpInColumn" | "tasks.moveDownInColumn" | "tasks.nextColumn" | "tasks.previousColumn"
  | "tasks.toggleLayout" | "tasks.nextView" | "tasks.previousView" | "tasks.focusGoals" | "tasks.linkGoal"
  | "contacts.search" | "contacts.new" | "contacts.newGroup" | "contacts.save" | "contacts.next"
  | "contacts.previous" | "contacts.nextView" | "contacts.previousView"
  | "files.search" | "files.open" | "files.save" | "files.star"
  | "today.nextView" | "today.previousView" | "today.write" | "today.previousDay" | "today.nextDay"
  | "today.goToday" | "today.newEvent" | "today.nextInboxTab" | "today.previousInboxTab" | "today.nextItem"
  | "today.previousItem" | "today.clearSelection" | "today.openSelected" | "today.openSource"
  | "today.completeSelected" | "today.scheduleSelected" | "today.addToPlan" | "today.removeOrDismiss"
  | "today.addTask"
  | "notes.next" | "notes.previous" | "notes.new" | "notes.star" | "notes.copy" | "notes.nextView"
  | "notes.previousView" | "notes.search" | "notes.trash" | "notes.link" | "notes.pageDown"
  | "notes.pageUp" | "notes.write" | "notes.previousDay" | "notes.nextDay" | "notes.goToday"
  | "sidePanel.toggle"
  | "meetings.prepare" | "meetings.closePrepare" | "meetings.next" | "meetings.previous";

type Actions = Partial<Record<WorkspaceCommandId, () => void>>;
type Registrant = { pane: WorkspacePane; actions: { current: Actions } };
const mountedActions = new Set<Registrant>();
const listeners = new Set<() => void>();
let version = 0;

function notifyWorkspaceCommands(): void {
  version += 1;
  for (const listener of [...listeners]) listener();
}

export function subscribeWorkspaceCommands(listener: () => void): () => void {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

export function useWorkspaceCommandVersion(): number {
  return useSyncExternalStore(subscribeWorkspaceCommands, () => version);
}

function matchesPane(registrantPane: WorkspacePane, focusedPane: WorkspacePane | undefined): boolean {
  return focusedPane === undefined || registrantPane === focusedPane;
}

export function workspaceCommandAvailable(id: WorkspaceCommandId, focusedPane?: WorkspacePane): boolean {
  return [...mountedActions].some((entry) => matchesPane(entry.pane, focusedPane) && Boolean(entry.actions.current[id]));
}

/** The command registry owns bindings; the mounted workspace owns its actions. */
export function runWorkspaceCommand(id: WorkspaceCommandId, focusedPane?: WorkspacePane): void {
  for (const entry of [...mountedActions]) {
    if (!matchesPane(entry.pane, focusedPane)) continue;
    entry.actions.current[id]?.();
  }
}

export function useWorkspaceCommands(pane: WorkspacePane, actions: Actions, active = true): void {
  const latest = useRef(actions);
  latest.current = actions;
  const availableKey = active
    ? Object.keys(actions).filter((id) => Boolean(actions[id as WorkspaceCommandId])).sort().join(",")
    : "";
  const prevKey = useRef(availableKey);
  useLayoutEffect(() => {
    if (!active) return;
    const entry: Registrant = { pane, actions: latest };
    mountedActions.add(entry);
    notifyWorkspaceCommands();
    return () => {
      mountedActions.delete(entry);
      notifyWorkspaceCommands();
    };
  }, [pane, active]);
  useLayoutEffect(() => {
    if (!active || prevKey.current === availableKey) return;
    prevKey.current = availableKey;
    notifyWorkspaceCommands();
  }, [active, availableKey]);
}
