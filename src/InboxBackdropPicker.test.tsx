import { cleanup, fireEvent, render } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { inboxScene, InboxVista } from "./InboxVista";
import {
  INBOX_BACKDROP_BY_ACCOUNT_KEY,
  INBOX_BACKDROP_SCENE_LABELS,
  InboxBackdropPicker,
  useInboxBackdropScene,
} from "./InboxBackdropPicker";

afterEach(() => {
  cleanup();
  localStorage.removeItem(INBOX_BACKDROP_BY_ACCOUNT_KEY);
});

const FIRST = "first@example.com";
const SECOND = "second@example.com";

/** The picker and vista wired the way MailWorkspace wires them. */
function Harness({ accounts, active }: { accounts: string[]; active: string | null }) {
  const { scene, selectScene } = useInboxBackdropScene(accounts, active);
  return (
    <>
      <InboxVista scene={scene} />
      <InboxBackdropPicker scene={scene} onSelect={selectScene} />
    </>
  );
}

function checkedLabel() {
  const checked = document.querySelector('[role="radio"][aria-checked="true"]');
  return checked?.getAttribute("aria-label");
}

function sceneDetail(container: HTMLElement) {
  return container.querySelector("[data-detail]")?.getAttribute("data-detail");
}

function automaticLabel(accounts: string[], active: string | null) {
  return INBOX_BACKDROP_SCENE_LABELS[inboxScene(accounts, active)];
}

function otherThan(...excluded: number[]) {
  return INBOX_BACKDROP_SCENE_LABELS.findIndex((_, index) => !excluded.includes(index));
}

it("renders ten labelled radios in scene order with one tab stop outside the vista", () => {
  const { container } = render(<Harness accounts={[FIRST]} active={FIRST} />);
  const group = container.querySelector(".inbox-backdrop-picker");
  expect(group).toHaveAttribute("role", "radiogroup");
  expect(group).toHaveAccessibleName("Inbox zero backdrop");
  const radios = [...container.querySelectorAll('[role="radio"]')];
  expect(radios.map((radio) => radio.getAttribute("aria-label"))).toEqual([...INBOX_BACKDROP_SCENE_LABELS]);
  expect(radios.map((radio) => radio.getAttribute("title"))).toEqual([...INBOX_BACKDROP_SCENE_LABELS]);
  expect(radios.every((radio) => radio.classList.contains("inbox-backdrop-dot"))).toBe(true);
  expect(radios.filter((radio) => radio.getAttribute("tabindex") === "0")).toHaveLength(1);
  expect(radios.find((radio) => radio.getAttribute("tabindex") === "0"))
    .toHaveAttribute("aria-label", automaticLabel([FIRST], FIRST));
  // The picker is a sibling of the aria-hidden vista, never inside it.
  expect(container.querySelector(".inbox-vista .inbox-backdrop-picker")).toBeNull();
  expect(container.querySelector(".inbox-vista")).toHaveAttribute("aria-hidden", "true");
});

it("uses the automatic scene when nothing is stored", () => {
  const { container } = render(<Harness accounts={[FIRST, SECOND]} active={SECOND} />);
  expect(container.querySelector("svg")).toHaveAttribute("data-scene", String(inboxScene([FIRST, SECOND], SECOND)));
  expect(checkedLabel()).toBe(automaticLabel([FIRST, SECOND], SECOND));
});

it("switches the backdrop on click and persists it across a remount", () => {
  const accounts = [FIRST];
  const automatic = inboxScene(accounts, FIRST);
  const target = otherThan(automatic);
  const first = render(<Harness accounts={accounts} active={FIRST} />);
  fireEvent.click(first.container.querySelectorAll('[role="radio"]')[target]);
  expect(checkedLabel()).toBe(INBOX_BACKDROP_SCENE_LABELS[target]);
  expect(first.container.querySelector("svg")).toHaveAttribute("data-scene", String(target));
  expect(JSON.parse(localStorage.getItem(INBOX_BACKDROP_BY_ACCOUNT_KEY)!)).toEqual({ [FIRST]: target });
  first.unmount();

  const second = render(<Harness accounts={accounts} active={FIRST} />);
  expect(checkedLabel()).toBe(INBOX_BACKDROP_SCENE_LABELS[target]);
  expect(second.container.querySelector("svg")).toHaveAttribute("data-scene", String(target));
});

it("keeps each account's choice separate and never leaks across account changes", () => {
  const accounts = [FIRST, SECOND];
  const automaticFirst = inboxScene(accounts, FIRST);
  const automaticSecond = inboxScene(accounts, SECOND);
  const firstChoice = otherThan(automaticFirst, automaticSecond);
  const secondChoice = otherThan(automaticFirst, automaticSecond, firstChoice);
  const { container, rerender } = render(<Harness accounts={accounts} active={FIRST} />);
  fireEvent.click(container.querySelectorAll('[role="radio"]')[firstChoice]);

  rerender(<Harness accounts={accounts} active={SECOND} />);
  expect(checkedLabel()).toBe(INBOX_BACKDROP_SCENE_LABELS[automaticSecond]);
  fireEvent.click(container.querySelectorAll('[role="radio"]')[secondChoice]);
  expect(JSON.parse(localStorage.getItem(INBOX_BACKDROP_BY_ACCOUNT_KEY)!)).toEqual({
    [FIRST]: firstChoice,
    [SECOND]: secondChoice,
  });

  rerender(<Harness accounts={accounts} active={FIRST} />);
  expect(checkedLabel()).toBe(INBOX_BACKDROP_SCENE_LABELS[firstChoice]);
  expect(sceneDetail(container)).toBe(["alpine-peaks", "lighthouse", "desert-mesa", "pine-forest", "lake-canoe", "prairie-barn", "canyon-river", "snowy-village", "vineyard-hills", "waterfall"][firstChoice]);
});

it("keeps the combined All Accounts choice independent of each account", () => {
  const accounts = [FIRST, SECOND];
  const automaticFirst = inboxScene(accounts, FIRST);
  const combinedChoice = otherThan(0, automaticFirst);
  const { container, rerender } = render(<Harness accounts={accounts} active={null} />);
  expect(checkedLabel()).toBe(INBOX_BACKDROP_SCENE_LABELS[0]);
  fireEvent.click(container.querySelectorAll('[role="radio"]')[combinedChoice]);

  rerender(<Harness accounts={accounts} active={FIRST} />);
  expect(checkedLabel()).toBe(INBOX_BACKDROP_SCENE_LABELS[automaticFirst]);

  rerender(<Harness accounts={accounts} active={null} />);
  expect(checkedLabel()).toBe(INBOX_BACKDROP_SCENE_LABELS[combinedChoice]);
});

it("shares the sole account's choice between its own view and All Accounts", () => {
  const accounts = [FIRST];
  const automatic = inboxScene(accounts, FIRST);
  const choice = otherThan(automatic);
  const { container, rerender } = render(<Harness accounts={accounts} active={null} />);
  fireEvent.click(container.querySelectorAll('[role="radio"]')[choice]);

  rerender(<Harness accounts={accounts} active={FIRST} />);
  expect(checkedLabel()).toBe(INBOX_BACKDROP_SCENE_LABELS[choice]);
  expect(JSON.parse(localStorage.getItem(INBOX_BACKDROP_BY_ACCOUNT_KEY)!)).toEqual({ [FIRST]: choice });
});

it("falls back to the automatic scene for unset or invalid stored choices", () => {
  const accounts = [FIRST, SECOND];
  const invalid = [
    "{not json",
    "[]",
    "42",
    "\"lighthouse\"",
    "null",
    JSON.stringify({ [FIRST]: 10 }),
    JSON.stringify({ [FIRST]: -1 }),
    JSON.stringify({ [FIRST]: 1.5 }),
    JSON.stringify({ [FIRST]: "2" }),
    JSON.stringify({ [FIRST]: null }),
    JSON.stringify({ [FIRST]: true }),
  ];
  for (const raw of invalid) {
    localStorage.setItem(INBOX_BACKDROP_BY_ACCOUNT_KEY, raw);
    const { unmount } = render(<Harness accounts={accounts} active={FIRST} />);
    expect(checkedLabel(), raw).toBe(INBOX_BACKDROP_SCENE_LABELS[inboxScene(accounts, FIRST)]);
    unmount();
  }
  // An invalid entry for another account does not discard a valid choice.
  localStorage.setItem(INBOX_BACKDROP_BY_ACCOUNT_KEY, JSON.stringify({ [FIRST]: 3, [SECOND]: 99 }));
  render(<Harness accounts={accounts} active={FIRST} />);
  expect(checkedLabel()).toBe(INBOX_BACKDROP_SCENE_LABELS[3]);
});

it("moves selection and focus with arrow keys, wrapping at both ends", () => {
  const accounts = [FIRST];
  const { container } = render(<Harness accounts={accounts} active={FIRST} />);
  const radios = [...container.querySelectorAll<HTMLButtonElement>('[role="radio"]')];
  const checkedIndex = () => radios.findIndex((radio) => radio.getAttribute("aria-checked") === "true");

  radios[checkedIndex()].focus();
  fireEvent.keyDown(document.activeElement!, { key: "ArrowRight" });
  expect(checkedIndex()).toBe((inboxScene(accounts, FIRST) + 1) % 10);
  expect(document.activeElement).toBe(radios[checkedIndex()]);
  expect(radios[checkedIndex()].tabIndex).toBe(0);

  fireEvent.keyDown(document.activeElement!, { key: "ArrowDown" });
  expect(document.activeElement).toBe(radios[checkedIndex()]);
  const afterDown = checkedIndex();

  fireEvent.keyDown(document.activeElement!, { key: "ArrowLeft" });
  expect(checkedIndex()).toBe((afterDown - 1 + 10) % 10);
  fireEvent.keyDown(document.activeElement!, { key: "ArrowUp" });
  expect(checkedIndex()).toBe((afterDown - 2 + 10) % 10);
  expect(document.activeElement).toBe(radios[checkedIndex()]);

  // Wrap from the first dot backwards and the last dot forwards.
  fireEvent.click(radios[0]);
  radios[0].focus();
  fireEvent.keyDown(radios[0], { key: "ArrowLeft" });
  expect(checkedIndex()).toBe(9);
  expect(document.activeElement).toBe(radios[9]);
  fireEvent.keyDown(radios[9], { key: "ArrowRight" });
  expect(checkedIndex()).toBe(0);
  expect(document.activeElement).toBe(radios[0]);
});

it("keeps handled arrow keys from reaching mail shortcuts and ignores modified arrows", () => {
  const { container } = render(<Harness accounts={[FIRST]} active={FIRST} />);
  const radios = [...container.querySelectorAll<HTMLButtonElement>('[role="radio"]')];
  const onWindowKeyDown = vi.fn();
  window.addEventListener("keydown", onWindowKeyDown);
  try {
    radios[0].focus();
    fireEvent.click(radios[0]);
    expect(fireEvent.keyDown(radios[0], { key: "ArrowRight" })).toBe(false);
    expect(onWindowKeyDown).not.toHaveBeenCalled();
    expect(checkedLabel()).toBe(INBOX_BACKDROP_SCENE_LABELS[1]);

    fireEvent.keyDown(radios[1], { key: "ArrowRight", metaKey: true });
    expect(checkedLabel()).toBe(INBOX_BACKDROP_SCENE_LABELS[1]);
    fireEvent.keyDown(radios[1], { key: "j" });
    expect(checkedLabel()).toBe(INBOX_BACKDROP_SCENE_LABELS[1]);
  } finally {
    window.removeEventListener("keydown", onWindowKeyDown);
  }
});
