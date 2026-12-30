import { useRef, type CSSProperties, type KeyboardEvent as ReactKeyboardEvent, type ReactNode } from "react";
import {
  Baby,
  Bike,
  BookOpen,
  Briefcase,
  Building2,
  Camera,
  Church,
  Code,
  Coffee,
  Crown,
  Dumbbell,
  Flag,
  Gamepad2,
  GraduationCap,
  HandHeart,
  Handshake,
  HardHat,
  Heart,
  House,
  Laptop,
  Landmark,
  Megaphone,
  Mountain,
  Music,
  Palette,
  PawPrint,
  Plane,
  Rocket,
  Scale,
  School,
  Sparkles,
  Star,
  Stethoscope,
  Target,
  Tent,
  Trophy,
  Users,
  Utensils,
  Volleyball,
  Vote,
  type LucideIcon,
} from "lucide-react";
import { CALENDAR_COLORS } from "./calendarColors";
import contactGroupStyles from "./contactGroupStyles.json";
import type { ContactGroupStyle } from "./domain";
import { ICON_SIZE } from "./iconSizes";

/**
 * Our icon ids (`contactGroupStyles.json`) mapped to the Lucide components
 * that draw them. The ids are ours, never Lucide names, so a stored id only
 * ever resolves through this table.
 */
export const GROUP_ICONS: Readonly<Record<string, LucideIcon>> = {
  briefcase: Briefcase,
  building: Building2,
  landmark: Landmark,
  handshake: Handshake,
  "hard-hat": HardHat,
  laptop: Laptop,
  code: Code,
  stethoscope: Stethoscope,
  scale: Scale,
  "graduation-cap": GraduationCap,
  school: School,
  house: House,
  heart: Heart,
  baby: Baby,
  "paw-print": PawPrint,
  church: Church,
  "hand-heart": HandHeart,
  vote: Vote,
  megaphone: Megaphone,
  music: Music,
  palette: Palette,
  camera: Camera,
  "book-open": BookOpen,
  trophy: Trophy,
  volleyball: Volleyball,
  dumbbell: Dumbbell,
  bike: Bike,
  tent: Tent,
  mountain: Mountain,
  plane: Plane,
  utensils: Utensils,
  coffee: Coffee,
  gamepad: Gamepad2,
  star: Star,
  crown: Crown,
  sparkles: Sparkles,
  flag: Flag,
  target: Target,
  rocket: Rocket,
};

export const GROUP_ICON_OPTIONS: readonly { id: string; label: string }[] = contactGroupStyles.icons;

const calendarColorById: ReadonlyMap<string, (typeof CALENDAR_COLORS)[number]> = new Map(CALENDAR_COLORS.map((color) => [color.id, color]));

/** The palette hex for a stored color id; unknown ids have no color, never a raw string. */
export function groupColorHex(color: string | null | undefined): string | undefined {
  return (color && calendarColorById.get(color)?.value) || undefined;
}

/** The stored color id to show and edit: a known id, or null for the default. */
export function normalizeGroupColor(color: string | null | undefined): string | null {
  return color && calendarColorById.has(color) ? color : null;
}

/** The stored icon id to show and edit: a known id, or null for the default people icon. */
export function normalizeGroupIcon(icon: string | null | undefined): string | null {
  return icon && Object.hasOwn(GROUP_ICONS, icon) ? icon : null;
}

export function groupColorLabel(color: string | null | undefined): string {
  return (color && calendarColorById.get(color)?.label) || "Default";
}

export function groupIconLabel(icon: string | null | undefined): string {
  return GROUP_ICON_OPTIONS.find((option) => option.id === icon)?.label ?? "Default";
}

/** A group's icon at suggestion size, tinted with its palette color when it has one. */
export function GroupIcon({ color, icon, size = "xs" }: { color?: string | null; icon?: string | null; size?: keyof typeof ICON_SIZE }) {
  const normalizedIcon = normalizeGroupIcon(icon);
  const Icon = (normalizedIcon ? GROUP_ICONS[normalizedIcon] : undefined) ?? Users;
  const hex = groupColorHex(color);
  return <span className="group-icon" style={hex ? { color: hex } : undefined}>
    <Icon size={ICON_SIZE[size]} aria-hidden="true" />
  </span>;
}

/**
 * The circular group avatar used in the Groups list and group detail. A
 * stored color tints the icon and its background through `--group-color`,
 * set only from a palette hex looked up by id; anything else keeps the
 * default accent tint and people icon.
 */
export function GroupAvatar({ color, icon, large = false }: ContactGroupStyle & { large?: boolean }) {
  const hex = groupColorHex(color);
  const normalizedIcon = normalizeGroupIcon(icon);
  const Icon = (normalizedIcon ? GROUP_ICONS[normalizedIcon] : undefined) ?? Users;
  const avatarSize = large ? "display" : "sm";
  return <span
    className={`contact-avatar ${large ? "large" : "small"} contact-group-avatar${hex ? " group-avatar-colored" : ""}`}
    style={hex ? { "--group-color": hex } as CSSProperties : undefined}
  >
    <Icon size={ICON_SIZE[avatarSize]} aria-hidden="true" />
  </span>;
}

type StyleOption = { value: string | null; label: string };

const COLOR_OPTIONS: StyleOption[] = [
  { value: null, label: "Default" },
  ...contactGroupStyles.colors.flatMap((id) => {
    const color = calendarColorById.get(id);
    return color ? [{ value: id, label: color.label }] : [];
  }),
];

const ICON_OPTIONS: StyleOption[] = [
  { value: null, label: "Default" },
  ...GROUP_ICON_OPTIONS.map((option) => ({ value: option.id as string | null, label: option.label })),
];

/**
 * One radiogroup of style tiles: the checked option is the only tab stop,
 * and the arrow keys (plus Home and End) move selection and focus together,
 * wrapping at both ends, as the radiogroup pattern calls for.
 */
function StyleRadioGroup({ label, options, value, onChange, disabled = false, className, renderTile }: {
  label: string;
  options: readonly StyleOption[];
  value: string | null;
  onChange(value: string | null): void;
  disabled?: boolean;
  className: string;
  renderTile(option: StyleOption, selected: boolean): ReactNode;
}) {
  const buttonRefs = useRef<(HTMLButtonElement | null)[]>([]);
  const checkedIndex = Math.max(0, options.findIndex((option) => option.value === value));
  const select = (index: number, focus: boolean) => {
    const wrapped = (index + options.length) % options.length;
    const option = options[wrapped];
    if (!option) return;
    onChange(option.value);
    if (focus) buttonRefs.current[wrapped]?.focus();
  };
  const onKeyDown = (index: number) => (event: ReactKeyboardEvent) => {
    if (event.key === "ArrowRight" || event.key === "ArrowDown") { event.preventDefault(); select(index + 1, true); }
    else if (event.key === "ArrowLeft" || event.key === "ArrowUp") { event.preventDefault(); select(index - 1, true); }
    else if (event.key === "Home") { event.preventDefault(); select(0, true); }
    else if (event.key === "End") { event.preventDefault(); select(options.length - 1, true); }
  };
  return <div role="radiogroup" aria-label={label} className={className}>
    {options.map((option, index) => {
      const selected = option.value === value;
      return <button
        key={option.value ?? "default"}
        ref={(element) => { buttonRefs.current[index] = element; }}
        type="button"
        role="radio"
        aria-checked={selected}
        aria-label={option.label}
        title={option.label}
        tabIndex={index === checkedIndex ? 0 : -1}
        className={`contact-group-style-option${selected ? " selected" : ""}`}
        disabled={disabled}
        onClick={() => onChange(option.value)}
        onKeyDown={onKeyDown(index)}
      >
        {renderTile(option, selected)}
      </button>;
    })}
  </div>;
}

/** The fixed-palette color swatches for a group; "Default" is the accent tint. */
export function GroupColorPicker({ color, onChange, disabled = false }: {
  color: string | null;
  onChange(color: string | null): void;
  disabled?: boolean;
}) {
  return <StyleRadioGroup
    label="Color"
    options={COLOR_OPTIONS}
    value={color}
    onChange={onChange}
    disabled={disabled}
    className="contact-group-color-picker"
    renderTile={(option) => option.value === null
      ? <span className="contact-group-style-default-tile"><span className="contact-group-style-default-swatch" aria-hidden="true" /><span>Default</span></span>
      : <span className="contact-group-color-swatch" aria-hidden="true" style={{ "--swatch-color": groupColorHex(option.value) } as CSSProperties} />}
  />;
}

/** The curated icon tiles for a group; "Default" is the people icon. */
export function GroupIconPicker({ icon, onChange, disabled = false }: {
  icon: string | null;
  onChange(icon: string | null): void;
  disabled?: boolean;
}) {
  return <StyleRadioGroup
    label="Icon"
    options={ICON_OPTIONS}
    value={icon}
    onChange={onChange}
    disabled={disabled}
    className="contact-group-icon-picker"
    renderTile={(option) => {
      const Icon = option.value ? GROUP_ICONS[option.value] : Users;
      return Icon ? <Icon size={ICON_SIZE.md} aria-hidden="true" /> : null;
    }}
  />;
}

/** The Color and Icon fields shown under a group's name in New Group and Edit Group. */
export function GroupStylePicker({ color, icon, onColorChange, onIconChange, disabled = false }: {
  color: string | null;
  icon: string | null;
  onColorChange(color: string | null): void;
  onIconChange(icon: string | null): void;
  disabled?: boolean;
}) {
  return <>
    <div className="contact-group-style-field">
      <span className="contact-group-style-label">Color</span>
      <GroupColorPicker color={color} onChange={onColorChange} disabled={disabled} />
    </div>
    <div className="contact-group-style-field">
      <span className="contact-group-style-label">Icon</span>
      <GroupIconPicker icon={icon} onChange={onIconChange} disabled={disabled} />
    </div>
  </>;
}
