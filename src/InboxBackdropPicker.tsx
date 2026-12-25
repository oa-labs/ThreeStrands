import { useCallback, useRef, useState, type KeyboardEvent } from "react";
import { getStorageItem, setStorageItem } from "./clientStorage";
import { inboxScene } from "./InboxVista";

/**
 * Device-local Inbox Zero backdrop choice, scoped per account like the saved
 * mailbox in settings.ts. It is deliberately not part of the settings export
 * or sync: a backdrop is this device's decoration, not a preference.
 */
export const INBOX_BACKDROP_BY_ACCOUNT_KEY = "threestrands.inboxBackdropByAccount";

/** Scene names in the order `InboxLandscape` draws them (scene indexes 0-9). */
export const INBOX_BACKDROP_SCENE_LABELS: readonly string[] = [
  "Alpine Peaks",
  "Lighthouse",
  "Desert Mesa",
  "Pine Forest",
  "Lake & Canoe",
  "Prairie Barn",
  "Canyon River",
  "Snowy Village",
  "Vineyard Hills",
  "Waterfall",
];

const ALL_ACCOUNTS_SCOPE = "all";

/**
 * The scope a choice is stored under: the active account, or — with no active
 * account — the sole account when there is only one (so its view and All
 * Accounts share one choice), otherwise a combined scope of its own.
 */
export function inboxBackdropScope(accounts: string[], active: string | null): string {
  return active ?? (accounts.length === 1 ? accounts[0] : ALL_ACCOUNTS_SCOPE);
}

function validSceneIndex(value: unknown): number | undefined {
  return typeof value === "number" && Number.isInteger(value) && value >= 0 && value < INBOX_BACKDROP_SCENE_LABELS.length
    ? value
    : undefined;
}

function readBackdropChoices(): Record<string, number> {
  try {
    const parsed: unknown = JSON.parse(getStorageItem(INBOX_BACKDROP_BY_ACCOUNT_KEY) ?? "null");
    if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) return {};
    const choices: Record<string, number> = {};
    for (const [scope, scene] of Object.entries(parsed)) {
      const valid = validSceneIndex(scene);
      if (valid !== undefined) choices[scope] = valid;
    }
    return choices;
  } catch {
    // A blocked or corrupted storage backend should not prevent Mail opening.
    return {};
  }
}

/** The stored scene for `scope`, or undefined when unset or invalid. */
export function readInboxBackdropChoice(scope: string): number | undefined {
  return readBackdropChoices()[scope];
}

function writeInboxBackdropChoice(scope: string, scene: number): void {
  try {
    setStorageItem(
      INBOX_BACKDROP_BY_ACCOUNT_KEY,
      JSON.stringify({ ...readBackdropChoices(), [scope]: scene }),
    );
  } catch {
    // The choice still applies for this session when storage is unavailable.
  }
}

/**
 * The scene to show for the current account scope: the stored choice when
 * there is a valid one, otherwise the automatic `inboxScene`. State is keyed
 * by scope, so switching accounts re-reads storage instead of leaking the
 * previous account's choice.
 */
export function useInboxBackdropScene(accounts: string[], active: string | null) {
  const scope = inboxBackdropScope(accounts, active);
  const [state, setState] = useState(() => ({ scope, choice: readInboxBackdropChoice(scope) }));
  if (state.scope !== scope) {
    setState({ scope, choice: readInboxBackdropChoice(scope) });
  }
  const choice = state.scope === scope ? state.choice : readInboxBackdropChoice(scope);
  const selectScene = useCallback((scene: number) => {
    writeInboxBackdropChoice(scope, scene);
    setState({ scope, choice: scene });
  }, [scope]);
  return { scene: choice ?? inboxScene(accounts, active), selectScene };
}

/**
 * Ten-dot backdrop selector: a radiogroup with roving tabindex (one tab stop),
 * where arrow keys move selection and focus together, wrapping at both ends.
 * Handled arrows are consumed so they never reach the mail shortcuts.
 */
export function InboxBackdropPicker({ scene, onSelect }: { scene: number; onSelect(scene: number): void }) {
  const buttons = useRef<Array<HTMLButtonElement | null>>([]);
  const active = Number.isFinite(scene)
    ? ((Math.trunc(scene) % INBOX_BACKDROP_SCENE_LABELS.length) + INBOX_BACKDROP_SCENE_LABELS.length) % INBOX_BACKDROP_SCENE_LABELS.length
    : 0;

  const select = (index: number) => {
    onSelect(index);
    buttons.current[index]?.focus();
  };

  const onKeyDown = (index: number) => (event: KeyboardEvent<HTMLButtonElement>) => {
    if (event.metaKey || event.ctrlKey || event.altKey) return;
    const delta = event.key === "ArrowRight" || event.key === "ArrowDown" ? 1
      : event.key === "ArrowLeft" || event.key === "ArrowUp" ? -1
      : 0;
    if (delta === 0) return;
    event.preventDefault();
    event.stopPropagation();
    const next = (index + delta + INBOX_BACKDROP_SCENE_LABELS.length) % INBOX_BACKDROP_SCENE_LABELS.length;
    select(next);
  };

  return (
    <div className="inbox-backdrop-picker" role="radiogroup" aria-label="Inbox zero backdrop">
      {INBOX_BACKDROP_SCENE_LABELS.map((label, index) => (
        <button
          key={label}
          className="inbox-backdrop-dot"
          ref={(button) => { buttons.current[index] = button; }}
          type="button"
          role="radio"
          aria-checked={index === active}
          aria-label={label}
          title={label}
          tabIndex={index === active ? 0 : -1}
          onClick={() => { select(index); }}
          onKeyDown={onKeyDown(index)}
        />
      ))}
    </div>
  );
}
