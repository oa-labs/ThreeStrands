import { getStorageItem, setStorageItem } from "./clientStorage";

export type Theme = "light" | "dark" | "system";
export type EffectiveTheme = "light" | "dark";
const storageKey = "threestrands.theme";

function systemTheme(): EffectiveTheme {
  return window.matchMedia?.("(prefers-color-scheme: light)").matches ? "light" : "dark";
}

export function effectiveTheme(theme: Theme): EffectiveTheme {
  return theme === "system" ? systemTheme() : theme;
}

export function readTheme(): Theme {
  try {
    const saved = getStorageItem(storageKey);
    if (saved === "light" || saved === "dark" || saved === "system") return saved;
  } catch {
    // A blocked storage backend should not prevent the app from opening.
  }
  return "system";
}

export function applyTheme(theme: Theme) {
  document.documentElement.dataset.theme = effectiveTheme(theme);
}

export function saveTheme(theme: Theme) {
  applyTheme(theme);
  try {
    setStorageItem(storageKey, theme);
  } catch {
    // The toggle still works for this session when storage is unavailable.
  }
}
