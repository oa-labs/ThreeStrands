import { afterEach, describe, expect, it, vi } from "vitest";
import {
  applyFontFamily,
  DEFAULT_AVAILABILITY_PREFERENCES,
  DEFAULT_AVAILABILITY_PROFILES,
  MAX_AVAILABILITY_PROFILE_NAME_CHARS,
  MAX_AVAILABILITY_PROFILES,
  MAX_WORKING_WINDOWS,
  availabilityProfileId,
  meetingAvailabilityProfileId,
  readAvailabilityPreferencesFor,
  readAvailabilityProfiles,
  saveAvailabilityProfiles,
  MAX_DRIVE_TIME_BUFFER_MINUTES,
  MAX_MEETING_BREAK_MINUTES,
  MAX_MEETINGS_PER_DAY,
  MAX_MINIMUM_NOTICE_MINUTES,
  DEFAULT_AUTO_READ_DELAY_SECONDS,
  DEFAULT_FONT_FAMILY,
  DEFAULT_LOAD_REMOTE_IMAGES,
  MAX_AUTO_READ_DELAY_SECONDS,
  MIN_AUTO_READ_DELAY_SECONDS,
  readAutoReadDelaySeconds,
  readAvailabilityPreferences,
  readFontFamily,
  readEmailMinimumFontSize,
  readEmailTextColors,
  readEmailZoom,
  readLabelUsage,
  readLoadRemoteImages,
  readSelectedAccountId,
  readSelectedMailboxForAccount,
  readSelectedTabForAccount,
  readSnippetUsage,
  recordLabelUsed,
  recordSnippetUsed,
  saveAutoReadDelaySeconds,
  saveAvailabilityPreferences,
  saveFontFamily,
  saveEmailMinimumFontSize,
  saveEmailTextColors,
  saveEmailZoom,
  saveLoadRemoteImages,
  saveSelectedAccountId,
  saveSelectedMailboxForAccount,
  saveSelectedTabForAccount,
} from "./settings";

describe("availability preferences", () => {
  afterEach(() => localStorage.clear());

  it("defaults to weekday working hours and persists valid changes", () => {
    expect(readAvailabilityPreferences().workingWindows).toHaveLength(5);
    const next = { ...DEFAULT_AVAILABILITY_PREFERENCES, timeZone: "America/New_York", defaultDurationMinutes: 75 };
    saveAvailabilityPreferences(next);
    expect(readAvailabilityPreferences()).toEqual(next);
  });

  it("restores old working hours and defaults to no drive time and one hour of notice", () => {
    const { driveTimeBufferMinutes: _buffer, minimumNoticeMinutes: _notice, meetingBreakMinutes: _break, maxMeetingsPerDay: _limit, ...previous } = {
      ...DEFAULT_AVAILABILITY_PREFERENCES, timeZone: "Asia/Tokyo", workingWindows: [],
    };
    localStorage.setItem("threestrands.settings.availabilityPreferences", JSON.stringify(previous));
    expect(readAvailabilityPreferences()).toEqual({ ...previous, driveTimeBufferMinutes: 0, minimumNoticeMinutes: 60, meetingBreakMinutes: 0, maxMeetingsPerDay: 0 });
  });

  it("persists valid notice including zero and rejects invalid values", () => {
    for (const minimumNoticeMinutes of [30, MAX_MINIMUM_NOTICE_MINUTES, 0]) {
      const next = { ...DEFAULT_AVAILABILITY_PREFERENCES, minimumNoticeMinutes };
      expect(saveAvailabilityPreferences(next)).toEqual(next);
      expect(readAvailabilityPreferences()).toEqual(next);
    }
    const saved = readAvailabilityPreferences();
    for (const minimumNoticeMinutes of [-1, 1.5, MAX_MINIMUM_NOTICE_MINUTES + 1, NaN]) {
      expect(saveAvailabilityPreferences({ ...saved, minimumNoticeMinutes })).toEqual(saved);
    }
  });

  it("persists drive time and rejects values outside its supported range", () => {
    for (const minutes of [0, 30, MAX_DRIVE_TIME_BUFFER_MINUTES - 1, MAX_DRIVE_TIME_BUFFER_MINUTES]) {
      const next = { ...DEFAULT_AVAILABILITY_PREFERENCES, driveTimeBufferMinutes: minutes };
      expect(saveAvailabilityPreferences(next)).toEqual(next);
      expect(readAvailabilityPreferences()).toEqual(next);
    }
    const saved = readAvailabilityPreferences();
    for (const minutes of [-1, 1.5, MAX_DRIVE_TIME_BUFFER_MINUTES + 1, NaN]) {
      expect(saveAvailabilityPreferences({ ...saved, driveTimeBufferMinutes: minutes })).toEqual(saved);
    }
  });

  it("persists the meeting break and daily limit and rejects values outside their ranges", () => {
    for (const meetingBreakMinutes of [0, 15, MAX_MEETING_BREAK_MINUTES]) {
      const next = { ...DEFAULT_AVAILABILITY_PREFERENCES, meetingBreakMinutes };
      expect(saveAvailabilityPreferences(next)).toEqual(next);
      expect(readAvailabilityPreferences()).toEqual(next);
    }
    const saved = readAvailabilityPreferences();
    for (const meetingBreakMinutes of [-1, 1.5, MAX_MEETING_BREAK_MINUTES + 1, NaN]) {
      expect(saveAvailabilityPreferences({ ...saved, meetingBreakMinutes })).toEqual(saved);
    }
    for (const maxMeetingsPerDay of [0, 1, MAX_MEETINGS_PER_DAY]) {
      const next = { ...DEFAULT_AVAILABILITY_PREFERENCES, maxMeetingsPerDay };
      expect(saveAvailabilityPreferences(next)).toEqual(next);
      expect(readAvailabilityPreferences()).toEqual(next);
    }
    const savedLimit = readAvailabilityPreferences();
    for (const maxMeetingsPerDay of [-1, 1.5, MAX_MEETINGS_PER_DAY + 1, NaN]) {
      expect(saveAvailabilityPreferences({ ...savedLimit, maxMeetingsPerDay })).toEqual(savedLimit);
    }
  });

  it("persists several slots per day up to the weekly limit", () => {
    const full = {
      ...DEFAULT_AVAILABILITY_PREFERENCES,
      workingWindows: Array.from({ length: MAX_WORKING_WINDOWS }, (_, index) => ({
        weekday: index % 7,
        start: `${String(8 + Math.floor(index / 7) * 2).padStart(2, "0")}:00`,
        end: `${String(9 + Math.floor(index / 7) * 2).padStart(2, "0")}:00`,
      })),
    };
    saveAvailabilityPreferences(full);
    expect(readAvailabilityPreferences()).toEqual(full);
    const tooMany = { ...full, workingWindows: [...full.workingWindows, { weekday: 0, start: "20:00", end: "21:00" }] };
    expect(saveAvailabilityPreferences(tooMany)).toEqual(full);
  });

  it("rejects malformed stored preferences", () => {
    localStorage.setItem("threestrands.settings.availabilityPreferences", JSON.stringify({ timeZone: "", workingWindows: [] }));
    expect(readAvailabilityPreferences()).toEqual(DEFAULT_AVAILABILITY_PREFERENCES);
  });
});

describe("availability profiles", () => {
  it("uses type associations, explicit overrides, and account defaults without guessing hours", () => {
    const profiles = { ...DEFAULT_AVAILABILITY_PROFILES, meetingTypeProfiles: { lunch: "default" } };
    expect(meetingAvailabilityProfileId(profiles, null, undefined, "lunch")).toBe("default");
    expect(meetingAvailabilityProfileId(profiles, null, undefined, "dinner")).toBeNull();
    expect(meetingAvailabilityProfileId(profiles, null, "default", "dinner")).toBe("default");
    expect(meetingAvailabilityProfileId(profiles, null, "deleted", "lunch")).toBe("default");
    expect(meetingAvailabilityProfileId(profiles, null, undefined)).toBe("default");
    saveAvailabilityProfiles(profiles);
    expect(readAvailabilityProfiles()).toEqual(profiles);
    expect(saveAvailabilityProfiles({ ...profiles, meetingTypeProfiles: { lunch: "missing" } })).toEqual(profiles);
    localStorage.setItem("threestrands.settings.availabilityProfiles", JSON.stringify({ ...profiles, meetingTypeProfiles: { unknown: "default" } }));
    expect(readAvailabilityProfiles()).toEqual(DEFAULT_AVAILABILITY_PROFILES);
  });

  afterEach(() => localStorage.clear());

  const work = { ...DEFAULT_AVAILABILITY_PREFERENCES, timeZone: "America/Chicago", slotIncrementMinutes: 30, minimumNoticeMinutes: 120 };
  const church = { id: "church", name: "Church", workingWindows: [{ weekday: 2, start: "18:30", end: "21:00" }], defaultDurationMinutes: 60 };
  const withChurch = { ...DEFAULT_AVAILABILITY_PROFILES, otherProfiles: [church], accountDefaults: { "home@example.com": "church" } };
  const named = (count: number, name = (index: number) => `Profile ${index}`) => ({
    ...DEFAULT_AVAILABILITY_PROFILES,
    otherProfiles: Array.from({ length: count }, (_, index) => ({ ...church, id: `p${index}`, name: name(index) })),
  });

  it("migrates existing hours into the Default profile without touching them", () => {
    saveAvailabilityPreferences(work);
    expect(readAvailabilityProfiles()).toEqual(DEFAULT_AVAILABILITY_PROFILES);
    expect(readAvailabilityProfiles().defaultProfile.name).toBe("Default");
    expect(readAvailabilityPreferencesFor("home@example.com")).toEqual(work);
    expect(localStorage.getItem("threestrands.settings.availabilityProfiles")).toBeNull();
  });

  it("moves the largest per-profile buffer stored by an older version into the shared setting, once", () => {
    saveAvailabilityPreferences({ ...work, driveTimeBufferMinutes: 0 });
    const legacy = { ...withChurch, otherProfiles: [{ ...church, driveTimeBufferMinutes: 30 }, { ...church, id: "lunch", name: "Lunch", driveTimeBufferMinutes: 15 }] };
    localStorage.setItem("threestrands.settings.availabilityProfiles", JSON.stringify(legacy));

    expect(readAvailabilityProfiles().otherProfiles.map((profile) => "driveTimeBufferMinutes" in profile)).toEqual([false, false]);
    expect(readAvailabilityPreferences().driveTimeBufferMinutes).toBe(30);
    expect(JSON.parse(localStorage.getItem("threestrands.settings.availabilityProfiles")!).otherProfiles[0]).not.toHaveProperty("driveTimeBufferMinutes");
    expect(readAvailabilityPreferencesFor("home@example.com").driveTimeBufferMinutes).toBe(30);

    // Lowering the shared value is not undone by the profiles' old numbers.
    saveAvailabilityPreferences({ ...readAvailabilityPreferences(), driveTimeBufferMinutes: 5 });
    expect(readAvailabilityPreferences().driveTimeBufferMinutes).toBe(5);
    expect(readAvailabilityProfiles().otherProfiles).toHaveLength(2);
    expect(readAvailabilityPreferences().driveTimeBufferMinutes).toBe(5);
  });

  it("keeps a larger shared buffer over smaller per-profile ones, and migrates before any preferences are stored", () => {
    saveAvailabilityPreferences({ ...work, driveTimeBufferMinutes: 45 });
    localStorage.setItem("threestrands.settings.availabilityProfiles", JSON.stringify({ ...withChurch, otherProfiles: [{ ...church, driveTimeBufferMinutes: 15 }] }));
    expect(readAvailabilityPreferences().driveTimeBufferMinutes).toBe(45);

    localStorage.clear();
    localStorage.setItem("threestrands.settings.availabilityProfiles", JSON.stringify({ ...withChurch, otherProfiles: [{ ...church, driveTimeBufferMinutes: 20 }] }));
    expect(readAvailabilityPreferences().driveTimeBufferMinutes).toBe(20);
  });

  it("gives every profile the shared drive time buffer", () => {
    saveAvailabilityPreferences({ ...work, driveTimeBufferMinutes: 30 });
    saveAvailabilityProfiles(withChurch);
    expect(readAvailabilityPreferencesFor("home@example.com").driveTimeBufferMinutes).toBe(30);
    expect(readAvailabilityPreferencesFor("work@example.com").driveTimeBufferMinutes).toBe(30);
  });

  it("persists a 75-minute default duration for an additional profile", () => {
    const profiles = { ...withChurch, otherProfiles: [{ ...church, defaultDurationMinutes: 75 }] };
    expect(saveAvailabilityProfiles(profiles)).toEqual(profiles);
    expect(readAvailabilityProfiles()).toEqual(profiles);
    expect(readAvailabilityPreferencesFor("home@example.com").defaultDurationMinutes).toBe(75);
  });

  it("gives an account its profile's hours and the shared preferences", () => {
    saveAvailabilityPreferences(work);
    saveAvailabilityProfiles(withChurch);
    expect(readAvailabilityPreferencesFor("Home@Example.com")).toEqual({
      timeZone: "America/Chicago",
      slotIncrementMinutes: 30,
      workingWindows: church.workingWindows,
      defaultDurationMinutes: 60,
      driveTimeBufferMinutes: work.driveTimeBufferMinutes,
      minimumNoticeMinutes: 120,
      meetingBreakMinutes: 0,
      maxMeetingsPerDay: 0,
    });
    expect(readAvailabilityPreferencesFor("work@example.com")).toEqual(work);
    expect(readAvailabilityPreferencesFor(null)).toEqual(work);
  });

  it("keeps account defaults only for profiles other than the default, under lowercased accounts", () => {
    const saved = saveAvailabilityProfiles({
      ...withChurch,
      accountDefaults: { "Home@Example.com": "church", "work@example.com": "default", "old@example.com": "deleted" },
    });
    expect(saved.accountDefaults).toEqual({ "home@example.com": "church" });
    expect(availabilityProfileId(saved, "old@example.com")).toBe("default");
  });

  it("stores up to the profile limit, counting the default profile", () => {
    const full = named(MAX_AVAILABILITY_PROFILES - 1);
    expect(saveAvailabilityProfiles(named(MAX_AVAILABILITY_PROFILES - 2))).toEqual(named(MAX_AVAILABILITY_PROFILES - 2));
    expect(saveAvailabilityProfiles(full)).toEqual(full);
    expect(saveAvailabilityProfiles(named(MAX_AVAILABILITY_PROFILES))).toEqual(full);
  });

  it("stores names up to the length limit and rejects unusable names", () => {
    const longest = named(1, () => "é".repeat(MAX_AVAILABILITY_PROFILE_NAME_CHARS));
    expect(saveAvailabilityProfiles(named(1, () => "é".repeat(MAX_AVAILABILITY_PROFILE_NAME_CHARS - 1)))).toEqual(named(1, () => "é".repeat(MAX_AVAILABILITY_PROFILE_NAME_CHARS - 1)));
    expect(saveAvailabilityProfiles(longest)).toEqual(longest);
    for (const name of ["é".repeat(MAX_AVAILABILITY_PROFILE_NAME_CHARS + 1), "", " Church", "default"]) {
      expect(saveAvailabilityProfiles(named(1, () => name))).toEqual(longest);
    }
  });

  it("rejects a profile whose hours break the availability rules", () => {
    saveAvailabilityProfiles(withChurch);
    const brokenHours = { ...church, workingWindows: [{ weekday: 2, start: "21:00", end: "18:30" }] };
    expect(saveAvailabilityProfiles({ ...withChurch, otherProfiles: [brokenHours] })).toEqual(withChurch);
    expect(saveAvailabilityProfiles({ ...withChurch, otherProfiles: [{ ...church, driveTimeBufferMinutes: MAX_DRIVE_TIME_BUFFER_MINUTES + 1 } as typeof church] })).toEqual(withChurch);
  });

  it("falls back to the Default profile when the stored value is malformed", () => {
    localStorage.setItem("threestrands.settings.availabilityProfiles", JSON.stringify({ defaultProfile: { id: "" }, otherProfiles: [] }));
    expect(readAvailabilityProfiles()).toEqual(DEFAULT_AVAILABILITY_PROFILES);
  });
});

describe("font family preference", () => {
  afterEach(() => {
    localStorage.clear();
    document.documentElement.style.removeProperty("--font-family");
  });

  it("uses the default and restores a saved preference", () => {
    expect(readFontFamily()).toBe(DEFAULT_FONT_FAMILY);
    saveFontFamily("Georgia");
    expect(localStorage.getItem("threestrands.settings.fontFamily")).toBe("Georgia");
    expect(readFontFamily()).toBe("Georgia");
  });

  it("migrates preferences from the generic family selector", () => {
    localStorage.setItem("threestrands.settings.fontFamily", "serif");
    expect(readFontFamily()).toBe("Georgia");
    localStorage.setItem("threestrands.settings.fontFamily", "mono");
    expect(readFontFamily()).toBe("Menlo");
  });

  it("ignores an unsafe stored value", () => {
    localStorage.setItem("threestrands.settings.fontFamily", "Font\nInjected");
    expect(readFontFamily()).toBe(DEFAULT_FONT_FAMILY);
  });

  it("applies the preference as a root CSS variable", () => {
    applyFontFamily("Menlo");
    expect(document.documentElement.style.getPropertyValue("--font-family")).toContain('"Menlo"');
  });

  it("quotes arbitrary installed family names for CSS", () => {
    saveFontFamily('Font "Special"');
    expect(document.documentElement.style.getPropertyValue("--font-family"))
      .toContain('"Font \\"Special\\""');
  });
});

describe("automatic read preference", () => {
  afterEach(() => {
    localStorage.clear();
  });

  it("uses the default and restores a saved delay", () => {
    expect(readAutoReadDelaySeconds()).toBe(DEFAULT_AUTO_READ_DELAY_SECONDS);
    saveAutoReadDelaySeconds(8);
    expect(localStorage.getItem("threestrands.settings.autoReadDelaySeconds")).toBe("8");
    expect(readAutoReadDelaySeconds()).toBe(8);
  });

  it("rounds and clamps invalid delays", () => {
    expect(saveAutoReadDelaySeconds(-4)).toBe(MIN_AUTO_READ_DELAY_SECONDS);
    expect(saveAutoReadDelaySeconds(100)).toBe(MAX_AUTO_READ_DELAY_SECONDS);
    expect(saveAutoReadDelaySeconds(Number.NaN)).toBe(DEFAULT_AUTO_READ_DELAY_SECONDS);
    localStorage.setItem("threestrands.settings.autoReadDelaySeconds", "not-a-number");
    expect(readAutoReadDelaySeconds()).toBe(DEFAULT_AUTO_READ_DELAY_SECONDS);
  });
});

describe("remote image preference", () => {
  afterEach(() => {
    localStorage.clear();
  });

  it("uses the safe default and restores a saved preference", () => {
    expect(readLoadRemoteImages()).toBe(DEFAULT_LOAD_REMOTE_IMAGES);
    saveLoadRemoteImages(true);
    expect(localStorage.getItem("threestrands.settings.loadRemoteImages")).toBe("true");
    expect(readLoadRemoteImages()).toBe(true);
  });

  it("treats invalid stored values as disabled", () => {
    localStorage.setItem("threestrands.settings.loadRemoteImages", "yes");
    expect(readLoadRemoteImages()).toBe(false);
  });
});

describe("selected account preference", () => {
  afterEach(() => {
    localStorage.clear();
  });

  it("restores a selected account", () => {
    expect(readSelectedAccountId()).toBeNull();
    saveSelectedAccountId("work@example.com");
    expect(localStorage.getItem("threestrands.settings.selectedAccountId")).toBe("work@example.com");
    expect(readSelectedAccountId()).toBe("work@example.com");
  });

  it("persists All accounts explicitly", () => {
    saveSelectedAccountId("work@example.com");
    saveSelectedAccountId(null);
    expect(localStorage.getItem("threestrands.settings.selectedAccountId")).toBe("all");
    expect(readSelectedAccountId()).toBeNull();
  });

  it("ignores an invalid stored account id", () => {
    localStorage.setItem("threestrands.settings.selectedAccountId", "work@example.com\ninvalid");
    expect(readSelectedAccountId()).toBeNull();
  });
});

describe("selected mailbox preference", () => {
  afterEach(() => localStorage.clear());

  it("stores the current folder independently for each account", () => {
    saveSelectedMailboxForAccount("work@example.com", "outbox");
    saveSelectedMailboxForAccount("home@example.com", "allMail");

    expect(readSelectedMailboxForAccount("work@example.com")).toBe("outbox");
    expect(readSelectedMailboxForAccount("home@example.com")).toBe("allMail");
    expect(readSelectedMailboxForAccount("other@example.com")).toBeUndefined();
  });

  it("ignores corrupted saved folders", () => {
    localStorage.setItem("threestrands.settings.selectedMailboxByAccount", JSON.stringify({ "work@example.com": "not-a-folder" }));
    expect(readSelectedMailboxForAccount("work@example.com")).toBeUndefined();
  });
});

describe("selected mailbox tab preference", () => {
  afterEach(() => {
    localStorage.clear();
  });

  it("has no preference until one is saved", () => {
    expect(readSelectedTabForAccount("work@example.com")).toBeUndefined();
    expect(readSelectedTabForAccount(null)).toBeUndefined();
  });

  it("restores a saved split tab for an account, independent of other accounts", () => {
    saveSelectedTabForAccount("work@example.com", "important");
    saveSelectedTabForAccount("home@example.com", "other");
    expect(readSelectedTabForAccount("work@example.com")).toBe("important");
    expect(readSelectedTabForAccount("home@example.com")).toBe("other");
  });

  it("restores the Inbox tab (stored as null) distinctly from no preference", () => {
    saveSelectedTabForAccount("work@example.com", "important");
    saveSelectedTabForAccount("work@example.com", null);
    expect(readSelectedTabForAccount("work@example.com")).toBeNull();
  });

  it("scopes the merged 'All accounts' view under its own key", () => {
    saveSelectedTabForAccount(null, "important");
    expect(readSelectedTabForAccount(null)).toBe("important");
    expect(readSelectedTabForAccount("work@example.com")).toBeUndefined();
  });

  it("ignores a corrupted stored map", () => {
    localStorage.setItem("threestrands.settings.selectedTabByAccount", "not json");
    expect(readSelectedTabForAccount("work@example.com")).toBeUndefined();
  });
});

describe("label usage tracking", () => {
  afterEach(() => {
    localStorage.clear();
  });

  it("has no usage until a label is recorded", () => {
    expect(readLabelUsage("work@example.com")).toEqual({});
  });

  it("records a timestamp per label, scoped to its account", () => {
    recordLabelUsed("work@example.com", "Label_1");
    recordLabelUsed("home@example.com", "Label_9");
    const workUsage = readLabelUsage("work@example.com");
    expect(Object.keys(workUsage)).toEqual(["Label_1"]);
    expect(workUsage.Label_1).toBeGreaterThan(0);
    expect(readLabelUsage("home@example.com")).toEqual({ Label_9: expect.any(Number) });
  });

  it("updates the timestamp when the same label is used again", () => {
    vi.useFakeTimers();
    try {
      vi.setSystemTime(new Date("2026-09-01T10:00:00Z"));
      recordLabelUsed("work@example.com", "Label_1");
      vi.setSystemTime(new Date("2026-09-01T10:05:00Z"));
      recordLabelUsed("work@example.com", "Label_1");
      expect(readLabelUsage("work@example.com").Label_1).toBe(Date.parse("2026-09-01T10:05:00Z"));
    } finally {
      vi.useRealTimers();
    }
  });

  it("ignores a corrupted stored map", () => {
    localStorage.setItem("threestrands.settings.labelUsageByAccount", "not json");
    expect(readLabelUsage("work@example.com")).toEqual({});
  });
});

describe("snippet usage tracking", () => {
  afterEach(() => {
    localStorage.clear();
  });

  it("has no usage until a snippet is recorded", () => {
    expect(readSnippetUsage()).toEqual({});
  });

  it("records a timestamp per snippet, global across accounts", () => {
    recordSnippetUsed("snippet-1");
    recordSnippetUsed("snippet-2");
    const usage = readSnippetUsage();
    expect(Object.keys(usage).sort()).toEqual(["snippet-1", "snippet-2"]);
    expect(usage["snippet-1"]).toBeGreaterThan(0);
  });

  it("updates the timestamp when the same snippet is used again", () => {
    vi.useFakeTimers();
    try {
      vi.setSystemTime(new Date("2026-09-01T10:00:00Z"));
      recordSnippetUsed("snippet-1");
      vi.setSystemTime(new Date("2026-09-01T10:05:00Z"));
      recordSnippetUsed("snippet-1");
      expect(readSnippetUsage()["snippet-1"]).toBe(Date.parse("2026-09-01T10:05:00Z"));
    } finally {
      vi.useRealTimers();
    }
  });

  it("ignores a corrupted stored map", () => {
    localStorage.setItem("threestrands.settings.snippetUsage", "not json");
    expect(readSnippetUsage()).toEqual({});
  });
});

describe("minimum email font size preference", () => {
  afterEach(() => localStorage.clear());

  it("defaults to off and restores a saved size", () => {
    expect(readEmailMinimumFontSize()).toBe(0);
    expect(saveEmailMinimumFontSize(18)).toBe(18);
    expect(readEmailMinimumFontSize()).toBe(18);
    saveEmailMinimumFontSize(0);
    expect(readEmailMinimumFontSize()).toBe(0);
  });

  it("rejects invalid stored values and handles unavailable storage", () => {
    localStorage.setItem("threestrands.settings.emailMinimumFontSize", "9000");
    expect(readEmailMinimumFontSize()).toBe(0);
    const get = vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => { throw new Error("unavailable"); });
    expect(readEmailMinimumFontSize()).toBe(0);
    get.mockRestore();
    const set = vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => { throw new Error("unavailable"); });
    expect(saveEmailMinimumFontSize(18)).toBe(18);
    set.mockRestore();
  });
});

describe("email text colors preference", () => {
  afterEach(() => localStorage.clear());

  it("defaults to improved contrast and restores a saved mode", () => {
    expect(readEmailTextColors()).toBe("contrast");
    expect(saveEmailTextColors("app")).toBe("app");
    expect(readEmailTextColors()).toBe("app");
    saveEmailTextColors("sender");
    expect(readEmailTextColors()).toBe("sender");
  });

  it("rejects invalid stored values and handles unavailable storage", () => {
    localStorage.setItem("threestrands.settings.emailTextColors", "invert");
    expect(readEmailTextColors()).toBe("contrast");
    const get = vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => { throw new Error("unavailable"); });
    expect(readEmailTextColors()).toBe("contrast");
    get.mockRestore();
    const set = vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => { throw new Error("unavailable"); });
    expect(saveEmailTextColors("app")).toBe("app");
    set.mockRestore();
  });
});

describe("email zoom preference", () => {
  afterEach(() => localStorage.clear());

  it("defaults to 100%, restores saved zoom, and rejects corrupted values", () => {
    expect(readEmailZoom()).toBe(100);
    expect(saveEmailZoom(125)).toBe(125);
    expect(readEmailZoom()).toBe(125);
    for (const value of ["", "NaN", "201", "49", "125%;color:red"]) {
      localStorage.setItem("threestrands.settings.emailZoom", value);
      expect(readEmailZoom()).toBe(100);
    }
  });

  it("keeps a session preference when storage is unavailable", () => {
    const get = vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => { throw new Error("unavailable"); });
    expect(readEmailZoom()).toBe(100);
    get.mockRestore();
    const set = vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => { throw new Error("unavailable"); });
    expect(saveEmailZoom(125)).toBe(125);
    set.mockRestore();
  });
});
