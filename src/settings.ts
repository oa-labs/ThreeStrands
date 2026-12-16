import { EMAIL_ZOOM, parseEmailZoom, parseEmailMinimumFontSize, parseEmailTextColors, type EmailTextColors } from "./emailRenderingPolicy";
import { MEETING_TYPES, type MeetingType, type AvailabilityPreferences, type AvailabilityProfile, type AvailabilityProfiles } from "./domain";

const SHOW_STARRED_INBOX_KEY = "threestrands.settings.showStarredInbox";
export function readShowStarredInbox(): boolean {
  try { return localStorage.getItem(SHOW_STARRED_INBOX_KEY) !== "false"; } catch { return true; }
}
export function saveShowStarredInbox(value: boolean): boolean {
  try { localStorage.setItem(SHOW_STARRED_INBOX_KEY, String(value)); } catch { /* session preference still applies */ }
  return value;
}

const MARK_READ_ON_ARCHIVE_KEY = "threestrands.settings.markReadOnArchive";
export function readMarkReadOnArchive(): boolean {
  try { return localStorage.getItem(MARK_READ_ON_ARCHIVE_KEY) === "true"; } catch { return false; }
}
export function saveMarkReadOnArchive(value: boolean): boolean {
  try { localStorage.setItem(MARK_READ_ON_ARCHIVE_KEY, String(value)); } catch { /* session preference still applies */ }
  return value;
}

const MARK_READ_ON_OPEN_KEY = "threestrands.settings.markReadOnOpen";
/** Opening a conversation marks it read unless the user chose to mark read only by hand. */
export function readMarkReadOnOpen(): boolean {
  try { return localStorage.getItem(MARK_READ_ON_OPEN_KEY) !== "false"; } catch { return true; }
}
export function saveMarkReadOnOpen(value: boolean): boolean {
  try { localStorage.setItem(MARK_READ_ON_OPEN_KEY, String(value)); } catch { /* session preference still applies */ }
  return value;
}

const SHOW_TOTAL_INBOX_COUNT_KEY = "threestrands.settings.showTotalInboxCount";
export function readShowTotalInboxCount(): boolean {
  try { return localStorage.getItem(SHOW_TOTAL_INBOX_COUNT_KEY) === "true"; } catch { return false; }
}
export function saveShowTotalInboxCount(value: boolean): boolean {
  try { localStorage.setItem(SHOW_TOTAL_INBOX_COUNT_KEY, String(value)); } catch { /* session preference still applies */ }
  return value;
}

const MARK_READ_ON_TRASH_KEY = "threestrands.settings.markReadOnTrash";
export function readMarkReadOnTrash(): boolean {
  try { return localStorage.getItem(MARK_READ_ON_TRASH_KEY) === "true"; } catch { return false; }
}
export function saveMarkReadOnTrash(value: boolean): boolean {
  try { localStorage.setItem(MARK_READ_ON_TRASH_KEY, String(value)); } catch { /* session preference still applies */ }
  return value;
}

const MARK_READ_ON_SNOOZE_KEY = "threestrands.settings.markReadOnSnooze";
export function readMarkReadOnSnooze(): boolean {
  try { return localStorage.getItem(MARK_READ_ON_SNOOZE_KEY) === "true"; } catch { return false; }
}
export function saveMarkReadOnSnooze(value: boolean): boolean {
  try { localStorage.setItem(MARK_READ_ON_SNOOZE_KEY, String(value)); } catch { /* session preference still applies */ }
  return value;
}

const SNOOZE_RETURNS_UNREAD_KEY = "threestrands.settings.snoozeReturnsUnread";
export function readSnoozeReturnsUnread(): boolean {
  try { return localStorage.getItem(SNOOZE_RETURNS_UNREAD_KEY) === "true"; } catch { return false; }
}
export function saveSnoozeReturnsUnread(value: boolean): boolean {
  try { localStorage.setItem(SNOOZE_RETURNS_UNREAD_KEY, String(value)); } catch { /* session preference still applies */ }
  return value;
}

/** Which conversation opens after the open one leaves the list (archive, trash, spam). */
export const AFTER_TRIAGE_CHOICES = ["older", "newer", "list"] as const;
export type AfterTriage = typeof AFTER_TRIAGE_CHOICES[number];
export const DEFAULT_AFTER_TRIAGE: AfterTriage = "older";
const AFTER_TRIAGE_KEY = "threestrands.settings.afterTriage";
export function parseAfterTriage(value: unknown): AfterTriage {
  return AFTER_TRIAGE_CHOICES.includes(value as AfterTriage) ? value as AfterTriage : DEFAULT_AFTER_TRIAGE;
}
export function readAfterTriage(): AfterTriage {
  try { return parseAfterTriage(localStorage.getItem(AFTER_TRIAGE_KEY)); } catch { return DEFAULT_AFTER_TRIAGE; }
}
export function saveAfterTriage(value: AfterTriage): AfterTriage {
  const next = parseAfterTriage(value);
  try { localStorage.setItem(AFTER_TRIAGE_KEY, next); } catch { /* session preference still applies */ }
  return next;
}

export type FontFamily = string;

const FONT_FAMILY_KEY = "threestrands.settings.fontFamily";
const MAX_FONT_FAMILY_LENGTH = 200;
const LEGACY_FONT_FAMILIES: Record<string, FontFamily> = {
  serif: "Georgia",
  mono: "Menlo",
  "avenir-next": "Avenir Next",
  "helvetica-neue": "Helvetica Neue",
  arial: "Arial",
  georgia: "Georgia",
  "times-new-roman": "Times New Roman",
  verdana: "Verdana",
  menlo: "Menlo",
};

export const DEFAULT_FONT_FAMILY: FontFamily = "system";

export const SYSTEM_FONT_STACK =
  'ui-sans-serif, -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif';

function validFontFamily(value: string | null): value is FontFamily {
  if (!value) return false;
  const trimmed = value.trim();
  return trimmed.length > 0
    && trimmed.length <= MAX_FONT_FAMILY_LENGTH
    && !/[\u0000-\u001f\u007f]/.test(trimmed);
}

function quoteCssString(value: string): string {
  return `"${value.replaceAll("\\", "\\\\").replaceAll('"', '\\"')}"`;
}

export function fontFamilyStack(value: FontFamily): string {
  return value === DEFAULT_FONT_FAMILY
    ? SYSTEM_FONT_STACK
    : `${quoteCssString(value)}, ${SYSTEM_FONT_STACK}`;
}

const AUTO_READ_DELAY_SECONDS_KEY = "threestrands.settings.autoReadDelaySeconds";

const LOAD_REMOTE_IMAGES_KEY = "threestrands.settings.loadRemoteImages";
const SELECTED_ACCOUNT_ID_KEY = "threestrands.settings.selectedAccountId";
const SEEN_AVAILABLE_ACCOUNTS_KEY = "threestrands.settings.seenAvailableAccounts";
const MAX_SEEN_AVAILABLE_ACCOUNTS = 200;
const ALL_ACCOUNTS_VALUE = "all";
const MAX_ACCOUNT_ID_LENGTH = 320;

export const DEFAULT_LOAD_REMOTE_IMAGES = false;

export type AvailabilityPreferencesSetting = AvailabilityPreferences;

/** Slots one weekday can hold, such as a morning and an afternoon. */
export const MAX_WORKING_WINDOWS_PER_DAY = 4;
/** Matches MAX_DRIVE_TIME_BUFFER_MINUTES in the native availability policy. */
export const MAX_DRIVE_TIME_BUFFER_MINUTES = 120;
/** Matches the default and limit in the native availability policy. */
export const DEFAULT_MINIMUM_NOTICE_MINUTES = 60;
export const MAX_MINIMUM_NOTICE_MINUTES = 7 * 24 * 60;
/** Matches MAX_MEETING_BREAK_MINUTES in the native availability policy. */
export const MAX_MEETING_BREAK_MINUTES = 120;
/** Matches MAX_MEETINGS_PER_DAY in the native availability policy; zero means no limit. */
export const MAX_MEETINGS_PER_DAY = 20;
export const DEFAULT_MEETING_DURATION_OPTIONS = [15, 30, 45, 60, 75, 90, 120];
export const DRIVE_TIME_BUFFER_OPTIONS = [0, 5, 10, 15, 20, 30, 45, 60, 90, 120];
/** Matches `MAX_WORKING_WINDOWS` in src-tauri/src/availability.rs. */
export const MAX_WORKING_WINDOWS = 7 * MAX_WORKING_WINDOWS_PER_DAY;

export const DEFAULT_AVAILABILITY_PREFERENCES: AvailabilityPreferencesSetting = {
  timeZone: Intl.DateTimeFormat().resolvedOptions().timeZone || "UTC",
  workingWindows: [
    ...[1, 2, 3, 4, 5].map((weekday) => ({ weekday, start: "09:00", end: "17:00" })),
  ],
  defaultDurationMinutes: 30,
  slotIncrementMinutes: 15,
  driveTimeBufferMinutes: 0,
  minimumNoticeMinutes: DEFAULT_MINIMUM_NOTICE_MINUTES,
  meetingBreakMinutes: 0,
  maxMeetingsPerDay: 0,
};

const AVAILABILITY_PREFERENCES_KEY = "threestrands.settings.availabilityPreferences";

function validAvailabilityPreferences(value: unknown): value is AvailabilityPreferencesSetting {
  if (typeof value !== "object" || value === null || Array.isArray(value)) return false;
  const candidate = value as Record<string, unknown>;
  if (typeof candidate.timeZone !== "string" || candidate.timeZone.length === 0 || candidate.timeZone.length > 100) return false;
  if (!Array.isArray(candidate.workingWindows) || candidate.workingWindows.length > MAX_WORKING_WINDOWS) return false;
  if (!Number.isInteger(candidate.defaultDurationMinutes) || !DEFAULT_MEETING_DURATION_OPTIONS.includes(candidate.defaultDurationMinutes as number)) return false;
  if (!Number.isInteger(candidate.slotIncrementMinutes) || ![5, 10, 15, 30, 60].includes(candidate.slotIncrementMinutes as number)) return false;
  if (!Number.isInteger(candidate.driveTimeBufferMinutes) || (candidate.driveTimeBufferMinutes as number) < 0 || (candidate.driveTimeBufferMinutes as number) > MAX_DRIVE_TIME_BUFFER_MINUTES) return false;
  if (typeof candidate.minimumNoticeMinutes !== "number" || !Number.isInteger(candidate.minimumNoticeMinutes)
    || candidate.minimumNoticeMinutes < 0 || candidate.minimumNoticeMinutes > MAX_MINIMUM_NOTICE_MINUTES) return false;
  if (typeof candidate.meetingBreakMinutes !== "number" || !Number.isInteger(candidate.meetingBreakMinutes)
    || candidate.meetingBreakMinutes < 0 || candidate.meetingBreakMinutes > MAX_MEETING_BREAK_MINUTES) return false;
  if (typeof candidate.maxMeetingsPerDay !== "number" || !Number.isInteger(candidate.maxMeetingsPerDay)
    || candidate.maxMeetingsPerDay < 0 || candidate.maxMeetingsPerDay > MAX_MEETINGS_PER_DAY) return false;
  return candidate.workingWindows.every((window) => {
    if (typeof window !== "object" || window === null) return false;
    const item = window as Record<string, unknown>;
    return Number.isInteger(item.weekday) && (item.weekday as number) >= 0 && (item.weekday as number) <= 6
      && typeof item.start === "string" && /^([01]\d|2[0-3]):[0-5]\d$/.test(item.start)
      && typeof item.end === "string" && /^([01]\d|2[0-3]):[0-5]\d$/.test(item.end)
      && item.start < item.end;
  });
}

export function readAvailabilityPreferences(): AvailabilityPreferencesSetting {
  migrateStoredProfileDriveTime();
  try {
    const saved = localStorage.getItem(AVAILABILITY_PREFERENCES_KEY);
    if (saved) {
      const parsed: unknown = JSON.parse(saved);
      const normalized = normalizeAvailabilityPreferences(parsed);
      if (validAvailabilityPreferences(normalized)) return normalized;
    }
  } catch {
    // A blocked or corrupted storage backend should not prevent app startup.
  }
  return {
    ...DEFAULT_AVAILABILITY_PREFERENCES,
    workingWindows: DEFAULT_AVAILABILITY_PREFERENCES.workingWindows.map((window) => ({ ...window })),
  };
}

function normalizeAvailabilityPreferences(value: unknown): unknown {
  if (typeof value !== "object" || value === null || Array.isArray(value)) return value;
  return { driveTimeBufferMinutes: 0, minimumNoticeMinutes: DEFAULT_MINIMUM_NOTICE_MINUTES, meetingBreakMinutes: 0, maxMeetingsPerDay: 0, ...value };
}

export function saveAvailabilityPreferences(value: AvailabilityPreferencesSetting): AvailabilityPreferencesSetting {
  const normalized = normalizeAvailabilityPreferences(value);
  const next = validAvailabilityPreferences(normalized) ? normalized : readAvailabilityPreferences();
  try { localStorage.setItem(AVAILABILITY_PREFERENCES_KEY, JSON.stringify(next)); } catch { /* session value still applies */ }
  return next;
}

/** Matches `MAX_AVAILABILITY_PROFILES` in src-tauri/src/availability.rs; counts the default profile. */
export const MAX_AVAILABILITY_PROFILES = 8;
/** Matches `MAX_AVAILABILITY_PROFILE_NAME_CHARS` in src-tauri/src/availability.rs. */
export const MAX_AVAILABILITY_PROFILE_NAME_CHARS = 40;
/** Matches `MAX_AVAILABILITY_PROFILE_ID_CHARS` in src-tauri/src/availability.rs. */
const MAX_AVAILABILITY_PROFILE_ID_CHARS = 64;
/** Matches `MAX_AVAILABILITY_ACCOUNT_DEFAULTS` in src-tauri/src/availability.rs. */
const MAX_AVAILABILITY_ACCOUNT_DEFAULTS = 200;
const AVAILABILITY_PROFILES_KEY = "threestrands.settings.availabilityProfiles";

export const DEFAULT_AVAILABILITY_PROFILES: AvailabilityProfiles = {
  defaultProfile: { id: "default", name: "Default" },
  otherProfiles: [],
  accountDefaults: {},
};

/** How account defaults are keyed, so one account never holds two entries. */
export function availabilityAccountKey(accountId: string): string {
  return accountId.trim().toLowerCase();
}

function validProfileText(value: unknown, limit: number): value is string {
  return typeof value === "string" && value.length > 0 && value.length <= limit
    && value === value.trim() && !/[\u0000-\u001f\u007f]/.test(value);
}

/**
 * The buffer a profile carried before it became a shared setting, or null when
 * it has none. Older devices and exports still write one per profile; an
 * out-of-range value is passed through so validation rejects it as before.
 */
function legacyProfileDriveTime(profile: unknown): number | null {
  const value = (profile as { driveTimeBufferMinutes?: unknown } | null)?.driveTimeBufferMinutes;
  return value === undefined ? null : (value as number);
}

/**
 * The shared drive time buffer after folding in per-profile buffers from older
 * devices or exports: the largest one, so nobody loses a buffer they relied on.
 */
export function sharedDriveTimeBuffer(sharedMinutes: number | undefined, profiles: { otherProfiles: readonly unknown[] } | undefined): number {
  return Math.max(sharedMinutes ?? 0, ...(profiles?.otherProfiles ?? []).map((profile) => {
    const value = legacyProfileDriveTime(profile);
    return Number.isInteger(value) && value! > 0 && value! <= MAX_DRIVE_TIME_BUFFER_MINUTES ? value! : 0;
  }));
}

/**
 * Moves buffers that older versions stored on each profile into the shared
 * setting, once: the largest wins, then the profiles are rewritten without one.
 */
function migrateStoredProfileDriveTime(): void {
  try {
    const saved = localStorage.getItem(AVAILABILITY_PROFILES_KEY);
    if (!saved) return;
    const parsed: unknown = JSON.parse(saved);
    const others = (parsed as { otherProfiles?: unknown } | null)?.otherProfiles;
    if (!Array.isArray(others) || !others.some((profile) => legacyProfileDriveTime(profile) !== null)) return;
    const stored = localStorage.getItem(AVAILABILITY_PREFERENCES_KEY);
    const current = stored ? normalizeAvailabilityPreferences(JSON.parse(stored)) : null;
    if (validAvailabilityPreferences(current)) {
      const shared = sharedDriveTimeBuffer(current.driveTimeBufferMinutes, { otherProfiles: others });
      if (shared !== current.driveTimeBufferMinutes) localStorage.setItem(AVAILABILITY_PREFERENCES_KEY, JSON.stringify({ ...current, driveTimeBufferMinutes: shared }));
    } else {
      const shared = sharedDriveTimeBuffer(0, { otherProfiles: others });
      if (shared > 0) {
        localStorage.setItem(AVAILABILITY_PREFERENCES_KEY, JSON.stringify({ ...DEFAULT_AVAILABILITY_PREFERENCES, workingWindows: DEFAULT_AVAILABILITY_PREFERENCES.workingWindows.map((window) => ({ ...window })), driveTimeBufferMinutes: shared }));
      }
    }
    if (validAvailabilityProfiles(parsed)) localStorage.setItem(AVAILABILITY_PROFILES_KEY, JSON.stringify(normalizeAvailabilityProfiles(parsed)));
  } catch {
    // A blocked or corrupted storage backend leaves everything as it was.
  }
}

function validAvailabilityProfiles(value: unknown): value is AvailabilityProfiles {
  if (typeof value !== "object" || value === null || Array.isArray(value)) return false;
  const candidate = value as Record<string, unknown>;
  const defaultProfile = candidate.defaultProfile as Record<string, unknown> | null;
  if (typeof defaultProfile !== "object" || defaultProfile === null) return false;
  const others = candidate.otherProfiles;
  if (!Array.isArray(others) || others.length >= MAX_AVAILABILITY_PROFILES) return false;
  const named = [defaultProfile, ...others as Record<string, unknown>[]];
  if (!named.every((profile) => typeof profile === "object" && profile !== null
    && validProfileText(profile.id, MAX_AVAILABILITY_PROFILE_ID_CHARS)
    && validProfileText(profile.name, MAX_AVAILABILITY_PROFILE_NAME_CHARS))) return false;
  if (new Set(named.map((profile) => profile.id)).size !== named.length) return false;
  if (new Set(named.map((profile) => (profile.name as string).toLowerCase())).size !== named.length) return false;
  // Each profile's hours obey the same rules as the default hours.
  if (!(others as AvailabilityProfile[]).every((profile) => validAvailabilityPreferences({
    ...DEFAULT_AVAILABILITY_PREFERENCES,
    workingWindows: profile.workingWindows,
    defaultDurationMinutes: profile.defaultDurationMinutes,
    driveTimeBufferMinutes: legacyProfileDriveTime(profile) ?? 0,
  }))) return false;
  const associations = candidate.meetingTypeProfiles;
  if (associations !== undefined && (typeof associations !== "object" || associations === null || Array.isArray(associations)
    || !Object.entries(associations).every(([type, id]) => MEETING_TYPES.includes(type as MeetingType) && named.some((profile) => profile.id === id)))) return false;
  const accountDefaults = candidate.accountDefaults;
  if (typeof accountDefaults !== "object" || accountDefaults === null || Array.isArray(accountDefaults)) return false;
  const entries = Object.entries(accountDefaults);
  return entries.length <= MAX_AVAILABILITY_ACCOUNT_DEFAULTS && entries.every(([account, id]) =>
    account.length > 0 && account.length <= MAX_ACCOUNT_ID_LENGTH && typeof id === "string");
}

/** Keeps only the stored fields, with account defaults that name a profile other than the default. */
function normalizeAvailabilityProfiles(value: AvailabilityProfiles): AvailabilityProfiles {
  const ids = new Set(value.otherProfiles.map((profile) => profile.id));
  return {
    ...(value.meetingTypeProfiles && Object.keys(value.meetingTypeProfiles).length ? { meetingTypeProfiles: { ...value.meetingTypeProfiles } } : {}),
    defaultProfile: { id: value.defaultProfile.id, name: value.defaultProfile.name },
    otherProfiles: value.otherProfiles.map((profile) => ({
      id: profile.id,
      name: profile.name,
      workingWindows: profile.workingWindows.map(({ weekday, start, end }) => ({ weekday, start, end })),
      defaultDurationMinutes: profile.defaultDurationMinutes,
    })),
    accountDefaults: Object.fromEntries(Object.entries(value.accountDefaults)
      .map(([account, id]) => [availabilityAccountKey(account), id] as const)
      .filter(([, id]) => ids.has(id))),
  };
}

function defaultAvailabilityProfiles(): AvailabilityProfiles {
  return normalizeAvailabilityProfiles(DEFAULT_AVAILABILITY_PROFILES);
}

export function readAvailabilityProfiles(): AvailabilityProfiles {
  migrateStoredProfileDriveTime();
  try {
    const saved = localStorage.getItem(AVAILABILITY_PROFILES_KEY);
    if (saved) {
      const parsed: unknown = JSON.parse(saved);
      if (validAvailabilityProfiles(parsed)) return normalizeAvailabilityProfiles(parsed);
    }
  } catch {
    // A blocked or corrupted storage backend falls back to the default profile alone.
  }
  return defaultAvailabilityProfiles();
}

export function saveAvailabilityProfiles(value: AvailabilityProfiles): AvailabilityProfiles {
  const next = validAvailabilityProfiles(value) ? normalizeAvailabilityProfiles(value) : readAvailabilityProfiles();
  try {
    if (next.otherProfiles.length || JSON.stringify(next) !== JSON.stringify(defaultAvailabilityProfiles())) {
      localStorage.setItem(AVAILABILITY_PROFILES_KEY, JSON.stringify(next));
    } else {
      localStorage.removeItem(AVAILABILITY_PROFILES_KEY);
    }
  } catch {
    // The profiles still apply for this session when storage is unavailable.
  }
  return next;
}

/** The profile an account uses: its chosen default, or the default profile. */
export function availabilityProfileId(profiles: AvailabilityProfiles, accountId?: string | null): string {
  const id = accountId ? profiles.accountDefaults[availabilityAccountKey(accountId)] : undefined;
  return id && profiles.otherProfiles.some((profile) => profile.id === id) ? id : profiles.defaultProfile.id;
}

/** A manual choice wins; a recognized type requires an explicit association. */
export function meetingAvailabilityProfileId(
  profiles: AvailabilityProfiles, accountId: string | null | undefined, chosenId: string | undefined, meetingType?: MeetingType | null,
): string | null {
  const exists = (id: string | undefined): id is string => Boolean(id && [profiles.defaultProfile, ...profiles.otherProfiles].some((profile) => profile.id === id));
  if (exists(chosenId)) return chosenId;
  if (!meetingType) return availabilityProfileId(profiles, accountId);
  const associated = profiles.meetingTypeProfiles?.[meetingType];
  return exists(associated) ? associated : null;
}

/**
 * The preferences a search uses with one profile: its hours and length with
 * the shared timezone, slot increment, drive time buffer, and minimum notice. The default profile,
 * or an unknown id, returns `preferences` itself.
 */
export function availabilityWithProfile(
  preferences: AvailabilityPreferencesSetting,
  profiles: AvailabilityProfiles,
  profileId: string,
): AvailabilityPreferencesSetting {
  const profile = profiles.otherProfiles.find((candidate) => candidate.id === profileId);
  if (!profile) return preferences;
  return {
    ...preferences,
    workingWindows: profile.workingWindows,
    defaultDurationMinutes: profile.defaultDurationMinutes,
  };
}

/** The stored preferences for one account's default profile, for surfaces outside React state. */
export function readAvailabilityPreferencesFor(accountId?: string | null): AvailabilityPreferencesSetting {
  const profiles = readAvailabilityProfiles();
  return availabilityWithProfile(readAvailabilityPreferences(), profiles, availabilityProfileId(profiles, accountId));
}

export const DEFAULT_AUTO_READ_DELAY_SECONDS = 2;
export const MIN_AUTO_READ_DELAY_SECONDS = 0;
export const MAX_AUTO_READ_DELAY_SECONDS = 60;

export function clampAutoReadDelaySeconds(value: number): number {
  if (!Number.isFinite(value)) return DEFAULT_AUTO_READ_DELAY_SECONDS;
  return Math.min(
    MAX_AUTO_READ_DELAY_SECONDS,
    Math.max(MIN_AUTO_READ_DELAY_SECONDS, Math.round(value)),
  );
}

export function readAutoReadDelaySeconds(): number {
  try {
    const saved = localStorage.getItem(AUTO_READ_DELAY_SECONDS_KEY);
    if (saved !== null && saved.trim() !== "") {
      return clampAutoReadDelaySeconds(Number(saved));
    }
  } catch {
    // A blocked storage backend should not prevent the app from opening.
  }
  return DEFAULT_AUTO_READ_DELAY_SECONDS;
}

export function saveAutoReadDelaySeconds(value: number): number {
  const next = clampAutoReadDelaySeconds(value);
  try {
    localStorage.setItem(AUTO_READ_DELAY_SECONDS_KEY, String(next));
  } catch {
    // The preference still applies for this session when storage is unavailable.
  }
  return next;
}

export function readLoadRemoteImages(): boolean {
  try {
    return localStorage.getItem(LOAD_REMOTE_IMAGES_KEY) === "true";
  } catch {
    // A blocked storage backend should not prevent the app from opening.
  }
  return DEFAULT_LOAD_REMOTE_IMAGES;
}

export function saveLoadRemoteImages(value: boolean): boolean {
  try {
    localStorage.setItem(LOAD_REMOTE_IMAGES_KEY, String(value));
  } catch {
    // The preference still applies for this session when storage is unavailable.
  }
  return value;
}

function validAccountId(value: string | null): value is string {
  return value !== null
    && value.length > 0
    && value.length <= MAX_ACCOUNT_ID_LENGTH
    && !/[\u0000-\u001f\u007f]/.test(value);
}

export function readSelectedAccountId(): string | null {
  try {
    const saved = localStorage.getItem(SELECTED_ACCOUNT_ID_KEY);
    if (saved === ALL_ACCOUNTS_VALUE) return null;
    if (validAccountId(saved)) return saved;
  } catch {
    // A blocked storage backend should not prevent the app from opening.
  }
  return null;
}

/** Accounts from other devices this device already announced, so the
 * "available to set up" notice shows once per account, not on every launch. */
export function readSeenAvailableAccounts(): string[] {
  try {
    const saved: unknown = JSON.parse(localStorage.getItem(SEEN_AVAILABLE_ACCOUNTS_KEY) ?? "[]");
    return Array.isArray(saved)
      ? saved.filter((value): value is string => typeof value === "string" && validAccountId(value)).slice(-MAX_SEEN_AVAILABLE_ACCOUNTS)
      : [];
  } catch {
    return [];
  }
}

export function saveSeenAvailableAccounts(emails: readonly string[]): void {
  try {
    const valid = [...new Set(emails.filter(validAccountId))].slice(-MAX_SEEN_AVAILABLE_ACCOUNTS);
    localStorage.setItem(SEEN_AVAILABLE_ACCOUNTS_KEY, JSON.stringify(valid));
  } catch {
    // The notice can show again next launch when storage is unavailable.
  }
}

export function saveSelectedAccountId(value: string | null): string | null {
  const next = validAccountId(value) ? value : null;
  try {
    localStorage.setItem(SELECTED_ACCOUNT_ID_KEY, next ?? ALL_ACCOUNTS_VALUE);
  } catch {
    // The preference still applies for this session when storage is unavailable.
  }
  return next;
}

const SELECTED_TAB_BY_ACCOUNT_KEY = "threestrands.settings.selectedTabByAccount";
const ALL_ACCOUNTS_TAB_KEY = "all";
const MAX_SPLIT_INBOX_ID_LENGTH = 200;

/** Which mailbox tab (Inbox, or a split inbox by id) was last selected, keyed by account email (or "all" for the merged view). */
type SelectedTabByAccount = Record<string, string | null>;

function validSelectedTabByAccount(value: unknown): value is SelectedTabByAccount {
  if (typeof value !== "object" || value === null || Array.isArray(value)) return false;
  return Object.entries(value).every(
    ([key, entry]) =>
      key.length > 0
      && key.length <= MAX_ACCOUNT_ID_LENGTH
      && (entry === null
        || (typeof entry === "string" && entry.length > 0 && entry.length <= MAX_SPLIT_INBOX_ID_LENGTH)),
  );
}

/** `null` for a stored entry means the Inbox tab; a missing entry means no preference has been saved yet. */
export function readSelectedTabForAccount(accountId: string | null): string | null | undefined {
  try {
    const saved = localStorage.getItem(SELECTED_TAB_BY_ACCOUNT_KEY);
    if (saved) {
      const parsed: unknown = JSON.parse(saved);
      if (validSelectedTabByAccount(parsed)) {
        const key = accountId ?? ALL_ACCOUNTS_TAB_KEY;
        return Object.hasOwn(parsed, key) ? parsed[key] : undefined;
      }
    }
  } catch {
    // A blocked or corrupted storage backend should not prevent the app from opening.
  }
  return undefined;
}

export function saveSelectedTabForAccount(accountId: string | null, splitInboxId: string | null): void {
  try {
    const saved = localStorage.getItem(SELECTED_TAB_BY_ACCOUNT_KEY);
    const parsed: unknown = saved ? JSON.parse(saved) : {};
    const current = validSelectedTabByAccount(parsed) ? parsed : {};
    const key = accountId ?? ALL_ACCOUNTS_TAB_KEY;
    localStorage.setItem(SELECTED_TAB_BY_ACCOUNT_KEY, JSON.stringify({ ...current, [key]: splitInboxId }));
  } catch {
    // The preference still applies for this session when storage is unavailable.
  }
}

const SELECTED_MAILBOX_BY_ACCOUNT_KEY = "threestrands.settings.selectedMailboxByAccount";
const MAILBOXES = ["inbox", "allMail", "sent", "trash", "drafts", "outbox", "snoozed"] as const;
export type SavedMailbox = typeof MAILBOXES[number];
type SelectedMailboxByAccount = Record<string, SavedMailbox>;

function validSelectedMailboxByAccount(value: unknown): value is SelectedMailboxByAccount {
  if (typeof value !== "object" || value === null || Array.isArray(value)) return false;
  return Object.entries(value).every(([key, mailbox]) =>
    key.length > 0
    && key.length <= MAX_ACCOUNT_ID_LENGTH
    && MAILBOXES.includes(mailbox as SavedMailbox),
  );
}

/** Returns the last non-split folder selected for an account, if one was saved. */
export function readSelectedMailboxForAccount(accountId: string | null): SavedMailbox | undefined {
  try {
    const saved = localStorage.getItem(SELECTED_MAILBOX_BY_ACCOUNT_KEY);
    if (saved) {
      const parsed: unknown = JSON.parse(saved);
      if (validSelectedMailboxByAccount(parsed)) {
        const key = accountId ?? ALL_ACCOUNTS_TAB_KEY;
        return parsed[key];
      }
    }
  } catch {
    // A blocked or corrupted storage backend should not prevent the app from opening.
  }
  return undefined;
}

export function saveSelectedMailboxForAccount(accountId: string | null, mailbox: SavedMailbox): void {
  try {
    const saved = localStorage.getItem(SELECTED_MAILBOX_BY_ACCOUNT_KEY);
    const parsed: unknown = saved ? JSON.parse(saved) : {};
    const current = validSelectedMailboxByAccount(parsed) ? parsed : {};
    const key = accountId ?? ALL_ACCOUNTS_TAB_KEY;
    localStorage.setItem(SELECTED_MAILBOX_BY_ACCOUNT_KEY, JSON.stringify({ ...current, [key]: mailbox }));
  } catch {
    // The preference still applies for this session when storage is unavailable.
  }
}

export function readFontFamily(): FontFamily {
  try {
    const saved = localStorage.getItem(FONT_FAMILY_KEY);
    // Preserve preferences saved by the earlier generic and curated selectors.
    if (saved && LEGACY_FONT_FAMILIES[saved]) return LEGACY_FONT_FAMILIES[saved];
    if (validFontFamily(saved)) return saved.trim();
  } catch {
    // A blocked storage backend should not prevent the app from opening.
  }
  return DEFAULT_FONT_FAMILY;
}

export function applyFontFamily(value: FontFamily): void {
  document.documentElement.style.setProperty("--font-family", fontFamilyStack(value));
}

export function saveFontFamily(value: FontFamily): FontFamily {
  const next = validFontFamily(value) ? value.trim() : DEFAULT_FONT_FAMILY;
  applyFontFamily(next);
  try {
    localStorage.setItem(FONT_FAMILY_KEY, next);
  } catch {
    // The preference still applies for this session when storage is unavailable.
  }
  return next;
}

const LABEL_USAGE_KEY = "threestrands.settings.labelUsageByAccount";
const MAX_LABEL_ID_LENGTH = 200;

/**
 * Per-account map of label id to the epoch millisecond it was last applied
 * or removed through Dispatch. Gmail's API has no "last used" signal for
 * labels, so recency is tracked locally and only reflects actions taken in
 * this app — not labels applied from Gmail's own web or mobile clients.
 */
type LabelUsageByAccount = Record<string, Record<string, number>>;

function validLabelUsageByAccount(value: unknown): value is LabelUsageByAccount {
  if (typeof value !== "object" || value === null || Array.isArray(value)) return false;
  return Object.entries(value).every(([accountId, usage]) =>
    accountId.length > 0
    && accountId.length <= MAX_ACCOUNT_ID_LENGTH
    && typeof usage === "object"
    && usage !== null
    && !Array.isArray(usage)
    && Object.entries(usage).every(
      ([labelId, timestamp]) =>
        labelId.length > 0
        && labelId.length <= MAX_LABEL_ID_LENGTH
        && typeof timestamp === "number"
        && Number.isFinite(timestamp),
    ));
}

export function readLabelUsage(accountId: string): Record<string, number> {
  try {
    const saved = localStorage.getItem(LABEL_USAGE_KEY);
    if (saved) {
      const parsed: unknown = JSON.parse(saved);
      if (validLabelUsageByAccount(parsed)) return parsed[accountId] ?? {};
    }
  } catch {
    // A blocked or corrupted storage backend should not prevent the app from opening.
  }
  return {};
}

export function recordLabelUsed(accountId: string, labelId: string): void {
  try {
    const saved = localStorage.getItem(LABEL_USAGE_KEY);
    const parsed: unknown = saved ? JSON.parse(saved) : {};
    const current = validLabelUsageByAccount(parsed) ? parsed : {};
    const accountUsage = { ...(current[accountId] ?? {}), [labelId]: Date.now() };
    localStorage.setItem(LABEL_USAGE_KEY, JSON.stringify({ ...current, [accountId]: accountUsage }));
  } catch {
    // Usage tracking is best-effort; a blocked storage backend just means
    // "recently used" sorting falls back to alphabetical order.
  }
}

const SNIPPET_USAGE_KEY = "threestrands.settings.snippetUsage";
const MAX_SNIPPET_ID_LENGTH = 200;

/**
 * Snippet id to the epoch millisecond it was last inserted. Snippets are
 * global (not per-account like labels), so this is a flat map rather than
 * one keyed by account.
 */
type SnippetUsage = Record<string, number>;

function validSnippetUsage(value: unknown): value is SnippetUsage {
  if (typeof value !== "object" || value === null || Array.isArray(value)) return false;
  return Object.entries(value).every(
    ([snippetId, timestamp]) =>
      snippetId.length > 0
      && snippetId.length <= MAX_SNIPPET_ID_LENGTH
      && typeof timestamp === "number"
      && Number.isFinite(timestamp),
  );
}

export function readSnippetUsage(): SnippetUsage {
  try {
    const saved = localStorage.getItem(SNIPPET_USAGE_KEY);
    if (saved) {
      const parsed: unknown = JSON.parse(saved);
      if (validSnippetUsage(parsed)) return parsed;
    }
  } catch {
    // A blocked or corrupted storage backend should not prevent the app from opening.
  }
  return {};
}

export function recordSnippetUsed(snippetId: string): void {
  try {
    const saved = localStorage.getItem(SNIPPET_USAGE_KEY);
    const parsed: unknown = saved ? JSON.parse(saved) : {};
    const current = validSnippetUsage(parsed) ? parsed : {};
    localStorage.setItem(SNIPPET_USAGE_KEY, JSON.stringify({ ...current, [snippetId]: Date.now() }));
  } catch {
    // Usage tracking is best-effort; a blocked storage backend just means
    // "recently used" sorting falls back to alphabetical order.
  }
}

const EMAIL_MINIMUM_FONT_SIZE_KEY = "threestrands.settings.emailMinimumFontSize";

export function readEmailMinimumFontSize(): number {
  try {
    const saved = localStorage.getItem(EMAIL_MINIMUM_FONT_SIZE_KEY);
    return parseEmailMinimumFontSize(saved === null ? 0 : Number(saved));
  } catch {
    return 0;
  }
}

export function saveEmailMinimumFontSize(value: number): number {
  const next = parseEmailMinimumFontSize(value);
  try { localStorage.setItem(EMAIL_MINIMUM_FONT_SIZE_KEY, String(next)); } catch { /* session preference still applies */ }
  return next;
}

const EMAIL_TEXT_COLORS_KEY = "threestrands.settings.emailTextColors";

export function readEmailTextColors(): EmailTextColors {
  try {
    return parseEmailTextColors(localStorage.getItem(EMAIL_TEXT_COLORS_KEY));
  } catch {
    return parseEmailTextColors(null);
  }
}

export function saveEmailTextColors(value: EmailTextColors): EmailTextColors {
  const next = parseEmailTextColors(value);
  try { localStorage.setItem(EMAIL_TEXT_COLORS_KEY, next); } catch { /* session preference still applies */ }
  return next;
}

const EMAIL_ZOOM_KEY = "threestrands.settings.emailZoom";

export function readEmailZoom(): number {
  try {
    const saved = localStorage.getItem(EMAIL_ZOOM_KEY);
    return parseEmailZoom(saved === null ? EMAIL_ZOOM.defaultPercent : Number(saved));
  } catch {
    return EMAIL_ZOOM.defaultPercent;
  }
}

export function saveEmailZoom(value: number): number {
  const next = parseEmailZoom(value);
  try { localStorage.setItem(EMAIL_ZOOM_KEY, String(next)); } catch { /* session preference still applies */ }
  return next;
}
