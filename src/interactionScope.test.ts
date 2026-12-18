import { describe, expect, it } from "vitest";
import { resolveInteractionScope } from "./interactionScope";

describe("resolveInteractionScope", () => {
  it.each([
    { composing: true, paletteOpen: true, modal: true, expected: "compose" },
    { composing: false, paletteOpen: true, modal: true, expected: "palette" },
    { composing: false, paletteOpen: false, modal: true, expected: "modal" },
    { composing: false, paletteOpen: false, modal: false, expected: "read" },
  ])("uses $expected scope when compose is $composing, palette is $paletteOpen and a modal is $modal", ({ composing, paletteOpen, modal, expected }) => {
    expect(resolveInteractionScope({ composing, paletteOpen, modals: { settings: false, taskEditor: modal } })).toBe(expected);
  });
});
