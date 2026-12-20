import { ChevronDown, Search } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { FONT_SCALE_STEP, MAX_FONT_SCALE, MIN_FONT_SCALE } from "./fontScale";
import { ACCENTS, type Accent } from "./accent";
import type { Theme } from "./theme";
import {
  DEFAULT_FONT_FAMILY,
  fontFamilyStack,
  type FontFamily,
} from "./settings";
import { readLaunchView, writeLaunchView, type LaunchView } from "./lastWorkspace";
import { readBackdropScope, writeBackdropScope, type BackdropScope } from "./backdropPreference";
import { EMAIL_MINIMUM_FONT_SIZE, EMAIL_ZOOM, parseEmailTextColors, type EmailTextColors } from "./emailRenderingPolicy";
import { listSystemFontFamilies } from "./systemFonts";
import { ICON_SIZE } from "./iconSizes";
import { SEARCH_INPUT_ATTRIBUTES } from "./searchInputAttributes";

export function AppearanceSettings({
  theme,
  onThemeChange,
  accent,
  onAccentChange,
  fontScale,
  onFontScaleChange,
  emailZoom,
  onEmailZoomChange,
  emailMinimumFontSize,
  onEmailMinimumFontSizeChange,
  emailTextColors,
  onEmailTextColorsChange,
  fontFamily,
  onFontFamilyChange,
}: {
  theme: Theme;
  onThemeChange(theme: Theme): void;
  accent: Accent;
  onAccentChange(accent: Accent): void;
  fontScale: number;
  onFontScaleChange(value: number): void;
  emailZoom: number;
  onEmailZoomChange(value: number): void;
  emailMinimumFontSize: number;
  onEmailMinimumFontSizeChange(value: number): void;
  emailTextColors: EmailTextColors;
  onEmailTextColorsChange(value: EmailTextColors): void;
  fontFamily: FontFamily;
  onFontFamilyChange(value: FontFamily): void;
}) {
  const [fontFamilies, setFontFamilies] = useState<string[]>([]);
  const [fontQuery, setFontQuery] = useState("");
  const [fontsLoading, setFontsLoading] = useState(true);
  const [fontLoadFailed, setFontLoadFailed] = useState(false);
  const [fontPickerOpen, setFontPickerOpen] = useState(false);
  const fontPickerRef = useRef<HTMLDivElement>(null);
  const fontTriggerRef = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    let cancelled = false;
    setFontsLoading(true);
    setFontLoadFailed(false);
    listSystemFontFamilies()
      .then((families) => {
        if (!cancelled) setFontFamilies(families);
      })
      .catch(() => {
        if (!cancelled) setFontLoadFailed(true);
      })
      .finally(() => {
        if (!cancelled) setFontsLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, []);
  useEffect(() => {
    if (!fontPickerOpen) return;
    const closeOnOutsidePointer = (event: PointerEvent) => {
      if (event.target instanceof Node && !fontPickerRef.current?.contains(event.target)) setFontPickerOpen(false);
    };
    const closeOnEscape = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        setFontPickerOpen(false);
        window.setTimeout(() => fontTriggerRef.current?.focus(), 0);
      }
    };
    document.addEventListener("pointerdown", closeOnOutsidePointer);
    document.addEventListener("keydown", closeOnEscape);
    return () => {
      document.removeEventListener("pointerdown", closeOnOutsidePointer);
      document.removeEventListener("keydown", closeOnEscape);
    };
  }, [fontPickerOpen]);
  const normalizedFontQuery = fontQuery.trim().toLocaleLowerCase();
  const visibleFontFamilies = fontFamilies.filter((family) =>
    family.toLocaleLowerCase().includes(normalizedFontQuery)
  );
  const showSystemFont = !normalizedFontQuery
    || "system default".includes(normalizedFontQuery);
  const selectedFontIsInstalled = fontFamily === DEFAULT_FONT_FAMILY
    || fontFamilies.includes(fontFamily);
  const displayedFontFamilies = visibleFontFamilies.slice(0, 8);
  const hiddenFontCount = Math.max(0, visibleFontFamilies.length - displayedFontFamilies.length);
  const chooseFont = (next: FontFamily) => {
    onFontFamilyChange(next);
    setFontPickerOpen(false);
    setFontQuery("");
    window.setTimeout(() => fontTriggerRef.current?.focus(), 0);
  };
  const themeOptions: { value: Theme; label: string }[] = [
    { value: "system", label: "Match System" },
    { value: "light", label: "Light" },
    { value: "dark", label: "Dark" },
  ];
  const accentOptions: { value: Accent; label: string }[] = ACCENTS.map((value) => ({
    value,
    label: value.charAt(0).toLocaleUpperCase() + value.slice(1),
  }));
  return (
    <section className="settings-section" aria-label="Appearance">
      <h3>Theme</h3>
      <div className="settings-radio-row" role="radiogroup" aria-label="Theme">
        {themeOptions.map((option) => (
          <label key={option.value}>
            <input
              type="radio"
              name="theme"
              checked={theme === option.value}
              onChange={() => onThemeChange(option.value)}
            />
            {option.label}
          </label>
        ))}
      </div>

      <h3>Accent Color</h3>
      <p className="settings-hint">Used for highlights, selection, and buttons throughout the app.</p>
      <div className="settings-radio-row" role="radiogroup" aria-label="Accent color">
        {accentOptions.map((option) => (
          <label key={option.value}>
            <input
              type="radio"
              name="accent"
              checked={accent === option.value}
              onChange={() => onAccentChange(option.value)}
            />
            <span className="accent-swatch" data-accent={option.value} aria-hidden="true" />
            {option.label}
          </label>
        ))}
      </div>

      <h3>Font Size</h3>
      <p className="settings-hint" id="font-size-hint">Changes text throughout the app and in unformatted emails. Use Email Zoom to enlarge sender-formatted emails, including their images and spacing.</p>
      <div className="settings-row">
        <input
          type="range"
          min={MIN_FONT_SCALE}
          max={MAX_FONT_SCALE}
          step={FONT_SCALE_STEP}
          value={fontScale}
          aria-label="Font Size"
          aria-describedby="font-size-hint"
          onChange={(event) => onFontScaleChange(Number(event.target.value))}
        />
        <span>{fontScale}%</span>
      </div>

      <h3>Email Zoom</h3>
      <p className="settings-hint" id="email-zoom-hint">Scales email text, images, and spacing together without enlarging app controls. Try 125% for easier reading. For the sender’s original proportions, turn Minimum Email Font Size off. Higher zoom may wrap content. Wide layouts are scaled to fit the reader.</p>
      <div className="settings-row">
        <input
          type="range"
          min={EMAIL_ZOOM.minPercent}
          max={EMAIL_ZOOM.maxPercent}
          step={EMAIL_ZOOM.stepPercent}
          value={emailZoom}
          aria-label="Email Zoom"
          aria-describedby="email-zoom-hint"
          aria-valuetext={`${emailZoom}%`}
          onChange={(event) => onEmailZoomChange(Number(event.target.value))}
        />
        <span>{emailZoom}%</span>
        <button type="button" className="btn btn-sm" disabled={emailZoom === EMAIL_ZOOM.defaultPercent} onClick={() => onEmailZoomChange(EMAIL_ZOOM.defaultPercent)}>Reset Email Zoom</button>
      </div>

      <h3>Minimum Email Font Size</h3>
      <p className="settings-hint" id="email-minimum-font-size-hint">Raises only text smaller than your chosen size, before Email Zoom is applied. This can change line breaks and spacing; text inside images is unchanged. Leave this off to preserve the sender’s proportions, or use it with zoom when small print still needs help. These reading preferences stay on this device.</p>
      <div className="settings-row">
        <select
          aria-label="Minimum Email Font Size"
          aria-describedby="email-minimum-font-size-hint"
          value={emailMinimumFontSize}
          onChange={(event) => onEmailMinimumFontSizeChange(Number(event.target.value))}
        >
          <option value={EMAIL_MINIMUM_FONT_SIZE.disabled}>Off — Use Sender Sizes</option>
          {Array.from({ length: EMAIL_MINIMUM_FONT_SIZE.maxPx - EMAIL_MINIMUM_FONT_SIZE.minPx + 1 }, (_, index) => EMAIL_MINIMUM_FONT_SIZE.minPx + index)
            .map((size) => <option key={size} value={size}>{size} px</option>)}
        </select>
      </div>

      <h3>Email Text Colors</h3>
      <p className="settings-hint" id="email-text-colors-hint">Senders often pick colors for a white page. Improve Contrast lightens or darkens only text that is hard to read against its background and keeps its hue. Use App Colors replaces sender text and background colors with this theme’s. Text over images keeps the sender’s colors.</p>
      <div className="settings-row">
        <select
          aria-label="Email Text Colors"
          aria-describedby="email-text-colors-hint"
          value={emailTextColors}
          onChange={(event) => onEmailTextColorsChange(parseEmailTextColors(event.target.value))}
        >
          <option value="contrast">Improve Contrast</option>
          <option value="sender">Keep Sender Colors</option>
          <option value="app">Use App Colors</option>
        </select>
      </div>

      <h3>Default Font</h3>
      <p className="settings-hint">Used throughout the app and for unformatted message text.</p>
      <div className="font-picker-control" ref={fontPickerRef}>
        <button
          type="button"
          ref={fontTriggerRef}
          className="font-picker-trigger"
          aria-label={`Default font: ${fontFamily === DEFAULT_FONT_FAMILY ? "System Default" : fontFamily}`}
          aria-haspopup="dialog"
          aria-expanded={fontPickerOpen}
          onClick={() => setFontPickerOpen((open) => !open)}
          style={{ fontFamily: fontFamilyStack(fontFamily) }}
        >
          <span>{fontFamily === DEFAULT_FONT_FAMILY ? "System Default" : fontFamily}</span>
          <span className="font-option-preview" aria-hidden="true">Aa</span>
          <ChevronDown size={ICON_SIZE.sm} aria-hidden="true" />
        </button>
        {fontPickerOpen ? (
          <div className="font-picker-popover" role="dialog" aria-label="Choose default font" data-shortcut-scope="modal">
            <label className="font-search">
              <Search size={ICON_SIZE.sm} aria-hidden="true" />
              <input
                type="search"
                {...SEARCH_INPUT_ATTRIBUTES}
                autoFocus
                value={fontQuery}
                placeholder="Search installed fonts"
                aria-label="Search Installed Fonts"
                onChange={(event) => setFontQuery(event.target.value)}
              />
            </label>
            <div className="font-picker" role="radiogroup" aria-label="Default font">
              {showSystemFont ? (
                <label className={`font-option${fontFamily === DEFAULT_FONT_FAMILY ? " selected" : ""}`} style={{ fontFamily: fontFamilyStack(DEFAULT_FONT_FAMILY) }}>
                  <input type="radio" name="default-font" value={DEFAULT_FONT_FAMILY} checked={fontFamily === DEFAULT_FONT_FAMILY} onChange={() => chooseFont(DEFAULT_FONT_FAMILY)} />
                  <span>System Default</span>
                  <span className="font-option-preview" aria-hidden="true">Aa</span>
                </label>
              ) : null}
              {!fontsLoading && !selectedFontIsInstalled && fontFamily !== DEFAULT_FONT_FAMILY ? (
                <label className="font-option selected" style={{ fontFamily: fontFamilyStack(fontFamily) }}>
                  <input type="radio" name="default-font" value={fontFamily} checked readOnly />
                  <span>{fontFamily} <small>Unavailable</small></span>
                  <span className="font-option-preview" aria-hidden="true">Aa</span>
                </label>
              ) : null}
              {displayedFontFamilies.map((family) => (
                <label key={family} className={`font-option${fontFamily === family ? " selected" : ""}`} style={{ fontFamily: fontFamilyStack(family) }}>
                  <input type="radio" name="default-font" value={family} checked={fontFamily === family} onChange={() => chooseFont(family)} />
                  <span>{family}</span>
                  <span className="font-option-preview" aria-hidden="true">Aa</span>
                </label>
              ))}
              {fontsLoading ? <p className="font-picker-status">Loading installed fonts…</p> : null}
              {fontLoadFailed ? <p className="font-picker-status">Installed fonts couldn’t be loaded. System default remains available.</p> : null}
              {!fontsLoading && !fontLoadFailed && !showSystemFont && visibleFontFamilies.length === 0 && normalizedFontQuery ? <p className="font-picker-status">No installed fonts match “{fontQuery.trim()}”.</p> : null}
              {!fontsLoading && hiddenFontCount > 0 ? <p className="font-picker-status">Showing 8 of {visibleFontFamilies.length}. Search to narrow the list.</p> : null}
            </div>
          </div>
        ) : null}
      </div>
    </section>
  );
}

/** Device-only, like the rest of Appearance: each computer can start where its user prefers. */
export function StartupSettings() {
  const [view, setView] = useState<LaunchView>(readLaunchView);
  const options: { value: LaunchView; label: string }[] = [
    { value: "last", label: "Last View Used" },
    { value: "today", label: "Today" },
  ];
  return (
    <section className="settings-section" aria-label="Startup">
      <h3>Start With</h3>
      <div className="settings-radio-row" role="radiogroup" aria-label="Start with">
        {options.map((option) => (
          <label key={option.value}>
            <input
              type="radio"
              name="launch-view"
              checked={view === option.value}
              onChange={() => { setView(option.value); writeLaunchView(option.value); }}
            />
            {option.label}
          </label>
        ))}
      </div>
      <p className="settings-hint">Today shows your agenda, unread mail, and tasks due. Press 0 to open it any time.</p>
    </section>
  );
}

/** Device-only, like Start With: nothing here syncs or goes into a settings export. */
export function TodayBackdropSettings() {
  const [scope, setScope] = useState<BackdropScope>(readBackdropScope);
  const options: { value: BackdropScope; label: string }[] = [
    { value: "off", label: "Off" },
    { value: "today", label: "Today Only" },
    { value: "all", label: "All Workspaces" },
  ];
  return (
    <section className="settings-section" aria-label="Header Backdrop">
      <h3>Header Backdrop</h3>
      <div className="settings-radio-row" role="radiogroup" aria-label="Header Backdrop" aria-describedby="today-backdrop-hint">
        {options.map((option) => (
          <label key={option.value}>
            <input
              type="radio"
              name="header-backdrop"
              value={option.value}
              checked={scope === option.value}
              aria-describedby="today-backdrop-hint"
              onChange={() => { setScope(option.value); writeBackdropScope(option.value); }}
            />
            {option.label}
          </label>
        ))}
      </div>
      <p className="settings-hint" id="today-backdrop-hint">A soft sky behind workspace headers: a daytime scene while you work, a dusk scene with a moon in the evening, and a night sky late at night. Across all workspaces it continues horizontally as one sky, with a quiet gradient in Mail. It is decoration only, and it stays on this device.</p>
    </section>
  );
}
