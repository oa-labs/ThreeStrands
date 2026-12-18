export type DefaultAppRole = "mail" | "calendar";

/** Whether ThreeStrands is the system default for each role. */
export type DefaultAppStatus = {
  /** False outside an installed copy, where defaults cannot be set. */
  supported: boolean;
  mail: boolean;
  calendar: boolean;
  /** True on Windows, where the user makes the change in Windows Settings. */
  opensSystemSettings: boolean;
};

/** Attachment download folder and prompt behavior on this device. */
export type DownloadSettings = {
  /** Custom folder chosen by the user, or null when using the system default. */
  customDirectory: string | null;
  /** Folder that will be used (custom folder or OS Downloads folder). */
  effectiveDirectory: string | null;
  /** True to show a Save dialog each time; false to save directly. */
  promptEachTime: boolean;
};

export type CrashReport = {
  id: string;
  occurredAt: string;
  kind: "error" | "unhandledrejection";
  message: string;
  stack: string | null;
  appVersion: string;
  userAgent: string;
};
