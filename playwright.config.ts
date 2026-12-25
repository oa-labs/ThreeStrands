import { defineConfig } from "@playwright/test";

export default defineConfig({
  testDir: "./tests/e2e",
  fullyParallel: true,
  forbidOnly: Boolean(process.env.CI),
  retries: process.env.CI ? 2 : 0,
  reporter: "list",
  use: {
    baseURL: "http://127.0.0.1:1420",
    // Wide enough for Mail's three columns; below 1360px the right column is a drawer.
    viewport: { width: 1440, height: 720 },
    // Match the unit test runner so date and time text is the same everywhere.
    timezoneId: "America/New_York",
    locale: "en-US",
    trace: "on-first-retry",
  },
  webServer: {
    command: "node node_modules/vite/bin/vite.js --host 127.0.0.1",
    url: "http://127.0.0.1:1420",
    reuseExistingServer: !process.env.CI,
  },
  projects: [
    {
      name: "webkit-editor-shortcuts",
      testMatch: /(?:compose|notes)\.spec\.ts/,
      grep: /selection formatting shortcuts|Markdown paste/,
      use: { browserName: "webkit" },
    },
    {
      name: "webkit-smime",
      testMatch: "smime.spec.ts",
      use: { browserName: "webkit" },
    },
    {
      name: "webkit-sender-checks",
      testMatch: "read-triage.spec.ts",
      grep: /wraps Sender checks descriptions/,
      use: { browserName: "webkit" },
    },
    {
      name: "webkit-email-layout",
      testMatch: "email-rendering.spec.ts",
      grep: /fits the reader|bordered reply headers|whole signature blocks/,
      use: { browserName: "webkit" },
    },
    {
      name: "webkit-share-links",
      testMatch: "share-links.spec.ts",
      use: { browserName: "webkit" },
    },
    {
      name: "webkit-mail-shortcuts",
      testMatch: "read-triage.spec.ts",
      grep: /cycles Split Inboxes after selecting conversation sidebar text|keeps the active newest message in view as earlier expanded messages load|Main and Starred show the selected email/,
      use: { browserName: "webkit" },
    },
    {
      name: "webkit-inbox-zero",
      testMatch: /inbox-zero\/.*\.spec\.ts/,
      use: { browserName: "webkit" },
    },
    {
      name: "webkit-mail-account-actions",
      testMatch: "mail-accounts.spec.ts",
      use: { browserName: "webkit" },
    },
    {
      // Real pointer drags behave differently in WebKit (Tauri's macOS web view): text selection and native drags cancel pointer events.
      name: "webkit-today-drag",
      testMatch: "today.spec.ts",
      grep: /drags a Planning Inbox item/,
      use: { browserName: "webkit" },
    },
    {
      // Sticky header and footer inside a scrolling dialog, as Tauri's macOS web view lays them out.
      name: "webkit-calendar-event-dialog",
      testMatch: "calendar-event-dialog.spec.ts",
      use: { browserName: "webkit" },
    },
    {
      // Clicked buttons don't take focus in WebKit, which the Go to Date popover's dismissal must allow for.
      name: "webkit-calendar-go-to-date",
      testMatch: "calendar-go-to-date.spec.ts",
      use: { browserName: "webkit" },
    },
    {
      // Real pointer drags behave differently in WebKit (Tauri's macOS web view): text selection and native drags cancel pointer events.
      name: "webkit-calendar-drag-move",
      testMatch: "calendar-drag-move.spec.ts",
      use: { browserName: "webkit" },
    },
    {
      name: "chromium",
      use: { browserName: "chromium" },
    },
  ],
});
