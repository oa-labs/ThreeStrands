import { describe, expect, it } from "vitest";
import { batchReadValue, batchStarValue, undoTargetsPendingSend } from "./commandContextRules";

describe("undoTargetsPendingSend", () => {
  const base = { canUndoSend: true, canUndoAction: true, pendingUndoOrder: 1, lastUndoOrder: 2 };

  it("undoes a newer mail action before an older pending send", () => {
    expect(undoTargetsPendingSend(base)).toBe(false);
  });

  it("gives a send that went pending after the last action priority", () => {
    expect(undoTargetsPendingSend({ ...base, pendingUndoOrder: 3 })).toBe(true);
  });

  it("lets the send win when both happened in the same order", () => {
    expect(undoTargetsPendingSend({ ...base, pendingUndoOrder: 2 })).toBe(true);
  });

  it("cancels the send when there is no other action to undo", () => {
    expect(undoTargetsPendingSend({ ...base, canUndoAction: false, pendingUndoOrder: 0 })).toBe(true);
  });

  it("never targets a send that can no longer be undone", () => {
    expect(undoTargetsPendingSend({ ...base, canUndoSend: false, pendingUndoOrder: 9 })).toBe(false);
    expect(undoTargetsPendingSend({ ...base, canUndoSend: false, canUndoAction: false })).toBe(false);
  });
});

describe("batch read and star values", () => {
  it("marks a mixed batch read, and an all-read batch unread", () => {
    expect(batchReadValue([{ unread: true }, { unread: false }])).toBe(true);
    expect(batchReadValue([{ unread: false }, { unread: false }])).toBe(false);
    expect(batchReadValue([{ unread: true }])).toBe(true);
  });

  it("stars a mixed batch, and unstars one that is entirely starred", () => {
    expect(batchStarValue([{ starred: true }, { starred: false }])).toBe(true);
    expect(batchStarValue([{ starred: false }, { starred: false }])).toBe(true);
    expect(batchStarValue([{ starred: true }, { starred: true }])).toBe(false);
    expect(batchStarValue([{ starred: true }])).toBe(false);
  });

  it("keeps an empty batch's values as they were: nothing unread, and the star toggle reads as unstar", () => {
    expect(batchReadValue([])).toBe(false);
    expect(batchStarValue([])).toBe(false);
  });
});
