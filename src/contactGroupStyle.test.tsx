import { useState } from "react";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { CALENDAR_COLORS } from "./calendarColors";
import contactGroupStyles from "./contactGroupStyles.json";
import {
  GROUP_ICONS,
  GroupAvatar,
  GroupIcon,
  GroupStylePicker,
  groupColorHex,
  normalizeGroupColor,
  normalizeGroupIcon,
} from "./contactGroupStyle";

afterEach(cleanup);

describe("contact group style vocabulary", () => {
  it("has a component for every icon id and no extras", () => {
    expect(Object.keys(GROUP_ICONS).sort()).toEqual(contactGroupStyles.icons.map((icon) => icon.id).sort());
  });

  it("uses exactly the calendar palette for colors, in both directions", () => {
    expect([...contactGroupStyles.colors].sort()).toEqual(CALENDAR_COLORS.map((color) => color.id).sort());
  });

  it("resolves only palette hex values and known ids", () => {
    expect(groupColorHex("teal")).toBe("#1f9a8f");
    expect(groupColorHex(null)).toBeUndefined();
    expect(groupColorHex("")).toBeUndefined();
    expect(groupColorHex("not-a-color")).toBeUndefined();
    expect(groupColorHex("red; background: url(evil)")).toBeUndefined();
    expect(normalizeGroupColor("teal")).toBe("teal");
    expect(normalizeGroupColor("not-a-color")).toBeNull();
    expect(normalizeGroupColor(undefined)).toBeNull();
    expect(normalizeGroupIcon("briefcase")).toBe("briefcase");
    expect(normalizeGroupIcon("users")).toBeNull();
    expect(normalizeGroupIcon("not-an-icon")).toBeNull();
    expect(normalizeGroupIcon("constructor")).toBeNull();
    expect(normalizeGroupIcon("toString")).toBeNull();
    expect(normalizeGroupIcon(null)).toBeNull();
  });
});

describe("group avatar and icon rendering", () => {
  it("renders the chosen icon tinted with its palette color", () => {
    const { container } = render(<GroupAvatar color="teal" icon="briefcase" large />);
    const avatar = container.querySelector(".contact-group-avatar.large") as HTMLElement | null;
    expect(avatar?.querySelector("svg.lucide-briefcase")).not.toBeNull();
    expect(avatar?.style.getPropertyValue("--group-color")).toBe("#1f9a8f");
    expect(avatar?.classList.contains("group-avatar-colored")).toBe(true);
  });

  it("renders the people icon and no color for null or unknown ids", () => {
    const { container, rerender } = render(<GroupAvatar color={null} icon={null} />);
    let avatar = container.querySelector(".contact-group-avatar.small") as HTMLElement | null;
    expect(avatar?.querySelector("svg.lucide-users")).not.toBeNull();
    expect(avatar?.style.getPropertyValue("--group-color")).toBe("");
    expect(avatar?.classList.contains("group-avatar-colored")).toBe(false);

    rerender(<GroupAvatar color="from-a-newer-build" icon="also-new" />);
    avatar = container.querySelector(".contact-group-avatar.small") as HTMLElement | null;
    expect(avatar?.querySelector("svg.lucide-users")).not.toBeNull();
    expect(avatar?.style.getPropertyValue("--group-color")).toBe("");
  });

  it("tints the inline group icon used in compose suggestions", () => {
    const { container, rerender } = render(<GroupIcon color="teal" icon="briefcase" />);
    expect(container.querySelector("svg.lucide-briefcase")).not.toBeNull();
    expect((container.querySelector(".group-icon") as HTMLElement | null)?.style.color).not.toBe("");

    rerender(<GroupIcon color={null} icon={null} />);
    expect(container.querySelector("svg.lucide-users")).not.toBeNull();
    expect((container.querySelector(".group-icon") as HTMLElement | null)?.style.color).toBe("");
  });
});

function PickerHarness() {
  const [color, setColor] = useState<string | null>(null);
  const [icon, setIcon] = useState<string | null>(null);
  return <>
    <GroupStylePicker color={color} icon={icon} onColorChange={setColor} onIconChange={setIcon} />
    <output>{`color=${color ?? "null"} icon=${icon ?? "null"}`}</output>
  </>;
}

describe("group style pickers", () => {
  it("selects a color and an icon by click, with Default first in each group", () => {
    render(<PickerHarness />);
    const colors = within(screen.getByRole("radiogroup", { name: "Color" }));
    const icons = within(screen.getByRole("radiogroup", { name: "Icon" }));
    expect(colors.getAllByRole("radio")[0]).toHaveAccessibleName("Default");
    expect(icons.getAllByRole("radio")[0]).toHaveAccessibleName("Default");
    expect(colors.getByRole("radio", { name: "Default" })).toHaveAttribute("aria-checked", "true");
    expect(colors.getByRole("radio", { name: "Default" })).toHaveAttribute("tabIndex", "0");
    expect(colors.getByRole("radio", { name: "Teal" })).toHaveAttribute("tabIndex", "-1");

    fireEvent.click(colors.getByRole("radio", { name: "Teal" }));
    fireEvent.click(icons.getByRole("radio", { name: "Briefcase" }));
    expect(colors.getByRole("radio", { name: "Teal" })).toHaveAttribute("aria-checked", "true");
    expect(icons.getByRole("radio", { name: "Briefcase" })).toHaveAttribute("aria-checked", "true");
    expect(screen.getByRole("status")).toHaveTextContent("color=teal icon=briefcase");

    fireEvent.click(colors.getByRole("radio", { name: "Default" }));
    expect(screen.getByRole("status")).toHaveTextContent("color=null icon=briefcase");
  });

  it("moves selection and focus with the arrow keys, wrapping at both ends", () => {
    render(<PickerHarness />);
    const colors = within(screen.getByRole("radiogroup", { name: "Color" }));
    const first = colors.getByRole("radio", { name: "Default" });
    first.focus();

    fireEvent.keyDown(first, { key: "ArrowRight" });
    expect(colors.getByRole("radio", { name: "Red" })).toHaveAttribute("aria-checked", "true");
    expect(colors.getByRole("radio", { name: "Red" })).toHaveFocus();

    fireEvent.keyDown(colors.getByRole("radio", { name: "Red" }), { key: "ArrowDown" });
    expect(colors.getByRole("radio", { name: "Coral" })).toHaveAttribute("aria-checked", "true");

    // Backwards from the first option wraps to the last color.
    fireEvent.keyDown(colors.getByRole("radio", { name: "Coral" }), { key: "ArrowLeft" });
    fireEvent.keyDown(colors.getByRole("radio", { name: "Red" }), { key: "ArrowLeft" });
    expect(colors.getByRole("radio", { name: "Default" })).toHaveAttribute("aria-checked", "true");
    fireEvent.keyDown(colors.getByRole("radio", { name: "Default" }), { key: "ArrowUp" });
    expect(colors.getByRole("radio", { name: "Gray" })).toHaveAttribute("aria-checked", "true");
    expect(colors.getByRole("radio", { name: "Gray" })).toHaveFocus();
    expect(screen.getByRole("status")).toHaveTextContent("color=gray");
  });

  it("moves icon selection with the arrow keys", () => {
    render(<PickerHarness />);
    const icons = within(screen.getByRole("radiogroup", { name: "Icon" }));
    const briefcase = icons.getByRole("radio", { name: "Briefcase" });
    briefcase.focus();
    fireEvent.keyDown(briefcase, { key: "ArrowRight" });
    expect(icons.getByRole("radio", { name: "Office" })).toHaveAttribute("aria-checked", "true");
    expect(icons.getByRole("radio", { name: "Office" })).toHaveFocus();
    expect(screen.getByRole("status")).toHaveTextContent("icon=building");
  });
});
