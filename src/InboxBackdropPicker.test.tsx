import { cleanup, fireEvent, render } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { INBOX_BACKDROP_SCENE_LABELS } from "./InboxLandscape";
import { inboxScene } from "./InboxVista";
import {
  INBOX_BACKDROP_BY_ACCOUNT_KEY,
  InboxBackdropPicker,
} from "./InboxBackdropPicker";

afterEach(() => {
  cleanup();
  localStorage.removeItem(INBOX_BACKDROP_BY_ACCOUNT_KEY);
});

const FIRST = "first@example.com";
const SECOND = "second@example.com";

function at<T>(items: ArrayLike<T>, index: number): T {
  const item = items[index];
  if (item === undefined) throw new Error(`expected item at index ${index}`);
  return item;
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

it("renders eight labelled radios in scene order with one tab stop outside the vista", () => {
  const { container } = render(<InboxBackdropPicker accounts={[FIRST]} active={FIRST} />);
  const group = container.querySelector(".inbox-backdrop-picker");
  expect(group).toHaveAttribute("role", "radiogroup");
  expect(group).toHaveAccessibleName("Inbox zero backdrop");
  const radios = [...container.querySelectorAll('[role="radio"]')];
  expect(radios).toHaveLength(8);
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
  const { container } = render(<InboxBackdropPicker accounts={[FIRST, SECOND]} active={SECOND} />);
  expect(container.querySelector("svg")).toHaveAttribute("data-scene", String([0, 1, 2, 3, 4, 5, 7, 8][inboxScene([FIRST, SECOND], SECOND)]));
  expect(checkedLabel()).toBe(automaticLabel([FIRST, SECOND], SECOND));
});

it("switches the backdrop on click and persists it across a remount", () => {
  const accounts = [FIRST];
  const automatic = inboxScene(accounts, FIRST);
  const target = otherThan(automatic);
  const first = render(<InboxBackdropPicker accounts={accounts} active={FIRST} />);
  fireEvent.click(at(first.container.querySelectorAll('[role="radio"]'), target));
  expect(checkedLabel()).toBe(INBOX_BACKDROP_SCENE_LABELS[target]);
  expect(first.container.querySelector("svg")).toHaveAttribute("data-scene", String(target));
  expect(JSON.parse(localStorage.getItem(INBOX_BACKDROP_BY_ACCOUNT_KEY)!)).toEqual({ [FIRST]: target });
  first.unmount();

  const second = render(<InboxBackdropPicker accounts={accounts} active={FIRST} />);
  expect(checkedLabel()).toBe(INBOX_BACKDROP_SCENE_LABELS[target]);
  expect(second.container.querySelector("svg")).toHaveAttribute("data-scene", String(target));
});

it("keeps each account's choice separate and never leaks across account changes", () => {
  const accounts = [FIRST, SECOND];
  const automaticFirst = inboxScene(accounts, FIRST);
  const automaticSecond = inboxScene(accounts, SECOND);
  const firstChoice = otherThan(automaticFirst, automaticSecond);
  const secondChoice = otherThan(automaticFirst, automaticSecond, firstChoice);
  const { container, rerender } = render(<InboxBackdropPicker accounts={accounts} active={FIRST} />);
  fireEvent.click(at(container.querySelectorAll('[role="radio"]'), firstChoice));

  rerender(<InboxBackdropPicker accounts={accounts} active={SECOND} />);
  expect(checkedLabel()).toBe(INBOX_BACKDROP_SCENE_LABELS[automaticSecond]);
  fireEvent.click(at(container.querySelectorAll('[role="radio"]'), secondChoice));
  expect(JSON.parse(localStorage.getItem(INBOX_BACKDROP_BY_ACCOUNT_KEY)!)).toEqual({
    [FIRST]: firstChoice,
    [SECOND]: secondChoice,
  });

  rerender(<InboxBackdropPicker accounts={accounts} active={FIRST} />);
  expect(checkedLabel()).toBe(INBOX_BACKDROP_SCENE_LABELS[firstChoice]);
  expect(sceneDetail(container)).toBe(["alpine-peaks", "lighthouse", "desert-mesa", "pine-forest", "lake-canoe", "prairie-barn", "snowy-village", "vineyard-hills"][firstChoice]);
});

it("keeps the combined All Accounts choice independent of each account", () => {
  const accounts = [FIRST, SECOND];
  const automaticFirst = inboxScene(accounts, FIRST);
  const combinedChoice = otherThan(0, automaticFirst);
  const { container, rerender } = render(<InboxBackdropPicker accounts={accounts} active={null} />);
  expect(checkedLabel()).toBe(INBOX_BACKDROP_SCENE_LABELS[0]);
  fireEvent.click(at(container.querySelectorAll('[role="radio"]'), combinedChoice));

  rerender(<InboxBackdropPicker accounts={accounts} active={FIRST} />);
  expect(checkedLabel()).toBe(INBOX_BACKDROP_SCENE_LABELS[automaticFirst]);

  rerender(<InboxBackdropPicker accounts={accounts} active={null} />);
  expect(checkedLabel()).toBe(INBOX_BACKDROP_SCENE_LABELS[combinedChoice]);
});

it("shares the sole account's choice between its own view and All Accounts", () => {
  const accounts = [FIRST];
  const automatic = inboxScene(accounts, FIRST);
  const choice = otherThan(automatic);
  const { container, rerender } = render(<InboxBackdropPicker accounts={accounts} active={null} />);
  fireEvent.click(at(container.querySelectorAll('[role="radio"]'), choice));

  rerender(<InboxBackdropPicker accounts={accounts} active={FIRST} />);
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
    JSON.stringify({ [FIRST]: 6 }),
    JSON.stringify({ [FIRST]: 9 }),
    JSON.stringify({ [FIRST]: 10 }),
    JSON.stringify({ [FIRST]: -1 }),
    JSON.stringify({ [FIRST]: 1.5 }),
    JSON.stringify({ [FIRST]: "2" }),
    JSON.stringify({ [FIRST]: null }),
    JSON.stringify({ [FIRST]: true }),
  ];
  for (const raw of invalid) {
    localStorage.setItem(INBOX_BACKDROP_BY_ACCOUNT_KEY, raw);
    const { unmount } = render(<InboxBackdropPicker accounts={accounts} active={FIRST} />);
    expect(checkedLabel(), raw).toBe(INBOX_BACKDROP_SCENE_LABELS[inboxScene(accounts, FIRST)]);
    unmount();
  }
  // An invalid entry for another account does not discard a valid choice.
  localStorage.setItem(INBOX_BACKDROP_BY_ACCOUNT_KEY, JSON.stringify({ [FIRST]: 3, [SECOND]: 99 }));
  render(<InboxBackdropPicker accounts={accounts} active={FIRST} />);
  expect(checkedLabel()).toBe(INBOX_BACKDROP_SCENE_LABELS[3]);
});

it.each([[7, "snowy-village"], [8, "vineyard-hills"]] as const)("keeps stored scene %i across the shorter picker", (id, detail) => {
  localStorage.setItem(INBOX_BACKDROP_BY_ACCOUNT_KEY, JSON.stringify({ [FIRST]: id }));
  const { container } = render(<InboxBackdropPicker accounts={[FIRST]} active={FIRST} />);
  expect(sceneDetail(container)).toBe(detail);
  const radio = at(container.querySelectorAll('[role="radio"]'), id - 1);
  expect(radio).toHaveAttribute("aria-checked", "true");
  fireEvent.click(radio);
  expect(JSON.parse(localStorage.getItem(INBOX_BACKDROP_BY_ACCOUNT_KEY)!)[FIRST]).toBe(id);
});

it("moves selection and focus with arrow keys, wrapping at both ends", () => {
  const accounts = [FIRST];
  const { container } = render(<InboxBackdropPicker accounts={accounts} active={FIRST} />);
  const radios = [...container.querySelectorAll<HTMLButtonElement>('[role="radio"]')];
  const checkedIndex = () => radios.findIndex((radio) => radio.getAttribute("aria-checked") === "true");

  at(radios, checkedIndex()).focus();
  fireEvent.keyDown(document.activeElement!, { key: "ArrowRight" });
  expect(checkedIndex()).toBe((inboxScene(accounts, FIRST) + 1) % 8);
  expect(document.activeElement).toBe(at(radios, checkedIndex()));
  expect(at(radios, checkedIndex()).tabIndex).toBe(0);

  fireEvent.keyDown(document.activeElement!, { key: "ArrowDown" });
  expect(checkedIndex()).toBe((inboxScene(accounts, FIRST) + 2) % 8);
  expect(at(radios, checkedIndex()).tabIndex).toBe(0);
  expect(document.activeElement).toBe(at(radios, checkedIndex()));
  const afterDown = checkedIndex();

  fireEvent.keyDown(document.activeElement!, { key: "ArrowLeft" });
  expect(checkedIndex()).toBe((afterDown - 1 + 8) % 8);
  fireEvent.keyDown(document.activeElement!, { key: "ArrowUp" });
  expect(checkedIndex()).toBe((afterDown - 2 + 8) % 8);
  expect(document.activeElement).toBe(at(radios, checkedIndex()));

  // Wrap from the first dot backwards and the last dot forwards.
  fireEvent.click(at(radios, 0));
  at(radios, 0).focus();
  fireEvent.keyDown(at(radios, 0), { key: "ArrowLeft" });
  expect(checkedIndex()).toBe(7);
  expect(document.activeElement).toBe(at(radios, 7));
  fireEvent.keyDown(at(radios, 7), { key: "ArrowRight" });
  expect(checkedIndex()).toBe(0);
  expect(document.activeElement).toBe(at(radios, 0));
});

it("keeps handled arrow keys from reaching mail shortcuts and ignores modified arrows", () => {
  const { container } = render(<InboxBackdropPicker accounts={[FIRST]} active={FIRST} />);
  const radios = [...container.querySelectorAll<HTMLButtonElement>('[role="radio"]')];
  const onWindowKeyDown = vi.fn();
  window.addEventListener("keydown", onWindowKeyDown);
  try {
    at(radios, 0).focus();
    fireEvent.click(at(radios, 0));
    expect(fireEvent.keyDown(at(radios, 0), { key: "ArrowRight" })).toBe(false);
    expect(onWindowKeyDown).not.toHaveBeenCalled();
    expect(checkedLabel()).toBe(INBOX_BACKDROP_SCENE_LABELS[1]);

    fireEvent.keyDown(at(radios, 1), { key: "ArrowRight", metaKey: true });
    expect(checkedLabel()).toBe(INBOX_BACKDROP_SCENE_LABELS[1]);
    fireEvent.keyDown(at(radios, 1), { key: "j" });
    expect(checkedLabel()).toBe(INBOX_BACKDROP_SCENE_LABELS[1]);
  } finally {
    window.removeEventListener("keydown", onWindowKeyDown);
  }
});
