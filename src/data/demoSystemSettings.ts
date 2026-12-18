import type { MailClient } from "./clientTypes";

/** Default-app and download settings for the browser demo. */
export function createDemoSystemSettings(): Pick<MailClient,
  | "defaultAppStatus" | "makeDefaultApp" | "getDownloadSettings" | "chooseDownloadDirectory"
  | "resetDownloadDirectory" | "setDownloadPromptEachTime"> {
  return {
    async defaultAppStatus() {
      return { supported: false, mail: false, calendar: false, opensSystemSettings: false };
    },
    async makeDefaultApp(_role) {
      throw new Error("Default apps can only be set from an installed copy of ThreeStrands.");
    },
    async getDownloadSettings() {
      return { customDirectory: null, effectiveDirectory: "/Users/demo/Downloads", promptEachTime: true };
    },
    async chooseDownloadDirectory() {
      return { customDirectory: "/Users/demo/Downloads", effectiveDirectory: "/Users/demo/Downloads", promptEachTime: true };
    },
    async resetDownloadDirectory() {
      return { customDirectory: null, effectiveDirectory: "/Users/demo/Downloads", promptEachTime: true };
    },
    async setDownloadPromptEachTime(prompt) {
      return { customDirectory: null, effectiveDirectory: "/Users/demo/Downloads", promptEachTime: prompt };
    },
  };
}
