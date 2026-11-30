import type { Thread } from "./domain";

/**
 * Whether Undo should cancel the pending send rather than reverse the latest
 * mail or task action. A send takes priority unless a newer action exists;
 * when both happened in the same tick the send wins.
 */
export function undoTargetsPendingSend(
  { canUndoSend, canUndoAction, pendingUndoOrder, lastUndoOrder }:
  { canUndoSend: boolean; canUndoAction: boolean; pendingUndoOrder: number; lastUndoOrder: number },
): boolean {
  return canUndoSend && (!canUndoAction || pendingUndoOrder >= lastUndoOrder);
}

/** The value a read toggle sets for a batch: mark read while any conversation is unread, otherwise mark unread. */
export const batchReadValue = (threads: readonly Pick<Thread, "unread">[]): boolean =>
  threads.some((thread) => thread.unread);

/** The value a star toggle sets for a batch: star until every conversation is starred, then unstar. */
export const batchStarValue = (threads: readonly Pick<Thread, "starred">[]): boolean =>
  !threads.every((thread) => thread.starred);
