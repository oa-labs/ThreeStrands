import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { AppearanceSettings } from "./AppearanceSettings";
import { Modal } from "./AppChrome";
import { useAppPreferences } from "./useAppPreferences";

vi.mock("./systemFonts", () => ({ listSystemFontFamilies: vi.fn().mockResolvedValue([]) }));

afterEach(() => { cleanup(); localStorage.clear(); });

function Appearance() {
  const preferences = useAppPreferences();
  return <AppearanceSettings
    theme={preferences.theme} onThemeChange={preferences.setTheme}
    accent={preferences.accent} onAccentChange={preferences.setAccent}
    fontScale={preferences.fontScale} onFontScaleChange={preferences.setFontScale}
    fontFamily={preferences.fontFamily} onFontFamilyChange={preferences.setFontFamily}
    emailZoom={preferences.emailZoom} onEmailZoomChange={preferences.setEmailZoom}
    emailMinimumFontSize={preferences.emailMinimumFontSize}
    onEmailMinimumFontSizeChange={preferences.setEmailMinimumFontSize}
    emailTextColors={preferences.emailTextColors}
    onEmailTextColorsChange={preferences.setEmailTextColors}
  />;
}

describe("appearance settings", () => {
  it("saves, restores, and resets email zoom independently with guidance for all reading controls", async () => {
    const { unmount } = render(<Appearance />);
    const zoom = screen.getByRole("slider", { name: "Email Zoom" });
    const reset = screen.getByRole("button", { name: "Reset Email Zoom" });
    expect(zoom).toHaveValue("100");
    expect(reset).toBeDisabled();
    expect(zoom).toHaveAccessibleDescription();
    expect(screen.getByRole("combobox", { name: "Minimum Email Font Size" })).toHaveAccessibleDescription();
    expect(screen.getByRole("slider", { name: "Font Size" })).toHaveAccessibleDescription();
    fireEvent.change(zoom, { target: { value: "125" } });
    expect(zoom).toHaveAttribute("aria-valuetext", "125%");
    expect(localStorage.getItem("threestrands.settings.emailZoom")).toBe("125");
    expect(screen.getByRole("slider", { name: "Font Size" })).toHaveValue("100");
    expect(screen.getByRole("combobox", { name: "Minimum Email Font Size" })).toHaveValue("0");
    await screen.findByRole("button", { name: "Default font: System Default" });
    unmount();
    render(<Appearance />);
    expect(screen.getByRole("slider", { name: "Email Zoom" })).toHaveValue("125");
    fireEvent.click(screen.getByRole("button", { name: "Reset Email Zoom" }));
    expect(localStorage.getItem("threestrands.settings.emailZoom")).toBe("100");
  });
  it("saves, restores, and disables the minimum email font size independently of app scale", async () => {
    const { unmount } = render(<Appearance />);
    const select = screen.getByRole("combobox", { name: "Minimum Email Font Size" });
    expect(select).toHaveValue("0");
    fireEvent.change(select, { target: { value: "18" } });
    expect(select).toHaveValue("18");
    expect(screen.getByRole("slider", { name: "Font Size" })).toHaveValue("100");
    expect(localStorage.getItem("threestrands.settings.emailMinimumFontSize")).toBe("18");
    // Wait for the installed font lookup before unmounting.
    await screen.findByRole("button", { name: "Default font: System Default" });
    unmount();
    render(<Appearance />);
    const restored = screen.getByRole("combobox", { name: "Minimum Email Font Size" });
    expect(restored).toHaveValue("18");
    fireEvent.change(restored, { target: { value: "0" } });
    expect(localStorage.getItem("threestrands.settings.emailMinimumFontSize")).toBe("0");
  });
  it("defaults email text colors to improved contrast and saves each mode on this device", async () => {
    const { unmount } = render(<Appearance />);
    const select = screen.getByRole("combobox", { name: "Email Text Colors" });
    expect(select).toHaveValue("contrast");
    expect(select).toHaveAccessibleDescription();
    expect(localStorage.getItem("threestrands.settings.emailTextColors")).toBeNull();
    fireEvent.change(select, { target: { value: "app" } });
    expect(select).toHaveValue("app");
    expect(localStorage.getItem("threestrands.settings.emailTextColors")).toBe("app");
    await screen.findByRole("button", { name: "Default font: System Default" });
    unmount();
    render(<Appearance />);
    const restored = screen.getByRole("combobox", { name: "Email Text Colors" });
    expect(restored).toHaveValue("app");
    fireEvent.change(restored, { target: { value: "sender" } });
    expect(localStorage.getItem("threestrands.settings.emailTextColors")).toBe("sender");
  });
  it("closes only the font picker on Escape inside Settings, then closes Settings on the next Escape", async () => {
    const onClose = vi.fn();
    render(<Modal title="Settings" onClose={onClose}><Appearance /></Modal>);
    const trigger = await screen.findByRole("button", { name: "Default font: System Default" });
    fireEvent.click(trigger);
    expect(screen.getByRole("dialog", { name: "Choose default font" })).toBeInTheDocument();
    const search = screen.getByRole("searchbox", { name: "Search Installed Fonts" });
    expect(search).toHaveFocus();

    fireEvent.keyDown(search, { key: "Escape" });
    expect(screen.queryByRole("dialog", { name: "Choose default font" })).not.toBeInTheDocument();
    expect(onClose).not.toHaveBeenCalled();
    expect(trigger).toHaveFocus();

    fireEvent.keyDown(window, { key: "Escape" });
    expect(onClose).toHaveBeenCalledTimes(1);
  });
});
