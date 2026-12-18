import type { InteractionScope } from "./commands";

/** Fallback for input outside an element with its own shortcut scope. */
export function resolveInteractionScope({
  composing,
  paletteOpen,
  modals,
}: {
  composing: boolean;
  paletteOpen: boolean;
  modals: Record<string, boolean>;
}): InteractionScope {
  if (composing) return "compose";
  if (paletteOpen) return "palette";
  if (Object.values(modals).some(Boolean)) return "modal";
  return "read";
}
