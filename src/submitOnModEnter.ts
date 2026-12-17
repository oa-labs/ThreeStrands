/**
 * Mod+Enter submits the form the keydown belongs to. Shift and Alt are
 * ignored, matching the inline handlers this replaces; forms that save
 * directly instead of submitting keep their own handler.
 */
export function submitOnModEnter(event: {
  key: string;
  metaKey: boolean;
  ctrlKey: boolean;
  preventDefault(): void;
  currentTarget: { requestSubmit(): void };
}): void {
  if ((event.metaKey || event.ctrlKey) && event.key === "Enter") {
    event.preventDefault();
    event.currentTarget.requestSubmit();
  }
}
