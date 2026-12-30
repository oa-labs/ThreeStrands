import { useRef, useState, type KeyboardEvent } from "react";
import { INBOX_BACKDROP_OPTIONS as scenes } from "./InboxLandscape";
import { inboxScene, InboxVista } from "./InboxVista";
import { readLocalStorage, writeLocalStorage } from "./useLocalStorageState";

// Like the header backdrop, the choice is local to this device.
export const INBOX_BACKDROP_BY_ACCOUNT_KEY = "threestrands.inboxBackdropByAccount";

function readChoices() {
  return readLocalStorage(INBOX_BACKDROP_BY_ACCOUNT_KEY, raw => {
    const choices = new Map<string, number>();
    const data: unknown = raw && JSON.parse(raw);
    if (data && typeof data === "object" && !Array.isArray(data)) {
      for (const [scope, id] of Object.entries(data)) {
        if (scenes.some(option => option.scene === id)) choices.set(scope, id);
      }
    }
    return choices;
  }, new Map<string, number>());
}

/** Mount the preference and controls only while Inbox Zero is showing. */
export function InboxBackdropPicker({ accounts, active }: { accounts: string[]; active: string | null }) {
  const [choices, setChoices] = useState(readChoices);
  const buttons = useRef<Array<HTMLButtonElement | null>>([]);
  // With just one account both views represent the same inbox.
  const onlyAccount = accounts[0];
  const scope = active ?? (accounts.length === 1 && onlyAccount !== undefined ? onlyAccount : "all");
  const scene = choices.get(scope) ?? scenes[inboxScene(accounts, active)]?.scene ?? scenes[0]?.scene ?? 0;

  function select(index: number) {
    const option = scenes[index];
    if (!option) return;
    const next = new Map(choices).set(scope, option.scene);
    writeLocalStorage(INBOX_BACKDROP_BY_ACCOUNT_KEY, JSON.stringify(Object.fromEntries(next)));
    setChoices(next);
    buttons.current[index]?.focus();
  }

  function onKeyDown(event: KeyboardEvent<HTMLButtonElement>, index: number) {
    if (event.metaKey || event.ctrlKey || event.altKey || event.shiftKey) return;
    const delta = event.key === "ArrowRight" || event.key === "ArrowDown" ? 1
      : event.key === "ArrowLeft" || event.key === "ArrowUp" ? -1 : 0;
    if (!delta) return;
    event.preventDefault();
    event.stopPropagation();
    select((index + delta + scenes.length) % scenes.length);
  }

  return <>
    <InboxVista scene={scene} />
    <div className="inbox-backdrop-picker" role="radiogroup" aria-label="Inbox zero backdrop">
      {scenes.map(({ label, scene: id }, index) => (
        <button
          key={label}
          className="inbox-backdrop-dot"
          ref={button => { buttons.current[index] = button; }}
          type="button"
          role="radio"
          aria-checked={id === scene}
          aria-label={label}
          title={label}
          tabIndex={id === scene ? 0 : -1}
          onClick={() => select(index)}
          onKeyDown={event => onKeyDown(event, index)}
        />
      ))}
    </div>
  </>;
}
