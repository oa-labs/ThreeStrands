import { useLayoutEffect, useRef } from "react";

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
const mountedActions = new Set<{ current: Actions }>();

export function workspaceCommandAvailable(id: WorkspaceCommandId): boolean {
  return [...mountedActions].some((actions) => Boolean(actions.current[id]));
}

const WORKSPACE_COMMAND = "threestrands:workspace-command";

/** The command registry owns bindings; the mounted workspace owns its actions. */
export function runWorkspaceCommand(id: WorkspaceCommandId) {
  window.dispatchEvent(new CustomEvent(WORKSPACE_COMMAND, { detail: id }));
}

export function useWorkspaceCommands(actions: Actions, active = true) {
  const latest = useRef(actions);
  latest.current = actions;
  useLayoutEffect(() => {
    if (!active) return;
    const run = (event: Event) => {
      if (event instanceof CustomEvent) latest.current[event.detail as WorkspaceCommandId]?.();
    };
    mountedActions.add(latest);
    window.addEventListener(WORKSPACE_COMMAND, run);
    return () => { mountedActions.delete(latest); window.removeEventListener(WORKSPACE_COMMAND, run); };
  }, [active]);
}
