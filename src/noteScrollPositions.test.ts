import { afterEach, describe, expect, it, vi } from "vitest";
import {
  forgetNoteScrollPosition,
  NOTE_SCROLL_MIN_TOP,
  NOTE_SCROLL_POSITION_LIMIT,
  NOTE_SCROLL_POSITION_MAX_AGE_MS,
  NOTE_SCROLL_POSITIONS_KEY,
  noteScrollPositionFor,
  readNoteScrollPositions,
  saveNoteScrollPosition,
  updateNoteScrollPositions,
  worthRememberingNoteScroll,
} from "./noteScrollPositions";

describe("note scroll positions", () => {
  afterEach(() => {
    localStorage.removeItem(NOTE_SCROLL_POSITIONS_KEY);
    vi.restoreAllMocks();
  });

  it("remembers any finite offset past the top, including the bottom of a long note", () => {
    expect(worthRememberingNoteScroll(0)).toBe(false);
    expect(worthRememberingNoteScroll(NOTE_SCROLL_MIN_TOP)).toBe(false);
    expect(worthRememberingNoteScroll(NOTE_SCROLL_MIN_TOP + 1)).toBe(true);
    expect(worthRememberingNoteScroll(4800)).toBe(true);
    expect(worthRememberingNoteScroll(-10)).toBe(false);
    expect(worthRememberingNoteScroll(Number.NaN)).toBe(false);
    expect(worthRememberingNoteScroll(Number.POSITIVE_INFINITY)).toBe(false);
  });

  it("keeps the newest position first, one per note, and forgets when scrolled back to the top", () => {
    let positions = updateNoteScrollPositions([], "note-1", 1200, 1000);
    positions = updateNoteScrollPositions(positions, "daily:2026-12-29", 640, 2000);
    positions = updateNoteScrollPositions(positions, "note-1", 2400, 3000);
    expect(positions).toEqual([
      { noteKey: "note-1", scrollTop: 2400, savedAt: 3000 },
      { noteKey: "daily:2026-12-29", scrollTop: 640, savedAt: 2000 },
    ]);

    positions = updateNoteScrollPositions(positions, "note-1", 0, 4000);
    expect(positions.map((entry) => entry.noteKey)).toEqual(["daily:2026-12-29"]);

    positions = updateNoteScrollPositions(positions, "daily:2026-12-29", 1, 5000);
    expect(positions).toEqual([]);
  });

  it("holds at most the limit, dropping the oldest", () => {
    let positions = updateNoteScrollPositions([], "first", 400, 0);
    for (let index = 1; index <= NOTE_SCROLL_POSITION_LIMIT; index += 1) {
      positions = updateNoteScrollPositions(positions, `note-${index}`, 400, index);
    }
    expect(positions).toHaveLength(NOTE_SCROLL_POSITION_LIMIT);
    expect(positions[0]?.noteKey).toBe(`note-${NOTE_SCROLL_POSITION_LIMIT}`);
    expect(positions.some((entry) => entry.noteKey === "first")).toBe(false);
  });

  it("drops expired positions when saving and looking up", () => {
    const positions = updateNoteScrollPositions([], "old", 900, 0);
    expect(updateNoteScrollPositions(positions, "note-1", 1200, NOTE_SCROLL_POSITION_MAX_AGE_MS - 1).map((entry) => entry.noteKey)).toEqual(["note-1", "old"]);
    expect(updateNoteScrollPositions(positions, "note-1", 1200, NOTE_SCROLL_POSITION_MAX_AGE_MS).map((entry) => entry.noteKey)).toEqual(["note-1"]);

    expect(noteScrollPositionFor(positions, "old", NOTE_SCROLL_POSITION_MAX_AGE_MS - 1)).toBe(900);
    expect(noteScrollPositionFor(positions, "old", NOTE_SCROLL_POSITION_MAX_AGE_MS)).toBeNull();
    expect(noteScrollPositionFor(positions, "missing", 0)).toBeNull();
  });

  it("stores and forgets positions on this device and treats corrupt or foreign data as empty", () => {
    saveNoteScrollPosition("note-1", 1800, 1000);
    expect(readNoteScrollPositions()).toEqual([{ noteKey: "note-1", scrollTop: 1800, savedAt: 1000 }]);

    forgetNoteScrollPosition("note-1", 2000);
    expect(readNoteScrollPositions()).toEqual([]);

    localStorage.setItem(NOTE_SCROLL_POSITIONS_KEY, "{not json");
    expect(readNoteScrollPositions()).toEqual([]);
    localStorage.setItem(NOTE_SCROLL_POSITIONS_KEY, JSON.stringify([
      null,
      { noteKey: "", scrollTop: 200, savedAt: 1 },
      { noteKey: "a", scrollTop: "12", savedAt: 1 },
      { noteKey: "b", scrollTop: 1, savedAt: 1 },
      { noteKey: "c", scrollTop: 120, savedAt: "now" },
      { noteKey: "d", scrollTop: 120, savedAt: 1 },
    ]));
    expect(readNoteScrollPositions()).toEqual([{ noteKey: "d", scrollTop: 120, savedAt: 1 }]);
  });

  it("keeps working when storage is unavailable", () => {
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => { throw new Error("blocked"); });
    expect(() => saveNoteScrollPosition("note-1", 500)).not.toThrow();
    expect(() => forgetNoteScrollPosition("note-1")).not.toThrow();
  });
});
